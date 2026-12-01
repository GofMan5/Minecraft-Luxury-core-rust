//! port: net.minecraft.server.ServerTickRateManager @26.3

use lux_protocol::packets::play::{TickingState, TickingStep};

#[derive(Debug, Clone)]
pub struct ServerTickRateManager {
    pub tick_rate: f32,
    pub frozen: bool,
    pub frozen_ticks_to_run: i32,
}

impl Default for ServerTickRateManager {
    fn default() -> Self {
        Self {
            tick_rate: 20.0,
            frozen: false,
            frozen_ticks_to_run: 0,
        }
    }
}

impl ServerTickRateManager {
    pub fn runs_normally(&self) -> bool {
        !self.frozen || self.frozen_ticks_to_run > 0
    }

    pub fn tick(&mut self) {
        if self.frozen && self.frozen_ticks_to_run > 0 {
            self.frozen_ticks_to_run -= 1;
        }
    }

    pub fn state_packet(&self) -> TickingState {
        TickingState {
            tick_rate: self.tick_rate,
            is_frozen: self.frozen,
        }
    }

    pub fn step_packet(&self) -> TickingStep {
        TickingStep {
            tick_steps: self.frozen_ticks_to_run.max(0),
        }
    }
}
