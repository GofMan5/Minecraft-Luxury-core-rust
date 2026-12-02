//! port: net.minecraft.world.entity.player.Player @26.3

use lux_core::{GameProfile, GameType, ItemStack, Vec3};
use lux_data::entity_data::{avatar as ad, player as pd};
use lux_protocol::packets::common::HumanoidArm;
use lux_protocol::packets::play::{ClientboundPlayerAbilities, EntityDataEntry, EntityDataValue};

use crate::world::entity::living_entity::LivingEntity;
use crate::world::inventory::player_inventory::PlayerInventory;

#[derive(Debug, Clone)]
pub struct Abilities {
    pub invulnerable: bool,
    pub flying: bool,
    pub mayfly: bool,
    pub instabuild: bool,
    pub flying_speed: f32,
    pub walking_speed: f32,
}

impl Default for Abilities {
    fn default() -> Self {
        Self {
            invulnerable: false,
            flying: false,
            mayfly: false,
            instabuild: false,
            flying_speed: 0.05,
            walking_speed: 0.1,
        }
    }
}

impl Abilities {
    pub fn apply_game_mode(&mut self, mode: GameType) {
        match mode {
            GameType::Creative => {
                self.invulnerable = true;
                self.mayfly = true;
                self.instabuild = true;
            }
            GameType::Spectator => {
                self.invulnerable = true;
                self.mayfly = true;
                self.flying = true;
                self.instabuild = false;
            }
            GameType::Survival | GameType::Adventure => {
                self.invulnerable = false;
                self.mayfly = false;
                self.flying = false;
                self.instabuild = false;
            }
        }
    }

    pub fn to_packet(&self) -> ClientboundPlayerAbilities {
        ClientboundPlayerAbilities {
            invulnerable: self.invulnerable,
            flying: self.flying,
            can_fly: self.mayfly,
            instabuild: self.instabuild,
            flying_speed: self.flying_speed,
            walking_speed: self.walking_speed,
        }
    }
}

/// Shared player entity state (`net.minecraft.world.entity.player.Player`).
#[derive(Debug, Clone)]
pub struct Player {
    pub living: LivingEntity,
    pub profile: GameProfile,
    pub abilities: Abilities,
    pub inventory: PlayerInventory,
    pub selected_slot: i16,
    pub food_level: i32,
    pub saturation: f32,
    pub exhaustion: f32,
    pub food_tick_timer: i32,
    pub experience_level: i32,
    pub total_experience: i32,
    pub experience_progress: f32,
    pub skin_parts: u8,
    pub main_hand: HumanoidArm,
    pub absorption: f32,
}

impl Player {
    pub fn new(id: i32, profile: GameProfile, pos: Vec3, mode: GameType) -> Self {
        let uuid = profile.id;
        let mut abilities = Abilities::default();
        abilities.apply_game_mode(mode);
        Self {
            living: LivingEntity::new(id, uuid, pos),
            profile,
            abilities,
            inventory: PlayerInventory::new(),
            selected_slot: 0,
            food_level: 20,
            saturation: 5.0,
            exhaustion: 0.0,
            food_tick_timer: 0,
            experience_level: 0,
            total_experience: 0,
            experience_progress: 0.0,
            skin_parts: 0,
            main_hand: HumanoidArm::Right,
            absorption: 0.0,
        }
    }

    pub fn set_selected_slot(&mut self, slot: i16) {
        let clamped = slot.clamp(0, 8);
        self.selected_slot = clamped;
        self.inventory.selected = clamped;
    }

    pub fn held_item(&self) -> &ItemStack {
        self.inventory.get_selected()
    }

    pub fn tick_player(&mut self) -> (Vec<i32>, bool, bool) {
        if !self.living.effects.is_empty()
            || !self.inventory.get_selected().is_empty()
            || self.inventory.armor.iter().any(|s| !s.is_empty())
            || self
                .living
                .attributes
                .instances
                .values()
                .any(|a| a.dirty || !a.modifiers.is_empty())
        {
            self.living.recompute_attributes(&self.inventory);
        }
        self.absorption = self.living.absorption;
        if !self.exhaustion.is_finite() {
            self.exhaustion = 0.0;
        }
        self.living.tick_living_sim()
    }

    /// Vanilla `FoodData#tick` hunger regeneration & starvation (`(sync_health, apply_starve_damage)`).
    pub fn tick_food(&mut self, natural_regen: bool, difficulty_id: u8) -> (bool, bool) {
        let mut sync = false;
        if !self.exhaustion.is_finite() {
            self.exhaustion = 0.0;
        }
        while self.exhaustion >= 4.0 {
            self.exhaustion -= 4.0;
            if self.saturation > 0.0 {
                self.saturation = (self.saturation - 1.0).max(0.0);
            } else if self.food_level > 0 {
                self.food_level = (self.food_level - 1).max(0);
            }
            sync = true;
        }

        let mut starve = false;
        if natural_regen
            && self.food_level >= 20
            && self.saturation > 0.0
            && self.living.health > 0.0
            && self.living.health < self.living.max_health
        {
            self.food_tick_timer += 1;
            if self.food_tick_timer >= 10 {
                let amt = self.saturation.min(6.0);
                self.living.health = (self.living.health + amt / 6.0).min(self.living.max_health);
                self.exhaustion += amt;
                self.food_tick_timer = 0;
                sync = true;
            }
        } else if natural_regen
            && self.food_level >= 18
            && self.living.health > 0.0
            && self.living.health < self.living.max_health
        {
            self.food_tick_timer += 1;
            if self.food_tick_timer >= 80 {
                self.living.health = (self.living.health + 1.0).min(self.living.max_health);
                self.exhaustion += 6.0;
                self.food_tick_timer = 0;
                sync = true;
            }
        } else if self.food_level <= 0 {
            self.food_tick_timer += 1;
            if self.food_tick_timer >= 80 {
                self.food_tick_timer = 0;
                // Easy (1): stop at 10.0 HP; Normal (2): stop at 1.0 HP; Hard (3): lethal
                if (self.living.health > 10.0)
                    || (difficulty_id >= 3)
                    || (self.living.health > 1.0 && difficulty_id >= 2)
                {
                    starve = true;
                }
            }
        } else {
            self.food_tick_timer = 0;
        }
        (sync, starve)
    }

    pub fn add_experience(&mut self, amount: i32) {
        if amount <= 0 {
            return;
        }
        self.total_experience = self.total_experience.saturating_add(amount);
        let needed = self.xp_needed_for_next_level().max(1);
        self.experience_progress += amount as f32 / needed as f32;
        while self.experience_progress >= 1.0 && self.experience_progress.is_finite() {
            let cur_needed = self.xp_needed_for_next_level().max(1);
            self.experience_progress = (self.experience_progress - 1.0) * cur_needed as f32;
            self.experience_level += 1;
            let next_needed = self.xp_needed_for_next_level().max(1);
            self.experience_progress /= next_needed as f32;
        }
    }

    pub fn xp_needed_for_next_level(&self) -> i32 {
        if self.experience_level >= 30 {
            112 + (self.experience_level - 30) * 9
        } else if self.experience_level >= 15 {
            37 + (self.experience_level - 15) * 5
        } else {
            7 + self.experience_level * 2
        }
    }

    pub fn eat_food(&mut self, nutrition: i32, saturation_mod: f32) {
        self.food_level = (self.food_level + nutrition).min(20);
        let gain = f32::from(nutrition as i16) * saturation_mod * 2.0;
        self.saturation = (self.saturation + gain).min(self.food_level as f32);
    }

    pub fn update_player_pose(&mut self) {
        // Pose selection (`docs/protocol/05` §2.12): CROUCHING (5) when shifting and not flying, else STANDING (0).
        self.living.entity.pose =
            if self.living.entity.is_shift_key_down() && !self.abilities.flying {
                5
            } else {
                0
            };
    }

    pub fn collect_non_default_data(&self) -> Vec<EntityDataEntry> {
        let mut out = Vec::new();
        self.living.append_non_default_data(&mut out);
        if self.main_hand != HumanoidArm::Right {
            out.push(EntityDataEntry {
                index: ad::DATA_PLAYER_MAIN_HAND.id,
                serializer: ad::DATA_PLAYER_MAIN_HAND.serializer,
                value: EntityDataValue::VarInt(self.main_hand as i32),
            });
        }
        if self.skin_parts != 0 {
            out.push(EntityDataEntry {
                index: ad::DATA_PLAYER_MODE_CUSTOMISATION.id,
                serializer: ad::DATA_PLAYER_MODE_CUSTOMISATION.serializer,
                value: EntityDataValue::Byte(self.skin_parts as i8),
            });
        }
        if self.absorption != 0.0 {
            out.push(EntityDataEntry {
                index: pd::DATA_PLAYER_ABSORPTION_ID.id,
                serializer: pd::DATA_PLAYER_ABSORPTION_ID.serializer,
                value: EntityDataValue::Float(self.absorption),
            });
        }
        out
    }
}
