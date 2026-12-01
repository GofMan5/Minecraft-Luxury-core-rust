//! port: net.minecraft.server.commands.ClearInventoryCommands @26.3

use lux_brigadier::arguments::integer_min;
use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::Identifier;
use lux_core::chat::Component;

use crate::commands::arguments::block_state_argument::ItemInputArgument;
use crate::commands::arguments::entity_argument::EntityArgument;
use crate::commands::arguments::selector::entity_selector_parser::EntitySelector;
use crate::commands::command_source_stack::CommandSourceStack;

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("clear")
            .requires(|s| s.has_permission(2))
            .executes(|ctx| {
                let src = ctx.get_source();
                let Some(uuid) = src.uuid else {
                    return Ok(0);
                };
                if let Some(rt) = src.runtime() {
                    rt.clear_inventory(uuid, None, None, src.conn_id);
                }
                Ok(1)
            })
            .then(
                argument::<CommandSourceStack, _>("targets", EntityArgument::players())
                    .executes(|ctx| {
                        let sel = ctx.get_argument::<EntitySelector>("targets");
                        clear_targets(ctx.get_source(), sel, None, None)
                    })
                    .then(
                        argument::<CommandSourceStack, _>("item", ItemInputArgument)
                            .executes(|ctx| {
                                let sel = ctx.get_argument::<EntitySelector>("targets");
                                let item = ctx.get_argument::<Identifier>("item").to_string();
                                clear_targets(ctx.get_source(), sel, Some(item), None)
                            })
                            .then(
                                argument::<CommandSourceStack, _>("maxCount", integer_min(0))
                                    .executes(|ctx| {
                                        let sel = ctx.get_argument::<EntitySelector>("targets");
                                        let item =
                                            ctx.get_argument::<Identifier>("item").to_string();
                                        let max_count = *ctx.get_argument::<i32>("maxCount");
                                        clear_targets(
                                            ctx.get_source(),
                                            sel,
                                            Some(item),
                                            Some(max_count),
                                        )
                                    }),
                            ),
                    ),
            ),
    );
}

fn clear_targets(
    src: &CommandSourceStack,
    sel: &EntitySelector,
    item_filter: Option<String>,
    max_count: Option<i32>,
) -> Result<i32, lux_brigadier::exceptions::CommandSyntaxException> {
    let targets = sel.resolve_players(src);
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    for t in &targets {
        rt.clear_inventory(t.uuid, item_filter.clone(), max_count, src.conn_id);
    }
    if targets.len() == 1 && src.conn_id.is_none() {
        src.send_success(Component::literal(format!(
            "Cleared inventory of {}",
            targets[0].name
        )));
    }
    Ok(targets.len() as i32)
}
