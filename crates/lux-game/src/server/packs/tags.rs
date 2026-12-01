//! Tag file parsing and topological resolution across ordered datapacks
//! (`docs/protocol/02-configuration.md` §9).

use std::path::Path;

use indexmap::{IndexMap, IndexSet};
use lux_codec::lenient_json;
use lux_core::Identifier;
use lux_data::Registry;
use lux_data::builtin_registries::{
    BLOCK, ENTITY_TYPE, FLUID, GAME_EVENT, ITEM, POINT_OF_INTEREST_TYPE, POTION,
};
use lux_protocol::codec::VarInt;
use lux_protocol::packets::common::TagPayload;
use serde_json::Value;

use crate::server::packs::pack_repository::LoadedPack;
use crate::server::packs::registry_names::SyncedRegistry;
use crate::server::packs::vanilla_pack::PackError;

static STATIC_TAG_REGISTRIES: &[&Registry] = &[
    &BLOCK,
    &ITEM,
    &ENTITY_TYPE,
    &FLUID,
    &GAME_EVENT,
    &POTION,
    &POINT_OF_INTEREST_TYPE,
];

#[derive(Debug, Clone)]
struct TagEntrySpec {
    is_tag: bool,
    id: String,
    required: bool,
}

#[derive(Debug, Clone)]
struct RawTagFile {
    replace: bool,
    values: Vec<TagEntrySpec>,
}

fn normalize_id(raw: &str) -> String {
    if raw.contains(':') {
        raw.to_string()
    } else {
        format!("minecraft:{raw}")
    }
}

fn parse_tag_bytes(bytes: &[u8], tag_label: &str) -> Result<RawTagFile, PackError> {
    let text = std::str::from_utf8(bytes).map_err(|e| PackError::Invalid {
        path: tag_label.to_string(),
        msg: format!("UTF-8 error: {e}"),
    })?;
    let json: Value = lenient_json::parse_str(text).map_err(|e| PackError::Invalid {
        path: tag_label.to_string(),
        msg: e.to_string(),
    })?;
    let replace = json
        .get("replace")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let arr = json
        .get("values")
        .and_then(Value::as_array)
        .ok_or_else(|| PackError::Invalid {
            path: tag_label.to_string(),
            msg: "tag missing values array".into(),
        })?;
    let mut values = Vec::with_capacity(arr.len());
    for item in arr {
        let (raw_id, required) = match item {
            Value::String(s) => (s.as_str(), true),
            Value::Object(map) => {
                let id =
                    map.get("id")
                        .and_then(Value::as_str)
                        .ok_or_else(|| PackError::Invalid {
                            path: tag_label.to_string(),
                            msg: "tag object entry missing id".into(),
                        })?;
                let req = map.get("required").and_then(Value::as_bool).unwrap_or(true);
                (id, req)
            }
            _ => {
                return Err(PackError::Invalid {
                    path: tag_label.to_string(),
                    msg: "invalid tag value entry".into(),
                });
            }
        };
        let (is_tag, bare) = match raw_id.strip_prefix('#') {
            Some(rest) => (true, rest),
            None => (false, raw_id),
        };
        values.push(TagEntrySpec {
            is_tag,
            id: normalize_id(bare),
            required,
        });
    }
    Ok(RawTagFile { replace, values })
}

/// Topological DFS order matching `DependencySorter` (`02-configuration.md` §9.3).
fn dependency_order(raw: &IndexMap<String, Vec<TagEntrySpec>>) -> Vec<String> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum State {
        Visiting,
        Visited,
    }
    fn dfs(
        node: &str,
        raw: &IndexMap<String, Vec<TagEntrySpec>>,
        state: &mut IndexMap<String, State>,
        order: &mut Vec<String>,
    ) {
        if state.contains_key(node) {
            return;
        }
        state.insert(node.to_string(), State::Visiting);
        if let Some(entries) = raw.get(node) {
            for e in entries {
                if e.is_tag && raw.contains_key(&e.id) {
                    dfs(&e.id, raw, state, order);
                }
            }
        }
        state.insert(node.to_string(), State::Visited);
        order.push(node.to_string());
    }

    let mut state = IndexMap::with_capacity(raw.len());
    let mut order = Vec::with_capacity(raw.len());
    for key in raw.keys() {
        dfs(key, raw, &mut state, &mut order);
    }
    order
}

fn resolve_registry_tags_from_packs(
    packs: &[&LoadedPack],
    reg_path: &str,
    lookup: &dyn Fn(&str) -> Option<i32>,
) -> Result<TagPayload, PackError> {
    let category = format!("tags/{reg_path}");
    let mut raw: IndexMap<String, Vec<TagEntrySpec>> = IndexMap::new();

    for pack in packs {
        let files = pack.list_json_resources(&category)?;
        for (ns, rel, bytes) in files {
            let cat_rel = format!("{category}/{rel}");
            if pack.is_filtered(&ns, &cat_rel) {
                continue;
            }
            let stripped = rel.strip_suffix(".json").unwrap_or(&rel);
            let tag_id = format!("{ns}:{stripped}");
            let label = format!("{}#{category}/{rel}", pack.id);
            let parsed = parse_tag_bytes(&bytes, &label)?;
            let slot = raw.entry(tag_id).or_default();
            if parsed.replace {
                slot.clear();
            }
            slot.extend(parsed.values);
        }
    }

    if raw.is_empty() {
        return Ok(Vec::new());
    }

    raw.sort_keys();
    let order = dependency_order(&raw);
    let mut built: IndexMap<String, Vec<i32>> = IndexMap::new();

    for tag_id in order {
        let entries = &raw[&tag_id];
        let mut out: IndexSet<i32> = IndexSet::new();
        let mut missing = Vec::new();

        for e in entries {
            if e.is_tag {
                if let Some(sub) = built.get(&e.id) {
                    for &id in sub {
                        out.insert(id);
                    }
                } else if e.required {
                    missing.push(format!("#{}", e.id));
                }
            } else if let Some(id) = lookup(&e.id) {
                out.insert(id);
            } else if e.required {
                missing.push(e.id.clone());
            }
        }

        if missing.is_empty() {
            built.insert(tag_id, out.into_iter().collect());
        } else {
            return Err(PackError::Invalid {
                path: category,
                msg: format!(
                    "Couldn't load tag {tag_id} as it is missing references: {}",
                    missing.join(", ")
                ),
            });
        }
    }

    let mut payload = Vec::with_capacity(built.len());
    for (tag_id, ids) in built {
        let ident = Identifier::parse(&tag_id).map_err(|e| PackError::Invalid {
            path: category.clone(),
            msg: e.to_string(),
        })?;
        payload.push((ident, ids.into_iter().map(VarInt).collect()));
    }
    Ok(payload)
}

/// Loads and resolves tags across ordered data packs for all network-safe registries (`02-configuration.md` §9.1).
pub fn load_all_tags_from_packs(
    packs: &[&LoadedPack],
    synced: &[SyncedRegistry],
) -> Result<Vec<(Identifier, TagPayload)>, PackError> {
    let mut out = Vec::new();

    for reg in synced {
        let reg_path = reg.name.path();
        let payload = resolve_registry_tags_from_packs(packs, reg_path, &|id| reg.id(id))?;
        if !payload.is_empty() {
            out.push((reg.name.clone(), payload));
        }
    }

    for &reg in STATIC_TAG_REGISTRIES {
        let reg_path = reg.name.strip_prefix("minecraft:").unwrap_or(reg.name);
        let payload = resolve_registry_tags_from_packs(packs, reg_path, &|id| reg.id(id))?;
        if !payload.is_empty() {
            let ident = Identifier::parse(reg.name).map_err(|e| PackError::Invalid {
                path: reg.name.to_string(),
                msg: e.to_string(),
            })?;
            out.push((ident, payload));
        }
    }

    Ok(out)
}

/// Loads and resolves tags from `<minecraft_data_dir>` (`02-configuration.md` §9.1).
pub fn load_all_tags(
    minecraft_data_dir: &Path,
    synced: &[SyncedRegistry],
) -> Result<Vec<(Identifier, TagPayload)>, PackError> {
    let pack = LoadedPack::from_minecraft_dir(minecraft_data_dir);
    load_all_tags_from_packs(&[&pack], synced)
}
