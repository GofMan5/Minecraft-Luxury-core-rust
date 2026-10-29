//! port: com.mojang.brigadier.tree.CommandNode @1.3.11

use std::cmp::Ordering;
use std::fmt;
use std::sync::{Arc, PoisonError, RwLock};

use indexmap::IndexMap;
use lux_jcompat::JavaHashSet;

use crate::ImmutableStringReader;
use crate::StringReader;
use crate::ambiguity_consumer::AmbiguityConsumer;
use crate::arguments::{ArgumentParseError, ErasedArgumentType};
use crate::builder::{LiteralArgumentBuilder, RequiredArgumentBuilder};
use crate::command::Command;
use crate::context::{CommandContext, CommandContextBuilder};
use crate::exceptions::CommandSyntaxException;
use crate::redirect_modifier::RedirectModifier;
use crate::string_reader::substring;
use crate::suggestion::{SuggestionProvider, Suggestions, SuggestionsBuilder};

/// `Predicate<S>` of `requires(...)`; nodes and builders hold `None` for Java's `s -> true`.
pub type Requirement<S> = Arc<dyn Fn(&S) -> bool + Send + Sync>;

/// The three Java subclasses (`RootCommandNode`, `LiteralCommandNode`, `ArgumentCommandNode`).
pub(crate) enum NodeKind<S> {
    Root,
    Literal {
        literal: String,
        literal_lower: String,
    },
    Argument {
        name: String,
        type_: Arc<dyn ErasedArgumentType<S>>,
        custom_suggestions: Option<SuggestionProvider<S>>,
    },
}

struct Inner<S> {
    children: IndexMap<String, Arc<CommandNode<S>>>,
    literals: IndexMap<String, Arc<CommandNode<S>>>,
    arguments: IndexMap<String, Arc<CommandNode<S>>>,
    command: Option<Command<S>>,
}

/// A node of the command tree. Children are added through `&self` (nodes live behind `Arc` and
/// `addChild` mutates shared nodes, as in Java), so the mutable part sits behind a lock.
// deviation: equality is identity (`Arc::ptr_eq`); Java's structural equals/hashCode is only
// observable through map keys, which are unique per parent anyway.
pub struct CommandNode<S> {
    pub(crate) kind: NodeKind<S>,
    inner: RwLock<Inner<S>>,
    requirement: Option<Requirement<S>>,
    redirect: Option<Arc<CommandNode<S>>>,
    modifier: Option<RedirectModifier<S>>,
    forks: bool,
}

/// `createBuilder()` result (Java's `ArgumentBuilder<S, ?>`).
pub enum NodeBuilder<S> {
    Literal(LiteralArgumentBuilder<S>),
    Argument(RequiredArgumentBuilder<S>),
}

impl<S> CommandNode<S> {
    pub(crate) fn with_kind(
        kind: NodeKind<S>,
        command: Option<Command<S>>,
        requirement: Option<Requirement<S>>,
        redirect: Option<Arc<CommandNode<S>>>,
        modifier: Option<RedirectModifier<S>>,
        forks: bool,
    ) -> Self {
        Self {
            kind,
            inner: RwLock::new(Inner {
                children: IndexMap::new(),
                literals: IndexMap::new(),
                arguments: IndexMap::new(),
                command,
            }),
            requirement,
            redirect,
            modifier,
            forks,
        }
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Inner<S>> {
        self.inner.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Inner<S>> {
        self.inner.write().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn get_command(&self) -> Option<Command<S>> {
        self.read().command.clone()
    }

    /// Snapshot of the children in insertion order.
    pub fn get_children(&self) -> Vec<Arc<CommandNode<S>>> {
        self.read().children.values().cloned().collect()
    }

    pub fn has_children(&self) -> bool {
        !self.read().children.is_empty()
    }

    pub fn get_child(&self, name: &str) -> Option<Arc<CommandNode<S>>> {
        self.read().children.get(name).cloned()
    }

    pub fn get_redirect(&self) -> Option<&Arc<CommandNode<S>>> {
        self.redirect.as_ref()
    }

    pub fn get_redirect_modifier(&self) -> Option<&RedirectModifier<S>> {
        self.modifier.as_ref()
    }

    pub fn get_requirement(&self) -> Option<&Requirement<S>> {
        self.requirement.as_ref()
    }

    pub fn can_use(&self, source: &S) -> bool {
        self.requirement.as_ref().is_none_or(|r| r(source))
    }

    pub fn is_fork(&self) -> bool {
        self.forks
    }

    pub fn is_root(&self) -> bool {
        matches!(self.kind, NodeKind::Root)
    }

    pub fn is_literal(&self) -> bool {
        matches!(self.kind, NodeKind::Literal { .. })
    }

    // port: com.mojang.brigadier.tree.CommandNode#addChild h=1d110a78
    /// Panics (Java's `UnsupportedOperationException`) when `node` is a root.
    pub fn add_child(&self, node: Arc<CommandNode<S>>) {
        assert!(
            !node.is_root(),
            "Cannot add a RootCommandNode as a child to any other CommandNode"
        );
        let name = node.get_name().to_owned();
        let existing = self.get_child(&name);
        match existing {
            Some(child) => {
                if let Some(command) = node.get_command() {
                    child.write().command = Some(command);
                }
                for grandchild in node.get_children() {
                    child.add_child(grandchild);
                }
            }
            None => {
                let mut inner = self.write();
                if node.is_literal() {
                    inner.literals.insert(name.clone(), Arc::clone(&node));
                } else if !node.is_root() {
                    inner.arguments.insert(name.clone(), Arc::clone(&node));
                }
                inner.children.insert(name, node);
            }
        }
    }

    // port: com.mojang.brigadier.tree.CommandNode#findAmbiguities h=3329eb5b
    pub fn find_ambiguities<F: AmbiguityConsumer<S> + ?Sized>(self: &Arc<Self>, consumer: &mut F) {
        let children = self.get_children();
        for child in &children {
            for sibling in &children {
                if Arc::ptr_eq(child, sibling) {
                    continue;
                }
                let mut matches = JavaHashSet::new();
                for input in child.get_examples() {
                    if sibling.is_valid_input(&input) {
                        matches.insert(input);
                    }
                }
                if !matches.is_empty() {
                    consumer(self, child, sibling, &matches);
                }
            }
            child.find_ambiguities(consumer);
        }
    }

    // port: com.mojang.brigadier.tree.CommandNode#getRelevantNodes h=ec3f0c3f
    pub fn get_relevant_nodes(&self, input: &mut StringReader) -> Vec<Arc<CommandNode<S>>> {
        let inner = self.read();
        if inner.literals.is_empty() {
            return inner.arguments.values().cloned().collect();
        }
        let cursor = input.get_cursor();
        while input.can_read() && input.peek() != ' ' {
            input.skip();
        }
        let text = substring(input.get_string(), cursor, input.get_cursor());
        input.set_cursor(cursor);
        match inner.literals.get(&text) {
            Some(literal) => vec![Arc::clone(literal)],
            None => inner.arguments.values().cloned().collect(),
        }
    }

    // port: com.mojang.brigadier.tree.CommandNode#compareTo h=a2113412
    pub fn compare_to(&self, o: &CommandNode<S>) -> Ordering {
        if self.is_literal() == o.is_literal() {
            lux_jcompat::string::compare_to(self.get_sorted_key(), o.get_sorted_key())
        } else if o.is_literal() {
            Ordering::Greater
        } else {
            Ordering::Less
        }
    }

    pub fn get_name(&self) -> &str {
        match &self.kind {
            NodeKind::Root => "",
            NodeKind::Literal { literal, .. } => literal,
            NodeKind::Argument { name, .. } => name,
        }
    }

    fn get_sorted_key(&self) -> &str {
        self.get_name()
    }

    pub fn get_usage_text(&self) -> String {
        match &self.kind {
            NodeKind::Root => String::new(),
            NodeKind::Literal { literal, .. } => literal.clone(),
            NodeKind::Argument { name, .. } => format!("<{name}>"),
        }
    }

    pub fn get_examples(&self) -> Vec<String> {
        match &self.kind {
            NodeKind::Root => Vec::new(),
            NodeKind::Literal { literal, .. } => vec![literal.clone()],
            NodeKind::Argument { type_, .. } => type_.get_examples(),
        }
    }

    pub fn is_valid_input(&self, input: &str) -> bool {
        match &self.kind {
            NodeKind::Root => false,
            NodeKind::Literal { literal, .. } => {
                Self::parse_literal(literal, &mut StringReader::new(input)).is_some()
            }
            NodeKind::Argument { type_, .. } => {
                Self::argument_is_valid_input(type_.as_ref(), input)
            }
        }
    }

    pub fn parse(
        self: &Arc<Self>,
        reader: &mut StringReader,
        context_builder: &mut CommandContextBuilder<S>,
    ) -> Result<(), ArgumentParseError> {
        match &self.kind {
            NodeKind::Root => Ok(()),
            NodeKind::Literal { literal, .. } => {
                Ok(self.parse_literal_node(literal, reader, context_builder)?)
            }
            NodeKind::Argument { name, type_, .. } => {
                self.parse_argument_node(name, type_.as_ref(), reader, context_builder)
            }
        }
    }

    // deviation: synchronous (Java returns a CompletableFuture).
    pub fn list_suggestions(
        &self,
        context: &CommandContext<S>,
        builder: SuggestionsBuilder,
    ) -> Result<Suggestions, CommandSyntaxException> {
        match &self.kind {
            NodeKind::Root => Ok(Suggestions::empty()),
            NodeKind::Literal {
                literal,
                literal_lower,
            } => Ok(Self::literal_suggestions(literal, literal_lower, builder)),
            NodeKind::Argument {
                type_,
                custom_suggestions,
                ..
            } => match custom_suggestions {
                Some(provider) => provider(context, builder),
                None => type_.list_suggestions(context, builder),
            },
        }
    }

    /// Literal text of a literal node.
    pub fn get_literal(&self) -> Option<&str> {
        match &self.kind {
            NodeKind::Literal { literal, .. } => Some(literal),
            _ => None,
        }
    }

    /// Type of an argument node.
    pub fn get_type(&self) -> Option<&Arc<dyn ErasedArgumentType<S>>> {
        match &self.kind {
            NodeKind::Argument { type_, .. } => Some(type_),
            _ => None,
        }
    }

    pub fn get_custom_suggestions(&self) -> Option<&SuggestionProvider<S>> {
        match &self.kind {
            NodeKind::Argument {
                custom_suggestions, ..
            } => custom_suggestions.as_ref(),
            _ => None,
        }
    }

    /// Panics (Java's `IllegalStateException`) on the root.
    pub fn create_builder(&self) -> NodeBuilder<S> {
        match &self.kind {
            NodeKind::Root => panic!("Cannot convert root into a builder"),
            NodeKind::Literal { .. } => NodeBuilder::Literal(self.create_literal_builder()),
            NodeKind::Argument { .. } => NodeBuilder::Argument(self.create_argument_builder()),
        }
    }
}

impl<S> fmt::Display for CommandNode<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            NodeKind::Root => f.write_str("<root>"),
            NodeKind::Literal { literal, .. } => write!(f, "<literal {literal}>"),
            NodeKind::Argument { name, type_, .. } => write!(f, "<argument {name}:{type_}>"),
        }
    }
}

impl<S> fmt::Debug for CommandNode<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
