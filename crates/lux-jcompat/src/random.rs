//! `net.minecraft.util.RandomSource` and the `world.level.levelgen` generators.
//! Java's `IllegalArgumentException` on a bad bound becomes a panic with the same message.

use std::sync::atomic::{AtomicI64, Ordering};

use crate::md5::md5;
use crate::mth;
use crate::string;

// port: net.minecraft.util.RandomSource
pub trait RandomSource: Send {
    fn fork(&mut self) -> Box<dyn RandomSource>;
    fn fork_positional(&mut self) -> PositionalRandomFactory;
    fn set_seed(&mut self, seed: i64);
    fn next_int(&mut self) -> i32;
    /// `nextInt(int bound)`.
    fn next_int_bounded(&mut self, bound: i32) -> i32;
    fn next_long(&mut self) -> i64;
    fn next_boolean(&mut self) -> bool;
    fn next_float(&mut self) -> f32;
    fn next_double(&mut self) -> f64;
    fn next_gaussian(&mut self) -> f64;

    // port: net.minecraft.util.RandomSource#nextIntBetweenInclusive
    fn next_int_between_inclusive(&mut self, min: i32, max_inclusive: i32) -> i32 {
        self.next_int_bounded(max_inclusive.wrapping_sub(min).wrapping_add(1))
            .wrapping_add(min)
    }

    // port: net.minecraft.util.RandomSource#triangle(double,double)
    fn triangle(&mut self, mean: f64, spread: f64) -> f64 {
        mean + spread * (self.next_double() - self.next_double())
    }

    // port: net.minecraft.util.RandomSource#triangle(float,float)
    fn triangle_f32(&mut self, mean: f32, spread: f32) -> f32 {
        mean + spread * (self.next_float() - self.next_float())
    }

    // port: net.minecraft.util.RandomSource#consumeCount
    fn consume_count(&mut self, rounds: i32) {
        for _ in 0..rounds {
            self.next_int();
        }
    }

    /// `nextInt(int origin, int bound)`.
    // port: net.minecraft.util.RandomSource#nextInt(int,int)
    fn next_int_range(&mut self, origin: i32, bound: i32) -> i32 {
        assert!(origin < bound, "bound - origin is non positive");
        origin.wrapping_add(self.next_int_bounded(bound.wrapping_sub(origin)))
    }
}

/// `RandomSource.create(seed)`.
// port: net.minecraft.util.RandomSource#create(long)
pub fn create(seed: i64) -> LegacyRandomSource {
    LegacyRandomSource::new(seed)
}

// port: net.minecraft.world.level.levelgen.RandomSupport
pub mod support {
    use super::*;

    pub const GOLDEN_RATIO_64: i64 = -7_046_029_254_386_353_131;
    pub const SILVER_RATIO_64: i64 = 7_640_891_576_956_012_809;

    static SEED_UNIQUIFIER: AtomicI64 = AtomicI64::new(8_682_522_807_148_012);

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Seed128bit {
        pub seed_lo: i64,
        pub seed_hi: i64,
    }

    impl Seed128bit {
        // port: net.minecraft.world.level.levelgen.RandomSupport$Seed128bit#xor
        pub fn xor(self, lo: i64, hi: i64) -> Self {
            Self {
                seed_lo: self.seed_lo ^ lo,
                seed_hi: self.seed_hi ^ hi,
            }
        }

        // port: net.minecraft.world.level.levelgen.RandomSupport$Seed128bit#mixed
        pub fn mixed(self) -> Self {
            Self {
                seed_lo: mix_stafford13(self.seed_lo),
                seed_hi: mix_stafford13(self.seed_hi),
            }
        }
    }

    // port: net.minecraft.world.level.levelgen.RandomSupport#mixStafford13
    pub fn mix_stafford13(z: i64) -> i64 {
        let mut z = z as u64;
        z = (z ^ z >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ z >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ z >> 31) as i64
    }

    // port: net.minecraft.world.level.levelgen.RandomSupport#upgradeSeedTo128bitUnmixed
    pub fn upgrade_seed_to_128bit_unmixed(seed: i64) -> Seed128bit {
        let lo = seed ^ SILVER_RATIO_64;
        Seed128bit {
            seed_lo: lo,
            seed_hi: lo.wrapping_add(GOLDEN_RATIO_64),
        }
    }

    // port: net.minecraft.world.level.levelgen.RandomSupport#upgradeSeedTo128bit
    pub fn upgrade_seed_to_128bit(seed: i64) -> Seed128bit {
        upgrade_seed_to_128bit_unmixed(seed).mixed()
    }

    // port: net.minecraft.world.level.levelgen.RandomSupport#seedFromHashOf
    pub fn seed_from_hash_of(input: &str) -> Seed128bit {
        let h = md5(input.as_bytes());
        Seed128bit {
            seed_lo: i64::from_be_bytes(h[0..8].try_into().unwrap()),
            seed_hi: i64::from_be_bytes(h[8..16].try_into().unwrap()),
        }
    }

    /// deviation: `System.nanoTime()` has no fixed origin in Java either; we use the wall
    /// clock in nanoseconds. Only the uniqueness matters.
    // port: net.minecraft.world.level.levelgen.RandomSupport#generateUniqueSeed
    pub fn generate_unique_seed() -> i64 {
        let prev = SEED_UNIQUIFIER
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |c| {
                Some(c.wrapping_mul(1_181_783_497_276_652_981))
            })
            .unwrap();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as i64);
        prev.wrapping_mul(1_181_783_497_276_652_981) ^ nanos
    }
}

use support::Seed128bit;

/// Polar-method gaussian state. The source is passed in instead of stored.
// port: net.minecraft.world.level.levelgen.MarsagliaPolarGaussian
#[derive(Clone, Debug, Default)]
pub struct MarsagliaPolarGaussian {
    next_next_gaussian: f64,
    have_next_next_gaussian: bool,
}

impl MarsagliaPolarGaussian {
    // port: net.minecraft.world.level.levelgen.MarsagliaPolarGaussian#reset
    pub fn reset(&mut self) {
        self.have_next_next_gaussian = false;
    }

    // port: net.minecraft.world.level.levelgen.MarsagliaPolarGaussian#nextGaussian
    #[allow(
        clippy::disallowed_methods,
        reason = "Math.log; checked against JVM gaussian streams"
    )]
    pub fn next_gaussian(&mut self, mut next_double: impl FnMut() -> f64) -> f64 {
        if self.have_next_next_gaussian {
            self.have_next_next_gaussian = false;
            return self.next_next_gaussian;
        }
        let (x, y, r) = loop {
            let x = 2.0 * next_double() - 1.0;
            let y = 2.0 * next_double() - 1.0;
            let r = x * x + y * y;
            if !(r >= 1.0 || r == 0.0) {
                break (x, y, r);
            }
        };
        let multiplier = (-2.0 * r.ln() / r).sqrt();
        self.next_next_gaussian = y * multiplier;
        self.have_next_next_gaussian = true;
        x * multiplier
    }
}

const MODULUS_MASK: i64 = (1 << 48) - 1;
const MULTIPLIER: i64 = 25_214_903_917;

/// The 48-bit LCG of `java.util.Random`.
///
/// `SingleThreadedRandomSource` is observably identical (same LCG, same gaussian reset,
/// same fork/forkPositional results), so it is an alias.
/// ponytail: `ThreadSafeLegacyRandomSource` (deprecated, only Level's sound seed) is not
/// ported; it differs only in not resetting the gaussian on `setSeed`.
// port: net.minecraft.world.level.levelgen.LegacyRandomSource
#[derive(Clone, Debug)]
pub struct LegacyRandomSource {
    seed: i64,
    gaussian: MarsagliaPolarGaussian,
}

// port: net.minecraft.world.level.levelgen.SingleThreadedRandomSource
pub type SingleThreadedRandomSource = LegacyRandomSource;

impl LegacyRandomSource {
    pub fn new(seed: i64) -> Self {
        let mut r = Self {
            seed: 0,
            gaussian: MarsagliaPolarGaussian::default(),
        };
        r.set_seed(seed);
        r
    }

    // port: net.minecraft.world.level.levelgen.LegacyRandomSource#next
    pub fn next(&mut self, bits: u32) -> i32 {
        self.seed = self.seed.wrapping_mul(MULTIPLIER).wrapping_add(11) & MODULUS_MASK;
        (self.seed >> (48 - bits)) as i32
    }
}

// port: net.minecraft.world.level.levelgen.BitRandomSource
impl RandomSource for LegacyRandomSource {
    fn fork(&mut self) -> Box<dyn RandomSource> {
        Box::new(Self::new(self.next_long()))
    }

    fn fork_positional(&mut self) -> PositionalRandomFactory {
        PositionalRandomFactory::Legacy {
            seed: self.next_long(),
        }
    }

    fn set_seed(&mut self, seed: i64) {
        self.seed = (seed ^ MULTIPLIER) & MODULUS_MASK;
        self.gaussian.reset();
    }

    fn next_int(&mut self) -> i32 {
        self.next(32)
    }

    // port: net.minecraft.world.level.levelgen.BitRandomSource#nextInt(int)
    fn next_int_bounded(&mut self, bound: i32) -> i32 {
        assert!(bound > 0, "Bound must be positive");
        if bound & (bound - 1) == 0 {
            return ((i64::from(bound) * i64::from(self.next(31))) >> 31) as i32;
        }
        loop {
            let sample = self.next(31);
            let modulo = sample % bound;
            if sample.wrapping_sub(modulo).wrapping_add(bound - 1) >= 0 {
                return modulo;
            }
        }
    }

    fn next_long(&mut self) -> i64 {
        let hi = i64::from(self.next(32)) << 32;
        hi.wrapping_add(i64::from(self.next(32)))
    }

    fn next_boolean(&mut self) -> bool {
        self.next(1) != 0
    }

    fn next_float(&mut self) -> f32 {
        self.next(24) as f32 * 5.960_464_5E-8
    }

    fn next_double(&mut self) -> f64 {
        let hi = i64::from(self.next(26)) << 27;
        let v = hi + i64::from(self.next(27));
        v as f64 * f64::from(1.110_223E-16f32)
    }

    fn next_gaussian(&mut self) -> f64 {
        let mut g = std::mem::take(&mut self.gaussian);
        let r = g.next_gaussian(|| self.next_double());
        self.gaussian = g;
        r
    }
}

// port: net.minecraft.world.level.levelgen.Xoroshiro128PlusPlus
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Xoroshiro128PlusPlus {
    seed_lo: i64,
    seed_hi: i64,
}

impl Xoroshiro128PlusPlus {
    pub fn new(seed_lo: i64, seed_hi: i64) -> Self {
        if seed_lo | seed_hi == 0 {
            Self {
                seed_lo: support::GOLDEN_RATIO_64,
                seed_hi: support::SILVER_RATIO_64,
            }
        } else {
            Self { seed_lo, seed_hi }
        }
    }

    // port: net.minecraft.world.level.levelgen.Xoroshiro128PlusPlus#nextLong
    pub fn next_long(&mut self) -> i64 {
        let s0 = self.seed_lo;
        let mut s1 = self.seed_hi;
        let result = s0.wrapping_add(s1).rotate_left(17).wrapping_add(s0);
        s1 ^= s0;
        self.seed_lo = s0.rotate_left(49) ^ s1 ^ s1 << 21;
        self.seed_hi = s1.rotate_left(28);
        result
    }
}

impl From<Seed128bit> for Xoroshiro128PlusPlus {
    fn from(s: Seed128bit) -> Self {
        Self::new(s.seed_lo, s.seed_hi)
    }
}

// port: net.minecraft.world.level.levelgen.XoroshiroRandomSource
#[derive(Clone, Debug)]
pub struct XoroshiroRandomSource {
    rng: Xoroshiro128PlusPlus,
    gaussian: MarsagliaPolarGaussian,
}

impl XoroshiroRandomSource {
    pub fn new(seed: i64) -> Self {
        Self::from_seed128(support::upgrade_seed_to_128bit(seed))
    }

    pub fn from_seed128(seed: Seed128bit) -> Self {
        Self::from_lo_hi(seed.seed_lo, seed.seed_hi)
    }

    pub fn from_lo_hi(seed_lo: i64, seed_hi: i64) -> Self {
        Self {
            rng: Xoroshiro128PlusPlus::new(seed_lo, seed_hi),
            gaussian: MarsagliaPolarGaussian::default(),
        }
    }

    fn next_bits(&mut self, bits: u32) -> i64 {
        ((self.rng.next_long() as u64) >> (64 - bits)) as i64
    }
}

impl RandomSource for XoroshiroRandomSource {
    fn fork(&mut self) -> Box<dyn RandomSource> {
        let lo = self.rng.next_long();
        let hi = self.rng.next_long();
        Box::new(Self::from_lo_hi(lo, hi))
    }

    fn fork_positional(&mut self) -> PositionalRandomFactory {
        let seed_lo = self.rng.next_long();
        let seed_hi = self.rng.next_long();
        PositionalRandomFactory::Xoroshiro { seed_lo, seed_hi }
    }

    fn set_seed(&mut self, seed: i64) {
        self.rng = support::upgrade_seed_to_128bit(seed).into();
        self.gaussian.reset();
    }

    fn next_int(&mut self) -> i32 {
        self.rng.next_long() as i32
    }

    /// Lemire's multiply-and-reject.
    // port: net.minecraft.world.level.levelgen.XoroshiroRandomSource#nextInt(int)
    fn next_int_bounded(&mut self, bound: i32) -> i32 {
        assert!(bound > 0, "Bound must be positive");
        let bound64 = i64::from(bound);
        let mut multiplied = i64::from(self.next_int() as u32).wrapping_mul(bound64);
        let mut fractional = multiplied & 0xFFFF_FFFF;
        if fractional < bound64 {
            let threshold = i64::from((bound.wrapping_neg() as u32) % bound as u32);
            while fractional < threshold {
                multiplied = i64::from(self.next_int() as u32).wrapping_mul(bound64);
                fractional = multiplied & 0xFFFF_FFFF;
            }
        }
        (multiplied >> 32) as i32
    }

    fn next_long(&mut self) -> i64 {
        self.rng.next_long()
    }

    fn next_boolean(&mut self) -> bool {
        self.rng.next_long() & 1 != 0
    }

    fn next_float(&mut self) -> f32 {
        self.next_bits(24) as f32 * 5.960_464_5E-8
    }

    fn next_double(&mut self) -> f64 {
        self.next_bits(53) as f64 * f64::from(1.110_223E-16f32)
    }

    fn next_gaussian(&mut self) -> f64 {
        let mut g = std::mem::take(&mut self.gaussian);
        let r = g.next_gaussian(|| self.next_double());
        self.gaussian = g;
        r
    }

    fn consume_count(&mut self, rounds: i32) {
        for _ in 0..rounds {
            self.rng.next_long();
        }
    }
}

/// `LegacyPositionalRandomFactory` / `XoroshiroPositionalRandomFactory`.
// port: net.minecraft.world.level.levelgen.PositionalRandomFactory
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PositionalRandomFactory {
    Legacy { seed: i64 },
    Xoroshiro { seed_lo: i64, seed_hi: i64 },
}

impl PositionalRandomFactory {
    // port: net.minecraft.world.level.levelgen.PositionalRandomFactory#at(int,int,int)
    pub fn at(&self, x: i32, y: i32, z: i32) -> Box<dyn RandomSource> {
        let positional = mth::get_seed(x, y, z);
        match *self {
            Self::Legacy { seed } => Box::new(LegacyRandomSource::new(positional ^ seed)),
            Self::Xoroshiro { seed_lo, seed_hi } => Box::new(XoroshiroRandomSource::from_lo_hi(
                positional ^ seed_lo,
                seed_hi,
            )),
        }
    }

    // port: net.minecraft.world.level.levelgen.PositionalRandomFactory#fromHashOf(java.lang.String)
    pub fn from_hash_of(&self, name: &str) -> Box<dyn RandomSource> {
        match *self {
            Self::Legacy { seed } => Box::new(LegacyRandomSource::new(
                i64::from(string::hash_code(name)) ^ seed,
            )),
            Self::Xoroshiro { seed_lo, seed_hi } => Box::new(XoroshiroRandomSource::from_seed128(
                support::seed_from_hash_of(name).xor(seed_lo, seed_hi),
            )),
        }
    }

    // port: net.minecraft.world.level.levelgen.PositionalRandomFactory#fromSeed
    pub fn from_seed(&self, seed: i64) -> Box<dyn RandomSource> {
        match *self {
            Self::Legacy { .. } => Box::new(LegacyRandomSource::new(seed)),
            Self::Xoroshiro { seed_lo, seed_hi } => Box::new(XoroshiroRandomSource::from_lo_hi(
                seed ^ seed_lo,
                seed ^ seed_hi,
            )),
        }
    }
}
