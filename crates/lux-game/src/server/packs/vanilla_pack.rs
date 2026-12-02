//! port: net.minecraft.server.packs.VanillaPackResources @26.3

use std::path::{Path, PathBuf};
use std::sync::Arc;

use bytes::BytesMut;
use indexmap::IndexMap;
use lux_core::Identifier;
use lux_data::version;
use lux_protocol::codec::write_string;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::Rest;
use lux_protocol::packets::common::TagPayload;
use lux_protocol::packets::configuration::{
    ClientboundCustomPayload, ClientboundSelectKnownPacks, KnownPack, RegistryData,
    UpdateEnabledFeatures, UpdateTags,
};

use lux_protocol::packets::play::UpdateRecipes;

use crate::advancements::{AdvancementTree, PlayerAdvancements};
use crate::commands::functions::FunctionLibrary;
use crate::server::packs::pack_repository::{
    PackRepository, resolve_minecraft_data_dir, resolve_world_datapacks_dir,
};
use crate::server::packs::registry_names::{
    SyncedRegistry, builtin_synced_registries, load_synced_registries_from_packs,
};
use crate::server::packs::tags::load_all_tags_from_packs;
use crate::world::item::crafting::RecipeBook;
use crate::world::level::storage::loot::LootLibrary;

#[derive(Debug, thiserror::Error)]
pub enum PackError {
    #[error("vanilla pack not installed at {0} (run `luxd install --jar <server.jar>`)")]
    NotInstalled(String),
    #[error("{path}: {msg}")]
    Invalid { path: String, msg: String },
}

/// Pre-encoded shared configuration packet frames built at startup/reload and reused across all
/// connecting clients via zero-copy `PreparedFrame` clones.
#[derive(Clone)]
pub struct PrebuiltConfigFrames {
    pub brand: PreparedFrame,
    pub enabled_features: PreparedFrame,
    pub select_known_packs: PreparedFrame,
    /// Fast-path ID-only `RegistryData` frames when client accepts all offered `KnownPack`s.
    pub registry_data: Vec<PreparedFrame>,
    pub update_tags: PreparedFrame,
}

/// Pre-encoded Play-state join/reload frames shared across all players via `PreparedFrame` clone.
#[derive(Clone)]
pub struct PrebuiltPlayFrames {
    pub update_recipes: PreparedFrame,
    pub recipe_book_add: PreparedFrame,
    pub advancements_full: PreparedFrame,
}

/// Active data packs (`vanilla` + `world/datapacks/*`), synced registries, tags, and config frames.
#[derive(Clone)]
pub struct VanillaPack {
    pub pack_dir: Option<PathBuf>,
    pub datapacks_dir: Option<PathBuf>,
    pub selected_pack_ids: Vec<String>,
    pub disabled_packs: Vec<String>,
    pub synced_registries: Vec<SyncedRegistry>,
    pub tags: Vec<(Identifier, TagPayload)>,
    pub recipes: Arc<RecipeBook>,
    pub functions: Arc<FunctionLibrary>,
    pub loot_tables: Arc<LootLibrary>,
    pub advancements: Arc<AdvancementTree>,
    pub enchantment_ids: Arc<IndexMap<String, i32>>,
    pub trim_material_ids: Arc<IndexMap<String, i32>>,
    pub trim_pattern_ids: Arc<IndexMap<String, i32>>,
    pub config_frames: PrebuiltConfigFrames,
    pub play_frames: PrebuiltPlayFrames,
    pub offered_packs: Vec<KnownPack>,
    /// True when every entry in `synced_registries` belongs to one of `offered_packs`.
    all_entries_match_offered: bool,
}

impl std::fmt::Debug for VanillaPack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VanillaPack")
            .field("synced_registries", &self.synced_registries.len())
            .field("tag_registries", &self.tags.len())
            .field("selected_packs", &self.selected_pack_ids)
            .finish()
    }
}

impl Default for VanillaPack {
    fn default() -> Self {
        Self::builtin_minimal()
    }
}

impl VanillaPack {
    /// Loads vanilla registries and tags from `dir` plus any enabled datapacks under
    /// `<dir>/world/datapacks` (or `<dir>/datapacks`).
    pub fn load(dir: &Path) -> Result<VanillaPack, PackError> {
        Self::load_with_datapacks(dir, None)
    }

    /// Loads vanilla registries and tags from `dir` and explicit `datapacks_dir` (if provided).
    pub fn load_with_datapacks(
        dir: &Path,
        datapacks_dir: Option<&Path>,
    ) -> Result<VanillaPack, PackError> {
        let repo = PackRepository::discover(dir, datapacks_dir, &[])?
            .ok_or_else(|| PackError::NotInstalled(dir.display().to_string()))?;
        let selected = repo.selected_packs();
        let synced = load_synced_registries_from_packs(&selected)?;
        let tags = load_all_tags_from_packs(&selected, &synced)?;
        let recipes = RecipeBook::from_packs(&selected, &tags);
        let functions = FunctionLibrary::from_packs(&selected);
        let loot_tables = LootLibrary::from_packs(&selected, &tags);
        let advancements = AdvancementTree::from_packs(&selected);
        Ok(Self::from_parts(
            Some(dir.to_path_buf()),
            repo.datapacks_dir.clone(),
            repo.selected.clone(),
            repo.disabled.clone(),
            repo.offered_known_packs(),
            synced,
            tags,
            recipes,
            functions,
            loot_tables,
            advancements,
        ))
    }

    /// Finds an external vanilla data-pack root (`LUX_VANILLA_DIR`, binary directory, or working
    /// directory) when `dir` itself does not yet contain `vanilla/<version>/data/minecraft`.
    pub fn find_external_vanilla_root() -> Option<PathBuf> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(env_dir) = std::env::var_os("LUX_VANILLA_DIR") {
            let base = PathBuf::from(env_dir);
            candidates.push(base.join("generated"));
            candidates.push(base);
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(exe_dir) = exe.parent()
        {
            candidates.push(exe_dir.to_path_buf());
        }
        if let Ok(cwd) = std::env::current_dir() {
            candidates.push(cwd);
        }
        candidates
            .into_iter()
            .find(|c| resolve_minecraft_data_dir(c).is_some())
    }

    /// Returns `true` when vanilla datapacks are discoverable for `dir` without falling back to
    /// jar-free `builtin_minimal()`.
    pub fn has_installed_vanilla(dir: &Path) -> bool {
        resolve_minecraft_data_dir(dir).is_some() || Self::find_external_vanilla_root().is_some()
    }

    /// Loads from `dir` if installed, or falls back to `LUX_VANILLA_DIR`/binary/working-dir packs,
    /// else minimal built-in synced registries (for jar-free integration tests).
    pub fn load_or_builtin(dir: &Path) -> Result<VanillaPack, PackError> {
        if resolve_minecraft_data_dir(dir).is_some() {
            return Self::load(dir);
        }
        let world_dp = resolve_world_datapacks_dir(dir);
        if let Some(ext_root) = Self::find_external_vanilla_root() {
            return Self::load_with_datapacks(&ext_root, world_dp.as_deref());
        }
        let mut pack = Self::builtin_minimal();
        pack.pack_dir = Some(dir.to_path_buf());
        pack.datapacks_dir = world_dp.clone();
        if let Some(dp_dir) = &world_dp {
            let extra = PackRepository::discover_world_only(dp_dir, &[])?;
            if !extra.is_empty() {
                for p in extra {
                    pack.selected_pack_ids.push(p.id);
                }
            }
        }
        Ok(pack)
    }

    /// Jar-free minimal pack using generated synced registry tables and empty tags.
    pub fn builtin_minimal() -> Self {
        let synced = builtin_synced_registries();
        let offered = vec![KnownPack {
            namespace: "minecraft".into(),
            id: "core".into(),
            version: version::ID.into(),
        }];
        Self::from_parts(
            None,
            None,
            vec!["vanilla".into()],
            Vec::new(),
            offered,
            synced,
            Vec::new(),
            RecipeBook::builtin_minimal(),
            FunctionLibrary::default(),
            LootLibrary::builtin_minimal(),
            AdvancementTree::builtin_minimal(),
        )
    }

    /// Reloads packs from disk (`pack_dir` / `datapacks_dir`) without mutating `&self`, suitable
    /// for execution off-tick on `ComputePool` during `/reload`.
    pub fn reload(&self) -> Result<VanillaPack, PackError> {
        match (&self.pack_dir, &self.datapacks_dir) {
            (Some(dir), dp) => {
                if resolve_minecraft_data_dir(dir).is_some() {
                    return Self::load_with_datapacks(dir, dp.as_deref());
                }
                Self::load_or_builtin(dir)
            }
            (None, _) => Ok(Self::builtin_minimal()),
        }
    }

    /// Builds wire `RegistryData` frames tailored to the client's `SelectKnownPacks` response.
    /// Uses precompressed zero-copy frames when all entries belong to `selected`; emits full
    /// network NBT for entries missing from client's known packs or overridden by world datapacks.
    pub fn registry_frames_for(&self, selected: &[KnownPack]) -> Vec<PreparedFrame> {
        let matches_fast_path = self.all_entries_match_offered
            && self
                .offered_packs
                .iter()
                .all(|offered| selected.contains(offered));
        if matches_fast_path {
            return self.config_frames.registry_data.clone();
        }

        self.synced_registries
            .iter()
            .map(|reg| {
                let entries = reg
                    .entries
                    .iter()
                    .map(|e| {
                        let known = e
                            .source_pack
                            .as_ref()
                            .is_some_and(|kp| selected.contains(kp));
                        let data = if known {
                            None
                        } else {
                            Some(e.network_nbt.clone())
                        };
                        (e.name.clone(), data)
                    })
                    .collect();
                let pkt = RegistryData {
                    registry: reg.name.clone(),
                    entries,
                };
                PreparedFrame::new(&pkt).expect("registry_data frame")
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn from_parts(
        pack_dir: Option<PathBuf>,
        datapacks_dir: Option<PathBuf>,
        selected_pack_ids: Vec<String>,
        disabled_packs: Vec<String>,
        offered_packs: Vec<KnownPack>,
        synced_registries: Vec<SyncedRegistry>,
        tags: Vec<(Identifier, TagPayload)>,
        recipes: RecipeBook,
        functions: FunctionLibrary,
        loot_tables: LootLibrary,
        advancements: AdvancementTree,
    ) -> Self {
        let mut brand_bytes = BytesMut::new();
        write_string(&mut brand_bytes, "vanilla", 32767).expect("brand string");
        let brand = PreparedFrame::new(&ClientboundCustomPayload {
            id: Identifier::vanilla("brand"),
            data: Rest(brand_bytes.freeze()),
        })
        .expect("brand frame");

        let enabled_features = PreparedFrame::new(&UpdateEnabledFeatures {
            features: vec![Identifier::vanilla("vanilla")],
        })
        .expect("enabled features frame");

        let select_known_packs = PreparedFrame::new(&ClientboundSelectKnownPacks {
            known_packs: offered_packs.clone(),
        })
        .expect("known packs frame");

        let all_entries_match_offered = synced_registries.iter().all(|reg| {
            reg.entries.iter().all(|e| {
                e.source_pack
                    .as_ref()
                    .is_some_and(|kp| offered_packs.contains(kp))
            })
        });

        let registry_data = synced_registries
            .iter()
            .map(|reg| {
                let entries = reg
                    .entries
                    .iter()
                    .map(|e| {
                        let data = if e
                            .source_pack
                            .as_ref()
                            .is_some_and(|kp| offered_packs.contains(kp))
                        {
                            None
                        } else {
                            Some(e.network_nbt.clone())
                        };
                        (e.name.clone(), data)
                    })
                    .collect();
                let pkt = RegistryData {
                    registry: reg.name.clone(),
                    entries,
                };
                let frame = PreparedFrame::new(&pkt).expect("registry_data frame");
                frame.precompress();
                frame
            })
            .collect();

        let update_tags =
            PreparedFrame::new(&UpdateTags { tags: tags.clone() }).expect("update_tags frame");
        update_tags.precompress();

        let update_recipes = PreparedFrame::new(&UpdateRecipes).expect("update_recipes frame");
        update_recipes.precompress();
        let recipe_book_add = PreparedFrame::new(&recipes.to_recipe_book_add_packet(true))
            .expect("recipe_book_add frame");
        recipe_book_add.precompress();
        let advancements_full =
            PreparedFrame::new(&PlayerAdvancements::default().full_sync_packet(&advancements))
                .expect("advancements_full frame");
        advancements_full.precompress();

        let extract_id_map = |reg_name: &str| -> IndexMap<String, i32> {
            let mut map = IndexMap::new();
            if let Some(reg) = synced_registries
                .iter()
                .find(|r| r.name.to_string() == reg_name)
            {
                for (idx, e) in reg.entries.iter().enumerate() {
                    map.insert(e.name.to_string(), idx as i32);
                }
            }
            map
        };
        let enchantment_ids = Arc::new(extract_id_map("minecraft:enchantment"));
        let trim_material_ids = Arc::new(extract_id_map("minecraft:trim_material"));
        let trim_pattern_ids = Arc::new(extract_id_map("minecraft:trim_pattern"));

        Self {
            pack_dir,
            datapacks_dir,
            selected_pack_ids,
            disabled_packs,
            synced_registries,
            tags,
            recipes: Arc::new(recipes),
            functions: Arc::new(functions),
            loot_tables: Arc::new(loot_tables),
            advancements: Arc::new(advancements),
            enchantment_ids,
            trim_material_ids,
            trim_pattern_ids,
            config_frames: PrebuiltConfigFrames {
                brand,
                enabled_features,
                select_known_packs,
                registry_data,
                update_tags,
            },
            play_frames: PrebuiltPlayFrames {
                update_recipes,
                recipe_book_add,
                advancements_full,
            },
            offered_packs,
            all_entries_match_offered,
        }
    }

    /// Network id of `name` in a synced registry, in the order the client is sent.
    pub fn registry_id(&self, registry: &str, name: &str) -> Option<i32> {
        let full_reg = if registry.contains(':') {
            registry.to_string()
        } else {
            format!("minecraft:{registry}")
        };
        let full_name = if name.contains(':') {
            name.to_string()
        } else {
            format!("minecraft:{name}")
        };
        self.synced_registries
            .iter()
            .find(|r| r.name.to_string() == full_reg)
            .and_then(|r| r.id(&full_name))
    }

    pub fn biome_count(&self) -> i32 {
        self.synced_registries
            .iter()
            .find(|r| r.name.path() == "worldgen/biome")
            .map_or(67, |r| r.entries.len() as i32)
    }
}
