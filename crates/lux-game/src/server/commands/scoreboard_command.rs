//! port: net.minecraft.server.commands.ScoreboardCommand @26.3

use lux_brigadier::arguments::{integer, integer_min};
use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::chat::Component;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::play::{self, NumberFormat, ObjectiveRenderType, SetDisplayObjective};

use crate::commands::arguments::extra_arguments::{
    ComponentArgument, ObjectiveArgument, ObjectiveCriteriaArgument, OperationArgument,
    ScoreHolder, ScoreHolderArgument, ScoreOperation, ScoreboardSlotArgument,
};
use crate::commands::command_source_stack::CommandSourceStack;

fn broadcast_pkt<P: lux_protocol::Packet>(src: &CommandSourceStack, pkt: &P) {
    if let Some(rt) = src.runtime()
        && let Ok(frame) = PreparedFrame::new(pkt)
    {
        rt.broadcast_global_packet(frame);
    }
}

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    let objectives = literal::<CommandSourceStack>("objectives")
        .then(literal("list").executes(|ctx| {
            let src: &CommandSourceStack = ctx.get_source();
            let Some(rt) = src.runtime() else {
                return Ok(0);
            };
            let sb = rt.scoreboard().inner.read().expect("sb lock");
            let names = sb.objective_names();
            let count = names.len() as i32;
            src.send_success(Component::literal(format!(
                "There are {count} objective(s): {}",
                names.join(", ")
            )));
            Ok(count)
        }))
        .then(
            literal("add").then(
                argument("objective", ObjectiveArgument).then(
                    argument("criteria", ObjectiveCriteriaArgument)
                        .executes(|ctx| {
                            let name = ctx.get_argument::<String>("objective").clone();
                            let (criteria, render_type) = ctx
                                .get_argument::<(String, ObjectiveRenderType)>("criteria")
                                .clone();
                            let disp = Component::literal(&name);
                            add_objective_impl(ctx.get_source(), name, criteria, disp, render_type)
                        })
                        .then(argument("displayName", ComponentArgument).executes(|ctx| {
                            let name = ctx.get_argument::<String>("objective").clone();
                            let (criteria, render_type) = ctx
                                .get_argument::<(String, ObjectiveRenderType)>("criteria")
                                .clone();
                            let disp = ctx.get_argument::<Component>("displayName").clone();
                            add_objective_impl(ctx.get_source(), name, criteria, disp, render_type)
                        })),
                ),
            ),
        )
        .then(
            literal("remove").then(argument("objective", ObjectiveArgument).executes(|ctx| {
                let name = ctx.get_argument::<String>("objective");
                let src: &CommandSourceStack = ctx.get_source();
                let Some(rt) = src.runtime() else {
                    return Ok(0);
                };
                let mut sb = rt.scoreboard().inner.write().expect("sb lock");
                match sb.remove_objective(name) {
                    Ok(pkts) => {
                        let count = sb.objective_names().len() as i32;
                        drop(sb);
                        for p in pkts {
                            match p {
                                play::Clientbound::SetObjective(o) => broadcast_pkt(src, &o),
                                play::Clientbound::SetDisplayObjective(d) => broadcast_pkt(src, &d),
                                _ => {}
                            }
                        }
                        src.send_success(Component::literal(format!("Removed objective [{name}]")));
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
            literal("setdisplay").then(
                argument("slot", ScoreboardSlotArgument)
                    .executes(|ctx| {
                        let slot = *ctx.get_argument::<play::DisplaySlot>("slot");
                        set_display_impl(ctx.get_source(), slot, None)
                    })
                    .then(argument("objective", ObjectiveArgument).executes(|ctx| {
                        let slot = *ctx.get_argument::<play::DisplaySlot>("slot");
                        let obj = ctx.get_argument::<String>("objective").clone();
                        set_display_impl(ctx.get_source(), slot, Some(obj))
                    })),
            ),
        )
        .then(
            literal("modify").then(
                argument("objective", ObjectiveArgument)
                    .then(literal("displayname").then(
                        argument("displayName", ComponentArgument).executes(|ctx| {
                            let name = ctx.get_argument::<String>("objective");
                            let disp = ctx.get_argument::<Component>("displayName").clone();
                            let src: &CommandSourceStack = ctx.get_source();
                            let Some(rt) = src.runtime() else {
                                return Ok(0);
                            };
                            let mut sb = rt.scoreboard().inner.write().expect("sb lock");
                            let Some(obj) = sb.get_objective_mut(name) else {
                                src.send_failure(Component::literal(format!(
                                    "Unknown objective '{name}'"
                                )));
                                return Ok(0);
                            };
                            obj.display_name = disp;
                            let pkt = obj.to_packet(2);
                            drop(sb);
                            broadcast_pkt(src, &pkt);
                            Ok(1)
                        }),
                    ))
                    .then(
                        literal("rendertype")
                            .then(literal("integer").executes(|ctx| {
                                modify_render(
                                    ctx.get_source(),
                                    ctx.get_argument::<String>("objective"),
                                    ObjectiveRenderType::Integer,
                                )
                            }))
                            .then(literal("hearts").executes(|ctx| {
                                modify_render(
                                    ctx.get_source(),
                                    ctx.get_argument::<String>("objective"),
                                    ObjectiveRenderType::Hearts,
                                )
                            })),
                    )
                    .then(
                        literal("numberformat")
                            .executes(|ctx| {
                                modify_format(
                                    ctx.get_source(),
                                    ctx.get_argument::<String>("objective"),
                                    None,
                                )
                            })
                            .then(literal("blank").executes(|ctx| {
                                modify_format(
                                    ctx.get_source(),
                                    ctx.get_argument::<String>("objective"),
                                    Some(NumberFormat::Blank),
                                )
                            }))
                            .then(literal("fixed").then(
                                argument("component", ComponentArgument).executes(|ctx| {
                                    let c = ctx.get_argument::<Component>("component").clone();
                                    modify_format(
                                        ctx.get_source(),
                                        ctx.get_argument::<String>("objective"),
                                        Some(NumberFormat::Fixed(c)),
                                    )
                                }),
                            )),
                    ),
            ),
        );

    let players = literal::<CommandSourceStack>("players")
        .then(
            literal("list")
                .executes(|ctx| {
                    let src: &CommandSourceStack = ctx.get_source();
                    let Some(rt) = src.runtime() else {
                        return Ok(0);
                    };
                    let sb = rt.scoreboard().inner.read().expect("sb lock");
                    let tracked = sb.tracked_players();
                    src.send_success(Component::literal(format!(
                        "Showing {} tracked entities: {}",
                        tracked.len(),
                        tracked.join(", ")
                    )));
                    Ok(tracked.len() as i32)
                })
                .then(
                    argument("target", ScoreHolderArgument::score_holder()).executes(|ctx| {
                        let holder = ctx.get_argument::<ScoreHolder>("target");
                        let src: &CommandSourceStack = ctx.get_source();
                        let Some(rt) = src.runtime() else {
                            return Ok(0);
                        };
                        let names = holder.resolve_names(src);
                        let sb = rt.scoreboard().inner.read().expect("sb lock");
                        let mut total = 0i32;
                        for n in names {
                            let sc = sb.scores_for_player(&n);
                            total += sc.len() as i32;
                            src.send_success(Component::literal(format!("{n}: {sc:?}")));
                        }
                        Ok(total)
                    }),
                ),
        )
        .then(literal("get").then(
            argument("target", ScoreHolderArgument::score_holder()).then(
                argument("objective", ObjectiveArgument).executes(|ctx| {
                    let holder = ctx.get_argument::<ScoreHolder>("target");
                    let obj = ctx.get_argument::<String>("objective");
                    let src: &CommandSourceStack = ctx.get_source();
                    let Some(rt) = src.runtime() else {
                        return Ok(0);
                    };
                    let names = holder.resolve_names(src);
                    let Some(owner) = names.first() else {
                        return Ok(0);
                    };
                    let sb = rt.scoreboard().inner.read().expect("sb lock");
                    if let Some(val) = sb.get_score(owner, obj) {
                        src.send_success(Component::literal(format!("{owner} has {val} [{obj}]")));
                        Ok(val)
                    } else {
                        src.send_failure(Component::literal(format!(
                            "No score for {owner} on {obj}"
                        )));
                        Ok(0)
                    }
                }),
            ),
        ))
        .then(literal("set").then(
            argument("targets", ScoreHolderArgument::score_holders()).then(
                argument("objective", ObjectiveArgument).then(
                    argument("score", integer()).executes(|ctx| {
                        let holder = ctx.get_argument::<ScoreHolder>("targets");
                        let obj = ctx.get_argument::<String>("objective");
                        let val = *ctx.get_argument::<i32>("score");
                        set_or_add_scores(ctx.get_source(), holder, obj, val, false)
                    }),
                ),
            ),
        ))
        .then(literal("add").then(
            argument("targets", ScoreHolderArgument::score_holders()).then(
                argument("objective", ObjectiveArgument).then(
                    argument("score", integer_min(0)).executes(|ctx| {
                        let holder = ctx.get_argument::<ScoreHolder>("targets");
                        let obj = ctx.get_argument::<String>("objective");
                        let val = *ctx.get_argument::<i32>("score");
                        set_or_add_scores(ctx.get_source(), holder, obj, val, true)
                    }),
                ),
            ),
        ))
        .then(literal("remove").then(
            argument("targets", ScoreHolderArgument::score_holders()).then(
                argument("objective", ObjectiveArgument).then(
                    argument("score", integer_min(0)).executes(|ctx| {
                        let holder = ctx.get_argument::<ScoreHolder>("targets");
                        let obj = ctx.get_argument::<String>("objective");
                        let val = *ctx.get_argument::<i32>("score");
                        set_or_add_scores(ctx.get_source(), holder, obj, -val, true)
                    }),
                ),
            ),
        ))
        .then(
            literal("reset").then(
                argument("targets", ScoreHolderArgument::score_holders())
                    .executes(|ctx| {
                        let holder = ctx.get_argument::<ScoreHolder>("targets");
                        reset_scores(ctx.get_source(), holder, None)
                    })
                    .then(argument("objective", ObjectiveArgument).executes(|ctx| {
                        let holder = ctx.get_argument::<ScoreHolder>("targets");
                        let obj = ctx.get_argument::<String>("objective").clone();
                        reset_scores(ctx.get_source(), holder, Some(obj))
                    })),
            ),
        )
        .then(literal("operation").then(
            argument("targets", ScoreHolderArgument::score_holders()).then(
                argument("targetObjective", ObjectiveArgument).then(
                    argument("operation", OperationArgument).then(
                        argument("source", ScoreHolderArgument::score_holders()).then(
                            argument("sourceObjective", ObjectiveArgument).executes(|ctx| {
                                let targets = ctx.get_argument::<ScoreHolder>("targets");
                                let target_obj = ctx.get_argument::<String>("targetObjective");
                                let op = *ctx.get_argument::<ScoreOperation>("operation");
                                let source_h = ctx.get_argument::<ScoreHolder>("source");
                                let source_obj = ctx.get_argument::<String>("sourceObjective");
                                run_score_operation(
                                    ctx.get_source(),
                                    targets,
                                    target_obj,
                                    op,
                                    source_h,
                                    source_obj,
                                )
                            }),
                        ),
                    ),
                ),
            ),
        ));

    let root = literal::<CommandSourceStack>("scoreboard")
        .requires(|s: &CommandSourceStack| s.has_permission(2))
        .then(objectives)
        .then(players);
    dispatcher.register(root);
}

fn add_objective_impl(
    src: &CommandSourceStack,
    name: String,
    criteria: String,
    disp: Component,
    render_type: ObjectiveRenderType,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let mut sb = rt.scoreboard().inner.write().expect("sb lock");
    match sb.add_objective(name.clone(), criteria, disp, render_type) {
        Ok((_obj, pkt)) => {
            let count = sb.objective_names().len() as i32;
            drop(sb);
            broadcast_pkt(src, &pkt);
            src.send_success(Component::literal(format!(
                "Created new objective [{name}]"
            )));
            Ok(count)
        }
        Err(e) => {
            src.send_failure(Component::literal(e));
            Ok(0)
        }
    }
}

fn set_display_impl(
    src: &CommandSourceStack,
    slot: play::DisplaySlot,
    obj: Option<String>,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let mut sb = rt.scoreboard().inner.write().expect("sb lock");
    match sb.set_display_objective(slot, obj.as_deref()) {
        Ok(pkt) => {
            drop(sb);
            broadcast_pkt(src, &pkt);
            Ok(1)
        }
        Err(e) => {
            src.send_failure(Component::literal(e));
            Ok(0)
        }
    }
}

fn modify_render(
    src: &CommandSourceStack,
    name: &str,
    rt_mode: ObjectiveRenderType,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let mut sb = rt.scoreboard().inner.write().expect("sb lock");
    let Some(obj) = sb.get_objective_mut(name) else {
        return Ok(0);
    };
    obj.render_type = rt_mode;
    let pkt = obj.to_packet(2);
    drop(sb);
    broadcast_pkt(src, &pkt);
    Ok(1)
}

fn modify_format(
    src: &CommandSourceStack,
    name: &str,
    fmt: Option<NumberFormat>,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let mut sb = rt.scoreboard().inner.write().expect("sb lock");
    let Some(obj) = sb.get_objective_mut(name) else {
        return Ok(0);
    };
    obj.number_format = fmt;
    let pkt = obj.to_packet(2);
    drop(sb);
    broadcast_pkt(src, &pkt);
    Ok(1)
}

fn set_or_add_scores(
    src: &CommandSourceStack,
    holder: &ScoreHolder,
    obj: &str,
    val: i32,
    is_add: bool,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let names = holder.resolve_names(src);
    let mut sb = rt.scoreboard().inner.write().expect("sb lock");
    let mut pkts = Vec::new();
    let mut last = val;
    for n in &names {
        let res = if is_add {
            sb.add_score(n, obj, val)
        } else {
            sb.set_score(n, obj, val)
        };
        match res {
            Ok(p) => {
                last = p.score;
                pkts.push(p);
            }
            Err(e) => {
                src.send_failure(Component::literal(e));
                return Ok(0);
            }
        }
    }
    drop(sb);
    for p in pkts {
        broadcast_pkt(src, &p);
    }
    Ok(if names.len() == 1 {
        last
    } else {
        names.len() as i32
    })
}

fn reset_scores(
    src: &CommandSourceStack,
    holder: &ScoreHolder,
    obj: Option<String>,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let names = holder.resolve_names(src);
    let mut sb = rt.scoreboard().inner.write().expect("sb lock");
    let mut pkts = Vec::new();
    for n in &names {
        pkts.push(sb.reset_score(n, obj.as_deref()));
    }
    drop(sb);
    for p in pkts {
        broadcast_pkt(src, &p);
    }
    Ok(names.len() as i32)
}

fn run_score_operation(
    src: &CommandSourceStack,
    targets: &ScoreHolder,
    target_obj: &str,
    op: ScoreOperation,
    source_h: &ScoreHolder,
    source_obj: &str,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let t_names = targets.resolve_names(src);
    let s_names = source_h.resolve_names(src);
    let mut sb = rt.scoreboard().inner.write().expect("sb lock");
    let mut pkts = Vec::new();
    let mut last = 0i32;
    for t in &t_names {
        for s in &s_names {
            let tv = sb.get_score(t, target_obj).unwrap_or(0);
            let sv = sb.get_score(s, source_obj).unwrap_or(0);
            match op {
                ScoreOperation::Swap => {
                    if let Ok(p1) = sb.set_score(t, target_obj, sv) {
                        pkts.push(p1);
                    }
                    if let Ok(p2) = sb.set_score(s, source_obj, tv) {
                        pkts.push(p2);
                    }
                    last = sv;
                }
                _ => {
                    let nv = match op {
                        ScoreOperation::Assign => sv,
                        ScoreOperation::Add => tv.wrapping_add(sv),
                        ScoreOperation::Subtract => tv.wrapping_sub(sv),
                        ScoreOperation::Multiply => tv.wrapping_mul(sv),
                        ScoreOperation::Divide => {
                            if sv == 0 {
                                tv
                            } else {
                                tv.checked_div_euclid(sv).unwrap_or(tv)
                            }
                        }
                        ScoreOperation::Modulo => {
                            if sv == 0 {
                                tv
                            } else {
                                tv.checked_rem_euclid(sv).unwrap_or(0)
                            }
                        }
                        ScoreOperation::Min => tv.min(sv),
                        ScoreOperation::Max => tv.max(sv),
                        ScoreOperation::Swap => unreachable!(),
                    };
                    if let Ok(p) = sb.set_score(t, target_obj, nv) {
                        pkts.push(p);
                    }
                    last = nv;
                }
            }
        }
    }
    drop(sb);
    for p in pkts {
        broadcast_pkt(src, &p);
    }
    let _ = SetDisplayObjective {
        slot: play::DisplaySlot::Sidebar,
        objective_name: String::new(),
    };
    Ok(if t_names.len() == 1 {
        last
    } else {
        t_names.len() as i32
    })
}
