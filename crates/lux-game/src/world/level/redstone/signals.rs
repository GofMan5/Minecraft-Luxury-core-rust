//! port: net.minecraft.world.level.SignalGetter @26.3

use lux_core::{BlockPos, Direction};

use crate::world::level::block_state_props::{
    block_name, get_state_property, is_diode, is_redstone_conductor, is_signal_source,
};

use super::neighbor_updater::RedstoneWorld;
use super::wire;

pub const ALL_DIRS: [Direction; 6] = [
    Direction::Down,
    Direction::Up,
    Direction::North,
    Direction::South,
    Direction::West,
    Direction::East,
];

fn dir_from_prop(s: Option<&str>) -> Direction {
    match s {
        Some("down") => Direction::Down,
        Some("up") => Direction::Up,
        Some("south") => Direction::South,
        Some("west") => Direction::West,
        Some("east") => Direction::East,
        _ => Direction::North,
    }
}

/// Strong signal (`getDirectSignal`) output by `state` at `pos` along `direction` (from receiver).
pub fn block_direct_signal(
    world: &dyn RedstoneWorld,
    state: u16,
    pos: BlockPos,
    direction: Direction,
    should_wire_signal: bool,
) -> i32 {
    let bare = block_name(state).strip_prefix("minecraft:").unwrap_or("");
    match bare {
        "redstone_torch" | "redstone_wall_torch" => {
            if direction == Direction::Down {
                block_signal(world, state, pos, direction, should_wire_signal)
            } else {
                0
            }
        }
        "redstone_wire" => {
            if !should_wire_signal {
                0
            } else {
                block_signal(world, state, pos, direction, should_wire_signal)
            }
        }
        "repeater" | "comparator" | "observer" => {
            block_signal(world, state, pos, direction, should_wire_signal)
        }
        "lever" => {
            let powered = get_state_property(state, "powered") == Some("true");
            if !powered {
                return 0;
            }
            let attach = lever_attached_direction(state);
            if attach == direction { 15 } else { 0 }
        }
        _ if bare.ends_with("_button") => {
            let powered = get_state_property(state, "powered") == Some("true");
            if !powered {
                return 0;
            }
            let attach = lever_attached_direction(state);
            if attach == direction { 15 } else { 0 }
        }
        _ if bare.ends_with("_pressure_plate") => {
            let active = is_pressure_plate_active(state);
            if active && direction == Direction::Up {
                plate_signal(state)
            } else {
                0
            }
        }
        _ => 0,
    }
}

/// Weak + direct signal (`getSignal`) emitted by `state` at `pos` toward receiver in `direction`.
pub fn block_signal(
    world: &dyn RedstoneWorld,
    state: u16,
    pos: BlockPos,
    direction: Direction,
    should_wire_signal: bool,
) -> i32 {
    let bare = block_name(state).strip_prefix("minecraft:").unwrap_or("");
    match bare {
        "redstone_block" => 15,
        "redstone_torch" => {
            let lit = get_state_property(state, "lit") == Some("true");
            if lit && direction != Direction::UP_DIR {
                15
            } else {
                0
            }
        }
        "redstone_wall_torch" => {
            let lit = get_state_property(state, "lit") == Some("true");
            let facing = dir_from_prop(get_state_property(state, "facing"));
            if lit && facing.get_opposite() != direction {
                15
            } else {
                0
            }
        }
        "redstone_wire" => {
            if !should_wire_signal || direction == Direction::Down {
                return 0;
            }
            let power = get_state_property(state, "power")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(0);
            if power == 0 {
                return 0;
            }
            if direction == Direction::Up {
                return power;
            }
            let conn = wire::get_connection_state(world, state, pos);
            if wire::side_is_connected(conn, direction.get_opposite()) {
                power
            } else {
                0
            }
        }
        "repeater" => {
            if get_state_property(state, "powered") != Some("true") {
                return 0;
            }
            let facing = dir_from_prop(get_state_property(state, "facing"));
            if facing == direction { 15 } else { 0 }
        }
        "comparator" => {
            if get_state_property(state, "powered") != Some("true") {
                return 0;
            }
            let facing = dir_from_prop(get_state_property(state, "facing"));
            if facing == direction {
                match world.get_block_entity(pos) {
                    Some(crate::world::level::block::block_entities::BlockEntityDataModel::Comparator {
                        output_signal,
                        ..
                    }) => output_signal,
                    _ => 0,
                }
            } else {
                0
            }
        }
        "observer" => {
            if get_state_property(state, "powered") != Some("true") {
                return 0;
            }
            let facing = dir_from_prop(get_state_property(state, "facing"));
            if facing == direction { 15 } else { 0 }
        }
        "lever" => {
            if get_state_property(state, "powered") == Some("true") {
                15
            } else {
                0
            }
        }
        _ if bare.ends_with("_button") => {
            if get_state_property(state, "powered") == Some("true") {
                15
            } else {
                0
            }
        }
        _ if bare.ends_with("_pressure_plate") => plate_signal(state),
        _ => 0,
    }
}

pub fn get_direct_signal(
    world: &dyn RedstoneWorld,
    pos: BlockPos,
    direction: Direction,
    should_wire_signal: bool,
) -> i32 {
    let st = world.get_block_state(pos);
    block_direct_signal(world, st, pos, direction, should_wire_signal)
}

pub fn get_direct_signal_to(
    world: &dyn RedstoneWorld,
    pos: BlockPos,
    should_wire_signal: bool,
) -> i32 {
    let mut best = 0;
    for dir in ALL_DIRS {
        best = best.max(get_direct_signal(
            world,
            pos.relative(dir),
            dir,
            should_wire_signal,
        ));
        if best >= 15 {
            return 15;
        }
    }
    best
}

pub fn get_signal(
    world: &dyn RedstoneWorld,
    pos: BlockPos,
    direction: Direction,
    should_wire_signal: bool,
) -> i32 {
    let state = world.get_block_state(pos);
    let sig = block_signal(world, state, pos, direction, should_wire_signal);
    if is_redstone_conductor(state) {
        sig.max(get_direct_signal_to(world, pos, should_wire_signal))
    } else {
        sig
    }
}

pub fn get_control_input_signal(
    world: &dyn RedstoneWorld,
    pos: BlockPos,
    direction: Direction,
    only_diodes: bool,
) -> i32 {
    let st = world.get_block_state(pos);
    let bare = block_name(st).strip_prefix("minecraft:").unwrap_or("");
    if only_diodes {
        if is_diode(st) {
            get_direct_signal(world, pos, direction, true)
        } else {
            0
        }
    } else if bare == "redstone_block" {
        15
    } else if bare == "redstone_wire" {
        get_state_property(st, "power")
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(0)
    } else if is_signal_source(st) {
        get_direct_signal(world, pos, direction, true)
    } else {
        0
    }
}

pub fn has_signal(
    world: &dyn RedstoneWorld,
    pos: BlockPos,
    direction: Direction,
    should_wire_signal: bool,
) -> bool {
    get_signal(world, pos, direction, should_wire_signal) > 0
}

pub fn has_neighbor_signal(
    world: &dyn RedstoneWorld,
    pos: BlockPos,
    should_wire_signal: bool,
) -> bool {
    for dir in ALL_DIRS {
        if get_signal(world, pos.relative(dir), dir, should_wire_signal) > 0 {
            return true;
        }
    }
    false
}

pub fn get_best_neighbor_signal(
    world: &dyn RedstoneWorld,
    pos: BlockPos,
    should_wire_signal: bool,
) -> i32 {
    let mut best = 0;
    for dir in ALL_DIRS {
        let s = get_signal(world, pos.relative(dir), dir, should_wire_signal);
        if s >= 15 {
            return 15;
        }
        best = best.max(s);
    }
    best
}

pub fn lever_attached_direction(state: u16) -> Direction {
    match get_state_property(state, "face") {
        Some("ceiling") => Direction::Down,
        Some("floor") => Direction::Up,
        _ => dir_from_prop(get_state_property(state, "facing")),
    }
}

fn is_pressure_plate_active(state: u16) -> bool {
    plate_signal(state) > 0
}

fn plate_signal(state: u16) -> i32 {
    if let Some(p) = get_state_property(state, "power") {
        p.parse::<i32>().unwrap_or(0)
    } else if get_state_property(state, "powered") == Some("true") {
        15
    } else {
        0
    }
}

trait DirectionExt {
    const UP_DIR: Direction;
}

impl DirectionExt for Direction {
    const UP_DIR: Direction = Direction::Up;
}
