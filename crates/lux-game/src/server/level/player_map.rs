//! port: net.minecraft.server.level.PlayerMap @26.3

use lux_jcompat::IntOpenHashMap;

/// Tracks active player IDs inside a region / chunk map.
#[derive(Debug, Default)]
pub struct PlayerMap {
    players: IntOpenHashMap<bool>,
}

impl PlayerMap {
    pub fn add_player(&mut self, id: i32, skip: bool) {
        self.players.insert(id, skip);
    }

    pub fn remove_player(&mut self, id: i32) {
        self.players.remove(&id);
    }

    pub fn is_player_non_generating(&self, id: i32) -> bool {
        self.players.get(&id).copied().unwrap_or(false)
    }

    pub fn len(&self) -> usize {
        self.players.len()
    }

    pub fn is_empty(&self) -> bool {
        self.players.is_empty()
    }
}
