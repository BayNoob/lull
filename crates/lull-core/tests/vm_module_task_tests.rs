//! Phase 3 module (`import`), standard library (`input`/`time`), `Engine`
//! embedding API and `task` (isolated VM + channel) tests.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use lull_core::error::ErrorKind;
use lull_core::{Engine, LullError, Value, View};

fn assert_kind(err: &LullError, kind: ErrorKind, src: &str) {
    assert_eq!(
        err.kind, kind,
        "expected {:?}, found: {} (source: {:?})",
        kind, err, src
    );
}

// ----------------------------------------------------------------------
// import
// ----------------------------------------------------------------------

#[test]
fn import_explicit_return_value() {
    let host = RecordingHost::new();
    host.set_module("answer.lull", "return 40 + 2\n");
    let v = run_ok_host(host.clone(), "var c = import(\"answer.lull\")\nreturn c");
    assert_eq!(v.to_display_string(), "42");
}

#[test]
fn import_public_exports_table_and_private_hidden() {
    let host = RecordingHost::new();
    host.set_module(
        "tool.lull",
        "\
public var count = 5
global var globalCount = 9
private var hidden = 100
var localVar = 200
public function doubleIt(x) { return x * hidden }
function localFn() { return 1 }
return nil",
    );
    // Note: the module above has an explicit `return nil`; the export table is tested with a separate module.
    host.set_module(
        "tool2.lull",
        "\
public var count = 5
global var globalCount = 9
private var hidden = 100
var localVar = 200
public function doubleIt(x) { return x * hidden }
function localFn() { return 1 }
",
    );
    let src = "\
var m = import(\"tool2\")
var parts = [
    toString(m.count),
    toString(m.globalCount),
    toString(m.doubleIt(3)),
    m.hasKey(\"hidden\") ? \"Y\" : \"N\",
    m.hasKey(\"localVar\") ? \"Y\" : \"N\",
    m.hasKey(\"localFn\") ? \"Y\" : \"N\",
    m.hasKey(\"count\") ? \"Y\" : \"N\",
    m.hasKey(\"doubleIt\") ? \"Y\" : \"N\"
]
var result = \"\"
for k, v in pairs(parts) {
    result = result + (k == 0 ? \"\" : \",\") + toString(v)
}
return result";
    let v = run_ok_host(host, src);
    assert_eq!(v.to_display_string(), "5,9,300,N,N,N,Y,Y");
}

#[test]
fn import_explicit_return_ignores_exports() {
    let host = RecordingHost::new();
    host.set_module(
        "mixed.lull",
        "public var x = 1\nreturn \"explicit\"\n",
    );
    let v = run_ok_host(host, "return import(\"mixed\")");
    assert_eq!(v.to_display_string(), "explicit");
}

#[test]
fn import_cached_executed_once() {
    let host = RecordingHost::new();
    host.set_module("once.lull", "print(\"loaded\")\nreturn 7\n");
    let src = "\
var a = import(\"once\")
var b = import(\"once\")
return toString(a) + \":\" + toString(b)";
    let v = run_ok_host(host.clone(), src);
    assert_eq!(v.to_display_string(), "7:7");
    assert_eq!(host.printed(), vec!["loaded"]);
}

#[test]
fn import_cache_returns_same_table_identity() {
    let host = RecordingHost::new();
    host.set_module("table.lull", "public var x = 1\n");
    let src = "\
var a = import(\"table\")
var b = import(\"table\")
return a == b";
    let v = run_ok_host(host, src);
    assert!(matches!(v.view(), View::Bool(true)), "expected true: {:?}", v);
}

#[test]
fn import_auto_appends_lull_extension() {
    let host = RecordingHost::new();
    host.set_module("extension.lull", "return \"extension-ok\"\n");
    let v = run_ok_host(host, "return import(\"extension\")");
    assert_eq!(v.to_display_string(), "extension-ok");
}

#[test]
fn import_missing_module_is_import_error() {
    let host = RecordingHost::new();
    let (res, stack_len) = run_host(host, "var m = import(\"missing.lull\")");
    let e = res.expect_err("expected an error");
    assert_eq!(stack_len, 0, "stack must be empty after an error");
    assert_kind(&e, ErrorKind::ImportError, "import missing");
}

#[test]
fn import_missing_module_is_catchable() {
    let src = "\
try {
    var m = import(\"missing.lull\")
} catch e {
    return e.kind
}
return \"missing\"";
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
    let e = res.expect_err("cyclic import should fail");
    assert_eq!(stack_len, 0, "stack must be empty after an error");
    assert_kind(&e, ErrorKind::ImportError, "cyclic import");
}

#[test]
fn import_self_cycle_is_import_error() {
    let host = RecordingHost::new();
    host.set_module("self.lull", "var x = import(\"self.lull\")\nreturn x\n");
    let (res, stack_len) = run_host(host, "return import(\"self.lull\")");
    let e = res.expect_err("self import should fail");
    assert_eq!(stack_len, 0);
    assert_kind(&e, ErrorKind::ImportError, "self import");
}

#[test]
fn import_nested_module() {
    let host = RecordingHost::new();
    host.set_module("inner.lull", "public function value() { return 21 }\n");
    host.set_module(
        "outer.lull",
        "var inner = import(\"inner.lull\")\npublic function doubleIt() { return inner.value() * 2 }\n",
    );
    let v = run_ok_host(
        host,
        "var d = import(\"outer\")\nreturn d.doubleIt()",
    );
    assert_eq!(v.to_display_string(), "42");
}

#[test]
fn import_module_function_accesses_private_global_via_closure() {
    let host = RecordingHost::new();
    host.set_module(
        "math_util.lull",
        "\
public function add(a: Number, b: Number): Number { return a + b }
private var hiddenFactor: Number = 2
public function doubleIt(x: Number): Number { return x * hiddenFactor }
",
    );
    let src = "\
var m = import(\"math_util.lull\")
return toString(m.add(3, 4)) + \":\" + toString(m.doubleIt(5))";
    let v = run_ok_host(host, src);
    assert_eq!(v.to_display_string(), "7:10");
}

#[test]
fn import_module_with_try_catch_inside() {
    let host = RecordingHost::new();
    host.set_module(
        "catch_mod.lull",
        "try { error(\"inner\") } catch e { return \"caught:\" + e.message }\nreturn \"missing\"\n",
    );
    let v = run_ok_host(host, "return import(\"catch_mod\")");
    assert_eq!(v.to_display_string(), "caught:inner");
}

#[test]
fn import_error_inside_module_cleans_cache() {
    let host = RecordingHost::new();
    host.set_module("broken.lull", "error(\"broken\")\n");
    let src = "\
var first = \"\"
try { var x = import(\"broken\") } catch e { first = e.message }
try { var y = import(\"broken\") } catch e { first = first + \"|\" + e.message }
return first";
    let v = run_ok_host(host, src);
    assert_eq!(v.to_display_string(), "broken|broken");
}

// ----------------------------------------------------------------------
// input / time
// ----------------------------------------------------------------------

#[test]
fn input_reads_from_host_mock() {
    let host = RecordingHost::new();
    host.push_input("Lull");
    host.push_input("second line");
    let src = "var a = input(\"Name? \")\nvar b = input()\nreturn a + \":\" + b";
    let v = run_ok_host(host, src);
    assert_eq!(v.to_display_string(), "Lull:second line");
}

#[test]
fn input_host_error_is_runtime_error() {
    let host = RecordingHost::new();
    let (res, stack_len) = run_host(host, "var a = input()\nreturn a");
    let e = res.expect_err("expected an error when there is no input");
    assert_eq!(stack_len, 0);
    assert_kind(&e, ErrorKind::RuntimeError, "input error");
}

#[test]
fn input_non_string_prompt_is_type_error() {
    let host = RecordingHost::new();
    let (res, _) = run_host(host, "input(5)");
    let e = res.expect_err("expected TypeError");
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
    assert_kind(&res.expect_err("ValueError"), ErrorKind::ValueError, "negative sleep");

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
    engine.register_native("sum3", |_ctx, args| {
        let mut total = 0.0;
        for a in args {
            match a.as_number() {
                Some(n) => total += n,
                None => {
                    return Err(LullError::new(
                        ErrorKind::TypeError,
                        format!("expected Number, found: {}", a.type_name()),
                    ))
                }
            }
        }
        Ok(Value::Number(total))
    });
    engine.register_native("len", |_ctx, _args| Ok(Value::Number(99.0)));
    let v = engine
        .run(
            "var a = sum3(1, 2, 3.5)\nvar b = len(\"abc\")\nreturn toString(a) + \":\" + toString(b)",
            "engine.lull",
        )
        .expect("engine should work");
    assert_eq!(v.to_display_string(), "6.5:99");
}

#[test]
fn engine_register_fn_zero_to_four_args_and_return_types() {
    let host = RecordingHost::new();
    let mut engine = Engine::new(host);
    engine.register_fn("zero", || 7.0_f64);
    engine.register_fn("one", |a: f64| a * 2.0);
    engine.register_fn("two", |a: f64, b: f64| a + b);
    engine.register_fn("three", |a: f64, b: f64, c: f64| a + b + c);
    engine.register_fn("four", |a: f64, b: f64, c: f64, d: f64| a + b + c + d);
    engine.register_fn("join", |a: String, b: String| format!("{}-{}", a, b));
    engine.register_fn("invert", |x: bool| !x);
    engine.register_fn("wholeNumber", |x: i64| x * 3);
    engine.register_fn("label", || "ready");
    let side_effect = Arc::new(Mutex::new(0i64));
    let side_effect_c = Arc::clone(&side_effect);
    engine.register_native("record", move |_ctx, args| {
        let mut total = side_effect_c.lock().unwrap();
        if let Some(n) = args.first().and_then(|v| v.as_number()) {
            *total += n as i64;
        }
        Ok(Value::Number(*total as f64))
    });
    let src = "\
var a = zero()
var b = one(5)
var c = two(3, 4)
var d = three(1, 2, 3)
var e = four(1, 2, 3, 4)
var s = join(\"a\", \"b\")
var t = invert(false)
var i = wholeNumber(4)
var et = label()
record(5)
var k = record(2)
return toString(a) + \",\" + toString(b) + \",\" + toString(c) + \",\" + toString(d) + \",\" + toString(e) + \",\" + s + \",\" + toString(t) + \",\" + toString(i) + \",\" + et + \",\" + toString(k)";
    let v = engine.run(src, "engine.lull").expect("register_fn should work");
    assert_eq!(v.to_display_string(), "7,10,7,6,10,a-b,true,12,ready,7");
}

#[test]
fn engine_register_fn_arity_and_type_errors_are_type_errors() {
    let host = RecordingHost::new();
    let mut engine = Engine::new(host);
    engine.register_fn("two", |a: f64, b: f64| a + b);
    let e = engine
        .run("two(1)", "engine.lull")
        .expect_err("missing argument should fail");
    assert_kind(&e, ErrorKind::TypeError, "fn arity low");
    let e = engine
        .run("two(1, 2, 3)", "engine.lull")
        .expect_err("too many arguments should fail");
    assert_kind(&e, ErrorKind::TypeError, "fn arity high");
    let e = engine
        .run("two(1, \"x\")", "engine.lull")
        .expect_err("type mismatch should fail");
    assert_kind(&e, ErrorKind::TypeError, "fn arg type");
}

#[test]
fn engine_registered_native_works_inside_threads() {
    let host = RecordingHost::new();
    let mut engine = Engine::new(host);
    engine.register_fn("square", |x: f64| x * x);
    let src = "\
var ch = task.channel()
var t = task.spawn(function(c) { c.send(square(9)) }, ch)
var r = ch.recv()
t.join()
return r";
    let v = engine.run(src, "engine.lull").expect("thread native should work");
    assert_eq!(v.to_display_string(), "81");
}

#[test]
fn engine_check_and_disasm_helpers() {
    let host = RecordingHost::new();
    let engine = Engine::new(host);
    assert!(engine.check("var x = 1", "e.lull").is_ok());
    assert!(engine.check("var x = data.0", "e.lull").is_err());
    let d = engine
        .disasm("function f() { return 1 }\nf()", "e.lull")
        .expect("disasm should work");
    assert!(d.contains("MAKE_CLOSURE"));
    assert!(d.contains(":: f "));
}

// ----------------------------------------------------------------------
// task: channel
// ----------------------------------------------------------------------

#[test]
fn task_channel_send_recv_try_recv() {
    let src = "\
var ch = task.channel()
var empty = ch.tryRecv()
ch.send(\"x\")
ch.send(5)
var first = ch.recv()
var second = ch.recv()
var last = ch.tryRecv()
return typeof(empty) + \":\" + first + \":\" + toString(second) + \":\" + typeof(last)";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "nil:x:5:nil");
}

#[test]
fn task_channel_deep_copies_table_and_string() {
    let src = "\
var ch = task.channel()
var table = [1, 2]
var s = \"abc\"
ch.send(table)
ch.send(s)
table.push(3)
table.(0) = 99
var r = ch.recv()
var text = ch.recv()
return toString(len(r)) + \":\" + toString(r.(0)) + \":\" + toString(r.(1)) + \":\" + text";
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
return \"missing\"";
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
// task: thread lifecycle
// ----------------------------------------------------------------------

#[test]
fn task_thread_ready_start_recv_join_done() {
    let src = "\
var ch = task.channel()
var t = task.thread(function(c) {
    c.send(\"done\")
}, ch)
var s0 = t.status()
t.start()
var msg = ch.recv()
var j = t.join()
var s1 = t.status()
return s0 + \":\" + msg + \":\" + typeof(j) + \":\" + s1";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "ready:done:nil:done");
}

#[test]
fn task_spawn_auto_starts_and_full_contract() {
    let src = "\
var ch = task.channel()
var before = ch.tryRecv()
var t = task.spawn(function(c) {
    c.send(\"spawned\")
}, ch)
var msg = ch.recv()
var j = t.join()
var s1 = t.status()
t.cancel()
var s2 = t.status()
var chU = task.channel()
chU.send(\"filled\")
var filled = chU.tryRecv()
var crash = task.spawn(function() { error(\"boom\") })
var joinErr = \"\"
try { crash.join() } catch e { joinErr = e.kind + \":\" + e.message }
var s3 = crash.status()
return typeof(before) + \":\" + msg + \":\" + typeof(j) + \":\" + s1 + \":\" + s2 + \":\" + filled + \":\" + joinErr + \":\" + s3";
    let (v, _) = run_ok(src);
    assert_eq!(
        v.to_display_string(),
        "nil:spawned:nil:done:done:filled:RuntimeError:boom:failed"
    );
}

#[test]
fn task_thread_with_time_wait_and_channel() {
    let src = "\
var ch = task.channel()
var t = task.thread(function(c) {
    var elapsed = time.wait(0.02)
    c.send(\"elapsed=\" + toString(elapsed))
}, ch)
t.start()
var msg = ch.recv()
t.join()
return msg";
    let (v, host) = run_ok(src);
    assert_eq!(v.to_display_string(), "elapsed=0.02");
    assert_eq!(host.sleep_secs_log(), vec![0.02]);
}

#[test]
fn task_spawn_copies_upvalues_and_args() {
    let src = "\
var x = 5
var ch = task.channel()
var t = task.spawn(function(c) { c.send(x * 2) }, ch)
x = 100
var r = ch.recv()
t.join()
return r";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "10");
}

#[test]
fn task_join_ready_is_runtime_error_catchable() {
    let src = "\
var t = task.thread({ return 1 })
try {
    t.join()
} catch e {
    return e.kind
}
return \"missing\"";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "RuntimeError");
}

#[test]
fn task_start_twice_is_runtime_error() {
    let src = "\
var t = task.thread({ return 1 })
t.start()
t.join()
try {
    t.start()
} catch e {
    return e.kind
}
return \"missing\"";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "RuntimeError");
}

#[test]
fn task_uncaught_thread_error_propagates_at_join_and_catchable() {
    let src = "\
var t = task.spawn(function() {
    error(\"thread crashed\")
})
try {
    t.join()
} catch e {
    return e.kind + \":\" + e.message
}
return \"missing\"";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "RuntimeError:thread crashed");
}

#[test]
fn task_thread_error_propagated_only_once() {
    let src = "\
var t = task.spawn(function() { error(\"once\") })
try { t.join() } catch e { }
var second = t.join()
return typeof(second) + \":\" + t.status()";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "nil:failed");
}

#[test]
fn task_cancel_ready_becomes_cancelled() {
    let src = "\
var t = task.thread({ return 1 })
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
var t = task.thread({ return 1 })
t.cancel()
try {
    t.start()
} catch e {
    return e.kind
}
return \"missing\"";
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
var t = task.spawn(function(c) { c.send(\"ok\") }, ch)
ch.recv()
t.join()
t.cancel()
var s1 = t.status()
var t2 = task.thread({ return 1 })
t2.cancel()
t2.cancel()
var s2 = t2.status()
return s1 + \":\" + s2";
    let (v, _) = run_ok(src);
    assert_eq!(v.to_display_string(), "done:cancelled");
}

#[test]
fn task_status_running_observed_for_long_job() {
    // Observe the "running" state without blocking the thread over the channel:
    // the main thread reads status while the thread waits for permission.
    let src = "\
var permit = task.channel()
var ready = task.channel()
var t = task.spawn(function(iz, hz) {
    hz.send(\"ready\")
    iz.recv()
}, permit, ready)
ready.recv()
var s = t.status()
permit.send(\"continue\")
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
var t = task.spawn(function() { print(\"from thread\") })
t.join()
print(\"from main\")
return 1";
    let _ = run_ok_host(host.clone(), src);
    let prints = host.printed();
    assert!(prints.contains(&"from thread".to_string()), "prints: {:?}", prints);
    assert!(prints.contains(&"from main".to_string()), "prints: {:?}", prints);
}

#[test]
fn task_many_threads_and_stack_leak() {
    let src = "\
var ch = task.channel()
var total = 0
for i = 1, i <= 5, i++ {
    var t = task.spawn(function(c, n) { c.send(n * n) }, ch, i)
    total = total + ch.recv()
    t.join()
}
return total";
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
    assert!(v.is_nil(), "expected nil: {:?}", v);
    let text = host.text();
    for expected in [
        "Sum: 7",
        "Double: 10",
        "BayNoob (75) -> alive",
        "msg=channel-ok",
        "Done\t\"lull\"\\v0.5.0",
    ] {
        assert!(text.contains(expected), "missing line {:?}:\n{}", expected, text);
    }
}
