//! port: net.minecraft.server.commands.GameRuleCommand @26.3

use lux_brigadier::arguments::{bool_arg, integer_range};
use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::Identifier;
use lux_core::chat::Component;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::play::GameRuleValues;

use crate::commands::command_source_stack::CommandSourceStack;
use crate::world::level::gamerules::{GameRules, RuleValue};

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    let mut root = literal("gamerule").requires(|s: &CommandSourceStack| s.has_permission(2));
    let defaults = GameRules::new();

    for rule_name in defaults.rule_names() {
        let Some(val) = defaults.get(&rule_name) else {
            continue;
        };
        let key_q = rule_name.clone();
        let key_s = rule_name.clone();
        let mut branch = literal(&rule_name).executes(move |ctx| {
            let src: &CommandSourceStack = ctx.get_source();
            let Some(rt) = src.runtime() else {
                return Ok(0);
            };
            let v = rt.gamerules().get(&key_q).unwrap_or(RuleValue::Bool(false));
            src.send_success(Component::literal(format!(
                "Gamerule {key_q} is currently set to: {}",
                v.as_wire_string()
            )));
            Ok(v.as_int())
        });

        branch = match val {
            RuleValue::Bool(_) => branch.then(argument("value", bool_arg()).executes(move |ctx| {
                let b = *ctx.get_argument::<bool>("value");
                set_gamerule(ctx.get_source(), &key_s, &b.to_string())
            })),
            RuleValue::Int { min, max, .. } => branch.then(
                argument("value", integer_range(min, max)).executes(move |ctx| {
                    let v = *ctx.get_argument::<i32>("value");
                    set_gamerule(ctx.get_source(), &key_s, &v.to_string())
                }),
            ),
        };
        root = root.then(branch);
    }

    dispatcher.register(root);
}

fn set_gamerule(
    src: &CommandSourceStack,
    key: &str,
    val_str: &str,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    match rt.gamerules().set(key, val_str) {
        Ok(rv) => {
            if let Ok(frame) = PreparedFrame::new(&GameRuleValues {
                values: vec![(Identifier::vanilla(key), rv.as_wire_string())],
            }) {
                rt.broadcast_global_packet(frame);
            }
            src.send_success(Component::literal(format!(
                "Gamerule {key} is now set to: {}",
                rv.as_wire_string()
            )));
            Ok(rv.as_int())
        }
        Err(e) => {
            src.send_failure(Component::literal(e));
            Ok(0)
        }
    }
}
