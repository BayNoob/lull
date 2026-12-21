//! Faz 2 akış kontrolü ve hata yakalama testleri: if, döngüler, switch,
//! try/catch, for-in ve yığın dengesi.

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
if x < 3 { out = "kucuk" } elseif x < 7 { out = "orta" } else { out = "buyuk" }
return out
"#;
    assert_eq!(eval_str(src), "orta");

    let src = r#"
var x = 1
var out = ""
if x < 3 { out = "kucuk" } elseif x < 7 { out = "orta" } else { out = "buyuk" }
return out
"#;
    assert_eq!(eval_str(src), "kucuk");

    let src = r#"
var x = 9
var out = ""
if x < 3 { out = "kucuk" } elseif x < 7 { out = "orta" } else { out = "buyuk" }
return out
"#;
    assert_eq!(eval_str(src), "buyuk");

    // `then` opsiyonel.
    assert_eq!(eval_str("var r = 0\nif true then { r = 1 }\nreturn r"), "1");
    // Yanlış koşulda blok çalışmaz, blok local'i sızmaz.
    assert_eq!(
        eval_str("var x = 1\nif false { var y = 2\n x = 9 }\nreturn x"),
        "1"
    );
    // İç içe if.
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
    // Koşulda truthiness: 0 truthy.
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

    // Hiç çalışmayan döngü.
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

    // continue en başa döner.
    let src = r#"
var i = 0
var toplam = 0
loop {
    i++
    if i > 5 { break }
    if i % 2 == 0 { continue }
    toplam += i
}
return toString(toplam) + ":" + toString(i)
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

    // continue sonrası da gecikme uygulanır.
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

    // 0 gecikme geçerlidir.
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
var sayac = 0
repeat {
    var icHedef = 3
    sayac++
} until sayac == icHedef
return sayac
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

    // continue ile until koşulu değerlendirilmeye devam eder.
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

    // Gövde üst düzey local'i continue sonrası da yaşar.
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

    // Henüz bildirilmemiş üst düzey local'e continue sonrası koşulda okuma
    // nil olarak görülür (stub) ve döngü devam eder.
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

    // İç içe repeat: iç continue/break yalnızca iç döngüyü etkiler.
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
# i == 1: try içinden continue (PopTry çalıştı)
# i == 2: error catch'e düştü; total = 5, until true
return toString(total) + ":" + toString(i)
"#;
    assert_eq!(eval_str(src), "5:2");

    // continue sonrası kalan try yakalayıcısı olmadığını doğrula:
    // i == 1'de try'dan continue edildikten sonra dışarıda oluşan hata
    // yakalanmamalı.
    let src = r#"
var i = 0
repeat {
    i++
    try {
        if i == 1 { continue }
    } catch e {
    }
    error("dis")
} until i >= 2
"#;
    let e = run_err(src);
    assert_eq!(e.kind, ErrorKind::RuntimeError);
}

// ----------------------------------------------------------------------
// for (C tarzı)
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
    // Döngü değişkeni dıştaki aynı adlı değişkeni gölgeler ve bitince eski değer döner.
    assert_eq!(
        eval_str("var s = 0\nvar i = \"dis\"\nfor i = 3, i > 0, i-- { s += i }\nreturn toString(s) + \":\" + i"),
        "6:dis"
    );
    // Tip belirtilmiş döngü değişkeni.
    assert_eq!(
        eval_str("var s = 0\nfor i: Number = 0, i < 3, i++ { s += i }\nreturn s"),
        "3"
    );
    rt_err("for i: Number = \"a\", i < 3, i++ { }", ErrorKind::TypeError);
    // Hiç dönmeyen döngü.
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

    // Döngü değişkeni dışarıda görünmez.
    let e = rt_err("for i = 0, i < 1, i++ { }\nreturn i", ErrorKind::RuntimeError);
    assert!(e.message.contains("tanimsiz"), "mesaj: {}", e.message);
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

    // break sonrası döngü değişkeni ve gövde local'leri tam bir kez pop edilir
    // (fazladan Pop dıştaki değişkenleri bozar);
    // dıştaki değişkenler bozulmaz.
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

    // continue adım ifadesini atlamaz.
    let src = r#"
var s = 0
for i = 0, i < 5, i++ {
    if i == 2 { continue }
    s += i
}
return s
"#;
    assert_eq!(eval_str(src), "8");

    // İç içe for: break yalnızca içteki döngüyü kırar.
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
var veri = ["a", "b", ad = "lull", "0" = "str", (-1) = "neg"]
var keys = ""
var vals = ""
for k, v in pairs(veri) do {
    keys += toString(k) + ","
    vals += v + ","
}
return keys + "|" + vals
"#;
    assert_eq!(eval_str(src), "0,1,ad,0,-1,|a,b,lull,str,neg,");
}

#[test]
fn for_in_snapshot_taken_at_entry() {
    // Döngü içinde eklenen elemanlar bu turda gezilmez.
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

    // Silinen anahtarlar yine de snapshot değeriyle ziyaret edilir.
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

    // Boş tablo hiç dönmez.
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

    // continue öncesi bildirilen gövde local'leri temizlenir.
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

    // Döngü değişkenleri dışarıda görünmez; dıştaki aynı adlı değişken korunur.
    let src = r#"
var k = "dis"
var v = "disv"
var s = 0
for k, v in pairs([5, 6]) { s += v }
return toString(s) + ":" + k + ":" + v
"#;
    assert_eq!(eval_str(src), "11:dis:disv");

    let e = rt_err("for k, v in pairs([1]) { }\nreturn k", ErrorKind::RuntimeError);
    assert!(e.message.contains("tanimsiz"), "mesaj: {}", e.message);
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
var skor = 12
switch {
    case skor == 1 { log += "1" }
    case skor > 5 { log += "5" }
    case skor > 10 { log += "10" }
    case skor > 20 { log += "20" }
    default { log += "d" }
}
return log
"#;
    assert_eq!(eval_str(src), "510");

    let src = r#"
var log = ""
var skor = 0
switch {
    case skor == 1 { log += "1" }
    case skor > 5 { log += "5" }
    default { log += "d" }
}
return log
"#;
    assert_eq!(eval_str(src), "d");

    // Eşleşme varsa default çalışmaz.
    let src = r#"
var log = ""
switch {
    case true { log += "a" }
    default { log += "d" }
}
return log
"#;
    assert_eq!(eval_str(src), "a");

    // Koşul modunda truthiness geçerlidir (0 truthy).
    let src = r#"
var log = ""
switch {
    case 0 { log += "sifir" }
    case nil { log += "nil" }
    case "" { log += "bos" }
}
return log
"#;
    assert_eq!(eval_str(src), "sifirbos");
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

    // Değer modunda string eşitliği.
    let src = r#"
var log = ""
switch "evet" {
    case "hayir" { log += "h" }
    case "evet" { log += "e" }
}
return log
"#;
    assert_eq!(eval_str(src), "e");

    // `case 3` kısayolu `==` eşitliğidir: farklı tipler hata değil, eşleşmeme
    // üretir (tip duyarlı eşitlik).
    let src = r#"
var log = "yok"
switch 3 {
    case "3" { log = "eslesti" }
}
return log
"#;
    assert_eq!(eval_str(src), "yok");

    // `case > expr` ise sayısal karşılaştırmadır; Number olmayan sağ taraf
    // TypeError üretir.
    rt_err("switch 3 { case > \"x\" { } }", ErrorKind::TypeError);
}

#[test]
fn switch_break_stops_only_the_switch() {
    let src = r#"
var out = ""
for i = 0, i < 3, i++ {
    switch i {
        case 1 { out += "bir" }
        case > 1 { out += "buyuk"; break }
    }
    out += ","
}
return out
"#;
    assert_eq!(eval_str(src), ",bir,buyuk,");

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

    // Blok local'leriyle birlikte break: yığın dengesi korunur.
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
            case 3 { out += "yok" }
        }
        out += "dis"
    }
    case 9 { out += "hayir" }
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

    // case içindeki for döngüsünde break/continue o döngüye gider.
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

    let e = rt_err("switch 1 { case 1 { var gizli = 1 } }\nreturn gizli", ErrorKind::RuntimeError);
    assert!(e.message.contains("tanimsiz"), "mesaj: {}", e.message);
}

// ----------------------------------------------------------------------
// try / catch
// ----------------------------------------------------------------------

#[test]
fn try_catch_basic_err_table() {
    let src = r#"
try {
    error("sorun cikti")
} catch err {
    return err.kind + ": " + err.message
}
return "yakalanmadi"
"#;
    assert_eq!(eval_str(src), "RuntimeError: sorun cikti");

    // try hatasız biterse catch çalışmaz.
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

    // err bir Table'dır ve typeof Table'dır.
    let src = r#"
try { error("x") } catch e { return typeof(e) + ":" + typeof(e.kind) + ":" + typeof(e.message) }
return "yok"
"#;
    assert_eq!(eval_str(src), "Table:String:String");

    // catch değişkeni kapsam dışında görünmez.
    let e = rt_err("try { } catch err { }\nreturn err", ErrorKind::RuntimeError);
    assert!(e.message.contains("tanimsiz"), "mesaj: {}", e.message);
}

#[test]
fn try_catch_all_error_kinds() {
    assert_eq!(
        eval_str("try { var x: Number = \"a\" } catch e { return e.kind }\nreturn \"yok\""),
        "TypeError"
    );
    assert_eq!(
        eval_str("val x = 1\ntry { x = 2 } catch e { return e.kind }\nreturn \"yok\""),
        "MutabilityError"
    );
    assert_eq!(
        eval_str("temp(1, 0) var t = 1\nvar a = t\ntry { var b = t } catch e { return e.kind }\nreturn \"yok\""),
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
    // Derleme zamanı TempError'ları çalışma zamanında yakalanamaz.
    let e = run_err("try { temp.left(1) } catch e { }");
    assert_eq!(e.kind, ErrorKind::TempError);
}

#[test]
fn try_catch_nested_and_breaking_out() {
    // İç try yakalar; dış try'a gerek kalmaz.
    let src = r#"
var out = ""
try {
    try {
        error("ic")
    } catch e {
        out += "ic:" + e.message
    }
    out += "|dis"
} catch e {
    out += "dis:" + e.message
}
return out
"#;
    assert_eq!(eval_str(src), "ic:ic|dis");

    // İç try yakalamazsa (catch içinde hata) dış yakalar.
    let src = r#"
try {
    try {
        error("ic")
    } catch e {
        error("catch-ici")
    }
} catch e2 {
    return e2.message
}
return "yok"
"#;
    assert_eq!(eval_str(src), "catch-ici");

    // Birden çok ardışık try birbirini etkilemez.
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
    // try içinde açılan local'ler ve yarım kalan ifade yığını temizlenir.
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
return out + ":son"
"#;
    assert_eq!(eval_str(src), "c:TypeError:son");

    // Hata catch'in içinde oluşursa da yığın dengede kalır.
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

    // catch'te return, try içindeki local'ler yığında kalmış olsa bile temizler.
    let src = r#"
try {
    var x = 1
    var y = 2
    error("dur")
} catch e {
    return e.message
}
return "yok"
"#;
    assert_eq!(eval_str(src), "dur");
}

#[test]
fn try_break_and_continue_inside_loop() {
    // try içinden break: yakalayıcı kapatılır, döngü kırılır.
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

    // try içinden continue: yakalayıcı kapatılır, sonraki hata yakalanmaz.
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

    // continue ile try'dan çıkıldıktan sonra oluşan hata catch'e düşmemeli.
    let src = r#"
var i = 0
while i < 2 {
    i++
    try {
        if i == 1 { continue }
    } catch e {
    }
    error("disari")
}
return "yok"
"#;
    let e = run_err(src);
    assert_eq!(e.kind, ErrorKind::RuntimeError);
    assert!(e.message.contains("disari"), "mesaj: {}", e.message);

    // while içindeki try içinden break sonrası dışarıdaki hata yakalanmaz.
    let src = r#"
while true {
    try {
        break
    } catch e {
    }
}
error("sonra")
"#;
    let e = run_err(src);
    assert_eq!(e.kind, ErrorKind::RuntimeError);
    assert!(e.message.contains("sonra"), "mesaj: {}", e.message);
}

#[test]
fn try_inside_loop_handlers_do_not_accumulate() {
    // Döngüde her turda PushTry/PopTry dengelenir; yüzlerce tur sonrası
    // hata hâlâ doğru yakalanır.
    let src = r#"
var caught = 0
for i = 0, i < 200, i++ {
    try {
        if i % 2 == 0 { error("cift") }
        caught++
    } catch e {
        caught += 10
    }
}
return caught
"#;
    // 100 çift tur: her biri +10 (catch); 100 tek tur: her biri +1.
    assert_eq!(eval_str(src), "1100");
}

#[test]
fn switch_inside_try_and_try_inside_switch() {
    // switch içindeki break, try'ı kapatmaz (try dıştadır).
    let src = r#"
var out = ""
try {
    switch 1 {
        case 1 { out += "a"; break }
        case 2 { out += "b" }
    }
    error("son")
} catch e {
    out += ":" + e.message
}
return out
"#;
    assert_eq!(eval_str(src), "a:son");

    // switch case içindeki try'dan break: switch'ten çıkar, try kapanır.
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
        out += "yok"
    }
    case 2 { out += "z" }
}
error("sonra")
"#;
    let e = run_err(src);
    assert_eq!(e.kind, ErrorKind::RuntimeError);
    assert!(e.message.contains("sonra"), "mesaj: {}", e.message);

    // switch case içindeki try'dan break sonrası aynı try'ın catch'i çalışmaz.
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
            out += "yok"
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
    // switch içindeki for döngüsünden break yalnızca döngüyü kırar,
    // sonraki case'ler değerlendirilmeye devam eder.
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
// Karma / entegrasyon benzeri
// ----------------------------------------------------------------------

#[test]
fn combined_program_with_all_constructs() {
    let src = r#"
var veri = ["ilk", "ikinci", ad = "lull", "0" = "string sifir"]
var log = ""

for k, v in pairs(veri) do {
    log += toString(k) + "=" + toString(v) + ";"
}

var toplam = 0
for i = 1, i <= 4, i++ {
    if i == 3 { continue }
    toplam += i
}
log += toString(toplam)

switch toplam {
    case 8 { log += "|sekiz" }
    case > 5 { log += "|buyuk" }
    default { log += "|d" }
}

var n = 0
repeat {
    n++
    if n == 2 { continue }
    log += "r"
} until n >= 3

try {
    error("bitti")
} catch e {
    log += "|" + e.kind
}

return log
"#;
    assert_eq!(
        eval_str(src),
        "0=ilk;1=ikinci;ad=lull;0=string sifir;7|buyukrr|RuntimeError"
    );
}
