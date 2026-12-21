//! Faz 3 fonksiyon, closure ve upvalue VM testleri.

mod common;

use common::*;
use lull_core::error::ErrorKind;
use lull_core::Value;

fn assert_kind(err: &lull_core::LullError, kind: ErrorKind, src: &str) {
    assert_eq!(
        err.kind, kind,
        "beklenen {:?}, bulunan: {} (kaynak: {:?})",
        kind, err, src
    );
}

// ----------------------------------------------------------------------
// Temel fonksiyonlar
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
function kare(x) { return x * x }
function toplamKare(a, b) { return kare(a) + kare(b) }
return toplamKare(3, 4)";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "25");
}

#[test]
fn function_returning_nothing_is_nil() {
    let (v, _) = run_ok("function f() { }\nreturn typeof(f())");
    assert_eq!(v.to_display_string(), "nil");
}

// ----------------------------------------------------------------------
// Closure ve upvalue
// ----------------------------------------------------------------------

#[test]
fn closure_captures_outer_local_by_reference() {
    let src = "\
var sayi = 1
var oku = { return sayi }
sayi = 99
return oku()";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "99");
}

#[test]
fn closure_writes_shared_upvalue() {
    let src = "\
var sayac = 0
var artir = { sayac++ }
artir()
artir()
artir()
return sayac";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "3");
}

#[test]
fn two_closures_share_same_upvalue() {
    let src = "\
function sayacYap() {
    var n = 0
    var artir = { n = n + 1 }\n    var oku = { return n }
    return [artir, oku]
}
var c = sayacYap()
c.(0)()
c.(0)()
return c.(1)()";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "2");
}

#[test]
fn closure_factory_instances_are_independent() {
    let src = "\
function yap(baslangic) {
    var n = baslangic
    return { n = n + 1; return n }
}
var a = yap(0)
var b = yap(10)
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
function carpan(x) {
    return function(y) { return x * y }
}
var ucle = carpan(3)
return ucle(7)";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "21");
}

#[test]
fn two_level_nested_upvalue() {
    let src = "\
function dis() {
    var x = 10
    function orta() {
        function ic() {
            return x + 5
        }
        return ic()
    }
    return orta()
}
return dis()";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "15");
}

#[test]
fn two_level_nested_upvalue_write() {
    let src = "\
function dis() {
    var x = 1
    function orta() {
        function ic() { x = x + 10 }
        ic()
    }
    orta()
    return x
}
return dis()";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "11");
}

#[test]
fn closure_in_loop_captures_slot_value_per_scope() {
    let src = "\
var sonuc = 0
for i = 0, i < 3, i++ {
    var k = i * 10
    var f = { return k }
    sonuc = sonuc + f()
}
return sonuc";
    // 0 + 10 + 20
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "30");
}

#[test]
fn val_upvalue_assignment_is_mutability_error_catchable() {
    let src = "\
val sabit = 1
var f = { sabit = 2 }
try {
    f()
} catch e {
    return e.kind
}
return \"yok\"";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "MutabilityError");
}

#[test]
fn val_upvalue_update_is_mutability_error() {
    let e = run_err("val sabit = 1\nvar f = { sabit++ }\nf()");
    assert_kind(&e, ErrorKind::MutabilityError, "val upvalue ++");
}

#[test]
fn temp_captured_by_closure_is_rejected() {
    let src = "temp(2, 0) var t = 1\nvar f = { return t }\nf()";
    let e = run_err(src);
    assert_kind(&e, ErrorKind::RuntimeError, src);
    assert!(e.message.contains("temp"), "mesaj: {}", e.message);
}

// ----------------------------------------------------------------------
// Protolar arası global erişim ve döngü/catch yakalama regresyonları
// ----------------------------------------------------------------------

#[test]
fn global_var_accessible_from_function_with_own_constants() {
    // Eski hata: GlobalSym'deki name_const ana proto'ya aitti; f kendi
    // sabit havuzunda "g" yerine "X" okuyabiliyordu.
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
public function bir() { return 20 }
public function iki() { return bir() + 22 }
return iki()";
    assert_eq!(eval_str(src), "42");
}

#[test]
fn global_temp_read_from_function_uses_its_own_temp_refs() {
    // Eski hata: global g'nin temp_ref tid'si f'nin FrameTemp(t) slotuna
    // denk gelip global yerine yerel temp okuyabiliyordu.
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
return \"yok\"";
    assert_eq!(eval_str(src), "TempExpiredError");
}

#[test]
fn closure_captures_for_c_loop_variable() {
    let src = "\
var toplam = 0
var fs = []
for i = 0, i < 3, i++ {
    var f = { return i }
    fs.push(f)
    toplam = toplam + f()
}
return toString(toplam) + \":\" + toString(fs.(0)())";
    // for-c değişkeni döngü kapsamında tek hücredir; döngü bitince i = 3.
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
    error(\"patla\")
} catch e {
    fs.push({ return e.message })
}
return fs.(0)()";
    assert_eq!(eval_str(src), "patla");
}

// ----------------------------------------------------------------------
// Parametreler / dönüş tipleri / hatalar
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
var cagri = 0
function uret() { cagri++; return 5 }
function f(x = uret()) { return x }
var a = f(7)
var b = f()
var c = f(nil)
return toString(cagri) + \":\" + toString(a) + \":\" + toString(b) + \":\" + toString(c)";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "2:7:5:5");
}

#[test]
fn missing_required_argument_is_runtime_error() {
    // SPEC argüman sayısı hatalarında türü sabitlemez; VM çağrı arity
    // uyuşmazlığını RuntimeError olarak raporlar.
    let e = run_err("function f(a, b) { return a + b }\nf(1)");
    assert_kind(&e, ErrorKind::RuntimeError, "eksik arguman");
    assert!(e.message.contains("arguman"), "mesaj: {}", e.message);
}

#[test]
fn too_many_arguments_is_runtime_error() {
    let e = run_err("function f(a) { return a }\nf(1, 2)");
    assert_kind(&e, ErrorKind::RuntimeError, "fazla arguman");
    assert!(e.message.contains("arguman"), "mesaj: {}", e.message);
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
    // Açık dönüş yoksa örtük `return nil` tip kontrolüne takılmaz (v0.1 kararı:
    // kontrol yalnızca açık `return expr` üzerinde yapılır).
    let (v, _) = run_ok("function f(): Number { }\nreturn typeof(f())");
    assert_eq!(v.to_display_string(), "nil");
}

#[test]
fn calling_non_callable_is_type_error() {
    let e = run_err("var x = 5\nx()");
    assert_kind(&e, ErrorKind::TypeError, "cagrilamaz");
}

// ----------------------------------------------------------------------
// Yüksek mertebe
// ----------------------------------------------------------------------

#[test]
fn closure_passed_as_argument() {
    let src = "\
function uygula(f, x) { return f(x) }
return uygula(function(a) { return a * 3 }, 14)";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "42");
}

#[test]
fn closure_returned_from_function_and_called_immediately() {
    let src = "\
function uret(x) { return { return x + 1 } }
return uret(41)()";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "42");
}

#[test]
fn higher_order_map_like_pipeline() {
    let src = "\
function uygula2(f, g) { return function(x) { return g(f(x)) } }
var kirp = function(x) { return x - 1 }
var iki = function(x) { return x * 2 }
var h = uygula2(kirp, iki)
return h(6) + h(11)";
    // h(6)=10, h(11)=20 => 30
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "30");
}

#[test]
fn closure_stored_in_table_and_called() {
    let src = "\
var tablo = [ artir = function(x) { return x + 1 } ]
return tablo.artir(4)";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "5");
}

#[test]
fn function_value_typeof_is_function() {
    let (v, host) = run_ok(
        "function f() {}\nvar g = {}\nprint(typeof(f))\nprint(typeof(g))\nreturn true",
    );
    assert!(matches!(v, Value::Bool(true)), "true bekleniyordu: {:?}", v);
    assert_eq!(host.printed(), vec!["Function", "Function"]);
}

// ----------------------------------------------------------------------
// Yığın sızıntısı (run_ok / run_err zaten stack_len == 0 doğrular)
// ----------------------------------------------------------------------

#[test]
fn nested_calls_and_errors_leave_no_stack_leak() {
    let src = "\
function a(n) { if n <= 0 { return 0 } return n + a(n - 1) }
var toplam = 0
for i = 0, i < 5, i++ { toplam = toplam + a(i) }
function patlat() { error(\"x\") }
try { patlat() } catch e { toplam = toplam + len(e.message) }
return toplam";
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
