//! port: net.minecraft.world.level.block.piston.PistonBaseBlock @26.3
//! port: net.minecraft.world.level.block.piston.PistonStructureResolver @26.3
//! port: net.minecraft.world.level.block.piston.PistonMovingBlockEntity @26.3

use indexmap::IndexMap;
use lux_core::{BlockPos, Direction};

use crate::world::level::block::block_entities::BlockEntityDataModel;
use crate::world::level::block_state_props::{
    PushReaction, block_behaviour, block_name, block_registry_id, default_state_by_name,
    get_state_property, is_air, push_reaction, with_state_property,
};

use super::neighbor_updater::{CollectingNeighborUpdater, RedstoneWorld};
use super::signals::has_signal;

pub const MAX_PUSH_DEPTH: usize = 12;
pub const TRIGGER_EXTEND: u8 = 0;
pub const TRIGGER_CONTRACT: u8 = 1;
pub const TRIGGER_DROP: u8 = 2;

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

fn is_sticky_block(state: u16) -> bool {
    matches!(
        block_name(state),
        "minecraft:slime_block" | "minecraft:honey_block"
    )
}

fn can_stick_to_each_other(a: u16, b: u16) -> bool {
    let na = block_name(a);
    let nb = block_name(b);
    if (na == "minecraft:honey_block" && nb == "minecraft:slime_block")
        || (na == "minecraft:slime_block" && nb == "minecraft:honey_block")
    {
        return false;
    }
    is_sticky_block(a) || is_sticky_block(b)
}

pub fn is_pushable(
    state: u16,
    pos: BlockPos,
    push_dir: Direction,
    allow_destroyable: bool,
    connection_dir: Direction,
) -> bool {
    if pos.y < -64 || pos.y >= 320 {
        return false;
    }
    if is_air(state) {
        return true;
    }
    if (push_dir == Direction::Down && pos.y == -64) || (push_dir == Direction::Up && pos.y == 319)
    {
        return false;
    }
    let bare = block_name(state).strip_prefix("minecraft:").unwrap_or("");
    if matches!(bare, "piston" | "sticky_piston") {
        if get_state_property(state, "extended") == Some("true") {
            return false;
        }
    } else {
        if block_behaviour(state).hardness < 0.0 {
            return false;
        }
        match push_reaction(state) {
            PushReaction::Block | PushReaction::Ignore => return false,
            PushReaction::Destroy => return allow_destroyable,
            PushReaction::PushOnly => return push_dir == connection_dir,
            PushReaction::Normal => {}
        }
    }
    block_behaviour(state).block_entity_type.is_none()
}

pub struct PistonStructureResolver {
    piston_pos: BlockPos,
    piston_dir: Direction,
    extending: bool,
    start_pos: BlockPos,
    push_dir: Direction,
    pub to_push: Vec<BlockPos>,
    pub to_destroy: Vec<BlockPos>,
}

impl PistonStructureResolver {
    pub fn new(piston_pos: BlockPos, dir: Direction, extending: bool) -> Self {
        let (push_dir, start_pos) = if extending {
            (dir, piston_pos.relative(dir))
        } else {
            (dir.get_opposite(), piston_pos.relative_n(dir, 2))
        };
        Self {
            piston_pos,
            piston_dir: dir,
            extending,
            start_pos,
            push_dir,
            to_push: Vec::new(),
            to_destroy: Vec::new(),
        }
    }

    pub fn resolve(&mut self, world: &dyn RedstoneWorld) -> bool {
        self.to_push.clear();
        self.to_destroy.clear();
        let next = world.get_block_state(self.start_pos);
        if !is_pushable(next, self.start_pos, self.push_dir, false, self.piston_dir) {
            if self.extending && push_reaction(next) == PushReaction::Destroy {
                self.to_destroy.push(self.start_pos);
                return true;
            }
            return false;
        }
        if !self.add_block_line(world, self.start_pos, self.push_dir) {
            return false;
        }
        let mut i = 0;
        while i < self.to_push.len() {
            let pos = self.to_push[i];
            if is_sticky_block(world.get_block_state(pos)) && !self.add_branching_blocks(world, pos)
            {
                return false;
            }
            i += 1;
        }
        true
    }

    fn add_block_line(
        &mut self,
        world: &dyn RedstoneWorld,
        start: BlockPos,
        direction: Direction,
    ) -> bool {
        let mut next = world.get_block_state(start);
        if is_air(next)
            || !is_pushable(next, start, self.push_dir, false, direction)
            || start == self.piston_pos
            || self.to_push.contains(&start)
        {
            return true;
        }

        let mut block_count = 1i32;
        if (block_count as usize) + self.to_push.len() > MAX_PUSH_DEPTH {
            return false;
        }

        while is_sticky_block(next) {
            let pos = start.relative_n(self.push_dir.get_opposite(), block_count);
            let prev = next;
            next = world.get_block_state(pos);
            if is_air(next)
                || !can_stick_to_each_other(prev, next)
                || !is_pushable(
                    next,
                    pos,
                    self.push_dir,
                    false,
                    self.push_dir.get_opposite(),
                )
                || pos == self.piston_pos
            {
                break;
            }
            block_count += 1;
            if (block_count as usize) + self.to_push.len() > MAX_PUSH_DEPTH {
                return false;
            }
        }

        let mut blocks_added = 0usize;
        for i in (0..block_count).rev() {
            self.to_push
                .push(start.relative_n(self.push_dir.get_opposite(), i));
            blocks_added += 1;
        }

        let mut i = 1i32;
        loop {
            let posx = start.relative_n(self.push_dir, i);
            if let Some(collision_pos) = self.to_push.iter().position(|&p| p == posx) {
                self.reorder_list_at_collision(blocks_added, collision_pos);
                for j in 0..=(collision_pos + blocks_added).min(self.to_push.len() - 1) {
                    let bp = self.to_push[j];
                    if is_sticky_block(world.get_block_state(bp))
                        && !self.add_branching_blocks(world, bp)
                    {
                        return false;
                    }
                }
                return true;
            }

            next = world.get_block_state(posx);
            if is_air(next) {
                return true;
            }
            if !is_pushable(next, posx, self.push_dir, true, self.push_dir)
                || posx == self.piston_pos
            {
                return false;
            }
            if push_reaction(next) == PushReaction::Destroy {
                self.to_destroy.push(posx);
                return true;
            }
            if self.to_push.len() >= MAX_PUSH_DEPTH {
                return false;
            }
            self.to_push.push(posx);
            blocks_added += 1;
            i += 1;
        }
    }

    fn reorder_list_at_collision(&mut self, blocks_added: usize, collision_pos: usize) {
        let split_end = self.to_push.len().saturating_sub(blocks_added);
        let head = self.to_push[..collision_pos].to_vec();
        let last_line = self.to_push[split_end..].to_vec();
        let mid = self.to_push[collision_pos..split_end].to_vec();
        self.to_push.clear();
        self.to_push.extend(head);
        self.to_push.extend(last_line);
        self.to_push.extend(mid);
    }

    fn add_branching_blocks(&mut self, world: &dyn RedstoneWorld, from_pos: BlockPos) -> bool {
        let from_state = world.get_block_state(from_pos);
        for dir in Direction::VALUES {
            if dir.get_axis() != self.push_dir.get_axis() {
                let nb = from_pos.relative(dir);
                let nb_st = world.get_block_state(nb);
                if can_stick_to_each_other(nb_st, from_state)
                    && !self.add_block_line(world, nb, dir)
                {
                    return false;
                }
            }
        }
        true
    }
}

/// Mojang `PistonBaseBlock#getNeighborSignal` with true Quasiconnectivity (checks `pos` AND `pos.above()`).
pub fn get_piston_neighbor_signal(
    world: &dyn RedstoneWorld,
    pos: BlockPos,
    push_dir: Direction,
) -> bool {
    for dir in Direction::VALUES {
        if dir != push_dir && has_signal(world, pos.relative(dir), dir, true) {
            return true;
        }
    }
    if has_signal(world, pos, Direction::Down, true) {
        return true;
    }
    let above = pos.above();
    for dir in Direction::VALUES {
        if dir != Direction::Down && has_signal(world, above.relative(dir), dir, true) {
            return true;
        }
    }
    false
}

pub fn check_if_extend(world: &mut dyn RedstoneWorld, pos: BlockPos, state: u16) {
    let dir = dir_from_prop(get_state_property(state, "facing"));
    let extended = get_state_property(state, "extended") == Some("true");
    let extend = get_piston_neighbor_signal(world, pos, dir);
    let reg = block_registry_id(state);
    if extend && !extended {
        let mut resolver = PistonStructureResolver::new(pos, dir, true);
        if resolver.resolve(world) {
            world.queue_block_event(pos, reg, TRIGGER_EXTEND, dir.get_3d_data_value() as u8);
        }
    } else if !extend && extended {
        let pushed_pos = pos.relative_n(dir, 2);
        let pushed_st = world.get_block_state(pushed_pos);
        let mut event = TRIGGER_CONTRACT;
        if block_name(pushed_st) == "minecraft:moving_piston"
            && dir_from_prop(get_state_property(pushed_st, "facing")) == dir
            && let Some(BlockEntityDataModel::MovingPiston {
                extending: true,
                progress,
                last_ticked,
                ..
            }) = world.get_block_entity(pushed_pos)
            && (progress < 0.5 || last_ticked == world.game_time() as i64)
        {
            event = TRIGGER_DROP;
        }
        world.queue_block_event(pos, reg, event, dir.get_3d_data_value() as u8);
    }
}

pub fn trigger_piston_event(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
    state: u16,
    b0: u8,
    b1: u8,
) -> bool {
    let bare = block_name(state).strip_prefix("minecraft:").unwrap_or("");
    if !matches!(bare, "piston" | "sticky_piston") {
        return false;
    }
    let is_sticky = bare == "sticky_piston";
    let dir = dir_from_prop(get_state_property(state, "facing"));
    let extend_sig = get_piston_neighbor_signal(world, pos, dir);
    if extend_sig && (b0 == TRIGGER_CONTRACT || b0 == TRIGGER_DROP) {
        let ext = with_state_property(state, "extended", "true").unwrap_or(state);
        world.set_block_state(pos, ext, None);
        return false;
    }
    if !extend_sig && b0 == TRIGGER_EXTEND {
        return false;
    }

    if b0 == TRIGGER_EXTEND {
        if !move_blocks(world, updater, pos, dir, true, is_sticky) {
            return false;
        }
        let ext = with_state_property(state, "extended", "true").unwrap_or(state);
        world.set_block_state(pos, ext, None);
        updater.update_neighbors_at(world, pos, ext, None);
    } else if b0 == TRIGGER_CONTRACT || b0 == TRIGGER_DROP {
        let arm_pos = pos.relative(dir);
        if matches!(
            world.get_block_entity(arm_pos),
            Some(BlockEntityDataModel::MovingPiston { .. })
        ) {
            final_tick_moving_piston(world, updater, arm_pos);
        }
        let moving_base = default_state_by_name("minecraft:moving_piston").unwrap_or(0);
        let moving_st = with_state_property(moving_base, "facing", dir_name(dir))
            .and_then(|s| {
                with_state_property(s, "type", if is_sticky { "sticky" } else { "normal" })
            })
            .unwrap_or(moving_base);
        let retract_face = Direction::VALUES
            .get((b1 as usize) & 7)
            .copied()
            .unwrap_or(dir);
        let base_default = default_state_by_name(block_name(state)).unwrap_or(state);
        let moved_piston =
            with_state_property(base_default, "facing", dir_name(retract_face)).unwrap_or(state);
        world.set_block_state(
            pos,
            moving_st,
            Some(BlockEntityDataModel::MovingPiston {
                pos,
                moved_state: moved_piston,
                facing: dir,
                extending: false,
                source: true,
                progress: 0.0,
                progress_o: 0.0,
                last_ticked: world.game_time() as i64,
            }),
        );
        updater.update_neighbors_at(world, pos, moving_st, None);

        if is_sticky {
            let two_pos = pos.relative_n(dir, 2);
            let two_st = world.get_block_state(two_pos);
            let mut handled_piece = false;
            if block_name(two_st) == "minecraft:moving_piston"
                && let Some(BlockEntityDataModel::MovingPiston {
                    facing: f2,
                    extending: true,
                    ..
                }) = world.get_block_entity(two_pos)
                && f2 == dir
            {
                final_tick_moving_piston(world, updater, two_pos);
                handled_piece = true;
            }
            if !handled_piece {
                let refreshed = world.get_block_state(two_pos);
                let ok_pull = b0 == TRIGGER_CONTRACT
                    && !is_air(refreshed)
                    && is_pushable(refreshed, two_pos, dir.get_opposite(), false, dir)
                    && (push_reaction(refreshed) == PushReaction::Normal
                        || matches!(
                            block_name(refreshed),
                            "minecraft:piston" | "minecraft:sticky_piston"
                        ));
                if !ok_pull {
                    let air = default_state_by_name("minecraft:air").unwrap_or(0);
                    world.set_block_state(arm_pos, air, None);
                    updater.update_neighbors_at(world, arm_pos, air, None);
                } else {
                    move_blocks(world, updater, pos, dir, false, true);
                }
            }
        } else {
            let air = default_state_by_name("minecraft:air").unwrap_or(0);
            world.set_block_state(arm_pos, air, None);
            updater.update_neighbors_at(world, arm_pos, air, None);
        }
    }
    true
}

fn move_blocks(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    piston_pos: BlockPos,
    dir: Direction,
    extending: bool,
    is_sticky: bool,
) -> bool {
    let arm_pos = piston_pos.relative(dir);
    let air = default_state_by_name("minecraft:air").unwrap_or(0);
    if !extending && block_name(world.get_block_state(arm_pos)) == "minecraft:piston_head" {
        world.set_block_state(arm_pos, air, None);
    }

    let mut resolver = PistonStructureResolver::new(piston_pos, dir, extending);
    if !resolver.resolve(world) {
        return false;
    }

    let mut delete_after_move: IndexMap<BlockPos, u16> = IndexMap::new();
    let mut to_push_states = Vec::with_capacity(resolver.to_push.len());
    for &p in &resolver.to_push {
        let st = world.get_block_state(p);
        to_push_states.push(st);
        delete_after_move.insert(p, st);
    }

    let push_dir = if extending { dir } else { dir.get_opposite() };
    let mut to_update = Vec::with_capacity(resolver.to_push.len() + resolver.to_destroy.len());

    for &dp in resolver.to_destroy.iter().rev() {
        let st = world.get_block_state(dp);
        world.emit_level_event(2001, dp, i32::from(st));
        world.set_block_state(dp, air, None);
        to_update.push(st);
    }

    let moving_base = default_state_by_name("minecraft:moving_piston").unwrap_or(0);
    let moving_st = with_state_property(moving_base, "facing", dir_name(dir))
        .and_then(|s| with_state_property(s, "type", if is_sticky { "sticky" } else { "normal" }))
        .unwrap_or(moving_base);

    for (i, &orig_pos) in resolver.to_push.iter().enumerate().rev() {
        let cur_st = world.get_block_state(orig_pos);
        let dst = orig_pos.relative(push_dir);
        delete_after_move.shift_remove(&dst);
        world.set_block_state(
            dst,
            moving_st,
            Some(BlockEntityDataModel::MovingPiston {
                pos: dst,
                moved_state: to_push_states[i],
                facing: dir,
                extending,
                source: false,
                progress: 0.0,
                progress_o: 0.0,
                last_ticked: world.game_time() as i64,
            }),
        );
        to_update.push(cur_st);
    }

    if extending {
        let head_base = default_state_by_name("minecraft:piston_head").unwrap_or(0);
        let head_st = with_state_property(head_base, "facing", dir_name(dir))
            .and_then(|s| {
                with_state_property(s, "type", if is_sticky { "sticky" } else { "normal" })
            })
            .unwrap_or(head_base);
        delete_after_move.shift_remove(&arm_pos);
        world.set_block_state(
            arm_pos,
            moving_st,
            Some(BlockEntityDataModel::MovingPiston {
                pos: arm_pos,
                moved_state: head_st,
                facing: dir,
                extending: true,
                source: true,
                progress: 0.0,
                progress_o: 0.0,
                last_ticked: world.game_time() as i64,
            }),
        );
    }

    for (pos, _) in &delete_after_move {
        world.set_block_state(*pos, air, None);
    }

    let mut idx = 0usize;
    for &dp in resolver.to_destroy.iter().rev() {
        let old_st = to_update[idx];
        idx += 1;
        updater.update_neighbors_at(world, dp, old_st, None);
    }
    for &pp in resolver.to_push.iter().rev() {
        let old_st = to_update[idx];
        idx += 1;
        updater.update_neighbors_at(world, pp, old_st, None);
    }
    if extending {
        updater.update_neighbors_at(
            world,
            arm_pos,
            default_state_by_name("minecraft:piston_head").unwrap_or(0),
            None,
        );
    }
    true
}

pub fn final_tick_moving_piston(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
) {
    if let Some(BlockEntityDataModel::MovingPiston {
        moved_state,
        source,
        progress_o,
        ..
    }) = world.get_block_entity(pos)
        && progress_o < 1.0
        && block_name(world.get_block_state(pos)) == "minecraft:moving_piston"
    {
        let final_st = if source {
            default_state_by_name("minecraft:air").unwrap_or(0)
        } else {
            moved_state
        };
        world.set_block_state(pos, final_st, None);
        updater.neighbor_changed(world, pos, pos, final_st, true);
        updater.update_neighbors_at(world, pos, final_st, None);
    }
}

pub fn tick_moving_piston(
    world: &mut dyn RedstoneWorld,
    updater: &mut CollectingNeighborUpdater,
    pos: BlockPos,
) {
    if let Some(BlockEntityDataModel::MovingPiston {
        moved_state,
        facing,
        extending,
        source,
        mut progress,
        ..
    }) = world.get_block_entity(pos)
    {
        let game_time = world.game_time() as i64;
        let progress_o = progress;
        if progress_o >= 1.0 {
            if block_name(world.get_block_state(pos)) == "minecraft:moving_piston" {
                world.set_block_state(pos, moved_state, None);
                updater.neighbor_changed(world, pos, pos, moved_state, true);
                updater.update_neighbors_at(world, pos, moved_state, None);
            }
        } else {
            progress = (progress + 0.5).min(1.0);
            world.set_block_entity(BlockEntityDataModel::MovingPiston {
                pos,
                moved_state,
                facing,
                extending,
                source,
                progress,
                progress_o,
                last_ticked: game_time,
            });
        }
    }
}

trait BlockPosExt {
    fn relative_n(self, dir: Direction, n: i32) -> BlockPos;
}

impl BlockPosExt for BlockPos {
    fn relative_n(self, dir: Direction, n: i32) -> BlockPos {
        BlockPos::new(
            self.x + dir.step_x() * n,
            self.y + dir.step_y() * n,
            self.z + dir.step_z() * n,
        )
    }
}
