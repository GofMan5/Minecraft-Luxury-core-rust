//! port: net.minecraft.commands.Commands @26.3

use std::sync::{Arc, OnceLock};

use indexmap::IndexMap;
use lux_brigadier::tree::CommandNode as BrigNode;
use lux_brigadier::{CommandDispatcher, StringReader};
use lux_core::chat::Component;
use lux_data::builtin_registries::COMMAND_ARGUMENT_TYPE;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::play::Commands as CommandsPacket;
use lux_protocol::types::command_node::flags;
use lux_protocol::types::{ArgumentProps, CommandNode as WireNode, NodeStub, StringType};

use crate::commands::arguments::block_pos_argument::BlockPosArgument;
use crate::commands::arguments::block_state_argument::{BlockStateArgument, ItemInputArgument};
use crate::commands::arguments::entity_argument::EntityArgument;
use crate::commands::arguments::extra_arguments::{
    AngleArgument, ComponentArgument, CompoundTagArgument, DimensionArgument, EntityAnchorArgument,
    FloatRangeArgument, FunctionArgument, IntRangeArgument, NbtPathArgument, NbtTagArgument,
    ObjectiveArgument, ObjectiveCriteriaArgument, OperationArgument, RotationArgument,
    ScoreHolderArgument, ScoreboardSlotArgument, SwizzleArgument, TeamArgument, TeamColorArgument,
    TimeArgument,
};
use crate::commands::arguments::game_mode_argument::GameModeArgument;
use crate::commands::arguments::message_argument::MessageArgument;
use crate::commands::command_source_stack::CommandSourceStack;
use crate::server::commands::{
    admin_commands, attribute_command, bossbar_command, clear_command, clone_command,
    damage_command, data_command, effect_command, emote_commands, execute_command, fill_command,
    function_command, game_mode_command, gamerule_command, give_command, help_command,
    item_command, kick_command, kill_command, list_players_command, locate_command,
    misc_m7_commands, misc_m8_commands, msg_command, reload_command, say_command,
    scoreboard_command, set_block_command, stop_command, summon_command, team_command,
    teleport_command, tick_command, worldborder_command,
};

/// `ServerCommand` dispatcher & wire tree serializer (`net.minecraft.commands.Commands`).
pub struct Commands {
    pub dispatcher: CommandDispatcher<CommandSourceStack>,
    cached_frames: [OnceLock<PreparedFrame>; 5],
}

impl Default for Commands {
    fn default() -> Self {
        Self::new()
    }
}

impl Commands {
    pub fn new() -> Self {
        let mut dispatcher: CommandDispatcher<CommandSourceStack> = CommandDispatcher::new();
        dispatcher.set_consumer(Arc::new(|ctx, success, value| {
            ctx.get_source().notify_complete(success, value);
        }));
        help_command::register(&dispatcher);
        list_players_command::register(&dispatcher);
        say_command::register(&dispatcher);
        emote_commands::register(&dispatcher);
        msg_command::register(&dispatcher);
        kick_command::register(&dispatcher);
        stop_command::register(&dispatcher);
        reload_command::register(&dispatcher);
        game_mode_command::register(&dispatcher);
        teleport_command::register(&dispatcher);
        give_command::register(&dispatcher);
        clear_command::register(&dispatcher);
        set_block_command::register(&dispatcher);
        fill_command::register(&dispatcher);
        clone_command::register(&dispatcher);
        item_command::register(&dispatcher);
        summon_command::register(&dispatcher);
        kill_command::register(&dispatcher);
        damage_command::register(&dispatcher);
        effect_command::register(&dispatcher);
        attribute_command::register(&dispatcher);
        scoreboard_command::register(&dispatcher);
        team_command::register(&dispatcher);
        bossbar_command::register(&dispatcher);
        gamerule_command::register(&dispatcher);
        data_command::register(&dispatcher);
        tick_command::register(&dispatcher);
        function_command::register(&dispatcher);
        execute_command::register(&dispatcher);
        locate_command::register(&dispatcher);
        worldborder_command::register(&dispatcher);
        misc_m7_commands::register(&dispatcher);
        misc_m8_commands::register(&dispatcher);
        admin_commands::register(&dispatcher);
        Self {
            dispatcher,
            cached_frames: std::array::from_fn(|_| OnceLock::new()),
        }
    }

    /// Returns a cached, precompressed `Commands` frame for `permission_level` (`0..=4`).
    pub fn packet_frame(&self, permission_level: u8) -> PreparedFrame {
        let lvl = permission_level.min(4);
        self.cached_frames[usize::from(lvl)]
            .get_or_init(|| {
                let frame = PreparedFrame::new(&self.to_packet(lvl)).expect("commands frame");
                frame.precompress();
                frame
            })
            .clone()
    }

    pub fn suggestions(
        &self,
        source: &CommandSourceStack,
        raw: &str,
    ) -> lux_brigadier::suggestion::Suggestions {
        let trimmed = raw.strip_prefix('/').unwrap_or(raw);
        let reader = StringReader::new(trimmed);
        let parse = self.dispatcher.parse_reader(reader, source.clone());
        let mut suggs = self.dispatcher.get_completion_suggestions(&parse);
        if trimmed != raw {
            // Adjust range start offset by 1 to account for stripped leading '/'
            let rng = suggs.get_range();
            let shifted_range = lux_brigadier::context::StringRange::between(
                rng.get_start() + 1,
                rng.get_end() + 1,
            );
            let list = suggs
                .get_list()
                .iter()
                .map(|s| {
                    lux_brigadier::suggestion::Suggestion::new(
                        shifted_range,
                        s.get_text(),
                        s.get_tooltip().cloned(),
                    )
                })
                .collect();
            suggs = lux_brigadier::suggestion::Suggestions::new(shifted_range, list);
        }
        suggs
    }

    // port: net.minecraft.commands.Commands#performPrefixedCommand h=3e52a267
    pub fn perform_command(&self, source: CommandSourceStack, raw: &str) -> i32 {
        let trimmed = raw.strip_prefix('/').unwrap_or(raw);
        let reader = StringReader::new(trimmed);
        match self.dispatcher.execute_reader(reader, source.clone()) {
            Ok(v) => v,
            Err(e) => {
                source.send_failure(Component::literal(e.to_string()));
                0
            }
        }
    }

    // port: net.minecraft.commands.Commands#sendCommands h=b219361f
    pub fn to_packet(&self, permission_level: u8) -> CommandsPacket {
        let source = CommandSourceStack::dummy_for_permission(permission_level);
        let root = self.dispatcher.get_root();
        let mut nodes_by_ptr: IndexMap<usize, i32> = IndexMap::new();
        let mut queue: Vec<Arc<BrigNode<CommandSourceStack>>> = Vec::new();

        fn collect(
            node: &Arc<BrigNode<CommandSourceStack>>,
            nodes_by_ptr: &mut IndexMap<usize, i32>,
            queue: &mut Vec<Arc<BrigNode<CommandSourceStack>>>,
        ) {
            let ptr = Arc::as_ptr(node) as usize;
            if nodes_by_ptr.contains_key(&ptr) {
                return;
            }
            let idx = queue.len() as i32;
            nodes_by_ptr.insert(ptr, idx);
            queue.push(Arc::clone(node));
            for child in node.get_children() {
                collect(&child, nodes_by_ptr, queue);
            }
            if let Some(redir) = node.get_redirect() {
                collect(redir, nodes_by_ptr, queue);
            }
        }

        collect(root, &mut nodes_by_ptr, &mut queue);

        let mut entries = Vec::with_capacity(queue.len());
        for node in &queue {
            let mut node_flags: i8 = 0;
            if let Some(redir) = node.get_redirect() {
                let _ = redir;
                node_flags |= flags::REDIRECT;
            }
            if node.get_command().is_some() {
                node_flags |= flags::EXECUTABLE;
            }
            if !node.can_use(&source) {
                node_flags |= flags::RESTRICTED;
            }

            let stub = if node.is_root() {
                NodeStub::None
            } else if let Some(lit) = node.get_literal() {
                node_flags |= 1;
                NodeStub::Literal(lit.to_string())
            } else if let Some(arg_ty) = node.get_type() {
                node_flags |= 2;
                let (parser_name, props) = argument_wire_spec(arg_ty.as_ref());
                let parser = COMMAND_ARGUMENT_TYPE.id(parser_name).unwrap_or(0);
                NodeStub::Argument {
                    name: node.get_name().to_string(),
                    parser,
                    props,
                    suggestions: None,
                }
            } else {
                NodeStub::None
            };

            let children: Vec<i32> = node
                .get_children()
                .iter()
                .filter_map(|c| nodes_by_ptr.get(&(Arc::as_ptr(c) as usize)).copied())
                .collect();
            let redirect = node
                .get_redirect()
                .and_then(|r| nodes_by_ptr.get(&(Arc::as_ptr(r) as usize)).copied())
                .unwrap_or(0);

            entries.push(WireNode {
                flags: node_flags,
                children,
                redirect,
                stub,
            });
        }

        CommandsPacket {
            entries,
            root_index: 0,
        }
    }
}

fn argument_wire_spec(
    ty: &dyn lux_brigadier::arguments::ErasedArgumentType<CommandSourceStack>,
) -> (&'static str, ArgumentProps) {
    let any = ty.as_any();
    if let Some(e) = any.downcast_ref::<EntityArgument>() {
        ("minecraft:entity", ArgumentProps::Flags(e.flags_byte()))
    } else if any.is::<GameModeArgument>() {
        ("minecraft:game_mode", ArgumentProps::None)
    } else if any.is::<MessageArgument>() {
        ("minecraft:message", ArgumentProps::None)
    } else if any.is::<teleport_command::Vec3Argument>() {
        ("minecraft:vec3", ArgumentProps::None)
    } else if any.is::<BlockPosArgument>() {
        ("minecraft:block_pos", ArgumentProps::None)
    } else if any.is::<BlockStateArgument>() {
        ("minecraft:block_state", ArgumentProps::None)
    } else if any.is::<ItemInputArgument>() {
        ("minecraft:item_stack", ArgumentProps::None)
    } else if any.is::<crate::commands::arguments::identifier_argument::IdentifierArgument>() {
        ("minecraft:resource_location", ArgumentProps::None)
    } else if any.is::<NbtPathArgument>() {
        ("minecraft:nbt_path", ArgumentProps::None)
    } else if any.is::<CompoundTagArgument>() {
        ("minecraft:nbt_compound_tag", ArgumentProps::None)
    } else if any.is::<NbtTagArgument>() {
        ("minecraft:nbt_tag", ArgumentProps::None)
    } else if any.is::<ObjectiveArgument>() {
        ("minecraft:objective", ArgumentProps::None)
    } else if any.is::<ObjectiveCriteriaArgument>() {
        ("minecraft:objective_criteria", ArgumentProps::None)
    } else if any.is::<ScoreboardSlotArgument>() {
        ("minecraft:scoreboard_slot", ArgumentProps::None)
    } else if let Some(sh) = any.downcast_ref::<ScoreHolderArgument>() {
        (
            "minecraft:score_holder",
            ArgumentProps::Flags(u8::from(sh.multiple)),
        )
    } else if any.is::<OperationArgument>() {
        ("minecraft:operation", ArgumentProps::None)
    } else if any.is::<TeamArgument>() {
        ("minecraft:team", ArgumentProps::None)
    } else if let Some(ta) = any.downcast_ref::<TimeArgument>() {
        ("minecraft:time", ArgumentProps::Time(ta.minimum))
    } else if any.is::<DimensionArgument>() {
        ("minecraft:dimension", ArgumentProps::None)
    } else if any.is::<EntityAnchorArgument>() {
        ("minecraft:entity_anchor", ArgumentProps::None)
    } else if any.is::<RotationArgument>() {
        ("minecraft:rotation", ArgumentProps::None)
    } else if any.is::<SwizzleArgument>() {
        ("minecraft:swizzle", ArgumentProps::None)
    } else if any.is::<AngleArgument>() {
        ("minecraft:angle", ArgumentProps::None)
    } else if any.is::<TeamColorArgument>() {
        ("minecraft:team_color", ArgumentProps::None)
    } else if any.is::<ComponentArgument>() {
        ("minecraft:component", ArgumentProps::None)
    } else if any.is::<FunctionArgument>() {
        ("minecraft:function", ArgumentProps::None)
    } else if any.is::<IntRangeArgument>() {
        ("minecraft:int_range", ArgumentProps::None)
    } else if any.is::<FloatRangeArgument>() {
        ("minecraft:float_range", ArgumentProps::None)
    } else if any.is::<lux_brigadier::arguments::BoolArgumentType>() {
        ("brigadier:bool", ArgumentProps::None)
    } else if let Some(i) = any.downcast_ref::<lux_brigadier::arguments::IntegerArgumentType>() {
        (
            "brigadier:integer",
            ArgumentProps::Integer(lux_protocol::types::command_node::Bounds {
                min: (i.get_minimum() != i32::MIN).then_some(i.get_minimum()),
                max: (i.get_maximum() != i32::MAX).then_some(i.get_maximum()),
            }),
        )
    } else if let Some(f) = any.downcast_ref::<lux_brigadier::arguments::FloatArgumentType>() {
        (
            "brigadier:float",
            ArgumentProps::Float(lux_protocol::types::command_node::Bounds {
                min: (f.get_minimum() != -f32::MAX).then_some(f.get_minimum()),
                max: (f.get_maximum() != f32::MAX).then_some(f.get_maximum()),
            }),
        )
    } else if let Some(d) = any.downcast_ref::<lux_brigadier::arguments::DoubleArgumentType>() {
        (
            "brigadier:double",
            ArgumentProps::Double(lux_protocol::types::command_node::Bounds {
                min: (d.get_minimum() != -f64::MAX).then_some(d.get_minimum()),
                max: (d.get_maximum() != f64::MAX).then_some(d.get_maximum()),
            }),
        )
    } else if let Some(s) = any.downcast_ref::<lux_brigadier::arguments::StringArgumentType>() {
        use lux_brigadier::arguments::string_argument_type::StringType as BrigStringType;
        let mode = match s.get_type() {
            BrigStringType::SingleWord => StringType::SingleWord,
            BrigStringType::QuotablePhrase => StringType::QuotablePhrase,
            BrigStringType::GreedyPhrase => StringType::GreedyPhrase,
        };
        ("brigadier:string", ArgumentProps::String(mode))
    } else {
        (
            "brigadier:string",
            ArgumentProps::String(StringType::GreedyPhrase),
        )
    }
}
