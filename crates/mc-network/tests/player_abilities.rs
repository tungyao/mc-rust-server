//! P82：能力同步 0x41 e2e（Join 按当前模式直补 + gamemode 切换联动真发）。
//! 与 P78/P81 同口径：显式 `.with_player_abilities(true)`——旧入口默认关闭，
//! 保证既有包流一字不变。无 drops 配置（Join 序列干净，见 P78 脚手架说明）。
mod common;

use common::*;
use mc_network::{BroadcastHub, NetConfig, PlayEvent};
use mc_protocol::packets;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

/// 读一个 0x41 并精确解码（包序确定：Join 后无其它包，见 P78 注释）。
async fn read_abilities(stream: &mut tokio::net::TcpStream, who: &str) -> packets::PlayerAbilities {
    let (id, payload) = read_frame_timeout(stream, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_PLAYER_ABILITIES_S2C_ID, "{who} must get PlayerAbilities, got {id:#04x}");
    assert_eq!(id, 0x41, "player_abilities packet id must be 65 (0x41)");
    let (v, used) = packets::PlayerAbilities::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len(), "PlayerAbilities body must be consumed exactly");
    assert_eq!(payload.len(), 9);
    v
}

#[tokio::test]
async fn join_sends_survival_abilities_and_gamemode_switch_resends() {
    let (tx, _rx) = crossbeam_channel::unbounded::<PlayEvent>();
    let hub = Arc::new(BroadcastHub::new());
    let config = NetConfig::new(100, "p82-abilities".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_play_events(tx)
        .with_hub(Arc::clone(&hub))
        .with_player_abilities(true);
    let addr = spawn_server(config).await;

    let mut a = login_and_join(addr, "AbilPlayer", 2).await;
    // Join 直补：默认生存，flags 0x00 + 默认速度（逐字节 9B）。
    let join = read_abilities(&mut a, "A(join)").await;
    assert_eq!(join.flags, 0x00);
    assert_eq!(join.flying_speed, 0.05);
    assert_eq!(join.field_of_view, 0.1);

    // 切创造：收到 0x41，flags 含 0x04（允许飞）+ 0x08（创造）。
    let mut conn = None;
    for _ in 0..50 {
        if let Some(c) = hub.find_conn_by_name("AbilPlayer") {
            conn = Some(c);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let conn = conn.expect("hub must have registered AbilPlayer");
    assert!(mc_network::apply_gamemode(&hub, conn, mc_network::GameMode::Creative));
    let creative = read_abilities(&mut a, "A(creative)").await;
    assert_eq!(creative.flags & 0x04, 0x04, "creative must allow flying");
    assert_eq!(creative.flags & 0x08, 0x08, "creative must set creative mode");
    assert_eq!(creative.flags, 0x0D);
    assert_eq!(creative.flying_speed, 0.05);
    assert_eq!(creative.field_of_view, 0.1);

    // 切回生存：收到 0x41，flags 0x00（飞行位同步清零）。
    assert!(mc_network::apply_gamemode(&hub, conn, mc_network::GameMode::Survival));
    let survival = read_abilities(&mut a, "A(survival)").await;
    assert_eq!(survival.flags, 0x00);
    assert_eq!(survival.flags & packets::PLAYER_ABILITIES_FLYING, 0);
}
