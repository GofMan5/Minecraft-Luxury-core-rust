//! port: net.minecraft.server.commands.HelpCommand @26.3

use lux_brigadier::arguments::string_argument_type::greedy_string;
use lux_brigadier::{ArgumentBuilder, CommandDispatcher, SINGLE_SUCCESS, argument, literal};
use lux_core::chat::Component;

use crate::commands::command_source_stack::CommandSourceStack;

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    let root = dispatcher.get_root().clone();
    let root_for_all = root.clone();
    let root_for_one = root;

    dispatcher.register(
        literal::<CommandSourceStack>("help")
            .executes(move |ctx| {
                let source = ctx.get_source();
                let mut lines = Vec::new();
                for child in root_for_all.get_children() {
                    if child.can_use(source) {
                        lines.push(format!("/{}", child.get_usage_text()));
                    }
                }
                lines.sort();
                for line in lines {
                    source.send_success(Component::literal(line));
                }
                Ok(SINGLE_SUCCESS)
            })
            .then(
                argument::<CommandSourceStack, _>("command", greedy_string()).executes(
                    move |ctx| {
                        let cmd = ctx.get_argument::<String>("command");
                        let source = ctx.get_source();
                        if let Some(child) = root_for_one.get_child(cmd) {
                            source.send_success(Component::literal(format!(
                                "/{}",
                                child.get_usage_text()
                            )));
                            Ok(SINGLE_SUCCESS)
                        } else {
                            source.send_failure(Component::literal(format!(
                                "Unknown command or insufficient permissions: {cmd}"
                            )));
                            Ok(0)
                        }
                    },
                ),
            ),
    );
}
