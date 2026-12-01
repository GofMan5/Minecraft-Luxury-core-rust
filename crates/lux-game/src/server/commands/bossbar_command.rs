//! port: net.minecraft.server.commands.BossBarCommands @26.3

use lux_brigadier::arguments::{bool_arg, integer_min};
use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::Identifier;
use lux_core::chat::Component;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::play::{BossBarColor, BossBarOperation, BossBarOverlay, BossEvent};
use uuid::Uuid;

use crate::commands::arguments::entity_argument::EntityArgument;
use crate::commands::arguments::extra_arguments::ComponentArgument;
use crate::commands::arguments::identifier_argument::IdentifierArgument;
use crate::commands::arguments::selector::entity_selector_parser::EntitySelector;
use crate::commands::command_source_stack::CommandSourceStack;
use crate::world::scores::bossbar::CustomBossBar;

fn sync_bossbar_players(src: &CommandSourceStack, bar: &CustomBossBar, op: BossBarOperation) {
    if !bar.visible {
        return;
    }
    let Some(rt) = src.runtime() else {
        return;
    };
    let Ok(frame) = PreparedFrame::new(&BossEvent {
        id: bar.uuid,
        operation: op,
    }) else {
        return;
    };
    for &uid in &bar.players {
        rt.send_packet_to_uuid(uid, frame.clone());
    }
}

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    let root = literal::<CommandSourceStack>("bossbar")
        .requires(|s: &CommandSourceStack| s.has_permission(2))
        .then(literal("list").executes(|ctx| {
            let src: &CommandSourceStack = ctx.get_source();
            let Some(rt) = src.runtime() else {
                return Ok(0);
            };
            let mgr = rt.bossbars().inner.read().expect("bossbar lock");
            let count = mgr.bars.len() as i32;
            let keys: Vec<_> = mgr.bars.keys().cloned().collect();
            src.send_success(Component::literal(format!(
                "There are {count} bossbar(s) active: {}",
                keys.join(", ")
            )));
            Ok(count)
        }))
        .then(literal("add").then(argument("id", IdentifierArgument).then(
            argument("name", ComponentArgument).executes(|ctx| {
                let id = ctx.get_argument::<Identifier>("id").clone();
                let name = ctx.get_argument::<Component>("name").clone();
                let src: &CommandSourceStack = ctx.get_source();
                let Some(rt) = src.runtime() else {
                    return Ok(0);
                };
                let mut mgr = rt.bossbars().inner.write().expect("bossbar lock");
                match mgr.add(id.clone(), name) {
                    Ok(_) => {
                        let count = mgr.bars.len() as i32;
                        drop(mgr);
                        src.send_success(Component::literal(format!(
                            "Created custom bossbar {id}"
                        )));
                        Ok(count)
                    }
                    Err(e) => {
                        src.send_failure(Component::literal(e));
                        Ok(0)
                    }
                }
            }),
        )))
        .then(
            literal("remove").then(argument("id", IdentifierArgument).executes(|ctx| {
                let id = ctx.get_argument::<Identifier>("id").to_string();
                let src: &CommandSourceStack = ctx.get_source();
                let Some(rt) = src.runtime() else {
                    return Ok(0);
                };
                let mut mgr = rt.bossbars().inner.write().expect("bossbar lock");
                match mgr.remove(&id) {
                    Ok(bar) => {
                        drop(mgr);
                        if bar.visible
                            && let Ok(f) = PreparedFrame::new(&bar.remove_packet())
                        {
                            for uid in bar.players {
                                rt.send_packet_to_uuid(uid, f.clone());
                            }
                        }
                        src.send_success(Component::literal(format!("Removed bossbar {id}")));
                        Ok(0)
                    }
                    Err(e) => {
                        src.send_failure(Component::literal(e));
                        Ok(0)
                    }
                }
            })),
        )
        .then(
            literal("get").then(
                argument("id", IdentifierArgument)
                    .then(literal("value").executes(|ctx| {
                        get_bar_field(
                            ctx.get_source(),
                            &ctx.get_argument::<Identifier>("id").to_string(),
                            |b| b.value,
                        )
                    }))
                    .then(literal("max").executes(|ctx| {
                        get_bar_field(
                            ctx.get_source(),
                            &ctx.get_argument::<Identifier>("id").to_string(),
                            |b| b.max,
                        )
                    }))
                    .then(literal("visible").executes(|ctx| {
                        get_bar_field(
                            ctx.get_source(),
                            &ctx.get_argument::<Identifier>("id").to_string(),
                            |b| i32::from(b.visible),
                        )
                    }))
                    .then(literal("players").executes(|ctx| {
                        get_bar_field(
                            ctx.get_source(),
                            &ctx.get_argument::<Identifier>("id").to_string(),
                            |b| b.players.len() as i32,
                        )
                    })),
            ),
        )
        .then(
            literal("set").then(
                argument("id", IdentifierArgument)
                    .then(
                        literal("name").then(argument("name", ComponentArgument).executes(|ctx| {
                            let id = ctx.get_argument::<Identifier>("id").to_string();
                            let name = ctx.get_argument::<Component>("name").clone();
                            update_bar(ctx.get_source(), &id, |b| {
                                b.name = name.clone();
                                (0, Some(BossBarOperation::UpdateName(name)))
                            })
                        })),
                    )
                    .then(
                        literal("value").then(argument("value", integer_min(0)).executes(|ctx| {
                            let id = ctx.get_argument::<Identifier>("id").to_string();
                            let val = *ctx.get_argument::<i32>("value");
                            update_bar(ctx.get_source(), &id, |b| {
                                b.value = val;
                                (val, Some(BossBarOperation::UpdateProgress(b.progress())))
                            })
                        })),
                    )
                    .then(
                        literal("max").then(argument("max", integer_min(1)).executes(|ctx| {
                            let id = ctx.get_argument::<Identifier>("id").to_string();
                            let mx = *ctx.get_argument::<i32>("max");
                            update_bar(ctx.get_source(), &id, |b| {
                                b.max = mx;
                                (mx, Some(BossBarOperation::UpdateProgress(b.progress())))
                            })
                        })),
                    )
                    .then(
                        literal("color")
                            .then(literal("pink").executes(|ctx| {
                                set_color(
                                    ctx.get_source(),
                                    &ctx.get_argument::<Identifier>("id").to_string(),
                                    BossBarColor::Pink,
                                )
                            }))
                            .then(literal("blue").executes(|ctx| {
                                set_color(
                                    ctx.get_source(),
                                    &ctx.get_argument::<Identifier>("id").to_string(),
                                    BossBarColor::Blue,
                                )
                            }))
                            .then(literal("red").executes(|ctx| {
                                set_color(
                                    ctx.get_source(),
                                    &ctx.get_argument::<Identifier>("id").to_string(),
                                    BossBarColor::Red,
                                )
                            }))
                            .then(literal("green").executes(|ctx| {
                                set_color(
                                    ctx.get_source(),
                                    &ctx.get_argument::<Identifier>("id").to_string(),
                                    BossBarColor::Green,
                                )
                            }))
                            .then(literal("yellow").executes(|ctx| {
                                set_color(
                                    ctx.get_source(),
                                    &ctx.get_argument::<Identifier>("id").to_string(),
                                    BossBarColor::Yellow,
                                )
                            }))
                            .then(literal("purple").executes(|ctx| {
                                set_color(
                                    ctx.get_source(),
                                    &ctx.get_argument::<Identifier>("id").to_string(),
                                    BossBarColor::Purple,
                                )
                            }))
                            .then(literal("white").executes(|ctx| {
                                set_color(
                                    ctx.get_source(),
                                    &ctx.get_argument::<Identifier>("id").to_string(),
                                    BossBarColor::White,
                                )
                            })),
                    )
                    .then(
                        literal("style")
                            .then(literal("progress").executes(|ctx| {
                                set_style(
                                    ctx.get_source(),
                                    &ctx.get_argument::<Identifier>("id").to_string(),
                                    BossBarOverlay::Progress,
                                )
                            }))
                            .then(literal("notched_6").executes(|ctx| {
                                set_style(
                                    ctx.get_source(),
                                    &ctx.get_argument::<Identifier>("id").to_string(),
                                    BossBarOverlay::Notched6,
                                )
                            }))
                            .then(literal("notched_10").executes(|ctx| {
                                set_style(
                                    ctx.get_source(),
                                    &ctx.get_argument::<Identifier>("id").to_string(),
                                    BossBarOverlay::Notched10,
                                )
                            }))
                            .then(literal("notched_12").executes(|ctx| {
                                set_style(
                                    ctx.get_source(),
                                    &ctx.get_argument::<Identifier>("id").to_string(),
                                    BossBarOverlay::Notched12,
                                )
                            }))
                            .then(literal("notched_20").executes(|ctx| {
                                set_style(
                                    ctx.get_source(),
                                    &ctx.get_argument::<Identifier>("id").to_string(),
                                    BossBarOverlay::Notched20,
                                )
                            })),
                    )
                    .then(
                        literal("visible").then(argument("visible", bool_arg()).executes(|ctx| {
                            let id = ctx.get_argument::<Identifier>("id").to_string();
                            let vis = *ctx.get_argument::<bool>("visible");
                            let src: &CommandSourceStack = ctx.get_source();
                            let Some(rt) = src.runtime() else {
                                return Ok(0);
                            };
                            let mut mgr = rt.bossbars().inner.write().expect("bossbar lock");
                            let Some(b) = mgr.get_mut(&id) else {
                                return Ok(0);
                            };
                            b.visible = vis;
                            let snap = b.clone();
                            drop(mgr);
                            let pkt = if vis {
                                snap.add_packet()
                            } else {
                                snap.remove_packet()
                            };
                            if let Ok(f) = PreparedFrame::new(&pkt) {
                                for uid in snap.players {
                                    rt.send_packet_to_uuid(uid, f.clone());
                                }
                            }
                            Ok(i32::from(vis))
                        })),
                    )
                    .then(
                        literal("players")
                            .executes(|ctx| {
                                set_bar_players(
                                    ctx.get_source(),
                                    &ctx.get_argument::<Identifier>("id").to_string(),
                                    Vec::new(),
                                )
                            })
                            .then(
                                argument("targets", EntityArgument::players()).executes(|ctx| {
                                    let id = ctx.get_argument::<Identifier>("id").to_string();
                                    let sel = ctx.get_argument::<EntitySelector>("targets");
                                    let uids: Vec<Uuid> = sel
                                        .resolve_players(ctx.get_source())
                                        .into_iter()
                                        .map(|e| e.uuid)
                                        .collect();
                                    set_bar_players(ctx.get_source(), &id, uids)
                                }),
                            ),
                    ),
            ),
        );

    dispatcher.register(root);
}

fn get_bar_field(
    src: &CommandSourceStack,
    id: &str,
    f: impl FnOnce(&CustomBossBar) -> i32,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let mgr = rt.bossbars().inner.read().expect("bossbar lock");
    Ok(mgr.get(id).map(f).unwrap_or(0))
}

fn update_bar(
    src: &CommandSourceStack,
    id: &str,
    f: impl FnOnce(&mut CustomBossBar) -> (i32, Option<BossBarOperation>),
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let mut mgr = rt.bossbars().inner.write().expect("bossbar lock");
    let Some(bar) = mgr.get_mut(id) else {
        src.send_failure(Component::literal(format!("Unknown bossbar '{id}'")));
        return Ok(0);
    };
    let (res, op) = f(bar);
    let snap = bar.clone();
    drop(mgr);
    if let Some(op) = op {
        sync_bossbar_players(src, &snap, op);
    }
    Ok(res)
}

fn set_color(
    src: &CommandSourceStack,
    id: &str,
    color: BossBarColor,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    update_bar(src, id, |b| {
        b.color = color;
        (
            1,
            Some(BossBarOperation::UpdateStyle {
                color,
                overlay: b.overlay,
            }),
        )
    })
}

fn set_style(
    src: &CommandSourceStack,
    id: &str,
    overlay: BossBarOverlay,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    update_bar(src, id, |b| {
        b.overlay = overlay;
        (
            1,
            Some(BossBarOperation::UpdateStyle {
                color: b.color,
                overlay,
            }),
        )
    })
}

fn set_bar_players(
    src: &CommandSourceStack,
    id: &str,
    new_uids: Vec<Uuid>,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let mut mgr = rt.bossbars().inner.write().expect("bossbar lock");
    let Some(bar) = mgr.get_mut(id) else {
        return Ok(0);
    };
    let old: Vec<Uuid> = bar.players.drain(..).collect();
    for &u in &new_uids {
        bar.players.insert(u);
    }
    let snap = bar.clone();
    drop(mgr);
    if let Ok(rem) = PreparedFrame::new(&snap.remove_packet()) {
        for u in &old {
            if !snap.players.contains(u) {
                rt.send_packet_to_uuid(*u, rem.clone());
            }
        }
    }
    if snap.visible
        && let Ok(add) = PreparedFrame::new(&snap.add_packet())
    {
        for &u in &snap.players {
            if !old.contains(&u) {
                rt.send_packet_to_uuid(u, add.clone());
            }
        }
    }
    Ok(snap.players.len() as i32)
}
