//! `lull-core` gömme örneği: özel `Host`, `register_fn`, `register_native`
//! ve `with_max_steps` sandbox kullanımını gösterir.
//!
//! Çalıştırma: `cargo run -p lull-embed-example`

use std::sync::Arc;

use lull_core::{Engine, ErrorKind, Host, LullError, NativeCtx, Value};

/// Dış dünyayı tamamen kapatan basit gömme host'u.
struct SandboxHost;

impl Host for SandboxHost {
    fn print(&self, text: &str) {
        println!("[lull] {}", text);
    }

    fn input(&self, _prompt: &str) -> Result<String, String> {
        Err("girdi kapali".to_string())
    }

    fn resolve_module(&self, _from: Option<&str>, target: &str) -> Result<String, String> {
        Err(format!("modul erisimi kapali: {}", target))
    }

    fn load_module(&self, resolved: &str) -> Result<String, String> {
        Err(format!("modul okunamaz: {}", resolved))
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
var sonuc: Number = kare(9) + topla(2, 3)
print("hesap=" + toString(sonuc))
return sonuc
"#;

fn main() {
    let mut engine = Engine::new(Arc::new(SandboxHost));
    engine.register_fn("kare", |x: f64| x * x);
    engine.register_native("topla", |_ctx: &mut NativeCtx, args: &[Value]| {
        let mut total = 0.0;
        for a in args {
            let Value::Number(n) = a else {
                return Err(LullError::new(
                    ErrorKind::TypeError,
                    "topla yalnizca Number bekler",
                ));
            };
            total += n;
        }
        Ok(Value::Number(total))
    });

    match engine.run(SCRIPT, "embed.lull") {
        Ok(Value::Number(n)) if n == 86.0 => {
            println!("embed tamam: sonuc={}", n);
        }
        Ok(other) => {
            eprintln!("beklenmeyen sonuc: {}", other.to_display_string());
            std::process::exit(1);
        }
        Err(e) => {
            eprintln!("calisma hatasi: {}", e);
            std::process::exit(1);
        }
    }

    // Adım limiti (sandbox fuel): sonsuz döngüyü RuntimeError ile keser.
    let mut limited = Engine::new(Arc::new(SandboxHost)).with_max_steps(50);
    match limited.run("loop(1000) { }", "sandbox.lull") {
        Err(e) if e.kind == ErrorKind::RuntimeError => {
            println!("sandbox: adim limiti calisti ({})", e.kind);
        }
        other => {
            eprintln!("sandbox beklentisi karsilanmadi: {:?}", other);
            std::process::exit(1);
        }
    }
}
