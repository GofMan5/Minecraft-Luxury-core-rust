//! Block state properties (`lux-data::blocks`) for Anvil NBT state codecs, lighting, and shapes.

use std::sync::OnceLock;

use indexmap::IndexMap;
use lux_data::blocks::{BLOCKS, PROPERTIES, STATE_COUNT};
use lux_data::builtin_registries::BLOCK;
use lux_jcompat::JavaString;
use lux_nbt::{CompoundTag, Tag};

use crate::world::phys::voxel_shape::VoxelShape;

#[derive(Debug, Clone, Copy)]
pub struct StateMeta {
    pub block_id: u16,
    pub light_emission: u8,
    pub light_dampening: u8,
    pub can_occlude: bool,
    pub air: bool,
}

static STATE_TABLE: OnceLock<Box<[StateMeta]>> = OnceLock::new();
static BLOCK_BY_NAME: OnceLock<IndexMap<&'static str, u16>> = OnceLock::new();

fn build_state_table() -> Box<[StateMeta]> {
    let mut table = Vec::with_capacity(STATE_COUNT as usize);
    for (block_idx, block) in BLOCKS.iter().enumerate() {
        let name = BLOCK.name(block_idx as i32).unwrap_or("minecraft:air");
        let bare = name.strip_prefix("minecraft:").unwrap_or(name);
        let next_first = BLOCKS
            .get(block_idx + 1)
            .map_or(STATE_COUNT, |b| b.first_state);
        for state_id in block.first_state..next_first {
            let props = decode_props_slice(block.properties, state_id - block.first_state);
            let lit = prop_value(&props, "lit") == Some("true");
            let air = matches!(bare, "air" | "cave_air" | "void_air");
            let emission = compute_emission(bare, &props, lit);
            let (dampening, can_occlude) = compute_opacity(bare, &props, air);
            table.push(StateMeta {
                block_id: block_idx as u16,
                light_emission: emission,
                light_dampening: dampening,
                can_occlude,
                air,
            });
        }
    }
    debug_assert_eq!(table.len(), STATE_COUNT as usize);
    table.into_boxed_slice()
}

fn state_table() -> &'static [StateMeta] {
    STATE_TABLE.get_or_init(build_state_table)
}

fn block_lookup_map() -> &'static IndexMap<&'static str, u16> {
    BLOCK_BY_NAME.get_or_init(|| {
        let mut map = IndexMap::with_capacity(BLOCKS.len());
        for (idx, &name) in BLOCK.entries.iter().enumerate() {
            map.insert(name, idx as u16);
        }
        map
    })
}

fn decode_props_slice(prop_indices: &[u8], mut offset: u32) -> Vec<(&'static str, &'static str)> {
    let mut out = vec![("", ""); prop_indices.len()];
    for (pos, &pidx) in prop_indices.iter().enumerate().rev() {
        let prop = &PROPERTIES[pidx as usize];
        let count = prop.values.len() as u32;
        let v_idx = (offset % count) as usize;
        offset /= count;
        out[pos] = (prop.name, prop.values[v_idx]);
    }
    out
}

fn prop_value<'a>(props: &[(&str, &'a str)], key: &str) -> Option<&'a str> {
    props.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

fn compute_emission(bare: &str, props: &[(&str, &str)], lit: bool) -> u8 {
    match bare {
        "beacon"
        | "conduit"
        | "end_gateway"
        | "end_portal"
        | "fire"
        | "glowstone"
        | "jack_o_lantern"
        | "lava"
        | "lantern"
        | "ochre_froglight"
        | "verdant_froglight"
        | "pearlescent_froglight"
        | "sea_lantern"
        | "shroomlight"
        | "copper_lantern" => 15,
        "torch" | "wall_torch" | "end_rod" | "copper_torch" | "copper_wall_torch" => 14,
        "copper_bulb"
        | "exposed_copper_bulb"
        | "weathered_copper_bulb"
        | "oxidized_copper_bulb"
        | "waxed_copper_bulb"
        | "waxed_exposed_copper_bulb"
        | "waxed_weathered_copper_bulb"
        | "waxed_oxidized_copper_bulb" => {
            if !lit {
                0
            } else if bare.contains("oxidized") {
                4
            } else if bare.contains("weathered") {
                8
            } else if bare.contains("exposed") {
                12
            } else {
                15
            }
        }
        "redstone_lamp" => {
            if lit {
                15
            } else {
                0
            }
        }
        "furnace" | "smoker" | "blast_furnace" => {
            if lit {
                13
            } else {
                0
            }
        }
        "campfire" => {
            if lit {
                15
            } else {
                0
            }
        }
        "soul_campfire" => {
            if lit {
                10
            } else {
                0
            }
        }
        "soul_lantern" | "soul_torch" | "soul_wall_torch" | "soul_fire" | "crying_obsidian" => 10,
        "enchanting_table" | "ender_chest" | "glow_lichen" | "sculk_catalyst" => 7,
        "redstone_torch" | "redstone_wall_torch" => {
            if lit {
                7
            } else {
                0
            }
        }
        "amethyst_cluster" => 5,
        "large_amethyst_bud" => 4,
        "magma_block" => 3,
        "medium_amethyst_bud" => 2,
        "small_amethyst_bud" | "brown_mushroom" | "dragon_egg" | "brewing_stand" => 1,
        "sea_pickle" => {
            let count = prop_value(props, "pickles")
                .and_then(|s| s.parse::<u8>().ok())
                .unwrap_or(1);
            if prop_value(props, "waterlogged") == Some("false") {
                0
            } else {
                (3 * count + 3).min(15)
            }
        }
        _ if bare.ends_with("candle") => {
            if lit {
                let c = prop_value(props, "candles")
                    .and_then(|s| s.parse::<u8>().ok())
                    .unwrap_or(1);
                (3 * c).min(15)
            } else {
                0
            }
        }
        _ if bare.ends_with("candle_cake") => {
            if lit {
                3
            } else {
                0
            }
        }
        "respawn_anchor" => {
            let charges = prop_value(props, "charges")
                .and_then(|s| s.parse::<u8>().ok())
                .unwrap_or(0);
            match charges {
                0 => 0,
                1 => 3,
                2 => 7,
                3 => 11,
                _ => 15,
            }
        }
        "light" => prop_value(props, "level")
            .and_then(|s| s.parse::<u8>().ok())
            .unwrap_or(15),
        _ => 0,
    }
}

fn compute_opacity(bare: &str, props: &[(&str, &str)], air: bool) -> (u8, bool) {
    if air {
        return (0, false);
    }
    if bare == "tinted_glass" {
        return (15, false);
    }
    if bare == "water"
        || bare == "ice"
        || bare == "frosted_ice"
        || bare.ends_with("leaves")
        || bare == "cobweb"
    {
        return (1, false);
    }
    if bare == "lava"
        || bare.contains("glass")
        || bare == "barrier"
        || bare == "light"
        || bare.ends_with("torch")
        || bare.ends_with("lantern")
        || bare.ends_with("candle")
        || bare.ends_with("sapling")
        || bare.ends_with("fence")
        || bare.ends_with("fence_gate")
        || bare.ends_with("wall")
        || bare.ends_with("door")
        || bare.ends_with("trapdoor")
        || bare.ends_with("button")
        || bare.ends_with("pressure_plate")
        || bare.ends_with("sign")
        || bare.ends_with("banner")
        || bare.ends_with("carpet")
        || bare.ends_with("bed")
        || bare.ends_with("stairs")
        || bare.ends_with("pane")
        || bare == "iron_bars"
        || bare == "chest"
        || bare == "trapped_chest"
        || bare == "ender_chest"
        || bare == "ladder"
        || bare == "snow"
        || bare == "short_grass"
        || bare == "tall_grass"
        || bare == "fern"
        || bare == "large_fern"
        || bare == "dead_bush"
        || bare == "dandelion"
        || bare == "poppy"
        || bare == "vine"
        || bare == "sugar_cane"
        || bare == "rail"
        || bare == "powered_rail"
        || bare == "detector_rail"
        || bare == "activator_rail"
        || bare == "campfire"
        || bare == "soul_campfire"
        || bare == "end_rod"
        || bare == "chain"
        || bare == "enchanting_table"
    {
        return (0, false);
    }
    if bare.ends_with("slab") {
        let is_double = prop_value(props, "type") == Some("double");
        return if is_double { (15, true) } else { (0, false) };
    }
    (15, true)
}

#[inline]
pub fn state_meta(state: u16) -> StateMeta {
    let tab = state_table();
    tab.get(usize::from(state)).copied().unwrap_or(tab[0])
}

#[inline]
pub fn light_emission(state: u16) -> u8 {
    state_meta(state).light_emission
}

#[inline]
pub fn light_dampening(state: u16) -> u8 {
    state_meta(state).light_dampening
}

#[inline]
pub fn can_occlude(state: u16) -> bool {
    state_meta(state).can_occlude
}

#[inline]
pub fn is_air(state: u16) -> bool {
    state_meta(state).air
}

pub fn default_state_by_name(name: &str) -> Option<u16> {
    let full = if name.contains(':') {
        name.to_string()
    } else {
        format!("minecraft:{name}")
    };
    let &block_id = block_lookup_map().get(full.as_str())?;
    Some(BLOCKS[usize::from(block_id)].default_state as u16)
}

pub fn block_name(state: u16) -> &'static str {
    let bid = state_meta(state).block_id;
    BLOCK.name(i32::from(bid)).unwrap_or("minecraft:air")
}

/// Decodes `state` into `(block_name, [(prop_name, prop_value)])` for Anvil palette serialization.
pub fn encode_state_nbt(state: u16) -> CompoundTag {
    let bid = state_meta(state).block_id as usize;
    let block = &BLOCKS[bid];
    let name = BLOCK.name(bid as i32).unwrap_or("minecraft:air");
    let mut tag = CompoundTag::new();
    tag.insert("Name", Tag::String(JavaString::from(name)));
    if !block.properties.is_empty() {
        let props = decode_props_slice(block.properties, u32::from(state) - block.first_state);
        let mut ptag = CompoundTag::new();
        for (k, v) in props {
            ptag.insert(k, Tag::String(JavaString::from(v)));
        }
        tag.insert("Properties", Tag::Compound(ptag));
    }
    tag
}

/// Resolves an Anvil palette `{ Name, Properties }` compound back to a runtime `state_id: u16`.
pub fn decode_state_nbt(tag: &CompoundTag) -> Option<u16> {
    let raw_name = match tag.get("Name") {
        Some(Tag::String(s)) => s.as_str()?.to_string(),
        _ => return None,
    };
    let full_name = if raw_name.contains(':') {
        raw_name
    } else {
        format!("minecraft:{raw_name}")
    };
    let &bid = block_lookup_map().get(full_name.as_str())?;
    let block = &BLOCKS[usize::from(bid)];
    if block.properties.is_empty() {
        return Some(block.default_state as u16);
    }

    let props_tag = match tag.get("Properties") {
        Some(Tag::Compound(c)) => Some(c),
        _ => None,
    };
    let defaults = decode_props_slice(block.properties, block.default_state - block.first_state);
    let mut offset = 0u32;
    for (idx, &pidx) in block.properties.iter().enumerate() {
        let prop = &PROPERTIES[pidx as usize];
        let desired = props_tag
            .and_then(|pt| match pt.get(prop.name) {
                Some(Tag::String(s)) => s.as_str(),
                _ => None,
            })
            .unwrap_or(defaults[idx].1);
        let val_idx = prop
            .values
            .iter()
            .position(|&v| v == desired)
            .unwrap_or_else(|| {
                prop.values
                    .iter()
                    .position(|&v| v == defaults[idx].1)
                    .unwrap_or(0)
            });
        offset = offset * (prop.values.len() as u32) + (val_idx as u32);
    }
    Some((block.first_state + offset) as u16)
}

pub fn block_default_state(state: u16) -> u16 {
    let bid = state_meta(state).block_id as usize;
    BLOCKS[bid].default_state as u16
}

pub fn get_state_property(state: u16, prop_name: &str) -> Option<&'static str> {
    let bid = state_meta(state).block_id as usize;
    let block = &BLOCKS[bid];
    if block.properties.is_empty() {
        return None;
    }
    let props = decode_props_slice(block.properties, u32::from(state) - block.first_state);
    props
        .into_iter()
        .find(|(k, _)| *k == prop_name)
        .map(|(_, v)| v)
}

pub fn with_state_property(state: u16, prop_name: &str, value: &str) -> Option<u16> {
    let bid = state_meta(state).block_id as usize;
    let block = &BLOCKS[bid];
    if block.properties.is_empty() {
        return None;
    }
    let mut cur = decode_props_slice(block.properties, u32::from(state) - block.first_state);
    let mut found = false;
    for (k, v) in &mut cur {
        if *k == prop_name {
            *v = value;
            found = true;
        }
    }
    if !found {
        return None;
    }
    let mut offset = 0u32;
    for (idx, &pidx) in block.properties.iter().enumerate() {
        let prop = &PROPERTIES[pidx as usize];
        let val_idx = prop.values.iter().position(|&v| v == cur[idx].1)?;
        offset = offset * (prop.values.len() as u32) + (val_idx as u32);
    }
    Some((block.first_state + offset) as u16)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    None,
    Pickaxe,
    Axe,
    Shovel,
    Hoe,
    Shears,
    Sword,
}

#[derive(Debug, Clone, Copy)]
pub struct BlockBehaviour {
    /// `< 0.0` means unbreakable (bedrock, barrier, command_block, end_portal_frame).
    pub hardness: f32,
    pub explosion_resistance: f32,
    pub requires_correct_tool: bool,
    pub tool_kind: ToolKind,
    /// `0=hand/wood, 1=stone/gold, 2=iron, 3=diamond`.
    pub min_harvest_tier: u8,
    pub replaceable: bool,
    pub is_fluid: bool,
    pub has_gravity: bool,
    pub solid_blocking: bool,
    pub block_entity_type: Option<&'static str>,
}

pub fn block_behaviour(state: u16) -> BlockBehaviour {
    let name = block_name(state);
    let bare = name.strip_prefix("minecraft:").unwrap_or(name);
    if is_air(state) {
        return BlockBehaviour {
            hardness: 0.0,
            explosion_resistance: 0.0,
            requires_correct_tool: false,
            tool_kind: ToolKind::None,
            min_harvest_tier: 0,
            replaceable: true,
            is_fluid: false,
            has_gravity: false,
            solid_blocking: false,
            block_entity_type: None,
        };
    }

    let block_entity_type = match bare {
        "chest" => Some("minecraft:chest"),
        "trapped_chest" => Some("minecraft:trapped_chest"),
        "furnace" => Some("minecraft:furnace"),
        "blast_furnace" => Some("minecraft:blast_furnace"),
        "smoker" => Some("minecraft:smoker"),
        "dispenser" => Some("minecraft:dispenser"),
        "dropper" => Some("minecraft:dropper"),
        "ender_chest" => Some("minecraft:ender_chest"),
        "hopper" => Some("minecraft:hopper"),
        "barrel" => Some("minecraft:barrel"),
        "comparator" => Some("minecraft:comparator"),
        "moving_piston" => Some("minecraft:piston"),
        _ if bare.ends_with("hanging_sign") => Some("minecraft:hanging_sign"),
        _ if bare.ends_with("_sign") => Some("minecraft:sign"),
        _ => None,
    };

    if matches!(bare, "water" | "lava") {
        return BlockBehaviour {
            hardness: 100.0,
            explosion_resistance: 100.0,
            requires_correct_tool: false,
            tool_kind: ToolKind::None,
            min_harvest_tier: 0,
            replaceable: true,
            is_fluid: true,
            has_gravity: false,
            solid_blocking: false,
            block_entity_type: None,
        };
    }

    if matches!(
        bare,
        "bedrock"
            | "barrier"
            | "command_block"
            | "chain_command_block"
            | "repeating_command_block"
            | "end_portal"
            | "end_portal_frame"
            | "end_gateway"
            | "jigsaw"
            | "structure_block"
            | "reinforced_deepslate"
    ) {
        let hard = if bare == "reinforced_deepslate" {
            55.0
        } else {
            -1.0
        };
        return BlockBehaviour {
            hardness: hard,
            explosion_resistance: if hard < 0.0 { 3_600_000.0 } else { 1200.0 },
            requires_correct_tool: false,
            tool_kind: ToolKind::Pickaxe,
            min_harvest_tier: 0,
            replaceable: false,
            is_fluid: false,
            has_gravity: false,
            solid_blocking: true,
            block_entity_type,
        };
    }

    let (
        hardness,
        resistance,
        requires_correct_tool,
        tool_kind,
        min_tier,
        replaceable,
        has_gravity,
    ) = match bare {
        "short_grass" | "tall_grass" | "fern" | "large_fern" | "dead_bush" | "vine"
        | "glow_lichen" | "fire" | "soul_fire" => {
            (0.0, 0.0, false, ToolKind::Shears, 0, true, false)
        }
        "snow" => (0.1, 0.1, true, ToolKind::Shovel, 0, true, false),
        "obsidian" | "crying_obsidian" | "respawn_anchor" | "ancient_debris"
        | "netherite_block" => (50.0, 1200.0, true, ToolKind::Pickaxe, 3, false, false),
        "diamond_ore"
        | "deepslate_diamond_ore"
        | "gold_ore"
        | "deepslate_gold_ore"
        | "emerald_ore"
        | "deepslate_emerald_ore"
        | "redstone_ore"
        | "deepslate_redstone_ore"
        | "diamond_block"
        | "emerald_block"
        | "gold_block" => (
            if bare.ends_with("_block") { 5.0 } else { 3.0 },
            6.0,
            true,
            ToolKind::Pickaxe,
            2,
            false,
            false,
        ),
        "iron_ore"
        | "deepslate_iron_ore"
        | "copper_ore"
        | "deepslate_copper_ore"
        | "lapis_ore"
        | "deepslate_lapis_ore"
        | "iron_block"
        | "copper_block"
        | "lapis_block" => (
            if bare.ends_with("_block") { 5.0 } else { 3.0 },
            6.0,
            true,
            ToolKind::Pickaxe,
            1,
            false,
            false,
        ),
        "coal_ore" | "deepslate_coal_ore" | "coal_block" | "iron_bars" | "iron_door"
        | "iron_trapdoor" | "anvil" | "chipped_anvil" | "damaged_anvil" => {
            (5.0, 6.0, true, ToolKind::Pickaxe, 0, false, false)
        }
        "stone"
        | "cobblestone"
        | "stone_bricks"
        | "deepslate"
        | "cobbled_deepslate"
        | "netherrack"
        | "end_stone"
        | "basalt"
        | "blackstone"
        | "bricks"
        | "furnace"
        | "blast_furnace"
        | "smoker"
        | "dispenser"
        | "dropper"
        | "hopper"
        | "cauldron"
        | "water_cauldron"
        | "lava_cauldron"
        | "powder_snow_cauldron" => {
            let h = if bare == "netherrack" {
                0.4
            } else if bare == "stone" {
                1.5
            } else if bare.contains("deepslate") || bare == "end_stone" {
                3.0
            } else {
                2.0
            };
            (h, 6.0, true, ToolKind::Pickaxe, 0, false, false)
        }
        "sand" | "red_sand" | "gravel" => (0.5, 0.5, false, ToolKind::Shovel, 0, false, true),
        _ if bare.ends_with("_concrete_powder") => {
            (0.5, 0.5, false, ToolKind::Shovel, 0, false, true)
        }
        "grass_block" => (0.6, 0.6, false, ToolKind::Shovel, 0, false, false),
        "dirt" | "coarse_dirt" | "podzol" | "mycelium" | "farmland" | "dirt_path" | "clay" => {
            (0.5, 0.5, false, ToolKind::Shovel, 0, false, false)
        }
        "snow_block" => (0.2, 0.2, false, ToolKind::Shovel, 0, false, false),
        "chest" | "trapped_chest" | "barrel" | "crafting_table" => {
            (2.5, 2.5, false, ToolKind::Axe, 0, false, false)
        }
        _ if bare.ends_with("_log")
            || bare.ends_with("_wood")
            || bare.ends_with("_stem")
            || bare.ends_with("_hyphae")
            || bare.ends_with("_planks")
            || bare.ends_with("_door")
            || bare.ends_with("_trapdoor")
            || bare.ends_with("_fence")
            || bare.ends_with("_fence_gate")
            || bare.ends_with("_sign")
            || bare.ends_with("_stairs")
            || bare.ends_with("_slab") =>
        {
            let h = if bare.ends_with("_door") || bare.ends_with("_trapdoor") {
                3.0
            } else {
                2.0
            };
            let tool = if bare.contains("stone")
                || bare.contains("brick")
                || bare.contains("cobble")
                || bare.contains("quartz")
                || bare.contains("sandstone")
                || bare.contains("granite")
                || bare.contains("diorite")
                || bare.contains("andesite")
                || bare.contains("deepslate")
            {
                ToolKind::Pickaxe
            } else {
                ToolKind::Axe
            };
            (h, 3.0, false, tool, 0, false, false)
        }
        _ if bare.ends_with("leaves") => (0.2, 0.2, false, ToolKind::Hoe, 0, false, false),
        _ if bare.ends_with("wool") => (0.8, 0.8, false, ToolKind::Shears, 0, false, false),
        _ if bare.contains("glass") => (0.3, 0.3, false, ToolKind::None, 0, false, false),
        "tnt"
        | "torch"
        | "wall_torch"
        | "soul_torch"
        | "soul_wall_torch"
        | "redstone_torch"
        | "redstone_wall_torch"
        | "copper_torch"
        | "copper_wall_torch"
        | "wheat"
        | "carrots"
        | "potatoes"
        | "beetroots"
        | "sugar_cane"
        | "redstone_wire"
        | "lever"
        | "repeater"
        | "comparator"
        | "dandelion"
        | "poppy" => (0.0, 0.0, false, ToolKind::None, 0, false, false),
        _ if bare.ends_with("_sapling")
            || bare.ends_with("_carpet")
            || bare.ends_with("_button")
            || bare.ends_with("_pressure_plate") =>
        {
            (0.0, 0.0, false, ToolKind::None, 0, false, false)
        }
        "ice" => (0.5, 0.5, false, ToolKind::Pickaxe, 0, false, false),
        "glowstone" | "sea_lantern" => (0.3, 0.3, false, ToolKind::None, 0, false, false),
        _ => (1.5, 3.0, false, ToolKind::None, 0, false, false),
    };

    let solid_blocking = !is_air(state)
        && !matches!(
            bare,
            "water"
                | "lava"
                | "torch"
                | "wall_torch"
                | "soul_torch"
                | "soul_wall_torch"
                | "redstone_torch"
                | "redstone_wall_torch"
                | "copper_torch"
                | "copper_wall_torch"
                | "short_grass"
                | "tall_grass"
                | "fern"
                | "large_fern"
                | "dead_bush"
                | "dandelion"
                | "poppy"
                | "wheat"
                | "carrots"
                | "potatoes"
                | "beetroots"
                | "sugar_cane"
                | "vine"
                | "rail"
                | "powered_rail"
                | "detector_rail"
                | "activator_rail"
                | "lever"
                | "redstone_wire"
                | "repeater"
                | "comparator"
                | "piston_head"
                | "moving_piston"
                | "daylight_detector"
        )
        && !(matches!(bare, "piston" | "sticky_piston")
            && get_state_property(state, "extended") == Some("true"))
        && !bare.ends_with("_sapling")
        && !bare.ends_with("_button")
        && !bare.ends_with("_pressure_plate")
        && !bare.ends_with("_sign")
        && !bare.ends_with("hanging_sign");

    BlockBehaviour {
        hardness,
        explosion_resistance: resistance,
        requires_correct_tool,
        tool_kind,
        min_harvest_tier: min_tier,
        replaceable,
        is_fluid: false,
        has_gravity,
        solid_blocking,
        block_entity_type,
    }
}

pub fn collision_shape(state: u16) -> VoxelShape {
    let name = block_name(state);
    let bare = name.strip_prefix("minecraft:").unwrap_or(name);
    if is_air(state) || matches!(bare, "water" | "lava" | "moving_piston") {
        return VoxelShape::empty();
    }
    if matches!(bare, "repeater" | "comparator") {
        return VoxelShape::from_pixels(0.0, 0.0, 0.0, 16.0, 2.0, 16.0);
    }
    if matches!(
        bare,
        "torch"
            | "wall_torch"
            | "soul_torch"
            | "soul_wall_torch"
            | "redstone_torch"
            | "redstone_wall_torch"
            | "copper_torch"
            | "copper_wall_torch"
            | "short_grass"
            | "tall_grass"
            | "fern"
            | "large_fern"
            | "dead_bush"
            | "dandelion"
            | "poppy"
            | "wheat"
            | "carrots"
            | "potatoes"
            | "beetroots"
            | "sugar_cane"
            | "vine"
            | "rail"
            | "powered_rail"
            | "detector_rail"
            | "activator_rail"
            | "lever"
            | "redstone_wire"
            | "cobweb"
    ) || bare.ends_with("_sapling")
        || bare.ends_with("_button")
        || bare.ends_with("_pressure_plate")
        || bare.ends_with("_sign")
        || bare.ends_with("_banner")
    {
        return VoxelShape::empty();
    }

    if bare.ends_with("_slab") {
        return match get_state_property(state, "type") {
            Some("top") => VoxelShape::from_pixels(0.0, 8.0, 0.0, 16.0, 16.0, 16.0),
            Some("double") => VoxelShape::full_cube(),
            _ => VoxelShape::from_pixels(0.0, 0.0, 0.0, 16.0, 8.0, 16.0),
        };
    }
    if bare.ends_with("_carpet") {
        return VoxelShape::from_pixels(0.0, 0.0, 0.0, 16.0, 1.0, 16.0);
    }
    if bare == "snow" {
        let layers: f64 = get_state_property(state, "layers")
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(1.0);
        return if layers <= 1.0 {
            VoxelShape::empty()
        } else {
            VoxelShape::from_pixels(0.0, 0.0, 0.0, 16.0, (layers - 1.0) * 2.0, 16.0)
        };
    }
    if matches!(bare, "chest" | "trapped_chest" | "ender_chest") {
        return VoxelShape::from_pixels(1.0, 0.0, 1.0, 15.0, 14.0, 15.0);
    }
    if bare.ends_with("_fence") || bare.ends_with("_wall") {
        return VoxelShape::from_pixels(4.0, 0.0, 4.0, 12.0, 24.0, 12.0);
    }
    if bare.ends_with("_fence_gate") {
        if get_state_property(state, "open") == Some("true") {
            return VoxelShape::empty();
        }
        return VoxelShape::from_pixels(0.0, 0.0, 6.0, 16.0, 24.0, 10.0);
    }
    if bare.ends_with("_trapdoor") {
        let open = get_state_property(state, "open") == Some("true");
        let half = get_state_property(state, "half");
        if open {
            return match get_state_property(state, "facing") {
                Some("north") => VoxelShape::from_pixels(0.0, 0.0, 13.0, 16.0, 16.0, 16.0),
                Some("south") => VoxelShape::from_pixels(0.0, 0.0, 0.0, 16.0, 16.0, 3.0),
                Some("west") => VoxelShape::from_pixels(13.0, 0.0, 0.0, 16.0, 16.0, 16.0),
                _ => VoxelShape::from_pixels(0.0, 0.0, 0.0, 3.0, 16.0, 16.0),
            };
        }
        return if half == Some("top") {
            VoxelShape::from_pixels(0.0, 13.0, 0.0, 16.0, 16.0, 16.0)
        } else {
            VoxelShape::from_pixels(0.0, 0.0, 0.0, 16.0, 3.0, 16.0)
        };
    }
    if bare.ends_with("_door") {
        let open = get_state_property(state, "open") == Some("true");
        let facing = get_state_property(state, "facing").unwrap_or("north");
        if open {
            return VoxelShape::from_pixels(0.0, 0.0, 0.0, 3.0, 16.0, 16.0);
        }
        return match facing {
            "south" => VoxelShape::from_pixels(0.0, 0.0, 0.0, 16.0, 16.0, 3.0),
            "west" => VoxelShape::from_pixels(13.0, 0.0, 0.0, 16.0, 16.0, 16.0),
            "east" => VoxelShape::from_pixels(0.0, 0.0, 0.0, 3.0, 16.0, 16.0),
            _ => VoxelShape::from_pixels(0.0, 0.0, 13.0, 16.0, 16.0, 16.0),
        };
    }
    if bare.ends_with("_stairs") {
        let half = get_state_property(state, "half");
        let (base_y0, base_y1, step_y0, step_y1) = if half == Some("top") {
            (8.0, 16.0, 0.0, 8.0)
        } else {
            (0.0, 8.0, 8.0, 16.0)
        };
        let step_box = match get_state_property(state, "facing") {
            Some("south") => [0.0, step_y0 / 16.0, 0.5, 1.0, step_y1 / 16.0, 1.0],
            Some("west") => [0.0, step_y0 / 16.0, 0.0, 0.5, step_y1 / 16.0, 1.0],
            Some("east") => [0.5, step_y0 / 16.0, 0.0, 1.0, step_y1 / 16.0, 1.0],
            _ => [0.0, step_y0 / 16.0, 0.0, 1.0, step_y1 / 16.0, 0.5],
        };
        return VoxelShape::from_boxes(vec![
            [0.0, base_y0 / 16.0, 0.0, 1.0, base_y1 / 16.0, 1.0],
            step_box,
        ]);
    }
    if matches!(bare, "farmland" | "dirt_path") {
        return VoxelShape::from_pixels(0.0, 0.0, 0.0, 16.0, 15.0, 16.0);
    }
    if bare.ends_with("_bed") {
        return VoxelShape::from_pixels(0.0, 0.0, 0.0, 16.0, 9.0, 16.0);
    }

    VoxelShape::full_cube()
}

pub fn outline_shape(state: u16) -> VoxelShape {
    let col = collision_shape(state);
    if !col.is_empty() {
        return col;
    }
    if is_air(state) {
        return VoxelShape::empty();
    }
    let name = block_name(state);
    let bare = name.strip_prefix("minecraft:").unwrap_or(name);
    if matches!(bare, "water" | "lava") {
        return VoxelShape::empty();
    }
    if bare.ends_with("torch") {
        return VoxelShape::from_pixels(6.0, 0.0, 6.0, 10.0, 10.0, 10.0);
    }
    VoxelShape::from_pixels(2.0, 0.0, 2.0, 14.0, 12.0, 14.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushReaction {
    Normal,
    Destroy,
    Block,
    Ignore,
    PushOnly,
}

#[inline]
pub fn block_registry_id(state: u16) -> i32 {
    state_table()
        .get(state as usize)
        .map_or(0, |m| i32::from(m.block_id))
}

pub fn push_reaction(state: u16) -> PushReaction {
    let bare = block_name(state).strip_prefix("minecraft:").unwrap_or("");
    if is_air(state) || bare == "moving_piston" {
        return PushReaction::Normal;
    }
    if matches!(
        bare,
        "obsidian"
            | "crying_obsidian"
            | "bedrock"
            | "barrier"
            | "command_block"
            | "chain_command_block"
            | "repeating_command_block"
            | "end_portal"
            | "end_portal_frame"
            | "end_gateway"
            | "nether_portal"
            | "respawn_anchor"
            | "reinforced_deepslate"
            | "lodestone"
            | "piston_head"
            | "chest"
            | "trapped_chest"
            | "furnace"
            | "blast_furnace"
            | "smoker"
            | "dispenser"
            | "dropper"
            | "hopper"
            | "barrel"
            | "ender_chest"
            | "spawner"
    ) || bare.ends_with("_sign")
        || bare.ends_with("_banner")
    {
        return PushReaction::Block;
    }
    if matches!(bare, "piston" | "sticky_piston") {
        return if get_state_property(state, "extended") == Some("true") {
            PushReaction::Block
        } else {
            PushReaction::Normal
        };
    }
    if matches!(
        bare,
        "water"
            | "lava"
            | "torch"
            | "wall_torch"
            | "soul_torch"
            | "soul_wall_torch"
            | "redstone_torch"
            | "redstone_wall_torch"
            | "copper_torch"
            | "copper_wall_torch"
            | "redstone_wire"
            | "repeater"
            | "comparator"
            | "lever"
            | "short_grass"
            | "tall_grass"
            | "fern"
            | "large_fern"
            | "dead_bush"
            | "dandelion"
            | "poppy"
            | "wheat"
            | "carrots"
            | "potatoes"
            | "beetroots"
            | "sugar_cane"
            | "fire"
            | "soul_fire"
            | "snow"
            | "cobweb"
            | "melon"
            | "pumpkin"
            | "jack_o_lantern"
            | "carved_pumpkin"
    ) || bare.ends_with("_button")
        || bare.ends_with("_pressure_plate")
        || bare.ends_with("_door")
        || bare.ends_with("_carpet")
        || bare.ends_with("_sapling")
        || bare.ends_with("_bed")
    {
        return PushReaction::Destroy;
    }
    if bare.ends_with("_glazed_terracotta") {
        return PushReaction::PushOnly;
    }
    PushReaction::Normal
}

pub fn is_redstone_conductor(state: u16) -> bool {
    let bare = block_name(state).strip_prefix("minecraft:").unwrap_or("");
    if is_air(state) {
        return false;
    }
    if !block_behaviour(state).solid_blocking {
        return false;
    }
    if matches!(
        bare,
        "redstone_block"
            | "obsidian"
            | "glowstone"
            | "sea_lantern"
            | "ice"
            | "packed_ice"
            | "blue_ice"
            | "slime_block"
            | "honey_block"
            | "tnt"
            | "piston"
            | "sticky_piston"
            | "observer"
            | "hopper"
            | "cauldron"
            | "water_cauldron"
            | "lava_cauldron"
            | "powder_snow_cauldron"
            | "farmland"
            | "dirt_path"
            | "chest"
            | "trapped_chest"
            | "ender_chest"
            | "spawner"
    ) || bare.contains("glass")
        || bare.ends_with("leaves")
        || bare.ends_with("_slab")
        || bare.ends_with("_stairs")
        || bare.ends_with("_fence")
        || bare.ends_with("_wall")
        || bare.ends_with("_fence_gate")
        || bare.ends_with("_door")
        || bare.ends_with("_trapdoor")
        || bare.ends_with("_bed")
    {
        return false;
    }
    true
}

pub fn is_signal_source(state: u16) -> bool {
    let bare = block_name(state).strip_prefix("minecraft:").unwrap_or("");
    matches!(
        bare,
        "redstone_block"
            | "redstone_torch"
            | "redstone_wall_torch"
            | "redstone_wire"
            | "lever"
            | "repeater"
            | "comparator"
            | "observer"
            | "target"
            | "trapped_chest"
            | "lectern"
            | "daylight_detector"
            | "detector_rail"
            | "lightning_rod"
    ) || bare.ends_with("_button")
        || bare.ends_with("_pressure_plate")
}

pub fn is_diode(state: u16) -> bool {
    let bare = block_name(state).strip_prefix("minecraft:").unwrap_or("");
    matches!(bare, "repeater" | "comparator")
}

pub fn is_washable_by_fluid(state: u16) -> bool {
    if is_air(state) {
        return true;
    }
    let bare = block_name(state).strip_prefix("minecraft:").unwrap_or("");
    matches!(
        bare,
        "torch"
            | "wall_torch"
            | "soul_torch"
            | "soul_wall_torch"
            | "redstone_torch"
            | "redstone_wall_torch"
            | "copper_torch"
            | "copper_wall_torch"
            | "redstone_wire"
            | "repeater"
            | "comparator"
            | "lever"
            | "short_grass"
            | "tall_grass"
            | "fern"
            | "large_fern"
            | "dead_bush"
            | "dandelion"
            | "poppy"
            | "wheat"
            | "carrots"
            | "potatoes"
            | "beetroots"
            | "sugar_cane"
            | "snow"
            | "cobweb"
            | "fire"
            | "soul_fire"
    ) || bare.ends_with("_button")
        || bare.ends_with("_carpet")
        || bare.ends_with("_sapling")
        || bare.ends_with("_pressure_plate")
        || bare.ends_with("rail")
}
