//! port: com.mojang.brigadier.suggestion.SuggestionsBuilder @1.3.11

use lux_jcompat::string::utf16_len;

use crate::context::StringRange;
use crate::java_string::to_lower_root;
use crate::message::MessageRef;
use crate::string_reader::substring;
use crate::suggestion::{Suggestion, Suggestions};

#[derive(Clone, Debug)]
pub struct SuggestionsBuilder {
    input: String,
    input_lower_case: String,
    start: usize,
    remaining: String,
    remaining_lower_case: String,
    result: Vec<Suggestion>,
}

impl SuggestionsBuilder {
    pub fn new(input: &str, start: usize) -> Self {
        Self::new_with_lower(input, &to_lower_root(input), start)
    }

    pub fn new_with_lower(input: &str, input_lower_case: &str, start: usize) -> Self {
        Self {
            input: input.to_owned(),
            input_lower_case: input_lower_case.to_owned(),
            start,
            remaining: substring(input, start, utf16_len(input)),
            remaining_lower_case: substring(input_lower_case, start, utf16_len(input_lower_case)),
            result: Vec::new(),
        }
    }

    pub fn get_input(&self) -> &str {
        &self.input
    }

    pub fn get_start(&self) -> usize {
        self.start
    }

    pub fn get_remaining(&self) -> &str {
        &self.remaining
    }

    pub fn get_remaining_lower_case(&self) -> &str {
        &self.remaining_lower_case
    }

    pub fn build(&self) -> Suggestions {
        Suggestions::create(&self.input, self.result.iter().cloned())
    }

    fn range(&self) -> StringRange {
        StringRange::between(self.start, utf16_len(&self.input))
    }

    pub fn suggest(&mut self, text: &str) -> &mut Self {
        self.suggest_with_tooltip(text, None)
    }

    pub fn suggest_with_tooltip(&mut self, text: &str, tooltip: Option<MessageRef>) -> &mut Self {
        if text != self.remaining {
            self.result
                .push(Suggestion::new(self.range(), text, tooltip));
        }
        self
    }

    pub fn suggest_int(&mut self, value: i32) -> &mut Self {
        self.suggest_int_with_tooltip(value, None)
    }

    pub fn suggest_int_with_tooltip(
        &mut self,
        value: i32,
        tooltip: Option<MessageRef>,
    ) -> &mut Self {
        self.result
            .push(Suggestion::new_int(self.range(), value, tooltip));
        self
    }

    pub fn add(&mut self, other: &SuggestionsBuilder) -> &mut Self {
        self.result.extend(other.result.iter().cloned());
        self
    }

    pub fn create_offset(&self, start: usize) -> Self {
        Self::new_with_lower(&self.input, &self.input_lower_case, start)
    }

    pub fn restart(&self) -> Self {
        self.create_offset(self.start)
    }
}
