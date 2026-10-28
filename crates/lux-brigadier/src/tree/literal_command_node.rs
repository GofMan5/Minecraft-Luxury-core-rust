//! port: com.mojang.brigadier.tree.LiteralCommandNode @1.3.11

use std::sync::Arc;

use lux_jcompat::string::utf16_len;

use crate::builder::{ArgumentBuilder, LiteralArgumentBuilder, literal};
use crate::command::Command;
use crate::context::{CommandContextBuilder, StringRange};
use crate::exceptions::{CommandSyntaxException, built_in_exceptions};
use crate::java_string::to_lower_root;
use crate::redirect_modifier::RedirectModifier;
use crate::string_reader::substring;
use crate::suggestion::{Suggestions, SuggestionsBuilder};
use crate::tree::command_node::{CommandNode, NodeKind, Requirement};
use crate::{ImmutableStringReader, StringReader};

impl<S> CommandNode<S> {
    pub fn new_literal(
        literal: &str,
        command: Option<Command<S>>,
        requirement: Option<Requirement<S>>,
        redirect: Option<Arc<CommandNode<S>>>,
        modifier: Option<RedirectModifier<S>>,
        forks: bool,
    ) -> Self {
        let kind = NodeKind::Literal {
            literal: literal.to_owned(),
            literal_lower: to_lower_root(literal),
        };
        Self::with_kind(kind, command, requirement, redirect, modifier, forks)
    }

    // port: com.mojang.brigadier.tree.LiteralCommandNode#parse(StringReader) h=082ef014
    /// Private `parse(reader)`: the end cursor, `None` for Java's `-1`.
    pub(crate) fn parse_literal(literal: &str, reader: &mut StringReader) -> Option<usize> {
        let start = reader.get_cursor();
        let len = utf16_len(literal);
        if reader.can_read_n(len) {
            let end = start + len;
            if substring(reader.get_string(), start, end) == literal {
                reader.set_cursor(end);
                if !reader.can_read() || reader.peek() == ' ' {
                    return Some(end);
                }
                reader.set_cursor(start);
            }
        }
        None
    }

    pub(crate) fn parse_literal_node(
        self: &Arc<Self>,
        literal: &str,
        reader: &mut StringReader,
        context_builder: &mut CommandContextBuilder<S>,
    ) -> Result<(), CommandSyntaxException> {
        let start = reader.get_cursor();
        match Self::parse_literal(literal, reader) {
            Some(end) => {
                context_builder.with_node(Arc::clone(self), StringRange::between(start, end));
                Ok(())
            }
            None => Err(built_in_exceptions()
                .literal_incorrect()
                .create_with_context(reader, literal)),
        }
    }

    pub(crate) fn literal_suggestions(
        literal: &str,
        literal_lower: &str,
        mut builder: SuggestionsBuilder,
    ) -> Suggestions {
        if literal_lower.starts_with(builder.get_remaining_lower_case()) {
            builder.suggest(literal).build()
        } else {
            Suggestions::empty()
        }
    }

    pub(crate) fn create_literal_builder(&self) -> LiteralArgumentBuilder<S> {
        let mut builder = literal(self.get_name())
            .requires_arc(self.get_requirement().cloned())
            .forward(
                self.get_redirect().cloned(),
                self.get_redirect_modifier().cloned(),
                self.is_fork(),
            );
        if let Some(command) = self.get_command() {
            builder = builder.executes_command(command);
        }
        builder
    }
}
