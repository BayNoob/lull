//! `lull` soyut sözdizimi ağacı (AST).
//!
//! Tüm düğümler `Debug + Clone + PartialEq` türetir; `Expr` ve `Stmt` kaynak
//! konumunu (`line`, `col`, 1 tabanlı) taşır.
//!
//! Not: `_` (alt çizgi) ifade konumunda `ExprKind::Ident("_")` olarak temsil
//! edilir; `temp.set/add` kota argümanlarında parser bunu özel olarak doğrular.

use crate::token::Token;

/// Opsiyonel tip etiketi (SPEC §3).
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
    /// Kaynakta yazılan tip adını çözer. Bilinmeyen ad `None` döner.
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

    /// `typeof` sonucu ile aynı ad.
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

/// Görünürlük belirteci. Dosya/fonksiyon kapsamında `local`≡`private`,
/// `global`≡`public`; class gövdesinde yalnızca `public`/`private`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Visibility {
    Local,
    Private,
    Global,
    Public,
}

impl Visibility {
    /// Varsayılan kapsam `local`'dir (SPEC §4).
    pub fn default_visibility() -> Visibility {
        Visibility::Local
    }

    pub fn is_public(&self) -> bool {
        matches!(self, Visibility::Global | Visibility::Public)
    }
}

/// `var` (değiştirilebilir) / `val` (sabit).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mutability {
    Var,
    Val,
}

/// `temp(okuma, yazma)` kotası. `None` = `_` (sınırsız).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TempQuota {
    pub read: Option<u32>,
    pub write: Option<u32>,
}

/// Tekli operatörler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnOp {
    Neg,
    Not,
}

/// İkili operatörler (öncelik sırası SPEC §7).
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

/// Atama operatörleri.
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

/// `switch` değer modundaki ilişkisel test operatörü.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RelOp {
    Lt,
    Le,
    Gt,
    Ge,
}

/// `temp.*` özel formları (SPEC §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TempOpKind {
    Left,
    Set,
    Add,
    Lock,
}

/// İfade düğümü + kaynak konumu.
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

    /// Token konumundan ifade üretir.
    pub fn at_token(kind: ExprKind, tok: &Token) -> Self {
        Self::new(kind, tok.line, tok.col)
    }
}

/// İfade türleri.
#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    Number(f64),
    String(String),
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
    /// Anonim fonksiyon (`function(...) {...}`) veya `{}` (0 parametreli closure).
    Function {
        params: Vec<Param>,
        return_type: Option<TypeTag>,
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
    /// `target` her zaman `Ident` olmalıdır; `args` yalnızca `set`/`add` için
    /// kota ifadelerini (`Ident("_")` veya tam sayı `Number`) tutar.
    TempOp {
        op: TempOpKind,
        target: Box<Expr>,
        args: Vec<Expr>,
    },
}

/// Table literal girişi (SPEC §6).
#[derive(Debug, Clone, PartialEq)]
pub enum TableEntry {
    /// Pozisyonel eleman (0 tabanlı).
    Positional(Expr),
    /// `ad = expr` veya `"oyun adi" = expr` (string key).
    Named { key: String, value: Expr },
    /// `(expr) = expr` (ifade/değişken key).
    Dynamic { key: Expr, value: Expr },
}

/// Fonksiyon parametresi.
#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub name: String,
    pub ty: Option<TypeTag>,
    pub default: Option<Expr>,
}

/// Sınıf üyesi.
#[derive(Debug, Clone, PartialEq)]
pub enum ClassMember {
    Field {
        visibility: Visibility,
        mutability: Mutability,
        name: String,
        ty: Option<TypeTag>,
        init: Expr,
    },
    Method {
        visibility: Visibility,
        name: String,
        params: Vec<Param>,
        return_type: Option<TypeTag>,
        body: Block,
    },
}

/// İsimli fonksiyon bildirimi.
#[derive(Debug, Clone, PartialEq)]
pub struct FnDecl {
    pub visibility: Visibility,
    pub name: String,
    pub params: Vec<Param>,
    pub return_type: Option<TypeTag>,
    pub body: Block,
}

/// Blok: sıralı ifade listesi.
pub type Block = Vec<Stmt>;

/// `switch` `case` testi.
#[derive(Debug, Clone, PartialEq)]
pub enum CaseTest {
    /// Koşul modu: tam boolean ifade.
    Expr(Expr),
    /// Değer modu: `case 1` / `case 10, 20` (eşitlik).
    Eq(Expr),
    /// Değer modu: `case > 5` (ilişkisel).
    Rel(RelOp, Expr),
}

/// Tek `case` dalı (birden çok test + gövde).
#[derive(Debug, Clone, PartialEq)]
pub struct SwitchCase {
    pub tests: Vec<CaseTest>,
    pub body: Block,
    pub line: u32,
    pub col: u32,
}

/// İfade düğümü + kaynak konumu (statement için).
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

/// Statement türleri.
#[derive(Debug, Clone, PartialEq)]
pub enum StmtKind {
    /// `[temp(r,w)] [vis] var|val ad[: T] = expr`
    VarDecl {
        visibility: Visibility,
        mutability: Mutability,
        temp: Option<TempQuota>,
        name: String,
        ty: Option<TypeTag>,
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
        ty: Option<TypeTag>,
        init: Expr,
        cond: Expr,
        step: Box<Stmt>,
        body: Block,
    },
    ForIn {
        key: String,
        value: String,
        /// `pairs(tbl)` çağrısı (parser `pairs` özel formunu doğrular).
        iterable: Expr,
        body: Block,
    },
    Switch {
        /// `None` => koşul modu; `Some(expr)` => değer modu.
        subject: Option<Expr>,
        cases: Vec<SwitchCase>,
        default: Option<Block>,
    },
    Break,
    Continue,
    Try {
        body: Block,
        catch_name: String,
        catch_body: Block,
    },
    Block(Block),
    Empty,
}

/// Kök program.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Program {
    pub items: Vec<Stmt>,
}
