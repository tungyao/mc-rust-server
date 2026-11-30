//! P92：配方书 e2e（Join 后收到 UpdateRecipes 0x88 全量 1185 → Add 0x4B → Settings 0x4D）。
//! 与 P78/P81/P82 同口径：显式 `.with_recipe_book(true)`——旧入口默认关闭，
//! 保证既有包流一字不变。无 drops/hub 配置（Join 序列干净，内容静态直写）。
mod common;

use common::*;
use mc_network::{NetConfig, PlayEvent, RECIPE_BOOK_ENTRY_COUNT, UPDATE_RECIPES_ENTRY_COUNT};
use mc_protocol::packets;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

/// 读一个 0x88 并精确解码（包序确定：Join 后首包）。
async fn read_update(stream: &mut tokio::net::TcpStream, who: &str) -> packets::UpdateRecipes {
    let (id, payload) = read_frame_timeout(stream, Duration::from_secs(15)).await.unwrap();
    assert_eq!(id, packets::PLAY_UPDATE_RECIPES_S2C_ID, "{who} must get UpdateRecipes, got {id:#04x}");
    assert_eq!(id, 0x88, "update_recipes packet id must be 136 (0x88)");
    let (v, used) = packets::UpdateRecipes::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len(), "UpdateRecipes body must be consumed exactly");
    v
}

/// 读一个 0x4B 并精确解码（UpdateRecipes 之后，包序确定）。
async fn read_add(stream: &mut tokio::net::TcpStream, who: &str) -> packets::RecipeBookAdd {
    let (id, payload) = read_frame_timeout(stream, Duration::from_secs(15)).await.unwrap();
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
    let config = NetConfig::new(100, "p92-recipe".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_play_events(tx)
        .with_recipe_book(true);
    let addr = spawn_server(config).await;

    let mut a = login_and_join(addr, "RecipePlayer", 2).await;
    // P92 包序 pin：0x88 → 0x4B → 0x4D。
    assert_eq!(
        mc_network::join_recipe_book_packet_order(),
        [0x88, 0x4B, 0x4D],
        "join order must be UpdateRecipes then Add then Settings"
    );
    // UpdateRecipes：exact 1185 条。
    let update = read_update(&mut a, "A(update)").await;
    assert_eq!(update.recipes.len(), 1185);
    assert_eq!(update.recipes.len(), UPDATE_RECIPES_ENTRY_COUNT);
    assert_eq!(update.recipes.len(), mc_world::crafting::RECIPES.len());
    // Add：replace=true + exact 1185 条（字面量 + 常量双 pin）。
    let add = read_add(&mut a, "A(add)").await;
    assert!(add.replace, "join add must be a full replace");
    assert_eq!(add.entries.len(), 1185);
    assert_eq!(add.entries.len(), RECIPE_BOOK_ENTRY_COUNT);
    assert_eq!(add.entries.len(), mc_world::crafting::RECIPES.len());
    // 首条即表序；全条目 flags 全 0 + category 真值 + 名非空 + group 真值。
    assert_eq!(add.entries[0].name, mc_world::crafting::RECIPES[0].name);
    for (e, r) in add.entries.iter().zip(mc_world::crafting::RECIPES.iter()) {
        assert_eq!(e.flags, 0);
        assert_eq!(e.category, r.category, "category must follow table {}", r.name);
        assert!(!e.name.is_empty());
    }
    for (u, r) in update.recipes.iter().zip(mc_world::crafting::RECIPES.iter()) {
        let (ug, uc) = match u {
            packets::UpdateRecipe::Shapeless { group, category, .. } => (group, *category),
            packets::UpdateRecipe::Shaped { group, category, .. } => (group, *category),
            packets::UpdateRecipe::Furnace { group, category, .. } => (group, *category),
        };
        assert_eq!(uc, r.category, "update category must follow table {}", r.name);
        assert_eq!(ug, r.group, "update group must follow table {}", r.name);
    }
    // Settings：P92 crafting_open=true，其余关（[1,0,0,0,0,0,0,0]）。
    let settings = read_settings(&mut a, "A(settings)").await;
    assert_eq!(settings, packets::RecipeBookSettings::default_crafting_open());
    assert!(settings.crafting_open && !settings.crafting_filtering);
    assert!(!settings.furnace_open && !settings.furnace_filtering);
    assert!(!settings.blast_furnace_open && !settings.blast_furnace_filtering);
    assert!(!settings.smoker_open && !settings.smoker_filtering);
    // crafting 分类四页非全零 + exact 分布 493/120/108/464（building/redstone/equipment/misc）。
    let mut counts = [0usize; 4];
    for e in &add.entries {
        match e.category {
            0 | 1 | 2 | 3 => counts[e.category as usize] += 1,
            other => panic!("unexpected category {other}"),
        }
    }
    assert!(counts.iter().all(|&c| c > 0), "crafting four pages must be non-empty: {counts:?}");
    assert_eq!(counts, [493, 120, 108, 464], "category distribution exact pin");
    let mut ucounts = [0usize; 4];
    for u in &update.recipes {
        let c = match u {
            packets::UpdateRecipe::Shapeless { category, .. } => *category,
            packets::UpdateRecipe::Shaped { category, .. } => *category,
            packets::UpdateRecipe::Furnace { .. } => panic!("production has no furnace"),
        };
        match c {
            0 | 1 | 2 | 3 => ucounts[c as usize] += 1,
            other => panic!("unexpected update category {other}"),
        }
    }
    assert_eq!(ucounts, [493, 120, 108, 464]);
    // 定形/无序分布与表一致（生产包只有 0/1）。
    let shaped_n = mc_world::crafting::RECIPES.iter().filter(|r| r.shaped).count();
    let shaped_seen = add.entries.iter().filter(|e| matches!(
        e.display, packets::RecipeDisplay::Shaped { .. })).count();
    assert!(shaped_n > 0 && shaped_n < 1185);
    assert_eq!(shaped_n, 827);
    assert_eq!(shaped_seen, shaped_n);
    let ushaped = update.recipes.iter().filter(|r| matches!(
        r, packets::UpdateRecipe::Shaped { .. })).count();
    assert_eq!(ushaped, shaped_n);
}
