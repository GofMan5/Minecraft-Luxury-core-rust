//! Per-chunk sky and block light sections (`OVERWORLD_LIGHT_SECTIONS = 26`, Nether/End `= 18`).

use std::sync::Arc;

use lux_protocol::codec::BitSet;
use lux_protocol::types::LightData;

use super::data_layer::DataLayer;

pub const OVERWORLD_MIN_Y: i32 = -64;
pub const OVERWORLD_SECTIONS: usize = 24;
pub const OVERWORLD_LIGHT_SECTIONS: usize = OVERWORLD_SECTIONS + 2;

/// Stored sky + block `DataLayer`s for one chunk column with Copy-on-Write `Arc<DataLayer>`
/// sharing so single-block edits clone only touched layers.
#[derive(Debug, Clone)]
pub struct ChunkLightData {
    pub min_y: i32,
    pub height: i32,
    pub has_skylight: bool,
    pub sky: Vec<Option<Arc<DataLayer>>>,
    pub block: Vec<Option<Arc<DataLayer>>>,
    pub is_light_on: bool,
}

impl Default for ChunkLightData {
    fn default() -> Self {
        Self::new(OVERWORLD_LIGHT_SECTIONS)
    }
}

impl ChunkLightData {
    pub fn new(light_sections: usize) -> Self {
        Self::with_bounds(
            OVERWORLD_MIN_Y,
            (light_sections.saturating_sub(2) as i32) * 16,
            true,
        )
    }

    pub fn with_bounds(min_y: i32, height: i32, has_skylight: bool) -> Self {
        let light_sections = (height / 16).max(0) as usize + 2;
        Self {
            min_y,
            height,
            has_skylight,
            sky: vec![None; light_sections],
            block: vec![None; light_sections],
            is_light_on: false,
        }
    }

    /// Maps world `y` to `(light_sec_idx, local_y 0..15)`.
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
        if !self.has_skylight {
            return 0;
        }
        if let Some(layer) = self.sky[idx + 1..].iter().flatten().next() {
            return layer.get(x, 0, z);
        }
        if self.is_light_on { 15 } else { 0 }
    }

    #[inline]
    pub fn get_sky(&self, min_y: i32, x: usize, y: i32, z: usize) -> u8 {
        if !self.has_skylight {
            return 0;
        }
        let Some((idx, ly)) = self.y_to_light_sec(min_y, y) else {
            return if y >= min_y + self.height { 15 } else { 0 };
        };
        match &self.sky[idx] {
            Some(layer) => layer.get(x, ly, z),
            None => self.implicit_sky_value(idx, x, z),
        }
    }

    #[inline]
    pub fn set_sky(&mut self, min_y: i32, x: usize, y: i32, z: usize, val: u8) {
        if !self.has_skylight {
            return;
        }
        let Some((idx, ly)) = self.y_to_light_sec(min_y, y) else {
            return;
        };
        if self.sky[idx].is_none() {
            if !self.is_light_on {
                if val == 0 {
                    return;
                }
                self.sky[idx] = Some(Arc::new(DataLayer::new(0)));
            } else {
                let found_upper = self.sky[idx + 1..].iter().flatten().next().cloned();
                match found_upper {
                    None => {
                        if val == 15 {
                            return;
                        }
                        self.sky[idx] = Some(Arc::new(DataLayer::new(15)));
                    }
                    Some(upper) => {
                        if let Some(u) = upper.uniform_nibble() {
                            if val == u {
                                return;
                            }
                            self.sky[idx] = Some(Arc::new(DataLayer::new(u)));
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
                            self.sky[idx] = Some(Arc::new(fresh));
                        }
                    }
                }
            }
        }
        if let Some(arc_layer) = &mut self.sky[idx] {
            Arc::make_mut(arc_layer).set(x, ly, z, val);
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
            self.block[idx] = Some(Arc::new(DataLayer::new(0)));
        }
        if let Some(arc_layer) = &mut self.block[idx] {
            Arc::make_mut(arc_layer).set(x, ly, z, val);
        }
    }

    pub fn set_sky_section(&mut self, light_idx: usize, layer: Option<DataLayer>) {
        if let Some(slot) = self.sky.get_mut(light_idx) {
            *slot = layer.map(Arc::new);
        }
    }

    pub fn set_block_section(&mut self, light_idx: usize, layer: Option<DataLayer>) {
        if let Some(slot) = self.block.get_mut(light_idx) {
            *slot = layer.map(Arc::new);
        }
    }

    pub fn compact_uniform(&mut self) {
        for layer_opt in &mut self.sky {
            if let Some(arc) = layer_opt
                && let Some(inner) = Arc::get_mut(arc)
            {
                inner.collapse_if_uniform();
            }
        }
        for layer_opt in &mut self.block {
            if let Some(arc) = layer_opt
                && let Some(inner) = Arc::get_mut(arc)
            {
                inner.collapse_if_uniform();
            }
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

        if self.has_skylight {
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
