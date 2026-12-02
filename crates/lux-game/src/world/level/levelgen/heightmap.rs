//! port: net.minecraft.world.level.levelgen.Heightmap @26.3

use lux_core::chunk::SimpleBitStorage;
use lux_jcompat::mth;
use lux_protocol::types::{HeightmapType, LongArray};

/// Per-column heightmap (16x16 = 256 columns, packed with `SimpleBitStorage`).
#[derive(Debug, Clone)]
pub struct Heightmap {
    pub kind: HeightmapType,
    min_y: i32,
    data: SimpleBitStorage,
}

impl Heightmap {
    pub fn new(kind: HeightmapType, min_y: i32, height: i32) -> Self {
        let bits = mth::ceillog2(height + 1).max(1);
        Self {
            kind,
            min_y,
            data: SimpleBitStorage::new(bits, 256),
        }
    }

    #[inline]
    fn index(x: usize, z: usize) -> i32 {
        (x + z * 16) as i32
    }

    pub fn set_height(&mut self, x: usize, z: usize, first_available_y: i32) {
        let stored = (first_available_y - self.min_y).max(0);
        self.data.set(Self::index(x, z), stored);
    }

    pub fn get_first_available(&self, x: usize, z: usize) -> i32 {
        self.data.get(Self::index(x, z)) + self.min_y
    }

    /// Updates heightmap when setting block at `(x, y, z)` (`blocks` = blocks heightmap).
    /// Returns `true` when the highest blocking block was cleared and a column downward rescan is needed.
    pub fn update(&mut self, x: usize, y: i32, z: usize, blocks: bool) -> bool {
        let current = self.get_first_available(x, z);
        if blocks {
            if y + 1 > current {
                self.set_height(x, z, y + 1);
            }
            false
        } else {
            y + 1 >= current
        }
    }

    pub fn to_long_array(&self) -> LongArray {
        LongArray(self.data.raw().to_vec())
    }
}
