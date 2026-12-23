'use strict';

const vscode = require('vscode');
const cp = require('child_process');
const path = require('path');
const core = require('./core');

const KIND_MAP = {
  keyword: vscode.CompletionItemKind.Keyword,
  type: vscode.CompletionItemKind.TypeParameter,
  class: vscode.CompletionItemKind.Class,
  constant: vscode.CompletionItemKind.Constant,
  builtin: vscode.CompletionItemKind.Function,
  function: vscode.CompletionItemKind.Function,
  method: vscode.CompletionItemKind.Method,
  variable: vscode.CompletionItemKind.Variable,
  property: vscode.CompletionItemKind.Property,
};

const CHECK_DELAY_MS = 300;

function toCompletionItem(entry) {
  const item = new vscode.CompletionItem(entry.label, KIND_MAP[entry.kind] || vscode.CompletionItemKind.Text);
  if (entry.detail) item.detail = entry.detail;
  if (entry.documentation) item.documentation = new vscode.MarkdownString(entry.documentation);
  if (entry.kind === 'keyword') item.sortText = '2_' + entry.label;
  else if (entry.kind === 'variable' || entry.kind === 'function') item.sortText = '0_' + entry.label;
  else if (entry.kind === 'class') item.sortText = '1_' + entry.label;
  else if (entry.kind === 'method' || entry.kind === 'property') item.sortText = '0_' + entry.label;
  else item.sortText = '1_' + entry.label;
  return item;
}

function getExecutable() {
  const config = vscode.workspace.getConfiguration('lull');
  const exe = (config.get('executablePath', 'lull') || 'lull').trim();
  return exe || 'lull';
}

function activate(context) {
  const selector = { language: 'lull' };

  context.subscriptions.push(
    vscode.languages.registerCompletionItemProvider(
      selector,
      {
        provideCompletionItems(document, position) {
          const linePrefix = document.lineAt(position).text.slice(0, position.character);
          const entries = core.getCompletions(linePrefix, document.getText());
          return entries.map(toCompletionItem);
        },
      },
      '.'
    )
  );

  context.subscriptions.push(
    vscode.languages.registerHoverProvider(selector, {
      provideHover(document, position) {
        const range = document.getWordRangeAtPosition(position, /[A-Za-z_]\w*/);
        if (!range) return undefined;
        const word = document.getText(range);
        const lineBeforeWord = document.lineAt(position.line).text.slice(0, range.start.character);
        const info = core.getHover(word, lineBeforeWord, document.getText());
        if (!info) return undefined;

        const md = new vscode.MarkdownString();
        md.appendCodeblock(info.detail || info.label, 'lull');
        if (info.documentation) md.appendMarkdown('\n' + info.documentation + '\n');
        return new vscode.Hover(md, range);
      },
    })
  );

  // Diagnostics from `lull --check <file>` (lex + parse + temp checks + compile, no execution).
  const diagnostics = vscode.languages.createDiagnosticCollection('lull');
  context.subscriptions.push(diagnostics);
  const timers = new Map();

  const clearLater = (uri) => {
    const key = uri.toString();
    const timer = timers.get(key);
    if (timer) {
      clearTimeout(timer);
      timers.delete(key);
    }
  };

  const runCheck = (document) => {
    if (!document || document.languageId !== 'lull' || document.uri.scheme !== 'file') return;
    const file = document.uri.fsPath;
    const exe = getExecutable();
    cp.execFile(
      exe,
      ['--check', file],
      { cwd: path.dirname(file), timeout: 15000, windowsHide: true },
      (err, stdout, stderr) => {
        if (err && err.code === 'ENOENT') {
          // The lull executable is not on PATH; leave the document without diagnostics.
          diagnostics.delete(document.uri);
          return;
        }
        const entries = core.parseCheckOutput(`${stderr || ''}\n${stdout || ''}`);
        const items = entries.map((entry) => {
          const line = Math.max(0, (entry.line || 1) - 1);
          const col = Math.max(0, (entry.col || 1) - 1);
          const range = new vscode.Range(line, col, line, col + 1);
          const diagnostic = new vscode.Diagnostic(
            range,
            `${entry.kind}: ${entry.message}`,
            vscode.DiagnosticSeverity.Error
          );
          diagnostic.source = 'lull';
          diagnostic.code = entry.kind;
          return diagnostic;
        });
        diagnostics.set(document.uri, items);
      }
    );
  };

  const scheduleCheck = (document, delay) => {
    if (!document || document.languageId !== 'lull' || document.uri.scheme !== 'file') return;
    const key = document.uri.toString();
    clearLater(document.uri);
    const timer = setTimeout(() => {
      timers.delete(key);
      runCheck(document);
    }, delay);
    timers.set(key, timer);
  };

  context.subscriptions.push(
    vscode.workspace.onDidOpenTextDocument((document) => scheduleCheck(document, 0)),
    vscode.workspace.onDidChangeTextDocument((event) => scheduleCheck(event.document, CHECK_DELAY_MS)),
    vscode.workspace.onDidSaveTextDocument((document) => scheduleCheck(document, 0)),
    vscode.workspace.onDidCloseTextDocument((document) => {
      clearLater(document.uri);
      diagnostics.delete(document.uri);
    }),
    vscode.workspace.onDidChangeConfiguration((event) => {
      if (event.affectsConfiguration('lull.executablePath')) {
        for (const document of vscode.workspace.textDocuments) {
          if (document.languageId === 'lull' && !document.isUntitled) scheduleCheck(document, 0);
        }
      }
    })
  );

  for (const document of vscode.workspace.textDocuments) {
    if (document.languageId === 'lull' && !document.isUntitled) scheduleCheck(document, 0);
  }

  // Lightweight quick fixes for lull diagnostics.
  context.subscriptions.push(
    vscode.languages.registerCodeActionsProvider(
      selector,
      {
        provideCodeActions(document, range, actionContext) {
          const lineText = document.lineAt(range.start.line).text;
          const typeNames = core.getTypeNames(document.getText());
          const actions = [];
          for (const diagnostic of actionContext.diagnostics || []) {
            const fixes = core.buildQuickFixes(lineText, String(diagnostic.message), typeNames);
            for (const fix of fixes) {
              const action = new vscode.CodeAction(fix.title, vscode.CodeActionKind.QuickFix);
              action.edit = new vscode.WorkspaceEdit();
              action.edit.replace(
                document.uri,
                new vscode.Range(
                  range.start.line,
                  fix.startChar,
                  range.start.line,
                  fix.endChar
                ),
                fix.newText
              );
              action.diagnostics = [diagnostic];
              action.isPreferred = fix.title.startsWith("Replace 'case =='");
              actions.push(action);
            }
          }
          return actions;
        },
      },
      { providedCodeActionKinds: [vscode.CodeActionKind.QuickFix] }
    )
  );

  // Run the current lull file in the integrated terminal.
  context.subscriptions.push(
    vscode.commands.registerCommand('lull.runFile', () => {
      const editor = vscode.window.activeTextEditor;
      if (!editor || editor.document.languageId !== 'lull') {
        vscode.window.showWarningMessage('Open a .lull file to run it.');
        return;
      }
      const document = editor.document;
      if (document.isUntitled) {
        vscode.window.showWarningMessage('Save the .lull file before running it.');
        return;
      }

      const startTerminalRun = () => {
        const file = document.uri.fsPath;
        const dir = path.dirname(file);
        const exe = getExecutable();
        let terminal = vscode.window.terminals.find((t) => t.name === 'lull' && t.exitStatus === undefined);
        if (!terminal) {
          terminal = vscode.window.createTerminal({ name: 'lull', cwd: dir });
        }
        terminal.show(true);
        terminal.sendText(`"${exe}" "${file}"`, true);
      };

      if (document.isDirty) {
        document.save().then((saved) => {
          if (saved) startTerminalRun();
        });
      } else {
        startTerminalRun();
      }
    })
  );
}

function deactivate() {}

module.exports = { activate, deactivate };
