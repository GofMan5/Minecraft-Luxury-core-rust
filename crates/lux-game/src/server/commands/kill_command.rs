//! port: net.minecraft.server.commands.KillCommand @26.3

use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::chat::Component;

use crate::commands::arguments::entity_argument::EntityArgument;
use crate::commands::arguments::selector::entity_selector_parser::EntitySelector;
use crate::commands::command_source_stack::CommandSourceStack;

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("kill")
            .requires(|s| s.has_permission(2))
            .executes(|ctx| execute_kill(ctx.get_source(), None))
            .then(
                argument::<CommandSourceStack, _>("targets", EntityArgument::entities()).executes(
                    |ctx| {
                        let sel = ctx.get_argument::<EntitySelector>("targets");
                        execute_kill(ctx.get_source(), Some(sel))
                    },
                ),
            ),
    );
}

fn execute_kill(
    src: &CommandSourceStack,
    sel_opt: Option<&EntitySelector>,
) -> Result<i32, lux_brigadier::exceptions::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let targets = match sel_opt {
        Some(sel) => sel.resolve_entities(src),
        None => EntitySelector::self_entity().resolve_players(src),
    };
    for t in &targets {
        rt.kill_entity(t);
    }
    let count = targets.len() as i32;
    src.send_success(Component::literal(format!("Killed {count} entity(s)")));
    Ok(count)
}
