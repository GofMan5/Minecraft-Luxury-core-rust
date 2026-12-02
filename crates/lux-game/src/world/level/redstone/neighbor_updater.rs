//! port: net.minecraft.world.level.redstone.NeighborUpdater @26.3
//! port: net.minecraft.world.level.redstone.CollectingNeighborUpdater @26.3

use lux_core::{BlockPos, Direction, ItemStack};

use crate::world::level::block::block_entities::BlockEntityDataModel;
use crate::world::level::block_state_props::{block_name, block_registry_id, is_air};
use crate::world::level::material::flowing_fluid::{
    FluidKind, FluidState, FluidWorld, check_lava_water_reaction,
};
use crate::world::ticks::level_ticks::TickPriority;

use super::{components, piston, wire};

pub const MAX_CHAINED_NEIGHBOR_UPDATES: usize = 1_000_000;

/// Exact Mojang `NeighborUpdater.UPDATE_ORDER`.
pub const UPDATE_ORDER: [Direction; 6] = [
    Direction::West,
    Direction::East,
    Direction::Down,
    Direction::Up,
    Direction::North,
    Direction::South,
];

/// Abstract world view for redstone, fluid & piston updates (shared by `RegionWorld` & tests).
pub trait RedstoneWorld {
    fn game_time(&self) -> u64;
    fn get_block_state(&self, pos: BlockPos) -> u16;
    fn set_block_state(
        &mut self,
        pos: BlockPos,
        new_state: u16,
        custom_be: Option<BlockEntityDataModel>,
    ) -> u16;
    fn get_block_entity(&self, pos: BlockPos) -> Option<BlockEntityDataModel>;
    fn set_block_entity(&mut self, model: BlockEntityDataModel);
    fn schedule_block_tick(
        &mut self,
        pos: BlockPos,
        block_reg_id: i32,
        delay: u64,
        priority: TickPriority,
    );
    fn has_scheduled_block_tick(&self, pos: BlockPos, block_reg_id: i32) -> bool;
    fn will_tick_this_tick(&self, pos: BlockPos, block_reg_id: i32) -> bool;
    fn schedule_fluid_tick(&mut self, pos: BlockPos, kind: FluidKind, delay: u64);
    fn queue_block_event(&mut self, pos: BlockPos, block_reg_id: i32, b0: u8, b1: u8);
    fn record_torch_toggle(&mut self, pos: BlockPos, when: u64) -> bool;
    fn ignite_tnt(&mut self, pos: BlockPos);
    fn dispense_item(
        &mut self,
        _pos: BlockPos,
        _facing: Direction,
        _stack: ItemStack,
        _is_arrow: bool,
    ) {
    }
    fn has_entity_at(&self, pos: BlockPos) -> bool;
    fn emit_level_event(&mut self, event_type: i32, pos: BlockPos, data: i32);
    fn is_pos_local(&self, pos: BlockPos) -> bool;
    fn enqueue_remote_neighbor(&mut self, pos: BlockPos, from_pos: BlockPos);
}

#[derive(Debug, Clone)]
enum UpdateEntry {
    Single {
        pos: BlockPos,
        from_pos: BlockPos,
        from_state: u16,
        moved_by_piston: bool,
    },
    Multi {
        source_pos: BlockPos,
        source_state: u16,
        skip_dir: Option<Direction>,
        idx: usize,
    },
    Shape {
        pos: BlockPos,
        dir: Direction,
        neighbor_pos: BlockPos,
    },
}

/// Mojang `CollectingNeighborUpdater` maintaining layer-by-layer DFS order without deep stack
/// recursion and routing cross-region updates to neighboring `RegionWorld`s.
pub struct CollectingNeighborUpdater {
    max_chained: usize,
    stack: Vec<UpdateEntry>,
    added_this_layer: Vec<UpdateEntry>,
    count: usize,
}

impl Default for CollectingNeighborUpdater {
    fn default() -> Self {
        Self::new(MAX_CHAINED_NEIGHBOR_UPDATES)
    }
}

impl CollectingNeighborUpdater {
    pub fn new(max_chained: usize) -> Self {
        Self {
            max_chained,
            stack: Vec::new(),
            added_this_layer: Vec::new(),
            count: 0,
        }
    }

    pub fn neighbor_changed(
        &mut self,
        world: &mut dyn RedstoneWorld,
        pos: BlockPos,
        from_pos: BlockPos,
        from_state: u16,
        moved_by_piston: bool,
    ) {
        self.add_and_run(
            world,
            UpdateEntry::Single {
                pos,
                from_pos,
                from_state,
                moved_by_piston,
            },
        );
    }

    pub fn update_neighbors_at(
        &mut self,
        world: &mut dyn RedstoneWorld,
        source_pos: BlockPos,
        source_state: u16,
        skip_dir: Option<Direction>,
    ) {
        let mut idx = 0;
        if let Some(skip) = skip_dir
            && UPDATE_ORDER[idx] == skip
        {
            idx += 1;
        }
        if idx < UPDATE_ORDER.len() {
            self.add_and_run(
                world,
                UpdateEntry::Multi {
                    source_pos,
                    source_state,
                    skip_dir,
                    idx,
                },
            );
        }
    }

    pub fn shape_update(
        &mut self,
        world: &mut dyn RedstoneWorld,
        pos: BlockPos,
        dir: Direction,
        neighbor_pos: BlockPos,
    ) {
        self.add_and_run(
            world,
            UpdateEntry::Shape {
                pos,
                dir,
                neighbor_pos,
            },
        );
    }

    fn add_and_run(&mut self, world: &mut dyn RedstoneWorld, entry: UpdateEntry) {
        let running = self.count > 0;
        let too_many = self.count >= self.max_chained;
        self.count += 1;
        if !too_many {
            if running {
                self.added_this_layer.push(entry);
            } else {
                self.stack.push(entry);
            }
        }
        if !running {
            self.run_updates(world);
        }
    }

    fn run_updates(&mut self, world: &mut dyn RedstoneWorld) {
        while !self.stack.is_empty() || !self.added_this_layer.is_empty() {
            while let Some(e) = self.added_this_layer.pop() {
                self.stack.push(e);
            }
            let Some(mut top) = self.stack.pop() else {
                break;
            };
            let push_back = match &mut top {
                UpdateEntry::Single {
                    pos,
                    from_pos,
                    from_state,
                    moved_by_piston,
                } => {
                    execute_neighbor_change(
                        world,
                        self,
                        *pos,
                        *from_pos,
                        *from_state,
                        *moved_by_piston,
                    );
                    false
                }
                UpdateEntry::Shape {
                    pos,
                    dir,
                    neighbor_pos,
                } => {
                    execute_shape_update(world, self, *pos, *dir, *neighbor_pos);
                    false
                }
                UpdateEntry::Multi {
                    source_pos,
                    source_state,
                    skip_dir,
                    idx,
                } => {
                    let dir = UPDATE_ORDER[*idx];
                    *idx += 1;
                    if let Some(skip) = *skip_dir
                        && *idx < UPDATE_ORDER.len()
                        && UPDATE_ORDER[*idx] == skip
                    {
                        *idx += 1;
                    }
                    let nb = source_pos.relative(dir);
                    let more = *idx < UPDATE_ORDER.len();
                    let sp = *source_pos;
                    let ss = *source_state;
                    if more {
                        self.stack.push(top);
                    }
                    execute_neighbor_change(world, self, nb, sp, ss, false);
                    false
                }
            };
            let _ = push_back;
        }
        self.stack.clear();
        self.added_this_layer.clear();
        self.count = 0;
    }
}

pub fn notify_neighbors_around(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    state: u16,
) {
    updater.update_neighbors_at(world, pos, state, None);
    for dir in UPDATE_ORDER {
        let nb = pos.relative(dir);
        updater.shape_update(world, nb, dir.get_opposite(), pos);
    }
}

pub fn execute_shape_update(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    dir: Direction,
    neighbor_pos: BlockPos,
) {
    if !world.is_pos_local(pos) {
        world.enqueue_remote_neighbor(pos, neighbor_pos);
        return;
    }
    let state = world.get_block_state(pos);
    if is_air(state) {
        return;
    }
    let bare = block_name(state).strip_prefix("minecraft:").unwrap_or("");
    if bare == "observer" {
        components::on_observer_shape_update(world, pos, state, dir);
    } else if bare == "repeater" {
        components::on_repeater_shape_update(world, updater, pos, state, dir);
    } else if bare == "redstone_wire" {
        wire::on_wire_shape_update(world, pos, state);
    }
}

pub fn execute_neighbor_change(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    from_pos: BlockPos,
    from_state: u16,
    moved_by_piston: bool,
) {
    let _ = moved_by_piston;
    if !world.is_pos_local(pos) {
        world.enqueue_remote_neighbor(pos, from_pos);
        return;
    }
    let state = world.get_block_state(pos);
    if is_air(state) {
        return;
    }
    let fluid = FluidState::from_block_state(state);
    if fluid.kind != FluidKind::Empty {
        struct Adapter<'a>(&'a mut dyn RedstoneWorld);
        impl FluidWorld for Adapter<'_> {
            fn get_block_state(&self, pos: BlockPos) -> u16 {
                self.0.get_block_state(pos)
            }
            fn set_fluid_block(&mut self, pos: BlockPos, new_state: u16, _old_state: u16) {
                self.0.set_block_state(pos, new_state, None);
            }
            fn schedule_fluid_tick(&mut self, pos: BlockPos, kind: FluidKind, delay: u64) {
                self.0.schedule_fluid_tick(pos, kind, delay);
            }
        }
        let mut ad = Adapter(world);
        if !check_lava_water_reaction(&mut ad, pos) {
            ad.schedule_fluid_tick(pos, fluid.kind, fluid.kind.tick_delay());
        }
        return;
    }

    let bare = block_name(state).strip_prefix("minecraft:").unwrap_or("");
    match bare {
        "redstone_wire" => {
            wire::on_wire_neighbor_changed(world, updater, pos, state, from_state);
        }
        "redstone_torch" | "redstone_wall_torch" => {
            components::on_torch_neighbor_changed(world, updater, pos, state);
        }
        "repeater" => {
            components::on_repeater_neighbor_changed(world, updater, pos, state);
        }
        "comparator" => {
            components::on_comparator_neighbor_changed(world, updater, pos, state);
        }
        "redstone_lamp" => {
            components::on_lamp_neighbor_changed(world, updater, pos, state);
        }
        "piston" | "sticky_piston" => {
            piston::check_if_extend(world, pos, state);
        }
        "tnt" => {
            if super::signals::has_neighbor_signal(world, pos, true) {
                let air =
                    crate::world::level::block_state_props::default_state_by_name("minecraft:air")
                        .unwrap_or(0);
                world.set_block_state(pos, air, None);
                world.ignite_tnt(pos);
                updater.update_neighbors_at(world, pos, air, None);
            }
        }
        "dispenser" | "dropper" => {
            components::on_dispenser_neighbor_changed(world, pos, state);
        }
        "hopper" => {
            let powered = super::signals::has_neighbor_signal(world, pos, true);
            let target = if powered { "false" } else { "true" };
            if crate::world::level::block_state_props::get_state_property(state, "enabled")
                != Some(target)
                && let Some(next) = crate::world::level::block_state_props::with_state_property(
                    state, "enabled", target,
                )
            {
                world.set_block_state(pos, next, None);
            }
        }
        _ if bare.ends_with("_door")
            || bare.ends_with("_trapdoor")
            || bare.ends_with("_fence_gate") =>
        {
            components::on_door_or_gate_neighbor_changed(world, updater, pos, state);
        }
        _ => {
            components::check_pop_neighbor(world, updater, pos, state);
        }
    }
}

/// Runs a scheduled block tick at `pos`.
pub fn run_scheduled_block_tick(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    target_block_reg_id: i32,
) {
    let state = world.get_block_state(pos);
    if block_registry_id(state) != target_block_reg_id {
        return;
    }
    let bare = block_name(state).strip_prefix("minecraft:").unwrap_or("");
    match bare {
        "redstone_torch" | "redstone_wall_torch" => {
            components::tick_torch(world, updater, pos, state);
        }
        "repeater" => {
            components::tick_repeater(world, updater, pos, state);
        }
        "comparator" => {
            components::tick_comparator(world, updater, pos, state);
        }
        "observer" => {
            components::tick_observer(world, updater, pos, state);
        }
        "redstone_lamp" => {
            components::tick_lamp(world, updater, pos, state);
        }
        "dispenser" | "dropper" => {
            components::tick_dispenser(world, updater, pos, state);
        }
        _ if bare.ends_with("_button") => {
            components::tick_button(world, updater, pos, state);
        }
        _ if bare.ends_with("_pressure_plate") => {
            components::tick_pressure_plate(world, updater, pos, state);
        }
        _ => {}
    }
}

/// Hook called right after placing a block (`use_item_on` or `/setblock`).
pub fn on_block_placed(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    state: u16,
) {
    let fluid = FluidState::from_block_state(state);
    if fluid.kind != FluidKind::Empty {
        world.schedule_fluid_tick(pos, fluid.kind, fluid.kind.tick_delay());
    }
    let bare = block_name(state).strip_prefix("minecraft:").unwrap_or("");
    match bare {
        "redstone_wire" => {
            let conn = wire::get_connection_state(world, state, pos);
            if conn != state {
                world.set_block_state(pos, conn, None);
            }
            wire::update_power_strength(world, updater, pos, conn);
        }
        "redstone_torch" | "redstone_wall_torch" | "redstone_block" => {
            updater.update_neighbors_at(world, pos, state, None);
            if bare != "redstone_block" {
                components::on_torch_neighbor_changed(world, updater, pos, state);
            }
        }
        "repeater" => {
            let locked = components::is_repeater_locked(world, pos, state);
            let st = if locked {
                crate::world::level::block_state_props::with_state_property(state, "locked", "true")
                    .unwrap_or(state)
            } else {
                state
            };
            if st != state {
                world.set_block_state(pos, st, None);
            }
            components::on_repeater_neighbor_changed(world, updater, pos, st);
        }
        "comparator" => {
            components::on_comparator_neighbor_changed(world, updater, pos, state);
        }
        "piston" | "sticky_piston" => {
            piston::check_if_extend(world, pos, state);
        }
        _ => {}
    }
    notify_neighbors_around(world, updater, pos, state);
}
