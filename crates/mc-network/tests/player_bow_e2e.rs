//! P128 端到端：玩家持普通弓右键拉弓（UseItem 登记 pending）→ 松开右键
//! （PlayerAction RELEASE_USE_ITEM=6）发射，玩家收到箭 AddEntity(type=6)
//! 并扣 1 支箭；太短不射、切槽取消不消耗、没箭不射、创造不消耗、玩家箭
//! 命中生物走同一结算。配置显式不开 `drink_hold`/`potion_effects`/
//! `with_hostile_combat`（仅命中生物一例开 with_mobs）：拉弓与蓄饮开关
//! 独立、且不依赖敌对开关（玩家箭由同一唯一 ticker 推进）。
mod common;

use common::*;
use mc_network::{BroadcastHub, ChunkCache, DropState, GameMode, NetConfig};
use mc_protocol::packets;
use mc_world::{MutableWorld, DEFAULT_SEED};
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::{Duration, Instant};

const ITEM_BOW: i32 = mc_world::drops::ITEM_BOW;
const ITEM_ARROW: i32 = mc_world::drops::ITEM_ARROW;

async fn read_content(s: &mut tokio::net::TcpStream) {
    for _ in 0..60 {
        let (id, _) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            return;
        }
    }
    panic!("no container content packet");
}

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
            Ok(Ok(_)) => continue,
            _ => break,
        }
    }
    panic!("no ack for seq={seq}");
}

async fn send_use_item(s: &mut tokio::net::TcpStream, seq: i32) {
    let mut body = Vec::new();
    packets::UseItem {
        hand: 0,
        sequence: seq,
        yaw: 0.0,
        pitch: 0.0,
    }
    .encode_body(&mut body);
    mc_network::framing::write_packet(s, packets::PLAY_USE_ITEM_C2S_ID, &body)
        .await
        .unwrap();
}

async fn send_release(s: &mut tokio::net::TcpStream) {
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

/// 等箭 AddEntity（type=arrow 生成表 id）：命中返回其 entity_id，超时 None。
async fn wait_arrow_spawn(s: &mut tokio::net::TcpStream, timeout: Duration) -> Option<i32> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let left = deadline.saturating_duration_since(Instant::now());
        match read_frame_timeout(s, left).await {
            Ok((id, payload)) if id == packets::PLAY_SPAWN_ENTITY_S2C_ID => {
                if let Ok((sp, _)) = packets::SpawnMobEntity::decode_body(&payload) {
                    if sp.entity_type_id == mc_world::arrow_entity_type_id() {
                        return Some(sp.entity_id);
                    }
                }
            }
            Ok(_) => continue,
            Err(_) => return None,
        }
    }
    None
}

/// 窗口内不得出现箭 AddEntity（不射断言用）。
async fn drain_no_arrow(s: &mut tokio::net::TcpStream, dur: Duration) {
    assert!(
        wait_arrow_spawn(s, dur).await.is_none(),
        "must not spawn any arrow"
    );
}

fn give_bow(drops: &DropState, hub: &BroadcastHub, username: &str, ammo: i32) {
    let conn = hub.find_conn_by_name(username).expect("registered");
    if drops.with_inventory(conn, |_| ()).is_none() {
        drops.load_inventory(conn, username);
    }
    drops.with_inventory(conn, |inv| {
        inv.set_slot(36, Some((ITEM_BOW, 1)));
        inv.set_slot(
            37,
            if ammo > 0 {
                Some((ITEM_ARROW, ammo))
            } else {
                None
            },
        );
    });
}

fn arrow_count(drops: &DropState, hub: &BroadcastHub, username: &str) -> Option<(i32, i32)> {
    let conn = hub.find_conn_by_name(username)?;
    drops.with_inventory(conn, |inv| inv.get(37)).flatten()
}

async fn setup_single(
    tag: &str,
    username: &str,
    with_mobs: bool,
) -> (
    Arc<BroadcastHub>,
    Arc<DropState>,
    Arc<MutableWorld>,
    tokio::net::TcpStream,
) {
    let dir = std::env::temp_dir().join(format!("mc-p128-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
    let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
    let hub = Arc::new(BroadcastHub::new());
    let drops = Arc::new(DropState::new(dir, DEFAULT_SEED));
    let (events, _rx) = crossbeam_channel::unbounded();
    std::mem::forget(_rx);
    let mut config = NetConfig::new(100, tag.into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_chunk_cache(cache)
        .with_mutable_world(Arc::clone(&mutable))
        .with_drops(Arc::clone(&drops))
        .with_hub(Arc::clone(&hub))
        .with_play_events(events);
    if with_mobs {
        config = config.with_mobs(true);
    }
    let addr = spawn_server(config).await;
    let mut s = login_and_join(addr, username, 2).await;
    read_content(&mut s).await;
    (hub, drops, mutable, s)
}

/// 拉弓起手：UseItem → Ack，且 pending 已登记、无蓄饮 pending（独立性）。
async fn begin_draw(
    s: &mut tokio::net::TcpStream,
    drops: &DropState,
    hub: &BroadcastHub,
    username: &str,
    seq: i32,
) {
    let conn = hub.find_conn_by_name(username).unwrap();
    send_use_item(s, seq).await;
    wait_ack(s, seq).await;
    assert!(
        drops.pending_bow(conn).is_some(),
        "use item with bow must register pending draw"
    );
    assert!(
        drops.pending_drink(conn).is_none(),
        "bow draw must not enter drink table"
    );
}

async fn wait_pending_gone(drops: &DropState, hub: &BroadcastHub, username: &str) {
    let conn = hub.find_conn_by_name(username).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while drops.pending_bow(conn).is_some() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(drops.pending_bow(conn).is_none(), "pending must be settled");
}

#[tokio::test]
async fn full_draw_release_fires_arrow_and_consumes_one() {
    let (hub, drops, _world, mut s) = setup_single("full", "BowFull", false).await;
    give_bow(&drops, &hub, "BowFull", 8);
    begin_draw(&mut s, &drops, &hub, "BowFull", 21).await;
    // 满 20 ticks（1.0s）以上再松开：满弓。
    tokio::time::sleep(Duration::from_millis(1200)).await;
    send_release(&mut s).await;
    let arrow_id = wait_arrow_spawn(&mut s, Duration::from_secs(5))
        .await
        .expect("full-draw release must spawn arrow AddEntity (type=6)");
    assert!(arrow_id > 0);
    wait_pending_gone(&drops, &hub, "BowFull").await;
    assert_eq!(
        arrow_count(&drops, &hub, "BowFull"),
        Some((ITEM_ARROW, 7)),
        "survival must consume exactly one arrow"
    );
}

#[tokio::test]
async fn half_draw_release_still_fires() {
    let (hub, drops, _world, mut s) = setup_single("half", "BowHalf", false).await;
    give_bow(&drops, &hub, "BowHalf", 8);
    begin_draw(&mut s, &drops, &hub, "BowHalf", 22).await;
    // 约 10 ticks（0.5s）：半弓弱射仍应发箭（速度/伤害数值金例在单测 pin）。
    tokio::time::sleep(Duration::from_millis(550)).await;
    send_release(&mut s).await;
    assert!(
        wait_arrow_spawn(&mut s, Duration::from_secs(5))
            .await
            .is_some(),
        "half-draw release must fire a weaker arrow"
    );
    assert_eq!(arrow_count(&drops, &hub, "BowHalf"), Some((ITEM_ARROW, 7)));
}

#[tokio::test]
async fn too_short_release_never_fires_or_consumes() {
    let (hub, drops, _world, mut s) = setup_single("short", "BowShort", false).await;
    give_bow(&drops, &hub, "BowShort", 8);
    begin_draw(&mut s, &drops, &hub, "BowShort", 23).await;
    send_release(&mut s).await;
    drain_no_arrow(&mut s, Duration::from_millis(1500)).await;
    assert_eq!(
        arrow_count(&drops, &hub, "BowShort"),
        Some((ITEM_ARROW, 8)),
        "too-short release must not consume"
    );
}

#[tokio::test]
async fn slot_switch_cancels_without_consuming() {
    let (hub, drops, _world, mut s) = setup_single("switch", "BowSwitch", false).await;
    give_bow(&drops, &hub, "BowSwitch", 8);
    begin_draw(&mut s, &drops, &hub, "BowSwitch", 24).await;
    send_set_held(&mut s, 2).await;
    wait_pending_gone(&drops, &hub, "BowSwitch").await;
    // 即使等满蓄力再松开，已取消的拉弓也不得发射（不消耗）。
    tokio::time::sleep(Duration::from_millis(1200)).await;
    send_release(&mut s).await;
    drain_no_arrow(&mut s, Duration::from_millis(1500)).await;
    assert_eq!(
        arrow_count(&drops, &hub, "BowSwitch"),
        Some((ITEM_ARROW, 8))
    );
}

#[tokio::test]
async fn no_ammo_survival_never_fires() {
    let (hub, drops, _world, mut s) = setup_single("noammo", "BowNoAmmo", false).await;
    give_bow(&drops, &hub, "BowNoAmmo", 0);
    begin_draw(&mut s, &drops, &hub, "BowNoAmmo", 25).await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    send_release(&mut s).await;
    drain_no_arrow(&mut s, Duration::from_millis(1500)).await;
    assert_eq!(arrow_count(&drops, &hub, "BowNoAmmo"), None);
}

#[tokio::test]
async fn creative_fires_without_consuming() {
    let (hub, drops, _world, mut s) = setup_single("creative", "BowCreative", false).await;
    give_bow(&drops, &hub, "BowCreative", 8);
    let conn = hub.find_conn_by_name("BowCreative").unwrap();
    assert!(hub.set_gamemode(conn, GameMode::Creative));
    begin_draw(&mut s, &drops, &hub, "BowCreative", 26).await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    send_release(&mut s).await;
    assert!(
        wait_arrow_spawn(&mut s, Duration::from_secs(5))
            .await
            .is_some(),
        "creative full draw must fire"
    );
    assert_eq!(
        arrow_count(&drops, &hub, "BowCreative"),
        Some((ITEM_ARROW, 8)),
        "creative must not consume arrows (hub gamemode no-consume口径)"
    );
}

#[tokio::test]
async fn player_arrow_hits_pig_with_same_settlement() {
    let (hub, drops, mutable, mut s) = setup_single("pighit", "BowPig", true).await;
    let conn = hub.find_conn_by_name("BowPig").unwrap();
    let pos = hub.conn_pos(conn).unwrap().0;
    let (px, py, pz) = (
        pos.0.floor() as i32,
        pos.1.floor() as i32,
        pos.2.floor() as i32,
    );
    for x in px - 4..=px + 12 {
        for z in pz - 4..=pz + 4 {
            mutable.set(x, py - 1, z, mc_world::STONE_BLOCK_ID);
            for y in py..=py + 4 {
                mutable.set(x, y, z, mc_world::AIR_BLOCK_ID);
            }
        }
    }
    give_bow(&drops, &hub, "BowPig", 8);
    let pig_type = mc_world::spec_by_name("pig").unwrap().entity_type_id;
    drops.enqueue_mob_command(mc_world::MobCommand::Spawn {
        entity_type_id: pig_type,
        anchor: (pos.0, pos.1, pos.2 + 6.0),
        baby: false,
        custom_name: None,
    });
    // 等猪 spawn 包（拿 entity_id 供池内查 hp）。
    let mut pig_id: Option<i32> = None;
    let deadline = Instant::now() + Duration::from_secs(5);
    while pig_id.is_none() && Instant::now() < deadline {
        if let Ok((id, payload)) = read_frame_timeout(&mut s, Duration::from_secs(2)).await {
            if id == packets::PLAY_SPAWN_ENTITY_S2C_ID {
                if let Ok((sp, _)) = packets::SpawnMobEntity::decode_body(&payload) {
                    if sp.entity_type_id == pig_type {
                        pig_id = Some(sp.entity_id);
                    }
                }
            }
        }
    }
    let pig_id = pig_id.expect("pig must spawn in +Z lane");
    let hp_before = drops.mob_get(pig_id).expect("pig in mob pool").hp;
    begin_draw(&mut s, &drops, &hub, "BowPig", 27).await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    send_release(&mut s).await;
    // 玩家箭命中走同一结算：猪 hp 下降满弓伤害量级（4.0，浮点容差）。
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut hp_after = hp_before;
    while Instant::now() < deadline {
        if let Some(pig) = drops.mob_get(pig_id) {
            hp_after = pig.hp;
            if hp_after < hp_before - 0.5 {
                break;
            }
        } else {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        hp_after < hp_before - 0.5,
        "player arrow must damage pig via P125 settlement: {hp_before} -> {hp_after}"
    );
    assert!(
        (hp_before - hp_after - 4.0).abs() < 0.01,
        "full-draw damage gold through socket path: {}",
        hp_before - hp_after
    );
}
