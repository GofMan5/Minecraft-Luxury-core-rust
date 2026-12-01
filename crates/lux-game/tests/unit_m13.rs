use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use lux_core::GameProfile;
use lux_core::uuid_util::create_offline_player_uuid;
use lux_game::server::crash_report::CrashReport;
use lux_game::server::minecraft_server::{MinecraftServer, ServerConfig};
use lux_game::server::network::signed_chat::{ChatValidationResult, SignedChatState};
use lux_game::server::packs::vanilla_pack::VanillaPack;
use lux_game::server::players::admin_lists::AdminListsState;
use lux_protocol::packets::play::ChatSessionUpdate;
use lux_protocol::types::ChatSessionData;
use uuid::Uuid;

#[test]
fn admin_lists_persist_and_enforce_login_checks() {
    let dir = std::env::temp_dir().join(format!("lux_m13_admin_{}", Uuid::new_v4()));
    let _ = std::fs::remove_dir_all(&dir);
    let world_dir = dir.join("world");
    std::fs::create_dir_all(&world_dir).unwrap();

    let cfg = ServerConfig {
        world_dir: Some(world_dir),
        white_list: true,
        enforce_whitelist: true,
        ..Default::default()
    };
    let pack = VanillaPack::builtin_minimal();
    let mut srv = MinecraftServer::new(cfg, pack);

    let alice_uuid = create_offline_player_uuid("Alice");
    let alice = GameProfile::new(alice_uuid, "Alice");
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 40000);

    // 1. Not whitelisted -> rejected
    assert!(srv.verify_login(&alice, addr).is_err());

    // 2. /whitelist add Alice -> allowed & recorded in usercache.json
    let _ = srv.execute_console_command("whitelist add Alice");
    assert!(srv.verify_login(&alice, addr).is_ok());
    assert!(dir.join("whitelist.json").is_file());
    assert!(dir.join("usercache.json").is_file());

    // 3. /ban Alice Griefing -> rejected
    let _ = srv.execute_console_command("ban Alice Griefing");
    assert!(srv.verify_login(&alice, addr).is_err());
    assert!(dir.join("banned-players.json").is_file());

    // 4. Reload AdminListsState from disk -> ban & whitelist survive
    let reloaded = AdminListsState::new(Some(dir.clone()), &[], true, true);
    assert!(reloaded.user_bans.contains_key(&alice_uuid));
    assert!(reloaded.whitelist.contains_key(&alice_uuid));

    // 5. /pardon Alice & /ban-ip 127.0.0.1
    let _ = srv.execute_console_command("pardon Alice");
    assert!(srv.verify_login(&alice, addr).is_ok());
    let _ = srv.execute_console_command("ban-ip 127.0.0.1 TestBan");
    assert!(srv.verify_login(&alice, addr).is_err());
    let _ = srv.execute_console_command("pardon-ip 127.0.0.1");
    assert!(srv.verify_login(&alice, addr).is_ok());

    // 6. /op Alice & /deop Alice
    let _ = srv.execute_console_command("op Alice");
    assert_eq!(srv.admin.read().op_level(&alice_uuid), 4);
    let _ = srv.execute_console_command("deop Alice");
    assert_eq!(srv.admin.read().op_level(&alice_uuid), 0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn signed_chat_enforces_secure_profile_and_session_chain() {
    let mut chat = SignedChatState::new(true);
    let u = Uuid::new_v4();
    // Missing signature with enforce-secure-profile=true is rejected
    assert_eq!(
        chat.validate_chat_packet(&u, false, 0),
        ChatValidationResult::Rejected("multiplayer.disconnect.unsigned_chat")
    );

    chat.update_session(
        u,
        &ChatSessionUpdate {
            session: ChatSessionData {
                session_id: Uuid::new_v4(),
                expires_at: 9_999_999_999_000,
                public_key: vec![1, 2, 3, 4].into(),
                key_signature: vec![5, 6].into(),
            },
        },
    );
    assert_eq!(
        chat.validate_chat_packet(&u, true, 0),
        ChatValidationResult::Accepted { signed: true }
    );
    chat.ack_offset(&u, 2);
    assert_eq!(chat.sessions.get(&u).unwrap().last_acknowledged_offset, 2);
    assert_eq!(chat.sessions.get(&u).unwrap().last_message_index, 0);
}

#[test]
fn crash_report_writes_vanilla_format() {
    let dir = std::env::temp_dir().join(format!("lux_m13_crash_{}", Uuid::new_v4()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut r = CrashReport::new("Watching Server", "Tick stalled 61000 ms");
    r.add_section("Watchdog", "Test section");
    let path = r.save_to_dir(&dir).unwrap();
    let txt = std::fs::read_to_string(&path).unwrap();
    assert!(txt.contains("Minecraft Crash Report"));
    assert!(txt.contains("Minecraft Version: 26.3"));
    assert!(txt.contains("DataVersion: 5023"));
    assert!(txt.contains("Watching Server"));
    let _ = std::fs::remove_dir_all(&dir);
}
