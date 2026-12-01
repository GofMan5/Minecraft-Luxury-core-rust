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
        let min_y = self.settings.min_y;
        let height = self.settings.height as usize;
        let cw = self.settings.cell_width;
        let ch = self.settings.cell_height;
        let nx = 16 / cw + 1;
        let nz = 16 / cw + 1;
        let ny = height / ch + 1;

        // 1. Sample density grid at cell corners (5x5x49 for overworld -> fast!)
        let mut grid = vec![0.0f64; nx * nz * ny];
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

        // 2. Sample 4x4 biome columns cleanly on stack (no 1536-entry Vec allocation)
        let mut biome_cols = ["minecraft:plains"; 16];
        for qx in 0..4 {
            for qz in 0..4 {
                let bqx = chunk_x * 4 + qx as i32;
                let bqz = chunk_z * 4 + qz as i32;
                let pt = ClimatePoint::sample(&self.router, bqx, 16, bqz);
                biome_cols[qx * 4 + qz] = pick_biome(self.dim, pt, bqx * 4, bqz * 4);
            }
        }

        // 3. Trilinearly interpolate & fill blocks + surface rules
        let mut blocks = vec![BlockMaterialRole::Air; 16 * 16 * height];
        for lx in 0..16 {
            let cx = lx / cw;
            let fx = (lx % cw) as f64 / (cw as f64);
            for lz in 0..16 {
                let cz = lz / cw;
                let fz = (lz % cw) as f64 / (cw as f64);
                let biome = biome_cols[(lx / 4) * 4 + (lz / 4)];
                let col_base = (lx * 16 + lz) * height;

                for iy in 0..height {
                    let cy = iy / ch;
                    let fy = (iy % ch) as f64 / (ch as f64);
                    let wy = min_y + iy as i32;

                    let d000 = grid[(cx * nz + cz) * ny + cy];
                    let d100 = grid[((cx + 1) * nz + cz) * ny + cy];
                    let d010 = grid[(cx * nz + (cz + 1)) * ny + cy];
                    let d110 = grid[((cx + 1) * nz + (cz + 1)) * ny + cy];
                    let d001 = grid[(cx * nz + cz) * ny + cy + 1];
                    let d101 = grid[((cx + 1) * nz + cz) * ny + cy + 1];
                    let d011 = grid[(cx * nz + (cz + 1)) * ny + cy + 1];
                    let d111 = grid[((cx + 1) * nz + (cz + 1)) * ny + cy + 1];

                    let density =
                        lerp3_f64(fx, fy, fz, d000, d100, d010, d110, d001, d101, d011, d111);

                    let role = if wy <= min_y
                        || (self.dim == DimensionKind::Nether && wy >= min_y + height as i32 - 1)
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
                    } else if wy <= self.settings.sea_level {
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
                }

                // Surface top-down pass (Overworld grass/dirt/sand/snow)
                if self.dim == DimensionKind::Overworld {
                    let mut depth_below_air = 0i32;
                    for iy in (0..height).rev() {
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
                            if wy >= self.settings.sea_level - 2 && depth_below_air <= 4 {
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
                                        if depth_below_air == 1 && wy >= self.settings.sea_level {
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

        ChunkBaseCols {
            min_y,
            height,
            blocks,
            biome_cols,
        }
    }
}
