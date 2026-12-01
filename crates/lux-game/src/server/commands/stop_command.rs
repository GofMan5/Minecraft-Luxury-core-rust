//! port: net.minecraft.server.commands.StopCommand @26.3

use lux_brigadier::{ArgumentBuilder, CommandDispatcher, SINGLE_SUCCESS, literal};
use lux_core::chat::Component;

use crate::commands::command_source_stack::CommandSourceStack;

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("stop")
            .requires(|s| s.has_permission(4))
            .executes(|ctx| {
                let src = ctx.get_source();
                src.send_success(Component::literal("Stopping the server"));
                if let Some(rt) = src.runtime() {
                    rt.request_stop();
                }
                Ok(SINGLE_SUCCESS)
            }),
    );
}
