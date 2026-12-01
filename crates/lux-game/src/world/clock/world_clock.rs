//! port: net.minecraft.world.clock.WorldClock @26.3

use lux_protocol::packets::play::ClockNetworkState;

/// Overworld / dimension tick clock (`ClientboundSetTimePacket` syncs it).
#[derive(Debug, Clone)]
pub struct WorldClock {
    pub game_time: i64,
    pub total_ticks: i64,
    pub partial_tick: f32,
    pub rate: f32,
    pub paused: bool,
}

impl Default for WorldClock {
    fn default() -> Self {
        Self {
            game_time: 0,
            total_ticks: 6000, // noon
            partial_tick: 0.0,
            rate: 1.0,
            paused: false,
        }
    }
}

impl WorldClock {
    pub fn tick(&mut self) {
        self.game_time = self.game_time.wrapping_add(1);
        if !self.paused {
            self.partial_tick += self.rate;
            let whole = self.partial_tick as i64;
            if whole != 0 {
                self.total_ticks = self.total_ticks.wrapping_add(whole);
                self.partial_tick -= whole as f32;
            }
        }
    }

    pub fn network_state(&self) -> ClockNetworkState {
        ClockNetworkState {
            total_ticks: self.total_ticks,
            partial_tick: self.partial_tick,
            rate: if self.paused { 0.0 } else { self.rate },
        }
    }
}
