//! port: com.mojang.brigadier.suggestion.Suggestion @1.3.11
//! port: com.mojang.brigadier.suggestion.IntegerSuggestion @1.3.11

use std::cmp::Ordering;
use std::fmt;
use std::sync::Arc;

use lux_jcompat::JavaHash;
use lux_jcompat::string::{compare_to, utf16_len};

use crate::context::StringRange;
use crate::java_string::compare_to_ignore_case;
use crate::message::MessageRef;
use crate::string_reader::substring;

/// `Suggestion`, or `IntegerSuggestion` when [`Suggestion::get_int_value`] is `Some`.
#[derive(Clone)]
pub struct Suggestion {
    range: StringRange,
    text: String,
    tooltip: Option<MessageRef>,
    int_value: Option<i32>,
}

impl Suggestion {
    pub fn new(range: StringRange, text: impl Into<String>, tooltip: Option<MessageRef>) -> Self {
        Self {
            range,
            text: text.into(),
            tooltip,
            int_value: None,
        }
    }

    /// `new IntegerSuggestion(range, value, tooltip)`.
    pub fn new_int(range: StringRange, value: i32, tooltip: Option<MessageRef>) -> Self {
        Self {
            range,
            text: value.to_string(),
            tooltip,
            int_value: Some(value),
        }
    }

    pub fn get_range(&self) -> StringRange {
        self.range
    }

    pub fn get_text(&self) -> &str {
        &self.text
    }

    pub fn get_tooltip(&self) -> Option<&MessageRef> {
        self.tooltip.as_ref()
    }

    /// `IntegerSuggestion.getValue()`; `None` for a plain suggestion.
    pub fn get_int_value(&self) -> Option<i32> {
        self.int_value
    }

    // port: com.mojang.brigadier.suggestion.Suggestion#apply h=d17d3c0e
    pub fn apply(&self, input: &str) -> String {
        let len = utf16_len(input);
        if self.range.get_start() == 0 && self.range.get_end() == len {
            return self.text.clone();
        }
        let mut result = String::new();
        if self.range.get_start() > 0 {
            result.push_str(&substring(input, 0, self.range.get_start()));
        }
        result.push_str(&self.text);
        if self.range.get_end() < len {
            result.push_str(&substring(input, self.range.get_end(), len));
        }
        result
    }

    // port: com.mojang.brigadier.suggestion.Suggestion#expand h=c023baca
    /// Widens to `range`; the result is a plain suggestion unless the range is unchanged.
    pub fn expand(&self, command: &str, range: StringRange) -> Self {
        if range == self.range {
            return self.clone();
        }
        let mut result = String::new();
        if range.get_start() < self.range.get_start() {
            result.push_str(&substring(
                command,
                range.get_start(),
                self.range.get_start(),
            ));
        }
        result.push_str(&self.text);
        if range.get_end() > self.range.get_end() {
            result.push_str(&substring(command, self.range.get_end(), range.get_end()));
        }
        Self::new(range, result, self.tooltip.clone())
    }

    pub fn compare_to(&self, o: &Self) -> Ordering {
        match (self.int_value, o.int_value) {
            (Some(a), Some(b)) => a.cmp(&b),
            _ => compare_to(&self.text, &o.text),
        }
    }

    pub fn compare_to_ignore_case(&self, b: &Self) -> Ordering {
        if self.int_value.is_some() {
            return self.compare_to(b);
        }
        compare_to_ignore_case(&self.text, &b.text).cmp(&0)
    }
}

fn tooltip_eq(a: Option<&MessageRef>, b: Option<&MessageRef>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a.java_equals(b.as_ref()),
        _ => false,
    }
}

// deviation: symmetric; Java's plain `equals` also accepts an IntegerSuggestion with the same
// fields (their hashes differ, so only a hash collision could tell).
impl PartialEq for Suggestion {
    fn eq(&self, other: &Self) -> bool {
        self.int_value == other.int_value
            && self.range == other.range
            && self.text == other.text
            && tooltip_eq(self.tooltip.as_ref(), other.tooltip.as_ref())
    }
}

impl Eq for Suggestion {}

impl JavaHash for Suggestion {
    fn java_hash(&self) -> i32 {
        let tooltip = self.tooltip.as_ref().map_or(0, |t| t.java_hash());
        let base = 31i32
            .wrapping_add(self.range.java_hash())
            .wrapping_mul(31)
            .wrapping_add(self.text.java_hash())
            .wrapping_mul(31)
            .wrapping_add(tooltip);
        match self.int_value {
            Some(value) => 31i32
                .wrapping_add(base)
                .wrapping_mul(31)
                .wrapping_add(value),
            None => base,
        }
    }
}

/// Tooltips print through [`crate::Message::get_string`] (Java: `toString()`).
impl fmt::Display for Suggestion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let tooltip = self
            .tooltip
            .as_ref()
            .map_or_else(|| "null".to_owned(), |t| t.get_string());
        match self.int_value {
            Some(value) => write!(f, "IntegerSuggestion{{value={value}, ")?,
            None => f.write_str("Suggestion{")?,
        }
        write!(
            f,
            "range={}, text='{}', tooltip='{tooltip}'}}",
            self.range, self.text
        )
    }
}

impl fmt::Debug for Suggestion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
