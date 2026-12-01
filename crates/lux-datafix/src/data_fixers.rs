//! port: net.minecraft.util.datafix.DataFixers @26.3

use lux_data::version;
use lux_jcompat::JavaString;
use lux_nbt::{CompoundTag, Tag};

use crate::fixes::{
    BlockStateFlatteningFix, ChunkHeightAndLayoutFix, EntityChunkMigrationFix,
    ItemStackComponentizationPlayerFix, LevelData26_3Fix,
};
use crate::types::{DataFix, DataFixType};

/// Vanilla DataFixerUpper pipeline holding ordered fixes up to 26.3 (`DATA_VERSION = 5023`).
pub struct DataFixer {
    fixes: Vec<Box<dyn DataFix>>,
}

impl Default for DataFixer {
    fn default() -> Self {
        Self::new_vanilla()
    }
}

impl DataFixer {
    // port: net.minecraft.util.datafix.DataFixers#addFixers h=3e1d2c59
    pub fn new_vanilla() -> Self {
        let mut fixes: Vec<Box<dyn DataFix>> = vec![
            Box::new(BlockStateFlatteningFix),
            Box::new(ChunkHeightAndLayoutFix),
            Box::new(ItemStackComponentizationPlayerFix),
            Box::new(EntityChunkMigrationFix),
            Box::new(LevelData26_3Fix),
        ];
        fixes.sort_by_key(|f| f.schema_key().packed());
        Self { fixes }
    }

    /// Reads the `DataVersion` tag from a root compound (or `Data.DataVersion` for `level.dat`).
    pub fn read_data_version(root: &CompoundTag) -> i32 {
        if let Some(Tag::Int(v)) = root.get("DataVersion") {
            return *v;
        }
        if let Some(Tag::Compound(d)) = root.get("Data")
            && let Some(Tag::Int(v)) = d.get("DataVersion")
        {
            return *v;
        }
        0
    }

    /// Applies all registered `DataFix` rules for `fix_type` whose `schema_key.version > from_version`
    /// and `<= to_version`, then stamps `DataVersion` (and `Data.Version` for `Level`) to `to_version`.
    pub fn update(
        &self,
        fix_type: DataFixType,
        root: &mut CompoundTag,
        from_version: i32,
        to_version: i32,
    ) {
        if from_version >= to_version {
            return;
        }
        for fix in &self.fixes {
            if fix.target_type() == fix_type {
                let v = fix.schema_key().version;
                if v > from_version && v <= to_version {
                    fix.apply(root);
                }
            }
        }
        self.stamp_version(fix_type, root, to_version);
    }

    fn stamp_version(&self, fix_type: DataFixType, root: &mut CompoundTag, to_version: i32) {
        if fix_type == DataFixType::Level
            && let Some(Tag::Compound(data)) = root.get_mut("Data")
        {
            data.insert("DataVersion", Tag::Int(to_version));
            let mut ver = CompoundTag::new();
            ver.insert("Id", Tag::Int(to_version));
            ver.insert("Name", Tag::String(JavaString::from(version::NAME)));
            ver.insert(
                "Series",
                Tag::String(JavaString::from(version::DATA_VERSION_SERIES)),
            );
            ver.insert("Snapshot", Tag::Byte(0));
            data.insert("Version", Tag::Compound(ver));
            return;
        }
        root.insert("DataVersion", Tag::Int(to_version));
    }
}
