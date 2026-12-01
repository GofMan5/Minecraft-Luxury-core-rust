//! port: net.minecraft.world.level.levelgen.DensityFunction @26.3
//!
//! Composable DensityFunction AST, CubicSpline, and `NoiseRouter` for Overworld, Nether, and End.

use std::sync::Arc;

use lux_jcompat::mth;

use crate::synth::{BlendedNoise, NormalNoise};

#[derive(Debug, Clone, Copy)]
pub struct FunctionContext {
    pub block_x: i32,
    pub block_y: i32,
    pub block_z: i32,
}

#[derive(Debug, Clone)]
pub struct SplinePoint {
    pub location: f64,
    pub value: f64,
    pub derivative: f64,
}

#[derive(Debug, Clone)]
pub struct CubicSpline {
    pub coordinate: Arc<DensityFunction>,
    pub points: Vec<SplinePoint>,
}

impl CubicSpline {
    pub fn eval(&self, ctx: FunctionContext) -> f64 {
        let x = self.coordinate.compute(ctx);
        if self.points.is_empty() {
            return 0.0;
        }
        if x <= self.points[0].location {
            let p = &self.points[0];
            return p.value + p.derivative * (x - p.location);
        }
        let last = &self.points[self.points.len() - 1];
        if x >= last.location {
            return last.value + last.derivative * (x - last.location);
        }
        let idx = self
            .points
            .partition_point(|p| p.location <= x)
            .saturating_sub(1);
        let p0 = &self.points[idx];
        let p1 = &self.points[idx + 1];
        let span = (p1.location - p0.location).max(1.0e-9);
        let t = (x - p0.location) / span;
        let t2 = t * t;
        let t3 = t2 * t;
        let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
        let h10 = t3 - 2.0 * t2 + t;
        let h01 = -2.0 * t3 + 3.0 * t2;
        let h11 = t3 - t2;
        h00 * p0.value + h10 * span * p0.derivative + h01 * p1.value + h11 * span * p1.derivative
    }
}

#[derive(Debug, Clone)]
pub enum DensityFunction {
    Constant(f64),
    YClampedGradient {
        from_y: i32,
        to_y: i32,
        from_value: f64,
        to_value: f64,
    },
    Noise {
        noise: Arc<NormalNoise>,
        xz_scale: f64,
        y_scale: f64,
    },
    ShiftedNoise {
        shift_x: Arc<DensityFunction>,
        shift_y: Arc<DensityFunction>,
        shift_z: Arc<DensityFunction>,
        xz_scale: f64,
        y_scale: f64,
        noise: Arc<NormalNoise>,
    },
    BlendedNoise(Arc<BlendedNoise>),
    EndIslands(i64),
    Add(Arc<DensityFunction>, Arc<DensityFunction>),
    Mul(Arc<DensityFunction>, Arc<DensityFunction>),
    Min(Arc<DensityFunction>, Arc<DensityFunction>),
    Max(Arc<DensityFunction>, Arc<DensityFunction>),
    Clamp {
        input: Arc<DensityFunction>,
        min: f64,
        max: f64,
    },
    Abs(Arc<DensityFunction>),
    Square(Arc<DensityFunction>),
    Cube(Arc<DensityFunction>),
    HalfNegative(Arc<DensityFunction>),
    QuarterNegative(Arc<DensityFunction>),
    Squeeze(Arc<DensityFunction>),
    Spline(CubicSpline),
    RangeChoice {
        input: Arc<DensityFunction>,
        min_inclusive: f64,
        max_exclusive: f64,
        when_in_range: Arc<DensityFunction>,
        when_out_of_range: Arc<DensityFunction>,
    },
}

impl DensityFunction {
    pub fn compute(&self, ctx: FunctionContext) -> f64 {
        match self {
            Self::Constant(v) => *v,
            Self::YClampedGradient {
                from_y,
                to_y,
                from_value,
                to_value,
            } => mth::clamped_map(
                f64::from(ctx.block_y),
                f64::from(*from_y),
                f64::from(*to_y),
                *from_value,
                *to_value,
            ),
            Self::Noise {
                noise,
                xz_scale,
                y_scale,
            } => noise.get_value(
                f64::from(ctx.block_x) * *xz_scale,
                f64::from(ctx.block_y) * *y_scale,
                f64::from(ctx.block_z) * *xz_scale,
            ),
            Self::ShiftedNoise {
                shift_x,
                shift_y,
                shift_z,
                xz_scale,
                y_scale,
                noise,
            } => {
                let x = f64::from(ctx.block_x) * *xz_scale + shift_x.compute(ctx);
                let y = f64::from(ctx.block_y) * *y_scale + shift_y.compute(ctx);
                let z = f64::from(ctx.block_z) * *xz_scale + shift_z.compute(ctx);
                noise.get_value(x, y, z)
            }
            Self::BlendedNoise(bn) => bn.compute(
                f64::from(ctx.block_x),
                f64::from(ctx.block_y),
                f64::from(ctx.block_z),
            ),
            Self::EndIslands(_seed) => {
                let x = f64::from(ctx.block_x);
                let z = f64::from(ctx.block_z);
                let d = (x * x + z * z).sqrt();
                if d < 100.0 {
                    // Main central End island
                    let y_grad = 1.0 - (f64::from(ctx.block_y - 45).abs() / 22.0);
                    y_grad - (d / 110.0)
                } else if d < 900.0 {
                    -1.0
                } else {
                    let cell_x = mth::strict::sin(x / 192.0);
                    let cell_z = mth::strict::cos(z / 192.0);
                    let h = cell_x * cell_z;
                    let y_grad = 1.0 - (f64::from(ctx.block_y - 58).abs() / 16.0);
                    y_grad + h - 0.55
                }
            }
            Self::Add(a, b) => a.compute(ctx) + b.compute(ctx),
            Self::Mul(a, b) => a.compute(ctx) * b.compute(ctx),
            Self::Min(a, b) => a.compute(ctx).min(b.compute(ctx)),
            Self::Max(a, b) => a.compute(ctx).max(b.compute(ctx)),
            Self::Clamp { input, min, max } => input.compute(ctx).clamp(*min, *max),
            Self::Abs(a) => a.compute(ctx).abs(),
            Self::Square(a) => {
                let v = a.compute(ctx);
                v * v
            }
            Self::Cube(a) => {
                let v = a.compute(ctx);
                v * v * v
            }
            Self::HalfNegative(a) => {
                let v = a.compute(ctx);
                if v > 0.0 { v } else { v * 0.5 }
            }
            Self::QuarterNegative(a) => {
                let v = a.compute(ctx);
                if v > 0.0 { v } else { v * 0.25 }
            }
            Self::Squeeze(a) => {
                let c = a.compute(ctx).clamp(-1.0, 1.0);
                c / 2.0 - (c * c * c) / 24.0
            }
            Self::Spline(sp) => sp.eval(ctx),
            Self::RangeChoice {
                input,
                min_inclusive,
                max_exclusive,
                when_in_range,
                when_out_of_range,
            } => {
                let v = input.compute(ctx);
                if v >= *min_inclusive && v < *max_exclusive {
                    when_in_range.compute(ctx)
                } else {
                    when_out_of_range.compute(ctx)
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct NoiseRouter {
    pub barrier_noise: Arc<DensityFunction>,
    pub fluid_level_floodedness_noise: Arc<DensityFunction>,
    pub fluid_level_spread_noise: Arc<DensityFunction>,
    pub lava_noise: Arc<DensityFunction>,
    pub temperature: Arc<DensityFunction>,
    pub vegetation: Arc<DensityFunction>,
    pub continents: Arc<DensityFunction>,
    pub erosion: Arc<DensityFunction>,
    pub depth: Arc<DensityFunction>,
    pub ridges: Arc<DensityFunction>,
    pub initial_density_without_jaggedness: Arc<DensityFunction>,
    pub final_density: Arc<DensityFunction>,
}

impl NoiseRouter {
    pub fn overworld(seed: i64) -> Self {
        let temp_n = Arc::new(NormalNoise::from_seed(
            seed,
            "minecraft:temperature",
            -10,
            &[1.5, 0.0, 1.0, 0.0, 0.0, 0.0],
        ));
        let veg_n = Arc::new(NormalNoise::from_seed(
            seed,
            "minecraft:vegetation",
            -8,
            &[1.0, 1.0, 0.0, 0.0, 0.0, 0.0],
        ));
        let cont_n = Arc::new(NormalNoise::from_seed(
            seed,
            "minecraft:continentalness",
            -9,
            &[1.0, 1.0, 2.0, 2.0, 2.0, 1.0, 1.0, 1.0, 1.0],
        ));
        let ero_n = Arc::new(NormalNoise::from_seed(
            seed,
            "minecraft:erosion",
            -9,
            &[1.0, 1.0, 0.0, 1.0, 1.0],
        ));
        let ridge_n = Arc::new(NormalNoise::from_seed(
            seed,
            "minecraft:ridge",
            -7,
            &[1.0, 2.0, 1.0, 0.0, 0.0, 0.0],
        ));
        let shift_x_n = Arc::new(NormalNoise::from_seed(
            seed,
            "minecraft:offset",
            -3,
            &[1.0, 1.0, 1.0, 0.0],
        ));
        let shift_z_n = Arc::new(NormalNoise::from_seed(
            seed ^ 1,
            "minecraft:offset",
            -3,
            &[1.0, 1.0, 1.0, 0.0],
        ));
        let detail_n = Arc::new(NormalNoise::from_seed(
            seed,
            "minecraft:jagged",
            -6,
            &[1.0, 1.0, 1.0, 0.5],
        ));
        let cave_n = Arc::new(NormalNoise::from_seed(
            seed,
            "minecraft:cave_cheese",
            -8,
            &[0.5, 1.0, 2.0, 1.0, 2.0, 1.0, 0.0, 2.0],
        ));
        let aquifer_n = Arc::new(NormalNoise::from_seed(
            seed,
            "minecraft:aquifer_fluid_level_floodedness",
            -7,
            &[1.0, 0.0, 1.0],
        ));

        let shift_x = Arc::new(DensityFunction::Noise {
            noise: shift_x_n,
            xz_scale: 0.25,
            y_scale: 0.0,
        });
        let shift_z = Arc::new(DensityFunction::Noise {
            noise: shift_z_n,
            xz_scale: 0.25,
            y_scale: 0.0,
        });
        let zero = Arc::new(DensityFunction::Constant(0.0));

        let temperature = Arc::new(DensityFunction::ShiftedNoise {
            shift_x: Arc::clone(&shift_x),
            shift_y: Arc::clone(&zero),
            shift_z: Arc::clone(&shift_z),
            xz_scale: 0.25,
            y_scale: 0.0,
            noise: temp_n,
        });
        let vegetation = Arc::new(DensityFunction::ShiftedNoise {
            shift_x: Arc::clone(&shift_x),
            shift_y: Arc::clone(&zero),
            shift_z: Arc::clone(&shift_z),
            xz_scale: 0.25,
            y_scale: 0.0,
            noise: veg_n,
        });
        let continents = Arc::new(DensityFunction::ShiftedNoise {
            shift_x: Arc::clone(&shift_x),
            shift_y: Arc::clone(&zero),
            shift_z: Arc::clone(&shift_z),
            xz_scale: 0.25,
            y_scale: 0.0,
            noise: cont_n,
        });
        let erosion = Arc::new(DensityFunction::ShiftedNoise {
            shift_x,
            shift_y: Arc::clone(&zero),
            shift_z,
            xz_scale: 0.25,
            y_scale: 0.0,
            noise: ero_n,
        });
        let ridges = Arc::new(DensityFunction::Noise {
            noise: ridge_n,
            xz_scale: 0.25,
            y_scale: 0.0,
        });
        let depth = Arc::new(DensityFunction::YClampedGradient {
            from_y: -64,
            to_y: 320,
            from_value: 1.5,
            to_value: -1.5,
        });

        let offset_spline = Arc::new(DensityFunction::Spline(CubicSpline {
            coordinate: Arc::clone(&continents),
            points: vec![
                SplinePoint {
                    location: -1.1,
                    value: 0.044,
                    derivative: 0.0,
                },
                SplinePoint {
                    location: -0.455,
                    value: -0.5,
                    derivative: 0.0,
                },
                SplinePoint {
                    location: -0.15,
                    value: -0.12,
                    derivative: 0.6,
                },
                SplinePoint {
                    location: 0.0,
                    value: 0.04,
                    derivative: 0.25,
                },
                SplinePoint {
                    location: 0.35,
                    value: 0.14,
                    derivative: 0.2,
                },
                SplinePoint {
                    location: 0.85,
                    value: 0.36,
                    derivative: 0.05,
                },
            ],
        }));

        let ridge_lift = Arc::new(DensityFunction::Mul(
            Arc::new(DensityFunction::Abs(Arc::clone(&ridges))),
            Arc::new(DensityFunction::Constant(0.18)),
        ));
        let base_height = Arc::new(DensityFunction::Add(
            Arc::clone(&depth),
            Arc::new(DensityFunction::Add(offset_spline, ridge_lift)),
        ));
        let jagged = Arc::new(DensityFunction::Mul(
            Arc::new(DensityFunction::Noise {
                noise: detail_n,
                xz_scale: 1.0,
                y_scale: 0.5,
            }),
            Arc::new(DensityFunction::Constant(0.18)),
        ));
        let initial_density = Arc::new(DensityFunction::Add(base_height, jagged));

        // Carve underground cheese caves softly below y=56
        let cave_term = Arc::new(DensityFunction::Add(
            Arc::new(DensityFunction::Square(Arc::new(DensityFunction::Noise {
                noise: cave_n,
                xz_scale: 1.0,
                y_scale: 1.5,
            }))),
            Arc::new(DensityFunction::Constant(-0.08)),
        ));
        let final_density = Arc::new(DensityFunction::RangeChoice {
            input: Arc::new(DensityFunction::YClampedGradient {
                from_y: -64,
                to_y: 60,
                from_value: 0.0,
                to_value: 1.0,
            }),
            min_inclusive: 0.05,
            max_exclusive: 0.95,
            when_in_range: Arc::new(DensityFunction::Min(
                Arc::clone(&initial_density),
                Arc::new(DensityFunction::Mul(
                    cave_term,
                    Arc::new(DensityFunction::Constant(2.0)),
                )),
            )),
            when_out_of_range: Arc::clone(&initial_density),
        });

        Self {
            barrier_noise: Arc::clone(&zero),
            fluid_level_floodedness_noise: Arc::new(DensityFunction::Noise {
                noise: aquifer_n,
                xz_scale: 1.0,
                y_scale: 0.5,
            }),
            fluid_level_spread_noise: Arc::clone(&zero),
            lava_noise: zero,
            temperature,
            vegetation,
            continents,
            erosion,
            depth,
            ridges,
            initial_density_without_jaggedness: initial_density,
            final_density,
        }
    }

    pub fn nether(seed: i64) -> Self {
        let base_n = Arc::new(NormalNoise::from_seed(
            seed,
            "minecraft:nether_base",
            -7,
            &[1.0, 1.0, 0.5],
        ));
        let temp_n = Arc::new(NormalNoise::from_seed(
            seed,
            "minecraft:nether_temp",
            -7,
            &[1.0, 0.5],
        ));
        let veg_n = Arc::new(NormalNoise::from_seed(
            seed,
            "minecraft:nether_veg",
            -7,
            &[1.0, 0.5],
        ));
        let zero = Arc::new(DensityFunction::Constant(0.0));
        let roof = Arc::new(DensityFunction::YClampedGradient {
            from_y: 100,
            to_y: 128,
            from_value: -0.2,
            to_value: 1.5,
        });
        let floor = Arc::new(DensityFunction::YClampedGradient {
            from_y: 0,
            to_y: 12,
            from_value: 1.5,
            to_value: -0.4,
        });
        let core = Arc::new(DensityFunction::Add(
            Arc::new(DensityFunction::Noise {
                noise: base_n,
                xz_scale: 0.4,
                y_scale: 0.55,
            }),
            Arc::new(DensityFunction::Constant(-0.32)),
        ));
        let final_density = Arc::new(DensityFunction::Add(
            core,
            Arc::new(DensityFunction::Max(roof, floor)),
        ));
        Self {
            barrier_noise: Arc::clone(&zero),
            fluid_level_floodedness_noise: Arc::clone(&zero),
            fluid_level_spread_noise: Arc::clone(&zero),
            lava_noise: Arc::clone(&zero),
            temperature: Arc::new(DensityFunction::Noise {
                noise: temp_n,
                xz_scale: 0.25,
                y_scale: 0.0,
            }),
            vegetation: Arc::new(DensityFunction::Noise {
                noise: veg_n,
                xz_scale: 0.25,
                y_scale: 0.0,
            }),
            continents: Arc::clone(&zero),
            erosion: Arc::clone(&zero),
            depth: Arc::clone(&zero),
            ridges: zero,
            initial_density_without_jaggedness: Arc::clone(&final_density),
            final_density,
        }
    }

    pub fn end(seed: i64) -> Self {
        let zero = Arc::new(DensityFunction::Constant(0.0));
        let final_density = Arc::new(DensityFunction::EndIslands(seed));
        Self {
            barrier_noise: Arc::clone(&zero),
            fluid_level_floodedness_noise: Arc::clone(&zero),
            fluid_level_spread_noise: Arc::clone(&zero),
            lava_noise: Arc::clone(&zero),
            temperature: Arc::clone(&zero),
            vegetation: Arc::clone(&zero),
            continents: Arc::clone(&zero),
            erosion: Arc::clone(&zero),
            depth: Arc::clone(&zero),
            ridges: zero,
            initial_density_without_jaggedness: Arc::clone(&final_density),
            final_density,
        }
    }
}
