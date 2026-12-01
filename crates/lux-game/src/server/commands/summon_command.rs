//! port: net.minecraft.server.commands.SummonCommand @26.3

use lux_brigadier::{ArgumentBuilder, CommandDispatcher, argument, literal};
use lux_core::Vec3;
use lux_core::chat::Component;
use lux_data::builtin_registries::ENTITY_TYPE;

use crate::commands::arguments::extra_arguments::CompoundTagArgument;
use crate::commands::arguments::identifier_argument::IdentifierArgument;
use crate::commands::command_source_stack::CommandSourceStack;
use crate::server::commands::teleport_command::{Vec3Argument, Vec3Coord};
use crate::server::players::player_list::next_entity_id;
use crate::world::entity::sim_entity::{SimEntity, SimEntityKind};

pub fn register(dispatcher: &CommandDispatcher<CommandSourceStack>) {
    dispatcher.register(
        literal::<CommandSourceStack>("summon")
            .requires(|s| s.has_permission(2))
            .then(
                argument::<CommandSourceStack, _>("entity", IdentifierArgument::id())
                    .executes(|ctx| {
                        let name = IdentifierArgument::get_id(ctx, "entity").to_string();
                        let pos = ctx.get_source().pos;
                        execute_summon(ctx.get_source(), &name, pos, None)
                    })
                    .then(
                        argument::<CommandSourceStack, _>("pos", Vec3Argument)
                            .executes(|ctx| {
                                let name = IdentifierArgument::get_id(ctx, "entity").to_string();
                                let coord = *ctx.get_argument::<Vec3Coord>("pos");
                                let pos = coord.resolve(ctx.get_source().pos);
                                execute_summon(ctx.get_source(), &name, pos, None)
                            })
                            .then(
                                argument::<CommandSourceStack, _>("nbt", CompoundTagArgument)
                                    .executes(|ctx| {
                                        let name =
                                            IdentifierArgument::get_id(ctx, "entity").to_string();
                                        let coord = *ctx.get_argument::<Vec3Coord>("pos");
                                        let pos = coord.resolve(ctx.get_source().pos);
                                        let nbt =
                                            ctx.get_argument::<lux_nbt::CompoundTag>("nbt").clone();
                                        execute_summon(ctx.get_source(), &name, pos, Some(nbt))
                                    }),
                            ),
                    ),
            ),
    );
}

fn execute_summon(
    src: &CommandSourceStack,
    raw: &str,
    pos: Vec3,
    nbt: Option<lux_nbt::CompoundTag>,
) -> Result<i32, lux_brigadier::exceptions::CommandSyntaxException> {
    let Some(rt) = src.runtime() else {
        return Ok(0);
    };
    let full = if raw.contains(':') {
        raw.to_string()
    } else {
        format!("minecraft:{raw}")
    };
    if ENTITY_TYPE.id(&full).is_none() {
        src.send_failure(Component::literal(format!("Unknown entity type: {full}")));
        return Ok(0);
    }
    let id = next_entity_id();
    let Some(mut ent) = SimEntity::spawn_by_name(id, &full, pos) else {
        src.send_failure(Component::literal(format!(
            "Entity type {full} is not yet summonable"
        )));
        return Ok(0);
    };
    if let Some(tag) = nbt {
        if let Some(lux_nbt::Tag::String(cn)) = tag.get("CustomName") {
            ent.entity.custom_name = Some(cn.to_string());
        }
        if let SimEntityKind::Mob(ref mut m) = ent.kind {
            if let Some(lux_nbt::Tag::Byte(no_ai)) = tag.get("NoAI") {
                m.ai_enabled = *no_ai == 0;
            }
            if let Some(lux_nbt::Tag::Byte(pers)) = tag.get("PersistenceRequired") {
                m.persistent = *pers != 0;
            }
            if let Some(lux_nbt::Tag::Int(age)) = tag.get("Age") {
                m.age = *age;
            }
            if let Some(lux_nbt::Tag::Float(hp)) = tag.get("Health") {
                m.living.health = (*hp).clamp(0.0, m.living.max_health);
            }
        }
    }
    rt.spawn_sim_entity(ent);
    src.send_success(Component::literal(format!("Summoned new {full}")));
    Ok(1)
}
