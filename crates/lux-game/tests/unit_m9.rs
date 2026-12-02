//! M9 unit tests: Pathfinder A* detour & step-up, Mob AI goals (melee, ranged bow + LoS,
//! creeper swell, breeding, taming, shearing, daylight undead burning), Villager Brain & POI,
//! NaturalSpawner light/cap/distance rules, and Village Raid wave progression.

use std::sync::Arc;

use lux_core::{BlockPos, ChunkPos, GameType, Identifier, ItemStack, Vec3};
use lux_game::runtime::chunk_store::ShardedChunkStore;
use lux_game::world::entity::ai::{AiBreedCandidate, AiTargetCandidate};
use lux_game::world::entity::mob::{MobCategory, MobState, lookup_mob_species};
use lux_game::world::entity::raid::{Raid, RaidStatus};
use lux_game::world::level::block_state_props::default_state_by_name;
use lux_game::world::level::levelgen::flat_level_source::FlatLevelSource;
use lux_game::world::level::natural_spawner::{NaturalSpawner, should_despawn};
use lux_game::world::level::pathfinder::PathFinder;
use lux_game::world::level::poi::{PoiManager, PoiType};
use lux_game::world::scores::bossbar::SharedBossBars;
use uuid::Uuid;

fn make_flat_chunks() -> Arc<ShardedChunkStore> {
    let store = Arc::new(ShardedChunkStore::new(
        Arc::new(FlatLevelSource::default()),
        false,
    ));
    for cx in -2..=2 {
        for cz in -2..=2 {
            let _ = store.get_or_build_sync(ChunkPos::new(cx, cz));
        }
    }
    store
}

#[test]
fn pathfinder_detours_around_wall_and_steps_up() {
    let chunks = make_flat_chunks();
    let stone = default_state_by_name("minecraft:stone").unwrap();
    // Build 3-high wall along x = 3 for z in -2..=2, leaving gap at z = 3, plus a 1-block step-up at (6, -60, 0)
    for z in -2..=2 {
        for y in -60..=-58 {
            chunks.set_block_and_relight(BlockPos::new(3, y, z), stone);
        }
    }
    chunks.set_block_and_relight(BlockPos::new(6, -60, 0), stone);

    let pf = PathFinder::default();
    let path = pf
        .find_path(
            &chunks,
            BlockPos::new(0, -60, 0),
            BlockPos::new(6, -59, 0),
            1.95,
            true,
            true,
            0,
        )
        .expect("path should find detour around wall and step up");
    assert!(path.reaches_target);
    assert!(
        path.nodes.iter().any(|p| p.x == 3 && p.z.abs() >= 3),
        "path must route through gap outside z=-2..=2, got {:?}",
        path.nodes
    );
    assert_eq!(path.nodes.last().copied(), Some(BlockPos::new(6, -59, 0)));
}

#[test]
fn zombie_melee_and_daylight_burn() {
    let chunks = make_flat_chunks();
    let mut poi = PoiManager::default();
    let sp = lookup_mob_species("zombie").unwrap();
    let mut zombie = MobState::new(10, Uuid::new_v4(), Vec3::new(0.5, -60.0, 0.5), sp, 42);

    let player = AiTargetCandidate {
        entity_id: 1,
        conn_id: Some(99),
        pos: Vec3::new(1.5, -60.0, 0.5),
        is_player: true,
        is_monster: false,
        game_mode: GameType::Survival,
        holding_bare: None,
        dead: false,
    };

    // Noon: daylight burns zombie, and close player triggers melee attack
    let out = zombie.tick(&chunks, &mut poi, 6000, &[player], &[]);
    assert_eq!(zombie.target_entity_id, Some(1));
    assert!(zombie.remaining_fire_ticks > 0);
    assert!(
        out.melee_hit
            .is_some_and(|(eid, cid, dmg, _)| eid == 1 && cid == Some(99) && dmg >= 3.0),
        "zombie should land melee hit on adjacent player"
    );
}

#[test]
fn skeleton_ranged_los_and_creeper_swell() {
    let chunks = make_flat_chunks();
    let mut poi = PoiManager::default();
    let sk_sp = lookup_mob_species("skeleton").unwrap();
    let mut skel = MobState::new(11, Uuid::new_v4(), Vec3::new(0.5, -60.0, 0.5), sk_sp, 77);

    let target = AiTargetCandidate {
        entity_id: 2,
        conn_id: Some(100),
        pos: Vec3::new(8.5, -60.0, 0.5),
        is_player: true,
        is_monster: false,
        game_mode: GameType::Survival,
        holding_bare: None,
        dead: false,
    };

    let out = skel.tick(&chunks, &mut poi, 18000, std::slice::from_ref(&target), &[]);
    assert!(
        out.shoot_arrow.is_some(),
        "skeleton with LoS must shoot arrow"
    );

    // Place wall blocking line of sight -> no arrow fired
    let stone = default_state_by_name("minecraft:stone").unwrap();
    for y in -60..=-58 {
        chunks.set_block_and_relight(BlockPos::new(4, y, 0), stone);
    }
    skel.target_entity_id = None;
    skel.attack_cooldown = 0;
    let blocked = skel.tick(&chunks, &mut poi, 18000, &[target], &[]);
    assert!(blocked.shoot_arrow.is_none());

    // Creeper swell and explosion at tick 30
    let cr_sp = lookup_mob_species("creeper").unwrap();
    let mut creeper = MobState::new(12, Uuid::new_v4(), Vec3::new(0.5, -60.0, 10.5), cr_sp, 99);
    let close_target = AiTargetCandidate {
        entity_id: 2,
        conn_id: Some(100),
        pos: Vec3::new(1.5, -60.0, 10.5),
        is_player: true,
        is_monster: false,
        game_mode: GameType::Survival,
        holding_bare: None,
        dead: false,
    };
    let mut exploded = false;
    for _ in 0..35 {
        let o = creeper.tick(
            &chunks,
            &mut poi,
            18000,
            std::slice::from_ref(&close_target),
            &[],
        );
        if o.creeper_explode {
            exploded = true;
            break;
        }
    }
    assert!(exploded, "creeper must explode after 30 swell ticks");
    assert!(creeper.living.dead);
}

#[test]
fn animal_breeding_taming_and_shearing() {
    let chunks = make_flat_chunks();
    let mut poi = PoiManager::default();
    let sheep_sp = lookup_mob_species("sheep").unwrap();
    let mut s1 = MobState::new(20, Uuid::new_v4(), Vec3::new(0.5, -60.0, 0.5), sheep_sp, 11);
    let mut s2 = MobState::new(21, Uuid::new_v4(), Vec3::new(1.2, -60.0, 0.5), sheep_sp, 22);

    let wheat = ItemStack::new(Identifier::vanilla("wheat"), 4);
    let owner = Uuid::new_v4();
    assert!(s1.interact_with_item(&wheat, owner).0);
    assert!(s2.interact_with_item(&wheat, owner).0);
    assert!(s1.in_love > 0 && s2.in_love > 0);

    let mates = vec![
        AiBreedCandidate {
            entity_id: 20,
            pos: s1.living.entity.pos,
            species_id: "sheep",
            in_love: true,
        },
        AiBreedCandidate {
            entity_id: 21,
            pos: s2.living.entity.pos,
            species_id: "sheep",
            in_love: true,
        },
    ];
    let out = s1.tick(&chunks, &mut poi, 6000, &[], &mates);
    assert_eq!(out.consume_love_partner, Some(21));
    assert_eq!(out.spawn_baby_species.map(|(s, _)| s), Some("sheep"));

    // Shearing sheep drops 1..=3 wool
    let shears = ItemStack::new(Identifier::vanilla("shears"), 1);
    let (consumed, drops) = s2.interact_with_item(&shears, owner);
    assert!(!consumed);
    assert!(s2.sheared);
    assert_eq!(drops.len(), 1);
    assert_eq!(drops[0].id.to_string(), "minecraft:white_wool");

    // Taming wolf with bone
    let wolf_sp = lookup_mob_species("wolf").unwrap();
    let mut wolf = MobState::new(22, Uuid::new_v4(), Vec3::new(3.5, -60.0, 3.5), wolf_sp, 55);
    let bone = ItemStack::new(Identifier::vanilla("bone"), 16);
    for _ in 0..20 {
        wolf.interact_with_item(&bone, owner);
        if wolf.tamed_owner.is_some() {
            break;
        }
    }
    assert_eq!(wolf.tamed_owner, Some(owner));
}

#[test]
fn villager_poi_schedule_and_raid_waves() {
    let chunks = make_flat_chunks();
    let mut poi = PoiManager::default();
    let bed_pos = BlockPos::new(5, -60, 5);
    let job_pos = BlockPos::new(2, -60, 2);
    let bell_pos = BlockPos::new(0, -60, 4);
    poi.on_block_changed(
        bed_pos,
        default_state_by_name("minecraft:white_bed").unwrap(),
    );
    poi.on_block_changed(job_pos, default_state_by_name("minecraft:lectern").unwrap());
    poi.on_block_changed(bell_pos, default_state_by_name("minecraft:bell").unwrap());

    assert_eq!(poi.count_in_range(BlockPos::new(0, -60, 0), 16), 3);
    assert_eq!(
        poi.find_nearest(BlockPos::new(0, -60, 0), 16, |t| t == PoiType::JobLibrarian),
        Some(job_pos)
    );

    let v_sp = lookup_mob_species("villager").unwrap();
    let mut villager = MobState::new(30, Uuid::new_v4(), Vec3::new(0.5, -60.0, 0.5), v_sp, 7);
    let out = villager.tick(&chunks, &mut poi, 4000, &[], &[]);
    assert_eq!(villager.villager_profession, "minecraft:librarian");
    assert_eq!(out.claimed_poi, Some((job_pos, "minecraft:librarian")));
    assert_eq!(villager.brain.memories.home, Some(bed_pos));

    // Raid progression
    let bossbars = SharedBossBars::default();
    let mut raid = Raid::new(1, BlockPos::new(0, -60, 0), 1, &bossbars);
    let mut next_id = 1000;
    let mut alloc_id = || {
        next_id += 1;
        next_id
    };
    let mut wave1 = Vec::new();
    for _ in 0..70 {
        let spawned = raid.tick(&[], &bossbars, &mut alloc_id);
        if !spawned.is_empty() {
            wave1 = spawned;
            break;
        }
    }
    assert_eq!(raid.wave, 1);
    assert!(!wave1.is_empty());

    // Kill all waves -> Victory
    for _ in 0..(raid.max_waves + 2) {
        for _ in 0..110 {
            let _ = raid.tick(&[], &bossbars, &mut alloc_id);
            if raid.status == RaidStatus::Victory {
                break;
            }
        }
        if raid.status == RaidStatus::Victory {
            break;
        }
    }
    assert_eq!(raid.status, RaidStatus::Victory);
}

#[test]
fn natural_spawner_respects_light_distance_and_gamerule() {
    let chunks = make_flat_chunks();
    let mut spawner = NaturalSpawner::new(12345);
    let owned: Vec<ChunkPos> = (-2..=2)
        .flat_map(|cx| (-2..=2).map(move |cz| ChunkPos::new(cx, cz)))
        .collect();
    let players = vec![Vec3::new(0.5, -60.0, 0.5)];
    let mut next_id = 500;
    let mut alloc_id = || {
        next_id += 1;
        next_id
    };

    // Disabled gamerule spawns nothing
    for _ in 0..40 {
        let spawned =
            spawner.tick_spawn(&chunks, &owned, &players, &[], 18000, false, &mut alloc_id);
        assert!(spawned.is_empty());
    }

    // Enabled at night spawns monsters between 24 and 128 blocks
    let mut night_mobs = Vec::new();
    for _ in 0..200 {
        let spawned =
            spawner.tick_spawn(&chunks, &owned, &players, &[], 18000, true, &mut alloc_id);
        night_mobs.extend(spawned);
    }
    assert!(
        !night_mobs.is_empty(),
        "expected natural monster spawn at night"
    );
    for m in &night_mobs {
        assert_eq!(m.species.category, MobCategory::Monster);
        let d2 = m.living.entity.pos.distance_to_sqr(&players[0]);
        assert!((24.0 * 24.0..=128.0 * 128.0).contains(&d2));
        assert!(!should_despawn(m, &players));
    }

    // Move player far away -> non-persistent mob should despawn
    assert!(should_despawn(
        &night_mobs[0],
        &[Vec3::new(500.0, -60.0, 500.0)]
    ));
}

#[test]
fn pathfinder_walks_bottom_slabs_carpets_and_blocks_wide_mob_in_1x_gap() {
    use lux_game::runtime::chunk_store::ChunkBlockReader;
    use lux_game::world::level::block_state_props::with_state_property;

    let chunks = make_flat_chunks();
    let stone = default_state_by_name("minecraft:stone").unwrap();
    let bottom_slab = with_state_property(
        default_state_by_name("minecraft:oak_slab").unwrap(),
        "type",
        "bottom",
    )
    .unwrap();
    let carpet = default_state_by_name("minecraft:white_carpet").unwrap();

    // Place bottom slabs along (x in 1..=3, y = -60, z = 0) and carpet on top of stone along (x in 1..=3, y = -60, z = 4)
    for x in 1..=3 {
        chunks.set_block_and_relight(BlockPos::new(x, -60, 0), bottom_slab);
        chunks.set_block_and_relight(BlockPos::new(x, -60, 4), carpet);
    }

    let pf = PathFinder::default();
    let mut reader = ChunkBlockReader::new(&chunks);
    let slab_path = pf
        .find_path_sized_with_reader(
            &mut reader,
            BlockPos::new(0, -60, 0),
            BlockPos::new(4, -60, 0),
            0.6,
            1.95,
            true,
            true,
            0,
        )
        .expect("path across bottom slabs");
    assert!(slab_path.reaches_target, "must traverse bottom slabs");

    let carpet_path = pf
        .find_path_sized_with_reader(
            &mut reader,
            BlockPos::new(0, -60, 4),
            BlockPos::new(4, -60, 4),
            0.6,
            1.95,
            true,
            true,
            0,
        )
        .expect("path across carpet");
    assert!(carpet_path.reaches_target, "must traverse carpets");

    // 3-high wall along x = 8 spanning loaded chunks (z in -30..=30) with strictly a 1-block gap at z = 0:
    // wide mob (width=1.4) cannot squeeze through the 1-block gap!
    for z in -30..=30 {
        if z == 0 {
            continue;
        }
        for y in -60..=-58 {
            chunks.set_block_and_relight(BlockPos::new(8, y, z), stone);
        }
    }
    let mut reader = ChunkBlockReader::new(&chunks);
    let wide_path = pf.find_path_sized_with_reader(
        &mut reader,
        BlockPos::new(6, -60, 0),
        BlockPos::new(10, -60, 0),
        1.4,
        0.9,
        true,
        true,
        0,
    );
    assert!(
        wide_path
            .as_ref()
            .is_none_or(|p| !p.nodes.contains(&BlockPos::new(8, -60, 0)) && !p.reaches_target),
        "1.4-wide mob must NOT squeeze through 1-block gap at (8,-60,0): {wide_path:?}"
    );
}
