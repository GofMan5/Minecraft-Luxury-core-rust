//! port: net.minecraft.world.item.crafting.RecipeManager @26.3
//!
//! Parses `data/<ns>/recipe/*.json` (`crafting_shaped`, `crafting_shapeless`, `smelting`,
//! `blasting`, `smoking`, `campfire_cooking`, `stonecutting`, `smithing_transform`,
//! `smithing_trim`) with full tag expansion from `VanillaPack`, plus minimal built-in core
//! vanilla recipes when running jar-free.

use indexmap::IndexMap;
use lux_codec::lenient_json;
use lux_core::item::ComponentValue;
use lux_core::{Identifier, ItemStack};
use lux_data::builtin_registries::{DATA_COMPONENT_TYPE, ITEM, RECIPE_BOOK_CATEGORY};
use lux_protocol::codec::OptionalVarInt;
use lux_protocol::packets::common::TagPayload;
use lux_protocol::packets::play::{
    HolderSetWire, RecipeBookAdd, RecipeBookEntryWire, RecipeDisplayWire, SlotDisplayWire,
};
use lux_protocol::types::item_stack::ItemStackTemplate;
use serde_json::Value;

use crate::server::packs::pack_repository::LoadedPack;
use crate::world::inventory::player_inventory::PlayerInventory;
use crate::world::item::item_props::{max_stack_size, normalize_item_name};

#[derive(Debug, Clone)]
pub enum Ingredient {
    Item(Identifier),
    Items(Vec<Identifier>),
}

impl Ingredient {
    pub fn matches(&self, stack: &ItemStack) -> bool {
        if stack.is_empty() {
            return false;
        }
        match self {
            Self::Item(id) => stack.id == *id,
            Self::Items(list) => list.contains(&stack.id),
        }
    }

    pub fn to_slot_display(&self) -> SlotDisplayWire {
        match self {
            Self::Item(id) => ITEM
                .id(&id.to_string())
                .map_or(SlotDisplayWire::Empty, SlotDisplayWire::Item),
            Self::Items(list) => {
                let items: Vec<SlotDisplayWire> = list
                    .iter()
                    .filter_map(|id| ITEM.id(&id.to_string()).map(SlotDisplayWire::Item))
                    .collect();
                if items.is_empty() {
                    SlotDisplayWire::Empty
                } else if items.len() == 1 {
                    items[0].clone()
                } else {
                    SlotDisplayWire::Composite(items)
                }
            }
        }
    }

    pub fn to_holder_set(&self) -> HolderSetWire {
        match self {
            Self::Item(id) => {
                let ids = ITEM.id(&id.to_string()).into_iter().collect();
                HolderSetWire::Ids(ids)
            }
            Self::Items(list) => {
                let ids = list
                    .iter()
                    .filter_map(|id| ITEM.id(&id.to_string()))
                    .collect();
                HolderSetWire::Ids(ids)
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct ShapedRecipe {
    pub id: Identifier,
    pub width: usize,
    pub height: usize,
    pub pattern: Vec<Option<Ingredient>>,
    pub result: ItemStack,
}

#[derive(Debug, Clone)]
pub struct ShapelessRecipe {
    pub id: Identifier,
    pub ingredients: Vec<Ingredient>,
    pub result: ItemStack,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SmeltingKind {
    Smelting,
    Blasting,
    Smoking,
    Campfire,
}

#[derive(Debug, Clone)]
pub struct SmeltingRecipe {
    pub id: Identifier,
    pub kind: SmeltingKind,
    pub ingredient: Ingredient,
    pub result: ItemStack,
    pub experience: f32,
    pub cooking_time: i32,
}

#[derive(Debug, Clone)]
pub struct StonecuttingRecipe {
    pub id: Identifier,
    pub ingredient: Ingredient,
    pub result: ItemStack,
}

#[derive(Debug, Clone)]
pub enum SmithingRecipe {
    Transform {
        id: Identifier,
        template: Option<Ingredient>,
        base: Ingredient,
        addition: Option<Ingredient>,
        result: ItemStack,
    },
    Trim {
        id: Identifier,
        template: Ingredient,
        base: Ingredient,
        addition: Ingredient,
        pattern: Identifier,
    },
}

#[derive(Debug, Clone, Default)]
pub struct RecipeBook {
    pub shaped: Vec<ShapedRecipe>,
    pub shapeless: Vec<ShapelessRecipe>,
    pub smelting: Vec<SmeltingRecipe>,
    pub stonecutting: Vec<StonecuttingRecipe>,
    pub smithing: Vec<SmithingRecipe>,
    smelting_index: IndexMap<(SmeltingKind, Identifier), usize>,
}

impl RecipeBook {
    pub fn from_packs(packs: &[&LoadedPack], tags: &[(Identifier, TagPayload)]) -> Self {
        let mut book = Self::default();
        let item_tag_map = build_item_tag_map(tags);
        let mut by_id: IndexMap<String, Value> = IndexMap::new();

        for pack in packs {
            if let Ok(files) = pack.list_json_resources("recipe") {
                for (ns, rel, bytes) in files {
                    if pack.is_filtered(&ns, &format!("recipe/{rel}")) {
                        continue;
                    }
                    let path_part = rel.strip_suffix(".json").unwrap_or(&rel);
                    let rel_id = format!("{ns}:{path_part}");
                    if let Ok(text) = std::str::from_utf8(&bytes)
                        && let Ok(val) = lenient_json::parse_str(text)
                    {
                        by_id.insert(rel_id, val);
                    }
                }
            }
        }

        for (id_str, val) in by_id {
            let Ok(rid) = Identifier::parse(&id_str) else {
                continue;
            };
            parse_recipe_json(rid, &val, &item_tag_map, &mut book);
        }

        if book.shaped.is_empty()
            && book.shapeless.is_empty()
            && book.smelting.is_empty()
            && book.stonecutting.is_empty()
            && book.smithing.is_empty()
        {
            return Self::builtin_minimal();
        }
        book.rebuild_indexes();
        book
    }

    pub fn builtin_minimal() -> Self {
        let mut book = Self::default();
        let logs = Ingredient::Items(vec![
            Identifier::vanilla("oak_log"),
            Identifier::vanilla("spruce_log"),
            Identifier::vanilla("birch_log"),
            Identifier::vanilla("jungle_log"),
            Identifier::vanilla("acacia_log"),
            Identifier::vanilla("dark_oak_log"),
        ]);
        let planks = Ingredient::Items(vec![
            Identifier::vanilla("oak_planks"),
            Identifier::vanilla("spruce_planks"),
            Identifier::vanilla("birch_planks"),
            Identifier::vanilla("jungle_planks"),
            Identifier::vanilla("acacia_planks"),
            Identifier::vanilla("dark_oak_planks"),
        ]);
        let cobble = Ingredient::Item(Identifier::vanilla("cobblestone"));
        let stick = Ingredient::Item(Identifier::vanilla("stick"));
        let coal = Ingredient::Items(vec![
            Identifier::vanilla("coal"),
            Identifier::vanilla("charcoal"),
        ]);

        book.shapeless.push(ShapelessRecipe {
            id: Identifier::vanilla("oak_planks"),
            ingredients: vec![logs],
            result: ItemStack::new(Identifier::vanilla("oak_planks"), 4),
        });
        book.shaped.push(ShapedRecipe {
            id: Identifier::vanilla("stick"),
            width: 1,
            height: 2,
            pattern: vec![Some(planks.clone()), Some(planks.clone())],
            result: ItemStack::new(Identifier::vanilla("stick"), 4),
        });
        book.shaped.push(ShapedRecipe {
            id: Identifier::vanilla("crafting_table"),
            width: 2,
            height: 2,
            pattern: vec![
                Some(planks.clone()),
                Some(planks.clone()),
                Some(planks.clone()),
                Some(planks.clone()),
            ],
            result: ItemStack::new(Identifier::vanilla("crafting_table"), 1),
        });
        book.shaped.push(ShapedRecipe {
            id: Identifier::vanilla("chest"),
            width: 3,
            height: 3,
            pattern: vec![
                Some(planks.clone()),
                Some(planks.clone()),
                Some(planks.clone()),
                Some(planks.clone()),
                None,
                Some(planks.clone()),
                Some(planks.clone()),
                Some(planks.clone()),
                Some(planks.clone()),
            ],
            result: ItemStack::new(Identifier::vanilla("chest"), 1),
        });
        book.shaped.push(ShapedRecipe {
            id: Identifier::vanilla("furnace"),
            width: 3,
            height: 3,
            pattern: vec![
                Some(cobble.clone()),
                Some(cobble.clone()),
                Some(cobble.clone()),
                Some(cobble.clone()),
                None,
                Some(cobble.clone()),
                Some(cobble.clone()),
                Some(cobble.clone()),
                Some(cobble.clone()),
            ],
            result: ItemStack::new(Identifier::vanilla("furnace"), 1),
        });
        book.shaped.push(ShapedRecipe {
            id: Identifier::vanilla("torch"),
            width: 1,
            height: 2,
            pattern: vec![Some(coal), Some(stick.clone())],
            result: ItemStack::new(Identifier::vanilla("torch"), 4),
        });
        book.shaped.push(ShapedRecipe {
            id: Identifier::vanilla("wooden_pickaxe"),
            width: 3,
            height: 3,
            pattern: vec![
                Some(planks.clone()),
                Some(planks.clone()),
                Some(planks),
                None,
                Some(stick.clone()),
                None,
                None,
                Some(stick.clone()),
                None,
            ],
            result: ItemStack::new(Identifier::vanilla("wooden_pickaxe"), 1),
        });
        book.shaped.push(ShapedRecipe {
            id: Identifier::vanilla("stone_pickaxe"),
            width: 3,
            height: 3,
            pattern: vec![
                Some(cobble.clone()),
                Some(cobble.clone()),
                Some(cobble),
                None,
                Some(stick.clone()),
                None,
                None,
                Some(stick),
                None,
            ],
            result: ItemStack::new(Identifier::vanilla("stone_pickaxe"), 1),
        });

        for (raw, out, xp) in [
            ("iron_ore", "iron_ingot", 0.7),
            ("raw_iron", "iron_ingot", 0.7),
            ("gold_ore", "gold_ingot", 1.0),
            ("raw_gold", "gold_ingot", 1.0),
            ("cobblestone", "stone", 0.1),
            ("sand", "glass", 0.1),
            ("oak_log", "charcoal", 0.15),
        ] {
            book.smelting.push(SmeltingRecipe {
                id: Identifier::vanilla(out),
                kind: SmeltingKind::Smelting,
                ingredient: Ingredient::Item(Identifier::vanilla(raw)),
                result: ItemStack::new(Identifier::vanilla(out), 1),
                experience: xp,
                cooking_time: 200,
            });
        }
        book.stonecutting.push(StonecuttingRecipe {
            id: Identifier::vanilla("stone_bricks_from_stone_stonecutting"),
            ingredient: Ingredient::Item(Identifier::vanilla("stone")),
            result: ItemStack::new(Identifier::vanilla("stone_bricks"), 1),
        });
        book.stonecutting.push(StonecuttingRecipe {
            id: Identifier::vanilla("stone_slab_from_stone_stonecutting"),
            ingredient: Ingredient::Item(Identifier::vanilla("stone")),
            result: ItemStack::new(Identifier::vanilla("stone_slab"), 2),
        });
        book.smithing.push(SmithingRecipe::Transform {
            id: Identifier::vanilla("netherite_chestplate_smithing"),
            template: Some(Ingredient::Item(Identifier::vanilla(
                "netherite_upgrade_smithing_template",
            ))),
            base: Ingredient::Item(Identifier::vanilla("diamond_chestplate")),
            addition: Some(Ingredient::Item(Identifier::vanilla("netherite_ingot"))),
            result: ItemStack::new(Identifier::vanilla("netherite_chestplate"), 1),
        });
        book.rebuild_indexes();
        book
    }

    pub fn rebuild_indexes(&mut self) {
        self.smelting_index.clear();
        for (idx, r) in self.smelting.iter().enumerate() {
            match &r.ingredient {
                Ingredient::Item(id) => {
                    self.smelting_index
                        .entry((r.kind, id.clone()))
                        .or_insert(idx);
                }
                Ingredient::Items(list) => {
                    for id in list {
                        self.smelting_index
                            .entry((r.kind, id.clone()))
                            .or_insert(idx);
                    }
                }
            }
        }
    }

    pub fn match_crafting(
        &self,
        grid: &[ItemStack],
        grid_w: usize,
        grid_h: usize,
    ) -> Option<ItemStack> {
        let (trimmed, tw, th) = trim_grid(grid, grid_w, grid_h);
        if tw == 0 || th == 0 {
            return None;
        }
        for r in &self.shaped {
            if r.width == tw
                && r.height == th
                && (matches_shaped(&r.pattern, &trimmed, tw, th, false)
                    || matches_shaped(&r.pattern, &trimmed, tw, th, true))
            {
                return Some(r.result.clone());
            }
        }
        let non_empty: Vec<&ItemStack> = grid.iter().filter(|s| !s.is_empty()).collect();
        for r in &self.shapeless {
            if r.ingredients.len() == non_empty.len()
                && matches_shapeless(&r.ingredients, &non_empty)
            {
                return Some(r.result.clone());
            }
        }
        None
    }

    pub fn match_smelting(&self, input: &ItemStack, kind: SmeltingKind) -> Option<&SmeltingRecipe> {
        if input.is_empty() {
            return None;
        }
        if !self.smelting_index.is_empty() {
            return self
                .smelting_index
                .get(&(kind, input.id.clone()))
                .map(|&idx| &self.smelting[idx]);
        }
        self.smelting
            .iter()
            .find(|r| r.kind == kind && r.ingredient.matches(input))
    }

    pub fn match_stonecutting(&self, input: &ItemStack) -> Vec<&StonecuttingRecipe> {
        if input.is_empty() {
            return Vec::new();
        }
        self.stonecutting
            .iter()
            .filter(|r| r.ingredient.matches(input))
            .collect()
    }

    pub fn match_smithing(
        &self,
        template: &ItemStack,
        base: &ItemStack,
        addition: &ItemStack,
        trim_materials: &IndexMap<String, i32>,
        trim_patterns: &IndexMap<String, i32>,
    ) -> Option<ItemStack> {
        if base.is_empty() {
            return None;
        }
        for r in &self.smithing {
            match r {
                SmithingRecipe::Transform {
                    template: req_t,
                    base: req_b,
                    addition: req_a,
                    result,
                    ..
                } => {
                    let t_ok = req_t
                        .as_ref()
                        .map_or(template.is_empty(), |ing| ing.matches(template));
                    let a_ok = req_a
                        .as_ref()
                        .map_or(addition.is_empty(), |ing| ing.matches(addition));
                    if t_ok && a_ok && req_b.matches(base) {
                        let mut out = result.clone();
                        // Copy base components onto upgraded item
                        for (cid, val) in base.components.entries() {
                            out.components.put(*cid, val.clone());
                        }
                        return Some(out);
                    }
                }
                SmithingRecipe::Trim {
                    template: req_t,
                    base: req_b,
                    addition: req_a,
                    pattern,
                    ..
                } => {
                    if req_t.matches(template) && req_b.matches(base) && req_a.matches(addition) {
                        let mat_name = trim_material_for_item(addition.id.path());
                        let mat_id = trim_materials.get(mat_name).copied().unwrap_or(0);
                        let pat_id = trim_patterns
                            .get(&pattern.to_string())
                            .copied()
                            .unwrap_or(0);
                        let mut out = base.clone();
                        if let Some(cid) = DATA_COMPONENT_TYPE.id("minecraft:trim") {
                            out.components.put(
                                cid,
                                Some(ComponentValue::Trim {
                                    material: mat_id,
                                    pattern: pat_id,
                                }),
                            );
                        }
                        return Some(out);
                    }
                }
            }
        }
        None
    }

    pub fn all_recipe_ids(&self) -> Vec<Identifier> {
        let mut ids = Vec::with_capacity(
            self.shaped.len()
                + self.shapeless.len()
                + self.smelting.len()
                + self.stonecutting.len()
                + self.smithing.len(),
        );
        for r in &self.shaped {
            ids.push(r.id.clone());
        }
        for r in &self.shapeless {
            ids.push(r.id.clone());
        }
        for r in &self.smelting {
            ids.push(r.id.clone());
        }
        for r in &self.stonecutting {
            ids.push(r.id.clone());
        }
        for r in &self.smithing {
            match r {
                SmithingRecipe::Transform { id, .. } | SmithingRecipe::Trim { id, .. } => {
                    ids.push(id.clone());
                }
            }
        }
        ids
    }

    pub fn recipe_index(&self, id: &Identifier) -> Option<i32> {
        self.all_recipe_ids()
            .iter()
            .position(|rid| rid == id)
            .map(|i| i as i32)
    }

    pub fn to_recipe_book_add_packet(&self, replace: bool) -> RecipeBookAdd {
        let mut entries = Vec::new();
        let mut next_id = 0i32;

        let craft_table = ITEM
            .id("minecraft:crafting_table")
            .map_or(SlotDisplayWire::Empty, SlotDisplayWire::Item);
        let furnace_station = ITEM
            .id("minecraft:furnace")
            .map_or(SlotDisplayWire::Empty, SlotDisplayWire::Item);
        let stonecutter_station = ITEM
            .id("minecraft:stonecutter")
            .map_or(SlotDisplayWire::Empty, SlotDisplayWire::Item);
        let smithing_station = ITEM
            .id("minecraft:smithing_table")
            .map_or(SlotDisplayWire::Empty, SlotDisplayWire::Item);

        let cat_craft = RECIPE_BOOK_CATEGORY
            .id("minecraft:crafting_misc")
            .unwrap_or(0);
        let cat_furnace = RECIPE_BOOK_CATEGORY
            .id("minecraft:furnace_misc")
            .unwrap_or(0);
        let cat_stonecutter = RECIPE_BOOK_CATEGORY
            .id("minecraft:stonecutter")
            .unwrap_or(0);
        let cat_smithing = RECIPE_BOOK_CATEGORY.id("minecraft:smithing").unwrap_or(0);

        for r in &self.shaped {
            let Some(res_slot) = stack_to_slot_display(&r.result) else {
                next_id += 1;
                continue;
            };
            let ingredients = r
                .pattern
                .iter()
                .map(|o| {
                    o.as_ref()
                        .map_or(SlotDisplayWire::Empty, Ingredient::to_slot_display)
                })
                .collect();
            let reqs: Vec<HolderSetWire> = r
                .pattern
                .iter()
                .flatten()
                .map(Ingredient::to_holder_set)
                .collect();
            entries.push(RecipeBookEntryWire {
                id: next_id,
                display: RecipeDisplayWire::Shaped {
                    width: r.width as i32,
                    height: r.height as i32,
                    ingredients,
                    result: res_slot,
                    crafting_station: craft_table.clone(),
                },
                group: OptionalVarInt(None),
                category: cat_craft,
                crafting_requirements: Some(reqs),
                flags: 1,
            });
            next_id += 1;
        }

        for r in &self.shapeless {
            let Some(res_slot) = stack_to_slot_display(&r.result) else {
                next_id += 1;
                continue;
            };
            let ingredients = r
                .ingredients
                .iter()
                .map(Ingredient::to_slot_display)
                .collect();
            let reqs = r
                .ingredients
                .iter()
                .map(Ingredient::to_holder_set)
                .collect();
            entries.push(RecipeBookEntryWire {
                id: next_id,
                display: RecipeDisplayWire::Shapeless {
                    ingredients,
                    result: res_slot,
                    crafting_station: craft_table.clone(),
                },
                group: OptionalVarInt(None),
                category: cat_craft,
                crafting_requirements: Some(reqs),
                flags: 1,
            });
            next_id += 1;
        }

        for r in &self.smelting {
            let Some(res_slot) = stack_to_slot_display(&r.result) else {
                next_id += 1;
                continue;
            };
            let cat = match r.kind {
                SmeltingKind::Blasting => RECIPE_BOOK_CATEGORY
                    .id("minecraft:blast_furnace_misc")
                    .unwrap_or(cat_furnace),
                SmeltingKind::Smoking => RECIPE_BOOK_CATEGORY
                    .id("minecraft:smoker_food")
                    .unwrap_or(cat_furnace),
                SmeltingKind::Campfire => RECIPE_BOOK_CATEGORY
                    .id("minecraft:campfire")
                    .unwrap_or(cat_furnace),
                SmeltingKind::Smelting => cat_furnace,
            };
            entries.push(RecipeBookEntryWire {
                id: next_id,
                display: RecipeDisplayWire::Furnace {
                    ingredient: r.ingredient.to_slot_display(),
                    fuel: SlotDisplayWire::AnyFuel,
                    result: res_slot,
                    crafting_station: furnace_station.clone(),
                    duration: r.cooking_time,
                    experience: r.experience,
                },
                group: OptionalVarInt(None),
                category: cat,
                crafting_requirements: Some(vec![r.ingredient.to_holder_set()]),
                flags: 1,
            });
            next_id += 1;
        }

        for r in &self.stonecutting {
            let Some(res_slot) = stack_to_slot_display(&r.result) else {
                next_id += 1;
                continue;
            };
            entries.push(RecipeBookEntryWire {
                id: next_id,
                display: RecipeDisplayWire::Stonecutter {
                    input: r.ingredient.to_slot_display(),
                    result: res_slot,
                    crafting_station: stonecutter_station.clone(),
                },
                group: OptionalVarInt(None),
                category: cat_stonecutter,
                crafting_requirements: Some(vec![r.ingredient.to_holder_set()]),
                flags: 1,
            });
            next_id += 1;
        }

        for r in &self.smithing {
            match r {
                SmithingRecipe::Transform {
                    template,
                    base,
                    addition,
                    result,
                    ..
                } => {
                    let Some(res_slot) = stack_to_slot_display(result) else {
                        next_id += 1;
                        continue;
                    };
                    let mut reqs = vec![base.to_holder_set()];
                    if let Some(t) = template {
                        reqs.push(t.to_holder_set());
                    }
                    if let Some(a) = addition {
                        reqs.push(a.to_holder_set());
                    }
                    entries.push(RecipeBookEntryWire {
                        id: next_id,
                        display: RecipeDisplayWire::Smithing {
                            template: template
                                .as_ref()
                                .map_or(SlotDisplayWire::Empty, Ingredient::to_slot_display),
                            base: base.to_slot_display(),
                            addition: addition
                                .as_ref()
                                .map_or(SlotDisplayWire::Empty, Ingredient::to_slot_display),
                            result: res_slot,
                            crafting_station: smithing_station.clone(),
                        },
                        group: OptionalVarInt(None),
                        category: cat_smithing,
                        crafting_requirements: Some(reqs),
                        flags: 1,
                    });
                }
                SmithingRecipe::Trim {
                    template,
                    base,
                    addition,
                    ..
                } => {
                    entries.push(RecipeBookEntryWire {
                        id: next_id,
                        display: RecipeDisplayWire::Smithing {
                            template: template.to_slot_display(),
                            base: base.to_slot_display(),
                            addition: addition.to_slot_display(),
                            result: base.to_slot_display(),
                            crafting_station: smithing_station.clone(),
                        },
                        group: OptionalVarInt(None),
                        category: cat_smithing,
                        crafting_requirements: Some(vec![
                            template.to_holder_set(),
                            base.to_holder_set(),
                            addition.to_holder_set(),
                        ]),
                        flags: 1,
                    });
                }
            }
            next_id += 1;
        }

        RecipeBookAdd { entries, replace }
    }

    pub fn place_recipe_grid(
        &self,
        recipe_id: i32,
        inv: &mut PlayerInventory,
        grid_w: usize,
        grid_h: usize,
        craft: &mut [ItemStack],
        use_max: bool,
    ) -> bool {
        let idx = usize::try_from(recipe_id).ok();
        let Some(idx) = idx else {
            return false;
        };
        let mut needed: Vec<(usize, Ingredient)> = Vec::new();
        if idx < self.shaped.len() {
            let r = &self.shaped[idx];
            if r.width > grid_w || r.height > grid_h {
                return false;
            }
            for y in 0..r.height {
                for x in 0..r.width {
                    if let Some(ing) = &r.pattern[y * r.width + x] {
                        needed.push((y * grid_w + x, ing.clone()));
                    }
                }
            }
        } else {
            let sl_idx = idx - self.shaped.len();
            if sl_idx >= self.shapeless.len() {
                return false;
            }
            let r = &self.shapeless[sl_idx];
            if r.ingredients.len() > grid_w * grid_h {
                return false;
            }
            for (slot, ing) in r.ingredients.iter().enumerate() {
                needed.push((slot, ing.clone()));
            }
        }

        // Return current craft items back to player inventory first
        for s in craft.iter_mut() {
            if !s.is_empty() {
                let mut tmp = std::mem::replace(s, ItemStack::empty());
                inv.add(&mut tmp);
                if !tmp.is_empty() {
                    *s = tmp;
                    return false;
                }
            }
        }

        let rounds = if use_max { 64 } else { 1 };
        let mut placed_any = false;
        for _ in 0..rounds {
            let mut round_stacks: Vec<(usize, ItemStack)> = Vec::with_capacity(needed.len());
            let mut ok = true;
            // Temporarily pull 1 matching item per slot from inventory
            for &(slot, ref ing) in &needed {
                let mut found = None;
                for i in 0..36 {
                    let st = inv.get_inv_slot(i);
                    if ing.matches(st) {
                        found = Some(i);
                        break;
                    }
                }
                if let Some(i) = found {
                    let mut cur = inv.get_inv_slot(i).clone();
                    let one = cur.split(1);
                    inv.set_inv_slot(
                        i,
                        if cur.is_empty() {
                            ItemStack::empty()
                        } else {
                            cur
                        },
                    );
                    round_stacks.push((slot, one));
                } else {
                    ok = false;
                    break;
                }
            }
            if !ok {
                for (_, mut st) in round_stacks {
                    inv.add(&mut st);
                }
                break;
            }
            for (slot, one) in round_stacks {
                if craft[slot].is_empty() {
                    craft[slot] = one;
                } else if ItemStack::is_same_item_same_components(&craft[slot], &one)
                    && craft[slot].count() < max_stack_size(&craft[slot])
                {
                    craft[slot].grow(1);
                } else {
                    let mut rem = one;
                    inv.add(&mut rem);
                }
            }
            placed_any = true;
        }
        placed_any
    }
}

fn stack_to_slot_display(stack: &ItemStack) -> Option<SlotDisplayWire> {
    if stack.is_empty() {
        return None;
    }
    if stack.count() == 1 && stack.components.is_empty() {
        ITEM.id(&stack.id.to_string()).map(SlotDisplayWire::Item)
    } else {
        Some(SlotDisplayWire::ItemStack(ItemStackTemplate {
            item: stack.id.clone(),
            count: stack.count(),
            components: stack.components.clone(),
        }))
    }
}

fn trim_material_for_item(item_bare: &str) -> &'static str {
    match item_bare {
        "iron_ingot" => "minecraft:iron",
        "gold_ingot" => "minecraft:gold",
        "diamond" => "minecraft:diamond",
        "emerald" => "minecraft:emerald",
        "lapis_lazuli" => "minecraft:lapis",
        "redstone" => "minecraft:redstone",
        "quartz" => "minecraft:quartz",
        "copper_ingot" => "minecraft:copper",
        "amethyst_shard" => "minecraft:amethyst",
        "netherite_ingot" => "minecraft:netherite",
        "resin_brick" => "minecraft:resin",
        _ => "minecraft:iron",
    }
}

fn trim_grid(grid: &[ItemStack], w: usize, h: usize) -> (Vec<&ItemStack>, usize, usize) {
    let mut min_x = w;
    let mut max_x = 0usize;
    let mut min_y = h;
    let mut max_y = 0usize;
    let mut any = false;
    for y in 0..h {
        for x in 0..w {
            if !grid[y * w + x].is_empty() {
                any = true;
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
    }
    if !any {
        return (Vec::new(), 0, 0);
    }
    let tw = max_x - min_x + 1;
    let th = max_y - min_y + 1;
    let mut out = Vec::with_capacity(tw * th);
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            out.push(&grid[y * w + x]);
        }
    }
    (out, tw, th)
}

fn matches_shaped(
    pat: &[Option<Ingredient>],
    trimmed: &[&ItemStack],
    w: usize,
    h: usize,
    mirror: bool,
) -> bool {
    for y in 0..h {
        for x in 0..w {
            let px = if mirror { w - 1 - x } else { x };
            let stack = trimmed[y * w + x];
            match &pat[y * w + px] {
                None => {
                    if !stack.is_empty() {
                        return false;
                    }
                }
                Some(ing) => {
                    if !ing.matches(stack) {
                        return false;
                    }
                }
            }
        }
    }
    true
}

fn matches_shapeless(ingredients: &[Ingredient], inputs: &[&ItemStack]) -> bool {
    let mut used = vec![false; inputs.len()];
    fn dfs(
        idx: usize,
        ingredients: &[Ingredient],
        inputs: &[&ItemStack],
        used: &mut [bool],
    ) -> bool {
        if idx == ingredients.len() {
            return true;
        }
        for i in 0..inputs.len() {
            if !used[i] && ingredients[idx].matches(inputs[i]) {
                used[i] = true;
                if dfs(idx + 1, ingredients, inputs, used) {
                    return true;
                }
                used[i] = false;
            }
        }
        false
    }
    dfs(0, ingredients, inputs, &mut used)
}

fn build_item_tag_map(tags: &[(Identifier, TagPayload)]) -> IndexMap<String, Vec<Identifier>> {
    let mut out = IndexMap::new();
    for (reg_id, payload) in tags {
        if reg_id.path() == "item" {
            for (tag_id, raw_ids) in payload {
                let items: Vec<Identifier> = raw_ids
                    .iter()
                    .filter_map(|vid| ITEM.name(vid.0).and_then(|s| Identifier::parse(s).ok()))
                    .collect();
                out.insert(tag_id.to_string(), items);
            }
        }
    }
    out
}

fn parse_ingredient(
    val: &Value,
    item_tags: &IndexMap<String, Vec<Identifier>>,
) -> Option<Ingredient> {
    match val {
        Value::String(s) => {
            if let Some(tag_raw) = s.strip_prefix('#') {
                let norm = normalize_item_name(tag_raw);
                let list = item_tags.get(&norm).cloned().unwrap_or_default();
                if list.is_empty() {
                    None
                } else {
                    Some(Ingredient::Items(list))
                }
            } else {
                Identifier::parse(&normalize_item_name(s))
                    .ok()
                    .map(Ingredient::Item)
            }
        }
        Value::Array(arr) => {
            let mut items = Vec::new();
            for v in arr {
                match parse_ingredient(v, item_tags)? {
                    Ingredient::Item(id) => items.push(id),
                    Ingredient::Items(more) => items.extend(more),
                }
            }
            if items.is_empty() {
                None
            } else {
                Some(Ingredient::Items(items))
            }
        }
        _ => None,
    }
}

fn parse_result(val: &Value) -> Option<ItemStack> {
    match val {
        Value::String(s) => Identifier::parse(&normalize_item_name(s))
            .ok()
            .map(|id| ItemStack::new(id, 1)),
        Value::Object(map) => {
            let id_str = map.get("id").and_then(Value::as_str)?;
            let count = map.get("count").and_then(Value::as_i64).unwrap_or(1) as i32;
            let id = Identifier::parse(&normalize_item_name(id_str)).ok()?;
            Some(ItemStack::new(id, count.max(1)))
        }
        _ => None,
    }
}

fn parse_recipe_json(
    id: Identifier,
    val: &Value,
    item_tags: &IndexMap<String, Vec<Identifier>>,
    book: &mut RecipeBook,
) {
    let Some(ty) = val.get("type").and_then(Value::as_str) else {
        return;
    };
    let bare_ty = ty.strip_prefix("minecraft:").unwrap_or(ty);
    match bare_ty {
        "crafting_shaped" => {
            let Some(pattern_arr) = val.get("pattern").and_then(Value::as_array) else {
                return;
            };
            let Some(key_obj) = val.get("key").and_then(Value::as_object) else {
                return;
            };
            let Some(result) = val.get("result").and_then(parse_result) else {
                return;
            };
            let rows: Vec<&str> = pattern_arr.iter().filter_map(Value::as_str).collect();
            if rows.is_empty() || rows.len() > 3 {
                return;
            }
            let width = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0);
            let height = rows.len();
            if width == 0 || width > 3 {
                return;
            }
            let mut key_map: IndexMap<char, Ingredient> = IndexMap::new();
            for (k, v) in key_obj {
                if let Some(ch) = k.chars().next()
                    && let Some(ing) = parse_ingredient(v, item_tags)
                {
                    key_map.insert(ch, ing);
                }
            }
            let mut pattern = Vec::with_capacity(width * height);
            for row in rows {
                let mut chars = row.chars();
                for _ in 0..width {
                    match chars.next() {
                        None | Some(' ') => pattern.push(None),
                        Some(ch) => {
                            let Some(ing) = key_map.get(&ch) else {
                                return;
                            };
                            pattern.push(Some(ing.clone()));
                        }
                    }
                }
            }
            book.shaped.push(ShapedRecipe {
                id,
                width,
                height,
                pattern,
                result,
            });
        }
        "crafting_shapeless" => {
            let Some(ing_arr) = val.get("ingredients").and_then(Value::as_array) else {
                return;
            };
            let Some(result) = val.get("result").and_then(parse_result) else {
                return;
            };
            let mut ingredients = Vec::with_capacity(ing_arr.len());
            for v in ing_arr {
                let Some(ing) = parse_ingredient(v, item_tags) else {
                    return;
                };
                ingredients.push(ing);
            }
            book.shapeless.push(ShapelessRecipe {
                id,
                ingredients,
                result,
            });
        }
        "smelting" | "blasting" | "smoking" | "campfire_cooking" => {
            let kind = match bare_ty {
                "blasting" => SmeltingKind::Blasting,
                "smoking" => SmeltingKind::Smoking,
                "campfire_cooking" => SmeltingKind::Campfire,
                _ => SmeltingKind::Smelting,
            };
            let Some(ing) = val
                .get("ingredient")
                .and_then(|v| parse_ingredient(v, item_tags))
            else {
                return;
            };
            let Some(result) = val.get("result").and_then(parse_result) else {
                return;
            };
            let default_cook = match kind {
                SmeltingKind::Smelting => 200,
                SmeltingKind::Campfire => 600,
                SmeltingKind::Blasting | SmeltingKind::Smoking => 100,
            };
            let cooking_time = val
                .get("cookingtime")
                .and_then(Value::as_i64)
                .unwrap_or(default_cook) as i32;
            let experience = val.get("experience").and_then(Value::as_f64).unwrap_or(0.0) as f32;
            book.smelting.push(SmeltingRecipe {
                id,
                kind,
                ingredient: ing,
                result,
                experience,
                cooking_time,
            });
        }
        "stonecutting" => {
            let Some(ing) = val
                .get("ingredient")
                .and_then(|v| parse_ingredient(v, item_tags))
            else {
                return;
            };
            let Some(result) = val.get("result").and_then(parse_result) else {
                return;
            };
            book.stonecutting.push(StonecuttingRecipe {
                id,
                ingredient: ing,
                result,
            });
        }
        "smithing_transform" => {
            let template = val
                .get("template")
                .and_then(|v| parse_ingredient(v, item_tags));
            let Some(base) = val.get("base").and_then(|v| parse_ingredient(v, item_tags)) else {
                return;
            };
            let addition = val
                .get("addition")
                .and_then(|v| parse_ingredient(v, item_tags));
            let Some(result) = val.get("result").and_then(parse_result) else {
                return;
            };
            book.smithing.push(SmithingRecipe::Transform {
                id,
                template,
                base,
                addition,
                result,
            });
        }
        "smithing_trim" => {
            let Some(template) = val
                .get("template")
                .and_then(|v| parse_ingredient(v, item_tags))
            else {
                return;
            };
            let Some(base) = val.get("base").and_then(|v| parse_ingredient(v, item_tags)) else {
                return;
            };
            let Some(addition) = val
                .get("addition")
                .and_then(|v| parse_ingredient(v, item_tags))
            else {
                return;
            };
            let pattern = val
                .get("pattern")
                .and_then(Value::as_str)
                .and_then(|s| Identifier::parse(&normalize_item_name(s)).ok())
                .unwrap_or_else(|| {
                    let guess = id
                        .path()
                        .strip_suffix("_armor_trim_smithing_template")
                        .unwrap_or("sentry");
                    Identifier::vanilla(guess)
                });
            book.smithing.push(SmithingRecipe::Trim {
                id,
                template,
                base,
                addition,
                pattern,
            });
        }
        _ => {}
    }
}
