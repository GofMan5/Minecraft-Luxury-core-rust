//! port: net.minecraft.server.commands.WorldBorderCommand @26.3

use lux_brigadier::arguments::double_argument_type::double_arg_range;
use lux_brigadier::arguments::integer_argument_type::integer_range;
use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::chat::Component;

use crate::commands::command_source_stack::CommandSourceStack;

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("worldborder")
            .requires(|s| s.has_permission(2))
            .then(literal::<CommandSourceStack>("get").executes(|ctx| {
                let src = ctx.get_source();
                let Some(rt) = src.runtime() else {
                    return Ok(0);
                };
                let size = rt.world_border_get();
                src.send_success(Component::literal(format!(
                    "The world border is currently {size:.0} blocks wide"
                )));
                Ok(size.round() as i32)
            }))
            .then(
                literal::<CommandSourceStack>("set").then(
                    argument::<CommandSourceStack, _>(
                        "distance",
                        double_arg_range(1.0, 59_999_968.0),
                    )
                    .executes(|ctx| {
                        let d = *ctx.get_argument::<f64>("distance");
                        apply_size(ctx.get_source(), d, 0)
                    })
                    .then(
                        argument::<CommandSourceStack, _>("time", integer_range(0, i32::MAX))
                            .executes(|ctx| {
                                let d = *ctx.get_argument::<f64>("distance");
                                let t = *ctx.get_argument::<i32>("time");
                                apply_size(ctx.get_source(), d, i64::from(t) * 1000)
                            }),
                    ),
                ),
            )
            .then(
                literal::<CommandSourceStack>("add").then(
                    argument::<CommandSourceStack, _>(
                        "distance",
                        double_arg_range(-59_999_968.0, 59_999_968.0),
                    )
                    .executes(|ctx| {
                        let delta = *ctx.get_argument::<f64>("distance");
                        let cur = ctx
                            .get_source()
                            .runtime()
                            .map_or(59_999_968.0, |r| r.world_border_get());
                        apply_size(ctx.get_source(), (cur + delta).max(1.0), 0)
                    }),
                ),
            )
            .then(
                literal::<CommandSourceStack>("center").then(
                    argument::<CommandSourceStack, _>(
                        "x",
                        double_arg_range(-29_999_984.0, 29_999_984.0),
                    )
                    .then(
                        argument::<CommandSourceStack, _>(
                            "z",
                            double_arg_range(-29_999_984.0, 29_999_984.0),
                        )
                        .executes(|ctx| {
                            let x = *ctx.get_argument::<f64>("x");
                            let z = *ctx.get_argument::<f64>("z");
                            if let Some(rt) = ctx.get_source().runtime() {
                                rt.world_border_center(x, z);
                            }
                            ctx.get_source().send_success(Component::literal(format!(
                                "Set the center of the world border to {x:.2}, {z:.2}"
                            )));
                            Ok(0)
                        }),
                    ),
                ),
            ),
    );
}

fn apply_size(
    src: &CommandSourceStack,
    size: f64,
    time_ms: i64,
) -> Result<i32, lux_brigadier::exceptions::CommandSyntaxException> {
    if let Some(rt) = src.runtime() {
        rt.world_border_set(size, time_ms);
    }
    src.send_success(Component::literal(format!(
        "Set the world border to {size:.1} blocks wide"
    )));
    Ok(size.round() as i32)
}
