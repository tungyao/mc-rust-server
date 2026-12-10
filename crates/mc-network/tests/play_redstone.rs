//! P101 红石 MVP 端到端：开关开时放置 红石块→线→线→灯，灯派生 lit 的
//! BlockUpdate(0x08) 应在 Ack 前到达客户端；挖掉红石块后灯灭同样下发。
//! 开关关（默认）时同一布线不重算（灯保持未亮）由 mc-world 单测口径锁定外，
//! 本文件只验生产开关路径。
mod common;

use common::*;
use mc_network::{BroadcastHub, ChunkCache, DropState, NetConfig, PlayEvent};
use mc_protocol::packets;
use mc_protocol::read_varint;
use mc_world::{redstone as rs, MutableWorld, WorldGen, DEFAULT_SEED};
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Duration;

/// 选槽：把快捷栏槽位（0 基）发给服务端（SetHeldItem 短整型）。
async fn select_slot(s: &mut tokio::net::TcpStream, slot: u8) {
    let body = [0u8, slot];
    mc_network::framing::write_packet(s, packets::PLAY_SET_HELD_ITEM_C2S_ID, &body)
        .await
        .unwrap();
}

/// 对 (x,y,z) 顶面（或给定 face 的被点格）UseItemOn 放置；读到该 sequence 的 Ack，
/// 期间收集全部 BlockUpdate 返回（顺序即到达顺序，供断言派生更新在 Ack 前）。
async fn use_item_on_collect(
    s: &mut tokio::net::TcpStream,
    act: packets::UseItemOn,
) -> Vec<packets::BlockUpdate> {
    let seq = act.sequence;
    let mut body = Vec::new();
    act.encode_body(&mut body);
    mc_network::framing::write_packet(s, packets::PLAY_USE_ITEM_ON_C2S_ID, &body)
        .await
        .unwrap();
    let mut updates = Vec::new();
    loop {
        let (id, payload) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        match id {
            packets::PLAY_BLOCK_UPDATE_S2C_ID => {
                updates.push(packets::BlockUpdate::decode_body(&payload).unwrap().0);
            }
            packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID => {
                assert_eq!(
                    read_varint(&payload).unwrap().0,
                    seq,
                    "ack must match use sequence"
                );
                break;
            }
            packets::PLAY_SET_CONTAINER_SLOT_S2C_ID => {
                // 放置扣 1 的单槽同步跟在 Ack 后（见 cobble e2e 口径）；读到它需在
                // 下一次调用前排空——这里推迟到调用方排空（见 drain_slot_sync）。
            }
            other => panic!("unexpected packet {other:#04x} during use_item_on seq={seq}"),
        }
    }
    updates
}

/// 放置 Ack 之后紧跟一帧单槽同步：排空它，保证下一轮读序从干净同步点开始。
async fn drain_slot_sync(s: &mut tokio::net::TcpStream) {
    let (id, _) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
    assert_eq!(
        id,
        packets::PLAY_SET_CONTAINER_SLOT_S2C_ID,
        "expected held-slot sync after place ack"
    );
}

fn on_top(x: i32, y: i32, z: i32, sequence: i32) -> packets::UseItemOn {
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
        sequence,
    }
}

#[tokio::test]
async fn redstone_block_wire_wire_lamp_lights_and_dig_unlights() {
    let dir = std::env::temp_dir().join(format!("mc-p101-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (tx, rx) = crossbeam_channel::unbounded::<PlayEvent>();
    let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
    let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
    let drops = Arc::new(DropState::new(dir.clone(), DEFAULT_SEED));
    let hub = Arc::new(BroadcastHub::new());
    let config = NetConfig::new(100, "p101-redstone".into(), Arc::new(AtomicUsize::new(0)))
        .with_play_events(tx)
        .with_view_distance(2)
        .with_chunk_cache(cache)
        .with_mutable_world(Arc::clone(&mutable))
        .with_drops(Arc::clone(&drops))
        .with_hub(Arc::clone(&hub))
        .with_redstone(true);
    let addr = spawn_server(config).await;
    let mut s = login_and_join(addr, "Redstoner", 2).await;
    let (id, _) = read_frame_timeout(&mut s, Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(id, packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID);

    let spawn = WorldGen::new(DEFAULT_SEED).spawn_pos();
    let (fx, fy, fz) = (spawn.0 as f64 + 0.5, spawn.1 as f64, spawn.2 as f64 + 0.5);
    let (gx, gy, gz) = (spawn.0, spawn.1 - 1, spawn.2); // 草方块顶格；布线列在 y=gy+1
                                                        // 邻列地形可能比出生列高 1 格（目标格被草占据会回滚）——预置平台行：石头支撑 + 上方清空。
    for dx in 1..=4 {
        mutable.set(gx + dx, gy, gz, mc_world::STONE_BLOCK_ID);
        mutable.set(gx + dx, gy + 1, gz, mc_world::AIR_BLOCK_ID);
    }
    send_pos_y(&mut s, fx, fy, fz).await;
    let conn_id = match next_event(&rx).await {
        PlayEvent::Movement { conn_id, .. } => conn_id,
        other => panic!("expected movement event, got {other:?}"),
    };

    // 发放：红石块×1 / 红石粉×2（两根线共用同一栈）/ 红石灯×1（快捷栏空槽顺次 37/38/39，选中槽 1/2/3）。
    let item_block = mc_registry::item_id("minecraft:redstone_block").unwrap() as i32;
    let item_dust = mc_registry::item_id("minecraft:redstone").unwrap() as i32;
    let item_lamp = mc_registry::item_id("minecraft:redstone_lamp").unwrap() as i32;
    for (item, n) in [(item_block, 1), (item_dust, 2), (item_lamp, 1)] {
        assert_eq!(
            drops.with_inventory(conn_id, |inv| inv.add_item(item, n)),
            Some(0)
        );
    }

    // 1) 红石块放在 (gx+1, gy+1, gz)。
    select_slot(&mut s, 1).await;
    let ups = use_item_on_collect(&mut s, on_top(gx + 1, gy, gz, 101)).await;
    assert!(
        ups.iter().any(|u| (u.x, u.y, u.z) == (gx + 1, gy + 1, gz)
            && u.block_id == rs::REDSTONE_BLOCK_ID as i32),
        "redstone block must place: {ups:?}"
    );
    drain_slot_sync(&mut s).await;

    // 2) 红石粉放在 (gx+2)：成线默认态（原始态 power=0），派生由重算给出（紧邻块满功率）。
    select_slot(&mut s, 2).await;
    let ups = use_item_on_collect(&mut s, on_top(gx + 2, gy, gz, 102)).await;
    assert!(
        ups.iter().any(|u| (u.x, u.y, u.z) == (gx + 2, gy + 1, gz)
            && u.block_id == rs::REDSTONE_WIRE_DEFAULT_ID as i32),
        "wire must place as default state first: {ups:?}"
    );
    assert!(
        ups.iter()
            .any(|u| (u.x, u.y, u.z) == (gx + 2, gy + 1, gz)
                && rs::wire_power(u.block_id as u16) == 15),
        "wire next to redstone block must derive power 15 before ack: {ups:?}"
    );
    drain_slot_sync(&mut s).await;

    // 3) 第二根线 (gx+3)：功率 14（红石粉栈在槽 38 剩 1）。选槽后轮询确认手持（防选槽包未处理竞态）。
    select_slot(&mut s, 2).await;
    let mut placed_second = false;
    for _ in 0..80 {
        if drops.with_inventory(conn_id, |inv| inv.held()).flatten() == Some((item_dust, 1)) {
            placed_second = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(placed_second, "second dust must be held after slot select");
    let ups = use_item_on_collect(&mut s, on_top(gx + 3, gy, gz, 103)).await;
    drain_slot_sync(&mut s).await;
    assert!(
        ups.iter()
            .any(|u| (u.x, u.y, u.z) == (gx + 3, gy + 1, gz)
                && rs::wire_power(u.block_id as u16) == 14),
        "second wire derives power 14: {ups:?}"
    );

    // 4) 红石灯 (gx+4)：放下时邻线已通电 → 派生 lit 必须在 Ack 前下发（任务 e2e 核心断言）。
    select_slot(&mut s, 3).await;
    let mut lamp_held = false;
    for _ in 0..80 {
        if drops.with_inventory(conn_id, |inv| inv.held()).flatten() == Some((item_lamp, 1)) {
            lamp_held = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(lamp_held, "lamp must be held after slot select");
    let ups = use_item_on_collect(&mut s, on_top(gx + 4, gy, gz, 104)).await;
    assert!(
        ups.iter().any(|u| (u.x, u.y, u.z) == (gx + 4, gy + 1, gz)
            && u.block_id == rs::REDSTONE_LAMP_UNLIT_ID as i32),
        "lamp primary placement is unlit: {ups:?}"
    );
    assert!(
        ups.iter().any(|u| (u.x, u.y, u.z) == (gx + 4, gy + 1, gz)
            && u.block_id == rs::REDSTONE_LAMP_LIT_ID as i32),
        "lamp must derive lit state before ack: {ups:?}"
    );
    drain_slot_sync(&mut s).await;
    assert_eq!(
        mutable.visible_block(gx + 4, gy + 1, gz),
        rs::REDSTONE_LAMP_LIT_ID
    );
    assert_eq!(
        mutable.get(gx + 4, gy + 1, gz),
        rs::REDSTONE_LAMP_UNLIT_ID,
        "原始态仍未亮（派生不落盘）"
    );

    // 5) 挖掉红石块：线归零、灯灭的派生更新在挖 Ack 前同批到达（掉落物包在 Ack 后，循环到 Ack 即止）。
    let mut body = Vec::new();
    packets::PlayerAction {
        status: 3,
        x: gx + 1,
        y: gy + 1,
        z: gz,
        face: 1,
        sequence: 105,
    }
    .encode_body(&mut body);
    mc_network::framing::write_packet(&mut s, packets::PLAY_PLAYER_ACTION_C2S_ID, &body)
        .await
        .unwrap();
    let mut saw_lamp_off = false;
    let mut saw_block_air = false;
    loop {
        let (id, payload) = read_frame_timeout(&mut s, Duration::from_secs(5))
            .await
            .unwrap();
        match id {
            packets::PLAY_BLOCK_UPDATE_S2C_ID => {
                let bu = packets::BlockUpdate::decode_body(&payload).unwrap().0;
                if (bu.x, bu.y, bu.z) == (gx + 4, gy + 1, gz)
                    && bu.block_id == rs::REDSTONE_LAMP_UNLIT_ID as i32
                {
                    saw_lamp_off = true;
                }
                if (bu.x, bu.y, bu.z) == (gx + 1, gy + 1, gz) && bu.block_id == 0 {
                    saw_block_air = true;
                }
            }
            packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID => {
                assert_eq!(read_varint(&payload).unwrap().0, 105);
                break;
            }
            other => panic!("unexpected packet {other:#04x} during dig"),
        }
    }
    assert!(saw_block_air, "dug redstone block must become air");
    assert!(
        saw_lamp_off,
        "lamp must derive unlit after source dig, before ack"
    );
    assert_eq!(
        mutable.visible_block(gx + 4, gy + 1, gz),
        rs::REDSTONE_LAMP_UNLIT_ID
    );

    drop(s);
    drop(rx);
    let _ = std::fs::remove_dir_all(&dir);
}
