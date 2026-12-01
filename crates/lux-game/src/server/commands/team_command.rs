//! port: net.minecraft.server.commands.TeamCommand @26.3

use lux_brigadier::arguments::bool_arg;
use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::chat::Component;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::play::{TeamCollisionRule, TeamColor, TeamVisibility};

use crate::commands::arguments::extra_arguments::{
    ComponentArgument, ScoreHolder, ScoreHolderArgument, TeamArgument, TeamColorArgument,
};
use crate::commands::command_source_stack::CommandSourceStack;

fn broadcast<P: lux_protocol::Packet>(src: &CommandSourceStack, pkt: &P) {
    if let Some(rt) = src.runtime()
        && let Ok(frame) = PreparedFrame::new(pkt)
    {
        rt.broadcast_global_packet(frame);
    }
}

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    let modify =
        literal::<CommandSourceStack>("modify").then(
            argument("team", TeamArgument)
                .then(literal("displayName").then(
                    argument("displayName", ComponentArgument).executes(|ctx| {
                        let team = ctx.get_argument::<String>("team");
                        let val = ctx.get_argument::<Component>("displayName").clone();
                        modify_team(ctx.get_source(), team, |t| t.display_name = val)
                    }),
                ))
                .then(
                    literal("color").then(argument("value", TeamColorArgument).executes(|ctx| {
                        let team = ctx.get_argument::<String>("team");
                        let val = *ctx.get_argument::<Option<TeamColor>>("value");
                        modify_team(ctx.get_source(), team, |t| t.color = val)
                    })),
                )
                .then(
                    literal("friendlyFire").then(argument("allowed", bool_arg()).executes(|ctx| {
                        let team = ctx.get_argument::<String>("team");
                        let val = *ctx.get_argument::<bool>("allowed");
                        modify_team(ctx.get_source(), team, |t| t.allow_friendly_fire = val)
                    })),
                )
                .then(literal("seeFriendlyInvisibles").then(
                    argument("allowed", bool_arg()).executes(|ctx| {
                        let team = ctx.get_argument::<String>("team");
                        let val = *ctx.get_argument::<bool>("allowed");
                        modify_team(ctx.get_source(), team, |t| t.see_friendly_invisibles = val)
                    }),
                ))
                .then(
                    literal("nametagVisibility")
                        .then(literal("never").executes(|ctx| {
                            modify_team(ctx.get_source(), ctx.get_argument::<String>("team"), |t| {
                                t.nametag_visibility = TeamVisibility::Never;
                            })
                        }))
                        .then(literal("always").executes(|ctx| {
                            modify_team(ctx.get_source(), ctx.get_argument::<String>("team"), |t| {
                                t.nametag_visibility = TeamVisibility::Always;
                            })
                        }))
                        .then(literal("hideForOtherTeams").executes(|ctx| {
                            modify_team(ctx.get_source(), ctx.get_argument::<String>("team"), |t| {
                                t.nametag_visibility = TeamVisibility::HideForOtherTeams;
                            })
                        }))
                        .then(literal("hideForOwnTeam").executes(|ctx| {
                            modify_team(ctx.get_source(), ctx.get_argument::<String>("team"), |t| {
                                t.nametag_visibility = TeamVisibility::HideForOwnTeam;
                            })
                        })),
                )
                .then(
                    literal("collisionRule")
                        .then(literal("never").executes(|ctx| {
                            modify_team(ctx.get_source(), ctx.get_argument::<String>("team"), |t| {
                                t.collision_rule = TeamCollisionRule::Never;
                            })
                        }))
                        .then(literal("always").executes(|ctx| {
                            modify_team(ctx.get_source(), ctx.get_argument::<String>("team"), |t| {
                                t.collision_rule = TeamCollisionRule::Always;
                            })
                        }))
                        .then(literal("pushOtherTeams").executes(|ctx| {
                            modify_team(ctx.get_source(), ctx.get_argument::<String>("team"), |t| {
                                t.collision_rule = TeamCollisionRule::PushOtherTeams;
                            })
                        }))
                        .then(literal("pushOwnTeam").executes(|ctx| {
                            modify_team(ctx.get_source(), ctx.get_argument::<String>("team"), |t| {
                                t.collision_rule = TeamCollisionRule::PushOwnTeam;
                            })
                        })),
                )
                .then(
                    literal("prefix").then(argument("prefix", ComponentArgument).executes(|ctx| {
                        let team = ctx.get_argument::<String>("team");
                        let val = ctx.get_argument::<Component>("prefix").clone();
                        modify_team(ctx.get_source(), team, |t| t.player_prefix = val)
                    })),
                )
                .then(
                    literal("suffix").then(argument("suffix", ComponentArgument).executes(|ctx| {
                        let team = ctx.get_argument::<String>("team");
                        let val = ctx.get_argument::<Component>("suffix").clone();
                        modify_team(ctx.get_source(), team, |t| t.player_suffix = val)
                    })),
                ),
        );

    let root = literal::<CommandSourceStack>("team")
        .requires(|s: &CommandSourceStack| s.has_permission(2))
        .then(
            literal("list")
                .executes(|ctx| {
                    let src: &CommandSourceStack = ctx.get_source();
                    let Some(rt) = src.runtime() else {
                        return Ok(0);
                    };
                    let sb = rt.scoreboard().inner.read().expect("sb lock");
                    let names = sb.team_names();
                    src.send_success(Component::literal(format!(
                        "There are {} team(s): {}",
                        names.len(),
                        names.join(", ")
                    )));
                    Ok(names.len() as i32)
                })
                .then(argument("team", TeamArgument).executes(|ctx| {
                    let name = ctx.get_argument::<String>("team");
                    let src: &CommandSourceStack = ctx.get_source();
                    let Some(rt) = src.runtime() else {
                        return Ok(0);
                    };
                    let sb = rt.scoreboard().inner.read().expect("sb lock");
                    let Some(t) = sb.get_team(name) else {
                        return Ok(0);
                    };
                    let count = t.players.len() as i32;
                    let members: Vec<_> = t.players.iter().cloned().collect();
                    src.send_success(Component::literal(format!(
                        "Team [{name}] has {count} member(s): {}",
                        members.join(", ")
                    )));
                    Ok(count)
                })),
        )
        .then(
            literal("add").then(
                argument("team", TeamArgument)
                    .executes(|ctx| {
                        add_team_impl(
                            ctx.get_source(),
                            ctx.get_argument::<String>("team").clone(),
                            None,
                        )
                    })
                    .then(argument("displayName", ComponentArgument).executes(|ctx| {
                        add_team_impl(
                            ctx.get_source(),
                            ctx.get_argument::<String>("team").clone(),
                            Some(ctx.get_argument::<Component>("displayName").clone()),
                        )
                    })),
            ),
        )
        .then(
            literal("remove").then(argument("team", TeamArgument).executes(|ctx| {
                let name = ctx.get_argument::<String>("team");
                let src: &CommandSourceStack = ctx.get_source();
                let Some(rt) = src.runtime() else {
                    return Ok(0);
                };
                let mut sb = rt.scoreboard().inner.write().expect("sb lock");
                match sb.remove_team(name) {
                    Ok(pkt) => {
                        drop(sb);
                        broadcast(src, &pkt);
                        src.send_success(Component::literal(format!("Removed team [{name}]")));
                        Ok(1)
                    }
                    Err(e) => {
                        src.send_failure(Component::literal(e));
                        Ok(0)
                    }
                }
            })),
        )
        .then(
            literal("empty").then(argument("team", TeamArgument).executes(|ctx| {
                let name = ctx.get_argument::<String>("team");
                let src: &CommandSourceStack = ctx.get_source();
                let Some(rt) = src.runtime() else {
                    return Ok(0);
                };
                let mut sb = rt.scoreboard().inner.write().expect("sb lock");
                match sb.empty_team(name) {
                    Ok(pkt) => {
                        let count = pkt.players.len() as i32;
                        drop(sb);
                        if count > 0 {
                            broadcast(src, &pkt);
                        }
                        Ok(count)
                    }
                    Err(e) => {
                        src.send_failure(Component::literal(e));
                        Ok(0)
                    }
                }
            })),
        )
        .then(
            literal("join").then(
                argument("team", TeamArgument)
                    .executes(|ctx| {
                        let name = ctx.get_argument::<String>("team");
                        let src: &CommandSourceStack = ctx.get_source();
                        let me = ScoreHolder::Name(src.name.clone());
                        join_team(src, name, &me)
                    })
                    .then(
                        argument("members", ScoreHolderArgument::score_holders()).executes(|ctx| {
                            let name = ctx.get_argument::<String>("team");
                            let members = ctx.get_argument::<ScoreHolder>("members");
                            join_team(ctx.get_source(), name, members)
                        }),
                    ),
            ),
        )
        .then(literal("leave").then(
            argument("members", ScoreHolderArgument::score_holders()).executes(|ctx| {
                let members = ctx.get_argument::<ScoreHolder>("members");
                let src: &CommandSourceStack = ctx.get_source();
                let Some(rt) = src.runtime() else {
                    return Ok(0);
                };
                let names = members.resolve_names(src);
                let mut sb = rt.scoreboard().inner.write().expect("sb lock");
                let mut pkts = Vec::new();
                let mut count = 0i32;
                for m in &names {
                    if let Some(p) = sb.remove_player_from_team(m) {
                        pkts.push(p);
                        count += 1;
                    }
                }
                drop(sb);
                for p in pkts {
                    broadcast(src, &p);
                }
                Ok(count)
            }),
        ))
        .then(modify);

    dispatcher.register(root);
}

fn add_team_impl(
    src: &CommandSourceStack,
    name: String,
    disp: Option<Component>,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let mut sb = rt.scoreboard().inner.write().expect("sb lock");
    match sb.add_team(name.clone()) {
        Ok(mut pkt) => {
            if let Some(d) = disp
                && let Some(t) = sb.get_team_mut(&name)
            {
                t.display_name = d;
                pkt = t.to_add_or_modify_packet(true);
            }
            drop(sb);
            broadcast(src, &pkt);
            src.send_success(Component::literal(format!("Created team [{name}]")));
            Ok(1)
        }
        Err(e) => {
            src.send_failure(Component::literal(e));
            Ok(0)
        }
    }
}

fn join_team(
    src: &CommandSourceStack,
    team_name: &str,
    members: &ScoreHolder,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let names = members.resolve_names(src);
    let mut sb = rt.scoreboard().inner.write().expect("sb lock");
    let mut pkts = Vec::new();
    for m in &names {
        match sb.add_player_to_team(m, team_name) {
            Ok(p) => pkts.extend(p),
            Err(e) => {
                src.send_failure(Component::literal(e));
                return Ok(0);
            }
        }
    }
    drop(sb);
    for p in pkts {
        broadcast(src, &p);
    }
    Ok(names.len() as i32)
}

fn modify_team(
    src: &CommandSourceStack,
    name: &str,
    f: impl FnOnce(&mut crate::world::scores::scoreboard::PlayerTeam),
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let mut sb = rt.scoreboard().inner.write().expect("sb lock");
    let Some(t) = sb.get_team_mut(name) else {
        src.send_failure(Component::literal(format!("Unknown team '{name}'")));
        return Ok(0);
    };
    f(t);
    let pkt = t.to_add_or_modify_packet(false);
    drop(sb);
    broadcast(src, &pkt);
    Ok(1)
}
