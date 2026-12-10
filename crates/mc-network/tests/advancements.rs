//! P103：成就同步双连接 e2e（单连接，Join 全量 + 挖取/死亡增量；只兼容 26.3/777）。
//!
//! - Join：`login_and_join` 固定帧后，尾部收到 0x85（reset=true、全量 1866
//!   条定义可解、id/parent 自洽、requirements⊆criteria 对定义表核对）。
//! - 挖石：真挖脚下石头 → 掉落圆石 → 拾取入包 → 本人收到 0x85 增量进度
//!   含 `story/mine_stone:get_stone`（inventory_changed tag 语义）。
//! - 死亡：置尸体后按重生按钮 → 本人收到 0x85 增量进度含
//!   `adventure/root:killed_by_something`。
//! 开关显式 `.with_advancements(true)`，默认关闭入口包流不变（既有 e2e 钉住）。
mod common;

use common::*;
use mc_network::{BroadcastHub, ChunkCache, DropState, NetConfig, PlayEvent};
use mc_protocol::packets;
use mc_world::{MutableWorld, SurvivalState, WorldGen, DEFAULT_SEED};
use std::collections::HashSet;
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Duration;

/// 循环读直到谓词命中的 0x85 到达（跳过区块/掉落/重生等无关包；hub 队列包
/// 与直写包可能交错，总帧数给足余量）。
async fn read_advancement_until(
    stream: &mut tokio::net::TcpStream,
    who: &str,
    pred: impl Fn(&packets::UpdateAdvancements) -> bool,
) -> packets::UpdateAdvancements {
    for _ in 0..600 {
        let (id, payload) = read_frame_timeout(stream, Duration::from_secs(10))
            .await
            .unwrap_or_else(|e| panic!("{who}: waiting for UpdateAdvancements failed: {e}"));
        if id == packets::PLAY_UPDATE_ADVANCEMENTS_S2C_ID {
            assert_eq!(id, 0x85);
            let (v, used) = packets::UpdateAdvancements::decode_body(&payload).unwrap();
            assert_eq!(used, payload.len(), "{who}: 0x85 body must be consumed exactly");
            if pred(&v) {
                return v;
            }
        }
    }
    panic!("{who} never received expected UpdateAdvancements");
}

#[tokio::test]
async fn join_definitions_and_mine_and_death_progress_sync() {
    let dir = std::env::temp_dir().join(format!("mc-p103-adv-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let hub = Arc::new(BroadcastHub::new());
    let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
    let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
    let drops = Arc::new(DropState::new(dir.clone(), DEFAULT_SEED));
    let (tx, _rx) = crossbeam_channel::unbounded::<PlayEvent>();
    let config = NetConfig::new(100, "p103-adv".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_play_events(tx)
        .with_chunk_cache(cache)
        .with_mutable_world(Arc::clone(&mutable))
        .with_drops(Arc::clone(&drops))
        .with_hub(Arc::clone(&hub))
        .with_advancements(true);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (ntx, _nrx) = crossbeam_channel::unbounded::<mc_network::NewConnection>();
    tokio::spawn(async move {
        let _ = mc_network::serve(listener, ntx, config).await;
    });

    let mut a = login_and_join(addr, "AdvA", 2).await;

    // Join 0x85：全量定义自洽（与服务端定义表逐条对 id/parent/requirements）。
    let join = read_advancement_until(&mut a, "A(join)", |v| v.reset).await;
    assert!(join.reset, "join packet must reset client tree");
    assert_eq!(join.added.len(), 1866);
    assert_eq!(join.added.len(), mc_network::advancements::definitions().len());
    assert!(join.removed.is_empty());
    assert!(join.progress.is_empty(), "new player must have no progress yet, got {:?}", join.progress);
    let added_ids: HashSet<&str> = join.added.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(added_ids.len(), 1866, "added ids must be unique");
    let mut frames = (0usize, 0usize, 0usize);
    for def in &join.added {
        if let Some(parent) = &def.parent {
            assert!(added_ids.contains(parent.as_str()), "parent {parent} of {} must be in added set", def.id);
        }
        let table_def = mc_network::advancements::definition(&def.id)
            .unwrap_or_else(|| panic!("wire id {} must exist in definition table", def.id));
        for group in &def.requirements {
            for name in group {
                assert!(
                    table_def.criteria.iter().any(|c| c.name == name.as_str()),
                    "requirement {name} of {} must be a criterion in table",
                    def.id
                );
            }
        }
        if let Some(display) = &def.display {
            assert!(
                mc_registry::item_name(display.icon.item_id as u32).is_some(),
                "icon item id {} of {} must resolve",
                display.icon.item_id,
                def.id
            );
            match display.frame {
                packets::AdvancementFrame::Task => frames.0 += 1,
                packets::AdvancementFrame::Challenge => frames.1 += 1,
                packets::AdvancementFrame::Goal => frames.2 += 1,
            }
        }
    }
    assert_eq!(frames, (91, 25, 10), "frame distribution task/challenge/goal");

    // 挖石：脚下草方块换成石头，真挖 → 圆石掉落拾取入包 → mine_stone 进度。
    let spawn = WorldGen::new(DEFAULT_SEED).spawn_pos();
    let (fx, fy, fz) = (spawn.0 as f64 + 0.5, spawn.1 as f64, spawn.2 as f64 + 0.5);
    let (gx, gy, gz) = (spawn.0, spawn.1 - 1, spawn.2);
    mutable.set(gx, gy, gz, mc_world::STONE_BLOCK_ID);
    send_pos_y(&mut a, fx, fy, fz).await;
    let _ = tokio::time::timeout(
        Duration::from_millis(200),
        read_frame_timeout(&mut a, Duration::from_millis(200)),
    )
    .await;
    let mut body = Vec::new();
    packets::PlayerAction { status: 3, x: gx, y: gy, z: gz, face: 1, sequence: 91 }
        .encode_body(&mut body);
    mc_network::framing::write_packet(&mut a, packets::PLAY_PLAYER_ACTION_C2S_ID, &body)
        .await
        .unwrap();
    let mined = read_advancement_until(&mut a, "A(mine)", |v| {
        v.progress.iter().any(|p| {
            p.id == "minecraft:story/mine_stone"
                && p.criteria.iter().any(|c| c.name == "get_stone" && c.date_ms.is_some())
        })
    })
    .await;
    assert!(!mined.reset, "incremental packet must not reset");
    assert!(mined.added.is_empty(), "incremental packet must carry no definitions");

    // 死一次：置尸体 → 重生按钮 → adventure/root 子进度。
    let conn_a = hub.find_conn_by_name("AdvA").expect("AdvA must be online");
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
    let died = read_advancement_until(&mut a, "A(death)", |v| {
        v.progress.iter().any(|p| {
            p.id == "minecraft:adventure/root"
                && p.criteria.iter().any(|c| c.name == "killed_by_something" && c.date_ms.is_some())
        })
    })
    .await;
    let root = died
        .progress
        .iter()
        .find(|p| p.id == "minecraft:adventure/root")
        .unwrap();
    let killed_something = root
        .criteria
        .iter()
        .find(|c| c.name == "killed_something")
        .unwrap();
    assert_eq!(killed_something.date_ms, None, "player_killed_entity must not be granted by death");

    let _ = std::fs::remove_dir_all(&dir);
}
