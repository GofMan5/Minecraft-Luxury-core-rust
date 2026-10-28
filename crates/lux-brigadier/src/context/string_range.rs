//! port: com.mojang.brigadier.context.StringRange @1.3.11

use std::fmt;

use lux_jcompat::JavaHash;

use crate::string_reader::substring;

/// Bounds are UTF-16 indices into the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StringRange {
    start: usize,
    end: usize,
}

impl StringRange {
    pub fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    pub fn at(pos: usize) -> Self {
        Self::new(pos, pos)
    }

    pub fn between(start: usize, end: usize) -> Self {
        Self::new(start, end)
    }

    pub fn encompassing(a: &Self, b: &Self) -> Self {
        Self::new(a.start.min(b.start), a.end.max(b.end))
    }

    pub fn get_start(&self) -> usize {
        self.start
    }

    pub fn get_end(&self) -> usize {
        self.end
    }

    pub fn get(&self, string: &str) -> String {
        substring(string, self.start, self.end)
    }

    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }

    pub fn get_length(&self) -> usize {
        self.end - self.start
    }
}

impl JavaHash for StringRange {
    fn java_hash(&self) -> i32 {
        // Objects.hash(start, end)
        31i32
            .wrapping_add(self.start as i32)
            .wrapping_mul(31)
            .wrapping_add(self.end as i32)
    }
}

impl fmt::Display for StringRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "StringRange{{start={}, end={}}}", self.start, self.end)
    }
}
