//! port: com.mojang.brigadier.arguments.StringArgumentType @1.3.11

use std::fmt;

use crate::arguments::ArgumentType;
use crate::context::CommandContext;
use crate::exceptions::CommandSyntaxException;
use crate::{ImmutableStringReader, StringReader};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StringType {
    SingleWord,
    QuotablePhrase,
    GreedyPhrase,
}

impl StringType {
    pub fn get_examples(self) -> &'static [&'static str] {
        match self {
            Self::SingleWord => &["word", "words_with_underscores"],
            Self::QuotablePhrase => &["\"quoted phrase\"", "word", "\"\""],
            Self::GreedyPhrase => &["word", "words with spaces", "\"and symbols\""],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StringArgumentType {
    type_: StringType,
}

impl StringArgumentType {
    pub fn get_type(&self) -> StringType {
        self.type_
    }
}

pub fn word() -> StringArgumentType {
    StringArgumentType {
        type_: StringType::SingleWord,
    }
}

/// `StringArgumentType.string()`.
pub fn string() -> StringArgumentType {
    StringArgumentType {
        type_: StringType::QuotablePhrase,
    }
}

pub fn greedy_string() -> StringArgumentType {
    StringArgumentType {
        type_: StringType::GreedyPhrase,
    }
}

pub fn get_string<S>(context: &CommandContext<S>, name: &str) -> String {
    context.get_argument::<String>(name).clone()
}

impl ArgumentType for StringArgumentType {
    type Output = String;

    fn parse(&self, reader: &mut StringReader) -> Result<String, CommandSyntaxException> {
        match self.type_ {
            StringType::GreedyPhrase => {
                let text = reader.get_remaining();
                reader.set_cursor(reader.get_total_length());
                Ok(text)
            }
            StringType::SingleWord => Ok(reader.read_unquoted_string()),
            StringType::QuotablePhrase => reader.read_string(),
        }
    }

    fn get_examples(&self) -> Vec<String> {
        self.type_
            .get_examples()
            .iter()
            .map(|s| (*s).to_owned())
            .collect()
    }
}

impl fmt::Display for StringArgumentType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("string()")
    }
}

// port: com.mojang.brigadier.arguments.StringArgumentType#escapeIfRequired h=b9557fe4
pub fn escape_if_required(input: &str) -> String {
    if input
        .chars()
        .all(StringReader::is_allowed_in_unquoted_string)
    {
        return input.to_owned();
    }
    let mut result = String::with_capacity(input.len() + 2);
    result.push('"');
    for c in input.chars() {
        if c == '\\' || c == '"' {
            result.push('\\');
        }
        result.push(c);
    }
    result.push('"');
    result
}
