//! port: net.minecraft.server.commands.BanPlayerCommands @26.3
//! Administration commands: `/ban`, `/pardon`, `/ban-ip`, `/pardon-ip`, `/banlist`,
//! `/whitelist`, `/op`, `/deop`, `/save-all`, `/save-off`, `/save-on`.

use std::net::IpAddr;
use std::time::SystemTime;

use lux_brigadier::arguments::string_argument_type as str_arg;
use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::chat::Component;
use lux_core::uuid_util::create_offline_player_uuid;
use uuid::Uuid;

use crate::commands::arguments::message_argument::MessageArgument;
use crate::commands::command_source_stack::CommandSourceStack;
use crate::server::players::admin_lists::{
    IpBanEntry, OpEntry, UserBanEntry, WhiteListEntry, format_utc_mc_timestamp,
};

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    register_ban(dispatcher);
    register_pardon(dispatcher);
    register_ban_ip(dispatcher);
    register_pardon_ip(dispatcher);
    register_banlist(dispatcher);
    register_whitelist(dispatcher);
    register_op(dispatcher);
    register_deop(dispatcher);
    register_save(dispatcher);
}

fn resolve_player_identity(src: &CommandSourceStack, name: &str) -> (Uuid, String) {
    if let Some(rt) = src.runtime() {
        if let Some(snap) = rt
            .entity_dir()
            .all_sorted()
            .into_iter()
            .find(|s| s.is_player && s.name.eq_ignore_ascii_case(name))
        {
            return (snap.uuid, snap.name);
        }
        if let Some(admin) = rt.admin()
            && let Some(uuid) = admin.read().resolve_uuid_by_name(name)
        {
            return (uuid, name.to_string());
        }
    }
    if let Ok(uuid) = Uuid::parse_str(name) {
        return (uuid, name.to_string());
    }
    (create_offline_player_uuid(name), name.to_string())
}

fn register_ban(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("ban")
            .requires(|s| s.has_permission(3))
            .then(
                argument::<CommandSourceStack, _>("targets", str_arg::word())
                    .executes(|ctx| {
                        let target = ctx.get_argument::<String>("targets").clone();
                        run_ban(ctx.get_source(), &target, None)
                    })
                    .then(
                        argument::<CommandSourceStack, _>("reason", MessageArgument).executes(
                            |ctx| {
                                let target = ctx.get_argument::<String>("targets").clone();
                                let reason = ctx.get_argument::<String>("reason").clone();
                                run_ban(ctx.get_source(), &target, Some(reason))
                            },
                        ),
                    ),
            ),
    );
}

fn run_ban(
    src: &CommandSourceStack,
    target: &str,
    reason: Option<String>,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let Some(admin) = rt.admin() else {
        return Ok(0);
    };
    let (uuid, name) = resolve_player_identity(src, target);
    let reason_text = reason.unwrap_or_else(|| "Banned by an operator.".to_string());
    let entry = UserBanEntry {
        uuid,
        name: name.clone(),
        created: format_utc_mc_timestamp(SystemTime::now()),
        source: src.name.clone(),
        expires: "forever".to_string(),
        reason: reason_text.clone(),
    };
    {
        let mut g = admin.write();
        g.user_bans.insert(uuid, entry);
        g.save_banned_players();
    }
    rt.kick_player(
        uuid,
        Component::literal(format!(
            "You are banned from this server.\nReason: {reason_text}"
        )),
    );
    src.send_success(Component::literal(format!("Banned {name}: {reason_text}")));
    Ok(1)
}

fn register_pardon(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("pardon")
            .requires(|s| s.has_permission(3))
            .then(
                argument::<CommandSourceStack, _>("targets", str_arg::word()).executes(|ctx| {
                    let target = ctx.get_argument::<String>("targets").clone();
                    let src = ctx.get_source();
                    let Some(rt) = src.runtime() else {
                        return Ok(0);
                    };
                    let Some(admin) = rt.admin() else {
                        return Ok(0);
                    };
                    let (uuid, _) = resolve_player_identity(src, &target);
                    let removed = {
                        let mut g = admin.write();
                        let by_uuid = g.user_bans.shift_remove(&uuid);
                        let r = if by_uuid.is_some() {
                            true
                        } else if let Some(key) = g
                            .user_bans
                            .iter()
                            .find(|(_, v)| v.name.eq_ignore_ascii_case(&target))
                            .map(|(k, _)| *k)
                        {
                            g.user_bans.shift_remove(&key).is_some()
                        } else {
                            false
                        };
                        if r {
                            g.save_banned_players();
                        }
                        r
                    };
                    if removed {
                        src.send_success(Component::literal(format!("Unbanned {target}")));
                        Ok(1)
                    } else {
                        src.send_failure(Component::literal(
                            "Nothing changed. The player isn't banned",
                        ));
                        Ok(0)
                    }
                }),
            ),
    );
}

fn register_ban_ip(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("ban-ip")
            .requires(|s| s.has_permission(3))
            .then(
                argument::<CommandSourceStack, _>("target", str_arg::word())
                    .executes(|ctx| {
                        let target = ctx.get_argument::<String>("target").clone();
                        run_ban_ip(ctx.get_source(), &target, None)
                    })
                    .then(
                        argument::<CommandSourceStack, _>("reason", MessageArgument).executes(
                            |ctx| {
                                let target = ctx.get_argument::<String>("target").clone();
                                let reason = ctx.get_argument::<String>("reason").clone();
                                run_ban_ip(ctx.get_source(), &target, Some(reason))
                            },
                        ),
                    ),
            ),
    );
}

fn run_ban_ip(
    src: &CommandSourceStack,
    target: &str,
    reason: Option<String>,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Ok(ip) = target.parse::<IpAddr>() else {
        src.send_failure(Component::literal("Invalid IP address or unknown player"));
        return Ok(0);
    };
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let Some(admin) = rt.admin() else {
        return Ok(0);
    };
    let ip_str = ip.to_string();
    let reason_text = reason.unwrap_or_else(|| "Banned by an operator.".to_string());
    {
        let mut g = admin.write();
        g.ip_bans.insert(
            ip_str.clone(),
            IpBanEntry {
                ip: ip_str.clone(),
                created: format_utc_mc_timestamp(SystemTime::now()),
                source: src.name.clone(),
                expires: "forever".to_string(),
                reason: reason_text.clone(),
            },
        );
        g.save_banned_ips();
    }
    src.send_success(Component::literal(format!(
        "Banned IP {ip_str}: {reason_text}"
    )));
    Ok(1)
}

fn register_pardon_ip(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("pardon-ip")
            .requires(|s| s.has_permission(3))
            .then(
                argument::<CommandSourceStack, _>("target", str_arg::word()).executes(|ctx| {
                    let target = ctx.get_argument::<String>("target").clone();
                    let src = ctx.get_source();
                    let Some(rt) = src.runtime() else {
                        return Ok(0);
                    };
                    let Some(admin) = rt.admin() else {
                        return Ok(0);
                    };
                    let removed = {
                        let mut g = admin.write();
                        let r = g.ip_bans.shift_remove(&target).is_some();
                        if r {
                            g.save_banned_ips();
                        }
                        r
                    };
                    if removed {
                        src.send_success(Component::literal(format!("Unbanned IP {target}")));
                        Ok(1)
                    } else {
                        src.send_failure(Component::literal(
                            "Nothing changed. That IP isn't banned",
                        ));
                        Ok(0)
                    }
                }),
            ),
    );
}

fn register_banlist(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("banlist")
            .requires(|s| s.has_permission(3))
            .executes(|ctx| run_banlist(ctx.get_source(), None))
            .then(
                literal::<CommandSourceStack>("players")
                    .executes(|ctx| run_banlist(ctx.get_source(), Some("players"))),
            )
            .then(
                literal::<CommandSourceStack>("ips")
                    .executes(|ctx| run_banlist(ctx.get_source(), Some("ips"))),
            ),
    );
}

fn run_banlist(
    src: &CommandSourceStack,
    kind: Option<&str>,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let Some(admin) = rt.admin() else {
        return Ok(0);
    };
    let g = admin.read();
    let mut count = 0usize;
    if kind.is_none() || kind == Some("players") {
        for b in g.user_bans.values() {
            src.send_success(Component::literal(format!(
                "{} was banned by {}: {}",
                b.name, b.source, b.reason
            )));
            count += 1;
        }
    }
    if kind.is_none() || kind == Some("ips") {
        for b in g.ip_bans.values() {
            src.send_success(Component::literal(format!(
                "{} was banned by {}: {}",
                b.ip, b.source, b.reason
            )));
            count += 1;
        }
    }
    if count == 0 {
        src.send_success(Component::literal("There are no bans"));
    }
    Ok(count as i32)
}

fn register_whitelist(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("whitelist")
            .requires(|s| s.has_permission(3))
            .then(literal::<CommandSourceStack>("on").executes(|ctx| {
                let src = ctx.get_source();
                if let Some(admin) = src.runtime().and_then(|rt| rt.admin()) {
                    admin.write().whitelist_enabled = true;
                    src.send_success(Component::literal("Whitelist is now turned on"));
                    return Ok(1);
                }
                Ok(0)
            }))
            .then(literal::<CommandSourceStack>("off").executes(|ctx| {
                let src = ctx.get_source();
                if let Some(admin) = src.runtime().and_then(|rt| rt.admin()) {
                    admin.write().whitelist_enabled = false;
                    src.send_success(Component::literal("Whitelist is now turned off"));
                    return Ok(1);
                }
                Ok(0)
            }))
            .then(literal::<CommandSourceStack>("list").executes(|ctx| {
                let src = ctx.get_source();
                if let Some(admin) = src.runtime().and_then(|rt| rt.admin()) {
                    let g = admin.read();
                    let names: Vec<&str> = g.whitelist.values().map(|e| e.name.as_str()).collect();
                    if names.is_empty() {
                        src.send_success(Component::literal("There are no whitelisted players"));
                    } else {
                        src.send_success(Component::literal(format!(
                            "There are {} whitelisted player(s): {}",
                            names.len(),
                            names.join(", ")
                        )));
                    }
                    return Ok(names.len() as i32);
                }
                Ok(0)
            }))
            .then(literal::<CommandSourceStack>("reload").executes(|ctx| {
                let src = ctx.get_source();
                if let Some(rt) = src.runtime()
                    && let Some(admin) = rt.admin()
                {
                    admin.write().load_from_disk();
                    rt.kick_non_whitelisted();
                    src.send_success(Component::literal("Reloaded the whitelist"));
                    return Ok(1);
                }
                Ok(0)
            }))
            .then(literal::<CommandSourceStack>("add").then(
                argument::<CommandSourceStack, _>("targets", str_arg::word()).executes(|ctx| {
                    let target = ctx.get_argument::<String>("targets").clone();
                    let src = ctx.get_source();
                    if let Some(admin) = src.runtime().and_then(|rt| rt.admin()) {
                        let (uuid, name) = resolve_player_identity(src, &target);
                        let mut g = admin.write();
                        g.whitelist.insert(
                            uuid,
                            WhiteListEntry {
                                uuid,
                                name: name.clone(),
                            },
                        );
                        g.save_whitelist();
                        src.send_success(Component::literal(format!(
                            "Added {name} to the whitelist"
                        )));
                        return Ok(1);
                    }
                    Ok(0)
                }),
            ))
            .then(literal::<CommandSourceStack>("remove").then(
                argument::<CommandSourceStack, _>("targets", str_arg::word()).executes(|ctx| {
                    let target = ctx.get_argument::<String>("targets").clone();
                    let src = ctx.get_source();
                    if let Some(rt) = src.runtime()
                        && let Some(admin) = rt.admin()
                    {
                        let (uuid, _) = resolve_player_identity(src, &target);
                        let removed = {
                            let mut g = admin.write();
                            let r = g.whitelist.shift_remove(&uuid).is_some()
                                || g.whitelist
                                    .iter()
                                    .find(|(_, v)| v.name.eq_ignore_ascii_case(&target))
                                    .map(|(k, _)| *k)
                                    .is_some_and(|k| g.whitelist.shift_remove(&k).is_some());
                            if r {
                                g.save_whitelist();
                            }
                            r
                        };
                        rt.kick_non_whitelisted();
                        if removed {
                            src.send_success(Component::literal(format!(
                                "Removed {target} from the whitelist"
                            )));
                            return Ok(1);
                        }
                    }
                    Ok(0)
                }),
            )),
    );
}

fn register_op(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("op")
            .requires(|s| s.has_permission(3))
            .then(
                argument::<CommandSourceStack, _>("targets", str_arg::word()).executes(|ctx| {
                    let target = ctx.get_argument::<String>("targets").clone();
                    let src = ctx.get_source();
                    let Some(rt) = src.runtime() else {
                        return Ok(0);
                    };
                    let Some(admin) = rt.admin() else {
                        return Ok(0);
                    };
                    let (uuid, name) = resolve_player_identity(src, &target);
                    let level = {
                        let mut g = admin.write();
                        let lvl = g.default_op_level.clamp(1, 4);
                        g.ops.insert(
                            uuid,
                            OpEntry {
                                uuid,
                                name: name.clone(),
                                level: lvl,
                                bypasses_player_limit: false,
                            },
                        );
                        g.save_ops();
                        lvl
                    };
                    rt.set_player_permission(uuid, level);
                    src.send_success(Component::literal(format!("Made {name} a server operator")));
                    Ok(1)
                }),
            ),
    );
}

fn register_deop(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("deop")
            .requires(|s| s.has_permission(3))
            .then(
                argument::<CommandSourceStack, _>("targets", str_arg::word()).executes(|ctx| {
                    let target = ctx.get_argument::<String>("targets").clone();
                    let src = ctx.get_source();
                    let Some(rt) = src.runtime() else {
                        return Ok(0);
                    };
                    let Some(admin) = rt.admin() else {
                        return Ok(0);
                    };
                    let (uuid, _) = resolve_player_identity(src, &target);
                    let removed_uuid = {
                        let mut g = admin.write();
                        if g.ops.shift_remove(&uuid).is_some() {
                            g.save_ops();
                            Some(uuid)
                        } else if let Some(k) = g
                            .ops
                            .iter()
                            .find(|(_, v)| v.name.eq_ignore_ascii_case(&target))
                            .map(|(k, _)| *k)
                        {
                            g.ops.shift_remove(&k);
                            g.save_ops();
                            Some(k)
                        } else {
                            None
                        }
                    };
                    if let Some(u) = removed_uuid {
                        rt.set_player_permission(u, 0);
                        src.send_success(Component::literal(format!(
                            "Made {target} no longer a server operator"
                        )));
                        Ok(1)
                    } else {
                        src.send_failure(Component::literal(
                            "Nothing changed. The player is not an operator",
                        ));
                        Ok(0)
                    }
                }),
            ),
    );
}

fn register_save(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("save-all")
            .requires(|s| s.has_permission(4))
            .executes(|ctx| {
                let src = ctx.get_source();
                if let Some(rt) = src.runtime() {
                    rt.save_all(false);
                    src.send_success(Component::literal("Saved the game"));
                    return Ok(1);
                }
                Ok(0)
            })
            .then(literal::<CommandSourceStack>("flush").executes(|ctx| {
                let src = ctx.get_source();
                if let Some(rt) = src.runtime() {
                    rt.save_all(true);
                    src.send_success(Component::literal("Saved the game"));
                    return Ok(1);
                }
                Ok(0)
            })),
    );
    dispatcher.register(
        literal::<CommandSourceStack>("save-off")
            .requires(|s| s.has_permission(4))
            .executes(|ctx| {
                let src = ctx.get_source();
                if let Some(rt) = src.runtime() {
                    rt.set_autosave(false);
                    src.send_success(Component::literal("Automatic saving is now disabled"));
                    return Ok(1);
                }
                Ok(0)
            }),
    );
    dispatcher.register(
        literal::<CommandSourceStack>("save-on")
            .requires(|s| s.has_permission(4))
            .executes(|ctx| {
                let src = ctx.get_source();
                if let Some(rt) = src.runtime() {
                    rt.set_autosave(true);
                    src.send_success(Component::literal("Automatic saving is now enabled"));
                    return Ok(1);
                }
                Ok(0)
            }),
    );
}
