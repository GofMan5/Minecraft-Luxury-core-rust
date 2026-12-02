//! port: net.minecraft.world.level.chunk.storage.SerializableChunkData @26.3

use indexmap::IndexMap;
use lux_core::chunk::{Palette, PalettedContainer, SimpleBitStorage};
use lux_data::version;
use lux_jcompat::{JavaString, mth};
use lux_nbt::{CompoundTag, ListTag, Tag};
use lux_protocol::types::HeightmapType;

use crate::world::level::block_state_props::{
    block_name, decode_state_nbt, encode_state_nbt, is_liquid_state,
};
use crate::world::level::chunk::level_chunk::LevelChunk;
use crate::world::level::chunk::level_chunk_section::is_air_state;
use crate::world::level::lighting::data_layer::DataLayer;

/// Packs a `PalettedContainer` into Anvil's NBT `{ palette, data }`, with O(1) `Single` fast path
/// and direct linear `storage.get(i)` traversal matching YZX section storage layout 1:1.
fn pack_disk_container<T: Copy + Eq + std::hash::Hash + std::fmt::Debug, F: Fn(T) -> Tag>(
    container: &PalettedContainer<T>,
    default_val: T,
    min_bits: i32,
    to_tag: F,
) -> CompoundTag {
    if let Palette::Single(val_opt) = container.palette() {
        let mut palette_list = ListTag::new();
        palette_list.push_and_unwrap(to_tag(val_opt.unwrap_or(default_val)));
        let mut tag = CompoundTag::new();
        tag.insert("palette", Tag::List(palette_list));
        return tag;
    }

    let storage = container.storage();
    let count = storage.size() as usize;
    let mut palette_vals: Vec<T> = Vec::new();
    let mut indices = Vec::with_capacity(count);

    match container.palette() {
        Palette::Linear { values, .. } | Palette::HashMap { values, .. } => {
            let mut remap = vec![-1i32; values.len()];
            for i in 0..count {
                let pid = storage.get(i as i32) as usize;
                let id = match remap.get(pid).copied() {
                    Some(mapped) if mapped >= 0 => mapped,
                    _ => {
                        let v = values.get(pid).copied().unwrap_or(default_val);
                        let new_id = palette_vals.len() as i32;
                        palette_vals.push(v);
                        if let Some(slot) = remap.get_mut(pid) {
                            *slot = new_id;
                        }
                        new_id
                    }
                };
                indices.push(id);
            }
        }
        _ => {
            let mut palette_idx: IndexMap<T, i32> = IndexMap::new();
            for i in 0..count {
                let pid = storage.get(i as i32);
                let v = container.value_for_id(pid);
                let id = if let Some(&idx) = palette_idx.get(&v) {
                    idx
                } else {
                    let idx = palette_vals.len() as i32;
                    palette_vals.push(v);
                    palette_idx.insert(v, idx);
                    idx
                };
                indices.push(id);
            }
        }
    }

    let mut palette_list = ListTag::new();
    for v in &palette_vals {
        palette_list.push_and_unwrap(to_tag(*v));
    }

    let mut tag = CompoundTag::new();
    tag.insert("palette", Tag::List(palette_list));
    if palette_vals.len() > 1 {
        let bits = mth::ceillog2(palette_vals.len() as i32).max(min_bits);
        let mut out_storage = SimpleBitStorage::new(bits, count as i32);
        for (i, &id) in indices.iter().enumerate() {
            out_storage.set(i as i32, id);
        }
        tag.insert("data", Tag::LongArray(out_storage.raw().to_vec()));
    }
    tag
}

/// Serializes `LevelChunk` to Anvil chunk NBT (`DataVersion = 5023`).
pub fn serialize_chunk(
    chunk: &LevelChunk,
    last_update: i64,
    biome_names: &[String],
) -> CompoundTag {
    let mut root = CompoundTag::new();
    root.insert("DataVersion", Tag::Int(version::DATA_VERSION));
    root.insert("xPos", Tag::Int(chunk.x));
    root.insert("yPos", Tag::Int(chunk.min_y >> 4));
    root.insert("zPos", Tag::Int(chunk.z));
    root.insert("LastUpdate", Tag::Long(last_update));
    root.insert("InhabitedTime", Tag::Long(chunk.inhabited_time));
    root.insert("Status", Tag::String(JavaString::from("minecraft:full")));
    if chunk.light.is_light_on {
        root.insert("isLightOn", Tag::Byte(1));
    }

    let mut sections_list = ListTag::new();
    let min_sec_y = chunk.min_y >> 4;
    let total_light_secs = chunk.light.sky.len();

    for lsec in 0..total_light_secs {
        let sec_y = min_sec_y - 1 + lsec as i32;
        let block_sec_idx = sec_y - min_sec_y;
        let mut sec_tag = CompoundTag::new();

        if block_sec_idx >= 0 && (block_sec_idx as usize) < chunk.sections.len() {
            let sec = &chunk.sections[block_sec_idx as usize];
            if let Some(st) = sec.uniform_block_state() {
                let mut pal = ListTag::new();
                pal.push_and_unwrap(Tag::Compound(encode_state_nbt(st)));
                let mut tag = CompoundTag::new();
                tag.insert("palette", Tag::List(pal));
                sec_tag.insert("block_states", Tag::Compound(tag));
            } else {
                let block_states_tag =
                    pack_disk_container(sec.to_states_container().as_ref(), 0u16, 4, |st| {
                        Tag::Compound(encode_state_nbt(st))
                    });
                sec_tag.insert("block_states", Tag::Compound(block_states_tag));
            }

            if let Some(bid) = sec.uniform_biome_id() {
                let name = biome_names
                    .get(bid as usize)
                    .map_or("minecraft:plains", String::as_str);
                let mut pal = ListTag::new();
                pal.push_and_unwrap(Tag::String(JavaString::from(name)));
                let mut tag = CompoundTag::new();
                tag.insert("palette", Tag::List(pal));
                sec_tag.insert("biomes", Tag::Compound(tag));
            } else {
                let biomes_tag =
                    pack_disk_container(sec.to_biomes_container().as_ref(), 0i32, 1, |bid| {
                        let name = biome_names
                            .get(bid as usize)
                            .map_or("minecraft:plains", String::as_str);
                        Tag::String(JavaString::from(name))
                    });
                sec_tag.insert("biomes", Tag::Compound(biomes_tag));
            }
        }

        if let Some(Some(bl)) = chunk.light.block.get(lsec)
            && !bl.is_empty()
        {
            if let Some(nibble) = bl.uniform_nibble() {
                let fill = (nibble | (nibble << 4)) as i8;
                sec_tag.insert("BlockLight", Tag::ByteArray(vec![fill; 2048]));
            } else {
                let bytes: Vec<i8> = bl.to_bytes().iter().map(|&b| b as i8).collect();
                sec_tag.insert("BlockLight", Tag::ByteArray(bytes));
            }
        }
        if let Some(Some(sl)) = chunk.light.sky.get(lsec)
            && !sl.is_empty()
        {
            if let Some(nibble) = sl.uniform_nibble() {
                let fill = (nibble | (nibble << 4)) as i8;
                sec_tag.insert("SkyLight", Tag::ByteArray(vec![fill; 2048]));
            } else {
                let bytes: Vec<i8> = sl.to_bytes().iter().map(|&b| b as i8).collect();
                sec_tag.insert("SkyLight", Tag::ByteArray(bytes));
            }
        }

        if !sec_tag.is_empty() {
            sec_tag.insert("Y", Tag::Byte(sec_y as i8));
            sections_list.push_and_unwrap(Tag::Compound(sec_tag));
        }
    }
    root.insert("sections", Tag::List(sections_list));

    let mut hms = CompoundTag::new();
    for hm in &chunk.heightmaps {
        let key = match hm.kind {
            HeightmapType::WorldSurfaceWg => "WORLD_SURFACE_WG",
            HeightmapType::WorldSurface => "WORLD_SURFACE",
            HeightmapType::OceanFloorWg => "OCEAN_FLOOR_WG",
            HeightmapType::OceanFloor => "OCEAN_FLOOR",
            HeightmapType::MotionBlocking => "MOTION_BLOCKING",
            HeightmapType::MotionBlockingNoLeaves => "MOTION_BLOCKING_NO_LEAVES",
        };
        hms.insert(key, Tag::LongArray(hm.to_long_array().0));
    }
    root.insert("Heightmaps", Tag::Compound(hms));

    let mut bes = ListTag::new();
    for be in &chunk.block_entities {
        bes.push_and_unwrap(Tag::Compound(be.clone()));
    }
    root.insert("block_entities", Tag::List(bes));
    root.insert("entities", Tag::List(ListTag::new()));
    root.insert("structures", Tag::Compound(CompoundTag::new()));

    root
}

/// Deserializes Anvil chunk NBT back into `LevelChunk`, inferring bounds from `yPos`.
pub fn deserialize_chunk(
    root: &CompoundTag,
    default_biome_id: i32,
    biome_count: i32,
    resolve_biome: &dyn Fn(&str) -> i32,
) -> Result<LevelChunk, String> {
    let min_y = match root.get("yPos") {
        Some(Tag::Int(yp)) => *yp * 16,
        _ => -64,
    };
    let height = if min_y == 0 { 256 } else { 384 };
    deserialize_chunk_with_bounds(
        root,
        min_y,
        height,
        true,
        default_biome_id,
        biome_count,
        resolve_biome,
    )
}

/// Deserializes Anvil chunk NBT back into `LevelChunk` using explicit dimension height & skylight bounds.
pub fn deserialize_chunk_with_bounds(
    root: &CompoundTag,
    min_y: i32,
    height: i32,
    has_skylight: bool,
    default_biome_id: i32,
    biome_count: i32,
    resolve_biome: &dyn Fn(&str) -> i32,
) -> Result<LevelChunk, String> {
    let x = match root.get("xPos") {
        Some(Tag::Int(v)) => *v,
        _ => return Err("missing chunk xPos".into()),
    };
    let z = match root.get("zPos") {
        Some(Tag::Int(v)) => *v,
        _ => return Err("missing chunk zPos".into()),
    };

    let mut chunk = LevelChunk::with_bounds(
        x,
        z,
        min_y,
        height,
        has_skylight,
        default_biome_id,
        biome_count,
    );
    let min_sec_y = chunk.min_y >> 4;

    if let Some(Tag::Long(inh)) = root.get("InhabitedTime") {
        chunk.inhabited_time = *inh;
    }
    if let Some(Tag::Byte(light_on)) = root.get("isLightOn") {
        chunk.light.is_light_on = *light_on != 0;
    }

    if let Some(Tag::List(sections)) = root.get("sections") {
        for raw_sec in sections.0.iter() {
            let Tag::Compound(sec_tag) = raw_sec else {
                continue;
            };
            let sec_y = match sec_tag.get("Y") {
                Some(Tag::Byte(y)) => i32::from(*y),
                Some(Tag::Int(y)) => *y,
                _ => continue,
            };

            let lsec_idx = sec_y - (min_sec_y - 1);
            if lsec_idx >= 0 && (lsec_idx as usize) < chunk.light.sky.len() {
                if let Some(Tag::ByteArray(arr)) = sec_tag.get("BlockLight") {
                    let u: Vec<u8> = arr.iter().map(|&b| b as u8).collect();
                    chunk
                        .light
                        .set_block_section(lsec_idx as usize, DataLayer::from_bytes(&u));
                }
                if let Some(Tag::ByteArray(arr)) = sec_tag.get("SkyLight") {
                    let u: Vec<u8> = arr.iter().map(|&b| b as u8).collect();
                    chunk
                        .light
                        .set_sky_section(lsec_idx as usize, DataLayer::from_bytes(&u));
                }
            }

            let bsec_idx = sec_y - min_sec_y;
            if bsec_idx < 0 || (bsec_idx as usize) >= chunk.sections.len() {
                continue;
            }
            if let Some(Tag::Compound(bs_tag)) = sec_tag.get("block_states")
                && let Some(Tag::List(pal_list)) = bs_tag.get("palette")
            {
                let mut palette = Vec::with_capacity(pal_list.0.len());
                let mut found_sculk = false;
                for item in pal_list.0.iter() {
                    let st = match item {
                        Tag::Compound(c) => decode_state_nbt(c).unwrap_or(0),
                        _ => 0,
                    };
                    if !found_sculk
                        && matches!(
                            block_name(st),
                            "minecraft:sculk_sensor" | "minecraft:calibrated_sculk_sensor"
                        )
                    {
                        found_sculk = true;
                    }
                    palette.push(st);
                }
                if found_sculk {
                    chunk.has_sculk_listener = true;
                }
                if !palette.is_empty() {
                    let sec = chunk.section_mut(bsec_idx as usize);
                    if palette.len() == 1 {
                        let st = palette[0];
                        if st != 0 {
                            sec.fill_blocks_uniform(st);
                        }
                    } else if let Some(Tag::LongArray(longs)) = bs_tag.get("data") {
                        let bits = mth::ceillog2(palette.len() as i32).max(4);
                        if let Ok(storage) =
                            SimpleBitStorage::with_data(bits, 4096, Some(longs.clone()))
                        {
                            if bits <= 8 && palette.len() <= 256 {
                                let mut yzx_ids = [0i32; 4096];
                                let mut non_empty = 0i16;
                                let mut fluids = 0i16;
                                for (i, dst) in yzx_ids.iter_mut().enumerate() {
                                    let pid = storage.get(i as i32) as usize;
                                    let (id, st) = if pid < palette.len() {
                                        (pid as i32, palette[pid])
                                    } else {
                                        (0i32, palette[0])
                                    };
                                    *dst = id;
                                    if !is_air_state(st) {
                                        non_empty += 1;
                                    }
                                    if is_liquid_state(st) {
                                        fluids += 1;
                                    }
                                }
                                sec.fill_blocks_paletted(palette, &yzx_ids, non_empty, fluids);
                            } else {
                                for i in 0..4096 {
                                    let pid = storage.get(i) as usize;
                                    let st = palette.get(pid).copied().unwrap_or(0);
                                    let y = ((i >> 8) & 15) as u32;
                                    let z = ((i >> 4) & 15) as u32;
                                    let x = (i & 15) as u32;
                                    sec.set_block_state(x, y, z, st);
                                }
                            }
                        }
                    }
                }
            }

            if let Some(Tag::Compound(bio_tag)) = sec_tag.get("biomes")
                && let Some(Tag::List(pal_list)) = bio_tag.get("palette")
            {
                let mut palette = Vec::with_capacity(pal_list.0.len());
                for item in pal_list.0.iter() {
                    let bid = match item {
                        Tag::String(s) => s.as_str().map_or(default_biome_id, resolve_biome),
                        _ => default_biome_id,
                    };
                    palette.push(bid);
                }
                if !palette.is_empty() {
                    let sec = chunk.section_mut(bsec_idx as usize);
                    if palette.len() == 1 {
                        sec.fill_biomes_uniform(palette[0], biome_count);
                    } else if let Some(Tag::LongArray(longs)) = bio_tag.get("data") {
                        let bits = mth::ceillog2(palette.len() as i32).max(1);
                        if let Ok(storage) =
                            SimpleBitStorage::with_data(bits, 64, Some(longs.clone()))
                        {
                            if bits <= 3 && palette.len() <= 8 {
                                let mut yzx_ids = [0i32; 64];
                                for (i, dst) in yzx_ids.iter_mut().enumerate() {
                                    let pid = storage.get(i as i32) as usize;
                                    *dst = if pid < palette.len() { pid as i32 } else { 0 };
                                }
                                sec.fill_biomes_paletted(palette, &yzx_ids, biome_count);
                            } else {
                                for i in 0..64 {
                                    let pid = storage.get(i) as usize;
                                    let bid = palette.get(pid).copied().unwrap_or(default_biome_id);
                                    let y = ((i >> 4) & 3) as u32;
                                    let z = ((i >> 2) & 3) as u32;
                                    let x = (i & 3) as u32;
                                    sec.set_biome(x, y, z, bid);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // Seal all missing `SkyLight` sections below non-air/obscured sky layers so `implicit_sky_value`
    // never promotes an unstored dark underground cave section back up to sky light 15.
    if chunk.has_skylight && chunk.light.is_light_on {
        let mut seen_obstructed_above = false;
        for bsec_idx in (0..chunk.sections.len()).rev() {
            let lsec = bsec_idx + 1;
            let has_blocks = !chunk.sections[bsec_idx].has_only_air();
            let sky_is_none = chunk.light.sky.get(lsec).is_some_and(Option::is_none);
            if has_blocks {
                seen_obstructed_above = true;
            }
            if seen_obstructed_above && sky_is_none {
                chunk.light.set_sky_section(lsec, Some(DataLayer::new(0)));
            }
        }
        if seen_obstructed_above && chunk.light.sky.first().is_some_and(Option::is_none) {
            chunk.light.set_sky_section(0, Some(DataLayer::new(0)));
        }
    }

    if let Some(Tag::Compound(hms)) = root.get("Heightmaps") {
        let mut missing = [false; 3];
        for (i, hm) in chunk.heightmaps.iter_mut().enumerate() {
            let key = match i {
                0 => "WORLD_SURFACE",
                1 => "MOTION_BLOCKING",
                _ => "MOTION_BLOCKING_NO_LEAVES",
            };
            if let Some(Tag::LongArray(raw)) = hms.get(key) {
                let bits = mth::ceillog2(chunk.height + 1).max(1);
                if let Ok(st) = SimpleBitStorage::with_data(bits, 256, Some(raw.clone())) {
                    for z in 0..16 {
                        for x in 0..16 {
                            let v = st.get((x + z * 16) as i32);
                            hm.set_height(x, z, v + chunk.min_y);
                        }
                    }
                } else {
                    missing[i] = true;
                }
            } else {
                missing[i] = true;
            }
        }
        if missing.iter().any(|&m| m) {
            chunk.recompute_heightmaps_mask(missing);
        }
    } else {
        chunk.recompute_heightmaps();
    }

    if let Some(Tag::List(bes)) = root.get("block_entities") {
        for item in bes.0.iter() {
            if let Tag::Compound(c) = item {
                chunk.block_entities.push(c.clone());
            }
        }
    }

    chunk.dirty = false;
    Ok(chunk)
}
