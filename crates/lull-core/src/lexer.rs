//! `lull` lexer: turns source text into a token stream (SPEC §2).

use crate::error::{ErrorKind, LullError};
use crate::token::{StringPart, Token, TokenKind};

/// Splits source into tokens. The returned vector always ends with `TokenKind::Eof`.
///
/// - Lines/columns are 1-based.
/// - `newline_before` tells whether there was at least one newline (or the start of the file) before the token.
/// - `#` immediately followed by `[[` => block comment up to `]]` (does not nest); any other `#` runs to end of line.
pub fn lex(source: &str, _source_name: &str) -> Result<Vec<Token>, LullError> {
    let chars: Vec<char> = source.chars().collect();
    // A UTF-8 BOM (U+FEFF) at the start of the file is skipped as zero-width.
    let start = if chars.first() == Some(&'\u{FEFF}') { 1 } else { 0 };
    let mut lx = Lexer {
        chars: &chars,
        i: start,
        line: 1,
        col: 1,
        newline_before: true,
    };
    let mut out = Vec::new();
    loop {
        let tok = lx.next_token()?;
        let is_eof = matches!(tok.kind, TokenKind::Eof);
        out.push(tok);
        if is_eof {
            break;
        }
    }
    Ok(out)
}

struct Lexer<'a> {
    chars: &'a [char],
    i: usize,
    line: u32,
    col: u32,
    newline_before: bool,
}

impl<'a> Lexer<'a> {
    fn peek(&self, k: usize) -> Option<char> {
        self.chars.get(self.i + k).copied()
    }

    fn advance(&mut self) -> Option<char> {
        let c = self.peek(0)?;
        self.i += 1;
        if c == '\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(c)
    }

    fn err(&self, message: impl Into<String>, line: u32, col: u32) -> LullError {
        LullError::at(ErrorKind::SyntaxError, message, line, col)
    }

    /// Skips newlines / whitespace / comments; updates the `newline_before` flag.
    fn skip_trivia(&mut self) -> Result<(), LullError> {
        loop {
            match self.peek(0) {
                Some(' ') | Some('\t') | Some('\r') => {
                    self.advance();
                }
                Some('\n') => {
                    self.advance();
                    self.newline_before = true;
                }
                Some('#') => {
                    let start_line = self.line;
                    let start_col = self.col;
                    if self.peek(1) == Some('[') && self.peek(2) == Some('[') {
                        // Block comment: #[[ ... ]]
                        self.advance();
                        self.advance();
                        self.advance();
                        let mut closed = false;
                        while self.i < self.chars.len() {
                            if self.peek(0) == Some(']') && self.peek(1) == Some(']') {
                                self.advance();
                                self.advance();
                                closed = true;
                                break;
                            }
                            if self.advance() == Some('\n') {
                                self.newline_before = true;
                            }
                        }
                        if !closed {
                            return Err(self.err(
                                "Unterminated block comment: expected ']]'",
                                start_line,
                                start_col,
                            ));
                        }
                    } else {
                        // Single-line comment: up to the end of the line.
                        while let Some(c) = self.peek(0) {
                            if c == '\n' {
                                break;
                            }
                            self.advance();
                        }
                    }
                }
                _ => break,
            }
        }
        Ok(())
    }

    fn next_token(&mut self) -> Result<Token, LullError> {
        self.skip_trivia()?;
        let nl = self.newline_before;
        let line = self.line;
        let col = self.col;
        self.newline_before = false;

        let Some(c) = self.peek(0) else {
            return Ok(Token::new(TokenKind::Eof, line, col, nl));
        };

        let kind = match c {
            '0'..='9' => self.lex_number(line, col)?,
            '"' => self.lex_string(line, col)?,
            c if is_ident_start(c) => {
                let kind = self.lex_ident();
                // The word `temp` is handled specially; here only the token is produced.
                kind
            }
            '.' => {
                self.advance();
                TokenKind::Dot
            }
            '(' => {
                self.advance();
                TokenKind::LParen
            }
            ')' => {
                self.advance();
                TokenKind::RParen
            }
            '[' => {
                self.advance();
                TokenKind::LBracket
            }
            ']' => {
                self.advance();
                TokenKind::RBracket
            }
            '{' => {
                self.advance();
                TokenKind::LBrace
            }
            '}' => {
                self.advance();
                TokenKind::RBrace
            }
            ',' => {
                self.advance();
                TokenKind::Comma
            }
            ':' => {
                self.advance();
                TokenKind::Colon
            }
            ';' => {
                self.advance();
                TokenKind::Semicolon
            }
            '?' => {
                self.advance();
                TokenKind::Question
            }
            '+' => {
                self.advance();
                if self.peek(0) == Some('+') {
                    self.advance();
                    TokenKind::PlusPlus
                } else if self.peek(0) == Some('=') {
                    self.advance();
                    TokenKind::PlusEq
                } else {
                    TokenKind::Plus
                }
            }
            '-' => {
                self.advance();
                if self.peek(0) == Some('-') {
                    self.advance();
                    TokenKind::MinusMinus
                } else if self.peek(0) == Some('=') {
                    self.advance();
                    TokenKind::MinusEq
                } else {
                    TokenKind::Minus
                }
            }
            '*' => {
                self.advance();
                if self.peek(0) == Some('=') {
                    self.advance();
                    TokenKind::StarEq
                } else {
                    TokenKind::Star
                }
            }
            '/' => {
                self.advance();
                if self.peek(0) == Some('=') {
                    self.advance();
                    TokenKind::SlashEq
                } else {
                    TokenKind::Slash
                }
            }
            '%' => {
                self.advance();
                if self.peek(0) == Some('=') {
                    self.advance();
                    TokenKind::PercentEq
                } else {
                    TokenKind::Percent
                }
            }
            '^' => {
                self.advance();
                if self.peek(0) == Some('=') {
                    self.advance();
                    TokenKind::CaretEq
                } else {
                    TokenKind::Caret
                }
            }
            '=' => {
                if self.peek(1) == Some('!') {
                    return Err(self.err("Invalid operator '=!'; use '!='", line, col));
                }
                self.advance();
                if self.peek(0) == Some('=') {
                    self.advance();
                    TokenKind::EqEq
                } else {
                    TokenKind::Eq
                }
            }
            '!' => {
                if self.peek(1) == Some('=') {
                    self.advance();
                    self.advance();
                    TokenKind::Ne
                } else {
                    return Err(self.err("Invalid operator '!'; use '!='", line, col));
                }
            }
            '<' => {
                self.advance();
                if self.peek(0) == Some('=') {
                    self.advance();
                    TokenKind::Le
                } else {
                    TokenKind::Lt
                }
            }
            '>' => {
                self.advance();
                if self.peek(0) == Some('=') {
                    self.advance();
                    TokenKind::Ge
                } else {
                    TokenKind::Gt
                }
            }
            other => {
                return Err(self.err(
                    format!("Unexpected character: '{}'", other),
                    line,
                    col,
                ));
            }
        };
        Ok(Token::new(kind, line, col, nl))
    }

    fn lex_number(&mut self, _line: u32, _col: u32) -> Result<TokenKind, LullError> {
        let start = self.i;
        while matches!(self.peek(0), Some('0'..='9')) {
            self.advance();
        }
        // A decimal point is consumed only when followed by a digit:
        // `42.toString()` => Number(42), Dot, Ident("toString").
        if self.peek(0) == Some('.') && matches!(self.peek(1), Some('0'..='9')) {
            self.advance(); // '.'
            while matches!(self.peek(0), Some('0'..='9')) {
                self.advance();
            }
        }
        let text: String = self.chars[start..self.i].iter().collect();
        let value: f64 = text
            .parse()
            .map_err(|_| LullError::new(ErrorKind::SyntaxError, "Invalid number literal"))?;
        Ok(TokenKind::Number(value))
    }

    fn lex_string(&mut self, start_line: u32, start_col: u32) -> Result<TokenKind, LullError> {
        self.advance(); // opening "
        let mut lit = String::new();
        let mut parts: Vec<StringPart> = Vec::new();
        loop {
            match self.peek(0) {
                None => {
                    return Err(self.err("Unterminated string", start_line, start_col));
                }
                Some('\n') => {
                    return Err(self.err("Unterminated string", start_line, start_col));
                }
                Some('"') => {
                    self.advance();
                    if parts.is_empty() {
                        return Ok(TokenKind::String(lit));
                    }
                    if !lit.is_empty() {
                        parts.push(StringPart::Literal(lit));
                    }
                    return Ok(TokenKind::InterpString(parts));
                }
                Some('}') => {
                    let line = self.line;
                    let col = self.col;
                    return Err(self.err(
                        "Unescaped '}' in string (use '\\}')",
                        line,
                        col,
                    ));
                }
                Some('\\') => {
                    let esc_line = self.line;
                    let esc_col = self.col;
                    self.advance();
                    let Some(e) = self.peek(0) else {
                        return Err(self.err("Unterminated string", start_line, start_col));
                    };
                    let decoded = match e {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        '"' => '"',
                        '\\' => '\\',
                        '{' => '{',
                        '}' => '}',
                        other => {
                            return Err(self.err(
                                format!("Invalid escape sequence: '\\{}'", other),
                                esc_line,
                                esc_col,
                            ));
                        }
                    };
                    self.advance();
                    lit.push(decoded);
                }
                Some('{') => {
                    let brace_line = self.line;
                    let brace_col = self.col;
                    self.advance(); // '{'
                    let expr_line = self.line;
                    let expr_col = self.col;
                    let expr_start = self.i;
                    let mut depth = 0usize;
                    loop {
                        match self.peek(0) {
                            None | Some('\n') => {
                                return Err(self.err(
                                    "Unterminated interpolation: expected '}'",
                                    brace_line,
                                    brace_col,
                                ));
                            }
                            Some('"') => {
                                if self.skip_nested_string().is_err() {
                                    return Err(self.err(
                                        "Unterminated interpolation: expected '}'",
                                        brace_line,
                                        brace_col,
                                    ));
                                }
                            }
                            Some('{') => {
                                depth += 1;
                                self.advance();
                            }
                            Some('}') => {
                                if depth == 0 {
                                    let expr_end = self.i;
                                    let source: String =
                                        self.chars[expr_start..expr_end].iter().collect();
                                    self.advance(); // closing '}'
                                    if source.trim().is_empty() {
                                        return Err(self.err(
                                            "Empty interpolation '{}' in string",
                                            brace_line,
                                            brace_col,
                                        ));
                                    }
                                    if !lit.is_empty() {
                                        parts.push(StringPart::Literal(std::mem::take(&mut lit)));
                                    }
                                    parts.push(StringPart::Expr {
                                        source,
                                        line: expr_line,
                                        col: expr_col,
                                    });
                                    break;
                                }
                                depth -= 1;
                                self.advance();
                            }
                            Some(_) => {
                                self.advance();
                            }
                        }
                    }
                }
                Some(c) => {
                    self.advance();
                    lit.push(c);
                }
            }
        }
    }

    /// Skips a nested string literal (including any `{...}` interpolations inside it)
    /// while scanning the expression of an outer interpolation. The extracted
    /// source is lexed normally afterwards, so escapes are only checked there.
    fn skip_nested_string(&mut self) -> Result<(), LullError> {
        let start_line = self.line;
        let start_col = self.col;
        self.advance(); // opening "
        loop {
            match self.peek(0) {
                None | Some('\n') => {
                    return Err(self.err(
                        "Unterminated string in interpolation",
                        start_line,
                        start_col,
                    ));
                }
                Some('"') => {
                    self.advance();
                    return Ok(());
                }
                Some('\\') => {
                    self.advance();
                    if matches!(self.peek(0), None | Some('\n')) {
                        return Err(self.err(
                            "Unterminated string in interpolation",
                            start_line,
                            start_col,
                        ));
                    }
                    self.advance();
                }
                Some('{') => {
                    let brace_line = self.line;
                    let brace_col = self.col;
                    self.advance();
                    let mut depth = 0usize;
                    loop {
                        match self.peek(0) {
                            None | Some('\n') => {
                                return Err(self.err(
                                    "Unterminated interpolation: expected '}'",
                                    brace_line,
                                    brace_col,
                                ));
                            }
                            Some('"') => {
                                if self.skip_nested_string().is_err() {
                                    return Err(self.err(
                                        "Unterminated interpolation: expected '}'",
                                        brace_line,
                                        brace_col,
                                    ));
                                }
                            }
                            Some('{') => {
                                depth += 1;
                                self.advance();
                            }
                            Some('}') => {
                                self.advance();
                                if depth == 0 {
                                    break;
                                }
                                depth -= 1;
                            }
                            Some(_) => {
                                self.advance();
                            }
                        }
                    }
                }
                Some(_) => {
                    self.advance();
                }
            }
        }
    }

    fn lex_ident(&mut self) -> TokenKind {
        let start = self.i;
        while matches!(self.peek(0), Some(c) if is_ident_continue(c)) {
            self.advance();
        }
        let text: String = self.chars[start..self.i].iter().collect();
        match text.as_str() {
            "var" => TokenKind::Var,
            "val" => TokenKind::Val,
            "temp" => TokenKind::Temp,
            "local" => TokenKind::Local,
            "private" => TokenKind::Private,
            "global" => TokenKind::Global,
            "public" => TokenKind::Public,
            "function" => TokenKind::Function,
            "return" => TokenKind::Return,
            "if" => TokenKind::If,
            "elseif" => TokenKind::Elseif,
            "else" => TokenKind::Else,
            "then" => TokenKind::Then,
            "while" => TokenKind::While,
            "for" => TokenKind::For,
            "in" => TokenKind::In,
            "do" => TokenKind::Do,
            "loop" => TokenKind::Loop,
            "repeat" => TokenKind::Repeat,
            "until" => TokenKind::Until,
            "switch" => TokenKind::Switch,
            "case" => TokenKind::Case,
            "default" => TokenKind::Default,
            "break" => TokenKind::Break,
            "continue" => TokenKind::Continue,
            "try" => TokenKind::Try,
            "catch" => TokenKind::Catch,
            "class" => TokenKind::Class,
            "and" => TokenKind::And,
            "or" => TokenKind::Or,
            "not" => TokenKind::Not,
            "true" => TokenKind::True,
            "false" => TokenKind::False,
            "nil" => TokenKind::Nil,
            "import" => TokenKind::Import,
            _ => TokenKind::Ident(text),
        }
    }
}

fn is_ident_start(c: char) -> bool {
    c == '_' || c.is_alphabetic()
}

fn is_ident_continue(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<TokenKind> {
        lex(src, "test.lull")
            .unwrap()
            .into_iter()
            .map(|t| t.kind)
            .collect()
    }

    fn lex_ok(src: &str) -> Vec<Token> {
        lex(src, "test.lull").unwrap()
    }

    fn lex_err(src: &str) -> LullError {
        lex(src, "test.lull").expect_err("lex should have failed")
    }

    #[test]
    fn empty_source_only_eof() {
        assert_eq!(kinds(""), vec![TokenKind::Eof]);
        assert_eq!(kinds("   \n\t\n"), vec![TokenKind::Eof]);
    }

    #[test]
    fn line_comment() {
        assert_eq!(
            kinds("var x = 1 # comment\nvar y = 2"),
            vec![
                TokenKind::Var,
                TokenKind::Ident("x".into()),
                TokenKind::Eq,
                TokenKind::Number(1.0),
                TokenKind::Var,
                TokenKind::Ident("y".into()),
                TokenKind::Eq,
                TokenKind::Number(2.0),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn hash_inside_string_is_not_comment() {
        assert_eq!(
            kinds("\"# not a comment\""),
            vec![TokenKind::String("# not a comment".into()), TokenKind::Eof]
        );
    }

    #[test]
    fn block_comment_basic() {
        let toks = kinds("1 #[[ comment\nline2 ]] 2");
        assert_eq!(
            toks,
            vec![
                TokenKind::Number(1.0),
                TokenKind::Number(2.0),
                TokenKind::Eof
            ]
        );
    }

    #[test]
    fn block_comment_with_single_and_double_brackets_inside() {
        // An inner `[`, `]`, `[]` does not close it; only `]]` closes it.
        let toks = kinds("1 #[[ a [ b ] c [] d ] ] e ]] 2");
        assert_eq!(
            toks,
            vec![
                TokenKind::Number(1.0),
                TokenKind::Number(2.0),
                TokenKind::Eof
            ]
        );
    }

    #[test]
    fn block_comment_not_nested() {
        // Nested #[[ does not open; the first ]] closes.
        let toks = kinds("1 #[[ #[[ ]] 2");
        assert_eq!(
            toks,
            vec![
                TokenKind::Number(1.0),
                TokenKind::Number(2.0),
                TokenKind::Eof
            ]
        );
    }

    #[test]
    fn unterminated_block_comment_errors_at_start() {
        let e = lex_err("var x = 1\n  #[[ unterminated\n");
        assert_eq!(e.kind, ErrorKind::SyntaxError);
        assert_eq!((e.line, e.col), (Some(2), Some(3)));
    }

    #[test]
    fn hash_then_bracket_not_block_comment() {
        // If `#` is not immediately followed by `[[`, it is a single-line comment.
        let toks = kinds("# [ [ comment\n1");
        assert_eq!(toks, vec![TokenKind::Number(1.0), TokenKind::Eof]);
    }

    #[test]
    fn numbers_and_dot_disambiguation() {
        assert_eq!(
            kinds("3.14"),
            vec![TokenKind::Number(3.14), TokenKind::Eof]
        );
        assert_eq!(
            kinds("42.toString()"),
            vec![
                TokenKind::Number(42.0),
                TokenKind::Dot,
                TokenKind::Ident("toString".into()),
                TokenKind::LParen,
                TokenKind::RParen,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn no_exponent_notation() {
        assert_eq!(
            kinds("1e5"),
            vec![
                TokenKind::Number(1.0),
                TokenKind::Ident("e5".into()),
                TokenKind::Eof
            ]
        );
    }

    #[test]
    fn string_and_method_chain() {
        assert_eq!(
            kinds("\"abc\".upper()"),
            vec![
                TokenKind::String("abc".into()),
                TokenKind::Dot,
                TokenKind::Ident("upper".into()),
                TokenKind::LParen,
                TokenKind::RParen,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn string_escapes() {
        assert_eq!(
            kinds(r#""a\nb\tc\rd\"e\\f""#),
            vec![
                TokenKind::String("a\nb\tc\rd\"e\\f".into()),
                TokenKind::Eof
            ]
        );
    }

    #[test]
    fn unterminated_string_errors() {
        let e = lex_err("var s = \"abc");
        assert_eq!(e.kind, ErrorKind::SyntaxError);
        assert_eq!((e.line, e.col), (Some(1), Some(9)));

        let e = lex_err("var s = \"abc\ndef\"");
        assert_eq!(e.kind, ErrorKind::SyntaxError);
    }

    #[test]
    fn invalid_escape_errors() {
        let e = lex_err(r#""a\q""#);
        assert_eq!(e.kind, ErrorKind::SyntaxError);
        assert_eq!((e.line, e.col), (Some(1), Some(3)));
    }

    #[test]
    fn ne_and_invalid_assign_not() {
        assert_eq!(
            kinds("a != b"),
            vec![
                TokenKind::Ident("a".into()),
                TokenKind::Ne,
                TokenKind::Ident("b".into()),
                TokenKind::Eof
            ]
        );
        let e = lex_err("0 =! 0");
        assert_eq!(e.kind, ErrorKind::SyntaxError);
        assert!(e.message.contains("!="), "message: {}", e.message);
        assert_eq!((e.line, e.col), (Some(1), Some(3)));
    }

    #[test]
    fn bang_alone_is_error() {
        let e = lex_err("!true");
        assert_eq!(e.kind, ErrorKind::SyntaxError);
    }

    #[test]
    fn underscore_identifier() {
        assert_eq!(
            kinds("_ x_1 _a"),
            vec![
                TokenKind::Ident("_".into()),
                TokenKind::Ident("x_1".into()),
                TokenKind::Ident("_a".into()),
                TokenKind::Eof
            ]
        );
    }

    #[test]
    fn all_operators() {
        assert_eq!(
            kinds("++ -- += -= *= /= %= ^= + - * / % ^ = == != < <= > >= . ( ) [ ] { } , : ; ?"),
            vec![
                TokenKind::PlusPlus,
                TokenKind::MinusMinus,
                TokenKind::PlusEq,
                TokenKind::MinusEq,
                TokenKind::StarEq,
                TokenKind::SlashEq,
                TokenKind::PercentEq,
                TokenKind::CaretEq,
                TokenKind::Plus,
                TokenKind::Minus,
                TokenKind::Star,
                TokenKind::Slash,
                TokenKind::Percent,
                TokenKind::Caret,
                TokenKind::Eq,
                TokenKind::EqEq,
                TokenKind::Ne,
                TokenKind::Lt,
                TokenKind::Le,
                TokenKind::Gt,
                TokenKind::Ge,
                TokenKind::Dot,
                TokenKind::LParen,
                TokenKind::RParen,
                TokenKind::LBracket,
                TokenKind::RBracket,
                TokenKind::LBrace,
                TokenKind::RBrace,
                TokenKind::Comma,
                TokenKind::Colon,
                TokenKind::Semicolon,
                TokenKind::Question,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn keywords() {
        assert_eq!(
            kinds("var val temp local private global public function return if elseif else then while for in do loop repeat until switch case default break continue try catch class and or not true false nil import"),
            vec![
                TokenKind::Var,
                TokenKind::Val,
                TokenKind::Temp,
                TokenKind::Local,
                TokenKind::Private,
                TokenKind::Global,
                TokenKind::Public,
                TokenKind::Function,
                TokenKind::Return,
                TokenKind::If,
                TokenKind::Elseif,
                TokenKind::Else,
                TokenKind::Then,
                TokenKind::While,
                TokenKind::For,
                TokenKind::In,
                TokenKind::Do,
                TokenKind::Loop,
                TokenKind::Repeat,
                TokenKind::Until,
                TokenKind::Switch,
                TokenKind::Case,
                TokenKind::Default,
                TokenKind::Break,
                TokenKind::Continue,
                TokenKind::Try,
                TokenKind::Catch,
                TokenKind::Class,
                TokenKind::And,
                TokenKind::Or,
                TokenKind::Not,
                TokenKind::True,
                TokenKind::False,
                TokenKind::Nil,
                TokenKind::Import,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn line_col_and_newline_before() {
        let toks = lex_ok("var a = 1\n  a = a + 1\n");
        // var(1:1) a(1:5) =(1:7) 1(1:9) a(2:3) =(2:5) a(2:7) +(2:9) 1(2:11) eof
        let expected = [
            (TokenKind::Var, 1, 1, true),
            (TokenKind::Ident("a".into()), 1, 5, false),
            (TokenKind::Eq, 1, 7, false),
            (TokenKind::Number(1.0), 1, 9, false),
            (TokenKind::Ident("a".into()), 2, 3, true),
            (TokenKind::Eq, 2, 5, false),
            (TokenKind::Ident("a".into()), 2, 7, false),
            (TokenKind::Plus, 2, 9, false),
            (TokenKind::Number(1.0), 2, 11, false),
        ];
        assert_eq!(toks.len(), expected.len() + 1);
        for (i, (k, l, c, nl)) in expected.iter().enumerate() {
            assert_eq!(toks[i].kind, *k, "token {}", i);
            assert_eq!((toks[i].line, toks[i].col), (*l, *c), "token {}", i);
            assert_eq!(toks[i].newline_before, *nl, "token {}", i);
        }
    }

    #[test]
    fn newline_before_true_for_first_token_and_after_block_comment_with_newline() {
        let toks = lex_ok("1 #[[\n]] 2");
        assert!(toks[0].newline_before);
        assert!(toks[1].newline_before);
        assert_eq!((toks[1].line, toks[1].col), (2, 4));
    }

    #[test]
    fn block_comment_without_newline_does_not_set_flag() {
        let toks = lex_ok("1 #[[ x ]] 2");
        assert!(!toks[1].newline_before);
    }

    #[test]
    fn unknown_char_errors_with_pos() {
        let e = lex_err("var x = @");
        assert_eq!(e.kind, ErrorKind::SyntaxError);
        assert_eq!((e.line, e.col), (Some(1), Some(9)));
    }

    #[test]
    fn crlf_source() {
        let toks = lex_ok("var a = 1\r\nvar b = 2\r\n");
        let b = toks
            .iter()
            .find(|t| matches!(&t.kind, TokenKind::Ident(s) if s == "b"))
            .unwrap();
        assert_eq!((b.line, b.col), (2, 5));
        assert!(!b.newline_before);
        // The `var` token at the start of the line carries the newline flag.
        let var2 = toks
            .iter()
            .filter(|t| matches!(t.kind, TokenKind::Var))
            .nth(1)
            .unwrap();
        assert_eq!((var2.line, var2.col), (2, 1));
        assert!(var2.newline_before);
    }

    // ------------------------------------------------------------------
    // String interpolation
    // ------------------------------------------------------------------

    #[test]
    fn interpolation_splits_literal_and_expression() {
        assert_eq!(
            kinds("\"score: {score}\""),
            vec![
                TokenKind::InterpString(vec![
                    StringPart::Literal("score: ".into()),
                    StringPart::Expr {
                        source: "score".into(),
                        line: 1,
                        col: 10,
                    },
                ]),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn interpolation_handles_adjacent_and_multiple_parts() {
        assert_eq!(
            kinds("\"{a}{b}\""),
            vec![
                TokenKind::InterpString(vec![
                    StringPart::Expr {
                        source: "a".into(),
                        line: 1,
                        col: 3,
                    },
                    StringPart::Expr {
                        source: "b".into(),
                        line: 1,
                        col: 6,
                    },
                ]),
                TokenKind::Eof,
            ]
        );
        assert_eq!(
            kinds("\"x={a} and y={b}!\""),
            vec![
                TokenKind::InterpString(vec![
                    StringPart::Literal("x=".into()),
                    StringPart::Expr {
                        source: "a".into(),
                        line: 1,
                        col: 5,
                    },
                    StringPart::Literal(" and y=".into()),
                    StringPart::Expr {
                        source: "b".into(),
                        line: 1,
                        col: 15,
                    },
                    StringPart::Literal("!".into()),
                ]),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn interpolation_escaped_braces_stay_literal() {
        assert_eq!(
            kinds(r#""\{x\}""#),
            vec![TokenKind::String("{x}".into()), TokenKind::Eof]
        );
        assert_eq!(
            kinds(r#""a \{b\} {c}""#),
            vec![
                TokenKind::InterpString(vec![
                    StringPart::Literal("a {b} ".into()),
                    StringPart::Expr {
                        source: "c".into(),
                        line: 1,
                        col: 11,
                    },
                ]),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn interpolation_combines_escapes_and_nested_braces_or_strings() {
        assert_eq!(
            kinds("\"a\\t{b}\\nc\""),
            vec![
                TokenKind::InterpString(vec![
                    StringPart::Literal("a\t".into()),
                    StringPart::Expr {
                        source: "b".into(),
                        line: 1,
                        col: 6,
                    },
                    StringPart::Literal("\nc".into()),
                ]),
                TokenKind::Eof,
            ]
        );

        // A `}` inside nested braces or a nested string must not end the interpolation.
        let toks = kinds("\"v={ {\"a}b\"} }\"");
        match &toks[0] {
            TokenKind::InterpString(parts) => {
                assert_eq!(parts.len(), 2);
                match &parts[1] {
                    StringPart::Expr { source, .. } => assert_eq!(source, " {\"a}b\"} "),
                    other => panic!("expected expression part, found: {:?}", other),
                }
            }
            other => panic!("expected InterpString, found: {:?}", other),
        }

        // Nested interpolation inside a nested string.
        let toks = kinds("\"outer {\"inner {x}\"} end\"");
        match &toks[0] {
            TokenKind::InterpString(parts) => {
                assert_eq!(parts.len(), 3);
                match &parts[1] {
                    StringPart::Expr { source, .. } => {
                        assert_eq!(source, "\"inner {x}\"")
                    }
                    other => panic!("expected expression part, found: {:?}", other),
                }
            }
            other => panic!("expected InterpString, found: {:?}", other),
        }
    }

    #[test]
    fn interpolation_errors_with_position() {
        let e = lex_err("\"a {} b\"");
        assert_eq!(e.kind, ErrorKind::SyntaxError);
        assert!(e.message.contains("Empty interpolation"), "message: {}", e.message);
        assert_eq!((e.line, e.col), (Some(1), Some(4)));

        let e = lex_err("\"a {   } b\"");
        assert_eq!(e.kind, ErrorKind::SyntaxError);
        assert!(e.message.contains("Empty interpolation"), "message: {}", e.message);

        let e = lex_err("\"a {x + 1\"");
        assert_eq!(e.kind, ErrorKind::SyntaxError);
        assert!(
            e.message.contains("Unterminated interpolation"),
            "message: {}",
            e.message
        );
        assert_eq!((e.line, e.col), (Some(1), Some(4)));

        let e = lex_err("\"a } b\"");
        assert_eq!(e.kind, ErrorKind::SyntaxError);
        assert!(e.message.contains("Unescaped '}'"), "message: {}", e.message);
        assert_eq!((e.line, e.col), (Some(1), Some(4)));

        // Interpolations are single-line.
        let e = lex_err("\"a {x +\n y} b\"");
        assert_eq!(e.kind, ErrorKind::SyntaxError);
        assert!(
            e.message.contains("Unterminated interpolation"),
            "message: {}",
            e.message
        );
    }
}
