//! port: com.mojang.brigadier.builder.LiteralArgumentBuilder @1.3.11

use std::sync::Arc;

use crate::builder::{ArgumentBuilder, BuilderBase};
use crate::tree::CommandNode;

pub struct LiteralArgumentBuilder<S> {
    base: BuilderBase<S>,
    literal: String,
}

/// `LiteralArgumentBuilder.literal(name)`.
pub fn literal<S>(name: &str) -> LiteralArgumentBuilder<S> {
    LiteralArgumentBuilder {
        base: BuilderBase::default(),
        literal: name.to_owned(),
    }
}

impl<S> LiteralArgumentBuilder<S> {
    pub fn get_literal(&self) -> &str {
        &self.literal
    }
}

impl<S> ArgumentBuilder<S> for LiteralArgumentBuilder<S> {
    fn base(&self) -> &BuilderBase<S> {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BuilderBase<S> {
        &mut self.base
    }

    fn build(self) -> Arc<CommandNode<S>> {
        let literal = self.literal;
        self.base
            .finish(|command, requirement, redirect, modifier, forks| {
                CommandNode::new_literal(&literal, command, requirement, redirect, modifier, forks)
            })
    }
}
