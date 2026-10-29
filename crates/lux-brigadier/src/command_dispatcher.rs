//! port: com.mojang.brigadier.CommandDispatcher @1.3.11

use std::sync::Arc;

use crate::ambiguity_consumer::AmbiguityConsumer;
use crate::arguments::ArgumentParseError;
use crate::builder::{ArgumentBuilder, LiteralArgumentBuilder};
use crate::context::{CommandContextBuilder, ContextChain};
use crate::exceptions::{CommandSyntaxException, built_in_exceptions};
use crate::java_string::to_lower_root;
use crate::parse_results::{NodeErrors, ParseResults};
use crate::result_consumer::ResultConsumer;
use crate::string_reader::substring;
use crate::suggestion::{Suggestions, SuggestionsBuilder};
use crate::tree::CommandNode;
use crate::{ImmutableStringReader, StringReader};

pub const ARGUMENT_SEPARATOR: &str = " ";
pub const ARGUMENT_SEPARATOR_CHAR: char = ' ';
const USAGE_OPTIONAL_OPEN: &str = "[";
const USAGE_OPTIONAL_CLOSE: &str = "]";
const USAGE_REQUIRED_OPEN: &str = "(";
const USAGE_REQUIRED_CLOSE: &str = ")";
const USAGE_OR: &str = "|";

pub struct CommandDispatcher<S> {
    root: Arc<CommandNode<S>>,
    consumer: ResultConsumer<S>,
}

impl<S: Clone + 'static> Default for CommandDispatcher<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S: Clone + 'static> CommandDispatcher<S> {
    pub fn new() -> Self {
        Self::with_root(Arc::new(CommandNode::new_root()))
    }

    /// Panics if `root` is not a root node.
    pub fn with_root(root: Arc<CommandNode<S>>) -> Self {
        assert!(root.is_root(), "dispatcher root must be a root node");
        Self {
            root,
            consumer: Arc::new(|_, _, _| {}),
        }
    }

    // port: com.mojang.brigadier.CommandDispatcher#register h=33895b2a
    pub fn register(&self, command: LiteralArgumentBuilder<S>) -> Arc<CommandNode<S>> {
        let build = command.build();
        self.root.add_child(Arc::clone(&build));
        build
    }

    pub fn set_consumer(&mut self, consumer: ResultConsumer<S>) {
        self.consumer = consumer;
    }

    pub fn execute(&self, input: &str, source: S) -> Result<i32, CommandSyntaxException> {
        self.execute_reader(StringReader::new(input), source)
    }

    pub fn execute_reader(
        &self,
        input: StringReader,
        source: S,
    ) -> Result<i32, CommandSyntaxException> {
        self.execute_parse(&self.parse_reader(input, source))
    }

    // port: com.mojang.brigadier.CommandDispatcher#execute(ParseResults) h=c71d9b15
    pub fn execute_parse(&self, parse: &ParseResults<S>) -> Result<i32, CommandSyntaxException> {
        let reader = parse.get_reader();
        if reader.can_read() {
            let exceptions = parse.get_exceptions();
            if exceptions.len() == 1 {
                return Err(exceptions[0].1.clone());
            }
            let ex = if parse.get_context().get_range().is_empty() {
                built_in_exceptions().dispatcher_unknown_command()
            } else {
                built_in_exceptions().dispatcher_unknown_argument()
            };
            return Err(ex.create_with_context(reader));
        }
        let original = parse.get_context().build(reader.get_string());
        match ContextChain::try_flatten(&original) {
            Some(chain) => chain.execute_all(original.get_source().clone(), &self.consumer),
            None => {
                (self.consumer)(&original, false, 0);
                Err(built_in_exceptions()
                    .dispatcher_unknown_command()
                    .create_with_context(reader))
            }
        }
    }

    pub fn parse(&self, command: &str, source: S) -> ParseResults<S> {
        self.parse_reader(StringReader::new(command), source)
    }

    pub fn parse_reader(&self, command: StringReader, source: S) -> ParseResults<S> {
        let context =
            CommandContextBuilder::new(source, Arc::clone(&self.root), command.get_cursor());
        self.parse_nodes(&self.root, command, context)
    }

    // port: com.mojang.brigadier.CommandDispatcher#parseNodes h=f33940b3
    fn parse_nodes(
        &self,
        node: &Arc<CommandNode<S>>,
        mut original_reader: StringReader,
        context_so_far: CommandContextBuilder<S>,
    ) -> ParseResults<S> {
        let mut errors: NodeErrors<S> = Vec::new();
        let mut potentials: Vec<ParseResults<S>> = Vec::new();
        let cursor = original_reader.get_cursor();
        for child in node.get_relevant_nodes(&mut original_reader) {
            if !child.can_use(context_so_far.get_source()) {
                continue;
            }
            let mut context = context_so_far.copy();
            let mut reader = original_reader.clone();
            let parsed = match child.parse(&mut reader, &mut context) {
                Ok(()) => Ok(()),
                Err(ArgumentParseError::Syntax(e)) => Err(e),
                Err(ArgumentParseError::Runtime(m)) => Err(built_in_exceptions()
                    .dispatcher_parse_exception()
                    .create_with_context(&reader, &m)),
            };
            let parsed = parsed.and_then(|()| {
                if reader.can_read() && reader.peek() != ARGUMENT_SEPARATOR_CHAR {
                    Err(built_in_exceptions()
                        .dispatcher_expected_argument_separator()
                        .create_with_context(&reader))
                } else {
                    Ok(())
                }
            });
            if let Err(e) = parsed {
                errors.push((child, e));
                reader.set_cursor(cursor);
                continue;
            }
            context.with_command(child.get_command());
            let redirect = child.get_redirect().cloned();
            if reader.can_read_n(if redirect.is_none() { 2 } else { 1 }) {
                reader.skip();
                if let Some(redirect) = redirect {
                    let child_context = CommandContextBuilder::new(
                        context_so_far.get_source().clone(),
                        Arc::clone(&redirect),
                        reader.get_cursor(),
                    );
                    let (parse_context, parse_reader, parse_errors) = self
                        .parse_nodes(&redirect, reader, child_context)
                        .into_parts();
                    context.with_child(parse_context);
                    return ParseResults::new(context, parse_reader, parse_errors);
                }
                potentials.push(self.parse_nodes(&child, reader, context));
            } else {
                potentials.push(ParseResults::new(context, reader, Vec::new()));
            }
        }
        if potentials.is_empty() {
            return ParseResults::new(context_so_far, original_reader, errors);
        }
        // Stable sort, like Java's `List.sort`: finished input first, then error-free.
        potentials.sort_by_key(|p| (p.get_reader().can_read(), !p.get_exceptions().is_empty()));
        potentials.swap_remove(0)
    }

    // port: com.mojang.brigadier.CommandDispatcher#getAllUsage(CommandNode,S,boolean) h=d4f0815b
    pub fn get_all_usage(
        &self,
        node: &Arc<CommandNode<S>>,
        source: &S,
        restricted: bool,
    ) -> Vec<String> {
        let mut result = Vec::new();
        self.all_usage(node, source, &mut result, "", restricted);
        result
    }

    fn all_usage(
        &self,
        node: &Arc<CommandNode<S>>,
        source: &S,
        result: &mut Vec<String>,
        prefix: &str,
        restricted: bool,
    ) {
        if restricted && !node.can_use(source) {
            return;
        }
        if node.get_command().is_some() {
            result.push(prefix.to_owned());
        }
        if let Some(redirect) = node.get_redirect() {
            let redirect = self.redirect_text(redirect);
            result.push(if prefix.is_empty() {
                format!("{}{ARGUMENT_SEPARATOR}{redirect}", node.get_usage_text())
            } else {
                format!("{prefix}{ARGUMENT_SEPARATOR}{redirect}")
            });
        } else {
            for child in node.get_children() {
                let child_prefix = if prefix.is_empty() {
                    child.get_usage_text()
                } else {
                    format!("{prefix}{ARGUMENT_SEPARATOR}{}", child.get_usage_text())
                };
                self.all_usage(&child, source, result, &child_prefix, restricted);
            }
        }
    }

    fn redirect_text(&self, redirect: &Arc<CommandNode<S>>) -> String {
        if Arc::ptr_eq(redirect, &self.root) {
            "...".to_owned()
        } else {
            format!("-> {}", redirect.get_usage_text())
        }
    }

    // port: com.mojang.brigadier.CommandDispatcher#getSmartUsage(CommandNode,S) h=19b53f25
    /// Insertion-ordered `(child, usage)` pairs (Java's `LinkedHashMap`).
    pub fn get_smart_usage(
        &self,
        node: &Arc<CommandNode<S>>,
        source: &S,
    ) -> Vec<(Arc<CommandNode<S>>, String)> {
        let optional = node.get_command().is_some();
        node.get_children()
            .into_iter()
            .filter_map(|child| {
                let usage = self.smart_usage(&child, source, optional, false)?;
                Some((child, usage))
            })
            .collect()
    }

    fn smart_usage(
        &self,
        node: &Arc<CommandNode<S>>,
        source: &S,
        optional: bool,
        deep: bool,
    ) -> Option<String> {
        if !node.can_use(source) {
            return None;
        }
        let this = if optional {
            format!(
                "{USAGE_OPTIONAL_OPEN}{}{USAGE_OPTIONAL_CLOSE}",
                node.get_usage_text()
            )
        } else {
            node.get_usage_text()
        };
        if deep {
            return Some(this);
        }
        let child_optional = node.get_command().is_some();
        let (open, close) = if child_optional {
            (USAGE_OPTIONAL_OPEN, USAGE_OPTIONAL_CLOSE)
        } else {
            (USAGE_REQUIRED_OPEN, USAGE_REQUIRED_CLOSE)
        };
        if let Some(redirect) = node.get_redirect() {
            return Some(format!(
                "{this}{ARGUMENT_SEPARATOR}{}",
                self.redirect_text(redirect)
            ));
        }
        let children: Vec<_> = node
            .get_children()
            .into_iter()
            .filter(|c| c.can_use(source))
            .collect();
        if let [only] = children.as_slice() {
            if let Some(usage) = self.smart_usage(only, source, child_optional, child_optional) {
                return Some(format!("{this}{ARGUMENT_SEPARATOR}{usage}"));
            }
        } else if children.len() > 1 {
            let mut child_usage: Vec<String> = Vec::new();
            for child in &children {
                if let Some(usage) = self.smart_usage(child, source, child_optional, true)
                    && !child_usage.contains(&usage)
                {
                    child_usage.push(usage);
                }
            }
            if let [usage] = child_usage.as_slice() {
                let usage = if child_optional {
                    format!("{USAGE_OPTIONAL_OPEN}{usage}{USAGE_OPTIONAL_CLOSE}")
                } else {
                    usage.clone()
                };
                return Some(format!("{this}{ARGUMENT_SEPARATOR}{usage}"));
            }
            if child_usage.len() > 1 {
                let alternatives: Vec<String> =
                    children.iter().map(|c| c.get_usage_text()).collect();
                return Some(format!(
                    "{this}{ARGUMENT_SEPARATOR}{open}{}{close}",
                    alternatives.join(USAGE_OR)
                ));
            }
        }
        Some(this)
    }

    pub fn get_completion_suggestions(&self, parse: &ParseResults<S>) -> Suggestions {
        self.get_completion_suggestions_at(parse, parse.get_reader().get_total_length())
    }

    // port: com.mojang.brigadier.CommandDispatcher#getCompletionSuggestions(ParseResults,int) h=f86ae1e8
    // deviation: synchronous; Java returns a `CompletableFuture`.
    pub fn get_completion_suggestions_at(
        &self,
        parse: &ParseResults<S>,
        cursor: usize,
    ) -> Suggestions {
        let node_before_cursor = parse.get_context().find_suggestion_context(cursor);
        let start = node_before_cursor.start_pos.min(cursor);
        let full_input = parse.get_reader().get_string();
        let truncated = substring(full_input, 0, cursor);
        let truncated_lower = to_lower_root(&truncated);
        let all: Vec<Suggestions> = node_before_cursor
            .parent
            .get_children()
            .iter()
            .map(|node| {
                node.list_suggestions(
                    &node_before_cursor.context.build(&truncated),
                    SuggestionsBuilder::new_with_lower(&truncated, &truncated_lower, start),
                )
                .unwrap_or_else(|_| Suggestions::empty())
            })
            .collect();
        Suggestions::merge(full_input, &all)
    }

    pub fn get_root(&self) -> &Arc<CommandNode<S>> {
        &self.root
    }

    // port: com.mojang.brigadier.CommandDispatcher#getPath h=96c14d6d
    pub fn get_path(&self, target: &Arc<CommandNode<S>>) -> Vec<String> {
        let mut nodes = Vec::new();
        add_paths(&self.root, &mut nodes, &[]);
        nodes
            .iter()
            .find(|list| list.last().is_some_and(|last| Arc::ptr_eq(last, target)))
            .map(|list| {
                list.iter()
                    .filter(|n| !Arc::ptr_eq(n, &self.root))
                    .map(|n| n.get_name().to_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn find_node(&self, path: &[&str]) -> Option<Arc<CommandNode<S>>> {
        let mut node = Arc::clone(&self.root);
        for name in path {
            node = node.get_child(name)?;
        }
        Some(node)
    }

    pub fn find_ambiguities(&self, consumer: &mut impl AmbiguityConsumer<S>) {
        self.root.find_ambiguities(consumer);
    }
}

// ponytail: materializes every root-to-node path like Java, O(nodes * depth); walk lazily if trees get huge.
fn add_paths<S>(
    node: &Arc<CommandNode<S>>,
    result: &mut Vec<Vec<Arc<CommandNode<S>>>>,
    parents: &[Arc<CommandNode<S>>],
) {
    let mut current = parents.to_vec();
    current.push(Arc::clone(node));
    result.push(current.clone());
    for child in node.get_children() {
        add_paths(&child, result, &current);
    }
}
