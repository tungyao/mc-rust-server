//! P85：Tab 头尾 + 队伍双连接 e2e（B 进服→A 收到 Tab 更新与队伍 add，文案可解）。
//! 与 P81/P78 同口径：显式 `.with_tab_list(true).with_player_team(true)`——旧入口默认关闭，
//! 保证既有包流一字不变。Join 序列本身不新增直写包（Tab/队伍全走 hub 队列，
//! TCP 保序落在 KeepAlive 之后），`login_and_join` 的固定帧计数不受影响。
mod common;

use common::*;
use mc_network::{BroadcastHub, NetConfig, PlayEvent};
use mc_protocol::packets;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

/// 读一个 0x7D 并精确解码（包序确定：Join 后无其它直写包，hub 包按调用顺序到达）。
async fn read_tab(stream: &mut tokio::net::TcpStream, who: &str) -> packets::TabList {
    let (id, payload) = read_frame_timeout(stream, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_TAB_LIST_S2C_ID, "{who} must get TabList, got {id:#04x}");
    assert_eq!(id, 0x7D, "tab_list packet id must be 125 (0x7D)");
    let (v, used) = packets::TabList::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len(), "TabList body must be consumed exactly");
    v
}

/// 读一个 0x6F 并精确解码。
async fn read_team(stream: &mut tokio::net::TcpStream, who: &str) -> packets::PlayerTeam {
    let (id, payload) = read_frame_timeout(stream, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_SET_PLAYER_TEAM_S2C_ID, "{who} must get PlayerTeam, got {id:#04x}");
    assert_eq!(id, 0x6F, "set_player_team packet id must be 111 (0x6F)");
    let (v, used) = packets::PlayerTeam::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len(), "PlayerTeam body must be consumed exactly");
    v
}

#[tokio::test]
async fn two_connections_sync_tab_and_default_team() {
    let (tx, rx) = crossbeam_channel::unbounded::<PlayEvent>();
    let hub = Arc::new(BroadcastHub::new());
    let config = NetConfig::new(100, "p85-tab".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_play_events(tx)
        .with_hub(Arc::clone(&hub))
        .with_tab_list(true)
        .with_player_team(true);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (ntx, _nrx) = crossbeam_channel::unbounded::<mc_network::NewConnection>();
    tokio::spawn(async move {
        let _ = mc_network::serve(listener, ntx, config).await;
    });

    let mut a = login_and_join(addr, "TabA", 2).await;
    // A 进服：Tab（在线=1）→ 默认队补齐 Create（空）→ 自己被吸纳 Add。
    let tab_a = read_tab(&mut a, "A(self tab)").await;
    assert_eq!(tab_a.footer, "在线 1 人");
    let create_a = read_team(&mut a, "A(self create)").await;
    assert_eq!(create_a.method, packets::TeamMethod::Create);
    assert_eq!(create_a.team_name, mc_network::DEFAULT_TEAM_NAME);
    assert!(create_a.players.is_empty());
    let info = create_a.info.expect("create must carry params");
    assert_eq!(info.nametag_visibility, "always");
    assert_eq!(info.collision_rule, "always");
    assert_eq!(info.color, None);
    let add_a = read_team(&mut a, "A(self add)").await;
    assert_eq!(add_a.method, packets::TeamMethod::AddPlayers);
    assert_eq!(add_a.players, vec!["TabA".to_string()]);

    let mut b = login_and_join(addr, "TabB", 2).await;
    // B 进服：A 收到 Tab 更新（在线=2）与队伍 add（只有 B）。
    let tab_update = read_tab(&mut a, "A(B join tab)").await;
    assert_eq!(tab_update.footer, "在线 2 人", "join must refresh the online count for everyone");
    let add_to_a = read_team(&mut a, "A(B join add)").await;
    assert_eq!(add_to_a.method, packets::TeamMethod::AddPlayers);
    assert_eq!(add_to_a.team_name, mc_network::DEFAULT_TEAM_NAME);
    assert_eq!(add_to_a.players, vec!["TabB".to_string()]);
    // B 收到 Tab（在线=2）→ 补齐 Create（含 A）→ 自己的吸纳。
    let tab_b = read_tab(&mut b, "B(self tab)").await;
    assert_eq!(tab_b.footer, "在线 2 人");
    let backfill = read_team(&mut b, "B(backfill)").await;
    assert_eq!(backfill.method, packets::TeamMethod::Create);
    assert_eq!(backfill.players, vec!["TabA".to_string()], "backfill must carry existing members");
    let add_b = read_team(&mut b, "B(self add)").await;
    assert_eq!(add_b.players, vec!["TabB".to_string()]);

    // 后台改文案模拟：直接调 hub（与 POST /api/tab 同一扇出入口）→ 两人全收到新文案。
    hub.set_tab_text("Hola".into(), "on={online}".into());
    hub.broadcast_tab_list();
    for (s, who) in [(&mut a, "A(admin tab)"), (&mut b, "B(admin tab)")] {
        let v = read_tab(s, who).await;
        assert_eq!((v.header.as_str(), v.footer.as_str()), ("Hola", "on=2"));
    }

    // B 退服：A 收到 RemovePlayers（含 B）+ Tab 更新（在线=1）；服务端走统一清理。
    drop(b);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut got_disconnect = false;
    while std::time::Instant::now() < deadline {
        match next_event(&rx).await {
            PlayEvent::Disconnect { .. } => {
                got_disconnect = true;
                break;
            }
            _ => {}
        }
    }
    assert!(got_disconnect, "disconnect event must arrive after B drops");
    let rm = read_team(&mut a, "A(B quit remove)").await;
    assert_eq!(rm.method, packets::TeamMethod::RemovePlayers);
    assert_eq!(rm.players, vec!["TabB".to_string()]);
    let tab_bye = read_tab(&mut a, "A(B quit tab)").await;
    assert_eq!(tab_bye.footer, "on=1", "leave must refresh the count after unregister");
}
