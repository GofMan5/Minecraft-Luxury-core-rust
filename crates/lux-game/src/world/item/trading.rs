//! port: net.minecraft.world.item.trading @26.3
//!
//! Server-side Villager `MerchantOffer` / `MerchantOffers` model, demand & special-price cost
//! adjustment, wire conversion, and profession trade catalogs.

use lux_core::{Identifier, ItemStack};
use lux_data::builtin_registries::ITEM;
use lux_protocol::packets::play::{ItemCostWire, MerchantOfferWire};

#[derive(Debug, Clone)]
pub struct MerchantOffer {
    pub buy_a: ItemStack,
    pub buy_b: Option<ItemStack>,
    pub sell: ItemStack,
    pub uses: i32,
    pub max_uses: i32,
    pub xp: i32,
    pub special_price_diff: i32,
    pub price_multiplier: f32,
    pub demand: i32,
}

impl MerchantOffer {
    pub fn simple(buy_a: ItemStack, sell: ItemStack, max_uses: i32, xp: i32) -> Self {
        Self {
            buy_a,
            buy_b: None,
            sell,
            uses: 0,
            max_uses,
            xp,
            special_price_diff: 0,
            price_multiplier: 0.05,
            demand: 0,
        }
    }

    pub fn is_out_of_stock(&self) -> bool {
        self.uses >= self.max_uses
    }

    pub fn modified_cost_a_count(&self) -> i32 {
        let base = self.buy_a.count();
        let demand_bonus =
            (f32::from(base as i16) * (self.demand as f32) * self.price_multiplier).floor() as i32;
        (base + demand_bonus.max(0) + self.special_price_diff).clamp(1, 64)
    }

    pub fn satisfied_by(&self, a: &ItemStack, b: &ItemStack) -> bool {
        if self.is_out_of_stock() {
            return false;
        }
        let req_a = self.modified_cost_a_count();
        if a.is_empty() || a.id != self.buy_a.id || a.count() < req_a {
            return false;
        }
        match &self.buy_b {
            None => true,
            Some(bb) => !b.is_empty() && b.id == bb.id && b.count() >= bb.count(),
        }
    }

    pub fn take_payment(&mut self, a: &mut ItemStack, b: &mut ItemStack) -> bool {
        if !self.satisfied_by(a, b) {
            return false;
        }
        a.shrink(self.modified_cost_a_count());
        if a.is_empty() {
            *a = ItemStack::empty();
        }
        if let Some(bb) = &self.buy_b {
            b.shrink(bb.count());
            if b.is_empty() {
                *b = ItemStack::empty();
            }
        }
        self.uses += 1;
        true
    }

    pub fn to_wire(&self) -> Option<MerchantOfferWire> {
        let item_a_id = ITEM.id(&self.buy_a.id.to_string())?;
        let buy_b = match &self.buy_b {
            Some(bb) => Some(ItemCostWire {
                item_id: ITEM.id(&bb.id.to_string())?,
                count: bb.count(),
                components: Vec::new(),
            }),
            None => None,
        };
        Some(MerchantOfferWire {
            buy_a: ItemCostWire {
                item_id: item_a_id,
                count: self.buy_a.count(),
                components: Vec::new(),
            },
            sell: self.sell.clone(),
            buy_b,
            out_of_stock: self.is_out_of_stock(),
            uses: self.uses,
            max_uses: self.max_uses,
            xp: self.xp,
            special_price_diff: self.special_price_diff,
            price_multiplier: self.price_multiplier,
            demand: self.demand,
        })
    }
}

pub fn profession_offers(profession: &str, level: i32) -> Vec<MerchantOffer> {
    let bare = profession.strip_prefix("minecraft:").unwrap_or(profession);
    let item = |name: &str, count: i32| ItemStack::new(Identifier::vanilla(name), count);
    let mut list = match bare {
        "farmer" => vec![
            MerchantOffer::simple(item("wheat", 20), item("emerald", 1), 16, 2),
            MerchantOffer::simple(item("emerald", 1), item("bread", 6), 16, 1),
        ],
        "librarian" => vec![
            MerchantOffer::simple(item("paper", 24), item("emerald", 1), 16, 2),
            MerchantOffer::simple(item("emerald", 9), item("bookshelf", 1), 12, 1),
        ],
        "armorer" | "toolsmith" | "weaponsmith" => vec![
            MerchantOffer::simple(item("coal", 15), item("emerald", 1), 16, 2),
            MerchantOffer::simple(item("emerald", 4), item("iron_pickaxe", 1), 12, 1),
        ],
        "cleric" => vec![
            MerchantOffer::simple(item("rotten_flesh", 32), item("emerald", 1), 16, 2),
            MerchantOffer::simple(item("emerald", 1), item("redstone", 2), 12, 1),
        ],
        "cartographer" => vec![
            MerchantOffer::simple(item("paper", 24), item("emerald", 1), 16, 2),
            MerchantOffer::simple(item("emerald", 7), item("map", 1), 12, 1),
        ],
        _ => vec![
            MerchantOffer::simple(item("emerald", 1), item("bread", 4), 16, 2),
            MerchantOffer::simple(item("stick", 32), item("emerald", 1), 16, 2),
        ],
    };
    if level >= 2 {
        list.push(MerchantOffer::simple(
            item("iron_ingot", 4),
            item("emerald", 1),
            12,
            10,
        ));
    }
    list
}
