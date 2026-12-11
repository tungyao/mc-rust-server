//! P25 管理面板端到端：真游戏服（临时端口）+ 真管理服（临时端口）联调。
//! 覆盖 §8.M2（give→客户端即时同步→复核→落盘）与 §8.M3（kick→断开→online 清零、save 落盘）。
//! 旧 e2e（play_stream/play_actions）一个字不动，本文件只追加。
use mc_network::{BroadcastHub, ChunkCache, DropState, NetConfig};
use mc_protocol::packets::{self, Handshake, HandshakeNextState, HANDSHAKE_PACKET_ID};
use mc_server::admin::{serve_admin_on, AdminState};
use mc_world::{MutableWorld, DEFAULT_SEED};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

async fn read_frame(s: &mut TcpStream) -> std::io::Result<(i32, Vec<u8>)> {
    let len = read_varint_async(s).await?;
    let mut buf = vec![0u8; len as usize];
    s.read_exact(&mut buf).await?;
    let (id, n) = mc_protocol::read_varint(&buf).expect("packet id");
    Ok((id, buf[n..].to_vec()))
}

async fn read_varint_async(s: &mut TcpStream) -> std::io::Result<i32> {
    let mut num = 0i32;
    let mut shift = 0u32;
    for _ in 0..5 {
        let mut b = [0u8; 1];
        s.read_exact(&mut b).await?;
        num |= ((b[0] & 0x7F) as i32) << shift;
        if b[0] & 0x80 == 0 {
            return Ok(num);
        }
        shift += 7;
    }
    Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "varint too big"))
}

async fn read_frame_timeout(s: &mut TcpStream, dur: Duration) -> std::io::Result<(i32, Vec<u8>)> {
    tokio::time::timeout(dur, read_frame(s))
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "test read timeout"))?
}

/// 走完 Login + Configuration + Join（radius=2，25 块）+ 开局背包同步，返回 Play 连接。
async fn join(addr: std::net::SocketAddr, name: &str) -> TcpStream {
    let mut s = TcpStream::connect(addr).await.unwrap();
    let hs = Handshake {
        protocol_version: 777,
        server_address: "localhost".to_string(),
        server_port: addr.port(),
        next_state: HandshakeNextState::Login,
    };
    let mut body = Vec::new();
    hs.encode_body(&mut body);
    let mut framed = Vec::new();
    packets::encode_packet(HANDSHAKE_PACKET_ID, &body, &mut framed);
    s.write_all(&framed).await.unwrap();

    let mut b = Vec::new();
    packets::encode_string(name, &mut b);
    b.extend_from_slice(&[0u8; 16]);
    let mut start = Vec::new();
    packets::encode_packet(packets::LOGIN_START_PACKET_ID, &b, &mut start);
    s.write_all(&start).await.unwrap();
    let (id, _) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::LOGIN_SUCCESS_PACKET_ID);
    let mut ack = Vec::new();
    packets::encode_login_acknowledged_packet(&mut ack);
    s.write_all(&ack).await.unwrap();

    let (id, _) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::CONFIG_KNOWN_PACKS_S2C_ID);
    let mut kp = Vec::new();
    packets::encode_config_known_packs_c2s_packet(&packets::ConfigKnownPacks::vanilla(), &mut kp);
    s.write_all(&kp).await.unwrap();
    for _ in 0..32 {
        let (id, _) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
        assert_eq!(id, packets::CONFIG_REGISTRY_DATA_S2C_ID);
    }
    let (id, _) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::CONFIG_UPDATE_TAGS_S2C_ID);
    let (id, _) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::CONFIG_FINISH_S2C_ID);
    let mut fack = Vec::new();
    packets::encode_config_finish_ack_packet(&mut fack);
    s.write_all(&fack).await.unwrap();

    // Join：4 头 + 25 块 + 3 尾，随后 1 个开局背包 Content。
    for _ in 0..(4 + 25 + 3) {
        let _ = read_frame_timeout(&mut s, Duration::from_secs(10)).await.unwrap();
    }
    let (id, _) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID, "join must end with inventory sync");
    s
}

/// 管理 HTTP 裸客户端（`Connection: close`，读到 EOF 即整包）。
async fn http(admin: std::net::SocketAddr, method: &str, path: &str, body: &str) -> (u16, Vec<u8>) {
    let mut s = TcpStream::connect(admin).await.unwrap();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).await.unwrap();
    let text = String::from_utf8_lossy(&buf).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").expect("http response must have a head");
    let status: u16 = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, body.as_bytes().to_vec())
}

fn j(body: &[u8]) -> serde_json::Value {
    serde_json::from_slice(body).unwrap()
}

struct Env {
    game: std::net::SocketAddr,
    admin: std::net::SocketAddr,
    shutdown: Arc<AtomicBool>,
    drops: Arc<DropState>,
    mutable: Arc<MutableWorld>,
    world_dir: std::path::PathBuf,
}

async fn boot() -> Env {
    let seed = DEFAULT_SEED;
    let dir = std::env::temp_dir().join(format!("mc-admin-e2e-{}-{}", std::process::id(), next_tag()));
    let world_dir = dir.join("world");
    let hub = Arc::new(BroadcastHub::new());
    let mutable = Arc::new(MutableWorld::new(seed));
    let cache = Arc::new(ChunkCache::new(seed, 64).with_mutable(Arc::clone(&mutable)));
    let drops = Arc::new(DropState::new(world_dir.clone(), seed));
    let config = NetConfig::new(100, "admin-e2e".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_seed(seed)
        .with_chunk_cache(cache)
        .with_mutable_world(Arc::clone(&mutable))
        .with_drops(Arc::clone(&drops))
        .with_hub(Arc::clone(&hub));
    let gl = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let game = gl.local_addr().unwrap();
    let (tx, _rx) = crossbeam_channel::unbounded();
    tokio::spawn(async move {
        let _ = mc_network::serve(gl, tx, config).await;
    });
    let al = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let admin = al.local_addr().unwrap();
    let shutdown = Arc::new(AtomicBool::new(false));
    let state = AdminState {
        hub,
        drops: Arc::clone(&drops),
        mutable: Arc::clone(&mutable),
        seed,
        world_dir: world_dir.clone(),
        view_distance: 2,
    };
    let sd = Arc::clone(&shutdown);
    std::thread::spawn(move || serve_admin_on(al, state, sd));
    Env { game, admin, shutdown, drops, mutable, world_dir }
}

fn next_tag() -> u64 {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    SEQ.fetch_add(1, Ordering::SeqCst) as u64
}

use std::sync::atomic::AtomicBool;

#[tokio::test]
async fn admin_give_kick_save_flow() {
    let env = boot().await;
    let cobble = mc_registry::item_id("minecraft:cobblestone").unwrap() as i64;
    let mut s = join(env.game, "E2EPlayer").await;

    // M1：online 列表出现该用户（hub 注册在 Join 序列发完后，轮询等它）。
    let mut online = serde_json::Value::Null;
    for _ in 0..50 {
        let (st, b) = http(env.admin, "GET", "/api/online", "").await;
        assert_eq!(st, 200);
        online = j(&b);
        if online["count"] == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(online["count"], 1);
    assert_eq!(online["online"][0]["username"], "E2EPlayer");
    // M1：world 端点字段齐全。
    let (st, b) = http(env.admin, "GET", "/api/world", "").await;
    assert_eq!(st, 200);
    let w = j(&b);
    assert_eq!(w["ok"], true);
    assert_eq!(w["seed"], DEFAULT_SEED);
    assert_eq!(w["online"], 1);
    assert_eq!(w["dirty_chunks"], 0);

    // M2：发 64 个 cobble（背包此前无此物）→ 客户端 <2s 内收到 Content 同步。
    let (st, b) = http(
        env.admin,
        "POST",
        "/api/give",
        r#"{"username":"E2EPlayer","item":"minecraft:cobblestone","count":64}"#,
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(j(&b), serde_json::json!({"ok": true, "leftover": 0, "delivered": true}));
    let mut got = None;
    for _ in 0..40 {
        let (id, payload) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            let (c, _) = packets::SetContainerContent::decode_body(&payload).unwrap();
            if c.slots.iter().any(|sl| sl.item_id as i64 == cobble && sl.count == 64) {
                got = Some(c);
                break;
            }
        }
    }
    let content = got.expect("client must receive the given cobble in <2s without rejoin");
    assert!(content.slots.iter().any(|sl| sl.item_id as i64 == cobble && sl.count == 64));
    // M2：复核端点看到同一终态。
    let (st, b) = http(env.admin, "GET", "/api/inventory?username=E2EPlayer", "").await;
    assert_eq!(st, 200);
    let inv = j(&b);
    assert!(inv["slots"].as_array().unwrap().iter().any(|e| e[1] == cobble && e[2] == 64));
    // M2：未知物品 400、离线用户 400。
    let (st, _) = http(env.admin, "POST", "/api/give", r#"{"username":"E2EPlayer","item":"nope","count":1}"#).await;
    assert_eq!(st, 400);
    let (st, _) = http(env.admin, "POST", "/api/give", r#"{"username":"Ghost","item":"stone","count":1}"#).await;
    assert_eq!(st, 400);

    // M3：落一块方块再 save → 文件 mtime/内容更新（重启不丢由 load_from_dir 语义保证）。
    env.mutable.set(7, 200, 7, mc_world::STONE_BLOCK_ID);
    let (st, b) = http(env.admin, "POST", "/api/save", "").await;
    assert_eq!(st, 200);
    assert_eq!(j(&b)["saved"], true);
    let path = MutableWorld::save_path(&env.world_dir, DEFAULT_SEED);
    assert!(path.exists(), "save must flush overrides to disk");
    let back = MutableWorld::load_from_dir(&env.world_dir, DEFAULT_SEED).unwrap();
    assert_eq!(back.get(7, 200, 7), mc_world::STONE_BLOCK_ID);
    // M3+ P78：broadcast 真发包 → 客户端收到 SystemChat（124，可解）。
    let (st, _) = http(env.admin, "POST", "/api/broadcast", r#"{"text":"hi"}"#).await;
    assert_eq!(st, 200);
    let mut got_chat = None;
    for _ in 0..8 {
        let (id, payload) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_SYSTEM_CHAT_S2C_ID {
            got_chat = Some(packets::SystemChat::decode_body(&payload).unwrap().0);
            break;
        }
    }
    let chat = got_chat.expect("client must receive the broadcast SystemChat");
    assert_eq!((chat.text.as_str(), chat.overlay), ("hi", false));

    // M3：kick → 客户端连接关闭 + online 清零（统一清理路径）。
    let (st, b) = http(env.admin, "POST", "/api/kick", r#"{"username":"E2EPlayer"}"#).await;
    assert_eq!(st, 200);
    assert_eq!(j(&b)["kicked"], true);
    let mut closed = false;
    for _ in 0..25 {
        match read_frame_timeout(&mut s, Duration::from_millis(200)).await {
            Ok(_) => continue,
            Err(_) => {
                closed = true;
                break;
            }
        }
    }
    // 读到 EOF 或超时都再确认一次：连接必须已死（写探测失败即关闭）。
    if !closed {
        closed = s.write_all(&[0u8; 1]).await.is_err()
            || read_frame_timeout(&mut s, Duration::from_secs(3)).await.is_err();
    }
    assert!(closed, "kicked client connection must die");
    let mut gone = false;
    for _ in 0..50 {
        let (st, b) = http(env.admin, "GET", "/api/online", "").await;
        assert_eq!(st, 200);
        if j(&b)["count"] == 0 {
            gone = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(gone, "kicked player must leave the online list");

    env.drops.stop_global_tick();
    env.shutdown.store(true, Ordering::SeqCst);
    let _ = std::fs::remove_dir_all(env.world_dir.parent().unwrap());
}

/// P27：种田套件靠管理面板领取（无合成/无掉落来源）：锄头 + 骨粉 + 苹果都能 give。
#[tokio::test]
async fn admin_give_farming_kit_hoe_bonemeal_apple() {
    let env = boot().await;
    let mut s = join(env.game, "Farmer").await;
    let mut online = serde_json::Value::Null;
    for _ in 0..50 {
        let (st, b) = http(env.admin, "GET", "/api/online", "").await;
        assert_eq!(st, 200);
        online = j(&b);
        if online["count"] == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(online["count"], 1);

    // 短名与全名都接受（`mc_registry::item_id` 双写法）：木锄/骨粉/苹果各发 1 组。
    for (item, id) in [
        ("wooden_hoe", mc_registry::item_id("minecraft:wooden_hoe").unwrap() as i64),
        ("minecraft:bone_meal", mc_registry::item_id("minecraft:bone_meal").unwrap() as i64),
        ("apple", mc_registry::item_id("minecraft:apple").unwrap() as i64),
    ] {
        let (st, b) = http(
            env.admin,
            "POST",
            "/api/give",
            &format!(r#"{{"username":"Farmer","item":"{item}","count":1}}"#),
        )
        .await;
        assert_eq!(st, 200, "give {item} must succeed");
        assert_eq!(j(&b), serde_json::json!({"ok": true, "leftover": 0, "delivered": true}));
        let mut got = false;
        for _ in 0..40 {
            let (pid, payload) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
            if pid == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
                let (c, _) = packets::SetContainerContent::decode_body(&payload).unwrap();
                if c.slots.iter().any(|sl| sl.item_id as i64 == id && sl.count == 1) {
                    got = true;
                    break;
                }
            }
        }
        assert!(got, "client must receive the given {item} without rejoin");
    }
    // 复核端点看到同一终态。
    let (st, b) = http(env.admin, "GET", "/api/inventory?username=Farmer", "").await;
    assert_eq!(st, 200);
    let inv = j(&b);
    for id in [
        mc_registry::item_id("minecraft:wooden_hoe").unwrap() as i64,
        mc_registry::item_id("minecraft:bone_meal").unwrap() as i64,
        mc_registry::item_id("minecraft:apple").unwrap() as i64,
    ] {
        assert!(
            inv["slots"].as_array().unwrap().iter().any(|e| e[1] == id && e[2] == 1),
            "inventory must list item {id}"
        );
    }

    env.shutdown.store(true, Ordering::SeqCst);
    let _ = std::fs::remove_dir_all(env.world_dir.parent().unwrap());
}

// P29: 物品可视化——`/api/items` 200 + 中文字段；give 走新增 `item_id` 字段兼容
//（响应旧字段形状不变）；背包 `slots` 旧字段不变 + `slots_detail` 中文明细。
#[tokio::test]
async fn admin_items_catalog_give_compat_and_inventory_detail() {
    let env = boot().await;
    // items：全量 1658，条目含 id/注册名/中文名/分类。
    let (st, b) = http(env.admin, "GET", "/api/items", "").await;
    assert_eq!(st, 200);
    let v = j(&b);
    assert_eq!(v["ok"], true);
    assert_eq!(v["count"], 1658);
    assert_eq!(v["items"].as_array().unwrap().len(), 1658);
    let dirt_id = mc_registry::item_id("minecraft:dirt").unwrap() as i64;
    let dirt = v["items"].as_array().unwrap().iter().find(|e| e["id"] == dirt_id).unwrap().clone();
    assert_eq!(dirt["name"], "minecraft:dirt");
    assert_eq!(dirt["name_zh"], "泥土");
    assert_eq!(dirt["category"], "方块");
    // 表外回退：注册名原样、分类“其他”。
    let sword_id = mc_registry::item_id("minecraft:diamond_sword").unwrap() as i64;
    let sword = v["items"].as_array().unwrap().iter().find(|e| e["id"] == sword_id).unwrap().clone();
    assert_eq!(sword["name_zh"], "minecraft:diamond_sword");
    assert_eq!(sword["category"], "其他");

    let mut s = join(env.game, "ItemViewer").await;
    let mut online = false;
    for _ in 0..50 {
        let (st, b) = http(env.admin, "GET", "/api/online", "").await;
        assert_eq!(st, 200);
        if j(&b)["count"] == 1 {
            online = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(online);
    // give 新字段：数字 item_id 直发；响应旧字段精确兼容。
    let (st, b) = http(
        env.admin,
        "POST",
        "/api/give",
        &format!(r#"{{"username":"ItemViewer","item_id":{dirt_id},"count":7}}"#),
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(j(&b), serde_json::json!({"ok": true, "leftover": 0, "delivered": true}));
    // 客户端收到同步；复核 slots 旧字段不变 + slots_detail 中文对得上。
    let mut synced = false;
    for _ in 0..40 {
        let (id, payload) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            let (c, _) = packets::SetContainerContent::decode_body(&payload).unwrap();
            if c.slots.iter().any(|sl| sl.item_id as i64 == dirt_id && sl.count == 7) {
                synced = true;
                break;
            }
        }
    }
    assert!(synced);
    let (st, b) = http(env.admin, "GET", "/api/inventory?username=ItemViewer", "").await;
    assert_eq!(st, 200);
    let inv = j(&b);
    assert!(inv["slots"].as_array().unwrap().iter().any(|e| e[1] == dirt_id && e[2] == 7));
    let d = inv["slots_detail"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == dirt_id && e["count"] == 7)
        .expect("detail must carry the given dirt")
        .clone();
    assert_eq!(d["name"], "minecraft:dirt");
    assert_eq!(d["name_zh"], "泥土");
    assert_eq!(d["category"], "方块");

    env.drops.stop_global_tick();
    env.shutdown.store(true, Ordering::SeqCst);
    let _ = std::fs::remove_dir_all(env.world_dir.parent().unwrap());
}

/// P47 后台联动 e2e：工具表/配方表可读、模式与附魔可切换并立即反映到在线表。
#[tokio::test]
async fn admin_tools_recipes_gamemode_and_enchant_flow() {
    let env = boot().await;
    let mut s = join(env.game, "ModePlayer").await;
    let mut online = serde_json::Value::Null;
    for _ in 0..50 {
        let (st, b) = http(env.admin, "GET", "/api/online", "").await;
        assert_eq!(st, 200);
        online = j(&b);
        if online["count"] == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(online["online"][0]["gamemode"], "survival");
    assert_eq!(online["online"][0]["tool_enchant"], "none");

    // 新增只读端点：工具档位/可挖表 + 1185 条配方（P59 全量）+ 会话快照。
    let (st, b) = http(env.admin, "GET", "/api/tools", "").await;
    assert_eq!(st, 200);
    let tools = j(&b);
    assert_eq!(tools["tiers"].as_array().unwrap().len(), 7);
    assert_eq!(tools["tools"].as_array().unwrap().len(), 6);
    assert!(tools["blocks"].as_array().unwrap().len() >= 11);
    let (st, b) = http(env.admin, "GET", "/api/recipes", "").await;
    assert_eq!(st, 200);
    assert_eq!(j(&b)["count"], 1185);
    let (st, b) = http(env.admin, "GET", "/api/craft9", "").await;
    assert_eq!(st, 200);
    assert_eq!(j(&b)["sessions"].as_array().unwrap().len(), 0);

    // 模式切换：在线表旧字段保留，新增 gamemode 立刻变成 creative。
    let (st, b) = http(
        env.admin,
        "POST",
        "/api/gamemode",
        r#"{"username":"ModePlayer","gamemode":"creative"}"#,
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(j(&b)["gamemode"], "creative");
    let (_, b) = http(env.admin, "GET", "/api/online", "").await;
    let online = j(&b);
    assert_eq!(online["online"][0]["username"], "ModePlayer");
    assert_eq!(online["online"][0]["gamemode"], "creative");
    assert!(online["online"][0]["pos"].is_array(), "old fields must remain");

    // P82：切创造后客户端收到 0x41（flags 含 0x04 允许飞 + 0x08 创造）；
    // 切回生存再收 0x41（flags 0x00，飞行位清零）。
    let mut got_creative = false;
    for _ in 0..40 {
        let (id, payload) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_PLAYER_ABILITIES_S2C_ID {
            let (a, used) = packets::PlayerAbilities::decode_body(&payload).unwrap();
            assert_eq!(used, payload.len());
            assert_eq!(a.flags, 0x0D);
            assert_eq!((a.flying_speed, a.field_of_view), (0.05, 0.1));
            got_creative = true;
            break;
        }
    }
    assert!(got_creative, "creative switch must deliver PlayerAbilities 0x41");
    let (st, _) = http(
        env.admin,
        "POST",
        "/api/gamemode",
        r#"{"username":"ModePlayer","gamemode":"survival"}"#,
    )
    .await;
    assert_eq!(st, 200);
    let mut got_survival = false;
    for _ in 0..40 {
        let (id, payload) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_PLAYER_ABILITIES_S2C_ID {
            let (a, used) = packets::PlayerAbilities::decode_body(&payload).unwrap();
            assert_eq!(used, payload.len());
            assert_eq!(a.flags, 0x00);
            got_survival = true;
            break;
        }
    }
    assert!(got_survival, "survival switch must deliver PlayerAbilities 0x41 with flags 0");

    // 附魔开关：响应和在线表同步；再用 /api/give 发放镐子（旧端点不变）。
    let (st, b) = http(
        env.admin,
        "POST",
        "/api/tool-enchant",
        r#"{"username":"ModePlayer","enchant":"fortune"}"#,
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(j(&b)["enchant"], "fortune");
    let (_, b) = http(env.admin, "GET", "/api/online", "").await;
    assert_eq!(j(&b)["online"][0]["tool_enchant"], "fortune");
    let pickaxe = mc_registry::item_id("minecraft:wooden_pickaxe").unwrap() as i64;
    let (st, _) = http(
        env.admin,
        "POST",
        "/api/give",
        &format!(r#"{{"username":"ModePlayer","item_id":{pickaxe},"count":1}}"#),
    )
    .await;
    assert_eq!(st, 200, "existing give endpoint must remain usable");
    let mut synced = false;
    for _ in 0..40 {
        let (id, payload) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            let (c, _) = packets::SetContainerContent::decode_body(&payload).unwrap();
            if c.slots.iter().any(|sl| sl.item_id as i64 == pickaxe && sl.count == 1) {
                synced = true;
                break;
            }
        }
    }
    assert!(synced, "given pickaxe must reach the client immediately");
    env.drops.stop_global_tick();
    env.shutdown.store(true, Ordering::SeqCst);
    let _ = std::fs::remove_dir_all(env.world_dir.parent().unwrap());
}

/// P51：面板按稳定 UUID 发放 / 查背包 / 切模式 / 设附魔 / 踢人（用户名兼容不删）。
#[tokio::test]
async fn admin_uuid_targets_all_player_endpoints() {
    let env = boot().await;
    let name = "UuidAdminUser";
    let uuid = packets::stable_offline_uuid(name).to_string();
    let mut s = join(env.game, name).await;

    let mut online = serde_json::Value::Null;
    for _ in 0..50 {
        let (st, b) = http(env.admin, "GET", "/api/online", "").await;
        assert_eq!(st, 200);
        online = j(&b);
        if online["count"] == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(online["count"], 1);
    assert_eq!(online["online"][0]["uuid"], uuid);
    assert_eq!(online["online"][0]["username"], name);

    // give by uuid → 客户端立刻收到 Content 同步。
    let dirt = mc_registry::item_id("minecraft:dirt").unwrap() as i64;
    let (st, b) = http(
        env.admin,
        "POST",
        "/api/give",
        &format!(r#"{{"uuid":"{uuid}","item":"minecraft:dirt","count":7}}"#),
    )
    .await;
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&b));
    let mut got = false;
    for _ in 0..40 {
        let (id, payload) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            let (c, _) = packets::SetContainerContent::decode_body(&payload).unwrap();
            if c.slots.iter().any(|sl| sl.item_id as i64 == dirt && sl.count == 7) {
                got = true;
                break;
            }
        }
    }
    assert!(got, "uuid give must reach the client immediately");
    // inventory by uuid 复核同一终态。
    let (st, b) = http(env.admin, "GET", &format!("/api/inventory?uuid={uuid}"), "").await;
    assert_eq!(st, 200);
    let inv = j(&b);
    assert_eq!(inv["username"], name);
    assert!(inv["slots"].as_array().unwrap().iter().any(|e| e[1] == dirt && e[2] == 7));

    // gamemode / tool-enchant by uuid：在线快照跟随变化。
    let (st, _) = http(
        env.admin,
        "POST",
        "/api/gamemode",
        &format!(r#"{{"uuid":"{uuid}","gamemode":"creative"}}"#),
    )
    .await;
    assert_eq!(st, 200);
    let (st, _) = http(
        env.admin,
        "POST",
        "/api/tool-enchant",
        &format!(r#"{{"uuid":"{uuid}","enchant":"fortune"}}"#),
    )
    .await;
    assert_eq!(st, 200);
    let (_, b) = http(env.admin, "GET", "/api/online", "").await;
    let online = j(&b);
    assert_eq!(online["online"][0]["gamemode"], "creative");
    assert_eq!(online["online"][0]["tool_enchant"], "fortune");
    // 未知 uuid 400（不误伤旧字段）。
    let (st, _) = http(
        env.admin,
        "POST",
        "/api/gamemode",
        r#"{"uuid":"00000000-0000-0000-0000-000000000000","gamemode":"survival"}"#,
    )
    .await;
    assert_eq!(st, 400);

    // kick by uuid → 客户端断开、在线清零。
    let (st, b) = http(env.admin, "POST", "/api/kick", &format!(r#"{{"uuid":"{uuid}"}}"#)).await;
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&b));
    assert_eq!(j(&b)["kicked"], true);
    let mut gone = false;
    for _ in 0..50 {
        let (st, b) = http(env.admin, "GET", "/api/online", "").await;
        assert_eq!(st, 200);
        if j(&b)["count"] == 0 {
            gone = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(gone, "uuid kick must remove the player from online");
    drop(s);

    env.drops.stop_global_tick();
    env.shutdown.store(true, Ordering::SeqCst);
    let _ = std::fs::remove_dir_all(env.world_dir.parent().unwrap());
}

/// P85：后台 Tab/队伍端点真链路（真游戏服 + 真管理服）：join 后 POST /api/tab 改文案 → 客户端
/// 收到 0x7D（渲染后文案可解）；POST /api/teams 建队 + /api/teams/members 加人 → 客户端收到
/// Create + AddPlayers（均可解）。boot 的 NetConfig 未开 tab 开关，Join 流干净，
/// join 之后的首批 hub 包即本测试触发的端点广播，顺序确定。
#[tokio::test]
async fn admin_tab_and_teams_endpoints_deliver_to_live_client() {
    let env = boot().await;
    let mut s = join(env.game, "TabPlayer").await;

    // Tab：改文案 → 客户端收到 0x7D（header 原文 + footer 已渲染在线数 1）。
    let (st, b) = http(env.admin, "POST", "/api/tab", r#"{"header":"Hola","footer":"F {online}"}"#).await;
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&b));
    assert_eq!(j(&b)["sent"], 1);
    let (id, payload) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_TAB_LIST_S2C_ID);
    assert_eq!(id, 0x7D);
    let (tab, used) = packets::TabList::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len());
    assert_eq!((tab.header.as_str(), tab.footer.as_str()), ("Hola", "F 1"));

    // 建队 red（color 红 12 + 初始队员 TabPlayer）→ 客户端收到 Create。
    let (st, b) = http(
        env.admin,
        "POST",
        "/api/teams",
        r#"{"name":"red","display_name":"Red","color":12,"members":["TabPlayer"]}"#,
    )
    .await;
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&b));
    let (id, payload) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_SET_PLAYER_TEAM_S2C_ID);
    assert_eq!(id, 0x6F);
    let (team, used) = packets::PlayerTeam::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len());
    assert_eq!(team.method, packets::TeamMethod::Create);
    assert_eq!(team.team_name, "red");
    assert_eq!(team.players, vec!["TabPlayer".to_string()]);
    assert_eq!(team.info.unwrap().color, Some(12));

    // 加队员 Ghost（离线名也可进队，vanilla 口径不校验在线）→ 客户端收到 AddPlayers。
    let (st, _) = http(env.admin, "POST", "/api/teams/members", r#"{"team":"red","player":"Ghost","action":"add"}"#).await;
    assert_eq!(st, 200);
    let (id, payload) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, 0x6F);
    let (team, _) = packets::PlayerTeam::decode_body(&payload).unwrap();
    assert_eq!(team.method, packets::TeamMethod::AddPlayers);
    assert_eq!((team.team_name.as_str(), team.players), ("red", vec!["Ghost".to_string()]));

    // GET 复核终态。
    let (st, b) = http(env.admin, "GET", "/api/teams", "").await;
    assert_eq!(st, 200);
    assert_eq!(j(&b)["count"], 2);

    env.drops.stop_global_tick();
    env.shutdown.store(true, Ordering::SeqCst);
    let _ = std::fs::remove_dir_all(env.world_dir.parent().unwrap());
}

/// P86：后台记分板端点真链路（真游戏服 + 真管理服）：join 后 POST 建榜/设槽/设分 → 客户端
/// 收到 0x6C + 0x64 + 0x70（均可解）；GET 复核终态。boot 的 NetConfig 未开记分板开关，
/// Join 流干净，join 之后的首批 hub 包即本测试触发的端点广播，顺序确定。
#[tokio::test]
async fn admin_scoreboard_endpoints_deliver_to_live_client() {
    let env = boot().await;
    let mut s = join(env.game, "ScorePlayer").await;

    // 建榜 obj（display Board）→ 客户端收到 Create。
    let (st, b) = http(env.admin, "POST", "/api/scoreboard/objectives", r#"{"name":"obj","display_name":"Board"}"#).await;
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&b));
    assert_eq!(j(&b)["sent"], 1);
    let (id, payload) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_SET_OBJECTIVE_S2C_ID);
    assert_eq!(id, 0x6C);
    let (obj, used) = packets::SetObjective::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len());
    assert_eq!(obj.mode, packets::ObjectiveMode::Add);
    assert_eq!(obj.objective_name, "obj");
    assert_eq!(obj.info.unwrap().display_name, "Board");

    // 设槽 sidebar → 客户端收到 DisplayObjective（display 上屏可解）。
    let (st, _) = http(env.admin, "POST", "/api/scoreboard/display", r#"{"slot":1,"objective":"obj"}"#).await;
    assert_eq!(st, 200);
    let (id, payload) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_SET_DISPLAY_OBJECTIVE_S2C_ID);
    assert_eq!(id, 0x64);
    let (disp, used) = packets::DisplayObjective::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len());
    assert_eq!((disp.slot, disp.objective_name.as_str()), (1, "obj"));

    // 设分 ScorePlayer=7 → 客户端收到 UpdateScore。
    let (st, _) = http(env.admin, "POST", "/api/scoreboard/scores", r#"{"objective":"obj","player":"ScorePlayer","value":7}"#).await;
    assert_eq!(st, 200);
    let (id, payload) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_SET_SCORE_S2C_ID);
    assert_eq!(id, 0x70);
    let (sc, used) = packets::UpdateScore::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len());
    assert_eq!((sc.entity_name.as_str(), sc.value), ("ScorePlayer", 7));

    // P110 删分：POST reset → 客户端收到 ResetScore（0x50，可解）。
    let (st, _) = http(env.admin, "POST", "/api/scoreboard/scores/reset", r#"{"objective":"obj","player":"ScorePlayer"}"#).await;
    assert_eq!(st, 200);
    let (id, payload) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_RESET_SCORE_S2C_ID);
    assert_eq!(id, 0x50);
    let (rs, used) = packets::ResetScore::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len());
    assert_eq!((rs.entity_name.as_str(), rs.objective_name.as_deref()), ("ScorePlayer", Some("obj")));

    // GET 复核终态（分已清空，榜/槽仍在）。
    let (st, b) = http(env.admin, "GET", "/api/scoreboard", "").await;
    assert_eq!(st, 200);
    assert_eq!(j(&b)["count"], 1);
    assert_eq!(j(&b)["objectives"][0]["name"], "obj");
    assert_eq!(j(&b)["objectives"][0]["scores"], serde_json::json!([]));
    assert_eq!(j(&b)["displays"][0]["slot"], 1);

    env.drops.stop_global_tick();
    env.shutdown.store(true, Ordering::SeqCst);
    let _ = std::fs::remove_dir_all(env.world_dir.parent().unwrap());
}

/// P88：后台音效/粒子端点真链路（真游戏服 + 真管理服）：join 后 POST 手动音效
/// → 客户端收到 SoundEffect（0x77，可解）；POST 手动粒子 → 收到 LevelParticles
///（0x30，可解）。boot 的 NetConfig 未开 sound_particles 开关，Join 流干净；
/// 后台走 hub 直发，不受 net 开关影响（与 P85/P86 同形）。
#[tokio::test]
async fn admin_effects_endpoints_deliver_to_live_client() {
    let env = boot().await;
    let mut s = join(env.game, "FxPlayer").await;
    let spawn = mc_world::WorldGen::new(DEFAULT_SEED).spawn_pos();

    // 手动音效（内联名 + 默认分类 Players）：sent=1，本连接收到 0x77。
    let (st, b) = http(
        env.admin,
        "POST",
        "/api/effects/sound",
        &format!(
            r#"{{"sound":"minecraft:entity.player.levelup","x":{},"y":{},"z":{}}}"#,
            spawn.0 as f64 + 0.5,
            spawn.1 as f64,
            spawn.2 as f64 + 0.5
        ),
    )
    .await;
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&b));
    assert_eq!(j(&b)["sent"], 1);
    let (id, payload) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_SOUND_EFFECT_S2C_ID);
    assert_eq!(id, 0x77);
    let (v, used) = packets::SoundEffect::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len());
    assert_eq!(
        v.sound,
        packets::SoundEventRef::Direct {
            name: "minecraft:entity.player.levelup".into(),
            fixed_range: None
        }
    );
    assert_eq!(v.category, packets::SoundCategory::Players);

    // 手动粒子（block + blockstate=石头）：收到 0x30，data 回 state。
    let (st, b) = http(
        env.admin,
        "POST",
        "/api/effects/particles",
        &format!(
            r#"{{"particle":1,"blockstate":1,"count":5,"x":{},"y":{},"z":{}}}"#,
            spawn.0, spawn.1, spawn.2
        ),
    )
    .await;
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&b));
    assert_eq!(j(&b)["sent"], 1);
    let (id, payload) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_LEVEL_PARTICLES_S2C_ID);
    assert_eq!(id, 0x30);
    let (p, used) = packets::LevelParticles::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len());
    assert_eq!(p.particle_id, packets::PARTICLE_BLOCK);
    assert_eq!(p.data, packets::ParticleData::BlockState { state: 1 });
    assert_eq!(p.count, 5);

    // 400 口径：未知粒子 id。
    let (st, _) =
        http(env.admin, "POST", "/api/effects/particles", r#"{"particle":999,"x":0,"y":64,"z":0}"#)
            .await;
    assert_eq!(st, 400);

    // P110 手动爆炸：全服广播 0x24（可解，粒子=explosion_emitter）。
    let (st, b) = http(
        env.admin,
        "POST",
        "/api/effects/explode",
        &format!(
            r#"{{"x":{},"y":{},"z":{},"radius":5.0}}"#,
            spawn.0, spawn.1, spawn.2
        ),
    )
    .await;
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&b));
    assert_eq!(j(&b)["sent"], 1);
    let (id, payload) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
    assert_eq!(id, packets::PLAY_EXPLODE_S2C_ID);
    assert_eq!(id, 0x24);
    let (ex, used) = packets::Explode::decode_body(&payload).unwrap();
    assert_eq!(used, payload.len());
    assert_eq!(ex.radius, 5.0);
    assert_eq!(ex.particle, packets::PARTICLE_EXPLOSION_EMITTER);
    assert_eq!(ex.knockback, None);
    // 400 口径：负半径。
    let (st, _) = http(
        env.admin,
        "POST",
        "/api/effects/explode",
        r#"{"x":0,"y":64,"z":0,"radius":-1}"#,
    )
    .await;
    assert_eq!(st, 400);

    env.drops.stop_global_tick();
    env.shutdown.store(true, Ordering::SeqCst);
    let _ = std::fs::remove_dir_all(env.world_dir.parent().unwrap());
}

/// P106：`POST /api/enchant` 给背包物品写真附魔组件，并给在线连接补发 window-0 全量。
#[tokio::test]
async fn admin_enchant_writes_components_and_syncs_inventory() {
    let env = boot().await;
    let mut s = join(env.game, "E2EEnchanter").await;
    for _ in 0..50 {
        let (_, b) = http(env.admin, "GET", "/api/online", "").await;
        if j(&b)["count"] == 1 { break; }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let pick = mc_registry::item_id("minecraft:iron_pickaxe").unwrap() as i64;
    let (st, b) = http(
        env.admin, "POST", "/api/give",
        r#"{"username":"E2EEnchanter","item":"minecraft:iron_pickaxe","count":1}"#,
    ).await;
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&b));
    // give 已补发一次全量：先排掉，再读本端点补发的那次。
    let (_, b) = http(env.admin, "GET", "/api/inventory?username=E2EEnchanter", "").await;
    let slots = j(&b)["slots"].as_array().unwrap().clone();
    let slot = slots.iter()
        .find(|e| e[1].as_i64() == Some(pick))
        .expect("pickaxe in inventory")[0].as_i64().unwrap() as usize;
    let (st, b) = http(
        env.admin, "POST", "/api/enchant",
        &format!(r#"{{"username":"E2EEnchanter","slot":{slot},"enchant":"fortune","level":2}}"#),
    ).await;
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&b));
    let body = j(&b);
    assert_eq!(body["holder"], mc_world::enchanting::FORTUNE_HOLDER);
    assert_eq!(body["glint"], true);
    assert_eq!(body["delivered"], true);
    let mut saw_component = false;
    for _ in 0..20 {
        let (id, payload) = read_frame_timeout(&mut s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            let c = packets::SetContainerContent::decode_body(&payload).unwrap().0;
            if c.window_id == 0 && c.slots.get(slot).map(|s| s.enchantments().is_some()).unwrap_or(false) {
                assert_eq!(c.slots[slot].glint(), Some(true));
                assert_eq!(c.slots[slot].enchantments(), Some(vec![(mc_world::enchanting::FORTUNE_HOLDER, 2)]));
                saw_component = true;
                break;
            }
        }
    }
    assert!(saw_component, "admin enchant must push window-0 content with components");
    env.drops.stop_global_tick();
    env.shutdown.store(true, Ordering::SeqCst);
    let _ = std::fs::remove_dir_all(env.world_dir.parent().unwrap());
}

/// P116：`GET /api/advancements` 真链路（真游戏服 + 真管理服）。
/// 无参回定义总数 1866；经 P103 的 `grant_advancement`（各触发路径的唯一写入口）
/// 落一条进度后，按 username 与 uuid 均可查到该真相源条目；未知玩家与空参数 400。
#[tokio::test]
async fn admin_advancements_query_progress_and_unknown() {
    let env = boot().await;
    let _s = join(env.game, "AdvE2EPlayer").await;

    let mut conn_id = 0u64;
    let mut uuid = String::new();
    for _ in 0..50 {
        let (st, b) = http(env.admin, "GET", "/api/online", "").await;
        assert_eq!(st, 200);
        let online = j(&b);
        if online["count"] == 1 {
            conn_id = online["online"][0]["conn_id"].as_u64().unwrap();
            uuid = online["online"][0]["uuid"].as_str().unwrap().to_string();
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_ne!(conn_id, 0);
    assert!(!uuid.is_empty());

    // 无参：定义规模（P103 静态表），不依赖任何玩家记录。
    let (st, b) = http(env.admin, "GET", "/api/advancements", "").await;
    assert_eq!(st, 200);
    let v = j(&b);
    assert_eq!(v["ok"], true);
    assert_eq!(v["definition_count"], 1866);

    // P103 触发写入口落一条进度（背包/放置/死亡触发最终都走它）。
    assert!(env.drops.grant_advancement(
        conn_id,
        "minecraft:story/root",
        "crafting_table",
        1_700_000_000_000,
    ));

    for q in [
        "/api/advancements?username=AdvE2EPlayer".to_string(),
        format!("/api/advancements?uuid={uuid}"),
    ] {
        let (st, b) = http(env.admin, "GET", &q, "").await;
        assert_eq!(st, 200, "{q}: {}", String::from_utf8_lossy(&b));
        let v = j(&b);
        assert_eq!(v["definition_count"], 1866);
        assert_eq!(v["online"], true);
        assert_eq!(v["progressed_count"], 1);
        assert_eq!(v["unlocked_count"], 1);
        assert_eq!(v["criteria_granted"], 1);
        let row = v["advancements"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == "minecraft:story/root")
            .expect("granted advancement must be listed");
        assert_eq!(row["criteria"][0]["name"], "crafting_table");
        assert_eq!(row["criteria"][0]["date_ms"], 1_700_000_000_000i64);
    }

    // 无此人 / 空参数：400 口径（与既有按玩家端点一致）。
    let (st, _) = http(env.admin, "GET", "/api/advancements?username=GhostPlayer", "").await;
    assert_eq!(st, 400);
    let (st, _) = http(env.admin, "GET", "/api/advancements?uuid=", "").await;
    assert_eq!(st, 400);

    env.drops.stop_global_tick();
    env.shutdown.store(true, Ordering::SeqCst);
    let _ = std::fs::remove_dir_all(env.world_dir.parent().unwrap());
}

/// P116：`POST /api/mob-spawn {category:"villager"}` 真链路：生成入池后
/// `/api/mobs` 列为 villager、`/api/trades` 可见、`/api/trade-open` 可开窗
/// （真服 ticker drain + 真管理服）。boot 的 NetConfig 未开生物/交易开关，
/// join 后在同一 drops 上打开（生产 main 启动期注入同款）。
#[tokio::test]
async fn admin_mob_spawn_villager_lists_and_opens_trade() {
    let env = boot().await;
    let _s = join(env.game, "VillagerTrader").await;
    for _ in 0..50 {
        let (_, b) = http(env.admin, "GET", "/api/online", "").await;
        if j(&b)["count"] == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    env.drops.set_mobs_enabled(true);
    env.drops.set_trading_enabled(true);

    // 400 口径：不带 category 的村民请求走被动语义、类别配错类型、未知类别。
    for body in [
        r#"{"type":"villager"}"#,
        r#"{"type":"pig","category":"villager"}"#,
        r#"{"type":"villager","category":"weird"}"#,
    ] {
        let (st, _) = http(env.admin, "POST", "/api/mob-spawn", body).await;
        assert_eq!(st, 400, "body {body} must be rejected");
    }

    let (st, b) = http(
        env.admin,
        "POST",
        "/api/mob-spawn",
        r#"{"type":"minecraft:villager","category":"villager","near":"VillagerTrader"}"#,
    )
    .await;
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&b));
    let v = j(&b);
    assert_eq!(v["queued"], true);
    assert_eq!(v["category"], "villager");
    assert_eq!(v["type"], "villager");

    // 全服 ticker drain 后进池：/api/mobs 列出 villager。
    let mut villager_id = None;
    for _ in 0..50 {
        let (st, b) = http(env.admin, "GET", "/api/mobs", "").await;
        assert_eq!(st, 200);
        let list = j(&b);
        if let Some(m) = list["mobs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["type"] == "villager")
        {
            assert_eq!(m["category"], "villager");
            villager_id = Some(m["id"].as_i64().unwrap());
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let villager_id = villager_id.expect("spawned villager must enter the pool via ticker drain");

    // 交易卡可见同一实体（5 条 offers）。
    let (st, b) = http(env.admin, "GET", "/api/trades", "").await;
    assert_eq!(st, 200);
    let trades = j(&b);
    let villager = trades["villagers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == villager_id)
        .expect("spawned villager must be listed by /api/trades");
    assert_eq!(villager["offers"].as_array().unwrap().len(), 5);

    // 开交易窗：只入队，200 queued。
    let (st, b) = http(
        env.admin,
        "POST",
        "/api/trade-open",
        &format!(r#"{{"username":"VillagerTrader","entity_id":{villager_id}}}"#),
    )
    .await;
    assert_eq!(st, 200, "{}", String::from_utf8_lossy(&b));
    assert_eq!(j(&b)["queued"], true);

    env.drops.stop_global_tick();
    env.shutdown.store(true, Ordering::SeqCst);
    let _ = std::fs::remove_dir_all(env.world_dir.parent().unwrap());
}
