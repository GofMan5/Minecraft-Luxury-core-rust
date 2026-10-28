//! `com.mojang.brigadier.tree`: one [`CommandNode`] type, the subclass behaviour lives in the
//! per-kind modules.

mod argument_command_node;
mod command_node;
mod literal_command_node;
mod root_command_node;

pub use command_node::{CommandNode, NodeBuilder, Requirement};
