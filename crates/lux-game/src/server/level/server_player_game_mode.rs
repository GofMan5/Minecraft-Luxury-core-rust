//! port: net.minecraft.server.level.ServerPlayerGameMode @26.3
//!
//! Block breaking progression (`player_action`), block placement (`use_item_on`), direct block
//! interaction (doors, trapdoors, chests, furnaces, crafting tables, dispensers, signs), and
//! sequence confirmation (`BlockChangedAck`).

use lux_core::chat::Component;
use lux_core::{BlockPos, ChunkPos, GameType, ItemStack, Vec3};
use lux_protocol::codec::nbt::Trusted;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::play::{
    BlockChangedAck, BlockDestruction, BlockEntityData, BlockUpdate, InteractionHand, LevelEvent,
    OpenScreen, OpenSignEditor, PlayerAction, PlayerActionKind, SignTextSlot, UseItemOn,
};

use crate::runtime::chunk_store::ShardedChunkStore;
use crate::server::level::server_player::ServerPlayer;
use crate::world::inventory::container_menu::OpenMenuKind;
use crate::world::inventory::player_inventory::PlayerInventory;
use crate::world::item::enchantment::read_enchantments_from_stack;
use crate::world::item::item_props::hurt_item;
use crate::world::level::block::block_entities::BlockEntityDataModel;
use crate::world::level::block::drops::{
    compute_block_drops, destroy_progress, has_correct_tool_for_drops,
};
use crate::world::level::block::placement::{
    BlockScreenKind, InteractOutcome, compute_placement, interact_existing_block,
    should_pop_on_neighbor_change,
};
use crate::world::level::block_state_props::{
    block_behaviour, block_name, collision_shape, default_state_by_name, is_air,
};
use crate::world::level::lighting::threaded_level_light_engine::ChunkLightUpdate;
use crate::world::level::storage::loot::{LootLibrary, LootParams, LootRng};

#[derive(Debug, Default)]
pub struct ServerPlayerGameMode {
    pub is_destroying_block: bool,
    pub destroy_progress_start: i32,
    pub destroy_pos: BlockPos,
    pub game_ticks: i32,
    pub last_sent_state: i32,
    pub delayed_destroy_pos: Option<BlockPos>,
    pub delayed_tick_start: i32,
}

#[derive(Default)]
pub struct BlockActionEffects {
    /// Frames broadcast to all viewers tracking `(ChunkPos, PreparedFrame)`.
    pub chunk_broadcasts: Vec<(ChunkPos, PreparedFrame)>,
    /// Light updates produced across chunks/regions.
    pub light_updates: Vec<ChunkLightUpdate>,
    /// Item stacks dropped in world space `(pos, stack)` when broken or overflowing inventory.
    pub world_drops: Vec<(Vec3, ItemStack)>,
    /// World neighbor positions whose support block changed.
    pub neighbor_updates: Vec<(BlockPos, BlockPos)>,
    /// TNT positions ignited with flint & steel -> spawn `PrimedTnt`.
    pub spawn_tnt: Vec<BlockPos>,
    /// Blocks newly placed `(pos, new_state)` requiring `on_block_placed` hook.
    pub placed_blocks: Vec<(BlockPos, u16)>,
    /// Blocks toggled in place `(pos, new_state)` (lever, button, repeater, comparator, door, etc.).
    pub toggled_blocks: Vec<(BlockPos, u16)>,
    /// Blocks broken `(pos, old_state)` requiring neighbor/wire/fluid updates.
    pub broken_blocks: Vec<(BlockPos, u16)>,
    /// Connection ID of the player who initiated the action (for stats/advancements/exhaustion).
    pub actor_conn: Option<u64>,
}

impl BlockActionEffects {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.chunk_broadcasts.is_empty()
            && self.light_updates.is_empty()
            && self.world_drops.is_empty()
            && self.neighbor_updates.is_empty()
            && self.spawn_tnt.is_empty()
            && self.placed_blocks.is_empty()
            && self.toggled_blocks.is_empty()
            && self.broken_blocks.is_empty()
    }
}

impl ServerPlayerGameMode {
    pub fn tick(
        &mut self,
        sp: &mut ServerPlayer,
        chunks: &ShardedChunkStore,
    ) -> BlockActionEffects {
        let held = sp.player.held_item();
        self.tick_state(
            sp.entity_id(),
            held,
            sp.player.living.entity.on_ground,
            chunks,
        )
    }

    pub fn tick_state(
        &mut self,
        entity_id: i32,
        held: &ItemStack,
        on_ground: bool,
        chunks: &ShardedChunkStore,
    ) -> BlockActionEffects {
        let mut eff = BlockActionEffects::default();
        self.game_ticks = self.game_ticks.wrapping_add(1);
        if self.is_destroying_block {
            let state = chunks.get_block_state_at(self.destroy_pos);
            if is_air(state) {
                self.is_destroying_block = false;
            } else {
                let delta = destroy_progress(state, held, on_ground, false);
                let elapsed = (self.game_ticks - self.destroy_progress_start + 1).max(1) as f32;
                let total = delta * elapsed;
                let stage = if total >= 1.0 {
                    9
                } else {
                    (total * 10.0) as i32
                };
                if stage != self.last_sent_state {
                    self.last_sent_state = stage;
                    if let Ok(f) = PreparedFrame::new(&BlockDestruction {
                        id: entity_id,
                        pos: self.destroy_pos,
                        progress: stage.clamp(0, 9) as u8,
                    }) {
                        let cp = ChunkPos::new(self.destroy_pos.x >> 4, self.destroy_pos.z >> 4);
                        eff.chunk_broadcasts.push((cp, f));
                    }
                }
            }
        }
        eff
    }

    pub fn handle_player_action(
        &mut self,
        sp: &mut ServerPlayer,
        pkt: &PlayerAction,
        chunks: &ShardedChunkStore,
    ) -> BlockActionEffects {
        self.handle_player_action_with_loot(sp, pkt, chunks, None, None, 0)
    }

    pub fn handle_player_action_with_loot(
        &mut self,
        sp: &mut ServerPlayer,
        pkt: &PlayerAction,
        chunks: &ShardedChunkStore,
        loot: Option<&LootLibrary>,
        enchant_ids: Option<&std::sync::Arc<indexmap::IndexMap<String, i32>>>,
        world_seed: i64,
    ) -> BlockActionEffects {
        let mut eff = BlockActionEffects {
            actor_conn: Some(sp.conn.id()),
            ..Default::default()
        };
        let pos = pkt.pos;

        match pkt.action {
            PlayerActionKind::StartDestroyBlock => {
                if !within_reach(sp.position(), pos) {
                    return eff;
                }
                if sp.game_mode == GameType::Spectator || sp.game_mode == GameType::Adventure {
                    send_block_ack(sp, pkt.sequence);
                    return eff;
                }
                let state = chunks.get_block_state_at(pos);
                let beh = block_behaviour(state);
                if beh.hardness < 0.0 && sp.game_mode != GameType::Creative {
                    send_block_ack(sp, pkt.sequence);
                    return eff;
                }
                if sp.game_mode == GameType::Creative
                    || destroy_progress(
                        state,
                        sp.player.held_item(),
                        sp.player.living.entity.on_ground,
                        false,
                    ) >= 1.0
                {
                    self.destroy_block_internal(
                        sp,
                        pos,
                        chunks,
                        loot,
                        enchant_ids,
                        world_seed,
                        &mut eff,
                    );
                    send_block_ack(sp, pkt.sequence);
                } else {
                    if self.is_destroying_block {
                        send_clear_destruction(sp.entity_id(), self.destroy_pos, &mut eff);
                    }
                    self.is_destroying_block = true;
                    self.destroy_pos = pos;
                    self.destroy_progress_start = self.game_ticks;
                    self.last_sent_state = 0;
                    send_block_ack(sp, pkt.sequence);
                }
            }
            PlayerActionKind::AbortDestroyBlock => {
                if self.is_destroying_block && self.destroy_pos == pos {
                    self.is_destroying_block = false;
                    send_clear_destruction(sp.entity_id(), pos, &mut eff);
                }
                send_block_ack(sp, pkt.sequence);
            }
            PlayerActionKind::StopDestroyBlock => {
                if self.is_destroying_block && self.destroy_pos == pos {
                    self.is_destroying_block = false;
                    send_clear_destruction(sp.entity_id(), pos, &mut eff);
                    let state = chunks.get_block_state_at(pos);
                    let held = sp.player.held_item().clone();
                    let delta =
                        destroy_progress(state, &held, sp.player.living.entity.on_ground, false);
                    let elapsed = (self.game_ticks - self.destroy_progress_start + 1).max(1) as f32;
                    if delta * elapsed >= 0.7 {
                        self.destroy_block_internal(
                            sp,
                            pos,
                            chunks,
                            loot,
                            enchant_ids,
                            world_seed,
                            &mut eff,
                        );
                    } else if let Ok(f) = PreparedFrame::new(&BlockUpdate {
                        pos,
                        block_state: i32::from(state),
                    }) {
                        sp.conn.send(f);
                    }
                }
                send_block_ack(sp, pkt.sequence);
            }
            PlayerActionKind::SwapItemWithOffhand => {
                let held = sp.player.inventory.get_selected().clone();
                let off = std::mem::replace(&mut sp.player.inventory.offhand, held);
                *sp.player.inventory.get_selected_mut() = off;
                sp.sync_inventory_slots(&[
                    PlayerInventory::inv_idx_to_window0(sp.player.inventory.selected_idx()),
                    45,
                ]);
            }
            PlayerActionKind::DropItem | PlayerActionKind::DropAllItems => {
                let cur = sp.player.inventory.get_selected_mut();
                if !cur.is_empty() {
                    let drop_count = if pkt.action == PlayerActionKind::DropAllItems {
                        cur.count()
                    } else {
                        1
                    };
                    let dropped = cur.split(drop_count);
                    if cur.is_empty() {
                        *cur = ItemStack::empty();
                    }
                    let drop_pos =
                        Vec3::new(sp.position().x, sp.position().y + 1.3, sp.position().z);
                    eff.world_drops.push((drop_pos, dropped));
                    sp.sync_inventory_slots(&[PlayerInventory::inv_idx_to_window0(
                        sp.player.inventory.selected_idx(),
                    )]);
                }
            }
            _ => {}
        }

        eff
    }

    pub fn handle_use_item_on(
        &mut self,
        sp: &mut ServerPlayer,
        pkt: &UseItemOn,
        chunks: &ShardedChunkStore,
    ) -> BlockActionEffects {
        let mut eff = BlockActionEffects {
            actor_conn: Some(sp.conn.id()),
            ..Default::default()
        };
        let pos = pkt.hit_result.pos;
        if !within_reach(sp.position(), pos) {
            send_block_ack(sp, pkt.sequence);
            return eff;
        }
        if sp.game_mode == GameType::Spectator {
            send_block_ack(sp, pkt.sequence);
            return eff;
        }

        let target_state = chunks.get_block_state_at(pos);
        let held = sp.player.inventory.get_hand(pkt.hand).clone();
        let sneaking = sp.player.living.entity.is_shift_key_down();

        // Ignite TNT block with flint_and_steel
        if crate::world::level::block_state_props::block_name(target_state) == "minecraft:tnt"
            && (held.id.to_string() == "minecraft:flint_and_steel"
                || held.id.to_string() == "minecraft:fire_charge")
        {
            let (_, _, _, lus) = chunks.apply_block_transaction(pos, 0);
            eff.light_updates.extend(lus);
            push_block_update(pos, 0, &mut eff);
            eff.spawn_tnt.push(pos);
            if sp.game_mode != GameType::Creative {
                let mut h = held;
                hurt_item(&mut h, 1);
                sp.player.inventory.set_hand(pkt.hand, h);
                let slot = hand_to_window0(sp, pkt.hand);
                sp.sync_inventory_slots(&[slot]);
            }
            send_block_ack(sp, pkt.sequence);
            return eff;
        }

        // 1. Direct block interaction (`!sneaking`)
        if !sneaking {
            match interact_existing_block(pos, target_state, &held) {
                InteractOutcome::ToggleState { new_state, .. } => {
                    let (_, _, _, lus) = chunks.apply_block_transaction(pos, new_state);
                    eff.light_updates.extend(lus);
                    push_block_update(pos, new_state, &mut eff);
                    eff.toggled_blocks.push((pos, new_state));
                    send_block_ack(sp, pkt.sequence);
                    return eff;
                }
                InteractOutcome::SetLevelCauldron(new_st) => {
                    let (_, _, _, lus) = chunks.apply_block_transaction(pos, new_st);
                    eff.light_updates.extend(lus);
                    push_block_update(pos, new_st, &mut eff);
                    if sp.game_mode != GameType::Creative {
                        sp.player.inventory.set_hand(
                            pkt.hand,
                            ItemStack::new(lux_core::Identifier::vanilla("bucket"), 1),
                        );
                        let slot = hand_to_window0(sp, pkt.hand);
                        sp.sync_inventory_slots(&[slot]);
                    }
                    send_block_ack(sp, pkt.sequence);
                    return eff;
                }
                InteractOutcome::OpenSign { pos } => {
                    if let Ok(f) = PreparedFrame::new(&OpenSignEditor {
                        pos,
                        slot: SignTextSlot::Front,
                    }) {
                        sp.conn.send(f);
                    }
                    send_block_ack(sp, pkt.sequence);
                    return eff;
                }
                InteractOutcome::OpenScreen { kind, pos } => {
                    let menu = match kind {
                        BlockScreenKind::Crafting => Some(OpenMenuKind::CraftingTable {
                            pos,
                            craft: std::array::from_fn(|_| ItemStack::empty()),
                            result: ItemStack::empty(),
                        }),
                        BlockScreenKind::Chest { .. } => {
                            let items = match chunks.get_block_entity_model(pos) {
                                Some(BlockEntityDataModel::Chest { items, .. }) => items,
                                _ => {
                                    let model = BlockEntityDataModel::Chest {
                                        pos,
                                        trapped: false,
                                        items: std::array::from_fn(|_| ItemStack::empty()),
                                    };
                                    chunks.put_block_entity_model(&model);
                                    std::array::from_fn(|_| ItemStack::empty())
                                }
                            };
                            Some(OpenMenuKind::Chest { pos, items })
                        }
                        BlockScreenKind::Furnace
                        | BlockScreenKind::BlastFurnace
                        | BlockScreenKind::Smoker => {
                            let model = match chunks.get_block_entity_model(pos) {
                                Some(m @ BlockEntityDataModel::Furnace { .. }) => m,
                                _ => {
                                    let variant = match kind {
                                        BlockScreenKind::BlastFurnace => {
                                            crate::world::level::block::block_entities::FurnaceVariant::BlastFurnace
                                        }
                                        BlockScreenKind::Smoker => {
                                            crate::world::level::block::block_entities::FurnaceVariant::Smoker
                                        }
                                        _ => {
                                            crate::world::level::block::block_entities::FurnaceVariant::Furnace
                                        }
                                    };
                                    let m = BlockEntityDataModel::Furnace {
                                        pos,
                                        variant,
                                        items: std::array::from_fn(|_| ItemStack::empty()),
                                        lit_time_remaining: 0,
                                        lit_total_time: 0,
                                        cooking_time_spent: 0,
                                        cooking_total_time: 200,
                                    };
                                    chunks.put_block_entity_model(&m);
                                    m
                                }
                            };
                            if let BlockEntityDataModel::Furnace { variant, items, .. } = model {
                                Some(OpenMenuKind::Furnace {
                                    pos,
                                    variant,
                                    items,
                                })
                            } else {
                                None
                            }
                        }
                        BlockScreenKind::Dispenser => {
                            let items = match chunks.get_block_entity_model(pos) {
                                Some(BlockEntityDataModel::Dispenser { items, .. }) => items,
                                _ => std::array::from_fn(|_| ItemStack::empty()),
                            };
                            Some(OpenMenuKind::Dispenser { pos, items })
                        }
                        BlockScreenKind::EnchantingTable => Some(OpenMenuKind::EnchantingTable {
                            pos,
                            items: std::array::from_fn(|_| ItemStack::empty()),
                            offer_costs: [0; 3],
                            hint_ench: [-1; 3],
                            hint_lvl: [-1; 3],
                            cluenumber_seed: (sp.enchantment_seed & 0x7FFF_FFFF) as i32,
                        }),
                        BlockScreenKind::Anvil => Some(OpenMenuKind::Anvil {
                            pos,
                            items: std::array::from_fn(|_| ItemStack::empty()),
                            rename_text: String::new(),
                            repair_cost: 0,
                        }),
                        BlockScreenKind::BrewingStand => {
                            let model = match chunks.get_block_entity_model(pos) {
                                Some(m @ BlockEntityDataModel::BrewingStand { .. }) => m,
                                _ => {
                                    let m = BlockEntityDataModel::BrewingStand {
                                        pos,
                                        items: std::array::from_fn(|_| ItemStack::empty()),
                                        brew_time: 0,
                                        fuel: 0,
                                    };
                                    chunks.put_block_entity_model(&m);
                                    m
                                }
                            };
                            if let BlockEntityDataModel::BrewingStand { items, .. } = model {
                                Some(OpenMenuKind::BrewingStand { pos, items })
                            } else {
                                None
                            }
                        }
                        BlockScreenKind::Hopper => {
                            let model = match chunks.get_block_entity_model(pos) {
                                Some(m @ BlockEntityDataModel::Hopper { .. }) => m,
                                _ => {
                                    let m =
                                        BlockEntityDataModel::default_for_block(target_state, pos)
                                            .unwrap_or_else(|| BlockEntityDataModel::Hopper {
                                                pos,
                                                facing: lux_core::Direction::Down,
                                                items: std::array::from_fn(|_| ItemStack::empty()),
                                                transfer_cooldown: 0,
                                            });
                                    chunks.put_block_entity_model(&m);
                                    m
                                }
                            };
                            if let BlockEntityDataModel::Hopper { items, .. } = model {
                                Some(OpenMenuKind::Hopper { pos, items })
                            } else {
                                None
                            }
                        }
                        BlockScreenKind::Stonecutter => Some(OpenMenuKind::Stonecutter {
                            pos,
                            items: std::array::from_fn(|_| ItemStack::empty()),
                            selected_recipe: -1,
                        }),
                        BlockScreenKind::SmithingTable => Some(OpenMenuKind::SmithingTable {
                            pos,
                            items: std::array::from_fn(|_| ItemStack::empty()),
                        }),
                    };
                    if let Some(m) = menu {
                        let (cid, menu_id, title) = sp.containers.open_block_menu(m);
                        if let Ok(f) = PreparedFrame::new(&OpenScreen {
                            container_id: cid,
                            menu_type: menu_id,
                            title: Component::literal(title),
                        }) {
                            sp.conn.send(f);
                        }
                        sp.containers
                            .send_full_state(&sp.player.inventory, &sp.conn);
                        sp.containers.sync_menu_data(chunks, &sp.conn);
                    }
                    send_block_ack(sp, pkt.sequence);
                    return eff;
                }
                InteractOutcome::Pass => {}
            }
        }

        // 2. Block placement from held item
        if sp.game_mode == GameType::Adventure {
            send_block_ack(sp, pkt.sequence);
            return eff;
        }
        if let Some((place_pos, new_state)) = compute_placement(
            &held,
            pos,
            pkt.hit_result.direction,
            pkt.hit_result.click_y,
            sp.player.living.entity.y_rot,
            sp.player.living.entity.x_rot,
            &|p| chunks.get_block_state_at(p),
        ) {
            let p_aabb = sp.player.living.entity.bounding_box();
            if collision_shape(new_state).intersects(place_pos, &p_aabb) {
                let existing = chunks.get_block_state_at(place_pos);
                if let Ok(f) = PreparedFrame::new(&BlockUpdate {
                    pos: place_pos,
                    block_state: i32::from(existing),
                }) {
                    sp.conn.send(f);
                }
                send_block_ack(sp, pkt.sequence);
                return eff;
            }

            let (_, _, added_be, lus) = chunks.apply_block_transaction(place_pos, new_state);
            eff.light_updates.extend(lus);
            push_block_update(place_pos, new_state, &mut eff);
            if let Some(model) = added_be {
                let cp = ChunkPos::new(place_pos.x >> 4, place_pos.z >> 4);
                if let Ok(f) = PreparedFrame::new(&BlockEntityData {
                    pos: place_pos,
                    block_entity_type: model.registry_id(),
                    tag: Trusted(model.to_anvil_nbt()),
                }) {
                    eff.chunk_broadcasts.push((cp, f));
                }
            }
            eff.placed_blocks.push((place_pos, new_state));
            for face_nb in lux_core::Direction::VALUES {
                let nb = place_pos.relative(face_nb);
                eff.neighbor_updates.push((nb, place_pos));
            }
            if sp.game_mode != GameType::Creative {
                let is_water_bucket = held.id == lux_core::Identifier::vanilla("water_bucket")
                    || held.id == lux_core::Identifier::vanilla("lava_bucket");
                if is_water_bucket {
                    sp.player.inventory.set_hand(
                        pkt.hand,
                        ItemStack::new(lux_core::Identifier::vanilla("bucket"), 1),
                    );
                } else {
                    let mut updated = held;
                    updated.shrink(1);
                    sp.player.inventory.set_hand(
                        pkt.hand,
                        if updated.is_empty() {
                            ItemStack::empty()
                        } else {
                            updated
                        },
                    );
                }
                let slot = hand_to_window0(sp, pkt.hand);
                sp.sync_inventory_slots(&[slot]);
            }
        }

        send_block_ack(sp, pkt.sequence);
        eff
    }

    #[allow(clippy::too_many_arguments)]
    pub fn destroy_block_internal(
        &self,
        sp: &mut ServerPlayer,
        pos: BlockPos,
        chunks: &ShardedChunkStore,
        loot: Option<&LootLibrary>,
        enchant_ids: Option<&std::sync::Arc<indexmap::IndexMap<String, i32>>>,
        world_seed: i64,
        eff: &mut BlockActionEffects,
    ) {
        let air = default_state_by_name("minecraft:air").unwrap_or(0);
        let (old_state, removed_be, _, lus) = chunks.apply_block_transaction(pos, air);
        if is_air(old_state) {
            return;
        }
        eff.light_updates.extend(lus);
        push_block_update(pos, air, eff);
        let cp = ChunkPos::new(pos.x >> 4, pos.z >> 4);
        if let Ok(f) = PreparedFrame::new(&LevelEvent {
            event_type: 2001,
            pos,
            data: i32::from(old_state),
            global_event: false,
        }) {
            eff.chunk_broadcasts.push((cp, f));
        }

        if let Some(model) = removed_be {
            for stack in model.drops() {
                eff.world_drops.push((
                    Vec3::new(
                        f64::from(pos.x) + 0.5,
                        f64::from(pos.y) + 0.5,
                        f64::from(pos.z) + 0.5,
                    ),
                    stack,
                ));
            }
        }

        if sp.game_mode != GameType::Creative {
            let held = sp.player.inventory.get_selected().clone();
            let bname = block_name(old_state);
            let bare = bname.strip_prefix("minecraft:").unwrap_or(bname);
            let table_id = format!("minecraft:blocks/{bare}");
            let drops = if let Some(lib) = loot
                && lib.get(&table_id).is_some()
            {
                if !has_correct_tool_for_drops(old_state, &held) {
                    Vec::new()
                } else {
                    let ench_map = enchant_ids
                        .map(std::sync::Arc::clone)
                        .unwrap_or_else(|| std::sync::Arc::new(indexmap::IndexMap::new()));
                    let enchs = read_enchantments_from_stack(&held);
                    let silk_id = ench_map.get("minecraft:silk_touch").copied();
                    let fort_id = ench_map.get("minecraft:fortune").copied();
                    let silk_touch_level = silk_id
                        .and_then(|id| enchs.iter().find(|(e, _)| *e == id).map(|(_, l)| *l))
                        .unwrap_or(0);
                    let fortune_level = fort_id
                        .and_then(|id| enchs.iter().find(|(e, _)| *e == id).map(|(_, l)| *l))
                        .unwrap_or(0);
                    let params = LootParams {
                        tool: held.clone(),
                        block_state: Some(old_state),
                        explosion_radius: None,
                        killed_by_player: false,
                        luck: 0.0,
                        silk_touch_level,
                        fortune_level,
                        looting_level: 0,
                        enchantment_ids: ench_map,
                    };
                    let mut rng = LootRng::seeded(world_seed, pos, self.game_ticks as u64);
                    lib.roll_table(&table_id, &params, &mut rng)
                }
            } else {
                compute_block_drops(old_state, &held, false)
            };
            for d in drops {
                eff.world_drops.push((
                    Vec3::new(
                        f64::from(pos.x) + 0.5,
                        f64::from(pos.y) + 0.5,
                        f64::from(pos.z) + 0.5,
                    ),
                    d,
                ));
            }
            if block_behaviour(old_state).hardness > 0.0 {
                let held_mut = sp.player.inventory.get_selected_mut();
                hurt_item(held_mut, 1);
                let wslot = PlayerInventory::inv_idx_to_window0(sp.player.inventory.selected_idx());
                sp.sync_inventory_slots(&[wslot]);
            }
        }

        eff.broken_blocks.push((pos, old_state));
        for dir in lux_core::Direction::VALUES {
            let nb = pos.relative(dir);
            eff.neighbor_updates.push((nb, pos));
        }
    }

    pub fn handle_neighbor_change(
        pos: BlockPos,
        chunks: &ShardedChunkStore,
        eff: &mut BlockActionEffects,
    ) {
        let st = chunks.get_block_state_at(pos);
        if should_pop_on_neighbor_change(pos, st, &|p| chunks.get_block_state_at(p)) {
            let air = default_state_by_name("minecraft:air").unwrap_or(0);
            let (old, removed_be, _, lus) = chunks.apply_block_transaction(pos, air);
            if !is_air(old) {
                eff.light_updates.extend(lus);
                push_block_update(pos, air, eff);
                for d in compute_block_drops(old, &ItemStack::empty(), false) {
                    eff.world_drops.push((
                        Vec3::new(
                            f64::from(pos.x) + 0.5,
                            f64::from(pos.y) + 0.5,
                            f64::from(pos.z) + 0.5,
                        ),
                        d,
                    ));
                }
                if let Some(m) = removed_be {
                    for d in m.drops() {
                        eff.world_drops.push((
                            Vec3::new(
                                f64::from(pos.x) + 0.5,
                                f64::from(pos.y) + 0.5,
                                f64::from(pos.z) + 0.5,
                            ),
                            d,
                        ));
                    }
                }
                for dir in lux_core::Direction::VALUES {
                    eff.neighbor_updates.push((pos.relative(dir), pos));
                }
            }
        }
    }
}

pub fn within_reach(player_pos: Vec3, block_pos: BlockPos) -> bool {
    let dx = player_pos.x - (f64::from(block_pos.x) + 0.5);
    let dy = (player_pos.y + 1.5) - (f64::from(block_pos.y) + 0.5);
    let dz = player_pos.z - (f64::from(block_pos.z) + 0.5);
    dx * dx + dy * dy + dz * dz <= 36.0
}

fn hand_to_window0(sp: &ServerPlayer, hand: InteractionHand) -> usize {
    match hand {
        InteractionHand::MainHand => {
            PlayerInventory::inv_idx_to_window0(sp.player.inventory.selected_idx())
        }
        InteractionHand::OffHand => 45,
    }
}

pub fn send_block_ack(sp: &ServerPlayer, sequence: i32) {
    if let Ok(f) = PreparedFrame::new(&BlockChangedAck { sequence }) {
        sp.conn.send(f);
    }
}

pub fn push_block_update(pos: BlockPos, state: u16, eff: &mut BlockActionEffects) {
    if let Ok(f) = PreparedFrame::new(&BlockUpdate {
        pos,
        block_state: i32::from(state),
    }) {
        eff.chunk_broadcasts
            .push((ChunkPos::new(pos.x >> 4, pos.z >> 4), f));
    }
}

fn send_clear_destruction(breaker_id: i32, pos: BlockPos, eff: &mut BlockActionEffects) {
    if let Ok(f) = PreparedFrame::new(&BlockDestruction {
        id: breaker_id,
        pos,
        progress: 255,
    }) {
        eff.chunk_broadcasts
            .push((ChunkPos::new(pos.x >> 4, pos.z >> 4), f));
    }
}
