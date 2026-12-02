//! port: net.minecraft.world.entity.Mob @26.3
//!
//! Unified multi-core mob simulation (`MobState`, `MobSpecies`, `MobCategory`) covering vanilla
//! monsters (`zombie`, `skeleton`, `creeper`, `spider`, `enderman`, `slime`, `witch`, `pillager`,
//! `vindicator`, `blaze`, `drowned`, `husk`, `stray`, `zombified_piglin`, `piglin`, `warden`),
//! animals & passive mobs (`pig`, `cow`, `sheep`, `chicken`, `wolf`, `cat`, `horse`, `villager`,
//! `iron_golem`, `snow_golem`, `bee`, `fox`, `rabbit`, `axolotl`, `squid`), goals, brain/POI,
//! breeding, taming, shearing, daylight undead burning, and deterministic per-mob RNG.

use lux_core::{AABB, BlockPos, GameType, Identifier, ItemStack, Vec3};
use lux_data::entity_data::living_entity as ld;
use lux_jcompat::mth;
use lux_jcompat::random::{LegacyRandomSource, RandomSource};
use lux_protocol::packets::play::{EntityDataEntry, EntityDataValue};
use uuid::Uuid;

use crate::runtime::chunk_store::{ChunkBlockReader, ShardedChunkStore};
use crate::world::entity::ai::brain::BrainState;
use crate::world::entity::ai::goal::{GoalFlags, GoalKind, GoalSelector};
use crate::world::entity::ai::navigation::{LookControl, MoveControl, PathNavigation};
use crate::world::entity::ai::{AiBreedCandidate, AiTargetCandidate, AiTickOutcome};
use crate::world::entity::entity::{Entity, flags as eflags};
use crate::world::entity::living_entity::LivingEntity;
use crate::world::item::trading::{MerchantOffer, profession_offers};
use crate::world::level::block_state_props::{collision_boxes, is_water_state};
use crate::world::level::poi::{PoiManager, PoiType};
use crate::world::phys::voxel_shape::raycast_boxes;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MobCategory {
    Monster,
    Creature,
    Ambient,
    WaterCreature,
}

impl MobCategory {
    pub fn max_per_region_chunk_cap(self) -> usize {
        match self {
            Self::Monster => 70,
            Self::Creature => 10,
            Self::Ambient => 15,
            Self::WaterCreature => 5,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct MobSpecies {
    pub id: &'static str,
    pub category: MobCategory,
    pub max_health: f32,
    pub movement_speed: f64,
    pub attack_damage: f32,
    pub follow_range: f64,
    pub width: f64,
    pub height: f64,
    pub xp_reward: i32,
    pub burns_in_daylight: bool,
    pub can_swim: bool,
    pub avoid_water: bool,
    pub is_ageable: bool,
    pub breeding_items: &'static [&'static str],
    pub tame_items: &'static [&'static str],
}

impl MobSpecies {
    pub const fn full_id(&self) -> &'static str {
        match self.id.as_bytes() {
            b"zombie" => "minecraft:zombie",
            b"husk" => "minecraft:husk",
            b"drowned" => "minecraft:drowned",
            b"skeleton" => "minecraft:skeleton",
            b"stray" => "minecraft:stray",
            b"creeper" => "minecraft:creeper",
            b"spider" => "minecraft:spider",
            b"cave_spider" => "minecraft:cave_spider",
            b"enderman" => "minecraft:enderman",
            b"slime" => "minecraft:slime",
            b"witch" => "minecraft:witch",
            b"pillager" => "minecraft:pillager",
            b"vindicator" => "minecraft:vindicator",
            b"blaze" => "minecraft:blaze",
            b"zombified_piglin" => "minecraft:zombified_piglin",
            b"piglin" => "minecraft:piglin",
            b"warden" => "minecraft:warden",
            b"pig" => "minecraft:pig",
            b"cow" => "minecraft:cow",
            b"sheep" => "minecraft:sheep",
            b"chicken" => "minecraft:chicken",
            b"wolf" => "minecraft:wolf",
            b"cat" => "minecraft:cat",
            b"horse" => "minecraft:horse",
            b"rabbit" => "minecraft:rabbit",
            b"bee" => "minecraft:bee",
            b"iron_golem" => "minecraft:iron_golem",
            b"snow_golem" => "minecraft:snow_golem",
            b"villager" => "minecraft:villager",
            b"squid" => "minecraft:squid",
            b"bat" => "minecraft:bat",
            _ => "minecraft:pig",
        }
    }
}

pub fn lookup_mob_species(bare: &str) -> Option<&'static MobSpecies> {
    ALL_MOB_SPECIES.iter().find(|s| s.id == bare)
}

pub static ALL_MOB_SPECIES: &[MobSpecies] = &[
    MobSpecies {
        id: "zombie",
        category: MobCategory::Monster,
        max_health: 20.0,
        movement_speed: 0.23,
        attack_damage: 3.0,
        follow_range: 35.0,
        width: 0.6,
        height: 1.95,
        xp_reward: 5,
        burns_in_daylight: true,
        can_swim: true,
        avoid_water: false,
        is_ageable: false,
        breeding_items: &[],
        tame_items: &[],
    },
    MobSpecies {
        id: "husk",
        category: MobCategory::Monster,
        max_health: 20.0,
        movement_speed: 0.23,
        attack_damage: 3.0,
        follow_range: 35.0,
        width: 0.6,
        height: 1.95,
        xp_reward: 5,
        burns_in_daylight: false,
        can_swim: true,
        avoid_water: false,
        is_ageable: false,
        breeding_items: &[],
        tame_items: &[],
    },
    MobSpecies {
        id: "drowned",
        category: MobCategory::Monster,
        max_health: 20.0,
        movement_speed: 0.23,
        attack_damage: 3.0,
        follow_range: 35.0,
        width: 0.6,
        height: 1.95,
        xp_reward: 5,
        burns_in_daylight: true,
        can_swim: true,
        avoid_water: false,
        is_ageable: false,
        breeding_items: &[],
        tame_items: &[],
    },
    MobSpecies {
        id: "skeleton",
        category: MobCategory::Monster,
        max_health: 20.0,
        movement_speed: 0.25,
        attack_damage: 2.0,
        follow_range: 16.0,
        width: 0.6,
        height: 1.99,
        xp_reward: 5,
        burns_in_daylight: true,
        can_swim: true,
        avoid_water: true,
        is_ageable: false,
        breeding_items: &[],
        tame_items: &[],
    },
    MobSpecies {
        id: "stray",
        category: MobCategory::Monster,
        max_health: 20.0,
        movement_speed: 0.25,
        attack_damage: 2.0,
        follow_range: 16.0,
        width: 0.6,
        height: 1.99,
        xp_reward: 5,
        burns_in_daylight: true,
        can_swim: true,
        avoid_water: true,
        is_ageable: false,
        breeding_items: &[],
        tame_items: &[],
    },
    MobSpecies {
        id: "creeper",
        category: MobCategory::Monster,
        max_health: 20.0,
        movement_speed: 0.25,
        attack_damage: 0.0,
        follow_range: 16.0,
        width: 0.6,
        height: 1.7,
        xp_reward: 5,
        burns_in_daylight: false,
        can_swim: true,
        avoid_water: true,
        is_ageable: false,
        breeding_items: &[],
        tame_items: &[],
    },
    MobSpecies {
        id: "spider",
        category: MobCategory::Monster,
        max_health: 16.0,
        movement_speed: 0.30,
        attack_damage: 2.0,
        follow_range: 16.0,
        width: 1.4,
        height: 0.9,
        xp_reward: 5,
        burns_in_daylight: false,
        can_swim: true,
        avoid_water: true,
        is_ageable: false,
        breeding_items: &[],
        tame_items: &[],
    },
    MobSpecies {
        id: "cave_spider",
        category: MobCategory::Monster,
        max_health: 12.0,
        movement_speed: 0.30,
        attack_damage: 2.0,
        follow_range: 16.0,
        width: 0.7,
        height: 0.5,
        xp_reward: 5,
        burns_in_daylight: false,
        can_swim: true,
        avoid_water: true,
        is_ageable: false,
        breeding_items: &[],
        tame_items: &[],
    },
    MobSpecies {
        id: "enderman",
        category: MobCategory::Monster,
        max_health: 40.0,
        movement_speed: 0.30,
        attack_damage: 7.0,
        follow_range: 64.0,
        width: 0.6,
        height: 2.9,
        xp_reward: 5,
        burns_in_daylight: false,
        can_swim: false,
        avoid_water: true,
        is_ageable: false,
        breeding_items: &[],
        tame_items: &[],
    },
    MobSpecies {
        id: "slime",
        category: MobCategory::Monster,
        max_health: 16.0,
        movement_speed: 0.25,
        attack_damage: 4.0,
        follow_range: 16.0,
        width: 2.04,
        height: 2.04,
        xp_reward: 4,
        burns_in_daylight: false,
        can_swim: true,
        avoid_water: false,
        is_ageable: false,
        breeding_items: &[],
        tame_items: &[],
    },
    MobSpecies {
        id: "witch",
        category: MobCategory::Monster,
        max_health: 26.0,
        movement_speed: 0.25,
        attack_damage: 2.0,
        follow_range: 16.0,
        width: 0.6,
        height: 1.95,
        xp_reward: 5,
        burns_in_daylight: false,
        can_swim: true,
        avoid_water: true,
        is_ageable: false,
        breeding_items: &[],
        tame_items: &[],
    },
    MobSpecies {
        id: "pillager",
        category: MobCategory::Monster,
        max_health: 24.0,
        movement_speed: 0.35,
        attack_damage: 5.0,
        follow_range: 32.0,
        width: 0.6,
        height: 1.95,
        xp_reward: 5,
        burns_in_daylight: false,
        can_swim: true,
        avoid_water: true,
        is_ageable: false,
        breeding_items: &[],
        tame_items: &[],
    },
    MobSpecies {
        id: "vindicator",
        category: MobCategory::Monster,
        max_health: 24.0,
        movement_speed: 0.35,
        attack_damage: 5.0,
        follow_range: 16.0,
        width: 0.6,
        height: 1.95,
        xp_reward: 5,
        burns_in_daylight: false,
        can_swim: true,
        avoid_water: true,
        is_ageable: false,
        breeding_items: &[],
        tame_items: &[],
    },
    MobSpecies {
        id: "blaze",
        category: MobCategory::Monster,
        max_health: 20.0,
        movement_speed: 0.23,
        attack_damage: 6.0,
        follow_range: 48.0,
        width: 0.6,
        height: 1.8,
        xp_reward: 10,
        burns_in_daylight: false,
        can_swim: false,
        avoid_water: true,
        is_ageable: false,
        breeding_items: &[],
        tame_items: &[],
    },
    MobSpecies {
        id: "zombified_piglin",
        category: MobCategory::Monster,
        max_health: 20.0,
        movement_speed: 0.23,
        attack_damage: 5.0,
        follow_range: 35.0,
        width: 0.6,
        height: 1.95,
        xp_reward: 5,
        burns_in_daylight: false,
        can_swim: true,
        avoid_water: false,
        is_ageable: false,
        breeding_items: &[],
        tame_items: &[],
    },
    MobSpecies {
        id: "piglin",
        category: MobCategory::Monster,
        max_health: 16.0,
        movement_speed: 0.35,
        attack_damage: 5.0,
        follow_range: 16.0,
        width: 0.6,
        height: 1.95,
        xp_reward: 5,
        burns_in_daylight: false,
        can_swim: true,
        avoid_water: true,
        is_ageable: false,
        breeding_items: &[],
        tame_items: &[],
    },
    MobSpecies {
        id: "warden",
        category: MobCategory::Monster,
        max_health: 500.0,
        movement_speed: 0.30,
        attack_damage: 30.0,
        follow_range: 24.0,
        width: 0.9,
        height: 2.9,
        xp_reward: 5,
        burns_in_daylight: false,
        can_swim: true,
        avoid_water: false,
        is_ageable: false,
        breeding_items: &[],
        tame_items: &[],
    },
    MobSpecies {
        id: "pig",
        category: MobCategory::Creature,
        max_health: 10.0,
        movement_speed: 0.25,
        attack_damage: 0.0,
        follow_range: 16.0,
        width: 0.9,
        height: 0.9,
        xp_reward: 2,
        burns_in_daylight: false,
        can_swim: true,
        avoid_water: true,
        is_ageable: true,
        breeding_items: &["carrot", "potato", "beetroot"],
        tame_items: &[],
    },
    MobSpecies {
        id: "cow",
        category: MobCategory::Creature,
        max_health: 10.0,
        movement_speed: 0.20,
        attack_damage: 0.0,
        follow_range: 16.0,
        width: 0.9,
        height: 1.4,
        xp_reward: 2,
        burns_in_daylight: false,
        can_swim: true,
        avoid_water: true,
        is_ageable: true,
        breeding_items: &["wheat"],
        tame_items: &[],
    },
    MobSpecies {
        id: "sheep",
        category: MobCategory::Creature,
        max_health: 8.0,
        movement_speed: 0.23,
        attack_damage: 0.0,
        follow_range: 16.0,
        width: 0.9,
        height: 1.3,
        xp_reward: 2,
        burns_in_daylight: false,
        can_swim: true,
        avoid_water: true,
        is_ageable: true,
        breeding_items: &["wheat"],
        tame_items: &[],
    },
    MobSpecies {
        id: "chicken",
        category: MobCategory::Creature,
        max_health: 4.0,
        movement_speed: 0.25,
        attack_damage: 0.0,
        follow_range: 16.0,
        width: 0.4,
        height: 0.7,
        xp_reward: 2,
        burns_in_daylight: false,
        can_swim: true,
        avoid_water: true,
        is_ageable: true,
        breeding_items: &[
            "wheat_seeds",
            "melon_seeds",
            "pumpkin_seeds",
            "beetroot_seeds",
        ],
        tame_items: &[],
    },
    MobSpecies {
        id: "wolf",
        category: MobCategory::Creature,
        max_health: 8.0,
        movement_speed: 0.30,
        attack_damage: 4.0,
        follow_range: 16.0,
        width: 0.6,
        height: 0.85,
        xp_reward: 2,
        burns_in_daylight: false,
        can_swim: true,
        avoid_water: true,
        is_ageable: true,
        breeding_items: &[
            "beef",
            "cooked_beef",
            "porkchop",
            "cooked_porkchop",
            "mutton",
            "cooked_mutton",
            "rotten_flesh",
        ],
        tame_items: &["bone"],
    },
    MobSpecies {
        id: "cat",
        category: MobCategory::Creature,
        max_health: 10.0,
        movement_speed: 0.30,
        attack_damage: 3.0,
        follow_range: 16.0,
        width: 0.6,
        height: 0.7,
        xp_reward: 2,
        burns_in_daylight: false,
        can_swim: true,
        avoid_water: true,
        is_ageable: true,
        breeding_items: &["cod", "salmon"],
        tame_items: &["cod", "salmon"],
    },
    MobSpecies {
        id: "horse",
        category: MobCategory::Creature,
        max_health: 22.0,
        movement_speed: 0.225,
        attack_damage: 0.0,
        follow_range: 16.0,
        width: 1.396,
        height: 1.6,
        xp_reward: 2,
        burns_in_daylight: false,
        can_swim: true,
        avoid_water: true,
        is_ageable: true,
        breeding_items: &["golden_apple", "golden_carrot"],
        tame_items: &["sugar", "wheat", "apple", "golden_carrot"],
    },
    MobSpecies {
        id: "rabbit",
        category: MobCategory::Creature,
        max_health: 3.0,
        movement_speed: 0.30,
        attack_damage: 0.0,
        follow_range: 16.0,
        width: 0.4,
        height: 0.5,
        xp_reward: 2,
        burns_in_daylight: false,
        can_swim: true,
        avoid_water: true,
        is_ageable: true,
        breeding_items: &["carrot", "golden_carrot", "dandelion"],
        tame_items: &[],
    },
    MobSpecies {
        id: "bee",
        category: MobCategory::Creature,
        max_health: 10.0,
        movement_speed: 0.30,
        attack_damage: 2.0,
        follow_range: 48.0,
        width: 0.7,
        height: 0.6,
        xp_reward: 2,
        burns_in_daylight: false,
        can_swim: false,
        avoid_water: true,
        is_ageable: true,
        breeding_items: &["dandelion", "poppy", "oxeye_daisy"],
        tame_items: &[],
    },
    MobSpecies {
        id: "iron_golem",
        category: MobCategory::Creature,
        max_health: 100.0,
        movement_speed: 0.25,
        attack_damage: 15.0,
        follow_range: 16.0,
        width: 1.4,
        height: 2.7,
        xp_reward: 0,
        burns_in_daylight: false,
        can_swim: false,
        avoid_water: false,
        is_ageable: false,
        breeding_items: &[],
        tame_items: &[],
    },
    MobSpecies {
        id: "snow_golem",
        category: MobCategory::Creature,
        max_health: 4.0,
        movement_speed: 0.20,
        attack_damage: 0.0,
        follow_range: 16.0,
        width: 0.7,
        height: 1.9,
        xp_reward: 0,
        burns_in_daylight: false,
        can_swim: false,
        avoid_water: true,
        is_ageable: false,
        breeding_items: &[],
        tame_items: &[],
    },
    MobSpecies {
        id: "villager",
        category: MobCategory::Creature,
        max_health: 20.0,
        movement_speed: 0.50,
        attack_damage: 0.0,
        follow_range: 48.0,
        width: 0.6,
        height: 1.95,
        xp_reward: 0,
        burns_in_daylight: false,
        can_swim: true,
        avoid_water: true,
        is_ageable: true,
        breeding_items: &["bread", "carrot", "potato", "beetroot"],
        tame_items: &[],
    },
    MobSpecies {
        id: "squid",
        category: MobCategory::WaterCreature,
        max_health: 10.0,
        movement_speed: 0.20,
        attack_damage: 0.0,
        follow_range: 16.0,
        width: 0.8,
        height: 0.8,
        xp_reward: 2,
        burns_in_daylight: false,
        can_swim: true,
        avoid_water: false,
        is_ageable: false,
        breeding_items: &[],
        tame_items: &[],
    },
    MobSpecies {
        id: "bat",
        category: MobCategory::Ambient,
        max_health: 6.0,
        movement_speed: 0.20,
        attack_damage: 0.0,
        follow_range: 16.0,
        width: 0.5,
        height: 0.9,
        xp_reward: 0,
        burns_in_daylight: false,
        can_swim: false,
        avoid_water: true,
        is_ageable: false,
        breeding_items: &[],
        tame_items: &[],
    },
];

#[derive(Debug, Clone)]
pub struct MobState {
    pub living: LivingEntity,
    pub species: &'static MobSpecies,
    pub ai_enabled: bool,
    pub persistent: bool,
    pub age: i32,
    pub in_love: i32,
    pub tamed_owner: Option<Uuid>,
    pub sitting: bool,
    pub sheared: bool,
    pub wool_color: u8,
    pub swell: i32,
    pub swell_dir: i32,
    pub slime_size: i32,
    pub angry_ticks: i32,
    pub target_entity_id: Option<i32>,
    pub hurt_by_entity_id: Option<i32>,
    pub hurt_by_ticks: i32,
    pub attack_cooldown: i32,
    pub goals: GoalSelector,
    pub brain: BrainState,
    pub nav: PathNavigation,
    pub move_ctrl: MoveControl,
    pub look_ctrl: LookControl,
    pub rng: LegacyRandomSource,
    // Villager-specific fields (unified with M8 trading)
    pub villager_profession: String,
    pub villager_level: i32,
    pub villager_xp: i32,
    pub villager_offers: Vec<MerchantOffer>,
    pub ticks_lived: i64,
    pub remaining_fire_ticks: i32,
    pub no_gravity: bool,
}

impl MobState {
    pub fn new(id: i32, uuid: Uuid, pos: Vec3, species: &'static MobSpecies, seed: i64) -> Self {
        let mut living = LivingEntity::new_mob(id, uuid, pos);
        living.max_health = species.max_health;
        living.health = species.max_health;
        living.movement_speed = species.movement_speed;

        let mut goals = GoalSelector::default();
        let brain = if species.id == "villager" {
            goals.add_goal(0, GoalKind::Float);
            goals.add_goal(1, GoalKind::Panic { speed: 120 });
            goals.add_goal(5, GoalKind::LookAtPlayer { range: 8 });
            goals.add_goal(6, GoalKind::WaterAvoidingRandomStroll { speed: 60 });
            BrainState::villager()
        } else if species.category == MobCategory::Monster {
            goals.add_goal(0, GoalKind::Float);
            match species.id {
                "creeper" => {
                    goals.add_goal(2, GoalKind::CreeperSwell);
                    goals.add_goal(4, GoalKind::MeleeAttack { speed: 100 });
                }
                "skeleton" | "stray" | "pillager" => {
                    goals.add_goal(
                        3,
                        GoalKind::RangedBowAttack {
                            speed: 100,
                            interval: 40,
                            range: 15,
                        },
                    );
                }
                _ => {
                    goals.add_goal(2, GoalKind::MeleeAttack { speed: 100 });
                }
            }
            goals.add_goal(7, GoalKind::WaterAvoidingRandomStroll { speed: 80 });
            goals.add_goal(8, GoalKind::LookAtPlayer { range: 8 });
            goals.add_goal(9, GoalKind::RandomLookAround);
            goals.add_goal(
                1,
                GoalKind::NearestAttackableTarget {
                    attack_players: !matches!(species.id, "zombified_piglin" | "piglin"),
                    attack_monsters: false,
                },
            );
            goals.add_goal(2, GoalKind::HurtByTarget);
            BrainState::default()
        } else if species.id == "iron_golem" {
            goals.add_goal(1, GoalKind::MeleeAttack { speed: 100 });
            goals.add_goal(7, GoalKind::WaterAvoidingRandomStroll { speed: 60 });
            goals.add_goal(8, GoalKind::LookAtPlayer { range: 6 });
            goals.add_goal(
                1,
                GoalKind::NearestAttackableTarget {
                    attack_players: false,
                    attack_monsters: true,
                },
            );
            goals.add_goal(2, GoalKind::HurtByTarget);
            BrainState::default()
        } else {
            // Passive / animal
            goals.add_goal(0, GoalKind::Float);
            goals.add_goal(1, GoalKind::Panic { speed: 140 });
            if !species.breeding_items.is_empty() {
                goals.add_goal(2, GoalKind::Breed { speed: 100 });
                goals.add_goal(3, GoalKind::Tempt { speed: 110 });
            }
            if species.attack_damage > 0.0 {
                goals.add_goal(4, GoalKind::MeleeAttack { speed: 110 });
                goals.add_goal(2, GoalKind::HurtByTarget);
            }
            goals.add_goal(5, GoalKind::WaterAvoidingRandomStroll { speed: 80 });
            goals.add_goal(6, GoalKind::LookAtPlayer { range: 6 });
            goals.add_goal(7, GoalKind::RandomLookAround);
            BrainState::default()
        };

        let villager_offers = if species.id == "villager" {
            profession_offers("minecraft:farmer", 1)
        } else {
            Vec::new()
        };

        Self {
            living,
            species,
            ai_enabled: true,
            persistent: species.id == "villager" || species.id == "iron_golem",
            age: 0,
            in_love: 0,
            tamed_owner: None,
            sitting: false,
            sheared: false,
            wool_color: 0,
            swell: 0,
            swell_dir: -1,
            slime_size: 2,
            angry_ticks: 0,
            target_entity_id: None,
            hurt_by_entity_id: None,
            hurt_by_ticks: 0,
            attack_cooldown: 0,
            goals,
            brain,
            nav: PathNavigation::default(),
            move_ctrl: MoveControl::default(),
            look_ctrl: LookControl::default(),
            rng: LegacyRandomSource::new(seed ^ i64::from(id)),
            villager_profession: if species.id == "villager" {
                "minecraft:farmer".to_string()
            } else {
                String::new()
            },
            villager_level: 1,
            villager_xp: 0,
            villager_offers,
            ticks_lived: 0,
            remaining_fire_ticks: 0,
            no_gravity: false,
        }
    }

    pub fn bounding_box(&self) -> AABB {
        let scale = if self.age < 0 { 0.5 } else { 1.0 };
        let hw = (self.species.width * scale) * 0.5;
        let h = self.species.height * scale;
        let p = self.living.entity.pos;
        AABB::new(p.x - hw, p.y, p.z - hw, p.x + hw, p.y + h, p.z + hw)
    }

    pub fn eye_pos(&self) -> Vec3 {
        let scale = if self.age < 0 { 0.5 } else { 1.0 };
        Vec3::new(
            self.living.entity.pos.x,
            self.living.entity.pos.y + self.species.height * scale * 0.85,
            self.living.entity.pos.z,
        )
    }

    pub fn sync_entity_data(&self) -> Vec<EntityDataEntry> {
        let mut out = vec![
            EntityDataEntry {
                index: 0,
                serializer: 0,
                value: EntityDataValue::Byte(self.living.entity.shared_flags),
            },
            EntityDataEntry {
                index: ld::DATA_HEALTH_ID.id,
                serializer: ld::DATA_HEALTH_ID.serializer,
                value: EntityDataValue::Float(self.living.health),
            },
            EntityDataEntry {
                index: 15,
                serializer: 0, // BYTE: DATA_MOB_FLAGS_ID (0x01 = NoAI, 0x04 = Aggressive)
                value: EntityDataValue::Byte(
                    (u8::from(!self.ai_enabled) | (u8::from(self.target_entity_id.is_some()) << 2))
                        as i8,
                ),
            },
        ];
        if self.species.is_ageable {
            out.push(EntityDataEntry {
                index: 16,
                serializer: 8, // BOOLEAN: AgeableMob DATA_BABY_ID
                value: EntityDataValue::Boolean(self.age < 0),
            });
        }
        match self.species.id {
            "creeper" => {
                out.push(EntityDataEntry {
                    index: 16,
                    serializer: 1, // INT: DATA_SWELL_DIR
                    value: EntityDataValue::VarInt(self.swell_dir),
                });
            }
            "sheep" => {
                let byte = (self.wool_color & 0x0F) | if self.sheared { 0x10 } else { 0 };
                out.push(EntityDataEntry {
                    index: 18,
                    serializer: 0,
                    value: EntityDataValue::Byte(byte as i8),
                });
            }
            "slime" => {
                out.push(EntityDataEntry {
                    index: 16,
                    serializer: 1,
                    value: EntityDataValue::VarInt(self.slime_size),
                });
            }
            _ => {}
        }
        out
    }

    /// Compact scalar signature of every input read by `sync_entity_data()`, letting
    /// `SimEntity::publish_snapshot` skip allocating `Vec<EntityDataEntry>` when unchanged.
    #[inline]
    pub fn sync_data_signature(&self) -> u64 {
        let mut sig = u64::from(self.living.health.to_bits()) << 32;
        sig |= u64::from(self.living.entity.shared_flags as u8);
        sig |= u64::from(!self.ai_enabled) << 8;
        sig |= u64::from(self.target_entity_id.is_some()) << 9;
        if self.species.is_ageable {
            sig |= u64::from(self.age < 0) << 10;
        }
        let extra: u8 = match self.species.id {
            "creeper" => ((self.swell_dir + 1) as u8) & 0x0F,
            "sheep" => (self.wool_color & 0x0F) | if self.sheared { 0x10 } else { 0 },
            "slime" => (self.slime_size as u8) & 0x1F,
            _ => 0,
        };
        sig |= u64::from(extra) << 12;
        sig
    }

    pub fn tick(
        &mut self,
        chunks: &ShardedChunkStore,
        poi: &mut PoiManager,
        day_time: i64,
        candidates: &[AiTargetCandidate],
        breed_mates: &[AiBreedCandidate],
    ) -> AiTickOutcome {
        let mut reader = ChunkBlockReader::new(chunks);
        self.tick_with_reader(&mut reader, poi, day_time, candidates, breed_mates)
    }

    pub fn tick_with_reader(
        &mut self,
        reader: &mut ChunkBlockReader<'_>,
        poi: &mut PoiManager,
        day_time: i64,
        candidates: &[AiTargetCandidate],
        breed_mates: &[AiBreedCandidate],
    ) -> AiTickOutcome {
        let mut out = AiTickOutcome::default();
        self.ticks_lived += 1;

        let (_, _, fatal_wither) = self.living.tick_living_sim();
        if fatal_wither {
            out.self_damage = Some((
                crate::world::entity::damage_source::DamageKind::Wither,
                f32::MAX / 4.0,
            ));
            return out;
        }
        if self.living.dead {
            return out;
        }

        if self.age < 0 {
            self.age += 1;
        } else if self.age > 0 {
            self.age -= 1;
        }
        if self.in_love > 0 {
            self.in_love -= 1;
        }
        if self.hurt_by_ticks > 0 {
            self.hurt_by_ticks -= 1;
            if self.hurt_by_ticks == 0 {
                self.hurt_by_entity_id = None;
            }
        }
        if self.angry_ticks > 0 {
            self.angry_ticks -= 1;
        }
        if self.attack_cooldown > 0 {
            self.attack_cooldown -= 1;
        }

        let cur_bp = BlockPos::new(
            mth::floor(self.living.entity.pos.x),
            mth::floor(self.living.entity.pos.y),
            mth::floor(self.living.entity.pos.z),
        );
        let in_water = is_water_state(reader.get_block_state_at(cur_bp));

        // Daylight undead burn check (extinguished by entering water)
        let mut eye_in_water = in_water;
        if self.species.burns_in_daylight {
            let tod = day_time.rem_euclid(24000);
            if (0..12500).contains(&tod) {
                let bp = BlockPos::new(
                    cur_bp.x,
                    mth::floor(self.living.entity.pos.y + self.species.height * 0.5),
                    cur_bp.z,
                );
                if bp.y != cur_bp.y {
                    eye_in_water = is_water_state(reader.get_block_state_at(bp));
                }
                if !eye_in_water && reader.get_sky_light_at(bp.offset(0, 1, 0)) >= 15 {
                    self.remaining_fire_ticks = self.remaining_fire_ticks.max(80);
                }
            }
        }
        if in_water || eye_in_water {
            self.remaining_fire_ticks = 0;
        }
        if self.remaining_fire_ticks > 0 {
            self.remaining_fire_ticks -= 1;
            self.living.entity.set_shared_flag(eflags::ON_FIRE, true);
            if self.ticks_lived % 20 == 0 {
                out.self_damage =
                    Some((crate::world::entity::damage_source::DamageKind::InFire, 1.0));
                if self.living.health <= 1.0 {
                    return out;
                }
            }
        } else {
            self.living.entity.set_shared_flag(eflags::ON_FIRE, false);
        }

        // AI update (Brain + GoalSelector + Navigation)
        if self.ai_enabled && !self.sitting {
            if self.brain.enabled {
                self.tick_brain(reader, poi, day_time, candidates, &mut out);
            }
            self.tick_goals(reader, cur_bp, in_water, candidates, breed_mates, &mut out);
            if out.creeper_explode {
                self.living.dead = true;
                return out;
            }
            self.nav.tick(self.living.entity.pos, &mut self.move_ctrl);
            self.move_ctrl.tick(
                self.living.entity.pos,
                self.living.entity.on_ground,
                self.living.movement_speed,
                &mut self.living.entity.y_rot,
                &mut self.living.y_head_rot,
                &mut self.living.entity.delta_movement,
            );
            self.look_ctrl.tick(
                self.eye_pos(),
                &mut self.living.y_head_rot,
                &mut self.living.entity.x_rot,
                &mut self.living.entity.y_rot,
            );
        }

        // Physics step with voxel collisions (sweep BEFORE applying gravity so jumps clear 1.25 blocks)
        let pre_dy = self.living.entity.delta_movement.y;
        let aabb = self.bounding_box();
        let moved = Entity::collide_movement_with_reader(
            aabb,
            self.living.entity.delta_movement,
            0.6,
            self.living.entity.on_ground,
            reader,
        );
        let hit_horiz = (moved.x - self.living.entity.delta_movement.x).abs() > 1.0e-5
            || (moved.z - self.living.entity.delta_movement.z).abs() > 1.0e-5;
        let hit_ground = pre_dy < 0.0 && (moved.y - pre_dy).abs() > 1.0e-5;
        let hit_ceiling = pre_dy > 0.0 && (moved.y - pre_dy).abs() > 1.0e-5;
        self.living.entity.pos.x += moved.x;
        self.living.entity.pos.y += moved.y;
        self.living.entity.pos.z += moved.z;
        self.living.entity.on_ground = hit_ground;
        if hit_ground || hit_ceiling {
            self.living.entity.delta_movement.y = 0.0;
        } else {
            self.living.entity.delta_movement.y = moved.y;
        }
        if !self.no_gravity {
            self.living.entity.delta_movement.y -= if in_water { 0.02 } else { 0.08 };
        }
        self.living.entity.delta_movement.y *= 0.98;
        if hit_horiz
            && self.living.entity.on_ground
            && self.ai_enabled
            && self.move_ctrl.wanted.is_some()
        {
            // Auto-jump over 1-block obstacle along path
            self.living.entity.delta_movement.y = 0.42;
            self.living.entity.on_ground = false;
        }
        self.living.entity.delta_movement.x *= 0.6;
        self.living.entity.delta_movement.z *= 0.6;
        // Vanilla LivingEntity#aiStep threshold (0.003): stop sub-ULP asymptotic drift so idle mobs
        // reliably enter resting ground collision and skip directory snapshot churn.
        if self.living.entity.delta_movement.x.abs() < 0.003 {
            self.living.entity.delta_movement.x = 0.0;
        }
        if self.living.entity.delta_movement.z.abs() < 0.003 {
            self.living.entity.delta_movement.z = 0.0;
        }

        out
    }

    fn tick_brain(
        &mut self,
        reader: &mut ChunkBlockReader<'_>,
        poi: &mut PoiManager,
        day_time: i64,
        candidates: &[AiTargetCandidate],
        out: &mut AiTickOutcome,
    ) {
        self.brain.update_schedule(day_time, self.hurt_by_ticks);
        if self.brain.sensor_cooldown > 0 {
            self.brain.sensor_cooldown -= 1;
        } else {
            self.brain.sensor_cooldown = 20;
            let bp = BlockPos::new(
                mth::floor(self.living.entity.pos.x),
                mth::floor(self.living.entity.pos.y),
                mth::floor(self.living.entity.pos.z),
            );
            if self.brain.memories.home.is_none()
                && let Some(p) = poi.find_nearest(bp, 48, |t| t == PoiType::Home)
                && poi.claim_free(p).is_some()
            {
                self.brain.memories.home = Some(p);
            }
            if self.brain.memories.job_site.is_none()
                && let Some(p) = poi.find_nearest(bp, 48, |t| t.profession_id().is_some())
                && let Some(pt) = poi.claim_free(p)
                && let Some(prof) = pt.profession_id()
            {
                self.brain.memories.job_site = Some(p);
                self.villager_profession = prof.to_string();
                self.villager_offers = profession_offers(prof, self.villager_level);
                out.claimed_poi = Some((p, prof));
            }
            if self.brain.memories.meeting_point.is_none()
                && let Some(p) = poi.find_nearest(bp, 48, |t| t == PoiType::Meeting)
            {
                self.brain.memories.meeting_point = Some(p);
            }
            self.brain.memories.nearest_player = candidates
                .iter()
                .filter(|c| c.is_player && !c.dead)
                .min_by(|a, b| {
                    a.pos
                        .distance_to_sqr(&self.living.entity.pos)
                        .total_cmp(&b.pos.distance_to_sqr(&self.living.entity.pos))
                })
                .map(|c| (c.entity_id, c.pos));
        }

        if let Some(target_bp) = self.brain.desired_poi_target() {
            let tpos = Vec3::new(
                f64::from(target_bp.x) + 0.5,
                f64::from(target_bp.y),
                f64::from(target_bp.z) + 0.5,
            );
            if tpos.distance_to_sqr(&self.living.entity.pos) > 4.0
                && self.nav.is_done()
                && self.nav.recompute_cooldown <= 0
            {
                self.nav.move_to_pos_with_reader(
                    reader,
                    self.living.entity.pos,
                    target_bp,
                    self.species.height as f32,
                    self.species.can_swim,
                    self.species.avoid_water,
                    0.75,
                    2,
                );
                self.nav.recompute_cooldown = 20;
            }
        }
    }

    fn tick_goals(
        &mut self,
        reader: &mut ChunkBlockReader<'_>,
        cur_bp: BlockPos,
        in_water: bool,
        candidates: &[AiTargetCandidate],
        breed_mates: &[AiBreedCandidate],
        out: &mut AiTickOutcome,
    ) {
        let my_pos = self.living.entity.pos;
        let my_eye = self.eye_pos();
        let follow_sq = self.species.follow_range * self.species.follow_range;
        let has_player_candidate = candidates.iter().any(|c| c.is_player && !c.dead);

        // Validate current attack target once and cache reference for downstream goals
        let mut current_target = self.target_entity_id.and_then(|tid| {
            candidates.iter().find(|c| {
                c.entity_id == tid
                    && !c.dead
                    && !matches!(c.game_mode, GameType::Creative | GameType::Spectator)
                    && c.pos.distance_to_sqr(&my_pos) <= follow_sq * 1.4
            })
        });
        if self.target_entity_id.is_some() && current_target.is_none() {
            self.target_entity_id = None;
        }

        let slot_count = self.goals.slots.len();
        let mut locked = GoalFlags::NONE;
        let idle_target_scan = self.ticks_lived == 1
            || ((self.living.entity.id as u32).wrapping_add(self.ticks_lived as u32) & 3) == 0;

        for idx in 0..slot_count {
            let kind = self.goals.slots[idx].kind;
            let flags = kind.flags();
            let mut found_attack_target = None;
            let mut cached_tempt_pos: Option<Vec3> = None;
            let mut cached_breed_mate: Option<(i32, Vec3)> = None;
            let mut cached_look_pos: Option<Vec3> = None;

            let can_use = match kind {
                GoalKind::Float => in_water && self.species.can_swim,
                GoalKind::HurtByTarget => self.hurt_by_entity_id.is_some_and(|hid| {
                    candidates.iter().any(|c| {
                        c.entity_id == hid
                            && !c.dead
                            && !matches!(c.game_mode, GameType::Creative | GameType::Spectator)
                    })
                }),
                GoalKind::NearestAttackableTarget {
                    attack_players,
                    attack_monsters,
                } => {
                    if self.target_entity_id.is_some()
                        || !idle_target_scan
                        || (!attack_monsters && !(attack_players && has_player_candidate))
                    {
                        false
                    } else {
                        found_attack_target = find_best_target(
                            reader,
                            my_pos,
                            my_eye,
                            follow_sq,
                            attack_players,
                            attack_monsters,
                            candidates,
                        );
                        found_attack_target.is_some()
                    }
                }
                GoalKind::CreeperSwell => {
                    self.swell_dir > 0
                        || current_target.is_some_and(|t| t.pos.distance_to_sqr(&my_pos) < 9.0)
                }
                GoalKind::Panic { .. } => self.hurt_by_ticks > 0,
                GoalKind::Breed { .. } => {
                    if self.in_love > 0 && self.age == 0 {
                        cached_breed_mate = find_love_mate(
                            self.living.entity.id,
                            my_pos,
                            self.species.id,
                            breed_mates,
                        );
                        cached_breed_mate.is_some()
                    } else {
                        false
                    }
                }
                GoalKind::Tempt { .. } => {
                    if has_player_candidate {
                        cached_tempt_pos =
                            find_tempt_player(my_pos, self.species.breeding_items, candidates);
                        cached_tempt_pos.is_some()
                    } else {
                        false
                    }
                }
                GoalKind::MeleeAttack { .. } | GoalKind::RangedBowAttack { .. } => {
                    self.target_entity_id.is_some()
                }
                GoalKind::WaterAvoidingRandomStroll { .. } => {
                    self.goals.slots[idx].running
                        || (self.nav.is_done() && self.rng.next_int_bounded(80) == 0)
                }
                GoalKind::LookAtPlayer { range } => {
                    if !has_player_candidate {
                        false
                    } else {
                        let r2 = f64::from(range * range);
                        let mut best_p: Option<(Vec3, f64)> = None;
                        for c in candidates {
                            if c.is_player && !c.dead {
                                let d2 = c.pos.distance_to_sqr(&my_pos);
                                if d2 <= r2 && best_p.is_none_or(|(_, bd2)| d2 < bd2) {
                                    best_p = Some((c.pos, d2));
                                }
                            }
                        }
                        cached_look_pos = best_p.map(|(pos, _)| pos);
                        cached_look_pos.is_some()
                    }
                }
                GoalKind::RandomLookAround => {
                    self.goals.slots[idx].running || self.rng.next_int_bounded(50) == 0
                }
            };

            let was_running = self.goals.slots[idx].running;
            let blocked_by_higher = locked.intersects(flags);
            let should_run = can_use && !blocked_by_higher;

            if should_run {
                locked.0 |= flags.0;
                if !was_running {
                    self.goals.slots[idx].running = true;
                    self.goals.slots[idx].active_ticks = 0;
                    self.goals.slots[idx].target_pos = None;
                } else {
                    self.goals.slots[idx].active_ticks += 1;
                }
            } else {
                if was_running {
                    self.goals.slots[idx].running = false;
                    self.goals.slots[idx].active_ticks = 0;
                    self.goals.slots[idx].target_pos = None;
                    if matches!(kind, GoalKind::CreeperSwell) {
                        self.swell_dir = -1;
                        self.swell = 0;
                    }
                }
                continue;
            }

            // Execute active goal tick
            match kind {
                GoalKind::Float => {
                    if self.rng.next_float() < 0.8 {
                        self.living.entity.delta_movement.y =
                            (self.living.entity.delta_movement.y + 0.04).min(0.32);
                    }
                }
                GoalKind::HurtByTarget => {
                    if let Some(hid) = self.hurt_by_entity_id
                        && let Some(c) = candidates.iter().find(|c| {
                            c.entity_id == hid
                                && !c.dead
                                && !matches!(c.game_mode, GameType::Creative | GameType::Spectator)
                        })
                    {
                        self.target_entity_id = Some(hid);
                        current_target = Some(c);
                    }
                }
                GoalKind::NearestAttackableTarget { .. } => {
                    if let Some(tid) = found_attack_target {
                        self.target_entity_id = Some(tid);
                        current_target = candidates.iter().find(|c| c.entity_id == tid);
                    }
                }
                GoalKind::CreeperSwell => {
                    self.nav.stop();
                    self.move_ctrl.stop();
                    let still_close =
                        current_target.is_some_and(|t| t.pos.distance_to_sqr(&my_pos) <= 49.0);
                    if still_close {
                        self.swell_dir = 1;
                        self.swell += 1;
                        if self.swell >= 30 {
                            out.creeper_explode = true;
                        }
                    } else {
                        self.swell_dir = -1;
                        self.swell = (self.swell - 1).max(0);
                    }
                }
                GoalKind::MeleeAttack { speed } => {
                    if let Some(t) = current_target {
                        self.look_ctrl
                            .set_look_at(Vec3::new(t.pos.x, t.pos.y + 1.4, t.pos.z));
                        let d2 = t.pos.distance_to_sqr(&my_pos);
                        if self.nav.recompute_cooldown <= 0 {
                            let tbp = BlockPos::new(
                                mth::floor(t.pos.x),
                                mth::floor(t.pos.y),
                                mth::floor(t.pos.z),
                            );
                            let _ = self.nav.move_to_pos_sized_with_reader(
                                reader,
                                my_pos,
                                tbp,
                                self.species.width as f32,
                                self.species.height as f32,
                                self.species.can_swim,
                                self.species.avoid_water,
                                f64::from(speed) / 100.0,
                                1,
                            );
                            self.nav.recompute_cooldown = if d2 > 256.0 {
                                20
                            } else if d2 > 64.0 {
                                14
                            } else {
                                10
                            };
                        }
                        let reach = (self.species.width * 2.0 + 0.8).powi(2);
                        if d2 <= reach
                            && self.attack_cooldown <= 0
                            && self.species.attack_damage > 0.0
                        {
                            self.attack_cooldown = 20;
                            let kb = Vec3::new(t.pos.x - my_pos.x, 0.0, t.pos.z - my_pos.z);
                            let klen = (kb.x * kb.x + kb.z * kb.z).sqrt().max(1.0e-4);
                            out.melee_hit = Some((
                                t.entity_id,
                                t.conn_id,
                                self.species.attack_damage,
                                Vec3::new((kb.x / klen) * 0.4, 0.35, (kb.z / klen) * 0.4),
                            ));
                        }
                    }
                }
                GoalKind::RangedBowAttack {
                    speed,
                    interval,
                    range,
                } => {
                    if let Some(t) = current_target {
                        let target_eye = Vec3::new(t.pos.x, t.pos.y + 1.3, t.pos.z);
                        self.look_ctrl.set_look_at(target_eye);
                        let d2 = t.pos.distance_to_sqr(&my_pos);
                        let r2 = f64::from(range * range);
                        if d2 > r2 * 0.6 && self.nav.recompute_cooldown <= 0 {
                            let tbp = BlockPos::new(
                                mth::floor(t.pos.x),
                                mth::floor(t.pos.y),
                                mth::floor(t.pos.z),
                            );
                            let _ = self.nav.move_to_pos_sized_with_reader(
                                reader,
                                my_pos,
                                tbp,
                                self.species.width as f32,
                                self.species.height as f32,
                                self.species.can_swim,
                                self.species.avoid_water,
                                f64::from(speed) / 100.0,
                                2,
                            );
                            self.nav.recompute_cooldown = 12;
                        } else if d2 <= r2 * 0.6 {
                            self.nav.stop();
                            self.move_ctrl.stop();
                        }
                        if d2 <= r2
                            && self.attack_cooldown <= 0
                            && has_line_of_sight_with_reader(reader, my_eye, target_eye)
                        {
                            self.attack_cooldown = interval;
                            let dx = target_eye.x - my_eye.x;
                            let dz = target_eye.z - my_eye.z;
                            let horiz = (dx * dx + dz * dz).sqrt().max(0.01);
                            let dy = target_eye.y - my_eye.y + horiz * 0.2;
                            let norm = (dx * dx + dy * dy + dz * dz).sqrt().max(0.01);
                            let vel =
                                Vec3::new((dx / norm) * 1.6, (dy / norm) * 1.6, (dz / norm) * 1.6);
                            out.shoot_arrow = Some((my_eye, vel, 2.0));
                        }
                    }
                }
                GoalKind::Panic { speed } => {
                    if self.nav.is_done() && self.nav.recompute_cooldown <= 0 {
                        let ox = self.rng.next_int_between_inclusive(-6, 6);
                        let oz = self.rng.next_int_between_inclusive(-6, 6);
                        let dst = snap_target_to_floor(reader, cur_bp.offset(ox, 0, oz));
                        let _ = self.nav.move_to_pos_sized_with_reader(
                            reader,
                            my_pos,
                            dst,
                            self.species.width as f32,
                            self.species.height as f32,
                            self.species.can_swim,
                            true,
                            f64::from(speed) / 100.0,
                            1,
                        );
                        self.nav.recompute_cooldown = 15;
                    }
                }
                GoalKind::Tempt { speed } => {
                    if let Some(tp) = cached_tempt_pos {
                        self.look_ctrl
                            .set_look_at(Vec3::new(tp.x, tp.y + 1.5, tp.z));
                        if tp.distance_to_sqr(&my_pos) > 6.25 && self.nav.recompute_cooldown <= 0 {
                            let _ = self.nav.move_to_pos_sized_with_reader(
                                reader,
                                my_pos,
                                BlockPos::new(mth::floor(tp.x), mth::floor(tp.y), mth::floor(tp.z)),
                                self.species.width as f32,
                                self.species.height as f32,
                                self.species.can_swim,
                                self.species.avoid_water,
                                f64::from(speed) / 100.0,
                                2,
                            );
                            self.nav.recompute_cooldown = 10;
                        }
                    }
                }
                GoalKind::Breed { speed } => {
                    if let Some((mate_id, mate_pos)) = cached_breed_mate {
                        self.look_ctrl.set_look_at(mate_pos);
                        if mate_pos.distance_to_sqr(&my_pos) <= 4.0 {
                            self.in_love = 0;
                            self.age = 6000;
                            out.consume_love_partner = Some(mate_id);
                            out.spawn_baby_species = Some((self.species.id, my_pos));
                        } else if self.nav.recompute_cooldown <= 0 {
                            let _ = self.nav.move_to_pos_sized_with_reader(
                                reader,
                                my_pos,
                                BlockPos::new(
                                    mth::floor(mate_pos.x),
                                    mth::floor(mate_pos.y),
                                    mth::floor(mate_pos.z),
                                ),
                                self.species.width as f32,
                                self.species.height as f32,
                                self.species.can_swim,
                                self.species.avoid_water,
                                f64::from(speed) / 100.0,
                                1,
                            );
                            self.nav.recompute_cooldown = 10;
                        }
                    }
                }
                GoalKind::WaterAvoidingRandomStroll { speed } => {
                    if self.nav.is_done()
                        && self.goals.slots[idx].active_ticks == 0
                        && self.nav.recompute_cooldown <= 0
                    {
                        let ox = self.rng.next_int_between_inclusive(-8, 8);
                        let oz = self.rng.next_int_between_inclusive(-8, 8);
                        let dst = snap_target_to_floor(reader, cur_bp.offset(ox, 0, oz));
                        let _ = self.nav.move_to_pos_sized_with_reader(
                            reader,
                            my_pos,
                            dst,
                            self.species.width as f32,
                            self.species.height as f32,
                            self.species.can_swim,
                            self.species.avoid_water,
                            f64::from(speed) / 100.0,
                            1,
                        );
                        self.nav.recompute_cooldown = 15;
                    } else if self.nav.is_done() {
                        self.goals.slots[idx].running = false;
                    }
                }
                GoalKind::LookAtPlayer { .. } => {
                    if let Some(p_pos) = cached_look_pos {
                        self.look_ctrl
                            .set_look_at(Vec3::new(p_pos.x, p_pos.y + 1.5, p_pos.z));
                    }
                }
                GoalKind::RandomLookAround => {
                    if self.goals.slots[idx].active_ticks == 0 {
                        let angle = self.rng.next_double() * std::f64::consts::TAU;
                        let target = Vec3::new(
                            my_eye.x + mth::strict::cos(angle) * 4.0,
                            my_eye.y,
                            my_eye.z + mth::strict::sin(angle) * 4.0,
                        );
                        self.goals.slots[idx].look_pos = Some(target);
                    }
                    if let Some(lp) = self.goals.slots[idx].look_pos {
                        self.look_ctrl.set_look_at(lp);
                    }
                    if self.goals.slots[idx].active_ticks > 30 {
                        self.goals.slots[idx].running = false;
                    }
                }
            }
        }
        self.goals.locked_flags = locked;
    }

    /// Handles player right-click feeding, taming, or shearing; returns `(consumed, drops)`.
    pub fn interact_with_item(
        &mut self,
        held: &ItemStack,
        actor_uuid: Uuid,
    ) -> (bool, Vec<ItemStack>) {
        const WOOL_BY_COLOR: [&str; 16] = [
            "white_wool",
            "orange_wool",
            "magenta_wool",
            "light_blue_wool",
            "yellow_wool",
            "lime_wool",
            "pink_wool",
            "gray_wool",
            "light_gray_wool",
            "cyan_wool",
            "purple_wool",
            "blue_wool",
            "brown_wool",
            "green_wool",
            "red_wool",
            "black_wool",
        ];
        let bare = if held.id.namespace() == lux_core::identifier::DEFAULT_NAMESPACE {
            held.id.path()
        } else {
            ""
        };
        if self.species.id == "sheep" && bare == "shears" && !self.sheared && self.age >= 0 {
            self.sheared = true;
            let count = 1 + self.rng.next_int_bounded(3);
            let wool_name = WOOL_BY_COLOR[(self.wool_color as usize) & 0x0F];
            let wool = ItemStack::new(Identifier::vanilla(wool_name), count);
            return (false, vec![wool]);
        }
        if self.tamed_owner.is_none() && self.species.tame_items.contains(&bare) {
            if self.rng.next_int_bounded(3) == 0 {
                self.tamed_owner = Some(actor_uuid);
                self.living.health = self.living.max_health;
            }
            return (true, Vec::new());
        }
        if self.species.breeding_items.contains(&bare) && self.age == 0 && self.in_love <= 0 {
            self.in_love = 600;
            return (true, Vec::new());
        }
        (false, Vec::new())
    }
}

fn find_best_target(
    reader: &mut ChunkBlockReader<'_>,
    my_pos: Vec3,
    my_eye: Vec3,
    follow_sq: f64,
    attack_players: bool,
    attack_monsters: bool,
    candidates: &[AiTargetCandidate],
) -> Option<i32> {
    let mut best: Option<(i32, f64)> = None;
    for c in candidates {
        if c.dead
            || matches!(c.game_mode, GameType::Creative | GameType::Spectator)
            || !((attack_players && c.is_player) || (attack_monsters && c.is_monster))
        {
            continue;
        }
        let d2 = c.pos.distance_to_sqr(&my_pos);
        if d2 > follow_sq || best.is_some_and(|(_, bd2)| d2 >= bd2) {
            continue;
        }
        if has_line_of_sight_with_reader(reader, my_eye, Vec3::new(c.pos.x, c.pos.y + 1.4, c.pos.z))
        {
            best = Some((c.entity_id, d2));
        }
    }
    best.map(|(id, _)| id)
}

fn find_tempt_player(
    my_pos: Vec3,
    items: &[&str],
    candidates: &[AiTargetCandidate],
) -> Option<Vec3> {
    if items.is_empty() {
        return None;
    }
    candidates
        .iter()
        .filter(|c| {
            c.is_player
                && !c.dead
                && c.pos.distance_to_sqr(&my_pos) <= 100.0
                && c.holding_bare.is_some_and(|h| items.contains(&h))
        })
        .min_by(|a, b| {
            a.pos
                .distance_to_sqr(&my_pos)
                .total_cmp(&b.pos.distance_to_sqr(&my_pos))
        })
        .map(|c| c.pos)
}

fn find_love_mate(
    self_id: i32,
    my_pos: Vec3,
    species_id: &str,
    mates: &[AiBreedCandidate],
) -> Option<(i32, Vec3)> {
    mates
        .iter()
        .filter(|m| {
            m.entity_id != self_id
                && m.species_id == species_id
                && m.in_love
                && m.pos.distance_to_sqr(&my_pos) <= 64.0
        })
        .min_by(|a, b| {
            a.pos
                .distance_to_sqr(&my_pos)
                .total_cmp(&b.pos.distance_to_sqr(&my_pos))
        })
        .map(|m| (m.entity_id, m.pos))
}

pub fn has_line_of_sight(chunks: &ShardedChunkStore, from: Vec3, to: Vec3) -> bool {
    let mut reader = ChunkBlockReader::new(chunks);
    has_line_of_sight_with_reader(&mut reader, from, to)
}

#[inline]
pub fn has_line_of_sight_with_reader(
    reader: &mut ChunkBlockReader<'_>,
    from: Vec3,
    to: Vec3,
) -> bool {
    raycast_boxes(|p| collision_boxes(reader.get_block_state_at(p)), from, to).is_none()
}

fn snap_target_to_floor(reader: &mut ChunkBlockReader<'_>, dst: BlockPos) -> BlockPos {
    for dy in [0, -1, 1, -2, 2, -3, 3] {
        let p = dst.offset(0, dy, 0);
        if collision_boxes(reader.get_block_state_at(p)).is_empty()
            && !collision_boxes(reader.get_block_state_at(p.offset(0, -1, 0))).is_empty()
        {
            return p;
        }
    }
    dst
}
