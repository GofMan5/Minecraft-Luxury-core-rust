//! port: net.minecraft.server.commands.SetBlockCommand @26.3

use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::chat::Component;
use lux_core::{BlockPos, ChunkPos};
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::play::BlockUpdate;

use crate::commands::arguments::block_pos_argument::{BlockPosArgument, BlockPosCoord};
use crate::commands::arguments::block_state_argument::BlockStateArgument;
use crate::commands::command_source_stack::CommandSourceStack;
use crate::world::level::block_state_props::is_air;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetBlockMode {
    Replace,
    Keep,
    Destroy,
}

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    let make_exec = |mode: SetBlockMode| {
        move |ctx: &lux_brigadier::context::CommandContext<CommandSourceStack>| {
            let coord = *ctx.get_argument::<BlockPosCoord>("pos");
            let state = *ctx.get_argument::<u16>("block");
            execute_setblock(ctx.get_source(), coord, state, mode)
        }
    };

    dispatcher.register(
        literal::<CommandSourceStack>("setblock")
            .requires(|s| s.has_permission(2))
            .then(
                argument::<CommandSourceStack, _>("pos", BlockPosArgument).then(
                    argument::<CommandSourceStack, _>("block", BlockStateArgument)
                        .executes(make_exec(SetBlockMode::Replace))
                        .then(literal("replace").executes(make_exec(SetBlockMode::Replace)))
                        .then(literal("keep").executes(make_exec(SetBlockMode::Keep)))
                        .then(literal("destroy").executes(make_exec(SetBlockMode::Destroy))),
                ),
            ),
    );
}

fn execute_setblock(
    src: &CommandSourceStack,
    coord: BlockPosCoord,
    state: u16,
    mode: SetBlockMode,
) -> Result<i32, lux_brigadier::exceptions::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let pos: BlockPos = coord.resolve(src.pos);
    let cur = rt.chunks().get_block_state_at(pos);
    if mode == SetBlockMode::Keep && !is_air(cur) {
        src.send_failure(Component::literal("Could not set the block"));
        return Ok(0);
    }
    if cur == state && rt.chunks().get_block_entity_model(pos).is_none() {
        src.send_failure(Component::literal("Could not set the block"));
        return Ok(0);
    }

    let (_, _, _, lus) = rt.chunks().apply_block_transaction(pos, state);
    if let Ok(frame) = PreparedFrame::new(&BlockUpdate {
        pos,
        block_state: i32::from(state),
    }) {
        rt.broadcast_chunk_frame(ChunkPos::new(pos.x >> 4, pos.z >> 4), frame);
    }
    rt.broadcast_light_updates(lus);
    rt.notify_block_placed(pos, state);

    src.send_success(Component::literal(format!(
        "Changed the block at {}, {}, {}",
        pos.x, pos.y, pos.z
    )));
    Ok(1)
}
