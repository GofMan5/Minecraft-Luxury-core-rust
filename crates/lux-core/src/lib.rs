//! Core value types shared by every layer: identifiers, positions, `Vec3`/`AABB`, chat,
//! item stacks and paletted chunk storage.
//!
//! Contract: docs/ARCHITECTURE.md §3, §10.3, §10.4.

pub use lux_codec;

pub mod chat;
pub mod chunk;
pub mod game_profile;
pub mod game_type;
pub mod identifier;
pub mod item;
pub mod phys;
pub mod pos;
pub mod uuid_util;
mod varint;

pub use chunk::{BitStorage, IdMap, PalettedContainer, Strategy};
pub use game_profile::{GameProfile, Property, PropertyMap};
pub use game_type::GameType;
pub use identifier::{Identifier, IdentifierError};
pub use item::ItemStack;
pub use phys::{AABB, Vec3};
pub use pos::{Axis, BlockPos, ChunkPos, Direction, SectionPos, Vec3i};
