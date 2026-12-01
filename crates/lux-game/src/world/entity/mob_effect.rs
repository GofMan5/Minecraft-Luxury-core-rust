//! port: net.minecraft.world.effect.MobEffectInstance @26.3
//!
//! Status effect instances (`speed`, `slowness`, `regeneration`, `poison`, `wither`, etc.)
//! with deterministic per-tick effects and wire flags (`UpdateMobEffect`).

use lux_data::builtin_registries::MOB_EFFECT;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MobEffectInstance {
    pub effect_id: i32,
    pub name: String,
    pub amplifier: i32,
    pub duration: i32,
    pub ambient: bool,
    pub visible: bool,
    pub show_icon: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct EffectTickOutcome {
    pub heal_amount: f32,
    pub poison_damage: f32,
    pub wither_damage: f32,
    pub hunger_exhaustion: f32,
    pub food_gain: i32,
    pub expired: bool,
}

impl MobEffectInstance {
    pub fn new(raw_name: &str, duration: i32, amplifier: i32) -> Option<Self> {
        let name = if raw_name.contains(':') {
            raw_name.to_string()
        } else {
            format!("minecraft:{raw_name}")
        };
        let effect_id = MOB_EFFECT.id(&name)?;
        Some(Self {
            effect_id,
            name,
            amplifier: amplifier.clamp(0, 255),
            duration,
            ambient: false,
            visible: true,
            show_icon: true,
        })
    }

    pub fn flags_byte(&self) -> i8 {
        let mut f = 0i8;
        if self.ambient {
            f |= 1;
        }
        if self.visible {
            f |= 2;
        }
        if self.show_icon {
            f |= 4;
        }
        f
    }

    pub fn bare_name(&self) -> &str {
        self.name.strip_prefix("minecraft:").unwrap_or(&self.name)
    }

    /// Advances this effect by 1 game tick, matching Mojang `MobEffect#shouldApplyEffectTickThisTick`.
    pub fn tick(&mut self) -> EffectTickOutcome {
        let mut out = EffectTickOutcome::default();
        if self.duration == 0 {
            out.expired = true;
            return out;
        }
        let amp = self.amplifier.clamp(0, 31) as u32;
        match self.bare_name() {
            "regeneration" => {
                let interval = (50 >> amp).max(1);
                if self.duration % interval == 0 {
                    out.heal_amount = 1.0;
                }
            }
            "poison" => {
                let interval = (25 >> amp).max(1);
                if self.duration % interval == 0 {
                    out.poison_damage = 1.0;
                }
            }
            "wither" => {
                let interval = (40 >> amp).max(1);
                if self.duration % interval == 0 {
                    out.wither_damage = 1.0;
                }
            }
            "hunger" => {
                out.hunger_exhaustion = 0.005 * (self.amplifier + 1) as f32;
            }
            "saturation" => {
                out.food_gain = self.amplifier + 1;
            }
            _ => {}
        }
        if self.duration > 0 {
            self.duration -= 1;
            if self.duration <= 0 {
                out.expired = true;
            }
        }
        out
    }
}
