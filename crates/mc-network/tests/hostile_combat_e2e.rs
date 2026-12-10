//! P109 socket e2e：敌对生物仇恨靠近 → 玩家收到 DamageEvent/HurtAnimation 且 health
//! 下降 → 玩家持剑反击击杀 → RemoveEntities + 掉落物实体。开关显式
//! `.with_mobs(true).with_hostile_combat(true)`（库默认全关=旧包流），脚手架见 common.rs。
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
    std::mem::forget(_rx);
    NetConfig::new(100, tag.into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_chunk_cache(cache)
        .with_mutable_world(mutable)
        .with_drops(drops)
        .with_hub(hub)
        .with_play_events(events)
        .with_mobs(true)
        .with_hostile_combat(true)
}

async fn setup(tag: &str) -> (Arc<DropState>, Arc<BroadcastHub>, std::net::SocketAddr) {
    let dir = std::env::temp_dir().join(format!("mc-p109-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
    let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
    let hub = Arc::new(BroadcastHub::new());
    let drops = Arc::new(DropState::new(dir, DEFAULT_SEED));
    let config = server_config(tag, mutable, cache, hub.clone(), drops.clone());
    let addr = spawn_server(config).await;
    (drops, hub, addr)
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

fn enqueue_zombie(drops: &DropState, near: (f64, f64, f64)) {
    let zombie = mc_world::spec_by_name("zombie").unwrap().entity_type_id;
    drops.enqueue_mob_command(mc_world::MobCommand::Spawn {
        entity_type_id: zombie,
        anchor: (near.0 + 2.0, near.1, near.2),
        baby: false,
        custom_name: None,
    });
}

#[tokio::test]
async fn zombie_aggro_hurts_player_then_player_kills_it_and_gets_drops() {
    let (drops, hub, addr) = setup("combat").await;
    let mut a = login_and_join(addr, "Fighter", 2).await;
    read_content(&mut a).await;

    let conn = hub
        .snapshot()
        .into_iter()
        .find(|e| e.username == "Fighter")
        .map(|e| e.conn_id)
        .expect("player registered on hub");
    let pos = hub.conn_pos(conn).unwrap().0;
    // 手持钻石剑（档位 5 → 8 点伤害，3 次可杀 20 血僵尸）。
    let diamond = mc_registry::item_id("minecraft:diamond_sword").unwrap() as i32;
    drops.with_inventory(conn, |inv| {
        inv.set_slot(36, Some((diamond, 1)));
    });

    enqueue_zombie(&drops, pos);
    let zombie_type = mc_world::spec_by_name("zombie").unwrap().entity_type_id;
    let zombie_id = {
        let mut found = None;
        for _ in 0..400 {
            let (id, payload) = read_frame_timeout(&mut a, Duration::from_secs(4))
                .await
                .unwrap_or_else(|e| panic!("waiting for zombie spawn: {e}"));
            if id == packets::PLAY_SPAWN_ENTITY_S2C_ID {
                if let Ok((sp, _)) = packets::SpawnMobEntity::decode_body(&payload) {
                    if sp.entity_type_id == zombie_type {
                        found = Some(sp.entity_id);
                        break;
                    }
                }
            }
        }
        found.expect("zombie AddEntity must be sent")
    };
    assert!(zombie_id >= 1000, "mob id from shared allocator");

    // 仇恨追击（0.06 格/tick，2 格约 1.7s）→ 接触后玩家收到真实反馈包 + 扣血。
    let mut saw_hurt = false;
    let mut saw_damage = false;
    let mut saw_health_drop = false;
    for _ in 0..600 {
        let (id, payload) = read_frame_timeout(&mut a, Duration::from_secs(4))
            .await
            .unwrap_or_else(|e| panic!("waiting for hostile hurt feedback: {e}"));
        match id {
            x if x == packets::PLAY_HURT_ANIMATION_S2C_ID => {
                let (h, _) = packets::HurtAnimation::decode_body(&payload).unwrap();
                if h.entity_id == 1 {
                    saw_hurt = true;
                }
            }
            x if x == packets::PLAY_DAMAGE_EVENT_S2C_ID => {
                let (d, _) = packets::DamageEvent::decode_body(&payload).unwrap();
                if d.entity_id == 1 && d.source_type_id == packets::DAMAGE_TYPE_MOB_ATTACK {
                    saw_damage = true;
                    assert_eq!(d.source_cause_id, zombie_id + 1, "cause = mob id + 1");
                    assert!(d.source_position.is_some(), "source pos = mob feet");
                }
            }
            x if x == packets::PLAY_SET_HEALTH_S2C_ID => {
                let (h, _) = packets::SetHealth::decode_body(&payload).unwrap();
                if h.health < 20.0 {
                    saw_health_drop = true;
                }
            }
            _ => {}
        }
        if saw_hurt && saw_damage && saw_health_drop {
            break;
        }
    }
    assert!(saw_hurt, "HurtAnimation 0x2B must reach the hurt player");
    assert!(saw_damage, "DamageEvent 0x19 must reach the hurt player");
    assert!(saw_health_drop, "SetHealth 0x6A must show reduced health");
    let hurt_hp = drops.survival_state(conn).unwrap().health;
    assert!(
        hurt_hp < 20.0 && hurt_hp > 0.0,
        "server-authoritative hp dropped: {hurt_hp}"
    );

    // 反击：3 次钻石剑（8 点）→ 僵尸死亡。玩家近战冷却 0.5s，逐次等待。
    for _ in 0..3 {
        let mut body = Vec::new();
        packets::encode_attack_c2s(zombie_id, &mut body);
        mc_network::framing::write_packet(&mut a, packets::PLAY_ATTACK_C2S_ID, &body)
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(600)).await;
    }
    let mut saw_remove = false;
    let mut saw_drop = false;
    for _ in 0..400 {
        let (id, payload) = read_frame_timeout(&mut a, Duration::from_secs(3))
            .await
            .unwrap_or_else(|e| panic!("waiting for zombie death/drop: {e}"));
        match id {
            x if x == packets::PLAY_REMOVE_ENTITIES_S2C_ID => {
                if let Ok((rm, _)) = packets::RemoveEntities::decode_body(&payload) {
                    if rm.ids.contains(&zombie_id) {
                        saw_remove = true;
                    }
                }
            }
            x if x == packets::PLAY_SPAWN_ENTITY_S2C_ID => {
                if let Ok((sp, _)) = packets::SpawnMobEntity::decode_body(&payload) {
                    if sp.entity_type_id == mc_registry::entity_id("minecraft:item").unwrap() as i32
                    {
                        saw_drop = true;
                    }
                }
            }
            _ => {}
        }
        if saw_remove && saw_drop {
            break;
        }
    }
    assert!(saw_remove, "dead zombie must be removed");
    assert!(saw_drop, "dead zombie must drop rotten_flesh item entity");
    assert!(
        drops.mob_get(zombie_id).is_none(),
        "pool removed the dead zombie"
    );
    // 掉落落在玩家脚边，可能已被拾取；两种落点都算闭环成立。
    let flesh = mc_registry::item_id("minecraft:rotten_flesh").unwrap() as i32;
    let pool_ids = drops.items.lock().unwrap().ids();
    let in_pool = pool_ids.iter().any(|id| {
        drops
            .items
            .lock()
            .unwrap()
            .get(*id)
            .is_some_and(|e| e.item_id == flesh)
    });
    let in_inventory = drops
        .with_inventory(conn, |inv| {
            (0..mc_world::inventory::SLOT_COUNT).any(|i| inv.get(i) == Some((flesh, 2)))
        })
        .unwrap_or(false);
    assert!(
        in_pool || in_inventory,
        "rotten flesh must land in pool or inventory"
    );

    let _ = WorldGen::new(DEFAULT_SEED).spawn_pos(); // 显式保留 seed 来源便于复现
}
