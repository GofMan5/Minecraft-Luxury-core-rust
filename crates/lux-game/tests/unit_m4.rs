//! M4 unit tests: VoxelShape collisions/DDA, block placement/drops/entities/furnaces,
//! inventory serialization, recipes, container clicks, and CRC32C HashedStack.

use lux_core::phys::{AABB, Vec3};
use lux_core::{Axis, BlockPos, Direction, Identifier, ItemStack};
use lux_protocol::codec::VarInt;
use lux_protocol::types::{ContainerInput, HashedStack};

use lux_game::world::inventory::container_menu::ContainerState;
use lux_game::world::inventory::player_inventory::PlayerInventory;
use lux_game::world::item::crafting::{RecipeBook, SmeltingKind};
use lux_game::world::item::item_props::{armor_defense, fuel_burn_time, hurt_item};
use lux_game::world::level::block::block_entities::{BlockEntityDataModel, FurnaceVariant};
use lux_game::world::level::block::drops::{compute_block_drops, destroy_progress};
use lux_game::world::level::block::placement::{compute_placement, should_pop_on_neighbor_change};
use lux_game::world::level::block_state_props::{
    block_name, default_state_by_name, get_state_property, with_state_property,
};
use lux_game::world::phys::voxel_shape::{VoxelShape, raycast_blocks};

#[test]
fn voxel_shape_axis_collision_and_dda_raycast() {
    let slab = VoxelShape::from_pixels(0.0, 0.0, 0.0, 16.0, 8.0, 16.0);
    let pos = BlockPos::new(0, 64, 0);
    // Falling box slightly above slab top (y = 64.5)
    let player_above = AABB::new(-0.3, 64.7, -0.3, 0.3, 66.5, 0.3);
    let dy = slab.collide_axis(Axis::Y, pos, &player_above, -0.5);
    assert!((dy - (-0.2)).abs() < 1.0e-6, "dy={dy}");

    // Horizontal motion at y = 64.6 passes cleanly over bottom slab
    let side_box = AABB::new(-0.9, 64.6, 0.2, -0.3, 66.4, 0.8);
    let dx = slab.collide_axis(Axis::X, pos, &side_box, 0.6);
    assert!((dx - 0.6).abs() < 1.0e-6);

    // Horizontal motion at y = 64.1 hits bottom slab
    let low_box = AABB::new(-0.9, 64.1, 0.2, -0.3, 65.9, 0.8);
    let dx_blocked = slab.collide_axis(Axis::X, pos, &low_box, 0.6);
    assert!((dx_blocked - 0.3).abs() < 1.0e-6, "dx_blocked={dx_blocked}");

    // DDA raycast hits top of bottom slab at y=64.5 and misses upper air half
    let cube = VoxelShape::full_cube();
    let hit = raycast_blocks(
        |p| {
            if p == pos {
                slab.clone()
            } else if p == BlockPos::new(0, 63, 0) {
                cube.clone()
            } else {
                VoxelShape::empty()
            }
        },
        Vec3::new(0.5, 65.5, 0.5),
        Vec3::new(0.5, 63.0, 0.5),
    )
    .expect("ray must hit slab");
    assert_eq!(hit.0, pos);
    assert_eq!(hit.1, Direction::Up);
    assert!((hit.2.y - 64.5).abs() < 1.0e-6);
}

#[test]
fn block_placement_drops_and_entities_anvil() {
    let air = default_state_by_name("minecraft:air").unwrap();
    let stone = default_state_by_name("minecraft:stone").unwrap();

    // 1. Half-slab + up-click merges into double slab
    let slab_item = ItemStack::new(Identifier::vanilla("oak_slab"), 2);
    let (p1, st1) = compute_placement(
        &slab_item,
        BlockPos::new(5, 63, 5),
        Direction::Up,
        0.2,
        0.0,
        0.0,
        &|p| if p.y <= 63 { stone } else { air },
    )
    .unwrap();
    assert_eq!(p1, BlockPos::new(5, 64, 5));
    assert_eq!(get_state_property(st1, "type"), Some("bottom"));

    let (p2, st2) = compute_placement(
        &slab_item,
        BlockPos::new(5, 64, 5),
        Direction::Up,
        0.5,
        0.0,
        0.0,
        &|p| {
            if p == BlockPos::new(5, 64, 5) {
                st1
            } else if p.y <= 63 {
                stone
            } else {
                air
            }
        },
    )
    .unwrap();
    assert_eq!(p2, BlockPos::new(5, 64, 5));
    assert_eq!(get_state_property(st2, "type"), Some("double"));

    // 2. Oak log axis
    let log_item = ItemStack::new(Identifier::vanilla("oak_log"), 1);
    let (_, log_x) = compute_placement(
        &log_item,
        BlockPos::new(0, 64, 0),
        Direction::East,
        0.5,
        0.0,
        0.0,
        &|p| {
            if p == BlockPos::new(0, 64, 0) {
                stone
            } else {
                air
            }
        },
    )
    .unwrap();
    assert_eq!(get_state_property(log_x, "axis"), Some("x"));

    // 3. Wall torch + pop-off when backing wall breaks
    let torch = ItemStack::new(Identifier::vanilla("torch"), 1);
    let (tp, tst) = compute_placement(
        &torch,
        BlockPos::new(10, 64, 10),
        Direction::East,
        0.5,
        0.0,
        0.0,
        &|p| {
            if p == BlockPos::new(10, 64, 10) {
                stone
            } else {
                air
            }
        },
    )
    .unwrap();
    assert_eq!(tp, BlockPos::new(11, 64, 10));
    assert_eq!(block_name(tst), "minecraft:wall_torch");
    assert_eq!(get_state_property(tst, "facing"), Some("east"));
    assert!(!should_pop_on_neighbor_change(tp, tst, &|p| {
        if p == BlockPos::new(10, 64, 10) {
            stone
        } else {
            air
        }
    }));
    assert!(should_pop_on_neighbor_change(tp, tst, &|_| air));

    // 4. Mining speed & drops (stone requires pickaxe; obsidian requires diamond+ pickaxe)
    let obsidian = default_state_by_name("minecraft:obsidian").unwrap();
    let wood_pick = ItemStack::new(Identifier::vanilla("wooden_pickaxe"), 1);
    let diamond_pick = ItemStack::new(Identifier::vanilla("diamond_pickaxe"), 1);
    assert!(compute_block_drops(stone, &ItemStack::empty(), false).is_empty());
    assert_eq!(
        compute_block_drops(stone, &wood_pick, false)[0]
            .id
            .to_string(),
        "minecraft:cobblestone"
    );
    assert_eq!(
        compute_block_drops(stone, &wood_pick, true)[0]
            .id
            .to_string(),
        "minecraft:stone"
    );
    assert!(compute_block_drops(obsidian, &wood_pick, false).is_empty());
    assert_eq!(
        compute_block_drops(obsidian, &diamond_pick, false)[0]
            .id
            .to_string(),
        "minecraft:obsidian"
    );
    assert!(
        destroy_progress(stone, &diamond_pick, true, false)
            > destroy_progress(stone, &wood_pick, true, false)
    );

    // 5. Tool durability loss & armor defense
    let mut damaged_pick = diamond_pick.clone();
    assert!(!hurt_item(&mut damaged_pick, 1));
    assert_eq!(damaged_pick.count(), 1);
    assert!(
        armor_defense(&ItemStack::new(
            Identifier::vanilla("diamond_chestplate"),
            1
        )) > 0
    );
    assert!(fuel_burn_time(&ItemStack::new(Identifier::vanilla("coal"), 1)) >= 1600);

    // 6. BlockEntityDataModel Anvil NBT roundtrip + Furnace 200-tick smelting
    let mut items = std::array::from_fn(|_| ItemStack::empty());
    items[0] = ItemStack::new(Identifier::vanilla("raw_iron"), 2);
    items[1] = ItemStack::new(Identifier::vanilla("coal"), 1);
    let mut furnace = BlockEntityDataModel::Furnace {
        pos: BlockPos::new(1, 64, 2),
        variant: FurnaceVariant::Furnace,
        items,
        lit_time_remaining: 0,
        lit_total_time: 0,
        cooking_time_spent: 0,
        cooking_total_time: 200,
    };
    let furnace_st = with_state_property(
        default_state_by_name("minecraft:furnace").unwrap(),
        "lit",
        "false",
    )
    .unwrap();
    let recipes = RecipeBook::builtin_minimal();
    let mut cur_st = furnace_st;
    let mut became_lit = false;
    for _ in 0..200 {
        if let Some(next) = furnace.tick_furnace(&recipes, cur_st) {
            cur_st = next;
            if get_state_property(cur_st, "lit") == Some("true") {
                became_lit = true;
            }
        }
    }
    assert!(became_lit);

    let nbt = furnace.to_anvil_nbt();
    let decoded = BlockEntityDataModel::from_anvil_nbt(&nbt).unwrap();
    if let BlockEntityDataModel::Furnace { items, .. } = decoded {
        assert_eq!(items[0].count(), 1);
        assert_eq!(items[2].id.to_string(), "minecraft:iron_ingot");
        assert_eq!(items[2].count(), 1);
    } else {
        panic!("expected decoded Furnace");
    }
}

#[test]
fn inventory_recipes_container_clicks_and_hashed_stack() {
    // 1. PlayerInventory add, clear, and NBT roundtrip
    let mut inv = PlayerInventory::new();
    let mut s1 = ItemStack::new(Identifier::vanilla("oak_planks"), 40);
    let mut s2 = ItemStack::new(Identifier::vanilla("oak_planks"), 40);
    assert!(inv.add(&mut s1));
    assert!(s1.is_empty());
    assert!(inv.add(&mut s2));
    assert_eq!(inv.items[0].count(), 64);
    assert_eq!(inv.items[1].count(), 16);
    inv.armor[2] = ItemStack::new(Identifier::vanilla("iron_chestplate"), 1);
    inv.offhand = ItemStack::new(Identifier::vanilla("torch"), 8);
    inv.selected = 3;

    let nbt = inv.to_nbt();
    let inv2 = PlayerInventory::from_nbt(&nbt, 3);
    assert_eq!(inv2.items[0].count(), 64);
    assert_eq!(inv2.items[1].count(), 16);
    assert_eq!(inv2.armor[2].id.to_string(), "minecraft:iron_chestplate");
    assert_eq!(inv2.offhand.count(), 8);
    assert_eq!(inv2.selected, 3);

    assert_eq!(
        inv.clear_matching(Some("minecraft:oak_planks"), Some(50)),
        50
    );

    // 2. Recipes: builtin_minimal + optional real vanilla pack parse
    let recipes = RecipeBook::builtin_minimal();
    let grid_2x2 = vec![
        ItemStack::new(Identifier::vanilla("oak_log"), 1),
        ItemStack::empty(),
        ItemStack::empty(),
        ItemStack::empty(),
    ];
    let planks = recipes.match_crafting(&grid_2x2, 2, 2).unwrap();
    assert_eq!(planks.id.to_string(), "minecraft:oak_planks");
    assert_eq!(planks.count(), 4);

    assert!(
        recipes
            .match_smelting(
                &ItemStack::new(Identifier::vanilla("raw_iron"), 1),
                SmeltingKind::Smelting,
            )
            .is_some()
    );

    // Verify vanilla generated datapack recipe loading when LUX_VANILLA_DIR exists
    let vanilla_gen = std::path::Path::new(r"D:\Projects\mc-reference\vanilla\generated");
    if vanilla_gen.is_dir() {
        let pack = lux_game::server::packs::vanilla_pack::VanillaPack::load(vanilla_gen)
            .expect("load vanilla generated pack");
        assert!(
            pack.recipes.shaped.len() > 200,
            "expected hundreds of vanilla shaped recipes, got {}",
            pack.recipes.shaped.len()
        );
    }

    // 3. ContainerState do_click across Pickup, QuickMove, Swap, QuickCraft, PickupAll, Throw
    let mut menu = ContainerState::new();
    let mut cinv = PlayerInventory::new();
    cinv.items[0] = ItemStack::new(Identifier::vanilla("oak_planks"), 10);
    // Window0 hotbar slot 0 is slot index 36; pickup right click splits half (5) into cursor
    menu.do_click(36, 1, ContainerInput::Pickup, &mut cinv, false, &recipes);
    assert_eq!(menu.carried.count(), 5);
    assert_eq!(cinv.items[0].count(), 5);

    // QuickCraft (drag mode 1 = single item per slot across slots 1, 2 -> Inventory 2x2 grid)
    menu.do_click(
        -999,
        4,
        ContainerInput::QuickCraft,
        &mut cinv,
        false,
        &recipes,
    );
    menu.do_click(1, 5, ContainerInput::QuickCraft, &mut cinv, false, &recipes);
    menu.do_click(3, 5, ContainerInput::QuickCraft, &mut cinv, false, &recipes);
    menu.do_click(
        -999,
        6,
        ContainerInput::QuickCraft,
        &mut cinv,
        false,
        &recipes,
    );
    // Carried 5 -> put 1 in slot 1 (top-left), 1 in slot 3 (bottom-left) => stick recipe!
    assert_eq!(menu.craft_2x2[0].count(), 1);
    assert_eq!(menu.craft_2x2[2].count(), 1);
    assert_eq!(menu.carried.count(), 3);
    assert_eq!(menu.craft_2x2_result.id.to_string(), "minecraft:stick");
    assert_eq!(menu.craft_2x2_result.count(), 4);

    // Swap window0 slot 36 with hotbar index 2
    menu.do_click(36, 2, ContainerInput::Swap, &mut cinv, false, &recipes);
    assert_eq!(cinv.items[2].count(), 5);
    assert!(cinv.items[0].is_empty());

    // QuickMove result slot (0) moves 4 sticks into player inventory
    menu.do_click(0, 0, ContainerInput::QuickMove, &mut cinv, false, &recipes);
    assert_eq!(cinv.items[0].id.to_string(), "minecraft:stick");
    assert_eq!(cinv.items[0].count(), 4);

    // Place carried 3 planks into slot 39 (inv.items[3]) so cursor is empty before Throw
    menu.do_click(39, 0, ContainerInput::Pickup, &mut cinv, false, &recipes);
    assert!(menu.carried.is_empty());

    // Throw 1 from slot 36 drops Stack(1)
    let drops = menu.do_click(36, 0, ContainerInput::Throw, &mut cinv, false, &recipes);
    assert_eq!(drops.len(), 1);
    assert_eq!(drops[0].count(), 1);

    // HashedStack CRC32C verification
    let stack = ItemStack::new(Identifier::vanilla("diamond_sword"), 1);
    let h = HashedStack::from_stack(&stack);
    assert!(h.matches(&stack));
    assert!(!h.matches(&ItemStack::new(Identifier::vanilla("iron_sword"), 1)));
    let _ = VarInt(0);
}
