//! port: net.minecraft.world.level.material.FlowingFluid @26.3
//! port: net.minecraft.world.level.material.WaterFluid @26.3
//! port: net.minecraft.world.level.material.LavaFluid @26.3

use lux_core::{BlockPos, Direction};

use crate::world::level::block_state_props::{
    block_name, collision_shape, default_state_by_name, get_state_property, is_air,
    is_washable_by_fluid, with_state_property,
};

const HORIZONTAL: [Direction; 4] = [
    Direction::North,
    Direction::South,
    Direction::West,
    Direction::East,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FluidKind {
    Empty,
    Water,
    Lava,
}

impl FluidKind {
    pub fn tick_id(self) -> i32 {
        match self {
            Self::Empty => 0,
            Self::Water => 1,
            Self::Lava => 2,
        }
    }

    pub fn from_tick_id(id: i32) -> Self {
        match id {
            1 => Self::Water,
            2 => Self::Lava,
            _ => Self::Empty,
        }
    }

    pub fn drop_off(self) -> u8 {
        match self {
            Self::Water => 1,
            Self::Lava => 2,
            Self::Empty => 0,
        }
    }

    pub fn tick_delay(self) -> u64 {
        match self {
            Self::Water => 5,
            Self::Lava => 30,
            Self::Empty => 0,
        }
    }

    pub fn slope_find_distance(self) -> usize {
        match self {
            Self::Water => 4,
            Self::Lava => 2,
            Self::Empty => 0,
        }
    }

    pub fn can_convert_to_source(self) -> bool {
        self == Self::Water
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FluidState {
    pub kind: FluidKind,
    /// `0` for empty, `1..=8` for fluid depth (`8` = source or falling).
    pub amount: u8,
    pub source: bool,
    pub falling: bool,
}

impl FluidState {
    pub const EMPTY: Self = Self {
        kind: FluidKind::Empty,
        amount: 0,
        source: false,
        falling: false,
    };

    pub fn is_empty(self) -> bool {
        self.kind == FluidKind::Empty || self.amount == 0
    }

    pub fn from_block_state(state: u16) -> Self {
        let bare = block_name(state).strip_prefix("minecraft:").unwrap_or("");
        match bare {
            "water" | "lava" => {
                let kind = if bare == "water" {
                    FluidKind::Water
                } else {
                    FluidKind::Lava
                };
                let lvl = get_state_property(state, "level")
                    .and_then(|s| s.parse::<u8>().ok())
                    .unwrap_or(0);
                if lvl == 0 {
                    Self {
                        kind,
                        amount: 8,
                        source: true,
                        falling: false,
                    }
                } else if lvl >= 8 {
                    let rem = lvl - 8;
                    Self {
                        kind,
                        amount: 8u8.saturating_sub(rem).max(1),
                        source: false,
                        falling: true,
                    }
                } else {
                    Self {
                        kind,
                        amount: 8 - lvl,
                        source: false,
                        falling: false,
                    }
                }
            }
            _ => {
                if get_state_property(state, "waterlogged") == Some("true") {
                    Self {
                        kind: FluidKind::Water,
                        amount: 8,
                        source: true,
                        falling: false,
                    }
                } else {
                    Self::EMPTY
                }
            }
        }
    }

    pub fn legacy_level(self) -> u8 {
        if self.is_empty() || self.source {
            0
        } else {
            8 - self.amount.min(8) + if self.falling { 8 } else { 0 }
        }
    }

    pub fn to_block_state(self) -> u16 {
        let name = match self.kind {
            FluidKind::Empty => return default_state_by_name("minecraft:air").unwrap_or(0),
            FluidKind::Water => "minecraft:water",
            FluidKind::Lava => "minecraft:lava",
        };
        let base = default_state_by_name(name).unwrap_or(0);
        let lvl = self.legacy_level().to_string();
        with_state_property(base, "level", &lvl).unwrap_or(base)
    }

    pub fn own_height(self) -> f32 {
        f32::from(self.amount) / 9.0
    }
}

/// Abstract world adapter so fluids run identically inside `RegionWorld` and unit tests.
pub trait FluidWorld {
    fn get_block_state(&self, pos: BlockPos) -> u16;
    fn set_fluid_block(&mut self, pos: BlockPos, new_state: u16, old_state: u16);
    fn schedule_fluid_tick(&mut self, pos: BlockPos, kind: FluidKind, delay: u64);
}

fn is_solid_face_blocking(world: &dyn FluidWorld, pos: BlockPos) -> bool {
    let st = world.get_block_state(pos);
    if FluidState::from_block_state(st).kind != FluidKind::Empty {
        return false;
    }
    collision_shape(st).is_full_cube()
}

fn can_pass_through_wall(
    world: &dyn FluidWorld,
    source_pos: BlockPos,
    source_state: u16,
    target_pos: BlockPos,
    target_state: u16,
) -> bool {
    let _ = (world, source_pos, target_pos);
    let src_shape = collision_shape(source_state);
    let dst_shape = collision_shape(target_state);
    !src_shape.is_full_cube() && !dst_shape.is_full_cube()
}

fn can_hold_fluid(target_state: u16, target_fluid: FluidState, incoming: FluidKind) -> bool {
    if !target_fluid.is_empty() && target_fluid.kind == incoming && target_fluid.source {
        return false;
    }
    if target_fluid.kind == FluidKind::Water && incoming == FluidKind::Lava {
        return true;
    }
    if target_fluid.kind == FluidKind::Lava && incoming == FluidKind::Water {
        return false;
    }
    if get_state_property(target_state, "waterlogged").is_some() && incoming == FluidKind::Water {
        return true;
    }
    is_washable_by_fluid(target_state)
        || (target_fluid.kind == incoming && !target_fluid.source)
        || is_air(target_state)
}

fn can_maybe_pass_through(
    world: &dyn FluidWorld,
    src_pos: BlockPos,
    src_state: u16,
    dst_pos: BlockPos,
    dst_state: u16,
    dst_fluid: FluidState,
    kind: FluidKind,
) -> bool {
    !(dst_fluid.kind == kind && dst_fluid.source)
        && can_hold_fluid(dst_state, dst_fluid, kind)
        && can_pass_through_wall(world, src_pos, src_state, dst_pos, dst_state)
}

fn source_neighbor_count(world: &dyn FluidWorld, pos: BlockPos, kind: FluidKind) -> usize {
    HORIZONTAL
        .iter()
        .filter(|&&dir| {
            let f = FluidState::from_block_state(world.get_block_state(pos.relative(dir)));
            f.kind == kind && f.source
        })
        .count()
}

/// Mojang `FlowingFluid#getNewLiquid`.
pub fn get_new_liquid(world: &dyn FluidWorld, pos: BlockPos, kind: FluidKind) -> FluidState {
    let cur_state = world.get_block_state(pos);
    let mut highest_neighbor = 0u8;
    let mut neighbor_sources = 0usize;

    for dir in HORIZONTAL {
        let rel = pos.relative(dir);
        let rel_state = world.get_block_state(rel);
        let rel_fluid = FluidState::from_block_state(rel_state);
        if rel_fluid.kind == kind && can_pass_through_wall(world, pos, cur_state, rel, rel_state) {
            if rel_fluid.source {
                neighbor_sources += 1;
            }
            highest_neighbor = highest_neighbor.max(rel_fluid.amount);
        }
    }

    if neighbor_sources >= 2 && kind.can_convert_to_source() {
        let below = pos.below();
        let below_state = world.get_block_state(below);
        let below_fluid = FluidState::from_block_state(below_state);
        if (!collision_shape(below_state).is_empty() && !is_air(below_state))
            || (below_fluid.kind == kind && below_fluid.source)
        {
            return FluidState {
                kind,
                amount: 8,
                source: true,
                falling: false,
            };
        }
    }

    let above = pos.above();
    let above_state = world.get_block_state(above);
    let above_fluid = FluidState::from_block_state(above_state);
    if above_fluid.kind == kind && can_pass_through_wall(world, pos, cur_state, above, above_state)
    {
        return FluidState {
            kind,
            amount: 8,
            source: false,
            falling: true,
        };
    }

    let drop = kind.drop_off();
    if highest_neighbor <= drop {
        FluidState::EMPTY
    } else {
        FluidState {
            kind,
            amount: highest_neighbor - drop,
            source: false,
            falling: false,
        }
    }
}

fn is_water_hole(
    world: &dyn FluidWorld,
    kind: FluidKind,
    top_pos: BlockPos,
    top_state: u16,
    bot_pos: BlockPos,
    bot_state: u16,
) -> bool {
    if !can_pass_through_wall(world, top_pos, top_state, bot_pos, bot_state) {
        return false;
    }
    let bot_fluid = FluidState::from_block_state(bot_state);
    if bot_fluid.kind == kind {
        true
    } else {
        can_hold_fluid(bot_state, bot_fluid, kind)
    }
}

fn get_slope_distance(
    world: &dyn FluidWorld,
    kind: FluidKind,
    start_pos: BlockPos,
    start_state: u16,
    initial_pass: usize,
    from: Direction,
    max_dist: usize,
) -> usize {
    // Breadth-first horizontal distance search in a fixed 9x9 grid (max_dist <= 4),
    // deduplicating shared diamond cells instead of O(4^d) recursive branching.
    let mut visited = [0u64; 2];
    let mark = |visited: &mut [u64; 2], dx: i32, dz: i32| -> bool {
        let idx = ((dx + 4) + (dz + 4) * 9) as usize;
        let word = &mut visited[idx >> 6];
        let bit = 1u64 << (idx & 63);
        let fresh = (*word & bit) == 0;
        *word |= bit;
        fresh
    };
    mark(&mut visited, 0, 0);

    let mut queue = [(start_pos, start_state, initial_pass, Some(from)); 81];
    let mut head = 0usize;
    let mut tail = 1usize;

    while head < tail {
        let (pos, state, pass, blocked_dir) = queue[head];
        head += 1;
        for dir in HORIZONTAL {
            if Some(dir) == blocked_dir {
                continue;
            }
            let test_pos = pos.relative(dir);
            let dx = test_pos.x - start_pos.x;
            let dz = test_pos.z - start_pos.z;
            if dx.abs() <= 4 && dz.abs() <= 4 && !mark(&mut visited, dx, dz) {
                continue;
            }
            let test_state = world.get_block_state(test_pos);
            let test_fluid = FluidState::from_block_state(test_state);
            if can_maybe_pass_through(world, pos, state, test_pos, test_state, test_fluid, kind) {
                let below_pos = test_pos.below();
                let below_state = world.get_block_state(below_pos);
                if is_water_hole(world, kind, test_pos, test_state, below_pos, below_state) {
                    return pass;
                }
                if pass < max_dist && tail < queue.len() {
                    queue[tail] = (test_pos, test_state, pass + 1, Some(dir.get_opposite()));
                    tail += 1;
                }
            }
        }
    }
    1000
}

fn spread_to(
    world: &mut dyn FluidWorld,
    pos: BlockPos,
    existing_state: u16,
    dir: Direction,
    target_fluid: FluidState,
) {
    let existing_fluid = FluidState::from_block_state(existing_state);

    // Water + Lava interaction
    if existing_fluid.kind == FluidKind::Water && target_fluid.kind == FluidKind::Lava {
        let replacement = if dir == Direction::Down {
            default_state_by_name("minecraft:stone").unwrap_or(0)
        } else {
            default_state_by_name("minecraft:cobblestone").unwrap_or(0)
        };
        world.set_fluid_block(pos, replacement, existing_state);
        return;
    }
    if existing_fluid.kind == FluidKind::Lava && target_fluid.kind == FluidKind::Water {
        let replacement = if existing_fluid.source {
            default_state_by_name("minecraft:obsidian").unwrap_or(0)
        } else {
            default_state_by_name("minecraft:cobblestone").unwrap_or(0)
        };
        world.set_fluid_block(pos, replacement, existing_state);
        return;
    }

    // Waterlogging slab/stairs/fence if empty & supports waterlogged
    if target_fluid.kind == FluidKind::Water
        && get_state_property(existing_state, "waterlogged") == Some("false")
        && let Some(wl) = with_state_property(existing_state, "waterlogged", "true")
    {
        world.set_fluid_block(pos, wl, existing_state);
        world.schedule_fluid_tick(pos, FluidKind::Water, FluidKind::Water.tick_delay());
        return;
    }

    let next_block = target_fluid.to_block_state();
    if next_block != existing_state {
        world.set_fluid_block(pos, next_block, existing_state);
        if !target_fluid.is_empty() {
            world.schedule_fluid_tick(pos, target_fluid.kind, target_fluid.kind.tick_delay());
        }
    }
}

/// Checks if a Lava block should immediately solidify next to Water (`LavaFluid#shouldSpreadLiquid`).
pub fn check_lava_water_reaction(world: &mut dyn FluidWorld, pos: BlockPos) -> bool {
    let st = world.get_block_state(pos);
    let fluid = FluidState::from_block_state(st);
    if fluid.kind != FluidKind::Lava {
        return false;
    }
    for dir in [
        Direction::Down,
        Direction::North,
        Direction::South,
        Direction::West,
        Direction::East,
        Direction::Up,
    ] {
        if dir == Direction::Down {
            continue;
        }
        let nb = world.get_block_state(pos.relative(dir));
        let nb_fluid = FluidState::from_block_state(nb);
        if nb_fluid.kind == FluidKind::Water {
            let replacement = if fluid.source {
                default_state_by_name("minecraft:obsidian").unwrap_or(0)
            } else {
                default_state_by_name("minecraft:cobblestone").unwrap_or(0)
            };
            world.set_fluid_block(pos, replacement, st);
            return true;
        }
    }
    false
}

/// Runs one scheduled fluid tick (`FlowingFluid#tick`).
pub fn tick_fluid(world: &mut dyn FluidWorld, pos: BlockPos, expected_kind: FluidKind) {
    let mut state = world.get_block_state(pos);
    let mut fluid = FluidState::from_block_state(state);
    if fluid.kind == FluidKind::Empty
        || (expected_kind != FluidKind::Empty && fluid.kind != expected_kind)
    {
        return;
    }
    if check_lava_water_reaction(world, pos) {
        return;
    }

    let kind = fluid.kind;
    if !fluid.source {
        let new_fluid = get_new_liquid(world, pos, kind);
        let delay = kind.tick_delay();
        if new_fluid.is_empty() {
            let air = default_state_by_name("minecraft:air").unwrap_or(0);
            world.set_fluid_block(pos, air, state);
            for dir in HORIZONTAL {
                let nb = pos.relative(dir);
                let nst = FluidState::from_block_state(world.get_block_state(nb));
                if nst.kind == kind && !nst.source {
                    world.schedule_fluid_tick(nb, kind, delay);
                }
            }
            let below = pos.below();
            let bst = FluidState::from_block_state(world.get_block_state(below));
            if bst.kind == kind && !bst.source {
                world.schedule_fluid_tick(below, kind, delay);
            }
            return;
        } else if new_fluid != fluid {
            fluid = new_fluid;
            state = new_fluid.to_block_state();
            world.set_fluid_block(pos, state, world.get_block_state(pos));
            world.schedule_fluid_tick(pos, kind, delay);
        }
    }

    // Spread downward
    let below_pos = pos.below();
    let below_state = world.get_block_state(below_pos);
    let below_fluid = FluidState::from_block_state(below_state);
    if can_maybe_pass_through(world, pos, state, below_pos, below_state, below_fluid, kind) {
        let new_below = if below_fluid.kind == FluidKind::Water && kind == FluidKind::Lava {
            FluidState {
                kind,
                amount: 8,
                source: false,
                falling: true,
            }
        } else {
            let computed = get_new_liquid(world, below_pos, kind);
            if computed.is_empty() {
                FluidState {
                    kind,
                    amount: 8,
                    source: false,
                    falling: true,
                }
            } else {
                computed
            }
        };
        if !(below_fluid.kind == kind && below_fluid.source) {
            spread_to(world, below_pos, below_state, Direction::Down, new_below);
            if source_neighbor_count(world, pos, kind) >= 3 {
                spread_to_sides(world, pos, fluid, state);
            }
            return;
        }
    }

    if fluid.source || !is_water_hole(world, kind, pos, state, below_pos, below_state) {
        spread_to_sides(world, pos, fluid, state);
    }
}

fn spread_to_sides(world: &mut dyn FluidWorld, pos: BlockPos, fluid: FluidState, state: u16) {
    let kind = fluid.kind;
    let drop = kind.drop_off();
    let neighbor_level = if fluid.falling {
        7
    } else {
        fluid.amount.saturating_sub(drop)
    };
    if neighbor_level == 0 {
        return;
    }

    let max_dist = kind.slope_find_distance();
    let mut lowest = 1000usize;
    let mut best: Vec<(Direction, FluidState)> = Vec::new();

    for dir in HORIZONTAL {
        let test_pos = pos.relative(dir);
        let test_state = world.get_block_state(test_pos);
        let test_fluid = FluidState::from_block_state(test_state);
        if can_maybe_pass_through(world, pos, state, test_pos, test_state, test_fluid, kind) {
            let new_fluid = get_new_liquid(world, test_pos, kind);
            let target_fluid = if new_fluid.is_empty() {
                FluidState {
                    kind,
                    amount: neighbor_level,
                    source: false,
                    falling: false,
                }
            } else {
                new_fluid
            };
            let below_pos = test_pos.below();
            let below_state = world.get_block_state(below_pos);
            let dist = if is_water_hole(world, kind, test_pos, test_state, below_pos, below_state) {
                0
            } else {
                get_slope_distance(
                    world,
                    kind,
                    test_pos,
                    test_state,
                    1,
                    dir.get_opposite(),
                    max_dist,
                )
            };
            if dist < lowest {
                best.clear();
                lowest = dist;
            }
            if dist <= lowest {
                best.push((dir, target_fluid));
            }
        }
    }

    for (dir, target_fluid) in best {
        let nb = pos.relative(dir);
        let nb_state = world.get_block_state(nb);
        spread_to(world, nb, nb_state, dir, target_fluid);
    }
}

#[inline]
pub fn has_solid_face_below(world: &dyn FluidWorld, pos: BlockPos) -> bool {
    is_solid_face_blocking(world, pos.below())
}
