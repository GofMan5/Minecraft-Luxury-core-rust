//! port: net.minecraft.server.commands.GiveCommand @26.3

use lux_brigadier::arguments::integer_min;
use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::chat::Component;
use lux_core::{Identifier, ItemStack};

use crate::commands::arguments::block_state_argument::ItemInputArgument;
use crate::commands::arguments::entity_argument::EntityArgument;
use crate::commands::arguments::selector::entity_selector_parser::EntitySelector;
use crate::commands::command_source_stack::CommandSourceStack;

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("give")
            .requires(|s| s.has_permission(2))
            .then(
                argument::<CommandSourceStack, _>("targets", EntityArgument::players()).then(
                    argument::<CommandSourceStack, _>("item", ItemInputArgument)
                        .executes(|ctx| {
                            let sel = ctx.get_argument::<EntitySelector>("targets");
                            let item = ctx.get_argument::<Identifier>("item").clone();
                            give_items(ctx.get_source(), sel, item, 1)
                        })
                        .then(
                            argument::<CommandSourceStack, _>("count", integer_min(1)).executes(
                                |ctx| {
                                    let sel = ctx.get_argument::<EntitySelector>("targets");
                                    let item = ctx.get_argument::<Identifier>("item").clone();
                                    let count = *ctx.get_argument::<i32>("count");
                                    give_items(ctx.get_source(), sel, item, count)
                                },
                            ),
                        ),
                ),
            ),
    );
}

fn give_items(
    src: &CommandSourceStack,
    sel: &EntitySelector,
    item: Identifier,
    count: i32,
) -> Result<i32, lux_brigadier::exceptions::CommandSyntaxException> {
    let targets = sel.resolve_players(src);
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    for t in &targets {
        rt.give_item(t.uuid, ItemStack::new(item.clone(), count));
    }
    if targets.len() == 1 {
        src.send_success(Component::literal(format!(
            "Gave {count} [{item}] to {}",
            targets[0].name
        )));
    } else {
        src.send_success(Component::literal(format!(
            "Gave {count} [{item}] to {} players",
            targets.len()
        )));
    }
    Ok(targets.len() as i32)
}
