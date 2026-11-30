//! P84 端到端：挖掘动画 0x05 广播接线（START→进度 / ABORT→取消 / 换目标 / 断线）。
//! 共享脚手架见 common.rs；Ack 只回操作者、动画只扇给视距内其它连接。
mod common;

use common::*;
use mc_network::{BroadcastHub, ChunkCache, DropState, NetConfig};
use mc_protocol::packets;
use mc_protocol::read_varint;
use mc_world::{MutableWorld, WorldGen, DEFAULT_SEED};
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Duration;

async fn dig(s: &mut tokio::net::TcpStream, x: i32, y: i32, z: i32, status: i32, seq: i32) {
    let mut body = Vec::new();
    packets::PlayerAction { status, x, y, z, face: 1, sequence: seq }.encode_body(&mut body);
    mc_network::framing::write_packet(s, packets::PLAY_PLAYER_ACTION_C2S_ID, &body)
        .await
        .unwrap();
}

async fn read_content(s: &mut tokio::net::TcpStream) {
    for _ in 0..40 {
        let (id, _) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            return;
        }
    }
    panic!("no container content packet");
}

/// 读到第一个 0x05 包（跳过 Spawn/Ack/Remove 等其它包），返回解码体。
async fn read_destroy(s: &mut tokio::net::TcpStream) -> packets::BlockDestruction {
    for _ in 0..60 {
        let (id, payload) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_BLOCK_DESTRUCTION_S2C_ID {
            return packets::BlockDestruction::decode_body(&payload).unwrap().0;
        }
    }
    panic!("no destroy-stage packet");
}

/// 读到 Ack(seq) 为止，断言沿途无 0x05（操作者只收 Ack，动画只给视者）。
async fn read_ack_without_stage(s: &mut tokio::net::TcpStream, seq: i32) {
    for _ in 0..40 {
        let (id, payload) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_BLOCK_DESTRUCTION_S2C_ID {
            panic!("actor must not receive destroy-stage (seq {seq})");
        }
        if id == packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID
            && read_varint(&payload).unwrap().0 == seq
        {
            return;
        }
    }
    panic!("dig seq {seq} must be acked");
}

async fn setup_pair(
    tag: &str,
) -> (
    std::net::SocketAddr,
    Arc<BroadcastHub>,
    tokio::net::TcpStream,
    tokio::net::TcpStream,
    (i32, i32, i32),
    u64,
    i32,
) {
    let dir = std::env::temp_dir().join(format!("mc-p84-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
    let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
    let hub = Arc::new(BroadcastHub::new());
    let drops = Arc::new(DropState::new(dir.clone(), DEFAULT_SEED));
    let (events, _rx) = crossbeam_channel::unbounded();
    let config = NetConfig::new(100, tag.into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_chunk_cache(cache)
        .with_mutable_world(Arc::clone(&mutable))
        .with_drops(Arc::clone(&drops))
        .with_hub(Arc::clone(&hub))
        .with_play_events(events)
        .with_destroy_stage(true)
        .with_player_visibility(true);
    // world 句柄在 setup 内建好后先忘掉 dirt：测试只关心包流。
    let addr = spawn_server(config).await;
    let mut a = login_and_join(addr, "Digger", 2).await;
    let mut b = login_and_join(addr, "Viewer", 2).await;
    for s in [&mut a, &mut b] {
        read_content(s).await;
    }
    let spawn = WorldGen::new(DEFAULT_SEED).spawn_pos();
    let (fx, fy, fz) = (spawn.0 as f64 + 0.5, spawn.1 as f64, spawn.2 as f64 + 0.5);
    let target = (spawn.0, spawn.1 - 1, spawn.2);
    mutable.set(target.0, target.1, target.2, mc_world::GRASS_BLOCK_ID);
    mutable.set(target.0 + 1, target.1, target.2, mc_world::GRASS_BLOCK_ID);
    send_pos_y(&mut a, fx, fy, fz).await;
    send_pos_y(&mut b, fx + 4.0, fy, fz).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    let conn = hub.find_conn_by_name("Digger").expect("digger registered");
    let entity = hub.player_state(conn).expect("visibility registers entity").entity_id;
    (addr, hub, a, b, target, conn, entity)
}

#[tokio::test]
async fn hold_dig_sends_progress_then_release_sends_cancel() {
    let (_addr, hub, mut a, mut b, (gx, gy, gz), conn, entity) =
        setup_pair("progress").await;

    // 按住挖（START）：本人只收 Ack，视者收 stage 0（pos + 操作者对外 id）。
    dig(&mut a, gx, gy, gz, packets::PLAYER_ACTION_START_DIG, 31).await;
    read_ack_without_stage(&mut a, 31).await;
    let p = read_destroy(&mut b).await;
    assert_eq!((p.x, p.y, p.z), (gx, gy, gz));
    assert_eq!(p.stage, 0, "START must light stage 0, got {}", p.stage);
    assert_eq!(p.entity_id, entity, "overlay entity must be the digger's external id");
    assert_eq!(hub.dig_target(conn), Some((gx, gy, gz)));

    // 换朝向（CHANGE）：本人包流不动（仍不 ack），视者收到同目标 stage 0 刷新。
    dig(&mut a, gx, gy, gz, packets::PLAYER_ACTION_CHANGE_DIRECTION, 32).await;
    let p = read_destroy(&mut b).await;
    assert_eq!(((p.x, p.y, p.z)), ((gx, gy, gz)));
    assert_eq!(p.stage, 0, "CHANGE must refresh stage 0, got {}", p.stage);
    assert_eq!(p.entity_id, entity);

    // 松开（ABORT）：本人只收 Ack，视者收 255；服务端目标清除。
    dig(&mut a, gx, gy, gz, packets::PLAYER_ACTION_CANCEL_DIG, 33).await;
    read_ack_without_stage(&mut a, 33).await;
    let p = read_destroy(&mut b).await;
    assert_eq!((p.x, p.y, p.z), (gx, gy, gz));
    assert_eq!(
        p.stage,
        packets::DESTROY_STAGE_CANCEL,
        "ABORT must cancel with 255, got {}",
        p.stage
    );
    assert_eq!(p.entity_id, entity);
    assert_eq!(hub.dig_target(conn), None, "ABORT must clear the stored target");
}

#[tokio::test]
async fn retarget_cancels_old_overlay_first() {
    let (_addr, _hub, mut a, mut b, (gx, gy, gz), _conn, entity) =
        setup_pair("retarget").await;
    let (hx, hy, hz) = (gx + 1, gy, gz);

    dig(&mut a, gx, gy, gz, packets::PLAYER_ACTION_START_DIG, 41).await;
    read_ack_without_stage(&mut a, 41).await;
    let p = read_destroy(&mut b).await;
    assert_eq!(((p.x, p.y, p.z), p.stage), ((gx, gy, gz), 0));

    // 换目标 START：视者先收旧格 255，再收新格 0（同队列保序）。
    dig(&mut a, hx, hy, hz, packets::PLAYER_ACTION_START_DIG, 42).await;
    read_ack_without_stage(&mut a, 42).await;
    let cancel = read_destroy(&mut b).await;
    assert_eq!(((cancel.x, cancel.y, cancel.z), cancel.stage), ((gx, gy, gz), 255));
    let lit = read_destroy(&mut b).await;
    assert_eq!(((lit.x, lit.y, lit.z), lit.stage), ((hx, hy, hz), 0));
    assert_eq!(lit.entity_id, entity);
}

#[tokio::test]
async fn stop_break_clears_overlay_and_far_viewer_gets_nothing() {
    let (_addr, _hub, mut a, mut b, (gx, gy, gz), _conn, _entity) =
        setup_pair("stop").await;
    // 视距外 C：Join 后直接拉远，之后只断言零 0x05。
    let mut c = login_and_join(_addr, "Far", 2).await;
    read_content(&mut c).await;
    send_pos_y(&mut c, 600.5, 73.0, 700.5).await;
    tokio::time::sleep(Duration::from_millis(300)).await;

    // START 点亮后 STOP 挖掉：视者先 0 后 255（STOP 本格取消）。
    dig(&mut a, gx, gy, gz, packets::PLAYER_ACTION_START_DIG, 51).await;
    read_ack_without_stage(&mut a, 51).await;
    assert_eq!(read_destroy(&mut b).await.stage, 0);
    dig(&mut a, gx, gy, gz, packets::PLAYER_ACTION_FINISH_DIG, 52).await;
    // STOP 带 BlockUpdate：跳过非目标包，两者都收到才算过（Ack 另行在本人侧确认）。
    let mut saw_update = false;
    let mut saw_cancel = false;
    for _ in 0..60 {
        let (id, payload) = read_frame_timeout(&mut b, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_BLOCK_UPDATE_S2C_ID {
            saw_update = true;
        } else if id == packets::PLAY_BLOCK_DESTRUCTION_S2C_ID {
            let p = packets::BlockDestruction::decode_body(&payload).unwrap().0;
            assert_eq!((p.x, p.y, p.z), (gx, gy, gz));
            assert_eq!(p.stage, 255, "STOP must cancel with 255, got {}", p.stage);
            saw_cancel = true;
        }
        if saw_update && saw_cancel {
            break;
        }
    }
    assert!(saw_update, "STOP break must still fan out BlockUpdate");
    assert!(saw_cancel, "STOP must cancel the overlay with 255");
    // 本人侧 STOP 只收 Ack + BlockUpdate，无 0x05。
    read_ack_without_stage(&mut a, 52).await;

    // 远端 C 在两次扇出期间零 0x05（400ms×3 轮扫，超时=安静）。
    for _ in 0..3 {
        match tokio::time::timeout(Duration::from_millis(400), read_frame(&mut c)).await {
            Ok(Ok((id, _))) => assert_ne!(
                id,
                packets::PLAY_BLOCK_DESTRUCTION_S2C_ID,
                "far viewer must receive no destroy-stage"
            ),
            _ => {}
        }
    }
}

#[tokio::test]
async fn disconnect_cancels_in_progress_overlay() {
    let (_addr, _hub, mut a, mut b, (gx, gy, gz), _conn, entity) =
        setup_pair("disconnect").await;

    dig(&mut a, gx, gy, gz, packets::PLAYER_ACTION_START_DIG, 61).await;
    read_ack_without_stage(&mut a, 61).await;
    assert_eq!(read_destroy(&mut b).await.stage, 0);

    // A 断线：服务端清理路径在 unregister 前补 255，B 最终收到取消
    //（中间可能插 RemoveEntities 0x4E，只认 0x05）。
    drop(a);
    let mut cancel = None;
    for _ in 0..40 {
        let Ok((id, payload)) = read_frame_timeout(&mut b, Duration::from_secs(5)).await else {
            break;
        };
        if id == packets::PLAY_BLOCK_DESTRUCTION_S2C_ID {
            cancel = Some(packets::BlockDestruction::decode_body(&payload).unwrap().0);
            break;
        }
    }
    let p = cancel.expect("disconnect must cancel the overlay with 255");
    assert_eq!((p.x, p.y, p.z), (gx, gy, gz));
    assert_eq!(p.stage, 255);
    assert_eq!(p.entity_id, entity);
}
