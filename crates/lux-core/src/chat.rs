//! Chat components (`net.minecraft.network.chat`): the component tree, `Style` and its
//! JSON/NBT wire form.

mod component;
mod serial;
mod style;
mod uri;

pub use component::{Component, ComponentContents, DataSource, ObjectInfo, TranslationArg};
pub use serial::{from_json, from_nbt, style_from_nbt, style_to_nbt, to_json, to_nbt};
pub use style::{ClickEvent, HoverEvent, Style, TextColor};
