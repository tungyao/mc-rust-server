//! P117 端到端：蓄饮（右键举起药水满 32 ticks 由唯一 ticker 结算）。
//! 覆盖开始→到期生效（返瓶+效果）、松开右键取消不消耗、切槽取消、
//! 断线取消（重登药水仍在）、开关关时旧即时路径不变。
//! 开关显式 `.with_potion_effects(true).with_drink_hold(true)`；
//! 库默认关保证既有 potion_effects e2e 包流一字不变。
mod common;

use common::*;
use mc_network::{BroadcastHub, ChunkCache, DropState, NetConfig};
use mc_protocol::packets;
use mc_world::potion_effects::{EFFECT_FLAGS_POTION, EFFECT_STRENGTH};
use mc_world::{MutableWorld, DEFAULT_SEED};
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::{Duration, Instant};

async fn read_content(s: &mut tokio::net::TcpStream) {
    for _ in 0..60 {
        let (id, _) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            return;
        }
    }
    panic!("no container content packet");
}

/// 读到 BlockChangedAck(seq)。
async fn wait_ack(s: &mut tokio::net::TcpStream, seq: i32) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let left = deadline.saturating_duration_since(Instant::now());
        match tokio::time::timeout(left, read_frame(s)).await {
            Ok(Ok((id, payload))) if id == packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID => {
                let (got, _) = mc_protocol::read_varint(&payload).unwrap();
                assert_eq!(got, seq, "ack sequence must echo use item");
                return;
            }
            Ok(Ok((id, _))) => {
                assert_ne!(
                    id,
                    packets::PLAY_UPDATE_MOB_EFFECT_S2C_ID,
                    "effect update must not arrive before ack in hold start"
                );
            }
            _ => break,
        }
    }
    panic!("no ack for seq={seq}");
}

/// 读到第一个 UpdateMobEffect（135）。
async fn read_update(s: &mut tokio::net::TcpStream) -> packets::UpdateMobEffect {
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        let left = deadline.saturating_duration_since(Instant::now());
        match tokio::time::timeout(left, read_frame(s)).await {
            Ok(Ok((id, payload))) if id == packets::PLAY_UPDATE_MOB_EFFECT_S2C_ID => {
                return packets::UpdateMobEffect::decode_body(&payload).unwrap().0;
            }
            Ok(Ok(_)) => continue,
            Ok(Err(e)) => panic!("read failed waiting update: {e}"),
            Err(_) => break,
        }
    }
    panic!("no update-mob-effect packet");
}

/// 在窗口内排空所有包，断言没有 UpdateMobEffect（取消后不应有任何效果包）。
async fn drain_no_update(s: &mut tokio::net::TcpStream, dur: Duration) {
    let deadline = Instant::now() + dur;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        match tokio::time::timeout(left, read_frame(s)).await {
            Ok(Ok((id, _))) => {
                assert_ne!(
                    id,
                    packets::PLAY_UPDATE_MOB_EFFECT_S2C_ID,
                    "cancelled hold must never apply effects"
                );
            }
            _ => return,
        }
    }
}

async fn send_use_item(s: &mut tokio::net::TcpStream, hand: i32, seq: i32) {
    let mut body = Vec::new();
    packets::UseItem {
        hand,
        sequence: seq,
        yaw: 0.0,
        pitch: 0.0,
    }
    .encode_body(&mut body);
    mc_network::framing::write_packet(s, packets::PLAY_USE_ITEM_C2S_ID, &body)
        .await
        .unwrap();
}

/// 松开右键：PlayerAction status=RELEASE_USE_ITEM(6)，位置 0/0/0、face 0、seq 0。
async fn send_release_use_item(s: &mut tokio::net::TcpStream) {
    assert_eq!(packets::PLAYER_ACTION_RELEASE_USE_ITEM, 6);
    let mut body = Vec::new();
    packets::PlayerAction {
        status: packets::PLAYER_ACTION_RELEASE_USE_ITEM,
        x: 0,
        y: 0,
        z: 0,
        face: 0,
        sequence: 0,
    }
    .encode_body(&mut body);
    mc_network::framing::write_packet(s, packets::PLAY_PLAYER_ACTION_C2S_ID, &body)
        .await
        .unwrap();
}

async fn send_set_held(s: &mut tokio::net::TcpStream, slot: u8) {
    mc_network::framing::write_packet(s, packets::PLAY_SET_HELD_ITEM_C2S_ID, &[0u8, slot])
        .await
        .unwrap();
}

fn holder_of(name: &str) -> u32 {
    let idx = mc_world::brewing::potion_index(name).expect("brewing table must contain potion");
    mc_world::brewing::potion_holder_id(idx)
}

fn give_potion_in_hand(drops: &DropState, hub: &BroadcastHub, username: &str, holder: u32) {
    let conn = hub
        .find_conn_by_name(username)
        .expect("player must be registered");
    if drops.with_inventory(conn, |_| ()).is_none() {
        drops.load_inventory(conn, username);
    }
    drops.with_inventory(conn, |inv| {
        inv.set_slot_with_potion(36, Some((mc_world::drops::ITEM_POTION, 1, Some(holder))));
    });
}

fn held_potion(
    drops: &DropState,
    hub: &BroadcastHub,
    username: &str,
) -> Option<(i32, i32, Option<u32>)> {
    let conn = hub.find_conn_by_name(username)?;
    drops
        .with_inventory(conn, |inv| inv.get_with_potion(36))
        .flatten()
}

async fn setup_single(
    tag: &str,
    username: &str,
    drink_hold: bool,
) -> (
    Arc<BroadcastHub>,
    Arc<DropState>,
    tokio::net::TcpStream,
    std::net::SocketAddr,
) {
    let dir = std::env::temp_dir().join(format!("mc-p117-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
    let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
    let hub = Arc::new(BroadcastHub::new());
    let drops = Arc::new(DropState::new(dir, DEFAULT_SEED));
    let (events, _rx) = crossbeam_channel::unbounded();
    let config = NetConfig::new(100, tag.into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_chunk_cache(cache)
        .with_mutable_world(Arc::clone(&mutable))
        .with_drops(Arc::clone(&drops))
        .with_hub(Arc::clone(&hub))
        .with_play_events(events)
        .with_potion_effects(true)
        .with_drink_hold(drink_hold);
    let addr = spawn_server(config).await;
    let mut s = login_and_join(addr, username, 2).await;
    read_content(&mut s).await;
    (hub, drops, s, addr)
}

#[tokio::test]
async fn hold_expires_after_32_ticks_bottle_and_effect() {
    let (hub, drops, mut s, _addr) = setup_single("expire", "Holder", true).await;
    let conn = hub.find_conn_by_name("Holder").unwrap();
    give_potion_in_hand(&drops, &hub, "Holder", holder_of("minecraft:strength"));
    let t0 = Instant::now();
    send_use_item(&mut s, 0, 11).await;
    wait_ack(&mut s, 11).await;
    // Ack 到达时仅登记 pending：瓶未消耗、无效果（结算要等满 32 ticks≈1.6s）。
    assert!(
        drops.pending_drink(conn).is_some(),
        "use item with hold on must register pending, not settle instantly"
    );
    assert_eq!(
        held_potion(&drops, &hub, "Holder"),
        Some((mc_world::drops::ITEM_POTION, 1, Some(34)))
    );
    // 到期：本人收到 strength 更新（entity=1/3600），且不可能在 1.2s 内到达。
    let u = read_update(&mut s).await;
    let elapsed = t0.elapsed();
    assert!(
        elapsed >= Duration::from_millis(1200),
        "hold must wait ~32 ticks before settling, elapsed={elapsed:?}"
    );
    assert_eq!(
        u,
        packets::UpdateMobEffect {
            entity_id: 1,
            effect_id: EFFECT_STRENGTH,
            amplifier: 0,
            duration: 3600,
            flags: EFFECT_FLAGS_POTION,
        }
    );
    assert_eq!(
        held_potion(&drops, &hub, "Holder"),
        Some((mc_world::drops::ITEM_GLASS_BOTTLE, 1, None)),
        "expiry must return glass bottle like instant path"
    );
    assert!(
        drops.pending_drink(conn).is_none(),
        "settled pending must be taken"
    );
    assert_eq!(drops.active_effects(conn).len(), 1);
}

#[tokio::test]
async fn release_use_item_cancels_without_consuming() {
    let (hub, drops, mut s, _addr) = setup_single("release", "Releaser", true).await;
    let conn = hub.find_conn_by_name("Releaser").unwrap();
    give_potion_in_hand(&drops, &hub, "Releaser", holder_of("minecraft:strength"));
    send_use_item(&mut s, 0, 12).await;
    wait_ack(&mut s, 12).await;
    assert!(drops.pending_drink(conn).is_some());
    tokio::time::sleep(Duration::from_millis(300)).await;
    send_release_use_item(&mut s).await;
    // 取消即刻生效（下个 tick 前 pending 已摘）。
    let deadline = Instant::now() + Duration::from_secs(2);
    while drops.pending_drink(conn).is_some() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        drops.pending_drink(conn).is_none(),
        "release must cancel pending"
    );
    // 等过原到期点（共 ~2.5s）：无效果包、瓶原样。
    drain_no_update(&mut s, Duration::from_millis(2200)).await;
    assert_eq!(
        held_potion(&drops, &hub, "Releaser"),
        Some((mc_world::drops::ITEM_POTION, 1, Some(34))),
        "release cancel must not consume the bottle"
    );
    assert!(drops.active_effects(conn).is_empty());
}

#[tokio::test]
async fn held_slot_switch_cancels_without_consuming() {
    let (hub, drops, mut s, _addr) = setup_single("switch", "Switcher", true).await;
    let conn = hub.find_conn_by_name("Switcher").unwrap();
    give_potion_in_hand(&drops, &hub, "Switcher", holder_of("minecraft:strength"));
    send_use_item(&mut s, 0, 13).await;
    wait_ack(&mut s, 13).await;
    assert!(drops.pending_drink(conn).is_some());
    send_set_held(&mut s, 1).await;
    let deadline = Instant::now() + Duration::from_secs(2);
    while drops.pending_drink(conn).is_some() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        drops.pending_drink(conn).is_none(),
        "held switch must cancel pending"
    );
    assert_eq!(
        drops.with_inventory(conn, |inv| inv.selected_slot_index()),
        Some(37),
        "the switch itself must still apply"
    );
    drain_no_update(&mut s, Duration::from_millis(2200)).await;
    assert_eq!(
        held_potion(&drops, &hub, "Switcher"),
        Some((mc_world::drops::ITEM_POTION, 1, Some(34))),
        "slot-switch cancel must not consume the bottle"
    );
    assert!(drops.active_effects(conn).is_empty());
}

#[tokio::test]
async fn disconnect_cancels_pending_and_relogin_keeps_potion() {
    let (hub, drops, mut s, addr) = setup_single("offline", "Quitter", true).await;
    let conn_old = hub.find_conn_by_name("Quitter").unwrap();
    give_potion_in_hand(&drops, &hub, "Quitter", holder_of("minecraft:strength"));
    send_use_item(&mut s, 0, 14).await;
    wait_ack(&mut s, 14).await;
    assert!(drops.pending_drink(conn_old).is_some());
    drop(s);
    // 断线清理（unload）摘 pending；且不会被 ticker 当作到期结算。
    let deadline = Instant::now() + Duration::from_secs(5);
    while drops.pending_drink(conn_old).is_some() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        drops.pending_drink(conn_old).is_none(),
        "disconnect must cancel pending"
    );
    assert!(
        drops.active_effects(conn_old).is_empty(),
        "disconnect must not settle effects"
    );
    // 重登：刷盘背包里药水原样（取消未消耗）。
    let mut s2 = login_and_join(addr, "Quitter", 2).await;
    read_content(&mut s2).await;
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut found = None;
    while Instant::now() < deadline {
        found = held_potion(&drops, &hub, "Quitter");
        if found == Some((mc_world::drops::ITEM_POTION, 1, Some(34))) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        found,
        Some((mc_world::drops::ITEM_POTION, 1, Some(34))),
        "relogin must restore the unconsumed potion"
    );
}

#[tokio::test]
async fn drink_hold_off_keeps_instant_legacy_path() {
    let (hub, drops, mut s, _addr) = setup_single("off", "Instant", false).await;
    let conn = hub.find_conn_by_name("Instant").unwrap();
    give_potion_in_hand(&drops, &hub, "Instant", holder_of("minecraft:strength"));
    send_use_item(&mut s, 0, 15).await;
    // 关时与旧行为一致：立即上效果 + 返瓶，从不登记 pending。
    let u = read_update(&mut s).await;
    assert_eq!(
        (u.entity_id, u.effect_id, u.duration),
        (1, EFFECT_STRENGTH, 3600)
    );
    assert_eq!(
        held_potion(&drops, &hub, "Instant"),
        Some((mc_world::drops::ITEM_GLASS_BOTTLE, 1, None))
    );
    assert!(
        drops.pending_drink(conn).is_none(),
        "hold off must never register pending"
    );
}
