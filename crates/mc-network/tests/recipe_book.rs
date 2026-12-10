//! P93：配方书 e2e（Join 后收到 UpdateRecipes 0x88 →
//! 真格式 Add 0x4B 全量 1185（replace=true）→ Settings 0x4D crafting_open）。
//! P98：0x88 改真内容（9 属性集 + 351 切石机）精确解码断言；新增 C2S
//! `place_recipe`（0x27）真填 2×2 后结果槽结算、缺料回 `place_ghost_recipe`
//! （0x40）幽灵包的 e2e（单独配置 drops 背包：hotbar 石头 64）。
//! 与 P78/P81/P82 同口径：显式 `.with_recipe_book(true)`——旧入口默认关闭，
//! 保证既有包流一字不变。主用例无 drops/hub 配置（Join 序列干净，内容静态直写）。
mod common;

use common::*;
use mc_network::{NetConfig, PlayEvent};
use mc_protocol::packets;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

/// 读一个 0x88 并精确校验（包序确定：Join 后首包）。
/// P98 真内容：9 属性集（注册序 exact）+ 351 切石机，精确消费且非空。
async fn read_update(
    stream: &mut tokio::net::TcpStream,
    who: &str,
) -> packets::UpdateRecipes {
    let (id, payload) = read_frame_timeout(stream, Duration::from_secs(15)).await.unwrap();
    assert_eq!(id, packets::PLAY_UPDATE_RECIPES_S2C_ID, "{who} must get UpdateRecipes, got {id:#04x}");
    assert_eq!(id, 0x88, "update_recipes packet id must be 136 (0x88)");
    assert_ne!(payload, vec![0x00, 0x00], "{who} must get true UpdateRecipes content, not the empty shape");
    let (v, used) = packets::UpdateRecipes::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len(), "UpdateRecipes body must be consumed exactly");
    assert_eq!(v.item_sets.len(), 9, "update_recipes must carry the 9 property sets");
    assert_eq!(v.item_sets.len(), mc_network::UPDATE_RECIPES_ITEM_SET_COUNT);
    let keys: Vec<&str> = v.item_sets.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(
        keys,
        [
            "minecraft:smithing_base",
            "minecraft:smithing_template",
            "minecraft:smithing_addition",
            "minecraft:furnace_input",
            "minecraft:blast_furnace_input",
            "minecraft:smoker_input",
            "minecraft:campfire_input",
            "minecraft:brewing_input",
            "minecraft:brewing_reagent",
        ]
    );
    for (key, items) in &v.item_sets {
        assert!(!items.is_empty(), "property set {key} must be non-empty");
    }
    assert_eq!(v.stonecutter_recipes.len(), 351, "stonecutter recipes must be the full 351");
    assert_eq!(v.stonecutter_recipes.len(), mc_network::UPDATE_RECIPES_STONECUTTER_COUNT);
    v
}

/// 读一个 0x4B 并精确解码（UpdateRecipes 之后，包序确定）。
async fn read_add(stream: &mut tokio::net::TcpStream, who: &str) -> packets::RecipeBookAdd {
    let (id, payload) = read_frame_timeout(stream, Duration::from_secs(30)).await.unwrap();
    assert_eq!(id, packets::PLAY_RECIPE_BOOK_ADD_S2C_ID, "{who} must get RecipeBookAdd, got {id:#04x}");
    assert_eq!(id, 0x4B, "recipe_book_add packet id must be 75 (0x4B)");
    let (v, used) = packets::RecipeBookAdd::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len(), "RecipeBookAdd body must be consumed exactly");
    v
}

/// 读一个 0x4D 并精确解码（包序确定：Add 之后）。
async fn read_settings(stream: &mut tokio::net::TcpStream, who: &str) -> packets::RecipeBookSettings {
    let (id, payload) = read_frame_timeout(stream, Duration::from_secs(10)).await.unwrap();
    assert_eq!(id, packets::PLAY_RECIPE_BOOK_SETTINGS_S2C_ID, "{who} must get RecipeBookSettings, got {id:#04x}");
    assert_eq!(id, 0x4D, "recipe_book_settings packet id must be 77 (0x4D)");
    let (v, used) = packets::RecipeBookSettings::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len(), "RecipeBookSettings body must be consumed exactly");
    assert_eq!(payload.len(), 8, "settings body must be 8 bools");
    v
}

#[tokio::test]
async fn join_sends_update_then_add_then_crafting_open_settings() {
    let (tx, _rx) = crossbeam_channel::unbounded::<PlayEvent>();
    let config = NetConfig::new(100, "p93-recipe".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_play_events(tx)
        .with_recipe_book(true);
    let addr = spawn_server(config).await;

    let mut a = login_and_join(addr, "RecipePlayer", 2).await;
    // 包序 pin：0x88 → 0x4B → 0x4D。
    assert_eq!(
        mc_network::join_recipe_book_packet_order(),
        [0x88, 0x4B, 0x4D],
        "join order must be UpdateRecipes then Add then Settings"
    );
    // UpdateRecipes：真内容（9 集 + 351 切石机；读取时已逐项校验）。
    let update = read_update(&mut a, "A(update)").await;
    assert_eq!(update, mc_network::update_recipes_entries(), "wire UpdateRecipes must equal the builder output");
    // Add：真格式全量 1185（replace=true，id 按表序，P93 落地）。
    let add = read_add(&mut a, "A(add)").await;
    assert!(add.replace, "join add must be a full replace");
    assert_eq!(add.entries.len(), 1185, "join add must carry the whole table");
    for (i, e) in add.entries.iter().enumerate() {
        assert_eq!(e.id, i as i32, "display id must be table order");
        assert_eq!(e.flags, 0, "join flags must be 0");
        assert!((0..=3).contains(&e.category), "crafting category must be 0..3");
        assert!(e.requirements.is_some(), "crafting requirements must be Some");
        match &e.display {
            packets::RecipeDisplay::Shapeless { ingredients, result, station } => {
                // 生产表 tag 全已知：配料格数 == requirements 数。
                assert_eq!(ingredients.len(), e.requirements.as_ref().unwrap().len());
                assert!(matches!(result, packets::SlotDisplay::ItemStack { .. }));
                assert!(matches!(station, packets::SlotDisplay::Item(_)));
            }
            packets::RecipeDisplay::Shaped { width, height, slots, result, station } => {
                assert!((*width >= 1 && *width <= 3) && (*height >= 1 && *height <= 3));
                assert_eq!(slots.len(), (*width * *height) as usize);
                assert!(matches!(result, packets::SlotDisplay::ItemStack { .. }));
                assert!(matches!(station, packets::SlotDisplay::Item(_)));
            }
            other => panic!("production Add must only contain crafting displays, got {other:?}"),
        }
    }
    // 首条即表序。
    assert_eq!(add.entries[0].category, mc_world::crafting::RECIPES[0].category);
    // P98 具名 Tag wire pin：acacia_planks → acacia_logs 具名；stick → planks 具名；
    // dye_black_bed 第二料（选项列表）保持直接形 15 成员。
    let entry_of = |name: &str| {
        add.entries
            .iter()
            .find(|e| mc_world::crafting::RECIPES[e.id as usize].name == name)
            .unwrap_or_else(|| panic!("{name} in Add"))
    };
    assert_eq!(
        match &entry_of("acacia_planks").display {
            packets::RecipeDisplay::Shapeless { ingredients, .. } => &ingredients[0],
            other => panic!("acacia_planks display {other:?}"),
        },
        &packets::SlotDisplay::Tag(packets::HolderSet::Named("minecraft:acacia_logs".into()))
    );
    match &entry_of("stick").display {
        packets::RecipeDisplay::Shaped { slots, .. } => {
            assert!(slots.iter().all(|s| *s == packets::SlotDisplay::Tag(packets::HolderSet::Named("minecraft:planks".into()))));
        }
        other => panic!("stick display {other:?}"),
    }
    match &entry_of("dye_black_bed").display {
        packets::RecipeDisplay::Shapeless { ingredients, .. } => match &ingredients[1] {
            packets::SlotDisplay::Tag(packets::HolderSet::Direct(members)) => {
                assert_eq!(members.len(), 15, "ALT choice list must stay direct");
            }
            other => panic!("dye choice ingredient must be direct Tag, got {other:?}"),
        },
        other => panic!("dye_black_bed display {other:?}"),
    }
    // Settings：crafting_open=true，其余关（[1,0,0,0,0,0,0,0]）。
    let settings = read_settings(&mut a, "A(settings)").await;
    assert_eq!(settings, packets::RecipeBookSettings::default_crafting_open());
    assert!(settings.crafting_open && !settings.crafting_filtering);
    assert!(!settings.furnace_open && !settings.furnace_filtering);
    assert!(!settings.blast_furnace_open && !settings.blast_furnace_filtering);
    assert!(!settings.smoker_open && !settings.smoker_filtering);
    // crafting 分类四页非全零 + exact 分布 493/120/108/464（以 Add 为准）。
    let mut counts = [0usize; 4];
    for e in &add.entries {
        match e.category {
            0 | 1 | 2 | 3 => counts[e.category as usize] += 1,
            other => panic!("unexpected add category {other}"),
        }
    }
    assert_eq!(counts, [493, 120, 108, 464]);
    // 定形/无序分布与表一致（Add 为准）。
    let shaped_n = mc_world::crafting::RECIPES.iter().filter(|r| r.shaped).count();
    assert!(shaped_n > 0 && shaped_n < 1185);
    assert_eq!(shaped_n, 827);
    let ashaped = add.entries.iter().filter(|e| matches!(
        e.display, packets::RecipeDisplay::Shaped { .. })).count();
    assert_eq!(ashaped, shaped_n);
}

/// P98 place_recipe e2e 服：recipe_book 开 + drops 背包（hotbar 石头64）。
async fn spawn_place_server(user: &str) -> (std::net::SocketAddr, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("mc-p98-place-{}-{user}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut inv = mc_world::PlayerInventory::new();
    inv.set_slot(36, Some((mc_world::drops::ITEM_STONE, 64)));
    inv.save_to_dir(&dir, user, mc_world::DEFAULT_SEED).unwrap();
    let drops = Arc::new(mc_network::DropState::new(dir.clone(), mc_world::DEFAULT_SEED));
    let (tx, _rx) = crossbeam_channel::unbounded::<PlayEvent>();
    let config = NetConfig::new(100, "p98-place".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_play_events(tx)
        .with_recipe_book(true)
        .with_drops(drops);
    let addr = spawn_server(config).await;
    (addr, dir)
}

fn recipe_id_of(name: &str) -> i32 {
    mc_world::crafting::RECIPES
        .iter()
        .position(|r| r.name == name)
        .unwrap_or_else(|| panic!("recipe {name}")) as i32
}

async fn send_place_recipe(
    s: &mut tokio::net::TcpStream,
    container_id: i32,
    recipe_display_id: i32,
    use_max_items: bool,
) {
    let mut body = Vec::new();
    packets::PlaceRecipe { container_id, recipe_display_id, use_max_items }.encode_body(&mut body);
    mc_network::framing::write_packet(s, packets::PLAY_PLACE_RECIPE_C2S_ID, &body)
        .await
        .unwrap();
}

/// P98：背包 2×2 点 stone_button（hotbar 有石头）→ 真填一格、结果槽结算，
/// 且在此之前不回任何幽灵包。Join 余帧（含未读的入服同步）按内容特征跳过。
#[tokio::test]
async fn place_recipe_fills_2x2_and_result_slot_settles() {
    let (addr, dir) = spawn_place_server("RecipePlaceFill").await;
    let mut s = login_and_join(addr, "RecipePlaceFill", 2).await;
    let stone = mc_world::drops::ITEM_STONE;
    let button = mc_world::crafting::RECIPES[recipe_id_of("stone_button") as usize].result;
    send_place_recipe(&mut s, 0, recipe_id_of("stone_button"), false).await;
    let mut settled = None;
    for _ in 0..80 {
        let (id, payload) = read_frame_timeout(&mut s, Duration::from_secs(10)).await.unwrap();
        assert_ne!(id, packets::PLAY_PLACE_GHOST_RECIPE_S2C_ID, "material available must fill for real, never ghost");
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            let (c, used) = packets::SetContainerContent::decode_body(&payload).unwrap();
            assert_eq!(used, payload.len());
            if c.window_id == 0
                && c.slots[0] == (packets::Slot { item_id: button.0, count: button.1, potion: None, components: Vec::new(), removed: Vec::new() })
                && c.slots[1] == (packets::Slot { item_id: stone, count: 1, potion: None, components: Vec::new(), removed: Vec::new() })
            {
                settled = Some(c);
                break;
            }
        }
    }
    let c = settled.expect("place_recipe must settle a filled window-0 content");
    assert_eq!(c.slots[36], packets::Slot { item_id: stone, count: 63, potion: None, components: Vec::new(), removed: Vec::new() }, "one stone moved into the grid");
    assert_eq!(c.slots[2], packets::Slot::empty());
    assert_eq!(c.slots[3], packets::Slot::empty());
    assert_eq!(c.slots[4], packets::Slot::empty());
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// P98：缺料点 crafting_table（需 planks 标签，背包只有石头）→ 先回幽灵包
/// 0x40（container + shaped display），随后窗口 0 同步格全空、背包一字未动。
#[tokio::test]
async fn place_recipe_without_materials_ghosts_first() {
    let (addr, dir) = spawn_place_server("RecipePlaceGhost").await;
    let mut s = login_and_join(addr, "RecipePlaceGhost", 2).await;
    let stone = mc_world::drops::ITEM_STONE;
    let table = mc_world::crafting::RECIPES[recipe_id_of("crafting_table") as usize].result;
    send_place_recipe(&mut s, 0, recipe_id_of("crafting_table"), false).await;
    let mut ghost: Option<packets::PlaceGhostRecipe> = None;
    let mut settled = None;
    for _ in 0..80 {
        let (id, payload) = read_frame_timeout(&mut s, Duration::from_secs(10)).await.unwrap();
        if id == packets::PLAY_PLACE_GHOST_RECIPE_S2C_ID {
            assert_eq!(id, 0x40);
            let (g, used) = packets::PlaceGhostRecipe::decode_body(&payload).unwrap();
            assert_eq!(used, payload.len());
            assert!(ghost.is_none(), "exactly one ghost packet expected");
            ghost = Some(g);
            continue;
        }
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID && ghost.is_some() {
            let (c, used) = packets::SetContainerContent::decode_body(&payload).unwrap();
            assert_eq!(used, payload.len());
            if c.window_id == 0 {
                settled = Some(c);
                break;
            }
        }
    }
    let g = ghost.expect("missing materials must answer with place_ghost_recipe 0x40");
    assert_eq!(g.container_id, 0);
    match &g.display {
        packets::RecipeDisplay::Shaped { width, height, slots, result, .. } => {
            assert_eq!((*width, *height), (2, 2));
            assert_eq!(slots.len(), 4);
            assert_eq!(*result, packets::SlotDisplay::ItemStack { item: table.0, count: table.1 });
        }
        other => panic!("crafting_table ghost display must be shaped, got {other:?}"),
    }
    let c = settled.expect("ghost must be followed by a window-0 content sync");
    assert_eq!(c.slots[0], packets::Slot::empty(), "ghost preview must not settle a result");
    for i in 1..=4 {
        assert_eq!(c.slots[i], packets::Slot::empty(), "grid slot {i} stays empty on ghost");
    }
    assert_eq!(c.slots[36], packets::Slot { item_id: stone, count: 64, potion: None, components: Vec::new(), removed: Vec::new() }, "backpack untouched by ghost");
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}
