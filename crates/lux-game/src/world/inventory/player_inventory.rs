//! port: net.minecraft.world.entity.player.Inventory @26.3
//!
//! 36 main slots (`0..9` hotbar, `9..36` storage) + 4 armor (`feet/legs/chest/head`) + offhand.

use lux_core::ItemStack;
use lux_nbt::{ListTag, Tag};
use lux_protocol::packets::play::{EquipmentSlot, InteractionHand};

use crate::world::item::item_props::{armor_defense, max_stack_size};
use crate::world::level::block::block_entities::{decode_item_stack_nbt, encode_item_stack_nbt};

#[derive(Debug, Clone)]
pub struct PlayerInventory {
    pub items: [ItemStack; 36],
    /// `[feet, legs, chest, head]` (Anvil NBT slots `100, 101, 102, 103`).
    pub armor: [ItemStack; 4],
    /// Anvil NBT slot `-106`.
    pub offhand: ItemStack,
    pub selected: i16,
}

impl Default for PlayerInventory {
    fn default() -> Self {
        Self::new()
    }
}

impl PlayerInventory {
    pub fn new() -> Self {
        Self {
            items: std::array::from_fn(|_| ItemStack::empty()),
            armor: std::array::from_fn(|_| ItemStack::empty()),
            offhand: ItemStack::empty(),
            selected: 0,
        }
    }

    pub fn selected_idx(&self) -> usize {
        (self.selected.clamp(0, 8)) as usize
    }

    pub fn get_selected(&self) -> &ItemStack {
        &self.items[self.selected_idx()]
    }

    pub fn get_selected_mut(&mut self) -> &mut ItemStack {
        let i = self.selected_idx();
        &mut self.items[i]
    }

    pub fn get_hand(&self, hand: InteractionHand) -> &ItemStack {
        match hand {
            InteractionHand::MainHand => self.get_selected(),
            InteractionHand::OffHand => &self.offhand,
        }
    }

    pub fn set_hand(&mut self, hand: InteractionHand, stack: ItemStack) {
        match hand {
            InteractionHand::MainHand => {
                let i = self.selected_idx();
                self.items[i] = stack;
            }
            InteractionHand::OffHand => self.offhand = stack,
        }
    }

    pub fn get_armor_slot(&self, eq: EquipmentSlot) -> &ItemStack {
        match eq {
            EquipmentSlot::Feet => &self.armor[0],
            EquipmentSlot::Legs => &self.armor[1],
            EquipmentSlot::Chest => &self.armor[2],
            EquipmentSlot::Head => &self.armor[3],
            EquipmentSlot::OffHand => &self.offhand,
            _ => self.get_selected(),
        }
    }

    /// Reads slot via vanilla `Inventory.getItem` numbering: `0..36` main, `36..40` armor, `40` offhand.
    pub fn get_inv_slot(&self, slot: usize) -> &ItemStack {
        if slot < 36 {
            &self.items[slot]
        } else if (36..40).contains(&slot) {
            &self.armor[slot - 36]
        } else if slot == 40 {
            &self.offhand
        } else {
            &self.items[0]
        }
    }

    pub fn set_inv_slot(&mut self, slot: usize, stack: ItemStack) {
        if slot < 36 {
            self.items[slot] = stack;
        } else if (36..40).contains(&slot) {
            self.armor[slot - 36] = stack;
        } else if slot == 40 {
            self.offhand = stack;
        }
    }

    /// Merges `stack` into player inventory (`items[0..36]`), shrinking `stack` by inserted count.
    pub fn add(&mut self, stack: &mut ItemStack) -> bool {
        if stack.is_empty() {
            return false;
        }
        let max_size = max_stack_size(stack);
        let initial_count = stack.count();

        // Pass 1: merge with partial matching stacks
        if max_size > 1 {
            for slot in &mut self.items {
                if stack.is_empty() {
                    break;
                }
                if !slot.is_empty()
                    && ItemStack::is_same_item_same_components(slot, stack)
                    && slot.count() < max_size
                {
                    let add = stack.count().min(max_size - slot.count());
                    slot.grow(add);
                    stack.shrink(add);
                }
            }
        }

        // Pass 2: fill empty slots (hotbar 0..9 then storage 9..36)
        for slot in &mut self.items {
            if stack.is_empty() {
                break;
            }
            if slot.is_empty() {
                let put = stack.count().min(max_size);
                *slot = stack.copy_with_count(put);
                stack.shrink(put);
            }
        }

        if stack.is_empty() {
            *stack = ItemStack::empty();
        }
        stack.count() < initial_count
    }

    /// Clears items matching `item_id` (or all items if `None`), up to `max_count` (`None` = all).
    pub fn clear_matching(&mut self, item_id: Option<&str>, max_count: Option<i32>) -> i32 {
        let mut removed = 0i32;
        let limit = max_count.unwrap_or(i32::MAX);
        for slot in self
            .items
            .iter_mut()
            .chain(self.armor.iter_mut())
            .chain(std::iter::once(&mut self.offhand))
        {
            if removed >= limit {
                break;
            }
            if slot.is_empty() {
                continue;
            }
            if let Some(target) = item_id
                && slot.id.to_string() != target
            {
                continue;
            }
            if max_count == Some(0) {
                removed += slot.count();
                continue;
            }
            let take = slot.count().min(limit - removed);
            slot.shrink(take);
            if slot.is_empty() {
                *slot = ItemStack::empty();
            }
            removed += take;
        }
        removed
    }

    pub fn armor_defense_total(&self) -> i32 {
        self.armor.iter().map(armor_defense).sum()
    }

    pub fn equipment_pairs(&self) -> Vec<(EquipmentSlot, ItemStack)> {
        vec![
            (EquipmentSlot::MainHand, self.get_selected().clone()),
            (EquipmentSlot::OffHand, self.offhand.clone()),
            (EquipmentSlot::Feet, self.armor[0].clone()),
            (EquipmentSlot::Legs, self.armor[1].clone()),
            (EquipmentSlot::Chest, self.armor[2].clone()),
            (EquipmentSlot::Head, self.armor[3].clone()),
        ]
    }

    pub fn drop_all(&mut self) -> Vec<ItemStack> {
        let mut drops = Vec::new();
        for slot in self
            .items
            .iter_mut()
            .chain(self.armor.iter_mut())
            .chain(std::iter::once(&mut self.offhand))
        {
            if !slot.is_empty() {
                drops.push(std::mem::replace(slot, ItemStack::empty()));
            }
        }
        drops
    }

    pub fn to_nbt(&self) -> ListTag {
        let mut list = ListTag::new();
        for (i, st) in self.items.iter().enumerate() {
            if !st.is_empty() {
                list.push_and_unwrap(Tag::Compound(encode_item_stack_nbt(i as i8, st)));
            }
        }
        for (i, st) in self.armor.iter().enumerate() {
            if !st.is_empty() {
                list.push_and_unwrap(Tag::Compound(encode_item_stack_nbt((100 + i) as i8, st)));
            }
        }
        if !self.offhand.is_empty() {
            list.push_and_unwrap(Tag::Compound(encode_item_stack_nbt(-106, &self.offhand)));
        }
        list
    }

    pub fn from_nbt(list: &ListTag, selected_slot: i32) -> Self {
        let mut inv = Self::new();
        inv.selected = selected_slot.clamp(0, 8) as i16;
        for raw in &list.0 {
            if let Tag::Compound(c) = raw
                && let Some((slot, stack)) = decode_item_stack_nbt(c)
            {
                match slot {
                    0..=35 => inv.items[slot as usize] = stack,
                    100..=103 => inv.armor[(slot - 100) as usize] = stack,
                    -106 => inv.offhand = stack,
                    _ => {}
                }
            }
        }
        inv
    }

    /// Converts player inventory slot `0..36` into window-0 (`InventoryMenu`) slot `9..45`:
    /// `0..9` (hotbar) -> `36..45`; `9..36` (storage) -> `9..36`.
    pub fn inv_idx_to_window0(inv_idx: usize) -> usize {
        if inv_idx < 9 { inv_idx + 36 } else { inv_idx }
    }

    /// Converts window-0 slot (`5..=45`) into `PlayerInventory` index `0..=40`, if mapped.
    pub fn window0_to_inv_slot(win_slot: usize) -> Option<usize> {
        match win_slot {
            5 => Some(39), // head
            6 => Some(38), // chest
            7 => Some(37), // legs
            8 => Some(36), // feet
            9..=35 => Some(win_slot),
            36..=44 => Some(win_slot - 36),
            45 => Some(40), // offhand
            _ => None,
        }
    }
}
