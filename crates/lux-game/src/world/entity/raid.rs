//! port: net.minecraft.world.entity.raid.Raid @26.3
//!
//! Village raid wave controller: triggers when a player carrying `bad_omen` enters a village POI
//! cluster, spawns pillager/vindicator waves, tracks active raiders, and drives a synced BossBar.

use lux_core::chat::Component;
use lux_core::{BlockPos, Identifier, Vec3};
use lux_jcompat::mth;
use lux_protocol::packets::play::{BossBarColor, BossBarOverlay};
use uuid::Uuid;

use crate::world::entity::mob::{MobState, lookup_mob_species};
use crate::world::scores::bossbar::SharedBossBars;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RaidStatus {
    Ongoing,
    Victory,
    Loss,
    Stopped,
}

#[derive(Debug, Clone)]
pub struct Raid {
    pub id: i32,
    pub center: BlockPos,
    pub boss_id: Uuid,
    pub wave: i32,
    pub max_waves: i32,
    pub bad_omen_level: i32,
    pub active_raiders: Vec<i32>,
    pub total_health: f32,
    pub status: RaidStatus,
    pub cooldown_ticks: i32,
}

impl Raid {
    pub fn new(id: i32, center: BlockPos, bad_omen_level: i32, bossbars: &SharedBossBars) -> Self {
        let boss_key = format!("lux:raid_{id}");
        let ident = Identifier::parse(&boss_key).unwrap_or_else(|_| Identifier::vanilla("raid"));
        let mut boss_id = Uuid::new_v4();
        {
            let mut g = bossbars.inner.write().expect("bossbar lock");
            let _ = g.add(ident, Component::literal("Raid"));
            if let Some(bar) = g.bars.get_mut(&boss_key) {
                boss_id = bar.uuid;
                bar.color = BossBarColor::Red;
                bar.overlay = BossBarOverlay::Notched10;
                bar.max = 100;
                bar.value = 100;
                bar.visible = true;
            }
        }
        Self {
            id,
            center,
            boss_id,
            wave: 0,
            max_waves: (3 + bad_omen_level.clamp(1, 5)).min(7),
            bad_omen_level,
            active_raiders: Vec::new(),
            total_health: 1.0,
            status: RaidStatus::Ongoing,
            cooldown_ticks: 60,
        }
    }

    /// Advances the raid by 1 tick; returns newly spawned raiders when a wave begins.
    pub fn tick(
        &mut self,
        alive_raider_hp: &[(i32, f32)],
        bossbars: &SharedBossBars,
        next_id: &mut impl FnMut() -> i32,
    ) -> Vec<MobState> {
        if self.status != RaidStatus::Ongoing {
            return Vec::new();
        }
        self.active_raiders
            .retain(|eid| alive_raider_hp.iter().any(|(id, _)| id == eid));

        if self.active_raiders.is_empty() {
            if self.wave >= self.max_waves {
                self.status = RaidStatus::Victory;
                self.update_bossbar(bossbars, 0.0, "Raid - Victory");
                return Vec::new();
            }
            if self.cooldown_ticks > 0 {
                self.cooldown_ticks -= 1;
                return Vec::new();
            }
            self.wave += 1;
            self.cooldown_ticks = 100;
            return self.spawn_wave(next_id, bossbars);
        }

        let hp_sum: f32 = self
            .active_raiders
            .iter()
            .filter_map(|eid| {
                alive_raider_hp
                    .iter()
                    .find(|(id, _)| id == eid)
                    .map(|(_, hp)| *hp)
            })
            .sum();
        let progress = (hp_sum / self.total_health.max(1.0)).clamp(0.0, 1.0);
        self.update_bossbar(bossbars, progress, "Raid");
        Vec::new()
    }

    fn spawn_wave(
        &mut self,
        next_id: &mut impl FnMut() -> i32,
        bossbars: &SharedBossBars,
    ) -> Vec<MobState> {
        let count = 2 + self.wave;
        let mut out = Vec::new();
        let mut hp_sum = 0.0f32;
        for i in 0..count {
            let sp_name = if i % 3 == 2 && self.wave >= 2 {
                "vindicator"
            } else {
                "pillager"
            };
            if let Some(sp) = lookup_mob_species(sp_name) {
                let angle = f64::from(i) * (std::f64::consts::TAU / f64::from(count));
                let pos = Vec3::new(
                    f64::from(self.center.x) + mth::strict::cos(angle) * 16.0,
                    f64::from(self.center.y),
                    f64::from(self.center.z) + mth::strict::sin(angle) * 16.0,
                );
                let eid = next_id();
                let mut mob = MobState::new(
                    eid,
                    Uuid::new_v4(),
                    pos,
                    sp,
                    i64::from(self.id)
                        .wrapping_mul(31)
                        .wrapping_add(i64::from(i)),
                );
                mob.persistent = true;
                hp_sum += mob.living.max_health;
                self.active_raiders.push(eid);
                out.push(mob);
            }
        }
        self.total_health = hp_sum.max(1.0);
        self.update_bossbar(bossbars, 1.0, "Raid");
        out
    }

    fn update_bossbar(&self, bossbars: &SharedBossBars, progress: f32, title: &str) {
        let boss_key = format!("lux:raid_{}", self.id);
        let mut g = bossbars.inner.write().expect("bossbar lock");
        if let Some(bar) = g.bars.get_mut(&boss_key) {
            bar.name = Component::literal(title);
            bar.value = (progress * 100.0).round() as i32;
        }
    }
}
