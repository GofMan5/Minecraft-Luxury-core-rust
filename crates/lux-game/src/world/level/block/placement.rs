//! port: net.minecraft.world.item.BlockItem @26.3
//!
//! Block placement state computation (`facing`, `axis`, `half`/`type` slabs, torches, doors,
//! buttons) and direct block interactions (`use_item_on` toggles & menu opening + neighbor checks).

use lux_core::{BlockPos, Direction, ItemStack};

use crate::world::level::block_state_props::{
    block_behaviour, block_name, default_state_by_name, get_state_property, is_air,
    with_state_property,
};

#[derive(Debug, Clone)]
pub enum InteractOutcome {
    Pass,
    ToggleState {
        new_state: u16,
        sound: &'static str,
    },
    OpenScreen {
        kind: BlockScreenKind,
        pos: BlockPos,
    },
    OpenSign {
        pos: BlockPos,
    },
    SetLevelCauldron(u16),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockScreenKind {
    Crafting,
    Chest { double_pos: Option<BlockPos> },
    Furnace,
    BlastFurnace,
    Smoker,
    Dispenser,
    EnchantingTable,
    Anvil,
    BrewingStand,
    Hopper,
    Stonecutter,
    SmithingTable,
}

pub fn facing_from_yaw(yaw: f32) -> Direction {
    let rot = (lux_jcompat::mth::floor(f64::from(yaw) * 4.0 / 360.0 + 0.5)) & 3;
    match rot {
        0 => Direction::South,
        1 => Direction::West,
        2 => Direction::North,
        _ => Direction::East,
    }
}

pub fn nearest_looking_direction(yaw: f32, pitch: f32) -> Direction {
    if pitch < -45.0 {
        Direction::Up
    } else if pitch > 45.0 {
        Direction::Down
    } else {
        facing_from_yaw(yaw)
    }
}

fn dir_name(d: Direction) -> &'static str {
    match d {
        Direction::Down => "down",
        Direction::Up => "up",
        Direction::North => "north",
        Direction::South => "south",
        Direction::West => "west",
        Direction::East => "east",
    }
}

fn axis_name(axis: lux_core::Axis) -> &'static str {
    match axis {
        lux_core::Axis::X => "x",
        lux_core::Axis::Y => "y",
        lux_core::Axis::Z => "z",
    }
}

/// Computes what block state `held` places when right-clicked at `hit_pos` on `face`, returning
/// `(target_pos, new_state)`. Returns `None` if `held` is not a placeable block item.
pub fn compute_placement(
    held: &ItemStack,
    hit_pos: BlockPos,
    face: Direction,
    click_y: f32,
    player_yaw: f32,
    player_pitch: f32,
    state_at: &dyn Fn(BlockPos) -> u16,
) -> Option<(BlockPos, u16)> {
    if held.is_empty() {
        return None;
    }
    let id_str = held.id.to_string();
    let bare = id_str.strip_prefix("minecraft:").unwrap_or(&id_str);
    let hit_state = state_at(hit_pos);
    let hit_bare = block_name(hit_state)
        .strip_prefix("minecraft:")
        .unwrap_or("");

    // Clicking an existing matching half-slab merges it into a `double` slab in place!
    if bare.ends_with("_slab") && hit_bare == bare {
        let cur_type = get_state_property(hit_state, "type").unwrap_or("bottom");
        if ((cur_type == "bottom" && face == Direction::Up)
            || (cur_type == "top" && face == Direction::Down))
            && let Some(double) = with_state_property(hit_state, "type", "double")
        {
            return Some((hit_pos, double));
        }
    }

    let place_pos = if block_behaviour(hit_state).replaceable {
        hit_pos
    } else {
        hit_pos.relative(face)
    };
    let existing = state_at(place_pos);
    if !block_behaviour(existing).replaceable {
        return None;
    }

    // Special block-item name mappings (`torch` on horizontal face -> `wall_torch`, etc.)
    if bare == "torch" || bare == "soul_torch" || bare == "redstone_torch" || bare == "copper_torch"
    {
        if face == Direction::Down {
            return None;
        }
        if face != Direction::Up {
            let wall_name = match bare {
                "soul_torch" => "minecraft:soul_wall_torch",
                "redstone_torch" => "minecraft:redstone_wall_torch",
                "copper_torch" => "minecraft:copper_wall_torch",
                _ => "minecraft:wall_torch",
            };
            let st = default_state_by_name(wall_name)?;
            return with_state_property(st, "facing", dir_name(face)).map(|s| (place_pos, s));
        }
    }

    if bare.ends_with("_sign") && !bare.ends_with("hanging_sign") && face != Direction::Up {
        if face == Direction::Down {
            return None;
        }
        let wall_name = format!("minecraft:{}_wall_sign", bare.trim_end_matches("_sign"));
        if let Some(st) = default_state_by_name(&wall_name) {
            return with_state_property(st, "facing", dir_name(face)).map(|s| (place_pos, s));
        }
    }

    let mut st = match bare {
        "water_bucket" => default_state_by_name("minecraft:water")?,
        "lava_bucket" => default_state_by_name("minecraft:lava")?,
        "wheat_seeds" => default_state_by_name("minecraft:wheat")?,
        "carrot" => default_state_by_name("minecraft:carrots")?,
        "potato" => default_state_by_name("minecraft:potatoes")?,
        "beetroot_seeds" => default_state_by_name("minecraft:beetroots")?,
        "string" => default_state_by_name("minecraft:tripwire")?,
        "redstone" => default_state_by_name("minecraft:redstone_wire")?,
        _ => default_state_by_name(&id_str)?,
    };

    let look = facing_from_yaw(player_yaw);
    // Face-attached horizontal directional blocks (`lever`, `*_button`)
    let mut face_handled = false;
    if get_state_property(st, "face").is_some() {
        match face {
            Direction::Up => {
                if let Some(next) = with_state_property(st, "face", "floor") {
                    st = next;
                }
            }
            Direction::Down => {
                if let Some(next) = with_state_property(st, "face", "ceiling") {
                    st = next;
                }
            }
            horizontal => {
                if let Some(next) = with_state_property(st, "face", "wall") {
                    st = next;
                }
                if let Some(next) = with_state_property(st, "facing", dir_name(horizontal)) {
                    st = next;
                    face_handled = true;
                }
            }
        }
    }
    // Axis (logs, wood, quartz pillars, hay_block)
    if get_state_property(st, "axis").is_some()
        && let Some(next) = with_state_property(st, "axis", axis_name(face.get_axis()))
    {
        st = next;
    }
    // Facing (6-way for piston/dispenser/dropper/barrel, looking-dir for observer, else 4-way opposite)
    if !face_handled && get_state_property(st, "facing").is_some() {
        let dir = if bare == "observer" {
            nearest_looking_direction(player_yaw, player_pitch)
        } else if bare == "hopper" {
            match face.get_opposite() {
                Direction::Up => Direction::Down,
                d => d,
            }
        } else if matches!(
            bare,
            "dispenser" | "dropper" | "piston" | "sticky_piston" | "barrel"
        ) {
            nearest_looking_direction(player_yaw, player_pitch).get_opposite()
        } else if bare.ends_with("_stairs")
            || bare == "lever"
            || bare.ends_with("_button")
            || bare.ends_with("_gate")
        {
            look
        } else {
            look.get_opposite()
        };
        if let Some(next) = with_state_property(st, "facing", dir_name(dir)) {
            st = next;
        }
    }
    // Half (`stairs`, `trapdoor`)
    if get_state_property(st, "half").is_some() && !bare.ends_with("_door") {
        let top = face == Direction::Down || (face != Direction::Up && click_y > 0.5);
        if let Some(next) = with_state_property(st, "half", if top { "top" } else { "bottom" }) {
            st = next;
        }
    }
    // Slab `type` (`bottom` vs `top`)
    if bare.ends_with("_slab") && get_state_property(st, "type").is_some() {
        let top = face == Direction::Down || (face != Direction::Up && click_y > 0.5);
        if let Some(next) = with_state_property(st, "type", if top { "top" } else { "bottom" }) {
            st = next;
        }
    }

    Some((place_pos, st))
}

/// Evaluates right-clicking an existing block when player is NOT sneaking (`useWithoutItem`).
pub fn interact_existing_block(pos: BlockPos, state: u16, held: &ItemStack) -> InteractOutcome {
    let name = block_name(state);
    let bare = name.strip_prefix("minecraft:").unwrap_or(name);
    match bare {
        "crafting_table" => InteractOutcome::OpenScreen {
            kind: BlockScreenKind::Crafting,
            pos,
        },
        "chest" | "trapped_chest" => InteractOutcome::OpenScreen {
            kind: BlockScreenKind::Chest { double_pos: None },
            pos,
        },
        "furnace" => InteractOutcome::OpenScreen {
            kind: BlockScreenKind::Furnace,
            pos,
        },
        "blast_furnace" => InteractOutcome::OpenScreen {
            kind: BlockScreenKind::BlastFurnace,
            pos,
        },
        "smoker" => InteractOutcome::OpenScreen {
            kind: BlockScreenKind::Smoker,
            pos,
        },
        "dispenser" | "dropper" => InteractOutcome::OpenScreen {
            kind: BlockScreenKind::Dispenser,
            pos,
        },
        "enchanting_table" => InteractOutcome::OpenScreen {
            kind: BlockScreenKind::EnchantingTable,
            pos,
        },
        "anvil" | "chipped_anvil" | "damaged_anvil" => InteractOutcome::OpenScreen {
            kind: BlockScreenKind::Anvil,
            pos,
        },
        "brewing_stand" => InteractOutcome::OpenScreen {
            kind: BlockScreenKind::BrewingStand,
            pos,
        },
        "hopper" => InteractOutcome::OpenScreen {
            kind: BlockScreenKind::Hopper,
            pos,
        },
        "stonecutter" => InteractOutcome::OpenScreen {
            kind: BlockScreenKind::Stonecutter,
            pos,
        },
        "smithing_table" => InteractOutcome::OpenScreen {
            kind: BlockScreenKind::SmithingTable,
            pos,
        },
        _ if bare.ends_with("_sign") => InteractOutcome::OpenSign { pos },
        _ if (bare.ends_with("_door") && bare != "iron_door")
            || (bare.ends_with("_trapdoor") && bare != "iron_trapdoor")
            || bare.ends_with("_fence_gate") =>
        {
            let is_open = get_state_property(state, "open") == Some("true");
            if let Some(next) =
                with_state_property(state, "open", if is_open { "false" } else { "true" })
            {
                InteractOutcome::ToggleState {
                    new_state: next,
                    sound: if bare.ends_with("_door") {
                        "minecraft:block.wooden_door.open"
                    } else {
                        "minecraft:block.wooden_trapdoor.open"
                    },
                }
            } else {
                InteractOutcome::Pass
            }
        }
        "lever" => {
            let powered = get_state_property(state, "powered") == Some("true");
            if let Some(next) =
                with_state_property(state, "powered", if powered { "false" } else { "true" })
            {
                InteractOutcome::ToggleState {
                    new_state: next,
                    sound: "minecraft:block.lever.click",
                }
            } else {
                InteractOutcome::Pass
            }
        }
        _ if bare.ends_with("_button") => {
            let powered = get_state_property(state, "powered") == Some("true");
            if powered {
                InteractOutcome::Pass
            } else if let Some(next) = with_state_property(state, "powered", "true") {
                InteractOutcome::ToggleState {
                    new_state: next,
                    sound: if matches!(bare, "stone_button" | "polished_blackstone_button") {
                        "minecraft:block.stone_button.click_on"
                    } else {
                        "minecraft:block.wooden_button.click_on"
                    },
                }
            } else {
                InteractOutcome::Pass
            }
        }
        "repeater" => {
            let delay = match get_state_property(state, "delay") {
                Some("1") => "2",
                Some("2") => "3",
                Some("3") => "4",
                _ => "1",
            };
            if let Some(next) = with_state_property(state, "delay", delay) {
                InteractOutcome::ToggleState {
                    new_state: next,
                    sound: "",
                }
            } else {
                InteractOutcome::Pass
            }
        }
        "comparator" => {
            let mode = if get_state_property(state, "mode") == Some("subtract") {
                "compare"
            } else {
                "subtract"
            };
            if let Some(next) = with_state_property(state, "mode", mode) {
                InteractOutcome::ToggleState {
                    new_state: next,
                    sound: "minecraft:block.comparator.click",
                }
            } else {
                InteractOutcome::Pass
            }
        }
        "cauldron" if held.id == lux_core::Identifier::vanilla("water_bucket") => {
            if let Some(water_cauldron) = default_state_by_name("minecraft:water_cauldron")
                && let Some(full) = with_state_property(water_cauldron, "level", "3")
            {
                return InteractOutcome::SetLevelCauldron(full);
            }
            InteractOutcome::Pass
        }
        _ => InteractOutcome::Pass,
    }
}

/// Returns `true` if the block at `pos` loses support when a neighbor changes and must pop off.
pub fn should_pop_on_neighbor_change(
    pos: BlockPos,
    state: u16,
    state_at: &dyn Fn(BlockPos) -> u16,
) -> bool {
    let bare = block_name(state).strip_prefix("minecraft:").unwrap_or("");
    if is_air(state) {
        return false;
    }
    if matches!(
        bare,
        "wall_torch" | "soul_wall_torch" | "redstone_wall_torch" | "copper_wall_torch"
    ) {
        let support = match get_state_property(state, "facing") {
            Some("north") => Direction::South,
            Some("south") => Direction::North,
            Some("west") => Direction::East,
            Some("east") => Direction::West,
            _ => Direction::Down,
        };
        let wall_block = state_at(pos.relative(support));
        return !block_behaviour(wall_block).solid_blocking;
    }
    if matches!(
        bare,
        "torch"
            | "soul_torch"
            | "redstone_torch"
            | "copper_torch"
            | "short_grass"
            | "tall_grass"
            | "dandelion"
            | "poppy"
            | "wheat"
            | "carrots"
            | "potatoes"
            | "beetroots"
    ) || bare.ends_with("_carpet")
        || bare.ends_with("_sapling")
        || bare.ends_with("_pressure_plate")
        || bare.ends_with("rail")
    {
        let below = state_at(pos.relative(Direction::Down));
        return is_air(below) || block_behaviour(below).is_fluid;
    }
    false
}
