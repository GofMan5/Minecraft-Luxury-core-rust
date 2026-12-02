//! port: net.minecraft.server.level.ThreadedLevelLightEngine @26.3

use std::collections::VecDeque;
use std::sync::Arc;

use indexmap::IndexMap;
use lux_core::{BlockPos, ChunkPos};
use lux_protocol::types::LightData;

use super::chunk_light::{ChunkLightData, OVERWORLD_LIGHT_SECTIONS, OVERWORLD_MIN_Y};
use super::data_layer::DataLayer;
use crate::world::level::block_state_props::{can_occlude, light_dampening, light_emission};
use crate::world::level::chunk::level_chunk::LevelChunk;

const DIRS: [(i32, i32, i32); 6] = [
    (0, -1, 0),
    (0, 1, 0),
    (-1, 0, 0),
    (1, 0, 0),
    (0, 0, -1),
    (0, 0, 1),
];

/// Light changes emitted by relighting (may span across multiple chunks / regions).
#[derive(Debug, Clone)]
pub struct ChunkLightUpdate {
    pub chunk_pos: ChunkPos,
    pub light_data: LightData,
}

/// Computes initial chunk sky & block light (`DataLayer` sections) off-tick.
pub fn init_chunk_light(chunk: &mut LevelChunk) {
    let min_y = chunk.min_y;
    let max_y = min_y + chunk.height - 1;
    let total_light_secs = chunk.light.sky.len();
    let num_secs = chunk.sections.len();

    // Match Mojang's `LayerLightSectionStorage#updateSectionStatus`: a light section is initialized
    // when its corresponding chunk section or any vertically adjacent chunk section is non-empty.
    let mut active = vec![false; total_light_secs];
    for (sec_idx, sec) in chunk.sections.iter().enumerate() {
        if !sec.has_only_air() {
            let base = sec_idx + 1;
            active[base - 1] = true;
            active[base] = true;
            if base + 1 < total_light_secs {
                active[base + 1] = true;
            }
        }
    }
    for (lsec, &is_active) in active.iter().enumerate() {
        if is_active {
            chunk.light.set_block_section(lsec, Some(DataLayer::new(0)));
        }
    }
    let mut sky_bfs: VecDeque<(usize, i32, usize, u8)> = VecDeque::new();
    let mut block_bfs: VecDeque<(usize, i32, usize, u8)> = VecDeque::new();

    if chunk.has_skylight {
        if active.first().copied().unwrap_or(false) {
            chunk.light.set_sky_section(0, Some(DataLayer::new(0)));
        }

        // Find highest section containing any block with light_dampening > 0 (above that everything is pure sky 15)
        let mut highest_opaque_sec: isize = -1;
        let mut sec_air = vec![false; num_secs];
        let mut sec_all_opaque = vec![false; num_secs];
        for (idx, sec) in chunk.sections.iter().enumerate().rev() {
            let only_air = sec.has_only_air();
            sec_air[idx] = only_air;
            if !only_air && sec.any_block_state_matches(|st| light_dampening(st) > 0) {
                highest_opaque_sec = idx as isize;
                if !sec.any_block_state_matches(|st| light_dampening(st) < 15) {
                    sec_all_opaque[idx] = true;
                }
                for below in 0..idx {
                    let bsec = &chunk.sections[below];
                    let b_air = bsec.has_only_air();
                    sec_air[below] = b_air;
                    if !b_air && !bsec.any_block_state_matches(|st| light_dampening(st) < 15) {
                        sec_all_opaque[below] = true;
                    }
                }
                break;
            }
        }

        let first_pure_sky_light_sec = (highest_opaque_sec + 2).max(1) as usize;
        for (lsec, &is_active) in active.iter().enumerate().skip(first_pure_sky_light_sec) {
            if is_active {
                chunk.light.set_sky_section(lsec, Some(DataLayer::new(15)));
            }
        }

        let scan_top_y = if highest_opaque_sec < 0 {
            min_y - 1
        } else {
            (min_y + (highest_opaque_sec as i32 + 1) * 16 - 1).min(max_y)
        };

        if scan_top_y >= min_y {
            let scan_top_sec = highest_opaque_sec as usize;
            let mut col_lowest_sky = [min_y; 256];
            let mut col_has_cavity_below = [false; 256];
            let mut air_has_open = vec![false; num_secs];
            let mut air_has_shadow = vec![false; num_secs];

            for z in 0..16 {
                for x in 0..16 {
                    let mut sky_val = 15u8;
                    let mut open_sky = true;
                    let mut lowest_open = scan_top_y + 1;

                    for sec_idx in (0..=scan_top_sec).rev() {
                        let sec_bot_y = min_y + (sec_idx as i32) * 16;
                        let sec_top_y = (sec_bot_y + 15).min(scan_top_y);

                        if !open_sky && sky_val == 0 && sec_all_opaque[sec_idx] {
                            continue;
                        }
                        if sec_air[sec_idx] {
                            if open_sky {
                                air_has_open[sec_idx] = true;
                            } else {
                                air_has_shadow[sec_idx] = true;
                                col_has_cavity_below[z * 16 + x] = true;
                                for y in (sec_bot_y..=sec_top_y).rev() {
                                    sky_val = sky_val.saturating_sub(1);
                                    if sky_val > 0 {
                                        chunk.light.set_sky(min_y, x, y, z, sky_val);
                                        if sky_val > 1 {
                                            sky_bfs.push_back((x, y, z, sky_val));
                                        }
                                    } else {
                                        break;
                                    }
                                }
                            }
                            continue;
                        }

                        let sec = &chunk.sections[sec_idx];
                        for y in (sec_bot_y..=sec_top_y).rev() {
                            let state =
                                sec.get_block_state(x as u32, (y - sec_bot_y) as u32, z as u32);
                            let damp = light_dampening(state);
                            if open_sky {
                                if damp >= 15 {
                                    open_sky = false;
                                    sky_val = 0;
                                    lowest_open = y + 1;
                                } else if damp > 0 {
                                    open_sky = false;
                                    sky_val = sky_val.saturating_sub(damp.max(1));
                                    lowest_open = y + 1;
                                }
                            } else if damp >= 15 {
                                sky_val = 0;
                            } else {
                                col_has_cavity_below[z * 16 + x] = true;
                                sky_val = sky_val.saturating_sub(damp.max(1));
                            }

                            if sky_val > 0 {
                                chunk.light.set_sky(min_y, x, y, z, sky_val);
                                if !open_sky && sky_val > 1 {
                                    sky_bfs.push_back((x, y, z, sky_val));
                                }
                            }
                        }
                    }
                    col_lowest_sky[z * 16 + x] = if open_sky { min_y } else { lowest_open };
                }
            }

            // Materialize all-open, mixed open+shadow, and dark opaque ceiling sky sections so
            // `implicit_sky_value` never leaks sky light 15 into caves/solid rock below.
            for sec_idx in 0..=scan_top_sec {
                let lsec = sec_idx + 1;
                let is_act = active.get(lsec).copied().unwrap_or(false);
                if sec_air[sec_idx] {
                    if air_has_open[sec_idx] && !air_has_shadow[sec_idx] {
                        if is_act {
                            chunk.light.set_sky_section(lsec, Some(DataLayer::new(15)));
                        }
                    } else if air_has_open[sec_idx] {
                        if chunk.light.sky.get(lsec).is_some_and(Option::is_none) {
                            chunk.light.set_sky_section(lsec, Some(DataLayer::new(0)));
                        }
                        let sec_bot_y = min_y + (sec_idx as i32) * 16;
                        let sec_top_y = (sec_bot_y + 15).min(scan_top_y);
                        for z in 0..16 {
                            for x in 0..16 {
                                if col_lowest_sky[z * 16 + x] <= sec_bot_y {
                                    for y in sec_bot_y..=sec_top_y {
                                        chunk.light.set_sky(min_y, x, y, z, 15);
                                    }
                                }
                            }
                        }
                    } else if is_act && chunk.light.sky.get(lsec).is_some_and(Option::is_none) {
                        chunk.light.set_sky_section(lsec, Some(DataLayer::new(0)));
                    }
                } else if is_act && chunk.light.sky.get(lsec).is_some_and(Option::is_none) {
                    chunk.light.set_sky_section(lsec, Some(DataLayer::new(0)));
                }
            }

            // Seed lateral BFS only where a column has a neighbor with lower obstruction / subterranean cavity
            for z in 0..16 {
                for x in 0..16 {
                    let my_floor = col_lowest_sky[z * 16 + x];
                    let mut seed_min_y = my_floor;
                    let mut seed_max_y = my_floor;
                    let mut needs_lateral = false;

                    for (dx, _, dz) in &DIRS[2..] {
                        let nx = x as i32 + dx;
                        let nz = z as i32 + dz;
                        if (0..16).contains(&nx) && (0..16).contains(&nz) {
                            let nidx = nz as usize * 16 + nx as usize;
                            if col_has_cavity_below[nidx] {
                                needs_lateral = true;
                                seed_min_y = seed_min_y.min(my_floor);
                                seed_max_y = seed_max_y.max(col_lowest_sky[nidx]);
                            } else if col_lowest_sky[nidx] > my_floor {
                                needs_lateral = true;
                                seed_min_y = seed_min_y.min(my_floor);
                                seed_max_y = seed_max_y.max(col_lowest_sky[nidx] - 1);
                            }
                        }
                    }
                    if needs_lateral {
                        for y in (seed_min_y.max(min_y)..=seed_max_y.min(scan_top_y)).rev() {
                            let s = chunk.light.get_sky(min_y, x, y, z);
                            if s > 1 {
                                sky_bfs.push_back((x, y, z, s));
                            }
                        }
                    }
                }
            }
        }

        while let Some((x, y, z, level)) = sky_bfs.pop_front() {
            if level <= 1 {
                continue;
            }
            let from_state = chunk.get_block_state(x, y, z);
            let from_occ = can_occlude(from_state);
            for &(dx, dy, dz) in &DIRS {
                let nx = x as i32 + dx;
                let ny = y + dy;
                let nz = z as i32 + dz;
                if !(0..16).contains(&nx)
                    || !(0..16).contains(&nz)
                    || ny < min_y
                    || ny > scan_top_y + 1
                {
                    continue;
                }
                let nux = nx as usize;
                let nuz = nz as usize;
                let to_state = chunk.get_block_state(nux, ny, nuz);
                if from_occ && can_occlude(to_state) {
                    continue;
                }
                let step = if dy == -1 && level == 15 && light_dampening(to_state) == 0 {
                    0
                } else {
                    light_dampening(to_state).max(1)
                };
                let new_level = level.saturating_sub(step);
                if new_level > chunk.light.get_sky(min_y, nux, ny, nuz) {
                    chunk.light.set_sky(min_y, nux, ny, nuz, new_level);
                    if new_level > 1 {
                        sky_bfs.push_back((nux, ny, nuz, new_level));
                    }
                }
            }
        }
    }

    // Block light seeding inside chunk (fast palette-level skip for sections with 0 emitters)
    for (sec_idx, sec) in chunk.sections.iter().enumerate() {
        if sec.has_only_air() || !sec.any_block_state_matches(|st| light_emission(st) > 0) {
            continue;
        }
        let base_y = min_y + (sec_idx as i32) * 16;
        for ly in 0..16usize {
            let wy = base_y + ly as i32;
            for lz in 0..16usize {
                for lx in 0..16usize {
                    let st = sec.get_block_state(lx as u32, ly as u32, lz as u32);
                    let emit = light_emission(st);
                    if emit > 0 {
                        chunk.light.set_block(min_y, lx, wy, lz, emit);
                        if emit > 1 {
                            block_bfs.push_back((lx, wy, lz, emit));
                        }
                    }
                }
            }
        }
    }

    while let Some((x, y, z, level)) = block_bfs.pop_front() {
        if level <= 1 {
            continue;
        }
        let from_occ = can_occlude(chunk.get_block_state(x, y, z));
        for &(dx, dy, dz) in &DIRS {
            let nx = x as i32 + dx;
            let ny = y + dy;
            let nz = z as i32 + dz;
            if !(0..16).contains(&nx) || !(0..16).contains(&nz) || ny < min_y || ny > max_y {
                continue;
            }
            let nux = nx as usize;
            let nuz = nz as usize;
            let to_state = chunk.get_block_state(nux, ny, nuz);
            if from_occ && can_occlude(to_state) {
                continue;
            }
            let damp = light_dampening(to_state).max(1);
            let new_level = level.saturating_sub(damp);
            if new_level > chunk.light.get_block(min_y, nux, ny, nuz) {
                chunk.light.set_block(min_y, nux, ny, nuz, new_level);
                if new_level > 1 {
                    block_bfs.push_back((nux, ny, nuz, new_level));
                }
            }
        }
    }

    chunk.light.is_light_on = true;
    chunk.light.compact_uniform();
}

/// Multi-chunk workspace allowing light BFS to traverse chunk and region borders lock-free using
/// fixed 3×3 `LevelChunk` slots and write back per-chunk `ChunkLightData` updates.
pub struct MultiChunkLightWorkspace {
    pub chunks: IndexMap<ChunkPos, LevelChunk>,
    pub dirty: IndexMap<ChunkPos, bool>,
    min_y: i32,
    max_y: i32,
    has_skylight: bool,
    base_cx: i32,
    base_cz: i32,
    slots: [Option<usize>; 9],
}

impl MultiChunkLightWorkspace {
    pub fn from_chunks(chunks: IndexMap<ChunkPos, LevelChunk>) -> Self {
        let mut dirty = IndexMap::with_capacity(chunks.len());
        let mut min_cx = i32::MAX;
        let mut min_cz = i32::MAX;
        let mut min_y = OVERWORLD_MIN_Y;
        let mut height = 384;
        let mut has_skylight = true;
        if let Some(first) = chunks.values().next() {
            min_y = first.min_y;
            height = first.height;
            has_skylight = first.has_skylight;
        }
        for &pos in chunks.keys() {
            dirty.insert(pos, false);
            if pos.x < min_cx {
                min_cx = pos.x;
            }
            if pos.z < min_cz {
                min_cz = pos.z;
            }
        }
        let base_cx = if min_cx == i32::MAX { 0 } else { min_cx };
        let base_cz = if min_cz == i32::MAX { 0 } else { min_cz };
        let mut slots = [None; 9];
        for (idx, pos) in chunks.keys().enumerate() {
            let dx = pos.x - base_cx;
            let dz = pos.z - base_cz;
            if (0..3).contains(&dx) && (0..3).contains(&dz) {
                slots[(dx as usize) * 3 + (dz as usize)] = Some(idx);
            }
        }
        Self {
            chunks,
            dirty,
            min_y,
            max_y: min_y + height - 1,
            has_skylight,
            base_cx,
            base_cz,
            slots,
        }
    }

    #[inline]
    fn chunk_by_pos(&self, cp: ChunkPos) -> Option<(usize, &LevelChunk)> {
        let dx = cp.x - self.base_cx;
        let dz = cp.z - self.base_cz;
        if (0..3).contains(&dx)
            && (0..3).contains(&dz)
            && let Some(idx) = self.slots[(dx as usize) * 3 + (dz as usize)]
            && let Some((_, c)) = self.chunks.get_index(idx)
        {
            return Some((idx, c));
        }
        self.chunks.get_full(&cp).map(|(idx, _, c)| (idx, c))
    }

    #[inline]
    fn chunk_by_pos_mut(&mut self, cp: ChunkPos) -> Option<(usize, &mut LevelChunk)> {
        let dx = cp.x - self.base_cx;
        let dz = cp.z - self.base_cz;
        if (0..3).contains(&dx)
            && (0..3).contains(&dz)
            && let Some(idx) = self.slots[(dx as usize) * 3 + (dz as usize)]
        {
            return self.chunks.get_index_mut(idx).map(|(_, c)| (idx, c));
        }
        self.chunks.get_full_mut(&cp).map(|(idx, _, c)| (idx, c))
    }

    #[inline]
    fn mark_dirty_idx(&mut self, idx: usize) {
        if let Some((_, d)) = self.dirty.get_index_mut(idx) {
            *d = true;
        }
    }

    fn get_state(&self, wx: i32, wy: i32, wz: i32) -> Option<u16> {
        if wy < self.min_y || wy > self.max_y {
            return None;
        }
        let cp = ChunkPos::new(wx >> 4, wz >> 4);
        let (_, c) = self.chunk_by_pos(cp)?;
        Some(c.get_block_state((wx & 15) as usize, wy, (wz & 15) as usize))
    }

    fn get_block_light(&self, wx: i32, wy: i32, wz: i32) -> u8 {
        let cp = ChunkPos::new(wx >> 4, wz >> 4);
        self.chunk_by_pos(cp).map_or(0, |(_, c)| {
            c.light
                .get_block(c.min_y, (wx & 15) as usize, wy, (wz & 15) as usize)
        })
    }

    fn set_block_light(&mut self, wx: i32, wy: i32, wz: i32, v: u8) {
        let cp = ChunkPos::new(wx >> 4, wz >> 4);
        if let Some((idx, c)) = self.chunk_by_pos_mut(cp) {
            let min_y = c.min_y;
            let lx = (wx & 15) as usize;
            let lz = (wz & 15) as usize;
            if c.light.get_block(min_y, lx, wy, lz) != v {
                c.light.set_block(min_y, lx, wy, lz, v);
                self.mark_dirty_idx(idx);
            }
        }
    }

    fn get_sky_light(&self, wx: i32, wy: i32, wz: i32) -> u8 {
        if !self.has_skylight {
            return 0;
        }
        if wy > self.max_y {
            return 15;
        }
        let cp = ChunkPos::new(wx >> 4, wz >> 4);
        self.chunk_by_pos(cp).map_or(0, |(_, c)| {
            c.light
                .get_sky(c.min_y, (wx & 15) as usize, wy, (wz & 15) as usize)
        })
    }

    fn set_sky_light(&mut self, wx: i32, wy: i32, wz: i32, v: u8) {
        if !self.has_skylight {
            return;
        }
        let cp = ChunkPos::new(wx >> 4, wz >> 4);
        if let Some((idx, c)) = self.chunk_by_pos_mut(cp) {
            let min_y = c.min_y;
            let lx = (wx & 15) as usize;
            let lz = (wz & 15) as usize;
            if c.light.get_sky(min_y, lx, wy, lz) != v {
                c.light.set_sky(min_y, lx, wy, lz, v);
                self.mark_dirty_idx(idx);
            }
        }
    }

    /// Incrementally updates both block and sky light across any loaded chunks in `self` after
    /// placing `new_state` at `pos` (works seamlessly across chunk and region boundaries).
    pub fn relight_at(&mut self, pos: BlockPos, new_state: u16) -> Vec<ChunkPos> {
        let (wx, wy, wz) = (pos.x, pos.y, pos.z);
        let min_y = self.min_y;
        let max_y = self.max_y;
        if wy < min_y || wy > max_y {
            return Vec::new();
        }

        // ---- Block light update ----
        let old_b = self.get_block_light(wx, wy, wz);
        let emit = light_emission(new_state);
        let mut b_dec: VecDeque<(i32, i32, i32, u8)> = VecDeque::new();
        let mut b_inc: VecDeque<(i32, i32, i32, u8)> = VecDeque::new();

        if old_b > 0 {
            self.set_block_light(wx, wy, wz, 0);
            b_dec.push_back((wx, wy, wz, old_b));
        } else {
            for &(dx, dy, dz) in &DIRS {
                let (nx, ny, nz) = (wx + dx, wy + dy, wz + dz);
                if (min_y..=max_y).contains(&ny) {
                    let nl = self.get_block_light(nx, ny, nz);
                    if nl > 1 {
                        b_inc.push_back((nx, ny, nz, nl));
                    }
                }
            }
        }

        if emit > 0 {
            self.set_block_light(wx, wy, wz, emit);
            b_inc.push_back((wx, wy, wz, emit));
        }

        while let Some((x, y, z, old_lv)) = b_dec.pop_front() {
            for &(dx, dy, dz) in &DIRS {
                let (nx, ny, nz) = (x + dx, y + dy, z + dz);
                if !(min_y..=max_y).contains(&ny) {
                    continue;
                }
                let nl = self.get_block_light(nx, ny, nz);
                if nl == 0 {
                    continue;
                }
                if nl < old_lv {
                    self.set_block_light(nx, ny, nz, 0);
                    let n_emit = self.get_state(nx, ny, nz).map_or(0, light_emission);
                    if n_emit > 0 {
                        self.set_block_light(nx, ny, nz, n_emit);
                        b_inc.push_back((nx, ny, nz, n_emit));
                    }
                    b_dec.push_back((nx, ny, nz, nl));
                } else {
                    b_inc.push_back((nx, ny, nz, nl));
                }
            }
        }

        while let Some((x, y, z, lv)) = b_inc.pop_front() {
            if lv <= 1 {
                continue;
            }
            for &(dx, dy, dz) in &DIRS {
                let (nx, ny, nz) = (x + dx, y + dy, z + dz);
                let Some(to_st) = self.get_state(nx, ny, nz) else {
                    continue;
                };
                let damp = light_dampening(to_st).max(1);
                let cand = lv.saturating_sub(damp);
                if cand > self.get_block_light(nx, ny, nz) {
                    self.set_block_light(nx, ny, nz, cand);
                    if cand > 1 {
                        b_inc.push_back((nx, ny, nz, cand));
                    }
                }
            }
        }

        // ---- Sky light column + neighbor update ----
        let cp = ChunkPos::new(wx >> 4, wz >> 4);
        if self.has_skylight && self.chunks.contains_key(&cp) {
            let mut s_dec: VecDeque<(i32, i32, i32, u8)> = VecDeque::new();
            let mut s_inc: VecDeque<(i32, i32, i32, u8)> = VecDeque::new();

            let mut open_above = true;
            for cy in (wy + 1)..=max_y {
                if let Some(st) = self.get_state(wx, cy, wz)
                    && light_dampening(st) > 0
                {
                    open_above = false;
                    break;
                }
            }

            for cy in (min_y..=wy).rev() {
                let Some(st) = self.get_state(wx, cy, wz) else {
                    break;
                };
                let old_s = self.get_sky_light(wx, cy, wz);
                let damp = light_dampening(st);
                if open_above && damp == 0 {
                    if old_s != 15 {
                        self.set_sky_light(wx, cy, wz, 15);
                        s_inc.push_back((wx, cy, wz, 15));
                    }
                } else {
                    open_above = false;
                    if old_s > 0 {
                        self.set_sky_light(wx, cy, wz, 0);
                        s_dec.push_back((wx, cy, wz, old_s));
                    } else if cy < wy && damp >= 15 {
                        // Already-dark opaque stratum below the edited block; deeper strata cannot gain sky light.
                        break;
                    } else {
                        for &(dx, dy, dz) in &DIRS {
                            let nl = self.get_sky_light(wx + dx, cy + dy, wz + dz);
                            if nl > 1 {
                                s_inc.push_back((wx + dx, cy + dy, wz + dz, nl));
                            }
                        }
                    }
                }
            }
            for &(dx, dy, dz) in &DIRS {
                let (nx, ny, nz) = (wx + dx, wy + dy, wz + dz);
                if (min_y..=max_y).contains(&ny) {
                    let nl = self.get_sky_light(nx, ny, nz);
                    if nl > 1 {
                        s_inc.push_back((nx, ny, nz, nl));
                    }
                }
            }

            while let Some((x, y, z, old_lv)) = s_dec.pop_front() {
                for &(dx, dy, dz) in &DIRS {
                    let (nx, ny, nz) = (x + dx, y + dy, z + dz);
                    if !(min_y..=max_y).contains(&ny) {
                        continue;
                    }
                    let nl = self.get_sky_light(nx, ny, nz);
                    if nl == 0 {
                        continue;
                    }
                    if nl < old_lv || (dy == -1 && old_lv == 15 && nl == 15) {
                        self.set_sky_light(nx, ny, nz, 0);
                        s_dec.push_back((nx, ny, nz, nl));
                    } else {
                        s_inc.push_back((nx, ny, nz, nl));
                    }
                }
            }

            while let Some((x, y, z, lv)) = s_inc.pop_front() {
                if lv <= 1 {
                    continue;
                }
                for &(dx, dy, dz) in &DIRS {
                    let (nx, ny, nz) = (x + dx, y + dy, z + dz);
                    let Some(to_st) = self.get_state(nx, ny, nz) else {
                        continue;
                    };
                    let damp = light_dampening(to_st);
                    let step = if dy == -1 && lv == 15 && damp == 0 {
                        0
                    } else {
                        damp.max(1)
                    };
                    let cand = lv.saturating_sub(step);
                    if cand > self.get_sky_light(nx, ny, nz) {
                        self.set_sky_light(nx, ny, nz, cand);
                        if cand > 1 {
                            s_inc.push_back((nx, ny, nz, cand));
                        }
                    }
                }
            }
        }

        let mut modified = Vec::new();
        for (&p, &is_dirty) in &self.dirty {
            if is_dirty {
                if let Some(c) = self.chunks.get_mut(&p) {
                    c.light.compact_uniform();
                }
                modified.push(p);
            }
        }
        modified
    }
}

/// Convenience helper checking light section count for Overworld (`26`).
pub fn default_chunk_light() -> ChunkLightData {
    ChunkLightData::new(OVERWORLD_LIGHT_SECTIONS)
}

/// Ensures cloned `Arc<LevelChunk>` shares zero locks during lighting.
pub fn clone_chunk_for_relight(chunk: &Arc<LevelChunk>) -> LevelChunk {
    (**chunk).clone()
}
