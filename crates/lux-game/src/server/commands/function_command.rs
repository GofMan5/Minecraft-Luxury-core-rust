//! port: net.minecraft.server.commands.FunctionCommand @26.3
//! Includes `/function`, `/return`, and `/schedule`.

use std::cell::{Cell, RefCell};

use lux_brigadier::arguments::{greedy_string, integer};
use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::chat::Component;
use lux_nbt::{CompoundTag, Tag};

use crate::commands::arguments::block_pos_argument::BlockPosArgument;
use crate::commands::arguments::entity_argument::EntityArgument;
use crate::commands::arguments::extra_arguments::{
    CompoundTagArgument, FunctionArgument, FunctionRef, NbtPathArgument, TimeArgument,
};
use crate::commands::arguments::identifier_argument::IdentifierArgument;
use crate::commands::arguments::nbt_path::NbtPath;
use crate::commands::command_source_stack::CommandSourceStack;
use crate::commands::functions::CommandFunction;
use crate::server::commands::data_command::{read_target_nbt, resolve_data_target};

thread_local! {
    static RETURN_STACK: RefCell<Vec<Option<i32>>> = const { RefCell::new(Vec::new()) };
    static FUNCTION_DEPTH: Cell<usize> = const { Cell::new(0) };
    static FUNCTION_EXECUTED: Cell<usize> = const { Cell::new(0) };
}

struct FunctionBudgetGuard {
    is_root: bool,
}

impl Drop for FunctionBudgetGuard {
    fn drop(&mut self) {
        FUNCTION_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
        if self.is_root {
            FUNCTION_EXECUTED.with(|e| e.set(0));
        }
    }
}

pub fn execute_function_list(
    src: &CommandSourceStack,
    funcs: &[std::sync::Arc<CommandFunction>],
    args: Option<&CompoundTag>,
) -> i32 {
    let Some(rt) = src.runtime() else {
        return 0;
    };
    let Some(disp) = rt.dispatcher() else {
        return 0;
    };
    let max_len = rt.gamerules().get_int("max_command_sequence_length").max(1) as usize;
    let prev_depth = FUNCTION_DEPTH.with(Cell::get);
    if prev_depth >= 512 {
        return 0;
    }
    let is_root = prev_depth == 0;
    if is_root {
        FUNCTION_EXECUTED.with(|e| e.set(0));
    }
    FUNCTION_DEPTH.with(|d| d.set(prev_depth + 1));
    let _guard = FunctionBudgetGuard { is_root };

    let mut local_executed = 0usize;
    for f in funcs {
        let Ok(lines) = f.instantiate(args) else {
            src.send_failure(Component::literal(format!(
                "Failed to instantiate {}",
                f.id
            )));
            continue;
        };
        RETURN_STACK.with(|s| s.borrow_mut().push(None));
        let inner_src = src.clone().with_suppressed_output();
        for cmd in lines {
            let total = FUNCTION_EXECUTED.with(Cell::get);
            if total >= max_len {
                break;
            }
            FUNCTION_EXECUTED.with(|e| e.set(total + 1));
            local_executed += 1;
            disp.perform_command(inner_src.clone(), &cmd);
            let early = RETURN_STACK.with(|s| s.borrow().last().copied().flatten());
            if let Some(rv) = early {
                RETURN_STACK.with(|s| s.borrow_mut().pop());
                src.notify_complete(true, rv);
                return rv;
            }
        }
        RETURN_STACK.with(|s| s.borrow_mut().pop());
    }
    src.send_success(Component::literal(format!(
        "Executed {local_executed} command(s) from {} function(s)",
        funcs.len()
    )));
    local_executed as i32
}

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    let fn_cmd = literal::<CommandSourceStack>("function")
        .requires(|s: &CommandSourceStack| s.has_permission(2))
        .then(
            argument("name", FunctionArgument)
                .executes(|ctx| {
                    run_fn(
                        ctx.get_source(),
                        ctx.get_argument::<FunctionRef>("name"),
                        None,
                    )
                })
                .then(argument("arguments", CompoundTagArgument).executes(|ctx| {
                    let fref = ctx.get_argument::<FunctionRef>("name");
                    let args = ctx.get_argument::<CompoundTag>("arguments");
                    run_fn(ctx.get_source(), fref, Some(args))
                }))
                .then(
                    literal("with")
                        .then(
                            literal("storage").then(
                                argument("target", IdentifierArgument)
                                    .executes(|ctx| run_fn_with_data(ctx, "storage", None))
                                    .then(argument("path", NbtPathArgument).executes(|ctx| {
                                        let p = ctx.get_argument::<NbtPath>("path").clone();
                                        run_fn_with_data(ctx, "storage", Some(p))
                                    })),
                            ),
                        )
                        .then(
                            literal("block").then(
                                argument("pos", BlockPosArgument)
                                    .executes(|ctx| run_fn_with_data(ctx, "block", None))
                                    .then(argument("path", NbtPathArgument).executes(|ctx| {
                                        let p = ctx.get_argument::<NbtPath>("path").clone();
                                        run_fn_with_data(ctx, "block", Some(p))
                                    })),
                            ),
                        )
                        .then(
                            literal("entity").then(
                                argument("target", EntityArgument::entity())
                                    .executes(|ctx| run_fn_with_data(ctx, "entity", None))
                                    .then(argument("path", NbtPathArgument).executes(|ctx| {
                                        let p = ctx.get_argument::<NbtPath>("path").clone();
                                        run_fn_with_data(ctx, "entity", Some(p))
                                    })),
                            ),
                        ),
                ),
        );
    dispatcher.register(fn_cmd);

    let ret_cmd = literal::<CommandSourceStack>("return")
        .requires(|s: &CommandSourceStack| s.has_permission(2))
        .then(argument("value", integer()).executes(|ctx| {
            let v = *ctx.get_argument::<i32>("value");
            RETURN_STACK.with(|s| {
                if let Some(top) = s.borrow_mut().last_mut() {
                    *top = Some(v);
                }
            });
            Ok(v)
        }))
        .then(literal("fail").executes(|_ctx| {
            RETURN_STACK.with(|s| {
                if let Some(top) = s.borrow_mut().last_mut() {
                    *top = Some(0);
                }
            });
            Ok(0)
        }))
        .then(
            literal("run").then(argument("command", greedy_string()).executes(|ctx| {
                let raw = ctx.get_argument::<String>("command");
                let src: &CommandSourceStack = ctx.get_source();
                let val = src
                    .runtime()
                    .and_then(|rt| rt.dispatcher())
                    .map_or(0, |d| d.perform_command(src.clone(), raw));
                RETURN_STACK.with(|s| {
                    if let Some(top) = s.borrow_mut().last_mut() {
                        *top = Some(val);
                    }
                });
                Ok(val)
            })),
        );
    dispatcher.register(ret_cmd);

    let sched_cmd = literal::<CommandSourceStack>("schedule")
        .requires(|s: &CommandSourceStack| s.has_permission(2))
        .then(
            literal("function").then(
                argument("function", FunctionArgument).then(
                    argument("time", TimeArgument::time(0))
                        .executes(|ctx| {
                            schedule_fn(
                                ctx.get_source(),
                                ctx.get_argument::<FunctionRef>("function"),
                                *ctx.get_argument::<i32>("time"),
                                true,
                            )
                        })
                        .then(literal("replace").executes(|ctx| {
                            schedule_fn(
                                ctx.get_source(),
                                ctx.get_argument::<FunctionRef>("function"),
                                *ctx.get_argument::<i32>("time"),
                                true,
                            )
                        }))
                        .then(literal("append").executes(|ctx| {
                            schedule_fn(
                                ctx.get_source(),
                                ctx.get_argument::<FunctionRef>("function"),
                                *ctx.get_argument::<i32>("time"),
                                false,
                            )
                        })),
                ),
            ),
        )
        .then(
            literal("clear").then(argument("function", greedy_string()).executes(|ctx| {
                let target = ctx.get_argument::<String>("function");
                let src: &CommandSourceStack = ctx.get_source();
                let Some(rt) = src.runtime() else {
                    return Ok(0);
                };
                let count = rt
                    .functions()
                    .schedule
                    .lock()
                    .expect("sched lock")
                    .clear(target);
                src.send_success(Component::literal(format!(
                    "Cleared {count} scheduled function(s)"
                )));
                Ok(count as i32)
            })),
        );
    dispatcher.register(sched_cmd);
}

fn run_fn(
    src: &CommandSourceStack,
    fref: &FunctionRef,
    args: Option<&CompoundTag>,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let funcs = {
        let lib = rt.functions().library.read().expect("fn lib lock");
        if fref.is_tag {
            lib.get_tag(&fref.id)
        } else {
            lib.get_function(&fref.id).into_iter().collect()
        }
    };
    if funcs.is_empty() {
        src.send_failure(Component::literal(format!(
            "Unknown function '{}'",
            fref.id
        )));
        return Ok(0);
    }
    Ok(execute_function_list(src, &funcs, args))
}

fn run_fn_with_data(
    ctx: &lux_brigadier::CommandContext<CommandSourceStack>,
    kind: &'static str,
    path: Option<NbtPath>,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let src: &CommandSourceStack = ctx.get_source();
    let fref = ctx.get_argument::<FunctionRef>("name");
    let Some(target) = resolve_data_target(ctx, kind) else {
        return Ok(0);
    };
    let Some(comp) = read_target_nbt(src, &target) else {
        return Ok(0);
    };
    let args = if let Some(p) = path {
        let vals = p.get(&Tag::Compound(comp));
        match vals.last() {
            Some(Tag::Compound(c)) => c.clone(),
            _ => return Ok(0),
        }
    } else {
        comp
    };
    run_fn(src, fref, Some(&args))
}

fn schedule_fn(
    src: &CommandSourceStack,
    fref: &FunctionRef,
    delay: i32,
    replace: bool,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let (game_time, _) = rt.world_time();
    let trigger = (game_time.max(0) as u64).saturating_add(delay.max(0) as u64);
    let key = if fref.is_tag {
        format!("#{}", fref.id)
    } else {
        fref.id.to_string()
    };
    rt.functions()
        .schedule
        .lock()
        .expect("sched lock")
        .schedule(key.clone(), fref.is_tag, trigger, replace);
    src.send_success(Component::literal(format!(
        "Scheduled function '{key}' in {delay} tick(s)"
    )));
    Ok(trigger as i32)
}
