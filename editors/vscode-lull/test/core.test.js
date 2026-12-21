'use strict';

const assert = require('assert');
const core = require('../core');

function labels(entries) {
  return entries.map((e) => e.label);
}

function find(entries, label) {
  return entries.find((e) => e.label === label);
}

// Anahtar kelime, tip, sabit ve yerlesikler
{
  const list = core.getCompletions('', '');
  for (const name of ['var', 'val', 'function', 'class', 'if', 'elseif', 'while', 'for', 'repeat', 'switch', 'try', 'catch', 'return', 'and', 'or', 'not', 'temp']) {
    const item = find(list, name);
    assert(item, `anahtar kelime eksik: ${name}`);
    assert.strictEqual(item.kind, 'keyword', `${name} keyword olmali`);
  }
  for (const name of ['Number', 'String', 'Boolean', 'Table', 'Function', 'Class', 'Instance', 'Thread', 'Channel', 'Any', 'Nil']) {
    const item = find(list, name);
    assert(item, `tip eksik: ${name}`);
    assert.strictEqual(item.kind, 'type');
  }
  for (const name of ['true', 'false', 'nil']) {
    assert.strictEqual(find(list, name).kind, 'constant');
  }
  for (const name of ['print', 'input', 'pairs', 'len', 'typeof', 'toString', 'toNumber', 'error', 'import']) {
    const item = find(list, name);
    assert(item, `yerlesik eksik: ${name}`);
    assert.strictEqual(item.kind, 'builtin');
    assert(item.detail && item.detail.includes(name), `${name} detayda imza olmali`);
  }
}

// time. / task. / temp. uye onerileri
{
  const time = labels(core.getCompletions('time.', ''));
  assert.deepStrictEqual(time, ['sleep', 'wait', 'clock', 'os', 'date']);
  const timePartial = labels(core.getCompletions('time.cl', ''));
  assert(timePartial.includes('clock'), 'kismi uye onerisi gelmeli');

  const task = labels(core.getCompletions('task.', ''));
  assert.deepStrictEqual(task, ['spawn', 'thread', 'channel']);

  const temp = labels(core.getCompletions('temp.', ''));
  assert.deepStrictEqual(temp, ['left', 'set', 'add', 'lock']);
}

// Genel nokta sonrasi metotlar
{
  const methods = labels(core.getCompletions('veri.', ''));
  for (const name of ['len', 'upper', 'lower', 'trim', 'contains', 'push', 'pop', 'hasKey', 'remove', 'toString', 'floor', 'ceil', 'abs', 'start', 'join', 'cancel', 'status', 'send', 'recv', 'tryRecv']) {
    assert(methods.includes(name), `metot eksik: ${name}`);
  }
  assert(!methods.includes('print'), 'yerlesik print metot listesine karismamali');
}

// Belge icindeki semboller (degisken, fonksiyon, parametre, for-in, for-c, catch)
{
  const doc = [
    'var sayac: Number = 0',
    'val sabit = 1',
    'public function topla(a: Number, b: Number = 2): Number { return a + b }',
    'for i = 0, i < 3, i++ { }',
    'for k, v in pairs([1, 2]) { }',
    'try { error("x") } catch hata { }',
  ].join('\n');
  const list = core.getCompletions('to', doc);
  assert.strictEqual(find(list, 'sayac').kind, 'variable');
  assert.strictEqual(find(list, 'sabit').kind, 'variable');
  const fn = find(list, 'topla');
  assert(fn, 'fonksiyon sembolu eksik');
  assert.strictEqual(fn.kind, 'function');
  assert(fn.detail.includes('topla(a: Number, b: Number = 2)'), `imza detayi: ${fn.detail}`);
  for (const name of ['a', 'b', 'i', 'k', 'v', 'hata']) {
    assert(find(list, name), `yerel sembol eksik: ${name}`);
  }
  // Ayni isim birden fazla kez onerilmemeli.
  const count = list.filter((e) => e.label === 'sayac').length;
  assert.strictEqual(count, 1);
}

// self. sinif uyeleri
{
  const doc = [
    'val Oyuncu = class {',
    '    public var ad: String = "x"',
    '    private var can: Number = 100',
    '    public function init(ad: String) { self.ad = ad }',
    '    public function hasarAl(m: Number) { self.can = self.can - m }',
    '}',
  ].join('\n');
  const selfMembers = labels(core.getCompletions('self.', doc));
  for (const name of ['ad', 'can', 'init', 'hasarAl']) {
    assert(selfMembers.includes(name), `self uyesi eksik: ${name}`);
  }
  assert(!selfMembers.includes('push'), 'self baglaminda tablo metotlari gelmemeli');
  // Sinif yoksa genel metotlara duser.
  assert(labels(core.getCompletions('self.', '')).includes('len'));
}

// catch degiskeni uzerinde kind/message
{
  const doc = 'try { error("x") } catch err { print(err.kind) }';
  const members = labels(core.getCompletions('err.', doc));
  assert.deepStrictEqual(members, ['kind', 'message']);
}

// Hover bilgisi
{
  const clock = core.getHover('clock', 'time.', '');
  assert(clock && clock.detail === 'time.clock() -> Number');
  const print = core.getHover('print', '', '');
  assert(print && print.detail.includes('print('));
  const kw = core.getHover('while', '', '');
  assert(kw && kw.kind === 'keyword');
  assert.strictEqual(core.getHover('yokboyle', '', ''), undefined);
  const sym = core.getHover('topla', '', 'function topla(x) { return x }');
  assert(sym && sym.kind === 'function');
}

console.log('core.test.js: tum tamamlama testleri gecti');
