//! port: com.mojang.brigadier.builder.ArgumentBuilder @1.3.11

use std::sync::Arc;

use crate::command::Command;
use crate::context::CommandContext;
use crate::exceptions::CommandSyntaxException;
use crate::redirect_modifier::RedirectModifier;
use crate::tree::{CommandNode, Requirement};

/// Fields shared by every builder (Java's `ArgumentBuilder` state).
pub struct BuilderBase<S> {
    arguments: CommandNode<S>,
    command: Option<Command<S>>,
    requirement: Option<Requirement<S>>,
    target: Option<Arc<CommandNode<S>>>,
    modifier: Option<RedirectModifier<S>>,
    forks: bool,
}

impl<S> Default for BuilderBase<S> {
    fn default() -> Self {
        Self {
            arguments: CommandNode::new_root(),
            command: None,
            requirement: None,
            target: None,
            modifier: None,
            forks: false,
        }
    }
}

/// Builder methods consume and return `self`, mirroring Java's fluent `getThis()` chain.
pub trait ArgumentBuilder<S>: Sized {
    fn base(&self) -> &BuilderBase<S>;
    fn base_mut(&mut self) -> &mut BuilderBase<S>;
    fn build(self) -> Arc<CommandNode<S>>;

    /// Panics (Java's `IllegalStateException`) on a redirected builder.
    fn then(self, argument: impl ArgumentBuilder<S>) -> Self {
        self.then_node(argument.build())
    }

    /// `then(CommandNode)`; panics like [`ArgumentBuilder::then`].
    fn then_node(self, argument: Arc<CommandNode<S>>) -> Self {
        assert!(
            self.base().target.is_none(),
            "Cannot add children to a redirected node"
        );
        self.base().arguments.add_child(argument);
        self
    }

    fn get_arguments(&self) -> Vec<Arc<CommandNode<S>>> {
        self.base().arguments.get_children()
    }

    fn executes(
        self,
        command: impl Fn(&CommandContext<S>) -> Result<i32, CommandSyntaxException>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.executes_command(Arc::new(command))
    }

    fn executes_command(mut self, command: Command<S>) -> Self {
        self.base_mut().command = Some(command);
        self
    }

    fn get_command(&self) -> Option<&Command<S>> {
        self.base().command.as_ref()
    }

    fn requires(self, requirement: impl Fn(&S) -> bool + Send + Sync + 'static) -> Self {
        self.requires_arc(Some(Arc::new(requirement)))
    }

    /// `requires(predicate)` with a shared predicate; `None` is Java's default `s -> true`.
    fn requires_arc(mut self, requirement: Option<Requirement<S>>) -> Self {
        self.base_mut().requirement = requirement;
        self
    }

    fn get_requirement(&self) -> Option<&Requirement<S>> {
        self.base().requirement.as_ref()
    }

    fn redirect(self, target: Arc<CommandNode<S>>) -> Self {
        self.forward(Some(target), None, false)
    }

    /// `redirect(target, SingleRedirectModifier)`.
    fn redirect_with(
        self,
        target: Arc<CommandNode<S>>,
        modifier: impl Fn(&CommandContext<S>) -> Result<S, CommandSyntaxException>
        + Send
        + Sync
        + 'static,
    ) -> Self
    where
        S: 'static,
    {
        let modifier: RedirectModifier<S> = Arc::new(move |c| Ok(vec![modifier(c)?]));
        self.forward(Some(target), Some(modifier), false)
    }

    fn fork(
        self,
        target: Arc<CommandNode<S>>,
        modifier: impl Fn(&CommandContext<S>) -> Result<Vec<S>, CommandSyntaxException>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.forward(Some(target), Some(Arc::new(modifier)), true)
    }

    /// Panics (Java's `IllegalStateException`) when children were already added.
    fn forward(
        mut self,
        target: Option<Arc<CommandNode<S>>>,
        modifier: Option<RedirectModifier<S>>,
        fork: bool,
    ) -> Self {
        assert!(
            !self.base().arguments.has_children(),
            "Cannot forward a node with children"
        );
        let base = self.base_mut();
        base.target = target;
        base.modifier = modifier;
        base.forks = fork;
        self
    }

    fn get_redirect(&self) -> Option<&Arc<CommandNode<S>>> {
        self.base().target.as_ref()
    }

    fn get_redirect_modifier(&self) -> Option<&RedirectModifier<S>> {
        self.base().modifier.as_ref()
    }

    fn is_fork(&self) -> bool {
        self.base().forks
    }
}

impl<S> BuilderBase<S> {
    /// Builds the node from the shared state and copies the children over (`build()` tail).
    pub(crate) fn finish(
        self,
        make: impl FnOnce(
            Option<Command<S>>,
            Option<Requirement<S>>,
            Option<Arc<CommandNode<S>>>,
            Option<RedirectModifier<S>>,
            bool,
        ) -> CommandNode<S>,
    ) -> Arc<CommandNode<S>> {
        let result = make(
            self.command,
            self.requirement,
            self.target,
            self.modifier,
            self.forks,
        );
        for argument in self.arguments.get_children() {
            result.add_child(argument);
        }
        Arc::new(result)
    }
}
