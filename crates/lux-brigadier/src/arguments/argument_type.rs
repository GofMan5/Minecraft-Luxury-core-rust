//! port: com.mojang.brigadier.arguments.ArgumentType @1.3.11

use std::any::Any;
use std::fmt;
use std::sync::Arc;

use crate::StringReader;
use crate::context::CommandContext;
use crate::exceptions::CommandSyntaxException;
use crate::suggestion::{Suggestions, SuggestionsBuilder};

/// What an argument's `parse` can throw.
#[derive(Clone, Debug)]
pub enum ArgumentParseError {
    /// `CommandSyntaxException`.
    Syntax(CommandSyntaxException),
    /// Any `RuntimeException`, carrying its `getMessage()`. `CommandDispatcher.parse` reports it
    /// as `dispatcherParseException`; everywhere else it propagates, as in Java (a panic).
    /// A Java `getMessage()` of `null` prints as `"null"`, so pass `"null"` for that case.
    Runtime(String),
}

impl From<CommandSyntaxException> for ArgumentParseError {
    fn from(e: CommandSyntaxException) -> Self {
        Self::Syntax(e)
    }
}

/// `ArgumentType<T>`; `Display` is Java's `toString()`.
pub trait ArgumentType: Any + Send + Sync + fmt::Display {
    type Output: Any + Send + Sync;

    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError>;

    fn parse_with_source<S>(
        &self,
        reader: &mut StringReader,
        _source: &S,
    ) -> Result<Self::Output, ArgumentParseError> {
        self.parse(reader)
    }

    // deviation: synchronous (Java returns a CompletableFuture).
    fn list_suggestions<S>(
        &self,
        _context: &CommandContext<S>,
        _builder: SuggestionsBuilder,
    ) -> Result<Suggestions, CommandSyntaxException> {
        Ok(Suggestions::empty())
    }

    fn get_examples(&self) -> Vec<String> {
        Vec::new()
    }
}

/// Object-safe view of an [`ArgumentType`] for a fixed source type; every `ArgumentType` is one.
/// Recover the concrete type with `as_any().downcast_ref::<IntegerArgumentType>()`.
pub trait ErasedArgumentType<S>: Send + Sync + fmt::Display {
    #[allow(clippy::type_complexity)]
    fn parse_erased(
        &self,
        reader: &mut StringReader,
        source: &S,
    ) -> Result<(Arc<dyn Any + Send + Sync>, &'static str), ArgumentParseError>;

    /// `parse(reader)` without a source (`ArgumentCommandNode#isValidInput`).
    fn parse_no_source(&self, reader: &mut StringReader) -> Result<(), ArgumentParseError>;

    fn list_suggestions(
        &self,
        context: &CommandContext<S>,
        builder: SuggestionsBuilder,
    ) -> Result<Suggestions, CommandSyntaxException>;

    fn get_examples(&self) -> Vec<String>;

    fn as_any(&self) -> &dyn Any;
}

impl<S, T: ArgumentType> ErasedArgumentType<S> for T {
    fn parse_erased(
        &self,
        reader: &mut StringReader,
        source: &S,
    ) -> Result<(Arc<dyn Any + Send + Sync>, &'static str), ArgumentParseError> {
        let value = self.parse_with_source(reader, source)?;
        Ok((Arc::new(value), std::any::type_name::<T::Output>()))
    }

    fn parse_no_source(&self, reader: &mut StringReader) -> Result<(), ArgumentParseError> {
        self.parse(reader).map(drop)
    }

    fn list_suggestions(
        &self,
        context: &CommandContext<S>,
        builder: SuggestionsBuilder,
    ) -> Result<Suggestions, CommandSyntaxException> {
        ArgumentType::list_suggestions(self, context, builder)
    }

    fn get_examples(&self) -> Vec<String> {
        ArgumentType::get_examples(self)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
