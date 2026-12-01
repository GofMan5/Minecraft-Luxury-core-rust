//! port: net.minecraft.world.level.border.WorldBorder @26.3

use lux_protocol::packets::play::InitializeBorder;

#[derive(Debug, Clone)]
pub struct WorldBorder {
    pub center_x: f64,
    pub center_z: f64,
    pub old_size: f64,
    pub new_size: f64,
    pub lerp_time: i64,
    pub lerp_elapsed: i64,
    pub absolute_max_size: i32,
    pub warning_blocks: i32,
    pub warning_time: i32,
    pub damage_per_block: f64,
    pub damage_safe_zone: f64,
}

impl Default for WorldBorder {
    fn default() -> Self {
        Self {
            center_x: 0.0,
            center_z: 0.0,
            old_size: 59_999_968.0,
            new_size: 59_999_968.0,
            lerp_time: 0,
            lerp_elapsed: 0,
            absolute_max_size: 29_999_984,
            warning_blocks: 5,
            warning_time: 300,
            damage_per_block: 0.2,
            damage_safe_zone: 5.0,
        }
    }
}

impl WorldBorder {
    pub fn current_size(&self) -> f64 {
        if self.lerp_time <= 0 || self.lerp_elapsed >= self.lerp_time {
            return self.new_size;
        }
        let frac = (self.lerp_elapsed as f64) / (self.lerp_time as f64);
        self.old_size + (self.new_size - self.old_size) * frac
    }

    pub fn set_size(&mut self, size: f64, duration_ms: i64) {
        let clamped = size.clamp(1.0, f64::from(self.absolute_max_size) * 2.0);
        if duration_ms <= 0 {
            self.old_size = clamped;
            self.new_size = clamped;
            self.lerp_time = 0;
            self.lerp_elapsed = 0;
        } else {
            self.old_size = self.current_size();
            self.new_size = clamped;
            self.lerp_time = duration_ms;
            self.lerp_elapsed = 0;
        }
    }

    pub fn tick_ms(&mut self, delta_ms: i64) {
        if self.lerp_time > 0 && self.lerp_elapsed < self.lerp_time {
            self.lerp_elapsed = (self.lerp_elapsed + delta_ms).min(self.lerp_time);
            if self.lerp_elapsed >= self.lerp_time {
                self.old_size = self.new_size;
                self.lerp_time = 0;
            }
        }
    }

    /// Signed distance inside border: positive if inside, negative if outside.
    pub fn distance_to_border(&self, x: f64, z: f64) -> f64 {
        let half = self.current_size() * 0.5;
        let dx = half - (x - self.center_x).abs();
        let dz = half - (z - self.center_z).abs();
        dx.min(dz)
    }

    pub fn damage_at(&self, x: f64, z: f64) -> f32 {
        let dist_outside = -self.distance_to_border(x, z);
        if dist_outside > self.damage_safe_zone {
            ((dist_outside - self.damage_safe_zone) * self.damage_per_block) as f32
        } else {
            0.0
        }
    }

    pub fn to_initialize_packet(&self) -> InitializeBorder {
        InitializeBorder {
            new_center_x: self.center_x,
            new_center_z: self.center_z,
            old_size: self.old_size,
            new_size: self.new_size,
            lerp_time: self.lerp_time,
            new_absolute_max_size: self.absolute_max_size,
            warning_blocks: self.warning_blocks,
            warning_time: self.warning_time,
        }
    }
}
