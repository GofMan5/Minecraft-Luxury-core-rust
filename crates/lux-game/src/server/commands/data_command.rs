//! port: net.minecraft.server.commands.data.DataCommands @26.3

use lux_brigadier::arguments::{double_arg, integer};
use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_codec::snbt;
use lux_core::chat::Component;
use lux_core::{BlockPos, Identifier};
use lux_nbt::{CompoundTag, Tag};

use crate::commands::arguments::block_pos_argument::{BlockPosArgument, BlockPosCoord};
use crate::commands::arguments::entity_argument::EntityArgument;
use crate::commands::arguments::extra_arguments::{
    CompoundTagArgument, NbtPathArgument, NbtTagArgument,
};
use crate::commands::arguments::identifier_argument::IdentifierArgument;
use crate::commands::arguments::nbt_path::{NbtPath, merge_compound};
use crate::commands::arguments::selector::entity_selector_parser::{
    EntitySelector, snapshot_to_basic_nbt,
};
use crate::commands::command_source_stack::CommandSourceStack;
use crate::world::level::block::block_entities::BlockEntityDataModel;

#[derive(Clone)]
pub enum DataSourceTarget {
    Block(BlockPos),
    Entity(i32, CompoundTag),
    Storage(Identifier),
}

pub fn read_target_nbt(src: &CommandSourceStack, target: &DataSourceTarget) -> Option<CompoundTag> {
    let rt = src.runtime()?;
    match target {
        DataSourceTarget::Block(pos) => rt
            .chunks()
            .get_block_entity_model(*pos)
            .map(|m| m.to_anvil_nbt()),
        DataSourceTarget::Entity(_, tag) => Some(tag.clone()),
        DataSourceTarget::Storage(id) => Some(rt.storage().get(id)),
    }
}

pub fn write_target_nbt(src: &CommandSourceStack, target: &DataSourceTarget, tag: CompoundTag) {
    let Some(rt) = src.runtime() else {
        return;
    };
    match target {
        DataSourceTarget::Block(pos) => {
            if BlockEntityDataModel::from_anvil_nbt(&tag).is_some() {
                rt.set_block_nbt(*pos, tag);
            }
        }
        DataSourceTarget::Entity(eid, _) => {
            rt.merge_entity_nbt(*eid, tag);
        }
        DataSourceTarget::Storage(id) => {
            rt.storage().set(id, tag);
        }
    }
}

fn tag_as_f64(tag: &Tag) -> Option<f64> {
    match tag {
        Tag::Byte(v) => Some(f64::from(*v)),
        Tag::Short(v) => Some(f64::from(*v)),
        Tag::Int(v) => Some(f64::from(*v)),
        Tag::Long(v) => Some(*v as f64),
        Tag::Float(v) => Some(f64::from(*v)),
        Tag::Double(v) => Some(*v),
        _ => None,
    }
}

fn tag_metric(tag: &Tag) -> i32 {
    match tag {
        Tag::Compound(c) => c.len() as i32,
        Tag::List(l) => l.0.len() as i32,
        Tag::ByteArray(a) => a.len() as i32,
        Tag::IntArray(a) => a.len() as i32,
        Tag::LongArray(a) => a.len() as i32,
        Tag::String(s) => s.as_str().map_or(0, |st| st.chars().count() as i32),
        other => tag_as_f64(other).unwrap_or(0.0).floor() as i32,
    }
}

pub fn resolve_data_target(
    ctx: &lux_brigadier::CommandContext<CommandSourceStack>,
    kind: &str,
) -> Option<DataSourceTarget> {
    let src = ctx.get_source();
    match kind {
        "block" => {
            let pos = ctx.get_argument::<BlockPosCoord>("pos").resolve(src.pos);
            Some(DataSourceTarget::Block(pos))
        }
        "entity" => {
            let sel = ctx.get_argument::<EntitySelector>("target");
            let ents = sel.resolve_entities(src);
            ents.first()
                .map(|e| DataSourceTarget::Entity(e.entity_id, snapshot_to_basic_nbt(e)))
        }
        "storage" => Some(DataSourceTarget::Storage(
            ctx.get_argument::<Identifier>("target").clone(),
        )),
        _ => None,
    }
}

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    let mut get_cmd = literal("get");
    let mut merge_cmd = literal("merge");
    let mut remove_cmd = literal("remove");
    let mut modify_cmd = literal("modify");

    // Build `get` branches cleanly across (block, entity, storage)
    get_cmd = get_cmd
        .then(
            literal("block").then(
                argument("pos", BlockPosArgument)
                    .executes(|ctx| {
                        data_get(
                            ctx.get_source(),
                            resolve_data_target(ctx, "block"),
                            None,
                            None,
                        )
                    })
                    .then(
                        argument("path", NbtPathArgument)
                            .executes(|ctx| {
                                let path = ctx.get_argument::<NbtPath>("path").clone();
                                data_get(
                                    ctx.get_source(),
                                    resolve_data_target(ctx, "block"),
                                    Some(path),
                                    None,
                                )
                            })
                            .then(argument("scale", double_arg()).executes(|ctx| {
                                let path = ctx.get_argument::<NbtPath>("path").clone();
                                let scale = *ctx.get_argument::<f64>("scale");
                                data_get(
                                    ctx.get_source(),
                                    resolve_data_target(ctx, "block"),
                                    Some(path),
                                    Some(scale),
                                )
                            })),
                    ),
            ),
        )
        .then(
            literal("entity").then(
                argument("target", EntityArgument::entity())
                    .executes(|ctx| {
                        data_get(
                            ctx.get_source(),
                            resolve_data_target(ctx, "entity"),
                            None,
                            None,
                        )
                    })
                    .then(
                        argument("path", NbtPathArgument)
                            .executes(|ctx| {
                                let path = ctx.get_argument::<NbtPath>("path").clone();
                                data_get(
                                    ctx.get_source(),
                                    resolve_data_target(ctx, "entity"),
                                    Some(path),
                                    None,
                                )
                            })
                            .then(argument("scale", double_arg()).executes(|ctx| {
                                let path = ctx.get_argument::<NbtPath>("path").clone();
                                let scale = *ctx.get_argument::<f64>("scale");
                                data_get(
                                    ctx.get_source(),
                                    resolve_data_target(ctx, "entity"),
                                    Some(path),
                                    Some(scale),
                                )
                            })),
                    ),
            ),
        )
        .then(
            literal("storage").then(
                argument("target", IdentifierArgument)
                    .executes(|ctx| {
                        data_get(
                            ctx.get_source(),
                            resolve_data_target(ctx, "storage"),
                            None,
                            None,
                        )
                    })
                    .then(
                        argument("path", NbtPathArgument)
                            .executes(|ctx| {
                                let path = ctx.get_argument::<NbtPath>("path").clone();
                                data_get(
                                    ctx.get_source(),
                                    resolve_data_target(ctx, "storage"),
                                    Some(path),
                                    None,
                                )
                            })
                            .then(argument("scale", double_arg()).executes(|ctx| {
                                let path = ctx.get_argument::<NbtPath>("path").clone();
                                let scale = *ctx.get_argument::<f64>("scale");
                                data_get(
                                    ctx.get_source(),
                                    resolve_data_target(ctx, "storage"),
                                    Some(path),
                                    Some(scale),
                                )
                            })),
                    ),
            ),
        );

    merge_cmd = merge_cmd
        .then(
            literal("block").then(argument("pos", BlockPosArgument).then(
                argument("nbt", CompoundTagArgument).executes(|ctx| {
                    let nbt = ctx.get_argument::<CompoundTag>("nbt").clone();
                    data_merge(ctx.get_source(), resolve_data_target(ctx, "block"), nbt)
                }),
            )),
        )
        .then(
            literal("entity").then(argument("target", EntityArgument::entity()).then(
                argument("nbt", CompoundTagArgument).executes(|ctx| {
                    let nbt = ctx.get_argument::<CompoundTag>("nbt").clone();
                    data_merge(ctx.get_source(), resolve_data_target(ctx, "entity"), nbt)
                }),
            )),
        )
        .then(
            literal("storage").then(argument("target", IdentifierArgument).then(
                argument("nbt", CompoundTagArgument).executes(|ctx| {
                    let nbt = ctx.get_argument::<CompoundTag>("nbt").clone();
                    data_merge(ctx.get_source(), resolve_data_target(ctx, "storage"), nbt)
                }),
            )),
        );

    remove_cmd = remove_cmd
        .then(
            literal("block").then(argument("pos", BlockPosArgument).then(
                argument("path", NbtPathArgument).executes(|ctx| {
                    let path = ctx.get_argument::<NbtPath>("path").clone();
                    data_remove(ctx.get_source(), resolve_data_target(ctx, "block"), &path)
                }),
            )),
        )
        .then(
            literal("entity").then(argument("target", EntityArgument::entity()).then(
                argument("path", NbtPathArgument).executes(|ctx| {
                    let path = ctx.get_argument::<NbtPath>("path").clone();
                    data_remove(ctx.get_source(), resolve_data_target(ctx, "entity"), &path)
                }),
            )),
        )
        .then(
            literal("storage").then(argument("target", IdentifierArgument).then(
                argument("path", NbtPathArgument).executes(|ctx| {
                    let path = ctx.get_argument::<NbtPath>("path").clone();
                    data_remove(ctx.get_source(), resolve_data_target(ctx, "storage"), &path)
                }),
            )),
        );

    modify_cmd =
        modify_cmd
            .then(
                literal("block")
                    .then(argument("pos", BlockPosArgument).then(build_modify_ops("block"))),
            )
            .then(literal("entity").then(
                argument("target", EntityArgument::entity()).then(build_modify_ops("entity")),
            ))
            .then(
                literal("storage")
                    .then(argument("target", IdentifierArgument).then(build_modify_ops("storage"))),
            );

    let root = literal("data")
        .requires(|s: &CommandSourceStack| s.has_permission(2))
        .then(get_cmd)
        .then(merge_cmd)
        .then(remove_cmd)
        .then(modify_cmd);
    dispatcher.register(root);
}

#[derive(Clone, Copy)]
enum ModifyKind {
    Set,
    Merge,
    Append,
    Prepend,
    Insert,
}

fn build_modify_ops(
    target_kind: &'static str,
) -> lux_brigadier::RequiredArgumentBuilder<CommandSourceStack> {
    let make_op = |op: ModifyKind| {
        let branch = match op {
            ModifyKind::Set => literal("set"),
            ModifyKind::Merge => literal("merge"),
            ModifyKind::Append => literal("append"),
            ModifyKind::Prepend => literal("prepend"),
            ModifyKind::Insert => literal("insert"),
        };
        let add_sources = |node: lux_brigadier::LiteralArgumentBuilder<CommandSourceStack>| {
            node.then(
                literal("value").then(argument("value", NbtTagArgument).executes(move |ctx| {
                    let val = ctx.get_argument::<Tag>("value").clone();
                    run_modify_value(ctx, target_kind, op, vec![val])
                })),
            )
            .then(
                literal("from")
                    .then(
                        literal("block").then(
                            argument("sourcePos", BlockPosArgument)
                                .executes(move |ctx| {
                                    run_modify_from(ctx, target_kind, op, "block", None)
                                })
                                .then(argument("sourcePath", NbtPathArgument).executes(
                                    move |ctx| {
                                        let sp = ctx.get_argument::<NbtPath>("sourcePath").clone();
                                        run_modify_from(ctx, target_kind, op, "block", Some(sp))
                                    },
                                )),
                        ),
                    )
                    .then(
                        literal("entity").then(
                            argument("source", EntityArgument::entity())
                                .executes(move |ctx| {
                                    run_modify_from(ctx, target_kind, op, "entity", None)
                                })
                                .then(argument("sourcePath", NbtPathArgument).executes(
                                    move |ctx| {
                                        let sp = ctx.get_argument::<NbtPath>("sourcePath").clone();
                                        run_modify_from(ctx, target_kind, op, "entity", Some(sp))
                                    },
                                )),
                        ),
                    )
                    .then(
                        literal("storage").then(
                            argument("source", IdentifierArgument)
                                .executes(move |ctx| {
                                    run_modify_from(ctx, target_kind, op, "storage", None)
                                })
                                .then(argument("sourcePath", NbtPathArgument).executes(
                                    move |ctx| {
                                        let sp = ctx.get_argument::<NbtPath>("sourcePath").clone();
                                        run_modify_from(ctx, target_kind, op, "storage", Some(sp))
                                    },
                                )),
                        ),
                    ),
            )
        };
        if matches!(op, ModifyKind::Insert) {
            return literal("insert").then(
                argument("index", integer())
                    .then(
                        literal("value").then(argument("value", NbtTagArgument).executes(
                            move |ctx| {
                                let val = ctx.get_argument::<Tag>("value").clone();
                                run_modify_value(ctx, target_kind, ModifyKind::Insert, vec![val])
                            },
                        )),
                    )
                    .then(
                        literal("from").then(
                            literal("storage").then(
                                argument("source", IdentifierArgument)
                                    .executes(move |ctx| {
                                        run_modify_from(
                                            ctx,
                                            target_kind,
                                            ModifyKind::Insert,
                                            "storage",
                                            None,
                                        )
                                    })
                                    .then(argument("sourcePath", NbtPathArgument).executes(
                                        move |ctx| {
                                            let sp =
                                                ctx.get_argument::<NbtPath>("sourcePath").clone();
                                            run_modify_from(
                                                ctx,
                                                target_kind,
                                                ModifyKind::Insert,
                                                "storage",
                                                Some(sp),
                                            )
                                        },
                                    )),
                            ),
                        ),
                    ),
            );
        }
        add_sources(branch)
    };

    argument("targetPath", NbtPathArgument)
        .then(make_op(ModifyKind::Set))
        .then(make_op(ModifyKind::Merge))
        .then(make_op(ModifyKind::Append))
        .then(make_op(ModifyKind::Prepend))
        .then(make_op(ModifyKind::Insert))
}

fn run_modify_from(
    ctx: &lux_brigadier::CommandContext<CommandSourceStack>,
    target_kind: &'static str,
    op: ModifyKind,
    source_kind: &'static str,
    source_path: Option<NbtPath>,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let src = ctx.get_source();
    let source_target = match source_kind {
        "block" => {
            let p = ctx
                .get_argument::<BlockPosCoord>("sourcePos")
                .resolve(src.pos);
            Some(DataSourceTarget::Block(p))
        }
        "entity" => {
            let sel = ctx.get_argument::<EntitySelector>("source");
            sel.resolve_entities(src)
                .first()
                .map(|e| DataSourceTarget::Entity(e.entity_id, snapshot_to_basic_nbt(e)))
        }
        "storage" => Some(DataSourceTarget::Storage(
            ctx.get_argument::<Identifier>("source").clone(),
        )),
        _ => None,
    };
    let Some(st) = source_target else {
        return Ok(0);
    };
    let Some(comp) = read_target_nbt(src, &st) else {
        return Ok(0);
    };
    let root = Tag::Compound(comp);
    let values = if let Some(sp) = source_path {
        sp.get(&root)
    } else {
        vec![root]
    };
    if values.is_empty() {
        return Ok(0);
    }
    run_modify_value(ctx, target_kind, op, values)
}

fn run_modify_value(
    ctx: &lux_brigadier::CommandContext<CommandSourceStack>,
    target_kind: &'static str,
    op: ModifyKind,
    values: Vec<Tag>,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let src = ctx.get_source();
    let Some(target) = resolve_data_target(ctx, target_kind) else {
        return Ok(0);
    };
    let path = ctx.get_argument::<NbtPath>("targetPath").clone();
    let Some(comp) = read_target_nbt(src, &target) else {
        return Ok(0);
    };
    let mut root = Tag::Compound(comp);
    let changed = match op {
        ModifyKind::Set => {
            let v = values.last().cloned().unwrap_or(Tag::End);
            path.set(&mut root, &v).unwrap_or(0)
        }
        ModifyKind::Append => path.insert(-1, &mut root, &values).unwrap_or(0),
        ModifyKind::Prepend => path.insert(0, &mut root, &values).unwrap_or(0),
        ModifyKind::Insert => {
            let idx = *ctx.get_argument::<i32>("index");
            path.insert(idx, &mut root, &values).unwrap_or(0)
        }
        ModifyKind::Merge => {
            let existing = path.get(&root);
            let mut count = 0usize;
            for item in existing {
                if let (Tag::Compound(mut base), Some(Tag::Compound(inc))) = (item, values.last()) {
                    merge_compound(&mut base, inc);
                    count += path.set(&mut root, &Tag::Compound(base)).unwrap_or(0);
                }
            }
            if count == 0
                && let Some(Tag::Compound(inc)) = values.last()
            {
                count = path
                    .set(&mut root, &Tag::Compound(inc.clone()))
                    .unwrap_or(0);
            }
            count
        }
    };
    if let Tag::Compound(out) = root {
        write_target_nbt(src, &target, out);
    }
    src.send_success(Component::literal(format!(
        "Modified block/entity/storage data ({changed})"
    )));
    Ok(changed as i32)
}

fn data_get(
    src: &CommandSourceStack,
    target: Option<DataSourceTarget>,
    path: Option<NbtPath>,
    scale: Option<f64>,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(t) = target else {
        src.send_failure(Component::literal("Target not found"));
        return Ok(0);
    };
    let Some(comp) = read_target_nbt(src, &t) else {
        src.send_failure(Component::literal("Target has no data"));
        return Ok(0);
    };
    let root = Tag::Compound(comp);
    let Some(path) = path else {
        let formatted = snbt::format(&root);
        src.send_success(Component::literal(formatted));
        return Ok(1);
    };
    let vals = path.get(&root);
    if vals.is_empty() {
        src.send_failure(Component::literal(format!(
            "Found no elements matching {}",
            path.raw
        )));
        return Ok(0);
    }
    let val = &vals[vals.len() - 1];
    if let Some(sc) = scale {
        if let Some(n) = tag_as_f64(val) {
            let scaled = (n * sc).floor() as i32;
            src.send_success(Component::literal(format!(
                "{} after scaling is {scaled}",
                path.raw
            )));
            return Ok(scaled);
        }
        src.send_failure(Component::literal("Tag is not a number"));
        return Ok(0);
    }
    src.send_success(Component::literal(format!(
        "{}: {}",
        path.raw,
        snbt::format(val)
    )));
    Ok(tag_metric(val))
}

fn data_merge(
    src: &CommandSourceStack,
    target: Option<DataSourceTarget>,
    incoming: CompoundTag,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(t) = target else {
        return Ok(0);
    };
    let mut base = read_target_nbt(src, &t).unwrap_or_default();
    let before = base.clone();
    merge_compound(&mut base, &incoming);
    if base == before {
        return Ok(0);
    }
    write_target_nbt(src, &t, base);
    src.send_success(Component::literal("Merged data"));
    Ok(1)
}

fn data_remove(
    src: &CommandSourceStack,
    target: Option<DataSourceTarget>,
    path: &NbtPath,
) -> Result<i32, lux_brigadier::CommandSyntaxException> {
    let Some(t) = target else {
        return Ok(0);
    };
    let Some(comp) = read_target_nbt(src, &t) else {
        return Ok(0);
    };
    let mut root = Tag::Compound(comp);
    let removed = path.remove(&mut root);
    if removed > 0
        && let Tag::Compound(out) = root
    {
        write_target_nbt(src, &t, out);
        src.send_success(Component::literal(format!("Removed {removed} tag(s)")));
    }
    Ok(removed as i32)
}
