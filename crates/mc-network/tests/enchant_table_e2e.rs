//! P106 附魔台 e2e：右键方块开窗 13（menu=13）→ 放工具 + 青金石 → 取回带
//! `enchantments`/glint 组件的结果；开关关闭时无 OpenScreen 且 click 原样忽略。
mod common;

use common::*;
use mc_network::{ChunkCache, DropState, NetConfig};
use mc_protocol::{packets, write_varint};
use mc_world::{MutableWorld, PlayerInventory, WorldGen, DEFAULT_SEED};
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Duration;

fn click_frame(container: i32, state: i32, slot: i16, button: u8, ty: u8) -> Vec<u8> {
    let mut b = Vec::new();
    write_varint(container, &mut b);
    write_varint(state, &mut b);
    b.extend_from_slice(&slot.to_be_bytes());
    b.push(button);
    write_varint(ty as i32, &mut b);
    write_varint(0, &mut b);
    b.push(0);
    b
}

async fn send_click(s: &mut tokio::net::TcpStream, state: i32, slot: i16, button: u8, ty: u8) {
    let frame = click_frame(mc_world::enchanting::WINDOW_ID, state, slot, button, ty);
    mc_network::framing::write_packet(s, packets::PLAY_CLICK_CONTAINER_C2S_ID, &frame)
        .await
        .unwrap();
}

async fn read_content(s: &mut tokio::net::TcpStream, window: i32) -> packets::SetContainerContent {
    for _ in 0..40 {
        let (id, body) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            let c = packets::SetContainerContent::decode_body(&body).unwrap().0;
            if c.window_id == window {
                return c;
            }
        }
    }
    panic!("no content for window {window}");
}

async fn serve_enchant(
    dir: &std::path::Path,
    enabled: bool,
) -> (
    std::net::SocketAddr,
    Arc<DropState>,
    Arc<MutableWorld>,
    Arc<mc_network::BroadcastHub>,
) {
    let mut inv = PlayerInventory::new();
    inv.set_slot(9, Some((mc_world::tools::PICKAXES[3].item_id, 1))); // 铁镐
    inv.set_slot(10, Some((mc_world::enchanting::LAPIS_ITEM_ID, 3)));
    inv.set_total_xp(mc_world::xp::xp_for_level(10));
    inv.save_to_dir(dir, "EnchantE2E", DEFAULT_SEED).unwrap();
    let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
    let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
    let drops = Arc::new(DropState::new(dir.to_path_buf(), DEFAULT_SEED));
    let hub = Arc::new(mc_network::BroadcastHub::new());
    let mut config = NetConfig::new(100, "p106-enchant".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_chunk_cache(cache)
        .with_mutable_world(Arc::clone(&mutable))
        .with_drops(Arc::clone(&drops))
        .with_hub(Arc::clone(&hub))
        .with_tool_rules(true);
    if enabled {
        config = config.with_enchant_table(true);
    }
    let addr = spawn_server(config).await;
    (addr, drops, mutable, hub)
}

async fn right_click_table(s: &mut tokio::net::TcpStream, x: i32, y: i32, z: i32) {
    let mut body = Vec::new();
    packets::UseItemOn {
        hand: 0,
        x,
        y,
        z,
        face: 1,
        cursor_x: 0.5,
        cursor_y: 1.0,
        cursor_z: 0.5,
        inside_block: false,
        world_border_hit: false,
        sequence: 71,
    }
    .encode_body(&mut body);
    mc_network::framing::write_packet(s, packets::PLAY_USE_ITEM_ON_C2S_ID, &body)
        .await
        .unwrap();
}

#[tokio::test]
async fn right_click_opens_gui_and_result_carries_enchantment_components() {
    let dir = std::env::temp_dir().join(format!("mc-p106-e2e-on-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (addr, drops, mutable, hub) = serve_enchant(&dir, true).await;
    let spawn = WorldGen::new(DEFAULT_SEED).spawn_pos();
    let (gx, gy, gz) = (spawn.0, spawn.1 - 1, spawn.2);
    mutable.set(gx, gy, gz, mc_world::enchanting::ENCHANTING_TABLE_BLOCK_ID);

    let mut s = login_and_join(addr, "EnchantE2E", 2).await;
    let (fx, fy, fz) = (spawn.0 as f64 + 0.5, spawn.1 as f64, spawn.2 as f64 + 0.5);
    send_pos_y(&mut s, fx, fy, fz).await;
    let _ = read_content(&mut s, 0).await;
    right_click_table(&mut s, gx, gy, gz).await;

    let mut open = None;
    for _ in 0..30 {
        let (id, body) = read_frame_timeout(&mut s, Duration::from_secs(5))
            .await
            .unwrap();
        if id == packets::PLAY_OPEN_SCREEN_S2C_ID {
            open = Some(packets::OpenScreen::decode_body(&body).unwrap().0);
            break;
        }
    }
    let open = open.expect("right-click must send Open Screen when enabled");
    assert_eq!((open.window_id, open.menu_type), (13, 13));
    let content = read_content(&mut s, mc_world::enchanting::WINDOW_ID).await;
    assert_eq!(content.slots.len(), 39);
    assert_eq!(
        content.slots[mc_world::enchanting::RESULT_SLOT as usize],
        packets::Slot::empty()
    );

    // 背包 SHIFT 进料（窗口槽 3/4 -> 玩家槽 9/10）。
    send_click(&mut s, 1, 3, 0, packets::CLICK_QUICK_MOVE).await;
    let _ = read_content(&mut s, 13).await;
    send_click(&mut s, 2, 4, 0, packets::CLICK_QUICK_MOVE).await;
    let content = read_content(&mut s, 13).await;
    assert_ne!(
        content.slots[mc_world::enchanting::INPUT_SLOT as usize],
        packets::Slot::empty()
    );
    assert_eq!(
        content.slots[mc_world::enchanting::LAPIS_SLOT as usize].item_id,
        mc_world::enchanting::LAPIS_ITEM_ID
    );
    let result = content.slots[mc_world::enchanting::RESULT_SLOT as usize].clone();
    assert!(
        result.enchantments().is_some(),
        "result slot preview must carry enchantments"
    );
    assert_eq!(result.glint(), Some(true));

    let mut conn = None;
    for _ in 0..50 {
        conn = hub.find_conn_by_name("EnchantE2E");
        if conn.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let conn = conn.expect("join must register connection");
    let xp_before = drops
        .with_inventory(conn, |inv| inv.total_xp())
        .unwrap_or(0);
    send_click(
        &mut s,
        3,
        mc_world::enchanting::RESULT_SLOT,
        0,
        packets::CLICK_PICKUP,
    )
    .await;
    let content = read_content(&mut s, 13).await;
    let carried = content.carried.clone();
    assert!(
        carried.enchantments().is_some(),
        "carried result must carry enchantments"
    );
    assert_eq!(carried.glint(), Some(true));
    let xp_after = drops
        .with_inventory(conn, |inv| inv.total_xp())
        .unwrap_or(0);
    assert!(xp_after < xp_before, "taking result must consume XP");
    let session = drops.enchant_session(conn).unwrap();
    assert!(session.input.is_none(), "one input consumed");

    // 组件驱动 tools 判定（连旧连接开关为 None 也照样生效）。
    let ench = mc_world::enchanting::tool_enchant_from_components(&carried.components);
    assert!(ench.is_some());
    assert_eq!(drops.tool_enchant(conn), mc_world::tools::ToolEnchant::None);
    let coal = mc_registry::block_id("minecraft:coal_ore").unwrap() as u16;
    let pick = mc_world::tools::PICKAXES[3].item_id;
    let plain = mc_world::tools::drops_for_block_with_tool(
        coal,
        0,
        40,
        0,
        777,
        Some(pick),
        mc_world::tools::ToolEnchant::None,
    );
    let enchanted =
        mc_world::tools::drops_for_block_with_tool(coal, 0, 40, 0, 777, Some(pick), ench.unwrap());
    if ench == Some(mc_world::tools::ToolEnchant::Fortune) {
        assert!(enchanted[0].count >= plain[0].count);
    } else {
        assert_ne!(enchanted, plain, "silk touch changes drop");
    }
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// P113：真实世界书架 power（3 本、间隙挖空）驱动候选，
/// 且 ContainerButtonClick(0x11) 选行后预览锁定该行。
#[tokio::test]
async fn bookshelf_power_and_button_click_selects_row() {
    let dir = std::env::temp_dir().join(format!("mc-p113-enchant-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (addr, _drops, mutable, _hub) = serve_enchant(&dir, true).await;
    let spawn = WorldGen::new(DEFAULT_SEED).spawn_pos();
    let (gx, gy, gz) = (spawn.0, spawn.1 - 1, spawn.2);
    mutable.set(gx, gy, gz, mc_world::enchanting::ENCHANTING_TABLE_BLOCK_ID);
    // 放 3 本书架（两层）并挖空对应间隙格，保证 power=3。
    for (dx, dy, dz) in [(2, 0, 0), (2, 1, 0), (0, 0, 2)] {
        mutable.set(gx + dx / 2, gy + dy, gz + dz / 2, mc_world::AIR_BLOCK_ID);
        mutable.set(gx + dx, gy + dy, gz + dz, mc_world::enchanting::BOOKSHELF_BLOCK_ID);
    }
    assert_eq!(mc_world::enchanting::bookshelf_power_at(&mutable, gx, gy, gz), 3);

    let mut s = login_and_join(addr, "EnchantE2E", 2).await;
    let (fx, fy, fz) = (spawn.0 as f64 + 0.5, spawn.1 as f64, spawn.2 as f64 + 0.5);
    send_pos_y(&mut s, fx, fy, fz).await;
    let _ = read_content(&mut s, 0).await;
    right_click_table(&mut s, gx, gy, gz).await;
    let _ = read_content(&mut s, mc_world::enchanting::WINDOW_ID).await;
    // SHIFT 进料：铁镐 + 3 青金石（窗口槽 3/4，state 1/2 沿用首个用例口径）。
    send_click(&mut s, 1, 3, 0, packets::CLICK_QUICK_MOVE).await;
    let _ = read_content(&mut s, 13).await;
    send_click(&mut s, 2, 4, 0, packets::CLICK_QUICK_MOVE).await;
    let content = read_content(&mut s, 13).await;
    assert!(
        content.slots[mc_world::enchanting::RESULT_SLOT as usize]
            .enchantments()
            .is_some(),
        "power-driven best-affordable preview must exist"
    );
    // ContainerButtonClick 选第 0 行：包体 = container VarInt + button VarInt。
    let mut body = Vec::new();
    write_varint(mc_world::enchanting::WINDOW_ID, &mut body);
    write_varint(0, &mut body);
    mc_network::framing::write_packet(
        &mut s,
        packets::PLAY_CONTAINER_BUTTON_CLICK_C2S_ID,
        &body,
    )
    .await
    .unwrap();
    let content = read_content(&mut s, 13).await;
    let pick = mc_world::tools::PICKAXES[3].item_id;
    let cand0 =
        mc_world::enchanting::candidate_at_slot(pick, DEFAULT_SEED, 10, 3, 3, 0).expect("row0");
    assert_eq!(
        content.slots[mc_world::enchanting::RESULT_SLOT as usize].enchantments(),
        Some(vec![(cand0.def.holder, cand0.level)]),
        "button row 0 must lock preview to power-3 candidate 0"
    );
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn disabled_toggle_emits_no_gui_and_ignores_window_13_clicks() {
    let dir = std::env::temp_dir().join(format!("mc-p106-e2e-off-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (addr, drops, mutable, hub) = serve_enchant(&dir, false).await;
    let spawn = WorldGen::new(DEFAULT_SEED).spawn_pos();
    let (gx, gy, gz) = (spawn.0, spawn.1 - 1, spawn.2);
    mutable.set(gx, gy, gz, mc_world::enchanting::ENCHANTING_TABLE_BLOCK_ID);
    let mut s = login_and_join(addr, "NoEnchantE2E", 2).await;
    let (fx, fy, fz) = (spawn.0 as f64 + 0.5, spawn.1 as f64, spawn.2 as f64 + 0.5);
    send_pos_y(&mut s, fx, fy, fz).await;
    let _ = read_content(&mut s, 0).await;
    right_click_table(&mut s, gx, gy, gz).await;
    // 开关关闭：允许其它路径的常规包，但绝不能有 Open Screen / window-13 Content。
    for _ in 0..12 {
        match tokio::time::timeout(Duration::from_millis(120), read_frame(&mut s)).await {
            Ok(Ok((id, body))) => {
                assert_ne!(
                    id,
                    packets::PLAY_OPEN_SCREEN_S2C_ID,
                    "disabled toggle must not open GUI"
                );
                if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
                    let c = packets::SetContainerContent::decode_body(&body).unwrap().0;
                    assert_ne!(c.window_id, mc_world::enchanting::WINDOW_ID);
                }
            }
            _ => break,
        }
    }
    send_click(&mut s, 1, 3, 0, packets::CLICK_QUICK_MOVE).await;
    for _ in 0..8 {
        match tokio::time::timeout(Duration::from_millis(120), read_frame(&mut s)).await {
            Ok(Ok((id, body))) => {
                assert_ne!(id, packets::PLAY_OPEN_SCREEN_S2C_ID);
                if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
                    let c = packets::SetContainerContent::decode_body(&body).unwrap().0;
                    assert_ne!(
                        c.window_id,
                        mc_world::enchanting::WINDOW_ID,
                        "window-13 clicks must be ignored"
                    );
                }
            }
            _ => break,
        }
    }
    let conn = hub.find_conn_by_name("NoEnchantE2E").expect("joined");
    assert!(drops.enchant_session(conn).is_none());
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}
