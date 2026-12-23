//! v0.5.0 tests: `math`/`random`, virtual `json`/`fs` modules, new String and
//! Table methods, `err.trace`, failed thread status + `.error()`, and
//! `break loop` / `break switch`.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use common::*;
use lull_core::error::ErrorKind;
use lull_core::{FsError, Host, LullError};

fn assert_kind(err: &LullError, kind: ErrorKind, src: &str) {
    assert_eq!(
        err.kind, kind,
        "expected {:?}, found: {} (source: {:?})",
        kind, err, src
    );
}

// ----------------------------------------------------------------------
// math
// ----------------------------------------------------------------------

#[test]
fn math_functions_and_constants() {
    let src = "\
var parts = [
    toString(math.abs(-3)),
    toString(math.floor(2.9)),
    toString(math.ceil(2.1)),
    toString(math.round(2.5)),
    toString(math.round(-2.5)),
    toString(math.trunc(-2.9)),
    toString(math.sqrt(9)),
    toString(math.pow(2, 10)),
    toString(math.sign(-7)),
    toString(math.sign(0)),
    toString(math.min(3, 1, 2)),
    toString(math.max(3, 1, 2)),
    toString(math.clamp(5, 0, 3)),
    toString(math.clamp(-2, 0, 3)),
    math.pi > 3.14 and math.pi < 3.15 ? \"pi\" : \"bad\",
    math.e > 2.71 and math.e < 2.72 ? \"e\" : \"bad\"
]
return parts.join(\",\")";
    assert_eq!(
        eval_str(src),
        "3,2,3,3,-3,-2,3,1024,-1,0,1,3,3,0,pi,e"
    );
}

#[test]
fn math_nan_sign_and_errors() {
    // sign(NaN) stays NaN.
    assert_eq!(eval_str("return typeof(math.sign(0 / 0))"), "Number");
    let nan_is_nan = eval_str("return math.sign(0 / 0) == 0 / 0");
    assert_eq!(nan_is_nan, "false");

    let src = "return math.clamp(5, 10, 0)";
    assert_kind(&run_err(src), ErrorKind::ValueError, src);
    for src in [
        "return math.abs()",
        "return math.abs(\"x\")",
        "return math.pow(2)",
        "return math.min(1)",
        "return math.max()",
        "return math.clamp(1, 2)",
    ] {
        let err = run_err(src);
        assert_kind(&err, ErrorKind::TypeError, src);
    }
}

// ----------------------------------------------------------------------
// random
// ----------------------------------------------------------------------

#[test]
fn random_seed_determinism_and_ranges() {
    let src = "\
random.seed(12345)
var a = [random.float(), random.float(), random.int(-5, 5), random.int(1000000, 1000000)]
random.seed(12345)
var b = [random.float(), random.float(), random.int(-5, 5), random.int(1000000, 1000000)]
var same = a.(0) == b.(0) and a.(1) == b.(1) and a.(2) == b.(2) and a.(3) == b.(3)
var inRange = true
for i = 0, i < 200, i++ {
    var f = random.float()
    if f < 0 or f >= 1 { inRange = false }
    var n = random.int(-3, 4)
    if n < -3 or n > 4 or n != math.floor(n) { inRange = false }
}
random.seed(7)
var f1 = random.next()
random.seed(7)
var f2 = random.float()
var zero = random.int(5, 5)
return toString(same) + \":\" + toString(inRange) + \":\" + (f1 == f2 ? \"Y\" : \"N\") + \":\" + toString(zero)";
    assert_eq!(eval_str(src), "true:true:Y:5");
}

#[test]
fn random_bool_pick_shuffle_and_shuffle_preserves_map() {
    let src = "\
random.seed(42)
var zeroTrue = random.bool(0)
var oneTrue = random.bool(1)
var pickEmpty = random.pick([])
var picked = random.pick([\"a\", \"b\", \"c\"])
var pickedOk = picked == \"a\" or picked == \"b\" or picked == \"c\"
var t = [1, 2, 3, 4, 5, name = \"kept\"]
random.seed(99)
var shuffled = random.shuffle(t)
var isSame = shuffled == t
var mapKept = t.name
var seen = [0, 0, 0, 0, 0]
for i = 0, i < 5, i++ {
    var v = t.(i)
    if v < 1 or v > 5 { seen.(0) = -1 }
    seen.(v - 1) = seen.(v - 1) + 1
}
var allOnce = true
for i = 0, i < 5, i++ { if seen.(i) != 1 { allOnce = false } }
random.seed(5)
var s1 = random.shuffle([1, 2, 3, 4, 5]).join(\",\")
random.seed(5)
var s2 = random.shuffle([1, 2, 3, 4, 5]).join(\",\")
return toString(pickEmpty) + \":\" + toString(zeroTrue) + \":\" + toString(oneTrue) + \":\" + toString(pickedOk) + \":\" + toString(isSame) + \":\" + mapKept + \":\" + toString(allOnce) + \":\" + (s1 == s2 ? \"same\" : \"diff\")";
    assert_eq!(
        eval_str(src),
        "nil:false:true:true:true:kept:true:same"
    );
}

#[test]
fn random_errors() {
    for (src, kind) in [
        ("return random.seed(0 / 0)", ErrorKind::ValueError),
        ("return random.seed(\"x\")", ErrorKind::TypeError),
        ("return random.float(1)", ErrorKind::TypeError),
        ("return random.int(5, 1)", ErrorKind::ValueError),
        ("return random.int(0.5, 2)", ErrorKind::ValueError),
        ("return random.int(0, 9007199254740992)", ErrorKind::ValueError),
        ("return random.int(\"a\", 2)", ErrorKind::TypeError),
        ("return random.bool(1.5)", ErrorKind::ValueError),
        ("return random.bool(-0.1)", ErrorKind::ValueError),
        ("return random.bool(true)", ErrorKind::TypeError),
        ("return random.pick(1)", ErrorKind::TypeError),
        ("return random.shuffle(\"abc\")", ErrorKind::TypeError),
    ] {
        let err = run_err(src);
        assert_kind(&err, kind, src);
    }
}

#[test]
fn random_each_thread_has_its_own_state() {
    // Two threads seeded with different values must not draw the same sequence.
    let src = "\
var ch1 = task.channel()
var ch2 = task.channel()
var t1 = task.thread(function(c) {
    random.seed(1)
    c.send(random.int(0, 1000000000))
    c.send(random.int(0, 1000000000))
}, ch1)
var t2 = task.thread(function(c) {
    random.seed(2)
    c.send(random.int(0, 1000000000))
    c.send(random.int(0, 1000000000))
}, ch2)
t1.start()
t2.start()
var a1 = ch1.recv()
var a2 = ch1.recv()
var b1 = ch2.recv()
var b2 = ch2.recv()
t1.join()
t2.join()
return toString(a1 != b1) + \":\" + toString(a2 != b2)";
    assert_eq!(eval_str(src), "true:true");
}

// ----------------------------------------------------------------------
// String methods
// ----------------------------------------------------------------------

#[test]
fn string_split_slice_replace_and_affixes() {
    let src = "\
var s = \"hello world\"
var parts = s.split(\" \")
var chars = \"abc\".split(\"\")
var empties = \"a,,b,\".split(\",\")
var joined = parts.join(\"|\") + \"/\" + chars.join(\"-\") + \"/\" + empties.join(\"_\")
var sl = \"abcdef\".slice(1, 4) + \":\" + \"abcdef\".slice(-2) + \":\" + \"abcdef\".slice(2) + \":\" + \"abcdef\".slice(4, 2) + \":\" + \"abcdef\".slice(-100, 100)
var rep = \"a-b-a\".replace(\"a\", \"X\")
var aff = toString(\"lull\".startsWith(\"lu\")) + \":\" + toString(\"lull\".startsWith(\"x\")) + \":\" + toString(\"lull\".endsWith(\"ll\")) + \":\" + toString(\"lull\".endsWith(\"x\"))
var uni = toString(\"héllo\".len()) + \":\" + \"héllo\".slice(1, 2)
return joined + \"/\" + sl + \"/\" + rep + \"/\" + aff + \"/\" + uni";
    assert_eq!(
        eval_str(src),
        "hello|world/a-b-c/a__b_/bcd:ef:cdef::abcdef/X-b-X/true:false:true:false/5:é"
    );
}

#[test]
fn string_method_errors() {
    for (src, kind) in [
        ("return \"x\".slice(0.5)", ErrorKind::ValueError),
        ("return \"x\".slice(0 / 0)", ErrorKind::ValueError),
        ("return \"x\".slice(1 / 0)", ErrorKind::ValueError),
        ("return \"x\".slice(\"a\")", ErrorKind::TypeError),
        ("return \"x\".split()", ErrorKind::TypeError),
        ("return \"x\".split(1)", ErrorKind::TypeError),
        ("return \"x\".replace(\"a\")", ErrorKind::TypeError),
        ("return \"x\".replace(1, \"b\")", ErrorKind::TypeError),
        ("return \"x\".startsWith(1)", ErrorKind::TypeError),
        ("return \"x\".endsWith(1)", ErrorKind::TypeError),
    ] {
        let err = run_err(src);
        assert_kind(&err, kind, src);
    }
}

// ----------------------------------------------------------------------
// Table methods
// ----------------------------------------------------------------------

#[test]
fn table_join_reverse_sort_copy() {
    let src = "\
var t = [1, 2, 3, label = \"hi\"]
var rev = t.reverse()
var revSame = rev == t
var revValues = rev.join(\",\")
var mapKept = t.label
var sorted = [3, 1, 2]
var sortedSame = sorted.sort() == sorted
var sortedNums = sorted.join(\",\")
var words = [\"b\", \"a\", \"c\"]
words.sort()
var sortedStrs = words.join(\",\")
var shallow = [1, 2]
var c = shallow.copy()
c.push(3)
c.(0) = 9
var sameVals = c.join(\",\") == \"9,2,3\" and shallow.join(\",\") == \"1,2\"
var copyOk = sameVals and not (c == shallow)
var empty = []
empty.sort()
empty.reverse()
var emptyOk = empty.join(\"-\") == \"\"
return toString(revSame) + \":\" + revValues + \":\" + mapKept + \":\" + toString(sortedSame) + \":\" + sortedNums + \":\" + sortedStrs + \":\" + toString(copyOk) + \":\" + toString(emptyOk)";
    assert_eq!(
        eval_str(src),
        "true:3,2,1:hi:true:1,2,3:a,b,c:true:true"
    );
}

#[test]
fn table_sort_errors_and_join_display() {
    let src = "return [1, \"two\", true].join(\"|\")";
    assert_eq!(eval_str(src), "1|two|true");

    for src in [
        "return [1, \"a\"].sort()",
        "return [1, true].sort()",
        "return [\"a\", 1].sort()",
        "return [1].join(1)",
        "return [1].join()",
    ] {
        let err = run_err(src);
        assert_kind(&err, ErrorKind::TypeError, src);
    }
}

// ----------------------------------------------------------------------
// JSON
// ----------------------------------------------------------------------

#[test]
fn json_parse_arrays_objects_escapes_unicode_and_roundtrip() {
    let src = r#"
var json = import("json")
var doc = json.parse(" \{\"arr\":[1,2.5,-3,true,false,null],\"s\":\"line\\nquote\\\"tab\\t\\/\",\"u\":\"\\u0041\\u263A\",\"pair\":\"\\uD83D\\uDE00\",\"nested\":\{\"x\":1\}\} ")
var arr = doc.arr
var checks = [
    typeof(arr) == "Table",
    arr.len() == 6,
    arr.(0) == 1,
    arr.(1) == 2.5,
    arr.(2) == -3,
    arr.(3) == true,
    arr.(4) == false,
    typeof(arr.(5)) == "nil",
    doc.s == "line\nquote\"tab\t/",
    doc.u == "A☺",
    doc.pair == "😀",
    doc.nested.x == 1
]
var ok = true
for i = 0, i < checks.len(), i++ { if not checks.(i) { ok = false } }
var out = json.stringify(doc)
var round = json.stringify(json.parse(out))
var starts = out.startsWith("\{\"arr\":[1,2.5,-3,true,false,null]")
return toString(ok) + ":" + (round == out ? "round" : "bad") + ":" + toString(starts)
"#;
    assert_eq!(eval_str(src), "true:round:true");
}

#[test]
fn json_null_object_value_is_preserved() {
    let src = r#"
var json = import("json")
var a = json.parse("\{\"x\":null\}")
var hasX = a.hasKey("x")
var xNil = typeof(a.x) == "nil"
var outA = json.stringify(a)
var outB = json.stringify(json.parse(outA))
return toString(hasX) + ":" + toString(xNil) + ":" + outA + ":" + toString(outA == outB)
"#;
    assert_eq!(eval_str(src), r#"true:true:{"x":null}:true"#);
}

#[test]
fn json_parse_rejects_invalid_documents() {
    let bad = [
        "",
        "   ",
        "01",
        "-01",
        "1.",
        ".5",
        "1e",
        "1e999",
        "\"unterminated",
        "\"\\x\"",
        "\"\\uD800\"",
        "\"\\uDC00\"",
        "\"\\uD800\\u0041\"",
        "\"a\nb\"",
        "[1,]",
        "{\"a\":1,}",
        "{a:1}",
        "[1 2]",
        "true false",
        "nul",
        "1 2",
    ];
    for src in bad {
        match lull_core::json::parse_json(src) {
            Ok(v) => panic!("expected JSON parse error for {:?}, got {:?}", src, v),
            Err(e) => assert_eq!(e.kind, ErrorKind::ValueError, "source {:?}: {}", src, e),
        }
    }
    let deep_arr = format!("{}1{}", "[".repeat(300), "]".repeat(300));
    let err = lull_core::json::parse_json(&deep_arr).expect_err("deep array must fail");
    assert_eq!(err.kind, ErrorKind::ValueError);
    let deep_obj = format!("{}1{}", "{\"a\":".repeat(300), "}".repeat(300));
    let err = lull_core::json::parse_json(&deep_obj).expect_err("deep object must fail");
    assert_eq!(err.kind, ErrorKind::ValueError);
}

#[test]
fn json_stringify_shape_rules() {
    let src = r#"
var json = import("json")
return json.stringify([1, "a", true]) + "|" + json.stringify([]) + "|" + json.stringify([a = 1, b = "x"])
"#;
    assert_eq!(eval_str(src), r#"[1,"a",true]|[]|{"a":1,"b":"x"}"#);

    // NaN / Infinity serialize as null.
    let src = "var json = import(\"json\")\nreturn json.stringify([1 / 0, -1 / 0, 0 / 0])";
    assert_eq!(eval_str(src), "[null,null,null]");

    // Non-contiguous positional keys, mixed map+positional, and non-string keys.
    for (src, kind) in [
        (
            "var json = import(\"json\")\nvar t = [10]\nt.(5) = 20\nreturn json.stringify(t)",
            ErrorKind::ValueError,
        ),
        (
            "var json = import(\"json\")\nreturn json.stringify([1, a = 2])",
            ErrorKind::ValueError,
        ),
        (
            "var json = import(\"json\")\nreturn json.stringify([(-1) = \"neg\"])",
            ErrorKind::ValueError,
        ),
        (
            "var json = import(\"json\")\nreturn json.stringify(function() {})",
            ErrorKind::ValueError,
        ),
        (
            "var json = import(\"json\")\nvar a = []\na.push(a)\nreturn json.stringify(a)",
            ErrorKind::ValueError,
        ),
    ] {
        let err = run_err(src);
        assert_kind(&err, kind, src);
    }
}

#[test]
fn json_stringify_pretty_indent() {
    let compact = "var json = import(\"json\")\nvar t = [a = [1, true], b = []]\nreturn json.stringify(t)";
    assert_eq!(eval_str(compact), r#"{"a":[1,true],"b":[]}"#);

    let p0 = "var json = import(\"json\")\nvar t = [a = [1, true], b = []]\nreturn json.stringify(t, 0)";
    assert_eq!(
        eval_str(p0),
        "{\n\"a\": [\n1,\ntrue\n],\n\"b\": []\n}"
    );

    let pretty = "var json = import(\"json\")\nvar t = [a = [1, true], b = []]\nreturn json.stringify(t, true)";
    assert_eq!(
        eval_str(pretty),
        "{\n  \"a\": [\n    1,\n    true\n  ],\n  \"b\": []\n}"
    );

    let p4 = "var json = import(\"json\")\nvar t = [a = [1]]\nreturn json.stringify(t, 4)";
    assert_eq!(eval_str(p4), "{\n    \"a\": [\n        1\n    ]\n}");

    for opt in ["false", "nil"] {
        let src = format!(
            "var json = import(\"json\")\nvar t = [a = [1, true]]\nreturn json.stringify(t, {})",
            opt
        );
        assert_eq!(eval_str(&src), r#"{"a":[1,true]}"#);
    }

    for (opt, kind) in [
        ("9", ErrorKind::ValueError),
        ("1.5", ErrorKind::ValueError),
        ("-1", ErrorKind::ValueError),
        ("\"x\"", ErrorKind::TypeError),
    ] {
        let src = format!(
            "var json = import(\"json\")\nreturn json.stringify([1], {})",
            opt
        );
        let err = run_err(&src);
        assert_kind(&err, kind, &src);
    }
}

#[test]
fn json_virtual_module_is_cached_like_a_normal_import() {
    let src = "\
var j1 = import(\"json\")
var j2 = import(\"json\")
return toString(j1 == j2)";
    assert_eq!(eval_str(src), "true");
}

// ----------------------------------------------------------------------
// fs (Host-gated)
// ----------------------------------------------------------------------

#[test]
fn fs_default_host_denies_every_operation() {
    for src in [
        "return import(\"fs\").read(\"x\")",
        "return import(\"fs\").write(\"x\", \"y\")",
        "return import(\"fs\").append(\"x\", \"y\")",
        "return import(\"fs\").exists(\"x\")",
        "return import(\"fs\").remove(\"x\")",
        "return import(\"fs\").listDir(\"x\")",
        "return import(\"fs\").mkdir(\"x\")",
    ] {
        let err = run_err(src);
        assert_kind(&err, ErrorKind::AccessError, src);
    }
}

/// In-memory host that opts in to `fs` methods (never touches real files).
#[derive(Default)]
struct MemFsHost {
    prints: Mutex<Vec<String>>,
    files: Mutex<HashMap<String, String>>,
    dirs: Mutex<Vec<String>>,
    fail_on: Mutex<Option<String>>,
}

impl MemFsHost {
    fn check(&self, op: &str) -> Result<(), FsError> {
        if self.fail_on.lock().unwrap().as_deref() == Some(op) {
            Err(FsError::Io(format!("synthetic {} failure", op)))
        } else {
            Ok(())
        }
    }
}

impl Host for MemFsHost {
    fn print(&self, text: &str) {
        self.prints.lock().unwrap().push(text.to_string());
    }
    fn input(&self, _prompt: &str) -> Result<String, String> {
        Err("no input".to_string())
    }
    fn resolve_module(&self, _from: Option<&str>, target: &str) -> Result<String, String> {
        Ok(target.to_string())
    }
    fn load_module(&self, resolved: &str) -> Result<String, String> {
        Err(format!("module not found: {}", resolved))
    }
    fn clock_secs(&self) -> f64 {
        0.0
    }
    fn unix_secs(&self) -> f64 {
        0.0
    }
    fn format_date(&self, _fmt: Option<&str>) -> String {
        "1970-01-01 00:00:00".to_string()
    }
    fn sleep_secs(&self, _secs: f64) {}
    fn sleep_micros(&self, _micros: u64) {}

    fn fs_read(&self, path: &str) -> Result<String, FsError> {
        self.check("read")?;
        self.files
            .lock()
            .unwrap()
            .get(path)
            .cloned()
            .ok_or_else(|| FsError::Io(format!("missing file: {}", path)))
    }
    fn fs_write(&self, path: &str, text: &str) -> Result<(), FsError> {
        self.check("write")?;
        self.files
            .lock()
            .unwrap()
            .insert(path.to_string(), text.to_string());
        Ok(())
    }
    fn fs_append(&self, path: &str, text: &str) -> Result<(), FsError> {
        self.check("append")?;
        let mut files = self.files.lock().unwrap();
        let entry = files.entry(path.to_string()).or_default();
        entry.push_str(text);
        Ok(())
    }
    fn fs_exists(&self, path: &str) -> Result<bool, FsError> {
        self.check("exists")?;
        Ok(self.files.lock().unwrap().contains_key(path))
    }
    fn fs_remove(&self, path: &str) -> Result<(), FsError> {
        self.check("remove")?;
        if self.files.lock().unwrap().remove(path).is_some() {
            return Ok(());
        }
        let mut dirs = self.dirs.lock().unwrap();
        if let Some(pos) = dirs.iter().position(|d| d == path) {
            dirs.remove(pos);
            return Ok(());
        }
        Err(FsError::Io(format!("missing path: {}", path)))
    }
    fn fs_list_dir(&self, _path: &str) -> Result<Vec<String>, FsError> {
        self.check("listDir")?;
        // Sorted order, matching the `StdHost` contract.
        Ok(vec!["a.txt".to_string(), "b.txt".to_string()])
    }
    fn fs_mkdir(&self, path: &str) -> Result<(), FsError> {
        self.check("mkdir")?;
        self.dirs.lock().unwrap().push(path.to_string());
        Ok(())
    }
}

fn run_on_host(host: Arc<MemFsHost>, src: &str) -> Result<String, LullError> {
    let proto = lull_core::compile(src, "test.lull")?;
    let mut vm = lull_core::Vm::new(host, None);
    let res = vm.run_proto(proto);
    assert_eq!(vm.stack_len(), 0, "stack must be empty after run");
    res.map(|v| v.to_display_string())
}

#[test]
fn fs_opted_in_host_roundtrip_and_errors() {
    let host = Arc::new(MemFsHost::default());
    let src = "\
var fs = import(\"fs\")
var before = fs.exists(\"notes.txt\")
fs.write(\"notes.txt\", \"hello\")
fs.append(\"notes.txt\", \" world\")
var after = fs.exists(\"notes.txt\")
var text = fs.read(\"notes.txt\")
fs.mkdir(\"sub\")
var listed = fs.listDir(\"anything\").join(\",\")
fs.remove(\"notes.txt\")
var gone = fs.exists(\"notes.txt\")
return toString(before) + \":\" + toString(after) + \":\" + text + \":\" + listed + \":\" + toString(gone)";
    let out = run_on_host(host.clone(), src).expect("fs host script should succeed");
    assert_eq!(out, "false:true:hello world:a.txt,b.txt:false");
    assert!(host.files.lock().unwrap().is_empty());
    assert_eq!(host.dirs.lock().unwrap().as_slice(), ["sub"]);

    // IO errors map to RuntimeError.
    *host.fail_on.lock().unwrap() = Some("read".to_string());
    let err = run_on_host(host.clone(), "return import(\"fs\").read(\"missing\")")
        .expect_err("denied read should fail");
    assert_eq!(err.kind, ErrorKind::RuntimeError);
    assert!(err.message.contains("fs error:"), "message: {}", err.message);

    // Missing file without a synthetic failure also maps to RuntimeError.
    *host.fail_on.lock().unwrap() = None;
    let err = run_on_host(host, "return import(\"fs\").read(\"nope\")")
        .expect_err("missing file should fail");
    assert_eq!(err.kind, ErrorKind::RuntimeError);
}

// ----------------------------------------------------------------------
// err.trace
// ----------------------------------------------------------------------

#[test]
fn err_trace_is_innermost_first_multiline_string() {
    let src = "\
function leaf() {
    error(\"boom\")
}
function middle() {
    leaf()
}
function top() {
    middle()
}
try {
    top()
} catch e {
    return e.kind + \"|\" + e.trace
}
return \"missing\"";
    let trace = eval_str(src);
    let lines: Vec<&str> = trace.split('|').collect();
    assert_eq!(lines.len(), 2, "trace: {}", trace);
    assert_eq!(lines[0], "RuntimeError");
    let stack: Vec<&str> = lines[1].split('\n').collect();
    assert_eq!(stack.len(), 4, "trace lines: {:?}", stack);
    assert!(stack[0].starts_with("at leaf ("), "line 0: {}", stack[0]);
    assert!(stack[1].starts_with("at middle ("), "line 1: {}", stack[1]);
    assert!(stack[2].starts_with("at top ("), "line 2: {}", stack[2]);
    assert!(stack[3].starts_with("at <main> ("), "line 3: {}", stack[3]);
    for line in &stack {
        assert!(line.contains("test.lull:"), "line should contain file: {}", line);
    }
}

#[test]
fn err_trace_present_for_caught_runtime_errors_and_metadata_keys() {
    // Every error table has kind/message/line/file/trace keys.
    let src = "\
try {
    var x = \"a\" + 1
} catch e {
    var keys = [\"kind\", \"message\", \"line\", \"file\", \"trace\"]
    var all = true
    for i = 0, i < keys.len(), i++ {
        if not e.hasKey(keys.(i)) { all = false }
    }
    return toString(all) + \":\" + e.kind + \":\" + typeof(e.trace) + \":\" + toString(e.trace.contains(\"at <main>\"))
}
return \"missing\"";
    assert_eq!(eval_str(src), "true:TypeError:String:true");
}

#[test]
fn err_trace_survives_typed_catch_rethrow() {
    // A typed catch whose kind does not match rethrows the original error; its
    // original trace must be preserved for the outer handler.
    let src = "\
function inner() {
    error(\"original\")
}
var caught = \"\"
try {
    try {
        inner()
    } catch e: TypeError {
        caught = \"wrong\"
    }
} catch e2 {
    caught = e2.trace
}
return toString(caught.contains(\"at inner\")) + \":\" + toString(caught.contains(\"at <main>\"))";
    assert_eq!(eval_str(src), "true:true");
}

// ----------------------------------------------------------------------
// thread failed status + t.error()
// ----------------------------------------------------------------------

#[test]
fn thread_failed_exposes_status_and_error_table() {
    let src = "\
var ok = task.spawn(function() { return 1 })
ok.join()
var okErr = ok.error()
var t = task.spawn(function() {
    error(\"thread boom\")
})
try { t.join() } catch e { }
var st = t.status()
var err = t.error()
var again = t.error()
return typeof(okErr) + \":\" + st + \":\" + err.kind + \":\" + err.message + \":\" + typeof(err.trace) + \":\" + toString(again.message == \"thread boom\") + \":\" + toString(err == again)";
    // `t.error()` builds a fresh table each call, so identity is false.
    assert_eq!(
        eval_str(src),
        "nil:failed:RuntimeError:thread boom:String:true:false"
    );
}

#[test]
fn thread_error_is_nil_while_running_and_before_failure() {
    let src = "\
var ch = task.channel()
var t = task.thread(function(c) {
    c.recv()
}, ch)
t.start()
var before = t.error()
ch.send(1)
t.join()
var after = t.error()
return typeof(before) + \":\" + typeof(after) + \":\" + t.status()";
    assert_eq!(eval_str(src), "nil:nil:done");
}

// ----------------------------------------------------------------------
// break loop / break switch
// ----------------------------------------------------------------------

#[test]
fn break_switch_leaves_only_the_switch() {
    let src = "\
var out = \"\"
for i = 0, i < 3, i++ {
    out = out + toString(i)
    switch i {
        case 1 {
            out = out + \"s\"
            break switch
            out = out + \"never\"
        }
    }
    out = out + \"|\"
}
return out";
    assert_eq!(eval_str(src), "0|1s|2|");
}

#[test]
fn break_loop_leaves_the_loop_from_inside_switch() {
    let src = "\
var out = \"\"
for i = 0, i < 5, i++ {
    switch i {
        case 2 {
            break loop
        }
    }
    out = out + toString(i)
}
return out";
    assert_eq!(eval_str(src), "01");
}

#[test]
fn break_loop_targets_nearest_loop_across_switch() {
    let src = "\
var out = \"\"
for i = 0, i < 3, i++ {
    for j = 0, j < 3, j++ {
        switch j {
            case 1 { break loop }
        }
        out = out + toString(i) + toString(j) + \",\"
    }
    out = out + \"|\"
}
return out";
    assert_eq!(eval_str(src), "00,|10,|20,|");
}

#[test]
fn plain_break_still_targets_nearest_switch() {
    let src = "\
var rounds = 0
for i = 0, i < 3, i++ {
    switch i {
        case 1 { break }
    }
    rounds++
}
return rounds";
    assert_eq!(eval_str(src), "3");
}

#[test]
fn break_target_validation_errors() {
    for src in [
        "while true { break switch }",
        "for i = 0, i < 2, i++ { break switch }",
        "switch 1 { case 1 { break loop } }",
        "break loop",
        "break switch",
        "loop { break loop loop }",
    ] {
        let err = run_err(src);
        assert_kind(&err, ErrorKind::SyntaxError, src);
    }

    // A newline after `break` ends the statement (`loop` starts a new loop).
    let src = "\
var n = 0
loop {
    n++
    break
    loop { n = n + 100 }
}
return n";
    assert_eq!(eval_str(src), "1");
}
