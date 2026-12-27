//! Gives an AI a few safe tools of a program you already have.

#[cfg(windows)]
mod com;
mod command;
mod connection;
mod mcp;
mod rules;
mod step;

use std::{path::Path, process::ExitCode};

use connection::{Connection, Program};
use serde_json::{Map, Value, json};

const HELP: &str = "mcp-everything: give an AI a few safe tools of a program you already have

  doors [WORD]                 the programs on this computer that can be connected
  look PROGRAM [PATH] [WORD]   what a program offers, such as: look Excel.Application Workbooks open
  check FILE                   read a connection against the program, without running it
  try FILE TOOL [JSON]         run one tool once
  serve FILE                   be the MCP server of a connection
  config FILE                  print the lines that add it to an AI app

  --allow-changes              with try, serve and config: also the tools that change things
";

struct Server {
    file: Connection,
    changes: bool,
    #[cfg(windows)]
    app: Option<com::App>,
}

impl Server {
    fn new(path: &str, changes: bool) -> Result<Self, String> {
        Ok(Self {
            file: Connection::read(Path::new(path))?,
            changes,
            #[cfg(windows)]
            app: None,
        })
    }

    fn run(&mut self, name: &str, args: &Map<String, Value>) -> Result<Value, String> {
        let tool = self
            .file
            .tools
            .iter()
            .find(|t| t.name == name)
            .ok_or_else(|| format!("there is no tool `{name}`"))?;
        if tool.changes && !self.changes {
            return Err(format!("`{name}` changes things. It needs --allow-changes"));
        }
        match &self.file.program {
            Program::Command(c) => {
                let given = tool.accept(args, if cfg!(windows) { "-@/" } else { "-@" })?;
                command::run(&command::find(&c.command)?, tool, &given)
            }
            #[cfg(windows)]
            Program::Object(o) => {
                let given = tool.accept(args, "=+-@")?;
                let app = match self.app.take() {
                    Some(a) => a,
                    None => com::App::start(o)?,
                };
                let (result, again) = app.run(tool, &given);
                if again {
                    self.app = Some(app);
                }
                cap(result?)
            }
            #[cfg(not(windows))]
            Program::Object(o) => Err(format!("{} can only be driven on Windows", o.object)),
        }
    }

    fn close(&mut self) {
        #[cfg(windows)]
        if let Some(app) = self.app.take() {
            app.quit();
        }
    }
}

/// A whole sheet can be bigger than what an AI can read.
#[cfg(windows)]
fn cap(v: Value) -> Result<Value, String> {
    let size = v.to_string().len();
    if size > command::MOST {
        Err(format!(
            "the answer has {size} characters, and {} is the most. Ask for less",
            command::MOST
        ))
    } else {
        Ok(v)
    }
}

impl mcp::Tools for Server {
    fn about(&self) -> String {
        self.file.about.clone()
    }

    fn list(&self) -> Vec<Value> {
        self.file
            .tools
            .iter()
            .filter(|t| self.changes || !t.changes)
            .map(connection::Tool::show)
            .collect()
    }

    fn call(&mut self, name: &str, args: &Map<String, Value>) -> Option<Result<Value, String>> {
        self.file
            .tools
            .iter()
            .any(|t| t.name == name && (self.changes || !t.changes))
            .then(|| self.run(name, args))
    }
}

fn check(path: &str) -> Result<(), String> {
    let file = Connection::read(Path::new(path))?;
    match &file.program {
        Program::Command(c) => {
            println!("{} is {}", c.command, command::find(&c.command)?.display())
        }
        #[cfg(windows)]
        Program::Object(o) => {
            let door = com::door(&o.object)?;
            let book = com::Book::of(&door)?;
            let start = o
                .start
                .iter()
                .map(|s| s.parse())
                .collect::<Result<Vec<step::Step>, String>>()?;
            for t in &file.tools {
                let (sure, known) = book
                    .check(&start, t)
                    .map_err(|e| format!("{}: {e}", t.name))?;
                let rest = if known > 0 {
                    format!(", {known} only by name")
                } else {
                    String::new()
                };
                println!("  {}: {sure} members checked{rest}", t.name);
            }
        }
        #[cfg(not(windows))]
        Program::Object(o) => println!(
            "{} can only be checked on Windows. The file itself is fine",
            o.object
        ),
    }
    let (change, read) = file.tools.iter().partition::<Vec<_>, _>(|t| t.changes);
    println!(
        "{}: {} tools that read, {} that change things",
        file.name,
        read.len(),
        change.len()
    );
    Ok(())
}

fn doors(word: &str) {
    let word = word.to_lowercase();
    #[cfg(windows)]
    {
        let mut by_exe: std::collections::BTreeMap<String, Vec<String>> = Default::default();
        for d in com::doors() {
            by_exe
                .entry(d.exe.unwrap_or_default().to_lowercase())
                .or_default()
                .push(d.name);
        }
        println!("Programs that Windows can drive (\"object\"):");
        for (exe, mut names) in by_exe {
            // The door to the whole program comes first.
            names.sort_by_key(|n| (!n.ends_with(".Application"), n.len()));
            let file = exe.rsplit('\\').next().unwrap_or(&exe);
            if exe.contains(&word) || names.iter().any(|n| n.to_lowercase().contains(&word)) {
                let more = if names.len() > 1 {
                    format!("  and {} more", names.len() - 1)
                } else {
                    String::new()
                };
                println!("  {:<34} {file}{more}", names[0]);
            }
        }
        println!();
    }
    println!("Commands worth connecting that are in PATH (\"command\"). Any other works too:");
    const KNOWN: &[&str] = &[
        "7z",
        "adb",
        "aws",
        "az",
        "blender",
        "cargo",
        "code",
        "docker",
        "duckdb",
        "exiftool",
        "ffmpeg",
        "ffprobe",
        "gcloud",
        "gh",
        "gimp-console",
        "git",
        "gs",
        "inkscape",
        "jq",
        "kubectl",
        "magick",
        "mysql",
        "nmap",
        "npm",
        "nvidia-smi",
        "obs64",
        "ollama",
        "pandoc",
        "pdftotext",
        "psql",
        "rclone",
        "rg",
        "soffice",
        "sox",
        "sqlite3",
        "tar",
        "tesseract",
        "vlc",
        "yt-dlp",
    ];
    for k in KNOWN
        .iter()
        .filter(|k| k.contains(&word) && command::find(k).is_ok())
    {
        println!("  {k}");
    }
}

#[cfg(windows)]
fn look(program: &str, rest: &[&str]) -> Result<(), String> {
    let book = com::Book::of(&com::door(program)?)?;
    let (path, word) = match rest {
        [] => ("", ""),
        // One word is a path if it leads somewhere.
        [one] if book.walk(one).is_ok() => (*one, ""),
        [one] => ("", *one),
        [path, word, ..] => (*path, *word),
    };
    let kind = book.walk(path)?;
    println!("{}", kind.name);
    for m in kind
        .members
        .iter()
        .filter(|m| !m.hidden && m.name.to_lowercase().contains(&word.to_lowercase()))
    {
        println!(
            "  {}{}",
            com::signature(m),
            if m.about.is_empty() {
                String::new()
            } else {
                format!("  // {}", m.about)
            }
        );
    }
    if path.is_empty() && !word.is_empty() {
        for (name, value) in book
            .constants()
            .iter()
            .filter(|c| c.0.to_lowercase().contains(&word.to_lowercase()))
        {
            println!("  {name} = {value}");
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn look(program: &str, _: &[&str]) -> Result<(), String> {
    Err(format!(
        "{program} can only be read on Windows. For a command, read its --help"
    ))
}

fn config(path: &str, changes: bool) -> Result<(), String> {
    let file = Connection::read(Path::new(path))?;
    let full = |p: &Path| {
        p.canonicalize()
            .map(|p| p.to_string_lossy().trim_start_matches(r"\\?\").to_string())
            .map_err(|e| e.to_string())
    };
    let mut args = vec!["serve".to_string(), full(Path::new(path))?];
    if changes {
        args.push("--allow-changes".into());
    }
    let me = full(&std::env::current_exe().map_err(|e| e.to_string())?)?;
    let server = json!({"mcpServers": {file.name: {"command": me, "args": args}}});
    println!(
        "{}",
        serde_json::to_string_pretty(&server).unwrap_or_default()
    );
    Ok(())
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let before = args.len();
    args.retain(|a| a != "--allow-changes");
    let changes = args.len() < before;
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    #[cfg(windows)]
    com::init();
    let done = match args[..] {
        ["doors", ref rest @ ..] if rest.len() < 2 => {
            doors(rest.first().unwrap_or(&""));
            Ok(())
        }
        ["look", program, ref rest @ ..] => look(program, rest),
        ["check", file] => check(file),
        ["config", file] => config(file, changes),
        ["try", file, tool, ref rest @ ..] if rest.len() < 2 => {
            serde_json::from_str(rest.first().unwrap_or(&"{}"))
                .map_err(|e| format!("the arguments aren't a JSON object: {e}"))
                .and_then(|sent| {
                    let mut server = Server::new(file, changes)?;
                    let result = server.run(tool, &sent);
                    server.close();
                    println!(
                        "{}",
                        result.map(|v| v.as_str().map_or_else(
                            || serde_json::to_string_pretty(&v).unwrap_or_default(),
                            Into::into
                        ))?
                    );
                    Ok(())
                })
        }
        ["serve", file] => Server::new(file, changes).and_then(|mut s| {
            let end = mcp::serve(&mut s).map_err(|e| e.to_string());
            s.close();
            end
        }),
        [] | ["help" | "--help" | "-h"] => {
            print!("{HELP}");
            Ok(())
        }
        ["--version" | "-V"] => {
            println!("mcp-everything {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        _ => Err(format!("I don't know that.\n\n{HELP}")),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
