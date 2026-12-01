//! M7 utility commands: `tag`, `random`, `time`, `weather`, `seed`, `tellraw`, `title`, `playsound`, `xp` / `experience`.

use lux_brigadier::arguments::{float_arg_min, float_arg_range, integer, integer_min, word};
use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::chat::Component;
use lux_core::{Identifier, Vec3};
use lux_data::builtin_registries::SOUND_EVENT;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::play::{
    self, ClearTitles, Holder, SetActionBarText, SetSubtitleText, SetTitleText, SetTitlesAnimation,
    Sound, SoundEventData, SystemChat,
};

use crate::commands::arguments::entity_argument::EntityArgument;
use crate::commands::arguments::extra_arguments::{
    ComponentArgument, IntRangeArgument, TimeArgument,
};
use crate::commands::arguments::identifier_argument::IdentifierArgument;
use crate::commands::arguments::selector::entity_selector_parser::{EntitySelector, MinMaxI32};
use crate::commands::command_source_stack::CommandSourceStack;
use crate::server::commands::teleport_command::{Vec3Argument, Vec3Coord};

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    // 1. `tag`
    let tag_cmd = literal::<CommandSourceStack>("tag")
        .requires(|s: &CommandSourceStack| s.has_permission(2))
        .then(
            argument("targets", EntityArgument::entities())
                .then(literal("list").executes(|ctx| {
                    let sel = ctx.get_argument::<EntitySelector>("targets");
                    let src: &CommandSourceStack = ctx.get_source();
                    let ents = sel.resolve_entities(src);
                    let mut all_tags = Vec::new();
                    for e in &ents {
                        for t in &e.tags {
                            if !all_tags.contains(t) {
                                all_tags.push(t.clone());
                            }
                        }
                    }
                    src.send_success(Component::literal(format!(
                        "Tags ({}): {}",
                        all_tags.len(),
                        all_tags.join(", ")
                    )));
                    Ok(all_tags.len() as i32)
                }))
                .then(
                    literal("add").then(argument("name", word()).executes(|ctx| {
                        let sel = ctx.get_argument::<EntitySelector>("targets");
                        let tag = ctx.get_argument::<String>("name").clone();
                        let src: &CommandSourceStack = ctx.get_source();
                        let Some(rt) = src.runtime() else {
                            return Ok(0);
                        };
                        let ents = sel.resolve_entities(src);
                        let mut changed = 0i32;
                        for e in &ents {
                            if !e.tags.contains(&tag) {
                                rt.set_entity_tag(e.entity_id, tag.clone(), true);
                                changed += 1;
                            }
                        }
                        src.send_success(Component::literal(format!(
                            "Added tag '{tag}' to {changed} entity/ies"
                        )));
                        Ok(changed)
                    })),
                )
                .then(
                    literal("remove").then(argument("name", word()).executes(|ctx| {
                        let sel = ctx.get_argument::<EntitySelector>("targets");
                        let tag = ctx.get_argument::<String>("name").clone();
                        let src: &CommandSourceStack = ctx.get_source();
                        let Some(rt) = src.runtime() else {
                            return Ok(0);
                        };
                        let ents = sel.resolve_entities(src);
                        let mut changed = 0i32;
                        for e in &ents {
                            if e.tags.contains(&tag) {
                                rt.set_entity_tag(e.entity_id, tag.clone(), false);
                                changed += 1;
                            }
                        }
                        src.send_success(Component::literal(format!(
                            "Removed tag '{tag}' from {changed} entity/ies"
                        )));
                        Ok(changed)
                    })),
                ),
        );
    dispatcher.register(tag_cmd);

    // 2. `random (value|roll)`
    let rand_cmd = literal::<CommandSourceStack>("random")
        .then(
            literal("value").then(
                argument("range", IntRangeArgument)
                    .executes(|ctx| {
                        roll_range(
                            ctx.get_source(),
                            *ctx.get_argument::<MinMaxI32>("range"),
                            false,
                        )
                    })
                    .then(argument("sequence", IdentifierArgument).executes(|ctx| {
                        roll_range(
                            ctx.get_source(),
                            *ctx.get_argument::<MinMaxI32>("range"),
                            false,
                        )
                    })),
            ),
        )
        .then(
            literal("roll")
                .requires(|s: &CommandSourceStack| s.has_permission(2))
                .then(
                    argument("range", IntRangeArgument)
                        .executes(|ctx| {
                            roll_range(
                                ctx.get_source(),
                                *ctx.get_argument::<MinMaxI32>("range"),
                                true,
                            )
                        })
                        .then(argument("sequence", IdentifierArgument).executes(|ctx| {
                            roll_range(
                                ctx.get_source(),
                                *ctx.get_argument::<MinMaxI32>("range"),
                                true,
                            )
                        })),
                ),
        )
        .then(
            literal("reset")
                .requires(|s: &CommandSourceStack| s.has_permission(2))
                .then(literal("*").executes(
                    |ctx: &lux_brigadier::CommandContext<CommandSourceStack>| {
                        ctx.get_source()
                            .send_success(Component::literal("Reset all random sequences"));
                        Ok(1)
                    },
                )),
        );
    dispatcher.register(rand_cmd);

    // 3. `time`
    let time_cmd = literal::<CommandSourceStack>("time")
        .requires(|s: &CommandSourceStack| s.has_permission(2))
        .then(
            literal("set")
                .then(literal("day").executes(|ctx| set_day_time(ctx.get_source(), 1000)))
                .then(literal("noon").executes(|ctx| set_day_time(ctx.get_source(), 6000)))
                .then(literal("night").executes(|ctx| set_day_time(ctx.get_source(), 13000)))
                .then(literal("midnight").executes(|ctx| set_day_time(ctx.get_source(), 18000)))
                .then(argument("time", TimeArgument::time(0)).executes(|ctx| {
                    set_day_time(
                        ctx.get_source(),
                        i64::from(*ctx.get_argument::<i32>("time")),
                    )
                })),
        )
        .then(
            literal("add").then(argument("time", TimeArgument::time(0)).executes(|ctx| {
                let add = i64::from(*ctx.get_argument::<i32>("time"));
                let src: &CommandSourceStack = ctx.get_source();
                if let Some(rt) = src.runtime() {
                    rt.set_world_time(None, Some(add));
                    let (_, day) = rt.world_time();
                    src.send_success(Component::literal(format!("Set the time to {day}")));
                    return Ok(day as i32);
                }
                Ok(0)
            })),
        )
        .then(
            literal("query")
                .then(literal("daytime").executes(|ctx| query_time(ctx.get_source(), 0)))
                .then(literal("gametime").executes(|ctx| query_time(ctx.get_source(), 1)))
                .then(literal("day").executes(|ctx| query_time(ctx.get_source(), 2))),
        );
    dispatcher.register(time_cmd);

    // 4. `weather`
    let weather_cmd = literal::<CommandSourceStack>("weather")
        .requires(|s: &CommandSourceStack| s.has_permission(2))
        .then(
            literal("clear")
                .executes(|ctx| set_weather(ctx.get_source(), false, false, 6000))
                .then(argument("duration", TimeArgument::time(1)).executes(|ctx| {
                    set_weather(
                        ctx.get_source(),
                        false,
                        false,
                        *ctx.get_argument::<i32>("duration"),
                    )
                })),
        )
        .then(
            literal("rain")
                .executes(|ctx| set_weather(ctx.get_source(), true, false, 6000))
                .then(argument("duration", TimeArgument::time(1)).executes(|ctx| {
                    set_weather(
                        ctx.get_source(),
                        true,
                        false,
                        *ctx.get_argument::<i32>("duration"),
                    )
                })),
        )
        .then(
            literal("thunder")
                .executes(|ctx| set_weather(ctx.get_source(), true, true, 6000))
                .then(argument("duration", TimeArgument::time(1)).executes(|ctx| {
                    set_weather(
                        ctx.get_source(),
                        true,
                        true,
                        *ctx.get_argument::<i32>("duration"),
                    )
                })),
        );
    dispatcher.register(weather_cmd);

    // 5. `seed`
    let seed_cmd = literal::<CommandSourceStack>("seed")
        .requires(|s: &CommandSourceStack| s.has_permission(2))
        .executes(|ctx| {
            let src: &CommandSourceStack = ctx.get_source();
            let seed = src.runtime().map_or(0, |rt| rt.world_seed());
            src.send_success(Component::literal(format!("Seed: [{seed}]")));
            Ok(seed as i32)
        });
    dispatcher.register(seed_cmd);

    // 6. `tellraw`
    let tellraw_cmd = literal::<CommandSourceStack>("tellraw")
        .requires(|s: &CommandSourceStack| s.has_permission(2))
        .then(argument("targets", EntityArgument::players()).then(
            argument("message", ComponentArgument).executes(|ctx| {
                let sel = ctx.get_argument::<EntitySelector>("targets");
                let msg = ctx.get_argument::<Component>("message").clone();
                let src: &CommandSourceStack = ctx.get_source();
                let Some(rt) = src.runtime() else {
                    return Ok(0);
                };
                let players = sel.resolve_players(src);
                if let Ok(frame) = PreparedFrame::new(&SystemChat {
                    content: msg,
                    overlay: false,
                }) {
                    for p in &players {
                        rt.send_packet_to_uuid(p.uuid, frame.clone());
                    }
                }
                Ok(players.len() as i32)
            }),
        ));
    dispatcher.register(tellraw_cmd);

    // 7. `title`
    let title_cmd = literal::<CommandSourceStack>("title")
        .requires(|s: &CommandSourceStack| s.has_permission(2))
        .then(
            argument("targets", EntityArgument::players())
                .then(literal("clear").executes(|ctx| {
                    send_title_pkt(
                        ctx.get_source(),
                        ctx.get_argument::<EntitySelector>("targets"),
                        &ClearTitles { reset_times: false },
                    )
                }))
                .then(literal("reset").executes(|ctx| {
                    send_title_pkt(
                        ctx.get_source(),
                        ctx.get_argument::<EntitySelector>("targets"),
                        &ClearTitles { reset_times: true },
                    )
                }))
                .then(
                    literal("title").then(argument("title", ComponentArgument).executes(|ctx| {
                        let c = ctx.get_argument::<Component>("title").clone();
                        send_title_pkt(
                            ctx.get_source(),
                            ctx.get_argument::<EntitySelector>("targets"),
                            &SetTitleText { text: c },
                        )
                    })),
                )
                .then(
                    literal("subtitle").then(argument("title", ComponentArgument).executes(
                        |ctx| {
                            let c = ctx.get_argument::<Component>("title").clone();
                            send_title_pkt(
                                ctx.get_source(),
                                ctx.get_argument::<EntitySelector>("targets"),
                                &SetSubtitleText { text: c },
                            )
                        },
                    )),
                )
                .then(
                    literal("actionbar").then(argument("title", ComponentArgument).executes(
                        |ctx| {
                            let c = ctx.get_argument::<Component>("title").clone();
                            send_title_pkt(
                                ctx.get_source(),
                                ctx.get_argument::<EntitySelector>("targets"),
                                &SetActionBarText { text: c },
                            )
                        },
                    )),
                )
                .then(
                    literal("times").then(argument("fadeIn", TimeArgument::time(0)).then(
                        argument("stay", TimeArgument::time(0)).then(
                            argument("fadeOut", TimeArgument::time(0)).executes(|ctx| {
                                let fade_in = *ctx.get_argument::<i32>("fadeIn");
                                let stay = *ctx.get_argument::<i32>("stay");
                                let fade_out = *ctx.get_argument::<i32>("fadeOut");
                                send_title_pkt(
                                    ctx.get_source(),
                                    ctx.get_argument::<EntitySelector>("targets"),
                                    &SetTitlesAnimation {
                                        fade_in,
                                        stay,
                                        fade_out,
                                    },
                                )
                            }),
                        ),
                    )),
                ),
        );
    dispatcher.register(title_cmd);

    // 8. `playsound`
    let playsound_cmd = literal::<CommandSourceStack>("playsound")
        .requires(|s: &CommandSourceStack| s.has_permission(2))
        .then(
            argument("sound", IdentifierArgument).then(
                argument("source", word()).then(
                    argument("targets", EntityArgument::players())
                        .executes(|ctx| {
                            play_sound_impl(
                                ctx.get_source(),
                                ctx.get_argument::<Identifier>("sound"),
                                ctx.get_argument::<EntitySelector>("targets"),
                                None,
                                1.0,
                                1.0,
                            )
                        })
                        .then(
                            argument("pos", Vec3Argument)
                                .executes(
                                    |ctx: &lux_brigadier::CommandContext<CommandSourceStack>| {
                                        let p = ctx
                                            .get_argument::<Vec3Coord>("pos")
                                            .resolve(ctx.get_source().pos);
                                        play_sound_impl(
                                            ctx.get_source(),
                                            ctx.get_argument::<Identifier>("sound"),
                                            ctx.get_argument::<EntitySelector>("targets"),
                                            Some(p),
                                            1.0,
                                            1.0,
                                        )
                                    },
                                )
                                .then(argument("volume", float_arg_min(0.0)).then(
                                    argument("pitch", float_arg_range(0.0, 2.0)).executes(
                                        |ctx: &lux_brigadier::CommandContext<
                                            CommandSourceStack,
                                        >| {
                                            let p = ctx
                                                .get_argument::<Vec3Coord>("pos")
                                                .resolve(ctx.get_source().pos);
                                            let v = *ctx.get_argument::<f32>("volume");
                                            let pt = *ctx.get_argument::<f32>("pitch");
                                            play_sound_impl(
                                                ctx.get_source(),
                                                ctx.get_argument::<Identifier>("sound"),
                                                ctx.get_argument::<EntitySelector>("targets"),
                                                Some(p),
                                                v,
                                                pt,
                                            )
                                        },
                                    ),
                                )),
                        ),
                ),
            ),
        );
    dispatcher.register(playsound_cmd);

    // 9. `xp` / `experience`
    for root_name in ["xp", "experience"] {
        let xp_cmd = literal::<CommandSourceStack>(root_name)
            .requires(|s: &CommandSourceStack| s.has_permission(2))
            .then(
                literal("add").then(
                    argument("targets", EntityArgument::players()).then(
                        argument("amount", integer())
                            .executes(|ctx: &lux_brigadier::CommandContext<CommandSourceStack>| {
                                add_xp(
                                    ctx.get_source(),
                                    ctx.get_argument::<EntitySelector>("targets"),
                                    *ctx.get_argument::<i32>("amount"),
                                    false,
                                    false,
                                )
                            })
                            .then(literal("points").executes(|ctx| {
                                add_xp(
                                    ctx.get_source(),
                                    ctx.get_argument::<EntitySelector>("targets"),
                                    *ctx.get_argument::<i32>("amount"),
                                    false,
                                    false,
                                )
                            }))
                            .then(literal("levels").executes(|ctx| {
                                add_xp(
                                    ctx.get_source(),
                                    ctx.get_argument::<EntitySelector>("targets"),
                                    *ctx.get_argument::<i32>("amount"),
                                    true,
                                    false,
                                )
                            })),
                    ),
                ),
            )
            .then(
                literal("set").then(
                    argument("targets", EntityArgument::players()).then(
                        argument("amount", integer_min(0))
                            .executes(|ctx: &lux_brigadier::CommandContext<CommandSourceStack>| {
                                add_xp(
                                    ctx.get_source(),
                                    ctx.get_argument::<EntitySelector>("targets"),
                                    *ctx.get_argument::<i32>("amount"),
                                    false,
                                    true,
                                )
                            })
                            .then(literal("points").executes(|ctx| {
                                add_xp(
                                    ctx.get_source(),
                                    ctx.get_argument::<EntitySelector>("targets"),
                                    *ctx.get_argument::<i32>("amount"),
                                    false,
                                    true,
                                )
                            }))
                            .then(literal("levels").executes(|ctx| {
                                add_xp(
                                    ctx.get_source(),
                                    ctx.get_argument::<EntitySelector>("targets"),
                                    *ctx.get_argument::<i32>("amount"),
                                    true,
                                    true,
                                )
                            })),
                    ),
                ),
            )
            .then(
                literal("query").then(
                    argument("targets", EntityArgument::player())
                        .then(literal("levels").executes(|ctx| {
                            let pl = ctx
                                .get_argument::<EntitySelector>("targets")
                                .resolve_players(ctx.get_source());
                            Ok(pl.first().map_or(0, |p| p.experience_level))
                        }))
                        .then(literal("points").executes(|ctx| {
                            let pl = ctx
                                .get_argument::<EntitySelector>("targets")
                                .resolve_players(ctx.get_source());
                            Ok(pl.first().map_or(0, |p| p.experience_level))
                        })),
                ),
            );
        dispatcher.register(xp_cmd);
    }
}

fn roll_range(
    src: &CommandSourceStack,
    range: MinMaxI32,
    broadcast: bool,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let mn = range.min.unwrap_or(i32::MIN);
    let mx = range.max.unwrap_or(i32::MAX);
    if mn > mx {
        src.send_failure(Component::literal("Range min > max"));
        return Ok(0);
    }
    let span = (i64::from(mx) - i64::from(mn)) + 1;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let r = (splitmix64(nanos) % (span as u64)) as i64;
    let val = (i64::from(mn) + r) as i32;
    let msg = Component::literal(format!("{} rolled {val}", src.name));
    if broadcast {
        if let Some(rt) = src.runtime() {
            rt.broadcast_system_chat(msg);
        }
    } else {
        src.send_success(msg);
    }
    Ok(val)
}

fn set_day_time(
    src: &CommandSourceStack,
    day: i64,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    if let Some(rt) = src.runtime() {
        rt.set_world_time(Some(day), None);
        src.send_success(Component::literal(format!("Set the time to {day}")));
        return Ok(day as i32);
    }
    Ok(0)
}

fn query_time(
    src: &CommandSourceStack,
    kind: u8,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let (gt, dt) = src.runtime().map_or((0, 0), |rt| rt.world_time());
    let val = match kind {
        0 => dt.rem_euclid(24_000),
        1 => gt,
        _ => dt.div_euclid(24_000),
    };
    src.send_success(Component::literal(format!("The time is {val}")));
    Ok(val as i32)
}

fn set_weather(
    src: &CommandSourceStack,
    rain: bool,
    thunder: bool,
    dur: i32,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    if let Some(rt) = src.runtime() {
        rt.set_weather(rain, thunder, dur);
    }
    src.send_success(Component::literal(format!(
        "Changed weather (rain={rain}, thunder={thunder})"
    )));
    Ok(dur)
}

fn send_title_pkt<P: lux_protocol::Packet>(
    src: &CommandSourceStack,
    sel: &EntitySelector,
    pkt: &P,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let players = sel.resolve_players(src);
    if let Ok(f) = PreparedFrame::new(pkt) {
        for p in &players {
            rt.send_packet_to_uuid(p.uuid, f.clone());
        }
    }
    Ok(players.len() as i32)
}

fn play_sound_impl(
    src: &CommandSourceStack,
    id: &Identifier,
    sel: &EntitySelector,
    pos_override: Option<Vec3>,
    volume: f32,
    pitch: f32,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let players = sel.resolve_players(src);
    let sound_holder = match SOUND_EVENT.id(&id.to_string()) {
        Some(sid) => Holder::Reference(sid),
        None => Holder::Direct(SoundEventData {
            location: id.clone(),
            fixed_range: None,
        }),
    };
    for p in &players {
        let pos = pos_override.unwrap_or(p.pos);
        if let Ok(f) = PreparedFrame::new(&Sound {
            sound: sound_holder.clone(),
            source: play::SoundSource::Master,
            x: (pos.x * 8.0) as i32,
            y: (pos.y * 8.0) as i32,
            z: (pos.z * 8.0) as i32,
            volume,
            pitch,
            seed: 0,
        }) {
            rt.send_packet_to_uuid(p.uuid, f);
        }
    }
    Ok(players.len() as i32)
}

fn add_xp(
    src: &CommandSourceStack,
    sel: &EntitySelector,
    amount: i32,
    levels: bool,
    set: bool,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let players = sel.resolve_players(src);
    for p in &players {
        rt.add_experience(p.uuid, amount, levels, set);
    }
    Ok(players.len() as i32)
}
