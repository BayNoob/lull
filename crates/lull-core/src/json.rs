//! Pure-Rust JSON parser and serializer for the built-in `import("json")` module.
//!
//! No external crates. JSON arrays become 0-based positional `Table`s and JSON
//! objects become string-keyed `Table`s. When serializing a unified `Table`,
//! a table whose occupied keys are exactly contiguous integers `0..n-1` (or an
//! empty table) is emitted as a JSON array; every other table is emitted as a
//! JSON object, and non-string keys in an object table raise `ValueError`.

use std::cell::RefCell;
use std::rc::Rc;

use crate::error::{ErrorKind, LullError};
use crate::table::Table;
use crate::value::{format_number, Value, View};

const MAX_DEPTH: usize = 256;

fn value_err(msg: impl Into<String>) -> LullError {
    LullError::new(ErrorKind::ValueError, msg)
}

// ----------------------------------------------------------------------
// Parser
// ----------------------------------------------------------------------

/// Parses a JSON document into a `lull` value.
pub fn parse_json(src: &str) -> Result<Value, LullError> {
    let mut parser = JsonParser {
        src,
        bytes: src.as_bytes(),
        pos: 0,
        depth: 0,
    };
    parser.skip_ws();
    if parser.pos >= parser.bytes.len() {
        return Err(value_err("invalid JSON at offset 0: empty input"));
    }
    let value = parser.parse_value()?;
    parser.skip_ws();
    if parser.pos < parser.bytes.len() {
        return Err(parser.err("unexpected trailing characters"));
    }
    Ok(value)
}

struct JsonParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> JsonParser<'a> {
    fn err(&self, msg: impl AsRef<str>) -> LullError {
        value_err(format!(
            "invalid JSON at offset {}: {}",
            self.pos,
            msg.as_ref()
        ))
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            match b {
                b' ' | b'\t' | b'\n' | b'\r' => self.pos += 1,
                _ => break,
            }
        }
    }

    fn parse_value(&mut self) -> Result<Value, LullError> {
        self.skip_ws();
        let Some(b) = self.peek() else {
            return Err(self.err("unexpected end of input"));
        };
        match b {
            b'n' => {
                self.expect_literal("null")?;
                Ok(Value::Nil)
            }
            b't' => {
                self.expect_literal("true")?;
                Ok(Value::True)
            }
            b'f' => {
                self.expect_literal("false")?;
                Ok(Value::False)
            }
            b'"' => Ok(Value::from_string(self.parse_string()?)),
            b'[' => self.parse_array(),
            b'{' => self.parse_object(),
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => Err(self.err("unexpected character")),
        }
    }

    fn expect_literal(&mut self, lit: &str) -> Result<(), LullError> {
        if self.src[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(())
        } else {
            Err(self.err(format!("expected '{}'", lit)))
        }
    }

    fn parse_number(&mut self) -> Result<Value, LullError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(self.err("leading zeros are not allowed"));
                }
            }
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(self.err("invalid number")),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.err("invalid number fraction"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.err("invalid number exponent"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let text = &self.src[start..self.pos];
        match text.parse::<f64>() {
            Ok(n) if n.is_finite() => Ok(Value::Number(n)),
            _ => Err(self.err("number is out of range")),
        }
    }

    fn parse_string(&mut self) -> Result<String, LullError> {
        if self.peek() != Some(b'"') {
            return Err(self.err("expected string"));
        }
        self.pos += 1;
        let mut out = String::new();
        loop {
            let Some(b) = self.peek() else {
                return Err(self.err("unterminated string"));
            };
            match b {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.pos += 1;
                    let Some(esc) = self.peek() else {
                        return Err(self.err("unterminated escape"));
                    };
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hi = self.parse_hex4()?;
                            let code = if (0xD800..=0xDBFF).contains(&hi) {
                                // High surrogate: require a following `\uXXXX` low surrogate.
                                if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                    return Err(self.err("unpaired high surrogate"));
                                }
                                self.pos += 2;
                                let lo = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&lo) {
                                    return Err(self.err("invalid low surrogate"));
                                }
                                0x1_0000 + (((hi as u32) - 0xD800) << 10) + ((lo as u32) - 0xDC00)
                            } else if (0xDC00..=0xDFFF).contains(&hi) {
                                return Err(self.err("unpaired low surrogate"));
                            } else {
                                hi as u32
                            };
                            match char::from_u32(code) {
                                Some(ch) => out.push(ch),
                                None => return Err(self.err("invalid unicode escape")),
                            }
                        }
                        _ => return Err(self.err("invalid escape sequence")),
                    }
                }
                0x00..=0x1F => return Err(self.err("unescaped control character in string")),
                _ => {
                    let rest = &self.src[self.pos..];
                    let ch = match rest.chars().next() {
                        Some(ch) => ch,
                        None => return Err(self.err("unterminated string")),
                    };
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, LullError> {
        let mut value: u16 = 0;
        for _ in 0..4 {
            let Some(b) = self.peek() else {
                return Err(self.err("incomplete unicode escape"));
            };
            let digit = match b {
                b'0'..=b'9' => (b - b'0') as u16,
                b'a'..=b'f' => (b - b'a' + 10) as u16,
                b'A'..=b'F' => (b - b'A' + 10) as u16,
                _ => return Err(self.err("invalid unicode escape")),
            };
            value = (value << 4) | digit;
            self.pos += 1;
        }
        Ok(value)
    }

    fn parse_array(&mut self) -> Result<Value, LullError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.err("nesting too deep"));
        }
        self.pos += 1; // '['
        let mut table = Table::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(Value::Table(Rc::new(RefCell::new(table))));
        }
        loop {
            let value = self.parse_value()?;
            table.push(value)?;
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(self.err("expected ',' or ']' in array")),
            }
        }
        self.depth -= 1;
        Ok(Value::Table(Rc::new(RefCell::new(table))))
    }

    fn parse_object(&mut self) -> Result<Value, LullError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.err("nesting too deep"));
        }
        self.pos += 1; // '{'
        let mut table = Table::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(Value::Table(Rc::new(RefCell::new(table))));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(self.err("expected string key in object"));
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(self.err("expected ':' after object key"));
            }
            self.pos += 1;
            let value = self.parse_value()?;
            table.set_string_keep_nil(&key, value);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(self.err("expected ',' or '}' in object")),
            }
        }
        self.depth -= 1;
        Ok(Value::Table(Rc::new(RefCell::new(table))))
    }
}

// ----------------------------------------------------------------------
// Serializer
// ----------------------------------------------------------------------

/// Serializes a `lull` value to JSON. `indent` is `None` for compact output or
/// `Some(spaces)` for pretty output with that many spaces per level.
pub fn stringify_json(value: &Value, indent: Option<usize>) -> Result<String, LullError> {
    let mut out = String::new();
    let mut stack: Vec<usize> = Vec::new();
    write_value(value, indent, 0, &mut stack, &mut out)?;
    Ok(out)
}

fn write_value(
    value: &Value,
    indent: Option<usize>,
    depth: usize,
    stack: &mut Vec<usize>,
    out: &mut String,
) -> Result<(), LullError> {
    match value.view() {
        View::Nil => out.push_str("null"),
        View::Bool(true) => out.push_str("true"),
        View::Bool(false) => out.push_str("false"),
        View::Number(n) => {
            if n.is_finite() {
                out.push_str(&format_number(n));
            } else {
                // Documented rule: NaN / Infinity serialize as JSON null.
                out.push_str("null");
            }
        }
        View::String(s) => write_json_string(s.as_str(), out),
        View::Table(t) => {
            let ptr = t as *const RefCell<Table> as usize;
            if stack.contains(&ptr) {
                return Err(value_err(
                    "cannot serialize circular reference to JSON",
                ));
            }
            if depth >= MAX_DEPTH {
                return Err(value_err("cannot serialize: nesting too deep for JSON"));
            }
            stack.push(ptr);
            let res = write_table(t, indent, depth, stack, out);
            stack.pop();
            res?;
        }
        other => {
            let name = match other {
                View::Instance(i) => i.class.name.to_string(),
                _ => value.type_name().to_string(),
            };
            return Err(value_err(format!(
                "cannot serialize {} to JSON",
                name
            )));
        }
    }
    Ok(())
}

fn write_table(
    table: &RefCell<Table>,
    indent: Option<usize>,
    depth: usize,
    stack: &mut Vec<usize>,
    out: &mut String,
) -> Result<(), LullError> {
    let (array_values, map_entries) = {
        let t = table.borrow();
        (t.array_values(), t.map_snapshot())
    };
    // Empty table -> JSON array `[]`.
    // Array rule: no map entries and contiguous positional keys 0..n-1.
    let t = table.borrow();
    let entries = t.array_entries();
    let is_contiguous = entries
        .iter()
        .enumerate()
        .all(|(expected, (idx, _))| *idx == expected);
    let is_array = map_entries.is_empty() && is_contiguous;
    drop(t);

    if is_array {
        if array_values.is_empty() {
            out.push_str("[]");
            return Ok(());
        }
        out.push('[');
        for (i, v) in array_values.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            newline_indent(indent, depth + 1, out);
            write_value(v, indent, depth + 1, stack, out)?;
        }
        newline_indent(indent, depth, out);
        out.push(']');
        return Ok(());
    }

    // Object table: every key must be a String.
    if map_entries.is_empty() {
        // Non-contiguous numeric positional keys only (e.g. only key 2).
        return Err(value_err(
            "cannot serialize Table to JSON object: non-string key",
        ));
    }
    for (key, _) in &map_entries {
        if !matches!(key.view(), View::String(_)) {
            return Err(value_err(
                "cannot serialize Table to JSON object: non-string key",
            ));
        }
    }
    if !entries.is_empty() {
        // Positional Number keys (0, 1, ...) are non-string keys in an object table.
        return Err(value_err(
            "cannot serialize Table to JSON object: non-string key",
        ));
    }
    out.push('{');
    for (i, (key, val)) in map_entries.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        newline_indent(indent, depth + 1, out);
        if let View::String(k) = key.view() {
            write_json_string(k.as_str(), out);
        }
        out.push(':');
        if indent.is_some() {
            out.push(' ');
        }
        write_value(val, indent, depth + 1, stack, out)?;
    }
    newline_indent(indent, depth, out);
    out.push('}');
    Ok(())
}

fn newline_indent(indent: Option<usize>, depth: usize, out: &mut String) {
    if let Some(spaces) = indent {
        out.push('\n');
        for _ in 0..spaces.saturating_mul(depth) {
            out.push(' ');
        }
    }
}

fn write_json_string(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
