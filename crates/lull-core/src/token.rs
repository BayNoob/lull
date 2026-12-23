//! `lull` token types.

use std::fmt;

/// A single token produced by the lexer.
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    /// 1-based line.
    pub line: u32,
    /// 1-based column.
    pub col: u32,
    /// Is there at least one newline (or the start of the file) before this token?
    pub newline_before: bool,
}

impl Token {
    pub fn new(kind: TokenKind, line: u32, col: u32, newline_before: bool) -> Self {
        Self {
            kind,
            line,
            col,
            newline_before,
        }
    }

    /// Same variant? (`discriminant` comparison for tokens with payloads.)
    pub fn is_variant(&self, other: &TokenKind) -> bool {
        std::mem::discriminant(&self.kind) == std::mem::discriminant(other)
    }
}

impl TokenKind {
    /// Do two token kinds share the same variant?
    pub fn same_variant(&self, other: &TokenKind) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

/// One piece of an interpolated string token.
#[derive(Debug, Clone, PartialEq)]
pub enum StringPart {
    /// Decoded literal text.
    Literal(String),
    /// Source text of a `{expr}` interpolation with the position of its first character.
    Expr {
        source: String,
        line: u32,
        col: u32,
    },
}

/// Token kinds.
#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    // --- Literals ---
    Number(f64),
    String(String),
    /// A double-quoted string containing at least one `{expr}` interpolation.
    InterpString(Vec<StringPart>),
    Ident(String),

    // --- Keywords ---
    Var,
    Val,
    Temp,
    Local,
    Private,
    Global,
    Public,
    Function,
    Return,
    If,
    Elseif,
    Else,
    Then,
    While,
    For,
    In,
    Do,
    Loop,
    Repeat,
    Until,
    Switch,
    Case,
    Default,
    Break,
    Continue,
    Try,
    Catch,
    Class,
    And,
    Or,
    Not,
    True,
    False,
    Nil,
    Import,

    // --- Punctuation / operators ---
    Dot,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Colon,
    Semicolon,
    Question,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    Eq,
    EqEq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,
    CaretEq,
    PlusPlus,
    MinusMinus,
    Eof,
}

impl TokenKind {
    /// Human-readable mnemonic (for the disassembler / tests / error messages).
    pub fn mnemonic(&self) -> String {
        match self {
            TokenKind::Number(n) => format!("Number({})", n),
            TokenKind::String(s) => format!("String({:?})", s),
            TokenKind::InterpString(parts) => {
                let mut out = String::from("InterpString(");
                for (i, part) in parts.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    match part {
                        StringPart::Literal(s) => out.push_str(&format!("{:?}", s)),
                        StringPart::Expr { source, .. } => {
                            out.push_str(&format!("{{{}}}", source.trim()))
                        }
                    }
                }
                out.push(')');
                out
            }
            TokenKind::Ident(s) => format!("Ident({})", s),
            TokenKind::Var => "var".into(),
            TokenKind::Val => "val".into(),
            TokenKind::Temp => "temp".into(),
            TokenKind::Local => "local".into(),
            TokenKind::Private => "private".into(),
            TokenKind::Global => "global".into(),
            TokenKind::Public => "public".into(),
            TokenKind::Function => "function".into(),
            TokenKind::Return => "return".into(),
            TokenKind::If => "if".into(),
            TokenKind::Elseif => "elseif".into(),
            TokenKind::Else => "else".into(),
            TokenKind::Then => "then".into(),
            TokenKind::While => "while".into(),
            TokenKind::For => "for".into(),
            TokenKind::In => "in".into(),
            TokenKind::Do => "do".into(),
            TokenKind::Loop => "loop".into(),
            TokenKind::Repeat => "repeat".into(),
            TokenKind::Until => "until".into(),
            TokenKind::Switch => "switch".into(),
            TokenKind::Case => "case".into(),
            TokenKind::Default => "default".into(),
            TokenKind::Break => "break".into(),
            TokenKind::Continue => "continue".into(),
            TokenKind::Try => "try".into(),
            TokenKind::Catch => "catch".into(),
            TokenKind::Class => "class".into(),
            TokenKind::And => "and".into(),
            TokenKind::Or => "or".into(),
            TokenKind::Not => "not".into(),
            TokenKind::True => "true".into(),
            TokenKind::False => "false".into(),
            TokenKind::Nil => "nil".into(),
            TokenKind::Import => "import".into(),
            TokenKind::Dot => ".".into(),
            TokenKind::LParen => "(".into(),
            TokenKind::RParen => ")".into(),
            TokenKind::LBracket => "[".into(),
            TokenKind::RBracket => "]".into(),
            TokenKind::LBrace => "{".into(),
            TokenKind::RBrace => "}".into(),
            TokenKind::Comma => ",".into(),
            TokenKind::Colon => ":".into(),
            TokenKind::Semicolon => ";".into(),
            TokenKind::Question => "?".into(),
            TokenKind::Plus => "+".into(),
            TokenKind::Minus => "-".into(),
            TokenKind::Star => "*".into(),
            TokenKind::Slash => "/".into(),
            TokenKind::Percent => "%".into(),
            TokenKind::Caret => "^".into(),
            TokenKind::Eq => "=".into(),
            TokenKind::EqEq => "==".into(),
            TokenKind::Ne => "!=".into(),
            TokenKind::Lt => "<".into(),
            TokenKind::Le => "<=".into(),
            TokenKind::Gt => ">".into(),
            TokenKind::Ge => ">=".into(),
            TokenKind::PlusEq => "+=".into(),
            TokenKind::MinusEq => "-=".into(),
            TokenKind::StarEq => "*=".into(),
            TokenKind::SlashEq => "/=".into(),
            TokenKind::PercentEq => "%=".into(),
            TokenKind::CaretEq => "^=".into(),
            TokenKind::PlusPlus => "++".into(),
            TokenKind::MinusMinus => "--".into(),
            TokenKind::Eof => "<eof>".into(),
        }
    }
}

impl fmt::Display for TokenKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.mnemonic())
    }
}

impl fmt::Display for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({}:{})", self.kind.mnemonic(), self.line, self.col)
    }
}
