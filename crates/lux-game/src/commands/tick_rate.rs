//! port: net.minecraft.server.ServerTickRateManager @26.3

use std::sync::Mutex;

#[derive(Debug, Clone)]
pub struct TickRateState {
    pub tick_rate: f32,
    pub frozen: bool,
    pub frozen_ticks_to_run: i64,
    pub sprint_ticks_remaining: i64,
    pub sprint_elapsed_ns: u128,
}

impl Default for TickRateState {
    fn default() -> Self {
        Self {
            tick_rate: 20.0,
            frozen: false,
            frozen_ticks_to_run: 0,
            sprint_ticks_remaining: 0,
            sprint_elapsed_ns: 0,
        }
    }
}

impl TickRateState {
    pub fn nanoseconds_per_tick(&self) -> u64 {
        let rate = self.tick_rate.clamp(1.0, 10_000.0);
        (1_000_000_000.0f64 / f64::from(rate)).round() as u64
    }
}

#[derive(Debug, Default)]
pub struct SharedTickRateManager {
    pub inner: Mutex<TickRateState>,
}

impl SharedTickRateManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn snapshot(&self) -> TickRateState {
        self.inner.lock().expect("tick rate lock").clone()
    }

    pub fn set_rate(&self, rate: f32) -> f32 {
        let mut g = self.inner.lock().expect("tick rate lock");
        g.tick_rate = rate.clamp(1.0, 10_000.0);
        g.tick_rate
    }

    pub fn set_frozen(&self, frozen: bool) -> (f32, bool) {
        let mut g = self.inner.lock().expect("tick rate lock");
        g.frozen = frozen;
        if !frozen {
            g.frozen_ticks_to_run = 0;
        }
        (g.tick_rate, g.frozen)
    }

    pub fn step_ticks(&self, ticks: i64) -> bool {
        let mut g = self.inner.lock().expect("tick rate lock");
        if !g.frozen {
            return false;
        }
        g.frozen_ticks_to_run = ticks.max(0);
        true
    }

    pub fn stop_stepping(&self) -> bool {
        let mut g = self.inner.lock().expect("tick rate lock");
        if g.frozen_ticks_to_run > 0 {
            g.frozen_ticks_to_run = 0;
            true
        } else {
            false
        }
    }

    pub fn request_sprint(&self, ticks: i64) -> bool {
        let mut g = self.inner.lock().expect("tick rate lock");
        let interrupted = g.sprint_ticks_remaining > 0;
        g.sprint_ticks_remaining = ticks.max(0);
        g.sprint_elapsed_ns = 0;
        interrupted
    }

    pub fn stop_sprint(&self) -> bool {
        let mut g = self.inner.lock().expect("tick rate lock");
        if g.sprint_ticks_remaining > 0 {
            g.sprint_ticks_remaining = 0;
            true
        } else {
            false
        }
    }

    /// Consumes one tick slot on the global server tick clock. Returns `(runs_world, is_sprinting, remaining_step)`.
    pub fn consume_tick_slot(&self) -> (bool, bool, i64) {
        let mut g = self.inner.lock().expect("tick rate lock");
        if g.sprint_ticks_remaining > 0 {
            g.sprint_ticks_remaining -= 1;
            return (true, true, g.frozen_ticks_to_run);
        }
        if !g.frozen {
            return (true, false, 0);
        }
        if g.frozen_ticks_to_run > 0 {
            g.frozen_ticks_to_run -= 1;
            (true, false, g.frozen_ticks_to_run)
        } else {
            (false, false, 0)
        }
    }
}
