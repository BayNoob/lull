//! `lull check` CLI integration tests.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

static COUNTER: AtomicU32 = AtomicU32::new(0);

const BIN: &str = env!("CARGO_BIN_EXE_lull");

fn run(args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .output()
        .expect("failed to run the lull binary")
}

/// Feeds source to `lull repl` over stdin.
fn run_repl(input: &str) -> Output {
    let mut child = Command::new(BIN)
        .arg("repl")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to start lull repl");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(input.as_bytes())
        .expect("failed to write repl input");
    child.wait_with_output().expect("failed to read repl output")
}

/// Writes a temporary `.lull` file for a test and returns its path.
fn write_temp_file(tag: &str, content: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let mut path = std::env::temp_dir();
    path.push(format!("lull_cli_check_{}_{}_{}.lull", std::process::id(), tag, n));
    fs::write(&path, content).expect("failed to write temporary file");
    path
}

fn cleanup(path: &Path) {
    let _ = fs::remove_file(path);
}

fn code(out: &Output) -> i32 {
    out.status.code().unwrap_or(-1)
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).to_string()
}

#[test]
fn version_flags_print_name_and_crate_version_exit_zero() {
    let expected = format!("lull {}\n", env!("CARGO_PKG_VERSION"));
    for flag in ["--version", "-V"] {
        let out = run(&[flag]);
        assert_eq!(code(&out), 0, "{} stderr: {}", flag, stderr(&out));
        assert_eq!(stdout(&out), expected, "{} stdout", flag);
        assert!(stderr(&out).is_empty(), "{} stderr: {}", flag, stderr(&out));
    }
    for args in [&["--version", "extra"][..], &["-V", "extra"][..]] {
        let out = run(args);
        assert_eq!(code(&out), 2, "usage error expected for {:?}", args);
        assert!(stdout(&out).is_empty(), "stdout: {}", stdout(&out));
        assert!(stderr(&out).contains("Usage"), "stderr: {}", stderr(&out));
    }
}

#[test]
fn check_valid_file_exit_zero_and_ok() {
    let f = write_temp_file("valid", "var x = 1 + 2\nprint(x)\n");
    let out = run(&["check", f.to_str().unwrap()]);
    let expected = format!("OK {}", f.display());
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    assert_eq!(stdout(&out).trim(), expected, "stdout: {:?}", stdout(&out));
    assert!(stderr(&out).is_empty(), "stderr should be empty: {}", stderr(&out));
    cleanup(&f);
}

#[test]
fn check_valid_file_with_temp_and_class_exit_zero() {
    let src = r#"
temp(2, 1) var key: String = "ABC"
print(temp.left(key).read)
public val C = class {
    public var name: String = "x"
    public function read(): String { return self.name }
}
switch 3 {
    case > 2 { print("big") }
    default { }
}
"#;
    let f = write_temp_file("valid_temp", src);
    let out = run(&["check", f.to_str().unwrap()]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    assert!(stdout(&out).starts_with("OK "));
    cleanup(&f);
}

#[test]
fn check_dot_number_key_is_syntax_error_exit_one() {
    let f = write_temp_file("dotnum", "var data = [\"a\"]\nvar x = data.0\n");
    let out = run(&["check", f.to_str().unwrap()]);
    assert_eq!(code(&out), 1, "stdout: {} stderr: {}", stdout(&out), stderr(&out));
    let err = stderr(&out);
    assert!(err.contains("SyntaxError"), "stderr: {}", err);
    assert!(err.contains("(2:"), "line information should be present: {}", err);
    assert!(stdout(&out).is_empty(), "stdout should be empty on error");
    cleanup(&f);
}

#[test]
fn check_temp_left_on_non_temp_is_temp_error_exit_one() {
    let f = write_temp_file("temperr", "var normalVar = 1\ntemp.left(normalVar)\n");
    let out = run(&["check", f.to_str().unwrap()]);
    assert_eq!(code(&out), 1, "stdout: {} stderr: {}", stdout(&out), stderr(&out));
    let err = stderr(&out);
    assert!(err.starts_with("TempError: "), "stderr: {}", err);
    assert!(err.contains("(2:"), "line information should be present: {}", err);
    cleanup(&f);
}

#[test]
fn check_unterminated_string_is_syntax_error_exit_one() {
    let f = write_temp_file("lexerr", "var s = \"unterminated\n");
    let out = run(&["check", f.to_str().unwrap()]);
    assert_eq!(code(&out), 1);
    assert!(stderr(&out).contains("SyntaxError"));
    cleanup(&f);
}

#[test]
fn check_nonexistent_file_exit_one() {
    let mut path = std::env::temp_dir();
    path.push(format!("lull_cli_missing_{}.lull", std::process::id()));
    let _ = fs::remove_file(&path);
    let out = run(&["check", path.to_str().unwrap()]);
    assert_eq!(code(&out), 1, "stderr: {}", stderr(&out));
    assert!(!stderr(&out).is_empty());
}

#[test]
fn no_args_prints_usage_exit_two() {
    let out = run(&[]);
    assert_eq!(code(&out), 2);
    assert!(stderr(&out).contains("Usage"), "stderr: {}", stderr(&out));
    assert!(stdout(&out).is_empty());
}

#[test]
fn check_without_file_prints_usage_exit_two() {
    let out = run(&["check"]);
    assert_eq!(code(&out), 2);
    assert!(stderr(&out).contains("Usage"), "stderr: {}", stderr(&out));
}

#[test]
fn check_with_extra_args_prints_usage_exit_two() {
    let f = write_temp_file("extra", "var x = 1\n");
    let out = run(&["check", f.to_str().unwrap(), "extra"]);
    assert_eq!(code(&out), 2);
    assert!(stderr(&out).contains("Usage"));
    cleanup(&f);
}

#[test]
fn unknown_command_exit_two() {
    let out = run(&["unknown"]);
    assert_eq!(code(&out), 2);
    assert!(stderr(&out).contains("Usage"), "stderr: {}", stderr(&out));
}

#[test]
fn repl_with_extra_args_prints_usage_exit_two() {
    let out = run(&["repl", "something.lull"]);
    assert_eq!(code(&out), 2);
    assert!(stderr(&out).contains("Usage"), "stderr: {}", stderr(&out));
    assert!(stdout(&out).is_empty(), "stdout: {}", stdout(&out));
}

// ----------------------------------------------------------------------
// `lull run`
// ----------------------------------------------------------------------

#[test]
fn run_valid_file_prints_and_exit_zero() {
    let f = write_temp_file(
        "run_ok",
        "var x = 1 + 2\nprint(\"x=\" + toString(x))\nprint(\"a\", 1, true)\n",
    );
    let out = run(&["run", f.to_str().unwrap()]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    assert_eq!(stdout(&out), "x=3\na 1 true\n");
    assert!(stderr(&out).is_empty(), "stderr should be empty: {}", stderr(&out));
    cleanup(&f);
}

#[test]
fn run_shorthand_single_lull_file_matches_run() {
    let f = write_temp_file("run_short", "print(\"short\")\n");
    let path = f.to_str().unwrap();
    let short = run(&[path]);
    let explicit = run(&["run", path]);
    assert_eq!(code(&short), 0, "stderr: {}", stderr(&short));
    assert_eq!(stdout(&short), "short\n");
    assert_eq!(stdout(&short), stdout(&explicit));
    assert!(stderr(&short).is_empty(), "stderr should be empty: {}", stderr(&short));
    cleanup(&f);
}

#[test]
fn run_shorthand_does_not_swallow_non_lull_unknown_command() {
    let out = run(&["unknown"]);
    assert_eq!(code(&out), 2);
    assert!(stderr(&out).contains("unknown"), "stderr: {}", stderr(&out));
}

#[test]
fn run_syntax_error_exit_one() {
    let f = write_temp_file("run_syntax", "var x = data.0\n");
    let out = run(&["run", f.to_str().unwrap()]);
    assert_eq!(code(&out), 1, "stdout: {} stderr: {}", stdout(&out), stderr(&out));
    assert!(stderr(&out).contains("SyntaxError"), "stderr: {}", stderr(&out));
    cleanup(&f);
}

#[test]
fn run_runtime_error_exit_one() {
    let f = write_temp_file("run_rt", "print(\"before\")\nerror(\"boom\")\n");
    let out = run(&["run", f.to_str().unwrap()]);
    assert_eq!(code(&out), 1, "stdout: {} stderr: {}", stdout(&out), stderr(&out));
    assert!(stdout(&out).contains("before"), "stdout: {}", stdout(&out));
    let err = stderr(&out);
    assert!(err.contains("RuntimeError"), "stderr: {}", err);
    assert!(err.contains("boom"), "stderr: {}", err);
    cleanup(&f);
}

#[test]
fn run_imports_relative_module_from_caller_dir() {
    let dir = std::env::temp_dir().join(format!("lull_cli_mod_{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    let util = dir.join("helper.lull");
    fs::write(
        &util,
        "private var k = 3\npublic function triple(x: Number): Number { return x * k }\n",
    )
    .unwrap();
    let main = dir.join("main.lull");
    fs::write(
        &main,
        "var u = import(\"helper\")\nprint(\"result=\" + toString(u.triple(7)))\n",
    )
    .unwrap();
    let out = run(&["run", main.to_str().unwrap()]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    assert_eq!(stdout(&out), "result=21\n");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn run_nonexistent_file_exit_one() {
    let mut path = std::env::temp_dir();
    path.push(format!("lull_cli_run_missing_{}.lull", std::process::id()));
    let _ = fs::remove_file(&path);
    let out = run(&["run", path.to_str().unwrap()]);
    assert_eq!(code(&out), 1, "stderr: {}", stderr(&out));
    assert!(!stderr(&out).is_empty());
}

#[test]
fn run_without_file_or_extra_args_exit_two() {
    let out = run(&["run"]);
    assert_eq!(code(&out), 2);
    assert!(stderr(&out).contains("Usage"), "stderr: {}", stderr(&out));

    let f = write_temp_file("run_extra", "var x = 1\n");
    let out = run(&["run", f.to_str().unwrap(), "extra"]);
    assert_eq!(code(&out), 2);
    assert!(stderr(&out).contains("Usage"));
    cleanup(&f);
}

#[test]
fn run_examples_main_end_to_end() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("main.lull");
    let out = run(&["run", path.to_str().unwrap()]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let text = stdout(&out);
    for expected in [
        "Sum: 7",
        "Double: 10",
        "BayNoob (75) -> alive",
        "msg=channel-ok",
        "Done\t\"lull\"\\v0.5.0",
    ] {
        assert!(text.contains(expected), "expected line missing: {:?}\nstdout:\n{}", expected, text);
    }
    assert!(stderr(&out).is_empty(), "stderr should be empty: {}", stderr(&out));
}

// ----------------------------------------------------------------------
// `lull repl`
// ----------------------------------------------------------------------

#[test]
fn repl_evaluates_expressions_and_persists_globals() {
    let out = run_repl("var x = 40\nx + 2\nprint(\"hello\")\n");
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.lines().any(|l| l.trim() == "42"), "stdout: {:?}", text);
    assert!(text.lines().any(|l| l.trim() == "hello"), "stdout: {:?}", text);
    assert!(stderr(&out).is_empty(), "stderr: {}", stderr(&out));
}

#[test]
fn repl_multiline_block_and_function() {
    let out = run_repl("function square(n) {\n  return n * n\n}\nsquare(7)\n");
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.lines().any(|l| l.trim() == "49"), "stdout: {:?}", text);
    assert!(stderr(&out).is_empty(), "stderr: {}", stderr(&out));
}

#[test]
fn repl_multiline_block_comment() {
    let out = run_repl("#[[\n multi-line comment\n]]\nvar y = 5\ny\n");
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.lines().any(|l| l.trim() == "5"), "stdout: {:?}", text);
    assert!(stderr(&out).is_empty(), "stderr: {}", stderr(&out));
}

#[test]
fn repl_errors_do_not_end_session() {
    let out = run_repl("var a = 1\nvar b = data.0\na + 2\nerror(\"explode\")\na + 3\n");
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.lines().any(|l| l.trim() == "3"), "stdout: {:?}", text);
    assert!(text.lines().any(|l| l.trim() == "4"), "stdout: {:?}", text);
    let err = stderr(&out);
    assert!(err.contains("SyntaxError"), "stderr: {}", err);
    assert!(err.contains("RuntimeError"), "stderr: {}", err);
}

#[test]
fn repl_exit_and_quit_end_session() {
    let out = run_repl("var x = 1\nexit\nprint(\"must-not-print\")\n");
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    assert!(!stdout(&out).contains("must-not-print"), "stdout: {:?}", stdout(&out));

    let out = run_repl("quit\nprint(\"must-not-print\")\n");
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    assert!(!stdout(&out).contains("must-not-print"), "stdout: {:?}", stdout(&out));
}

#[test]
fn repl_eof_at_incomplete_buffer_reports_syntax_error() {
    let out = run_repl("if true {\n");
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    assert!(
        stderr(&out).contains("SyntaxError"),
        "stderr: {}",
        stderr(&out)
    );
}

// ----------------------------------------------------------------------
// `lull disasm`
// ----------------------------------------------------------------------

#[test]
fn disasm_valid_file_exit_zero_with_opcodes_and_positions() {
    let f = write_temp_file("disasm", "var x = 1 + 2\nprint(x)\n");
    let out = run(&["disasm", f.to_str().unwrap()]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("CONST"), "stdout: {}", text);
    assert!(text.contains("ADD"), "stdout: {}", text);
    assert!(text.contains("CALL"), "stdout: {}", text);
    // Every opcode line starts with a sequential 4-digit index and contains line:column.
    let mut body = text.lines();
    assert!(
        body.next().unwrap_or("").starts_with("=="),
        "first line should be a header: {:?}",
        text.lines().next()
    );
    for (i, line) in body.enumerate() {
        assert!(
            line.starts_with(&format!("{:04}  ", i)),
            "line {} should start with its index: {:?}",
            i,
            line
        );
        // The implicit program epilogue (Nil; Return) carries no position; all
        // other lines include source line:column information.
        let has_pos = line.contains("; 1:") || line.contains("; 2:");
        let implicit_epilogue = line.contains("NIL") || line.contains("RETURN");
        assert!(has_pos || implicit_epilogue, "missing position: {:?}", line);
    }
    assert!(stderr(&out).is_empty(), "stderr should be empty: {}", stderr(&out));
    cleanup(&f);
}

#[test]
fn disasm_jump_targets_printed_in_valid_range() {
    let f = write_temp_file(
        "disasm_jump",
        "var i = 0\nwhile i < 3 { i++ }\nif i == 3 { print(\"a\") } else { print(\"b\") }\n",
    );
    let out = run(&["disasm", f.to_str().unwrap()]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("JUMP"), "stdout: {}", text);
    let op_count = text.lines().filter(|l| !l.starts_with("==")).count();
    for line in text.lines().filter(|l| l.contains("->")) {
        let target = line
            .split("->")
            .nth(1)
            .and_then(|s| s.trim().split_whitespace().next())
            .and_then(|s| s.parse::<usize>().ok());
        let target = target.unwrap_or_else(|| panic!("could not parse jump target: {:?}", line));
        assert!(target <= op_count, "target {} > opcode count {}: {:?}", target, op_count, line);
    }
    cleanup(&f);
}

#[test]
fn disasm_invalid_syntax_exit_one() {
    let f = write_temp_file("disasm_bad", "var x = data.0\n");
    let out = run(&["disasm", f.to_str().unwrap()]);
    assert_eq!(code(&out), 1, "stdout: {} stderr: {}", stdout(&out), stderr(&out));
    let err = stderr(&out);
    assert!(err.contains("SyntaxError"), "stderr: {}", err);
    assert!(stdout(&out).is_empty(), "stdout should be empty on error");
    cleanup(&f);
}

#[test]
fn disasm_nonexistent_file_exit_one() {
    let mut path = std::env::temp_dir();
    path.push(format!("lull_cli_disasm_missing_{}.lull", std::process::id()));
    let _ = fs::remove_file(&path);
    let out = run(&["disasm", path.to_str().unwrap()]);
    assert_eq!(code(&out), 1, "stderr: {}", stderr(&out));
    assert!(!stderr(&out).is_empty());
    assert!(stdout(&out).is_empty());
}

#[test]
fn disasm_without_file_or_extra_args_exit_two() {
    let out = run(&["disasm"]);
    assert_eq!(code(&out), 2);
    assert!(stderr(&out).contains("Usage"), "stderr: {}", stderr(&out));

    let f = write_temp_file("disasm_extra", "var x = 1\n");
    let out = run(&["disasm", f.to_str().unwrap(), "extra"]);
    assert_eq!(code(&out), 2);
    assert!(stderr(&out).contains("Usage"), "stderr: {}", stderr(&out));
    cleanup(&f);
}

#[test]
fn disasm_faz3_constructs_include_nested_function_protos() {
    let f = write_temp_file(
        "disasm_fn",
        "function f(x) { return x + 1 }\nprint(f(2))\n",
    );
    let out = run(&["disasm", f.to_str().unwrap()]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("<main>"), "stdout: {}", text);
    assert!(text.contains("MAKE_CLOSURE"), "stdout: {}", text);
    assert!(text.contains(":: f "), "nested proto header missing: {}", text);
    assert!(stderr(&out).is_empty(), "stderr should be empty: {}", stderr(&out));
    cleanup(&f);
}

#[test]
fn disasm_examples_main_exit_zero() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("main.lull");
    let out = run(&["disasm", path.to_str().unwrap()]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("MAKE_CLASS"), "stdout: {}", text);
    assert!(text.contains("IMPORT"), "stdout: {}", text);
    assert!(text.contains("MAKE_CLOSURE"), "stdout: {}", text);
    assert!(stderr(&out).is_empty(), "stderr should be empty: {}", stderr(&out));
}

#[test]
fn double_dash_check_compiles_valid_file_without_executing() {
    let f = write_temp_file("double_check_ok", "print(\"must-not-run\")\nvar x = 1 + 2\n");
    let out = run(&["--check", f.to_str().unwrap()]);
    let expected = format!("OK {}", f.display());
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    assert_eq!(stdout(&out).trim(), expected, "stdout: {:?}", stdout(&out));
    assert!(!stdout(&out).contains("must-not-run"), "must not execute the program");
    assert!(stderr(&out).is_empty(), "stderr: {}", stderr(&out));
    cleanup(&f);
}

#[test]
fn double_dash_check_reports_compiler_only_errors_with_position() {
    // `for-in` over a non-`pairs` iterable parses fine but fails in the compiler.
    let f = write_temp_file("double_check_compile_err", "var arr = [1, 2]\nfor x in arr { print(x) }\n");
    let out = run(&["--check", f.to_str().unwrap()]);
    assert_eq!(code(&out), 1, "stdout: {} stderr: {}", stdout(&out), stderr(&out));
    let err = stderr(&out);
    assert!(err.contains("SyntaxError"), "stderr: {}", err);
    assert!(err.contains("pairs"), "stderr: {}", err);
    assert!(err.contains("(2:"), "line information should be present: {}", err);
    assert!(stdout(&out).is_empty(), "stdout should be empty on error");
    cleanup(&f);
}

#[test]
fn double_dash_check_without_file_prints_usage_exit_two() {
    let out = run(&["--check"]);
    assert_eq!(code(&out), 2);
    assert!(stderr(&out).contains("Usage"), "stderr: {}", stderr(&out));
}

#[test]
fn double_dash_check_accepts_string_interpolation() {
    let f = write_temp_file(
        "check_interp_ok",
        "var x = 2\nprint(\"x={x}, sum={x + 1}\")\n",
    );
    let out = run(&["--check", f.to_str().unwrap()]);
    let expected = format!("OK {}", f.display());
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    assert_eq!(stdout(&out).trim(), expected, "stdout: {:?}", stdout(&out));
    assert!(!stdout(&out).contains("x=2"), "must not execute the program");
    assert!(stderr(&out).is_empty(), "stderr: {}", stderr(&out));
    cleanup(&f);
}

#[test]
fn double_dash_check_reports_interpolation_errors_with_real_position() {
    let f = write_temp_file(
        "check_interp_err",
        "var x = 1\nvar s = \"v: {1 + @}\"\n",
    );
    let out = run(&["--check", f.to_str().unwrap()]);
    assert_eq!(code(&out), 1, "stdout: {} stderr: {}", stdout(&out), stderr(&out));
    let err = stderr(&out);
    assert!(err.contains("SyntaxError"), "stderr: {}", err);
    assert!(err.contains("(2:18)"), "position should be shifted into the source: {}", err);
    assert!(stdout(&out).is_empty(), "stdout should be empty on error");
    cleanup(&f);

    let f = write_temp_file(
        "check_interp_empty_err",
        "var s = \"a {} b\"\n",
    );
    let out = run(&["--check", f.to_str().unwrap()]);
    assert_eq!(code(&out), 1, "stdout: {} stderr: {}", stdout(&out), stderr(&out));
    let err = stderr(&out);
    assert!(err.contains("Empty interpolation"), "stderr: {}", err);
    assert!(err.contains("(1:12)"), "position should point at '{{': {}", err);
    cleanup(&f);
}

#[test]
fn run_fs_module_roundtrip_with_std_host() {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let mut dir = std::env::temp_dir();
    dir.push(format!("lull_cli_fs_{}_{}", std::process::id(), n));
    let d = dir.to_string_lossy().replace('\\', "/");
    let src = format!(
        "var fs = import(\"fs\")\n\
var d = \"{d}\"\n\
fs.mkdir(d)\n\
fs.write(d + \"/a.txt\", \"hello\")\n\
fs.append(d + \"/b.txt\", \"x\")\n\
fs.append(d + \"/b.txt\", \"y\")\n\
var listed = fs.listDir(d).join(\",\")\n\
var text = fs.read(d + \"/a.txt\")\n\
var has = fs.exists(d + \"/b.txt\")\n\
fs.remove(d + \"/a.txt\")\n\
fs.remove(d + \"/b.txt\")\n\
var gone = fs.exists(d + \"/a.txt\")\n\
fs.remove(d)\n\
var dirGone = fs.exists(d)\n\
print(listed + \"|\" + text + \"|\" + toString(has) + \"|\" + toString(gone) + \"|\" + toString(dirGone))\n"
    );
    let f = write_temp_file("fs_ok", &src);
    let out = run(&["run", f.to_str().unwrap()]);
    cleanup(&f);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    assert_eq!(stdout(&out), "a.txt,b.txt|hello|true|false|false\n");
    assert!(stderr(&out).is_empty(), "stderr: {}", stderr(&out));
}

#[test]
fn run_fs_missing_file_is_runtime_error_exit_one() {
    let f = write_temp_file(
        "fs_missing",
        "var fs = import(\"fs\")\nvar t = fs.read(\"__lull_missing_file_never_exists__.txt\")\n",
    );
    let out = run(&["run", f.to_str().unwrap()]);
    cleanup(&f);
    assert_eq!(code(&out), 1);
    let err = stderr(&out);
    assert!(err.contains("RuntimeError"), "stderr: {}", err);
    assert!(err.contains("fs error:"), "stderr: {}", err);
}

#[test]
fn check_examples_pass_via_cli() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples");
    for name in ["main.lull", "math_util.lull"] {
        let path = root.join(name);
        let out = run(&["check", path.to_str().unwrap()]);
        assert_eq!(
            code(&out),
            0,
            "{} check failed. stderr: {}",
            name,
            stderr(&out)
        );
        assert!(stdout(&out).starts_with("OK "));
    }
}
