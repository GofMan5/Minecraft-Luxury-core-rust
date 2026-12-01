//! port: net.minecraft.world.item.alchemy.PotionBrewing @26.3
//!
//! Full vanilla potion brewing rules: base mixes, primary potions, modifiers (redstone/glowstone/
//! fermented_spider_eye), splash/lingering conversions, and Brewing Stand progress simulation.

use crate::world::entity::mob_effect::MobEffectInstance;
use lux_core::item::ComponentValue;
use lux_core::{Identifier, ItemStack};
use lux_data::builtin_registries::{DATA_COMPONENT_TYPE, POTION};

pub fn get_potion_id(stack: &ItemStack) -> Option<i32> {
    let cid = DATA_COMPONENT_TYPE.id("minecraft:potion_contents")?;
    if let Some(Some(ComponentValue::PotionContents { potion, .. })) = stack.components.get(cid) {
        *potion
    } else {
        None
    }
}

pub fn set_potion_id(stack: &mut ItemStack, potion_id: i32) {
    if let Some(cid) = DATA_COMPONENT_TYPE.id("minecraft:potion_contents") {
        stack.components.put(
            cid,
            Some(ComponentValue::PotionContents {
                potion: Some(potion_id),
                custom_color: None,
                custom_effects: Vec::new(),
                custom_name: None,
            }),
        );
    }
}

pub fn make_potion_stack(container: &str, potion_name: &str) -> ItemStack {
    let id = Identifier::parse(container).unwrap_or_else(|_| Identifier::vanilla("potion"));
    let mut st = ItemStack::new(id, 1);
    if let Some(pid) = POTION.id(potion_name) {
        set_potion_id(&mut st, pid);
    }
    st
}

pub fn is_potion_item(stack: &ItemStack) -> bool {
    matches!(
        stack.id.path(),
        "potion" | "splash_potion" | "lingering_potion"
    )
}

pub fn is_brewing_ingredient(stack: &ItemStack) -> bool {
    matches!(
        stack.id.path(),
        "nether_wart"
            | "redstone"
            | "glowstone_dust"
            | "fermented_spider_eye"
            | "gunpowder"
            | "dragon_breath"
            | "sugar"
            | "rabbit_foot"
            | "glistering_melon_slice"
            | "spider_eye"
            | "pufferfish"
            | "magma_cream"
            | "golden_carrot"
            | "blaze_powder"
            | "ghast_tear"
            | "turtle_helmet"
            | "phantom_membrane"
            | "breeze_rod"
            | "cobweb"
            | "slime_block"
            | "stone"
    )
}

const POTION_MIXES: &[(&str, &str, &str)] = &[
    ("minecraft:water", "nether_wart", "minecraft:awkward"),
    ("minecraft:water", "redstone", "minecraft:mundane"),
    ("minecraft:water", "glowstone_dust", "minecraft:thick"),
    (
        "minecraft:water",
        "fermented_spider_eye",
        "minecraft:weakness",
    ),
    (
        "minecraft:awkward",
        "golden_carrot",
        "minecraft:night_vision",
    ),
    (
        "minecraft:night_vision",
        "redstone",
        "minecraft:long_night_vision",
    ),
    (
        "minecraft:night_vision",
        "fermented_spider_eye",
        "minecraft:invisibility",
    ),
    (
        "minecraft:long_night_vision",
        "fermented_spider_eye",
        "minecraft:long_invisibility",
    ),
    (
        "minecraft:invisibility",
        "redstone",
        "minecraft:long_invisibility",
    ),
    (
        "minecraft:awkward",
        "magma_cream",
        "minecraft:fire_resistance",
    ),
    (
        "minecraft:fire_resistance",
        "redstone",
        "minecraft:long_fire_resistance",
    ),
    ("minecraft:awkward", "rabbit_foot", "minecraft:leaping"),
    ("minecraft:leaping", "redstone", "minecraft:long_leaping"),
    (
        "minecraft:leaping",
        "glowstone_dust",
        "minecraft:strong_leaping",
    ),
    (
        "minecraft:leaping",
        "fermented_spider_eye",
        "minecraft:slowness",
    ),
    ("minecraft:awkward", "sugar", "minecraft:swiftness"),
    (
        "minecraft:swiftness",
        "redstone",
        "minecraft:long_swiftness",
    ),
    (
        "minecraft:swiftness",
        "glowstone_dust",
        "minecraft:strong_swiftness",
    ),
    (
        "minecraft:swiftness",
        "fermented_spider_eye",
        "minecraft:slowness",
    ),
    ("minecraft:slowness", "redstone", "minecraft:long_slowness"),
    (
        "minecraft:slowness",
        "glowstone_dust",
        "minecraft:strong_slowness",
    ),
    (
        "minecraft:awkward",
        "turtle_helmet",
        "minecraft:turtle_master",
    ),
    (
        "minecraft:turtle_master",
        "redstone",
        "minecraft:long_turtle_master",
    ),
    (
        "minecraft:turtle_master",
        "glowstone_dust",
        "minecraft:strong_turtle_master",
    ),
    (
        "minecraft:awkward",
        "pufferfish",
        "minecraft:water_breathing",
    ),
    (
        "minecraft:water_breathing",
        "redstone",
        "minecraft:long_water_breathing",
    ),
    (
        "minecraft:awkward",
        "glistering_melon_slice",
        "minecraft:healing",
    ),
    (
        "minecraft:healing",
        "glowstone_dust",
        "minecraft:strong_healing",
    ),
    (
        "minecraft:healing",
        "fermented_spider_eye",
        "minecraft:harming",
    ),
    (
        "minecraft:strong_healing",
        "fermented_spider_eye",
        "minecraft:strong_harming",
    ),
    (
        "minecraft:harming",
        "glowstone_dust",
        "minecraft:strong_harming",
    ),
    ("minecraft:awkward", "spider_eye", "minecraft:poison"),
    ("minecraft:poison", "redstone", "minecraft:long_poison"),
    (
        "minecraft:poison",
        "glowstone_dust",
        "minecraft:strong_poison",
    ),
    (
        "minecraft:poison",
        "fermented_spider_eye",
        "minecraft:harming",
    ),
    (
        "minecraft:strong_poison",
        "fermented_spider_eye",
        "minecraft:strong_harming",
    ),
    ("minecraft:awkward", "ghast_tear", "minecraft:regeneration"),
    (
        "minecraft:regeneration",
        "redstone",
        "minecraft:long_regeneration",
    ),
    (
        "minecraft:regeneration",
        "glowstone_dust",
        "minecraft:strong_regeneration",
    ),
    ("minecraft:awkward", "blaze_powder", "minecraft:strength"),
    ("minecraft:strength", "redstone", "minecraft:long_strength"),
    (
        "minecraft:strength",
        "glowstone_dust",
        "minecraft:strong_strength",
    ),
    ("minecraft:weakness", "redstone", "minecraft:long_weakness"),
    (
        "minecraft:awkward",
        "phantom_membrane",
        "minecraft:slow_falling",
    ),
    (
        "minecraft:slow_falling",
        "redstone",
        "minecraft:long_slow_falling",
    ),
    ("minecraft:awkward", "breeze_rod", "minecraft:wind_charged"),
    ("minecraft:awkward", "cobweb", "minecraft:weaving"),
    ("minecraft:awkward", "slime_block", "minecraft:oozing"),
    ("minecraft:awkward", "stone", "minecraft:infested"),
];

pub fn can_brew_slot(input: &ItemStack, ingredient: &ItemStack) -> bool {
    brew_mix(input, ingredient).is_some()
}

pub fn brew_mix(input: &ItemStack, ingredient: &ItemStack) -> Option<ItemStack> {
    if input.is_empty() || ingredient.is_empty() || !is_potion_item(input) {
        return None;
    }
    let ing_bare = ingredient.id.path();
    let in_bare = input.id.path();

    if ing_bare == "gunpowder" && in_bare == "potion" {
        let mut out = input.clone();
        out.id = Identifier::vanilla("splash_potion");
        return Some(out);
    }
    if ing_bare == "dragon_breath" && in_bare == "splash_potion" {
        let mut out = input.clone();
        out.id = Identifier::vanilla("lingering_potion");
        return Some(out);
    }

    let pid = get_potion_id(input)?;
    let p_name = POTION.name(pid)?;
    for &(from_p, req_ing, to_p) in POTION_MIXES {
        if from_p == p_name && req_ing == ing_bare {
            let new_pid = POTION.id(to_p)?;
            let mut out = input.clone();
            set_potion_id(&mut out, new_pid);
            return Some(out);
        }
    }
    None
}

/// Returns status effects conferred by consuming a potion stack (from `PotionContents` registry id).
pub fn potion_effects(stack: &ItemStack) -> Vec<MobEffectInstance> {
    let Some(pid) = get_potion_id(stack) else {
        return Vec::new();
    };
    let Some(name) = POTION.name(pid) else {
        return Vec::new();
    };
    let bare = name.strip_prefix("minecraft:").unwrap_or(name);
    let mut out = Vec::new();
    let push = |out: &mut Vec<MobEffectInstance>, eff: &str, dur: i32, amp: i32| {
        if let Some(m) = MobEffectInstance::new(eff, dur, amp) {
            out.push(m);
        }
    };
    match bare {
        "night_vision" => push(&mut out, "night_vision", 3600, 0),
        "long_night_vision" => push(&mut out, "night_vision", 9600, 0),
        "invisibility" => push(&mut out, "invisibility", 3600, 0),
        "long_invisibility" => push(&mut out, "invisibility", 9600, 0),
        "leaping" => push(&mut out, "jump_boost", 3600, 0),
        "long_leaping" => push(&mut out, "jump_boost", 9600, 0),
        "strong_leaping" => push(&mut out, "jump_boost", 1800, 1),
        "fire_resistance" => push(&mut out, "fire_resistance", 3600, 0),
        "long_fire_resistance" => push(&mut out, "fire_resistance", 9600, 0),
        "swiftness" => push(&mut out, "speed", 3600, 0),
        "long_swiftness" => push(&mut out, "speed", 9600, 0),
        "strong_swiftness" => push(&mut out, "speed", 1800, 1),
        "slowness" => push(&mut out, "slowness", 1800, 0),
        "long_slowness" => push(&mut out, "slowness", 4800, 0),
        "strong_slowness" => push(&mut out, "slowness", 400, 3),
        "turtle_master" => {
            push(&mut out, "slowness", 400, 3);
            push(&mut out, "resistance", 400, 2);
        }
        "long_turtle_master" => {
            push(&mut out, "slowness", 800, 3);
            push(&mut out, "resistance", 800, 2);
        }
        "strong_turtle_master" => {
            push(&mut out, "slowness", 400, 5);
            push(&mut out, "resistance", 400, 3);
        }
        "water_breathing" => push(&mut out, "water_breathing", 3600, 0),
        "long_water_breathing" => push(&mut out, "water_breathing", 9600, 0),
        "healing" => push(&mut out, "instant_health", 1, 0),
        "strong_healing" => push(&mut out, "instant_health", 1, 1),
        "harming" => push(&mut out, "instant_damage", 1, 0),
        "strong_harming" => push(&mut out, "instant_damage", 1, 1),
        "poison" => push(&mut out, "poison", 900, 0),
        "long_poison" => push(&mut out, "poison", 1800, 0),
        "strong_poison" => push(&mut out, "poison", 432, 1),
        "regeneration" => push(&mut out, "regeneration", 900, 0),
        "long_regeneration" => push(&mut out, "regeneration", 1800, 0),
        "strong_regeneration" => push(&mut out, "regeneration", 450, 1),
        "strength" => push(&mut out, "strength", 3600, 0),
        "long_strength" => push(&mut out, "strength", 9600, 0),
        "strong_strength" => push(&mut out, "strength", 1800, 1),
        "weakness" => push(&mut out, "weakness", 1800, 0),
        "long_weakness" => push(&mut out, "weakness", 4800, 0),
        "slow_falling" => push(&mut out, "slow_falling", 1800, 0),
        "long_slow_falling" => push(&mut out, "slow_falling", 4800, 0),
        "wind_charged" => push(&mut out, "wind_charged", 3600, 0),
        "weaving" => push(&mut out, "weaving", 3600, 0),
        "oozing" => push(&mut out, "oozing", 3600, 0),
        "infested" => push(&mut out, "infested", 3600, 0),
        _ => {}
    }
    out
}
