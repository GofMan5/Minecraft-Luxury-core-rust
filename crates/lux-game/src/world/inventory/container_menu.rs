//! port: net.minecraft.world.inventory.AbstractContainerMenu @26.3
//!
//! Complete server-side container menu model (`InventoryMenu`, `CraftingMenu`, `ChestMenu`,
//! `FurnaceMenu`, `DispenserMenu`, `EnchantmentMenu`, `AnvilMenu`, `BrewingStandMenu`,
//! `StonecutterMenu`, `SmithingMenu`, `MerchantMenu`) with Mojang `doClick` (all 7
//! `ContainerInput` modes), `HashedStack` delta validation, and multi-core
//! `ShardedChunkStore` block-entity sync.

use indexmap::IndexMap;
use lux_core::{BlockPos, GameType, Identifier, ItemStack};
use lux_data::builtin_registries::MENU;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::play::{
    ContainerClick, ContainerSetContent, ContainerSetData, ContainerSetSlot, MerchantOffers,
};
use lux_protocol::types::ContainerInput;

use crate::runtime::chunk_store::ShardedChunkStore;
use crate::server::network::connection::ConnRef;
use crate::world::inventory::player_inventory::PlayerInventory;
use crate::world::item::alchemy::{is_brewing_ingredient, is_potion_item};
use crate::world::item::crafting::RecipeBook;
use crate::world::item::enchantment::{
    apply_enchantments_to_stack, compute_anvil_output, enchantment_slot_costs,
    select_enchantments_for_item,
};
use crate::world::item::item_props::max_stack_size;
use crate::world::item::trading::MerchantOffer;
use crate::world::level::block::block_entities::{BlockEntityDataModel, FurnaceVariant};
use crate::world::level::block_state_props::block_name;

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum OpenMenuKind {
    CraftingTable {
        pos: BlockPos,
        craft: [ItemStack; 9],
        result: ItemStack,
    },
    Chest {
        pos: BlockPos,
        items: [ItemStack; 27],
    },
    Furnace {
        pos: BlockPos,
        variant: FurnaceVariant,
        items: [ItemStack; 3],
    },
    Dispenser {
        pos: BlockPos,
        items: [ItemStack; 9],
    },
    EnchantingTable {
        pos: BlockPos,
        items: [ItemStack; 2],
        offer_costs: [i32; 3],
        hint_ench: [i32; 3],
        hint_lvl: [i32; 3],
        cluenumber_seed: i32,
    },
    Anvil {
        pos: BlockPos,
        items: [ItemStack; 3],
        rename_text: String,
        repair_cost: i32,
    },
    BrewingStand {
        pos: BlockPos,
        items: [ItemStack; 5],
    },
    Hopper {
        pos: BlockPos,
        items: [ItemStack; 5],
    },
    Stonecutter {
        pos: BlockPos,
        items: [ItemStack; 2],
        selected_recipe: i32,
    },
    SmithingTable {
        pos: BlockPos,
        items: [ItemStack; 4],
    },
    Merchant {
        villager_id: Option<i32>,
        profession: String,
        level: i32,
        xp: i32,
        offers: Vec<MerchantOffer>,
        selected_trade: usize,
        items: [ItemStack; 3],
    },
}

pub struct MenuEvalContext<'a> {
    pub recipes: &'a RecipeBook,
    pub chunks: Option<&'a ShardedChunkStore>,
    pub enchant_seed: i64,
    pub enchant_ids: &'a IndexMap<String, i32>,
    pub trim_materials: &'a IndexMap<String, i32>,
    pub trim_patterns: &'a IndexMap<String, i32>,
}

#[derive(Debug, Clone, Default)]
pub struct MenuActionOutcome {
    pub drops: Vec<ItemStack>,
    pub crafted_items: Vec<ItemStack>,
    pub xp_level_cost: i32,
    pub traded_xp: i32,
}

#[derive(Debug, Clone, Default)]
pub struct QuickCraftState {
    pub status: i32,
    pub mode: i32,
    pub slots: Vec<i16>,
}

#[derive(Debug, Clone)]
pub struct ContainerState {
    pub container_id: i32,
    pub next_container_id: i32,
    pub state_id: i32,
    pub carried: ItemStack,
    pub craft_2x2: [ItemStack; 4],
    pub craft_2x2_result: ItemStack,
    pub open_menu: Option<OpenMenuKind>,
    pub quick_craft: QuickCraftState,
    pub last_sent_slots: Vec<ItemStack>,
    pub last_sent_carried: ItemStack,
}

impl Default for ContainerState {
    fn default() -> Self {
        Self::new()
    }
}

impl ContainerState {
    pub fn new() -> Self {
        Self {
            container_id: 0,
            next_container_id: 1,
            state_id: 1,
            carried: ItemStack::empty(),
            craft_2x2: std::array::from_fn(|_| ItemStack::empty()),
            craft_2x2_result: ItemStack::empty(),
            open_menu: None,
            quick_craft: QuickCraftState::default(),
            last_sent_slots: Vec::new(),
            last_sent_carried: ItemStack::empty(),
        }
    }

    pub fn next_window_id(&mut self) -> i32 {
        let id = self.next_container_id;
        self.next_container_id = if id >= 100 { 1 } else { id + 1 };
        id
    }

    pub fn open_block_menu(&mut self, menu: OpenMenuKind) -> (i32, i32, &'static str) {
        let cid = self.next_window_id();
        self.container_id = cid;
        self.quick_craft = QuickCraftState::default();
        let (menu_name, title) = match &menu {
            OpenMenuKind::CraftingTable { .. } => ("minecraft:crafting", "Crafting"),
            OpenMenuKind::Chest { .. } => ("minecraft:generic_9x3", "Chest"),
            OpenMenuKind::Furnace { variant, .. } => match variant {
                FurnaceVariant::Furnace => ("minecraft:furnace", "Furnace"),
                FurnaceVariant::BlastFurnace => ("minecraft:blast_furnace", "Blast Furnace"),
                FurnaceVariant::Smoker => ("minecraft:smoker", "Smoker"),
            },
            OpenMenuKind::Dispenser { .. } => ("minecraft:generic_3x3", "Dispenser"),
            OpenMenuKind::EnchantingTable { .. } => ("minecraft:enchantment", "Enchant"),
            OpenMenuKind::Anvil { .. } => ("minecraft:anvil", "Repair & Name"),
            OpenMenuKind::BrewingStand { .. } => ("minecraft:brewing_stand", "Brewing Stand"),
            OpenMenuKind::Hopper { .. } => ("minecraft:hopper", "Item Hopper"),
            OpenMenuKind::Stonecutter { .. } => ("minecraft:stonecutter", "Stonecutter"),
            OpenMenuKind::SmithingTable { .. } => ("minecraft:smithing", "Upgrade Gear"),
            OpenMenuKind::Merchant { .. } => ("minecraft:merchant", "Villager"),
        };
        let menu_id = MENU.id(menu_name).unwrap_or(0);
        self.open_menu = Some(menu);
        (cid, menu_id, title)
    }

    pub fn close_to_inventory(&mut self, inv: &mut PlayerInventory) -> Vec<ItemStack> {
        let mut drops = Vec::new();
        let mut return_stack = |s: &mut ItemStack| {
            if !s.is_empty() {
                let mut st = std::mem::replace(s, ItemStack::empty());
                inv.add(&mut st);
                if !st.is_empty() {
                    drops.push(st);
                }
            }
        };
        if let Some(menu) = self.open_menu.take() {
            match menu {
                OpenMenuKind::CraftingTable { mut craft, .. } => {
                    for s in &mut craft {
                        return_stack(s);
                    }
                }
                OpenMenuKind::EnchantingTable { mut items, .. } => {
                    for s in &mut items {
                        return_stack(s);
                    }
                }
                OpenMenuKind::Anvil { mut items, .. } => {
                    for s in &mut items[0..2] {
                        return_stack(s);
                    }
                }
                OpenMenuKind::Stonecutter { mut items, .. } => {
                    return_stack(&mut items[0]);
                }
                OpenMenuKind::SmithingTable { mut items, .. } => {
                    for s in &mut items[0..3] {
                        return_stack(s);
                    }
                }
                OpenMenuKind::Merchant { mut items, .. } => {
                    for s in &mut items[0..2] {
                        return_stack(s);
                    }
                }
                OpenMenuKind::Chest { .. }
                | OpenMenuKind::Furnace { .. }
                | OpenMenuKind::Dispenser { .. }
                | OpenMenuKind::BrewingStand { .. }
                | OpenMenuKind::Hopper { .. } => {}
            }
        }
        if !self.carried.is_empty() {
            let mut st = std::mem::replace(&mut self.carried, ItemStack::empty());
            inv.add(&mut st);
            if !st.is_empty() {
                drops.push(st);
            }
        }
        self.container_id = 0;
        self.quick_craft = QuickCraftState::default();
        if self.last_sent_slots.iter().all(ItemStack::is_empty) {
            self.last_sent_slots = Vec::new();
        }
        drops
    }

    pub fn slot_count(&self) -> usize {
        match &self.open_menu {
            None => 46,
            Some(OpenMenuKind::CraftingTable { .. }) => 46, // 0 result, 1..=9 craft, 10..46 player
            Some(OpenMenuKind::Chest { .. }) => 63,         // 0..27 chest, 27..63 player
            Some(OpenMenuKind::Furnace { .. }) => 39,       // 0..3 furnace, 3..39 player
            Some(OpenMenuKind::Dispenser { .. }) => 45,     // 0..9 dispenser, 9..45 player
            Some(OpenMenuKind::EnchantingTable { .. }) => 38, // 0 item, 1 lapis, 2..38 player
            Some(OpenMenuKind::Anvil { .. }) => 39,         // 0..3 anvil, 3..39 player
            Some(OpenMenuKind::BrewingStand { .. }) => 41,  // 0..5 brewing, 5..41 player
            Some(OpenMenuKind::Hopper { .. }) => 41,        // 0..5 hopper, 5..41 player
            Some(OpenMenuKind::Stonecutter { .. }) => 38,   // 0 input, 1 result, 2..38 player
            Some(OpenMenuKind::SmithingTable { .. }) => 40, // 0..4 smithing, 4..40 player
            Some(OpenMenuKind::Merchant { .. }) => 39,      // 0..3 merchant, 3..39 player
        }
    }

    fn read_player_tail(inv: &PlayerInventory, slot: usize, start: usize) -> ItemStack {
        if slot >= start && slot < start + 36 {
            let rel = slot - start;
            let inv_idx = if rel < 27 { rel + 9 } else { rel - 27 };
            inv.get_inv_slot(inv_idx).clone()
        } else {
            ItemStack::empty()
        }
    }

    fn write_player_tail(inv: &mut PlayerInventory, slot: usize, start: usize, stack: ItemStack) {
        if slot >= start && slot < start + 36 {
            let rel = slot - start;
            let inv_idx = if rel < 27 { rel + 9 } else { rel - 27 };
            inv.set_inv_slot(inv_idx, stack);
        }
    }

    pub fn get_slot(&self, inv: &PlayerInventory, slot: usize) -> ItemStack {
        match &self.open_menu {
            None => match slot {
                0 => self.craft_2x2_result.clone(),
                1..=4 => self.craft_2x2[slot - 1].clone(),
                5..=45 => PlayerInventory::window0_to_inv_slot(slot)
                    .map_or_else(ItemStack::empty, |i| inv.get_inv_slot(i).clone()),
                _ => ItemStack::empty(),
            },
            Some(OpenMenuKind::CraftingTable { craft, result, .. }) => match slot {
                0 => result.clone(),
                1..=9 => craft[slot - 1].clone(),
                _ => Self::read_player_tail(inv, slot, 10),
            },
            Some(OpenMenuKind::Chest { items, .. }) => {
                if slot < 27 {
                    items[slot].clone()
                } else {
                    Self::read_player_tail(inv, slot, 27)
                }
            }
            Some(OpenMenuKind::Furnace { items, .. }) => {
                if slot < 3 {
                    items[slot].clone()
                } else {
                    Self::read_player_tail(inv, slot, 3)
                }
            }
            Some(OpenMenuKind::Dispenser { items, .. }) => {
                if slot < 9 {
                    items[slot].clone()
                } else {
                    Self::read_player_tail(inv, slot, 9)
                }
            }
            Some(OpenMenuKind::EnchantingTable { items, .. }) => {
                if slot < 2 {
                    items[slot].clone()
                } else {
                    Self::read_player_tail(inv, slot, 2)
                }
            }
            Some(OpenMenuKind::Anvil { items, .. }) => {
                if slot < 3 {
                    items[slot].clone()
                } else {
                    Self::read_player_tail(inv, slot, 3)
                }
            }
            Some(OpenMenuKind::BrewingStand { items, .. }) => {
                if slot < 5 {
                    items[slot].clone()
                } else {
                    Self::read_player_tail(inv, slot, 5)
                }
            }
            Some(OpenMenuKind::Hopper { items, .. }) => {
                if slot < 5 {
                    items[slot].clone()
                } else {
                    Self::read_player_tail(inv, slot, 5)
                }
            }
            Some(OpenMenuKind::Stonecutter { items, .. }) => {
                if slot < 2 {
                    items[slot].clone()
                } else {
                    Self::read_player_tail(inv, slot, 2)
                }
            }
            Some(OpenMenuKind::SmithingTable { items, .. }) => {
                if slot < 4 {
                    items[slot].clone()
                } else {
                    Self::read_player_tail(inv, slot, 4)
                }
            }
            Some(OpenMenuKind::Merchant { items, .. }) => {
                if slot < 3 {
                    items[slot].clone()
                } else {
                    Self::read_player_tail(inv, slot, 3)
                }
            }
        }
    }

    pub fn set_slot(&mut self, inv: &mut PlayerInventory, slot: usize, stack: ItemStack) {
        match &mut self.open_menu {
            None => match slot {
                0 => self.craft_2x2_result = stack,
                1..=4 => self.craft_2x2[slot - 1] = stack,
                5..=45 => {
                    if let Some(idx) = PlayerInventory::window0_to_inv_slot(slot) {
                        inv.set_inv_slot(idx, stack);
                    }
                }
                _ => {}
            },
            Some(OpenMenuKind::CraftingTable { craft, result, .. }) => match slot {
                0 => *result = stack,
                1..=9 => craft[slot - 1] = stack,
                _ => Self::write_player_tail(inv, slot, 10, stack),
            },
            Some(OpenMenuKind::Chest { items, .. }) => {
                if slot < 27 {
                    items[slot] = stack;
                } else {
                    Self::write_player_tail(inv, slot, 27, stack);
                }
            }
            Some(OpenMenuKind::Furnace { items, .. }) => {
                if slot < 3 {
                    items[slot] = stack;
                } else {
                    Self::write_player_tail(inv, slot, 3, stack);
                }
            }
            Some(OpenMenuKind::Dispenser { items, .. }) => {
                if slot < 9 {
                    items[slot] = stack;
                } else {
                    Self::write_player_tail(inv, slot, 9, stack);
                }
            }
            Some(OpenMenuKind::EnchantingTable { items, .. }) => {
                if slot < 2 {
                    items[slot] = stack;
                } else {
                    Self::write_player_tail(inv, slot, 2, stack);
                }
            }
            Some(OpenMenuKind::Anvil { items, .. }) => {
                if slot < 3 {
                    items[slot] = stack;
                } else {
                    Self::write_player_tail(inv, slot, 3, stack);
                }
            }
            Some(OpenMenuKind::BrewingStand { items, .. }) => {
                if slot < 5 {
                    items[slot] = stack;
                } else {
                    Self::write_player_tail(inv, slot, 5, stack);
                }
            }
            Some(OpenMenuKind::Hopper { items, .. }) => {
                if slot < 5 {
                    items[slot] = stack;
                } else {
                    Self::write_player_tail(inv, slot, 5, stack);
                }
            }
            Some(OpenMenuKind::Stonecutter { items, .. }) => {
                if slot < 2 {
                    items[slot] = stack;
                } else {
                    Self::write_player_tail(inv, slot, 2, stack);
                }
            }
            Some(OpenMenuKind::SmithingTable { items, .. }) => {
                if slot < 4 {
                    items[slot] = stack;
                } else {
                    Self::write_player_tail(inv, slot, 4, stack);
                }
            }
            Some(OpenMenuKind::Merchant { items, .. }) => {
                if slot < 3 {
                    items[slot] = stack;
                } else {
                    Self::write_player_tail(inv, slot, 3, stack);
                }
            }
        }
    }

    pub fn snapshot_slots(&self, inv: &PlayerInventory) -> Vec<ItemStack> {
        let count = self.slot_count();
        (0..count).map(|i| self.get_slot(inv, i)).collect()
    }

    pub fn recompute_crafting_result(&mut self, recipes: &RecipeBook) {
        let empty = IndexMap::new();
        let ctx = MenuEvalContext {
            recipes,
            chunks: None,
            enchant_seed: 0,
            enchant_ids: &empty,
            trim_materials: &empty,
            trim_patterns: &empty,
        };
        self.recompute_menu_outputs(&ctx);
    }

    pub fn recompute_menu_outputs(&mut self, ctx: &MenuEvalContext<'_>) {
        match &mut self.open_menu {
            None => {
                self.craft_2x2_result = ctx
                    .recipes
                    .match_crafting(&self.craft_2x2, 2, 2)
                    .unwrap_or_else(ItemStack::empty);
            }
            Some(OpenMenuKind::CraftingTable { craft, result, .. }) => {
                *result = ctx
                    .recipes
                    .match_crafting(craft, 3, 3)
                    .unwrap_or_else(ItemStack::empty);
            }
            Some(OpenMenuKind::EnchantingTable {
                pos,
                items,
                offer_costs,
                hint_ench,
                hint_lvl,
                cluenumber_seed,
            }) => {
                *cluenumber_seed = (ctx.enchant_seed & 0x7FFF_FFFF) as i32;
                if items[0].is_empty() {
                    *offer_costs = [0; 3];
                    *hint_ench = [-1; 3];
                    *hint_lvl = [-1; 3];
                } else {
                    let shelves = ctx.chunks.map_or(0, |c| count_bookshelves(c, *pos));
                    let costs = enchantment_slot_costs(ctx.enchant_seed, &items[0], shelves);
                    *offer_costs = costs;
                    for i in 0..3 {
                        if costs[i] <= 0 {
                            hint_ench[i] = -1;
                            hint_lvl[i] = -1;
                        } else {
                            let enchs = select_enchantments_for_item(
                                ctx.enchant_seed.wrapping_add(i as i64),
                                &items[0],
                                costs[i],
                                false,
                                ctx.enchant_ids,
                            );
                            if let Some(&(eid, lvl)) = enchs.first() {
                                hint_ench[i] = eid;
                                hint_lvl[i] = lvl;
                            } else {
                                hint_ench[i] = -1;
                                hint_lvl[i] = -1;
                            }
                        }
                    }
                }
            }
            Some(OpenMenuKind::Anvil {
                items,
                rename_text,
                repair_cost,
                ..
            }) => {
                let ren = if rename_text.is_empty() {
                    None
                } else {
                    Some(rename_text.as_str())
                };
                if let Some((out, cost)) = compute_anvil_output(&items[0], &items[1], ren) {
                    items[2] = out;
                    *repair_cost = cost;
                } else {
                    items[2] = ItemStack::empty();
                    *repair_cost = 0;
                }
            }
            Some(OpenMenuKind::Stonecutter {
                items,
                selected_recipe,
                ..
            }) => {
                let matches = ctx.recipes.match_stonecutting(&items[0]);
                if *selected_recipe >= 0
                    && let Some(r) = matches.get(*selected_recipe as usize)
                {
                    items[1] = r.result.clone();
                } else {
                    items[1] = ItemStack::empty();
                }
            }
            Some(OpenMenuKind::SmithingTable { items, .. }) => {
                items[3] = ctx
                    .recipes
                    .match_smithing(
                        &items[0],
                        &items[1],
                        &items[2],
                        ctx.trim_materials,
                        ctx.trim_patterns,
                    )
                    .unwrap_or_else(ItemStack::empty);
            }
            Some(OpenMenuKind::Merchant {
                offers,
                selected_trade,
                items,
                ..
            }) => {
                if let Some(offer) = offers.get(*selected_trade)
                    && offer.satisfied_by(&items[0], &items[1])
                {
                    items[2] = offer.sell.clone();
                } else {
                    items[2] = ItemStack::empty();
                }
            }
            Some(
                OpenMenuKind::Chest { .. }
                | OpenMenuKind::Furnace { .. }
                | OpenMenuKind::Dispenser { .. }
                | OpenMenuKind::BrewingStand { .. }
                | OpenMenuKind::Hopper { .. },
            ) => {}
        }
    }

    fn result_slot_index(&self) -> Option<usize> {
        match &self.open_menu {
            None | Some(OpenMenuKind::CraftingTable { .. }) => Some(0),
            Some(OpenMenuKind::Anvil { .. }) => Some(2),
            Some(OpenMenuKind::Stonecutter { .. }) => Some(1),
            Some(OpenMenuKind::SmithingTable { .. }) => Some(3),
            Some(OpenMenuKind::Merchant { .. }) => Some(2),
            _ => None,
        }
    }

    fn is_result_slot(&self, slot: usize) -> bool {
        self.result_slot_index() == Some(slot)
    }

    fn can_take_result(&self, creative: bool, xp_level: i32) -> bool {
        match &self.open_menu {
            Some(OpenMenuKind::Anvil { repair_cost, .. }) => {
                creative || (*repair_cost > 0 && xp_level >= *repair_cost)
            }
            _ => true,
        }
    }

    fn consume_craft_ingredients(
        &mut self,
        ctx: &MenuEvalContext<'_>,
        xp_level: &mut i32,
        creative: bool,
        outcome: &mut MenuActionOutcome,
    ) {
        let shrink_one = |s: &mut ItemStack| {
            if !s.is_empty() {
                s.shrink(1);
                if s.is_empty() {
                    *s = ItemStack::empty();
                }
            }
        };
        match &mut self.open_menu {
            None => {
                if !self.craft_2x2_result.is_empty() {
                    outcome.crafted_items.push(self.craft_2x2_result.clone());
                }
                for s in &mut self.craft_2x2 {
                    shrink_one(s);
                }
            }
            Some(OpenMenuKind::CraftingTable { craft, result, .. }) => {
                if !result.is_empty() {
                    outcome.crafted_items.push(result.clone());
                }
                for s in craft.iter_mut() {
                    shrink_one(s);
                }
            }
            Some(OpenMenuKind::Anvil {
                items,
                rename_text,
                repair_cost,
                ..
            }) => {
                if !creative && *repair_cost > 0 {
                    *xp_level = (*xp_level - *repair_cost).max(0);
                    outcome.xp_level_cost += *repair_cost;
                }
                items[0] = ItemStack::empty();
                if !items[1].is_empty() {
                    shrink_one(&mut items[1]);
                }
                rename_text.clear();
            }
            Some(OpenMenuKind::Stonecutter { items, .. }) => {
                if !items[1].is_empty() {
                    outcome.crafted_items.push(items[1].clone());
                }
                shrink_one(&mut items[0]);
            }
            Some(OpenMenuKind::SmithingTable { items, .. }) => {
                if !items[3].is_empty() {
                    outcome.crafted_items.push(items[3].clone());
                }
                shrink_one(&mut items[0]);
                shrink_one(&mut items[1]);
                shrink_one(&mut items[2]);
            }
            Some(OpenMenuKind::Merchant {
                offers,
                selected_trade,
                items,
                xp,
                ..
            }) => {
                if let Some(offer) = offers.get_mut(*selected_trade) {
                    let (mut a, mut b) = (items[0].clone(), items[1].clone());
                    if offer.take_payment(&mut a, &mut b) {
                        items[0] = a;
                        items[1] = b;
                        *xp += offer.xp;
                        outcome.traded_xp += offer.xp;
                    }
                }
            }
            _ => return,
        }
        self.recompute_menu_outputs(ctx);
    }

    pub fn send_full_state(&mut self, inv: &PlayerInventory, conn: &ConnRef) {
        self.state_id = (self.state_id % 32767) + 1;
        let items = self.snapshot_slots(inv);
        let carried = self.carried.clone();
        if self.container_id == 0 && items.iter().all(ItemStack::is_empty) {
            self.last_sent_slots = Vec::new();
        } else {
            self.last_sent_slots = items.clone();
        }
        self.last_sent_carried = carried.clone();
        if let Ok(f) = PreparedFrame::new(&ContainerSetContent {
            container_id: self.container_id,
            state_id: self.state_id,
            items,
            carried_item: carried,
        }) {
            conn.send(f);
        }
    }

    pub fn broadcast_changes(&mut self, inv: &PlayerInventory, conn: &ConnRef) {
        let cur = self.snapshot_slots(inv);
        if self.last_sent_slots.is_empty()
            && self.container_id == 0
            && cur.iter().all(ItemStack::is_empty)
            && self.carried.is_empty()
            && self.last_sent_carried.is_empty()
        {
            return;
        }
        if self.last_sent_slots.len() != cur.len() {
            if self.last_sent_slots.is_empty() && self.container_id == 0 {
                self.last_sent_slots = vec![ItemStack::empty(); cur.len()];
            } else {
                self.send_full_state(inv, conn);
                return;
            }
        }
        let mut changed_any = false;
        for (idx, item) in cur.iter().enumerate() {
            if self.last_sent_slots[idx] != *item {
                if !changed_any {
                    self.state_id = (self.state_id % 32767) + 1;
                    changed_any = true;
                }
                self.last_sent_slots[idx] = item.clone();
                if let Ok(f) = PreparedFrame::new(&ContainerSetSlot {
                    container_id: self.container_id,
                    state_id: self.state_id,
                    slot: idx as i16,
                    item_stack: item.clone(),
                }) {
                    conn.send(f);
                }
            }
        }
        if self.last_sent_carried != self.carried {
            if !changed_any {
                self.state_id = (self.state_id % 32767) + 1;
            }
            self.last_sent_carried = self.carried.clone();
            if let Ok(f) = PreparedFrame::new(&ContainerSetSlot {
                container_id: -1,
                state_id: self.state_id,
                slot: -1,
                item_stack: self.carried.clone(),
            }) {
                conn.send(f);
            }
        }
    }

    /// Processes `ServerboundContainerClick` across all 7 `ContainerInput` modes, updating
    /// player inventory, container slots, block entity storage in `chunks`, and client sync.
    pub fn handle_click(
        &mut self,
        pkt: &ContainerClick,
        inv: &mut PlayerInventory,
        mode: GameType,
        recipes: &RecipeBook,
        chunks: &ShardedChunkStore,
        conn: &ConnRef,
    ) -> Vec<ItemStack> {
        let empty = IndexMap::new();
        let ctx = MenuEvalContext {
            recipes,
            chunks: Some(chunks),
            enchant_seed: 0,
            enchant_ids: &empty,
            trim_materials: &empty,
            trim_patterns: &empty,
        };
        let mut dummy_xp = 9999;
        self.handle_click_ext(pkt, inv, mode, &ctx, chunks, &mut dummy_xp, conn)
            .drops
    }

    #[allow(clippy::too_many_arguments)]
    pub fn handle_click_ext(
        &mut self,
        pkt: &ContainerClick,
        inv: &mut PlayerInventory,
        mode: GameType,
        ctx: &MenuEvalContext<'_>,
        chunks: &ShardedChunkStore,
        xp_level: &mut i32,
        conn: &ConnRef,
    ) -> MenuActionOutcome {
        let mut outcome = MenuActionOutcome::default();
        if pkt.container_id != self.container_id {
            return outcome;
        }
        if mode == GameType::Spectator {
            self.send_full_state(inv, conn);
            return outcome;
        }
        let slot_count = self.slot_count();
        let slot_idx = pkt.slot_num;
        if slot_idx != -999 && (slot_idx < 0 || slot_idx as usize >= slot_count) {
            self.send_full_state(inv, conn);
            return outcome;
        }

        // Refresh open chunk-backed block entity from ShardedChunkStore before mutating so
        // concurrent viewers / furnace / brewing ticks remain synchronized.
        self.pull_from_chunk(chunks);

        let full_resync_needed = pkt.state_id != self.state_id;
        outcome = self.do_click_ext(
            slot_idx,
            i32::from(pkt.button_num),
            pkt.container_input,
            inv,
            mode == GameType::Creative,
            ctx,
            xp_level,
        );

        self.push_to_chunk(chunks);

        let hash_mismatch = !pkt.carried_item.matches(&self.carried)
            || pkt.changed_slots.iter().any(|(s, h)| {
                let st = usize::try_from(*s)
                    .ok()
                    .filter(|&i| i < slot_count)
                    .map_or_else(ItemStack::empty, |i| self.get_slot(inv, i));
                !h.matches(&st)
            });

        if full_resync_needed || hash_mismatch {
            self.send_full_state(inv, conn);
        } else {
            self.broadcast_changes(inv, conn);
        }
        self.sync_menu_data(chunks, conn);

        outcome
    }

    #[allow(clippy::too_many_arguments)]
    pub fn handle_button_click(
        &mut self,
        container_id: i32,
        button_id: i32,
        inv: &mut PlayerInventory,
        mode: GameType,
        ctx: &MenuEvalContext<'_>,
        chunks: &ShardedChunkStore,
        xp_level: &mut i32,
        enchant_seed: &mut i64,
        conn: &ConnRef,
    ) -> bool {
        if container_id != self.container_id {
            return false;
        }
        let creative = mode == GameType::Creative;
        let mut did_enchant = false;
        match &mut self.open_menu {
            Some(OpenMenuKind::EnchantingTable {
                items, offer_costs, ..
            }) => {
                if (0..=2).contains(&button_id) {
                    let idx = button_id as usize;
                    let req_lvl = offer_costs[idx];
                    let lapis_req = (idx as i32) + 1;
                    let has_lapis = creative
                        || (!items[1].is_empty()
                            && items[1].id == Identifier::vanilla("lapis_lazuli")
                            && items[1].count() >= lapis_req);
                    let has_lvl = creative || (*xp_level >= req_lvl && req_lvl > 0);
                    if !items[0].is_empty() && req_lvl > 0 && has_lapis && has_lvl {
                        let enchs = select_enchantments_for_item(
                            enchant_seed.wrapping_add(idx as i64),
                            &items[0],
                            req_lvl,
                            false,
                            ctx.enchant_ids,
                        );
                        if !enchs.is_empty() {
                            apply_enchantments_to_stack(&mut items[0], &enchs);
                            if !creative {
                                *xp_level = (*xp_level - lapis_req).max(0);
                                items[1].shrink(lapis_req);
                                if items[1].is_empty() {
                                    items[1] = ItemStack::empty();
                                }
                            }
                            *enchant_seed = enchant_seed
                                .wrapping_mul(6364136223846793005)
                                .wrapping_add(1442695040888963407);
                            did_enchant = true;
                        }
                    }
                }
            }
            Some(OpenMenuKind::Stonecutter {
                selected_recipe, ..
            }) => {
                *selected_recipe = button_id;
            }
            _ => return false,
        }
        let next_ctx = MenuEvalContext {
            enchant_seed: *enchant_seed,
            ..*ctx
        };
        self.recompute_menu_outputs(&next_ctx);
        self.broadcast_changes(inv, conn);
        self.sync_menu_data(chunks, conn);
        did_enchant
    }

    pub fn handle_rename(
        &mut self,
        name: &str,
        inv: &mut PlayerInventory,
        ctx: &MenuEvalContext<'_>,
        chunks: &ShardedChunkStore,
        conn: &ConnRef,
    ) {
        if let Some(OpenMenuKind::Anvil { rename_text, .. }) = &mut self.open_menu {
            *rename_text = name.chars().take(50).collect();
            self.recompute_menu_outputs(ctx);
            self.broadcast_changes(inv, conn);
            self.sync_menu_data(chunks, conn);
        }
    }

    pub fn handle_select_trade(
        &mut self,
        slot_index: usize,
        inv: &mut PlayerInventory,
        ctx: &MenuEvalContext<'_>,
        chunks: &ShardedChunkStore,
        conn: &ConnRef,
    ) {
        if let Some(OpenMenuKind::Merchant {
            offers,
            selected_trade,
            items,
            ..
        }) = &mut self.open_menu
        {
            if slot_index >= offers.len() {
                return;
            }
            *selected_trade = slot_index;
            // Return existing payment slots back to inventory, then pull matching items if available
            for s in &mut items[0..2] {
                if !s.is_empty() {
                    let mut st = std::mem::replace(s, ItemStack::empty());
                    inv.add(&mut st);
                    if !st.is_empty() {
                        *s = st;
                    }
                }
            }
            let offer = &offers[slot_index];
            if items[0].is_empty() {
                for i in 0..36 {
                    let st = inv.get_inv_slot(i).clone();
                    if !st.is_empty() && st.id == offer.buy_a.id {
                        items[0] = st;
                        inv.set_inv_slot(i, ItemStack::empty());
                        break;
                    }
                }
            }
            if items[1].is_empty()
                && let Some(bb) = &offer.buy_b
            {
                for i in 0..36 {
                    let st = inv.get_inv_slot(i).clone();
                    if !st.is_empty() && st.id == bb.id {
                        items[1] = st;
                        inv.set_inv_slot(i, ItemStack::empty());
                        break;
                    }
                }
            }
            self.recompute_menu_outputs(ctx);
            self.broadcast_changes(inv, conn);
            self.sync_menu_data(chunks, conn);
        }
    }

    pub fn pull_from_chunk(&mut self, chunks: &ShardedChunkStore) {
        match &mut self.open_menu {
            Some(OpenMenuKind::Chest { pos, items }) => {
                if let Some(BlockEntityDataModel::Chest { items: citems, .. }) =
                    chunks.get_block_entity_model(*pos)
                {
                    *items = citems;
                }
            }
            Some(OpenMenuKind::Furnace { pos, items, .. }) => {
                if let Some(BlockEntityDataModel::Furnace { items: fitems, .. }) =
                    chunks.get_block_entity_model(*pos)
                {
                    *items = fitems;
                }
            }
            Some(OpenMenuKind::Dispenser { pos, items }) => {
                if let Some(BlockEntityDataModel::Dispenser { items: ditems, .. }) =
                    chunks.get_block_entity_model(*pos)
                {
                    *items = ditems;
                }
            }
            Some(OpenMenuKind::BrewingStand { pos, items }) => {
                if let Some(BlockEntityDataModel::BrewingStand { items: bitems, .. }) =
                    chunks.get_block_entity_model(*pos)
                {
                    *items = bitems;
                }
            }
            Some(OpenMenuKind::Hopper { pos, items }) => {
                if let Some(BlockEntityDataModel::Hopper { items: hitems, .. }) =
                    chunks.get_block_entity_model(*pos)
                {
                    *items = hitems;
                }
            }
            _ => {}
        }
    }

    pub fn push_to_chunk(&self, chunks: &ShardedChunkStore) {
        let Some(menu) = &self.open_menu else {
            return;
        };
        match menu {
            OpenMenuKind::Chest { pos, items } => {
                if let Some(mut model) = chunks.get_block_entity_model(*pos)
                    && let BlockEntityDataModel::Chest {
                        items: ref mut dst, ..
                    } = model
                {
                    *dst = items.clone();
                    chunks.put_block_entity_model(&model);
                }
            }
            OpenMenuKind::Furnace { pos, items, .. } => {
                if let Some(mut model) = chunks.get_block_entity_model(*pos)
                    && let BlockEntityDataModel::Furnace {
                        items: ref mut dst, ..
                    } = model
                {
                    *dst = items.clone();
                    chunks.put_block_entity_model(&model);
                }
            }
            OpenMenuKind::Dispenser { pos, items } => {
                if let Some(mut model) = chunks.get_block_entity_model(*pos)
                    && let BlockEntityDataModel::Dispenser {
                        items: ref mut dst, ..
                    } = model
                {
                    *dst = items.clone();
                    chunks.put_block_entity_model(&model);
                }
            }
            OpenMenuKind::BrewingStand { pos, items } => {
                if let Some(mut model) = chunks.get_block_entity_model(*pos)
                    && let BlockEntityDataModel::BrewingStand {
                        items: ref mut dst, ..
                    } = model
                {
                    *dst = items.clone();
                    chunks.put_block_entity_model(&model);
                }
            }
            OpenMenuKind::Hopper { pos, items } => {
                if let Some(mut model) = chunks.get_block_entity_model(*pos)
                    && let BlockEntityDataModel::Hopper {
                        items: ref mut dst, ..
                    } = model
                {
                    *dst = items.clone();
                    chunks.put_block_entity_model(&model);
                }
            }
            OpenMenuKind::CraftingTable { .. }
            | OpenMenuKind::EnchantingTable { .. }
            | OpenMenuKind::Anvil { .. }
            | OpenMenuKind::Stonecutter { .. }
            | OpenMenuKind::SmithingTable { .. }
            | OpenMenuKind::Merchant { .. } => {}
        }
    }

    pub fn sync_furnace_data(&self, chunks: &ShardedChunkStore, conn: &ConnRef) {
        self.sync_menu_data(chunks, conn);
    }

    pub fn sync_menu_data(&self, chunks: &ShardedChunkStore, conn: &ConnRef) {
        let send_data = |id: i16, value: i16| {
            if let Ok(f) = PreparedFrame::new(&ContainerSetData {
                container_id: self.container_id,
                id,
                value,
            }) {
                conn.send(f);
            }
        };
        match &self.open_menu {
            Some(OpenMenuKind::Furnace { pos, .. }) => {
                if let Some(BlockEntityDataModel::Furnace {
                    lit_time_remaining,
                    lit_total_time,
                    cooking_time_spent,
                    cooking_total_time,
                    ..
                }) = chunks.get_block_entity_model(*pos)
                {
                    send_data(0, lit_time_remaining);
                    send_data(1, lit_total_time);
                    send_data(2, cooking_time_spent);
                    send_data(3, cooking_total_time);
                }
            }
            Some(OpenMenuKind::BrewingStand { pos, .. }) => {
                if let Some(BlockEntityDataModel::BrewingStand {
                    brew_time, fuel, ..
                }) = chunks.get_block_entity_model(*pos)
                {
                    send_data(0, brew_time);
                    send_data(1, i16::from(fuel));
                }
            }
            Some(OpenMenuKind::EnchantingTable {
                offer_costs,
                hint_ench,
                hint_lvl,
                cluenumber_seed,
                ..
            }) => {
                for i in 0..3 {
                    send_data(i as i16, offer_costs[i] as i16);
                    send_data((4 + i) as i16, hint_ench[i] as i16);
                    send_data((7 + i) as i16, hint_lvl[i] as i16);
                }
                send_data(3, (*cluenumber_seed & 0xFFFF) as i16);
            }
            Some(OpenMenuKind::Anvil { repair_cost, .. }) => {
                send_data(0, *repair_cost as i16);
            }
            Some(OpenMenuKind::Stonecutter {
                selected_recipe, ..
            }) => {
                send_data(0, *selected_recipe as i16);
            }
            Some(OpenMenuKind::Merchant {
                offers, level, xp, ..
            }) => {
                let wire_offers = offers.iter().filter_map(MerchantOffer::to_wire).collect();
                if let Ok(f) = PreparedFrame::new(&MerchantOffers {
                    container_id: self.container_id,
                    offers: wire_offers,
                    villager_level: *level,
                    villager_xp: *xp,
                    show_progress: true,
                    can_restock: true,
                }) {
                    conn.send(f);
                }
            }
            _ => {}
        }
    }

    pub fn do_click(
        &mut self,
        slot_index: i16,
        button_num: i32,
        input: ContainerInput,
        inv: &mut PlayerInventory,
        creative: bool,
        recipes: &RecipeBook,
    ) -> Vec<ItemStack> {
        let empty = IndexMap::new();
        let ctx = MenuEvalContext {
            recipes,
            chunks: None,
            enchant_seed: 0,
            enchant_ids: &empty,
            trim_materials: &empty,
            trim_patterns: &empty,
        };
        let mut dummy_xp = 9999;
        self.do_click_ext(
            slot_index,
            button_num,
            input,
            inv,
            creative,
            &ctx,
            &mut dummy_xp,
        )
        .drops
    }

    #[allow(clippy::too_many_arguments)]
    pub fn do_click_ext(
        &mut self,
        slot_index: i16,
        button_num: i32,
        input: ContainerInput,
        inv: &mut PlayerInventory,
        creative: bool,
        ctx: &MenuEvalContext<'_>,
        xp_level: &mut i32,
    ) -> MenuActionOutcome {
        let mut outcome = MenuActionOutcome::default();
        if input == ContainerInput::QuickCraft {
            let expected = self.quick_craft.status;
            self.quick_craft.status = button_num & 3;
            if ((expected != 1 || self.quick_craft.status != 2)
                && expected != self.quick_craft.status)
                || self.carried.is_empty()
            {
                self.quick_craft = QuickCraftState::default();
            } else if self.quick_craft.status == 0 {
                self.quick_craft.mode = (button_num >> 2) & 3;
                if self.quick_craft.mode <= 1 || (self.quick_craft.mode == 2 && creative) {
                    self.quick_craft.status = 1;
                    self.quick_craft.slots.clear();
                } else {
                    self.quick_craft = QuickCraftState::default();
                }
            } else if self.quick_craft.status == 1 && slot_index >= 0 {
                let s = usize::from(slot_index.cast_unsigned());
                if s < self.slot_count() && !self.is_result_slot(s) {
                    let cur = self.get_slot(inv, s);
                    if (cur.is_empty()
                        || ItemStack::is_same_item_same_components(&cur, &self.carried))
                        && !self.quick_craft.slots.contains(&slot_index)
                    {
                        self.quick_craft.slots.push(slot_index);
                    }
                }
            } else if self.quick_craft.status == 2 {
                let slots = self.quick_craft.slots.clone();
                if !slots.is_empty() {
                    if slots.len() == 1 {
                        let s = slots[0];
                        let mode = self.quick_craft.mode;
                        self.quick_craft = QuickCraftState::default();
                        return self.do_click_ext(
                            s,
                            mode,
                            ContainerInput::Pickup,
                            inv,
                            creative,
                            ctx,
                            xp_level,
                        );
                    }
                    let source = self.carried.clone();
                    let mut remaining = source.count();
                    let per_slot = match self.quick_craft.mode {
                        0 => (remaining / slots.len() as i32).max(1),
                        1 => 1,
                        2 => max_stack_size(&source),
                        _ => 0,
                    };
                    for s in slots {
                        let s_usize = usize::from(s.cast_unsigned());
                        if s < 0
                            || s_usize >= self.slot_count()
                            || self.is_result_slot(s_usize)
                            || remaining <= 0
                        {
                            continue;
                        }
                        let cur = self.get_slot(inv, s_usize);
                        if cur.is_empty() || ItemStack::is_same_item_same_components(&cur, &source)
                        {
                            let carry = cur.count().max(0);
                            let max_sz = max_stack_size(&source);
                            let new_count = (carry + per_slot)
                                .min(max_sz)
                                .min(carry + remaining)
                                .max(carry);
                            remaining = remaining.saturating_sub(new_count - carry);
                            self.set_slot(inv, s_usize, source.copy_with_count(new_count));
                        }
                    }
                    if self.quick_craft.mode != 2 || !creative {
                        self.carried.set_count(remaining);
                        if self.carried.is_empty() {
                            self.carried = ItemStack::empty();
                        }
                    }
                    self.recompute_menu_outputs(ctx);
                }
                self.quick_craft = QuickCraftState::default();
            } else {
                self.quick_craft = QuickCraftState::default();
            }
            return outcome;
        }

        if self.quick_craft.status != 0 {
            self.quick_craft = QuickCraftState::default();
        }

        match input {
            ContainerInput::Pickup => {
                if slot_index == -999 {
                    if !self.carried.is_empty() {
                        if button_num == 0 {
                            outcome
                                .drops
                                .push(std::mem::replace(&mut self.carried, ItemStack::empty()));
                        } else {
                            outcome.drops.push(self.carried.split(1));
                            if self.carried.is_empty() {
                                self.carried = ItemStack::empty();
                            }
                        }
                    }
                    return outcome;
                }
                let s = usize::from(slot_index.cast_unsigned());
                if self.is_result_slot(s) {
                    let out = self.get_slot(inv, s);
                    if !out.is_empty() && self.can_take_result(creative, *xp_level) {
                        if self.carried.is_empty() {
                            self.carried = out;
                            self.consume_craft_ingredients(ctx, xp_level, creative, &mut outcome);
                        } else if ItemStack::is_same_item_same_components(&self.carried, &out)
                            && self.carried.count() + out.count() <= max_stack_size(&self.carried)
                        {
                            self.carried.grow(out.count());
                            self.consume_craft_ingredients(ctx, xp_level, creative, &mut outcome);
                        }
                    }
                    return outcome;
                }

                let mut clicked = self.get_slot(inv, s);
                if clicked.is_empty() {
                    if !self.carried.is_empty() {
                        let amount = if button_num == 0 {
                            self.carried.count()
                        } else {
                            1
                        };
                        let placed = amount.min(max_stack_size(&self.carried));
                        let taken = self.carried.split(placed);
                        if self.carried.is_empty() {
                            self.carried = ItemStack::empty();
                        }
                        self.set_slot(inv, s, taken);
                    }
                } else if self.carried.is_empty() {
                    let amount = if button_num == 0 {
                        clicked.count()
                    } else {
                        (clicked.count() + 1) / 2
                    };
                    self.carried = clicked.split(amount);
                    if clicked.is_empty() {
                        clicked = ItemStack::empty();
                    }
                    self.set_slot(inv, s, clicked);
                } else if ItemStack::is_same_item_same_components(&clicked, &self.carried) {
                    let amount = if button_num == 0 {
                        self.carried.count()
                    } else {
                        1
                    };
                    let space = max_stack_size(&clicked) - clicked.count();
                    let move_n = amount.min(space.max(0));
                    if move_n > 0 {
                        clicked.grow(move_n);
                        self.carried.shrink(move_n);
                        if self.carried.is_empty() {
                            self.carried = ItemStack::empty();
                        }
                        self.set_slot(inv, s, clicked);
                    }
                } else {
                    let swap_in = std::mem::replace(&mut self.carried, clicked);
                    self.set_slot(inv, s, swap_in);
                }
                self.recompute_menu_outputs(ctx);
            }
            ContainerInput::QuickMove => {
                if slot_index < 0 {
                    return outcome;
                }
                let s = usize::from(slot_index.cast_unsigned());
                self.quick_move_stack(s, inv, creative, ctx, xp_level, &mut outcome);
            }
            ContainerInput::Swap => {
                if slot_index >= 0 && ((0..9).contains(&button_num) || button_num == 40) {
                    let s = usize::from(slot_index.cast_unsigned());
                    if self.is_result_slot(s) {
                        return outcome;
                    }
                    let inv_slot = button_num as usize;
                    let src = inv.get_inv_slot(inv_slot).clone();
                    let dst = self.get_slot(inv, s);
                    inv.set_inv_slot(inv_slot, dst);
                    self.set_slot(inv, s, src);
                    self.recompute_menu_outputs(ctx);
                }
            }
            ContainerInput::Clone => {
                if creative && self.carried.is_empty() && slot_index >= 0 {
                    let s = usize::from(slot_index.cast_unsigned());
                    let cur = self.get_slot(inv, s);
                    if !cur.is_empty() {
                        self.carried = cur.copy_with_count(max_stack_size(&cur));
                    }
                }
            }
            ContainerInput::Throw => {
                if self.carried.is_empty() && slot_index >= 0 {
                    let s = usize::from(slot_index.cast_unsigned());
                    if self.is_result_slot(s) {
                        let out = self.get_slot(inv, s);
                        if !out.is_empty() && self.can_take_result(creative, *xp_level) {
                            outcome.drops.push(out);
                            self.consume_craft_ingredients(ctx, xp_level, creative, &mut outcome);
                        }
                    } else {
                        let mut cur = self.get_slot(inv, s);
                        if !cur.is_empty() {
                            let amt = if button_num == 0 { 1 } else { cur.count() };
                            let dropped_stack = cur.split(amt);
                            if cur.is_empty() {
                                cur = ItemStack::empty();
                            }
                            self.set_slot(inv, s, cur);
                            outcome.drops.push(dropped_stack);
                            self.recompute_menu_outputs(ctx);
                        }
                    }
                }
            }
            ContainerInput::PickupAll => {
                if slot_index >= 0 && !self.carried.is_empty() {
                    let s = usize::from(slot_index.cast_unsigned());
                    let total = self.slot_count();
                    let max_sz = max_stack_size(&self.carried);
                    for i in 0..total {
                        if self.carried.count() >= max_sz {
                            break;
                        }
                        if i == s || self.is_result_slot(i) {
                            continue;
                        }
                        let mut st = self.get_slot(inv, i);
                        if !st.is_empty()
                            && ItemStack::is_same_item_same_components(&st, &self.carried)
                        {
                            let take = st.count().min(max_sz - self.carried.count());
                            self.carried.grow(take);
                            st.shrink(take);
                            if st.is_empty() {
                                st = ItemStack::empty();
                            }
                            self.set_slot(inv, i, st);
                        }
                    }
                    self.recompute_menu_outputs(ctx);
                }
            }
            ContainerInput::QuickCraft => {}
        }
        outcome
    }

    fn quick_move_stack(
        &mut self,
        slot: usize,
        inv: &mut PlayerInventory,
        creative: bool,
        ctx: &MenuEvalContext<'_>,
        xp_level: &mut i32,
        outcome: &mut MenuActionOutcome,
    ) {
        if self.is_result_slot(slot) {
            let mut crafted = 0;
            loop {
                let out = self.get_slot(inv, slot);
                if out.is_empty() || crafted >= 64 || !self.can_take_result(creative, *xp_level) {
                    break;
                }
                let mut stack = out.clone();
                if !inv.add(&mut stack) || !stack.is_empty() {
                    break;
                }
                self.consume_craft_ingredients(ctx, xp_level, creative, outcome);
                crafted += 1;
            }
            return;
        }
        let mut stack = self.get_slot(inv, slot);
        if stack.is_empty() {
            return;
        }
        let (target_start, target_end) = match &self.open_menu {
            None => {
                if (9..36).contains(&slot) {
                    (36, 45)
                } else if (36..45).contains(&slot) {
                    (9, 36)
                } else {
                    (9, 45)
                }
            }
            Some(OpenMenuKind::CraftingTable { .. }) => {
                if slot < 10 {
                    (10, 46)
                } else if (10..37).contains(&slot) {
                    (37, 46)
                } else {
                    (10, 37)
                }
            }
            Some(OpenMenuKind::Chest { .. }) => {
                if slot < 27 {
                    (27, 63)
                } else {
                    (0, 27)
                }
            }
            Some(OpenMenuKind::Furnace { .. }) => {
                if slot < 3 {
                    (3, 39)
                } else {
                    (0, 2)
                }
            }
            Some(OpenMenuKind::Dispenser { .. }) => {
                if slot < 9 {
                    (9, 45)
                } else {
                    (0, 9)
                }
            }
            Some(OpenMenuKind::EnchantingTable { .. }) => {
                if slot < 2 {
                    (2, 38)
                } else if stack.id == Identifier::vanilla("lapis_lazuli") {
                    (1, 2)
                } else {
                    (0, 1)
                }
            }
            Some(OpenMenuKind::Anvil { .. }) => {
                if slot < 3 {
                    (3, 39)
                } else {
                    (0, 2)
                }
            }
            Some(OpenMenuKind::BrewingStand { .. }) => {
                if slot < 5 {
                    (5, 41)
                } else if stack.id == Identifier::vanilla("blaze_powder") {
                    (4, 5)
                } else if is_brewing_ingredient(&stack) {
                    (3, 4)
                } else if is_potion_item(&stack) {
                    (0, 3)
                } else {
                    (0, 5)
                }
            }
            Some(OpenMenuKind::Hopper { .. }) => {
                if slot < 5 {
                    (5, 41)
                } else {
                    (0, 5)
                }
            }
            Some(OpenMenuKind::Stonecutter { .. }) => {
                if slot < 2 {
                    (2, 38)
                } else {
                    (0, 1)
                }
            }
            Some(OpenMenuKind::SmithingTable { .. }) => {
                if slot < 4 {
                    (4, 40)
                } else {
                    (0, 3)
                }
            }
            Some(OpenMenuKind::Merchant { .. }) => {
                if slot < 3 {
                    (3, 39)
                } else {
                    (0, 2)
                }
            }
        };

        self.move_item_stack_to(&mut stack, target_start, target_end, inv);
        self.set_slot(
            inv,
            slot,
            if stack.is_empty() {
                ItemStack::empty()
            } else {
                stack
            },
        );
        self.recompute_menu_outputs(ctx);
    }

    fn move_item_stack_to(
        &mut self,
        stack: &mut ItemStack,
        start: usize,
        end: usize,
        inv: &mut PlayerInventory,
    ) {
        let max_sz = max_stack_size(stack);
        if max_sz > 1 {
            for i in start..end {
                if stack.is_empty() {
                    return;
                }
                let mut cur = self.get_slot(inv, i);
                if !cur.is_empty()
                    && ItemStack::is_same_item_same_components(&cur, stack)
                    && cur.count() < max_sz
                {
                    let add = stack.count().min(max_sz - cur.count());
                    cur.grow(add);
                    stack.shrink(add);
                    self.set_slot(inv, i, cur);
                }
            }
        }
        for i in start..end {
            if stack.is_empty() {
                return;
            }
            if self.get_slot(inv, i).is_empty() {
                let put = stack.count().min(max_sz);
                let placed = stack.copy_with_count(put);
                stack.shrink(put);
                self.set_slot(inv, i, placed);
            }
        }
    }
}

pub fn count_bookshelves(chunks: &ShardedChunkStore, pos: BlockPos) -> i32 {
    let mut count = 0;
    for dx in [-2i32, 2] {
        for dz in [-2i32, -1, 0, 1, 2] {
            for dy in [0i32, 1] {
                let shelf_pos = BlockPos::new(pos.x + dx, pos.y + dy, pos.z + dz);
                let between = BlockPos::new(pos.x + dx / 2, pos.y + dy, pos.z + dz / 2);
                if block_name(chunks.get_block_state_at(shelf_pos)) == "minecraft:bookshelf"
                    && block_name(chunks.get_block_state_at(between)) == "minecraft:air"
                {
                    count += 1;
                }
            }
        }
    }
    for dz in [-2i32, 2] {
        for dx in [-1i32, 0, 1] {
            for dy in [0i32, 1] {
                let shelf_pos = BlockPos::new(pos.x + dx, pos.y + dy, pos.z + dz);
                let between = BlockPos::new(pos.x + dx / 2, pos.y + dy, pos.z + dz / 2);
                if block_name(chunks.get_block_state_at(shelf_pos)) == "minecraft:bookshelf"
                    && block_name(chunks.get_block_state_at(between)) == "minecraft:air"
                {
                    count += 1;
                }
            }
        }
    }
    count.min(15)
}
