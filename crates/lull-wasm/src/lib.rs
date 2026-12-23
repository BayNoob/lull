//! WebAssembly bridge for the lull playground.
//!
//! Exposes a tiny C ABI over the `lull-core` engine so the docs site can run
//! programs in the browser:
//!
//! - [`lull_input_ptr`] / [`lull_input_capacity`] give JavaScript a stable
//!   buffer in wasm memory to write UTF-8 source code into.
//! - [`lull_run`] executes the first `len` bytes of that buffer and returns a
//!   pointer to a length-prefixed JSON envelope (4-byte little-endian payload
//!   length followed by the UTF-8 payload).
//! - [`lull_free_result`] releases an envelope returned by [`lull_run`].
//!
//! The envelope always contains `ok`, `stdout`, and `truncated`. On success it
//! adds `result` (display string of the returned value); on failure it adds
//! `kind`, `message`, `line` (number or `null`), and `trace` (string or `null`).
//!
//! The playground host is sandboxed: no `input`, no user modules, no real
//! filesystem (`import("fs")` is denied), no real clock, sleeps are no-ops, and
//! execution is bounded by a step limit and an output budget.

use std::sync::{Arc, Mutex};

use lull_core::{Engine, Host};

const SOURCE_NAME: &str = "playground.lull";

/// Maximum source size accepted through the wasm ABI.
pub const INPUT_CAPACITY: usize = 256 * 1024;

/// Maximum number of VM steps a playground program may execute.
pub const MAX_STEPS: u64 = 2_000_000;

/// Maximum number of printed lines captured before truncating output.
pub const MAX_OUTPUT_LINES: usize = 500;

/// Maximum number of printed bytes captured before truncating output.
pub const MAX_OUTPUT_BYTES: usize = 64 * 1024;

/// Unix timestamp used for `time.os()` in the playground (2025-01-01 UTC).
const PLAYGROUND_UNIX_SECS: f64 = 1_735_689_600.0;

#[derive(Default)]
struct OutputBuffer {
    text: String,
    lines: usize,
    truncated: bool,
}

#[derive(Default)]
struct PlaygroundHost {
    output: Mutex<OutputBuffer>,
}

impl PlaygroundHost {
    fn snapshot(&self) -> (String, bool) {
        let out = self.output.lock().unwrap_or_else(|e| e.into_inner());
        (out.text.clone(), out.truncated)
    }
}

impl Host for PlaygroundHost {
    fn print(&self, text: &str) {
        let mut out = self.output.lock().unwrap_or_else(|e| e.into_inner());
        if out.truncated {
            return;
        }
        let extra = text.len() + 1;
        if out.lines >= MAX_OUTPUT_LINES || out.text.len() + extra > MAX_OUTPUT_BYTES {
            out.truncated = true;
            return;
        }
        if !out.text.is_empty() {
            out.text.push('\n');
        }
        out.text.push_str(text);
        out.lines += 1;
    }

    fn input(&self, _prompt: &str) -> Result<String, String> {
        Err("input is not available in the playground".to_string())
    }

    fn resolve_module(&self, _from: Option<&str>, target: &str) -> Result<String, String> {
        Err(format!(
            "module '{}' is not available in the playground (only import(\"json\") and import(\"fs\") exist, and fs access is denied)",
            target
        ))
    }

    fn load_module(&self, resolved: &str) -> Result<String, String> {
        Err(format!(
            "module '{}' is not available in the playground",
            resolved
        ))
    }

    fn clock_secs(&self) -> f64 {
        0.0
    }

    fn unix_secs(&self) -> f64 {
        PLAYGROUND_UNIX_SECS
    }

    fn format_date(&self, _fmt: Option<&str>) -> String {
        "2025-01-01 00:00:00".to_string()
    }

    fn sleep_secs(&self, _secs: f64) {}

    fn sleep_micros(&self, _micros: u64) {}
}

fn escape_json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn envelope_ok(stdout: &str, truncated: bool, result: &str) -> String {
    let mut out = String::new();
    out.push_str("{\"ok\":true,\"stdout\":");
    out.push_str(&escape_json_string(stdout));
    out.push_str(",\"truncated\":");
    out.push_str(if truncated { "true" } else { "false" });
    out.push_str(",\"result\":");
    out.push_str(&escape_json_string(result));
    out.push('}');
    out
}

fn envelope_err(
    stdout: &str,
    truncated: bool,
    kind: &str,
    message: &str,
    line: Option<u32>,
    trace: Option<&str>,
) -> String {
    let mut out = String::new();
    out.push_str("{\"ok\":false,\"stdout\":");
    out.push_str(&escape_json_string(stdout));
    out.push_str(",\"truncated\":");
    out.push_str(if truncated { "true" } else { "false" });
    out.push_str(",\"kind\":");
    out.push_str(&escape_json_string(kind));
    out.push_str(",\"message\":");
    out.push_str(&escape_json_string(message));
    out.push_str(",\"line\":");
    match line {
        Some(line) => out.push_str(&line.to_string()),
        None => out.push_str("null"),
    }
    out.push_str(",\"trace\":");
    match trace {
        Some(trace) => out.push_str(&escape_json_string(trace)),
        None => out.push_str("null"),
    }
    out.push('}');
    out
}

/// Runs `source` in the sandbox and returns a JSON envelope describing the
/// outcome. This is the host-testable core behind [`lull_run`].
pub fn run_source(source: &str) -> String {
    let host = Arc::new(PlaygroundHost::default());
    let mut engine = Engine::new(host.clone()).with_max_steps(MAX_STEPS);
    let run_result = engine.run(source, SOURCE_NAME);
    let (stdout, truncated) = host.snapshot();

    match run_result {
        Ok(value) => envelope_ok(&stdout, truncated, &value.to_display_string()),
        Err(err) => envelope_err(
            &stdout,
            truncated,
            err.kind.as_str(),
            &err.message,
            err.line,
            err.trace.as_deref(),
        ),
    }
}

/// Stable input buffer shared with JavaScript. The buffer is allocated lazily
/// and never resized, so the pointer stays valid for the lifetime of the wasm
/// instance.
static INPUT: Mutex<Vec<u8>> = Mutex::new(Vec::new());

/// Returns a pointer to the writable source buffer in wasm memory.
#[no_mangle]
pub extern "C" fn lull_input_ptr() -> *mut u8 {
    let mut buf = INPUT.lock().unwrap_or_else(|e| e.into_inner());
    if buf.is_empty() {
        *buf = vec![0u8; INPUT_CAPACITY];
    }
    buf.as_mut_ptr()
}

/// Returns the capacity in bytes of the source buffer.
#[no_mangle]
pub extern "C" fn lull_input_capacity() -> usize {
    INPUT_CAPACITY
}

fn box_result(payload: Vec<u8>) -> *mut u8 {
    let mut out = Vec::with_capacity(4 + payload.len());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&payload);
    let boxed: Box<[u8]> = out.into_boxed_slice();
    let ptr = boxed.as_ptr() as *mut u8;
    std::mem::forget(boxed);
    ptr
}

/// Executes the first `len` bytes of the input buffer and returns a pointer to
/// a length-prefixed JSON envelope. The caller must release the result with
/// [`lull_free_result`].
#[no_mangle]
pub extern "C" fn lull_run(len: usize) -> *mut u8 {
    let source = {
        let buf = INPUT.lock().unwrap_or_else(|e| e.into_inner());
        let len = len.min(buf.len());
        // The buffer starts zero-filled and JavaScript only writes valid UTF-8,
        // but use a lossy conversion so malformed bytes never panic.
        String::from_utf8_lossy(&buf[..len]).into_owned()
    };
    let envelope = run_source(&source);
    box_result(envelope.into_bytes())
}

/// Reads the payload length stored in the first four bytes of an envelope.
///
/// # Safety
/// `ptr` must point to an envelope returned by [`lull_run`] that has not been
/// freed yet.
#[no_mangle]
pub unsafe extern "C" fn lull_result_len(ptr: *const u8) -> usize {
    if ptr.is_null() {
        return 0;
    }
    let bytes = unsafe { std::slice::from_raw_parts(ptr, 4) };
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize
}

/// Frees an envelope returned by [`lull_run`].
///
/// # Safety
/// `ptr` must be an envelope pointer returned by [`lull_run`] and not freed
/// before.
#[no_mangle]
pub unsafe extern "C" fn lull_free_result(ptr: *mut u8) {
    if ptr.is_null() {
        return;
    }
    let payload_len = unsafe { lull_result_len(ptr) };
    let slice_ptr = std::ptr::slice_from_raw_parts_mut(ptr, 4 + payload_len);
    let boxed: Box<[u8]> = unsafe { Box::from_raw(slice_ptr) };
    drop(boxed);
}
