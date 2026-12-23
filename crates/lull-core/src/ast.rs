//! `lull` abstract syntax tree (AST).
//!
//! All nodes derive `Debug + Clone + PartialEq`; `Expr` and `Stmt` carry their
//! source location (`line`, `col`, 1-based).
//!
//! Note: `_` (underscore) in expression position is represented as `ExprKind::Ident("_")`;
//! the parser validates it specially in `temp.set/add` quota arguments.

use crate::token::Token;

/// Optional type tag (SPEC §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TypeTag {
    Number,
    String,
    Boolean,
    Table,
    Function,
    Class,
    Instance,
    Thread,
    Channel,
    Any,
    Nil,
}

impl TypeTag {
    /// Resolves a type name as written in source. Returns `None` for unknown names.
    pub fn from_name(name: &str) -> Option<TypeTag> {
        match name {
            "Number" => Some(TypeTag::Number),
            "String" => Some(TypeTag::String),
            "Boolean" => Some(TypeTag::Boolean),
            "Table" => Some(TypeTag::Table),
            "Function" => Some(TypeTag::Function),
            "Class" => Some(TypeTag::Class),
            "Instance" => Some(TypeTag::Instance),
            "Thread" => Some(TypeTag::Thread),
            "Channel" => Some(TypeTag::Channel),
            "Any" => Some(TypeTag::Any),
            "Nil" => Some(TypeTag::Nil),
            _ => None,
        }
    }

    /// Same name as the `typeof` result.
    pub fn as_str(&self) -> &'static str {
        match self {
            TypeTag::Number => "Number",
            TypeTag::String => "String",
            TypeTag::Boolean => "Boolean",
            TypeTag::Table => "Table",
            TypeTag::Function => "Function",
            TypeTag::Class => "Class",
            TypeTag::Instance => "Instance",
            TypeTag::Thread => "Thread",
            TypeTag::Channel => "Channel",
            TypeTag::Any => "Any",
            TypeTag::Nil => "nil",
        }
    }
}

/// Type annotation written in source: a built-in type or a user-defined class name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TypeRef {
    Builtin(TypeTag),
    Named(String),
}

impl TypeRef {
    /// Resolves a type name as written in source. Built-in names map to
    /// `Builtin`; any other identifier is kept as a user-defined class name.
    pub fn from_name(name: &str) -> TypeRef {
        match TypeTag::from_name(name) {
            Some(tag) => TypeRef::Builtin(tag),
            None => TypeRef::Named(name.to_string()),
        }
    }

    /// Returns the built-in tag when this is a built-in type.
    pub fn builtin(&self) -> Option<TypeTag> {
        match self {
            TypeRef::Builtin(tag) => Some(*tag),
            TypeRef::Named(_) => None,
        }
    }

    /// Display name of the type (for diagnostics/disassembly).
    pub fn display_name(&self) -> String {
        match self {
            TypeRef::Builtin(tag) => tag.as_str().to_string(),
            TypeRef::Named(name) => name.clone(),
        }
    }
}

/// Visibility marker. At file/function scope `local`≡`private`,
/// `global`≡`public`; inside a class body only `public`/`private` are allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Visibility {
    Local,
    Private,
    Global,
    Public,
}

impl Visibility {
    /// Default scope is `local` (SPEC §4).
    pub fn default_visibility() -> Visibility {
        Visibility::Local
    }

    pub fn is_public(&self) -> bool {
        matches!(self, Visibility::Global | Visibility::Public)
    }
}

/// `var` (mutable) / `val` (constant).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mutability {
    Var,
    Val,
}

/// `temp(read, write)` quota. `None` = `_` (unlimited).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TempQuota {
    pub read: Option<u32>,
    pub write: Option<u32>,
}

/// Unary operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnOp {
    Neg,
    Not,
}

/// Binary operators (precedence order in SPEC §7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinOp {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
}

/// Assignment operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AssignOp {
    Assign,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
}

/// Relational test operator in `switch` value mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RelOp {
    Lt,
    Le,
    Gt,
    Ge,
}

/// `temp.*` special forms (SPEC §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TempOpKind {
    Left,
    Set,
    /// `temp.reset(x, r, w)`: alias for `temp.set`.
    Reset,
    Add,
    Lock,
}

/// Expression node plus source location.
#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    pub line: u32,
    pub col: u32,
}

impl Expr {
    pub fn new(kind: ExprKind, line: u32, col: u32) -> Self {
        Self { kind, line, col }
    }

    /// Builds an expression from a token's location.
    pub fn at_token(kind: ExprKind, tok: &Token) -> Self {
        Self::new(kind, tok.line, tok.col)
    }
}

/// One piece of an interpolated string expression.
#[derive(Debug, Clone, PartialEq)]
pub enum InterpPart {
    Literal(String),
    Expr(Expr),
}

/// Expression kinds.
#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    Number(f64),
    String(String),
    /// `"score: {score}"` — literal and expression parts concatenated as strings.
    InterpString(Vec<InterpPart>),
    Bool(bool),
    Nil,
    Ident(String),
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Ternary {
        cond: Box<Expr>,
        then_expr: Box<Expr>,
        else_expr: Box<Expr>,
    },
    /// Anonymous function (`function(...) {...}`) or `{}` (zero-parameter closure).
    Function {
        params: Vec<Param>,
        return_type: Option<TypeRef>,
        body: Block,
    },
    Class(Vec<ClassMember>),
    Table(Vec<TableEntry>),
    Call {
        callee: Box<Expr>,
        args: Vec<Expr>,
    },
    GetMember {
        object: Box<Expr>,
        name: String,
    },
    GetIndex {
        object: Box<Expr>,
        key: Box<Expr>,
    },
    /// `import(expr)`
    Import(Box<Expr>),
    /// `temp.left(x)`, `temp.set(x, r, w)`, `temp.add(x, dr, dw)`, `temp.lock(x)`.
    /// `target` must always be an `Ident`; `args` holds quota expressions only for
    /// `set`/`add` (`Ident("_")` or an integer `Number`).
    TempOp {
        op: TempOpKind,
        target: Box<Expr>,
        args: Vec<Expr>,
    },
}

/// Table literal entry (SPEC §6).
#[derive(Debug, Clone, PartialEq)]
pub enum TableEntry {
    /// Positional element (0-based).
    Positional(Expr),
    /// `name = expr` or `"game name" = expr` (string key).
    Named { key: String, value: Expr },
    /// `(expr) = expr` (expression/variable key).
    Dynamic { key: Expr, value: Expr },
}

/// Function parameter.
#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub name: String,
    pub ty: Option<TypeRef>,
    pub default: Option<Expr>,
}

/// Class member.
#[derive(Debug, Clone, PartialEq)]
pub enum ClassMember {
    Field {
        visibility: Visibility,
        mutability: Mutability,
        name: String,
        ty: Option<TypeRef>,
        init: Expr,
    },
    Method {
        visibility: Visibility,
        name: String,
        params: Vec<Param>,
        return_type: Option<TypeRef>,
        body: Block,
    },
}

/// Named function declaration.
#[derive(Debug, Clone, PartialEq)]
pub struct FnDecl {
    pub visibility: Visibility,
    pub name: String,
    pub params: Vec<Param>,
    pub return_type: Option<TypeRef>,
    pub body: Block,
}

/// Block: an ordered list of statements.
pub type Block = Vec<Stmt>;

/// `switch` `case` test.
#[derive(Debug, Clone, PartialEq)]
pub enum CaseTest {
    /// Condition mode: a full boolean expression.
    Expr(Expr),
    /// Value mode: `case 1` / `case 10, 20` (equality).
    Eq(Expr),
    /// Value mode: `case > 5` (relational).
    Rel(RelOp, Expr),
}

/// Single `case` branch (one or more tests plus a body).
#[derive(Debug, Clone, PartialEq)]
pub struct SwitchCase {
    pub tests: Vec<CaseTest>,
    pub body: Block,
    pub line: u32,
    pub col: u32,
}

/// Statement node plus source location.
#[derive(Debug, Clone, PartialEq)]
pub struct Stmt {
    pub kind: StmtKind,
    pub line: u32,
    pub col: u32,
}

impl Stmt {
    pub fn new(kind: StmtKind, line: u32, col: u32) -> Self {
        Self { kind, line, col }
    }
}

/// Optional target of `break loop` / `break switch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreakTarget {
    Loop,
    Switch,
}

/// Statement kinds.
#[derive(Debug, Clone, PartialEq)]
pub enum StmtKind {
    /// `[temp(r,w)] [vis] var|val name[: T] = expr`
    VarDecl {
        visibility: Visibility,
        mutability: Mutability,
        temp: Option<TempQuota>,
        name: String,
        ty: Option<TypeRef>,
        init: Option<Expr>,
    },
    Function(FnDecl),
    Expr(Expr),
    Assign {
        target: Expr,
        op: AssignOp,
        value: Expr,
    },
    /// `x++` (`inc == true`) / `x--` (`inc == false`).
    Update {
        target: Expr,
        inc: bool,
    },
    Return(Option<Expr>),
    If {
        cond: Expr,
        then_block: Block,
        elifs: Vec<(Expr, Block)>,
        else_block: Option<Block>,
    },
    While {
        cond: Expr,
        body: Block,
    },
    Loop {
        delay: Option<Expr>,
        body: Block,
    },
    Repeat {
        body: Block,
        until: Expr,
    },
    ForC {
        var: String,
        ty: Option<TypeRef>,
        init: Expr,
        cond: Expr,
        step: Box<Stmt>,
        body: Block,
    },
    ForIn {
        key: String,
        value: String,
        /// `pairs(tbl)` call (the parser validates the special `pairs` form).
        iterable: Expr,
        body: Block,
    },
    Switch {
        /// `None` => condition mode; `Some(expr)` => value mode.
        subject: Option<Expr>,
        cases: Vec<SwitchCase>,
        default: Option<Block>,
    },
    /// `break`, `break loop` or `break switch`.
    Break(Option<BreakTarget>),
    Continue,
    Try {
        body: Block,
        catch_name: String,
        /// Optional `catch err: Kind` filter matching `err.kind`.
        catch_kind: Option<String>,
        catch_body: Block,
    },
    Block(Block),
    Empty,
}

/// Root program.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Program {
    pub items: Vec<Stmt>,
}
