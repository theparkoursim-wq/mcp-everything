//! The protocol, over standard input and output: one JSON message per line.
//!
//! Speaks the 2026-07-28 revision, where each request says its version, and the older ones that
//! start with `initialize`. https://modelcontextprotocol.io/specification/2026-07-28

use std::io::{BufRead, Write};

use serde_json::{Map, Value, json};

const NEW: &str = "2026-07-28";
const OLD: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const VERSION: &str = "io.modelcontextprotocol/protocolVersion";

pub trait Tools {
    fn about(&self) -> String;
    fn list(&self) -> Vec<Value>;
    /// `None` if there is no such tool.
    fn call(&mut self, name: &str, args: &Map<String, Value>) -> Option<Result<Value, String>>;
}

fn me() -> Value {
    json!({"name": "mcp-everything", "version": env!("CARGO_PKG_VERSION")})
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn answer(tools: &mut dyn Tools, line: &str) -> Option<Value> {
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        return Some(error(&Value::Null, -32700, "not JSON"));
    };
    let id = message.get("id").cloned();
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        return Some(error(&id.unwrap_or_default(), -32600, "not a request"));
    };
    // Without an id nobody waits for an answer.
    let id = id?;
    let empty = Map::new();
    let params = message
        .get("params")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let version = params
        .get("_meta")
        .and_then(|m| m.get(VERSION))
        .and_then(Value::as_str);
    if let Some(v) = version.filter(|v| *v != NEW) {
        let mut e = error(&id, -32022, "Unsupported protocol version");
        e["error"]["data"] = json!({"supported": [NEW], "requested": v});
        return Some(e);
    }
    let modern = version.is_some();
    let mut result = match method {
        "initialize" => {
            let asked = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let speak = OLD.iter().find(|v| **v == asked).unwrap_or(&OLD[0]);
            json!({"protocolVersion": speak, "capabilities": {"tools": {}}, "serverInfo": me(), "instructions": tools.about()})
        }
        "ping" => json!({}),
        "server/discover" => {
            json!({"supportedVersions": [NEW], "capabilities": {"tools": {}}, "instructions": tools.about(), "ttlMs": 3_600_000, "cacheScope": "private"})
        }
        "tools/list" => {
            let mut r = json!({"tools": tools.list()});
            if modern {
                r["ttlMs"] = json!(3_600_000);
                r["cacheScope"] = json!("private");
            }
            r
        }
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let args = params
                .get("arguments")
                .and_then(Value::as_object)
                .unwrap_or(&empty);
            let Some(done) = tools.call(name, args) else {
                return Some(error(&id, -32602, &format!("Unknown tool: {name}")));
            };
            let failed = done.is_err();
            let text = match done {
                Ok(Value::String(s)) | Err(s) => s,
                Ok(v) => v.to_string(),
            };
            json!({"content": [{"type": "text", "text": text}], "isError": failed})
        }
        _ => return Some(error(&id, -32601, &format!("Method not found: {method}"))),
    };
    if modern || method == "server/discover" {
        result["resultType"] = json!("complete");
        result["_meta"] = json!({"io.modelcontextprotocol/serverInfo": me()});
    }
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

pub fn serve(tools: &mut dyn Tools) -> std::io::Result<()> {
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = answer(tools, &line) {
            writeln!(out, "{reply}")?;
            out.flush()?;
        }
    }
    Ok(())
}
