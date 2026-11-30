//! P80：Update Section Blocks 0x56 e2e（骨粉催树多格变更合批 + 对端一致）。
//!
//! 口径：骨粉催树（`grow_sapling_now`）同 section ≥2 格走 0x56（Pumpkin 26.3 口径，
//! 无 suppress_light_updates 字段）；单格仍走 0x08（既有包流不变）。
//! 双端（操作者 A + 视距内观看者 B）都应收到 0x56，且条目 blockstate 与服务端
//! 世界一致；单格 0x56 不出现（长树必多格，单测 `broadcast_placed` 已锁单格组走 0x08）。
mod common;

use common::*;
use mc_network::{BroadcastHub, ChunkCache, NetConfig, PlayEvent};
use mc_protocol::packets;
use mc_protocol::read_varint;
use mc_world::{MutableWorld, WorldGen, DEFAULT_SEED};
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

/// 排空流里残留包（上一步的广播/同步包），300ms 无包即停。
async fn drain_quiet(stream: &mut tokio::net::TcpStream) {
    loop {
        match tokio::time::timeout(
            Duration::from_millis(300),
            read_frame_timeout(stream, Duration::from_secs(1)),
        )
        .await
        {
            Ok(Ok(_)) => {}
            _ => break,
        }
    }
}

/// 骨粉催树：A 种树苗（seq 91）→ A 骨粉（seq 92）→ 双端收 0x56 且与世界一致。
#[tokio::test]
async fn bonemeal_tree_batches_section_blocks_update_to_both_viewers() {
    use mc_network::DropState as DS;
    let dir = std::env::temp_dir().join(format!("mc-p80-section-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (tx, rx) = crossbeam_channel::unbounded::<PlayEvent>();
    let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
    let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
    let drops = Arc::new(DS::new(dir.clone(), DEFAULT_SEED));
    let hub = Arc::new(BroadcastHub::new());
    let config = NetConfig::new(100, "p80-section".into(), Arc::new(AtomicUsize::new(0)))
        .with_play_events(tx)
        .with_view_distance(2)
        .with_chunk_cache(cache)
        .with_mutable_world(Arc::clone(&mutable))
        .with_drops(Arc::clone(&drops))
        .with_hub(Arc::clone(&hub));
    let addr = spawn_server(config).await;
    let mut a = login_and_join(addr, "TreeA", 2).await;
    let (id, _) = read_frame_timeout(&mut a, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID);
    let mut b = login_and_join(addr, "TreeB", 2).await;
    let (id, _) = read_frame_timeout(&mut b, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID);

    let spawn = WorldGen::new(DEFAULT_SEED).spawn_pos();
    let (fx, fy, fz) = (spawn.0 as f64 + 0.5, spawn.1 as f64, spawn.2 as f64 + 0.5);
    let (gx, gy, gz) = (spawn.0, spawn.1 - 1, spawn.2);
    assert_eq!(mutable.get(gx, gy, gz), 9, "spawn feet must be grass");
    // 试验柱：泥土 + 清顶（与 p27 树苗 e2e 同口径）。
    mutable.set(gx + 2, gy, gz, mc_world::DIRT_BLOCK_ID);
    mutable.set(gx + 2, gy + 1, gz, mc_world::AIR_BLOCK_ID);
    send_pos_y(&mut a, fx, fy, fz).await;
    send_pos_y(&mut b, fx, fy, fz).await;
    // 两端 Movement 事件（顺序即注册顺序，取两次即可；conn_id 只要 A 的）。
    let mut conn_a = None;
    for _ in 0..2 {
        match next_event(&rx).await {
            PlayEvent::Movement { conn_id, .. } => {
                if conn_a.is_none() {
                    conn_a = Some(conn_id);
                }
            }
            other => panic!("expected movement events, got {other:?}"),
        }
    }
    let conn_a = conn_a.expect("must see movement events");

    // A 背包：树苗×1（槽 1）+ 骨粉×10（槽 2）。
    for (item, n) in [(mc_world::drops::ITEM_OAK_SAPLING, 1), (mc_world::drops::ITEM_BONE_MEAL, 10)] {
        let leftover = drops.with_inventory(conn_a, |inv| inv.add_item(item, n));
        assert_eq!(leftover, Some(0), "item {item} must fit the backpack");
    }
    drain_quiet(&mut a).await;
    drain_quiet(&mut b).await;

    // A 种下树苗（seq 91）：单格走 0x08（既有包流不变），B 经 hub 也收到同一 0x08。
    let body = [0u8, 1u8];
    mc_network::framing::write_packet(&mut a, packets::PLAY_SET_HELD_ITEM_C2S_ID, &body)
        .await
        .unwrap();
    let mut body = Vec::new();
    packets::UseItemOn {
        hand: 0, x: gx + 2, y: gy, z: gz, face: 1,
        cursor_x: 0.5, cursor_y: 1.0, cursor_z: 0.5,
        inside_block: false, world_border_hit: false, sequence: 91,
    }
    .encode_body(&mut body);
    mc_network::framing::write_packet(&mut a, packets::PLAY_USE_ITEM_ON_C2S_ID, &body)
        .await
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let (mut saw_update, mut saw_ack) = (false, false);
    while std::time::Instant::now() < deadline {
        let (id, payload) = read_frame_timeout(&mut a, Duration::from_secs(5)).await.unwrap();
        match id {
            packets::PLAY_BLOCK_UPDATE_S2C_ID => {
                let (bu, _) = packets::BlockUpdate::decode_body(&payload).unwrap();
                assert_eq!((bu.x, bu.y, bu.z), (gx + 2, gy + 1, gz));
                assert_eq!(bu.block_id, mc_world::OAK_SAPLING_BLOCK_ID as i32);
                saw_update = true;
            }
            packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID => {
                if read_varint(&payload).unwrap().0 == 91 {
                    saw_ack = true;
                }
            }
            packets::PLAY_SET_CONTAINER_SLOT_S2C_ID
            | packets::PLAY_ENTITY_POSITION_SYNC_S2C_ID
            | packets::PLAY_KEEPALIVE_S2C_ID => continue,
            other => panic!("unexpected packet {other:#04x} while planting sapling"),
        }
        if saw_update && saw_ack {
            break;
        }
    }
    assert!(saw_update && saw_ack, "sapling plant must stay single 0x08 + ack");
    assert_eq!(mutable.get(gx + 2, gy + 1, gz), mc_world::OAK_SAPLING_BLOCK_ID);
    drain_quiet(&mut b).await;

    // A 骨粉催树（seq 92）：同 section 多格 → 0x56（A 经 hub outbox 收，B 经广播收）。
    let body = [0u8, 2u8];
    mc_network::framing::write_packet(&mut a, packets::PLAY_SET_HELD_ITEM_C2S_ID, &body)
        .await
        .unwrap();
    let mut body = Vec::new();
    packets::UseItemOn {
        hand: 0, x: gx + 2, y: gy + 1, z: gz, face: 1,
        cursor_x: 0.5, cursor_y: 0.5, cursor_z: 0.5,
        inside_block: false, world_border_hit: false, sequence: 92,
    }
    .encode_body(&mut body);
    mc_network::framing::write_packet(&mut a, packets::PLAY_USE_ITEM_ON_C2S_ID, &body)
        .await
        .unwrap();

    // 期望落子：与服务端 `grow_sapling_now` 同口径（树苗格恒放，其余只在空气时放；
    // 冠层若与世界生成树木重叠则被跳过，所以必须按“放时世界”过滤，不能直接用全形状）。
    let sapling_cell = (gx + 2, gy + 1, gz);
    let want: std::collections::HashMap<(i32, i32, i32), u16> =
        mc_world::sapling_oak_blocks(sapling_cell.0, sapling_cell.1, sapling_cell.2)
            .into_iter()
            .filter(|(pos, _)| {
                *pos == sapling_cell || mutable.get(pos.0, pos.1, pos.2) == mc_world::AIR_BLOCK_ID
            })
            .collect();
    assert!(want.len() > 2, "tree must be multi-block, got {}", want.len());

    // A 端收集：ack 92 + 槽同步 + 0x56/0x08 全集 == 期望落子（逐字节对世界）。
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let mut got: std::collections::HashMap<(i32, i32, i32), u16> =
        std::collections::HashMap::new();
    let (mut saw_ack92, mut saw_slot) = (false, false);
    let mut saw_56 = false;
    while std::time::Instant::now() < deadline {
        let (id, payload) = read_frame_timeout(&mut a, Duration::from_secs(5)).await.unwrap();
        match id {
            packets::PLAY_SECTION_BLOCKS_UPDATE_S2C_ID => {
                assert_eq!(id, 0x56, "batch packet id must be 0x56");
                let (batch, used) = packets::SectionBlocksUpdate::decode_body(&payload).unwrap();
                assert_eq!(used, payload.len(), "0x56 body must be consumed exactly");
                // 条目坐标必须落在包头 section 内（跨 section 由服务端分组保证）。
                for e in &batch.entries {
                    assert_eq!(
                        packets::section_of_block(e.x, e.y, e.z),
                        batch.section,
                        "entry ({},{},{}) must belong to header section {:?}",
                        e.x, e.y, e.z, batch.section
                    );
                    assert_eq!(
                        mutable.get(e.x, e.y, e.z),
                        e.block_id,
                        "0x56 entry must match the world at ({},{},{})",
                        e.x, e.y, e.z
                    );
                    got.insert((e.x, e.y, e.z), e.block_id);
                }
                saw_56 = true;
            }
            packets::PLAY_BLOCK_UPDATE_S2C_ID => {
                let (bu, _) = packets::BlockUpdate::decode_body(&payload).unwrap();
                assert_eq!(
                    mutable.get(bu.x, bu.y, bu.z),
                    bu.block_id as u16,
                    "0x08 must match the world"
                );
                got.insert((bu.x, bu.y, bu.z), bu.block_id as u16);
            }
            packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID => {
                if read_varint(&payload).unwrap().0 == 92 {
                    saw_ack92 = true;
                }
            }
            packets::PLAY_SET_CONTAINER_SLOT_S2C_ID => {
                saw_slot = true;
            }
            packets::PLAY_ENTITY_POSITION_SYNC_S2C_ID | packets::PLAY_KEEPALIVE_S2C_ID => continue,
            other => panic!("unexpected packet {other:#04x} on tree bonemeal (A)"),
        }
        if saw_ack92 && saw_slot && got.len() >= want.len() {
            break;
        }
    }
    assert!(saw_56, "multi-block tree in one section must arrive as 0x56");
    assert!(saw_ack92 && saw_slot, "tree bonemeal must ack 92 and sync held");
    assert_eq!(got, want, "A must receive exactly the placed tree blocks");
    assert_eq!(mutable.get(gx + 2, gy + 1, gz), mc_world::OAK_LOG_BLOCK_ID);

    // B 端收集：同一些 0x56（B 不收 ack/槽同步，只断言批量包与世界一致）。
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let mut got_b: std::collections::HashMap<(i32, i32, i32), u16> =
        std::collections::HashMap::new();
    let mut saw_56_b = false;
    while std::time::Instant::now() < deadline {
        let (id, payload) = read_frame_timeout(&mut b, Duration::from_secs(5)).await.unwrap();
        match id {
            packets::PLAY_SECTION_BLOCKS_UPDATE_S2C_ID => {
                let (batch, used) = packets::SectionBlocksUpdate::decode_body(&payload).unwrap();
                assert_eq!(used, payload.len());
                for e in &batch.entries {
                    assert_eq!(
                        mutable.get(e.x, e.y, e.z),
                        e.block_id,
                        "B 0x56 entry must match the world at ({},{},{})",
                        e.x, e.y, e.z
                    );
                    got_b.insert((e.x, e.y, e.z), e.block_id);
                }
                saw_56_b = true;
            }
            packets::PLAY_BLOCK_UPDATE_S2C_ID => {
                let (bu, _) = packets::BlockUpdate::decode_body(&payload).unwrap();
                got_b.insert((bu.x, bu.y, bu.z), bu.block_id as u16);
            }
            packets::PLAY_ENTITY_POSITION_SYNC_S2C_ID
            | packets::PLAY_KEEPALIVE_S2C_ID
            | packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID
            | packets::PLAY_SET_CONTAINER_SLOT_S2C_ID => continue,
            other => panic!("unexpected packet {other:#04x} on tree bonemeal (B)"),
        }
        if saw_56_b && got_b.len() >= want.len() {
            break;
        }
    }
    assert!(saw_56_b, "viewer B must receive the 0x56 batch");
    assert_eq!(got_b, want, "B must see exactly the placed tree blocks");

    drop(a);
    drop(b);
    let _ = std::fs::remove_dir_all(&dir);
}
