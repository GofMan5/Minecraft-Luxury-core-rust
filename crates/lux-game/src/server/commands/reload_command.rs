//! port: net.minecraft.server.commands.ReloadCommand @26.3

use lux_brigadier::{ArgumentBuilder, CommandDispatcher, SINGLE_SUCCESS, literal};
use lux_core::chat::Component;

use crate::commands::command_source_stack::CommandSourceStack;

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("reload")
            .requires(|s| s.has_permission(2))
            .executes(|ctx| {
                let src = ctx.get_source();
                src.send_success(Component::translatable(
                    "commands.reload.success",
                    Some("Reloading!".to_string()),
                    Vec::new(),
                ));
                if let Some(rt) = src.runtime() {
                    rt.request_reload(src.conn_id);
                }
                Ok(SINGLE_SUCCESS)
            }),
    );
}
