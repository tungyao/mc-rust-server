//! P105 socket e2e：带 damage 组件的工具挖掘 → SetContainerSlot 且 damage+1；
//! 耐久耗尽清槽；过快 START→STOP 不破坏（速度门）。共享脚手架见 common.rs。
mod common;

use common::*;
use mc_network::{BroadcastHub, ChunkCache, DropState, NetConfig};
use mc_protocol::packets::{self, ComponentEntry};
use mc_protocol::read_varint;
use mc_world::inventory_components::StackWithComponents;
use mc_world::{MutableWorld, PlayerInventory, WorldGen, DEFAULT_SEED};
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;

fn damaged_pickaxe(damage: i32) -> StackWithComponents {
    StackWithComponents {
        item_id: mc_world::tools::PICKAXES[0].item_id, // wooden_pickaxe, cap 59
        count: 1,
        potion: None,
        components: vec![ComponentEntry::damage(damage)],
        removed: Vec::new(),
    }
}

async fn dig(s: &mut TcpStream, status: i32, x: i32, y: i32, z: i32, seq: i32) {
    let mut body = Vec::new();
    packets::PlayerAction { status, x, y, z, face: 1, sequence: seq }.encode_body(&mut body);
    mc_network::framing::write_packet(s, packets::PLAY_PLAYER_ACTION_C2S_ID, &body)
        .await
        .unwrap();
}

/// 读到 seq 的 Ack，并再收 `after_ack` 帧（耐久同步紧跟 Ack 之后）。
async fn read_dig_frames(s: &mut TcpStream, seq: i32, after_ack: usize) -> Vec<(i32, Vec<u8>)> {
    let mut out = Vec::new();
    let mut ack_at = None;
    for _ in 0..32 {
        let Ok(Ok(frame)) = tokio::time::timeout(Duration::from_millis(400), read_frame(s)).await
        else {
            break;
        };
        let is_ack = frame.0 == packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID
            && read_varint(&frame.1).map(|(v, _)| v == seq).unwrap_or(false);
        out.push(frame);
        if is_ack {
            ack_at = Some(out.len());
            break;
        }
    }
    assert!(ack_at.is_some(), "dig seq {seq} must be acked");
    for _ in 0..after_ack {
        let Ok(Ok(frame)) = tokio::time::timeout(Duration::from_millis(400), read_frame(s)).await
        else {
            break;
        };
        out.push(frame);
    }
    out
}

fn slot_syncs(frames: &[(i32, Vec<u8>)]) -> Vec<packets::SetContainerSlot> {
    frames
        .iter()
        .filter(|(id, _)| *id == packets::PLAY_SET_CONTAINER_SLOT_S2C_ID)
        .map(|(_, body)| packets::SetContainerSlot::decode_body(body).unwrap().0)
        .collect()
}

struct Fixture {
    dir: std::path::PathBuf,
    addr: std::net::SocketAddr,
    mutable: Arc<MutableWorld>,
    drops: Arc<DropState>,
    _hub: Arc<BroadcastHub>,
    user: String,
    pos: (i32, i32, i32),
}

impl Fixture {
    async fn new(tag: &str, user: &str, damage: i32) -> Self {
        let dir = std::env::temp_dir().join(format!("mc-p105-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut inv = PlayerInventory::new();
        inv.set_slot_with_components(36, Some(damaged_pickaxe(damage)));
        inv.save_to_dir(&dir, user, DEFAULT_SEED).unwrap();
        let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
        let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
        let drops = Arc::new(DropState::new(dir.clone(), DEFAULT_SEED));
        let hub = Arc::new(BroadcastHub::new());
        // 故意不开 tool_rules：P105 耐久/速度门与 P47 掉落开关独立。
        let config = NetConfig::new(100, tag.into(), Arc::new(AtomicUsize::new(0)))
            .with_view_distance(2)
            .with_chunk_cache(cache)
            .with_mutable_world(Arc::clone(&mutable))
            .with_drops(Arc::clone(&drops))
            .with_hub(Arc::clone(&hub))
            .with_tool_durability(true);
        let addr = spawn_server(config).await;
        let spawn = WorldGen::new(DEFAULT_SEED).spawn_pos();
        let pos = (spawn.0, spawn.1 - 1, spawn.2);
        Self { dir, addr, mutable, drops, _hub: hub, user: user.to_string(), pos }
    }

    async fn joined(&self) -> TcpStream {
        let mut s = login_and_join(self.addr, &self.user, 2).await;
        let spawn = WorldGen::new(DEFAULT_SEED).spawn_pos();
        send_pos_y(
            &mut s,
            spawn.0 as f64 + 0.5,
            spawn.1 as f64,
            spawn.2 as f64 + 0.5,
        )
        .await;
        // 排掉 Join 的全量背包同步，后续帧只属于挖掘。
        let _ = read_content(&mut s).await;
        s
    }

    fn cleanup(&self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn read_content(s: &mut TcpStream) -> packets::SetContainerContent {
    for _ in 0..40 {
        let (id, payload) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            return packets::SetContainerContent::decode_body(&payload).unwrap().0;
        }
    }
    panic!("no container content packet");
}

#[tokio::test]
async fn successful_dig_consumes_one_durability_and_syncs_slot() {
    let f = Fixture::new("durability", "Digger", 10).await;
    let mut s = f.joined().await;
    let (x, y, z) = f.pos;
    // grass_block hardness 0.6 / wood speed 2 -> 450ms；等够门槛再 STOP。
    dig(&mut s, packets::PLAYER_ACTION_START_DIG, x, y, z, 31).await;
    let _ = read_dig_frames(&mut s, 31, 0).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    dig(&mut s, packets::PLAYER_ACTION_FINISH_DIG, x, y, z, 32).await;
    let frames = read_dig_frames(&mut s, 32, 5).await;
    assert_eq!(f.mutable.get(x, y, z), mc_world::AIR_BLOCK_ID, "valid dig must break");
    let syncs = slot_syncs(&frames);
    assert_eq!(syncs.len(), 1, "exactly one SetContainerSlot for the worn tool");
    let slot = &syncs[0];
    assert_eq!(slot.slot, 36);
    assert_eq!(slot.data.item_id, mc_world::tools::PICKAXES[0].item_id);
    assert_eq!(slot.data.damage(), Some(11), "damage must be 10 + 1");
    let conn = f._hub.find_conn_by_name("Digger").expect("joined");
    assert_eq!(
        f.drops.with_inventory(conn, |inv| inv.get_with_components(36).unwrap().damage()),
        Some(Some(11))
    );
    drop(s);
    f.cleanup();
}

#[tokio::test]
async fn exhausted_tool_disappears_from_slot() {
    let f = Fixture::new("break", "Breaker", 58).await;
    let mut s = f.joined().await;
    let (x, y, z) = f.pos;
    dig(&mut s, packets::PLAYER_ACTION_START_DIG, x, y, z, 41).await;
    let _ = read_dig_frames(&mut s, 41, 0).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    dig(&mut s, packets::PLAYER_ACTION_FINISH_DIG, x, y, z, 42).await;
    let frames = read_dig_frames(&mut s, 42, 5).await;
    assert_eq!(f.mutable.get(x, y, z), mc_world::AIR_BLOCK_ID);
    let syncs = slot_syncs(&frames);
    assert_eq!(syncs.len(), 1);
    assert_eq!(syncs[0].data.item_id, 0, "broken tool slot must be empty");
    let conn = f._hub.find_conn_by_name("Breaker").expect("joined");
    assert!(f.drops.with_inventory(conn, |inv| inv.get_with_components(36)).flatten().is_none());
    drop(s);
    f.cleanup();
}

#[tokio::test]
async fn instant_start_stop_is_acked_but_does_not_break_or_consume() {
    let f = Fixture::new("fastclick", "Quick", 10).await;
    let mut s = f.joined().await;
    let (x, y, z) = f.pos;
    dig(&mut s, packets::PLAYER_ACTION_START_DIG, x, y, z, 51).await;
    let _ = read_dig_frames(&mut s, 51, 0).await;
    // 不给挖掘时间：客户端快速点击的 START→STOP。
    dig(&mut s, packets::PLAYER_ACTION_FINISH_DIG, x, y, z, 52).await;
    let frames = read_dig_frames(&mut s, 52, 5).await;
    assert_eq!(f.mutable.get(x, y, z), mc_world::GRASS_BLOCK_ID, "fast dig must not break");
    assert!(slot_syncs(&frames).is_empty(), "fast dig must not consume durability");
    assert!(
        frames.iter().all(|(id, _)| *id != packets::PLAY_BLOCK_UPDATE_S2C_ID),
        "gated dig must not emit BlockUpdate"
    );
    let conn = f._hub.find_conn_by_name("Quick").expect("joined");
    assert_eq!(
        f.drops.with_inventory(conn, |inv| inv.get_with_components(36).unwrap().damage()),
        Some(Some(10)),
        "durability unchanged on gated dig"
    );
    drop(s);
    f.cleanup();
}
