//! port: net.minecraft.world.level.storage.loot @26.3
//!
//! Data-driven Mojang JSON loot tables (`data/<ns>/loot_table/**/*.json`), deterministic seeded
//! `LootRng`, pools, entries (`item`/`tag`/`loot_table`/`alternatives`/`sequence`/`group`/`empty`),
//! conditions, and item functions (`set_count`, `apply_bonus`, `explosion_decay`, `furnace_smelt`,
//! `set_damage`, `enchant_with_levels`, `enchant_randomly`, `set_potion`, `limit_count`).

use std::sync::{Arc, OnceLock};

use indexmap::IndexMap;
use lux_codec::lenient_json;
use lux_core::{BlockPos, Identifier, ItemStack};
use lux_data::builtin_registries::{ITEM, POTION};
use lux_protocol::packets::common::TagPayload;
use serde_json::Value;

use crate::server::packs::pack_repository::LoadedPack;
use crate::world::item::enchantment::apply_enchantments_to_stack;
use crate::world::item::item_props::{max_damage, normalize_item_name};
use crate::world::level::block_state_props::{block_name, get_state_property};

/// Deterministic SplitMix64 PRNG for repeatable block/chest/mob loot given a world seed.
#[derive(Debug, Clone)]
pub struct LootRng {
    state: u64,
}

impl LootRng {
    pub fn seeded(world_seed: i64, pos: BlockPos, salt: u64) -> Self {
        let mut x = (world_seed as u64)
            ^ (i64::from(pos.x) as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (i64::from(pos.y) as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9)
            ^ (i64::from(pos.z) as u64).wrapping_mul(0x94D0_49BB_1331_11EB)
            ^ salt;
        if x == 0 {
            x = 0x517C_C1B7_2722_0A95;
        }
        Self { state: x }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn next_f64(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
    }

    pub fn next_int_range(&mut self, min: i32, max: i32) -> i32 {
        if min >= max {
            return min;
        }
        let span = (i64::from(max) - i64::from(min) + 1) as u64;
        (i64::from(min) + (self.next_u64() % span) as i64) as i32
    }
}

#[derive(Debug, Clone)]
pub enum NumberProvider {
    Constant(f64),
    Uniform { min: f64, max: f64 },
    Binomial { n: i32, p: f64 },
}

impl NumberProvider {
    pub fn sample_int(&self, rng: &mut LootRng) -> i32 {
        match self {
            Self::Constant(v) => v.round() as i32,
            Self::Uniform { min, max } => {
                let lo = min.round() as i32;
                let hi = max.round() as i32;
                rng.next_int_range(lo, hi)
            }
            Self::Binomial { n, p } => {
                let mut ok = 0;
                for _ in 0..(*n).max(0) {
                    if rng.next_f64() < *p {
                        ok += 1;
                    }
                }
                ok
            }
        }
    }

    pub fn sample_f64(&self, rng: &mut LootRng) -> f64 {
        match self {
            Self::Constant(v) => *v,
            Self::Uniform { min, max } => min + (max - min) * rng.next_f64(),
            Self::Binomial { .. } => f64::from(self.sample_int(rng)),
        }
    }
}

#[derive(Debug, Clone)]
pub enum LootCondition {
    SurvivesExplosion,
    RandomChance(f64),
    RandomChanceWithEnchantedBonus {
        unenchanted: f64,
        enchanted: f64,
        enchantment: String,
    },
    KilledByPlayer,
    MatchTool {
        items: Vec<String>,
        min_silk_touch: bool,
    },
    BlockStateProperty {
        block: String,
        props: Vec<(String, String)>,
    },
    TableBonus {
        enchantment: String,
        chances: Vec<f64>,
    },
    Inverted(Box<LootCondition>),
    AnyOf(Vec<LootCondition>),
    AllOf(Vec<LootCondition>),
    AlwaysTrue,
}

#[derive(Debug, Clone)]
pub enum BonusFormula {
    OreDrops,
    UniformBonusCount(i32),
    BinomialWithBonusCount { extra: i32, probability: f64 },
}

#[derive(Debug, Clone)]
pub enum LootFunction {
    SetCount {
        count: NumberProvider,
        add: bool,
    },
    ApplyBonus {
        enchantment: String,
        formula: BonusFormula,
    },
    ExplosionDecay,
    FurnaceSmelt,
    SetDamage(NumberProvider),
    EnchantWithLevels {
        levels: NumberProvider,
    },
    EnchantRandomly,
    SetPotion(String),
    LimitCount {
        min: Option<i32>,
        max: Option<i32>,
    },
}

#[derive(Debug, Clone)]
pub struct LootEntry {
    pub kind: LootEntryKind,
    pub weight: i32,
    pub quality: i32,
    pub conditions: Vec<LootCondition>,
    pub functions: Vec<LootFunction>,
}

#[derive(Debug, Clone)]
pub enum LootEntryKind {
    Empty,
    Item(String),
    Tag { name: String, expand: bool },
    LootTable(String),
    Alternatives(Vec<LootEntry>),
    Sequence(Vec<LootEntry>),
    Group(Vec<LootEntry>),
}

#[derive(Debug, Clone)]
pub struct LootPool {
    pub rolls: NumberProvider,
    pub bonus_rolls: NumberProvider,
    pub entries: Vec<LootEntry>,
    pub conditions: Vec<LootCondition>,
    pub functions: Vec<LootFunction>,
}

#[derive(Debug, Clone, Default)]
pub struct LootTable {
    pub pools: Vec<LootPool>,
    pub functions: Vec<LootFunction>,
}

fn empty_enchant_ids() -> &'static Arc<IndexMap<String, i32>> {
    static EMPTY: OnceLock<Arc<IndexMap<String, i32>>> = OnceLock::new();
    EMPTY.get_or_init(|| Arc::new(IndexMap::new()))
}

/// Evaluation parameters for rolling a `LootTable`.
#[derive(Debug, Clone)]
pub struct LootParams {
    pub tool: ItemStack,
    pub block_state: Option<u16>,
    pub explosion_radius: Option<f32>,
    pub killed_by_player: bool,
    pub luck: f32,
    pub silk_touch_level: i32,
    pub fortune_level: i32,
    pub looting_level: i32,
    pub enchantment_ids: Arc<IndexMap<String, i32>>,
}

impl Default for LootParams {
    fn default() -> Self {
        Self {
            tool: ItemStack::empty(),
            block_state: None,
            explosion_radius: None,
            killed_by_player: false,
            luck: 0.0,
            silk_touch_level: 0,
            fortune_level: 0,
            looting_level: 0,
            enchantment_ids: Arc::clone(empty_enchant_ids()),
        }
    }
}

impl LootParams {
    pub fn enchantment_level(&self, id: &str) -> i32 {
        let bare = id.strip_prefix("minecraft:").unwrap_or(id);
        match bare {
            "silk_touch" => self.silk_touch_level,
            "fortune" => self.fortune_level,
            "looting" => self.looting_level,
            _ => 0,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct LootLibrary {
    pub tables: IndexMap<String, LootTable>,
    pub item_tags: IndexMap<String, Vec<String>>,
}

impl LootLibrary {
    pub fn from_packs(packs: &[&LoadedPack], tags: &[(Identifier, TagPayload)]) -> Self {
        let mut lib = Self {
            tables: IndexMap::new(),
            item_tags: extract_item_tags(tags),
        };
        let mut raw_json: IndexMap<String, Value> = IndexMap::new();
        for pack in packs {
            if let Ok(files) = pack.list_json_resources("loot_table") {
                for (ns, rel, bytes) in files {
                    if pack.is_filtered(&ns, &format!("loot_table/{rel}")) {
                        continue;
                    }
                    let path_part = rel.strip_suffix(".json").unwrap_or(&rel);
                    let id = format!("{ns}:{path_part}");
                    if let Ok(text) = std::str::from_utf8(&bytes)
                        && let Ok(val) = lenient_json::parse_str(text)
                    {
                        raw_json.insert(id, val);
                    }
                }
            }
        }
        for (id, val) in &raw_json {
            let table = parse_loot_table(val);
            lib.tables.insert(id.clone(), table);
        }
        if lib.tables.is_empty() {
            return Self::builtin_minimal();
        }
        lib
    }

    pub fn builtin_minimal() -> Self {
        let mut tables = IndexMap::new();
        for (table_id, item_id, min_c, max_c, apply_fortune) in [
            (
                "minecraft:blocks/stone",
                "minecraft:cobblestone",
                1,
                1,
                false,
            ),
            (
                "minecraft:blocks/deepslate",
                "minecraft:cobbled_deepslate",
                1,
                1,
                false,
            ),
            ("minecraft:blocks/coal_ore", "minecraft:coal", 1, 1, true),
            (
                "minecraft:blocks/iron_ore",
                "minecraft:raw_iron",
                1,
                1,
                true,
            ),
            (
                "minecraft:blocks/copper_ore",
                "minecraft:raw_copper",
                2,
                5,
                true,
            ),
            (
                "minecraft:blocks/gold_ore",
                "minecraft:raw_gold",
                1,
                1,
                true,
            ),
            (
                "minecraft:blocks/diamond_ore",
                "minecraft:diamond",
                1,
                1,
                true,
            ),
            (
                "minecraft:blocks/emerald_ore",
                "minecraft:emerald",
                1,
                1,
                true,
            ),
            (
                "minecraft:blocks/redstone_ore",
                "minecraft:redstone",
                4,
                5,
                true,
            ),
            (
                "minecraft:blocks/lapis_ore",
                "minecraft:lapis_lazuli",
                4,
                9,
                true,
            ),
            (
                "minecraft:blocks/glowstone",
                "minecraft:glowstone_dust",
                2,
                4,
                true,
            ),
            (
                "minecraft:chests/simple_dungeon",
                "minecraft:bread",
                1,
                3,
                false,
            ),
            (
                "minecraft:entities/zombie",
                "minecraft:rotten_flesh",
                0,
                2,
                false,
            ),
            ("minecraft:entities/skeleton", "minecraft:bone", 0, 2, false),
            (
                "minecraft:entities/creeper",
                "minecraft:gunpowder",
                0,
                2,
                false,
            ),
            ("minecraft:entities/cow", "minecraft:beef", 1, 3, false),
            ("minecraft:entities/pig", "minecraft:porkchop", 1, 3, false),
            (
                "minecraft:entities/sheep/white",
                "minecraft:mutton",
                1,
                2,
                false,
            ),
        ] {
            let mut funcs = vec![LootFunction::SetCount {
                count: NumberProvider::Uniform {
                    min: f64::from(min_c),
                    max: f64::from(max_c),
                },
                add: false,
            }];
            if apply_fortune {
                funcs.push(LootFunction::ApplyBonus {
                    enchantment: "minecraft:fortune".into(),
                    formula: BonusFormula::OreDrops,
                });
            }
            funcs.push(LootFunction::ExplosionDecay);
            tables.insert(
                table_id.to_string(),
                LootTable {
                    pools: vec![LootPool {
                        rolls: NumberProvider::Constant(1.0),
                        bonus_rolls: NumberProvider::Constant(0.0),
                        entries: vec![LootEntry {
                            kind: LootEntryKind::Item(item_id.to_string()),
                            weight: 1,
                            quality: 0,
                            conditions: vec![],
                            functions: funcs,
                        }],
                        conditions: vec![LootCondition::SurvivesExplosion],
                        functions: vec![],
                    }],
                    functions: vec![],
                },
            );
        }
        Self {
            tables,
            item_tags: IndexMap::new(),
        }
    }

    pub fn get(&self, raw_id: &str) -> Option<&LootTable> {
        let norm = normalize_item_name(raw_id);
        self.tables.get(&norm)
    }

    /// Evaluates a named loot table deterministically into `ItemStack` drops.
    pub fn roll_table(
        &self,
        raw_id: &str,
        params: &LootParams,
        rng: &mut LootRng,
    ) -> Vec<ItemStack> {
        self.roll_table_depth(raw_id, params, rng, 0)
    }

    fn roll_table_depth(
        &self,
        raw_id: &str,
        params: &LootParams,
        rng: &mut LootRng,
        depth: u8,
    ) -> Vec<ItemStack> {
        if depth > 8 {
            return Vec::new();
        }
        let Some(table) = self.get(raw_id) else {
            return Vec::new();
        };
        let mut drops = Vec::new();
        for pool in &table.pools {
            if !pool
                .conditions
                .iter()
                .all(|c| eval_condition(c, params, rng))
            {
                continue;
            }
            let total_rolls = (pool.rolls.sample_int(rng)
                + (pool.bonus_rolls.sample_f64(rng) * f64::from(params.luck)).floor() as i32)
                .max(0);
            for _ in 0..total_rolls {
                let mut pool_items = Vec::new();
                roll_pool_entries(&pool.entries, self, params, rng, depth, &mut pool_items);
                for st in pool_items {
                    let transformed = apply_functions(&pool.functions, st, params, rng);
                    if !transformed.is_empty() {
                        drops.push(transformed);
                    }
                }
            }
        }
        drops
            .into_iter()
            .filter_map(|st| {
                let out = apply_functions(&table.functions, st, params, rng);
                (!out.is_empty()).then_some(out)
            })
            .collect()
    }
}

fn roll_pool_entries(
    entries: &[LootEntry],
    lib: &LootLibrary,
    params: &LootParams,
    rng: &mut LootRng,
    depth: u8,
    out: &mut Vec<ItemStack>,
) {
    let mut candidates: Vec<&LootEntry> = Vec::new();
    let mut total_weight = 0i64;
    for entry in entries {
        if entry
            .conditions
            .iter()
            .all(|c| eval_condition(c, params, rng))
        {
            let w = i64::from(
                (f64::from(entry.weight) + f64::from(entry.quality) * f64::from(params.luck))
                    .floor() as i32,
            )
            .max(0);
            if w > 0 {
                candidates.push(entry);
                total_weight += w;
            }
        }
    }
    if candidates.is_empty() || total_weight <= 0 {
        return;
    }
    let mut pick = (rng.next_u64() % (total_weight as u64)) as i64;
    let mut chosen = candidates[0];
    for c in candidates {
        let w = i64::from(
            (f64::from(c.weight) + f64::from(c.quality) * f64::from(params.luck)).floor() as i32,
        )
        .max(0);
        if pick < w {
            chosen = c;
            break;
        }
        pick -= w;
    }
    expand_entry(chosen, lib, params, rng, depth, out);
}

fn expand_entry(
    entry: &LootEntry,
    lib: &LootLibrary,
    params: &LootParams,
    rng: &mut LootRng,
    depth: u8,
    out: &mut Vec<ItemStack>,
) -> bool {
    if !entry
        .conditions
        .iter()
        .all(|c| eval_condition(c, params, rng))
    {
        return false;
    }
    match &entry.kind {
        LootEntryKind::Empty => false,
        LootEntryKind::Item(id) => {
            if let Ok(ident) = Identifier::parse(&normalize_item_name(id)) {
                let st = apply_functions(&entry.functions, ItemStack::new(ident, 1), params, rng);
                if !st.is_empty() {
                    out.push(st);
                    return true;
                }
            }
            false
        }
        LootEntryKind::Tag { name, expand } => {
            let norm_tag = normalize_item_name(name);
            let items = lib
                .item_tags
                .get(&norm_tag)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            if items.is_empty() {
                return false;
            }
            if *expand {
                let idx = (rng.next_u64() as usize) % items.len();
                if let Ok(ident) = Identifier::parse(&items[idx]) {
                    let st =
                        apply_functions(&entry.functions, ItemStack::new(ident, 1), params, rng);
                    if !st.is_empty() {
                        out.push(st);
                        return true;
                    }
                }
                false
            } else {
                let mut any = false;
                for item in items {
                    if let Ok(ident) = Identifier::parse(item) {
                        let st = apply_functions(
                            &entry.functions,
                            ItemStack::new(ident, 1),
                            params,
                            rng,
                        );
                        if !st.is_empty() {
                            out.push(st);
                            any = true;
                        }
                    }
                }
                any
            }
        }
        LootEntryKind::LootTable(sub) => {
            let sub_items = lib.roll_table_depth(sub, params, rng, depth + 1);
            let had = !sub_items.is_empty();
            for st in sub_items {
                let st = apply_functions(&entry.functions, st, params, rng);
                if !st.is_empty() {
                    out.push(st);
                }
            }
            had
        }
        LootEntryKind::Alternatives(children) => {
            for ch in children {
                if expand_entry(ch, lib, params, rng, depth, out) {
                    return true;
                }
            }
            false
        }
        LootEntryKind::Sequence(children) => {
            let mut any = false;
            for ch in children {
                if expand_entry(ch, lib, params, rng, depth, out) {
                    any = true;
                } else {
                    break;
                }
            }
            any
        }
        LootEntryKind::Group(children) => {
            let mut any = false;
            for ch in children {
                if expand_entry(ch, lib, params, rng, depth, out) {
                    any = true;
                }
            }
            any
        }
    }
}

pub fn eval_condition(cond: &LootCondition, params: &LootParams, rng: &mut LootRng) -> bool {
    match cond {
        LootCondition::AlwaysTrue => true,
        LootCondition::SurvivesExplosion => match params.explosion_radius {
            Some(r) if r > 0.0 => rng.next_f64() <= (1.0 / f64::from(r)),
            _ => true,
        },
        LootCondition::RandomChance(c) => rng.next_f64() < *c,
        LootCondition::RandomChanceWithEnchantedBonus {
            unenchanted,
            enchanted,
            enchantment,
        } => {
            let lvl = params.enchantment_level(enchantment);
            let chance = if lvl > 0 { *enchanted } else { *unenchanted };
            rng.next_f64() < chance
        }
        LootCondition::KilledByPlayer => params.killed_by_player,
        LootCondition::MatchTool {
            items,
            min_silk_touch,
        } => {
            if *min_silk_touch && params.silk_touch_level < 1 {
                return false;
            }
            if items.is_empty() {
                return true;
            }
            let tool_name = params.tool.id.to_string();
            items.iter().any(|it| normalize_item_name(it) == tool_name)
        }
        LootCondition::BlockStateProperty { block, props } => {
            let Some(st) = params.block_state else {
                return false;
            };
            if block_name(st) != normalize_item_name(block) {
                return false;
            }
            props
                .iter()
                .all(|(k, v)| get_state_property(st, k) == Some(v.as_str()))
        }
        LootCondition::TableBonus {
            enchantment,
            chances,
        } => {
            let lvl = (params.enchantment_level(enchantment).max(0) as usize)
                .min(chances.len().saturating_sub(1));
            let c = chances.get(lvl).copied().unwrap_or(0.0);
            rng.next_f64() < c
        }
        LootCondition::Inverted(inner) => !eval_condition(inner, params, rng),
        LootCondition::AnyOf(list) => list.iter().any(|c| eval_condition(c, params, rng)),
        LootCondition::AllOf(list) => list.iter().all(|c| eval_condition(c, params, rng)),
    }
}

fn apply_functions(
    funcs: &[LootFunction],
    mut stack: ItemStack,
    params: &LootParams,
    rng: &mut LootRng,
) -> ItemStack {
    for func in funcs {
        if stack.is_empty() {
            return stack;
        }
        match func {
            LootFunction::SetCount { count, add } => {
                let c = count.sample_int(rng);
                let new_c = if *add { stack.count() + c } else { c };
                if new_c <= 0 {
                    return ItemStack::empty();
                }
                stack.set_count(new_c);
            }
            LootFunction::ApplyBonus {
                enchantment,
                formula,
            } => {
                let lvl = params.enchantment_level(enchantment);
                if lvl > 0 {
                    let bonus = match formula {
                        BonusFormula::OreDrops => {
                            let i = rng.next_int_range(0, lvl + 1) - 1;
                            if i < 0 { 0 } else { stack.count() * i }
                        }
                        BonusFormula::UniformBonusCount(mult) => rng.next_int_range(0, lvl * mult),
                        BonusFormula::BinomialWithBonusCount { extra, probability } => {
                            let mut add = 0;
                            for _ in 0..(lvl + *extra).max(0) {
                                if rng.next_f64() < *probability {
                                    add += 1;
                                }
                            }
                            add
                        }
                    };
                    stack.set_count((stack.count() + bonus).max(1));
                }
            }
            LootFunction::ExplosionDecay => {
                if let Some(r) = params.explosion_radius
                    && r > 0.0
                {
                    let prob = 1.0 / f64::from(r);
                    let mut kept = 0;
                    for _ in 0..stack.count() {
                        if rng.next_f64() <= prob {
                            kept += 1;
                        }
                    }
                    if kept == 0 {
                        return ItemStack::empty();
                    }
                    stack.set_count(kept);
                }
            }
            LootFunction::FurnaceSmelt => {
                let smelted = match stack.id.path() {
                    "porkchop" => Some("minecraft:cooked_porkchop"),
                    "beef" => Some("minecraft:cooked_beef"),
                    "chicken" => Some("minecraft:cooked_chicken"),
                    "mutton" => Some("minecraft:cooked_mutton"),
                    "rabbit" => Some("minecraft:cooked_rabbit"),
                    "cod" => Some("minecraft:cooked_cod"),
                    "salmon" => Some("minecraft:cooked_salmon"),
                    "potato" => Some("minecraft:baked_potato"),
                    "kelp" => Some("minecraft:dried_kelp"),
                    _ => None,
                };
                if let Some(out_name) = smelted
                    && let Ok(id) = Identifier::parse(out_name)
                {
                    stack = ItemStack::new(id, stack.count());
                }
            }
            LootFunction::SetDamage(pct) => {
                let max_d = max_damage(&stack);
                if max_d > 0 {
                    let p = pct.sample_f64(rng).clamp(0.0, 1.0);
                    let dmg = ((1.0 - p) * f64::from(max_d)).round() as i32;
                    if let Some(cid) =
                        lux_data::builtin_registries::DATA_COMPONENT_TYPE.id("minecraft:damage")
                    {
                        stack
                            .components
                            .put(cid, Some(lux_core::item::ComponentValue::Int(dmg)));
                    }
                }
            }
            LootFunction::EnchantWithLevels { levels } => {
                let cost = levels.sample_int(rng).clamp(1, 30);
                let picked = crate::world::item::enchantment::select_enchantments_for_item(
                    rng.next_u64() as i64,
                    &stack,
                    cost,
                    true,
                    &params.enchantment_ids,
                );
                apply_enchantments_to_stack(&mut stack, &picked);
            }
            LootFunction::EnchantRandomly => {
                let picked = crate::world::item::enchantment::select_enchantments_for_item(
                    rng.next_u64() as i64,
                    &stack,
                    20,
                    true,
                    &params.enchantment_ids,
                );
                if let Some(first) = picked.first() {
                    apply_enchantments_to_stack(&mut stack, std::slice::from_ref(first));
                }
            }
            LootFunction::SetPotion(pot_name) => {
                if let Some(pid) = POTION.id(&normalize_item_name(pot_name))
                    && let Some(cid) = lux_data::builtin_registries::DATA_COMPONENT_TYPE
                        .id("minecraft:potion_contents")
                {
                    stack.components.put(
                        cid,
                        Some(lux_core::item::ComponentValue::PotionContents {
                            potion: Some(pid),
                            custom_color: None,
                            custom_effects: Vec::new(),
                            custom_name: None,
                        }),
                    );
                }
            }
            LootFunction::LimitCount { min, max } => {
                let mut c = stack.count();
                if let Some(mn) = min {
                    c = c.max(*mn);
                }
                if let Some(mx) = max {
                    c = c.min(*mx);
                }
                if c <= 0 {
                    return ItemStack::empty();
                }
                stack.set_count(c);
            }
        }
    }
    stack
}

fn extract_item_tags(tags: &[(Identifier, TagPayload)]) -> IndexMap<String, Vec<String>> {
    let mut map = IndexMap::new();
    for (reg, payload) in tags {
        if reg.path() == "item" {
            for (tag_name, ids) in payload {
                let names = ids
                    .iter()
                    .filter_map(|vid| ITEM.name(vid.0).map(str::to_string))
                    .collect();
                map.insert(tag_name.to_string(), names);
            }
        }
    }
    map
}

fn parse_number_provider(v: &Value) -> NumberProvider {
    if let Some(f) = v.as_f64() {
        return NumberProvider::Constant(f);
    }
    let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
    let bare = ty.strip_prefix("minecraft:").unwrap_or(ty);
    match bare {
        "uniform" => NumberProvider::Uniform {
            min: v.get("min").and_then(Value::as_f64).unwrap_or(1.0),
            max: v.get("max").and_then(Value::as_f64).unwrap_or(1.0),
        },
        "binomial" => NumberProvider::Binomial {
            n: v.get("n").and_then(Value::as_i64).unwrap_or(1) as i32,
            p: v.get("p").and_then(Value::as_f64).unwrap_or(0.5),
        },
        _ => NumberProvider::Constant(v.get("value").and_then(Value::as_f64).unwrap_or(1.0)),
    }
}

fn parse_condition(v: &Value) -> LootCondition {
    let cond = v.get("condition").and_then(Value::as_str).unwrap_or("");
    let bare = cond.strip_prefix("minecraft:").unwrap_or(cond);
    match bare {
        "survives_explosion" => LootCondition::SurvivesExplosion,
        "random_chance" => {
            LootCondition::RandomChance(v.get("chance").and_then(Value::as_f64).unwrap_or(1.0))
        }
        "random_chance_with_enchanted_bonus" => LootCondition::RandomChanceWithEnchantedBonus {
            unenchanted: v
                .get("unenchanted_chance")
                .and_then(Value::as_f64)
                .unwrap_or(0.5),
            enchanted: v
                .get("enchanted_chance")
                .and_then(Value::as_f64)
                .unwrap_or(0.5),
            enchantment: v
                .get("enchantment")
                .and_then(Value::as_str)
                .unwrap_or("minecraft:looting")
                .to_string(),
        },
        "killed_by_player" => LootCondition::KilledByPlayer,
        "match_tool" => {
            let mut items = Vec::new();
            let mut min_silk = false;
            if let Some(pred) = v.get("predicate") {
                if let Some(arr) = pred.get("items").and_then(Value::as_array) {
                    for s in arr {
                        if let Some(name) = s.as_str() {
                            items.push(name.to_string());
                        }
                    }
                } else if let Some(s) = pred.get("items").and_then(Value::as_str) {
                    items.push(s.to_string());
                }
                if let Some(enc_arr) = pred
                    .get("predicates")
                    .and_then(|p| p.get("minecraft:enchantments"))
                    .and_then(Value::as_array)
                {
                    for e in enc_arr {
                        if e.get("enchantments")
                            .and_then(Value::as_str)
                            .is_some_and(|s| s.contains("silk_touch"))
                        {
                            min_silk = true;
                        }
                    }
                }
            }
            LootCondition::MatchTool {
                items,
                min_silk_touch: min_silk,
            }
        }
        "block_state_property" => {
            let block = v
                .get("block")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let mut props = Vec::new();
            if let Some(obj) = v.get("properties").and_then(Value::as_object) {
                for (k, val) in obj {
                    let s = match val {
                        Value::String(st) => st.clone(),
                        Value::Bool(b) => b.to_string(),
                        Value::Number(n) => n.to_string(),
                        _ => continue,
                    };
                    props.push((k.clone(), s));
                }
            }
            LootCondition::BlockStateProperty { block, props }
        }
        "table_bonus" => {
            let ench = v
                .get("enchantment")
                .and_then(Value::as_str)
                .unwrap_or("minecraft:fortune")
                .to_string();
            let chances = v
                .get("chances")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_f64).collect())
                .unwrap_or_default();
            LootCondition::TableBonus {
                enchantment: ench,
                chances,
            }
        }
        "inverted" => {
            let inner = v
                .get("term")
                .map_or(LootCondition::AlwaysTrue, parse_condition);
            LootCondition::Inverted(Box::new(inner))
        }
        "any_of" => LootCondition::AnyOf(
            v.get("terms")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(parse_condition).collect())
                .unwrap_or_default(),
        ),
        "all_of" => LootCondition::AllOf(
            v.get("terms")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(parse_condition).collect())
                .unwrap_or_default(),
        ),
        _ => LootCondition::AlwaysTrue,
    }
}

fn parse_function(v: &Value) -> Option<LootFunction> {
    let fname = v.get("function").and_then(Value::as_str)?;
    let bare = fname.strip_prefix("minecraft:").unwrap_or(fname);
    Some(match bare {
        "set_count" => LootFunction::SetCount {
            count: v
                .get("count")
                .map_or(NumberProvider::Constant(1.0), parse_number_provider),
            add: v.get("add").and_then(Value::as_bool).unwrap_or(false),
        },
        "apply_bonus" => {
            let ench = v
                .get("enchantment")
                .and_then(Value::as_str)
                .unwrap_or("minecraft:fortune")
                .to_string();
            let formula_str = v
                .get("formula")
                .and_then(Value::as_str)
                .unwrap_or("minecraft:ore_drops");
            let fb = formula_str
                .strip_prefix("minecraft:")
                .unwrap_or(formula_str);
            let params = v.get("parameters");
            let formula = match fb {
                "uniform_bonus_count" => BonusFormula::UniformBonusCount(
                    params
                        .and_then(|p| p.get("bonusMultiplier"))
                        .and_then(Value::as_i64)
                        .unwrap_or(1) as i32,
                ),
                "binomial_with_bonus_count" => BonusFormula::BinomialWithBonusCount {
                    extra: params
                        .and_then(|p| p.get("extra"))
                        .and_then(Value::as_i64)
                        .unwrap_or(3) as i32,
                    probability: params
                        .and_then(|p| p.get("probability"))
                        .and_then(Value::as_f64)
                        .unwrap_or(0.571_428_6),
                },
                _ => BonusFormula::OreDrops,
            };
            LootFunction::ApplyBonus {
                enchantment: ench,
                formula,
            }
        }
        "explosion_decay" => LootFunction::ExplosionDecay,
        "furnace_smelt" => LootFunction::FurnaceSmelt,
        "set_damage" => LootFunction::SetDamage(
            v.get("damage")
                .map_or(NumberProvider::Constant(1.0), parse_number_provider),
        ),
        "enchant_with_levels" => LootFunction::EnchantWithLevels {
            levels: v
                .get("levels")
                .map_or(NumberProvider::Constant(20.0), parse_number_provider),
        },
        "enchant_randomly" => LootFunction::EnchantRandomly,
        "set_potion" => LootFunction::SetPotion(
            v.get("id")
                .and_then(Value::as_str)
                .unwrap_or("minecraft:water")
                .to_string(),
        ),
        "limit_count" => {
            let lim = v.get("limit");
            LootFunction::LimitCount {
                min: lim
                    .and_then(|l| l.get("min"))
                    .and_then(Value::as_i64)
                    .map(|x| x as i32),
                max: lim
                    .and_then(|l| l.get("max"))
                    .and_then(Value::as_i64)
                    .map(|x| x as i32),
            }
        }
        _ => return None,
    })
}

fn parse_entry(v: &Value) -> LootEntry {
    let ty = v.get("type").and_then(Value::as_str).unwrap_or("empty");
    let bare = ty.strip_prefix("minecraft:").unwrap_or(ty);
    let children = || {
        v.get("children")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(parse_entry).collect())
            .unwrap_or_default()
    };
    let kind = match bare {
        "item" => LootEntryKind::Item(
            v.get("name")
                .and_then(Value::as_str)
                .unwrap_or("minecraft:air")
                .to_string(),
        ),
        "tag" => LootEntryKind::Tag {
            name: v
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("minecraft:logs")
                .to_string(),
            expand: v.get("expand").and_then(Value::as_bool).unwrap_or(false),
        },
        "loot_table" => {
            let val = v
                .get("value")
                .and_then(Value::as_str)
                .or_else(|| v.get("name").and_then(Value::as_str))
                .unwrap_or("");
            LootEntryKind::LootTable(val.to_string())
        }
        "alternatives" => LootEntryKind::Alternatives(children()),
        "sequence" => LootEntryKind::Sequence(children()),
        "group" => LootEntryKind::Group(children()),
        _ => LootEntryKind::Empty,
    };
    LootEntry {
        kind,
        weight: v.get("weight").and_then(Value::as_i64).unwrap_or(1) as i32,
        quality: v.get("quality").and_then(Value::as_i64).unwrap_or(0) as i32,
        conditions: v
            .get("conditions")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(parse_condition).collect())
            .unwrap_or_default(),
        functions: v
            .get("functions")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(parse_function).collect())
            .unwrap_or_default(),
    }
}

fn parse_loot_table(v: &Value) -> LootTable {
    let pools = v
        .get("pools")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|p| LootPool {
                    rolls: p
                        .get("rolls")
                        .map_or(NumberProvider::Constant(1.0), parse_number_provider),
                    bonus_rolls: p
                        .get("bonus_rolls")
                        .map_or(NumberProvider::Constant(0.0), parse_number_provider),
                    entries: p
                        .get("entries")
                        .and_then(Value::as_array)
                        .map(|ea| ea.iter().map(parse_entry).collect())
                        .unwrap_or_default(),
                    conditions: p
                        .get("conditions")
                        .and_then(Value::as_array)
                        .map(|ca| ca.iter().map(parse_condition).collect())
                        .unwrap_or_default(),
                    functions: p
                        .get("functions")
                        .and_then(Value::as_array)
                        .map(|fa| fa.iter().filter_map(parse_function).collect())
                        .unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    let functions = v
        .get("functions")
        .and_then(Value::as_array)
        .map(|fa| fa.iter().filter_map(parse_function).collect())
        .unwrap_or_default();
    LootTable { pools, functions }
}
