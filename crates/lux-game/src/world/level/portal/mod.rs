//! port: net.minecraft.world.level.portal.PortalForcer @26.3
//!
//! Nether portal frame detection & ignition (`flint_and_steel`), 1:8 / 8:1 coordinate scaling
//! clamped to world border, and End obsidian platform (`100, 49, 0`).

use lux_core::{BlockPos, Direction, Identifier, Vec3};
use lux_jcompat::mth;

use crate::runtime::chunk_store::ShardedChunkStore;
use crate::world::level::block_state_props::{
    block_name, default_state_by_name, is_air, with_state_property,
};

pub fn compute_portal_destination(
    from_dim: &Identifier,
    pos: Vec3,
    to_dim: &Identifier,
    border_half_extent: f64,
) -> Vec3 {
    let from_path = from_dim.path();
    let to_path = to_dim.path();
    if to_path == "the_end" {
        return Vec3::new(100.5, 49.0, 0.5);
    }
    if from_path == "the_end" && to_path == "overworld" {
        return Vec3::new(0.5, 65.0, 0.5);
    }
    let scale = match (from_path, to_path) {
        ("overworld", "the_nether") => 0.125,
        ("the_nether", "overworld") => 8.0,
        _ => 1.0,
    };
    let max_coord = (border_half_extent - 16.0).max(16.0);
    let nx = (pos.x * scale).clamp(-max_coord, max_coord);
    let nz = (pos.z * scale).clamp(-max_coord, max_coord);
    let ny = pos.y.clamp(8.0, 120.0);
    Vec3::new(nx, ny, nz)
}

#[derive(Debug, Clone)]
pub struct NetherPortalShape {
    pub bottom_left: BlockPos,
    pub axis: char, // 'x' or 'z'
    pub width: i32,
    pub height: i32,
}

impl NetherPortalShape {
    /// Detects an empty obsidian frame around `interior_pos` (2..=21 wide, 3..=21 tall).
    pub fn find_empty_frame(chunks: &ShardedChunkStore, interior_pos: BlockPos) -> Option<Self> {
        Self::find_along_axis(chunks, interior_pos, 'x')
            .or_else(|| Self::find_along_axis(chunks, interior_pos, 'z'))
    }

    fn find_along_axis(chunks: &ShardedChunkStore, pos: BlockPos, axis: char) -> Option<Self> {
        let obsidian = default_state_by_name("minecraft:obsidian")?;
        if !is_air(chunks.get_block_state_at(pos)) {
            return None;
        }
        let step = if axis == 'x' {
            Direction::East
        } else {
            Direction::South
        };
        let opp = step.get_opposite();

        // Find bottom
        let mut y = pos.y;
        while y > -64 && is_air(chunks.get_block_state_at(BlockPos::new(pos.x, y - 1, pos.z))) {
            y -= 1;
            if pos.y - y > 21 {
                return None;
            }
        }
        if chunks.get_block_state_at(BlockPos::new(pos.x, y - 1, pos.z)) != obsidian {
            return None;
        }

        // Find left edge
        let mut left = BlockPos::new(pos.x, y, pos.z);
        for _ in 0..21 {
            let next = left.relative(opp);
            if chunks.get_block_state_at(next) == obsidian {
                break;
            }
            if !is_air(chunks.get_block_state_at(next)) {
                return None;
            }
            left = next;
        }
        if chunks.get_block_state_at(left.relative(opp)) != obsidian {
            return None;
        }

        // Measure width
        let mut width = 0;
        let mut cur = left;
        while width <= 21 {
            let st = chunks.get_block_state_at(cur);
            if st == obsidian {
                break;
            }
            if !is_air(st)
                || chunks.get_block_state_at(BlockPos::new(cur.x, cur.y - 1, cur.z)) != obsidian
            {
                return None;
            }
            width += 1;
            cur = cur.relative(step);
        }
        if !(2..=21).contains(&width) {
            return None;
        }

        // Measure height and verify interior + side pillars + top obsidian bar
        let mut height = 0;
        'outer: while height <= 21 {
            for i in 0..width {
                let base_p = offset_along(left, step, i);
                let p = BlockPos::new(base_p.x, base_p.y + height, base_p.z);
                let st = chunks.get_block_state_at(p);
                if st == obsidian {
                    break 'outer;
                }
                if !is_air(st) {
                    return None;
                }
            }
            let l_p = left.relative(opp);
            let r_p = offset_along(left, step, width);
            if chunks.get_block_state_at(BlockPos::new(l_p.x, l_p.y + height, l_p.z)) != obsidian
                || chunks.get_block_state_at(BlockPos::new(r_p.x, r_p.y + height, r_p.z))
                    != obsidian
            {
                return None;
            }
            height += 1;
        }
        if !(3..=21).contains(&height) {
            return None;
        }
        for i in 0..width {
            let base_p = offset_along(left, step, i);
            if chunks.get_block_state_at(BlockPos::new(base_p.x, base_p.y + height, base_p.z))
                != obsidian
            {
                return None;
            }
        }
        Some(Self {
            bottom_left: left,
            axis,
            width,
            height,
        })
    }

    pub fn fill_portal_blocks(&self, chunks: &ShardedChunkStore) -> Vec<BlockPos> {
        let base_portal = default_state_by_name("minecraft:nether_portal").unwrap_or(0);
        let portal_state = with_state_property(
            base_portal,
            "axis",
            if self.axis == 'x' { "x" } else { "z" },
        )
        .unwrap_or(base_portal);
        let step = if self.axis == 'x' {
            Direction::East
        } else {
            Direction::South
        };
        let mut placed = Vec::new();
        for dx in 0..self.width {
            for dy in 0..self.height {
                let base_p = offset_along(self.bottom_left, step, dx);
                let p = BlockPos::new(base_p.x, base_p.y + dy, base_p.z);
                chunks.set_block_and_relight(p, portal_state);
                placed.push(p);
            }
        }
        placed
    }
}

fn offset_along(pos: BlockPos, dir: Direction, count: i32) -> BlockPos {
    let mut cur = pos;
    for _ in 0..count {
        cur = cur.relative(dir);
    }
    cur
}

/// Builds a standard 4x5 obsidian Nether portal centered at `center` and returns the portal interior blocks.
pub fn build_nether_portal_frame(chunks: &ShardedChunkStore, center: BlockPos) -> Vec<BlockPos> {
    let obsidian = default_state_by_name("minecraft:obsidian").unwrap_or(1);
    let base_portal = default_state_by_name("minecraft:nether_portal").unwrap_or(0);
    let portal_x = with_state_property(base_portal, "axis", "x").unwrap_or(base_portal);

    let bx = center.x;
    let by = center.y.clamp(8, 120);
    let bz = center.z;
    for dx in -1..=2 {
        chunks.set_block_and_relight(BlockPos::new(bx + dx, by - 1, bz), obsidian);
        chunks.set_block_and_relight(BlockPos::new(bx + dx, by + 3, bz), obsidian);
    }
    for dy in 0..=2 {
        chunks.set_block_and_relight(BlockPos::new(bx - 1, by + dy, bz), obsidian);
        chunks.set_block_and_relight(BlockPos::new(bx + 2, by + dy, bz), obsidian);
    }
    let mut interior = Vec::new();
    for dx in 0..=1 {
        for dy in 0..=2 {
            let p = BlockPos::new(bx + dx, by + dy, bz);
            chunks.set_block_and_relight(p, portal_x);
            interior.push(p);
        }
    }
    interior
}

/// Builds the 5x5 obsidian End entry platform at `(100, 48, 0)` with 3 air blocks above.
pub fn build_end_obsidian_platform(chunks: &ShardedChunkStore) {
    let obsidian = default_state_by_name("minecraft:obsidian").unwrap_or(1);
    let air = default_state_by_name("minecraft:air").unwrap_or(0);
    let mut edits = Vec::new();
    for x in 98..=102 {
        for z in -2..=2 {
            edits.push((BlockPos::new(x, 48, z), obsidian));
            for y in 49..=51 {
                edits.push((BlockPos::new(x, y, z), air));
            }
        }
    }
    chunks.set_blocks_batch(&edits);
}

pub fn is_standing_in_portal(chunks: &ShardedChunkStore, pos: Vec3) -> Option<&'static str> {
    let bp = BlockPos::new(mth::floor(pos.x), mth::floor(pos.y), mth::floor(pos.z));
    let np = default_state_by_name("minecraft:nether_portal");
    let ep = default_state_by_name("minecraft:end_portal");
    let st = chunks.get_block_state_at(bp);
    if np.is_some_and(|s| s == st) || block_name(st) == "minecraft:nether_portal" {
        return Some("minecraft:nether_portal");
    }
    if ep.is_some_and(|s| s == st) {
        return Some("minecraft:end_portal");
    }
    None
}
