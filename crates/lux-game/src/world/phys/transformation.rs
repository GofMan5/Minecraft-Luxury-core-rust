//! port: com.mojang.math.Transformation @26.3
//!
//! Scalar JOML 4x4 affine transform composition and polar/SVD TRS decomposition
//! (`T * L * S * R`) used by `Display` entities (`BlockDisplay`, `ItemDisplay`, `TextDisplay`).

use lux_jcompat::mth;

/// Decomposed display entity affine transform (`translation`, `left_rotation`, `scale`,
/// `right_rotation`), quaternions stored as `[x, y, z, w]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transformation {
    pub translation: [f32; 3],
    pub left_rotation: [f32; 4],
    pub scale: [f32; 3],
    pub right_rotation: [f32; 4],
}

impl Default for Transformation {
    fn default() -> Self {
        Self::identity()
    }
}

impl Transformation {
    pub const fn identity() -> Self {
        Self {
            translation: [0.0, 0.0, 0.0],
            left_rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0, 1.0, 1.0],
            right_rotation: [0.0, 0.0, 0.0, 1.0],
        }
    }

    /// Composes column-major 4x4 matrix `M = T(t) * R(left) * S(scale) * R(right)`.
    pub fn compose_matrix(&self) -> [f32; 16] {
        let rl = quat_to_mat3(self.left_rotation);
        let rr = quat_to_mat3(self.right_rotation);
        let sx = self.scale[0];
        let sy = self.scale[1];
        let sz = self.scale[2];

        // A = rl * diag(sx, sy, sz) * rr
        let mut s_rr = [0.0f32; 9];
        for r in 0..3 {
            let k = match r {
                0 => sx,
                1 => sy,
                _ => sz,
            };
            for c in 0..3 {
                s_rr[c * 3 + r] = k * rr[c * 3 + r];
            }
        }
        let mut a = [0.0f32; 9];
        for c in 0..3 {
            for r in 0..3 {
                a[c * 3 + r] =
                    rl[r] * s_rr[c * 3] + rl[3 + r] * s_rr[c * 3 + 1] + rl[6 + r] * s_rr[c * 3 + 2];
            }
        }

        [
            a[0],
            a[1],
            a[2],
            0.0,
            a[3],
            a[4],
            a[5],
            0.0,
            a[6],
            a[7],
            a[8],
            0.0,
            self.translation[0],
            self.translation[1],
            self.translation[2],
            1.0,
        ]
    }

    /// Decomposes a column-major 4x4 affine matrix into `(T, L, S, R)` using Jacobi polar SVD.
    pub fn decompose_matrix(m: &[f32; 16]) -> Self {
        let translation = [m[12], m[13], m[14]];
        // Upper 3x3 row-major for SVD convenience
        let mut a = [
            [f64::from(m[0]), f64::from(m[4]), f64::from(m[8])],
            [f64::from(m[1]), f64::from(m[5]), f64::from(m[9])],
            [f64::from(m[2]), f64::from(m[6]), f64::from(m[10])],
        ];

        // Normal equations M = A^T A (symmetric 3x3), compute orthogonal V via Jacobi rotations.
        let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let mut ata = [[0.0f64; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                ata[i][j] = a[0][i] * a[0][j] + a[1][i] * a[1][j] + a[2][i] * a[2][j];
            }
        }

        for _ in 0..16 {
            for p in 0..3 {
                for q in (p + 1)..3 {
                    let g = ata[p][q];
                    if g.abs() < 1.0e-15 {
                        continue;
                    }
                    let tau = (ata[q][q] - ata[p][p]) / (2.0 * g);
                    let t = if tau >= 0.0 {
                        1.0 / (tau + (1.0 + tau * tau).sqrt())
                    } else {
                        -1.0 / (-tau + (1.0 + tau * tau).sqrt())
                    };
                    let c = 1.0 / (1.0 + t * t).sqrt();
                    let s = t * c;
                    let app = ata[p][p] - t * g;
                    let aqq = ata[q][q] + t * g;
                    ata[p][p] = app;
                    ata[q][q] = aqq;
                    ata[p][q] = 0.0;
                    ata[q][p] = 0.0;
                    let r = 3 - p - q;
                    let arp = ata[r][p];
                    let arq = ata[r][q];
                    ata[r][p] = c * arp - s * arq;
                    ata[p][r] = ata[r][p];
                    ata[r][q] = s * arp + c * arq;
                    ata[q][r] = ata[r][q];
                    for row in &mut v {
                        let vrp = row[p];
                        let vrq = row[q];
                        row[p] = c * vrp - s * vrq;
                        row[q] = s * vrp + c * vrq;
                    }
                }
            }
        }

        // B = A * V = U * Sigma
        let mut b = [[0.0f64; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                b[i][j] = a[i][0] * v[0][j] + a[i][1] * v[1][j] + a[i][2] * v[2][j];
            }
        }
        let mut s_vals = [0.0f64; 3];
        let mut u = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        for j in 0..3 {
            let norm = (b[0][j] * b[0][j] + b[1][j] * b[1][j] + b[2][j] * b[2][j]).sqrt();
            s_vals[j] = norm;
            if norm > 1.0e-12 {
                for i in 0..3 {
                    u[i][j] = b[i][j] / norm;
                }
            }
        }
        // Fix reflection if det(U) < 0 or det(V) < 0
        if mat3_det(&u) < 0.0 {
            s_vals[2] = -s_vals[2];
            for row in &mut u {
                row[2] = -row[2];
            }
        }
        if mat3_det(&v) < 0.0 {
            s_vals[2] = -s_vals[2];
            for row in &mut v {
                row[2] = -row[2];
            }
        }

        // V^T is right rotation matrix
        let vt = [
            [v[0][0], v[1][0], v[2][0]],
            [v[0][1], v[1][1], v[2][1]],
            [v[0][2], v[1][2], v[2][2]],
        ];
        let _ = &mut a;
        Self {
            translation,
            left_rotation: mat3_to_quat(&u),
            scale: [s_vals[0] as f32, s_vals[1] as f32, s_vals[2] as f32],
            right_rotation: mat3_to_quat(&vt),
        }
    }

    pub fn slerp(&self, other: &Self, t: f32) -> Self {
        Self {
            translation: [
                mth::lerp_f32(t, self.translation[0], other.translation[0]),
                mth::lerp_f32(t, self.translation[1], other.translation[1]),
                mth::lerp_f32(t, self.translation[2], other.translation[2]),
            ],
            left_rotation: quat_nlerp(self.left_rotation, other.left_rotation, t),
            scale: [
                mth::lerp_f32(t, self.scale[0], other.scale[0]),
                mth::lerp_f32(t, self.scale[1], other.scale[1]),
                mth::lerp_f32(t, self.scale[2], other.scale[2]),
            ],
            right_rotation: quat_nlerp(self.right_rotation, other.right_rotation, t),
        }
    }
}

fn mat3_det(m: &[[f64; 3]; 3]) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

fn quat_to_mat3(q: [f32; 4]) -> [f32; 9] {
    let [x, y, z, w] = q;
    let x2 = x + x;
    let y2 = y + y;
    let z2 = z + z;
    let xx = x * x2;
    let xy = x * y2;
    let xz = x * z2;
    let yy = y * y2;
    let yz = y * z2;
    let zz = z * z2;
    let wx = w * x2;
    let wy = w * y2;
    let wz = w * z2;
    [
        1.0 - (yy + zz),
        xy + wz,
        xz - wy,
        xy - wz,
        1.0 - (xx + zz),
        yz + wx,
        xz + wy,
        yz - wx,
        1.0 - (xx + yy),
    ]
}

fn mat3_to_quat(m: &[[f64; 3]; 3]) -> [f32; 4] {
    let trace = m[0][0] + m[1][1] + m[2][2];
    let (x, y, z, w) = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        (
            (m[2][1] - m[1][2]) / s,
            (m[0][2] - m[2][0]) / s,
            (m[1][0] - m[0][1]) / s,
            0.25 * s,
        )
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = (1.0 + m[0][0] - m[1][1] - m[2][2]).sqrt() * 2.0;
        (
            0.25 * s,
            (m[0][1] + m[1][0]) / s,
            (m[0][2] + m[2][0]) / s,
            (m[2][1] - m[1][2]) / s,
        )
    } else if m[1][1] > m[2][2] {
        let s = (1.0 + m[1][1] - m[0][0] - m[2][2]).sqrt() * 2.0;
        (
            (m[0][1] + m[1][0]) / s,
            0.25 * s,
            (m[1][2] + m[2][1]) / s,
            (m[0][2] - m[2][0]) / s,
        )
    } else {
        let s = (1.0 + m[2][2] - m[0][0] - m[1][1]).sqrt() * 2.0;
        (
            (m[0][2] + m[2][0]) / s,
            (m[1][2] + m[2][1]) / s,
            0.25 * s,
            (m[1][0] - m[0][1]) / s,
        )
    };
    let len = (x * x + y * y + z * z + w * w).sqrt().max(1.0e-12);
    [
        (x / len) as f32,
        (y / len) as f32,
        (z / len) as f32,
        (w / len) as f32,
    ]
}

fn quat_nlerp(a: [f32; 4], mut b: [f32; 4], t: f32) -> [f32; 4] {
    let dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    if dot < 0.0 {
        b = [-b[0], -b[1], -b[2], -b[3]];
    }
    let x = a[0] + (b[0] - a[0]) * t;
    let y = a[1] + (b[1] - a[1]) * t;
    let z = a[2] + (b[2] - a[2]) * t;
    let w = a[3] + (b[3] - a[3]) * t;
    let len = f64::from(x * x + y * y + z * z + w * w).sqrt().max(1.0e-12) as f32;
    [x / len, y / len, z / len, w / len]
}
