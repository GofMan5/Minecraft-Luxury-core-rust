//! port: net.minecraft.world.level.chunk.DataLayer @26.3

use bytes::Bytes;

/// 4-bit-per-block light nibble array for one 16x16x16 section (`2048` bytes when materialized).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataLayer {
    data: Option<Vec<u8>>,
    default_value: u8,
}

impl Default for DataLayer {
    fn default() -> Self {
        Self::new(0)
    }
}

impl DataLayer {
    pub const SIZE: usize = 2048;

    pub fn new(default_value: u8) -> Self {
        Self {
            data: None,
            default_value: default_value & 0x0F,
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != Self::SIZE {
            return None;
        }
        Some(Self {
            data: Some(bytes.to_vec()),
            default_value: 0,
        })
    }

    #[inline]
    fn index(x: usize, y: usize, z: usize) -> usize {
        (y << 8) | (z << 4) | x
    }

    #[inline]
    pub fn get(&self, x: usize, y: usize, z: usize) -> u8 {
        let idx = Self::index(x, y, z);
        match &self.data {
            None => self.default_value,
            Some(buf) => {
                let b = buf[idx >> 1];
                let nibble = idx & 1;
                (b >> (4 * nibble)) & 0x0F
            }
        }
    }

    #[inline]
    pub fn set(&mut self, x: usize, y: usize, z: usize, value: u8) {
        let v = value & 0x0F;
        if self.data.is_none() && v == self.default_value {
            return;
        }
        let buf = self.ensure_data();
        let idx = Self::index(x, y, z);
        let pos = idx >> 1;
        let nibble = idx & 1;
        let mask = !(0x0F << (4 * nibble));
        buf[pos] = (buf[pos] & mask) | (v << (4 * nibble));
    }

    pub fn fill(&mut self, value: u8) {
        self.default_value = value & 0x0F;
        self.data = None;
    }

    pub fn is_empty(&self) -> bool {
        match &self.data {
            None => self.default_value == 0,
            Some(buf) => buf.iter().all(|&b| b == 0),
        }
    }

    pub fn ensure_data(&mut self) -> &mut Vec<u8> {
        if self.data.is_none() {
            let fill = self.default_value | (self.default_value << 4);
            self.data = Some(vec![fill; Self::SIZE]);
        }
        self.data.as_mut().expect("data initialized")
    }

    pub fn to_bytes(&self) -> Bytes {
        match &self.data {
            None => {
                let fill = self.default_value | (self.default_value << 4);
                Bytes::from(vec![fill; Self::SIZE])
            }
            Some(buf) => Bytes::copy_from_slice(buf),
        }
    }
}
