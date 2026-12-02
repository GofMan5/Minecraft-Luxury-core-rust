//! port: net.minecraft.world.level.levelgen.synth @26.3
//!
//! Vanilla-exact ImprovedNoise (Perlin), PerlinNoise (octaved), NormalNoise (DoublePerlin),
//! SimplexNoise, and BlendedNoise driven by `lux_jcompat::random`.

use lux_jcompat::mth;
use lux_jcompat::random::{PositionalRandomFactory, RandomSource, XoroshiroRandomSource};

const GRADIENT: [[f64; 3]; 16] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
    [1.0, 1.0, 0.0],
    [0.0, -1.0, 1.0],
    [-1.0, 1.0, 0.0],
    [0.0, -1.0, -1.0],
];

#[derive(Debug, Clone)]
pub struct ImprovedNoise {
    p: [u8; 256],
    pub xo: f64,
    pub yo: f64,
    pub zo: f64,
}

impl ImprovedNoise {
    pub fn new(rng: &mut dyn RandomSource) -> Self {
        let xo = rng.next_double() * 256.0;
        let yo = rng.next_double() * 256.0;
        let zo = rng.next_double() * 256.0;
        let mut p = [0u8; 256];
        for (i, slot) in p.iter_mut().enumerate() {
            *slot = i as u8;
        }
        for i in 0..256 {
            let j = rng.next_int_bounded((256 - i) as i32) as usize + i;
            p.swap(i, j);
        }
        Self { p, xo, yo, zo }
    }

    #[inline]
    fn p(&self, idx: i32) -> i32 {
        i32::from(self.p[(idx & 255) as usize])
    }

    #[inline]
    fn grad_dot(grad_idx: i32, x: f64, y: f64, z: f64) -> f64 {
        let g = GRADIENT[(grad_idx & 15) as usize];
        g[0] * x + g[1] * y + g[2] * z
    }

    pub fn noise(&self, x: f64, y: f64, z: f64) -> f64 {
        self.noise_y_scale(x, y, z, 0.0, 0.0)
    }

    pub fn noise_y_scale(&self, x: f64, y: f64, z: f64, y_scale: f64, y_max: f64) -> f64 {
        let xd = x + self.xo;
        let yd = y + self.yo;
        let zd = z + self.zo;
        let xi = mth::floor(xd);
        let yi = mth::floor(yd);
        let zi = mth::floor(zd);
        let xf = xd - f64::from(xi);
        let mut yf = yd - f64::from(yi);
        let zf = zd - f64::from(zi);

        let y_shift = if y_scale != 0.0 {
            let t = if y_max >= 0.0 && y_max < yf {
                y_max
            } else {
                yf
            };
            f64::from(mth::floor(t / y_scale + 1.0e-7)) * y_scale
        } else {
            0.0
        };
        yf -= y_shift;

        self.sample_and_lerp(xi, yi, zi, xf, yf, zf, yd - f64::from(yi))
    }

    #[allow(clippy::too_many_arguments)]
    fn sample_and_lerp(
        &self,
        xi: i32,
        yi: i32,
        zi: i32,
        xf: f64,
        yf: f64,
        zf: f64,
        y_fade_src: f64,
    ) -> f64 {
        let a = self.p(xi) + yi;
        let aa = self.p(a) + zi;
        let ab = self.p(a + 1) + zi;
        let b = self.p(xi + 1) + yi;
        let ba = self.p(b) + zi;
        let bb = self.p(b + 1) + zi;

        let g000 = Self::grad_dot(self.p(aa), xf, yf, zf);
        let g100 = Self::grad_dot(self.p(ba), xf - 1.0, yf, zf);
        let g010 = Self::grad_dot(self.p(ab), xf, yf - 1.0, zf);
        let g110 = Self::grad_dot(self.p(bb), xf - 1.0, yf - 1.0, zf);
        let g001 = Self::grad_dot(self.p(aa + 1), xf, yf, zf - 1.0);
        let g101 = Self::grad_dot(self.p(ba + 1), xf - 1.0, yf, zf - 1.0);
        let g011 = Self::grad_dot(self.p(ab + 1), xf, yf - 1.0, zf - 1.0);
        let g111 = Self::grad_dot(self.p(bb + 1), xf - 1.0, yf - 1.0, zf - 1.0);

        let u = smoothstep_f64(xf);
        let v = smoothstep_f64(y_fade_src);
        let w = smoothstep_f64(zf);
        lerp3_f64(u, v, w, g000, g100, g010, g110, g001, g101, g011, g111)
    }
}

#[inline]
pub fn smoothstep_f64(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub fn lerp3_f64(
    x: f64,
    y: f64,
    z: f64,
    c000: f64,
    c100: f64,
    c010: f64,
    c110: f64,
    c001: f64,
    c101: f64,
    c011: f64,
    c111: f64,
) -> f64 {
    mth::lerp(
        z,
        mth::lerp(y, mth::lerp(x, c000, c100), mth::lerp(x, c010, c110)),
        mth::lerp(y, mth::lerp(x, c001, c101), mth::lerp(x, c011, c111)),
    )
}

#[derive(Debug, Clone)]
struct ActiveOctave {
    noise: ImprovedNoise,
    amp: f64,
    in_factor: f64,
    val_factor: f64,
}

#[derive(Debug, Clone)]
pub struct PerlinNoise {
    active_octaves: Vec<ActiveOctave>,
    max_value: f64,
}

impl PerlinNoise {
    pub fn create(rng: &mut dyn RandomSource, first_octave: i32, amplitudes: &[f64]) -> Self {
        let len = amplitudes.len();
        let lowest = -first_octave;
        let mut levels = vec![None; len];
        let mut pos_factory: Option<PositionalRandomFactory> = None;

        if let Some((idx, &amp)) = amplitudes.iter().enumerate().next()
            && amp != 0.0
        {
            let _ = idx;
        }
        let _ = pos_factory.take();

        let factory = rng.fork_positional();
        for (i, &amp) in amplitudes.iter().enumerate() {
            if amp != 0.0 {
                let octave = first_octave + i as i32;
                let name = format!("octave_{octave}");
                let mut sub = factory.from_hash_of(&name);
                levels[i] = Some(ImprovedNoise::new(sub.as_mut()));
            }
        }

        let lowest_freq_input_factor = 2.0f64.powi(first_octave);
        let lowest_freq_value_factor =
            2.0f64.powi((len as i32) - 1) / (2.0f64.powi(len as i32) - 1.0);
        let _ = lowest;
        let max_value = Self::edge_value(&levels, amplitudes, lowest_freq_value_factor, 2.0);
        let mut in_factor = lowest_freq_input_factor;
        let mut val_factor = lowest_freq_value_factor;
        let mut active_octaves = Vec::with_capacity(len);
        for (lvl_opt, &amp) in levels.into_iter().zip(amplitudes.iter()) {
            if let Some(noise) = lvl_opt {
                active_octaves.push(ActiveOctave {
                    noise,
                    amp,
                    in_factor,
                    val_factor,
                });
            }
            in_factor *= 2.0;
            val_factor /= 2.0;
        }
        Self {
            active_octaves,
            max_value,
        }
    }

    fn edge_value(
        levels: &[Option<ImprovedNoise>],
        amplitudes: &[f64],
        lowest_val: f64,
        base: f64,
    ) -> f64 {
        let mut val_factor = lowest_val;
        let mut sum = 0.0;
        for (lvl, &amp) in levels.iter().zip(amplitudes.iter()) {
            if lvl.is_some() {
                sum += amp * base * val_factor;
            }
            val_factor /= 2.0;
        }
        sum
    }

    pub fn max_value(&self) -> f64 {
        self.max_value
    }

    #[inline]
    pub fn get_value(&self, x: f64, y: f64, z: f64) -> f64 {
        let mut sum = 0.0;
        if y == 0.0 {
            for oct in &self.active_octaves {
                let sample = oct.noise.noise(
                    Self::wrap(x * oct.in_factor),
                    0.0,
                    Self::wrap(z * oct.in_factor),
                );
                sum += oct.amp * sample * oct.val_factor;
            }
        } else {
            for oct in &self.active_octaves {
                let sample = oct.noise.noise(
                    Self::wrap(x * oct.in_factor),
                    Self::wrap(y * oct.in_factor),
                    Self::wrap(z * oct.in_factor),
                );
                sum += oct.amp * sample * oct.val_factor;
            }
        }
        sum
    }

    #[inline]
    pub fn wrap(v: f64) -> f64 {
        v - (mth::lfloor(v / 33_554_432.0 + 0.5) as f64) * 33_554_432.0
    }
}

#[derive(Debug, Clone)]
pub struct NormalNoise {
    pub value_factor: f64,
    pub first: PerlinNoise,
    pub second: PerlinNoise,
    pub max_value: f64,
}

impl NormalNoise {
    pub fn create(rng: &mut dyn RandomSource, first_octave: i32, amplitudes: &[f64]) -> Self {
        let first = PerlinNoise::create(rng, first_octave, amplitudes);
        let second = PerlinNoise::create(rng, first_octave, amplitudes);

        let mut min_nz = usize::MAX;
        let mut max_nz = 0usize;
        for (i, &a) in amplitudes.iter().enumerate() {
            if a != 0.0 {
                min_nz = min_nz.min(i);
                max_nz = max_nz.max(i);
            }
        }
        let expected_span = if min_nz <= max_nz {
            (max_nz - min_nz) as f64
        } else {
            0.0
        };
        let value_factor = (1.0 / 6.0) / (0.1 * (1.0 + 1.0 / (expected_span + 1.0)));
        let max_value = (first.max_value() + second.max_value()) * value_factor;
        Self {
            value_factor,
            first,
            second,
            max_value,
        }
    }

    pub fn from_seed(seed: i64, name: &str, first_octave: i32, amplitudes: &[f64]) -> Self {
        let mut r = XoroshiroRandomSource::new(seed);
        let factory = r.fork_positional();
        let mut sub = factory.from_hash_of(name);
        Self::create(sub.as_mut(), first_octave, amplitudes)
    }

    pub fn get_value(&self, x: f64, y: f64, z: f64) -> f64 {
        let x2 = x * 1.018_126_888_217_522_7;
        let y2 = y * 1.018_126_888_217_522_7;
        let z2 = z * 1.018_126_888_217_522_7;
        (self.first.get_value(x, y, z) + self.second.get_value(x2, y2, z2)) * self.value_factor
    }
}

#[derive(Debug, Clone)]
pub struct BlendedNoise {
    min_limit_noise: PerlinNoise,
    max_limit_noise: PerlinNoise,
    main_noise: PerlinNoise,
    xz_multiplier: f64,
    y_multiplier: f64,
    inv_xz_factor: f64,
    inv_y_factor: f64,
    smear_scale_multiplier: f64,
}

impl BlendedNoise {
    pub fn create(
        rng: &mut dyn RandomSource,
        xz_scale: f64,
        y_scale: f64,
        xz_factor: f64,
        y_factor: f64,
        smear_scale_multiplier: f64,
    ) -> Self {
        let ones16 = [1.0; 16];
        let ones8 = [1.0; 8];
        let min_limit_noise = PerlinNoise::create(rng, -15, &ones16);
        let max_limit_noise = PerlinNoise::create(rng, -15, &ones16);
        let main_noise = PerlinNoise::create(rng, -7, &ones8);
        Self {
            min_limit_noise,
            max_limit_noise,
            main_noise,
            xz_multiplier: 684.412 * xz_scale,
            y_multiplier: 684.412 * y_scale,
            inv_xz_factor: 1.0 / xz_factor.max(0.001),
            inv_y_factor: 1.0 / y_factor.max(0.001),
            smear_scale_multiplier,
        }
    }

    pub fn compute(&self, x: f64, y: f64, z: f64) -> f64 {
        let sx = x * self.xz_multiplier;
        let sy = y * self.y_multiplier;
        let sz = z * self.xz_multiplier;
        let main = self.main_noise.get_value(
            sx * self.inv_xz_factor,
            sy * self.inv_y_factor * self.smear_scale_multiplier,
            sz * self.inv_xz_factor,
        ) * 12.8
            + 0.5;
        let clamped = main.clamp(0.0, 1.0);
        let lo = self.min_limit_noise.get_value(sx, sy, sz);
        let hi = self.max_limit_noise.get_value(sx, sy, sz);
        mth::lerp(clamped, lo, hi) / 128.0
    }
}
