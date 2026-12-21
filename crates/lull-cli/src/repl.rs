//! `lull repl`: line-by-line interactive execution with a persistent global environment.
//!
//! Multi-line blocks (`{ ... }`, `( ... )`, `[ ... ]`, `#[[ ... ]]`) are
//! collected with the `... ` continuation prompt until they are complete.
//! `exit`/`quit` or EOF ends the session. `nil` results are not printed; errors
//! are written to stderr and the session continues.

use std::io::{self, BufRead, IsTerminal, Write};
use std::process::ExitCode;
use std::sync::Arc;

use lull_core::{Engine, ReplSession, Value};

use crate::host::StdHost;

pub fn run() -> ExitCode {
    let interactive = io::stdin().is_terminal();
    let engine = Engine::new(Arc::new(StdHost::new()));
    let mut session = engine.repl_session();
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let mut buffer = String::new();

    loop {
        if interactive {
            let prompt = if buffer.trim().is_empty() {
                "lull> "
            } else {
                "... "
            };
            let mut out = io::stdout().lock();
            let _ = write!(out, "{}", prompt);
            let _ = out.flush();
        }

        let mut line = String::new();
        match input.read_line(&mut line) {
            Ok(0) => {
                if interactive {
                    println!();
                }
                if !buffer.trim().is_empty() {
                    evaluate(&mut session, &buffer);
                }
                break;
            }
            Ok(_) => {}
            Err(e) => {
                eprintln!("lull: could not read input: {}", e);
                return ExitCode::from(1);
            }
        }

        if buffer.trim().is_empty() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed == "exit" || trimmed == "quit" {
                break;
            }
        }

        buffer.push_str(&line);
        if is_incomplete(&buffer) {
            continue;
        }
        let src = std::mem::take(&mut buffer);
        evaluate(&mut session, &src);
    }
    ExitCode::SUCCESS
}

fn evaluate(session: &mut ReplSession, src: &str) {
    match session.eval(src, "<repl>") {
        Ok(Value::Nil) => {}
        Ok(v) => println!("{}", v.to_display_string()),
        Err(e) => eprintln!("{}", e),
    }
}

/// `true` if the source contains an unclosed delimiter or an unterminated
/// multi-line comment. Delimiters inside strings and comments are not counted;
/// single-line strings are considered closed at the newline (so lexer errors
/// are reported immediately).
fn is_incomplete(src: &str) -> bool {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut depth: i32 = 0;
    let mut in_block_comment = false;
    let mut in_string = false;
    let mut i = 0;

    while i < len {
        let c = bytes[i];
        if in_block_comment {
            if c == b']' && i + 1 < len && bytes[i + 1] == b']' {
                in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if in_string {
            if c == b'\\' {
                i += 2;
                continue;
            }
            if c == b'"' || c == b'\n' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        match c {
            b'#' if i + 2 < len && bytes[i + 1] == b'[' && bytes[i + 2] == b'[' => {
                in_block_comment = true;
                i += 3;
            }
            b'#' => {
                while i < len && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'"' => {
                in_string = true;
                i += 1;
            }
            b'{' | b'(' | b'[' => {
                depth += 1;
                i += 1;
            }
            b'}' | b')' | b']' => {
                depth -= 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    in_block_comment || depth > 0
}

#[cfg(test)]
mod tests {
    use super::is_incomplete;

    #[test]
    fn complete_and_incomplete_inputs() {
        assert!(!is_incomplete("var x = 1"));
        assert!(!is_incomplete("var x = 1\n"));
        assert!(is_incomplete("function f() {\n"));
        assert!(is_incomplete("if true {\n  print(1)\n"));
        assert!(!is_incomplete("if true {\n  print(1)\n}\n"));
        assert!(is_incomplete("var a = [1, 2,\n"));
        assert!(!is_incomplete("var a = [1, 2]\n"));
        assert!(is_incomplete("#[[ comment\n"));
        assert!(!is_incomplete("#[[ comment ]] \nvar x = 1\n"));
    }

    #[test]
    fn braces_in_strings_and_comments_are_ignored() {
        assert!(!is_incomplete("var s = \"{\""));
        assert!(!is_incomplete("var s = \"\\\"{\""));
        assert!(!is_incomplete("# open comment {\nvar x = 1"));
        assert!(is_incomplete("var s = \"}\"\nif true {\n"));
    }

    #[test]
    fn unclosed_string_is_not_treated_as_multiline() {
        assert!(!is_incomplete("var s = \"unterminated"));
    }
}
