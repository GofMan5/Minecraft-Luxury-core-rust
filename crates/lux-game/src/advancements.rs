//! port: net.minecraft.advancements @26.3
//!
//! Data-driven advancement tree loaded from `data/<ns>/advancement/**/*.json` (with minimal
//! built-in survival tree fallback), criterion triggers (`inventory_changed`, `consume_item`,
//! `placed_block`, `player_killed_entity`, `enchanted_item`, `brewed_potion`, `villager_trade`),
//! reward execution (XP, recipes, loot), and `UpdateAdvancements` network synchronization.

use std::time::{SystemTime, UNIX_EPOCH};

use indexmap::IndexMap;
use lux_codec::lenient_json;
use lux_core::chat::Component;
use lux_core::{Identifier, ItemStack};
use lux_protocol::packets::play::{
    AdvancementDisplayWire, AdvancementFrame, AdvancementWire, PositionedAdvancement,
    UpdateAdvancements,
};
use lux_protocol::types::item_stack::ItemStackTemplate;
use serde_json::Value;

use crate::server::packs::pack_repository::LoadedPack;

#[derive(Debug, Clone)]
pub enum CriterionCondition {
    InventoryChanged(Vec<String>),
    PlacedBlock(Option<String>),
    ConsumeItem(Option<String>),
    PlayerKilledEntity(Option<String>),
    EnchantedItem,
    BrewedPotion,
    VillagerTrade,
    Impossible,
    Any,
}

#[derive(Debug, Clone, Default)]
pub struct AdvancementRewards {
    pub experience: i32,
    pub recipes: Vec<Identifier>,
    pub loot: Vec<Identifier>,
}

#[derive(Debug, Clone)]
pub struct AdvancementDef {
    pub id: Identifier,
    pub parent: Option<Identifier>,
    pub display: Option<AdvancementDisplayWire>,
    pub criteria: IndexMap<String, CriterionCondition>,
    pub requirements: Vec<Vec<String>>,
    pub rewards: AdvancementRewards,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Default)]
pub struct AdvancementTree {
    pub entries: IndexMap<String, AdvancementDef>,
}

impl AdvancementTree {
    pub fn from_packs(packs: &[&LoadedPack]) -> Self {
        let mut tree = Self::default();
        let mut raw: IndexMap<String, Value> = IndexMap::new();
        for pack in packs {
            if let Ok(files) = pack.list_json_resources("advancement") {
                for (ns, rel, bytes) in files {
                    if rel.starts_with("recipes/") {
                        continue;
                    }
                    let path = rel.strip_suffix(".json").unwrap_or(&rel);
                    let id = format!("{ns}:{path}");
                    if let Ok(text) = std::str::from_utf8(&bytes)
                        && let Ok(val) = lenient_json::parse_str(text)
                    {
                        raw.insert(id, val);
                    }
                }
            }
        }
        for (idx, (id_str, val)) in raw.iter().enumerate() {
            if let Ok(id) = Identifier::parse(id_str)
                && let Some(def) = parse_advancement_json(id, val, idx as f32)
            {
                tree.entries.insert(id_str.clone(), def);
            }
        }
        if tree.entries.is_empty() {
            return Self::builtin_minimal();
        }
        tree
    }

    pub fn builtin_minimal() -> Self {
        let mut tree = Self::default();
        let mut add = |id_s: &str,
                       parent_s: Option<&str>,
                       title: &str,
                       icon_s: &str,
                       crit_name: &str,
                       cond: CriterionCondition,
                       xp: i32,
                       idx: f32| {
            let id = Identifier::parse(id_s).unwrap();
            let mut criteria = IndexMap::new();
            criteria.insert(crit_name.to_string(), cond);
            tree.entries.insert(
                id_s.to_string(),
                AdvancementDef {
                    id,
                    parent: parent_s.and_then(|s| Identifier::parse(s).ok()),
                    display: Some(AdvancementDisplayWire {
                        title: Component::literal(title),
                        description: Component::literal(title),
                        icon: ItemStackTemplate {
                            item: Identifier::parse(icon_s).unwrap(),
                            count: 1,
                            components: lux_core::item::DataComponentPatch::default(),
                        },
                        frame: AdvancementFrame::Task,
                        background: parent_s
                            .is_none()
                            .then(|| Identifier::vanilla("gui/advancements/backgrounds/stone")),
                        show_toast: true,
                        hidden: false,
                    }),
                    criteria,
                    requirements: vec![vec![crit_name.to_string()]],
                    rewards: AdvancementRewards {
                        experience: xp,
                        recipes: Vec::new(),
                        loot: Vec::new(),
                    },
                    x: idx,
                    y: 0.0,
                },
            );
        };
        add(
            "minecraft:story/root",
            None,
            "Minecraft",
            "minecraft:grass_block",
            "crafting_table",
            CriterionCondition::InventoryChanged(vec!["minecraft:crafting_table".into()]),
            0,
            0.0,
        );
        add(
            "minecraft:story/mine_stone",
            Some("minecraft:story/root"),
            "Stone Age",
            "minecraft:wooden_pickaxe",
            "get_stone",
            CriterionCondition::InventoryChanged(vec!["minecraft:cobblestone".into()]),
            0,
            1.0,
        );
        add(
            "minecraft:story/upgrade_tools",
            Some("minecraft:story/mine_stone"),
            "Getting an Upgrade",
            "minecraft:stone_pickaxe",
            "stone_pickaxe",
            CriterionCondition::InventoryChanged(vec!["minecraft:stone_pickaxe".into()]),
            0,
            2.0,
        );
        add(
            "minecraft:story/smelt_iron",
            Some("minecraft:story/upgrade_tools"),
            "Acquire Hardware",
            "minecraft:iron_ingot",
            "iron",
            CriterionCondition::InventoryChanged(vec!["minecraft:iron_ingot".into()]),
            0,
            3.0,
        );
        add(
            "minecraft:story/enchant_item",
            Some("minecraft:story/smelt_iron"),
            "Enchanter",
            "minecraft:enchanted_book",
            "enchanted_item",
            CriterionCondition::EnchantedItem,
            10,
            4.0,
        );
        add(
            "minecraft:nether/brew_potion",
            Some("minecraft:story/root"),
            "Local Brewery",
            "minecraft:potion",
            "potion",
            CriterionCondition::BrewedPotion,
            10,
            1.0,
        );
        add(
            "minecraft:adventure/trade",
            Some("minecraft:story/root"),
            "What a Deal!",
            "minecraft:emerald",
            "traded",
            CriterionCondition::VillagerTrade,
            10,
            1.0,
        );
        tree
    }
}

#[derive(Debug, Clone, Default)]
pub struct PlayerAdvancements {
    /// `advancement_id -> { criterion_name -> epoch_ms }`
    pub progress: IndexMap<String, IndexMap<String, i64>>,
    pub dirty_ids: Vec<String>,
    pub initial_sent: bool,
}

impl PlayerAdvancements {
    pub fn is_empty(&self) -> bool {
        self.progress.is_empty() && self.dirty_ids.is_empty()
    }

    pub fn mark_initial_sent(&mut self) {
        self.initial_sent = true;
        self.dirty_ids.clear();
    }

    pub fn is_done(&self, tree: &AdvancementTree, id: &str) -> bool {
        let Some(def) = tree.entries.get(id) else {
            return false;
        };
        let Some(p) = self.progress.get(id) else {
            return false;
        };
        if def.requirements.is_empty() {
            return !def.criteria.is_empty() && def.criteria.keys().all(|k| p.contains_key(k));
        }
        def.requirements
            .iter()
            .all(|or_group| or_group.iter().any(|c| p.contains_key(c)))
    }

    /// Grants a specific criterion and returns XP earned if the advancement just completed.
    pub fn award_criterion(
        &mut self,
        tree: &AdvancementTree,
        adv_id: &str,
        crit: &str,
    ) -> Option<AdvancementRewards> {
        let def = tree.entries.get(adv_id)?;
        if !def.criteria.contains_key(crit) {
            return None;
        }
        let was_done = self.is_done(tree, adv_id);
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        let entry = self.progress.entry(adv_id.to_string()).or_default();
        if entry.contains_key(crit) {
            return None;
        }
        entry.insert(crit.to_string(), now_ms);
        if !self.dirty_ids.contains(&adv_id.to_string()) {
            self.dirty_ids.push(adv_id.to_string());
        }
        if !was_done && self.is_done(tree, adv_id) {
            Some(def.rewards.clone())
        } else {
            None
        }
    }

    pub fn grant_all(&mut self, tree: &AdvancementTree, adv_id: &str) -> Vec<AdvancementRewards> {
        let mut out = Vec::new();
        if let Some(def) = tree.entries.get(adv_id) {
            let keys: Vec<String> = def.criteria.keys().cloned().collect();
            for k in keys {
                if let Some(r) = self.award_criterion(tree, adv_id, &k) {
                    out.push(r);
                }
            }
        }
        out
    }

    pub fn revoke_all(&mut self, adv_id: &str) -> bool {
        if self.progress.shift_remove(adv_id).is_some() {
            if !self.dirty_ids.contains(&adv_id.to_string()) {
                self.dirty_ids.push(adv_id.to_string());
            }
            true
        } else {
            false
        }
    }

    pub fn on_inventory_changed(
        &mut self,
        tree: &AdvancementTree,
        stack: &ItemStack,
    ) -> Vec<(String, AdvancementRewards)> {
        if stack.is_empty() {
            return Vec::new();
        }
        let item_str = stack.id.to_string();
        self.trigger_matching(tree, |cond| match cond {
            CriterionCondition::InventoryChanged(items) => {
                items.is_empty() || items.iter().any(|i| i == &item_str)
            }
            _ => false,
        })
    }

    pub fn on_placed_block(
        &mut self,
        tree: &AdvancementTree,
        block_name: &str,
    ) -> Vec<(String, AdvancementRewards)> {
        self.trigger_matching(tree, |cond| match cond {
            CriterionCondition::PlacedBlock(Some(b)) => b == block_name,
            CriterionCondition::PlacedBlock(None) => true,
            _ => false,
        })
    }

    pub fn on_killed_entity(
        &mut self,
        tree: &AdvancementTree,
        entity_name: &str,
    ) -> Vec<(String, AdvancementRewards)> {
        self.trigger_matching(tree, |cond| match cond {
            CriterionCondition::PlayerKilledEntity(Some(e)) => e == entity_name,
            CriterionCondition::PlayerKilledEntity(None) => true,
            _ => false,
        })
    }

    pub fn on_enchanted(&mut self, tree: &AdvancementTree) -> Vec<(String, AdvancementRewards)> {
        self.trigger_matching(tree, |c| matches!(c, CriterionCondition::EnchantedItem))
    }

    pub fn on_brewed(&mut self, tree: &AdvancementTree) -> Vec<(String, AdvancementRewards)> {
        self.trigger_matching(tree, |c| matches!(c, CriterionCondition::BrewedPotion))
    }

    pub fn on_traded(&mut self, tree: &AdvancementTree) -> Vec<(String, AdvancementRewards)> {
        self.trigger_matching(tree, |c| matches!(c, CriterionCondition::VillagerTrade))
    }

    pub fn on_consume_item(
        &mut self,
        tree: &AdvancementTree,
        item_name: &str,
    ) -> Vec<(String, AdvancementRewards)> {
        self.trigger_matching(tree, |cond| match cond {
            CriterionCondition::ConsumeItem(Some(it)) => it == item_name,
            CriterionCondition::ConsumeItem(None) => true,
            _ => false,
        })
    }

    fn trigger_matching<F>(
        &mut self,
        tree: &AdvancementTree,
        pred: F,
    ) -> Vec<(String, AdvancementRewards)>
    where
        F: Fn(&CriterionCondition) -> bool,
    {
        let mut completed = Vec::new();
        let adv_keys: Vec<String> = tree.entries.keys().cloned().collect();
        for adv_id in adv_keys {
            let Some(def) = tree.entries.get(&adv_id) else {
                continue;
            };
            let crits: Vec<String> = def
                .criteria
                .iter()
                .filter(|&(_, cond)| pred(cond))
                .map(|(cname, _)| cname.clone())
                .collect();
            for cname in crits {
                if let Some(rew) = self.award_criterion(tree, &adv_id, &cname) {
                    completed.push((adv_id.clone(), rew));
                }
            }
        }
        completed
    }

    pub fn full_sync_packet(&mut self, tree: &AdvancementTree) -> UpdateAdvancements {
        self.initial_sent = true;
        self.dirty_ids.clear();
        let added = tree
            .entries
            .values()
            .map(|def| PositionedAdvancement {
                id: def.id.clone(),
                value: AdvancementWire {
                    parent: def.parent.clone(),
                    display: def.display.clone(),
                    requirements: def.requirements.clone(),
                    sends_telemetry_event: false,
                },
                x: def.x,
                y: def.y,
            })
            .collect();
        let progress = self
            .progress
            .iter()
            .filter_map(|(k, map)| {
                let id = Identifier::parse(k).ok()?;
                let list = map.iter().map(|(c, &t)| (c.clone(), Some(t))).collect();
                Some((id, list))
            })
            .collect();
        UpdateAdvancements {
            should_reset: true,
            added,
            removed: Vec::new(),
            progress,
            show_advancements: true,
        }
    }

    pub fn drain_delta_packet(&mut self, tree: &AdvancementTree) -> Option<UpdateAdvancements> {
        if self.dirty_ids.is_empty() {
            return None;
        }
        let ids = std::mem::take(&mut self.dirty_ids);
        let mut progress = Vec::new();
        let mut added = Vec::new();
        for k in ids {
            let Ok(id) = Identifier::parse(&k) else {
                continue;
            };
            if let Some(def) = tree.entries.get(&k)
                && !self.initial_sent
            {
                added.push(PositionedAdvancement {
                    id: def.id.clone(),
                    value: AdvancementWire {
                        parent: def.parent.clone(),
                        display: def.display.clone(),
                        requirements: def.requirements.clone(),
                        sends_telemetry_event: false,
                    },
                    x: def.x,
                    y: def.y,
                });
            }
            let list = self
                .progress
                .get(&k)
                .map(|m| m.iter().map(|(c, &t)| (c.clone(), Some(t))).collect())
                .unwrap_or_default();
            progress.push((id, list));
        }
        Some(UpdateAdvancements {
            should_reset: false,
            added,
            removed: Vec::new(),
            progress,
            show_advancements: true,
        })
    }
}

fn parse_advancement_json(id: Identifier, v: &Value, idx: f32) -> Option<AdvancementDef> {
    let parent = v
        .get("parent")
        .and_then(Value::as_str)
        .and_then(|s| Identifier::parse(s).ok());
    let mut criteria = IndexMap::new();
    if let Some(obj) = v.get("criteria").and_then(Value::as_object) {
        for (cname, cval) in obj {
            let trig = cval.get("trigger").and_then(Value::as_str).unwrap_or("");
            let bare = trig.strip_prefix("minecraft:").unwrap_or(trig);
            let cond = match bare {
                "inventory_changed" => {
                    let mut items = Vec::new();
                    if let Some(arr) = cval
                        .get("conditions")
                        .and_then(|c| c.get("items"))
                        .and_then(Value::as_array)
                    {
                        for it in arr {
                            if let Some(arr_it) = it.get("items").and_then(Value::as_array) {
                                for s in arr_it {
                                    if let Some(name) = s.as_str() {
                                        items.push(name.to_string());
                                    }
                                }
                            } else if let Some(s) = it.get("items").and_then(Value::as_str) {
                                items.push(s.to_string());
                            }
                        }
                    }
                    CriterionCondition::InventoryChanged(items)
                }
                "placed_block" => CriterionCondition::PlacedBlock(None),
                "consume_item" => CriterionCondition::ConsumeItem(None),
                "player_killed_entity" => CriterionCondition::PlayerKilledEntity(None),
                "enchanted_item" => CriterionCondition::EnchantedItem,
                "brewed_potion" => CriterionCondition::BrewedPotion,
                "villager_trade" => CriterionCondition::VillagerTrade,
                "impossible" => CriterionCondition::Impossible,
                _ => CriterionCondition::Any,
            };
            criteria.insert(cname.clone(), cond);
        }
    }
    if criteria.is_empty() {
        return None;
    }
    let requirements = if let Some(arr) = v.get("requirements").and_then(Value::as_array) {
        arr.iter()
            .filter_map(|g| {
                g.as_array().map(|inner| {
                    inner
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
            })
            .collect()
    } else {
        criteria.keys().map(|k| vec![k.clone()]).collect()
    };

    let display = v.get("display").and_then(|d| {
        let icon_id = d
            .get("icon")
            .and_then(|i| i.get("id").and_then(Value::as_str).or_else(|| i.as_str()))
            .and_then(|s| Identifier::parse(s).ok())?;
        let title_s = d
            .get("title")
            .and_then(|t| t.get("translate").or_else(|| t.get("text")))
            .and_then(Value::as_str)
            .unwrap_or("Advancement");
        let desc_s = d
            .get("description")
            .and_then(|t| t.get("translate").or_else(|| t.get("text")))
            .and_then(Value::as_str)
            .unwrap_or("");
        let frame = match d.get("frame").and_then(Value::as_str).unwrap_or("task") {
            "challenge" => AdvancementFrame::Challenge,
            "goal" => AdvancementFrame::Goal,
            _ => AdvancementFrame::Task,
        };
        let background = d
            .get("background")
            .and_then(Value::as_str)
            .and_then(|s| Identifier::parse(s).ok());
        Some(AdvancementDisplayWire {
            title: Component::literal(title_s),
            description: Component::literal(desc_s),
            icon: ItemStackTemplate {
                item: icon_id,
                count: 1,
                components: lux_core::item::DataComponentPatch::default(),
            },
            frame,
            background,
            show_toast: d.get("show_toast").and_then(Value::as_bool).unwrap_or(true),
            hidden: d.get("hidden").and_then(Value::as_bool).unwrap_or(false),
        })
    });

    let rew_xp = v
        .get("rewards")
        .and_then(|r| r.get("experience"))
        .and_then(Value::as_i64)
        .unwrap_or(0) as i32;
    let rew_recipes: Vec<Identifier> = v
        .get("rewards")
        .and_then(|r| r.get("recipes"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .filter_map(|s| Identifier::parse(s).ok())
                .collect()
        })
        .unwrap_or_default();
    let rew_loot: Vec<Identifier> = v
        .get("rewards")
        .and_then(|r| r.get("loot"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .filter_map(|s| Identifier::parse(s).ok())
                .collect()
        })
        .unwrap_or_default();

    Some(AdvancementDef {
        id,
        parent,
        display,
        criteria,
        requirements,
        rewards: AdvancementRewards {
            experience: rew_xp,
            recipes: rew_recipes,
            loot: rew_loot,
        },
        x: (idx % 12.0) * 1.5,
        y: (idx / 12.0).floor() * 1.5,
    })
}
