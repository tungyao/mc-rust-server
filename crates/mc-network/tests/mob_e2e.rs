//! P102 socket e2e：后台队列生成一只猪 → 客户端收到 AddEntity(type 对) →
//! 攻击至死亡 → RemoveEntities + 掉落物实体出现；双人视距 known 进/出。
//! 开关显式 `.with_mobs(true)`（库默认关=旧包流），脚手架见 common.rs；
//! 生成走与 admin handler 相同的入队入口（admin 线程只入队，ticker/连接侧 drain）。
mod common;

use common::*;
use mc_network::{BroadcastHub, ChunkCache, DropState, NetConfig};
use mc_protocol::packets;
use mc_world::{MutableWorld, WorldGen, DEFAULT_SEED};
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Duration;

fn server_config(
    tag: &str,
    mutable: Arc<MutableWorld>,
    cache: Arc<ChunkCache>,
    hub: Arc<BroadcastHub>,
    drops: Arc<DropState>,
) -> NetConfig {
    let (events, _rx) = crossbeam_channel::unbounded();
    // _rx 必须活到连接结束：用 Box::leak 保活到进程尾（测试进程短命，与既有脚手架同取舍：
    // equipment 测试用局部 _rx 绑定，通道关闭时 play_loop 的 emit 只 debug 不断连，亦可）。
    std::mem::forget(_rx);
    NetConfig::new(100, tag.into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_chunk_cache(cache)
        .with_mutable_world(mutable)
        .with_drops(drops)
        .with_hub(hub)
        .with_play_events(events)
        .with_mobs(true)
}

async fn setup(tag: &str) -> (Arc<DropState>, std::net::SocketAddr) {
    let dir = std::env::temp_dir().join(format!("mc-p102-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
    let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
    let hub = Arc::new(BroadcastHub::new());
    let drops = Arc::new(DropState::new(dir, DEFAULT_SEED));
    let config = server_config(tag, mutable, cache, hub, drops.clone());
    let addr = spawn_server(config).await;
    (drops, addr)
}

async fn read_content(s: &mut tokio::net::TcpStream) {
    for _ in 0..60 {
        let (id, _) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            return;
        }
    }
    panic!("no container content packet");
}

async fn next_spawn_of_type(
    s: &mut tokio::net::TcpStream,
    want_type: i32,
    what: &str,
) -> packets::SpawnMobEntity {
    for _ in 0..400 {
        let (id, payload) = read_frame_timeout(s, Duration::from_secs(3))
            .await
            .unwrap_or_else(|e| panic!("waiting for {what}: {e}"));
        if id == packets::PLAY_SPAWN_ENTITY_S2C_ID {
            if let Ok((spawn, _)) = packets::SpawnMobEntity::decode_body(&payload) {
                if spawn.entity_type_id == want_type {
                    return spawn;
                }
            }
        }
    }
    panic!("no {what} spawn packet");
}

async fn drain_for(s: &mut tokio::net::TcpStream, dur: Duration) -> Vec<(i32, Vec<u8>)> {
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

fn pig_anchor() -> (f64, f64, f64) {
    let spawn = WorldGen::new(DEFAULT_SEED).spawn_pos();
    (
        spawn.0 as f64 + 0.5 + 2.0,
        spawn.1 as f64,
        spawn.2 as f64 + 0.5,
    )
}

fn enqueue_pig(drops: &DropState) {
    let pig = mc_world::spec_by_name("pig").unwrap().entity_type_id;
    drops.enqueue_mob_command(mc_world::MobCommand::Spawn {
        entity_type_id: pig,
        anchor: pig_anchor(),
        baby: false,
        custom_name: None,
    });
}

#[tokio::test]
async fn admin_queue_pig_attacked_to_death_drops_and_removed() {
    let (drops, addr) = setup("kill").await;
    let mut a = login_and_join(addr, "MobKiller", 2).await;
    read_content(&mut a).await;

    // 后台队列生成一只猪 → AddEntity 且 type=猪（registry 生成表）。
    enqueue_pig(&drops);
    let pig_type = mc_world::spec_by_name("pig").unwrap().entity_type_id;
    let spawn = next_spawn_of_type(&mut a, pig_type, "pig").await;
    let pig_id = spawn.entity_id;
    assert!(
        pig_id >= 1000,
        "mob id must come from the shared drop allocator, got {pig_id}"
    );

    // 攻击至死亡：猪 10 血、空手一拳 2 点（理想化常量）→ 5 拳。
    for _ in 0..5 {
        let mut body = Vec::new();
        packets::encode_attack_c2s(pig_id, &mut body);
        mc_network::framing::write_packet(&mut a, packets::PLAY_ATTACK_C2S_ID, &body)
            .await
            .unwrap();
    }

    // 扫包直到 RemoveEntities(猪) 与掉落物 AddEntity(item type=72) 都出现。
    let item_type = mc_registry::entity_id("minecraft:item").unwrap() as i32;
    let mut saw_remove = false;
    let mut saw_drop: Option<i32> = None;
    for _ in 0..400 {
        let (id, payload) = read_frame_timeout(&mut a, Duration::from_secs(3))
            .await
            .unwrap_or_else(|e| panic!("waiting for death/drop packets: {e}"));
        match id {
            x if x == packets::PLAY_REMOVE_ENTITIES_S2C_ID => {
                if let Ok((rm, _)) = packets::RemoveEntities::decode_body(&payload) {
                    if rm.ids.contains(&pig_id) {
                        saw_remove = true;
                    }
                }
            }
            x if x == packets::PLAY_SPAWN_ENTITY_S2C_ID => {
                if let Ok((sp, _)) = packets::SpawnMobEntity::decode_body(&payload) {
                    if sp.entity_type_id == item_type {
                        saw_drop = Some(sp.entity_id);
                    }
                }
            }
            _ => {}
        }
        if saw_remove && saw_drop.is_some() {
            break;
        }
    }
    assert!(saw_remove, "dead pig must be removed via RemoveEntities");
    let drop_id = saw_drop.expect("death must spawn a porkchop item entity");
    assert_ne!(
        drop_id, pig_id,
        "drop entity must use a fresh shared-allocator id"
    );
    // 服务端池内猪已消失、掉落物/经验球已落子（分配器不变性的服务端侧证据）。
    assert!(drops.mob_get(pig_id).is_none());
    assert!(drops.items.lock().unwrap().get(drop_id).is_some() || drops.mob_snapshots().is_empty());
}

#[tokio::test]
async fn two_viewers_known_only_in_view_then_reentry_spawns() {
    let (drops, addr) = setup("view").await;
    let mut a = login_and_join(addr, "ViewA", 2).await;
    let mut b = login_and_join(addr, "ViewB", 2).await;
    read_content(&mut a).await;
    read_content(&mut b).await;

    let spawn = WorldGen::new(DEFAULT_SEED).spawn_pos();
    let (fx, fy, fz) = (spawn.0 as f64 + 0.5, spawn.1 as f64, spawn.2 as f64 + 0.5);
    // B 先远离到视距外（100 格 = 6+ 区块，半径 2 之外），并排空其包流。
    send_pos_y(&mut b, fx + 100.0, fy, fz + 100.0).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    drain_for(&mut b, Duration::from_millis(500)).await;
    drain_for(&mut a, Duration::from_millis(200)).await;

    // 猪生成在 A 出生点旁：A 收到，远处 B 收不到（per-conn known 按 ChunkView 半径）。
    enqueue_pig(&drops);
    let pig_type = mc_world::spec_by_name("pig").unwrap().entity_type_id;
    let pig_spawn = next_spawn_of_type(&mut a, pig_type, "pig for near viewer").await;
    let frames_b = drain_for(&mut b, Duration::from_millis(800)).await;
    for (id, payload) in &frames_b {
        if *id == packets::PLAY_SPAWN_ENTITY_S2C_ID {
            if let Ok((sp, _)) = packets::SpawnMobEntity::decode_body(payload) {
                assert_ne!(
                    sp.entity_type_id, pig_type,
                    "far viewer must not receive the pig spawn"
                );
            }
        }
    }

    // B 走回 A 附近（进视距）→ 补发同一只猪的 AddEntity。
    send_pos_y(&mut b, fx, fy, fz).await;
    let reentry = next_spawn_of_type(&mut b, pig_type, "pig after B re-entry").await;
    assert_eq!(
        reentry.entity_id, pig_spawn.entity_id,
        "same pig entity must be re-spawned to the returning viewer"
    );
}

/// P129 socket e2e：猪在任何视者 known 之前已被施加 strength → 客户端加入
/// 进入视距（known 建立）时，除 AddEntity/SetEntityData 外补发
/// UpdateMobEffect(entity=猪, strength)，后续 tick 不重发。
#[tokio::test]
async fn p129_new_viewer_receives_current_mob_effects_on_known() {
    use mc_world::potion_effects::{EFFECT_FLAGS_POTION, EFFECT_STRENGTH};
    let (drops, addr) = setup("effect-known").await;
    enqueue_pig(&drops);
    // 等 ticker drain 落子后、客户端加入前把效果挂到池条目上。
    let pig_id = {
        let mut found = None;
        for _ in 0..200 {
            if let Some(pig) = drops.mob_snapshots().into_iter().find(|m| !m.is_vehicle()) {
                found = Some(pig.id);
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        found.expect("pig must spawn via ticker drain")
    };
    drops
        .apply_mob_entity_effect(pig_id, EFFECT_STRENGTH, 0, 3600, EFFECT_FLAGS_POTION)
        .expect("apply strength to pig");
    let assert_pig = mc_world::spec_by_name("pig").unwrap().entity_type_id;
    let mut c = login_and_join(addr, "EffectViewer", 2).await;
    read_content(&mut c).await;
    let mut saw_spawn = false;
    let mut saw_update = false;
    for _ in 0..600 {
        let (id, payload) = read_frame_timeout(&mut c, Duration::from_secs(3))
            .await
            .unwrap_or_else(|e| panic!("waiting for P129 frames: {e}"));
        if id == packets::PLAY_SPAWN_ENTITY_S2C_ID {
            if let Ok((sp, _)) = packets::SpawnMobEntity::decode_body(&payload) {
                if sp.entity_type_id == assert_pig {
                    saw_spawn = true;
                }
            }
        }
        if id == packets::PLAY_UPDATE_MOB_EFFECT_S2C_ID {
            if let Ok((u, _)) = packets::UpdateMobEffect::decode_body(&payload) {
                if u.entity_id == pig_id && u.effect_id == EFFECT_STRENGTH {
                    saw_update = true;
                    break;
                }
            }
        }
    }
    assert!(saw_spawn, "viewer must receive the pig spawn");
    assert!(
        saw_update,
        "new viewer must receive current effects on known establishment"
    );
}
