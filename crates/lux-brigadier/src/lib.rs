//! Port of Mojang's Brigadier 1.3.11 (MIT): command tree, parsing, dispatch, usage and
//! suggestions. Packet serialization of argument types lives elsewhere.

pub mod ambiguity_consumer;
pub mod arguments;
pub mod builder;
pub mod command;
pub mod command_dispatcher;
pub mod context;
pub mod exceptions;
pub mod immutable_string_reader;
pub mod java_number;
pub mod java_string;
pub mod literal_message;
pub mod message;
pub mod parse_results;
pub mod redirect_modifier;
pub mod result_consumer;
pub mod single_redirect_modifier;
pub mod string_reader;
pub mod suggestion;
pub mod tree;

pub use ambiguity_consumer::AmbiguityConsumer;
pub use builder::{
    ArgumentBuilder, LiteralArgumentBuilder, RequiredArgumentBuilder, argument, literal,
};
pub use command::{Command, SINGLE_SUCCESS};
pub use command_dispatcher::CommandDispatcher;
pub use context::CommandContext;
pub use exceptions::CommandSyntaxException;
pub use immutable_string_reader::ImmutableStringReader;
pub use literal_message::LiteralMessage;
pub use message::{Message, MessageRef};
pub use parse_results::ParseResults;
pub use redirect_modifier::RedirectModifier;
pub use result_consumer::ResultConsumer;
pub use single_redirect_modifier::SingleRedirectModifier;
pub use string_reader::StringReader;
pub use tree::CommandNode;
