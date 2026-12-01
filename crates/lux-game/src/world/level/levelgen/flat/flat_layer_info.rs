//! port: net.minecraft.world.level.levelgen.flat.FlatLayerInfo @26.3

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlatLayerInfo {
    pub block_state: u16,
    pub height: i32,
}

impl FlatLayerInfo {
    pub fn new(height: i32, block_state: u16) -> Self {
        Self {
            block_state,
            height,
        }
    }
}
