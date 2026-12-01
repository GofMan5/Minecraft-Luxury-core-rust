//! port: net.minecraft.commands.arguments.GameModeArgument @26.3

use std::fmt;

use lux_brigadier::arguments::{ArgumentParseError, ArgumentType};
use lux_brigadier::exceptions::built_in_exceptions;
use lux_brigadier::{ImmutableStringReader, StringReader};
use lux_core::GameType;

#[derive(Debug, Clone, Copy, Default)]
pub struct GameModeArgument;

impl fmt::Display for GameModeArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("gamemode()")
    }
}

impl ArgumentType for GameModeArgument {
    type Output = GameType;

    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        let start = reader.get_cursor();
        let word = reader.read_unquoted_string();
        GameType::by_name(&word).ok_or_else(|| {
            reader.set_cursor(start);
            ArgumentParseError::Syntax(
                built_in_exceptions()
                    .dispatcher_unknown_argument()
                    .create_with_context(reader),
            )
        })
    }

    fn get_examples(&self) -> Vec<String> {
        vec!["survival".into(), "creative".into()]
    }
}
