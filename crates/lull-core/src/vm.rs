//! `lull` stack-based bytecode virtual machine (Phase 3).
//!
//! There is no global lock; all state belongs to a single thread (`Rc<RefCell<...>>`).
//! External I/O goes only through `Host`. For `task` threads, an isolated VM
//! is created with `new_thread`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::ast::TypeTag;
use crate::bytecode::*;
use crate::error::{ErrorKind, LullError};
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
    pub proto: Arc<FunctionProto>,
    pub ip: usize,
    /// Stack index of local slot 0 (parameters start here; for methods slot 0 is `self`).
    pub base: usize,
    /// Stack length to truncate to before pushing the return value (the callee slot).
    pub ret_base: usize,
    pub temps: Vec<TempState>,
    /// Global environment the frame belongs to (module/closure environment).
    pub env: Rc<RefCell<GlobalEnv>>,
    /// Upvalue cells accessible in this frame (shared with the closure, no per-call clone).
    pub upvalues: Rc<[Rc<RefCell<Value>>]>,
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

/// Direct-mapped monomorphic cache for `Instance` member resolution.
const MEMBER_CACHE_LEN: usize = 64;

#[derive(Clone)]
enum MemberSlot {
    Field {
        index: usize,
        is_public: bool,
        is_val: bool,
        type_tag: Option<TypeTag>,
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

/// Runtime virtual machine.
pub struct Vm {
    stack: Vec<Value>,
    frames: Vec<CallFrame>,
    handlers: Vec<TryFrame>,
    max_steps: Option<u64>,
    steps: u64,
    host: Arc<dyn Host>,
    builtins: Arc<HashMap<Arc<str>, Arc<NativeFunction>>>,
    modules: HashMap<String, ModuleState>,
    next_class_id: u64,
    cancel_flag: Option<Arc<AtomicBool>>,
    cancelled: bool,
    member_cache: [Option<MemberCacheEntry>; MEMBER_CACHE_LEN],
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
        natives: &HashMap<Arc<str>, Arc<NativeFunction>>,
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
        builtins: Arc<HashMap<Arc<str>, Arc<NativeFunction>>>,
    ) -> Self {
        Self {
            stack: Vec::new(),
            frames: Vec::new(),
            handlers: Vec::new(),
            max_steps,
            steps: 0,
            host,
            builtins,
            modules: HashMap::new(),
            next_class_id: 1,
            cancel_flag: None,
            cancelled: false,
            member_cache: std::array::from_fn(|_| None),
        }
    }

    /// Isolated VM for a `task` thread (shared native table + cancel flag).
    pub fn new_thread(
        host: Arc<dyn Host>,
        natives: Arc<HashMap<Arc<str>, Arc<NativeFunction>>>,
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
            proto,
            ip: 0,
            base,
            ret_base: base,
            temps,
            env,
            upvalues: Rc::from(Vec::new()),
            class_ctx: None,
        });
        match self.run_until(0)? {
            RunOutcome::Returned(v) => Ok(v),
            RunOutcome::Unwound => Err(self.rt("unexpected unwind (internal error)")),
        }
    }

    /// Calls a closure with the given arguments (task thread entry).
    pub fn call_value(&mut self, callee: Value, args: Vec<Value>) -> Result<Value, LullError> {
        let Value::Closure(cl) = callee else {
            return Err(LullError::new(
                ErrorKind::TypeError,
                format!("not callable: {}", callee.type_name()),
            ));
        };
        let target = self.frames.len();
        let ret_base = self.stack.len();
        for a in args {
            self.stack.push(a);
        }
        self.enter_closure_frame(&cl, ret_base, ret_base, self.stack.len() - ret_base)?;
        match self.run_until(target)? {
            RunOutcome::Returned(v) => Ok(v),
            RunOutcome::Unwound => Ok(Value::Nil),
        }
    }

    // ------------------------------------------------------------------
    // Helpers
    // ------------------------------------------------------------------

    fn rt(&self, msg: impl Into<String>) -> LullError {
        LullError::new(ErrorKind::RuntimeError, msg)
    }

    fn type_err(&self, msg: impl Into<String>) -> LullError {
        LullError::new(ErrorKind::TypeError, msg)
    }

    fn pop(&mut self) -> Result<Value, LullError> {
        self.stack
            .pop()
            .ok_or_else(|| self.rt("stack is empty (internal error)"))
    }

    fn peek(&self) -> Result<&Value, LullError> {
        self.stack
            .last()
            .ok_or_else(|| self.rt("stack is empty (internal error)"))
    }

    fn cur_frame_idx(&self) -> usize {
        self.frames.len() - 1
    }

    fn base(&self) -> usize {
        self.frames[self.cur_frame_idx()].base
    }

    fn cur_env(&self) -> Rc<RefCell<GlobalEnv>> {
        self.frames
            .last()
            .map(|f| f.env.clone())
            .unwrap_or_else(|| Rc::new(RefCell::new(GlobalEnv::new())))
    }

    fn set_ip(&mut self, ip: usize) {
        let fi = self.cur_frame_idx();
        self.frames[fi].ip = ip;
    }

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
                let env = f.env.clone();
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

    /// On error, jumps to the innermost `try` handler.
    fn handle_error(&mut self, err: LullError) -> Result<(), LullError> {
        let Some(h) = self.handlers.pop() else {
            return Err(err);
        };
        if self.frames.len() > h.frame_idx + 1 {
            self.frames.truncate(h.frame_idx + 1);
        }
        self.stack.truncate(h.stack_top);
        let mut table = Table::new();
        let _ = table.set(
            Value::from_str("kind"),
            Value::from_str(err.kind.as_str()),
        );
        let _ = table.set(Value::from_str("message"), Value::from_string(err.message));
        self.stack.push(Value::Table(Rc::new(RefCell::new(table))));
        self.frames[h.frame_idx].ip = h.handler_ip;
        Ok(())
    }

    // ------------------------------------------------------------------
    // Main loop
    // ------------------------------------------------------------------

    fn run_until(&mut self, target_depth: usize) -> Result<RunOutcome, LullError> {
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
            self.steps += 1;

            // Step budget and cancellation are checked on calls and loop
            // back-edges only (not on every instruction).
            match op {
                OpCode::Call(_) | OpCode::CallMethod { .. } | OpCode::LoopDelay(_) => {
                    self.tick(fi, ip)?;
                }
                OpCode::Jump(t)
                | OpCode::JumpIfFalse(t)
                | OpCode::JumpIfFalseKeep(t)
                | OpCode::JumpIfTrueKeep(t)
                | OpCode::JumpIfNotNil(t)
                | OpCode::IterNext(t) => {
                    if (t as usize) <= ip {
                        self.tick(fi, ip)?;
                    }
                }
                _ => {}
            }

            match self.exec_step(op, fi) {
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
                    let e = e.with_pos(line, col);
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

    fn exec_step(&mut self, op: OpCode, fi: usize) -> Result<Step, LullError> {
        match op {
            OpCode::Const(idx) => {
                let v = match self.frames[fi].proto.chunk.constants.get(idx as usize) {
                    Some(Constant::Number(n)) => Value::Number(*n),
                    Some(Constant::String(s)) => Value::String(Rc::from(&**s)),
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
                let fi = self.cur_frame_idx();
                let idx = self.frames[fi].base + slot as usize;
                let raw = self
                    .stack
                    .get(idx)
                    .cloned()
                    .ok_or_else(|| self.rt("invalid local slot (internal error)"))?;
                let v = match &raw {
                    Value::Cell(c) => c.borrow().clone(),
                    _ => raw,
                };
                self.stack.push(v);
            }
            OpCode::SetLocal(slot) => {
                let value = self.pop()?;
                let fi = self.cur_frame_idx();
                let idx = self.frames[fi].base + slot as usize;
                if idx >= self.stack.len() {
                    return Err(self.rt("invalid local slot (internal error)"));
                }
                if let Value::Cell(c) = &self.stack[idx] {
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
                let name_arc = self.const_arc(cidx)?;
                let name: &str = &name_arc;
                let env = self.cur_env();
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
                    e.globals.get(name).map(|g| g.value.clone())
                };
                if let Some(v) = found {
                    self.stack.push(v);
                } else if let Some(nf) = self.builtins.get(&*name_arc) {
                    self.stack.push(Value::Native(nf.clone()));
                } else if let Some(v) = stdlib::builtin_table(&name_arc) {
                    self.stack.push(v);
                } else {
                    return Err(self.rt(format!("undefined: {}", name_arc)));
                }
            }
            OpCode::SetGlobal(cidx) => {
                let name_arc = self.const_arc(cidx)?;
                let name: &str = &name_arc;
                let value = self.pop()?;
                let env = self.cur_env();
                let mut e = env.borrow_mut();
                let Some(g) = e.globals.get(name) else {
                    return Err(self.rt(format!("undefined: {}", name_arc)));
                };
                let is_val = g.is_val;
                let type_tag = g.type_tag;
                if is_val {
                    return Err(LullError::new(
                        ErrorKind::MutabilityError,
                        "cannot assign to a constant (val) global variable",
                    ));
                }
                if let Some(tag) = type_tag {
                    check_type(tag, &value)?;
                }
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
                if let Some(g) = e.globals.get_mut(name) {
                    g.value = value;
                }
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
                let mut e = env.borrow_mut();
                if e.globals.contains_key(&*gname_arc) {
                    return Err(self.rt(format!("global '{}' is already defined", gname_arc)));
                }
                let gname: Rc<str> = Rc::from(&*gname_arc);
                e.globals.insert(
                    gname.clone(),
                    GlobalSlot {
                        value,
                        is_val: info.is_val,
                        type_tag: info.type_tag,
                    },
                );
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
            OpCode::Add => {
                let b = self.pop()?;
                let a = self.pop()?;
                let v = match (&a, &b) {
                    (Value::Number(x), Value::Number(y)) => Value::Number(x + y),
                    (Value::String(x), Value::String(y)) => {
                        let mut s = String::with_capacity(x.len() + y.len());
                        s.push_str(x);
                        s.push_str(y);
                        Value::from_string(s)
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
            OpCode::Sub | OpCode::Mul | OpCode::Div | OpCode::Mod | OpCode::Pow => {
                let b = self.pop()?;
                let a = self.pop()?;
                let (Value::Number(x), Value::Number(y)) = (&a, &b) else {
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
                };
                let r = match op {
                    OpCode::Sub => x - y,
                    OpCode::Mul => x * y,
                    OpCode::Div => x / y,
                    OpCode::Mod => x % y,
                    _ => x.powf(*y),
                };
                self.stack.push(Value::Number(r));
            }
            OpCode::Neg => {
                let a = self.pop()?;
                let Value::Number(x) = a else {
                    return Err(self.type_err(format!(
                        "'-' operator expects Number, found: {}",
                        a.type_name()
                    )));
                };
                self.stack.push(Value::Number(-x));
            }
            OpCode::Not => {
                let a = self.pop()?;
                self.stack.push(Value::Bool(!a.truthy()));
            }
            OpCode::Eq | OpCode::Ne => {
                let b = self.pop()?;
                let a = self.pop()?;
                let eq = a.eq_value(&b);
                self.stack.push(Value::Bool(if op == OpCode::Eq { eq } else { !eq }));
            }
            OpCode::Lt | OpCode::Le | OpCode::Gt | OpCode::Ge => {
                let b = self.pop()?;
                let a = self.pop()?;
                let (Value::Number(x), Value::Number(y)) = (&a, &b) else {
                    return Err(self.type_err(format!(
                        "comparison can only be done with Number, found: {} and {}",
                        a.type_name(),
                        b.type_name()
                    )));
                };
                let r = match op {
                    OpCode::Lt => x < y,
                    OpCode::Le => x <= y,
                    OpCode::Gt => x > y,
                    _ => x >= y,
                };
                self.stack.push(Value::Bool(r));
            }
            OpCode::Jump(target) => {
                let t = self.check_jump(target)?;
                self.set_ip(t);
            }
            OpCode::JumpIfFalse(target) => {
                let v = self.pop()?;
                if !v.truthy() {
                    let t = self.check_jump(target)?;
                    self.set_ip(t);
                }
            }
            OpCode::JumpIfFalseKeep(target) => {
                let truthy = self.peek()?.truthy();
                if !truthy {
                    let t = self.check_jump(target)?;
                    self.set_ip(t);
                }
            }
            OpCode::JumpIfTrueKeep(target) => {
                let truthy = self.peek()?.truthy();
                if truthy {
                    let t = self.check_jump(target)?;
                    self.set_ip(t);
                }
            }
            OpCode::JumpIfNotNil(target) => {
                let not_nil = !matches!(self.peek()?, Value::Nil);
                if not_nil {
                    let t = self.check_jump(target)?;
                    self.set_ip(t);
                }
            }
            OpCode::NewTable => {
                self.stack
                    .push(Value::Table(Rc::new(RefCell::new(Table::new()))));
            }
            OpCode::TableAppend => {
                let value = self.pop()?;
                let Some(Value::Table(t)) = self.stack.last() else {
                    return Err(self.rt("expected a table (internal error)"));
                };
                let t = t.clone();
                t.borrow_mut().push(value)?;
            }
            OpCode::TableSetConst(cidx) => {
                let key = Value::String(self.const_string(cidx)?);
                let value = self.pop()?;
                let table = self.pop()?;
                let Value::Table(t) = table else {
                    return Err(self.rt("expected a table (internal error)"));
                };
                t.borrow_mut().set(key, value)?;
                self.stack.push(Value::Table(t));
            }
            OpCode::TableSetKey => {
                let value = self.pop()?;
                let key = self.pop()?;
                let table = self.pop()?;
                let Value::Table(t) = table else {
                    return Err(self.rt("expected a table (internal error)"));
                };
                t.borrow_mut().set(key, value)?;
                self.stack.push(Value::Table(t));
            }
            OpCode::GetMember(cidx) => {
                let name = self.const_arc(cidx)?;
                let object = self.pop()?;
                self.get_member(object, &name)?;
            }
            OpCode::SetMember(cidx) => {
                let name = self.const_arc(cidx)?;
                let value = self.pop()?;
                let object = self.pop()?;
                self.set_member(object, &name, value)?;
            }
            OpCode::GetIndex => {
                let key = self.pop()?;
                let object = self.pop()?;
                let Value::Table(t) = object else {
                    return Err(self.type_err(format!(
                        "index access can only be done on a Table, found: {}",
                        object.type_name()
                    )));
                };
                let v = match array_fast_index(&key) {
                    Some(i) => t.borrow().get_array_index(i),
                    None => t.borrow().get(&key)?,
                };
                self.stack.push(v);
            }
            OpCode::SetIndex => {
                let value = self.pop()?;
                let key = self.pop()?;
                let object = self.pop()?;
                let Value::Table(t) = object else {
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
                        match raw {
                            Value::Cell(c) => c.borrow().clone(),
                            other => other,
                        }
                    }
                    TempLoc::Global(gname) => {
                        let env = self.cur_env();
                        let e = env.borrow();
                        e.globals
                            .get(gname)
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
                        if let Value::Cell(c) = self.stack[idx].clone() {
                            *c.borrow_mut() = value;
                        } else {
                            self.stack[idx] = value;
                        }
                    }
                    TempLoc::Global(gname) => {
                        let env = self.cur_env();
                        let mut e = env.borrow_mut();
                        if let Some(g) = e.globals.get_mut(gname) {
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
                let Value::Table(t) = value else {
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
                    let Some(Value::Iter(it)) = self.stack.last() else {
                        return Err(self.rt("expected an iterator (internal error)"));
                    };
                    let it = it.clone();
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
                        let t = self.check_jump(exit_ip)?;
                        self.set_ip(t);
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
                let env = self.frames[fi].env.clone();
                let parent_ups = self.frames[fi].upvalues.clone();
                let mut upvalues = Vec::with_capacity(proto.upvalues.len());
                for desc in &proto.upvalues {
                    match desc.source {
                        UpvalueSource::ParentLocal(slot) => {
                            let idx = base + slot as usize;
                            match self.stack.get(idx) {
                                Some(Value::Cell(c)) => upvalues.push(c.clone()),
                                _ => {
                                    return Err(self.rt(
                                        "captured local variable is not a cell (internal error)",
                                    ))
                                }
                            }
                        }
                        UpvalueSource::ParentUpvalue(i) => {
                            let Some(c) = parent_ups.get(i as usize) else {
                                return Err(self.rt("invalid upvalue (internal error)"));
                            };
                            upvalues.push(c.clone());
                        }
                    }
                }
                self.stack.push(Value::Closure(Rc::new(Closure {
                    proto,
                    upvalues: Rc::from(upvalues),
                    env,
                })));
            }
            OpCode::GetUpvalue(i) => {
                let fi = self.cur_frame_idx();
                let Some(cell) = self.frames[fi].upvalues.get(i as usize).cloned() else {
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
                let Some(cell) = self.frames[fi].upvalues.get(i as usize).cloned() else {
                    return Err(self.rt("invalid upvalue (internal error)"));
                };
                let value = self.pop()?;
                if desc.is_val {
                    return Err(LullError::new(
                        ErrorKind::MutabilityError,
                        "cannot assign to a constant (val) variable",
                    ));
                }
                if let Some(tag) = desc.type_tag {
                    check_type(tag, &value)?;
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
                let mut field_index = HashMap::new();
                for (i, fd) in class_def.fields.iter().enumerate() {
                    let Some(v) = it.next() else {
                        return Err(self.rt("missing field initializer (internal error)"));
                    };
                    let Value::Closure(cl) = v else {
                        return Err(self.rt("field initializer must be a closure (internal error)"));
                    };
                    field_index.insert(fd.name.clone(), i);
                    fields.push(FieldDef {
                        name: fd.name.clone(),
                        is_public: fd.is_public,
                        is_val: fd.is_val,
                        type_tag: fd.type_tag,
                        init: cl,
                    });
                }
                let mut methods = HashMap::new();
                for md in &class_def.methods {
                    let Some(v) = it.next() else {
                        return Err(self.rt("missing method closure (internal error)"));
                    };
                    let Value::Closure(cl) = v else {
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
                let argc = argc as usize;
                if self.stack.len() < argc + 1 {
                    return Err(self.rt("stack underflow (call)"));
                }
                // Arguments stay on the stack; only the callee handle is cloned.
                let callee_idx = self.stack.len() - argc - 1;
                let callee = self.stack[callee_idx].clone();
                return self.do_call(callee, callee_idx, argc);
            }
            OpCode::CallMethod { name, argc } => {
                let name = self.const_arc(name)?;
                let argc = argc as usize;
                if self.stack.len() < argc + 1 {
                    return Err(self.rt("stack underflow (call)"));
                }
                let obj_idx = self.stack.len() - argc - 1;
                return self.call_method_fused(obj_idx, argc, &name);
            }
            OpCode::Return => {
                let value = self.pop()?;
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
                return Ok(Step::Return);
            }
            OpCode::LoopDelay(slot) => {
                let idx = self.base() + slot as usize;
                let v = self
                    .stack
                    .get(idx)
                    .cloned()
                    .ok_or_else(|| self.rt("invalid loop delay slot (internal error)"))?;
                let Value::Number(n) = v else {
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
            OpCode::ThrowVal => {
                return Err(LullError::new(
                    ErrorKind::MutabilityError,
                    "cannot assign to a constant (val) variable",
                ));
            }
        }
        Ok(Step::Continue)
    }

    // ------------------------------------------------------------------
    // Call / class / member / import
    // ------------------------------------------------------------------

    /// Calls `callee` whose slot is `callee_idx`; the `argc` arguments follow it
    /// on the stack (no `Vec` allocation).
    fn do_call(&mut self, callee: Value, callee_idx: usize, argc: usize) -> Result<Step, LullError> {
        let base = callee_idx + 1;
        match callee {
            Value::Native(nf) => {
                let mut ctx = self.native_ctx();
                let result = (nf.func)(&mut ctx, &self.stack[base..])?;
                self.stack.truncate(callee_idx);
                self.stack.push(result);
                Ok(Step::Continue)
            }
            Value::BoundNative(bn) => {
                let mut ctx = self.native_ctx();
                let result =
                    stdlib::call_method(&mut ctx, &bn.receiver, bn.method, &self.stack[base..])?;
                self.stack.truncate(callee_idx);
                self.stack.push(result);
                Ok(Step::Continue)
            }
            Value::Closure(cl) => {
                self.enter_closure_frame(&cl, base, callee_idx, argc)?;
                Ok(Step::Continue)
            }
            Value::BoundMethod(bm) => {
                self.enter_method_frame(&bm.receiver, &bm.closure, bm.class_id, callee_idx, argc)?;
                Ok(Step::Continue)
            }
            Value::Class(class) => self.construct_instance(&class, callee_idx, argc),
            other => Err(self.type_err(format!(
                "not callable: {}",
                other.type_name()
            ))),
        }
    }

    /// Pushes a call frame for a closure. Arguments must already sit at
    /// `stack[base..base + argc]`; `ret_base` is the slot the result lands in.
    fn enter_closure_frame(
        &mut self,
        cl: &Rc<Closure>,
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
        self.frames.push(CallFrame {
            proto: cl.proto.clone(),
            ip: 0,
            base,
            ret_base,
            temps,
            env: cl.env.clone(),
            upvalues: cl.upvalues.clone(),
            class_ctx: None,
        });
        Ok(())
    }

    /// Pushes a method call frame. The receiver replaces the callee at
    /// `callee_idx` (slot 0 = `self`); arguments follow it on the stack.
    fn enter_method_frame(
        &mut self,
        receiver: &Rc<Instance>,
        closure: &Rc<Closure>,
        class_id: u64,
        callee_idx: usize,
        argc: usize,
    ) -> Result<(), LullError> {
        let proto = &closure.proto;
        if argc < proto.min_arity as usize || argc > proto.arity as usize {
            return Err(self.arity_runtime_error(&proto.name, proto, argc));
        }
        // Slot 0: `self` replaces the callee handle.
        self.stack[callee_idx] = Value::Instance(receiver.clone());
        while self.stack.len() - callee_idx < 1 + proto.arity as usize {
            self.stack.push(Value::Nil);
        }
        let temps = init_temps(proto);
        self.frames.push(CallFrame {
            proto: closure.proto.clone(),
            ip: 0,
            base: callee_idx,
            ret_base: callee_idx,
            temps,
            env: closure.env.clone(),
            upvalues: closure.upvalues.clone(),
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
        closure: &Rc<Closure>,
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
            env: closure.env.clone(),
            upvalues: closure.upvalues.clone(),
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
            let Some(v) = self.call_ctor_closure(&fd.init, &instance, class.id)? else {
                return Ok(Step::Continue);
            };
            instance.fields.borrow_mut()[slot] = v;
        }
        // 2) Call init if present. The receiver replaces the class handle so the
        // arguments above it form the method call layout.
        if let Some(md) = class.methods.get("init") {
            let target = self.frames.len();
            self.enter_method_frame(&instance, &md.closure, class.id, callee_idx, argc)?;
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

    /// Fused `object.name(args...)`. The receiver sits at `stack[obj_idx]` and
    /// the `argc` arguments directly follow it. Instance method calls push a
    /// frame straight away (no `BoundMethod` allocation); everything else
    /// resolves the member and calls it through `do_call`.
    /// Resolves `name` on `class` through the direct-mapped member cache.
    /// Returns `None` when the class has neither a field nor a method of that name.
    fn resolve_member(&mut self, class: &Rc<ClassValue>, name: &Arc<str>) -> Option<MemberSlot> {
        let idx = member_cache_index(class.id, name);
        if let Some(e) = &self.member_cache[idx] {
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
                type_tag: fd.type_tag,
            }
        } else if let Some(md) = class.methods.get(&**name) {
            MemberSlot::Method {
                closure: md.closure.clone(),
                is_public: md.is_public,
            }
        } else {
            return None;
        };
        self.member_cache[idx] = Some(MemberCacheEntry {
            class_id: class.id,
            name: name.clone(),
            slot: slot.clone(),
        });
        Some(slot)
    }

    fn in_class_ctx(&self, class_id: u64) -> bool {
        self.frames
            .last()
            .map(|f| f.class_ctx == Some(class_id))
            .unwrap_or(false)
    }

    fn call_method_fused(
        &mut self,
        obj_idx: usize,
        argc: usize,
        name: &Arc<str>,
    ) -> Result<Step, LullError> {
        let object = self.stack[obj_idx].clone();
        match &object {
            Value::Instance(inst) => {
                let class = inst.class.clone();
                let Some(slot) = self.resolve_member(&class, name) else {
                    return Err(self.rt(format!("{} has no member '{}'", class.name, name)));
                };
                match slot {
                    MemberSlot::Field {
                        index,
                        is_public,
                        ..
                    } => {
                        if !is_public && !self.in_class_ctx(class.id) {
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
                        if !is_public && !self.in_class_ctx(class.id) {
                            return Err(LullError::new(
                                ErrorKind::AccessError,
                                format!("access to private method: {}", name),
                            ));
                        }
                        self.enter_method_frame(inst, &closure, class.id, obj_idx, argc)?;
                        Ok(Step::Continue)
                    }
                }
            }
            Value::Table(t) => {
                if let Some(kind) = stdlib::builtin_method_kind(&object, name) {
                    let mut ctx = self.native_ctx();
                    let result =
                        stdlib::call_method(&mut ctx, &object, kind, &self.stack[obj_idx + 1..])?;
                    self.stack.truncate(obj_idx);
                    self.stack.push(result);
                    return Ok(Step::Continue);
                }
                let v = t.borrow().get(&Value::String(Rc::from(&**name)))?;
                self.stack[obj_idx] = v.clone();
                self.do_call(v, obj_idx, argc)
            }
            Value::String(_) | Value::Number(_) | Value::Channel(_) | Value::Thread(_) => {
                if let Some(kind) = stdlib::builtin_method_kind(&object, name) {
                    let mut ctx = self.native_ctx();
                    let result =
                        stdlib::call_method(&mut ctx, &object, kind, &self.stack[obj_idx + 1..])?;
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
        match &object {
            Value::Table(t) => {
                if let Some(bound) = stdlib::builtin_member(&object, name) {
                    self.stack.push(bound);
                } else {
                    let v = t.borrow().get(&Value::String(Rc::from(&**name)))?;
                    self.stack.push(v);
                }
                Ok(())
            }
            Value::String(_) | Value::Number(_) | Value::Channel(_) | Value::Thread(_) => {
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
            Value::Instance(inst) => {
                let class = inst.class.clone();
                let Some(slot) = self.resolve_member(&class, name) else {
                    return Err(self.rt(format!("{} has no member '{}'", class.name, name)));
                };
                match slot {
                    MemberSlot::Field {
                        index, is_public, ..
                    } => {
                        if !is_public && !self.in_class_ctx(class.id) {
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
                        if !is_public && !self.in_class_ctx(class.id) {
                            return Err(LullError::new(
                                ErrorKind::AccessError,
                                format!("access to private method: {}", name),
                            ));
                        }
                        self.stack.push(Value::BoundMethod(Rc::new(BoundMethod {
                            receiver: inst.clone(),
                            closure,
                            class_id: class.id,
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
        match object {
            Value::Table(t) => {
                t.borrow_mut().set(Value::String(Rc::from(&**name)), value)?;
                Ok(())
            }
            Value::Instance(inst) => {
                let class = inst.class.clone();
                let Some(slot) = self.resolve_member(&class, name) else {
                    return Err(self.rt(format!("{} has no field '{}'", class.name, name)));
                };
                let MemberSlot::Field {
                    index,
                    is_public,
                    is_val,
                    type_tag,
                } = slot
                else {
                    return Err(self.rt(format!("{} has no field '{}'", class.name, name)));
                };
                if !is_public && !self.in_class_ctx(class.id) {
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
                if let Some(tag) = type_tag {
                    check_type(tag, &value)?;
                }
                inst.fields.borrow_mut()[index] = value;
                Ok(())
            }
            other => Err(self.type_err(format!(
                "cannot assign a member on {}",
                other.type_name()
            ))),
        }
    }

    fn do_import(&mut self, path: Value) -> Result<Step, LullError> {
        let Value::String(raw) = path else {
            return Err(type_error("String", &path));
        };
        let mut target = raw.to_string();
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
            env: env.clone(),
            upvalues: Rc::from(Vec::new()),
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
                    if let Some(slot) = e.globals.get(&key) {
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

    fn native_ctx(&self) -> NativeCtx {
        let source_name = self
            .frames
            .last()
            .map(|f| f.proto.source_name.clone())
            .unwrap_or_else(|| Arc::from("<main>"));
        let host = self.host.clone();
        let natives = self.builtins.clone();
        let max_steps = self.max_steps;
        let factory: Arc<ThreadFactory> =
            Arc::new(move |callee: &Value, args: &[Value]| {
                task::create_thread(
                    callee,
                    args,
                    ThreadResources {
                        host: host.clone(),
                        natives: natives.clone(),
                        max_steps,
                    },
                )
            });
        NativeCtx {
            host: self.host.clone(),
            source_name,
            thread_factory: Some(factory),
        }
    }
}

enum TempLoc {
    Frame(usize),
    Global(Rc<str>),
}

/// Fast path for `.(expr)` with a non-negative finite integer Number key.
/// Returns `None` for any other key so the general `Table` classifier runs.
fn array_fast_index(key: &Value) -> Option<usize> {
    let Value::Number(n) = key else {
        return None;
    };
    let n = *n;
    if n.is_finite() && n >= 0.0 && n <= u32::MAX as f64 && n.fract() == 0.0 {
        Some(n as usize)
    } else {
        None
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

fn quota_value(q: Option<u32>) -> Value {
    match q {
        Some(n) => Value::Number(n as f64),
        None => Value::Nil,
    }
}

fn quota_from_value(v: &Value, what: &str) -> Result<Option<u32>, LullError> {
    match v {
        Value::Nil => Ok(None),
        Value::Number(n) => {
            if !n.is_finite() || *n < 0.0 || n.fract() != 0.0 || *n > u32::MAX as f64 {
                Err(LullError::new(
                    ErrorKind::ValueError,
                    format!("{} must be a non-negative integer or nil", what),
                ))
            } else {
                Ok(Some(*n as u32))
            }
        }
        other => Err(LullError::new(
            ErrorKind::TypeError,
            format!(
                "{} must be Number or nil, found: {}",
                what,
                other.type_name()
            ),
        )),
    }
}

fn delta_from_value(v: &Value, what: &str) -> Result<Option<i64>, LullError> {
    match v {
        Value::Nil => Ok(None),
        Value::Number(n) => {
            if !n.is_finite() || n.fract() != 0.0 || n.abs() > 1e15 {
                Err(LullError::new(
                    ErrorKind::ValueError,
                    format!("{} must be an integer or nil", what),
                ))
            } else {
                Ok(Some(*n as i64))
            }
        }
        other => Err(LullError::new(
            ErrorKind::TypeError,
            format!(
                "{} must be Number or nil, found: {}",
                what,
                other.type_name()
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
