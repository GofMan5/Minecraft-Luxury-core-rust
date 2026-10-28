//! port: com.mojang.brigadier.tree.RootCommandNode @1.3.11

use crate::tree::command_node::{CommandNode, NodeKind};

// deviation: the root's redirect modifier is `None` (Java: `s -> singleton(s.getSource())`),
// which `ContextChain#runModifier` treats identically.
impl<S> CommandNode<S> {
    pub fn new_root() -> Self {
        Self::with_kind(NodeKind::Root, None, None, None, None, false)
    }
}
