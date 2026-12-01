//! M11 unit tests: Nether/End portals & 1:8 scaling, EnderDragonFight (spikes, crystals,
//! boss bar, exit portal + dragon egg + gateways), SculkSensor vibration frequencies & wool
//! occlusion, WorldBorder lerp/damage, and Weather cycle.

use std::sync::Arc;

use lux_core::{BlockPos, ChunkPos, Identifier, Vec3};
use lux_game::runtime::chunk_store::ShardedChunkStore;
use lux_game::world::level::block_state_props::{
    block_name, default_state_by_name, get_state_property,
};
use lux_game::world::level::border::world_border::WorldBorder;
use lux_game::world::level::dimension::end_dragon_fight::{DragonPhase, EndDragonFight};
use lux_game::world::level::gameevent::{GameEventKind, dispatch_game_event};
use lux_game::world::level::levelgen::flat_level_source::FlatLevelSource;
use lux_game::world::level::portal::{
    NetherPortalShape, build_end_obsidian_platform, compute_portal_destination,
};
use lux_game::world::level::weather::{WeatherState, lightning_struck_mob_replacement};
use lux_game::world::scores::bossbar::SharedBossBars;

fn make_chunks() -> Arc<ShardedChunkStore> {
    let store = Arc::new(ShardedChunkStore::new(
        Arc::new(FlatLevelSource::default()),
        false,
    ));
    let _ = store.get_or_build_sync(ChunkPos::ZERO);
    store
}

#[test]
fn portal_math_and_obsidian_frame_ignition() {
    let chunks = make_chunks();
    let ow = Identifier::vanilla("overworld");
    let nether = Identifier::vanilla("the_nether");
    let end = Identifier::vanilla("the_end");

    let to_nether =
        compute_portal_destination(&ow, Vec3::new(800.0, 64.0, -400.0), &nether, 1000.0);
    assert_eq!(to_nether, Vec3::new(100.0, 64.0, -50.0));

    let back_ow = compute_portal_destination(&nether, Vec3::new(100.0, 64.0, -50.0), &ow, 1000.0);
    assert_eq!(back_ow, Vec3::new(800.0, 64.0, -400.0));

    let to_end = compute_portal_destination(&ow, Vec3::new(12.0, 64.0, 12.0), &end, 1000.0);
    assert_eq!(to_end, Vec3::new(100.5, 49.0, 0.5));

    // Build 4x5 obsidian portal frame at x=2..=5, y=-60..=-56, z=2
    let obs = default_state_by_name("minecraft:obsidian").unwrap();
    for x in 2..=5 {
        chunks.set_block_and_relight(BlockPos::new(x, -60, 2), obs);
        chunks.set_block_and_relight(BlockPos::new(x, -56, 2), obs);
    }
    for y in -59..=-57 {
        chunks.set_block_and_relight(BlockPos::new(2, y, 2), obs);
        chunks.set_block_and_relight(BlockPos::new(5, y, 2), obs);
    }

    let shape = NetherPortalShape::find_empty_frame(&chunks, BlockPos::new(3, -59, 2))
        .expect("obsidian frame should be detected");
    assert_eq!(shape.width, 2);
    assert_eq!(shape.height, 3);
    let placed = shape.fill_portal_blocks(&chunks);
    assert_eq!(placed.len(), 6);
    assert_eq!(
        block_name(chunks.get_block_state_at(BlockPos::new(3, -59, 2))),
        "minecraft:nether_portal"
    );

    build_end_obsidian_platform(&chunks);
    assert_eq!(
        block_name(chunks.get_block_state_at(BlockPos::new(100, 48, 0))),
        "minecraft:obsidian"
    );
    assert_eq!(
        block_name(chunks.get_block_state_at(BlockPos::new(100, 49, 0))),
        "minecraft:air"
    );
}

#[test]
fn ender_dragon_fight_crystals_and_victory() {
    let chunks = make_chunks();
    let bossbars = SharedBossBars::default();
    let mut fight = EndDragonFight::new(&bossbars);
    assert_eq!(fight.spikes.len(), 10);
    assert_eq!(fight.alive_crystals(), 10);

    for sp in &fight.spikes {
        sp.build(&chunks);
    }
    assert!(fight.destroy_crystal(0));
    assert_eq!(fight.alive_crystals(), 9);
    assert!(fight.dragon_health < 200.0);

    fight.tick(&[Vec3::new(0.0, 64.0, 10.0)], &bossbars);
    let xp = fight.damage_dragon(500.0, Some(&chunks), &bossbars);
    assert_eq!(xp, 12_000);
    assert!(fight.dragon_killed);
    assert_eq!(fight.phase, DragonPhase::Dying);
    assert_eq!(fight.gateways_unlocked.len(), 1);
    assert_eq!(
        block_name(chunks.get_block_state_at(BlockPos::new(0, 69, 0))),
        "minecraft:dragon_egg"
    );
    assert_eq!(
        block_name(chunks.get_block_state_at(BlockPos::new(1, 64, 0))),
        "minecraft:end_portal"
    );
}

#[test]
fn sculk_vibration_frequency_and_wool_occlusion() {
    let chunks = make_chunks();
    let sensor = default_state_by_name("minecraft:sculk_sensor").unwrap();
    let sensor_pos = BlockPos::new(5, -60, 5);
    chunks.set_block_and_relight(sensor_pos, sensor);

    let hits = dispatch_game_event(
        &chunks,
        Vec3::new(2.5, -59.5, 5.5),
        GameEventKind::BlockPlace,
    );
    assert_eq!(hits, vec![(sensor_pos, 13)]);
    let new_st = chunks.get_block_state_at(sensor_pos);
    assert_eq!(
        get_state_property(new_st, "sculk_sensor_phase"),
        Some("active")
    );
    assert_eq!(get_state_property(new_st, "power"), Some("13"));

    // Reset sensor & place wool wall at x=4 -> occlusion blocks Explode
    chunks.set_block_and_relight(sensor_pos, sensor);
    let wool = default_state_by_name("minecraft:white_wool").unwrap();
    for y in -61..=-58 {
        for z in 4..=6 {
            chunks.set_block_and_relight(BlockPos::new(4, y, z), wool);
        }
    }
    let blocked = dispatch_game_event(&chunks, Vec3::new(2.5, -59.5, 5.5), GameEventKind::Explode);
    assert!(blocked.is_empty(), "wool wall must occlude sculk vibration");
}

#[test]
fn world_border_and_weather_cycle() {
    let mut border = WorldBorder::default();
    border.set_size(20.0, 1000);
    border.tick_ms(1000);
    assert!((border.current_size() - 20.0).abs() < 1e-6);
    assert!(border.damage_at(5.0, 5.0) == 0.0);
    assert!(border.damage_at(20.0, 0.0) > 0.0);

    let mut weather = WeatherState::new(77);
    weather.set(true, true, 10);
    assert!(weather.raining && weather.thundering);
    assert_eq!(lightning_struck_mob_replacement("villager"), Some("witch"));
    assert_eq!(
        lightning_struck_mob_replacement("pig"),
        Some("zombified_piglin")
    );
}
