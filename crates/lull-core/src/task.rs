//! `task` çalışma zamanı: kanal (`Channel`) ve izole VM thread'leri (`Thread`).
//!
//! Global kilit yoktur: her thread kendi VM'ini ve kendi `Rc<RefCell<...>>`
//! değerlerini kullanır. Thread sınırını yalnızca `SendableValue` (derin kopya)
//! ve `Channel` handle'ları (`Arc`) geçer.

use std::cell::RefCell;
use std::collections::HashMap;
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
use crate::value::{Closure, GlobalEnv, NativeFunction, Value};

// ----------------------------------------------------------------------
// SendableValue
// ----------------------------------------------------------------------

/// Thread sınırından güvenli biçimde geçebilen değer kopyası.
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

/// Thread'e aktarılan closure: prototip paylaşılır, upvalue değerleri kopyalanır.
#[derive(Clone)]
pub struct SendableClosure {
    pub proto: Arc<FunctionProto>,
    pub upvalues: Vec<SendableValue>,
}

impl SendableClosure {
    /// Kopyayı hedef VM'in değer dünyasına closure olarak dönüştürür.
    pub fn to_value(&self, env: &Rc<RefCell<GlobalEnv>>) -> Result<Value, LullError> {
        SendableValue::Closure(self.clone()).to_value(env)
    }
}

impl SendableValue {
    /// Bu kopyayı hedef VM'in değer dünyasına dönüştürür.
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
                    proto: sc.proto.clone(),
                    upvalues: ups,
                    env: env.clone(),
                })))
            }
        }
    }
}

/// `Value`'yu thread sınırı için derin kopyalar. Tablo döngüsü `RuntimeError` üretir.
pub fn to_sendable(value: &Value) -> Result<SendableValue, LullError> {
    let mut stack: Vec<usize> = Vec::new();
    value_to_sendable(value, &mut stack)
}

fn value_to_sendable(value: &Value, stack: &mut Vec<usize>) -> Result<SendableValue, LullError> {
    match value {
        Value::Nil => Ok(SendableValue::Nil),
        Value::Bool(b) => Ok(SendableValue::Bool(*b)),
        Value::Number(n) => Ok(SendableValue::Number(*n)),
        Value::String(s) => Ok(SendableValue::String(s.to_string())),
        Value::Cell(cell) => {
            // Upvalue hücresi: içindeki değer kopyalanır.
            let inner = cell.borrow();
            value_to_sendable(&inner, stack)
        }
        Value::Table(t) => {
            let key = Rc::as_ptr(t) as *const () as usize;
            if stack.contains(&key) {
                return Err(LullError::new(
                    ErrorKind::RuntimeError,
                    "döngüsel tablo thread sinirindan gecirilemez",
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
        Value::Channel(ch) => Ok(SendableValue::Channel(ch.shared.clone())),
        Value::Closure(cl) => {
            let mut upvalues = Vec::with_capacity(cl.upvalues.len());
            for up in &cl.upvalues {
                let inner = up.borrow();
                upvalues.push(value_to_sendable(&inner, stack)?);
            }
            Ok(SendableValue::Closure(SendableClosure {
                proto: cl.proto.clone(),
                upvalues,
            }))
        }
        other => Err(LullError::new(
            ErrorKind::RuntimeError,
            format!(
                "{} degeri thread sinirindan gecirilemez",
                other.type_name()
            ),
        )),
    }
}

/// `task.spawn` / `task.thread` çağrısını işleyip hazır ("ready") bir `Thread` döndürür.
pub struct ThreadResources {
    pub host: Arc<dyn Host>,
    pub natives: Arc<HashMap<Arc<str>, Arc<NativeFunction>>>,
    pub max_steps: Option<u64>,
}

pub fn create_thread(
    callee: &Value,
    args: &[Value],
    res: ThreadResources,
) -> Result<Value, LullError> {
    let Value::Closure(cl) = callee else {
        return Err(LullError::new(
            ErrorKind::TypeError,
            format!(
                "task fonksiyonu bir lull fonksiyonu bekler, bulunan: {}",
                callee.type_name()
            ),
        ));
    };
    let mut upvalues = Vec::with_capacity(cl.upvalues.len());
    for up in &cl.upvalues {
        let inner = up.borrow();
        upvalues.push(value_to_sendable(&inner, &mut Vec::new())?);
    }
    let sc = SendableClosure {
        proto: cl.proto.clone(),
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
    Ok(Value::Thread(ThreadHandle::new_ready(job, res)))
}

// ----------------------------------------------------------------------
// Channel
// ----------------------------------------------------------------------

pub struct ChannelShared {
    tx: Mutex<Sender<SendableValue>>,
    rx: Mutex<Receiver<SendableValue>>,
}

/// Kanal handle'ı (`Value::Channel` içinde `Rc`, `SendableValue` içinde `Arc`).
pub struct ChannelHandle {
    shared: Arc<ChannelShared>,
}

impl std::fmt::Debug for ChannelHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ChannelHandle")
    }
}

/// Yeni kanal oluşturur.
pub fn new_channel() -> Value {
    let (tx, rx) = mpsc::channel();
    Value::Channel(Rc::new(ChannelHandle {
        shared: Arc::new(ChannelShared {
            tx: Mutex::new(tx),
            rx: Mutex::new(rx),
        }),
    }))
}

/// Kanal değerine gönderim (değer derin kopyalanır).
pub fn channel_send(handle: &ChannelHandle, value: &Value) -> Result<(), LullError> {
    let s = to_sendable(value)?;
    let tx = handle
        .shared
        .tx
        .lock()
        .map_err(|_| LullError::new(ErrorKind::RuntimeError, "kanal kilidi bozuk"))?;
    tx.send(s)
        .map_err(|_| LullError::new(ErrorKind::RuntimeError, "kanal kapali"))
}

/// Kanal değerini bloklayarak alır.
pub fn channel_recv(handle: &ChannelHandle, env: &Rc<RefCell<GlobalEnv>>) -> Result<Value, LullError> {
    let rx = handle
        .shared
        .rx
        .lock()
        .map_err(|_| LullError::new(ErrorKind::RuntimeError, "kanal kilidi bozuk"))?;
    match rx.recv() {
        Ok(s) => s.to_value(env),
        Err(_) => Ok(Value::Nil),
    }
}

/// Kanalda bekleyen değer varsa alır, yoksa `nil`.
pub fn channel_try_recv(
    handle: &ChannelHandle,
    env: &Rc<RefCell<GlobalEnv>>,
) -> Result<Value, LullError> {
    let rx = handle
        .shared
        .rx
        .lock()
        .map_err(|_| LullError::new(ErrorKind::RuntimeError, "kanal kilidi bozuk"))?;
    match rx.try_recv() {
        Ok(s) => s.to_value(env),
        Err(_) => Ok(Value::Nil),
    }
}

// ----------------------------------------------------------------------
// Thread
// ----------------------------------------------------------------------

struct Job {
    closure: SendableClosure,
    args: Vec<SendableValue>,
}

enum ThreadState {
    /// Henüz başlatılmadı; iş burada saklanır.
    Ready(Option<Job>),
    Running,
    Done,
    Cancelled,
}

struct ThreadShared {
    state: Mutex<ThreadState>,
    cancel: Arc<AtomicBool>,
    handle: Mutex<Option<JoinHandle<()>>>,
    error: Mutex<Option<LullError>>,
    res: ThreadResources,
}

/// Thread handle'ı (`Value::Thread`).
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
                res,
            }),
        })
    }

    /// `"ready" | "running" | "done" | "cancelled"`.
    pub fn status(&self) -> &'static str {
        match &*self.shared.state.lock().unwrap() {
            ThreadState::Ready(_) => "ready",
            ThreadState::Running => "running",
            ThreadState::Done => "done",
            ThreadState::Cancelled => "cancelled",
        }
    }

    /// Yalnızca `ready` durumunda çalışır; aksi halde `RuntimeError`.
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
                        "thread zaten calisiyor",
                    ))
                }
                ThreadState::Done => {
                    return Err(LullError::new(
                        ErrorKind::RuntimeError,
                        "thread zaten tamamlandi",
                    ))
                }
                ThreadState::Cancelled => {
                    return Err(LullError::new(
                        ErrorKind::RuntimeError,
                        "thread iptal edilmis",
                    ))
                }
            }
        };
        let Some(job) = job else {
            return Err(LullError::new(
                ErrorKind::RuntimeError,
                "thread isi bulunamadi",
            ));
        };
        let shared = self.shared.clone();
        let handle = std::thread::spawn(move || {
            run_job(shared, job);
        });
        *self.shared.handle.lock().unwrap() = Some(handle);
        Ok(())
    }

    /// Thread'i bekler. `ready` iken `RuntimeError`; `done` ise yakalanmamış
    /// hatayı (varsa) iletir; `cancelled` ise `nil`.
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
                    "baslatilmamis thread join edilemez",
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
            // Done / Cancelled
            let st = self.shared.state.lock().unwrap();
            match &*st {
                ThreadState::Done => {
                    drop(st);
                    let err = self.shared.error.lock().unwrap().take();
                    return match err {
                        Some(e) => Err(e),
                        None => Ok(Value::Nil),
                    };
                }
                ThreadState::Cancelled => return Ok(Value::Nil),
                _ => continue,
            }
        }
    }

    /// Kooperatif iptal: `ready` ise doğrudan `cancelled`; `running` ise bayrak
    /// kaldırılır; `done`/`cancelled` ise no-op.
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
            ThreadState::Done | ThreadState::Cancelled => {}
        }
        Ok(Value::Nil)
    }
}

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
                "thread beklenmeyen sekilde sonlandi (panic)",
            )),
        ),
    };
    let mut st = shared.state.lock().unwrap();
    if cancelled {
        *st = ThreadState::Cancelled;
    } else {
        if let Err(e) = result {
            *shared.error.lock().unwrap() = Some(e);
        }
        *st = ThreadState::Done;
    }
}
