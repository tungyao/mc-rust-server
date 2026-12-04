//! P93：配方书 e2e（Join 后收到 UpdateRecipes 0x88 空真形 →
//! 真格式 Add 0x4B 全量 1185（replace=true）→ Settings 0x4D crafting_open）。
//! 与 P78/P81/P82 同口径：显式 `.with_recipe_book(true)`——旧入口默认关闭，
//! 保证既有包流一字不变。无 drops/hub 配置（Join 序列干净，内容静态直写）。
mod common;

use common::*;
use mc_network::{NetConfig, PlayEvent};
use mc_protocol::packets;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

/// 读一个 0x88 并精确校验（包序确定：Join 后首包）。
/// 空真形 `[0x00, 0x00]`（空 map + 空 set，原版精确消费；真内容后续接）。
async fn read_update(stream: &mut tokio::net::TcpStream, who: &str) {
    let (id, payload) = read_frame_timeout(stream, Duration::from_secs(15)).await.unwrap();
    assert_eq!(id, packets::PLAY_UPDATE_RECIPES_S2C_ID, "{who} must get UpdateRecipes, got {id:#04x}");
    assert_eq!(id, 0x88, "update_recipes packet id must be 136 (0x88)");
    assert_eq!(payload, vec![0x00, 0x00], "{who} must get empty true-shape update_recipes");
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
    // UpdateRecipes：空真形。
    read_update(&mut a, "A(update)").await;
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
    // 构建器与表映射（不上路线的 UpdateRecipes  legacy 构建器仍 pin 组/分类）。
    let update = mc_network::update_recipes_entries();
    assert_eq!(update.recipes.len(), 1185);
    for (u, r) in update.recipes.iter().zip(mc_world::crafting::RECIPES.iter()) {
        let (ug, uc) = match u {
            packets::UpdateRecipe::Shapeless { group, category, .. } => (group, *category),
            packets::UpdateRecipe::Shaped { group, category, .. } => (group, *category),
            packets::UpdateRecipe::Furnace { group, category, .. } => (group, *category),
        };
        assert_eq!(uc, r.category, "update category must follow table {}", r.name);
        assert_eq!(ug, r.group, "update group must follow table {}", r.name);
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
