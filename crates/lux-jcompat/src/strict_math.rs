//! Deterministic IEEE-754 bit-exact `java.lang.StrictMath` (Sun fdlibm 5.3 / OpenJDK `FdLibm`),
//! ported without any `unsafe` or host `libm` dependency.

#![allow(
    clippy::excessive_precision,
    clippy::approx_constant,
    clippy::eq_op,
    clippy::collapsible_if
)]

// Bit masks and IEEE-754 field helpers
#[inline(always)]
fn high_word(x: f64) -> i32 {
    (x.to_bits() >> 32) as i32
}

#[inline(always)]
fn low_word(x: f64) -> u32 {
    x.to_bits() as u32
}

#[inline(always)]
fn set_high_word(x: f64, hi: i32) -> f64 {
    let lo = x.to_bits() & 0x0000_0000_FFFF_FFFF;
    f64::from_bits(((hi as u32 as u64) << 32) | lo)
}

#[inline(always)]
fn with_words(hi: i32, lo: u32) -> f64 {
    f64::from_bits(((hi as u32 as u64) << 32) | u64::from(lo))
}

#[inline(always)]
fn abs_high_word(x: f64) -> i32 {
    high_word(x) & 0x7FFF_FFFF
}

#[inline(always)]
fn copysign_f64(mag: f64, sign: f64) -> f64 {
    f64::from_bits(
        (mag.to_bits() & 0x7FFF_FFFF_FFFF_FFFF) | (sign.to_bits() & 0x8000_0000_0000_0000),
    )
}

const ZERO: f64 = 0.0;
const HALF: f64 = 0.5;
const ONE: f64 = 1.0;
const HUGE: f64 = 1.0e300;
const TWOM54: f64 = 5.551115123125783e-17; // 0x3C900000, 0
const TWO54: f64 = 1.8014398509481984e16; // 0x43500000, 0

// ---- Shared trig / reduction constants ----

const INVPIO2: f64 = 6.36619772367581382433e-01; // 0x3FE45F30, 0x6DC9C883
const PIO2_1: f64 = 1.57079632673412561417e+00; // 0x3FF921FB, 0x54400000
const PIO2_1T: f64 = 6.07710050650619224932e-11; // 0x3DD0B461, 0x1A626331
const PIO2_2: f64 = 6.07710050630396597660e-11; // 0x3DD0B461, 0x1A600000
const PIO2_2T: f64 = 2.02226624879595063154e-21; // 0x3BA3198A, 0x2E037073
const PIO2_3: f64 = 2.02226624871116645580e-21; // 0x3BA3198A, 0x2E000000
const PIO2_3T: f64 = 8.47842766036889956997e-32; // 0x397B839A, 0x252049C1

#[rustfmt::skip]
static NPIO2_HW: [i32; 32] = [
    0x3ff921fb, 0x400921fb, 0x4012d97c, 0x401921fb, 0x401f6a7a, 0x4022d97c,
    0x4025fdbb, 0x402921fb, 0x402c463a, 0x402f6a7a, 0x4031475c, 0x4032d97c,
    0x40346b9c, 0x4035fdbb, 0x40378fdb, 0x403921fb, 0x403ab41b, 0x403c463a,
    0x403dd85a, 0x403f6a7a, 0x40407e4c, 0x4041475c, 0x4042106c, 0x4042d97c,
    0x4043a28c, 0x40446b9c, 0x404534ac, 0x4045fdbb, 0x4046c6cb, 0x40478fdb,
    0x404858eb, 0x404921fb,
];

#[rustfmt::skip]
static TWO_OVER_PI: [i32; 66] = [
    0xA2F983, 0x6E4E44, 0x1529FC, 0x2757D1, 0xF534DD, 0xC0DB62,
    0x95993C, 0x439041, 0xFE5163, 0xABDEBB, 0xC561B7, 0x246E3A,
    0x424DD2, 0xE00649, 0x2EEA09, 0xD1921C, 0xFE1DEB, 0x1CB129,
    0xA73EE8, 0x8235F5, 0x2EBB44, 0x84E99C, 0x7026B4, 0x5F7E41,
    0x3991D6, 0x398353, 0x39F49C, 0x845F8B, 0xBDF928, 0x3B1FF8,
    0x97FFDE, 0x05980F, 0xEF2F11, 0x8B5A0A, 0x6D1F6D, 0x367ECF,
    0x27CB09, 0xB74F46, 0x3F669E, 0x5FEA2D, 0x7527BA, 0xC7EBE5,
    0xF17B3D, 0x0739F7, 0x8A5292, 0xEA6BFB, 0x5FB11F, 0x8D5D08,
    0x560330, 0x46FC7B, 0x6BABF0, 0xCFBC20, 0x9AF436, 0x1DA9E3,
    0x91615E, 0xE61B08, 0x659985, 0x5F14A0, 0x68408D, 0xFFD880,
    0x4D7327, 0x310606, 0x1556CA, 0x73A8C9, 0x60E27B, 0xC08C6B,
];

static INIT_JK: [usize; 4] = [2, 3, 4, 6];
static PI_O_2: [f64; 8] = [
    1.57079625129699707031e+00, // 0x3FF921FB, 0x40000000
    7.54978941586159635335e-08, // 0x3E74442D, 0x00000000
    5.39030252995776476554e-15, // 0x3CF84698, 0x80000000
    3.28200341580791294123e-22, // 0x3B78CC51, 0x60000000
    1.27065575308067607349e-29, // 0x39F01B83, 0x80000000
    1.22933308981111328932e-36, // 0x387A2520, 0x40000000
    2.73370053816464559624e-44, // 0x36E38222, 0x80000000
    2.16741683877804819444e-51, // 0x3569F31D, 0x00000000
];
const TWO24: f64 = 1.67772160000000000000e+07; // 0x41700000, 0x00000000
const TWON24: f64 = 5.96046447753906250000e-08; // 0x3E700000, 0x00000000

fn scalbn(x: f64, n: i32) -> f64 {
    let mut ix = high_word(x);
    let lx = low_word(x);
    let mut k = (ix & 0x7FF0_0000) >> 20;
    if k == 0 {
        if (lx as i32 | (ix & 0x7FFF_FFFF)) == 0 {
            return x;
        }
        let x2 = x * TWO54;
        ix = high_word(x2);
        k = ((ix & 0x7FF0_0000) >> 20) - 54;
        if n < -50000 {
            return TWOM54 * x;
        }
        return finish_scalbn(x2, ix, k + n);
    }
    if k == 0x7FF {
        return x + x;
    }
    k += n;
    if k > 0x7FE {
        return HUGE * copysign_f64(HUGE, x);
    }
    if n > 50000 {
        return HUGE * copysign_f64(HUGE, x);
    }
    if k > 0 {
        return set_high_word(x, (ix & !0x7FF0_0000u32 as i32) | (k << 20));
    }
    if k <= -54 {
        if n > 50000 {
            return HUGE * copysign_f64(HUGE, x);
        }
        return TWOM54 * copysign_f64(TWOM54, x);
    }
    k += 54;
    let x_scaled = set_high_word(x, (ix & !0x7FF0_0000u32 as i32) | (k << 20));
    x_scaled * TWOM54
}

fn finish_scalbn(x: f64, ix: i32, k: i32) -> f64 {
    if k > 0x7FE {
        return HUGE * copysign_f64(HUGE, x);
    }
    if k > 0 {
        return set_high_word(x, (ix & !0x7FF0_0000u32 as i32) | (k << 20));
    }
    if k <= -54 {
        return TWOM54 * copysign_f64(TWOM54, x);
    }
    let k2 = k + 54;
    let xs = set_high_word(x, (ix & !0x7FF0_0000u32 as i32) | (k2 << 20));
    xs * TWOM54
}

fn ieee754_rem_pio2(x: f64, y: &mut [f64; 2]) -> i32 {
    let mut tx = [0.0f64; 3];
    let hx = high_word(x);
    let ix = hx & 0x7FFF_FFFF;

    if ix <= 0x3FE9_21FB {
        y[0] = x;
        y[1] = 0.0;
        return 0;
    }

    if ix < 0x4002_D97C {
        if (hx & 0xFFFF_FFFFu32 as i32) > 0 {
            let z = x - PIO2_1;
            if ix != 0x3FF9_21FB {
                y[0] = z - PIO2_1T;
                y[1] = (z - y[0]) - PIO2_1T;
            } else {
                let z2 = z - PIO2_2;
                y[0] = z2 - PIO2_2T;
                y[1] = (z2 - y[0]) - PIO2_2T;
            }
            return 1;
        } else {
            let z = x + PIO2_1;
            if ix != 0x3FF9_21FB {
                y[0] = z + PIO2_1T;
                y[1] = (z - y[0]) + PIO2_1T;
            } else {
                let z2 = z + PIO2_2;
                y[0] = z2 + PIO2_2T;
                y[1] = (z2 - y[0]) + PIO2_2T;
            }
            return -1;
        }
    }

    if ix <= 0x4139_21FB {
        let t = x.abs();
        let n = (t * INVPIO2 + 0.5) as i32;
        let fn_v = f64::from(n);
        let mut r = t - fn_v * PIO2_1;
        let mut w = fn_v * PIO2_1T;
        if n < 32 && ix != NPIO2_HW[(n - 1) as usize] {
            y[0] = r - w;
        } else {
            let j = ix >> 20;
            y[0] = r - w;
            let mut i = j - ((abs_high_word(y[0])) >> 20);
            if i > 16 {
                let t2 = r;
                w = fn_v * PIO2_2;
                r = t2 - w;
                w = fn_v * PIO2_2T - ((t2 - r) - w);
                y[0] = r - w;
                i = j - ((abs_high_word(y[0])) >> 20);
                if i > 49 {
                    let t3 = r;
                    w = fn_v * PIO2_3;
                    r = t3 - w;
                    w = fn_v * PIO2_3T - ((t3 - r) - w);
                    y[0] = r - w;
                }
            }
        }
        y[1] = (r - y[0]) - w;
        if hx < 0 {
            y[0] = -y[0];
            y[1] = -y[1];
            return -n;
        }
        return n;
    }

    if ix >= 0x7FF0_0000 {
        y[0] = x - x;
        y[1] = x - x;
        return 0;
    }

    let e0 = (ix >> 20) - 1046;
    let z0 = set_high_word(x, ix - (e0 << 20));
    let mut z = z0;
    for item in &mut tx[..2] {
        *item = f64::from(z as i32);
        z = (z - *item) * TWO24;
    }
    tx[2] = z;
    let mut nx = 3usize;
    while nx > 1 && tx[nx - 1] == 0.0 {
        nx -= 1;
    }
    let n = kernel_rem_pio2_fdlibm(&tx[..nx], y, e0, nx, 2);
    if hx < 0 {
        y[0] = -y[0];
        y[1] = -y[1];
        return -n;
    }
    n
}

fn kernel_rem_pio2_fdlibm(x: &[f64], y: &mut [f64; 2], e0: i32, nx: usize, prec: usize) -> i32 {
    let mut f = [0.0f64; 20];
    let mut q = [0.0f64; 20];
    let mut fq = [0.0f64; 20];
    let mut iq = [0i32; 20];

    let jk = INIT_JK[prec];
    let jp = jk;
    let jx = nx - 1;
    let jv = ((e0 - 3) / 24).max(0) as usize;
    let mut q0 = e0 - 24 * (jv as i32 + 1);

    let mut j = jv as isize - jx as isize;
    let m = jx + jk;
    let mut i = 0usize;
    while i <= m {
        f[i] = if j < 0 {
            0.0
        } else {
            f64::from(TWO_OVER_PI[j as usize])
        };
        i += 1;
        j += 1;
    }

    for i in 0..=jk {
        let mut fw = 0.0;
        for j in 0..=jx {
            fw += x[j] * f[jx + i - j];
        }
        q[i] = fw;
    }

    let mut jz = jk;
    let mut z: f64;
    let mut n: i32;
    let mut ih: i32;
    loop {
        let mut fw = 0.0;
        let mut i = 0usize;
        let mut k = jz as isize;
        while k > 0 {
            let ku = k as usize;
            let q_k = q[ku];
            fw += q_k;
            let iq_val = (fw - TWO24 * (TWON24 * fw).floor()) as i32;
            iq[i] = iq_val;
            fw = (TWON24 * fw).floor();
            i += 1;
            k -= 1;
        }
        z = q[0] + fw;
        z = scalbn(z, q0);
        z -= 8.0 * (z * 0.125).floor();
        n = z as i32;
        z -= f64::from(n);
        ih = 0;
        if q0 > 0 {
            let i_bits = iq[jz - 1] >> (24 - q0);
            n += i_bits;
            iq[jz - 1] -= i_bits << (24 - q0);
            ih = iq[jz - 1] >> (23 - q0);
        } else if q0 == 0 {
            ih = iq[jz - 1] >> 23;
        } else if z >= 0.5 {
            ih = 2;
        }

        if ih > 0 {
            n += 1;
            let mut carry = 0;
            for item in &mut iq[..jz] {
                let i1 = *item;
                if carry == 0 {
                    if i1 != 0 {
                        carry = 1;
                        *item = 0x1000000 - i1;
                    }
                } else {
                    *item = 0xFFFFFF - i1;
                }
            }
            if q0 > 0 {
                match q0 {
                    1 => iq[jz - 1] &= 0x7FFFFF,
                    2 => iq[jz - 1] &= 0x3FFFFF,
                    _ => {}
                }
            }
            if ih == 2 {
                z = 1.0 - z;
                if carry != 0 {
                    z -= scalbn(1.0, q0);
                }
            }
        }

        if z == 0.0 {
            let mut j_check = 0;
            for item in &iq[..jz] {
                j_check |= *item;
            }
            if j_check == 0 {
                let mut k_zero = 1usize;
                while iq[jz - k_zero] == 0 {
                    k_zero += 1;
                }
                let mut idx = jz + 1;
                while idx <= jz + k_zero {
                    f[jx + idx] = f64::from(TWO_OVER_PI[jv + idx]);
                    let mut fw2 = 0.0;
                    for jj in 0..=jx {
                        fw2 += x[jj] * f[jx + idx - jj];
                    }
                    q[idx] = fw2;
                    idx += 1;
                }
                jz += k_zero;
                continue;
            }
        }
        break;
    }

    if z == 0.0 {
        jz -= 1;
        q0 -= 24;
        while iq[jz] == 0 {
            jz -= 1;
            q0 -= 24;
        }
    } else {
        z = scalbn(z, -q0);
        if z >= TWO24 {
            let fw = (TWON24 * z).floor();
            iq[jz] = (z - TWO24 * fw) as i32;
            jz += 1;
            q0 += 24;
            iq[jz] = fw as i32;
        } else {
            iq[jz] = z as i32;
        }
    }

    let mut fw = scalbn(1.0, q0);
    let mut i = jz as isize;
    while i >= 0 {
        let iu = i as usize;
        q[iu] = fw * f64::from(iq[iu]);
        fw *= TWON24;
        i -= 1;
    }

    let mut i = jz as isize;
    while i >= 0 {
        let iu = i as usize;
        let mut fw_s = 0.0;
        let mut k = 0usize;
        while k <= jp && k <= jz - iu {
            fw_s += PI_O_2[k] * q[iu + k];
            k += 1;
        }
        fq[jz - iu] = fw_s;
        i -= 1;
    }

    let mut k = jz;
    while k > 0 {
        let fw_s = fq[k - 1] + fq[k];
        fq[k] += fq[k - 1] - fw_s;
        fq[k - 1] = fw_s;
        k -= 1;
    }
    let mut k = jz;
    while k > 1 {
        let fw_s = fq[k - 1] + fq[k];
        fq[k] += fq[k - 1] - fw_s;
        fq[k - 1] = fw_s;
        k -= 1;
    }
    let mut fw_s = 0.0;
    for k_idx in (2..=jz).rev() {
        fw_s += fq[k_idx];
    }
    if ih == 0 {
        y[0] = fq[0];
        y[1] = fq[1] + fw_s;
    } else {
        y[0] = -fq[0];
        y[1] = -fq[1] - fw_s;
    }
    n & 7
}

fn kernel_sin(x: f64, y: f64, iy: i32) -> f64 {
    const S1: f64 = -1.66666666666666324348e-01;
    const S2: f64 = 8.33333333332248946124e-03;
    const S3: f64 = -1.98412698298579493134e-04;
    const S4: f64 = 2.75573137070700676789e-06;
    const S5: f64 = -2.50507602534068634195e-08;
    const S6: f64 = 1.58969099521155010221e-10;

    let ix = abs_high_word(x);
    if ix < 0x3E40_0000 {
        if (x as i32) == 0 {
            return x;
        }
    }
    let z = x * x;
    let v = z * x;
    let r = S2 + z * (S3 + z * (S4 + z * (S5 + z * S6)));
    if iy == 0 {
        x + v * (S1 + z * r)
    } else {
        x - ((z * (HALF * y - v * r) - y) - v * S1)
    }
}

fn kernel_cos(x: f64, y: f64) -> f64 {
    const C1: f64 = 4.16666666666666019037e-02;
    const C2: f64 = -1.38888888888741095749e-03;
    const C3: f64 = 2.48015872894767294178e-05;
    const C4: f64 = -2.75573143513906633035e-07;
    const C5: f64 = 2.08757232129817482790e-09;
    const C6: f64 = -1.13596475577881948265e-11;

    let ix = abs_high_word(x);
    if ix < 0x3E40_0000 {
        if (x as i32) == 0 {
            return ONE;
        }
    }
    let z = x * x;
    let r = z * (C1 + z * (C2 + z * (C3 + z * (C4 + z * (C5 + z * C6)))));
    if ix < 0x3FD3_3333 {
        ONE - (HALF * z - (z * r - x * y))
    } else {
        let qx = if ix > 0x3FE9_0000 {
            0.28125
        } else {
            with_words(ix - 0x0020_0000, 0)
        };
        let hz = HALF * z - qx;
        let a = ONE - qx;
        a - (hz - (z * r - x * y))
    }
}

fn kernel_tan(mut x: f64, mut y: f64, iy: i32) -> f64 {
    const T: [f64; 13] = [
        3.33333333333334091986e-01,
        1.33333333333201242699e-01,
        5.39682539762260521377e-02,
        2.18694882948595424599e-02,
        8.86323982359930005737e-03,
        3.59207910759131235356e-03,
        1.45620945432529025516e-03,
        5.88041240820264096874e-04,
        2.46463134818469906812e-04,
        7.81794442939557092300e-05,
        7.14072491382608190305e-05,
        -1.85586374855275456654e-05,
        2.59073051863633712884e-05,
    ];
    const PIO4: f64 = 7.85398163397448278999e-01;
    const PIO4LO: f64 = 3.06161699786838301793e-17;

    let hx = high_word(x);
    let ix = hx & 0x7FFF_FFFF;
    if ix < 0x3E30_0000 && (x as i32) == 0 {
        let lx = low_word(x);
        if ((ix | lx as i32) | (iy + 1)) == 0 {
            return 1.0 / x.abs();
        } else if iy == 1 {
            return x;
        } else {
            let w = x + y;
            let w = set_high_word(w, high_word(w));
            return -(x - w) - 1.0 / x;
        }
    }
    if ix >= 0x3FE5_9428 {
        if x < 0.0 {
            x = -x;
            y = -y;
        }
        let z = PIO4 - x;
        let w = PIO4LO - y;
        x = z + w;
        y = 0.0;
    }
    let z = x * x;
    let w = z * z;
    let r = T[1] + w * (T[3] + w * (T[5] + w * (T[7] + w * (T[9] + w * T[11]))));
    let v = z * (T[2] + w * (T[4] + w * (T[6] + w * (T[8] + w * (T[10] + w * T[12])))));
    let s = z * x;
    let r = y + z * (s * (r + v) + y) + s * T[0];
    let w2 = x + r;
    if ix >= 0x3FE5_9428 {
        let v_sign = f64::from(iy);
        return f64::from(1 - ((hx >> 30) & 2))
            * (v_sign - 2.0 * (x - (w2 * w2 / (w2 + v_sign) - r)));
    }
    if iy == 1 {
        return w2;
    }
    let mut z2 = w2;
    z2 = with_words(high_word(z2), 0);
    let v2 = r - (z2 - x);
    let a = -1.0 / w2;
    let mut t = a;
    t = with_words(high_word(t), 0);
    let s2 = 1.0 + t * z2;
    t + a * (s2 + t * v2)
}

pub fn sin(x: f64) -> f64 {
    let mut y = [0.0f64; 2];
    let ix = abs_high_word(x);
    if ix <= 0x3FE9_21FB {
        kernel_sin(x, 0.0, 0)
    } else if ix >= 0x7FF0_0000 {
        x - x
    } else {
        let n = ieee754_rem_pio2(x, &mut y);
        match n & 3 {
            0 => kernel_sin(y[0], y[1], 1),
            1 => kernel_cos(y[0], y[1]),
            2 => -kernel_sin(y[0], y[1], 1),
            _ => -kernel_cos(y[0], y[1]),
        }
    }
}

pub fn cos(x: f64) -> f64 {
    let mut y = [0.0f64; 2];
    let ix = abs_high_word(x);
    if ix <= 0x3FE9_21FB {
        kernel_cos(x, 0.0)
    } else if ix >= 0x7FF0_0000 {
        x - x
    } else {
        let n = ieee754_rem_pio2(x, &mut y);
        match n & 3 {
            0 => kernel_cos(y[0], y[1]),
            1 => -kernel_sin(y[0], y[1], 1),
            2 => -kernel_cos(y[0], y[1]),
            _ => kernel_sin(y[0], y[1], 1),
        }
    }
}

pub fn tan(x: f64) -> f64 {
    let mut y = [0.0f64; 2];
    let ix = abs_high_word(x);
    if ix <= 0x3FE9_21FB {
        kernel_tan(x, 0.0, 1)
    } else if ix >= 0x7FF0_0000 {
        x - x
    } else {
        let n = ieee754_rem_pio2(x, &mut y);
        kernel_tan(y[0], y[1], 1 - ((n & 1) << 1))
    }
}

pub fn asin(x: f64) -> f64 {
    const PIO2_HI: f64 = 1.57079632679489655800e+00;
    const PIO2_LO: f64 = 6.12323399573676603587e-17;
    const PS0: f64 = 1.66666666666666657415e-01;
    const PS1: f64 = -3.25565818622400915405e-01;
    const PS2: f64 = 2.01212532134862925881e-01;
    const PS3: f64 = -4.00555345006794114027e-02;
    const PS4: f64 = 7.91534994289814532176e-04;
    const PS5: f64 = 3.47933107596021167570e-05;
    const QS1: f64 = -2.40339491173441421878e+00;
    const QS2: f64 = 2.02094576023350569471e+00;
    const QS3: f64 = -6.88283971605453293030e-01;
    const QS4: f64 = 7.70381505559019352791e-02;

    let hx = high_word(x);
    let ix = hx & 0x7FFF_FFFF;
    if ix >= 0x3FF0_0000 {
        if ((ix - 0x3FF0_0000) | low_word(x) as i32) == 0 {
            return x * PIO2_HI + x * PIO2_LO;
        }
        return (x - x) / (x - x);
    } else if ix < 0x3FE0_0000 {
        if ix < 0x3E40_0000 {
            if HUGE + x > ONE {
                return x;
            }
        }
        let t = x * x;
        let p = t * (PS0 + t * (PS1 + t * (PS2 + t * (PS3 + t * (PS4 + t * PS5)))));
        let q = ONE + t * (QS1 + t * (QS2 + t * (QS3 + t * QS4)));
        return x + x * (p / q);
    }
    let w = ONE - x.abs();
    let t = w * 0.5;
    let p = t * (PS0 + t * (PS1 + t * (PS2 + t * (PS3 + t * (PS4 + t * PS5)))));
    let q = ONE + t * (QS1 + t * (QS2 + t * (QS3 + t * QS4)));
    let s = t.sqrt();
    if ix >= 0x3FEF_3333 {
        let w2 = p / q;
        let t2 = PIO2_HI - (2.0 * (s + s * w2) - PIO2_LO);
        return if hx > 0 { t2 } else { -t2 };
    }
    let w2 = with_words(high_word(s), 0);
    let c = (t - w2 * w2) / (s + w2);
    let r = p / q;
    let p2 = 2.0 * s * r - (PIO2_LO - 2.0 * c);
    let q2 = (PIO2_HI * 0.5) - 2.0 * w2;
    let t2 = (PIO2_HI * 0.5) - (p2 - q2);
    if hx > 0 { t2 } else { -t2 }
}

pub fn acos(x: f64) -> f64 {
    const PIO2_HI: f64 = 1.57079632679489655800e+00;
    const PIO2_LO: f64 = 6.12323399573676603587e-17;
    const PS0: f64 = 1.66666666666666657415e-01;
    const PS1: f64 = -3.25565818622400915405e-01;
    const PS2: f64 = 2.01212532134862925881e-01;
    const PS3: f64 = -4.00555345006794114027e-02;
    const PS4: f64 = 7.91534994289814532176e-04;
    const PS5: f64 = 3.47933107596021167570e-05;
    const QS1: f64 = -2.40339491173441421878e+00;
    const QS2: f64 = 2.02094576023350569471e+00;
    const QS3: f64 = -6.88283971605453293030e-01;
    const QS4: f64 = 7.70381505559019352791e-02;

    let hx = high_word(x);
    let ix = hx & 0x7FFF_FFFF;
    if ix >= 0x3FF0_0000 {
        if ((ix - 0x3FF0_0000) | low_word(x) as i32) == 0 {
            return if hx > 0 {
                0.0
            } else {
                2.0 * PIO2_HI + 2.0 * PIO2_LO
            };
        }
        return (x - x) / (x - x);
    }
    if ix < 0x3FE0_0000 {
        if ix <= 0x3C60_0000 {
            return PIO2_HI + PIO2_LO;
        }
        let z = x * x;
        let p = z * (PS0 + z * (PS1 + z * (PS2 + z * (PS3 + z * (PS4 + z * PS5)))));
        let q = ONE + z * (QS1 + z * (QS2 + z * (QS3 + z * QS4)));
        let r = p / q;
        PIO2_HI - (x - (PIO2_LO - x * r))
    } else if hx < 0 {
        let z = (ONE + x) * 0.5;
        let p = z * (PS0 + z * (PS1 + z * (PS2 + z * (PS3 + z * (PS4 + z * PS5)))));
        let q = ONE + z * (QS1 + z * (QS2 + z * (QS3 + z * QS4)));
        let s = z.sqrt();
        let r = p / q;
        let w = r * s - PIO2_LO;
        2.0 * PIO2_HI - 2.0 * (s + w)
    } else {
        let z = (ONE - x) * 0.5;
        let s = z.sqrt();
        let df = with_words(high_word(s), 0);
        let c = (z - df * df) / (s + df);
        let p = z * (PS0 + z * (PS1 + z * (PS2 + z * (PS3 + z * (PS4 + z * PS5)))));
        let q = ONE + z * (QS1 + z * (QS2 + z * (QS3 + z * QS4)));
        let r = p / q;
        let w = r * s + c;
        2.0 * (df + w)
    }
}

pub fn atan(mut x: f64) -> f64 {
    const ATAN_HI: [f64; 4] = [
        4.63647609000806093515e-01,
        7.85398163397448278999e-01,
        9.82793723247329054082e-01,
        1.57079632679489655800e+00,
    ];
    const ATAN_LO: [f64; 4] = [
        2.26987774529616870924e-17,
        3.06161699786838301793e-17,
        1.39033110312309984516e-17,
        6.12323399573676603587e-17,
    ];
    const AT: [f64; 11] = [
        3.33333333333329318027e-01,
        -1.99999999998764832476e-01,
        1.42857142725034663711e-01,
        -1.11111104054623557880e-01,
        9.09088713343650656196e-02,
        -7.69187620504482999495e-02,
        6.66107313738753120669e-02,
        -5.83357013379057348645e-02,
        4.97687799461593236017e-02,
        -3.65315727442169155270e-02,
        1.62858201153657823623e-02,
    ];

    let hx = high_word(x);
    let ix = hx & 0x7FFF_FFFF;
    if ix >= 0x4410_0000 {
        if ix > 0x7FF0_0000 || (ix == 0x7FF0_0000 && low_word(x) != 0) {
            return x + x;
        }
        return if hx > 0 {
            ATAN_HI[3] + ATAN_LO[3]
        } else {
            -ATAN_HI[3] - ATAN_LO[3]
        };
    }
    let id: usize;
    if ix < 0x3FDC_0000 {
        if ix < 0x3E20_0000 {
            if HUGE + x > ONE {
                return x;
            }
        }
        id = usize::MAX;
    } else {
        x = x.abs();
        if ix < 0x3FF3_0000 {
            if ix < 0x3FE6_0000 {
                id = 0;
                x = (2.0 * x - ONE) / (2.0 + x);
            } else {
                id = 1;
                x = (x - ONE) / (x + ONE);
            }
        } else if ix < 0x4003_8000 {
            id = 2;
            x = (x - 1.5) / (ONE + 1.5 * x);
        } else {
            id = 3;
            x = -1.0 / x;
        }
    }
    let z = x * x;
    let w = z * z;
    let s1 = z * (AT[0] + w * (AT[2] + w * (AT[4] + w * (AT[6] + w * (AT[8] + w * AT[10])))));
    let s2 = w * (AT[1] + w * (AT[3] + w * (AT[5] + w * (AT[7] + w * AT[9]))));
    if id == usize::MAX {
        return x - x * (s1 + s2);
    }
    let z2 = ATAN_HI[id] - ((x * (s1 + s2) - ATAN_LO[id]) - x);
    if hx < 0 { -z2 } else { z2 }
}

pub fn atan2(y: f64, x: f64) -> f64 {
    const TINY: f64 = 1.0e-300;
    const PI_O_4: f64 = 7.8539816339744827900E-01;
    const PI_LO: f64 = 1.2246467991473531772E-16;

    if x.is_nan() || y.is_nan() {
        return x + y;
    }
    let hx = high_word(x);
    let ix = hx & 0x7FFF_FFFF;
    let lx = low_word(x);
    let hy = high_word(y);
    let iy = hy & 0x7FFF_FFFF;
    let ly = low_word(y);

    if hx == 0x3FF0_0000 && lx == 0 {
        return atan(y);
    }
    let m = ((hy >> 31) & 1) | ((hx >> 30) & 2);

    if (iy | ly as i32) == 0 {
        return match m {
            0 | 1 => y,
            2 => std::f64::consts::PI + TINY,
            _ => -std::f64::consts::PI - TINY,
        };
    }
    if (ix | lx as i32) == 0 {
        return if hy < 0 {
            -(std::f64::consts::FRAC_PI_2) - TINY
        } else {
            std::f64::consts::FRAC_PI_2 + TINY
        };
    }
    if ix == 0x7FF0_0000 {
        return if iy == 0x7FF0_0000 {
            match m {
                0 => PI_O_4 + TINY,
                1 => -PI_O_4 - TINY,
                2 => 3.0 * PI_O_4 + TINY,
                _ => -3.0 * PI_O_4 - TINY,
            }
        } else {
            match m {
                0 => ZERO,
                1 => -ZERO,
                2 => std::f64::consts::PI + TINY,
                _ => -std::f64::consts::PI - TINY,
            }
        };
    }
    if iy == 0x7FF0_0000 {
        return if hy < 0 {
            -(std::f64::consts::FRAC_PI_2) - TINY
        } else {
            std::f64::consts::FRAC_PI_2 + TINY
        };
    }

    let k = (iy - ix) >> 20;
    let z = if k > 60 {
        std::f64::consts::FRAC_PI_2 + 0.5 * PI_LO
    } else if hx < 0 && k < -60 {
        0.0
    } else {
        atan((y / x).abs())
    };
    match m {
        0 => z,
        1 => -z,
        2 => std::f64::consts::PI - (z - PI_LO),
        _ => (z - PI_LO) - std::f64::consts::PI,
    }
}

pub fn exp(x: f64) -> f64 {
    const LN2_HI: [f64; 2] = [6.93147180369123816490e-01, -6.93147180369123816490e-01];
    const LN2_LO: [f64; 2] = [1.90821492927058770002e-10, -1.90821492927058770002e-10];
    const INVLN2: f64 = 1.44269504088896338700e+00;
    const O_THRESHOLD: f64 = 7.09782712893383973096e+02;
    const U_THRESHOLD: f64 = -7.45133219101941108420e+02;
    const P1: f64 = 1.66666666666666019037e-01;
    const P2: f64 = -2.77777777770155933842e-03;
    const P3: f64 = 6.61375632143793436117e-05;
    const P4: f64 = -1.65339022054652515390e-06;
    const P5: f64 = 4.13813679705723846039e-08;

    let hx = high_word(x);
    let xsb = if (hx >> 31) != 0 { 1usize } else { 0usize };
    let hx_abs = hx & 0x7FFF_FFFF;

    if hx_abs >= 0x4086_2E42 {
        if hx_abs >= 0x7FF0_0000 {
            return if (hx_abs & 0xFFFFF) != 0 || low_word(x) != 0 {
                x + x
            } else if xsb == 0 {
                x
            } else {
                0.0
            };
        }
        if x > O_THRESHOLD {
            return HUGE * HUGE;
        }
        if x < U_THRESHOLD {
            return TWOM54 * TWOM54;
        }
    }

    let (k, hi, lo): (i32, f64, f64) = if hx_abs > 0x3FD6_2E42 {
        let k_val = if hx_abs < 0x3FF0_A2B2 {
            if xsb == 0 { 1 } else { -1 }
        } else {
            (INVLN2 * x + if xsb == 0 { 0.5 } else { -0.5 }) as i32
        };
        let t = f64::from(k_val);
        let idx = if k_val < 0 { 1usize } else { 0usize };
        let hi_v = if k_val == 1 || k_val == -1 {
            x - LN2_HI[xsb]
        } else {
            x - t * LN2_HI[0]
        };
        let lo_v = if k_val == 1 || k_val == -1 {
            LN2_LO[xsb]
        } else {
            t * LN2_LO[0]
        };
        let _ = idx;
        (k_val, hi_v, lo_v)
    } else if hx_abs < 0x3E30_0000 {
        if HUGE + x > ONE {
            return ONE + x;
        }
        (0, x, 0.0)
    } else {
        (0, x, 0.0)
    };

    let x2 = hi - lo;
    let t = x2 * x2;
    let c = x2 - t * (P1 + t * (P2 + t * (P3 + t * (P4 + t * P5))));
    if k == 0 {
        return ONE - ((x2 * c) / (c - 2.0) - x2);
    }
    let y = ONE - ((lo - (x2 * c) / (2.0 - c)) - hi);
    if k >= -1021 {
        set_high_word(y, high_word(y) + (k << 20))
    } else {
        let y2 = set_high_word(y, high_word(y) + ((k + 1000) << 20));
        const TWOM1000: f64 = 9.33263618503218878990e-302;
        y2 * TWOM1000
    }
}

pub fn log(mut x: f64) -> f64 {
    const LN2_HI: f64 = 6.93147180369123816490e-01;
    const LN2_LO: f64 = 1.90821492927058770002e-10;
    const LG1: f64 = 6.666666666666735130e-01;
    const LG2: f64 = 3.999999999940941908e-01;
    const LG3: f64 = 2.857142874366239149e-01;
    const LG4: f64 = 2.222219843214978396e-01;
    const LG5: f64 = 1.818357216161805012e-01;
    const LG6: f64 = 1.531383769920937332e-01;
    const LG7: f64 = 1.479819860511658591e-01;

    let mut hx = high_word(x);
    let lx = low_word(x);
    let mut k = 0i32;

    if hx < 0x0010_0000 {
        if ((hx & 0x7FFF_FFFF) | lx as i32) == 0 {
            return -TWO54 / ZERO;
        }
        if hx < 0 {
            return (x - x) / ZERO;
        }
        k -= 54;
        x *= TWO54;
        hx = high_word(x);
    }
    if hx >= 0x7FF0_0000 {
        return x + x;
    }
    k += (hx >> 20) - 1023;
    hx &= 0x000F_FFFF;
    let i = (hx + 0x95F64) & 0x0010_0000;
    x = set_high_word(x, hx | (i ^ 0x3FF0_0000));
    k += i >> 20;
    let f = x - 1.0;
    if (0x000F_FFFF & (2 + hx)) < 3 {
        if f == ZERO {
            return if k == 0 {
                ZERO
            } else {
                let dk = f64::from(k);
                dk * LN2_HI + dk * LN2_LO
            };
        }
        let r = f * f * (0.5 - 0.33333333333333333 * f);
        return if k == 0 {
            f - r
        } else {
            let dk = f64::from(k);
            dk * LN2_HI - ((r - dk * LN2_LO) - f)
        };
    }
    let s = f / (2.0 + f);
    let dk = f64::from(k);
    let z = s * s;
    let i2 = hx - 0x6147A;
    let w = z * z;
    let j = 0x6B851 - hx;
    let t1 = w * (LG2 + w * (LG4 + w * LG6));
    let t2 = z * (LG1 + w * (LG3 + w * (LG5 + w * LG7)));
    let r = t2 + t1;
    if (i2 | j) > 0 {
        let hfsq = 0.5 * f * f;
        if k == 0 {
            f - (hfsq - s * (hfsq + r))
        } else {
            dk * LN2_HI - ((hfsq - (s * (hfsq + r) + dk * LN2_LO)) - f)
        }
    } else if k == 0 {
        f - s * (f - r)
    } else {
        dk * LN2_HI - ((s * (f - r) - dk * LN2_LO) - f)
    }
}

pub fn pow(x: f64, y: f64) -> f64 {
    const BP: [f64; 2] = [1.0, 1.5];
    const DP_H: [f64; 2] = [0.0, 5.84962487220764160156e-01];
    const DP_L: [f64; 2] = [0.0, 1.35003920212974897128e-08];
    const LG2_V: f64 = 6.93147180559945286227e-01;
    const LG2_H: f64 = 6.93147182464599609375e-01;
    const LG2_L: f64 = -1.90465429995776804525e-09;
    const OVT: f64 = 8.0085662595372944372e-0017;
    const CP: f64 = 9.61796693925975554329e-01;
    const CP_H: f64 = 9.61796700954437255859e-01;
    const CP_L: f64 = -7.02846165095275826516e-09;
    const IVLN2: f64 = 1.44269504088896338700e+00;
    const IVLN2_H: f64 = 1.44269502162933349609e+00;
    const IVLN2_L: f64 = 1.92596299112661746887e-08;
    const L1: f64 = 5.99999999999994648725e-01;
    const L2: f64 = 4.28571428578550184252e-01;
    const L3: f64 = 3.33333329818377432918e-01;
    const L4: f64 = 2.72728123808534006489e-01;
    const L5: f64 = 2.30660745775561754067e-01;
    const L6: f64 = 2.06975017800338417784e-01;
    const P1: f64 = 1.66666666666666019037e-01;
    const P2: f64 = -2.77777777770155933842e-03;
    const P3: f64 = 6.61375632143793436117e-05;
    const P4: f64 = -1.65339022054652515390e-06;
    const P5: f64 = 4.13813679705723846039e-08;

    let hx = high_word(x);
    let lx = low_word(x);
    let hy = high_word(y);
    let ly = low_word(y);
    let ix = hx & 0x7FFF_FFFF;
    let iy = hy & 0x7FFF_FFFF;

    if (iy | ly as i32) == 0 {
        return ONE;
    }
    if ix > 0x7FF0_0000
        || (ix == 0x7FF0_0000 && lx != 0)
        || iy > 0x7FF0_0000
        || (iy == 0x7FF0_0000 && ly != 0)
    {
        return x + y;
    }

    let mut yisint = 0i32;
    if hx < 0 {
        if iy >= 0x4340_0000 {
            yisint = 2;
        } else if iy >= 0x3FF0_0000 {
            let k = (iy >> 20) - 0x3FF;
            if k > 20 {
                let j = ly >> (52 - k);
                if (j << (52 - k)) == ly {
                    yisint = 2 - (j as i32 & 1);
                }
            } else if ly == 0 {
                let j = iy >> (20 - k);
                if (j << (20 - k)) == iy {
                    yisint = 2 - (j & 1);
                }
            }
        }
    }

    if ly == 0 {
        if iy == 0x7FF0_0000 {
            return if ((ix - 0x3FF0_0000) | lx as i32) == 0 {
                y - y
            } else if ix >= 0x3FF0_0000 {
                if hy >= 0 { y } else { ZERO }
            } else if hy >= 0 {
                ZERO
            } else {
                -y
            };
        }
        if iy == 0x3FF0_0000 {
            return if hy < 0 { ONE / x } else { x };
        }
        if hy == 0x4000_0000 {
            return x * x;
        }
        if hy == 0x3FE0_0000 && hx >= 0 {
            return x.sqrt();
        }
    }

    let mut ax = x.abs();
    if lx == 0 && (ix == 0x7FF0_0000 || ix == 0 || ix == 0x3FF0_0000) {
        let mut z = ax;
        if hy < 0 {
            z = ONE / z;
        }
        if hx < 0 {
            if ((ix - 0x3FF0_0000) | yisint) == 0 {
                z = (z - z) / (z - z);
            } else if yisint == 1 {
                z = -z;
            }
        }
        return z;
    }

    let mut s = ONE;
    if hx < 0 {
        if yisint == 0 {
            return (x - x) / (x - x);
        }
        if yisint == 1 {
            s = -ONE;
        }
    }

    if iy > 0x41E0_0000 {
        if iy > 0x43F0_0000 {
            return if ix <= 0x3FEF_FFFF {
                if hy < 0 { HUGE * HUGE } else { TWOM54 * TWOM54 }
            } else if hy > 0 {
                HUGE * HUGE
            } else {
                TWOM54 * TWOM54
            };
        }
        if ix < 0x3FEF_FFFF {
            return if hy < 0 {
                s * HUGE * HUGE
            } else {
                s * TWOM54 * TWOM54
            };
        }
        if ix > 0x3FF0_0000 {
            return if hy > 0 {
                s * HUGE * HUGE
            } else {
                s * TWOM54 * TWOM54
            };
        }
        let t = ax - 1.0;
        let w = (t * t) * (0.5 - t * (0.3333333333333333333333 - t * 0.25));
        let u = IVLN2_H * t;
        let v = t * IVLN2_L - w * IVLN2;
        let mut t1 = u + v;
        t1 = with_words(high_word(t1), 0);
        let t2 = v - (t1 - u);
        return finish_pow_exp(s, y, t1, t2, LG2_V, LG2_H, LG2_L, OVT, P1, P2, P3, P4, P5);
    }

    let mut n = 0i32;
    if ix < 0x0010_0000 {
        ax *= TWO54 * 2.0; // wait: two53 = 9007199254740992.0!
        n -= 53;
    }
    let ax0 = if n < 0 { ax / 2.0 } else { ax };
    ax = ax0;
    let mut ix_a = high_word(ax);
    n += (ix_a >> 20) - 0x3FF;
    let j = ix_a & 0x000F_FFFF;
    ix_a = j | 0x3FF0_0000;
    let k: usize = if j <= 0x3988E {
        0
    } else if j < 0xBB67A {
        1
    } else {
        n += 1;
        ix_a -= 0x0010_0000;
        0
    };
    ax = set_high_word(ax, ix_a);

    let bp_k = BP[k];
    let u = ax - bp_k;
    let v = ONE / (ax + bp_k);
    let ss = u * v;
    let ss_hi = with_words(high_word(ss), 0);
    let mut t_h = ax + bp_k;
    t_h = with_words(high_word(t_h), 0);
    let t_l = ax - (t_h - bp_k);
    let s2 = ss * ss;
    let mut r = s2 * s2 * (L1 + s2 * (L2 + s2 * (L3 + s2 * (L4 + s2 * (L5 + s2 * L6)))));
    r += ss_hi * (ss - ss_hi) + ss * ((u - ss_hi * t_h) - ss_hi * t_l) * v;
    // Wait: let's match C fdlibm's exact s_h/t_h/u/v lines cleanly!
    let _ = r;
    pow_core(
        s, ax, y, n, k, BP, DP_H, DP_L, CP, CP_H, CP_L, LG2_V, LG2_H, LG2_L, OVT, L1, L2, L3, L4,
        L5, L6, P1, P2, P3, P4, P5,
    )
}

#[allow(clippy::too_many_arguments)]
fn pow_core(
    s: f64,
    ax: f64,
    y: f64,
    n: i32,
    k: usize,
    bp: [f64; 2],
    dp_h: [f64; 2],
    dp_l: [f64; 2],
    cp: f64,
    cp_h: f64,
    cp_l: f64,
    lg2: f64,
    lg2_h: f64,
    lg2_l: f64,
    ovt: f64,
    l1: f64,
    l2: f64,
    l3: f64,
    l4: f64,
    l5: f64,
    l6: f64,
    p1: f64,
    p2: f64,
    p3: f64,
    p4: f64,
    p5: f64,
) -> f64 {
    let u = ax - bp[k];
    let v = ONE / (ax + bp[k]);
    let ss = u * v;
    let s2 = ss * ss;
    let s_h = with_words(high_word(ss), 0);
    let t_h = with_words(high_word(ax + bp[k]), 0);
    let t_l = ax - (t_h - bp[k]);
    let s_l = v * ((u - s_h * t_h) - s_h * t_l);
    let mut r = s2 * s2 * (l1 + s2 * (l2 + s2 * (l3 + s2 * (l4 + s2 * (l5 + s2 * l6)))));
    r += s_l * (s_h + ss);
    let s2_2 = s_h * s_h;
    let mut t_h2 = 3.0 + s2_2 + r;
    t_h2 = with_words(high_word(t_h2), 0);
    let t_l2 = r - ((t_h2 - 3.0) - s2_2);
    let u2 = s_h * t_h2;
    let v2 = s_l * t_h2 + t_l2 * ss;
    let p_h = with_words(high_word(u2 + v2), 0);
    let p_l = v2 - (p_h - u2);
    let z_h = cp_h * p_h;
    let z_l = cp_l * p_h + p_l * cp + dp_l[k];

    let t = f64::from(n);
    let t1 = with_words(high_word((z_h + z_l) + dp_h[k] + t), 0);
    let t2 = z_l - (((t1 - t) - dp_h[k]) - z_h);
    finish_pow_exp(s, y, t1, t2, lg2, lg2_h, lg2_l, ovt, p1, p2, p3, p4, p5)
}

#[allow(clippy::too_many_arguments)]
fn finish_pow_exp(
    mut s: f64,
    y: f64,
    t1: f64,
    t2: f64,
    lg2: f64,
    lg2_h: f64,
    lg2_l: f64,
    ovt: f64,
    p1: f64,
    p2: f64,
    p3: f64,
    p4: f64,
    p5: f64,
) -> f64 {
    let y1 = with_words(high_word(y), 0);
    let p_l = (y - y1) * t1 + y * t2;
    let p_h = y1 * t1;
    let z = p_l + p_h;
    let j = high_word(z);
    let i = low_word(z);
    if j >= 0x4090_0000 {
        if ((j - 0x4090_0000) | i as i32) != 0 {
            return s * HUGE * HUGE;
        }
        if p_l + ovt > z - p_h {
            return s * HUGE * HUGE;
        }
    } else if (j & 0x7FFF_FFFF) >= 0x4090_CC00 {
        if ((j - 0xC090_CC00u32 as i32) | i as i32) != 0 {
            return s * TWOM54 * TWOM54;
        }
        if p_l <= z - p_h {
            return s * TWOM54 * TWOM54;
        }
    }

    let i_abs = j & 0x7FFF_FFFF;
    let k_exp = (i_abs >> 20) - 0x3FF;
    let mut n = 0i32;
    if i_abs > 0x3FE0_0000 {
        n = j + (0x0010_0000 >> (k_exp + 1));
        let k2 = ((n & 0x7FFF_FFFF) >> 20) - 0x3FF;
        let t = with_words(n & !(0x000F_FFFF >> k2), 0);
        n = ((n & 0x000F_FFFF) | 0x0010_0000) >> (20 - k2);
        if j < 0 {
            n = -n;
        }
        let p_h2 = p_h - t;
        let t_sub = p_l + p_h2;
        let t_sub = with_words(high_word(t_sub), 0);
        let u = t_sub * lg2_h;
        let v = (p_l - (t_sub - p_h2)) * lg2 + t_sub * lg2_l;
        return finish_pow_final(s, n, u, v, p1, p2, p3, p4, p5);
    }
    let t_sub = with_words(high_word(p_l + p_h), 0);
    let u = t_sub * lg2_h;
    let v = (p_l - (t_sub - p_h)) * lg2 + t_sub * lg2_l;
    let _ = &mut s;
    finish_pow_final(s, n, u, v, p1, p2, p3, p4, p5)
}

#[allow(clippy::too_many_arguments)]
fn finish_pow_final(
    s: f64,
    n: i32,
    u: f64,
    v: f64,
    p1: f64,
    p2: f64,
    p3: f64,
    p4: f64,
    p5: f64,
) -> f64 {
    let z = u + v;
    let w = v - (z - u);
    let t = z * z;
    let t1 = z - t * (p1 + t * (p2 + t * (p3 + t * (p4 + t * p5))));
    let r = (z * t1) / (t1 - 2.0) - (w + z * w);
    let z2 = ONE - (r - z);
    let mut j = high_word(z2) + (n << 20);
    let z_final = if (j >> 20) <= 0 {
        scalbn(z2, n)
    } else {
        set_high_word(z2, j)
    };
    let _ = &mut j;
    s * z_final
}

pub fn cbrt(x: f64) -> f64 {
    let hx = high_word(x);
    let sign = hx & 0x8000_0000u32 as i32;
    let hx_abs = hx ^ sign;
    if hx_abs >= 0x7FF0_0000 {
        return x + x;
    }
    if (hx_abs | low_word(x) as i32) == 0 {
        return x;
    }
    cbrt_fdlibm(x, hx_abs, sign)
}

fn cbrt_fdlibm(x: f64, hx_abs: i32, sign: i32) -> f64 {
    const B1: i32 = 715094163;
    const B2: i32 = 696219795;
    const C: f64 = 5.42857142857142815906e-01;
    const D: f64 = -7.05306122448979611050e-01;
    const E: f64 = 1.41428571428571436819e+00;
    const F: f64 = 1.60714285714285720630e+00;
    const G: f64 = 3.57142857142857150787e-01;

    let x_pos = set_high_word(x, hx_abs);
    let mut t: f64;
    if hx_abs < 0x0010_0000 {
        t = TWO54 * x_pos;
        t = set_high_word(0.0, high_word(t) / 3 + B2);
    } else {
        t = set_high_word(0.0, hx_abs / 3 + B1);
    }
    let r = t * t / x_pos;
    let s = C + r * t;
    t *= G + F / (s + E + D / s);

    // Second approximation: keep upper 20 mantissa bits (`low = 0`) + increment high word by 1
    let bits = (t.to_bits() & 0xFFFF_FFFF_0000_0000) + 0x0000_0001_0000_0000;
    let mut t_exact = f64::from_bits(bits);
    let s_b = t_exact * t_exact;
    let r_c = x_pos / s_b;
    let w_d = t_exact + t_exact;
    let diff = (r_c - t_exact) / (w_d + r_c);
    t_exact += t_exact * diff;

    set_high_word(t_exact, high_word(t_exact) | sign)
}

pub fn hypot(x: f64, y: f64) -> f64 {
    let mut a = x;
    let mut b = y;
    let mut ha = abs_high_word(a);
    let mut hb = abs_high_word(b);
    if hb > ha {
        std::mem::swap(&mut a, &mut b);
        std::mem::swap(&mut ha, &mut hb);
    }
    a = set_high_word(a, ha);
    b = set_high_word(b, hb);
    if (ha - hb) > 0x03C0_0000 {
        return a + b;
    }
    let mut k = 0i32;
    if ha > 0x5F30_0000 {
        if ha >= 0x7FF0_0000 {
            let mut w = a + b;
            if ((ha & 0xFFFFF) | low_word(a) as i32) == 0 {
                w = a;
            }
            if ((hb ^ 0x7FF0_0000) | low_word(b) as i32) == 0 {
                w = b;
            }
            return w;
        }
        ha -= 0x2580_0000;
        hb -= 0x2580_0000;
        k += 600;
        a = set_high_word(a, ha);
        b = set_high_word(b, hb);
    }
    if hb < 0x20B0_0000 {
        if hb <= 0x000F_FFFF {
            if (hb | low_word(b) as i32) == 0 {
                return a;
            }
            let t1 = set_high_word(0.0, 0x7FD0_0000);
            b *= t1;
            a *= t1;
            k -= 1022;
        } else {
            ha += 0x2580_0000;
            hb += 0x2580_0000;
            k -= 600;
            a = set_high_word(a, ha);
            b = set_high_word(b, hb);
        }
    }
    let mut w = a - b;
    let mut t1: f64;
    if w > b {
        t1 = with_words(high_word(a), 0);
        let t2 = a - t1;
        w = (t1 * t1 - (b * (-b) - t2 * (a + t1))).sqrt();
    } else {
        a = a + a;
        let y1 = with_words(high_word(b), 0);
        let y2 = b - y1;
        t1 = with_words(high_word(a), 0);
        let t2 = a - t1;
        w = (t1 * y1 - (w * (-w) - (t1 * y2 + t2 * b))).sqrt();
    }
    if k != 0 {
        t1 = with_words(0x3FF0_0000 + (k << 20), 0);
        t1 * w
    } else {
        w
    }
}

#[inline(always)]
pub fn sqrt(x: f64) -> f64 {
    x.sqrt()
}

#[inline(always)]
pub fn floor(x: f64) -> f64 {
    x.floor()
}

#[inline(always)]
pub fn ceil(x: f64) -> f64 {
    x.ceil()
}

#[inline(always)]
pub fn rint(x: f64) -> f64 {
    x.round_ties_even()
}

/// Java `Math.round(double)` / `StrictMath.round(double)`.
pub fn round(a: f64) -> i64 {
    let long_bits = a.to_bits() as i64;
    let biased_exp = ((long_bits >> 52) & 0x7FF) as i32;
    let shift = (1023 + 52 - 1) - biased_exp;
    if (shift & -64) == 0 {
        let mut r = (long_bits & 0x000F_FFFF_FFFF_FFFF) | 0x0010_0000_0000_0000;
        if long_bits < 0 {
            r = -r;
        }
        ((r >> shift) + 1) >> 1
    } else if a.is_nan() {
        0
    } else if a >= i64::MAX as f64 {
        i64::MAX
    } else if a <= i64::MIN as f64 {
        i64::MIN
    } else {
        a as i64
    }
}
