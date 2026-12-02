//! port: net.minecraft.world.level.gameevent.GameEvent @26.3
//!
//! Vanilla vibration frequencies (1..=15), wool occlusion ray check, and SculkSensor activation.

use lux_core::{BlockPos, Vec3};
use lux_jcompat::mth;

use crate::runtime::chunk_store::ShardedChunkStore;
use crate::world::level::block_state_props::{block_name, with_state_property};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GameEventKind {
    Step,
    Flap,
    Swim,
    ElytraGlide,
    HitGround,
    Splash,
    ProjectileShoot,
    EntityInteract,
    Eat,
    ContainerOpen,
    ContainerClose,
    BlockDestroy,
    BlockPlace,
    FluidPlace,
    LightningStrike,
    Explode,
}

impl GameEventKind {
    /// port: net.minecraft.world.level.gameevent.vibrations.VibrationSystem#VIBRATION_FREQUENCY_FOR_EVENT
    pub fn vibration_frequency(self) -> u8 {
        match self {
            Self::Step => 1,
            Self::Flap => 2,
            Self::Swim => 3,
            Self::ElytraGlide => 4,
            Self::HitGround => 5,
            Self::Splash => 6,
            Self::ProjectileShoot => 3,
            Self::EntityInteract => 6,
            Self::Eat => 8,
            Self::ContainerOpen => 11,
            Self::ContainerClose => 10,
            Self::BlockDestroy => 12,
            Self::BlockPlace => 13,
            Self::FluidPlace => 13,
            Self::LightningStrike => 15,
            Self::Explode => 15,
        }
    }
}

pub fn is_wool_occluding(chunks: &ShardedChunkStore, from: Vec3, to: Vec3) -> bool {
    let steps = 16;
    for i in 1..steps {
        let t = f64::from(i) / f64::from(steps);
        let x = mth::floor(mth::lerp(t, from.x, to.x));
        let y = mth::floor(mth::lerp(t, from.y, to.y));
        let z = mth::floor(mth::lerp(t, from.z, to.z));
        let st = chunks.get_block_state_at(BlockPos::new(x, y, z));
        let name = block_name(st);
        if name.ends_with("_wool") || name.ends_with("_carpet") {
            return true;
        }
    }
    false
}

/// Emits a game event at `origin`, triggering any `sculk_sensor` / `calibrated_sculk_sensor` within radius
/// unless occluded by wool. Returns all activated sensor positions and their vibration frequency.
pub fn dispatch_game_event(
    chunks: &ShardedChunkStore,
    origin: Vec3,
    kind: GameEventKind,
) -> Vec<(BlockPos, u8)> {
    let freq = kind.vibration_frequency();
    let ox = mth::floor(origin.x);
    let oy = mth::floor(origin.y);
    let oz = mth::floor(origin.z);
    let radius = 8i32;
    let min_cx = (ox - radius) >> 4;
    let max_cx = (ox + radius) >> 4;
    let min_cz = (oz - radius) >> 4;
    let max_cz = (oz + radius) >> 4;
    if !chunks.has_sculk_in_chunk_box(min_cx, max_cx, min_cz, max_cz) {
        return Vec::new();
    }
    let mut triggered = Vec::new();
    for dx in -radius..=radius {
        for dy in -radius..=radius {
            for dz in -radius..=radius {
                if dx * dx + dy * dy + dz * dz > radius * radius {
                    continue;
                }
                let p = BlockPos::new(ox + dx, oy + dy, oz + dz);
                let st = chunks.get_block_state_at(p);
                let name = block_name(st);
                if name == "minecraft:sculk_sensor" || name == "minecraft:calibrated_sculk_sensor" {
                    let target = Vec3::new(
                        f64::from(p.x) + 0.5,
                        f64::from(p.y) + 0.5,
                        f64::from(p.z) + 0.5,
                    );
                    if !is_wool_occluding(chunks, origin, target) {
                        let s1 =
                            with_state_property(st, "sculk_sensor_phase", "active").unwrap_or(st);
                        let s2 = with_state_property(s1, "power", &freq.to_string()).unwrap_or(s1);
                        chunks.set_block_and_relight(p, s2);
                        triggered.push((p, freq));
                    }
                }
            }
        }
    }
    triggered
}
