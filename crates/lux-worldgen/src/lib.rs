//! Pure-math worldgen leaf crate (`lux-worldgen`).
//!
//! Implements vanilla-compatible noise synthesis (`ImprovedNoise`, `PerlinNoise`, `NormalNoise`,
//! `BlendedNoise`), `DensityFunction` / `CubicSpline` / `NoiseRouter`, 6D climate `BiomeSource`,
//! and `NoiseWorldGenerator` (4×8×4 trilinear density sampling + aquifers + surface rules).

pub mod biome;
pub mod density;
pub mod noise_chunk;
pub mod synth;

pub use biome::{ClimatePoint, DimensionKind, pick_biome};
pub use density::{DensityFunction, FunctionContext, NoiseRouter};
pub use noise_chunk::{
    BlockMaterialRole, ChunkBaseCols, ChunkBaseGrid, NoiseSettings, NoiseWorldGenerator,
};
