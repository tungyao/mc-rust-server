//! P125 socket e2e：骷髅隔 8 格有 LOS 开火 → 玩家收到箭的 AddEntity(0x01，
//! type=arrow) + 位置同步(0x23) + arrow 型 DamageEvent + RemoveEntities 回收；
//! 开关结构与 `hostile_combat_e2e` 同构（显式 `.with_mobs(true).with_hostile_combat(true)`）。
mod common;

use common::*;
use mc_network::{BroadcastHub, ChunkCache, DropState, NetConfig};
use mc_protocol::packets;
use mc_world::{MutableWorld, DEFAULT_SEED};
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn skeleton_shoots_arrow_player_sees_spawn_move_hit_and_remove() {
    let dir = std::env::temp_dir().join(format!("mc-p125-arrow-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
    let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
    let hub = Arc::new(BroadcastHub::new());
    let drops = Arc::new(DropState::new(dir, DEFAULT_SEED));
    let (events, _rx) = crossbeam_channel::unbounded();
    std::mem::forget(_rx);
    let config = NetConfig::new(100, "p125-arrow".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_chunk_cache(cache)
        .with_mutable_world(Arc::clone(&mutable))
        .with_drops(Arc::clone(&drops))
        .with_hub(Arc::clone(&hub))
        .with_play_events(events)
        .with_mobs(true)
        .with_hostile_combat(true);
    let addr = spawn_server(config).await;

    let mut a = login_and_join(addr, "ArcherTarget", 2).await;
    // Join 尾随包（container content 等）读到即可；之后清出一片平地保证 LOS/落点。
    for _ in 0..60 {
        let (id, _) = read_frame_timeout(&mut a, Duration::from_secs(5))
            .await
            .unwrap();
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            break;
        }
    }
    let conn = hub
        .snapshot()
        .into_iter()
        .find(|e| e.username == "ArcherTarget")
        .map(|e| e.conn_id)
        .expect("player registered on hub");
    let pos = hub.conn_pos(conn).unwrap().0;
    let (px, py, pz) = (
        pos.0.floor() as i32,
        pos.1.floor() as i32,
        pos.2.floor() as i32,
    );
    for x in px - 12..=px + 12 {
        for z in pz - 6..=pz + 6 {
            mutable.set(x, py - 1, z, mc_world::STONE_BLOCK_ID);
            for y in py..=py + 4 {
                mutable.set(x, y, z, mc_world::AIR_BLOCK_ID);
            }
        }
    }

    let skeleton_type = mc_world::spec_by_name("skeleton").unwrap().entity_type_id;
    let arrow_type = mc_world::arrow_entity_type_id();
    assert_eq!(arrow_type, 6, "arrow type id from registry tables");
    drops.enqueue_mob_command(mc_world::MobCommand::Spawn {
        entity_type_id: skeleton_type,
        anchor: (pos.0 - 8.0, pos.1, pos.2),
        baby: false,
        custom_name: None,
    });

    let mut skeleton_id: Option<i32> = None;
    let mut arrow_id: Option<i32> = None;
    let mut saw_arrow_move = false;
    let mut saw_arrow_damage = false;
    let mut saw_arrow_remove = false;
    for _ in 0..1500 {
        let Ok((id, payload)) = read_frame_timeout(&mut a, Duration::from_secs(4)).await else {
            break;
        };
        match id {
            x if x == packets::PLAY_SPAWN_ENTITY_S2C_ID => {
                if let Ok((sp, _)) = packets::SpawnMobEntity::decode_body(&payload) {
                    if sp.entity_type_id == skeleton_type && skeleton_id.is_none() {
                        skeleton_id = Some(sp.entity_id);
                    } else if sp.entity_type_id == arrow_type && arrow_id.is_none() {
                        arrow_id = Some(sp.entity_id);
                    }
                }
            }
            x if x == packets::PLAY_ENTITY_POSITION_SYNC_S2C_ID => {
                if let (Some(aid), Ok((tp, _))) =
                    (arrow_id, packets::TeleportEntitySync::decode_body(&payload))
                {
                    if tp.entity_id == aid {
                        saw_arrow_move = true;
                    }
                }
            }
            x if x == packets::PLAY_DAMAGE_EVENT_S2C_ID => {
                if let Ok((d, _)) = packets::DamageEvent::decode_body(&payload) {
                    if d.entity_id == 1
                        && d.source_type_id == packets::DAMAGE_TYPE_ARROW
                        && Some(d.source_cause_id) == skeleton_id.map(|s| s + 1)
                    {
                        saw_arrow_damage = true;
                    }
                }
            }
            x if x == packets::PLAY_REMOVE_ENTITIES_S2C_ID => {
                if let (Some(aid), Ok((rm, _))) =
                    (arrow_id, packets::RemoveEntities::decode_body(&payload))
                {
                    if rm.ids.contains(&aid) {
                        saw_arrow_remove = true;
                    }
                }
            }
            _ => {}
        }
        if arrow_id.is_some() && saw_arrow_move && saw_arrow_damage && saw_arrow_remove {
            break;
        }
    }
    assert!(skeleton_id.is_some(), "skeleton AddEntity must be sent");
    assert!(arrow_id.is_some(), "arrow AddEntity (type=6) must be sent");
    assert!(saw_arrow_move, "arrow position sync 0x23 must be sent");
    assert!(
        saw_arrow_damage,
        "arrow DamageEvent (source_type=arrow, cause=skeleton) must reach player"
    );
    assert!(
        saw_arrow_remove,
        "hit arrow must be removed via RemoveEntities"
    );
    let hp = drops.survival_state(conn).unwrap().health;
    assert!(
        hp < 20.0 && hp > 0.0,
        "server-authoritative hp dropped by arrow: {hp}"
    );
}
