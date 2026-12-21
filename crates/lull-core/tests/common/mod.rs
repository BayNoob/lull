//! VM test helpers: `RecordingHost` + execution wrappers.
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use lull_core::{Host, LullError, Value, Vm};

/// A `Host` that records the outside world for tests.
#[derive(Default)]
pub struct RecordingHost {
    pub prints: Mutex<Vec<String>>,
    pub inputs: Mutex<Vec<String>>,
    pub sleeps_micros: Mutex<Vec<u64>>,
    pub sleeps_secs: Mutex<Vec<f64>>,
    /// Fake module sources for `resolve_module`/`load_module`.
    pub modules: Mutex<HashMap<String, String>>,
    /// Monotonic clock (seconds). `sleep_*` calls advance the clock.
    pub clock: Mutex<f64>,
    /// Unix timestamp (seconds).
    pub unix: Mutex<f64>,
    /// Optional fixed output for `format_date`.
    pub date: Mutex<Option<String>>,
}

impl RecordingHost {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn printed(&self) -> Vec<String> {
        self.prints.lock().unwrap().clone()
    }

    pub fn text(&self) -> String {
        self.printed().join("\n")
    }

    pub fn push_input(&self, s: &str) {
        self.inputs.lock().unwrap().push(s.to_string());
    }

    pub fn sleep_micros_log(&self) -> Vec<u64> {
        self.sleeps_micros.lock().unwrap().clone()
    }

    pub fn sleep_secs_log(&self) -> Vec<f64> {
        self.sleeps_secs.lock().unwrap().clone()
    }

    pub fn set_module(&self, name: &str, source: &str) {
        self.modules
            .lock()
            .unwrap()
            .insert(name.to_string(), source.to_string());
    }

    pub fn set_clock(&self, secs: f64) {
        *self.clock.lock().unwrap() = secs;
    }

    pub fn set_unix(&self, secs: f64) {
        *self.unix.lock().unwrap() = secs;
    }

    pub fn set_date(&self, date: &str) {
        *self.date.lock().unwrap() = Some(date.to_string());
    }
}

impl Host for RecordingHost {
    fn print(&self, text: &str) {
        self.prints.lock().unwrap().push(text.to_string());
    }

    fn input(&self, _prompt: &str) -> Result<String, String> {
        let mut q = self.inputs.lock().unwrap();
        if q.is_empty() {
            Err("no input".to_string())
        } else {
            Ok(q.remove(0))
        }
    }

    fn resolve_module(&self, _from: Option<&str>, target: &str) -> Result<String, String> {
        let map = self.modules.lock().unwrap();
        if map.contains_key(target) {
            return Ok(target.to_string());
        }
        let bare = target.strip_suffix(".lull").unwrap_or(target);
        if map.contains_key(bare) {
            return Ok(bare.to_string());
        }
        Ok(target.to_string())
    }

    fn load_module(&self, resolved: &str) -> Result<String, String> {
        let map = self.modules.lock().unwrap();
        map.get(resolved)
            .cloned()
            .ok_or_else(|| format!("module not found: {}", resolved))
    }

    fn clock_secs(&self) -> f64 {
        *self.clock.lock().unwrap()
    }

    fn unix_secs(&self) -> f64 {
        *self.unix.lock().unwrap()
    }

    fn format_date(&self, _fmt: Option<&str>) -> String {
        self.date
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| "1970-01-01 00:00:00".to_string())
    }

    fn sleep_secs(&self, secs: f64) {
        self.sleeps_secs.lock().unwrap().push(secs);
        if secs.is_finite() && secs > 0.0 {
            *self.clock.lock().unwrap() += secs;
        }
    }

    fn sleep_micros(&self, micros: u64) {
        self.sleeps_micros.lock().unwrap().push(micros);
        *self.clock.lock().unwrap() += micros as f64 / 1_000_000.0;
    }
}

/// Compiles the program and runs it in a fresh VM; (result, host, final stack length).
pub fn run_with(src: &str) -> (Result<Value, LullError>, Arc<RecordingHost>, usize) {
    run_with_steps(src, None)
}

/// Runs with the given `RecordingHost`: (result, final stack length).
pub fn run_host(
    host: Arc<RecordingHost>,
    src: &str,
) -> (Result<Value, LullError>, usize) {
    let proto = match lull_core::compile(src, "test.lull") {
        Ok(p) => p,
        Err(e) => return (Err(e), 0),
    };
    let mut vm = Vm::new(host, None);
    let res = vm.run_proto(proto);
    let stack_len = vm.stack_len();
    (res, stack_len)
}

/// Expects a successful run with the given host (the stack must be empty).
pub fn run_ok_host(host: Arc<RecordingHost>, src: &str) -> Value {
    let (res, stack_len) = run_host(host, src);
    match res {
        Ok(v) => {
            assert_eq!(stack_len, 0, "stack must be empty at end of program (left: {})\nsource:\n{}", stack_len, src);
            v
        }
        Err(e) => panic!("execution should have succeeded, error: {}\nsource:\n{}", e, src),
    }
}

/// Step-limited execution.
pub fn run_with_steps(
    src: &str,
    max_steps: Option<u64>,
) -> (Result<Value, LullError>, Arc<RecordingHost>, usize) {
    let host = RecordingHost::new();
    let proto = match lull_core::compile(src, "test.lull") {
        Ok(p) => p,
        Err(e) => return (Err(e), host, 0),
    };
    let mut vm = Vm::new(host.clone(), max_steps);
    let res = vm.run_proto(proto);
    let stack_len = vm.stack_len();
    (res, host, stack_len)
}

/// Expects a successful run: returns the value + host; the stack must be empty.
pub fn run_ok(src: &str) -> (Value, Arc<RecordingHost>) {
    let (res, host, stack_len) = run_with(src);
    match res {
        Ok(v) => {
            assert_eq!(
                stack_len, 0,
                "stack must be empty at end of program (left: {})\nsource:\n{}",
                stack_len, src
            );
            (v, host)
        }
        Err(e) => panic!("execution should have succeeded, error: {}\nsource:\n{}", e, src),
    }
}

/// Converts the `return` value of a successful run to text.
pub fn eval_str(src: &str) -> String {
    run_ok(src).0.to_display_string()
}

/// Returns the `print` output lines of a successful run.
pub fn printed(src: &str) -> Vec<String> {
    run_ok(src).1.printed()
}

/// Expects an error (compile or runtime); stack leaks are checked.
pub fn run_err(src: &str) -> LullError {
    let (res, _host, stack_len) = run_with(src);
    match res {
        Ok(v) => panic!(
            "expected an error, but it succeeded ({:?})\nsource:\n{}",
            v, src
        ),
        Err(e) => {
            assert_eq!(stack_len, 0, "stack must be empty after error (left: {})", stack_len);
            e
        }
    }
}
