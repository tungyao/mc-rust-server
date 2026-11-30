//! P83：配方书 e2e（Join 后收到 Settings 全关 + Add 全量 1185）。
//! 与 P78/P81/P82 同口径：显式 `.with_recipe_book(true)`——旧入口默认关闭，
//! 保证既有包流一字不变。无 drops/hub 配置（Join 序列干净，内容静态直写）。
mod common;

use common::*;
use mc_network::{NetConfig, PlayEvent, RECIPE_BOOK_ENTRY_COUNT};
use mc_protocol::packets;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

/// 读一个 0x4D 并精确解码（包序确定：Join 后无其它包，见 P78 注释）。
async fn read_settings(stream: &mut tokio::net::TcpStream, who: &str) -> packets::RecipeBookSettings {
    let (id, payload) = read_frame_timeout(stream, Duration::from_secs(10)).await.unwrap();
    assert_eq!(id, packets::PLAY_RECIPE_BOOK_SETTINGS_S2C_ID, "{who} must get RecipeBookSettings, got {id:#04x}");
    assert_eq!(id, 0x4D, "recipe_book_settings packet id must be 77 (0x4D)");
    let (v, used) = packets::RecipeBookSettings::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len(), "RecipeBookSettings body must be consumed exactly");
    assert_eq!(payload.len(), 8, "settings body must be 8 bools");
    v
}

/// 读一个 0x4B 并精确解码（Settings 之后，包序确定）。
async fn read_add(stream: &mut tokio::net::TcpStream, who: &str) -> packets::RecipeBookAdd {
    let (id, payload) = read_frame_timeout(stream, Duration::from_secs(15)).await.unwrap();
    assert_eq!(id, packets::PLAY_RECIPE_BOOK_ADD_S2C_ID, "{who} must get RecipeBookAdd, got {id:#04x}");
    assert_eq!(id, 0x4B, "recipe_book_add packet id must be 75 (0x4B)");
    let (v, used) = packets::RecipeBookAdd::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len(), "RecipeBookAdd body must be consumed exactly");
    v
}

#[tokio::test]
async fn join_sends_closed_settings_and_full_1185_add() {
    let (tx, _rx) = crossbeam_channel::unbounded::<PlayEvent>();
    let config = NetConfig::new(100, "p83-recipe".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_play_events(tx)
        .with_recipe_book(true);
    let addr = spawn_server(config).await;

    let mut a = login_and_join(addr, "RecipePlayer", 2).await;
    // Settings：全关（过滤关闭），8×0x00。
    let settings = read_settings(&mut a, "A(settings)").await;
    assert_eq!(settings, packets::RecipeBookSettings::default_closed());
    assert!(!settings.crafting_open && !settings.crafting_filtering);
    assert!(!settings.furnace_open && !settings.furnace_filtering);
    assert!(!settings.blast_furnace_open && !settings.blast_furnace_filtering);
    assert!(!settings.smoker_open && !settings.smoker_filtering);
    // Add：replace=true + exact 1185 条（字面量 + 常量双 pin）。
    let add = read_add(&mut a, "A(add)").await;
    assert!(add.replace, "join add must be a full replace");
    assert_eq!(add.entries.len(), 1185);
    assert_eq!(add.entries.len(), RECIPE_BOOK_ENTRY_COUNT);
    assert_eq!(add.entries.len(), mc_world::crafting::RECIPES.len());
    // 首条即表序；全条目 flags 全 0 + category 全 3 + 名非空。
    assert_eq!(add.entries[0].name, mc_world::crafting::RECIPES[0].name);
    for e in &add.entries {
        assert_eq!(e.flags, 0);
        assert_eq!(e.category, 3);
        assert!(!e.name.is_empty());
    }
    // 定形/无序分布与表一致（生产包只有 0/1）。
    let shaped_n = mc_world::crafting::RECIPES.iter().filter(|r| r.shaped).count();
    let shaped_seen = add.entries.iter().filter(|e| matches!(
        e.display, packets::RecipeDisplay::Shaped { .. })).count();
    assert!(shaped_n > 0 && shaped_n < 1185);
    assert_eq!(shaped_seen, shaped_n);
}
