//! port: com.mojang.brigadier.builder.RequiredArgumentBuilder @1.3.11

use std::sync::Arc;

use crate::arguments::{ArgumentType, ErasedArgumentType};
use crate::builder::{ArgumentBuilder, BuilderBase};
use crate::context::CommandContext;
use crate::exceptions::CommandSyntaxException;
use crate::suggestion::{SuggestionProvider, Suggestions, SuggestionsBuilder};
use crate::tree::CommandNode;

/// The argument's value type is erased here (Java's `T` parameter); read values back with the
/// typed getters (`get_integer`, ...) or `CommandContext::get_argument::<T>`.
pub struct RequiredArgumentBuilder<S> {
    base: BuilderBase<S>,
    name: String,
    type_: Arc<dyn ErasedArgumentType<S>>,
    suggestions_provider: Option<SuggestionProvider<S>>,
}

/// `RequiredArgumentBuilder.argument(name, type)`.
pub fn argument<S, T: ArgumentType>(name: &str, type_: T) -> RequiredArgumentBuilder<S> {
    RequiredArgumentBuilder::from_erased(name, Arc::new(type_))
}

impl<S> RequiredArgumentBuilder<S> {
    pub fn from_erased(name: &str, type_: Arc<dyn ErasedArgumentType<S>>) -> Self {
        Self {
            base: BuilderBase::default(),
            name: name.to_owned(),
            type_,
            suggestions_provider: None,
        }
    }

    pub fn suggests(
        self,
        provider: impl Fn(
            &CommandContext<S>,
            SuggestionsBuilder,
        ) -> Result<Suggestions, CommandSyntaxException>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.suggests_provider(Some(Arc::new(provider)))
    }

    pub fn suggests_provider(mut self, provider: Option<SuggestionProvider<S>>) -> Self {
        self.suggestions_provider = provider;
        self
    }

    pub fn get_suggestions_provider(&self) -> Option<&SuggestionProvider<S>> {
        self.suggestions_provider.as_ref()
    }

    pub fn get_type(&self) -> &Arc<dyn ErasedArgumentType<S>> {
        &self.type_
    }

    pub fn get_name(&self) -> &str {
        &self.name
    }
}

impl<S> ArgumentBuilder<S> for RequiredArgumentBuilder<S> {
    fn base(&self) -> &BuilderBase<S> {
        &self.base
    }

    fn base_mut(&mut self) -> &mut BuilderBase<S> {
        &mut self.base
    }

    fn build(self) -> Arc<CommandNode<S>> {
        let (name, type_, suggestions) = (self.name, self.type_, self.suggestions_provider);
        self.base
            .finish(|command, requirement, redirect, modifier, forks| {
                CommandNode::new_argument(
                    &name,
                    type_,
                    command,
                    requirement,
                    redirect,
                    modifier,
                    forks,
                    suggestions,
                )
            })
    }
}
