//! port: net.minecraft.world.item.Item @26.3
//!
//! Item prototype properties: max stack size, durability, tool tier/speed, attack stats, fuel ticks.

use lux_core::ItemStack;
use lux_core::item::ComponentValue;
use lux_data::builtin_registries::{DATA_COMPONENT_TYPE, ITEM};

use crate::world::level::block_state_props::ToolKind;

pub fn item_exists(id: &str) -> bool {
    let norm = normalize_item_name(id);
    ITEM.id(&norm).is_some()
}

pub fn normalize_item_name(id: &str) -> String {
    if id.contains(':') {
        id.to_string()
    } else {
        format!("minecraft:{id}")
    }
}

pub fn max_stack_size(stack: &ItemStack) -> i32 {
    if let Some(id) = DATA_COMPONENT_TYPE.id("minecraft:max_stack_size")
        && let Some(Some(ComponentValue::Int(v))) = stack.components.get(id)
    {
        return (*v).clamp(1, 99);
    }
    default_max_stack_size(&stack.id.to_string())
}

pub fn default_max_stack_size(full_name: &str) -> i32 {
    let bare = full_name.strip_prefix("minecraft:").unwrap_or(full_name);
    if max_damage_by_name(full_name) > 0 {
        return 1;
    }
    if matches!(
        bare,
        "ender_pearl"
            | "snowball"
            | "egg"
            | "blue_egg"
            | "brown_egg"
            | "bucket"
            | "honey_bottle"
            | "armor_stand"
            | "experience_bottle"
    ) || bare.ends_with("_sign")
        || bare.ends_with("_banner")
    {
        return 16;
    }
    if matches!(
        bare,
        "water_bucket"
            | "lava_bucket"
            | "milk_bucket"
            | "powder_snow_bucket"
            | "cod_bucket"
            | "salmon_bucket"
            | "tropical_fish_bucket"
            | "pufferfish_bucket"
            | "axolotl_bucket"
            | "tadpole_bucket"
            | "saddle"
            | "potion"
            | "splash_potion"
            | "lingering_potion"
            | "written_book"
            | "writable_book"
            | "totem_of_undying"
            | "cake"
            | "enchanted_book"
            | "music_disc_13"
            | "bundle"
    ) || bare.ends_with("_boat")
        || bare.ends_with("_chest_boat")
        || bare.ends_with("_raft")
        || bare.ends_with("_minecart")
        || bare.ends_with("_bed")
        || bare.ends_with("horse_armor")
        || bare.starts_with("music_disc_")
    {
        return 1;
    }
    64
}

pub fn max_damage(stack: &ItemStack) -> i32 {
    if let Some(id) = DATA_COMPONENT_TYPE.id("minecraft:max_damage")
        && let Some(Some(ComponentValue::Int(v))) = stack.components.get(id)
    {
        return (*v).max(0);
    }
    max_damage_by_name(&stack.id.to_string())
}

pub fn max_damage_by_name(full_name: &str) -> i32 {
    let bare = full_name.strip_prefix("minecraft:").unwrap_or(full_name);
    if matches!(bare, "bow" | "trident") {
        return if bare == "trident" { 250 } else { 384 };
    }
    if matches!(bare, "crossbow") {
        return 465;
    }
    if matches!(bare, "shears") {
        return 238;
    }
    if matches!(bare, "shield") {
        return 336;
    }
    if matches!(bare, "flint_and_steel" | "fishing_rod") {
        return 64;
    }
    if matches!(bare, "elytra") {
        return 432;
    }
    let tool_dura = if bare.ends_with("_pickaxe")
        || bare.ends_with("_axe")
        || bare.ends_with("_shovel")
        || bare.ends_with("_hoe")
        || bare.ends_with("_sword")
    {
        if bare.starts_with("wooden_") {
            Some(59)
        } else if bare.starts_with("stone_") {
            Some(131)
        } else if bare.starts_with("iron_") {
            Some(250)
        } else if bare.starts_with("golden_") {
            Some(32)
        } else if bare.starts_with("diamond_") {
            Some(1561)
        } else if bare.starts_with("netherite_") {
            Some(2031)
        } else if bare.starts_with("copper_") {
            Some(190)
        } else {
            None
        }
    } else {
        None
    };
    if let Some(d) = tool_dura {
        return d;
    }
    let armor_mult = if bare.ends_with("_helmet") {
        Some(11)
    } else if bare.ends_with("_chestplate") {
        Some(16)
    } else if bare.ends_with("_leggings") {
        Some(15)
    } else if bare.ends_with("_boots") {
        Some(13)
    } else {
        None
    };
    if let Some(m) = armor_mult {
        let base = if bare.starts_with("leather_") {
            5
        } else if bare.starts_with("chainmail_") || bare.starts_with("iron_") {
            15
        } else if bare.starts_with("golden_") {
            7
        } else if bare.starts_with("diamond_") {
            33
        } else if bare.starts_with("netherite_") {
            37
        } else if bare.starts_with("copper_") {
            11
        } else {
            0
        };
        return base * m;
    }
    0
}

pub fn get_item_damage(stack: &ItemStack) -> i32 {
    if let Some(id) = DATA_COMPONENT_TYPE.id("minecraft:damage")
        && let Some(Some(ComponentValue::Int(v))) = stack.components.get(id)
    {
        return *v;
    }
    0
}

/// Applies `amount` durability loss to `stack`; returns `true` if the item broke.
pub fn hurt_item(stack: &mut ItemStack, amount: i32) -> bool {
    if stack.is_empty() || amount <= 0 {
        return false;
    }
    let max = max_damage(stack);
    if max <= 0 {
        return false;
    }
    if let Some(uid) = DATA_COMPONENT_TYPE.id("minecraft:unbreakable")
        && matches!(stack.components.get(uid), Some(Some(ComponentValue::Unit)))
    {
        return false;
    }
    let next = get_item_damage(stack) + amount;
    if next >= max {
        *stack = ItemStack::empty();
        true
    } else {
        if let Some(did) = DATA_COMPONENT_TYPE.id("minecraft:damage") {
            stack.components.put(did, Some(ComponentValue::Int(next)));
        }
        false
    }
}

/// Returns `(ToolKind, harvest_tier, mining_speed)` matching Mojang tool tiers.
pub fn tool_stats(stack: &ItemStack) -> (ToolKind, u8, f32) {
    if stack.is_empty() {
        return (ToolKind::None, 0, 1.0);
    }
    let id_s = stack.id.to_string();
    let bare = id_s.strip_prefix("minecraft:").unwrap_or(&id_s);
    if bare == "shears" {
        return (ToolKind::Shears, 0, 1.5);
    }
    let kind = if bare.ends_with("_pickaxe") {
        ToolKind::Pickaxe
    } else if bare.ends_with("_axe") {
        ToolKind::Axe
    } else if bare.ends_with("_shovel") {
        ToolKind::Shovel
    } else if bare.ends_with("_hoe") {
        ToolKind::Hoe
    } else if bare.ends_with("_sword") {
        ToolKind::Sword
    } else {
        return (ToolKind::None, 0, 1.0);
    };
    let (tier, speed) = if bare.starts_with("wooden_") {
        (0, 2.0)
    } else if bare.starts_with("stone_") {
        (1, 4.0)
    } else if bare.starts_with("copper_") {
        (1, 5.0)
    } else if bare.starts_with("iron_") {
        (2, 6.0)
    } else if bare.starts_with("diamond_") {
        (3, 8.0)
    } else if bare.starts_with("netherite_") {
        (4, 9.0)
    } else if bare.starts_with("golden_") {
        (0, 12.0)
    } else {
        (0, 1.0)
    };
    (kind, tier, speed)
}

pub fn attack_damage(stack: &ItemStack) -> f32 {
    if stack.is_empty() {
        return 1.0;
    }
    let id_s = stack.id.to_string();
    let bare = id_s.strip_prefix("minecraft:").unwrap_or(&id_s);
    if bare.ends_with("_sword") {
        if bare.starts_with("wooden_") || bare.starts_with("golden_") {
            4.0
        } else if bare.starts_with("stone_") || bare.starts_with("copper_") {
            5.0
        } else if bare.starts_with("iron_") {
            6.0
        } else if bare.starts_with("diamond_") {
            7.0
        } else if bare.starts_with("netherite_") {
            8.0
        } else {
            4.0
        }
    } else if bare.ends_with("_axe") {
        if bare.starts_with("wooden_") || bare.starts_with("golden_") {
            7.0
        } else if bare.starts_with("stone_")
            || bare.starts_with("copper_")
            || bare.starts_with("iron_")
            || bare.starts_with("diamond_")
        {
            9.0
        } else if bare.starts_with("netherite_") {
            10.0
        } else {
            7.0
        }
    } else if bare.ends_with("_pickaxe") {
        2.0
    } else if bare.ends_with("_shovel") {
        2.5
    } else {
        1.0
    }
}

pub fn armor_defense(stack: &ItemStack) -> i32 {
    if stack.is_empty() {
        return 0;
    }
    let s = stack.id.to_string();
    let bare = s.strip_prefix("minecraft:").unwrap_or(&s);
    match bare {
        "leather_helmet" | "golden_boots" => 1,
        "leather_leggings" | "chainmail_boots" | "iron_boots" | "iron_helmet"
        | "chainmail_helmet" | "golden_helmet" | "turtle_helmet" | "copper_helmet"
        | "copper_boots" => 2,
        "leather_chestplate" | "golden_leggings" | "diamond_boots" | "diamond_helmet"
        | "netherite_boots" | "netherite_helmet" | "copper_leggings" => 3,
        "chainmail_leggings" => 4,
        "chainmail_chestplate" | "iron_leggings" | "golden_chestplate" | "copper_chestplate" => 5,
        "iron_chestplate" | "diamond_leggings" | "netherite_leggings" => 6,
        "diamond_chestplate" | "netherite_chestplate" => 8,
        _ => 0,
    }
}

pub fn fuel_burn_time(stack: &ItemStack) -> i32 {
    if stack.is_empty() {
        return 0;
    }
    let s = stack.id.to_string();
    let bare = s.strip_prefix("minecraft:").unwrap_or(&s);
    match bare {
        "lava_bucket" => 20_000,
        "coal_block" => 16_000,
        "dried_kelp_block" => 4_001,
        "blaze_rod" => 2_400,
        "coal" | "charcoal" => 1_600,
        "bamboo_mosaic" | "chiseled_bookshelf" | "crafting_table" | "chest" | "trapped_chest"
        | "barrel" | "loom" | "jukebox" | "note_block" | "bookshelf" | "lectern" | "composter" => {
            300
        }
        "stick" | "bamboo" | "bowl" | "ladder" => 100,
        _ if bare.ends_with("_boat") || bare.ends_with("_chest_boat") => 1_200,
        _ if bare.ends_with("_log")
            || bare.ends_with("_wood")
            || bare.ends_with("_planks")
            || bare.ends_with("_fence")
            || bare.ends_with("_fence_gate")
            || bare.ends_with("_stairs")
            || bare.ends_with("_sign")
            || bare.ends_with("_door")
            || bare.ends_with("_trapdoor")
            || bare.ends_with("_pressure_plate") =>
        {
            if bare.ends_with("_slab") {
                150
            } else if bare.contains("crimson") || bare.contains("warped") {
                0
            } else {
                300
            }
        }
        _ if bare.ends_with("_slab") => 150,
        _ if bare.ends_with("_sapling") || bare.ends_with("_wool") || bare.ends_with("_button") => {
            100
        }
        _ if bare.ends_with("_carpet") => 67,
        _ if bare.starts_with("wooden_") => 200,
        _ => 0,
    }
}

/// `(nutrition, saturation_modifier, can_always_eat)` for edible vanilla items.
pub fn food_properties(full_name: &str) -> Option<(i32, f32, bool)> {
    let bare = full_name.strip_prefix("minecraft:").unwrap_or(full_name);
    Some(match bare {
        "apple" => (4, 0.3, false),
        "baked_potato" => (5, 0.6, false),
        "beef" => (3, 0.3, false),
        "beetroot" => (1, 0.6, false),
        "beetroot_soup" => (6, 0.6, false),
        "bread" => (5, 0.6, false),
        "carrot" => (3, 0.6, false),
        "chicken" => (2, 0.3, false),
        "chorus_fruit" => (4, 0.3, true),
        "cod" => (2, 0.1, false),
        "cooked_beef" => (8, 0.8, false),
        "cooked_chicken" => (6, 0.6, false),
        "cooked_cod" => (5, 0.6, false),
        "cooked_mutton" => (6, 0.8, false),
        "cooked_porkchop" => (8, 0.8, false),
        "cooked_rabbit" => (5, 0.6, false),
        "cooked_salmon" => (6, 0.8, false),
        "cookie" => (2, 0.1, false),
        "dried_kelp" => (1, 0.3, false),
        "enchanted_golden_apple" => (4, 1.2, true),
        "glow_berries" => (2, 0.1, false),
        "golden_apple" => (4, 1.2, true),
        "golden_carrot" => (6, 1.2, false),
        "honey_bottle" => (6, 0.1, true),
        "melon_slice" => (2, 0.3, false),
        "mushroom_stew" => (6, 0.6, false),
        "mutton" => (2, 0.3, false),
        "poisonous_potato" => (2, 0.3, false),
        "porkchop" => (3, 0.3, false),
        "potato" => (1, 0.3, false),
        "pufferfish" => (1, 0.1, false),
        "pumpkin_pie" => (8, 0.3, false),
        "rabbit" => (3, 0.3, false),
        "rabbit_stew" => (10, 0.6, false),
        "rotten_flesh" => (4, 0.1, false),
        "salmon" => (2, 0.1, false),
        "spider_eye" => (2, 0.8, false),
        "suspicious_stew" => (6, 0.6, true),
        "sweet_berries" => (2, 0.1, false),
        "tropical_fish" => (1, 0.1, false),
        _ => return None,
    })
}
