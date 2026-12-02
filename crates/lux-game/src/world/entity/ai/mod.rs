//! port: net.minecraft.world.entity.ai @26.3

pub mod brain;
pub mod goal;
pub mod navigation;

use lux_core::{BlockPos, GameType, Vec3};

#[derive(Debug, Clone)]
pub struct AiTargetCandidate {
    pub entity_id: i32,
    pub conn_id: Option<u64>,
    pub pos: Vec3,
    pub is_player: bool,
    pub is_monster: bool,
    pub game_mode: GameType,
    pub holding_bare: Option<&'static str>,
    pub dead: bool,
}

#[derive(Debug, Clone)]
pub struct AiBreedCandidate {
    pub entity_id: i32,
    pub pos: Vec3,
    pub species_id: &'static str,
    pub in_love: bool,
}

#[derive(Debug, Default)]
pub struct AiTickOutcome {
    pub melee_hit: Option<(i32, Option<u64>, f32, Vec3)>,
    pub shoot_arrow: Option<(Vec3, Vec3, f64)>,
    pub self_damage: Option<(crate::world::entity::damage_source::DamageKind, f32)>,
    pub creeper_explode: bool,
    pub spawn_baby_species: Option<(&'static str, Vec3)>,
    pub consume_love_partner: Option<i32>,
    pub claimed_poi: Option<(BlockPos, &'static str)>,
}
