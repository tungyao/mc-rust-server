//! P86：记分板 + 统计双连接 e2e（只兼容 26.3/777）。
//!
//! 与 P85 `tab_team.rs` 同形：显式 `.with_scoreboard(true).with_award_stats(true)`
//! + `.with_stats(true)`（本地计数），旧入口默认关闭，保证既有包流一字不变。
//! - 后台建榜设分（走 hub 直发，与 `POST /api/scoreboard/*` 同一扇出入口）：
//!   Create + Display + Score 三包两端同收且 display 上屏可解（包序固定）。
//! - 挖一次：C2S FINISH_DIG 真挖草 → 本人收到 AwardStats（MINED + block id）。
//! - 死一次：先把生存置 0（尸体），再发 C2S ClientCommand(0) 真按重生按钮 →
//!   本人收到 AwardStats（CUSTOM Deaths）。
//! Join 本身不新增直写包（空榜零包，`login_and_join` 固定帧计数不受影响）。
mod common;

use common::*;
use mc_network::{BroadcastHub, ChunkCache, DropState, NetConfig, PlayEvent};
use mc_protocol::packets;
use mc_world::{MutableWorld, SurvivalState, WorldGen, DEFAULT_SEED};
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

/// 读一个 0x6C 并精确解码。
async fn read_objective(stream: &mut tokio::net::TcpStream, who: &str) -> packets::SetObjective {
    let (id, payload) = read_frame_timeout(stream, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_SET_OBJECTIVE_S2C_ID, "{who} must get SetObjective, got {id:#04x}");
    assert_eq!(id, 0x6C);
    let (v, used) = packets::SetObjective::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len(), "SetObjective body must be consumed exactly");
    v
}

/// 读一个 0x64 并精确解码。
async fn read_display(stream: &mut tokio::net::TcpStream, who: &str) -> packets::DisplayObjective {
    let (id, payload) = read_frame_timeout(stream, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_SET_DISPLAY_OBJECTIVE_S2C_ID, "{who} must get DisplayObjective, got {id:#04x}");
    assert_eq!(id, 0x64);
    let (v, used) = packets::DisplayObjective::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len());
    v
}

/// 读一个 0x70 并精确解码。
async fn read_score(stream: &mut tokio::net::TcpStream, who: &str) -> packets::UpdateScore {
    let (id, payload) = read_frame_timeout(stream, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_SET_SCORE_S2C_ID, "{who} must get UpdateScore, got {id:#04x}");
    assert_eq!(id, 0x70);
    let (v, used) = packets::UpdateScore::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len());
    v
}

/// 读一个 0x50 并精确解码。
async fn read_reset(stream: &mut tokio::net::TcpStream, who: &str) -> packets::ResetScore {
    let (id, payload) = read_frame_timeout(stream, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_RESET_SCORE_S2C_ID, "{who} must get ResetScore, got {id:#04x}");
    assert_eq!(id, 0x50);
    let (v, used) = packets::ResetScore::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len(), "ResetScore body must be consumed exactly");
    v
}

/// 循环读直到 0x03 AwardStats 到达（跳过 BlockUpdate/Ack/Spawn/Data/Respawn 等无关包）。
async fn read_stats_until(
    stream: &mut tokio::net::TcpStream,
    who: &str,
    max: usize,
) -> packets::AwardStats {
    for _ in 0..max {
        let (id, payload) = read_frame_timeout(stream, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_AWARD_STATS_S2C_ID {
            assert_eq!(id, 0x03);
            let (v, used) = packets::AwardStats::decode_body(&payload).unwrap();
            assert_eq!(used, payload.len());
            return v;
        }
    }
    panic!("{who} never received AwardStats");
}

#[tokio::test]
async fn two_connections_sync_scoreboard_and_stats() {
    let dir = std::env::temp_dir().join(format!("mc-p86-scoreboard-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let hub = Arc::new(BroadcastHub::new());
    let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
    let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
    let drops = Arc::new(DropState::new(dir.clone(), DEFAULT_SEED));
    let (tx, _rx) = crossbeam_channel::unbounded::<PlayEvent>();
    let config = NetConfig::new(100, "p86-score".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_play_events(tx)
        .with_chunk_cache(cache)
        .with_mutable_world(Arc::clone(&mutable))
        .with_drops(Arc::clone(&drops))
        .with_hub(Arc::clone(&hub))
        .with_scoreboard(true)
        .with_award_stats(true)
        .with_stats(true);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (ntx, _nrx) = crossbeam_channel::unbounded::<mc_network::NewConnection>();
    tokio::spawn(async move {
        let _ = mc_network::serve(listener, ntx, config).await;
    });

    let mut a = login_and_join(addr, "ScoreA", 2).await;
    let mut b = login_and_join(addr, "ScoreB", 2).await;

    // Join 尾部直补：drops 有库存档 → 每人先收一个 Content（0x12），先消费掉，
    // 否则与后续 admin 记分板包错位（P85 tab e2e 无 drops 故无此包）。
    for (s, who) in [(&mut a, "A(join content)"), (&mut b, "B(join content)")] {
        let (id, _) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        assert_eq!(id, packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID, "{who} must get Content");
    }

    // 后台建榜设分模拟（与 POST /api/scoreboard/* 同一 hub 扇出入口）：Create + Display + Score。
    hub.create_objective("obj".into(), packets::ObjectiveInfo::plain("Board")).unwrap();
    hub.set_display_slot(1, "obj".into()).unwrap();
    hub.set_score("obj", "ScoreA".into(), 10).unwrap();
    for (s, who) in [(&mut a, "A(admin)"), (&mut b, "B(admin)")] {
        let o = read_objective(s, who).await;
        assert_eq!(o.mode, packets::ObjectiveMode::Add);
        assert_eq!(o.objective_name, "obj");
        assert_eq!(o.info.unwrap().display_name, "Board");
        let d = read_display(s, who).await;
        assert_eq!((d.slot, d.objective_name.as_str()), (1, "obj"));
        let sc = read_score(s, who).await;
        assert_eq!((sc.entity_name.as_str(), sc.objective_name.as_str(), sc.value), ("ScoreA", "obj", 10));
    }

    // B 后进服补齐验证：C 进服应收到既有 Create + Score + Display（按名/榜/槽排序）。
    let mut c = login_and_join(addr, "ScoreC", 2).await;
    // C 的 Join Content 先消费（同上）。
    let (id, _) = read_frame_timeout(&mut c, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID, "C(join content) must get Content");
    let o = read_objective(&mut c, "C(backfill)").await;
    assert_eq!(o.objective_name, "obj");
    let sc = read_score(&mut c, "C(backfill score)").await;
    assert_eq!(sc.entity_name, "ScoreA");
    let d = read_display(&mut c, "C(backfill display)").await;
    assert_eq!((d.slot, d.objective_name.as_str()), (1, "obj"));

    // P110 删分：后台删 ScoreA/obj → 在线的 A/B 各收 0x50（C 后进服，不补 tombstone）。
    hub.remove_score(Some("obj"), "ScoreA").unwrap();
    for (s, who) in [(&mut a, "A(reset)"), (&mut b, "B(reset)")] {
        let r = read_reset(s, who).await;
        assert_eq!((r.entity_name.as_str(), r.objective_name.as_deref()), ("ScoreA", Some("obj")));
    }
    let (objs, _) = hub.scoreboard_snapshot();
    assert!(objs[0].scores.is_empty(), "reset must clear the score in server state too");

    // 挖一次：A 同步位置后真挖脚下草 → 本人收到 AwardStats（MINED）。
    let spawn = WorldGen::new(DEFAULT_SEED).spawn_pos();
    let (fx, fy, fz) = (spawn.0 as f64 + 0.5, spawn.1 as f64, spawn.2 as f64 + 0.5);
    let (gx, gy, gz) = (spawn.0, spawn.1 - 1, spawn.2);
    send_pos_y(&mut a, fx, fy, fz).await;
    // 消费掉可能残留的移动回包/广播（只等 200ms，超时即走）。
    let _ = tokio::time::timeout(Duration::from_millis(200), read_frame_timeout(&mut a, Duration::from_millis(200))).await;
    let mut body = Vec::new();
    packets::PlayerAction { status: 3, x: gx, y: gy, z: gz, face: 1, sequence: 91 }
        .encode_body(&mut body);
    mc_network::framing::write_packet(&mut a, packets::PLAY_PLAYER_ACTION_C2S_ID, &body)
        .await
        .unwrap();
    let stats = read_stats_until(&mut a, "A(mine)", 16).await;
    assert_eq!(stats.entries.len(), 1);
    assert_eq!(stats.entries[0].category, packets::STAT_CATEGORY_MINED);
    // statistic 是被挖方块 id（草 9），value 恒 1（绝对值口径，见 scoreboard.rs）。
    assert_eq!(stats.entries[0].statistic, 9);
    assert_eq!(stats.entries[0].value, 1);

    // 死一次：把 A 置成尸体，再发真重生按钮 → 本人收到 AwardStats（CUSTOM Deaths）。
    let conn_a = hub.find_conn_by_name("ScoreA").expect("ScoreA must be online");
    drops
        .apply_survival(conn_a, |s| {
            *s = SurvivalState { health: 0.0, food: 0, saturation: 0.0 };
        })
        .expect("survival entry must exist");
    let mut cmd = Vec::new();
    mc_protocol::write_varint(packets::CLIENT_COMMAND_RESPAWN, &mut cmd);
    mc_network::framing::write_packet(&mut a, packets::PLAY_CLIENT_COMMAND_C2S_ID, &cmd)
        .await
        .unwrap();
    let stats = read_stats_until(&mut a, "A(death)", 80).await;
    assert!(
        stats.entries.iter().any(|e| e.category == packets::STAT_CATEGORY_CUSTOM
            && e.statistic == packets::CUSTOM_STAT_DEATHS),
        "death AwardStats must carry Custom(8)/Deaths(32), got {stats:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
