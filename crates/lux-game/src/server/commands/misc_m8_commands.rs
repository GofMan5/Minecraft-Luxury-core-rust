//! M8 survival commands: `enchant`, `advancement`, `loot`, `recipe`.

use lux_brigadier::arguments::{integer_min, word};
use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::chat::Component;
use lux_core::{BlockPos, Vec3};

use crate::commands::arguments::block_pos_argument::{BlockPosArgument, BlockPosCoord};
use crate::commands::arguments::entity_argument::EntityArgument;
use crate::commands::arguments::identifier_argument::IdentifierArgument;
use crate::commands::arguments::selector::entity_selector_parser::EntitySelector;
use crate::commands::command_source_stack::{AdvancementMode, CommandSourceStack};
use crate::server::commands::teleport_command::{Vec3Argument, Vec3Coord};
use crate::server::players::player_list::next_entity_id;
use crate::world::entity::sim_entity::{SimEntity, SimEntityKind};
use crate::world::item::enchantment::enchantment_max_level;
use crate::world::level::block::block_entities::BlockEntityDataModel;
use crate::world::level::storage::loot::{LootParams, LootRng};

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    // 1. `/enchant <targets> <enchantment> [<level>]`
    let enchant_cmd = literal::<CommandSourceStack>("enchant")
        .requires(|s: &CommandSourceStack| s.has_permission(2))
        .then(
            argument("targets", EntityArgument::entities()).then(
                argument("enchantment", IdentifierArgument::id())
                    .executes(|ctx| {
                        run_enchant(
                            ctx.get_source(),
                            ctx.get_argument("targets"),
                            ctx.get_argument("enchantment"),
                            1,
                        )
                    })
                    .then(argument("level", integer_min(1)).executes(|ctx| {
                        let lvl = *ctx.get_argument::<i32>("level");
                        run_enchant(
                            ctx.get_source(),
                            ctx.get_argument("targets"),
                            ctx.get_argument("enchantment"),
                            lvl,
                        )
                    })),
            ),
        );
    dispatcher.register(enchant_cmd);

    // 2. `/advancement (grant|revoke) <targets> ...`
    let build_adv_action = |grant: bool| {
        let kw = if grant { "grant" } else { "revoke" };
        literal::<CommandSourceStack>(kw).then(
            argument("targets", EntityArgument::players())
                .then(literal("everything").executes(move |ctx| {
                    run_advancement(
                        ctx.get_source(),
                        ctx.get_argument("targets"),
                        grant,
                        AdvancementMode::Everything,
                        None,
                        None,
                    )
                }))
                .then(
                    literal("only").then(
                        argument("advancement", IdentifierArgument::id())
                            .executes(move |ctx| {
                                let adv: &lux_core::Identifier = ctx.get_argument("advancement");
                                run_advancement(
                                    ctx.get_source(),
                                    ctx.get_argument("targets"),
                                    grant,
                                    AdvancementMode::Only,
                                    Some(adv.to_string()),
                                    None,
                                )
                            })
                            .then(argument("criterion", word()).executes(move |ctx| {
                                let adv: &lux_core::Identifier = ctx.get_argument("advancement");
                                let crit: &String = ctx.get_argument("criterion");
                                run_advancement(
                                    ctx.get_source(),
                                    ctx.get_argument("targets"),
                                    grant,
                                    AdvancementMode::Only,
                                    Some(adv.to_string()),
                                    Some(crit.clone()),
                                )
                            })),
                    ),
                )
                .then(literal("from").then(
                    argument("advancement", IdentifierArgument::id()).executes(move |ctx| {
                        let adv: &lux_core::Identifier = ctx.get_argument("advancement");
                        run_advancement(
                            ctx.get_source(),
                            ctx.get_argument("targets"),
                            grant,
                            AdvancementMode::From,
                            Some(adv.to_string()),
                            None,
                        )
                    }),
                ))
                .then(literal("through").then(
                    argument("advancement", IdentifierArgument::id()).executes(move |ctx| {
                        let adv: &lux_core::Identifier = ctx.get_argument("advancement");
                        run_advancement(
                            ctx.get_source(),
                            ctx.get_argument("targets"),
                            grant,
                            AdvancementMode::Through,
                            Some(adv.to_string()),
                            None,
                        )
                    }),
                ))
                .then(literal("until").then(
                    argument("advancement", IdentifierArgument::id()).executes(move |ctx| {
                        let adv: &lux_core::Identifier = ctx.get_argument("advancement");
                        run_advancement(
                            ctx.get_source(),
                            ctx.get_argument("targets"),
                            grant,
                            AdvancementMode::Until,
                            Some(adv.to_string()),
                            None,
                        )
                    }),
                )),
        )
    };
    let adv_cmd = literal::<CommandSourceStack>("advancement")
        .requires(|s: &CommandSourceStack| s.has_permission(2))
        .then(build_adv_action(true))
        .then(build_adv_action(false));
    dispatcher.register(adv_cmd);

    // 3. `/loot (give <players> | spawn <pos> | insert <pos>) loot <loot_table>`
    let loot_cmd = literal::<CommandSourceStack>("loot")
        .requires(|s: &CommandSourceStack| s.has_permission(2))
        .then(
            literal("give").then(argument("players", EntityArgument::players()).then(
                literal("loot").then(argument("loot_table", IdentifierArgument::id()).executes(
                    |ctx| {
                        let src: &CommandSourceStack = ctx.get_source();
                        let sel: &EntitySelector = ctx.get_argument("players");
                        let table: &lux_core::Identifier = ctx.get_argument("loot_table");
                        let Some(rt) = src.runtime() else {
                            return Ok(0);
                        };
                        let pack = rt.pack();
                        let tid = table.to_string();
                        let players = sel.resolve_players(src);
                        let mut given = 0i32;
                        for (idx, p) in players.iter().enumerate() {
                            let mut rng =
                                LootRng::seeded(rt.world_seed(), BlockPos::ZERO, (idx as u64) + 1);
                            let drops =
                                pack.loot_tables
                                    .roll_table(&tid, &LootParams::default(), &mut rng);
                            for st in drops {
                                if !st.is_empty() {
                                    given += st.count();
                                    rt.give_item(p.uuid, st);
                                }
                            }
                        }
                        src.send_success(Component::literal(format!(
                            "Dropped {given} item(s) from {tid}"
                        )));
                        Ok(given)
                    },
                )),
            )),
        )
        .then(
            literal("spawn").then(argument("pos", Vec3Argument).then(literal("loot").then(
                argument("loot_table", IdentifierArgument::id()).executes(|ctx| {
                    let src: &CommandSourceStack = ctx.get_source();
                    let vpos = ctx.get_argument::<Vec3Coord>("pos").resolve(src.pos);
                    let table: &lux_core::Identifier = ctx.get_argument("loot_table");
                    let Some(rt) = src.runtime() else {
                        return Ok(0);
                    };
                    let pack = rt.pack();
                    let tid = table.to_string();
                    let mut rng = LootRng::seeded(
                        rt.world_seed(),
                        BlockPos::new(vpos.x as i32, vpos.y as i32, vpos.z as i32),
                        7,
                    );
                    let drops = pack
                        .loot_tables
                        .roll_table(&tid, &LootParams::default(), &mut rng);
                    let mut count = 0i32;
                    for st in drops {
                        if !st.is_empty() {
                            count += 1;
                            rt.spawn_sim_entity(SimEntity::new(
                                next_entity_id(),
                                vpos,
                                Vec3::new(0.0, 0.15, 0.0),
                                SimEntityKind::Item {
                                    stack: st,
                                    pickup_delay: 10,
                                    age: 0,
                                },
                            ));
                        }
                    }
                    src.send_success(Component::literal(format!(
                        "Spawned {count} loot stack(s) from {tid}"
                    )));
                    Ok(count)
                }),
            ))),
        )
        .then(
            literal("insert").then(argument("pos", BlockPosArgument).then(literal("loot").then(
                argument("loot_table", IdentifierArgument::id()).executes(|ctx| {
                    let src: &CommandSourceStack = ctx.get_source();
                    let pos: BlockPos = ctx.get_argument::<BlockPosCoord>("pos").resolve(src.pos);
                    let table: &lux_core::Identifier = ctx.get_argument("loot_table");
                    let Some(rt) = src.runtime() else {
                        return Ok(0);
                    };
                    let pack = rt.pack();
                    let tid = table.to_string();
                    let mut rng = LootRng::seeded(rt.world_seed(), pos, 13);
                    let drops = pack
                        .loot_tables
                        .roll_table(&tid, &LootParams::default(), &mut rng);
                    let mut inserted = 0i32;
                    if let Some(mut model) = rt.chunks().get_block_entity_model(pos) {
                        let insert_slice = |slots: &mut [lux_core::ItemStack]| -> i32 {
                            let mut n = 0;
                            for st in &drops {
                                if st.is_empty() {
                                    continue;
                                }
                                if let Some(empty) = slots.iter_mut().find(|s| s.is_empty()) {
                                    *empty = st.clone();
                                    n += 1;
                                }
                            }
                            n
                        };
                        match &mut model {
                            BlockEntityDataModel::Chest { items, .. } => {
                                inserted = insert_slice(items);
                            }
                            BlockEntityDataModel::Dispenser { items, .. } => {
                                inserted = insert_slice(items);
                            }
                            BlockEntityDataModel::Furnace { items, .. } => {
                                inserted = insert_slice(items);
                            }
                            BlockEntityDataModel::BrewingStand { items, .. } => {
                                inserted = insert_slice(items);
                            }
                            _ => {}
                        }
                        rt.chunks().put_block_entity_model(&model);
                    }
                    src.send_success(Component::literal(format!(
                        "Inserted {inserted} stack(s) into container"
                    )));
                    Ok(inserted)
                }),
            ))),
        );
    dispatcher.register(loot_cmd);

    // 4. `/recipe (give|take) <targets> (<recipe>|*)`
    let build_recipe_action = |give: bool| {
        let kw = if give { "give" } else { "take" };
        literal::<CommandSourceStack>(kw).then(
            argument("targets", EntityArgument::players())
                .then(literal("*").executes(move |ctx| {
                    run_recipe(ctx.get_source(), ctx.get_argument("targets"), give, None)
                }))
                .then(
                    argument("recipe", IdentifierArgument::id()).executes(move |ctx| {
                        let rec: &lux_core::Identifier = ctx.get_argument("recipe");
                        run_recipe(
                            ctx.get_source(),
                            ctx.get_argument("targets"),
                            give,
                            Some(rec.to_string()),
                        )
                    }),
                ),
        )
    };
    let recipe_cmd = literal::<CommandSourceStack>("recipe")
        .requires(|s: &CommandSourceStack| s.has_permission(2))
        .then(build_recipe_action(true))
        .then(build_recipe_action(false));
    dispatcher.register(recipe_cmd);
}

fn run_enchant(
    src: &CommandSourceStack,
    sel: &EntitySelector,
    ench: &lux_core::Identifier,
    level: i32,
) -> Result<i32, lux_brigadier::exceptions::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let pack = rt.pack();
    let full = ench.to_string();
    let Some(&ench_id) = pack.enchantment_ids.get(&full) else {
        src.send_failure(Component::literal(format!("Unknown enchantment: {full}")));
        return Ok(0);
    };
    let max_lvl = enchantment_max_level(&full);
    if level > max_lvl {
        src.send_failure(Component::literal(format!(
            "Level {level} exceeds max level {max_lvl} for {full}"
        )));
        return Ok(0);
    }
    let players = sel.resolve_players(src);
    let count = players.len() as i32;
    for p in players {
        rt.enchant_item(p.uuid, ench_id, level);
    }
    src.send_success(Component::literal(format!(
        "Applied enchantment {full} {level} to {count} target(s)"
    )));
    Ok(count)
}

fn run_advancement(
    src: &CommandSourceStack,
    sel: &EntitySelector,
    grant: bool,
    mode: AdvancementMode,
    adv_id: Option<String>,
    crit: Option<String>,
) -> Result<i32, lux_brigadier::exceptions::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let pack = rt.pack();
    if let Some(ref id) = adv_id
        && !pack.advancements.entries.contains_key(id)
    {
        src.send_failure(Component::literal(format!("Unknown advancement: {id}")));
        return Ok(0);
    }
    let players = sel.resolve_players(src);
    let count = players.len() as i32;
    for p in players {
        rt.advancement_op(p.uuid, grant, mode, adv_id.clone(), crit.clone());
    }
    let verb = if grant { "Granted" } else { "Revoked" };
    src.send_success(Component::literal(format!(
        "{verb} advancement for {count} player(s)"
    )));
    Ok(count)
}

fn run_recipe(
    src: &CommandSourceStack,
    sel: &EntitySelector,
    give: bool,
    recipe_id: Option<String>,
) -> Result<i32, lux_brigadier::exceptions::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let pack = rt.pack();
    if let Some(ref id) = recipe_id
        && let Ok(parsed) = lux_core::Identifier::parse(id)
        && pack.recipes.recipe_index(&parsed).is_none()
    {
        src.send_failure(Component::literal(format!("Unknown recipe: {id}")));
        return Ok(0);
    }
    let players = sel.resolve_players(src);
    let count = players.len() as i32;
    for p in players {
        rt.recipe_op(p.uuid, give, recipe_id.clone());
    }
    let verb = if give { "Unlocked" } else { "Took" };
    src.send_success(Component::literal(format!(
        "{verb} recipe(s) for {count} player(s)"
    )));
    Ok(count)
}
