//! port: net.minecraft.commands.arguments.selector.EntitySelectorParser @26.3

use lux_brigadier::exceptions::built_in_exceptions;
use lux_brigadier::{CommandSyntaxException, ImmutableStringReader, StringReader};
use lux_core::{GameType, Vec3};
use lux_data::builtin_registries::ENTITY_TYPE;
use lux_nbt::{CompoundTag, ListTag, Tag};

use crate::commands::arguments::nbt_path::{compare_nbt, read_snbt_compound};
use crate::commands::command_source_stack::CommandSourceStack;
use crate::runtime::entity_dir::EntitySnapshot;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MinMaxF64 {
    pub min: Option<f64>,
    pub max: Option<f64>,
}

impl MinMaxF64 {
    pub fn matches(self, v: f64) -> bool {
        if let Some(mn) = self.min
            && v < mn
        {
            return false;
        }
        if let Some(mx) = self.max
            && v > mx
        {
            return false;
        }
        true
    }

    pub fn matches_sq(self, v_sq: f64) -> bool {
        if let Some(mn) = self.min
            && v_sq < mn * mn
        {
            return false;
        }
        if let Some(mx) = self.max
            && v_sq > mx * mx
        {
            return false;
        }
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MinMaxI32 {
    pub min: Option<i32>,
    pub max: Option<i32>,
}

impl MinMaxI32 {
    pub fn matches(self, v: i32) -> bool {
        if let Some(mn) = self.min
            && v < mn
        {
            return false;
        }
        if let Some(mx) = self.max
            && v > mx
        {
            return false;
        }
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SelectorSort {
    #[default]
    Arbitrary,
    Nearest,
    Furthest,
    Random,
}

#[derive(Debug, Clone)]
pub struct Negatable<T> {
    pub negated: bool,
    pub value: T,
}

#[derive(Debug, Clone, Default)]
pub struct SelectorOptions {
    pub origin_x: Option<f64>,
    pub origin_y: Option<f64>,
    pub origin_z: Option<f64>,
    pub dx: Option<f64>,
    pub dy: Option<f64>,
    pub dz: Option<f64>,
    pub distance: Option<MinMaxF64>,
    pub x_rot: Option<MinMaxF64>,
    pub y_rot: Option<MinMaxF64>,
    pub level: Option<MinMaxI32>,
    pub gamemodes: Vec<Negatable<GameType>>,
    pub names: Vec<Negatable<String>>,
    pub entity_types: Vec<Negatable<String>>,
    pub tags: Vec<Negatable<String>>,
    pub teams: Vec<Negatable<String>>,
    pub scores: Vec<(String, MinMaxI32)>,
    pub nbt_filters: Vec<Negatable<CompoundTag>>,
    pub limit: Option<usize>,
    pub sort: Option<SelectorSort>,
}

#[derive(Debug, Clone)]
pub enum SelectorKind {
    SelfEntity,
    AllPlayers,
    AllEntities,
    NearestPlayer,
    RandomPlayer,
    PlayerName(String),
    Uuid(uuid::Uuid),
}

/// Full Mojang `@p`/`@a`/`@r`/`@s`/`@e[options]` or player/UUID selector.
#[derive(Debug, Clone)]
pub struct EntitySelector {
    pub kind: SelectorKind,
    pub opts: SelectorOptions,
    pub players_only: bool,
    pub max_results: usize,
    pub includes_entities: bool,
}

impl EntitySelector {
    pub fn self_entity() -> Self {
        Self {
            kind: SelectorKind::SelfEntity,
            opts: SelectorOptions::default(),
            players_only: false,
            max_results: 1,
            includes_entities: true,
        }
    }

    pub fn is_self(&self) -> bool {
        matches!(self.kind, SelectorKind::SelfEntity) && self.opts_empty()
    }

    fn opts_empty(&self) -> bool {
        self.opts.distance.is_none()
            && self.opts.dx.is_none()
            && self.opts.names.is_empty()
            && self.opts.entity_types.is_empty()
            && self.opts.tags.is_empty()
            && self.opts.teams.is_empty()
            && self.opts.scores.is_empty()
            && self.opts.gamemodes.is_empty()
            && self.opts.level.is_none()
            && self.opts.nbt_filters.is_empty()
            && self.opts.limit.is_none()
    }

    pub fn resolve_players(&self, source: &CommandSourceStack) -> Vec<EntitySnapshot> {
        let mut all = self.resolve_entities(source);
        all.retain(|e| e.is_player);
        all
    }

    pub fn resolve_entities(&self, source: &CommandSourceStack) -> Vec<EntitySnapshot> {
        let Some(rt) = source.runtime() else {
            return Vec::new();
        };
        let mut candidates = rt.entity_dir().all_sorted();

        match &self.kind {
            SelectorKind::SelfEntity => {
                if let Some(eid) = source.entity_id {
                    candidates.retain(|e| e.entity_id == eid);
                } else {
                    candidates.clear();
                }
            }
            SelectorKind::PlayerName(name) => {
                candidates.retain(|e| e.is_player && e.name.eq_ignore_ascii_case(name));
                return candidates;
            }
            SelectorKind::Uuid(uid) => {
                candidates.retain(|e| e.uuid == *uid);
                return candidates;
            }
            SelectorKind::AllPlayers | SelectorKind::NearestPlayer | SelectorKind::RandomPlayer => {
                candidates.retain(|e| e.is_player);
            }
            SelectorKind::AllEntities => {
                if self.players_only {
                    candidates.retain(|e| e.is_player);
                }
            }
        }

        let origin = Vec3::new(
            self.opts.origin_x.unwrap_or(source.pos.x),
            self.opts.origin_y.unwrap_or(source.pos.y),
            self.opts.origin_z.unwrap_or(source.pos.z),
        );

        let sb_guard = if !self.opts.teams.is_empty() || !self.opts.scores.is_empty() {
            Some(rt.scoreboard().inner.read().expect("scoreboard lock"))
        } else {
            None
        };

        candidates.retain(|e| {
            if !self.opts.gamemodes.is_empty() {
                if !e.is_player {
                    return false;
                }
                let ok = self.opts.gamemodes.iter().all(|g| {
                    if g.negated {
                        e.game_mode != g.value
                    } else {
                        e.game_mode == g.value
                    }
                });
                if !ok {
                    return false;
                }
            }
            if let Some(lvl) = self.opts.level
                && (!e.is_player || !lvl.matches(e.experience_level))
            {
                return false;
            }
            if !self.opts.names.is_empty() {
                let display = e.custom_name.as_deref().unwrap_or(&e.name);
                let ok = self.opts.names.iter().all(|n| {
                    let hit = display == n.value || e.name == n.value;
                    if n.negated { !hit } else { hit }
                });
                if !ok {
                    return false;
                }
            }
            if !self.opts.entity_types.is_empty() {
                let ename = ENTITY_TYPE
                    .name(e.entity_type_id)
                    .unwrap_or("minecraft:pig");
                let ok = self.opts.entity_types.iter().all(|t| {
                    let norm = if t.value.contains(':') {
                        t.value.clone()
                    } else {
                        format!("minecraft:{}", t.value)
                    };
                    let hit = ename == norm;
                    if t.negated { !hit } else { hit }
                });
                if !ok {
                    return false;
                }
            }
            if !self.opts.tags.is_empty() {
                let ok = self.opts.tags.iter().all(|t| {
                    if t.value.is_empty() {
                        if t.negated {
                            !e.tags.is_empty()
                        } else {
                            e.tags.is_empty()
                        }
                    } else {
                        let has = e.tags.iter().any(|x| x == &t.value);
                        if t.negated { !has } else { has }
                    }
                });
                if !ok {
                    return false;
                }
            }
            if let Some(ref sb) = sb_guard {
                if !self.opts.teams.is_empty() {
                    let member_key = if e.is_player {
                        e.name.to_string()
                    } else {
                        e.uuid.to_string()
                    };
                    let cur_team = sb.get_player_team(&member_key);
                    let ok = self.opts.teams.iter().all(|t| {
                        if t.value.is_empty() {
                            if t.negated {
                                cur_team.is_some()
                            } else {
                                cur_team.is_none()
                            }
                        } else {
                            let hit = cur_team == Some(t.value.as_str());
                            if t.negated { !hit } else { hit }
                        }
                    });
                    if !ok {
                        return false;
                    }
                }
                if !self.opts.scores.is_empty() {
                    let member_key = if e.is_player {
                        e.name.to_string()
                    } else {
                        e.uuid.to_string()
                    };
                    let ok = self.opts.scores.iter().all(|(obj, range)| {
                        sb.get_score(&member_key, obj)
                            .is_some_and(|val| range.matches(val))
                    });
                    if !ok {
                        return false;
                    }
                }
            }
            if !self.opts.nbt_filters.is_empty() {
                let ent_nbt = Tag::Compound(snapshot_to_basic_nbt(e));
                let ok = self.opts.nbt_filters.iter().all(|f| {
                    let pat = Tag::Compound(f.value.clone());
                    let hit = compare_nbt(&pat, &ent_nbt, true);
                    if f.negated { !hit } else { hit }
                });
                if !ok {
                    return false;
                }
            }
            if let Some(dist) = self.opts.distance
                && !dist.matches_sq(dist_sq(e.pos, origin))
            {
                return false;
            }
            if self.opts.dx.is_some() || self.opts.dy.is_some() || self.opts.dz.is_some() {
                let dx = self.opts.dx.unwrap_or(0.0);
                let dy = self.opts.dy.unwrap_or(0.0);
                let dz = self.opts.dz.unwrap_or(0.0);
                let min_x = origin.x.min(origin.x + dx);
                let max_x = origin.x.max(origin.x + dx) + 1.0;
                let min_y = origin.y.min(origin.y + dy);
                let max_y = origin.y.max(origin.y + dy) + 1.0;
                let min_z = origin.z.min(origin.z + dz);
                let max_z = origin.z.max(origin.z + dz) + 1.0;
                if e.pos.x + 0.3 < min_x
                    || e.pos.x - 0.3 > max_x
                    || e.pos.y + 1.8 < min_y
                    || e.pos.y > max_y
                    || e.pos.z + 0.3 < min_z
                    || e.pos.z - 0.3 > max_z
                {
                    return false;
                }
            }
            if let Some(xr) = self.opts.x_rot
                && !angle_matches(xr, f64::from(e.x_rot))
            {
                return false;
            }
            if let Some(yr) = self.opts.y_rot
                && !angle_matches(yr, f64::from(e.y_rot))
            {
                return false;
            }
            true
        });

        drop(sb_guard);

        let sort = self.opts.sort.unwrap_or(match self.kind {
            SelectorKind::NearestPlayer => SelectorSort::Nearest,
            SelectorKind::RandomPlayer => SelectorSort::Random,
            _ => SelectorSort::Arbitrary,
        });
        match sort {
            SelectorSort::Arbitrary => {}
            SelectorSort::Nearest => {
                candidates.sort_by(|a, b| {
                    dist_sq(a.pos, origin)
                        .total_cmp(&dist_sq(b.pos, origin))
                        .then_with(|| a.entity_id.cmp(&b.entity_id))
                });
            }
            SelectorSort::Furthest => {
                candidates.sort_by(|a, b| {
                    dist_sq(b.pos, origin)
                        .total_cmp(&dist_sq(a.pos, origin))
                        .then_with(|| a.entity_id.cmp(&b.entity_id))
                });
            }
            SelectorSort::Random => {
                if candidates.len() > 1 {
                    let seed = (std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.subsec_nanos()) as u64)
                        ^ 0x9E37_79B9_7F4A_7C15;
                    let mut s = seed;
                    for i in (1..candidates.len()).rev() {
                        s = s
                            .wrapping_mul(6364136223846793005)
                            .wrapping_add(1442695040888963407);
                        let j = (s >> 33) as usize % (i + 1);
                        candidates.swap(i, j);
                    }
                }
            }
        }

        let limit = self.opts.limit.unwrap_or(self.max_results);
        candidates.truncate(limit);
        candidates
    }
}

pub fn snapshot_to_basic_nbt(e: &EntitySnapshot) -> CompoundTag {
    let mut c = CompoundTag::new();
    c.insert(
        "id",
        Tag::String(
            ENTITY_TYPE
                .name(e.entity_type_id)
                .unwrap_or("minecraft:player")
                .into(),
        ),
    );
    c.insert("Health", Tag::Float(e.health));
    c.insert("OnGround", Tag::Byte(i8::from(e.on_ground)));
    let pos_list = ListTag(vec![
        Tag::Double(e.pos.x),
        Tag::Double(e.pos.y),
        Tag::Double(e.pos.z),
    ]);
    c.insert("Pos", Tag::List(pos_list));
    let mot_list = ListTag(vec![
        Tag::Double(e.delta_movement.x),
        Tag::Double(e.delta_movement.y),
        Tag::Double(e.delta_movement.z),
    ]);
    c.insert("Motion", Tag::List(mot_list));
    let rot_list = ListTag(vec![Tag::Float(e.y_rot), Tag::Float(e.x_rot)]);
    c.insert("Rotation", Tag::List(rot_list));
    if !e.tags.is_empty() {
        c.insert(
            "Tags",
            Tag::List(ListTag(
                e.tags
                    .iter()
                    .map(|t| Tag::String(t.as_str().into()))
                    .collect(),
            )),
        );
    }
    if let Some(cn) = &e.custom_name {
        c.insert("CustomName", Tag::String(cn.as_str().into()));
    }
    c
}

fn dist_sq(a: Vec3, b: Vec3) -> f64 {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    let dz = a.z - b.z;
    dx * dx + dy * dy + dz * dz
}

fn angle_matches(range: MinMaxF64, deg: f64) -> bool {
    let norm = |mut d: f64| {
        d %= 360.0;
        if d >= 180.0 {
            d -= 360.0;
        }
        if d < -180.0 {
            d += 360.0;
        }
        d
    };
    let v = norm(deg);
    let min = range.min.map(norm);
    let max = range.max.map(norm);
    match (min, max) {
        (Some(mn), Some(mx)) if mn > mx => v >= mn || v <= mx,
        (Some(mn), Some(mx)) => v >= mn && v <= mx,
        (Some(mn), None) => v >= mn,
        (None, Some(mx)) => v <= mx,
        (None, None) => true,
    }
}

pub fn parse_min_max_f64(reader: &mut StringReader) -> Result<MinMaxF64, CommandSyntaxException> {
    let start = reader.get_cursor();
    while reader.can_read() && is_allowed_number_range_char(reader.peek()) {
        if reader.peek() == '.' && reader.can_read_n(2) && reader.peek_at(1) == '.' {
            break;
        }
        reader.skip();
    }
    let min = if reader.get_cursor() > start {
        let s = &reader.get_string()[start..reader.get_cursor()];
        Some(s.parse::<f64>().map_err(|_| {
            built_in_exceptions()
                .reader_invalid_double()
                .create_with_context(reader, s)
        })?)
    } else {
        None
    };
    if reader.can_read_n(2) && reader.peek() == '.' && reader.peek_at(1) == '.' {
        reader.skip();
        reader.skip();
        let max_start = reader.get_cursor();
        while reader.can_read() && is_allowed_number_range_char(reader.peek()) {
            reader.skip();
        }
        let max = if reader.get_cursor() > max_start {
            let s = &reader.get_string()[max_start..reader.get_cursor()];
            Some(s.parse::<f64>().map_err(|_| {
                built_in_exceptions()
                    .reader_invalid_double()
                    .create_with_context(reader, s)
            })?)
        } else {
            None
        };
        if min.is_none() && max.is_none() {
            return Err(built_in_exceptions()
                .reader_expected_double()
                .create_with_context(reader));
        }
        Ok(MinMaxF64 { min, max })
    } else if let Some(exact) = min {
        Ok(MinMaxF64 {
            min: Some(exact),
            max: Some(exact),
        })
    } else {
        Err(built_in_exceptions()
            .reader_expected_double()
            .create_with_context(reader))
    }
}

pub fn parse_min_max_i32(reader: &mut StringReader) -> Result<MinMaxI32, CommandSyntaxException> {
    let f = parse_min_max_f64(reader)?;
    let to_i = |v: f64| -> Result<i32, CommandSyntaxException> {
        if v.fract() != 0.0 || v < f64::from(i32::MIN) || v > f64::from(i32::MAX) {
            return Err(built_in_exceptions()
                .reader_expected_int()
                .create_with_context(reader));
        }
        Ok(v as i32)
    };
    Ok(MinMaxI32 {
        min: f.min.map(to_i).transpose()?,
        max: f.max.map(to_i).transpose()?,
    })
}

fn is_allowed_number_range_char(c: char) -> bool {
    c.is_ascii_digit() || c == '-' || c == '.'
}

pub struct EntitySelectorParser;

impl EntitySelectorParser {
    pub fn parse(
        reader: &mut StringReader,
        single_only: bool,
    ) -> Result<EntitySelector, CommandSyntaxException> {
        if !reader.can_read() {
            return Err(built_in_exceptions()
                .reader_expected_symbol()
                .create_with_context(reader, "entity"));
        }
        let start = reader.get_cursor();
        if reader.peek() == '@' {
            reader.skip();
            if !reader.can_read() {
                reader.set_cursor(start);
                return Err(built_in_exceptions()
                    .reader_invalid_escape()
                    .create_with_context(reader, "@"));
            }
            let kind_ch = reader.read();
            let (kind, default_max, players_only, includes_entities) = match kind_ch {
                'p' => (SelectorKind::NearestPlayer, 1, true, false),
                'a' => (SelectorKind::AllPlayers, usize::MAX, true, false),
                'r' => (SelectorKind::RandomPlayer, 1, true, false),
                's' => (SelectorKind::SelfEntity, 1, false, false),
                'e' => (SelectorKind::AllEntities, usize::MAX, false, true),
                _ => {
                    reader.set_cursor(start);
                    return Err(built_in_exceptions()
                        .dispatcher_unknown_argument()
                        .create_with_context(reader));
                }
            };
            let mut opts = SelectorOptions::default();
            if reader.can_read() && reader.peek() == '[' {
                reader.skip();
                parse_options(reader, &mut opts)?;
            }
            let effective_max = opts.limit.unwrap_or(default_max);
            if single_only && effective_max > 1 {
                reader.set_cursor(start);
                return Err(built_in_exceptions()
                    .dispatcher_unknown_argument()
                    .create_with_context(reader));
            }
            Ok(EntitySelector {
                kind,
                opts,
                players_only,
                max_results: effective_max,
                includes_entities,
            })
        } else {
            let name = reader.read_string()?;
            if name.is_empty() {
                reader.set_cursor(start);
                return Err(built_in_exceptions()
                    .dispatcher_unknown_argument()
                    .create_with_context(reader));
            }
            if let Ok(uid) = uuid::Uuid::parse_str(&name) {
                return Ok(EntitySelector {
                    kind: SelectorKind::Uuid(uid),
                    opts: SelectorOptions::default(),
                    players_only: false,
                    max_results: 1,
                    includes_entities: true,
                });
            }
            Ok(EntitySelector {
                kind: SelectorKind::PlayerName(name),
                opts: SelectorOptions::default(),
                players_only: true,
                max_results: 1,
                includes_entities: false,
            })
        }
    }
}

fn parse_options(
    reader: &mut StringReader,
    opts: &mut SelectorOptions,
) -> Result<(), CommandSyntaxException> {
    reader.skip_whitespace();
    if reader.can_read() && reader.peek() == ']' {
        reader.skip();
        return Ok(());
    }
    loop {
        reader.skip_whitespace();
        let key = reader.read_string()?;
        reader.skip_whitespace();
        reader.expect('=')?;
        reader.skip_whitespace();
        match key.as_str() {
            "x" => opts.origin_x = Some(reader.read_double()?),
            "y" => opts.origin_y = Some(reader.read_double()?),
            "z" => opts.origin_z = Some(reader.read_double()?),
            "dx" => opts.dx = Some(reader.read_double()?),
            "dy" => opts.dy = Some(reader.read_double()?),
            "dz" => opts.dz = Some(reader.read_double()?),
            "distance" => {
                let r = parse_min_max_f64(reader)?;
                if r.min.is_some_and(|v| v < 0.0) || r.max.is_some_and(|v| v < 0.0) {
                    return Err(built_in_exceptions()
                        .double_too_low()
                        .create_with_context(reader, &-1.0, &0.0));
                }
                opts.distance = Some(r);
            }
            "x_rotation" => opts.x_rot = Some(parse_min_max_f64(reader)?),
            "y_rotation" => opts.y_rot = Some(parse_min_max_f64(reader)?),
            "level" => {
                let r = parse_min_max_i32(reader)?;
                if r.min.is_some_and(|v| v < 0) || r.max.is_some_and(|v| v < 0) {
                    return Err(built_in_exceptions()
                        .integer_too_low()
                        .create_with_context(reader, &-1, &0));
                }
                opts.level = Some(r);
            }
            "limit" => {
                let lim = reader.read_int()?;
                if lim < 1 {
                    return Err(built_in_exceptions()
                        .integer_too_low()
                        .create_with_context(reader, &lim, &1));
                }
                opts.limit = Some(lim as usize);
            }
            "sort" => {
                let s = reader.read_unquoted_string();
                opts.sort = Some(match s.as_str() {
                    "nearest" => SelectorSort::Nearest,
                    "furthest" => SelectorSort::Furthest,
                    "random" => SelectorSort::Random,
                    "arbitrary" => SelectorSort::Arbitrary,
                    _ => {
                        return Err(built_in_exceptions()
                            .dispatcher_unknown_argument()
                            .create_with_context(reader));
                    }
                });
            }
            "gamemode" => {
                let negated = consume_invert(reader);
                let s = reader.read_unquoted_string();
                let gm = match s.as_str() {
                    "survival" => GameType::Survival,
                    "creative" => GameType::Creative,
                    "adventure" => GameType::Adventure,
                    "spectator" => GameType::Spectator,
                    _ => {
                        return Err(built_in_exceptions()
                            .dispatcher_unknown_argument()
                            .create_with_context(reader));
                    }
                };
                opts.gamemodes.push(Negatable { negated, value: gm });
            }
            "name" => {
                let negated = consume_invert(reader);
                let v = reader.read_string()?;
                opts.names.push(Negatable { negated, value: v });
            }
            "type" => {
                let negated = consume_invert(reader);
                let id_str = read_tag_or_id(reader)?;
                opts.entity_types.push(Negatable {
                    negated,
                    value: id_str,
                });
            }
            "tag" => {
                let negated = consume_invert(reader);
                let v = if !reader.can_read() || matches!(reader.peek(), ',' | ']') {
                    String::new()
                } else {
                    reader.read_string()?
                };
                opts.tags.push(Negatable { negated, value: v });
            }
            "team" => {
                let negated = consume_invert(reader);
                let v = if !reader.can_read() || matches!(reader.peek(), ',' | ']') {
                    String::new()
                } else {
                    reader.read_string()?
                };
                opts.teams.push(Negatable { negated, value: v });
            }
            "scores" => {
                reader.expect('{')?;
                reader.skip_whitespace();
                while reader.can_read() && reader.peek() != '}' {
                    let obj = reader.read_unquoted_string();
                    reader.skip_whitespace();
                    reader.expect('=')?;
                    reader.skip_whitespace();
                    let range = parse_min_max_i32(reader)?;
                    opts.scores.push((obj, range));
                    reader.skip_whitespace();
                    if reader.can_read() && reader.peek() == ',' {
                        reader.skip();
                        reader.skip_whitespace();
                    } else {
                        break;
                    }
                }
                reader.expect('}')?;
            }
            "nbt" => {
                let negated = consume_invert(reader);
                let tag = read_snbt_compound(reader)?;
                opts.nbt_filters.push(Negatable {
                    negated,
                    value: tag,
                });
            }
            "advancements" => {
                // Skip balanced `{ ... }` map cleanly
                read_snbt_compound(reader)?;
            }
            "predicate" => {
                let _neg = consume_invert(reader);
                let _id = read_tag_or_id(reader)?;
            }
            _ => {
                return Err(built_in_exceptions()
                    .dispatcher_unknown_argument()
                    .create_with_context(reader));
            }
        }
        reader.skip_whitespace();
        if !reader.can_read() {
            return Err(built_in_exceptions()
                .reader_expected_symbol()
                .create_with_context(reader, "]"));
        }
        let ch = reader.peek();
        if ch == ',' {
            reader.skip();
            reader.skip_whitespace();
            if reader.can_read() && reader.peek() == ']' {
                reader.skip();
                return Ok(());
            }
        } else if ch == ']' {
            reader.skip();
            return Ok(());
        } else {
            return Err(built_in_exceptions()
                .reader_expected_symbol()
                .create_with_context(reader, "]"));
        }
    }
}

fn consume_invert(reader: &mut StringReader) -> bool {
    reader.skip_whitespace();
    if reader.can_read() && reader.peek() == '!' {
        reader.skip();
        reader.skip_whitespace();
        true
    } else {
        false
    }
}

fn read_tag_or_id(reader: &mut StringReader) -> Result<String, CommandSyntaxException> {
    let start = reader.get_cursor();
    if reader.can_read() && reader.peek() == '#' {
        reader.skip();
    }
    while reader.can_read() {
        let ch = reader.peek();
        if lux_core::identifier::is_allowed_in_identifier(ch) {
            reader.skip();
        } else {
            break;
        }
    }
    let s = &reader.get_string()[start..reader.get_cursor()];
    if s.is_empty() {
        return Err(built_in_exceptions()
            .reader_expected_symbol()
            .create_with_context(reader, "id"));
    }
    Ok(s.to_string())
}
