//! port: net.minecraft.world.level.block.entity.BlockEntity @26.3
//!
//! Anvil-serialized block entities (`Chest`, `Furnace`, `Dispenser`/`Dropper`, `Sign`) stored
//! per-chunk in `LevelChunk::block_entities` and synced to clients via `BlockEntityData`.

use lux_core::item::ComponentValue;
use lux_core::item::data_component_patch::CustomEffectWire;
use lux_core::{BlockPos, Direction, Identifier, ItemStack};
use lux_data::builtin_registries::{BLOCK_ENTITY_TYPE, DATA_COMPONENT_TYPE};
use lux_jcompat::JavaString;
use lux_nbt::{CompoundTag, ListTag, Tag};

use crate::world::item::alchemy::{brew_mix, can_brew_slot};
use crate::world::item::crafting::{RecipeBook, SmeltingKind};
use crate::world::item::item_props::{fuel_burn_time, max_stack_size};
use crate::world::level::block_state_props::{
    block_name, decode_state_nbt, default_state_by_name, encode_state_nbt, get_state_property,
    with_state_property,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FurnaceVariant {
    Furnace,
    BlastFurnace,
    Smoker,
}

impl FurnaceVariant {
    pub fn id(self) -> &'static str {
        match self {
            Self::Furnace => "minecraft:furnace",
            Self::BlastFurnace => "minecraft:blast_furnace",
            Self::Smoker => "minecraft:smoker",
        }
    }

    pub fn menu_type_name(self) -> &'static str {
        match self {
            Self::Furnace => "minecraft:furnace",
            Self::BlastFurnace => "minecraft:blast_furnace",
            Self::Smoker => "minecraft:smoker",
        }
    }

    pub fn smelting_kind(self) -> SmeltingKind {
        match self {
            Self::Furnace => SmeltingKind::Smelting,
            Self::BlastFurnace => SmeltingKind::Blasting,
            Self::Smoker => SmeltingKind::Smoking,
        }
    }
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum BlockEntityDataModel {
    Chest {
        pos: BlockPos,
        trapped: bool,
        items: [ItemStack; 27],
    },
    Furnace {
        pos: BlockPos,
        variant: FurnaceVariant,
        items: [ItemStack; 3],
        lit_time_remaining: i16,
        lit_total_time: i16,
        cooking_time_spent: i16,
        cooking_total_time: i16,
    },
    Dispenser {
        pos: BlockPos,
        dropper: bool,
        items: [ItemStack; 9],
    },
    Sign {
        pos: BlockPos,
        hanging: bool,
        front: [String; 4],
        back: [String; 4],
    },
    Comparator {
        pos: BlockPos,
        output_signal: i32,
    },
    MovingPiston {
        pos: BlockPos,
        moved_state: u16,
        facing: Direction,
        extending: bool,
        source: bool,
        progress: f32,
        progress_o: f32,
        last_ticked: i64,
    },
    BrewingStand {
        pos: BlockPos,
        items: [ItemStack; 5],
        brew_time: i16,
        fuel: i8,
    },
    Hopper {
        pos: BlockPos,
        facing: Direction,
        items: [ItemStack; 5],
        transfer_cooldown: i32,
    },
    CommandBlock {
        pos: BlockPos,
        command: String,
        auto: bool,
        track_output: bool,
    },
    Beacon {
        pos: BlockPos,
        primary_effect: Option<i32>,
        secondary_effect: Option<i32>,
        levels: i32,
    },
    Jigsaw {
        pos: BlockPos,
        name: String,
        target: String,
        pool: String,
        final_state: String,
        joint: String,
    },
    Structure {
        pos: BlockPos,
        name: String,
        author: String,
        metadata: String,
        mode: i32,
    },
}

impl BlockEntityDataModel {
    pub fn default_for_block(state: u16, pos: BlockPos) -> Option<Self> {
        let bare = block_name(state).strip_prefix("minecraft:").unwrap_or("");
        match bare {
            "chest" => Some(Self::Chest {
                pos,
                trapped: false,
                items: std::array::from_fn(|_| ItemStack::empty()),
            }),
            "trapped_chest" => Some(Self::Chest {
                pos,
                trapped: true,
                items: std::array::from_fn(|_| ItemStack::empty()),
            }),
            "furnace" => Some(Self::Furnace {
                pos,
                variant: FurnaceVariant::Furnace,
                items: std::array::from_fn(|_| ItemStack::empty()),
                lit_time_remaining: 0,
                lit_total_time: 0,
                cooking_time_spent: 0,
                cooking_total_time: 200,
            }),
            "blast_furnace" => Some(Self::Furnace {
                pos,
                variant: FurnaceVariant::BlastFurnace,
                items: std::array::from_fn(|_| ItemStack::empty()),
                lit_time_remaining: 0,
                lit_total_time: 0,
                cooking_time_spent: 0,
                cooking_total_time: 100,
            }),
            "smoker" => Some(Self::Furnace {
                pos,
                variant: FurnaceVariant::Smoker,
                items: std::array::from_fn(|_| ItemStack::empty()),
                lit_time_remaining: 0,
                lit_total_time: 0,
                cooking_time_spent: 0,
                cooking_total_time: 100,
            }),
            "dispenser" => Some(Self::Dispenser {
                pos,
                dropper: false,
                items: std::array::from_fn(|_| ItemStack::empty()),
            }),
            "dropper" => Some(Self::Dispenser {
                pos,
                dropper: true,
                items: std::array::from_fn(|_| ItemStack::empty()),
            }),
            _ if bare.ends_with("hanging_sign") => Some(Self::Sign {
                pos,
                hanging: true,
                front: Default::default(),
                back: Default::default(),
            }),
            _ if bare.ends_with("_sign") => Some(Self::Sign {
                pos,
                hanging: false,
                front: Default::default(),
                back: Default::default(),
            }),
            "comparator" => Some(Self::Comparator {
                pos,
                output_signal: 0,
            }),
            "moving_piston" => Some(Self::MovingPiston {
                pos,
                moved_state: default_state_by_name("minecraft:air").unwrap_or(0),
                facing: Direction::North,
                extending: true,
                source: false,
                progress: 0.0,
                progress_o: 0.0,
                last_ticked: 0,
            }),
            "brewing_stand" => Some(Self::BrewingStand {
                pos,
                items: std::array::from_fn(|_| ItemStack::empty()),
                brew_time: 0,
                fuel: 0,
            }),
            "hopper" => {
                let facing = match get_state_property(state, "facing") {
                    Some("north") => Direction::North,
                    Some("south") => Direction::South,
                    Some("west") => Direction::West,
                    Some("east") => Direction::East,
                    _ => Direction::Down,
                };
                Some(Self::Hopper {
                    pos,
                    facing,
                    items: std::array::from_fn(|_| ItemStack::empty()),
                    transfer_cooldown: 0,
                })
            }
            "beacon" => Some(Self::Beacon {
                pos,
                primary_effect: None,
                secondary_effect: None,
                levels: 0,
            }),
            "command_block" | "repeating_command_block" | "chain_command_block" => {
                Some(Self::CommandBlock {
                    pos,
                    command: String::new(),
                    auto: false,
                    track_output: true,
                })
            }
            "jigsaw" => Some(Self::Jigsaw {
                pos,
                name: "minecraft:empty".into(),
                target: "minecraft:empty".into(),
                pool: "minecraft:empty".into(),
                final_state: "minecraft:air".into(),
                joint: "rollable".into(),
            }),
            "structure_block" => Some(Self::Structure {
                pos,
                name: String::new(),
                author: String::new(),
                metadata: String::new(),
                mode: 0,
            }),
            _ => None,
        }
    }

    pub fn registry_id(&self) -> i32 {
        let name = match self {
            Self::Chest { trapped, .. } => {
                if *trapped {
                    "minecraft:trapped_chest"
                } else {
                    "minecraft:chest"
                }
            }
            Self::Furnace { variant, .. } => variant.id(),
            Self::Dispenser { dropper, .. } => {
                if *dropper {
                    "minecraft:dropper"
                } else {
                    "minecraft:dispenser"
                }
            }
            Self::Sign { hanging, .. } => {
                if *hanging {
                    "minecraft:hanging_sign"
                } else {
                    "minecraft:sign"
                }
            }
            Self::Comparator { .. } => "minecraft:comparator",
            Self::MovingPiston { .. } => "minecraft:piston",
            Self::BrewingStand { .. } => "minecraft:brewing_stand",
            Self::Hopper { .. } => "minecraft:hopper",
            Self::CommandBlock { .. } => "minecraft:command_block",
            Self::Beacon { .. } => "minecraft:beacon",
            Self::Jigsaw { .. } => "minecraft:jigsaw",
            Self::Structure { .. } => "minecraft:structure_block",
        };
        BLOCK_ENTITY_TYPE.id(name).unwrap_or(0)
    }

    pub fn pos(&self) -> BlockPos {
        match self {
            Self::Chest { pos, .. }
            | Self::Furnace { pos, .. }
            | Self::Dispenser { pos, .. }
            | Self::Sign { pos, .. }
            | Self::Comparator { pos, .. }
            | Self::MovingPiston { pos, .. }
            | Self::BrewingStand { pos, .. }
            | Self::Hopper { pos, .. }
            | Self::CommandBlock { pos, .. }
            | Self::Beacon { pos, .. }
            | Self::Jigsaw { pos, .. }
            | Self::Structure { pos, .. } => *pos,
        }
    }

    pub fn drops(&self) -> Vec<ItemStack> {
        let slice: &[ItemStack] = match self {
            Self::Chest { items, .. } => items,
            Self::Furnace { items, .. } => items,
            Self::Dispenser { items, .. } => items,
            Self::BrewingStand { items, .. } => items,
            Self::Hopper { items, .. } => items,
            Self::Sign { .. }
            | Self::Comparator { .. }
            | Self::MovingPiston { .. }
            | Self::CommandBlock { .. }
            | Self::Beacon { .. }
            | Self::Jigsaw { .. }
            | Self::Structure { .. } => &[],
        };
        slice.iter().filter(|s| !s.is_empty()).cloned().collect()
    }

    pub fn to_anvil_nbt(&self) -> CompoundTag {
        let mut root = CompoundTag::new();
        let pos = self.pos();
        root.insert("x", Tag::Int(pos.x));
        root.insert("y", Tag::Int(pos.y));
        root.insert("z", Tag::Int(pos.z));
        root.insert("keepPacked", Tag::Byte(0));
        match self {
            Self::Chest { trapped, items, .. } => {
                let id = if *trapped {
                    "minecraft:trapped_chest"
                } else {
                    "minecraft:chest"
                };
                root.insert("id", Tag::String(JavaString::from(id)));
                root.insert("Items", Tag::List(encode_item_list(items)));
            }
            Self::Furnace {
                variant,
                items,
                lit_time_remaining,
                lit_total_time,
                cooking_time_spent,
                cooking_total_time,
                ..
            } => {
                root.insert("id", Tag::String(JavaString::from(variant.id())));
                root.insert("lit_time_remaining", Tag::Short(*lit_time_remaining));
                root.insert("lit_total_time", Tag::Short(*lit_total_time));
                root.insert("cooking_time_spent", Tag::Short(*cooking_time_spent));
                root.insert("cooking_total_time", Tag::Short(*cooking_total_time));
                root.insert("Items", Tag::List(encode_item_list(items)));
            }
            Self::Dispenser { dropper, items, .. } => {
                let id = if *dropper {
                    "minecraft:dropper"
                } else {
                    "minecraft:dispenser"
                };
                root.insert("id", Tag::String(JavaString::from(id)));
                root.insert("Items", Tag::List(encode_item_list(items)));
            }
            Self::Sign {
                hanging,
                front,
                back,
                ..
            } => {
                let id = if *hanging {
                    "minecraft:hanging_sign"
                } else {
                    "minecraft:sign"
                };
                root.insert("id", Tag::String(JavaString::from(id)));
                root.insert("front_text", Tag::Compound(encode_sign_side(front)));
                root.insert("back_text", Tag::Compound(encode_sign_side(back)));
            }
            Self::Comparator { output_signal, .. } => {
                root.insert("id", Tag::String(JavaString::from("minecraft:comparator")));
                root.insert("OutputSignal", Tag::Int(*output_signal));
            }
            Self::MovingPiston {
                moved_state,
                facing,
                extending,
                source,
                progress,
                ..
            } => {
                root.insert("id", Tag::String(JavaString::from("minecraft:piston")));
                root.insert("blockState", Tag::Compound(encode_state_nbt(*moved_state)));
                root.insert("facing", Tag::Int(facing.get_3d_data_value()));
                root.insert("extending", Tag::Byte(i8::from(*extending)));
                root.insert("source", Tag::Byte(i8::from(*source)));
                root.insert("progress", Tag::Float(*progress));
            }
            Self::BrewingStand {
                items,
                brew_time,
                fuel,
                ..
            } => {
                root.insert(
                    "id",
                    Tag::String(JavaString::from("minecraft:brewing_stand")),
                );
                root.insert("BrewTime", Tag::Short(*brew_time));
                root.insert("Fuel", Tag::Byte(*fuel));
                root.insert("Items", Tag::List(encode_item_list(items)));
            }
            Self::Hopper {
                items,
                transfer_cooldown,
                ..
            } => {
                root.insert("id", Tag::String(JavaString::from("minecraft:hopper")));
                root.insert("TransferCooldown", Tag::Int(*transfer_cooldown));
                root.insert("Items", Tag::List(encode_item_list(items)));
            }
            Self::CommandBlock {
                command,
                auto,
                track_output,
                ..
            } => {
                root.insert(
                    "id",
                    Tag::String(JavaString::from("minecraft:command_block")),
                );
                root.insert("Command", Tag::String(JavaString::from(command.as_str())));
                root.insert("auto", Tag::Byte(i8::from(*auto)));
                root.insert("TrackOutput", Tag::Byte(i8::from(*track_output)));
            }
            Self::Beacon {
                primary_effect,
                secondary_effect,
                levels,
                ..
            } => {
                root.insert("id", Tag::String(JavaString::from("minecraft:beacon")));
                root.insert("Levels", Tag::Int(*levels));
                if let Some(p) = primary_effect {
                    root.insert("Primary", Tag::Int(*p));
                }
                if let Some(s) = secondary_effect {
                    root.insert("Secondary", Tag::Int(*s));
                }
            }
            Self::Jigsaw {
                name,
                target,
                pool,
                final_state,
                joint,
                ..
            } => {
                root.insert("id", Tag::String(JavaString::from("minecraft:jigsaw")));
                root.insert("name", Tag::String(JavaString::from(name.as_str())));
                root.insert("target", Tag::String(JavaString::from(target.as_str())));
                root.insert("pool", Tag::String(JavaString::from(pool.as_str())));
                root.insert(
                    "final_state",
                    Tag::String(JavaString::from(final_state.as_str())),
                );
                root.insert("joint", Tag::String(JavaString::from(joint.as_str())));
            }
            Self::Structure {
                name,
                author,
                metadata,
                mode,
                ..
            } => {
                root.insert(
                    "id",
                    Tag::String(JavaString::from("minecraft:structure_block")),
                );
                root.insert("name", Tag::String(JavaString::from(name.as_str())));
                root.insert("author", Tag::String(JavaString::from(author.as_str())));
                root.insert("metadata", Tag::String(JavaString::from(metadata.as_str())));
                root.insert("mode", Tag::Int(*mode));
            }
        }
        root
    }

    pub fn from_anvil_nbt(tag: &CompoundTag) -> Option<Self> {
        let pos = BlockPos::new(nbt_int(tag, "x")?, nbt_int(tag, "y")?, nbt_int(tag, "z")?);
        let id = match tag.get("id") {
            Some(Tag::String(s)) => s.as_str()?.to_string(),
            _ => return None,
        };
        match id.as_str() {
            "minecraft:chest" | "minecraft:trapped_chest" => {
                let mut items = std::array::from_fn(|_| ItemStack::empty());
                decode_item_list(tag.get("Items"), &mut items);
                Some(Self::Chest {
                    pos,
                    trapped: id == "minecraft:trapped_chest",
                    items,
                })
            }
            "minecraft:furnace" | "minecraft:blast_furnace" | "minecraft:smoker" => {
                let variant = match id.as_str() {
                    "minecraft:blast_furnace" => FurnaceVariant::BlastFurnace,
                    "minecraft:smoker" => FurnaceVariant::Smoker,
                    _ => FurnaceVariant::Furnace,
                };
                let mut items = std::array::from_fn(|_| ItemStack::empty());
                decode_item_list(tag.get("Items"), &mut items);
                Some(Self::Furnace {
                    pos,
                    variant,
                    items,
                    lit_time_remaining: nbt_short(tag, "lit_time_remaining").unwrap_or(0),
                    lit_total_time: nbt_short(tag, "lit_total_time").unwrap_or(0),
                    cooking_time_spent: nbt_short(tag, "cooking_time_spent").unwrap_or(0),
                    cooking_total_time: nbt_short(tag, "cooking_total_time").unwrap_or(200),
                })
            }
            "minecraft:dispenser" | "minecraft:dropper" => {
                let mut items = std::array::from_fn(|_| ItemStack::empty());
                decode_item_list(tag.get("Items"), &mut items);
                Some(Self::Dispenser {
                    pos,
                    dropper: id == "minecraft:dropper",
                    items,
                })
            }
            "minecraft:sign" | "minecraft:hanging_sign" => Some(Self::Sign {
                pos,
                hanging: id == "minecraft:hanging_sign",
                front: decode_sign_side(tag.get("front_text")),
                back: decode_sign_side(tag.get("back_text")),
            }),
            "minecraft:comparator" => Some(Self::Comparator {
                pos,
                output_signal: nbt_int(tag, "OutputSignal").unwrap_or(0),
            }),
            "minecraft:piston" => {
                let moved_state = match tag.get("blockState") {
                    Some(Tag::Compound(c)) => decode_state_nbt(c).unwrap_or(0),
                    _ => 0,
                };
                let facing_idx = nbt_int(tag, "facing").unwrap_or(2).clamp(0, 5) as usize;
                let facing = Direction::VALUES[facing_idx];
                let extending = matches!(tag.get("extending"), Some(Tag::Byte(b)) if *b != 0);
                let source = matches!(tag.get("source"), Some(Tag::Byte(b)) if *b != 0);
                let progress = match tag.get("progress") {
                    Some(Tag::Float(f)) => *f,
                    _ => 0.0,
                };
                Some(Self::MovingPiston {
                    pos,
                    moved_state,
                    facing,
                    extending,
                    source,
                    progress,
                    progress_o: progress,
                    last_ticked: 0,
                })
            }
            "minecraft:brewing_stand" => {
                let mut items = std::array::from_fn(|_| ItemStack::empty());
                decode_item_list(tag.get("Items"), &mut items);
                let fuel = match tag.get("Fuel") {
                    Some(Tag::Byte(b)) => *b,
                    _ => nbt_int(tag, "Fuel").unwrap_or(0) as i8,
                };
                Some(Self::BrewingStand {
                    pos,
                    items,
                    brew_time: nbt_short(tag, "BrewTime").unwrap_or(0),
                    fuel,
                })
            }
            "minecraft:hopper" => {
                let mut items = std::array::from_fn(|_| ItemStack::empty());
                decode_item_list(tag.get("Items"), &mut items);
                Some(Self::Hopper {
                    pos,
                    facing: Direction::Down,
                    items,
                    transfer_cooldown: nbt_int(tag, "TransferCooldown").unwrap_or(0),
                })
            }
            "minecraft:command_block" => {
                let command = match tag.get("Command") {
                    Some(Tag::String(s)) => s.as_str().unwrap_or("").to_string(),
                    _ => String::new(),
                };
                let auto = matches!(tag.get("auto"), Some(Tag::Byte(b)) if *b != 0);
                let track_output = !matches!(tag.get("TrackOutput"), Some(Tag::Byte(b)) if *b == 0);
                Some(Self::CommandBlock {
                    pos,
                    command,
                    auto,
                    track_output,
                })
            }
            "minecraft:beacon" => Some(Self::Beacon {
                pos,
                primary_effect: nbt_int(tag, "Primary"),
                secondary_effect: nbt_int(tag, "Secondary"),
                levels: nbt_int(tag, "Levels").unwrap_or(0),
            }),
            "minecraft:jigsaw" => {
                let get_s = |k: &str, d: &str| match tag.get(k) {
                    Some(Tag::String(s)) => s.as_str().unwrap_or(d).to_string(),
                    _ => d.to_string(),
                };
                Some(Self::Jigsaw {
                    pos,
                    name: get_s("name", "minecraft:empty"),
                    target: get_s("target", "minecraft:empty"),
                    pool: get_s("pool", "minecraft:empty"),
                    final_state: get_s("final_state", "minecraft:air"),
                    joint: get_s("joint", "rollable"),
                })
            }
            "minecraft:structure_block" => {
                let get_s = |k: &str| match tag.get(k) {
                    Some(Tag::String(s)) => s.as_str().unwrap_or("").to_string(),
                    _ => String::new(),
                };
                Some(Self::Structure {
                    pos,
                    name: get_s("name"),
                    author: get_s("author"),
                    metadata: get_s("metadata"),
                    mode: nbt_int(tag, "mode").unwrap_or(0),
                })
            }
            _ => None,
        }
    }

    pub fn comparator_analog_output(&self) -> i32 {
        match self {
            Self::Chest { items, .. } => analog_from_slots(items),
            Self::Furnace { items, .. } => analog_from_slots(items),
            Self::Dispenser { items, .. } => analog_from_slots(items),
            Self::BrewingStand { items, .. } => analog_from_slots(items),
            Self::Hopper { items, .. } => analog_from_slots(items),
            _ => 0,
        }
    }

    pub fn tick_furnace(&mut self, recipes: &RecipeBook, cur_state: u16) -> Option<u16> {
        let Self::Furnace {
            variant,
            items,
            lit_time_remaining,
            lit_total_time,
            cooking_time_spent,
            cooking_total_time,
            ..
        } = self
        else {
            return None;
        };

        let was_lit = *lit_time_remaining > 0;
        if *lit_time_remaining > 0 {
            *lit_time_remaining -= 1;
        }

        let smelting = recipes.match_smelting(&items[0], variant.smelting_kind());
        let can_smelt = if let Some(recipe) = smelting {
            *cooking_total_time = recipe.cooking_time as i16;
            if items[2].is_empty() {
                true
            } else {
                ItemStack::is_same_item_same_components(&items[2], &recipe.result)
                    && items[2].count() + recipe.result.count() <= max_stack_size(&items[2])
            }
        } else {
            false
        };

        if (*lit_time_remaining > 0 || can_smelt) && *lit_time_remaining <= 0 && can_smelt {
            let fuel_ticks = fuel_burn_time(&items[1]).clamp(0, i16::MAX as i32) as i16;
            if fuel_ticks > 0 {
                *lit_total_time = fuel_ticks;
                *lit_time_remaining = fuel_ticks;
                let was_lava = items[1].id == Identifier::vanilla("lava_bucket");
                items[1].shrink(1);
                if items[1].is_empty() && was_lava {
                    items[1] = ItemStack::new(Identifier::vanilla("bucket"), 1);
                }
            }
        }

        if *lit_time_remaining > 0 && can_smelt {
            *cooking_time_spent += 1;
            if *cooking_time_spent >= (*cooking_total_time).max(1) {
                *cooking_time_spent = 0;
                if let Some(recipe) = recipes.match_smelting(&items[0], variant.smelting_kind()) {
                    let out_stack = recipe.result.clone();
                    if items[2].is_empty() {
                        items[2] = out_stack;
                    } else {
                        items[2].grow(out_stack.count());
                    }
                    items[0].shrink(1);
                    if items[0].is_empty() {
                        items[0] = ItemStack::empty();
                    }
                }
            }
        } else {
            *cooking_time_spent = (*cooking_time_spent - 2).max(0);
        }

        let is_lit = *lit_time_remaining > 0;
        if was_lit != is_lit {
            with_state_property(cur_state, "lit", if is_lit { "true" } else { "false" })
        } else {
            None
        }
    }

    // port: net.minecraft.world.level.block.entity.BrewingStandBlockEntity#serverTick
    /// Returns `(new_block_state_if_bottle_flags_changed, finished_brewing)`.
    pub fn tick_brewing_stand(&mut self, cur_state: u16) -> (Option<u16>, bool) {
        let Self::BrewingStand {
            items,
            brew_time,
            fuel,
            ..
        } = self
        else {
            return (None, false);
        };

        if *fuel <= 0 && !items[4].is_empty() && items[4].id == Identifier::vanilla("blaze_powder")
        {
            *fuel = 20;
            items[4].shrink(1);
            if items[4].is_empty() {
                items[4] = ItemStack::empty();
            }
        }

        let can_brew = !items[3].is_empty() && (0..3).any(|i| can_brew_slot(&items[i], &items[3]));

        let mut finished = false;
        if *brew_time > 0 {
            *brew_time -= 1;
            if *brew_time == 0 && can_brew {
                let ing = items[3].clone();
                for slot in &mut items[0..3] {
                    if let Some(out) = brew_mix(slot, &ing) {
                        *slot = out;
                    }
                }
                items[3].shrink(1);
                if items[3].is_empty() {
                    items[3] = ItemStack::empty();
                }
                finished = true;
            } else if !can_brew {
                *brew_time = 0;
            }
        } else if can_brew && *fuel > 0 {
            *fuel -= 1;
            *brew_time = 400;
        }

        let mut next_state = cur_state;
        let mut changed = false;
        for (i, slot) in items[0..3].iter().enumerate() {
            let prop = match i {
                0 => "has_bottle_0",
                1 => "has_bottle_1",
                _ => "has_bottle_2",
            };
            let val = if slot.is_empty() { "false" } else { "true" };
            if let Some(st) = with_state_property(next_state, prop, val)
                && st != next_state
            {
                next_state = st;
                changed = true;
            }
        }
        (if changed { Some(next_state) } else { None }, finished)
    }
}

/// Inserts as much of `stack` as possible into `slots` (merging stacks first, then empty slots).
/// Returns `true` if any quantity was inserted.
pub fn insert_stack_into_slots(slots: &mut [ItemStack], stack: &mut ItemStack) -> bool {
    if stack.is_empty() {
        return false;
    }
    let before = stack.count();
    let max = max_stack_size(stack).clamp(1, 64);
    for slot in slots.iter_mut() {
        if !slot.is_empty()
            && slot.count() < max
            && ItemStack::is_same_item_same_components(slot, stack)
        {
            let move_cnt = stack.count().min(max - slot.count());
            if move_cnt > 0 {
                slot.grow(move_cnt);
                stack.shrink(move_cnt);
                if stack.is_empty() {
                    *stack = ItemStack::empty();
                    return true;
                }
            }
        }
    }
    for slot in slots.iter_mut() {
        if slot.is_empty() {
            let take = stack.count().min(max);
            let mut placed = stack.clone();
            placed.set_count(take);
            *slot = placed;
            stack.shrink(take);
            if stack.is_empty() {
                *stack = ItemStack::empty();
                return true;
            }
        }
    }
    stack.count() != before
}

/// Inserts `incoming` into destination `BlockEntityDataModel` respecting Vanilla side rules
/// (`Furnace` top/side -> slot 0, bottom/other sides -> fuel slot 1; `BrewingStand` fuel/ing/bottles).
pub fn transfer_one_to_be(
    dst: &mut BlockEntityDataModel,
    incoming: &mut ItemStack,
    from_dir: Direction,
) -> bool {
    if incoming.is_empty() {
        return false;
    }
    match dst {
        BlockEntityDataModel::Chest { items, .. } => insert_stack_into_slots(items, incoming),
        BlockEntityDataModel::Dispenser { items, .. } => insert_stack_into_slots(items, incoming),
        BlockEntityDataModel::Hopper { items, .. } => insert_stack_into_slots(items, incoming),
        BlockEntityDataModel::Furnace { items, .. } => {
            if from_dir == Direction::Down {
                // Inserted from top of furnace into input slot 0
                insert_stack_into_slots(&mut items[0..1], incoming)
            } else {
                // Sides insert fuel into slot 1 when valid fuel
                if fuel_burn_time(incoming) > 0 {
                    insert_stack_into_slots(&mut items[1..2], incoming)
                } else {
                    false
                }
            }
        }
        BlockEntityDataModel::BrewingStand { items, .. } => {
            if incoming.id == Identifier::vanilla("blaze_powder") {
                insert_stack_into_slots(&mut items[4..5], incoming)
            } else if from_dir == Direction::Down {
                insert_stack_into_slots(&mut items[3..4], incoming)
            } else {
                insert_stack_into_slots(&mut items[0..3], incoming)
            }
        }
        _ => false,
    }
}

/// Fast zero-allocation check on serialized NBT to decide whether a Furnace or BrewingStand
/// currently needs ticking this tick (skipping chunk clones for idle empty blocks).
pub fn tag_needs_be_tick(tag: &CompoundTag) -> bool {
    tag_needs_be_tick_at_state(tag, None)
}

/// Variant of [`tag_needs_be_tick`] that also checks current blockstate flags (e.g.
/// `BrewingStand` `has_bottle_*` or stale furnace `lit=true`) when the chunk block state is known.
pub fn tag_needs_be_tick_at_state(tag: &CompoundTag, cur_state: Option<u16>) -> bool {
    let Some(Tag::String(id_s)) = tag.get("id") else {
        return false;
    };
    match id_s.as_str() {
        Some("minecraft:furnace" | "minecraft:blast_furnace" | "minecraft:smoker") => {
            if nbt_short(tag, "lit_time_remaining").unwrap_or(0) > 0
                || nbt_short(tag, "cooking_time_spent").unwrap_or(0) > 0
            {
                return true;
            }
            if let Some(st) = cur_state
                && get_state_property(st, "lit") == Some("true")
            {
                return true;
            }
            let Some(Tag::List(list)) = tag.get("Items") else {
                return false;
            };
            let mut has_input = false;
            let mut has_fuel = false;
            for raw in &list.0 {
                if let Tag::Compound(c) = raw
                    && let Some(Tag::Byte(slot)) = c.get("Slot")
                {
                    if *slot == 0 {
                        has_input = true;
                    } else if *slot == 1 {
                        has_fuel = true;
                    }
                }
            }
            has_input && has_fuel
        }
        Some("minecraft:brewing_stand") => {
            if nbt_short(tag, "BrewTime").unwrap_or(0) > 0 {
                return true;
            }
            let mut has_bottles = [false; 3];
            let mut has_ing = false;
            let mut has_powder = false;
            if let Some(Tag::List(list)) = tag.get("Items") {
                for raw in &list.0 {
                    if let Tag::Compound(c) = raw
                        && let Some(Tag::Byte(slot)) = c.get("Slot")
                    {
                        match *slot {
                            0..=2 => has_bottles[*slot as usize] = true,
                            3 => has_ing = true,
                            4 => has_powder = true,
                            _ => {}
                        }
                    }
                }
            }
            if let Some(st) = cur_state
                && block_name(st) == "minecraft:brewing_stand"
            {
                for (i, present) in has_bottles.into_iter().enumerate() {
                    let prop = match i {
                        0 => "has_bottle_0",
                        1 => "has_bottle_1",
                        _ => "has_bottle_2",
                    };
                    if (get_state_property(st, prop) == Some("true")) != present {
                        return true;
                    }
                }
            }
            let fuel = match tag.get("Fuel") {
                Some(Tag::Byte(b)) => i32::from(*b),
                _ => nbt_int(tag, "Fuel").unwrap_or(0),
            };
            if fuel <= 0 && has_powder {
                return true;
            }
            (has_bottles[0] || has_bottles[1] || has_bottles[2]) && has_ing && fuel > 0
        }
        _ => false,
    }
}

pub fn encode_item_stack_nbt(slot: i8, stack: &ItemStack) -> CompoundTag {
    let mut item_tag = CompoundTag::new();
    item_tag.insert("Slot", Tag::Byte(slot));
    item_tag.insert("id", Tag::String(JavaString::from(stack.id.to_string())));
    item_tag.insert("count", Tag::Int(stack.count()));
    if !stack.components.is_empty() {
        let mut comp = CompoundTag::new();
        for &(cid, ref opt_val) in stack.components.entries() {
            let Some(name) = DATA_COMPONENT_TYPE.name(cid) else {
                continue;
            };
            if let Some(val) = opt_val {
                match val {
                    ComponentValue::Int(v) => {
                        comp.insert(name, Tag::Int(*v));
                    }
                    ComponentValue::Float(v) => {
                        comp.insert(name, Tag::Float(*v));
                    }
                    ComponentValue::Bool(v) => {
                        comp.insert(name, Tag::Byte(i8::from(*v)));
                    }
                    ComponentValue::Enchantments(list) => {
                        let mut ec = CompoundTag::new();
                        for &(eid, lvl) in list {
                            ec.insert(format!("id:{eid}"), Tag::Int(lvl));
                        }
                        comp.insert(name, Tag::Compound(ec));
                    }
                    ComponentValue::PotionContents {
                        potion,
                        custom_color,
                        custom_effects,
                        custom_name,
                    } => {
                        let mut pc = CompoundTag::new();
                        if let Some(pid) = potion
                            && let Some(pn) = lux_data::builtin_registries::POTION.name(*pid)
                        {
                            pc.insert("potion", Tag::String(JavaString::from(pn)));
                        }
                        if let Some(c) = custom_color {
                            pc.insert("custom_color", Tag::Int(*c));
                        }
                        if let Some(cn) = custom_name {
                            pc.insert("custom_name", Tag::String(JavaString::from(cn.as_str())));
                        }
                        if !custom_effects.is_empty() {
                            let mut effs = ListTag::new();
                            for ef in custom_effects {
                                let mut et = CompoundTag::new();
                                et.insert("effect_id", Tag::Int(ef.effect_id));
                                et.insert("amplifier", Tag::Int(ef.amplifier));
                                et.insert("duration", Tag::Int(ef.duration));
                                effs.push_and_unwrap(Tag::Compound(et));
                            }
                            pc.insert("custom_effects", Tag::List(effs));
                        }
                        comp.insert(name, Tag::Compound(pc));
                    }
                    ComponentValue::Trim { material, pattern } => {
                        let mut tc = CompoundTag::new();
                        tc.insert("material", Tag::Int(*material));
                        tc.insert("pattern", Tag::Int(*pattern));
                        comp.insert(name, Tag::Compound(tc));
                    }
                    _ => {}
                }
            }
        }
        if !comp.is_empty() {
            item_tag.insert("components", Tag::Compound(comp));
        }
    }
    item_tag
}

pub fn decode_item_stack_nbt(tag: &CompoundTag) -> Option<(i8, ItemStack)> {
    let slot = match tag.get("Slot") {
        Some(Tag::Byte(b)) => *b,
        _ => 0,
    };
    let id_str = match tag.get("id") {
        Some(Tag::String(s)) => s.as_str()?,
        _ => return None,
    };
    let count = match tag.get("count").or_else(|| tag.get("Count")) {
        Some(Tag::Int(i)) => *i,
        Some(Tag::Byte(b)) => i32::from(*b),
        _ => 1,
    };
    let id = Identifier::parse(id_str).ok()?;
    let mut stack = ItemStack::new(id, count);
    if stack.is_empty() {
        return None;
    }
    if let Some(Tag::Compound(comp)) = tag.get("components") {
        for (name_js, val) in comp.iter() {
            let Some(name) = name_js.as_str() else {
                continue;
            };
            let Some(cid) = DATA_COMPONENT_TYPE.id(name) else {
                continue;
            };
            match val {
                Tag::Int(v) => stack.components.put(cid, Some(ComponentValue::Int(*v))),
                Tag::Float(v) => stack.components.put(cid, Some(ComponentValue::Float(*v))),
                Tag::Byte(b) => stack
                    .components
                    .put(cid, Some(ComponentValue::Bool(*b != 0))),
                Tag::Compound(sub)
                    if name == "minecraft:enchantments"
                        || name == "minecraft:stored_enchantments" =>
                {
                    let mut list = Vec::new();
                    for (k_js, v) in sub.iter() {
                        let Some(k) = k_js.as_str() else {
                            continue;
                        };
                        if let Some(lvl) = match v {
                            Tag::Int(i) => Some(*i),
                            Tag::Short(s) => Some(i32::from(*s)),
                            _ => None,
                        } {
                            let eid = if let Some(rest) = k.strip_prefix("id:") {
                                rest.parse::<i32>().unwrap_or(0)
                            } else if let Some(id) = lux_data::synced_registries::ENCHANTMENT.id(k)
                            {
                                id
                            } else {
                                let norm = if k.contains(':') {
                                    k.to_string()
                                } else {
                                    format!("minecraft:{k}")
                                };
                                lux_data::synced_registries::ENCHANTMENT
                                    .id(&norm)
                                    .unwrap_or(0)
                            };
                            list.push((eid, lvl));
                        }
                    }
                    stack
                        .components
                        .put(cid, Some(ComponentValue::Enchantments(list)));
                }
                Tag::Compound(sub) if name == "minecraft:potion_contents" => {
                    let potion = match sub.get("potion") {
                        Some(Tag::String(s)) => s
                            .as_str()
                            .and_then(|pn| lux_data::builtin_registries::POTION.id(pn)),
                        _ => None,
                    };
                    let custom_color = nbt_int(sub, "custom_color");
                    let custom_name = match sub.get("custom_name") {
                        Some(Tag::String(s)) => s.as_str().map(str::to_string),
                        _ => None,
                    };
                    let mut custom_effects = Vec::new();
                    if let Some(Tag::List(effs)) = sub.get("custom_effects") {
                        for item in &effs.0 {
                            if let Tag::Compound(et) = item {
                                custom_effects.push(CustomEffectWire {
                                    effect_id: nbt_int(et, "effect_id").unwrap_or(0),
                                    amplifier: nbt_int(et, "amplifier").unwrap_or(0),
                                    duration: nbt_int(et, "duration").unwrap_or(0),
                                    ambient: false,
                                    show_particles: true,
                                    show_icon: true,
                                });
                            }
                        }
                    }
                    stack.components.put(
                        cid,
                        Some(ComponentValue::PotionContents {
                            potion,
                            custom_color,
                            custom_effects,
                            custom_name,
                        }),
                    );
                }
                Tag::Compound(sub) if name == "minecraft:trim" => {
                    stack.components.put(
                        cid,
                        Some(ComponentValue::Trim {
                            material: nbt_int(sub, "material").unwrap_or(0),
                            pattern: nbt_int(sub, "pattern").unwrap_or(0),
                        }),
                    );
                }
                _ => {}
            }
        }
    }
    Some((slot, stack))
}

pub fn encode_item_list(items: &[ItemStack]) -> ListTag {
    let mut list = ListTag::new();
    for (idx, stack) in items.iter().enumerate() {
        if !stack.is_empty() {
            list.push_and_unwrap(Tag::Compound(encode_item_stack_nbt(idx as i8, stack)));
        }
    }
    list
}

pub fn decode_item_list(tag_opt: Option<&Tag>, dst: &mut [ItemStack]) {
    let Some(Tag::List(list)) = tag_opt else {
        return;
    };
    for raw in &list.0 {
        if let Tag::Compound(c) = raw
            && let Some((slot, stack)) = decode_item_stack_nbt(c)
        {
            let idx = usize::from(slot.cast_unsigned());
            if idx < dst.len() {
                dst[idx] = stack;
            }
        }
    }
}

fn encode_sign_side(lines: &[String; 4]) -> CompoundTag {
    let mut side = CompoundTag::new();
    let mut list = ListTag::new();
    for line in lines {
        list.push_and_unwrap(Tag::String(JavaString::from(line.as_str())));
    }
    side.insert("messages", Tag::List(list));
    side
}

fn decode_sign_side(tag_opt: Option<&Tag>) -> [String; 4] {
    let mut lines: [String; 4] = Default::default();
    let Some(Tag::Compound(c)) = tag_opt else {
        return lines;
    };
    if let Some(Tag::List(list)) = c.get("messages") {
        for (i, t) in list.0.iter().take(4).enumerate() {
            if let Tag::String(s) = t
                && let Some(text) = s.as_str()
            {
                lines[i] = text.to_string();
            }
        }
    }
    lines
}

fn nbt_int(tag: &CompoundTag, key: &str) -> Option<i32> {
    match tag.get(key) {
        Some(Tag::Int(i)) => Some(*i),
        Some(Tag::Short(s)) => Some(i32::from(*s)),
        _ => None,
    }
}

fn nbt_short(tag: &CompoundTag, key: &str) -> Option<i16> {
    match tag.get(key) {
        Some(Tag::Short(s)) => Some(*s),
        Some(Tag::Int(i)) => Some(*i as i16),
        _ => None,
    }
}

fn analog_from_slots(items: &[ItemStack]) -> i32 {
    if items.is_empty() {
        return 0;
    }
    let mut sum = 0.0f32;
    let mut non_empty = false;
    for stack in items {
        if !stack.is_empty() {
            non_empty = true;
            let cap = max_stack_size(stack).clamp(1, 64) as f32;
            sum += (stack.count() as f32) / cap;
        }
    }
    let avg = sum / (items.len() as f32);
    let base = (avg * 14.0).floor() as i32;
    base + i32::from(non_empty)
}
