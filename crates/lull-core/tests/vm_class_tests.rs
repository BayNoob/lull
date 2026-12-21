//! Faz 3 `class` / `Instance` VM testleri.

mod common;

use common::*;
use lull_core::error::ErrorKind;

fn assert_kind(err: &lull_core::LullError, kind: ErrorKind, src: &str) {
    assert_eq!(
        err.kind, kind,
        "beklenen {:?}, bulunan: {} (kaynak: {:?})",
        kind, err, src
    );
}

const OYUNCU: &str = r#"
var Oyuncu = class {
    public var ad: String = "Isimsiz"
    private var can: Number = 100

    public function init(ad: String, can: Number) {
        self.ad = ad
        self.can = can
    }

    public function hasarAl(m: Number) {
        self.can = self.can - m
        if self.can < 0 { self.can = 0 }
    }

    public function canOku(): Number {
        return self.can
    }
}
"#;

#[test]
fn class_basic_construction_init_and_methods() {
    let src = format!(
        "{}\nvar p = Oyuncu(\"Ali\", 100)\np.hasarAl(30)\nreturn p.ad + \":\" + toString(p.canOku())",
        OYUNCU
    );
    let (v, _) = run_ok(&src);
    assert_eq!(v.to_display_string(), "Ali:70");
}

#[test]
fn class_field_defaults_used_when_no_init() {
    let src = "\
var Kutu = class {
    public var deger: Number = 7
    public function oku(): Number { return self.deger }
}
var k = Kutu()
return k.deger + k.oku()";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "14");
}

#[test]
fn class_instances_have_independent_fields() {
    let src = "\
var Sayac = class {
    public var n: Number = 0
    public function artir() { self.n = self.n + 1 }
}
var a = Sayac()
var b = Sayac()
a.artir()
a.artir()
b.artir()
return toString(a.n) + \":\" + toString(b.n)";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "2:1");
}

#[test]
fn class_init_assigning_nil_to_typed_field_is_type_error() {
    let src = "\
var K = class {
    public var a: Number = 1
    public function init(x) { self.a = x }
}
try {
    var k = K(nil)
} catch e {
    return e.kind
}
return \"yok\"";
    // init'e açık nil verilirse tipli alana atama TypeError üretir (varsayılan
    // değer yalnızca argüman hiç verilmediğinde kullanılır).
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "TypeError");
}

#[test]
fn class_private_field_outside_is_access_error_catchable() {
    let src = format!(
        "{}\nvar p = Oyuncu(\"A\", 10)\ntry {{ var x = p.can }} catch e {{ return e.kind }}\nreturn \"yok\"",
        OYUNCU
    );
    let (v, _) = run_ok(&src);
    assert_eq!(v.to_display_string(), "AccessError");
}

#[test]
fn class_private_field_write_outside_is_access_error() {
    let src = format!(
        "{}\nvar p = Oyuncu(\"A\", 10)\ntry {{ p.can = 5 }} catch e {{ return e.kind }}\nreturn \"yok\"",
        OYUNCU
    );
    let (v, _) = run_ok(&src);
    assert_eq!(v.to_display_string(), "AccessError");
}

#[test]
fn class_private_method_outside_is_access_error() {
    let src = "\
var Gizli = class {
    private function sir() { return 42 }
    public function acik() { return self.sir() }
}
var g = Gizli()
var ic = g.acik()
try {
    var dis = g.sir
} catch e {
    return toString(ic) + \":\" + e.kind
}
return \"yok\"";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "42:AccessError");
}

#[test]
fn class_method_calling_other_method_via_self() {
    let src = "\
var H = class {
    public function bir(): Number { return 5 }
    public function iki(): Number { return self.bir() * 2 }
}
var h = H()
return h.iki()";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "10");
}

#[test]
fn class_val_field_write_is_mutability_error_catchable() {
    let src = "\
var Sabit = class {
    public val x: Number = 3
    public var y: Number = 4
}
var s = Sabit()
s.y = 8
try {
    s.x = 9
} catch e {
    return toString(s.x) + \":\" + toString(s.y) + \":\" + e.kind
}
return \"yok\"";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "3:8:MutabilityError");
}

#[test]
fn class_typed_field_wrong_assignment_is_type_error() {
    let src = "\
var T = class {
    public var ad: String = \"a\"
}
var t = T()
t.ad = \"b\"
try {
    t.ad = 5
} catch e {
    return t.ad + \":\" + e.kind
}
return \"yok\"";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "b:TypeError");
}

#[test]
fn class_typed_field_wrong_initializer_is_type_error() {
    let src = "\
var T = class {
    public var ad: String = 5
}
var t = T()";
    let e = run_err(src);
    assert_kind(&e, ErrorKind::TypeError, src);
}

#[test]
fn class_method_reference_bound_to_receiver() {
    let src = "\
var Sayac = class {
    public var n: Number = 10
    public function ekle(x: Number): Number {
        self.n = self.n + x
        return self.n
    }
}
var a = Sayac()
var b = Sayac()
var m = a.ekle
var r1 = m(5)
var r2 = m(2)
return toString(r1) + \":\" + toString(r2) + \":\" + toString(a.n) + \":\" + toString(b.n)";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "15:17:17:10");
}

#[test]
fn class_method_passed_as_argument() {
    let src = "\
var C = class {
    public var k: Number = 3
    public function carp(x: Number): Number { return self.k * x }
}
function uygula(f, x) { return f(x) }
var c = C()
return uygula(c.carp, 9)";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "27");
}

#[test]
fn class_typeof_class_and_instance_and_to_string() {
    let src = "\
var C = class {
    public var x: Number = 1
}
var c = C()
return typeof(C) + \":\" + typeof(c) + \":\" + toString(C) + \":\" + toString(c)";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "Class:Instance:<Class>:<Instance>");
}

#[test]
fn class_member_unknown_is_runtime_error() {
    let src = "\
var C = class {
    public var x: Number = 1
}
var c = C()
try {
    var y = c.yok
} catch e {
    return e.kind
}
return \"yok\"";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "RuntimeError");
}

#[test]
fn class_without_init_rejects_arguments() {
    let src = "\
var C = class {
    public var x: Number = 1
}
var c = C(5)";
    let e = run_err(src);
    assert_kind(&e, ErrorKind::RuntimeError, src);
}

#[test]
fn class_init_arity_mismatch_is_runtime_error() {
    // SPEC init argüman sayısı için hata türünü sabitlemez; VM ctor çağrısında
    // `init` arity uyuşmazlığını RuntimeError olarak raporlar.
    let src = "\
var C = class {
    public var x: Number = 0
    public function init(a, b) { self.x = a + b }
}
var c = C(1)";
    let e = run_err(src);
    assert_kind(&e, ErrorKind::RuntimeError, src);
    assert!(e.message.contains("init"), "mesaj: {}", e.message);
}

#[test]
fn class_field_initializer_can_use_self_previous_field() {
    let src = "\
var P = class {
    public var a: Number = 2
    public var b: Number = self.a + 1
    public function init() { self.b = self.b * 10 }
}
var p = P()
return toString(p.a) + \":\" + toString(p.b)";
    // a=2, b=3 (alan sirasi), init sonrasi b=30
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "2:30");
}

#[test]
fn class_method_accesses_outer_captured_local() {
    let src = "\
var carpan = 4
var C = class {
    public var x: Number = 5
    public function carp(): Number { return self.x * carpan }
}
var c = C()
return c.carp()";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "20");
}

#[test]
fn class_with_temp_call_consumes_read_quota() {
    let src = "\
temp(1, 0) val Boss = class {
    public var x: Number = 1
}
var b = Boss()
try {
    var c = Boss()
} catch e {
    return toString(b.x) + \":\" + e.kind
}
return \"yok\"";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "1:TempExpiredError");
}

#[test]
fn class_instance_in_table_and_closure_no_stack_leak() {
    let src = "\
var C = class {
    public var n: Number = 0
    public function artir(): Number { self.n = self.n + 1; return self.n }
}
var liste = [C(), C(), C()]
var toplam = 0
for k, v in pairs(liste) {
    toplam = toplam + v.artir()
}
var f = { return liste.(0).artir() }
return toplam + f()";
    // her instance 1 kez artir -> 3; sonra liste[0] tekrar -> 2 toplam 5
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "5");
}
