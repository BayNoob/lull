//! Phase 3 `class` / `Instance` VM tests.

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

const PLAYER: &str = r#"
var Player = class {
    public var name: String = "Anonymous"
    private var health: Number = 100

    public function init(name: String, health: Number) {
        self.name = name
        self.health = health
    }

    public function takeDamage(m: Number) {
        self.health = self.health - m
        if self.health < 0 { self.health = 0 }
    }

    public function getHealth(): Number {
        return self.health
    }
}
"#;

#[test]
fn class_basic_construction_init_and_methods() {
    let src = format!(
        "{}\nvar p = Player(\"Ali\", 100)\np.takeDamage(30)\nreturn p.name + \":\" + toString(p.getHealth())",
        PLAYER
    );
    let (v, _) = run_ok(&src);
    assert_eq!(v.to_display_string(), "Ali:70");
}

#[test]
fn class_field_defaults_used_when_no_init() {
    let src = "\
var Box = class {
    public var value: Number = 7
    public function read(): Number { return self.value }
}
var k = Box()
return k.value + k.read()";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "14");
}

#[test]
fn class_instances_have_independent_fields() {
    let src = "\
var Counter = class {
    public var n: Number = 0
    public function increment() { self.n = self.n + 1 }
}
var a = Counter()
var b = Counter()
a.increment()
a.increment()
b.increment()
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
return \"missing\"";
    // Passing an explicit nil to init causes a TypeError when assigning to the typed field
    // (the default value is only used when the argument is omitted entirely).
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "TypeError");
}

#[test]
fn class_private_field_outside_is_access_error_catchable() {
    let src = format!(
        "{}\nvar p = Player(\"A\", 10)\ntry {{ var x = p.health }} catch e {{ return e.kind }}\nreturn \"missing\"",
        PLAYER
    );
    let (v, _) = run_ok(&src);
    assert_eq!(v.to_display_string(), "AccessError");
}

#[test]
fn class_private_field_write_outside_is_access_error() {
    let src = format!(
        "{}\nvar p = Player(\"A\", 10)\ntry {{ p.health = 5 }} catch e {{ return e.kind }}\nreturn \"missing\"",
        PLAYER
    );
    let (v, _) = run_ok(&src);
    assert_eq!(v.to_display_string(), "AccessError");
}

#[test]
fn class_private_method_outside_is_access_error() {
    let src = "\
var Secret = class {
    private function hidden() { return 42 }
    public function reveal() { return self.hidden() }
}
var g = Secret()
var inner = g.reveal()
try {
    var outer = g.hidden
} catch e {
    return toString(inner) + \":\" + e.kind
}
return \"missing\"";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "42:AccessError");
}

#[test]
fn class_method_calling_other_method_via_self() {
    let src = "\
var H = class {
    public function one(): Number { return 5 }
    public function two(): Number { return self.one() * 2 }
}
var h = H()
return h.two()";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "10");
}

#[test]
fn class_val_field_write_is_mutability_error_catchable() {
    let src = "\
var Fixed = class {
    public val x: Number = 3
    public var y: Number = 4
}
var s = Fixed()
s.y = 8
try {
    s.x = 9
} catch e {
    return toString(s.x) + \":\" + toString(s.y) + \":\" + e.kind
}
return \"missing\"";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "3:8:MutabilityError");
}

#[test]
fn class_typed_field_wrong_assignment_is_type_error() {
    let src = "\
var T = class {
    public var name: String = \"a\"
}
var t = T()
t.name = \"b\"
try {
    t.name = 5
} catch e {
    return t.name + \":\" + e.kind
}
return \"missing\"";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "b:TypeError");
}

#[test]
fn class_typed_field_wrong_initializer_is_type_error() {
    let src = "\
var T = class {
    public var name: String = 5
}
var t = T()";
    let e = run_err(src);
    assert_kind(&e, ErrorKind::TypeError, src);
}

#[test]
fn class_method_reference_bound_to_receiver() {
    let src = "\
var Counter = class {
    public var n: Number = 10
    public function add(x: Number): Number {
        self.n = self.n + x
        return self.n
    }
}
var a = Counter()
var b = Counter()
var m = a.add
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
    public function multiply(x: Number): Number { return self.k * x }
}
function apply(f, x) { return f(x) }
var c = C()
return apply(c.multiply, 9)";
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
    var y = c.missing
} catch e {
    return e.kind
}
return \"missing\"";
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
    // SPEC does not fix the error kind for init argument count; the VM reports
    // `init` arity mismatch as a RuntimeError on ctor call.
    let src = "\
var C = class {
    public var x: Number = 0
    public function init(a, b) { self.x = a + b }
}
var c = C(1)";
    let e = run_err(src);
    assert_kind(&e, ErrorKind::RuntimeError, src);
    assert!(e.message.contains("init"), "message: {}", e.message);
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
    // a=2, b=3 (field order), after init b=30
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "2:30");
}

#[test]
fn class_method_accesses_outer_captured_local() {
    let src = "\
var factor = 4
var C = class {
    public var x: Number = 5
    public function multiply(): Number { return self.x * factor }
}
var c = C()
return c.multiply()";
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
return \"missing\"";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "1:TempExpiredError");
}

#[test]
fn member_cache_handles_polymorphic_class_switching() {
    let src = r#"
var A = class {
    public var value: Number = 1
    public function compute(n: Number): Number { return n + self.value }
}
var B = class {
    public var value: Number = 100
    public function compute(n: Number): Number { return n * 2 + self.value }
}
var a = A()
var b = B()
var total = 0
for i = 0, i < 50, i++ {
    total = total + a.compute(i) + b.compute(i)
}
return total
"#;
    // sum_{i=0..49} (i+1) + (2i+100) = 1275 + 7450 = 8725
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "8725");
}

#[test]
fn member_cache_keeps_field_visibility_per_class() {
    let src = r#"
var Pub = class {
    public var x: Number = 1
}
var Priv = class {
    private var x: Number = 2
}
var p = Pub()
var q = Priv()
var errors = 0
for i = 0, i < 10, i++ {
    var a = p.x
    try { var b = q.x } catch e { errors = errors + 1 }
    var c = p.x
}
return toString(p.x) + ":" + toString(errors)
"#;
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "1:10");
}

#[test]
fn member_cache_handles_same_field_name_with_different_val_and_types() {
    let src = r#"
var Mutable = class {
    public var slot: Number = 1
}
var Frozen = class {
    public val slot: String = "f"
}
var m = Mutable()
var f = Frozen()
var k = ""
for i = 0, i < 5, i++ {
    m.slot = i
    var a = m.slot
    var b = f.slot
    try { f.slot = "g" } catch e { k = e.kind }
}
return toString(m.slot) + ":" + f.slot + ":" + k
"#;
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "4:f:MutabilityError");
}

#[test]
fn class_instance_in_table_and_closure_no_stack_leak() {
    let src = "\
var C = class {
    public var n: Number = 0
    public function increment(): Number { self.n = self.n + 1; return self.n }
}
var list = [C(), C(), C()]
var total = 0
for k, v in pairs(list) {
    total = total + v.increment()
}
var f = { return list.(0).increment() }
return total + f()";
    // Each instance increments once -> 3; then list[0] again -> 2, total 5
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "5");
}

// ----------------------------------------------------------------------
// User-defined classes as type annotations (Step 1.1)
// ----------------------------------------------------------------------

const FIGHTERS: &str = r#"
var Fighter = class {
    public var name: String = "?"
    public function init(n: String) { self.name = n }
    public function power(): Number { return 10 }
}

var Mage = class {
    public var name: String = "?"
    public function init(n: String) { self.name = n }
}

function describe(x: Fighter): String {
    return x.name
}

function makeFighter(): Fighter {
    return Fighter("Kara")
}

function roundTrip(x: Fighter): Fighter {
    return x
}
"#;

#[test]
fn class_type_annotation_accepts_instances() {
    let src = format!(
        "{}\nvar f: Fighter = Fighter(\"A\")\nf = Fighter(\"B\")\nvar g = roundTrip(f)\nreturn describe(g) + \":\" + makeFighter().name + \":\" + toString(g.power())",
        FIGHTERS
    );
    let (v, _) = run_ok(&src);
    assert_eq!(v.to_display_string(), "B:Kara:10");
}

#[test]
fn class_type_annotation_wrong_class_is_type_error() {
    let src = format!(
        "{}\ntry {{ describe(Mage(\"B\")) }} catch e {{ return e.kind + \":\" + e.message }}\nreturn \"missing\"",
        FIGHTERS
    );
    let (v, _) = run_ok(&src);
    assert_eq!(
        v.to_display_string(),
        "TypeError:type mismatch: expected Fighter, found: Mage"
    );

    // Variable declaration and reassignment are checked too.
    let src = format!(
        "{}\nvar x: Fighter = Fighter(\"A\")\ntry {{ x = Mage(\"B\") }} catch e {{ return e.message }}\nreturn \"missing\"",
        FIGHTERS
    );
    let (v, _) = run_ok(&src);
    assert_eq!(
        v.to_display_string(),
        "type mismatch: expected Fighter, found: Mage"
    );

    let src = format!(
        "{}\nvar x: Fighter = Mage(\"B\")\nreturn x.name",
        FIGHTERS
    );
    let e = run_err(&src);
    assert_kind(&e, ErrorKind::TypeError, &src);
    assert!(
        e.message.contains("expected Fighter, found: Mage"),
        "message: {}",
        e.message
    );
}

#[test]
fn class_type_annotation_non_instance_is_type_error() {
    let src = format!(
        "{}\ntry {{ describe(5) }} catch e {{ return e.message }}\nreturn \"missing\"",
        FIGHTERS
    );
    let (v, _) = run_ok(&src);
    assert_eq!(
        v.to_display_string(),
        "type mismatch: expected Fighter, found: Number"
    );

    let src = format!(
        "{}\ntry {{ describe(\"text\") }} catch e {{ return e.message }}\nreturn \"missing\"",
        FIGHTERS
    );
    let (v, _) = run_ok(&src);
    assert_eq!(
        v.to_display_string(),
        "type mismatch: expected Fighter, found: String"
    );
}

#[test]
fn class_type_annotation_return_and_field_are_checked() {
    let src = r#"
var Fighter = class {
    public var name: String = "?"
    public function init(n: String) { self.name = n }
}
var Mage = class {
    public var name: String = "?"
    public function init(n: String) { self.name = n }
}
function badFighter(): Fighter {
    return Mage("B")
}
function badScalar(): Fighter {
    return 7
}
var Squad = class {
    public var lead: Fighter = Fighter("A")
}
"#;
    let bad_field = format!(
        "{}\nvar s = Squad()\ntry {{ s.lead = Mage(\"B\") }} catch e {{ return e.message }}\nreturn \"missing\"",
        src
    );
    let (v, _) = run_ok(&bad_field);
    assert_eq!(
        v.to_display_string(),
        "type mismatch: expected Fighter, found: Mage"
    );

    let bad_return = format!(
        "{}\ntry {{ badFighter() }} catch e {{ return e.message }}\nreturn \"missing\"",
        src
    );
    let (v, _) = run_ok(&bad_return);
    assert_eq!(
        v.to_display_string(),
        "type mismatch: expected Fighter, found: Mage"
    );

    let bad_scalar_ret = format!(
        "{}\ntry {{ badScalar() }} catch e {{ return e.message }}\nreturn \"missing\"",
        src
    );
    let (v, _) = run_ok(&bad_scalar_ret);
    assert_eq!(
        v.to_display_string(),
        "type mismatch: expected Fighter, found: Number"
    );
}

#[test]
fn class_type_annotation_errors_report_line_and_file() {
    const UNITS: &str = "\
var UnitA = class {
    public var n: Number = 0
    public function init(v: Number) { self.n = v }
}
var UnitB = class {
    public var n: Number = 0
    public function init(v: Number) { self.n = v }
}
function readVault(v: UnitA): Number {
    return v.n
}
function badRet(): UnitA {
    return 5
}
";
    // Parameter check: wrong class and primitive both point at the function
    // declaration (line 9).
    for call in ["return readVault(UnitB(1))", "return readVault(123)"] {
        let src = format!("{}{}", UNITS, call);
        let e = run_err(&src);
        assert_kind(&e, ErrorKind::TypeError, &src);
        assert_eq!(e.line, Some(9), "param error line for {call}: {e}");
        assert_eq!(e.file.as_deref(), Some("test.lull"), "param file");
    }

    // Return check points at the `return` statement (line 13).
    let src = format!("{}return badRet()", UNITS);
    let e = run_err(&src);
    assert_kind(&e, ErrorKind::TypeError, &src);
    assert_eq!(e.line, Some(13), "return error line: {e}");
    assert_eq!(e.file.as_deref(), Some("test.lull"), "return file");

    // Declaration and reassignment checks point at their own statements
    // (lines 15 and 16).
    let src = format!("{}var x: UnitA = UnitB(1)\nreturn x.n", UNITS);
    let e = run_err(&src);
    assert_kind(&e, ErrorKind::TypeError, &src);
    assert_eq!(e.line, Some(15), "declaration error line: {e}");
    assert_eq!(e.file.as_deref(), Some("test.lull"), "declaration file");

    let src = format!(
        "{}var x: UnitA = UnitA(1)\nx = UnitB(2)\nreturn x.n",
        UNITS
    );
    let e = run_err(&src);
    assert_kind(&e, ErrorKind::TypeError, &src);
    assert_eq!(e.line, Some(16), "assignment error line: {e}");
    assert_eq!(e.file.as_deref(), Some("test.lull"), "assignment file");
}

#[test]
fn class_type_annotation_unknown_name_is_type_error_at_runtime() {
    let e = run_err("var x: Ghost = 1\nreturn x");
    assert_kind(&e, ErrorKind::TypeError, "var x: Ghost = 1\nreturn x");
    assert!(
        e.message.contains("expected Ghost, found: Number"),
        "message: {}",
        e.message
    );

    let src = "\
try { var x: Ghost = 1 } catch e { return e.kind + \":\" + e.message }
return \"missing\"";
    let (v, _) = run_ok(src);
    assert_eq!(
        v.to_display_string(),
        "TypeError:type mismatch: expected Ghost, found: Number"
    );
}

// ----------------------------------------------------------------------
// Default class member visibility is private (Step 1.2)
// ----------------------------------------------------------------------

#[test]
fn class_members_without_visibility_default_to_private() {
    let src = r#"
var Vault = class {
    var secret: Number = 7
    function reveal(): Number { return self.secret }
    public function peek(): Number { return self.reveal() }
}
var v = Vault()
var inner = v.peek()
var fErr = ""
var mErr = ""
try { var x = v.secret } catch e { fErr = e.kind }
try { var y = v.reveal() } catch e { mErr = e.kind }
return toString(inner) + ":" + fErr + ":" + mErr
"#;
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "7:AccessError:AccessError");

    // A default-private field is also not assignable from outside.
    let src = r#"
var Box = class {
    val n: Number = 1
}
var b = Box()
try { b.n = 2 } catch e { return e.kind }
return "missing""#;
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "AccessError");
}
