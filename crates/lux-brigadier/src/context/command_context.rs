//! port: com.mojang.brigadier.context.CommandContext @1.3.11

use std::any::Any;
use std::sync::Arc;

use indexmap::IndexMap;

use crate::command::Command;
use crate::context::{ParsedArgument, ParsedCommandNode, StringRange};
use crate::redirect_modifier::RedirectModifier;
use crate::tree::CommandNode;

struct Data<S> {
    input: String,
    arguments: IndexMap<String, ParsedArgument>,
    command: Option<Command<S>>,
    root_node: Arc<CommandNode<S>>,
    nodes: Vec<ParsedCommandNode<S>>,
    range: StringRange,
    child: Option<CommandContext<S>>,
    modifier: Option<RedirectModifier<S>>,
    forks: bool,
}

/// Everything but the source is shared, so [`CommandContext::copy_for`] is cheap.
// deviation: no equals/hashCode (nothing compares contexts).
pub struct CommandContext<S> {
    source: S,
    data: Arc<Data<S>>,
}

impl<S: Clone> Clone for CommandContext<S> {
    fn clone(&self) -> Self {
        Self {
            source: self.source.clone(),
            data: Arc::clone(&self.data),
        }
    }
}

impl<S> CommandContext<S> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        source: S,
        input: String,
        arguments: IndexMap<String, ParsedArgument>,
        command: Option<Command<S>>,
        root_node: Arc<CommandNode<S>>,
        nodes: Vec<ParsedCommandNode<S>>,
        range: StringRange,
        child: Option<CommandContext<S>>,
        modifier: Option<RedirectModifier<S>>,
        forks: bool,
    ) -> Self {
        Self {
            source,
            data: Arc::new(Data {
                input,
                arguments,
                command,
                root_node,
                nodes,
                range,
                child,
                modifier,
                forks,
            }),
        }
    }

    /// Same context bound to another source.
    pub fn copy_for(&self, source: S) -> Self {
        Self {
            source,
            data: Arc::clone(&self.data),
        }
    }

    pub fn get_child(&self) -> Option<&CommandContext<S>> {
        self.data.child.as_ref()
    }

    pub fn get_last_child(&self) -> &CommandContext<S> {
        let mut result = self;
        while let Some(child) = result.get_child() {
            result = child;
        }
        result
    }

    pub fn get_command(&self) -> Option<&Command<S>> {
        self.data.command.as_ref()
    }

    pub fn get_source(&self) -> &S {
        &self.source
    }

    /// `getArgument(name, clazz)`; panics like Java's `IllegalArgumentException`.
    pub fn get_argument<T: Any>(&self, name: &str) -> &T {
        self.try_get_argument(name)
            .unwrap_or_else(|message| panic!("{message}"))
    }

    /// [`Self::get_argument`] with the exception message as the error.
    // deviation: the type-mismatch message names Rust types instead of Java classes.
    pub fn try_get_argument<T: Any>(&self, name: &str) -> Result<&T, String> {
        let argument = self
            .data
            .arguments
            .get(name)
            .ok_or_else(|| format!("No such argument '{name}' exists on this command"))?;
        argument.get_result::<T>().ok_or_else(|| {
            format!(
                "Argument '{name}' is defined as {}, not {}",
                argument.result_type_name(),
                std::any::type_name::<T>()
            )
        })
    }

    pub fn get_arguments(&self) -> &IndexMap<String, ParsedArgument> {
        &self.data.arguments
    }

    pub fn get_redirect_modifier(&self) -> Option<&RedirectModifier<S>> {
        self.data.modifier.as_ref()
    }

    pub fn get_range(&self) -> StringRange {
        self.data.range
    }

    pub fn get_input(&self) -> &str {
        &self.data.input
    }

    pub fn get_root_node(&self) -> &Arc<CommandNode<S>> {
        &self.data.root_node
    }

    pub fn get_nodes(&self) -> &[ParsedCommandNode<S>] {
        &self.data.nodes
    }

    pub fn has_nodes(&self) -> bool {
        !self.data.nodes.is_empty()
    }

    pub fn is_forked(&self) -> bool {
        self.data.forks
    }
}
