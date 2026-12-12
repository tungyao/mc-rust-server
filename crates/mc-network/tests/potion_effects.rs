//! P94 端到端：可饮药水喝下生效（UpdateMobEffect + 背包消耗）、短时效果到期
//! RemoveMobEffect、管理员同路径施加（`apply_and_notify`，与 /api/effect 同入口）、
//! 视者对外 id 扇出、开关关时零变化。共享脚手架见 common.rs；
//! 开关显式 `.with_potion_effects(true)`，旧入口默认关闭保证既有包流一字不变。
mod common;

use common::*;
use mc_network::{BroadcastHub, ChunkCache, DropState, NetConfig};
use mc_protocol::packets;
use mc_protocol::write_varint;
use mc_world::potion_effects::{
    EFFECT_INSTANT_HEALTH, EFFECT_SPEED, EFFECT_STRENGTH, EFFECT_FLAGS_POTION,
};
use mc_world::{MutableWorld, WorldGen, DEFAULT_SEED};
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Duration;

async fn read_content(s: &mut tokio::net::TcpStream) {
    let _ = read_content_val(s).await;
}

async fn read_content_val(s: &mut tokio::net::TcpStream) -> packets::SetContainerContent {
    for _ in 0..60 {
        let (id, payload) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            return packets::SetContainerContent::decode_body(&payload).unwrap().0;
        }
    }
    panic!("no container content packet");
}

/// 读到第一个 UpdateMobEffect（135），跳过 Ack/Content/KeepAlive 等其它包。
async fn read_update(s: &mut tokio::net::TcpStream) -> packets::UpdateMobEffect {
    for _ in 0..120 {
        let (id, payload) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_UPDATE_MOB_EFFECT_S2C_ID {
            assert_eq!(id, 0x87);
            let (v, used) = packets::UpdateMobEffect::decode_body(&payload).unwrap();
            assert_eq!(used, payload.len(), "update effect body must be consumed exactly");
            return v;
        }
    }
    panic!("no update-mob-effect packet");
}

/// 读到第一个 RemoveMobEffect（79）。
async fn read_remove(s: &mut tokio::net::TcpStream) -> packets::RemoveMobEffect {
    for _ in 0..160 {
        let (id, payload) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_REMOVE_MOB_EFFECT_S2C_ID {
            assert_eq!(id, 0x4F);
            let (v, used) = packets::RemoveMobEffect::decode_body(&payload).unwrap();
            assert_eq!(used, payload.len());
            return v;
        }
    }
    panic!("no remove-mob-effect packet");
}

/// 读到第一份满足条件的 SetHealth（跳过无关包）。
async fn read_health(s: &mut tokio::net::TcpStream, pred: impl Fn(&packets::SetHealth) -> bool) -> packets::SetHealth {
    for _ in 0..80 {
        let (id, payload) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_SET_HEALTH_S2C_ID {
            let v = packets::SetHealth::decode_body(&payload).unwrap().0;
            if pred(&v) {
                return v;
            }
        }
    }
    panic!("no matching set-health packet");
}

/// 发 C2S Use Item（0x43）：Hand VarInt + Sequence VarInt + Yaw/Pitch Float。
async fn send_use_item(s: &mut tokio::net::TcpStream, hand: i32, seq: i32) {
    let mut body = Vec::new();
    packets::UseItem { hand, sequence: seq, yaw: 0.0, pitch: 0.0 }.encode_body(&mut body);
    mc_network::framing::write_packet(s, packets::PLAY_USE_ITEM_C2S_ID, &body)
        .await
        .unwrap();
}

fn holder_of(name: &str) -> u32 {
    let idx = mc_world::brewing::potion_index(name).expect("brewing table must contain potion");
    mc_world::brewing::potion_holder_id(idx)
}

/// 把可饮药水放进玩家主手槽 36（selected=0），直接写服务端权威背包（测试注入料）。
fn give_potion_in_hand(drops: &DropState, hub: &BroadcastHub, username: &str, holder: u32) {
    let conn = hub.find_conn_by_name(username).expect("player must be registered");
    if drops.with_inventory(conn, |_| ()).is_none() {
        drops.load_inventory(conn, username);
    }
    drops.with_inventory(conn, |inv| {
        inv.set_slot_with_potion(36, Some((mc_world::drops::ITEM_POTION, 1, Some(holder))));
    });
    let _ = conn;
}

fn held_potion(drops: &DropState, hub: &BroadcastHub, username: &str) -> Option<(i32, i32, Option<u32>)> {
    let conn = hub.find_conn_by_name(username)?;
    drops.with_inventory(conn, |inv| inv.get_with_potion(36)).flatten()
}

/// 单玩家装配：potion_effects 开关可参；返回 (hub, drops, socket)。
async fn setup_single(
    tag: &str,
    username: &str,
    potion_effects: bool,
) -> (Arc<BroadcastHub>, Arc<DropState>, tokio::net::TcpStream) {
    let dir = std::env::temp_dir().join(format!("mc-p94-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    setup_single_dir(dir, tag, username, potion_effects).await
}

async fn setup_single_dir(
    dir: std::path::PathBuf,
    tag: &str,
    username: &str,
    potion_effects: bool,
) -> (Arc<BroadcastHub>, Arc<DropState>, tokio::net::TcpStream) {
    let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
    let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
    let hub = Arc::new(BroadcastHub::new());
    let drops = Arc::new(DropState::new(dir, DEFAULT_SEED));
    let (events, _rx) = crossbeam_channel::unbounded();
    let mut config = NetConfig::new(100, tag.into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_chunk_cache(cache)
        .with_mutable_world(Arc::clone(&mutable))
        .with_drops(Arc::clone(&drops))
        .with_hub(Arc::clone(&hub))
        .with_play_events(events);
    if potion_effects {
        config = config.with_potion_effects(true);
    }
    let addr = spawn_server(config).await;
    let mut s = login_and_join(addr, username, 2).await;
    read_content(&mut s).await;
    (hub, drops, s)
}

#[tokio::test]
async fn drink_strength_sends_update_and_consumes_bottle() {
    let (hub, drops, mut s) = setup_single("drink", "Drinker", true).await;
    give_potion_in_hand(&drops, &hub, "Drinker", holder_of("minecraft:strength"));
    assert_eq!(
        held_potion(&drops, &hub, "Drinker"),
        Some((mc_world::drops::ITEM_POTION, 1, Some(34))),
        "fixture: strength holder 34 in hand before drink"
    );
    send_use_item(&mut s, 0, 11).await;
    // 本人收到 UpdateMobEffect：entity=1 / strength(4) / amp 0 / 3600 / flags 0x06。
    let u = read_update(&mut s).await;
    assert_eq!(u, packets::UpdateMobEffect {
        entity_id: 1,
        effect_id: EFFECT_STRENGTH,
        amplifier: 0,
        duration: 3600,
        flags: EFFECT_FLAGS_POTION,
    });
    assert_eq!(EFFECT_STRENGTH, 4);
    assert_eq!(u.flags, 0x06);
    // 背包权威消耗 + P114 玻璃瓶返还：原栈只剩 1 个，槽 36 直接变玻璃瓶 ×1。
    assert_eq!(
        held_potion(&drops, &hub, "Drinker"),
        Some((mc_world::drops::ITEM_GLASS_BOTTLE, 1, None)),
        "single bottle drink must return a glass bottle in the same slot"
    );
    let conn = hub.find_conn_by_name("Drinker").unwrap();
    let active = drops.active_effects(conn);
    assert_eq!(active.len(), 1);
    // 唯一 ticker 可能已推进 1+ tick（包内 duration 3600 已在上一断言钉死）；
    // 状态侧只断言仍在倒计时窗口内，不与 ticker 节拍竞速。
    assert_eq!((active[0].effect_id, active[0].amplifier), (EFFECT_STRENGTH, 0));
    assert!(
        (3500..=3600).contains(&active[0].remaining),
        "remaining {} must be within one ticker beat of 3600",
        active[0].remaining
    );
    // 3600 ticks 的效果不该在短时间内被摘除（探针 400ms 无 RemoveMobEffect）。
    assert!(s.await_or_none_timeout().await.is_none(), "long effect must not expire immediately");
}

/// 小工具：RemoveMobEffect 在 3600-tick 效果下不应出现；短超时探针（0.4s）。
trait TimeoutRemove {
    async fn await_or_none_timeout(&mut self) -> Option<packets::RemoveMobEffect>;
}
impl TimeoutRemove for tokio::net::TcpStream {
    async fn await_or_none_timeout(&mut self) -> Option<packets::RemoveMobEffect> {
        let deadline = tokio::time::Instant::now() + Duration::from_millis(400);
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() {
                return None;
            }
            match tokio::time::timeout(left, read_frame(self)).await {
                Ok(Ok((id, payload))) if id == packets::PLAY_REMOVE_MOB_EFFECT_S2C_ID => {
                    return Some(packets::RemoveMobEffect::decode_body(&payload).unwrap().0);
                }
                Ok(Ok(_)) => continue,
                _ => return None,
            }
        }
    }
}

#[tokio::test]
async fn drink_healing_restores_health_without_hud_effect() {
    let (hub, drops, mut s) = setup_single("heal", "Healer", true).await;
    let conn = hub.find_conn_by_name("Healer").unwrap();
    drops.apply_survival(conn, |st| st.health = 10.0);
    give_potion_in_hand(&drops, &hub, "Healer", holder_of("minecraft:healing"));
    send_use_item(&mut s, 0, 5).await;
    // 瞬时治疗：SetHealth 10 -> 14（Instant Health I = 4 HP，wiki Potion 页）；
    // 且不挂 UpdateMobEffect（瞬时效果无持续图标）。
    let h = read_health(&mut s, |v| (v.health - 14.0).abs() < 0.001).await;
    assert_eq!(h.health, 14.0);
    assert_eq!(h.food, 20);
    assert_eq!(
        held_potion(&drops, &hub, "Healer"),
        Some((mc_world::drops::ITEM_GLASS_BOTTLE, 1, None)),
        "healing bottle drink must return a glass bottle in the same slot"
    );
    assert!(drops.active_effects(conn).is_empty(), "instant effect must not stay active");
    assert_eq!(
        mc_world::potion_effects::mob_effect_name(EFFECT_INSTANT_HEALTH),
        Some("minecraft:instant_health")
    );
    // 探针：后续包里不应出现 instant_health 的 UpdateMobEffect（短时排空）。
    let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        if left.is_zero() {
            break;
        }
        match tokio::time::timeout(left, read_frame(&mut s)).await {
            Ok(Ok((id, payload))) => {
                assert_ne!(
                    id,
                    packets::PLAY_UPDATE_MOB_EFFECT_S2C_ID,
                    "instant heal must not send UpdateMobEffect"
                );
                let _ = payload;
            }
            _ => break,
        }
    }
}

#[tokio::test]
async fn short_effect_expires_and_sends_remove() {
    let (hub, drops, mut s) = setup_single("expire", "Shorty", true).await;
    let conn = hub.find_conn_by_name("Shorty").unwrap();
    // 管理员同路径：apply_and_notify 即 /api/effect 的施加核心（短时 40 ticks=2s）。
    let applied = mc_network::apply_and_notify(
        &hub,
        &drops,
        conn,
        EFFECT_SPEED,
        0,
        40,
        EFFECT_FLAGS_POTION,
    )
    .expect("admin apply must succeed");
    assert!(applied.changed && applied.created);
    let u = read_update(&mut s).await;
    assert_eq!((u.entity_id, u.effect_id, u.duration), (1, EFFECT_SPEED, 40));
    // 全服唯一 ticker 倒计时到期：RemoveMobEffect(entity=1, speed) 且服务端表清空。
    let r = read_remove(&mut s).await;
    assert_eq!(r, packets::RemoveMobEffect { entity_id: 1, effect_id: EFFECT_SPEED });
    // 给状态机一拍余量后断言（remove 包发出时状态已摘除，理应立即为空）。
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(drops.active_effects(conn).is_empty(), "expired effect must be removed from state");
}

#[tokio::test]
async fn switch_off_drink_is_pure_ack_no_consume_no_effect() {
    let (hub, drops, mut s) = setup_single("off", "Sober", false).await;
    give_potion_in_hand(&drops, &hub, "Sober", holder_of("minecraft:strength"));
    send_use_item(&mut s, 0, 3).await;
    // 仍回 Ack（序列号 3 的 BlockChangedAck），证明不断线、包流与旧路径一致。
    let mut acked = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(left, read_frame(&mut s)).await {
            Ok(Ok((id, payload))) => {
                if id == packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID {
                    let (seq, _) = mc_protocol::read_varint(&payload).unwrap();
                    assert_eq!(seq, 3);
                    acked = true;
                    break;
                }
                assert_ne!(
                    id,
                    packets::PLAY_UPDATE_MOB_EFFECT_S2C_ID,
                    "switch off must not send UpdateMobEffect"
                );
            }
            _ => break,
        }
    }
    assert!(acked, "use item ack must still arrive with switch off");
    // 再排空 400ms：无 UpdateMobEffect/RemoveMobEffect 到达。
    let none = s.await_or_none_timeout().await;
    assert!(none.is_none(), "switch off must not expire anything either");
    // 背包未消耗、服务端无效果。
    assert_eq!(
        held_potion(&drops, &hub, "Sober"),
        Some((mc_world::drops::ITEM_POTION, 1, Some(34))),
        "switch off must not consume the bottle"
    );
    let conn = hub.find_conn_by_name("Sober").unwrap();
    assert!(drops.active_effects(conn).is_empty());
}

#[tokio::test]
async fn viewer_receives_outward_entity_update_when_actor_drinks() {
    let dir = std::env::temp_dir().join(format!("mc-p94-pair-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
    let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
    let hub = Arc::new(BroadcastHub::new());
    let drops = Arc::new(DropState::new(dir, DEFAULT_SEED));
    let (events, _rx) = crossbeam_channel::unbounded();
    let config = NetConfig::new(100, "p94-pair".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_chunk_cache(cache)
        .with_mutable_world(Arc::clone(&mutable))
        .with_drops(Arc::clone(&drops))
        .with_hub(Arc::clone(&hub))
        .with_play_events(events)
        .with_player_visibility(true)
        .with_potion_effects(true);
    let addr = spawn_server(config).await;
    let mut a = login_and_join(addr, "ActorA", 2).await;
    let mut b = login_and_join(addr, "ViewerB", 2).await;
    read_content(&mut a).await;
    read_content(&mut b).await;
    let spawn = WorldGen::new(DEFAULT_SEED).spawn_pos();
    let (fx, fy, fz) = (spawn.0 as f64 + 0.5, spawn.1 as f64, spawn.2 as f64 + 0.5);
    send_pos_y(&mut a, fx, fy, fz).await;
    send_pos_y(&mut b, fx + 4.0, fy, fz).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    // 排空 Join 互见残包（Spawn/Position 等），避免干扰首包断言。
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
    give_potion_in_hand(&drops, &hub, "ActorA", holder_of("minecraft:strength"));
    send_use_item(&mut a, 0, 9).await;
    // A 本人：entity=1；B 视者：entity=A 的对外 id。
    let ua = read_update(&mut a).await;
    assert_eq!(ua.entity_id, 1, "actor self-view must use LoginPlay id 1");
    assert_eq!((ua.effect_id, ua.duration), (EFFECT_STRENGTH, 3600));
    let ub = read_update(&mut b).await;
    let conn_a = hub.find_conn_by_name("ActorA").unwrap();
    let outward = hub.player_state(conn_a).expect("visibility must register outward entity").entity_id;
    assert_eq!(ub.entity_id, outward, "viewer must receive the outward entity id");
    assert_eq!(ub.effect_id, EFFECT_STRENGTH);
    // 防回归：写 VarInt 工具在此文件被别的断言引用（组帧比对前哨）。
    let mut v = Vec::new();
    write_varint(0x87, &mut v);
    assert_eq!(v, vec![0x87, 0x01]);
}

/// P114：喝药栈 >1 时玻璃瓶经 add_item 入包能放下的空槽（全量同步口径）；
/// 手持槽保留剩余药水。
#[tokio::test]
async fn drink_stack_gt1_returns_bottle_to_inventory() {
    let (hub, drops, mut s) = setup_single("bottle-stack", "Stacker", true).await;
    let conn = hub.find_conn_by_name("Stacker").unwrap();
    drops.with_inventory(conn, |inv| {
        inv.set_slot_with_potion(36, Some((mc_world::drops::ITEM_POTION, 3, Some(34))));
    });
    send_use_item(&mut s, 0, 21).await;
    let u = read_update(&mut s).await;
    assert_eq!(u.effect_id, EFFECT_STRENGTH);
    // 手持槽剩 2 瓶药水；玻璃瓶应在背包某槽（add_item 首选同格合并无、新开快捷栏）。
    let found = drops.with_inventory(conn, |inv| {
        let held = inv.get_with_potion(36);
        let mut glass_slots = Vec::new();
        for i in 0..46 {
            if let Some(st) = inv.get_with_components(i) {
                if st.item_id == mc_world::drops::ITEM_GLASS_BOTTLE {
                    glass_slots.push((i, st.count));
                }
            }
        }
        (held, glass_slots)
    });
    let (held, glass_slots) = found.expect("inventory present");
    assert_eq!(held, Some((mc_world::drops::ITEM_POTION, 2, Some(34))), "stack must decrement to 2");
    assert_eq!(glass_slots.len(), 1, "exactly one glass bottle must land in inventory: {glass_slots:?}");
    assert_eq!(glass_slots[0].1, 1);
}

/// P114：背包全满时玻璃瓶改为脚下掉落（既有 Q 扔路径），不凭空消失。
#[tokio::test]
async fn drink_full_inventory_drops_glass_bottle_at_feet() {
    let (hub, drops, mut s) = setup_single("bottle-full", "FullBag", true).await;
    let conn = hub.find_conn_by_name("FullBag").unwrap();
    drops.with_inventory(conn, |inv| {
        for i in 9..=45usize {
            if i == 36 {
                inv.set_slot_with_potion(36, Some((mc_world::drops::ITEM_POTION, 2, Some(34))));
            } else {
                inv.set_slot(i, Some((mc_world::drops::ITEM_STONE, 64)));
            }
        }
    });
    send_use_item(&mut s, 0, 31).await;
    let u = read_update(&mut s).await;
    assert_eq!(u.effect_id, EFFECT_STRENGTH);
    // 权威侧：手持剩 1 瓶；玻璃瓶已生成掉落实体（脚下附近），背包内无玻璃瓶。
    assert_eq!(held_potion(&drops, &hub, "FullBag"), Some((mc_world::drops::ITEM_POTION, 1, Some(34))));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    let mut glass_entity = None;
    while tokio::time::Instant::now() < deadline {
        glass_entity = {
            let items = drops.items.lock().unwrap();
            items.ids().iter().find_map(|id| items.get(*id))
                .filter(|e| e.item_id == mc_world::drops::ITEM_GLASS_BOTTLE)
                .map(|e| (e.id, e.pos))
        };
        if glass_entity.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (gid, gpos) = glass_entity.expect("full-inventory bottle must drop at feet, not vanish");
    let _ = gid;
    // 落点在出生点附近 2 格内（Q 扔前置 0.15 + 轻初速）。
    let spawn = WorldGen::new(DEFAULT_SEED).spawn_pos();
    let d = ((gpos.0 - (spawn.0 as f64 + 0.5)).powi(2) + (gpos.2 - (spawn.2 as f64 + 0.5)).powi(2)).sqrt();
    assert!(d < 3.0, "bottle drop must land near feet, dist={d} pos={gpos:?}");
}

/// P114：喷溅药水右键投掷落地后半径内玩家按距离衰减受效，实体碎裂消失。
#[tokio::test]
async fn splash_potion_throw_lands_and_applies_to_victim_in_radius() {
    let (hub, drops, mut s) = setup_single("splash", "Thrower", true).await;
    let thrower_conn = hub.find_conn_by_name("Thrower").unwrap();
    let spawn = WorldGen::new(DEFAULT_SEED).spawn_pos();
    let (fx, fy, fz) = (spawn.0 as f64 + 0.5, spawn.1 as f64, spawn.2 as f64 + 0.5);
    send_pos_y(&mut s, fx, fy, fz).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    drops.with_inventory(thrower_conn, |inv| {
        inv.set_slot_with_potion(
            36,
            Some((mc_world::drops::ITEM_SPLASH_POTION, 1, Some(holder_of("minecraft:strength")))),
        );
    });
    send_use_item(&mut s, 0, 41).await;
    // 唯一 ticker 里程碑：投掷者就在落点数格内（轻掷），本人应收到衰减 strength。
    let u = read_update(&mut s).await;
    assert_eq!(u.entity_id, 1);
    assert_eq!(u.effect_id, EFFECT_STRENGTH);
    assert!(u.duration > 0 && u.duration < 3600, "splash must decay duration, got {}", u.duration);
    // 手持已消耗；喷溅实体已碎裂（物品池无 splash 残留）。
    assert_eq!(held_potion(&drops, &hub, "Thrower"), None, "splash bottle must be consumed on throw");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let has_splash = {
            let items = drops.items.lock().unwrap();
            items.ids().iter().any(|id| {
                items.get(*id).is_some_and(|e| e.item_id == mc_world::drops::ITEM_SPLASH_POTION)
            })
        };
        if !has_splash {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "splash entity must shatter on landing");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // 服务端状态：thrower 活跃表有衰减后 strength（ticker 可能已扣数 tick）。
    let active = drops.active_effects(thrower_conn);
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].effect_id, EFFECT_STRENGTH);
    assert!(active[0].remaining < 3600 && active[0].remaining > 2000,
        "remaining {} must be decayed for the ~1-block landing offset", active[0].remaining);
}

/// P114：效果落盘后断线重登恢复（legacy 内存兜底，同进程；redb 重启见 lib 单测）。
#[tokio::test]
async fn effect_restored_on_relogin_after_disconnect() {
    let dir = std::env::temp_dir().join(format!("mc-p114-relogin-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
    let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
    let hub = Arc::new(BroadcastHub::new());
    let drops = Arc::new(DropState::new(dir, DEFAULT_SEED));
    let (events, _rx) = crossbeam_channel::unbounded();
    let config = NetConfig::new(100, "p114-relogin".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_chunk_cache(cache)
        .with_mutable_world(Arc::clone(&mutable))
        .with_drops(Arc::clone(&drops))
        .with_hub(Arc::clone(&hub))
        .with_play_events(events)
        .with_potion_effects(true);
    let addr = spawn_server(config).await;
    let mut s = login_and_join(addr, "Relogin", 2).await;
    read_content(&mut s).await;
    give_potion_in_hand(&drops, &hub, "Relogin", holder_of("minecraft:strength"));
    send_use_item(&mut s, 0, 51).await;
    let u = read_update(&mut s).await;
    assert_eq!(u.duration, 3600);
    let conn_old = hub.find_conn_by_name("Relogin").unwrap();
    drop(s);
    // 等断线清理完成（unload 移除背包/运行时效果表）。
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        if drops.with_inventory(conn_old, |_| ()).is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(drops.with_inventory(conn_old, |_| ()).is_none(), "disconnected conn must be unloaded");
    // 重登同一用户名：Join 应补发恢复的 UpdateMobEffect（剩余略少于 3600）。
    let mut s2 = login_and_join(addr, "Relogin", 2).await;
    read_content(&mut s2).await;
    let u2 = read_update(&mut s2).await;
    assert_eq!(u2.entity_id, 1);
    assert_eq!(u2.effect_id, EFFECT_STRENGTH);
    assert!(u2.duration <= 3600 && u2.duration > 3000,
        "restored duration {} must be within ticker drift of 3600", u2.duration);
    let conn_new = hub.find_conn_by_name("Relogin").unwrap();
    assert!(!drops.active_effects(conn_new).is_empty(), "restored effect must be in runtime table");
}

/// P123：滞留药水右键投掷 → 落地成区域效果云（AddEntity type=3 + 云元数据）→
/// 云内玩家得全效 strength → 云自耗到期 RemoveEntities；投掷物实体不再残留。
#[tokio::test]
async fn lingering_throw_lands_becomes_cloud_affects_player_and_expires() {
    let (hub, drops, mut s) = setup_single("lingering", "Lingerer", true).await;
    let conn = hub.find_conn_by_name("Lingerer").unwrap();
    let spawn = WorldGen::new(DEFAULT_SEED).spawn_pos();
    let (fx, fy, fz) = (spawn.0 as f64 + 0.5, spawn.1 as f64, spawn.2 as f64 + 0.5);
    send_pos_y(&mut s, fx, fy, fz).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    drops.with_inventory(conn, |inv| {
        inv.set_slot_with_potion(
            36,
            Some((mc_world::drops::ITEM_LINGERING_POTION, 1, Some(holder_of("minecraft:strength")))),
        );
    });
    send_use_item(&mut s, 0, 61).await;
    // 阶段一：扫到云 AddEntity(type=3) 与 strength 更新；知云位后把玩家送进云心。
    let mut cloud_id: Option<i32> = None;
    let mut cloud_update: Option<packets::UpdateMobEffect> = None;
    let mut saw_cloud_data = false;
    let mut teleported = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while cloud_id.is_none() || cloud_update.is_none() || !saw_cloud_data {
        match tokio::time::timeout(Duration::from_secs(2), read_frame(&mut s)).await {
            Ok(Ok((id, payload))) => match id {
                packets::PLAY_SPAWN_ENTITY_S2C_ID => {
                    if let Ok((v, _)) = packets::SpawnMobEntity::decode_body(&payload) {
                        if v.entity_type_id == 3 {
                            cloud_id = Some(v.entity_id);
                        }
                    }
                }
                packets::PLAY_SET_ENTITY_DATA_S2C_ID => {
                    if let (Some(cid), Ok((v, _))) = (
                        cloud_id,
                        packets::AreaEffectCloudEntityData::decode_body(&payload),
                    ) {
                        if v.entity_id == cid && v.radius > 0.0 && v.radius <= 3.01 {
                            saw_cloud_data = true;
                        }
                    }
                }
                packets::PLAY_UPDATE_MOB_EFFECT_S2C_ID => {
                    if let Ok((v, _)) = packets::UpdateMobEffect::decode_body(&payload) {
                        if v.entity_id == 1 && v.effect_id == EFFECT_STRENGTH {
                            cloud_update = Some(v);
                        }
                    }
                }
                _ => {}
            },
            Ok(Err(e)) => panic!("socket read failed while waiting for cloud: {e}"),
            Err(_) => {}
        }
        if let Some(cid) = cloud_id {
            assert!(
                drops.lingering_get(cid).is_some(),
                "AddEntity(type=3) must correspond to a pooled lingering cloud"
            );
            if !teleported {
                let snap = drops.lingering_get(cid).expect("cloud snapshot");
                send_pos_y(&mut s, snap.pos.0, snap.pos.1, snap.pos.2).await;
                teleported = true;
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "cloud spawn/data/effect must arrive (cloud={cloud_id:?} upd={cloud_update:?} data={saw_cloud_data})"
        );
    }
    let cloud_id = cloud_id.unwrap();
    let u = cloud_update.unwrap();
    assert_eq!(u.entity_id, 1);
    assert_eq!(u.effect_id, EFFECT_STRENGTH);
    assert_eq!(u.duration, 3600, "cloud inside must apply full holder duration (no splash decay)");
    assert_eq!(held_potion(&drops, &hub, "Lingerer"), None, "lingering bottle must be consumed on throw");
    // 物品池不再残留滞留投掷物实体（已转云）；服务端活跃表有 strength。
    assert!(
        !{
            let items = drops.items.lock().unwrap();
            items.ids().iter().any(|id| {
                items.get(*id).is_some_and(|e| e.item_id == mc_world::drops::ITEM_LINGERING_POTION)
            })
        },
        "thrown lingering item entity must be converted, not left as a pickup drop"
    );
    assert!(drops.active_effects(conn).iter().any(|e| e.effect_id == EFFECT_STRENGTH));
    // 阶段二：玩家留在云内（每 20 ticks 再应用一次并 -0.5 半径自耗），
    // 约数秒内云到期：连接收到 RemoveEntities(cloud_id)，池清空。
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let mut saw_remove = false;
    while !saw_remove {
        match tokio::time::timeout(Duration::from_secs(2), read_frame(&mut s)).await {
            Ok(Ok((id, payload))) if id == packets::PLAY_REMOVE_ENTITIES_S2C_ID => {
                if let Ok((v, _)) = packets::RemoveEntities::decode_body(&payload) {
                    if v.ids.contains(&cloud_id) {
                        saw_remove = true;
                    }
                }
            }
            Ok(Ok(_)) => {}
            Ok(Err(e)) => panic!("socket read failed while waiting for cloud expiry: {e}"),
            Err(_) => {}
        }
        assert!(tokio::time::Instant::now() < deadline, "cloud must expire and send RemoveEntities");
    }
    assert!(drops.lingering_snapshots().is_empty(), "expired cloud must leave the pool");
}

/// P123：药水开关关时滞留瓶右键零变化（不投掷、不消耗、云不生成），
/// 与喷溅/饮用开关关口径一致（旧包流不变）。
#[tokio::test]
async fn lingering_switch_off_no_throw_no_cloud() {
    let (hub, drops, mut s) = setup_single("lingering-off", "SoberLinger", false).await;
    let conn = hub.find_conn_by_name("SoberLinger").unwrap();
    drops.with_inventory(conn, |inv| {
        inv.set_slot_with_potion(
            36,
            Some((mc_world::drops::ITEM_LINGERING_POTION, 1, Some(holder_of("minecraft:strength")))),
        );
    });
    send_use_item(&mut s, 0, 71).await;
    // Ack 应达（序列号 71）；其后短窗内无云生成、物品不消耗。
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    let mut acked = false;
    while tokio::time::Instant::now() < deadline && !acked {
        match tokio::time::timeout(Duration::from_millis(500), read_frame(&mut s)).await {
            Ok(Ok((id, payload))) if id == packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID => {
                let (seq, _) = mc_protocol::read_varint(&payload).unwrap();
                acked = seq == 71;
            }
            Ok(Ok(_)) => {}
            Ok(Err(e)) => panic!("socket read failed in switch-off probe: {e}"),
            Err(_) => {}
        }
    }
    assert!(acked, "use-item ack must still arrive with switch off");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(drops.lingering_snapshots().is_empty(), "switch off must not spawn clouds");
    assert_eq!(
        held_potion(&drops, &hub, "SoberLinger"),
        Some((mc_world::drops::ITEM_LINGERING_POTION, 1, Some(34))),
        "switch off must not consume the lingering bottle"
    );
    assert!(drops.active_effects(conn).is_empty());
}
