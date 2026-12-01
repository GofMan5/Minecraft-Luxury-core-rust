//! port: net.minecraft.server.commands.ItemCommands @26.3

use lux_brigadier::arguments::{get_integer, get_string, integer_range, word};
use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::chat::Component;
use lux_core::{BlockPos, ChunkPos, Identifier, ItemStack};
use lux_nbt::Tag;
use lux_protocol::codec::nbt::Trusted;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::play::BlockEntityData;

use crate::commands::arguments::block_pos_argument::{BlockPosArgument, BlockPosCoord};
use crate::commands::arguments::block_state_argument::ItemInputArgument;
use crate::commands::arguments::entity_argument::EntityArgument;
use crate::commands::arguments::selector::entity_selector_parser::EntitySelector;
use crate::commands::command_source_stack::CommandSourceStack;
use crate::world::level::block::block_entities::BlockEntityDataModel;

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("item")
            .requires(|s| s.has_permission(2))
            .then(
                literal("replace")
                    .then(
                        literal("entity").then(
                            argument::<CommandSourceStack, _>("targets", EntityArgument::players())
                                .then(
                                    argument::<CommandSourceStack, _>("slot", word()).then(
                                        literal("with").then(
                                            argument::<CommandSourceStack, _>(
                                                "item",
                                                ItemInputArgument,
                                            )
                                            .executes(|ctx| {
                                                let sel =
                                                    ctx.get_argument::<EntitySelector>("targets");
                                                let slot = get_string(ctx, "slot").to_string();
                                                let item =
                                                    ctx.get_argument::<Identifier>("item").clone();
                                                replace_entity(
                                                    ctx.get_source(),
                                                    sel,
                                                    slot,
                                                    ItemStack::new(item, 1),
                                                )
                                            })
                                            .then(
                                                argument::<CommandSourceStack, _>(
                                                    "count",
                                                    integer_range(1, 64),
                                                )
                                                .executes(|ctx| {
                                                    let sel = ctx
                                                        .get_argument::<EntitySelector>("targets");
                                                    let slot = get_string(ctx, "slot").to_string();
                                                    let item = ctx
                                                        .get_argument::<Identifier>("item")
                                                        .clone();
                                                    let count = get_integer(ctx, "count");
                                                    replace_entity(
                                                        ctx.get_source(),
                                                        sel,
                                                        slot,
                                                        ItemStack::new(item, count),
                                                    )
                                                }),
                                            ),
                                        ),
                                    ),
                                ),
                        ),
                    )
                    .then(
                        literal("block").then(
                            argument::<CommandSourceStack, _>("pos", BlockPosArgument).then(
                                argument::<CommandSourceStack, _>("slot", word()).then(
                                    literal("with").then(
                                        argument::<CommandSourceStack, _>(
                                            "item",
                                            ItemInputArgument,
                                        )
                                        .executes(|ctx| {
                                            let pos_c = *ctx.get_argument::<BlockPosCoord>("pos");
                                            let slot = get_string(ctx, "slot").to_string();
                                            let item =
                                                ctx.get_argument::<Identifier>("item").clone();
                                            replace_block(
                                                ctx.get_source(),
                                                pos_c,
                                                &slot,
                                                ItemStack::new(item, 1),
                                            )
                                        })
                                        .then(
                                            argument::<CommandSourceStack, _>(
                                                "count",
                                                integer_range(1, 64),
                                            )
                                            .executes(
                                                |ctx| {
                                                    let pos_c =
                                                        *ctx.get_argument::<BlockPosCoord>("pos");
                                                    let slot = get_string(ctx, "slot").to_string();
                                                    let item = ctx
                                                        .get_argument::<Identifier>("item")
                                                        .clone();
                                                    let count = get_integer(ctx, "count");
                                                    replace_block(
                                                        ctx.get_source(),
                                                        pos_c,
                                                        &slot,
                                                        ItemStack::new(item, count),
                                                    )
                                                },
                                            ),
                                        ),
                                    ),
                                ),
                            ),
                        ),
                    ),
            ),
    );
}

fn replace_entity(
    src: &CommandSourceStack,
    sel: &EntitySelector,
    slot: String,
    stack: ItemStack,
) -> Result<i32, lux_brigadier::exceptions::CommandSyntaxException> {
    let targets = sel.resolve_players(src);
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    for t in &targets {
        rt.replace_entity_slot(t.uuid, slot.clone(), stack.clone());
    }
    src.send_success(Component::literal(format!(
        "Replaced slot {slot} on {} target(s)",
        targets.len()
    )));
    Ok(targets.len() as i32)
}

fn replace_block(
    src: &CommandSourceStack,
    coord: BlockPosCoord,
    slot: &str,
    stack: ItemStack,
) -> Result<i32, lux_brigadier::exceptions::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let pos: BlockPos = coord.resolve(src.pos);
    let bare = slot.strip_prefix("container.").unwrap_or(slot);
    let Ok(slot_idx) = bare.parse::<usize>() else {
        src.send_failure(Component::literal(format!(
            "Invalid container slot: {slot}"
        )));
        return Ok(0);
    };
    let Some(mut model) = rt.chunks().get_block_entity_model(pos) else {
        src.send_failure(Component::literal("Target block is not a container"));
        return Ok(0);
    };
    let ok = match &mut model {
        BlockEntityDataModel::Chest { items, .. } if slot_idx < items.len() => {
            items[slot_idx] = stack;
            true
        }
        BlockEntityDataModel::Furnace { items, .. } if slot_idx < items.len() => {
            items[slot_idx] = stack;
            true
        }
        BlockEntityDataModel::Dispenser { items, .. } if slot_idx < items.len() => {
            items[slot_idx] = stack;
            true
        }
        _ => false,
    };
    if !ok {
        src.send_failure(Component::literal(format!("No slot {slot} on block")));
        return Ok(0);
    }
    let _ = Tag::End;
    rt.chunks().put_block_entity_model(&model);
    if let Ok(frame) = PreparedFrame::new(&BlockEntityData {
        pos,
        block_entity_type: model.registry_id(),
        tag: Trusted(model.to_anvil_nbt()),
    }) {
        rt.broadcast_chunk_frame(ChunkPos::new(pos.x >> 4, pos.z >> 4), frame);
    }
    src.send_success(Component::literal(format!(
        "Replaced slot container.{slot_idx} at {}, {}, {}",
        pos.x, pos.y, pos.z
    )));
    Ok(1)
}
