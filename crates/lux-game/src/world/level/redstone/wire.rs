//! port: net.minecraft.world.level.block.RedstoneWireBlock @26.3
//! port: net.minecraft.world.level.redstone.DefaultRedstoneWireEvaluator @26.3

use lux_core::{BlockPos, Direction};

use crate::world::level::block_state_props::{
    block_name, default_state_by_name, get_state_property, is_diode, is_redstone_conductor,
    is_signal_source, with_state_property,
};

use super::neighbor_updater::{CollectingNeighborUpdater, RedstoneWorld, UPDATE_ORDER};
use super::signals::get_best_neighbor_signal;

const HORIZONTAL: [Direction; 4] = [
    Direction::North,
    Direction::East,
    Direction::South,
    Direction::West,
];

fn dir_prop(dir: Direction) -> &'static str {
    match dir {
        Direction::North => "north",
        Direction::East => "east",
        Direction::South => "south",
        _ => "west",
    }
}

pub fn side_is_connected(wire_state: u16, dir: Direction) -> bool {
    matches!(
        get_state_property(wire_state, dir_prop(dir)),
        Some("side" | "up")
    )
}

fn should_connect_to(state: u16, dir: Option<Direction>) -> bool {
    let bare = block_name(state).strip_prefix("minecraft:").unwrap_or("");
    if bare == "redstone_wire" {
        return true;
    }
    if is_diode(state) {
        let facing = get_state_property(state, "facing").unwrap_or("north");
        let f_dir = match facing {
            "south" => Direction::South,
            "west" => Direction::West,
            "east" => Direction::East,
            _ => Direction::North,
        };
        return dir == Some(f_dir) || dir == Some(f_dir.get_opposite());
    }
    if bare == "observer" {
        let facing = get_state_property(state, "facing").unwrap_or("south");
        let f_dir = match facing {
            "down" => Direction::Down,
            "up" => Direction::Up,
            "north" => Direction::North,
            "west" => Direction::West,
            "east" => Direction::East,
            _ => Direction::South,
        };
        return dir == Some(f_dir);
    }
    is_signal_source(state) && dir.is_some()
}

fn is_dot(state: u16) -> bool {
    HORIZONTAL
        .iter()
        .all(|&d| get_state_property(state, dir_prop(d)) == Some("none"))
}

pub fn get_connection_state(world: &dyn RedstoneWorld, state: u16, pos: BlockPos) -> u16 {
    let power = get_state_property(state, "power").unwrap_or("0");
    let was_dot = is_dot(state);
    let mut base = default_state_by_name("minecraft:redstone_wire").unwrap_or(state);
    base = with_state_property(base, "power", power).unwrap_or(base);
    let can_connect_up = !is_redstone_conductor(world.get_block_state(pos.above()));

    for dir in HORIZONTAL {
        let side = get_connecting_side(world, pos, dir, can_connect_up);
        base = with_state_property(base, dir_prop(dir), side).unwrap_or(base);
    }

    if was_dot && is_dot(base) {
        return base;
    }
    let n = side_is_connected(base, Direction::North);
    let s = side_is_connected(base, Direction::South);
    let e = side_is_connected(base, Direction::East);
    let w = side_is_connected(base, Direction::West);
    let ns_empty = !n && !s;
    let ew_empty = !e && !w;
    if !w && ns_empty {
        base = with_state_property(base, "west", "side").unwrap_or(base);
    }
    if !e && ns_empty {
        base = with_state_property(base, "east", "side").unwrap_or(base);
    }
    if !n && ew_empty {
        base = with_state_property(base, "north", "side").unwrap_or(base);
    }
    if !s && ew_empty {
        base = with_state_property(base, "south", "side").unwrap_or(base);
    }
    base
}

fn get_connecting_side(
    world: &dyn RedstoneWorld,
    pos: BlockPos,
    dir: Direction,
    can_connect_up: bool,
) -> &'static str {
    let nb_pos = pos.relative(dir);
    let nb_state = world.get_block_state(nb_pos);
    if can_connect_up {
        let above_nb = world.get_block_state(nb_pos.above());
        if should_connect_to(above_nb, None) && is_redstone_conductor(nb_state) {
            return "up";
        }
    }
    if should_connect_to(nb_state, Some(dir)) {
        return "side";
    }
    if !is_redstone_conductor(nb_state) {
        let below_nb = world.get_block_state(nb_pos.below());
        if should_connect_to(below_nb, None) {
            return "side";
        }
    }
    "none"
}

fn wire_power(state: u16) -> i32 {
    if block_name(state) == "minecraft:redstone_wire" {
        get_state_property(state, "power")
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(0)
    } else {
        0
    }
}

fn get_incoming_wire_signal(world: &dyn RedstoneWorld, pos: BlockPos) -> i32 {
    let mut best = 0;
    let above_conductor = is_redstone_conductor(world.get_block_state(pos.above()));
    for dir in HORIZONTAL {
        let nb = pos.relative(dir);
        let nb_st = world.get_block_state(nb);
        best = best.max(wire_power(nb_st));
        if is_redstone_conductor(nb_st) && !above_conductor {
            best = best.max(wire_power(world.get_block_state(nb.above())));
        } else if !is_redstone_conductor(nb_st) {
            best = best.max(wire_power(world.get_block_state(nb.below())));
        }
    }
    (best - 1).max(0)
}

pub fn update_power_strength(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    state: u16,
) {
    let block_signal = get_best_neighbor_signal(world, pos, false);
    let target = if block_signal == 15 {
        15
    } else {
        block_signal.max(get_incoming_wire_signal(world, pos))
    };
    let current = wire_power(state);
    if current != target {
        let p_str = target.to_string();
        if world.get_block_state(pos) == state
            && let Some(next) = with_state_property(state, "power", &p_str)
        {
            world.set_block_state(pos, next, None);
        }
        let mut to_update = vec![pos];
        for dir in UPDATE_ORDER {
            to_update.push(pos.relative(dir));
        }
        for upos in to_update {
            let st = world.get_block_state(upos);
            updater.update_neighbors_at(world, upos, st, None);
        }
    }
}

pub fn on_wire_shape_update(world: &mut dyn RedstoneWorld, pos: BlockPos, state: u16) {
    let next = get_connection_state(world, state, pos);
    if next != state {
        world.set_block_state(pos, next, None);
    }
}

pub fn on_wire_neighbor_changed(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    state: u16,
    _from_state: u16,
) {
    let below = world.get_block_state(pos.below());
    let below_bare = block_name(below).strip_prefix("minecraft:").unwrap_or("");
    if !is_redstone_conductor(below) && below_bare != "hopper" {
        let air = crate::world::level::block_state_props::default_state_by_name("minecraft:air")
            .unwrap_or(0);
        let old = world.set_block_state(pos, air, None);
        world.emit_level_event(2001, pos, i32::from(old));
        updater.update_neighbors_at(world, pos, air, None);
        return;
    }
    let next = get_connection_state(world, state, pos);
    let cur = if next != state {
        world.set_block_state(pos, next, None);
        next
    } else {
        state
    };
    update_power_strength(world, updater, pos, cur);
}
