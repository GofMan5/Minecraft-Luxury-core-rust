//! port: net.minecraft.server.bossevents.CustomBossEvents @26.3

use std::sync::RwLock;

use indexmap::{IndexMap, IndexSet};
use lux_core::Identifier;
use lux_core::chat::Component;
use lux_protocol::packets::play::{BossBarColor, BossBarOperation, BossBarOverlay, BossEvent};
use sha2::{Digest, Sha256};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct CustomBossBar {
    pub id: Identifier,
    pub uuid: Uuid,
    pub name: Component,
    pub value: i32,
    pub max: i32,
    pub color: BossBarColor,
    pub overlay: BossBarOverlay,
    pub visible: bool,
    pub darken_screen: bool,
    pub play_music: bool,
    pub create_world_fog: bool,
    pub players: IndexSet<Uuid>,
}

impl CustomBossBar {
    pub fn new(id: Identifier, name: Component) -> Self {
        let digest = Sha256::digest(id.to_string().as_bytes());
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&digest[..16]);
        let uuid = Uuid::from_bytes(bytes);
        Self {
            id,
            uuid,
            name,
            value: 0,
            max: 100,
            color: BossBarColor::White,
            overlay: BossBarOverlay::Progress,
            visible: true,
            darken_screen: false,
            play_music: false,
            create_world_fog: false,
            players: IndexSet::new(),
        }
    }

    pub fn progress(&self) -> f32 {
        if self.max <= 0 {
            0.0
        } else {
            (self.value as f32 / self.max as f32).clamp(0.0, 1.0)
        }
    }

    pub fn flags(&self) -> u8 {
        u8::from(self.darken_screen)
            | (u8::from(self.play_music) << 1)
            | (u8::from(self.create_world_fog) << 2)
    }

    pub fn add_packet(&self) -> BossEvent {
        BossEvent {
            id: self.uuid,
            operation: BossBarOperation::Add {
                name: self.name.clone(),
                progress: self.progress(),
                color: self.color,
                overlay: self.overlay,
                flags: self.flags(),
            },
        }
    }

    pub fn remove_packet(&self) -> BossEvent {
        BossEvent {
            id: self.uuid,
            operation: BossBarOperation::Remove,
        }
    }
}

#[derive(Debug, Default)]
pub struct BossBarManager {
    pub bars: IndexMap<String, CustomBossBar>,
}

impl BossBarManager {
    pub fn add(&mut self, id: Identifier, name: Component) -> Result<&CustomBossBar, String> {
        let key = id.to_string();
        if self.bars.contains_key(&key) {
            return Err(format!("Bossbar '{key}' already exists"));
        }
        self.bars.insert(key.clone(), CustomBossBar::new(id, name));
        Ok(&self.bars[&key])
    }

    pub fn remove(&mut self, id: &str) -> Result<CustomBossBar, String> {
        self.bars
            .shift_remove(id)
            .ok_or_else(|| format!("Unknown bossbar '{id}'"))
    }

    pub fn get(&self, id: &str) -> Option<&CustomBossBar> {
        self.bars.get(id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut CustomBossBar> {
        self.bars.get_mut(id)
    }
}

#[derive(Debug, Default)]
pub struct SharedBossBars {
    pub inner: RwLock<BossBarManager>,
}
