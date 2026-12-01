//! port: net.minecraft.server.commands.GameModeCommand @26.3

use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::GameType;
use lux_core::chat::Component;

use crate::commands::arguments::entity_argument::EntityArgument;
use crate::commands::arguments::game_mode_argument::GameModeArgument;
use crate::commands::arguments::selector::entity_selector_parser::EntitySelector;
use crate::commands::command_source_stack::CommandSourceStack;

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("gamemode")
            .requires(|s| s.has_permission(2))
            .then(
                argument::<CommandSourceStack, _>("gamemode", GameModeArgument)
                    .executes(|ctx| {
                        let mode = *ctx.get_argument::<GameType>("gamemode");
                        let src = ctx.get_source();
                        let Some(uuid) = src.uuid else {
                            return Ok(0);
                        };
                        if let Some(rt) = src.runtime() {
                            rt.set_player_game_mode(uuid, mode);
                            src.send_success(Component::literal(format!(
                                "Set own game mode to {}",
                                mode.get_name()
                            )));
                        }
                        Ok(1)
                    })
                    .then(
                        argument::<CommandSourceStack, _>("target", EntityArgument::players())
                            .executes(|ctx| {
                                let mode = *ctx.get_argument::<GameType>("gamemode");
                                let sel = ctx.get_argument::<EntitySelector>("target");
                                let src = ctx.get_source();
                                let targets = sel.resolve_players(src);
                                if let Some(rt) = src.runtime() {
                                    for t in &targets {
                                        rt.set_player_game_mode(t.uuid, mode);
                                        src.send_success(Component::literal(format!(
                                            "Set {}'s game mode to {}",
                                            t.name,
                                            mode.get_name()
                                        )));
                                    }
                                }
                                Ok(targets.len() as i32)
                            }),
                    ),
            ),
    );
}
