//! Per-chunk sky and block light sections (`OVERWORLD_LIGHT_SECTIONS = 26`).

use lux_protocol::codec::BitSet;
use lux_protocol::types::LightData;

use super::data_layer::DataLayer;

pub const OVERWORLD_MIN_Y: i32 = -64;
pub const OVERWORLD_SECTIONS: usize = 24;
pub const OVERWORLD_LIGHT_SECTIONS: usize = OVERWORLD_SECTIONS + 2;

/// Stored sky + block `DataLayer`s for one chunk column (`light_sec_idx = 0..26`, corresponding to
/// block section `-1..=24`, i.e., Overworld `-5..=20`).
#[derive(Debug, Clone)]
pub struct ChunkLightData {
    pub sky: Vec<Option<DataLayer>>,
    pub block: Vec<Option<DataLayer>>,
    pub is_light_on: bool,
}

impl Default for ChunkLightData {
    fn default() -> Self {
        Self::new(OVERWORLD_LIGHT_SECTIONS)
    }
}

impl ChunkLightData {
    pub fn new(light_sections: usize) -> Self {
        Self {
            sky: vec![None; light_sections],
            block: vec![None; light_sections],
            is_light_on: false,
        }
    }

    /// Maps world `y` (`-80..=335` for Overworld) to `(light_sec_idx, local_y 0..15)`.
    #[inline]
    pub fn y_to_light_sec(&self, min_y: i32, y: i32) -> Option<(usize, usize)> {
        let rel = y - min_y;
        let rel_sec = (rel >> 4) + 1;
        if rel_sec < 0 || (rel_sec as usize) >= self.sky.len() {
            return None;
        }
        let local_y = (rel & 15) as usize;
        Some((rel_sec as usize, local_y))
    }

    #[inline]
    fn implicit_sky_value(&self, idx: usize, x: usize, z: usize) -> u8 {
        if let Some(layer) = self.sky[idx + 1..].iter().flatten().next() {
            return layer.get(x, 0, z);
        }
        if self.is_light_on { 15 } else { 0 }
    }

    #[inline]
    pub fn get_sky(&self, min_y: i32, x: usize, y: i32, z: usize) -> u8 {
        let Some((idx, ly)) = self.y_to_light_sec(min_y, y) else {
            return if y >= min_y + 384 { 15 } else { 0 };
        };
        match &self.sky[idx] {
            Some(layer) => layer.get(x, ly, z),
            None => self.implicit_sky_value(idx, x, z),
        }
    }

    #[inline]
    pub fn set_sky(&mut self, min_y: i32, x: usize, y: i32, z: usize, val: u8) {
        let Some((idx, ly)) = self.y_to_light_sec(min_y, y) else {
            return;
        };
        if self.sky[idx].is_none() {
            if !self.is_light_on {
                if val == 0 {
                    return;
                }
                self.sky[idx] = Some(DataLayer::new(0));
            } else {
                let found_upper = self.sky[idx + 1..].iter().flatten().next().cloned();
                match found_upper {
                    None => {
                        if val == 15 {
                            return;
                        }
                        self.sky[idx] = Some(DataLayer::new(15));
                    }
                    Some(upper) => {
                        if let Some(u) = upper.uniform_nibble() {
                            if val == u {
                                return;
                            }
                            self.sky[idx] = Some(DataLayer::new(u));
                        } else {
                            let mut fresh = DataLayer::new(0);
                            for cz in 0..16 {
                                for cx in 0..16 {
                                    let uv = upper.get(cx, 0, cz);
                                    if uv != 0 {
                                        for cy in 0..16 {
                                            fresh.set(cx, cy, cz, uv);
                                        }
                                    }
                                }
                            }
                            fresh.collapse_if_uniform();
                            self.sky[idx] = Some(fresh);
                        }
                    }
                }
            }
        }
        if let Some(layer) = &mut self.sky[idx] {
            layer.set(x, ly, z, val);
        }
    }

    #[inline]
    pub fn get_block(&self, min_y: i32, x: usize, y: i32, z: usize) -> u8 {
        let Some((idx, ly)) = self.y_to_light_sec(min_y, y) else {
            return 0;
        };
        match &self.block[idx] {
            Some(layer) => layer.get(x, ly, z),
            None => 0,
        }
    }

    #[inline]
    pub fn set_block(&mut self, min_y: i32, x: usize, y: i32, z: usize, val: u8) {
        let Some((idx, ly)) = self.y_to_light_sec(min_y, y) else {
            return;
        };
        if self.block[idx].is_none() {
            if val == 0 {
                return;
            }
            self.block[idx] = Some(DataLayer::new(0));
        }
        if let Some(layer) = &mut self.block[idx] {
            layer.set(x, ly, z, val);
        }
    }

    pub fn set_sky_section(&mut self, light_idx: usize, layer: Option<DataLayer>) {
        if let Some(slot) = self.sky.get_mut(light_idx) {
            *slot = layer;
        }
    }

    pub fn set_block_section(&mut self, light_idx: usize, layer: Option<DataLayer>) {
        if let Some(slot) = self.block.get_mut(light_idx) {
            *slot = layer;
        }
    }

    pub fn compact_uniform(&mut self) {
        for layer in self.sky.iter_mut().flatten() {
            layer.collapse_if_uniform();
        }
        for layer in self.block.iter_mut().flatten() {
            layer.collapse_if_uniform();
        }
    }

    /// Encodes `LightData` packet structure matching `ClientboundLevelChunkWithLightPacket` and
    /// `ClientboundLightUpdatePacket` (`docs/protocol/04 §12.6`).
    pub fn to_light_data(&self) -> LightData {
        let mut sky_y_mask = BitSet::default();
        let mut block_y_mask = BitSet::default();
        let mut empty_sky_y_mask = BitSet::default();
        let mut empty_block_y_mask = BitSet::default();
        let mut sky_updates = Vec::new();
        let mut block_updates = Vec::new();

        for (idx, layer_opt) in self.sky.iter().enumerate() {
            if let Some(layer) = layer_opt {
                if layer.is_empty() {
                    empty_sky_y_mask.set(idx, true);
                } else {
                    sky_y_mask.set(idx, true);
                    sky_updates.push(layer.to_bytes());
                }
            }
        }

        for (idx, layer_opt) in self.block.iter().enumerate() {
            if let Some(layer) = layer_opt {
                if layer.is_empty() {
                    empty_block_y_mask.set(idx, true);
                } else {
                    block_y_mask.set(idx, true);
                    block_updates.push(layer.to_bytes());
                }
            }
        }

        LightData {
            sky_y_mask,
            block_y_mask,
            empty_sky_y_mask,
            empty_block_y_mask,
            sky_updates,
            block_updates,
        }
    }
}
