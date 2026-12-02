//! port: net.minecraft.world.item.ItemStack @26.3
//!
//! Wire codecs of `ItemStack` and `DataComponentPatch`: `OPTIONAL_STREAM_CODEC` is the
//! `ItemStack` impl, `STREAM_CODEC` is `read_non_empty`/`write_non_empty`,
//! `OPTIONAL_LIST_STREAM_CODEC` is `Vec<ItemStack>`.

use bytes::BytesMut;
use lux_core::chat::{self, Component};
use lux_core::item::data_component_patch::CustomEffectWire;
use lux_core::item::{ComponentValue, DataComponentPatch};
use lux_core::{Identifier, ItemStack};
use lux_data::builtin_registries::{DATA_COMPONENT_TYPE, ITEM};
use lux_nbt::Tag;

use crate::codec::{
    Decode, DecodeError, Encode, EncodeError, read_count, read_string, read_varint, write_count,
    write_string, write_varint,
};

/// `ItemLore.MAX_LINES`.
const MAX_LORE_LINES: usize = 256;
/// `Rarity.values().length`, `DyeColor.values().length`.
const RARITIES: i32 = 4;
const DYE_COLORS: i32 = 16;

/// Wire shape of a component type's `streamCodec()`.
#[derive(Clone, Copy)]
enum Shape {
    VarInt,
    Int,
    Float,
    Bool,
    Unit,
    Component,
    Lore,
    Identifier,
    /// `ByteBufCodecs.idMapper` over an enum with `OutOfBoundsStrategy.ZERO`.
    Ordinal(i32),
    Enchantments,
    PotionContents,
    Trim,
}

fn shape(type_id: i32) -> Result<Shape, DecodeError> {
    let name = DATA_COMPONENT_TYPE
        .name(type_id)
        .ok_or(DecodeError::Invalid("No value with id"))?;
    Ok(match name.strip_prefix("minecraft:").unwrap_or(name) {
        "max_stack_size"
        | "max_damage"
        | "damage"
        | "repair_cost"
        | "additional_trade_cost"
        | "map_id" => Shape::VarInt,
        "dyed_color" => Shape::Int,
        "minimum_attack_charge" | "potion_duration_scale" => Shape::Float,
        "enchantment_glint_override" => Shape::Bool,
        "unbreakable" | "creative_slot_lock" | "glider" | "waxed" => Shape::Unit,
        "custom_name" | "item_name" => Shape::Component,
        "lore" => Shape::Lore,
        "item_model" | "tooltip_style" | "note_block_sound" => Shape::Identifier,
        "rarity" => Shape::Ordinal(RARITIES),
        "dye"
        | "base_color"
        | "wolf/collar"
        | "cat/collar"
        | "sheep/color"
        | "shulker/color"
        | "tropical_fish/base_color"
        | "tropical_fish/pattern_color"
        | "cushion/color" => Shape::Ordinal(DYE_COLORS),
        "enchantments" | "stored_enchantments" => Shape::Enchantments,
        "potion_contents" => Shape::PotionContents,
        "trim" => Shape::Trim,
        // deviation: the remaining component value codecs (composite records, the NBT
        // `fromCodecWithRegistries` fallback) are not ported, so such a stack fails to decode.
        // Removed with the items/inventory milestone (ARCHITECTURE §10.2).
        _ => return Err(DecodeError::Invalid("Unsupported data component")),
    })
}

/// `ComponentSerialization.STREAM_CODEC`: the default NBT quota, unlike the trusted
/// `Component` impl.
fn read_component(r: &mut &[u8]) -> Result<Component, DecodeError> {
    chat::from_nbt(&Tag::decode(r)?).map_err(|_| DecodeError::Invalid("Failed to decode component"))
}

fn read_value(r: &mut &[u8], shape: Shape) -> Result<ComponentValue, DecodeError> {
    Ok(match shape {
        Shape::VarInt => ComponentValue::Int(read_varint(r)?),
        Shape::Int => ComponentValue::Rgb(i32::decode(r)?),
        Shape::Float => ComponentValue::Float(f32::decode(r)?),
        Shape::Bool => ComponentValue::Bool(bool::decode(r)?),
        Shape::Unit => ComponentValue::Unit,
        Shape::Component => ComponentValue::Component(Box::new(read_component(r)?)),
        Shape::Lore => {
            let n = read_count(r, MAX_LORE_LINES)?;
            let mut lines = Vec::with_capacity(n.min(r.len()));
            for _ in 0..n {
                lines.push(read_component(r)?);
            }
            ComponentValue::Lines(lines)
        }
        Shape::Identifier => ComponentValue::Identifier(Identifier::decode(r)?),
        Shape::Ordinal(len) => {
            let id = read_varint(r)?;
            ComponentValue::Ordinal(if (0..len).contains(&id) { id } else { 0 })
        }
        Shape::Enchantments => {
            let n = read_count(r, 256)?;
            let mut out = Vec::with_capacity(n.min(r.len()));
            for _ in 0..n {
                let ench_id = read_varint(r)?;
                let level = read_varint(r)?;
                out.push((ench_id, level));
            }
            ComponentValue::Enchantments(out)
        }
        Shape::PotionContents => {
            let potion = if bool::decode(r)? {
                Some(read_varint(r)?)
            } else {
                None
            };
            let custom_color = Option::<i32>::decode(r)?;
            let n_eff = read_count(r, 64)?;
            let mut custom_effects = Vec::with_capacity(n_eff.min(r.len()));
            for _ in 0..n_eff {
                let effect_id = read_varint(r)?;
                let amplifier = read_varint(r)?;
                let duration = read_varint(r)?;
                let ambient = bool::decode(r)?;
                let show_particles = bool::decode(r)?;
                let show_icon = bool::decode(r)?;
                // Skip optional hidden_effect chain if present (bounded against crafted cycles)
                let mut has_hidden = bool::decode(r)?;
                let mut depth = 0usize;
                while has_hidden {
                    if depth >= 32 {
                        return Err(DecodeError::Invalid("Potion hidden_effect depth exceeded"));
                    }
                    depth += 1;
                    let _ = read_varint(r)?;
                    let _ = read_varint(r)?;
                    let _ = bool::decode(r)?;
                    let _ = bool::decode(r)?;
                    let _ = bool::decode(r)?;
                    has_hidden = bool::decode(r)?;
                }
                custom_effects.push(CustomEffectWire {
                    effect_id,
                    amplifier,
                    duration,
                    ambient,
                    show_particles,
                    show_icon,
                });
            }
            let custom_name = if bool::decode(r)? {
                Some(read_string(r, 256)?)
            } else {
                None
            };
            ComponentValue::PotionContents {
                potion,
                custom_color,
                custom_effects,
                custom_name,
            }
        }
        Shape::Trim => {
            let mat = read_varint(r)?.saturating_sub(1);
            let pat = read_varint(r)?.saturating_sub(1);
            ComponentValue::Trim {
                material: mat,
                pattern: pat,
            }
        }
    })
}

fn write_value(w: &mut BytesMut, shape: Shape, value: &ComponentValue) -> Result<(), EncodeError> {
    // Java's typed `DataComponentType<T>` makes a mismatched value unrepresentable.
    let fits = match (shape, value) {
        (Shape::Ordinal(len), ComponentValue::Ordinal(v)) => (0..len).contains(v),
        (Shape::VarInt, ComponentValue::Int(_))
        | (Shape::Int, ComponentValue::Rgb(_))
        | (Shape::Float, ComponentValue::Float(_))
        | (Shape::Bool, ComponentValue::Bool(_))
        | (Shape::Unit, ComponentValue::Unit)
        | (Shape::Component, ComponentValue::Component(_))
        | (Shape::Lore, ComponentValue::Lines(_))
        | (Shape::Identifier, ComponentValue::Identifier(_))
        | (Shape::Enchantments, ComponentValue::Enchantments(_))
        | (Shape::PotionContents, ComponentValue::PotionContents { .. })
        | (Shape::Trim, ComponentValue::Trim { .. }) => true,
        _ => false,
    };
    if !fits {
        return Err(EncodeError::Invalid(
            "data component value does not match its type",
        ));
    }
    match value {
        ComponentValue::Int(v) | ComponentValue::Ordinal(v) => write_varint(w, *v),
        ComponentValue::Rgb(v) => v.encode(w)?,
        ComponentValue::Float(v) => v.encode(w)?,
        ComponentValue::Bool(v) => v.encode(w)?,
        ComponentValue::Unit => {}
        ComponentValue::Component(c) => c.encode(w)?,
        ComponentValue::Lines(lines) => {
            write_count(w, lines.len(), MAX_LORE_LINES)?;
            lines.iter().try_for_each(|c| c.encode(w))?;
        }
        ComponentValue::Identifier(id) => id.encode(w)?,
        ComponentValue::Enchantments(entries) => {
            write_count(w, entries.len(), 256)?;
            for &(id, level) in entries {
                write_varint(w, id);
                write_varint(w, level);
            }
        }
        ComponentValue::PotionContents {
            potion,
            custom_color,
            custom_effects,
            custom_name,
        } => {
            if let Some(pid) = potion {
                true.encode(w)?;
                write_varint(w, *pid);
            } else {
                false.encode(w)?;
            }
            custom_color.encode(w)?;
            write_count(w, custom_effects.len(), 64)?;
            for eff in custom_effects {
                write_varint(w, eff.effect_id);
                write_varint(w, eff.amplifier);
                write_varint(w, eff.duration);
                eff.ambient.encode(w)?;
                eff.show_particles.encode(w)?;
                eff.show_icon.encode(w)?;
                false.encode(w)?;
            }
            if let Some(name) = custom_name {
                true.encode(w)?;
                write_string(w, name, 256)?;
            } else {
                false.encode(w)?;
            }
        }
        ComponentValue::Trim { material, pattern } => {
            write_varint(w, material.wrapping_add(1));
            write_varint(w, pattern.wrapping_add(1));
        }
    }
    Ok(())
}

/// `DataComponentType.STREAM_CODEC`: registry id, `byIdOrThrow`.
fn read_type(r: &mut &[u8]) -> Result<i32, DecodeError> {
    let id = read_varint(r)?;
    DATA_COMPONENT_TYPE
        .name(id)
        .map(|_| id)
        .ok_or(DecodeError::Invalid("No value with id"))
}

// port: net.minecraft.core.component.DataComponentPatch#createStreamCodec h=86f2af01
impl Encode for DataComponentPatch {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        let positive = self.entries().iter().filter(|(_, v)| v.is_some()).count();
        write_varint(w, positive as i32);
        write_varint(w, (self.entries().len() - positive) as i32);
        for (t, v) in self.entries() {
            if let Some(v) = v {
                let shape =
                    shape(*t).map_err(|_| EncodeError::Invalid("Unsupported data component"))?;
                write_varint(w, *t);
                write_value(w, shape, v)?;
            }
        }
        for (t, v) in self.entries() {
            if v.is_none() {
                write_varint(w, *t);
            }
        }
        Ok(())
    }
}

impl Decode for DataComponentPatch {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let positive = read_count(r, 256)?;
        let negative = read_count(r, 256)?;
        let mut patch = DataComponentPatch::default();
        for _ in 0..positive {
            let t = read_type(r)?;
            let v = read_value(r, shape(t)?)?;
            patch.put(t, Some(v));
        }
        for _ in 0..negative {
            patch.put(read_type(r)?, None);
        }
        Ok(patch)
    }
}

/// `OPTIONAL_STREAM_CODEC`: an empty stack is a single `0`.
// port: net.minecraft.world.item.ItemStack#createOptionalStreamCodec h=9c206d5f
impl Encode for ItemStack {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        if self.is_empty() {
            write_varint(w, 0);
            return Ok(());
        }
        write_varint(w, self.count());
        write_item(w, &self.id)?;
        self.components.encode(w)
    }
}

impl Decode for ItemStack {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let count = read_varint(r)?;
        if count <= 0 {
            return Ok(ItemStack::empty());
        }
        let mut stack = ItemStack::new(read_item(r)?, count);
        stack.components = DataComponentPatch::decode(r)?;
        Ok(stack)
    }
}

/// `ItemStack.STREAM_CODEC`: the optional codec, rejecting the empty stack.
// port: net.minecraft.world.item.ItemStack#STREAM_CODEC h=8840f001
pub fn read_non_empty(r: &mut &[u8]) -> Result<ItemStack, DecodeError> {
    let stack = ItemStack::decode(r)?;
    if stack.is_empty() {
        return Err(DecodeError::Invalid("Empty ItemStack not allowed"));
    }
    Ok(stack)
}

pub fn write_non_empty(w: &mut BytesMut, stack: &ItemStack) -> Result<(), EncodeError> {
    if stack.is_empty() {
        return Err(EncodeError::Invalid("Empty ItemStack not allowed"));
    }
    stack.encode(w)
}

/// `Item.STREAM_CODEC`: item registry id, `byIdOrThrow`.
pub(crate) fn read_item(r: &mut &[u8]) -> Result<Identifier, DecodeError> {
    let name = ITEM
        .name(read_varint(r)?)
        .ok_or(DecodeError::Invalid("No value with id"))?;
    Identifier::parse(name).map_err(|_| DecodeError::Invalid("Invalid identifier"))
}

pub(crate) fn write_item(w: &mut BytesMut, id: &Identifier) -> Result<(), EncodeError> {
    let id = ITEM
        .id(&id.to_string())
        .ok_or(EncodeError::Invalid("Unknown item"))?;
    write_varint(w, id);
    Ok(())
}

// port: net.minecraft.world.item.ItemStackTemplate h=1c8fd2a6
/// A non-empty item: not air, `count != 0` (negative counts pass, as in vanilla).
#[derive(Debug, Clone, PartialEq)]
pub struct ItemStackTemplate {
    pub item: Identifier,
    pub count: i32,
    pub components: DataComponentPatch,
}

impl ItemStackTemplate {
    fn check(item: &Identifier, count: i32) -> bool {
        count != 0 && item.to_string() != "minecraft:air"
    }
}

// port: net.minecraft.world.item.ItemStackTemplate#STREAM_CODEC h=e0237bcf
impl Encode for ItemStackTemplate {
    fn encode(&self, w: &mut BytesMut) -> Result<(), EncodeError> {
        // the vanilla constructor rejects such a value before it can be written
        if !Self::check(&self.item, self.count) {
            return Err(EncodeError::Invalid("Item must be non-empty"));
        }
        write_item(w, &self.item)?;
        write_varint(w, self.count);
        self.components.encode(w)
    }
}

impl Decode for ItemStackTemplate {
    fn decode(r: &mut &[u8]) -> Result<Self, DecodeError> {
        let item = read_item(r)?;
        let count = read_varint(r)?;
        let components = DataComponentPatch::decode(r)?;
        if !Self::check(&item, count) {
            return Err(DecodeError::Invalid("Item must be non-empty"));
        }
        Ok(Self {
            item,
            count,
            components,
        })
    }
}
