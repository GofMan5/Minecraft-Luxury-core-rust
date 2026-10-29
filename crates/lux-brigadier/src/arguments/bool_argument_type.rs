//! port: com.mojang.brigadier.arguments.BoolArgumentType @1.3.11

use std::fmt;

use crate::StringReader;
use crate::arguments::{ArgumentParseError, ArgumentType};
use crate::context::CommandContext;
use crate::exceptions::CommandSyntaxException;
use crate::suggestion::{Suggestions, SuggestionsBuilder};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BoolArgumentType;

pub fn bool_arg() -> BoolArgumentType {
    BoolArgumentType
}

pub fn get_bool<S>(context: &CommandContext<S>, name: &str) -> bool {
    *context.get_argument::<bool>(name)
}

impl ArgumentType for BoolArgumentType {
    type Output = bool;

    fn parse(&self, reader: &mut StringReader) -> Result<bool, ArgumentParseError> {
        Ok(reader.read_boolean()?)
    }

    fn list_suggestions<S>(
        &self,
        _context: &CommandContext<S>,
        mut builder: SuggestionsBuilder,
    ) -> Result<Suggestions, CommandSyntaxException> {
        for value in ["true", "false"] {
            if value.starts_with(builder.get_remaining_lower_case()) {
                builder.suggest(value);
            }
        }
        Ok(builder.build())
    }

    fn get_examples(&self) -> Vec<String> {
        vec!["true".into(), "false".into()]
    }
}

/// Java inherits `Object.toString()` (`BoolArgumentType@<hash>`); this prints the class name.
// deviation: no identity hash in the text.
impl fmt::Display for BoolArgumentType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("bool()")
    }
}
