use crate::NbtError;

/// Estimated-heap byte quota and nesting-depth limit applied while reading.
// port: net.minecraft.nbt.NbtAccounter h=fe925e3c
#[derive(Debug, Clone)]
pub struct NbtAccounter {
    quota: u64,
    used: u64,
    depth: u32,
    max_depth: u32,
}

impl NbtAccounter {
    pub const DEFAULT_QUOTA: u64 = 2_097_152;
    pub const UNCOMPRESSED_QUOTA: u64 = 104_857_600;
    pub const MAX_STACK_DEPTH: u32 = 512;

    pub fn new(quota: u64, max_depth: u32) -> Self {
        // Java `long` quota: clamp so `used + size` below never overflows u64.
        Self {
            quota: quota.min(i64::MAX as u64),
            used: 0,
            depth: 0,
            max_depth,
        }
    }

    pub fn create(quota: u64) -> Self {
        Self::new(quota, Self::MAX_STACK_DEPTH)
    }

    pub fn default_quota() -> Self {
        Self::create(Self::DEFAULT_QUOTA)
    }

    pub fn uncompressed_quota() -> Self {
        Self::create(Self::UNCOMPRESSED_QUOTA)
    }

    pub fn unlimited_heap() -> Self {
        Self::create(i64::MAX as u64)
    }

    /// `accountBytes(bytesPerEntry, count)`: Java `long` product, so a negative count errors.
    pub fn account_bytes_n(&mut self, per_entry: i64, count: i32) -> Result<(), NbtError> {
        self.account_bytes(per_entry * i64::from(count))
    }

    // port: net.minecraft.nbt.NbtAccounter#accountBytes(long) h=f39823b2
    pub fn account_bytes(&mut self, size: i64) -> Result<(), NbtError> {
        let Ok(size) = u64::try_from(size) else {
            return Err(NbtError::NegativeSize(size));
        };
        // used <= quota <= i64::MAX and size <= i64::MAX: no u64 overflow.
        if self.used + size > self.quota {
            return Err(NbtError::TooBig {
                usage: self.used,
                size,
                quota: self.quota,
            });
        }
        self.used += size;
        Ok(())
    }

    pub fn push_depth(&mut self) -> Result<(), NbtError> {
        if self.depth >= self.max_depth {
            return Err(NbtError::TooDeep(self.max_depth));
        }
        self.depth += 1;
        Ok(())
    }

    /// Always paired with a successful `push_depth` (vanilla's `finally`), so vanilla's
    /// "pop at top-level" error is unreachable.
    pub fn pop_depth(&mut self) {
        debug_assert!(
            self.depth > 0,
            "NBT-Accounter tried to pop stack-depth at top-level"
        );
        self.depth = self.depth.saturating_sub(1);
    }

    pub fn usage(&self) -> u64 {
        self.used
    }

    pub fn depth(&self) -> u32 {
        self.depth
    }
}
