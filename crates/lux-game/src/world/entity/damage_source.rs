//! port: net.minecraft.world.damagesource.CombatRules @26.3
//! port: net.minecraft.world.damagesource.DamageSource @26.3
//!
//! Typed damage sources, armor + toughness + resistance mitigation, and invulnerability frames.

use lux_core::Vec3;

use crate::world::entity::mob_effect::MobEffectInstance;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DamageKind {
    Generic,
    PlayerAttack,
    MobAttack,
    Arrow,
    Thrown,
    Fall,
    Explosion,
    PlayerExplosion,
    GenericKill,
    Magic,
    Wither,
    OutOfWorld,
    InFire,
    Lava,
    Drown,
    Starve,
    Cramming,
}

impl DamageKind {
    pub fn from_name(raw: &str) -> Self {
        let bare = raw.strip_prefix("minecraft:").unwrap_or(raw);
        match bare {
            "player_attack" => Self::PlayerAttack,
            "mob_attack" => Self::MobAttack,
            "arrow" => Self::Arrow,
            "thrown" => Self::Thrown,
            "fall" => Self::Fall,
            "explosion" => Self::Explosion,
            "player_explosion" => Self::PlayerExplosion,
            "generic_kill" => Self::GenericKill,
            "magic" | "indirect_magic" => Self::Magic,
            "wither" => Self::Wither,
            "out_of_world" => Self::OutOfWorld,
            "in_fire" | "on_fire" => Self::InFire,
            "lava" => Self::Lava,
            "drown" => Self::Drown,
            "starve" => Self::Starve,
            "cramming" => Self::Cramming,
            _ => Self::Generic,
        }
    }

    pub fn id_name(self) -> &'static str {
        match self {
            Self::Generic => "minecraft:generic",
            Self::PlayerAttack => "minecraft:player_attack",
            Self::MobAttack => "minecraft:mob_attack",
            Self::Arrow => "minecraft:arrow",
            Self::Thrown => "minecraft:thrown",
            Self::Fall => "minecraft:fall",
            Self::Explosion => "minecraft:explosion",
            Self::PlayerExplosion => "minecraft:player_explosion",
            Self::GenericKill => "minecraft:generic_kill",
            Self::Magic => "minecraft:magic",
            Self::Wither => "minecraft:wither",
            Self::OutOfWorld => "minecraft:out_of_world",
            Self::InFire => "minecraft:in_fire",
            Self::Lava => "minecraft:lava",
            Self::Drown => "minecraft:drown",
            Self::Starve => "minecraft:starve",
            Self::Cramming => "minecraft:cramming",
        }
    }

    /// Fallback `minecraft:damage_type` ordinal in 26.3 pack data (resolved dynamically via `VanillaPack` when present).
    pub fn fallback_wire_id(self) -> i32 {
        match self {
            Self::Arrow => 0,
            Self::Cramming => 4,
            Self::Drown => 6,
            Self::Explosion => 8,
            Self::Fall => 10,
            Self::Generic => 15,
            Self::GenericKill => 16,
            Self::InFire => 18,
            Self::Lava => 21,
            Self::Magic => 22,
            Self::MobAttack => 24,
            Self::OutOfWorld => 29,
            Self::PlayerAttack => 31,
            Self::PlayerExplosion => 32,
            Self::Starve => 36,
            Self::Thrown => 40,
            Self::Wither => 44,
        }
    }

    pub fn bypasses_armor(self) -> bool {
        matches!(
            self,
            Self::Fall
                | Self::Drown
                | Self::Starve
                | Self::Wither
                | Self::Magic
                | Self::OutOfWorld
                | Self::GenericKill
        )
    }

    pub fn bypasses_invulnerability(self) -> bool {
        matches!(self, Self::OutOfWorld | Self::GenericKill)
    }

    pub fn is_fire(self) -> bool {
        matches!(self, Self::InFire | Self::Lava)
    }
}

#[derive(Debug, Clone)]
pub struct DamageSource {
    pub kind: DamageKind,
    pub causing_entity_id: Option<i32>,
    pub direct_entity_id: Option<i32>,
    pub source_pos: Option<Vec3>,
    pub attacker_name: Option<String>,
}

impl DamageSource {
    pub fn simple(kind: DamageKind) -> Self {
        Self {
            kind,
            causing_entity_id: None,
            direct_entity_id: None,
            source_pos: None,
            attacker_name: None,
        }
    }

    pub fn player_attack(entity_id: i32, attacker_name: String, pos: Vec3) -> Self {
        Self {
            kind: DamageKind::PlayerAttack,
            causing_entity_id: Some(entity_id),
            direct_entity_id: Some(entity_id),
            source_pos: Some(pos),
            attacker_name: Some(attacker_name),
        }
    }
}

/// Exact `CombatRules#getDamageAfterAbsorb`: armor defense + toughness scaling.
pub fn damage_after_armor(damage: f32, armor: f32, toughness: f32) -> f32 {
    if damage <= 0.0 || armor <= 0.0 {
        return damage.max(0.0);
    }
    let f = 2.0 + toughness / 4.0;
    let effective = (armor - damage / f).clamp(armor * 0.2, 20.0);
    damage * (1.0 - effective / 25.0)
}

/// Applies armor, Resistance, and Fire Resistance mitigation.
pub fn mitigate_damage(
    kind: DamageKind,
    amount: f32,
    armor: f32,
    toughness: f32,
    effects: &[MobEffectInstance],
) -> f32 {
    if amount <= 0.0 {
        return 0.0;
    }
    if kind.is_fire() && effects.iter().any(|e| e.bare_name() == "fire_resistance") {
        return 0.0;
    }
    let mut dmg = if kind.bypasses_armor() {
        amount
    } else {
        damage_after_armor(amount, armor, toughness)
    };
    if !kind.bypasses_invulnerability()
        && let Some(res) = effects.iter().find(|e| e.bare_name() == "resistance")
    {
        let level = (res.amplifier + 1).clamp(1, 5);
        let kept = (25 - level * 5).max(0) as f32 / 25.0;
        dmg = (dmg * kept).max(0.0);
    }
    dmg
}
