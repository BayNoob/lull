'use strict';

// lull autocomplete data and pure completion logic.
// This file does not depend on the `vscode` module; it is tested with `node test/core.test.js`.

const KEYWORDS = [
  { label: 'var', kind: 'keyword', detail: 'Mutable variable' },
  { label: 'val', kind: 'keyword', detail: 'Constant variable (cannot be reassigned)' },
  { label: 'function', kind: 'keyword', detail: 'Function declaration' },
  { label: 'class', kind: 'keyword', detail: 'Class declaration' },
  { label: 'public', kind: 'keyword', detail: 'Global / public class member' },
  { label: 'private', kind: 'keyword', detail: 'Local / private class member' },
  { label: 'local', kind: 'keyword', detail: 'Local scope (alias of private)' },
  { label: 'global', kind: 'keyword', detail: 'Global scope (alias of public)' },
  { label: 'self', kind: 'keyword', detail: 'Class instance inside a method' },
  { label: 'temp', kind: 'keyword', detail: 'temp(read, write) quota variable' },
  { label: 'if', kind: 'keyword', detail: 'if condition { ... }' },
  { label: 'elseif', kind: 'keyword', detail: 'elseif condition { ... }' },
  { label: 'else', kind: 'keyword', detail: 'else { ... }' },
  { label: 'then', kind: 'keyword', detail: 'Optional: if ... then { ... }' },
  { label: 'while', kind: 'keyword', detail: 'while condition { ... }' },
  { label: 'do', kind: 'keyword', detail: 'Optional: while/for ... do { ... }' },
  { label: 'for', kind: 'keyword', detail: 'for i = 0, i < n, i++ { ... }' },
  { label: 'in', kind: 'keyword', detail: 'for k, v in pairs(tbl) { ... }' },
  { label: 'loop', kind: 'keyword', detail: 'loop { ... } / loop(microseconds) { ... }' },
  { label: 'repeat', kind: 'keyword', detail: 'repeat { ... } until condition' },
  { label: 'until', kind: 'keyword', detail: 'repeat ... until condition' },
  { label: 'switch', kind: 'keyword', detail: 'switch value { case ... } / switch { case condition }' },
  { label: 'case', kind: 'keyword', detail: 'switch case branch' },
  { label: 'default', kind: 'keyword', detail: 'switch default branch' },
  { label: 'break', kind: 'keyword', detail: 'break / break loop / break switch' },
  { label: 'continue', kind: 'keyword', detail: 'Continue to the next loop iteration' },
  { label: 'try', kind: 'keyword', detail: 'try { ... } catch err { ... }' },
  { label: 'catch', kind: 'keyword', detail: 'Error handling block' },
  { label: 'return', kind: 'keyword', detail: 'Return a value' },
  { label: 'and', kind: 'keyword', detail: 'Logical AND (short-circuit)' },
  { label: 'or', kind: 'keyword', detail: 'Logical OR (short-circuit)' },
  { label: 'not', kind: 'keyword', detail: 'Logical negation' },
];

const TYPES = [
  { label: 'Number', kind: 'type', detail: 'Number (f64)' },
  { label: 'String', kind: 'type', detail: 'Text' },
  { label: 'Boolean', kind: 'type', detail: 'true / false' },
  { label: 'Table', kind: 'type', detail: 'Unified array + map' },
  { label: 'Function', kind: 'type', detail: 'Function / closure' },
  { label: 'Class', kind: 'type', detail: 'Class' },
  { label: 'Instance', kind: 'type', detail: 'Class instance' },
  { label: 'Thread', kind: 'type', detail: 'task thread handle' },
  { label: 'Channel', kind: 'type', detail: 'task channel' },
  { label: 'Any', kind: 'type', detail: 'Any type' },
  { label: 'Nil', kind: 'type', detail: 'nil type' },
];

const CONSTANTS = [
  { label: 'true', kind: 'constant', detail: 'Boolean true' },
  { label: 'false', kind: 'constant', detail: 'Boolean false' },
  { label: 'nil', kind: 'constant', detail: 'Empty value' },
];

const BUILTINS = [
  { label: 'print', kind: 'builtin', detail: 'print(...values) -> nil', documentation: 'Joins arguments with a single space and writes one line.' },
  { label: 'input', kind: 'builtin', detail: 'input(prompt?) -> String', documentation: 'Reads a line from the user through the Host.' },
  { label: 'pairs', kind: 'builtin', detail: 'pairs(table) -> for-in only', documentation: 'Only used in the special form `for k, v in pairs(table)`.' },
  { label: 'len', kind: 'builtin', detail: 'len(x) -> Number', documentation: 'Length of a String or Table.' },
  { label: 'typeof', kind: 'builtin', detail: 'typeof(x) -> String', documentation: 'Returns the type name of a value.' },
  { label: 'toString', kind: 'builtin', detail: 'toString(x) -> String', documentation: 'Converts a value to a String.' },
  { label: 'toNumber', kind: 'builtin', detail: 'toNumber(x) -> Number | nil', documentation: 'Converts to a number; nil on failure.' },
  { label: 'error', kind: 'builtin', detail: 'error(message)', documentation: 'Raises a RuntimeError; catchable with try/catch.' },
  { label: 'import', kind: 'builtin', detail: 'import("file.lull") -> Table | Any', documentation: 'Loads a module (runs once, cached).' },
];

const MEMBER_GROUPS = {
  time: {
    detail: 'time library',
    members: [
      { label: 'sleep', kind: 'method', detail: 'time.sleep(secs) -> nil', documentation: 'Sleeps for the given number of seconds.' },
      { label: 'wait', kind: 'method', detail: 'time.wait(secs) -> Number', documentation: 'Waits for the given duration and returns the actual elapsed seconds.' },
      { label: 'clock', kind: 'method', detail: 'time.clock() -> Number', documentation: 'Returns seconds elapsed since start.' },
      { label: 'os', kind: 'method', detail: 'time.os() -> String', documentation: 'Returns the operating system name.' },
      { label: 'date', kind: 'method', detail: 'time.date(fmt?) -> String', documentation: 'UTC date/time text; default format `YYYY-MM-DD HH:mm:ss`.' },
    ],
  },
  task: {
    detail: 'task library',
    members: [
      { label: 'spawn', kind: 'method', detail: 'task.spawn(fn, ...args) -> Thread', documentation: 'Creates an isolated-VM thread handle; call `.start()` to run it.' },
      { label: 'thread', kind: 'method', detail: 'task.thread(fn, ...args) -> Thread', documentation: 'Creates an isolated-VM thread handle; call `.start()` to run it.' },
      { label: 'channel', kind: 'method', detail: 'task.channel() -> Channel', documentation: 'Creates an inter-thread channel.' },
    ],
  },
  temp: {
    detail: 'temp helpers',
    members: [
      { label: 'left', kind: 'method', detail: 'temp.left(x) -> Table', documentation: 'Returns remaining quota as `[read = r, write = w]`.' },
      { label: 'set', kind: 'method', detail: 'temp.set(x, r, w) -> nil', documentation: 'Resets the quota from scratch.' },
      { label: 'reset', kind: 'method', detail: 'temp.reset(x, r, w) -> nil', documentation: 'Alias of `temp.set`: resets the quota from scratch.' },
      { label: 'add', kind: 'method', detail: 'temp.add(x, dr, dw) -> nil', documentation: 'Adds/subtracts quota (lower bound 0).' },
      { label: 'lock', kind: 'method', detail: 'temp.lock(x) -> nil', documentation: 'Sets remaining quota to (0, 0).' },
    ],
  },
  math: {
    detail: 'math library',
    members: [
      { label: 'abs', kind: 'method', detail: 'math.abs(n) -> Number', documentation: 'Absolute value.' },
      { label: 'floor', kind: 'method', detail: 'math.floor(n) -> Number', documentation: 'Rounds down.' },
      { label: 'ceil', kind: 'method', detail: 'math.ceil(n) -> Number', documentation: 'Rounds up.' },
      { label: 'round', kind: 'method', detail: 'math.round(n) -> Number', documentation: 'Rounds to the nearest integer.' },
      { label: 'trunc', kind: 'method', detail: 'math.trunc(n) -> Number', documentation: 'Discards the fractional part.' },
      { label: 'sqrt', kind: 'method', detail: 'math.sqrt(n) -> Number', documentation: 'Square root.' },
      { label: 'pow', kind: 'method', detail: 'math.pow(base, exp) -> Number', documentation: 'Raises base to exp.' },
      { label: 'sign', kind: 'method', detail: 'math.sign(n) -> Number', documentation: '-1, 0, or 1; NaN stays NaN.' },
      { label: 'min', kind: 'method', detail: 'math.min(a, b, ...) -> Number', documentation: 'Smallest of at least two Numbers.' },
      { label: 'max', kind: 'method', detail: 'math.max(a, b, ...) -> Number', documentation: 'Largest of at least two Numbers.' },
      { label: 'clamp', kind: 'method', detail: 'math.clamp(n, lo, hi) -> Number', documentation: 'Clamps n into [lo, hi]; lo > hi raises ValueError.' },
      { label: 'pi', kind: 'property', detail: 'math.pi -> Number', documentation: 'Pi (3.14159...).' },
      { label: 'e', kind: 'property', detail: 'math.e -> Number', documentation: 'Euler number (2.71828...).' },
    ],
  },
  random: {
    detail: 'random library',
    members: [
      { label: 'seed', kind: 'method', detail: 'random.seed(n) -> nil', documentation: 'Reseeds this VM\'s PRNG; same seed gives the same sequence.' },
      { label: 'float', kind: 'method', detail: 'random.float() -> Number', documentation: 'Uniform Number in [0, 1).' },
      { label: 'next', kind: 'method', detail: 'random.next() -> Number', documentation: 'Alias of random.float().' },
      { label: 'int', kind: 'method', detail: 'random.int(min, max) -> Number', documentation: 'Inclusive integer in [min, max]; bounds must be safe integers.' },
      { label: 'bool', kind: 'method', detail: 'random.bool(p?) -> Boolean', documentation: 'True with probability p (default 0.5).' },
      { label: 'pick', kind: 'method', detail: 'random.pick(tbl) -> Any', documentation: 'Random occupied positional value; nil when empty.' },
      { label: 'shuffle', kind: 'method', detail: 'random.shuffle(tbl) -> Table', documentation: 'Shuffles positional values in place; returns the table.' },
    ],
  },
  json: {
    detail: 'json virtual module (import("json"))',
    members: [
      { label: 'parse', kind: 'method', detail: 'json.parse(text) -> Any', documentation: 'Strict JSON parser; arrays -> positional Table, objects -> string-keyed Table, null preserved.' },
      { label: 'stringify', kind: 'method', detail: 'json.stringify(value, pretty?) -> String', documentation: 'Serializes to JSON; pretty is omitted/false/nil, true (2 spaces), or integer 0..8.' },
    ],
  },
  fs: {
    detail: 'fs virtual module (import("fs"), Host-gated)',
    members: [
      { label: 'read', kind: 'method', detail: 'fs.read(path) -> String', documentation: 'Reads a text file through the Host.' },
      { label: 'write', kind: 'method', detail: 'fs.write(path, text) -> nil', documentation: 'Writes/overwrites a text file through the Host.' },
      { label: 'append', kind: 'method', detail: 'fs.append(path, text) -> nil', documentation: 'Appends text through the Host.' },
      { label: 'exists', kind: 'method', detail: 'fs.exists(path) -> Boolean', documentation: 'Checks whether a path exists.' },
      { label: 'remove', kind: 'method', detail: 'fs.remove(path) -> nil', documentation: 'Removes a file or empty directory through the Host.' },
      { label: 'listDir', kind: 'method', detail: 'fs.listDir(path) -> Table', documentation: 'Returns sorted entry names as a positional Table.' },
      { label: 'mkdir', kind: 'method', detail: 'fs.mkdir(path) -> nil', documentation: 'Creates a directory (including parents for StdHost).' },
    ],
  },
};

const COMMON_METHODS = [
  { label: 'len', kind: 'method', detail: '.len() -> Number', documentation: 'Length of a String or Table.' },
  { label: 'upper', kind: 'method', detail: '.upper() -> String', documentation: 'Converts a String to upper case.' },
  { label: 'lower', kind: 'method', detail: '.lower() -> String', documentation: 'Converts a String to lower case.' },
  { label: 'trim', kind: 'method', detail: '.trim() -> String', documentation: 'Trims leading and trailing whitespace.' },
  { label: 'contains', kind: 'method', detail: '.contains(s) -> Boolean', documentation: 'Checks whether a String contains a substring.' },
  { label: 'split', kind: 'method', detail: '.split(sep) -> Table', documentation: 'Splits a String; an empty separator splits into characters.' },
  { label: 'slice', kind: 'method', detail: '.slice(start, end?) -> String', documentation: 'UTF-8 character slice with Python-style negative and clamped indices.' },
  { label: 'replace', kind: 'method', detail: '.replace(old, new) -> String', documentation: 'Replaces every occurrence of old with new.' },
  { label: 'startsWith', kind: 'method', detail: '.startsWith(s) -> Boolean', documentation: 'Checks whether a String starts with s.' },
  { label: 'endsWith', kind: 'method', detail: '.endsWith(s) -> Boolean', documentation: 'Checks whether a String ends with s.' },
  { label: 'push', kind: 'method', detail: '.push(v) -> nil', documentation: 'Appends an element to a Table.' },
  { label: 'pop', kind: 'method', detail: '.pop() -> Any', documentation: 'Removes and returns the last Table element.' },
  { label: 'hasKey', kind: 'method', detail: '.hasKey(k) -> Boolean', documentation: 'Checks whether a Table has a key.' },
  { label: 'remove', kind: 'method', detail: '.remove(k) -> Any', documentation: 'Removes a key from a Table.' },
  { label: 'join', kind: 'method', detail: '.join(sep) -> String', documentation: 'Joins positional Table values with sep. On a Thread, `.join()` waits and returns nil.' },
  { label: 'reverse', kind: 'method', detail: '.reverse() -> Table', documentation: 'Reverses positional values in place; returns the receiver.' },
  { label: 'sort', kind: 'method', detail: '.sort() -> Table', documentation: 'Sorts all-Number or all-String positional values in place; returns the receiver.' },
  { label: 'copy', kind: 'method', detail: '.copy() -> Table', documentation: 'Returns a shallow copy of the Table.' },
  { label: 'toString', kind: 'method', detail: '.toString() -> String', documentation: 'Converts a Number to a String.' },
  { label: 'floor', kind: 'method', detail: '.floor() -> Number', documentation: 'Rounds down.' },
  { label: 'ceil', kind: 'method', detail: '.ceil() -> Number', documentation: 'Rounds up.' },
  { label: 'abs', kind: 'method', detail: '.abs() -> Number', documentation: 'Absolute value.' },
  { label: 'start', kind: 'method', detail: '.start() -> nil', documentation: 'Starts the Thread.' },
  { label: 'cancel', kind: 'method', detail: '.cancel() -> nil', documentation: 'Cancels the Thread.' },
  { label: 'status', kind: 'method', detail: '.status() -> String', documentation: '"ready" | "running" | "done" | "failed" | "cancelled".' },
  { label: 'error', kind: 'method', detail: '.error() -> Table | nil', documentation: 'Stored error table of a failed Thread, otherwise nil.' },
  { label: 'send', kind: 'method', detail: '.send(value) -> nil', documentation: 'Sends a value to a Channel.' },
  { label: 'recv', kind: 'method', detail: '.recv() -> Any', documentation: 'Waits for a value from a Channel.' },
  { label: 'tryRecv', kind: 'method', detail: '.tryRecv() -> Any', documentation: 'Returns a value if available, otherwise nil.' },
];

const ERROR_MEMBERS = [
  { label: 'kind', kind: 'property', detail: 'String error kind', documentation: 'For example: `String`, `TypeError`, `TempExpiredError`.' },
  { label: 'message', kind: 'property', detail: 'String error message', documentation: 'Error description.' },
  { label: 'line', kind: 'property', detail: 'Number source line', documentation: '1-based line where the error was raised.' },
  { label: 'file', kind: 'property', detail: 'String source file', documentation: 'Source file where the error was raised.' },
  { label: 'trace', kind: 'property', detail: 'String | nil stack trace', documentation: 'Multiline stack trace, innermost first: `at <name> (<file>:<line>)`.' },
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

/** Collects variable, function, parameter, loop, and catch names from the document. */
function scanClassNames(text) {
  const names = [];
  const add = (name) => {
    if (name && !names.includes(name)) names.push(name);
  };
  let m;
  const classRe = /\b(?:var|val)\s+([A-Za-z_]\w*)\s*=\s*class\b/g;
  while ((m = classRe.exec(text)) !== null) add(m[1]);
  const bareRe = /\bclass\s+([A-Za-z_]\w*)\b/g;
  while ((m = bareRe.exec(text)) !== null) add(m[1]);
  return names;
}

function scanSymbols(text) {
  const map = new Map();
  let m;

  // User-defined classes (`val Fighter = class { ... }`) are type names.
  const classRe = /\b(?:public|private|global|local)?\s*(?:var|val)\s+([A-Za-z_]\w*)\s*=\s*class\b/g;
  while ((m = classRe.exec(text)) !== null) {
    addSymbol(map, { label: m[1], kind: 'class', detail: `class ${m[1]}` });
  }

  const declRe = /\b(?:public|private|global|local)?\s*(var|val)\s+([A-Za-z_]\w*)/g;
  while ((m = declRe.exec(text)) !== null) {
    const after = text.slice(declRe.lastIndex, declRe.lastIndex + 32);
    if (/^\s*=\s*class\b/.test(after)) continue;
    addSymbol(map, { label: m[2], kind: 'variable', detail: `${m[1]} variable` });
  }

  const fnRe = /\bfunction\s+([A-Za-z_]\w*)\s*\(([^)\n]*)\)/g;
  while ((m = fnRe.exec(text)) !== null) {
    addSymbol(map, {
      label: m[1],
      kind: 'function',
      detail: `function ${m[1]}(${m[2].trim()})`,
      documentation: m[2].trim() ? `Parameters: ${m[2].trim()}` : 'Function with no parameters.',
    });
  }

  const paramsRe = /\bfunction(?:\s+[A-Za-z_]\w*)?\s*\(([^)\n]*)\)/g;
  while ((m = paramsRe.exec(text)) !== null) {
    for (const name of splitParams(m[1])) {
      addSymbol(map, { label: name, kind: 'variable', detail: 'parameter' });
    }
  }

  const forInRe = /\bfor\s+([A-Za-z_]\w*)(?:\s*,\s*([A-Za-z_]\w*))?\s+in\s+pairs\b/g;
  while ((m = forInRe.exec(text)) !== null) {
    addSymbol(map, { label: m[1], kind: 'variable', detail: 'for-in key' });
    if (m[2]) addSymbol(map, { label: m[2], kind: 'variable', detail: 'for-in value' });
  }

  const forCRe = /\bfor\s+([A-Za-z_]\w*)\s*=/g;
  while ((m = forCRe.exec(text)) !== null) {
    addSymbol(map, { label: m[1], kind: 'variable', detail: 'for loop variable' });
  }

  const catchRe = /\bcatch\s+([A-Za-z_]\w*)/g;
  while ((m = catchRe.exec(text)) !== null) {
    addSymbol(map, { label: m[1], kind: 'variable', detail: 'catch error variable' });
  }

  return Array.from(map.values());
}

/** Extracts the text of `class { ... }` bodies (excluding strings). */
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

/** Built-in type names plus class names declared in the document. */
function getTypeNames(documentText) {
  const names = TYPES.map((t) => t.label);
  for (const name of scanClassNames(documentText || '')) {
    if (!names.includes(name)) names.push(name);
  }
  return names;
}

/**
 * Parses `lull --check` error output of the form `Kind: message (line:col)`.
 * Returns `[{ kind, message, line, col }]` with 1-based positions.
 */
function parseCheckOutput(output) {
  const text = String(output || '');
  const out = [];
  const re = /^([A-Za-z]+Error): (.*?)(?: \((\d+):(\d+)\))?\s*$/;
  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line) continue;
    const m = re.exec(line);
    if (!m) continue;
    out.push({
      kind: m[1],
      message: m[2],
      line: m[3] ? Number(m[3]) : 1,
      col: m[4] ? Number(m[4]) : 1,
    });
  }
  return out;
}

/**
 * Builds lightweight quick fixes for a diagnostic on one line of text.
 * Returns `[{ title, startChar, endChar, newText }]`.
 */
function buildQuickFixes(lineText, message, typeNames) {
  const text = String(lineText || '');
  const msg = String(message || '');
  const fixes = [];

  if (/drop '==' after 'case'|case\s*==/.test(msg)) {
    const m = /\bcase\s*==\s*/.exec(text);
    if (m) {
      fixes.push({
        title: "Replace 'case ==' with 'case'",
        startChar: m.index,
        endChar: m.index + m[0].length,
        newText: 'case ',
      });
    }
  }

  const um = /unknown type\s*[:'"]?\s*([A-Za-z_]\w*)/i.exec(msg);
  if (um) {
    const name = um[1];
    const m = new RegExp(':\\s*' + name + '\\b').exec(text);
    if (m) {
      for (const type of typeNames || []) {
        if (type === name) continue;
        fixes.push({
          title: `Change type to ${type}`,
          startChar: m.index,
          endChar: m.index + m[0].length,
          newText: ': ' + type,
        });
      }
      fixes.push({
        title: `Remove type annotation '${name}'`,
        startChar: m.index,
        endChar: m.index + m[0].length,
        newText: '',
      });
    }
  }

  return fixes;
}

module.exports = {
  getCompletions,
  getHover,
  scanSymbols,
  getTypeNames,
  parseCheckOutput,
  buildQuickFixes,
  MEMBER_GROUPS,
  allNamedEntries,
};
