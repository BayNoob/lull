//! `lull` v0.4.3 built-in functions and methods (Phase 3 scope).
//!
//! Global builtins: `print`, `input`, `typeof`, `toString`, `toNumber`, `len`,
//! `error`, `pairs`, `time` (table), `task` (table).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use crate::error::{ErrorKind, LullError};
use crate::fxhash::FxHashMap;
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

/// Table-shaped built-in global such as `time` / `task`. The VM calls this during
/// global resolution (after registered natives).
pub fn builtin_table(name: &str) -> Option<Value> {
    match name {
        "time" => Some(make_time_table()),
        "task" => Some(make_task_table()),
        _ => None,
    }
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
        (1, "toString") => Some(MethodKind::NumToString),
        (1, "floor") => Some(MethodKind::NumFloor),
        (1, "ceil") => Some(MethodKind::NumCeil),
        (1, "abs") => Some(MethodKind::NumAbs),
        (2, "len") => Some(MethodKind::TblLen),
        (2, "push") => Some(MethodKind::TblPush),
        (2, "pop") => Some(MethodKind::TblPop),
        (2, "hasKey") => Some(MethodKind::TblHasKey),
        (2, "remove") => Some(MethodKind::TblRemove),
        (3, "send") => Some(MethodKind::ChannelSend),
        (3, "recv") => Some(MethodKind::ChannelRecv),
        (3, "tryRecv") => Some(MethodKind::ChannelTryRecv),
        (4, "start") => Some(MethodKind::ThreadStart),
        (4, "join") => Some(MethodKind::ThreadJoin),
        (4, "cancel") => Some(MethodKind::ThreadCancel),
        (4, "status") => Some(MethodKind::ThreadStatus),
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

/// Executes a `BoundNative` call.
pub fn call_method(
    _ctx: &mut NativeCtx,
    receiver: &Value,
    method: MethodKind,
    args: &[Value],
) -> Result<Value, LullError> {
    let expected = match method {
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
        | MethodKind::ChannelRecv
        | MethodKind::ChannelTryRecv
        | MethodKind::ThreadStart
        | MethodKind::ThreadJoin
        | MethodKind::ThreadCancel
        | MethodKind::ThreadStatus => 0,
        MethodKind::StrContains
        | MethodKind::TblPush
        | MethodKind::TblHasKey
        | MethodKind::TblRemove
        | MethodKind::ChannelSend => 1,
    };
    if args.len() != expected {
        let expected_text = if expected == 1 {
            "exactly 1 argument".to_string()
        } else {
            format!("exactly {} arguments", expected)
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
    }
}
