# `lull` Programming Language Specification (v0.4.3 — Rust Bytecode VM)

- **Language / Extension:** `lull` / `.lull`
- **Slogan:** *Quiet syntax. Zero noise.*
- **CLI:** `lull run <file.lull>`, `lull check <file.lull>`, `lull --check <file.lull>` (lex + parse + temp checks + bytecode compile, no execution), `lull repl`, `lull disasm <file.lull>`, `lull --version` / `lull -V` (prints `lull 0.4.3`)
- **Runtime Architecture:** Cargo Workspace — `crates/lull-core` (embeddable library + bytecode VM) and `crates/lull-cli` (standalone CLI + `StdHost`).

---

## 1. Architectural Goals (Speed + Embeddability + Rust Fit)
- **Direct Bytecode VM:** Source code runs through the `Lexer -> Parser -> AST -> Bytecode Compiler -> Stack VM` pipeline (no tree-walking interpreter is built).
- **Fixed Local Slots:** Local variables are resolved at compile time to stack indices (`LOAD_LOCAL idx`, `STORE_LOCAL idx`); hot loops never do `HashMap` lookups.
- **Zero-Cost Normal Variables:** `temp(read, write)` uses special opcodes (`LOAD_TEMP` / `STORE_TEMP`) only for slots declared with `temp`; normal `var`/`val` variables carry no counter overhead.
- **Dual-Storage Unified `Table`:** 0-based contiguous non-negative integer keys (`0, 1, 2...`) live in a plain `Vec<Value>` array, while all other keys (strings, negative numbers, floats, sparse numbers) live in a separate map.
- **`Host` Trait Isolation:** `lull-core` never talks directly to stdio, the filesystem, the clock, or OS sleep. All external interaction goes through the `Host` trait, which is `Send + Sync + 'static` (`StdHost` in the CLI, `SandboxHost` in embedded use).
- **Native Interop:** With `Engine::register_native` and the macro-based `Engine::register_fn` (0..=4 parameters), Rust functions can be called directly from `.lull`.
- **Fuel / Sandbox Support:** The VM is built so it can support an optional step counter (`max_steps`) and a `Host` boundary.

---

## 2. Lexer and Comments
- Semicolons (`;`) are optional; statements are separated by newlines.
- Single-line comment: from `#` to the end of the line.
- Multi-line comment: between `#[[` and `]]`. If `[[` immediately follows `#`, it is a block comment; otherwise it is a single-line comment.
- Number + dot rule: `42.toString()` is tokenized as `Number(42)`, `Dot`, `Ident("toString")`.
- Same-line call rule: `(` counts as a function call only when it is **on the same line** as the previous expression (`var a = b\n(c)` does not combine into a call).
- String literals: UTF-8, double quotes `"..."`, escapes: `\n`, `\t`, `\r`, `\"`, `\\`, `\{`, `\}`.
- String interpolation: `{expr}` inside a double-quoted string evaluates `expr` and inserts its text with the same conversion as `toString`/`print` (`42`, `"x"`, `true`, `nil`, `<Table>`, ...).
  - `\{` and `\}` produce literal braces; an unescaped `}` in a string is a `SyntaxError`.
  - Interpolated expressions are single-line and may contain nested strings, nested interpolations, table literals and nested braces.
  - An empty or whitespace-only interpolation (`{}`, `{   }`) is a `SyntaxError` (`Empty interpolation '{}' in string`), as is an unterminated interpolation (`Unterminated interpolation: expected '}'`).
  - Parts are evaluated left to right and concatenated into a `String`.

---

## 3. Data Types and Optional Type Checking
Values are dynamic; writing a type is not mandatory (`not forced`). If a type is specified, it is checked at runtime on assignment, parameter passing and `return`; a mismatch raises `TypeError`.

- `Number` (`f64`; when it has an integer value it is printed without `.0`)
- `String`, `Boolean` (`true`, `false`), `nil`
- `Table` (single-type unified array + map)
- `Function` (closure / native function)
- `Class`, `Instance`
- `Thread`, `Channel`
- `Any` (equivalent to no type specified)

`typeof(x)` returns the type name above as a `String`.

### User-defined classes as type annotations
- Any identifier may be written as a type name (`x: Fighter`) in variable declarations, parameters, return types, `for` loop variables and class fields.
- Built-in type names keep their built-in checks with no behavior change.
- A class expression declared as `var C = class { ... }` (or `val C = class { ... }`) takes the variable name `C` as its class name. A class expression used anywhere else is named `<class>`.
- A user-defined type name accepts only `Instance` values whose runtime class name matches; everything else raises `TypeError` at runtime (for example `type mismatch: expected Fighter, found: Mage` or `type mismatch: expected Fighter, found: Number`).
- An unknown type identifier is **not** a syntax error: it parses normally and fails at runtime with a `TypeError` naming the type (for example `expected Ghost, found: Number`), so forward declarations and typoed names stay catchable at runtime.

---

## 4. Variables, Visibility and Type Syntax
The type marker `:` sits **immediately after the variable/parameter name and before `=`**:

```lull
var x: String = "z"
val y: Number = 0
var plain = 42
```

- `var`: mutable. `val`: constant (reassignment raises `MutabilityError`).
- Default scope: `local`.
- Aliases at file and function scope: `local` ≡ `private`, `global` ≡ `public`.
- Inside a `class { ... }` body: `public` / `private` are **member visibility modifiers** (`local` / `global` on a member is a `SyntaxError`). A member with no visibility modifier defaults to **`private`**.
- Declaring a new `var`/`val` with the same name in an inner scope shadows the outer one.

---

## 5. `temp(read, write)` — Mutable Access Quota
```lull
temp(4, 8) public var key: String = "ABC"
temp(2, 0) val token: String = "ONCE"
temp(3, _) var counter: Number = 0     # unlimited writes
temp(_, 2) var writeOnly: String = "A" # unlimited reads
```

- 1st number (`read`): allowance for reading or (for a function/class) calling.
- 2nd number (`write`): allowance for reassignment (must be `0` for `val`).
- Compound assignment (`x += 1`) and `x++`/`x--` consume 1 `read` + 1 `write`.
- Reading/writing when the allowance is `0` raises **`TempExpiredError`** (catchable with `try/catch`).
- Special helpers (compiler special forms; **they do not consume allowance** and take a variable identifier directly):
  - `temp.left(x)` -> `[read = r, write = w]` (`nil` for unlimited)
  - `temp.set(x, r, w)` -> resets the allowances (can revive an exhausted variable)
  - `temp.reset(x, r, w)` -> alias of `temp.set(x, r, w)` (same opcode and rules)
  - `temp.add(x, dr, dw)` -> adds/subtracts from the remaining allowance (lower bound `0`)
  - `temp.lock(x)` -> sets the remaining allowances to `(0, 0)`
- `r` / `w` in `temp.set` and `temp.reset` must be `_` (unlimited) or an integer literal; on a `val` temp the resulting write quota must stay `0` (`MutabilityError` otherwise). A negative or malformed runtime quota raises `ValueError` / `TypeError`.
- Using `temp.*` on a non-`temp` variable or on a literal/expression raises `TempError`.

### `temp` interaction rules
- **Initialization:** `temp(r, w) var x = init` sets the allowance; writing the initial value does not consume quota.
- **Copy:** `var y = x` reads `x` once (1 read consumed); `y` is an ordinary independent variable with no quota of its own, not a temp view. Writes to `y` never consume or modify `x`'s quota.
- **Argument passing:** evaluating `f(x)` reads `x` once at the call site; the callee receives an ordinary copied parameter that does not share quota with `x`. Writes to the parameter never affect the caller's temp.
- **Closure capture:** a local temp cannot be captured by a nested function/closure; doing so is a compile-time `TempError` located at the capture site in the closure (the message also names the declaration line). A global (`public`/`global`) temp may be referenced inside functions and closures; every reference consumes that global temp's quota.
- **Helpers:** `temp.left` / `temp.set` / `temp.reset` / `temp.add` / `temp.lock` are compiler special forms and do not consume quota themselves.

---

## 6. Unified `Table` and Dot Access
- **Creation only with `[...]`** (`{...}` is never a table).
- **Access only with `.`** (`list[0]` is **forbidden**, `SyntaxError`).
- Key assignment inside uses **`=`** (`:` is only for types and the ternary operator).
- Positional elements are 0-based. `0` (`Number`) and `"0"` (`String`) are **separate keys**.

```lull
var data = [
    "a",                       # 0 (Number)
    "b",                       # 1 (Number)
    name = "lull",             # "name" (String — quotes optional when there are no spaces)
    "game name" = "Lull Game", # "game name" (String — quotes required when there are spaces)
    "0" = "str zero",          # "0" (String)
    (-1) = "minus",            # -1 (Number)
    (dynamicKey) = "value"     # () required for an expression/variable key
]

print(data.name)               # string key without spaces: () optional
print(data.("name"))           # parenthesized form is also valid
print(data.("game name"))      # string key with spaces
print(data.(0))                # () is MANDATORY for a number key
print(data.("0"))              # "str zero"
print(data.(dynamicKey))       # access via a variable value
data.(1) = "B"
data.name = "lull 0.1"
```

- **Forbidden:** `data.0` -> **`SyntaxError`** (parentheses are mandatory for numbers).
- **Method precedence:** `data.len()` goes to the built-in method; the raw key is always read with `data.("len")`.

---

## 7. Operators and Precedence (Low to High)
1. Assignment (statement): `=`, `+=`, `-=`, `*=`, `/=`, `%=`, `^=` and update: `x++`, `x--` (statement or `for` step expression)
2. Ternary (right-associative): `condition ? trueExpr : falseExpr`
3. `or` (short-circuiting)
4. `and` (short-circuiting)
5. `==`, `!=` (`=!` is forbidden)
6. `<`, `<=`, `>`, `>=`
7. `+`, `-` (`String + String` concatenates; `String + Number` -> `TypeError`, no implicit conversion)
8. `*`, `/`, `%`
9. Unary: `-`, `not`
10. `^` (right-associative; `-2^2 == -4`)
11. Postfix: `.ident`, `.(expr)`, `(args...)`
12. Primary: literals, identifiers, `(expr)`, `[...]`, `{...}`, `function(...) {...}`, `class {...}`, `import(...)`

---

## 8. Blocks and Functions
- A `{ ... }` after `if`, `elseif`, `else`, `while`, `for`, `loop`, `repeat`, `switch`, `case`, `default`, `try`, `catch`, `class` is a **control block**.
- A `{ ... }` in expression position (`var f = { ... }`, `task.spawn({ ... })`, `[{ ... }]`) is parsed as a **0-parameter anonymous function (closure)**.
- Parameterized anonymous function: `function(a: Number, b: Number): Number { return a + b }`.
- Named function: `[local|private|global|public] function Name(a: Number, b: Number = 0): Number { ... }`.
- `then` (after `if`/`elseif`) and `do` (after `while`/`for`/`for ... in pairs`) are optional syntax-sugar keywords with no semantic effect. `elseif` is the keyword for chained branches; `else if` is not accepted (write `elseif`).

---

## 9. Classes (`class`) — First-Class Value
```lull
public val Player = class {
    public var name: String = "Unnamed"
    private var hp: Number = 100

    public function init(name: String, hp: Number) {
        self.name = name
        self.hp = hp
    }

    public function takeDamage(m: Number) {
        self.hp = self.hp - m
        if self.hp < 0 { self.hp = 0 }
    }

    public function getHp(): Number {
        return self.hp
    }
}

var p = Player("BayNoob", 100)   # no 'new'
```

- Inside a method `self` is implicit (it is not written in the parameter list).
- `public` / `private` are the member visibility modifiers; a field or method written without one defaults to **`private`**.
- Accessing a `private` field/method from outside the class raises `AccessError`.
- The class name can be used as a type annotation (`function f(x: Player)`, fields, return types, variables); see section 3.
- Combines with `temp`, e.g. `temp(1, 0) val Boss = class { ... }`.
- Inheritance (`class(Parent)`) is in v0.2.

---

## 10. Control Flow
### `if / elseif / else` (`then` optional)
### `switch` (Multi-Match — Every Matching `case` Runs)
- **Condition mode (`switch { ... }`):** Each `case` writes a full boolean expression; **all** blocks whose condition is true run in order.
- **Value mode (`switch x { ... }`):** Each `case` is tested independently with the shorthands `case 1`, `case == 1`, `case > 5`, `case 10, 20`; **all** blocks whose test passes run. `case == expr` is accepted as an alternative spelling of `case expr`.
- In **condition mode**, writing `case == expr` is a `SyntaxError` with the hint to drop `==` (write `case expr` instead).
- `default`: Runs only when **no** `case` matched.
- `break` (inside a `case`): Only stops looking at the remaining `case`s of that `switch`; it does not break an enclosing loop.

### Loops (`do` optional)
- `loop { ... }` or `loop(microseconds) { ... }` — the argument must be `Number >= 0` (`TypeError`/`ValueError`).
- `while condition [do] { ... }`
- `repeat { ... } until condition` — runs at least once; stops when `condition` becomes `true`; `until` can see local variables in the body.
- `for i = 0, i < 10, i++ [do] { ... }` — 3 parts separated by commas; `i` is local to the loop (optional `: Type` supported).
- `for key, value in pairs(tbl) [do] { ... }` — first the 0-based numeric keys in ascending order, then the remaining keys in insertion order.
- `break` and `continue`: target the innermost loop (or, for `break` inside a `switch`, only the `switch`).
- **Optional keywords:** `then` after `if`/`elseif` and `do` after `while`/`for`/`for ... in pairs` are optional syntax sugar with no semantic effect. `elseif` is the keyword for chained branches; `else if` is not accepted (write `elseif`).

---

## 11. Error Handling
```lull
try {
    error("something went wrong")
} catch err {
    print(err.kind + ": " + err.message)
}

try {
    expireSomeTemp()
} catch err: TempExpiredError {
    print("temp expired at line " + toString(err.line))
} catch err: AccessError {
    print("access error")
} catch other {
    print(other.kind + ": " + other.message)
}
```
- `err` is a `Table`: `[kind = String, message = String, line = Number|nil, file = String|nil]`.
  - `line` is the 1-based source line, `file` is the source name (for example the `.lull` path) when available.
- Standard `kind` values: `SyntaxError`, `TypeError`, `MutabilityError`, `TempExpiredError`, `TempError`, `AccessError`, `ValueError`, `ImportError`, `RuntimeError`.
- **Typed catch:** `catch err: SomeErrorKind { ... }` runs only when `err.kind` equals `SomeErrorKind`.
- **Chained catch:** clauses are tried in order. A typed clause that does not match rethrows the original error (preserving `kind`, `message`, `line` and `file`) so the next clause can handle it. An untyped `catch err` matches any error; if no clause matches, the error propagates to the outer handler / caller.

---

## 12. Modules (`import`)
- `var m = import("path/file.lull")` (`.lull` is appended automatically if missing; resolved via `Host` relative to the calling file).
- Results are cached; cyclic `import` is detected and raises `ImportError`.
- If there is an explicit `return`, that value is returned; otherwise a `Table` containing the top-level `public`/`global` definitions is returned.

---

## 13. Concurrency (`task`) — No Global Mutex
- A lock is **never taken** on every variable read via `Arc<Mutex<...>>`.
- `task.thread(fn, args...)` creates a new lightweight **isolated VM** and returns a `"ready"` handle that must be started with `.start()`. `task.spawn(fn, args...)` creates the same isolated VM but starts it immediately before returning the handle, so the worker may already be `"running"` or even `"done"` when the caller inspects it. In both cases the bytecode chunk plus argument/upvalue values are safely copied and the `Host` is shared via `Arc<dyn Host>`.
- Communication between threads is done with **`task.channel()`**:
  - `var ch = task.channel()`
  - `ch.send(value)` -> sends a value to the channel
  - `ch.recv()` -> blocks until a value arrives
  - `ch.tryRecv()` -> non-blocking; returns the queued value if one is available, otherwise `nil`
- `Thread` handle methods: `.start()`, `.join()`, `.cancel()`, `.status()` (`"ready" | "running" | "done" | "cancelled"`).
- **Thread lifecycle:** `task.thread` creates a thread in the `"ready"` state (it stays there until `.start()`); `task.spawn` starts it automatically, so its handle is already `"running"` or finished. A started thread enters `"running"` and ends as either
  - `"done"` - normal completion (conceptually *completed*) or an uncaught error (conceptually *failed*; the error is stored and rethrown by `.join()`), or
  - `"cancelled"` - cooperative cancellation, either immediately while `"ready"` or at the next safe point while `"running"`.
- **Safe-point cancellation:** a running thread checks its cancellation flag only at safe points (loop back-edges, function calls and `loop(delay)` waits), never mid-instruction. The cancellation error is not interceptable by `try/catch`, the VM unwinds cleanly, and the state becomes `"cancelled"`. `.join()` on a cancelled thread returns `nil`.

---

## 14. Standard Library (v0.4.3)
- **General:** `print(...)`, `input(prompt?)`, `pairs(tbl)`, `len(x)`, `typeof(x)`, `toString(x)`, `toNumber(x)`, `error(msg)`
- **String:** `.len()`, `.upper()`, `.lower()`, `.trim()`, `.contains(s)`
- **Number:** `.toString()`, `.floor()`, `.ceil()`, `.abs()`
- **Table:** `.len()`, `.push(v)`, `.pop()`, `.hasKey(k)`, `.remove(k)`
- **`time`:** `time.sleep(s)`, `time.wait(s)` (returns the actual elapsed time), `time.clock()`, `time.os()`, `time.date(fmt?)`
- **`task`:** `task.spawn(fn, ...)`, `task.thread(fn, ...)`, `task.channel()`

---

## 14.1 Implementation Decisions (v0.4.3 Clarifications)
- **`temp` inside a class:** Field-level `temp(...)` in a `class` body is a `SyntaxError` in v0.4.3; it is supported on outer variables holding a class and on method locals.
- **`pairs`:** Only the special form `for k, v in pairs(tbl)` exists. Calling `pairs(tbl)` on its own is an error (`ValueError`), and a non-`Table` argument raises `TypeError`. A key snapshot is taken at loop entry: first the 0-based numeric keys in ascending order, then the other keys in insertion order.
- **`print`:** `print(a, b, ...)` joins its arguments with a single space (`" "`) and writes one line; `print()` prints an empty line; a `Number` with an integer value is printed without `.0`. Returns `nil`.
- **Small semantics:** `typeof(nil) == "nil"`. A default parameter is applied when the argument is missing or `nil`. `time.date()` defaults to UTC `YYYY-MM-DD HH:mm:ss` (pure `std`). Exponent notation like `1e5` does not exist in v0.4.3. `not` precedence behaves as `(not a) == b`.
- **Thread states:** `status()` returns lowercase: `"ready" | "running" | "done" | "cancelled"` (it never returns `"failed"`). Conceptually, a finished thread is *completed* or *failed*; both are reported as `"done"`, and failure is surfaced when `join()` rethrows the stored error exactly once (a later `join()` returns `nil`). Cancellation is reported as `"cancelled"`.
  - `join()` -> `nil`; if `running` it waits, and if the thread raised an uncaught error it propagates that error to the calling thread (`try/catch` can catch it); while `ready` it raises `RuntimeError`; while `done` (success) or `cancelled` it is a no-op returning `nil`.
  - `cancel()` -> while `ready`, immediately `"cancelled"`; while `running`, stops at the next VM step via a cooperative `AtomicBool` flag and becomes `"cancelled"`; while `done`/`cancelled` it is a no-op.
  - `start()` -> works only in the `"ready"` state; otherwise `RuntimeError`.
- **`error(msg)`:** `kind = "RuntimeError"`; if `msg` is not a string it is converted to text with `toString`.

## 15. Beyond v0.4.3 (v0.5+ Roadmap)
- Cranelift JIT / native binary compiler
- Typed / unboxed fast opcode dispatch (`ADD_NUM`, etc.) — the v0.4.3 architecture is left ready for this
- Dynamic Rust `cdylib` plugin loader (`import("lib.dll")`)
- Class inheritance (`class(Parent)`), full LSP integration (the basic VS Code extension already exists), and `fs`/`json`/`http` stdlib.
