//! port: com.mojang.brigadier.suggestion.SuggestionProvider @1.3.11

use std::sync::Arc;

use crate::context::CommandContext;
use crate::exceptions::CommandSyntaxException;
use crate::suggestion::{Suggestions, SuggestionsBuilder};

// deviation: synchronous (Java returns a CompletableFuture).
pub type SuggestionProvider<S> = Arc<
    dyn Fn(&CommandContext<S>, SuggestionsBuilder) -> Result<Suggestions, CommandSyntaxException>
        + Send
        + Sync,
>;
