//! `task` runtime: channels (`Channel`) and isolated VM threads (`Thread`).
//!
//! There is no global lock: each thread uses its own VM and its own `Rc<RefCell<...>>`
//! values. Only `SendableValue` (deep copies) and `Channel` handles (`Arc`) cross
//! thread boundaries.

use std::cell::RefCell;
use crate::fxhash::FxHashMap;
use std::panic::AssertUnwindSafe;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::bytecode::FunctionProto;
use crate::error::{ErrorKind, LullError};
use crate::host::Host;
use crate::table::Table;
use crate::value::{Closure, GlobalEnv, NativeFunction, Value, View};

// ----------------------------------------------------------------------
// SendableValue
// ----------------------------------------------------------------------

/// A value copy that can safely cross a thread boundary.
#[derive(Clone)]
pub enum SendableValue {
    Nil,
    Bool(bool),
    Number(f64),
    String(String),
    Table(Vec<(SendableValue, SendableValue)>),
    Channel(Arc<ChannelShared>),
    Closure(SendableClosure),
}

/// Closure transferred to a thread: the prototype is shared, upvalue values are copied.
#[derive(Clone)]
pub struct SendableClosure {
    pub proto: Arc<FunctionProto>,
    pub upvalues: Vec<SendableValue>,
}

impl SendableClosure {
    /// Converts the copy into a closure in the target VM's value world.
    pub fn to_value(&self, env: &Rc<RefCell<GlobalEnv>>) -> Result<Value, LullError> {
        SendableValue::Closure(self.clone()).to_value(env)
    }
}

impl SendableValue {
    /// Converts this copy into the target VM's value world.
    pub fn to_value(&self, env: &Rc<RefCell<GlobalEnv>>) -> Result<Value, LullError> {
        match self {
            SendableValue::Nil => Ok(Value::Nil),
            SendableValue::Bool(b) => Ok(Value::Bool(*b)),
            SendableValue::Number(n) => Ok(Value::Number(*n)),
            SendableValue::String(s) => Ok(Value::from_str(s)),
            SendableValue::Table(pairs) => {
                let mut table = Table::new();
                for (k, v) in pairs {
                    table.set(k.to_value(env)?, v.to_value(env)?)?;
                }
                Ok(Value::Table(Rc::new(RefCell::new(table))))
            }
            SendableValue::Channel(shared) => Ok(Value::Channel(Rc::new(ChannelHandle {
                shared: shared.clone(),
            }))),
            SendableValue::Closure(sc) => {
                let mut ups = Vec::with_capacity(sc.upvalues.len());
                for u in &sc.upvalues {
                    ups.push(Rc::new(RefCell::new(u.to_value(env)?)));
                }
                Ok(Value::Closure(Rc::new(Closure {
                    proto: Rc::new((*sc.proto).clone()),
                    upvalues: ups.into(),
                    env: env.clone(),
                })))
            }
        }
    }
}

/// Deep-copies a `Value` for crossing a thread boundary. A table cycle raises `RuntimeError`.
pub fn to_sendable(value: &Value) -> Result<SendableValue, LullError> {
    let mut stack: Vec<usize> = Vec::new();
    value_to_sendable(value, &mut stack)
}

fn value_to_sendable(value: &Value, stack: &mut Vec<usize>) -> Result<SendableValue, LullError> {
    match value.view() {
        View::Nil => Ok(SendableValue::Nil),
        View::Bool(b) => Ok(SendableValue::Bool(b)),
        View::Number(n) => Ok(SendableValue::Number(n)),
        View::String(s) => Ok(SendableValue::String(s.as_str().to_string())),
        View::Cell(cell) => {
            // Upvalue cell: the value inside is copied.
            let inner = cell.borrow().clone();
            value_to_sendable(&inner, stack)
        }
        View::Table(t) => {
            let key = t as *const RefCell<Table> as *const () as usize;
            if stack.contains(&key) {
                return Err(LullError::new(
                    ErrorKind::RuntimeError,
                    "cyclic table cannot cross a thread boundary",
                ));
            }
            stack.push(key);
            let pairs = t.borrow().snapshot_pairs();
            let mut out = Vec::with_capacity(pairs.len());
            for (k, v) in pairs {
                let sk = value_to_sendable(&k, stack)?;
                let sv = value_to_sendable(&v, stack)?;
                out.push((sk, sv));
            }
            stack.pop();
            Ok(SendableValue::Table(out))
        }
        View::Channel(ch) => Ok(SendableValue::Channel(ch.shared.clone())),
        View::Closure(cl) => {
            let mut upvalues = Vec::with_capacity(cl.upvalues.len());
            for up in cl.upvalues.iter() {
                let inner = up.borrow().clone();
                upvalues.push(value_to_sendable(&inner, stack)?);
            }
            Ok(SendableValue::Closure(SendableClosure {
                proto: Arc::new((*cl.proto).clone()),
                upvalues,
            }))
        }
        _ => Err(LullError::new(
            ErrorKind::RuntimeError,
            format!(
                "{} value cannot cross a thread boundary",
                value.type_name()
            ),
        )),
    }
}

/// Handles a `task.spawn` / `task.thread` call.
///
/// `task.thread` returns a `"ready"` handle that must be started with
/// `.start()`; `task.spawn` starts the worker before returning the handle.
pub struct ThreadResources {
    pub host: Arc<dyn Host>,
    pub natives: Arc<FxHashMap<Arc<str>, Arc<NativeFunction>>>,
    pub max_steps: Option<u64>,
}

pub fn create_thread(
    callee: &Value,
    args: &[Value],
    res: ThreadResources,
    auto_start: bool,
) -> Result<Value, LullError> {
    let View::Closure(cl) = callee.view() else {
        return Err(LullError::new(
            ErrorKind::TypeError,
            format!(
                "task function expects a lull function, found: {}",
                callee.type_name()
            ),
        ));
    };
    let mut upvalues = Vec::with_capacity(cl.upvalues.len());
    for up in cl.upvalues.iter() {
        let inner = up.borrow();
        upvalues.push(value_to_sendable(&inner, &mut Vec::new())?);
    }
    let sc = SendableClosure {
        proto: Arc::new((*cl.proto).clone()),
        upvalues,
    };
    let mut sargs = Vec::with_capacity(args.len());
    for a in args {
        sargs.push(to_sendable(a)?);
    }
    let job = Job {
        closure: sc,
        args: sargs,
    };
    let handle = ThreadHandle::new_ready(job, res);
    if auto_start {
        handle.start()?;
    }
    Ok(Value::Thread(handle))
}

// ----------------------------------------------------------------------
// Channel
// ----------------------------------------------------------------------

pub struct ChannelShared {
    tx: Mutex<Sender<SendableValue>>,
    rx: Mutex<Receiver<SendableValue>>,
}

/// Channel handle (`Rc` inside `Value::Channel`, `Arc` inside `SendableValue`).
pub struct ChannelHandle {
    shared: Arc<ChannelShared>,
}

impl std::fmt::Debug for ChannelHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ChannelHandle")
    }
}

/// Creates a new channel.
pub fn new_channel() -> Value {
    let (tx, rx) = mpsc::channel();
    Value::Channel(Rc::new(ChannelHandle {
        shared: Arc::new(ChannelShared {
            tx: Mutex::new(tx),
            rx: Mutex::new(rx),
        }),
    }))
}

/// Sends to a channel value (the value is deep-copied).
pub fn channel_send(handle: &ChannelHandle, value: &Value) -> Result<(), LullError> {
    let s = to_sendable(value)?;
    let tx = handle
        .shared
        .tx
        .lock()
        .map_err(|_| LullError::new(ErrorKind::RuntimeError, "channel lock poisoned"))?;
    tx.send(s)
        .map_err(|_| LullError::new(ErrorKind::RuntimeError, "channel closed"))
}

/// Blocks and receives a channel value.
pub fn channel_recv(handle: &ChannelHandle, env: &Rc<RefCell<GlobalEnv>>) -> Result<Value, LullError> {
    let rx = handle
        .shared
        .rx
        .lock()
        .map_err(|_| LullError::new(ErrorKind::RuntimeError, "channel lock poisoned"))?;
    match rx.recv() {
        Ok(s) => s.to_value(env),
        Err(_) => Ok(Value::Nil),
    }
}

/// Receives the value waiting in the channel, or `nil` if none.
pub fn channel_try_recv(
    handle: &ChannelHandle,
    env: &Rc<RefCell<GlobalEnv>>,
) -> Result<Value, LullError> {
    let rx = handle
        .shared
        .rx
        .lock()
        .map_err(|_| LullError::new(ErrorKind::RuntimeError, "channel lock poisoned"))?;
    match rx.try_recv() {
        Ok(s) => s.to_value(env),
        Err(_) => Ok(Value::Nil),
    }
}

// ----------------------------------------------------------------------
// Thread
// ----------------------------------------------------------------------

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
struct Job {
    closure: SendableClosure,
    args: Vec<SendableValue>,
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
enum ThreadState {
    /// Not started yet; the job is stored here.
    Ready(Option<Job>),
    Running,
    Done,
    /// Finished with an uncaught error (stored for `.error()` / `.join()`).
    Failed,
    Cancelled,
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
struct ThreadShared {
    state: Mutex<ThreadState>,
    cancel: Arc<AtomicBool>,
    handle: Mutex<Option<JoinHandle<()>>>,
    /// Permanent record of the uncaught error (never removed, so `.error()` keeps working).
    error: Mutex<Option<LullError>>,
    /// Whether `.join()` already rethrew the stored error once.
    error_reported: Mutex<bool>,
    res: ThreadResources,
}

/// Thread handle (`Value::Thread`).
pub struct ThreadHandle {
    shared: Arc<ThreadShared>,
}

impl std::fmt::Debug for ThreadHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ThreadHandle")
    }
}

impl ThreadHandle {
    fn new_ready(job: Job, res: ThreadResources) -> Rc<ThreadHandle> {
        Rc::new(ThreadHandle {
            shared: Arc::new(ThreadShared {
                state: Mutex::new(ThreadState::Ready(Some(job))),
                cancel: Arc::new(AtomicBool::new(false)),
                handle: Mutex::new(None),
                error: Mutex::new(None),
                error_reported: Mutex::new(false),
                res,
            }),
        })
    }

    /// `"ready" | "running" | "done" | "failed" | "cancelled"`.
    pub fn status(&self) -> &'static str {
        match &*self.shared.state.lock().unwrap() {
            ThreadState::Ready(_) => "ready",
            ThreadState::Running => "running",
            ThreadState::Done => "done",
            ThreadState::Failed => "failed",
            ThreadState::Cancelled => "cancelled",
        }
    }

    /// Returns the stored error table for a failed thread, or `nil`.
    pub fn error(&self) -> Value {
        let err = self.shared.error.lock().unwrap().clone();
        match err {
            Some(e) => crate::vm::error_table_value(&e),
            None => Value::Nil,
        }
    }

    /// Starts only in the `ready` state; otherwise raises `RuntimeError`.
    pub fn start(&self) -> Result<(), LullError> {
        let job = {
            let mut st = self.shared.state.lock().unwrap();
            match &mut *st {
                ThreadState::Ready(slot) => {
                    let job = slot.take();
                    *st = ThreadState::Running;
                    job
                }
                ThreadState::Running => {
                    return Err(LullError::new(
                        ErrorKind::RuntimeError,
                        "thread is already running",
                    ))
                }
                ThreadState::Done | ThreadState::Failed => {
                    return Err(LullError::new(
                        ErrorKind::RuntimeError,
                        "thread has already finished",
                    ))
                }
                ThreadState::Cancelled => {
                    return Err(LullError::new(
                        ErrorKind::RuntimeError,
                        "thread was cancelled",
                    ))
                }
            }
        };
        let Some(job) = job else {
            return Err(LullError::new(
                ErrorKind::RuntimeError,
                "thread job not found",
            ));
        };
        #[cfg(target_arch = "wasm32")]
        {
            // WebAssembly without threads cannot spawn OS threads. Record the
            // failure on the handle (so `.status()` / `.error()` / `.join()`
            // still behave normally) instead of trapping the instance.
            let _ = job;
            let message = "threads are not supported in this WebAssembly sandbox";
            *self.shared.error.lock().unwrap() =
                Some(LullError::new(ErrorKind::RuntimeError, message));
            *self.shared.state.lock().unwrap() = ThreadState::Failed;
            return Err(LullError::new(ErrorKind::RuntimeError, message));
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let shared = self.shared.clone();
            let handle = std::thread::spawn(move || {
                run_job(shared, job);
            });
            *self.shared.handle.lock().unwrap() = Some(handle);
            Ok(())
        }
    }

    /// Waits for the thread. While `ready` raises `RuntimeError`; when `done` it
    /// propagates any uncaught error; when `cancelled` it returns `nil`.
    pub fn join(&self) -> Result<Value, LullError> {
        loop {
            let (ready, running, handle) = {
                let st = self.shared.state.lock().unwrap();
                let ready = matches!(&*st, ThreadState::Ready(_));
                let running = matches!(&*st, ThreadState::Running);
                let handle = if running {
                    self.shared.handle.lock().unwrap().take()
                } else {
                    None
                };
                (ready, running, handle)
            };
            if ready {
                return Err(LullError::new(
                    ErrorKind::RuntimeError,
                    "cannot join a thread that has not been started",
                ));
            }
            if running {
                if let Some(h) = handle {
                    let _ = h.join();
                } else {
                    std::thread::yield_now();
                }
                continue;
            }
            // Done / Failed / Cancelled
            let st = self.shared.state.lock().unwrap();
            match &*st {
                ThreadState::Done | ThreadState::Failed => {
                    drop(st);
                    let err_guard = self.shared.error.lock().unwrap();
                    let to_report = match err_guard.as_ref() {
                        Some(e) => {
                            let mut reported = self.shared.error_reported.lock().unwrap();
                            if *reported {
                                None
                            } else {
                                *reported = true;
                                Some(e.clone())
                            }
                        }
                        None => None,
                    };
                    return match to_report {
                        Some(e) => Err(e),
                        None => Ok(Value::Nil),
                    };
                }
                ThreadState::Cancelled => return Ok(Value::Nil),
                _ => continue,
            }
        }
    }

    /// Cooperative cancellation: if `ready` it becomes `cancelled` immediately; if
    /// `running` the flag is raised; if `done`/`cancelled` it is a no-op.
    pub fn cancel(&self) -> Result<Value, LullError> {
        let mut st = self.shared.state.lock().unwrap();
        match &mut *st {
            ThreadState::Ready(slot) => {
                *slot = None;
                *st = ThreadState::Cancelled;
            }
            ThreadState::Running => {
                self.shared.cancel.store(true, Ordering::SeqCst);
            }
            ThreadState::Done | ThreadState::Failed | ThreadState::Cancelled => {}
        }
        Ok(Value::Nil)
    }
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn run_job(shared: Arc<ThreadShared>, job: Job) {
    let cancel = shared.cancel.clone();
    let host = shared.res.host.clone();
    let natives = shared.res.natives.clone();
    let max_steps = shared.res.max_steps;
    let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let env = Rc::new(RefCell::new(GlobalEnv::new()));
        let mut vm = crate::vm::Vm::new_thread(host, natives, max_steps, cancel.clone());
        let closure_val = match job.closure.to_value(&env) {
            Ok(v) => v,
            Err(e) => return (false, Err(e)),
        };
        let mut args = Vec::with_capacity(job.args.len());
        for a in &job.args {
            match a.to_value(&env) {
                Ok(v) => args.push(v),
                Err(e) => return (false, Err(e)),
            }
        }
        let res = vm.call_value(closure_val, args);
        (vm.was_cancelled(), res)
    }));
    let (cancelled, result) = match outcome {
        Ok((cancelled, res)) => (cancelled, res.map(|_| ())),
        Err(_) => (
            false,
            Err(LullError::new(
                ErrorKind::RuntimeError,
                "thread terminated unexpectedly (panic)",
            )),
        ),
    };
    let mut st = shared.state.lock().unwrap();
    if cancelled {
        *st = ThreadState::Cancelled;
    } else if let Err(e) = result {
        *shared.error.lock().unwrap() = Some(e);
        *st = ThreadState::Failed;
    } else {
        *st = ThreadState::Done;
    }
}
