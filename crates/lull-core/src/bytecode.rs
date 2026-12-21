//! `lull` bytecode tanımları: opcode, sabit, chunk ve fonksiyon prototipi.
//!
//! `Jump*` operandları **mutlak opcode indeksidir** (`code[ip]`).

use std::sync::Arc;

use crate::ast::TypeTag;

/// Sanal makine komutları.
#[derive(Debug, Clone, PartialEq)]
pub enum OpCode {
    // --- Sabitler / yığın ---
    Const(u32),
    Nil,
    True,
    False,
    Pop,
    Dup,

    // --- Yerel değişkenler ---
    GetLocal(u16),
    SetLocal(u16),
    /// Yığın tepesindeki değeri paylaşımlı hücreye sarar (yakalanan local).
    MakeCell,

    // --- Global değişkenler ---
    GetGlobal(u32),
    SetGlobal(u32),
    DeclGlobal {
        name: u32,
        is_val: bool,
        is_temp: bool,
        read: Option<u32>,
        write: Option<u32>,
        type_tag: Option<TypeTag>,
    },

    // --- Aritmetik / mantık ---
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Neg,
    Not,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,

    // --- Akış ---
    Jump(u32),
    JumpIfFalse(u32),
    JumpIfFalseKeep(u32),
    JumpIfTrueKeep(u32),
    /// Yığın tepesindeki değer `nil` DEĞİLSE atlar (değeri yığında bırakır).
    JumpIfNotNil(u32),

    // --- Tablo ---
    NewTable,
    TableAppend,
    TableSetConst(u32),
    TableSetKey,
    GetMember(u32),
    SetMember(u32),
    GetIndex,
    SetIndex,

    // --- temp (Erişim Kotası) ---
    InitTemp(u32),
    CheckTempMutable(u32),
    GetTemp(u32),
    SetTemp(u32),
    TempLeft(u32),
    TempSet(u32),
    TempAdd(u32),
    TempLock(u32),

    // --- Yineleyici ---
    IterNew,
    IterNext(u32),

    // --- Fonksiyon / closure / sınıf ---
    /// `constants[idx]` bir `Constant::Function` prototipidir; güncel çerçevenin
    /// upvalue tanımlarına göre hücreleri yakalayıp closure üretir.
    MakeClosure(u32),
    GetUpvalue(u16),
    SetUpvalue(u16),
    /// `constants[idx]` bir `Constant::Class` tanımıdır; yığındaki üye
    /// closure'larını (alan başlatıcılar + metotlar) tüketip `Class` üretir.
    MakeClass(u32),

    // --- Çağrı / dönüş / döngü / hata ---
    Call(u16),
    Return,
    LoopDelay(u16),
    PushTry(u32),
    PopTry,
    Import,

    // --- Opsiyonel tip kontrolü (değeri tüketmeden yığın tepesini denetler) ---
    CheckType(TypeTag),
    /// `val` yerel değişkene atama denemesi: her zaman `MutabilityError` verir.
    ThrowVal,
}

impl OpCode {
    /// Disassembler ve hata ayıklama için mnemonic adı.
    pub fn mnemonic(&self) -> &'static str {
        match self {
            OpCode::Const(_) => "CONST",
            OpCode::Nil => "NIL",
            OpCode::True => "TRUE",
            OpCode::False => "FALSE",
            OpCode::Pop => "POP",
            OpCode::Dup => "DUP",
            OpCode::GetLocal(_) => "GET_LOCAL",
            OpCode::SetLocal(_) => "SET_LOCAL",
            OpCode::MakeCell => "MAKE_CELL",
            OpCode::GetGlobal(_) => "GET_GLOBAL",
            OpCode::SetGlobal(_) => "SET_GLOBAL",
            OpCode::DeclGlobal { .. } => "DECL_GLOBAL",
            OpCode::Add => "ADD",
            OpCode::Sub => "SUB",
            OpCode::Mul => "MUL",
            OpCode::Div => "DIV",
            OpCode::Mod => "MOD",
            OpCode::Pow => "POW",
            OpCode::Neg => "NEG",
            OpCode::Not => "NOT",
            OpCode::Eq => "EQ",
            OpCode::Ne => "NE",
            OpCode::Lt => "LT",
            OpCode::Le => "LE",
            OpCode::Gt => "GT",
            OpCode::Ge => "GE",
            OpCode::Jump(_) => "JUMP",
            OpCode::JumpIfFalse(_) => "JUMP_IF_FALSE",
            OpCode::JumpIfFalseKeep(_) => "JUMP_IF_FALSE_KEEP",
            OpCode::JumpIfTrueKeep(_) => "JUMP_IF_TRUE_KEEP",
            OpCode::JumpIfNotNil(_) => "JUMP_IF_NOT_NIL",
            OpCode::NewTable => "NEW_TABLE",
            OpCode::TableAppend => "TABLE_APPEND",
            OpCode::TableSetConst(_) => "TABLE_SET_CONST",
            OpCode::TableSetKey => "TABLE_SET_KEY",
            OpCode::GetMember(_) => "GET_MEMBER",
            OpCode::SetMember(_) => "SET_MEMBER",
            OpCode::GetIndex => "GET_INDEX",
            OpCode::SetIndex => "SET_INDEX",
            OpCode::InitTemp(_) => "INIT_TEMP",
            OpCode::CheckTempMutable(_) => "CHECK_TEMP_MUTABLE",
            OpCode::GetTemp(_) => "GET_TEMP",
            OpCode::SetTemp(_) => "SET_TEMP",
            OpCode::TempLeft(_) => "TEMP_LEFT",
            OpCode::TempSet(_) => "TEMP_SET",
            OpCode::TempAdd(_) => "TEMP_ADD",
            OpCode::TempLock(_) => "TEMP_LOCK",
            OpCode::IterNew => "ITER_NEW",
            OpCode::IterNext(_) => "ITER_NEXT",
            OpCode::MakeClosure(_) => "MAKE_CLOSURE",
            OpCode::GetUpvalue(_) => "GET_UPVALUE",
            OpCode::SetUpvalue(_) => "SET_UPVALUE",
            OpCode::MakeClass(_) => "MAKE_CLASS",
            OpCode::Call(_) => "CALL",
            OpCode::Return => "RETURN",
            OpCode::LoopDelay(_) => "LOOP_DELAY",
            OpCode::PushTry(_) => "PUSH_TRY",
            OpCode::PopTry => "POP_TRY",
            OpCode::Import => "IMPORT",
            OpCode::CheckType(_) => "CHECK_TYPE",
            OpCode::ThrowVal => "THROW_VAL",
        }
    }
}

/// Sabit havuzu elemanı.
///
/// Thread paylaşımı için `String`, fonksiyon ve sınıf tanımları `Arc` taşır.
#[derive(Debug, Clone)]
pub enum Constant {
    Number(f64),
    String(Arc<str>),
    Function(Arc<FunctionProto>),
    Class(Arc<ClassDef>),
}

impl PartialEq for Constant {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Constant::Number(a), Constant::Number(b)) => a.to_bits() == b.to_bits(),
            (Constant::String(a), Constant::String(b)) => a == b,
            (Constant::Function(a), Constant::Function(b)) => Arc::ptr_eq(a, b),
            (Constant::Class(a), Constant::Class(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl Constant {
    /// Disassembler önizlemesi.
    pub fn preview(&self) -> String {
        match self {
            Constant::Number(n) => crate::value::format_number(*n),
            Constant::String(s) => {
                let escaped = s
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"")
                    .replace('\n', "\\n")
                    .replace('\t', "\\t")
                    .replace('\r', "\\r");
                format!("\"{}\"", escaped)
            }
            Constant::Function(p) => format!("<function {} arity={}>", p.name, p.arity),
            Constant::Class(c) => format!("<class {}>", c.name),
        }
    }
}

/// Tek fonksiyon gövdesine ait kod + sabitler + satır/sütun tablosu.
#[derive(Debug, Clone, Default)]
pub struct Chunk {
    pub code: Vec<OpCode>,
    pub constants: Vec<Constant>,
    /// `code` ile aynı uzunlukta: `(satır, sütun)` (1 tabanlı).
    pub lines: Vec<(u32, u32)>,
}

impl Chunk {
    pub fn len(&self) -> usize {
        self.code.len()
    }

    pub fn is_empty(&self) -> bool {
        self.code.is_empty()
    }

    pub fn line_at(&self, ip: usize) -> (u32, u32) {
        self.lines.get(ip).copied().unwrap_or((0, 0))
    }

    pub fn string_const(&self, idx: u32) -> Option<&str> {
        match self.constants.get(idx as usize) {
            Some(Constant::String(s)) => Some(s),
            _ => None,
        }
    }
}

/// Yerel slot bayrakları (`val` / tip etiketi / hücre).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LocalFlag {
    pub is_val: bool,
    pub type_tag: Option<TypeTag>,
    /// Slot değeri `Value::Cell` olarak tutulur (closure tarafından yakalandı).
    pub is_cell: bool,
}

/// `temp` yerel slot bilgisi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TempInfo {
    pub name: Arc<str>,
    pub slot: u16,
    pub init_read: Option<u32>,
    pub init_write: Option<u32>,
    pub is_val: bool,
}

/// `temp` opcode operandı: yerel temp bilgisi veya global ad sabiti.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TempRef {
    /// `temp_infos[idx]` → `frame.temps[slot]`.
    FrameTemp(u16),
    /// `constants[const_idx]` global adı → `env.global_temps[name]`
    GlobalTemp(u32),
}

/// Upvalue kaynağı: kapsayan çerçevenin local slotu veya upvalue'su.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpvalueSource {
    ParentLocal(u16),
    ParentUpvalue(u16),
}

/// Upvalue tanımı (closure oluşturulurken hücre yakalanır).
#[derive(Debug, Clone)]
pub struct UpvalueDesc {
    pub source: UpvalueSource,
    pub name: Arc<str>,
    pub is_val: bool,
    pub type_tag: Option<TypeTag>,
}

/// Sınıf alanı tanımı (derleme zamanı meta verisi).
#[derive(Debug, Clone)]
pub struct ClassFieldDef {
    pub name: Arc<str>,
    pub is_public: bool,
    pub is_val: bool,
    pub type_tag: Option<TypeTag>,
}

/// Sınıf metodu tanımı (derleme zamanı meta verisi).
#[derive(Debug, Clone)]
pub struct ClassMethodDef {
    pub name: Arc<str>,
    pub is_public: bool,
}

/// `Constant::Class` içeriği.
#[derive(Debug, Clone)]
pub struct ClassDef {
    pub name: Arc<str>,
    pub fields: Vec<ClassFieldDef>,
    pub methods: Vec<ClassMethodDef>,
}

/// Derlenmiş fonksiyon (ana program, closure, metot, alan başlatıcı).
#[derive(Debug, Clone)]
pub struct FunctionProto {
    pub name: Arc<str>,
    pub source_name: Arc<str>,
    /// Toplam parametre sayısı (metotta `self` hariç).
    pub arity: u8,
    /// Varsayılanı olmayan zorunlu parametre sayısı.
    pub min_arity: u8,
    pub param_names: Vec<Arc<str>>,
    pub has_defaults: bool,
    pub is_method: bool,
    pub chunk: Chunk,
    pub local_count: u16,
    pub local_flags: Vec<LocalFlag>,
    pub temp_infos: Vec<TempInfo>,
    pub temp_refs: Vec<TempRef>,
    /// Closure oluşturulurken yakalanacak hücreler.
    pub upvalues: Vec<UpvalueDesc>,
    /// Modül üst düzeyi `public`/`global` dışa aktarım adları.
    pub exports: Vec<Arc<str>>,
    /// Gövdede (herhangi bir yerde) açık `return` var mı? (Modül sonucu için.)
    pub has_explicit_return: bool,
    /// Metot/alan başlatıcının ait olduğu sınıfın adı (private erişim bağlamı).
    pub owner_class: Option<Arc<str>>,
}

impl FunctionProto {
    /// `temp_refs[tid]` güvenli erişim.
    pub fn temp_ref(&self, tid: u32) -> Option<TempRef> {
        self.temp_refs.get(tid as usize).copied()
    }

    /// Global adı sabitini okur.
    pub fn global_name(&self, const_idx: u32) -> Option<Arc<str>> {
        match self.chunk.constants.get(const_idx as usize) {
            Some(Constant::String(s)) => Some(s.clone()),
            _ => None,
        }
    }
}
