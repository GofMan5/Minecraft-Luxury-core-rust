//! port: net.minecraft.world.item.enchantment.EnchantmentHelper @26.3
//!
//! Vanilla enchanting table cost & deterministic 3-slot candidate selection, anvil repairing &
//! book combination, enchantment component read/write, and `/enchant` helper.

use indexmap::IndexMap;
use lux_core::item::ComponentValue;
use lux_core::{Identifier, ItemStack};
use lux_data::builtin_registries::DATA_COMPONENT_TYPE;

use crate::world::item::item_props::max_damage;

#[derive(Debug, Clone, Copy)]
pub struct EnchantmentDef {
    pub id: &'static str,
    pub max_level: i32,
    pub weight: i32,
    pub category: EnchantCategory,
    pub is_treasure: bool,
    pub base_min_cost: i32,
    pub per_level_cost: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnchantCategory {
    Armor,
    ArmorHead,
    ArmorFeet,
    Weapon,
    Digger,
    Bow,
    Crossbow,
    Trident,
    FishingRod,
    Breakable,
    All,
}

pub const VANILLA_ENCHANTMENTS: &[EnchantmentDef] = &[
    EnchantmentDef {
        id: "minecraft:protection",
        max_level: 4,
        weight: 10,
        category: EnchantCategory::Armor,
        is_treasure: false,
        base_min_cost: 1,
        per_level_cost: 11,
    },
    EnchantmentDef {
        id: "minecraft:fire_protection",
        max_level: 4,
        weight: 5,
        category: EnchantCategory::Armor,
        is_treasure: false,
        base_min_cost: 10,
        per_level_cost: 8,
    },
    EnchantmentDef {
        id: "minecraft:feather_falling",
        max_level: 4,
        weight: 5,
        category: EnchantCategory::ArmorFeet,
        is_treasure: false,
        base_min_cost: 5,
        per_level_cost: 6,
    },
    EnchantmentDef {
        id: "minecraft:respiration",
        max_level: 3,
        weight: 2,
        category: EnchantCategory::ArmorHead,
        is_treasure: false,
        base_min_cost: 10,
        per_level_cost: 10,
    },
    EnchantmentDef {
        id: "minecraft:sharpness",
        max_level: 5,
        weight: 10,
        category: EnchantCategory::Weapon,
        is_treasure: false,
        base_min_cost: 1,
        per_level_cost: 11,
    },
    EnchantmentDef {
        id: "minecraft:smite",
        max_level: 5,
        weight: 5,
        category: EnchantCategory::Weapon,
        is_treasure: false,
        base_min_cost: 5,
        per_level_cost: 8,
    },
    EnchantmentDef {
        id: "minecraft:knockback",
        max_level: 2,
        weight: 5,
        category: EnchantCategory::Weapon,
        is_treasure: false,
        base_min_cost: 5,
        per_level_cost: 20,
    },
    EnchantmentDef {
        id: "minecraft:fire_aspect",
        max_level: 2,
        weight: 2,
        category: EnchantCategory::Weapon,
        is_treasure: false,
        base_min_cost: 10,
        per_level_cost: 20,
    },
    EnchantmentDef {
        id: "minecraft:looting",
        max_level: 3,
        weight: 2,
        category: EnchantCategory::Weapon,
        is_treasure: false,
        base_min_cost: 15,
        per_level_cost: 9,
    },
    EnchantmentDef {
        id: "minecraft:efficiency",
        max_level: 5,
        weight: 10,
        category: EnchantCategory::Digger,
        is_treasure: false,
        base_min_cost: 1,
        per_level_cost: 10,
    },
    EnchantmentDef {
        id: "minecraft:silk_touch",
        max_level: 1,
        weight: 1,
        category: EnchantCategory::Digger,
        is_treasure: false,
        base_min_cost: 15,
        per_level_cost: 0,
    },
    EnchantmentDef {
        id: "minecraft:unbreaking",
        max_level: 3,
        weight: 5,
        category: EnchantCategory::Breakable,
        is_treasure: false,
        base_min_cost: 5,
        per_level_cost: 8,
    },
    EnchantmentDef {
        id: "minecraft:fortune",
        max_level: 3,
        weight: 2,
        category: EnchantCategory::Digger,
        is_treasure: false,
        base_min_cost: 15,
        per_level_cost: 9,
    },
    EnchantmentDef {
        id: "minecraft:power",
        max_level: 5,
        weight: 10,
        category: EnchantCategory::Bow,
        is_treasure: false,
        base_min_cost: 1,
        per_level_cost: 10,
    },
    EnchantmentDef {
        id: "minecraft:punch",
        max_level: 2,
        weight: 2,
        category: EnchantCategory::Bow,
        is_treasure: false,
        base_min_cost: 12,
        per_level_cost: 20,
    },
    EnchantmentDef {
        id: "minecraft:flame",
        max_level: 1,
        weight: 2,
        category: EnchantCategory::Bow,
        is_treasure: false,
        base_min_cost: 20,
        per_level_cost: 0,
    },
    EnchantmentDef {
        id: "minecraft:mending",
        max_level: 1,
        weight: 2,
        category: EnchantCategory::Breakable,
        is_treasure: true,
        base_min_cost: 25,
        per_level_cost: 25,
    },
];

pub fn enchantability(stack: &ItemStack) -> i32 {
    let bare = stack.id.path();
    if bare == "book" {
        return 1;
    }
    if bare.starts_with("golden_") {
        return 22;
    }
    if bare.starts_with("netherite_") {
        return 15;
    }
    if bare.starts_with("wooden_") || bare.starts_with("leather_") {
        return 15;
    }
    if bare.starts_with("iron_") {
        return 14;
    }
    if bare.starts_with("diamond_") {
        return 10;
    }
    if bare.starts_with("stone_") {
        return 5;
    }
    if max_damage(stack) > 0 { 10 } else { 0 }
}

pub fn can_support_enchantment(stack: &ItemStack, def: &EnchantmentDef) -> bool {
    let bare = stack.id.path();
    if bare == "book" || bare == "enchanted_book" {
        return true;
    }
    match def.category {
        EnchantCategory::All => true,
        EnchantCategory::Breakable => max_damage(stack) > 0,
        EnchantCategory::Armor => {
            bare.ends_with("_helmet")
                || bare.ends_with("_chestplate")
                || bare.ends_with("_leggings")
                || bare.ends_with("_boots")
        }
        EnchantCategory::ArmorHead => bare.ends_with("_helmet"),
        EnchantCategory::ArmorFeet => bare.ends_with("_boots"),
        EnchantCategory::Weapon => bare.ends_with("_sword") || bare.ends_with("_axe"),
        EnchantCategory::Digger => {
            bare.ends_with("_pickaxe")
                || bare.ends_with("_shovel")
                || bare.ends_with("_axe")
                || bare.ends_with("_hoe")
        }
        EnchantCategory::Bow => bare == "bow",
        EnchantCategory::Crossbow => bare == "crossbow",
        EnchantCategory::Trident => bare == "trident",
        EnchantCategory::FishingRod => bare == "fishing_rod",
    }
}

pub fn incompatible_enchantments(a: &str, b: &str) -> bool {
    let ba = a.strip_prefix("minecraft:").unwrap_or(a);
    let bb = b.strip_prefix("minecraft:").unwrap_or(b);
    if ba == bb {
        return true;
    }
    matches!(
        (ba, bb),
        ("silk_touch", "fortune")
            | ("fortune", "silk_touch")
            | ("sharpness", "smite")
            | ("smite", "sharpness")
            | ("protection", "fire_protection")
            | ("fire_protection", "protection")
    )
}

#[derive(Debug, Clone, Copy, Default)]
pub struct EnchantSlotOffer {
    pub cost: i32,
    pub hint_ench_id: i32,
    pub hint_level: i32,
}

fn next_rng(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

// port: net.minecraft.world.item.enchantment.EnchantmentHelper#getEnchantmentCost
pub fn enchantment_slot_costs(seed: i64, stack: &ItemStack, bookshelves: i32) -> [i32; 3] {
    let ench = enchantability(stack);
    if ench <= 0 {
        return [0, 0, 0];
    }
    let books = bookshelves.clamp(0, 15);
    let mut rng = (seed as u64) ^ 0xA24B_ED19_55C1_8E01;
    let j = 1
        + (next_rng(&mut rng) % 8) as i32
        + (books >> 1)
        + (next_rng(&mut rng) % ((books + 1) as u64)) as i32;
    [(j / 3).max(1), (j * 2) / 3 + 1, j.max(books * 2)]
}

pub fn select_enchantments_for_item(
    seed: i64,
    stack: &ItemStack,
    cost: i32,
    allow_treasure: bool,
    ench_registry_ids: &IndexMap<String, i32>,
) -> Vec<(i32, i32)> {
    let ench_val = enchantability(stack).max(1);
    let mut rng = (seed as u64) ^ ((cost as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let mut level = cost
        + 1
        + (next_rng(&mut rng) % ((ench_val / 4 + 1) as u64)) as i32
        + (next_rng(&mut rng) % ((ench_val / 4 + 1) as u64)) as i32;
    let bonus = 0.85
        + ((next_rng(&mut rng) % 1000) as f64 / 1000.0
            + (next_rng(&mut rng) % 1000) as f64 / 1000.0
            - 1.0)
            * 0.15;
    level = ((f64::from(level) * bonus).round() as i32).max(1);

    let mut available: Vec<(&EnchantmentDef, i32, i32)> = Vec::new();
    for def in VANILLA_ENCHANTMENTS {
        if def.is_treasure && !allow_treasure {
            continue;
        }
        if !can_support_enchantment(stack, def) {
            continue;
        }
        let reg_id = ench_registry_ids.get(def.id).copied().unwrap_or_else(|| {
            VANILLA_ENCHANTMENTS
                .iter()
                .position(|d| d.id == def.id)
                .unwrap_or(0) as i32
        });
        for lvl in (1..=def.max_level).rev() {
            let min_c = def.base_min_cost + (lvl - 1) * def.per_level_cost;
            let max_c = min_c + 20;
            if level >= min_c && level <= max_c {
                available.push((def, reg_id, lvl));
                break;
            }
        }
    }
    if available.is_empty() {
        return Vec::new();
    }

    let mut chosen: Vec<(&EnchantmentDef, i32, i32)> = Vec::new();
    let pick_weighted = |pool: &[(&'static EnchantmentDef, i32, i32)],
                         r: &mut u64|
     -> (&'static EnchantmentDef, i32, i32) {
        let sum: u64 = pool
            .iter()
            .map(|(d, _, _)| u64::from(d.weight.max(1) as u32))
            .sum();
        let mut t = next_rng(r) % sum.max(1);
        for &item in pool {
            let w = u64::from(item.0.weight.max(1) as u32);
            if t < w {
                return item;
            }
            t -= w;
        }
        pool[0]
    };
    let first = pick_weighted(&available, &mut rng);
    chosen.push(first);

    let mut cur_lvl = level;
    while (next_rng(&mut rng) % 50) as i32 <= cur_lvl {
        available.retain(|(d, _, _)| {
            !chosen
                .iter()
                .any(|(cd, _, _)| incompatible_enchantments(cd.id, d.id))
        });
        if available.is_empty() {
            break;
        }
        chosen.push(pick_weighted(&available, &mut rng));
        cur_lvl /= 2;
    }

    chosen.into_iter().map(|(_, id, lvl)| (id, lvl)).collect()
}

pub fn read_enchantments_from_stack(stack: &ItemStack) -> Vec<(i32, i32)> {
    let key = if stack.id.path() == "enchanted_book" {
        "minecraft:stored_enchantments"
    } else {
        "minecraft:enchantments"
    };
    if let Some(cid) = DATA_COMPONENT_TYPE.id(key)
        && let Some(Some(ComponentValue::Enchantments(list))) = stack.components.get(cid)
    {
        return list.clone();
    }
    Vec::new()
}

pub fn apply_enchantments_to_stack(stack: &mut ItemStack, enchs: &[(i32, i32)]) {
    if enchs.is_empty() {
        return;
    }
    if stack.id.path() == "book" {
        stack.id = Identifier::vanilla("enchanted_book");
    }
    let key = if stack.id.path() == "enchanted_book" {
        "minecraft:stored_enchantments"
    } else {
        "minecraft:enchantments"
    };
    if let Some(cid) = DATA_COMPONENT_TYPE.id(key) {
        let mut merged = read_enchantments_from_stack(stack);
        for &(id, lvl) in enchs {
            if let Some(slot) = merged.iter_mut().find(|(eid, _)| *eid == id) {
                if lvl == slot.1 {
                    slot.1 = (lvl + 1).min(255);
                } else {
                    slot.1 = slot.1.max(lvl);
                }
            } else {
                merged.push((id, lvl));
            }
        }
        stack
            .components
            .put(cid, Some(ComponentValue::Enchantments(merged)));
    }
}

/// Computes Anvil result (`output`, `xp_level_cost`) for `left` + `right` + optional `rename`.
pub fn compute_anvil_output(
    left: &ItemStack,
    right: &ItemStack,
    rename: Option<&str>,
) -> Option<(ItemStack, i32)> {
    if left.is_empty() {
        return None;
    }
    let mut out = left.clone();
    let mut cost = 0i32;

    if !right.is_empty() {
        let right_enchs = read_enchantments_from_stack(right);
        let same_item = left.id == right.id && max_damage(left) > 0;
        let book_merge = right.id.path() == "enchanted_book" && !right_enchs.is_empty();
        if !same_item && !book_merge {
            return None;
        }
        if same_item {
            cost += 2;
        }
        if !right_enchs.is_empty() {
            apply_enchantments_to_stack(&mut out, &right_enchs);
            cost += (right_enchs.len() as i32) * 2;
        }
    }

    if let Some(new_name) = rename {
        let trimmed = new_name.trim();
        if let Some(cid) = DATA_COMPONENT_TYPE.id("minecraft:custom_name") {
            if trimmed.is_empty() {
                out.components.put(cid, None);
            } else {
                out.components.put(
                    cid,
                    Some(ComponentValue::Component(Box::new(
                        lux_core::chat::Component::literal(trimmed),
                    ))),
                );
            }
            cost += 1;
        }
    }

    if cost <= 0 {
        None
    } else {
        Some((out, cost.min(39)))
    }
}

pub fn enchantment_max_level(id: &str) -> i32 {
    let norm = if id.contains(':') {
        id.to_string()
    } else {
        format!("minecraft:{id}")
    };
    VANILLA_ENCHANTMENTS
        .iter()
        .find(|d| d.id == norm)
        .map_or(5, |d| d.max_level)
}
