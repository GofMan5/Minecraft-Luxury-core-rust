//! port: net.minecraft.world.level.chunk.PalettedContainer @26.3 h=0e0bfb3b
//!
//! Also `Strategy` and `Configuration`. Network form only; the disk codec, `count`,
//! `maybeHas` and the threading detector are not ported (`&mut` already serializes writers).

use std::fmt::Debug;
use std::sync::Arc;

use bytes::{Buf, BufMut, BytesMut};
use lux_jcompat::mth;

use super::bit_storage::{BitStorage, SimpleBitStorage, ZeroBitStorage};
use super::palette::{IdMap, Palette};

/// Which palette a `Configuration::Simple` builds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PaletteKind {
    Single,
    Linear,
    HashMap,
}

/// Palette layout for one bit count; equal configurations let a container keep its data.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Configuration {
    Simple {
        kind: PaletteKind,
        bits: i32,
    },
    Global {
        bits_in_memory: i32,
        bits_in_storage: i32,
    },
}

impl Configuration {
    // port: net.minecraft.world.level.chunk.Configuration$Simple#bitsInMemory h=c23c3951
    pub fn bits_in_memory(self) -> i32 {
        match self {
            Configuration::Simple { bits, .. } => bits,
            Configuration::Global { bits_in_memory, .. } => bits_in_memory,
        }
    }

    // port: net.minecraft.world.level.chunk.Configuration$Simple#bitsInStorage h=69e8cfa4
    pub fn bits_in_storage(self) -> i32 {
        match self {
            Configuration::Simple { bits, .. } => bits,
            Configuration::Global {
                bits_in_storage, ..
            } => bits_in_storage,
        }
    }

    // port: net.minecraft.world.level.chunk.Configuration$Simple#createPalette h=2881c15f
    fn create_palette<T>(self) -> Palette<T> {
        match self {
            Configuration::Simple { kind, bits } => match kind {
                PaletteKind::Single => Palette::Single(None),
                PaletteKind::Linear => Palette::Linear {
                    bits,
                    values: Vec::new(),
                },
                PaletteKind::HashMap => Palette::HashMap {
                    bits,
                    values: Vec::new(),
                },
            },
            Configuration::Global { .. } => Palette::Global,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    BlockStates,
    Biomes,
}

enum GlobalMap<T: 'static> {
    Static(&'static (dyn IdMap<T> + Send + Sync)),
    Shared(Arc<dyn IdMap<T> + Send + Sync>),
}

impl<T: 'static> Clone for GlobalMap<T> {
    fn clone(&self) -> Self {
        match self {
            Self::Static(r) => Self::Static(*r),
            Self::Shared(arc) => Self::Shared(Arc::clone(arc)),
        }
    }
}

/// Size and palette policy of a container (blocks: 16³, biomes: 4³), plus the global map.
pub struct Strategy<T: 'static> {
    global_map: GlobalMap<T>,
    global_palette_bits_in_memory: i32,
    bits_per_axis: i32,
    kind: Kind,
}

impl<T: 'static> Clone for Strategy<T> {
    fn clone(&self) -> Self {
        Strategy {
            global_map: self.global_map.clone(),
            ..*self
        }
    }
}

impl<T: 'static> Strategy<T> {
    // port: net.minecraft.world.level.chunk.Strategy#Strategy(IdMap,int) h=871fb442
    fn new(global_map: GlobalMap<T>, bits_per_axis: i32, kind: Kind) -> Self {
        let size = match &global_map {
            GlobalMap::Static(r) => r.size(),
            GlobalMap::Shared(arc) => arc.size(),
        };
        Strategy {
            global_palette_bits_in_memory: mth::ceillog2(size),
            global_map,
            bits_per_axis,
            kind,
        }
    }

    // port: net.minecraft.world.level.chunk.Strategy#createForBlockStates h=31042bc5
    pub fn for_block_states(registry: Arc<dyn IdMap<T> + Send + Sync>) -> Self {
        Self::new(GlobalMap::Shared(registry), 4, Kind::BlockStates)
    }

    /// Zero-refcount `BlockStates` strategy backed by a static global registry map.
    pub fn for_static_block_states(registry: &'static (dyn IdMap<T> + Send + Sync)) -> Self {
        Self::new(GlobalMap::Static(registry), 4, Kind::BlockStates)
    }

    // port: net.minecraft.world.level.chunk.Strategy#createForBiomes h=b0fd5287
    pub fn for_biomes(registry: Arc<dyn IdMap<T> + Send + Sync>) -> Self {
        Self::new(GlobalMap::Shared(registry), 2, Kind::Biomes)
    }

    /// Zero-refcount `Biomes` strategy backed by a static global registry map.
    pub fn for_static_biomes(registry: &'static (dyn IdMap<T> + Send + Sync)) -> Self {
        Self::new(GlobalMap::Static(registry), 2, Kind::Biomes)
    }

    // port: net.minecraft.world.level.chunk.Strategy#entryCount h=d1c58c7b
    pub fn entry_count(&self) -> i32 {
        1 << (self.bits_per_axis * 3)
    }

    // port: net.minecraft.world.level.chunk.Strategy#getIndex h=4ec99868
    pub fn get_index(&self, x: i32, y: i32, z: i32) -> i32 {
        (((y << self.bits_per_axis) | z) << self.bits_per_axis) | x
    }

    pub fn global_map(&self) -> &(dyn IdMap<T> + Send + Sync) {
        match &self.global_map {
            GlobalMap::Static(r) => *r,
            GlobalMap::Shared(arc) => &**arc,
        }
    }

    /// The per-strategy switch from `createForBlockStates` / `createForBiomes`.
    pub fn configuration_for_bit_count(&self, entry_bits: i32) -> Configuration {
        let simple = |kind, bits| Configuration::Simple { kind, bits };
        match (self.kind, entry_bits) {
            (_, 0) => simple(PaletteKind::Single, 0),
            (Kind::BlockStates, 1..=4) => simple(PaletteKind::Linear, 4),
            (Kind::BlockStates, 5..=8) => simple(PaletteKind::HashMap, entry_bits),
            (Kind::Biomes, 1..=3) => simple(PaletteKind::Linear, entry_bits),
            _ => Configuration::Global {
                bits_in_memory: self.global_palette_bits_in_memory,
                bits_in_storage: entry_bits,
            },
        }
    }

    // port: net.minecraft.world.level.chunk.Strategy#getConfigurationForPaletteSize h=13b1c5e1
    pub fn configuration_for_palette_size(&self, palette_size: i32) -> Configuration {
        self.configuration_for_bit_count(mth::ceillog2(palette_size))
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct Data<T> {
    configuration: Configuration,
    storage: BitStorage,
    palette: Palette<T>,
}

impl<T: Copy + Eq + Debug> Data<T> {
    // port: net.minecraft.world.level.chunk.PalettedContainer$Data#copyFrom h=e81fec44
    fn copy_from(&mut self, old: &Data<T>, global: &dyn IdMap<T>) {
        let value_for = |id| {
            old.palette
                .value_for(id, global)
                .unwrap_or_else(|e| panic!("{e}"))
        };
        if old.palette.size(global) == 1 {
            let value = value_for(0);
            let id = no_resize(self.palette.id_for(value, global), value);
            self.storage.fill(id);
        } else {
            let (mut last_old, mut new_id) = (-1, -1);
            for i in 0..old.storage.size() {
                let old_id = old.storage.get(i);
                if old_id != last_old {
                    let value = value_for(old_id);
                    new_id = no_resize(self.palette.id_for(value, global), value);
                    last_old = old_id;
                }
                self.storage.set(i, new_id);
            }
        }
    }
}

/// `PaletteResize.noResizeExpected`; the value prints with `Debug` in place of `toString`.
fn no_resize<T: Debug>(r: Result<i32, i32>, value: T) -> i32 {
    r.unwrap_or_else(|bits| {
        panic!("Unexpected palette resize, bits = {bits}, added value = {value:?}")
    })
}

/// Section-sized array of `T` stored as palette ids in a `BitStorage`.
pub struct PalettedContainer<T: 'static> {
    strategy: Strategy<T>,
    data: Data<T>,
}

impl<T: Clone + 'static> Clone for PalettedContainer<T> {
    fn clone(&self) -> Self {
        PalettedContainer {
            strategy: self.strategy.clone(),
            data: self.data.clone(),
        }
    }
}

impl<T: Copy + Eq + Debug + 'static> PalettedContainer<T> {
    // port: net.minecraft.world.level.chunk.PalettedContainer#PalettedContainer(T,Strategy) h=0aaab73e
    pub fn new(initial: T, strategy: Strategy<T>) -> Self {
        let data = Self::fresh_data(&strategy, strategy.configuration_for_bit_count(0));
        let mut c = PalettedContainer { strategy, data };
        c.id_for(initial);
        c
    }

    /// Empty data for `configuration` (the non-reuse half of `createOrReuseData`).
    // port: net.minecraft.world.level.chunk.PalettedContainer#createOrReuseData h=ee578cb8
    fn fresh_data(strategy: &Strategy<T>, configuration: Configuration) -> Data<T> {
        let bits = configuration.bits_in_memory();
        let entries = strategy.entry_count();
        Data {
            configuration,
            storage: if bits == 0 {
                BitStorage::Zero(ZeroBitStorage::new(entries))
            } else {
                BitStorage::Simple(SimpleBitStorage::new(bits, entries))
            },
            palette: configuration.create_palette(),
        }
    }

    /// Constructs a populated container directly from pre-built palette values and bit storage,
    /// bypassing element-by-element `get_and_set` lookups during worldgen and disk loads.
    pub fn from_palette_and_storage(
        strategy: Strategy<T>,
        values: Vec<T>,
        storage: SimpleBitStorage,
    ) -> Self {
        debug_assert!(!values.is_empty(), "palette cannot be empty");
        debug_assert_eq!(storage.size(), strategy.entry_count());
        if values.len() == 1 {
            return Self::new(values[0], strategy);
        }
        let bits = storage.bits();
        let configuration = strategy.configuration_for_bit_count(bits);
        let palette = match configuration {
            Configuration::Simple {
                kind: PaletteKind::Linear,
                ..
            } => Palette::Linear {
                bits: configuration.bits_in_memory(),
                values,
            },
            Configuration::Simple {
                kind: PaletteKind::HashMap,
                ..
            } => Palette::HashMap {
                bits: configuration.bits_in_memory(),
                values,
            },
            Configuration::Simple {
                kind: PaletteKind::Single,
                ..
            } => Palette::Single(values.first().copied()),
            Configuration::Global { .. } => Palette::Global,
        };
        Self {
            strategy,
            data: Data {
                configuration,
                storage: BitStorage::Simple(storage),
                palette,
            },
        }
    }

    /// `palette.idFor(value, this)`: resizes through `onResize` when the palette is full.
    fn id_for(&mut self, value: T) -> i32 {
        match self.data.palette.id_for(value, self.strategy.global_map()) {
            Ok(id) => id,
            Err(bits) => self.on_resize(bits, value),
        }
    }

    // port: net.minecraft.world.level.chunk.PalettedContainer#onResize h=5fa799a4
    fn on_resize(&mut self, bits: i32, value: T) -> i32 {
        let configuration = self.strategy.configuration_for_bit_count(bits);
        let old = std::mem::replace(
            &mut self.data,
            Self::fresh_data(&self.strategy, configuration),
        );
        self.data.copy_from(&old, self.strategy.global_map());
        no_resize(
            self.data.palette.id_for(value, self.strategy.global_map()),
            value,
        )
    }

    fn index(&self, x: u32, y: u32, z: u32) -> i32 {
        self.strategy.get_index(x as i32, y as i32, z as i32)
    }

    /// Panics on a palette id with no entry (vanilla throws).
    // port: net.minecraft.world.level.chunk.PalettedContainer#get(int) h=238d488a
    pub fn get(&self, x: u32, y: u32, z: u32) -> T {
        let id = self.data.storage.get(self.index(x, y, z));
        self.value_for(id)
    }

    fn value_for(&self, id: i32) -> T {
        self.data
            .palette
            .value_for(id, self.strategy.global_map())
            .unwrap_or_else(|e| panic!("{e}"))
    }

    // port: net.minecraft.world.level.chunk.PalettedContainer#set(int,int,int,T) h=5a103167
    pub fn set(&mut self, x: u32, y: u32, z: u32, v: T) {
        let index = self.index(x, y, z);
        let id = self.id_for(v);
        self.data.storage.set(index, id);
    }

    /// Stores `v`, returning the previous value.
    // port: net.minecraft.world.level.chunk.PalettedContainer#getAndSet(int,int,int,T) h=89cb9180
    pub fn get_and_set(&mut self, x: u32, y: u32, z: u32, v: T) -> T {
        let index = self.index(x, y, z);
        let id = self.id_for(v);
        let old = self.data.storage.get_and_set(index, id);
        self.value_for(old)
    }

    // port: net.minecraft.world.level.chunk.PalettedContainer$Data#write h=0f1dd652
    pub fn write(&self, w: &mut BytesMut) {
        w.put_u8(self.data.storage.bits() as u8);
        self.data.palette.write(w, self.strategy.global_map());
        for &l in self.data.storage.raw() {
            w.put_i64(l);
        }
    }

    /// Always reads into fresh data (a reused block would be fully overwritten anyway), so
    /// on error the container is unchanged.
    // port: net.minecraft.world.level.chunk.PalettedContainer#read h=a7f7691f
    pub fn read(&mut self, input: &mut impl Buf) -> Result<(), String> {
        let bits = i32::from(input.try_get_i8().map_err(|e| e.to_string())?);
        let configuration = self.strategy.configuration_for_bit_count(bits);
        let global = self.strategy.global_map();
        let mut data = Self::fresh_data(&self.strategy, configuration);
        data.palette.read(input, global)?;
        for l in data.storage.raw_mut() {
            *l = input.try_get_i64().map_err(|e| e.to_string())?;
        }
        // deviation: vanilla keeps ids past the palette and throws later, on `get`.
        let size = data.palette.size(global);
        let mut bad = None;
        data.storage.get_all(|id| {
            if id >= size {
                bad.get_or_insert(id);
            }
        });
        if let Some(id) = bad {
            return Err(format!(
                "Palette id {id} out of range (palette size {size})"
            ));
        }
        self.data = data;
        Ok(())
    }

    // port: net.minecraft.world.level.chunk.PalettedContainer$Data#getSerializedSize h=077faf5d
    pub fn serialized_size(&self) -> usize {
        1 + self
            .data
            .palette
            .serialized_size(self.strategy.global_map())
            + self.data.storage.raw().len() * 8
    }

    // port: net.minecraft.world.level.chunk.PalettedContainer#bitsPerEntry h=b71143c9
    pub fn bits_per_entry(&self) -> i32 {
        self.data.storage.bits()
    }

    pub fn configuration(&self) -> Configuration {
        self.data.configuration
    }

    pub fn storage(&self) -> &BitStorage {
        &self.data.storage
    }

    pub fn value_for_id(&self, id: i32) -> T {
        self.value_for(id)
    }

    pub fn palette(&self) -> &Palette<T> {
        &self.data.palette
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[should_panic(expected = "Unexpected palette resize, bits = 5, added value = 7")]
    fn no_resize_names_the_value() {
        super::no_resize(Err(5), 7);
    }
}
