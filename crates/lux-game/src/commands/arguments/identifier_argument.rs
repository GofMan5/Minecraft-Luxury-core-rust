//! port: net.minecraft.commands.arguments.IdentifierArgument @26.3

use std::fmt;

use lux_brigadier::arguments::{ArgumentParseError, ArgumentType};
use lux_brigadier::context::CommandContext;
use lux_brigadier::exceptions::built_in_exceptions;
use lux_brigadier::{ImmutableStringReader, StringReader};
use lux_core::Identifier;

fn is_allowed_in_identifier(ch: char) -> bool {
    ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '_' | ':' | '/' | '.' | '-')
}

#[derive(Debug, Clone, Copy, Default)]
pub struct IdentifierArgument;

impl IdentifierArgument {
    pub fn id() -> Self {
        Self
    }

    pub fn get_id<S>(context: &CommandContext<S>, name: &str) -> Identifier {
        context.get_argument::<Identifier>(name).clone()
    }
}

impl fmt::Display for IdentifierArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("id()")
    }
}

impl ArgumentType for IdentifierArgument {
    type Output = Identifier;

    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        let start = reader.get_cursor();
        let mut token = String::new();
        while reader.can_read() && is_allowed_in_identifier(reader.peek()) {
            token.push(reader.read());
        }
        Identifier::parse(&token).map_err(|_| {
            reader.set_cursor(start);
            ArgumentParseError::Syntax(
                built_in_exceptions()
                    .reader_invalid_bool()
                    .create_with_context(reader, &token),
            )
        })
    }

    fn get_examples(&self) -> Vec<String> {
        vec!["foo".into(), "foo:bar".into(), "012".into()]
    }
}
