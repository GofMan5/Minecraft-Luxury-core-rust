//! port: net.minecraft.world.level.block.RedstoneWireBlock @26.3
//! port: net.minecraft.world.level.redstone.DefaultRedstoneWireEvaluator @26.3

use std::cell::RefCell;
use std::collections::{BinaryHeap, VecDeque};

use indexmap::IndexSet;
use lux_core::{BlockPos, Direction};
use lux_jcompat::LongOpenHashMap;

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

fn collect_wire_neighbors(world: &dyn RedstoneWorld, pos: BlockPos, out: &mut Vec<BlockPos>) {
    out.clear();
    let above_conductor = is_redstone_conductor(world.get_block_state(pos.above()));
    for dir in HORIZONTAL {
        let nb = pos.relative(dir);
        let nb_st = world.get_block_state(nb);
        if block_name(nb_st) == "minecraft:redstone_wire" {
            out.push(nb);
        }
        if is_redstone_conductor(nb_st) && !above_conductor {
            let up = nb.above();
            if block_name(world.get_block_state(up)) == "minecraft:redstone_wire" {
                out.push(up);
            }
        } else if !is_redstone_conductor(nb_st) {
            let down = nb.below();
            if block_name(world.get_block_state(down)) == "minecraft:redstone_wire" {
                out.push(down);
            }
        }
    }
}

#[derive(Default)]
struct WireEvalScratch {
    nodes: Vec<(BlockPos, u16, i32, i32)>,
    idx_by_pos: LongOpenHashMap<usize>,
    bfs_queue: VecDeque<usize>,
    heap: BinaryHeap<(i32, usize)>,
    nbs: Vec<BlockPos>,
    to_update: IndexSet<BlockPos>,
}

thread_local! {
    static WIRE_SCRATCH: RefCell<WireEvalScratch> = RefCell::new(WireEvalScratch::default());
}

// port: net.minecraft.world.level.redstone.DefaultRedstoneWireEvaluator#updatePowerStrength
pub fn update_power_strength(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    state: u16,
) {
    if block_name(state) != "minecraft:redstone_wire" {
        return;
    }
    const MAX_COMPONENT_WIRES: usize = 1024;
    let updates: Vec<BlockPos> = WIRE_SCRATCH.with(|cell| {
        let mut sc = cell.borrow_mut();
        let WireEvalScratch {
            nodes,
            idx_by_pos,
            bfs_queue,
            heap,
            nbs,
            to_update,
        } = &mut *sc;
        nodes.clear();
        idx_by_pos.clear();
        bfs_queue.clear();
        heap.clear();
        to_update.clear();

        let root_old = wire_power(state);
        nodes.push((pos, state, root_old, 0));
        idx_by_pos.insert(pos.as_long(), 0);
        bfs_queue.push_back(0);

        while let Some(u) = bfs_queue.pop_front() {
            let u_pos = nodes[u].0;
            let u_old = nodes[u].2;
            collect_wire_neighbors(world, u_pos, nbs);
            for &nb in nbs.iter() {
                if nodes.len() >= MAX_COMPONENT_WIRES {
                    break;
                }
                let key = nb.as_long();
                if idx_by_pos.contains_key(&key) {
                    continue;
                }
                let nb_st = world.get_block_state(nb);
                if block_name(nb_st) != "minecraft:redstone_wire" {
                    continue;
                }
                let nb_old = wire_power(nb_st);
                if nb_old > 0 || u_old > 0 || u == 0 {
                    let next_idx = nodes.len();
                    nodes.push((nb, nb_st, nb_old, 0));
                    idx_by_pos.insert(key, next_idx);
                    if nb_old > 0 {
                        bfs_queue.push_back(next_idx);
                    }
                }
            }
        }

        for (idx, node) in nodes.iter_mut().enumerate() {
            let npos = node.0;
            let bsig = get_best_neighbor_signal(world, npos, false);
            if bsig > 0 {
                node.3 = bsig;
                heap.push((bsig, idx));
            }
        }

        while let Some((pwr, u)) = heap.pop() {
            if pwr < nodes[u].3 || pwr <= 1 {
                continue;
            }
            let next_pwr = pwr - 1;
            let u_pos = nodes[u].0;
            collect_wire_neighbors(world, u_pos, nbs);
            for &nb in nbs.iter() {
                let key = nb.as_long();
                let v_idx = if let Some(&idx) = idx_by_pos.get(&key) {
                    idx
                } else {
                    if nodes.len() >= MAX_COMPONENT_WIRES {
                        continue;
                    }
                    let nb_st = world.get_block_state(nb);
                    if block_name(nb_st) != "minecraft:redstone_wire" {
                        continue;
                    }
                    let nb_old = wire_power(nb_st);
                    let idx = nodes.len();
                    nodes.push((nb, nb_st, nb_old, 0));
                    idx_by_pos.insert(key, idx);
                    idx
                };
                if next_pwr > nodes[v_idx].3 {
                    nodes[v_idx].3 = next_pwr;
                    heap.push((next_pwr, v_idx));
                }
            }
        }

        const POWER_STRS: [&str; 16] = [
            "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15",
        ];
        for &(wpos, orig_st, old_pwr, new_pwr) in nodes.iter() {
            if old_pwr != new_pwr {
                let p_str = POWER_STRS[new_pwr.clamp(0, 15) as usize];
                if world.get_block_state(wpos) == orig_st
                    && let Some(next_st) = with_state_property(orig_st, "power", p_str)
                {
                    world.set_block_state(wpos, next_st, None);
                }
                to_update.insert(wpos);
                for dir in UPDATE_ORDER {
                    to_update.insert(wpos.relative(dir));
                }
            }
        }
        to_update.iter().copied().collect()
    });

    for upos in updates {
        let st = world.get_block_state(upos);
        updater.update_neighbors_at(world, upos, st, None);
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
