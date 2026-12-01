//! port: net.minecraft.server.commands.KickCommand @26.3

use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::chat::Component;

use crate::commands::arguments::entity_argument::EntityArgument;
use crate::commands::arguments::message_argument::MessageArgument;
use crate::commands::arguments::selector::entity_selector_parser::EntitySelector;
use crate::commands::command_source_stack::CommandSourceStack;

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("kick")
            .requires(|s| s.has_permission(3))
            .then(
                argument::<CommandSourceStack, _>("targets", EntityArgument::players())
                    .executes(|ctx| {
                        run_kick(
                            ctx.get_source(),
                            ctx.get_argument::<EntitySelector>("targets"),
                            None,
                        )
                    })
                    .then(
                        argument::<CommandSourceStack, _>("reason", MessageArgument).executes(
                            |ctx| {
                                run_kick(
                                    ctx.get_source(),
                                    ctx.get_argument::<EntitySelector>("targets"),
                                    Some(ctx.get_argument::<String>("reason").as_str()),
                                )
                            },
                        ),
                    ),
            ),
    );
}

fn run_kick(
    src: &CommandSourceStack,
    sel: &EntitySelector,
    reason: Option<&str>,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let targets = sel.resolve_players(src);
    let reason_comp = match reason {
        Some(r) => Component::literal(r),
        None => Component::translatable("multiplayer.disconnect.kicked", None, vec![]),
    };
    if let Some(rt) = src.runtime() {
        for t in &targets {
            rt.kick_player(t.uuid, reason_comp.clone());
            src.send_success(Component::literal(format!("Kicked {}", t.name)));
        }
    }
    Ok(targets.len() as i32)
}
