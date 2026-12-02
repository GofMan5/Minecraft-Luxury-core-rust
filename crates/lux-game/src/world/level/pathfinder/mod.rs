//! port: net.minecraft.world.level.pathfinder.PathFinder @26.3
//!
//! Bounded A* grid pathfinder over `ShardedChunkStore` supporting 1-block step-up, safe drops,
//! water traversal, and hitbox clearance checks.

pub mod path;

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::BinaryHeap;

use lux_core::BlockPos;
use lux_jcompat::{LongOpenHashMap, mth};

use crate::runtime::chunk_store::{ChunkBlockReader, ShardedChunkStore};
use crate::world::level::block_state_props::{
    PATH_DAMAGE_FIRE, PATH_DAMAGE_OTHER, PATH_DOOR_IRON_CLOSED, PATH_DOOR_OPEN,
    PATH_DOOR_WOOD_CLOSED, PATH_FENCE, PATH_LAVA, PATH_OPEN, PATH_POWDER_SNOW, PATH_STICKY_HONEY,
    PATH_TRAPDOOR, PATH_WALKABLE, PATH_WATER, state_path_type_id,
};
use path::{BlockPathType, Path};

#[derive(Default)]
struct PathFinderScratch {
    nodes: Vec<(BlockPos, f32, f32, Option<usize>, bool)>,
    by_pos: LongOpenHashMap<usize>,
    heap: BinaryHeap<HeapEntry>,
}

thread_local! {
    static PF_SCRATCH: RefCell<PathFinderScratch> = RefCell::new(PathFinderScratch::default());
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct HeapEntry {
    idx: usize,
    f: f32,
}

impl Eq for HeapEntry {}

impl Ord for HeapEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .f
            .total_cmp(&self.f)
            .then_with(|| self.idx.cmp(&other.idx))
    }
}

impl PartialOrd for HeapEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[inline]
pub fn block_path_type_of_state(st: u16) -> BlockPathType {
    match state_path_type_id(st) {
        PATH_OPEN => BlockPathType::Open,
        PATH_WATER => BlockPathType::Water,
        PATH_LAVA => BlockPathType::Lava,
        PATH_DAMAGE_FIRE => BlockPathType::DamageFire,
        PATH_DAMAGE_OTHER => BlockPathType::DamageOther,
        PATH_STICKY_HONEY => BlockPathType::StickyHoney,
        PATH_POWDER_SNOW => BlockPathType::PowderSnow,
        PATH_DOOR_OPEN => BlockPathType::DoorOpen,
        PATH_FENCE => BlockPathType::Fence,
        PATH_DOOR_IRON_CLOSED => BlockPathType::DoorIronClosed,
        PATH_DOOR_WOOD_CLOSED => BlockPathType::DoorWoodClosed,
        PATH_TRAPDOOR => BlockPathType::Trapdoor,
        PATH_WALKABLE => BlockPathType::Walkable,
        _ => BlockPathType::Blocked,
    }
}

#[inline]
fn block_path_type_cached(reader: &mut ChunkBlockReader<'_>, pos: BlockPos) -> BlockPathType {
    block_path_type_of_state(reader.get_block_state_at(pos))
}

/// Evaluates the raw `BlockPathType` for one block state.
pub fn block_path_type_at(chunks: &ShardedChunkStore, pos: BlockPos) -> BlockPathType {
    block_path_type_of_state(chunks.get_block_state_at(pos))
}

#[inline]
fn is_standable_col_cached(
    reader: &mut ChunkBlockReader<'_>,
    pos: BlockPos,
    mob_height_blocks: i32,
    can_swim: bool,
) -> Option<BlockPathType> {
    let feet = block_path_type_cached(reader, pos);
    let result_pt = match feet {
        BlockPathType::Walkable => BlockPathType::Walkable,
        BlockPathType::Open | BlockPathType::DoorOpen => {
            let below = block_path_type_cached(reader, pos.offset(0, -1, 0));
            match below {
                BlockPathType::Blocked
                | BlockPathType::Trapdoor
                | BlockPathType::StickyHoney
                | BlockPathType::Walkable => BlockPathType::Walkable,
                BlockPathType::Water if can_swim => BlockPathType::Water,
                _ => return None,
            }
        }
        BlockPathType::Water if can_swim => {
            let below = block_path_type_cached(reader, pos.offset(0, -1, 0));
            if matches!(
                below,
                BlockPathType::Water
                    | BlockPathType::Blocked
                    | BlockPathType::Trapdoor
                    | BlockPathType::Walkable
            ) {
                BlockPathType::Water
            } else {
                return None;
            }
        }
        BlockPathType::DamageFire | BlockPathType::DamageOther => {
            let below = block_path_type_cached(reader, pos.offset(0, -1, 0));
            if matches!(below, BlockPathType::Blocked | BlockPathType::Walkable) {
                feet
            } else {
                return None;
            }
        }
        _ => return None,
    };
    for dy in 1..mob_height_blocks.max(1) {
        let head = block_path_type_cached(reader, pos.offset(0, dy, 0));
        if !matches!(
            head,
            BlockPathType::Open | BlockPathType::DoorOpen | BlockPathType::Water
        ) {
            return None;
        }
    }
    Some(result_pt)
}

#[inline]
fn is_standable_cached(
    reader: &mut ChunkBlockReader<'_>,
    pos: BlockPos,
    mob_width_blocks: i32,
    mob_height_blocks: i32,
    can_swim: bool,
) -> Option<BlockPathType> {
    let center = is_standable_col_cached(reader, pos, mob_height_blocks, can_swim)?;
    if mob_width_blocks <= 1 {
        return Some(center);
    }
    let span = mob_width_blocks - 1;
    let mut worst = center;
    for ox in 0..=span {
        for oz in 0..=span {
            if ox == 0 && oz == 0 {
                continue;
            }
            let col_pt = is_standable_col_cached(
                reader,
                pos.offset(ox, 0, oz),
                mob_height_blocks,
                can_swim,
            )?;
            if col_pt.malus() > worst.malus() {
                worst = col_pt;
            }
        }
    }
    Some(worst)
}

/// Checks whether a mob of height `mob_height` blocks can stand with feet at `pos`.
pub fn is_standable_at(
    chunks: &ShardedChunkStore,
    pos: BlockPos,
    mob_height_blocks: i32,
    can_swim: bool,
) -> Option<BlockPathType> {
    let mut reader = ChunkBlockReader::new(chunks);
    is_standable_cached(&mut reader, pos, 1, mob_height_blocks, can_swim)
}

pub struct PathFinder {
    pub max_visited: usize,
    pub max_fall_distance: i32,
}

impl Default for PathFinder {
    fn default() -> Self {
        Self {
            max_visited: 200,
            max_fall_distance: 3,
        }
    }
}

impl PathFinder {
    // port: net.minecraft.world.level.pathfinder.PathFinder#findPath(PathNavigationRegion,Mob,Set,float,int,float) h=b926e728
    #[allow(clippy::too_many_arguments)]
    pub fn find_path(
        &self,
        chunks: &ShardedChunkStore,
        start: BlockPos,
        target: BlockPos,
        mob_height: f32,
        can_swim: bool,
        avoid_water: bool,
        reach_dist: i32,
    ) -> Option<Path> {
        let mut reader = ChunkBlockReader::new(chunks);
        self.find_path_with_reader(
            &mut reader,
            start,
            target,
            mob_height,
            can_swim,
            avoid_water,
            reach_dist,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn find_path_with_reader(
        &self,
        reader: &mut ChunkBlockReader<'_>,
        start: BlockPos,
        target: BlockPos,
        mob_height: f32,
        can_swim: bool,
        avoid_water: bool,
        reach_dist: i32,
    ) -> Option<Path> {
        self.find_path_sized_with_reader(
            reader,
            start,
            target,
            0.6,
            mob_height,
            can_swim,
            avoid_water,
            reach_dist,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn find_path_sized_with_reader(
        &self,
        reader: &mut ChunkBlockReader<'_>,
        start: BlockPos,
        target: BlockPos,
        mob_width: f32,
        mob_height: f32,
        can_swim: bool,
        avoid_water: bool,
        reach_dist: i32,
    ) -> Option<Path> {
        let height_blocks = mth::ceil(f64::from(mob_height)).max(1);
        let width_blocks = mth::ceil(f64::from(mob_width)).max(1);
        let start_node =
            Self::snap_to_floor(reader, start, 2, width_blocks, height_blocks, can_swim)?;
        let h0 = Self::heuristic(start_node, target);

        PF_SCRATCH.with(|cell| {
            let mut sc = cell.borrow_mut();
            let PathFinderScratch {
                nodes,
                by_pos,
                heap,
            } = &mut *sc;
            nodes.clear();
            by_pos.clear();
            heap.clear();

            nodes.push((start_node, 0.0, h0, None, false));
            by_pos.insert(start_node.as_long(), 0);
            heap.push(HeapEntry { idx: 0, f: h0 });

            let mut best_idx = 0usize;
            let mut best_h = h0;
            let mut visited = 0usize;

            while let Some(HeapEntry { idx, .. }) = heap.pop() {
                if nodes[idx].4 {
                    continue;
                }
                nodes[idx].4 = true;
                visited += 1;

                let cur_pos = nodes[idx].0;
                let cur_g = nodes[idx].1;
                let dist_sq = (cur_pos.x - target.x).pow(2)
                    + (cur_pos.y - target.y).pow(2)
                    + (cur_pos.z - target.z).pow(2);
                if dist_sq <= reach_dist * reach_dist {
                    best_idx = idx;
                    break;
                }
                if visited >= self.max_visited {
                    break;
                }

                let cur_h = Self::heuristic(cur_pos, target);
                if cur_h < best_h {
                    best_h = cur_h;
                    best_idx = idx;
                }

                let mut headroom_ok: Option<bool> = None;

                for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let mut cand = None;
                    let same = cur_pos.offset(dx, 0, dz);
                    if let Some(pt) =
                        is_standable_cached(reader, same, width_blocks, height_blocks, can_swim)
                    {
                        cand = Some((same, pt));
                    } else {
                        let ok =
                            *headroom_ok.get_or_insert_with(|| {
                                matches!(
                                    block_path_type_cached(
                                        reader,
                                        cur_pos.offset(0, height_blocks, 0),
                                    ),
                                    BlockPathType::Open
                                        | BlockPathType::DoorOpen
                                        | BlockPathType::Water
                                )
                            });
                        let up = cur_pos.offset(dx, 1, dz);
                        if ok
                            && let Some(pt) = is_standable_cached(
                                reader,
                                up,
                                width_blocks,
                                height_blocks,
                                can_swim,
                            )
                        {
                            cand = Some((up, pt));
                        } else if matches!(
                            block_path_type_cached(reader, same),
                            BlockPathType::Open | BlockPathType::Water
                        ) {
                            for drop in 1..=self.max_fall_distance {
                                let dpos = cur_pos.offset(dx, -drop, dz);
                                if let Some(pt) = is_standable_cached(
                                    reader,
                                    dpos,
                                    width_blocks,
                                    height_blocks,
                                    can_swim,
                                ) {
                                    cand = Some((dpos, pt));
                                    break;
                                }
                                if !matches!(
                                    block_path_type_cached(reader, dpos),
                                    BlockPathType::Open | BlockPathType::Water
                                ) {
                                    break;
                                }
                            }
                        }
                    }

                    let Some((npos, pt)) = cand else {
                        continue;
                    };
                    if avoid_water && pt == BlockPathType::Water {
                        // penalty applied below via step_cost
                    }
                    let step_cost = 1.0
                        + if avoid_water && pt == BlockPathType::Water {
                            8.0
                        } else {
                            pt.malus().max(0.0)
                        };
                    let ng = cur_g + step_cost;
                    let nh = Self::heuristic(npos, target);
                    let nf = ng + nh;

                    if let Some(&existing_idx) = by_pos.get(&npos.as_long()) {
                        if !nodes[existing_idx].4 && ng < nodes[existing_idx].1 {
                            nodes[existing_idx].1 = ng;
                            nodes[existing_idx].2 = nf;
                            nodes[existing_idx].3 = Some(idx);
                            heap.push(HeapEntry {
                                idx: existing_idx,
                                f: nf,
                            });
                        }
                    } else {
                        let nidx = nodes.len();
                        nodes.push((npos, ng, nf, Some(idx), false));
                        by_pos.insert(npos.as_long(), nidx);
                        heap.push(HeapEntry { idx: nidx, f: nf });
                    }
                }
            }

            let mut rev = Vec::new();
            let mut cur = Some(best_idx);
            while let Some(i) = cur {
                rev.push(nodes[i].0);
                cur = nodes[i].3;
            }
            rev.reverse();
            if rev.is_empty() {
                return None;
            }
            let end_pos = *rev.last()?;
            let reaches = (end_pos.x - target.x).abs() <= reach_dist
                && (end_pos.z - target.z).abs() <= reach_dist
                && (end_pos.y - target.y).abs() <= reach_dist + 1;
            Some(Path::new(rev, target, reaches))
        })
    }

    fn snap_to_floor(
        reader: &mut ChunkBlockReader<'_>,
        pos: BlockPos,
        max_down: i32,
        width_blocks: i32,
        height_blocks: i32,
        can_swim: bool,
    ) -> Option<BlockPos> {
        for dy in 0..=max_down {
            let p = pos.offset(0, -dy, 0);
            if is_standable_cached(reader, p, width_blocks, height_blocks, can_swim).is_some() {
                return Some(p);
            }
        }
        // Fallback: try 1x1 standable check so wide mobs spawned tight against a wall still start.
        if width_blocks > 1 {
            for dy in 0..=max_down {
                let p = pos.offset(0, -dy, 0);
                if is_standable_cached(reader, p, 1, height_blocks, can_swim).is_some() {
                    return Some(p);
                }
            }
        }
        Some(pos)
    }

    fn heuristic(a: BlockPos, b: BlockPos) -> f32 {
        let dx = (a.x - b.x).abs() as f32;
        let dy = (a.y - b.y).abs() as f32;
        let dz = (a.z - b.z).abs() as f32;
        dx + dy + dz
    }
}
