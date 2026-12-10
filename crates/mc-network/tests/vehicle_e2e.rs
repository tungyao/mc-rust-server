//! P107 socket e2e：后台入队生成船 → 收到 AddEntity(type=oak_boat) →
//! 右键骑乘 → SetPassengers([player=1]) → 玩家移动 → MoveVehicle(0x3A) →
//! 潜行右键下船 → SetPassengers([])；断线清乘客另测。
//! 开关显式 `.with_mobs(true).with_vehicles(true)`（库默认关=旧包流）；
//! 脚手架见 common.rs，入队入口与 admin handler 相同（admin 不直写 socket）。
mod common;

use common::*;
use mc_network::{BroadcastHub, ChunkCache, DropState, NetConfig};
use mc_protocol::packets;
use mc_world::{MobCommand, MutableWorld, WorldGen, DEFAULT_SEED};
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Duration;

fn server_config(
    tag: &str,
    mutable: Arc<MutableWorld>,
    cache: Arc<ChunkCache>,
    hub: Arc<BroadcastHub>,
    drops: Arc<DropState>,
    visibility: bool,
) -> NetConfig {
    let (events, _rx) = crossbeam_channel::unbounded();
    std::mem::forget(_rx);
    NetConfig::new(100, tag.into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_player_visibility(visibility)
        .with_chunk_cache(cache)
        .with_mutable_world(mutable)
        .with_drops(drops)
        .with_hub(hub)
        .with_play_events(events)
        .with_mobs(true)
        .with_vehicles(true)
}

async fn setup(
    tag: &str,
    visibility: bool,
) -> (Arc<DropState>, Arc<BroadcastHub>, std::net::SocketAddr) {
    let dir = std::env::temp_dir().join(format!("mc-p107-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
    let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
    let hub = Arc::new(BroadcastHub::new());
    let drops = Arc::new(DropState::new(dir, DEFAULT_SEED));
    let config = server_config(tag, mutable, cache, Arc::clone(&hub), drops.clone(), visibility);
    let addr = spawn_server(config).await;
    (drops, hub, addr)
}

async fn drain_to_content(s: &mut tokio::net::TcpStream) {
    for _ in 0..60 {
        let (id, _) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            return;
        }
    }
    panic!("no container content packet");
}

fn boat_type() -> i32 {
    mc_world::spec_by_name("boat").unwrap().entity_type_id
}

fn vehicle_anchor() -> (f64, f64, f64) {
    let spawn = WorldGen::new(DEFAULT_SEED).spawn_pos();
    (
        spawn.0 as f64 + 0.5 + 2.0,
        spawn.1 as f64,
        spawn.2 as f64 + 0.5,
    )
}

fn enqueue_boat(drops: &DropState) {
    drops.enqueue_mob_command(MobCommand::Spawn {
        entity_type_id: boat_type(),
        anchor: vehicle_anchor(),
        baby: false,
        custom_name: None,
    });
}

async fn next_boat_spawn(s: &mut tokio::net::TcpStream) -> packets::SpawnMobEntity {
    let want = boat_type();
    for _ in 0..400 {
        let (id, payload) = read_frame_timeout(s, Duration::from_secs(3))
            .await
            .unwrap_or_else(|e| panic!("waiting for boat spawn: {e}"));
        if id == packets::PLAY_SPAWN_ENTITY_S2C_ID {
            if let Ok((spawn, _)) = packets::SpawnMobEntity::decode_body(&payload) {
                if spawn.entity_type_id == want {
                    return spawn;
                }
            }
        }
    }
    panic!("no boat (type={want}) spawn packet");
}

async fn send_interact(s: &mut tokio::net::TcpStream, entity_id: i32, sneaking: bool) {
    let mut body = Vec::new();
    packets::encode_interact_c2s(
        &packets::MobInteract {
            entity_id,
            hand: 0,
            target: packets::LpVec3::zero(),
            sneaking,
        },
        &mut body,
    );
    mc_network::framing::write_packet(s, packets::PLAY_INTERACT_C2S_ID, &body)
        .await
        .unwrap();
}

async fn next_passengers(
    s: &mut tokio::net::TcpStream,
    vehicle_id: i32,
    want: &[i32],
    what: &str,
) {
    for _ in 0..400 {
        let (id, payload) = read_frame_timeout(s, Duration::from_secs(3))
            .await
            .unwrap_or_else(|e| panic!("waiting for {what}: {e}"));
        if id == packets::PLAY_SET_PASSENGERS_S2C_ID {
            if let Ok((v, _)) = packets::SetPassengers::decode_body(&payload) {
                if v.entity_id == vehicle_id && v.passengers.as_slice() == want {
                    return;
                }
            }
        }
    }
    panic!("no {what} (vehicle={vehicle_id}, want={want:?})");
}

#[tokio::test]
async fn spawn_boat_mount_move_then_dismount() {
    let (drops, _hub, addr) = setup("ride", false).await;
    let mut a = login_and_join(addr, "Rider", 2).await;
    drain_to_content(&mut a).await;

    // 后台入队生成船 → AddEntity 且 type=registry oak_boat。
    enqueue_boat(&drops);
    let spawn = next_boat_spawn(&mut a).await;
    assert_eq!(spawn.entity_type_id, boat_type());
    let boat_id = spawn.entity_id;
    assert!(boat_id >= 1000, "vehicle id must come from shared allocator");

    // 右键骑乘 → SetPassengers(boat, [本地玩家 id=1]) + 服务端登记。
    send_interact(&mut a, boat_id, false).await;
    next_passengers(&mut a, boat_id, &[1], "mount SetPassengers").await;
    let rider = drops.vehicle_rider(boat_id).expect("rider registered on mount");
    assert!(rider > 0);

    // 玩家移动 → 服务端按玩家坐标更新船位 → MoveVehicle(0x3A) 发给骑乘者。
    let (nx, ny, nz) = (vehicle_anchor().0 + 3.0, vehicle_anchor().1, vehicle_anchor().2);
    send_pos_y(&mut a, nx, ny, nz).await;
    let mut saw_move = false;
    for _ in 0..400 {
        let (id, payload) = read_frame_timeout(&mut a, Duration::from_secs(3))
            .await
            .unwrap_or_else(|e| panic!("waiting for MoveVehicle: {e}"));
        if id == packets::PLAY_MOVE_VEHICLE_S2C_ID {
            let (v, used) = packets::MoveVehicle::decode_body(&payload).unwrap();
            assert_eq!(used, payload.len());
            assert_eq!((v.x, v.y, v.z), (nx, ny, nz), "server drives vehicle from player move");
            saw_move = true;
            break;
        }
    }
    assert!(saw_move, "rider must receive MoveVehicle(0x3A) after moving");
    let moved = drops.mob_get(boat_id).unwrap();
    assert_eq!((moved.pos.0, moved.pos.1, moved.pos.2), (nx, ny, nz));

    // 潜行右键 → SetPassengers 空数组下船 + 服务端清空乘客。
    send_interact(&mut a, boat_id, true).await;
    next_passengers(&mut a, boat_id, &[], "dismount SetPassengers").await;
    assert!(drops.vehicle_rider(boat_id).is_none());
    assert!(drops.vehicle_of_rider(rider).is_none());
}

/// 断线乘客清空：骑上船后关闭 socket，服务端清理连接态时清空乘坐关系。
#[tokio::test]
async fn disconnect_clears_passenger() {
    let (drops, _hub, addr) = setup("leave", false).await;
    let mut a = login_and_join(addr, "Leaver", 2).await;
    drain_to_content(&mut a).await;
    enqueue_boat(&drops);
    let spawn = next_boat_spawn(&mut a).await;
    let boat_id = spawn.entity_id;
    send_interact(&mut a, boat_id, false).await;
    next_passengers(&mut a, boat_id, &[1], "mount SetPassengers").await;
    assert!(drops.vehicle_rider(boat_id).is_some());

    drop(a);
    for _ in 0..200 {
        if drops.vehicle_rider(boat_id).is_none() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("disconnect must clear vehicle passenger");
}

async fn next_matching<F: Fn(i32, &[u8]) -> bool>(
    s: &mut tokio::net::TcpStream,
    what: &str,
    matches: F,
) -> (i32, Vec<u8>) {
    for _ in 0..400 {
        let frame = read_frame_timeout(s, Duration::from_secs(3))
            .await
            .unwrap_or_else(|e| panic!("waiting for {what}: {e}"));
        if matches(frame.0, &frame.1) {
            return frame;
        }
    }
    panic!("no {what}");
}

/// 视距内其它玩家：复用 `mob_known`，骑乘/移动/下船三类包都扇出给视者；
/// 视者眼中的乘客 id 用 player_visibility 的对外玩家实体 id。
#[tokio::test]
async fn viewers_in_range_receive_vehicle_packets() {
    let (drops, hub, addr) = setup("viewers", true).await;
    let mut a = login_and_join(addr, "Driver", 2).await;
    let mut b = login_and_join(addr, "Spectator", 2).await;
    drain_to_content(&mut a).await;
    drain_to_content(&mut b).await;

    enqueue_boat(&drops);
    let boat_id = next_boat_spawn(&mut a).await.entity_id;
    assert_eq!(next_boat_spawn(&mut b).await.entity_id, boat_id, "viewer must know boat first");

    let driver_conn = hub.find_conn_by_name("Driver").unwrap();
    let viewer_id = hub
        .player_state(driver_conn)
        .map(|s| s.entity_id)
        .expect("player_visibility registers the driver");
    assert!(viewer_id >= 1_000_000_000, "outward player id must be the high id");

    send_interact(&mut a, boat_id, false).await;
    next_passengers(&mut a, boat_id, &[1], "self mount").await;
    next_matching(&mut b, "viewer mount SetPassengers", |id, payload| {
        id == packets::PLAY_SET_PASSENGERS_S2C_ID
            && packets::SetPassengers::decode_body(payload)
                .map(|(v, _)| v.entity_id == boat_id && v.passengers == vec![viewer_id])
                .unwrap_or(false)
    })
    .await;

    let (nx, ny, nz) = (vehicle_anchor().0 + 4.0, vehicle_anchor().1, vehicle_anchor().2);
    send_pos_y(&mut a, nx, ny, nz).await;
    next_matching(&mut b, "viewer MoveVehicle", |id, payload| {
        id == packets::PLAY_MOVE_VEHICLE_S2C_ID
            && packets::MoveVehicle::decode_body(payload)
                .map(|(v, _)| (v.x, v.y, v.z) == (nx, ny, nz))
                .unwrap_or(false)
    })
    .await;

    send_interact(&mut a, boat_id, true).await;
    next_passengers(&mut a, boat_id, &[], "self dismount").await;
    next_matching(&mut b, "viewer dismount SetPassengers", |id, payload| {
        id == packets::PLAY_SET_PASSENGERS_S2C_ID
            && packets::SetPassengers::decode_body(payload)
                .map(|(v, _)| v.entity_id == boat_id && v.passengers.is_empty())
                .unwrap_or(false)
    })
    .await;
    assert!(drops.vehicle_rider(boat_id).is_none());
}

