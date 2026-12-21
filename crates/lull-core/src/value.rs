//! `lull` çalışma zamanı değerleri.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

use crate::ast::TypeTag;
use crate::bytecode::FunctionProto;
use crate::error::{ErrorKind, LullError};
use crate::host::Host;
use crate::table::Table;
use crate::task::{ChannelHandle, ThreadHandle};

/// `task.spawn` / `task.thread` için thread üretici kapanışı.
pub type ThreadFactory = dyn Fn(&Value, &[Value]) -> Result<Value, LullError> + Send + Sync;

/// Native fonksiyon çağrısı sırasında sağlanan bağlam.
pub struct NativeCtx {
    /// Dış dünya köprüsü.
    pub host: Arc<dyn Host>,
    /// Çağıran kaynak dosya adı.
    pub source_name: Arc<str>,
    /// Thread üretici (yalnızca VM tarafından sağlanır).
    pub thread_factory: Option<Arc<ThreadFactory>>,
}

impl NativeCtx {
    /// Kaynak dosya adını (eski `Rc` bekleyen kod için) döndürür.
    pub fn source_rc(&self) -> Rc<str> {
        Rc::from(&*self.source_name)
    }
}

/// Native fonksiyon gövdesi.
pub type NativeFn =
    dyn Fn(&mut NativeCtx, &[Value]) -> Result<Value, LullError> + Send + Sync;

/// Global olarak kayıtlı (veya Engine'e kaydedilmiş) native fonksiyon.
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

/// Yerleşik metot türleri (String / Number / Table).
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

/// Alıcıya bağlı yerleşik metot (`veri.len()` gibi).
pub struct BoundNative {
    pub receiver: Value,
    pub method: MethodKind,
}

/// `for k, v in pairs(tbl)` yineleyicisi: girişte alınan snapshot üzerinde ilerler.
pub struct PairIter {
    pub keys: Vec<Value>,
    pub values: Vec<Value>,
    pub index: usize,
}

/// Global değişken yuvası.
#[derive(Debug, Clone)]
pub struct GlobalSlot {
    pub value: Value,
    pub is_val: bool,
    pub type_tag: Option<TypeTag>,
}

/// Global `temp` kotası.
#[derive(Debug, Clone, Copy)]
pub struct GlobalTemp {
    pub read: Option<u32>,
    pub write: Option<u32>,
    pub is_val: bool,
}

/// Bir modül/çalışma biriminin global ortamı (izole VM'e aittir).
#[derive(Debug, Default)]
pub struct GlobalEnv {
    pub globals: HashMap<Rc<str>, GlobalSlot>,
    pub global_temps: HashMap<Rc<str>, GlobalTemp>,
}

impl GlobalEnv {
    pub fn new() -> Self {
        Self::default()
    }
}

/// Derlenmiş closure: prototip + yakalanan hücreler + tanımlandığı global ortam.
pub struct Closure {
    pub proto: Arc<FunctionProto>,
    pub upvalues: Vec<Rc<RefCell<Value>>>,
    pub env: Rc<RefCell<GlobalEnv>>,
}

impl fmt::Debug for Closure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Closure({})", self.proto.name)
    }
}

/// Bir sınıfın alan tanımı (çalışma zamanı).
#[derive(Clone)]
pub struct FieldDef {
    pub name: Arc<str>,
    pub is_public: bool,
    pub is_val: bool,
    pub type_tag: Option<TypeTag>,
    /// Alan başlatıcı: `self` slot 0'da, parametresiz gizli closure.
    pub init: Rc<Closure>,
}

impl fmt::Debug for FieldDef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FieldDef({})", self.name)
    }
}

/// Sınıf metodu (çalışma zamanı).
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

/// Çalışma zamanı sınıf değeri.
pub struct ClassValue {
    pub id: u64,
    pub name: Arc<str>,
    pub fields: Vec<FieldDef>,
    pub field_index: HashMap<Arc<str>, usize>,
    pub methods: HashMap<Arc<str>, MethodDef>,
}

impl fmt::Debug for ClassValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ClassValue({}#{})", self.name, self.id)
    }
}

/// Sınıf örneği.
pub struct Instance {
    pub class: Rc<ClassValue>,
    pub fields: RefCell<HashMap<Arc<str>, Value>>,
}

impl fmt::Debug for Instance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Instance({})", self.class.name)
    }
}

/// Bir örneğe bağlı metot referansı (`p.hasarAl`).
pub struct BoundMethod {
    pub receiver: Rc<Instance>,
    pub closure: Rc<Closure>,
    /// Metodun tanımlı olduğu sınıf (private erişim bağlamı).
    pub class_id: u64,
}

impl fmt::Debug for BoundMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BoundMethod({})", self.closure.proto.name)
    }
}

/// Çalışma zamanı değeri.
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
    /// Closure tarafından yakalanan paylaşımlı yerel hücre.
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

    /// SPEC §3 tip adı (`typeof` sonucu).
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

    /// SPEC §14.1: yalnızca `nil` ve `false` yanlıştır.
    pub fn truthy(&self) -> bool {
        !matches!(self, Value::Nil | Value::Bool(false))
    }

    /// Tip duyarlı eşitlik (SPEC §7 `==`).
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

    /// Kullanıcıya gösterilecek metin (SPEC §14.1 `print`/`toString`).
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

    /// Opsiyonel tip etiketiyle uyumlu mu? (`Any` her şeyle uyumlu.)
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

/// Number gösterimi: tam sayı değerli ve `|x| < 1e15` ise ondalıksız (`-0.0` → `0`).
pub fn format_number(n: f64) -> String {
    if n.is_finite() && n.fract() == 0.0 && n.abs() < 1e15 {
        if n == 0.0 {
            "0".to_string()
        } else {
            format!("{}", n as i64)
        }
    } else {
        format!("{}", n)
    }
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

/// Tip uyuşmazlığı `TypeError` üretir.
pub fn type_error(expected: &str, got: &Value) -> LullError {
    LullError::new(
        ErrorKind::TypeError,
        format!("{} bekleniyordu, bulunan: {}", expected, got.type_name()),
    )
}
