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

fn eval_spline_points(points: &[SplinePoint], x: f64) -> f64 {
    if points.is_empty() {
        return 0.0;
    }
    if x <= points[0].location {
        let p = &points[0];
        return p.value + p.derivative * (x - p.location);
    }
    let last = &points[points.len() - 1];
    if x >= last.location {
        return last.value + last.derivative * (x - last.location);
    }
    let idx = points
        .partition_point(|p| p.location <= x)
        .saturating_sub(1);
    let p0 = &points[idx];
    let p1 = &points[idx + 1];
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

impl CubicSpline {
    pub fn eval(&self, ctx: FunctionContext) -> f64 {
        let x = self.coordinate.compute(ctx);
        eval_spline_points(&self.points, x)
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
struct OverworldFast {
    temp_n: Arc<NormalNoise>,
    veg_n: Arc<NormalNoise>,
    cont_n: Arc<NormalNoise>,
    ero_n: Arc<NormalNoise>,
    ridge_n: Arc<NormalNoise>,
    shift_x_n: Arc<NormalNoise>,
    shift_z_n: Arc<NormalNoise>,
    detail_n: Arc<NormalNoise>,
    cave_n: Arc<NormalNoise>,
    offset_points: Vec<SplinePoint>,
    expected_final: Arc<DensityFunction>,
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
    overworld_fast: Option<Arc<OverworldFast>>,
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

        let offset_points = vec![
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
        ];

        let shift_x = Arc::new(DensityFunction::Noise {
            noise: Arc::clone(&shift_x_n),
            xz_scale: 0.25,
            y_scale: 0.0,
        });
        let shift_z = Arc::new(DensityFunction::Noise {
            noise: Arc::clone(&shift_z_n),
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
            noise: Arc::clone(&temp_n),
        });
        let vegetation = Arc::new(DensityFunction::ShiftedNoise {
            shift_x: Arc::clone(&shift_x),
            shift_y: Arc::clone(&zero),
            shift_z: Arc::clone(&shift_z),
            xz_scale: 0.25,
            y_scale: 0.0,
            noise: Arc::clone(&veg_n),
        });
        let continents = Arc::new(DensityFunction::ShiftedNoise {
            shift_x: Arc::clone(&shift_x),
            shift_y: Arc::clone(&zero),
            shift_z: Arc::clone(&shift_z),
            xz_scale: 0.25,
            y_scale: 0.0,
            noise: Arc::clone(&cont_n),
        });
        let erosion = Arc::new(DensityFunction::ShiftedNoise {
            shift_x,
            shift_y: Arc::clone(&zero),
            shift_z,
            xz_scale: 0.25,
            y_scale: 0.0,
            noise: Arc::clone(&ero_n),
        });
        let ridges = Arc::new(DensityFunction::Noise {
            noise: Arc::clone(&ridge_n),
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
            points: offset_points.clone(),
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
                noise: Arc::clone(&detail_n),
                xz_scale: 1.0,
                y_scale: 0.5,
            }),
            Arc::new(DensityFunction::Constant(0.18)),
        ));
        let initial_density = Arc::new(DensityFunction::Add(base_height, jagged));

        // Carve underground cheese caves softly below y=56
        let cave_term = Arc::new(DensityFunction::Add(
            Arc::new(DensityFunction::Square(Arc::new(DensityFunction::Noise {
                noise: Arc::clone(&cave_n),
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

        let overworld_fast = Some(Arc::new(OverworldFast {
            temp_n,
            veg_n,
            cont_n,
            ero_n,
            ridge_n,
            shift_x_n,
            shift_z_n,
            detail_n,
            cave_n,
            offset_points,
            expected_final: Arc::clone(&final_density),
        }));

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
            overworld_fast,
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
            overworld_fast: None,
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
            overworld_fast: None,
        }
    }

    /// Computes both the `nx * nz * ny` corner density grid and the 16 (`4x4`) biome climate points
    /// for an unmodified Overworld `NoiseRouter`, evaluating pure-2D `NormalNoise` terms once per
    /// `(cx, cz)` column instead of 49+ times across Y and biome sampling.
    pub(crate) fn try_sample_overworld_columns(
        &self,
        chunk_x: i32,
        chunk_z: i32,
        settings: &crate::noise_chunk::NoiseSettings,
        grid: &mut [f64],
    ) -> Option<[crate::biome::ClimatePoint; 16]> {
        let fast = self.overworld_fast.as_ref()?;
        let cw = settings.cell_width;
        let ch = settings.cell_height;
        let nx = 16 / cw + 1;
        let nz = 16 / cw + 1;
        let ny = (settings.height as usize) / ch + 1;
        if !Arc::ptr_eq(&self.final_density, &fast.expected_final) || cw != 4 || nx != 5 || nz != 5
        {
            return None;
        }
        let min_y = settings.min_y;
        let sea_level = settings.sea_level;
        let climate_depth = mth::clamped_map(64.0, -64.0, 320.0, 1.5, -1.5);
        let detail_bound = fast.detail_n.max_value * 0.18;
        let mut climates = [crate::biome::ClimatePoint {
            temperature: 0.0,
            humidity: 0.0,
            continentalness: 0.0,
            erosion: 0.0,
            depth: climate_depth,
            weirdness: 0.0,
        }; 16];

        let mut col_terms = [0.0f64; 25];
        let mut max_col_term = f64::NEG_INFINITY;
        for cx in 0..nx {
            let wx = chunk_x * 16 + (cx * cw) as i32;
            let qx = f64::from(wx) * 0.25;
            for cz in 0..nz {
                let wz = chunk_z * 16 + (cz * cw) as i32;
                let qz = f64::from(wz) * 0.25;

                // Evaluate 2D terrain & shift terms once per column (bit-exact with y_scale == 0.0).
                let sx = fast.shift_x_n.get_value(qx, 0.0, qz);
                let sz = fast.shift_z_n.get_value(qx, 0.0, qz);
                let sx_coord = qx + sx;
                let sz_coord = qz + sz;
                let cont = fast.cont_n.get_value(sx_coord, 0.0, sz_coord);
                let offset = eval_spline_points(&fast.offset_points, cont);
                let ridge = fast.ridge_n.get_value(qx, 0.0, qz);
                let col_term = offset + (ridge.abs() * 0.18);
                col_terms[cx * nz + cz] = col_term;
                if col_term > max_col_term {
                    max_col_term = col_term;
                }

                if cx < 4 && cz < 4 {
                    let temp = fast.temp_n.get_value(sx_coord, 0.0, sz_coord);
                    let veg = fast.veg_n.get_value(sx_coord, 0.0, sz_coord);
                    let ero = fast.ero_n.get_value(sx_coord, 0.0, sz_coord);
                    climates[cx * 4 + cz] = crate::biome::ClimatePoint {
                        temperature: temp,
                        humidity: veg,
                        continentalness: cont,
                        erosion: ero,
                        depth: climate_depth,
                        weirdness: ridge,
                    };
                }
            }
        }

        for cx in 0..nx {
            let wx = chunk_x * 16 + (cx * cw) as i32;
            let wxf = f64::from(wx);
            for cz in 0..nz {
                let wz = chunk_z * 16 + (cz * cw) as i32;
                let wzf = f64::from(wz);
                let col_term = col_terms[cx * nz + cz];
                let col_off = (cx * nz + cz) * ny;
                for cy in 0..ny {
                    let wy = min_y + (cy * ch) as i32;
                    let wyf = f64::from(wy);
                    let depth = mth::clamped_map(wyf, -64.0, 320.0, 1.5, -1.5);
                    let base_height = depth + col_term;
                    let wy_prev = wy - ch as i32;
                    let sky_guaranteed_air = wy_prev > sea_level
                        && (mth::clamped_map(f64::from(wy_prev), -64.0, 320.0, 1.5, -1.5)
                            + max_col_term
                            + detail_bound)
                            <= -1.0e-6;
                    let initial_density = if sky_guaranteed_air {
                        base_height
                    } else {
                        base_height + fast.detail_n.get_value(wxf, wyf * 0.5, wzf) * 0.18
                    };
                    let rc_in = mth::clamped_map(wyf, -64.0, 60.0, 0.0, 1.0);
                    // Exact identity: `cave_val = ((c_n * c_n) - 0.08) * 2.0 >= -0.16` always,
                    // so `initial_density <= -0.16` guarantees `initial_density.min(cave_val) == initial_density`.
                    let d = if initial_density > -0.16 && (0.05..0.95).contains(&rc_in) {
                        let c_n = fast.cave_n.get_value(wxf, wyf * 1.5, wzf);
                        let cave_val = ((c_n * c_n) + -0.08) * 2.0;
                        initial_density.min(cave_val)
                    } else {
                        initial_density
                    };
                    grid[col_off + cy] = d;
                }
            }
        }

        Some(climates)
    }
}
