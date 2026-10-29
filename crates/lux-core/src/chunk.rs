//! Paletted block/biome storage for chunk sections.

pub mod bit_storage;
pub mod palette;
pub mod paletted_container;

pub use bit_storage::{BitStorage, SimpleBitStorage, ZeroBitStorage};
pub use palette::{IdMap, Palette};
pub use paletted_container::{Configuration, PaletteKind, PalettedContainer, Strategy};
