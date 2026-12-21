---
name: lull-tests
description: lull phase gates, golden test matrix, negative error tests and benchmark rules.
---
# Skill: `lull` Test and Verification Standards

At the close of every feature or phase, the following test classes must be present **in full** in `cargo test --workspace`:

## 1. Mandatory Negative (Error) Tests
- `data.0` -> `SyntaxError`
- `data[0]` -> `SyntaxError`
- `var t = [name: "x"]` -> `SyntaxError` (`=` must be used)
- `0 =! 0` -> `SyntaxError` (`!=` must be used)
- `"a" + 1` -> `TypeError`
- `val x = 1; x = 2` -> `MutabilityError`
- `loop("abc") {}` -> `TypeError`, `loop(-5) {}` -> `ValueError`
- `temp.left(normalVar)` -> `TempError`
- Reading/writing an exhausted `temp` -> `TempExpiredError`
- Accessing a `private` member from outside the class -> `AccessError`
- Cyclic `import()` -> `ImportError`

## 2. Mandatory Positive / Edge Case Tests
- `#` single-line comment and `#[[ ... ]]` multi-line comment (even when the body contains nested `[]`)
- `42.toString()` and `"abc".upper()`
- Newline call separation: `var a = f\n(1 + 2)` (`f` must NOT be called!)
- Unified `Table`: `0` (`Number`) vs `"0"` (`String`) must stay distinct in the same table; `pairs` returns 0-based keys first in ascending order; `data.("len")` must not collide with the built-in method
- `switch`: in condition mode multiple matching `case`s must run; in value mode `case > 5`, `case 10, 20`; `default` only when there are 0 matches; **`break` in a `switch` inside a loop must not break the outer loop!**
- `repeat { var x = 1; ... } until x == 1` (inner local visibility)
- `for i = 0, i < 5, i++` and `continue`/`break`
- `temp.left` must not decrement the quota; `temp.set` must revive an exhausted slot; `x++` must consume 1 read + 1 write; `temp(1, 0) val C = class { ... }`
- `try/catch err` must catch all error kinds (`TempExpiredError`, `AccessError`, `TypeError`, `error()`) without corrupting the VM stack
- Closure + open/closed upvalue test (a local variable must stay alive after the function returns)
- `import()` cache test (when the same module is imported twice, top-level code runs only once)
- `task.thread()` + `task.channel()` communication + calling a `Host`-backed `Engine::register_fn` function test
- `examples/main.lull` end-to-end output verification test (assert the expected lines)

## 3. Micro-Benchmark (Phase 4)
- Measure the time of `for i = 0, i < 100000, i++ { total += i }` (release mode: `cargo run --release -p lull-cli -- run ...`) and report that `temp` cost does not leak into normal variables.

## 4. Quality Gate
- `cargo check --workspace` and `cargo test --workspace` with zero errors and preferably zero warnings.
- VM stack leak check: at program end (and after `try/catch`) there must be no unexpected leftover values on the stack.
