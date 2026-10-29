//! port: com.mojang.brigadier.tree.ArgumentCommandNode @1.3.11

use std::sync::Arc;

use crate::arguments::{ArgumentParseError, ErasedArgumentType};
use crate::builder::{ArgumentBuilder, RequiredArgumentBuilder};
use crate::command::Command;
use crate::context::{CommandContextBuilder, ParsedArgument, StringRange};
use crate::redirect_modifier::RedirectModifier;
use crate::suggestion::SuggestionProvider;
use crate::tree::command_node::{CommandNode, NodeKind, Requirement};
use crate::{ImmutableStringReader, StringReader};

impl<S> CommandNode<S> {
    #[allow(clippy::too_many_arguments)]
    pub fn new_argument(
        name: &str,
        type_: Arc<dyn ErasedArgumentType<S>>,
        command: Option<Command<S>>,
        requirement: Option<Requirement<S>>,
        redirect: Option<Arc<CommandNode<S>>>,
        modifier: Option<RedirectModifier<S>>,
        forks: bool,
        custom_suggestions: Option<SuggestionProvider<S>>,
    ) -> Self {
        let kind = NodeKind::Argument {
            name: name.to_owned(),
            type_,
            custom_suggestions,
        };
        Self::with_kind(kind, command, requirement, redirect, modifier, forks)
    }

    // port: com.mojang.brigadier.tree.ArgumentCommandNode#parse h=68883e73
    pub(crate) fn parse_argument_node(
        self: &Arc<Self>,
        name: &str,
        type_: &dyn ErasedArgumentType<S>,
        reader: &mut StringReader,
        context_builder: &mut CommandContextBuilder<S>,
    ) -> Result<(), ArgumentParseError> {
        let start = reader.get_cursor();
        let (result, type_name) = type_.parse_erased(reader, context_builder.get_source())?;
        let range = StringRange::between(start, reader.get_cursor());
        context_builder.with_argument(name, ParsedArgument::from_erased(range, result, type_name));
        context_builder.with_node(Arc::clone(self), range);
        Ok(())
    }

    // port: com.mojang.brigadier.tree.ArgumentCommandNode#isValidInput h=431b3418
    pub(crate) fn argument_is_valid_input(type_: &dyn ErasedArgumentType<S>, input: &str) -> bool {
        let mut reader = StringReader::new(input);
        match type_.parse_no_source(&mut reader) {
            Ok(()) => !reader.can_read() || reader.peek() == ' ',
            Err(ArgumentParseError::Syntax(_)) => false,
            // Java only catches `CommandSyntaxException` here.
            Err(ArgumentParseError::Runtime(m)) => panic!("{m}"),
        }
    }

    pub(crate) fn create_argument_builder(&self) -> RequiredArgumentBuilder<S> {
        let NodeKind::Argument {
            name,
            type_,
            custom_suggestions,
        } = &self.kind
        else {
            unreachable!("argument node")
        };
        let mut builder = RequiredArgumentBuilder::from_erased(name, Arc::clone(type_))
            .requires_arc(self.get_requirement().cloned())
            .forward(
                self.get_redirect().cloned(),
                self.get_redirect_modifier().cloned(),
                self.is_fork(),
            )
            .suggests_provider(custom_suggestions.clone());
        if let Some(command) = self.get_command() {
            builder = builder.executes_command(command);
        }
        builder
    }
}
