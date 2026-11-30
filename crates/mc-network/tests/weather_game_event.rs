//! P79：天气 GameEvent e2e（改天气→全服收到 0x27；Join 按当前天气补发一次）。
//! 与 P78 聊天 e2e 同口径：包号必须=0x27(39)，包体 u8 reason + f32 BE 逐字节可解。
//! 晴天 Join 零包（客户端默认即晴），全部既有包流一字不变。
mod common;

use common::*;
use mc_network::{BroadcastHub, DropState, NetConfig, WorldTimeState};
use mc_protocol::packets;
use mc_world::world_time::Weather;
use mc_world::MutableWorld;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

fn tmp_dir(tag: &str) -> std::path::PathBuf {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    std::env::temp_dir().join(format!("mc-weather-e2e-{}-{}-{n}", std::process::id(), tag))
}

/// 排空 Join 余包（`send_join_inventory` 的 Content 等发在固定帧窗口之后，
/// 留在 socket 缓冲里；play_loop 空闲时 300ms 无包即排空完成）。
async fn drain_join_leftovers(stream: &mut tokio::net::TcpStream) {
    loop {
        match tokio::time::timeout(
            Duration::from_millis(300),
            read_frame_timeout(stream, Duration::from_secs(1)),
        )
        .await
        {
            Ok(Ok(_)) => {}
            _ => break,
        }
    }
}

/// 读到 KeepAlive 为止（Join 序列尾），之后跳过非 GameEvent 包（Content 等），
/// 收齐 3 个 GameEvent（上限 10 帧防卡死）。
async fn read_join_weather(
    stream: &mut tokio::net::TcpStream,
    who: &str,
) -> Vec<(i32, Vec<u8>)> {
    for _ in 0..256 {
        let (id, _) = read_frame_timeout(stream, Duration::from_secs(10)).await.unwrap();
        if id == packets::PLAY_KEEPALIVE_S2C_ID {
            break;
        }
    }
    let mut out = Vec::new();
    for _ in 0..10 {
        let (id, body) = read_frame_timeout(stream, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_GAME_EVENT_ID {
            out.push((id, body));
            if out.len() == 3 {
                return out;
            }
        }
    }
    panic!("{who} did not receive 3 join weather GameEvents");
}

fn assert_weather_reasons(frames: &[(i32, Vec<u8>)], reasons: &[u8], who: &str) {
    assert_eq!(frames.len(), reasons.len(), "{who} must get {} GameEvents", reasons.len());
    for ((id, body), reason) in frames.iter().zip(reasons) {
        assert_eq!(*id, packets::PLAY_GAME_EVENT_ID, "{who} must get GameEvent, got {id:#04x}");
        assert_eq!(*id, 0x27, "game_event packet id must be 0x27 (39)");
        let (ev, used) = packets::GameEvent::decode_body(body).unwrap();
        assert_eq!(used, body.len(), "{who} GameEvent body must be consumed exactly");
        assert_eq!(ev.reason, *reason, "{who} reason mismatch");
    }
}

#[tokio::test]
async fn weather_change_broadcasts_game_event_to_all() {
    let world_time = Arc::new(WorldTimeState::default());
    let dir = tmp_dir("broadcast");
    let drops = Arc::new(DropState::new(dir.clone(), 777));
    let hub = Arc::new(BroadcastHub::new());
    let mutable = Arc::new(MutableWorld::new(777));
    let config = NetConfig::new(100, "p79-weather".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_hub(Arc::clone(&hub))
        .with_drops(Arc::clone(&drops))
        .with_mutable_world(Arc::clone(&mutable))
        .with_world_time(Arc::clone(&world_time));
    let addr = spawn_server(config).await;
    let mut a = login_and_join(addr, "WeatherA", 2).await;
    let mut b = login_and_join(addr, "WeatherB", 2).await;
    // Join 余包（Content 等）先排空，否则会挡住后面的天气包断言。
    drain_join_leftovers(&mut a).await;
    drain_join_leftovers(&mut b).await;

    // 改天气（模拟 POST /api/weather 的“设状态 + 全服广播”两步）。
    world_time.set_weather(Weather::Rain, None);
    let delivered = mc_network::broadcast_weather(&hub, Weather::Rain);
    assert_eq!(delivered.len(), 2, "both online conns must be delivered");
    // 全服两端各收 3 个 GameEvent：Begin(1,0) + RainLevel(7,1.0) + ThunderLevel(8,0)。
    let mut got_a = Vec::new();
    let mut got_b = Vec::new();
    for _ in 0..3 {
        got_a.push(read_frame_timeout(&mut a, Duration::from_secs(5)).await.unwrap());
        got_b.push(read_frame_timeout(&mut b, Duration::from_secs(5)).await.unwrap());
    }
    assert_weather_reasons(&got_a, &[1, 7, 8], "A(rain)");
    assert_weather_reasons(&got_b, &[1, 7, 8], "B(rain)");
    assert_eq!(got_a[1].1, vec![0x07, 0x3F, 0x80, 0x00, 0x00], "rain level 1.0 byte-exact");
    assert_eq!(got_a[2].1, vec![0x08, 0x00, 0x00, 0x00, 0x00], "thunder level 0.0 byte-exact");

    // 切回晴：两端各收 End(2,0) + RainLevel(7,0) + ThunderLevel(8,0)。
    world_time.set_weather(Weather::Clear, None);
    mc_network::broadcast_weather(&hub, Weather::Clear);
    let mut got_a = Vec::new();
    let mut got_b = Vec::new();
    for _ in 0..3 {
        got_a.push(read_frame_timeout(&mut a, Duration::from_secs(5)).await.unwrap());
        got_b.push(read_frame_timeout(&mut b, Duration::from_secs(5)).await.unwrap());
    }
    assert_weather_reasons(&got_a, &[2, 7, 8], "A(clear)");
    assert_weather_reasons(&got_b, &[2, 7, 8], "B(clear)");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn join_syncs_current_weather_once_and_clear_sends_nothing() {
    // 预设雨天：后进服的连接在 KeepAlive 之后直补 3 个 GameEvent。
    let world_time = Arc::new(WorldTimeState::default());
    world_time.set_weather(Weather::Rain, None);
    let dir = tmp_dir("join-rain");
    let drops = Arc::new(DropState::new(dir.clone(), 777));
    let hub = Arc::new(BroadcastHub::new());
    let mutable = Arc::new(MutableWorld::new(777));
    let config = NetConfig::new(100, "p79-join".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_hub(Arc::clone(&hub))
        .with_drops(Arc::clone(&drops))
        .with_mutable_world(Arc::clone(&mutable))
        .with_world_time(Arc::clone(&world_time));
    let addr = spawn_server(config).await;
    let mut a = tokio::net::TcpStream::connect(addr).await.unwrap();
    send_handshake(&mut a, addr.port(), packets::HandshakeNextState::Login).await;
    let mut body = Vec::new();
    packets::encode_string("JoinRain", &mut body);
    body.extend_from_slice(&[0u8; 16]);
    let mut start = Vec::new();
    packets::encode_packet(packets::LOGIN_START_PACKET_ID, &body, &mut start);
    use tokio::io::AsyncWriteExt;
    a.write_all(&start).await.unwrap();
    let (id, _) = read_frame_timeout(&mut a, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::LOGIN_SUCCESS_PACKET_ID);
    let mut ack = Vec::new();
    packets::encode_login_acknowledged_packet(&mut ack);
    a.write_all(&ack).await.unwrap();
    let (id, _) = read_frame_timeout(&mut a, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::CONFIG_KNOWN_PACKS_S2C_ID);
    let mut kp = Vec::new();
    packets::encode_config_known_packs_c2s_packet(&packets::ConfigKnownPacks::vanilla(), &mut kp);
    a.write_all(&kp).await.unwrap();
    for _ in 0..32 {
        let (id, _) = read_frame_timeout(&mut a, Duration::from_secs(5)).await.unwrap();
        assert_eq!(id, packets::CONFIG_REGISTRY_DATA_S2C_ID);
    }
    let (id, _) = read_frame_timeout(&mut a, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::CONFIG_UPDATE_TAGS_S2C_ID);
    let (id, _) = read_frame_timeout(&mut a, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::CONFIG_FINISH_S2C_ID);
    let mut fack = Vec::new();
    packets::encode_config_finish_ack_packet(&mut fack);
    a.write_all(&fack).await.unwrap();
    // Play Join：读到 KeepAlive，之后跳过 Content、收齐 3 个天气包。
    let weather = read_join_weather(&mut a, "joiner(rain)").await;
    assert_weather_reasons(&weather, &[1, 7, 8], "joiner(rain)");
    // 恰好一次：之后 500ms 内无第 4 个包（15s KeepAlive 周期外无新包）。
    assert!(
        tokio::time::timeout(Duration::from_millis(500), read_frame_timeout(&mut a, Duration::from_secs(1)))
            .await
            .is_err(),
        "weather sync must be exactly 3 packets"
    );
    let _ = std::fs::remove_dir_all(&dir);

    // 晴天 Join 零包：KeepAlive 之后 500ms 内无包（既有包流逐字节不变）。
    let world_time = Arc::new(WorldTimeState::default());
    let dir = tmp_dir("join-clear");
    let drops = Arc::new(DropState::new(dir.clone(), 777));
    let mutable = Arc::new(MutableWorld::new(777));
    let config = NetConfig::new(100, "p79-join-clear".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_drops(Arc::clone(&drops))
        .with_mutable_world(Arc::clone(&mutable))
        .with_world_time(Arc::clone(&world_time));
    let addr = spawn_server(config).await;
    let mut c = login_and_join(addr, "JoinClear", 2).await;
    // Join 余包排空后应保持安静（晴天无补发；15s KeepAlive 周期外无新包）。
    drain_join_leftovers(&mut c).await;
    assert!(
        tokio::time::timeout(Duration::from_millis(500), read_frame_timeout(&mut c, Duration::from_secs(1)))
            .await
            .is_err(),
        "clear weather join must send no extra packet"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
