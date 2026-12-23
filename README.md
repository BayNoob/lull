<div align="center">
  <img src="assets/lull-icon-128.png" width="112" height="112" alt="lull logo">
  <h1>lull</h1>
  <p><strong>Quiet syntax. Zero noise.</strong><br>
  A small scripting language built on a Rust bytecode compiler, stack VM, and embeddable core engine.</p>
  <p>
    <a href="https://baynoob.github.io/lull/"><strong>Documentation</strong></a> &middot;
    <a href="https://baynoob.github.io/lull/playground.html"><strong>Playground</strong></a> &middot;
    <a href="SPEC.md"><strong>Specification</strong></a> &middot;
    <a href="examples/main.lull"><strong>Examples</strong></a> &middot;
    <a href="https://github.com/BayNoob/lull/releases"><strong>Releases</strong></a> &middot;
    <a href="https://github.com/BayNoob/lull"><strong>GitHub</strong></a>
  </p>
  <p>
    <a href="https://baynoob.github.io/lull/"><img alt="Documentation" src="https://img.shields.io/badge/docs-online-5B4BFF?style=flat-square"></a>
    <a href="https://github.com/BayNoob/lull/releases"><img alt="Version 0.5.0" src="https://img.shields.io/badge/version-0.5.0-8B5CF6?style=flat-square"></a>
    <img alt="Rust std only" src="https://img.shields.io/badge/Rust-std%20only-FBBF24?style=flat-square&logo=rust&logoColor=1E1B4B">
    <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-99F6E4?style=flat-square"></a>
    <a href="SPEC.md"><img alt="Spec v0.5.0" src="https://img.shields.io/badge/spec-v0.5.0-312E81?style=flat-square"></a>
  </p>
</div>

`lull` (`.lull`) is a small programming language built from a **bytecode compiler + stack-based VM** and an embeddable core engine, written in Rust. The single source of truth is [`SPEC.md`](SPEC.md); this README is the user guide, and the full guide is published at **https://baynoob.github.io/lull/**. The current release is **0.5.0** (language specification **v0.5.0**). You can also try lull right in the browser at **https://baynoob.github.io/lull/playground.html** — the same compiler and VM compiled to WebAssembly, running in a sandbox.

- No external crate dependencies (only `std`).
- `crates/lull-core` never touches the outside world directly: all I/O goes through the `Host` trait.
- `task.spawn` / `task.thread` run on an isolated VM + `Channel`.
- `temp` variables are governed by an access quota (reads/writes).
- Standard library additions: `math`, `random`, virtual `import("json")` and Host-gated `import("fs")`, plus new String/Table methods.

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
Commands: check, --check, run, repl, disasm, --version (-V)
```

| Command | Description |
| --- | --- |
| `lull run <file.lull>` | Runs a program with `StdHost` (stdout/stdin, file modules, clock, sleep). |
| `lull check <file.lull>` | Performs lex + parse + `temp` pre-checks; prints `OK <file>` on success. |
| `lull --check <file.lull>` | Full editor/CI check: lex + parse + `temp` pre-checks + bytecode compilation, without executing; prints `OK <file>` or `Kind: message (line:col)` on stderr. |
| `lull disasm <file.lull>` | Prints the compiled bytecode in readable form. |
| `lull repl` | Opens an interactive session with a persistent global environment. |
| `lull --version`, `lull -V` | Prints `lull 0.5.0` and exits with code `0`. |

`lull check` and `lull --check` both exist on purpose: `check` is the lightweight syntax/`temp` pre-check, while `--check` additionally compiles the program to bytecode without running it, which is what editors and CI use to catch compiler-only errors.

Shorthand: if the single argument ends with `.lull`, `run` is assumed (`lull file.lull` ≡ `lull run file.lull`).

Exit codes: `0` success, `1` file/compile/runtime error, `2` usage error.

Examples:

```powershell
cargo run -p lull-cli -- run examples/main.lull
cargo run -p lull-cli -- check examples/main.lull
cargo run -p lull-cli -- --check examples/main.lull
cargo run -p lull-cli -- disasm examples/main.lull
cargo run -p lull-cli -- repl
cargo run -p lull-cli -- --version
```

### REPL

- Top-level `var` / `function` declarations persist globally for the whole session.
- The value of the last top-level expression statement is printed; `nil` results are not printed.
- Input is collected across lines with the `... ` continuation prompt until `{ ( [ ` or `#[[ ... ]]` is complete.
- Errors are written to `stderr` and the session continues; `exit` / `quit` or EOF closes the session.
- When standard input is not a TTY, the prompts (`lull> `, `... `) are not printed.

## VS Code extension

The [`editors/vscode-lull`](editors/vscode-lull) folder contains a VS Code extension for `.lull` files:

- Syntax highlighting (comments, strings and `{expr}` interpolation, numbers, keywords, types, user-defined type annotations, `temp.*`, `time.*`/`task.*`/`math.*`/`random.*`/`json.*`/`fs.*`, functions, operators)
- Autocomplete: keywords, types and document classes, built-in functions and their signatures, `time.`/`task.`/`temp.`/`math.`/`random.`/`json.`/`fs.`/`self.` members, error fields (`kind`, `message`, `line`, `file`, `trace`), methods after `.`, and variables/functions/parameters/classes in the document
- Hover signatures and descriptions; `#` and `#[[ ... ]]` comments, bracket matching, auto-closing, indentation
- Diagnostics from `lull --check` on open/type/save, with quick fixes for `case ==` and unknown types
- `lull: Run lull File` command (editor title Run button, command palette, `Ctrl+Alt+R`): saves the file and runs it in the integrated `lull` terminal
- Snippets: `fn`, `function`, `class`, `if`, `elseif`, `while`, `for`, `forin`, `loopdelay`, `repeat`, `switch`, `try`, `catch`, `task.thread`, `temp`/`tempvar`
- Extension icon and `.lull` language icon (`assets/lull-icon.*`, copied to `icons/`)
- The "lull Dark" color theme (selectable from the `Color Theme` list)

See `editors/vscode-lull/README.md` for installation details. Release builds attach `lull-0.5.0.vsix` to GitHub Releases; from a source checkout, quick paths (pick one):

```powershell
code --install-extension editors/vscode-lull/lull-0.5.0.vsix   # if packaged with vsce
Copy-Item -Recurse -Force .\editors\vscode-lull "$env:USERPROFILE\.vscode\extensions\lull-lang.lull-0.5.0"
```

Then run `Developer: Reload Window` in VS Code and open a `.lull` file. Set `lull.executablePath` in settings if `lull` is not on your `PATH`.

## Browser playground

The docs site includes a playground at **https://baynoob.github.io/lull/playground.html**. It runs the same compiler and stack VM compiled to WebAssembly through the `crates/lull-wasm` crate. The embedded Host is sandboxed: `input()`, user modules, `import("fs")`, real time/sleep, and `task.thread` are unavailable; output is capped at 500 lines / 64 KB and execution stops after 2,000,000 VM steps.

To rebuild the wasm artifact after changing `lull-core` or `lull-wasm`:

```powershell
rustup target add wasm32-unknown-unknown
powershell -ExecutionPolicy Bypass -File scripts\playground\build-playground.ps1
```

The script builds `lull-wasm` in release mode, copies it to `docs/assets/lull-playground.wasm`, and runs `scripts/playground/test-playground.js` with Node (which executes every playground sample plus sandbox and error-envelope checks). `cargo test -p lull-wasm` also runs host-side tests for the bridge.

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
- **Variables:** `var` is mutable, `val` is constant. At file and function scope the default scope is `local`; `local`/`private` and `global`/`public` are alias pairs, and `public`/`global` makes something global and exportable at top level. Type annotations are optional (`Number`, `String`, `Boolean`, `Table`, `Function`, `Class`, `Instance`, `Thread`, `Channel`, `Any`, `Nil`).
- **Functions / closures:** `function name(...) { ... }`, `function(...) { ... }` and 0-parameter `{ ... }` expressions; captured locals are shared as cells.
- **Classes:** `class { public var field = ...; public function init(...) { ... } }`; `self` is implicit in methods. Members default to **`private`**; `public` exposes them, and accessing a private member from outside raises `AccessError`.
- **If and loops:** `if cond [then] { ... } elseif cond [then] { ... } else { ... }`, `while cond [do] { ... }`, `loop(us)`, `repeat { ... } until condition`, `for i = 0, i < n, i++ [do] { ... }`, `for k, v in pairs(table) [do] { ... }` (`pairs` is only used in this special form). `then` after `if`/`elseif` and `do` after `while`/`for`/`for ... in pairs` are optional syntactic sugar with no semantic effect; `elseif` is the keyword for chained branches (`else if` is not valid syntax).
- **`switch`:** value mode and condition mode are both multi-match by default: every matching `case` runs in order until a `break`. A plain `break` exits only the innermost loop or switch. Optional same-line targets make it explicit: `break switch` exits the innermost enclosing `switch` (even from inside a loop), and `break loop` exits the innermost enclosing loop (skipping nested switches). In value mode each case is tested independently with shorthands such as `case >= 5`, `case 7`, or `case 10, 20`; `case == expr` is an accepted alternative spelling of `case expr`.
- **Error handling:** `try { ... } catch err { ... }`, plus typed/chained clauses such as `catch err: TempExpiredError { ... }`; the `err` table has `kind`, `message`, `line`, `file`, and `trace` fields. `err.trace` is a multiline `String` listing the call stack innermost first as `at <name> (<file>:<line>)`; non-matching typed catches rethrow with the original trace preserved.
- **`temp` quotas:** `temp(reads, writes) var x = ...`; `_` means unlimited. Helper forms: `temp.left(x)`, `temp.set(x, r, w)` (alias `temp.reset(x, r, w)`), `temp.add(x, dr, dw)`, `temp.lock(x)`. Running out of quota raises `TempExpiredError`; invalid usage raises `TempError`. Copying a temp (`var y = x`) or passing it to a function consumes one read each and produces an ordinary independent value with no shared quota (for example, 3 reads left becomes 2 after `var copy = x`, then 1 after `fn(x)`; writes to `y` or the parameter never affect the original temp). A local temp cannot be captured by a closure (compile-time `TempError` at the capture site, naming the declaration line in the message), while a global (`public`/`global`) temp referenced inside functions and closures is quota-checked on every reference. Helper calls do not consume quota.
- **User-defined class types:** a class value is a valid type annotation (`function f(x: Fighter)`); at runtime an instance of that class is required, otherwise a `TypeError` is raised.
- **Modules:** `import("file.lull")` (the extension is added automatically); `public`/`global` members are returned as a table, and a module runs once. `import("json")` and `import("fs")` are built-in virtual modules: `json.parse/stringify` (strict JSON, round-trips `null`, compact or pretty output) and Host-gated `fs.read/write/append/exists/remove/listDir/mkdir`.
- **Concurrency:** `task.channel()`, `task.spawn(...)`, `task.thread(...)`; threads are managed with `start()`, `join()`, `cancel()`, `status()`, `error()`. `task.thread(fn, ...)` returns a `"ready"` handle that must be started with `.start()`; `task.spawn(fn, ...)` starts the worker automatically before returning the handle (it may already have finished). `ch.tryRecv()` is non-blocking and returns `nil` when the channel is empty, or the queued value when non-empty. `status()` returns `"ready"`, `"running"`, `"done"`, `"failed"`, or `"cancelled"`: a thread with an uncaught error ends as `"failed"`, `.error()` returns its error table permanently (or `nil` otherwise), and `join()` still rethrows the stored error once so `try/catch` can catch it.
- **Built-ins:** `print`, `input`, `toString`, `toNumber`, `typeof`, `error`, `time.clock/os/date/wait/sleep`, `math.*`, `random.*`, and methods (`len`, `upper`, `lower`, `trim`, `contains`, `split`, `slice`, `replace`, `startsWith`, `endsWith`, `push`, `pop`, `hasKey`, `remove`, `join`, `reverse`, `sort`, `copy`, `floor`, `ceil`, `abs`, etc.).

## Embedding in Rust

`crates/lull-core` can be used directly as a library. It is not published on crates.io; depend on it with a `path` (local checkout) or `git` dependency:

```toml
[dependencies]
lull-core = { path = "../lull/crates/lull-core" }   # or: git = "https://github.com/BayNoob/lull"
```

Working example: [`examples/embed_rust/src/main.rs`](examples/embed_rust/src/main.rs).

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
crates/lull-core/       Lexer, parser, AST, bytecode compiler, VM, stdlib, JSON, Host, task
crates/lull-cli/        lull command line (run, check, --check, disasm, repl, --version) and StdHost
crates/lull-wasm/       WebAssembly bridge for the browser playground (lull-core + sandboxed Host)
docs/                   Documentation site and browser playground (playground.html, assets/lull-playground.wasm)
examples/main.lull      End-to-end language example (with math_util.lull)
examples/dungeon_lite.lull Example game-like program using classes, JSON, random and math
examples/math_util.lull Example module
examples/bench.lull     Micro-benchmark script
examples/embed_rust/    Rust embedding example
editors/vscode-lull/    VS Code extension (highlighting, diagnostics, run, snippets, theme)
assets/                 lull icon master (SVG, PNG, multi-resolution ICO)
scripts/windows/        Inno Setup installer script, per-user .lull association scripts, double-click runner
scripts/playground/     Build script and smoke test for the WebAssembly playground
skills/                 AI/agent development workflow and test matrix (project tooling, not a language feature)
.github/workflows/      CI release workflow (tag-driven Windows setup.exe, portable zip, VSIX)
SPEC.md                 Language specification (single source of truth)
```

## Install on Windows, Linux and macOS

### Download the release artifacts

Every `v*` release attaches Windows, Linux, and macOS builds to [GitHub Releases](https://github.com/BayNoob/lull/releases):

**Windows**
- `lull-0.5.0-windows-x64-setup.exe` — per-user Inno Setup installer; no administrator rights required. Installs `lull.exe`, the icon, README, LICENSE, and the double-click runner into `%LOCALAPPDATA%\Programs\lull`, adds that folder to the current user's `PATH` (without duplicating entries) and removes it on uninstall. An enabled-by-default task registers `.lull` files with the lull icon and the pause-on-exit runner; the normal CLI (`lull file.lull`) never pauses. An optional task installs the bundled `lull-0.5.0.vsix` when the `code` command is on `PATH`.
- `lull-0.5.0-windows-x64.zip` — portable archive containing `lull.exe`, `assets/lull-icon.ico`, `scripts/windows/*`, `README.md`, and `LICENSE`; extract it and run `lull.exe`, or run the bundled association script if desired.
- `lull-0.5.0.vsix` — VS Code extension package.

**Linux x64 (Debian, Ubuntu, Arch, generic)**
- `lull-0.5.0-linux-x64.tar.gz` — statically linked musl binary with `README.md` and `LICENSE`; extract it and put `lull` on your `PATH` (for example `tar -xzf lull-0.5.0-linux-x64.tar.gz && sudo install -m 755 lull /usr/local/bin/lull`). Works across x86_64 Linux distributions, including Debian/Ubuntu and Arch.
- `lull_0.5.0_amd64.deb` — Debian/Ubuntu package; install with `sudo dpkg -i lull_0.5.0_amd64.deb` (or `sudo apt install ./lull_0.5.0_amd64.deb`).
- `PKGBUILD` — Arch Linux build recipe. Download it together with `lull-0.5.0-linux-x64.tar.gz` into one folder and run `makepkg -si`.

**macOS**
- `lull-0.5.0-macos-arm64.tar.gz` — Apple Silicon build; extract and run `./lull`, or move it onto your `PATH`.
- `lull-0.5.0-macos-x64.tar.gz` — Intel build; same usage.
- macOS binaries are not code-signed or notarized in this release. On first launch Gatekeeper may block them; allow the binary under System Settings → Privacy & Security → Open Anyway, or run `xattr -d com.apple.quarantine ./lull` after extracting.

Alternatively, build from source with `cargo build --release` and use the manual scripts below on Windows.

### Manual scripts (from source)

`scripts/windows/install-lull-windows.ps1` registers `.lull` files for the current user (no admin rights, keys under `HKCU:\Software\Classes`) with the lull icon and double-click runner. The runner opens a console that stays open on exit; the normal CLI (`lull file.lull`) never pauses.

```powershell
cargo build --release
powershell -ExecutionPolicy Bypass -File scripts\windows\install-lull-windows.ps1
powershell -ExecutionPolicy Bypass -File scripts\windows\uninstall-lull-windows.ps1  # to undo
```

- `assets/lull-icon.svg` is the master; `assets/lull-icon.png` (256x256), `assets/lull-icon-128.png` (128x128) and `assets/lull-icon.ico` (16/32/48/64/128/256) are generated from it.
- Explorer uses the registered `DefaultIcon` (`assets/lull-icon.ico`). The CLI build also attempts to embed `assets/lull-icon.ico` into `lull.exe` through `crates/lull-cli/build.rs` whenever a Windows resource compiler (`rc` or `windres`) is available; if neither tool is present the build succeeds without embedding the icon.

## Tests and quality gate

```powershell
cargo check --workspace --all-targets
cargo test --workspace
```

- Includes unit, parser, VM, class/control/fn/module/task, REPL, CLI and `examples/main.lull` end-to-end output tests.
- `lull-core/src` never uses `println!`/`std::fs`/`std::io::stdin` directly.
- See [`skills/lull-tests/SKILL.md`](skills/lull-tests/SKILL.md) for the test matrix.

## Benchmarks

Micro-benchmark (`examples/bench.lull`):

```powershell
cargo run --release -p lull-cli -- run examples/bench.lull
```

`examples/bench.lull` compares a 100,000-iteration normal `var` loop with a `temp` loop. Sample release measurements (vary by hardware): normal loop ~0.02 s, `temp` loop ~0.04 s; the normal variable path pays no `temp` or lock cost.

Release benchmark comparison against **CPython 3.10.6** (median of 3 back-to-back runs on Windows 10 Home, AMD Ryzen 5 5600, release build of `lull` 0.4.3; `bench.lull` and `bench.py` from the workspace benchmark suite). All checksums matched between implementations:

| Benchmark | lull 0.4.3 (ms) | CPython 3.10.6 (ms) |
| --- | ---: | ---: |
| `arith_loop` (500,000 iterations) | 32.73 | 53.80 |
| `sieve_100k` (primes up to 100,000) | 21.40 | 31.82 |
| `fib(28)` (recursive, ~1.03M calls) | 83.59 | 72.65 |
| `map_churn` (50,000 writes / 2,000 reads) | 15.72 | 13.74 |
| `class_100k` (10,000 objects, 100,000 calls) | 35.73 | 30.29 |
| 1T vs 4T scaling (2,000,000 iterations) | 128.34 (1T) vs 45.31 (4T) | — (`bench.py` has no threaded case) |

These numbers are machine- and load-dependent; treat them as a rough snapshot, not a guarantee. The 4-thread case used four isolated VM threads coordinated over a `task.channel()` and produced the same checksum as the single-threaded run.

## Scope

The v0.5.0 scope is complete: `math` and `random` tables, virtual `json` and Host-gated `fs` modules, new String/Table methods, `err.trace`, thread `"failed"` status with `.error()`, `break loop` / `break switch`, Windows icon embedding (best effort), CLI/docs/editor updates, and tests.

Beyond v0.5.0 (`SPEC.md` §15): JIT/native compilation, typed fast opcode dispatch, a dynamic plugin loader, class inheritance, LSP / fuller VS Code integration, and an `http` stdlib.
