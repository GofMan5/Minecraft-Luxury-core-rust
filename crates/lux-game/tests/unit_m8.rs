//! M8 unit tests: Loot tables, Enchanting & Anvil, Brewing Stand & NBT roundtrip,
//! Stonecutter/Smithing/RecipeBook, Trading, Stats, Advancements, and Maps.

use std::net::SocketAddr;
use std::sync::Arc;

use indexmap::IndexMap;
use lux_core::{BlockPos, GameProfile, GameType, Identifier, ItemStack, Vec3};
use lux_data::builtin_registries::{DATA_COMPONENT_TYPE, MENU, POTION};
use lux_game::advancements::{AdvancementTree, PlayerAdvancements};
use lux_game::runtime::chunk_store::ShardedChunkStore;
use lux_game::server::network::connection::{CommonShared, ConnRef, Connection};
use lux_game::stats::StatsCounter;
use lux_game::world::inventory::container_menu::{ContainerState, MenuEvalContext, OpenMenuKind};
use lux_game::world::inventory::player_inventory::PlayerInventory;
use lux_game::world::item::alchemy::{brew_mix, get_potion_id, make_potion_stack, potion_effects};
use lux_game::world::item::crafting::RecipeBook;
use lux_game::world::item::enchantment::{
    apply_enchantments_to_stack, compute_anvil_output, enchantment_slot_costs,
    read_enchantments_from_stack, select_enchantments_for_item,
};
use lux_game::world::item::trading::profession_offers;
use lux_game::world::level::block::block_entities::{
    BlockEntityDataModel, decode_item_stack_nbt, encode_item_stack_nbt,
};
use lux_game::world::level::block_state_props::default_state_by_name;
use lux_game::world::level::levelgen::flat::flat_level_generator_settings::FlatLevelGeneratorSettings;
use lux_game::world::level::levelgen::flat_level_source::FlatLevelSource;
use lux_game::world::level::saveddata::maps::SharedMapStorage;
use lux_game::world::level::storage::loot::{LootLibrary, LootParams, LootRng};
use lux_protocol::ConnectionProtocol;
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::play::ContainerClick;
use lux_protocol::types::{ContainerInput, HashedStack};
use uuid::Uuid;

struct DummyConn(CommonShared);

impl DummyConn {
    fn conn_ref() -> ConnRef {
        Arc::new(Self(CommonShared::new(0, 0)))
    }
}

impl Connection for DummyConn {
    fn id(&self) -> u64 {
        1
    }
    fn common(&self) -> &CommonShared {
        &self.0
    }
    fn send(&self, _frame: PreparedFrame) {}
    fn setup_inbound_protocol(&self, _protocol: ConnectionProtocol) {}
    fn setup_outbound_protocol(&self, _protocol: ConnectionProtocol) {}
    fn disconnect(&self, _reason: lux_core::chat::Component) {}
    fn is_connected(&self) -> bool {
        true
    }
    fn remote_address(&self) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], 0))
    }
    fn suspend_flushing(&self) {}
    fn resume_flushing(&self) {}
}

#[test]
fn loot_tables_determinism_and_fortune() {
    let lib = LootLibrary::builtin_minimal();
    let params_plain = LootParams::default();
    let mut rng1 = LootRng::seeded(12345, BlockPos::new(10, 64, -5), 0);
    let mut rng2 = LootRng::seeded(12345, BlockPos::new(10, 64, -5), 0);
    let d1 = lib.roll_table("minecraft:blocks/diamond_ore", &params_plain, &mut rng1);
    let d2 = lib.roll_table("minecraft:blocks/diamond_ore", &params_plain, &mut rng2);
    assert_eq!(d1.len(), d2.len());
    assert_eq!(d1[0].id, Identifier::vanilla("diamond"));
    assert_eq!(d1[0].count(), d2[0].count());

    let params_fort = LootParams {
        fortune_level: 3,
        ..Default::default()
    };
    let mut total_fort = 0;
    for s in 0..32 {
        let mut r = LootRng::seeded(999, BlockPos::new(s, 12, 0), s as u64);
        for st in lib.roll_table("minecraft:blocks/diamond_ore", &params_fort, &mut r) {
            total_fort += st.count();
        }
    }
    assert!(total_fort > 32, "Fortune III should increase total drops");
}

#[test]
fn enchantment_and_anvil_mechanics() {
    let mut ench_ids = IndexMap::new();
    ench_ids.insert("minecraft:sharpness".to_string(), 1);
    ench_ids.insert("minecraft:unbreaking".to_string(), 2);
    ench_ids.insert("minecraft:efficiency".to_string(), 3);
    ench_ids.insert("minecraft:protection".to_string(), 4);

    let sword = ItemStack::new(Identifier::vanilla("diamond_sword"), 1);
    let costs0 = enchantment_slot_costs(42, &sword, 0);
    let costs15 = enchantment_slot_costs(42, &sword, 15);
    assert!(costs15[2] > costs0[2]);
    assert!(costs15[2] <= 30);

    let picks = select_enchantments_for_item(42, &sword, costs15[2], false, &ench_ids);
    assert!(!picks.is_empty());

    let mut book = ItemStack::new(Identifier::vanilla("enchanted_book"), 1);
    apply_enchantments_to_stack(&mut book, &[(1, 3)]);
    let (out, xp_cost) = compute_anvil_output(&sword, &book, Some("Excalibur")).unwrap();
    assert!(xp_cost >= 3);
    let out_enchs = read_enchantments_from_stack(&out);
    assert!(out_enchs.contains(&(1, 3)));
    assert!(
        DATA_COMPONENT_TYPE
            .id("minecraft:custom_name")
            .and_then(|cid| out.components.get(cid))
            .is_some()
    );
}

#[test]
fn alchemy_brewing_stand_and_nbt_roundtrip() {
    let water = make_potion_stack("minecraft:potion", "minecraft:water");
    let nether_wart = ItemStack::new(Identifier::vanilla("nether_wart"), 1);
    let awkward = brew_mix(&water, &nether_wart).expect("water + nether_wart -> awkward");
    assert_eq!(
        POTION.name(get_potion_id(&awkward).unwrap()),
        Some("minecraft:awkward")
    );

    let sugar = ItemStack::new(Identifier::vanilla("sugar"), 1);
    let swift = brew_mix(&awkward, &sugar).expect("awkward + sugar -> swiftness");
    assert!(!potion_effects(&swift).is_empty());

    let gunpowder = ItemStack::new(Identifier::vanilla("gunpowder"), 1);
    let splash = brew_mix(&swift, &gunpowder).expect("potion + gunpowder -> splash_potion");
    assert_eq!(splash.id, Identifier::vanilla("splash_potion"));

    // NBT encode/decode roundtrip preserves PotionContents & Enchantments
    let nbt = encode_item_stack_nbt(0, &swift);
    let (_, decoded) = decode_item_stack_nbt(&nbt).unwrap();
    assert_eq!(get_potion_id(&decoded), get_potion_id(&swift));

    // BrewingStand block entity ticks 400 -> 0 and consumes fuel + updates bottle block state
    let base_st = default_state_by_name("minecraft:brewing_stand").unwrap_or(0);
    let mut stand = BlockEntityDataModel::BrewingStand {
        pos: BlockPos::new(0, 64, 0),
        items: [
            water.clone(),
            ItemStack::empty(),
            ItemStack::empty(),
            nether_wart,
            ItemStack::new(Identifier::vanilla("blaze_powder"), 1),
        ],
        brew_time: 0,
        fuel: 0,
    };
    let (new_st, finished0) = stand.tick_brewing_stand(base_st);
    assert!(!finished0);
    assert!(new_st.is_some());
    let mut finished = false;
    for _ in 0..405 {
        let (_, f) = stand.tick_brewing_stand(new_st.unwrap_or(base_st));
        if f {
            finished = true;
            break;
        }
    }
    assert!(finished);
    if let BlockEntityDataModel::BrewingStand { items, fuel, .. } = stand {
        assert_eq!(
            POTION.name(get_potion_id(&items[0]).unwrap()),
            Some("minecraft:awkward")
        );
        assert_eq!(fuel, 19);
    }
}

#[test]
fn stonecutter_smithing_recipe_book_and_menus() {
    let recipes = RecipeBook::builtin_minimal();
    let stone = ItemStack::new(Identifier::vanilla("stone"), 4);
    let sc_matches = recipes.match_stonecutting(&stone);
    assert!(!sc_matches.is_empty());

    let mut trim_mats = IndexMap::new();
    trim_mats.insert("minecraft:gold".to_string(), 1);
    let mut trim_pats = IndexMap::new();
    trim_pats.insert("minecraft:coast".to_string(), 1);

    let tpl = ItemStack::new(
        Identifier::vanilla("netherite_upgrade_smithing_template"),
        1,
    );
    let base = ItemStack::new(Identifier::vanilla("diamond_chestplate"), 1);
    let add = ItemStack::new(Identifier::vanilla("netherite_ingot"), 1);
    let sm_out = recipes
        .match_smithing(&tpl, &base, &add, &trim_mats, &trim_pats)
        .expect("netherite chestplate smithing transform");
    assert_eq!(sm_out.id, Identifier::vanilla("netherite_chestplate"));

    let book_pkt = recipes.to_recipe_book_add_packet(true);
    assert!(!book_pkt.entries.is_empty());

    // Test Stonecutter menu button + pickup consumes input
    let conn = DummyConn::conn_ref();
    let chunks = ShardedChunkStore::new(
        Arc::new(FlatLevelSource::new(
            FlatLevelGeneratorSettings::default_superflat(0, 64),
        )),
        false,
    );
    let mut inv = PlayerInventory::new();
    inv.set_inv_slot(0, ItemStack::new(Identifier::vanilla("stone"), 2));

    let mut state = ContainerState::new();
    let (cid, menu_id, _) = state.open_block_menu(OpenMenuKind::Stonecutter {
        pos: BlockPos::new(1, 64, 1),
        items: std::array::from_fn(|_| ItemStack::empty()),
        selected_recipe: -1,
    });
    assert_eq!(menu_id, MENU.id("minecraft:stonecutter").unwrap());

    let ench_ids = IndexMap::new();
    let ctx = MenuEvalContext {
        recipes: &recipes,
        chunks: Some(&chunks),
        enchant_seed: 7,
        enchant_ids: &ench_ids,
        trim_materials: &trim_mats,
        trim_patterns: &trim_pats,
    };
    let mut xp_lvl = 30;
    let mut seed = 7;

    // Move stone from player hotbar slot (in stonecutter: 2 + 27 = 29) -> slot 0 via QuickMove
    let click_in = ContainerClick {
        container_id: cid,
        state_id: state.state_id,
        slot_num: 29,
        button_num: 0,
        container_input: ContainerInput::QuickMove,
        changed_slots: Vec::new(),
        carried_item: HashedStack(None),
    };
    state.handle_click_ext(
        &click_in,
        &mut inv,
        GameType::Survival,
        &ctx,
        &chunks,
        &mut xp_lvl,
        &conn,
    );
    assert_eq!(state.get_slot(&inv, 0).id, Identifier::vanilla("stone"));

    // Select stonecutting recipe 0
    state.handle_button_click(
        cid,
        0,
        &mut inv,
        GameType::Survival,
        &ctx,
        &chunks,
        &mut xp_lvl,
        &mut seed,
        &conn,
    );
    assert!(!state.get_slot(&inv, 1).is_empty());
}

#[test]
fn merchant_stats_advancements_and_maps() {
    let mut offers = profession_offers("minecraft:farmer", 1);
    assert!(!offers.is_empty());
    let mut pay_a = ItemStack::new(offers[0].buy_a.id.clone(), offers[0].buy_a.count());
    let mut pay_b = ItemStack::empty();
    assert!(offers[0].satisfied_by(&pay_a, &pay_b));
    assert!(offers[0].take_payment(&mut pay_a, &mut pay_b));
    assert_eq!(offers[0].uses, 1);

    let mut stats = StatsCounter::default();
    stats.increment_mined("minecraft:stone", 3);
    stats.increment_crafted("minecraft:oak_planks", 4);
    stats.increment_custom("minecraft:deaths", 1);
    let delta = stats.drain_dirty_packet().unwrap();
    assert_eq!(delta.stats.len(), 3);
    assert!(stats.drain_dirty_packet().is_none());

    let tree = AdvancementTree::builtin_minimal();
    let mut pa = PlayerAdvancements::default();
    let comp = pa.on_inventory_changed(
        &tree,
        &ItemStack::new(Identifier::vanilla("cobblestone"), 1),
    );
    assert!(!comp.is_empty());
    let full = pa.full_sync_packet(&tree);
    assert!(full.should_reset);
    assert!(!full.added.is_empty());

    let maps = SharedMapStorage::default();
    let id = maps.create_map(0, 0, 0);
    assert_eq!(id, 0);
    let chunks = ShardedChunkStore::new(
        Arc::new(FlatLevelSource::new(
            FlatLevelGeneratorSettings::default_superflat(0, 64),
        )),
        false,
    );
    {
        let mut g = maps.inner.write().unwrap();
        let m = g.maps.get_mut(&id).unwrap();
        m.update_from_world(&chunks, Vec3::new(0.0, 64.0, 0.0), 90.0);
        let pkt = m.to_full_packet();
        assert_eq!(pkt.map_id, 0);
        assert!(pkt.color_patch.is_some());
    }
    let _ = GameProfile::new(Uuid::new_v4(), "Test");
}
