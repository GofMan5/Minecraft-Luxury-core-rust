//! M7 Mojang command argument types (`nbt_path`, `nbt_compound_tag`, `nbt_tag`, `objective`,
//! `objective_criteria`, `scoreboard_slot`, `score_holder`, `operation`, `team`, `time`,
//! `dimension`, `entity_anchor`, `rotation`, `swizzle`, `vec2`, `angle`, `team_color`,
//! `component`, `function`, `int_range`, `float_range`).

use std::fmt;

use lux_brigadier::arguments::{ArgumentParseError, ArgumentType};
use lux_brigadier::exceptions::built_in_exceptions;
use lux_brigadier::{ImmutableStringReader, StringReader};
use lux_codec::snbt;
use lux_core::chat::{Component, Style, TextColor};
use lux_core::{Axis, Identifier, Vec3};
use lux_nbt::{CompoundTag, Tag};
use lux_protocol::packets::play::{DisplaySlot, ObjectiveRenderType, TeamColor};

use crate::commands::arguments::nbt_path::{NbtPath, read_snbt_compound};
use crate::commands::arguments::selector::entity_selector_parser::{
    EntitySelector, EntitySelectorParser, MinMaxF64, MinMaxI32, parse_min_max_f64,
    parse_min_max_i32,
};
use crate::commands::command_source_stack::CommandSourceStack;
use crate::world::scores::scoreboard::{parse_display_slot, parse_team_color};

fn syntax<T>(e: lux_brigadier::CommandSyntaxException) -> Result<T, ArgumentParseError> {
    Err(ArgumentParseError::Syntax(e))
}

#[derive(Debug, Clone, Copy, Default)]
pub struct NbtPathArgument;
impl fmt::Display for NbtPathArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("nbt_path()")
    }
}
impl ArgumentType for NbtPathArgument {
    type Output = NbtPath;
    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        Ok(NbtPath::parse(reader)?)
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CompoundTagArgument;
impl fmt::Display for CompoundTagArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("nbt_compound_tag()")
    }
}
impl ArgumentType for CompoundTagArgument {
    type Output = CompoundTag;
    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        Ok(read_snbt_compound(reader)?)
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct NbtTagArgument;
impl fmt::Display for NbtTagArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("nbt_tag()")
    }
}
impl ArgumentType for NbtTagArgument {
    type Output = Tag;
    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        let start = reader.get_cursor();
        let rest = &reader.get_string()[start..];
        let mut end_rel = rest.len();
        if let Some(first) = rest.chars().next() {
            if first == '{' || first == '[' {
                let close = if first == '{' { '}' } else { ']' };
                let mut depth = 0i32;
                let mut quote: Option<char> = None;
                let mut esc = false;
                for (i, ch) in rest.char_indices() {
                    if let Some(q) = quote {
                        if esc {
                            esc = false;
                        } else if ch == '\\' {
                            esc = true;
                        } else if ch == q {
                            quote = None;
                        }
                    } else if ch == '"' || ch == '\'' {
                        quote = Some(ch);
                    } else if ch == first {
                        depth += 1;
                    } else if ch == close {
                        depth -= 1;
                        if depth == 0 {
                            end_rel = i + ch.len_utf8();
                            break;
                        }
                    }
                }
            } else if first == '"' || first == '\'' {
                let _s = reader.read_string()?;
                let end = reader.get_cursor();
                return snbt::parse(&reader.get_string()[start..end]).map_err(|_| {
                    ArgumentParseError::Syntax(
                        built_in_exceptions()
                            .dispatcher_parse_exception()
                            .create_with_context(reader, "Invalid SNBT"),
                    )
                });
            } else if let Some(sp) = rest.find(' ') {
                end_rel = sp;
            }
        }
        let slice = &rest[..end_rel];
        let tag = snbt::parse(slice).map_err(|e| {
            ArgumentParseError::Syntax(
                built_in_exceptions()
                    .dispatcher_parse_exception()
                    .create_with_context(reader, &e.to_string()),
            )
        })?;
        reader.set_cursor(start + end_rel);
        Ok(tag)
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct WordArgument;
impl fmt::Display for WordArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("word()")
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ObjectiveArgument;
impl fmt::Display for ObjectiveArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("objective()")
    }
}
impl ArgumentType for ObjectiveArgument {
    type Output = String;
    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        let s = reader.read_unquoted_string();
        if s.is_empty() {
            return syntax(
                built_in_exceptions()
                    .reader_expected_symbol()
                    .create_with_context(reader, "objective"),
            );
        }
        Ok(s)
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ObjectiveCriteriaArgument;
impl fmt::Display for ObjectiveCriteriaArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("objective_criteria()")
    }
}
impl ArgumentType for ObjectiveCriteriaArgument {
    type Output = (String, ObjectiveRenderType);
    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        let start = reader.get_cursor();
        while reader.can_read() && reader.peek() != ' ' {
            reader.skip();
        }
        let raw = &reader.get_string()[start..reader.get_cursor()];
        if raw.is_empty() {
            return syntax(
                built_in_exceptions()
                    .reader_expected_symbol()
                    .create_with_context(reader, "criteria"),
            );
        }
        let rt = if raw == "health" {
            ObjectiveRenderType::Hearts
        } else {
            ObjectiveRenderType::Integer
        };
        Ok((raw.to_string(), rt))
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ScoreboardSlotArgument;
impl fmt::Display for ScoreboardSlotArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("scoreboard_slot()")
    }
}
impl ArgumentType for ScoreboardSlotArgument {
    type Output = DisplaySlot;
    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        let raw = reader.read_unquoted_string();
        parse_display_slot(&raw).ok_or_else(|| {
            ArgumentParseError::Syntax(
                built_in_exceptions()
                    .dispatcher_unknown_argument()
                    .create_with_context(reader),
            )
        })
    }
}

#[derive(Debug, Clone)]
pub enum ScoreHolder {
    Wildcard,
    Selector(Box<EntitySelector>),
    Name(String),
}

impl ScoreHolder {
    pub fn resolve_names(&self, source: &CommandSourceStack) -> Vec<String> {
        match self {
            Self::Wildcard => source
                .runtime()
                .map(|rt| {
                    rt.scoreboard()
                        .inner
                        .read()
                        .expect("sb lock")
                        .tracked_players()
                })
                .unwrap_or_default(),
            Self::Selector(sel) => sel
                .resolve_entities(source)
                .into_iter()
                .map(|e| {
                    if e.is_player {
                        e.name.to_string()
                    } else {
                        e.uuid.to_string()
                    }
                })
                .collect(),
            Self::Name(n) => vec![n.clone()],
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ScoreHolderArgument {
    pub multiple: bool,
}
impl ScoreHolderArgument {
    pub fn score_holder() -> Self {
        Self { multiple: false }
    }
    pub fn score_holders() -> Self {
        Self { multiple: true }
    }
}
impl fmt::Display for ScoreHolderArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "score_holder({})", self.multiple)
    }
}
impl ArgumentType for ScoreHolderArgument {
    type Output = ScoreHolder;
    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        if !reader.can_read() {
            return syntax(
                built_in_exceptions()
                    .reader_expected_symbol()
                    .create_with_context(reader, "score_holder"),
            );
        }
        if reader.peek() == '*' {
            reader.skip();
            if !self.multiple {
                return syntax(
                    built_in_exceptions()
                        .dispatcher_unknown_argument()
                        .create_with_context(reader),
                );
            }
            return Ok(ScoreHolder::Wildcard);
        }
        if reader.peek() == '@' {
            let sel = EntitySelectorParser::parse(reader, !self.multiple)?;
            return Ok(ScoreHolder::Selector(Box::new(sel)));
        }
        let start = reader.get_cursor();
        while reader.can_read() && reader.peek() != ' ' {
            reader.skip();
        }
        let s = reader.get_string()[start..reader.get_cursor()].to_string();
        if s.is_empty() {
            return syntax(
                built_in_exceptions()
                    .reader_expected_symbol()
                    .create_with_context(reader, "score_holder"),
            );
        }
        Ok(ScoreHolder::Name(s))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScoreOperation {
    Assign,
    Add,
    Subtract,
    Multiply,
    Divide,
    Modulo,
    Swap,
    Min,
    Max,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct OperationArgument;
impl fmt::Display for OperationArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("operation()")
    }
}
impl ArgumentType for OperationArgument {
    type Output = ScoreOperation;
    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        let start = reader.get_cursor();
        while reader.can_read() && reader.peek() != ' ' {
            reader.skip();
        }
        let op = match &reader.get_string()[start..reader.get_cursor()] {
            "=" => ScoreOperation::Assign,
            "+=" => ScoreOperation::Add,
            "-=" => ScoreOperation::Subtract,
            "*=" => ScoreOperation::Multiply,
            "/=" => ScoreOperation::Divide,
            "%=" => ScoreOperation::Modulo,
            "><" => ScoreOperation::Swap,
            "<" => ScoreOperation::Min,
            ">" => ScoreOperation::Max,
            _ => {
                return syntax(
                    built_in_exceptions()
                        .dispatcher_unknown_argument()
                        .create_with_context(reader),
                );
            }
        };
        Ok(op)
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct TeamArgument;
impl fmt::Display for TeamArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("team()")
    }
}
impl ArgumentType for TeamArgument {
    type Output = String;
    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        let s = reader.read_unquoted_string();
        if s.is_empty() {
            return syntax(
                built_in_exceptions()
                    .reader_expected_symbol()
                    .create_with_context(reader, "team"),
            );
        }
        Ok(s)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct TimeArgument {
    pub minimum: i32,
}
impl TimeArgument {
    pub fn time(minimum: i32) -> Self {
        Self { minimum }
    }
}
impl fmt::Display for TimeArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "time({})", self.minimum)
    }
}
impl ArgumentType for TimeArgument {
    type Output = i32;
    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        let v = reader.read_float()?;
        let mult = if reader.can_read() && reader.peek() != ' ' {
            match reader.read() {
                'd' => 24_000.0,
                's' => 20.0,
                't' => 1.0,
                _ => {
                    return syntax(
                        built_in_exceptions()
                            .dispatcher_unknown_argument()
                            .create_with_context(reader),
                    );
                }
            }
        } else {
            1.0
        };
        let ticks = (v * mult).round() as i32;
        if ticks < self.minimum {
            return syntax(built_in_exceptions().integer_too_low().create_with_context(
                reader,
                &ticks,
                &self.minimum,
            ));
        }
        Ok(ticks)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityAnchor {
    Feet,
    Eyes,
}

impl EntityAnchor {
    pub fn apply(self, pos: Vec3) -> Vec3 {
        match self {
            Self::Feet => pos,
            Self::Eyes => Vec3::new(pos.x, pos.y + 1.62, pos.z),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct EntityAnchorArgument;
impl fmt::Display for EntityAnchorArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("entity_anchor()")
    }
}
impl ArgumentType for EntityAnchorArgument {
    type Output = EntityAnchor;
    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        match reader.read_unquoted_string().as_str() {
            "feet" => Ok(EntityAnchor::Feet),
            "eyes" => Ok(EntityAnchor::Eyes),
            _ => syntax(
                built_in_exceptions()
                    .dispatcher_unknown_argument()
                    .create_with_context(reader),
            ),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RotationCoord {
    pub y_rot: (bool, f32),
    pub x_rot: (bool, f32),
}

impl RotationCoord {
    pub fn resolve(&self, cur_yaw: f32, cur_pitch: f32) -> (f32, f32) {
        let yaw = if self.y_rot.0 {
            cur_yaw + self.y_rot.1
        } else {
            self.y_rot.1
        };
        let pitch = if self.x_rot.0 {
            cur_pitch + self.x_rot.1
        } else {
            self.x_rot.1
        };
        (yaw, pitch)
    }
}

fn read_rel_f32(reader: &mut StringReader) -> Result<(bool, f32), ArgumentParseError> {
    if !reader.can_read() {
        return syntax(
            built_in_exceptions()
                .reader_expected_float()
                .create_with_context(reader),
        );
    }
    let rel = if reader.peek() == '~' {
        reader.skip();
        true
    } else {
        false
    };
    if !reader.can_read() || reader.peek() == ' ' {
        if rel {
            return Ok((true, 0.0));
        }
        return syntax(
            built_in_exceptions()
                .reader_expected_float()
                .create_with_context(reader),
        );
    }
    Ok((rel, reader.read_float()?))
}

#[derive(Debug, Clone, Copy, Default)]
pub struct RotationArgument;
impl fmt::Display for RotationArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("rotation()")
    }
}
impl ArgumentType for RotationArgument {
    type Output = RotationCoord;
    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        let y_rot = read_rel_f32(reader)?;
        reader.expect(' ')?;
        let x_rot = read_rel_f32(reader)?;
        Ok(RotationCoord { y_rot, x_rot })
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct AngleArgument;
impl fmt::Display for AngleArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("angle()")
    }
}
impl ArgumentType for AngleArgument {
    type Output = (bool, f32);
    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        read_rel_f32(reader)
    }
}

#[derive(Debug, Clone, Default)]
pub struct SwizzleArgument;
impl fmt::Display for SwizzleArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("swizzle()")
    }
}
impl ArgumentType for SwizzleArgument {
    type Output = Vec<Axis>;
    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        let mut axes = Vec::new();
        while reader.can_read() && reader.peek() != ' ' {
            let axis = match reader.read() {
                'x' => Axis::X,
                'y' => Axis::Y,
                'z' => Axis::Z,
                _ => {
                    return syntax(
                        built_in_exceptions()
                            .dispatcher_unknown_argument()
                            .create_with_context(reader),
                    );
                }
            };
            if axes.contains(&axis) {
                return syntax(
                    built_in_exceptions()
                        .dispatcher_unknown_argument()
                        .create_with_context(reader),
                );
            }
            axes.push(axis);
        }
        if axes.is_empty() {
            return syntax(
                built_in_exceptions()
                    .reader_expected_symbol()
                    .create_with_context(reader, "swizzle"),
            );
        }
        Ok(axes)
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct TeamColorArgument;
impl fmt::Display for TeamColorArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("team_color()")
    }
}
impl ArgumentType for TeamColorArgument {
    type Output = Option<TeamColor>;
    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        let raw = reader.read_unquoted_string();
        if raw == "reset" {
            return Ok(None);
        }
        parse_team_color(&raw).map(Some).ok_or_else(|| {
            ArgumentParseError::Syntax(
                built_in_exceptions()
                    .dispatcher_unknown_argument()
                    .create_with_context(reader),
            )
        })
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ComponentArgument;
impl fmt::Display for ComponentArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("component()")
    }
}
impl ArgumentType for ComponentArgument {
    type Output = Component;
    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        let start = reader.get_cursor();
        let rest = &reader.get_string()[start..];
        let mut end_rel = rest.len();
        if let Some(first) = rest.chars().next() {
            if first == '{' || first == '[' {
                let close = if first == '{' { '}' } else { ']' };
                let mut depth = 0i32;
                let mut quote: Option<char> = None;
                let mut esc = false;
                for (i, ch) in rest.char_indices() {
                    if let Some(q) = quote {
                        if esc {
                            esc = false;
                        } else if ch == '\\' {
                            esc = true;
                        } else if ch == q {
                            quote = None;
                        }
                    } else if ch == '"' || ch == '\'' {
                        quote = Some(ch);
                    } else if ch == first {
                        depth += 1;
                    } else if ch == close {
                        depth -= 1;
                        if depth == 0 {
                            end_rel = i + ch.len_utf8();
                            break;
                        }
                    }
                }
                let slice = rest[..end_rel].to_string();
                reader.set_cursor(start + end_rel);
                if let Ok(json_val) = serde_json::from_str::<serde_json::Value>(&slice)
                    && let Ok(c) = lux_core::chat::from_json(&json_val)
                {
                    return Ok(c);
                }
                if let Ok(tag) = snbt::parse(&slice)
                    && let Ok(c) = lux_core::chat::from_nbt(&tag)
                {
                    return Ok(c);
                }
                return Ok(Component::literal(slice));
            } else if first == '"' || first == '\'' {
                let s = reader.read_string()?;
                return Ok(Component::literal(s));
            }
        }
        let greedy = rest.to_string();
        reader.set_cursor(reader.get_total_length());
        Ok(Component::literal(greedy))
    }
}

#[derive(Debug, Clone)]
pub struct FunctionRef {
    pub id: Identifier,
    pub is_tag: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct FunctionArgument;
impl fmt::Display for FunctionArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("function()")
    }
}
impl ArgumentType for FunctionArgument {
    type Output = FunctionRef;
    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        let is_tag = if reader.can_read() && reader.peek() == '#' {
            reader.skip();
            true
        } else {
            false
        };
        let start = reader.get_cursor();
        while reader.can_read() && lux_core::identifier::is_allowed_in_identifier(reader.peek()) {
            reader.skip();
        }
        let s = &reader.get_string()[start..reader.get_cursor()];
        let id = Identifier::parse(s).map_err(|_| {
            ArgumentParseError::Syntax(
                built_in_exceptions()
                    .dispatcher_unknown_argument()
                    .create_with_context(reader),
            )
        })?;
        Ok(FunctionRef { id, is_tag })
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct IntRangeArgument;
impl fmt::Display for IntRangeArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("int_range()")
    }
}
impl ArgumentType for IntRangeArgument {
    type Output = MinMaxI32;
    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        Ok(parse_min_max_i32(reader)?)
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct FloatRangeArgument;
impl fmt::Display for FloatRangeArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("float_range()")
    }
}
impl ArgumentType for FloatRangeArgument {
    type Output = MinMaxF64;
    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        Ok(parse_min_max_f64(reader)?)
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct DimensionArgument;
impl fmt::Display for DimensionArgument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("dimension()")
    }
}
impl ArgumentType for DimensionArgument {
    type Output = Identifier;
    fn parse(&self, reader: &mut StringReader) -> Result<Self::Output, ArgumentParseError> {
        let start = reader.get_cursor();
        while reader.can_read() && lux_core::identifier::is_allowed_in_identifier(reader.peek()) {
            reader.skip();
        }
        let s = &reader.get_string()[start..reader.get_cursor()];
        Identifier::parse(s).map_err(|_| {
            ArgumentParseError::Syntax(
                built_in_exceptions()
                    .dispatcher_unknown_argument()
                    .create_with_context(reader),
            )
        })
    }
}

pub fn unused_style_keep(_: Style, _: TextColor) {}
