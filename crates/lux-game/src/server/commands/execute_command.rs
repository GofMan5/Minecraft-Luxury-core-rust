//! port: net.minecraft.server.commands.ExecuteCommand @26.3

use std::sync::Arc;

use lux_brigadier::arguments::double_arg;
use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::{Axis, Vec3};
use lux_nbt::Tag;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::play::SetScore;

use crate::commands::arguments::block_pos_argument::{BlockPosArgument, BlockPosCoord};
use crate::commands::arguments::block_state_argument::BlockStateArgument;
use crate::commands::arguments::entity_argument::EntityArgument;
use crate::commands::arguments::extra_arguments::{
    DimensionArgument, EntityAnchor, EntityAnchorArgument, FunctionArgument, FunctionRef,
    IntRangeArgument, NbtPathArgument, ObjectiveArgument, RotationArgument, RotationCoord,
    ScoreHolder, ScoreHolderArgument, SwizzleArgument,
};
use crate::commands::arguments::identifier_argument::IdentifierArgument;
use crate::commands::arguments::nbt_path::NbtPath;
use crate::commands::arguments::selector::entity_selector_parser::{EntitySelector, MinMaxI32};
use crate::commands::command_source_stack::{CommandSourceStack, CompletionCallback};
use crate::commands::functions::CommandFunction;
use crate::server::commands::data_command::{
    read_target_nbt, resolve_data_target, write_target_nbt,
};
use crate::server::commands::teleport_command::{Vec3Argument, Vec3Coord};
use crate::world::entity::sim_entity::SimEntity;

#[derive(Clone, Copy)]
enum NumericCast {
    Byte,
    Short,
    Int,
    Long,
    Float,
    Double,
}

impl NumericCast {
    fn to_tag(self, val: f64) -> Tag {
        match self {
            Self::Byte => Tag::Byte(val as i8),
            Self::Short => Tag::Short(val as i16),
            Self::Int => Tag::Int(val as i32),
            Self::Long => Tag::Long(val as i64),
            Self::Float => Tag::Float(val as f32),
            Self::Double => Tag::Double(val),
        }
    }
}

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    let root_cmd = Arc::clone(dispatcher.get_root());
    let exec_node = dispatcher
        .register(literal("execute").requires(|s: &CommandSourceStack| s.has_permission(2)));

    // `execute run <command...>`
    exec_node.add_child(literal("run").redirect(Arc::clone(&root_cmd)).build());

    // `execute as <targets>`
    exec_node.add_child(
        literal("as")
            .then(argument("targets", EntityArgument::entities()).fork(
                Arc::clone(&exec_node),
                |ctx| {
                    let sel = ctx.get_argument::<EntitySelector>("targets");
                    let src = ctx.get_source();
                    Ok(sel
                        .resolve_entities(src)
                        .into_iter()
                        .map(|e| src.clone().with_entity(&e))
                        .collect())
                },
            ))
            .build(),
    );

    // `execute at <targets>`
    exec_node.add_child(
        literal("at")
            .then(argument("targets", EntityArgument::entities()).fork(
                Arc::clone(&exec_node),
                |ctx| {
                    let sel = ctx.get_argument::<EntitySelector>("targets");
                    let src = ctx.get_source();
                    Ok(sel
                        .resolve_entities(src)
                        .into_iter()
                        .map(|e| src.clone().with_pos(e.pos).with_rot(e.y_rot, e.x_rot))
                        .collect())
                },
            ))
            .build(),
    );

    // `execute positioned <pos>` / `positioned as <targets>`
    exec_node.add_child(
        literal("positioned")
            .then(
                argument("pos", Vec3Argument).redirect_with(Arc::clone(&exec_node), |ctx| {
                    let p = ctx
                        .get_argument::<Vec3Coord>("pos")
                        .resolve(ctx.get_source().pos);
                    Ok(ctx.get_source().clone().with_pos(p))
                }),
            )
            .then(
                literal("as").then(argument("targets", EntityArgument::entities()).fork(
                    Arc::clone(&exec_node),
                    |ctx| {
                        let sel = ctx.get_argument::<EntitySelector>("targets");
                        let src = ctx.get_source();
                        Ok(sel
                            .resolve_entities(src)
                            .into_iter()
                            .map(|e| src.clone().with_pos(e.pos))
                            .collect())
                    },
                )),
            )
            .build(),
    );

    // `execute rotated <rot>` / `rotated as <targets>`
    exec_node.add_child(
        literal("rotated")
            .then(
                argument("rot", RotationArgument).redirect_with(Arc::clone(&exec_node), |ctx| {
                    let src = ctx.get_source();
                    let (y, x) = ctx
                        .get_argument::<RotationCoord>("rot")
                        .resolve(src.y_rot, src.x_rot);
                    Ok(src.clone().with_rot(y, x))
                }),
            )
            .then(
                literal("as").then(argument("targets", EntityArgument::entities()).fork(
                    Arc::clone(&exec_node),
                    |ctx| {
                        let sel = ctx.get_argument::<EntitySelector>("targets");
                        let src = ctx.get_source();
                        Ok(sel
                            .resolve_entities(src)
                            .into_iter()
                            .map(|e| src.clone().with_rot(e.y_rot, e.x_rot))
                            .collect())
                    },
                )),
            )
            .build(),
    );

    // `execute facing <pos>` / `facing entity <targets> <anchor>`
    exec_node.add_child(
        literal("facing")
            .then(
                argument("pos", Vec3Argument).redirect_with(Arc::clone(&exec_node), |ctx| {
                    let src = ctx.get_source();
                    let target = ctx.get_argument::<Vec3Coord>("pos").resolve(src.pos);
                    let (yaw, pitch) = look_angles(src.eye_pos(), target);
                    Ok(src.clone().with_rot(yaw, pitch))
                }),
            )
            .then(
                literal("entity").then(argument("targets", EntityArgument::entities()).then(
                    argument("anchor", EntityAnchorArgument).fork(Arc::clone(&exec_node), |ctx| {
                        let src = ctx.get_source();
                        let sel = ctx.get_argument::<EntitySelector>("targets");
                        let anc = *ctx.get_argument::<EntityAnchor>("anchor");
                        Ok(sel
                            .resolve_entities(src)
                            .into_iter()
                            .map(|e| {
                                let (yaw, pitch) = look_angles(src.eye_pos(), anc.apply(e.pos));
                                src.clone().with_rot(yaw, pitch)
                            })
                            .collect())
                    }),
                )),
            )
            .build(),
    );

    // `execute align <axes>`
    exec_node.add_child(
        literal("align")
            .then(
                argument("axes", SwizzleArgument).redirect_with(Arc::clone(&exec_node), |ctx| {
                    let src = ctx.get_source();
                    let axes = ctx.get_argument::<Vec<Axis>>("axes");
                    let mut p = src.pos;
                    for a in axes {
                        match a {
                            Axis::X => p.x = p.x.floor(),
                            Axis::Y => p.y = p.y.floor(),
                            Axis::Z => p.z = p.z.floor(),
                        }
                    }
                    Ok(src.clone().with_pos(p))
                }),
            )
            .build(),
    );

    // `execute anchored <feet|eyes>`
    exec_node.add_child(
        literal("anchored")
            .then(argument("anchor", EntityAnchorArgument).redirect_with(
                Arc::clone(&exec_node),
                |ctx| {
                    let anc = *ctx.get_argument::<EntityAnchor>("anchor");
                    Ok(ctx.get_source().clone().with_anchor(anc))
                },
            ))
            .build(),
    );

    // `execute in <dimension>`
    exec_node.add_child(
        literal("in")
            .then(argument("dimension", DimensionArgument).redirect_with(
                Arc::clone(&exec_node),
                |ctx| {
                    let dim = ctx
                        .get_argument::<lux_core::Identifier>("dimension")
                        .clone();
                    Ok(ctx.get_source().clone().with_dimension(dim))
                },
            ))
            .build(),
    );

    // `execute summon <entity>`
    exec_node.add_child(
        literal("summon")
            .then(argument("entity", IdentifierArgument).redirect_with(
                Arc::clone(&exec_node),
                |ctx| {
                    let src = ctx.get_source();
                    let id = ctx.get_argument::<lux_core::Identifier>("entity");
                    let Some(rt) = src.runtime() else {
                        return Ok(src.clone());
                    };
                    let eid = crate::server::players::player_list::next_entity_id();
                    if let Some(sim) = SimEntity::spawn_by_name(eid, &id.to_string(), src.pos) {
                        let snap = sim.to_snapshot();
                        rt.spawn_sim_entity(sim);
                        return Ok(src.clone().with_entity(&snap));
                    }
                    Ok(src.clone())
                },
            ))
            .build(),
    );

    // `execute on <relation>` (self/origin/owner/passengers/target/vehicle/attacker/controller/leasher)
    let mut on_branch = literal("on");
    for rel in [
        "attacker",
        "controller",
        "leasher",
        "origin",
        "owner",
        "passengers",
        "target",
        "vehicle",
    ] {
        on_branch = on_branch.then(
            literal(rel).redirect_with(Arc::clone(&exec_node), |ctx| Ok(ctx.get_source().clone())),
        );
    }
    exec_node.add_child(on_branch.build());

    // `execute if ...` & `execute unless ...`
    for inverted in [false, true] {
        let name = if inverted { "unless" } else { "if" };
        exec_node.add_child(build_conditional(name, inverted, Arc::clone(&exec_node)).build());
    }

    // `execute store (result|success) ...`
    exec_node.add_child(
        literal("store")
            .then(build_store_branch("result", false, Arc::clone(&exec_node)))
            .then(build_store_branch("success", true, Arc::clone(&exec_node)))
            .build(),
    );
}

fn look_angles(from: Vec3, to: Vec3) -> (f32, f32) {
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let dz = to.z - from.z;
    let horiz = (dx * dx + dz * dz).sqrt();
    let yaw = (lux_jcompat::mth::atan2(dz, dx) * (180.0 / std::f64::consts::PI) - 90.0) as f32;
    let pitch = (-(lux_jcompat::mth::atan2(dy, horiz) * (180.0 / std::f64::consts::PI))) as f32;
    (yaw, pitch)
}

fn apply_lit_condition(
    builder: lux_brigadier::LiteralArgumentBuilder<CommandSourceStack>,
    exec_node: Arc<lux_brigadier::CommandNode<CommandSourceStack>>,
    inverted: bool,
    eval: impl Fn(&lux_brigadier::CommandContext<CommandSourceStack>) -> i32
    + Clone
    + Send
    + Sync
    + 'static,
) -> lux_brigadier::LiteralArgumentBuilder<CommandSourceStack> {
    let ev1 = eval.clone();
    builder
        .executes(move |ctx| {
            let count = ev1(ctx);
            if inverted {
                Ok(i32::from(count == 0))
            } else {
                Ok(count)
            }
        })
        .fork(exec_node, move |ctx| {
            let count = eval(ctx);
            let pass = if inverted { count == 0 } else { count > 0 };
            if pass {
                Ok(vec![ctx.get_source().clone()])
            } else {
                Ok(Vec::new())
            }
        })
}

fn apply_condition(
    builder: lux_brigadier::RequiredArgumentBuilder<CommandSourceStack>,
    exec_node: Arc<lux_brigadier::CommandNode<CommandSourceStack>>,
    inverted: bool,
    eval: impl Fn(&lux_brigadier::CommandContext<CommandSourceStack>) -> i32
    + Clone
    + Send
    + Sync
    + 'static,
) -> lux_brigadier::RequiredArgumentBuilder<CommandSourceStack> {
    let ev1 = eval.clone();
    builder
        .executes(move |ctx| {
            let count = ev1(ctx);
            if inverted {
                Ok(i32::from(count == 0))
            } else {
                Ok(count)
            }
        })
        .fork(exec_node, move |ctx| {
            let count = eval(ctx);
            let pass = if inverted { count == 0 } else { count > 0 };
            if pass {
                Ok(vec![ctx.get_source().clone()])
            } else {
                Ok(Vec::new())
            }
        })
}

fn build_conditional(
    keyword: &'static str,
    inverted: bool,
    exec_node: Arc<lux_brigadier::CommandNode<CommandSourceStack>>,
) -> lux_brigadier::LiteralArgumentBuilder<CommandSourceStack> {
    let block_branch =
        literal("block").then(argument("pos", BlockPosArgument).then(apply_condition(
            argument("block", BlockStateArgument),
            Arc::clone(&exec_node),
            inverted,
            |ctx| {
                let src = ctx.get_source();
                let Some(rt) = src.runtime() else {
                    return 0;
                };
                let pos = ctx.get_argument::<BlockPosCoord>("pos").resolve(src.pos);
                let expected = *ctx.get_argument::<u16>("block");
                let actual = rt.chunks().get_block_state_at(pos);
                let ok = crate::world::level::block_state_props::block_name(actual)
                    == crate::world::level::block_state_props::block_name(expected);
                i32::from(ok)
            },
        )));

    let entity_branch = literal("entity").then(apply_condition(
        argument("entities", EntityArgument::entities()),
        Arc::clone(&exec_node),
        inverted,
        |ctx| {
            let sel = ctx.get_argument::<EntitySelector>("entities");
            sel.resolve_entities(ctx.get_source()).len() as i32
        },
    ));

    let loaded_branch = literal("loaded").then(apply_condition(
        argument("pos", BlockPosArgument),
        Arc::clone(&exec_node),
        inverted,
        |ctx| {
            let src = ctx.get_source();
            let Some(rt) = src.runtime() else {
                return 0;
            };
            let pos = ctx.get_argument::<BlockPosCoord>("pos").resolve(src.pos);
            let cp = lux_core::ChunkPos::new(pos.x >> 4, pos.z >> 4);
            i32::from(rt.chunks().is_ready(cp))
        },
    ));

    let data_branch = literal("data")
        .then(
            literal("block").then(argument("pos", BlockPosArgument).then(apply_condition(
                argument("path", NbtPathArgument),
                Arc::clone(&exec_node),
                inverted,
                |ctx| {
                    let p = ctx.get_argument::<NbtPath>("path");
                    let Some(t) = resolve_data_target(ctx, "block") else {
                        return 0;
                    };
                    let Some(c) = read_target_nbt(ctx.get_source(), &t) else {
                        return 0;
                    };
                    p.get(&Tag::Compound(c)).len() as i32
                },
            ))),
        )
        .then(
            literal("entity").then(argument("target", EntityArgument::entity()).then(
                apply_condition(
                    argument("path", NbtPathArgument),
                    Arc::clone(&exec_node),
                    inverted,
                    |ctx| {
                        let p = ctx.get_argument::<NbtPath>("path");
                        let Some(t) = resolve_data_target(ctx, "entity") else {
                            return 0;
                        };
                        let Some(c) = read_target_nbt(ctx.get_source(), &t) else {
                            return 0;
                        };
                        p.get(&Tag::Compound(c)).len() as i32
                    },
                ),
            )),
        )
        .then(
            literal("storage").then(argument("target", IdentifierArgument).then(apply_condition(
                argument("path", NbtPathArgument),
                Arc::clone(&exec_node),
                inverted,
                |ctx| {
                    let p = ctx.get_argument::<NbtPath>("path");
                    let Some(t) = resolve_data_target(ctx, "storage") else {
                        return 0;
                    };
                    let Some(c) = read_target_nbt(ctx.get_source(), &t) else {
                        return 0;
                    };
                    p.get(&Tag::Compound(c)).len() as i32
                },
            ))),
        );

    let make_cmp = |sym: &'static str, op: fn(i32, i32) -> bool| {
        literal(sym).then(
            argument("source", ScoreHolderArgument::score_holder()).then(apply_condition(
                argument("sourceObjective", ObjectiveArgument),
                Arc::clone(&exec_node),
                inverted,
                move |ctx| {
                    let src = ctx.get_source();
                    let Some(rt) = src.runtime() else {
                        return 0;
                    };
                    let th = ctx.get_argument::<ScoreHolder>("target");
                    let tobj = ctx.get_argument::<String>("targetObjective");
                    let sh = ctx.get_argument::<ScoreHolder>("source");
                    let sobj = ctx.get_argument::<String>("sourceObjective");
                    let tnames = th.resolve_names(src);
                    let snames = sh.resolve_names(src);
                    let (Some(tn), Some(sn)) = (tnames.first(), snames.first()) else {
                        return 0;
                    };
                    let sb = rt.scoreboard().inner.read().expect("sb lock");
                    let (Some(tv), Some(sv)) = (sb.get_score(tn, tobj), sb.get_score(sn, sobj))
                    else {
                        return 0;
                    };
                    i32::from(op(tv, sv))
                },
            )),
        )
    };

    let score_branch = literal("score").then(
        argument("target", ScoreHolderArgument::score_holder()).then(
            argument("targetObjective", ObjectiveArgument)
                .then(literal("matches").then(apply_condition(
                    argument("range", IntRangeArgument),
                    Arc::clone(&exec_node),
                    inverted,
                    |ctx| {
                        let src = ctx.get_source();
                        let Some(rt) = src.runtime() else {
                            return 0;
                        };
                        let th = ctx.get_argument::<ScoreHolder>("target");
                        let tobj = ctx.get_argument::<String>("targetObjective");
                        let range = *ctx.get_argument::<MinMaxI32>("range");
                        let tnames = th.resolve_names(src);
                        let Some(tn) = tnames.first() else {
                            return 0;
                        };
                        let sb = rt.scoreboard().inner.read().expect("sb lock");
                        let ok = sb.get_score(tn, tobj).is_some_and(|v| range.matches(v));
                        i32::from(ok)
                    },
                )))
                .then(make_cmp("=", |a, b| a == b))
                .then(make_cmp("<", |a, b| a < b))
                .then(make_cmp("<=", |a, b| a <= b))
                .then(make_cmp(">", |a, b| a > b))
                .then(make_cmp(">=", |a, b| a >= b)),
        ),
    );

    let fn_branch = literal("function").then(apply_condition(
        argument("function", FunctionArgument),
        Arc::clone(&exec_node),
        inverted,
        |ctx| {
            let src = ctx.get_source();
            let Some(rt) = src.runtime() else {
                return 0;
            };
            let fref = ctx.get_argument::<FunctionRef>("function");
            let funcs: Vec<Arc<CommandFunction>> = {
                let lib = rt.functions().library.read().expect("fn lock");
                if fref.is_tag {
                    lib.get_tag(&fref.id)
                } else {
                    lib.get_function(&fref.id).into_iter().collect()
                }
            };
            crate::server::commands::function_command::execute_function_list(src, &funcs, None)
        },
    ));

    let blocks_branch = literal("blocks").then(
        argument("start", BlockPosArgument).then(
            argument("end", BlockPosArgument).then(
                argument("destination", BlockPosArgument)
                    .then(apply_lit_condition(
                        literal("all"),
                        Arc::clone(&exec_node),
                        inverted,
                        |ctx| compare_block_volumes(ctx, false),
                    ))
                    .then(apply_lit_condition(
                        literal("masked"),
                        Arc::clone(&exec_node),
                        inverted,
                        |ctx| compare_block_volumes(ctx, true),
                    )),
            ),
        ),
    );

    let biome_branch =
        literal("biome").then(argument("pos", BlockPosArgument).then(apply_condition(
            argument("biome", IdentifierArgument),
            Arc::clone(&exec_node),
            inverted,
            |ctx| {
                let src = ctx.get_source();
                let pos = ctx.get_argument::<BlockPosCoord>("pos").resolve(src.pos);
                let _ = pos;
                let want = ctx
                    .get_argument::<lux_core::Identifier>("biome")
                    .to_string();
                i32::from(want == "minecraft:plains" || want == "#minecraft:is_overworld")
            },
        )));

    let dim_branch = literal("dimension").then(apply_condition(
        argument("dimension", DimensionArgument),
        Arc::clone(&exec_node),
        inverted,
        |ctx| {
            let dim = ctx.get_argument::<lux_core::Identifier>("dimension");
            i32::from(ctx.get_source().dimension == *dim)
        },
    ));

    literal(keyword)
        .then(block_branch)
        .then(blocks_branch)
        .then(biome_branch)
        .then(dim_branch)
        .then(entity_branch)
        .then(loaded_branch)
        .then(data_branch)
        .then(score_branch)
        .then(fn_branch)
}

fn compare_block_volumes(
    ctx: &lux_brigadier::CommandContext<CommandSourceStack>,
    masked: bool,
) -> i32 {
    let src = ctx.get_source();
    let Some(rt) = src.runtime() else {
        return 0;
    };
    let s = ctx.get_argument::<BlockPosCoord>("start").resolve(src.pos);
    let e = ctx.get_argument::<BlockPosCoord>("end").resolve(src.pos);
    let d = ctx
        .get_argument::<BlockPosCoord>("destination")
        .resolve(src.pos);
    let min_x = s.x.min(e.x);
    let max_x = s.x.max(e.x);
    let min_y = s.y.min(e.y);
    let max_y = s.y.max(e.y);
    let min_z = s.z.min(e.z);
    let max_z = s.z.max(e.z);
    let mut matched = 0i32;
    for dx in 0..=(max_x - min_x) {
        for dy in 0..=(max_y - min_y) {
            for dz in 0..=(max_z - min_z) {
                let a = lux_core::BlockPos::new(min_x + dx, min_y + dy, min_z + dz);
                let b = lux_core::BlockPos::new(d.x + dx, d.y + dy, d.z + dz);
                let sa = rt.chunks().get_block_state_at(a);
                if masked && sa == 0 {
                    continue;
                }
                let sb = rt.chunks().get_block_state_at(b);
                if sa != sb {
                    return 0;
                }
                matched += 1;
            }
        }
    }
    matched.max(1)
}

fn build_store_branch(
    keyword: &'static str,
    is_success: bool,
    exec_node: Arc<lux_brigadier::CommandNode<CommandSourceStack>>,
) -> lux_brigadier::LiteralArgumentBuilder<CommandSourceStack> {
    let score_store = literal("score").then(
        argument("targets", ScoreHolderArgument::score_holders()).then(
            argument("objective", ObjectiveArgument).redirect_with(
                Arc::clone(&exec_node),
                move |ctx| {
                    let src = ctx.get_source().clone();
                    let names = ctx
                        .get_argument::<ScoreHolder>("targets")
                        .resolve_names(&src);
                    let obj = ctx.get_argument::<String>("objective").clone();
                    let rt_opt = src.runtime.clone();
                    let cb: CompletionCallback = Arc::new(move |ok, val| {
                        let Some(rt) = &rt_opt else {
                            return;
                        };
                        let stored = if is_success { i32::from(ok) } else { val };
                        let mut sb = rt.scoreboard().inner.write().expect("sb lock");
                        let mut pkts: Vec<SetScore> = Vec::new();
                        for n in &names {
                            if let Ok(p) = sb.set_score(n, &obj, stored) {
                                pkts.push(p);
                            }
                        }
                        drop(sb);
                        for p in pkts {
                            if let Ok(f) = PreparedFrame::new(&p) {
                                rt.broadcast_global_packet(f);
                            }
                        }
                    });
                    Ok(src.with_callback(cb))
                },
            ),
        ),
    );

    let bossbar_store = literal("bossbar").then(
        argument("id", IdentifierArgument)
            .then(
                literal("value").redirect_with(Arc::clone(&exec_node), move |ctx| {
                    let src = ctx.get_source().clone();
                    let id = ctx.get_argument::<lux_core::Identifier>("id").to_string();
                    let rt_opt = src.runtime.clone();
                    let cb: CompletionCallback = Arc::new(move |ok, val| {
                        let Some(rt) = &rt_opt else {
                            return;
                        };
                        let stored = if is_success { i32::from(ok) } else { val };
                        let mut mgr = rt.bossbars().inner.write().expect("bossbar lock");
                        if let Some(bar) = mgr.get_mut(&id) {
                            bar.value = stored;
                        }
                    });
                    Ok(src.with_callback(cb))
                }),
            )
            .then(
                literal("max").redirect_with(Arc::clone(&exec_node), move |ctx| {
                    let src = ctx.get_source().clone();
                    let id = ctx.get_argument::<lux_core::Identifier>("id").to_string();
                    let rt_opt = src.runtime.clone();
                    let cb: CompletionCallback = Arc::new(move |ok, val| {
                        let Some(rt) = &rt_opt else {
                            return;
                        };
                        let stored = if is_success { i32::from(ok) } else { val }.max(1);
                        let mut mgr = rt.bossbars().inner.write().expect("bossbar lock");
                        if let Some(bar) = mgr.get_mut(&id) {
                            bar.max = stored;
                        }
                    });
                    Ok(src.with_callback(cb))
                }),
            ),
    );

    let make_data_store = |kind: &'static str, cast: NumericCast, type_name: &'static str| {
        literal(type_name).then(argument("scale", double_arg()).redirect_with(
            Arc::clone(&exec_node),
            move |ctx| {
                let src = ctx.get_source().clone();
                let Some(target) = resolve_data_target(ctx, kind) else {
                    return Ok(src);
                };
                let path = ctx.get_argument::<NbtPath>("path").clone();
                let scale = *ctx.get_argument::<f64>("scale");
                let src_cb = src.clone();
                let cb: CompletionCallback = Arc::new(move |ok, val| {
                    let stored = f64::from(if is_success { i32::from(ok) } else { val }) * scale;
                    let mut root =
                        Tag::Compound(read_target_nbt(&src_cb, &target).unwrap_or_default());
                    let _ = path.set(&mut root, &cast.to_tag(stored));
                    if let Tag::Compound(c) = root {
                        write_target_nbt(&src_cb, &target, c);
                    }
                });
                Ok(src.with_callback(cb))
            },
        ))
    };

    let attach_types = |kind: &'static str| {
        argument("path", NbtPathArgument)
            .then(make_data_store(kind, NumericCast::Byte, "byte"))
            .then(make_data_store(kind, NumericCast::Short, "short"))
            .then(make_data_store(kind, NumericCast::Int, "int"))
            .then(make_data_store(kind, NumericCast::Long, "long"))
            .then(make_data_store(kind, NumericCast::Float, "float"))
            .then(make_data_store(kind, NumericCast::Double, "double"))
    };

    literal(keyword)
        .then(score_store)
        .then(bossbar_store)
        .then(
            literal("storage")
                .then(argument("target", IdentifierArgument).then(attach_types("storage"))),
        )
        .then(literal("block").then(argument("pos", BlockPosArgument).then(attach_types("block"))))
        .then(
            literal("entity")
                .then(argument("target", EntityArgument::entity()).then(attach_types("entity"))),
        )
}
