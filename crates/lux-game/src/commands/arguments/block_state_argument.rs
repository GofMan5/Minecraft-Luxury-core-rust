//! port: net.minecraft.commands.arguments.blocks.BlockStateArgument @26.3
//! port: net.minecraft.commands.arguments.item.ItemArgument @26.3

use std::fmt;

use lux_brigadier::arguments::{ArgumentParseError, ArgumentType};
use lux_brigadier::exceptions::built_in_exceptions;
use lux_brigadier::{ImmutableStringReader, StringReader};
use lux_core::Identifier;
use lux_data::builtin_registries::ITEM;

use crate::world::item::item_props::normalize_item_name;
use crate::world::level::block_state_props::{default_state_by_name, with_state_property};

/// Parses `<block_id>` or `<block_id>[k1=v1,k2=v2]` into runtime block state id.
pub fn parse_block_state_spec(spec: &str) -> Option<u16> {
    if let Some((name, props_part)) = spec.split_once('[') {
        let props_inner = props_part.strip_suffix(']')?;
        let mut st = default_state_by_name(name.trim())?;
        if !props_inner.trim().is_empty() {
            for pair in props_inner.split(',') {
                let (k, v) = pair.split_once('=')?;
                st = with_state_property(st, k.trim(), v.trim())?;
            }
        }
        Some(st)
    } else {
        default_state_by_name(spec.trim())
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct BlockStateArgument;

impl fmt::Display for BlockStateArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("block_state()")
    }
}

impl ArgumentType for BlockStateArgument {
    type Output = u16;

    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        let start = reader.get_cursor();
        let mut in_brackets = false;
        while reader.can_read() {
            let ch = reader.peek();
            if ch == '[' {
                in_brackets = true;
            } else if ch == ']' {
                in_brackets = false;
            } else if ch == ' ' && !in_brackets {
                break;
            }
            reader.skip();
        }
        let token = reader.get_string()[start..reader.get_cursor()].to_string();
        parse_block_state_spec(&token).ok_or_else(|| {
            reader.set_cursor(start);
            ArgumentParseError::Syntax(
                built_in_exceptions()
                    .reader_invalid_bool()
                    .create_with_context(reader, &token),
            )
        })
    }

    fn get_examples(&self) -> Vec<String> {
        vec![
            "stone".into(),
            "minecraft:stone".into(),
            "furnace[facing=north,lit=true]".into(),
        ]
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ItemInputArgument;

impl fmt::Display for ItemInputArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("item_stack()")
    }
}

impl ArgumentType for ItemInputArgument {
    type Output = Identifier;

    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        let start = reader.get_cursor();
        while reader.can_read() && reader.peek() != ' ' {
            reader.skip();
        }
        let token = reader.get_string()[start..reader.get_cursor()].to_string();
        let full = normalize_item_name(&token);
        if ITEM.id(&full).is_some()
            && let Ok(id) = Identifier::parse(&full)
        {
            return Ok(id);
        }
        reader.set_cursor(start);
        Err(ArgumentParseError::Syntax(
            built_in_exceptions()
                .reader_invalid_bool()
                .create_with_context(reader, &token),
        ))
    }

    fn get_examples(&self) -> Vec<String> {
        vec!["stone".into(), "minecraft:diamond".into()]
    }
}
