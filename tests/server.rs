//! Runs the real program and talks to it as an AI app does.

use std::{
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

use serde_json::{Value, json};

const ME: &str = env!("CARGO_BIN_EXE_mcp-everything");

struct Client {
    child: Child,
    to: Option<ChildStdin>,
    from: BufReader<ChildStdout>,
}

impl Client {
    fn new(file: &str, more: &[&str]) -> Self {
        let mut child = Command::new(ME)
            .arg("serve")
            .arg(file)
            .args(more)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            to: child.stdin.take(),
            from: BufReader::new(child.stdout.take().unwrap()),
            child,
        }
    }

    fn line(&mut self, text: &str) -> Value {
        writeln!(self.to.as_mut().unwrap(), "{text}").unwrap();
        let mut answer = String::new();
        self.from.read_line(&mut answer).unwrap();
        serde_json::from_str(&answer).unwrap()
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.line(
            &json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params}).to_string(),
        )
    }

    /// The text of the answer, or of the error.
    fn call(&mut self, name: &str, arguments: Value) -> Result<String, String> {
        let r = self.ask("tools/call", json!({"name": name, "arguments": arguments}));
        let text = r["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{r}"))
            .to_string();
        if r["result"]["isError"] == true {
            Err(text)
        } else {
            Ok(text)
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.to = None;
        let _ = self.child.wait();
    }
}

fn here() -> String {
    env!("CARGO_MANIFEST_DIR").into()
}

/// A connection of its own for one test.
fn file(name: &str, content: &Value) -> String {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, content.to_string()).unwrap();
    path.to_string_lossy().into()
}

#[test]
fn speaks_the_new_protocol() {
    let mut c = Client::new("examples/git.json", &[]);
    let meta = |v: &str| json!({"_meta": {"io.modelcontextprotocol/protocolVersion": v, "io.modelcontextprotocol/clientCapabilities": {}}});
    let r = c.ask("server/discover", meta("2026-07-28"));
    assert_eq!(r["result"]["supportedVersions"], json!(["2026-07-28"]));
    assert_eq!(
        (&r["result"]["resultType"], &r["id"]),
        (&json!("complete"), &json!(7))
    );
    let r = c.ask("tools/list", meta("2026-07-28"));
    assert!(
        r["result"]["ttlMs"].is_u64()
            && r["result"]["cacheScope"].is_string()
            && r["result"]["tools"][0]["name"] == "log"
    );
    let r = c.ask("tools/list", meta("1900-01-01"));
    assert_eq!(
        (&r["error"]["code"], &r["error"]["data"]["requested"]),
        (&json!(-32022), &json!("1900-01-01"))
    );
}

#[test]
fn speaks_the_old_protocol() {
    let mut c = Client::new("examples/git.json", &[]);
    for (asked, speaks) in [
        ("2024-11-05", "2024-11-05"),
        ("2025-06-18", "2025-06-18"),
        ("2099-01-01", "2025-11-25"),
    ] {
        let r = c.ask("initialize", json!({"protocolVersion": asked, "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}));
        assert_eq!(r["result"]["protocolVersion"], speaks);
    }
    // A notification has no answer: the next line is the answer to ping.
    writeln!(
        c.to.as_mut().unwrap(),
        r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
    )
    .unwrap();
    assert_eq!(c.ask("ping", json!({}))["result"], json!({}));
    assert_eq!(c.line("{oops")["error"]["code"], -32700);
    assert_eq!(c.ask("resources/list", json!({}))["error"]["code"], -32601);
    assert_eq!(
        c.ask("tools/call", json!({"name": "rm"}))["error"]["code"],
        -32602
    );
}

#[test]
fn runs_a_command() {
    let mut c = Client::new("examples/git.json", &[]);
    let log = |many: Value, word: &str| json!({"repository": here(), "many": many, "word": word});
    assert_eq!(
        c.call("log", json!({"repository": here(), "many": 1}))
            .unwrap()
            .lines()
            .count(),
        1
    );
    assert!(
        c.call("log", log(json!(5), "surely-not-in-any-commit"))
            .unwrap()
            .starts_with("Done")
    );
    // Quotes, new lines and shell signs are only text.
    assert!(
        c.call("log", log(json!(5), "\" & calc & \"\n$(x) `y` | z"))
            .is_ok()
    );
    for (args, why) in [
        (log(json!(1), "--output=x"), "can't start with"),
        (log(json!(1.5), "a"), "whole number"),
        (log(json!(0), "a"), "out of range"),
        (json!({"repository": here()}), "`many` is missing"),
        (json!({"repository": ".", "many": 1}), "full path"),
        (
            json!({"repository": "//server/x", "many": 1}),
            "on this computer",
        ),
        (
            json!({"repository": here(), "many": 1, "more": 1}),
            "no `more`",
        ),
    ] {
        let e = c.call("log", args).unwrap_err();
        assert!(e.contains(why), "{e}");
    }
}

#[test]
fn files_stay_where_they_are_allowed() {
    let tmp = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let inside = tmp.join("inside");
    std::fs::create_dir_all(&inside).unwrap();
    std::fs::write(inside.join("a.txt"), "a").unwrap();
    std::fs::write(tmp.join("b.txt"), "b").unwrap();
    let file = file(
        "under.json",
        &json!({"name": "t", "about": "t", "program": {"command": "git"}, "tools": [{
        "name": "hash", "about": "t", "changes": false, "args": ["hash-object", "{path}"],
        "takes": {"path": {"type": "file", "about": "t", "under": [inside], "ends": [".txt"]}}}]}),
    );
    let mut c = Client::new(&file, &[]);
    assert_eq!(
        c.call("hash", json!({"path": inside.join("a.txt")}))
            .unwrap()
            .len(),
        40
    );
    for (path, why) in [
        (inside.join("../b.txt"), "has to be under"),
        (tmp.join("b.txt"), "has to be under"),
        (inside.join("no.txt"), "doesn't exist"),
        (tmp.join("under.json"), "end in .txt"),
    ] {
        let e = c.call("hash", json!({"path": path})).unwrap_err();
        assert!(e.contains(why), "{e}");
    }
}

#[test]
fn a_slow_command_is_stopped_and_a_long_answer_is_cut() {
    let tool = |name: &str, args: Value, seconds: u64| json!({"name": name, "about": "t", "changes": false, "args": args, "seconds": seconds});
    let file = file(
        "slow.json",
        &json!({"name": "t", "about": "t", "program": {"command": "git"}, "tools": [
        // Waits for text that never comes... unless its input is closed, which it is.
        tool("closed", json!(["hash-object", "--stdin"]), 20),
        tool("long", json!(["help", "-a", "--no-verbose"]), 20)]}),
    );
    let mut c = Client::new(&file, &[]);
    assert_eq!(
        c.call("closed", json!({})).unwrap(),
        "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391"
    );
    assert!(c.call("long", json!({})).unwrap().len() < 210_000);
}

#[test]
fn what_changes_things_has_to_be_allowed() {
    let file = file(
        "changes.json",
        &json!({"name": "t", "about": "t", "program": {"command": "git"}, "tools": [
        {"name": "look", "about": "t", "changes": false, "args": ["--version"]},
        {"name": "touch", "about": "t", "changes": true, "args": ["--version"]}]}),
    );
    let mut shy = Client::new(&file, &[]);
    assert_eq!(
        shy.ask("tools/list", json!({}))["result"]["tools"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        shy.ask("tools/call", json!({"name": "touch"}))["error"]["code"],
        -32602
    );
    let mut bold = Client::new(&file, &["--allow-changes"]);
    let r = bold.ask("tools/list", json!({}));
    assert_eq!(
        r["result"]["tools"][1]["annotations"]["destructiveHint"],
        true
    );
    assert!(
        bold.call("touch", json!({}))
            .unwrap()
            .starts_with("git version")
    );
}

#[test]
fn wrong_files_are_refused_with_a_reason() {
    let object = |tool: Value| json!({"name": "t", "about": "t", "program": {"object": "Excel.Application"}, "tools": [tool]});
    let text = json!({"x": {"type": "text", "about": "t"}});
    for (i, (content, why)) in [
        (json!({"name": "t", "about": "t", "program": {"command": "cmd"}, "tools": [{"name": "a", "about": "t", "changes": false, "args": ["/c", "dir"]}]}), "runs any command"),
        (json!({"name": "t", "about": "t", "program": {"object": "WScript.Shell"}, "tools": [{"name": "a", "about": "t", "changes": false, "steps": ["Run('calc')"]}]}), "isn't offered"),
        (object(json!({"name": "a", "about": "t", "changes": false, "steps": ["Run({x})"], "takes": text})), "runs code"),
        (object(json!({"name": "a", "about": "t", "changes": false, "steps": ["ActiveWorkbook.Save()"]})), "`changes` has to be true"),
        (object(json!({"name": "a", "about": "t", "changes": false, "steps": ["Workbooks.Open({x})"], "takes": text})), "has to be a `file`"),
        (object(json!({"name": "a", "about": "t", "changes": false, "steps": ["Version"], "takes": text})), "no step uses it"),
        (object(json!({"name": "a", "about": "t", "changes": false, "steps": ["Name({x})"]})), "not listed"),
        (object(json!({"name": "a b", "about": "t", "changes": false, "steps": ["Version"]})), "odd letters"),
        (object(json!({"name": "a", "about": "t", "changes": false, "step": ["Version"]})), "unknown field"),
    ]
    .into_iter()
    .enumerate()
    {
        let out = Command::new(ME).arg("check").arg(file(&format!("wrong{i}.json"), &content)).output().unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && said.contains(why), "{i}: {said}");
    }
}

#[cfg(windows)]
mod windows {
    use super::*;

    #[test]
    fn drives_a_part_of_windows() {
        let mut c = Client::new("tests/files/words.json", &["--allow-changes"]);
        assert_eq!(c.call("count", json!({})).unwrap(), "1");
        assert_eq!(
            c.call("put", json!({"word": "ñandú 🦜", "value": 2.5}))
                .unwrap(),
            "Done."
        );
        assert_eq!(
            c.call("words", json!({})).unwrap(),
            r#"["first","ñandú 🦜"]"#
        );
        assert_eq!(c.call("value", json!({"word": "ÑANDÚ 🦜"})).unwrap(), "2.5");
        let table = json!([["a", 1, true], [null, -2.5, "ü"]]);
        c.call("change", json!({"word": "first", "value": table}))
            .unwrap();
        assert_eq!(
            c.call("value", json!({"word": "first"})).unwrap(),
            table.to_string()
        );
        assert!(
            c.call("change", json!({"word": "first", "value": [["=1+1"]]}))
                .unwrap_err()
                .contains("can't start with")
        );
        assert!(
            c.call("fails", json!({}))
                .unwrap_err()
                .contains("Add('temporary', 2)")
        );
        assert_eq!(c.call("count", json!({})).unwrap(), "2");
    }

    #[test]
    fn checks_against_the_program() {
        let tool = |steps: Value| json!({"name": "t", "about": "t", "program": {"object": "Scripting.Dictionary"}, "tools": [{"name": "a", "about": "t", "changes": true, "steps": steps}]});
        for (i, (steps, why)) in [
            (json!(["Cuont"]), "has no `Cuont`"),
            (json!(["Count = 1"]), "can't be set"),
            (json!(["Add('a')"]), "needs `Item`"),
            (json!(["Add('a', 1, 2)"]), "at most 2"),
            (json!(["Add('a', b)"]), "nothing is called `b`"),
            (
                json!(["Count.More"]),
                "no object of this program has `More`",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let out = Command::new(ME)
                .arg("check")
                .arg(file(&format!("typed{i}.json"), &tool(steps)))
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&out.stderr);
            assert!(!out.status.success() && said.contains(why), "{i}: {said}");
        }
    }

    /// Needs Excel: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn a_window_that_nobody_sees_is_closed() {
        let mut c = Client::new("tests/files/hangs.json", &[]);
        let version = c.call("version", json!({})).unwrap();
        assert!(c.call("ask", json!({})).unwrap_err().contains("4 seconds"));
        assert_eq!(c.call("version", json!({})).unwrap(), version);
    }
}
