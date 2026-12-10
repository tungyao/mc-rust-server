//! P97：玩家聊天闭环 e2e（C2S `chat` 9 → SystemChat 124 全服广播）。
//! A 发无签名 chat → A/B 都收到可解的 SystemChat 且文本含发送者名；
//! 畸形 chat 包整包丢弃、不断线且不消耗节流；带 256 字节签名段的
//! chat 同样可收（签名只解析不验签）；开关关时 chat 安全忽略。
//! 显式 `.with_player_chat(true)`——库默认关，既有包流不变。脚手架 common.rs。
mod common;

use common::*;
use mc_network::{BroadcastHub, NetConfig, PlayEvent};
use mc_protocol::packets;
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

async fn read_system_chat(stream: &mut tokio::net::TcpStream, who: &str) -> packets::SystemChat {
    let (id, payload) = read_frame_timeout(stream, Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(
        id,
        packets::PLAY_SYSTEM_CHAT_S2C_ID,
        "{who} must get SystemChat, got {id:#04x}"
    );
    assert_eq!(id, 124, "system_chat packet id must be 124 (0x7C)");
    let (chat, used) = packets::SystemChat::decode_body(&payload).unwrap();
    assert_eq!(
        used,
        payload.len(),
        "SystemChat body must be consumed exactly"
    );
    chat
}

fn chat_body(text: &str, signature: Option<Vec<u8>>) -> Vec<u8> {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let mut body = Vec::new();
    packets::ChatMessageC2S {
        message: text.to_string(),
        timestamp: now_ms,
        salt: 42,
        signature,
        message_count: 0,
        acknowledged: [0, 0, 0],
        checksum: 0,
    }
    .encode_body(&mut body);
    body
}

async fn send_chat(stream: &mut tokio::net::TcpStream, body: &[u8]) {
    let mut framed = Vec::new();
    packets::encode_packet(packets::PLAY_CHAT_C2S_ID, body, &mut framed);
    stream.write_all(&framed).await.unwrap();
}

#[tokio::test]
async fn player_chat_reaches_everyone_and_malformed_does_not_disconnect() {
    assert_eq!(packets::PLAY_CHAT_C2S_ID, 9);
    let (tx, rx) = crossbeam_channel::unbounded::<PlayEvent>();
    let hub = Arc::new(BroadcastHub::new());
    let config = NetConfig::new(100, "p97-chat".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_play_events(tx)
        .with_hub(Arc::clone(&hub))
        .with_chat_broadcast(true)
        .with_player_chat(true);
    let addr = spawn_server(config).await;
    let mut a = login_and_join(addr, "ChatA", 2).await;
    let mut b = login_and_join(addr, "ChatB", 2).await;

    // B 进服：A 收到 join 公告（chat_broadcast 同口径，聊天节流不计时）。
    let join = read_system_chat(&mut a, "A(join of B)").await;
    assert_eq!(join.text, "ChatB joined the game");

    // 畸形 chat（字符串长 5 但只有 1 字节）整包丢弃：不断线、不广播、
    // 不消耗节流额度——紧接着的合法 chat 立刻被 B 收到。
    send_chat(&mut a, &[0x05, b'x']).await;
    send_chat(&mut a, &chat_body("hello B", None)).await;
    let got_b = read_system_chat(&mut b, "B(chat1)").await;
    assert_eq!(
        (got_b.text.as_str(), got_b.overlay),
        ("<ChatA> hello B", false)
    );
    let got_a = read_system_chat(&mut a, "A(chat1 own copy)").await;
    assert_eq!(
        got_a.text, "<ChatA> hello B",
        "sender also receives own chat (vanilla incl. sender)"
    );

    // 节流：1000ms 内的第二条被 per-conn 门丢弃（B 在短窗内不应收到）。
    send_chat(&mut a, &chat_body("too fast", None)).await;
    let early = read_frame_timeout(&mut b, Duration::from_millis(300)).await;
    assert!(
        early.is_err(),
        "second chat inside 1000ms must be throttled, got {early:?}"
    );

    // 过节流窗后带签名段（256 字节）的一条同样全服可收（只解析不验签）。
    tokio::time::sleep(Duration::from_millis(1100)).await;
    send_chat(&mut a, &chat_body("signed one", Some(vec![0x5A; 256]))).await;
    let got_b2 = read_system_chat(&mut b, "B(chat2 signed)").await;
    assert_eq!(got_b2.text, "<ChatA> signed one");
    let got_a2 = read_system_chat(&mut a, "A(chat2 own copy)").await;
    assert_eq!(got_a2.text, "<ChatA> signed one");

    // 聊天日志：只记两条成功玩家聊天（畸形/被节流的不入）。
    let log = hub.chatlog_snapshot();
    assert_eq!(log.len(), 2);
    assert_eq!(
        (
            log[0].sender.as_str(),
            log[0].text.as_str(),
            log[0].source.as_str()
        ),
        ("ChatA", "hello B", "player")
    );
    assert_eq!(log[1].text, "signed one");

    // 服务器未因畸形/节流包断线：B 正常退服走统一清理（Disconnect 一次）。
    drop(b);
    match next_event(&rx).await {
        PlayEvent::Disconnect { .. } => {}
        other => panic!("expected disconnect event, got {other:?}"),
    }
}

#[tokio::test]
async fn player_chat_off_safely_ignores_chat() {
    let (tx, rx) = crossbeam_channel::unbounded::<PlayEvent>();
    let hub = Arc::new(BroadcastHub::new());
    // 库默认：不开 player_chat（也不用开 chat_broadcast 保持流干净）。
    let config = NetConfig::new(100, "p97-off".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_play_events(tx)
        .with_hub(hub);
    let addr = spawn_server(config).await;
    let mut a = login_and_join(addr, "ChatA", 2).await;
    let mut b = login_and_join(addr, "ChatB", 2).await;

    send_chat(&mut a, &chat_body("anyone there?", None)).await;
    let should_timeout = read_frame_timeout(&mut b, Duration::from_millis(600)).await;
    assert!(
        should_timeout.is_err(),
        "chat must be ignored when switch is off, got {should_timeout:?}"
    );

    // 连接未被 chat 包弄断：B 退服仍走统一 Disconnect 清理。
    drop(b);
    match next_event(&rx).await {
        PlayEvent::Disconnect { .. } => {}
        other => panic!("expected disconnect event, got {other:?}"),
    }
}
