//! `lull` stack-based bytecode virtual machine (Phase 3).
//!
//! There is no global lock; all state belongs to a single thread (`Rc<RefCell<...>>`).
//! External I/O goes only through `Host`. For `task` threads, an isolated VM
//! is created with `new_thread`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use crate::ast::{BinOp, TypeRef, TypeTag};
use crate::bytecode::*;
use crate::error::{ErrorKind, LullError};
use crate::fxhash::FxHashMap;
use crate::host::Host;
use crate::stdlib;
use crate::table::Table;
use crate::task::{self, ThreadResources};
use crate::value::*;

/// Remaining `temp` quotas (`None` = unlimited).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TempState {
    pub read: Option<u32>,
    pub write: Option<u32>,
}

/// Call frame.
pub struct CallFrame {
    pub proto: Rc<FunctionProto>,
    pub ip: usize,
    /// Stack index of local slot 0 (parameters start here; for methods slot 0 is `self`).
    pub base: usize,
    /// Stack length to truncate to before pushing the return value (the callee slot).
    pub ret_base: usize,
    pub temps: Vec<TempState>,
    /// Closure supplying the upvalue cells and environment of this frame
    /// (closure and method frames). One handle instead of separate `env` /
    /// `upvalues` clones per call.
    pub closure: Option<Rc<Closure>>,
    /// Explicit environment for non-closure frames (main program, import);
    /// `None` means the frame's closure environment is used.
    pub env: Option<Rc<RefCell<GlobalEnv>>>,
    /// Active class identity while a method runs (private access control).
    pub class_ctx: Option<u64>,
}

/// Active `try` handler.
#[derive(Debug, Clone, Copy)]
pub struct TryFrame {
    pub frame_idx: usize,
    pub handler_ip: usize,
    pub stack_top: usize,
    pub handler_depth: usize,
}

enum Step {
    Continue,
    /// The current frame returned; the result sits at the frame's `ret_base`.
    Return,
}

/// Nested `run_until` outcome: was it a normal return, or an unwind to an outer
/// `try` handler?
enum RunOutcome {
    Returned(Value),
    Unwound,
}

enum ModuleState {
    Loading,
    Loaded(Value),
}

/// Binary operator kind used by the fused superinstructions.
#[derive(Clone, Copy)]
enum BinKind {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[inline(always)]
fn binop_to_kind(op: BinOp) -> Option<BinKind> {
    Some(match op {
        BinOp::Add => BinKind::Add,
        BinOp::Sub => BinKind::Sub,
        BinOp::Mul => BinKind::Mul,
        BinOp::Div => BinKind::Div,
        BinOp::Mod => BinKind::Mod,
        BinOp::Eq => BinKind::Eq,
        BinOp::Ne => BinKind::Ne,
        BinOp::Lt => BinKind::Lt,
        BinOp::Le => BinKind::Le,
        BinOp::Gt => BinKind::Gt,
        BinOp::Ge => BinKind::Ge,
        BinOp::Pow | BinOp::And | BinOp::Or => return None,
    })
}

#[inline(always)]
fn cmp_numbers(kind: BinKind, x: f64, y: f64) -> bool {
    match kind {
        BinKind::Lt => x < y,
        BinKind::Le => x <= y,
        BinKind::Gt => x > y,
        BinKind::Ge => x >= y,
        BinKind::Eq => x == y,
        _ => x != y,
    }
}

/// Exact modulo fast path for integer operands that fit in an IEEE-754 double
/// without loss (`|x| < 2^52`). `i64` `%` truncates toward zero, which matches
/// the sign rules of `f64` `%`; near-zero/zero cases and non-integers fall back
/// to the hardware `f64` remainder so `-0.0`, `NaN` and `Infinity` stay exact.
#[inline(always)]
fn mod_numbers(a: f64, b: f64) -> f64 {
    const LIMIT: f64 = (1i64 << 52) as f64;
    if b != 0.0
        && a != 0.0
        && a > -LIMIT
        && a < LIMIT
        && b > -LIMIT
        && b < LIMIT
        && a.fract() == 0.0
        && b.fract() == 0.0
    {
        let r = (a as i64) % (b as i64);
        if r == 0 {
            // `f64 %` takes the sign of the dividend, so exact multiples keep
            // `-0.0` for a negative dividend.
            (0.0f64).copysign(a)
        } else {
            r as f64
        }
    } else {
        a % b
    }
}

/// Direct-mapped monomorphic cache for `Instance` member resolution.
const MEMBER_CACHE_LEN: usize = 64;

#[derive(Clone)]
enum MemberSlot {
    Field {
        index: usize,
        is_public: bool,
        is_val: bool,
        type_tag: Option<TypeRef>,
    },
    Method {
        closure: Rc<Closure>,
        is_public: bool,
    },
}

struct MemberCacheEntry {
    class_id: u64,
    /// Kept alive so the pointer identity used as part of the key stays unique.
    name: Arc<str>,
    slot: MemberSlot,
}

fn member_cache_index(class_id: u64, name: &Arc<str>) -> usize {
    let p = Arc::as_ptr(name) as *const u8 as usize as u64;
    let h = class_id
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (p >> 3).wrapping_mul(0x517C_C1B7_2722_0A95);
    ((h ^ (h >> 29)) as usize) & (MEMBER_CACHE_LEN - 1)
}

/// Direct-mapped cache for global-name resolution (slot index or builtin native).
const GLOBAL_CACHE_LEN: usize = 64;

#[derive(Clone)]
enum GlobalCacheKind {
    Slot(usize),
    Native(Arc<NativeFunction>),
}

#[derive(Clone)]
struct GlobalCacheEntry {
    /// Keeps the environment alive so its pointer identity stays unique.
    env: Rc<RefCell<GlobalEnv>>,
    /// Keeps the constant name alive so its pointer identity stays unique.
    name: Arc<str>,
    kind: GlobalCacheKind,
    /// Cached copy of a non-temp global slot's value. Must be cleared by every
    /// path that writes the slot (fast/fallback `SET_GLOBAL`, `DECL_GLOBAL`).
    cached: Option<Value>,
}

fn global_cache_index(env: &Rc<RefCell<GlobalEnv>>, name: &Arc<str>) -> usize {
    let e = Rc::as_ptr(env) as *const u8 as usize as u64;
    let p = Arc::as_ptr(name) as *const u8 as usize as u64;
    let h = e
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (p >> 3).wrapping_mul(0x517C_C1B7_2722_0A95);
    ((h ^ (h >> 29)) as usize) & (GLOBAL_CACHE_LEN - 1)
}

/// Direct-mapped cache of heap string constants: `Const(cidx)` produces the
/// same immutable `Value`, so repeated reads avoid re-allocating the string.
const CONST_CACHE_LEN: usize = 64;

struct ConstCacheEntry {
    /// Keeps the prototype alive so its pointer identity stays unique.
    proto: Rc<FunctionProto>,
    cidx: u32,
    value: Value,
}

#[inline(always)]
fn const_cache_index(proto: &Rc<FunctionProto>, cidx: u32) -> usize {
    let p = Rc::as_ptr(proto) as *const u8 as usize as u64;
    let h = (p >> 4).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (cidx as u64).wrapping_mul(0x517C_C1B7_2722_0A95);
    ((h ^ (h >> 29)) as usize) & (CONST_CACHE_LEN - 1)
}

/// Runtime virtual machine.
pub struct Vm {
    stack: Vec<Value>,
    frames: Vec<CallFrame>,
    handlers: Vec<TryFrame>,
    max_steps: Option<u64>,
    steps: u64,
    host: Arc<dyn Host>,
    builtins: Arc<FxHashMap<Arc<str>, Arc<NativeFunction>>>,
    /// Persistent native-call context (host, source name, thread factory).
    native_ctx: NativeCtx,
    modules: HashMap<String, ModuleState>,
    next_class_id: u64,
    cancel_flag: Option<Arc<AtomicBool>>,
    cancelled: bool,
    member_cache: [Option<MemberCacheEntry>; MEMBER_CACHE_LEN],
    global_cache: [Option<GlobalCacheEntry>; GLOBAL_CACHE_LEN],
    const_cache: [Option<ConstCacheEntry>; CONST_CACHE_LEN],
}

impl Vm {
    pub fn new(host: Arc<dyn Host>, max_steps: Option<u64>) -> Self {
        let builtins = Arc::new(stdlib::builtins());
        Self::with_builtins(host, max_steps, builtins)
    }

    /// Creates a VM with natives registered in the Engine (shadowing builtins).
    pub fn with_natives(
        host: Arc<dyn Host>,
        max_steps: Option<u64>,
        natives: &FxHashMap<Arc<str>, Arc<NativeFunction>>,
    ) -> Self {
        let mut map = stdlib::builtins();
        for (k, v) in natives {
            map.insert(k.clone(), v.clone());
        }
        Self::with_builtins(host, max_steps, Arc::new(map))
    }

    fn with_builtins(
        host: Arc<dyn Host>,
        max_steps: Option<u64>,
        builtins: Arc<FxHashMap<Arc<str>, Arc<NativeFunction>>>,
    ) -> Self {
        // Built once per VM: calling a native no longer allocates a
        // thread-factory closure or bumps host/natives refcounts per call.
        let factory_host = host.clone();
        let factory_natives = builtins.clone();
        let factory: Arc<ThreadFactory> =
            Arc::new(move |callee: &Value, args: &[Value], auto_start: bool| {
                task::create_thread(
                    callee,
                    args,
                    ThreadResources {
                        host: factory_host.clone(),
                        natives: factory_natives.clone(),
                        max_steps,
                    },
                    auto_start,
                )
            });
        // Each VM (and each task thread) gets a distinct PRNG seed derived from
        // host time plus a process-wide counter, without a global lock.
        let seed = host.clock_secs().to_bits()
            ^ host.unix_secs().to_bits().rotate_left(17)
            ^ RNG_COUNTER
                .fetch_add(1, Ordering::Relaxed)
                .wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let native_ctx = NativeCtx {
            host: host.clone(),
            source_name: Arc::from("<main>"),
            thread_factory: Some(factory),
            int_cache: Rc::new(RefCell::new(IntStrCache::new())),
            rng: RngState::new(seed),
        };
        Self {
            stack: Vec::new(),
            frames: Vec::new(),
            handlers: Vec::new(),
            max_steps,
            steps: 0,
            host,
            builtins,
            native_ctx,
            modules: HashMap::new(),
            next_class_id: 1,
            cancel_flag: None,
            cancelled: false,
            member_cache: std::array::from_fn(|_| None),
            global_cache: std::array::from_fn(|_| None),
            const_cache: std::array::from_fn(|_| None),
        }
    }

    /// Environment of a frame: explicit `env` (main/import) or its closure's.
    #[inline(always)]
    fn frame_env(f: &CallFrame) -> Option<&Rc<RefCell<GlobalEnv>>> {
        f.env.as_ref().or_else(|| f.closure.as_ref().map(|c| &c.env))
    }

    /// Keeps `native_ctx.source_name` in sync with the current frame's source
    /// file; it only clones the `Arc` when execution moved to another file.
    #[inline(always)]
    fn sync_native_source(&mut self) {
        let needs = match self.frames.last() {
            Some(f) => !Arc::ptr_eq(&self.native_ctx.source_name, &f.proto.source_name),
            None => false,
        };
        if needs {
            if let Some(f) = self.frames.last() {
                self.native_ctx.source_name = f.proto.source_name.clone();
            }
        }
    }

    fn global_cache_get(
        &self,
        env: &Rc<RefCell<GlobalEnv>>,
        name: &Arc<str>,
    ) -> Option<GlobalCacheKind> {
        let idx = global_cache_index(env, name);
        let entry = self.global_cache[idx].as_ref()?;
        if Rc::ptr_eq(&entry.env, env) && Arc::ptr_eq(&entry.name, name) {
            Some(entry.kind.clone())
        } else {
            None
        }
    }

    /// Evicts every cached value for `env`/`slot`. The same global can be
    /// cached under several name handles (one per prototype's constant pool),
    /// so writes invalidate by slot across the whole cache.
    #[inline]
    fn invalidate_global_slot(&mut self, env: &Rc<RefCell<GlobalEnv>>, slot: usize) {
        for c in self.global_cache.iter_mut() {
            let matches = match c {
                Some(e) => {
                    Rc::ptr_eq(&e.env, env)
                        && matches!(e.kind, GlobalCacheKind::Slot(s) if s == slot)
                }
                None => false,
            };
            if matches {
                *c = None;
            }
        }
    }

    fn global_cache_store(
        &mut self,
        env: &Rc<RefCell<GlobalEnv>>,
        name: &Arc<str>,
        kind: GlobalCacheKind,
        cached: Option<Value>,
    ) {
        let idx = global_cache_index(env, name);
        self.global_cache[idx] = Some(GlobalCacheEntry {
            env: env.clone(),
            name: name.clone(),
            kind,
            cached,
        });
    }

    /// Full `GET_GLOBAL` resolution (global slot, native builtin, builtin table)
    /// including `temp` read-quota accounting.
    fn get_global_value(&mut self, fi: usize, cidx: u32) -> Result<Value, LullError> {
        if let Some(v) = self.fast_get_global(fi, cidx) {
            return Ok(v);
        }
        let name_arc = match self.frames[fi].proto.chunk.constants.get(cidx as usize) {
            Some(Constant::String(s)) => s.clone(),
            _ => return Err(self.rt("invalid constant index (internal error)")),
        };
        let env = self.cur_env();
        if let Some(kind) = self.global_cache_get(&env, &name_arc) {
            match kind {
                GlobalCacheKind::Slot(slot) => {
                    let e = env.borrow();
                    let g = &e.slots[slot];
                    if !g.is_temp {
                        return Ok(g.value.clone());
                    }
                }
                GlobalCacheKind::Native(nf) => return Ok(Value::Native(nf)),
            }
        }
        let name: &str = &name_arc;
        let found = {
            let mut e = env.borrow_mut();
            // Defensive: even if the compiler has no temp info, the global
            // temp quota is enforced here too.
            if let Some(t) = e.global_temps.get(name).copied() {
                match t.read {
                    Some(0) => {
                        return Err(LullError::new(
                            ErrorKind::TempExpiredError,
                            format!("temp '{}' read quota exhausted", name_arc),
                        ));
                    }
                    Some(n) => {
                        if let Some(gt) = e.global_temps.get_mut(name) {
                            gt.read = Some(n - 1);
                        }
                    }
                    None => {}
                }
            }
            e.globals
                .get(name)
                .map(|&slot| (slot, e.slots[slot].value.clone()))
        };
        if let Some((slot, v)) = found {
            self.global_cache_store(
                &env,
                &name_arc,
                GlobalCacheKind::Slot(slot),
                Some(v.clone()),
            );
            Ok(v)
        } else if let Some(nf) = self.builtins.get(&*name_arc) {
            let nf = nf.clone();
            self.global_cache_store(
                &env,
                &name_arc,
                GlobalCacheKind::Native(nf.clone()),
                None,
            );
            Ok(Value::Native(nf))
        } else if let Some(v) = stdlib::builtin_table(&name_arc) {
            Ok(v)
        } else {
            Err(self.rt(format!("undefined: {}", name_arc)))
        }
    }

    /// Fast path for `GET_GLOBAL` on a warm global cache: borrows the constant
    /// name without cloning its `Arc<str>` handle.
    #[inline(always)]
    fn fast_get_global(&self, fi: usize, cidx: u32) -> Option<Value> {
        let frame = self.frames.get(fi)?;
        let Some(Constant::String(name)) = frame.proto.chunk.constants.get(cidx as usize) else {
            return None;
        };
        let env = Self::frame_env(frame)?;
        let idx = global_cache_index(env, name);
        let entry = self.global_cache[idx].as_ref()?;
        if !Rc::ptr_eq(&entry.env, env) || !Arc::ptr_eq(&entry.name, name) {
            return None;
        }
        match &entry.kind {
            GlobalCacheKind::Slot(slot) => {
                if let Some(v) = &entry.cached {
                    return Some(v.clone());
                }
                let e = env.borrow();
                let g = e.slots.get(*slot)?;
                if g.is_temp {
                    None
                } else {
                    Some(g.value.clone())
                }
            }
            GlobalCacheKind::Native(nf) => Some(Value::Native(nf.clone())),
        }
    }

    /// Fast path for `SET_GLOBAL` on a warm global cache: plain (non-temp,
    /// mutable, untyped) slots only. Returns `false` to fall back to the
    /// full path (which reports `val`/type/temp errors).
    #[inline(always)]
    fn fast_set_global(&mut self, fi: usize, cidx: u32, value: &Value) -> bool {
        let Some(frame) = self.frames.get(fi) else {
            return false;
        };
        let Some(Constant::String(name)) = frame.proto.chunk.constants.get(cidx as usize) else {
            return false;
        };
        let Some(env) = Self::frame_env(frame).cloned() else {
            return false;
        };
        let idx = global_cache_index(&env, name);
        let Some(entry) = self.global_cache[idx].as_ref() else {
            return false;
        };
        if !Rc::ptr_eq(&entry.env, &env) || !Arc::ptr_eq(&entry.name, name) {
            return false;
        }
        let GlobalCacheKind::Slot(slot) = &entry.kind else {
            return false;
        };
        let slot = *slot;
        {
            let mut e = env.borrow_mut();
            let Some(g) = e.slots.get_mut(slot) else {
                return false;
            };
            if g.is_temp || g.is_val || g.type_tag.is_some() {
                return false;
            }
            g.value = value.clone();
        }
        // Drop cached copies so later reads see the new value.
        self.invalidate_global_slot(&env, slot);
        true
    }

    /// Isolated VM for a `task` thread (shared native table + cancel flag).
    pub fn new_thread(
        host: Arc<dyn Host>,
        natives: Arc<FxHashMap<Arc<str>, Arc<NativeFunction>>>,
        max_steps: Option<u64>,
        cancel: Arc<AtomicBool>,
    ) -> Self {
        let mut vm = Self::with_builtins(host, max_steps, natives);
        vm.cancel_flag = Some(cancel);
        vm
    }

    /// Current stack length (for stack leak tests).
    pub fn stack_len(&self) -> usize {
        self.stack.len()
    }

    /// Number of executed opcodes.
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// Did the thread stop due to cooperative cancellation?
    pub fn was_cancelled(&self) -> bool {
        self.cancelled
    }

    /// Runs the main program prototype in a fresh global environment.
    pub fn run_proto(&mut self, proto: Arc<FunctionProto>) -> Result<Value, LullError> {
        let env = Rc::new(RefCell::new(GlobalEnv::new()));
        self.run_proto_in_env(proto, env)
    }

    /// Runs the main program prototype in the given persistent global environment (REPL).
    /// The step budget starts from zero on each run.
    pub fn run_proto_in_env(
        &mut self,
        proto: Arc<FunctionProto>,
        env: Rc<RefCell<GlobalEnv>>,
    ) -> Result<Value, LullError> {
        self.steps = 0;
        let temps = init_temps(&proto);
        let base = self.stack.len();
        self.frames.push(CallFrame {
            proto: Rc::new((*proto).clone()),
            ip: 0,
            base,
            ret_base: base,
            temps,
            closure: None,
            env: Some(env),
            class_ctx: None,
        });
        match self.run_until(0)? {
            RunOutcome::Returned(v) => Ok(v),
            RunOutcome::Unwound => Err(self.rt("unexpected unwind (internal error)")),
        }
    }

    /// Calls a closure with the given arguments (task thread entry).
    pub fn call_value(&mut self, callee: Value, args: Vec<Value>) -> Result<Value, LullError> {
        if !callee.is_closure() {
            return Err(LullError::new(
                ErrorKind::TypeError,
                format!("not callable: {}", callee.type_name()),
            ));
        }
        let cl = callee.into_closure().expect("closure checked");
        let target = self.frames.len();
        let ret_base = self.stack.len();
        for a in args {
            self.stack.push(a);
        }
        self.enter_closure_frame(cl, ret_base, ret_base, self.stack.len() - ret_base)?;
        match self.run_until(target)? {
            RunOutcome::Returned(v) => Ok(v),
            RunOutcome::Unwound => Ok(Value::Nil),
        }
    }

    // ------------------------------------------------------------------
    // Helpers
    // ------------------------------------------------------------------

    /// Reads a plain local slot (dereferencing a cell when the slot holds one).
    #[inline(always)]
    fn local_get(&self, base: usize, slot: u16) -> Result<Value, LullError> {
        let idx = base + slot as usize;
        let raw = self
            .stack
            .get(idx)
            .ok_or_else(|| self.rt("invalid local slot (internal error)"))?;
        match raw.view() {
            View::Cell(c) => Ok(c.borrow().clone()),
            _ => Ok(raw.clone()),
        }
    }

    #[inline(always)]
    fn get_index_value(&self, object: Value, key: Value) -> Result<Value, LullError> {
        let View::Table(t) = object.view() else {
            return Err(self.type_err(format!(
                "index access can only be done on a Table, found: {}",
                object.type_name()
            )));
        };
        match array_fast_index(&key) {
            Some(i) => Ok(t.borrow().get_array_index(i)),
            None => t.borrow().get(&key),
        }
    }

    /// Compares two values for a fused comparison; error text matches the
    /// non-fused comparison opcodes.
    #[inline(always)]
    fn cmp_values(&self, kind: BinKind, a: &Value, b: &Value) -> Result<bool, LullError> {
        match kind {
            BinKind::Eq => Ok(a.eq_value(b)),
            BinKind::Ne => Ok(!a.eq_value(b)),
            _ => {
                let (Some(x), Some(y)) = (a.as_number(), b.as_number()) else {
                    return Err(self.type_err(format!(
                        "comparison can only be done with Number, found: {} and {}",
                        a.type_name(),
                        b.type_name()
                    )));
                };
                Ok(cmp_numbers(kind, x, y))
            }
        }
    }

    /// Applies a binary operator to two values; error text matches the
    /// non-fused `Add` / arithmetic / comparison opcodes.
    fn bin_values(&self, kind: BinKind, a: Value, b: Value) -> Result<Value, LullError> {
        match kind {
            BinKind::Add => match (a.view(), b.view()) {
                (View::Number(x), View::Number(y)) => Ok(Value::Number(x + y)),
                (View::String(x), View::String(y)) => {
                    Ok(Value::concat(x.as_str(), y.as_str()))
                }
                _ => Err(self.type_err(format!(
                    "'+' operator cannot be used with these types: {} and {}",
                    a.type_name(),
                    b.type_name()
                ))),
            },
            BinKind::Sub | BinKind::Mul | BinKind::Div | BinKind::Mod => {
                let (Some(x), Some(y)) = (a.as_number(), b.as_number()) else {
                    let sym = match kind {
                        BinKind::Sub => "-",
                        BinKind::Mul => "*",
                        BinKind::Div => "/",
                        _ => "%",
                    };
                    return Err(self.type_err(format!(
                        "'{}' operator expects Number, found: {} and {}",
                        sym,
                        a.type_name(),
                        b.type_name()
                    )));
                };
                Ok(Value::Number(match kind {
                    BinKind::Sub => x - y,
                    BinKind::Mul => x * y,
                    BinKind::Div => x / y,
                    _ => mod_numbers(x, y),
                }))
            }
            BinKind::Eq => Ok(Value::Bool(a.eq_value(&b))),
            BinKind::Ne => Ok(Value::Bool(!a.eq_value(&b))),
            _ => Ok(Value::Bool(self.cmp_values(kind, &a, &b)?)),
        }
    }

    /// `CONST n; <binop>` fused: replaces the top of the stack in place.
    #[inline(always)]
    fn exec_const_op(&mut self, fi: usize, kind: BinKind, cidx: u32) -> Result<(), LullError> {
        let y = match self.frames[fi].proto.chunk.constants.get(cidx as usize) {
            Some(Constant::Number(n)) => *n,
            _ => return Err(self.rt("invalid constant kind (internal error)")),
        };
        let len = self.stack.len();
        if len == 0 {
            return Err(self.rt("stack is empty (internal error)"));
        }
        let fast = match self.stack[len - 1].as_number() {
            Some(x) => Some(match kind {
                BinKind::Add => Value::Number(x + y),
                BinKind::Sub => Value::Number(x - y),
                BinKind::Mul => Value::Number(x * y),
                BinKind::Div => Value::Number(x / y),
                BinKind::Mod => Value::Number(mod_numbers(x, y)),
                _ => Value::Bool(cmp_numbers(kind, x, y)),
            }),
            None => None,
        };
        if let Some(v) = fast {
            self.stack[len - 1] = v;
            return Ok(());
        }
        let a = self.stack[len - 1].clone();
        let v = self.bin_values(kind, a, Value::Number(y))?;
        self.stack[len - 1] = v;
        Ok(())
    }

    /// `GET_LOCAL a; GET_LOCAL b; <binop>` fused.
    #[inline(always)]
    fn exec_local_op(
        &mut self,
        fi: usize,
        kind: BinKind,
        sa: u16,
        sb: u16,
    ) -> Result<(), LullError> {
        let base = self.frames[fi].base;
        let ia = base + sa as usize;
        let ib = base + sb as usize;
        let slen = self.stack.len();
        if ia >= slen || ib >= slen {
            return Err(self.rt("invalid local slot (internal error)"));
        }
        let fast = match (self.stack[ia].as_number(), self.stack[ib].as_number()) {
            (Some(x), Some(y)) => Some(match kind {
                BinKind::Add => Value::Number(x + y),
                BinKind::Sub => Value::Number(x - y),
                BinKind::Mul => Value::Number(x * y),
                BinKind::Div => Value::Number(x / y),
                BinKind::Mod => Value::Number(mod_numbers(x, y)),
                _ => Value::Bool(cmp_numbers(kind, x, y)),
            }),
            _ => None,
        };
        let v = match fast {
            Some(v) => v,
            None => {
                let a = self.local_get(base, sa)?;
                let b = self.local_get(base, sb)?;
                self.bin_values(kind, a, b)?
            }
        };
        self.stack.push(v);
        Ok(())
    }

    /// Shared `x++`/`x--` on a plain local (also used by the fused for-loop step).
    #[inline(always)]
    fn exec_inc_local(&mut self, fi: usize, slot: u16, delta: f64) -> Result<(), LullError> {
        let base = self.frames[fi].base;
        let idx = base + slot as usize;
        let Some(top) = self.stack.get(idx) else {
            return Err(self.rt("invalid local slot (internal error)"));
        };
        let top_num = top.as_number();
        let cell = top.clone_cell();
        if let Some(n) = top_num {
            self.stack[idx] = Value::Number(n + delta);
        } else if let Some(c) = cell {
            let next = match c.borrow().as_number() {
                Some(n) => n + delta,
                None => {
                    let tn = c.borrow().type_name();
                    return Err(self.type_err(format!(
                        "'+' operator cannot be used with these types: {} and Number",
                        tn
                    )));
                }
            };
            *c.borrow_mut() = Value::Number(next);
        } else {
            let tn = self.stack[idx].type_name();
            return Err(self.type_err(format!(
                "'+' operator cannot be used with these types: {} and Number",
                tn
            )));
        }
        Ok(())
    }

    fn rt(&self, msg: impl Into<String>) -> LullError {
        LullError::new(ErrorKind::RuntimeError, msg)
    }

    fn type_err(&self, msg: impl Into<String>) -> LullError {
        LullError::new(ErrorKind::TypeError, msg)
    }

    #[inline(always)]
    fn pop(&mut self) -> Result<Value, LullError> {
        self.stack
            .pop()
            .ok_or_else(|| self.rt("stack is empty (internal error)"))
    }

    #[inline(always)]
    fn peek(&self) -> Result<&Value, LullError> {
        self.stack
            .last()
            .ok_or_else(|| self.rt("stack is empty (internal error)"))
    }

    #[inline(always)]
    fn cur_frame_idx(&self) -> usize {
        self.frames.len() - 1
    }

    #[inline(always)]
    fn base(&self) -> usize {
        self.frames[self.cur_frame_idx()].base
    }

    #[inline(always)]
    fn cur_env(&self) -> Rc<RefCell<GlobalEnv>> {
        self.frames
            .last()
            .and_then(Self::frame_env)
            .cloned()
            .unwrap_or_else(|| Rc::new(RefCell::new(GlobalEnv::new())))
    }

    /// Takes a branch to `target` (validating it) and runs the cooperative
    /// cancellation / step-budget check when the branch is a loop back-edge
    /// (`target <= ip`).
    #[inline(always)]
    fn branch(&mut self, fi: usize, ip: usize, target: u32) -> Result<(), LullError> {
        let t = target as usize;
        if t <= ip {
            self.tick(fi, ip)?;
        }
        let len = self.frames[fi].proto.chunk.code.len();
        if t > len {
            return Err(self.rt("invalid jump target (internal error)"));
        }
        self.frames[fi].ip = t;
        Ok(())
    }

    #[inline(always)]
    fn check_jump(&self, target: u32) -> Result<usize, LullError> {
        let fi = self.cur_frame_idx();
        let len = self.frames[fi].proto.chunk.code.len();
        let t = target as usize;
        if t > len {
            return Err(self.rt("invalid jump target (internal error)"));
        }
        Ok(t)
    }

    /// Clones the `Arc<str>` handle of a string constant (refcount bump, no allocation).
    #[inline(always)]
    fn const_arc(&self, idx: u32) -> Result<Arc<str>, LullError> {
        let fi = self.cur_frame_idx();
        match self.frames[fi].proto.chunk.constants.get(idx as usize) {
            Some(Constant::String(s)) => Ok(s.clone()),
            _ => Err(self.rt("invalid constant index (internal error)")),
        }
    }

    fn const_string(&self, idx: u32) -> Result<Rc<str>, LullError> {
        let fi = self.cur_frame_idx();
        match self.frames[fi].proto.chunk.string_const(idx) {
            Some(s) => Ok(Rc::from(s)),
            None => Err(self.rt("invalid constant index (internal error)")),
        }
    }

    fn cur_const(&self, idx: u32) -> Result<Constant, LullError> {
        let fi = self.cur_frame_idx();
        self.frames[fi]
            .proto
            .chunk
            .constants
            .get(idx as usize)
            .cloned()
            .ok_or_else(|| self.rt("invalid constant index (internal error)"))
    }

    /// Cooperative-cancellation and step-budget check. Runs only on loop
    /// back-edges, calls, and `loop(...)` delays instead of every instruction.
    /// On failure the VM is left clean and the error is returned directly
    /// (it is never routed through `try` handlers).
    #[inline(always)]
    fn tick(&mut self, fi: usize, ip: usize) -> Result<(), LullError> {
        if let Some(flag) = &self.cancel_flag {
            if flag.load(Ordering::SeqCst) {
                self.cancelled = true;
                self.cleanup_after_abort();
                return Err(self.rt("thread was cancelled"));
            }
        }
        if let Some(max) = self.max_steps {
            if self.steps > max {
                let frame = self.frames.get(fi).or_else(|| self.frames.last());
                let (line, col) = frame
                    .map(|f| f.proto.chunk.line_at(ip))
                    .unwrap_or((0, 0));
                let err = LullError::at(
                    ErrorKind::RuntimeError,
                    format!("step limit exceeded (max_steps = {})", max),
                    line,
                    col,
                );
                self.cleanup_after_abort();
                return Err(err);
            }
        }
        Ok(())
    }

    /// Resolves a `temp` opcode operand: (location, is_val, display name).
    fn temp_loc(&self, tid: u32) -> Result<(TempLoc, bool, String), LullError> {
        let f = self.frames.last().ok_or_else(|| self.rt("no frame"))?;
        let tref = f
            .proto
            .temp_ref(tid)
            .ok_or_else(|| self.rt("invalid temp reference (internal error)"))?;
        match tref {
            TempRef::FrameTemp(info_idx) => {
                let ti = f
                    .proto
                    .temp_infos
                    .get(info_idx as usize)
                    .ok_or_else(|| self.rt("invalid temp info (internal error)"))?;
                Ok((TempLoc::Frame(ti.slot as usize), ti.is_val, ti.name.to_string()))
            }
            TempRef::GlobalTemp(cidx) => {
                let name = f
                    .proto
                    .global_name(cidx)
                    .ok_or_else(|| self.rt("invalid temp global name (internal error)"))?;
                let gname: Rc<str> = Rc::from(&*name);
                let env = Self::frame_env(f)
                    .cloned()
                    .ok_or_else(|| self.rt("no frame environment (internal error)"))?;
                let is_val = env
                    .borrow()
                    .global_temps
                    .get(&gname)
                    .map(|g| g.is_val)
                    .unwrap_or(false);
                Ok((TempLoc::Global(gname), is_val, name.to_string()))
            }
        }
    }

    fn temp_state(&self, loc: &TempLoc) -> Result<TempState, LullError> {
        match loc {
            TempLoc::Frame(slot) => self.frames[self.cur_frame_idx()]
                .temps
                .get(*slot)
                .copied()
                .ok_or_else(|| self.rt("invalid temp slot (internal error)")),
            TempLoc::Global(name) => {
                let env = self.cur_env();
                let e = env.borrow();
                e.global_temps
                    .get(name)
                    .map(|g| TempState {
                        read: g.read,
                        write: g.write,
                    })
                    .ok_or_else(|| self.rt(format!("undefined temp: {}", name)))
            }
        }
    }

    fn set_temp_state(&mut self, loc: &TempLoc, st: TempState) -> Result<(), LullError> {
        match loc {
            TempLoc::Frame(slot) => {
                let fi = self.cur_frame_idx();
                if let Some(t) = self.frames[fi].temps.get_mut(*slot) {
                    *t = st;
                    Ok(())
                } else {
                    Err(self.rt("invalid temp slot (internal error)"))
                }
            }
            TempLoc::Global(name) => {
                let env = self.cur_env();
                let mut e = env.borrow_mut();
                if let Some(g) = e.global_temps.get_mut(name) {
                    g.read = st.read;
                    g.write = st.write;
                    Ok(())
                } else {
                    Err(self.rt(format!("undefined temp: {}", name)))
                }
            }
        }
    }

    /// Formats the current call stack innermost-first for `err.trace`.
    fn capture_trace(&self) -> Option<String> {
        if self.frames.is_empty() {
            return None;
        }
        let mut out = String::new();
        for f in self.frames.iter().rev() {
            if !out.is_empty() {
                out.push('\n');
            }
            let (line, _) = f.proto.chunk.line_at(f.ip);
            out.push_str(&format!(
                "at {} ({}:{})",
                f.proto.name, f.proto.source_name, line
            ));
        }
        Some(out)
    }

    /// On error, jumps to the innermost `try` handler.
    fn handle_error(&mut self, err: LullError) -> Result<(), LullError> {
        let Some(h) = self.handlers.pop() else {
            return Err(err);
        };
        if self.frames.len() > h.frame_idx + 1 {
            self.frames.truncate(h.frame_idx + 1);
        }
        self.stack.truncate(h.stack_top);
        self.stack.push(error_table_value(&err));
        self.frames[h.frame_idx].ip = h.handler_ip;
        Ok(())
    }

    // ------------------------------------------------------------------
    // Main loop
    // ------------------------------------------------------------------

    fn run_until(&mut self, target_depth: usize) -> Result<RunOutcome, LullError> {
        // Without a step limit the per-opcode counter is accumulated in a local
        // and folded into `self.steps` on exit, avoiding a field write per op.
        let counting = self.max_steps.is_some();
        let mut extra: u64 = 0;
        let res = self.run_until_loop(target_depth, counting, &mut extra);
        if extra != 0 {
            self.steps = self.steps.wrapping_add(extra);
        }
        res
    }

    fn run_until_loop(
        &mut self,
        target_depth: usize,
        counting: bool,
        extra: &mut u64,
    ) -> Result<RunOutcome, LullError> {
        loop {
            if self.frames.len() <= target_depth {
                return Ok(RunOutcome::Returned(Value::Nil));
            }
            let fi = self.frames.len() - 1;
            let ip = self.frames[fi].ip;
            let code_len = self.frames[fi].proto.chunk.code.len();
            if ip >= code_len {
                let err = self.rt("unexpected end of code (internal error)");
                self.cleanup_after_abort();
                return Err(err);
            }
            // `OpCode` is `Copy`; no clone of the instruction.
            let op = self.frames[fi].proto.chunk.code[ip];
            self.frames[fi].ip = ip + 1;
            // Cheap opcode counter; the expensive limit/cancellation checks
            // happen only at the safe points below.
            if counting {
                self.steps += 1;
            } else {
                *extra += 1;
            }

            // Step budget and cancellation are checked inside the call and
            // jump handlers (only on calls and loop back-edges).
            match self.exec_step(op, fi, ip) {
                Ok(Step::Continue) => {}
                Ok(Step::Return) => {
                    if self.frames.len() <= target_depth {
                        // `exec_step` left the return value at the caller's slot;
                        // since the target was reached, take it back.
                        let v = self.stack.pop().unwrap_or(Value::Nil);
                        return Ok(RunOutcome::Returned(v));
                    }
                }
                Err(e) => {
                    // Source position is looked up only on the error path.
                    let frame = self.frames.get(fi).or_else(|| self.frames.last());
                    let (line, col) = frame
                        .map(|f| f.proto.chunk.line_at(ip))
                        .unwrap_or((0, 0));
                    let source_name = frame.map(|f| f.proto.source_name.clone());
                    let e = e.with_pos(line, col);
                    let e = match source_name {
                        Some(src) if !src.is_empty() => e.with_file(&src),
                        _ => e,
                    };
                    let e = match self.capture_trace() {
                        Some(trace) => e.with_trace(trace),
                        None => e,
                    };
                    if let Err(e) = self.handle_error(e) {
                        self.cleanup_after_abort();
                        return Err(e);
                    }
                    // If the error was caught in a lower frame, the nested run stops;
                    // control continues in the outer loop from the handler point.
                    if self.frames.len() <= target_depth {
                        return Ok(RunOutcome::Unwound);
                    }
                }
            }
        }
    }

    /// Leaves the VM clean after an uncaught error / step limit
    /// (stack leak tests expect `stack_len() == 0`).
    fn cleanup_after_abort(&mut self) {
        self.stack.clear();
        self.frames.clear();
        self.handlers.clear();
    }

    #[inline(always)]
    fn exec_step(&mut self, op: OpCode, fi: usize, ip: usize) -> Result<Step, LullError> {
        match op {
            OpCode::Const(idx) => {
                // Warm string-constant cache hit: one Rc bump, no allocation.
                let hit = {
                    let frame = &self.frames[fi];
                    let slot = const_cache_index(&frame.proto, idx);
                    match &self.const_cache[slot] {
                        Some(e) if e.cidx == idx && Rc::ptr_eq(&e.proto, &frame.proto) => {
                            Some(e.value.clone())
                        }
                        _ => None,
                    }
                };
                if let Some(v) = hit {
                    self.stack.push(v);
                    return Ok(Step::Continue);
                }
                let v = match self.frames[fi].proto.chunk.constants.get(idx as usize) {
                    Some(Constant::Number(n)) => Value::Number(*n),
                    Some(Constant::String(s)) => {
                        let v = Value::from_rc_str(Rc::from(&**s));
                        let proto = self.frames[fi].proto.clone();
                        let slot = const_cache_index(&proto, idx);
                        self.const_cache[slot] = Some(ConstCacheEntry {
                            proto,
                            cidx: idx,
                            value: v.clone(),
                        });
                        v
                    }
                    _ => return Err(self.rt("invalid constant kind (internal error)")),
                };
                self.stack.push(v);
            }
            OpCode::Nil => self.stack.push(Value::Nil),
            OpCode::True => self.stack.push(Value::Bool(true)),
            OpCode::False => self.stack.push(Value::Bool(false)),
            OpCode::Pop => {
                self.pop()?;
            }
            OpCode::Dup => {
                let v = self.peek()?.clone();
                self.stack.push(v);
            }
            OpCode::GetLocal(slot) => {
                // A slot can be reused; whether it is a cell is determined from
                // the runtime value itself.
                let idx = self.frames[fi].base + slot as usize;
                let raw = self
                    .stack
                    .get(idx)
                    .cloned()
                    .ok_or_else(|| self.rt("invalid local slot (internal error)"))?;
                let v = match raw.view() {
                    View::Cell(c) => c.borrow().clone(),
                    _ => raw,
                };
                self.stack.push(v);
            }
            OpCode::SetLocal(slot) => {
                let value = self.pop()?;
                let idx = self.frames[fi].base + slot as usize;
                if idx >= self.stack.len() {
                    return Err(self.rt("invalid local slot (internal error)"));
                }
                let cell = self.stack[idx].clone_cell();
                if let Some(c) = cell {
                    *c.borrow_mut() = value;
                } else {
                    self.stack[idx] = value;
                }
            }
            OpCode::SetLocalChecked { slot, tag } => {
                let value = self.pop()?;
                check_type(tag, &value)?;
                let idx = self.frames[fi].base + slot as usize;
                if idx >= self.stack.len() {
                    return Err(self.rt("invalid local slot (internal error)"));
                }
                let cell = self.stack[idx].clone_cell();
                if let Some(c) = cell {
                    *c.borrow_mut() = value;
                } else {
                    self.stack[idx] = value;
                }
            }
            OpCode::MakeCell => {
                let value = self.pop()?;
                self.stack.push(Value::Cell(Rc::new(RefCell::new(value))));
            }
            OpCode::GetGlobal(cidx) => {
                let v = self.get_global_value(fi, cidx)?;
                self.stack.push(v);
            }
            OpCode::SetGlobal(cidx) => {
                let value = self.pop()?;
                if self.fast_set_global(fi, cidx, &value) {
                    return Ok(Step::Continue);
                }
                let name_arc = self.const_arc(cidx)?;
                let env = self.cur_env();
                if let Some(GlobalCacheKind::Slot(slot)) = self.global_cache_get(&env, &name_arc) {
                    let mut e = env.borrow_mut();
                    if !e.slots[slot].is_temp {
                        let g = &mut e.slots[slot];
                        if g.is_val {
                            return Err(LullError::new(
                                ErrorKind::MutabilityError,
                                "cannot assign to a constant (val) global variable",
                            ));
                        }
                        if let Some(tag) = g.type_tag.clone() {
                            check_type_ref(&tag, &value)?;
                        }
                        g.value = value;
                        drop(e);
                        // Drop cached copies so later reads see the new value.
                        self.invalidate_global_slot(&env, slot);
                        return Ok(Step::Continue);
                    }
                }
                let name: &str = &name_arc;
                let mut e = env.borrow_mut();
                let Some(slot) = e.globals.get(name).copied() else {
                    return Err(self.rt(format!("undefined: {}", name_arc)));
                };
                let is_val = e.slots[slot].is_val;
                let type_tag = e.slots[slot].type_tag.clone();
                let is_temp = e.slots[slot].is_temp;
                if is_val {
                    return Err(LullError::new(
                        ErrorKind::MutabilityError,
                        "cannot assign to a constant (val) global variable",
                    ));
                }
                if let Some(tag) = type_tag.as_ref() {
                    check_type_ref(tag, &value)?;
                }
                if is_temp {
                    if let Some(t) = e.global_temps.get(name).copied() {
                        if t.is_val {
                            return Err(LullError::new(
                                ErrorKind::MutabilityError,
                                format!("temp '{}' is val and cannot be written", name_arc),
                            ));
                        }
                        match t.write {
                            Some(0) => {
                                return Err(LullError::new(
                                    ErrorKind::TempExpiredError,
                                    format!("temp '{}' write quota exhausted", name_arc),
                                ));
                            }
                            Some(n) => {
                                if let Some(gt) = e.global_temps.get_mut(name) {
                                    gt.write = Some(n - 1);
                                }
                            }
                            None => {}
                        }
                    }
                }
                e.slots[slot].value = value;
                drop(e);
                self.invalidate_global_slot(&env, slot);
                self.global_cache_store(&env, &name_arc, GlobalCacheKind::Slot(slot), None);
                return Ok(Step::Continue);
            }
            OpCode::DeclGlobal(info_idx) => {
                let info = self.frames[fi]
                    .proto
                    .chunk
                    .decl_infos
                    .get(info_idx as usize)
                    .cloned()
                    .ok_or_else(|| self.rt("invalid declaration metadata (internal error)"))?;
                let gname_arc = self.const_arc(info.name)?;
                let value = self.pop()?;
                let env = self.cur_env();
                {
                    let mut e = env.borrow_mut();
                    if e.globals.contains_key(&*gname_arc) {
                        return Err(self.rt(format!("global '{}' is already defined", gname_arc)));
                    }
                    let gname: Rc<str> = Rc::from(&*gname_arc);
                    let slot = e.slots.len();
                    e.slots.push(GlobalSlot {
                        value,
                        is_val: info.is_val,
                        type_tag: info.type_tag.clone(),
                        is_temp: info.is_temp,
                    });
                    e.globals.insert(gname.clone(), slot);
                    if info.is_temp {
                        e.global_temps.insert(
                            gname,
                            GlobalTemp {
                                read: info.read,
                                write: info.write,
                                is_val: info.is_val,
                            },
                        );
                    }
                }
                // A new declaration may shadow a cached builtin resolution.
                for c in self.global_cache.iter_mut() {
                    *c = None;
                }
            }
            OpCode::Add => {
                let len = self.stack.len();
                if len < 2 {
                    return Err(self.rt("stack is empty (internal error)"));
                }
                // In-place Number fast path: result overwrites the left operand.
                let fast = match (
                    self.stack[len - 2].as_number(),
                    self.stack[len - 1].as_number(),
                ) {
                    (Some(x), Some(y)) => Some(x + y),
                    _ => None,
                };
                if let Some(r) = fast {
                    self.stack[len - 2] = Value::Number(r);
                    self.stack.pop();
                } else {
                    let b = self.pop()?;
                    let a = self.pop()?;
                    let v = match (a.view(), b.view()) {
                        (View::String(x), View::String(y)) => {
                            Value::concat(x.as_str(), y.as_str())
                        }
                        _ => {
                            return Err(self.type_err(format!(
                                "'+' operator cannot be used with these types: {} and {}",
                                a.type_name(),
                                b.type_name()
                            )));
                        }
                    };
                    self.stack.push(v);
                }
            }
            OpCode::ToString => {
                let v = self.pop()?;
                self.stack.push(Value::String(v.to_display_rc()));
            }
            OpCode::Sub | OpCode::Mul | OpCode::Div | OpCode::Mod | OpCode::Pow => {
                let len = self.stack.len();
                if len < 2 {
                    return Err(self.rt("stack is empty (internal error)"));
                }
                let fast = match (
                    self.stack[len - 2].as_number(),
                    self.stack[len - 1].as_number(),
                ) {
                    (Some(x), Some(y)) => Some(match op {
                        OpCode::Sub => x - y,
                        OpCode::Mul => x * y,
                        OpCode::Div => x / y,
                        OpCode::Mod => mod_numbers(x, y),
                        _ => x.powf(y),
                    }),
                    _ => None,
                };
                if let Some(r) = fast {
                    self.stack[len - 2] = Value::Number(r);
                    self.stack.pop();
                } else {
                    let b = self.pop()?;
                    let a = self.pop()?;
                    let sym = match op {
                        OpCode::Sub => "-",
                        OpCode::Mul => "*",
                        OpCode::Div => "/",
                        OpCode::Mod => "%",
                        _ => "^",
                    };
                    return Err(self.type_err(format!(
                        "'{}' operator expects Number, found: {} and {}",
                        sym,
                        a.type_name(),
                        b.type_name()
                    )));
                }
            }
            OpCode::Neg => {
                let len = self.stack.len();
                if len == 0 {
                    return Err(self.rt("stack is empty (internal error)"));
                }
                if let Some(x) = self.stack[len - 1].as_number() {
                    self.stack[len - 1] = Value::Number(-x);
                } else {
                    let a = self.pop()?;
                    let Some(x) = a.as_number() else {
                        return Err(self.type_err(format!(
                            "'-' operator expects Number, found: {}",
                            a.type_name()
                        )));
                    };
                    self.stack.push(Value::Number(-x));
                }
            }
            OpCode::Not => {
                let len = self.stack.len();
                let a = self
                    .stack
                    .last()
                    .ok_or_else(|| self.rt("stack is empty (internal error)"))?;
                let b = !a.truthy();
                self.stack[len - 1] = Value::Bool(b);
            }
            OpCode::Eq | OpCode::Ne => {
                let len = self.stack.len();
                if len < 2 {
                    return Err(self.rt("stack is empty (internal error)"));
                }
                let fast = match (
                    self.stack[len - 2].as_number(),
                    self.stack[len - 1].as_number(),
                ) {
                    (Some(x), Some(y)) => Some(if op == OpCode::Eq { x == y } else { x != y }),
                    _ => None,
                };
                if let Some(eq) = fast {
                    self.stack[len - 2] = Value::Bool(eq);
                    self.stack.pop();
                } else {
                    let b = self.pop()?;
                    let a = self.pop()?;
                    let eq = a.eq_value(&b);
                    self.stack.push(Value::Bool(if op == OpCode::Eq { eq } else { !eq }));
                }
            }
            OpCode::Lt | OpCode::Le | OpCode::Gt | OpCode::Ge => {
                let len = self.stack.len();
                if len < 2 {
                    return Err(self.rt("stack is empty (internal error)"));
                }
                let fast = match (
                    self.stack[len - 2].as_number(),
                    self.stack[len - 1].as_number(),
                ) {
                    (Some(x), Some(y)) => Some(match op {
                        OpCode::Lt => x < y,
                        OpCode::Le => x <= y,
                        OpCode::Gt => x > y,
                        _ => x >= y,
                    }),
                    _ => None,
                };
                if let Some(r) = fast {
                    self.stack[len - 2] = Value::Bool(r);
                    self.stack.pop();
                } else {
                    let b = self.pop()?;
                    let a = self.pop()?;
                    return Err(self.type_err(format!(
                        "comparison can only be done with Number, found: {} and {}",
                        a.type_name(),
                        b.type_name()
                    )));
                }
            }
            OpCode::AddConst(c) => self.exec_const_op(fi, BinKind::Add, c)?,
            OpCode::SubConst(c) => self.exec_const_op(fi, BinKind::Sub, c)?,
            OpCode::MulConst(c) => self.exec_const_op(fi, BinKind::Mul, c)?,
            OpCode::DivConst(c) => self.exec_const_op(fi, BinKind::Div, c)?,
            OpCode::ModConst(c) => self.exec_const_op(fi, BinKind::Mod, c)?,
            OpCode::LocalConstChain(idx) => {
                let info = *self.frames[fi]
                    .proto
                    .chunk
                    .const_chains
                    .get(idx as usize)
                    .ok_or_else(|| self.rt("invalid const chain metadata (internal error)"))?;
                let base = self.frames[fi].base;
                let mut acc = self.local_get(base, info.slot)?;
                let n = (info.count as usize).min(info.steps.len());
                for step in &info.steps[..n] {
                    let kind = binop_to_kind(step.op)
                        .ok_or_else(|| self.rt("invalid binary op (internal error)"))?;
                    acc = match acc.as_number() {
                        Some(x) => Value::Number(match kind {
                            BinKind::Add => x + step.value,
                            BinKind::Sub => x - step.value,
                            BinKind::Mul => x * step.value,
                            BinKind::Div => x / step.value,
                            BinKind::Mod => mod_numbers(x, step.value),
                            _ => return Err(self.rt("invalid binary op (internal error)")),
                        }),
                        None => self.bin_values(kind, acc, Value::Number(step.value))?,
                    };
                }
                self.stack.push(acc);
            }
            OpCode::LtConst(c) => self.exec_const_op(fi, BinKind::Lt, c)?,
            OpCode::LeConst(c) => self.exec_const_op(fi, BinKind::Le, c)?,
            OpCode::GtConst(c) => self.exec_const_op(fi, BinKind::Gt, c)?,
            OpCode::GeConst(c) => self.exec_const_op(fi, BinKind::Ge, c)?,
            OpCode::EqConst(c) => self.exec_const_op(fi, BinKind::Eq, c)?,
            OpCode::NeConst(c) => self.exec_const_op(fi, BinKind::Ne, c)?,
            OpCode::AddLocal(a, b) => self.exec_local_op(fi, BinKind::Add, a, b)?,
            OpCode::SubLocal(a, b) => self.exec_local_op(fi, BinKind::Sub, a, b)?,
            OpCode::MulLocal(a, b) => self.exec_local_op(fi, BinKind::Mul, a, b)?,
            OpCode::DivLocal(a, b) => self.exec_local_op(fi, BinKind::Div, a, b)?,
            OpCode::ModLocal(a, b) => self.exec_local_op(fi, BinKind::Mod, a, b)?,
            OpCode::LtLocal(a, b) => self.exec_local_op(fi, BinKind::Lt, a, b)?,
            OpCode::LeLocal(a, b) => self.exec_local_op(fi, BinKind::Le, a, b)?,
            OpCode::GtLocal(a, b) => self.exec_local_op(fi, BinKind::Gt, a, b)?,
            OpCode::GeLocal(a, b) => self.exec_local_op(fi, BinKind::Ge, a, b)?,
            OpCode::EqLocal(a, b) => self.exec_local_op(fi, BinKind::Eq, a, b)?,
            OpCode::NeLocal(a, b) => self.exec_local_op(fi, BinKind::Ne, a, b)?,
            OpCode::IncLocal(slot) => self.exec_inc_local(fi, slot, 1.0)?,
            OpCode::DecLocal(slot) => self.exec_inc_local(fi, slot, -1.0)?,
            OpCode::IncLocalJump { slot, target } => {
                self.exec_inc_local(fi, slot, 1.0)?;
                self.branch(fi, ip, target)?;
            }
            OpCode::DecLocalJump { slot, target } => {
                self.exec_inc_local(fi, slot, -1.0)?;
                self.branch(fi, ip, target)?;
            }
            OpCode::LtJumpIfFalse(t)
            | OpCode::LeJumpIfFalse(t)
            | OpCode::GtJumpIfFalse(t)
            | OpCode::GeJumpIfFalse(t)
            | OpCode::EqJumpIfFalse(t)
            | OpCode::NeJumpIfFalse(t) => {
                let kind = match op {
                    OpCode::LtJumpIfFalse(_) => BinKind::Lt,
                    OpCode::LeJumpIfFalse(_) => BinKind::Le,
                    OpCode::GtJumpIfFalse(_) => BinKind::Gt,
                    OpCode::GeJumpIfFalse(_) => BinKind::Ge,
                    OpCode::EqJumpIfFalse(_) => BinKind::Eq,
                    _ => BinKind::Ne,
                };
                let len = self.stack.len();
                if len < 2 {
                    return Err(self.rt("stack is empty (internal error)"));
                }
                let pair = (
                    self.stack[len - 2].as_number(),
                    self.stack[len - 1].as_number(),
                );
                let cond = if let (Some(x), Some(y)) = pair {
                    self.stack.truncate(len - 2);
                    cmp_numbers(kind, x, y)
                } else {
                    let b = self.pop()?;
                    let a = self.pop()?;
                    self.cmp_values(kind, &a, &b)?
                };
                if !cond {
                    self.branch(fi, ip, t)?;
                }
            }
            OpCode::CmpJump(idx) | OpCode::CmpJumpRet(idx) => {
                let info = *self.frames[fi]
                    .proto
                    .chunk
                    .cmp_jumps
                    .get(idx as usize)
                    .ok_or_else(|| self.rt("invalid comparison metadata (internal error)"))?;
                let base = self.frames[fi].base;
                if let Some((slot, tag)) = info.check {
                    let idx = base + slot as usize;
                    let raw = self
                        .stack
                        .get(idx)
                        .ok_or_else(|| self.rt("invalid local slot (internal error)"))?;
                    match raw.view() {
                        View::Cell(c) => {
                            let v = c.borrow();
                            check_type(tag, &v)?;
                        }
                        _ => check_type(tag, raw)?,
                    }
                }
                let kind = match info.op {
                    BinOp::Lt => BinKind::Lt,
                    BinOp::Le => BinKind::Le,
                    BinOp::Gt => BinKind::Gt,
                    BinOp::Ge => BinKind::Ge,
                    BinOp::Eq => BinKind::Eq,
                    BinOp::Ne => BinKind::Ne,
                    _ => return Err(self.rt("invalid comparison op (internal error)")),
                };
                // Numeric fast path for unboxed local numbers (no cell).
                let lhs_num = match info.lhs {
                    CmpOperand::Number(n) => Some(n),
                    CmpOperand::Local(s) => self
                        .stack
                        .get(base + s as usize)
                        .and_then(|v| v.as_number()),
                };
                let rhs_num = match info.rhs {
                    CmpOperand::Number(n) => Some(n),
                    CmpOperand::Local(s) => self
                        .stack
                        .get(base + s as usize)
                        .and_then(|v| v.as_number()),
                };
                let cond = if let (Some(x), Some(y)) = (lhs_num, rhs_num) {
                    cmp_numbers(kind, x, y)
                } else {
                    let lhs = match info.lhs {
                        CmpOperand::Number(n) => Value::Number(n),
                        CmpOperand::Local(s) => self.local_get(base, s)?,
                    };
                    let rhs = match info.rhs {
                        CmpOperand::Number(n) => Value::Number(n),
                        CmpOperand::Local(s) => self.local_get(base, s)?,
                    };
                    self.cmp_values(kind, &lhs, &rhs)?
                };
                if cond {
                    if let Some((slot, tag)) = info.ret {
                        let value = self.local_get(base, slot)?;
                        check_type(tag, &value)?;
                        return self.do_return(value);
                    }
                } else {
                    self.branch(fi, ip, info.target)?;
                }
            }
            OpCode::Jump(target) => {
                self.branch(fi, ip, target)?;
            }
            OpCode::JumpIfFalse(target) => {
                let v = self.pop()?;
                if !v.truthy() {
                    self.branch(fi, ip, target)?;
                }
            }
            OpCode::JumpIfFalseKeep(target) => {
                let truthy = self.peek()?.truthy();
                if !truthy {
                    self.branch(fi, ip, target)?;
                }
            }
            OpCode::JumpIfTrueKeep(target) => {
                let truthy = self.peek()?.truthy();
                if truthy {
                    self.branch(fi, ip, target)?;
                }
            }
            OpCode::JumpIfNotNil(target) => {
                let not_nil = !self.peek()?.is_nil();
                if not_nil {
                    self.branch(fi, ip, target)?;
                }
            }
            OpCode::NewTable => {
                self.stack
                    .push(Value::Table(Rc::new(RefCell::new(Table::new()))));
            }
            OpCode::TableAppend => {
                let value = self.pop()?;
                let Some(top) = self.stack.last() else {
                    return Err(self.rt("expected a table (internal error)"));
                };
                let View::Table(t) = top.view() else {
                    return Err(self.rt("expected a table (internal error)"));
                };
                t.borrow_mut().push(value)?;
            }
            OpCode::TableSetConst(cidx) => {
                let key = Value::String(self.const_string(cidx)?);
                let value = self.pop()?;
                let table = self.pop()?;
                let View::Table(t) = table.view() else {
                    return Err(self.rt("expected a table (internal error)"));
                };
                t.borrow_mut().set(key, value)?;
                self.stack.push(table);
            }
            OpCode::TableSetKey => {
                let value = self.pop()?;
                let key = self.pop()?;
                let table = self.pop()?;
                let View::Table(t) = table.view() else {
                    return Err(self.rt("expected a table (internal error)"));
                };
                t.borrow_mut().set(key, value)?;
                self.stack.push(table);
            }
            OpCode::GetMember(cidx) => {
                let object = self.pop()?;
                // Fast path: open field read on an instance; no handle clones.
                if let View::Instance(inst) = object.view() {
                    if let Some(Constant::String(name_arc)) =
                        self.frames[fi].proto.chunk.constants.get(cidx as usize)
                    {
                        let class_id = inst.class.id;
                        let in_ctx = self
                            .frames
                            .last()
                            .map_or(false, |f| f.class_ctx == Some(class_id));
                        if let Some(MemberSlot::Field { index, is_public, .. }) =
                            resolve_member_cached(&mut self.member_cache, &inst.class, name_arc)
                        {
                            if is_public || in_ctx {
                                let v = inst.fields.borrow()[index].clone();
                                self.stack.push(v);
                                return Ok(Step::Continue);
                            }
                        }
                    }
                }
                let name = self.const_arc(cidx)?;
                self.get_member(object, &name)?;
            }
            OpCode::SetMember(cidx) => {
                let value = self.pop()?;
                // Fast path: open field write on an instance already on the stack.
                if let Some(View::Instance(inst)) = self.stack.last().map(|v| v.view()) {
                    if let Some(Constant::String(name_arc)) =
                        self.frames[fi].proto.chunk.constants.get(cidx as usize)
                    {
                        let class_id = inst.class.id;
                        let in_ctx = self
                            .frames
                            .last()
                            .map_or(false, |f| f.class_ctx == Some(class_id));
                        if let Some(MemberSlot::Field {
                            index,
                            is_public,
                            is_val,
                            type_tag,
                        }) = resolve_member_cached(&mut self.member_cache, &inst.class, name_arc)
                        {
                            if is_public || in_ctx {
                                if is_val {
                                    return Err(LullError::new(
                                        ErrorKind::MutabilityError,
                                        "cannot assign to a constant (val) field",
                                    ));
                                }
                                if let Some(tag) = type_tag.as_ref() {
                                    check_type_ref(tag, &value)?;
                                }
                                inst.fields.borrow_mut()[index] = value;
                                self.stack.pop();
                                return Ok(Step::Continue);
                            }
                        }
                    }
                }
                let name = self.const_arc(cidx)?;
                let object = self.pop()?;
                self.set_member(object, &name, value)?;
            }
            OpCode::SetMemberLocal { slot, name } => {
                let base = self.frames[fi].base;
                let idx = base + slot as usize;
                if idx >= self.stack.len() {
                    return Err(self.rt("invalid local slot (internal error)"));
                }
                // Fast path: open field write on an instance local. Metadata is
                // resolved first so the value can be popped before mutating.
                let mut fast = None;
                if let Some(View::Instance(inst)) = self.stack.get(idx).map(|v| v.view()) {
                    if let Some(Constant::String(name_arc)) =
                        self.frames[fi].proto.chunk.constants.get(name as usize)
                    {
                        let class_id = inst.class.id;
                        let in_ctx = self
                            .frames
                            .last()
                            .map_or(false, |f| f.class_ctx == Some(class_id));
                        if let Some(MemberSlot::Field {
                            index,
                            is_public,
                            is_val,
                            type_tag,
                        }) = resolve_member_cached(&mut self.member_cache, &inst.class, name_arc)
                        {
                            if is_public || in_ctx {
                                fast = Some((index, is_val, type_tag));
                            }
                        }
                    }
                }
                if let Some((index, is_val, type_tag)) = fast {
                    if is_val {
                        return Err(LullError::new(
                            ErrorKind::MutabilityError,
                            "cannot assign to a constant (val) field",
                        ));
                    }
                    if let Some(tag) = type_tag.as_ref() {
                        let value_ref = self.stack.last().ok_or_else(|| self.rt("stack is empty (internal error)"))?;
                        check_type_ref(tag, value_ref)?;
                    }
                    let value = self.pop()?;
                    let inst = match self.stack.get(idx).map(|v| v.view()) {
                        Some(View::Instance(i)) => i,
                        _ => return Err(self.rt("invalid local slot (internal error)")),
                    };
                    inst.fields.borrow_mut()[index] = value;
                    return Ok(Step::Continue);
                }
                let value = self.pop()?;
                let object = self.local_get(base, slot)?;
                let name = self.const_arc(name)?;
                self.set_member(object, &name, value)?;
            }
            OpCode::GetIndex => {
                let key = self.pop()?;
                let object = self.pop()?;
                let v = self.get_index_value(object, key)?;
                self.stack.push(v);
            }
            OpCode::GetIndexLocal(slot) => {
                let base = self.frames[fi].base;
                let key = self.local_get(base, slot)?;
                let object = self.pop()?;
                let v = self.get_index_value(object, key)?;
                self.stack.push(v);
            }
            OpCode::GetIndexJumpIfFalse(target) => {
                let key = self.pop()?;
                let object = self.pop()?;
                let v = self.get_index_value(object, key)?;
                if !v.truthy() {
                    self.branch(fi, ip, target)?;
                }
            }
            OpCode::GetMemberLocal { slot, name } => {
                let base = self.frames[fi].base;
                let idx = base + slot as usize;
                // Fast path: open field read on an instance local; the slot is
                // read in place, so no receiver/class/name handle is cloned.
                if let Some(View::Instance(inst)) = self.stack.get(idx).map(|v| v.view()) {
                    if let Some(Constant::String(name_arc)) =
                        self.frames[fi].proto.chunk.constants.get(name as usize)
                    {
                        let class_id = inst.class.id;
                        let in_ctx = self
                            .frames
                            .last()
                            .map_or(false, |f| f.class_ctx == Some(class_id));
                        if let Some(MemberSlot::Field { index, is_public, .. }) =
                            resolve_member_cached(&mut self.member_cache, &inst.class, name_arc)
                        {
                            if is_public || in_ctx {
                                let v = inst.fields.borrow()[index].clone();
                                self.stack.push(v);
                                return Ok(Step::Continue);
                            }
                        }
                    }
                }
                let name = self.const_arc(name)?;
                let object = self.local_get(base, slot)?;
                self.get_member(object, &name)?;
            }
            OpCode::GetIndexLocals { obj, key } => {
                let base = self.frames[fi].base;
                let oidx = base + obj as usize;
                let kidx = base + key as usize;
                if oidx >= self.stack.len() || kidx >= self.stack.len() {
                    return Err(self.rt("invalid local slot (internal error)"));
                }
                if let Some(View::Table(t)) = self.stack.get(oidx).map(|v| v.view()) {
                    let fast = match self.stack[kidx].view() {
                        View::String(s) => Some(t.borrow().get_str(s.as_str())),
                        _ => array_fast_index(&self.stack[kidx])
                            .map(|i| t.borrow().get_array_index(i)),
                    };
                    if let Some(v) = fast {
                        self.stack.push(v);
                        return Ok(Step::Continue);
                    }
                }
                let object = self.local_get(base, obj)?;
                let keyv = self.local_get(base, key)?;
                let v = self.get_index_value(object, keyv)?;
                self.stack.push(v);
            }
            OpCode::SetIndex => {
                let value = self.pop()?;
                let key = self.pop()?;
                let object = self.pop()?;
                let View::Table(t) = object.view() else {
                    return Err(self.type_err(format!(
                        "index assignment can only be done on a Table, found: {}",
                        object.type_name()
                    )));
                };
                match array_fast_index(&key) {
                    Some(i) => t.borrow_mut().set_array_index(i, value),
                    None => t.borrow_mut().set(key, value)?,
                }
            }
            OpCode::SetIndexLocals { obj, key } => {
                let base = self.frames[fi].base;
                let oidx = base + obj as usize;
                let kidx = base + key as usize;
                if oidx >= self.stack.len() || kidx >= self.stack.len() {
                    return Err(self.rt("invalid local slot (internal error)"));
                }
                let value = self.pop()?;
                if let Some(View::Table(t)) = self.stack.get(oidx).map(|v| v.view()) {
                    if let View::String(s) = self.stack[kidx].view() {
                        t.borrow_mut().set_str(s, value);
                        return Ok(Step::Continue);
                    }
                    if let Some(i) = array_fast_index(&self.stack[kidx]) {
                        t.borrow_mut().set_array_index(i, value);
                        return Ok(Step::Continue);
                    }
                }
                let keyv = self.local_get(base, key)?;
                let object = self.local_get(base, obj)?;
                let View::Table(t) = object.view() else {
                    return Err(self.type_err(format!(
                        "index assignment can only be done on a Table, found: {}",
                        object.type_name()
                    )));
                };
                match array_fast_index(&keyv) {
                    Some(i) => t.borrow_mut().set_array_index(i, value),
                    None => t.borrow_mut().set(keyv, value)?,
                }
            }
            OpCode::InitTemp(info_idx) => {
                let fi = self.cur_frame_idx();
                let ti = self.frames[fi]
                    .proto
                    .temp_infos
                    .get(info_idx as usize)
                    .cloned()
                    .ok_or_else(|| self.rt("invalid temp info (internal error)"))?;
                let slot = ti.slot as usize;
                let st = TempState {
                    read: ti.init_read,
                    write: ti.init_write,
                };
                if let Some(t) = self.frames[fi].temps.get_mut(slot) {
                    *t = st;
                } else {
                    return Err(self.rt("invalid temp slot (internal error)"));
                }
            }
            OpCode::CheckTempMutable(tid) => {
                let (loc, is_val, name) = self.temp_loc(tid)?;
                if is_val {
                    return Err(LullError::new(
                        ErrorKind::MutabilityError,
                        format!("temp '{}' is val and cannot be written", name),
                    ));
                }
                if let TempLoc::Global(gname) = &loc {
                    let env = self.cur_env();
                    let e = env.borrow();
                    if e.global_temps.get(gname).map(|g| g.is_val).unwrap_or(false) {
                        return Err(LullError::new(
                            ErrorKind::MutabilityError,
                            format!("temp '{}' is val and cannot be written", name),
                        ));
                    }
                }
            }
            OpCode::GetTemp(tid) => {
                let (loc, _is_val, name) = self.temp_loc(tid)?;
                let mut st = self.temp_state(&loc)?;
                match st.read {
                    Some(0) => {
                        return Err(LullError::new(
                            ErrorKind::TempExpiredError,
                            format!("temp '{}' read quota exhausted", name),
                        ));
                    }
                    Some(n) => st.read = Some(n - 1),
                    None => {}
                }
                self.set_temp_state(&loc, st)?;
                let v = match &loc {
                    TempLoc::Frame(slot) => {
                        let idx = self.base() + *slot;
                        let raw = self
                            .stack
                            .get(idx)
                            .cloned()
                            .ok_or_else(|| self.rt("invalid temp slot (internal error)"))?;
                        match raw.view() {
                            View::Cell(c) => c.borrow().clone(),
                            _ => raw,
                        }
                    }
                    TempLoc::Global(gname) => {
                        let env = self.cur_env();
                        let e = env.borrow();
                        e.get_slot(gname)
                            .map(|g| g.value.clone())
                            .unwrap_or(Value::Nil)
                    }
                };
                self.stack.push(v);
            }
            OpCode::SetTemp(tid) => {
                let (loc, is_val, name) = self.temp_loc(tid)?;
                if is_val {
                    return Err(LullError::new(
                        ErrorKind::MutabilityError,
                        format!("temp '{}' is val and cannot be written", name),
                    ));
                }
                let value = self.pop()?;
                let mut st = self.temp_state(&loc)?;
                match st.write {
                    Some(0) => {
                        return Err(LullError::new(
                            ErrorKind::TempExpiredError,
                            format!("temp '{}' write quota exhausted", name),
                        ));
                    }
                    Some(n) => st.write = Some(n - 1),
                    None => {}
                }
                self.set_temp_state(&loc, st)?;
                match &loc {
                    TempLoc::Frame(slot) => {
                        let idx = self.base() + *slot;
                        if idx >= self.stack.len() {
                            return Err(self.rt("invalid temp slot (internal error)"));
                        }
                        let cell = self.stack[idx].clone_cell();
                        if let Some(c) = cell {
                            *c.borrow_mut() = value;
                        } else {
                            self.stack[idx] = value;
                        }
                    }
                    TempLoc::Global(gname) => {
                        let env = self.cur_env();
                        let mut e = env.borrow_mut();
                        if let Some(g) = e.get_slot_mut(gname) {
                            g.value = value;
                        } else {
                            return Err(self.rt(format!("undefined: {}", gname)));
                        }
                    }
                }
            }
            OpCode::TempLeft(tid) => {
                let (loc, _is_val, _name) = self.temp_loc(tid)?;
                let st = self.temp_state(&loc)?;
                let mut table = Table::new();
                let read = quota_value(st.read);
                let write = quota_value(st.write);
                let _ = table.set(Value::from_str("read"), read);
                let _ = table.set(Value::from_str("write"), write);
                self.stack
                    .push(Value::Table(Rc::new(RefCell::new(table))));
            }
            OpCode::TempSet(tid) => {
                let (loc, is_val, name) = self.temp_loc(tid)?;
                let w = self.pop()?;
                let r = self.pop()?;
                let new_read = quota_from_value(&r, "temp read quota")?;
                let new_write = quota_from_value(&w, "temp write quota")?;
                if is_val && new_write != Some(0) {
                    return Err(LullError::new(
                        ErrorKind::MutabilityError,
                        format!("temp '{}' is val, so the write quota must be 0", name),
                    ));
                }
                self.set_temp_state(
                    &loc,
                    TempState {
                        read: new_read,
                        write: new_write,
                    },
                )?;
                self.stack.push(Value::Nil);
            }
            OpCode::TempAdd(tid) => {
                let (loc, is_val, name) = self.temp_loc(tid)?;
                let w = self.pop()?;
                let r = self.pop()?;
                let dr = delta_from_value(&r, "temp read quota")?;
                let dw = delta_from_value(&w, "temp write quota")?;
                if is_val {
                    if let Some(d) = dw {
                        if d > 0 {
                            return Err(LullError::new(
                                ErrorKind::MutabilityError,
                                format!("temp '{}' is val, so the write quota cannot be increased", name),
                            ));
                        }
                    }
                }
                let st = self.temp_state(&loc)?;
                let new_st = TempState {
                    read: apply_delta(st.read, dr),
                    write: apply_delta(st.write, dw),
                };
                self.set_temp_state(&loc, new_st)?;
                self.stack.push(Value::Nil);
            }
            OpCode::TempLock(tid) => {
                let (loc, _is_val, _name) = self.temp_loc(tid)?;
                self.set_temp_state(
                    &loc,
                    TempState {
                        read: Some(0),
                        write: Some(0),
                    },
                )?;
                self.stack.push(Value::Nil);
            }
            OpCode::IterNew => {
                let value = self.pop()?;
                let View::Table(t) = value.view() else {
                    return Err(type_error("Table", &value));
                };
                let pairs = t.borrow().snapshot_pairs();
                let mut keys = Vec::with_capacity(pairs.len());
                let mut values = Vec::with_capacity(pairs.len());
                for (k, v) in pairs {
                    keys.push(k);
                    values.push(v);
                }
                self.stack.push(Value::Iter(Rc::new(RefCell::new(PairIter {
                    keys,
                    values,
                    index: 0,
                }))));
            }
            OpCode::IterNext(exit_ip) => {
                let step = {
                    let Some(top) = self.stack.last() else {
                        return Err(self.rt("expected an iterator (internal error)"));
                    };
                    let View::Iter(it) = top.view() else {
                        return Err(self.rt("expected an iterator (internal error)"));
                    };
                    let mut it = it.borrow_mut();
                    if it.index < it.keys.len() {
                        let k = it.keys[it.index].clone();
                        let v = it.values[it.index].clone();
                        it.index += 1;
                        Some((k, v))
                    } else {
                        None
                    }
                };
                match step {
                    Some((k, v)) => {
                        self.stack.push(k);
                        self.stack.push(v);
                    }
                    None => {
                        self.branch(fi, ip, exit_ip)?;
                    }
                }
            }
            OpCode::MakeClosure(cidx) => {
                let proto = match self.cur_const(cidx)? {
                    Constant::Function(p) => p,
                    _ => return Err(self.rt("expected a function constant (internal error)")),
                };
                let fi = self.cur_frame_idx();
                let base = self.frames[fi].base;
                let env = Self::frame_env(&self.frames[fi])
                    .cloned()
                    .ok_or_else(|| self.rt("no frame environment (internal error)"))?;
                let parent_ups = self.frames[fi].closure.as_ref().map(|c| c.upvalues.clone());
                let mut upvalues = Vec::with_capacity(proto.upvalues.len());
                for desc in &proto.upvalues {
                    match desc.source {
                        UpvalueSource::ParentLocal(slot) => {
                            let idx = base + slot as usize;
                            match self.stack.get(idx).and_then(|v| v.clone_cell()) {
                                Some(c) => upvalues.push(c),
                                None => {
                                    return Err(self.rt(
                                        "captured local variable is not a cell (internal error)",
                                    ))
                                }
                            }
                        }
                        UpvalueSource::ParentUpvalue(i) => {
                            let Some(c) = parent_ups.as_ref().and_then(|u| u.get(i as usize))
                            else {
                                return Err(self.rt("invalid upvalue (internal error)"));
                            };
                            upvalues.push(c.clone());
                        }
                    }
                }
                self.stack.push(Value::Closure(Rc::new(Closure {
                    proto: Rc::new((*proto).clone()),
                    upvalues: Rc::from(upvalues),
                    env,
                })));
            }
            OpCode::GetUpvalue(i) => {
                let fi = self.cur_frame_idx();
                let Some(cell) = self.frames[fi]
                    .closure
                    .as_ref()
                    .and_then(|c| c.upvalues.get(i as usize))
                    .cloned()
                else {
                    return Err(self.rt("invalid upvalue (internal error)"));
                };
                let v = cell.borrow().clone();
                self.stack.push(v);
            }
            OpCode::SetUpvalue(i) => {
                let fi = self.cur_frame_idx();
                let desc = self.frames[fi]
                    .proto
                    .upvalues
                    .get(i as usize)
                    .cloned()
                    .ok_or_else(|| self.rt("invalid upvalue (internal error)"))?;
                let Some(cell) = self.frames[fi]
                    .closure
                    .as_ref()
                    .and_then(|c| c.upvalues.get(i as usize))
                    .cloned()
                else {
                    return Err(self.rt("invalid upvalue (internal error)"));
                };
                let value = self.pop()?;
                if desc.is_val {
                    return Err(LullError::new(
                        ErrorKind::MutabilityError,
                        "cannot assign to a constant (val) variable",
                    ));
                }
                if let Some(tag) = desc.type_tag.as_ref() {
                    check_type_ref(tag, &value)?;
                }
                *cell.borrow_mut() = value;
            }
            OpCode::MakeClass(cidx) => {
                let class_def = match self.cur_const(cidx)? {
                    Constant::Class(c) => c,
                    _ => return Err(self.rt("expected a class constant (internal error)")),
                };
                let total = class_def.fields.len() + class_def.methods.len();
                if self.stack.len() < total {
                    return Err(self.rt("stack underflow (class)"));
                }
                let start = self.stack.len() - total;
                let popped = self.stack.split_off(start);
                let mut it = popped.into_iter();
                let mut fields = Vec::with_capacity(class_def.fields.len());
                let mut field_index = FxHashMap::default();
                for (i, fd) in class_def.fields.iter().enumerate() {
                    let Some(v) = it.next() else {
                        return Err(self.rt("missing field initializer (internal error)"));
                    };
                    let Some(cl) = v.clone_closure() else {
                        return Err(self.rt("field initializer must be a closure (internal error)"));
                    };
                    field_index.insert(fd.name.clone(), i);
                    fields.push(FieldDef {
                        name: fd.name.clone(),
                        is_public: fd.is_public,
                        is_val: fd.is_val,
                        type_tag: fd.type_tag.clone(),
                        init: cl,
                    });
                }
                let mut methods = FxHashMap::default();
                for md in &class_def.methods {
                    let Some(v) = it.next() else {
                        return Err(self.rt("missing method closure (internal error)"));
                    };
                    let Some(cl) = v.clone_closure() else {
                        return Err(self.rt("expected a method closure (internal error)"));
                    };
                    methods.insert(
                        md.name.clone(),
                        MethodDef {
                            name: md.name.clone(),
                            is_public: md.is_public,
                            closure: cl,
                        },
                    );
                }
                let id = self.next_class_id;
                self.next_class_id += 1;
                self.stack.push(Value::Class(Rc::new(ClassValue {
                    id,
                    name: class_def.name.clone(),
                    fields,
                    field_index,
                    methods,
                })));
            }
            OpCode::Call(argc) => {
                self.tick(fi, ip)?;
                let argc = argc as usize;
                if self.stack.len() < argc + 1 {
                    return Err(self.rt("stack underflow (call)"));
                }
                // Move the callee out of its stack slot (the slot is truncated
                // on return or overwritten by the receiver): no Rc clone pair.
                let callee_idx = self.stack.len() - argc - 1;
                let callee = std::mem::replace(&mut self.stack[callee_idx], Value::Nil);
                return self.do_call(callee, callee_idx, argc);
            }
            OpCode::CallGlobalArg(idx) => {
                let info = *self.frames[fi]
                    .proto
                    .chunk
                    .call_args
                    .get(idx as usize)
                    .ok_or_else(|| self.rt("invalid call metadata (internal error)"))?;
                // Single warm-cache lookup for the callee. A native builtin hit
                // is called directly without cloning the `Arc<NativeFunction>`.
                enum FastCall {
                    Native(usize),
                    Slot(Value),
                }
                let fast_call = {
                    let frame = &self.frames[fi];
                    match (
                        Self::frame_env(frame),
                        frame.proto.chunk.constants.get(info.name as usize),
                    ) {
                        (Some(env), Some(Constant::String(name))) => {
                            let ci = global_cache_index(env, name);
                            match self.global_cache[ci].as_ref() {
                                Some(e)
                                    if Rc::ptr_eq(&e.env, env) && Arc::ptr_eq(&e.name, name) =>
                                {
                                    match &e.kind {
                                        GlobalCacheKind::Native(_) => Some(FastCall::Native(ci)),
                                        GlobalCacheKind::Slot(slot) => {
                                            if let Some(v) = &e.cached {
                                                Some(FastCall::Slot(v.clone()))
                                            } else {
                                                let ge = env.borrow();
                                                match ge.slots.get(*slot) {
                                                    Some(g) if !g.is_temp => {
                                                        Some(FastCall::Slot(g.value.clone()))
                                                    }
                                                    _ => None,
                                                }
                                            }
                                        }
                                    }
                                }
                                _ => None,
                            }
                        }
                        _ => None,
                    }
                };
                let (callee, native_ci) = match fast_call {
                    Some(FastCall::Native(ci)) => (Value::Nil, Some(ci)),
                    Some(FastCall::Slot(v)) => (v, None),
                    None => (self.get_global_value(fi, info.name)?, None),
                };
                let base = self.frames[fi].base;
                let arg = match info.kind {
                    CallArgKind::Local(slot) => self.local_get(base, slot)?,
                    CallArgKind::LocalConst { slot, op, cidx } => {
                        let x_val = self.local_get(base, slot)?;
                        let y = match self.frames[fi].proto.chunk.constants.get(cidx as usize) {
                            Some(Constant::Number(n)) => *n,
                            _ => return Err(self.rt("invalid constant kind (internal error)")),
                        };
                        let kind = binop_to_kind(op)
                            .ok_or_else(|| self.rt("invalid binary op (internal error)"))?;
                        match x_val.as_number() {
                            Some(x) => Value::Number(match kind {
                                BinKind::Add => x + y,
                                BinKind::Sub => x - y,
                                BinKind::Mul => x * y,
                                BinKind::Div => x / y,
                                BinKind::Mod => mod_numbers(x, y),
                                _ => return Err(self.rt("invalid binary op (internal error)")),
                            }),
                            None => self.bin_values(kind, x_val, Value::Number(y))?,
                        }
                    }
                    CallArgKind::Const(cidx) => {
                        match self.frames[fi].proto.chunk.constants.get(cidx as usize) {
                            Some(Constant::Number(n)) => Value::Number(*n),
                            _ => return Err(self.rt("invalid constant kind (internal error)")),
                        }
                    }
                };
                self.tick(fi, ip)?;
                let callee_idx = self.stack.len();
                self.stack.push(Value::Nil);
                self.stack.push(arg);
                if let Some(ci) = native_ci {
                    self.sync_native_source();
                    let call_base = callee_idx + 1;
                    let result = {
                        let nf = match self.global_cache[ci].as_ref() {
                            Some(e) => match &e.kind {
                                GlobalCacheKind::Native(nf) => nf,
                                _ => return Err(self.rt("stale global cache (internal error)")),
                            },
                            None => return Err(self.rt("stale global cache (internal error)")),
                        };
                        let ctx = &mut self.native_ctx;
                        let args = &self.stack[call_base..];
                        (nf.func)(ctx, args)?
                    };
                    self.stack.truncate(callee_idx);
                    self.stack.push(result);
                    return Ok(Step::Continue);
                }
                if callee.is_closure() {
                    let cl = callee.into_closure().expect("closure checked");
                    self.enter_closure_frame(cl, callee_idx + 1, callee_idx, 1)?;
                    return Ok(Step::Continue);
                }
                return self.do_call(callee, callee_idx, 1);
            }
            OpCode::CallMethod { name, argc } => {
                self.tick(fi, ip)?;
                let argc = argc as usize;
                if self.stack.len() < argc + 1 {
                    return Err(self.rt("stack underflow (call)"));
                }
                let obj_idx = self.stack.len() - argc - 1;
                // Fast path: public instance method call. The receiver stays in
                // its slot and the name is borrowed from the constant table.
                if matches!(self.stack[obj_idx].view(), View::Instance(_)) {
                    let hit = {
                        let frame = &self.frames[fi];
                        let inst = match self.stack[obj_idx].view() {
                            View::Instance(i) => i,
                            _ => unreachable!(),
                        };
                        let mut found = None;
                        if let Some(Constant::String(name_arc)) =
                            frame.proto.chunk.constants.get(name as usize)
                        {
                            let class_id = inst.class.id;
                            let in_ctx = frame.class_ctx == Some(class_id);
                            if let Some(MemberSlot::Method {
                                closure,
                                is_public,
                            }) = resolve_member_cached(
                                &mut self.member_cache,
                                &inst.class,
                                name_arc,
                            )
                            {
                                if is_public || in_ctx {
                                    found = Some((closure, class_id));
                                }
                            }
                        }
                        found
                    };
                    if let Some((closure, class_id)) = hit {
                        let receiver =
                            std::mem::replace(&mut self.stack[obj_idx], Value::Nil);
                        self.enter_method_frame(
                            receiver,
                            closure,
                            class_id,
                            obj_idx,
                            argc,
                        )?;
                        return Ok(Step::Continue);
                    }
                }
                let name = self.const_arc(name)?;
                return self.call_method_fused(obj_idx, argc, &name);
            }
            OpCode::Return => {
                let value = self.pop()?;
                return self.do_return(value);
            }
            OpCode::ReturnTyped(tag) => {
                let value = self.pop()?;
                check_type(tag, &value)?;
                return self.do_return(value);
            }
            OpCode::ReturnNil => {
                return self.do_return(Value::Nil);
            }
            OpCode::LocalReturnTyped { slot, tag } => {
                let base = self.frames[fi].base;
                let value = self.local_get(base, slot)?;
                check_type(tag, &value)?;
                return self.do_return(value);
            }
            OpCode::BinReturnTyped { op, tag } => {
                let b = self.pop()?;
                let a = self.pop()?;
                let kind = binop_to_kind(op)
                    .ok_or_else(|| self.rt("invalid binary op (internal error)"))?;
                let value = match (a.as_number(), b.as_number()) {
                    (Some(x), Some(y)) => Value::Number(match kind {
                        BinKind::Add => x + y,
                        BinKind::Sub => x - y,
                        BinKind::Mul => x * y,
                        BinKind::Div => x / y,
                        BinKind::Mod => mod_numbers(x, y),
                        _ => return Err(self.rt("invalid binary op (internal error)")),
                    }),
                    _ => self.bin_values(kind, a, b)?,
                };
                check_type(tag, &value)?;
                return self.do_return(value);
            }
            OpCode::LoopDelay(slot) => {
                self.tick(fi, ip)?;
                let idx = self.base() + slot as usize;
                let v = self
                    .stack
                    .get(idx)
                    .cloned()
                    .ok_or_else(|| self.rt("invalid loop delay slot (internal error)"))?;
                let Some(n) = v.as_number() else {
                    return Err(type_error("Number", &v));
                };
                if n.is_nan() || n.is_infinite() || n < 0.0 {
                    return Err(LullError::new(
                        ErrorKind::ValueError,
                        format!("loop delay cannot be negative: {}", n),
                    ));
                }
                self.host.sleep_micros(n as u64);
            }
            OpCode::PushTry(target) => {
                let t = self.check_jump(target)?;
                let fi = self.cur_frame_idx();
                let depth = self.handlers.len();
                self.handlers.push(TryFrame {
                    frame_idx: fi,
                    handler_ip: t,
                    stack_top: self.stack.len(),
                    handler_depth: depth,
                });
            }
            OpCode::PopTry => {
                if self.handlers.pop().is_none() {
                    return Err(self.rt("PopTry: no active try (internal error)"));
                }
            }
            OpCode::Import => {
                let path = self.pop()?;
                return self.do_import(path);
            }
            OpCode::CheckType(tag) => {
                let v = self.peek()?;
                check_type(tag, v)?;
            }
            OpCode::CheckTypeNamed(cidx) => {
                let name = self.const_arc(cidx)?;
                let v = self.peek()?;
                check_named_type(&name, v)?;
            }
            OpCode::Throw => {
                let v = self.pop()?;
                return Err(error_from_caught_value(&v));
            }
            OpCode::ThrowVal => {
                return Err(LullError::new(
                    ErrorKind::MutabilityError,
                    "cannot assign to a constant (val) variable",
                ));
            }
            OpCode::CheckLocalType { slot, tag } => {
                let idx = self.frames[fi].base + slot as usize;
                let raw = self
                    .stack
                    .get(idx)
                    .ok_or_else(|| self.rt("invalid local slot (internal error)"))?;
                match raw.view() {
                    View::Cell(c) => {
                        let v = c.borrow();
                        check_type(tag, &v)?;
                    }
                    _ => check_type(tag, raw)?,
                }
            }
        }
        Ok(Step::Continue)
    }

    /// Pops the current frame and leaves `value` at its `ret_base`.
    #[inline(always)]
    fn do_return(&mut self, value: Value) -> Result<Step, LullError> {
        let frame = self.frames.pop().ok_or_else(|| self.rt("no frame"))?;
        self.stack.truncate(frame.ret_base);
        while self
            .handlers
            .last()
            .map_or(false, |h| h.frame_idx >= self.frames.len())
        {
            self.handlers.pop();
        }
        // The result lands at the callee slot. If the nested `run_until`
        // reached its target, it takes this value back and returns it to the caller.
        self.stack.push(value);
        Ok(Step::Return)
    }

    // ------------------------------------------------------------------
    // Call / class / member / import
    // ------------------------------------------------------------------

    /// Calls `callee` whose slot is `callee_idx`; the `argc` arguments follow it
    /// on the stack (no `Vec` allocation).
    fn do_call(&mut self, callee: Value, callee_idx: usize, argc: usize) -> Result<Step, LullError> {
        let base = callee_idx + 1;
        if callee.is_closure() {
            let cl = callee.into_closure().expect("closure checked");
            self.enter_closure_frame(cl, base, callee_idx, argc)?;
            return Ok(Step::Continue);
        }
        match callee.view() {
            View::Native(nf) => {
                self.sync_native_source();
                let result = {
                    let ctx = &mut self.native_ctx;
                    let args = &self.stack[base..];
                    (nf.func)(ctx, args)?
                };
                self.stack.truncate(callee_idx);
                self.stack.push(result);
                Ok(Step::Continue)
            }
            View::BoundNative(bn) => {
                self.sync_native_source();
                let result = {
                    let ctx = &mut self.native_ctx;
                    let args = &self.stack[base..];
                    stdlib::call_method(ctx, &bn.receiver, bn.method, args)?
                };
                self.stack.truncate(callee_idx);
                self.stack.push(result);
                Ok(Step::Continue)
            }
            View::BoundMethod(bm) => {
                let receiver = Value::Instance(bm.receiver.clone());
                let closure = bm.closure.clone();
                let class_id = bm.class_id;
                self.enter_method_frame(receiver, closure, class_id, callee_idx, argc)?;
                Ok(Step::Continue)
            }
            View::Class(_) => {
                let class = callee.clone_class().unwrap_or_else(|| unreachable!());
                self.construct_instance(&class, callee_idx, argc)
            }
            _ => Err(self.type_err(format!(
                "not callable: {}",
                callee.type_name()
            ))),
        }
    }

    /// Pushes a call frame for a closure. Arguments must already sit at
    /// `stack[base..base + argc]`; `ret_base` is the slot the result lands in.
    #[inline(always)]
    fn enter_closure_frame(
        &mut self,
        cl: Rc<Closure>,
        base: usize,
        ret_base: usize,
        argc: usize,
    ) -> Result<(), LullError> {
        let proto = &cl.proto;
        if argc < proto.min_arity as usize || argc > proto.arity as usize {
            return Err(self.arity_runtime_error(&proto.name, proto, argc));
        }
        // Fill `nil` for missing optional parameters (the default
        // value prologue reads these slots). Body locals, however, are pushed onto the
        // operand stack when their declarations are compiled; they are not pre-filled here.
        while self.stack.len() - base < proto.arity as usize {
            self.stack.push(Value::Nil);
        }
        let temps = init_temps(proto);
        let proto_rc = cl.proto.clone();
        self.frames.push(CallFrame {
            proto: proto_rc,
            ip: 0,
            base,
            ret_base,
            temps,
            closure: Some(cl),
            env: None,
            class_ctx: None,
        });
        Ok(())
    }

    /// Pushes a method call frame. The receiver replaces the callee at
    /// `callee_idx` (slot 0 = `self`); arguments follow it on the stack.
    fn enter_method_frame(
        &mut self,
        receiver: Value,
        closure: Rc<Closure>,
        class_id: u64,
        callee_idx: usize,
        argc: usize,
    ) -> Result<(), LullError> {
        let proto = &closure.proto;
        if argc < proto.min_arity as usize || argc > proto.arity as usize {
            return Err(self.arity_runtime_error(&proto.name, proto, argc));
        }
        // Slot 0: `self` replaces the callee handle.
        self.stack[callee_idx] = receiver;
        while self.stack.len() - callee_idx < 1 + proto.arity as usize {
            self.stack.push(Value::Nil);
        }
        let temps = init_temps(proto);
        let proto_rc = closure.proto.clone();
        self.frames.push(CallFrame {
            proto: proto_rc,
            ip: 0,
            base: callee_idx,
            ret_base: callee_idx,
            temps,
            closure: Some(closure),
            env: None,
            class_ctx: Some(class_id),
        });
        Ok(())
    }

    fn arity_runtime_error(&self, name: &str, proto: &FunctionProto, got: usize) -> LullError {
        let msg = if proto.min_arity == proto.arity {
            format!(
                "'{}' function expects exactly {} argument(s), got: {}",
                name, proto.arity, got
            )
        } else {
            format!(
                "'{}' function expects {}..{} argument(s), got: {}",
                name, proto.min_arity, proto.arity, got
            )
        };
        LullError::new(ErrorKind::RuntimeError, msg)
    }

    /// Runs a zero-argument field initializer closure blocking.
    /// `Ok(None)` => the error was unwound to an outer `try` handler (control returns to the caller).
    fn call_ctor_closure(
        &mut self,
        closure: Rc<Closure>,
        receiver: &Rc<Instance>,
        class_id: u64,
    ) -> Result<Option<Value>, LullError> {
        let proto = closure.proto.clone();
        let base = self.stack.len();
        self.stack.push(Value::Instance(receiver.clone()));
        while self.stack.len() - base < 1 + proto.arity as usize {
            self.stack.push(Value::Nil);
        }
        let temps = init_temps(&proto);
        let target = self.frames.len();
        self.frames.push(CallFrame {
            proto,
            ip: 0,
            base,
            ret_base: base,
            temps,
            closure: Some(closure),
            env: None,
            class_ctx: Some(class_id),
        });
        match self.run_until(target)? {
            RunOutcome::Returned(v) => Ok(Some(v)),
            RunOutcome::Unwound => Ok(None),
        }
    }

    /// Builds an instance at `stack[callee_idx]` (the class value), with `argc`
    /// arguments already following it for `init`.
    fn construct_instance(
        &mut self,
        class: &Rc<ClassValue>,
        callee_idx: usize,
        argc: usize,
    ) -> Result<Step, LullError> {
        let instance = Rc::new(Instance {
            class: class.clone(),
            fields: RefCell::new(vec![Value::Nil; class.fields.len()]),
        });
        // 1) Run field initializers in order.
        for (slot, fd) in class.fields.iter().enumerate() {
            let v = match trivial_init_value(&fd.init.proto) {
                Some(v) => v,
                None => {
                    let init = fd.init.clone();
                    let Some(v) = self.call_ctor_closure(init, &instance, class.id)? else {
                        return Ok(Step::Continue);
                    };
                    v
                }
            };
            instance.fields.borrow_mut()[slot] = v;
        }
        // 2) Call init if present. The receiver replaces the class handle so the
        // arguments above it form the method call layout.
        if let Some(md) = class.methods.get("init") {
            let target = self.frames.len();
            let closure = md.closure.clone();
            self.enter_method_frame(
                Value::Instance(instance.clone()),
                closure,
                class.id,
                callee_idx,
                argc,
            )?;
            match self.run_until(target)? {
                RunOutcome::Returned(_) => {}
                RunOutcome::Unwound => return Ok(Step::Continue),
            }
            self.stack.truncate(callee_idx);
            self.stack.push(Value::Instance(instance));
        } else if argc != 0 {
            return Err(self.rt(format!(
                "'{}' class does not accept {} argument(s) (no init)",
                class.name, argc
            )));
        } else {
            self.stack.truncate(callee_idx);
            self.stack.push(Value::Instance(instance));
        }
        Ok(Step::Continue)
    }

    fn in_class_ctx(&self, class_id: u64) -> bool {
        self.frames
            .last()
            .map(|f| f.class_ctx == Some(class_id))
            .unwrap_or(false)
    }

    /// Fused `object.name(args...)`. The receiver sits at `stack[obj_idx]` and
    /// the `argc` arguments directly follow it. Instance method calls push a
    /// frame straight away (no `BoundMethod` allocation); everything else
    /// resolves the member and calls it through `do_call`.
    fn call_method_fused(
        &mut self,
        obj_idx: usize,
        argc: usize,
        name: &Arc<str>,
    ) -> Result<Step, LullError> {
        // Move the receiver out of its slot (it is truncated or overwritten below).
        let object = std::mem::replace(&mut self.stack[obj_idx], Value::Nil);
        match object.view() {
            View::Instance(inst) => {
                let class_id = inst.class.id;
                let Some(slot) = resolve_member_cached(&mut self.member_cache, &inst.class, name)
                else {
                    return Err(self.rt(format!(
                        "{} has no member '{}'",
                        inst.class.name, name
                    )));
                };
                match slot {
                    MemberSlot::Field {
                        index,
                        is_public,
                        ..
                    } => {
                        if !is_public && !self.in_class_ctx(class_id) {
                            return Err(LullError::new(
                                ErrorKind::AccessError,
                                format!("access to private field: {}", name),
                            ));
                        }
                        let v = inst.fields.borrow()[index].clone();
                        self.stack[obj_idx] = v.clone();
                        self.do_call(v, obj_idx, argc)
                    }
                    MemberSlot::Method {
                        closure,
                        is_public,
                    } => {
                        if !is_public && !self.in_class_ctx(class_id) {
                            return Err(LullError::new(
                                ErrorKind::AccessError,
                                format!("access to private method: {}", name),
                            ));
                        }
                        let receiver =
                            Value::Instance(object.clone_instance().expect("instance view checked"));
                        self.enter_method_frame(receiver, closure, class_id, obj_idx, argc)?;
                        Ok(Step::Continue)
                    }
                }
            }
            View::Table(t) => {
                if !t.borrow().is_builtin_module() {
                    if let Some(kind) = stdlib::builtin_method_kind(&object, name) {
                        self.sync_native_source();
                        let result = {
                            let ctx = &mut self.native_ctx;
                            let args = &self.stack[obj_idx + 1..];
                            stdlib::call_method(ctx, &object, kind, args)?
                        };
                        self.stack.truncate(obj_idx);
                        self.stack.push(result);
                        return Ok(Step::Continue);
                    }
                }
                let v = t.borrow().get(&Value::String(Rc::from(&**name)))?;
                self.stack[obj_idx] = v.clone();
                self.do_call(v, obj_idx, argc)
            }
            View::String(_) | View::Number(_) | View::Channel(_) | View::Thread(_) => {
                if let Some(kind) = stdlib::builtin_method_kind(&object, name) {
                    self.sync_native_source();
                    let result = {
                        let ctx = &mut self.native_ctx;
                        let args = &self.stack[obj_idx + 1..];
                        stdlib::call_method(ctx, &object, kind, args)?
                    };
                    self.stack.truncate(obj_idx);
                    self.stack.push(result);
                    return Ok(Step::Continue);
                }
                Err(self.type_err(format!(
                    "{} has no member '{}'",
                    object.type_name(),
                    name
                )))
            }
            _ => Err(self.type_err(format!(
                "member access is not allowed on {}",
                object.type_name()
            ))),
        }
    }

    fn get_member(&mut self, object: Value, name: &Arc<str>) -> Result<(), LullError> {
        match object.view() {
            View::Table(t) => {
                if !t.borrow().is_builtin_module() {
                    if let Some(bound) = stdlib::builtin_member(&object, name) {
                        self.stack.push(bound);
                        return Ok(());
                    }
                }
                let v = t.borrow().get(&Value::String(Rc::from(&**name)))?;
                self.stack.push(v);
                Ok(())
            }
            View::String(_) | View::Number(_) | View::Channel(_) | View::Thread(_) => {
                if let Some(bound) = stdlib::builtin_member(&object, name) {
                    self.stack.push(bound);
                    Ok(())
                } else {
                    Err(self.type_err(format!(
                        "{} has no member '{}'",
                        object.type_name(),
                        name
                    )))
                }
            }
            View::Instance(inst) => {
                let class_id = inst.class.id;
                let Some(slot) = resolve_member_cached(&mut self.member_cache, &inst.class, name)
                else {
                    return Err(self.rt(format!(
                        "{} has no member '{}'",
                        inst.class.name, name
                    )));
                };
                match slot {
                    MemberSlot::Field {
                        index, is_public, ..
                    } => {
                        if !is_public && !self.in_class_ctx(class_id) {
                            return Err(LullError::new(
                                ErrorKind::AccessError,
                                format!("access to private field: {}", name),
                            ));
                        }
                        let v = inst.fields.borrow()[index].clone();
                        self.stack.push(v);
                        Ok(())
                    }
                    MemberSlot::Method {
                        closure,
                        is_public,
                    } => {
                        if !is_public && !self.in_class_ctx(class_id) {
                            return Err(LullError::new(
                                ErrorKind::AccessError,
                                format!("access to private method: {}", name),
                            ));
                        }
                        self.stack.push(Value::BoundMethod(Rc::new(BoundMethod {
                            receiver: object.clone_instance().unwrap_or_else(|| unreachable!()),
                            closure,
                            class_id,
                        })));
                        Ok(())
                    }
                }
            }
            _ => Err(self.type_err(format!(
                "member access is not allowed on {}",
                object.type_name()
            ))),
        }
    }

    fn set_member(&mut self, object: Value, name: &Arc<str>, value: Value) -> Result<(), LullError> {
        match object.view() {
            View::Table(t) => {
                t.borrow_mut().set(Value::String(Rc::from(&**name)), value)?;
                Ok(())
            }
            View::Instance(inst) => {
                let class_id = inst.class.id;
                let Some(slot) = resolve_member_cached(&mut self.member_cache, &inst.class, name)
                else {
                    return Err(self.rt(format!(
                        "{} has no field '{}'",
                        inst.class.name, name
                    )));
                };
                let MemberSlot::Field {
                    index,
                    is_public,
                    is_val,
                    type_tag,
                } = slot
                else {
                    return Err(self.rt(format!(
                        "{} has no field '{}'",
                        inst.class.name, name
                    )));
                };
                if !is_public && !self.in_class_ctx(class_id) {
                    return Err(LullError::new(
                        ErrorKind::AccessError,
                        format!("access to private field: {}", name),
                    ));
                }
                if is_val {
                    return Err(LullError::new(
                        ErrorKind::MutabilityError,
                        "cannot assign to a constant (val) field",
                    ));
                }
                if let Some(tag) = type_tag.as_ref() {
                    check_type_ref(tag, &value)?;
                }
                inst.fields.borrow_mut()[index] = value;
                Ok(())
            }
            _ => Err(self.type_err(format!(
                "cannot assign a member on {}",
                object.type_name()
            ))),
        }
    }

    fn do_import(&mut self, path: Value) -> Result<Step, LullError> {
        let View::String(raw) = path.view() else {
            return Err(type_error("String", &path));
        };
        // Virtual built-in modules (`import("json")`, `import("fs")`) bypass
        // host module resolution and are cached per VM like normal modules.
        if raw.as_str() == "json" || raw.as_str() == "fs" {
            let key = format!("<builtin:{}>", raw.as_str());
            if let Some(ModuleState::Loaded(v)) = self.modules.get(&key) {
                let v = v.clone();
                self.stack.push(v);
                return Ok(Step::Continue);
            }
            let module = stdlib::builtin_module(raw.as_str()).expect("builtin module");
            self.modules
                .insert(key, ModuleState::Loaded(module.clone()));
            self.stack.push(module);
            return Ok(Step::Continue);
        }
        let mut target = raw.as_str().to_string();
        if !target.ends_with(".lull") {
            target.push_str(".lull");
        }
        let source_name = self
            .frames
            .last()
            .map(|f| f.proto.source_name.to_string())
            .unwrap_or_else(|| "<main>".to_string());
        let resolved = self
            .host
            .resolve_module(Some(&source_name), &target)
            .map_err(|e| {
                LullError::new(
                    ErrorKind::ImportError,
                    format!("could not resolve module '{}': {}", target, e),
                )
            })?;
        if let Some(state) = self.modules.get(&resolved) {
            match state {
                ModuleState::Loaded(v) => {
                    let v = v.clone();
                    self.stack.push(v);
                    return Ok(Step::Continue);
                }
                ModuleState::Loading => {
                    return Err(LullError::new(
                        ErrorKind::ImportError,
                        format!("cyclic import detected: {}", resolved),
                    ));
                }
            }
        }
        let source = self.host.load_module(&resolved).map_err(|e| {
            LullError::new(
                ErrorKind::ImportError,
                format!("could not load module '{}': {}", resolved, e),
            )
        })?;
        let program = crate::engine::parse_program(&source, &resolved)?;
        let proto = crate::compiler::compile(&program, &resolved)?;
        let proto: Rc<FunctionProto> = Rc::new((*proto).clone());
        self.modules.insert(resolved.clone(), ModuleState::Loading);

        let env = Rc::new(RefCell::new(GlobalEnv::new()));
        let temps = init_temps(&proto);
        let base = self.stack.len();
        let target_depth = self.frames.len();
        self.frames.push(CallFrame {
            proto: proto.clone(),
            ip: 0,
            base,
            ret_base: base,
            temps,
            closure: None,
            env: Some(env.clone()),
            class_ctx: None,
        });
        let outcome = self.run_until(target_depth);
        let returned = match outcome {
            Ok(RunOutcome::Returned(v)) => Some(v),
            Ok(RunOutcome::Unwound) => {
                self.modules.remove(&resolved);
                return Ok(Step::Continue);
            }
            Err(e) => {
                self.modules.remove(&resolved);
                return Err(e);
            }
        };
        let module_value = if proto.has_explicit_return {
            returned.unwrap_or(Value::Nil)
        } else {
            let mut table = Table::new();
            {
                let e = env.borrow();
                for name in &proto.exports {
                    let key: Rc<str> = Rc::from(&**name);
                    if let Some(slot) = e.get_slot(&key) {
                        let _ = table.set(
                            Value::String(Rc::from(&**name)),
                            slot.value.clone(),
                        );
                    }
                }
            }
            Value::Table(Rc::new(RefCell::new(table)))
        };
        self.modules
            .insert(resolved, ModuleState::Loaded(module_value.clone()));
        self.stack.push(module_value);
        Ok(Step::Continue)
    }

}

enum TempLoc {
    Frame(usize),
    Global(Rc<str>),
}

/// Fast path for `.(expr)` with a non-negative finite integer Number key.
/// Returns `None` for any other key so the general `Table` classifier runs.
fn array_fast_index(key: &Value) -> Option<usize> {
    let n = key.as_number()?;
    if n.is_finite() && n >= 0.0 && n <= u32::MAX as f64 && n.fract() == 0.0 {
        Some(n as usize)
    } else {
        None
    }
}

/// Resolves `name` on `class` through the direct-mapped member cache.
/// Returns `None` when the class has neither a field nor a method of that name.
/// Kept as a free function so callers can pass `self.member_cache` directly
/// while borrowing the receiver/name from another part of the VM.
fn resolve_member_cached(
    cache: &mut [Option<MemberCacheEntry>; MEMBER_CACHE_LEN],
    class: &Rc<ClassValue>,
    name: &Arc<str>,
) -> Option<MemberSlot> {
    let idx = member_cache_index(class.id, name);
    if let Some(e) = &cache[idx] {
        if e.class_id == class.id && Arc::ptr_eq(&e.name, name) {
            return Some(e.slot.clone());
        }
    }
    let slot = if let Some(&fi) = class.field_index.get(&**name) {
        let fd = &class.fields[fi];
        MemberSlot::Field {
            index: fi,
            is_public: fd.is_public,
            is_val: fd.is_val,
            type_tag: fd.type_tag.clone(),
        }
    } else if let Some(md) = class.methods.get(&**name) {
        MemberSlot::Method {
            closure: md.closure.clone(),
            is_public: md.is_public,
        }
    } else {
        return None;
    };
    cache[idx] = Some(MemberCacheEntry {
        class_id: class.id,
        name: name.clone(),
        slot: slot.clone(),
    });
    Some(slot)
}

/// Evaluates a constant-only field initializer without pushing a frame.
/// Returns `None` for initializers that need normal execution (including
/// literals that would fail their type check, so error positions stay exact).
fn trivial_init_value(proto: &FunctionProto) -> Option<Value> {
    let code = &proto.chunk.code;
    let (value, next) = match code.first()? {
        OpCode::Const(idx) => match proto.chunk.constants.get(*idx as usize)? {
            Constant::Number(n) => (Value::Number(*n), 1),
            _ => return None,
        },
        OpCode::Nil => (Value::Nil, 1),
        OpCode::True => (Value::True, 1),
        OpCode::False => (Value::False, 1),
        _ => return None,
    };
    match code.get(next)? {
        OpCode::Return => Some(value),
        OpCode::ReturnTyped(tag) => {
            if value.matches_type(*tag) {
                Some(value)
            } else {
                None
            }
        }
        OpCode::CheckType(tag) => {
            if value.matches_type(*tag) && matches!(code.get(next + 1), Some(OpCode::Return)) {
                Some(value)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn init_temps(proto: &FunctionProto) -> Vec<TempState> {
    // Functions without `temp` variables pay no allocation at all on every call.
    if proto.temp_infos.is_empty() {
        return Vec::new();
    }
    let mut temps = vec![
        TempState {
            read: None,
            write: None,
        };
        proto.local_count as usize
    ];
    for ti in &proto.temp_infos {
        if let Some(t) = temps.get_mut(ti.slot as usize) {
            t.read = ti.init_read;
            t.write = ti.init_write;
        }
    }
    temps
}

fn check_type(tag: TypeTag, value: &Value) -> Result<(), LullError> {
    if value.matches_type(tag) {
        return Ok(());
    }
    Err(LullError::new(
        ErrorKind::TypeError,
        format!(
            "type mismatch: expected {}, found: {}",
            tag.as_str(),
            value.type_name()
        ),
    ))
}

/// Type check for a source annotation: built-in tag or a user-defined class name.
fn check_type_ref(tag: &TypeRef, value: &Value) -> Result<(), LullError> {
    match tag {
        TypeRef::Builtin(t) => check_type(*t, value),
        TypeRef::Named(name) => check_named_type(name, value),
    }
}

/// A named annotation accepts instances whose runtime class name matches.
fn check_named_type(name: &str, value: &Value) -> Result<(), LullError> {
    if let View::Instance(inst) = value.view() {
        if inst.class.name.as_ref() == name {
            return Ok(());
        }
        return Err(LullError::new(
            ErrorKind::TypeError,
            format!(
                "type mismatch: expected {}, found: {}",
                name, inst.class.name
            ),
        ));
    }
    Err(LullError::new(
        ErrorKind::TypeError,
        format!(
            "type mismatch: expected {}, found: {}",
            name,
            value.type_name()
        ),
    ))
}

/// Process-wide VM/thread counter mixed into the initial PRNG seed.
static RNG_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Builds the error table exposed to `catch e` and `thread.error()`.
pub(crate) fn error_table_value(err: &LullError) -> Value {
    let mut table = Table::new();
    let _ = table.set(
        Value::from_str("kind"),
        Value::from_str(err.kind.as_str()),
    );
    let _ = table.set(
        Value::from_str("message"),
        Value::from_string(err.message.clone()),
    );
    let line_value = match err.line {
        Some(line) => Value::Number(line as f64),
        None => Value::Nil,
    };
    let _ = table.set(Value::from_str("line"), line_value);
    let file_value = match &err.file {
        Some(file) => Value::from_string(file.clone()),
        None => Value::Nil,
    };
    let _ = table.set(Value::from_str("file"), file_value);
    let trace_value = match &err.trace {
        Some(trace) => Value::from_string(trace.clone()),
        None => Value::Nil,
    };
    let _ = table.set(Value::from_str("trace"), trace_value);
    Value::Table(Rc::new(RefCell::new(table)))
}

/// Rebuilds a `LullError` from a caught error table (`throw` rethrow path).
fn error_from_caught_value(v: &Value) -> LullError {
    let View::Table(t) = v.view() else {
        return LullError::new(
            ErrorKind::RuntimeError,
            format!("throw expects an error table, found: {}", v.type_name()),
        );
    };
    let t = t.borrow();
    let kind_name = match t.get_str("kind").view() {
        View::String(s) => s.as_str().to_string(),
        _ => String::new(),
    };
    let kind = if kind_name.is_empty() {
        ErrorKind::RuntimeError
    } else {
        ErrorKind::from_name(&kind_name)
    };
    let message = match t.get_str("message").view() {
        View::String(s) => s.as_str().to_string(),
        _ => String::new(),
    };
    let mut e = LullError::new(kind, message);
    if let View::Number(n) = t.get_str("line").view() {
        if n.is_finite() && n >= 0.0 {
            e.line = Some(n as u32);
        }
    }
    if let View::String(s) = t.get_str("file").view() {
        if !s.is_empty() {
            e.file = Some(s.as_str().to_string());
        }
    }
    if let View::String(s) = t.get_str("trace").view() {
        if !s.is_empty() {
            e.trace = Some(s.as_str().to_string());
        }
    }
    e
}

fn quota_value(q: Option<u32>) -> Value {
    match q {
        Some(n) => Value::Number(n as f64),
        None => Value::Nil,
    }
}

fn quota_from_value(v: &Value, what: &str) -> Result<Option<u32>, LullError> {
    match v.view() {
        View::Nil => Ok(None),
        View::Number(n) => {
            if !n.is_finite() || n < 0.0 || n.fract() != 0.0 || n > u32::MAX as f64 {
                Err(LullError::new(
                    ErrorKind::ValueError,
                    format!("{} must be a non-negative integer or nil", what),
                ))
            } else {
                Ok(Some(n as u32))
            }
        }
        _ => Err(LullError::new(
            ErrorKind::TypeError,
            format!(
                "{} must be Number or nil, found: {}",
                what,
                v.type_name()
            ),
        )),
    }
}

fn delta_from_value(v: &Value, what: &str) -> Result<Option<i64>, LullError> {
    match v.view() {
        View::Nil => Ok(None),
        View::Number(n) => {
            if !n.is_finite() || n.fract() != 0.0 || n.abs() > 1e15 {
                Err(LullError::new(
                    ErrorKind::ValueError,
                    format!("{} must be an integer or nil", what),
                ))
            } else {
                Ok(Some(n as i64))
            }
        }
        _ => Err(LullError::new(
            ErrorKind::TypeError,
            format!(
                "{} must be Number or nil, found: {}",
                what,
                v.type_name()
            ),
        )),
    }
}

fn apply_delta(cur: Option<u32>, delta: Option<i64>) -> Option<u32> {
    match (cur, delta) {
        (None, _) => None,
        (Some(c), None) => Some(c),
        (Some(c), Some(d)) => {
            let sum = c as i64 + d;
            if sum < 0 {
                Some(0)
            } else if sum > u32::MAX as i64 {
                Some(u32::MAX)
            } else {
                Some(sum as u32)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::mod_numbers;

    fn assert_same_bits(a: f64, b: f64, label: &str) {
        let got = mod_numbers(a, b);
        let want = a % b;
        assert_eq!(
            got.to_bits(),
            want.to_bits(),
            "{}: mod_numbers({}, {}) = {:?}, f64 `%` = {:?}",
            label,
            a,
            b,
            got,
            want
        );
    }

    #[test]
    fn mod_numbers_integer_fast_path_matches_truncation() {
        // Exact integer results, including negatives and zero remainders.
        assert_eq!(mod_numbers(-7.0, 3.0), -1.0);
        assert_eq!(mod_numbers(7.0, -3.0), 1.0);
        assert_eq!(mod_numbers(-7.0, -3.0), -1.0);
        assert_eq!(mod_numbers(7.0, 3.0), 1.0);
        assert_eq!(mod_numbers(5.5, 2.0), 1.5);
        assert_eq!(mod_numbers(-5.5, 2.0), -1.5);
        assert_eq!(mod_numbers(5.5, 2.5), 0.5);
        assert_eq!(mod_numbers(-1.0, 2.0), -1.0);
        assert_eq!(mod_numbers(-10.0, 5.0), 0.0);
    }

    #[test]
    fn mod_numbers_zero_remainder_keeps_dividend_sign() {
        // `-6 % 3` is `-0.0` in IEEE remainder; the integer path must not
        // turn it into `+0.0`.
        let neg = mod_numbers(-6.0, 3.0);
        let pos = mod_numbers(6.0, 3.0);
        assert!(neg.is_sign_negative() && neg == 0.0);
        assert!(pos.is_sign_positive() && pos == 0.0);
        assert_same_bits(-6.0, 3.0, "negative multiple");
        assert_same_bits(-0.0, 3.0, "negative zero dividend");
        assert_same_bits(-12.0, -4.0, "double negative multiple");
    }

    #[test]
    fn mod_numbers_zero_nan_and_infinity_fall_back() {
        assert!(mod_numbers(7.0, 0.0).is_nan());
        assert!(mod_numbers(0.0, 0.0).is_nan());
        assert!(mod_numbers(7.0, -0.0).is_nan());
        assert!(mod_numbers(7.0, f64::INFINITY).eq(&7.0));
        assert!(mod_numbers(-7.0, f64::INFINITY).eq(&-7.0));
        assert!(mod_numbers(f64::INFINITY, 2.0).is_nan());
        assert!(mod_numbers(2.0, f64::INFINITY).eq(&2.0));
        assert!(mod_numbers(-2.0, f64::INFINITY).eq(&-2.0));
        assert!(mod_numbers(f64::INFINITY, f64::INFINITY).is_nan());
        assert!(mod_numbers(f64::NAN, 2.0).is_nan());
        assert!(mod_numbers(2.0, f64::NAN).is_nan());
        assert!(mod_numbers(-0.0, 2.0).is_sign_negative());
    }

    #[test]
    fn mod_numbers_large_magnitude_falls_back_to_hardware() {
        let limit = (1i64 << 52) as f64;
        // Just inside the integer fast path.
        assert_eq!(mod_numbers(limit - 1.0, 7.0), (limit - 1.0) % 7.0);
        assert_eq!(mod_numbers(-limit + 1.0, 7.0), (-limit + 1.0) % 7.0);
        // At and beyond 2^52 the i64 cast would still be exact at 2^52 but
        // the contract excludes it; both paths agree with hardware anyway.
        assert_same_bits(limit, 7.0, "2^52 dividend");
        assert_same_bits(-limit, 7.0, "-2^52 dividend");
        assert_same_bits(limit, limit, "equal 2^52 operands");
        assert_same_bits(limit + 2.0, 3.0, "2^52 + 2 dividend");
        assert_same_bits(2f64.powi(53), 7.0, "2^53 dividend");
        assert_same_bits(1e300, 3.0, "huge dividend");
        assert_same_bits(1e300, 1e-300, "huge by tiny divisor");
        assert_same_bits(-1e300, 7.0, "huge negative dividend");
        // Divisor out of range forces the fallback even for a small dividend.
        assert_same_bits(7.0, limit, "2^52 divisor");
        assert_same_bits(-7.0, 2f64.powi(53), "2^53 divisor");
    }
}
