//! P78：双连接聊天广播 e2e（B 进服 A 收到 join 公告、B 退服 A 收到 quit 公告、
//! 全服 say 两端都收到 SystemChat；包号必须=124，包体逐字节可解）。
//! 与 P43 互见 e2e 同口径：显式 `.with_chat_broadcast(true)`——旧入口默认关闭，
//! 保证既有包流一字不变。共享脚手架见 common.rs。
mod common;

use common::*;
use mc_network::{BroadcastHub, NetConfig, PlayEvent};
use mc_protocol::packets;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

/// 从流上读到第一个 SystemChat（跳过无关包的写法会掩盖包序回归；
/// 这里包流确定：join 公告之后 15s 内无 KeepAlive，故直接断言）。
async fn read_system_chat(
    stream: &mut tokio::net::TcpStream,
    who: &str,
) -> packets::SystemChat {
    let (id, payload) = read_frame_timeout(stream, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_SYSTEM_CHAT_S2C_ID, "{who} must get SystemChat, got {id:#04x}");
    assert_eq!(id, 124, "system_chat packet id must be 124 (0x7C)");
    let (chat, used) = packets::SystemChat::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len(), "SystemChat body must be consumed exactly");
    chat
}

#[tokio::test]
async fn two_connections_join_quit_and_say_broadcast() {
    let (tx, rx) = crossbeam_channel::unbounded::<PlayEvent>();
    let hub = Arc::new(BroadcastHub::new());
    let config = NetConfig::new(100, "p78-chat".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_play_events(tx)
        .with_hub(Arc::clone(&hub))
        .with_chat_broadcast(true);
    let addr = spawn_server(config).await;
    let mut a = login_and_join(addr, "ChatA", 2).await;
    let mut b = login_and_join(addr, "ChatB", 2).await;

    // B 进服：A 收到 join 公告（B 自己不收自己的）。
    let join = read_system_chat(&mut a, "A(join of B)").await;
    assert_eq!((join.text.as_str(), join.overlay), ("ChatB joined the game", false));

    // 全服 say（模拟 `/api/say` 的 hub 扇出）：两端都收到同一条 SystemChat。
    let mut say = Vec::new();
    packets::SystemChat::chat("hello all").encode_body(&mut say);
    hub.broadcast_all(None, packets::PLAY_SYSTEM_CHAT_S2C_ID, &say);
    let got_a = read_system_chat(&mut a, "A(say)").await;
    let got_b = read_system_chat(&mut b, "B(say)").await;
    assert_eq!((got_a.text.as_str(), got_a.overlay), ("hello all", false));
    assert_eq!((got_b.text.as_str(), got_b.overlay), ("hello all", false));

    // B 退服：A 收到 quit 公告；服务端走统一清理（Disconnect 事件恰好一次）。
    drop(b);
    match next_event(&rx).await {
        PlayEvent::Disconnect { .. } => {}
        other => panic!("expected disconnect event, got {other:?}"),
    }
    let quit = read_system_chat(&mut a, "A(quit of B)").await;
    assert_eq!((quit.text.as_str(), quit.overlay), ("ChatB left the game", false));
}
