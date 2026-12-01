//! port: net.minecraft.commands.arguments.coordinates.BlockPosArgument @26.3

use std::fmt;

use lux_brigadier::arguments::{ArgumentParseError, ArgumentType};
use lux_brigadier::exceptions::built_in_exceptions;
use lux_brigadier::{ImmutableStringReader, StringReader};
use lux_core::{BlockPos, Vec3};
use lux_jcompat::mth;

#[derive(Debug, Clone, Copy)]
pub struct BlockPosCoord {
    pub x: (bool, i32),
    pub y: (bool, i32),
    pub z: (bool, i32),
}

impl BlockPosCoord {
    pub fn resolve(&self, origin: Vec3) -> BlockPos {
        let bx = mth::floor(origin.x);
        let by = mth::floor(origin.y);
        let bz = mth::floor(origin.z);
        BlockPos::new(
            if self.x.0 { bx + self.x.1 } else { self.x.1 },
            if self.y.0 { by + self.y.1 } else { self.y.1 },
            if self.z.0 { bz + self.z.1 } else { self.z.1 },
        )
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct BlockPosArgument;

impl fmt::Display for BlockPosArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("block_pos()")
    }
}

fn parse_block_coord(reader: &mut StringReader) -> Result<(bool, i32), ArgumentParseError> {
    if !reader.can_read() {
        return Err(ArgumentParseError::Syntax(
            built_in_exceptions()
                .reader_expected_int()
                .create_with_context(reader),
        ));
    }
    let rel = if reader.peek() == '~' {
        reader.skip();
        true
    } else {
        false
    };
    if !reader.can_read() || reader.peek() == ' ' {
        if rel {
            return Ok((true, 0));
        }
        return Err(ArgumentParseError::Syntax(
            built_in_exceptions()
                .reader_expected_int()
                .create_with_context(reader),
        ));
    }
    let d = reader.read_double()?;
    Ok((rel, mth::floor(d)))
}

impl ArgumentType for BlockPosArgument {
    type Output = BlockPosCoord;

    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        let x = parse_block_coord(reader)?;
        reader.expect(' ')?;
        let y = parse_block_coord(reader)?;
        reader.expect(' ')?;
        let z = parse_block_coord(reader)?;
        Ok(BlockPosCoord { x, y, z })
    }

    fn get_examples(&self) -> Vec<String> {
        vec!["0 0 0".into(), "~ ~ ~".into(), "~1 ~-2 ~3".into()]
    }
}
