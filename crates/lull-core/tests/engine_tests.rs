//! Faz 1 `engine::check` ve `temp_check` testleri.

use lull_core::error::ErrorKind;
use lull_core::{check, parse_program, temp_check};

fn ok(src: &str) {
    if let Err(e) = check(src, "test.lull") {
        panic!("check basarili olmaliydi, hata: {}\nkaynak:\n{}", e, src);
    }
}

fn err(src: &str) -> lull_core::LullError {
    match check(src, "test.lull") {
        Ok(()) => panic!("check hata vermeliydi:\n{}", src),
        Err(e) => e,
    }
}

fn temp_err(src: &str) {
    let e = err(src);
    assert_eq!(
        e.kind,
        ErrorKind::TempError,
        "TempError bekleniyordu, bulunan: {} (kaynak: {:?})",
        e,
        src
    );
}

// ----------------------------------------------------------------------
// Örnek dosyalar
// ----------------------------------------------------------------------

#[test]
fn examples_pass_check() {
    let main_src = include_str!("../../../examples/main.lull");
    let math_src = include_str!("../../../examples/math_util.lull");
    if let Err(e) = check(main_src, "examples/main.lull") {
        panic!("examples/main.lull check basarisiz: {}", e);
    }
    if let Err(e) = check(math_src, "examples/math_util.lull") {
        panic!("examples/math_util.lull check basarisiz: {}", e);
    }
}

#[test]
fn parse_program_exposes_ast() {
    let prog = parse_program("temp(1, 1) var t = 0\ntemp.left(t)", "test.lull").unwrap();
    assert_eq!(prog.items.len(), 2);
    assert!(temp_check(&prog).is_ok());
}

// ----------------------------------------------------------------------
// lex + parse hatalarının check üzerinden geçişi
// ----------------------------------------------------------------------

#[test]
fn check_propagates_lex_and_parse_errors() {
    assert_eq!(err("var x = veri.0").kind, ErrorKind::SyntaxError);
    assert_eq!(err("var s = \"kapanmadi").kind, ErrorKind::SyntaxError);
    assert_eq!(err("0 =! 0").kind, ErrorKind::SyntaxError);
    assert_eq!(err("for x in y { }").kind, ErrorKind::SyntaxError);
    assert_eq!(err("temp(1, 1) val x = 0").kind, ErrorKind::SyntaxError);
    assert_eq!(err("[1, 2, ad: 3]").kind, ErrorKind::SyntaxError);
    let e = err("var a = 1\nvar b = veri[0]");
    assert_eq!(e.line, Some(2));
}

// ----------------------------------------------------------------------
// Pozitif temp kullanımları
// ----------------------------------------------------------------------

#[test]
fn temp_ops_on_declared_temp_ok() {
    ok("temp(2, 1) var anahtar: String = \"ABC\"\nprint(temp.left(anahtar).read)");
    ok("temp(2, 1) var anahtar = \"ABC\"\ntemp.lock(anahtar)");
    ok("temp(2, 1) var anahtar = \"ABC\"\ntemp.set(anahtar, 2, 1)");
    ok("temp(2, 1) var anahtar = \"ABC\"\ntemp.add(anahtar, -1, 2)");
    ok("temp(_, _) var a = 0\ntemp.add(a, 1, _)");
    ok("temp(1, 0) val sabit = 1\ntemp.left(sabit)");
    ok("temp(1, 1) public var g = 1\ntemp.left(g)");
    ok("temp(1, 1) private var p = 1\ntemp.left(p)");
    ok("temp(1, 1) global var gl = 1\ntemp.left(gl)");
    ok("temp(1, 1) var t = 0\nvar r = temp.left(t).read\nprint(r)");
}

#[test]
fn temp_visible_from_nested_scopes() {
    // Blok, döngü, switch case, try gövdesi, closure ve class metodu dıştaki temp'i görür.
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
    // Blok içindeki gölgeleme blok bitince dıştaki temp'e döner.
    ok("temp(1, 1) var t = 0\nif true {\n var t = 1\n print(t)\n}\ntemp.left(t)");
    // Aynı kapsamda yeniden temp bildirimi.
    ok("var t = 0\ntemp(1, 1) var t = 1\ntemp.left(t)");
}

#[test]
fn temp_declaration_is_sequential() {
    // Bildirimden önce kullanım kapsamda görünmez.
    temp_err("temp.left(t)\ntemp(1, 1) var t = 0");
}

#[test]
fn empty_program_check_ok() {
    ok("");
    ok("# yorum\n#[[ blok\n]]\n");
    ok(";;;");
}

#[test]
fn examples_math_util_and_main_temp_ok() {
    // main.lull tek basina (import çözmeden) check edilebilir.
    let main_src = include_str!("../../../examples/main.lull");
    ok(main_src);
}

// ----------------------------------------------------------------------
// Negatif temp kontrolleri
// ----------------------------------------------------------------------

#[test]
fn temp_op_on_non_temp_var_is_temp_error() {
    let e = err("var normalVar = 1\ntemp.left(normalVar)");
    assert_eq!(e.kind, ErrorKind::TempError);
    assert_eq!(e.line, Some(2));
    assert!(e.message.contains("normalVar"), "mesaj: {}", e.message);

    temp_err("var normalVar = 1\ntemp.lock(normalVar)");
    temp_err("var normalVar = 1\ntemp.set(normalVar, 1, 1)");
    temp_err("var normalVar = 1\ntemp.add(normalVar, 1, 1)");
    temp_err("val sabit = 1\ntemp.left(sabit)");
    temp_err("function f(param) { temp.left(param) }");
}

#[test]
fn temp_op_on_undeclared_ident_is_temp_error() {
    temp_err("temp.left(yok)");
    temp_err("temp.lock(yok)");
    temp_err("temp.set(yok, 1, 1)");
    temp_err("temp.add(yok, 1, 1)");
    temp_err("var t = 0\ntemp.left(hicBildirilmemis)");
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
    // for döngü değişkeni dışarıda yoktur.
    temp_err("for i = 0, i < 1, i++ { }\ntemp.left(i)");
    // switch case içindeki local dışarıda yoktur.
    temp_err("switch x { case 1 { temp(1, 1) var t = 1 } }\ntemp.left(t)");
    // class alanı temp değildir.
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
    // `print(temp.left(normalVar))` da yakalanmalı.
    temp_err("var normalVar = 1\nprint(temp.left(normalVar).read)");
    // İç içe ifadelerde.
    temp_err("var normalVar = 1\nvar x = 1 + temp.left(normalVar).read");
    temp_err("var normalVar = 1\nif temp.left(normalVar).read > 0 { }");
    // Table / class içinde.
    temp_err("var normalVar = 1\nvar t = [temp.left(normalVar).read]");
    temp_err("var normalVar = 1\nvar C = class { public var v = temp.left(normalVar).read }");
}
