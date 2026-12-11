//! P106 附魔台 e2e：右键方块开窗 13（menu=13）→ 放工具 + 青金石 → 取回带
//! `enchantments`/glint 组件的结果；开关关闭时无 OpenScreen 且 click 原样忽略。
//! P118：开窗后全量 ContainerData(0x13)×10 与候选等级一致；进料/改青金石
//! 只差分发变化属性；开关关闭时无 window-13 数据包。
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

/// P118：读一个同步阶段（Open 以选填、Content(window 13)、ContainerData）。
/// 收集到 `want_data` 个 0x13 包（window=13）后停止；其它包跳过，
/// 内容已见后的单帧超时/总期限用于「差分应为 0」阶段收尾。
struct EnchantPhase {
    open: Option<packets::OpenScreen>,
    content: Option<packets::SetContainerContent>,
    data: Vec<packets::SetContainerData>,
}

async fn read_enchant_phase(
    s: &mut tokio::net::TcpStream,
    want_open: bool,
    want_data: usize,
) -> EnchantPhase {
    let mut phase = EnchantPhase { open: None, content: None, data: Vec::new() };
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        if phase.data.len() >= want_data
            && phase.content.is_some()
            && (!want_open || phase.open.is_some())
        {
            break;
        }
        if std::time::Instant::now() >= deadline {
            break;
        }
        let timeout = if phase.content.is_some() {
            Duration::from_millis(400)
        } else {
            Duration::from_secs(2)
        };
        match read_frame_timeout(s, timeout).await {
            Ok((id, body)) => {
                if id == packets::PLAY_OPEN_SCREEN_S2C_ID {
                    phase.open = Some(packets::OpenScreen::decode_body(&body).unwrap().0);
                } else if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
                    let c = packets::SetContainerContent::decode_body(&body).unwrap().0;
                    if c.window_id == mc_world::enchanting::WINDOW_ID && phase.content.is_none() {
                        phase.content = Some(c);
                    }
                } else if id == packets::PLAY_SET_CONTAINER_DATA_S2C_ID {
                    let d = packets::SetContainerData::decode_body(&body).unwrap().0;
                    assert_eq!(d.window_id, mc_world::enchanting::WINDOW_ID);
                    phase.data.push(d);
                }
            }
            Err(_) if phase.content.is_some() => break,
            Err(_) => {}
        }
    }
    phase
}

fn changed_props(
    before: &[i16; mc_world::enchanting::CONTAINER_DATA_COUNT],
    after: &[i16; mc_world::enchanting::CONTAINER_DATA_COUNT],
) -> Vec<i16> {
    (0..mc_world::enchanting::CONTAINER_DATA_COUNT)
        .filter(|&i| before[i] != after[i])
        .map(|i| i as i16)
        .collect()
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

/// P118 e2e：开窗全量 10 属性 -> 进料（铁镐/青金石）差分 ->
/// 右键青金石槽改数量（3->1）只发变化属性；客户端状态恒等于
/// `container_data_values` 纯函数（power=0：书架圈清空保证无书架）。
#[tokio::test]
async fn container_data_full_on_open_and_diff_only_on_changes() {
    let dir = std::env::temp_dir().join(format!("mc-p118-enchant-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (addr, _drops, mutable, _hub) = serve_enchant(&dir, true).await;
    let spawn = WorldGen::new(DEFAULT_SEED).spawn_pos();
    let (gx, gy, gz) = (spawn.0, spawn.1 - 1, spawn.2);
    mutable.set(gx, gy, gz, mc_world::enchanting::ENCHANTING_TABLE_BLOCK_ID);
    // 清空书架圈（2 格圈 × 两层），保证 power=0 的确定性候选。
    for dy in 0..=1i32 {
        for dx in -2..=2i32 {
            for dz in -2..=2i32 {
                if dx != 0 || dy != 0 || dz != 0 {
                    mutable.set(gx + dx, gy + dy, gz + dz, mc_world::AIR_BLOCK_ID);
                }
            }
        }
    }
    assert_eq!(mc_world::enchanting::bookshelf_power_at(&mutable, gx, gy, gz), 0);

    let pick = mc_world::tools::PICKAXES[3].item_id;
    let pick_stack = mc_world::inventory_components::StackWithComponents {
        item_id: pick,
        count: 1,
        potion: None,
        components: Vec::new(),
        removed: Vec::new(),
    };
    let expected = |input: bool, lapis: i32| {
        mc_world::enchanting::container_data_values(
            input.then_some(&pick_stack),
            lapis,
            10,
            DEFAULT_SEED,
            0,
        )
    };

    let mut s = login_and_join(addr, "EnchantE2E", 2).await;
    let (fx, fy, fz) = (spawn.0 as f64 + 0.5, spawn.1 as f64, spawn.2 as f64 + 0.5);
    send_pos_y(&mut s, fx, fy, fz).await;
    let _ = read_content(&mut s, 0).await;
    right_click_table(&mut s, gx, gy, gz).await;

    // 开窗：Open + Content + 全量 10 个 ContainerData（属性 0..9 顺序）。
    let phase = read_enchant_phase(&mut s, true, mc_world::enchanting::CONTAINER_DATA_COUNT).await;
    let open = phase.open.expect("right-click must send Open Screen");
    assert_eq!((open.window_id, open.menu_type), (13, 13));
    let content = phase.content.expect("open must send window-13 content");
    assert_eq!(content.slots.len(), 39);
    let mut client = [0i16; mc_world::enchanting::CONTAINER_DATA_COUNT];
    let mut props = Vec::new();
    for d in &phase.data {
        props.push(d.property);
        client[d.property as usize] = d.value;
    }
    assert_eq!(props, (0..10).collect::<Vec<i16>>(), "full send must be properties 0..9 in order");
    assert_eq!(
        client,
        [0, 0, 0, DEFAULT_SEED as i16, -1, -1, -1, -1, -1, -1],
        "empty table: costs 0, seed truncated, clues -1"
    );

    // 进铁镐（窗口槽 3 SHIFT）：差分只发变化属性，应用后等于候选值。
    let want = expected(true, 0);
    let changed = changed_props(&client, &want);
    assert!(!changed.is_empty(), "placing input must change container data");
    send_click(&mut s, 1, 3, 0, packets::CLICK_QUICK_MOVE).await;
    let phase = read_enchant_phase(&mut s, false, changed.len()).await;
    assert!(phase.content.is_some(), "input click must resend content");
    assert_eq!(
        phase.data.iter().map(|d| d.property).collect::<Vec<i16>>(),
        changed,
        "input placement must diff exactly the changed properties"
    );
    for d in &phase.data {
        client[d.property as usize] = d.value;
    }
    assert_eq!(client, want);

    // 进 3 青金石（窗口槽 4 SHIFT）：costs 与候选等级一致（power=0 -> [1,2,3]）。
    let want = expected(true, 3);
    let changed = changed_props(&client, &want);
    send_click(&mut s, 2, 4, 0, packets::CLICK_QUICK_MOVE).await;
    let phase = read_enchant_phase(&mut s, false, changed.len()).await;
    assert_eq!(
        phase.data.iter().map(|d| d.property).collect::<Vec<i16>>(),
        changed,
        "lapis placement must diff exactly the changed properties"
    );
    for d in &phase.data {
        client[d.property as usize] = d.value;
    }
    assert_eq!(client, want);
    assert_eq!(
        &client[mc_world::enchanting::DATA_PROP_COST_BASE..mc_world::enchanting::DATA_PROP_COST_BASE + 3],
        &[1, 2, 3],
        "power-0 candidate levels must match the synced costs"
    );
    for (i, c) in mc_world::enchanting::candidates(pick, DEFAULT_SEED, 10, 3, 0).iter().enumerate() {
        let c = c.unwrap();
        assert_eq!(client[mc_world::enchanting::DATA_PROP_CLUE_BASE + i] as i32, c.def.holder);
        assert_eq!(client[mc_world::enchanting::DATA_PROP_LEVEL_BASE + i] as i32, c.level);
    }

    // 右键青金石槽拿一半（3 -> 1 留槽）：差分只发与 lapis=3 相比变化的属性。
    let want1 = expected(true, 1);
    let changed = changed_props(&client, &want1);
    assert!(!changed.is_empty(), "lapis 3->1 must change at least one clue property");
    send_click(&mut s, 3, mc_world::enchanting::LAPIS_SLOT, 1, packets::CLICK_PICKUP).await;
    let phase = read_enchant_phase(&mut s, false, changed.len()).await;
    assert!(phase.content.is_some());
    assert_eq!(
        phase.data.iter().map(|d| d.property).collect::<Vec<i16>>(),
        changed,
        "changing lapis count must emit only the changed properties"
    );
    for d in &phase.data {
        assert_eq!(d.value, want1[d.property as usize]);
        client[d.property as usize] = d.value;
    }
    assert_eq!(client, want1);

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
    // 开关关闭：允许其它路径的常规包，但绝不能有 Open Screen / window-13
    // Content / window-13 ContainerData（旧包流不变，零数据包）。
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
                if id == packets::PLAY_SET_CONTAINER_DATA_S2C_ID {
                    let d = packets::SetContainerData::decode_body(&body).unwrap().0;
                    assert_ne!(
                        d.window_id,
                        mc_world::enchanting::WINDOW_ID,
                        "disabled toggle must not send enchant container data"
                    );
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
                if id == packets::PLAY_SET_CONTAINER_DATA_S2C_ID {
                    let d = packets::SetContainerData::decode_body(&body).unwrap().0;
                    assert_ne!(
                        d.window_id,
                        mc_world::enchanting::WINDOW_ID,
                        "window-13 clicks must be ignored (no container data)"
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
