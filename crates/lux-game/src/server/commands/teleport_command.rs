//! port: net.minecraft.server.commands.TeleportCommand @26.3

use std::fmt;

use lux_brigadier::arguments::{ArgumentParseError, ArgumentType};
use lux_brigadier::exceptions::built_in_exceptions;
use lux_brigadier::{
    ArgumentBuilder, CommandDispatcher, ImmutableStringReader, StringReader, argument, literal,
};
use lux_core::Vec3;
use lux_core::chat::Component;

use crate::commands::arguments::entity_argument::EntityArgument;
use crate::commands::arguments::selector::entity_selector_parser::EntitySelector;
use crate::commands::command_source_stack::CommandSourceStack;

/// Relative-capable 3D coordinate triple (`~1.5 64 ~-2`).
#[derive(Debug, Clone, Copy)]
pub struct Vec3Coord {
    pub x: (bool, f64),
    pub y: (bool, f64),
    pub z: (bool, f64),
}

impl Vec3Coord {
    pub fn resolve(&self, base: Vec3) -> Vec3 {
        let comp = |(rel, v): (bool, f64), b: f64| if rel { b + v } else { v };
        Vec3::new(
            comp(self.x, base.x),
            comp(self.y, base.y),
            comp(self.z, base.z),
        )
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Vec3Argument;

impl fmt::Display for Vec3Argument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("vec3()")
    }
}

fn parse_coord(reader: &mut StringReader) -> Result<(bool, f64), ArgumentParseError> {
    if !reader.can_read() {
        return Err(ArgumentParseError::Syntax(
            built_in_exceptions()
                .reader_expected_double()
                .create_with_context(reader),
        ));
    }
    let rel = if reader.peek() == '~' {
        reader.skip();
        true
    } else {
        false
    };
    if !reader.can_read() || reader.peek() == ' ' {
        if rel {
            return Ok((true, 0.0));
        }
        return Err(ArgumentParseError::Syntax(
            built_in_exceptions()
                .reader_expected_double()
                .create_with_context(reader),
        ));
    }
    let v = reader.read_double()?;
    Ok((rel, v))
}

impl ArgumentType for Vec3Argument {
    type Output = Vec3Coord;

    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        let x = parse_coord(reader)?;
        reader.expect(' ')?;
        let y = parse_coord(reader)?;
        reader.expect(' ')?;
        let z = parse_coord(reader)?;
        Ok(Vec3Coord { x, y, z })
    }

    fn get_examples(&self) -> Vec<String> {
        vec!["0 0 0".into(), "~ ~ ~".into(), "0.1 -0.5 .9".into()]
    }
}

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    let tp_node = dispatcher.register(
        literal::<CommandSourceStack>("teleport")
            .requires(|s| s.has_permission(2))
            .then(
                argument::<CommandSourceStack, _>("location", Vec3Argument).executes(|ctx| {
                    let coord = *ctx.get_argument::<Vec3Coord>("location");
                    let src = ctx.get_source();
                    let Some(uuid) = src.uuid else {
                        return Ok(0);
                    };
                    let dest = coord.resolve(src.pos);
                    if let Some(rt) = src.runtime() {
                        rt.teleport_player(uuid, dest, src.y_rot, src.x_rot);
                        src.send_success(Component::literal(format!(
                            "Teleported {} to {:.2}, {:.2}, {:.2}",
                            src.name, dest.x, dest.y, dest.z
                        )));
                    }
                    Ok(1)
                }),
            )
            .then(
                argument::<CommandSourceStack, _>("destination", EntityArgument::entity())
                    .executes(|ctx| {
                        let dest_sel = ctx.get_argument::<EntitySelector>("destination");
                        let src = ctx.get_source();
                        let Some(uuid) = src.uuid else {
                            return Ok(0);
                        };
                        let dests = dest_sel.resolve_players(src);
                        let Some(d) = dests.first() else {
                            return Ok(0);
                        };
                        if let Some(rt) = src.runtime() {
                            rt.teleport_player(uuid, d.pos, d.y_rot, d.x_rot);
                            src.send_success(Component::literal(format!(
                                "Teleported {} to {}",
                                src.name, d.name
                            )));
                        }
                        Ok(1)
                    }),
            )
            .then(
                argument::<CommandSourceStack, _>("targets", EntityArgument::entities())
                    .then(
                        argument::<CommandSourceStack, _>("location", Vec3Argument).executes(
                            |ctx| {
                                let sel = ctx.get_argument::<EntitySelector>("targets");
                                let coord = *ctx.get_argument::<Vec3Coord>("location");
                                let src = ctx.get_source();
                                let targets = sel.resolve_players(src);
                                let dest = coord.resolve(src.pos);
                                if let Some(rt) = src.runtime() {
                                    for t in &targets {
                                        if rt.player_dimension(t.uuid) != src.dimension {
                                            rt.teleport_dimension(
                                                t.uuid,
                                                src.dimension.clone(),
                                                dest,
                                            );
                                        } else {
                                            rt.teleport_player(t.uuid, dest, t.y_rot, t.x_rot);
                                        }
                                        src.send_success(Component::literal(format!(
                                            "Teleported {} to {:.2}, {:.2}, {:.2}",
                                            t.name, dest.x, dest.y, dest.z
                                        )));
                                    }
                                }
                                Ok(targets.len() as i32)
                            },
                        ),
                    )
                    .then(
                        argument::<CommandSourceStack, _>("destination", EntityArgument::entity())
                            .executes(|ctx| {
                                let sel = ctx.get_argument::<EntitySelector>("targets");
                                let dest_sel = ctx.get_argument::<EntitySelector>("destination");
                                let src = ctx.get_source();
                                let targets = sel.resolve_players(src);
                                let dests = dest_sel.resolve_players(src);
                                let Some(d) = dests.first() else {
                                    return Ok(0);
                                };
                                if let Some(rt) = src.runtime() {
                                    for t in &targets {
                                        rt.teleport_player(t.uuid, d.pos, d.y_rot, d.x_rot);
                                        src.send_success(Component::literal(format!(
                                            "Teleported {} to {}",
                                            t.name, d.name
                                        )));
                                    }
                                }
                                Ok(targets.len() as i32)
                            }),
                    ),
            ),
    );
    dispatcher.register(literal::<CommandSourceStack>("tp").redirect(tp_node));
}
