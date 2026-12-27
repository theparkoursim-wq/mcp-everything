//! The file that says which tools an AI gets, and the check of what it sends to them.

use std::{collections::BTreeMap, path::Path};

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{
    rules,
    step::{Arg, Step},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connection {
    #[serde(default, rename = "$schema")]
    _schema: Option<String>,
    pub name: String,
    pub about: String,
    pub program: Program,
    pub tools: Vec<Tool>,
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum Program {
    Object(Object),
    Command(Command),
}

/// A program that Windows lets others drive, by the name it registered.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Object {
    pub object: String,
    /// Work in the window that is already open, instead of a hidden copy of our own.
    #[serde(default)]
    #[cfg_attr(not(windows), allow(dead_code))]
    pub use_open: bool,
    /// Steps to take once, after it starts.
    #[serde(default)]
    pub start: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub command: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    pub name: String,
    pub about: String,
    /// Whether it leaves something different. Only offered with `--allow-changes`.
    pub changes: bool,
    #[serde(default)]
    pub takes: Map<String, Value>,
    /// For an object: what to do. The last step is the answer.
    #[serde(default)]
    pub steps: Vec<String>,
    /// Done at the end even if a step failed, such as closing the file.
    #[serde(default)]
    pub finally: Vec<String>,
    /// For a command: its arguments, one by one. A list inside goes in or stays out as a whole.
    #[serde(default)]
    pub args: Vec<Piece>,
    /// Text for its standard input.
    #[serde(default)]
    pub input: Option<String>,
    /// Seconds before a command is stopped.
    #[serde(default = "minute")]
    pub seconds: u64,
}

fn minute() -> u64 {
    60
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum Piece {
    One(String),
    Together(Vec<String>),
}

impl Piece {
    pub fn parts(&self) -> &[String] {
        match self {
            Piece::One(s) => std::slice::from_ref(s),
            Piece::Together(v) => v,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Take {
    #[serde(rename = "type")]
    pub kind: Kind,
    pub about: String,
    #[serde(default)]
    pub optional: bool,
    #[serde(default, rename = "enum")]
    pub choices: Vec<Value>,
    #[serde(default)]
    pub minimum: Option<f64>,
    #[serde(default)]
    pub maximum: Option<f64>,
    /// Folders a file has to be in.
    #[serde(default)]
    pub under: Vec<String>,
    /// Endings a file may have, such as `.xlsx`.
    #[serde(default)]
    pub ends: Vec<String>,
    /// Accept text that starts like a formula (`=`) or like an option (`-`).
    #[serde(default)]
    pub any_start: bool,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    #[serde(rename = "text")]
    Text,
    #[serde(rename = "number")]
    Number,
    #[serde(rename = "whole number")]
    Whole,
    #[serde(rename = "yes or no")]
    Bool,
    #[serde(rename = "table")]
    Table,
    #[serde(rename = "file")]
    File,
    #[serde(rename = "new file")]
    NewFile,
    #[serde(rename = "folder")]
    Folder,
}

pub type Given = BTreeMap<String, Value>;

/// The names between braces in a piece of a command.
pub fn holes(text: &str) -> Vec<&str> {
    text.split('{')
        .skip(1)
        .filter_map(|s| s.split_once('}'))
        .map(|s| s.0)
        .collect()
}

impl Connection {
    pub fn read(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let me: Self = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        me.check().map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(me)
    }

    /// Everything that can be known without the program.
    pub fn check(&self) -> Result<(), String> {
        let word = |s: &str| {
            !s.is_empty()
                && s.len() <= 64
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        };
        if !word(&self.name) {
            return Err(format!(
                "the name `{}` needs plain letters, digits, _ or -",
                self.name
            ));
        }
        if let Program::Object(o) = &self.program {
            rules::object(&o.object)?;
            for s in &o.start {
                let step = s.parse::<Step>()?;
                rules::step(&step)?;
                if step.all_args().any(|a| matches!(a, Arg::Given(_))) {
                    return Err(format!("`{s}` runs before the AI gives anything"));
                }
            }
        }
        for (i, t) in self.tools.iter().enumerate() {
            if !word(&t.name) || self.tools[..i].iter().any(|o| o.name == t.name) {
                return Err(format!(
                    "the tool name `{}` is taken or has odd letters",
                    t.name
                ));
            }
            t.check(&self.program)
                .map_err(|e| format!("{}: {e}", t.name))?;
        }
        if self.tools.is_empty() {
            Err("it has no tools".into())
        } else {
            Ok(())
        }
    }
}

impl Tool {
    pub fn take(&self, name: &str) -> Result<Take, String> {
        let raw = self
            .takes
            .get(name)
            .ok_or_else(|| format!("`{{{name}}}` is used but not listed in `takes`"))?;
        Take::deserialize(raw).map_err(|e| format!("takes.{name}: {e}"))
    }

    pub fn steps(&self) -> Result<(Vec<Step>, Vec<Step>), String> {
        let read = |all: &[String]| {
            all.iter()
                .map(|s| s.parse())
                .collect::<Result<Vec<Step>, String>>()
        };
        Ok((read(&self.steps)?, read(&self.finally)?))
    }

    fn check(&self, program: &Program) -> Result<(), String> {
        let mut used: Vec<String> = Vec::new();
        match program {
            Program::Object(_) => {
                if self.steps.is_empty() || !self.args.is_empty() || self.input.is_some() {
                    return Err("a tool of an object has `steps`, not `args` or `input`".into());
                }
                let (steps, finally) = self.steps()?;
                for s in steps.iter().chain(&finally) {
                    rules::step(s)?;
                    if let Some(name) = rules::changes(s).filter(|_| !self.changes) {
                        return Err(format!(
                            "`{name}` looks like it changes something, so `changes` has to be true"
                        ));
                    }
                    for (member, name) in rules::files(s) {
                        if !matches!(self.take(name)?.kind, Kind::File | Kind::NewFile) {
                            return Err(format!(
                                "`{member}` takes a file, so `{name}` has to be a `file` or a `new file`. Then its place is checked"
                            ));
                        }
                    }
                    used.extend(s.all_args().filter_map(|a| {
                        if let Arg::Given(n) = a {
                            Some(n.clone())
                        } else {
                            None
                        }
                    }));
                }
            }
            Program::Command(c) => {
                if !self.steps.is_empty() || !self.finally.is_empty() {
                    return Err("a tool of a command has `args`, not `steps`".into());
                }
                let all: Vec<&str> = self
                    .args
                    .iter()
                    .flat_map(|p| p.parts())
                    .map(String::as_str)
                    .collect();
                rules::command(&c.command, &all)?;
                used.extend(
                    all.iter()
                        .copied()
                        .chain(self.input.as_deref())
                        .flat_map(holes)
                        .map(String::from),
                );
            }
        }
        for name in &mut used {
            if let Some((table, _)) = name.split_once('.') {
                *name = table.into();
                if self.take(name)?.kind != Kind::Table {
                    return Err(format!("`{name}` isn't a table, so it has no rows"));
                }
            }
            self.take(name)?;
        }
        for name in self.takes.keys() {
            let take = self.take(name)?;
            if !used.contains(name) {
                return Err(format!("`{name}` is listed in `takes` but no step uses it"));
            }
            if take.kind == Kind::NewFile && !self.changes {
                return Err(format!(
                    "`{name}` is a new file, so `changes` has to be true"
                ));
            }
            if !matches!(take.kind, Kind::File | Kind::NewFile | Kind::Folder)
                && !(take.under.is_empty() && take.ends.is_empty())
            {
                return Err(format!("`{name}`: `under` and `ends` are for files"));
            }
        }
        Ok(())
    }

    /// The tool as an MCP client sees it.
    pub fn show(&self) -> Value {
        let mut properties = Map::new();
        let mut required = Vec::new();
        for name in self.takes.keys() {
            let Ok(t) = self.take(name) else { continue };
            let mut p = match t.kind {
                Kind::Number => json!({"type": "number"}),
                Kind::Whole => json!({"type": "integer"}),
                Kind::Bool => json!({"type": "boolean"}),
                Kind::Table => json!({"type": "array", "items": {"type": "array"}}),
                _ => json!({"type": "string"}),
            };
            let mut about = t.about.clone();
            if !t.ends.is_empty() {
                about += &format!(" ({})", t.ends.join(", "));
            }
            p["description"] = about.into();
            if !t.choices.is_empty() {
                p["enum"] = t.choices.clone().into();
            }
            for (key, limit) in [("minimum", t.minimum), ("maximum", t.maximum)] {
                if let Some(n) = limit {
                    p[key] = number(n);
                }
            }
            properties.insert(name.clone(), p);
            if !t.optional {
                required.push(name.clone());
            }
        }
        json!({
            "name": self.name,
            "description": self.about,
            "inputSchema": {"type": "object", "properties": properties, "required": required, "additionalProperties": false},
            "annotations": {"readOnlyHint": !self.changes, "destructiveHint": self.changes, "openWorldHint": false},
        })
    }

    /// Checks what the AI sent. Files come back as full paths.
    pub fn accept(&self, sent: &Map<String, Value>, risky: &str) -> Result<Given, String> {
        if let Some(extra) = sent.keys().find(|k| !self.takes.contains_key(*k)) {
            return Err(format!(
                "there is no `{extra}`. It takes: {}",
                self.takes.keys().cloned().collect::<Vec<_>>().join(", ")
            ));
        }
        let mut given = Given::new();
        for name in self.takes.keys() {
            let take = self.take(name)?;
            match sent.get(name).filter(|v| !v.is_null()) {
                None if take.optional => {}
                None => return Err(format!("`{name}` is missing: {}", take.about)),
                Some(v) => {
                    let v = take.accept(v, risky).map_err(|e| format!("`{name}` {e}"))?;
                    if let Some(rows) = v.as_array() {
                        given.insert(format!("{name}.rows"), rows.len().into());
                        given.insert(
                            format!("{name}.columns"),
                            rows[0].as_array().map_or(0, Vec::len).into(),
                        );
                    }
                    given.insert(name.clone(), v);
                }
            }
        }
        Ok(given)
    }
}

pub fn number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

impl Take {
    fn accept(&self, v: &Value, risky: &str) -> Result<Value, String> {
        let text = |v: &Value| -> Result<(), String> {
            let Some(s) = v.as_str() else { return Ok(()) };
            if s.contains('\0') {
                return Err("has a zero character".into());
            }
            // A path is turned into a full one later, so its start can't mean anything else.
            let path = matches!(self.kind, Kind::File | Kind::NewFile | Kind::Folder);
            let start = s.trim_start().chars().next().unwrap_or(' ');
            if !path && !self.any_start && risky.contains(start) && s.trim().parse::<f64>().is_err()
            {
                return Err(format!(
                    "can't start with `{start}`, because the program could read it as an instruction"
                ));
            }
            Ok(())
        };
        let right = match self.kind {
            Kind::Text | Kind::File | Kind::NewFile | Kind::Folder => v.is_string(),
            Kind::Number => v.is_number(),
            Kind::Whole => v.as_f64().is_some_and(|n| n.fract() == 0.0),
            Kind::Bool => v.is_boolean(),
            Kind::Table => {
                let wide = v.get(0).and_then(Value::as_array).map(Vec::len);
                let simple = |v: &Value| !v.is_array() && !v.is_object();
                v.as_array().is_some_and(|rows| {
                    rows.iter().all(|r| {
                        r.as_array().is_some_and(|r| {
                            Some(r.len()) == wide && !r.is_empty() && r.iter().all(simple)
                        })
                    }) && !rows.is_empty()
                })
            }
        };
        if !right {
            return Err(match self.kind {
                Kind::Table => "has to be a list of rows of the same length, with text, numbers or yes/no in them".into(),
                _ => format!("has to be a {}", serde_kind(self.kind)),
            });
        }
        text(v)?;
        for cell in v
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|r| r.as_array().into_iter().flatten())
        {
            text(cell)?;
        }
        if !self.choices.is_empty() && !self.choices.contains(v) {
            return Err(format!(
                "has to be one of {}",
                Value::from(self.choices.clone())
            ));
        }
        if let Some(n) = v.as_f64() {
            if self.minimum.is_some_and(|m| n < m) || self.maximum.is_some_and(|m| n > m) {
                return Err(format!("is out of range: {n}"));
            }
            return Ok(number(n));
        }
        match self.kind {
            Kind::File | Kind::NewFile | Kind::Folder => {
                self.file(v.as_str().unwrap_or_default()).map(Value::from)
            }
            _ => Ok(v.clone()),
        }
    }

    fn file(&self, path: &str) -> Result<String, String> {
        let p = Path::new(path);
        // A shared folder on another computer would be asked to open with the user's own password.
        if path.starts_with("\\\\") || path.starts_with("//") || path.contains("://") {
            return Err("has to be on this computer".into());
        }
        if path.get(2..).is_some_and(|rest| rest.contains(':')) {
            return Err("has a `:` in its name".into());
        }
        if !p.is_absolute() {
            return Err("has to be a full path".into());
        }
        let ends = |s: &str| {
            self.ends.is_empty()
                || self
                    .ends
                    .iter()
                    .any(|e| s.to_lowercase().ends_with(&e.to_lowercase()))
        };
        if !ends(path) {
            return Err(format!("has to end in {}", self.ends.join(" or ")));
        }
        let real = |p: &Path| {
            p.canonicalize()
                .map_err(|_| format!("doesn't exist: {}", p.display()))
        };
        let full = if self.kind != Kind::NewFile {
            let full = real(p)?;
            if self.kind == Kind::Folder && !full.is_dir() {
                return Err(format!("isn't a folder: {path}"));
            }
            if self.kind == Kind::File && !full.is_file() {
                return Err(format!("isn't a file: {path}"));
            }
            full
        } else {
            let (Some(folder), Some(name)) = (p.parent(), p.file_name()) else {
                return Err("has no file name".into());
            };
            let full = real(folder)?.join(name);
            if full.symlink_metadata().is_ok() {
                return Err(format!("already exists: {path}"));
            }
            full
        };
        // A link could end in another kind of file.
        if !ends(&full.to_string_lossy()) {
            return Err(format!("has to end in {}", self.ends.join(" or ")));
        }
        if !self.under.is_empty()
            && !self.under.iter().any(|u| {
                Path::new(u)
                    .canonicalize()
                    .is_ok_and(|u| full.starts_with(u))
            })
        {
            return Err(format!("has to be under {}", self.under.join(" or ")));
        }
        let full = full.to_str().ok_or("has odd letters in its path")?;
        // Windows writes full paths as \\?\C:\..., which most programs don't understand.
        match full.strip_prefix(r"\\?\") {
            Some(rest) if rest.starts_with("UNC") => Err("has to be on this computer".into()),
            Some(rest) => Ok(rest.into()),
            None => Ok(full.into()),
        }
    }
}

fn serde_kind(k: Kind) -> &'static str {
    match k {
        Kind::Text => "text",
        Kind::Number => "number",
        Kind::Whole => "whole number",
        Kind::Bool => "yes or no (true or false)",
        Kind::Table => "table",
        Kind::File | Kind::NewFile | Kind::Folder => "path, as text",
    }
}
