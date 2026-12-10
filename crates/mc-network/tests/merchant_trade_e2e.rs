//! P108 socket e2e：后台队列生成村民 → 右键收到 OpenScreen(9/merchant=19) +
//! merchant_offers(0x35) → select_trade(0x34) 成功背包变化 → 次数耗尽失败反馈且不断线。
//! 另验证 admin `queue_trade_open` 只经 hub 入队即可给在线玩家开窗。
//! 开关显式 `.with_mobs(true).with_trading(true)`（库默认两个都关，旧包流不变）。
mod common;

use common::*;
use mc_network::{BroadcastHub, ChunkCache, DropState, NetConfig};
use mc_protocol::packets;
use mc_world::{MutableWorld, WorldGen, DEFAULT_SEED};
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;

fn server_config(
    tag: &str,
    mutable: Arc<MutableWorld>,
    cache: Arc<ChunkCache>,
    hub: Arc<BroadcastHub>,
    drops: Arc<DropState>,
) -> NetConfig {
    let (events, _rx) = crossbeam_channel::unbounded();
    std::mem::forget(_rx);
    NetConfig::new(100, tag.into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_chunk_cache(cache)
        .with_mutable_world(mutable)
        .with_drops(drops)
        .with_hub(hub)
        .with_play_events(events)
        .with_mobs(true)
        .with_trading(true)
}

async fn setup(tag: &str) -> (Arc<DropState>, Arc<BroadcastHub>, std::net::SocketAddr) {
    let dir = std::env::temp_dir().join(format!("mc-p108-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
    let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
    let hub = Arc::new(BroadcastHub::new());
    let drops = Arc::new(DropState::new(dir, DEFAULT_SEED));
    let addr = spawn_server(server_config(tag, mutable, cache, hub.clone(), drops.clone())).await;
    (drops, hub, addr)
}

async fn next_frame_where(
    s: &mut TcpStream,
    pred: impl Fn(i32, &[u8]) -> bool,
    what: &str,
) -> (i32, Vec<u8>) {
    for _ in 0..400 {
        let (id, payload) = read_frame_timeout(s, Duration::from_secs(5))
            .await
            .unwrap_or_else(|e| panic!("waiting for {what}: {e}"));
        if pred(id, &payload) {
            return (id, payload);
        }
    }
    panic!("no {what} frame");
}

async fn drain_for(s: &mut TcpStream, dur: Duration) -> Vec<(i32, Vec<u8>)> {
    let mut out = Vec::new();
    let deadline = tokio::time::Instant::now() + dur;
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        if left.is_zero() {
            break;
        }
        match tokio::time::timeout(left, read_frame(s)).await {
            Ok(Ok(frame)) => out.push(frame),
            _ => break,
        }
    }
    out
}

fn enqueue_villager(drops: &DropState) {
    let spawn = WorldGen::new(DEFAULT_SEED).spawn_pos();
    drops.enqueue_mob_command(mc_world::MobCommand::Spawn {
        entity_type_id: mc_world::villager_entity_type_id(),
        anchor: (spawn.0 as f64 + 2.5, spawn.1 as f64, spawn.2 as f64 + 0.5),
        baby: false,
        custom_name: Some("Merchant".into()),
    });
}

async fn spawn_seen_by(s: &mut TcpStream) -> i32 {
    let ty = mc_world::villager_entity_type_id();
    let (_, payload) = next_frame_where(
        s,
        |id, body| {
            id == packets::PLAY_SPAWN_ENTITY_S2C_ID
                && packets::SpawnMobEntity::decode_body(body)
                    .map(|(m, _)| m.entity_type_id == ty)
                    .unwrap_or(false)
        },
        "villager spawn",
    )
    .await;
    packets::SpawnMobEntity::decode_body(&payload).unwrap().0.entity_id
}

async fn send_interact(s: &mut TcpStream, entity_id: i32) {
    let v = packets::MobInteract {
        entity_id,
        hand: 0,
        target: packets::LpVec3::zero(),
        sneaking: false,
    };
    let mut body = Vec::new();
    packets::encode_interact_c2s(&v, &mut body);
    mc_network::framing::write_packet(s, packets::PLAY_INTERACT_C2S_ID, &body)
        .await
        .unwrap();
}

async fn send_select(s: &mut TcpStream, index: i32) {
    let mut body = Vec::new();
    packets::encode_select_trade_c2s(index, &mut body);
    mc_network::framing::write_packet(s, packets::PLAY_SELECT_TRADE_C2S_ID, &body)
        .await
        .unwrap();
}

fn offer_uses(body: &[u8]) -> Option<i32> {
    packets::MerchantOffers::decode_body(body)
        .ok()
        .map(|(p, _)| p.offers[0].uses)
}

fn inventory_stone_and_bread(body: &[u8]) -> (i32, i32) {
    let (content, _) = packets::SetContainerContent::decode_body(body).unwrap();
    let stone = mc_registry::item_id("minecraft:stone").unwrap() as i32;
    let bread = mc_registry::item_id("minecraft:bread").unwrap() as i32;
    let sum = |id| {
        content
            .slots
            .iter()
            .filter(|s| s.item_id == id)
            .map(|s| s.count)
            .sum()
    };
    (sum(stone), sum(bread))
}

#[tokio::test]
async fn right_click_villager_trades_then_exhaustion_feedback_keeps_connection() {
    let (drops, _hub, addr) = setup("flow").await;
    let mut s = login_and_join(addr, "Trader", 2).await;
    // Join 初始包流排空到背包全量。
    let (_, _) = next_frame_where(
        &mut s,
        |id, _| id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID,
        "initial inventory",
    )
    .await;
    enqueue_villager(&drops);
    let villager = spawn_seen_by(&mut s).await;
    assert!(villager >= 1000);

    // 右键村民：OpenScreen(window=9, menu=19) + merchant_offers(0x35, 5 条)。
    send_interact(&mut s, villager).await;
    let (_, screen_body) = next_frame_where(
        &mut s,
        |id, _| id == packets::PLAY_OPEN_SCREEN_S2C_ID,
        "merchant open screen",
    )
    .await;
    let (screen, _) = packets::OpenScreen::decode_body(&screen_body).unwrap();
    assert_eq!(screen.window_id, 9);
    assert_eq!(screen.menu_type, 19);
    let (_, offers_body) = next_frame_where(
        &mut s,
        |id, _| id == packets::PLAY_MERCHANT_OFFERS_S2C_ID,
        "merchant offers",
    )
    .await;
    let (offers, _) = packets::MerchantOffers::decode_body(&offers_body).unwrap();
    assert_eq!(offers.window_id, 9);
    assert_eq!(offers.offers.len(), 5);
    assert_eq!(offers.offers[0].uses, 0);

    // 选 buy#0（石头 ×4 → 面包）：背包石头 64→60，产物面包 +1，offers uses=1。
    send_select(&mut s, 0).await;
    let (_, inv_body) = next_frame_where(
        &mut s,
        |id, _| id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID,
        "post-trade inventory",
    )
    .await;
    let (stone, bread) = inventory_stone_and_bread(&inv_body);
    assert_eq!((stone, bread), (60, 1), "trade must consume cost and give output");
    let (_, updated) = next_frame_where(
        &mut s,
        |id, body| id == packets::PLAY_MERCHANT_OFFERS_S2C_ID && offer_uses(body) == Some(1),
        "offers after first trade",
    )
    .await;
    assert_eq!(offer_uses(&updated), Some(1));

    // 再用 11 次到上限 12；第 13 次失败：SystemChat 反馈，连接仍可收包。
    for _ in 0..11 {
        send_select(&mut s, 0).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let frames = drain_for(&mut s, Duration::from_secs(2)).await;
    let max_uses = offers.offers[0].max_uses;
    let seen_uses: Vec<i32> = frames
        .iter()
        .filter(|(id, _)| *id == packets::PLAY_MERCHANT_OFFERS_S2C_ID)
        .filter_map(|(_, b)| offer_uses(b))
        .collect();
    assert!(
        seen_uses.iter().any(|u| *u == max_uses),
        "offers must refresh to exhausted uses: {seen_uses:?}"
    );
    send_select(&mut s, 0).await;
    let (_, chat_body) = next_frame_where(
        &mut s,
        |id, body| {
            id == packets::PLAY_SYSTEM_CHAT_S2C_ID
                && packets::SystemChat::decode_body(body)
                    .map(|(c, _)| c.text.contains("用尽"))
                    .unwrap_or(false)
        },
        "exhaustion feedback",
    )
    .await;
    let (chat, _) = packets::SystemChat::decode_body(&chat_body).unwrap();
    assert!(chat.text.contains("用尽"), "stock/uses exhaustion must be reported");

    // 失败后不断线：再次右键仍能收到开窗（若 socket 已关则会读超时/EOF）。
    send_interact(&mut s, villager).await;
    let _ = next_frame_where(
        &mut s,
        |id, _| id == packets::PLAY_OPEN_SCREEN_S2C_ID,
        "reopen after failed trade",
    )
    .await;
}

#[tokio::test]
async fn admin_trade_open_queues_via_hub_without_touching_socket() {
    let (drops, hub, addr) = setup("admin").await;
    let mut s = login_and_join(addr, "Buyer", 2).await;
    let (_, _) = next_frame_where(
        &mut s,
        |id, _| id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID,
        "initial inventory",
    )
    .await;
    enqueue_villager(&drops);
    let villager = spawn_seen_by(&mut s).await;
    // admin 线程唯一入口：只写 DropState 会话 + hub 队列（不持 socket）。
    let conn = mc_network::queue_trade_open(&hub, &drops, "Buyer", villager).unwrap();
    assert!(conn > 0);
    assert_eq!(drops.trade_session(conn), Some(villager));
    let (_, body) = next_frame_where(
        &mut s,
        |id, _| id == packets::PLAY_MERCHANT_OFFERS_S2C_ID,
        "admin-queued offers",
    )
    .await;
    let (offers, _) = packets::MerchantOffers::decode_body(&body).unwrap();
    assert_eq!(offers.window_id, 9);
    assert_eq!(offers.offers.len(), 5);
}
