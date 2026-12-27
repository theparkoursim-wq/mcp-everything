# The connection file

```json
{
  "name": "excel",
  "about": "What this connection is for and which tool comes first.",
  "program": { "object": "Excel.Application", "start": ["DisplayAlerts = false"] },
  "tools": [
    {
      "name": "read_cells",
      "about": "The values of some cells, as rows.",
      "changes": false,
      "takes": {
        "path": { "type": "file", "about": "Full path of the workbook", "ends": [".xlsx"] },
        "sheet": { "type": "text", "about": "Name of the sheet" },
        "cells": { "type": "text", "about": "Such as B2 or A1:F50" }
      },
      "steps": [
        "let book = Workbooks.Open({path}, 0, true)",
        "book.Worksheets({sheet}).Range({cells}).Value"
      ],
      "finally": ["book.Close(false)"]
    }
  ]
}
```

## program

| | |
|---|---|
| `object` | The name from `doors`, such as `Word.Application`. Windows only. |
| `start` | Steps to take once, when it starts. Turn its questions off here: nobody sees the window. |
| `use_open` | `true` works in the window that the person has open, instead of a hidden copy. Only when that is the point. Nothing stops a step that waits there. |
| `command` | Instead of `object`: a program in PATH, or its full path. |

## tools

| | |
|---|---|
| `changes` | Has to be there. `true` hides the tool unless the person starts the server with `--allow-changes`. |
| `takes` | What the AI gives. Everything listed has to be used. |
| `steps`, `finally` | For an object. The answer is what the last step gives. `finally` runs even if a step failed. |
| `args`, `input` | For a command: its arguments, and text for its standard input. |
| `seconds` | How long it may take. 60 if missing. |

## takes

`type` is one of `text`, `number`, `whole number`, `yes or no`, `table` (rows of the same length), `file` (exists), `new file` (doesn't exist yet) and `folder`. `about` is required. Also:

- `optional`: may be left out
- `enum`: a list of the only values allowed
- `minimum`, `maximum`: for numbers
- `ends`: endings that a file may have
- `under`: folders that a file has to be in
- `any_start`: text may start with `=`, `+`, `-`, `@` (object) or `-`, `@`, `/` (command). They are refused by default, because Excel would read a formula and a command would read an option.

## Steps

A step walks from the program, or from something kept earlier, one member at a time.

| | |
|---|---|
| `Workbooks.Open({path}, 0, true)` | call, with what the AI gave as a value |
| `Workbooks.Open({path}, ReadOnly:=true)` | by name. After the first name, all have one |
| `Open({path}, , true)` | nothing in the middle |
| `let book = ...` | keep an object for the next steps |
| `sheet.Name = {name}` | set. Needs `changes` |
| `book.Worksheets[].Name` | one for each item, as a list |
| `SaveAs({path}, xlOpenXMLWorkbook)` | the program's own constants |
| `Resize({rows.rows}, {rows.columns})` | the size of a table that the AI gave |

Values are `'text'`, numbers, `true`, `false`. There is no arithmetic, no `if` and no nesting: keep the inner thing with `let` first.

## Command arguments

`"args": ["-C", "{folder}", "log", "--max-count={many}", ["--grep={word}"]]`

Each entry is one argument, whatever is inside it. No shell reads it. An entry in its own list is left out when an optional value in it is missing.

## What is refused

- Objects that run commands or reach every file (`WScript.Shell`, `Shell.Application`, `Scripting.FileSystemObject`...), and shells as commands.
- Members that run code (`Run`, `Evaluate`, `DoJavaScript`...) with anything from the AI in them. With fixed words in the file they are allowed.
- The program's macro editor, and formulas written by the AI.
- Files on other computers.
