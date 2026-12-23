'use strict';

const assert = require('assert');
const core = require('../core');

function labels(entries) {
  return entries.map((e) => e.label);
}

function find(entries, label) {
  return entries.find((e) => e.label === label);
}

// Keywords, types, constants, and built-ins
{
  const list = core.getCompletions('', '');
  for (const name of ['var', 'val', 'function', 'class', 'if', 'elseif', 'while', 'for', 'repeat', 'switch', 'try', 'catch', 'return', 'and', 'or', 'not', 'temp']) {
    const item = find(list, name);
    assert(item, `missing keyword: ${name}`);
    assert.strictEqual(item.kind, 'keyword', `${name} should be a keyword`);
  }
  for (const name of ['Number', 'String', 'Boolean', 'Table', 'Function', 'Class', 'Instance', 'Thread', 'Channel', 'Any', 'Nil']) {
    const item = find(list, name);
    assert(item, `missing type: ${name}`);
    assert.strictEqual(item.kind, 'type');
  }
  for (const name of ['true', 'false', 'nil']) {
    assert.strictEqual(find(list, name).kind, 'constant');
  }
  for (const name of ['print', 'input', 'pairs', 'len', 'typeof', 'toString', 'toNumber', 'error', 'import']) {
    const item = find(list, name);
    assert(item, `missing built-in: ${name}`);
    assert.strictEqual(item.kind, 'builtin');
    assert(item.detail && item.detail.includes(name), `${name} detail should include a signature`);
  }
}

// time. / task. / temp. member suggestions
{
  const time = labels(core.getCompletions('time.', ''));
  assert.deepStrictEqual(time, ['sleep', 'wait', 'clock', 'os', 'date']);
  const timePartial = labels(core.getCompletions('time.cl', ''));
  assert(timePartial.includes('clock'), 'partial member suggestions should be returned');

  const task = labels(core.getCompletions('task.', ''));
  assert.deepStrictEqual(task, ['spawn', 'thread', 'channel']);

  const temp = labels(core.getCompletions('temp.', ''));
  assert.deepStrictEqual(temp, ['left', 'set', 'reset', 'add', 'lock']);

  const math = labels(core.getCompletions('math.', ''));
  for (const name of ['abs', 'floor', 'ceil', 'round', 'trunc', 'sqrt', 'pow', 'sign', 'min', 'max', 'clamp', 'pi', 'e']) {
    assert(math.includes(name), `missing math member: ${name}`);
  }
  const random = labels(core.getCompletions('random.', ''));
  for (const name of ['seed', 'float', 'next', 'int', 'bool', 'pick', 'shuffle']) {
    assert(random.includes(name), `missing random member: ${name}`);
  }
  const json = labels(core.getCompletions('json.', ''));
  assert.deepStrictEqual(json, ['parse', 'stringify']);
  const fs = labels(core.getCompletions('fs.', ''));
  for (const name of ['read', 'write', 'append', 'exists', 'remove', 'listDir', 'mkdir']) {
    assert(fs.includes(name), `missing fs member: ${name}`);
  }
  assert(core.getHover('remove', 'fs.', '').detail === 'fs.remove(path) -> nil');
}

// Common methods after a dot
{
  const methods = labels(core.getCompletions('table.', ''));
  for (const name of ['len', 'upper', 'lower', 'trim', 'contains', 'split', 'slice', 'replace', 'startsWith', 'endsWith', 'push', 'pop', 'hasKey', 'remove', 'join', 'reverse', 'sort', 'copy', 'toString', 'floor', 'ceil', 'abs', 'start', 'join', 'cancel', 'status', 'error', 'send', 'recv', 'tryRecv']) {
    assert(methods.includes(name), `missing method: ${name}`);
  }
  assert(!methods.includes('print'), 'built-in print must not appear in the method list');
}

// Symbols declared in the document (variables, functions, parameters, for-in, for-c, catch)
{
  const doc = [
    'var count: Number = 0',
    'val constant = 1',
    'public function add(a: Number, b: Number = 2): Number { return a + b }',
    'for i = 0, i < 3, i++ { }',
    'for k, v in pairs([1, 2]) { }',
    'try { error("x") } catch err { }',
  ].join('\n');
  const list = core.getCompletions('ad', doc);
  assert.strictEqual(find(list, 'count').kind, 'variable');
  assert.strictEqual(find(list, 'constant').kind, 'variable');
  const fn = find(list, 'add');
  assert(fn, 'missing function symbol');
  assert.strictEqual(fn.kind, 'function');
  assert(fn.detail.includes('add(a: Number, b: Number = 2)'), `signature detail: ${fn.detail}`);
  for (const name of ['a', 'b', 'i', 'k', 'v', 'err']) {
    assert(find(list, name), `missing local symbol: ${name}`);
  }
  // The same name must not be suggested more than once.
  const count = list.filter((e) => e.label === 'count').length;
  assert.strictEqual(count, 1);
}

// self. class members
{
  const doc = [
    'val Player = class {',
    '    public var name: String = "x"',
    '    private var health: Number = 100',
    '    public function init(name: String) { self.name = name }',
    '    public function takeDamage(m: Number) { self.health = self.health - m }',
    '}',
  ].join('\n');
  const selfMembers = labels(core.getCompletions('self.', doc));
  for (const name of ['name', 'health', 'init', 'takeDamage']) {
    assert(selfMembers.includes(name), `missing self member: ${name}`);
  }
  assert(!selfMembers.includes('push'), 'table methods must not appear in a self context');
  // Without a class in the document, fall back to common methods.
  assert(labels(core.getCompletions('self.', '')).includes('len'));
}

// kind/message/line/file on a catch variable
{
  const doc = 'try { error("x") } catch err { print(err.kind) }';
  const members = labels(core.getCompletions('err.', doc));
  assert.deepStrictEqual(members, ['kind', 'message', 'line', 'file', 'trace']);
}

// User-defined classes are suggested and usable as type names
{
  const doc = [
    'val Fighter = class {',
    '    public var hp: Number = 10',
    '    public function hit() { self.hp = self.hp - 1 }',
    '}',
    'function attack(x: Fighter) { return x.hp }',
  ].join('\n');
  const list = core.getCompletions('Fi', doc);
  const cls = find(list, 'Fighter');
  assert(cls, 'missing class symbol');
  assert.strictEqual(cls.kind, 'class');
  assert.strictEqual(list.filter((e) => e.label === 'Fighter').length, 1, 'class must not also be a variable');
  assert.strictEqual(find(list, 'hp').kind, 'variable');
  const types = core.getTypeNames(doc);
  assert(types.includes('Fighter') && types.includes('Number'));
}

// --check output parsing
{
  const parsed = core.parseCheckOutput('OK file.lull\n');
  assert.deepStrictEqual(parsed, []);
  const out = "SyntaxError: drop '==' after 'case' in a condition-mode switch (write 'case expr') (4:12)\n";
  const errors = core.parseCheckOutput(out);
  assert.strictEqual(errors.length, 1);
  assert.strictEqual(errors[0].kind, 'SyntaxError');
  assert.strictEqual(errors[0].line, 4);
  assert.strictEqual(errors[0].col, 12);
  assert(errors[0].message.includes("drop '==' after 'case'"));
  const multi = core.parseCheckOutput('RuntimeError: boom (2:3)\r\nTypeError: bad (7:1)\r\n');
  assert.strictEqual(multi.length, 2);
  assert.strictEqual(multi[1].kind, 'TypeError');
  assert.strictEqual(multi[1].line, 7);
}

// Quick fixes
{
  const line = '    case == x {';
  const fixes = core.buildQuickFixes(line, "drop '==' after 'case' in a condition-mode switch (write 'case expr')", []);
  assert.strictEqual(fixes.length, 1);
  assert.strictEqual(fixes[0].title, "Replace 'case ==' with 'case'");
  assert.strictEqual(fixes[0].newText, 'case ');
  assert.strictEqual(line.slice(0, fixes[0].startChar) + fixes[0].newText + line.slice(fixes[0].endChar), '    case x {');

  const typedLine = 'function f(x: Bogus) {}';
  const unknown = core.buildQuickFixes(typedLine, "Unknown type 'Bogus'", ['Number', 'String', 'Fighter']);
  assert(unknown.some((f) => f.title === 'Change type to Fighter' && f.newText === ': Fighter'));
  assert(unknown.some((f) => f.title === "Remove type annotation 'Bogus'" && f.newText === ''));
  const removed = typedLine.slice(0, unknown.find((f) => f.newText === '').startChar)
    + unknown.find((f) => f.newText === '').newText
    + typedLine.slice(unknown.find((f) => f.newText === '').endChar);
  assert.strictEqual(removed, 'function f(x) {}');
  assert.deepStrictEqual(core.buildQuickFixes('var x = 1', 'some other error', ['Number']), []);
}

// Hover info
{
  const clock = core.getHover('clock', 'time.', '');
  assert(clock && clock.detail === 'time.clock() -> Number');
  const print = core.getHover('print', '', '');
  assert(print && print.detail.includes('print('));
  const kw = core.getHover('while', '', '');
  assert(kw && kw.kind === 'keyword');
  assert.strictEqual(core.getHover('nosuchname', '', ''), undefined);
  const sym = core.getHover('add', '', 'function add(x) { return x }');
  assert(sym && sym.kind === 'function');
}

console.log('core.test.js: all completion tests passed');
