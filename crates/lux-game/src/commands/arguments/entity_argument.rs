//! port: net.minecraft.commands.arguments.EntityArgument @26.3

use std::fmt;

use lux_brigadier::StringReader;
use lux_brigadier::arguments::{ArgumentParseError, ArgumentType};

use crate::commands::arguments::selector::entity_selector_parser::{
    EntitySelector, EntitySelectorParser,
};

#[derive(Debug, Clone, Copy)]
pub struct EntityArgument {
    pub single: bool,
    pub players_only: bool,
}

impl EntityArgument {
    pub fn player() -> Self {
        Self {
            single: true,
            players_only: true,
        }
    }

    pub fn players() -> Self {
        Self {
            single: false,
            players_only: true,
        }
    }

    pub fn entity() -> Self {
        Self {
            single: true,
            players_only: false,
        }
    }

    pub fn entities() -> Self {
        Self {
            single: false,
            players_only: false,
        }
    }

    pub fn flags_byte(&self) -> u8 {
        u8::from(self.single) | (u8::from(self.players_only) << 1)
    }
}

impl fmt::Display for EntityArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.single, self.players_only) {
            (true, true) => f.write_str("player()"),
            (false, true) => f.write_str("players()"),
            (true, false) => f.write_str("entity()"),
            (false, false) => f.write_str("entities()"),
        }
    }
}

impl ArgumentType for EntityArgument {
    type Output = EntitySelector;

    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        Ok(EntitySelectorParser::parse(reader, self.single)?)
    }

    fn get_examples(&self) -> Vec<String> {
        vec!["Player".into(), "0123".into(), "@p".into(), "@a".into()]
    }

    fn list_suggestions<S>(
        &self,
        _context: &lux_brigadier::context::CommandContext<S>,
        mut builder: lux_brigadier::suggestion::SuggestionsBuilder,
    ) -> Result<lux_brigadier::suggestion::Suggestions, lux_brigadier::CommandSyntaxException> {
        let rem = builder.get_remaining().to_string();
        if rem.starts_with('@')
            && let Some(bracket_idx) = rem.find('[')
        {
            let after = &rem[bracket_idx + 1..];
            let seg_rel = after.rfind(',').map_or(0, |c| c + 1);
            let seg = after[seg_rel..].trim_start();
            if !seg.contains('=') {
                let abs_start = builder.get_start() + bracket_idx + 1 + seg_rel;
                let mut sub = builder.create_offset(abs_start);
                for opt in [
                    "distance=",
                    "dx=",
                    "dy=",
                    "dz=",
                    "gamemode=",
                    "level=",
                    "limit=",
                    "name=",
                    "nbt=",
                    "scores=",
                    "sort=",
                    "tag=",
                    "team=",
                    "type=",
                    "x=",
                    "y=",
                    "z=",
                ] {
                    if opt.starts_with(seg) {
                        sub.suggest(opt);
                    }
                }
                return Ok(sub.build());
            }
        }
        for tok in ["@p", "@a", "@r", "@s", "@e"] {
            if self.players_only && tok == "@e" {
                continue;
            }
            if tok.starts_with(&rem) {
                builder.suggest(tok);
            }
        }
        Ok(builder.build())
    }
}
