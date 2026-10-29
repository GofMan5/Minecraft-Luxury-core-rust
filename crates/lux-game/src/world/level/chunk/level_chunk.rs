//! port: net.minecraft.world.level.chunk.LevelChunk @26.3

use lux_protocol::packets::play::LevelChunkWithLight;

/// A loaded chunk column (M1: generated flat, never saved).
#[derive(Debug, Default)]
pub struct LevelChunk {
    pub x: i32,
    pub z: i32,
}

impl LevelChunk {
    /// `ClientboundLevelChunkWithLightPacket#<init>` (with M1 flat light, ARCHITECTURE §10.2).
    pub fn to_packet(&self) -> LevelChunkWithLight {
        crate::todo_port!("ClientboundLevelChunkWithLightPacket#<init>")
    }
}
