//! port: net.minecraft.world.level.pathfinder.PathFinder @26.3
//!
//! Bounded A* grid pathfinder over `ShardedChunkStore` supporting 1-block step-up, safe drops,
//! water traversal, and hitbox clearance checks.

pub mod path;

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::BinaryHeap;

use indexmap::IndexMap;
use lux_core::BlockPos;
use lux_jcompat::mth;

use crate::runtime::chunk_store::{ChunkBlockReader, ShardedChunkStore};
use crate::world::level::block_state_props::{
    block_name, collision_boxes, get_state_property, is_air, is_lava_state, is_water_state,
};
use path::{BlockPathType, Path};

#[derive(Default)]
struct PathFinderScratch {
    nodes: Vec<(BlockPos, f32, f32, Option<usize>, bool)>,
    by_pos: IndexMap<BlockPos, usize>,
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
    if is_air(st) {
        return BlockPathType::Open;
    }
    if is_water_state(st) {
        return BlockPathType::Water;
    }
    if is_lava_state(st) {
        return BlockPathType::Lava;
    }
    let name = block_name(st);
    let bare = name.strip_prefix("minecraft:").unwrap_or(name);
    match bare {
        "fire" | "soul_fire" | "campfire" | "soul_campfire" => BlockPathType::DamageFire,
        "magma_block" | "cactus" | "sweet_berry_bush" | "wither_rose" => BlockPathType::DamageOther,
        "honey_block" => BlockPathType::StickyHoney,
        "powder_snow" => BlockPathType::PowderSnow,
        b if b.ends_with("_fence") || b.ends_with("_wall") || b.ends_with("_fence_gate") => {
            if b.ends_with("_fence_gate") && get_state_property(st, "open") == Some("true") {
                BlockPathType::DoorOpen
            } else {
                BlockPathType::Fence
            }
        }
        b if b.ends_with("_door") => {
            if get_state_property(st, "open") == Some("true") {
                BlockPathType::DoorOpen
            } else if b == "iron_door" {
                BlockPathType::DoorIronClosed
            } else {
                BlockPathType::DoorWoodClosed
            }
        }
        b if b.ends_with("_trapdoor") => BlockPathType::Trapdoor,
        _ => {
            if collision_boxes(st).is_empty() {
                BlockPathType::Open
            } else {
                BlockPathType::Blocked
            }
        }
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
fn is_standable_cached(
    reader: &mut ChunkBlockReader<'_>,
    pos: BlockPos,
    mob_height_blocks: i32,
    can_swim: bool,
) -> Option<BlockPathType> {
    let below = block_path_type_cached(reader, pos.offset(0, -1, 0));
    match below {
        BlockPathType::Blocked | BlockPathType::Trapdoor | BlockPathType::StickyHoney => {}
        BlockPathType::Water if can_swim => {}
        _ => return None,
    }
    let feet = block_path_type_cached(reader, pos);
    let _malus = match feet {
        BlockPathType::Open | BlockPathType::DoorOpen => 0.0,
        BlockPathType::Water if can_swim => BlockPathType::Water.malus(),
        BlockPathType::DamageFire | BlockPathType::DamageOther => feet.malus(),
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
    Some(if feet == BlockPathType::Water {
        BlockPathType::Water
    } else {
        BlockPathType::Walkable
    })
}

/// Checks whether a mob of height `mob_height` blocks can stand with feet at `pos`.
pub fn is_standable_at(
    chunks: &ShardedChunkStore,
    pos: BlockPos,
    mob_height_blocks: i32,
    can_swim: bool,
) -> Option<BlockPathType> {
    let mut reader = ChunkBlockReader::new(chunks);
    is_standable_cached(&mut reader, pos, mob_height_blocks, can_swim)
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
        let height_blocks = mth::ceil(f64::from(mob_height)).max(1);
        let start_node = Self::snap_to_floor(reader, start, 2)?;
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
            if by_pos.capacity() > 1024 {
                *by_pos = IndexMap::with_capacity(64);
            }

            nodes.push((start_node, 0.0, h0, None, false));
            by_pos.insert(start_node, 0);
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
                    if let Some(pt) = is_standable_cached(reader, same, height_blocks, can_swim) {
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
                            && let Some(pt) =
                                is_standable_cached(reader, up, height_blocks, can_swim)
                        {
                            cand = Some((up, pt));
                        } else if matches!(
                            block_path_type_cached(reader, same),
                            BlockPathType::Open | BlockPathType::Water
                        ) {
                            for drop in 1..=self.max_fall_distance {
                                let dpos = cur_pos.offset(dx, -drop, dz);
                                if let Some(pt) =
                                    is_standable_cached(reader, dpos, height_blocks, can_swim)
                                {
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

                    if let Some(&existing_idx) = by_pos.get(&npos) {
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
                        by_pos.insert(npos, nidx);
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
            if rev.len() <= 1 && rev.first().copied() != Some(target) {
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
    ) -> Option<BlockPos> {
        for dy in 0..=max_down {
            let p = pos.offset(0, -dy, 0);
            if is_standable_cached(reader, p, 2, true).is_some() {
                return Some(p);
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
