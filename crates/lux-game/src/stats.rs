//! port: net.minecraft.stats.StatsCounter @26.3
//!
//! Per-player statistics counter (`mined`, `crafted`, `used`, `broken`, `picked_up`, `dropped`,
//! `killed`, `killed_by`, `custom`) with `Clientbound::AwardStats` dirty-delta serialization.

use indexmap::IndexMap;
use lux_data::builtin_registries::{BLOCK, CUSTOM_STAT, ENTITY_TYPE, ITEM, STAT_TYPE};
use lux_protocol::packets::play::{AwardStats, StatValue};

#[derive(Debug, Clone, Default)]
pub struct StatsCounter {
    /// `(stat_type_id, value_id) -> count`
    pub values: IndexMap<(i32, i32), i32>,
    dirty: Vec<(i32, i32)>,
}

impl StatsCounter {
    pub fn increment(&mut self, stat_type_name: &str, value_id: i32, delta: i32) {
        if delta <= 0 {
            return;
        }
        let Some(tid) = STAT_TYPE.id(stat_type_name) else {
            return;
        };
        let key = (tid, value_id);
        let entry = self.values.entry(key).or_insert(0);
        *entry = entry.saturating_add(delta);
        if !self.dirty.contains(&key) {
            self.dirty.push(key);
        }
    }

    pub fn increment_custom(&mut self, custom_name: &str, delta: i32) {
        if let Some(id) = CUSTOM_STAT.id(custom_name) {
            self.increment("minecraft:custom", id, delta);
        }
    }

    pub fn increment_mined(&mut self, block_name: &str, delta: i32) {
        if let Some(id) = BLOCK.id(block_name) {
            self.increment("minecraft:mined", id, delta);
        }
    }

    pub fn increment_crafted(&mut self, item_name: &str, delta: i32) {
        if let Some(id) = ITEM.id(item_name) {
            self.increment("minecraft:crafted", id, delta);
        }
    }

    pub fn increment_used(&mut self, item_name: &str, delta: i32) {
        if let Some(id) = ITEM.id(item_name) {
            self.increment("minecraft:used", id, delta);
        }
    }

    pub fn increment_picked_up(&mut self, item_name: &str, delta: i32) {
        if let Some(id) = ITEM.id(item_name) {
            self.increment("minecraft:picked_up", id, delta);
        }
    }

    pub fn increment_killed(&mut self, entity_name: &str, delta: i32) {
        if let Some(id) = ENTITY_TYPE.id(entity_name) {
            self.increment("minecraft:killed", id, delta);
        }
    }

    pub fn get(&self, stat_type_name: &str, value_id: i32) -> i32 {
        let Some(tid) = STAT_TYPE.id(stat_type_name) else {
            return 0;
        };
        self.values.get(&(tid, value_id)).copied().unwrap_or(0)
    }

    pub fn full_packet(&self) -> AwardStats {
        AwardStats {
            stats: self
                .values
                .iter()
                .map(|(&(stat_type, value_id), &count)| StatValue {
                    stat_type,
                    value_id,
                    count,
                })
                .collect(),
        }
    }

    pub fn drain_dirty_packet(&mut self) -> Option<AwardStats> {
        if self.dirty.is_empty() {
            return None;
        }
        let keys = std::mem::take(&mut self.dirty);
        let stats = keys
            .into_iter()
            .filter_map(|k| {
                self.values.get(&k).map(|&count| StatValue {
                    stat_type: k.0,
                    value_id: k.1,
                    count,
                })
            })
            .collect();
        Some(AwardStats { stats })
    }
}
