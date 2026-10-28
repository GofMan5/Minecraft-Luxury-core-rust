//! port: com.mojang.brigadier.ParseResults @1.3.11

use std::sync::Arc;

use crate::StringReader;
use crate::context::CommandContextBuilder;
use crate::exceptions::CommandSyntaxException;
use crate::tree::CommandNode;

pub type NodeErrors<S> = Vec<(Arc<CommandNode<S>>, CommandSyntaxException)>;

/// Exceptions keep the insertion order of Java's `LinkedHashMap<CommandNode, CSE>` (nodes are
/// unique per parse level, so a list of pairs is the same map).
pub struct ParseResults<S> {
    context: CommandContextBuilder<S>,
    reader: StringReader,
    exceptions: NodeErrors<S>,
}

impl<S> ParseResults<S> {
    pub fn new(
        context: CommandContextBuilder<S>,
        reader: StringReader,
        exceptions: NodeErrors<S>,
    ) -> Self {
        Self {
            context,
            reader,
            exceptions,
        }
    }

    pub fn get_context(&self) -> &CommandContextBuilder<S> {
        &self.context
    }

    pub fn get_reader(&self) -> &StringReader {
        &self.reader
    }

    pub fn get_exceptions(&self) -> &[(Arc<CommandNode<S>>, CommandSyntaxException)] {
        &self.exceptions
    }

    pub(crate) fn into_parts(self) -> (CommandContextBuilder<S>, StringReader, NodeErrors<S>) {
        (self.context, self.reader, self.exceptions)
    }
}
