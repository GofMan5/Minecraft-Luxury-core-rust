//! port: com.mojang.brigadier.context.SuggestionContext @1.3.11

use std::sync::Arc;

use crate::context::CommandContextBuilder;
use crate::tree::CommandNode;

pub struct SuggestionContext<'a, S> {
    pub context: &'a CommandContextBuilder<S>,
    pub parent: Arc<CommandNode<S>>,
    pub start_pos: usize,
}
