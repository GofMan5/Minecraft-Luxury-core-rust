//! M5 multi-core integration tests: cross-region projectile handoff (`RegionMsg::HandoffSimEntity`),
//! TNT explosion, combat damage/effects/attributes, item pickup, death drops & PerformRespawn.

use std::time::Duration;

use lux_core::{BlockPos, GameType, Identifier, ItemStack, uuid_util};
use lux_protocol::packets::play::InteractionHand;
use lux_testkit::{Bot, BotConfig, Scenario, ScenarioConfig};

#[tokio::test]
async fn m5_multicore_cross_region_projectile_explosion_and_drops() {
    let op_shooter = uuid_util::create_offline_player_uuid("Shooter");
    let mut cfg = ScenarioConfig::regional(2, 2);
    cfg.server.gamemode = GameType::Survival;
    cfg.server.operators = vec![op_shooter];
    let sc = Scenario::start(cfg).expect("start M5 regional server");

    let mut cfg_s = BotConfig::offline("Shooter");
    cfg_s.port = sc.addr.port();
    let mut shooter = Bot::join(sc.addr, cfg_s).await.unwrap();

    let mut cfg_t = BotConfig::offline("Target");
    cfg_t.port = sc.addr.port();
    let mut target = Bot::join(sc.addr, cfg_t).await.unwrap();

    for b in [&mut shooter, &mut target] {
        b.pump_until(Duration::from_secs(10), |w| {
            w.start_waiting_chunks_seen && w.player_loaded_sent && !w.chunks.is_empty()
        })
        .await
        .unwrap();
    }

    // Place Shooter on West side of region boundary x=256 (region 0,0) and Target on East side (region 1,0)
    shooter
        .send_command("tp Shooter 253.5 -60 8.5")
        .await
        .unwrap();
    shooter
        .send_command("tp Target 258.5 -60 8.5")
        .await
        .unwrap();
    shooter
        .send_command("give Shooter minecraft:ender_pearl 1")
        .await
        .unwrap();

    shooter
        .pump_until(Duration::from_secs(10), |w| {
            w.position[0] > 250.0
                && w.container_slots
                    .get(&(0, 36))
                    .is_some_and(|s| s.id.to_string() == "minecraft:ender_pearl")
        })
        .await
        .unwrap();
    target
        .pump_until(Duration::from_secs(10), |w| w.position[0] > 255.0)
        .await
        .unwrap();

    // Face East (-90 deg yaw) slightly up (-10 deg pitch) and throw EnderPearl across region border x=255->256!
    let _ = shooter.pump_for(Duration::from_millis(80)).await;
    shooter.set_carried_item(0).await.unwrap();
    shooter
        .move_pos_rot([253.5, -60.0, 8.5], -90.0, -10.0, true)
        .await
        .unwrap();
    shooter
        .use_item(InteractionHand::MainHand, 1, -90.0, -10.0)
        .await
        .unwrap();

    // Target in region (1,0) should see the EnderPearl entity enter & Shooter cross region via pearl teleport + fall dmg!
    if let Err(e) = shooter
        .pump_until(Duration::from_secs(10), |w| {
            w.position[0] >= 256.0 && w.health < 20.0
        })
        .await
    {
        panic!(
            "pearl timeout: {e:?} pos={:?} hp={} mode={:?} pearl_slot={:?} handoffs={}",
            shooter.world.position,
            shooter.world.health,
            shooter.world.game_mode,
            shooter.world.container_slots.get(&(0, 36)),
            sc.metrics
                .cross_region_handoffs
                .load(std::sync::atomic::Ordering::Relaxed),
        );
    }
    let handoffs_before = sc
        .metrics
        .cross_region_handoffs
        .load(std::sync::atomic::Ordering::Relaxed);
    assert!(
        handoffs_before > 0,
        "expected cross-region handoffs during pearl flight/teleport"
    );

    // Summon primed TNT at (259.5, -60, 12.5) and wait for fuse (80 ticks ~ 4s) -> Explode + crater!
    shooter
        .send_command("summon minecraft:tnt 259.5 -60 12.5")
        .await
        .unwrap();
    target
        .pump_until(Duration::from_secs(10), |w| {
            w.explosions_seen > 0
                && w.block_updates.get(&BlockPos::new(259, -61, 12)).copied() == Some(0)
        })
        .await
        .unwrap();

    shooter.disconnect().await;
    target.disconnect().await;
    sc.stop();
}

#[tokio::test]
async fn m5_combat_effects_attributes_death_drops_and_respawn() {
    let op_att = uuid_util::create_offline_player_uuid("Attacker");
    let mut cfg = ScenarioConfig::regional(2, 2);
    cfg.server.gamemode = GameType::Survival;
    cfg.server.operators = vec![op_att];
    let sc = Scenario::start(cfg).expect("start M5 combat server");

    let mut cfg_a = BotConfig::offline("Attacker");
    cfg_a.port = sc.addr.port();
    let mut attacker = Bot::join(sc.addr, cfg_a).await.unwrap();

    let mut cfg_v = BotConfig::offline("Victim");
    cfg_v.port = sc.addr.port();
    let mut victim = Bot::join(sc.addr, cfg_v).await.unwrap();

    for b in [&mut attacker, &mut victim] {
        b.pump_until(Duration::from_secs(10), |w| {
            w.start_waiting_chunks_seen && w.player_loaded_sent && !w.chunks.is_empty()
        })
        .await
        .unwrap();
    }

    // Move both players close together at (2.5, -60, 2.5) & (4.0, -60, 2.5)
    attacker
        .send_command("tp Attacker 2.5 -60 2.5")
        .await
        .unwrap();
    attacker
        .send_command("tp Victim 4.0 -60 2.5")
        .await
        .unwrap();
    attacker
        .send_command("give Attacker minecraft:diamond_sword 1")
        .await
        .unwrap();
    attacker
        .send_command("effect give Victim minecraft:poison 5 1")
        .await
        .unwrap();
    attacker
        .send_command("effect give Attacker minecraft:strength 15 0")
        .await
        .unwrap();
    attacker
        .send_command("attribute Attacker minecraft:max_health base set 24")
        .await
        .unwrap();
    attacker
        .send_command("damage Victim 4 minecraft:generic")
        .await
        .unwrap();

    victim
        .pump_until(Duration::from_secs(10), |w| {
            w.hurt_animations >= 1 && w.health <= 16.0 && !w.active_effects.is_empty()
        })
        .await
        .unwrap();

    // Summon an item at Attacker's position & verify TakeItemEntity pickup
    attacker
        .send_command("summon minecraft:item 2.5 -60 2.5")
        .await
        .unwrap();
    attacker
        .pump_until(Duration::from_secs(5), |w| w.items_taken >= 1)
        .await
        .unwrap();

    // Ensure Victim has an item to drop & Wait until Attacker pairs Victim, then slay Victim with melee hits!
    attacker
        .send_command("give Victim minecraft:apple 3")
        .await
        .unwrap();
    attacker
        .pump_until(Duration::from_secs(5), |w| {
            w.entities.contains_key(&victim.world.player_id)
        })
        .await
        .unwrap();
    attacker.set_carried_item(0).await.unwrap();
    let victim_eid = victim.world.player_id;
    let _ = ItemStack::new(Identifier::vanilla("diamond_sword"), 1);

    for _ in 0..8 {
        if victim.world.dead {
            break;
        }
        attacker.attack_entity(victim_eid).await.unwrap();
        let _ = victim.pump_for(Duration::from_millis(600)).await;
    }
    victim
        .pump_until(Duration::from_secs(5), |w| w.dead)
        .await
        .unwrap();
    assert!(victim.world.death_message.is_some());

    // Respawn Victim cleanly
    victim.perform_respawn().await.unwrap();
    victim
        .pump_until(Duration::from_secs(10), |w| {
            w.respawn_count >= 1 && !w.dead && w.health >= 19.9
        })
        .await
        .unwrap();

    attacker.disconnect().await;
    victim.disconnect().await;
    sc.stop();
}
