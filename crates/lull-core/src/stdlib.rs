//! `lull` v0.5.0 built-in functions and methods (Phase 3 scope).
//!
//! Global builtins: `print`, `input`, `typeof`, `toString`, `toNumber`, `len`,
//! `error`, `pairs`, plus the table-shaped globals `time`, `task`, `math`,
//! `random` and the virtual modules `import("json")` / `import("fs")`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use crate::error::{ErrorKind, LullError};
use crate::fxhash::FxHashMap;
use crate::host::FsError;
use crate::json;
use crate::table::Table;
use crate::value::{
    type_error, BoundNative, GlobalEnv, MethodKind, NativeCtx, NativeFunction, Value, View,
};

fn arity_err(name: &str, expected: &str, got: usize) -> LullError {
    LullError::new(
        ErrorKind::TypeError,
        format!(
            "{} expects {}, got: {}",
            name, expected, got
        ),
    )
}

/// Returns all global builtins, callable by name.
pub fn builtins() -> FxHashMap<Arc<str>, Arc<NativeFunction>> {
    let mut map: FxHashMap<Arc<str>, Arc<NativeFunction>> = FxHashMap::default();

    let mut add = |name: &str,
                   func: fn(&mut NativeCtx, &[Value]) -> Result<Value, LullError>| {
        let nf = Arc::new(NativeFunction::new(name, func));
        map.insert(Arc::from(name), nf);
    };

    add("print", builtin_print);
    add("input", builtin_input);
    add("typeof", builtin_typeof);
    add("toString", builtin_to_string);
    add("toNumber", builtin_to_number);
    add("len", builtin_len);
    add("error", builtin_error);
    add("pairs", builtin_pairs);

    map
}

/// Table-shaped built-in global such as `time` / `task` / `math` / `random`.
/// The VM calls this during global resolution (after registered natives).
pub fn builtin_table(name: &str) -> Option<Value> {
    match name {
        "time" => Some(make_time_table()),
        "task" => Some(make_task_table()),
        "math" => Some(make_math_table()),
        "random" => Some(make_random_table()),
        _ => None,
    }
}

/// Virtual built-in module returned by `import("json")` / `import("fs")`.
/// Returns `None` for any other module name.
pub fn builtin_module(name: &str) -> Option<Value> {
    let value = match name {
        "json" => table_from_members(&[
            ("parse", "parse", builtin_json_parse),
            ("stringify", "stringify", builtin_json_stringify),
        ]),
        "fs" => table_from_members(&[
            ("read", "read", builtin_fs_read),
            ("write", "write", builtin_fs_write),
            ("append", "append", builtin_fs_append),
            ("exists", "exists", builtin_fs_exists),
            ("remove", "remove", builtin_fs_remove),
            ("listDir", "listDir", builtin_fs_list_dir),
            ("mkdir", "mkdir", builtin_fs_mkdir),
        ]),
        _ => return None,
    };
    if let View::Table(t) = value.view() {
        t.borrow_mut().mark_builtin_module();
    }
    Some(value)
}

fn make_time_table() -> Value {
    table_from_members(&[
        ("sleep", "sleep", builtin_time_sleep),
        ("wait", "wait", builtin_time_wait),
        ("clock", "clock", builtin_time_clock),
        ("os", "os", builtin_time_os),
        ("date", "date", builtin_time_date),
    ])
}

fn make_task_table() -> Value {
    table_from_members(&[
        ("spawn", "spawn", builtin_task_spawn),
        ("thread", "thread", builtin_task_thread),
        ("channel", "channel", builtin_task_channel),
    ])
}

fn table_from_members(
    members: &[(&str, &str, fn(&mut NativeCtx, &[Value]) -> Result<Value, LullError>)],
) -> Value {
    let mut table = Table::new();
    for (key, name, func) in members {
        let nf = Arc::new(NativeFunction::new(*name, *func));
        let _ = table.set(Value::from_str(key), Value::Native(nf));
    }
    Value::Table(Rc::new(RefCell::new(table)))
}

fn builtin_print(ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    let parts: Vec<String> = args.iter().map(|v| v.to_display_string()).collect();
    ctx.host.print(&parts.join(" "));
    Ok(Value::Nil)
}

fn builtin_input(ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    let prompt: &str = match args.len() {
        0 => "",
        1 => match args[0].view() {
            View::String(s) => s.as_str(),
            _ => return Err(type_error("String", &args[0])),
        },
        n => return Err(arity_err("input", "0 or 1 arguments", n)),
    };
    match ctx.host.input(prompt) {
        Ok(s) => Ok(Value::from_string(s)),
        Err(e) => Err(LullError::new(
            ErrorKind::RuntimeError,
            format!("input error: {}", e),
        )),
    }
}

fn builtin_typeof(_ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    if args.len() != 1 {
        return Err(arity_err("typeof", "exactly 1 argument", args.len()));
    }
    Ok(Value::from_str(args[0].type_name()))
}

fn builtin_to_string(ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    if args.len() != 1 {
        return Err(arity_err("toString", "exactly 1 argument", args.len()));
    }
    let v = &args[0];
    if let View::Number(n) = v.view() {
        if n.is_finite() && n.fract() == 0.0 && n.abs() < 1e15 {
            let key = n as i64;
            return Ok(ctx
                .int_cache
                .borrow_mut()
                .get_or_insert(key, || Value::String(v.to_display_rc())));
        }
    }
    Ok(Value::String(v.to_display_rc()))
}

fn builtin_to_number(_ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    if args.len() != 1 {
        return Err(arity_err("toNumber", "exactly 1 argument", args.len()));
    }
    match args[0].view() {
        View::Number(n) => Ok(Value::Number(n)),
        View::String(s) => match s.parse::<f64>() {
            Ok(n) => Ok(Value::Number(n)),
            Err(_) => Ok(Value::Nil),
        },
        View::Bool(b) => Ok(Value::Number(if b { 1.0 } else { 0.0 })),
        _ => Err(LullError::new(
            ErrorKind::TypeError,
            format!(
                "toNumber argument must be Number, String or Boolean, found: {}",
                args[0].type_name()
            ),
        )),
    }
}

fn builtin_len(_ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    if args.len() != 1 {
        return Err(arity_err("len", "exactly 1 argument", args.len()));
    }
    match args[0].view() {
        View::String(s) => Ok(Value::Number(s.chars().count() as f64)),
        View::Table(t) => Ok(Value::Number(t.borrow().len() as f64)),
        _ => Err(type_error("String or Table", &args[0])),
    }
}

fn builtin_error(_ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    if args.len() != 1 {
        return Err(arity_err("error", "exactly 1 argument", args.len()));
    }
    Err(LullError::new(
        ErrorKind::RuntimeError,
        args[0].to_display_string(),
    ))
}

fn builtin_pairs(_ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    if args.len() == 1 && !matches!(args[0].view(), View::Table(_)) {
        return Err(type_error("Table", &args[0]));
    }
    Err(LullError::new(
        ErrorKind::ValueError,
        "pairs can only be used inside 'for k, v in pairs(table)'",
    ))
}

// ----------------------------------------------------------------------
// time
// ----------------------------------------------------------------------

fn sleep_arg(name: &str, args: &[Value]) -> Result<f64, LullError> {
    if args.len() != 1 {
        return Err(arity_err(name, "exactly 1 argument", args.len()));
    }
    let View::Number(n) = args[0].view() else {
        return Err(type_error("Number", &args[0]));
    };
    if n.is_nan() || n.is_infinite() || n < 0.0 {
        return Err(LullError::new(
            ErrorKind::ValueError,
            format!("time.{} duration cannot be negative: {}", name, n),
        ));
    }
    Ok(n)
}

fn builtin_time_sleep(ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    let secs = sleep_arg("sleep", args)?;
    ctx.host.sleep_secs(secs);
    Ok(Value::Nil)
}

fn builtin_time_wait(ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    let secs = sleep_arg("wait", args)?;
    let start = ctx.host.clock_secs();
    ctx.host.sleep_secs(secs);
    let elapsed = ctx.host.clock_secs() - start;
    Ok(Value::Number(elapsed))
}

fn builtin_time_clock(ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    if !args.is_empty() {
        return Err(arity_err("clock", "exactly 0 arguments", args.len()));
    }
    Ok(Value::Number(ctx.host.clock_secs()))
}

fn builtin_time_os(_ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    if !args.is_empty() {
        return Err(arity_err("os", "exactly 0 arguments", args.len()));
    }
    // Compile-time constant; not an OS call or I/O.
    Ok(Value::from_str(std::env::consts::OS))
}

fn builtin_time_date(ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    match args.len() {
        0 => Ok(Value::from_string(ctx.host.format_date(None))),
        1 => match args[0].view() {
            View::String(s) => Ok(Value::from_string(ctx.host.format_date(Some(s.as_str())))),
            _ => Err(type_error("String", &args[0])),
        },
        n => Err(arity_err("date", "0 or 1 arguments", n)),
    }
}

// ----------------------------------------------------------------------
// task
// ----------------------------------------------------------------------

fn builtin_task_spawn(ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    create_task_thread(ctx, args, true)
}

fn builtin_task_thread(ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    create_task_thread(ctx, args, false)
}

fn create_task_thread(
    ctx: &mut NativeCtx,
    args: &[Value],
    auto_start: bool,
) -> Result<Value, LullError> {
    let Some(factory) = ctx.thread_factory.clone() else {
        return Err(LullError::new(
            ErrorKind::RuntimeError,
            "task cannot be used in this context",
        ));
    };
    if args.is_empty() {
        return Err(LullError::new(
            ErrorKind::TypeError,
            "task function expects at least 1 argument (a function)",
        ));
    }
    factory(&args[0], &args[1..], auto_start)
}

fn builtin_task_channel(_ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    if !args.is_empty() {
        return Err(arity_err("channel", "exactly 0 arguments", args.len()));
    }
    Ok(crate::task::new_channel())
}

// ----------------------------------------------------------------------
// math
// ----------------------------------------------------------------------

fn expect_arity(name: &str, args: &[Value], expected: usize) -> Result<(), LullError> {
    if args.len() != expected {
        let text = if expected == 1 {
            "exactly 1 argument".to_string()
        } else {
            format!("exactly {} arguments", expected)
        };
        return Err(arity_err(name, &text, args.len()));
    }
    Ok(())
}

fn num_arg(name: &str, args: &[Value], index: usize) -> Result<f64, LullError> {
    match args.get(index) {
        Some(v) => match v.view() {
            View::Number(n) => Ok(n),
            _ => Err(type_error("Number", v)),
        },
        None => Err(arity_err(
            name,
            "exactly 1 argument",
            args.len(),
        )),
    }
}

fn make_math_table() -> Value {
    let value = table_from_members(&[
        ("abs", "abs", builtin_math_abs),
        ("floor", "floor", builtin_math_floor),
        ("ceil", "ceil", builtin_math_ceil),
        ("round", "round", builtin_math_round),
        ("trunc", "trunc", builtin_math_trunc),
        ("sqrt", "sqrt", builtin_math_sqrt),
        ("pow", "pow", builtin_math_pow),
        ("sign", "sign", builtin_math_sign),
        ("min", "min", builtin_math_min),
        ("max", "max", builtin_math_max),
        ("clamp", "clamp", builtin_math_clamp),
    ]);
    if let View::Table(t) = value.view() {
        let mut t = t.borrow_mut();
        let _ = t.set(Value::from_str("pi"), Value::Number(std::f64::consts::PI));
        let _ = t.set(Value::from_str("e"), Value::Number(std::f64::consts::E));
    }
    value
}

macro_rules! math_unary {
    ($fn_name:ident, $label:literal, $method:ident) => {
        fn $fn_name(_ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
            expect_arity($label, args, 1)?;
            let n = num_arg($label, args, 0)?;
            Ok(Value::Number(n.$method()))
        }
    };
}

math_unary!(builtin_math_abs, "abs", abs);
math_unary!(builtin_math_floor, "floor", floor);
math_unary!(builtin_math_ceil, "ceil", ceil);
math_unary!(builtin_math_round, "round", round);
math_unary!(builtin_math_trunc, "trunc", trunc);
math_unary!(builtin_math_sqrt, "sqrt", sqrt);

fn builtin_math_pow(_ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    expect_arity("pow", args, 2)?;
    let base = num_arg("pow", args, 0)?;
    let exp = num_arg("pow", args, 1)?;
    Ok(Value::Number(base.powf(exp)))
}

fn builtin_math_sign(_ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    expect_arity("sign", args, 1)?;
    let n = num_arg("sign", args, 0)?;
    let sign = if n.is_nan() {
        n
    } else if n > 0.0 {
        1.0
    } else if n < 0.0 {
        -1.0
    } else {
        0.0
    };
    Ok(Value::Number(sign))
}

fn variadic_numbers(name: &str, args: &[Value]) -> Result<Vec<f64>, LullError> {
    if args.len() < 2 {
        return Err(arity_err(name, "at least 2 arguments", args.len()));
    }
    let mut out = Vec::with_capacity(args.len());
    for a in args {
        match a.view() {
            View::Number(n) => out.push(n),
            _ => return Err(type_error("Number", a)),
        }
    }
    Ok(out)
}

fn builtin_math_min(_ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    let nums = variadic_numbers("min", args)?;
    let mut best = nums[0];
    for n in &nums[1..] {
        best = best.min(*n);
    }
    Ok(Value::Number(best))
}

fn builtin_math_max(_ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    let nums = variadic_numbers("max", args)?;
    let mut best = nums[0];
    for n in &nums[1..] {
        best = best.max(*n);
    }
    Ok(Value::Number(best))
}

fn builtin_math_clamp(_ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    expect_arity("clamp", args, 3)?;
    let n = num_arg("clamp", args, 0)?;
    let lo = num_arg("clamp", args, 1)?;
    let hi = num_arg("clamp", args, 2)?;
    if lo > hi {
        return Err(LullError::new(
            ErrorKind::ValueError,
            format!("math.clamp lower bound {} is greater than upper bound {}", lo, hi),
        ));
    }
    let clamped = if n < lo {
        lo
    } else if n > hi {
        hi
    } else {
        n
    };
    Ok(Value::Number(clamped))
}

// ----------------------------------------------------------------------
// random
// ----------------------------------------------------------------------

fn make_random_table() -> Value {
    table_from_members(&[
        ("seed", "seed", builtin_random_seed),
        ("float", "float", builtin_random_float),
        ("next", "next", builtin_random_float),
        ("int", "int", builtin_random_int),
        ("bool", "bool", builtin_random_bool),
        ("pick", "pick", builtin_random_pick),
        ("shuffle", "shuffle", builtin_random_shuffle),
    ])
}

fn builtin_random_seed(ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    expect_arity("seed", args, 1)?;
    let View::Number(n) = args[0].view() else {
        return Err(type_error("Number", &args[0]));
    };
    if !n.is_finite() {
        return Err(LullError::new(
            ErrorKind::ValueError,
            "random.seed expects a finite Number",
        ));
    }
    ctx.rng.seed(n.to_bits());
    Ok(Value::Nil)
}

fn builtin_random_float(ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    expect_arity("float", args, 0)?;
    Ok(Value::Number(ctx.rng.next_f64()))
}

const SAFE_INT_MAX: f64 = 9_007_199_254_740_991.0; // 2^53 - 1

fn random_int_arg(name: &str, v: &Value) -> Result<i64, LullError> {
    let View::Number(n) = v.view() else {
        return Err(type_error("Number", v));
    };
    if !n.is_finite() || n.fract() != 0.0 || n.abs() > SAFE_INT_MAX {
        return Err(LullError::new(
            ErrorKind::ValueError,
            format!("random.{} bounds must be safe integers", name),
        ));
    }
    Ok(n as i64)
}

fn builtin_random_int(ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    expect_arity("int", args, 2)?;
    let min = random_int_arg("int", &args[0])?;
    let max = random_int_arg("int", &args[1])?;
    if min > max {
        return Err(LullError::new(
            ErrorKind::ValueError,
            format!("random.int min {} is greater than max {}", min, max),
        ));
    }
    let span = (max - min + 1) as u64;
    let offset = ctx.rng.next_below(span) as i64;
    Ok(Value::Number((min + offset) as f64))
}

fn builtin_random_bool(ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    if args.len() > 1 {
        return Err(arity_err("bool", "0 or 1 arguments", args.len()));
    }
    let p = if args.is_empty() {
        0.5
    } else {
        let View::Number(n) = args[0].view() else {
            return Err(type_error("Number", &args[0]));
        };
        if !n.is_finite() || !(0.0..=1.0).contains(&n) {
            return Err(LullError::new(
                ErrorKind::ValueError,
                "random.bool probability must be between 0 and 1",
            ));
        }
        n
    };
    Ok(Value::Bool(ctx.rng.next_f64() < p))
}

fn builtin_random_pick(ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    expect_arity("pick", args, 1)?;
    let View::Table(t) = args[0].view() else {
        return Err(type_error("Table", &args[0]));
    };
    let values = t.borrow().array_values();
    if values.is_empty() {
        return Ok(Value::Nil);
    }
    let idx = ctx.rng.next_below(values.len() as u64) as usize;
    Ok(values[idx].clone())
}

fn builtin_random_shuffle(ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    expect_arity("shuffle", args, 1)?;
    let View::Table(t) = args[0].view() else {
        return Err(type_error("Table", &args[0]));
    };
    let entries = t.borrow().array_entries();
    let mut values: Vec<Value> = entries.iter().map(|(_, v)| v.clone()).collect();
    let len = values.len();
    for i in (1..len).rev() {
        let j = ctx.rng.next_below((i + 1) as u64) as usize;
        values.swap(i, j);
    }
    {
        let mut tbl = t.borrow_mut();
        for ((idx, _), value) in entries.iter().zip(values.into_iter()) {
            tbl.write_array_slot(*idx, value);
        }
    }
    Ok(args[0].clone())
}

// ----------------------------------------------------------------------
// json module
// ----------------------------------------------------------------------

fn builtin_json_parse(_ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    expect_arity("parse", args, 1)?;
    let View::String(s) = args[0].view() else {
        return Err(type_error("String", &args[0]));
    };
    json::parse_json(s.as_str())
}

fn builtin_json_stringify(_ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    if args.is_empty() || args.len() > 2 {
        return Err(arity_err("stringify", "1 or 2 arguments", args.len()));
    }
    let indent = match args.get(1) {
        None => None,
        Some(v) => match v.view() {
            View::Bool(true) => Some(2),
            View::Bool(false) | View::Nil => None,
            View::Number(n) => {
                if !n.is_finite() || n.fract() != 0.0 || !(0.0..=8.0).contains(&n) {
                    return Err(LullError::new(
                        ErrorKind::ValueError,
                        "json.stringify pretty indent must be an integer from 0 to 8",
                    ));
                }
                Some(n as usize)
            }
            _ => return Err(type_error("Boolean, Number or nil", v)),
        },
    };
    let text = json::stringify_json(&args[0], indent)?;
    Ok(Value::from_string(text))
}

// ----------------------------------------------------------------------
// fs module (Host-gated)
// ----------------------------------------------------------------------

fn fs_error(err: FsError) -> LullError {
    match err {
        FsError::Denied => LullError::new(
            ErrorKind::AccessError,
            "filesystem access is disabled by this Host",
        ),
        FsError::Io(msg) => LullError::new(ErrorKind::RuntimeError, format!("fs error: {}", msg)),
    }
}

fn path_arg(name: &str, args: &[Value]) -> Result<String, LullError> {
    if args.is_empty() {
        return Err(arity_err(name, "exactly 1 argument", 0));
    }
    match args[0].view() {
        View::String(s) => Ok(s.as_str().to_string()),
        _ => Err(type_error("String", &args[0])),
    }
}

fn text_arg(name: &str, args: &[Value], index: usize) -> Result<String, LullError> {
    match args.get(index) {
        Some(v) => match v.view() {
            View::String(s) => Ok(s.as_str().to_string()),
            _ => Err(type_error("String", v)),
        },
        None => Err(arity_err(name, "exactly 2 arguments", args.len())),
    }
}

fn builtin_fs_read(ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    expect_arity("read", args, 1)?;
    let path = path_arg("read", args)?;
    let text = ctx.host.fs_read(&path).map_err(fs_error)?;
    Ok(Value::from_string(text))
}

fn builtin_fs_write(ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    expect_arity("write", args, 2)?;
    let path = path_arg("write", args)?;
    let text = text_arg("write", args, 1)?;
    ctx.host.fs_write(&path, &text).map_err(fs_error)?;
    Ok(Value::Nil)
}

fn builtin_fs_append(ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    expect_arity("append", args, 2)?;
    let path = path_arg("append", args)?;
    let text = text_arg("append", args, 1)?;
    ctx.host.fs_append(&path, &text).map_err(fs_error)?;
    Ok(Value::Nil)
}

fn builtin_fs_exists(ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    expect_arity("exists", args, 1)?;
    let path = path_arg("exists", args)?;
    let exists = ctx.host.fs_exists(&path).map_err(fs_error)?;
    Ok(Value::Bool(exists))
}

fn builtin_fs_remove(ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    expect_arity("remove", args, 1)?;
    let path = path_arg("remove", args)?;
    ctx.host.fs_remove(&path).map_err(fs_error)?;
    Ok(Value::Nil)
}

fn builtin_fs_list_dir(ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    expect_arity("listDir", args, 1)?;
    let path = path_arg("listDir", args)?;
    let names = ctx.host.fs_list_dir(&path).map_err(fs_error)?;
    let mut table = Table::new();
    for name in names {
        table.push(Value::from_string(name))?;
    }
    Ok(Value::Table(Rc::new(RefCell::new(table))))
}

fn builtin_fs_mkdir(ctx: &mut NativeCtx, args: &[Value]) -> Result<Value, LullError> {
    expect_arity("mkdir", args, 1)?;
    let path = path_arg("mkdir", args)?;
    ctx.host.fs_mkdir(&path).map_err(fs_error)?;
    Ok(Value::Nil)
}

/// Resolves `.name` to a built-in method kind for the receiver type, if any.
/// For tables, methods take priority; raw key access is the caller's (VM's) job.
pub fn builtin_method_kind(receiver: &Value, name: &str) -> Option<MethodKind> {
    let kind = match receiver.view() {
        View::String(_) => 0,
        View::Number(_) => 1,
        View::Table(_) => 2,
        View::Channel(_) => 3,
        View::Thread(_) => 4,
        _ => return None,
    };
    match (kind, name) {
        (0, "len") => Some(MethodKind::StrLen),
        (0, "upper") => Some(MethodKind::StrUpper),
        (0, "lower") => Some(MethodKind::StrLower),
        (0, "trim") => Some(MethodKind::StrTrim),
        (0, "contains") => Some(MethodKind::StrContains),
        (0, "split") => Some(MethodKind::StrSplit),
        (0, "slice") => Some(MethodKind::StrSlice),
        (0, "replace") => Some(MethodKind::StrReplace),
        (0, "startsWith") => Some(MethodKind::StrStartsWith),
        (0, "endsWith") => Some(MethodKind::StrEndsWith),
        (1, "toString") => Some(MethodKind::NumToString),
        (1, "floor") => Some(MethodKind::NumFloor),
        (1, "ceil") => Some(MethodKind::NumCeil),
        (1, "abs") => Some(MethodKind::NumAbs),
        (2, "len") => Some(MethodKind::TblLen),
        (2, "push") => Some(MethodKind::TblPush),
        (2, "pop") => Some(MethodKind::TblPop),
        (2, "hasKey") => Some(MethodKind::TblHasKey),
        (2, "remove") => Some(MethodKind::TblRemove),
        (2, "join") => Some(MethodKind::TblJoin),
        (2, "reverse") => Some(MethodKind::TblReverse),
        (2, "copy") => Some(MethodKind::TblCopy),
        (2, "sort") => Some(MethodKind::TblSort),
        (3, "send") => Some(MethodKind::ChannelSend),
        (3, "recv") => Some(MethodKind::ChannelRecv),
        (3, "tryRecv") => Some(MethodKind::ChannelTryRecv),
        (4, "start") => Some(MethodKind::ThreadStart),
        (4, "join") => Some(MethodKind::ThreadJoin),
        (4, "cancel") => Some(MethodKind::ThreadCancel),
        (4, "status") => Some(MethodKind::ThreadStatus),
        (4, "error") => Some(MethodKind::ThreadError),
        _ => None,
    }
}

/// Is the `.name` member of a value a built-in method? For tables, methods take priority;
/// raw key access is the caller's (VM's) responsibility.
pub fn builtin_member(receiver: &Value, name: &str) -> Option<Value> {
    let method = builtin_method_kind(receiver, name)?;
    Some(Value::BoundNative(Rc::new(BoundNative {
        receiver: receiver.clone(),
        method,
    })))
}

/// Validates and normalizes a character index for `.slice` (Python-style
/// negative indices, clamped to `0..=len`).
fn slice_index(arg: &Value, len: usize) -> Result<usize, LullError> {
    let View::Number(n) = arg.view() else {
        return Err(type_error("Number", arg));
    };
    if !n.is_finite() || n.fract() != 0.0 {
        return Err(LullError::new(
            ErrorKind::ValueError,
            "slice index must be a finite integer",
        ));
    }
    let len_f = len as f64;
    let raw = if n < 0.0 { len_f + n } else { n };
    if raw <= 0.0 {
        Ok(0)
    } else if raw >= len_f {
        Ok(len)
    } else {
        Ok(raw as usize)
    }
}

/// Executes a `BoundNative` call.
pub fn call_method(
    _ctx: &mut NativeCtx,
    receiver: &Value,
    method: MethodKind,
    args: &[Value],
) -> Result<Value, LullError> {
    let (min_args, max_args) = match method {
        MethodKind::StrLen
        | MethodKind::StrUpper
        | MethodKind::StrLower
        | MethodKind::StrTrim
        | MethodKind::NumToString
        | MethodKind::NumFloor
        | MethodKind::NumCeil
        | MethodKind::NumAbs
        | MethodKind::TblLen
        | MethodKind::TblPop
        | MethodKind::TblReverse
        | MethodKind::TblCopy
        | MethodKind::TblSort
        | MethodKind::ChannelRecv
        | MethodKind::ChannelTryRecv
        | MethodKind::ThreadStart
        | MethodKind::ThreadJoin
        | MethodKind::ThreadCancel
        | MethodKind::ThreadStatus
        | MethodKind::ThreadError => (0, 0),
        MethodKind::StrContains
        | MethodKind::StrSplit
        | MethodKind::StrStartsWith
        | MethodKind::StrEndsWith
        | MethodKind::TblPush
        | MethodKind::TblHasKey
        | MethodKind::TblRemove
        | MethodKind::TblJoin
        | MethodKind::ChannelSend => (1, 1),
        MethodKind::StrReplace => (2, 2),
        MethodKind::StrSlice => (1, 2),
    };
    if args.len() < min_args || args.len() > max_args {
        let expected_text = if min_args == max_args {
            if min_args == 1 {
                "exactly 1 argument".to_string()
            } else {
                format!("exactly {} arguments", min_args)
            }
        } else {
            format!("{} or {} arguments", min_args, max_args)
        };
        return Err(arity_err(method.name(), &expected_text, args.len()));
    }

    match method {
        MethodKind::StrLen => {
            let View::String(s) = receiver.view() else {
                return Err(type_error("String", receiver));
            };
            Ok(Value::Number(s.chars().count() as f64))
        }
        MethodKind::StrUpper => {
            let View::String(s) = receiver.view() else {
                return Err(type_error("String", receiver));
            };
            Ok(Value::String(Rc::from(s.to_uppercase().as_str())))
        }
        MethodKind::StrLower => {
            let View::String(s) = receiver.view() else {
                return Err(type_error("String", receiver));
            };
            Ok(Value::String(Rc::from(s.to_lowercase().as_str())))
        }
        MethodKind::StrTrim => {
            let View::String(s) = receiver.view() else {
                return Err(type_error("String", receiver));
            };
            Ok(Value::String(Rc::from(s.trim())))
        }
        MethodKind::StrContains => {
            let View::String(s) = receiver.view() else {
                return Err(type_error("String", receiver));
            };
            let View::String(needle) = args[0].view() else {
                return Err(type_error("String", &args[0]));
            };
            Ok(Value::Bool(s.contains(needle.as_str())))
        }
        MethodKind::StrSplit => {
            let View::String(s) = receiver.view() else {
                return Err(type_error("String", receiver));
            };
            let View::String(sep) = args[0].view() else {
                return Err(type_error("String", &args[0]));
            };
            let mut table = Table::new();
            if sep.is_empty() {
                for ch in s.chars() {
                    table.push(Value::from_string(ch.to_string()))?;
                }
            } else {
                for part in s.as_str().split(sep.as_str()) {
                    table.push(Value::from_string(part.to_string()))?;
                }
            }
            Ok(Value::Table(Rc::new(RefCell::new(table))))
        }
        MethodKind::StrSlice => {
            let View::String(s) = receiver.view() else {
                return Err(type_error("String", receiver));
            };
            let chars: Vec<char> = s.chars().collect();
            let start = slice_index(&args[0], chars.len())?;
            let end = if args.len() >= 2 {
                slice_index(&args[1], chars.len())?
            } else {
                chars.len()
            };
            let slice = if end > start {
                &chars[start..end]
            } else {
                &chars[0..0]
            };
            let out: String = slice.iter().collect();
            Ok(Value::from_string(out))
        }
        MethodKind::StrReplace => {
            let View::String(s) = receiver.view() else {
                return Err(type_error("String", receiver));
            };
            let View::String(old) = args[0].view() else {
                return Err(type_error("String", &args[0]));
            };
            let View::String(new) = args[1].view() else {
                return Err(type_error("String", &args[1]));
            };
            Ok(Value::from_string(s.as_str().replace(old.as_str(), new.as_str())))
        }
        MethodKind::StrStartsWith => {
            let View::String(s) = receiver.view() else {
                return Err(type_error("String", receiver));
            };
            let View::String(needle) = args[0].view() else {
                return Err(type_error("String", &args[0]));
            };
            Ok(Value::Bool(s.as_str().starts_with(needle.as_str())))
        }
        MethodKind::StrEndsWith => {
            let View::String(s) = receiver.view() else {
                return Err(type_error("String", receiver));
            };
            let View::String(needle) = args[0].view() else {
                return Err(type_error("String", &args[0]));
            };
            Ok(Value::Bool(s.as_str().ends_with(needle.as_str())))
        }
        MethodKind::NumToString => {
            let View::Number(_) = receiver.view() else {
                return Err(type_error("Number", receiver));
            };
            Ok(Value::String(receiver.to_display_rc()))
        }
        MethodKind::NumFloor => {
            let View::Number(n) = receiver.view() else {
                return Err(type_error("Number", receiver));
            };
            Ok(Value::Number(n.floor()))
        }
        MethodKind::NumCeil => {
            let View::Number(n) = receiver.view() else {
                return Err(type_error("Number", receiver));
            };
            Ok(Value::Number(n.ceil()))
        }
        MethodKind::NumAbs => {
            let View::Number(n) = receiver.view() else {
                return Err(type_error("Number", receiver));
            };
            Ok(Value::Number(n.abs()))
        }
        MethodKind::TblLen => {
            let View::Table(t) = receiver.view() else {
                return Err(type_error("Table", receiver));
            };
            Ok(Value::Number(t.borrow().len() as f64))
        }
        MethodKind::TblPush => {
            let View::Table(t) = receiver.view() else {
                return Err(type_error("Table", receiver));
            };
            t.borrow_mut().push(args[0].clone())?;
            Ok(Value::Nil)
        }
        MethodKind::TblPop => {
            let View::Table(t) = receiver.view() else {
                return Err(type_error("Table", receiver));
            };
            Ok(t.borrow_mut().pop())
        }
        MethodKind::TblHasKey => {
            let View::Table(t) = receiver.view() else {
                return Err(type_error("Table", receiver));
            };
            Ok(Value::Bool(t.borrow().has(&args[0])?))
        }
        MethodKind::TblRemove => {
            let View::Table(t) = receiver.view() else {
                return Err(type_error("Table", receiver));
            };
            t.borrow_mut().remove(&args[0])
        }
        MethodKind::TblJoin => {
            let View::Table(t) = receiver.view() else {
                return Err(type_error("Table", receiver));
            };
            let View::String(sep) = args[0].view() else {
                return Err(type_error("String", &args[0]));
            };
            let parts: Vec<String> = t
                .borrow()
                .array_values()
                .iter()
                .map(|v| v.to_display_string())
                .collect();
            Ok(Value::from_string(parts.join(sep.as_str())))
        }
        MethodKind::TblReverse => {
            let View::Table(t) = receiver.view() else {
                return Err(type_error("Table", receiver));
            };
            let entries = t.borrow().array_entries();
            let mut values: Vec<Value> = entries.iter().map(|(_, v)| v.clone()).collect();
            values.reverse();
            {
                let mut tbl = t.borrow_mut();
                for ((idx, _), value) in entries.iter().zip(values.into_iter()) {
                    tbl.write_array_slot(*idx, value);
                }
            }
            Ok(receiver.clone())
        }
        MethodKind::TblCopy => {
            let View::Table(t) = receiver.view() else {
                return Err(type_error("Table", receiver));
            };
            let copy = t.borrow().shallow_copy();
            Ok(Value::Table(Rc::new(RefCell::new(copy))))
        }
        MethodKind::TblSort => {
            let View::Table(t) = receiver.view() else {
                return Err(type_error("Table", receiver));
            };
            let entries = t.borrow().array_entries();
            let mut values: Vec<Value> = entries.iter().map(|(_, v)| v.clone()).collect();
            let all_numbers = values.iter().all(|v| matches!(v.view(), View::Number(_)));
            let all_strings = values.iter().all(|v| matches!(v.view(), View::String(_)));
            if !values.is_empty() && !all_numbers && !all_strings {
                return Err(LullError::new(
                    ErrorKind::TypeError,
                    "sort expects positional values to be all Numbers or all Strings",
                ));
            }
            if all_numbers {
                values.sort_by(|a, b| match (a.view(), b.view()) {
                    (View::Number(x), View::Number(y)) => x.total_cmp(&y),
                    _ => std::cmp::Ordering::Equal,
                });
            } else if all_strings {
                values.sort_by(|a, b| match (a.view(), b.view()) {
                    (View::String(x), View::String(y)) => x.as_str().cmp(y.as_str()),
                    _ => std::cmp::Ordering::Equal,
                });
            }
            {
                let mut tbl = t.borrow_mut();
                for ((idx, _), value) in entries.iter().zip(values.into_iter()) {
                    tbl.write_array_slot(*idx, value);
                }
            }
            Ok(receiver.clone())
        }
        MethodKind::ChannelSend => {
            let View::Channel(ch) = receiver.view() else {
                return Err(type_error("Channel", receiver));
            };
            crate::task::channel_send(ch, &args[0])?;
            Ok(Value::Nil)
        }
        MethodKind::ChannelRecv => {
            let View::Channel(ch) = receiver.view() else {
                return Err(type_error("Channel", receiver));
            };
            let env = Rc::new(RefCell::new(GlobalEnv::new()));
            crate::task::channel_recv(ch, &env)
        }
        MethodKind::ChannelTryRecv => {
            let View::Channel(ch) = receiver.view() else {
                return Err(type_error("Channel", receiver));
            };
            let env = Rc::new(RefCell::new(GlobalEnv::new()));
            crate::task::channel_try_recv(ch, &env)
        }
        MethodKind::ThreadStart => {
            let View::Thread(th) = receiver.view() else {
                return Err(type_error("Thread", receiver));
            };
            th.start()?;
            Ok(Value::Nil)
        }
        MethodKind::ThreadJoin => {
            let View::Thread(th) = receiver.view() else {
                return Err(type_error("Thread", receiver));
            };
            th.join()
        }
        MethodKind::ThreadCancel => {
            let View::Thread(th) = receiver.view() else {
                return Err(type_error("Thread", receiver));
            };
            th.cancel()
        }
        MethodKind::ThreadStatus => {
            let View::Thread(th) = receiver.view() else {
                return Err(type_error("Thread", receiver));
            };
            Ok(Value::from_str(th.status()))
        }
        MethodKind::ThreadError => {
            let View::Thread(th) = receiver.view() else {
                return Err(type_error("Thread", receiver));
            };
            Ok(th.error())
        }
    }
}
