//! port: net.minecraft.server.commands.MsgCommand @26.3

use lux_brigadier::{ArgumentBuilder, CommandDispatcher, SINGLE_SUCCESS, argument, literal};
use lux_core::chat::{Component, TextColor};

use crate::commands::arguments::entity_argument::EntityArgument;
use crate::commands::arguments::message_argument::MessageArgument;
use crate::commands::arguments::selector::entity_selector_parser::EntitySelector;
use crate::commands::command_source_stack::CommandSourceStack;

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    let node = dispatcher.register(literal::<CommandSourceStack>("msg").then(
        argument::<CommandSourceStack, _>("targets", EntityArgument::players()).then(
            argument::<CommandSourceStack, _>("message", MessageArgument).executes(|ctx| {
                let sel = ctx.get_argument::<EntitySelector>("targets");
                let msg = ctx.get_argument::<String>("message");
                let src = ctx.get_source();
                let targets = sel.resolve_players(src);
                if let Some(rt) = src.runtime() {
                    for t in &targets {
                        rt.send_to_conn(
                            t.conn_id,
                            Component::literal(format!("{} whispers to you: {}", src.name, msg))
                                .with_color(TextColor::GRAY),
                        );
                        src.send_success(
                            Component::literal(format!("You whisper to {}: {}", t.name, msg))
                                .with_color(TextColor::GRAY),
                        );
                    }
                }
                Ok(targets.len() as i32)
            }),
        ),
    ));
    dispatcher.register(literal::<CommandSourceStack>("tell").redirect(node.clone()));
    dispatcher.register(literal::<CommandSourceStack>("w").redirect(node));
    let _ = SINGLE_SUCCESS;
}
