//! port: net.minecraft.commands.arguments.MessageArgument @26.3

use std::fmt;

use lux_brigadier::arguments::{ArgumentParseError, ArgumentType};
use lux_brigadier::{ImmutableStringReader, StringReader};

#[derive(Debug, Clone, Copy, Default)]
pub struct MessageArgument;

impl fmt::Display for MessageArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("message()")
    }
}

impl ArgumentType for MessageArgument {
    type Output = String;

    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        let start = reader.get_cursor();
        let rest = reader.get_remaining().to_string();
        reader.set_cursor(start + rest.len());
        Ok(rest)
    }

    fn get_examples(&self) -> Vec<String> {
        vec!["Hello world!".into(), "foo".into()]
    }
}
