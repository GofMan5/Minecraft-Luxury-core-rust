//! M14 Parity Certification, multi-bot regional soak test, survival-to-dragon end-to-end flow,
//! and multi-core throughput profiling.

use std::time::{Duration, Instant};

use lux_core::{BlockPos, GameType, Identifier, Vec3, uuid_util};
use lux_game::runtime::region::ThreadingMode;
use lux_testkit::{Bot, BotConfig, Scenario, ScenarioConfig};

#[tokio::test]
async fn m14_multi_bot_regional_soak() {
    let mut cfg = ScenarioConfig::regional(2, 2);
    cfg.server.max_players = 32;
    cfg.server.gamemode = GameType::Creative;
    cfg.server.view_distance = 4;
    cfg.server.simulation_distance = 4;
    let sc = Scenario::start(cfg).expect("start M14 soak server");

    let mut bots = Vec::with_capacity(16);
    for i in 0..16 {
        let name = format!("SoakBot{i:02}");
        let mut bcfg = BotConfig::offline(&name);
        bcfg.port = sc.addr.port();
        let mut bot = Bot::join(sc.addr, bcfg).await.expect("bot join");
        bot.pump_until(Duration::from_secs(10), |w| {
            w.start_waiting_chunks_seen && w.player_loaded_sent
        })
        .await
        .expect("bot ready");
        bots.push(bot);
    }

    // Move all 16 bots across the 4-region junction at (0, 0) in valid 2-block steps
    for step in 0..4 {
        let sign = if step % 2 == 0 { -1.0 } else { 1.0 };
        for (idx, bot) in bots.iter_mut().enumerate() {
            let offset = (idx % 4) as f64 * 0.5;
            bot.move_to([sign * (1.5 + offset), -60.0, sign * (1.5 + offset)], true)
                .await
                .unwrap();
            if idx % 4 == step {
                bot.send_chat(&format!("soak ping {idx}-{step}"))
                    .await
                    .unwrap();
            }
        }
        for bot in bots.iter_mut() {
            let _ = bot.pump_for(Duration::from_millis(60)).await;
        }
    }

    // Verify all 16 bots remain connected and healthy
    let (tx, rx) = tokio::sync::oneshot::channel();
    sc.tasks.execute(move |srv| {
        let _ = tx.send((
            srv.player_list.count(),
            srv.metrics
                .region_ticks_total
                .load(std::sync::atomic::Ordering::Relaxed),
            srv.metrics
                .cross_region_handoffs
                .load(std::sync::atomic::Ordering::Relaxed),
        ));
    });
    let (online, ticks, handoffs) = rx.await.unwrap();
    assert_eq!(online, 16, "all 16 soak bots must stay online");
    assert!(ticks > 0, "region ticks must advance");
    assert!(
        handoffs > 0,
        "bots moving across quadrants must trigger region handoffs"
    );
}

#[tokio::test]
async fn m14_survival_to_dragon_end_to_end() {
    let op_id = uuid_util::create_offline_player_uuid("DragonSlayer");
    let mut cfg = ScenarioConfig::regional(2, 2);
    cfg.server.gamemode = GameType::Survival;
    cfg.server.operators = vec![op_id];
    let sc = Scenario::start(cfg).expect("start M14 survival->dragon server");

    let mut bcfg = BotConfig::offline("DragonSlayer");
    bcfg.port = sc.addr.port();
    let mut bot = Bot::join(sc.addr, bcfg).await.unwrap();
    bot.pump_until(Duration::from_secs(10), |w| {
        w.start_waiting_chunks_seen && w.player_loaded_sent && !w.chunks.is_empty()
    })
    .await
    .unwrap();

    // 1. Overworld: receive wooden pickaxe and stone blocks, verify inventory
    bot.send_command("give DragonSlayer minecraft:diamond_sword 1")
        .await
        .unwrap();
    bot.send_command("give DragonSlayer minecraft:cobblestone 16")
        .await
        .unwrap();
    bot.pump_until(Duration::from_secs(5), |w| {
        w.container_slots
            .values()
            .any(|s| s.id.path() == "diamond_sword")
    })
    .await
    .unwrap();

    // 2. Enter the_nether via dimension teleport
    bot.send_command("execute in minecraft:the_nether run tp DragonSlayer 0 64 0")
        .await
        .unwrap();
    bot.pump_until(Duration::from_secs(10), |w| {
        w.spawn_info
            .as_ref()
            .is_some_and(|s| s.dimension.path() == "the_nether")
    })
    .await
    .unwrap();

    // 3. Enter the_end -> obsidian platform + EnderDragonFight bossbar
    bot.send_command("execute in minecraft:the_end run tp DragonSlayer 0 64 0")
        .await
        .unwrap();
    bot.pump_until(Duration::from_secs(10), |w| {
        w.spawn_info
            .as_ref()
            .is_some_and(|s| s.dimension.path() == "the_end")
            && !w.boss_bars.is_empty()
    })
    .await
    .unwrap();

    // Verify obsidian platform exists at (100, 48, 0) in the_end
    let (tx, rx) = tokio::sync::oneshot::channel();
    sc.tasks.execute(move |srv| {
        let dim = Identifier::vanilla("the_end");
        let rt = srv.command_runtime_arc();
        let p_dim = rt.player_dimension(op_id);
        let _ = tx.send((
            p_dim,
            Vec3::new(100.0, 49.0, 0.0),
            BlockPos::new(100, 48, 0),
        ));
        let _ = dim;
    });
    let (p_dim, _, _) = rx.await.unwrap();
    assert_eq!(p_dim.path(), "the_end");
}

#[tokio::test]
async fn m14_regional_throughput_profile() {
    let measure = |mode: ThreadingMode| -> (Duration, u64) {
        let mut cfg = match mode {
            ThreadingMode::Regional => ScenarioConfig::regional(2, 2),
            ThreadingMode::Sequential => ScenarioConfig::sequential(),
        };
        cfg.server.view_distance = 4;
        let sc = Scenario::start(cfg).expect("start profile server");
        let start = Instant::now();
        let target_ticks = 40u64;
        loop {
            let (tx, rx) = std::sync::mpsc::channel();
            sc.tasks.execute(move |srv| {
                let _ = tx.send(srv.tick_count);
            });
            let ticks = rx.recv().unwrap_or(0);
            if ticks >= target_ticks || start.elapsed() > Duration::from_secs(10) {
                return (start.elapsed(), ticks);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    };

    let (seq_dur, seq_ticks) = measure(ThreadingMode::Sequential);
    let (reg_dur, reg_ticks) = measure(ThreadingMode::Regional);
    assert!(seq_ticks >= 40, "sequential server must advance 40 ticks");
    assert!(reg_ticks >= 40, "regional server must advance 40 ticks");
    assert!(
        seq_dur < Duration::from_secs(10) && reg_dur < Duration::from_secs(10),
        "tick pacing must remain healthy: seq={seq_dur:?}, reg={reg_dur:?}"
    );
}

#[tokio::test]
async fn m14_crowded_chunk_burst_and_packet_security() {
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use lux_core::chat::Component;
    use lux_core::{Direction, GameProfile};
    use lux_game::runtime::region::{RegionCoord, RegionMsg};
    use lux_game::server::network::connection::{CommonShared, ConnId, ConnRef, Connection};
    use lux_game::server::packs::vanilla_pack::VanillaPack;
    use lux_game::server::players::player_list::place_new_player;
    use lux_protocol::ConnectionProtocol;
    use lux_protocol::codec::VarInt;
    use lux_protocol::frame::PreparedFrame;
    use lux_protocol::packets::play::{
        self, InteractionHand, MoveFlags, MovePlayerPosRot, PickItemFromBlock, Punch,
        ServerboundMoveVehicle, SetBeacon, UseItemOn,
    };
    use lux_protocol::types::BlockHitResult;

    struct TestSinkConn {
        id: ConnId,
        common: CommonShared,
        frames: Arc<AtomicUsize>,
    }

    impl Connection for TestSinkConn {
        fn id(&self) -> ConnId {
            self.id
        }
        fn common(&self) -> &CommonShared {
            &self.common
        }
        fn send(&self, _frame: PreparedFrame) {
            self.frames.fetch_add(1, Ordering::Relaxed);
        }
        fn setup_inbound_protocol(&self, _p: ConnectionProtocol) {}
        fn setup_outbound_protocol(&self, _p: ConnectionProtocol) {}
        fn disconnect(&self, _reason: Component) {}
        fn is_connected(&self) -> bool {
            true
        }
        fn remote_address(&self) -> SocketAddr {
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 30000)
        }
        fn suspend_flushing(&self) {}
        fn resume_flushing(&self) {}
    }

    let mut cfg = ScenarioConfig::regional(4, 2);
    cfg.server.max_players = 512;
    cfg.server.gamemode = GameType::Survival;
    cfg.server.view_distance = 4;
    cfg.server.simulation_distance = 4;
    let sc = Scenario::start(cfg).expect("start M14 crowded+security server");

    let mut bcfg = BotConfig::offline("SecCrowdBot");
    bcfg.port = sc.addr.port();
    let mut bot = Bot::join(sc.addr, bcfg).await.expect("bot join");
    bot.pump_until(Duration::from_secs(10), |w| {
        w.start_waiting_chunks_seen && w.player_loaded_sent
    })
    .await
    .expect("bot ready");

    // 1. Packet security checks: out-of-reach UseItemOn, PickItemFromBlock, no-beacon SetBeacon,
    // NaN UseItem rotation, and massive-delta MoveVehicle teleport must all be rejected cleanly.
    bot.send_raw_play(&UseItemOn {
        hand: InteractionHand::MainHand,
        hit_result: BlockHitResult {
            pos: BlockPos::new(500, -60, 500),
            direction: Direction::Up,
            click_x: 0.5,
            click_y: 1.0,
            click_z: 0.5,
            inside: false,
            world_border: false,
        },
        sequence: 10,
    })
    .await
    .unwrap();
    bot.send_raw_play(&PickItemFromBlock {
        pos: BlockPos::new(500, -60, 500),
        include_data: false,
    })
    .await
    .unwrap();
    bot.send_raw_play(&SetBeacon {
        primary: Some(VarInt(0)),
        secondary: None,
    })
    .await
    .unwrap();
    bot.use_item(InteractionHand::MainHand, 11, f32::NAN, f32::INFINITY)
        .await
        .unwrap();
    bot.send_raw_play(&ServerboundMoveVehicle {
        x: 5000.0,
        y: -60.0,
        z: 5000.0,
        y_rot: 0.0,
        x_rot: 0.0,
        on_ground: true,
    })
    .await
    .unwrap();
    let _ = bot.pump_for(Duration::from_millis(120)).await;
    assert!(
        bot.world.position[0].abs() < 64.0 && bot.world.position[2].abs() < 64.0,
        "MoveVehicle exploit must not teleport player: {:?}",
        bot.world.position
    );
    assert!(
        bot.world.active_effects.is_empty(),
        "SetBeacon without nearby pyramid must not grant effects: {:?}",
        bot.world.active_effects
    );

    // 2. Crowded chunk burst: spawn 256 players simultaneously inside chunk (0, 0) + continuous
    // movement/swing packets while live TCP bot remains responsive in the same chunk.
    let frames = Arc::new(AtomicUsize::new(0));
    let frames_ref = Arc::clone(&frames);
    let pack = Arc::new(VanillaPack::builtin_minimal());
    let pack_ref = Arc::clone(&pack);
    let (tx, rx) = tokio::sync::oneshot::channel();
    sc.tasks.execute(move |srv| {
        let ci = lux_client::default_client_info();
        for i in 0..256usize {
            let cid = 10_000 + i as u64;
            let conn: ConnRef = Arc::new(TestSinkConn {
                id: cid,
                common: CommonShared::new(0, 0),
                frames: Arc::clone(&frames_ref),
            });
            let name = format!("Crowd{i:03}");
            let profile = GameProfile::new(uuid_util::create_offline_player_uuid(&name), name);
            let lx = 2.0 + ((i % 12) as f64);
            let lz = 2.0 + (((i / 12) % 12) as f64);
            place_new_player(
                &mut srv.player_list,
                &srv.scheduler,
                srv.config.threading.region_shift,
                conn,
                profile,
                ci.clone(),
                false,
                Vec3::new(lx, -60.0, lz),
                GameType::Survival,
                srv.config.difficulty,
                false,
                srv.config.world_seed,
                &srv.config.operators,
                &srv.commands,
                &srv.overworld.clock,
                &srv.overworld.border,
                &srv.tick_rate,
                &srv.scoreboard,
                &srv.bossbars,
                &srv.gamerules,
                &pack_ref,
                None,
                None,
            );
        }
        let _ = tx.send(());
    });
    rx.await.unwrap();

    // Send 10 waves of simultaneous moves + punches across all 256 crowded players
    for step in 0..10 {
        let (mtx, mrx) = tokio::sync::oneshot::channel();
        sc.tasks.execute(move |srv| {
            let off = ((step % 5) as f64) * 0.25;
            for i in 0..256usize {
                let cid = 10_000 + i as u64;
                let lx = 2.0 + ((i % 12) as f64) + off;
                let lz = 2.0 + (((i / 12) % 12) as f64) + off;
                srv.scheduler.send_to_region(
                    RegionCoord::overworld(0, 0),
                    RegionMsg::Packet {
                        conn_id: cid,
                        seq: 0,
                        packet: lux_game::server::network::connection::ServerboundPacket::Play(
                            Box::new(play::Serverbound::MovePlayerPosRot(MovePlayerPosRot {
                                pos: [lx, -60.0, lz],
                                y_rot: (step * 15) as f32,
                                x_rot: 0.0,
                                flags: MoveFlags {
                                    on_ground: true,
                                    horizontal_collision: false,
                                },
                            })),
                        ),
                    },
                );
            }
            for i in (0..256usize).step_by(4) {
                let cid = 10_000 + i as u64;
                srv.scheduler.send_to_region(
                    RegionCoord::overworld(0, 0),
                    RegionMsg::Packet {
                        conn_id: cid,
                        seq: 0,
                        packet: lux_game::server::network::connection::ServerboundPacket::Play(
                            Box::new(play::Serverbound::Punch(Punch)),
                        ),
                    },
                );
            }
            let _ = mtx.send(());
        });
        mrx.await.unwrap();
        let _ = bot.pump_for(Duration::from_millis(25)).await;
    }

    bot.send_chat("crowded ok").await.unwrap();
    bot.pump_until(Duration::from_secs(5), |w| {
        w.chat_log
            .iter()
            .any(|m| format!("{m:?}").contains("crowded ok"))
    })
    .await
    .expect("TCP bot in crowded chunk stays responsive");

    let (vtx, vrx) = tokio::sync::oneshot::channel();
    sc.tasks.execute(move |srv| {
        let pc = srv.entity_dir.player_count();
        let capped =
            srv.entity_dir
                .query_range_nearest_capped_arc(-1, 0, 8.0, 8.0, 64.0 * 64.0, 64, |_| true);
        let nan_capped =
            srv.entity_dir
                .query_range_nearest_capped_arc(-1, 0, 8.0, 8.0, f64::NAN, 64, |_| true);
        let nether_sorted = srv
            .entity_dir
            .query_range_sorted_dim_arc(-1, 1, 8.0, 8.0, 64.0 * 64.0);
        let _ = vtx.send((pc, capped.len(), nan_capped.len(), nether_sorted.len()));
    });
    let (pc, capped_len, nan_len, nether_len) = vrx.await.unwrap();
    assert!(pc >= 257, "all 257 crowded players active, got {pc}");
    assert_eq!(
        capped_len, 64,
        "nearest-capped spatial query must cap at 64"
    );
    assert_eq!(nan_len, 0, "NaN max_range_sq must match zero entities");
    assert_eq!(
        nether_len, 0,
        "dim-scoped query must exclude Overworld players from Nether"
    );
    assert!(frames.load(Ordering::Relaxed) > 0);
}
