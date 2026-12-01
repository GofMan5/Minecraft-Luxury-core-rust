//! port: net.minecraft.world.entity.ai.village.poi.PoiManager @26.3
//!
//! Spatial Point-of-Interest (POI) registry per chunk/region for villager jobs, beds, meeting bells,
//! and raid village centers.

use std::sync::{Arc, RwLock};

use indexmap::IndexMap;
use lux_core::{BlockPos, ChunkPos};

use crate::world::level::block_state_props::block_name;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PoiType {
    Home,
    Meeting,
    JobFarmer,
    JobArmorer,
    JobButcher,
    JobCartographer,
    JobCleric,
    JobFisherman,
    JobFletcher,
    JobLeatherworker,
    JobLibrarian,
    JobMason,
    JobShepherd,
    JobToolsmith,
    JobWeaponsmith,
}

impl PoiType {
    pub fn from_block_state(state: u16) -> Option<Self> {
        let name = block_name(state);
        let bare = name.strip_prefix("minecraft:").unwrap_or(name);
        match bare {
            b if b.ends_with("_bed") => Some(Self::Home),
            "bell" => Some(Self::Meeting),
            "composter" => Some(Self::JobFarmer),
            "blast_furnace" => Some(Self::JobArmorer),
            "smoker" => Some(Self::JobButcher),
            "cartography_table" => Some(Self::JobCartographer),
            "brewing_stand" => Some(Self::JobCleric),
            "barrel" => Some(Self::JobFisherman),
            "fletching_table" => Some(Self::JobFletcher),
            "cauldron" | "water_cauldron" => Some(Self::JobLeatherworker),
            "lectern" => Some(Self::JobLibrarian),
            "stonecutter" => Some(Self::JobMason),
            "loom" => Some(Self::JobShepherd),
            "smithing_table" => Some(Self::JobToolsmith),
            "grindstone" => Some(Self::JobWeaponsmith),
            _ => None,
        }
    }

    pub fn profession_id(self) -> Option<&'static str> {
        match self {
            Self::JobFarmer => Some("minecraft:farmer"),
            Self::JobArmorer => Some("minecraft:armorer"),
            Self::JobButcher => Some("minecraft:butcher"),
            Self::JobCartographer => Some("minecraft:cartographer"),
            Self::JobCleric => Some("minecraft:cleric"),
            Self::JobFisherman => Some("minecraft:fisherman"),
            Self::JobFletcher => Some("minecraft:fletcher"),
            Self::JobLeatherworker => Some("minecraft:leatherworker"),
            Self::JobLibrarian => Some("minecraft:librarian"),
            Self::JobMason => Some("minecraft:mason"),
            Self::JobShepherd => Some("minecraft:shepherd"),
            Self::JobToolsmith => Some("minecraft:toolsmith"),
            Self::JobWeaponsmith => Some("minecraft:weaponsmith"),
            Self::Home | Self::Meeting => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PoiRecord {
    pub pos: BlockPos,
    pub poi_type: PoiType,
    pub free_tickets: i32,
}

#[derive(Debug, Default)]
pub struct PoiManager {
    by_chunk: IndexMap<ChunkPos, IndexMap<BlockPos, PoiRecord>>,
}

impl PoiManager {
    pub fn on_block_changed(&mut self, pos: BlockPos, new_state: u16) {
        let cp = ChunkPos::new(pos.x >> 4, pos.z >> 4);
        if let Some(poi_type) = PoiType::from_block_state(new_state) {
            let chunk_map = self.by_chunk.entry(cp).or_default();
            chunk_map.insert(
                pos,
                PoiRecord {
                    pos,
                    poi_type,
                    free_tickets: 1,
                },
            );
        } else if let Some(chunk_map) = self.by_chunk.get_mut(&cp) {
            chunk_map.shift_remove(&pos);
            if chunk_map.is_empty() {
                self.by_chunk.shift_remove(&cp);
            }
        }
    }

    pub fn find_nearest(
        &self,
        origin: BlockPos,
        radius: i32,
        filter: impl Fn(PoiType) -> bool,
    ) -> Option<BlockPos> {
        let min_cx = (origin.x - radius) >> 4;
        let max_cx = (origin.x + radius) >> 4;
        let min_cz = (origin.z - radius) >> 4;
        let max_cz = (origin.z + radius) >> 4;
        let r2 = i64::from(radius) * i64::from(radius);
        let mut best: Option<(i64, BlockPos)> = None;
        for cx in min_cx..=max_cx {
            for cz in min_cz..=max_cz {
                let Some(chunk_map) = self.by_chunk.get(&ChunkPos::new(cx, cz)) else {
                    continue;
                };
                for rec in chunk_map.values() {
                    if !filter(rec.poi_type) {
                        continue;
                    }
                    let dx = i64::from(rec.pos.x - origin.x);
                    let dy = i64::from(rec.pos.y - origin.y);
                    let dz = i64::from(rec.pos.z - origin.z);
                    let d2 = dx * dx + dy * dy + dz * dz;
                    if d2 <= r2 && best.is_none_or(|(bd, _)| d2 < bd) {
                        best = Some((d2, rec.pos));
                    }
                }
            }
        }
        best.map(|(_, p)| p)
    }

    pub fn count_in_range(&self, origin: BlockPos, radius: i32) -> usize {
        let min_cx = (origin.x - radius) >> 4;
        let max_cx = (origin.x + radius) >> 4;
        let min_cz = (origin.z - radius) >> 4;
        let max_cz = (origin.z + radius) >> 4;
        let r2 = i64::from(radius) * i64::from(radius);
        let mut count = 0usize;
        for cx in min_cx..=max_cx {
            for cz in min_cz..=max_cz {
                let Some(chunk_map) = self.by_chunk.get(&ChunkPos::new(cx, cz)) else {
                    continue;
                };
                for rec in chunk_map.values() {
                    let dx = i64::from(rec.pos.x - origin.x);
                    let dy = i64::from(rec.pos.y - origin.y);
                    let dz = i64::from(rec.pos.z - origin.z);
                    if dx * dx + dy * dy + dz * dz <= r2 {
                        count += 1;
                    }
                }
            }
        }
        count
    }

    pub fn claim_free(&mut self, pos: BlockPos) -> Option<PoiType> {
        let cp = ChunkPos::new(pos.x >> 4, pos.z >> 4);
        let rec = self.by_chunk.get_mut(&cp)?.get_mut(&pos)?;
        if rec.free_tickets > 0 {
            rec.free_tickets -= 1;
            Some(rec.poi_type)
        } else {
            None
        }
    }

    pub fn release(&mut self, pos: BlockPos) {
        let cp = ChunkPos::new(pos.x >> 4, pos.z >> 4);
        if let Some(rec) = self.by_chunk.get_mut(&cp).and_then(|m| m.get_mut(&pos)) {
            rec.free_tickets = (rec.free_tickets + 1).min(1);
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SharedPoiStorage {
    pub inner: Arc<RwLock<PoiManager>>,
}
