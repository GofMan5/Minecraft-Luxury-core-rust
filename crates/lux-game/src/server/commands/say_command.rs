//! port: net.minecraft.server.commands.SayCommand @26.3

use lux_brigadier::{ArgumentBuilder, CommandDispatcher, SINGLE_SUCCESS, argument, literal};
use lux_core::chat::Component;

use crate::commands::arguments::message_argument::MessageArgument;
use crate::commands::command_source_stack::CommandSourceStack;

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("say")
            .requires(|s| s.has_permission(2))
            .then(
                argument::<CommandSourceStack, _>("message", MessageArgument).executes(|ctx| {
                    let msg = ctx.get_argument::<String>("message");
                    let src = ctx.get_source();
                    if let Some(rt) = src.runtime() {
                        rt.broadcast_system_chat(Component::literal(format!(
                            "[{}] {}",
                            src.name, msg
                        )));
                    }
                    Ok(SINGLE_SUCCESS)
                }),
            ),
    );
}
