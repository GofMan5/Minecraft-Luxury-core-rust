//! `net.minecraft.util.Mth`. Overloads are told apart by a type suffix (`floor` is the
//! `double` overload, `floor_f32` the `float` one, and so on).
//!
//! Java float/double arithmetic is plain IEEE-754 with no fused ops, exactly like Rust
//! without `mul_add`; `as` casts saturate and map NaN to 0 exactly like Java's `(int)`.

use std::sync::LazyLock;

use crate::random::RandomSource;
pub use crate::strict_math as strict;

pub const PI: f32 = std::f32::consts::PI;
pub const HALF_PI: f32 = std::f32::consts::FRAC_PI_2;
pub const TWO_PI: f32 = std::f32::consts::TAU;
pub const DEG_TO_RAD: f32 = (std::f64::consts::PI / 180.0) as f32;
pub const RAD_TO_DEG: f32 = 180.0 / PI;

const SIN_SCALE: f64 = 10430.378350470453;

#[allow(
    clippy::disallowed_methods,
    reason = "builds the vanilla table once; checked against JVM output"
)]
static SIN: LazyLock<Box<[f32]>> = LazyLock::new(|| {
    (0..65536)
        .map(|i| (f64::from(i) / SIN_SCALE).sin() as f32)
        .collect()
});

/// `(ASIN_TAB, COS_TAB)` for [`atan2`].
#[allow(
    clippy::disallowed_methods,
    reason = "builds the vanilla table once; checked against JVM output"
)]
static ATAN_TABS: LazyLock<([f64; 257], [f64; 257])> = LazyLock::new(|| {
    use crate::mth_atan_tab::{ASIN_TAB, COS_TAB};
    (ASIN_TAB.map(f64::from_bits), COS_TAB.map(f64::from_bits))
});

const MULTIPLY_DE_BRUIJN_BIT_POSITION: [i32; 32] = [
    0, 1, 28, 2, 29, 14, 24, 3, 30, 22, 20, 15, 25, 17, 4, 8, 31, 27, 13, 23, 21, 19, 16, 7, 26,
    12, 18, 6, 11, 5, 10, 9,
];

/// `Math.min(float, float)`: NaN wins and `-0.0 < 0.0` (unlike `f32::min`).
pub fn java_min_f32(a: f32, b: f32) -> f32 {
    if a.is_nan() || (a == 0.0 && b == 0.0 && a.is_sign_negative()) || a < b {
        a
    } else {
        b
    }
}

/// `Math.max(float, float)`: NaN wins and `0.0 > -0.0` (unlike `f32::max`).
pub fn java_max_f32(a: f32, b: f32) -> f32 {
    if a.is_nan() || (a == 0.0 && b == 0.0 && a.is_sign_positive()) || a > b {
        a
    } else {
        b
    }
}

/// `Math.min(double, double)`.
pub fn java_min_f64(a: f64, b: f64) -> f64 {
    if a.is_nan() || (a == 0.0 && b == 0.0 && a.is_sign_negative()) || a < b {
        a
    } else {
        b
    }
}

/// `Math.max(double, double)`.
pub fn java_max_f64(a: f64, b: f64) -> f64 {
    if a.is_nan() || (a == 0.0 && b == 0.0 && a.is_sign_positive()) || a > b {
        a
    } else {
        b
    }
}

// port: net.minecraft.util.Mth#sin
pub fn sin(i: f64) -> f32 {
    SIN[((i * SIN_SCALE) as i64 & 65535) as usize]
}

// port: net.minecraft.util.Mth#cos
pub fn cos(i: f64) -> f32 {
    SIN[((i * SIN_SCALE + 16384.0) as i64 & 65535) as usize]
}

// port: net.minecraft.util.Mth#sqrt
pub fn sqrt(x: f32) -> f32 {
    f64::from(x).sqrt() as f32
}

// port: net.minecraft.util.Mth#floor(float)
pub fn floor_f32(v: f32) -> i32 {
    f64::from(v).floor() as i32
}

// port: net.minecraft.util.Mth#floor(double)
pub fn floor(v: f64) -> i32 {
    v.floor() as i32
}

// port: net.minecraft.util.Mth#lfloor
pub fn lfloor(v: f64) -> i64 {
    v.floor() as i64
}

// port: net.minecraft.util.Mth#ceil(float)
pub fn ceil_f32(v: f32) -> i32 {
    f64::from(v).ceil() as i32
}

// port: net.minecraft.util.Mth#ceil(double)
pub fn ceil(v: f64) -> i32 {
    v.ceil() as i32
}

// port: net.minecraft.util.Mth#ceilLong
pub fn ceil_long(v: f64) -> i64 {
    v.ceil() as i64
}

// port: net.minecraft.util.Mth#clamp(int,int,int)
pub fn clamp_i32(value: i32, min: i32, max: i32) -> i32 {
    value.max(min).min(max)
}

// port: net.minecraft.util.Mth#clamp(long,long,long)
pub fn clamp_i64(value: i64, min: i64, max: i64) -> i64 {
    value.max(min).min(max)
}

// port: net.minecraft.util.Mth#clamp(float,float,float)
pub fn clamp_f32(value: f32, min: f32, max: f32) -> f32 {
    if value < min {
        min
    } else {
        java_min_f32(value, max)
    }
}

// port: net.minecraft.util.Mth#clamp(double,double,double)
pub fn clamp(value: f64, min: f64, max: f64) -> f64 {
    if value < min {
        min
    } else {
        java_min_f64(value, max)
    }
}

// port: net.minecraft.util.Mth#clampedLerp(double,double,double)
pub fn clamped_lerp(factor: f64, min: f64, max: f64) -> f64 {
    if factor < 0.0 {
        min
    } else if factor > 1.0 {
        max
    } else {
        lerp(factor, min, max)
    }
}

// port: net.minecraft.util.Mth#clampedLerp(float,float,float)
pub fn clamped_lerp_f32(factor: f32, min: f32, max: f32) -> f32 {
    if factor < 0.0 {
        min
    } else if factor > 1.0 {
        max
    } else {
        lerp_f32(factor, min, max)
    }
}

// port: net.minecraft.util.Mth#absMax(int,int)
pub fn abs_max_i32(a: i32, b: i32) -> i32 {
    a.wrapping_abs().max(b.wrapping_abs())
}

// port: net.minecraft.util.Mth#absMax(double,double)
pub fn abs_max(a: f64, b: f64) -> f64 {
    java_max_f64(a.abs(), b.abs())
}

// port: net.minecraft.util.Mth#chessboardDistance
pub fn chessboard_distance(x0: i32, z0: i32, x1: i32, z1: i32) -> i32 {
    abs_max_i32(x1.wrapping_sub(x0), z1.wrapping_sub(z0))
}

/// `Math.floorDiv(int, int)`. Panics on `b == 0` where Java throws.
// port: net.minecraft.util.Mth#floorDiv
pub fn floor_div(a: i32, b: i32) -> i32 {
    let q = a.wrapping_div(b);
    if (a ^ b) < 0 && q.wrapping_mul(b) != a {
        q.wrapping_sub(1)
    } else {
        q
    }
}

/// `Math.floorDiv(long, long)`.
pub fn floor_div_i64(a: i64, b: i64) -> i64 {
    let q = a.wrapping_div(b);
    if (a ^ b) < 0 && q.wrapping_mul(b) != a {
        q.wrapping_sub(1)
    } else {
        q
    }
}

// port: net.minecraft.util.Mth#nextInt(RandomSource,int,int)
pub fn next_int(random: &mut dyn RandomSource, min_inclusive: i32, max_inclusive: i32) -> i32 {
    if min_inclusive >= max_inclusive {
        min_inclusive
    } else {
        random
            .next_int_bounded(max_inclusive.wrapping_sub(min_inclusive).wrapping_add(1))
            .wrapping_add(min_inclusive)
    }
}

// port: net.minecraft.util.Mth#nextFloat(RandomSource,float,float)
pub fn next_float(random: &mut dyn RandomSource, min: f32, max: f32) -> f32 {
    if min >= max {
        min
    } else {
        random.next_float() * (max - min) + min
    }
}

// port: net.minecraft.util.Mth#nextDouble(RandomSource,double,double)
pub fn next_double(random: &mut dyn RandomSource, min: f64, max: f64) -> f64 {
    if min >= max {
        min
    } else {
        random.next_double() * (max - min) + min
    }
}

// port: net.minecraft.util.Mth#equal(float,float)
pub fn equal_f32(a: f32, b: f32) -> bool {
    (b - a).abs() < 1.0E-5
}

/// Note the `float` epsilon widened to `double`, as in vanilla.
// port: net.minecraft.util.Mth#equal(double,double)
pub fn equal(a: f64, b: f64) -> bool {
    (b - a).abs() < f64::from(1.0E-5f32)
}

// port: net.minecraft.util.Mth#positiveModulo(int,int)
pub fn positive_modulo_i32(input: i32, m: i32) -> i32 {
    input.wrapping_sub(floor_div(input, m).wrapping_mul(m))
}

// port: net.minecraft.util.Mth#positiveModulo(float,float)
pub fn positive_modulo_f32(input: f32, m: f32) -> f32 {
    (input % m + m) % m
}

// port: net.minecraft.util.Mth#positiveModulo(double,double)
pub fn positive_modulo(input: f64, m: f64) -> f64 {
    (input % m + m) % m
}

// port: net.minecraft.util.Mth#isMultipleOf
pub fn is_multiple_of(dividend: i32, divisor: i32) -> bool {
    dividend.wrapping_rem(divisor) == 0
}

/// Java returns a signed `byte`; on the wire it is the same 8 bits.
// port: net.minecraft.util.Mth#packDegrees
pub fn pack_degrees(angle: f32) -> i8 {
    floor_f32(angle * 256.0 / 360.0) as i8
}

// port: net.minecraft.util.Mth#unpackDegrees
pub fn unpack_degrees(rot: i8) -> f32 {
    (i32::from(rot) * 360) as f32 / 256.0
}

// port: net.minecraft.util.Mth#wrapDegrees(int)
pub fn wrap_degrees_i32(angle: i32) -> i32 {
    let mut a = angle % 360;
    if a >= 180 {
        a -= 360;
    }
    if a < -180 {
        a += 360;
    }
    a
}

// port: net.minecraft.util.Mth#wrapDegrees(long)
pub fn wrap_degrees_i64(angle: i64) -> f32 {
    let mut a = (angle % 360) as f32;
    if a >= 180.0 {
        a -= 360.0;
    }
    if a < -180.0 {
        a += 360.0;
    }
    a
}

// port: net.minecraft.util.Mth#wrapDegrees(float)
pub fn wrap_degrees(angle: f32) -> f32 {
    let mut a = angle % 360.0;
    if a >= 180.0 {
        a -= 360.0;
    }
    if a < -180.0 {
        a += 360.0;
    }
    a
}

// port: net.minecraft.util.Mth#wrapDegrees(double)
pub fn wrap_degrees_f64(angle: f64) -> f64 {
    let mut a = angle % 360.0;
    if a >= 180.0 {
        a -= 360.0;
    }
    if a < -180.0 {
        a += 360.0;
    }
    a
}

// port: net.minecraft.util.Mth#wrapDegrees90
pub fn wrap_degrees90(angle: f32) -> f32 {
    let mut a = angle % 90.0;
    if a >= 45.0 {
        a -= 90.0;
    }
    if a < -45.0 {
        a += 90.0;
    }
    a
}

// port: net.minecraft.util.Mth#degreesDifference
pub fn degrees_difference(from: f32, to: f32) -> f32 {
    wrap_degrees(to - from)
}

// port: net.minecraft.util.Mth#degreesDifferenceAbs
pub fn degrees_difference_abs(a: f32, b: f32) -> f32 {
    degrees_difference(a, b).abs()
}

// port: net.minecraft.util.Mth#rotateIfNecessary
pub fn rotate_if_necessary(base: f32, target: f32, max_diff: f32) -> f32 {
    let delta = degrees_difference(base, target);
    target - clamp_f32(delta, -max_diff, max_diff)
}

// port: net.minecraft.util.Mth#approach
pub fn approach(current: f32, target: f32, increment: f32) -> f32 {
    let inc = increment.abs();
    if current < target {
        clamp_f32(current + inc, current, target)
    } else {
        clamp_f32(current - inc, target, current)
    }
}

// port: net.minecraft.util.Mth#approachDegrees
pub fn approach_degrees(current: f32, target: f32, increment: f32) -> f32 {
    let difference = degrees_difference(current, target);
    approach(current, current + difference, increment)
}

// port: net.minecraft.util.Mth#smallestEncompassingPowerOfTwo
pub fn smallest_encompassing_power_of_two(input: i32) -> i32 {
    let mut r = input.wrapping_sub(1);
    r |= r >> 1;
    r |= r >> 2;
    r |= r >> 4;
    r |= r >> 8;
    r |= r >> 16;
    r.wrapping_add(1)
}

// port: net.minecraft.util.Mth#isPowerOfTwo(int)
pub fn is_power_of_two(input: i32) -> bool {
    input != 0 && input & input.wrapping_sub(1) == 0
}

// port: net.minecraft.util.Mth#ceillog2
pub fn ceillog2(input: i32) -> i32 {
    let input = if is_power_of_two(input) {
        input
    } else {
        smallest_encompassing_power_of_two(input)
    };
    let idx = (i64::from(input).wrapping_mul(125_613_361) >> 27) as i32 & 31;
    MULTIPLY_DE_BRUIJN_BIT_POSITION[idx as usize]
}

// port: net.minecraft.util.Mth#log2
pub fn log2(input: i32) -> i32 {
    ceillog2(input).wrapping_sub(i32::from(!is_power_of_two(input)))
}

// port: net.minecraft.util.Mth#frac(float)
pub fn frac_f32(num: f32) -> f32 {
    num - floor_f32(num) as f32
}

// port: net.minecraft.util.Mth#frac(double)
pub fn frac(num: f64) -> f64 {
    num - lfloor(num) as f64
}

// port: net.minecraft.util.Mth#getSeed(int,int,int)
pub fn get_seed(x: i32, y: i32, z: i32) -> i64 {
    let mut seed = i64::from(x.wrapping_mul(3_129_871))
        ^ i64::from(z).wrapping_mul(116_129_781)
        ^ i64::from(y);
    seed = seed
        .wrapping_mul(seed)
        .wrapping_mul(42_317_861)
        .wrapping_add(seed.wrapping_mul(11));
    seed >> 16
}

/// Returns `(mostSigBits, leastSigBits)` of the version-4 UUID.
// port: net.minecraft.util.Mth#createInsecureUUID
pub fn create_insecure_uuid(random: &mut dyn RandomSource) -> (i64, i64) {
    let most = random.next_long() & -61441 | 16384;
    let least = random.next_long() & 4_611_686_018_427_387_903 | i64::MIN;
    (most, least)
}

// port: net.minecraft.util.Mth#inverseLerp(double,double,double)
pub fn inverse_lerp(value: f64, min: f64, max: f64) -> f64 {
    (value - min) / (max - min)
}

// port: net.minecraft.util.Mth#inverseLerp(float,float,float)
pub fn inverse_lerp_f32(value: f32, min: f32, max: f32) -> f32 {
    (value - min) / (max - min)
}

// port: net.minecraft.util.Mth#atan2
pub fn atan2(y: f64, x: f64) -> f64 {
    let d2 = x * x + y * y;
    if d2.is_nan() {
        return f64::NAN;
    }
    let (mut x, mut y) = (x, y);
    let neg_y = y < 0.0;
    if neg_y {
        y = -y;
    }
    let neg_x = x < 0.0;
    if neg_x {
        x = -x;
    }
    let steep = y > x;
    if steep {
        std::mem::swap(&mut x, &mut y);
    }
    let rinv = fast_inv_sqrt(d2);
    x *= rinv;
    y *= rinv;
    let frac_bias = f64::from_bits(4_805_340_802_404_319_232);
    let yp = frac_bias + y;
    let index = yp.to_bits() as i32 as usize;
    let (asin_tab, cos_tab) = &*ATAN_TABS;
    let phi = asin_tab[index];
    let c_phi = cos_tab[index];
    let s_phi = yp - frac_bias;
    let sd = y * c_phi - x * s_phi;
    let d = (6.0 + sd * sd) * sd * 0.16666666666666666;
    let mut theta = phi + d;
    if steep {
        theta = std::f64::consts::FRAC_PI_2 - theta;
    }
    if neg_x {
        theta = std::f64::consts::PI - theta;
    }
    if neg_y {
        theta = -theta;
    }
    theta
}

// port: net.minecraft.util.Mth#fastInvSqrt
pub fn fast_inv_sqrt(x: f64) -> f64 {
    let xhalf = 0.5 * x;
    let i = 6_910_469_410_427_058_090i64.wrapping_sub((x.to_bits() as i64) >> 1);
    let x = f64::from_bits(i as u64);
    x * (1.5 - xhalf * x * x)
}

// port: net.minecraft.util.Mth#fastInvCubeRoot
pub fn fast_inv_cube_root(x: f32) -> f32 {
    // Float.floatToIntBits canonicalises NaN.
    let bits = if x.is_nan() {
        0x7fc0_0000
    } else {
        x.to_bits() as i32
    };
    let i = 1_419_967_116 - bits / 3;
    let mut y = f32::from_bits(i as u32);
    y = 0.6666667 * y + 1.0 / (3.0 * y * y * x);
    0.6666667 * y + 1.0 / (3.0 * y * y * x)
}

// port: net.minecraft.util.Mth#murmurHash3Mixer
pub fn murmur_hash3_mixer(hash: i32) -> i32 {
    let mut h = hash as u32;
    h ^= h >> 16;
    h = h.wrapping_mul(-2_048_144_789i32 as u32);
    h ^= h >> 13;
    h = h.wrapping_mul(-1_028_477_387i32 as u32);
    (h ^ h >> 16) as i32
}

// port: net.minecraft.util.Mth#binarySearch
pub fn binary_search(mut from: i32, to: i32, condition: impl Fn(i32) -> bool) -> i32 {
    let mut len = to.wrapping_sub(from);
    while len > 0 {
        let half = len / 2;
        let middle = from.wrapping_add(half);
        if condition(middle) {
            len = half;
        } else {
            from = middle.wrapping_add(1);
            len = len.wrapping_sub(half.wrapping_add(1));
        }
    }
    from
}

// port: net.minecraft.util.Mth#lerpInt
pub fn lerp_int(alpha: f32, p0: i32, p1: i32) -> i32 {
    p0.wrapping_add(floor_f32(alpha * p1.wrapping_sub(p0) as f32))
}

// port: net.minecraft.util.Mth#lerpDiscrete
pub fn lerp_discrete(alpha: f32, p0: i32, p1: i32) -> i32 {
    let delta = p1.wrapping_sub(p0);
    p0.wrapping_add(floor_f32(alpha * delta.wrapping_sub(1) as f32))
        .wrapping_add(i32::from(alpha > 0.0))
}

// port: net.minecraft.util.Mth#lerp(float,float,float)
pub fn lerp_f32(alpha: f32, p0: f32, p1: f32) -> f32 {
    p0 + alpha * (p1 - p0)
}

// port: net.minecraft.util.Mth#lerp(double,double,double)
pub fn lerp(alpha: f64, p0: f64, p1: f64) -> f64 {
    p0 + alpha * (p1 - p0)
}

// port: net.minecraft.util.Mth#lerp2(double,double,double,double,double,double)
pub fn lerp2(a1: f64, a2: f64, x00: f64, x10: f64, x01: f64, x11: f64) -> f64 {
    lerp(a2, lerp(a1, x00, x10), lerp(a1, x01, x11))
}

// port: net.minecraft.util.Mth#smoothstep
pub fn smoothstep(x: f32) -> f32 {
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
}

// port: net.minecraft.util.Mth#sign
pub fn sign(number: f64) -> i32 {
    if number == 0.0 {
        0
    } else if number > 0.0 {
        1
    } else {
        -1
    }
}

// port: net.minecraft.util.Mth#rotLerp(float,float,float)
pub fn rot_lerp(a: f32, from: f32, to: f32) -> f32 {
    from + a * wrap_degrees(to - from)
}

// port: net.minecraft.util.Mth#rotLerp(double,double,double)
pub fn rot_lerp_f64(a: f64, from: f64, to: f64) -> f64 {
    from + a * wrap_degrees_f64(to - from)
}

// port: net.minecraft.util.Mth#triangleWave
pub fn triangle_wave(index: f32, period: f32) -> f32 {
    ((index % period - period * 0.5).abs() - period * 0.25) / (period * 0.25)
}

// port: net.minecraft.util.Mth#clampedMap(double,double,double,double,double)
pub fn clamped_map(value: f64, from_min: f64, from_max: f64, to_min: f64, to_max: f64) -> f64 {
    clamped_lerp(inverse_lerp(value, from_min, from_max), to_min, to_max)
}

// port: net.minecraft.util.Mth#clampedMap(float,float,float,float,float)
pub fn clamped_map_f32(value: f32, from_min: f32, from_max: f32, to_min: f32, to_max: f32) -> f32 {
    clamped_lerp_f32(inverse_lerp_f32(value, from_min, from_max), to_min, to_max)
}

// port: net.minecraft.util.Mth#map(double,double,double,double,double)
pub fn map(value: f64, from_min: f64, from_max: f64, to_min: f64, to_max: f64) -> f64 {
    lerp(inverse_lerp(value, from_min, from_max), to_min, to_max)
}

// port: net.minecraft.util.Mth#positiveCeilDiv(int,int)
pub fn positive_ceil_div(input: i32, divisor: i32) -> i32 {
    floor_div(input.wrapping_neg(), divisor).wrapping_neg()
}

// port: net.minecraft.util.Mth#positiveCeilDiv(long,long)
pub fn positive_ceil_div_i64(input: i64, divisor: i64) -> i64 {
    floor_div_i64(input.wrapping_neg(), divisor).wrapping_neg()
}

// port: net.minecraft.util.Mth#roundToward(int,int)
pub fn round_toward(input: i32, multiple: i32) -> i32 {
    positive_ceil_div(input, multiple).wrapping_mul(multiple)
}

// port: net.minecraft.util.Mth#randomBetweenInclusive
pub fn random_between_inclusive(
    random: &mut dyn RandomSource,
    min: i32,
    max_inclusive: i32,
) -> i32 {
    random
        .next_int_bounded(max_inclusive.wrapping_sub(min).wrapping_add(1))
        .wrapping_add(min)
}

// port: net.minecraft.util.Mth#randomBetween
pub fn random_between(random: &mut dyn RandomSource, min: f32, max_exclusive: f32) -> f32 {
    random.next_float() * (max_exclusive - min) + min
}

// port: net.minecraft.util.Mth#normal
pub fn normal(random: &mut dyn RandomSource, mean: f32, deviation: f32) -> f32 {
    mean + random.next_gaussian() as f32 * deviation
}

// port: net.minecraft.util.Mth#lengthSquared(double,double,double)
pub fn length_squared(x: f64, y: f64, z: f64) -> f64 {
    x * x + y * y + z * z
}

// port: net.minecraft.util.Mth#length(double,double,double)
pub fn length(x: f64, y: f64, z: f64) -> f64 {
    length_squared(x, y, z).sqrt()
}

// port: net.minecraft.util.Mth#quantize
pub fn quantize(value: f64, resolution: i32) -> i32 {
    floor(value / f64::from(resolution)).wrapping_mul(resolution)
}

// port: net.minecraft.util.Mth#hsvToArgb
pub fn hsv_to_argb(hue: f32, saturation: f32, value: f32, alpha: i32) -> i32 {
    let h = (hue * 6.0) as i32 % 6;
    let f = hue * 6.0 - h as f32;
    let p = value * (1.0 - saturation);
    let q = value * (1.0 - f * saturation);
    let t = value * (1.0 - (1.0 - f) * saturation);
    let (r, g, b) = match h {
        0 => (value, t, p),
        1 => (q, value, p),
        2 => (p, value, t),
        3 => (p, q, value),
        4 => (t, p, value),
        5 => (value, p, q),
        _ => panic!(
            "Something went wrong when converting from HSV to RGB. Input was {hue}, {saturation}, {value}"
        ),
    };
    let c = |v: f32| clamp_i32((v * 255.0) as i32, 0, 255);
    // port: net.minecraft.util.ARGB#color(int,int,int,int)
    (alpha & 255) << 24 | (c(r) & 255) << 16 | (c(g) & 255) << 8 | c(b) & 255
}

// port: net.minecraft.util.Mth#hsvToRgb
pub fn hsv_to_rgb(hue: f32, saturation: f32, value: f32) -> i32 {
    hsv_to_argb(hue, saturation, value, 0)
}
