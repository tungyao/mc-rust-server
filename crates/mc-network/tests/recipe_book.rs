//! P92：配方书 e2e + 2026-11-30 真机回退（Join 后收到 UpdateRecipes 0x88 全量 1185
//! → 空 Add 0x4B（replace=true + 0 条目，1185 自定格式被原版拒绝后回退，P93 真格式前
//! 保底可解）→ Settings 0x4D）。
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
/// 2026-11-30 真机回退：只收空真形 `[0x00, 0x00]`（空 map + 空 set），不再是 1185 条目。
async fn read_update(stream: &mut tokio::net::TcpStream, who: &str) {
    let (id, payload) = read_frame_timeout(stream, Duration::from_secs(15)).await.unwrap();
    assert_eq!(id, packets::PLAY_UPDATE_RECIPES_S2C_ID, "{who} must get UpdateRecipes, got {id:#04x}");
    assert_eq!(id, 0x88, "update_recipes packet id must be 136 (0x88)");
    assert_eq!(payload, vec![0x00, 0x00], "{who} must get empty true-shape update_recipes");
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
    // UpdateRecipes：空真形（P93 真格式前保底可解）。
    read_update(&mut a, "A(update)").await;
    // Add：空 replace（replace=true + 0 条目；真机证伪 1185 自定格式后回退）。
    let add = read_add(&mut a, "A(add)").await;
    assert!(add.replace, "join add must be a full replace");
    assert!(add.entries.is_empty(), "join add must be empty until P93 true format");
    // 构建器保留给 P93（不上路线）：表映射仍全量 pin，以构建器为准。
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
    // Settings：P92 crafting_open=true，其余关（[1,0,0,0,0,0,0,0]）。
    let settings = read_settings(&mut a, "A(settings)").await;
    assert_eq!(settings, packets::RecipeBookSettings::default_crafting_open());
    assert!(settings.crafting_open && !settings.crafting_filtering);
    assert!(!settings.furnace_open && !settings.furnace_filtering);
    assert!(!settings.blast_furnace_open && !settings.blast_furnace_filtering);
    assert!(!settings.smoker_open && !settings.smoker_filtering);
    // crafting 分类四页非全零 + exact 分布 493/120/108/464（building/redstone/equipment/misc，
    // 以 UpdateRecipes 为准；Add 在 P93 真格式前为空）。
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
    // 定形/无序分布与表一致（UpdateRecipes 为准；Add 在 P93 真格式前为空）。
    let shaped_n = mc_world::crafting::RECIPES.iter().filter(|r| r.shaped).count();
    assert!(shaped_n > 0 && shaped_n < 1185);
    assert_eq!(shaped_n, 827);
    let ushaped = update.recipes.iter().filter(|r| matches!(
        r, packets::UpdateRecipe::Shaped { .. })).count();
    assert_eq!(ushaped, shaped_n);
}
