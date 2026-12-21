//! Phase 4 `ReplSession` tests: persistent globals, last expression value,
//! continuing after errors and stack hygiene.

mod common;

use std::sync::Arc;

use common::RecordingHost;
use lull_core::error::ErrorKind;
use lull_core::{Engine, Value};

fn session_with(host: Arc<RecordingHost>) -> (Engine, lull_core::ReplSession) {
    let engine = Engine::new(host);
    let session = engine.repl_session();
    (engine, session)
}

#[test]
fn repl_session_persists_globals_and_returns_last_expression() {
    let host = RecordingHost::new();
    let (_engine, mut session) = session_with(host.clone());

    let v = session.eval("var x = 40", "repl").unwrap();
    assert!(matches!(v, Value::Nil), "a declaration must return nil");
    assert_eq!(session.stack_len(), 0);

    let v = session.eval("x + 2", "repl").unwrap();
    assert_eq!(v.to_display_string(), "42");
    assert_eq!(session.stack_len(), 0);

    let v = session.eval("function square(n) { return n * n }\nsquare(9)", "repl").unwrap();
    assert_eq!(v.to_display_string(), "81");
    assert_eq!(session.stack_len(), 0);
}

#[test]
fn repl_session_errors_keep_globals_and_clear_stack() {
    let host = RecordingHost::new();
    let (_engine, mut session) = session_with(host);

    session.eval("var a = 10", "repl").unwrap();

    let e = session.eval("var b = data.0", "repl").unwrap_err();
    assert_eq!(e.kind, ErrorKind::SyntaxError);
    assert_eq!(session.stack_len(), 0);

    let e = session.eval("error(\"boom\")", "repl").unwrap_err();
    assert_eq!(e.kind, ErrorKind::RuntimeError);
    assert_eq!(session.stack_len(), 0);

    let v = session.eval("a + 5", "repl").unwrap();
    assert_eq!(v.to_display_string(), "15");
    assert_eq!(session.stack_len(), 0);
}

#[test]
fn repl_session_enforces_val_immutability_across_evals() {
    let host = RecordingHost::new();
    let (_engine, mut session) = session_with(host);

    session.eval("val constant = 1", "repl").unwrap();
    let e = session.eval("constant = 2", "repl").unwrap_err();
    assert_eq!(e.kind, ErrorKind::MutabilityError, "error: {}", e);
    assert_eq!(session.stack_len(), 0);

    let v = session.eval("constant", "repl").unwrap();
    assert_eq!(v.to_display_string(), "1");
}

#[test]
fn repl_session_rejects_duplicate_global_declaration() {
    let host = RecordingHost::new();
    let (_engine, mut session) = session_with(host);

    session.eval("var a = 1", "repl").unwrap();
    let e = session.eval("var a = 2", "repl").unwrap_err();
    assert_eq!(e.kind, ErrorKind::RuntimeError, "error: {}", e);
    assert_eq!(session.stack_len(), 0);
}

#[test]
fn repl_session_persists_module_cache_and_closure_env() {
    let host = RecordingHost::new();
    host.set_module("mod.lull", "public var value = 7\n");
    let (_engine, mut session) = session_with(host.clone());

    session.eval("var m = import(\"mod\")", "repl").unwrap();
    let v = session.eval("m == import(\"mod\")", "repl").unwrap();
    assert_eq!(v.to_display_string(), "true");

    // A closure must capture the global environment defined in a previous eval.
    session.eval("var base = 100", "repl").unwrap();
    session.eval("var add = function(x) { return base + x }", "repl").unwrap();
    let v = session.eval("add(23)", "repl").unwrap();
    assert_eq!(v.to_display_string(), "123");
    assert_eq!(session.stack_len(), 0);
}

#[test]
fn repl_session_print_goes_through_host() {
    let host = RecordingHost::new();
    let (_engine, mut session) = session_with(host.clone());
    let v = session.eval("print(\"hello\")", "repl").unwrap();
    assert!(matches!(v, Value::Nil));
    assert_eq!(host.printed(), vec!["hello".to_string()]);
}

#[test]
fn repl_session_last_expression_inside_control_or_block_is_not_leaked() {
    let host = RecordingHost::new();
    let (_engine, mut session) = session_with(host.clone());
    let v = session.eval("if true {\n  print(\"block\")\n}", "repl").unwrap();
    assert!(matches!(v, Value::Nil));
    assert_eq!(host.printed(), vec!["block".to_string()]);
    assert_eq!(session.stack_len(), 0);
}

// ----------------------------------------------------------------------
// Regressions for global temp / type metadata across evals
// ----------------------------------------------------------------------

#[test]
fn repl_session_enforces_temp_read_quota_across_evals() {
    let host = RecordingHost::new();
    let (_engine, mut session) = session_with(host);

    session.eval("temp(1, 0) var a = 7", "repl").unwrap();
    let e = session.eval("return a + a", "repl").unwrap_err();
    assert_eq!(e.kind, ErrorKind::TempExpiredError, "error: {}", e);
    assert_eq!(session.stack_len(), 0);
}

#[test]
fn repl_session_enforces_temp_write_quota_across_evals() {
    let host = RecordingHost::new();
    let (_engine, mut session) = session_with(host);

    session.eval("temp(1, 1) var a = 0", "repl").unwrap();
    let v = session.eval("a = 1", "repl").unwrap();
    assert!(matches!(v, Value::Nil));
    let e = session.eval("a = 2", "repl").unwrap_err();
    assert_eq!(e.kind, ErrorKind::TempExpiredError, "error: {}", e);
    assert_eq!(session.stack_len(), 0);
}

#[test]
fn repl_session_temp_helpers_work_across_evals() {
    let host = RecordingHost::new();
    let (_engine, mut session) = session_with(host);

    session.eval("temp(1, 1) var a = 5", "repl").unwrap();
    let v = session.eval("temp.left(a).read", "repl").unwrap();
    assert_eq!(v.to_display_string(), "1");

    session.eval("temp.set(a, 4, 2)", "repl").unwrap();
    let v = session.eval("toString(temp.left(a).read) + \":\" + toString(temp.left(a).write)", "repl")
        .unwrap();
    assert_eq!(v.to_display_string(), "4:2");

    session.eval("temp.lock(a)", "repl").unwrap();
    let v = session.eval("toString(temp.left(a).read) + \":\" + toString(temp.left(a).write)", "repl")
        .unwrap();
    assert_eq!(v.to_display_string(), "0:0");
    assert_eq!(session.stack_len(), 0);
}

#[test]
fn repl_session_enforces_typed_global_assignment_across_evals() {
    let host = RecordingHost::new();
    let (_engine, mut session) = session_with(host);

    session.eval("var x: Number = 1", "repl").unwrap();
    let e = session.eval("x = \"a\"", "repl").unwrap_err();
    assert_eq!(e.kind, ErrorKind::TypeError, "error: {}", e);
    assert_eq!(session.stack_len(), 0);

    let v = session.eval("x = 2\nx + 3", "repl").unwrap();
    assert_eq!(v.to_display_string(), "5");
    assert_eq!(session.stack_len(), 0);
}

#[test]
fn repl_session_step_budget_is_per_eval() {
    let engine = Engine::new(RecordingHost::new()).with_max_steps(100);
    let mut session = engine.repl_session();
    // Each eval takes ~40 steps; if cumulative, the third eval would exceed 100.
    for _ in 0..3 {
        let v = session.eval("for i = 0, i < 5, i++ { }", "repl").unwrap();
        assert!(matches!(v, Value::Nil));
        assert_eq!(session.stack_len(), 0);
    }
}
