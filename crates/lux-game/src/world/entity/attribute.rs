//! port: net.minecraft.world.entity.ai.attributes.AttributeMap @26.3
//!
//! Attribute instances, modifiers (`AddValue`, `AddMultipliedBase`, `AddMultipliedTotal`),
//! effect/equipment syncing, and wire `AttributeSnapshot` building.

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
    pub name: String,
    pub base_value: f64,
    pub modifiers: IndexMap<String, AttributeModifier>,
    pub dirty: bool,
}

impl AttributeInstance {
    pub fn new(name: &str, base_value: f64) -> Self {
        Self {
            id: ATTRIBUTE.id(name).unwrap_or(0),
            name: name.to_string(),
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
    pub instances: IndexMap<String, AttributeInstance>,
}

impl Default for AttributeMap {
    fn default() -> Self {
        Self::new_player_defaults()
    }
}

impl AttributeMap {
    pub fn new_player_defaults() -> Self {
        let mut instances = IndexMap::new();
        for (name, base) in [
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
        ] {
            instances.insert(name.to_string(), AttributeInstance::new(name, base));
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
        let key = Self::normalize_attr(raw);
        self.instances.get(&key)
    }

    pub fn get_or_insert(&mut self, raw: &str) -> &mut AttributeInstance {
        let key = Self::normalize_attr(raw);
        self.instances
            .entry(key.clone())
            .or_insert_with(|| AttributeInstance::new(&key, 0.0))
    }

    pub fn get_value(&self, raw: &str) -> f64 {
        self.get(raw).map_or(0.0, AttributeInstance::value)
    }

    pub fn set_base(&mut self, raw: &str, base: f64) {
        let inst = self.get_or_insert(raw);
        if (inst.base_value - base).abs() > 1.0e-12 {
            inst.base_value = base;
            inst.dirty = true;
        }
    }

    /// Synchronizes transient modifiers from active `effects` and equipped `inv`, returning `true`
    /// if any attribute value changed.
    pub fn sync_equipment_and_effects(
        &mut self,
        effects: &[MobEffectInstance],
        inv: &PlayerInventory,
    ) -> bool {
        for inst in self.instances.values_mut() {
            inst.remove_by_prefix("minecraft:lux_");
        }

        // Armor defense + toughness
        let total_armor: i32 = inv.armor.iter().map(armor_defense).sum();
        if total_armor > 0 {
            self.get_or_insert("minecraft:armor")
                .add_or_replace_modifier(AttributeModifier {
                    id: Identifier::vanilla("lux_armor_equip"),
                    amount: f64::from(total_armor),
                    operation: AttributeOperation::AddValue,
                });
        }
        let toughness = armor_toughness_total(&inv.armor);
        if toughness > 0.0 {
            self.get_or_insert("minecraft:armor_toughness")
                .add_or_replace_modifier(AttributeModifier {
                    id: Identifier::vanilla("lux_toughness_equip"),
                    amount: f64::from(toughness),
                    operation: AttributeOperation::AddValue,
                });
        }

        // Weapon bonus (`attack_damage` base is 1.0)
        let dmg = f64::from(attack_damage(inv.get_selected()));
        if dmg > 1.0 {
            self.get_or_insert("minecraft:attack_damage")
                .add_or_replace_modifier(AttributeModifier {
                    id: Identifier::vanilla("lux_weapon_damage"),
                    amount: dmg - 1.0,
                    operation: AttributeOperation::AddValue,
                });
        }

        // Active MobEffect modifiers
        for eff in effects {
            let level = f64::from(eff.amplifier + 1);
            match eff.bare_name() {
                "speed" => {
                    self.get_or_insert("minecraft:movement_speed")
                        .add_or_replace_modifier(AttributeModifier {
                            id: Identifier::vanilla("lux_effect_speed"),
                            amount: 0.20 * level,
                            operation: AttributeOperation::AddMultipliedTotal,
                        });
                }
                "slowness" => {
                    self.get_or_insert("minecraft:movement_speed")
                        .add_or_replace_modifier(AttributeModifier {
                            id: Identifier::vanilla("lux_effect_slowness"),
                            amount: -0.15 * level,
                            operation: AttributeOperation::AddMultipliedTotal,
                        });
                }
                "strength" => {
                    self.get_or_insert("minecraft:attack_damage")
                        .add_or_replace_modifier(AttributeModifier {
                            id: Identifier::vanilla("lux_effect_strength"),
                            amount: 3.0 * level,
                            operation: AttributeOperation::AddValue,
                        });
                }
                "weakness" => {
                    self.get_or_insert("minecraft:attack_damage")
                        .add_or_replace_modifier(AttributeModifier {
                            id: Identifier::vanilla("lux_effect_weakness"),
                            amount: -4.0 * level,
                            operation: AttributeOperation::AddValue,
                        });
                }
                "health_boost" => {
                    self.get_or_insert("minecraft:max_health")
                        .add_or_replace_modifier(AttributeModifier {
                            id: Identifier::vanilla("lux_effect_health_boost"),
                            amount: 4.0 * level,
                            operation: AttributeOperation::AddValue,
                        });
                }
                "slow_falling" => {
                    self.get_or_insert("minecraft:gravity")
                        .add_or_replace_modifier(AttributeModifier {
                            id: Identifier::vanilla("lux_effect_slow_falling"),
                            amount: -0.07,
                            operation: AttributeOperation::AddValue,
                        });
                }
                _ => {}
            }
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

fn armor_toughness_total(armor: &[lux_core::ItemStack; 4]) -> f32 {
    let mut sum = 0.0f32;
    for st in armor {
        if st.is_empty() {
            continue;
        }
        let s = st.id.to_string();
        let bare = s.strip_prefix("minecraft:").unwrap_or(&s);
        if bare.starts_with("diamond_") {
            sum += 2.0;
        } else if bare.starts_with("netherite_") {
            sum += 3.0;
        }
    }
    sum
}
