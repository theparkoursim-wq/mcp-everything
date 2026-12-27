//! Runs a program with its arguments in a list. There is no shell in between.

use std::{
    env,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;

use crate::connection::{Given, Tool, holes};

/// The most text one answer may have.
pub const MOST: usize = 200_000;

/// Where a program is. The current folder is never searched, because it may hold a trap.
pub fn find(name: &str) -> Result<PathBuf, String> {
    let ends: &[&str] = if cfg!(windows) && !name.to_lowercase().ends_with(".exe") {
        &[".exe"]
    } else {
        &[""]
    };
    let is_program = |p: &Path| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            p.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        }
        #[cfg(not(unix))]
        p.is_file()
    };
    if Path::new(name).components().count() > 1 {
        let p = PathBuf::from(name);
        return if p.is_absolute() && is_program(&p) {
            Ok(p)
        } else {
            Err(format!("{name} isn't a program with a full path"))
        };
    }
    env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .filter(|d| d.is_absolute())
        .flat_map(|d| ends.iter().map(move |e| d.join(format!("{name}{e}"))))
        .find(|p| is_program(p))
        .ok_or_else(|| format!("{name} isn't installed, or isn't in PATH"))
}

fn plain(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), Into::into)
}

/// Fills the holes. `None` if one of them has nothing to go in it.
fn fill(text: &str, given: &Given) -> Option<String> {
    if holes(text).iter().any(|h| !given.contains_key(*h)) {
        return None;
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('{') {
        let Some((name, after)) = after.split_once('}') else {
            break;
        };
        out += before;
        out += &plain(&given[name]);
        rest = after;
    }
    Some(out + rest)
}

pub fn line(tool: &Tool, given: &Given) -> Vec<String> {
    tool.args
        .iter()
        .filter_map(|p| {
            p.parts()
                .iter()
                .map(|s| fill(s, given))
                .collect::<Option<Vec<_>>>()
        })
        .flatten()
        .collect()
}

/// Reads all there is, so the program never waits, and keeps the start.
fn drain(mut from: impl Read + Send + 'static) -> thread::JoinHandle<(Vec<u8>, bool)> {
    thread::spawn(move || {
        let (mut kept, mut buffer, mut more) = (Vec::new(), [0; 8192], false);
        while let Ok(n @ 1..) = from.read(&mut buffer) {
            let room = MOST - kept.len();
            more |= n > room;
            kept.extend_from_slice(&buffer[..n.min(room)]);
        }
        (kept, more)
    })
}

pub fn run(program: &Path, tool: &Tool, given: &Given) -> Result<Value, String> {
    let mut command = Command::new(program);
    command
        .args(line(tool, given))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // No black window.
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("{} didn't start: {e}", program.display()))?;
    let input = tool.input.as_ref().and_then(|t| fill(t, given));
    let mut pipe = child.stdin.take();
    let writer = thread::spawn(move || {
        if let (Some(text), Some(pipe)) = (input, &mut pipe) {
            let _ = pipe.write_all(text.as_bytes());
        }
    });
    let (Some(out), Some(err)) = (child.stdout.take(), child.stderr.take()) else {
        return Err("no output".into());
    };
    let (out, err) = (drain(out), drain(err));
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < Duration::from_secs(tool.seconds) => {
                thread::sleep(Duration::from_millis(10))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "it was still running after {} seconds and was stopped",
                    tool.seconds
                ));
            }
        }
    };
    let _ = writer.join();
    let text = |t: thread::JoinHandle<(Vec<u8>, bool)>| {
        let (bytes, more) = t.join().unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes).trim_end().to_string();
        if more {
            format!("{text}\n[cut here: more than {MOST} bytes]")
        } else {
            text
        }
    };
    let (out, err) = (text(out), text(err));
    if !status.success() {
        let why = if err.is_empty() { &out } else { &err };
        return Err(format!(
            "it ended with {}: {why}",
            status.code().map_or("a signal".into(), |c| c.to_string())
        ));
    }
    Ok(match serde_json::from_str::<Value>(&out) {
        Ok(v) if v.is_object() || v.is_array() => v,
        _ if out.is_empty() => Value::from(if err.is_empty() { "Done." } else { &err }),
        _ => Value::from(out),
    })
}
