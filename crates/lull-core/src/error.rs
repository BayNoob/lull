//! `lull` error types.
//!
//! All lexer / parser / compiler / VM errors are represented by `LullError`.
//! `kind` is one of the standard `kind` strings from SPEC §11.

use std::fmt;

/// Standard error kinds (SPEC §11).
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
    /// Name used in the `err.kind` table and in CLI output.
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

    /// Parses a `kind` string from a caught error table. Unknown names fall back
    /// to `RuntimeError`.
    pub fn from_name(name: &str) -> ErrorKind {
        match name {
            "SyntaxError" => ErrorKind::SyntaxError,
            "TypeError" => ErrorKind::TypeError,
            "MutabilityError" => ErrorKind::MutabilityError,
            "TempExpiredError" => ErrorKind::TempExpiredError,
            "TempError" => ErrorKind::TempError,
            "AccessError" => ErrorKind::AccessError,
            "ValueError" => ErrorKind::ValueError,
            "ImportError" => ErrorKind::ImportError,
            _ => ErrorKind::RuntimeError,
        }
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A `lull` error with an optional source location.
#[derive(Debug, Clone, PartialEq)]
pub struct LullError {
    pub kind: ErrorKind,
    pub message: String,
    /// 1-based line (if available).
    pub line: Option<u32>,
    /// 1-based column (if available).
    pub col: Option<u32>,
    /// Source name / path (if available).
    pub file: Option<String>,
    /// Formatted call stack captured when a runtime error unwinds (if available).
    pub trace: Option<String>,
}

impl LullError {
    /// General error without a location.
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            line: None,
            col: None,
            file: None,
            trace: None,
        }
    }

    /// Error with a location.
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
            file: None,
            trace: None,
        }
    }

    /// `SyntaxError` shortcut.
    pub fn syntax(message: impl Into<String>, line: u32, col: u32) -> Self {
        Self::at(ErrorKind::SyntaxError, message, line, col)
    }

    /// `TempError` shortcut (with a location at lex/parse time).
    pub fn temp(message: impl Into<String>, line: u32, col: u32) -> Self {
        Self::at(ErrorKind::TempError, message, line, col)
    }

    /// Adds a location to an error that has none (leaves an existing one untouched).
    pub fn with_pos(mut self, line: u32, col: u32) -> Self {
        if self.line.is_none() {
            self.line = Some(line);
            self.col = Some(col);
        }
        self
    }

    /// Adds a source name to an error that has none (leaves an existing one untouched).
    pub fn with_file(mut self, file: &str) -> Self {
        if self.file.is_none() && !file.is_empty() {
            self.file = Some(file.to_string());
        }
        self
    }

    /// Adds a formatted call stack when none was captured yet.
    pub fn with_trace(mut self, trace: String) -> Self {
        if self.trace.is_none() {
            self.trace = Some(trace);
        }
        self
    }
}

impl fmt::Display for LullError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind.as_str(), self.message)?;
        match (self.line, self.col) {
            (Some(line), Some(col)) => write!(f, " ({}:{})", line, col),
            (Some(line), None) => write!(f, " (line {})", line),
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
        let e = LullError::syntax("unexpected token", 3, 7);
        assert_eq!(e.to_string(), "SyntaxError: unexpected token (3:7)");

        let e = LullError::new(ErrorKind::TypeError, "expected a number");
        assert_eq!(e.to_string(), "TypeError: expected a number");

        let e = LullError::temp("invalid target", 1, 2).with_pos(9, 9);
        assert_eq!(e.line, Some(1));
        assert_eq!(e.col, Some(2));
    }
}
