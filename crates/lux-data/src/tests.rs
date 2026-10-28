use crate::*;

#[test]
fn block_states_are_contiguous() {
    let mut next = 0;
    for b in blocks::BLOCKS {
        assert_eq!(b.first_state, next);
        assert!((b.first_state..b.first_state + b.state_count()).contains(&b.default_state));
        assert!(b.properties.windows(2).all(
            |w| blocks::PROPERTIES[w[0] as usize].name < blocks::PROPERTIES[w[1] as usize].name
        ));
        next += b.state_count();
    }
    assert_eq!(next, blocks::STATE_COUNT);
    assert_eq!(
        blocks::BLOCKS.len(),
        builtin_registries::BLOCK.entries.len()
    );
}

#[test]
fn state_lookup() {
    let lever = builtin_registries::BLOCK.id("minecraft:lever").unwrap() as usize;
    let b = &blocks::BLOCKS[lever];
    assert_eq!(block_of_state(b.first_state), Some(lever));
    assert_eq!(
        block_of_state(b.first_state + b.state_count() - 1),
        Some(lever)
    );
    assert_eq!(block_of_state(blocks::STATE_COUNT), None);
    let names: Vec<_> = b
        .values(b.default_state)
        .map(|(p, v)| (p.name, v))
        .collect();
    assert_eq!(names.len(), 3);
    assert!(names.contains(&("powered", "false")));
    assert_eq!(builtin_registries::BLOCK.default, Some("minecraft:air"));
    assert_eq!(blocks::BLOCKS[0].default_state, 0);
}

#[test]
fn registries_index_by_id() {
    for (i, r) in builtin_registries::ALL.iter().enumerate() {
        assert!(r.default.is_none_or(|d| r.id(d).is_some()), "{}", r.name);
        assert_eq!(
            builtin_registries::ALL
                .iter()
                .position(|x| x.name == r.name),
            Some(i)
        );
        if let Some(first) = r.entries.first() {
            assert_eq!(r.name(r.id(first).unwrap()), Some(*first));
        }
    }
    assert_eq!(builtin_registries::ITEM.name(-1), None);
    assert_eq!(synced_registries::ALL.len(), 32);
    assert_eq!(synced_registries::ALL[0].name, "minecraft:worldgen/biome");
}

#[test]
fn packet_tables() {
    use packets::*;
    assert_eq!(play::clientbound::NAMES.len(), play::clientbound::COUNT);
    assert_eq!(
        play::clientbound::NAMES[play::clientbound::LOGIN as usize],
        "minecraft:login"
    );
    assert_eq!(
        handshake::serverbound::NAMES[handshake::serverbound::INTENTION as usize],
        "minecraft:intention"
    );
    assert_eq!(
        status::serverbound::NAMES[status::serverbound::STATUS_REQUEST as usize],
        "minecraft:status_request"
    );
}

#[test]
fn entity_data() {
    use entity_data::*;
    assert_eq!(serializers::NAMES.len(), serializers::COUNT);
    // Player slots run 0..=20 through Entity, LivingEntity, Avatar, Player.
    assert_eq!(
        entity::DATA_SHARED_FLAGS_ID,
        Accessor {
            id: 0,
            serializer: serializers::BYTE
        }
    );
    assert_eq!(living_entity::DATA_HEALTH_ID.serializer, serializers::FLOAT);
    assert_eq!(player::DATA_SHOULDER_PARROT_RIGHT.id, 20);
    assert_eq!(version::PROTOCOL, 777);
}

/// Packet ids against `generated/reports/packets.json` (outside the repo).
#[test]
#[ignore = "needs LUX_VANILLA_DIR"]
fn packets_match_report() {
    let Ok(dir) = std::env::var("LUX_VANILLA_DIR") else {
        return;
    };
    let text =
        std::fs::read_to_string(std::path::Path::new(&dir).join("generated/reports/packets.json"))
            .unwrap();
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    let tables: [(&str, &str, &[&str]); 9] = [
        (
            "configuration",
            "clientbound",
            packets::configuration::clientbound::NAMES,
        ),
        (
            "configuration",
            "serverbound",
            packets::configuration::serverbound::NAMES,
        ),
        (
            "handshake",
            "serverbound",
            packets::handshake::serverbound::NAMES,
        ),
        ("login", "clientbound", packets::login::clientbound::NAMES),
        ("login", "serverbound", packets::login::serverbound::NAMES),
        ("play", "clientbound", packets::play::clientbound::NAMES),
        ("play", "serverbound", packets::play::serverbound::NAMES),
        ("status", "clientbound", packets::status::clientbound::NAMES),
        ("status", "serverbound", packets::status::serverbound::NAMES),
    ];
    let total: usize = report
        .as_object()
        .unwrap()
        .values()
        .map(|d| d.as_object().unwrap().len())
        .sum();
    assert_eq!(total, tables.len());
    for (state, dir, names) in tables {
        let m = report[state][dir].as_object().unwrap();
        assert_eq!(m.len(), names.len(), "{state}/{dir}");
        for (name, p) in m {
            assert_eq!(
                names[p["protocol_id"].as_u64().unwrap() as usize],
                name,
                "{state}/{dir}"
            );
        }
    }
}
