//! Tests for the wasm playground bridge: envelope shape, sandbox policy, and
//! the raw C ABI used by JavaScript.

use lull_core::json::parse_json;
use lull_core::Value;
use lull_wasm::{
    lull_free_result, lull_input_capacity, lull_input_ptr, lull_result_len, lull_run, run_source,
    INPUT_CAPACITY, MAX_OUTPUT_LINES,
};
use std::sync::Mutex;

/// The input buffer is a process-wide static; keep raw-ABI tests serialized.
static ABI_LOCK: Mutex<()> = Mutex::new(());

fn parse_envelope(source: &str) -> Value {
    let json = run_source(source);
    parse_json(&json).unwrap_or_else(|e| panic!("invalid envelope JSON {:?}: {}", json, e))
}

fn field(doc: &Value, name: &str) -> Value {
    match doc.view() {
        lull_core::View::Table(table) => table.borrow().get_str(name),
        _ => panic!("envelope is not an object"),
    }
}

fn string_field(doc: &Value, name: &str) -> String {
    match field(doc, name).view() {
        lull_core::View::String(s) => s.as_str().to_string(),
        _ => panic!("field {:?} is not a string", name),
    }
}

fn bool_field(doc: &Value, name: &str) -> bool {
    match field(doc, name).view() {
        lull_core::View::Bool(b) => b,
        _ => panic!("field {:?} is not a bool", name),
    }
}

fn number_field(doc: &Value, name: &str) -> Option<f64> {
    field(doc, name).as_number()
}

#[test]
fn runs_program_and_reports_output_and_result() {
    let doc = parse_envelope(
        "var sum = 0\nfor i = 1, i <= 4, i++ { sum = sum + i }\nprint(\"sum=\" + toString(sum))\nreturn sum * 2",
    );
    assert!(bool_field(&doc, "ok"));
    assert_eq!(string_field(&doc, "stdout"), "sum=10");
    assert_eq!(string_field(&doc, "result"), "20");
    assert!(!bool_field(&doc, "truncated"));
}

#[test]
fn reports_errors_with_line_trace_and_partial_output() {
    let doc = parse_envelope(
        "function inner() {\n    error(\"boom\")\n}\nfunction outer() {\n    print(\"before\")\n    inner()\n}\nouter()",
    );
    assert!(!bool_field(&doc, "ok"));
    assert_eq!(string_field(&doc, "stdout"), "before");
    assert_eq!(string_field(&doc, "kind"), "RuntimeError");
    assert_eq!(string_field(&doc, "message"), "boom");
    assert_eq!(number_field(&doc, "line"), Some(2.0));
    let trace = string_field(&doc, "trace");
    assert!(trace.contains("at inner (playground.lull:2)"), "trace: {}", trace);
    assert!(trace.contains("at outer (playground.lull:6)"), "trace: {}", trace);
    assert!(trace.contains("at <main> (playground.lull:8)"), "trace: {}", trace);
}

#[test]
fn reports_syntax_errors_without_trace() {
    let doc = parse_envelope("var x =");
    assert!(!bool_field(&doc, "ok"));
    assert_eq!(string_field(&doc, "kind"), "SyntaxError");
    assert_eq!(number_field(&doc, "line"), Some(1.0));
    assert!(matches!(field(&doc, "trace").view(), lull_core::View::Nil));
}

#[test]
fn step_limit_stops_infinite_loops() {
    let doc = parse_envelope("while true { }");
    assert!(!bool_field(&doc, "ok"));
    assert_eq!(string_field(&doc, "kind"), "RuntimeError");
    assert!(
        string_field(&doc, "message").contains("step limit"),
        "unexpected message: {}",
        string_field(&doc, "message")
    );
}

#[test]
fn truncates_long_output() {
    let doc = parse_envelope("for i = 0, i < 600, i++ { print(i) }");
    assert!(bool_field(&doc, "ok"));
    assert!(bool_field(&doc, "truncated"));
    let stdout = string_field(&doc, "stdout");
    assert_eq!(stdout.lines().count(), MAX_OUTPUT_LINES);
}

#[test]
fn sandbox_blocks_input_fs_and_user_modules() {
    let input = parse_envelope("input()");
    assert!(!bool_field(&input, "ok"));
    assert!(string_field(&input, "message").contains("input is not available"));

    let fs = parse_envelope("var fs = import(\"fs\")\nfs.read(\"x\")");
    assert!(!bool_field(&fs, "ok"));
    assert_eq!(string_field(&fs, "kind"), "AccessError");

    let module = parse_envelope("import(\"nope\")");
    assert!(!bool_field(&module, "ok"));
    assert_eq!(string_field(&module, "kind"), "ImportError");
    assert!(string_field(&module, "message").contains("not available in the playground"));
}

#[test]
fn virtual_modules_and_stdlib_work_in_sandbox() {
    let doc = parse_envelope(
        "var json = import(\"json\")\nrandom.seed(42)\nprint(math.round(math.sqrt(16)))\nprint(json.stringify([x = 1, y = [2, 3]]))\nreturn random.int(1, 6)",
    );
    assert!(bool_field(&doc, "ok"));
    assert_eq!(string_field(&doc, "stdout"), "4\n{\"x\":1,\"y\":[2,3]}");
    let result: f64 = string_field(&doc, "result")
        .parse()
        .expect("numeric result string");
    assert!((1.0..=6.0).contains(&result));
}

#[test]
fn raw_abi_roundtrip_matches_run_source() {
    let _guard = ABI_LOCK.lock().unwrap();
    let source = "print(\"abi\")\nreturn 7";
    let bytes = source.as_bytes();
    assert!(bytes.len() <= lull_input_capacity());
    assert_eq!(lull_input_capacity(), INPUT_CAPACITY);

    unsafe {
        let ptr = lull_input_ptr();
        assert!(!ptr.is_null());
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());

        let out_ptr = lull_run(bytes.len());
        assert!(!out_ptr.is_null());
        let payload_len = lull_result_len(out_ptr);
        let payload = std::slice::from_raw_parts(out_ptr.add(4), payload_len);
        let json = std::str::from_utf8(payload).expect("UTF-8 envelope").to_string();
        lull_free_result(out_ptr);

        let doc = parse_json(&json).expect("valid envelope JSON");
        assert!(bool_field(&doc, "ok"));
        assert_eq!(string_field(&doc, "stdout"), "abi");
        assert_eq!(field(&doc, "result").to_display_string(), "7");
    }
}
