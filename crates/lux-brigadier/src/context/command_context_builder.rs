//! port: com.mojang.brigadier.context.CommandContextBuilder @1.3.11

use std::sync::Arc;

use indexmap::IndexMap;

use crate::command::Command;
use crate::context::{
    CommandContext, ParsedArgument, ParsedCommandNode, StringRange, SuggestionContext,
};
use crate::redirect_modifier::RedirectModifier;
use crate::tree::CommandNode;

// deviation: no dispatcher back-reference (Java only exposes it through an unused getter).
pub struct CommandContextBuilder<S> {
    arguments: IndexMap<String, ParsedArgument>,
    root_node: Arc<CommandNode<S>>,
    nodes: Vec<ParsedCommandNode<S>>,
    source: S,
    command: Option<Command<S>>,
    child: Option<Arc<CommandContextBuilder<S>>>,
    range: StringRange,
    modifier: Option<RedirectModifier<S>>,
    forks: bool,
}

impl<S> CommandContextBuilder<S> {
    pub fn new(source: S, root_node: Arc<CommandNode<S>>, start: usize) -> Self {
        Self {
            arguments: IndexMap::new(),
            root_node,
            nodes: Vec::new(),
            source,
            command: None,
            child: None,
            range: StringRange::at(start),
            modifier: None,
            forks: false,
        }
    }

    pub fn with_source(&mut self, source: S) -> &mut Self {
        self.source = source;
        self
    }

    pub fn get_source(&self) -> &S {
        &self.source
    }

    pub fn get_root_node(&self) -> &Arc<CommandNode<S>> {
        &self.root_node
    }

    pub fn with_argument(&mut self, name: &str, argument: ParsedArgument) -> &mut Self {
        self.arguments.insert(name.to_owned(), argument);
        self
    }

    pub fn get_arguments(&self) -> &IndexMap<String, ParsedArgument> {
        &self.arguments
    }

    pub fn with_command(&mut self, command: Option<Command<S>>) -> &mut Self {
        self.command = command;
        self
    }

    pub fn get_command(&self) -> Option<&Command<S>> {
        self.command.as_ref()
    }

    pub fn with_node(&mut self, node: Arc<CommandNode<S>>, range: StringRange) -> &mut Self {
        self.range = StringRange::encompassing(&self.range, &range);
        self.modifier = node.get_redirect_modifier().cloned();
        self.forks = node.is_fork();
        self.nodes.push(ParsedCommandNode::new(node, range));
        self
    }

    pub fn with_child(&mut self, child: CommandContextBuilder<S>) -> &mut Self {
        self.child = Some(Arc::new(child));
        self
    }

    pub fn get_child(&self) -> Option<&CommandContextBuilder<S>> {
        self.child.as_deref()
    }

    pub fn get_last_child(&self) -> &CommandContextBuilder<S> {
        let mut result = self;
        while let Some(child) = result.get_child() {
            result = child;
        }
        result
    }

    pub fn get_nodes(&self) -> &[ParsedCommandNode<S>] {
        &self.nodes
    }

    pub fn get_range(&self) -> StringRange {
        self.range
    }

    // port: com.mojang.brigadier.context.CommandContextBuilder#findSuggestionContext h=bc4138f3
    /// Panics (Java's `IllegalStateException`) when `cursor` precedes the range.
    pub fn find_suggestion_context(&self, cursor: usize) -> SuggestionContext<'_, S> {
        assert!(
            self.range.get_start() <= cursor,
            "Can't find node before cursor"
        );
        if self.range.get_end() < cursor {
            if let Some(child) = &self.child {
                return child.find_suggestion_context(cursor);
            }
            return match self.nodes.last() {
                Some(last) => {
                    self.suggestion_context(last.get_node(), last.get_range().get_end() + 1)
                }
                None => self.suggestion_context(&self.root_node, self.range.get_start()),
            };
        }
        let mut prev = &self.root_node;
        for node in &self.nodes {
            let node_range = node.get_range();
            if node_range.get_start() <= cursor && cursor <= node_range.get_end() {
                return self.suggestion_context(prev, node_range.get_start());
            }
            prev = node.get_node();
        }
        self.suggestion_context(prev, self.range.get_start())
    }

    fn suggestion_context(
        &self,
        parent: &Arc<CommandNode<S>>,
        start_pos: usize,
    ) -> SuggestionContext<'_, S> {
        SuggestionContext {
            context: self,
            parent: Arc::clone(parent),
            start_pos,
        }
    }
}

impl<S: Clone> CommandContextBuilder<S> {
    /// `copy()`: everything but the redirect modifier; the child is shared.
    pub fn copy(&self) -> Self {
        Self {
            arguments: self.arguments.clone(),
            root_node: Arc::clone(&self.root_node),
            nodes: self.nodes.clone(),
            source: self.source.clone(),
            command: self.command.clone(),
            child: self.child.clone(),
            range: self.range,
            modifier: None,
            forks: self.forks,
        }
    }

    pub fn build(&self, input: &str) -> CommandContext<S> {
        CommandContext::new(
            self.source.clone(),
            input.to_owned(),
            self.arguments.clone(),
            self.command.clone(),
            Arc::clone(&self.root_node),
            self.nodes.clone(),
            self.range,
            self.child.as_ref().map(|c| c.build(input)),
            self.modifier.clone(),
            self.forks,
        )
    }
}
