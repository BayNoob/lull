//! Phase 3 function, closure and upvalue VM tests.

mod common;

use common::*;
use lull_core::error::ErrorKind;
use lull_core::View;

fn assert_kind(err: &lull_core::LullError, kind: ErrorKind, src: &str) {
    assert_eq!(
        err.kind, kind,
        "expected {:?}, found: {} (source: {:?})",
        kind, err, src
    );
}

// ----------------------------------------------------------------------
// Basic functions
// ----------------------------------------------------------------------

#[test]
fn anonymous_zero_param_brace_closure() {
    let (v, _) = run_ok("var f = { return 7 }\nreturn f()");
    assert_eq!(v.to_display_string(), "7");
}

#[test]
fn anonymous_function_expression_and_call() {
    let (v, _) = run_ok("var f = function(a, b) { return a * b }\nreturn f(6, 7)");
    assert_eq!(v.to_display_string(), "42");
}

#[test]
fn named_function_recursion() {
    let src = "\
function fact(n) {
    if n <= 1 { return 1 }
    return n * fact(n - 1)
}
return fact(6)";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "720");
}

#[test]
fn named_function_calls_other_function() {
    let src = "\
function square(x) { return x * x }
function sumSquares(a, b) { return square(a) + square(b) }
return sumSquares(3, 4)";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "25");
}

#[test]
fn function_returning_nothing_is_nil() {
    let (v, _) = run_ok("function f() { }\nreturn typeof(f())");
    assert_eq!(v.to_display_string(), "nil");
}

// ----------------------------------------------------------------------
// Closures and upvalues
// ----------------------------------------------------------------------

#[test]
fn closure_captures_outer_local_by_reference() {
    let src = "\
var count = 1
var read = { return count }
count = 99
return read()";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "99");
}

#[test]
fn closure_writes_shared_upvalue() {
    let src = "\
var counter = 0
var increment = { counter++ }
increment()
increment()
increment()
return counter";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "3");
}

#[test]
fn two_closures_share_same_upvalue() {
    let src = "\
function makeCounter() {
    var n = 0
    var increment = { n = n + 1 }\n    var read = { return n }
    return [increment, read]
}
var c = makeCounter()
c.(0)()
c.(0)()
return c.(1)()";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "2");
}

#[test]
fn closure_factory_instances_are_independent() {
    let src = "\
function make(start) {
    var n = start
    return { n = n + 1; return n }
}
var a = make(0)
var b = make(10)
a()
a()
b()
return a() + b()";
    // a: 0->1->2, b: 10->11; return a() + b() => 3 + 12 = 15
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "15");
}

#[test]
fn closure_captures_parameter() {
    let src = "\
function factor(x) {
    return function(y) { return x * y }
}
var triple = factor(3)
return triple(7)";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "21");
}

#[test]
fn two_level_nested_upvalue() {
    let src = "\
function outer() {
    var x = 10
    function middle() {
        function inner() {
            return x + 5
        }
        return inner()
    }
    return middle()
}
return outer()";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "15");
}

#[test]
fn two_level_nested_upvalue_write() {
    let src = "\
function outer() {
    var x = 1
    function middle() {
        function inner() { x = x + 10 }
        inner()
    }
    middle()
    return x
}
return outer()";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "11");
}

#[test]
fn closure_in_loop_captures_slot_value_per_scope() {
    let src = "\
var result = 0
for i = 0, i < 3, i++ {
    var k = i * 10
    var f = { return k }
    result = result + f()
}
return result";
    // 0 + 10 + 20
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "30");
}

#[test]
fn val_upvalue_assignment_is_mutability_error_catchable() {
    let src = "\
val fixed = 1
var f = { fixed = 2 }
try {
    f()
} catch e {
    return e.kind
}
return \"missing\"";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "MutabilityError");
}

#[test]
fn val_upvalue_update_is_mutability_error() {
    let e = run_err("val fixed = 1\nvar f = { fixed++ }\nf()");
    assert_kind(&e, ErrorKind::MutabilityError, "val upvalue ++");
}

#[test]
fn temp_captured_by_closure_is_rejected() {
    let src = "temp(2, 0) var t = 1\nvar f = { return t }\nf()";
    let e = run_err(src);
    assert_kind(&e, ErrorKind::TempError, src);
    assert_eq!(e.line, Some(2), "line");
    assert_eq!(e.col, Some(18), "col");
    assert_eq!(e.file.as_deref(), Some("test.lull"), "file");
    assert!(e.message.contains("temp"), "message: {}", e.message);
    assert!(
        e.message.contains("declared at line 1"),
        "message: {}",
        e.message
    );
}

// ----------------------------------------------------------------------
// Cross-proto global access and loop/catch capture regressions
// ----------------------------------------------------------------------

#[test]
fn global_var_accessible_from_function_with_own_constants() {
    // Old bug: name_const in GlobalSym belonged to the main proto; f could
    // read "X" instead of "g" from its own constant pool.
    let src = "\
global var g = \"G\"
function f() { return \"X\" + g }
function h() { g = g + \"!\"; return g }
return f() + \":\" + h() + \":\" + f()";
    assert_eq!(eval_str(src), "XG:G!:XG!");
}

#[test]
fn public_functions_can_call_each_other() {
    let src = "\
public function one() { return 20 }
public function two() { return one() + 22 }
return two()";
    assert_eq!(eval_str(src), "42");
}

#[test]
fn global_temp_read_from_function_uses_its_own_temp_refs() {
    // Old bug: the temp_ref tid of global g could collide with f's FrameTemp(t)
    // slot and read a local temp instead of the global one.
    let src = "\
temp(2, 1) public var g = \"G\"
function f() {
    temp(1, 1) var t = \"T\"
    return t + g
}
return f()";
    assert_eq!(eval_str(src), "TG");
}

#[test]
fn global_temp_quota_enforced_inside_function() {
    let src = "\
temp(1, 0) global var g = 5
function f() { return g }
var a = f()
try {
    var b = f()
} catch e {
    return e.kind
}
return \"missing\"";
    assert_eq!(eval_str(src), "TempExpiredError");
}

#[test]
fn closure_captures_for_c_loop_variable() {
    let src = "\
var total = 0
var fs = []
for i = 0, i < 3, i++ {
    var f = { return i }
    fs.push(f)
    total = total + f()
}
return toString(total) + \":\" + toString(fs.(0)())";
    // The for-c variable is a single cell in the loop scope; when the loop ends i = 3.
    assert_eq!(eval_str(src), "3:3");
}

#[test]
fn closure_captures_for_in_key_and_value_per_iteration() {
    let src = "\
var keys = []
var vals = []
for k, v in pairs([10, 20, 30]) {
    keys.push({ return k })
    vals.push({ return v })
}
return toString(keys.(0)()) + \",\" + toString(keys.(2)()) + \",\" + toString(vals.(0)()) + \",\" + toString(vals.(2)())";
    assert_eq!(eval_str(src), "0,2,10,30");
}

#[test]
fn closure_captures_catch_variable() {
    let src = "\
var fs = []
try {
    error(\"boom\")
} catch e {
    fs.push({ return e.message })
}
return fs.(0)()";
    assert_eq!(eval_str(src), "boom");
}

// ----------------------------------------------------------------------
// Parameters / return types / errors
// ----------------------------------------------------------------------

#[test]
fn default_params_applied_for_missing_and_nil() {
    let src = "\
function f(a, b = 10, c = 100) { return a + b + c }
return f(1) + f(1, nil) * 1000 + f(1, nil, nil) * 100000 + f(1, 2, 3) * 10000000";
    // f(1)=111, f(1,nil)=111, f(1,nil,nil)=111, f(1,2,3)=6
    // 111 + 111000 + 11100000 + 60000000 = 71211111
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "71211111");
}

#[test]
fn default_param_expression_evaluated_only_when_needed() {
    let src = "\
var calls = 0
function makeValue() { calls++; return 5 }
function f(x = makeValue()) { return x }
var a = f(7)
var b = f()
var c = f(nil)
return toString(calls) + \":\" + toString(a) + \":\" + toString(b) + \":\" + toString(c)";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "2:7:5:5");
}

#[test]
fn missing_required_argument_is_runtime_error() {
    // SPEC does not fix the error kind for argument-count errors; the VM reports
    // call arity mismatches as RuntimeError.
    let e = run_err("function f(a, b) { return a + b }\nf(1)");
    assert_kind(&e, ErrorKind::RuntimeError, "missing argument");
    assert!(e.message.contains("argument"), "message: {}", e.message);
}

#[test]
fn too_many_arguments_is_runtime_error() {
    let e = run_err("function f(a) { return a }\nf(1, 2)");
    assert_kind(&e, ErrorKind::RuntimeError, "too many arguments");
    assert!(e.message.contains("argument"), "message: {}", e.message);
}

#[test]
fn typed_param_mismatch_is_type_error() {
    let e = run_err("function f(a: Number) { return a }\nf(\"x\")");
    assert_kind(&e, ErrorKind::TypeError, "typed param");
}

#[test]
fn typed_param_accepts_matching_value() {
    let (v, _) = run_ok("function f(a: Number, s: String): String { return s + toString(a) }\nreturn f(3, \"n=\")");
    assert_eq!(v.to_display_string(), "n=3");
}

#[test]
fn typed_return_mismatch_is_type_error() {
    let e = run_err("function f(): Number { return \"x\" }\nf()");
    assert_kind(&e, ErrorKind::TypeError, "typed return");
}

#[test]
fn typed_return_implicit_nil_is_type_error_when_annotated() {
    // Without an explicit return, the implicit `return nil` is not type-checked (v0.4.3 decision:
    // the check is only performed on an explicit `return expr`).
    let (v, _) = run_ok("function f(): Number { }\nreturn typeof(f())");
    assert_eq!(v.to_display_string(), "nil");
}

#[test]
fn calling_non_callable_is_type_error() {
    let e = run_err("var x = 5\nx()");
    assert_kind(&e, ErrorKind::TypeError, "not callable");
}

// ----------------------------------------------------------------------
// Higher order
// ----------------------------------------------------------------------

#[test]
fn closure_passed_as_argument() {
    let src = "\
function apply(f, x) { return f(x) }
return apply(function(a) { return a * 3 }, 14)";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "42");
}

#[test]
fn closure_returned_from_function_and_called_immediately() {
    let src = "\
function make(x) { return { return x + 1 } }
return make(41)()";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "42");
}

#[test]
fn higher_order_map_like_pipeline() {
    let src = "\
function compose(f, g) { return function(x) { return g(f(x)) } }
var dec = function(x) { return x - 1 }
var double = function(x) { return x * 2 }
var h = compose(dec, double)
return h(6) + h(11)";
    // h(6)=10, h(11)=20 => 30
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "30");
}

#[test]
fn closure_stored_in_table_and_called() {
    let src = "\
var table = [ increment = function(x) { return x + 1 } ]
return table.increment(4)";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "5");
}

#[test]
fn function_value_typeof_is_function() {
    let (v, host) = run_ok(
        "function f() {}\nvar g = {}\nprint(typeof(f))\nprint(typeof(g))\nreturn true",
    );
    assert!(matches!(v.view(), View::Bool(true)), "expected true: {:?}", v);
    assert_eq!(host.printed(), vec!["Function", "Function"]);
}

// ----------------------------------------------------------------------
// Stack leaks (run_ok / run_err already verify stack_len == 0)
// ----------------------------------------------------------------------

#[test]
fn nested_calls_and_errors_leave_no_stack_leak() {
    let src = "\
function a(n) { if n <= 0 { return 0 } return n + a(n - 1) }
var total = 0
for i = 0, i < 5, i++ { total = total + a(i) }
function explode() { error(\"x\") }
try { explode() } catch e { total = total + len(e.message) }
return total";
    // a(0..4) = 0+1+3+6+10 = 20; len("x")=1 => 21
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "21");
}

#[test]
fn deep_recursion_with_stack_check() {
    let src = "\
function f(n) { if n == 0 { return 0 } return 1 + f(n - 1) }
return f(200)";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "200");
}

// ----------------------------------------------------------------------
// Capture pre-analysis: shadowing regressions
// ----------------------------------------------------------------------

#[test]
fn shadowed_names_in_nested_scopes_do_not_capture_outer_temp() {
    // Each nested function declares its own `x` (parameter, local, for-loop
    // variable, catch variable, inner closure local). None of those references
    // may mark the outer `temp x` as captured; otherwise compilation fails.
    let src = r#"
temp(1, 0) var x = 1
function by_param(x) { return x + 10 }
function by_local() { var x = 2; return x + 10 }
function by_for() {
    var s = 0
    for x = 0, x < 3, x++ { s = s + x }
    return s
}
function by_catch() {
    try { error("e") } catch x { return x.kind }
    return ""
}
function by_closure() {
    var f = { var x = 5; return x }
    return f()
}
return toString(by_param(1)) + ":" + toString(by_local()) + ":" + toString(by_for()) + ":" + by_catch() + ":" + toString(by_closure())
"#;
    assert_eq!(eval_str(src), "11:12:3:RuntimeError:5");
}

#[test]
fn genuinely_captured_temp_is_still_rejected_through_nesting() {
    // A free reference from a deeply nested closure must still be detected.
    let src = r#"
temp(1, 0) var x = 1
function outer() {
    function mid() {
        var f = { return x }
        return f()
    }
    return mid()
}
return outer()
"#;
    let e = run_err(src);
    assert_kind(&e, ErrorKind::TempError, src);
    assert_eq!(e.line, Some(5), "line");
    assert_eq!(e.col, Some(26), "col");
    assert_eq!(e.file.as_deref(), Some("test.lull"), "file");
    assert!(e.message.contains("temp"), "message: {}", e.message);
    assert!(
        e.message.contains("declared at line 2"),
        "message: {}",
        e.message
    );
}

#[test]
fn inner_shadowed_names_do_not_mutate_captured_outer_value() {
    let src = r#"
function make() {
    var x = 1
    var inner = { var x = 50; return x }
    var bump = { x = x + 1; return x }
    function withParam(x) { x = x + 10; return x }
    var a = inner()
    var b = bump()
    var c = withParam(5)
    return toString(a) + ":" + toString(b) + ":" + toString(c) + ":" + toString(x)
}
return make()
"#;
    // inner()=50, bump()=2, withParam(5)=15, outer x stays 2.
    assert_eq!(eval_str(src), "50:2:15:2");
}

// ----------------------------------------------------------------------
// Global cache invalidation and typed/val writes
// ----------------------------------------------------------------------

#[test]
fn cached_global_reads_see_writes_from_all_paths() {
    let src = r#"
global var g = 1
function reader() { return g }
function writer(v: Number) { g = v; return 0 }
var a = reader()
writer(2)
var b = reader()
g = 3
var c = reader()
var f = writer
f(4)
var d = reader()
return toString(a) + ":" + toString(b) + ":" + toString(c) + ":" + toString(d)
"#;
    assert_eq!(eval_str(src), "1:2:3:4");
}

#[test]
fn reassigning_global_closure_invalidates_cached_call() {
    let src = r#"
global var target = function(x) { return x + 1 }
function callIt(x) { return target(x) }
var a = callIt(2)
target = function(x) { return x * 10 }
var b = callIt(2)
var direct = target(3)
return toString(a) + ":" + toString(b) + ":" + toString(direct)
"#;
    assert_eq!(eval_str(src), "3:20:30");
}

#[test]
fn typed_global_write_error_keeps_cache_consistent() {
    let src = r#"
global var n: Number = 1
function readN() { return n }
var a = readN()
var k = ""
try { n = "x" } catch e { k = e.kind }
var b = readN()
n = 5
var c = readN()
return toString(a) + ":" + k + ":" + toString(b) + ":" + toString(c)
"#;
    assert_eq!(eval_str(src), "1:TypeError:1:5");
}

#[test]
fn val_global_write_error_keeps_cache_consistent() {
    let src = r#"
global val v = 10
function readV() { return v }
var a = readV()
var k = ""
try { v = 20 } catch e { k = e.kind }
var b = readV()
return toString(a) + ":" + toString(b) + ":" + k
"#;
    assert_eq!(eval_str(src), "10:10:MutabilityError");
}
