//! port: com.mojang.brigadier.context.ParsedCommandNode @1.3.11

use std::fmt;
use std::sync::Arc;

use crate::context::StringRange;
use crate::tree::CommandNode;

pub struct ParsedCommandNode<S> {
    node: Arc<CommandNode<S>>,
    range: StringRange,
}

impl<S> Clone for ParsedCommandNode<S> {
    fn clone(&self) -> Self {
        Self {
            node: Arc::clone(&self.node),
            range: self.range,
        }
    }
}

impl<S> ParsedCommandNode<S> {
    pub fn new(node: Arc<CommandNode<S>>, range: StringRange) -> Self {
        Self { node, range }
    }

    pub fn get_node(&self) -> &Arc<CommandNode<S>> {
        &self.node
    }

    pub fn get_range(&self) -> StringRange {
        self.range
    }
}

impl<S> fmt::Display for ParsedCommandNode<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.node, self.range)
    }
}
