//! Client-side replicated world state fed by server packets.

use indexmap::{IndexMap, IndexSet};
use lux_core::chat::Component;
use lux_core::{BlockPos, GameType, Identifier, ItemStack};
use lux_nbt::{CompoundTag, Tag};
use lux_protocol::codec::Angle;
use lux_protocol::packets::common::TagPayload;
use lux_protocol::packets::play::{
    self, CommonPlayerSpawnInfo, Difficulty, EntityDataValue, GlobalPos, LevelChunkWithLight,
    PositionPath, VecDelta,
};
use lux_protocol::types::player_info::action as pi_action;
use lux_protocol::types::{CommandNode, PlayerInfoEntry};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct RemoteEntity {
    pub entity_id: i32,
    pub uuid: Uuid,
    pub entity_type: i32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub y_rot: Angle,
    pub x_rot: Angle,
    pub y_head_rot: Angle,
    pub flags: u8,
    pub pose: i32,
    pub swung: u32,
}

#[derive(Debug, Clone, Default)]
pub struct ClientWorld {
    pub player_id: i32,
    pub spawn_info: Option<CommonPlayerSpawnInfo>,
    pub spawn_pos: Option<GlobalPos>,
    pub game_mode: Option<GameType>,
    pub difficulty: Option<Difficulty>,
    pub chunk_center: Option<(i32, i32)>,
    pub chunks: IndexMap<(i32, i32), LevelChunkWithLight>,
    pub total_chunks_received: usize,
    pub entities: IndexMap<i32, RemoteEntity>,
    pub player_list: IndexMap<Uuid, PlayerInfoEntry>,
    pub chat_log: Vec<Component>,
    pub command_nodes: Vec<CommandNode>,
    pub position: [f64; 3],
    pub y_rot: f32,
    pub x_rot: f32,
    pub last_teleport_id: Option<i32>,
    pub game_time: i64,
    pub tick_rate: f32,
    pub frozen: bool,
    pub start_waiting_chunks_seen: bool,
    pub player_loaded_sent: bool,
    pub keep_alives_received: usize,
    pub keep_alives_answered: usize,
    pub teleports_confirmed: usize,
    pub config_registries: IndexMap<Identifier, usize>,
    pub config_registry_entries: IndexMap<Identifier, Vec<(Identifier, Option<Tag>)>>,
    pub config_tags: Vec<(Identifier, TagPayload)>,
    pub config_tags_count: usize,
    pub play_tags_updates: usize,
    pub play_tags: Vec<(Identifier, TagPayload)>,
    pub light_updates_received: usize,
    pub last_light_update: Option<(i32, i32, lux_protocol::types::LightData)>,
    pub known_packs_exchanged: bool,
    pub server_data_seen: bool,
    pub server_motd: Option<Component>,
    pub disconnected: Option<Component>,
    pub compression_threshold: Option<i32>,
    pub compression_packet_seen: bool,
    // M4 world & container tracking
    pub block_updates: IndexMap<BlockPos, i32>,
    pub block_destructions: IndexMap<BlockPos, u8>,
    pub last_block_changed_ack: Option<i32>,
    pub block_entity_tags: IndexMap<BlockPos, (i32, CompoundTag)>,
    pub open_screen: Option<(i32, i32, Component)>,
    pub container_slots: IndexMap<(i32, i16), ItemStack>,
    pub container_state_id: i32,
    pub carried_item: Option<ItemStack>,
    pub container_data: IndexMap<(i32, i16), i16>,
    pub selected_slot: i32,
    pub open_sign: Option<BlockPos>,
    // M5 health, combat, effects, explosions, pickups
    pub health: f32,
    pub food: i32,
    pub saturation: f32,
    pub dead: bool,
    pub death_message: Option<Component>,
    pub experience_level: i32,
    pub total_experience: i32,
    pub active_effects: IndexMap<i32, (i32, i32)>,
    pub hurt_animations: usize,
    pub explosions_seen: usize,
    pub items_taken: usize,
    pub respawn_count: usize,
    // M6 block events (piston extend/retract, note block, chest open/close)
    pub block_events: Vec<play::BlockEvent>,
    // M7 commands, scoreboard, teams, bossbars, titles, gamerules
    pub last_suggestions: Option<play::CommandSuggestions>,
    pub objectives: IndexMap<String, (Component, play::ObjectiveRenderType)>,
    pub scores: IndexMap<(String, String), i32>,
    pub display_slots: IndexMap<u8, String>,
    pub teams: IndexMap<String, (Option<play::TeamParameters>, Vec<String>)>,
    pub boss_bars: IndexMap<Uuid, (Component, f32, play::BossBarColor, play::BossBarOverlay, u8)>,
    pub title: Option<Component>,
    pub subtitle: Option<Component>,
    pub action_bar: Option<Component>,
    pub title_times: Option<(i32, i32, i32)>,
    pub game_rules: IndexMap<Identifier, String>,
    // M8 survival: stats, advancements, merchant trades, recipe book, maps
    pub stats: IndexMap<(i32, i32), i32>,
    pub advancements: IndexMap<Identifier, Vec<(String, Option<i64>)>>,
    pub advancements_tab: Option<Identifier>,
    pub merchant_offers: Option<(i32, Vec<play::MerchantOfferWire>, i32, i32, bool, bool)>,
    pub recipe_book_recipes: Vec<i32>,
    pub recipe_book_set: IndexSet<i32>,
    pub recipe_book_settings: Option<play::RecipeBookSettings>,
    pub maps: IndexMap<i32, (i8, bool, Vec<u8>, Vec<play::MapDecorationWire>)>,
    pub world_border: Option<play::InitializeBorder>,
    pub border_size: Option<f64>,
}

impl ClientWorld {
    /// Applies a decoded play packet by value, moving chunk & tag payloads without extra cloning.
    pub fn apply_play_owned(&mut self, pkt: play::Clientbound) {
        match pkt {
            play::Clientbound::Login(login) => {
                self.player_id = login.player_id;
                self.game_mode = Some(login.spawn_info.game_type);
                self.spawn_info = Some(login.spawn_info);
            }
            play::Clientbound::SetDefaultSpawnPosition(sp) => {
                self.spawn_pos = Some(sp.pos);
            }
            play::Clientbound::LevelChunkWithLight(c) => {
                self.total_chunks_received += 1;
                self.chunks.insert((c.x, c.z), c);
            }
            play::Clientbound::LightUpdate(lu) => {
                self.light_updates_received += 1;
                if let Some(chunk) = self.chunks.get_mut(&(lu.x, lu.z)) {
                    chunk.light = lu.light.clone();
                }
                self.last_light_update = Some((lu.x, lu.z, lu.light));
            }
            play::Clientbound::SystemChat(sc) => {
                self.chat_log.push(sc.content);
            }
            play::Clientbound::ServerData(sd) => {
                self.server_data_seen = true;
                self.server_motd = Some(sd.motd);
            }
            play::Clientbound::Commands(cmds) => {
                self.command_nodes = cmds.entries;
            }
            play::Clientbound::UpdateTags(ut) => {
                self.play_tags_updates += 1;
                self.play_tags = ut.tags;
            }
            play::Clientbound::Respawn(rs) => {
                if self
                    .spawn_info
                    .as_ref()
                    .is_some_and(|s| s.dimension != rs.spawn_info.dimension)
                {
                    self.chunks.clear();
                    self.entities.clear();
                }
                self.game_mode = Some(rs.spawn_info.game_type);
                self.spawn_info = Some(rs.spawn_info);
                self.dead = false;
                self.respawn_count += 1;
            }
            play::Clientbound::RecipeBookAdd(rba) => {
                if rba.replace {
                    self.recipe_book_recipes.clear();
                    self.recipe_book_set.clear();
                }
                for e in &rba.entries {
                    if self.recipe_book_set.insert(e.id) {
                        self.recipe_book_recipes.push(e.id);
                    }
                }
            }
            play::Clientbound::RecipeBookRemove(rbr) => {
                for id in &rbr.recipes {
                    self.recipe_book_set.shift_remove(id);
                }
                self.recipe_book_recipes
                    .retain(|id| self.recipe_book_set.contains(id));
            }
            other => self.apply_play(&other),
        }
    }

    pub fn apply_play(&mut self, pkt: &play::Clientbound) {
        match pkt {
            play::Clientbound::Login(login) => {
                self.player_id = login.player_id;
                self.game_mode = Some(login.spawn_info.game_type);
                self.spawn_info = Some(login.spawn_info.clone());
            }
            play::Clientbound::ChangeDifficulty(cd) => {
                self.difficulty = Some(cd.difficulty);
            }
            play::Clientbound::SetDefaultSpawnPosition(sp) => {
                self.spawn_pos = Some(sp.pos.clone());
            }
            play::Clientbound::PlayerPosition(pp) => {
                self.position = pp.change.position;
                self.y_rot = pp.change.y_rot;
                self.x_rot = pp.change.x_rot;
                self.last_teleport_id = Some(pp.id);
            }
            play::Clientbound::GameEvent(ge) => {
                if ge.event == 13 {
                    self.start_waiting_chunks_seen = true;
                } else if ge.event == 3 {
                    self.game_mode = Some(GameType::by_id(ge.param as i32));
                }
            }
            play::Clientbound::SetChunkCacheCenter(c) => {
                self.chunk_center = Some((c.x, c.z));
            }
            play::Clientbound::LevelChunkWithLight(c) => {
                self.total_chunks_received += 1;
                self.chunks.insert((c.x, c.z), c.clone());
            }
            play::Clientbound::LightUpdate(lu) => {
                self.light_updates_received += 1;
                self.last_light_update = Some((lu.x, lu.z, lu.light.clone()));
                if let Some(chunk) = self.chunks.get_mut(&(lu.x, lu.z)) {
                    chunk.light = lu.light.clone();
                }
            }
            play::Clientbound::ForgetLevelChunk(f) => {
                self.chunks.shift_remove(&(f.pos.x, f.pos.z));
            }
            play::Clientbound::SystemChat(sc) => {
                self.chat_log.push(sc.content.clone());
            }
            play::Clientbound::ServerData(sd) => {
                self.server_data_seen = true;
                self.server_motd = Some(sd.motd.clone());
            }
            play::Clientbound::SetTime(st) => {
                self.game_time = st.game_time;
            }
            play::Clientbound::TickingState(ts) => {
                self.tick_rate = ts.tick_rate;
                self.frozen = ts.is_frozen;
            }
            play::Clientbound::Commands(cmds) => {
                self.command_nodes = cmds.entries.clone();
            }
            play::Clientbound::KeepAlive(_) => {
                self.keep_alives_received += 1;
            }
            play::Clientbound::AddEntity(ae) => {
                self.entities.insert(
                    ae.id,
                    RemoteEntity {
                        entity_id: ae.id,
                        uuid: ae.uuid,
                        entity_type: ae.entity_type,
                        x: ae.x,
                        y: ae.y,
                        z: ae.z,
                        y_rot: ae.y_rot,
                        x_rot: ae.x_rot,
                        y_head_rot: ae.y_head_rot,
                        flags: 0,
                        pose: 0,
                        swung: 0,
                    },
                );
            }
            play::Clientbound::RemoveEntities(re) => {
                for id in &re.entity_ids {
                    self.entities.shift_remove(&id.0);
                }
            }
            play::Clientbound::MoveEntityPos(mp) => {
                if let Some(ent) = self.entities.get_mut(&mp.entity_id) {
                    apply_vec_delta(ent, &mp.delta);
                }
            }
            play::Clientbound::MoveEntityPosRot(mpr) => {
                if let Some(ent) = self.entities.get_mut(&mpr.entity_id) {
                    apply_vec_delta(ent, &mpr.delta);
                    ent.y_rot = Angle(mpr.y_rot);
                    ent.x_rot = Angle(mpr.x_rot);
                }
            }
            play::Clientbound::MoveEntityRot(mr) => {
                if let Some(ent) = self.entities.get_mut(&mr.entity_id) {
                    ent.y_rot = Angle(mr.y_rot);
                    ent.x_rot = Angle(mr.x_rot);
                }
            }
            play::Clientbound::EntityPositionSync(eps) => {
                if let Some(ent) = self.entities.get_mut(&eps.id) {
                    match &eps.path {
                        PositionPath::Linear(p) => {
                            ent.x = p[0];
                            ent.y = p[1];
                            ent.z = p[2];
                        }
                        PositionPath::Stepped(steps) => {
                            if let Some((p, _)) = steps.last() {
                                ent.x = p[0];
                                ent.y = p[1];
                                ent.z = p[2];
                            }
                        }
                    }
                    ent.y_rot = Angle::from_degrees(eps.y_rot);
                    ent.x_rot = Angle::from_degrees(eps.x_rot);
                }
            }
            play::Clientbound::TeleportEntity(te) => {
                if let Some(ent) = self.entities.get_mut(&te.id) {
                    ent.x = te.change.position[0];
                    ent.y = te.change.position[1];
                    ent.z = te.change.position[2];
                    ent.y_rot = Angle::from_degrees(te.change.y_rot);
                    ent.x_rot = Angle::from_degrees(te.change.x_rot);
                }
            }
            play::Clientbound::RotateHead(rh) => {
                if let Some(ent) = self.entities.get_mut(&rh.entity_id) {
                    ent.y_head_rot = rh.y_head_rot;
                }
            }
            play::Clientbound::SetEntityData(sed) => {
                if let Some(ent) = self.entities.get_mut(&sed.id) {
                    for item in &sed.items {
                        if item.index == 0
                            && let EntityDataValue::Byte(b) = item.value
                        {
                            ent.flags = b as u8;
                        } else if item.index == 6
                            && let EntityDataValue::VarInt(p) = item.value
                        {
                            ent.pose = p;
                        }
                    }
                }
            }
            play::Clientbound::Animate(an) => {
                if let Some(ent) = self.entities.get_mut(&an.id) {
                    ent.swung += 1;
                }
            }
            play::Clientbound::SwingAnimation(sa) => {
                if let Some(ent) = self.entities.get_mut(&sa.entity_id) {
                    ent.swung += 1;
                }
            }
            play::Clientbound::PlayerInfoUpdate(piu) => {
                for entry in &piu.entries {
                    let slot = self.player_list.entry(entry.profile_id).or_insert_with(|| {
                        PlayerInfoEntry {
                            profile_id: entry.profile_id,
                            ..Default::default()
                        }
                    });
                    if piu.actions.get(pi_action::ADD_PLAYER) {
                        slot.name = entry.name.clone();
                        slot.properties = entry.properties.clone();
                    }
                    if piu.actions.get(pi_action::UPDATE_GAME_MODE) {
                        slot.game_mode = entry.game_mode;
                    }
                    if piu.actions.get(pi_action::UPDATE_LISTED) {
                        slot.listed = entry.listed;
                    }
                    if piu.actions.get(pi_action::UPDATE_LATENCY) {
                        slot.latency = entry.latency;
                    }
                    if piu.actions.get(pi_action::UPDATE_DISPLAY_NAME) {
                        slot.display_name = entry.display_name.clone();
                    }
                    if piu.actions.get(pi_action::UPDATE_LIST_ORDER) {
                        slot.list_order = entry.list_order;
                    }
                    if piu.actions.get(pi_action::UPDATE_HAT) {
                        slot.show_hat = entry.show_hat;
                    }
                }
            }
            play::Clientbound::PlayerInfoRemove(pir) => {
                for id in &pir.profile_ids {
                    self.player_list.shift_remove(id);
                }
            }
            play::Clientbound::UpdateTags(ut) => {
                self.play_tags_updates += 1;
                self.play_tags = ut.tags.clone();
            }
            play::Clientbound::BlockUpdate(bu) => {
                self.block_updates.insert(bu.pos, bu.block_state);
            }
            play::Clientbound::SectionBlocksUpdate(sbu) => {
                let sec = sbu.section_pos;
                for packed in &sbu.states {
                    let rel = (packed.0 & 4095) as i16;
                    let st = (packed.0 as u64 >> 12) as i32;
                    let bp = sec.relative_to_block_pos(rel);
                    self.block_updates.insert(bp, st);
                }
            }
            play::Clientbound::BlockChangedAck(ack) => {
                self.last_block_changed_ack = Some(ack.sequence);
            }
            play::Clientbound::BlockDestruction(bd) => {
                if bd.progress >= 10 {
                    self.block_destructions.shift_remove(&bd.pos);
                } else {
                    self.block_destructions.insert(bd.pos, bd.progress);
                }
            }
            play::Clientbound::BlockEntityData(be) => {
                self.block_entity_tags
                    .insert(be.pos, (be.block_entity_type, be.tag.0.clone()));
            }
            play::Clientbound::OpenScreen(os) => {
                self.open_screen = Some((os.container_id, os.menu_type, os.title.clone()));
            }
            play::Clientbound::ContainerClose(cc) => {
                if let Some((cid, _, _)) = &self.open_screen
                    && *cid == cc.container_id
                {
                    self.open_screen = None;
                }
            }
            play::Clientbound::ContainerSetContent(csc) => {
                self.container_state_id = csc.state_id;
                for (idx, stack) in csc.items.iter().enumerate() {
                    self.container_slots
                        .insert((csc.container_id, idx as i16), stack.clone());
                }
                self.carried_item = Some(csc.carried_item.clone());
            }
            play::Clientbound::ContainerSetSlot(css) => {
                self.container_state_id = css.state_id;
                if css.container_id == -1 && css.slot == -1 {
                    self.carried_item = Some(css.item_stack.clone());
                } else {
                    self.container_slots
                        .insert((css.container_id, css.slot), css.item_stack.clone());
                }
            }
            play::Clientbound::ContainerSetData(csd) => {
                self.container_data
                    .insert((csd.container_id, csd.id), csd.value);
            }
            play::Clientbound::SetCursorItem(sci) => {
                self.carried_item = Some(sci.contents.clone());
            }
            play::Clientbound::SetPlayerInventory(spi) => {
                self.container_slots
                    .insert((0, spi.slot as i16), spi.contents.clone());
            }
            play::Clientbound::SetHeldSlot(shs) => {
                self.selected_slot = shs.slot;
            }
            play::Clientbound::OpenSignEditor(ose) => {
                self.open_sign = Some(ose.pos);
            }
            play::Clientbound::SetHealth(sh) => {
                self.health = sh.health;
                self.food = sh.food;
                self.saturation = sh.saturation;
                if sh.health <= 0.0 {
                    self.dead = true;
                }
            }
            play::Clientbound::PlayerCombatKill(pck) => {
                if pck.player_id == self.player_id {
                    self.dead = true;
                    self.death_message = Some(pck.message.clone());
                }
            }
            play::Clientbound::Respawn(rs) => {
                if self
                    .spawn_info
                    .as_ref()
                    .is_some_and(|s| s.dimension != rs.spawn_info.dimension)
                {
                    self.chunks.clear();
                    self.entities.clear();
                }
                self.spawn_info = Some(rs.spawn_info.clone());
                self.game_mode = Some(rs.spawn_info.game_type);
                self.dead = false;
                self.respawn_count += 1;
            }
            play::Clientbound::InitializeBorder(ib) => {
                self.border_size = Some(ib.new_size);
                self.world_border = Some(ib.clone());
            }
            play::Clientbound::SetBorderSize(sb) => {
                self.border_size = Some(sb.size);
            }
            play::Clientbound::SetBorderLerpSize(sl) => {
                self.border_size = Some(sl.new_size);
            }
            play::Clientbound::SetBorderCenter(sc) => {
                if let Some(wb) = &mut self.world_border {
                    wb.new_center_x = sc.new_center_x;
                    wb.new_center_z = sc.new_center_z;
                }
            }
            play::Clientbound::SetExperience(se) => {
                self.experience_level = se.experience_level;
                self.total_experience = se.total_experience;
            }
            play::Clientbound::UpdateMobEffect(ume) => {
                if ume.entity_id == self.player_id {
                    self.active_effects
                        .insert(ume.effect, (ume.amplifier, ume.duration_ticks));
                }
            }
            play::Clientbound::RemoveMobEffect(rme) => {
                if rme.entity_id == self.player_id {
                    self.active_effects.shift_remove(&rme.effect);
                }
            }
            play::Clientbound::HurtAnimation(_) => {
                self.hurt_animations += 1;
            }
            play::Clientbound::Explode(_) => {
                self.explosions_seen += 1;
            }
            play::Clientbound::TakeItemEntity(_) => {
                self.items_taken += 1;
            }
            play::Clientbound::BlockEvent(be) => {
                self.block_events.push(*be);
            }
            play::Clientbound::CommandSuggestions(cs) => {
                self.last_suggestions = Some(cs.clone());
            }
            play::Clientbound::SetObjective(so) => {
                if so.method == 1 {
                    self.objectives.shift_remove(&so.objective_name);
                } else {
                    self.objectives.insert(
                        so.objective_name.clone(),
                        (so.display_name.clone(), so.render_type),
                    );
                }
            }
            play::Clientbound::SetScore(ss) => {
                self.scores
                    .insert((ss.owner.clone(), ss.objective_name.clone()), ss.score);
            }
            play::Clientbound::ResetScore(rs) => {
                if let Some(obj) = &rs.objective_name {
                    self.scores.shift_remove(&(rs.owner.clone(), obj.clone()));
                } else {
                    self.scores.retain(|(o, _), _| o != &rs.owner);
                }
            }
            play::Clientbound::SetDisplayObjective(sd) => {
                let slot = sd.slot as u8;
                if sd.objective_name.is_empty() {
                    self.display_slots.shift_remove(&slot);
                } else {
                    self.display_slots.insert(slot, sd.objective_name.clone());
                }
            }
            play::Clientbound::SetPlayerTeam(spt) => match spt.method {
                0 => {
                    self.teams.insert(
                        spt.name.clone(),
                        (spt.parameters.clone(), spt.players.clone()),
                    );
                }
                1 => {
                    self.teams.shift_remove(&spt.name);
                }
                2 => {
                    if let Some(entry) = self.teams.get_mut(&spt.name) {
                        entry.0 = spt.parameters.clone();
                    }
                }
                3 => {
                    let entry = self.teams.entry(spt.name.clone()).or_default();
                    for p in &spt.players {
                        if !entry.1.contains(p) {
                            entry.1.push(p.clone());
                        }
                    }
                }
                4 => {
                    if let Some(entry) = self.teams.get_mut(&spt.name) {
                        entry.1.retain(|p| !spt.players.contains(p));
                    }
                }
                _ => {}
            },
            play::Clientbound::BossEvent(be) => match &be.operation {
                play::BossBarOperation::Add {
                    name,
                    progress,
                    color,
                    overlay,
                    flags,
                } => {
                    self.boss_bars
                        .insert(be.id, (name.clone(), *progress, *color, *overlay, *flags));
                }
                play::BossBarOperation::Remove => {
                    self.boss_bars.shift_remove(&be.id);
                }
                play::BossBarOperation::UpdateProgress(p) => {
                    if let Some(b) = self.boss_bars.get_mut(&be.id) {
                        b.1 = *p;
                    }
                }
                play::BossBarOperation::UpdateName(n) => {
                    if let Some(b) = self.boss_bars.get_mut(&be.id) {
                        b.0 = n.clone();
                    }
                }
                play::BossBarOperation::UpdateStyle { color, overlay } => {
                    if let Some(b) = self.boss_bars.get_mut(&be.id) {
                        b.2 = *color;
                        b.3 = *overlay;
                    }
                }
                play::BossBarOperation::UpdateProperties(f) => {
                    if let Some(b) = self.boss_bars.get_mut(&be.id) {
                        b.4 = *f;
                    }
                }
            },
            play::Clientbound::SetTitleText(t) => {
                self.title = Some(t.text.clone());
            }
            play::Clientbound::SetSubtitleText(t) => {
                self.subtitle = Some(t.text.clone());
            }
            play::Clientbound::SetActionBarText(t) => {
                self.action_bar = Some(t.text.clone());
            }
            play::Clientbound::SetTitlesAnimation(a) => {
                self.title_times = Some((a.fade_in, a.stay, a.fade_out));
            }
            play::Clientbound::ClearTitles(c) => {
                self.title = None;
                self.subtitle = None;
                self.action_bar = None;
                if c.reset_times {
                    self.title_times = None;
                }
            }
            play::Clientbound::GameRuleValues(gr) => {
                for (k, v) in &gr.values {
                    self.game_rules.insert(k.clone(), v.clone());
                }
            }
            play::Clientbound::AwardStats(st) => {
                for sv in &st.stats {
                    self.stats.insert((sv.stat_type, sv.value_id), sv.count);
                }
            }
            play::Clientbound::UpdateAdvancements(ua) => {
                if ua.should_reset {
                    self.advancements.clear();
                }
                for rem in &ua.removed {
                    self.advancements.shift_remove(rem);
                }
                for (id, criteria) in &ua.progress {
                    self.advancements.insert(id.clone(), criteria.clone());
                }
                for added in &ua.added {
                    self.advancements.entry(added.id.clone()).or_default();
                }
            }
            play::Clientbound::SelectAdvancementsTab(t) => {
                self.advancements_tab = t.tab.clone();
            }
            play::Clientbound::MerchantOffers(mo) => {
                self.merchant_offers = Some((
                    mo.container_id,
                    mo.offers.clone(),
                    mo.villager_level,
                    mo.villager_xp,
                    mo.show_progress,
                    mo.can_restock,
                ));
            }
            play::Clientbound::RecipeBookAdd(rba) => {
                if rba.replace {
                    self.recipe_book_recipes.clear();
                    self.recipe_book_set.clear();
                }
                for e in &rba.entries {
                    if self.recipe_book_set.insert(e.id) {
                        self.recipe_book_recipes.push(e.id);
                    }
                }
            }
            play::Clientbound::RecipeBookRemove(rbr) => {
                for id in &rbr.recipes {
                    self.recipe_book_set.shift_remove(id);
                }
                self.recipe_book_recipes
                    .retain(|id| self.recipe_book_set.contains(id));
            }
            play::Clientbound::RecipeBookSettings(rbs) => {
                self.recipe_book_settings = Some(*rbs);
            }
            play::Clientbound::MapItemData(m) => {
                let entry = self
                    .maps
                    .entry(m.map_id)
                    .or_insert_with(|| (m.scale, m.locked, vec![0u8; 16384], Vec::new()));
                entry.0 = m.scale;
                entry.1 = m.locked;
                if let Some(decs) = &m.decorations {
                    entry.3 = decs.clone();
                }
                if let Some(p) = &m.color_patch {
                    for row in 0..usize::from(p.height) {
                        for col in 0..usize::from(p.width) {
                            let sx = usize::from(p.start_x) + col;
                            let sy = usize::from(p.start_y) + row;
                            if sx < 128 && sy < 128 {
                                let src_i = row * usize::from(p.width) + col;
                                if src_i < p.map_colors.len() {
                                    entry.2[sy * 128 + sx] = p.map_colors[src_i];
                                }
                            }
                        }
                    }
                }
            }
            play::Clientbound::Disconnect(dc) => {
                self.disconnected = Some(dc.reason.clone());
            }
            _ => {}
        }
    }
}

fn apply_vec_delta(ent: &mut RemoteEntity, delta: &VecDelta) {
    match delta {
        VecDelta::Linear { xa, ya, za } => {
            ent.x += f64::from(*xa) / 4096.0;
            ent.y += f64::from(*ya) / 4096.0;
            ent.z += f64::from(*za) / 4096.0;
        }
        VecDelta::Stepped(steps) => {
            for s in steps {
                ent.x += f64::from(s.xa) / 4096.0;
                ent.y += f64::from(s.ya) / 4096.0;
                ent.z += f64::from(s.za) / 4096.0;
            }
        }
    }
}
