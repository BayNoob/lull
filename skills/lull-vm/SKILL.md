---
name: lull-vm
description: lull bytecode compiler, stack VM, dual-storage Table, temp opcodes, class, Host trait and channel-based task rules.
---
# Skill: `lull` Bytecode Compiler & VM Rules

## 1. Crate Boundary
- `crates/lull-core`: pure engine (`lexer`, `token`, `ast`, `parser`, `bytecode`, `compiler`, `value`, `table`, `vm`, `host`, `stdlib`, `engine`, `error`). **No** OS/FS/stdio calls.
- `crates/lull-cli`: `StdHost`, CLI arguments (`run`, `check`, `repl`, `disasm`).
- Future-proofing: keep an optional `Option<TypeTag>` on AST nodes/slots so that typed opcodes like `ADD_NUM` or a JIT are easy to add in v0.2.

## 2. Bytecode and Stack Discipline
- Every `Chunk`: `code: Vec<OpCode>`, `constants: Vec<Constant>`, `lines: Vec<(u32, u32)>`.
- `lull disasm` output should be readable (opcode index, mnemonic, operand, line).
- Local variables are resolved to slot indices at compile time (`GetLocal(u16)`, `SetLocal(u16)`).
- Closure upvalues move to the heap when the stack closes, using classic *Lua open/closed upvalue* semantics.
- `repeat { ... } until cond`: local slots opened inside the `repeat` body are **not popped** from the scope until the `until` condition is compiled; they are popped when the loop exits.
- `switch` compilation: each `case` is tested independently; a `matched: bool` local flag is kept. `break` is patched to the `switch` exit jump; `default` runs only when `matched == false`.
- `try/catch`: the VM keeps `handlers: Vec<TryFrame>` (chunk, ip, stack_top, call_depth). When a runtime error (`LullError`) is raised and a handler exists, the stack is unwound, a `[kind = ..., message = ...]` `Table` is placed in the `err` slot, and execution jumps to the `catch` block.

## 3. Dual-Storage `Table`
```rust
// Design direction (naming is flexible)
struct TableData {
    array: Vec<Option<Value>>,          // contiguous integer keys 0..len
    map: Vec<(TableKey, Value)>,        // or an IndexMap-like insertion-ordered map (Vec+HashMap without adding crates)
}
```
- `0` (`Number`) -> `array[0]`, `"0"` (`String`) -> `map`. The two **never collide**.
- `pairs(tbl)` returns populated elements of `0..array.len()` first in ascending order, then the `map` entries in insertion order.
- Sharing of `Table`, `Instance` and `Class` within a single thread is lock-free (fast) via `Rc<RefCell<...>>`; when crossing a thread boundary it is converted into a controlled `SendableValue` snapshot!

## 4. `temp(r, w)` at Zero Extra Cost
- Normal `var`/`val`: standard `GetLocal`/`SetLocal` / `GetGlobal`/`SetGlobal`.
- `temp` variables: the compiler knows at compile time (in its symbol table) that the variable has `is_temp = true` and emits `GetTemp`/`SetTemp`/`TempLeft`/`TempSet`/`TempAdd`/`TempLock` opcodes only for it.
- `None` = unlimited (`_`), `Some(n)` = remaining allowance. When `n == 0` -> `TempExpiredError`.
- Compound assignment (`+=`, `++`): `GetTemp` + computation + `SetTemp` (1 read + 1 write).

## 5. `Host` Trait and Embed API
```rust
pub trait Host: Send + Sync + 'static {
    fn print(&self, text: &str);
    fn input(&self, prompt: &str) -> Result<String, String>;
    fn resolve_module(&self, from: Option<&str>, target: &str) -> Result<String, String>;
    fn load_module(&self, resolved: &str) -> Result<String, String>;
    fn clock_secs(&self) -> f64;
    fn unix_secs(&self) -> f64;
    fn format_date(&self, fmt: Option<&str>) -> String;
    fn sleep_secs(&self, secs: f64);
    fn sleep_micros(&self, micros: u64);
}
```
- `Engine::new(host)` + `Engine::with_max_steps(n)` (sandbox fuel).
- `Engine::register_native(name, func)` (raw `&[Value] -> Result<Value, LullError>`).
- `Engine::register_fn(name, func)` (`FromValue`/`IntoValue` + macro for 0..=4 parameters).

## 6. Concurrency (`task`) — No Mutex Bottleneck
- Global VM state does not have to be `Send`; `task.spawn` / `task.thread` opens a new, lock-free **new VM** on a new OS thread (`Arc<dyn Host>` is shared).
- Because the bytecode function (`Arc<FunctionProto>`) is immutable, it is shared without copying; arguments and captured upvalues are passed as `SendableValue` (deep copy; `Channel` handles are shared via `Arc`).
- `task.channel()` uses a thin `Arc<Mutex<Receiver<SendableValue>>>` + `Sender` wrapper over `std::sync::mpsc::channel()`. Hot-loop variables never see a mutex.
