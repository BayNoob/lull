//! `lull` runtime values.

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

use crate::ast::TypeTag;
use crate::bytecode::FunctionProto;
use crate::error::{ErrorKind, LullError};
use crate::fxhash::FxHashMap;
use crate::host::Host;
use crate::table::Table;
use crate::task::{ChannelHandle, ThreadHandle};

/// Thread factory closure for `task.spawn` / `task.thread`.
pub type ThreadFactory = dyn Fn(&Value, &[Value]) -> Result<Value, LullError> + Send + Sync;

/// Context provided during a native function call.
pub struct NativeCtx {
    /// Bridge to the outside world.
    pub host: Arc<dyn Host>,
    /// Name of the calling source file.
    pub source_name: Arc<str>,
    /// Thread factory (provided only by the VM).
    pub thread_factory: Option<Arc<ThreadFactory>>,
}

impl NativeCtx {
    /// Returns the source file name (for code that still expects an `Rc`).
    pub fn source_rc(&self) -> Rc<str> {
        Rc::from(&*self.source_name)
    }
}

/// Native function body.
pub type NativeFn =
    dyn Fn(&mut NativeCtx, &[Value]) -> Result<Value, LullError> + Send + Sync;

/// A native function registered globally (or with the Engine).
pub struct NativeFunction {
    pub name: Arc<str>,
    pub func: Arc<NativeFn>,
}

impl NativeFunction {
    pub fn new(
        name: impl Into<Arc<str>>,
        func: impl Fn(&mut NativeCtx, &[Value]) -> Result<Value, LullError> + Send + Sync + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            func: Arc::new(func),
        }
    }
}

impl fmt::Debug for NativeFunction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NativeFunction({})", self.name)
    }
}

/// Built-in method kinds (String / Number / Table).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MethodKind {
    StrLen,
    StrUpper,
    StrLower,
    StrTrim,
    StrContains,
    NumToString,
    NumFloor,
    NumCeil,
    NumAbs,
    TblLen,
    TblPush,
    TblPop,
    TblHasKey,
    TblRemove,
    ChannelSend,
    ChannelRecv,
    ChannelTryRecv,
    ThreadStart,
    ThreadJoin,
    ThreadCancel,
    ThreadStatus,
}

impl MethodKind {
    pub fn name(&self) -> &'static str {
        match self {
            MethodKind::StrLen => "len",
            MethodKind::StrUpper => "upper",
            MethodKind::StrLower => "lower",
            MethodKind::StrTrim => "trim",
            MethodKind::StrContains => "contains",
            MethodKind::NumToString => "toString",
            MethodKind::NumFloor => "floor",
            MethodKind::NumCeil => "ceil",
            MethodKind::NumAbs => "abs",
            MethodKind::TblLen => "len",
            MethodKind::TblPush => "push",
            MethodKind::TblPop => "pop",
            MethodKind::TblHasKey => "hasKey",
            MethodKind::TblRemove => "remove",
            MethodKind::ChannelSend => "send",
            MethodKind::ChannelRecv => "recv",
            MethodKind::ChannelTryRecv => "tryRecv",
            MethodKind::ThreadStart => "start",
            MethodKind::ThreadJoin => "join",
            MethodKind::ThreadCancel => "cancel",
            MethodKind::ThreadStatus => "status",
        }
    }
}

/// Built-in method bound to a receiver (like `data.len()`).
pub struct BoundNative {
    pub receiver: Value,
    pub method: MethodKind,
}

/// `for k, v in pairs(tbl)` iterator: walks the snapshot taken at entry.
pub struct PairIter {
    pub keys: Vec<Value>,
    pub values: Vec<Value>,
    pub index: usize,
}

/// Global variable slot.
#[derive(Debug, Clone)]
pub struct GlobalSlot {
    pub value: Value,
    pub is_val: bool,
    pub type_tag: Option<TypeTag>,
    /// True when the global has `temp` quota tracking (avoids a second map lookup).
    pub is_temp: bool,
}

/// Global `temp` quota.
#[derive(Debug, Clone, Copy)]
pub struct GlobalTemp {
    pub read: Option<u32>,
    pub write: Option<u32>,
    pub is_val: bool,
}

/// Global environment of one module/execution unit (owned by an isolated VM).
/// Values live in a flat slot vector; `globals` maps names to their slot.
#[derive(Debug, Default)]
pub struct GlobalEnv {
    pub slots: Vec<GlobalSlot>,
    pub globals: FxHashMap<Rc<str>, usize>,
    pub global_temps: FxHashMap<Rc<str>, GlobalTemp>,
}

impl GlobalEnv {
    pub fn new() -> Self {
        Self::default()
    }

    /// Looks up a global slot by name.
    #[inline]
    pub fn get_slot(&self, name: &str) -> Option<&GlobalSlot> {
        self.globals.get(name).map(|&i| &self.slots[i])
    }

    /// Mutable slot lookup by name.
    #[inline]
    pub fn get_slot_mut(&mut self, name: &str) -> Option<&mut GlobalSlot> {
        match self.globals.get(name) {
            Some(&i) => Some(&mut self.slots[i]),
            None => None,
        }
    }
}

/// Compiled closure: prototype + captured cells + the global environment where it was defined.
pub struct Closure {
    pub proto: Arc<FunctionProto>,
    /// Shared so call frames can reference the captured cells without cloning a `Vec`.
    pub upvalues: Rc<[Rc<RefCell<Value>>]>,
    pub env: Rc<RefCell<GlobalEnv>>,
}

impl fmt::Debug for Closure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Closure({})", self.proto.name)
    }
}

/// Field definition of a class (runtime).
#[derive(Clone)]
pub struct FieldDef {
    pub name: Arc<str>,
    pub is_public: bool,
    pub is_val: bool,
    pub type_tag: Option<TypeTag>,
    /// Field initializer: a hidden zero-parameter closure with `self` in slot 0.
    pub init: Rc<Closure>,
}

impl fmt::Debug for FieldDef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FieldDef({})", self.name)
    }
}

/// Class method (runtime).
#[derive(Clone)]
pub struct MethodDef {
    pub name: Arc<str>,
    pub is_public: bool,
    pub closure: Rc<Closure>,
}

impl fmt::Debug for MethodDef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MethodDef({})", self.name)
    }
}

/// Runtime class value.
pub struct ClassValue {
    pub id: u64,
    pub name: Arc<str>,
    pub fields: Vec<FieldDef>,
    pub field_index: FxHashMap<Arc<str>, usize>,
    pub methods: FxHashMap<Arc<str>, MethodDef>,
}

impl fmt::Debug for ClassValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ClassValue({}#{})", self.name, self.id)
    }
}

/// Class instance. Field values are stored in a flat `Vec` indexed by the
/// class's `field_index` slot (no per-access string hashing or allocation).
pub struct Instance {
    pub class: Rc<ClassValue>,
    pub fields: RefCell<Vec<Value>>,
}

impl fmt::Debug for Instance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Instance({})", self.class.name)
    }
}

/// A method reference bound to an instance (`p.takeDamage`).
pub struct BoundMethod {
    pub receiver: Rc<Instance>,
    pub closure: Rc<Closure>,
    /// The class where the method is defined (private access context).
    pub class_id: u64,
}

impl fmt::Debug for BoundMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BoundMethod({})", self.closure.proto.name)
    }
}

/// Runtime value.
#[derive(Clone)]
pub enum Value {
    Nil,
    Bool(bool),
    Number(f64),
    String(Rc<str>),
    Table(Rc<RefCell<Table>>),
    Native(Arc<NativeFunction>),
    BoundNative(Rc<BoundNative>),
    Iter(Rc<RefCell<PairIter>>),
    /// Shared local cell captured by a closure.
    Cell(Rc<RefCell<Value>>),
    Closure(Rc<Closure>),
    BoundMethod(Rc<BoundMethod>),
    Class(Rc<ClassValue>),
    Instance(Rc<Instance>),
    Thread(Rc<ThreadHandle>),
    Channel(Rc<ChannelHandle>),
}

impl Value {
    pub fn from_str(s: &str) -> Value {
        Value::String(Rc::from(s))
    }

    pub fn from_string(s: String) -> Value {
        Value::String(Rc::from(s.as_str()))
    }

    /// SPEC §3 type name (`typeof` result).
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Nil => "nil",
            Value::Bool(_) => "Boolean",
            Value::Number(_) => "Number",
            Value::String(_) => "String",
            Value::Table(_) => "Table",
            Value::Native(_) | Value::BoundNative(_) | Value::Closure(_) | Value::BoundMethod(_) => {
                "Function"
            }
            Value::Iter(_) => "Iterator",
            Value::Cell(_) => "Cell",
            Value::Class(_) => "Class",
            Value::Instance(_) => "Instance",
            Value::Thread(_) => "Thread",
            Value::Channel(_) => "Channel",
        }
    }

    /// SPEC §14.1: only `nil` and `false` are falsy.
    pub fn truthy(&self) -> bool {
        !matches!(self, Value::Nil | Value::Bool(false))
    }

    /// Type-aware equality (SPEC §7 `==`).
    pub fn eq_value(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Nil, Value::Nil) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Number(a), Value::Number(b)) => a == b,
            (Value::String(a), Value::String(b)) => a == b,
            (Value::Table(a), Value::Table(b)) => Rc::ptr_eq(a, b),
            (Value::Native(a), Value::Native(b)) => Arc::ptr_eq(a, b),
            (Value::BoundNative(a), Value::BoundNative(b)) => Rc::ptr_eq(a, b),
            (Value::Iter(a), Value::Iter(b)) => Rc::ptr_eq(a, b),
            (Value::Cell(a), Value::Cell(b)) => Rc::ptr_eq(a, b),
            (Value::Closure(a), Value::Closure(b)) => Rc::ptr_eq(a, b),
            (Value::BoundMethod(a), Value::BoundMethod(b)) => Rc::ptr_eq(a, b),
            (Value::Class(a), Value::Class(b)) => Rc::ptr_eq(a, b),
            (Value::Instance(a), Value::Instance(b)) => Rc::ptr_eq(a, b),
            (Value::Thread(a), Value::Thread(b)) => Rc::ptr_eq(a, b),
            (Value::Channel(a), Value::Channel(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// Shared text for `toString` / `Number.toString`: builds the `Rc<str>` directly
    /// (a single allocation for integer numbers, no intermediate `String`).
    pub fn to_display_rc(&self) -> Rc<str> {
        match self {
            Value::Number(n)
                if n.is_finite() && n.fract() == 0.0 && n.abs() < 1e15 =>
            {
                let mut buf = [0u8; 20];
                let len = write_int(&mut buf, *n as i64);
                if let Ok(s) = std::str::from_utf8(&buf[..len]) {
                    return Rc::from(s);
                }
                Rc::from(format_number(*n).as_str())
            }
            Value::String(s) => s.clone(),
            other => Rc::from(other.to_display_string().as_str()),
        }
    }

    /// Text shown to the user (SPEC §14.1 `print`/`toString`).
    pub fn to_display_string(&self) -> String {
        match self {
            Value::Nil => "nil".to_string(),
            Value::Bool(true) => "true".to_string(),
            Value::Bool(false) => "false".to_string(),
            Value::Number(n) => format_number(*n),
            Value::String(s) => s.to_string(),
            Value::Table(_) => "<Table>".to_string(),
            Value::Native(_) | Value::BoundNative(_) | Value::Closure(_) | Value::BoundMethod(_) => {
                "<Function>".to_string()
            }
            Value::Iter(_) => "<Iterator>".to_string(),
            Value::Cell(_) => "<Cell>".to_string(),
            Value::Class(_) => "<Class>".to_string(),
            Value::Instance(_) => "<Instance>".to_string(),
            Value::Thread(_) => "<Thread>".to_string(),
            Value::Channel(_) => "<Channel>".to_string(),
        }
    }

    /// Does the value match the optional type tag? (`Any` matches everything.)
    pub fn matches_type(&self, tag: TypeTag) -> bool {
        match tag {
            TypeTag::Any => true,
            TypeTag::Number => matches!(self, Value::Number(_)),
            TypeTag::String => matches!(self, Value::String(_)),
            TypeTag::Boolean => matches!(self, Value::Bool(_)),
            TypeTag::Table => matches!(self, Value::Table(_)),
            TypeTag::Function => matches!(
                self,
                Value::Native(_) | Value::BoundNative(_) | Value::Closure(_) | Value::BoundMethod(_)
            ),
            TypeTag::Class => matches!(self, Value::Class(_)),
            TypeTag::Instance => matches!(self, Value::Instance(_)),
            TypeTag::Thread => matches!(self, Value::Thread(_)),
            TypeTag::Channel => matches!(self, Value::Channel(_)),
            TypeTag::Nil => matches!(self, Value::Nil),
        }
    }
}

/// Writes an integer (`|n| < 1e15`) in decimal into `buf`, returning the byte length.
/// The digits are placed at the front of the buffer.
fn write_int(buf: &mut [u8; 20], n: i64) -> usize {
    let mut tmp = [0u8; 20];
    let mut i = tmp.len();
    let neg = n < 0;
    let mut m = if neg { (-n) as u64 } else { n as u64 };
    loop {
        i -= 1;
        tmp[i] = b'0' + (m % 10) as u8;
        m /= 10;
        if m == 0 {
            break;
        }
    }
    if neg {
        i -= 1;
        tmp[i] = b'-';
    }
    let len = tmp.len() - i;
    buf[..len].copy_from_slice(&tmp[i..]);
    len
}

/// Number formatting: integer-valued and `|x| < 1e15` prints without a decimal point (`-0.0` → `0`).
pub fn format_number(n: f64) -> String {
    if n.is_finite() && n.fract() == 0.0 && n.abs() < 1e15 {
        // Fast integer path: stack buffer instead of `format!`.
        let mut buf = [0u8; 20];
        let len = write_int(&mut buf, n as i64);
        if let Ok(s) = std::str::from_utf8(&buf[..len]) {
            return s.to_string();
        }
    }
    format!("{}", n)
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Nil => f.write_str("Nil"),
            Value::Bool(b) => write!(f, "Bool({})", b),
            Value::Number(n) => write!(f, "Number({})", n),
            Value::String(s) => write!(f, "String({:?})", s),
            Value::Table(_) => f.write_str("Table(..)"),
            Value::Native(nf) => write!(f, "Native({})", nf.name),
            Value::BoundNative(bn) => write!(f, "BoundNative({})", bn.method.name()),
            Value::Iter(it) => {
                let it = it.borrow();
                write!(f, "Iter({}/{})", it.index, it.keys.len())
            }
            Value::Cell(c) => {
                let v = c.try_borrow();
                match v {
                    Ok(v) => write!(f, "Cell({:?})", *v),
                    Err(_) => f.write_str("Cell(<borrowed>)"),
                }
            }
            Value::Closure(c) => write!(f, "Closure({})", c.proto.name),
            Value::BoundMethod(bm) => write!(f, "BoundMethod({})", bm.closure.proto.name),
            Value::Class(c) => write!(f, "Class({}#{})", c.name, c.id),
            Value::Instance(i) => write!(f, "Instance({})", i.class.name),
            Value::Thread(_) => f.write_str("Thread(..)"),
            Value::Channel(_) => f.write_str("Channel(..)"),
        }
    }
}

/// A type mismatch raises `TypeError`.
pub fn type_error(expected: &str, got: &Value) -> LullError {
    LullError::new(
        ErrorKind::TypeError,
        format!("expected {}, found: {}", expected, got.type_name()),
    )
}
