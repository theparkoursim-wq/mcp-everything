<div align="center">

# mcp-everything

**Give your AI a few safe tools of a program you already have.**<br>
Excel, Word, git, ffmpeg, or the one only you use. One JSON file for each program, no code to write.

[Install](#install) · [How it works](#how-it-works) · [What an AI can't do](#what-an-ai-cant-do) · [Limits](#limits) · [En español](#en-español)

[![test](https://github.com/theparkoursim-wq/mcp-everything/actions/workflows/test.yml/badge.svg)](https://github.com/theparkoursim-wq/mcp-everything/actions/workflows/test.yml)
![One Rust program, 0.7 MB](https://img.shields.io/badge/one_Rust_program-0.7_MB-1B1B1B)
![MIT](https://img.shields.io/badge/license-MIT-A62B00)

<img src="docs/demo.webp" width="880" alt="A wall of hardware shop drawers with program names. The Excel drawer opens and shows six tools; three of them are marked: only if you allow changes. The tool read_cells gives back a small table. Then the git drawer opens and shows two commits">

</div>

Many Windows programs can be driven from outside, and most of them describe every member they have. Command line tools can be driven too. What is missing is the piece in between: something that reads that description, lets you pick five good tools out of thousands of members, and keeps the AI to those five.

This is that piece. It comes with a skill, so you can just ask Claude: *"connect Excel so you can read my price lists"*.

## Install

In Claude Code:

```
/plugin marketplace add theparkoursim-wq/mcp-everything
/plugin install mcp-everything@mcp-everything
```

Then download the program for your system from [Releases](https://github.com/theparkoursim-wq/mcp-everything/releases) and put it in a folder of your PATH, or build it:

```
cargo install --git https://github.com/theparkoursim-wq/mcp-everything --locked
```

You can use it without the skill, and with any app that speaks [MCP](https://modelcontextprotocol.io). To start with Excel, download [`examples/excel.json`](examples/excel.json) and run `mcp-everything config excel.json`. It prints the lines to paste into your app's settings.

## How it works

**1. See which programs have a door.**

```
> mcp-everything doors excel
  Excel.Application                  excel.exe  and 17 more
```

**2. Read what one offers.** This comes from the program's own description. Nothing is started.

```
> mcp-everything look Excel.Application Workbooks opentext
Workbooks
  OpenText(Filename: text, Origin?, StartRow?, DataType?, TextQualifier?: XlTextQualifier, …)
```

**3. Name the tools.** A step walks from member to member. Values in braces come from the AI.

```json
{
  "name": "read_cells",
  "about": "The values of some cells, as rows. Formulas come as their result.",
  "changes": false,
  "takes": {
    "path":  { "type": "file", "about": "Full path of the workbook", "ends": [".xlsx"] },
    "sheet": { "type": "text", "about": "Name of the sheet" },
    "cells": { "type": "text", "about": "Such as B2 or A1:F50" }
  },
  "steps":   ["let book = Workbooks.Open({path}, 0, true)", "book.Worksheets({sheet}).Range({cells}).Value"],
  "finally": ["book.Close(false)"]
}
```

**4. Check it before anything runs.** Misspell a member and it says so:

```
> mcp-everything check excel.json
read_cells: Workbooks has no `Opne`. Did you mean Open?
```

**5. Serve it.** The program starts hidden at the first call and stays ready. On the computer this was made on, the first answer from Excel took 4 seconds and the next ones about 0.1.

A command works the same way, with `args` in place of `steps`. See [`git.json`](examples/git.json) and [`ffprobe.json`](examples/ffprobe.json), and the [full format](skills/mcp-everything/references/format.md).

## What an AI can't do

- **Call anything that isn't in your file.** There is no "run this" tool.
- **Change things, unless you say so.** Tools that change something are hidden until you start the server with `--allow-changes`.
- **Turn a value into an instruction.** Values go in as values, after the step was read. Commands get a list of arguments and no shell. Text that starts like a formula or an option is refused.
- **Set off macros.** When a program opens Excel for you, Excel runs the macros in the files by default. Here they are off.
- **Touch your open windows.** It works in a hidden copy of its own, and closes only that one. If the program can't have two copies, it stops and tells you.
- **Leave things behind.** If the AI app crashes, the hidden copy closes with it. If the program asks something in a window that nobody sees, it is closed when the time is up.
- **Reach other computers through a `file` or `folder` value**, or files outside the folders you name with `under`. Plain `text` values aren't checked for this.

Objects and commands made for running anything (`WScript.Shell`, `cmd`, `powershell`…) are refused.

## Limits

- **Desktop programs on Windows only**, and only those with an automation door. `doors` lists yours. Commands work on Windows, macOS and Linux.
- **The list of refused members is a net, not a wall.** A program can have a member that runs code and that nobody has listed. You decide what goes in the file.
- **The AI reads what is in your files**, and a file can hold text written to mislead it. Don't combine strangers' files with tools that send or delete.
- With `use_open`, which works in your own window, a step that waits for you isn't stopped.
- Tested with real copies of Excel and Word, and with git and ffprobe. Other programs should work the same way. If one doesn't, [open an issue](https://github.com/theparkoursim-wq/mcp-everything/issues) with what `check` says.

## Something else may fit better

- One program, in depth: look for its own server first, such as [mcp-server-excel](https://github.com/sbroenne/mcp-server-excel).
- A web API with an OpenAPI file: [openapi-mcp-server](https://github.com/janwilmake/openapi-mcp-server).
- A program with no door at all: [Windows-MCP](https://github.com/CursorTouch/Windows-MCP) reads the screen and clicks.
- Every option of a command at once: [any-cli-mcp-server](https://github.com/eirikb/any-cli-mcp-server) makes the tools from `--help`.

This isn't the [Everything server](https://github.com/modelcontextprotocol/servers/tree/main/src/everything) that the MCP project uses for tests, nor a tool for the Everything file search.

## Build and test

```
cargo test
cargo test -- --ignored    # also starts hidden copies of Excel and Word
```

It speaks MCP 2026-07-28 and the four versions before it.

## En español

Dale a tu IA unas pocas herramientas seguras de un programa que ya tienes: Excel, Word, git o el que solo usas tú. Escribes un archivo JSON por programa (o se lo pides a Claude con la skill incluida) y listo.

`mcp-everything doors` te dice qué programas de tu computador se pueden conectar, `look` te enseña lo que ofrece cada uno sin abrirlo, `check` revisa tu archivo contra el programa real y `serve` lo conecta. La IA solo puede usar lo que pusiste en el archivo, y no puede cambiar nada si no lo permites con `--allow-changes`. Trabaja en una copia oculta, con las macros apagadas, y no toca tus ventanas abiertas.

Los programas de escritorio solo funcionan en Windows. Los comandos funcionan también en macOS y Linux.

## License

[MIT](LICENSE)
