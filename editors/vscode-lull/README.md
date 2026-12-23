# lull VS Code extension

Syntax highlighting, autocomplete, hover docs, diagnostics, quick fixes, a Run command, snippets, and the "lull Dark" color theme for `.lull` files.

## Contents

- `syntaxes/lull.tmLanguage.json`: TextMate grammar (`source.lull`) for comments (`#` and `#[[ ... ]]`), strings and `{expr}` string interpolation (including nested strings/interpolations), escapes, numbers, keywords, types, user-defined type annotations, built-in functions, `temp.*` helpers, `time.*`/`task.*`/`math.*`/`random.*`/`json.*`/`fs.*`, function names, property access, and operators.
- `language-configuration.json`: `#` line comments, `#[[` / `]]` block comments, bracket matching, auto-closing, indentation, and folding rules.
- `extension.js` + `core.js`: autocomplete, hover, diagnostics, code actions, and the Run command.
  - Keywords, types (`Number`, `String`, ...), classes declared in the document, constants (`true`, `false`, `nil`), built-in functions and their signatures.
  - Members after a dot: `time.` (`sleep`, `wait`, `clock`, `os`, `date`), `task.` (`spawn`, `thread`, `channel`), `temp.` (`left`, `set`, `reset`, `add`, `lock`), `math.` (`abs`, `floor`, `ceil`, `round`, `trunc`, `sqrt`, `pow`, `sign`, `min`, `max`, `clamp`, `pi`, `e`), `random.` (`seed`, `float`, `next`, `int`, `bool`, `pick`, `shuffle`), `json.` (`parse`, `stringify`), `fs.` (`read`, `write`, `append`, `exists`, `remove`, `listDir`, `mkdir`), `self.` (class members), catch variables (`kind`, `message`, `line`, `file`, `trace`), and common methods (`len`, `split`, `slice`, `replace`, `startsWith`, `endsWith`, `push`, `hasKey`, `join`, `reverse`, `sort`, `copy`, `upper`, `start`, `status`, `error`, ...).
  - Variables, functions, parameters, classes, `for` variables, and `catch` names declared in the document.
  - Hover shows signatures and descriptions.
  - **Diagnostics:** runs `lull --check <file>` (lex + parse + `temp` checks + bytecode compilation, no execution) on open, debounced while typing, and on save. Errors appear with the exact line/column from the CLI.
  - **Quick fixes:** `case ==` in a condition-mode `switch` is replaced with `case`; unknown-type diagnostics can change the annotation to a built-in type/known class or remove it.
  - **Run:** `lull: Run lull File` saves the file and runs it in the integrated terminal named `lull` (working directory = file directory). The executable comes from the `lull.executablePath` setting (default `lull`).
- `snippets/lull.json`: `fn`, `function`, `class`, `if`, `elseif`, `while`, `for`, `forin`, `loopdelay`, `repeat`, `switch`, `try`, `catch` (typed), `task.thread`, `temp` / `tempvar`, `breakloop`, `breakswitch`, `json`, `fs`, `random`.
- `themes/lull-dark-color-theme.json`: "lull Dark" theme (selectable from the `Color Theme` list).
- `icons/lull-icon.png` + `icons/lull-icon.svg`: extension icon and `.lull` language icon (copies of `assets/lull-icon.*`).

The theme is optional; when the extension is active, colors follow your current theme unless you select "lull Dark".

## Settings

| Setting | Default | Description |
| --- | --- | --- |
| `lull.executablePath` | `lull` | Path to the `lull` executable used for diagnostics (`lull --check`) and `Run lull File`. Set an absolute path such as `C:\Users\you\lull.v0\target\release\lull.exe` if `lull` is not on your `PATH`. |

## Usage

- **Run a file:** click the Run button in the editor title bar, press `Ctrl+Alt+R`, or run `lull: Run lull File` from the Command Palette. Unsaved changes are saved first, and the program runs in a terminal named `lull` with the working directory set to the file's folder.
- **Diagnostics:** open or edit a `.lull` file; errors appear in the Problems panel and as squiggles. Hover a diagnostic and choose `Quick Fix...` for the suggested fix.

## Installation

### Option 1: Extension development host (F5)

1. Open this folder in VS Code (`editors/vscode-lull`).
2. Press `F5`; the extension loads in a new window.
3. Open a file such as `examples/main.lull`.

### Option 2: Direct copy

Copy the folder into the VS Code extensions directory and restart VS Code:

```powershell
Copy-Item -Recurse -Force .\editors\vscode-lull "$env:USERPROFILE\.vscode\extensions\lull-lang.lull-0.5.0"
```

### Option 3: VSIX package

```powershell
cd editors\vscode-lull
npx @vscode/vsce package --allow-missing-repository
code --install-extension lull-0.5.0.vsix
```

### Test

```powershell
node test/core.test.js
```

## Notes

- Autocomplete, hover, diagnostics, and code actions run client-side (not a language server / LSP). Diagnostics shell out to `lull --check`; if the executable cannot be found, the document simply has no diagnostics until `lull.executablePath` is corrected.
- To run a program from a terminal, use `lull <file.lull>` or `lull run <file.lull>`.
