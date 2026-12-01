//! M7 unit tests: NBT paths, GameRules, Scoreboard, Teams, BossBars, Functions/Macros/Schedule,
//! EntitySelector options & completions, parser fuzz/corpus safety, and GameTest harness across
//! both `ThreadingMode::Sequential` and `ThreadingMode::Regional`.

use std::sync::Arc;

use lux_brigadier::StringReader;
use lux_core::chat::Component;
use lux_core::{BlockPos, GameType, Identifier};
use lux_game::commands::arguments::nbt_path::NbtPath;
use lux_game::commands::arguments::selector::entity_selector_parser::EntitySelectorParser;
use lux_game::commands::command_source_stack::CommandSourceStack;
use lux_game::commands::commands::Commands;
use lux_game::commands::functions::{CommandFunction, FunctionLibrary, FunctionScheduleQueue};
use lux_game::gametest;
use lux_game::runtime::region::{RegionConfig, ThreadingMode};
use lux_game::server::minecraft_server::{MinecraftServer, ServerConfig};
use lux_game::server::packs::vanilla_pack::VanillaPack;
use lux_game::world::level::gamerules::{GameRules, RuleValue};
use lux_game::world::scores::bossbar::{CustomBossBar, SharedBossBars};
use lux_game::world::scores::scoreboard::Scoreboard;
use lux_nbt::{CompoundTag, ListTag, Tag};
use lux_protocol::packets::play::{
    BossBarColor, BossBarOverlay, DisplaySlot, ObjectiveRenderType, TeamColor,
};

#[test]
fn nbt_path_get_set_insert_merge_remove() {
    let mut root_comp = CompoundTag::new();
    let mut stats = CompoundTag::new();
    stats.insert("hp", Tag::Int(20));
    root_comp.insert("stats", Tag::Compound(stats));
    let mut item_a = CompoundTag::new();
    item_a.insert("id", Tag::String("minecraft:stone".into()));
    item_a.insert("count", Tag::Int(4));
    let mut item_b = CompoundTag::new();
    item_b.insert("id", Tag::String("minecraft:diamond".into()));
    item_b.insert("count", Tag::Int(2));
    root_comp.insert(
        "items",
        Tag::List(ListTag(vec![Tag::Compound(item_a), Tag::Compound(item_b)])),
    );
    let mut root = Tag::Compound(root_comp);

    let p_hp = NbtPath::parse(&mut StringReader::new("stats.hp")).unwrap();
    assert_eq!(p_hp.get(&root), vec![Tag::Int(20)]);
    assert_eq!(p_hp.set(&mut root, &Tag::Int(30)).unwrap(), 1);
    assert_eq!(p_hp.get(&root), vec![Tag::Int(30)]);

    let p_last = NbtPath::parse(&mut StringReader::new("items[-1].count")).unwrap();
    assert_eq!(p_last.get(&root), vec![Tag::Int(2)]);

    let p_match = NbtPath::parse(&mut StringReader::new(
        "items[{id:\"minecraft:diamond\"}].count",
    ))
    .unwrap();
    assert_eq!(p_match.get(&root), vec![Tag::Int(2)]);

    let p_all = NbtPath::parse(&mut StringReader::new("items[].id")).unwrap();
    assert_eq!(p_all.get(&root).len(), 2);

    let p_list = NbtPath::parse(&mut StringReader::new("items")).unwrap();
    let mut item_c = CompoundTag::new();
    item_c.insert("id", Tag::String("minecraft:iron_ingot".into()));
    assert_eq!(
        p_list
            .insert(1, &mut root, &[Tag::Compound(item_c)])
            .unwrap(),
        1
    );
    assert_eq!(p_all.get(&root).len(), 3);

    assert_eq!(p_hp.remove(&mut root), 1);
    assert!(p_hp.get(&root).is_empty());
}

#[test]
fn gamerules_scoreboard_teams_bossbars_and_functions() {
    let mut gr = GameRules::new();
    assert!(gr.get_bool("advance_time"));
    assert_eq!(gr.get_int("random_tick_speed"), 3);
    assert!(matches!(
        gr.set_from_str("keep_inventory", "true"),
        Ok(RuleValue::Bool(true))
    ));
    assert!(gr.set_from_str("random_tick_speed", "-5").is_err());
    assert!(!gr.wire_entries().is_empty());

    let mut sb = Scoreboard::default();
    let _ = sb
        .add_objective(
            "pts".into(),
            "dummy".into(),
            Component::literal("Points"),
            ObjectiveRenderType::Integer,
        )
        .unwrap();
    let _ = sb
        .set_display_objective(DisplaySlot::Sidebar, Some("pts"))
        .unwrap();
    let _ = sb.set_score("Alice", "pts", 10).unwrap();
    let _ = sb.set_score("Bob", "pts", 4).unwrap();
    assert_eq!(sb.get_score("Alice", "pts"), Some(10));
    let pkt = sb.reset_score("Bob", Some("pts"));
    assert_eq!(pkt.owner, "Bob");
    assert_eq!(sb.get_score("Bob", "pts"), None);

    let _ = sb.add_team("gold".into()).unwrap();
    if let Some(t) = sb.get_team_mut("gold") {
        t.color = Some(TeamColor::Gold);
    }
    let _ = sb.add_player_to_team("Alice", "gold").unwrap();
    assert_eq!(sb.get_player_team("Alice"), Some("gold"));

    let bb = SharedBossBars::default();
    {
        let mut mgr = bb.inner.write().unwrap();
        let _ = mgr
            .add(
                Identifier::parse("lux:event").unwrap(),
                Component::literal("Event"),
            )
            .unwrap();
        let bar = mgr.get_mut("lux:event").unwrap();
        bar.max = 200;
        bar.value = 100;
        bar.color = BossBarColor::Purple;
        bar.overlay = BossBarOverlay::Notched10;
        assert!((bar.progress() - 0.5).abs() < 1e-5);
        assert_eq!(
            CustomBossBar::new(Identifier::vanilla("x"), Component::empty()).value,
            0
        );
    }

    // Function continuation lines + `$()` macro expansion + scheduling
    let raw_fn = r#"
# comment
say line one \
  continued
$scoreboard players set $(player) pts $(val)
"#;
    let func = CommandFunction::compile(Identifier::parse("lux:test").unwrap(), raw_fn).unwrap();
    assert!(func.has_macros);
    assert!(func.instantiate(None).is_err());
    let mut args = CompoundTag::new();
    args.insert("player", Tag::String("Alice".into()));
    args.insert("val", Tag::Int(99));
    let lines = func.instantiate(Some(&args)).unwrap();
    assert_eq!(
        lines,
        vec![
            "say line one continued".to_string(),
            "scoreboard players set Alice pts 99".to_string(),
        ]
    );

    let mut lib = FunctionLibrary::default();
    let tag_id = Identifier::vanilla("load");
    lib.register_function(func);
    lib.add_to_tag(&tag_id, Identifier::parse("lux:test").unwrap());
    assert_eq!(lib.get_tag(&tag_id).len(), 1);

    let mut sched = FunctionScheduleQueue::default();
    sched.schedule("lux:a".into(), false, 15, true);
    sched.schedule("lux:b".into(), false, 10, true);
    sched.schedule("lux:a".into(), false, 20, true); // replace=true removes tick 15
    assert!(sched.pop_due(14).len() == 1); // only lux:b@10
    assert_eq!(sched.pop_due(25).len(), 1); // lux:a@20
}

#[test]
fn entity_selector_parser_all_options_and_suggestions() {
    let mut reader = StringReader::new(
        "@e[type=player,distance=..100,dx=20,dy=10,dz=20,tag=vip,gamemode=survival,level=5..20,limit=2,sort=nearest]",
    );
    let sel = EntitySelectorParser::parse(&mut reader, false).unwrap();
    assert_eq!(sel.max_results, 2);
    assert_eq!(sel.opts.tags.len(), 1);
    assert_eq!(sel.opts.tags[0].value, "vip");
    assert!(!sel.opts.tags[0].negated);
    assert_eq!(sel.opts.gamemodes.len(), 1);
    assert_eq!(sel.opts.gamemodes[0].value, GameType::Survival);
    assert!(!sel.opts.gamemodes[0].negated);

    assert!(EntitySelectorParser::parse(&mut StringReader::new("@e[limit=0]"), false).is_err());
    assert!(EntitySelectorParser::parse(&mut StringReader::new("@e[distance=-5]"), false).is_err());
    assert!(EntitySelectorParser::parse(&mut StringReader::new("@e[bogus=1]"), false).is_err());

    let cmds = Commands::new();
    let src = CommandSourceStack::dummy_for_permission(4);
    let root_sugg = cmds.suggestions(&src, "/score");
    assert!(
        root_sugg
            .get_list()
            .iter()
            .any(|s| s.get_text() == "scoreboard")
    );

    let sel_sugg = cmds.suggestions(&src, "/tp @e[di");
    assert!(
        sel_sugg
            .get_list()
            .iter()
            .any(|s| s.get_text() == "distance="),
        "expected distance= selector option completion, got {:?}",
        sel_sugg
            .get_list()
            .iter()
            .map(|s| s.get_text())
            .collect::<Vec<_>>()
    );
}

#[test]
fn parser_corpus_and_fuzz_never_panics() {
    let cmds = Commands::new();
    let src = CommandSourceStack::dummy_for_permission(4);
    let corpus = [
        "",
        "/",
        "unknowncommand arg1 arg2",
        "scoreboard objectives add x dummy {\"text\":\"hi\"}",
        "scoreboard objectives modify x displayname 'hello'",
        "scoreboard players operation @a x >< * y",
        "team modify missing_team collisionRule pushOwnTeam",
        "bossbar set minecraft:bar players @e[tag=!skip,distance=1..10]",
        "execute as @e[type=pig,scores={a=1..}] at @s anchored eyes facing ^ ^1 ^2 align xyz if block ~ ~-1 ~ stone store result storage lux:test x double -1.5 run seed",
        "execute if blocks 0 0 0 1 1 1 2 2 2 masked run time query day",
        "execute on vehicle run kill @s",
        "data modify storage lux:t arr insert -1 value {k:[1,2,3]}",
        "data merge block ~ ~ ~ {CustomName:'{\"text\":\"Chest\"}'}",
        "gamerule random_tick_speed 9999999999999",
        "function #minecraft:tick {x:1b,y:\"str\"}",
        "schedule function lux:fn 5d append",
        "return run execute if entity @p",
        "@e[scores={foo=..},nbt={Tags:[\"a\",]},x=1,y=2,z=3]",
        "@a[sort=invalid",
        "items[{a:{b:[{c:1}]}}].foo[-999]",
        "{{{broken...snbt",
    ];
    for input in corpus {
        let _ = cmds.perform_command(src.clone(), input);
        let _ = cmds.suggestions(&src, input);
        let _ = EntitySelectorParser::parse(&mut StringReader::new(input), false);
        let _ = NbtPath::parse(&mut StringReader::new(input));
    }

    // Deterministic mutation fuzzing across grammar boundaries
    let alphabet = b"abcdefghijklmnopqrstuvwxyz0123456789_:/.,=[]{}!@~^ \"'-+\\$()";
    let mut seed = 0x1234_5678_9ABC_DEF0u64;
    for _ in 0..400 {
        let len = (seed % 48) as usize + 1;
        let mut s = String::with_capacity(len);
        for _ in 0..len {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let idx = ((seed >> 32) as usize) % alphabet.len();
            s.push(alphabet[idx] as char);
        }
        let _ = cmds.perform_command(src.clone(), &s);
        let _ = cmds.suggestions(&src, &s);
        let _ = EntitySelectorParser::parse(&mut StringReader::new(&s), false);
        let _ = NbtPath::parse(&mut StringReader::new(&s));
    }
}

#[test]
fn gametest_suite_runs_in_sequential_and_regional() {
    for mode in [ThreadingMode::Sequential, ThreadingMode::Regional] {
        let cfg = ServerConfig {
            threading: RegionConfig {
                region_shift: 4,
                mode,
                tick_threads: if matches!(mode, ThreadingMode::Regional) {
                    2
                } else {
                    1
                },
                compute_threads: if matches!(mode, ThreadingMode::Regional) {
                    2
                } else {
                    0
                },
            },
            ..Default::default()
        };
        let mut srv = MinecraftServer::new(cfg, VanillaPack::builtin_minimal());
        let rt: Arc<_> = srv.command_runtime_arc();
        let reports = gametest::run_tests(rt, BlockPos::new(0, 64, 0));
        assert!(!reports.is_empty());
        for rep in &reports {
            assert!(
                rep.passed,
                "GameTest '{}' failed in mode {mode:?}: {:?}",
                rep.name, rep.error
            );
        }
        srv.save_and_close();
    }
}
