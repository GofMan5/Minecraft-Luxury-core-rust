//! port: net.minecraft.server.commands.AttributeCommand @26.3

use lux_brigadier::arguments::{double_arg, get_double};
use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::chat::Component;
use lux_data::builtin_registries::ATTRIBUTE;
use lux_protocol::packets::play::AttributeOperation;

use crate::commands::arguments::entity_argument::EntityArgument;
use crate::commands::arguments::identifier_argument::IdentifierArgument;
use crate::commands::arguments::selector::entity_selector_parser::EntitySelector;
use crate::commands::command_source_stack::{AttributeAction, CommandSourceStack};

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("attribute")
            .requires(|s| s.has_permission(2))
            .then(
                argument::<CommandSourceStack, _>("target", EntityArgument::entity()).then(
                    argument::<CommandSourceStack, _>("attribute", IdentifierArgument::id())
                        .then(literal("base").then(literal("set").then(
                            argument::<CommandSourceStack, _>("value", double_arg()).executes(
                                |ctx| {
                                    let sel = ctx.get_argument::<EntitySelector>("target");
                                    let attr =
                                        IdentifierArgument::get_id(ctx, "attribute").to_string();
                                    let val = get_double(ctx, "value");
                                    apply_attr(
                                        ctx.get_source(),
                                        sel,
                                        &attr,
                                        AttributeAction::BaseSet(val),
                                    )
                                },
                            ),
                        )))
                        .then(
                            literal("modifier")
                                .then(
                                    literal("add").then(
                                        argument::<CommandSourceStack, _>(
                                            "id",
                                            IdentifierArgument::id(),
                                        )
                                        .then(
                                            argument::<CommandSourceStack, _>(
                                                "value",
                                                double_arg(),
                                            )
                                            .then(literal("add_value").executes(|ctx| {
                                                add_mod(ctx, AttributeOperation::AddValue)
                                            }))
                                            .then(literal("add_multiplied_base").executes(|ctx| {
                                                add_mod(ctx, AttributeOperation::AddMultipliedBase)
                                            }))
                                            .then(
                                                literal("add_multiplied_total").executes(|ctx| {
                                                    add_mod(
                                                        ctx,
                                                        AttributeOperation::AddMultipliedTotal,
                                                    )
                                                }),
                                            ),
                                        ),
                                    ),
                                )
                                .then(
                                    literal("remove").then(
                                        argument::<CommandSourceStack, _>(
                                            "id",
                                            IdentifierArgument::id(),
                                        )
                                        .executes(|ctx| {
                                            let sel = ctx.get_argument::<EntitySelector>("target");
                                            let attr = IdentifierArgument::get_id(ctx, "attribute")
                                                .to_string();
                                            let id = IdentifierArgument::get_id(ctx, "id");
                                            apply_attr(
                                                ctx.get_source(),
                                                sel,
                                                &attr,
                                                AttributeAction::RemoveModifier(id),
                                            )
                                        }),
                                    ),
                                ),
                        ),
                ),
            ),
    );
}

fn add_mod(
    ctx: &lux_brigadier::context::CommandContext<CommandSourceStack>,
    op: AttributeOperation,
) -> Result<i32, lux_brigadier::exceptions::CommandSyntaxException> {
    let sel = ctx.get_argument::<EntitySelector>("target");
    let attr = IdentifierArgument::get_id(ctx, "attribute").to_string();
    let id = IdentifierArgument::get_id(ctx, "id");
    let val = get_double(ctx, "value");
    apply_attr(
        ctx.get_source(),
        sel,
        &attr,
        AttributeAction::AddModifier(id, val, op),
    )
}

fn apply_attr(
    src: &CommandSourceStack,
    sel: &EntitySelector,
    raw_attr: &str,
    action: AttributeAction,
) -> Result<i32, lux_brigadier::exceptions::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let norm = if raw_attr.contains(':') {
        raw_attr.to_string()
    } else {
        format!("minecraft:{raw_attr}")
    };
    if ATTRIBUTE.id(&norm).is_none() {
        src.send_failure(Component::literal(format!("Unknown attribute: {norm}")));
        return Ok(0);
    }
    let targets = sel.resolve_players(src);
    for t in &targets {
        rt.modify_attribute(t.uuid, norm.clone(), action.clone());
    }
    let n = targets.len() as i32;
    src.send_success(Component::literal(format!(
        "Updated attribute {norm} for {n} target(s)"
    )));
    Ok(n)
}
