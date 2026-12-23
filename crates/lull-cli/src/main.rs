//! `lull` command-line interface.
//!
//! `lull check <file.lull>`, `lull --check <file.lull>`, `lull disasm <file.lull>`,
//! `lull run <file.lull>` (with `StdHost`), `lull repl`, and `lull --version` / `lull -V`.

mod host;
mod repl;

use std::process::ExitCode;
use std::sync::Arc;

use host::StdHost;
use lull_core::Engine;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const USAGE: &str =
    "Usage: lull <command> <file.lull>\nCommands: check, --check, run, repl, disasm, --version (-V)";

fn usage_error() -> ExitCode {
    eprintln!("{}", USAGE);
    ExitCode::from(2)
}

fn read_source(path: &str) -> Result<String, ExitCode> {
    match std::fs::read_to_string(path) {
        Ok(s) => Ok(s),
        Err(e) => {
            eprintln!("Could not read file: {}: {}", path, e);
            Err(ExitCode::from(1))
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Shorthand: `lull file.lull` -> `lull run file.lull`.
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
        "--version" | "-V" => {
            if args.len() != 1 {
                return usage_error();
            }
            println!("lull {}", VERSION);
            ExitCode::SUCCESS
        }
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
        "--check" => {
            // Fast editor/CI check: lex + parse + temp pre-check + bytecode
            // compilation, without executing any user code.
            if args.len() != 2 {
                return usage_error();
            }
            let path = &args[1];
            let source = match read_source(path) {
                Ok(s) => s,
                Err(code) => return code,
            };
            let result = lull_core::engine::check(&source, path)
                .and_then(|()| lull_core::compile(&source, path).map(|_| ()));
            match result {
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
            eprintln!("lull: unknown command: {}", cmd);
            usage_error()
        }
    }
}
