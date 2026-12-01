//! port: net.minecraft.server.commands.DamageCommand @26.3

use lux_brigadier::arguments::{float_arg_min, get_float};
use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::chat::Component;

use crate::commands::arguments::entity_argument::EntityArgument;
use crate::commands::arguments::identifier_argument::IdentifierArgument;
use crate::commands::arguments::selector::entity_selector_parser::EntitySelector;
use crate::commands::command_source_stack::CommandSourceStack;
use crate::world::entity::damage_source::DamageKind;

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("damage")
            .requires(|s| s.has_permission(2))
            .then(
                argument::<CommandSourceStack, _>("target", EntityArgument::entity()).then(
                    argument::<CommandSourceStack, _>("amount", float_arg_min(0.0))
                        .executes(|ctx| {
                            let sel = ctx.get_argument::<EntitySelector>("target");
                            let amount = get_float(ctx, "amount");
                            execute_damage(ctx.get_source(), sel, amount, DamageKind::Generic)
                        })
                        .then(
                            argument::<CommandSourceStack, _>(
                                "damageType",
                                IdentifierArgument::id(),
                            )
                            .executes(|ctx| {
                                let sel = ctx.get_argument::<EntitySelector>("target");
                                let amount = get_float(ctx, "amount");
                                let kind_id =
                                    IdentifierArgument::get_id(ctx, "damageType").to_string();
                                let kind = DamageKind::from_name(&kind_id);
                                execute_damage(ctx.get_source(), sel, amount, kind)
                            }),
                        ),
                ),
            ),
    );
}

fn execute_damage(
    src: &CommandSourceStack,
    sel: &EntitySelector,
    amount: f32,
    kind: DamageKind,
) -> Result<i32, lux_brigadier::exceptions::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let targets = sel.resolve_entities(src);
    for t in &targets {
        rt.damage_entity(t, kind, amount);
    }
    let count = targets.len() as i32;
    src.send_success(Component::literal(format!(
        "Applied {amount:.1} {} damage to {count} target(s)",
        kind.id_name()
    )));
    Ok(count)
}
