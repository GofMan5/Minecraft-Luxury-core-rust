//! M5 unit tests: Entity voxel collision & step-up physics, CombatRules armor/resistance/i-frames,
//! MobEffect ticks, AttributeMap modifiers, Transformation polar SVD decomposition, and ServerExplosion.

use std::sync::Arc;

use lux_core::{BlockPos, Identifier, ItemStack, Vec3};
use lux_game::server::level::server_level::ServerLevel;
use lux_game::world::entity::damage_source::{DamageKind, DamageSource, damage_after_armor};
use lux_game::world::entity::entity::Entity;
use lux_game::world::entity::living_entity::LivingEntity;
use lux_game::world::entity::mob_effect::MobEffectInstance;
use lux_game::world::inventory::player_inventory::PlayerInventory;
use lux_game::world::level::block_state_props::{default_state_by_name, with_state_property};
use lux_game::world::level::explosion::{ExplosionEntityTarget, run_explosion};
use lux_game::world::phys::transformation::Transformation;
use uuid::Uuid;

#[test]
fn entity_voxel_collision_step_up_and_fall_distance() {
    let chunks: Arc<_> = ServerLevel::new_flat(41, 64, false).chunk_source.store;
    // Superflat top solid surface is grass_block at y = -61, so top surface sits at y = -60.0.
    // Place a bottom oak_slab at (2, -60, 0) (height 0.5) and full stone block at (4, -60, 0) (height 1.0).
    let slab = with_state_property(
        default_state_by_name("minecraft:oak_slab").unwrap(),
        "type",
        "bottom",
    )
    .unwrap();
    let stone = default_state_by_name("minecraft:stone").unwrap();
    chunks.apply_block_batch(&[
        (BlockPos::new(2, -60, 0), slab, None),
        (BlockPos::new(4, -60, 0), stone, None),
    ]);

    // 1. Falling entity accumulates fall_distance until hitting y = -60.0 ground
    let mut e = Entity::new(1, Uuid::new_v4(), Vec3::new(0.5, -55.0, 0.5));
    for _ in 0..20 {
        e.move_colliding(Vec3::new(0.0, -0.5, 0.0), 0.6, 1.8, 0.6, &chunks);
        if e.on_ground {
            break;
        }
    }
    assert!(e.on_ground);
    assert!((e.pos.y - (-60.0)).abs() < 1.0e-5, "pos.y={}", e.pos.y);

    // 2. Step-up onto 0.5 bottom slab at x = 2..3 (player width 0.6 => move from x=1.5 to x=2.5)
    let mut walker = Entity::new(2, Uuid::new_v4(), Vec3::new(1.5, -60.0, 0.5));
    walker.on_ground = true;
    let moved = walker.move_colliding(Vec3::new(0.8, 0.0, 0.0), 0.6, 1.8, 0.6, &chunks);
    assert!(
        moved.x > 0.7,
        "expected step-up over 0.5 slab, moved={moved:?}"
    );
    assert!(
        (walker.pos.y - (-59.5)).abs() < 1.0e-5,
        "walker.pos={:?}",
        walker.pos
    );

    // 3. Full block wall at x = 4..5 (height 1.0 > step_height 0.6) stops horizontal motion
    let mut blocked = Entity::new(3, Uuid::new_v4(), Vec3::new(3.5, -60.0, 0.5));
    blocked.on_ground = true;
    let m2 = blocked.move_colliding(Vec3::new(0.8, 0.0, 0.0), 0.6, 1.8, 0.6, &chunks);
    assert!(m2.x < 0.25, "wall should stop entity, moved={m2:?}");
    assert!(blocked.horizontal_collision);
}

#[test]
fn combat_armor_resistance_invulnerability_effects_and_attributes() {
    // 1. CombatRules#getDamageAfterAbsorb: 10 damage vs diamond armor (20 def, 8 toughness) => 3.0
    let reduced = damage_after_armor(10.0, 20.0, 8.0);
    assert!((reduced - 3.0).abs() < 1.0e-4, "reduced={reduced}");

    let mut victim = LivingEntity::new(10, Uuid::new_v4(), Vec3::ZERO);
    let mut inv = PlayerInventory::new();
    inv.armor[0] = ItemStack::new(Identifier::vanilla("diamond_boots"), 1);
    inv.armor[1] = ItemStack::new(Identifier::vanilla("diamond_leggings"), 1);
    inv.armor[2] = ItemStack::new(Identifier::vanilla("diamond_chestplate"), 1);
    inv.armor[3] = ItemStack::new(Identifier::vanilla("diamond_helmet"), 1);
    inv.items[0] = ItemStack::new(Identifier::vanilla("diamond_sword"), 1);
    victim.recompute_attributes(&inv);
    assert!((victim.attributes.get_value("minecraft:armor") - 20.0).abs() < 1.0e-6);
    assert!((victim.attributes.get_value("minecraft:attack_damage") - 7.0).abs() < 1.0e-6);

    // 2. Invulnerability frame window: initial 10 dmg reduces HP by 3.0 -> 17.0; follow-up smaller
    // attack within invulnerable_time>10 is ignored; stronger follow-up deals only excess!
    let src = DamageSource::simple(DamageKind::PlayerAttack);
    let o1 = victim.apply_damage(&src, 10.0, false);
    assert!(o1.applied && o1.send_hurt_anim);
    assert!((victim.health - 17.0).abs() < 1.0e-4);

    let o2 = victim.apply_damage(&src, 6.0, false);
    assert!(!o2.applied);

    let o3 = victim.apply_damage(&src, 20.0, false);
    assert!(o3.applied && !o3.send_hurt_anim);
    assert!(victim.health < 17.0);

    // 3. MobEffects (speed + strength modifiers + poison floor at 1.0 HP + regeneration + wither kill)
    let mut eff_ent = LivingEntity::new(11, Uuid::new_v4(), Vec3::ZERO);
    eff_ent.add_or_replace_effect(MobEffectInstance::new("minecraft:speed", 200, 0).unwrap());
    eff_ent.add_or_replace_effect(MobEffectInstance::new("minecraft:strength", 200, 0).unwrap());
    eff_ent.recompute_attributes(&PlayerInventory::new());
    assert!((eff_ent.attributes.get_value("minecraft:movement_speed") - 0.12).abs() < 1.0e-6);
    assert!((eff_ent.attributes.get_value("minecraft:attack_damage") - 4.0).abs() < 1.0e-6);

    eff_ent.health = 2.0;
    eff_ent.add_or_replace_effect(MobEffectInstance::new("minecraft:poison", 60, 2).unwrap());
    for _ in 0..55 {
        eff_ent.tick_living();
    }
    assert!(
        eff_ent.health >= 1.0 && !eff_ent.dead,
        "poison must not kill: {}",
        eff_ent.health
    );

    eff_ent.add_or_replace_effect(MobEffectInstance::new("minecraft:wither", 120, 1).unwrap());
    for _ in 0..100 {
        eff_ent.tick_living();
    }
    assert!(eff_ent.dead && eff_ent.health == 0.0);
}

#[test]
fn transformation_polar_decomposition_and_explosion_raycast() {
    // 1. Scalar JOML matrix composition & Jacobi polar SVD roundtrip
    let t0 = Transformation {
        translation: [1.5, -2.25, 3.0],
        left_rotation: [0.0, 0.382_683_43, 0.0, 0.923_879_5], // 45 deg Y
        scale: [1.5, 2.0, 0.75],
        right_rotation: [0.0, 0.0, 0.0, 1.0],
    };
    let m0 = t0.compose_matrix();
    let t1 = Transformation::decompose_matrix(&m0);
    let m1 = t1.compose_matrix();
    for i in 0..16 {
        assert!(
            (m0[i] - m1[i]).abs() < 1.0e-4,
            "matrix entry {i} mismatch: {} vs {}",
            m0[i],
            m1[i]
        );
    }

    // 2. Explosion crater raymarch & bedrock preservation
    let chunks: Arc<_> = ServerLevel::new_flat(41, 64, false).chunk_source.store;
    let victim = ExplosionEntityTarget {
        entity_id: 99,
        conn_id: None,
        aabb: lux_core::AABB::new(1.7, -60.0, 0.7, 2.3, -58.2, 1.3),
        eye_pos: Vec3::new(2.0, -58.38, 1.0),
        ignore_explosion: false,
        knockback_resistance: 0.0,
    };
    let res = run_explosion(
        &chunks,
        &[victim],
        Vec3::new(0.5, -59.5, 0.5),
        4.0,
        42,
        true,
    );
    assert!(
        !res.destroyed.is_empty(),
        "crater must destroy surface blocks"
    );
    // Bedrock at y = -64 has hardness < 0 -> never destroyed
    assert!(res.destroyed.iter().all(|bp| bp.y > -64));
    assert_eq!(res.entity_hits.len(), 1);
    assert!(res.entity_hits[0].damage > 1.0);
}

#[test]
fn mob_jump_apex_clears_one_block_and_diagonal_step_up() {
    use lux_game::world::entity::mob::{MobState, lookup_mob_species};
    use lux_game::world::level::poi::PoiManager;

    let chunks: Arc<_> = ServerLevel::new_flat(41, 64, false).chunk_source.store;
    let sp = lookup_mob_species("zombie").unwrap();
    let mut zombie = MobState::new(77, Uuid::new_v4(), Vec3::new(0.5, -60.0, 0.5), sp, 123);
    zombie.living.entity.on_ground = true;
    zombie.living.entity.delta_movement.y = 0.42;

    let mut poi = PoiManager::default();
    let mut max_y = -60.0f64;
    for _ in 0..15 {
        let _ = zombie.tick(&chunks, &mut poi, 18000, &[], &[]);
        max_y = max_y.max(zombie.living.entity.pos.y);
    }
    assert!(
        max_y - (-60.0) > 1.24,
        "mob jump must sweep before gravity to clear > 1.24 blocks, reached {}",
        max_y - (-60.0)
    );

    // Diagonal step-up onto a bottom slab (z dominant -> dx_first == true) must preserve X alignment
    let slab = with_state_property(
        default_state_by_name("minecraft:oak_slab").unwrap(),
        "type",
        "bottom",
    )
    .unwrap();
    chunks.apply_block_batch(&[(BlockPos::new(10, -60, 11), slab, None)]);
    let mut walker = Entity::new(78, Uuid::new_v4(), Vec3::new(10.5, -60.0, 10.5));
    walker.on_ground = true;
    let moved = walker.move_colliding(Vec3::new(0.05, 0.0, 0.45), 0.6, 1.8, 0.6, &chunks);
    assert!(
        (moved.x - 0.05).abs() < 1.0e-5,
        "diagonal step-up should keep X delta 0.05, got {:?}",
        moved
    );
    assert!(
        (walker.pos.y - (-59.5)).abs() < 1.0e-5,
        "walker should land cleanly at slab top -59.5, pos={:?}",
        walker.pos
    );
}
