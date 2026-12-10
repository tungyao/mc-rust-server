//! P89 端到端：可见玩家装备同步（换主手/穿胸甲视距扇出 + Join 新老人互补）。
//! 共享脚手架见 common.rs；开关显式 `.with_player_visibility(true).with_equipment(true)`，
//! 旧入口默认关闭保证既有包流一字不变。Ack 只回操作者，装备只扇给视距内其它连接。
mod common;

use common::*;
use mc_network::{BroadcastHub, ChunkCache, DropState, NetConfig};
use mc_protocol::{packets, write_varint};
use mc_world::{MutableWorld, WorldGen, DEFAULT_SEED};
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Duration;

async fn read_content(s: &mut tokio::net::TcpStream) {
    for _ in 0..60 {
        let (id, _) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            return;
        }
    }
    panic!("no container content packet");
}

/// 读到第一个 SetEquipment（0x68）包，跳过 Spawn/Content/Ack 等其它包。
async fn read_equipment(s: &mut tokio::net::TcpStream) -> packets::SetEquipment {
    for _ in 0..80 {
        let (id, payload) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_SET_EQUIPMENT_S2C_ID {
            let (v, used) = packets::SetEquipment::decode_body(&payload).unwrap();
            assert_eq!(
                used,
                payload.len(),
                "equipment body must be consumed exactly"
            );
            assert_eq!(id, 0x68);
            return v;
        }
    }
    panic!("no set-equipment packet");
}

fn click_frame(state: i32, slot: i16, button: u8) -> Vec<u8> {
    let mut b = Vec::new();
    write_varint(0, &mut b);
    write_varint(state, &mut b);
    b.extend_from_slice(&slot.to_be_bytes());
    b.push(button);
    write_varint(packets::CLICK_PICKUP as i32, &mut b);
    write_varint(0, &mut b);
    b.push(0);
    b
}

async fn send_held(s: &mut tokio::net::TcpStream, slot: u8) {
    let body = [0u8, slot];
    mc_network::framing::write_packet(s, packets::PLAY_SET_HELD_ITEM_C2S_ID, &body)
        .await
        .unwrap();
}

async fn setup_pair(
    tag: &str,
) -> (
    Arc<BroadcastHub>,
    Arc<DropState>,
    tokio::net::TcpStream,
    tokio::net::TcpStream,
) {
    let dir = std::env::temp_dir().join(format!("mc-p89-{tag}-{}", std::process::id()));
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
        .with_player_visibility(true)
        .with_equipment(true);
    let addr = spawn_server(config).await;
    let mut a = login_and_join(addr, "EquipA", 2).await;
    let mut b = login_and_join(addr, "EquipB", 2).await;
    for s in [&mut a, &mut b] {
        read_content(s).await;
    }
    let spawn = WorldGen::new(DEFAULT_SEED).spawn_pos();
    let (fx, fy, fz) = (spawn.0 as f64 + 0.5, spawn.1 as f64, spawn.2 as f64 + 0.5);
    send_pos_y(&mut a, fx, fy, fz).await;
    send_pos_y(&mut b, fx + 4.0, fy, fz).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    // 清掉 Join 互补的装备包 + Spawn 等（互补单测已覆盖，此处只验触发路径）：
    // 全量排空 500ms，避免首包非装备即停导致陈旧装备残留。
    for s in [&mut a, &mut b] {
        let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() {
                break;
            }
            match tokio::time::timeout(left, read_frame(s)).await {
                Ok(Ok(_)) => continue,
                _ => break,
            }
        }
    }
    // B 视角固定后，给 A 背包 37 放泥土（主手切换目标），9 放胸甲占位（穿脱目标）。
    let conn_a = hub.find_conn_by_name("EquipA").expect("A registered");
    drops.load_inventory(conn_a, "EquipA");
    drops.with_inventory(conn_a, |inv| {
        inv.set_slot(37, Some((mc_world::drops::ITEM_DIRT, 5)));
        inv.set_slot(9, Some((100, 1)));
    });
    (hub, drops, a, b)
}

#[tokio::test]
async fn join_complements_newcomer_and_old_viewers() {
    let dir = std::env::temp_dir().join(format!("mc-p89-join-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
    let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
    let hub = Arc::new(BroadcastHub::new());
    let drops = Arc::new(DropState::new(dir.clone(), DEFAULT_SEED));
    let (events, _rx) = crossbeam_channel::unbounded();
    let config = NetConfig::new(100, "p89-join".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_chunk_cache(cache)
        .with_mutable_world(Arc::clone(&mutable))
        .with_drops(Arc::clone(&drops))
        .with_hub(Arc::clone(&hub))
        .with_play_events(events)
        .with_player_visibility(true)
        .with_equipment(true);
    let addr = spawn_server(config).await;
    let mut a = login_and_join(addr, "JoinA", 2).await;
    read_content(&mut a).await;
    // A 穿胸甲（背包 6）：先给料再点两下（9→光标→6）。
    let conn_a = hub.find_conn_by_name("JoinA").expect("A registered");
    drops.load_inventory(conn_a, "JoinA");
    drops.with_inventory(conn_a, |inv| {
        inv.clear_all();
        inv.set_slot(9, Some((100, 1)));
    });
    let frame = click_frame(1, 9, 0);
    mc_network::framing::write_packet(&mut a, packets::PLAY_CLICK_CONTAINER_C2S_ID, &frame)
        .await
        .unwrap();
    read_content(&mut a).await;
    let frame = click_frame(2, 6, 0);
    mc_network::framing::write_packet(&mut a, packets::PLAY_CLICK_CONTAINER_C2S_ID, &frame)
        .await
        .unwrap();
    read_content(&mut a).await;

    // B 进服：新人收旧人胸甲，旧人收新人主手石头。
    let mut b = login_and_join(addr, "JoinB", 2).await;
    read_content(&mut b).await;
    // B 收旧人装备（胸甲单项，entity=旧人对外 id）。
    let got = read_equipment(&mut b).await;
    let entity_a = hub.player_state(conn_a).unwrap().entity_id;
    assert_eq!(
        got.entity_id, entity_a,
        "newcomer must get old player's entity id"
    );
    assert_eq!(got.entries.len(), 1);
    assert_eq!(got.entries[0].0, packets::EquipmentSlot::Chestplate);
    assert_eq!(
        got.entries[0].1,
        packets::Slot {
            components: Vec::new(),
            removed: Vec::new(),
            count: 1,
            item_id: 100,
            potion: None
        }
    );
    // A 收新人装备（主手石头单项）。
    let got = read_equipment(&mut a).await;
    let conn_b = hub.find_conn_by_name("JoinB").expect("B registered");
    let entity_b = hub.player_state(conn_b).unwrap().entity_id;
    assert_eq!(got.entity_id, entity_b);
    assert_eq!(got.entries.len(), 1);
    assert_eq!(got.entries[0].0, packets::EquipmentSlot::MainHand);
    assert_eq!(got.entries[0].1.item_id, mc_world::drops::ITEM_STONE);
}

#[tokio::test]
async fn held_switch_and_chestplate_fan_out_with_slot_and_item() {
    let (_hub, _drops, mut a, mut b) = setup_pair("trigger").await;

    // A 切主手 0→1（石头→泥土）：B 收到 0x68 主手单项，slot/item 与服务端快照一致。
    send_held(&mut a, 1).await;
    let got = read_equipment(&mut b).await;
    assert_eq!(got.entries.len(), 1, "held switch must send a single entry");
    assert_eq!(got.entries[0].0, packets::EquipmentSlot::MainHand);
    assert_eq!(
        got.entries[0].1,
        packets::Slot {
            components: Vec::new(),
            removed: Vec::new(),
            count: 5,
            item_id: mc_world::drops::ITEM_DIRT,
            potion: None
        },
        "mainhand item must match the newly selected hotbar stack"
    );
    // A 本人不收自己的装备包（Ack/ Content 之外无 0x68）。
    match tokio::time::timeout(Duration::from_millis(300), read_frame(&mut a)).await {
        Ok(Ok((id, _))) => assert_ne!(
            id,
            packets::PLAY_SET_EQUIPMENT_S2C_ID,
            "actor must not receive own equipment"
        ),
        _ => {}
    }

    // A 穿胸甲（9→光标→6）：B 收到 0x68 胸甲单项。
    let frame = click_frame(10, 9, 0);
    mc_network::framing::write_packet(&mut a, packets::PLAY_CLICK_CONTAINER_C2S_ID, &frame)
        .await
        .unwrap();
    read_content(&mut a).await;
    // 第一次点击（拿起）只动光标，主手/盔甲未变 → B 无装备包。
    match tokio::time::timeout(Duration::from_millis(300), read_frame(&mut b)).await {
        Ok(Ok((id, _))) => assert_ne!(
            id,
            packets::PLAY_SET_EQUIPMENT_S2C_ID,
            "pickup to cursor must not fan out equipment"
        ),
        _ => {}
    }
    let frame = click_frame(11, 6, 0);
    mc_network::framing::write_packet(&mut a, packets::PLAY_CLICK_CONTAINER_C2S_ID, &frame)
        .await
        .unwrap();
    read_content(&mut a).await;
    let got = read_equipment(&mut b).await;
    assert_eq!(got.entries.len(), 1);
    assert_eq!(got.entries[0].0, packets::EquipmentSlot::Chestplate);
    assert_eq!(
        got.entries[0].1,
        packets::Slot {
            components: Vec::new(),
            removed: Vec::new(),
            count: 1,
            item_id: 100,
            potion: None
        }
    );
}
