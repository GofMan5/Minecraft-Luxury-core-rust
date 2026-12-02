//! port: net.minecraft.world.level.levelgen.NoiseChunk @26.3
//!
//! Pure-math NoiseChunk (4x8x4 trilinear density interpolation), aquifer fluid level selection,
//! and SurfaceSystem block classification for parallel chunk generation.

use crate::biome::{ClimatePoint, DimensionKind, pick_biome};
use crate::density::{FunctionContext, NoiseRouter};
use crate::synth::lerp3_f64;

#[derive(Debug, Clone, Copy)]
pub struct NoiseSettings {
    pub min_y: i32,
    pub height: i32,
    pub sea_level: i32,
    pub cell_width: usize,
    pub cell_height: usize,
}

impl NoiseSettings {
    pub fn for_dimension(dim: DimensionKind) -> Self {
        match dim {
            DimensionKind::Overworld => Self {
                min_y: -64,
                height: 384,
                sea_level: 63,
                cell_width: 4,
                cell_height: 8,
            },
            DimensionKind::Nether => Self {
                min_y: 0,
                height: 128,
                sea_level: 32,
                cell_width: 4,
                cell_height: 8,
            },
            DimensionKind::End => Self {
                min_y: 0,
                height: 128,
                sea_level: 0,
                cell_width: 4,
                cell_height: 8,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockMaterialRole {
    Air,
    Bedrock,
    Stone,
    Deepslate,
    Water,
    Lava,
    GrassBlock,
    Dirt,
    Sand,
    Sandstone,
    SnowBlock,
    Netherrack,
    SoulSand,
    EndStone,
}

pub struct ChunkBaseCols {
    pub min_y: i32,
    pub height: usize,
    /// `[lx * 16 * height + lz * height + (y - min_y)]`
    pub blocks: Vec<BlockMaterialRole>,
    /// 4x4 biome columns `[qx * 4 + qz]`.
    pub biome_cols: [&'static str; 16],
}

pub struct ChunkBaseGrid {
    pub min_y: i32,
    pub height: usize,
    /// `[lx * 16 * height + lz * height + (y - min_y)]`
    pub blocks: Vec<BlockMaterialRole>,
    /// 4x4 biome IDs per vertical quart-slice (`4 * 4 * (height / 4)`), stored as biome strings.
    pub biomes: Vec<&'static str>,
}

pub struct NoiseWorldGenerator {
    pub seed: i64,
    pub dim: DimensionKind,
    pub settings: NoiseSettings,
    pub router: NoiseRouter,
}

impl NoiseWorldGenerator {
    pub fn new(seed: i64, dim: DimensionKind) -> Self {
        let router = match dim {
            DimensionKind::Overworld => NoiseRouter::overworld(seed),
            DimensionKind::Nether => NoiseRouter::nether(seed),
            DimensionKind::End => NoiseRouter::end(seed),
        };
        Self {
            seed,
            dim,
            settings: NoiseSettings::for_dimension(dim),
            router,
        }
    }

    pub fn generate_chunk_base(&self, chunk_x: i32, chunk_z: i32) -> ChunkBaseGrid {
        let cols = self.generate_chunk_base_cols(chunk_x, chunk_z);
        let q_h = cols.height / 4;
        let mut biomes = Vec::with_capacity(16 * q_h);
        for bname in cols.biome_cols {
            for _ in 0..q_h {
                biomes.push(bname);
            }
        }
        ChunkBaseGrid {
            min_y: cols.min_y,
            height: cols.height,
            blocks: cols.blocks,
            biomes,
        }
    }

    pub fn generate_chunk_base_cols(&self, chunk_x: i32, chunk_z: i32) -> ChunkBaseCols {
        let mut blocks = Vec::new();
        let biome_cols = self.generate_chunk_base_cols_into(chunk_x, chunk_z, &mut blocks);
        ChunkBaseCols {
            min_y: self.settings.min_y,
            height: self.settings.height as usize,
            blocks,
            biome_cols,
        }
    }

    /// Reuses `blocks` buffer across chunk builds (zero 98 KB per-chunk allocation) while
    /// returning the chunk's `4x4` biome columns.
    pub fn generate_chunk_base_cols_into(
        &self,
        chunk_x: i32,
        chunk_z: i32,
        blocks: &mut Vec<BlockMaterialRole>,
    ) -> [&'static str; 16] {
        std::thread_local! {
            static GRID_SCRATCH: std::cell::RefCell<Vec<f64>> = const { std::cell::RefCell::new(Vec::new()) };
        }

        let min_y = self.settings.min_y;
        let height = self.settings.height as usize;
        let cw = self.settings.cell_width;
        let ch = self.settings.cell_height;
        let nx = 16 / cw + 1;
        let nz = 16 / cw + 1;
        let ny = height / ch + 1;
        let grid_len = nx * nz * ny;

        GRID_SCRATCH.with(|cell| {
            let mut grid = cell.borrow_mut();
            if grid.len() != grid_len {
                grid.resize(grid_len, 0.0);
            }

            let mut biome_cols = ["minecraft:plains"; 16];
            if self.dim == DimensionKind::Overworld
                && let Some(climates) = self.router.try_sample_overworld_columns(
                    chunk_x,
                    chunk_z,
                    &self.settings,
                    &mut grid,
                )
            {
                for qx in 0..4 {
                    for qz in 0..4 {
                        let bqx = chunk_x * 4 + qx as i32;
                        let bqz = chunk_z * 4 + qz as i32;
                        let idx = qx * 4 + qz;
                        biome_cols[idx] = pick_biome(self.dim, climates[idx], bqx * 4, bqz * 4);
                    }
                }
            } else {
                // Fallback / Nether / End path
                for cx in 0..nx {
                    let wx = chunk_x * 16 + (cx * cw) as i32;
                    for cz in 0..nz {
                        let wz = chunk_z * 16 + (cz * cw) as i32;
                        for cy in 0..ny {
                            let wy = min_y + (cy * ch) as i32;
                            let d = self.router.final_density.compute(FunctionContext {
                                block_x: wx,
                                block_y: wy,
                                block_z: wz,
                            });
                            grid[(cx * nz + cz) * ny + cy] = d;
                        }
                    }
                }
                if self.dim == DimensionKind::End {
                    let zero_pt = ClimatePoint {
                        temperature: 0.0,
                        humidity: 0.0,
                        continentalness: 0.0,
                        erosion: 0.0,
                        depth: 0.0,
                        weirdness: 0.0,
                    };
                    for qx in 0..4 {
                        for qz in 0..4 {
                            let bqx = chunk_x * 4 + qx as i32;
                            let bqz = chunk_z * 4 + qz as i32;
                            biome_cols[qx * 4 + qz] =
                                pick_biome(self.dim, zero_pt, bqx * 4, bqz * 4);
                        }
                    }
                } else {
                    for qx in 0..4 {
                        for qz in 0..4 {
                            let bqx = chunk_x * 4 + qx as i32;
                            let bqz = chunk_z * 4 + qz as i32;
                            let pt = ClimatePoint::sample(&self.router, bqx, 16, bqz);
                            biome_cols[qx * 4 + qz] = pick_biome(self.dim, pt, bqx * 4, bqz * 4);
                        }
                    }
                }
            }

            // 3. Trilinearly interpolate cell-by-cell with conservative uniform-cell fast paths
            blocks.clear();
            blocks.resize(16 * 16 * height, BlockMaterialRole::Air);
            let mut col_max_non_air_iy = [0usize; 256];
            let max_wy = min_y + height as i32 - 1;
            let sea_level = self.settings.sea_level;
            let cell_cols = 16 / cw;
            let cell_rows = height / ch;

            for cx in 0..cell_cols {
                let lx0 = cx * cw;
                for cz in 0..cell_cols {
                    let lz0 = cz * cw;
                    for cy in 0..cell_rows {
                        let iy0 = cy * ch;
                        let wy0 = min_y + iy0 as i32;
                        let wy1 = wy0 + ch as i32 - 1;

                        let d000 = grid[(cx * nz + cz) * ny + cy];
                        let d100 = grid[((cx + 1) * nz + cz) * ny + cy];
                        let d010 = grid[(cx * nz + (cz + 1)) * ny + cy];
                        let d110 = grid[((cx + 1) * nz + (cz + 1)) * ny + cy];
                        let d001 = grid[(cx * nz + cz) * ny + cy + 1];
                        let d101 = grid[((cx + 1) * nz + cz) * ny + cy + 1];
                        let d011 = grid[(cx * nz + (cz + 1)) * ny + cy + 1];
                        let d111 = grid[((cx + 1) * nz + (cz + 1)) * ny + cy + 1];

                        let min_d = d000
                            .min(d100)
                            .min(d010)
                            .min(d110)
                            .min(d001)
                            .min(d101)
                            .min(d011)
                            .min(d111);
                        let max_d = d000
                            .max(d100)
                            .max(d010)
                            .max(d110)
                            .max(d001)
                            .max(d101)
                            .max(d011)
                            .max(d111);

                        let interior_y =
                            wy0 > min_y && (self.dim != DimensionKind::Nether || wy1 < max_wy);
                        if interior_y && max_d <= -1e-9 && wy0 > sea_level {
                            // Entire 4x8x4 cell above sea level is strictly air (pre-zeroed in `blocks`).
                            continue;
                        }
                        if interior_y && min_d > 1e-9 {
                            let solid_role = match self.dim {
                                DimensionKind::Overworld if wy1 < 0 => {
                                    Some(BlockMaterialRole::Deepslate)
                                }
                                DimensionKind::Overworld if wy0 >= 0 => {
                                    Some(BlockMaterialRole::Stone)
                                }
                                DimensionKind::End => Some(BlockMaterialRole::EndStone),
                                _ => None,
                            };
                            if let Some(fill_role) = solid_role {
                                let top_iy = iy0 + ch - 1;
                                for dx in 0..cw {
                                    for dz in 0..cw {
                                        let col = (lx0 + dx) * 16 + (lz0 + dz);
                                        let base = col * height + iy0;
                                        blocks[base..base + ch].fill(fill_role);
                                        if top_iy > col_max_non_air_iy[col] {
                                            col_max_non_air_iy[col] = top_iy;
                                        }
                                    }
                                }
                                continue;
                            }
                        }

                        for dx in 0..cw {
                            let lx = lx0 + dx;
                            let fx = dx as f64 / (cw as f64);
                            for dz in 0..cw {
                                let lz = lz0 + dz;
                                let fz = dz as f64 / (cw as f64);
                                let col = lx * 16 + lz;
                                let biome = biome_cols[(lx / 4) * 4 + (lz / 4)];
                                let col_base = col * height;
                                let mut col_top = col_max_non_air_iy[col];
                                for dy in 0..ch {
                                    let iy = iy0 + dy;
                                    let fy = dy as f64 / (ch as f64);
                                    let wy = min_y + iy as i32;

                                    let density = lerp3_f64(
                                        fx, fy, fz, d000, d100, d010, d110, d001, d101, d011, d111,
                                    );

                                    let role = if wy <= min_y
                                        || (self.dim == DimensionKind::Nether && wy >= max_wy)
                                    {
                                        if self.dim == DimensionKind::End {
                                            if density > 0.0 {
                                                BlockMaterialRole::EndStone
                                            } else {
                                                BlockMaterialRole::Air
                                            }
                                        } else {
                                            BlockMaterialRole::Bedrock
                                        }
                                    } else if density > 0.0 {
                                        match self.dim {
                                            DimensionKind::Overworld => {
                                                if wy < 0 {
                                                    BlockMaterialRole::Deepslate
                                                } else {
                                                    BlockMaterialRole::Stone
                                                }
                                            }
                                            DimensionKind::Nether => {
                                                if biome == "minecraft:soul_sand_valley" {
                                                    BlockMaterialRole::SoulSand
                                                } else {
                                                    BlockMaterialRole::Netherrack
                                                }
                                            }
                                            DimensionKind::End => BlockMaterialRole::EndStone,
                                        }
                                    } else if wy <= sea_level {
                                        match self.dim {
                                            DimensionKind::Overworld => BlockMaterialRole::Water,
                                            DimensionKind::Nether => BlockMaterialRole::Lava,
                                            DimensionKind::End => BlockMaterialRole::Air,
                                        }
                                    } else if self.dim == DimensionKind::Overworld && wy <= -54 {
                                        BlockMaterialRole::Lava
                                    } else {
                                        BlockMaterialRole::Air
                                    };
                                    blocks[col_base + iy] = role;
                                    if role != BlockMaterialRole::Air && iy > col_top {
                                        col_top = iy;
                                    }
                                }
                                col_max_non_air_iy[col] = col_top;
                            }
                        }
                    }
                }
            }

            // Surface top-down pass (Overworld grass/dirt/sand/snow — only applies down to `sea_level - 2`
            // and never above `col_max_non_air_iy[col]`).
            if self.dim == DimensionKind::Overworld {
                let iy_min_surface = (sea_level - 2 - min_y).max(0) as usize;
                for lx in 0..16 {
                    for lz in 0..16 {
                        let col = lx * 16 + lz;
                        let max_iy = col_max_non_air_iy[col];
                        if max_iy < iy_min_surface {
                            continue;
                        }
                        let biome = biome_cols[(lx / 4) * 4 + (lz / 4)];
                        let col_base = col * height;
                        let mut depth_below_air = 0i32;
                        for iy in (iy_min_surface..=max_iy).rev() {
                            let role = blocks[col_base + iy];
                            if role == BlockMaterialRole::Air {
                                depth_below_air = 0;
                                continue;
                            }
                            if matches!(role, BlockMaterialRole::Water | BlockMaterialRole::Lava) {
                                depth_below_air = 10;
                                continue;
                            }
                            if matches!(
                                role,
                                BlockMaterialRole::Stone | BlockMaterialRole::Deepslate
                            ) {
                                depth_below_air += 1;
                                let wy = min_y + iy as i32;
                                if depth_below_air <= 4 {
                                    blocks[col_base + iy] = match biome {
                                        "minecraft:desert" | "minecraft:beach" => {
                                            if depth_below_air <= 3 {
                                                BlockMaterialRole::Sand
                                            } else {
                                                BlockMaterialRole::Sandstone
                                            }
                                        }
                                        "minecraft:snowy_plains"
                                        | "minecraft:snowy_taiga"
                                        | "minecraft:snowy_beach" => {
                                            if depth_below_air == 1 {
                                                BlockMaterialRole::SnowBlock
                                            } else {
                                                BlockMaterialRole::Dirt
                                            }
                                        }
                                        _ => {
                                            if depth_below_air == 1 && wy >= sea_level {
                                                BlockMaterialRole::GrassBlock
                                            } else {
                                                BlockMaterialRole::Dirt
                                            }
                                        }
                                    };
                                }
                            }
                        }
                    }
                }
            }

            biome_cols
        })
    }
}
