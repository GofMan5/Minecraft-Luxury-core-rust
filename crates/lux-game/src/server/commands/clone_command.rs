//! port: net.minecraft.server.commands.CloneCommands @26.3

use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::BlockPos;
use lux_core::chat::Component;

use crate::commands::arguments::block_pos_argument::{BlockPosArgument, BlockPosCoord};
use crate::commands::command_source_stack::CommandSourceStack;
use crate::server::commands::fill_command::broadcast_batch_block_changes;
use crate::world::level::block_state_props::{default_state_by_name, is_air};

const MAX_CLONE_BLOCKS: i64 = 32768;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloneMask {
    Replace,
    Masked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloneMode {
    Normal,
    Force,
    Move,
}

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    let make_exec = |mask: CloneMask, mode: CloneMode| {
        move |ctx: &lux_brigadier::context::CommandContext<CommandSourceStack>| {
            let begin = *ctx.get_argument::<BlockPosCoord>("begin");
            let end = *ctx.get_argument::<BlockPosCoord>("end");
            let dest = *ctx.get_argument::<BlockPosCoord>("destination");
            execute_clone(ctx.get_source(), begin, end, dest, mask, mode)
        }
    };

    let build_mode_branches = |mask: CloneMask| {
        let mut node = literal::<CommandSourceStack>(match mask {
            CloneMask::Replace => "replace",
            CloneMask::Masked => "masked",
        })
        .executes(make_exec(mask, CloneMode::Normal));
        node = node
            .then(literal("normal").executes(make_exec(mask, CloneMode::Normal)))
            .then(literal("force").executes(make_exec(mask, CloneMode::Force)))
            .then(literal("move").executes(make_exec(mask, CloneMode::Move)));
        node
    };

    dispatcher.register(
        literal::<CommandSourceStack>("clone")
            .requires(|s| s.has_permission(2))
            .then(
                argument::<CommandSourceStack, _>("begin", BlockPosArgument).then(
                    argument::<CommandSourceStack, _>("end", BlockPosArgument).then(
                        argument::<CommandSourceStack, _>("destination", BlockPosArgument)
                            .executes(make_exec(CloneMask::Replace, CloneMode::Normal))
                            .then(build_mode_branches(CloneMask::Replace))
                            .then(build_mode_branches(CloneMask::Masked)),
                    ),
                ),
            ),
    );
}

fn execute_clone(
    src: &CommandSourceStack,
    begin_c: BlockPosCoord,
    end_c: BlockPosCoord,
    dest_c: BlockPosCoord,
    mask: CloneMask,
    mode: CloneMode,
) -> Result<i32, lux_brigadier::exceptions::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let b = begin_c.resolve(src.pos);
    let e = end_c.resolve(src.pos);
    let d = dest_c.resolve(src.pos);

    let min_x = b.x.min(e.x);
    let max_x = b.x.max(e.x);
    let min_y = b.y.min(e.y).max(-64);
    let max_y = b.y.max(e.y).min(319);
    let min_z = b.z.min(e.z);
    let max_z = b.z.max(e.z);
    if min_y > max_y {
        return Ok(0);
    }

    let dx64 = i64::from(max_x) - i64::from(min_x) + 1;
    let dy64 = i64::from(max_y) - i64::from(min_y) + 1;
    let dz64 = i64::from(max_z) - i64::from(min_z) + 1;
    let vol = i128::from(dx64)
        .saturating_mul(i128::from(dy64))
        .saturating_mul(i128::from(dz64));
    if vol > i128::from(MAX_CLONE_BLOCKS) {
        src.send_failure(Component::literal(format!(
            "Too many blocks in the specified area (maximum {MAX_CLONE_BLOCKS}, specified {vol})"
        )));
        return Ok(0);
    }

    let dmin_x = i64::from(d.x);
    let dmax_x = i64::from(d.x) + dx64 - 1;
    let dmin_y = i64::from(d.y);
    let dmax_y = i64::from(d.y) + dy64 - 1;
    let dmin_z = i64::from(d.z);
    let dmax_z = i64::from(d.z) + dz64 - 1;

    let overlaps = !(i64::from(max_x) < dmin_x
        || i64::from(min_x) > dmax_x
        || i64::from(max_y) < dmin_y
        || i64::from(min_y) > dmax_y
        || i64::from(max_z) < dmin_z
        || i64::from(min_z) > dmax_z);
    if overlaps && mode == CloneMode::Normal {
        src.send_failure(Component::literal("Source and destination can not overlap"));
        return Ok(0);
    }

    let air = default_state_by_name("minecraft:air").unwrap_or(0);
    let mut snapshot = Vec::new();
    let mut clears = Vec::new();
    for sy in min_y..=max_y {
        for sz in min_z..=max_z {
            for sx in min_x..=max_x {
                let spos = BlockPos::new(sx, sy, sz);
                let st = rt.chunks().get_block_state_at(spos);
                let be = rt
                    .chunks()
                    .get_block_entity_model(spos)
                    .map(|m| m.to_anvil_nbt());
                if mask == CloneMask::Masked && is_air(st) {
                    continue;
                }
                let tpos =
                    BlockPos::new(d.x + (sx - min_x), d.y + (sy - min_y), d.z + (sz - min_z));
                snapshot.push((tpos, st, be));
                if mode == CloneMode::Move {
                    clears.push((spos, air, None));
                }
            }
        }
    }

    let mut edits = Vec::with_capacity(clears.len() + snapshot.len());
    edits.extend(clears);
    edits.extend(snapshot);

    let (changed, light_updates) = rt.chunks().apply_block_batch(&edits);
    let count = changed.len() as i32;
    broadcast_batch_block_changes(rt, &changed, light_updates);
    if count == 0 {
        src.send_failure(Component::literal("No blocks were cloned"));
    } else {
        src.send_success(Component::literal(format!("Cloned {count} block(s)")));
    }
    Ok(count)
}
