//! Faz 3 modül (`import`), standart kütüphane (`input`/`time`), `Engine`
//! gömme API'si ve `task` (izole VM + kanal) testleri.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use lull_core::error::ErrorKind;
use lull_core::{Engine, LullError, Value};

fn assert_kind(err: &LullError, kind: ErrorKind, src: &str) {
    assert_eq!(
        err.kind, kind,
        "beklenen {:?}, bulunan: {} (kaynak: {:?})",
        kind, err, src
    );
}

// ----------------------------------------------------------------------
// import
// ----------------------------------------------------------------------

#[test]
fn import_explicit_return_value() {
    let host = RecordingHost::new();
    host.set_module("cevap.lull", "return 40 + 2\n");
    let v = run_ok_host(host.clone(), "var c = import(\"cevap.lull\")\nreturn c");
    assert_eq!(v.to_display_string(), "42");
}

#[test]
fn import_public_exports_table_and_private_hidden() {
    let host = RecordingHost::new();
    host.set_module(
        "arac.lull",
        "\
public var sayi = 5
global var globalSayi = 9
private var gizli = 100
var yerel = 200
public function ikiKat(x) { return x * gizli }
function yerelFn() { return 1 }
return nil",
    );
    // Not: yukarıdaki modülde açık `return nil` var; ayrı modülle export tablosu test edilir.
    host.set_module(
        "arac2.lull",
        "\
public var sayi = 5
global var globalSayi = 9
private var gizli = 100
var yerel = 200
public function ikiKat(x) { return x * gizli }
function yerelFn() { return 1 }
",
    );
    let src = "\
var m = import(\"arac2\")
var parcalar = [
    toString(m.sayi),
    toString(m.globalSayi),
    toString(m.ikiKat(3)),
    m.hasKey(\"gizli\") ? \"E\" : \"G\",
    m.hasKey(\"yerel\") ? \"E\" : \"G\",
    m.hasKey(\"yerelFn\") ? \"E\" : \"G\",
    m.hasKey(\"sayi\") ? \"E\" : \"G\",
    m.hasKey(\"ikiKat\") ? \"E\" : \"G\"
]
var sonuc = \"\"
for k, v in pairs(parcalar) {
    sonuc = sonuc + (k == 0 ? \"\" : \",\") + toString(v)
}
return sonuc";
    let v = run_ok_host(host, src);
    assert_eq!(v.to_display_string(), "5,9,300,G,G,G,E,E");
}

#[test]
fn import_explicit_return_ignores_exports() {
    let host = RecordingHost::new();
    host.set_module(
        "karisik.lull",
        "public var x = 1\nreturn \"acik\"\n",
    );
    let v = run_ok_host(host, "return import(\"karisik\")");
    assert_eq!(v.to_display_string(), "acik");
}

#[test]
fn import_cached_executed_once() {
    let host = RecordingHost::new();
    host.set_module("birKez.lull", "print(\"yuklendi\")\nreturn 7\n");
    let src = "\
var a = import(\"birKez\")
var b = import(\"birKez\")
return toString(a) + \":\" + toString(b)";
    let v = run_ok_host(host.clone(), src);
    assert_eq!(v.to_display_string(), "7:7");
    assert_eq!(host.printed(), vec!["yuklendi"]);
}

#[test]
fn import_cache_returns_same_table_identity() {
    let host = RecordingHost::new();
    host.set_module("tablo.lull", "public var x = 1\n");
    let src = "\
var a = import(\"tablo\")
var b = import(\"tablo\")
return a == b";
    let v = run_ok_host(host, src);
    assert!(matches!(v, Value::Bool(true)), "true bekleniyordu: {:?}", v);
}

#[test]
fn import_auto_appends_lull_extension() {
    let host = RecordingHost::new();
    host.set_module("uzanti.lull", "return \"uzanti-ok\"\n");
    let v = run_ok_host(host, "return import(\"uzanti\")");
    assert_eq!(v.to_display_string(), "uzanti-ok");
}

#[test]
fn import_missing_module_is_import_error() {
    let host = RecordingHost::new();
    let (res, stack_len) = run_host(host, "var m = import(\"yok.lull\")");
    let e = res.expect_err("hata bekleniyordu");
    assert_eq!(stack_len, 0, "hata sonrasi yigin bos olmali");
    assert_kind(&e, ErrorKind::ImportError, "import yok");
}

#[test]
fn import_missing_module_is_catchable() {
    let src = "\
try {
    var m = import(\"yok.lull\")
} catch e {
    return e.kind
}
return \"yok\"";
    let host = RecordingHost::new();
    let v = run_ok_host(host, src);
    assert_eq!(v.to_display_string(), "ImportError");
}

#[test]
fn import_cyclic_is_import_error() {
    let host = RecordingHost::new();
    host.set_module("a.lull", "var b = import(\"b.lull\")\nreturn 1\n");
    host.set_module("b.lull", "var a = import(\"a.lull\")\nreturn 2\n");
    let (res, stack_len) = run_host(host, "var x = import(\"a.lull\")\nreturn x");
    let e = res.expect_err("dongusel import hata vermeliydi");
    assert_eq!(stack_len, 0, "hata sonrasi yigin bos olmali");
    assert_kind(&e, ErrorKind::ImportError, "dongusel import");
}

#[test]
fn import_self_cycle_is_import_error() {
    let host = RecordingHost::new();
    host.set_module("kendi.lull", "var x = import(\"kendi.lull\")\nreturn x\n");
    let (res, stack_len) = run_host(host, "return import(\"kendi.lull\")");
    let e = res.expect_err("kendini import hata vermeliydi");
    assert_eq!(stack_len, 0);
    assert_kind(&e, ErrorKind::ImportError, "kendini import");
}

#[test]
fn import_nested_module() {
    let host = RecordingHost::new();
    host.set_module("ic.lull", "public function deger() { return 21 }\n");
    host.set_module(
        "dis.lull",
        "var ic = import(\"ic.lull\")\npublic function ikiKat() { return ic.deger() * 2 }\n",
    );
    let v = run_ok_host(
        host,
        "var d = import(\"dis\")\nreturn d.ikiKat()",
    );
    assert_eq!(v.to_display_string(), "42");
}

#[test]
fn import_module_function_accesses_private_global_via_closure() {
    let host = RecordingHost::new();
    host.set_module(
        "math_util.lull",
        "\
public function topla(a: Number, b: Number): Number { return a + b }
private var gizliCarpan: Number = 2
public function ikiKat(x: Number): Number { return x * gizliCarpan }
",
    );
    let src = "\
var m = import(\"math_util.lull\")
return toString(m.topla(3, 4)) + \":\" + toString(m.ikiKat(5))";
    let v = run_ok_host(host, src);
    assert_eq!(v.to_display_string(), "7:10");
}

#[test]
fn import_module_with_try_catch_inside() {
    let host = RecordingHost::new();
    host.set_module(
        "yakala.lull",
        "try { error(\"ic\") } catch e { return \"yakalandi:\" + e.message }\nreturn \"yok\"\n",
    );
    let v = run_ok_host(host, "return import(\"yakala\")");
    assert_eq!(v.to_display_string(), "yakalandi:ic");
}

#[test]
fn import_error_inside_module_cleans_cache() {
    let host = RecordingHost::new();
    host.set_module("bozuk.lull", "error(\"bozuk\")\n");
    let src = "\
var ilk = \"\"
try { var x = import(\"bozuk\") } catch e { ilk = e.message }
try { var y = import(\"bozuk\") } catch e { ilk = ilk + \"|\" + e.message }
return ilk";
    let v = run_ok_host(host, src);
    assert_eq!(v.to_display_string(), "bozuk|bozuk");
}

// ----------------------------------------------------------------------
// input / time
// ----------------------------------------------------------------------

#[test]
fn input_reads_from_host_mock() {
    let host = RecordingHost::new();
    host.push_input("Lull");
    host.push_input("ikinci satir");
    let src = "var a = input(\"Ad? \")\nvar b = input()\nreturn a + \":\" + b";
    let v = run_ok_host(host, src);
    assert_eq!(v.to_display_string(), "Lull:ikinci satir");
}

#[test]
fn input_host_error_is_runtime_error() {
    let host = RecordingHost::new();
    let (res, stack_len) = run_host(host, "var a = input()\nreturn a");
    let e = res.expect_err("girdi yokken hata bekleniyordu");
    assert_eq!(stack_len, 0);
    assert_kind(&e, ErrorKind::RuntimeError, "input hatasi");
}

#[test]
fn input_non_string_prompt_is_type_error() {
    let host = RecordingHost::new();
    let (res, _) = run_host(host, "input(5)");
    let e = res.expect_err("TypeError bekleniyordu");
    assert_kind(&e, ErrorKind::TypeError, "input prompt");
}

#[test]
fn time_sleep_and_wait_use_host_and_return_elapsed() {
    let host = RecordingHost::new();
    host.set_clock(10.0);
    let src = "\
var r1 = time.sleep(0.5)
var r2 = time.wait(0.25)
var c = time.clock()
return typeof(r1) + \":\" + toString(r2) + \":\" + toString(c)";
    let v = run_ok_host(host.clone(), src);
    assert_eq!(v.to_display_string(), "nil:0.25:10.75");
    assert_eq!(host.sleep_secs_log(), vec![0.5, 0.25]);
}

#[test]
fn time_clock_and_os_and_date() {
    let host = RecordingHost::new();
    host.set_clock(3.5);
    host.set_date("2024-05-06 07:08:09");
    let src = "\
return toString(time.clock()) + \"|\" + time.os() + \"|\" + time.date()";
    let v = run_ok_host(host, src);
    let expected = format!("3.5|{}|2024-05-06 07:08:09", std::env::consts::OS);
    assert_eq!(v.to_display_string(), expected);
}

#[test]
fn time_date_default_format_via_mock_default() {
    let host = RecordingHost::new();
    let v = run_ok_host(host, "return time.date()");
    assert_eq!(v.to_display_string(), "1970-01-01 00:00:00");
}

#[test]
fn time_sleep_non_number_is_type_error() {
    let host = RecordingHost::new();
    let (res, _) = run_host(host, "time.sleep(\"a\")");
    assert_kind(&res.expect_err("TypeError"), ErrorKind::TypeError, "time.sleep str");
    let host = RecordingHost::new();
    let (res, _) = run_host(host, "time.wait(true)");
    assert_kind(&res.expect_err("TypeError"), ErrorKind::TypeError, "time.wait bool");
}

#[test]
fn time_sleep_negative_and_nan_are_value_errors() {
    let host = RecordingHost::new();
    let (res, stack_len) = run_host(host, "time.sleep(-1)");
    assert_eq!(stack_len, 0);
    assert_kind(&res.expect_err("ValueError"), ErrorKind::ValueError, "negatif sleep");

    let host = RecordingHost::new();
    let (res, stack_len) = run_host(host, "time.wait(0 / 0)");
    assert_eq!(stack_len, 0);
    assert_kind(&res.expect_err("ValueError"), ErrorKind::ValueError, "NaN wait");
}

#[test]
fn time_arity_errors() {
    let host = RecordingHost::new();
    let (res, _) = run_host(host, "time.sleep()");
    assert_kind(&res.expect_err("TypeError"), ErrorKind::TypeError, "sleep 0 arg");
    let host = RecordingHost::new();
    let (res, _) = run_host(host, "time.clock(1)");
    assert_kind(&res.expect_err("TypeError"), ErrorKind::TypeError, "clock 1 arg");
}

// ----------------------------------------------------------------------
// Engine: register_native / register_fn
// ----------------------------------------------------------------------

#[test]
fn engine_register_native_and_builtin_shadowing() {
    let host = RecordingHost::new();
    let mut engine = Engine::new(host);
    engine.register_native("topla3", |_ctx, args| {
        let mut toplam = 0.0;
        for a in args {
            match a {
                Value::Number(n) => toplam += *n,
                other => {
                    return Err(LullError::new(
                        ErrorKind::TypeError,
                        format!("Number bekleniyordu, bulunan: {}", other.type_name()),
                    ))
                }
            }
        }
        Ok(Value::Number(toplam))
    });
    engine.register_native("len", |_ctx, _args| Ok(Value::Number(99.0)));
    let v = engine
        .run(
            "var a = topla3(1, 2, 3.5)\nvar b = len(\"abc\")\nreturn toString(a) + \":\" + toString(b)",
            "engine.lull",
        )
        .expect("engine calismaliydi");
    assert_eq!(v.to_display_string(), "6.5:99");
}

#[test]
fn engine_register_fn_zero_to_four_args_and_return_types() {
    let host = RecordingHost::new();
    let mut engine = Engine::new(host);
    engine.register_fn("sifir", || 7.0_f64);
    engine.register_fn("bir", |a: f64| a * 2.0);
    engine.register_fn("iki", |a: f64, b: f64| a + b);
    engine.register_fn("uc", |a: f64, b: f64, c: f64| a + b + c);
    engine.register_fn("dort", |a: f64, b: f64, c: f64, d: f64| a + b + c + d);
    engine.register_fn("birlestir", |a: String, b: String| format!("{}-{}", a, b));
    engine.register_fn("tersle", |x: bool| !x);
    engine.register_fn("tamSayi", |x: i64| x * 3);
    engine.register_fn("etiket", || "hazir");
    let yan_etki = Arc::new(Mutex::new(0i64));
    let yan_etki_c = Arc::clone(&yan_etki);
    engine.register_native("kaydet", move |_ctx, args| {
        let mut toplam = yan_etki_c.lock().unwrap();
        if let Some(Value::Number(n)) = args.first() {
            *toplam += *n as i64;
        }
        Ok(Value::Number(*toplam as f64))
    });
    let src = "\
var a = sifir()
var b = bir(5)
var c = iki(3, 4)
var d = uc(1, 2, 3)
var e = dort(1, 2, 3, 4)
var s = birlestir(\"a\", \"b\")
var t = tersle(false)
var i = tamSayi(4)
var et = etiket()
kaydet(5)
var k = kaydet(2)
return toString(a) + \",\" + toString(b) + \",\" + toString(c) + \",\" + toString(d) + \",\" + toString(e) + \",\" + s + \",\" + toString(t) + \",\" + toString(i) + \",\" + et + \",\" + toString(k)";
    let v = engine.run(src, "engine.lull").expect("register_fn calismaliydi");
    assert_eq!(v.to_display_string(), "7,10,7,6,10,a-b,true,12,hazir,7");
}

#[test]
fn engine_register_fn_arity_and_type_errors_are_type_errors() {
    let host = RecordingHost::new();
    let mut engine = Engine::new(host);
    engine.register_fn("iki", |a: f64, b: f64| a + b);
    let e = engine
        .run("iki(1)", "engine.lull")
        .expect_err("eksik arguman hata vermeliydi");
    assert_kind(&e, ErrorKind::TypeError, "fn arity az");
    let e = engine
        .run("iki(1, 2, 3)", "engine.lull")
        .expect_err("fazla arguman hata vermeliydi");
    assert_kind(&e, ErrorKind::TypeError, "fn arity fazla");
    let e = engine
        .run("iki(1, \"x\")", "engine.lull")
        .expect_err("tip uyusmazligi hata vermeliydi");
    assert_kind(&e, ErrorKind::TypeError, "fn arg tip");
}

#[test]
fn engine_registered_native_works_inside_threads() {
    let host = RecordingHost::new();
    let mut engine = Engine::new(host);
    engine.register_fn("kare", |x: f64| x * x);
    let src = "\
var ch = task.channel()
var t = task.spawn(function(c) { c.send(kare(9)) }, ch)
t.start()
var r = ch.recv()
t.join()
return r";
    let v = engine.run(src, "engine.lull").expect("thread native calismaliydi");
    assert_eq!(v.to_display_string(), "81");
}

#[test]
fn engine_check_and_disasm_helpers() {
    let host = RecordingHost::new();
    let engine = Engine::new(host);
    assert!(engine.check("var x = 1", "e.lull").is_ok());
    assert!(engine.check("var x = veri.0", "e.lull").is_err());
    let d = engine
        .disasm("function f() { return 1 }\nf()", "e.lull")
        .expect("disasm calismaliydi");
    assert!(d.contains("MAKE_CLOSURE"));
    assert!(d.contains(":: f "));
}

// ----------------------------------------------------------------------
// task: kanal
// ----------------------------------------------------------------------

#[test]
fn task_channel_send_recv_try_recv() {
    let src = "\
var ch = task.channel()
var bos = ch.tryRecv()
ch.send(\"x\")
ch.send(5)
var ilk = ch.recv()
var ikinci = ch.recv()
var son = ch.tryRecv()
return typeof(bos) + \":\" + ilk + \":\" + toString(ikinci) + \":\" + typeof(son)";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "nil:x:5:nil");
}

#[test]
fn task_channel_deep_copies_table_and_string() {
    let src = "\
var ch = task.channel()
var tablo = [1, 2]
var s = \"abc\"
ch.send(tablo)
ch.send(s)
tablo.push(3)
tablo.(0) = 99
var r = ch.recv()
var metin = ch.recv()
return toString(len(r)) + \":\" + toString(r.(0)) + \":\" + toString(r.(1)) + \":\" + metin";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "2:1:2:abc");
}

#[test]
fn task_channel_cyclic_table_is_runtime_error() {
    let src = "\
var ch = task.channel()
var t = []
t.push(t)
try {
    ch.send(t)
} catch e {
    return e.kind
}
return \"yok\"";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "RuntimeError");
}

#[test]
fn task_channel_method_arity_errors() {
    let (e, _, stack_len) = run_with("var ch = task.channel()\nch.send()");
    assert_eq!(stack_len, 0);
    assert_kind(&e.expect_err("arity"), ErrorKind::TypeError, "send 0 arg");
    let (e, _, stack_len) = run_with("var ch = task.channel()\nch.recv(1)");
    assert_eq!(stack_len, 0);
    assert_kind(&e.expect_err("arity"), ErrorKind::TypeError, "recv 1 arg");
}

// ----------------------------------------------------------------------
// task: thread yaşam döngüsü
// ----------------------------------------------------------------------

#[test]
fn task_spawn_ready_start_recv_join_done() {
    let src = "\
var ch = task.channel()
var t = task.spawn(function(c) {
    c.send(\"bitti\")
}, ch)
var s0 = t.status()
t.start()
var msg = ch.recv()
var j = t.join()
var s1 = t.status()
return s0 + \":\" + msg + \":\" + typeof(j) + \":\" + s1";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "ready:bitti:nil:done");
}

#[test]
fn task_thread_with_time_wait_and_channel() {
    let src = "\
var ch = task.channel()
var t = task.thread(function(c) {
    var gecen = time.wait(0.02)
    c.send(\"gecen=\" + toString(gecen))
}, ch)
t.start()
var msg = ch.recv()
t.join()
return msg";
    let (v, host) = run_ok(src);
    assert_eq!(v.to_display_string(), "gecen=0.02");
    assert_eq!(host.sleep_secs_log(), vec![0.02]);
}

#[test]
fn task_spawn_copies_upvalues_and_args() {
    let src = "\
var x = 5
var ch = task.channel()
var t = task.spawn(function(c) { c.send(x * 2) }, ch)
x = 100
t.start()
var r = ch.recv()
t.join()
return r";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "10");
}

#[test]
fn task_join_ready_is_runtime_error_catchable() {
    let src = "\
var t = task.spawn({ return 1 })
try {
    t.join()
} catch e {
    return e.kind
}
return \"yok\"";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "RuntimeError");
}

#[test]
fn task_start_twice_is_runtime_error() {
    let src = "\
var t = task.spawn({ return 1 })
t.start()
t.join()
try {
    t.start()
} catch e {
    return e.kind
}
return \"yok\"";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "RuntimeError");
}

#[test]
fn task_uncaught_thread_error_propagates_at_join_and_catchable() {
    let src = "\
var t = task.spawn(function() {
    error(\"thread patladi\")
})
t.start()
try {
    t.join()
} catch e {
    return e.kind + \":\" + e.message
}
return \"yok\"";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "RuntimeError:thread patladi");
}

#[test]
fn task_thread_error_propagated_only_once() {
    let src = "\
var t = task.spawn(function() { error(\"bir kez\") })
t.start()
try { t.join() } catch e { }
var ikinci = t.join()
return typeof(ikinci) + \":\" + t.status()";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "nil:done");
}

#[test]
fn task_cancel_ready_becomes_cancelled() {
    let src = "\
var t = task.spawn({ return 1 })
t.cancel()
var s = t.status()
var j = t.join()
var s2 = t.status()
return s + \":\" + typeof(j) + \":\" + s2";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "cancelled:nil:cancelled");
}

#[test]
fn task_cancel_ready_prevents_start() {
    let src = "\
var t = task.spawn({ return 1 })
t.cancel()
try {
    t.start()
} catch e {
    return e.kind
}
return \"yok\"";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "RuntimeError");
}

#[test]
fn task_cancel_running_cooperatively_becomes_cancelled() {
    let src = "\
var t = task.spawn(function() {
    var i = 0
    while true { i = i + 1 }
})
t.start()
t.cancel()
t.join()
return t.status()";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "cancelled");
}

#[test]
fn task_cancel_done_and_cancelled_are_noops() {
    let src = "\
var ch = task.channel()
var t = task.spawn(function(c) { c.send(\"tamam\") }, ch)
t.start()
ch.recv()
t.join()
t.cancel()
var s1 = t.status()
var t2 = task.spawn({ return 1 })
t2.cancel()
t2.cancel()
var s2 = t2.status()
return s1 + \":\" + s2";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "done:cancelled");
}

#[test]
fn task_status_running_observed_for_long_job() {
    // Kanal üzerinden thread'i bloke etmeden "running" durumunu gözlemle:
    // thread kanaldan izin beklerken ana thread status okur.
    let src = "\
var izin = task.channel()
var hazir = task.channel()
var t = task.spawn(function(iz, hz) {
    hz.send(\"hazir\")
    iz.recv()
}, izin, hazir)
t.start()
hazir.recv()
var s = t.status()
izin.send(\"devam\")
t.join()
return s + \":\" + t.status()";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "running:done");
}

#[test]
fn task_spawn_non_function_is_type_error() {
    let (res, _, stack_len) = run_with("task.spawn(5)");
    assert_eq!(stack_len, 0);
    assert_kind(&res.expect_err("TypeError"), ErrorKind::TypeError, "spawn 5");
    let (res, _, stack_len) = run_with("task.spawn()");
    assert_eq!(stack_len, 0);
    assert_kind(&res.expect_err("TypeError"), ErrorKind::TypeError, "spawn 0 arg");
    let (res, _, stack_len) = run_with("task.channel(1)");
    assert_eq!(stack_len, 0);
    assert_kind(&res.expect_err("TypeError"), ErrorKind::TypeError, "channel 1 arg");
}

#[test]
fn task_shared_host_sees_thread_prints() {
    let host = RecordingHost::new();
    let src = "\
var t = task.spawn(function() { print(\"threadten\") })
t.start()
t.join()
print(\"anadan\")
return 1";
    let _ = run_ok_host(host.clone(), src);
    let prints = host.printed();
    assert!(prints.contains(&"threadten".to_string()), "prints: {:?}", prints);
    assert!(prints.contains(&"anadan".to_string()), "prints: {:?}", prints);
}

#[test]
fn task_many_threads_and_stack_leak() {
    let src = "\
var ch = task.channel()
var toplam = 0
for i = 1, i <= 5, i++ {
    var t = task.spawn(function(c, n) { c.send(n * n) }, ch, i)
    t.start()
    toplam = toplam + ch.recv()
    t.join()
}
return toplam";
    // 1+4+9+16+25 = 55
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "55");
}

#[test]
fn examples_module_pair_run_with_mock_host() {
    let host = RecordingHost::new();
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples");
    let math_src = std::fs::read_to_string(root.join("math_util.lull")).unwrap();
    let main_src = std::fs::read_to_string(root.join("main.lull")).unwrap();
    host.set_module("math_util.lull", &math_src);
    let v = run_ok_host(host.clone(), &main_src);
    assert!(matches!(v, Value::Nil), "nil bekleniyordu: {:?}", v);
    let text = host.text();
    for expected in [
        "Toplam: 7",
        "Iki kat: 10",
        "BayNoob (75) -> yasiyor",
        "msg=kanal-ok",
        "Tamamlandi\t\"lull\"\\v0.1",
    ] {
        assert!(text.contains(expected), "eksik satir {:?}:\n{}", expected, text);
    }
}
