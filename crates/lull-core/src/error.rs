//! `lull` hata türleri.
//!
//! Tüm lexer / parser / derleyici / VM hataları `LullError` ile temsil edilir.
//! `kind`, SPEC §11'deki standart `kind` string'lerinden biridir.

use std::fmt;

/// Standart hata türleri (SPEC §11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    SyntaxError,
    TypeError,
    MutabilityError,
    TempExpiredError,
    TempError,
    AccessError,
    ValueError,
    ImportError,
    RuntimeError,
}

impl ErrorKind {
    /// `err.kind` tablosunda ve CLI çıktısında kullanılan ad.
    pub fn as_str(&self) -> &'static str {
        match self {
            ErrorKind::SyntaxError => "SyntaxError",
            ErrorKind::TypeError => "TypeError",
            ErrorKind::MutabilityError => "MutabilityError",
            ErrorKind::TempExpiredError => "TempExpiredError",
            ErrorKind::TempError => "TempError",
            ErrorKind::AccessError => "AccessError",
            ErrorKind::ValueError => "ValueError",
            ErrorKind::ImportError => "ImportError",
            ErrorKind::RuntimeError => "RuntimeError",
        }
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Kaynak konumlu `lull` hatası.
#[derive(Debug, Clone, PartialEq)]
pub struct LullError {
    pub kind: ErrorKind,
    pub message: String,
    /// 1 tabanlı satır (varsa).
    pub line: Option<u32>,
    /// 1 tabanlı sütun (varsa).
    pub col: Option<u32>,
}

impl LullError {
    /// Konumsuz genel hata.
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            line: None,
            col: None,
        }
    }

    /// Konumlu hata.
    pub fn at(
        kind: ErrorKind,
        message: impl Into<String>,
        line: u32,
        col: u32,
    ) -> Self {
        Self {
            kind,
            message: message.into(),
            line: Some(line),
            col: Some(col),
        }
    }

    /// `SyntaxError` kısayolu.
    pub fn syntax(message: impl Into<String>, line: u32, col: u32) -> Self {
        Self::at(ErrorKind::SyntaxError, message, line, col)
    }

    /// `TempError` kısayolu (lex/parse anında konumlu).
    pub fn temp(message: impl Into<String>, line: u32, col: u32) -> Self {
        Self::at(ErrorKind::TempError, message, line, col)
    }

    /// Konumu olan bir hataya konum ekler (varsa dokunmaz).
    pub fn with_pos(mut self, line: u32, col: u32) -> Self {
        if self.line.is_none() {
            self.line = Some(line);
            self.col = Some(col);
        }
        self
    }
}

impl fmt::Display for LullError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind.as_str(), self.message)?;
        match (self.line, self.col) {
            (Some(line), Some(col)) => write!(f, " ({}:{})", line, col),
            (Some(line), None) => write!(f, " (satir {})", line),
            _ => Ok(()),
        }
    }
}

impl std::error::Error for LullError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_kind_names() {
        assert_eq!(ErrorKind::SyntaxError.as_str(), "SyntaxError");
        assert_eq!(ErrorKind::TypeError.as_str(), "TypeError");
        assert_eq!(ErrorKind::MutabilityError.as_str(), "MutabilityError");
        assert_eq!(ErrorKind::TempExpiredError.as_str(), "TempExpiredError");
        assert_eq!(ErrorKind::TempError.as_str(), "TempError");
        assert_eq!(ErrorKind::AccessError.as_str(), "AccessError");
        assert_eq!(ErrorKind::ValueError.as_str(), "ValueError");
        assert_eq!(ErrorKind::ImportError.as_str(), "ImportError");
        assert_eq!(ErrorKind::RuntimeError.as_str(), "RuntimeError");
    }

    #[test]
    fn error_display_with_and_without_pos() {
        let e = LullError::syntax("beklenmeyen token", 3, 7);
        assert_eq!(e.to_string(), "SyntaxError: beklenmeyen token (3:7)");

        let e = LullError::new(ErrorKind::TypeError, "sayi bekleniyordu");
        assert_eq!(e.to_string(), "TypeError: sayi bekleniyordu");

        let e = LullError::temp("gecersiz hedef", 1, 2).with_pos(9, 9);
        assert_eq!(e.line, Some(1));
        assert_eq!(e.col, Some(2));
    }
}
