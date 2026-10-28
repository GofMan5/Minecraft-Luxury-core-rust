//! port: com.mojang.brigadier.StringReader @1.3.11

use std::sync::Arc;

use crate::exceptions::{CommandSyntaxException, built_in_exceptions};
use crate::immutable_string_reader::ImmutableStringReader;
use crate::java_number::{parse_java_float, parse_java_int};

const SYNTAX_ESCAPE: u16 = b'\\' as u16;
const SYNTAX_DOUBLE_QUOTE: char = '"';
const SYNTAX_SINGLE_QUOTE: char = '\'';

/// `String.substring(start, end)` over UTF-16 indices.
// deviation: a surrogate pair split by the bounds becomes U+FFFD (Rust strings can't hold lone
// surrogates).
pub fn substring(s: &str, start: usize, end: usize) -> String {
    let units: Vec<u16> = s.encode_utf16().collect();
    String::from_utf16_lossy(&units[start..end])
}

/// Java `char` -> Rust `char`.
// deviation: a lone surrogate code unit reads as U+FFFD; no brigadier predicate accepts either.
fn unit_to_char(unit: u16) -> char {
    char::from_u32(u32::from(unit)).unwrap_or(char::REPLACEMENT_CHARACTER)
}

/// `Character.isWhitespace(char)`.
pub fn is_java_whitespace(c: char) -> bool {
    matches!(
        c,
        '\t'..='\r'
            | '\u{1C}'..='\u{20}'
            | '\u{1680}'
            | '\u{2000}'..='\u{2006}'
            | '\u{2008}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{205F}'
            | '\u{3000}'
    )
}

/// Cloning is Java's copy constructor `new StringReader(other)` (the string is shared).
#[derive(Clone, Debug)]
pub struct StringReader {
    string: Arc<str>,
    units: Arc<[u16]>,
    cursor: usize,
}

impl From<&str> for StringReader {
    fn from(string: &str) -> Self {
        Self::new(string)
    }
}

impl StringReader {
    pub fn new(string: &str) -> Self {
        Self {
            string: Arc::from(string),
            units: string.encode_utf16().collect(),
            cursor: 0,
        }
    }

    pub fn set_cursor(&mut self, cursor: usize) {
        self.cursor = cursor;
    }

    fn sub(&self, start: usize, end: usize) -> String {
        String::from_utf16_lossy(&self.units[start..end])
    }

    pub fn read(&mut self) -> char {
        let c = self.peek();
        self.cursor += 1;
        c
    }

    pub fn skip(&mut self) {
        self.cursor += 1;
    }

    pub fn is_allowed_number(c: char) -> bool {
        c.is_ascii_digit() || c == '.' || c == '-'
    }

    pub fn is_quoted_string_start(c: char) -> bool {
        c == SYNTAX_DOUBLE_QUOTE || c == SYNTAX_SINGLE_QUOTE
    }

    pub fn skip_whitespace(&mut self) {
        while self.can_read() && is_java_whitespace(self.peek()) {
            self.skip();
        }
    }

    fn read_number(&mut self) -> (usize, String) {
        let start = self.cursor;
        while self.can_read() && Self::is_allowed_number(self.peek()) {
            self.skip();
        }
        (start, self.sub(start, self.cursor))
    }

    // port: com.mojang.brigadier.StringReader#readInt h=17de093b
    pub fn read_int(&mut self) -> Result<i32, CommandSyntaxException> {
        let ex = built_in_exceptions();
        let (start, number) = self.read_number();
        if number.is_empty() {
            return Err(ex.reader_expected_int().create_with_context(self));
        }
        parse_java_int(&number).ok_or_else(|| {
            self.cursor = start;
            ex.reader_invalid_int().create_with_context(self, &number)
        })
    }

    // port: com.mojang.brigadier.StringReader#readLong h=fcf45ed8
    pub fn read_long(&mut self) -> Result<i64, CommandSyntaxException> {
        let ex = built_in_exceptions();
        let (start, number) = self.read_number();
        if number.is_empty() {
            return Err(ex.reader_expected_long().create_with_context(self));
        }
        parse_java_int(&number).ok_or_else(|| {
            self.cursor = start;
            ex.reader_invalid_long().create_with_context(self, &number)
        })
    }

    // port: com.mojang.brigadier.StringReader#readDouble h=c83d7880
    pub fn read_double(&mut self) -> Result<f64, CommandSyntaxException> {
        let ex = built_in_exceptions();
        let (start, number) = self.read_number();
        if number.is_empty() {
            return Err(ex.reader_expected_double().create_with_context(self));
        }
        parse_java_float(&number).ok_or_else(|| {
            self.cursor = start;
            ex.reader_invalid_double()
                .create_with_context(self, &number)
        })
    }

    // port: com.mojang.brigadier.StringReader#readFloat h=ac56a94c
    pub fn read_float(&mut self) -> Result<f32, CommandSyntaxException> {
        let ex = built_in_exceptions();
        let (start, number) = self.read_number();
        if number.is_empty() {
            return Err(ex.reader_expected_float().create_with_context(self));
        }
        parse_java_float(&number).ok_or_else(|| {
            self.cursor = start;
            ex.reader_invalid_float().create_with_context(self, &number)
        })
    }

    pub fn is_allowed_in_unquoted_string(c: char) -> bool {
        c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' || c == '+'
    }

    pub fn read_unquoted_string(&mut self) -> String {
        let start = self.cursor;
        while self.can_read() && Self::is_allowed_in_unquoted_string(self.peek()) {
            self.skip();
        }
        self.sub(start, self.cursor)
    }

    pub fn read_quoted_string(&mut self) -> Result<String, CommandSyntaxException> {
        if !self.can_read() {
            return Ok(String::new());
        }
        let next = self.peek();
        if !Self::is_quoted_string_start(next) {
            return Err(built_in_exceptions()
                .reader_expected_start_of_quote()
                .create_with_context(self));
        }
        self.skip();
        self.read_string_until(next)
    }

    // port: com.mojang.brigadier.StringReader#readStringUntil h=467db574
    pub fn read_string_until(
        &mut self,
        terminator: char,
    ) -> Result<String, CommandSyntaxException> {
        // Works on code units so surrogate pairs pass through intact, as with Java's append(char).
        let terminator = u16::try_from(u32::from(terminator)).ok();
        let mut result: Vec<u16> = Vec::new();
        let mut escaped = false;
        while self.can_read() {
            let c = self.units[self.cursor];
            self.cursor += 1;
            if escaped {
                if Some(c) == terminator || c == SYNTAX_ESCAPE {
                    result.push(c);
                    escaped = false;
                } else {
                    self.cursor -= 1;
                    return Err(built_in_exceptions()
                        .reader_invalid_escape()
                        .create_with_context(self, &unit_to_char(c).to_string()));
                }
            } else if c == SYNTAX_ESCAPE {
                escaped = true;
            } else if Some(c) == terminator {
                return Ok(String::from_utf16_lossy(&result));
            } else {
                result.push(c);
            }
        }
        Err(built_in_exceptions()
            .reader_expected_end_of_quote()
            .create_with_context(self))
    }

    pub fn read_string(&mut self) -> Result<String, CommandSyntaxException> {
        if !self.can_read() {
            return Ok(String::new());
        }
        let next = self.peek();
        if Self::is_quoted_string_start(next) {
            self.skip();
            return self.read_string_until(next);
        }
        Ok(self.read_unquoted_string())
    }

    pub fn read_boolean(&mut self) -> Result<bool, CommandSyntaxException> {
        let ex = built_in_exceptions();
        let start = self.cursor;
        let value = self.read_string()?;
        if value.is_empty() {
            return Err(ex.reader_expected_bool().create_with_context(self));
        }
        match value.as_str() {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => {
                self.cursor = start;
                Err(ex.reader_invalid_bool().create_with_context(self, &value))
            }
        }
    }

    pub fn expect(&mut self, c: char) -> Result<(), CommandSyntaxException> {
        if !self.can_read() || self.peek() != c {
            return Err(built_in_exceptions()
                .reader_expected_symbol()
                .create_with_context(self, &c.to_string()));
        }
        self.skip();
        Ok(())
    }
}

impl ImmutableStringReader for StringReader {
    fn get_string(&self) -> &str {
        &self.string
    }

    fn get_remaining_length(&self) -> usize {
        self.units.len() - self.cursor
    }

    fn get_total_length(&self) -> usize {
        self.units.len()
    }

    fn get_cursor(&self) -> usize {
        self.cursor
    }

    fn get_read(&self) -> String {
        self.sub(0, self.cursor)
    }

    fn get_remaining(&self) -> String {
        self.sub(self.cursor, self.units.len())
    }

    fn can_read_n(&self, length: usize) -> bool {
        self.cursor + length <= self.units.len()
    }

    fn can_read(&self) -> bool {
        self.can_read_n(1)
    }

    /// Panics past the end, like Java's `StringIndexOutOfBoundsException`.
    fn peek(&self) -> char {
        unit_to_char(self.units[self.cursor])
    }

    fn peek_at(&self, offset: usize) -> char {
        unit_to_char(self.units[self.cursor + offset])
    }
}
