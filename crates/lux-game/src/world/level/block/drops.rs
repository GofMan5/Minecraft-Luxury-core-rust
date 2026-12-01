//! port: net.minecraft.world.level.block.state.BlockBehaviour#getDestroyProgress @26.3
//!
//! Block mining speed + item drops calculation matching vanilla survival/creative rules.

use lux_core::{Identifier, ItemStack};

use crate::world::item::item_props::tool_stats;
use crate::world::level::block_state_props::{
    ToolKind, block_behaviour, block_name, get_state_property,
};

/// Computes per-tick destroy progress delta (`>= 1.0` => instant break).
pub fn destroy_progress(state: u16, held: &ItemStack, on_ground: bool, in_water: bool) -> f32 {
    let beh = block_behaviour(state);
    if beh.hardness < 0.0 {
        return 0.0;
    }
    if beh.hardness == 0.0 {
        return 1.0;
    }
    let (tool_kind, tier, tool_speed) = tool_stats(held);
    let correct_tool =
        !beh.requires_correct_tool || (tool_kind == beh.tool_kind && tier >= beh.min_harvest_tier);
    let effective_speed = if tool_kind != ToolKind::None && tool_kind == beh.tool_kind {
        tool_speed
    } else if matches!(
        block_name(state).strip_prefix("minecraft:").unwrap_or(""),
        "cobweb"
    ) && (tool_kind == ToolKind::Sword || tool_kind == ToolKind::Shears)
    {
        15.0
    } else {
        1.0
    };
    let mut final_speed = effective_speed;
    if !on_ground {
        final_speed /= 5.0;
    }
    if in_water {
        final_speed /= 5.0;
    }
    let divisor = if correct_tool { 30.0 } else { 100.0 };
    final_speed / beh.hardness / divisor
}

pub fn has_correct_tool_for_drops(state: u16, held: &ItemStack) -> bool {
    let beh = block_behaviour(state);
    if !beh.requires_correct_tool {
        return true;
    }
    let (tool_kind, tier, _) = tool_stats(held);
    tool_kind == beh.tool_kind && tier >= beh.min_harvest_tier
}

/// Computes dropped `ItemStack`s when breaking `state` with `held`.
pub fn compute_block_drops(state: u16, held: &ItemStack, silk_touch: bool) -> Vec<ItemStack> {
    if !has_correct_tool_for_drops(state, held) {
        return Vec::new();
    }
    let name = block_name(state);
    let bare = name.strip_prefix("minecraft:").unwrap_or(name);
    if matches!(
        bare,
        "air" | "cave_air" | "void_air" | "water" | "lava" | "fire" | "soul_fire" | "bedrock"
    ) {
        return Vec::new();
    }
    if bare.contains("glass") && !silk_touch {
        return Vec::new();
    }
    if bare == "ice" && !silk_touch {
        return Vec::new();
    }
    if bare == "tall_grass" || bare == "short_grass" {
        return Vec::new();
    }
    if silk_touch {
        let drop_id = match bare {
            "wall_torch" => "minecraft:torch",
            "soul_wall_torch" => "minecraft:soul_torch",
            "redstone_wall_torch" => "minecraft:redstone_torch",
            _ => name,
        };
        if let Ok(id) = Identifier::parse(drop_id) {
            return vec![ItemStack::new(id, 1)];
        }
    }

    let count = if bare.ends_with("_slab") && get_state_property(state, "type") == Some("double") {
        2
    } else {
        1
    };

    let (item_id, item_count): (&str, i32) = match bare {
        "stone" => ("minecraft:cobblestone", 1),
        "deepslate" => ("minecraft:cobbled_deepslate", 1),
        "grass_block" | "mycelium" | "podzol" | "farmland" | "dirt_path" => ("minecraft:dirt", 1),
        "coal_ore" | "deepslate_coal_ore" => ("minecraft:coal", 1),
        "iron_ore" | "deepslate_iron_ore" => ("minecraft:raw_iron", 1),
        "copper_ore" | "deepslate_copper_ore" => ("minecraft:raw_copper", 3),
        "gold_ore" | "deepslate_gold_ore" => ("minecraft:raw_gold", 1),
        "diamond_ore" | "deepslate_diamond_ore" => ("minecraft:diamond", 1),
        "emerald_ore" | "deepslate_emerald_ore" => ("minecraft:emerald", 1),
        "redstone_ore" | "deepslate_redstone_ore" => ("minecraft:redstone", 4),
        "lapis_ore" | "deepslate_lapis_ore" => ("minecraft:lapis_lazuli", 6),
        "nether_quartz_ore" => ("minecraft:quartz", 1),
        "glowstone" => ("minecraft:glowstone_dust", 3),
        "sea_lantern" => ("minecraft:prismarine_crystals", 3),
        "bookshelf" => ("minecraft:book", 3),
        "clay" => ("minecraft:clay_ball", 4),
        "snow_block" => ("minecraft:snowball", 4),
        "snow" => ("minecraft:snowball", 1),
        "wall_torch" => ("minecraft:torch", 1),
        "soul_wall_torch" => ("minecraft:soul_torch", 1),
        "redstone_wall_torch" => ("minecraft:redstone_torch", 1),
        "copper_wall_torch" => ("minecraft:copper_torch", 1),
        "wheat" => {
            if get_state_property(state, "age") == Some("7") {
                ("minecraft:wheat", 1)
            } else {
                ("minecraft:wheat_seeds", 1)
            }
        }
        "carrots" => (
            "minecraft:carrot",
            if get_state_property(state, "age") == Some("7") {
                3
            } else {
                1
            },
        ),
        "potatoes" => (
            "minecraft:potato",
            if get_state_property(state, "age") == Some("7") {
                3
            } else {
                1
            },
        ),
        _ if bare.ends_with("leaves") => {
            if tool_stats(held).0 == ToolKind::Shears {
                (name, 1)
            } else {
                ("minecraft:stick", 1)
            }
        }
        _ => (name, count),
    };

    Identifier::parse(item_id)
        .ok()
        .map(|id| vec![ItemStack::new(id, item_count)])
        .unwrap_or_default()
}
