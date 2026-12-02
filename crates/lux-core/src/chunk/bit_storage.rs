//! port: net.minecraft.util.SimpleBitStorage @26.3 h=1b523327
//!
//! Also `ZeroBitStorage` and the `BitStorage` interface (as an enum).
//! Out-of-range indices/values panic, matching vanilla's `Validate` exceptions.

/// Same check and message as commons-lang `Validate.inclusiveBetween`.
fn check(start: i64, end: i64, value: i64) {
    assert!(
        (start..=end).contains(&value),
        "The value {value} is not in the specified inclusive range of {start} to {end}"
    );
}

/// Packed array of `size` unsigned values, `bits` wide, never straddling a long.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SimpleBitStorage {
    data: Vec<i64>,
    bits: i32,
    mask: i64,
    size: i32,
    values_per_long: i32,
    divide_mul: u32,
    divide_add: u32,
    divide_shift: u32,
}

/// Multiply-shift constants for `index / values_per_long`.
/// deviation: computed instead of tabled; equal to vanilla's table for every row (1..=64).
fn magic(vpl: i32) -> (u32, u32, u32) {
    if vpl == 1 {
        (u32::MAX, u32::MAX, 0)
    } else if vpl & (vpl - 1) == 0 {
        (0x8000_0000, 0, vpl.trailing_zeros() - 1)
    } else {
        let m = u32::MAX / vpl as u32;
        (m, m, 0)
    }
}

impl SimpleBitStorage {
    // port: net.minecraft.util.SimpleBitStorage#SimpleBitStorage(int,int) h=508c49f1
    pub fn new(bits: i32, size: i32) -> SimpleBitStorage {
        Self::with_data(bits, size, None).expect("no data given")
    }

    /// `Err` is vanilla's `InitializationException` (wrong `data` length).
    // port: net.minecraft.util.SimpleBitStorage#SimpleBitStorage(int,int,long[]) h=c9e4d22e
    pub fn with_data(
        bits: i32,
        size: i32,
        data: Option<Vec<i64>>,
    ) -> Result<SimpleBitStorage, String> {
        if !(1..=32).contains(&bits) {
            return Err(format!(
                "Invalid storage bit width {bits} (expected 1..=32)"
            ));
        }
        // deviation: vanilla accepts a negative size when it rounds to a valid length.
        if size < 0 {
            return Err(format!("Negative storage size {size}"));
        }
        let values_per_long = 64 / bits;
        let (divide_mul, divide_add, divide_shift) = magic(values_per_long);
        let required = size.wrapping_add(values_per_long - 1) / values_per_long;
        let data = match data {
            Some(d) if i64::try_from(d.len()) != Ok(i64::from(required)) => {
                return Err(format!(
                    "Invalid length given for storage, got: {} but expected: {required}",
                    d.len()
                ));
            }
            Some(d) => d,
            // `new long[required]`: NegativeArraySizeException's message is the length.
            None => vec![0; usize::try_from(required).map_err(|_| required.to_string())?],
        };
        Ok(SimpleBitStorage {
            data,
            bits,
            mask: (1i64 << bits) - 1,
            size,
            values_per_long,
            divide_mul,
            divide_add,
            divide_shift,
        })
    }

    // port: net.minecraft.util.SimpleBitStorage#SimpleBitStorage(int,int,int[]) h=a194e9e4
    pub fn from_values(bits: i32, size: i32, values: &[i32]) -> SimpleBitStorage {
        let mut s = Self::new(bits, size);
        let mask = s.mask;
        let chunks = values[..size as usize].chunks(s.values_per_long as usize);
        for (cell, chunk) in s.data.iter_mut().zip(chunks) {
            *cell = chunk
                .iter()
                .rev()
                .fold(0, |p, &v| (p << bits) | (i64::from(v) & mask));
        }
        s
    }

    // port: net.minecraft.util.SimpleBitStorage#cellIndex h=db40a400
    fn cell_index(&self, index: i32) -> usize {
        let mul = u64::from(self.divide_mul);
        let add = u64::from(self.divide_add);
        ((index as u64 * mul + add) >> 32 >> self.divide_shift) as usize
    }

    /// Validated (cell, bit offset) of `index`.
    fn locate(&self, index: i32) -> (usize, i32) {
        check(0, i64::from(self.size) - 1, i64::from(index));
        let cell = self.cell_index(index);
        (
            cell,
            (index - cell as i32 * self.values_per_long) * self.bits,
        )
    }

    // port: net.minecraft.util.SimpleBitStorage#getAndSet h=be565770
    pub fn get_and_set(&mut self, index: i32, value: i32) -> i32 {
        let (cell, bit) = self.locate(index);
        check(0, self.mask, i64::from(value));
        let old = self.data[cell];
        self.data[cell] = (old & !(self.mask << bit)) | ((i64::from(value) & self.mask) << bit);
        ((old >> bit) & self.mask) as i32
    }

    // port: net.minecraft.util.SimpleBitStorage#set h=f3de9630
    pub fn set(&mut self, index: i32, value: i32) {
        self.get_and_set(index, value);
    }

    // port: net.minecraft.util.SimpleBitStorage#fill h=9f09e8f8
    pub fn fill(&mut self, value: i32) {
        check(0, self.mask, i64::from(value));
        let mut cell = i64::from(value) & self.mask;
        let mut offset = self.bits;
        while offset < 64 {
            cell |= cell << offset;
            offset <<= 1;
        }
        self.data.fill(cell);
    }

    // port: net.minecraft.util.SimpleBitStorage#get h=f4ac13ca
    pub fn get(&self, index: i32) -> i32 {
        let (cell, bit) = self.locate(index);
        ((self.data[cell] >> bit) & self.mask) as i32
    }

    // port: net.minecraft.util.SimpleBitStorage#getRaw h=f9838115
    pub fn raw(&self) -> &[i64] {
        &self.data
    }

    // port: net.minecraft.util.SimpleBitStorage#getSize h=e3d2f6ed
    pub fn size(&self) -> i32 {
        self.size
    }

    // port: net.minecraft.util.SimpleBitStorage#getBits h=6191fdb8
    pub fn bits(&self) -> i32 {
        self.bits
    }

    // port: net.minecraft.util.SimpleBitStorage#getAll h=2ebe207f
    pub fn get_all(&self, mut output: impl FnMut(i32)) {
        let mut count = 0;
        for &cell in &self.data {
            let mut cell = cell;
            for _ in 0..self.values_per_long {
                output((cell & self.mask) as i32);
                cell >>= self.bits;
                count += 1;
                if count >= self.size {
                    return;
                }
            }
        }
    }

    // port: net.minecraft.util.SimpleBitStorage#unpack h=96618672
    pub fn unpack(&self, output: &mut [i32]) {
        let mut i = 0;
        self.get_all(|v| {
            output[i] = v;
            i += 1;
        });
    }
}

/// Storage for a palette of one entry: every value is 0, nothing is stored.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ZeroBitStorage {
    size: i32,
}

impl ZeroBitStorage {
    // port: net.minecraft.util.ZeroBitStorage#ZeroBitStorage(int) h=36227a34
    pub fn new(size: i32) -> ZeroBitStorage {
        ZeroBitStorage { size }
    }

    // port: net.minecraft.util.ZeroBitStorage#getAndSet h=aa3f254e
    pub fn get_and_set(&mut self, index: i32, value: i32) -> i32 {
        check(0, i64::from(self.size) - 1, i64::from(index));
        check(0, 0, i64::from(value));
        0
    }

    // port: net.minecraft.util.ZeroBitStorage#fill h=d03ef8a0
    pub fn fill(&mut self, value: i32) {
        check(0, 0, i64::from(value));
    }

    // port: net.minecraft.util.ZeroBitStorage#get h=e2c9e1f0
    pub fn get(&self, index: i32) -> i32 {
        check(0, i64::from(self.size) - 1, i64::from(index));
        0
    }
}

/// `BitStorage` interface; `copy()` is `Clone`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum BitStorage {
    Simple(SimpleBitStorage),
    Zero(ZeroBitStorage),
}

impl BitStorage {
    pub fn get_and_set(&mut self, index: i32, value: i32) -> i32 {
        match self {
            BitStorage::Simple(s) => s.get_and_set(index, value),
            BitStorage::Zero(z) => z.get_and_set(index, value),
        }
    }

    pub fn set(&mut self, index: i32, value: i32) {
        self.get_and_set(index, value);
    }

    pub fn fill(&mut self, value: i32) {
        match self {
            BitStorage::Simple(s) => s.fill(value),
            BitStorage::Zero(z) => z.fill(value),
        }
    }

    pub fn get(&self, index: i32) -> i32 {
        match self {
            BitStorage::Simple(s) => s.get(index),
            BitStorage::Zero(z) => z.get(index),
        }
    }

    pub fn raw(&self) -> &[i64] {
        match self {
            BitStorage::Simple(s) => s.raw(),
            BitStorage::Zero(_) => &[],
        }
    }

    /// Mutable longs for in-place network reads (vanilla mutates `getRaw()`).
    pub(crate) fn raw_mut(&mut self) -> &mut [i64] {
        match self {
            BitStorage::Simple(s) => &mut s.data,
            BitStorage::Zero(_) => &mut [],
        }
    }

    pub fn size(&self) -> i32 {
        match self {
            BitStorage::Simple(s) => s.size,
            BitStorage::Zero(z) => z.size,
        }
    }

    pub fn bits(&self) -> i32 {
        match self {
            BitStorage::Simple(s) => s.bits,
            BitStorage::Zero(_) => 0,
        }
    }

    pub fn get_all(&self, mut output: impl FnMut(i32)) {
        match self {
            BitStorage::Simple(s) => s.get_all(output),
            BitStorage::Zero(z) => (0..z.size).for_each(|_| output(0)),
        }
    }
}
