'use strict';

// lull otomatik tamamlama verisi ve saf tamamlama mantigi.
// Bu dosya `vscode` modulune bagimli degildir; `node test/core.test.js` ile test edilir.

const KEYWORDS = [
  { label: 'var', kind: 'keyword', detail: 'Degistirilebilir degisken' },
  { label: 'val', kind: 'keyword', detail: 'Sabit degisken (yeniden atanamaz)' },
  { label: 'function', kind: 'keyword', detail: 'Fonksiyon tanimi' },
  { label: 'class', kind: 'keyword', detail: 'Sinif tanimi' },
  { label: 'public', kind: 'keyword', detail: 'Global / sinifta public uye' },
  { label: 'private', kind: 'keyword', detail: 'Local / sinifta private uye' },
  { label: 'local', kind: 'keyword', detail: 'Yerel kapsam (private esdegeri)' },
  { label: 'global', kind: 'keyword', detail: 'Global kapsam (public esdegeri)' },
  { label: 'self', kind: 'keyword', detail: 'Metot icindeki sinif ornegi' },
  { label: 'temp', kind: 'keyword', detail: 'temp(okuma, yazma) kotali degisken' },
  { label: 'if', kind: 'keyword', detail: 'if kosul { ... }' },
  { label: 'elseif', kind: 'keyword', detail: 'elseif kosul { ... }' },
  { label: 'else', kind: 'keyword', detail: 'else { ... }' },
  { label: 'then', kind: 'keyword', detail: 'Opsiyonel: if ... then { ... }' },
  { label: 'while', kind: 'keyword', detail: 'while kosul { ... }' },
  { label: 'do', kind: 'keyword', detail: 'Opsiyonel: while/for ... do { ... }' },
  { label: 'for', kind: 'keyword', detail: 'for i = 0, i < n, i++ { ... }' },
  { label: 'in', kind: 'keyword', detail: 'for k, v in pairs(tbl) { ... }' },
  { label: 'loop', kind: 'keyword', detail: 'loop { ... } / loop(mikrosaniye) { ... }' },
  { label: 'repeat', kind: 'keyword', detail: 'repeat { ... } until kosul' },
  { label: 'until', kind: 'keyword', detail: 'repeat ... until kosul' },
  { label: 'switch', kind: 'keyword', detail: 'switch deger { case ... } / switch { case kosul }' },
  { label: 'case', kind: 'keyword', detail: 'switch case dali' },
  { label: 'default', kind: 'keyword', detail: 'switch varsayilan dali' },
  { label: 'break', kind: 'keyword', detail: 'Donguyu / switch dali kes' },
  { label: 'continue', kind: 'keyword', detail: 'Sonraki dongu turuna gec' },
  { label: 'try', kind: 'keyword', detail: 'try { ... } catch hata { ... }' },
  { label: 'catch', kind: 'keyword', detail: 'Hata yakalama blogu' },
  { label: 'return', kind: 'keyword', detail: 'Deger dondur' },
  { label: 'and', kind: 'keyword', detail: 'Mantiksal VE (kisa devreli)' },
  { label: 'or', kind: 'keyword', detail: 'Mantiksal VEYA (kisa devreli)' },
  { label: 'not', kind: 'keyword', detail: 'Mantiksal degil' },
];

const TYPES = [
  { label: 'Number', kind: 'type', detail: 'Sayi (f64)' },
  { label: 'String', kind: 'type', detail: 'Metin' },
  { label: 'Boolean', kind: 'type', detail: 'true / false' },
  { label: 'Table', kind: 'type', detail: 'Birlesik dizi + harita' },
  { label: 'Function', kind: 'type', detail: 'Fonksiyon / closure' },
  { label: 'Class', kind: 'type', detail: 'Sinif' },
  { label: 'Instance', kind: 'type', detail: 'Sinif ornegi' },
  { label: 'Thread', kind: 'type', detail: 'task thread handle' },
  { label: 'Channel', kind: 'type', detail: 'task kanali' },
  { label: 'Any', kind: 'type', detail: 'Herhangi bir tip' },
  { label: 'Nil', kind: 'type', detail: 'nil tipi' },
];

const CONSTANTS = [
  { label: 'true', kind: 'constant', detail: 'Boolean dogru' },
  { label: 'false', kind: 'constant', detail: 'Boolean yanlis' },
  { label: 'nil', kind: 'constant', detail: 'Bos deger' },
];

const BUILTINS = [
  { label: 'print', kind: 'builtin', detail: 'print(...degerler) -> nil', documentation: 'Argumanlari tek boslukla birlestirip tek satir yazar.' },
  { label: 'input', kind: 'builtin', detail: 'input(prompt?) -> String', documentation: 'Host uzerinden kullanicidan satir okur.' },
  { label: 'pairs', kind: 'builtin', detail: 'pairs(tablo) -> yalniz for-in', documentation: 'Yalnizca `for k, v in pairs(tablo)` ozel formunda kullanilir.' },
  { label: 'len', kind: 'builtin', detail: 'len(x) -> Number', documentation: 'String veya Table uzunlugu.' },
  { label: 'typeof', kind: 'builtin', detail: 'typeof(x) -> String', documentation: 'Degerin tip adini dondurur.' },
  { label: 'toString', kind: 'builtin', detail: 'toString(x) -> String', documentation: 'Degeri String\'e cevirir.' },
  { label: 'toNumber', kind: 'builtin', detail: 'toNumber(x) -> Number | nil', documentation: 'Sayiya cevirir; basarisizsa nil.' },
  { label: 'error', kind: 'builtin', detail: 'error(mesaj)', documentation: 'RuntimeError firlatir; try/catch ile yakalanabilir.' },
  { label: 'import', kind: 'builtin', detail: 'import("dosya.lull") -> Table | Any', documentation: 'Modulu yukler (bir kez calisir, cache\'lenir).' },
];

const MEMBER_GROUPS = {
  time: {
    detail: 'time kutuphanesi',
    members: [
      { label: 'sleep', kind: 'method', detail: 'time.sleep(sn) -> nil', documentation: 'Verilen saniye kadar uyur.' },
      { label: 'wait', kind: 'method', detail: 'time.wait(sn) -> Number', documentation: 'Verilen sureyi bekler, gecen gercek sureyi saniye olarak dondurur.' },
      { label: 'clock', kind: 'method', detail: 'time.clock() -> Number', documentation: 'Baslangictan beri gecen sureyi saniye olarak dondurur.' },
      { label: 'os', kind: 'method', detail: 'time.os() -> String', documentation: 'Isletim sistemi adini dondurur.' },
      { label: 'date', kind: 'method', detail: 'time.date(fmt?) -> String', documentation: 'UTC tarih/saat metni; varsayilan bicim `YYYY-MM-DD HH:mm:ss`.' },
    ],
  },
  task: {
    detail: 'task kutuphanesi',
    members: [
      { label: 'spawn', kind: 'method', detail: 'task.spawn(fn, ...args) -> Thread', documentation: 'Izole VM ile thread handle olusturur; `.start()` gerekir.' },
      { label: 'thread', kind: 'method', detail: 'task.thread(fn, ...args) -> Thread', documentation: 'Izole VM ile thread handle olusturur; `.start()` gerekir.' },
      { label: 'channel', kind: 'method', detail: 'task.channel() -> Channel', documentation: 'Thread\'ler arasi kanal olusturur.' },
    ],
  },
  temp: {
    detail: 'temp yardimcilari',
    members: [
      { label: 'left', kind: 'method', detail: 'temp.left(x) -> Table', documentation: 'Kalan `[read = r, write = w]` kotasini dondurur.' },
      { label: 'set', kind: 'method', detail: 'temp.set(x, r, w) -> nil', documentation: 'Kotayi bastan ayarlar.' },
      { label: 'add', kind: 'method', detail: 'temp.add(x, dr, dw) -> nil', documentation: 'Kotaya ekler/eksiltir (alt sinir 0).' },
      { label: 'lock', kind: 'method', detail: 'temp.lock(x) -> nil', documentation: 'Kalan kotayi (0, 0) yapar.' },
    ],
  },
};

const COMMON_METHODS = [
  { label: 'len', kind: 'method', detail: '.len() -> Number', documentation: 'String veya Table uzunlugu.' },
  { label: 'upper', kind: 'method', detail: '.upper() -> String', documentation: 'String\'i buyuk harfe cevirir.' },
  { label: 'lower', kind: 'method', detail: '.lower() -> String', documentation: 'String\'i kucuk harfe cevirir.' },
  { label: 'trim', kind: 'method', detail: '.trim() -> String', documentation: 'Bastaki/sondaki bosluklari temizler.' },
  { label: 'contains', kind: 'method', detail: '.contains(s) -> Boolean', documentation: 'String icinde alt metin arar.' },
  { label: 'push', kind: 'method', detail: '.push(v) -> nil', documentation: 'Table\'in sonuna eleman ekler.' },
  { label: 'pop', kind: 'method', detail: '.pop() -> Any', documentation: 'Table\'in son elemanini cikarir.' },
  { label: 'hasKey', kind: 'method', detail: '.hasKey(k) -> Boolean', documentation: 'Table\'de anahtar var mi.' },
  { label: 'remove', kind: 'method', detail: '.remove(k) -> Any', documentation: 'Anahtari Table\'den siler.' },
  { label: 'toString', kind: 'method', detail: '.toString() -> String', documentation: 'Sayiyi String\'e cevirir.' },
  { label: 'floor', kind: 'method', detail: '.floor() -> Number', documentation: 'Asagi yuvarlar.' },
  { label: 'ceil', kind: 'method', detail: '.ceil() -> Number', documentation: 'Yukari yuvarlar.' },
  { label: 'abs', kind: 'method', detail: '.abs() -> Number', documentation: 'Mutlak deger.' },
  { label: 'start', kind: 'method', detail: '.start() -> nil', documentation: 'Thread\'i baslatir.' },
  { label: 'join', kind: 'method', detail: '.join() -> nil', documentation: 'Thread\'in bitmesini bekler.' },
  { label: 'cancel', kind: 'method', detail: '.cancel() -> nil', documentation: 'Thread\'i iptal eder.' },
  { label: 'status', kind: 'method', detail: '.status() -> String', documentation: '"ready" | "running" | "done" | "cancelled".' },
  { label: 'send', kind: 'method', detail: '.send(deger) -> nil', documentation: 'Kanala deger yollar.' },
  { label: 'recv', kind: 'method', detail: '.recv() -> Any', documentation: 'Kanaldan deger gelene kadar bekler.' },
  { label: 'tryRecv', kind: 'method', detail: '.tryRecv() -> Any', documentation: 'Kanalda deger varsa dondurur, yoksa nil.' },
];

const ERROR_MEMBERS = [
  { label: 'kind', kind: 'property', detail: 'String hata turu', documentation: 'Ornek: `String`, `TypeError`, `TempExpiredError`.' },
  { label: 'message', kind: 'property', detail: 'String hata mesaji', documentation: 'Hata aciklamasi.' },
];

function addSymbol(map, entry) {
  if (!entry.label || map.has(entry.label)) return;
  map.set(entry.label, entry);
}

function splitParams(raw) {
  const names = [];
  let depth = 0;
  let cur = '';
  for (const ch of raw) {
    if (ch === '(' || ch === '[' || ch === '{') depth++;
    else if (ch === ')' || ch === ']' || ch === '}') depth--;
    if (ch === ',' && depth === 0) {
      names.push(cur);
      cur = '';
    } else {
      cur += ch;
    }
  }
  if (cur.trim()) names.push(cur);
  return names
    .map((part) => part.trim().split('=')[0].split(':')[0].trim())
    .filter((name) => /^[A-Za-z_]\w*$/.test(name));
}

/** Belgedeki degisken, fonksiyon, parametre, dongu ve catch adlarini toplar. */
function scanSymbols(text) {
  const map = new Map();
  let m;

  const declRe = /\b(?:public|private|global|local)?\s*(var|val)\s+([A-Za-z_]\w*)/g;
  while ((m = declRe.exec(text)) !== null) {
    addSymbol(map, { label: m[2], kind: 'variable', detail: `${m[1]} degiskeni` });
  }

  const fnRe = /\bfunction\s+([A-Za-z_]\w*)\s*\(([^)\n]*)\)/g;
  while ((m = fnRe.exec(text)) !== null) {
    addSymbol(map, {
      label: m[1],
      kind: 'function',
      detail: `function ${m[1]}(${m[2].trim()})`,
      documentation: m[2].trim() ? `Parametreler: ${m[2].trim()}` : 'Parametresiz fonksiyon.',
    });
  }

  const paramsRe = /\bfunction(?:\s+[A-Za-z_]\w*)?\s*\(([^)\n]*)\)/g;
  while ((m = paramsRe.exec(text)) !== null) {
    for (const name of splitParams(m[1])) {
      addSymbol(map, { label: name, kind: 'variable', detail: 'parametre' });
    }
  }

  const forInRe = /\bfor\s+([A-Za-z_]\w*)(?:\s*,\s*([A-Za-z_]\w*))?\s+in\s+pairs\b/g;
  while ((m = forInRe.exec(text)) !== null) {
    addSymbol(map, { label: m[1], kind: 'variable', detail: 'for-in anahtari' });
    if (m[2]) addSymbol(map, { label: m[2], kind: 'variable', detail: 'for-in degeri' });
  }

  const forCRe = /\bfor\s+([A-Za-z_]\w*)\s*=/g;
  while ((m = forCRe.exec(text)) !== null) {
    addSymbol(map, { label: m[1], kind: 'variable', detail: 'for dongu degiskeni' });
  }

  const catchRe = /\bcatch\s+([A-Za-z_]\w*)/g;
  while ((m = catchRe.exec(text)) !== null) {
    addSymbol(map, { label: m[1], kind: 'variable', detail: 'catch hata degiskeni' });
  }

  return Array.from(map.values());
}

/** `class { ... }` govdelerinin metnini (string'ler haric) cikarir. */
function classBodyText(text) {
  const chunks = [];
  const re = /\bclass\s*\{/g;
  let m;
  while ((m = re.exec(text)) !== null) {
    const start = m.index + m[0].length;
    let depth = 1;
    let inStr = false;
    let i = start;
    for (; i < text.length; i++) {
      const ch = text[i];
      if (inStr) {
        if (ch === '\\') i++;
        else if (ch === '"') inStr = false;
        continue;
      }
      if (ch === '"') inStr = true;
      else if (ch === '{') depth++;
      else if (ch === '}') {
        depth--;
        if (depth === 0) {
          chunks.push(text.slice(start, i));
          re.lastIndex = i + 1;
          break;
        }
      }
    }
  }
  return chunks.join('\n');
}

function scanClassMembers(text) {
  const map = new Map();
  const re = /\b(public|private)\s+(var|function)\s+([A-Za-z_]\w*)/g;
  const body = classBodyText(text);
  let m;
  while ((m = re.exec(body)) !== null) {
    addSymbol(map, {
      label: m[3],
      kind: m[2] === 'function' ? 'method' : 'property',
      detail: `${m[1]} ${m[2]} ${m[3]}`,
    });
  }
  return Array.from(map.values());
}

function scanCatchNames(text) {
  const set = new Set();
  const re = /\bcatch\s+([A-Za-z_]\w*)/g;
  let m;
  while ((m = re.exec(text)) !== null) set.add(m[1]);
  return set;
}

function getCompletions(linePrefix, documentText) {
  const text = documentText || '';
  const dotMatch = /\.([A-Za-z_]\w*)?$/.exec(linePrefix);

  if (dotMatch) {
    const beforeDot = linePrefix.slice(0, dotMatch.index);
    const baseMatch = /([A-Za-z_]\w*)$/.exec(beforeDot);
    const base = baseMatch ? baseMatch[1] : '';

    const group = MEMBER_GROUPS[base];
    if (group) return group.members.slice();

    if (base === 'self') {
      const classMembers = scanClassMembers(text);
      if (classMembers.length > 0) return classMembers;
      return COMMON_METHODS.slice();
    }

    if (base && scanCatchNames(text).has(base)) {
      return ERROR_MEMBERS.slice();
    }

    return COMMON_METHODS.slice();
  }

  const symbols = scanSymbols(text);
  const seen = new Set();
  const out = [];

  const push = (entry) => {
    if (seen.has(entry.label)) return;
    seen.add(entry.label);
    out.push(entry);
  };

  for (const symbol of symbols) push(symbol);
  for (const kw of KEYWORDS) push(kw);
  for (const type of TYPES) push(type);
  for (const constant of CONSTANTS) push(constant);
  for (const builtin of BUILTINS) push(builtin);

  return out;
}

function allNamedEntries() {
  const entries = [];
  const push = (entry, prefix) => {
    if (prefix) entries.push({ entry, prefix });
  };
  for (const groupName of Object.keys(MEMBER_GROUPS)) {
    for (const member of MEMBER_GROUPS[groupName].members) push(member, groupName);
  }
  for (const method of COMMON_METHODS) push(method, '');
  for (const errorMember of ERROR_MEMBERS) push(errorMember, '');
  for (const kw of KEYWORDS) push(kw, '');
  for (const type of TYPES) push(type, '');
  for (const constant of CONSTANTS) push(constant, '');
  for (const builtin of BUILTINS) push(builtin, '');
  return entries;
}

function getHover(word, lineBeforeWord, documentText) {
  const text = documentText || '';
  const dotBase = /([A-Za-z_]\w*)\.$/.exec(lineBeforeWord);
  if (dotBase) {
    const base = dotBase[1];
    const group = MEMBER_GROUPS[base];
    if (group) {
      const found = group.members.find((m) => m.label === word);
      if (found) return found;
    }
    if (base === 'self') {
      const found = scanClassMembers(text).find((m) => m.label === word);
      if (found) return found;
    }
    const method = COMMON_METHODS.find((m) => m.label === word);
    if (method) return method;
    const errorMember = ERROR_MEMBERS.find((m) => m.label === word);
    if (errorMember) return errorMember;
  }

  const symbol = scanSymbols(text).find((s) => s.label === word);
  if (symbol) return symbol;

  const all = [...KEYWORDS, ...TYPES, ...CONSTANTS, ...BUILTINS];
  return all.find((e) => e.label === word);
}

module.exports = {
  getCompletions,
  getHover,
  scanSymbols,
  MEMBER_GROUPS,
  allNamedEntries,
};
