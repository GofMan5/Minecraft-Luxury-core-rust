//! port: net.minecraft.server.level.ServerLevel#advanceWeatherCycle @26.3
//!
//! Weather state (`rain`, `thunder`), timers, and lightning-bolt transformation logic.

use lux_jcompat::random::{LegacyRandomSource, RandomSource};

#[derive(Debug, Clone)]
pub struct WeatherState {
    pub raining: bool,
    pub thundering: bool,
    pub clear_weather_time: i32,
    pub rain_time: i32,
    pub thunder_time: i32,
    pub rain_level: f32,
    pub thunder_level: f32,
    rng: LegacyRandomSource,
}

impl Default for WeatherState {
    fn default() -> Self {
        Self::new(0)
    }
}

impl WeatherState {
    pub fn new(seed: i64) -> Self {
        Self {
            raining: false,
            thundering: false,
            clear_weather_time: 0,
            rain_time: 12_000,
            thunder_time: 12_000,
            rain_level: 0.0,
            thunder_level: 0.0,
            rng: LegacyRandomSource::new(seed ^ 0x5A17),
        }
    }

    pub fn set(&mut self, rain: bool, thunder: bool, duration_ticks: i32) {
        self.raining = rain;
        self.thundering = thunder;
        if !rain && !thunder {
            self.clear_weather_time = duration_ticks.max(0);
            self.rain_time = 0;
            self.thunder_time = 0;
        } else {
            self.clear_weather_time = 0;
            self.rain_time = duration_ticks.max(0);
            self.thunder_time = if thunder { duration_ticks.max(0) } else { 0 };
        }
    }

    /// Advances weather by 1 tick. Returns `Some((raining, thundering))` when binary flags change.
    pub fn tick(&mut self, do_weather_cycle: bool) -> Option<(bool, bool)> {
        let prev = (self.raining, self.thundering);
        if do_weather_cycle {
            if self.clear_weather_time > 0 {
                self.clear_weather_time -= 1;
                self.raining = false;
                self.thundering = false;
            } else {
                if self.thunder_time > 0 {
                    self.thunder_time -= 1;
                } else {
                    self.thundering = !self.thundering;
                    self.thunder_time = if self.thundering {
                        self.rng.next_int_between_inclusive(3600, 15_600)
                    } else {
                        self.rng.next_int_between_inclusive(12_000, 180_000)
                    };
                }
                if self.rain_time > 0 {
                    self.rain_time -= 1;
                } else {
                    self.raining = !self.raining;
                    self.rain_time = if self.raining {
                        self.rng.next_int_between_inclusive(12_000, 24_000)
                    } else {
                        self.rng.next_int_between_inclusive(12_000, 180_000)
                    };
                }
            }
        }
        self.rain_level =
            (self.rain_level + if self.raining { 0.01 } else { -0.01 }).clamp(0.0, 1.0);
        self.thunder_level =
            (self.thunder_level + if self.thundering { 0.01 } else { -0.01 }).clamp(0.0, 1.0);

        let next = (self.raining, self.thundering);
        (next != prev).then_some(next)
    }
}

pub fn lightning_struck_mob_replacement(species_id: &str) -> Option<&'static str> {
    match species_id {
        "villager" => Some("witch"),
        "pig" => Some("zombified_piglin"),
        _ => None,
    }
}
