//! `lull` yığın tabanlı bytecode sanal makinesi (Faz 3).
//!
//! Global kilit yoktur; tüm durum tek thread'e aittir (`Rc<RefCell<...>>`).
//! Dış I/O yalnızca `Host` üzerinden yapılır. `task` thread'leri için
//! `new_thread` ile izole bir VM oluşturulur.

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

/// Kalan `temp` hakları (`None` = sınırsız).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TempState {
    pub read: Option<u32>,
    pub write: Option<u32>,
}

/// Çağrı çerçevesi.
pub struct CallFrame {
    pub proto: Arc<FunctionProto>,
    pub ip: usize,
    pub base: usize,
    pub temps: Vec<TempState>,
    /// Çerçevenin ait olduğu global ortam (modül/closure ortamı).
    pub env: Rc<RefCell<GlobalEnv>>,
    /// Bu çerçevede erişilebilen upvalue hücreleri.
    pub upvalues: Vec<Rc<RefCell<Value>>>,
    /// Metot çalışırken aktif sınıf kimliği (private erişim denetimi).
    pub class_ctx: Option<u64>,
}

/// Aktif `try` yakalayıcısı.
#[derive(Debug, Clone, Copy)]
pub struct TryFrame {
    pub frame_idx: usize,
    pub handler_ip: usize,
    pub stack_top: usize,
    pub handler_depth: usize,
}

enum Step {
    Continue,
    Return(Value),
}

/// İç içe `run_until` sonucu: normal dönüş mü, yoksa dış `try` yakalayıcısına
/// sarılma mı oldu?
enum RunOutcome {
    Returned(Value),
    Unwound,
}

enum ModuleState {
    Loading,
    Loaded(Value),
}

/// Çalışma zamanı sanal makinesi.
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
}

impl Vm {
    pub fn new(host: Arc<dyn Host>, max_steps: Option<u64>) -> Self {
        let builtins = Arc::new(stdlib::builtins());
        Self::with_builtins(host, max_steps, builtins)
    }

    /// Engine'e kaydedilmiş native'lerle (builtin'leri gölgeleyerek) VM üretir.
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
        }
    }

    /// `task` thread'i için izole VM (paylaşılan native tablosu + iptal bayrağı).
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

    /// Şu anki yığın uzunluğu (stack leak testleri için).
    pub fn stack_len(&self) -> usize {
        self.stack.len()
    }

    /// Çalıştırılan opcode sayısı.
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// Thread kooperatif iptal nedeniyle mi durdu?
    pub fn was_cancelled(&self) -> bool {
        self.cancelled
    }

    /// Ana program prototipini taze bir global ortamda çalıştırır.
    pub fn run_proto(&mut self, proto: Arc<FunctionProto>) -> Result<Value, LullError> {
        let env = Rc::new(RefCell::new(GlobalEnv::new()));
        self.run_proto_in_env(proto, env)
    }

    /// Ana program prototipini verilen kalıcı global ortamda çalıştırır (REPL).
    /// Adım bütçesi her çalıştırmada sıfırdan başlar.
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
            temps,
            env,
            upvalues: Vec::new(),
            class_ctx: None,
        });
        match self.run_until(0)? {
            RunOutcome::Returned(v) => Ok(v),
            RunOutcome::Unwound => Err(self.rt("beklenmeyen unwound (ic hata)")),
        }
    }

    /// Bir closure'ı verilen argümanlarla çağırır (task thread girişi).
    pub fn call_value(&mut self, callee: Value, args: Vec<Value>) -> Result<Value, LullError> {
        let Value::Closure(cl) = callee else {
            return Err(LullError::new(
                ErrorKind::TypeError,
                format!("cagrilabilir degil: {}", callee.type_name()),
            ));
        };
        let target = self.frames.len();
        self.push_closure_frame(&cl, args)?;
        match self.run_until(target)? {
            RunOutcome::Returned(v) => Ok(v),
            RunOutcome::Unwound => Ok(Value::Nil),
        }
    }

    // ------------------------------------------------------------------
    // Yardımcılar
    // ------------------------------------------------------------------

    fn rt(&self, msg: impl Into<String>) -> LullError {
        LullError::new(ErrorKind::RuntimeError, msg)
    }

    fn type_err(&self, msg: impl Into<String>) -> LullError {
        LullError::new(ErrorKind::TypeError, msg)
    }

    fn pop(&mut self) -> Result<Value, LullError> {
        self.stack.pop().ok_or_else(|| self.rt("yigin bos (ic hata)"))
    }

    fn peek(&self) -> Result<&Value, LullError> {
        self.stack.last().ok_or_else(|| self.rt("yigin bos (ic hata)"))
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
            return Err(self.rt("gecersiz atlama hedefi (ic hata)"));
        }
        Ok(t)
    }

    fn const_arc(&self, idx: u32) -> Result<Arc<str>, LullError> {
        let fi = self.cur_frame_idx();
        self.frames[fi]
            .proto
            .chunk
            .string_const(idx)
            .map(|s| Arc::from(s))
            .ok_or_else(|| self.rt("gecersiz sabit indeksi (ic hata)"))
    }

    fn const_string(&self, idx: u32) -> Result<Rc<str>, LullError> {
        let a = self.const_arc(idx)?;
        Ok(Rc::from(&*a))
    }

    fn cur_const(&self, idx: u32) -> Result<Constant, LullError> {
        let fi = self.cur_frame_idx();
        self.frames[fi]
            .proto
            .chunk
            .constants
            .get(idx as usize)
            .cloned()
            .ok_or_else(|| self.rt("gecersiz sabit indeksi (ic hata)"))
    }

    /// `temp` opcode operandını çözümler: (konum, is_val, görünen ad).
    fn temp_loc(&self, tid: u32) -> Result<(TempLoc, bool, String), LullError> {
        let f = self.frames.last().ok_or_else(|| self.rt("cerceve yok"))?;
        let tref = f
            .proto
            .temp_ref(tid)
            .ok_or_else(|| self.rt("gecersiz temp referansi (ic hata)"))?;
        match tref {
            TempRef::FrameTemp(info_idx) => {
                let ti = f
                    .proto
                    .temp_infos
                    .get(info_idx as usize)
                    .ok_or_else(|| self.rt("gecersiz temp bilgisi (ic hata)"))?;
                Ok((TempLoc::Frame(ti.slot as usize), ti.is_val, ti.name.to_string()))
            }
            TempRef::GlobalTemp(cidx) => {
                let name = f
                    .proto
                    .global_name(cidx)
                    .ok_or_else(|| self.rt("gecersiz temp global adi (ic hata)"))?;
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
                .ok_or_else(|| self.rt("gecersiz temp slotu (ic hata)")),
            TempLoc::Global(name) => {
                let env = self.cur_env();
                let e = env.borrow();
                e.global_temps
                    .get(name)
                    .map(|g| TempState {
                        read: g.read,
                        write: g.write,
                    })
                    .ok_or_else(|| self.rt(format!("tanimsiz temp: {}", name)))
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
                    Err(self.rt("gecersiz temp slotu (ic hata)"))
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
                    Err(self.rt(format!("tanimsiz temp: {}", name)))
                }
            }
        }
    }

    /// Hata oluştuğunda en içteki `try` yakalayıcısına atlar.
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
    // Ana döngü
    // ------------------------------------------------------------------

    fn run_until(&mut self, target_depth: usize) -> Result<RunOutcome, LullError> {
        loop {
            if self.frames.len() <= target_depth {
                return Ok(RunOutcome::Returned(Value::Nil));
            }
            if let Some(flag) = &self.cancel_flag {
                if flag.load(Ordering::SeqCst) {
                    self.cancelled = true;
                    self.cleanup_after_abort();
                    return Err(self.rt("thread iptal edildi"));
                }
            }
            let fi = self.cur_frame_idx();
            let (op, ip) = {
                let f = &self.frames[fi];
                if f.ip >= f.proto.chunk.code.len() {
                    let err = self.rt("beklenmeyen kod sonu (ic hata)");
                    self.cleanup_after_abort();
                    return Err(err);
                }
                (f.proto.chunk.code[f.ip].clone(), f.ip)
            };
            let (line, col) = self.frames[fi].proto.chunk.line_at(ip);
            self.frames[fi].ip = ip + 1;

            self.steps += 1;
            if let Some(max) = self.max_steps {
                if self.steps > max {
                    let err = LullError::at(
                        ErrorKind::RuntimeError,
                        format!("adim limiti asildi (max_steps = {})", max),
                        line,
                        col,
                    );
                    self.cleanup_after_abort();
                    return Err(err);
                }
            }

            match self.exec_step(op) {
                Ok(Step::Continue) => {}
                Ok(Step::Return(v)) => {
                    if self.frames.len() <= target_depth {
                        // `exec_step` dönüş değerini yığına bırakmıştı; hedefe
                        // dönüldüğü için geri alıp değeri çağırana ver.
                        let _ = self.stack.pop();
                        return Ok(RunOutcome::Returned(v));
                    }
                }
                Err(e) => {
                    let e = e.with_pos(line, col);
                    if let Err(e) = self.handle_error(e) {
                        self.cleanup_after_abort();
                        return Err(e);
                    }
                    // Hata alt çerçevede yakalandıysa iç içe çalıştırma durur;
                    // kontrol üst döngüde yakalama noktasından devam eder.
                    if self.frames.len() <= target_depth {
                        return Ok(RunOutcome::Unwound);
                    }
                }
            }
        }
    }

    /// Yakalanmamış hata / adım limiti sonrası VM'i temiz durumda bırakır
    /// (yığın sızıntısı testleri `stack_len() == 0` bekler).
    fn cleanup_after_abort(&mut self) {
        self.stack.clear();
        self.frames.clear();
        self.handlers.clear();
    }

    fn exec_step(&mut self, op: OpCode) -> Result<Step, LullError> {
        match op {
            OpCode::Const(idx) => {
                let c = self.cur_const(idx)?;
                let v = match c {
                    Constant::Number(n) => Value::Number(n),
                    Constant::String(s) => Value::String(Rc::from(&*s)),
                    _ => return Err(self.rt("gecersiz sabit turu (ic hata)")),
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
                // Slot yeniden kullanılabilir; hücre olup olmadığı çalışma
                // zamanındaki değerin kendisinden anlaşılır.
                let fi = self.cur_frame_idx();
                let idx = self.frames[fi].base + slot as usize;
                let raw = self
                    .stack
                    .get(idx)
                    .cloned()
                    .ok_or_else(|| self.rt("gecersiz yerel slot (ic hata)"))?;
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
                    return Err(self.rt("gecersiz yerel slot (ic hata)"));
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
                let name: Rc<str> = Rc::from(&*name_arc);
                let env = self.cur_env();
                let found = {
                    let mut e = env.borrow_mut();
                    // Savunma: derleyicinin temp bilgisi olmasa bile global
                    // temp kotası burada da uygulanır.
                    if let Some(t) = e.global_temps.get(&name).copied() {
                        match t.read {
                            Some(0) => {
                                return Err(LullError::new(
                                    ErrorKind::TempExpiredError,
                                    format!("temp '{}' okuma kotasi tukendi", name_arc),
                                ));
                            }
                            Some(n) => {
                                if let Some(gt) = e.global_temps.get_mut(&name) {
                                    gt.read = Some(n - 1);
                                }
                            }
                            None => {}
                        }
                    }
                    e.globals.get(&name).map(|g| g.value.clone())
                };
                if let Some(v) = found {
                    self.stack.push(v);
                } else if let Some(nf) = self.builtins.get(&*name_arc) {
                    self.stack.push(Value::Native(nf.clone()));
                } else if let Some(v) = stdlib::builtin_table(&name_arc) {
                    self.stack.push(v);
                } else {
                    return Err(self.rt(format!("tanimsiz: {}", name_arc)));
                }
            }
            OpCode::SetGlobal(cidx) => {
                let name_arc = self.const_arc(cidx)?;
                let name: Rc<str> = Rc::from(&*name_arc);
                let value = self.pop()?;
                let env = self.cur_env();
                let mut e = env.borrow_mut();
                let Some(g) = e.globals.get(&name) else {
                    return Err(self.rt(format!("tanimsiz: {}", name_arc)));
                };
                let is_val = g.is_val;
                let type_tag = g.type_tag;
                if is_val {
                    return Err(LullError::new(
                        ErrorKind::MutabilityError,
                        "sabit (val) global degiskene atama yapilamaz",
                    ));
                }
                if let Some(tag) = type_tag {
                    check_type(tag, &value)?;
                }
                if let Some(t) = e.global_temps.get(&name).copied() {
                    if t.is_val {
                        return Err(LullError::new(
                            ErrorKind::MutabilityError,
                            format!("temp '{}' val oldugu icin yazilamaz", name_arc),
                        ));
                    }
                    match t.write {
                        Some(0) => {
                            return Err(LullError::new(
                                ErrorKind::TempExpiredError,
                                format!("temp '{}' yazma kotasi tukendi", name_arc),
                            ));
                        }
                        Some(n) => {
                            if let Some(gt) = e.global_temps.get_mut(&name) {
                                gt.write = Some(n - 1);
                            }
                        }
                        None => {}
                    }
                }
                if let Some(g) = e.globals.get_mut(&name) {
                    g.value = value;
                }
            }
            OpCode::DeclGlobal {
                name,
                is_val,
                is_temp,
                read,
                write,
                type_tag,
            } => {
                let gname_arc = self.const_arc(name)?;
                let gname: Rc<str> = Rc::from(&*gname_arc);
                let value = self.pop()?;
                let env = self.cur_env();
                let mut e = env.borrow_mut();
                if e.globals.contains_key(&gname) {
                    return Err(self.rt(format!("global '{}' zaten tanimli", gname_arc)));
                }
                e.globals.insert(
                    gname.clone(),
                    GlobalSlot {
                        value,
                        is_val,
                        type_tag,
                    },
                );
                if is_temp {
                    e.global_temps.insert(
                        gname,
                        GlobalTemp {
                            read,
                            write,
                            is_val,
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
                            "'+' operatoru bu tiplerle kullanilamaz: {} ve {}",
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
                        "'{}' operatoru Number bekler, bulunan: {} ve {}",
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
                        "'-' operatoru Number bekler, bulunan: {}",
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
                        "karsilastirma yalnizca Number ile yapilabilir, bulunan: {} ve {}",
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
                    return Err(self.rt("table bekleniyordu (ic hata)"));
                };
                let t = t.clone();
                t.borrow_mut().push(value)?;
            }
            OpCode::TableSetConst(cidx) => {
                let key = Value::String(self.const_string(cidx)?);
                let value = self.pop()?;
                let table = self.pop()?;
                let Value::Table(t) = table else {
                    return Err(self.rt("table bekleniyordu (ic hata)"));
                };
                t.borrow_mut().set(key, value)?;
                self.stack.push(Value::Table(t));
            }
            OpCode::TableSetKey => {
                let value = self.pop()?;
                let key = self.pop()?;
                let table = self.pop()?;
                let Value::Table(t) = table else {
                    return Err(self.rt("table bekleniyordu (ic hata)"));
                };
                t.borrow_mut().set(key, value)?;
                self.stack.push(Value::Table(t));
            }
            OpCode::GetMember(cidx) => {
                let name = self.const_string(cidx)?;
                let object = self.pop()?;
                self.get_member(object, name)?;
            }
            OpCode::SetMember(cidx) => {
                let name = self.const_string(cidx)?;
                let value = self.pop()?;
                let object = self.pop()?;
                self.set_member(object, name, value)?;
            }
            OpCode::GetIndex => {
                let key = self.pop()?;
                let object = self.pop()?;
                let Value::Table(t) = object else {
                    return Err(self.type_err(format!(
                        "index erisimi yalnizca Table icin yapilabilir, bulunan: {}",
                        object.type_name()
                    )));
                };
                let v = t.borrow().get(&key)?;
                self.stack.push(v);
            }
            OpCode::SetIndex => {
                let value = self.pop()?;
                let key = self.pop()?;
                let object = self.pop()?;
                let Value::Table(t) = object else {
                    return Err(self.type_err(format!(
                        "index atamasi yalnizca Table icin yapilabilir, bulunan: {}",
                        object.type_name()
                    )));
                };
                t.borrow_mut().set(key, value)?;
            }
            OpCode::InitTemp(info_idx) => {
                let fi = self.cur_frame_idx();
                let ti = self.frames[fi]
                    .proto
                    .temp_infos
                    .get(info_idx as usize)
                    .cloned()
                    .ok_or_else(|| self.rt("gecersiz temp bilgisi (ic hata)"))?;
                let slot = ti.slot as usize;
                let st = TempState {
                    read: ti.init_read,
                    write: ti.init_write,
                };
                if let Some(t) = self.frames[fi].temps.get_mut(slot) {
                    *t = st;
                } else {
                    return Err(self.rt("gecersiz temp slotu (ic hata)"));
                }
            }
            OpCode::CheckTempMutable(tid) => {
                let (loc, is_val, name) = self.temp_loc(tid)?;
                if is_val {
                    return Err(LullError::new(
                        ErrorKind::MutabilityError,
                        format!("temp '{}' val oldugu icin yazilamaz", name),
                    ));
                }
                if let TempLoc::Global(gname) = &loc {
                    let env = self.cur_env();
                    let e = env.borrow();
                    if e.global_temps.get(gname).map(|g| g.is_val).unwrap_or(false) {
                        return Err(LullError::new(
                            ErrorKind::MutabilityError,
                            format!("temp '{}' val oldugu icin yazilamaz", name),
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
                            format!("temp '{}' okuma kotasi tukendi", name),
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
                            .ok_or_else(|| self.rt("gecersiz temp slotu (ic hata)"))?;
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
                        format!("temp '{}' val oldugu icin yazilamaz", name),
                    ));
                }
                let value = self.pop()?;
                let mut st = self.temp_state(&loc)?;
                match st.write {
                    Some(0) => {
                        return Err(LullError::new(
                            ErrorKind::TempExpiredError,
                            format!("temp '{}' yazma kotasi tukendi", name),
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
                            return Err(self.rt("gecersiz temp slotu (ic hata)"));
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
                            return Err(self.rt(format!("tanimsiz: {}", gname)));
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
                let new_read = quota_from_value(&r, "temp okuma kotasi")?;
                let new_write = quota_from_value(&w, "temp yazma kotasi")?;
                if is_val && new_write != Some(0) {
                    return Err(LullError::new(
                        ErrorKind::MutabilityError,
                        format!("temp '{}' val oldugu icin yazma kotasi 0 olmalidir", name),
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
                let dr = delta_from_value(&r, "temp okuma kotasi")?;
                let dw = delta_from_value(&w, "temp yazma kotasi")?;
                if is_val {
                    if let Some(d) = dw {
                        if d > 0 {
                            return Err(LullError::new(
                                ErrorKind::MutabilityError,
                                format!("temp '{}' val oldugu icin yazma kotasi artirilamaz", name),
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
                        return Err(self.rt("yineleyici bekleniyordu (ic hata)"));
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
                    _ => return Err(self.rt("fonksiyon sabiti bekleniyordu (ic hata)")),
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
                                        "yakalanan yerel degisken hucre degil (ic hata)",
                                    ))
                                }
                            }
                        }
                        UpvalueSource::ParentUpvalue(i) => {
                            let Some(c) = parent_ups.get(i as usize) else {
                                return Err(self.rt("gecersiz upvalue (ic hata)"));
                            };
                            upvalues.push(c.clone());
                        }
                    }
                }
                self.stack.push(Value::Closure(Rc::new(Closure {
                    proto,
                    upvalues,
                    env,
                })));
            }
            OpCode::GetUpvalue(i) => {
                let fi = self.cur_frame_idx();
                let Some(cell) = self.frames[fi].upvalues.get(i as usize).cloned() else {
                    return Err(self.rt("gecersiz upvalue (ic hata)"));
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
                    .ok_or_else(|| self.rt("gecersiz upvalue (ic hata)"))?;
                let Some(cell) = self.frames[fi].upvalues.get(i as usize).cloned() else {
                    return Err(self.rt("gecersiz upvalue (ic hata)"));
                };
                let value = self.pop()?;
                if desc.is_val {
                    return Err(LullError::new(
                        ErrorKind::MutabilityError,
                        "sabit (val) degiskene atama yapilamaz",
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
                    _ => return Err(self.rt("sinif sabiti bekleniyordu (ic hata)")),
                };
                let total = class_def.fields.len() + class_def.methods.len();
                if self.stack.len() < total {
                    return Err(self.rt("yigin alt tasmasi (sinif)"));
                }
                let start = self.stack.len() - total;
                let popped = self.stack.split_off(start);
                let mut it = popped.into_iter();
                let mut fields = Vec::with_capacity(class_def.fields.len());
                let mut field_index = HashMap::new();
                for (i, fd) in class_def.fields.iter().enumerate() {
                    let Some(v) = it.next() else {
                        return Err(self.rt("eksik alan baslatici (ic hata)"));
                    };
                    let Value::Closure(cl) = v else {
                        return Err(self.rt("alan baslatici closure bekleniyordu (ic hata)"));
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
                        return Err(self.rt("eksik metot closure (ic hata)"));
                    };
                    let Value::Closure(cl) = v else {
                        return Err(self.rt("metot closure bekleniyordu (ic hata)"));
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
                    return Err(self.rt("yigin alt tasmasi (cagri)"));
                }
                let args = self.stack.split_off(self.stack.len() - argc);
                let callee = self.pop()?;
                return self.do_call(callee, args);
            }
            OpCode::Return => {
                let value = self.pop()?;
                let frame = self.frames.pop().ok_or_else(|| self.rt("cerceve yok"))?;
                self.stack.truncate(frame.base);
                while self
                    .handlers
                    .last()
                    .map_or(false, |h| h.frame_idx >= self.frames.len())
                {
                    self.handlers.pop();
                }
                // Değeri çağıranın yığınına bırak. İç içe `run_until` hedefe
                // ulaştıysa bu değeri geri alıp çağırana döndürür.
                self.stack.push(value.clone());
                return Ok(Step::Return(value));
            }
            OpCode::LoopDelay(slot) => {
                let idx = self.base() + slot as usize;
                let v = self
                    .stack
                    .get(idx)
                    .cloned()
                    .ok_or_else(|| self.rt("gecersiz loop gecikme slotu (ic hata)"))?;
                let Value::Number(n) = v else {
                    return Err(type_error("Number", &v));
                };
                if n.is_nan() || n.is_infinite() || n < 0.0 {
                    return Err(LullError::new(
                        ErrorKind::ValueError,
                        format!("loop gecikmesi negatif olamaz: {}", n),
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
                    return Err(self.rt("PopTry: aktif try yok (ic hata)"));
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
                    "sabit (val) degiskene atama yapilamaz",
                ));
            }
        }
        Ok(Step::Continue)
    }

    // ------------------------------------------------------------------
    // Çağrı / sınıf / üye / import
    // ------------------------------------------------------------------

    fn do_call(&mut self, callee: Value, args: Vec<Value>) -> Result<Step, LullError> {
        match callee {
            Value::Native(nf) => {
                let mut ctx = self.native_ctx();
                let result = (nf.func)(&mut ctx, &args)?;
                self.stack.push(result);
                Ok(Step::Continue)
            }
            Value::BoundNative(bn) => {
                let mut ctx = self.native_ctx();
                let result = stdlib::call_method(&mut ctx, &bn.receiver, bn.method, &args)?;
                self.stack.push(result);
                Ok(Step::Continue)
            }
            Value::Closure(cl) => {
                self.push_closure_frame(&cl, args)?;
                Ok(Step::Continue)
            }
            Value::BoundMethod(bm) => {
                self.push_method_frame(&bm, args)?;
                Ok(Step::Continue)
            }
            Value::Class(class) => self.construct_instance(&class, args),
            other => Err(self.type_err(format!(
                "cagrilabilir degil: {}",
                other.type_name()
            ))),
        }
    }

    fn push_closure_frame(
        &mut self,
        cl: &Rc<Closure>,
        args: Vec<Value>,
    ) -> Result<(), LullError> {
        let proto = cl.proto.clone();
        let argc = args.len();
        if argc < proto.min_arity as usize || argc > proto.arity as usize {
            return Err(self.arity_runtime_error(&proto.name, &proto, argc));
        }
        let base = self.stack.len();
        for a in args {
            self.stack.push(a);
        }
        // Eksik isteğe bağlı parametreler için `nil` doldur (varsayılan
        // değer prologu bu slotları okur). Gövde yerelleri ise bildirimleri
        // derlenirken operand yığınına itilir; burada önceden doldurulmaz.
        while self.stack.len() - base < proto.arity as usize {
            self.stack.push(Value::Nil);
        }
        let temps = init_temps(&proto);
        self.frames.push(CallFrame {
            proto,
            ip: 0,
            base,
            temps,
            env: cl.env.clone(),
            upvalues: cl.upvalues.clone(),
            class_ctx: None,
        });
        Ok(())
    }

    fn push_method_frame(
        &mut self,
        bm: &Rc<BoundMethod>,
        args: Vec<Value>,
    ) -> Result<(), LullError> {
        let proto = bm.closure.proto.clone();
        let argc = args.len();
        if argc < proto.min_arity as usize || argc > proto.arity as usize {
            return Err(self.arity_runtime_error(&proto.name, &proto, argc));
        }
        let base = self.stack.len();
        // Slot 0: self
        self.stack.push(Value::Instance(bm.receiver.clone()));
        for a in args {
            self.stack.push(a);
        }
        while self.stack.len() - base < 1 + proto.arity as usize {
            self.stack.push(Value::Nil);
        }
        let temps = init_temps(&proto);
        self.frames.push(CallFrame {
            proto,
            ip: 0,
            base,
            temps,
            env: bm.closure.env.clone(),
            upvalues: bm.closure.upvalues.clone(),
            class_ctx: Some(bm.class_id),
        });
        Ok(())
    }

    fn arity_runtime_error(&self, name: &str, proto: &FunctionProto, got: usize) -> LullError {
        let msg = if proto.min_arity == proto.arity {
            format!(
                "'{}' fonksiyonu tam olarak {} arguman bekler, verilen: {}",
                name, proto.arity, got
            )
        } else {
            format!(
                "'{}' fonksiyonu {}..{} arguman bekler, verilen: {}",
                name, proto.min_arity, proto.arity, got
            )
        };
        LullError::new(ErrorKind::RuntimeError, msg)
    }

    /// Alan başlatıcı veya `init` closure'ını bloklayarak çalıştırır.
    /// `Ok(None)` => hata dış `try` yakalayıcısına sarıldı (kontrol çağırana döner).
    fn call_ctor_closure(
        &mut self,
        closure: &Rc<Closure>,
        receiver: &Rc<Instance>,
        class_id: u64,
        args: Vec<Value>,
    ) -> Result<Option<Value>, LullError> {
        let proto = closure.proto.clone();
        let argc = args.len();
        if argc < proto.min_arity as usize || argc > proto.arity as usize {
            return Err(self.arity_runtime_error(&proto.name, &proto, argc));
        }
        let base = self.stack.len();
        self.stack.push(Value::Instance(receiver.clone()));
        let count = args.len();
        for a in args {
            self.stack.push(a);
        }
        let _ = count;
        while self.stack.len() - base < 1 + proto.arity as usize {
            self.stack.push(Value::Nil);
        }
        let temps = init_temps(&proto);
        let target = self.frames.len();
        self.frames.push(CallFrame {
            proto,
            ip: 0,
            base,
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

    fn construct_instance(
        &mut self,
        class: &Rc<ClassValue>,
        args: Vec<Value>,
    ) -> Result<Step, LullError> {
        let instance = Rc::new(Instance {
            class: class.clone(),
            fields: RefCell::new(HashMap::new()),
        });
        // 1) Alan başlatıcıları sırayla çalıştır.
        for fd in &class.fields {
            let Some(v) = self.call_ctor_closure(&fd.init, &instance, class.id, Vec::new())?
            else {
                return Ok(Step::Continue);
            };
            instance.fields.borrow_mut().insert(fd.name.clone(), v);
        }
        // 2) init varsa çağır.
        if let Some(md) = class.methods.get("init") {
            match self.call_ctor_closure(&md.closure, &instance, class.id, args)? {
                Some(_) => {}
                None => return Ok(Step::Continue),
            }
        } else if !args.is_empty() {
            return Err(self.rt(format!(
                "'{}' sinifi {} arguman kabul etmiyor (init yok)",
                class.name,
                args.len()
            )));
        }
        self.stack.push(Value::Instance(instance));
        Ok(Step::Continue)
    }

    fn get_member(&mut self, object: Value, name: Rc<str>) -> Result<(), LullError> {
        match &object {
            Value::Table(t) => {
                if let Some(bound) = stdlib::builtin_member(&object, &name) {
                    self.stack.push(bound);
                } else {
                    let v = t.borrow().get(&Value::String(name))?;
                    self.stack.push(v);
                }
                Ok(())
            }
            Value::String(_) | Value::Number(_) | Value::Channel(_) | Value::Thread(_) => {
                if let Some(bound) = stdlib::builtin_member(&object, &name) {
                    self.stack.push(bound);
                    Ok(())
                } else {
                    Err(self.type_err(format!(
                        "{} uzerinde '{}' uyesi yok",
                        object.type_name(),
                        name
                    )))
                }
            }
            Value::Instance(inst) => {
                let class = &inst.class;
                if let Some(&fi) = class.field_index.get(&*name) {
                    let fd = &class.fields[fi];
                    if !fd.is_public {
                        let allowed = self
                            .frames
                            .last()
                            .map(|f| f.class_ctx == Some(class.id))
                            .unwrap_or(false);
                        if !allowed {
                            return Err(LullError::new(
                                ErrorKind::AccessError,
                                format!("ozel alana erisim: {}", name),
                            ));
                        }
                    }
                    let v = inst
                        .fields
                        .borrow()
                        .get(&*name)
                        .cloned()
                        .unwrap_or(Value::Nil);
                    self.stack.push(v);
                    return Ok(());
                }
                if let Some(md) = class.methods.get(&*name) {
                    if !md.is_public {
                        let allowed = self
                            .frames
                            .last()
                            .map(|f| f.class_ctx == Some(class.id))
                            .unwrap_or(false);
                        if !allowed {
                            return Err(LullError::new(
                                ErrorKind::AccessError,
                                format!("ozel metoda erisim: {}", name),
                            ));
                        }
                    }
                    self.stack.push(Value::BoundMethod(Rc::new(BoundMethod {
                        receiver: inst.clone(),
                        closure: md.closure.clone(),
                        class_id: class.id,
                    })));
                    return Ok(());
                }
                Err(self.rt(format!(
                    "'{}' uzerinde '{}' uyesi yok",
                    class.name, name
                )))
            }
            _ => Err(self.type_err(format!(
                "{} uzerinde uye erisimi yapilamaz",
                object.type_name()
            ))),
        }
    }

    fn set_member(&mut self, object: Value, name: Rc<str>, value: Value) -> Result<(), LullError> {
        match object {
            Value::Table(t) => {
                t.borrow_mut().set(Value::String(name), value)?;
                Ok(())
            }
            Value::Instance(inst) => {
                let allowed = self
                    .frames
                    .last()
                    .map(|f| f.class_ctx == Some(inst.class.id))
                    .unwrap_or(false);
                let class = &inst.class;
                let Some(&fi) = class.field_index.get(&*name) else {
                    return Err(self.rt(format!(
                        "'{}' uzerinde '{}' alani yok",
                        class.name, name
                    )));
                };
                let fd = &class.fields[fi];
                if !fd.is_public && !allowed {
                    return Err(LullError::new(
                        ErrorKind::AccessError,
                        format!("ozel alana erisim: {}", name),
                    ));
                }
                if fd.is_val {
                    return Err(LullError::new(
                        ErrorKind::MutabilityError,
                        "sabit (val) alana atama yapilamaz",
                    ));
                }
                if let Some(tag) = fd.type_tag {
                    check_type(tag, &value)?;
                }
                inst.fields
                    .borrow_mut()
                    .insert(Arc::from(&*name), value);
                Ok(())
            }
            other => Err(self.type_err(format!(
                "{} uzerinde uye atanamaz",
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
                    format!("modul cozumlenemedi '{}': {}", target, e),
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
                        format!("dongusel import tespit edildi: {}", resolved),
                    ));
                }
            }
        }
        let source = self.host.load_module(&resolved).map_err(|e| {
            LullError::new(
                ErrorKind::ImportError,
                format!("modul yuklenemedi '{}': {}", resolved, e),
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
            temps,
            env: env.clone(),
            upvalues: Vec::new(),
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

fn init_temps(proto: &FunctionProto) -> Vec<TempState> {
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
            "tip uyusmazligi: {} bekleniyordu, bulunan: {}",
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
                    format!("{} negatif olmayan tam sayi veya nil olmalidir", what),
                ))
            } else {
                Ok(Some(*n as u32))
            }
        }
        other => Err(LullError::new(
            ErrorKind::TypeError,
            format!(
                "{} Number veya nil olmalidir, bulunan: {}",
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
                    format!("{} tam sayi veya nil olmalidir", what),
                ))
            } else {
                Ok(Some(*n as i64))
            }
        }
        other => Err(LullError::new(
            ErrorKind::TypeError,
            format!(
                "{} Number veya nil olmalidir, bulunan: {}",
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
