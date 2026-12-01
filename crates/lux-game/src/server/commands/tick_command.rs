//! port: net.minecraft.server.commands.TickCommand @26.3

use lux_brigadier::arguments::float_arg_range;
use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::chat::Component;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::play::{TickingState, TickingStep};

use crate::commands::arguments::extra_arguments::TimeArgument;
use crate::commands::command_source_stack::CommandSourceStack;

fn broadcast_tick_state(
    src: &CommandSourceStack,
    rate: f32,
    frozen: bool,
    step_ticks: Option<i32>,
) {
    let Some(rt) = src.runtime() else {
        return;
    };
    if let Ok(f) = PreparedFrame::new(&TickingState {
        tick_rate: rate,
        is_frozen: frozen,
    }) {
        rt.broadcast_global_packet(f);
    }
    if let Some(steps) = step_ticks
        && let Ok(f) = PreparedFrame::new(&TickingStep { tick_steps: steps })
    {
        rt.broadcast_global_packet(f);
    }
}

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    let root = literal::<CommandSourceStack>("tick")
        .requires(|s: &CommandSourceStack| s.has_permission(3))
        .then(literal("query").executes(|ctx| {
            let src: &CommandSourceStack = ctx.get_source();
            let Some(rt) = src.runtime() else {
                return Ok(0);
            };
            let st = rt.tick_manager().snapshot();
            src.send_success(Component::literal(format!(
                "Target ticking rate is {:.1} per second (frozen={})",
                st.tick_rate, st.frozen
            )));
            Ok(st.tick_rate.round() as i32)
        }))
        .then(
            literal("rate").then(argument("rate", float_arg_range(1.0, 10_000.0)).executes(
                |ctx| {
                    let rate = *ctx.get_argument::<f32>("rate");
                    let src: &CommandSourceStack = ctx.get_source();
                    let Some(rt) = src.runtime() else {
                        return Ok(0);
                    };
                    let new_rate = rt.tick_manager().set_rate(rate);
                    let st = rt.tick_manager().snapshot();
                    broadcast_tick_state(src, new_rate, st.frozen, None);
                    src.send_success(Component::literal(format!(
                        "Set the target tick rate to {new_rate:.1} per second"
                    )));
                    Ok(new_rate.round() as i32)
                },
            )),
        )
        .then(literal("freeze").executes(|ctx| {
            let src: &CommandSourceStack = ctx.get_source();
            let Some(rt) = src.runtime() else {
                return Ok(0);
            };
            let (rate, frozen) = rt.tick_manager().set_frozen(true);
            broadcast_tick_state(src, rate, frozen, Some(0));
            src.send_success(Component::literal("The game is frozen"));
            Ok(1)
        }))
        .then(literal("unfreeze").executes(|ctx| {
            let src: &CommandSourceStack = ctx.get_source();
            let Some(rt) = src.runtime() else {
                return Ok(0);
            };
            let (rate, frozen) = rt.tick_manager().set_frozen(false);
            broadcast_tick_state(src, rate, frozen, Some(0));
            src.send_success(Component::literal("The game is running normally"));
            Ok(1)
        }))
        .then(
            literal("step")
                .executes(|ctx| step_impl(ctx.get_source(), 1))
                .then(literal("stop").executes(|ctx| {
                    let src: &CommandSourceStack = ctx.get_source();
                    let Some(rt) = src.runtime() else {
                        return Ok(0);
                    };
                    let stopped = rt.tick_manager().stop_stepping();
                    let st = rt.tick_manager().snapshot();
                    broadcast_tick_state(src, st.tick_rate, st.frozen, Some(0));
                    Ok(i32::from(stopped))
                }))
                .then(argument("time", TimeArgument::time(1)).executes(|ctx| {
                    let ticks = *ctx.get_argument::<i32>("time");
                    step_impl(ctx.get_source(), ticks)
                })),
        )
        .then(
            literal("sprint")
                .then(literal("stop").executes(|ctx| {
                    let src: &CommandSourceStack = ctx.get_source();
                    let Some(rt) = src.runtime() else {
                        return Ok(0);
                    };
                    let stopped = rt.tick_manager().stop_sprint();
                    Ok(i32::from(stopped))
                }))
                .then(argument("time", TimeArgument::time(1)).executes(|ctx| {
                    let ticks = *ctx.get_argument::<i32>("time");
                    let src: &CommandSourceStack = ctx.get_source();
                    let Some(rt) = src.runtime() else {
                        return Ok(0);
                    };
                    rt.tick_manager().request_sprint(i64::from(ticks));
                    src.send_success(Component::literal(format!("Sprinting {ticks} tick(s)")));
                    Ok(1)
                })),
        );

    dispatcher.register(root);
}

fn step_impl(
    src: &CommandSourceStack,
    ticks: i32,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    if rt.tick_manager().step_ticks(i64::from(ticks)) {
        let st = rt.tick_manager().snapshot();
        broadcast_tick_state(src, st.tick_rate, st.frozen, Some(ticks));
        src.send_success(Component::literal(format!("Stepping {ticks} tick(s)")));
        Ok(1)
    } else {
        src.send_failure(Component::literal("The game must be frozen to step"));
        Ok(0)
    }
}
