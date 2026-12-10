//! P96 箱子容器 socket e2e：放箱（不开窗）→ 右键开窗 6（menu=generic_9x3=2）→
//! 存入物品 → C2S 关闭 → 重开物品还在 → 破坏箱子内容+箱身掉落生成实体；
//! 开关关闭时右键箱子回退现状（只 Ack、无 OpenScreen、不断线）。
mod common;

use common::*;
use mc_network::{login_route::chest::WINDOW_ID, ChunkCache, DropState, NetConfig};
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
    let (fx, fy, fz) = (sx as f64 + 0.5, sy as f64, sz as f64 + 0.5);
    send_pos_y(s, fx, fy, fz).await;
    let _ = read_content_window(s, 0).await; // Join 后的背包全量同步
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
    inv.set_slot(36, Some((mc_world::drops::ITEM_CHEST, 1)));
    inv.set_slot(9, Some((mc_world::drops::ITEM_DIRT, 5)));
    inv.save_to_dir(dir, user, DEFAULT_SEED).unwrap();
    let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
    let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
    let drops = Arc::new(DropState::new(dir.to_path_buf(), DEFAULT_SEED));
    let config = NetConfig::new(100, "p96-chest".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_chunk_cache(cache)
        .with_mutable_world(Arc::clone(&mutable))
        .with_drops(Arc::clone(&drops))
        .with_chest_container(enabled);
    (spawn_server(config).await, drops, mutable)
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
