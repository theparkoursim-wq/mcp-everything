//! What never goes to an AI, whatever the file says.
//!
//! This is a net under the person who writes the file, not a wall. A program can have doors that
//! nobody listed here, which is why the file names each tool and there is no way to call the rest.

use crate::step::{Arg, Step};

/// Windows objects whose purpose is to run commands, reach every file or change the system.
const OBJECTS: &[&str] = &[
    "hnetcfg",
    "htafile",
    "javascript",
    "jscript",
    "python",
    "vbscript",
    "windowsinstaller",
    "wsman",
    "internetexplorer.application",
    "mmc20.application",
    "msscriptcontrol",
    "msxml2",
    "microsoft.xmlhttp",
    "schedule.service",
    "scriptcontrol",
    "scripting.filesystemobject",
    "shell.application",
    "shell.explorer",
    "shellwindows",
    "wbemscripting",
    "winhttp",
    "wscript",
    "adodb.stream",
    "microsoft.update",
    "winmgmts",
];

/// Members that run code. They may be called with words written in the file, never with the AI's.
const CODE: &[&str] = &[
    "activatemicrosoftapp",
    "createobject",
    "createobjectex",
    "ddeexecute",
    "ddeinitiate",
    "ddepoke",
    "dojavascript",
    "dojavascriptfile",
    "doscript",
    "eval",
    "evaluate",
    "execute",
    "executecommand",
    "executeexcel4macro",
    "executemso",
    "followhyperlink",
    "getobject",
    "invokeverb",
    "invokeverbex",
    "navigate",
    "navigate2",
    "executeglobal",
    "executescript",
    "execwb",
    "loadlibrary",
    "onkey",
    "ontime",
    "registerxll",
    "run",
    "runcommand",
    "runcode",
    "runmacro",
    "runscript",
    "runsql",
    "sendkeys",
    "shell",
    "shellexecute",
    "exec",
];

/// Ways to the program's own code editor. Never.
const NEVER: &[&str] = &[
    "getjsobject",
    "vbe",
    "vbproject",
    "vbprojects",
    "codemodule",
    "addfromstring",
    "automationsecurity",
];

/// How the names of members that leave something different start.
const CHANGING: &[&str] = &[
    "accept",
    "add",
    "apply",
    "clear",
    "close",
    "copy",
    "create",
    "cut",
    "delete",
    "export",
    "fill",
    "fit",
    "insert",
    "merge",
    "move",
    "new",
    "paste",
    "post",
    "print",
    "protect",
    "publish",
    "quit",
    "reject",
    "remove",
    "rename",
    "replace",
    "save",
    "send",
    "set",
    "sort",
    "speak",
    "undo",
    "unprotect",
    "update",
    "write",
];

/// How the names of members that take a file start.
const FILES: &[&str] = &[
    "addole",
    "addpicture",
    "export",
    "import",
    "insertfile",
    "load",
    "open",
    "save",
    "print",
];

/// Programs that take any command as an argument.
const SHELLS: &[&str] = &[
    "bash",
    "busybox",
    "csh",
    "doas",
    "expect",
    "explorer",
    "ksh",
    "nohup",
    "start",
    "tclsh",
    "tcsh",
    "bitsadmin",
    "certutil",
    "cmd",
    "command",
    "cscript",
    "dash",
    "env",
    "fish",
    "forfiles",
    "msbuild",
    "mshta",
    "osascript",
    "powershell",
    "pwsh",
    "reg",
    "regsvr32",
    "rundll32",
    "runas",
    "schtasks",
    "sh",
    "ssh",
    "sudo",
    "wmic",
    "wscript",
    "wsl",
    "xargs",
    "zsh",
];

/// Programs that run a file of code. The file has to be fixed.
const RUNNERS: &[&str] = &[
    "bun", "deno", "java", "lua", "node", "npx", "perl", "php", "python", "python3", "py", "ruby",
    "uv", "uvx",
];

fn plain(name: &str) -> String {
    name.to_lowercase()
}

/// The member that looks like it changes something. Closing without saving is fine, and so is a
/// new empty document in our own hidden copy, which goes away with it.
pub fn changes(step: &Step) -> Option<&str> {
    if step.set.is_some() {
        return step.links.last().map(|l| l.name.as_str());
    }
    let unsaved = |a: &Arg| {
        *a == Arg::Bool(false)
            || *a == Arg::Number(0.0)
            || matches!(a, Arg::Name(n) if plain(n).contains("donotsave"))
    };
    step.links
        .iter()
        .find(|l| {
            let low = plain(&l.name);
            let word = CHANGING.iter().any(|c| {
                low.strip_prefix(c).is_some_and(|rest| {
                    rest.is_empty() || l.name[c.len()..].starts_with(char::is_uppercase)
                })
            });
            word && !(low == "close" && l.args.first().is_some_and(|a| unsaved(&a.1)))
        })
        .map(|l| l.name.as_str())
}

/// What the AI gives to a member that takes files.
pub fn files(step: &Step) -> impl Iterator<Item = (&str, &str)> {
    step.links
        .iter()
        .filter(|l| FILES.iter().any(|f| plain(&l.name).starts_with(f)))
        .filter_map(|l| match l.args.first() {
            Some((_, Arg::Given(name))) => Some((l.name.as_str(), name.as_str())),
            _ => None,
        })
}

pub fn object(name: &str) -> Result<(), String> {
    let low = plain(name);
    if OBJECTS.iter().any(|o| {
        low == *o
            || low
                .strip_prefix(o)
                .is_some_and(|rest| rest.starts_with('.'))
    }) || low.starts_with('{')
        || low.contains(':')
    {
        return Err(format!(
            "{name} can run commands or reach the whole system, so it isn't offered"
        ));
    }
    Ok(())
}

pub fn step(step: &Step) -> Result<(), String> {
    for link in &step.links {
        let low = plain(&link.name);
        if NEVER.contains(&low.as_str()) {
            return Err(format!(
                "`{}` reaches the program's own code or safety, so it isn't offered",
                link.name
            ));
        }
        if CODE.contains(&low.as_str())
            && link.args.iter().any(|a| {
                !matches!(
                    a.1,
                    Arg::Text(_) | Arg::Number(_) | Arg::Bool(_) | Arg::Skipped
                )
            })
        {
            return Err(format!(
                "`{}` runs code. What it runs has to be written in the file, not given by the AI",
                link.name
            ));
        }
    }
    let last = step
        .links
        .last()
        .map(|l| plain(&l.name))
        .unwrap_or_default();
    if (last.starts_with("formula") || last.starts_with("onaction"))
        && matches!(step.set, Some(Arg::Given(_)))
    {
        return Err(format!(
            "`{}` would let the AI write formulas or macros. Set `Value` instead",
            step.links.last().unwrap().name
        ));
    }
    Ok(())
}

pub fn command(name: &str, args: &[&str]) -> Result<(), String> {
    let low = plain(
        std::path::Path::new(name)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(name),
    );
    let low = low.strip_suffix(".exe").unwrap_or(&low);
    if low.ends_with(".bat") || low.ends_with(".cmd") || SHELLS.contains(&low) {
        return Err(format!(
            "{name} runs any command it is given, so it isn't offered"
        ));
    }
    // `python3.12` is python.
    let family = low.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    if (RUNNERS.contains(&low) || RUNNERS.contains(&family))
        && args
            .first()
            .is_none_or(|a| a.starts_with('-') || a.contains('{'))
    {
        return Err(format!(
            "{name} runs code, so its first argument has to be a file written here"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_only_from_the_file() {
        let ok = |s: &str| step(&s.parse().unwrap()).is_ok();
        assert!(
            ok("Run('Report')") && ok("Workbooks.Open({path})") && ok("Range({c}).Value = {v}")
        );
        for bad in [
            "Run({macro})",
            "ActiveWorkbook.FollowHyperlink({url})",
            "CreateObject({x})",
            "Range('A1').Formula2R1C1 = {f}",
            "run('A', {x})",
            "Evaluate({x})",
            "ActiveWorkbook.VBProject.Name",
            "Range('A1').Formula = {f}",
            "DoJavaScript({code})",
            "AutomationSecurity = 1",
            "DDEExecute(ch, 'x')",
            "DDEExecute(1, {x})",
            "RunCommand({x})",
            "DoCmd.RunSQL({x})",
            "Application.Run({macro}, 1)",
            "GetJSObject()",
            "doc.GetJSObject().app",
        ] {
            assert!(!ok(bad), "{bad}");
        }
    }

    #[test]
    fn sees_changes() {
        let what = |s: &str| changes(&s.parse().unwrap()).map(String::from);
        assert_eq!(what("book.SaveAs({p})").as_deref(), Some("SaveAs"));
        assert_eq!(what("x.Value = 1").as_deref(), Some("Value"));
        assert_eq!(what("book.Close()").as_deref(), Some("Close"));
        for fine in [
            "book.Close(false)",
            "book.Close(SaveChanges:=false)",
            "doc.Close(wdDoNotSaveChanges)",
            "Workbooks.Open({p}, 0, true)",
            "a.Address",
            "a.Settings",
            "a.Saved",
        ] {
            assert_eq!(what(fine), None, "{fine}");
        }
    }

    #[test]
    fn objects_and_commands() {
        assert!(object("Excel.Application").is_ok() && object("SAPI.SpVoice").is_ok());
        for bad in [
            "WScript.Shell",
            "wscript.shell.1",
            "Shell.Application",
            "MMC20.Application.1",
            "Scripting.FileSystemObject",
            "winmgmts:x",
            "{000}",
        ] {
            assert!(object(bad).is_err(), "{bad}");
        }
        assert!(
            command("ffprobe", &["{path}"]).is_ok()
                && command("python", &["tool.py", "{x}"]).is_ok()
        );
        for (c, a) in [
            ("cmd.exe", ["/c"]),
            ("PowerShell", ["-File"]),
            ("python", ["-c"]),
            ("python3.12", ["-c"]),
            ("node", ["{x}"]),
            ("x.bat", ["a"]),
            ("C:/Windows/System32/cmd.exe", ["a"]),
        ] {
            assert!(command(c, &a).is_err(), "{c}");
        }
    }
}
