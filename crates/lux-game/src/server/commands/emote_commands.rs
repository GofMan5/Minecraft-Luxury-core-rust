//! port: net.minecraft.server.commands.EmoteCommands @26.3

use lux_brigadier::{ArgumentBuilder, CommandDispatcher, SINGLE_SUCCESS, argument, literal};
use lux_core::chat::Component;

use crate::commands::arguments::message_argument::MessageArgument;
use crate::commands::command_source_stack::CommandSourceStack;

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(literal::<CommandSourceStack>("me").then(
        argument::<CommandSourceStack, _>("action", MessageArgument).executes(|ctx| {
            let action = ctx.get_argument::<String>("action");
            let src = ctx.get_source();
            if let Some(rt) = src.runtime() {
                rt.broadcast_system_chat(Component::literal(format!("* {} {}", src.name, action)));
            }
            Ok(SINGLE_SUCCESS)
        }),
    ));
}
