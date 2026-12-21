'use strict';

const vscode = require('vscode');
const core = require('./core');

const KIND_MAP = {
  keyword: vscode.CompletionItemKind.Keyword,
  type: vscode.CompletionItemKind.TypeParameter,
  constant: vscode.CompletionItemKind.Constant,
  builtin: vscode.CompletionItemKind.Function,
  function: vscode.CompletionItemKind.Function,
  method: vscode.CompletionItemKind.Method,
  variable: vscode.CompletionItemKind.Variable,
  property: vscode.CompletionItemKind.Property,
};

function toCompletionItem(entry) {
  const item = new vscode.CompletionItem(entry.label, KIND_MAP[entry.kind] || vscode.CompletionItemKind.Text);
  if (entry.detail) item.detail = entry.detail;
  if (entry.documentation) item.documentation = new vscode.MarkdownString(entry.documentation);
  if (entry.kind === 'keyword') item.sortText = '2_' + entry.label;
  else if (entry.kind === 'variable' || entry.kind === 'function') item.sortText = '0_' + entry.label;
  else if (entry.kind === 'method' || entry.kind === 'property') item.sortText = '0_' + entry.label;
  else item.sortText = '1_' + entry.label;
  return item;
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
}

function deactivate() {}

module.exports = { activate, deactivate };
