//! port: net.minecraft.world.level.saveddata.maps.MapItemSavedData @26.3
//!
//! 128x128 color-indexed maps with zoom scale `0..=4`, decorations, terrain rendering from
//! `ShardedChunkStore`, and `Clientbound::MapItemData` delta packet emission.

use std::sync::RwLock;

use indexmap::IndexMap;
use lux_core::{BlockPos, ChunkPos, Vec3};
use lux_data::builtin_registries::MAP_DECORATION_TYPE;
use lux_protocol::packets::play::{MapDecorationWire, MapItemData, MapPatch};

use crate::runtime::chunk_store::ShardedChunkStore;
use crate::world::level::block_state_props::block_name;

#[derive(Debug, Clone)]
pub struct MapItemSavedData {
    pub map_id: i32,
    pub center_x: i32,
    pub center_z: i32,
    pub scale: u8,
    pub locked: bool,
    pub colors: [u8; 128 * 128],
    pub decorations: Vec<MapDecorationWire>,
}

impl MapItemSavedData {
    pub fn new(map_id: i32, center_x: i32, center_z: i32, scale: u8) -> Self {
        let clamped_scale = scale.min(4);
        let step = 128 * (1 << clamped_scale);
        let cx = ((center_x + 64) / step) * step - 64 + step / 2;
        let cz = ((center_z + 64) / step) * step - 64 + step / 2;
        Self {
            map_id,
            center_x: cx,
            center_z: cz,
            scale: clamped_scale,
            locked: false,
            colors: [0u8; 128 * 128],
            decorations: Vec::new(),
        }
    }

    /// Updates pixels around `player_pos` within 128-block map reveal radius from `ShardedChunkStore`.
    pub fn update_from_world(&mut self, chunks: &ShardedChunkStore, player_pos: Vec3, yaw: f32) {
        if !self.locked {
            let spp = 1i32 << self.scale;
            let px = player_pos.x.floor() as i32;
            let pz = player_pos.z.floor() as i32;
            let rel_px = (px - self.center_x) / spp + 64;
            let rel_pz = (pz - self.center_z) / spp + 64;
            let radius = 64 / spp.max(1);
            for mz in (rel_pz - radius).max(0)..=(rel_pz + radius).min(127) {
                for mx in (rel_px - radius).max(0)..=(rel_px + radius).min(127) {
                    let wx = self.center_x + (mx - 64) * spp;
                    let wz = self.center_z + (mz - 64) * spp;
                    let cp = ChunkPos::new(wx >> 4, wz >> 4);
                    if !chunks.is_ready(cp) {
                        continue;
                    }
                    let color = sample_surface_map_color(chunks, wx, wz);
                    if color != 0 {
                        self.colors[(mz as usize) * 128 + (mx as usize)] = color;
                    }
                }
            }
        }
        let spp = f64::from(1i32 << self.scale);
        let dx = (player_pos.x - f64::from(self.center_x)) / spp;
        let dz = (player_pos.z - f64::from(self.center_z)) / spp;
        let icon_x = (dx * 2.0).clamp(-128.0, 127.0) as i8;
        let icon_z = (dz * 2.0).clamp(-128.0, 127.0) as i8;
        let rot = (((f64::from(yaw) * 16.0 / 360.0) + 0.5).floor() as i32 & 15) as i8;
        let dec_type = MAP_DECORATION_TYPE.id("minecraft:player").unwrap_or(0);
        self.decorations = vec![MapDecorationWire {
            decoration_type: dec_type,
            x: icon_x,
            y: icon_z,
            rot,
            name: None,
        }];
    }

    pub fn to_full_packet(&self) -> MapItemData {
        MapItemData {
            map_id: self.map_id,
            scale: self.scale as i8,
            locked: self.locked,
            decorations: Some(self.decorations.clone()),
            color_patch: Some(MapPatch {
                width: 128,
                height: 128,
                start_x: 0,
                start_y: 0,
                map_colors: self.colors.to_vec(),
            }),
        }
    }
}

fn sample_surface_map_color(chunks: &ShardedChunkStore, wx: i32, wz: i32) -> u8 {
    for y in (-64..=319).rev() {
        let st = chunks.get_block_state_at(BlockPos::new(wx, y, wz));
        if st == 0 {
            continue;
        }
        let name = block_name(st);
        let bare = name.strip_prefix("minecraft:").unwrap_or(name);
        if bare == "air" || bare == "cave_air" || bare == "void_air" {
            continue;
        }
        let base_id = match bare {
            "grass_block" | "short_grass" | "tall_grass" | "fern" => 1,
            "sand" | "sandstone" => 2,
            "water" => 12,
            "lava" => 4,
            "ice" | "packed_ice" | "blue_ice" => 5,
            "snow" | "snow_block" => 8,
            "dirt" | "coarse_dirt" | "farmland" => 10,
            "stone" | "cobblestone" | "andesite" => 11,
            "oak_log" | "oak_planks" => 13,
            "deepslate" | "cobbled_deepslate" => 64,
            _ if bare.ends_with("leaves") => 7,
            _ => 11,
        };
        return base_id * 4 + 2;
    }
    0
}

#[derive(Debug, Default)]
pub struct MapStorage {
    pub next_id: i32,
    pub maps: IndexMap<i32, MapItemSavedData>,
}

#[derive(Debug, Default)]
pub struct SharedMapStorage {
    pub inner: RwLock<MapStorage>,
}

impl SharedMapStorage {
    pub fn create_map(&self, center_x: i32, center_z: i32, scale: u8) -> i32 {
        let mut g = self.inner.write().expect("map storage lock");
        let id = g.next_id;
        g.next_id += 1;
        g.maps
            .insert(id, MapItemSavedData::new(id, center_x, center_z, scale));
        id
    }
}
