//! port: net.minecraft.world.level.chunk.LevelChunk @26.3

use std::sync::Arc;

use bytes::{Bytes, BytesMut};
use lux_core::BlockPos;
use lux_data::builtin_registries::BLOCK_ENTITY_TYPE;
use lux_nbt::{CompoundTag, Tag};
use lux_protocol::codec::nbt::OptionalCompound;
use lux_protocol::packets::play::LevelChunkWithLight;
use lux_protocol::types::{BlockEntityInfo, ChunkData, HeightmapType};

use super::level_chunk_section::{LevelChunkSection, is_air_state};
use crate::world::level::block_state_props::{
    block_name, collision_boxes, is_leaves_state, is_liquid_state,
};
use crate::world::level::levelgen::heightmap::Heightmap;
use crate::world::level::lighting::chunk_light::ChunkLightData;

#[inline]
fn heightmap_blocks(kind: HeightmapType, state: u16) -> bool {
    if is_air_state(state) {
        return false;
    }
    match kind {
        HeightmapType::WorldSurface | HeightmapType::WorldSurfaceWg => true,
        HeightmapType::MotionBlocking | HeightmapType::OceanFloor | HeightmapType::OceanFloorWg => {
            !collision_boxes(state).is_empty() || is_liquid_state(state)
        }
        HeightmapType::MotionBlockingNoLeaves => {
            !is_leaves_state(state)
                && (!collision_boxes(state).is_empty() || is_liquid_state(state))
        }
    }
}

/// Overworld 26.3 constants (docs/protocol/04 §6.2).
pub const OVERWORLD_MIN_Y: i32 = -64;
pub const OVERWORLD_HEIGHT: i32 = 384;
pub const OVERWORLD_SECTIONS: usize = 24;
pub const OVERWORLD_LIGHT_SECTIONS: usize = OVERWORLD_SECTIONS + 2;

/// A loaded chunk column backed by CoW `Arc<LevelChunkSection>` sections and Anvil persistence.
#[derive(Debug, Clone)]
pub struct LevelChunk {
    pub x: i32,
    pub z: i32,
    pub min_y: i32,
    pub height: i32,
    pub has_skylight: bool,
    pub sections: Vec<Arc<LevelChunkSection>>,
    pub heightmaps: [Heightmap; 3],
    pub light: ChunkLightData,
    pub inhabited_time: i64,
    pub block_entities: Vec<CompoundTag>,
    pub has_sculk_listener: bool,
    pub dirty: bool,
}

impl Default for LevelChunk {
    fn default() -> Self {
        Self::new(0, 0, 41)
    }
}

impl LevelChunk {
    pub fn new(x: i32, z: i32, default_biome_id: i32) -> Self {
        Self::with_biome_count(x, z, default_biome_id, 67)
    }

    pub fn with_biome_count(x: i32, z: i32, default_biome_id: i32, biome_count: i32) -> Self {
        Self::with_bounds(
            x,
            z,
            OVERWORLD_MIN_Y,
            OVERWORLD_HEIGHT,
            true,
            default_biome_id,
            biome_count,
        )
    }

    pub fn with_bounds(
        x: i32,
        z: i32,
        min_y: i32,
        height: i32,
        has_skylight: bool,
        default_biome_id: i32,
        biome_count: i32,
    ) -> Self {
        let section_count = (height / 16).max(1) as usize;
        let base_sec = Arc::new(LevelChunkSection::new(default_biome_id, biome_count));
        let sections = vec![base_sec; section_count];
        Self {
            x,
            z,
            min_y,
            height,
            has_skylight,
            sections,
            heightmaps: [
                Heightmap::new(HeightmapType::WorldSurface, min_y, height),
                Heightmap::new(HeightmapType::MotionBlocking, min_y, height),
                Heightmap::new(HeightmapType::MotionBlockingNoLeaves, min_y, height),
            ],
            light: ChunkLightData::with_bounds(min_y, height, has_skylight),
            inhabited_time: 0,
            block_entities: Vec::new(),
            has_sculk_listener: false,
            dirty: false,
        }
    }

    #[inline]
    pub fn section(&self, sec_idx: usize) -> &LevelChunkSection {
        &self.sections[sec_idx]
    }

    #[inline]
    pub fn section_mut(&mut self, sec_idx: usize) -> &mut LevelChunkSection {
        Arc::make_mut(&mut self.sections[sec_idx])
    }

    pub fn get_block_state(&self, x: usize, y: i32, z: usize) -> u16 {
        let rel_y = y - self.min_y;
        if rel_y < 0 || rel_y >= self.height {
            return 0;
        }
        let sec_idx = (rel_y >> 4) as usize;
        let local_y = (rel_y & 15) as u32;
        self.sections[sec_idx].get_block_state(x as u32, local_y, z as u32)
    }

    /// Bulk worldgen setter that skips per-block heightmap scans (caller invokes `recompute_heightmaps`).
    #[inline]
    pub fn set_block_state_raw(&mut self, x: usize, y: i32, z: usize, state: u16) -> u16 {
        let rel_y = y - self.min_y;
        if rel_y < 0 || rel_y >= self.height {
            return 0;
        }
        let sec_idx = (rel_y >> 4) as usize;
        let local_y = (rel_y & 15) as u32;
        let cur = self.sections[sec_idx].get_block_state(x as u32, local_y, z as u32);
        if cur == state {
            return cur;
        }
        let old = Arc::make_mut(&mut self.sections[sec_idx])
            .set_block_state(x as u32, local_y, z as u32, state);
        if old != state {
            if !self.has_sculk_listener
                && matches!(
                    block_name(state),
                    "minecraft:sculk_sensor" | "minecraft:calibrated_sculk_sensor"
                )
            {
                self.has_sculk_listener = true;
            }
            self.dirty = true;
        }
        old
    }

    pub fn set_block_state(&mut self, x: usize, y: i32, z: usize, state: u16) -> u16 {
        let rel_y = y - self.min_y;
        if rel_y < 0 || rel_y >= self.height {
            return 0;
        }
        let sec_idx = (rel_y >> 4) as usize;
        let local_y = (rel_y & 15) as u32;
        let old = self.sections[sec_idx].get_block_state(x as u32, local_y, z as u32);
        if old == state {
            return old;
        }
        Arc::make_mut(&mut self.sections[sec_idx])
            .set_block_state(x as u32, local_y, z as u32, state);
        for hm_idx in 0..self.heightmaps.len() {
            let kind = self.heightmaps[hm_idx].kind;
            let blocks = heightmap_blocks(kind, state);
            if self.heightmaps[hm_idx].update(x, y, z, blocks) {
                let mut found = self.min_y;
                'col_scan: for s_idx in (0..=sec_idx).rev() {
                    let sec = &self.sections[s_idx];
                    if sec.has_only_air() {
                        continue;
                    }
                    let base_y = self.min_y + (s_idx as i32) * 16;
                    let top_ly = if s_idx == sec_idx { local_y } else { 15 };
                    for ly in (0..=top_ly).rev() {
                        let st = sec.get_block_state(x as u32, ly, z as u32);
                        if heightmap_blocks(kind, st) {
                            found = base_y + ly as i32 + 1;
                            break 'col_scan;
                        }
                    }
                }
                self.heightmaps[hm_idx].set_height(x, z, found);
            }
        }
        if old != state {
            if !self.has_sculk_listener
                && matches!(
                    block_name(state),
                    "minecraft:sculk_sensor" | "minecraft:calibrated_sculk_sensor"
                )
            {
                self.has_sculk_listener = true;
            }
            self.dirty = true;
        }
        old
    }

    pub fn recompute_heightmaps(&mut self) {
        self.recompute_heightmaps_mask([true, true, true]);
    }

    pub fn recompute_heightmaps_mask(&mut self, mask: [bool; 3]) {
        for (hm_idx, hm) in self.heightmaps.iter_mut().enumerate() {
            if !mask[hm_idx] {
                continue;
            }
            let kind = hm.kind;
            let mut heights = [self.min_y; 256];
            let mut resolved = [false; 256];
            let mut remaining = 256usize;
            for (sec_idx, sec) in self.sections.iter().enumerate().rev() {
                if sec.has_only_air() {
                    continue;
                }
                let sec_base_y = self.min_y + (sec_idx as i32) * 16;
                for z in 0..16 {
                    let row_off = z * 16;
                    for x in 0..16 {
                        let col = row_off + x;
                        if resolved[col] {
                            continue;
                        }
                        for ly in (0..16u32).rev() {
                            if heightmap_blocks(kind, sec.get_block_state(x as u32, ly, z as u32)) {
                                heights[col] = sec_base_y + ly as i32 + 1;
                                resolved[col] = true;
                                remaining -= 1;
                                break;
                            }
                        }
                    }
                }
                if remaining == 0 {
                    break;
                }
            }
            for z in 0..16 {
                let row_off = z * 16;
                for x in 0..16 {
                    hm.set_height(x, z, heights[row_off + x]);
                }
            }
        }
    }

    /// Serializes sections buffer back-to-back (docs/protocol/04 §3.1).
    pub fn encode_sections(&self) -> Bytes {
        let total: usize = self.sections.iter().map(|s| s.serialized_size()).sum();
        let mut buf = BytesMut::with_capacity(total);
        for s in &self.sections {
            s.write(&mut buf);
        }
        debug_assert_eq!(buf.len(), total, "chunk section buffer size mismatch");
        buf.freeze()
    }

    pub fn block_entity_at(&self, pos: BlockPos) -> Option<&CompoundTag> {
        self.block_entities.iter().find(|c| {
            matches!(
                (c.get("x"), c.get("y"), c.get("z")),
                (Some(Tag::Int(x)), Some(Tag::Int(y)), Some(Tag::Int(z)))
                if *x == pos.x && *y == pos.y && *z == pos.z
            )
        })
    }

    pub fn upsert_block_entity(&mut self, tag: CompoundTag) {
        if let (Some(Tag::Int(x)), Some(Tag::Int(y)), Some(Tag::Int(z))) =
            (tag.get("x"), tag.get("y"), tag.get("z"))
        {
            self.block_entities.retain(|c| {
                !matches!(
                    (c.get("x"), c.get("y"), c.get("z")),
                    (Some(Tag::Int(cx)), Some(Tag::Int(cy)), Some(Tag::Int(cz)))
                    if *cx == *x && *cy == *y && *cz == *z
                )
            });
            self.block_entities.push(tag);
            self.dirty = true;
        }
    }

    pub fn remove_block_entity(&mut self, pos: BlockPos) -> Option<CompoundTag> {
        let idx = self.block_entities.iter().position(|c| {
            matches!(
                (c.get("x"), c.get("y"), c.get("z")),
                (Some(Tag::Int(x)), Some(Tag::Int(y)), Some(Tag::Int(z)))
                if *x == pos.x && *y == pos.y && *z == pos.z
            )
        })?;
        self.dirty = true;
        Some(self.block_entities.remove(idx))
    }

    /// `ClientboundLevelChunkWithLightPacket#<init>` using computed sky & block light sections.
    pub fn to_packet(&self) -> LevelChunkWithLight {
        let heightmaps = self
            .heightmaps
            .iter()
            .map(|hm| (hm.kind, hm.to_long_array()))
            .collect();

        let block_entities = self
            .block_entities
            .iter()
            .filter_map(|tag| {
                let (Some(Tag::Int(x)), Some(Tag::Int(y)), Some(Tag::Int(z))) =
                    (tag.get("x"), tag.get("y"), tag.get("z"))
                else {
                    return None;
                };
                let id_str = match tag.get("id") {
                    Some(Tag::String(s)) => s.as_str()?,
                    _ => return None,
                };
                let type_id = BLOCK_ENTITY_TYPE.id(id_str)?;
                let packed_xz = (((x & 15) << 4) | (z & 15)) as i8;
                Some(BlockEntityInfo {
                    packed_xz,
                    y: *y as i16,
                    type_id,
                    tag: OptionalCompound(Some(tag.clone())),
                })
            })
            .collect();

        LevelChunkWithLight {
            x: self.x,
            z: self.z,
            chunk: ChunkData {
                heightmaps,
                buffer: self.encode_sections(),
                block_entities,
            },
            light: self.light.to_light_data(),
        }
    }
}
