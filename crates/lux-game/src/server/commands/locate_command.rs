//! port: net.minecraft.server.commands.LocateCommand @26.3

use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::BlockPos;
use lux_core::chat::Component;
use lux_jcompat::mth;
use lux_worldgen::DimensionKind;

use crate::commands::arguments::identifier_argument::IdentifierArgument;
use crate::commands::command_source_stack::CommandSourceStack;
use crate::world::level::levelgen::structure::{
    StructureKind, locate_nearest_biome, locate_nearest_structure,
};

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("locate")
            .requires(|s| s.has_permission(2))
            .then(literal::<CommandSourceStack>("structure").then(
                argument::<CommandSourceStack, _>("structure", IdentifierArgument::id()).executes(
                    |ctx| {
                        let target = IdentifierArgument::get_id(ctx, "structure").to_string();
                        execute_locate_structure(ctx.get_source(), &target)
                    },
                ),
            ))
            .then(literal::<CommandSourceStack>("biome").then(
                argument::<CommandSourceStack, _>("biome", IdentifierArgument::id()).executes(
                    |ctx| {
                        let target = IdentifierArgument::get_id(ctx, "biome").to_string();
                        execute_locate_biome(ctx.get_source(), &target)
                    },
                ),
            )),
    );
}

fn execute_locate_structure(
    src: &CommandSourceStack,
    raw: &str,
) -> Result<i32, lux_brigadier::exceptions::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let Some(kind) = StructureKind::parse(raw) else {
        src.send_failure(Component::literal(format!("Unknown structure: {raw}")));
        return Ok(0);
    };
    let origin = BlockPos::new(
        mth::floor(src.pos.x),
        mth::floor(src.pos.y),
        mth::floor(src.pos.z),
    );
    let Some(found) = locate_nearest_structure(rt.world_seed(), kind, origin) else {
        src.send_failure(Component::literal(format!(
            "Could not find structure {raw}"
        )));
        return Ok(0);
    };
    let dx = found.x - origin.x;
    let dz = found.z - origin.z;
    let dist = ((dx * dx + dz * dz) as f64).sqrt().round() as i32;
    src.send_success(Component::literal(format!(
        "The nearest {} is at [{}, {}, {}] ({} blocks away)",
        kind.id(),
        found.x,
        found.y,
        found.z,
        dist
    )));
    Ok(dist)
}

fn execute_locate_biome(
    src: &CommandSourceStack,
    raw: &str,
) -> Result<i32, lux_brigadier::exceptions::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let full = if raw.contains(':') {
        raw.to_string()
    } else {
        format!("minecraft:{raw}")
    };
    let origin = BlockPos::new(
        mth::floor(src.pos.x),
        mth::floor(src.pos.y),
        mth::floor(src.pos.z),
    );
    let Some(found) = locate_nearest_biome(
        rt.world_seed(),
        DimensionKind::Overworld,
        &full,
        origin,
        3200,
    ) else {
        src.send_failure(Component::literal(format!(
            "Could not find biome {full} within 3200 blocks"
        )));
        return Ok(0);
    };
    let dx = found.x - origin.x;
    let dz = found.z - origin.z;
    let dist = ((dx * dx + dz * dz) as f64).sqrt().round() as i32;
    src.send_success(Component::literal(format!(
        "The nearest {full} is at [{}, ~, {}] ({dist} blocks away)",
        found.x, found.z
    )));
    Ok(dist)
}
