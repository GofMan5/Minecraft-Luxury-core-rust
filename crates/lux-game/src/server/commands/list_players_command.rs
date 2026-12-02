//! port: net.minecraft.server.commands.ListPlayersCommand @26.3

use lux_brigadier::{ArgumentBuilder, CommandDispatcher, literal};
use lux_core::chat::Component;

use crate::commands::command_source_stack::CommandSourceStack;

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("list")
            .executes(|ctx| format_list(ctx.get_source(), false))
            .then(
                literal::<CommandSourceStack>("uuids")
                    .executes(|ctx| format_list(ctx.get_source(), true)),
            ),
    );
}

fn format_list(
    source: &CommandSourceStack,
    show_uuids: bool,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = source.runtime() else {
        return Ok(0);
    };
    let players = rt.entity_dir().all_players();
    let max = rt.max_players();
    let names: Vec<String> = players
        .iter()
        .map(|p| {
            if show_uuids {
                format!("{} ({})", p.name, p.uuid)
            } else {
                p.name.to_string()
            }
        })
        .collect();
    source.send_success(Component::literal(format!(
        "There are {} of a max of {} players online: {}",
        players.len(),
        max,
        names.join(", ")
    )));
    Ok(players.len() as i32)
}
