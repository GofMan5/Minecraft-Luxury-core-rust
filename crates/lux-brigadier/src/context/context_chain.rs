//! port: com.mojang.brigadier.context.ContextChain @1.3.11

use crate::context::CommandContext;
use crate::exceptions::CommandSyntaxException;
use crate::result_consumer::ResultConsumer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Modify,
    Execute,
}

pub struct ContextChain<S> {
    modifiers: Vec<CommandContext<S>>,
    executable: CommandContext<S>,
}

impl<S: Clone> Clone for ContextChain<S> {
    fn clone(&self) -> Self {
        Self {
            modifiers: self.modifiers.clone(),
            executable: self.executable.clone(),
        }
    }
}

impl<S> ContextChain<S> {
    /// Panics (Java's `IllegalArgumentException`) when `executable` has no command.
    pub fn new(modifiers: Vec<CommandContext<S>>, executable: CommandContext<S>) -> Self {
        assert!(
            executable.get_command().is_some(),
            "Last command in chain must be executable"
        );
        Self {
            modifiers,
            executable,
        }
    }

    pub fn get_stage(&self) -> Stage {
        if self.modifiers.is_empty() {
            Stage::Execute
        } else {
            Stage::Modify
        }
    }

    pub fn get_top_context(&self) -> &CommandContext<S> {
        self.modifiers.first().unwrap_or(&self.executable)
    }
}

impl<S: Clone> ContextChain<S> {
    pub fn try_flatten(root_context: &CommandContext<S>) -> Option<Self> {
        let mut modifiers = Vec::new();
        let mut current = root_context;
        while let Some(child) = current.get_child() {
            modifiers.push(current.clone());
            current = child;
        }
        current.get_command()?;
        Some(Self::new(modifiers, current.clone()))
    }

    // port: com.mojang.brigadier.context.ContextChain#runModifier h=bfb09448
    pub fn run_modifier(
        modifier: &CommandContext<S>,
        source: S,
        result_consumer: &ResultConsumer<S>,
        forked_mode: bool,
    ) -> Result<Vec<S>, CommandSyntaxException> {
        let Some(source_modifier) = modifier.get_redirect_modifier() else {
            return Ok(vec![source]);
        };
        let context_to_use = modifier.copy_for(source);
        source_modifier(&context_to_use).or_else(|e| {
            result_consumer(&context_to_use, false, 0);
            if forked_mode { Ok(Vec::new()) } else { Err(e) }
        })
    }

    // port: com.mojang.brigadier.context.ContextChain#runExecutable h=dbbb61f7
    pub fn run_executable(
        executable: &CommandContext<S>,
        source: S,
        result_consumer: &ResultConsumer<S>,
        forked_mode: bool,
    ) -> Result<i32, CommandSyntaxException> {
        let context_to_use = executable.copy_for(source);
        let command = executable
            .get_command()
            .expect("executable context has a command");
        match command(&context_to_use) {
            Ok(result) => {
                result_consumer(&context_to_use, true, result);
                Ok(if forked_mode { 1 } else { result })
            }
            Err(e) => {
                result_consumer(&context_to_use, false, 0);
                if forked_mode { Ok(0) } else { Err(e) }
            }
        }
    }

    // port: com.mojang.brigadier.context.ContextChain#executeAll h=8f500563
    pub fn execute_all(
        &self,
        source: S,
        result_consumer: &ResultConsumer<S>,
    ) -> Result<i32, CommandSyntaxException> {
        if self.modifiers.is_empty() {
            return Self::run_executable(&self.executable, source, result_consumer, false);
        }
        let mut forked_mode = false;
        let mut current_sources = vec![source];
        for modifier in &self.modifiers {
            forked_mode |= modifier.is_forked();
            let mut next_sources = Vec::new();
            for source_to_run in current_sources {
                next_sources.extend(Self::run_modifier(
                    modifier,
                    source_to_run,
                    result_consumer,
                    forked_mode,
                )?);
            }
            if next_sources.is_empty() {
                return Ok(0);
            }
            current_sources = next_sources;
        }
        let mut result = 0i32;
        for execution_source in current_sources {
            result = result.wrapping_add(Self::run_executable(
                &self.executable,
                execution_source,
                result_consumer,
                forked_mode,
            )?);
        }
        Ok(result)
    }

    /// `nextStage()`; `None` at the execute stage.
    // ponytail: rebuilt on each call (Java caches it), cache if a hot loop ever calls it.
    pub fn next_stage(&self) -> Option<Self> {
        let (_, rest) = self.modifiers.split_first()?;
        Some(Self::new(rest.to_vec(), self.executable.clone()))
    }
}
