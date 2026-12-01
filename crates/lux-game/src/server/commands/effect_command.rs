//! port: net.minecraft.server.commands.EffectCommands @26.3

use lux_brigadier::arguments::{get_integer, integer_range};
use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::chat::Component;
use lux_data::builtin_registries::MOB_EFFECT;

use crate::commands::arguments::entity_argument::EntityArgument;
use crate::commands::arguments::identifier_argument::IdentifierArgument;
use crate::commands::arguments::selector::entity_selector_parser::EntitySelector;
use crate::commands::command_source_stack::CommandSourceStack;

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("effect")
            .requires(|s| s.has_permission(2))
            .then(
                literal("clear")
                    .executes(|ctx| {
                        execute_clear(ctx.get_source(), &EntitySelector::self_entity(), None)
                    })
                    .then(
                        argument::<CommandSourceStack, _>("targets", EntityArgument::players())
                            .executes(|ctx| {
                                let sel = ctx.get_argument::<EntitySelector>("targets");
                                execute_clear(ctx.get_source(), sel, None)
                            })
                            .then(
                                argument::<CommandSourceStack, _>(
                                    "effect",
                                    IdentifierArgument::id(),
                                )
                                .executes(|ctx| {
                                    let sel = ctx.get_argument::<EntitySelector>("targets");
                                    let eff = IdentifierArgument::get_id(ctx, "effect").to_string();
                                    execute_clear(ctx.get_source(), sel, Some(eff))
                                }),
                            ),
                    ),
            )
            .then(
                literal("give").then(
                    argument::<CommandSourceStack, _>("targets", EntityArgument::players()).then(
                        argument::<CommandSourceStack, _>("effect", IdentifierArgument::id())
                            .executes(|ctx| {
                                let sel = ctx.get_argument::<EntitySelector>("targets");
                                let eff = IdentifierArgument::get_id(ctx, "effect").to_string();
                                execute_give(ctx.get_source(), sel, eff, 30 * 20, 0)
                            })
                            .then(
                                argument::<CommandSourceStack, _>(
                                    "seconds",
                                    integer_range(1, 1_000_000),
                                )
                                .executes(|ctx| {
                                    let sel = ctx.get_argument::<EntitySelector>("targets");
                                    let eff = IdentifierArgument::get_id(ctx, "effect").to_string();
                                    let secs = get_integer(ctx, "seconds");
                                    execute_give(ctx.get_source(), sel, eff, secs * 20, 0)
                                })
                                .then(
                                    argument::<CommandSourceStack, _>(
                                        "amplifier",
                                        integer_range(0, 255),
                                    )
                                    .executes(|ctx| {
                                        let sel = ctx.get_argument::<EntitySelector>("targets");
                                        let eff =
                                            IdentifierArgument::get_id(ctx, "effect").to_string();
                                        let secs = get_integer(ctx, "seconds");
                                        let amp = get_integer(ctx, "amplifier");
                                        execute_give(ctx.get_source(), sel, eff, secs * 20, amp)
                                    }),
                                ),
                            ),
                    ),
                ),
            ),
    );
}

fn execute_give(
    src: &CommandSourceStack,
    sel: &EntitySelector,
    raw_effect: String,
    duration_ticks: i32,
    amplifier: i32,
) -> Result<i32, lux_brigadier::exceptions::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let norm = if raw_effect.contains(':') {
        raw_effect
    } else {
        format!("minecraft:{raw_effect}")
    };
    if MOB_EFFECT.id(&norm).is_none() {
        src.send_failure(Component::literal(format!("Unknown mob effect: {norm}")));
        return Ok(0);
    }
    let targets = sel.resolve_players(src);
    for t in &targets {
        rt.apply_effect(t.uuid, Some(norm.clone()), duration_ticks, amplifier, false);
    }
    let n = targets.len() as i32;
    src.send_success(Component::literal(format!(
        "Applied effect {norm} to {n} target(s)"
    )));
    Ok(n)
}

fn execute_clear(
    src: &CommandSourceStack,
    sel: &EntitySelector,
    raw_effect: Option<String>,
) -> Result<i32, lux_brigadier::exceptions::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let targets = sel.resolve_players(src);
    for t in &targets {
        rt.apply_effect(t.uuid, raw_effect.clone(), 0, 0, true);
    }
    let n = targets.len() as i32;
    src.send_success(Component::literal(format!(
        "Cleared effect(s) from {n} target(s)"
    )));
    Ok(n)
}
