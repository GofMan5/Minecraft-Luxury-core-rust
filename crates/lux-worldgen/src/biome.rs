//! port: net.minecraft.world.level.biome.MultiNoiseBiomeSource @26.3
//!
//! 6D Climate sampling and BiomeSource for Overworld, Nether, and The End.

use crate::density::{FunctionContext, NoiseRouter};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DimensionKind {
    Overworld,
    Nether,
    End,
}

#[derive(Debug, Clone, Copy)]
pub struct ClimatePoint {
    pub temperature: f64,
    pub humidity: f64,
    pub continentalness: f64,
    pub erosion: f64,
    pub depth: f64,
    pub weirdness: f64,
}

impl ClimatePoint {
    pub fn sample(router: &NoiseRouter, quart_x: i32, quart_y: i32, quart_z: i32) -> Self {
        let ctx = FunctionContext {
            block_x: quart_x * 4,
            block_y: quart_y * 4,
            block_z: quart_z * 4,
        };
        Self {
            temperature: router.temperature.compute(ctx),
            humidity: router.vegetation.compute(ctx),
            continentalness: router.continents.compute(ctx),
            erosion: router.erosion.compute(ctx),
            depth: router.depth.compute(ctx),
            weirdness: router.ridges.compute(ctx),
        }
    }
}

pub fn pick_biome(dim: DimensionKind, pt: ClimatePoint, wx: i32, wz: i32) -> &'static str {
    match dim {
        DimensionKind::End => {
            let d2 = i64::from(wx) * i64::from(wx) + i64::from(wz) * i64::from(wz);
            if d2 <= 1024 * 1024 {
                "minecraft:the_end"
            } else {
                "minecraft:end_highlands"
            }
        }
        DimensionKind::Nether => {
            if pt.temperature > 0.3 {
                "minecraft:crimson_forest"
            } else if pt.temperature < -0.35 {
                "minecraft:soul_sand_valley"
            } else if pt.humidity > 0.3 {
                "minecraft:warped_forest"
            } else if pt.humidity < -0.35 {
                "minecraft:basalt_deltas"
            } else {
                "minecraft:nether_wastes"
            }
        }
        DimensionKind::Overworld => {
            if pt.continentalness < -0.35 {
                if pt.temperature < -0.35 {
                    "minecraft:frozen_ocean"
                } else if pt.continentalness < -0.55 {
                    "minecraft:deep_ocean"
                } else {
                    "minecraft:ocean"
                }
            } else if pt.continentalness < -0.15 {
                if pt.temperature < -0.35 {
                    "minecraft:snowy_beach"
                } else {
                    "minecraft:beach"
                }
            } else if pt.weirdness.abs() < 0.04 && pt.continentalness < 0.25 {
                "minecraft:river"
            } else if pt.erosion < -0.45 && pt.continentalness > 0.25 {
                if pt.temperature < -0.25 {
                    "minecraft:jagged_peaks"
                } else {
                    "minecraft:windswept_hills"
                }
            } else if pt.temperature < -0.35 {
                if pt.humidity > 0.1 {
                    "minecraft:snowy_taiga"
                } else {
                    "minecraft:snowy_plains"
                }
            } else if pt.temperature > 0.35 {
                if pt.humidity < -0.1 {
                    "minecraft:desert"
                } else if pt.humidity < 0.25 {
                    "minecraft:savanna"
                } else {
                    "minecraft:jungle"
                }
            } else if pt.humidity > 0.25 {
                if pt.temperature < 0.05 {
                    "minecraft:taiga"
                } else {
                    "minecraft:forest"
                }
            } else if pt.humidity < -0.25 {
                "minecraft:sunflower_plains"
            } else {
                "minecraft:plains"
            }
        }
    }
}
