//! Stringified NBT (`TagParser` / SNBT) parser & formatter (vanilla 26.3 M2).

use std::fmt::Write as _;

use lux_jcompat::number::{double_to_string, float_to_string};
use lux_nbt::{CompoundTag, ListTag, Tag};

#[derive(Debug, thiserror::Error)]
#[error("SNBT parse error at byte {offset}: {msg}")]
pub struct SnbtError {
    pub offset: usize,
    pub msg: String,
}

type R<T> = Result<T, SnbtError>;

fn grow<T>(f: impl FnOnce() -> T) -> T {
    stacker::maybe_grow(256 << 10, 1 << 20, f)
}

pub fn parse(input: &str) -> R<Tag> {
    let mut p = SnbtParser::new(input);
    p.skip_ws();
    let tag = p.read_value()?;
    p.skip_ws();
    if p.pos < p.bytes.len() {
        return Err(p.err("trailing data after SNBT value"));
    }
    Ok(tag)
}

pub fn parse_compound(input: &str) -> R<CompoundTag> {
    match parse(input)? {
        Tag::Compound(c) => Ok(c),
        other => Err(SnbtError {
            offset: 0,
            msg: format!("expected compound tag, found {other:?}"),
        }),
    }
}

pub fn format(tag: &Tag) -> String {
    let mut out = String::new();
    write_tag(tag, &mut out);
    out
}

pub fn format_compound(c: &CompoundTag) -> String {
    let mut out = String::new();
    write_compound(c, &mut out);
    out
}

fn write_tag(tag: &Tag, out: &mut String) {
    grow(|| match tag {
        Tag::End => {}
        Tag::Byte(b) => {
            let _ = write!(out, "{b}b");
        }
        Tag::Short(s) => {
            let _ = write!(out, "{s}s");
        }
        Tag::Int(n) => {
            let _ = write!(out, "{n}");
        }
        Tag::Long(l) => {
            let _ = write!(out, "{l}L");
        }
        Tag::Float(f) => {
            out.push_str(&float_to_string(*f));
            out.push('f');
        }
        Tag::Double(d) => {
            out.push_str(&double_to_string(*d));
            out.push('d');
        }
        Tag::ByteArray(a) => {
            out.push_str("[B;");
            for (i, b) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                let _ = write!(out, "{b}b");
            }
            out.push(']');
        }
        Tag::IntArray(a) => {
            out.push_str("[I;");
            for (i, n) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                let _ = write!(out, "{n}");
            }
            out.push(']');
        }
        Tag::LongArray(a) => {
            out.push_str("[L;");
            for (i, l) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                let _ = write!(out, "{l}L");
            }
            out.push(']');
        }
        Tag::String(s) => write_quoted(&s.to_string(), out),
        Tag::List(l) => {
            out.push('[');
            for (i, elem) in l.0.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_tag(elem, out);
            }
            out.push(']');
        }
        Tag::Compound(c) => write_compound(c, out),
    });
}

fn write_compound(c: &CompoundTag, out: &mut String) {
    out.push('{');
    for (i, (k, v)) in c.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let ks = k.to_string();
        if !ks.is_empty()
            && ks
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'+'))
        {
            out.push_str(&ks);
        } else {
            write_quoted(&ks, out);
        }
        out.push(':');
        write_tag(v, out);
    }
    out.push('}');
}

fn write_quoted(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
}

struct SnbtParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> SnbtParser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            depth: 0,
        }
    }

    fn err(&self, msg: impl Into<String>) -> SnbtError {
        SnbtError {
            offset: self.pos,
            msg: msg.into(),
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if b.is_ascii_whitespace() {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn read_value(&mut self) -> R<Tag> {
        grow(|| self.read_value_inner())
    }

    fn read_value_inner(&mut self) -> R<Tag> {
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.read_compound().map(Tag::Compound),
            Some(b'[') => self.read_list_or_array(),
            Some(q @ (b'"' | b'\'')) => self.read_quoted(q).map(|s| Tag::String(s.into())),
            Some(_) => {
                let raw = self.read_unquoted();
                if raw.is_empty() {
                    return Err(self.err("expected SNBT value"));
                }
                Ok(parse_scalar(raw))
            }
            None => Err(self.err("unexpected EOF")),
        }
    }

    fn read_compound(&mut self) -> R<CompoundTag> {
        self.depth += 1;
        if self.depth > 512 {
            return Err(self.err("NBT depth > 512"));
        }
        self.pos += 1;
        let mut c = CompoundTag::new();
        loop {
            self.skip_ws();
            if self.peek() == Some(b'}') {
                self.pos += 1;
                break;
            }
            let key = match self.peek() {
                Some(q @ (b'"' | b'\'')) => self.read_quoted(q)?,
                Some(_) => {
                    let k = self.read_unquoted().to_owned();
                    if k.is_empty() {
                        return Err(self.err("expected compound key"));
                    }
                    k
                }
                None => return Err(self.err("unterminated compound")),
            };
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(self.err("expected ':'"));
            }
            self.pos += 1;
            let val = self.read_value()?;
            c.insert(key, val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(self.err("expected ',' or '}'")),
            }
        }
        self.depth -= 1;
        Ok(c)
    }

    fn read_list_or_array(&mut self) -> R<Tag> {
        self.depth += 1;
        if self.depth > 512 {
            return Err(self.err("NBT depth > 512"));
        }
        self.pos += 1; // '['
        if self.bytes.get(self.pos + 1) == Some(&b';')
            && matches!(self.peek(), Some(b'B' | b'I' | b'L'))
        {
            let kind = self.bytes[self.pos];
            self.pos += 2;
            let res = match kind {
                b'B' => self.read_byte_array().map(Tag::ByteArray),
                b'I' => self.read_int_array().map(Tag::IntArray),
                _ => self.read_long_array().map(Tag::LongArray),
            };
            self.depth -= 1;
            return res;
        }

        let mut list = ListTag::new();
        loop {
            self.skip_ws();
            if self.peek() == Some(b']') {
                self.pos += 1;
                break;
            }
            let elem = self.read_value()?;
            list.push_and_unwrap(elem);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(self.err("expected ',' or ']'")),
            }
        }
        self.depth -= 1;
        Ok(Tag::List(list))
    }

    fn read_byte_array(&mut self) -> R<Vec<i8>> {
        let mut out = Vec::new();
        loop {
            self.skip_ws();
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(out);
            }
            let raw = self.read_unquoted();
            let val = match parse_scalar(raw) {
                Tag::Byte(b) => b,
                Tag::Int(n) => i8::try_from(n).map_err(|_| self.err("byte out of range"))?,
                _ => return Err(self.err("expected byte in [B;...]")),
            };
            out.push(val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(out);
                }
                _ => return Err(self.err("expected ',' or ']' in byte array")),
            }
        }
    }

    fn read_int_array(&mut self) -> R<Vec<i32>> {
        let mut out = Vec::new();
        loop {
            self.skip_ws();
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(out);
            }
            let raw = self.read_unquoted();
            let val = match parse_scalar(raw) {
                Tag::Int(n) => n,
                _ => return Err(self.err("expected int in [I;...]")),
            };
            out.push(val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(out);
                }
                _ => return Err(self.err("expected ',' or ']' in int array")),
            }
        }
    }

    fn read_long_array(&mut self) -> R<Vec<i64>> {
        let mut out = Vec::new();
        loop {
            self.skip_ws();
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(out);
            }
            let raw = self.read_unquoted();
            let val = match parse_scalar(raw) {
                Tag::Long(l) => l,
                Tag::Int(n) => i64::from(n),
                _ => return Err(self.err("expected long in [L;...]")),
            };
            out.push(val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(out);
                }
                _ => return Err(self.err("expected ',' or ']' in long array")),
            }
        }
    }

    fn read_quoted(&mut self, quote: u8) -> R<String> {
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == quote {
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                self.pos += 1;
                let Some(esc) = self.peek() else {
                    return Err(self.err("unterminated SNBT escape"));
                };
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\'' => out.push('\''),
                    b'\\' => out.push('\\'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'b' => out.push('\x08'),
                    b'f' => out.push('\x0C'),
                    b's' => out.push(' '),
                    b'x' if self.pos + 2 <= self.bytes.len() => {
                        let v = u8::from_str_radix(&self.src[self.pos..self.pos + 2], 16)
                            .map_err(|_| self.err("invalid \\xXX escape"))?;
                        out.push(char::from(v));
                        self.pos += 2;
                    }
                    b'u' if self.pos + 4 <= self.bytes.len() => {
                        let v = u32::from_str_radix(&self.src[self.pos..self.pos + 4], 16)
                            .map_err(|_| self.err("invalid \\uXXXX escape"))?;
                        out.push(char::from_u32(v).unwrap_or('\u{FFFD}'));
                        self.pos += 4;
                    }
                    other => {
                        return Err(self.err(format!("invalid escape \\{}", char::from(other))));
                    }
                }
            } else {
                let ch = self.src[self.pos..]
                    .chars()
                    .next()
                    .ok_or_else(|| self.err("invalid UTF-8"))?;
                out.push(ch);
                self.pos += ch.len_utf8();
            }
        }
        Err(self.err("unterminated SNBT string"))
    }

    fn read_unquoted(&mut self) -> &'a str {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'+') {
                self.pos += 1;
            } else {
                break;
            }
        }
        &self.src[start..self.pos]
    }
}

fn parse_scalar(s: &str) -> Tag {
    if s.eq_ignore_ascii_case("true") {
        return Tag::Byte(1);
    }
    if s.eq_ignore_ascii_case("false") {
        return Tag::Byte(0);
    }
    if let Some((num, suf)) = split_num_suffix(s) {
        match suf {
            b'b' | b'B' => {
                if let Ok(v) = num.parse::<i8>() {
                    return Tag::Byte(v);
                }
            }
            b's' | b'S' => {
                if let Ok(v) = num.parse::<i16>() {
                    return Tag::Short(v);
                }
            }
            b'l' | b'L' => {
                if let Ok(v) = num.parse::<i64>() {
                    return Tag::Long(v);
                }
            }
            b'f' | b'F' => {
                if let Ok(v) = num.parse::<f32>() {
                    return Tag::float(v);
                }
            }
            b'd' | b'D' => {
                if let Ok(v) = num.parse::<f64>() {
                    return Tag::double(v);
                }
            }
            _ => {}
        }
    }
    if let Ok(v) = s.parse::<i32>() {
        return Tag::Int(v);
    }
    if !s.contains('.') && !s.contains(['e', 'E']) {
        return Tag::String(s.into());
    }
    if let Ok(v) = s.parse::<f64>() {
        return Tag::double(v);
    }
    Tag::String(s.into())
}

fn split_num_suffix(s: &str) -> Option<(&str, u8)> {
    let last = *s.as_bytes().last()?;
    if s.len() >= 2
        && matches!(
            last,
            b'b' | b'B' | b's' | b'S' | b'l' | b'L' | b'f' | b'F' | b'd' | b'D'
        )
    {
        let prefix = &s[..s.len() - 1];
        if prefix.bytes().any(|b| b.is_ascii_digit()) {
            return Some((prefix, last));
        }
    }
    None
}
