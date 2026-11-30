//! P88 端到端：音效粒子反馈接线（破坏 LevelEvent 2001 + block 粒子扇出 + 进服提示音）。
//! 共享脚手架见 common.rs；Ack 只回操作者、效果本人直写 + 视距内其它连接扇出。
mod common;

use common::*;
use mc_network::{BroadcastHub, ChunkCache, DropState, NetConfig};
use mc_protocol::packets;
use mc_protocol::read_varint;
use mc_world::{MutableWorld, WorldGen, DEFAULT_SEED};
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Duration;

async fn dig(s: &mut tokio::net::TcpStream, x: i32, y: i32, z: i32, status: i32, seq: i32) {
    let mut body = Vec::new();
    packets::PlayerAction { status, x, y, z, face: 1, sequence: seq }.encode_body(&mut body);
    mc_network::framing::write_packet(s, packets::PLAY_PLAYER_ACTION_C2S_ID, &body)
        .await
        .unwrap();
}

async fn read_content(s: &mut tokio::net::TcpStream) {
    for _ in 0..40 {
        let (id, _) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            return;
        }
    }
    panic!("no container content packet");
}

/// 读到第一个 SoundEffect（0x77）包，返回解码体（跳过 Content/经验/手持等 Join 尾包）。
async fn read_sound(s: &mut tokio::net::TcpStream) -> packets::SoundEffect {
    for _ in 0..40 {
        let (id, payload) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_SOUND_EFFECT_S2C_ID {
            return packets::SoundEffect::decode_body(&payload).unwrap().0;
        }
    }
    panic!("no sound-effect packet");
}

/// 读到第一个 LevelEvent（0x2F）包，返回解码体。
async fn read_level_event(s: &mut tokio::net::TcpStream) -> packets::LevelEvent {
    for _ in 0..80 {
        let (id, payload) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_LEVEL_EVENT_S2C_ID {
            return packets::LevelEvent::decode_body(&payload).unwrap().0;
        }
    }
    panic!("no level-event packet");
}

/// 读到第一个 LevelParticles（0x30）包，返回解码体。
async fn read_particles(s: &mut tokio::net::TcpStream) -> packets::LevelParticles {
    for _ in 0..80 {
        let (id, payload) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_LEVEL_PARTICLES_S2C_ID {
            return packets::LevelParticles::decode_body(&payload).unwrap().0;
        }
    }
    panic!("no level-particles packet");
}

/// 读到 Ack(seq) 为止，沿途收集见过的包 id（操作者本人直写效果不断言缺席）。
async fn read_ack_collecting(
    s: &mut tokio::net::TcpStream,
    seq: i32,
) -> Vec<i32> {
    let mut seen = Vec::new();
    for _ in 0..80 {
        let (id, payload) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        seen.push(id);
        if id == packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID
            && read_varint(&payload).unwrap().0 == seq
        {
            return seen;
        }
    }
    panic!("dig seq {seq} must be acked");
}

async fn setup_trio(
    tag: &str,
) -> (
    std::net::SocketAddr,
    tokio::net::TcpStream,
    tokio::net::TcpStream,
    tokio::net::TcpStream,
    (i32, i32, i32),
) {
    let dir = std::env::temp_dir().join(format!("mc-p88-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
    let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
    let hub = Arc::new(BroadcastHub::new());
    let drops = Arc::new(DropState::new(dir.clone(), DEFAULT_SEED));
    let (events, _rx) = crossbeam_channel::unbounded();
    let config = NetConfig::new(100, tag.into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_seed(DEFAULT_SEED)
        .with_chunk_cache(cache)
        .with_mutable_world(Arc::clone(&mutable))
        .with_drops(Arc::clone(&drops))
        .with_hub(Arc::clone(&hub))
        .with_play_events(events)
        .with_sound_particles(true);
    let addr = spawn_server(config).await;
    let mut a = login_and_join(addr, "Digger", 2).await;
    let mut b = login_and_join(addr, "Viewer", 2).await;
    let mut c = login_and_join(addr, "FarAway", 2).await;
    for s in [&mut a, &mut b, &mut c] {
        read_content(s).await;
    }
    let spawn = WorldGen::new(DEFAULT_SEED).spawn_pos();
    let (fx, fy, fz) = (spawn.0 as f64 + 0.5, spawn.1 as f64, spawn.2 as f64 + 0.5);
    let target = (spawn.0, spawn.1 - 1, spawn.2);
    mutable.set(target.0, target.1, target.2, mc_world::GRASS_BLOCK_ID);
    send_pos_y(&mut a, fx, fy, fz).await;
    send_pos_y(&mut b, fx + 4.0, fy, fz).await;
    // FarAway 走到视距外（出生 chunk 半径 2 之外 100 格）；其跨区块补块流只含
    // 区块包（Unload/Batch/ChunkData），不断言 0x2F/0x30 缺席时按 id 跳过即可。
    send_pos_y(&mut c, fx + 100.0, fy, fz + 100.0).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    (addr, a, b, c, target)
}

#[tokio::test]
async fn join_emits_one_levelup_sound() {
    let (_addr, mut a, _b, _c, _target) = setup_trio("join-sound").await;
    let v = read_sound(&mut a).await;
    assert_eq!(
        v.sound,
        packets::SoundEventRef::Direct {
            name: mc_network::JOIN_SOUND_NAME.into(),
            fixed_range: None
        }
    );
    assert_eq!(v.category, packets::SoundCategory::Players);
    assert_eq!((v.volume, v.pitch, v.seed), (1.0, 1.0, 0));
}

#[tokio::test]
async fn dig_broadcasts_level_event_and_particles_to_viewer() {
    let (_addr, mut a, mut b, mut c, (gx, gy, gz)) = setup_trio("dig-fx").await;
    // 操作者本人先把 Join 提示音消费掉，避免与效果包混淆。
    let _ = read_sound(&mut a).await;
    let _ = read_sound(&mut b).await;
    let _ = read_sound(&mut c).await;

    // 完成挖掘（grass → air）：本人收 BlockUpdate + 效果 + Ack。
    dig(&mut a, gx, gy, gz, packets::PLAYER_ACTION_FINISH_DIG, 61).await;
    let seen = read_ack_collecting(&mut a, 61).await;
    assert!(seen.contains(&packets::PLAY_BLOCK_UPDATE_S2C_ID), "actor must see BlockUpdate");
    assert!(seen.contains(&packets::PLAY_LEVEL_EVENT_S2C_ID), "actor must see own LevelEvent");
    assert!(
        seen.contains(&packets::PLAY_LEVEL_PARTICLES_S2C_ID),
        "actor must see own particles"
    );

    // 视者收到 LevelEvent 2001（pos 一致，data=草 blockstate）+ block 粒子（同 state，
    // 方块中心）；本人 Ack 不扇出（沿途无 Ack）。
    let e = read_level_event(&mut b).await;
    assert_eq!(e.event, packets::LEVEL_EVENT_BLOCK_BREAK);
    assert_eq!((e.x, e.y, e.z), (gx, gy, gz), "event pos must match dug block");
    assert_eq!(e.data, mc_world::GRASS_BLOCK_ID as i32);
    assert!(!e.disable_relative_volume);
    let p = read_particles(&mut b).await;
    assert_eq!(p.particle_id, packets::PARTICLE_BLOCK);
    assert_eq!(p.data, packets::ParticleData::BlockState { state: mc_world::GRASS_BLOCK_ID as i32 });
    assert_eq!((p.x, p.y, p.z), (gx as f64 + 0.5, gy as f64 + 0.5, gz as f64 + 0.5));
    // 远端视距外：700ms 内收不到 0x2F/0x30（其它包如掉落不在其视距，亦忽略）。
    let deadline = tokio::time::Instant::now() + Duration::from_millis(700);
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        if left.is_zero() {
            break;
        }
        match read_frame_timeout(&mut c, left).await {
            Ok((id, _)) => {
                assert!(
                    id != packets::PLAY_LEVEL_EVENT_S2C_ID
                        && id != packets::PLAY_LEVEL_PARTICLES_S2C_ID,
                    "far conn must not receive view effects, got {id:#04x}"
                );
            }
            Err(_) => break,
        }
    }
}

#[tokio::test]
async fn place_broadcasts_level_event_with_new_state() {
    let (_addr, mut a, mut b, _c, (gx, gy, gz)) = setup_trio("place-fx").await;
    let _ = read_sound(&mut a).await;
    let _ = read_sound(&mut b).await;
    // 先挖空，再放石头（use_item_on 点目标顶面；face=1 向上）。
    dig(&mut a, gx, gy, gz, packets::PLAYER_ACTION_FINISH_DIG, 71).await;
    let _ = read_ack_collecting(&mut a, 71).await;
    let _ = read_level_event(&mut b).await;
    let _ = read_particles(&mut b).await;
    // 放置：目标是被挖空的位置上方？直接点下方泥土顶面放石头。
    // 用手持石头（开局 64 石头在 hotbar 36）：目标=(gx,gy-1,gz) face=1 → 落子 (gx,gy,gz)。
    let spot = WorldGen::new(DEFAULT_SEED).spawn_pos();
    let feet = (spot.0 as f64 + 0.5, spot.1 as f64, spot.2 as f64 + 0.5);
    let eye = (feet.0, feet.1 + mc_world::EYE_HEIGHT, feet.2);
    let _ = eye;
    let mut body = Vec::new();
    packets::UseItemOn {
        hand: 0,
        x: gx,
        y: gy - 1,
        z: gz,
        face: 1,
        cursor_x: 0.5,
        cursor_y: 1.0,
        cursor_z: 0.5,
        inside_block: false,
        world_border_hit: false,
        sequence: 72,
    }
    .encode_body(&mut body);
    mc_network::framing::write_packet(&mut a, packets::PLAY_USE_ITEM_ON_C2S_ID, &body)
        .await
        .unwrap();
    let seen = read_ack_collecting(&mut a, 72).await;
    assert!(seen.contains(&packets::PLAY_BLOCK_UPDATE_S2C_ID), "place must update");
    assert!(seen.contains(&packets::PLAY_LEVEL_EVENT_S2C_ID));
    let e = read_level_event(&mut b).await;
    assert_eq!(e.event, packets::LEVEL_EVENT_BLOCK_BREAK);
    assert_eq!((e.x, e.y, e.z), (gx, gy, gz));
    assert_eq!(e.data, mc_world::STONE_BLOCK_ID as i32, "place event carries the new state");
    let p = read_particles(&mut b).await;
    assert_eq!(p.data, packets::ParticleData::BlockState { state: mc_world::STONE_BLOCK_ID as i32 });
}
