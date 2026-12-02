//! port: net.minecraft.world.entity.LivingEntity @26.3

use lux_core::Vec3;
use lux_data::entity_data::living_entity as ld;
use lux_protocol::packets::play::{EntityDataEntry, EntityDataValue};
use uuid::Uuid;

use super::attribute::AttributeMap;
use super::damage_source::{DamageSource, mitigate_damage};
use super::entity::{Entity, flags};
use super::mob_effect::MobEffectInstance;
use crate::world::inventory::player_inventory::PlayerInventory;

/// Outcome of `LivingEntity::apply_damage`.
#[derive(Debug, Clone, Copy)]
pub struct HurtOutcome {
    pub applied: bool,
    pub actual_damage: f32,
    pub fatal: bool,
    pub send_hurt_anim: bool,
}

/// Living entity state (`net.minecraft.world.entity.LivingEntity`).
#[derive(Debug, Clone)]
pub struct LivingEntity {
    pub entity: Entity,
    pub y_head_rot: f32,
    pub y_head_rot_o: f32,
    pub y_body_rot: f32,
    pub health: f32,
    pub max_health: f32,
    pub movement_speed: f64,
    pub swing_ticks: i32,
    pub invulnerable_time: i32,
    pub last_hurt: f32,
    pub dead: bool,
    pub effects: Vec<MobEffectInstance>,
    pub attributes: AttributeMap,
    pub absorption: f32,
}

impl LivingEntity {
    pub fn new(id: i32, uuid: Uuid, pos: Vec3) -> Self {
        Self::with_attributes(id, uuid, pos, AttributeMap::new_player_defaults())
    }

    pub fn new_mob(id: i32, uuid: Uuid, pos: Vec3) -> Self {
        Self::with_attributes(id, uuid, pos, AttributeMap::empty_mob())
    }

    fn with_attributes(id: i32, uuid: Uuid, pos: Vec3, attributes: AttributeMap) -> Self {
        Self {
            entity: Entity::new(id, uuid, pos),
            y_head_rot: 0.0,
            y_head_rot_o: 0.0,
            y_body_rot: 0.0,
            health: 20.0,
            max_health: 20.0,
            movement_speed: 0.1,
            swing_ticks: 0,
            invulnerable_time: 0,
            last_hurt: 0.0,
            dead: false,
            effects: Vec::new(),
            attributes,
            absorption: 0.0,
        }
    }

    pub fn tick_living(&mut self) -> (Vec<i32>, bool, bool) {
        self.tick_living_inner(true)
    }

    pub fn tick_living_sim(&mut self) -> (Vec<i32>, bool, bool) {
        self.tick_living_inner(false)
    }

    fn tick_living_inner(&mut self, kill_on_wither: bool) -> (Vec<i32>, bool, bool) {
        self.entity.tick_base();
        self.y_head_rot_o = self.y_head_rot;
        if self.swing_ticks > 0 {
            self.swing_ticks -= 1;
        }
        if self.invulnerable_time > 0 {
            self.invulnerable_time -= 1;
        }
        if self.effects.is_empty() {
            self.entity.set_shared_flag(flags::GLOWING, false);
            return (Vec::new(), false, false);
        }
        let mut expired_effects = Vec::new();
        let mut poison_damage = 0.0f32;
        let mut wither_damage = 0.0f32;
        let mut heal_sum = 0.0f32;
        let mut glowing = false;

        for eff in &mut self.effects {
            let outcome = eff.tick();
            heal_sum += outcome.heal_amount;
            poison_damage += outcome.poison_damage;
            wither_damage += outcome.wither_damage;
            if outcome.expired {
                expired_effects.push(eff.effect_id);
            } else if eff.bare_name() == "glowing" {
                glowing = true;
            }
        }
        if !expired_effects.is_empty() {
            self.effects
                .retain(|e| !expired_effects.contains(&e.effect_id));
        }
        self.entity.set_shared_flag(flags::GLOWING, glowing);

        if heal_sum > 0.0 && !self.dead && self.health < self.max_health {
            self.health = (self.health + heal_sum).min(self.max_health);
        }
        if poison_damage > 0.0 && !self.dead && self.health > 1.0 {
            self.health = (self.health - poison_damage).max(1.0);
        }
        let fatal_wither = if wither_damage > 0.0 && !self.dead {
            let remaining = (self.health - wither_damage).max(0.0);
            if remaining <= 0.0 {
                if kill_on_wither {
                    self.health = 0.0;
                    self.dead = true;
                }
                true
            } else {
                self.health = remaining;
                false
            }
        } else {
            false
        };
        (
            expired_effects,
            heal_sum > 0.0 || poison_damage > 0.0 || wither_damage > 0.0,
            fatal_wither,
        )
    }

    pub fn recompute_attributes(&mut self, inv: &PlayerInventory) -> bool {
        let changed = self
            .attributes
            .sync_equipment_and_effects(&self.effects, inv);
        self.max_health = (self.attributes.get_value("minecraft:max_health") as f32).max(1.0);
        if self.health > self.max_health {
            self.health = self.max_health;
        }
        self.movement_speed = self.attributes.get_value("minecraft:movement_speed");
        changed
    }

    pub fn add_or_replace_effect(&mut self, inst: MobEffectInstance) {
        if inst.bare_name() == "absorption" {
            self.absorption = f32::from((inst.amplifier + 1).clamp(1, 32) as i16) * 4.0;
        } else if inst.bare_name() == "instant_health" {
            let heal = 4.0 * (1i32 << inst.amplifier.clamp(0, 10)) as f32;
            self.health = (self.health + heal).min(self.max_health);
            return;
        } else if inst.bare_name() == "instant_damage" {
            let dmg = 6.0 * (1i32 << inst.amplifier.clamp(0, 10)) as f32;
            self.health = (self.health - dmg).max(0.0);
            if self.health <= 0.0 {
                self.dead = true;
            }
            return;
        }
        if let Some(existing) = self
            .effects
            .iter_mut()
            .find(|e| e.effect_id == inst.effect_id)
        {
            if inst.amplifier > existing.amplifier
                || (inst.amplifier == existing.amplifier && inst.duration > existing.duration)
            {
                *existing = inst;
            }
        } else {
            self.effects.push(inst);
        }
    }

    pub fn remove_effect_by_id(&mut self, effect_id: i32) -> bool {
        let before = self.effects.len();
        self.effects.retain(|e| e.effect_id != effect_id);
        let removed = self.effects.len() < before;
        if removed && !self.effects.iter().any(|e| e.bare_name() == "absorption") {
            self.absorption = 0.0;
        }
        removed
    }

    pub fn clear_effects(&mut self) -> Vec<i32> {
        let ids = self.effects.iter().map(|e| e.effect_id).collect();
        self.effects.clear();
        self.absorption = 0.0;
        self.entity.set_shared_flag(flags::GLOWING, false);
        ids
    }

    /// Applies typed `DamageSource` with invulnerability frames, armor, toughness, Resistance,
    /// absorption, and knockback vector!
    pub fn apply_damage(
        &mut self,
        source: &DamageSource,
        raw_amount: f32,
        invulnerable_player: bool,
    ) -> HurtOutcome {
        if self.dead
            || raw_amount <= 0.0
            || (!source.kind.bypasses_invulnerability() && invulnerable_player)
        {
            return HurtOutcome {
                applied: false,
                actual_damage: 0.0,
                fatal: false,
                send_hurt_anim: false,
            };
        }

        let armor = self.attributes.get_value("minecraft:armor") as f32;
        let toughness = self.attributes.get_value("minecraft:armor_toughness") as f32;
        let mitigated = mitigate_damage(source.kind, raw_amount, armor, toughness, &self.effects);
        if mitigated <= 0.0 {
            return HurtOutcome {
                applied: false,
                actual_damage: 0.0,
                fatal: false,
                send_hurt_anim: false,
            };
        }

        let mut anim = true;
        let effective = if !source.kind.bypasses_invulnerability() && self.invulnerable_time > 10 {
            if mitigated <= self.last_hurt {
                return HurtOutcome {
                    applied: false,
                    actual_damage: 0.0,
                    fatal: false,
                    send_hurt_anim: false,
                };
            }
            let diff = mitigated - self.last_hurt;
            self.last_hurt = mitigated;
            anim = false;
            diff
        } else {
            self.last_hurt = mitigated;
            self.invulnerable_time = 20;
            mitigated
        };

        let mut rem = effective;
        if self.absorption > 0.0 {
            let absorbed = rem.min(self.absorption);
            self.absorption -= absorbed;
            rem -= absorbed;
        }
        if rem > 0.0 {
            self.health = (self.health - rem).max(0.0);
        }
        if self.health <= 0.0 {
            self.dead = true;
        }
        HurtOutcome {
            applied: true,
            actual_damage: effective,
            fatal: self.dead,
            send_hurt_anim: anim,
        }
    }

    pub fn knockback(&mut self, strength: f64, x_dir: f64, z_dir: f64) {
        let resist = self.attributes.get_value("minecraft:knockback_resistance");
        let s = strength * (1.0 - resist).clamp(0.0, 1.0);
        if s <= 0.0 {
            return;
        }
        let len_sq = x_dir * x_dir + z_dir * z_dir;
        if len_sq <= 1.0e-8 {
            return;
        }
        let len = len_sq.sqrt();
        self.entity.delta_movement = Vec3::new(
            self.entity.delta_movement.x * 0.5 - x_dir / len * s,
            if self.entity.on_ground {
                (self.entity.delta_movement.y * 0.5 + s).min(0.4)
            } else {
                self.entity.delta_movement.y
            },
            self.entity.delta_movement.z * 0.5 - z_dir / len * s,
        );
    }

    pub fn append_non_default_data(&self, out: &mut Vec<EntityDataEntry>) {
        self.entity.append_non_default_data(out);
        if (self.health - 1.0).abs() > f32::EPSILON {
            out.push(EntityDataEntry {
                index: ld::DATA_HEALTH_ID.id,
                serializer: ld::DATA_HEALTH_ID.serializer,
                value: EntityDataValue::Float(self.health),
            });
        }
    }
}
