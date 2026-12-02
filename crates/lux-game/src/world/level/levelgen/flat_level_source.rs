//! port: net.minecraft.world.level.levelgen.FlatLevelSource @26.3

use crate::world::level::block_state_props::is_liquid_state;
use crate::world::level::chunk::level_chunk::LevelChunk;
use crate::world::level::chunk::level_chunk_section::is_air_state;
use crate::world::level::levelgen::flat::flat_level_generator_settings::FlatLevelGeneratorSettings;

#[derive(Debug, Clone)]
pub struct FlatLevelSource {
    settings: FlatLevelGeneratorSettings,
}

impl Default for FlatLevelSource {
    fn default() -> Self {
        Self::new(FlatLevelGeneratorSettings::default_superflat(41, 67))
    }
}

impl FlatLevelSource {
    pub fn new(settings: FlatLevelGeneratorSettings) -> Self {
        Self { settings }
    }

    pub fn biome_id(&self) -> i32 {
        self.settings.biome_id
    }

    pub fn biome_count(&self) -> i32 {
        self.settings.biome_count
    }

    pub fn spawn_y(&self) -> f64 {
        self.settings.spawn_y()
    }

    // port: net.minecraft.world.level.levelgen.FlatLevelSource#buildTerrain h=a3ca7b9e
    pub fn build_terrain(&self, chunk: &mut LevelChunk) {
        let max_y = chunk.min_y + chunk.height;
        let air = chunk
            .sections
            .first()
            .map_or(0, |s| s.get_block_state(0, 0, 0));
        let mut sec_layers: Vec<[u16; 16]> = vec![[air; 16]; chunk.sections.len()];
        let mut y = chunk.min_y;
        for layer in &self.settings.layers {
            for _ in 0..layer.height {
                if y >= chunk.min_y && y < max_y {
                    let rel = (y - chunk.min_y) as usize;
                    sec_layers[rel >> 4][rel & 15] = layer.block_state;
                }
                y += 1;
            }
        }
        let mut any_non_air = false;
        let mut yzx_ids = [0i32; 4096];
        for (sec_idx, layers) in sec_layers.iter().enumerate() {
            let first = layers[0];
            if layers.iter().all(|&st| st == first) {
                if first != air {
                    chunk.section_mut(sec_idx).fill_blocks_uniform(first);
                    any_non_air = true;
                }
                continue;
            }
            let mut palette_vals: Vec<u16> = Vec::with_capacity(8);
            let mut non_empty = 0i16;
            let mut fluids = 0i16;
            for (ly, &st) in layers.iter().enumerate() {
                let pid = if let Some(idx) = palette_vals.iter().position(|&v| v == st) {
                    idx as i32
                } else {
                    let idx = palette_vals.len() as i32;
                    palette_vals.push(st);
                    idx
                };
                if !is_air_state(st) {
                    non_empty += 256;
                }
                if is_liquid_state(st) {
                    fluids += 256;
                }
                let base = ly << 8;
                yzx_ids[base..base + 256].fill(pid);
            }
            chunk.section_mut(sec_idx).fill_blocks_paletted(
                palette_vals,
                &yzx_ids,
                non_empty,
                fluids,
            );
            if non_empty > 0 {
                any_non_air = true;
            }
        }
        if any_non_air {
            chunk.dirty = true;
            chunk.recompute_heightmaps();
        }
    }
}
