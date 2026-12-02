//! port: net.minecraft.world.level.chunk.DataLayer @26.3

use std::sync::OnceLock;

use bytes::Bytes;

/// 4-bit-per-block light nibble array for one 16x16x16 section (`2048` bytes when materialized).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataLayer {
    data: Option<Box<[u8; Self::SIZE]>>,
    default_value: u8,
}

static UNIFORM_BYTES: [OnceLock<Bytes>; 16] = [
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
];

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
        let arr: &[u8; Self::SIZE] = bytes.try_into().ok()?;
        let first = arr[0];
        if (first & 0x0F) == (first >> 4) && arr.iter().all(|&b| b == first) {
            return Some(Self::new(first & 0x0F));
        }
        Some(Self {
            data: Some(Box::new(*arr)),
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

    #[inline]
    pub fn uniform_nibble(&self) -> Option<u8> {
        if self.data.is_none() {
            Some(self.default_value)
        } else {
            None
        }
    }

    pub fn collapse_if_uniform(&mut self) {
        if let Some(buf) = &self.data {
            let first = buf[0];
            if (first & 0x0F) == (first >> 4) {
                let word = u64::from_ne_bytes([first; 8]);
                let (chunks, _) = buf.as_chunks::<8>();
                if chunks.iter().all(|c| u64::from_ne_bytes(*c) == word) {
                    self.default_value = first & 0x0F;
                    self.data = None;
                }
            }
        }
    }

    pub fn fill(&mut self, value: u8) {
        self.default_value = value & 0x0F;
        self.data = None;
    }

    pub fn is_empty(&self) -> bool {
        match &self.data {
            None => self.default_value == 0,
            Some(buf) => buf
                .as_chunks::<8>()
                .0
                .iter()
                .all(|c| u64::from_ne_bytes(*c) == 0),
        }
    }

    pub fn ensure_data(&mut self) -> &mut [u8; Self::SIZE] {
        if self.data.is_none() {
            let fill = self.default_value | (self.default_value << 4);
            self.data = Some(Box::new([fill; Self::SIZE]));
        }
        self.data.as_deref_mut().expect("data initialized")
    }

    pub fn to_bytes(&self) -> Bytes {
        match &self.data {
            None => {
                let dv = self.default_value & 0x0F;
                UNIFORM_BYTES[usize::from(dv)]
                    .get_or_init(|| {
                        let fill = dv | (dv << 4);
                        Bytes::from(vec![fill; Self::SIZE])
                    })
                    .clone()
            }
            Some(buf) => Bytes::copy_from_slice(&buf[..]),
        }
    }
}
