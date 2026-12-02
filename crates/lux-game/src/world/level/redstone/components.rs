//! port: net.minecraft.world.level.block.RedstoneTorchBlock @26.3
//! port: net.minecraft.world.level.block.RepeaterBlock @26.3
//! port: net.minecraft.world.level.block.ComparatorBlock @26.3
//! port: net.minecraft.world.level.block.ObserverBlock @26.3
//! port: net.minecraft.world.level.block.RedstoneLampBlock @26.3

use lux_core::{Axis, BlockPos, Direction, ItemStack};

use crate::world::level::block::block_entities::{BlockEntityDataModel, transfer_one_to_be};
use crate::world::level::block::placement::should_pop_on_neighbor_change;
use crate::world::level::block_state_props::{
    block_name, block_registry_id, default_state_by_name, get_state_property, is_air, is_diode,
    with_state_property,
};
use crate::world::ticks::level_ticks::TickPriority;

use super::neighbor_updater::{CollectingNeighborUpdater, RedstoneWorld, UPDATE_ORDER};
use super::signals::{
    get_best_neighbor_signal, get_control_input_signal, get_signal, has_neighbor_signal,
    has_signal, lever_attached_direction,
};

fn facing_dir(state: u16) -> Direction {
    match get_state_property(state, "facing") {
        Some("down") => Direction::Down,
        Some("up") => Direction::Up,
        Some("south") => Direction::South,
        Some("west") => Direction::West,
        Some("east") => Direction::East,
        _ => Direction::North,
    }
}

fn update_neighbors_in_front(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    state: u16,
    front_dir: Direction,
) {
    let front_pos = pos.relative(front_dir);
    updater.neighbor_changed(world, front_pos, pos, state, false);
    updater.update_neighbors_at(world, front_pos, state, Some(front_dir.get_opposite()));
}

// ===================================== TORCHES =====================================

fn torch_has_signal(world: &dyn RedstoneWorld, pos: BlockPos, state: u16) -> bool {
    let bare = block_name(state).strip_prefix("minecraft:").unwrap_or("");
    if bare == "redstone_wall_torch" {
        let dir = facing_dir(state).get_opposite();
        has_signal(world, pos.relative(dir), dir, true)
    } else {
        has_signal(world, pos.below(), Direction::Down, true)
    }
}

pub fn on_torch_neighbor_changed(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    state: u16,
) {
    if check_pop_neighbor(world, updater, pos, state) {
        return;
    }
    let lit = get_state_property(state, "lit") == Some("true");
    let reg = block_registry_id(state);
    if lit == torch_has_signal(world, pos, state) && !world.will_tick_this_tick(pos, reg) {
        world.schedule_block_tick(pos, reg, 2, TickPriority::Normal);
    }
}

pub fn tick_torch(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    state: u16,
) {
    let lit = get_state_property(state, "lit") == Some("true");
    let sig = torch_has_signal(world, pos, state);
    let now = world.game_time();
    if lit {
        if sig {
            let next = with_state_property(state, "lit", "false").unwrap_or(state);
            world.set_block_state(pos, next, None);
            updater.update_neighbors_at(world, pos, next, None);
            if world.record_torch_toggle(pos, now) {
                world.emit_level_event(1502, pos, 0);
                world.schedule_block_tick(pos, block_registry_id(next), 160, TickPriority::Normal);
            }
        }
    } else if !sig {
        if world.record_torch_toggle(pos, now) {
            world.emit_level_event(1502, pos, 0);
            world.schedule_block_tick(pos, block_registry_id(state), 160, TickPriority::Normal);
        } else {
            let next = with_state_property(state, "lit", "true").unwrap_or(state);
            world.set_block_state(pos, next, None);
            updater.update_neighbors_at(world, pos, next, None);
        }
    }
}

// ===================================== REPEATERS =====================================

pub fn is_repeater_locked(world: &dyn RedstoneWorld, pos: BlockPos, state: u16) -> bool {
    let facing = facing_dir(state);
    let cw = facing.get_clock_wise();
    let ccw = facing.get_counter_clock_wise();
    get_control_input_signal(world, pos.relative(cw), cw, true) > 0
        || get_control_input_signal(world, pos.relative(ccw), ccw, true) > 0
}

fn diode_input_signal(world: &dyn RedstoneWorld, pos: BlockPos, state: u16) -> i32 {
    let dir = facing_dir(state);
    let back = pos.relative(dir);
    let sig = get_signal(world, back, dir, true);
    if sig >= 15 {
        return 15;
    }
    let back_st = world.get_block_state(back);
    let wire_pow = if block_name(back_st) == "minecraft:redstone_wire" {
        get_state_property(back_st, "power")
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(0)
    } else {
        0
    };
    sig.max(wire_pow)
}

pub fn on_repeater_shape_update(
    world: &mut dyn RedstoneWorld,
    _updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    state: u16,
    dir: Direction,
) {
    let facing = facing_dir(state);
    if dir.get_axis() != facing.get_axis() && dir.get_axis() != Axis::Y {
        let locked = is_repeater_locked(world, pos, state);
        if let Some(next) =
            with_state_property(state, "locked", if locked { "true" } else { "false" })
            && next != state
        {
            world.set_block_state(pos, next, None);
        }
    }
}

pub fn on_repeater_neighbor_changed(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    state: u16,
) {
    if check_pop_neighbor(world, updater, pos, state) {
        return;
    }
    if is_repeater_locked(world, pos, state) {
        return;
    }
    let on = get_state_property(state, "powered") == Some("true");
    let should_on = diode_input_signal(world, pos, state) > 0;
    let reg = block_registry_id(state);
    if on != should_on && !world.will_tick_this_tick(pos, reg) {
        let facing = facing_dir(state);
        let front = world.get_block_state(pos.relative(facing.get_opposite()));
        let priority = if is_diode(front) {
            TickPriority::ExtremelyHigh
        } else if on {
            TickPriority::VeryHigh
        } else {
            TickPriority::High
        };
        let delay = get_state_property(state, "delay")
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(1)
            * 2;
        world.schedule_block_tick(pos, reg, delay, priority);
    }
}

pub fn tick_repeater(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    state: u16,
) {
    if is_repeater_locked(world, pos, state) {
        return;
    }
    let on = get_state_property(state, "powered") == Some("true");
    let should_on = diode_input_signal(world, pos, state) > 0;
    let front = facing_dir(state).get_opposite();
    if on && !should_on {
        let next = with_state_property(state, "powered", "false").unwrap_or(state);
        world.set_block_state(pos, next, None);
        update_neighbors_in_front(world, updater, pos, next, front);
    } else if !on {
        let next = with_state_property(state, "powered", "true").unwrap_or(state);
        world.set_block_state(pos, next, None);
        update_neighbors_in_front(world, updater, pos, next, front);
        if !should_on {
            let delay = get_state_property(next, "delay")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(1)
                * 2;
            world.schedule_block_tick(pos, block_registry_id(next), delay, TickPriority::VeryHigh);
        }
    }
}

// ===================================== COMPARATORS =====================================

fn comparator_analog_at(world: &dyn RedstoneWorld, pos: BlockPos, state: u16) -> Option<i32> {
    if let Some(be) = world.get_block_entity(pos) {
        let val = be.comparator_analog_output();
        if matches!(
            be,
            BlockEntityDataModel::Chest { .. }
                | BlockEntityDataModel::Furnace { .. }
                | BlockEntityDataModel::Dispenser { .. }
                | BlockEntityDataModel::BrewingStand { .. }
                | BlockEntityDataModel::Hopper { .. }
        ) {
            return Some(val);
        }
    }
    let bare = block_name(state).strip_prefix("minecraft:").unwrap_or("");
    match bare {
        "water_cauldron" | "powder_snow_cauldron" => get_state_property(state, "level")
            .and_then(|s| s.parse::<i32>().ok())
            .or(Some(0)),
        "lava_cauldron" => Some(3),
        "composter" => get_state_property(state, "level")
            .and_then(|s| s.parse::<i32>().ok())
            .or(Some(0)),
        "cake" => {
            let bites = get_state_property(state, "bites")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(0);
            Some((7 - bites) * 2)
        }
        _ => None,
    }
}

fn comparator_input(world: &dyn RedstoneWorld, pos: BlockPos, state: u16) -> i32 {
    let mut sig = diode_input_signal(world, pos, state);
    let facing = facing_dir(state);
    let back_pos = pos.relative(facing);
    let back_st = world.get_block_state(back_pos);
    if let Some(analog) = comparator_analog_at(world, back_pos, back_st) {
        sig = analog;
    } else if sig < 15 && crate::world::level::block_state_props::is_redstone_conductor(back_st) {
        let far_pos = back_pos.relative(facing);
        let far_st = world.get_block_state(far_pos);
        if let Some(analog) = comparator_analog_at(world, far_pos, far_st) {
            sig = analog;
        }
    }
    sig
}

fn comparator_side_signal(world: &dyn RedstoneWorld, pos: BlockPos, state: u16) -> i32 {
    let facing = facing_dir(state);
    let cw = facing.get_clock_wise();
    let ccw = facing.get_counter_clock_wise();
    get_control_input_signal(world, pos.relative(cw), cw, false).max(get_control_input_signal(
        world,
        pos.relative(ccw),
        ccw,
        false,
    ))
}

fn calculate_comparator_output(world: &dyn RedstoneWorld, pos: BlockPos, state: u16) -> i32 {
    let input = comparator_input(world, pos, state);
    if input == 0 {
        return 0;
    }
    let alt = comparator_side_signal(world, pos, state);
    if alt > input {
        0
    } else if get_state_property(state, "mode") == Some("subtract") {
        input - alt
    } else {
        input
    }
}

pub fn on_comparator_neighbor_changed(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    state: u16,
) {
    if check_pop_neighbor(world, updater, pos, state) {
        return;
    }
    let reg = block_registry_id(state);
    if world.will_tick_this_tick(pos, reg) {
        return;
    }
    let cur_out = match world.get_block_entity(pos) {
        Some(BlockEntityDataModel::Comparator { output_signal, .. }) => output_signal,
        _ => 0,
    };
    let next_out = calculate_comparator_output(world, pos, state);
    let on = get_state_property(state, "powered") == Some("true");
    let should_on = {
        let input = comparator_input(world, pos, state);
        let alt = comparator_side_signal(world, pos, state);
        input > alt
            || (input > 0 && input == alt && get_state_property(state, "mode") != Some("subtract"))
    };
    if cur_out != next_out || on != should_on {
        let front = world.get_block_state(pos.relative(facing_dir(state).get_opposite()));
        let priority = if is_diode(front) {
            TickPriority::ExtremelyHigh
        } else if on {
            TickPriority::VeryHigh
        } else {
            TickPriority::High
        };
        world.schedule_block_tick(pos, reg, 2, priority);
    }
}

pub fn tick_comparator(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    state: u16,
) {
    let next_out = calculate_comparator_output(world, pos, state);
    let cur_out = match world.get_block_entity(pos) {
        Some(BlockEntityDataModel::Comparator { output_signal, .. }) => output_signal,
        _ => 0,
    };
    let was_on = get_state_property(state, "powered") == Some("true");
    let should_on = next_out > 0;
    if cur_out != next_out || should_on != was_on {
        let next_st =
            with_state_property(state, "powered", if should_on { "true" } else { "false" })
                .unwrap_or(state);
        let be = BlockEntityDataModel::Comparator {
            pos,
            output_signal: next_out,
        };
        if next_st != state {
            world.set_block_state(pos, next_st, Some(be));
        } else {
            world.set_block_entity(be);
        }
        let front = facing_dir(next_st).get_opposite();
        update_neighbors_in_front(world, updater, pos, next_st, front);
    }
}

// ===================================== OBSERVERS =====================================

pub fn on_observer_shape_update(
    world: &mut dyn RedstoneWorld,
    pos: BlockPos,
    state: u16,
    dir: Direction,
) {
    let facing = facing_dir(state);
    let powered = get_state_property(state, "powered") == Some("true");
    let reg = block_registry_id(state);
    if facing == dir && !powered && !world.has_scheduled_block_tick(pos, reg) {
        world.schedule_block_tick(pos, reg, 2, TickPriority::Normal);
    }
}

pub fn tick_observer(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    state: u16,
) {
    let powered = get_state_property(state, "powered") == Some("true");
    let next = if powered {
        with_state_property(state, "powered", "false").unwrap_or(state)
    } else {
        let on = with_state_property(state, "powered", "true").unwrap_or(state);
        world.schedule_block_tick(pos, block_registry_id(on), 2, TickPriority::Normal);
        on
    };
    world.set_block_state(pos, next, None);
    let front = facing_dir(next).get_opposite();
    update_neighbors_in_front(world, updater, pos, next, front);
}

// ===================================== LAMPS / DOORS / BUTTONS / PLATES =====================================

pub fn on_lamp_neighbor_changed(
    world: &mut dyn RedstoneWorld,
    _updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    state: u16,
) {
    let lit = get_state_property(state, "lit") == Some("true");
    let sig = has_neighbor_signal(world, pos, true);
    if lit != sig {
        if lit {
            world.schedule_block_tick(pos, block_registry_id(state), 4, TickPriority::Normal);
        } else {
            let next = with_state_property(state, "lit", "true").unwrap_or(state);
            world.set_block_state(pos, next, None);
        }
    }
}

pub fn tick_lamp(
    world: &mut dyn RedstoneWorld,
    _updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    state: u16,
) {
    if get_state_property(state, "lit") == Some("true") && !has_neighbor_signal(world, pos, true) {
        let next = with_state_property(state, "lit", "false").unwrap_or(state);
        world.set_block_state(pos, next, None);
    }
}

pub fn tick_button(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    state: u16,
) {
    if get_state_property(state, "powered") == Some("true") {
        let next = with_state_property(state, "powered", "false").unwrap_or(state);
        world.set_block_state(pos, next, None);
        updater.update_neighbors_at(world, pos, next, None);
        let attached = lever_attached_direction(next).get_opposite();
        updater.update_neighbors_at(world, pos.relative(attached), next, None);
    }
}

pub fn tick_pressure_plate(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    state: u16,
) {
    let pressed = world.has_entity_at(pos);
    let was_pressed = get_state_property(state, "powered") == Some("true")
        || get_state_property(state, "power").is_some_and(|p| p != "0");
    if pressed {
        world.schedule_block_tick(pos, block_registry_id(state), 10, TickPriority::Normal);
    }
    if was_pressed != pressed {
        let next = if get_state_property(state, "powered").is_some() {
            with_state_property(state, "powered", if pressed { "true" } else { "false" })
                .unwrap_or(state)
        } else {
            with_state_property(state, "power", if pressed { "15" } else { "0" }).unwrap_or(state)
        };
        world.set_block_state(pos, next, None);
        updater.update_neighbors_at(world, pos, next, None);
        updater.update_neighbors_at(world, pos.below(), next, None);
    }
}

pub fn on_door_or_gate_neighbor_changed(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    state: u16,
) {
    let sig = has_neighbor_signal(world, pos, true);
    let was_powered = get_state_property(state, "powered") == Some("true");
    if sig != was_powered {
        let mut next = with_state_property(state, "powered", if sig { "true" } else { "false" })
            .unwrap_or(state);
        next =
            with_state_property(next, "open", if sig { "true" } else { "false" }).unwrap_or(next);
        world.set_block_state(pos, next, None);
        updater.update_neighbors_at(world, pos, next, None);
    }
}

pub fn on_dispenser_neighbor_changed(world: &mut dyn RedstoneWorld, pos: BlockPos, state: u16) {
    let sig =
        has_neighbor_signal(world, pos, true) || has_neighbor_signal(world, pos.above(), true);
    let triggered = get_state_property(state, "triggered") == Some("true");
    if sig && !triggered {
        world.schedule_block_tick(pos, block_registry_id(state), 4, TickPriority::Normal);
        let next = with_state_property(state, "triggered", "true").unwrap_or(state);
        world.set_block_state(pos, next, None);
    } else if !sig && triggered {
        let next = with_state_property(state, "triggered", "false").unwrap_or(state);
        world.set_block_state(pos, next, None);
    }
}

// port: net.minecraft.world.level.block.DispenserBlock#tick
// port: net.minecraft.world.level.block.DropperBlock#dispenseFrom
pub fn tick_dispenser(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    state: u16,
) {
    let Some(mut model) = world.get_block_entity(pos) else {
        world.emit_level_event(1001, pos, 0);
        return;
    };
    let BlockEntityDataModel::Dispenser {
        dropper,
        ref mut items,
        ..
    } = model
    else {
        return;
    };
    let mut non_empty = [0usize; 9];
    let mut count = 0usize;
    for (idx, s) in items.iter().enumerate() {
        if !s.is_empty() {
            non_empty[count] = idx;
            count += 1;
        }
    }
    if count == 0 {
        world.emit_level_event(1001, pos, 0);
        return;
    }
    let pick_seed = (world.game_time() as usize)
        ^ (pos.x as usize).wrapping_mul(31)
        ^ (pos.z as usize).wrapping_mul(17);
    let slot_idx = non_empty[pick_seed % count];
    let facing = facing_dir(state);
    let front_pos = pos.relative(facing);

    if dropper && let Some(mut dst_be) = world.get_block_entity(front_pos) {
        let mut single = items[slot_idx].clone();
        single.set_count(1);
        if transfer_one_to_be(&mut dst_be, &mut single, facing) {
            items[slot_idx].shrink(1);
            if items[slot_idx].is_empty() {
                items[slot_idx] = ItemStack::empty();
            }
            world.set_block_entity(dst_be);
            world.set_block_entity(model);
            world.emit_level_event(1000, pos, 0);
            updater.update_neighbors_at(world, pos, state, None);
            return;
        }
    }

    let mut ejected = items[slot_idx].split(1);
    if items[slot_idx].is_empty() {
        items[slot_idx] = ItemStack::empty();
    }
    if !dropper
        && ejected.id.to_string() == "minecraft:tnt"
        && is_air(world.get_block_state(front_pos))
    {
        world.ignite_tnt(front_pos);
        world.set_block_entity(model);
        world.emit_level_event(1000, pos, 0);
        updater.update_neighbors_at(world, pos, state, None);
        return;
    }

    let is_arrow = !dropper && ejected.id.to_string() == "minecraft:arrow";
    ejected.set_count(1);
    world.dispense_item(pos, facing, ejected, is_arrow);
    world.set_block_entity(model);
    world.emit_level_event(if is_arrow { 1002 } else { 1000 }, pos, 0);
    updater.update_neighbors_at(world, pos, state, None);
}

pub fn check_pop_neighbor(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    state: u16,
) -> bool {
    let bare = block_name(state).strip_prefix("minecraft:").unwrap_or("");
    let should_pop = if matches!(bare, "repeater" | "comparator") {
        let below = world.get_block_state(pos.below());
        is_air(below) || crate::world::level::block_state_props::block_behaviour(below).is_fluid
    } else {
        should_pop_on_neighbor_change(pos, state, &|p| world.get_block_state(p))
    };
    if should_pop {
        let air = default_state_by_name("minecraft:air").unwrap_or(0);
        let old = world.set_block_state(pos, air, None);
        world.emit_level_event(2001, pos, i32::from(old));
        for dir in UPDATE_ORDER {
            let nb = pos.relative(dir);
            updater.neighbor_changed(world, nb, pos, air, false);
        }
        return true;
    }
    false
}

#[allow(dead_code)]
fn _best_sig_ref(world: &dyn RedstoneWorld, pos: BlockPos) -> i32 {
    get_best_neighbor_signal(world, pos, true)
}
