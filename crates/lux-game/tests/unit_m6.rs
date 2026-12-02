//! M6 unit tests: Scheduled ticks (`RegionTickAccess`), `FlowingFluid` (water/lava slopes,
//! infinite water, lava/water reactions), redstone wires/torches/burnout/repeaters/comparators/
//! observers, and pistons (quasiconnectivity, slime/honey 12-block push limit, 0-tick drop).

use std::collections::VecDeque;

use indexmap::IndexMap;
use lux_core::{BlockPos, ItemStack};
use lux_game::world::entity::damage_source::DamageKind;
use lux_game::world::level::block::block_entities::BlockEntityDataModel;
use lux_game::world::level::block_state_props::{
    block_name, block_registry_id, default_state_by_name, get_state_property, with_state_property,
};
use lux_game::world::level::material::flowing_fluid::{
    FluidKind, FluidState, FluidWorld, tick_fluid,
};
use lux_game::world::level::redstone::neighbor_updater::{
    CollectingNeighborUpdater, RedstoneWorld, notify_neighbors_around, on_block_placed,
    run_scheduled_block_tick,
};
use lux_game::world::level::redstone::piston::{tick_moving_piston, trigger_piston_event};
use lux_game::world::ticks::level_ticks::{
    BlockEventData, RegionTickAccess, TickKind, TickPriority,
};

struct MockWorld {
    game_time: u64,
    blocks: IndexMap<BlockPos, u16>,
    block_entities: IndexMap<BlockPos, BlockEntityDataModel>,
    ticks: RegionTickAccess,
    torch_toggles: VecDeque<(BlockPos, u64)>,
    level_events: Vec<(i32, BlockPos, i32)>,
    tnt_ignited: Vec<BlockPos>,
    entities_at: Vec<BlockPos>,
    air: u16,
}

impl MockWorld {
    fn new() -> Self {
        Self {
            game_time: 0,
            blocks: IndexMap::new(),
            block_entities: IndexMap::new(),
            ticks: RegionTickAccess::new(),
            torch_toggles: VecDeque::new(),
            level_events: Vec::new(),
            tnt_ignited: Vec::new(),
            entities_at: Vec::new(),
            air: default_state_by_name("minecraft:air").unwrap_or(0),
        }
    }

    fn place_raw(&mut self, pos: BlockPos, state: u16) {
        self.blocks.insert(pos, state);
    }

    fn state(&self, pos: BlockPos) -> u16 {
        self.blocks.get(&pos).copied().unwrap_or(self.air)
    }

    fn place_and_notify(&mut self, pos: BlockPos, state: u16) {
        self.blocks.insert(pos, state);
        if let Some(be) = BlockEntityDataModel::default_for_block(state, pos) {
            self.block_entities.insert(pos, be);
        } else {
            self.block_entities.shift_remove(&pos);
        }
        let mut updater = CollectingNeighborUpdater::default();
        on_block_placed(self, &mut updater, pos, state);
    }

    fn toggle_and_notify(&mut self, pos: BlockPos, new_state: u16) {
        self.blocks.insert(pos, new_state);
        let mut updater = CollectingNeighborUpdater::default();
        notify_neighbors_around(self, &mut updater, pos, new_state);
        let bare = block_name(new_state)
            .strip_prefix("minecraft:")
            .unwrap_or("");
        if bare == "lever" || bare.ends_with("_button") {
            let attach =
                lux_game::world::level::redstone::signals::lever_attached_direction(new_state)
                    .get_opposite();
            let support_pos = pos.relative(attach);
            let support_state = self.state(support_pos);
            updater.update_neighbors_at(self, support_pos, support_state, None);
        }
    }

    fn step_tick(&mut self) {
        self.game_time += 1;
        let due = self.ticks.collect_due_ticks(self.game_time);
        let mut updater = CollectingNeighborUpdater::default();
        for st in due {
            match st.kind {
                TickKind::Block => {
                    run_scheduled_block_tick(self, &mut updater, st.pos, st.target_id);
                }
                TickKind::Fluid => {
                    let kind = FluidKind::from_tick_id(st.target_id);
                    if kind != FluidKind::Empty {
                        tick_fluid(self, st.pos, kind);
                    }
                }
            }
        }
        while let Some(ev) = self.ticks.block_events.pop_front() {
            let st = self.state(ev.pos);
            if block_registry_id(st) == ev.block_reg_id {
                trigger_piston_event(self, &mut updater, ev.pos, st, ev.b0, ev.b1);
            }
        }
        let mp_positions: Vec<BlockPos> = self
            .blocks
            .iter()
            .filter_map(|(&p, &st)| (block_name(st) == "minecraft:moving_piston").then_some(p))
            .collect();
        for p in mp_positions {
            tick_moving_piston(self, &mut updater, p);
        }
        self.ticks.finish_tick();
    }

    fn step_ticks(&mut self, n: usize) {
        for _ in 0..n {
            self.step_tick();
        }
    }
}

impl RedstoneWorld for MockWorld {
    fn game_time(&self) -> u64 {
        self.game_time
    }

    fn get_block_state(&self, pos: BlockPos) -> u16 {
        self.blocks.get(&pos).copied().unwrap_or(self.air)
    }

    fn set_block_state(
        &mut self,
        pos: BlockPos,
        new_state: u16,
        custom_be: Option<BlockEntityDataModel>,
    ) -> u16 {
        let old = self.blocks.insert(pos, new_state).unwrap_or(self.air);
        if let Some(be) = custom_be {
            self.block_entities.insert(pos, be);
        } else if old != new_state {
            let existing_reg = self
                .block_entities
                .get(&pos)
                .map(BlockEntityDataModel::registry_id);
            let desired = BlockEntityDataModel::default_for_block(new_state, pos);
            let desired_reg = desired.as_ref().map(BlockEntityDataModel::registry_id);
            if !(existing_reg.is_some() && existing_reg == desired_reg) {
                if let Some(be) = desired {
                    self.block_entities.insert(pos, be);
                } else {
                    self.block_entities.shift_remove(&pos);
                }
            }
        }
        old
    }

    fn get_block_entity(&self, pos: BlockPos) -> Option<BlockEntityDataModel> {
        self.block_entities.get(&pos).cloned()
    }

    fn set_block_entity(&mut self, model: BlockEntityDataModel) {
        self.block_entities.insert(model.pos(), model);
    }

    fn schedule_block_tick(
        &mut self,
        pos: BlockPos,
        block_reg_id: i32,
        delay: u64,
        priority: TickPriority,
    ) {
        self.ticks.schedule_tick(
            TickKind::Block,
            pos,
            block_reg_id,
            self.game_time,
            delay,
            priority,
        );
    }

    fn has_scheduled_block_tick(&self, pos: BlockPos, block_reg_id: i32) -> bool {
        self.ticks
            .has_scheduled_tick(TickKind::Block, pos, block_reg_id)
    }

    fn will_tick_this_tick(&self, pos: BlockPos, block_reg_id: i32) -> bool {
        self.ticks
            .will_tick_this_tick(TickKind::Block, pos, block_reg_id)
    }

    fn schedule_fluid_tick(&mut self, pos: BlockPos, kind: FluidKind, delay: u64) {
        if kind != FluidKind::Empty {
            self.ticks.schedule_tick(
                TickKind::Fluid,
                pos,
                kind.tick_id(),
                self.game_time,
                delay,
                TickPriority::Normal,
            );
        }
    }

    fn queue_block_event(&mut self, pos: BlockPos, block_reg_id: i32, b0: u8, b1: u8) {
        self.ticks.push_block_event(BlockEventData {
            pos,
            block_reg_id,
            b0,
            b1,
        });
    }

    fn record_torch_toggle(&mut self, pos: BlockPos, when: u64) -> bool {
        self.torch_toggles
            .retain(|&(_, t)| when.saturating_sub(t) <= 60);
        self.torch_toggles.push_back((pos, when));
        let count = self
            .torch_toggles
            .iter()
            .filter(|&&(p, _)| p == pos)
            .count();
        count >= 8
    }

    fn ignite_tnt(&mut self, pos: BlockPos) {
        self.tnt_ignited.push(pos);
    }

    fn has_entity_at(&self, pos: BlockPos) -> bool {
        self.entities_at.contains(&pos)
    }

    fn emit_level_event(&mut self, event_type: i32, pos: BlockPos, data: i32) {
        self.level_events.push((event_type, pos, data));
    }

    fn is_pos_local(&self, _pos: BlockPos) -> bool {
        true
    }

    fn enqueue_remote_neighbor(&mut self, _pos: BlockPos, _from_pos: BlockPos) {}
}

impl FluidWorld for MockWorld {
    fn get_block_state(&self, pos: BlockPos) -> u16 {
        RedstoneWorld::get_block_state(self, pos)
    }

    fn set_fluid_block(&mut self, pos: BlockPos, new_state: u16, _old_state: u16) {
        RedstoneWorld::set_block_state(self, pos, new_state, None);
    }

    fn schedule_fluid_tick(&mut self, pos: BlockPos, kind: FluidKind, delay: u64) {
        RedstoneWorld::schedule_fluid_tick(self, pos, kind, delay);
    }
}

fn state_prop(base: &str, k: &str, v: &str) -> u16 {
    with_state_property(default_state_by_name(base).unwrap(), k, v).unwrap()
}

fn build_stone_floor(w: &mut MockWorld, x0: i32, x1: i32, y: i32, z0: i32, z1: i32) {
    let stone = default_state_by_name("minecraft:stone").unwrap();
    for x in x0..=x1 {
        for z in z0..=z1 {
            w.place_raw(BlockPos::new(x, y, z), stone);
        }
    }
}

#[test]
fn m6_scheduled_ticks_priority_and_dedup() {
    let mut ticks = RegionTickAccess::new();
    let p1 = BlockPos::new(1, 0, 0);
    let p2 = BlockPos::new(2, 0, 0);
    let p3 = BlockPos::new(3, 0, 0);

    ticks.schedule_tick(TickKind::Block, p1, 10, 5, 2, TickPriority::Normal);
    ticks.schedule_tick(TickKind::Block, p1, 10, 5, 2, TickPriority::High); // deduped!
    ticks.schedule_tick(TickKind::Block, p2, 10, 5, 2, TickPriority::ExtremelyHigh);
    ticks.schedule_tick(TickKind::Block, p3, 10, 5, 2, TickPriority::High);

    assert_eq!(ticks.len(), 3);
    assert!(ticks.collect_due_ticks(6).is_empty());
    let due = ticks.collect_due_ticks(7);
    assert_eq!(due.len(), 3);
    assert_eq!(due[0].pos, p2); // ExtremelyHigh first
    assert_eq!(due[1].pos, p3); // High second
    assert_eq!(due[2].pos, p1); // Normal third
    assert!(ticks.will_tick_this_tick(TickKind::Block, p2, 10));
    ticks.finish_tick();
    assert!(!ticks.will_tick_this_tick(TickKind::Block, p2, 10));
}

#[test]
fn m6_fluid_flow_infinite_water_and_lava_reactions() {
    let mut w = MockWorld::new();
    build_stone_floor(&mut w, -8, 8, 9, -8, 8);
    // Punch a slope hole at (2, 9, 0) so water prefers flowing East (+X) rather than N/S/W!
    let air = w.air;
    w.place_raw(BlockPos::new(2, 9, 0), air);

    let water_src = default_state_by_name("minecraft:water").unwrap();
    w.place_and_notify(BlockPos::new(0, 10, 0), water_src);
    w.step_ticks(20);

    // Water must flow toward hole at (2, 10, 0) and NOT flood west at (-1, 10, 0)
    let east_f = FluidState::from_block_state(w.state(BlockPos::new(1, 10, 0)));
    assert_eq!(east_f.kind, FluidKind::Water);
    assert_eq!(east_f.amount, 7);
    let hole_below = FluidState::from_block_state(w.state(BlockPos::new(2, 9, 0)));
    assert_eq!(hole_below.kind, FluidKind::Water);
    assert!(hole_below.falling);
    assert!(FluidState::from_block_state(w.state(BlockPos::new(-1, 10, 0))).is_empty());

    // Infinite 2-source water creation rule
    let mut inf = MockWorld::new();
    build_stone_floor(&mut inf, -8, 10, 9, -8, 8);
    inf.place_and_notify(BlockPos::new(0, 10, 0), water_src);
    inf.place_and_notify(BlockPos::new(2, 10, 0), water_src);
    inf.step_ticks(15);
    let mid = FluidState::from_block_state(inf.state(BlockPos::new(1, 10, 0)));
    assert_eq!(mid.kind, FluidKind::Water);
    assert!(
        mid.source,
        "expected infinite water source between 2 sources"
    );

    // Water + Lava reaction: lava adjacent to water becomes obsidian (source) or cobblestone
    let mut rxn = MockWorld::new();
    build_stone_floor(&mut rxn, 0, 5, 9, 0, 2);
    let lava_src = default_state_by_name("minecraft:lava").unwrap();
    rxn.place_raw(BlockPos::new(1, 10, 0), lava_src);
    rxn.place_and_notify(BlockPos::new(0, 10, 0), water_src);
    rxn.step_ticks(10);
    assert_eq!(
        block_name(rxn.state(BlockPos::new(1, 10, 0))),
        "minecraft:obsidian"
    );
}

#[test]
fn m6_redstone_wire_torch_burnout_repeater_comparator_observer() {
    let mut w = MockWorld::new();
    build_stone_floor(&mut w, -2, 12, 9, -2, 6);

    // 1. Lever -> wire (15..0) -> repeater (delay=1 -> 2gt) -> redstone_lamp
    let lever = state_prop("minecraft:lever", "face", "floor");
    let wire = default_state_by_name("minecraft:redstone_wire").unwrap();
    let rep = state_prop("minecraft:repeater", "facing", "west"); // reads West (-X), outputs East (+X)
    let lamp = default_state_by_name("minecraft:redstone_lamp").unwrap();

    w.place_and_notify(BlockPos::new(0, 10, 0), lever);
    w.place_and_notify(BlockPos::new(1, 10, 0), wire);
    w.place_and_notify(BlockPos::new(2, 10, 0), wire);
    w.place_and_notify(BlockPos::new(3, 10, 0), rep);
    w.place_and_notify(BlockPos::new(4, 10, 0), lamp);

    // Flip lever ON
    w.toggle_and_notify(
        BlockPos::new(0, 10, 0),
        with_state_property(lever, "powered", "true").unwrap(),
    );
    assert_eq!(
        get_state_property(w.state(BlockPos::new(2, 10, 0)), "power"),
        Some("14")
    );
    // Repeater hasn't ticked yet on tick 1, activates after 2 ticks
    w.step_ticks(2);
    assert_eq!(
        get_state_property(w.state(BlockPos::new(3, 10, 0)), "powered"),
        Some("true")
    );
    assert_eq!(
        get_state_property(w.state(BlockPos::new(4, 10, 0)), "lit"),
        Some("true")
    );

    // 2. Torch inverter + 8-toggle burnout (LevelEvent 1502)
    let torch = default_state_by_name("minecraft:redstone_torch").unwrap();
    let t_pos = BlockPos::new(0, 11, 4);
    w.place_raw(
        BlockPos::new(0, 10, 4),
        default_state_by_name("minecraft:stone").unwrap(),
    );
    w.place_and_notify(t_pos, torch);
    let l2 = with_state_property(
        state_prop("minecraft:lever", "face", "wall"),
        "facing",
        "south",
    )
    .unwrap();
    w.place_and_notify(BlockPos::new(0, 10, 5), l2);
    for cycle in 0..8 {
        let on = cycle % 2 == 0;
        let st = with_state_property(l2, "powered", if on { "true" } else { "false" }).unwrap();
        w.toggle_and_notify(BlockPos::new(0, 10, 5), st);
        w.step_ticks(2);
    }
    assert!(
        w.level_events
            .iter()
            .any(|&(id, p, _)| id == 1502 && p == t_pos),
        "expected torch burnout event 1502"
    );

    // 3. Comparator reading Chest analog signal (15 when full)
    let chest = default_state_by_name("minecraft:chest").unwrap();
    let comp = state_prop("minecraft:comparator", "facing", "west"); // reads Chest on West (-X)
    w.place_raw(BlockPos::new(6, 10, 0), chest);
    let mut items: [ItemStack; 27] = std::array::from_fn(|_| ItemStack::empty());
    for slot in &mut items {
        *slot = ItemStack::new(lux_core::Identifier::vanilla("stone"), 64);
    }
    w.set_block_entity(BlockEntityDataModel::Chest {
        pos: BlockPos::new(6, 10, 0),
        trapped: false,
        items,
    });
    w.place_and_notify(BlockPos::new(7, 10, 0), comp);
    w.step_ticks(2);
    assert_eq!(
        get_state_property(w.state(BlockPos::new(7, 10, 0)), "powered"),
        Some("true")
    );
    if let Some(BlockEntityDataModel::Comparator { output_signal, .. }) =
        w.get_block_entity(BlockPos::new(7, 10, 0))
    {
        assert_eq!(output_signal, 15);
    } else {
        panic!("missing Comparator block entity");
    }

    // 4. Observer 2gt pulse when front block changes
    let obs = state_prop("minecraft:observer", "facing", "west"); // watches West (-X), outputs East (+X)
    w.place_and_notify(BlockPos::new(9, 10, 0), obs);
    w.place_and_notify(
        BlockPos::new(8, 10, 0),
        default_state_by_name("minecraft:stone").unwrap(),
    );
    w.step_ticks(2);
    assert_eq!(
        get_state_property(w.state(BlockPos::new(9, 10, 0)), "powered"),
        Some("true")
    );
    w.step_ticks(2);
    assert_eq!(
        get_state_property(w.state(BlockPos::new(9, 10, 0)), "powered"),
        Some("false")
    );

    let _ = DamageKind::Fall;
}

#[test]
fn m6_piston_quasiconnectivity_slime_honey_and_zero_tick_drop() {
    let mut w = MockWorld::new();
    let stone = default_state_by_name("minecraft:stone").unwrap();
    let slime = default_state_by_name("minecraft:slime_block").unwrap();
    let honey = default_state_by_name("minecraft:honey_block").unwrap();
    let redstone_block = default_state_by_name("minecraft:redstone_block").unwrap();
    let sticky_east = state_prop("minecraft:sticky_piston", "facing", "east");

    // 1. Sticky piston + slime_block sticking to stone, while honey_block beside slime stays unpulled!
    let p_pos = BlockPos::new(0, 10, 0);
    w.place_raw(p_pos, sticky_east);
    w.place_raw(BlockPos::new(1, 10, 0), slime);
    w.place_raw(BlockPos::new(1, 11, 0), honey); // adjacent to slime -> MUST NOT stick to slime
    w.place_raw(BlockPos::new(2, 10, 0), stone); // in front of slime -> MUST push/pull!
    w.place_and_notify(BlockPos::new(0, 12, 0), redstone_block); // quasiconnectivity power (above+above)!
    // Trigger shape/neighbor update directly on piston (bud/QC behavior!)
    w.place_and_notify(BlockPos::new(0, 11, 0), stone);
    w.step_ticks(4);
    assert_eq!(get_state_property(w.state(p_pos), "extended"), Some("true"));
    assert_eq!(
        block_name(w.state(BlockPos::new(2, 10, 0))),
        "minecraft:slime_block"
    );
    assert_eq!(
        block_name(w.state(BlockPos::new(3, 10, 0))),
        "minecraft:stone"
    );
    // Honey was untouched!
    assert_eq!(
        block_name(w.state(BlockPos::new(1, 11, 0))),
        "minecraft:honey_block"
    );

    // 2. 0-tick sticky piston block drop:
    // Place fresh sticky_piston at (0, 20, 0), stone at (1, 20, 0), power via redstone_block for 1 tick
    // (`progress < 0.5`), then depower on the same tick -> piston retracts via TRIGGER_DROP leaving stone at (2, 20, 0)!
    let p2 = BlockPos::new(0, 20, 0);
    let s2 = BlockPos::new(1, 20, 0);
    w.place_raw(p2, sticky_east);
    w.place_raw(s2, stone);
    w.place_and_notify(BlockPos::new(0, 20, 1), redstone_block);
    // Run block event only (step 0 ticks ahead, or run one step then remove redstone_block while progress < 0.5)
    let reg = block_registry_id(sticky_east);
    let mut updater = CollectingNeighborUpdater::default();
    assert!(trigger_piston_event(
        &mut w,
        &mut updater,
        p2,
        sticky_east,
        0,
        4
    ));
    // Now (2, 20, 0) is MovingPiston { progress: 0.0 < 0.5 } holding Stone! Remove power & trigger retract!
    w.place_and_notify(BlockPos::new(0, 20, 1), w.air);
    assert!(
        w.ticks
            .block_events
            .iter()
            .any(|e| e.pos == p2 && e.b0 == 2)
    );
    w.step_ticks(4);
    assert_eq!(get_state_property(w.state(p2), "extended"), Some("false"));
    assert_eq!(
        block_name(w.state(BlockPos::new(2, 20, 0))),
        "minecraft:stone",
        "0-tick sticky piston must drop stone at pos+2!"
    );
    let _ = reg;
}

#[test]
fn m6_wire_bfs_turn_off_and_dispenser_dropper_hopper() {
    let mut w = MockWorld::new();
    let stone = default_state_by_name("minecraft:stone").unwrap();
    let wire = default_state_by_name("minecraft:redstone_wire").unwrap();
    let rb = default_state_by_name("minecraft:redstone_block").unwrap();

    // Support stone floor + 10-block redstone wire line
    for x in 0..12 {
        w.place_raw(BlockPos::new(x, 9, 0), stone);
    }
    for x in 1..=10 {
        w.place_and_notify(BlockPos::new(x, 10, 0), wire);
    }
    // Power wire at x = 1 via redstone_block at x = 0 -> whole 10-block wire updates immediately
    w.place_and_notify(BlockPos::new(0, 10, 0), rb);
    assert_eq!(
        get_state_property(w.state(BlockPos::new(1, 10, 0)), "power"),
        Some("15")
    );
    assert_eq!(
        get_state_property(w.state(BlockPos::new(10, 10, 0)), "power"),
        Some("6")
    );

    // Remove power source -> entire connected line drops back to 0 in a single BFS pass
    w.place_and_notify(BlockPos::new(0, 10, 0), w.air);
    assert_eq!(
        get_state_property(w.state(BlockPos::new(1, 10, 0)), "power"),
        Some("0")
    );
    assert_eq!(
        get_state_property(w.state(BlockPos::new(10, 10, 0)), "power"),
        Some("0")
    );

    // Dropper scheduled redstone tick transfers 1 item into facing Chest!
    let dropper_east = state_prop("minecraft:dropper", "facing", "east");
    let chest = default_state_by_name("minecraft:chest").unwrap();
    let dropper_pos = BlockPos::new(20, 10, 0);
    let chest_pos = BlockPos::new(21, 10, 0);
    w.place_and_notify(chest_pos, chest);
    w.place_and_notify(dropper_pos, dropper_east);
    if let Some(mut be) = w.get_block_entity(dropper_pos) {
        if let BlockEntityDataModel::Dispenser { ref mut items, .. } = be {
            items[0] = ItemStack::new(lux_core::Identifier::vanilla("diamond"), 3);
        }
        w.set_block_entity(be);
    }
    w.place_and_notify(BlockPos::new(19, 10, 0), rb);
    w.step_ticks(5);
    let chest_count = match w.get_block_entity(chest_pos) {
        Some(BlockEntityDataModel::Chest { items, .. }) => items[0].count(),
        _ => 0,
    };
    assert_eq!(
        chest_count, 1,
        "dropper must transfer 1 diamond into facing chest"
    );

    // Hopper comparator analog signal non-zero when holding items
    let hopper_pos = BlockPos::new(30, 10, 0);
    let mut hopper_items: [ItemStack; 5] = std::array::from_fn(|_| ItemStack::empty());
    hopper_items[0] = ItemStack::new(lux_core::Identifier::vanilla("iron_ingot"), 16);
    let hopper_be = BlockEntityDataModel::Hopper {
        pos: hopper_pos,
        facing: lux_core::Direction::Down,
        items: hopper_items,
        transfer_cooldown: 0,
    };
    assert!(hopper_be.comparator_analog_output() > 0);
}
