//! Port-logic tests: goal math, config round-trip, and the state machine.

use crate::auto_lectern::*;
use crate::commands_seam::{CommandBuildContext, CommandDispatcher, FakeCommandSource, StringReader};
use crate::goal::{ALGoal, Identifier};
use crate::mixins;
use crate::seams::*;
use crate::state::{ALAutoTrade, ALState};

fn ench(max_level: i32, double_price: bool) -> Enchantment {
    Enchantment { max_level, double_trade_price: double_price, description: "Sharpness".into() }
}

fn ident(s: &str) -> Identifier {
    Identifier::parse(s).unwrap()
}

fn lectern_state() -> BlockState {
    BlockState { block: Block::Lectern, is_air: false, can_be_replaced: false }
}

fn air_state() -> BlockState {
    BlockState { block: Block::Other, is_air: true, can_be_replaced: true }
}

fn lectern_stack() -> ItemStack {
    ItemStack {
        can_store_enchantments: false,
        crafting_enchantments: Vec::new(),
        item: Item::Lectern,
        count: 1,
        is_empty: false,
        is_damageable: false,
        damage_value: 0,
        max_damage: 0,
        tool: None,
        attack_animation: 1.0,
        interact_animation: 1.0,
    }
}

fn pickaxe_stack(damage: i32, max: i32, speed: f32) -> ItemStack {
    ItemStack {
        item: Item::Other,
        count: 1,
        is_empty: false,
        is_damageable: true,
        damage_value: damage,
        max_damage: max,
        tool: Some(ToolComponent { mining_speed_on_lectern: speed }),
        can_store_enchantments: false,
        crafting_enchantments: Vec::new(),
        attack_animation: 1.0,
        interact_animation: 1.0,
    }
}

fn player_with(items: Vec<ItemStack>) -> PlayerSeam {
    PlayerSeam {
        inventory: InventorySeam { items, selected_slot: 0 },
        x_rot: 30.0,
        y_rot: 90.0,
        position: Vec3 { x: 1.0, y: 64.0, z: 2.0 },
        entity_id: 7,
        main_hand_item: ItemStack {
            item: Item::Other,
            count: 0,
            is_empty: true,
            is_damageable: false,
            damage_value: 0,
            max_damage: 0,
            tool: None,
            can_store_enchantments: false,
            crafting_enchantments: Vec::new(),
            attack_animation: 1.0,
            interact_animation: 1.0,
        },
        off_hand_item: ItemStack {
            item: Item::Other,
            count: 0,
            is_empty: true,
            is_damageable: false,
            damage_value: 0,
            max_damage: 0,
            tool: None,
            can_store_enchantments: false,
            crafting_enchantments: Vec::new(),
            attack_animation: 1.0,
            interact_animation: 1.0,
        },
        container_menu_is_inventory_menu: true,
        input: PlayerInput::KeyboardInput,
        pick_result: None,
        sent_packets: Vec::new(),
        swings: Vec::new(),
        self_moves: Vec::new(),
        system_messages: Vec::new(),
        sent_game_packets: Vec::new(),
    }
}

#[test]
fn most_expensive_enchant_price() {
    // k=5: (5*3)+2+(4+5*10) = 69 -> clamped to 64.
    assert_eq!(AutoLectern::get_most_expensive_villager_enchant(&ench(5, false)), 64);
    // k=2: (2*3)+2+(4+2*10) = 32.
    assert_eq!(AutoLectern::get_most_expensive_villager_enchant(&ench(2, false)), 32);
    // k=2 with double trade price: 32*2 = 64.
    assert_eq!(AutoLectern::get_most_expensive_villager_enchant(&ench(2, true)), 64);
}

#[test]
fn cheapest_enchant_price() {
    // k=5: 5*3+2 = 17.
    assert_eq!(AutoLectern::get_cheapest_villager_enchant(&ench(5, false)), 17);
    // k=0: 2.
    assert_eq!(AutoLectern::get_cheapest_villager_enchant(&ench(0, false)), 2);
    // k=11: 35, doubled 70 -> clamp 64.
    assert_eq!(AutoLectern::get_cheapest_villager_enchant(&ench(11, true)), 64);
}

#[test]
fn goal_level_met_including_upstream_quirk() {
    let al = AutoLectern::new();
    // lvlMin == -1, lvlMax == -1 -> true.
    assert!(al.is_goal_level_met(5, -1, -1, 0));
    // lvlMin == -1, lvlMax set -> upstream compares lvl <= 1 (the literal 1).
    assert!(al.is_goal_level_met(5, -1, 4, 1));
    assert!(!al.is_goal_level_met(5, -1, 4, 2));
    // lvlMax == -1 -> lvl >= maxEncLvl.
    assert!(al.is_goal_level_met(5, 2, -1, 5));
    assert!(!al.is_goal_level_met(5, 2, -1, 4));
    // Range.
    assert!(al.is_goal_level_met(5, 2, 4, 3));
    assert!(!al.is_goal_level_met(5, 2, 4, 5));
}

#[test]
fn goal_price_met() {
    let al = AutoLectern::new();
    // priceMin == -1, priceMax == -1 -> true.
    assert!(al.is_goal_price_met(&ench(5, false), -1, -1, 50));
    // priceMin == -1 -> price <= cheapest (k=5 cheapest is 17).
    assert!(al.is_goal_price_met(&ench(5, false), -1, 30, 17));
    assert!(!al.is_goal_price_met(&ench(5, false), -1, 30, 18));
    // priceMax == -1 -> price >= most expensive (k=5 most expensive is 64).
    assert!(al.is_goal_price_met(&ench(5, false), 40, -1, 64));
    // Range.
    assert!(al.is_goal_price_met(&ench(5, false), 10, 20, 15));
}

#[test]
fn goal_met_finds_index() {
    let mut al = AutoLectern::new();
    al.goals.push(ALGoal {
        enchant: Some(ident("minecraft:sharpness")),
        lvl_min: -1,
        lvl_max: -1,
        price_min: -1,
        price_max: -1,
    });
    al.goals.push(ALGoal {
        enchant: Some(ident("minecraft:protection")),
        lvl_min: -1,
        lvl_max: -1,
        price_min: -1,
        price_max: -1,
    });
    let mut world = LevelSeam::default();
    world
        .enchantments
        .entries
        .insert("minecraft:sharpness".into(), ench(5, false));
    world
        .enchantments
        .entries
        .insert("minecraft:protection".into(), ench(5, false));
    assert_eq!(al.get_goal_met(&world, 30, &ident("minecraft:protection"), 3), 1);
    assert_eq!(al.get_goal_met(&world, 30, &ident("minecraft:mending"), 3), -1);
    // A goal whose enchant is missing from the registry is skipped.
    al.goals.push(ALGoal {
        enchant: Some(ident("minecraft:unregistered")),
        lvl_min: -1,
        lvl_max: -1,
        price_min: -1,
        price_max: -1,
    });
    assert_eq!(al.get_goal_met(&world, 30, &ident("minecraft:unregistered"), 3), -1);
}

#[test]
fn identifier_parse() {
    assert!(Identifier::parse("minecraft:sharpness").is_ok());
    assert!(Identifier::parse("sharpness").is_ok());
    assert!(Identifier::parse("Bad Namespace:x").is_err());
}

#[test]
fn config_round_trip() {
    let mut al = AutoLectern::new();
    al.item_sync = true;
    al.break_cooldown = false;
    al.log_trade = true;
    al.pre_breaking = false;
    al.preserve_tool = false;
    al.auto_remove = true;
    al.auto_trade = ALAutoTrade::Cheapest;
    al.goals.push(ALGoal {
        enchant: Some(ident("minecraft:sharpness")),
        lvl_min: -1,
        lvl_max: 3,
        price_min: 10,
        price_max: -1,
    });
    al.goals.push(ALGoal {
        enchant: Some(ident("minecraft:mending")),
        lvl_min: 1,
        lvl_max: -1,
        price_min: -1,
        price_max: 40,
    });
    let path = std::env::temp_dir().join(format!("autolec-test-{}.txt", std::process::id()));
    al.config_file = Some(path.clone());
    al.save_config().unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("itemSync=true\nbreakCooldown=false\n"));
    let mut reloaded = AutoLectern::new();
    reloaded.on_initialize_client(path.clone());
    assert_eq!(reloaded.item_sync, true);
    assert_eq!(reloaded.auto_trade, ALAutoTrade::Cheapest);
    assert_eq!(reloaded.goals, al.goals);
    assert_eq!(reloaded.get_uuid(), 0);
    assert_eq!(reloaded.get_state(), ALState::Stopped);
    let _ = std::fs::remove_file(path);
}

#[test]
fn config_bad_line_skipped() {
    let path = std::env::temp_dir().join(format!("autolec-bad-{}.txt", std::process::id()));
    std::fs::write(
        &path,
        "itemSync=true\nfoo=bar\nautolec=BROKEN\nautoTrade=ENCHANT\ngoals=minecraft:sharpness,1,2,3,4;\n",
    )
    .unwrap();
    let mut al = AutoLectern::new();
    al.on_initialize_client(path.clone());
    assert!(al.item_sync);
    assert_eq!(al.auto_trade, ALAutoTrade::Enchant);
    assert_eq!(al.goals.len(), 1);
    assert_eq!(al.goals[0].price_max, 4);
    let _ = std::fs::remove_file(path);
}

#[test]
fn tick_stopped_noop_and_no_player_stops() {
    let mut al = AutoLectern::new();
    let mut mc = MinecraftSeam::default();
    al.minecraft_tick_head(&mut mc);
    assert_eq!(al.get_state(), ALState::Stopped);
    // Not stopped but no player -> STOPPING branch, then STOPPED.
    al.set_state(ALState::Starting);
    al.minecraft_tick_head(&mut mc);
    assert_eq!(al.get_state(), ALState::Stopped);
    assert_eq!(mc.chat.messages.len(), 1);
}

#[test]
fn tick_starting_without_level_goes_stopping() {
    let mut al = AutoLectern::new();
    let mut mc = MinecraftSeam::default();
    mc.player = Some(player_with(Vec::new()));
    al.set_state(ALState::Starting);
    al.minecraft_tick_head(&mut mc);
    assert_eq!(al.get_state(), ALState::Stopped);
}

#[test]
fn tick_starting_not_looking_at_lectern() {
    let mut al = AutoLectern::new();
    let mut mc = MinecraftSeam::default();
    mc.player = Some(player_with(Vec::new()));
    let mut world = LevelSeam::default();
    world.block_states.insert((0, 64, 0), lectern_state());
    mc.level = Some(world);
    mc.hit_result = Some(HitResult::Block(BlockHitResult {
        block_pos: BlockPos { x: 1, y: 64, z: 0 },
        direction: Direction::North,
    }));
    // Crosshair points at a non-lectern position.
    al.set_state(ALState::Starting);
    al.minecraft_tick_head(&mut mc);
    assert_eq!(al.get_state(), ALState::Stopped);
    assert!(mc.chat.messages[0].children[0].text.contains("Please look at a lectern"));
}

#[test]
fn tick_starting_to_breaking_to_placing() {
    let mut al = AutoLectern::new();
    let mut mc = MinecraftSeam::default();
    mc.player = Some(player_with(vec![pickaxe_stack(0, 200, 5.0)]));
    let mut world = LevelSeam::default();
    world.block_states.insert((1, 64, 0), lectern_state());
    mc.level = Some(world);
    mc.hit_result = Some(HitResult::Block(BlockHitResult {
        block_pos: BlockPos { x: 1, y: 64, z: 0 },
        direction: Direction::North,
    }));
    mc.game_mode = Some(GameModeSeam { is_destroying: false, destroy_delay: 0, destroy_progress: 0.0, stop_destroy_calls: 0 });
    mc.player.as_mut().unwrap().pick_result =
        Some(HitResult::Block(BlockHitResult { block_pos: BlockPos { x: 1, y: 64, z: 0 }, direction: Direction::North }));
    al.set_state(ALState::Starting);
    al.minecraft_tick_head(&mut mc);
    assert_eq!(al.get_state(), ALState::Breaking);
    let plr = mc.player.as_ref().unwrap();
    assert!(matches!(plr.input, PlayerInput::DummyInput));
    assert_eq!(al.get_pitch(), 30.0);
    assert_eq!(al.get_yaw(), 90.0);
    // Break until the block is gone -> PLACING (itemSync off).
    for _ in 0..50 {
        if al.get_state() != ALState::Breaking {
            break;
        }
        al.minecraft_tick_head(&mut mc);
    }
    assert_eq!(al.get_state(), ALState::Breaking);
    mc.level.as_mut().unwrap().block_states.insert((1, 64, 0), air_state());
    al.minecraft_tick_head(&mut mc);
    assert_eq!(al.get_state(), ALState::Placing);
}

#[test]
fn breaking_uses_item_sync() {
    let mut al = AutoLectern::new();
    al.item_sync = true;
    let mut mc = MinecraftSeam::default();
    mc.player = Some(player_with(vec![pickaxe_stack(0, 200, 5.0)]));
    let mut world = LevelSeam::default();
    world.block_states.insert((0, 0, 0), lectern_state());
    mc.level = Some(world);
    mc.game_mode = Some(GameModeSeam { is_destroying: false, destroy_delay: 0, destroy_progress: 0.0, stop_destroy_calls: 0 });
    mc.player.as_mut().unwrap().pick_result =
        Some(HitResult::Block(BlockHitResult { block_pos: BlockPos { x: 0, y: 0, z: 0 }, direction: Direction::North }));
    al.lectern_pos = Some(BlockPos { x: 0, y: 0, z: 0 });
    al.lectern_side = Some(Direction::North);
    al.forced_pos = Some(Vec3 { x: 1.0, y: 64.0, z: 2.0 });
    al.set_state(ALState::Breaking);
    al.minecraft_tick_head(&mut mc);
    assert_eq!(al.get_state(), ALState::Breaking);
    // Tool equipped from empty main hand, swing fired, destroy started.
    assert_eq!(mc.player.as_ref().unwrap().inventory.get_selected_slot(), 0);
    assert!(!mc.player.as_ref().unwrap().swings.is_empty());
    mc.level.as_mut().unwrap().block_states.insert((0, 0, 0), air_state());
    al.minecraft_tick_head(&mut mc);
    assert_eq!(al.get_state(), ALState::WaitingItem);
    // SIGNAL_ITEM moves on to PLACING.
    al.signal(SIGNAL_ITEM);
    al.minecraft_tick_head(&mut mc);
    assert_eq!(al.get_state(), ALState::Placing);
}

#[test]
fn preserve_tool_stops_when_no_replacement() {
    let mut al = AutoLectern::new();
    al.preserve_tool = true;
    let mut mc = MinecraftSeam::default();
    // Main hand: a near-broken tool; hotbar has no other tool.
    let near_broken = pickaxe_stack(199, 200, 8.0);
    let mut plr = player_with(vec![near_broken.clone(), lectern_stack()]);
    plr.main_hand_item = near_broken;
    mc.player = Some(plr);
    mc.game_mode = Some(GameModeSeam { is_destroying: false, destroy_delay: 0, destroy_progress: 0.0, stop_destroy_calls: 0 });
    al.lectern_pos = Some(BlockPos { x: 0, y: 0, z: 0 });
    al.lectern_side = Some(Direction::North);
    al.forced_pos = Some(Vec3::default());
    al.set_state(ALState::Breaking);
    al.minecraft_tick_head(&mut mc);
    assert_eq!(al.get_state(), ALState::Stopped);
}

#[test]
fn waiting_prof_signal_flows_to_interact_vil() {
    let mut al = AutoLectern::new();
    let mut mc = MinecraftSeam::default();
    // A hotbar tool keeps preserveTool from stopping (upstream 1:1).
    mc.player = Some(player_with(vec![pickaxe_stack(0, 200, 5.0)]));
    mc.game_mode = Some(GameModeSeam { is_destroying: false, destroy_delay: 0, destroy_progress: 0.0, stop_destroy_calls: 0 });
    let mut world = LevelSeam::default();
    world.block_states.insert((0, 0, 0), lectern_state());
    mc.level = Some(world);
    al.lectern_pos = Some(BlockPos { x: 0, y: 0, z: 0 });
    al.forced_pos = Some(Vec3::default());
    // Pre-break cooldown path (preBreaking on) burns a tick first.
    al.tick_cooldown = 1;
    al.set_state(ALState::WaitingProf);
    al.minecraft_tick_head(&mut mc);
    assert_eq!(al.get_state(), ALState::WaitingProf);
    assert_eq!(mc.player.as_ref().unwrap().self_moves.len(), 1);
    assert_eq!(al.tick_cooldown, 0);
    // Signal: -> INTERACT_VIL (same call).
    al.set_updated_villager(Some(Villager {
        entity_id: 42,
        position: Vec3 { x: 1.0, y: 64.0, z: 1.0 },
        profession: VillagerProfessionHolder("farmer".to_string()),
        autolec_prev_profession: None,
    }));
    al.signal(SIGNAL_PROF);
    al.minecraft_tick_head(&mut mc);
    assert_eq!(al.get_state(), ALState::WaitingTrade);
    assert_eq!(al.tick_cooldown, 4);
    assert_eq!(al.signals, 0);
}

#[test]
fn waiting_prof_block_replaced_transitions() {
    let mut al = AutoLectern::new();
    let mut mc = MinecraftSeam::default();
    mc.player = Some(player_with(Vec::new()));
    mc.game_mode = Some(GameModeSeam { is_destroying: false, destroy_delay: 0, destroy_progress: 0.0, stop_destroy_calls: 0 });
    mc.player.as_mut().unwrap().pick_result =
        Some(HitResult::Block(BlockHitResult { block_pos: BlockPos { x: 0, y: 0, z: 0 }, direction: Direction::North }));
    al.lectern_pos = Some(BlockPos { x: 0, y: 0, z: 0 });
    al.forced_pos = Some(Vec3::default());
    // Air -> PLACING.
    let mut world = LevelSeam::default();
    world.block_states.insert((0, 0, 0), air_state());
    mc.level = Some(world);
    al.set_state(ALState::WaitingProf);
    al.minecraft_tick_head(&mut mc);
    assert_eq!(al.get_state(), ALState::Placing);
    // Non-lectern solid -> BREAKING (a hotbar tool keeps preserveTool happy).
    mc.player = Some(player_with(vec![pickaxe_stack(0, 200, 5.0)]));
    let mut world = LevelSeam::default();
    world.block_states.insert(
        (0, 0, 0),
        BlockState { block: Block::Other, is_air: false, can_be_replaced: false },
    );
    mc.level = Some(world);
    al.set_state(ALState::WaitingProf);
    al.minecraft_tick_head(&mut mc);
    assert_eq!(al.get_state(), ALState::Breaking);
    // No level -> STOPPING.
    mc.level = None;
    al.set_state(ALState::WaitingProf);
    al.minecraft_tick_head(&mut mc);
    assert_eq!(al.get_state(), ALState::Stopped);
}

#[test]
fn interact_vil_sets_rotation_and_trades() {
    let mut al = AutoLectern::new();
    let mut mc = MinecraftSeam::default();
    mc.player = Some(player_with(Vec::new()));
    mc.game_mode = Some(GameModeSeam { is_destroying: false, destroy_delay: 0, destroy_progress: 0.0, stop_destroy_calls: 0 });
    mc.updated_villager = Some(Villager {
        entity_id: 42,
        position: Vec3 { x: 4.0, y: 64.0, z: 6.0 },
        profession: VillagerProfessionHolder("farmer".to_string()),
        autolec_prev_profession: None,
    });
    al.set_updated_villager(mc.updated_villager.clone());
    al.forced_pos = Some(Vec3::default());
    al.set_state(ALState::InteractVil);
    al.minecraft_tick_head(&mut mc);
    assert_eq!(al.get_state(), ALState::WaitingTrade);
    assert_eq!(al.signals, 0);
    assert_eq!(al.tick_cooldown, 4);
    // fakeYaw/fakePitch point at the villager from the eye at (1,64,2).
    let dy: f64 = 64.0 - 64.0;
    let dx: f64 = 4.0 - 1.0;
    let dz: f64 = 6.0 - 2.0;
    let want_yaw = (((dz.atan2(dx).to_degrees()) - 90.0) % 360.0) as f32;
    assert!((al.get_yaw() - want_yaw).abs() < 0.001);
    let sqrt = (dx * dx + dz * dz).sqrt();
    let want_pitch = (-dy.atan2(sqrt).to_degrees()) as f32;
    assert!((al.get_pitch() - want_pitch).abs() < 0.001);
    // Interact fired on main hand, swing predicted.
    assert!(!mc.player.as_ref().unwrap().swings.is_empty());
    // No villager -> STOPPING.
    al.set_updated_villager(None);
    al.set_state(ALState::InteractVil);
    al.minecraft_tick_head(&mut mc);
    assert_eq!(al.get_state(), ALState::Stopped);
}

#[test]
fn waiting_trade_ok_completes_and_splices_goal() {
    let mut al = AutoLectern::new();
    al.auto_remove = true;
    al.goals.push(ALGoal {
        enchant: Some(ident("minecraft:sharpness")),
        lvl_min: -1,
        lvl_max: -1,
        price_min: -1,
        price_max: -1,
    });
    al.goals.push(ALGoal {
        enchant: Some(ident("minecraft:mending")),
        lvl_min: -1,
        lvl_max: -1,
        price_min: -1,
        price_max: -1,
    });
    al.set_last_goal_met(0);
    let mut mc = MinecraftSeam::default();
    mc.player = Some(player_with(Vec::new()));
    let mut world = LevelSeam::default();
    world
        .enchantments
        .entries
        .insert("minecraft:sharpness".into(), ench(5, false));
    world
        .enchantments
        .entries
        .insert("minecraft:mending".into(), ench(5, false));
    mc.level = Some(world);
    al.lectern_pos = Some(BlockPos::default());
    al.forced_pos = Some(Vec3::default());
    al.set_state(ALState::WaitingTrade);
    al.signal(SIGNAL_TRADE | SIGNAL_TRADE_OK);
    al.minecraft_tick_head(&mut mc);
    // Goal spliced out, uuid incremented, sound + flash + two chat messages.
    assert_eq!(al.goals.len(), 1);
    assert_eq!(al.goals[0].enchant.as_ref().unwrap().0, "minecraft:mending");
    assert_eq!(al.get_uuid(), 1);
    assert_eq!(mc.sound.ui_plays.len(), 1);
    assert_eq!(mc.window_flashes, vec![SDL_FLASH_UNTIL_FOCUSED]);
    assert_eq!(mc.chat.messages.len(), 3);
    assert_eq!(al.get_state(), ALState::Stopped);
}

#[test]
fn waiting_trade_without_ok_goes_breaking() {
    let mut al = AutoLectern::new();
    let mut mc = MinecraftSeam::default();
    mc.player = Some(player_with(vec![pickaxe_stack(0, 200, 5.0)]));
    mc.game_mode = Some(GameModeSeam { is_destroying: false, destroy_delay: 0, destroy_progress: 0.0, stop_destroy_calls: 0 });
    mc.level = Some(LevelSeam::default());
    al.lectern_pos = Some(BlockPos::default());
    al.forced_pos = Some(Vec3::default());
    al.set_state(ALState::WaitingTrade);
    al.signal(SIGNAL_TRADE);
    al.minecraft_tick_head(&mut mc);
    assert_eq!(al.get_state(), ALState::Breaking);
}

#[test]
fn waiting_trade_keep_message_has_remove_click_event() {
    let mut al = AutoLectern::new();
    al.auto_remove = false;
    al.goals.push(ALGoal {
        enchant: Some(ident("minecraft:sharpness")),
        lvl_min: -1,
        lvl_max: -1,
        price_min: -1,
        price_max: -1,
    });
    al.set_last_goal_met(0);
    let mut mc = MinecraftSeam::default();
    mc.player = Some(player_with(Vec::new()));
    let mut world = LevelSeam::default();
    world
        .enchantments
        .entries
        .insert("minecraft:sharpness".into(), ench(5, false));
    mc.level = Some(world);
    al.lectern_pos = Some(BlockPos::default());
    al.forced_pos = Some(Vec3::default());
    al.set_state(ALState::WaitingTrade);
    al.signal(SIGNAL_TRADE | SIGNAL_TRADE_OK);
    al.minecraft_tick_head(&mut mc);
    assert_eq!(al.goals.len(), 1);
    let msg = &mc.chat.messages[0];
    assert!(msg.text.contains("[Auto Lectern]"));
    // The REMOVE child carries the click command with the live uuid.
    let remove = msg.children[2].clone();
    assert_eq!(remove.style.click_event, Some(ClickEvent::RunCommand("/autolec remove 0 0".into())));
}

#[test]
fn stopping_sends_abort_and_restores_input() {
    let mut al = AutoLectern::new();
    let mut mc = MinecraftSeam::default();
    mc.player = Some(player_with(Vec::new()));
    mc.player.as_mut().unwrap().set_dummy_input();
    mc.level = Some(LevelSeam::default());
    al.lectern_pos = Some(BlockPos { x: 3, y: 64, z: 5 });
    al.lectern_side = Some(Direction::East);
    al.forced_pos = Some(Vec3::default());
    al.set_state(ALState::Stopping);
    al.minecraft_tick_head(&mut mc);
    assert_eq!(al.get_state(), ALState::Stopped);
    assert_eq!(al.get_lectern_pos(), None);
    assert_eq!(al.signals, 0);
    let plr = mc.player.as_ref().unwrap();
    assert_eq!(plr.sent_packets.len(), 1);
    assert_eq!(plr.sent_packets[0].pos, BlockPos { x: 3, y: 64, z: 5 });
    assert!(matches!(plr.input, PlayerInput::KeyboardInput));
    assert_eq!(mc.chat.messages[0].children[0].text, "Stopped.");
}

// ===== slice 2: mixins + trade flow =====
// ===== slice 2: mixins + trade flow =====

fn plain_stack(item: Item, count: i32) -> ItemStack {
    ItemStack {
        item,
        count,
        is_empty: false,
        is_damageable: false,
        damage_value: 0,
        max_damage: 0,
        tool: None,
        can_store_enchantments: false,
        crafting_enchantments: Vec::new(),
        attack_animation: 0.0,
        interact_animation: 0.0,
    }
}

fn book_stack(lvl: i32) -> ItemStack {
    let mut s = plain_stack(Item::EnchantedBook, 1);
    s.can_store_enchantments = true;
    s.crafting_enchantments.push(CraftingEnchantment {
        identifier: ident("minecraft:efficiency"),
        enchant: ench(5, false),
        level: lvl,
    });
    s
}

fn offer_a(count: i32, item: Item, result: ItemStack) -> MerchantOffer {
    MerchantOffer {
        cost_a: plain_stack(item, count),
        cost_b: plain_stack(Item::Book, 1),
        result,
        base_cost_a: plain_stack(item, count),
    }
}

fn empty_stack() -> ItemStack {
    ItemStack {
        item: Item::Other,
        count: 0,
        is_empty: true,
        is_damageable: false,
        damage_value: 0,
        max_damage: 0,
        tool: None,
        can_store_enchantments: false,
        crafting_enchantments: Vec::new(),
        attack_animation: 1.0,
        interact_animation: 1.0,
    }
}

fn mc_with_player(inv_items: Vec<ItemStack>) -> (MinecraftSeam, LevelSeam) {
    let mut mc = MinecraftSeam::default();
    mc.running = true;
    mc.player = Some(player_with(inv_items));
    mc.level = Some(LevelSeam::default());
    let world = mc.level.clone().unwrap();
    (mc, world)
}

fn world_with_efficiency() -> LevelSeam {
    let mut world = LevelSeam::default();
    world.enchantments.entries.insert("minecraft:efficiency".into(), ench(5, false));
    world
}

#[test]
fn open_screen_captures_merchant_id_only_in_waiting_trade() {
    let mut al = AutoLectern::new();
    al.cur_state = ALState::Breaking;
    let mut st = mixins::ClientPacketListenerState::default();
    assert!(!st.on_open_screen(&al, mixins::MenuTypeSeam::Merchant, 5));
    al.cur_state = ALState::WaitingTrade;
    assert!(!st.on_open_screen(&al, mixins::MenuTypeSeam::Other, 5));
    assert!(st.on_open_screen(&al, mixins::MenuTypeSeam::Merchant, 5));
    assert_eq!(st.merchant_sync_id, 5);
    // close with a different id is ignored
    assert!(!st.on_close_screen(4));
    assert!(st.on_close_screen(5));
    assert_eq!(st.merchant_sync_id, -1);
}

#[test]
fn find_cheapest_trade_prefers_paper_then_book_then_emerald() {
    let (mc, _l) = mc_with_player(vec![
        plain_stack(Item::Paper, 64),
        plain_stack(Item::Book, 2),
        plain_stack(Item::Emerald, 20),
    ]);
    let plr = mc.player.as_ref().unwrap();
    // paper cost 1*0.015625 < book 1*0.146875 < emerald 1
    let offers = vec![
        offer_a(1, Item::Paper, book_stack(1)),
        offer_a(1, Item::Book, book_stack(1)),
        offer_a(1, Item::Emerald, book_stack(1)),
    ];
    assert_eq!(mixins::find_cheapest_trade_public(&offers, plr), 0);
    // emerald-only stock: cheapest affordable emerald offer wins
    let (mc2, _l2) = mc_with_player(vec![plain_stack(Item::Emerald, 5)]);
    let offers2 = vec![
        offer_a(1, Item::Paper, book_stack(1)),
        offer_a(1, Item::Book, book_stack(1)),
        offer_a(3, Item::Emerald, book_stack(1)),
        offer_a(4, Item::Emerald, book_stack(1)),
    ];
    // paper/book unaffordable (0 available), so idx 2 (3 emeralds) is cheapest
    assert_eq!(mixins::find_cheapest_trade_public(&offers2, mc2.player.as_ref().unwrap()), 2);
    // none affordable -> -1
    let (mc3, _l3) = mc_with_player(vec![]);
    assert_eq!(mixins::find_cheapest_trade_public(&offers2, mc3.player.as_ref().unwrap()), -1);
}

#[test]
fn determine_trades_matches_goal_and_locks_offer() {
    let mut al = AutoLectern::new();
    al.cur_state = ALState::WaitingTrade;
    al.auto_trade = ALAutoTrade::Enchant;
    al.log_trade = true;
    al.goals.push(ALGoal {
        enchant: Some(ident("minecraft:efficiency")),
        lvl_min: 3,
        lvl_max: 5,
        price_min: 0,
        price_max: 100,
    });
    let world = world_with_efficiency();
    let (mut mc, _world) = mc_with_player(vec![
        plain_stack(Item::Emerald, 30),
        plain_stack(Item::Book, 3),
        empty_stack(),
    ]);
    let offers = vec![offer_a(15, Item::Emerald, book_stack(4))];
    let mut st = mixins::ClientPacketListenerState::default();
    st.merchant_sync_id = 7;
    st.on_set_trade_offers(&mut al, 7, &offers, &mut mc, &world);
    assert_eq!(al.attempts, 1);
    // signal() only raises the bits; the tick head applies them next tick.
    assert_eq!(al.signals & (SIGNAL_TRADE | SIGNAL_TRADE_OK), SIGNAL_TRADE | SIGNAL_TRADE_OK);
    let pkts = &mc.player.as_ref().unwrap().sent_game_packets;
    // select + two container clicks + close
    assert_eq!(pkts.len(), 4, "expected SelectTrade, 2 clicks, close; got {:?}", pkts);
    assert!(matches!(pkts[0], ServerboundGamePacket::SelectTrade { item: 0 }));
    assert!(matches!(&pkts[1], ServerboundGamePacket::ContainerClick { slot: 2, container_id: 7, .. }));
    assert!(matches!(pkts[3], ServerboundGamePacket::ContainerClose { container_id: 7 }));
    // the first click picks up the traded book, the second picks up nothing
    assert_ne!(format!("{:?}", pkts[1]), format!("{:?}", pkts[2]));
}

#[test]
fn determine_trades_no_match_signals_trade_without_lock() {
    let mut al = AutoLectern::new();
    al.cur_state = ALState::WaitingTrade;
    al.auto_trade = ALAutoTrade::Enchant;
    al.goals.push(ALGoal {
        enchant: Some(ident("minecraft:sharpness")),
        lvl_min: 1,
        lvl_max: 1,
        price_min: 0,
        price_max: 100,
    });
    let world = world_with_efficiency();
    let (mut mc, _world) = mc_with_player(vec![]);
    let offers = vec![offer_a(15, Item::Emerald, book_stack(4))]; // efficiency only
    let mut st = mixins::ClientPacketListenerState::default();
    st.merchant_sync_id = 7;
    st.on_set_trade_offers(&mut al, 7, &offers, &mut mc, &world);
    assert_eq!(al.attempts, 1);
    assert_ne!(al.signals & SIGNAL_TRADE, 0);
    assert_eq!(al.signals & SIGNAL_TRADE_OK, 0); // no goal met -> no OK bit
    // the menu still closes; no select/click packets went out
    let pkts = &mc.player.as_ref().unwrap().sent_game_packets;
    assert_eq!(pkts.len(), 1);
    assert!(matches!(pkts[0], ServerboundGamePacket::ContainerClose { container_id: 7 }));
}

#[test]
fn trades_ignored_outside_waiting_trade() {
    let mut al = AutoLectern::new();
    al.cur_state = ALState::Stopped;
    let (mut mc, world) = mc_with_player(vec![]);
    let offers = vec![offer_a(15, Item::Emerald, book_stack(4))];
    let mut st = mixins::ClientPacketListenerState::default();
    st.merchant_sync_id = 7;
    assert!(st.on_set_trade_offers(&mut al, 7, &offers, &mut mc, &world));
    assert_eq!(al.attempts, 0); // state gate inside determineTrades
    assert_eq!(al.signals & SIGNAL_TRADE, 0);
    let pkts = &mc.player.as_ref().unwrap().sent_game_packets;
    assert_eq!(pkts.len(), 1); // only the menu close
    assert!(matches!(pkts[0], ServerboundGamePacket::ContainerClose { container_id: 7 }));
}

#[test]
fn rotation_wraps_follow_the_active_state() {
    let mut al = AutoLectern::new();
    al.fake_pitch = 10.0;
    al.fake_yaw = 20.0;
    assert_eq!(mixins::localplayer_send_position_y_rot(&al, 1.0), 1.0); // stopped
    al.cur_state = ALState::Breaking;
    assert_eq!(mixins::localplayer_send_position_y_rot(&al, 1.0), 20.0);
    assert_eq!(mixins::localplayer_send_position_x_rot(&al, 1.0), 10.0);
    assert_eq!(mixins::localplayer_send_changes_y_rot(&al, 1.0), 20.0);
    assert_eq!(mixins::client_on_move_player_get_x_rot(&al, 1.0), 10.0);
    assert_eq!(mixins::client_on_move_player_get_y_rot(&al, 1.0), 20.0);
    assert_eq!(mixins::game_mode_on_use_item_get_y_rot(&al, 1.0), 20.0);
}

#[test]
fn block_breaking_wraps_match_upstream_conditions() {
    let mut al = AutoLectern::new();
    let mut gm = GameModeSeam::default();
    gm.destroy_progress = 0.5;
    // stopped -> passthrough
    assert_eq!(mixins::game_mode_anti_block_breaking(&al, &gm, 0.2), 0.2);
    al.pre_breaking = true;
    al.cur_state = ALState::WaitingTrade;
    // progress would reach 1.0 while pre_breaking & not BREAKING -> 0.0
    assert_eq!(mixins::game_mode_anti_block_breaking(&al, &gm, 0.5), 0.0);
    al.cur_state = ALState::Breaking;
    assert_eq!(mixins::game_mode_anti_block_breaking(&al, &gm, 0.5), 0.5);
    // update_block_breaking_progress zeroes the delay exactly when the
    // upstream guard passes
    let mut gm2 = GameModeSeam::default();
    gm2.destroy_delay = 5;
    let mut al3 = AutoLectern::new();
    al3.break_cooldown = true;
    mixins::game_mode_on_update_block_breaking_progress(&al3, &mut gm2);
    assert_eq!(gm2.destroy_delay, 5); // cooldown blocks the zeroing
    al3.break_cooldown = false;
    al3.pre_breaking = true;
    mixins::game_mode_on_update_block_breaking_progress(&al3, &mut gm2);
    assert_eq!(gm2.destroy_delay, 5); // WAITING_PROF/WAITING_TRADE only
    al3.cur_state = ALState::WaitingTrade;
    mixins::game_mode_on_update_block_breaking_progress(&al3, &mut gm2);
    assert_eq!(gm2.destroy_delay, 0);
}

#[test]
fn villager_tracker_updates_match_upstream_gates() {
    let mut al = AutoLectern::new();
    al.cur_state = ALState::WaitingProf;
    al.lectern_pos = Some(BlockPos { x: 0, y: 0, z: 0 });
    let mut vil = Villager {
        entity_id: 1,
        position: Vec3 { x: 1.0, y: 0.0, z: 0.0 },
        profession: VillagerProfessionHolder("farmer".to_string()),
        autolec_prev_profession: None,
    };
    mixins::ClientPacketListenerState::on_pre_entity_tracker_update(&mut vil);
    assert!(vil.autolec_prev_profession.is_some());
    // the tracker update swaps the profession in before the post handler runs
    vil.profession = VillagerProfessionHolder("librarian".to_string());
    mixins::ClientPacketListenerState::on_post_entity_tracker_update(&mut al, &vil);
    assert!(al.get_updated_villager().is_some());
    assert_ne!(al.signals & SIGNAL_PROF, 0); // the tick head applies it next tick
    // non-librarian is skipped
    let mut al2 = AutoLectern::new();
    al2.cur_state = ALState::WaitingProf;
    let vil2 = Villager {
        entity_id: 2,
        position: Vec3 { x: 0.0, y: 0.0, z: 0.0 },
        profession: VillagerProfessionHolder("farmer".to_string()),
        autolec_prev_profession: None,
    };
    mixins::ClientPacketListenerState::on_post_entity_tracker_update(&mut al2, &vil2);
    assert_eq!(al2.get_state(), ALState::WaitingProf);
    // distance gate
    let mut al3 = AutoLectern::new();
    al3.cur_state = ALState::WaitingProf;
    al3.lectern_pos = Some(BlockPos { x: 0, y: 0, z: 0 });
    let vil3 = Villager {
        entity_id: 3,
        position: Vec3 { x: 100.0, y: 0.0, z: 0.0 },
        profession: VillagerProfessionHolder("librarian".to_string()),
        autolec_prev_profession: None,
    };
    mixins::ClientPacketListenerState::on_post_entity_tracker_update(&mut al3, &vil3);
    assert!(al3.get_updated_villager().is_none()); // beyond the 8-block reach
}

#[test]
fn item_pickup_triggers_the_item_signal() {
    let mut al = AutoLectern::new();
    al.cur_state = ALState::WaitingItem;
    let mut stack = plain_stack(Item::Lectern, 1);
    mixins::ClientPacketListenerState::on_item_pickup_animation(&mut al, &stack);
    assert_ne!(al.signals & SIGNAL_ITEM, 0); // the tick head applies it next tick
    let mut al2 = AutoLectern::new();
    al2.cur_state = ALState::WaitingItem;
    stack.item = Item::Book;
    mixins::ClientPacketListenerState::on_item_pickup_animation(&mut al2, &stack);
    assert_eq!(al2.signals & SIGNAL_ITEM, 0);
}

#[test]
fn client_side_command_interception_only_routes_known_commands() {
    let mut al = AutoLectern::new();
    let mut cmds = CommandDispatcher::new();
    let access = CommandBuildContext::default();
    mixins::ClientPacketListenerState::on_init(&mut cmds, &access, &mut al);
    let mc = MinecraftSeam::default();
    let mut src = FakeCommandSource::new(mc);
    assert!(mixins::on_send_chat_command(&cmds, &mut src, &mut al, "/autolec list"));
    // "/say hi" is not a client-side command -> passthrough (false)
    assert!(!mixins::on_send_chat_command(&cmds, &mut src, &mut al, "/say hi"));
}
