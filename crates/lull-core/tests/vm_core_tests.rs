//! Phase 2 core VM tests: expressions, variables, types, tables,
//! `temp` quotas, builtin functions/methods and the step limit.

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

/// Expects a runtime error and datafies its kind.
fn rt_err(src: &str, kind: ErrorKind) -> lull_core::LullError {
    let e = run_err(src);
    assert_kind(&e, kind, src);
    e
}

// ----------------------------------------------------------------------
// Arithmetic, precedence, logic
// ----------------------------------------------------------------------

#[test]
fn arithmetic_and_precedence() {
    assert_eq!(eval_str("return 1 + 2 * 3"), "7");
    assert_eq!(eval_str("return (1 + 2) * 3"), "9");
    assert_eq!(eval_str("return -2^2"), "-4");
    assert_eq!(eval_str("return 2^3^2"), "512");
    assert_eq!(eval_str("return 7 % 3"), "1");
    assert_eq!(eval_str("return 10 / 4"), "2.5");
    assert_eq!(eval_str("return 0 - 0"), "0");
    assert_eq!(eval_str("return 1.0 + 2.0"), "3");
    assert_eq!(eval_str("return 2 * 3 + 4 * 5"), "26");
    assert_eq!(eval_str("return 10 - 3 - 2"), "5");
}

#[test]
fn string_concat_and_type_errors() {
    assert_eq!(eval_str("return \"a\" + \"b\" + \"c\""), "abc");
    assert_eq!(eval_str("return \"\" + \"x\""), "x");
    rt_err("return \"a\" + 1", ErrorKind::TypeError);
    rt_err("return 1 + \"a\"", ErrorKind::TypeError);
    rt_err("return \"a\" - \"b\"", ErrorKind::TypeError);
    rt_err("return -\"a\"", ErrorKind::TypeError);
    rt_err("return 1 < \"a\"", ErrorKind::TypeError);
    rt_err("return true < false", ErrorKind::TypeError);
    rt_err("return \"a\" * 2", ErrorKind::TypeError);
}

#[test]
fn comparison_and_equality() {
    assert_eq!(eval_str("return 1 == 1"), "true");
    assert_eq!(eval_str("return 1 == \"1\""), "false");
    assert_eq!(eval_str("return nil == nil"), "true");
    assert_eq!(eval_str("return true == 1"), "false");
    assert_eq!(eval_str("return 1 != 2"), "true");
    assert_eq!(eval_str("return 2 <= 2"), "true");
    assert_eq!(eval_str("return 2 < 2"), "false");
    assert_eq!(eval_str("return 3 >= 4"), "false");
    assert_eq!(eval_str("return \"a\" == \"a\""), "true");
    assert_eq!(eval_str("return nil == false"), "false");
    // Tables are compared by identity.
    assert_eq!(
        eval_str("var a = [1]\nvar b = [1]\nreturn toString(a == b) + \":\" + toString(a == a)"),
        "false:true"
    );
    // NaN is not equal to itself (IEEE).
    // toNumber returns nil on a failed parse.
    assert_eq!(eval_str("var n = toNumber(\"abc\")\nreturn n == nil"), "true");
}

#[test]
fn truthiness_and_short_circuit() {
    assert_eq!(eval_str("return not nil"), "true");
    assert_eq!(eval_str("return not false"), "true");
    assert_eq!(eval_str("return not 0"), "false");
    assert_eq!(eval_str("return not \"\""), "false");
    assert_eq!(eval_str("return nil or 5"), "5");
    assert_eq!(eval_str("return false or \"x\""), "x");
    assert_eq!(eval_str("return 1 and 2"), "2");
    assert_eq!(eval_str("return nil and (1 + \"a\")"), "nil");
    assert_eq!(eval_str("return true or (1 + \"a\")"), "true");
    assert_eq!(eval_str("return 1 < 2 ? \"yes\" : \"no\""), "yes");
    // Right-associative ternary.
    assert_eq!(eval_str("return false ? 1 : true ? 2 : 3"), "2");
    // `not` precedence: (not a) == b
    assert_eq!(eval_str("return not false == true"), "true");
}

// ----------------------------------------------------------------------
// Variables, visibility, val/var
// ----------------------------------------------------------------------

#[test]
fn variables_and_scoping() {
    assert_eq!(eval_str("var x = 1\nx = x + 2\nreturn x"), "3");
    assert_eq!(
        eval_str("var out = 0\nvar x = 1\nif true { var x = 2\n out = x }\nreturn x * 10 + out"),
        "12"
    );
    assert_eq!(
        eval_str("var x = 1\nif false { var x = 2 }\nreturn x"),
        "1"
    );
    // Shadowing restores the old value when the block ends.
    assert_eq!(
        eval_str("var x = 5\nif true { var x = 9 }\nreturn x"),
        "5"
    );
    // Assignment finds the outer variable.
    assert_eq!(
        eval_str("var x = 1\nif true { x = 2 }\nreturn x"),
        "2"
    );
}

#[test]
fn val_assignment_is_mutability_error() {
    rt_err("val y = 5\ny = 6\nreturn y", ErrorKind::MutabilityError);
    rt_err("val y = 5\ny++\nreturn y", ErrorKind::MutabilityError);
    rt_err(
        "val y = 5\nif true { y += 1 }\nreturn y",
        ErrorKind::MutabilityError,
    );
}

#[test]
fn global_and_local_visibility() {
    assert_eq!(
        eval_str("global var g = 1\nif true { g = g + 1 }\nreturn g"),
        "2"
    );
    assert_eq!(
        eval_str("public val h = 5\nglobal var g = 2\nreturn g + h"),
        "7"
    );
    assert_eq!(
        eval_str("local var a = 1\nprivate var b = 2\nglobal var c = 3\nreturn a + b + c"),
        "6"
    );
    rt_err(
        "public val h = 5\nh = 6\nreturn h",
        ErrorKind::MutabilityError,
    );
    // A global keeps living after a function-like block.
    assert_eq!(
        eval_str("if true { global var g = 10 }\nreturn g"),
        "10"
    );
}

#[test]
fn undefined_variable_is_runtime_error() {
    let e = rt_err("return missing", ErrorKind::RuntimeError);
    assert!(e.message.contains("undefined"), "message: {}", e.message);
    let e = rt_err("missing = 1", ErrorKind::RuntimeError);
    assert!(e.message.contains("undefined"), "message: {}", e.message);
}

// ----------------------------------------------------------------------
// Optional type checking
// ----------------------------------------------------------------------

#[test]
fn type_checks_on_declaration_and_assignment() {
    assert_eq!(eval_str("var x: Number = 1\nx = 2\nreturn x"), "2");
    assert_eq!(eval_str("var s: String = \"a\"\nreturn s"), "a");
    assert_eq!(eval_str("var a: Any = 1\na = \"x\"\nreturn a"), "x");
    assert_eq!(eval_str("var t: Table = [1]\nreturn t.(0)"), "1");
    assert_eq!(eval_str("var b: Boolean = true\nreturn b"), "true");
    assert_eq!(eval_str("var n: Nil = nil\nreturn n"), "nil");

    rt_err("var s: String = 5\nreturn s", ErrorKind::TypeError);
    rt_err("var x: Number = 1\nx = \"a\"\nreturn x", ErrorKind::TypeError);
    rt_err("val x: Number = \"s\"\nreturn x", ErrorKind::TypeError);
    rt_err("global var n: Number = 1\nn = \"x\"\nreturn n", ErrorKind::TypeError);
    rt_err("global var n: Number = \"x\"\nreturn n", ErrorKind::TypeError);
}

#[test]
fn type_checks_allow_valid_number_update() {
    assert_eq!(eval_str("var x: Number = 1\nx++\nreturn x"), "2");
    assert_eq!(eval_str("var x: Number = 1\nx += 4\nreturn x"), "5");
}

#[test]
fn typeof_names_builtin_values() {
    let src = r#"
var t = [1, 2]
return typeof(1) + "," + typeof("a") + "," + typeof(true) + "," + typeof(nil) + "," + typeof(t) + "," + typeof(print) + "," + typeof(t.len)
"#;
    assert_eq!(eval_str(src), "Number,String,Boolean,nil,Table,Function,Function");
}

// ----------------------------------------------------------------------
// Table: literals, access, dual storage
// ----------------------------------------------------------------------

#[test]
fn table_literal_and_member_access() {
    let src = r#"
var k = "dynamic"
var data = [
    "a",
    "b",
    name = "lull",
    "game name" = "Lull Game",
    "0" = "str zero",
    (-1) = "minus",
    (k) = "value"
]
return data.(0) + "," + data.(1) + "," + data.name + "," + data.("game name") + "," + data.("0") + "," + data.(-1) + "," + data.(k)
"#;
    assert_eq!(eval_str(src), "a,b,lull,Lull Game,str zero,minus,value");
}

#[test]
fn table_assignment_and_missing_key() {
    let src = r#"
var data = ["a", "b", name = "lull"]
data.(1) = "B"
data.name = "lull 0.1"
var k = "new"
data.(k) = 7
data.("0") = "zero"
return data.(0) + ":" + data.(1) + ":" + data.name + ":" + toString(data.new) + ":" + data.("0")
"#;
    assert_eq!(eval_str(src), "a:B:lull 0.1:7:zero");

    assert_eq!(eval_str("var t = [1]\nreturn t.missing == nil"), "true");
    assert_eq!(eval_str("var t = [1]\nreturn t.(5) == nil"), "true");
    assert_eq!(
        eval_str("var t = [1]\nt.empty = nil\nreturn toString(t.len()) + \":\" + toString(t.hasKey(\"empty\"))"),
        "1:false"
    );
}

#[test]
fn index_syntax_is_rejected() {
    rt_err("var t = [1]\nreturn t[0]", ErrorKind::SyntaxError);
    rt_err("var t = [1]\nvar x = t.0", ErrorKind::SyntaxError);
}

#[test]
fn table_method_priority_and_raw_key() {
    let src = r#"
var t = [10, len = "raw"]
return toString(t.len()) + ":" + t.("len")
"#;
    assert_eq!(eval_str(src), "2:raw");
}

#[test]
fn table_methods_push_pop_len_haskey_remove() {
    let src = r#"
var t = []
t.push(1)
t.push(2)
var before = t.len()
var popped = t.pop()
return toString(before) + ":" + toString(popped) + ":" + toString(t.len()) + ":" + toString(t.(0))
"#;
    assert_eq!(eval_str(src), "2:2:1:1");

    assert_eq!(eval_str("var t = []\nreturn t.pop() == nil"), "true");
    assert_eq!(
        eval_str("var t = [1, 2]\nvar p = t.push(3)\nreturn toString(p) + \":\" + toString(t.len())"),
        "nil:3"
    );

    let src = r#"
var t = [10, b = "x"]
var old = t.remove(0)
var gone = t.remove("b")
var missing = t.remove("absent")
return toString(old) + ":" + toString(gone) + ":" + toString(missing) + ":" + toString(t.len())
"#;
    assert_eq!(eval_str(src), "10:x:nil:0");

    let src = r#"
var t = [a = 1]
return toString(t.hasKey("a")) + ":" + toString(t.hasKey(0)) + ":" + toString(t.hasKey("absent"))
"#;
    assert_eq!(eval_str(src), "true:false:false");
}

#[test]
fn table_dual_storage_semantics() {
    // 0 (Number) and "0" (String) are separate keys.
    assert_eq!(
        eval_str("var t = []\nt.(0) = \"num\"\nt.(\"0\") = \"str\"\nreturn t.(0) + \":\" + t.(\"0\")"),
        "num:str"
    );
    // Negative and fractional numeric keys are kept in the hash map.
    assert_eq!(
        eval_str("var t = []\nt.(-1) = \"neg\"\nt.(1.5) = \"float\"\nreturn t.(-1) + \":\" + t.(1.5)"),
        "neg:float"
    );
    // -0.0 is the same key as 0.
    assert_eq!(
        eval_str("var t = []\nt.(0.0 - 0.0) = \"zero\"\nreturn t.(0)"),
        "zero"
    );
    assert_eq!(eval_str("var t = []\nt.(0) = 1\nt.(1) = 2\nt.(2) = 3\nreturn toString(t.len())"), "3");

    // Sparse array: pop returns the last non-empty element.
    let src = r#"
var t = []
t.(2) = "c"
var n = t.len()
var p = t.pop()
return toString(n) + ":" + toString(p) + ":" + toString(t.len()) + ":" + toString(t.(2) == nil)
"#;
    assert_eq!(eval_str(src), "1:c:0:true");

    // push appends after the array length (highest index + 1).
    let src = r#"
var t = []
t.(2) = "c"
t.push("d")
return t.(2) + t.(3)
"#;
    assert_eq!(eval_str(src), "cd");

    // Tables are reference types.
    let src = r#"
var a = [1]
var b = a
b.(0) = 9
return toString(a.(0))
"#;
    assert_eq!(eval_str(src), "9");

    // Nested table access.
    let src = r#"
var t = [ [1, 2], [a = [b = 3]] ]
return toString(t.(1).a.b) + toString(t.(0).(1))
"#;
    assert_eq!(eval_str(src), "32");
}

#[test]
fn table_invalid_keys() {
    rt_err("var t = [1]\nreturn t.(nil)", ErrorKind::TypeError);
    rt_err("var t = [1]\nt.(true) = 1", ErrorKind::TypeError);
    rt_err("var t = []\nt.([1]) = 1", ErrorKind::TypeError);
    rt_err("var t = []\nreturn t.(0 / 0)", ErrorKind::ValueError);
    rt_err("var t = [1]\nreturn t.(1 / 0)", ErrorKind::ValueError);
}

#[test]
fn member_access_on_non_tables() {
    rt_err("var n = 1\nreturn n.foo", ErrorKind::TypeError);
    rt_err("var s = \"a\"\nreturn s.foo", ErrorKind::TypeError);
    rt_err("var b = true\nreturn b.foo", ErrorKind::TypeError);
    rt_err("var n = 1\nn.foo = 2", ErrorKind::TypeError);
    rt_err("var n = 1\nreturn n.(0)", ErrorKind::TypeError);
}

#[test]
fn string_and_number_methods() {
    let src = r#"
return " AbC ".trim().lower() + ":" + "abc".upper() + ":" + "abc".len().toString() + ":" + toString("abcdef".contains("cd")) + ":" + toString("abc".contains("x"))
"#;
    assert_eq!(eval_str(src), "abc:ABC:3:true:false");
    // UTF-8 character count.
    assert_eq!(eval_str("return \"éé\".len().toString()"), "2");

    let src = r#"
return 42.toString() + ":" + (2.7).floor().toString() + ":" + (2.1).ceil().toString() + ":" + (0 - 5).abs().toString()
"#;
    assert_eq!(eval_str(src), "42:2:3:5");
}

#[test]
fn builtin_print_formatting() {
    let lines = printed(
        "print(1, \"a\", true)\nprint()\nprint(nil)\nprint(1.0, 2.5, -0.0)\nprint(\"x\" + \"y\")",
    );
    assert_eq!(lines, vec!["1 a true", "", "nil", "1 2.5 0", "xy"]);
    // print returns nil.
    assert_eq!(eval_str("var r = print(\"x\")\nreturn r == nil"), "true");
}

#[test]
fn builtin_conversions_len_error_pairs() {
    assert_eq!(eval_str("return toString(toNumber(\"42\") + 1)"), "43");
    assert_eq!(eval_str("return toNumber(\"abc\") == nil"), "true");
    assert_eq!(eval_str("return toNumber(true) + toNumber(false)"), "1");
    assert_eq!(eval_str("return toString(12.5)"), "12.5");
    assert_eq!(eval_str("return toString(true) + toString(nil)"), "truenil");
    assert_eq!(eval_str("return toString(len(\"abc\")) + toString(len([1, 2, 3]))"), "33");

    let e = rt_err("error(\"boom\")", ErrorKind::RuntimeError);
    assert!(e.message.contains("boom"), "message: {}", e.message);
    let e = rt_err("error(42)", ErrorKind::RuntimeError);
    assert!(e.message.contains("42"), "message: {}", e.message);
    rt_err("return pairs([1])", ErrorKind::ValueError);
    rt_err("return len(5)", ErrorKind::TypeError);
    rt_err("return typeof()", ErrorKind::TypeError);
    rt_err("var x = 1\nreturn x.len()", ErrorKind::TypeError);
}

#[test]
fn top_level_return_and_implicit_nil() {
    assert_eq!(eval_str("return 42"), "42");
    assert_eq!(eval_str("return \"a\" + \"b\""), "ab");
    assert_eq!(eval_str("var x = 1"), "nil");
    assert_eq!(eval_str(""), "nil");
    assert_eq!(eval_str("return"), "nil");
    assert_eq!(eval_str("return [1, 2]").starts_with('<'), true); // Table representation
}

// ----------------------------------------------------------------------
// temp(read, write)
// ----------------------------------------------------------------------

#[test]
fn temp_local_read_and_write_quotas() {
    let src = r#"
temp(2, 1) var a = "A"
var first = a
var second = a
a = "B"
return first + second + a
"#;
        // `a = "B"` consumes the write quota; the last read (`a`) errors if write is 0 afterwards.
    // Here read 2 -> 0 and write 1 -> 0, so the final `a` must raise TempExpiredError.
    let e = run_err(src);
    assert_eq!(e.kind, ErrorKind::TempExpiredError, "error: {}", e);

    let src = r#"
temp(2, 1) var a = "A"
var first = a
var second = a
a = "B"
return first + second
"#;
    assert_eq!(eval_str(src), "AA");
}

#[test]
fn temp_read_expiry() {
    let src = r#"
temp(1, 0) var a = "A"
var x = a
return a
"#;
    let e = run_err(src);
    assert_eq!(e.kind, ErrorKind::TempExpiredError);
    assert_eq!(e.line, Some(4), "line: {:?}", e.line);
}

#[test]
fn temp_write_expiry() {
    let src = r#"
temp(1, 1) var a = 0
a = 1
a = 2
return a
"#;
    let e = run_err(src);
    assert_eq!(e.kind, ErrorKind::TempExpiredError);
    assert_eq!(e.line, Some(4));
}

#[test]
fn temp_left_reports_remaining_quota() {
    assert_eq!(
        eval_str(
            "temp(2, 1) var a = 0\nvar x = a\nvar L = temp.left(a)\nreturn toString(L.read) + \":\" + toString(L.write)"
        ),
        "1:1"
    );
    assert_eq!(
        eval_str("temp(_, _) var a = 0\nvar L = temp.left(a)\nreturn toString(L.read) + \":\" + toString(L.write)"),
        "nil:nil"
    );
    // temp.left does not consume quota.
    assert_eq!(
        eval_str("temp(1, 1) var a = 7\ntemp.left(a)\ntemp.left(a).read\nreturn a"),
        "7"
    );
    // Multiple temp.left calls report the same value.
    assert_eq!(
        eval_str("temp(2, 0) val a = 1\nvar L1 = temp.left(a)\nvar L2 = temp.left(a)\nreturn toString(L1.read) + toString(L2.read)"),
        "22"
    );
}

#[test]
fn temp_lock_set_add() {
    // lock -> (0, 0)
    assert_eq!(
        eval_str("temp(2, 3) var a = 1\ntemp.lock(a)\nvar L = temp.left(a)\nreturn toString(L.read) + \":\" + toString(L.write)"),
        "0:0"
    );
    // set -> resets quotas and revives an exhausted variable.
    let src = r#"
temp(1, 0) var a = 5
temp.lock(a)
temp.set(a, 2, 1)
a = 7
var x = a
var L = temp.left(a)
return toString(x) + ":" + toString(L.read) + ":" + toString(L.write)
"#;
    assert_eq!(eval_str(src), "7:1:0");

    // add -> adds/subtracts with a lower bound of 0; `_` leaves that side unchanged.
    let src = r#"
temp(2, 1) var a = 0
temp.add(a, 1, 2)
var L1 = temp.left(a)
temp.add(a, -10, -10)
var L2 = temp.left(a)
temp.add(a, _, 5)
var L3 = temp.left(a)
return toString(L1.read) + ":" + toString(L1.write) + "|" + toString(L2.read) + ":" + toString(L2.write) + "|" + toString(L3.read) + ":" + toString(L3.write)
"#;
    assert_eq!(eval_str(src), "3:3|0:0|0:5");

    // On an unlimited side, add leaves it unlimited.
    let src = r#"
temp(_, 2) var a = 0
temp.add(a, 5, 1)
var L = temp.left(a)
return toString(L.read) + ":" + toString(L.write)
"#;
    assert_eq!(eval_str(src), "nil:3");
}

#[test]
fn temp_val_cannot_be_written() {
    rt_err("temp(1, 0) val a = \"A\"\na = \"B\"\nreturn a", ErrorKind::MutabilityError);
    rt_err("temp(1, 0) val a = \"A\"\na++\nreturn a", ErrorKind::MutabilityError);
    // Granting write quota via set is also forbidden.
    rt_err(
        "temp(1, 0) val a = \"A\"\ntemp.set(a, 1, 1)",
        ErrorKind::MutabilityError,
    );
    // Increasing write quota via add is forbidden; decreasing it is allowed.
    rt_err(
        "temp(1, 0) val a = \"A\"\ntemp.add(a, 0, 1)",
        ErrorKind::MutabilityError,
    );
    assert_eq!(
        eval_str("temp(1, 0) val a = \"A\"\ntemp.add(a, 2, 0)\nvar L = temp.left(a)\nreturn toString(L.read) + \":\" + toString(L.write)"),
        "3:0"
    );
}

#[test]
fn temp_compound_assignment_and_update_cost() {
    // `n += 5` consumes one read + one write.
    let src = r#"
temp(5, 1) var n = 10
n += 5
return toString(n) + ":" + toString(temp.left(n).read) + ":" + toString(temp.left(n).write)
"#;
    assert_eq!(eval_str(src), "15:3:0");

    // `n++` consumes one read + one write.
    let src = r#"
temp(2, 2) var n = 1
n++
return toString(n) + ":" + toString(temp.left(n).read) + ":" + toString(temp.left(n).write)
"#;
    assert_eq!(eval_str(src), "2:0:1");

    // If write quota is exhausted, `n++` raises TempExpiredError.
    let src = r#"
temp(5, 0) var n = 1
n++
return n
"#;
    let e = run_err(src);
    assert_eq!(e.kind, ErrorKind::TempExpiredError);
}

#[test]
fn temp_global_read_write_and_helpers() {
    let src = r#"
temp(2, 1) public var g = "G"
var x = g
g = "H"
var y = x + g
var L = temp.left(g)
return y + ":" + toString(L.read) + ":" + toString(L.write)
"#;
    assert_eq!(eval_str(src), "GH:0:0");

    let src = r#"
temp(1, 0) global var g: String = "x"
temp.set(g, 3, 2)
temp.add(g, -1, -1)
var L = temp.left(g)
return toString(L.read) + ":" + toString(L.write)
"#;
    assert_eq!(eval_str(src), "2:1");

    let src = r#"
temp(1, 0) global var g = 1
temp.lock(g)
var L = temp.left(g)
return toString(L.read) + ":" + toString(L.write)
"#;
    assert_eq!(eval_str(src), "0:0");
}

#[test]
fn temp_errors_are_catchable() {
    let src = r#"
temp(1, 0) var a = 1
var x = a
try {
    var y = a
} catch err {
    return err.kind + ":" + typeof(err.message)
}
return "not caught"
"#;
    assert_eq!(eval_str(src), "TempExpiredError:String");

    let src = r#"
temp(_, 0) var a = 1
try {
    a = 2
} catch err {
    return err.kind
}
return "not caught"
"#;
    assert_eq!(eval_str(src), "TempExpiredError");
}

#[test]
fn temp_reset_alias_of_set() {
    // `temp.reset` revives an exhausted variable and restores both quotas.
    let src = r#"
temp(1, 0) var a = 0
var x = a
try { var y = a } catch e { }
temp.reset(a, 2, 1)
a = 5
var z = a
var z2 = a
var L = temp.left(a)
return toString(z) + toString(z2) + ":" + toString(L.read) + ":" + toString(L.write)
"#;
    assert_eq!(eval_str(src), "55:0:0");

    // `_` leaves a side unlimited.
    let src = r#"
temp(0, 0) var a = 0
temp.reset(a, _, 1)
a = 4
var L = temp.left(a)
return toString(a) + ":" + toString(L.read) + ":" + toString(L.write)
"#;
    assert_eq!(eval_str(src), "4:nil:0");

    // Granting write quota to a val temp is still a MutabilityError.
    rt_err(
        "temp(1, 0) val a = \"A\"\ntemp.reset(a, 1, 1)",
        ErrorKind::MutabilityError,
    );

    // Quotas must be `_` or integer literals.
    let e = run_err("temp(1, 0) var a = 1\ntemp.reset(a, 2)");
    assert_eq!(e.kind, ErrorKind::TempError);
    let e = run_err("temp(1, 0) var a = 1\ntemp.reset(a, \"x\", 1)");
    assert_eq!(e.kind, ErrorKind::TempError);

    // Non-temp targets are rejected.
    rt_err("var x = 1\ntemp.reset(x, 1, 1)", ErrorKind::TempError);
}

#[test]
fn temp_non_temp_target_is_temp_error() {
    rt_err("var x = 1\ntemp.left(x)", ErrorKind::TempError);
    rt_err("val x = 1\ntemp.lock(x)", ErrorKind::TempError);
    rt_err("temp.left(absent)", ErrorKind::TempError);
    rt_err("temp.set(1, 1, 1)", ErrorKind::TempError);
}

#[test]
fn temp_in_nested_scope_and_shadowing() {
    // Shadowing in an inner scope does not affect the outer temp.
    let src = r#"
temp(1, 1) var t = "outer"
if true {
    var t = "inner"
    print(t)
}
return t
"#;
    assert_eq!(eval_str(src), "outer");
    assert_eq!(printed(src), vec!["inner"]);

    // A temp inside a loop restarts each iteration (local slot).
    let src = r#"
var total = 0
for i = 0, i < 3, i++ {
    temp(1, 1) var t = 10
    total += t
}
return total
"#;
    assert_eq!(eval_str(src), "30");
}

// ----------------------------------------------------------------------
// max_steps / step counter
// ----------------------------------------------------------------------

#[test]
fn max_steps_stops_infinite_loop() {
    let src = "var i = 0\nwhile true { i++ }";
    let (res, _host, stack_len) = run_with_steps(src, Some(200));
    let err = match res {
        Ok(v) => panic!("expected step limit error, but succeeded: {:?}", v),
        Err(e) => e,
    };
    assert_eq!(err.kind, ErrorKind::RuntimeError);
    assert!(err.message.contains("step limit"), "message: {}", err.message);
    assert!(err.message.contains("200"), "message: {}", err.message);
    assert_eq!(stack_len, 0, "stack must be empty after an error");
}

#[test]
fn max_steps_allows_finite_program() {
    let (res, _host, stack_len) = run_with_steps("var x = 1 + 2\nreturn x", Some(1000));
    match res {
        Ok(v) => assert_eq!(v.as_number(), Some(3.0)),
        other => panic!("unexpected result: {:?}", other),
    }
    assert_eq!(stack_len, 0);
}

#[test]
fn steps_counter_tracks_executed_opcodes() {
    let host = RecordingHost::new();
    let proto = lull_core::compile("var x = 1\nreturn x", "test.lull").unwrap();
    let mut vm = lull_core::Vm::new(host, None);
    let v = vm.run_proto(proto).unwrap();
    assert_eq!(v.to_display_string(), "1");
    assert!(vm.steps() > 0);
    assert_eq!(vm.stack_len(), 0);
}

// ----------------------------------------------------------------------
// Disassembly (library level)
// ----------------------------------------------------------------------

#[test]
fn disasm_contains_expected_fields() {
    let text = lull_core::disasm("var x = 1 + 2\nprint(x)\n", "test.lull").unwrap();
    assert!(text.contains("CONST"), "disasm:\n{}", text);
    assert!(text.contains("ADD"), "disasm:\n{}", text);
    assert!(text.contains("CALL"), "disasm:\n{}", text);
    // Every line after the header starts with a 4-digit sequential opcode index.
    let mut lines = text.lines();
    assert!(lines.next().unwrap_or("").starts_with("=="));
    for (i, line) in lines.enumerate() {
        let expected = format!("{:04}  ", i);
        assert!(
            line.starts_with(&expected),
            "line {} must start with the index: {:?}",
            i,
            line
        );
    }
    // Line:column info is present.
    assert!(text.contains("; 1:9"), "disasm:\n{}", text);
    assert!(text.contains("; 2:1"), "disasm:\n{}", text);
}

// ----------------------------------------------------------------------
// Turbo-pass semantics: `%`, NaN / -0, EMPTY, try/catch cleanup,
// superinstructions and caches
// ----------------------------------------------------------------------

#[test]
fn modulo_operator_matches_float_truncation_in_script() {
    let src = "\
var a = (-7) % 3
var b = 7 % (-3)
var c = (-7) % (-3)
var d = 5.5 % 2
var n1 = 7 % 0
var n2 = 0 / 0
var inf = 2 / 0
var z = (-6) % 3
if a == -1 and b == 1 and c == -1 and d == 1.5 and n1 != n1 and n2 != n2 and inf > 1000000 and z == 0 and (1 / z) < 0 and (1 / (6 % 3)) > 0 {
    return \"ok\"
}
return \"bad\"";
    assert_eq!(eval_str(src), "ok");
}

#[test]
fn negative_infinity_survives_computed_division_and_modulo() {
    let src = "\
var z = (-6) % 3
var neginf = 1 / z
var div = (-2) / 0
var m = neginf % 2
var flipped = neginf / -1
if typeof(z) != \"Number\" or not (z == 0) or not ((1 / z) < 0) {
    return \"zero-sign\"
}
if typeof(neginf) != \"Number\" or not (neginf < 0) or not (neginf == div) {
    return \"neg-inf\"
}
if neginf == nil or not (neginf == neginf) or not (neginf != nil) {
    return \"alias\"
}
if m == m then { return \"mod-nan\" }
if not (flipped > 0) then { return \"flip\" }
return \"ok\"";
    assert_eq!(eval_str(src), "ok");
}

#[test]
fn nan_and_negative_zero_are_never_spoofed_by_computed_values() {
    let src = "\
var nan = 0 / 0
var neg = (-6) % 3
var typ = typeof(nan)
var is_nil = nan == nil
var is_neg = nan == -999
if nan == nan {
    return \"nan-eq\"
}
if typ != \"Number\" or is_nil or is_neg {
    return \"spoofed\"
}
if not (neg == 0) or not ((1 / neg) < 0) {
    return \"sign\"
}
return \"ok\"";
    assert_eq!(eval_str(src), "ok");
}

#[test]
fn empty_array_holes_never_leak_to_script() {
    let src = r#"
var t = [10, 20, 30]
var removed = t.remove(1)
var hole = t.(1)
var missing = t.(42)
var k = "absent"
var none = t.(k)
var keys = 0
for key, value in pairs(t) { keys = keys + 1 }
var hole_type = typeof(t.(1))
var none_type = typeof(t.(k))
t.(k) = 42
t.(k) = nil
var after = t.hasKey(k)
t.(0) = nil
return toString(removed) + ":" + toString(hole) + ":" + hole_type + ":" + typeof(missing) + ":" + none_type + ":" + toString(keys) + ":" + toString(t.len()) + ":" + toString(after) + ":" + toString(t.(0))
"#;
    assert_eq!(eval_str(src), "20:nil:nil:nil:nil:2:1:false:nil");
}

#[test]
fn try_catch_and_returns_release_heap_values_without_leaks() {
    let src = r#"
var caught = 0
for i = 0, i < 100, i++ {
    try {
        var s = "s" + toString(i)
        var tbl = [s, [i], name = s]
        var f = { return tbl.(0) + "!" }
        error("boom " + f())
    } catch e {
        caught = caught + 1
    }
}
function g(n) {
    try {
        var t = [n, [n + 1]]
        if n > 0 { error("x" + toString(n)) }
        return t.(0)
    } catch e {
        return -1
    }
}
var total = 0
for i = 0, i < 50, i++ { total = total + g(i) }
return toString(caught) + ":" + toString(total)
"#;
    // g(0) = 0, g(1..49) each -1 => -49
    assert_eq!(eval_str(src), "100:-49");
}

#[test]
fn and_or_leave_exactly_one_value_and_keep_short_circuit() {
    let src = r#"
var x = 1
var a = x == 1 and x < 2
var b = x == 2 or x == 1
var c = false and true
var d = true or false
var e = nil or "fallback"
var f = "left" and "right"
if x == 1 and x < 2 { a = a } else { a = false }
if x == 2 or x == 1 { b = b } else { b = false }
var calls = 0
var side = { calls = calls + 1; return true }
var short_and = false and side()
var short_or = true or side()
var after = 7
return toString(a) + ":" + toString(b) + ":" + toString(c) + ":" + toString(d) + ":" + e + ":" + f + ":" + toString(short_and) + ":" + toString(short_or) + ":" + toString(calls) + ":" + toString(after) + ":" + toString(x)
"#;
    assert_eq!(
        eval_str(src),
        "true:true:false:true:fallback:right:false:true:0:7:1"
    );
}

#[test]
fn and_or_in_loop_with_local_var_keeps_stack_depth_stable() {
    // Regression for the `stress_check.lull` shape: local `var`s inside a
    // loop whose `if` condition uses `and`/`or` plus a closure call. Before
    // the compiler `Pop` fix, the truthy/falsy fallthrough left the left
    // operand on the stack and every iteration grew the stack, shifting
    // locals and eventually failing with `invalid local slot`.
    let src = r#"
var Counter = class {
    public var n: Number = 1
    public function bump(): Number { self.n = self.n + 1; return self.n }
}
var obj = Counter()
var acc = 0
var bumps = 0
var hits = 0
var falses = 0
for i = 0, i < 100, i++ {
    var a = 28 + i
    var b = 0
    if a >= 30 and b == 0 {
        b = obj.bump()
        bumps = bumps + 1
    }
    var c = b == 0 or a >= 30
    if c { hits = hits + 1 }
    var d = b > 0 and a > 0
    if not d { falses = falses + 1 }
    acc = acc + b
}
return toString(acc) + ":" + toString(obj.n) + ":" + toString(bumps) + ":" + toString(hits) + ":" + toString(falses)
"#;
    // i=0,1: a=28,29 -> no bump; i=2..99: bump 98 times (b=2..99).
    // acc = sum(2..99) = 4949, obj.n = 99, hits = 100, falses = 2.
    assert_eq!(eval_str(src), "4949:99:98:100:2");
}

#[test]
fn local_const_chain_over_three_steps_falls_back_cleanly() {
    // More than three `(op, const)` steps must split into a 3-step chain
    // plus normal codegen without indexing out of the 3-slot metadata.
    let src = r#"
var x: Number = 2
var a = x * 2 + 3 - 4 + 5
var b = x + 1 + 2 + 3 + 4 + 5
var c = x % 100 + 1 - 2 * 3 / 4
return toString(a) + ":" + toString(b) + ":" + toString(c)
"#;
    // a = ((2*2+3-4)+5) = 8; b = 2+1+2+3+4+5 = 17;
    // c = (2 % 100) + 1 - (2 * 3 / 4) = 2 + 1 - 1.5 = 1.5
    assert_eq!(eval_str(src), "8:17:1.5");
}

#[test]
fn local_const_chain_matches_left_fold_and_falls_back() {
    let src = r#"
var x: Number = 10
var a = x * 3 + 7 % 97
var b = x + 1 + 2
var c = x % 4 - 1
var d = x / 4 * 2
var e = x - 1 - 2 - 3 - 4
var f = x % 0
var q = x / 0
if f != f and q > 1000000 {
    return toString(a) + "," + toString(b) + "," + toString(c) + "," + toString(d) + "," + toString(e)
}
return "nan-inf"
"#;
    assert_eq!(eval_str(src), "37,13,1,5,0");
}

#[test]
fn local_const_chain_type_errors_are_catchable_and_clean() {
    let src = r#"
var t = [1]
var kind = ""
try { var y = t + 1 + 2 } catch e { kind = e.kind }
var s = "a"
try { var z = s * 2 + 1 } catch e { kind = kind + ":" + e.kind }
return kind
"#;
    assert_eq!(eval_str(src), "TypeError:TypeError");
    rt_err("var s = \"a\"\nreturn s + 1 + 2", ErrorKind::TypeError);
    rt_err("var s = \"a\"\nreturn s * 2 + 1", ErrorKind::TypeError);
}

#[test]
fn set_local_checked_rejects_wrong_type_without_mutating() {
    let src = r#"
var n: Number = 1
var bad = "x"
var kind = ""
try { n = bad } catch e { kind = e.kind }
var after_error = n
n = 2
return toString(after_error) + ":" + toString(n) + ":" + kind
"#;
    assert_eq!(eval_str(src), "1:2:TypeError");
    rt_err("var n: Number = 1\nvar bad = true\nn = bad\nreturn n", ErrorKind::TypeError);
}

#[test]
fn cmp_jump_ret_handles_typed_params_and_folded_return() {
    let src = r#"
function choose(n: Number): Number {
    if n > 0 { return n }
    return -n
}
var total = 0
for i = -3, i <= 3, i++ { total = total + choose(i) }
return toString(choose(7)) + ":" + toString(total)
"#;
    assert_eq!(eval_str(src), "7:12");
    // Typed argument mismatch is still rejected.
    let bad = "function choose(n: Number): Number {\n    if n > 0 { return n }\n    return -n\n}\nreturn choose(\"x\")";
    let e = run_err(bad);
    assert_kind(&e, ErrorKind::TypeError, bad);
    // Parameter checks carry the function declaration's line, not (0, 0).
    assert_eq!(e.line, Some(1), "error line: {:?} ({})", e.line, e);
    assert_eq!(e.file.as_deref(), Some("test.lull"), "error file");
}

#[test]
fn loop_back_edge_superinstructions_respect_step_budget() {
    let inc = "var s = 0\nfor i = 0, i < 100000, i++ { s = s + i }\nreturn s";
    let (res, _host, stack_len) = run_with_steps(inc, Some(30));
    let err = res.expect_err("expected step limit on INC_LOCAL_JUMP loop");
    assert_eq!(err.kind, ErrorKind::RuntimeError);
    assert!(err.message.contains("step limit"), "message: {}", err.message);
    assert_eq!(stack_len, 0, "stack must be empty after step limit");

    let dec = "var s = 0\nfor i = 100000, i > 0, i-- { s = s + i }\nreturn s";
    let (res, _host, stack_len) = run_with_steps(dec, Some(30));
    let err = res.expect_err("expected step limit on DEC_LOCAL_JUMP loop");
    assert_eq!(err.kind, ErrorKind::RuntimeError);
    assert!(err.message.contains("step limit"), "message: {}", err.message);
    assert_eq!(stack_len, 0, "stack must be empty after step limit");

    assert_eq!(eval_str("var s = 0\nfor i = 0, i < 10, i++ { s = s + i }\nreturn s"), "45");
    assert_eq!(eval_str("var s = 0\nfor i = 10, i > 0, i-- { s = s + i }\nreturn s"), "55");
}

#[test]
fn call_global_arg_covers_native_closure_const_and_errors() {
    let src = r#"
function dbl(n: Number): Number { return n * 2 }
var x = 5
var a = dbl(x + 1)
var b = toString(x * 3)
var c = dbl(x)
var total = 0
for i = 0, i < 5, i++ { total = total + dbl(i) }
return toString(a) + ":" + b + ":" + toString(c) + ":" + toString(total)
"#;
    assert_eq!(eval_str(src), "12:15:10:20");

    let e = run_err("return nope(1)");
    assert_kind(&e, ErrorKind::RuntimeError, "return nope(1)");
    assert!(e.message.contains("undefined"), "message: {}", e.message);

    let e = run_err("global var g = 5\nreturn g(1)");
    assert_kind(&e, ErrorKind::TypeError, "global var g = 5\nreturn g(1)");
}

#[test]
fn set_index_locals_string_numeric_and_captured_fallbacks() {
    let src = r#"
var t = []
var key: String = "alpha"
var idx: Number = 0
var captured = 0
var bump = { captured = captured + 1; return "dyn" + toString(captured) }
t.(key) = 10
t.(idx) = 20
t.(bump()) = 30
t.(1 + 1) = 40
t.(key) = t.(key) + 1
var missing = t.("nope")
return toString(t.alpha) + ":" + toString(t.(0)) + ":" + toString(t.dyn1) + ":" + toString(t.(2)) + ":" + typeof(missing) + ":" + toString(captured)
"#;
    assert_eq!(eval_str(src), "11:20:30:40:nil:1");

    // Captured object and key skip the fused opcode and use the generic path.
    let captured = r#"
var t = []
var k = "a"
var setter = { k = "b"; t.(k) = 7; return 0 }
setter()
var getter = { return t.(k) }
var outer_set = 0
var bump = { k = "c"; return 0 }
bump()
t.(k) = 9
return toString(getter()) + ":" + toString(t.(k)) + ":" + toString(outer_set)
"#;
    // setter writes "b"=7, bump changes key to "c", outer writes "c"=9.
    assert_eq!(eval_str(captured), "9:9:0");

    // Error paths: non-table receiver and invalid key type.
    rt_err("var n = 5\nvar k = \"a\"\nn.(k) = 1", ErrorKind::TypeError);
    rt_err("var t = []\nvar k = true\nt.(k) = 1", ErrorKind::TypeError);
}

// ----------------------------------------------------------------------
// String interpolation
// ----------------------------------------------------------------------

#[test]
fn interpolation_renders_values_like_to_string() {
    let src = r#"
var score = 42
var name = "lull"
var t = [1]
return "score: {score}, name: {name}, sum: {1 + 2}, ok: {true}, nope: {false}, nothing: {nil}, table: {t}"
"#;
    assert_eq!(
        eval_str(src),
        "score: 42, name: lull, sum: 3, ok: true, nope: false, nothing: nil, table: <Table>"
    );

    assert_eq!(
        eval_str(r#"var x = 1.5
return "{x}|{toString(x)}|{2 == 2}|{0 - 7}""#),
        "1.5|1.5|true|-7"
    );
    assert_eq!(eval_str("return typeof(\"x{1}\")"), "String");
    assert_eq!(eval_str("return \"\".upper() + \"{4}\".upper()"), "4");
}

#[test]
fn interpolation_escaped_braces_and_nested_forms() {
    assert_eq!(
        eval_str(r#"return "a \{b\} {1 + 2}""#),
        "a {b} 3"
    );
    assert_eq!(eval_str(r#"return "\{x\}""#), "{x}");
    assert_eq!(
        eval_str(r#"
var x = "b"
var t = [name = "n"]
var z = [name = "z"]
return "outer: {"inner {x}"} / {t.name} / {z.name}"
"#),
        "outer: inner b / n / z"
    );
    assert_eq!(
        eval_str("var a = 1\nvar b = 2\nreturn \"{(a < b) ? \"yes\" : \"no\"} {a + b * 3}\""),
        "yes 7"
    );
}

#[test]
fn interpolation_in_functions_closures_and_evaluation_order() {
    let src = r#"
var prefix = ">>"
function greet(name) {
    var n = 2
    return "{prefix} hi {name}! n={n} n2={n * n}"
}
var count = 0
var bump = { count = count + 1; return count }
return greet("lull") + " | " + "{bump()}-{bump()}-{count}"
"#;
    assert_eq!(
        eval_str(src),
        ">> hi lull! n=2 n2=4 | 1-2-2"
    );

    let captured = r#"
function make(tag) {
    var inner = 5
    return { return "{tag}:{inner}" }
}
var f = make("x")
return f() + ":" + typeof(f)
"#;
    assert_eq!(eval_str(captured), "x:5:Function");

    // Errors inside interpolated expressions propagate normally.
    rt_err("return \"v={(1 + \"a\")}\"", ErrorKind::TypeError);
    let e = run_err("return \"{(nil + 1)}\"");
    assert_kind(&e, ErrorKind::TypeError, "return \"{(nil + 1)}\"");

    // The interpolated expression is single-line; a newline is a syntax error.
    let e = run_err("var x = 1\nreturn \"a {x +\n1} b\"");
    assert_kind(&e, ErrorKind::SyntaxError, "newline in interpolation");

    // Escaped braces next to an interpolation.
    assert_eq!(eval_str(r#"return "\{\{ {1 + 1} \}\}""#), "{{ 2 }}");
}

#[test]
fn interpolation_emits_to_string_opcode() {
    let text = lull_core::disasm("var x = 1\nprint(\"v={x}\")", "test.lull").unwrap();
    assert!(text.contains("TO_STRING"), "disasm:\n{}", text);
    assert!(text.contains("ADD"), "disasm:\n{}", text);
}

#[test]
fn disasm_jump_targets_are_valid_indices() {
    let src = r#"
var i = 0
while i < 3 {
    i++
}
if i == 3 { print("three") } else { print("other") }
switch i {
    case 3 { print("a") }
    default { print("b") }
}
"#;
    let proto = lull_core::compile(src, "test.lull").unwrap();
    let len = proto.chunk.code.len();
    let text = lull_core::disasm(src, "test.lull").unwrap();
    assert!(text.contains("JUMP"), "disasm:\n{}", text);
    // All jump operands must be within `code.len()` (inclusive).
    for (ip, op) in proto.chunk.code.iter().enumerate() {
        let target = match op {
            lull_core::OpCode::Jump(t)
            | lull_core::OpCode::JumpIfFalse(t)
            | lull_core::OpCode::JumpIfFalseKeep(t)
            | lull_core::OpCode::JumpIfTrueKeep(t)
            | lull_core::OpCode::IterNext(t)
            | lull_core::OpCode::PushTry(t) => Some(*t as usize),
            _ => None,
        };
        if let Some(t) = target {
            assert!(t <= len, "ip {} jump target {} > code.len() {}", ip, t, len);
            assert_ne!(t as u32, u32::MAX, "ip {} unpatched jump", ip);
        }
    }
}
