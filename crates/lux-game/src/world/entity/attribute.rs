//! port: net.minecraft.world.entity.ai.attributes.AttributeMap @26.3
//!
//! Attribute instances, modifiers (`AddValue`, `AddMultipliedBase`, `AddMultipliedTotal`),
//! effect/equipment syncing, and wire `AttributeSnapshot` building.

use std::borrow::Cow;

use indexmap::IndexMap;
use lux_core::Identifier;
use lux_data::builtin_registries::ATTRIBUTE;
use lux_protocol::packets::play::{AttributeModifier, AttributeOperation, AttributeSnapshot};

use crate::world::entity::mob_effect::MobEffectInstance;
use crate::world::inventory::player_inventory::PlayerInventory;
use crate::world::item::item_props::{armor_defense, attack_damage};

#[derive(Debug, Clone)]
pub struct AttributeInstance {
    pub id: i32,
    pub name: Cow<'static, str>,
    pub base_value: f64,
    pub modifiers: IndexMap<String, AttributeModifier>,
    pub dirty: bool,
}

impl AttributeInstance {
    pub fn new(name: &str, base_value: f64) -> Self {
        Self {
            id: ATTRIBUTE.id(name).unwrap_or(0),
            name: Cow::Owned(name.to_string()),
            base_value,
            modifiers: IndexMap::new(),
            dirty: false,
        }
    }

    pub fn new_static(name: &'static str, base_value: f64) -> Self {
        Self {
            id: ATTRIBUTE.id(name).unwrap_or(0),
            name: Cow::Borrowed(name),
            base_value,
            modifiers: IndexMap::new(),
            dirty: false,
        }
    }

    pub fn add_or_replace_modifier(&mut self, modifier: AttributeModifier) {
        let key = modifier.id.to_string();
        if self.modifiers.get(&key) != Some(&modifier) {
            self.modifiers.insert(key, modifier);
            self.dirty = true;
        }
    }

    pub fn remove_modifier(&mut self, id: &str) -> bool {
        if self.modifiers.shift_remove(id).is_some() {
            self.dirty = true;
            true
        } else {
            false
        }
    }

    pub fn remove_by_prefix(&mut self, prefix: &str) -> bool {
        let doomed: Vec<String> = self
            .modifiers
            .keys()
            .filter(|k| k.starts_with(prefix))
            .cloned()
            .collect();
        if doomed.is_empty() {
            return false;
        }
        for k in doomed {
            self.modifiers.shift_remove(&k);
        }
        self.dirty = true;
        true
    }

    /// Mojang `AttributeInstance#calculateValue`: `AddValue` -> `AddMultipliedBase` -> `AddMultipliedTotal`.
    pub fn value(&self) -> f64 {
        let mut base = self.base_value;
        for m in self.modifiers.values() {
            if m.operation == AttributeOperation::AddValue {
                base += m.amount;
            }
        }
        let mut total = base;
        for m in self.modifiers.values() {
            if m.operation == AttributeOperation::AddMultipliedBase {
                total += base * m.amount;
            }
        }
        for m in self.modifiers.values() {
            if m.operation == AttributeOperation::AddMultipliedTotal {
                total *= 1.0 + m.amount;
            }
        }
        total.max(0.0)
    }

    pub fn to_snapshot(&self) -> AttributeSnapshot {
        AttributeSnapshot {
            attribute: self.id,
            base: self.base_value,
            modifiers: self.modifiers.values().cloned().collect(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct AttributeMap {
    pub instances: IndexMap<Cow<'static, str>, AttributeInstance>,
}

impl Default for AttributeMap {
    fn default() -> Self {
        Self::new_player_defaults()
    }
}

impl AttributeMap {
    /// Lightweight empty map for mobs (falls back to static default base values on `get_value`,
    /// avoiding 15+ heap allocations per spawned mob).
    pub fn empty_mob() -> Self {
        Self {
            instances: IndexMap::new(),
        }
    }

    pub fn new_player_defaults() -> Self {
        let mut instances = IndexMap::with_capacity(PLAYER_DEFAULT_ATTRIBUTES.len());
        for (name, base) in PLAYER_DEFAULT_ATTRIBUTES {
            instances.insert(
                Cow::Borrowed(name),
                AttributeInstance::new_static(name, base),
            );
        }
        Self { instances }
    }

    pub fn normalize_attr(raw: &str) -> String {
        if raw.contains(':') {
            raw.to_string()
        } else {
            format!("minecraft:{raw}")
        }
    }

    pub fn get(&self, raw: &str) -> Option<&AttributeInstance> {
        if raw.contains(':') {
            self.instances.get(raw)
        } else if raw.len() <= 118 {
            let mut buf = [0u8; 128];
            let prefix = b"minecraft:";
            buf[..prefix.len()].copy_from_slice(prefix);
            buf[prefix.len()..prefix.len() + raw.len()].copy_from_slice(raw.as_bytes());
            std::str::from_utf8(&buf[..prefix.len() + raw.len()])
                .ok()
                .and_then(|k| self.instances.get(k))
        } else {
            let key = format!("minecraft:{raw}");
            self.instances.get(key.as_str())
        }
    }

    pub fn get_or_insert(&mut self, raw: &str) -> &mut AttributeInstance {
        if raw.contains(':') {
            if !self.instances.contains_key(raw) {
                let default_base = default_attr_base(raw);
                self.instances.insert(
                    Cow::Owned(raw.to_string()),
                    AttributeInstance::new(raw, default_base),
                );
            }
            self.instances.get_mut(raw).expect("inserted attribute")
        } else if raw.len() <= 118 {
            let mut buf = [0u8; 128];
            let prefix = b"minecraft:";
            buf[..prefix.len()].copy_from_slice(prefix);
            buf[prefix.len()..prefix.len() + raw.len()].copy_from_slice(raw.as_bytes());
            if let Ok(key) = std::str::from_utf8(&buf[..prefix.len() + raw.len()]) {
                if !self.instances.contains_key(key) {
                    let default_base = default_attr_base(key);
                    self.instances.insert(
                        Cow::Owned(key.to_string()),
                        AttributeInstance::new(key, default_base),
                    );
                }
                return self.instances.get_mut(key).expect("inserted attribute");
            }
            let key = format!("minecraft:{raw}");
            if !self.instances.contains_key(key.as_str()) {
                let default_base = default_attr_base(&key);
                let inst = AttributeInstance::new(&key, default_base);
                self.instances.insert(Cow::Owned(key.clone()), inst);
            }
            self.instances
                .get_mut(key.as_str())
                .expect("inserted attribute")
        } else {
            let key = format!("minecraft:{raw}");
            if !self.instances.contains_key(key.as_str()) {
                let default_base = default_attr_base(&key);
                let inst = AttributeInstance::new(&key, default_base);
                self.instances.insert(Cow::Owned(key.clone()), inst);
            }
            self.instances
                .get_mut(key.as_str())
                .expect("inserted attribute")
        }
    }

    pub fn get_value(&self, raw: &str) -> f64 {
        if let Some(inst) = self.get(raw) {
            inst.value()
        } else {
            default_attr_base(raw)
        }
    }

    pub fn set_base(&mut self, raw: &str, base: f64) {
        let inst = self.get_or_insert(raw);
        if (inst.base_value - base).abs() > 1.0e-12 {
            inst.base_value = base;
            inst.dirty = true;
        }
    }

    /// Synchronizes transient modifiers from active `effects` and equipped `inv`, returning `true`
    /// only if any attribute instance actually changed or became dirty.
    pub fn sync_equipment_and_effects(
        &mut self,
        effects: &[MobEffectInstance],
        inv: &PlayerInventory,
    ) -> bool {
        if effects.is_empty()
            && inv.get_selected().is_empty()
            && inv.armor.iter().all(lux_core::ItemStack::is_empty)
            && self
                .instances
                .values()
                .all(|inst| !inst.dirty && inst.modifiers.is_empty())
        {
            return false;
        }
        let mut desired: [Option<(&'static str, &'static str, f64, AttributeOperation)>; 9] =
            [None; 9];
        let mut desired_len = 0usize;
        let mut push_mod = |attr: &'static str,
                            mod_id: &'static str,
                            amount: f64,
                            operation: AttributeOperation| {
            if desired_len < desired.len() {
                desired[desired_len] = Some((attr, mod_id, amount, operation));
                desired_len += 1;
            }
        };

        // Armor defense + toughness
        let total_armor: i32 = inv.armor.iter().map(armor_defense).sum();
        if total_armor > 0 {
            push_mod(
                "minecraft:armor",
                "minecraft:lux_armor_equip",
                f64::from(total_armor),
                AttributeOperation::AddValue,
            );
        }
        let toughness = armor_toughness_total(&inv.armor);
        if toughness > 0.0 {
            push_mod(
                "minecraft:armor_toughness",
                "minecraft:lux_toughness_equip",
                f64::from(toughness),
                AttributeOperation::AddValue,
            );
        }

        // Weapon bonus (`attack_damage` base is 1.0)
        let dmg = f64::from(attack_damage(inv.get_selected()));
        if dmg > 1.0 {
            push_mod(
                "minecraft:attack_damage",
                "minecraft:lux_weapon_damage",
                dmg - 1.0,
                AttributeOperation::AddValue,
            );
        }

        // Active MobEffect modifiers
        for eff in effects {
            let level = f64::from(eff.amplifier + 1);
            match eff.bare_name() {
                "speed" => push_mod(
                    "minecraft:movement_speed",
                    "minecraft:lux_effect_speed",
                    0.20 * level,
                    AttributeOperation::AddMultipliedTotal,
                ),
                "slowness" => push_mod(
                    "minecraft:movement_speed",
                    "minecraft:lux_effect_slowness",
                    -0.15 * level,
                    AttributeOperation::AddMultipliedTotal,
                ),
                "strength" => push_mod(
                    "minecraft:attack_damage",
                    "minecraft:lux_effect_strength",
                    3.0 * level,
                    AttributeOperation::AddValue,
                ),
                "weakness" => push_mod(
                    "minecraft:attack_damage",
                    "minecraft:lux_effect_weakness",
                    -4.0 * level,
                    AttributeOperation::AddValue,
                ),
                "health_boost" => push_mod(
                    "minecraft:max_health",
                    "minecraft:lux_effect_health_boost",
                    4.0 * level,
                    AttributeOperation::AddValue,
                ),
                "slow_falling" => push_mod(
                    "minecraft:gravity",
                    "minecraft:lux_effect_slow_falling",
                    -0.07,
                    AttributeOperation::AddValue,
                ),
                _ => {}
            }
        }

        // Remove stale transient `minecraft:lux_*` modifiers not present in `desired` without
        // disturbing active unchanged modifiers (eliminates 20 Hz `UpdateAttributes` flooding).
        for (attr_name, inst) in &mut self.instances {
            let mut to_remove: Option<Vec<String>> = None;
            for key in inst.modifiers.keys() {
                if key.starts_with("minecraft:lux_") {
                    let keep = desired[..desired_len]
                        .iter()
                        .flatten()
                        .any(|&(a, m, _, _)| a == attr_name.as_ref() && m == key);
                    if !keep {
                        to_remove.get_or_insert_with(Vec::new).push(key.clone());
                    }
                }
            }
            if let Some(doomed) = to_remove {
                for key in doomed {
                    inst.modifiers.shift_remove(&key);
                }
                inst.dirty = true;
            }
        }

        for &(attr, mod_id, amount, operation) in desired[..desired_len].iter().flatten() {
            let bare = mod_id.strip_prefix("minecraft:").unwrap_or(mod_id);
            self.get_or_insert(attr)
                .add_or_replace_modifier(AttributeModifier {
                    id: Identifier::vanilla(bare),
                    amount,
                    operation,
                });
        }

        self.instances.values().any(|i| i.dirty)
    }

    pub fn take_dirty_snapshots(&mut self) -> Vec<AttributeSnapshot> {
        let mut out = Vec::new();
        for inst in self.instances.values_mut() {
            if inst.dirty {
                inst.dirty = false;
                out.push(inst.to_snapshot());
            }
        }
        out
    }

    pub fn all_snapshots(&self) -> Vec<AttributeSnapshot> {
        self.instances
            .values()
            .filter(|i| ATTRIBUTE.id(&i.name).is_some())
            .map(AttributeInstance::to_snapshot)
            .collect()
    }
}

const PLAYER_DEFAULT_ATTRIBUTES: [(&str, f64); 15] = [
    ("minecraft:max_health", 20.0),
    ("minecraft:movement_speed", 0.1),
    ("minecraft:attack_damage", 1.0),
    ("minecraft:attack_speed", 4.0),
    ("minecraft:armor", 0.0),
    ("minecraft:armor_toughness", 0.0),
    ("minecraft:gravity", 0.08),
    ("minecraft:step_height", 0.6),
    ("minecraft:safe_fall_distance", 3.0),
    ("minecraft:fall_damage_multiplier", 1.0),
    ("minecraft:knockback_resistance", 0.0),
    ("minecraft:explosion_knockback_resistance", 0.0),
    ("minecraft:block_interaction_range", 4.5),
    ("minecraft:entity_interaction_range", 3.0),
    ("minecraft:scale", 1.0),
];

#[inline]
fn default_attr_base(raw: &str) -> f64 {
    let bare = raw.strip_prefix("minecraft:").unwrap_or(raw);
    match bare {
        "max_health" => 20.0,
        "movement_speed" => 0.1,
        "attack_damage" | "fall_damage_multiplier" | "scale" => 1.0,
        "attack_speed" => 4.0,
        "gravity" => 0.08,
        "step_height" => 0.6,
        "safe_fall_distance" | "entity_interaction_range" => 3.0,
        "block_interaction_range" => 4.5,
        _ => 0.0,
    }
}

fn armor_toughness_total(armor: &[lux_core::ItemStack; 4]) -> f32 {
    let mut sum = 0.0f32;
    for st in armor {
        if st.is_empty() {
            continue;
        }
        let bare = st.id.path();
        if bare.starts_with("diamond_") {
            sum += 2.0;
        } else if bare.starts_with("netherite_") {
            sum += 3.0;
        }
    }
    sum
}
