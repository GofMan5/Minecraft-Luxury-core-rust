//! port: net.minecraft.world.scores.Scoreboard @26.3

use std::sync::RwLock;

use indexmap::{IndexMap, IndexSet};
use lux_core::chat::{Component, Style};
use lux_protocol::packets::play::{
    self, DisplaySlot, NumberFormat, ObjectiveRenderType, ResetScore, SetDisplayObjective,
    SetObjective, SetPlayerTeam, SetScore, TeamCollisionRule, TeamColor, TeamParameters,
    TeamVisibility,
};

#[derive(Debug, Clone)]
pub struct Objective {
    pub name: String,
    pub criteria: String,
    pub display_name: Component,
    pub render_type: ObjectiveRenderType,
    pub display_auto_update: bool,
    pub number_format: Option<NumberFormat>,
}

impl Objective {
    pub fn to_packet(&self, method: i8) -> SetObjective {
        SetObjective {
            objective_name: self.name.clone(),
            method,
            display_name: self.display_name.clone(),
            render_type: self.render_type,
            number_format: self.number_format.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ScoreEntry {
    pub value: i32,
    pub locked: bool,
    pub display: Option<Component>,
    pub number_format: Option<NumberFormat>,
}

impl Default for ScoreEntry {
    fn default() -> Self {
        Self {
            value: 0,
            locked: true,
            display: None,
            number_format: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PlayerTeam {
    pub name: String,
    pub display_name: Component,
    pub player_prefix: Component,
    pub player_suffix: Component,
    pub allow_friendly_fire: bool,
    pub see_friendly_invisibles: bool,
    pub nametag_visibility: TeamVisibility,
    pub death_message_visibility: TeamVisibility,
    pub collision_rule: TeamCollisionRule,
    pub color: Option<TeamColor>,
    pub players: IndexSet<String>,
}

impl PlayerTeam {
    pub fn new(name: String) -> Self {
        Self {
            display_name: Component::literal(&name),
            name,
            player_prefix: Component::empty(),
            player_suffix: Component::empty(),
            allow_friendly_fire: true,
            see_friendly_invisibles: true,
            nametag_visibility: TeamVisibility::Always,
            death_message_visibility: TeamVisibility::Always,
            collision_rule: TeamCollisionRule::Always,
            color: None,
            players: IndexSet::new(),
        }
    }

    pub fn pack_options(&self) -> i8 {
        i8::from(self.allow_friendly_fire) | (i8::from(self.see_friendly_invisibles) << 1)
    }

    pub fn to_parameters(&self) -> TeamParameters {
        TeamParameters {
            display_name: self.display_name.clone(),
            player_prefix: self.player_prefix.clone(),
            player_suffix: self.player_suffix.clone(),
            nametag_visibility: self.nametag_visibility,
            collision_rule: self.collision_rule,
            color: self.color,
            options: self.pack_options(),
        }
    }

    pub fn to_add_or_modify_packet(&self, create_new: bool) -> SetPlayerTeam {
        SetPlayerTeam {
            name: self.name.clone(),
            method: if create_new { 0 } else { 2 },
            parameters: Some(self.to_parameters()),
            players: if create_new {
                self.players.iter().cloned().collect()
            } else {
                Vec::new()
            },
        }
    }
}

#[derive(Debug, Default)]
pub struct Scoreboard {
    objectives: IndexMap<String, Objective>,
    /// `(owner, objective_name) -> ScoreEntry`
    scores: IndexMap<(String, String), ScoreEntry>,
    display_slots: IndexMap<u8, String>,
    teams: IndexMap<String, PlayerTeam>,
    player_to_team: IndexMap<String, String>,
}

impl Scoreboard {
    pub fn add_objective(
        &mut self,
        name: String,
        criteria: String,
        display_name: Component,
        render_type: ObjectiveRenderType,
    ) -> Result<(Objective, SetObjective), String> {
        if self.objectives.contains_key(&name) {
            return Err(format!(
                "An objective with the name '{name}' already exists"
            ));
        }
        let obj = Objective {
            name: name.clone(),
            criteria,
            display_name,
            render_type,
            display_auto_update: false,
            number_format: None,
        };
        let pkt = obj.to_packet(0);
        self.objectives.insert(name, obj.clone());
        Ok((obj, pkt))
    }

    pub fn remove_objective(&mut self, name: &str) -> Result<Vec<play::Clientbound>, String> {
        let Some(obj) = self.objectives.shift_remove(name) else {
            return Err(format!("Unknown scoreboard objective '{name}'"));
        };
        self.scores.retain(|(_, o), _| o != name);
        let mut packets = Vec::new();
        let cleared_slots: Vec<u8> = self
            .display_slots
            .iter()
            .filter_map(|(&slot, o)| (o == name).then_some(slot))
            .collect();
        for slot_idx in cleared_slots {
            self.display_slots.shift_remove(&slot_idx);
            if let Some(slot) = display_slot_from_u8(slot_idx) {
                packets.push(play::Clientbound::SetDisplayObjective(
                    SetDisplayObjective {
                        slot,
                        objective_name: String::new(),
                    },
                ));
            }
        }
        packets.push(play::Clientbound::SetObjective(obj.to_packet(1)));
        Ok(packets)
    }

    pub fn get_objective(&self, name: &str) -> Option<&Objective> {
        self.objectives.get(name)
    }

    pub fn get_objective_mut(&mut self, name: &str) -> Option<&mut Objective> {
        self.objectives.get_mut(name)
    }

    pub fn objective_names(&self) -> Vec<String> {
        self.objectives.keys().cloned().collect()
    }

    pub fn objectives_iter(&self) -> impl Iterator<Item = &Objective> {
        self.objectives.values()
    }

    pub fn set_display_objective(
        &mut self,
        slot: DisplaySlot,
        objective_name: Option<&str>,
    ) -> Result<SetDisplayObjective, String> {
        let slot_idx = slot as u8;
        if let Some(name) = objective_name {
            if !self.objectives.contains_key(name) {
                return Err(format!("Unknown scoreboard objective '{name}'"));
            }
            self.display_slots.insert(slot_idx, name.to_string());
            Ok(SetDisplayObjective {
                slot,
                objective_name: name.to_string(),
            })
        } else {
            self.display_slots.shift_remove(&slot_idx);
            Ok(SetDisplayObjective {
                slot,
                objective_name: String::new(),
            })
        }
    }

    pub fn get_score(&self, owner: &str, objective: &str) -> Option<i32> {
        self.scores
            .get(&(owner.to_string(), objective.to_string()))
            .map(|e| e.value)
    }

    pub fn set_score(
        &mut self,
        owner: &str,
        objective: &str,
        value: i32,
    ) -> Result<SetScore, String> {
        if !self.objectives.contains_key(objective) {
            return Err(format!("Unknown scoreboard objective '{objective}'"));
        }
        let key = (owner.to_string(), objective.to_string());
        let entry = self.scores.entry(key).or_default();
        entry.value = value;
        Ok(SetScore {
            owner: owner.to_string(),
            objective_name: objective.to_string(),
            score: entry.value,
            display: entry.display.clone(),
            number_format: entry.number_format.clone(),
        })
    }

    pub fn add_score(
        &mut self,
        owner: &str,
        objective: &str,
        delta: i32,
    ) -> Result<SetScore, String> {
        let cur = self.get_score(owner, objective).unwrap_or(0);
        self.set_score(owner, objective, cur.wrapping_add(delta))
    }

    pub fn reset_score(&mut self, owner: &str, objective: Option<&str>) -> ResetScore {
        if let Some(obj) = objective {
            self.scores
                .shift_remove(&(owner.to_string(), obj.to_string()));
        } else {
            self.scores.retain(|(o, _), _| o != owner);
        }
        ResetScore {
            owner: owner.to_string(),
            objective_name: objective.map(str::to_string),
        }
    }

    pub fn tracked_players(&self) -> Vec<String> {
        let mut set = IndexSet::new();
        for (owner, _) in self.scores.keys() {
            set.insert(owner.clone());
        }
        set.into_iter().collect()
    }

    pub fn scores_for_player(&self, owner: &str) -> Vec<(String, i32)> {
        self.scores
            .iter()
            .filter_map(|((o, obj), e)| (o == owner).then_some((obj.clone(), e.value)))
            .collect()
    }

    pub fn add_team(&mut self, name: String) -> Result<SetPlayerTeam, String> {
        if self.teams.contains_key(&name) {
            return Err(format!("A team with the name '{name}' already exists"));
        }
        let team = PlayerTeam::new(name.clone());
        let pkt = team.to_add_or_modify_packet(true);
        self.teams.insert(name, team);
        Ok(pkt)
    }

    pub fn remove_team(&mut self, name: &str) -> Result<SetPlayerTeam, String> {
        let Some(team) = self.teams.shift_remove(name) else {
            return Err(format!("Unknown team '{name}'"));
        };
        for m in &team.players {
            if self.player_to_team.get(m).is_some_and(|t| t == name) {
                self.player_to_team.shift_remove(m);
            }
        }
        Ok(SetPlayerTeam {
            name: team.name,
            method: 1,
            parameters: None,
            players: Vec::new(),
        })
    }

    pub fn add_player_to_team(
        &mut self,
        player: &str,
        team_name: &str,
    ) -> Result<Vec<SetPlayerTeam>, String> {
        if !self.teams.contains_key(team_name) {
            return Err(format!("Unknown team '{team_name}'"));
        }
        let mut packets = Vec::new();
        if let Some(old_name) = self.player_to_team.get(player).cloned()
            && old_name != team_name
            && let Some(old_team) = self.teams.get_mut(&old_name)
        {
            old_team.players.shift_remove(player);
            packets.push(SetPlayerTeam {
                name: old_name,
                method: 4,
                parameters: None,
                players: vec![player.to_string()],
            });
        }
        if let Some(t) = self.teams.get_mut(team_name)
            && t.players.insert(player.to_string())
        {
            self.player_to_team
                .insert(player.to_string(), team_name.to_string());
            packets.push(SetPlayerTeam {
                name: team_name.to_string(),
                method: 3,
                parameters: None,
                players: vec![player.to_string()],
            });
        }
        Ok(packets)
    }

    pub fn remove_player_from_team(&mut self, player: &str) -> Option<SetPlayerTeam> {
        let old_name = self.player_to_team.shift_remove(player)?;
        if let Some(old_team) = self.teams.get_mut(&old_name) {
            old_team.players.shift_remove(player);
        }
        Some(SetPlayerTeam {
            name: old_name,
            method: 4,
            parameters: None,
            players: vec![player.to_string()],
        })
    }

    pub fn empty_team(&mut self, team_name: &str) -> Result<SetPlayerTeam, String> {
        let Some(team) = self.teams.get_mut(team_name) else {
            return Err(format!("Unknown team '{team_name}'"));
        };
        let removed: Vec<String> = team.players.drain(..).collect();
        for p in &removed {
            self.player_to_team.shift_remove(p);
        }
        Ok(SetPlayerTeam {
            name: team_name.to_string(),
            method: 4,
            parameters: None,
            players: removed,
        })
    }

    pub fn get_player_team(&self, player: &str) -> Option<&str> {
        self.player_to_team.get(player).map(String::as_str)
    }

    pub fn get_team(&self, name: &str) -> Option<&PlayerTeam> {
        self.teams.get(name)
    }

    pub fn get_team_mut(&mut self, name: &str) -> Option<&mut PlayerTeam> {
        self.teams.get_mut(name)
    }

    pub fn team_names(&self) -> Vec<String> {
        self.teams.keys().cloned().collect()
    }

    pub fn sync_packets_for_join(&self) -> Vec<play::Clientbound> {
        let mut out = Vec::new();
        for team in self.teams.values() {
            out.push(play::Clientbound::SetPlayerTeam(
                team.to_add_or_modify_packet(true),
            ));
        }
        for obj in self.objectives.values() {
            out.push(play::Clientbound::SetObjective(obj.to_packet(0)));
        }
        for (&slot_idx, obj_name) in &self.display_slots {
            if let Some(slot) = display_slot_from_u8(slot_idx) {
                out.push(play::Clientbound::SetDisplayObjective(
                    SetDisplayObjective {
                        slot,
                        objective_name: obj_name.clone(),
                    },
                ));
            }
        }
        for ((owner, obj), entry) in &self.scores {
            out.push(play::Clientbound::SetScore(SetScore {
                owner: owner.clone(),
                objective_name: obj.clone(),
                score: entry.value,
                display: entry.display.clone(),
                number_format: entry.number_format.clone(),
            }));
        }
        out
    }
}

pub fn display_slot_from_u8(v: u8) -> Option<DisplaySlot> {
    Some(match v {
        0 => DisplaySlot::List,
        1 => DisplaySlot::Sidebar,
        2 => DisplaySlot::BelowName,
        3 => DisplaySlot::TeamBlack,
        4 => DisplaySlot::TeamDarkBlue,
        5 => DisplaySlot::TeamDarkGreen,
        6 => DisplaySlot::TeamDarkAqua,
        7 => DisplaySlot::TeamDarkRed,
        8 => DisplaySlot::TeamDarkPurple,
        9 => DisplaySlot::TeamGold,
        10 => DisplaySlot::TeamGray,
        11 => DisplaySlot::TeamDarkGray,
        12 => DisplaySlot::TeamBlue,
        13 => DisplaySlot::TeamGreen,
        14 => DisplaySlot::TeamAqua,
        15 => DisplaySlot::TeamRed,
        16 => DisplaySlot::TeamLightPurple,
        17 => DisplaySlot::TeamYellow,
        18 => DisplaySlot::TeamWhite,
        _ => return None,
    })
}

pub fn parse_display_slot(s: &str) -> Option<DisplaySlot> {
    Some(match s {
        "list" => DisplaySlot::List,
        "sidebar" => DisplaySlot::Sidebar,
        "below_name" => DisplaySlot::BelowName,
        "sidebar.team.black" => DisplaySlot::TeamBlack,
        "sidebar.team.dark_blue" => DisplaySlot::TeamDarkBlue,
        "sidebar.team.dark_green" => DisplaySlot::TeamDarkGreen,
        "sidebar.team.dark_aqua" => DisplaySlot::TeamDarkAqua,
        "sidebar.team.dark_red" => DisplaySlot::TeamDarkRed,
        "sidebar.team.dark_purple" => DisplaySlot::TeamDarkPurple,
        "sidebar.team.gold" => DisplaySlot::TeamGold,
        "sidebar.team.gray" => DisplaySlot::TeamGray,
        "sidebar.team.dark_gray" => DisplaySlot::TeamDarkGray,
        "sidebar.team.blue" => DisplaySlot::TeamBlue,
        "sidebar.team.green" => DisplaySlot::TeamGreen,
        "sidebar.team.aqua" => DisplaySlot::TeamAqua,
        "sidebar.team.red" => DisplaySlot::TeamRed,
        "sidebar.team.light_purple" => DisplaySlot::TeamLightPurple,
        "sidebar.team.yellow" => DisplaySlot::TeamYellow,
        "sidebar.team.white" => DisplaySlot::TeamWhite,
        _ => return None,
    })
}

pub fn parse_team_color(s: &str) -> Option<TeamColor> {
    Some(match s {
        "black" => TeamColor::Black,
        "dark_blue" => TeamColor::DarkBlue,
        "dark_green" => TeamColor::DarkGreen,
        "dark_aqua" => TeamColor::DarkAqua,
        "dark_red" => TeamColor::DarkRed,
        "dark_purple" => TeamColor::DarkPurple,
        "gold" => TeamColor::Gold,
        "gray" => TeamColor::Gray,
        "dark_gray" => TeamColor::DarkGray,
        "blue" => TeamColor::Blue,
        "green" => TeamColor::Green,
        "aqua" => TeamColor::Aqua,
        "red" => TeamColor::Red,
        "light_purple" => TeamColor::LightPurple,
        "yellow" => TeamColor::Yellow,
        "white" => TeamColor::White,
        _ => return None,
    })
}

pub fn team_color_style(c: TeamColor) -> Style {
    let _ = c;
    Style::EMPTY
}

/// Thread-safe shared scoreboard across the multi-core server.
#[derive(Debug, Default)]
pub struct SharedScoreboard {
    pub inner: RwLock<Scoreboard>,
}

impl SharedScoreboard {
    pub fn new() -> Self {
        Self::default()
    }
}
