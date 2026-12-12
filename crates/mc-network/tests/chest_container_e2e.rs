//! P96 箱子容器 socket e2e：放箱（不开窗）→ 右键开窗 6（menu=generic_9x3=2）→
//! 存入物品 → C2S 关闭 → 重开物品还在 → 破坏箱子内容+箱身掉落生成实体；
//! 开关关闭时右键箱子回退现状（只 Ack、无 OpenScreen、不断线）。
//! P115 追加：双格箱 54 槽开窗/存取映射/破坏一半保留另一半、双观看者
//! 单槽实时同步（SetContainerSlot）、开窗时 0x06 BlockEntityData。
mod common;

use common::*;
use mc_network::{login_route::chest::WINDOW_ID, BroadcastHub, ChunkCache, DropState, NetConfig};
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
    b.push(0); // carried：空栈 count=0
    b
}

async fn send_click(s: &mut tokio::net::TcpStream, state: i32, slot: i16, button: u8, ty: u8) {
    let frame = click_frame(WINDOW_ID, state, slot, button, ty);
    mc_network::framing::write_packet(s, packets::PLAY_CLICK_CONTAINER_C2S_ID, &frame)
        .await
        .unwrap();
}

async fn read_content_window(
    s: &mut tokio::net::TcpStream,
    window: i32,
) -> packets::SetContainerContent {
    for _ in 0..40 {
        let (id, body) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            let c = packets::SetContainerContent::decode_body(&body).unwrap().0;
            if c.window_id == window {
                return c;
            }
        }
    }
    panic!("no content packet for window {window}");
}

fn spawn_block() -> (i32, i32, i32) {
    let p = WorldGen::new(DEFAULT_SEED).spawn_pos();
    (p.0, p.1, p.2)
}

/// 放箱：对出生点下方地面 face=1 使用手持箱插入物品；读到 Ack 为止并返回。
/// 放箱本身不开窗（原版口径，与工作台的放置即开窗不同）。
async fn place_chest(s: &mut tokio::net::TcpStream) -> Vec<i32> {
    let (sx, sy, sz) = spawn_block();
    place_chest_on(s, sx, sy, sz, true).await
}

/// 在 (tx,ty,tz) 格子下方的地面上放一只箱子（ty 为箱子格子 Y）。
/// `drain_join` 时先读 Join 后的背包全量同步（已有连接的后续放置不再读）。
async fn place_chest_on(
    s: &mut tokio::net::TcpStream,
    tx: i32,
    ty: i32,
    tz: i32,
    drain_join: bool,
) -> Vec<i32> {
    send_pos_y(s, tx as f64 + 0.5, ty as f64, tz as f64 + 0.5).await;
    if drain_join {
        let _ = read_content_window(s, 0).await; // Join 后的背包全量同步
    }
    let mut body = Vec::new();
    packets::UseItemOn {
        hand: 0,
        x: tx,
        y: ty - 1,
        z: tz,
        face: 1,
        cursor_x: 0.5,
        cursor_y: 1.0,
        cursor_z: 0.5,
        inside_block: false,
        world_border_hit: false,
        sequence: 31,
    }
    .encode_body(&mut body);
    mc_network::framing::write_packet(s, packets::PLAY_USE_ITEM_ON_C2S_ID, &body)
        .await
        .unwrap();
    let mut ids = Vec::new();
    for _ in 0..30 {
        let (id, _body) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        ids.push(id);
        if id == packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID {
            break;
        }
    }
    ids
}

/// 右键已存在的箱子方块，读 OpenScreen + 窗口 6 全量（返回两者与期间包 id）。
async fn right_click_chest(
    s: &mut tokio::net::TcpStream,
    sequence: i32,
) -> (packets::OpenScreen, packets::SetContainerContent, Vec<i32>) {
    let (sx, sy, sz) = spawn_block();
    right_click_chest_at(s, sx, sy, sz, sequence).await
}

/// 右键任意坐标的箱子（双格任一半同理），其余同 `right_click_chest`。
async fn right_click_chest_at(
    s: &mut tokio::net::TcpStream,
    tx: i32,
    ty: i32,
    tz: i32,
    sequence: i32,
) -> (packets::OpenScreen, packets::SetContainerContent, Vec<i32>) {
    let mut body = Vec::new();
    packets::UseItemOn {
        hand: 0,
        x: tx,
        y: ty,
        z: tz,
        face: 1,
        cursor_x: 0.5,
        cursor_y: 1.0,
        cursor_z: 0.5,
        inside_block: false,
        world_border_hit: false,
        sequence,
    }
    .encode_body(&mut body);
    mc_network::framing::write_packet(s, packets::PLAY_USE_ITEM_ON_C2S_ID, &body)
        .await
        .unwrap();
    let mut ids = Vec::new();
    let mut open = None;
    let mut content = None;
    for _ in 0..40 {
        let (id, body) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        ids.push(id);
        if id == packets::PLAY_OPEN_SCREEN_S2C_ID {
            open = Some(packets::OpenScreen::decode_body(&body).unwrap().0);
        }
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            let c = packets::SetContainerContent::decode_body(&body).unwrap().0;
            if c.window_id == WINDOW_ID {
                content = Some(c);
            }
        }
        if open.is_some() && content.is_some() {
            break;
        }
    }
    (
        open.expect("chest OpenScreen"),
        content.expect("chest content"),
        ids,
    )
}

async fn serve_chest(
    dir: &std::path::Path,
    user: &str,
    enabled: bool,
) -> (std::net::SocketAddr, Arc<DropState>, Arc<MutableWorld>) {
    let mut inv = PlayerInventory::new();
    // 两只箱子（双格测试要放相邻一对）；石头供双格两半各存一种物品验证映射。
    inv.set_slot(36, Some((mc_world::drops::ITEM_CHEST, 2)));
    inv.set_slot(9, Some((mc_world::drops::ITEM_DIRT, 5)));
    inv.set_slot(37, Some((mc_world::drops::ITEM_STONE, 3)));
    inv.save_to_dir(dir, user, DEFAULT_SEED).unwrap();
    let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
    let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
    let drops = Arc::new(DropState::new(dir.to_path_buf(), DEFAULT_SEED));
    let config = NetConfig::new(100, "p96-chest".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_chunk_cache(cache)
        .with_mutable_world(Arc::clone(&mutable))
        .with_drops(Arc::clone(&drops))
        // hub 与生产入口一致（观看者同步/关窗通知经它投递；无 hub 时同步无处去）。
        .with_hub(Arc::new(BroadcastHub::new()))
        .with_chest_container(enabled);
    (spawn_server(config).await, drops, mutable)
}

/// P126 末影箱 socket e2e 用服务端：与 `serve_chest` 同预置，
/// 仅手持栈换成末影箱 ×2（放一只、破坏后原位再放一只验证异空间留存）。
async fn serve_ender(
    dir: &std::path::Path,
    user: &str,
) -> (std::net::SocketAddr, Arc<DropState>, Arc<MutableWorld>) {
    let mut inv = PlayerInventory::new();
    inv.set_slot(36, Some((mc_world::drops::ITEM_ENDER_CHEST, 2)));
    inv.set_slot(9, Some((mc_world::drops::ITEM_DIRT, 5)));
    inv.save_to_dir(dir, user, DEFAULT_SEED).unwrap();
    let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
    let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
    let drops = Arc::new(DropState::new(dir.to_path_buf(), DEFAULT_SEED));
    let config = NetConfig::new(100, "p126-ender".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_chunk_cache(cache)
        .with_mutable_world(Arc::clone(&mutable))
        .with_drops(Arc::clone(&drops))
        .with_hub(Arc::new(BroadcastHub::new()))
        .with_chest_container(true);
    (spawn_server(config).await, drops, mutable)
}

/// 退到目标 3 格外 STOP 挖掘，读到首个掉落实体即停（末影破坏只掉本体）。
async fn dig_block_to_air_once(
    s: &mut tokio::net::TcpStream,
    tx: i32,
    ty: i32,
    tz: i32,
) -> (usize, bool) {
    send_pos_y(s, tx as f64 + 3.5, ty as f64, tz as f64 + 0.5).await;
    let mut body = Vec::new();
    packets::PlayerAction {
        status: 3,
        x: tx,
        y: ty,
        z: tz,
        face: 1,
        sequence: 91,
    }
    .encode_body(&mut body);
    mc_network::framing::write_packet(s, packets::PLAY_PLAYER_ACTION_C2S_ID, &body)
        .await
        .unwrap();
    let mut spawns = 0usize;
    let mut saw_block_update = false;
    for _ in 0..60 {
        let (id, _body) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_BLOCK_UPDATE_S2C_ID {
            saw_block_update = true;
        }
        if id == packets::PLAY_SPAWN_ENTITY_S2C_ID {
            spawns += 1;
            if spawns >= 1 {
                break;
            }
        }
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    (spawns, saw_block_update)
}

/// P126 末影箱 socket e2e：放末影箱（不开窗）→ 右键开窗 6（menu 2 /
/// 标题 "Ender Chest"）→ 存入泥土 → 关窗 → 破坏方块只掉本体、内容
/// 不 spill → 原位再放一只并重开，异空间泥土仍在。
#[tokio::test]
async fn ender_chest_open_store_break_keeps_contents() {
    let dir = std::env::temp_dir().join(format!("mc-p126-ender-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (addr, drops, mutable) = serve_ender(&dir, "EnderE2E").await;
    let mut s = login_and_join(addr, "EnderE2E", 2).await;

    // 放末影箱：手持末影箱物品走通用放置（沿用 place_chest_on 的包序）。
    let place_ids = place_chest(&mut s).await;
    assert!(place_ids.contains(&packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID));
    assert!(
        !place_ids.contains(&packets::PLAY_OPEN_SCREEN_S2C_ID),
        "placing an ender chest must not open a GUI"
    );
    let (sx, sy, sz) = spawn_block();
    assert_eq!(mutable.get(sx, sy, sz), mc_world::drops::ENDER_CHEST_BLOCK_ID);

    // 右键：menu=generic_9x3=2、标题 Ender Chest、0x06（type=3）+ 63 槽。
    let (open, content, ids) = right_click_chest(&mut s, 44).await;
    assert_eq!(open.window_id, WINDOW_ID);
    assert_eq!(open.menu_type, 2, "generic_9x3 dual-source for ender chest");
    assert_eq!(open.title, "Ender Chest");
    assert_eq!(content.slots.len(), 63, "27 ender + 36 player slots");
    assert!(
        ids.contains(&packets::PLAY_BLOCK_ENTITY_DATA_S2C_ID),
        "opening an ender chest sends block_entity_data 0x06 (type=ender=3)"
    );

    // 存入：背包窗口 27 拿起 5 泥土 -> 异空间槽 0 放下。
    send_click(&mut s, 1, 27, 0, packets::CLICK_PICKUP).await;
    let c = read_content_window(&mut s, WINDOW_ID).await;
    assert_eq!(c.carried, stack(mc_world::drops::ITEM_DIRT, 5));
    send_click(&mut s, 2, 0, 0, packets::CLICK_PICKUP).await;
    let c = read_content_window(&mut s, WINDOW_ID).await;
    assert_eq!(c.slots[0], stack(mc_world::drops::ITEM_DIRT, 5));

    close_chest_window(&mut s).await;

    // 破坏：只掉末影箱本体 ×1，泥土不 spill（异空间留存不在掉落池）。
    let (spawns, saw_update) = dig_block_to_air_once(&mut s, sx, sy, sz).await;
    assert!(saw_update, "dig must broadcast the ender chest removal");
    assert!(spawns >= 1, "ender chest itself must drop ({spawns} spawns)");
    assert_eq!(mutable.get(sx, sy, sz), mc_world::AIR_BLOCK_ID);
    {
        let items = drops.items.lock().unwrap();
        let stacks: Vec<(i32, i32)> = items
            .ids()
            .iter()
            .filter_map(|id| items.get(*id))
            .filter(|e| {
                e.pos.0 > sx as f64 - 2.0
                    && e.pos.0 < sx as f64 + 2.0
                    && e.pos.2 > sz as f64 - 2.0
                    && e.pos.2 < sz as f64 + 2.0
            })
            .map(|e| (e.item_id, e.count))
            .collect();
        assert!(
            stacks.contains(&(mc_world::drops::ITEM_ENDER_CHEST, 1)),
            "ender chest block drop missing: {stacks:?}"
        );
        assert!(
            !stacks.contains(&(mc_world::drops::ITEM_DIRT, 5)),
            "ender contents must NOT spill on break: {stacks:?}"
        );
    }

    // 原位再放一只并重开：异空间泥土完好（破坏不删玩家键）。
    place_chest_on(&mut s, sx, sy, sz, false).await;
    assert_eq!(mutable.get(sx, sy, sz), mc_world::drops::ENDER_CHEST_BLOCK_ID);
    let (open2, content2, _ids2) = right_click_chest_at(&mut s, sx, sy, sz, 45).await;
    assert_eq!(open2.menu_type, 2);
    assert_eq!(open2.title, "Ender Chest");
    assert_eq!(
        content2.slots[0],
        stack(mc_world::drops::ITEM_DIRT, 5),
        "ender contents must survive block break + replace"
    );
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn chest_place_open_store_close_reopen_and_break_spills_contents() {
    let dir = std::env::temp_dir().join(format!("mc-p96-chest-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (addr, drops, mutable) = serve_chest(&dir, "ChestE2E", true).await;
    let mut s = login_and_join(addr, "ChestE2E", 2).await;

    // 放箱：只有 BlockUpdate/Ack，没有 OpenScreen（原版放箱不开窗）。
    let place_ids = place_chest(&mut s).await;
    assert!(place_ids.contains(&packets::PLAY_BLOCK_UPDATE_S2C_ID));
    assert!(place_ids.contains(&packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID));
    assert!(
        !place_ids.contains(&packets::PLAY_OPEN_SCREEN_S2C_ID),
        "placing a chest must not open a GUI"
    );
    let (sx, sy, sz) = spawn_block();
    assert_eq!(mutable.get(sx, sy, sz), mc_world::drops::CHEST_BLOCK_ID);

    // 右键开窗：OpenScreen(window 6, menu 2) + Content(63 槽)，无方块编辑。
    let (open, content, ids) = right_click_chest(&mut s, 44).await;
    assert_eq!(open.window_id, WINDOW_ID);
    assert_eq!(
        open.menu_type, 2,
        "generic_9x3 (dual-source, see GENERIC_9X3_MENU_TYPE_ID)"
    );
    assert_eq!(open.title, "Chest");
    assert_eq!(content.slots.len(), 63, "27 chest + 36 player slots");
    assert_eq!(
        content.slots[27],
        packets::Slot {
            item_id: mc_world::drops::ITEM_DIRT,
            count: 5,
            potion: None,
            components: Vec::new(),
            removed: Vec::new()
        },
        "window 27 mirrors backpack slot 9 (dirt x5)"
    );
    assert!(
        ids.contains(&packets::PLAY_BLOCK_ENTITY_DATA_S2C_ID),
        "P115: opening a chest sends block_entity_data 0x06 (type=chest=1)"
    );
    assert!(
        !ids.contains(&packets::PLAY_BLOCK_UPDATE_S2C_ID),
        "open must not edit blocks"
    );
    assert!(!ids.contains(&packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID));

    // 存入：背包槽 27 拿起 5 泥土 -> 箱槽 0 放下。
    send_click(&mut s, 1, 27, 0, packets::CLICK_PICKUP).await;
    let c = read_content_window(&mut s, WINDOW_ID).await;
    assert_eq!(c.carried.item_id, mc_world::drops::ITEM_DIRT);
    assert_eq!(c.carried.count, 5);
    send_click(&mut s, 2, 0, 0, packets::CLICK_PICKUP).await;
    let c = read_content_window(&mut s, WINDOW_ID).await;
    assert_eq!(
        c.slots[0],
        packets::Slot {
            item_id: mc_world::drops::ITEM_DIRT,
            count: 5,
            potion: None,
            components: Vec::new(),
            removed: Vec::new()
        }
    );
    assert_eq!(c.carried, packets::Slot::empty());

    // C2S 关闭窗口：会话回收（服务端 watching 清掉、内容按坐标留存）。
    let mut close = Vec::new();
    write_varint(WINDOW_ID, &mut close);
    mc_network::framing::write_packet(&mut s, packets::PLAY_CLOSE_CONTAINER_C2S_ID, &close)
        .await
        .unwrap();
    // 关窗本身不回包；稍等后从服务端侧确认观看关系已回收（内容仍在共享格）。
    tokio::time::sleep(Duration::from_millis(150)).await;
    {
        let items = drops.items.lock().unwrap();
        assert!(
            items.ids().is_empty(),
            "no drops may exist before breaking the chest"
        );
    }

    // 重开：全量里槽 0 仍是 5 泥土。
    let (_open2, content2, _ids2) = right_click_chest(&mut s, 45).await;
    assert_eq!(
        content2.slots[0],
        packets::Slot {
            item_id: mc_world::drops::ITEM_DIRT,
            count: 5,
            potion: None,
            components: Vec::new(),
            removed: Vec::new()
        },
        "contents must survive close + reopen"
    );

    // 破坏箱子：先退到 3 格外避免自拾，再 STOP 挖掘。
    send_pos_y(&mut s, sx as f64 + 3.5, sy as f64, sz as f64 + 0.5).await;
    let mut body = Vec::new();
    packets::PlayerAction {
        status: 3,
        x: sx,
        y: sy,
        z: sz,
        face: 1,
        sequence: 91,
    }
    .encode_body(&mut body);
    mc_network::framing::write_packet(&mut s, packets::PLAY_PLAYER_ACTION_C2S_ID, &body)
        .await
        .unwrap();
    let mut spawns = 0usize;
    let mut saw_block_update = false;
    for _ in 0..60 {
        let (id, _body) = read_frame_timeout(&mut s, Duration::from_secs(5))
            .await
            .unwrap();
        if id == packets::PLAY_BLOCK_UPDATE_S2C_ID {
            saw_block_update = true;
        }
        if id == packets::PLAY_SPAWN_ENTITY_S2C_ID {
            spawns += 1;
        }
        if spawns >= 2 {
            break;
        }
    }
    assert!(saw_block_update, "dig must broadcast the chest removal");
    assert!(
        spawns >= 2,
        "chest itself + spilled contents must spawn ({spawns} spawns)"
    );
    assert_eq!(mutable.get(sx, sy, sz), mc_world::AIR_BLOCK_ID);
    // 服务端掉落池：箱身 1 + 内容泥土 5 各成实体。
    {
        let items = drops.items.lock().unwrap();
        let stacks: Vec<(i32, i32)> = items
            .ids()
            .iter()
            .filter_map(|id| items.get(*id))
            .filter(|e| {
                e.pos.0 > sx as f64 - 2.0
                    && e.pos.0 < sx as f64 + 2.0
                    && e.pos.2 > sz as f64 - 2.0
                    && e.pos.2 < sz as f64 + 2.0
            })
            .map(|e| (e.item_id, e.count))
            .collect();
        assert!(
            stacks.contains(&(mc_world::drops::ITEM_CHEST, 1)),
            "chest drop missing: {stacks:?}"
        );
        assert!(
            stacks.contains(&(mc_world::drops::ITEM_DIRT, 5)),
            "spilled contents drop missing: {stacks:?}"
        );
    }
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn chest_container_disabled_right_click_falls_back_without_gui() {
    let dir = std::env::temp_dir().join(format!("mc-p96-chest-off-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (_addr, _drops, mutable) = serve_chest(&dir, "ChestOff", false).await;
    let addr = _addr;
    let mut s = login_and_join(addr, "ChestOff", 2).await;

    let place_ids = place_chest(&mut s).await;
    assert!(place_ids.contains(&packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID));
    let (sx, sy, sz) = spawn_block();
    assert_eq!(mutable.get(sx, sy, sz), mc_world::drops::CHEST_BLOCK_ID);

    // 空手右键箱子：现状回退 = 只 Ack、无 OpenScreen、不断线。
    let mut body = Vec::new();
    packets::UseItemOn {
        hand: 0,
        x: sx,
        y: sy,
        z: sz,
        face: 1,
        cursor_x: 0.5,
        cursor_y: 1.0,
        cursor_z: 0.5,
        inside_block: false,
        world_border_hit: false,
        sequence: 44,
    }
    .encode_body(&mut body);
    mc_network::framing::write_packet(&mut s, packets::PLAY_USE_ITEM_ON_C2S_ID, &body)
        .await
        .unwrap();
    let mut ids = Vec::new();
    for _ in 0..30 {
        let (id, _body) = read_frame_timeout(&mut s, Duration::from_secs(5))
            .await
            .unwrap();
        ids.push(id);
        if id == packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID {
            break;
        }
    }
    assert!(
        ids.contains(&packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID),
        "fallback must ack: {ids:?}"
    );
    assert!(
        !ids.contains(&packets::PLAY_OPEN_SCREEN_S2C_ID),
        "disabled chest container must not send OpenScreen: {ids:?}"
    );

    // 连接仍活着：再发一次移动 + 空手右键地面应再得 Ack。
    send_pos_y(&mut s, sx as f64 + 0.5, sy as f64, sz as f64 + 0.5).await;
    let mut body = Vec::new();
    packets::UseItemOn {
        hand: 0,
        x: sx,
        y: sy - 1,
        z: sz,
        face: 1,
        cursor_x: 0.5,
        cursor_y: 1.0,
        cursor_z: 0.5,
        inside_block: false,
        world_border_hit: false,
        sequence: 45,
    }
    .encode_body(&mut body);
    mc_network::framing::write_packet(&mut s, packets::PLAY_USE_ITEM_ON_C2S_ID, &body)
        .await
        .unwrap();
    let mut alive = false;
    for _ in 0..30 {
        let (id, _body) = read_frame_timeout(&mut s, Duration::from_secs(5))
            .await
            .unwrap();
        if id == packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID {
            alive = true;
            break;
        }
    }
    assert!(
        alive,
        "connection must stay alive with chest container disabled"
    );
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// C2S 关闭箱窗并稍等服务端回收观看关系（与既有单箱用例同口径）。
async fn close_chest_window(s: &mut tokio::net::TcpStream) {
    let mut close = Vec::new();
    write_varint(WINDOW_ID, &mut close);
    mc_network::framing::write_packet(s, packets::PLAY_CLOSE_CONTAINER_C2S_ID, &close)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
}

/// 退到目标 3 格外再 STOP 挖掘（避免自拾）；返回 (SpawnEntity 数, 是否见 BlockUpdate)。
async fn dig_block_to_air(
    s: &mut tokio::net::TcpStream,
    tx: i32,
    ty: i32,
    tz: i32,
) -> (usize, bool) {
    send_pos_y(s, tx as f64 + 3.5, ty as f64, tz as f64 + 0.5).await;
    let mut body = Vec::new();
    packets::PlayerAction {
        status: 3,
        x: tx,
        y: ty,
        z: tz,
        face: 1,
        sequence: 91,
    }
    .encode_body(&mut body);
    mc_network::framing::write_packet(s, packets::PLAY_PLAYER_ACTION_C2S_ID, &body)
        .await
        .unwrap();
    let mut spawns = 0usize;
    let mut saw_block_update = false;
    for _ in 0..60 {
        let (id, _body) = read_frame_timeout(s, Duration::from_secs(5))
            .await
            .unwrap();
        if id == packets::PLAY_BLOCK_UPDATE_S2C_ID {
            saw_block_update = true;
        }
        if id == packets::PLAY_SPAWN_ENTITY_S2C_ID {
            spawns += 1;
        }
        if spawns >= 2 {
            break;
        }
    }
    (spawns, saw_block_update)
}

fn stack(item_id: i32, count: i32) -> packets::Slot {
    packets::Slot {
        item_id,
        count,
        potion: None,
        components: Vec::new(),
        removed: Vec::new(),
    }
}

/// P115 双格箱 socket e2e：放相邻两箱 → 右键任一半开 54 槽（menu 5）→
/// 两半各存一种物品（映射回各自坐标）→ 破坏 EAST 半（FIRST）spill 其内容，
/// WEST 半内容保留并以单格 27 槽重开可见。
#[tokio::test]
async fn double_chest_open_store_break_half_survivor_retained() {
    let dir = std::env::temp_dir().join(format!("mc-p115-chest-double-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (addr, _drops, mutable) = serve_chest(&dir, "ChestDouble", true).await;
    let mut s = login_and_join(addr, "ChestDouble", 2).await;

    place_chest(&mut s).await;
    let (sx, sy, sz) = spawn_block();
    // 出生点邻列地形可能高 1 格：找同 Y 可放箱的相邻列（优先东侧）。
    let second_x = sx
        + [1, -1, 2, -2, 3, -3]
            .iter()
            .copied()
            .find(|dx| {
                let tx = sx + dx;
                mutable.get(tx, sy - 1, sz) != mc_world::AIR_BLOCK_ID
                    && mutable.get(tx, sy, sz) == mc_world::AIR_BLOCK_ID
            })
            .expect("adjacent flat column at spawn height for second chest");
    place_chest_on(&mut s, second_x, sy, sz, false).await;
    // 朝北双格沿 X：FIRST = 东半（x 大）、SECOND = 西半（x 小）。
    let first_x = sx.max(second_x);
    let second_pos_x = sx.min(second_x);
    assert_eq!(mutable.get(sx, sy, sz), mc_world::drops::CHEST_BLOCK_ID);
    assert_eq!(mutable.get(second_x, sy, sz), mc_world::drops::CHEST_BLOCK_ID);

    // 右键西半：双格布局与点击哪半无关（FIRST=东、SECOND=西）。
    let (open, content, ids) = right_click_chest_at(&mut s, second_pos_x, sy, sz, 44).await;
    assert_eq!(open.menu_type, 5, "generic_9x6 for double chest");
    assert_eq!(open.title, "Large Chest");
    assert_eq!(content.slots.len(), 90, "54 chest + 36 player slots");
    assert_eq!(
        ids.iter().filter(|id| **id == packets::PLAY_BLOCK_ENTITY_DATA_S2C_ID).count(),
        2,
        "one 0x06 per chest half: {ids:?}"
    );

    // 泥土入 SECOND（西）半格 3：背包窗口 54 拿起 → 窗口 30 放下。
    send_click(&mut s, 1, 54, 0, packets::CLICK_PICKUP).await;
    let c = read_content_window(&mut s, WINDOW_ID).await;
    assert_eq!(c.carried, stack(mc_world::drops::ITEM_DIRT, 5));
    send_click(&mut s, 2, 30, 0, packets::CLICK_PICKUP).await;
    let c = read_content_window(&mut s, WINDOW_ID).await;
    assert_eq!(c.slots[30], stack(mc_world::drops::ITEM_DIRT, 5));
    // 石头入 FIRST（东）半格 2：背包 37 → 双格窗口 82 拿起 → 窗口 2 放下。
    send_click(&mut s, 3, 82, 0, packets::CLICK_PICKUP).await;
    let c = read_content_window(&mut s, WINDOW_ID).await;
    assert_eq!(c.carried, stack(mc_world::drops::ITEM_STONE, 3));
    send_click(&mut s, 4, 2, 0, packets::CLICK_PICKUP).await;
    let c = read_content_window(&mut s, WINDOW_ID).await;
    assert_eq!(c.slots[2], stack(mc_world::drops::ITEM_STONE, 3));

    close_chest_window(&mut s).await;

    // 破坏 FIRST（东）半：箱身 + 石头 spill；SECOND（西）半（泥土）保留。
    let (spawns, saw_update) = dig_block_to_air(&mut s, first_x, sy, sz).await;
    assert!(saw_update, "dig must broadcast the chest removal");
    assert!(spawns >= 2, "east chest itself + spilled stone must spawn ({spawns})");
    assert_eq!(mutable.get(first_x, sy, sz), mc_world::AIR_BLOCK_ID);
    assert_eq!(mutable.get(second_pos_x, sy, sz), mc_world::drops::CHEST_BLOCK_ID);

    // SECOND 半单格重开：menu 2 / 63 槽，格 3 的泥土完整（格 2 为空）。
    let (open2, content2, _ids2) = right_click_chest_at(&mut s, second_pos_x, sy, sz, 45).await;
    assert_eq!(open2.menu_type, 2, "survivor reopens as a single chest");
    assert_eq!(content2.slots.len(), 63);
    assert_eq!(content2.slots[3], stack(mc_world::drops::ITEM_DIRT, 5));
    assert_eq!(content2.slots[2], packets::Slot::empty());
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// P115 观看者实时同步 socket e2e：A、B 同开一只箱，A 存入泥土后 B 在不点击
/// 的情况下收到 SetContainerSlot(0x14, window 6, 槽 0, 泥土×5)。
#[tokio::test]
async fn two_viewers_receive_slot_sync_without_clicking() {
    let dir = std::env::temp_dir().join(format!("mc-p115-chest-sync-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (addr, _drops, _mutable) = serve_chest(&dir, "SyncA", true).await;
    // B 的背包档（与 A 同预置；加入后双方出生点相同、看同一只箱）。
    let mut inv_b = PlayerInventory::new();
    inv_b.set_slot(36, Some((mc_world::drops::ITEM_CHEST, 2)));
    inv_b.set_slot(9, Some((mc_world::drops::ITEM_DIRT, 5)));
    inv_b.set_slot(37, Some((mc_world::drops::ITEM_STONE, 3)));
    inv_b.save_to_dir(&dir, "SyncB", DEFAULT_SEED).unwrap();

    let mut a = login_and_join(addr, "SyncA", 2).await;
    let mut b = login_and_join(addr, "SyncB", 2).await;

    place_chest(&mut a).await;
    let (_oa, _ca, _ia) = right_click_chest(&mut a, 44).await;
    let (_ob, _cb, _ib) = right_click_chest(&mut b, 44).await;

    // A：背包窗口 27 拿起泥土 → 箱槽 0 放下（本人照常收全量）。
    send_click(&mut a, 1, 27, 0, packets::CLICK_PICKUP).await;
    let _ = read_content_window(&mut a, WINDOW_ID).await;
    send_click(&mut a, 2, 0, 0, packets::CLICK_PICKUP).await;
    let ca = read_content_window(&mut a, WINDOW_ID).await;
    assert_eq!(ca.slots[0], stack(mc_world::drops::ITEM_DIRT, 5));

    // B 不点击：等其收到的单槽同步（容忍期间的其它包；分片超时继续等）。
    let mut sync_slot: Option<packets::SetContainerSlot> = None;
    for _ in 0..40 {
        match read_frame_timeout(&mut b, Duration::from_secs(2)).await {
            Ok((id, body)) if id == packets::PLAY_SET_CONTAINER_SLOT_S2C_ID => {
                let s = packets::SetContainerSlot::decode_body(&body).unwrap().0;
                if s.window_id == WINDOW_ID {
                    sync_slot = Some(s);
                    break;
                }
            }
            Ok(_) => continue,
            Err(_) => continue,
        }
    }
    let got = sync_slot.expect("B must receive a SetContainerSlot viewer sync");
    assert_eq!(got.slot, 0);
    assert_eq!(got.data, stack(mc_world::drops::ITEM_DIRT, 5));
    drop(a);
    drop(b);
    let _ = std::fs::remove_dir_all(&dir);
}
