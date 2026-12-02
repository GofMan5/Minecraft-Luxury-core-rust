//! port: net.minecraft.world.level.chunk.LevelChunkSection @26.3

use std::sync::{Arc, OnceLock};

use bytes::{Buf, BufMut, BytesMut};
use lux_core::chunk::{IdMap, PalettedContainer, Strategy};
use lux_data::blocks::{BLOCKS, STATE_COUNT};
use lux_data::builtin_registries::BLOCK;

#[derive(Debug, Clone, Copy)]
struct BlockStateIdMap;

impl IdMap<u16> for BlockStateIdMap {
    fn get_id(&self, value: u16) -> i32 {
        i32::from(value)
    }

    fn by_id(&self, id: i32) -> Option<u16> {
        u16::try_from(id)
            .ok()
            .filter(|&v| u32::from(v) < STATE_COUNT)
    }

    fn size(&self) -> i32 {
        STATE_COUNT as i32
    }
}

#[derive(Debug, Clone, Copy)]
struct BiomeIdMap {
    count: i32,
}

impl IdMap<i32> for BiomeIdMap {
    fn get_id(&self, value: i32) -> i32 {
        value
    }

    fn by_id(&self, id: i32) -> Option<i32> {
        (0..self.count).contains(&id).then_some(id)
    }

    fn size(&self) -> i32 {
        self.count
    }
}

fn air_states() -> [u16; 3] {
    static AIR: OnceLock<[u16; 3]> = OnceLock::new();
    *AIR.get_or_init(|| {
        let state = |name: &str| {
            let id = BLOCK.id(name).expect("air block in builtin registry") as usize;
            BLOCKS[id].default_state as u16
        };
        [
            state("minecraft:air"),
            state("minecraft:cave_air"),
            state("minecraft:void_air"),
        ]
    })
}

pub fn is_air_state(state: u16) -> bool {
    let [air, cave, void] = air_states();
    state == air || state == cave || state == void
}

pub fn block_strategy() -> Strategy<u16> {
    static STRAT: OnceLock<Strategy<u16>> = OnceLock::new();
    STRAT
        .get_or_init(|| Strategy::for_block_states(Arc::new(BlockStateIdMap)))
        .clone()
}

pub fn biome_strategy(biome_count: i32) -> Strategy<i32> {
    static DEFAULT_67: OnceLock<Strategy<i32>> = OnceLock::new();
    if biome_count == 67 {
        return DEFAULT_67
            .get_or_init(|| Strategy::for_biomes(Arc::new(BiomeIdMap { count: 67 })))
            .clone();
    }
    Strategy::for_biomes(Arc::new(BiomeIdMap { count: biome_count }))
}

/// One 16x16x16 chunk section (docs/protocol/04 §5).
#[derive(Clone)]
pub struct LevelChunkSection {
    non_empty_block_count: i16,
    fluid_count: i16,
    states: PalettedContainer<u16>,
    biomes: PalettedContainer<i32>,
}

impl std::fmt::Debug for LevelChunkSection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LevelChunkSection")
            .field("non_empty_block_count", &self.non_empty_block_count)
            .field("fluid_count", &self.fluid_count)
            .finish()
    }
}

impl LevelChunkSection {
    pub fn new(default_biome_id: i32, biome_count: i32) -> Self {
        let air = air_states()[0];
        Self {
            non_empty_block_count: 0,
            fluid_count: 0,
            states: PalettedContainer::new(air, block_strategy()),
            biomes: PalettedContainer::new(default_biome_id, biome_strategy(biome_count)),
        }
    }

    pub fn get_block_state(&self, x: u32, y: u32, z: u32) -> u16 {
        self.states.get(x, y, z)
    }

    pub fn get_biome(&self, x: u32, y: u32, z: u32) -> i32 {
        self.biomes.get(x, y, z)
    }

    pub fn set_biome(&mut self, x: u32, y: u32, z: u32, biome_id: i32) {
        self.biomes.set(x, y, z, biome_id);
    }

    pub fn fill_blocks_uniform(&mut self, state: u16) {
        self.states = PalettedContainer::new(state, block_strategy());
        self.non_empty_block_count = if is_air_state(state) { 0 } else { 4096 };
    }

    pub fn fill_biomes_uniform(&mut self, biome_id: i32, biome_count: i32) {
        self.biomes = PalettedContainer::new(biome_id, biome_strategy(biome_count));
    }

    pub fn states_container(&self) -> &PalettedContainer<u16> {
        &self.states
    }

    pub fn biomes_container(&self) -> &PalettedContainer<i32> {
        &self.biomes
    }

    /// Sets all 4x4x4 quart biomes across a section from a 4x4 column table, keeping a `Single`
    /// palette when the entire chunk column shares one biome.
    pub fn fill_biomes_2d(&mut self, cols: &[i32; 16], biome_count: i32) {
        let first = cols[0];
        if cols.iter().all(|&b| b == first) {
            self.biomes = PalettedContainer::new(first, biome_strategy(biome_count));
            return;
        }
        for qx in 0..4usize {
            for qz in 0..4usize {
                let bid = cols[qx * 4 + qz];
                for qy in 0..4u32 {
                    self.biomes.set(qx as u32, qy, qz as u32, bid);
                }
            }
        }
    }

    pub fn non_empty_blocks(&self) -> i16 {
        self.non_empty_block_count
    }

    pub fn fluids(&self) -> i16 {
        self.fluid_count
    }

    pub fn read(&mut self, input: &mut impl Buf) -> Result<(), String> {
        self.non_empty_block_count = input.try_get_i16().map_err(|e| e.to_string())?;
        self.fluid_count = input.try_get_i16().map_err(|e| e.to_string())?;
        self.states.read(input)?;
        self.biomes.read(input)?;
        Ok(())
    }

    // port: net.minecraft.world.level.chunk.LevelChunkSection#setBlockState(int,int,int,BlockState,boolean) h=cff2ca96
    pub fn set_block_state(&mut self, x: u32, y: u32, z: u32, state: u16) -> u16 {
        let old = self.states.get_and_set(x, y, z, state);
        if !is_air_state(old) {
            self.non_empty_block_count -= 1;
        }
        if !is_air_state(state) {
            self.non_empty_block_count += 1;
        }
        old
    }

    pub fn has_only_air(&self) -> bool {
        self.non_empty_block_count == 0
    }

    /// Checks in O(palette_size) whether any state in this section's palette satisfies `pred`.
    pub fn any_block_state_matches(&self, pred: impl Fn(u16) -> bool) -> bool {
        use lux_core::chunk::Palette;
        match self.states.palette() {
            Palette::Single(Some(st)) => pred(*st),
            Palette::Single(None) => pred(0),
            Palette::Linear { values, .. } | Palette::HashMap { values, .. } => {
                values.iter().any(|&v| pred(v))
            }
            Palette::Global => true,
        }
    }

    // port: net.minecraft.world.level.chunk.LevelChunkSection#write h=8682bb1e
    pub fn write(&self, out: &mut BytesMut) {
        out.put_i16(self.non_empty_block_count);
        out.put_i16(self.fluid_count);
        self.states.write(out);
        self.biomes.write(out);
    }

    // port: net.minecraft.world.level.chunk.LevelChunkSection#getSerializedSize h=ccb334d0
    pub fn serialized_size(&self) -> usize {
        4 + self.states.serialized_size() + self.biomes.serialized_size()
    }
}
