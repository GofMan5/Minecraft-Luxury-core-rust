//! port: net.minecraft.server.commands.FillCommand @26.3

use indexmap::IndexMap;
use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::chat::Component;
use lux_core::{BlockPos, ChunkPos, SectionPos};
use lux_nbt::CompoundTag;
use lux_protocol::codec::VarLong;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::play::{BlockUpdate, SectionBlocksUpdate};

use crate::commands::arguments::block_pos_argument::{BlockPosArgument, BlockPosCoord};
use crate::commands::arguments::block_state_argument::BlockStateArgument;
use crate::commands::command_source_stack::{CommandRuntime, CommandSourceStack};
use crate::world::level::block_state_props::{default_state_by_name, is_air};
use crate::world::level::lighting::threaded_level_light_engine::ChunkLightUpdate;

const MAX_FILL_VOLUME: i64 = 32768;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillMode {
    Replace,
    Outline,
    Hollow,
    Destroy,
    Keep,
}

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    let make_exec = |mode: FillMode| {
        move |ctx: &lux_brigadier::context::CommandContext<CommandSourceStack>| {
            let from = *ctx.get_argument::<BlockPosCoord>("from");
            let to = *ctx.get_argument::<BlockPosCoord>("to");
            let block = *ctx.get_argument::<u16>("block");
            execute_fill(ctx.get_source(), from, to, block, mode, None)
        }
    };

    dispatcher.register(
        literal::<CommandSourceStack>("fill")
            .requires(|s| s.has_permission(2))
            .then(
                argument::<CommandSourceStack, _>("from", BlockPosArgument).then(
                    argument::<CommandSourceStack, _>("to", BlockPosArgument).then(
                        argument::<CommandSourceStack, _>("block", BlockStateArgument)
                            .executes(make_exec(FillMode::Replace))
                            .then(literal("destroy").executes(make_exec(FillMode::Destroy)))
                            .then(literal("keep").executes(make_exec(FillMode::Keep)))
                            .then(literal("outline").executes(make_exec(FillMode::Outline)))
                            .then(literal("hollow").executes(make_exec(FillMode::Hollow)))
                            .then(
                                literal("replace")
                                    .executes(make_exec(FillMode::Replace))
                                    .then(
                                        argument::<CommandSourceStack, _>(
                                            "filter",
                                            BlockStateArgument,
                                        )
                                        .executes(|ctx| {
                                            let from = *ctx.get_argument::<BlockPosCoord>("from");
                                            let to = *ctx.get_argument::<BlockPosCoord>("to");
                                            let block = *ctx.get_argument::<u16>("block");
                                            let filter = *ctx.get_argument::<u16>("filter");
                                            execute_fill(
                                                ctx.get_source(),
                                                from,
                                                to,
                                                block,
                                                FillMode::Replace,
                                                Some(filter),
                                            )
                                        }),
                                    ),
                            ),
                    ),
                ),
            ),
    );
}

fn execute_fill(
    src: &CommandSourceStack,
    from_c: BlockPosCoord,
    to_c: BlockPosCoord,
    block: u16,
    mode: FillMode,
    filter: Option<u16>,
) -> Result<i32, lux_brigadier::exceptions::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let a = from_c.resolve(src.pos);
    let b = to_c.resolve(src.pos);
    let min_x = a.x.min(b.x);
    let max_x = a.x.max(b.x);
    let min_y = a.y.min(b.y).max(-64);
    let max_y = a.y.max(b.y).min(319);
    let min_z = a.z.min(b.z);
    let max_z = a.z.max(b.z);
    if min_y > max_y {
        return Ok(0);
    }

    let dx = i128::from(max_x) - i128::from(min_x) + 1;
    let dy = i128::from(max_y) - i128::from(min_y) + 1;
    let dz = i128::from(max_z) - i128::from(min_z) + 1;
    let vol = dx.saturating_mul(dy).saturating_mul(dz);
    if vol > i128::from(MAX_FILL_VOLUME) {
        src.send_failure(Component::literal(format!(
            "Too many blocks in the specified area (maximum {MAX_FILL_VOLUME}, specified {vol})"
        )));
        return Ok(0);
    }

    let air = default_state_by_name("minecraft:air").unwrap_or(0);
    let mut edits: Vec<(BlockPos, u16, Option<CompoundTag>)> = Vec::new();
    for y in min_y..=max_y {
        for z in min_z..=max_z {
            for x in min_x..=max_x {
                let pos = BlockPos::new(x, y, z);
                let is_shell = x == min_x
                    || x == max_x
                    || y == min_y
                    || y == max_y
                    || z == min_z
                    || z == max_z;
                match mode {
                    FillMode::Keep => {
                        if is_air(rt.chunks().get_block_state_at(pos)) {
                            edits.push((pos, block, None));
                        }
                    }
                    FillMode::Outline => {
                        if is_shell {
                            edits.push((pos, block, None));
                        }
                    }
                    FillMode::Hollow => {
                        edits.push((pos, if is_shell { block } else { air }, None));
                    }
                    FillMode::Replace | FillMode::Destroy => {
                        if let Some(f) = filter {
                            if rt.chunks().get_block_state_at(pos) == f {
                                edits.push((pos, block, None));
                            }
                        } else {
                            edits.push((pos, block, None));
                        }
                    }
                }
            }
        }
    }

    let (changed, light_updates) = rt.chunks().apply_block_batch(&edits);
    let count = changed.len() as i32;
    broadcast_batch_block_changes(rt, &changed, light_updates);
    if count == 0 {
        src.send_failure(Component::literal("No blocks were filled"));
    } else {
        src.send_success(Component::literal(format!(
            "Successfully filled {count} block(s)"
        )));
    }
    Ok(count)
}

/// Broadcasts batched block changes using `SectionBlocksUpdate` (or `BlockUpdate` for single
/// changes in a section) and dispatches cross-region `LightUpdate` frames.
pub fn broadcast_batch_block_changes(
    rt: &dyn CommandRuntime,
    changed: &[(BlockPos, u16)],
    light_updates: Vec<ChunkLightUpdate>,
) {
    let mut by_sec: IndexMap<SectionPos, Vec<(BlockPos, u16)>> = IndexMap::new();
    for &(pos, st) in changed {
        by_sec
            .entry(SectionPos::of_block(&pos))
            .or_default()
            .push((pos, st));
    }
    for (sec, items) in by_sec {
        let cp = ChunkPos::new(sec.x(), sec.z());
        if items.len() == 1 {
            let (pos, st) = items[0];
            if let Ok(f) = PreparedFrame::new(&BlockUpdate {
                pos,
                block_state: i32::from(st),
            }) {
                rt.broadcast_chunk_frame(cp, f);
            }
        } else {
            let states: Vec<VarLong> = items
                .iter()
                .map(|&(pos, st)| {
                    let rel = lux_core::pos::section_pos::section_relative_pos(&pos) as i64 & 4095;
                    VarLong((i64::from(st) << 12) | rel)
                })
                .collect();
            if let Ok(f) = PreparedFrame::new(&SectionBlocksUpdate {
                section_pos: sec,
                states,
            }) {
                rt.broadcast_chunk_frame(cp, f);
            }
        }
    }
    rt.broadcast_light_updates(light_updates);
}
