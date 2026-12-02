//! Vanilla NBT (`net.minecraft.nbt`): the tag tree, network (nameless) and file (named, gzip)
//! IO, `NbtAccounter` quota/depth limits and Java modified UTF-8.
//!
//! Contract: docs/ARCHITECTURE.md §10.4, docs/protocol/00-primitives.md §14.

mod accounter;
mod compound;
mod error;
pub mod io;
mod list;
pub mod mutf8;
mod tag;

pub use accounter::NbtAccounter;
pub use compound::CompoundTag;
pub use error::NbtError;
pub use io::{read_network, write_network, write_network_compound};
pub use list::ListTag;
pub use tag::Tag;
