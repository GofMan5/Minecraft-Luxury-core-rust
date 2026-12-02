//! Multi-core simulated non-player entities (`ItemEntity`, `ExperienceOrb`, `Projectile`,
//! `FallingBlockEntity`, `PrimedTnt`, `Boat`, `Minecart`, `DisplayEntity`), ticking per
//! `RegionWorld` and handing off across spatial region boundaries via `RegionMsg::HandoffSimEntity`.

use std::sync::Arc;

use lux_core::chat::Component;
use lux_core::{AABB, BlockPos, ChunkPos, GameType, Identifier, ItemStack, Vec3};
use lux_data::builtin_registries::ENTITY_TYPE;
use lux_data::entity_data::serializers as ds;
use lux_jcompat::mth;
use lux_protocol::packets::common::HumanoidArm;
use lux_protocol::packets::play::{EntityDataEntry, EntityDataValue};
use uuid::Uuid;

use crate::runtime::chunk_store::{ChunkBlockReader, ShardedChunkStore};
use crate::runtime::entity_dir::{EntitySnapshot, ShardedEntityDirectory};
use crate::world::entity::ai::{AiBreedCandidate, AiTargetCandidate};
use crate::world::entity::entity::Entity;
use crate::world::entity::mob::{MobState, lookup_mob_species};
use crate::world::level::block_state_props::{collision_boxes, is_air, is_water_state};
use crate::world::level::poi::PoiManager;
use crate::world::phys::transformation::Transformation;
use crate::world::phys::voxel_shape::raycast_boxes;

#[derive(Debug, Clone)]
pub struct SimHitTarget {
    pub entity_id: i32,
    pub conn_id: Option<u64>,
    pub is_player: bool,
    pub aabb: AABB,
    pub pos: Vec3,
}

#[derive(Debug, Clone)]
pub enum SimEntityKind {
    Item {
        stack: ItemStack,
        pickup_delay: i32,
        age: i32,
    },
    ExperienceOrb {
        value: i32,
        age: i32,
    },
    Arrow {
        owner_id: Option<i32>,
        pickup_stack: ItemStack,
        in_ground: bool,
        in_ground_ticks: i32,
        base_damage: f64,
    },
    Snowball {
        owner_id: Option<i32>,
    },
    EnderPearl {
        owner_id: Option<i32>,
        owner_uuid: Option<Uuid>,
    },
    FallingBlock {
        block_state: u16,
        drop_item: bool,
        time: i32,
    },
    PrimedTnt {
        fuse: i32,
        block_state: u16,
        power: f32,
        owner_id: Option<i32>,
    },
    Boat {
        variant: &'static str,
    },
    Minecart {
        variant: &'static str,
    },
    BlockDisplay {
        block_state: u16,
        transform: Transformation,
    },
    ItemDisplay {
        stack: ItemStack,
        transform: Transformation,
    },
    TextDisplay {
        text: Box<Component>,
        line_width: i32,
        background: i32,
        transform: Transformation,
    },
    Mob(Box<MobState>),
}

#[derive(Debug, Clone)]
pub struct SimEntity {
    pub entity: Entity,
    pub kind: SimEntityKind,
    pub dim_id: u16,
    pub cached_snapshot: Option<Arc<EntitySnapshot>>,
    pub cached_sim_data: Arc<[EntityDataEntry]>,
    pub sim_data_version: u64,
    pub last_pub_sig: u64,
}

#[derive(Debug, Clone)]
pub struct ProjectileHit {
    pub conn_id: Option<u64>,
    pub entity_id: i32,
    pub velocity: Vec3,
    pub damage: f32,
    pub owner_id: Option<i32>,
    pub direct_id: Option<i32>,
}

#[derive(Debug, Default)]
pub struct SimTickEffects {
    pub pickups_item: Vec<(u64, i32, ItemStack)>,
    pub pickups_xp: Vec<(u64, i32, i32)>,
    pub projectile_hits: Vec<ProjectileHit>,
    pub pearl_teleports: Vec<(Uuid, Option<i32>, Vec3)>,
    pub place_blocks: Vec<(BlockPos, u16)>,
    pub drop_items: Vec<(Vec3, ItemStack)>,
    pub explosions: Vec<(Option<i32>, Vec3, f32)>,
    pub mob_melee_hits: Vec<(i32, Option<u64>, f32, Vec3, i32)>,
    pub mob_shoot_arrows: Vec<(i32, Vec3, Vec3, f64)>,
    pub self_damages: Vec<(i32, crate::world::entity::damage_source::DamageKind, f32)>,
    pub spawn_mobs: Vec<MobState>,
    pub consume_love: Vec<i32>,
}

impl SimTickEffects {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.pickups_item.is_empty()
            && self.pickups_xp.is_empty()
            && self.projectile_hits.is_empty()
            && self.pearl_teleports.is_empty()
            && self.place_blocks.is_empty()
            && self.drop_items.is_empty()
            && self.explosions.is_empty()
            && self.mob_melee_hits.is_empty()
            && self.mob_shoot_arrows.is_empty()
            && self.self_damages.is_empty()
            && self.spawn_mobs.is_empty()
            && self.consume_love.is_empty()
    }
}

impl SimEntity {
    pub fn new(id: i32, pos: Vec3, delta: Vec3, kind: SimEntityKind) -> Self {
        let mut entity = Entity::new(id, Uuid::new_v4(), pos);
        entity.delta_movement = delta;
        let mut s = Self {
            entity,
            kind,
            dim_id: 0,
            cached_snapshot: None,
            cached_sim_data: Arc::from([]),
            sim_data_version: 1,
            last_pub_sig: u64::MAX,
        };
        let init_data = s.metadata_entries();
        if !init_data.is_empty() {
            s.cached_sim_data = Arc::from(init_data);
        }
        s
    }

    pub fn from_mob(mob: MobState) -> Self {
        let mut entity = mob.living.entity.clone();
        entity.delta_movement = mob.living.entity.delta_movement;
        let mut s = Self {
            entity,
            kind: SimEntityKind::Mob(Box::new(mob)),
            dim_id: 0,
            cached_snapshot: None,
            cached_sim_data: Arc::from([]),
            sim_data_version: 1,
            last_pub_sig: u64::MAX,
        };
        let init_data = s.metadata_entries();
        if !init_data.is_empty() {
            s.cached_sim_data = Arc::from(init_data);
        }
        s
    }

    pub fn spawn_by_name(id: i32, raw_type: &str, pos: Vec3) -> Option<Self> {
        let bare = raw_type.strip_prefix("minecraft:").unwrap_or(raw_type);
        let kind = match bare {
            "item" => SimEntityKind::Item {
                stack: ItemStack::new(Identifier::vanilla("stone"), 1),
                pickup_delay: 10,
                age: 0,
            },
            "experience_orb" => SimEntityKind::ExperienceOrb { value: 5, age: 0 },
            "arrow" => SimEntityKind::Arrow {
                owner_id: None,
                pickup_stack: ItemStack::new(Identifier::vanilla("arrow"), 1),
                in_ground: false,
                in_ground_ticks: 0,
                base_damage: 2.0,
            },
            "snowball" => SimEntityKind::Snowball { owner_id: None },
            "ender_pearl" => SimEntityKind::EnderPearl {
                owner_id: None,
                owner_uuid: None,
            },
            "falling_block" => SimEntityKind::FallingBlock {
                block_state: crate::world::level::block_state_props::default_state_by_name(
                    "minecraft:sand",
                )
                .unwrap_or(1),
                drop_item: true,
                time: 0,
            },
            "tnt" => SimEntityKind::PrimedTnt {
                fuse: 80,
                block_state: crate::world::level::block_state_props::default_state_by_name(
                    "minecraft:tnt",
                )
                .unwrap_or(0),
                power: 4.0,
                owner_id: None,
            },
            "oak_boat" | "boat" => SimEntityKind::Boat {
                variant: "minecraft:oak_boat",
            },
            "spruce_boat" => SimEntityKind::Boat {
                variant: "minecraft:spruce_boat",
            },
            "birch_boat" => SimEntityKind::Boat {
                variant: "minecraft:birch_boat",
            },
            "minecart" => SimEntityKind::Minecart {
                variant: "minecraft:minecart",
            },
            "block_display" => SimEntityKind::BlockDisplay {
                block_state: crate::world::level::block_state_props::default_state_by_name(
                    "minecraft:stone",
                )
                .unwrap_or(1),
                transform: Transformation::identity(),
            },
            "item_display" => SimEntityKind::ItemDisplay {
                stack: ItemStack::new(Identifier::vanilla("diamond"), 1),
                transform: Transformation::identity(),
            },
            "text_display" => SimEntityKind::TextDisplay {
                text: Box::new(Component::literal("LuxDisplay")),
                line_width: 200,
                background: 1073741824,
                transform: Transformation::identity(),
            },
            other => {
                let sp = lookup_mob_species(other)?;
                let mob = MobState::new(
                    id,
                    Uuid::new_v4(),
                    pos,
                    sp,
                    i64::from(id).wrapping_mul(6_364_136_223_846_793_005),
                );
                return Some(Self::from_mob(mob));
            }
        };
        Some(Self::new(id, pos, Vec3::ZERO, kind))
    }

    pub fn entity_type_name(&self) -> &'static str {
        match &self.kind {
            SimEntityKind::Item { .. } => "minecraft:item",
            SimEntityKind::ExperienceOrb { .. } => "minecraft:experience_orb",
            SimEntityKind::Arrow { .. } => "minecraft:arrow",
            SimEntityKind::Snowball { .. } => "minecraft:snowball",
            SimEntityKind::EnderPearl { .. } => "minecraft:ender_pearl",
            SimEntityKind::FallingBlock { .. } => "minecraft:falling_block",
            SimEntityKind::PrimedTnt { .. } => "minecraft:tnt",
            SimEntityKind::Boat { variant } => variant,
            SimEntityKind::Minecart { variant } => variant,
            SimEntityKind::BlockDisplay { .. } => "minecraft:block_display",
            SimEntityKind::ItemDisplay { .. } => "minecraft:item_display",
            SimEntityKind::TextDisplay { .. } => "minecraft:text_display",
            SimEntityKind::Mob(m) => m.species.full_id(),
        }
    }

    pub fn entity_type_id(&self) -> i32 {
        ENTITY_TYPE.id(self.entity_type_name()).unwrap_or(0)
    }

    pub fn dimensions(&self) -> (f64, f64) {
        match &self.kind {
            SimEntityKind::Item { .. }
            | SimEntityKind::Snowball { .. }
            | SimEntityKind::EnderPearl { .. } => (0.25, 0.25),
            SimEntityKind::ExperienceOrb { .. } | SimEntityKind::Arrow { .. } => (0.5, 0.5),
            SimEntityKind::FallingBlock { .. } | SimEntityKind::PrimedTnt { .. } => (0.98, 0.98),
            SimEntityKind::Boat { .. } => (1.375, 0.5625),
            SimEntityKind::Minecart { .. } => (0.98, 0.7),
            SimEntityKind::Mob(m) => {
                let s = if m.age < 0 { 0.5 } else { 1.0 };
                (m.species.width * s, m.species.height * s)
            }
            SimEntityKind::BlockDisplay { .. }
            | SimEntityKind::ItemDisplay { .. }
            | SimEntityKind::TextDisplay { .. } => (0.0, 0.0),
        }
    }

    pub fn metadata_entries(&self) -> Vec<EntityDataEntry> {
        let mut items = Vec::new();
        self.entity.append_non_default_data(&mut items);
        match &self.kind {
            SimEntityKind::Item { stack, .. } => {
                items.push(EntityDataEntry {
                    index: 8,
                    serializer: ds::ITEM_STACK,
                    value: EntityDataValue::ItemStack(Box::new(stack.clone())),
                });
            }
            SimEntityKind::ExperienceOrb { value, .. } => {
                items.push(EntityDataEntry {
                    index: 8,
                    serializer: ds::INT,
                    value: EntityDataValue::VarInt(*value),
                });
            }
            SimEntityKind::PrimedTnt {
                fuse, block_state, ..
            } => {
                items.push(EntityDataEntry {
                    index: 8,
                    serializer: ds::INT,
                    value: EntityDataValue::VarInt(*fuse),
                });
                items.push(EntityDataEntry {
                    index: 9,
                    serializer: ds::BLOCK_STATE,
                    value: EntityDataValue::VarInt(i32::from(*block_state)),
                });
            }
            SimEntityKind::FallingBlock { .. } => {
                let bp = BlockPos::new(
                    mth::floor(self.entity.pos.x),
                    mth::floor(self.entity.pos.y),
                    mth::floor(self.entity.pos.z),
                );
                items.push(EntityDataEntry {
                    index: 8,
                    serializer: ds::BLOCK_POS,
                    value: EntityDataValue::BlockPos(bp),
                });
            }
            SimEntityKind::Snowball { .. } => {
                items.push(EntityDataEntry {
                    index: 8,
                    serializer: ds::ITEM_STACK,
                    value: EntityDataValue::ItemStack(Box::new(ItemStack::new(
                        Identifier::vanilla("snowball"),
                        1,
                    ))),
                });
            }
            SimEntityKind::EnderPearl { .. } => {
                items.push(EntityDataEntry {
                    index: 8,
                    serializer: ds::ITEM_STACK,
                    value: EntityDataValue::ItemStack(Box::new(ItemStack::new(
                        Identifier::vanilla("ender_pearl"),
                        1,
                    ))),
                });
            }
            SimEntityKind::Arrow { in_ground, .. } => {
                items.push(EntityDataEntry {
                    index: 10,
                    serializer: ds::BOOLEAN,
                    value: EntityDataValue::Boolean(*in_ground),
                });
            }
            SimEntityKind::BlockDisplay {
                block_state,
                transform,
            } => {
                append_display_transform(&mut items, transform);
                items.push(EntityDataEntry {
                    index: 23,
                    serializer: ds::BLOCK_STATE,
                    value: EntityDataValue::VarInt(i32::from(*block_state)),
                });
            }
            SimEntityKind::ItemDisplay { stack, transform } => {
                append_display_transform(&mut items, transform);
                items.push(EntityDataEntry {
                    index: 23,
                    serializer: ds::ITEM_STACK,
                    value: EntityDataValue::ItemStack(Box::new(stack.clone())),
                });
            }
            SimEntityKind::TextDisplay {
                text,
                line_width,
                background,
                transform,
            } => {
                append_display_transform(&mut items, transform);
                items.push(EntityDataEntry {
                    index: 23,
                    serializer: ds::COMPONENT,
                    value: EntityDataValue::Component((**text).clone()),
                });
                items.push(EntityDataEntry {
                    index: 24,
                    serializer: ds::INT,
                    value: EntityDataValue::VarInt(*line_width),
                });
                items.push(EntityDataEntry {
                    index: 25,
                    serializer: ds::INT,
                    value: EntityDataValue::VarInt(*background),
                });
            }
            SimEntityKind::Boat { .. } | SimEntityKind::Minecart { .. } => {}
            SimEntityKind::Mob(m) => {
                return m.sync_entity_data();
            }
        }
        items
    }

    pub fn tick(
        &mut self,
        reader: &mut ChunkBlockReader<'_>,
        players: &[SimHitTarget],
        effects: &mut SimTickEffects,
    ) {
        if self.entity.removed {
            return;
        }
        self.entity.tick_base();
        let (w, h) = self.dimensions();

        match &mut self.kind {
            SimEntityKind::Item {
                stack,
                pickup_delay,
                age,
            } => {
                if *pickup_delay > 0 && *pickup_delay != 32767 {
                    *pickup_delay -= 1;
                }
                *age += 1;
                self.entity.delta_movement.y -= 0.04;
                let moved = self.entity.move_colliding_with_reader(
                    self.entity.delta_movement,
                    w,
                    h,
                    0.0,
                    reader,
                );
                self.entity.delta_movement = Vec3::new(
                    moved.x * if self.entity.on_ground { 0.588 } else { 0.98 },
                    moved.y * 0.98,
                    moved.z * if self.entity.on_ground { 0.588 } else { 0.98 },
                );
                if self.entity.on_ground {
                    self.entity.delta_movement.y = 0.0;
                }
                if *pickup_delay == 0 && !stack.is_empty() {
                    let item_aabb = self
                        .entity
                        .bounding_box_with_size(w, h)
                        .inflate_xyz(1.0, 0.5, 1.0);
                    if let Some(p) = players
                        .iter()
                        .find(|p| p.is_player && p.aabb.intersects(&item_aabb))
                        && let Some(cid) = p.conn_id
                    {
                        effects
                            .pickups_item
                            .push((cid, self.entity.id, stack.clone()));
                        self.entity.removed = true;
                        return;
                    }
                }
                if *age >= 6000 {
                    self.entity.removed = true;
                }
            }
            SimEntityKind::ExperienceOrb { value, age } => {
                *age += 1;
                self.entity.delta_movement.y -= 0.03;
                let moved = self.entity.move_colliding_with_reader(
                    self.entity.delta_movement,
                    w,
                    h,
                    0.0,
                    reader,
                );
                self.entity.delta_movement =
                    Vec3::new(moved.x * 0.98, moved.y * 0.98, moved.z * 0.98);
                if self.entity.on_ground {
                    self.entity.delta_movement.y = 0.0;
                }
                let orb_aabb = self
                    .entity
                    .bounding_box_with_size(w, h)
                    .inflate_xyz(1.2, 0.8, 1.2);
                if let Some(p) = players
                    .iter()
                    .find(|p| p.is_player && p.aabb.intersects(&orb_aabb))
                    && let Some(cid) = p.conn_id
                {
                    effects.pickups_xp.push((cid, self.entity.id, *value));
                    self.entity.removed = true;
                    return;
                }
                if *age >= 6000 {
                    self.entity.removed = true;
                }
            }
            SimEntityKind::Arrow {
                owner_id,
                pickup_stack,
                in_ground,
                in_ground_ticks,
                base_damage,
            } => {
                if *in_ground {
                    *in_ground_ticks += 1;
                    let bp = BlockPos::new(
                        mth::floor(self.entity.pos.x),
                        mth::floor(self.entity.pos.y - 0.05),
                        mth::floor(self.entity.pos.z),
                    );
                    if is_air(reader.get_block_state_at(bp)) {
                        *in_ground = false;
                        self.entity.delta_movement = Vec3::new(0.0, -0.05, 0.0);
                    } else if *in_ground_ticks > 2 && !pickup_stack.is_empty() {
                        let pick_box = self.entity.bounding_box_with_size(w, h).inflate(1.0);
                        if let Some(p) = players
                            .iter()
                            .find(|p| p.is_player && p.aabb.intersects(&pick_box))
                            && let Some(cid) = p.conn_id
                        {
                            effects
                                .pickups_item
                                .push((cid, self.entity.id, pickup_stack.clone()));
                            self.entity.removed = true;
                        }
                    }
                    if *in_ground_ticks >= 1200 {
                        self.entity.removed = true;
                    }
                    return;
                }

                let from = self.entity.pos;
                let to = Vec3::new(
                    from.x + self.entity.delta_movement.x,
                    from.y + self.entity.delta_movement.y,
                    from.z + self.entity.delta_movement.z,
                );
                let hit_block = raycast_boxes(
                    |bp| collision_boxes(reader.get_block_state_at(bp)),
                    from,
                    to,
                );
                let seg_end = hit_block.as_ref().map_or(to, |(_, _, hp, _)| *hp);
                let seg_delta =
                    Vec3::new(seg_end.x - from.x, seg_end.y - from.y, seg_end.z - from.z);
                // Entity ray check clipped at block hit so arrows cannot hit targets behind walls.
                let mut swept = AABB::new(from.x, from.y, from.z, from.x, from.y, from.z)
                    .expand_towards_vec(&seg_delta)
                    .inflate(0.35);
                if let Some(hit_p) = players.iter().find(|p| {
                    p.entity_id != self.entity.id
                        && Some(p.entity_id) != *owner_id
                        && swept.intersects(&p.aabb)
                }) {
                    let _ = &mut swept;
                    let speed = (self.entity.delta_movement.x * self.entity.delta_movement.x
                        + self.entity.delta_movement.y * self.entity.delta_movement.y
                        + self.entity.delta_movement.z * self.entity.delta_movement.z)
                        .sqrt();
                    let dmg = ((speed * *base_damage) as f32).max(1.0);
                    effects.projectile_hits.push(ProjectileHit {
                        conn_id: hit_p.conn_id,
                        entity_id: hit_p.entity_id,
                        velocity: self.entity.delta_movement,
                        damage: dmg,
                        owner_id: *owner_id,
                        direct_id: Some(self.entity.id),
                    });
                    self.entity.removed = true;
                    return;
                }
                if let Some((_, _, hp, _)) = hit_block {
                    self.entity.pos = hp;
                    self.entity.delta_movement = Vec3::ZERO;
                    *in_ground = true;
                } else {
                    self.entity.pos = to;
                    self.entity.delta_movement = Vec3::new(
                        self.entity.delta_movement.x * 0.99,
                        self.entity.delta_movement.y * 0.99 - 0.05,
                        self.entity.delta_movement.z * 0.99,
                    );
                }
            }
            SimEntityKind::Snowball { owner_id } => {
                let from = self.entity.pos;
                let to = Vec3::new(
                    from.x + self.entity.delta_movement.x,
                    from.y + self.entity.delta_movement.y,
                    from.z + self.entity.delta_movement.z,
                );
                let hit_block = raycast_boxes(
                    |bp| collision_boxes(reader.get_block_state_at(bp)),
                    from,
                    to,
                );
                let seg_end = hit_block.as_ref().map_or(to, |(_, _, hp, _)| *hp);
                let seg_delta =
                    Vec3::new(seg_end.x - from.x, seg_end.y - from.y, seg_end.z - from.z);
                let swept = AABB::new(from.x, from.y, from.z, from.x, from.y, from.z)
                    .expand_towards_vec(&seg_delta)
                    .inflate(0.25);
                if let Some(hit_p) = players.iter().find(|p| {
                    p.entity_id != self.entity.id
                        && Some(p.entity_id) != *owner_id
                        && swept.intersects(&p.aabb)
                }) {
                    effects.projectile_hits.push(ProjectileHit {
                        conn_id: hit_p.conn_id,
                        entity_id: hit_p.entity_id,
                        velocity: self.entity.delta_movement,
                        damage: 0.0,
                        owner_id: *owner_id,
                        direct_id: Some(self.entity.id),
                    });
                    self.entity.removed = true;
                    return;
                }
                if hit_block.is_some() {
                    self.entity.removed = true;
                } else {
                    self.entity.pos = to;
                    self.entity.delta_movement = Vec3::new(
                        self.entity.delta_movement.x * 0.99,
                        self.entity.delta_movement.y * 0.99 - 0.03,
                        self.entity.delta_movement.z * 0.99,
                    );
                }
            }
            SimEntityKind::EnderPearl {
                owner_id,
                owner_uuid,
            } => {
                let from = self.entity.pos;
                let to = Vec3::new(
                    from.x + self.entity.delta_movement.x,
                    from.y + self.entity.delta_movement.y,
                    from.z + self.entity.delta_movement.z,
                );
                let hit_block = raycast_boxes(
                    |bp| collision_boxes(reader.get_block_state_at(bp)),
                    from,
                    to,
                );
                let seg_end = hit_block.as_ref().map_or(to, |(_, _, hp, _)| *hp);
                let seg_delta =
                    Vec3::new(seg_end.x - from.x, seg_end.y - from.y, seg_end.z - from.z);
                let swept = AABB::new(from.x, from.y, from.z, from.x, from.y, from.z)
                    .expand_towards_vec(&seg_delta)
                    .inflate(0.25);
                let hit_entity = players.iter().find(|p| {
                    p.entity_id != self.entity.id
                        && Some(p.entity_id) != *owner_id
                        && swept.intersects(&p.aabb)
                });
                if hit_entity.is_some() || hit_block.is_some() {
                    let land_pos = seg_end;
                    if let Some(uuid) = *owner_uuid {
                        effects.pearl_teleports.push((uuid, *owner_id, land_pos));
                    }
                    self.entity.removed = true;
                } else {
                    self.entity.pos = to;
                    self.entity.delta_movement = Vec3::new(
                        self.entity.delta_movement.x * 0.99,
                        self.entity.delta_movement.y * 0.99 - 0.03,
                        self.entity.delta_movement.z * 0.99,
                    );
                }
            }
            SimEntityKind::FallingBlock {
                block_state,
                drop_item,
                time,
            } => {
                *time += 1;
                self.entity.delta_movement.y -= 0.04;
                let moved = self.entity.move_colliding_with_reader(
                    self.entity.delta_movement,
                    w,
                    h,
                    0.0,
                    reader,
                );
                self.entity.delta_movement =
                    Vec3::new(moved.x * 0.98, moved.y * 0.98, moved.z * 0.98);
                if self.entity.on_ground {
                    let bp = BlockPos::new(
                        mth::floor(self.entity.pos.x),
                        mth::floor(self.entity.pos.y + 0.05),
                        mth::floor(self.entity.pos.z),
                    );
                    if is_air(reader.get_block_state_at(bp)) {
                        effects.place_blocks.push((bp, *block_state));
                    } else if *drop_item {
                        let name = crate::world::level::block_state_props::block_name(*block_state);
                        if let Ok(id) = Identifier::parse(name) {
                            effects
                                .drop_items
                                .push((self.entity.pos, ItemStack::new(id, 1)));
                        }
                    }
                    self.entity.removed = true;
                }
            }
            SimEntityKind::PrimedTnt {
                fuse,
                power,
                owner_id,
                ..
            } => {
                self.entity.delta_movement.y -= 0.04;
                let moved = self.entity.move_colliding_with_reader(
                    self.entity.delta_movement,
                    w,
                    h,
                    0.0,
                    reader,
                );
                self.entity.delta_movement = Vec3::new(
                    moved.x * if self.entity.on_ground { 0.7 } else { 0.98 },
                    if self.entity.on_ground {
                        0.0
                    } else {
                        moved.y * 0.98
                    },
                    moved.z * if self.entity.on_ground { 0.7 } else { 0.98 },
                );
                *fuse -= 1;
                if *fuse <= 0 {
                    effects.explosions.push((
                        *owner_id,
                        Vec3::new(
                            self.entity.pos.x,
                            self.entity.pos.y + 0.06125,
                            self.entity.pos.z,
                        ),
                        *power,
                    ));
                    self.entity.removed = true;
                }
            }
            SimEntityKind::Boat { .. } => {
                let bp = BlockPos::new(
                    mth::floor(self.entity.pos.x),
                    mth::floor(self.entity.pos.y + 0.2),
                    mth::floor(self.entity.pos.z),
                );
                let in_water = is_water_state(reader.get_block_state_at(bp));
                if in_water {
                    self.entity.delta_movement.y += 0.04;
                } else {
                    self.entity.delta_movement.y -= 0.04;
                }
                let moved = self.entity.move_colliding_with_reader(
                    self.entity.delta_movement,
                    w,
                    h,
                    0.5,
                    reader,
                );
                self.entity.delta_movement =
                    Vec3::new(moved.x * 0.9, moved.y * 0.95, moved.z * 0.9);
            }
            SimEntityKind::Minecart { .. } => {
                self.entity.delta_movement.y -= 0.04;
                let moved = self.entity.move_colliding_with_reader(
                    self.entity.delta_movement,
                    w,
                    h,
                    0.5,
                    reader,
                );
                self.entity.delta_movement =
                    Vec3::new(moved.x * 0.9, moved.y * 0.95, moved.z * 0.9);
            }
            SimEntityKind::Mob(_) => {}
            SimEntityKind::BlockDisplay { .. }
            | SimEntityKind::ItemDisplay { .. }
            | SimEntityKind::TextDisplay { .. } => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tick_mob(
        &mut self,
        chunks: &ShardedChunkStore,
        poi: &mut PoiManager,
        day_time: i64,
        candidates: &[AiTargetCandidate],
        breed_mates: &[AiBreedCandidate],
        effects: &mut SimTickEffects,
        next_id: &mut impl FnMut() -> i32,
    ) {
        let mut reader = ChunkBlockReader::new(chunks);
        self.tick_mob_with_reader(
            &mut reader,
            poi,
            day_time,
            candidates,
            breed_mates,
            effects,
            next_id,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tick_mob_with_reader(
        &mut self,
        reader: &mut ChunkBlockReader<'_>,
        poi: &mut PoiManager,
        day_time: i64,
        candidates: &[AiTargetCandidate],
        breed_mates: &[AiBreedCandidate],
        effects: &mut SimTickEffects,
        next_id: &mut impl FnMut() -> i32,
    ) {
        let SimEntityKind::Mob(m) = &mut self.kind else {
            return;
        };
        m.living.entity.pos = self.entity.pos;
        let out = m.tick_with_reader(reader, poi, day_time, candidates, breed_mates);
        self.entity.pos = m.living.entity.pos;
        self.entity.delta_movement = m.living.entity.delta_movement;
        self.entity.y_rot = m.living.entity.y_rot;
        self.entity.x_rot = m.living.entity.x_rot;
        self.entity.on_ground = m.living.entity.on_ground;
        self.entity.shared_flags = m.living.entity.shared_flags;
        if m.living.dead {
            self.entity.removed = true;
        }
        if let Some((kind, amt)) = out.self_damage {
            effects.self_damages.push((self.entity.id, kind, amt));
        }
        if out.creeper_explode {
            effects
                .explosions
                .push((Some(self.entity.id), self.entity.pos, 3.0));
            self.entity.removed = true;
        }
        if let Some((tid, conn_id, dmg, kb)) = out.melee_hit {
            effects
                .mob_melee_hits
                .push((tid, conn_id, dmg, kb, self.entity.id));
        }
        if let Some((origin, vel, dmg)) = out.shoot_arrow {
            effects
                .mob_shoot_arrows
                .push((self.entity.id, origin, vel, dmg));
        }
        if let Some(pid) = out.consume_love_partner {
            effects.consume_love.push(pid);
        }
        if let Some((sp_id, bpos)) = out.spawn_baby_species
            && let Some(sp) = lookup_mob_species(sp_id)
        {
            let bid = next_id();
            let mut baby = MobState::new(
                bid,
                Uuid::new_v4(),
                bpos,
                sp,
                i64::from(bid).wrapping_mul(31),
            );
            baby.age = -24000;
            effects.spawn_mobs.push(baby);
        }
    }

    pub fn chunk_pos(&self) -> ChunkPos {
        self.entity.chunk_pos()
    }

    /// Publishes an updated snapshot to `dir` ONLY when pose or metadata actually changed,
    /// skipping String/Vec allocations and directory write locks for stationary entities.
    pub fn publish_snapshot(&mut self, dir: &ShardedEntityDirectory) {
        let (y_head_rot, health, mob_sig) = match &self.kind {
            SimEntityKind::Mob(m) => (
                m.living.y_head_rot,
                m.living.health,
                Some(m.sync_data_signature()),
            ),
            _ => (self.entity.y_rot, 1.0, None),
        };
        let mut fresh_data: Option<Vec<EntityDataEntry>> = None;
        if let Some(prev) = &self.cached_snapshot
            && prev.dim_id == self.dim_id
            && prev.pos == self.entity.pos
            && prev.delta_movement == self.entity.delta_movement
            && prev.y_rot == self.entity.y_rot
            && prev.x_rot == self.entity.x_rot
            && prev.y_head_rot == y_head_rot
            && prev.on_ground == self.entity.on_ground
            && prev.shared_flags == self.entity.shared_flags
            && prev.pose == self.entity.pose
            && (prev.health - health).abs() <= 1.0e-5
            && prev.custom_name == self.entity.custom_name
            && prev.tags == self.entity.tags
        {
            if let Some(sig) = mob_sig {
                if sig == self.last_pub_sig {
                    return;
                }
            } else {
                let md = self.metadata_entries();
                if *self.cached_sim_data == *md {
                    return;
                }
                fresh_data = Some(md);
            }
        }
        let next_entries = fresh_data.unwrap_or_else(|| self.metadata_entries());
        if *self.cached_sim_data != *next_entries {
            self.cached_sim_data = Arc::from(next_entries);
            self.sim_data_version = self.sim_data_version.wrapping_add(1);
        }
        let arc = Arc::new(self.to_snapshot());
        dir.upsert_arc(Arc::clone(&arc));
        self.cached_snapshot = Some(arc);
        if let Some(sig) = mob_sig {
            self.last_pub_sig = sig;
        }
    }

    pub fn to_snapshot(&self) -> EntitySnapshot {
        let (y_head_rot, health) = match &self.kind {
            SimEntityKind::Mob(m) => (m.living.y_head_rot, m.living.health),
            _ => (self.entity.y_rot, 1.0),
        };
        EntitySnapshot {
            entity_id: self.entity.id,
            uuid: self.entity.uuid,
            name: std::borrow::Cow::Borrowed(self.entity_type_name()),
            is_player: false,
            entity_type_id: self.entity_type_id(),
            extra_data: 0,
            dim_id: self.dim_id,
            pos: self.entity.pos,
            delta_movement: self.entity.delta_movement,
            y_rot: self.entity.y_rot,
            x_rot: self.entity.x_rot,
            y_head_rot,
            on_ground: self.entity.on_ground,
            shared_flags: self.entity.shared_flags,
            pose: self.entity.pose,
            skin_parts: 0,
            main_hand: HumanoidArm::Right,
            game_mode: GameType::Survival,
            health,
            experience_level: 0,
            tags: self.entity.tags.clone(),
            custom_name: self.entity.custom_name.clone(),
            sim_data: Arc::clone(&self.cached_sim_data),
            sim_data_version: self.sim_data_version,
            chunk: self.entity.chunk_pos(),
            conn_id: 0,
            conn: None,
            pairing_packets: std::sync::OnceLock::new(),
        }
    }
}

fn append_display_transform(items: &mut Vec<EntityDataEntry>, t: &Transformation) {
    items.push(EntityDataEntry {
        index: 11,
        serializer: ds::VECTOR3,
        value: EntityDataValue::Vec3(t.translation),
    });
    items.push(EntityDataEntry {
        index: 12,
        serializer: ds::VECTOR3,
        value: EntityDataValue::Vec3(t.scale),
    });
    items.push(EntityDataEntry {
        index: 13,
        serializer: ds::QUATERNION,
        value: EntityDataValue::Quaternion(t.left_rotation),
    });
    items.push(EntityDataEntry {
        index: 14,
        serializer: ds::QUATERNION,
        value: EntityDataValue::Quaternion(t.right_rotation),
    });
}
