//! port: net.minecraft.util.datafix.fixes.ItemStackComponentizationFix @26.3

use lux_jcompat::JavaString;
use lux_nbt::{CompoundTag, ListTag, Tag};

use crate::types::{DataFix, DataFixType, SchemaKey};

/// Maps legacy pre-1.13/1.20.4 block names to vanilla 26.3 names.
pub fn flatten_block_name(name: &str) -> &str {
    match name {
        "minecraft:grass" => "minecraft:short_grass",
        "minecraft:sign" | "minecraft:standing_sign" => "minecraft:oak_sign",
        "minecraft:wall_sign" => "minecraft:oak_wall_sign",
        "minecraft:waterlily" => "minecraft:lily_pad",
        "minecraft:reeds" => "minecraft:sugar_cane",
        "minecraft:noteblock" => "minecraft:note_block",
        "minecraft:mob_spawner" => "minecraft:spawner",
        "minecraft:stone_slab" => "minecraft:smooth_stone_slab",
        "minecraft:wooden_door" => "minecraft:oak_door",
        "minecraft:fence" => "minecraft:oak_fence",
        "minecraft:fence_gate" => "minecraft:oak_fence_gate",
        "minecraft:wooden_pressure_plate" => "minecraft:oak_pressure_plate",
        "minecraft:wooden_button" => "minecraft:oak_button",
        "minecraft:trapdoor" => "minecraft:oak_trapdoor",
        "minecraft:lit_redstone_lamp" => "minecraft:redstone_lamp",
        "minecraft:lit_furnace" => "minecraft:furnace",
        "minecraft:melon_block" => "minecraft:melon",
        "minecraft:brick_block" => "minecraft:bricks",
        "minecraft:snow_layer" => "minecraft:snow",
        _ => name,
    }
}

/// Maps legacy entity IDs to 26.3 entity type identifiers.
pub fn rename_entity_id(name: &str) -> &str {
    match name {
        "minecraft:zombie_pigman" => "minecraft:zombified_piglin",
        "minecraft:xp_orb" => "minecraft:experience_orb",
        "minecraft:xp_bottle" => "minecraft:experience_bottle",
        "minecraft:eye_of_ender_signal" => "minecraft:eye_of_ender",
        "minecraft:fireworks_rocket" => "minecraft:firework_rocket",
        "minecraft:commandblock_minecart" => "minecraft:command_block_minecart",
        "minecraft:snowman" => "minecraft:snow_golem",
        "minecraft:villager_golem" => "minecraft:iron_golem",
        "minecraft:evocation_illager" => "minecraft:evoker",
        "minecraft:vindication_illager" => "minecraft:vindicator",
        "minecraft:illusion_illager" => "minecraft:illusioner",
        _ => name,
    }
}

/// Converts a single legacy `ItemStack` compound (`Count`, `tag: {Damage, display, Enchantments, ...}`)
/// to 1.20.5+ / 26.3 componentized format (`count`, `components`).
pub fn fix_item_stack_compound(stack: &mut CompoundTag) {
    if let Some(Tag::String(id)) = stack.get("id") {
        let id_str = id.to_string();
        let renamed = match id_str.as_str() {
            "minecraft:grass" => "minecraft:short_grass",
            "minecraft:scute" => "minecraft:turtle_scute",
            "minecraft:sign" => "minecraft:oak_sign",
            "minecraft:reeds" => "minecraft:sugar_cane",
            "minecraft:waterlily" => "minecraft:lily_pad",
            other => other,
        };
        if renamed != id_str.as_str() {
            stack.insert("id", Tag::String(JavaString::from(renamed)));
        }
    }

    if let Some(Tag::Byte(c)) = stack.remove("Count") {
        stack.insert("count", Tag::Int(i32::from(c.max(1))));
    } else if let Some(Tag::Int(c)) = stack.remove("Count") {
        stack.insert("count", Tag::Int(c.max(1)));
    }

    let Some(Tag::Compound(mut legacy_tag)) = stack.remove("tag") else {
        return;
    };

    let mut components = match stack.remove("components") {
        Some(Tag::Compound(c)) => c,
        _ => CompoundTag::new(),
    };

    if let Some(dmg) = legacy_tag.remove("Damage") {
        components.insert("minecraft:damage", dmg);
    }
    if let Some(rc) = legacy_tag.remove("RepairCost") {
        components.insert("minecraft:repair_cost", rc);
    }
    if let Some(Tag::Byte(1)) = legacy_tag.remove("Unbreakable") {
        components.insert("minecraft:unbreakable", Tag::Compound(CompoundTag::new()));
    }
    if let Some(Tag::Int(cmd)) = legacy_tag.remove("CustomModelData") {
        let mut floats = ListTag::new();
        floats.push_and_unwrap(Tag::Float(cmd as f32));
        let mut cmd_comp = CompoundTag::new();
        cmd_comp.insert("floats", Tag::List(floats));
        components.insert("minecraft:custom_model_data", Tag::Compound(cmd_comp));
    }

    if let Some(Tag::Compound(mut display)) = legacy_tag.remove("display") {
        if let Some(name_tag) = display.remove("Name") {
            components.insert("minecraft:custom_name", name_tag);
        }
        if let Some(lore_tag) = display.remove("Lore") {
            components.insert("minecraft:lore", lore_tag);
        }
        if let Some(Tag::Int(color)) = display.remove("color") {
            components.insert("minecraft:dyed_color", Tag::Int(color));
        }
    }

    convert_enchantment_list(
        &mut legacy_tag,
        "Enchantments",
        "minecraft:enchantments",
        &mut components,
    );
    convert_enchantment_list(
        &mut legacy_tag,
        "StoredEnchantments",
        "minecraft:stored_enchantments",
        &mut components,
    );

    if !legacy_tag.is_empty() {
        components.insert("minecraft:custom_data", Tag::Compound(legacy_tag));
    }
    if !components.is_empty() {
        stack.insert("components", Tag::Compound(components));
    }
}

fn convert_enchantment_list(
    legacy_tag: &mut CompoundTag,
    legacy_key: &str,
    component_key: &str,
    components: &mut CompoundTag,
) {
    let Some(Tag::List(list)) = legacy_tag.remove(legacy_key) else {
        return;
    };
    let mut levels = CompoundTag::new();
    for entry in list.0.iter() {
        if let Tag::Compound(c) = entry
            && let Some(Tag::String(id)) = c.get("id")
        {
            let lvl = match c.get("lvl") {
                Some(Tag::Short(v)) => i32::from(*v),
                Some(Tag::Int(v)) => *v,
                Some(Tag::Byte(v)) => i32::from(*v),
                _ => 1,
            };
            levels.insert(id.to_string(), Tag::Int(lvl));
        }
    }
    if !levels.is_empty() {
        components.insert(component_key, Tag::Compound(levels));
    }
}

fn fix_item_list(tag: &mut CompoundTag, key: &str) {
    if let Some(Tag::List(mut items)) = tag.remove(key) {
        let mut out = ListTag::new();
        for item in items.0.iter_mut() {
            if let Tag::Compound(mut c) = item.clone() {
                fix_item_stack_compound(&mut c);
                out.push_and_unwrap(Tag::Compound(c));
            } else {
                out.push_and_unwrap(item.clone());
            }
        }
        tag.insert(key, Tag::List(out));
    }
}

/// Fix 1451+: Flatten legacy block names inside chunk section palettes.
pub struct BlockStateFlatteningFix;

impl DataFix for BlockStateFlatteningFix {
    fn name(&self) -> &'static str {
        "BlockStateFlatteningFix"
    }
    fn target_type(&self) -> DataFixType {
        DataFixType::Chunk
    }
    fn schema_key(&self) -> SchemaKey {
        SchemaKey::new(3685)
    }
    fn apply(&self, root: &mut CompoundTag) {
        let sections_key = if root.contains_key("sections") {
            "sections"
        } else {
            "Sections"
        };
        if let Some(Tag::List(mut secs)) = root.remove(sections_key) {
            let mut new_secs = ListTag::new();
            for sec_tag in secs.0.iter_mut() {
                if let Tag::Compound(mut sec) = sec_tag.clone() {
                    if let Some(Tag::Compound(mut bs)) = sec.remove("block_states") {
                        rename_palette(&mut bs, "palette");
                        sec.insert("block_states", Tag::Compound(bs));
                    } else {
                        rename_palette(&mut sec, "Palette");
                    }
                    new_secs.push_and_unwrap(Tag::Compound(sec));
                } else {
                    new_secs.push_and_unwrap(sec_tag.clone());
                }
            }
            root.insert(sections_key, Tag::List(new_secs));
        }
    }
}

fn rename_palette(container: &mut CompoundTag, key: &str) {
    if let Some(Tag::List(pal)) = container.remove(key) {
        let mut out = ListTag::new();
        for entry in pal.0.iter() {
            if let Tag::Compound(mut c) = entry.clone() {
                if let Some(Tag::String(n)) = c.get("Name") {
                    let s = n.to_string();
                    let fixed = flatten_block_name(&s);
                    if fixed != s {
                        c.insert("Name", Tag::String(JavaString::from(fixed)));
                    }
                }
                out.push_and_unwrap(Tag::Compound(c));
            } else {
                out.push_and_unwrap(entry.clone());
            }
        }
        container.insert(key, Tag::List(out));
    }
}

/// Fix 2844/2860: Unwrap pre-1.18 `Level` wrapper and upgrade `Sections`/`TileEntities` -> `sections`/`block_entities`.
pub struct ChunkHeightAndLayoutFix;

impl DataFix for ChunkHeightAndLayoutFix {
    fn name(&self) -> &'static str {
        "ChunkHeightAndLayoutFix"
    }
    fn target_type(&self) -> DataFixType {
        DataFixType::Chunk
    }
    fn schema_key(&self) -> SchemaKey {
        SchemaKey::new(2860)
    }
    fn apply(&self, root: &mut CompoundTag) {
        if let Some(Tag::Compound(mut lvl)) = root.remove("Level") {
            for k in ["xPos", "zPos", "LastUpdate", "InhabitedTime", "isLightOn"] {
                if let Some(v) = lvl.remove(k) {
                    root.insert(k, v);
                }
            }
            if !root.contains_key("yPos") {
                root.insert("yPos", Tag::Int(-4));
            }
            if let Some(st) = lvl.remove("Status") {
                if let Tag::String(s) = st {
                    let full = if s.as_str() == Some("empty") {
                        "minecraft:empty"
                    } else {
                        "minecraft:full"
                    };
                    root.insert("Status", Tag::String(JavaString::from(full)));
                }
            } else {
                root.insert("Status", Tag::String(JavaString::from("minecraft:full")));
            }
            if let Some(Tag::List(secs)) = lvl.remove("Sections") {
                let mut new_secs = ListTag::new();
                for s in secs.0.iter() {
                    if let Tag::Compound(mut sc) = s.clone() {
                        if let Some(pal) = sc.remove("Palette") {
                            let mut bs = CompoundTag::new();
                            bs.insert("palette", pal);
                            if let Some(data) = sc.remove("BlockStates") {
                                bs.insert("data", data);
                            }
                            sc.insert("block_states", Tag::Compound(bs));
                        }
                        new_secs.push_and_unwrap(Tag::Compound(sc));
                    }
                }
                root.insert("sections", Tag::List(new_secs));
            }
            if let Some(be) = lvl.remove("TileEntities") {
                root.insert("block_entities", be);
            }
            if let Some(st) = lvl.remove("Structures") {
                root.insert("structures", st);
            }
        }
        // Upgrade items inside chunk block_entities (chests/furnaces/etc.)
        if let Some(Tag::List(bes)) = root.remove("block_entities") {
            let mut out = ListTag::new();
            for b in bes.0.iter() {
                if let Tag::Compound(mut bc) = b.clone() {
                    fix_item_list(&mut bc, "Items");
                    out.push_and_unwrap(Tag::Compound(bc));
                } else {
                    out.push_and_unwrap(b.clone());
                }
            }
            root.insert("block_entities", Tag::List(out));
        }
    }
}

/// Fix 3837: Componentize player inventory, armor, ender items, and entity equipment.
pub struct ItemStackComponentizationPlayerFix;

impl DataFix for ItemStackComponentizationPlayerFix {
    fn name(&self) -> &'static str {
        "ItemStackComponentizationPlayerFix"
    }
    fn target_type(&self) -> DataFixType {
        DataFixType::Player
    }
    fn schema_key(&self) -> SchemaKey {
        SchemaKey::new(3837)
    }
    fn apply(&self, root: &mut CompoundTag) {
        fix_item_list(root, "Inventory");
        fix_item_list(root, "EnderItems");
        fix_item_list(root, "ArmorItems");
        fix_item_list(root, "HandItems");
        if let Some(Tag::Compound(mut eq)) = root.remove("equipment") {
            for slot in [
                "mainhand", "offhand", "head", "chest", "legs", "feet", "body",
            ] {
                if let Some(Tag::Compound(mut item)) = eq.remove(slot) {
                    fix_item_stack_compound(&mut item);
                    eq.insert(slot, Tag::Compound(item));
                }
            }
            root.insert("equipment", Tag::Compound(eq));
        }
        if let Some(Tag::String(id)) = root.get("id") {
            let s = id.to_string();
            let fixed = rename_entity_id(&s);
            if fixed != s {
                root.insert("id", Tag::String(JavaString::from(fixed)));
            }
        }
    }
}

/// Fix 3950+: Rename legacy entity IDs & componentize items in Entity chunks.
pub struct EntityChunkMigrationFix;

impl DataFix for EntityChunkMigrationFix {
    fn name(&self) -> &'static str {
        "EntityChunkMigrationFix"
    }
    fn target_type(&self) -> DataFixType {
        DataFixType::EntityChunk
    }
    fn schema_key(&self) -> SchemaKey {
        SchemaKey::new(3950)
    }
    fn apply(&self, root: &mut CompoundTag) {
        if let Some(Tag::List(ents)) = root.remove("Entities") {
            let mut out = ListTag::new();
            for e in ents.0.iter() {
                if let Tag::Compound(mut ec) = e.clone() {
                    if let Some(Tag::String(id)) = ec.get("id") {
                        let s = id.to_string();
                        let fixed = rename_entity_id(&s);
                        if fixed != s {
                            ec.insert("id", Tag::String(JavaString::from(fixed)));
                        }
                    }
                    fix_item_list(&mut ec, "ArmorItems");
                    fix_item_list(&mut ec, "HandItems");
                    if let Some(Tag::Compound(mut item)) = ec.remove("Item") {
                        fix_item_stack_compound(&mut item);
                        ec.insert("Item", Tag::Compound(item));
                    }
                    out.push_and_unwrap(Tag::Compound(ec));
                } else {
                    out.push_and_unwrap(e.clone());
                }
            }
            root.insert("Entities", Tag::List(out));
        }
    }
}

/// Fix 4650/5023: Migrate legacy `level.dat` `SpawnX`/`SpawnY`/`SpawnZ` -> `spawn`,
/// rename PascalCase `GameRules` -> 26.3 snake_case `minecraft:*`, and componentize `Data.Player`.
pub struct LevelData26_3Fix;

impl DataFix for LevelData26_3Fix {
    fn name(&self) -> &'static str {
        "LevelData26_3Fix"
    }
    fn target_type(&self) -> DataFixType {
        DataFixType::Level
    }
    fn schema_key(&self) -> SchemaKey {
        SchemaKey::new(4650)
    }
    fn apply(&self, root: &mut CompoundTag) {
        let data = match root.get_mut("Data") {
            Some(Tag::Compound(d)) => d,
            _ => root,
        };

        // 1. Migrate legacy SpawnX/SpawnY/SpawnZ/SpawnAngle -> 26.3 `spawn` compound
        let has_legacy_spawn = data.contains_key("SpawnX")
            || data.contains_key("SpawnY")
            || data.contains_key("SpawnZ");
        if has_legacy_spawn && !data.contains_key("spawn") {
            let sx = match data.remove("SpawnX") {
                Some(Tag::Int(v)) => v,
                _ => 0,
            };
            let sy = match data.remove("SpawnY") {
                Some(Tag::Int(v)) => v,
                _ => 64,
            };
            let sz = match data.remove("SpawnZ") {
                Some(Tag::Int(v)) => v,
                _ => 0,
            };
            let yaw = match data.remove("SpawnAngle") {
                Some(Tag::Float(v)) => v,
                _ => 0.0,
            };
            let mut spawn = CompoundTag::new();
            spawn.insert(
                "dimension",
                Tag::String(JavaString::from("minecraft:overworld")),
            );
            spawn.insert("pos", Tag::IntArray(vec![sx, sy, sz]));
            spawn.insert("yaw", Tag::Float(yaw));
            spawn.insert("pitch", Tag::Float(0.0));
            data.insert("spawn", Tag::Compound(spawn));
        }

        // 2. Migrate legacy PascalCase GameRules to 26.3 snake_case
        if let Some(Tag::Compound(old_gr)) = data.remove("GameRules") {
            let mut new_gr = CompoundTag::new();
            for (k, v) in old_gr.iter() {
                let k_str = k.to_string();
                let mapped = match k_str.as_str() {
                    "doDaylightCycle" => "minecraft:advance_time",
                    "doWeatherCycle" => "minecraft:advance_weather",
                    "doMobSpawning" => "minecraft:spawn_mobs",
                    "keepInventory" => "minecraft:keep_inventory",
                    "mobGriefing" => "minecraft:mob_griefing",
                    "naturalRegeneration" => "minecraft:natural_regeneration",
                    "randomTickSpeed" => "minecraft:random_tick_speed",
                    "showDeathMessages" => "minecraft:show_death_messages",
                    "doFireTick" => "minecraft:fire_spread_radius_around_player",
                    "doImmediateRespawn" => "minecraft:immediate_respawn",
                    "fallDamage" => "minecraft:fall_damage",
                    "fireDamage" => "minecraft:fire_damage",
                    "drowningDamage" => "minecraft:drowning_damage",
                    "pvp" => "minecraft:pvp",
                    other => other,
                };
                new_gr.insert(mapped, v.clone());
            }
            data.insert("GameRules", Tag::Compound(new_gr));
        }

        // 3. Upgrade embedded `Data.Player` if present
        if let Some(Tag::Compound(mut player)) = data.remove("Player") {
            ItemStackComponentizationPlayerFix.apply(&mut player);
            data.insert("Player", Tag::Compound(player));
        }
    }
}
