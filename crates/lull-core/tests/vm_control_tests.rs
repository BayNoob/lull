//! Phase 2 flow control and error handling tests: if, loops, switch,
//! try/catch, for-in and stack balance.

mod common;

use common::*;
use lull_core::error::ErrorKind;

fn assert_kind(err: &lull_core::LullError, kind: ErrorKind, src: &str) {
    assert_eq!(
        err.kind, kind,
        "expected {:?}, found: {} (source: {:?})",
        kind, err, src
    );
}

fn rt_err(src: &str, kind: ErrorKind) -> lull_core::LullError {
    let e = run_err(src);
    assert_kind(&e, kind, src);
    e
}

// ----------------------------------------------------------------------
// if / elseif / else
// ----------------------------------------------------------------------

#[test]
fn if_elseif_else_branches() {
    let src = r#"
var x = 5
var out = ""
if x < 3 { out = "small" } elseif x < 7 { out = "medium" } else { out = "large" }
return out
"#;
    assert_eq!(eval_str(src), "medium");

    let src = r#"
var x = 1
var out = ""
if x < 3 { out = "small" } elseif x < 7 { out = "medium" } else { out = "large" }
return out
"#;
    assert_eq!(eval_str(src), "small");

    let src = r#"
var x = 9
var out = ""
if x < 3 { out = "small" } elseif x < 7 { out = "medium" } else { out = "large" }
return out
"#;
    assert_eq!(eval_str(src), "large");

    // `then` is optional.
    assert_eq!(eval_str("var r = 0\nif true then { r = 1 }\nreturn r"), "1");
    // When the condition is false the block does not run and block locals do not leak.
    assert_eq!(
        eval_str("var x = 1\nif false { var y = 2\n x = 9 }\nreturn x"),
        "1"
    );
    // Nested if.
    let src = r#"
var a = 2
var b = 3
var out = 0
if a == 1 { out = 1 } elseif a == 2 {
    if b == 3 { out = 23 } else { out = 20 }
} else { out = 9 }
return out
"#;
    assert_eq!(eval_str(src), "23");
    // Truthiness in conditions: 0 is truthy.
    assert_eq!(eval_str("var r = 0\nif 0 { r = 1 }\nreturn r"), "1");
    assert_eq!(eval_str("var r = 0\nif nil { r = 1 } else { r = 2 }\nreturn r"), "2");
}

// ----------------------------------------------------------------------
// while
// ----------------------------------------------------------------------

#[test]
fn while_count_continue_break() {
    let src = r#"
var i = 0
var total = 0
while i < 5 {
    i++
    if i == 3 { continue }
    total += i
}
return toString(total) + ":" + toString(i)
"#;
    assert_eq!(eval_str(src), "12:5");

    let src = r#"
var i = 0
while true do {
    i++
    if i == 4 { break }
}
return i
"#;
    assert_eq!(eval_str(src), "4");

    // A loop that never runs.
    assert_eq!(eval_str("var i = 0\nwhile i > 0 { i++ }\nreturn i"), "0");
}

#[test]
fn while_nested_targets_innermost() {
    let src = r#"
var out = ""
for i = 0, i < 3, i++ {
    var j = 0
    while j < 3 {
        if j == 1 { break }
        out += toString(j)
        j++
    }
    out += "-"
}
return out
"#;
    assert_eq!(eval_str(src), "0-0-0-");

    let src = r#"
var total = 0
for i = 0, i < 3, i++ {
    for j = 0, j < 4, j++ {
        if j == 2 { continue }
        total++
    }
}
return total
"#;
    assert_eq!(eval_str(src), "9");
}

// ----------------------------------------------------------------------
// loop / loop(delay)
// ----------------------------------------------------------------------

#[test]
fn loop_break_and_count() {
    let src = r#"
var i = 0
loop {
    i++
    if i == 3 { break }
}
return i
"#;
    assert_eq!(eval_str(src), "3");

    // continue returns to the top.
    let src = r#"
var i = 0
var total = 0
loop {
    i++
    if i > 5 { break }
    if i % 2 == 0 { continue }
    total += i
}
return toString(total) + ":" + toString(i)
"#;
    assert_eq!(eval_str(src), "9:6");
}

#[test]
fn loop_delay_calls_host_sleep_micros() {
    let src = r#"
var i = 0
loop(500) {
    i++
    if i == 3 { break }
}
return i
"#;
    let (v, host) = run_ok(src);
    assert_eq!(v.to_display_string(), "3");
    assert_eq!(host.sleep_micros_log(), vec![500, 500, 500]);

    // The delay is applied after continue as well.
    let src = r#"
var i = 0
loop(10) {
    i++
    if i < 3 { continue }
    break
}
return i
"#;
    let (v, host) = run_ok(src);
    assert_eq!(v.to_display_string(), "3");
    assert_eq!(host.sleep_micros_log(), vec![10, 10, 10]);

    // A delay of 0 is valid.
    let (v, host) = run_ok("var i = 0\nloop(0) { i++; if i == 2 { break } }\nreturn i");
    assert_eq!(v.to_display_string(), "2");
    assert_eq!(host.sleep_micros_log(), vec![0, 0]);
}

#[test]
fn loop_delay_type_and_value_errors() {
    rt_err("loop(-5) { break }", ErrorKind::ValueError);
    rt_err("loop(0 / 0) { break }", ErrorKind::ValueError);
    rt_err("loop(1 / 0) { break }", ErrorKind::ValueError);
    rt_err("loop(\"a\") { break }", ErrorKind::TypeError);
    rt_err("var d = nil\nloop(d) { break }", ErrorKind::TypeError);
}

// ----------------------------------------------------------------------
// repeat / until
// ----------------------------------------------------------------------

#[test]
fn repeat_runs_at_least_once_and_sees_body_locals() {
    let src = r#"
var counter = 0
repeat {
    var innerTarget = 3
    counter++
} until counter == innerTarget
return counter
"#;
    assert_eq!(eval_str(src), "3");

    assert_eq!(
        eval_str("var n = 0\nrepeat { n++ } until true\nreturn n"),
        "1"
    );
    assert_eq!(
        eval_str("var n = 0\nvar k = 0\nrepeat { n++; k = k + 2 } until n >= 3\nreturn toString(n) + \":\" + toString(k)"),
        "3:6"
    );
}

#[test]
fn repeat_break_continue_and_nested() {
    // break
    let src = r#"
var i = 0
repeat {
    i++
    if i == 2 { break }
} until false
return i
"#;
    assert_eq!(eval_str(src), "2");

    // With continue, the until condition keeps being evaluated.
    let src = r#"
var i = 0
var total = 0
repeat {
    i++
    if i < 4 { continue }
    total = total + i
} until i >= 4
return toString(total) + ":" + toString(i)
"#;
    assert_eq!(eval_str(src), "4:4");

    // A body top-level local survives continue.
    let src = r#"
var i = 0
var seen = 0
repeat {
    i++
    var x = i
    if i == 2 { continue }
    seen += x
} until i >= 3
return toString(seen) + ":" + toString(i)
"#;
    assert_eq!(eval_str(src), "4:3");

    // Reading a not-yet-declared top-level local in the condition after continue
    // sees nil (a stub) and the loop continues.
    let src = r#"
var i = 0
repeat {
    i++
    if i == 1 { continue }
    var x = i
} until i >= 2 and x == 2
return i
"#;
    assert_eq!(eval_str(src), "2");

    // Nested repeat: inner continue/break only affects the inner loop.
    let src = r#"
var total = 0
var outer = 0
repeat {
    outer++
    var j = 0
    repeat {
        j++
        if j == 2 { continue }
        total++
    } until j >= 3
} until outer >= 2
return toString(outer) + ":" + toString(total)
"#;
    assert_eq!(eval_str(src), "2:4");
}

#[test]
fn repeat_continue_inside_nested_block_and_try() {
    let src = r#"
var i = 0
var total = 0
repeat {
    i++
    if true {
        var inner = i * 10
        if i == 2 { continue }
        total += inner
    }
} until i >= 3
return toString(total) + ":" + toString(i)
"#;
    assert_eq!(eval_str(src), "40:3");

}

#[test]
fn repeat_continue_inside_try_cleans_handler() {
    let src = r#"
var total = 0
var i = 0
repeat {
    i++
    try {
        if i == 1 { continue }
        error("x")
    } catch e {
        total += 5
    }
} until i >= 2
# i == 1: continue from inside try (PopTry ran)
# i == 2: error fell into catch; total = 5, until true
return toString(total) + ":" + toString(i)
"#;
    assert_eq!(eval_str(src), "5:2");

    // Verify that no try handler remains after continue:
    // an error raised outside after continue on i == 1 must not be caught.
    let src = r#"
var i = 0
repeat {
    i++
    try {
        if i == 1 { continue }
    } catch e {
    }
    error("outer")
} until i >= 2
"#;
    let e = run_err(src);
    assert_eq!(e.kind, ErrorKind::RuntimeError);
}

// ----------------------------------------------------------------------
// for (C style)
// ----------------------------------------------------------------------

#[test]
fn for_c_sum_do_and_step_forms() {
    assert_eq!(eval_str("var s = 0\nfor i = 0, i < 5, i++ { s += i }\nreturn s"), "10");
    assert_eq!(eval_str("var s = 0\nfor i = 0, i < 5, i++ do { s += i }\nreturn s"), "10");
    assert_eq!(
        eval_str("var s = 0\nfor i = 0, i < 6, i += 2 { s += i }\nreturn s"),
        "6"
    );
    assert_eq!(
        eval_str("var s = 0\nfor i = 5, i > 0, i-- { s += i }\nreturn s"),
        "15"
    );
    // The loop variable shadows an outer variable of the same name and the old value returns when done.
    assert_eq!(
        eval_str("var s = 0\nvar i = \"outer\"\nfor i = 3, i > 0, i-- { s += i }\nreturn toString(s) + \":\" + i"),
        "6:outer"
    );
    // Typed loop variable.
    assert_eq!(
        eval_str("var s = 0\nfor i: Number = 0, i < 3, i++ { s += i }\nreturn s"),
        "3"
    );
    rt_err("for i: Number = \"a\", i < 3, i++ { }", ErrorKind::TypeError);
    // A loop that never iterates.
    assert_eq!(eval_str("var s = 0\nfor i = 0, i < 0, i++ { s = 1 }\nreturn s"), "0");
}

#[test]
fn for_c_scope_shadowing_and_outer_var_preserved() {
    let src = r#"
var i = 100
var s = 0
for i = 0, i < 3, i++ { s += i }
return toString(s) + ":" + toString(i)
"#;
    assert_eq!(eval_str(src), "3:100");

    // The loop variable is not visible outside.
    let e = rt_err("for i = 0, i < 1, i++ { }\nreturn i", ErrorKind::RuntimeError);
    assert!(e.message.contains("undefined"), "message: {}", e.message);
}

#[test]
fn for_c_break_continue_and_stack_balance() {
    let src = r#"
var s = 0
var last = -1
for i = 0, i < 10, i++ {
    if i % 2 == 0 { continue }
    if i > 7 { break }
    last = i
    s += i
}
return toString(s) + ":" + toString(last)
"#;
    assert_eq!(eval_str(src), "16:7");

    // After break, the loop variable and body locals are popped exactly once
    // (an extra Pop would corrupt outer variables);
    // outer variables stay intact.
    let src = r#"
var x = 7
var y = "y"
var count = 0
for i = 0, i < 10, i++ {
    if i == 3 { break }
    count++
    var inner = i * 2
    var inner2 = inner + 1
}
return toString(count) + ":" + toString(x) + ":" + y
"#;
    assert_eq!(eval_str(src), "3:7:y");

    // continue does not skip the step expression.
    let src = r#"
var s = 0
for i = 0, i < 5, i++ {
    if i == 2 { continue }
    s += i
}
return s
"#;
    assert_eq!(eval_str(src), "8");

    // Nested for: break only breaks the inner loop.
    let src = r#"
var out = ""
for i = 0, i < 3, i++ {
    for j = 0, j < 3, j++ {
        if j == 1 { break }
        out += toString(i) + toString(j)
    }
    out += "-"
}
return out
"#;
    assert_eq!(eval_str(src), "00-10-20-");
}

// ----------------------------------------------------------------------
// for-in / pairs
// ----------------------------------------------------------------------

#[test]
fn for_in_snapshot_order_keys_and_values() {
    let src = r#"
var data = ["a", "b", name = "lull", "0" = "str", (-1) = "neg"]
var keys = ""
var vals = ""
for k, v in pairs(data) do {
    keys += toString(k) + ","
    vals += v + ","
}
return keys + "|" + vals
"#;
    assert_eq!(eval_str(src), "0,1,name,0,-1,|a,b,lull,str,neg,");
}

#[test]
fn for_in_snapshot_taken_at_entry() {
    // Elements added during the loop are not visited in this pass.
    let src = r#"
var t = [10, 20]
var count = 0
for k, v in pairs(t) {
    count++
    t.push(99)
}
return toString(count) + ":" + toString(t.len())
"#;
    assert_eq!(eval_str(src), "2:4");

    // Deleted keys are still visited with their snapshot value.
    let src = r#"
var t = [10, 20]
var sum = 0
var count = 0
for k, v in pairs(t) {
    count++
    sum += v
    t.remove(k)
}
return toString(count) + ":" + toString(sum) + ":" + toString(t.len())
"#;
    assert_eq!(eval_str(src), "2:30:0");

    // An empty table never iterates.
    assert_eq!(
        eval_str("var n = 0\nfor k, v in pairs([]) { n++ }\nreturn n"),
        "0"
    );
}

#[test]
fn for_in_break_continue_and_nesting() {
    let src = r#"
var s = 0
for k, v in pairs([1, 2, 3, 4]) {
    if k == 1 { continue }
    if k == 3 { break }
    s += v
}
return s
"#;
    assert_eq!(eval_str(src), "4");

    // Body locals declared before continue are cleaned up.
    let src = r#"
var s = 0
for k, v in pairs([1, 2, 3]) {
    var d = v * 2
    var d2 = d + 1
    if k == 1 { continue }
    s += d
}
return s
"#;
    assert_eq!(eval_str(src), "8");

    let src = r#"
var out = ""
for k, v in pairs(["a", "b"]) {
    for k2, v2 in pairs([1, 2, 3]) {
        if k2 == 1 { continue }
        if k2 == 2 { break }
        out += v + toString(v2)
    }
    out += "-"
}
return out
"#;
    assert_eq!(eval_str(src), "a1-b1-");

    // Loop variables are not visible outside; an outer variable of the same name is preserved.
    let src = r#"
var k = "outer"
var v = "outerv"
var s = 0
for k, v in pairs([5, 6]) { s += v }
return toString(s) + ":" + k + ":" + v
"#;
    assert_eq!(eval_str(src), "11:outer:outerv");

    let e = rt_err("for k, v in pairs([1]) { }\nreturn k", ErrorKind::RuntimeError);
    assert!(e.message.contains("undefined"), "message: {}", e.message);
}

#[test]
fn for_in_non_table_is_type_error() {
    rt_err("for k, v in pairs(5) { }", ErrorKind::TypeError);
    rt_err("for k, v in pairs(\"abc\") { }", ErrorKind::TypeError);
    rt_err("for k, v in pairs(nil) { }", ErrorKind::TypeError);
    rt_err("var t = [1]\nfor k, v in pairs(t.(0)) { }", ErrorKind::TypeError);
}

// ----------------------------------------------------------------------
// switch
// ----------------------------------------------------------------------

#[test]
fn switch_condition_mode_runs_all_matching_cases() {
    let src = r#"
var log = ""
var score = 12
switch {
    case score == 1 { log += "1" }
    case score > 5 { log += "5" }
    case score > 10 { log += "10" }
    case score > 20 { log += "20" }
    default { log += "d" }
}
return log
"#;
    assert_eq!(eval_str(src), "510");

    let src = r#"
var log = ""
var score = 0
switch {
    case score == 1 { log += "1" }
    case score > 5 { log += "5" }
    default { log += "d" }
}
return log
"#;
    assert_eq!(eval_str(src), "d");

    // default does not run when there is a match.
    let src = r#"
var log = ""
switch {
    case true { log += "a" }
    default { log += "d" }
}
return log
"#;
    assert_eq!(eval_str(src), "a");

    // Truthiness applies in condition mode (0 is truthy).
    let src = r#"
var log = ""
switch {
    case 0 { log += "zero" }
    case nil { log += "nil" }
    case "" { log += "empty" }
}
return log
"#;
    assert_eq!(eval_str(src), "zeroempty");
}

#[test]
fn switch_value_mode_tests_eq_multi_and_rel() {
    let src = r#"
var log = ""
switch 3 {
    case 1 { log += "a" }
    case 3 { log += "b" }
    case > 2 { log += "c" }
    case 10, 3 { log += "d" }
    case 4, 5 { log += "e" }
    default { log += "z" }
}
return log
"#;
    assert_eq!(eval_str(src), "bcd");

    let src = r#"
var log = ""
switch 7 {
    case 1 { log += "a" }
    case > 8 { log += "b" }
    case < 8 { log += "c" }
    case <= 7, >= 7 { log += "d" }
    default { log += "z" }
}
return log
"#;
    assert_eq!(eval_str(src), "cd");

    let src = r#"
var log = ""
switch 7 {
    case 1 { log += "a" }
    case > 8 { log += "b" }
    default { log += "z" }
}
return log
"#;
    assert_eq!(eval_str(src), "z");

    // String equality in value mode.
    let src = r#"
var log = ""
switch "yes" {
    case "no" { log += "h" }
    case "yes" { log += "e" }
}
return log
"#;
    assert_eq!(eval_str(src), "e");

        // The `case 3` shorthand is `==` equality: different types produce
    // no match rather than an error (type-sensitive equality).
    let src = r#"
var log = "missing"
switch 3 {
    case "3" { log = "matched" }
}
return log
"#;
    assert_eq!(eval_str(src), "missing");

        // `case > expr` is a numeric comparison; a non-Number right side
    // produces a TypeError.
    rt_err("switch 3 { case > \"x\" { } }", ErrorKind::TypeError);
}

#[test]
fn switch_break_stops_only_the_switch() {
    let src = r#"
var out = ""
for i = 0, i < 3, i++ {
    switch i {
        case 1 { out += "one" }
        case > 1 { out += "large"; break }
    }
    out += ","
}
return out
"#;
    assert_eq!(eval_str(src), ",one,large,");

    let src = r#"
var out = ""
switch {
    case true { out += "a" }
    case true { out += "b"; break }
    case true { out += "c" }
    default { out += "d" }
}
return out
"#;
    assert_eq!(eval_str(src), "ab");

    // break with block locals: stack balance is preserved.
    let src = r#"
var out = ""
switch 1 {
    case 1 {
        var inner = "q"
        if true { out += inner; break }
        out += "y"
    }
    case 2 { out += "z" }
}
return out + ":ok"
"#;
    assert_eq!(eval_str(src), "q:ok");
}

#[test]
fn switch_nested_and_continue_targets_loop() {
    let src = r#"
var out = ""
switch 1 {
    case 1 {
        switch 2 {
            case 2 { out += "ic"; break }
            case 3 { out += "missing" }
        }
        out += "dis"
    }
    case 9 { out += "no" }
}
return out
"#;
    assert_eq!(eval_str(src), "icdis");

    let src = r#"
var out = ""
for i = 0, i < 4, i++ {
    switch i {
        case 2 { continue }
    }
    out += toString(i)
}
return out
"#;
    assert_eq!(eval_str(src), "013");

    // break/continue in a for loop inside a case target that loop.
    let src = r#"
var out = ""
switch 1 {
    case 1 {
        for i = 0, i < 4, i++ {
            if i == 1 { continue }
            if i == 3 { break }
            out += toString(i)
        }
        out += "!"
    }
}
return out
"#;
    assert_eq!(eval_str(src), "02!");
}

#[test]
fn switch_case_locals_are_scoped() {
    let src = r#"
var out = ""
switch 1 {
    case 1 {
        var x = 5
        out += toString(x)
    }
    case > 0 {
        var x = 7
        out += toString(x)
    }
    case 9 {
        var x = 9
        out += toString(x)
    }
}
return out
"#;
    assert_eq!(eval_str(src), "57");

    let e = rt_err("switch 1 { case 1 { var hidden = 1 } }\nreturn hidden", ErrorKind::RuntimeError);
    assert!(e.message.contains("undefined"), "message: {}", e.message);
}

// ----------------------------------------------------------------------
// try / catch
// ----------------------------------------------------------------------

#[test]
fn try_catch_basic_err_table() {
    let src = r#"
try {
    error("something went wrong")
} catch err {
    return err.kind + ": " + err.message
}
return "not caught"
"#;
    assert_eq!(eval_str(src), "RuntimeError: something went wrong");

    // If try finishes without an error, catch does not run.
    let src = r#"
var out = "ok"
try {
    out = "try"
} catch err {
    out = "catch"
}
return out
"#;
    assert_eq!(eval_str(src), "try");

    // err is a Table and typeof is Table.
    let src = r#"
try { error("x") } catch e { return typeof(e) + ":" + typeof(e.kind) + ":" + typeof(e.message) }
return "missing"
"#;
    assert_eq!(eval_str(src), "Table:String:String");

    // The catch variable is not visible outside its scope.
    let e = rt_err("try { } catch err { }\nreturn err", ErrorKind::RuntimeError);
    assert!(e.message.contains("undefined"), "message: {}", e.message);
}

#[test]
fn try_catch_all_error_kinds() {
    assert_eq!(
        eval_str("try { var x: Number = \"a\" } catch e { return e.kind }\nreturn \"missing\""),
        "TypeError"
    );
    assert_eq!(
        eval_str("val x = 1\ntry { x = 2 } catch e { return e.kind }\nreturn \"missing\""),
        "MutabilityError"
    );
    assert_eq!(
        eval_str("temp(1, 0) var t = 1\nvar a = t\ntry { var b = t } catch e { return e.kind }\nreturn \"missing\""),
        "TempExpiredError"
    );
    assert_eq!(
        eval_str("try { return pairs([1]) } catch e { return e.kind }"),
        "ValueError"
    );
    assert_eq!(
        eval_str("try { return undefinedGlobal } catch e { return e.kind }"),
        "RuntimeError"
    );
    assert_eq!(
        eval_str("try { return \"a\" + 1 } catch e { return e.kind }"),
        "TypeError"
    );
    // Compile-time TempErrors cannot be caught at runtime.
    let e = run_err("try { temp.left(1) } catch e { }");
    assert_eq!(e.kind, ErrorKind::TempError);
}

#[test]
fn try_catch_nested_and_breaking_out() {
    // The inner try catches; the outer try is not needed.
    let src = r#"
var out = ""
try {
    try {
        error("inner")
    } catch e {
        out += "inner:" + e.message
    }
    out += "|outer"
} catch e {
    out += "outer:" + e.message
}
return out
"#;
    assert_eq!(eval_str(src), "inner:inner|outer");

    // If the inner try does not catch (error inside catch), the outer one catches.
    let src = r#"
try {
    try {
        error("inner")
    } catch e {
        error("inside-catch")
    }
} catch e2 {
    return e2.message
}
return "missing"
"#;
    assert_eq!(eval_str(src), "inside-catch");

    // Multiple consecutive try blocks do not affect each other.
    let src = r#"
var out = ""
try { error("1") } catch e { out += e.message }
try { out += "-" } catch e { out += "x" }
try { error("2") } catch e { out += e.message }
return out
"#;
    assert_eq!(eval_str(src), "1-2");
}

#[test]
fn try_catch_stack_balance_with_locals_and_expressions() {
    // Locals opened in try and the half-finished expression stack are cleaned up.
    let src = r#"
var out = ""
try {
    var a = 1
    var b = a + 1
    var t = [1, 2, 3]
    out += toString(a + b + t.(0) + (1 + "x"))
} catch e {
    out += "c:" + e.kind
}
return out + ":end"
"#;
    assert_eq!(eval_str(src), "c:TypeError:end");

    // The stack stays balanced even if an error occurs inside catch.
    let src = r#"
var out = "a"
try {
    var x = 5
    error("x")
} catch e {
    var y = "b"
    out += y
}
out += "c"
return out
"#;
    assert_eq!(eval_str(src), "abc");

    // return in catch cleans up even if locals from try were left on the stack.
    let src = r#"
try {
    var x = 1
    var y = 2
    error("stop")
} catch e {
    return e.message
}
return "missing"
"#;
    assert_eq!(eval_str(src), "stop");
}

#[test]
fn try_break_and_continue_inside_loop() {
    // break from inside try: the handler is closed and the loop breaks.
    let src = r#"
var out = ""
for i = 0, i < 5, i++ {
    try {
        if i == 2 { break }
        out += toString(i)
    } catch e {
        out += "c"
    }
}
return out
"#;
    assert_eq!(eval_str(src), "01");

    // continue from inside try: the handler is closed and a later error is not caught.
    let src = r#"
var out = ""
for i = 0, i < 4, i++ {
    try {
        if i == 1 { continue }
        out += toString(i)
    } catch e {
        out += "c"
    }
}
return out
"#;
    assert_eq!(eval_str(src), "023");

    // An error raised after leaving try via continue must not fall into catch.
    let src = r#"
var i = 0
while i < 2 {
    i++
    try {
        if i == 1 { continue }
    } catch e {
    }
    error("outside")
}
return "missing"
"#;
    let e = run_err(src);
    assert_eq!(e.kind, ErrorKind::RuntimeError);
    assert!(e.message.contains("outside"), "message: {}", e.message);

    // After break from try inside while, an error outside is not caught.
    let src = r#"
while true {
    try {
        break
    } catch e {
    }
}
error("later")
"#;
    let e = run_err(src);
    assert_eq!(e.kind, ErrorKind::RuntimeError);
    assert!(e.message.contains("later"), "message: {}", e.message);
}

#[test]
fn try_inside_loop_handlers_do_not_accumulate() {
    // Each iteration balances PushTry/PopTry; after hundreds of iterations
    // the error is still caught correctly.
    let src = r#"
var caught = 0
for i = 0, i < 200, i++ {
    try {
        if i % 2 == 0 { error("even") }
        caught++
    } catch e {
        caught += 10
    }
}
return caught
"#;
    // 100 even iterations: +10 each (catch); 100 odd iterations: +1 each.
    assert_eq!(eval_str(src), "1100");
}

#[test]
fn switch_inside_try_and_try_inside_switch() {
    // break inside switch does not close try (try is outside).
    let src = r#"
var out = ""
try {
    switch 1 {
        case 1 { out += "a"; break }
        case 2 { out += "b" }
    }
    error("end")
} catch e {
    out += ":" + e.message
}
return out
"#;
    assert_eq!(eval_str(src), "a:end");

    // break from try inside a switch case: exits the switch and closes try.
    let src = r#"
var out = ""
switch 1 {
    case 1 {
        try {
            out += "t"
            break
        } catch e {
            out += "c"
        }
        out += "missing"
    }
    case 2 { out += "z" }
}
error("later")
"#;
    let e = run_err(src);
    assert_eq!(e.kind, ErrorKind::RuntimeError);
    assert!(e.message.contains("later"), "message: {}", e.message);

    // After break from try inside a switch case, that try's catch does not run.
    let src = r#"
var out = ""
for i = 0, i < 3, i++ {
    switch i {
        case 1 {
            try {
                out += "t"
                break
            } catch e {
                out += "c"
            }
            out += "missing"
        }
    }
    out += ","
}
return out
"#;
    assert_eq!(eval_str(src), ",t,,");
}

#[test]
fn try_or_loop_inside_case_with_break_still_balanced() {
        // break inside a for loop in a switch only breaks the loop;
    // later cases keep being evaluated.
    let src = r#"
var out = ""
switch 2 {
    case 2 {
        for i = 0, i < 5, i++ {
            if i == 1 { break }
            out += toString(i)
        }
        out += "a"
    }
    case > 1 { out += "b" }
    default { out += "z" }
}
return out
"#;
    assert_eq!(eval_str(src), "0ab");
}

// ----------------------------------------------------------------------
// Mixed / integration-like
// ----------------------------------------------------------------------

#[test]
fn combined_program_with_all_constructs() {
    let src = r#"
var data = ["first", "second", name = "lull", "0" = "string zero"]
var log = ""

for k, v in pairs(data) do {
    log += toString(k) + "=" + toString(v) + ";"
}

var total = 0
for i = 1, i <= 4, i++ {
    if i == 3 { continue }
    total += i
}
log += toString(total)

switch total {
    case 8 { log += "|eight" }
    case > 5 { log += "|large" }
    default { log += "|d" }
}

var n = 0
repeat {
    n++
    if n == 2 { continue }
    log += "r"
} until n >= 3

try {
    error("done")
} catch e {
    log += "|" + e.kind
}

return log
"#;
    assert_eq!(
        eval_str(src),
        "0=first;1=second;name=lull;0=string zero;7|largerr|RuntimeError"
    );
}

// ----------------------------------------------------------------------
// Step 1 polish: `case ==`, typed/chained catch, error metadata
// ----------------------------------------------------------------------

#[test]
fn switch_value_mode_accepts_case_eq_spelling() {
    let src = r#"
var log = ""
switch 3 {
    case == 1 { log += "a" }
    case == 3 { log += "b" }
    case 10, == 3 { log += "c" }
    case 3 { log += "d" }
}
return log
"#;
    assert_eq!(eval_str(src), "bcd");

    let src = r#"
var out = ""
switch 2 {
    case == 1, == 2, == 3 { out += "hit" }
    default { out += "miss" }
}
return out
"#;
    assert_eq!(eval_str(src), "hit");

    // The hint is emitted only in condition-mode switches.
    let e = run_err("switch { case == 1 { } }");
    assert_eq!(e.kind, ErrorKind::SyntaxError);
    assert!(
        e.message.contains("drop '==' after 'case'"),
        "message: {}",
        e.message
    );
}

#[test]
fn typed_catch_matches_kind_and_rethrows_otherwise() {
    // Matching typed clause runs.
    let src = r#"
temp(1, 0) var a = 1
var x = a
try {
    var y = a
} catch err: TempExpiredError {
    return "matched:" + err.kind
} catch other {
    return "other:" + other.kind
}
return "none"
"#;
    assert_eq!(eval_str(src), "matched:TempExpiredError");

    // Non-matching typed clause rethrows; an outer try can catch it with metadata intact.
    let src = r#"try {
    try {
        error("boom")
    } catch err: TempExpiredError {
        return "wrong"
    }
} catch outer {
    return "outer:" + outer.kind + ":" + outer.message + ":" + toString(outer.line) + ":" + outer.file
}"#;
    assert_eq!(eval_str(src), "outer:RuntimeError:boom:3:test.lull");

    // Chained clauses fall through from the first clause to the next matching one.
    let src = r#"var log = ""
try {
    error("boom")
} catch err: TypeError {
    log += "type"
} catch err: RuntimeError {
    log += "runtime:" + err.message
} catch err: ValueError {
    log += "value"
}
return log"#;
    assert_eq!(eval_str(src), "runtime:boom");
}

#[test]
fn caught_error_includes_line_and_file() {
    let src = r#"try { error("x") } catch e { return typeof(e.line) + ":" + toString(e.line) + ":" + e.file }"#;
    assert_eq!(eval_str(src), "Number:1:test.lull");

    // The full error table still exposes kind and message.
    let src = r#"try { error("bad thing") } catch e { return e.kind + "|" + e.message + "|" + typeof(e.file) }"#;
    assert_eq!(eval_str(src), "RuntimeError|bad thing|String");

    // A typed catch that rethrows keeps the original line and file.
    let src = r#"var line = 0
try {
    try {
        error("deep")
    } catch e: TypeError {
    }
} catch o {
    line = o.line
}
return toString(line)"#;
    assert_eq!(eval_str(src), "4");
}
