//! Synced registry loading, JSON->NBT conversion, network codec projection, and sorting
//! (`docs/protocol/02-configuration.md` §7–§8).

use std::path::Path;

use indexmap::IndexMap;
use lux_codec::{DynamicOps, JsonOps, NbtOps, lenient_json};
use lux_core::Identifier;
use lux_data::synced_registries;
use lux_data::version;
use lux_nbt::{CompoundTag, Tag};
use lux_protocol::packets::configuration::KnownPack;

use crate::server::packs::pack_repository::LoadedPack;
use crate::server::packs::vanilla_pack::PackError;

#[derive(Debug, Clone)]
pub struct SyncedRegistryEntry {
    pub name: Identifier,
    pub full_nbt: Tag,
    pub network_nbt: Tag,
    pub source_pack: Option<KnownPack>,
}

#[derive(Debug, Clone)]
pub struct SyncedRegistry {
    pub name: Identifier,
    pub entries: Vec<SyncedRegistryEntry>,
    pub by_name: IndexMap<String, i32>,
}

impl SyncedRegistry {
    pub fn id(&self, name: &str) -> Option<i32> {
        self.by_name.get(name).copied()
    }

    pub fn entry_names(&self) -> impl Iterator<Item = &Identifier> {
        self.entries.iter().map(|e| &e.name)
    }
}

/// Non-syncable `EnvironmentAttributes` dropped by `EnvironmentAttributeMap.NETWORK_CODEC`.
const NON_SYNCABLE_ENV_ATTRS: &[&str] = &[
    "minecraft:gameplay/can_start_raid",
    "minecraft:gameplay/bed_rule",
    "minecraft:gameplay/straw_bed_rule",
    "minecraft:gameplay/respawn_anchor_works",
    "minecraft:gameplay/nether_portal_spawns_piglin",
    "minecraft:gameplay/increased_fire_burnout",
    "minecraft:gameplay/eyeblossom_open",
    "minecraft:gameplay/turtle_egg_hatch_chance",
    "minecraft:gameplay/snow_golem_melts",
    "minecraft:gameplay/surface_slime_spawn_chance",
    "minecraft:gameplay/cat_waking_up_gift_chance",
    "minecraft:gameplay/bees_stay_in_hive",
    "minecraft:gameplay/monsters_burn",
    "minecraft:gameplay/can_pillager_patrol_spawn",
    "minecraft:gameplay/natural_mob_spawns",
    "minecraft:gameplay/creature_world_gen_spawn_probability",
    "minecraft:gameplay/villager_activity",
    "minecraft:gameplay/baby_villager_activity",
];

fn is_syncable_env_attr(key: &str) -> bool {
    let normalized = if key.contains(':') {
        key.to_string()
    } else {
        format!("minecraft:{key}")
    };
    !NON_SYNCABLE_ENV_ATTRS.contains(&normalized.as_str())
}

fn filter_env_attr_compound(tag: &mut CompoundTag, field: &str) {
    if let Some(Tag::Compound(inner)) = tag.get(field).cloned() {
        let mut filtered = CompoundTag::new();
        for (k, v) in inner.iter() {
            if k.as_str().is_none_or(is_syncable_env_attr) {
                filtered.insert(k.clone(), v.clone());
            }
        }
        if filtered.is_empty() {
            tag.remove(field);
        } else {
            tag.insert(field.to_string(), Tag::Compound(filtered));
        }
    }
}

fn coerce_float_field(map: &mut CompoundTag, field: &str) {
    let coerced = match map.get(field) {
        Some(Tag::Double(d)) => Some(Tag::Float(*d as f32)),
        Some(Tag::Byte(b)) => Some(Tag::Float(f32::from(*b))),
        Some(Tag::Short(s)) => Some(Tag::Float(f32::from(*s))),
        Some(Tag::Int(i)) => Some(Tag::Float(*i as f32)),
        Some(Tag::Long(l)) => Some(Tag::Float(*l as f32)),
        _ => None,
    };
    if let Some(f) = coerced {
        map.insert(field, f);
    }
}

/// Applies vanilla `RegistryDataLoader.SYNCHRONIZED_REGISTRIES` `NETWORK_CODEC` stripping to a
/// decoded registry entry JSON->NBT compound.
pub fn to_network_nbt(registry_name: &str, full: Tag) -> Tag {
    let Tag::Compound(mut map) = full else {
        return full;
    };
    match registry_name {
        "minecraft:worldgen/biome" => {
            for dropped in [
                "carvers",
                "features",
                "spawners",
                "spawn_costs",
                "creature_spawn_probability",
            ] {
                map.remove(dropped);
            }
            coerce_float_field(&mut map, "temperature");
            coerce_float_field(&mut map, "downfall");
            filter_env_attr_compound(&mut map, "attributes");
        }
        "minecraft:dimension_type" => {
            coerce_float_field(&mut map, "ambient_light");
            filter_env_attr_compound(&mut map, "attributes");
        }
        "minecraft:damage_type" => {
            coerce_float_field(&mut map, "exhaustion");
        }
        "minecraft:timeline" => {
            filter_env_attr_compound(&mut map, "tracks");
        }
        "minecraft:wolf_variant"
        | "minecraft:pig_variant"
        | "minecraft:frog_variant"
        | "minecraft:cat_variant"
        | "minecraft:cow_variant"
        | "minecraft:chicken_variant"
        | "minecraft:zombie_nautilus_variant" => {
            map.remove("spawn_conditions");
        }
        _ => {}
    }
    Tag::Compound(map)
}

/// Loads all 32 synced registries from ordered data packs (lowest to highest priority), converting
/// every lenient-JSON entry via `JsonOps -> NbtOps` and applying `NETWORK_CODEC` stripping.
pub fn load_synced_registries_from_packs(
    packs: &[&LoadedPack],
) -> Result<Vec<SyncedRegistry>, PackError> {
    let mut result = Vec::with_capacity(synced_registries::ALL.len());

    for reg in synced_registries::ALL {
        struct RawRegistryResource {
            full_id: String,
            ns: String,
            rel: String,
            source_pack: Option<KnownPack>,
            bytes: Vec<u8>,
        }

        let reg_path = reg.name.strip_prefix("minecraft:").unwrap_or(reg.name);
        let mut overlaid: IndexMap<String, RawRegistryResource> = IndexMap::new();

        for pack in packs {
            let files = pack.list_json_resources(reg_path)?;
            for (ns, rel, bytes) in files {
                let cat_rel = format!("{reg_path}/{rel}");
                if pack.is_filtered(&ns, &cat_rel) {
                    continue;
                }
                let stripped = rel.strip_suffix(".json").unwrap_or(&rel).to_string();
                let full_id = format!("{ns}:{stripped}");
                overlaid.insert(
                    full_id.clone(),
                    RawRegistryResource {
                        full_id,
                        ns,
                        rel: stripped,
                        source_pack: pack.known_pack.clone(),
                        bytes,
                    },
                );
            }
        }

        if overlaid.is_empty() {
            return Err(PackError::Invalid {
                path: reg.name.to_string(),
                msg: format!("missing synced registry entries for {}", reg.name),
            });
        }

        let mut sorted: Vec<RawRegistryResource> = overlaid.into_values().collect();
        sorted.sort_by(|a, b| {
            let ns_a = if a.ns == "minecraft" {
                ""
            } else {
                a.ns.as_str()
            };
            let ns_b = if b.ns == "minecraft" {
                ""
            } else {
                b.ns.as_str()
            };
            ns_a.cmp(ns_b)
                .then_with(|| a.rel.cmp(&b.rel))
                .then_with(|| a.full_id.cmp(&b.full_id))
        });

        let mut entries = Vec::with_capacity(sorted.len());
        let mut by_name = IndexMap::with_capacity(sorted.len());

        for (idx, item) in sorted.into_iter().enumerate() {
            let RawRegistryResource {
                full_id,
                rel,
                source_pack,
                bytes,
                ..
            } = item;
            let ident = Identifier::parse(&full_id).map_err(|e| PackError::Invalid {
                path: rel.clone(),
                msg: e.to_string(),
            })?;
            let text = std::str::from_utf8(&bytes).map_err(|e| PackError::Invalid {
                path: full_id.clone(),
                msg: format!("UTF-8 error: {e}"),
            })?;
            let json = lenient_json::parse_str(text).map_err(|e| PackError::Invalid {
                path: full_id.clone(),
                msg: format!("JSON parse error: {e}"),
            })?;
            let full_nbt = JsonOps::INSTANCE
                .convert_to(&NbtOps::INSTANCE, &json)
                .result()
                .map_err(|e| PackError::Invalid {
                    path: full_id.clone(),
                    msg: format!("JSON->NBT conversion failed: {e}"),
                })?;
            let network_nbt = to_network_nbt(reg.name, full_nbt.clone());
            by_name.insert(full_id, idx as i32);
            entries.push(SyncedRegistryEntry {
                name: ident,
                full_nbt,
                network_nbt,
                source_pack,
            });
        }

        result.push(SyncedRegistry {
            name: Identifier::parse(reg.name).map_err(|e| PackError::Invalid {
                path: reg.name.to_string(),
                msg: e.to_string(),
            })?,
            entries,
            by_name,
        });
    }

    Ok(result)
}

/// Loads all 32 synced registries from `<minecraft_data_dir>` in vanilla's `SYNCHRONIZED_REGISTRIES`
/// order (`02-configuration.md` §8).
pub fn load_synced_registries(minecraft_data_dir: &Path) -> Result<Vec<SyncedRegistry>, PackError> {
    let pack = LoadedPack::from_minecraft_dir(minecraft_data_dir);
    load_synced_registries_from_packs(&[&pack])
}

/// Fallback built-in table from `lux-data::synced_registries::ALL` (for jar-free unit/integration tests).
pub fn builtin_synced_registries() -> Vec<SyncedRegistry> {
    let core_kp = KnownPack {
        namespace: "minecraft".to_string(),
        id: "core".to_string(),
        version: version::ID.to_string(),
    };
    synced_registries::ALL
        .iter()
        .map(|reg| {
            let mut entries = Vec::with_capacity(reg.entries.len());
            let mut by_name = IndexMap::with_capacity(reg.entries.len());
            for (idx, &name) in reg.entries.iter().enumerate() {
                let ident = Identifier::parse(name).expect("generated synced registry identifier");
                by_name.insert(name.to_string(), idx as i32);
                entries.push(SyncedRegistryEntry {
                    name: ident,
                    full_nbt: Tag::Compound(CompoundTag::new()),
                    network_nbt: Tag::Compound(CompoundTag::new()),
                    source_pack: Some(core_kp.clone()),
                });
            }
            SyncedRegistry {
                name: Identifier::parse(reg.name).expect("generated registry name"),
                entries,
                by_name,
            }
        })
        .collect()
}
