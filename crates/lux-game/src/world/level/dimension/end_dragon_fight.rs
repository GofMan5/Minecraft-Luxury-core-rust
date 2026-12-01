//! port: net.minecraft.world.level.dimension.end.EndDragonFight @26.3
//!
//! 10 obsidian spikes with end crystals (2 caged), Ender Dragon fight phases, crystal healing,
//! boss bar synchronization, exit portal + dragon egg placement, and 20 end gateways.

use lux_core::chat::Component;
use lux_core::{BlockPos, Identifier, Vec3};
use lux_jcompat::mth;
use lux_protocol::packets::play::{BossBarColor, BossBarOverlay};
use uuid::Uuid;

use crate::runtime::chunk_store::ShardedChunkStore;
use crate::world::level::block_state_props::default_state_by_name;
use crate::world::scores::bossbar::SharedBossBars;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragonPhase {
    HoldingPattern,
    ChargingPlayer,
    StrafePlayer,
    LandingApproach,
    SittingFlaming,
    SittingScanning,
    Dying,
}

#[derive(Debug, Clone)]
pub struct EndSpike {
    pub center_x: i32,
    pub center_z: i32,
    pub radius: i32,
    pub height: i32,
    pub guarded: bool,
    pub crystal_alive: bool,
}

impl EndSpike {
    pub fn crystal_pos(&self) -> Vec3 {
        Vec3::new(
            f64::from(self.center_x) + 0.5,
            f64::from(self.height + 1),
            f64::from(self.center_z) + 0.5,
        )
    }

    pub fn build(&self, chunks: &ShardedChunkStore) {
        let obsidian = default_state_by_name("minecraft:obsidian").unwrap_or(1);
        let bedrock = default_state_by_name("minecraft:bedrock").unwrap_or(1);
        let bars = default_state_by_name("minecraft:iron_bars").unwrap_or(1);
        let r = self.radius;
        let mut edits = Vec::new();
        for dx in -r..=r {
            for dz in -r..=r {
                if dx * dx + dz * dz <= r * r + 1 {
                    for y in 0..self.height {
                        edits.push((
                            BlockPos::new(self.center_x + dx, y, self.center_z + dz),
                            obsidian,
                        ));
                    }
                }
            }
        }
        edits.push((
            BlockPos::new(self.center_x, self.height, self.center_z),
            bedrock,
        ));
        if self.guarded {
            for dx in -2..=2i32 {
                for dz in -2..=2i32 {
                    for dy in 0..=3i32 {
                        if dx.abs() == 2 || dz.abs() == 2 || dy == 3 {
                            edits.push((
                                BlockPos::new(
                                    self.center_x + dx,
                                    self.height + dy,
                                    self.center_z + dz,
                                ),
                                bars,
                            ));
                        }
                    }
                }
            }
        }
        chunks.set_blocks_batch(&edits);
    }
}

pub fn default_end_spikes() -> Vec<EndSpike> {
    let mut spikes = Vec::with_capacity(10);
    for i in 0..10 {
        let angle = 2.0 * std::f64::consts::PI * (f64::from(i) / 10.0);
        let x = mth::floor(42.0 * mth::strict::cos(angle));
        let z = mth::floor(42.0 * mth::strict::sin(angle));
        let radius = 2 + (i % 4);
        let height = 76 + i * 3;
        let guarded = i == 1 || i == 2;
        spikes.push(EndSpike {
            center_x: x,
            center_z: z,
            radius,
            height,
            guarded,
            crystal_alive: true,
        });
    }
    spikes
}

#[derive(Debug, Clone)]
pub struct EndDragonFight {
    pub bossbar_uuid: Uuid,
    pub dragon_killed: bool,
    pub previously_killed: bool,
    pub dragon_health: f32,
    pub dragon_max_health: f32,
    pub dragon_pos: Vec3,
    pub phase: DragonPhase,
    pub phase_ticks: u32,
    pub ticks: u64,
    pub spikes: Vec<EndSpike>,
    pub gateways_unlocked: Vec<BlockPos>,
}

impl EndDragonFight {
    pub fn new(bossbars: &SharedBossBars) -> Self {
        let mut guard = bossbars.inner.write().expect("bossbar lock");
        let _ = guard.add(
            Identifier::vanilla("ender_dragon"),
            Component::literal("Ender Dragon"),
        );
        let actual_id = if let Some(bar) = guard.get_mut("minecraft:ender_dragon") {
            bar.color = BossBarColor::Pink;
            bar.overlay = BossBarOverlay::Progress;
            bar.max = 200;
            bar.value = 200;
            bar.uuid
        } else {
            Uuid::new_v4()
        };
        Self {
            bossbar_uuid: actual_id,
            dragon_killed: false,
            previously_killed: false,
            dragon_health: 200.0,
            dragon_max_health: 200.0,
            dragon_pos: Vec3::new(0.0, 128.0, 0.0),
            phase: DragonPhase::HoldingPattern,
            phase_ticks: 0,
            ticks: 0,
            spikes: default_end_spikes(),
            gateways_unlocked: Vec::new(),
        }
    }

    pub fn alive_crystals(&self) -> usize {
        self.spikes.iter().filter(|s| s.crystal_alive).count()
    }

    pub fn destroy_crystal(&mut self, index: usize) -> bool {
        if let Some(sp) = self.spikes.get_mut(index)
            && sp.crystal_alive
        {
            sp.crystal_alive = false;
            // Vanilla crystal destruction deals 10 damage if dragon was tethered
            self.damage_dragon(10.0, None, &SharedBossBars::default());
            return true;
        }
        false
    }

    pub fn damage_dragon(
        &mut self,
        amount: f32,
        chunks: Option<&ShardedChunkStore>,
        bossbars: &SharedBossBars,
    ) -> i32 {
        if self.dragon_killed || amount <= 0.0 {
            return 0;
        }
        self.dragon_health = (self.dragon_health - amount).max(0.0);
        {
            let mut guard = bossbars.inner.write().expect("bossbar lock");
            if let Some(b) = guard.get_mut("minecraft:ender_dragon") {
                b.value = self.dragon_health.round() as i32;
            }
        }
        if self.dragon_health <= 0.0 {
            self.phase = DragonPhase::Dying;
            self.dragon_killed = true;
            if let Some(ch) = chunks {
                self.spawn_exit_portal(ch, !self.previously_killed);
                self.spawn_next_gateway(ch);
            }
            let xp = if self.previously_killed { 500 } else { 12_000 };
            self.previously_killed = true;
            let mut guard = bossbars.inner.write().expect("bossbar lock");
            let _ = guard.remove("minecraft:ender_dragon");
            return xp;
        }
        0
    }

    pub fn tick(&mut self, player_positions: &[Vec3], bossbars: &SharedBossBars) {
        if self.dragon_killed {
            return;
        }
        self.ticks += 1;
        self.phase_ticks += 1;

        // Orbit around (0, 88, 0)
        let angle = (self.ticks as f64) * 0.04;
        let radius = match self.phase {
            DragonPhase::LandingApproach
            | DragonPhase::SittingFlaming
            | DragonPhase::SittingScanning => 4.0,
            _ => 38.0,
        };
        let target_y = match self.phase {
            DragonPhase::SittingFlaming | DragonPhase::SittingScanning => 67.0,
            DragonPhase::LandingApproach => 74.0,
            _ => 94.0 + mth::strict::sin(angle * 2.0) * 6.0,
        };
        self.dragon_pos = Vec3::new(
            mth::strict::cos(angle) * radius,
            target_y,
            mth::strict::sin(angle) * radius,
        );

        // Crystal healing every 10 ticks if an alive crystal is within 32 blocks
        if self.ticks.is_multiple_of(10) {
            let healing = self.spikes.iter().any(|sp| {
                sp.crystal_alive
                    && sp.crystal_pos().distance_to_sqr(&self.dragon_pos) <= 32.0 * 32.0
            });
            if healing && self.dragon_health < self.dragon_max_health {
                self.dragon_health = (self.dragon_health + 1.0).min(self.dragon_max_health);
                let mut guard = bossbars.inner.write().expect("bossbar lock");
                if let Some(b) = guard.get_mut("minecraft:ender_dragon") {
                    b.value = self.dragon_health.round() as i32;
                }
            }
        }

        // Phase transitions
        if self.phase_ticks >= 160 {
            self.phase_ticks = 0;
            self.phase = match self.phase {
                DragonPhase::HoldingPattern => {
                    if !player_positions.is_empty() {
                        DragonPhase::StrafePlayer
                    } else {
                        DragonPhase::LandingApproach
                    }
                }
                DragonPhase::StrafePlayer | DragonPhase::ChargingPlayer => {
                    DragonPhase::LandingApproach
                }
                DragonPhase::LandingApproach => DragonPhase::SittingFlaming,
                DragonPhase::SittingFlaming => DragonPhase::SittingScanning,
                DragonPhase::SittingScanning | DragonPhase::Dying => DragonPhase::HoldingPattern,
            };
        }
    }

    pub fn spawn_exit_portal(&self, chunks: &ShardedChunkStore, with_egg: bool) {
        let bedrock = default_state_by_name("minecraft:bedrock").unwrap_or(1);
        let end_portal = default_state_by_name("minecraft:end_portal").unwrap_or(1);
        let egg = default_state_by_name("minecraft:dragon_egg").unwrap_or(1);
        let y0 = 64;
        let mut edits = Vec::new();
        for dx in -2..=2i32 {
            for dz in -2..=2i32 {
                let d2 = dx * dx + dz * dz;
                if d2 <= 5 {
                    let is_rim = d2 >= 4;
                    edits.push((
                        BlockPos::new(dx, y0, dz),
                        if is_rim { bedrock } else { end_portal },
                    ));
                }
            }
        }
        for dy in 1..=4 {
            edits.push((BlockPos::new(0, y0 + dy, 0), bedrock));
        }
        if with_egg {
            edits.push((BlockPos::new(0, y0 + 5, 0), egg));
        }
        chunks.set_blocks_batch(&edits);
    }

    pub fn spawn_next_gateway(&mut self, chunks: &ShardedChunkStore) {
        let idx = self.gateways_unlocked.len();
        if idx >= 20 {
            return;
        }
        let angle = 2.0 * std::f64::consts::PI * (-1.0 + 0.05 * (idx as f64));
        let gx = mth::floor(96.0 * mth::strict::cos(angle));
        let gz = mth::floor(96.0 * mth::strict::sin(angle));
        let gy = 75;
        let bedrock = default_state_by_name("minecraft:bedrock").unwrap_or(1);
        let gateway = default_state_by_name("minecraft:end_gateway").unwrap_or(bedrock);
        chunks.set_block_and_relight(BlockPos::new(gx, gy, gz), gateway);
        chunks.set_block_and_relight(BlockPos::new(gx, gy + 1, gz), bedrock);
        chunks.set_block_and_relight(BlockPos::new(gx, gy - 1, gz), bedrock);
        self.gateways_unlocked.push(BlockPos::new(gx, gy, gz));
    }
}
