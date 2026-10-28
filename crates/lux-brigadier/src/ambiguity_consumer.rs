//! port: com.mojang.brigadier.AmbiguityConsumer @1.3.11

use std::sync::Arc;

use lux_jcompat::JavaHashSet;

use crate::tree::CommandNode;

/// `ambiguous(parent, child, sibling, inputs)`.
pub trait AmbiguityConsumer<S>:
    FnMut(&Arc<CommandNode<S>>, &Arc<CommandNode<S>>, &Arc<CommandNode<S>>, &JavaHashSet<String>)
{
}

impl<S, F> AmbiguityConsumer<S> for F where
    F: FnMut(
        &Arc<CommandNode<S>>,
        &Arc<CommandNode<S>>,
        &Arc<CommandNode<S>>,
        &JavaHashSet<String>,
    )
{
}
