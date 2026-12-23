<div align="center">
  <img src="assets/lull-icon-128.png" width="112" height="112" alt="lull logo">
  <h1>lull</h1>
  <p><strong>Quiet syntax. Zero noise.</strong><br>
  A small scripting language built on a Rust bytecode compiler, stack VM, and embeddable core engine.</p>
  <p>
    <a href="https://baynoob.github.io/lull/"><strong>Documentation</strong></a> &middot;
    <a href="SPEC.md"><strong>Specification</strong></a> &middot;
    <a href="examples/main.lull"><strong>Examples</strong></a> &middot;
    <a href="https://github.com/BayNoob/lull"><strong>GitHub</strong></a>
  </p>
  <p>
    <a href="https://baynoob.github.io/lull/"><img alt="Documentation" src="https://img.shields.io/badge/docs-online-5B4BFF?style=flat-square"></a>
    <img alt="Rust std only" src="https://img.shields.io/badge/Rust-std%20only-FBBF24?style=flat-square&logo=rust&logoColor=1E1B4B">
    <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-99F6E4?style=flat-square"></a>
    <a href="SPEC.md"><img alt="Spec v0.1" src="https://img.shields.io/badge/spec-v0.1-312E81?style=flat-square"></a>
  </p>
</div>

`lull` (`.lull`) is a small programming language built from a **bytecode compiler + stack-based VM** and an embeddable core engine, written in Rust. The single source of truth is [`SPEC.md`](SPEC.md); this README is the user guide, and the full guide is published at **https://baynoob.github.io/lull/**.

- No external crate dependencies (only `std`).
- `crates/lull-core` never touches the outside world directly: all I/O goes through the `Host` trait.
- `task.spawn` / `task.thread` run on an isolated VM + `Channel`.
- `temp` variables are governed by an access quota (reads/writes).

## Requirements and build

A Rust toolchain (`cargo` + `rustc`) is all you need.

```powershell
cargo build
cargo test --workspace
```

Release build:

```powershell
cargo build --release
```

## CLI usage

```text
lull <command> <file.lull>
Commands: check, --check, run, repl, disasm
```

| Command | Description |
| --- | --- |
| `lull run <file.lull>` | Runs a program with `StdHost` (stdout/stdin, file modules, clock, sleep). |
| `lull check <file.lull>` | Performs lex + parse + `temp` pre-checks; prints `OK <file>` on success. |
| `lull --check <file.lull>` | Fast editor/CI check: lex + parse + `temp` pre-checks + bytecode compilation, without executing; prints `OK <file>` or `Kind: message (line:col)` on stderr. |
| `lull disasm <file.lull>` | Prints the compiled bytecode in readable form. |
| `lull repl` | Opens an interactive session with a persistent global environment. |

Shorthand: if the single argument ends with `.lull`, `run` is assumed (`lull file.lull` ≡ `lull run file.lull`).

Exit codes: `0` success, `1` file/compile/runtime error, `2` usage error.

Examples:

```powershell
cargo run -p lull-cli -- run examples/main.lull
cargo run -p lull-cli -- check examples/main.lull
cargo run -p lull-cli -- --check examples/main.lull
cargo run -p lull-cli -- disasm examples/main.lull
cargo run -p lull-cli -- repl
```

### REPL

- Top-level `var` / `function` declarations persist globally for the whole session.
- The value of the last top-level expression statement is printed; `nil` results are not printed.
- Input is collected across lines with the `... ` continuation prompt until `{ ( [ ` or `#[[ ... ]]` is complete.
- Errors are written to `stderr` and the session continues; `exit` / `quit` or EOF closes the session.
- When standard input is not a TTY, the prompts (`lull> `, `... `) are not printed.

## VS Code extension

The [`editors/vscode-lull`](editors/vscode-lull) folder contains a VS Code extension for `.lull` files:

- Syntax highlighting (comments, strings and `{expr}` interpolation, numbers, keywords, types, user-defined type annotations, `temp.*`, `time.*`/`task.*`, functions, operators)
- Autocomplete: keywords, types and document classes, built-in functions and their signatures, `time.`/`task.`/`temp.`/`self.` members, methods after `.`, and variables/functions/parameters/classes in the document
- Hover signatures and descriptions; `#` and `#[[ ... ]]` comments, bracket matching, auto-closing, indentation
- Diagnostics from `lull --check` on open/type/save, with quick fixes for `case ==` and unknown types
- `lull: Run lull File` command (editor title Run button, command palette, `Ctrl+Alt+R`): saves the file and runs it in the integrated `lull` terminal
- Snippets: `fn`, `function`, `class`, `if`, `elseif`, `while`, `for`, `forin`, `loopdelay`, `repeat`, `switch`, `try`, `catch`, `task.thread`, `temp`/`tempvar`
- Extension icon and `.lull` language icon (`assets/lull-icon.*`, copied to `icons/`)
- The "lull Dark" color theme (selectable from the `Color Theme` list)

See `editors/vscode-lull/README.md` for installation details; quick paths (pick one):

```powershell
code --install-extension editors/vscode-lull/lull-0.4.1.vsix   # if packaged with vsce
Copy-Item -Recurse -Force .\editors\vscode-lull "$env:USERPROFILE\.vscode\extensions\lull-lang.lull-0.4.1"
```

Then run `Developer: Reload Window` in VS Code and open a `.lull` file. Set `lull.executablePath` in settings if `lull` is not on your `PATH`.

## Language at a glance

For the full syntax and semantics, see [`SPEC.md`](SPEC.md) and the end-to-end example [`examples/main.lull`](examples/main.lull).

```lull
#[[
  multi-line comment
]]
var name: String = "lull"
val version: Number = 1

public function square(n: Number): Number {
    return n * n
}

print("{name} {version} -> {square(9)}")
```

Key points:

- **Strings:** escapes `\n`, `\t`, `\r`, `\"`, `\\`, `\{`, `\}`; `{expr}` interpolation inserts the value using `toString` rules, for example `"score: {score}"` or nested `"outer: {"inner {x}"}"`; table literals and braces work inside `{ ... }`. Interpolations are single-line; empty or unterminated interpolations and unescaped `}` are syntax errors.
- **Variables:** `var` is mutable, `val` is constant; `public`/`global` makes something global and exportable at top level. Type annotations are optional (`Number`, `String`, `Boolean`, `Table`, `Function`, `Class`, `Instance`, `Thread`, `Channel`, `Any`, `Nil`).
- **Functions / closures:** `function name(...) { ... }`, `function(...) { ... }` and 0-parameter `{ ... }` expressions; captured locals are shared as cells.
- **Classes:** `class { public var field = ...; public function init(...) { ... } }`; `self`, `public`/`private` access control.
- **Tables:** `[1, 2, name = "x", ("key") = 3]`; access via `table.name`, `table.(0)`, `table.("0")`, assignment via `table.name = ...`. The `0` (Number) and `"0"` (String) keys are distinct.
- **Loops:** `while`, `loop(us)`, `repeat { ... } until condition`, `for i = 0, i < n, i++ { ... }`, `for k, v in pairs(table) { ... }` (`pairs` is only used in this special form).
- **`switch`:** value or condition mode; in condition mode every matching `case` runs, and `break` only exits the innermost `switch`.
- **Error handling:** `try { ... } catch err { ... }`, plus typed/chained clauses such as `catch err: TempExpiredError { ... }`; the `err` table has `kind`, `message`, `line`, and `file` fields.
- **`temp` quotas:** `temp(reads, writes) var x = ...`; `_` means unlimited. Helper forms: `temp.left(x)`, `temp.set(x, r, w)` (alias `temp.reset(x, r, w)`), `temp.add(x, dr, dw)`, `temp.lock(x)`. Running out of quota raises `TempExpiredError`; invalid usage raises `TempError`.
- **User-defined class types:** a class value is a valid type annotation (`function f(x: Fighter)`); at runtime an instance of that class is required, otherwise a `TypeError` is raised.
- **Modules:** `import("file.lull")` (the extension is added automatically); `public`/`global` members are returned as a table, and a module runs once.
- **Concurrency:** `task.channel()`, `task.spawn(...)`, `task.thread(...)`; threads are managed with `start()`, `join()`, `cancel()`, `status()`.
- **Built-ins:** `print`, `input`, `toString`, `toNumber`, `typeof`, `error`, `time.clock/os/date/wait/sleep` and methods (`len`, `upper`, `lower`, `trim`, `contains`, `push`, `pop`, `hasKey`, `remove`, `floor`, `ceil`, `abs`, etc.).

## Embedding in Rust

`crates/lull-core` can be used directly as a library. Working example: [`examples/embed_rust/src/main.rs`](examples/embed_rust/src/main.rs).

```powershell
cargo run -p lull-embed-example
```

What the example demonstrates:

- A custom `Host` implementation (virtual I/O, module access, clock),
- Registering a typed Rust function with `Engine::register_fn`,
- Registering a raw native function with `Engine::register_native`,
- Setting a step limit (sandbox) with `Engine::with_max_steps`,
- `Engine::run(source, source_name)` and `Engine::repl_session()`.

Expected output:

```text
[lull] calc=86
embed ok: result=86
sandbox: step limit triggered (RuntimeError)
```

## Project structure

```text
crates/lull-core/       Lexer, parser, AST, bytecode compiler, VM, stdlib, Host, task
crates/lull-cli/        lull command line (run, check, --check, disasm, repl) and StdHost
examples/main.lull      End-to-end language example (with math_util.lull)
examples/math_util.lull Example module
examples/bench.lull     Micro-benchmark script
examples/embed_rust/    Rust embedding example
editors/vscode-lull/    VS Code extension (highlighting, diagnostics, run, snippets, theme)
assets/                 lull icon master (SVG, PNG, multi-resolution ICO)
scripts/windows/        Per-user .lull file association scripts + double-click runner
skills/                 Agent workflow and quality standards
SPEC.md                 Language specification (single source of truth)
```

## Windows file association and icon

`scripts/windows/install-lull-windows.ps1` registers `.lull` files for the current user (no admin rights, keys under `HKCU:\Software\Classes`) with the lull icon and double-click runner. The runner opens a console that stays open on exit; the normal CLI (`lull file.lull`) never pauses.

```powershell
cargo build --release
powershell -ExecutionPolicy Bypass -File scripts\windows\install-lull-windows.ps1
powershell -ExecutionPolicy Bypass -File scripts\windows\uninstall-lull-windows.ps1  # to undo
```

- `assets/lull-icon.svg` is the master; `assets/lull-icon.png` (256x256), `assets/lull-icon-128.png` (128x128) and `assets/lull-icon.ico` (16/32/48/64/128/256) are generated from it.
- Explorer uses the registered `DefaultIcon` (`assets/lull-icon.ico`). The `lull.exe` binary itself is not icon-embedded: no `windres`/`rc` resource compiler or cached `winres` crate is available in this environment, so embedding was skipped and documented instead.

## Tests and quality gate

```powershell
cargo check --workspace --all-targets
cargo test --workspace
```

- Includes unit, parser, VM, class/control/fn/module/task, REPL, CLI and `examples/main.lull` end-to-end output tests.
- `lull-core/src` never uses `println!`/`std::fs`/`std::io::stdin` directly.
- See [`skills/lull-tests/SKILL.md`](skills/lull-tests/SKILL.md) for the test matrix.

## Micro-benchmark

```powershell
cargo run --release -p lull-cli -- run examples/bench.lull
```

`examples/bench.lull` compares a 100,000-iteration normal `var` loop with a `temp` loop. Sample release measurements (vary by hardware): normal loop ~0.02 s, `temp` loop ~0.04 s; the normal variable path pays no `temp` or lock cost.

## Scope

The v0.1 scope is complete (Phases 0–4). The v0.2+ roadmap (`SPEC.md` §15): JIT/native compilation, typed fast opcode dispatch, a dynamic plugin loader, class inheritance, LSP / fuller VS Code integration, and `fs`/`json`/`http` stdlib.
