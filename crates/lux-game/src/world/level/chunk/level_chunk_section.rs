//! port: net.minecraft.world.level.chunk.LevelChunkSection @26.3

use std::sync::{Arc, Mutex, OnceLock};

use bytes::{Buf, BufMut, Bytes, BytesMut};
use lux_core::chunk::{IdMap, Palette, PalettedContainer, SimpleBitStorage, Strategy};
use lux_data::blocks::{BLOCKS, STATE_COUNT};
use lux_data::builtin_registries::BLOCK;
use lux_jcompat::{IntOpenHashMap, mth};

use crate::world::level::block_state_props::is_liquid_state;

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

static BLOCK_STATE_ID_MAP: BlockStateIdMap = BlockStateIdMap;
static BIOME_67_ID_MAP: BiomeIdMap = BiomeIdMap { count: 67 };

pub fn block_strategy() -> Strategy<u16> {
    static STRAT: OnceLock<Strategy<u16>> = OnceLock::new();
    STRAT
        .get_or_init(|| Strategy::for_static_block_states(&BLOCK_STATE_ID_MAP))
        .clone()
}

pub fn biome_strategy(biome_count: i32) -> Strategy<i32> {
    static DEFAULT_67: OnceLock<Strategy<i32>> = OnceLock::new();
    static CUSTOM_CACHE: OnceLock<Mutex<IntOpenHashMap<Strategy<i32>>>> = OnceLock::new();
    if biome_count == 67 {
        return DEFAULT_67
            .get_or_init(|| Strategy::for_static_biomes(&BIOME_67_ID_MAP))
            .clone();
    }
    let cache = CUSTOM_CACHE.get_or_init(|| Mutex::new(IntOpenHashMap::new()));
    let mut guard = cache.lock().expect("biome strategy cache poisoned");
    if let Some(strat) = guard.get(&biome_count) {
        return strat.clone();
    }
    let strat = Strategy::for_biomes(Arc::new(BiomeIdMap { count: biome_count }));
    guard.insert(biome_count, strat.clone());
    strat
}

#[derive(Clone)]
enum SectionStates {
    Uniform(u16),
    Paletted(Box<PalettedContainer<u16>>),
}

#[derive(Clone)]
enum SectionBiomes {
    Uniform {
        biome: i32,
        biome_count: i32,
    },
    Flat2D {
        cols: Arc<[i32; 16]>,
        biome_count: i32,
        cached_wire: Arc<OnceLock<Bytes>>,
    },
    Paletted(Box<PalettedContainer<i32>>),
}

fn flat2d_wire_bytes<'a>(
    cols: &[i32; 16],
    biome_count: i32,
    cache: &'a OnceLock<Bytes>,
) -> &'a [u8] {
    cache
        .get_or_init(|| {
            let pc = flat2d_to_container(cols, biome_count);
            let mut buf = BytesMut::with_capacity(pc.serialized_size());
            pc.write(&mut buf);
            buf.freeze()
        })
        .as_ref()
}

fn flat2d_to_container(cols: &[i32; 16], biome_count: i32) -> PalettedContainer<i32> {
    let mut unique: Vec<i32> = Vec::with_capacity(cols.len());
    let mut col_ids = [0i32; 16];
    for (idx, &bid) in cols.iter().enumerate() {
        let local = if let Some(p) = unique.iter().position(|&v| v == bid) {
            p as i32
        } else {
            let id = unique.len() as i32;
            unique.push(bid);
            id
        };
        col_ids[idx] = local;
    }
    let strat = biome_strategy(biome_count);
    if unique.len() <= 1 {
        return PalettedContainer::new(unique.first().copied().unwrap_or(0), strat);
    }
    if unique.len() <= 8 {
        let bits = mth::ceillog2(unique.len() as i32).max(1);
        let mut values = [0i32; 64];
        for (i, dst) in values.iter_mut().enumerate() {
            let qz = (i >> 2) & 3;
            let qx = i & 3;
            *dst = col_ids[qx * 4 + qz];
        }
        let storage = SimpleBitStorage::from_values(bits, 64, &values);
        return PalettedContainer::from_palette_and_storage(strat, unique, storage);
    }
    let mut pc = PalettedContainer::new(cols[0], strat);
    for qx in 0..4usize {
        for qz in 0..4usize {
            let bid = cols[qx * 4 + qz];
            for qy in 0..4u32 {
                pc.set(qx as u32, qy, qz as u32, bid);
            }
        }
    }
    pc
}

/// One 16x16x16 chunk section (docs/protocol/04 §5), storing uniform/2D sections inline with
/// zero heap allocation until heterogeneous edits arrive.
#[derive(Clone)]
pub struct LevelChunkSection {
    non_empty_block_count: i16,
    fluid_count: i16,
    states: SectionStates,
    biomes: SectionBiomes,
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
            states: SectionStates::Uniform(air),
            biomes: SectionBiomes::Uniform {
                biome: default_biome_id,
                biome_count,
            },
        }
    }

    #[inline]
    pub fn get_block_state(&self, x: u32, y: u32, z: u32) -> u16 {
        match &self.states {
            SectionStates::Uniform(st) => *st,
            SectionStates::Paletted(pc) => pc.get(x, y, z),
        }
    }

    #[inline]
    pub fn get_biome(&self, x: u32, y: u32, z: u32) -> i32 {
        match &self.biomes {
            SectionBiomes::Uniform { biome, .. } => *biome,
            SectionBiomes::Flat2D { cols, .. } => cols[(x as usize) * 4 + (z as usize)],
            SectionBiomes::Paletted(pc) => pc.get(x, y, z),
        }
    }

    fn biomes_mut(&mut self) -> &mut PalettedContainer<i32> {
        let replacement = match &self.biomes {
            SectionBiomes::Uniform { biome, biome_count } => {
                Some(PalettedContainer::new(*biome, biome_strategy(*biome_count)))
            }
            SectionBiomes::Flat2D {
                cols, biome_count, ..
            } => Some(flat2d_to_container(cols, *biome_count)),
            SectionBiomes::Paletted(_) => None,
        };
        if let Some(pc) = replacement {
            self.biomes = SectionBiomes::Paletted(Box::new(pc));
        }
        match &mut self.biomes {
            SectionBiomes::Paletted(pc) => pc,
            _ => unreachable!(),
        }
    }

    pub fn set_biome(&mut self, x: u32, y: u32, z: u32, biome_id: i32) {
        if let SectionBiomes::Uniform { biome, .. } = &self.biomes
            && *biome == biome_id
        {
            return;
        }
        self.biomes_mut().set(x, y, z, biome_id);
    }

    pub fn fill_blocks_uniform(&mut self, state: u16) {
        self.states = SectionStates::Uniform(state);
        self.non_empty_block_count = if is_air_state(state) { 0 } else { 4096 };
        self.fluid_count = if is_liquid_state(state) { 4096 } else { 0 };
    }

    /// Populates the 4096 block section directly from a pre-built local palette (`<= 256` entries)
    /// and YZX-ordered palette indices, avoiding 4096 individual `get_and_set` lookups.
    pub fn fill_blocks_paletted(
        &mut self,
        values: Vec<u16>,
        yzx_ids: &[i32; 4096],
        non_empty_block_count: i16,
        fluid_count: i16,
    ) {
        if values.len() <= 1 {
            let st = values.first().copied().unwrap_or_else(|| air_states()[0]);
            self.fill_blocks_uniform(st);
            return;
        }
        let bits = mth::ceillog2(values.len() as i32).max(4);
        let storage = SimpleBitStorage::from_values(bits, 4096, yzx_ids);
        let pc = PalettedContainer::from_palette_and_storage(block_strategy(), values, storage);
        self.states = SectionStates::Paletted(Box::new(pc));
        self.non_empty_block_count = non_empty_block_count;
        self.fluid_count = fluid_count;
    }

    pub fn fill_biomes_uniform(&mut self, biome_id: i32, biome_count: i32) {
        self.biomes = SectionBiomes::Uniform {
            biome: biome_id,
            biome_count,
        };
    }

    pub fn fill_biomes_2d_shared(&mut self, cols: &Arc<[i32; 16]>, biome_count: i32) {
        let first = cols[0];
        if cols.iter().all(|&b| b == first) {
            self.biomes = SectionBiomes::Uniform {
                biome: first,
                biome_count,
            };
        } else {
            self.biomes = SectionBiomes::Flat2D {
                cols: Arc::clone(cols),
                biome_count,
                cached_wire: Arc::new(OnceLock::new()),
            };
        }
    }

    /// Sets all 4x4x4 quart biomes across a section from a 4x4 column table, keeping a `Uniform`
    /// palette when the entire chunk column shares one biome.
    pub fn fill_biomes_2d(&mut self, cols: &[i32; 16], biome_count: i32) {
        let first = cols[0];
        if cols.iter().all(|&b| b == first) {
            self.biomes = SectionBiomes::Uniform {
                biome: first,
                biome_count,
            };
            return;
        }
        self.biomes = SectionBiomes::Flat2D {
            cols: Arc::new(*cols),
            biome_count,
            cached_wire: Arc::new(OnceLock::new()),
        };
    }

    pub fn fill_biomes_paletted(
        &mut self,
        values: Vec<i32>,
        yzx_ids: &[i32; 64],
        biome_count: i32,
    ) {
        if values.len() <= 1 {
            self.fill_biomes_uniform(values.first().copied().unwrap_or(0), biome_count);
            return;
        }
        let bits = mth::ceillog2(values.len() as i32).max(1);
        let storage = SimpleBitStorage::from_values(bits, 64, yzx_ids);
        let pc = PalettedContainer::from_palette_and_storage(
            biome_strategy(biome_count),
            values,
            storage,
        );
        self.biomes = SectionBiomes::Paletted(Box::new(pc));
    }

    pub fn to_states_container(&self) -> std::borrow::Cow<'_, PalettedContainer<u16>> {
        match &self.states {
            SectionStates::Uniform(st) => {
                std::borrow::Cow::Owned(PalettedContainer::new(*st, block_strategy()))
            }
            SectionStates::Paletted(pc) => std::borrow::Cow::Borrowed(pc),
        }
    }

    pub fn to_biomes_container(&self) -> std::borrow::Cow<'_, PalettedContainer<i32>> {
        match &self.biomes {
            SectionBiomes::Uniform { biome, biome_count } => std::borrow::Cow::Owned(
                PalettedContainer::new(*biome, biome_strategy(*biome_count)),
            ),
            SectionBiomes::Flat2D {
                cols, biome_count, ..
            } => std::borrow::Cow::Owned(flat2d_to_container(cols, *biome_count)),
            SectionBiomes::Paletted(pc) => std::borrow::Cow::Borrowed(pc),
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
        let mut states = PalettedContainer::new(air_states()[0], block_strategy());
        states.read(input)?;
        if let Palette::Single(Some(st)) = states.palette() {
            self.states = SectionStates::Uniform(*st);
        } else {
            self.states = SectionStates::Paletted(Box::new(states));
        }
        let mut biomes = PalettedContainer::new(0, biome_strategy(67));
        biomes.read(input)?;
        if let Palette::Single(Some(bid)) = biomes.palette() {
            self.biomes = SectionBiomes::Uniform {
                biome: *bid,
                biome_count: 67,
            };
        } else {
            self.biomes = SectionBiomes::Paletted(Box::new(biomes));
        }
        Ok(())
    }

    // port: net.minecraft.world.level.chunk.LevelChunkSection#setBlockState(int,int,int,BlockState,boolean) h=cff2ca96
    pub fn set_block_state(&mut self, x: u32, y: u32, z: u32, state: u16) -> u16 {
        let old = match &mut self.states {
            SectionStates::Uniform(cur) => {
                if *cur == state {
                    return state;
                }
                let old_st = *cur;
                let mut pc = PalettedContainer::new(old_st, block_strategy());
                pc.set(x, y, z, state);
                self.states = SectionStates::Paletted(Box::new(pc));
                old_st
            }
            SectionStates::Paletted(pc) => pc.get_and_set(x, y, z, state),
        };
        if !is_air_state(old) {
            self.non_empty_block_count -= 1;
        }
        if !is_air_state(state) {
            self.non_empty_block_count += 1;
        }
        if is_liquid_state(old) {
            self.fluid_count -= 1;
        }
        if is_liquid_state(state) {
            self.fluid_count += 1;
        }
        old
    }

    pub fn has_only_air(&self) -> bool {
        self.non_empty_block_count == 0
    }

    #[inline]
    pub fn uniform_block_state(&self) -> Option<u16> {
        match &self.states {
            SectionStates::Uniform(st) => Some(*st),
            SectionStates::Paletted(pc) => match pc.palette() {
                Palette::Single(st) => Some(st.unwrap_or_else(|| air_states()[0])),
                _ => None,
            },
        }
    }

    #[inline]
    pub fn uniform_biome_id(&self) -> Option<i32> {
        match &self.biomes {
            SectionBiomes::Uniform { biome, .. } => Some(*biome),
            SectionBiomes::Paletted(pc) => match pc.palette() {
                Palette::Single(Some(b)) => Some(*b),
                _ => None,
            },
            SectionBiomes::Flat2D { .. } => None,
        }
    }

    /// Checks in O(palette_size) whether any state in this section's palette satisfies `pred`.
    pub fn any_block_state_matches(&self, pred: impl Fn(u16) -> bool) -> bool {
        match &self.states {
            SectionStates::Uniform(st) => pred(*st),
            SectionStates::Paletted(pc) => match pc.palette() {
                Palette::Single(Some(st)) => pred(*st),
                Palette::Single(None) => pred(0),
                Palette::Linear { values, .. } | Palette::HashMap { values, .. } => {
                    values.iter().any(|&v| pred(v))
                }
                Palette::Global => true,
            },
        }
    }

    // port: net.minecraft.world.level.chunk.LevelChunkSection#write h=8682bb1e
    pub fn write(&self, out: &mut BytesMut) {
        out.put_i16(self.non_empty_block_count);
        out.put_i16(self.fluid_count);
        match &self.states {
            SectionStates::Uniform(st) => {
                out.put_u8(0);
                lux_protocol::codec::write_varint(out, i32::from(*st));
            }
            SectionStates::Paletted(pc) => pc.write(out),
        }
        match &self.biomes {
            SectionBiomes::Uniform { biome, .. } => {
                out.put_u8(0);
                lux_protocol::codec::write_varint(out, *biome);
            }
            SectionBiomes::Flat2D {
                cols,
                biome_count,
                cached_wire,
            } => {
                out.put_slice(flat2d_wire_bytes(cols, *biome_count, cached_wire));
            }
            SectionBiomes::Paletted(pc) => pc.write(out),
        }
    }

    // port: net.minecraft.world.level.chunk.LevelChunkSection#getSerializedSize h=ccb334d0
    pub fn serialized_size(&self) -> usize {
        let states_sz = match &self.states {
            SectionStates::Uniform(st) => 1 + lux_protocol::codec::varint_size(i32::from(*st)),
            SectionStates::Paletted(pc) => pc.serialized_size(),
        };
        let biomes_sz = match &self.biomes {
            SectionBiomes::Uniform { biome, .. } => 1 + lux_protocol::codec::varint_size(*biome),
            SectionBiomes::Flat2D {
                cols,
                biome_count,
                cached_wire,
            } => flat2d_wire_bytes(cols, *biome_count, cached_wire).len(),
            SectionBiomes::Paletted(pc) => pc.serialized_size(),
        };
        4 + states_sz + biomes_sz
    }
}
