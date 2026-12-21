---
name: lull-parser
description: lull lexer, token, AST and recursive-descent/Pratt parser invariants and tricky syntax traps.
---
# Skill: `lull` Lexer & Parser Rules

Before making any change to the lexer or parser, follow this entire checklist:

## Lexer Invariants
1. **Line and Column Tracking:** Every token carries `(line, col)` span information; all `SyntaxError` messages show line/column.
2. **Comments:** If `[[` immediately follows `#`, it is a multi-line comment (closed by `]]`; if it never closes, `SyntaxError`). Otherwise it is a single-line comment up to `\n`.
3. **Number + Dot Separation:**
   - `3.14` -> `Number(3.14)`
   - `42.toString()` -> `Number(42)`, `Dot`, `Ident("toString")` (a `42.` with no digit after it is not a decimal!).
   - `data.0` -> `Ident("data")`, `Dot`, `Number(0)` — when the parser sees a `Number` directly after `.`, it raises **`SyntaxError` ("Use parentheses for a number key: .(0)")**!
4. **Newline Flag:** Keep `newline_before: bool` on tokens or emit an explicit `Newline` token.

## Parser Invariants
1. **Same-Line Call Rule:** `(` binds as a postfix call only when it is on the **same line** as the preceding expression.
2. **Square Brackets:** `[` **always** starts a new `Table` literal. When it sees a postfix `expr[i]`, raise **`SyntaxError` ("In lull, access uses .() not []")**.
3. **`=` Key Assignment Inside a Table:**
   - `name = expr` -> string key `"name"`
   - `"game name" = expr` -> string key `"game name"`
   - `(expr) = expr` -> dynamic key
   - `expr` -> the next 0-based positional index
   - `:` is forbidden inside a table (`SyntaxError`).
4. **Type Position:** `var x: Type = expr`, `val y: Type = expr`, `function f(a: Type, b: Type = 0): RetType { ... }`, `for i: Type = 0, ...`.
5. **Visibility:** Inside a file/function, `local`/`private` and `global`/`public` are aliases; inside a `class` body only `public`/`private` are allowed.
6. **`{}` Disambiguation:**
   - A `{` after a control keyword (`if`, `elseif`, `else`, `while`, `for`, `loop`, `repeat`, `switch`, `case`, `default`, `try`, `catch`, `class`) is a **block**.
   - A `{` in expression position (`= {`, `({`, `[{`, `return {`, `, {`) is a **0-parameter anonymous function**.
7. **Loops:**
   - `for k, v in pairs(tbl) [do] { ... }` vs `for i = 0, i < 10, i++ [do] { ... }` (distinguish by the presence of `in`).
   - `repeat { ... } until cond` (the `until` expression must be able to see the body's scope!).
   - `loop { ... }` and `loop(expr) { ... }`.
8. **`switch`:**
   - `switch { ... }` (condition mode: each `case` is a boolean expression).
   - `switch expr { ... }` (value mode: `case 1`, `case > 5`, `case 10, 20`).
   - In the context stack, `Loop` and `Switch` are labelled separately; a `break` inside a `switch` binds only to the `Switch`!
9. **Special `temp.*` Forms:** `temp.left(ident)`, `temp.set(ident, r, w)`, `temp.add(ident, dr, dw)`, `temp.lock(ident)` are parsed as distinct AST nodes that do not emit a normal `Load` (any argument other than an `ident` raises `TempError`).
10. **Operators:** `!=` (`=!` is forbidden), `and`/`or`/`not`, `String + String`, right-associative `^` (`-2^2 == -4`), right-associative ternary `c ? a : b`, `x++`/`x--` as a statement or in a `for` step expression.
11. **`then` and `do`:** Optional — with and without them, the AST must be identical.
