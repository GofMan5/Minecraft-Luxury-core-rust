//! port: com.mojang.datafixers.types.Type @1.0

use lux_nbt::CompoundTag;

/// Vanilla DFU `DSL.TypeReference` equivalents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DataFixType {
    Level,
    Player,
    Chunk,
    Hotbar,
    Options,
    Structure,
    Stats,
    SavedData,
    Advancements,
    PoiChunk,
    EntityChunk,
    BlockEntity,
    ItemStack,
    EntityName,
    BlockState,
}

/// Version key matching Mojang DFU: `data_version * 10 + sub_version`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SchemaKey {
    pub version: i32,
    pub sub_version: i32,
}

impl SchemaKey {
    pub const fn new(version: i32) -> Self {
        Self {
            version,
            sub_version: 0,
        }
    }

    pub const fn with_sub(version: i32, sub_version: i32) -> Self {
        Self {
            version,
            sub_version,
        }
    }

    pub const fn packed(self) -> i64 {
        (self.version as i64) * 10 + (self.sub_version as i64)
    }
}

/// Versioned schema describing normalized type layouts at a given DataVersion.
#[derive(Debug, Clone)]
pub struct Schema {
    pub key: SchemaKey,
    pub name: &'static str,
}

/// A deterministic, pure NBT transformation rule targeting one `DataFixType`.
pub trait DataFix: Send + Sync {
    fn name(&self) -> &'static str;
    fn target_type(&self) -> DataFixType;
    fn schema_key(&self) -> SchemaKey;
    fn apply(&self, root: &mut CompoundTag);
}
