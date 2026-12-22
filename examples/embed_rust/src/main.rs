//! `lull-core` embedding example: shows a custom `Host`, `register_fn`,
//! `register_native`, and `with_max_steps` sandbox usage.
//!
//! Run: `cargo run -p lull-embed-example`

use std::sync::Arc;

use lull_core::{Engine, ErrorKind, Host, LullError, NativeCtx, Value};

/// A minimal embedding host that closes off the outside world completely.
struct SandboxHost;

impl Host for SandboxHost {
    fn print(&self, text: &str) {
        println!("[lull] {}", text);
    }

    fn input(&self, _prompt: &str) -> Result<String, String> {
        Err("input is disabled".to_string())
    }

    fn resolve_module(&self, _from: Option<&str>, target: &str) -> Result<String, String> {
        Err(format!("module access is disabled: {}", target))
    }

    fn load_module(&self, resolved: &str) -> Result<String, String> {
        Err(format!("module cannot be read: {}", resolved))
    }

    fn clock_secs(&self) -> f64 {
        0.0
    }

    fn unix_secs(&self) -> f64 {
        0.0
    }

    fn format_date(&self, _fmt: Option<&str>) -> String {
        "1970-01-01 00:00:00".to_string()
    }

    fn sleep_secs(&self, _secs: f64) {}

    fn sleep_micros(&self, _micros: u64) {}
}

const SCRIPT: &str = r#"
var result: Number = square(9) + sum(2, 3)
print("calc=" + toString(result))
return result
"#;

fn main() {
    let mut engine = Engine::new(Arc::new(SandboxHost));
    engine.register_fn("square", |x: f64| x * x);
    engine.register_native("sum", |_ctx: &mut NativeCtx, args: &[Value]| {
        let mut total = 0.0;
        for a in args {
            let Some(n) = a.as_number() else {
                return Err(LullError::new(
                    ErrorKind::TypeError,
                    "sum accepts only Number values",
                ));
            };
            total += n;
        }
        Ok(Value::Number(total))
    });

    match engine.run(SCRIPT, "embed.lull") {
        Ok(v) if v.as_number() == Some(86.0) => {
            println!("embed ok: result=86");
        }
        Ok(other) => {
            eprintln!("unexpected result: {}", other.to_display_string());
            std::process::exit(1);
        }
        Err(e) => {
            eprintln!("execution error: {}", e);
            std::process::exit(1);
        }
    }

    // Step limit (sandbox fuel): stops an infinite loop with a RuntimeError.
    let mut limited = Engine::new(Arc::new(SandboxHost)).with_max_steps(50);
    match limited.run("loop(1000) { }", "sandbox.lull") {
        Err(e) if e.kind == ErrorKind::RuntimeError => {
            println!("sandbox: step limit triggered ({})", e.kind);
        }
        other => {
            eprintln!("sandbox expectation not met: {:?}", other);
            std::process::exit(1);
        }
    }
}
