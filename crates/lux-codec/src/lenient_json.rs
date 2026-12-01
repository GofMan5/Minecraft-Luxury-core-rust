//! Gson `Strictness.LENIENT`-compatible JSON parser producing `serde_json::Value`.

use serde_json::{Map, Number, Value};

const GSON_NESTING_LIMIT: usize = 255;

#[derive(Debug, thiserror::Error)]
#[error("Malformed lenient JSON at byte {offset}: {msg}")]
pub struct LenientJsonError {
    pub offset: usize,
    pub msg: String,
}

type R<T> = Result<T, LenientJsonError>;

fn grow<T>(f: impl FnOnce() -> T) -> T {
    stacker::maybe_grow(256 << 10, 1 << 20, f)
}

pub fn parse_str(input: &str) -> R<Value> {
    let mut p = Parser::new(input);
    p.consume_non_execute_prefix();
    let v = p.read_value()?;
    p.skip_ws_and_comments()?;
    if p.pos < p.bytes.len() {
        return Err(p.err("trailing characters after JSON value"));
    }
    Ok(v)
}

struct Parser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            depth: 0,
        }
    }

    fn err(&self, msg: impl Into<String>) -> LenientJsonError {
        LenientJsonError {
            offset: self.pos,
            msg: msg.into(),
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn consume_non_execute_prefix(&mut self) {
        let rest = &self.src[self.pos..];
        if let Some(after) = rest.strip_prefix("\u{FEFF}") {
            self.pos += self.src.len() - self.pos - after.len();
        }
        if self.src[self.pos..].starts_with(")]}'") {
            self.pos += 4;
            if self.peek() == Some(b'\n') {
                self.pos += 1;
            } else if self.src[self.pos..].starts_with("\r\n") {
                self.pos += 2;
            }
        }
    }

    fn skip_ws_and_comments(&mut self) -> R<()> {
        while let Some(b) = self.peek() {
            match b {
                b' ' | b'\t' | b'\n' | b'\r' => self.pos += 1,
                b'#' => {
                    self.pos += 1;
                    while let Some(c) = self.peek() {
                        self.pos += 1;
                        if c == b'\n' || c == b'\r' {
                            break;
                        }
                    }
                }
                b'/' => {
                    if self.bytes.get(self.pos + 1) == Some(&b'/') {
                        self.pos += 2;
                        while let Some(c) = self.peek() {
                            self.pos += 1;
                            if c == b'\n' || c == b'\r' {
                                break;
                            }
                        }
                    } else if self.bytes.get(self.pos + 1) == Some(&b'*') {
                        self.pos += 2;
                        let mut closed = false;
                        while self.pos + 1 < self.bytes.len() {
                            if self.bytes[self.pos] == b'*' && self.bytes[self.pos + 1] == b'/' {
                                self.pos += 2;
                                closed = true;
                                break;
                            }
                            self.pos += 1;
                        }
                        if !closed {
                            return Err(self.err("unterminated block comment"));
                        }
                    } else {
                        break;
                    }
                }
                _ => break,
            }
        }
        Ok(())
    }

    fn read_value(&mut self) -> R<Value> {
        grow(|| self.read_value_inner())
    }

    fn read_value_inner(&mut self) -> R<Value> {
        self.skip_ws_and_comments()?;
        let Some(b) = self.peek() else {
            return Err(self.err("unexpected EOF"));
        };
        match b {
            b'{' => self.read_object(),
            b'[' => self.read_array(),
            b'"' | b'\'' => self.read_quoted_string(b).map(Value::String),
            _ => {
                let raw = self.read_unquoted();
                if raw.is_empty() {
                    return Err(self.err(format!("unexpected byte 0x{b:02x}")));
                }
                Ok(match raw {
                    "null" => Value::Null,
                    "true" => Value::Bool(true),
                    "false" => Value::Bool(false),
                    _ if is_json_number(raw) => {
                        Value::Number(Number::from_string_unchecked(raw.into()))
                    }
                    _ => Value::String(raw.to_owned()),
                })
            }
        }
    }

    fn read_object(&mut self) -> R<Value> {
        self.depth += 1;
        if self.depth > GSON_NESTING_LIMIT {
            return Err(self.err("exceeded Gson nesting limit"));
        }
        self.pos += 1; // '{'
        let mut map = Map::new();
        loop {
            self.skip_ws_and_comments()?;
            match self.peek() {
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                Some(b',') | Some(b';') => {
                    self.pos += 1;
                    continue;
                }
                None => return Err(self.err("unterminated object")),
                Some(q @ (b'"' | b'\'')) => {
                    let key = self.read_quoted_string(q)?;
                    self.expect_colon()?;
                    let val = self.read_value()?;
                    map.insert(key, val);
                }
                Some(_) => {
                    let key = self.read_unquoted().to_owned();
                    if key.is_empty() {
                        return Err(self.err("expected object key"));
                    }
                    self.expect_colon()?;
                    let val = self.read_value()?;
                    map.insert(key, val);
                }
            }
            self.skip_ws_and_comments()?;
            if matches!(self.peek(), Some(b',') | Some(b';')) {
                self.pos += 1;
            }
        }
        self.depth -= 1;
        Ok(Value::Object(map))
    }

    fn read_array(&mut self) -> R<Value> {
        self.depth += 1;
        if self.depth > GSON_NESTING_LIMIT {
            return Err(self.err("exceeded Gson nesting limit"));
        }
        self.pos += 1; // '['
        let mut out = Vec::new();
        loop {
            self.skip_ws_and_comments()?;
            match self.peek() {
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                Some(b',') | Some(b';') => {
                    out.push(Value::Null);
                    self.pos += 1;
                    continue;
                }
                None => return Err(self.err("unterminated array")),
                Some(_) => {
                    out.push(self.read_value()?);
                }
            }
            self.skip_ws_and_comments()?;
            if matches!(self.peek(), Some(b',') | Some(b';')) {
                self.pos += 1;
            }
        }
        self.depth -= 1;
        Ok(Value::Array(out))
    }

    fn expect_colon(&mut self) -> R<()> {
        self.skip_ws_and_comments()?;
        match self.peek() {
            Some(b':') | Some(b'=') => {
                self.pos += 1;
                if self.peek() == Some(b'>') {
                    self.pos += 1;
                }
                Ok(())
            }
            _ => Err(self.err("expected ':' after object key")),
        }
    }

    fn read_quoted_string(&mut self, quote: u8) -> R<String> {
        self.pos += 1;
        let mut out = String::new();
        let mut high_surrogate: Option<u16> = None;

        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == quote {
                self.pos += 1;
                if let Some(hi) = high_surrogate.take() {
                    out.push('\u{FFFD}');
                    let _ = hi;
                }
                return Ok(out);
            }
            if b == b'\\' {
                self.pos += 1;
                let Some(esc) = self.peek() else {
                    return Err(self.err("unterminated escape"));
                };
                self.pos += 1;
                if esc != b'u'
                    && let Some(hi) = high_surrogate.take()
                {
                    out.push('\u{FFFD}');
                    let _ = hi;
                }
                match esc {
                    b'"' => out.push('"'),
                    b'\'' => out.push('\''),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\x08'),
                    b'f' => out.push('\x0C'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'\n' => {}
                    b'u' => {
                        if self.pos + 4 > self.bytes.len() {
                            return Err(self.err("short \\uXXXX escape"));
                        }
                        let hex = &self.src[self.pos..self.pos + 4];
                        let unit = u16::from_str_radix(hex, 16)
                            .map_err(|_| self.err("invalid \\uXXXX hex"))?;
                        self.pos += 4;
                        if let Some(hi) = high_surrogate.take() {
                            if (0xDC00..=0xDFFF).contains(&unit) {
                                let cp = 0x10000
                                    + (((u32::from(hi) - 0xD800) << 10)
                                        | (u32::from(unit) - 0xDC00));
                                out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                            } else {
                                out.push('\u{FFFD}');
                                if (0xD800..=0xDBFF).contains(&unit) {
                                    high_surrogate = Some(unit);
                                } else {
                                    out.push(char::from_u32(u32::from(unit)).unwrap_or('\u{FFFD}'));
                                }
                            }
                        } else if (0xD800..=0xDBFF).contains(&unit) {
                            high_surrogate = Some(unit);
                        } else {
                            out.push(char::from_u32(u32::from(unit)).unwrap_or('\u{FFFD}'));
                        }
                    }
                    other => out.push(char::from(other)),
                }
            } else {
                if let Some(hi) = high_surrogate.take() {
                    out.push('\u{FFFD}');
                    let _ = hi;
                }
                let ch = self.src[self.pos..]
                    .chars()
                    .next()
                    .ok_or_else(|| self.err("invalid UTF-8"))?;
                out.push(ch);
                self.pos += ch.len_utf8();
            }
        }
        Err(self.err("unterminated string literal"))
    }

    fn read_unquoted(&mut self) -> &'a str {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if matches!(
                b,
                b' ' | b'\t'
                    | b'\n'
                    | b'\r'
                    | b'/'
                    | b'#'
                    | b'{'
                    | b'}'
                    | b'['
                    | b']'
                    | b':'
                    | b'='
                    | b','
                    | b';'
            ) {
                break;
            }
            let ch = self.src[self.pos..].chars().next().unwrap_or('\0');
            self.pos += ch.len_utf8();
        }
        &self.src[start..self.pos]
    }
}

fn is_json_number(s: &str) -> bool {
    if matches!(s, "NaN" | "Infinity" | "-Infinity") {
        return true;
    }
    let bytes = s.as_bytes();
    let mut i = 0;
    if bytes.get(i) == Some(&b'-') {
        i += 1;
    }
    let d0 = i;
    while bytes.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    if i == d0 {
        return false;
    }
    if bytes.get(i) == Some(&b'.') {
        i += 1;
        let f0 = i;
        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if i == f0 {
            return false;
        }
    }
    if matches!(bytes.get(i), Some(b'e') | Some(b'E')) {
        i += 1;
        if matches!(bytes.get(i), Some(b'+') | Some(b'-')) {
            i += 1;
        }
        let e0 = i;
        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if i == e0 {
            return false;
        }
    }
    i == bytes.len()
}
