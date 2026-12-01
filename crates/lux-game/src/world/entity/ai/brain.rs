//! port: net.minecraft.world.entity.ai.Brain @26.3
//!
//! Memory modules, daily schedule activities, and sensory inputs for Villagers and Brain-driven mobs.

use lux_core::{BlockPos, Vec3};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Activity {
    Core,
    Idle,
    Work,
    Rest,
    Meet,
    Panic,
    Fight,
}

#[derive(Debug, Clone, Default)]
pub struct BrainMemory {
    pub home: Option<BlockPos>,
    pub job_site: Option<BlockPos>,
    pub meeting_point: Option<BlockPos>,
    pub walk_target: Option<(BlockPos, f64)>,
    pub look_target: Option<Vec3>,
    pub attack_target: Option<i32>,
    pub hurt_by: Option<i32>,
    pub nearest_player: Option<(i32, Vec3)>,
    pub last_worked_tick: i64,
}

#[derive(Debug, Clone)]
pub struct BrainState {
    pub enabled: bool,
    pub activity: Activity,
    pub memories: BrainMemory,
    pub sensor_cooldown: i32,
}

impl Default for BrainState {
    fn default() -> Self {
        Self {
            enabled: false,
            activity: Activity::Idle,
            memories: BrainMemory::default(),
            sensor_cooldown: 0,
        }
    }
}

impl BrainState {
    pub fn villager() -> Self {
        Self {
            enabled: true,
            activity: Activity::Idle,
            memories: BrainMemory::default(),
            sensor_cooldown: 0,
        }
    }

    /// Evaluates vanilla villager daily schedule (`day_time % 24000`).
    pub fn update_schedule(&mut self, day_time: i64, hurt_ticks: i32) {
        if !self.enabled {
            return;
        }
        if hurt_ticks > 0 {
            self.activity = Activity::Panic;
            return;
        }
        if self.memories.attack_target.is_some() {
            self.activity = Activity::Fight;
            return;
        }
        let tod = day_time.rem_euclid(24000);
        self.activity = if (2000..9000).contains(&tod) {
            Activity::Work
        } else if (9000..11000).contains(&tod) {
            Activity::Meet
        } else if (12000..24000).contains(&tod) {
            Activity::Rest
        } else {
            Activity::Idle
        };
    }

    /// Chooses target walk block from active schedule + POI memories.
    pub fn desired_poi_target(&self) -> Option<BlockPos> {
        match self.activity {
            Activity::Work => self.memories.job_site,
            Activity::Meet => self.memories.meeting_point,
            Activity::Rest => self.memories.home,
            _ => None,
        }
    }
}
