//! P81/P99：双连接玩家列表 Tab e2e（B 进服 A 收到 0x47 完整条目 + DISPLAY_NAME
//! extras、B 收到旧人+自己、KeepAlive 回显触发 0x10 真延迟刷新（非 50 常数）、
//! B 退服 A 收到 0x46 移除）。
//! 与 P43/P78 同口径：显式 `.with_player_info(true)`——旧入口默认关闭，
//! 保证既有包流一字不变。无 drops 配置（Join 序列干净，见 P78 脚手架说明）。
mod common;

use common::*;
use mc_network::{BroadcastHub, NetConfig, PlayEvent};
use mc_protocol::packets;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

/// 读一个 0x47 并精确解码（包序确定：Join 后无其它包，见 P78 注释）。
async fn read_info(stream: &mut tokio::net::TcpStream, who: &str) -> packets::PlayerInfoUpdate {
    let (id, payload) = read_frame_timeout(stream, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_PLAYER_INFO_UPDATE_S2C_ID, "{who} must get PlayerInfoUpdate, got {id:#04x}");
    assert_eq!(id, 0x47, "player_info_update packet id must be 71 (0x47)");
    let (v, used) = packets::PlayerInfoUpdate::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len(), "PlayerInfoUpdate body must be consumed exactly");
    v
}

/// 读一个 0x46 并精确解码。
async fn read_remove(stream: &mut tokio::net::TcpStream, who: &str) -> packets::PlayerInfoRemove {
    let (id, payload) = read_frame_timeout(stream, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_PLAYER_INFO_REMOVE_S2C_ID, "{who} must get PlayerInfoRemove, got {id:#04x}");
    assert_eq!(id, 0x46, "player_info_remove packet id must be 70 (0x46)");
    let (v, used) = packets::PlayerInfoRemove::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len(), "PlayerInfoRemove body must be consumed exactly");
    v
}

#[tokio::test]
async fn two_connections_sync_tab_list_latency_and_remove() {
    let (tx, rx) = crossbeam_channel::unbounded::<PlayEvent>();
    let hub = Arc::new(BroadcastHub::new());
    let config = NetConfig::new(100, "p81-info".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_play_events(tx)
        .with_hub(Arc::clone(&hub))
        .with_player_info(true);
    // 自定义 spawn（common::spawn_server 丢弃了 NewConnection 通道，本测试要断言 Disconnect 恰好一次，
    // 故自建两条通道：serve 的 NewConnection + config 的 PlayEvent）。
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (ntx, _nrx) = crossbeam_channel::unbounded::<mc_network::NewConnection>();
    tokio::spawn(async move {
        let _ = mc_network::serve(listener, ntx, config).await;
    });

    let uuid_a = packets::stable_offline_uuid("InfoA");
    let uuid_b = packets::stable_offline_uuid("InfoB");
    let mut a = login_and_join(addr, "InfoA", 2).await;
    // A 进服时全服只有自己：新人广播含自己（客户端需要自己的 Tab 条目），先读掉。
    // full 条目延迟在首次回显前为 0；ADD 之后紧跟 extras 包（显示名=用户名）。
    let self_a = read_info(&mut a, "A(self)").await;
    assert_eq!(self_a.actions, 0x1D);
    assert_eq!(self_a.players.len(), 1);
    assert_eq!(self_a.players[0].uuid, uuid_a);
    assert_eq!(self_a.players[0].name.as_deref(), Some("InfoA"));
    assert_eq!(self_a.players[0].latency, Some(0), "before first echo latency is 0");
    let self_a_ex = read_info(&mut a, "A(self extras)").await;
    assert_eq!(self_a_ex.actions, 0xE0);
    assert_eq!(self_a_ex.players[0].uuid, uuid_a);
    assert_eq!(self_a_ex.players[0].display_name.as_deref(), Some("InfoA"));
    assert_eq!(self_a_ex.players[0].priority, Some(0));
    assert_eq!(self_a_ex.players[0].hat, Some(false), "fresh inventory has no helmet");
    let mut b = login_and_join(addr, "InfoB", 2).await;

    // B 进服：A 收到 B 的完整条目（含 uuid 与名字，四分支全带）+ extras。
    let to_a = read_info(&mut a, "A(B join)").await;
    assert_eq!(to_a.actions, 0x1D);
    assert_eq!(to_a.players.len(), 1);
    assert_eq!(to_a.players[0].uuid, uuid_b);
    assert_eq!(to_a.players[0].name.as_deref(), Some("InfoB"));
    assert!(to_a.players[0].properties.is_empty(), "properties stay empty (offline, no skin source)");
    assert_eq!(to_a.players[0].gamemode, Some(0), "default survival");
    assert_eq!(to_a.players[0].listed, Some(true));
    assert_eq!(to_a.players[0].latency, Some(0), "B has not echoed yet -> 0");
    let to_a_ex = read_info(&mut a, "A(B extras)").await;
    assert_eq!(to_a_ex.actions, 0xE0);
    assert_eq!(to_a_ex.players[0].uuid, uuid_b);
    assert_eq!(to_a_ex.players[0].display_name.as_deref(), Some("InfoB"));
    assert_eq!(to_a_ex.players[0].priority, Some(1));
    assert_eq!(to_a_ex.players[0].hat, Some(false));

    // B 收到四包，顺序固定：旧人 A full（unicast）+ 自己 full（broadcast）+
    // 自己 extras（broadcast）+ 旧人 A extras（unicast）。
    let old = read_info(&mut b, "B(old A)").await;
    assert_eq!(old.players.len(), 1);
    assert_eq!(old.players[0].uuid, uuid_a);
    assert_eq!(old.players[0].name.as_deref(), Some("InfoA"));
    let me = read_info(&mut b, "B(self)").await;
    assert_eq!(me.players.len(), 1);
    assert_eq!(me.players[0].uuid, uuid_b);
    assert_eq!(me.players[0].name.as_deref(), Some("InfoB"));
    let me_ex = read_info(&mut b, "B(self extras)").await;
    assert_eq!(me_ex.actions, 0xE0);
    assert_eq!(me_ex.players[0].display_name.as_deref(), Some("InfoB"));
    let old_ex = read_info(&mut b, "B(old A extras)").await;
    assert_eq!(old_ex.actions, 0xE0);
    assert_eq!(old_ex.players[0].uuid, uuid_a);
    assert_eq!(old_ex.players[0].display_name.as_deref(), Some("InfoA"));
    assert_eq!(old_ex.players[0].priority, Some(0));

    // A 回 Join 的 KeepAlive(1) 心跳：全服收到 A 的真延迟刷新（0x10 单分支；
    // 本机回环实测 RTT 应远小于旧固定值 50 且非恰 50，合理区间内）。
    let mut kb = Vec::new();
    packets::KeepAliveC2S(1).encode_body(&mut kb);
    mc_network::framing::write_packet(&mut a, packets::PLAY_KEEPALIVE_C2S_ID, &kb)
        .await
        .unwrap();
    for (s, who) in [(&mut a, "A(own latency)"), (&mut b, "B(A latency)")] {
        let v = read_info(s, who).await;
        assert_eq!(v.actions, 0x10);
        assert_eq!(v.players.len(), 1);
        assert_eq!(v.players[0].uuid, uuid_a);
        assert_eq!(v.players[0].name, None);
        let lat = v.players[0].latency.expect("latency branch must carry a value");
        assert!((0..5000).contains(&lat), "measured RTT must be sane, got {lat}ms");
        assert_ne!(lat, 50, "latency must be measured, not the old fixed 50ms constant");
    }

    // B 退服：A 收到 0x46 移除（含 B 的 uuid）；服务端走统一清理（Disconnect 恰好一次，
    // 前面的 KeepAlive 回显事件先排掉）。
    drop(b);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut got_disconnect = false;
    while std::time::Instant::now() < deadline {
        match next_event(&rx).await {
            PlayEvent::Disconnect { .. } => {
                got_disconnect = true;
                break;
            }
            PlayEvent::KeepAlive { .. } => {}
            other => panic!("expected disconnect event, got {other:?}"),
        }
    }
    assert!(got_disconnect, "disconnect event must arrive after B drops");
    let rm = read_remove(&mut a, "A(B quit)").await;
    assert_eq!(rm.uuids, vec![uuid_b]);
}
