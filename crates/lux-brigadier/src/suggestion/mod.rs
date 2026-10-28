//! port: com.mojang.brigadier.suggestion

#[allow(clippy::module_inception, reason = "one module per Java class")]
pub mod suggestion;
pub mod suggestion_provider;
pub mod suggestions;
pub mod suggestions_builder;

pub use suggestion::Suggestion;
pub use suggestion_provider::SuggestionProvider;
pub use suggestions::Suggestions;
pub use suggestions_builder::SuggestionsBuilder;
