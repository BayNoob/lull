//! `lull` bytecode definitions: opcodes, constants, chunks, and function prototypes.
//!
//! `Jump*` operands are **absolute opcode indices** (`code[ip]`).

use std::sync::Arc;

use crate::ast::TypeTag;

/// Virtual machine instructions.
///
/// `OpCode` is kept small and `Copy`: metadata for declarations lives in
/// `Chunk::decl_infos` so the dispatch loop can read an instruction by value
/// without cloning a heap-sized enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpCode {
    // --- Constants / stack ---
    Const(u32),
    Nil,
    True,
    False,
    Pop,
    Dup,

    // --- Local variables ---
    GetLocal(u16),
    SetLocal(u16),
    /// Wraps the top of the stack in a shared cell (a captured local).
    MakeCell,

    // --- Global variables ---
    GetGlobal(u32),
    SetGlobal(u32),
    /// `Chunk::decl_infos[idx]` carries the declaration metadata.
    DeclGlobal(u32),

    // --- Arithmetic / logic ---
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

    // --- Control flow ---
    Jump(u32),
    JumpIfFalse(u32),
    JumpIfFalseKeep(u32),
    JumpIfTrueKeep(u32),
    /// Jumps if the top of the stack is NOT `nil` (leaves the value on the stack).
    JumpIfNotNil(u32),

    // --- Tables ---
    NewTable,
    TableAppend,
    TableSetConst(u32),
    TableSetKey,
    GetMember(u32),
    SetMember(u32),
    GetIndex,
    SetIndex,

    // --- temp (access quota) ---
    InitTemp(u32),
    CheckTempMutable(u32),
    GetTemp(u32),
    SetTemp(u32),
    TempLeft(u32),
    TempSet(u32),
    TempAdd(u32),
    TempLock(u32),

    // --- Iterator ---
    IterNew,
    IterNext(u32),

    // --- Functions / closures / classes ---
    /// `constants[idx]` is a `Constant::Function` prototype; captures cells according to
    /// the current frame's upvalue descriptors and produces a closure.
    MakeClosure(u32),
    GetUpvalue(u16),
    SetUpvalue(u16),
    /// `constants[idx]` is a `Constant::Class` definition; consumes the member closures
    /// on the stack (field initializers + methods) and produces a `Class`.
    MakeClass(u32),

    // --- Call / return / loop / error ---
    Call(u16),
    /// Fused `object.name(args...)`: avoids allocating a `BoundMethod` for method calls.
    CallMethod { name: u32, argc: u16 },
    Return,
    LoopDelay(u16),
    PushTry(u32),
    PopTry,
    Import,

    // --- Optional type check (inspects the top of the stack without consuming it) ---
    CheckType(TypeTag),
    /// Attempt to assign to a `val` local variable: always raises `MutabilityError`.
    ThrowVal,
}

impl OpCode {
    /// Mnemonic name for the disassembler and debugging.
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
            OpCode::DeclGlobal(_) => "DECL_GLOBAL",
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
            OpCode::CallMethod { .. } => "CALL_METHOD",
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

/// Constant pool entry.
///
/// For thread sharing, `String`, function, and class definitions carry `Arc`.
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
    /// Preview for the disassembler.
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

/// Metadata for `OpCode::DeclGlobal(idx)`.
#[derive(Debug, Clone)]
pub struct DeclInfo {
    pub name: u32,
    pub is_val: bool,
    pub is_temp: bool,
    pub read: Option<u32>,
    pub write: Option<u32>,
    pub type_tag: Option<TypeTag>,
}

/// Code, constants, and line/column table for a single function body.
#[derive(Debug, Clone, Default)]
pub struct Chunk {
    pub code: Vec<OpCode>,
    pub constants: Vec<Constant>,
    /// Same length as `code`: `(line, column)` (1-based).
    pub lines: Vec<(u32, u32)>,
    /// Declaration metadata referenced by `OpCode::DeclGlobal(idx)`.
    pub decl_infos: Vec<DeclInfo>,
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

/// Local slot flags (`val` / type tag / cell).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LocalFlag {
    pub is_val: bool,
    pub type_tag: Option<TypeTag>,
    /// The slot value is stored as a `Value::Cell` (captured by a closure).
    pub is_cell: bool,
}

/// `temp` local slot information.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TempInfo {
    pub name: Arc<str>,
    pub slot: u16,
    pub init_read: Option<u32>,
    pub init_write: Option<u32>,
    pub is_val: bool,
}

/// `temp` opcode operand: local temp info or a global name constant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TempRef {
    /// `temp_infos[idx]` → `frame.temps[slot]`.
    FrameTemp(u16),
    /// `constants[const_idx]` global name → `env.global_temps[name]`
    GlobalTemp(u32),
}

/// Upvalue source: a local slot of the enclosing frame or one of its upvalues.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpvalueSource {
    ParentLocal(u16),
    ParentUpvalue(u16),
}

/// Upvalue descriptor (the cell is captured when the closure is created).
#[derive(Debug, Clone)]
pub struct UpvalueDesc {
    pub source: UpvalueSource,
    pub name: Arc<str>,
    pub is_val: bool,
    pub type_tag: Option<TypeTag>,
}

/// Class field definition (compile-time metadata).
#[derive(Debug, Clone)]
pub struct ClassFieldDef {
    pub name: Arc<str>,
    pub is_public: bool,
    pub is_val: bool,
    pub type_tag: Option<TypeTag>,
}

/// Class method definition (compile-time metadata).
#[derive(Debug, Clone)]
pub struct ClassMethodDef {
    pub name: Arc<str>,
    pub is_public: bool,
}

/// Contents of `Constant::Class`.
#[derive(Debug, Clone)]
pub struct ClassDef {
    pub name: Arc<str>,
    pub fields: Vec<ClassFieldDef>,
    pub methods: Vec<ClassMethodDef>,
}

/// Compiled function (main program, closure, method, field initializer).
#[derive(Debug, Clone)]
pub struct FunctionProto {
    pub name: Arc<str>,
    pub source_name: Arc<str>,
    /// Total parameter count (excluding `self` for methods).
    pub arity: u8,
    /// Number of required parameters that have no default.
    pub min_arity: u8,
    pub param_names: Vec<Arc<str>>,
    pub has_defaults: bool,
    pub is_method: bool,
    pub chunk: Chunk,
    pub local_count: u16,
    pub local_flags: Vec<LocalFlag>,
    pub temp_infos: Vec<TempInfo>,
    pub temp_refs: Vec<TempRef>,
    /// Cells to capture when the closure is created.
    pub upvalues: Vec<UpvalueDesc>,
    /// Names exported from the module top level via `public`/`global`.
    pub exports: Vec<Arc<str>>,
    /// Is there an explicit `return` anywhere in the body? (Used for the module result.)
    pub has_explicit_return: bool,
    /// Name of the class a method/field initializer belongs to (private access context).
    pub owner_class: Option<Arc<str>>,
}

impl FunctionProto {
    /// Safe access to `temp_refs[tid]`.
    pub fn temp_ref(&self, tid: u32) -> Option<TempRef> {
        self.temp_refs.get(tid as usize).copied()
    }

    /// Reads the global name constant.
    pub fn global_name(&self, const_idx: u32) -> Option<Arc<str>> {
        match self.chunk.constants.get(const_idx as usize) {
            Some(Constant::String(s)) => Some(s.clone()),
            _ => None,
        }
    }
}
