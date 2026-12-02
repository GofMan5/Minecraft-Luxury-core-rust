//! port: net.minecraft.world.level.gamerules.GameRules @26.3

use std::sync::RwLock;
use std::sync::atomic::{AtomicU64, Ordering};

use indexmap::IndexMap;
use lux_core::Identifier;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleValue {
    Bool(bool),
    Int { val: i32, min: i32, max: i32 },
}

impl RuleValue {
    pub fn as_wire_string(&self) -> String {
        match self {
            Self::Bool(b) => b.to_string(),
            Self::Int { val, .. } => val.to_string(),
        }
    }

    pub fn as_int(&self) -> i32 {
        match self {
            Self::Bool(b) => i32::from(*b),
            Self::Int { val, .. } => *val,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            Self::Int { .. } => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct GameRules {
    rules: IndexMap<String, RuleValue>,
}

impl Default for GameRules {
    fn default() -> Self {
        Self::new()
    }
}

impl GameRules {
    pub fn new() -> Self {
        let mut r = IndexMap::new();
        for (name, val) in [
            ("advance_time", true),
            ("advance_weather", true),
            ("allow_entering_nether_using_portals", true),
            ("block_drops", true),
            ("block_explosion_drop_decay", true),
            ("command_blocks_work", true),
            ("command_block_output", true),
            ("drowning_damage", true),
            ("elytra_movement_check", true),
            ("ender_pearls_vanish_on_death", true),
            ("entity_drops", true),
            ("fall_damage", true),
            ("fire_damage", true),
            ("forgive_dead_players", true),
            ("freeze_damage", true),
            ("global_sound_events", true),
            ("immediate_respawn", false),
            ("keep_inventory", false),
            ("lava_source_conversion", false),
            ("limited_crafting", false),
            ("locator_bar", true),
            ("log_admin_commands", true),
            ("mob_drops", true),
            ("mob_explosion_drop_decay", true),
            ("mob_griefing", true),
            ("natural_health_regeneration", true),
            ("player_movement_check", true),
            ("projectiles_can_break_blocks", true),
            ("pvp", true),
            ("raids", true),
            ("reduced_debug_info", false),
            ("send_command_feedback", true),
            ("show_advancement_messages", true),
            ("show_death_messages", true),
            ("spawner_blocks_work", true),
            ("spawn_mobs", true),
            ("spawn_monsters", true),
            ("spawn_patrols", true),
            ("spawn_phantoms", true),
            ("spawn_wandering_traders", true),
            ("spawn_wardens", true),
            ("spectators_generate_chunks", true),
            ("spread_vines", true),
            ("tnt_explodes", true),
            ("tnt_explosion_drop_decay", false),
            ("universal_anger", false),
            ("water_source_conversion", true),
        ] {
            r.insert(name.to_string(), RuleValue::Bool(val));
        }
        for (name, val, min, max) in [
            ("fire_spread_radius_around_player", 128, -1, i32::MAX),
            ("max_block_modifications", 32768, 1, i32::MAX),
            ("max_command_forks", 65536, 0, i32::MAX),
            ("max_command_sequence_length", 65536, 0, i32::MAX),
            ("max_entity_cramming", 24, 0, i32::MAX),
            ("max_minecart_speed", 8, 1, 1000),
            ("max_snow_accumulation_height", 1, 0, 8),
            ("players_nether_portal_creative_delay", 0, 0, i32::MAX),
            ("players_nether_portal_default_delay", 80, 0, i32::MAX),
            ("players_sleeping_percentage", 100, 0, i32::MAX),
            ("random_tick_speed", 3, 0, i32::MAX),
            ("respawn_radius", 10, 0, i32::MAX),
        ] {
            r.insert(name.to_string(), RuleValue::Int { val, min, max });
        }
        Self { rules: r }
    }

    pub fn normalize_key(raw: &str) -> &str {
        raw.strip_prefix("minecraft:").unwrap_or(raw)
    }

    pub fn get(&self, raw: &str) -> Option<RuleValue> {
        self.rules.get(Self::normalize_key(raw)).copied()
    }

    pub fn get_bool(&self, raw: &str) -> bool {
        self.get(raw).and_then(|v| v.as_bool()).unwrap_or(false)
    }

    pub fn get_int(&self, raw: &str) -> i32 {
        self.get(raw).map_or(0, |v| v.as_int())
    }

    pub fn set_from_str(&mut self, raw: &str, value_str: &str) -> Result<RuleValue, String> {
        let key = Self::normalize_key(raw);
        let Some(slot) = self.rules.get_mut(key) else {
            return Err(format!("Unknown game rule '{raw}'"));
        };
        match slot {
            RuleValue::Bool(b) => match value_str {
                "true" => {
                    *b = true;
                    Ok(*slot)
                }
                "false" => {
                    *b = false;
                    Ok(*slot)
                }
                _ => Err(format!("Invalid boolean '{value_str}'")),
            },
            RuleValue::Int { val, min, max } => {
                let parsed: i32 = value_str
                    .parse()
                    .map_err(|_| format!("Invalid integer '{value_str}'"))?;
                if parsed < *min || parsed > *max {
                    return Err(format!(
                        "Value {parsed} out of range [{min}, {max}] for rule '{key}'"
                    ));
                }
                *val = parsed;
                Ok(*slot)
            }
        }
    }

    pub fn wire_entries(&self) -> Vec<(Identifier, String)> {
        self.rules
            .iter()
            .map(|(k, v)| (Identifier::vanilla(k), v.as_wire_string()))
            .collect()
    }

    pub fn rule_names(&self) -> Vec<String> {
        self.rules.keys().cloned().collect()
    }
}

/// Concurrent wrapper shared across `RegionWorld`s and `CommandRuntime`.
#[derive(Debug)]
pub struct SharedGameRules {
    inner: RwLock<GameRules>,
    epoch: AtomicU64,
}

impl Default for SharedGameRules {
    fn default() -> Self {
        Self::new()
    }
}

impl SharedGameRules {
    pub fn new() -> Self {
        Self {
            inner: RwLock::new(GameRules::default()),
            epoch: AtomicU64::new(1),
        }
    }

    #[inline]
    pub fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }

    pub fn snapshot(&self) -> GameRules {
        self.inner.read().expect("gamerules lock").clone()
    }

    pub fn get(&self, key: &str) -> Option<RuleValue> {
        self.inner.read().expect("gamerules lock").get(key)
    }

    pub fn get_bool(&self, key: &str) -> bool {
        self.inner.read().expect("gamerules lock").get_bool(key)
    }

    pub fn get_int(&self, key: &str) -> i32 {
        self.inner.read().expect("gamerules lock").get_int(key)
    }

    pub fn set(&self, key: &str, value: &str) -> Result<RuleValue, String> {
        let res = self
            .inner
            .write()
            .expect("gamerules lock")
            .set_from_str(key, value);
        if res.is_ok() {
            self.epoch.fetch_add(1, Ordering::Release);
        }
        res
    }

    pub fn wire_entries(&self) -> Vec<(Identifier, String)> {
        self.inner.read().expect("gamerules lock").wire_entries()
    }

    pub fn rule_names(&self) -> Vec<String> {
        self.inner.read().expect("gamerules lock").rule_names()
    }
}
