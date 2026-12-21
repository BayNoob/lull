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
  assert.deepStrictEqual(temp, ['left', 'set', 'add', 'lock']);
}

// Common methods after a dot
{
  const methods = labels(core.getCompletions('table.', ''));
  for (const name of ['len', 'upper', 'lower', 'trim', 'contains', 'push', 'pop', 'hasKey', 'remove', 'toString', 'floor', 'ceil', 'abs', 'start', 'join', 'cancel', 'status', 'send', 'recv', 'tryRecv']) {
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

// kind/message on a catch variable
{
  const doc = 'try { error("x") } catch err { print(err.kind) }';
  const members = labels(core.getCompletions('err.', doc));
  assert.deepStrictEqual(members, ['kind', 'message']);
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
