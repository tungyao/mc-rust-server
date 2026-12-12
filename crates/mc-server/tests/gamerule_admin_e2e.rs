//! P124 后台 e2e：真实 redb + 真 HTTP 管理端口，覆盖 `POST /api/gamerule`
//! 与玩家命令共用同一 `set_gamerule` 入口、`/api/world` 四条值暴露、
//! 落盘后经 `from_store` 重开恢复。旧 infra_admin_e2e 一字不改（本文件独立
//! 二进制，故 `set_admin_extras` 的 OnceLock 只在此注入一次）。
use mc_network::{BroadcastHub, DropState};
use mc_server::admin::{serve_admin_on, set_admin_extras, AdminState};
use mc_world::gamerules::GameRuleValues;
use mc_world::store::WorldStore;
use mc_world::world_time::WorldTimeState;
use mc_world::MutableWorld;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// 带状态码的 HTTP 往返（400 口径断言需要状态码，故不用断言 200 的旧 helper）。
async fn http_status(admin: std::net::SocketAddr, method: &str, path: &str, body: &str) -> (u16, serde_json::Value) {
    let mut s = TcpStream::connect(admin).await.unwrap();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).await.unwrap();
    let text = String::from_utf8_lossy(&buf).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").expect("http head");
    let status: u16 = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, serde_json::from_str(body).unwrap())
}

fn tmp_dir() -> PathBuf {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    std::env::temp_dir().join(format!("mc-gamerule-admin-e2e-{}-{n}", std::process::id()))
}

#[tokio::test]
async fn p124_admin_gamerule_post_world_exposure_and_persisted_restore() {
    let dir = tmp_dir();
    let _ = std::fs::remove_dir_all(&dir);
    let seed = 777;
    let store = Arc::new(WorldStore::open(&dir, seed).unwrap());
    // 空库（旧档缺四键）：from_store 应整组回原版缺省。
    let world_time = Arc::new(WorldTimeState::from_store(Some(store.as_ref()), seed));
    assert_eq!(world_time.gamerule_values(), GameRuleValues::default());
    set_admin_extras(Some(Arc::clone(&store)), Arc::clone(&world_time), true, 4, true);

    let hub = Arc::new(BroadcastHub::new());
    let mutable = Arc::new(MutableWorld::new(seed));
    let drops = Arc::new(DropState::with_store(dir.clone(), seed, Some(Arc::clone(&store))));
    let state = AdminState {
        hub: Arc::clone(&hub),
        drops: Arc::clone(&drops),
        mutable: Arc::clone(&mutable),
        seed,
        world_dir: dir.clone(),
        view_distance: 2,
    };
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let shutdown = Arc::new(AtomicBool::new(false));
    let sd = Arc::clone(&shutdown);
    std::thread::spawn(move || serve_admin_on(listener, state, sd));

    // GET /api/world 初始暴露四条缺省值 + persisted=true（有真 store）。
    let (status, w) = http_status(addr, "GET", "/api/world", "").await;
    assert_eq!(status, 200);
    assert_eq!(
        w["gamerules"],
        serde_json::json!({
            "doDaylightCycle": true,
            "doWeatherCycle": true,
            "mobGriefing": true,
            "keepInventory": false,
        })
    );
    assert_eq!(w["gamerules_persisted"], true);

    // 错误口径：未知规则 / 非 bool / 坏 json 一律 400，状态不变。
    let (status, v) = http_status(addr, "POST", "/api/gamerule", r#"{"rule":"doFireTick","value":false}"#).await;
    assert_eq!(status, 400);
    assert!(v["error"].as_str().unwrap().contains("Unknown gamerule: doFireTick"), "got {v}");
    let (status, _) = http_status(addr, "POST", "/api/gamerule", r#"{"rule":"keepInventory","value":"yes"}"#).await;
    assert_eq!(status, 400, "non-bool string must be rejected");
    let (status, _) = http_status(addr, "POST", "/api/gamerule", r#"{"rule":"keepInventory","value":1}"#).await;
    assert_eq!(status, 400, "non-bool number must be rejected");
    let (status, _) = http_status(addr, "POST", "/api/gamerule", "{oops").await;
    assert_eq!(status, 400);
    assert_eq!(world_time.gamerule("keepInventory"), Some(false), "rejected posts must not change state");

    // 合法设置三条非缺省：200 + persisted=true；内存、store 与 /api/world 三方一致。
    for (rule, value) in [("keepInventory", true), ("doDaylightCycle", false), ("mobGriefing", false)] {
        let body = format!(r#"{{"rule":"{rule}","value":{value}}}"#);
        let (status, v) = http_status(addr, "POST", "/api/gamerule", &body).await;
        assert_eq!(status, 200, "rule {rule} must set: {v}");
        assert_eq!(v["ok"], true);
        assert_eq!(v["rule"], rule);
        assert_eq!(v["value"], value);
        assert_eq!(v["persisted"], true, "real store must report persisted");
    }
    assert_eq!(
        world_time.gamerule_values(),
        GameRuleValues { do_daylight_cycle: false, do_weather_cycle: true, mob_griefing: false, keep_inventory: true }
    );
    assert_eq!(store.gamerules().unwrap(), world_time.gamerule_values(), "meta keys must be persisted");
    let (_, w) = http_status(addr, "GET", "/api/world", "").await;
    assert_eq!(
        w["gamerules"],
        serde_json::json!({
            "doDaylightCycle": false,
            "doWeatherCycle": true,
            "mobGriefing": false,
            "keepInventory": true,
        })
    );

    // 落盘恢复：以同一 store 新建 `WorldTimeState`（等价重启的 `from_store`
    // 加载路径）读回四条；真文件重开恢复由 mc-world store 单测覆盖。
    let restored = WorldTimeState::from_store(Some(store.as_ref()), seed);
    assert_eq!(restored.gamerule_values(), world_time.gamerule_values());

    // 恢复缺省经同一 POST 入口；内存与落盘同步回原版值（行为回退旧版）。
    for (rule, value) in [("keepInventory", false), ("doDaylightCycle", true), ("mobGriefing", true)] {
        let body = format!(r#"{{"rule":"{rule}","value":{value}}}"#);
        let (status, _) = http_status(addr, "POST", "/api/gamerule", &body).await;
        assert_eq!(status, 200, "rule {rule} must restore");
    }
    assert_eq!(world_time.gamerule_values(), GameRuleValues::default());
    assert_eq!(store.gamerules().unwrap(), GameRuleValues::default());

    shutdown.store(true, std::sync::atomic::Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(20)).await;
    let _ = std::fs::remove_dir_all(&dir);
}
