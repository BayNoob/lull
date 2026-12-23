# `lull` Project Rules and Agent Workflow

This repo is the from-scratch Rust bytecode VM + embeddable engine for the **`lull` (`.lull`)** programming language.
The single source of truth is **`SPEC.md`**.

## Hard Prohibitions
- **Language rule:** Everything related to `lull` must be written in **English** — docs (`README.md`, `SPEC.md`, `AGENTS.md`, `skills/`, `.opencode/agents/`), code comments, identifiers, user-facing strings, CLI output, error messages, tests, examples, VS Code extension strings, release notes and assets. No Turkish text anywhere in the repo.
- **NEVER** use the global `@roblox` and `@blender` subagents in this project (they are for Studio/Blender).
- Do not invent syntax that is not in `SPEC.md`; if you see an ambiguity or contradiction, ask the user before writing code.
- Do not write a tree-walking interpreter — build a **bytecode compiler + stack VM** directly.
- Do not use `println!`, `std::fs`, `std::io::stdin` or a global variable lock (`Mutex`) directly inside `crates/lull-core`; all external I/O goes through the `Host` trait.
- Do not use a global `Arc<Mutex<...>>` for every variable access; `task` runs with an isolated VM + `Channel`.
- Do not move on to the next phase while `cargo test` is red; do not add unnecessary dependencies (crates) — complete the current release with only `std` if possible.

## Mandatory Skill Files (Read the Relevant One Before Every Task)
- Lexer / parser / AST / token work: `skills/lull-parser/SKILL.md`
- Bytecode compiler / VM / `Table` / `temp` / `class` / `Host` / `task` work: `skills/lull-vm/SKILL.md`
- Tests, failure scenarios, phase closure and benchmarks: `skills/lull-tests/SKILL.md`

## Project-Specific Subagent Team (`.opencode/agents/`)
- `@lull-arch` (`freecode/free`, read-only): Architecture, opcode design, edge cases and task breakdown.
- `@lull-vm` (`freecode/muse-ember`): Implements Rust code and tests against clear task items.
- `@lull-qa` (`freecode/free`, read-only): Audits parser traps, VM stack balance, memory/thread bugs and `SPEC.md` compliance.

> Note: If the subagents do not show up as `@lull-*` in the UI, apply the same division of work in the main agent and do not write code without reading the relevant `skills/*/SKILL.md`.

## Phase Gates (At the End of Every Phase: `cargo test` + `cargo check --workspace` Green)
- **Phase 0:** Environment verification (`cargo`/`rustc`), Cargo workspace (`crates/lull-core`, `crates/lull-cli`), `@lull-arch` architecture and opcode plan.
- **Phase 1:** Token + lexer + AST + parser + `lull check` + parser unit tests (including negative syntax tests).
- **Phase 2:** Bytecode compiler + disassembler (`lull disasm`) + core stack VM (locals, globals, ops, `String + String`, dual-storage `Table`, `temp` special opcodes, `switch` multi-match + `break`, all loops, `try/catch err`).
- **Phase 3:** Functions/closures/upvalues + `class` (`self`, `init`, `public`/`private`) + `import()` cache/cycle + `Host` trait + `StdHost` + `Engine::register_native` & `register_fn` + `time` + `task` (isolated VM + `channel`).
- **Phase 4:** CLI (`run`, `check`, `repl`, `disasm`), `examples/main.lull` end-to-end integration test, Rust embedding example, basic performance micro-benchmark and `@lull-qa` closing audit.

## Delivery Report
At the end of each phase, briefly write:
1. Changed/added files
2. `cargo test` output summary (passed/failed test counts)
3. Remaining risks or `SPEC.md` questions
4. Starting check for the next phase
