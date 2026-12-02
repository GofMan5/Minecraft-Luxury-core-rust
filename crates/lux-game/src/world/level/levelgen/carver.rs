//! port: net.minecraft.world.level.levelgen.carver.CaveWorldCarver @26.3
//!
//! Tunnel caves and canyon/ravine carvers with aquifer water-protection and deep-lava (`y <= -54`).

use std::sync::OnceLock;

use lux_jcompat::mth;
use lux_jcompat::random::{LegacyRandomSource, RandomSource};
use lux_worldgen::DimensionKind;

use crate::world::level::block_state_props::default_state_by_name;
use crate::world::level::chunk::level_chunk::LevelChunk;

#[inline]
fn carver_states() -> [u16; 4] {
    static CARVER_STATES: OnceLock<[u16; 4]> = OnceLock::new();
    *CARVER_STATES.get_or_init(|| {
        [
            default_state_by_name("minecraft:cave_air").unwrap_or(0),
            default_state_by_name("minecraft:water").unwrap_or(0),
            default_state_by_name("minecraft:lava").unwrap_or(0),
            default_state_by_name("minecraft:bedrock").unwrap_or(0),
        ]
    })
}

pub trait CarverTarget {
    fn chunk_x(&self) -> i32;
    fn chunk_z(&self) -> i32;
    fn min_y(&self) -> i32;
    fn height(&self) -> i32;
    fn get_state(&self, lx: usize, y: i32, lz: usize) -> u16;
    fn set_state(&mut self, lx: usize, y: i32, lz: usize, state: u16);
}

impl CarverTarget for LevelChunk {
    #[inline]
    fn chunk_x(&self) -> i32 {
        self.x
    }
    #[inline]
    fn chunk_z(&self) -> i32 {
        self.z
    }
    #[inline]
    fn min_y(&self) -> i32 {
        self.min_y
    }
    #[inline]
    fn height(&self) -> i32 {
        self.height
    }
    #[inline]
    fn get_state(&self, lx: usize, y: i32, lz: usize) -> u16 {
        self.get_block_state(lx, y, lz)
    }
    #[inline]
    fn set_state(&mut self, lx: usize, y: i32, lz: usize, state: u16) {
        self.set_block_state_raw(lx, y, lz, state);
    }
}

pub fn carve_chunk(seed: i64, dim: DimensionKind, chunk: &mut LevelChunk) {
    carve_target(seed, dim, chunk);
}

pub fn carve_target<T: CarverTarget>(seed: i64, dim: DimensionKind, target: &mut T) {
    if dim == DimensionKind::End {
        return;
    }
    let [air, water, lava, bedrock] = carver_states();

    let cx = target.chunk_x();
    let cz = target.chunk_z();
    let min_y = target.min_y();
    let range = 4i32;

    for ocx in (cx - range)..=(cx + range) {
        for ocz in (cz - range)..=(cz + range) {
            let chunk_seed = seed
                ^ (i64::from(ocx).wrapping_mul(341_873_128_712))
                ^ (i64::from(ocz).wrapping_mul(132_897_987_541));
            let mut rng = LegacyRandomSource::new(chunk_seed);

            // Tunnel cave rooms & branches
            let cave_count = rng.next_int_bounded(4);
            for _ in 0..cave_count {
                let sx = f64::from(ocx * 16 + rng.next_int_bounded(16));
                let sy = f64::from(rng.next_int_between_inclusive(min_y + 8, 56));
                let sz = f64::from(ocz * 16 + rng.next_int_bounded(16));
                let yaw = rng.next_float() * std::f32::consts::TAU;
                let pitch = (rng.next_float() - 0.5) * 0.4;
                let radius = 1.5 + rng.next_double() * 2.2;
                let len = 24 + rng.next_int_bounded(36);
                carve_tunnel(
                    target, sx, sy, sz, yaw, pitch, radius, len, air, water, lava, bedrock,
                );
            }

            // Occasional canyon / ravine
            if dim == DimensionKind::Overworld && rng.next_int_bounded(24) == 0 {
                let sx = f64::from(ocx * 16 + rng.next_int_bounded(16));
                let sy = f64::from(rng.next_int_between_inclusive(10, 62));
                let sz = f64::from(ocz * 16 + rng.next_int_bounded(16));
                let yaw = rng.next_float() * std::f32::consts::TAU;
                carve_ravine(target, sx, sy, sz, yaw, air, water, lava, bedrock);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn carve_tunnel<T: CarverTarget>(
    target: &mut T,
    mut x: f64,
    mut y: f64,
    mut z: f64,
    mut yaw: f32,
    mut pitch: f32,
    radius: f64,
    len: i32,
    air: u16,
    water: u16,
    lava: u16,
    bedrock: u16,
) {
    let min_wx = f64::from(target.chunk_x() * 16) - 4.0;
    let max_wx = f64::from(target.chunk_x() * 16 + 16) + 4.0;
    let min_wz = f64::from(target.chunk_z() * 16) - 4.0;
    let max_wz = f64::from(target.chunk_z() * 16 + 16) + 4.0;
    let reach = f64::from(len.max(0)) + radius + 0.5;
    if x < min_wx - reach || x > max_wx + reach || z < min_wz - reach || z > max_wz + reach {
        return;
    }

    for step in 0..len {
        let frac = f64::from(step) / f64::from(len.max(1));
        let r = radius * (0.4 + 0.6 * mth::strict::sin(frac * std::f64::consts::PI));
        if x >= min_wx && x <= max_wx && z >= min_wz && z <= max_wz {
            carve_ellipsoid(target, x, y, z, r, r * 0.85, air, water, lava, bedrock);
        }
        let cos_p = f64::from(mth::cos(f64::from(pitch)));
        x += f64::from(mth::cos(f64::from(yaw))) * cos_p;
        y += f64::from(mth::sin(f64::from(pitch)));
        z += f64::from(mth::sin(f64::from(yaw))) * cos_p;
        yaw += 0.05 * ((step % 5) as f32 - 2.0);
        pitch *= 0.9;
    }
}

#[allow(clippy::too_many_arguments)]
fn carve_ravine<T: CarverTarget>(
    target: &mut T,
    mut x: f64,
    y: f64,
    mut z: f64,
    yaw: f32,
    air: u16,
    water: u16,
    lava: u16,
    bedrock: u16,
) {
    let min_wx = f64::from(target.chunk_x() * 16) - 4.0;
    let max_wx = f64::from(target.chunk_x() * 16 + 16) + 4.0;
    let min_wz = f64::from(target.chunk_z() * 16) - 4.0;
    let max_wz = f64::from(target.chunk_z() * 16 + 16) + 4.0;
    let reach = 56.0;
    if x < min_wx - reach || x > max_wx + reach || z < min_wz - reach || z > max_wz + reach {
        return;
    }
    for step in 0..48 {
        if x >= min_wx && x <= max_wx && z >= min_wz && z <= max_wz {
            carve_ellipsoid(target, x, y, z, 2.2, 11.0, air, water, lava, bedrock);
        }
        x += f64::from(mth::cos(f64::from(yaw))) * 1.1;
        z += f64::from(mth::sin(f64::from(yaw))) * 1.1;
        let _ = step;
    }
}

#[allow(clippy::too_many_arguments)]
fn carve_ellipsoid<T: CarverTarget>(
    target: &mut T,
    cx: f64,
    cy: f64,
    cz: f64,
    rx: f64,
    ry: f64,
    air: u16,
    water: u16,
    lava: u16,
    bedrock: u16,
) {
    let chunk_x = target.chunk_x();
    let chunk_z = target.chunk_z();
    let min_y = target.min_y();
    let height = target.height();
    let x0 = (mth::floor(cx - rx) - chunk_x * 16).max(0);
    let x1 = (mth::ceil(cx + rx) - chunk_x * 16).min(15);
    let z0 = (mth::floor(cz - rx) - chunk_z * 16).max(0);
    let z1 = (mth::ceil(cz + rx) - chunk_z * 16).min(15);
    let y0 = mth::floor(cy - ry).max(min_y + 1);
    let y1 = mth::ceil(cy + ry).min(min_y + height - 2);

    for lx in x0..=x1 {
        let wx = f64::from(chunk_x * 16 + lx);
        let dx = (wx + 0.5 - cx) / rx;
        for lz in z0..=z1 {
            let wz = f64::from(chunk_z * 16 + lz);
            let dz = (wz + 0.5 - cz) / rx;
            if dx * dx + dz * dz >= 1.0 {
                continue;
            }
            for wy in y0..=y1 {
                let dy = (f64::from(wy) + 0.5 - cy) / ry;
                if dx * dx + dy * dy + dz * dz >= 1.0 {
                    continue;
                }
                let cur = target.get_state(lx as usize, wy, lz as usize);
                if crate::world::level::chunk::level_chunk_section::is_air_state(cur)
                    || cur == bedrock
                    || cur == water
                    || cur == lava
                {
                    continue;
                }
                let fill = if wy <= -54 { lava } else { air };
                if cur == fill {
                    continue;
                }
                // Protect water ceiling above caves
                if target.get_state(lx as usize, wy + 1, lz as usize) == water {
                    continue;
                }
                target.set_state(lx as usize, wy, lz as usize, fill);
            }
        }
    }
}
