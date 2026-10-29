//! `Object.hashCode()` / `Comparable.compareTo()` of the Java types used as map keys.

use std::cmp::Ordering;

use crate::string;

/// Java `hashCode()` (and, for `Comparable` key classes, `compareTo`) of a key type.
///
/// `java_compare` returns `None` for types that are not `Comparable` in Java; `HashMap`
/// tree bins then fall back to tie-breaking (see `java_util`).
pub trait JavaHash {
    fn java_hash(&self) -> i32;
    fn java_compare(&self, _other: &Self) -> Option<Ordering> {
        None
    }
}

impl JavaHash for str {
    // port: java.lang.String#hashCode
    fn java_hash(&self) -> i32 {
        string::hash_code(self)
    }
    fn java_compare(&self, other: &Self) -> Option<Ordering> {
        Some(string::compare_to(self, other))
    }
}

impl JavaHash for String {
    fn java_hash(&self) -> i32 {
        self.as_str().java_hash()
    }
    fn java_compare(&self, other: &Self) -> Option<Ordering> {
        self.as_str().java_compare(other)
    }
}

impl<T: JavaHash + ?Sized> JavaHash for &T {
    fn java_hash(&self) -> i32 {
        (**self).java_hash()
    }
    fn java_compare(&self, other: &Self) -> Option<Ordering> {
        (**self).java_compare(other)
    }
}

macro_rules! int_hash {
    ($($t:ty),*) => {$(
        impl JavaHash for $t {
            fn java_hash(&self) -> i32 {
                i32::from(*self)
            }
            fn java_compare(&self, other: &Self) -> Option<Ordering> {
                Some(self.cmp(other))
            }
        }
    )*};
}
int_hash!(i8, i16, i32);

impl JavaHash for i64 {
    // port: java.lang.Long#hashCode
    fn java_hash(&self) -> i32 {
        (*self ^ ((*self as u64) >> 32) as i64) as i32
    }
    fn java_compare(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl JavaHash for bool {
    // port: java.lang.Boolean#hashCode
    fn java_hash(&self) -> i32 {
        if *self { 1231 } else { 1237 }
    }
    fn java_compare(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Java `floatToIntBits`: every NaN collapses to the canonical `0x7fc00000`.
pub fn float_to_int_bits(f: f32) -> i32 {
    if f.is_nan() {
        0x7fc0_0000
    } else {
        f.to_bits() as i32
    }
}

/// Java `doubleToLongBits`: every NaN collapses to the canonical `0x7ff8000000000000`.
pub fn double_to_long_bits(d: f64) -> i64 {
    if d.is_nan() {
        0x7ff8_0000_0000_0000
    } else {
        d.to_bits() as i64
    }
}

impl JavaHash for f32 {
    // port: java.lang.Float#hashCode
    fn java_hash(&self) -> i32 {
        float_to_int_bits(*self)
    }
    // port: java.lang.Float#compare
    fn java_compare(&self, other: &Self) -> Option<Ordering> {
        Some(nan_order(self.is_nan(), other.is_nan()).unwrap_or_else(|| self.total_cmp(other)))
    }
}

impl JavaHash for f64 {
    // port: java.lang.Double#hashCode
    fn java_hash(&self) -> i32 {
        double_to_long_bits(*self).java_hash()
    }
    // port: java.lang.Double#compare
    fn java_compare(&self, other: &Self) -> Option<Ordering> {
        Some(nan_order(self.is_nan(), other.is_nan()).unwrap_or_else(|| self.total_cmp(other)))
    }
}

/// `Float.compare`/`Double.compare`: numeric with `-0.0 < 0.0` (as `total_cmp`), but every
/// NaN is equal to every other NaN and greater than everything else.
fn nan_order(a: bool, b: bool) -> Option<Ordering> {
    match (a, b) {
        (false, false) => None,
        (true, true) => Some(Ordering::Equal),
        (true, false) => Some(Ordering::Greater),
        (false, true) => Some(Ordering::Less),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_match_jvm() {
        // JVM: Long.hashCode(v) for v in [0, -1, 1L<<32, 0x123456789ABCDEF0L, Long.MIN_VALUE]
        assert_eq!(0i64.java_hash(), 0);
        assert_eq!((-1i64).java_hash(), 0);
        assert_eq!((1i64 << 32).java_hash(), 1);
        assert_eq!(0x1234_5678_9ABC_DEF0i64.java_hash(), -2_004_318_072);
        assert_eq!(i64::MIN.java_hash(), -2_147_483_648);
        assert_eq!(true.java_hash(), 1231);
        assert_eq!(false.java_hash(), 1237);
        // Float.hashCode: 1.5f, -0.0f, NaN; Double.hashCode: 1.5, NaN
        assert_eq!(1.5f32.java_hash(), 1_069_547_520);
        assert_eq!((-0.0f32).java_hash(), i32::MIN);
        assert_eq!(f32::NAN.java_hash(), 2_143_289_344);
        assert_eq!(1.5f64.java_hash(), 1_073_217_536);
        assert_eq!(f64::NAN.java_hash(), 2_146_959_360);
    }

    #[test]
    fn float_compare_order() {
        assert_eq!((-0.0f32).java_compare(&0.0), Some(Ordering::Less));
        assert_eq!(
            f32::NAN.java_compare(&f32::INFINITY),
            Some(Ordering::Greater)
        );
        assert_eq!((-f32::NAN).java_compare(&f32::NAN), Some(Ordering::Equal));
        assert_eq!((-f64::NAN).java_compare(&1.0), Some(Ordering::Greater));
        assert_eq!(1.0f64.java_compare(&2.0), Some(Ordering::Less));
    }
}
