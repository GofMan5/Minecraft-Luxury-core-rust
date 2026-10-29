//! Double-precision geometry: `Vec3` and `AABB` (`net.minecraft.world.phys`).

mod aabb;
mod vec3;

pub use aabb::AABB;
pub use vec3::Vec3;

/// `Double.compare(a, b) == 0`: NaN equals NaN, `0.0 != -0.0`.
pub(crate) fn double_eq(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}
