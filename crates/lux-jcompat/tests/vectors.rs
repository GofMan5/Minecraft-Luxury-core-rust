//! Replays JVM-recorded vectors (tools/vectors/jcompat/Vectors.java → tests/fixtures).

use lux_jcompat::random::{LegacyRandomSource, RandomSource, XoroshiroRandomSource, support};
use lux_jcompat::{
    IntOpenHashMap, IntOpenHashSet, JavaHash, JavaHashMap, JavaHashSet, LongOpenHashMap,
    LongOpenHashSet, ObjOpenHashMap, ObjOpenHashSet, mth, number,
};

fn fixture(name: &str) -> String {
    let p = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

fn unhex(s: &str) -> Vec<u8> {
    if s == "-" {
        return Vec::new();
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn hex_utf8(s: &str) -> String {
    if s.is_empty() {
        return "-".into();
    }
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

/// Compares generated lines against the fixture, reporting the first divergence.
fn assert_lines(name: &str, got: &[String]) {
    let text = fixture(name);
    let want: Vec<&str> = text.lines().collect();
    for (i, (g, w)) in got.iter().zip(&want).enumerate() {
        assert_eq!(g, w, "{name}:{}", i + 1);
    }
    assert_eq!(got.len(), want.len(), "{name}: line count");
}

#[test]
fn string_hash() {
    let text = fixture("string_hash.txt");
    for line in text.lines() {
        let (h, want) = line.split_once(' ').unwrap();
        let s = String::from_utf8(unhex(h)).unwrap();
        assert_eq!(s.java_hash(), want.parse::<i32>().unwrap(), "{s:?}");
    }
}

// ---------------------------------------------------------------- maps

trait Sut {
    fn put(&mut self, k: &str, v: i32) -> String;
    fn rem(&mut self, k: &str) -> String;
    fn order(&self) -> String;
}

fn ret(o: Option<i32>) -> String {
    o.map_or("-".into(), |v| v.to_string())
}

macro_rules! map_sut {
    ($t:ty, $parse:expr) => {
        impl Sut for $t {
            fn put(&mut self, k: &str, v: i32) -> String {
                ret(self.insert($parse(k), v))
            }
            fn rem(&mut self, k: &str) -> String {
                ret(self.remove(&$parse(k)))
            }
            fn order(&self) -> String {
                let keys: Vec<String> = self.iter().map(|(k, _)| k.to_string()).collect();
                format!("o {} {}", self.capacity(), keys.join(" "))
                    .trim_end()
                    .into()
            }
        }
    };
}

macro_rules! set_sut {
    ($t:ty, $parse:expr) => {
        impl Sut for $t {
            fn put(&mut self, k: &str, _: i32) -> String {
                self.insert($parse(k)).to_string()
            }
            fn rem(&mut self, k: &str) -> String {
                self.remove(&$parse(k)).to_string()
            }
            fn order(&self) -> String {
                let keys: Vec<String> = self.iter().map(|k| k.to_string()).collect();
                format!("o {} {}", self.capacity(), keys.join(" "))
                    .trim_end()
                    .into()
            }
        }
    };
}

fn int(k: &str) -> i32 {
    k.parse().unwrap()
}
fn long(k: &str) -> i64 {
    k.parse().unwrap()
}
fn string(k: &str) -> String {
    k.to_owned()
}

map_sut!(JavaHashMap<String, i32>, string);
map_sut!(JavaHashMap<i32, i32>, int);
set_sut!(JavaHashSet<String>, string);
map_sut!(IntOpenHashMap<i32>, int);
map_sut!(LongOpenHashMap<i32>, long);
map_sut!(ObjOpenHashMap<String, i32>, string);
set_sut!(IntOpenHashSet, int);
set_sut!(LongOpenHashSet, long);
set_sut!(ObjOpenHashSet<String>, string);

fn make(imp: &str, exp: Option<usize>) -> Box<dyn Sut> {
    macro_rules! mk {
        ($t:ty) => {
            Box::new(exp.map_or_else(<$t>::new, <$t>::with_expected))
        };
    }
    match imp {
        "jhm_s" => {
            Box::new(exp.map_or_else(JavaHashMap::<String, i32>::new, JavaHashMap::with_capacity))
        }
        "jhm_i" => {
            Box::new(exp.map_or_else(JavaHashMap::<i32, i32>::new, JavaHashMap::with_capacity))
        }
        "jhs_s" => {
            Box::new(exp.map_or_else(JavaHashSet::<String>::new, JavaHashSet::with_capacity))
        }
        "i2o" => mk!(IntOpenHashMap<i32>),
        "l2o" => mk!(LongOpenHashMap<i32>),
        "o2o" => mk!(ObjOpenHashMap<String, i32>),
        "ios" => mk!(IntOpenHashSet),
        "los" => mk!(LongOpenHashSet),
        "oos" => mk!(ObjOpenHashSet<String>),
        _ => panic!("{imp}"),
    }
}

#[test]
fn map_iteration_order() {
    let text = fixture("maps.txt");
    let (mut sut, mut case, mut counter) = (None::<Box<dyn Sut>>, String::new(), 0);
    for (n, line) in text.lines().enumerate() {
        let at = || format!("maps.txt:{} [{case}]", n + 1);
        let mut it = line.splitn(3, ' ');
        match it.next().unwrap() {
            "case" => {
                case = line.to_owned();
                let imp = it.next().unwrap();
                let exp = it.next().unwrap().parse().ok();
                sut = Some(make(imp, exp));
                counter = 0;
            }
            "end" => sut = None,
            "o" => assert_eq!(sut.as_ref().unwrap().order(), line, "{}", at()),
            op @ ("p" | "r") => {
                counter += 1;
                let (k, want) = (it.next().unwrap(), it.next().unwrap());
                let s = sut.as_mut().unwrap();
                let got = if op == "p" {
                    s.put(k, counter)
                } else {
                    s.rem(k)
                };
                assert_eq!(got, want, "{} {line}", at());
            }
            other => panic!("{}: {other}", at()),
        }
    }
}

// ---------------------------------------------------------------- random

fn f(x: f32) -> String {
    format!("{:08x}", x.to_bits())
}
fn d(x: f64) -> String {
    format!("{:016x}", x.to_bits())
}
/// Raw bits must match, except that any NaN equals any NaN: the sign/payload of an arithmetic NaN
/// is a JIT/CPU detail, and Java serialization canonicalises it (doubleToLongBits).
fn same(got: &str, want: &str) -> bool {
    let nan = |s: &str| match s.len() {
        8 => u32::from_str_radix(s, 16).is_ok_and(|b| f32::from_bits(b).is_nan()),
        16 => u64::from_str_radix(s, 16).is_ok_and(|b| f64::from_bits(b).is_nan()),
        _ => false,
    };
    got == want || (got.len() == want.len() && nan(got) && nan(want))
}

fn script(o: &mut Vec<String>, s: &mut dyn RandomSource) {
    let bounds = [1, 2, 3, 7, 16, 100, 1 << 30, (1 << 30) + 1, i32::MAX];
    for round in 0..6 {
        o.push(format!("next_int = {}", s.next_int()));
        for b in bounds {
            o.push(format!("next_int_bounded {b} = {}", s.next_int_bounded(b)));
        }
        o.push(format!("next_long = {}", s.next_long()));
        o.push(format!("next_boolean = {}", s.next_boolean()));
        o.push(format!("next_float = {}", f(s.next_float())));
        o.push(format!("next_double = {}", d(s.next_double())));
        o.push(format!("next_gaussian = {}", d(s.next_gaussian())));
        o.push(format!("next_gaussian = {}", d(s.next_gaussian())));
        o.push(format!(
            "next_int_between_inclusive -5 10 = {}",
            s.next_int_between_inclusive(-5, 10)
        ));
        o.push(format!(
            "next_int_range -100 {} = {}",
            100 + round,
            s.next_int_range(-100, 100 + round)
        ));
        o.push(format!("triangle 0 1 = {}", d(s.triangle(0.0, 1.0))));
        o.push(format!(
            "triangle_f32 2 3 = {}",
            f(s.triangle_f32(2.0, 3.0))
        ));
        s.consume_count(3);
        o.push(format!("consume_count 3 = {}", s.next_int()));
    }
    let mut fk = s.fork();
    let (a, b) = (fk.next_long(), fk.next_int_bounded(10));
    o.push(format!("fork = {a} {b} {}", s.next_long()));
    let pos = s.fork_positional();
    let a = pos.at(1, -2, 3).next_long();
    o.push(format!(
        "positional_at 1 -2 3 = {a} {}",
        pos.at(-30_000_000, 64, 29_999_999).next_int()
    ));
    o.push(format!(
        "positional_hash minecraft:test = {}",
        pos.from_hash_of("minecraft:test").next_long()
    ));
    o.push(format!(
        "positional_seed 12345 = {}",
        pos.from_seed(12345).next_long()
    ));
    s.set_seed(42);
    let a = s.next_int();
    o.push(format!("set_seed 42 = {a} {}", s.next_long()));
}

#[test]
fn random_streams() {
    let seeds = [0, 1, -1, 42, 0x5DEECE66D, i64::MIN, i64::MAX, 8_675_309];
    let mut o = Vec::new();
    for seed in seeds {
        o.push(format!("src legacy {seed}"));
        script(&mut o, &mut LegacyRandomSource::new(seed));
        o.push(format!("src xoroshiro {seed}"));
        script(&mut o, &mut XoroshiroRandomSource::new(seed));
    }
    for seed in seeds {
        let (a, b) = (
            support::upgrade_seed_to_128bit(seed),
            support::upgrade_seed_to_128bit_unmixed(seed),
        );
        o.push(format!(
            "support mix_stafford13 {seed} = {}",
            support::mix_stafford13(seed)
        ));
        o.push(format!(
            "support upgrade {seed} = {} {}",
            a.seed_lo, a.seed_hi
        ));
        o.push(format!(
            "support upgrade_unmixed {seed} = {} {}",
            b.seed_lo, b.seed_hi
        ));
    }
    for s in ["", "minecraft:test", "octave_-3", "é"] {
        let h = support::seed_from_hash_of(s);
        o.push(format!(
            "support seed_from_hash_of {} = {} {}",
            hex_utf8(s),
            h.seed_lo,
            h.seed_hi
        ));
    }
    assert_lines("random.txt", &o);
}

// ---------------------------------------------------------------- Mth

#[test]
fn mth_edges() {
    let text = fixture("mth.txt");
    for (n, line) in text.lines().enumerate() {
        let (lhs, want) = line.split_once(" = ").unwrap();
        let mut a = lhs.split(' ');
        let func = a.next().unwrap();
        let args: Vec<&str> = a.collect();
        let fd = |i: usize| f64::from_bits(u64::from_str_radix(args[i], 16).unwrap());
        let ff = |i: usize| f32::from_bits(u32::from_str_radix(args[i], 16).unwrap());
        let ii = |i: usize| args[i].parse::<i32>().unwrap();
        let got = match func {
            "sin" => f(mth::sin(fd(0))),
            "cos" => f(mth::cos(fd(0))),
            "floor" => mth::floor(fd(0)).to_string(),
            "lfloor" => mth::lfloor(fd(0)).to_string(),
            "ceil" => mth::ceil(fd(0)).to_string(),
            "wrap_degrees_f64" => d(mth::wrap_degrees_f64(fd(0))),
            "frac" => d(mth::frac(fd(0))),
            "fast_inv_sqrt" => d(mth::fast_inv_sqrt(fd(0))),
            "atan2" => d(mth::atan2(fd(0), fd(1))),
            "positive_modulo" => d(mth::positive_modulo(fd(0), 360.0)),
            "floor_f32" => mth::floor_f32(ff(0)).to_string(),
            "ceil_f32" => mth::ceil_f32(ff(0)).to_string(),
            "wrap_degrees" => f(mth::wrap_degrees(ff(0))),
            "pack_degrees" => mth::pack_degrees(ff(0)).to_string(),
            "frac_f32" => f(mth::frac_f32(ff(0))),
            "fast_inv_cube_root" => f(mth::fast_inv_cube_root(ff(0))),
            "positive_modulo_f32" => f(mth::positive_modulo_f32(ff(0), 360.0)),
            "unpack_degrees" => f(mth::unpack_degrees(ii(0) as i8)),
            "wrap_degrees_i32" => mth::wrap_degrees_i32(ii(0)).to_string(),
            "wrap_degrees_i64" => f(mth::wrap_degrees_i64(i64::from(ii(0)) * 4099)),
            "murmur_hash3_mixer" => mth::murmur_hash3_mixer(ii(0)).to_string(),
            "smallest_encompassing_power_of_two" => {
                mth::smallest_encompassing_power_of_two(ii(0)).to_string()
            }
            "ceillog2" => mth::ceillog2(ii(0)).to_string(),
            "log2" => mth::log2(ii(0)).to_string(),
            "positive_modulo_i32" => mth::positive_modulo_i32(ii(0), ii(1)).to_string(),
            "floor_div" => mth::floor_div(ii(0), ii(1)).to_string(),
            "get_seed" => mth::get_seed(ii(0), ii(1), ii(2)).to_string(),
            "sin_table_block" => {
                let blk = ii(0);
                let h = (blk * 4096..(blk + 1) * 4096).fold(0i64, |h, i| {
                    let s = mth::sin(f64::from(i) * (std::f64::consts::PI * 2.0 / 65536.0));
                    h.wrapping_mul(31)
                        .wrapping_add(i64::from(s.to_bits() as i32))
                });
                h.to_string()
            }
            _ => panic!("mth.txt:{}: unknown {func}", n + 1),
        };
        assert!(same(&got, want), "mth.txt:{} {line}: got {got}", n + 1);
    }
}

/// Java int arithmetic wraps; expected values from the JDK (int overflow in vanilla's bodies).
#[test]
fn mth_int_overflow() {
    let (min, max) = (i32::MIN, i32::MAX);
    assert_eq!(mth::lerp_int(0.5, min, max), max);
    assert_eq!(mth::lerp_int(1.0, max, min), min);
    assert_eq!(mth::lerp_discrete(0.5, min, max), min);
    assert_eq!(mth::lerp_discrete(0.25, max, min), min);
    assert_eq!(mth::binary_search(min, max, |i| i >= 5), min);
    assert_eq!(mth::binary_search(-10, max - 5, |i| i >= 5), -10);
    assert_eq!(mth::floor_div(min, 3), -715_827_883);
    assert_eq!(mth::log2(min), 31);
}

#[test]
#[should_panic(expected = "Bound must be positive")]
fn mth_next_int_full_range() {
    mth::next_int(&mut LegacyRandomSource::new(1), i32::MIN, i32::MAX);
}

#[test]
#[should_panic(expected = "Bound must be positive")]
fn random_between_inclusive_full_range() {
    mth::random_between_inclusive(&mut XoroshiroRandomSource::new(1), i32::MIN, i32::MAX);
}

#[test]
#[should_panic(expected = "Bound must be positive")]
fn next_int_between_inclusive_full_range() {
    LegacyRandomSource::new(1).next_int_between_inclusive(i32::MIN, i32::MAX);
}

#[test]
#[should_panic(expected = "Bound must be positive")]
fn next_int_range_overflowing_span() {
    LegacyRandomSource::new(1).next_int_range(-10, i32::MAX);
}

/// `numbers.txt`: JDK 25 `Double/Float.toString` keyed by raw bits.
#[test]
fn number_to_string() {
    let mut n = 0;
    for line in fixture("numbers.txt").lines() {
        let mut it = line.split(' ');
        let (kind, bits, want) = (it.next().unwrap(), it.next().unwrap(), it.next().unwrap());
        let got = if kind == "d" {
            number::double_to_string(f64::from_bits(u64::from_str_radix(bits, 16).unwrap()))
        } else {
            number::float_to_string(f32::from_bits(u32::from_str_radix(bits, 16).unwrap()))
        };
        assert_eq!(got, want, "{kind} {bits}");
        n += 1;
    }
    assert!(n > 8000);
}
