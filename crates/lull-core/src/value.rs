//! `lull` runtime values.
//!
//! On 64-bit targets `Value` is an 8-byte NaN-boxed word (SPEC §3 types).
//! Numbers are stored as raw IEEE-754 `f64` bits (all NaNs are canonicalized
//! so a computed NaN can never spoof a tag). Everything else is a tagged
//! pointer: the top 12 bits are `0xFFF`, the next 4 bits are the tag and the
//! low 48 bits are the heap pointer.
//!
//! The unsafe code in this file is the NaN-boxing itself (pointer boxing and
//! refcount management in `Clone`/`Drop`); no other module uses `unsafe`.

#![allow(unsafe_code)]

use std::cell::RefCell;
use std::fmt;
use std::ops::Deref;
use std::rc::Rc;
use std::sync::Arc;

use crate::ast::{TypeRef, TypeTag};
use crate::bytecode::FunctionProto;
use crate::error::{ErrorKind, LullError};
use crate::fxhash::FxHashMap;
use crate::host::Host;
use crate::table::Table;
use crate::task::{ChannelHandle, ThreadHandle};

/// Thread factory closure for `task.spawn` / `task.thread`.
/// The third argument is `true` for `task.spawn` (start immediately) and
/// `false` for `task.thread` (leave the handle `"ready"`).
pub type ThreadFactory =
    dyn Fn(&Value, &[Value], bool) -> Result<Value, LullError> + Send + Sync;

/// Small bounded cache of `toString` results for integer Numbers. It lives in
/// the VM-owned [`NativeCtx`], so repeated conversions of the same integer
/// reuse the string instead of allocating and formatting again.
pub(crate) struct IntStrCache {
    entries: FxHashMap<i64, Value>,
}

impl IntStrCache {
    pub(crate) fn new() -> Self {
        Self {
            entries: FxHashMap::default(),
        }
    }

    #[inline]
    pub(crate) fn get_or_insert(&mut self, n: i64, make: impl FnOnce() -> Value) -> Value {
        if let Some(v) = self.entries.get(&n) {
            return v.clone();
        }
        let v = make();
        if self.entries.len() >= 4096 {
            self.entries.clear();
        }
        self.entries.insert(n, v.clone());
        v
    }
}

/// Per-VM `SplitMix64` pseudo-random generator state (pure Rust, zero crates).
pub(crate) struct RngState {
    state: u64,
}

impl RngState {
    pub(crate) fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// Sets a deterministic seed for the current VM.
    pub(crate) fn seed(&mut self, seed: u64) {
        self.state = seed;
    }

    /// Next 64-bit pseudo-random word.
    pub(crate) fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform float in `[0, 1)` (53 bits of precision).
    pub(crate) fn next_f64(&mut self) -> f64 {
        const SCALE: f64 = 1.0 / ((1u64 << 53) as f64);
        ((self.next_u64() >> 11) as f64) * SCALE
    }

    /// Uniform integer in `[0, span)` without modulo bias (`span > 0`).
    pub(crate) fn next_below(&mut self, span: u64) -> u64 {
        if span <= 1 {
            return 0;
        }
        let limit = u64::MAX - (u64::MAX % span);
        loop {
            let v = self.next_u64();
            if v < limit {
                return v % span;
            }
        }
    }
}

/// Context provided during a native function call.
pub struct NativeCtx {
    /// Bridge to the outside world.
    pub host: Arc<dyn Host>,
    /// Name of the calling source file.
    pub source_name: Arc<str>,
    /// Thread factory (provided only by the VM).
    pub thread_factory: Option<Arc<ThreadFactory>>,
    /// VM-owned integer `toString` cache (internal, never exposed to scripts).
    pub(crate) int_cache: Rc<RefCell<IntStrCache>>,
    /// VM-owned PRNG state for `random` (each VM / thread is seeded separately).
    pub(crate) rng: RngState,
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
    StrSplit,
    StrSlice,
    StrReplace,
    StrStartsWith,
    StrEndsWith,
    NumToString,
    NumFloor,
    NumCeil,
    NumAbs,
    TblLen,
    TblPush,
    TblPop,
    TblHasKey,
    TblRemove,
    TblJoin,
    TblReverse,
    TblCopy,
    TblSort,
    ChannelSend,
    ChannelRecv,
    ChannelTryRecv,
    ThreadStart,
    ThreadJoin,
    ThreadCancel,
    ThreadStatus,
    ThreadError,
}

impl MethodKind {
    pub fn name(&self) -> &'static str {
        match self {
            MethodKind::StrLen => "len",
            MethodKind::StrUpper => "upper",
            MethodKind::StrLower => "lower",
            MethodKind::StrTrim => "trim",
            MethodKind::StrContains => "contains",
            MethodKind::StrSplit => "split",
            MethodKind::StrSlice => "slice",
            MethodKind::StrReplace => "replace",
            MethodKind::StrStartsWith => "startsWith",
            MethodKind::StrEndsWith => "endsWith",
            MethodKind::NumToString => "toString",
            MethodKind::NumFloor => "floor",
            MethodKind::NumCeil => "ceil",
            MethodKind::NumAbs => "abs",
            MethodKind::TblLen => "len",
            MethodKind::TblPush => "push",
            MethodKind::TblPop => "pop",
            MethodKind::TblHasKey => "hasKey",
            MethodKind::TblRemove => "remove",
            MethodKind::TblJoin => "join",
            MethodKind::TblReverse => "reverse",
            MethodKind::TblCopy => "copy",
            MethodKind::TblSort => "sort",
            MethodKind::ChannelSend => "send",
            MethodKind::ChannelRecv => "recv",
            MethodKind::ChannelTryRecv => "tryRecv",
            MethodKind::ThreadStart => "start",
            MethodKind::ThreadJoin => "join",
            MethodKind::ThreadCancel => "cancel",
            MethodKind::ThreadStatus => "status",
            MethodKind::ThreadError => "error",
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
    pub type_tag: Option<TypeRef>,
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
    /// Non-atomic handle inside a VM; thread hand-off converts to/from `Arc`.
    pub proto: Rc<FunctionProto>,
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
    pub type_tag: Option<TypeRef>,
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

// ----------------------------------------------------------------------
// String payload
// ----------------------------------------------------------------------

/// Thin-boxed string payload (`Rc<LStr>` is one pointer word, so it fits in a
/// NaN-boxed value). Wraps a non-atomic `Rc<str>` so conversions from an
/// existing `Rc<str>` are free.
pub struct LStr {
    rc: Rc<str>,
}

impl LStr {
    #[inline]
    pub fn from_rc(rc: Rc<str>) -> LStr {
        LStr { rc }
    }

    #[inline]
    pub fn rc(&self) -> &Rc<str> {
        &self.rc
    }

    #[inline]
    pub fn as_str(&self) -> &str {
        &self.rc
    }
}

impl Deref for LStr {
    type Target = str;
    #[inline]
    fn deref(&self) -> &str {
        &self.rc
    }
}

impl PartialEq for LStr {
    #[inline]
    fn eq(&self, other: &LStr) -> bool {
        *self.rc == *other.rc
    }
}

impl Eq for LStr {}

impl fmt::Display for LStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&*self.rc, f)
    }
}

impl fmt::Debug for LStr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&*self.rc, f)
    }
}

// ----------------------------------------------------------------------
// NaN boxing
// ----------------------------------------------------------------------

const TAG_SHIFT: u32 = 48;
const PTR_MASK: u64 = 0x0000_FFFF_FFFF_FFFF;
/// Top 12 bits of every boxed word.
const BOX_PREFIX: u64 = 0xFFF0_0000_0000_0000;
/// Any word with the top 16 bits >= this value is boxed (raw numbers never
/// are: all NaNs are canonicalized to `CANON_NAN`).
const BOX_THRESHOLD: u64 = 0xFFF0_0000_0000_0000;
/// Canonical (positive, quiet) NaN used for every computed NaN.
pub const CANON_NAN: u64 = 0x7FF8_0000_0000_0000;
/// IEEE-754 bits of negative infinity. Its top 16 bits (`0xFFF0`) equal the
/// boxed prefix with tag 0, so it aliases the `Nil` tag word unless handled
/// explicitly in `tag`/`is_number`/`as_number`; inline specials also carry
/// `INLINE_MARKER` so their words never equal these bits.
const NEG_INF_BITS: u64 = 0xFFF0_0000_0000_0000;
/// Non-zero payload bit set on inline special words (`Nil`/`False`/`True`/
/// `Empty`). Those tags have no heap pointer, so the low bit is free, and it
/// keeps their words distinct from `NEG_INF_BITS`.
const INLINE_MARKER: u64 = 1;

const T_NIL: u64 = 0;
const T_FALSE: u64 = 1;
const T_TRUE: u64 = 2;
const T_EMPTY: u64 = 3;
const T_STRING: u64 = 4;
const T_TABLE: u64 = 5;
const T_NATIVE: u64 = 6;
const T_BOUND_NATIVE: u64 = 7;
const T_ITER: u64 = 8;
const T_CELL: u64 = 9;
const T_CLOSURE: u64 = 10;
const T_BOUND_METHOD: u64 = 11;
const T_CLASS: u64 = 12;
const T_INSTANCE: u64 = 13;
const T_THREAD: u64 = 14;
const T_CHANNEL: u64 = 15;

#[inline(always)]
const fn tag_word(tag: u64) -> u64 {
    BOX_PREFIX | (tag << TAG_SHIFT)
}

#[inline(always)]
fn box_ptr<T>(tag: u64, ptr: *const T) -> Value {
    Value(tag_word(tag) | ((ptr as usize as u64) & PTR_MASK))
}

/// 8-byte NaN-boxed runtime value.
///
/// Variant-style constructors (`Value::Number(1.0)`, `Value::Table(t)`, ...)
/// are associated functions; pattern matching is done through [`View`]
/// (`value.view()`).
#[repr(transparent)]
pub struct Value(u64);

impl Value {
    // --- Copy-value constants ---
    #[allow(non_upper_case_globals)]
    pub const Nil: Value = Value(tag_word(T_NIL) | INLINE_MARKER);
    #[allow(non_upper_case_globals)]
    pub const False: Value = Value(tag_word(T_FALSE) | INLINE_MARKER);
    #[allow(non_upper_case_globals)]
    pub const True: Value = Value(tag_word(T_TRUE) | INLINE_MARKER);
    /// Internal hole marker for dense table arrays; never visible to scripts.
    #[allow(non_upper_case_globals)]
    pub(crate) const Empty: Value = Value(tag_word(T_EMPTY) | INLINE_MARKER);

    /// Constructs a Number value (canonicalizes every NaN).
    #[allow(non_snake_case)]
    #[inline(always)]
    pub fn Number(n: f64) -> Value {
        if n.is_nan() {
            Value(CANON_NAN)
        } else {
            Value(n.to_bits())
        }
    }

    #[allow(non_snake_case)]
    #[inline(always)]
    pub fn Bool(b: bool) -> Value {
        if b {
            Value::True
        } else {
            Value::False
        }
    }

    #[allow(non_snake_case)]
    #[inline]
    pub fn String(s: Rc<str>) -> Value {
        box_ptr(T_STRING, Rc::into_raw(Rc::new(LStr::from_rc(s))))
    }

    #[allow(non_snake_case)]
    #[inline]
    pub fn Table(t: Rc<RefCell<Table>>) -> Value {
        box_ptr(T_TABLE, Rc::into_raw(t))
    }

    #[allow(non_snake_case)]
    #[inline]
    pub fn Native(n: Arc<NativeFunction>) -> Value {
        box_ptr(T_NATIVE, Arc::into_raw(n))
    }

    #[allow(non_snake_case)]
    #[inline]
    pub fn BoundNative(b: Rc<BoundNative>) -> Value {
        box_ptr(T_BOUND_NATIVE, Rc::into_raw(b))
    }

    #[allow(non_snake_case)]
    #[inline]
    pub fn Iter(i: Rc<RefCell<PairIter>>) -> Value {
        box_ptr(T_ITER, Rc::into_raw(i))
    }

    #[allow(non_snake_case)]
    #[inline]
    pub fn Cell(c: Rc<RefCell<Value>>) -> Value {
        box_ptr(T_CELL, Rc::into_raw(c))
    }

    #[allow(non_snake_case)]
    #[inline]
    pub fn Closure(c: Rc<Closure>) -> Value {
        box_ptr(T_CLOSURE, Rc::into_raw(c))
    }

    #[allow(non_snake_case)]
    #[inline]
    pub fn BoundMethod(b: Rc<BoundMethod>) -> Value {
        box_ptr(T_BOUND_METHOD, Rc::into_raw(b))
    }

    #[allow(non_snake_case)]
    #[inline]
    pub fn Class(c: Rc<ClassValue>) -> Value {
        box_ptr(T_CLASS, Rc::into_raw(c))
    }

    #[allow(non_snake_case)]
    #[inline]
    pub fn Instance(i: Rc<Instance>) -> Value {
        box_ptr(T_INSTANCE, Rc::into_raw(i))
    }

    #[allow(non_snake_case)]
    #[inline]
    pub fn Thread(t: Rc<ThreadHandle>) -> Value {
        box_ptr(T_THREAD, Rc::into_raw(t))
    }

    #[allow(non_snake_case)]
    #[inline]
    pub fn Channel(c: Rc<ChannelHandle>) -> Value {
        box_ptr(T_CHANNEL, Rc::into_raw(c))
    }

    pub fn from_str(s: &str) -> Value {
        Value::String(Rc::from(s))
    }

    pub fn from_string(s: String) -> Value {
        Value::String(Rc::from(s.as_str()))
    }

    pub fn from_rc_str(s: Rc<str>) -> Value {
        Value::String(s)
    }

    /// Concatenates two strings into a `Value`. Short results are assembled in
    /// a stack buffer, avoiding an intermediate `String` heap allocation.
    #[inline]
    pub fn concat(a: &str, b: &str) -> Value {
        let total = a.len() + b.len();
        if total <= 64 {
            let mut buf = [0u8; 64];
            buf[..a.len()].copy_from_slice(a.as_bytes());
            buf[a.len()..total].copy_from_slice(b.as_bytes());
            if let Ok(s) = std::str::from_utf8(&buf[..total]) {
                return Value::String(Rc::from(s));
            }
        }
        let mut s = String::with_capacity(total);
        s.push_str(a);
        s.push_str(b);
        Value::from_string(s)
    }

    /// True when this value is a boxed closure handle.
    #[inline(always)]
    pub(crate) fn is_closure(&self) -> bool {
        Value::tag(self.0) == Some(T_CLOSURE)
    }

    /// Takes ownership of a boxed `Closure` handle without touching its
    /// refcount. Returns `None` (and drops the value) for any other kind.
    #[inline]
    pub(crate) fn into_closure(self) -> Option<Rc<Closure>> {
        if Value::tag(self.0) != Some(T_CLOSURE) {
            return None;
        }
        // SAFETY: the tag check above proves the payload is an `Rc<Closure>`
        // created by `Value::Closure`; `forget` transfers that strong count
        // into the returned `Rc` without a second increment.
        let p = unsafe { Value::ptr::<Closure>(self.0) };
        std::mem::forget(self);
        Some(unsafe { Rc::from_raw(p) })
    }

    // --- Raw word / tags ---

    #[inline(always)]
    fn tag(bits: u64) -> Option<u64> {
        // Negative infinity shares the `0xFFF0` box prefix (tag 0 = Nil):
        // treat its exact bit pattern as a raw number, never a boxed value.
        if bits >= BOX_THRESHOLD && bits != NEG_INF_BITS {
            Some((bits >> TAG_SHIFT) & 0xF)
        } else {
            None
        }
    }

    /// Pointer stored in a boxed value of tag `T`.
    #[inline(always)]
    unsafe fn ptr<T>(bits: u64) -> *const T {
        (bits & PTR_MASK) as usize as *const T
    }

    // --- Hot-path accessors (no `View` needed) ---

    #[inline(always)]
    pub fn is_number(&self) -> bool {
        self.0 < BOX_THRESHOLD || self.0 == NEG_INF_BITS
    }

    #[inline(always)]
    pub fn as_number(&self) -> Option<f64> {
        if self.0 < BOX_THRESHOLD || self.0 == NEG_INF_BITS {
            Some(f64::from_bits(self.0))
        } else {
            None
        }
    }

    #[inline(always)]
    pub fn is_nil(&self) -> bool {
        self.0 == Value::Nil.0
    }

    #[inline(always)]
    pub(crate) fn is_empty(&self) -> bool {
        self.0 == Value::Empty.0
    }

    // --- View (pattern matching) ---

    #[inline]
    pub fn view(&self) -> View<'_> {
        let bits = self.0;
        match Value::tag(bits) {
            None => View::Number(f64::from_bits(bits)),
            Some(t) => match t {
                T_NIL => View::Nil,
                T_FALSE => View::Bool(false),
                T_TRUE => View::Bool(true),
                T_EMPTY => View::Empty,
                T_STRING => View::String(unsafe { &*Value::ptr::<LStr>(bits) }),
                T_TABLE => View::Table(unsafe { &*Value::ptr::<RefCell<Table>>(bits) }),
                T_NATIVE => View::Native(unsafe { &*Value::ptr::<NativeFunction>(bits) }),
                T_BOUND_NATIVE => {
                    View::BoundNative(unsafe { &*Value::ptr::<BoundNative>(bits) })
                }
                T_ITER => View::Iter(unsafe { &*Value::ptr::<RefCell<PairIter>>(bits) }),
                T_CELL => View::Cell(unsafe { &*Value::ptr::<RefCell<Value>>(bits) }),
                T_CLOSURE => View::Closure(unsafe { &*Value::ptr::<Closure>(bits) }),
                T_BOUND_METHOD => {
                    View::BoundMethod(unsafe { &*Value::ptr::<BoundMethod>(bits) })
                }
                T_CLASS => View::Class(unsafe { &*Value::ptr::<ClassValue>(bits) }),
                T_INSTANCE => View::Instance(unsafe { &*Value::ptr::<Instance>(bits) }),
                T_THREAD => View::Thread(unsafe { &*Value::ptr::<ThreadHandle>(bits) }),
                _ => View::Channel(unsafe { &*Value::ptr::<ChannelHandle>(bits) }),
            },
        }
    }

    /// SPEC §3 type name (`typeof` result).
    pub fn type_name(&self) -> &'static str {
        match self.view() {
            View::Nil => "nil",
            View::Bool(_) => "Boolean",
            View::Number(_) => "Number",
            View::String(_) => "String",
            View::Table(_) => "Table",
            View::Native(_) | View::BoundNative(_) | View::Closure(_) | View::BoundMethod(_) => {
                "Function"
            }
            View::Iter(_) => "Iterator",
            View::Cell(_) => "Cell",
            View::Class(_) => "Class",
            View::Instance(_) => "Instance",
            View::Thread(_) => "Thread",
            View::Channel(_) => "Channel",
            View::Empty => "Empty",
        }
    }

    /// SPEC §14.1: only `nil` and `false` are falsy.
    #[inline]
    pub fn truthy(&self) -> bool {
        self.0 != Value::Nil.0 && self.0 != Value::False.0
    }

    /// Type-aware equality (SPEC §7 `==`).
    pub fn eq_value(&self, other: &Value) -> bool {
        match (self.view(), other.view()) {
            (View::Nil, View::Nil) => true,
            (View::Bool(a), View::Bool(b)) => a == b,
            (View::Number(a), View::Number(b)) => a == b,
            (View::String(a), View::String(b)) => a == b,
            (View::Table(a), View::Table(b)) => std::ptr::eq(a, b),
            (View::Native(a), View::Native(b)) => std::ptr::eq(a, b),
            (View::BoundNative(a), View::BoundNative(b)) => std::ptr::eq(a, b),
            (View::Iter(a), View::Iter(b)) => std::ptr::eq(a, b),
            (View::Cell(a), View::Cell(b)) => std::ptr::eq(a, b),
            (View::Closure(a), View::Closure(b)) => std::ptr::eq(a, b),
            (View::BoundMethod(a), View::BoundMethod(b)) => std::ptr::eq(a, b),
            (View::Class(a), View::Class(b)) => std::ptr::eq(a, b),
            (View::Instance(a), View::Instance(b)) => std::ptr::eq(a, b),
            (View::Thread(a), View::Thread(b)) => std::ptr::eq(a, b),
            (View::Channel(a), View::Channel(b)) => std::ptr::eq(a, b),
            _ => false,
        }
    }

    /// Shared text for `toString` / `Number.toString`: builds the `Rc<str>` directly
    /// (a single allocation for integer numbers, no intermediate `String`).
    pub fn to_display_rc(&self) -> Rc<str> {
        match self.view() {
            View::Number(n) if n.is_finite() && n.fract() == 0.0 && n.abs() < 1e15 => {
                let mut buf = [0u8; 20];
                let len = write_int(&mut buf, n as i64);
                if let Ok(s) = std::str::from_utf8(&buf[..len]) {
                    return Rc::from(s);
                }
                Rc::from(format_number(n).as_str())
            }
            View::String(s) => s.rc().clone(),
            _ => Rc::from(self.to_display_string().as_str()),
        }
    }

    /// Text shown to the user (SPEC §14.1 `print`/`toString`).
    pub fn to_display_string(&self) -> String {
        match self.view() {
            View::Nil => "nil".to_string(),
            View::Bool(true) => "true".to_string(),
            View::Bool(false) => "false".to_string(),
            View::Number(n) => format_number(n),
            View::String(s) => s.to_string(),
            View::Table(_) => "<Table>".to_string(),
            View::Native(_) | View::BoundNative(_) | View::Closure(_) | View::BoundMethod(_) => {
                "<Function>".to_string()
            }
            View::Iter(_) => "<Iterator>".to_string(),
            View::Cell(_) => "<Cell>".to_string(),
            View::Class(_) => "<Class>".to_string(),
            View::Instance(_) => "<Instance>".to_string(),
            View::Thread(_) => "<Thread>".to_string(),
            View::Channel(_) => "<Channel>".to_string(),
            View::Empty => "<Empty>".to_string(),
        }
    }

    /// Does the value match the optional type tag? (`Any` matches everything.)
    pub fn matches_type(&self, tag: TypeTag) -> bool {
        match tag {
            TypeTag::Any => true,
            TypeTag::Number => matches!(self.view(), View::Number(_)),
            TypeTag::String => matches!(self.view(), View::String(_)),
            TypeTag::Boolean => matches!(self.view(), View::Bool(_)),
            TypeTag::Table => matches!(self.view(), View::Table(_)),
            TypeTag::Function => matches!(
                self.view(),
                View::Native(_) | View::BoundNative(_) | View::Closure(_) | View::BoundMethod(_)
            ),
            TypeTag::Class => matches!(self.view(), View::Class(_)),
            TypeTag::Instance => matches!(self.view(), View::Instance(_)),
            TypeTag::Thread => matches!(self.view(), View::Thread(_)),
            TypeTag::Channel => matches!(self.view(), View::Channel(_)),
            TypeTag::Nil => matches!(self.view(), View::Nil),
        }
    }
}

/// Borrowed view of a [`Value`], used for pattern matching.
///
/// Heap variants borrow the boxed payload directly (the strong count of the
/// backing `Rc`/`Arc` is already held by the `Value` itself).
pub enum View<'a> {
    Nil,
    Bool(bool),
    Number(f64),
    String(&'a LStr),
    Table(&'a RefCell<Table>),
    Native(&'a NativeFunction),
    BoundNative(&'a BoundNative),
    Iter(&'a RefCell<PairIter>),
    Cell(&'a RefCell<Value>),
    Closure(&'a Closure),
    BoundMethod(&'a BoundMethod),
    Class(&'a ClassValue),
    Instance(&'a Instance),
    Thread(&'a ThreadHandle),
    Channel(&'a ChannelHandle),
    /// Internal table-array hole; never produced by script code.
    Empty,
}

impl Clone for Value {
    #[inline]
    fn clone(&self) -> Value {
        match Value::tag(self.0) {
            None => Value(self.0),
            Some(t) => {
                let p = (self.0 & PTR_MASK) as usize as *const ();
                unsafe {
                    match t {
                        T_EMPTY | T_NIL | T_FALSE | T_TRUE => {}
                        T_STRING => Rc::increment_strong_count(p as *const LStr),
                        T_TABLE => Rc::increment_strong_count(p as *const RefCell<Table>),
                        T_NATIVE => Arc::increment_strong_count(p as *const NativeFunction),
                        T_BOUND_NATIVE => Rc::increment_strong_count(p as *const BoundNative),
                        T_ITER => Rc::increment_strong_count(p as *const RefCell<PairIter>),
                        T_CELL => Rc::increment_strong_count(p as *const RefCell<Value>),
                        T_CLOSURE => Rc::increment_strong_count(p as *const Closure),
                        T_BOUND_METHOD => Rc::increment_strong_count(p as *const BoundMethod),
                        T_CLASS => Rc::increment_strong_count(p as *const ClassValue),
                        T_INSTANCE => Rc::increment_strong_count(p as *const Instance),
                        T_THREAD => Rc::increment_strong_count(p as *const ThreadHandle),
                        _ => Rc::increment_strong_count(p as *const ChannelHandle),
                    }
                }
                Value(self.0)
            }
        }
    }
}

impl Drop for Value {
    #[inline]
    fn drop(&mut self) {
        let bits = self.0;
        let Some(t) = Value::tag(bits) else {
            // Numbers: nothing to release.
            return;
        };
        if t <= T_EMPTY {
            return;
        }
        let p = (bits & PTR_MASK) as usize as *const ();
        unsafe {
            match t {
                T_STRING => Rc::decrement_strong_count(p as *const LStr),
                T_TABLE => Rc::decrement_strong_count(p as *const RefCell<Table>),
                T_NATIVE => Arc::decrement_strong_count(p as *const NativeFunction),
                T_BOUND_NATIVE => Rc::decrement_strong_count(p as *const BoundNative),
                T_ITER => Rc::decrement_strong_count(p as *const RefCell<PairIter>),
                T_CELL => Rc::decrement_strong_count(p as *const RefCell<Value>),
                T_CLOSURE => Rc::decrement_strong_count(p as *const Closure),
                T_BOUND_METHOD => Rc::decrement_strong_count(p as *const BoundMethod),
                T_CLASS => Rc::decrement_strong_count(p as *const ClassValue),
                T_INSTANCE => Rc::decrement_strong_count(p as *const Instance),
                T_THREAD => Rc::decrement_strong_count(p as *const ThreadHandle),
                _ => Rc::decrement_strong_count(p as *const ChannelHandle),
            }
        }
    }
}

macro_rules! rc_payload_accessors {
    ($($name:ident($ret:ty, $tag:ident)),* $(,)?) => {
        impl Value {
            $(
                /// Returns a new owned strong handle to the boxed `Rc` payload.
                /// `None` when this value does not hold that payload kind.
                #[inline]
                pub(crate) fn $name(&self) -> Option<Rc<$ret>> {
                    if Value::tag(self.0) != Some($tag) {
                        return None;
                    }
                    let p = unsafe { Value::ptr::<$ret>(self.0) };
                    unsafe {
                        Rc::increment_strong_count(p);
                        Some(Rc::from_raw(p))
                    }
                }
            )*
        }
    };
}

rc_payload_accessors!(
    clone_closure(Closure, T_CLOSURE),
    clone_class(ClassValue, T_CLASS),
    clone_instance(Instance, T_INSTANCE),
    clone_cell(RefCell<Value>, T_CELL),
);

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
        match self.view() {
            View::Nil => f.write_str("Nil"),
            View::Bool(b) => write!(f, "Bool({})", b),
            View::Number(n) => write!(f, "Number({})", n),
            View::String(s) => write!(f, "String({:?})", s),
            View::Table(_) => f.write_str("Table(..)"),
            View::Native(nf) => write!(f, "Native({})", nf.name),
            View::BoundNative(bn) => write!(f, "BoundNative({})", bn.method.name()),
            View::Iter(it) => {
                let it = it.borrow();
                write!(f, "Iter({}/{})", it.index, it.keys.len())
            }
            View::Cell(c) => {
                let v = c.try_borrow();
                match v {
                    Ok(v) => write!(f, "Cell({:?})", *v),
                    Err(_) => f.write_str("Cell(<borrowed>)"),
                }
            }
            View::Closure(c) => write!(f, "Closure({})", c.proto.name),
            View::BoundMethod(bm) => write!(f, "BoundMethod({})", bm.closure.proto.name),
            View::Class(c) => write!(f, "Class({}#{})", c.name, c.id),
            View::Instance(i) => write!(f, "Instance({})", i.class.name),
            View::Thread(_) => f.write_str("Thread(..)"),
            View::Channel(_) => f.write_str("Channel(..)"),
            View::Empty => f.write_str("Empty"),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn bits_of(v: &Value) -> u64 {
        v.0
    }

    #[test]
    fn value_is_eight_bytes() {
        assert_eq!(std::mem::size_of::<Value>(), 8);
    }

    #[test]
    fn nan_is_canonicalized() {
        let nan = Value::Number(0.0 / 0.0);
        assert_eq!(bits_of(&nan), CANON_NAN);
        // A NaN computed with a sign bit / payload must not spoof a tag.
        let neg_nan = Value::Number(f64::from_bits(0xFFF8_0000_0000_0000));
        assert_eq!(bits_of(&neg_nan), CANON_NAN);
        assert!(matches!(neg_nan.view(), View::Number(n) if n.is_nan()));
        // NaN is not equal to itself (IEEE semantics).
        assert!(!nan.eq_value(&nan));
    }

    #[test]
    fn negative_zero_roundtrips() {
        let nz = Value::Number(-0.0);
        assert!(matches!(nz.view(), View::Number(n) if n == 0.0 && n.is_sign_negative()));
        assert_eq!(nz.to_display_string(), "0");
        assert_eq!(Value::Number(0.0).eq_value(&nz), true);
    }

    #[test]
    fn negative_infinity_is_a_number_not_nil() {
        let neg_inf = Value::Number(f64::NEG_INFINITY);
        assert_eq!(bits_of(&neg_inf), NEG_INF_BITS);
        assert!(neg_inf.is_number());
        assert_eq!(neg_inf.as_number(), Some(f64::NEG_INFINITY));
        assert!(matches!(neg_inf.view(), View::Number(n) if n == f64::NEG_INFINITY));
        assert_eq!(neg_inf.type_name(), "Number");
        assert_eq!(neg_inf.to_display_string(), "-inf");
        assert!(!neg_inf.is_nil());
        assert!(!neg_inf.is_empty());
        assert!(neg_inf.truthy());
        assert!(neg_inf.eq_value(&Value::Number(f64::NEG_INFINITY)));
        assert!(!neg_inf.eq_value(&Value::Nil));
        // Inline tag words must never alias the -inf bit pattern (which would
        // make `-inf` compare equal to `nil` or become falsy).
        for v in [Value::Nil, Value::False, Value::True, Value::Empty] {
            assert_ne!(bits_of(&v), NEG_INF_BITS);
            assert_ne!(bits_of(&v), bits_of(&neg_inf));
        }
        // Clone/drop of -inf is a pure word copy (never a fake heap drop).
        let c = neg_inf.clone();
        assert_eq!(bits_of(&c), NEG_INF_BITS);
        assert_eq!(c.as_number(), Some(f64::NEG_INFINITY));
        drop(c);
    }

    #[test]
    fn special_values_have_expected_tags() {
        assert!(matches!(Value::Nil.view(), View::Nil));
        assert!(Value::Nil.is_nil());
        assert!(!Value::Number(f64::NEG_INFINITY).is_nil());
        assert!(matches!(Value::True.view(), View::Bool(true)));
        assert!(matches!(Value::False.view(), View::Bool(false)));
        assert!(matches!(Value::Empty.view(), View::Empty));
        assert!(!Value::Nil.truthy());
        assert!(!Value::False.truthy());
        assert!(Value::True.truthy());
        // `Empty` is an internal array-hole marker: it is only ever compared by
        // tag (`is_empty`) and must never reach script-visible truthiness.
        assert!(Value::Empty.is_empty());
        assert!(!Value::Nil.is_empty());
        assert_eq!(Value::Nil.type_name(), "nil");
        assert_eq!(Value::True.type_name(), "Boolean");
    }

    #[test]
    fn heap_values_clone_and_drop() {
        let s = Value::from_str("hello");
        let c = s.clone();
        assert!(s.eq_value(&c));
        assert_eq!(c.to_display_string(), "hello");
        drop(s);
        assert_eq!(c.to_display_string(), "hello");
        let table = Value::Table(Rc::new(RefCell::new(Table::new())));
        let t2 = table.clone();
        assert!(table.eq_value(&t2));
        drop(table);
        drop(t2);
    }

    #[test]
    fn any_nan_bits_are_canonicalized() {
        // A NaN computed by the hardware, or crafted with bits that look like
        // a tag, must always become the canonical quiet NaN word: otherwise a
        // script could forge a pointer tag.
        for bits in [
            0x7FF8_0000_0000_0000u64,
            0xFFF8_0000_0000_0000,
            0xFFFF_FFFF_FFFF_FFFF,
            0xFFF0_0000_0000_0001,
            0x7FF0_0000_0000_0001,
            0xFFF9_ABCD_EF01_2345,
        ] {
            let v = Value::Number(f64::from_bits(bits));
            assert_eq!(bits_of(&v), CANON_NAN, "bits {:#x}", bits);
            assert!(matches!(v.view(), View::Number(n) if n.is_nan()));
            assert_eq!(v.type_name(), "Number");
            assert!(!v.is_empty());
        }
        // `0 / 0` at runtime is the canonical NaN too.
        assert_eq!(bits_of(&Value::Number(0.0 / 0.0)), CANON_NAN);
        assert!(!Value::Number(0.0 / 0.0).eq_value(&Value::Number(0.0 / 0.0)));
    }

    #[test]
    fn negative_zero_keeps_its_sign_bit() {
        assert_ne!(bits_of(&Value::Number(-0.0)), bits_of(&Value::Number(0.0)));
        let z = Value::Number((-6.0f64) % 3.0);
        assert!(matches!(z.view(), View::Number(n) if n == 0.0 && n.is_sign_negative()));
        let p = Value::Number(6.0f64 % 3.0);
        assert!(matches!(p.view(), View::Number(n) if n == 0.0 && n.is_sign_positive()));
    }

    #[test]
    fn empty_is_an_inline_word_that_touches_no_heap() {
        let e = Value::Empty;
        let c = e.clone();
        assert_eq!(bits_of(&e), bits_of(&c));
        assert!(c.is_empty());
        assert_ne!(bits_of(&Value::Empty), bits_of(&Value::Nil));
        assert_ne!(bits_of(&Value::Empty), bits_of(&Value::False));
        assert_ne!(bits_of(&Value::Empty), CANON_NAN);
        assert!(!c.eq_value(&Value::Nil));
        assert!(!c.eq_value(&Value::False));
        // Cloning/dropping Empty must never touch a refcount or heap pointer:
        // the surrounding heap values keep exact counts.
        let rc: Rc<str> = Rc::from("probe");
        let hold = Value::String(rc.clone());
        assert_eq!(Rc::strong_count(&rc), 2);
        drop(e);
        drop(c);
        assert_eq!(Rc::strong_count(&rc), 2);
        drop(hold);
        assert_eq!(Rc::strong_count(&rc), 1);
    }

    #[test]
    fn heap_refcounts_survive_clone_and_drop_exactly() {
        let rc: Rc<str> = Rc::from("shared");
        let v = Value::String(rc.clone());
        // `Value::String` stores the `Rc<str>` inside one `LStr` allocation.
        // Cloning the `Value` shares that outer allocation, so the inner
        // `Rc<str>` count only changes when the last `Value` is dropped.
        assert_eq!(Rc::strong_count(&rc), 2);
        let c = v.clone();
        let d = c.clone();
        assert_eq!(Rc::strong_count(&rc), 2);
        assert_eq!(d.to_display_string(), "shared");
        drop(c);
        drop(d);
        assert_eq!(Rc::strong_count(&rc), 2);
        drop(v);
        assert_eq!(Rc::strong_count(&rc), 1);

        let table = Rc::new(RefCell::new(Table::new()));
        let tv = Value::Table(table.clone());
        assert_eq!(Rc::strong_count(&table), 2);
        {
            let a = tv.clone();
            let b = a.clone();
            assert_eq!(Rc::strong_count(&table), 4);
            assert!(tv.eq_value(&b));
        }
        assert_eq!(Rc::strong_count(&table), 2);
        drop(tv);
        assert_eq!(Rc::strong_count(&table), 1);
    }
}
