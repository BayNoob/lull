# lull VS Code extension

Syntax highlighting, autocomplete, hover docs, snippets, and the "lull Dark" color theme for `.lull` files.

## Contents

- `syntaxes/lull.tmLanguage.json`: TextMate grammar (`source.lull`) for comments (`#`, `#[[ ... ]]`), strings, numbers, keywords, types, built-in functions, `temp.*` helpers, `time.*`/`task.*`, function names, property access, and operators.
- `language-configuration.json`: `#` line comments, `#[[` / `]]` block comments, bracket matching, auto-closing, indentation, and folding rules.
- `extension.js` + `core.js`: autocomplete and hover.
  - Keywords, types (`Number`, `String`, ...), constants (`true`, `false`, `nil`), built-in functions and their signatures.
  - Members after a dot: `time.` (`sleep`, `wait`, `clock`, `os`, `date`), `task.` (`spawn`, `thread`, `channel`), `temp.` (`left`, `set`, `add`, `lock`), `self.` (class members), catch variables (`kind`, `message`), and common methods (`len`, `push`, `upper`, `start`, ...).
  - Variables, functions, parameters, `for` variables, and `catch` names declared in the document.
  - Hover shows signatures and descriptions.
- `snippets/lull.json`: `fn`, `class`, `if`, `elseif`, `while`, `for`, `forin`, `loopdelay`, `repeat`, `switch`, `try`, `tempvar`.
- `themes/lull-dark-color-theme.json`: "lull Dark" theme (selectable from the `Color Theme` list).

The theme is optional; when the extension is active, colors follow your current theme unless you select "lull Dark".

## Installation

### Option 1: Extension development host (F5)

1. Open this folder in VS Code (`editors/vscode-lull`).
2. Press `F5`; the extension loads in a new window.
3. Open a file such as `examples/main.lull`.

### Option 2: Direct copy

Copy the folder into the VS Code extensions directory and restart VS Code:

```powershell
Copy-Item -Recurse -Force .\editors\vscode-lull "$env:USERPROFILE\.vscode\extensions\lull-lang.lull-0.2.0"
```

### Option 3: VSIX package

```powershell
npx @vscode/vsce package --allow-missing-repository
code --install-extension lull-0.2.0.vsix
```

### Test

```powershell
node test/core.test.js
```

## Notes

- Autocomplete and hover run client-side (not a language server / LSP); there is no in-editor error checking, use `lull check <file.lull>` for that.
- To run a program from a terminal, use `lull <file.lull>` or `lull run <file.lull>`.
