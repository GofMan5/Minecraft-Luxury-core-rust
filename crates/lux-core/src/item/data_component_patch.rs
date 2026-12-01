//! port: net.minecraft.core.component.DataComponentPatch @26.3
//!
//! Data only: the wire codec is in `lux-protocol::types::item_stack`.

use crate::chat::Component;
use crate::identifier::Identifier;

/// Wire payload for a custom `MobEffectInstance` inside `potion_contents`.
#[derive(Clone, PartialEq, Debug)]
pub struct CustomEffectWire {
    pub effect_id: i32,
    pub amplifier: i32,
    pub duration: i32,
    pub ambient: bool,
    pub show_particles: bool,
    pub show_icon: bool,
}

/// A data component value. Only the shapes whose network codec is ported exist here.
#[derive(Clone, PartialEq, Debug)]
pub enum ComponentValue {
    /// `VAR_INT` components (`max_stack_size`, `damage`, `map_id`, …).
    Int(i32),
    /// `INT` components (`dyed_color`).
    Rgb(i32),
    Float(f32),
    Bool(bool),
    /// `Unit` components (`unbreakable`, `glider`, …).
    Unit,
    Component(Box<Component>),
    /// `lore`.
    Lines(Vec<Component>),
    Identifier(Identifier),
    /// Enum ordinal (`rarity`, dye colours).
    Ordinal(i32),
    /// `enchantments` / `stored_enchantments` (`(enchantment_registry_id, level)`).
    Enchantments(Vec<(i32, i32)>),
    /// `potion_contents`.
    PotionContents {
        potion: Option<i32>,
        custom_color: Option<i32>,
        custom_effects: Vec<CustomEffectWire>,
        custom_name: Option<String>,
    },
    /// `trim` (`(trim_material_id, trim_pattern_id)`).
    Trim {
        material: i32,
        pattern: i32,
    },
}

/// Changes against an item's prototype, keyed by data component type network id, in insertion
/// order (`Reference2ObjectArrayMap`). `None` is `Removed`.
// deviation: no `PatchedDataComponentMap.fromPatch` sanitising against the prototype (defaults
// and removals of absent components are kept as sent): item prototypes arrive with the items
// milestone.
#[derive(Clone, Default, Debug)]
pub struct DataComponentPatch(Vec<(i32, Option<ComponentValue>)>);

impl DataComponentPatch {
    // port: net.minecraft.core.component.DataComponentPatch#isEmpty h=256c9c6f
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `map.put`: an existing key keeps its slot.
    pub fn put(&mut self, type_id: i32, value: Option<ComponentValue>) {
        match self.0.iter_mut().find(|(t, _)| *t == type_id) {
            Some(e) => e.1 = value,
            None => self.0.push((type_id, value)),
        }
    }

    pub fn get(&self, type_id: i32) -> Option<&Option<ComponentValue>> {
        self.0.iter().find(|(t, _)| *t == type_id).map(|(_, v)| v)
    }

    pub fn entries(&self) -> &[(i32, Option<ComponentValue>)] {
        &self.0
    }
}

/// Map equality: order does not matter.
impl PartialEq for DataComponentPatch {
    fn eq(&self, other: &Self) -> bool {
        self.0.len() == other.0.len() && self.0.iter().all(|(t, v)| other.get(*t) == Some(v))
    }
}
