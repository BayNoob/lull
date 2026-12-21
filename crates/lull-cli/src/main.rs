//! `lull` komut satırı arayüzü.
//!
//! `lull check <dosya.lull>`, `lull disasm <dosya.lull>`,
//! `lull run <dosya.lull>` (`StdHost` ile) ve `lull repl`.

mod host;
mod repl;

use std::process::ExitCode;
use std::sync::Arc;

use host::StdHost;
use lull_core::Engine;

const USAGE: &str = "Kullanim: lull <komut> <dosya.lull>\nKomutlar: check, run, repl, disasm";

fn usage_error() -> ExitCode {
    eprintln!("{}", USAGE);
    ExitCode::from(2)
}

fn read_source(path: &str) -> Result<String, ExitCode> {
    match std::fs::read_to_string(path) {
        Ok(s) => Ok(s),
        Err(e) => {
            eprintln!("Dosya okunamadi: {}: {}", path, e);
            Err(ExitCode::from(1))
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Kisayol: `lull dosya.lull` -> `lull run dosya.lull`.
    let args = match args.as_slice() {
        [first] if first.to_ascii_lowercase().ends_with(".lull") => {
            vec!["run".to_string(), first.clone()]
        }
        _ => args,
    };
    let Some(cmd) = args.first() else {
        return usage_error();
    };

    match cmd.as_str() {
        "check" => {
            if args.len() != 2 {
                return usage_error();
            }
            let path = &args[1];
            let source = match read_source(path) {
                Ok(s) => s,
                Err(code) => return code,
            };
            match lull_core::engine::check(&source, path) {
                Ok(()) => {
                    println!("OK {}", path);
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{}", e);
                    ExitCode::from(1)
                }
            }
        }
        "disasm" => {
            if args.len() != 2 {
                return usage_error();
            }
            let path = &args[1];
            let source = match read_source(path) {
                Ok(s) => s,
                Err(code) => return code,
            };
            match lull_core::engine::disasm(&source, path) {
                Ok(text) => {
                    print!("{}", text);
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{}", e);
                    ExitCode::from(1)
                }
            }
        }
        "run" => {
            if args.len() != 2 {
                return usage_error();
            }
            let path = &args[1];
            let source = match read_source(path) {
                Ok(s) => s,
                Err(code) => return code,
            };
            let mut engine = Engine::new(Arc::new(StdHost::new()));
            match engine.run(&source, path) {
                Ok(_) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("{}", e);
                    ExitCode::from(1)
                }
            }
        }
        "repl" => {
            if args.len() != 1 {
                return usage_error();
            }
            repl::run()
        }
        _ => {
            eprintln!("lull: bilinmeyen komut: {}", cmd);
            usage_error()
        }
    }
}
