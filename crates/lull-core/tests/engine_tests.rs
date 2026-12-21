//! Phase 1 `engine::check` and `temp_check` tests.

use lull_core::error::ErrorKind;
use lull_core::{check, parse_program, temp_check};

fn ok(src: &str) {
    if let Err(e) = check(src, "test.lull") {
        panic!("check should have succeeded, error: {}\nsource:\n{}", e, src);
    }
}

fn err(src: &str) -> lull_core::LullError {
    match check(src, "test.lull") {
        Ok(()) => panic!("check should have reported an error:\n{}", src),
        Err(e) => e,
    }
}

fn temp_err(src: &str) {
    let e = err(src);
    assert_eq!(
        e.kind,
        ErrorKind::TempError,
        "expected TempError, found: {} (source: {:?})",
        e,
        src
    );
}

// ----------------------------------------------------------------------
// Example files
// ----------------------------------------------------------------------

#[test]
fn examples_pass_check() {
    let main_src = include_str!("../../../examples/main.lull");
    let math_src = include_str!("../../../examples/math_util.lull");
    if let Err(e) = check(main_src, "examples/main.lull") {
        panic!("examples/main.lull check failed: {}", e);
    }
    if let Err(e) = check(math_src, "examples/math_util.lull") {
        panic!("examples/math_util.lull check failed: {}", e);
    }
}

#[test]
fn parse_program_exposes_ast() {
    let prog = parse_program("temp(1, 1) var t = 0\ntemp.left(t)", "test.lull").unwrap();
    assert_eq!(prog.items.len(), 2);
    assert!(temp_check(&prog).is_ok());
}

// ----------------------------------------------------------------------
// Passage of lex + parse errors through check
// ----------------------------------------------------------------------

#[test]
fn check_propagates_lex_and_parse_errors() {
    assert_eq!(err("var x = data.0").kind, ErrorKind::SyntaxError);
    assert_eq!(err("var s = \"unterminated").kind, ErrorKind::SyntaxError);
    assert_eq!(err("0 =! 0").kind, ErrorKind::SyntaxError);
    assert_eq!(err("for x in y { }").kind, ErrorKind::SyntaxError);
    assert_eq!(err("temp(1, 1) val x = 0").kind, ErrorKind::SyntaxError);
    assert_eq!(err("[1, 2, name: 3]").kind, ErrorKind::SyntaxError);
    let e = err("var a = 1\nvar b = data[0]");
    assert_eq!(e.line, Some(2));
}

// ----------------------------------------------------------------------
// Positive temp usages
// ----------------------------------------------------------------------

#[test]
fn temp_ops_on_declared_temp_ok() {
    ok("temp(2, 1) var key: String = \"ABC\"\nprint(temp.left(key).read)");
    ok("temp(2, 1) var key = \"ABC\"\ntemp.lock(key)");
    ok("temp(2, 1) var key = \"ABC\"\ntemp.set(key, 2, 1)");
    ok("temp(2, 1) var key = \"ABC\"\ntemp.add(key, -1, 2)");
    ok("temp(_, _) var a = 0\ntemp.add(a, 1, _)");
    ok("temp(1, 0) val constant = 1\ntemp.left(constant)");
    ok("temp(1, 1) public var g = 1\ntemp.left(g)");
    ok("temp(1, 1) private var p = 1\ntemp.left(p)");
    ok("temp(1, 1) global var gl = 1\ntemp.left(gl)");
    ok("temp(1, 1) var t = 0\nvar r = temp.left(t).read\nprint(r)");
}

#[test]
fn temp_visible_from_nested_scopes() {
    // Blocks, loops, switch cases, try bodies, closures and class methods see the outer temp.
    ok("temp(1, 1) var t = 0\nif true { temp.left(t) }");
    ok("temp(1, 1) var t = 0\nwhile false { temp.left(t) }");
    ok("temp(1, 1) var t = 0\nfor i = 0, i < 1, i++ { temp.left(t) }");
    ok("temp(1, 1) var t = 0\nfor k, v in pairs(x) { temp.left(t) }");
    ok("temp(1, 1) var t = 0\nswitch { case true { temp.left(t) } default { temp.lock(t) } }");
    ok("temp(1, 1) var t = 0\ntry { temp.left(t) } catch e { temp.lock(t) }");
    ok("temp(1, 1) var t = 0\nvar f = function() { return temp.left(t).read }");
    ok("temp(1, 1) var t = 0\nvar f = { return temp.add(t, 1, 1) }");
    ok("temp(1, 1) var t = 0\nfunction f() { temp.left(t) }");
    ok("temp(1, 1) var t = 0\nvar C = class { public function f() { temp.left(t) } }");
    ok("temp(1, 1) var t = 0\nvar C = class { public var v = temp.left(t).read }");
    ok("repeat { temp(1, 1) var x = 1 } until temp.left(x).read == 1");
    ok("repeat { temp(1, 1) var x = 1; temp.add(x, 1, 1) } until temp.left(x).read == 1");
}

#[test]
fn temp_inside_function_and_method_locals() {
    ok("function f() {\n temp(1, 1) var t = 0\n temp.set(t, 2, 3)\n return temp.left(t).read\n}");
    ok("var C = class {\n public function f() {\n  temp(2, 2) var x = 0\n  temp.lock(x)\n  temp.left(x)\n }\n}");
    ok("var f = function(a) {\n temp(1, 1) var x = a\n temp.add(x, 1, 0)\n}");
}

#[test]
fn redeclaration_and_shadow_restore() {
    // Shadowing inside a block returns to the outer temp once the block ends.
    ok("temp(1, 1) var t = 0\nif true {\n var t = 1\n print(t)\n}\ntemp.left(t)");
    // Redeclaring a temp in the same scope.
    ok("var t = 0\ntemp(1, 1) var t = 1\ntemp.left(t)");
}

#[test]
fn temp_declaration_is_sequential() {
    // Use before the declaration is not visible in scope.
    temp_err("temp.left(t)\ntemp(1, 1) var t = 0");
}

#[test]
fn empty_program_check_ok() {
    ok("");
    ok("# comment\n#[[ block\n]]\n");
    ok(";;;");
}

#[test]
fn examples_math_util_and_main_temp_ok() {
    // main.lull can be checked on its own (without resolving imports).
    let main_src = include_str!("../../../examples/main.lull");
    ok(main_src);
}

// ----------------------------------------------------------------------
// Negative temp checks
// ----------------------------------------------------------------------

#[test]
fn temp_op_on_non_temp_var_is_temp_error() {
    let e = err("var normalVar = 1\ntemp.left(normalVar)");
    assert_eq!(e.kind, ErrorKind::TempError);
    assert_eq!(e.line, Some(2));
    assert!(e.message.contains("normalVar"), "message: {}", e.message);

    temp_err("var normalVar = 1\ntemp.lock(normalVar)");
    temp_err("var normalVar = 1\ntemp.set(normalVar, 1, 1)");
    temp_err("var normalVar = 1\ntemp.add(normalVar, 1, 1)");
    temp_err("val constant = 1\ntemp.left(constant)");
    temp_err("function f(param) { temp.left(param) }");
}

#[test]
fn temp_op_on_undeclared_ident_is_temp_error() {
    temp_err("temp.left(missing)");
    temp_err("temp.lock(missing)");
    temp_err("temp.set(missing, 1, 1)");
    temp_err("temp.add(missing, 1, 1)");
    temp_err("var t = 0\ntemp.left(neverDeclared)");
}

#[test]
fn temp_shadowed_by_inner_non_temp_declaration() {
    temp_err("temp(1, 1) var t = 0\nif true {\n var t = 1\n temp.left(t)\n}");
    temp_err("temp(1, 1) var t = 0\nfunction f(t) { temp.left(t) }");
    temp_err("temp(1, 1) var t = 0\nvar f = function(t) { temp.lock(t) }");
    temp_err("temp(1, 1) var t = 0\nfor t = 0, t < 1, t++ { temp.left(t) }");
    temp_err("temp(1, 1) var t = 0\nfor k, v in pairs(tbl) { temp.left(k) }");
    temp_err("temp(1, 1) var t = 0\ntry { } catch t { temp.left(t) }");
    temp_err("temp(1, 1) var t = 0\nvar C = class { public function f(t) { temp.left(t) } }");
    temp_err("temp(1, 1) var t = 0\nvar f = function() { var t = 1; temp.left(t) }");
    temp_err("temp(1, 1) var t = 0\nwhile x { var t = 2; temp.set(t, 1, 1) }");
    temp_err("temp(1, 1) var t = 0\nswitch x { case 1 { var t = 2; temp.left(t) } }");
}

#[test]
fn temp_in_repeat_until_scope_expires_after_loop() {
    temp_err("repeat { temp(1, 1) var x = 1 } until x == 1\ntemp.left(x)");
    // The for loop variable does not exist outside.
    temp_err("for i = 0, i < 1, i++ { }\ntemp.left(i)");
    // The local inside a switch case does not exist outside.
    temp_err("switch x { case 1 { temp(1, 1) var t = 1 } }\ntemp.left(t)");
    // A class field is not a temp.
    temp_err("var C = class { public var x = 1 }\ntemp.left(x)");
}

#[test]
fn temp_error_positions_point_to_target() {
    let e = err("var a = 1\n\n  temp.left(a)");
    assert_eq!(e.kind, ErrorKind::TempError);
    assert_eq!(e.line, Some(3));
    assert_eq!(e.col, Some(13));
}

#[test]
fn temp_left_target_in_arg_lists() {
    // `print(temp.left(normalVar))` must be caught too.
    temp_err("var normalVar = 1\nprint(temp.left(normalVar).read)");
    // In nested expressions.
    temp_err("var normalVar = 1\nvar x = 1 + temp.left(normalVar).read");
    temp_err("var normalVar = 1\nif temp.left(normalVar).read > 0 { }");
    // Inside a table / class.
    temp_err("var normalVar = 1\nvar t = [temp.left(normalVar).read]");
    temp_err("var normalVar = 1\nvar C = class { public var v = temp.left(normalVar).read }");
}
