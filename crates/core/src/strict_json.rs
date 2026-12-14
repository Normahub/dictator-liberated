use std::collections::HashSet;

use serde_json::{Map, Number, Value};

use crate::config::sort_json_value;
use crate::error::{CoreError, CoreResult};

pub const MAX_STRICT_JSON_DEPTH: usize = 32;

/// Strict recursive-descent UTF-8 JSON parser (Section 7.3.1):
/// - enforces max depth `<= 32`
/// - rejects duplicate object keys
/// - rejects trailing non-whitespace bytes
/// - rejects raw ASCII control characters, invalid escapes, lone UTF-16 surrogates
/// - rejects non-finite numbers (`NaN`, `Infinity`, overflow)
/// - rejects invalid UTF-8
pub fn parse_strict_json_bytes(input: &[u8]) -> CoreResult<Value> {
    let text = std::str::from_utf8(input)
        .map_err(|e| CoreError::InvalidInput(format!("invalid UTF-8 in JSON: {e}")))?;
    parse_strict_json(text)
}

pub fn parse_strict_json(input: &str) -> CoreResult<Value> {
    let mut parser = StrictJsonParser {
        bytes: input.as_bytes(),
        pos: 0,
    };
    parser.skip_ws();
    let val = parser.parse_value(0)?;
    parser.skip_ws();
    if parser.pos < parser.bytes.len() {
        return Err(CoreError::InvalidInput(format!(
            "trailing bytes after JSON document at byte {}",
            parser.pos
        )));
    }
    Ok(val)
}

/// Deterministic sorted-key JSON serializer paired with `parse_strict_json`.
pub fn serialize_strict_sorted(value: &Value) -> CoreResult<String> {
    let sorted = sort_json_value(value);
    Ok(serde_json::to_string(&sorted)?)
}

pub fn serialize_strict_sorted_pretty(value: &Value) -> CoreResult<String> {
    let sorted = sort_json_value(value);
    Ok(serde_json::to_string_pretty(&sorted)?)
}

struct StrictJsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> StrictJsonParser<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn next_byte(&mut self) -> CoreResult<u8> {
        let b = self
            .bytes
            .get(self.pos)
            .copied()
            .ok_or_else(|| CoreError::InvalidInput("unexpected end of JSON input".into()))?;
        self.pos += 1;
        Ok(b)
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn parse_value(&mut self, depth: usize) -> CoreResult<Value> {
        if depth > MAX_STRICT_JSON_DEPTH {
            return Err(CoreError::InvalidInput(format!(
                "JSON nesting depth exceeds maximum {MAX_STRICT_JSON_DEPTH}"
            )));
        }
        self.skip_ws();
        let b = self
            .peek()
            .ok_or_else(|| CoreError::InvalidInput("unexpected end of JSON value".into()))?;
        match b {
            b'{' => self.parse_object(depth + 1),
            b'[' => self.parse_array(depth + 1),
            b'"' => self.parse_string().map(Value::String),
            b't' => {
                self.expect_literal(b"true")?;
                Ok(Value::Bool(true))
            }
            b'f' => {
                self.expect_literal(b"false")?;
                Ok(Value::Bool(false))
            }
            b'n' => {
                self.expect_literal(b"null")?;
                Ok(Value::Null)
            }
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => Err(CoreError::InvalidInput(format!(
                "unexpected byte 0x{b:02x} at position {}",
                self.pos
            ))),
        }
    }

    fn expect_literal(&mut self, lit: &[u8]) -> CoreResult<()> {
        if self.bytes[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(())
        } else {
            Err(CoreError::InvalidInput(format!(
                "expected '{}' at position {}",
                String::from_utf8_lossy(lit),
                self.pos
            )))
        }
    }

    fn parse_object(&mut self, next_depth: usize) -> CoreResult<Value> {
        if next_depth > MAX_STRICT_JSON_DEPTH {
            return Err(CoreError::InvalidInput(format!(
                "JSON nesting depth exceeds maximum {MAX_STRICT_JSON_DEPTH}"
            )));
        }
        self.pos += 1; // '{'
        self.skip_ws();
        let mut map = Map::new();
        let mut seen_keys = HashSet::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Value::Object(map));
        }

        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(CoreError::InvalidInput(format!(
                    "expected object string key at position {}",
                    self.pos
                )));
            }
            let key = self.parse_string()?;
            if !seen_keys.insert(key.clone()) {
                return Err(CoreError::InvalidInput(format!(
                    "duplicate JSON object key '{key}'"
                )));
            }
            self.skip_ws();
            if self.next_byte()? != b':' {
                return Err(CoreError::InvalidInput(format!(
                    "expected ':' after object key at position {}",
                    self.pos
                )));
            }
            let val = self.parse_value(next_depth)?;
            map.insert(key, val);
            self.skip_ws();
            match self.next_byte()? {
                b',' => continue,
                b'}' => break,
                other => {
                    return Err(CoreError::InvalidInput(format!(
                        "expected ',' or '}}' in object, got 0x{other:02x}"
                    )));
                }
            }
        }
        Ok(Value::Object(map))
    }

    fn parse_array(&mut self, next_depth: usize) -> CoreResult<Value> {
        if next_depth > MAX_STRICT_JSON_DEPTH {
            return Err(CoreError::InvalidInput(format!(
                "JSON nesting depth exceeds maximum {MAX_STRICT_JSON_DEPTH}"
            )));
        }
        self.pos += 1; // '['
        self.skip_ws();
        let mut arr = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Value::Array(arr));
        }

        loop {
            let val = self.parse_value(next_depth)?;
            arr.push(val);
            self.skip_ws();
            match self.next_byte()? {
                b',' => continue,
                b']' => break,
                other => {
                    return Err(CoreError::InvalidInput(format!(
                        "expected ',' or ']' in array, got 0x{other:02x}"
                    )));
                }
            }
        }
        Ok(Value::Array(arr))
    }

    fn parse_string(&mut self) -> CoreResult<String> {
        if self.next_byte()? != b'"' {
            return Err(CoreError::InvalidInput("expected opening '\"'".into()));
        }
        let mut out = String::new();
        loop {
            let b = self.next_byte()?;
            match b {
                b'"' => return Ok(out),
                b'\\' => {
                    let esc = self.next_byte()?;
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
                            let code = self.parse_hex4()?;
                            if (0xD800..=0xDBFF).contains(&code) {
                                // Must be immediately followed by \uDC00..=\uDFFF
                                if !self.bytes[self.pos..].starts_with(b"\\u") {
                                    return Err(CoreError::InvalidInput(
                                        "lone high UTF-16 surrogate in JSON string".into(),
                                    ));
                                }
                                self.pos += 2;
                                let low = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err(CoreError::InvalidInput(
                                        "invalid low UTF-16 surrogate pair in JSON string".into(),
                                    ));
                                }
                                let cp = 0x10000
                                    + ((u32::from(code) - 0xD800) << 10)
                                    + (u32::from(low) - 0xDC00);
                                let ch = char::from_u32(cp).ok_or_else(|| {
                                    CoreError::InvalidInput("invalid Unicode scalar".into())
                                })?;
                                out.push(ch);
                            } else if (0xDC00..=0xDFFF).contains(&code) {
                                return Err(CoreError::InvalidInput(
                                    "lone low UTF-16 surrogate in JSON string".into(),
                                ));
                            } else {
                                let ch = char::from_u32(u32::from(code)).ok_or_else(|| {
                                    CoreError::InvalidInput("invalid Unicode codepoint".into())
                                })?;
                                out.push(ch);
                            }
                        }
                        other => {
                            return Err(CoreError::InvalidInput(format!(
                                "invalid JSON escape '\\{}'",
                                other as char
                            )));
                        }
                    }
                }
                0x00..=0x1F => {
                    return Err(CoreError::InvalidInput(format!(
                        "unescaped control character 0x{b:02x} in JSON string"
                    )));
                }
                0x20..=0x7F => out.push(b as char),
                _ => {
                    // Decode multi-byte UTF-8 character starting at self.pos - 1
                    let start = self.pos - 1;
                    let s = std::str::from_utf8(&self.bytes[start..])
                        .map_err(|_| CoreError::InvalidInput("invalid UTF-8 in string".into()))?;
                    let ch = s
                        .chars()
                        .next()
                        .ok_or_else(|| CoreError::InvalidInput("truncated UTF-8 char".into()))?;
                    self.pos = start + ch.len_utf8();
                    out.push(ch);
                }
            }
        }
    }

    fn parse_hex4(&mut self) -> CoreResult<u16> {
        let mut val = 0_u16;
        for _ in 0..4 {
            let b = self.next_byte()?;
            let digit = match b {
                b'0'..=b'9' => u16::from(b - b'0'),
                b'a'..=b'f' => u16::from(b - b'a' + 10),
                b'A'..=b'F' => u16::from(b - b'A' + 10),
                _ => {
                    return Err(CoreError::InvalidInput(
                        "invalid hex digit in \\u escape".into(),
                    ));
                }
            };
            val = (val << 4) | digit;
        }
        Ok(val)
    }

    fn parse_number(&mut self) -> CoreResult<Value> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if self.peek().is_some_and(|b| b.is_ascii_digit()) {
                    return Err(CoreError::InvalidInput(
                        "leading zero in JSON number".into(),
                    ));
                }
            }
            Some(b'1'..=b'9') => {
                while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                    self.pos += 1;
                }
            }
            _ => {
                return Err(CoreError::InvalidInput("invalid JSON number".into()));
            }
        }

        let mut is_float = false;
        if self.peek() == Some(b'.') {
            is_float = true;
            self.pos += 1;
            if !self.peek().is_some_and(|b| b.is_ascii_digit()) {
                return Err(CoreError::InvalidInput(
                    "missing fractional digits in JSON number".into(),
                ));
            }
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
            }
        }

        if matches!(self.peek(), Some(b'e' | b'E')) {
            is_float = true;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !self.peek().is_some_and(|b| b.is_ascii_digit()) {
                return Err(CoreError::InvalidInput(
                    "missing exponent digits in JSON number".into(),
                ));
            }
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
            }
        }

        let slice = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| CoreError::InvalidInput("invalid UTF-8 in number".into()))?;
        if !is_float {
            if let Ok(i) = slice.parse::<i64>() {
                return Ok(Value::Number(Number::from(i)));
            }
            if let Ok(u) = slice.parse::<u64>() {
                return Ok(Value::Number(Number::from(u)));
            }
        }
        let f = slice
            .parse::<f64>()
            .map_err(|_| CoreError::InvalidInput(format!("invalid float '{slice}'")))?;
        if !f.is_finite() {
            return Err(CoreError::InvalidInput(format!(
                "non-finite JSON number '{slice}' rejected"
            )));
        }
        let num = Number::from_f64(f).ok_or_else(|| {
            CoreError::InvalidInput(format!("non-finite JSON number '{slice}' rejected"))
        })?;
        Ok(Value::Number(num))
    }
}
