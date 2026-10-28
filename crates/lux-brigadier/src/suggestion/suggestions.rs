//! port: com.mojang.brigadier.suggestion.Suggestions @1.3.11

use std::fmt;

use lux_jcompat::JavaHashSet;

use crate::context::StringRange;
use crate::suggestion::Suggestion;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestions {
    range: StringRange,
    suggestions: Vec<Suggestion>,
}

impl Suggestions {
    pub fn new(range: StringRange, suggestions: Vec<Suggestion>) -> Self {
        Self { range, suggestions }
    }

    // deviation: synchronous (Java returns a completed future).
    pub fn empty() -> Self {
        Self::new(StringRange::at(0), Vec::new())
    }

    pub fn get_range(&self) -> StringRange {
        self.range
    }

    pub fn get_list(&self) -> &[Suggestion] {
        &self.suggestions
    }

    pub fn is_empty(&self) -> bool {
        self.suggestions.is_empty()
    }

    // port: com.mojang.brigadier.suggestion.Suggestions#merge h=3c4a676e
    pub fn merge(command: &str, input: &[Suggestions]) -> Self {
        match input {
            [] => Self::empty(),
            [single] => single.clone(),
            _ => {
                let texts: JavaHashSet<Suggestion> = input
                    .iter()
                    .flat_map(|s| s.suggestions.iter().cloned())
                    .collect();
                Self::create(command, texts.iter().cloned())
            }
        }
    }

    // port: com.mojang.brigadier.suggestion.Suggestions#create h=eb7a4419
    pub fn create(command: &str, suggestions: impl IntoIterator<Item = Suggestion>) -> Self {
        let suggestions: Vec<Suggestion> = suggestions.into_iter().collect();
        let (Some(start), Some(end)) = (
            suggestions.iter().map(|s| s.get_range().get_start()).min(),
            suggestions.iter().map(|s| s.get_range().get_end()).max(),
        ) else {
            return Self::empty();
        };
        let range = StringRange::new(start, end);
        let texts: JavaHashSet<Suggestion> = suggestions
            .iter()
            .map(|s| s.expand(command, range))
            .collect();
        let mut sorted: Vec<Suggestion> = texts.iter().cloned().collect();
        sorted.sort_by(|a, b| a.compare_to_ignore_case(b));
        Self::new(range, sorted)
    }
}

impl fmt::Display for Suggestions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Suggestions{{range={}, suggestions=[", self.range)?;
        for (i, s) in self.suggestions.iter().enumerate() {
            if i > 0 {
                f.write_str(", ")?;
            }
            write!(f, "{s}")?;
        }
        f.write_str("]}")
    }
}
