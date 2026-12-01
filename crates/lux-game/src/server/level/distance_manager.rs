//! port: net.minecraft.server.level.DistanceManager @26.3

use lux_core::ChunkPos;
use lux_jcompat::LongOpenHashMap;

/// Reference-counted chunk ticket tracker (`spawn` + player view tickets) determining which chunks
/// must remain loaded vs eligible for save & unload.
#[derive(Debug, Default)]
pub struct DistanceManager {
    tickets: LongOpenHashMap<u32>,
}

impl DistanceManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_ticket(&mut self, pos: ChunkPos) {
        let key = pos.as_long();
        let count = self.tickets.get(&key).copied().unwrap_or(0);
        self.tickets.insert(key, count.saturating_add(1));
    }

    pub fn remove_ticket(&mut self, pos: ChunkPos) -> u32 {
        let key = pos.as_long();
        let count = self.tickets.get(&key).copied().unwrap_or(0);
        if count <= 1 {
            self.tickets.remove(&key);
            0
        } else {
            let next = count - 1;
            self.tickets.insert(key, next);
            next
        }
    }

    pub fn add_spawn_tickets(&mut self, center: ChunkPos, radius: i32) {
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                self.add_ticket(ChunkPos::new(center.x + dx, center.z + dz));
            }
        }
    }

    pub fn has_ticket(&self, pos: ChunkPos) -> bool {
        self.tickets.contains_key(&pos.as_long())
    }

    pub fn ticket_count(&self, pos: ChunkPos) -> u32 {
        self.tickets.get(&pos.as_long()).copied().unwrap_or(0)
    }

    pub fn total_ticketed_chunks(&self) -> usize {
        self.tickets.len()
    }
}
