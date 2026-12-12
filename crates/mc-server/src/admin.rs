//! admin: P25 后台管理面板 HTTP 服务，只兼容 26.3/777。
//!
//! 挂法（计划 §5.1）：独立 `std::thread`（名 `mc-admin`）+ 阻塞式 `std::net::TcpListener`，
//! 与 25565 游戏端口完全分离，默认只听回环（`server.toml` 的 `admin_bind`）。
//! 只支持 `GET/POST` + 路径 + `Content-Length` + JSON 体；无鉴权（风险见计划 §6.1）。
//!
//! 并发守则（计划 §5.3/§6.2）：管理线程只碰三把锁的短临界区（内存拷贝 + 组包），
//! 持锁期间不碰网络/磁盘；`hub.snapshot` 先快照、丢锁后再 `unicast`；
//! `save_to_dir` 调用时调用方不持任何锁。
//!
//! M3 范围（计划 §6.4 fallback）：`clientbound.play/disconnect` 尚无 S2C 编码器
//! （包 ID 虽在数据表里，包体 NBT 无抓包真值），不许猜字节——
//! - 踢人走"admin 指令通道"备选：`BroadcastHub::kick` 经 outbox 发踢人信号，
//!   `play_loop` 下个节拍主动退出，走与断线一致的清理路径（无需踢出包）；
//! - P78 广播已落地：`system_chat` S2C 编码器见 `mc-protocol/src/packets/play_chat.rs`
//!   （包 ID 124 + 无名 NBT component + overlay，Pumpkin 源码 + 数据表 + wiki 三方确认；
//!   刻意不用 PlayerChatMessage，见该文件头注释）。`/api/broadcast` 与 `/api/say` 同 handler
//!   真发包；进服/退服公告由 net 侧 `chat_broadcast` 开关控制（生产开）。
//! - P97 玩家聊天已落地（路径 B）：C2S `chat` 经 SystemChat 全服广播
//!   （见 `mc-protocol/src/packets/play_player_chat.rs` 文件头）；玩家聊天
//!   与 `/api/say` 同入 hub 的内存环形日志，`GET /api/chatlog` 直出。
//! - P79 天气已落地：`game_event` 0x27 S2C 见 `mc-protocol/src/packets/play_chunk.rs`
//!   （`GameEvent`：u8 reason + f32 BE，reason 1/2/7/8，Pumpkin 源码确认）。
//!   `/api/weather` 设置状态后真发包（全服 `broadcast_all` 口径，不按视距过滤）；
//!   天气到期回晴由 net 侧唯一 50ms ticker 广播；进服按当前天气直补（仅非晴，见 login.rs）。

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::Duration;

use serde::Deserialize;

use crate::admin_items;

/// P52：`/api/world` 只读展示的 socket 归属（启动期由 main 设置一次）。
/// 用 OnceLock 而非 AdminState 新字段：保持既有测试的结构体字面量与 API 形状不变。
static SOCKET_MODE: std::sync::OnceLock<mc_network::SocketMode> = std::sync::OnceLock::new();

/// main 在完成配置解析后调用；重复调用只保留第一次（启动期唯一）。
pub fn set_socket_mode(mode: mc_network::SocketMode) {
    let _ = SOCKET_MODE.set(mode);
}

fn socket_mode() -> mc_network::SocketMode {
    SOCKET_MODE.get().copied().unwrap_or(mc_network::SocketMode::Net)
}

/// P55 B6：工作台 GUI 已写死常开（基本功能，不再是配置）。
/// 右键工作台恒发 Open Screen；菜单恒为 12（真机已校准）。

/// P54 后台联动：四项能力共享的启动期注入（与 P52 `SOCKET_MODE` 同口径，
/// 不给 `AdminState` 加字段，避免破坏穷举字面量的 550 个旧测试）。
#[derive(Debug, Clone)]
pub struct AdminExtras {
    pub store: Option<Arc<mc_world::store::WorldStore>>,
    pub world_time: Arc<mc_world::world_time::WorldTimeState>,
    pub journal_trim: bool,
    pub journal_keep: Arc<AtomicU64>,
    pub craft_persist: bool,
}

static ADMIN_EXTRAS: OnceLock<AdminExtras> = OnceLock::new();

/// main 在启动期调用一次；重复调用保留第一次（与 socket_mode 一致）。
pub fn set_admin_extras(
    store: Option<Arc<mc_world::store::WorldStore>>,
    world_time: Arc<mc_world::world_time::WorldTimeState>,
    journal_trim: bool,
    journal_keep: u64,
    craft_persist: bool,
) {
    let _ = ADMIN_EXTRAS.set(AdminExtras {
        store,
        world_time,
        journal_trim,
        journal_keep: Arc::new(AtomicU64::new(journal_keep)),
        craft_persist,
    });
}

/// 未注入时给出无 store/默认时间的只读兜底（旧 admin 单测零改动）。
fn extras() -> AdminExtras {
    ADMIN_EXTRAS.get().cloned().unwrap_or_else(|| AdminExtras {
        store: None,
        world_time: Arc::new(mc_world::world_time::WorldTimeState::default()),
        journal_trim: false,
        journal_keep: Arc::new(AtomicU64::new(mc_network::DEFAULT_JOURNAL_KEEP)),
        craft_persist: false,
    })
}

/// 管理线程共享状态（与游戏线程共享的 `Arc`，`main.rs` 组装）。
#[derive(Debug, Clone)]
pub struct AdminState {
    pub hub: Arc<mc_network::BroadcastHub>,
    pub drops: Arc<mc_network::DropState>,
    pub mutable: Arc<mc_world::MutableWorld>,
    pub seed: i64,
    pub world_dir: PathBuf,
    pub view_distance: i32,
}

/// 发物品数量上限：单次最多 10 组（64×10，按 64/栈自动拆多槽）。
pub const GIVE_MAX_COUNT: i32 = 640;

/// HTTP 响应（`route` 纯构造，`serve` 只负责写出）。
pub struct AdminResponse {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl AdminResponse {
    pub(crate) fn json(status: u16, value: serde_json::Value) -> Self {
        Self { status, content_type: "application/json", body: value.to_string().into_bytes() }
    }

    pub(crate) fn err(status: u16, msg: impl Into<String>) -> Self {
        Self::json(status, serde_json::json!({"ok": false, "error": msg.into()}))
    }

    /// 已序列化的缓存体直接透传（P29 `/api/items` 约几十 KB，只生成一次）。
    fn raw(status: u16, body: Vec<u8>) -> Self {
        Self { status, content_type: "application/json", body }
    }

    fn html(body: &'static str) -> Self {
        Self { status: 200, content_type: "text/html; charset=utf-8", body: body.as_bytes().to_vec() }
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        _ => "Error",
    }
}

fn write_response(stream: &mut TcpStream, resp: &AdminResponse) {
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        resp.status,
        reason(resp.status),
        resp.content_type,
        resp.body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&resp.body);
    let _ = stream.flush();
}

/// 解析后的最小 HTTP 请求（只取路由/查询/体）。
pub struct HttpRequest {
    pub method: String,
    pub path: String,
    pub query: String,
    pub body: Vec<u8>,
}

fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4)
}

/// 纯函数：解析请求头（首行 + `Content-Length`），返回 (方法, 路径, 查询串, 体长)。
fn parse_head(head: &str) -> Result<(String, String, String, usize), String> {
    let mut lines = head.split("\r\n");
    let first = lines.next().ok_or("empty request")?;
    let mut parts = first.split_whitespace();
    let method = parts.next().ok_or("no method")?.to_string();
    let target = parts.next().ok_or("no target")?.to_string();
    if parts.next().is_none() {
        return Err("no version".to_string());
    }
    if method != "GET" && method != "POST" {
        return Err(format!("unsupported method: {method}"));
    }
    let (path, query) = match target.find('?') {
        Some(i) => (target[..i].to_string(), target[i + 1..].to_string()),
        None => (target, String::new()),
    };
    let mut content_len = 0usize;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some(v) = line.split_once(':') {
            if v.0.trim().eq_ignore_ascii_case("content-length") {
                content_len = v.1.trim().parse().map_err(|_| "bad content-length")?;
            }
        }
    }
    Ok((method, path, query, content_len))
}

fn read_http_request(stream: &mut TcpStream) -> Result<HttpRequest, String> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    loop {
        if buf.len() > 65536 {
            return Err("head too large".to_string());
        }
        let n = stream.read(&mut tmp).map_err(|e| format!("read: {e}"))?;
        if n == 0 {
            return Err("eof".to_string());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(hend) = find_head_end(&buf) {
            let head = std::str::from_utf8(&buf[..hend]).map_err(|_| "bad utf8".to_string())?;
            let (method, path, query, content_len) = parse_head(head)?;
            if content_len > 1024 * 1024 {
                return Err("body too large".to_string());
            }
            while buf.len() < hend + content_len {
                let n = stream.read(&mut tmp).map_err(|e| format!("read body: {e}"))?;
                if n == 0 {
                    return Err("eof in body".to_string());
                }
                buf.extend_from_slice(&tmp[..n]);
                if buf.len() > hend + 1024 * 1024 {
                    return Err("body too large".to_string());
                }
            }
            let body = buf[hend..hend + content_len].to_vec();
            return Ok(HttpRequest { method, path, query, body });
        }
    }
}

/// 最小 query/百分号解码（用户名只含 `[A-Za-z0-9_]`，解码是兜底）。
fn pct_decode(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        if b[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(b[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        if k == key {
            Some(pct_decode(v))
        } else {
            None
        }
    })
}

/// 由 `username`（精确匹配，大小写敏感）/ `conn_id` / `uuid`（P51，大小写无关）
/// 解析在线连接。三者按 uuid → username → conn_id 优先级，旧字段一个不删。
/// 先快照后丢锁（计划 §6.2），返回 `(conn_id, username)`。
pub(crate) fn resolve_conn(
    state: &AdminState,
    username: Option<&str>,
    conn_id: Option<u64>,
    uuid: Option<&str>,
) -> Result<(u64, String), String> {
    let snapshot_name = |c: u64| {
        state
            .hub
            .snapshot()
            .into_iter()
            .find(|e| e.conn_id == c)
            .map(|e| e.username)
            .unwrap_or_default()
    };
    if let Some(u) = uuid {
        if u.trim().is_empty() {
            return Err("uuid must not be empty".to_string());
        }
        match state.hub.find_conn_by_uuid(u) {
            Some(c) => Ok((c, snapshot_name(c))),
            None => Err(format!("offline uuid: {u}")),
        }
    } else if let Some(name) = username {
        if name.is_empty() {
            return Err("username must not be empty".to_string());
        }
        match state.hub.find_conn_by_name(name) {
            Some(c) => Ok((c, name.to_string())),
            None => Err(format!("offline: {name}")),
        }
    } else if let Some(c) = conn_id {
        if !state.hub.contains(c) {
            return Err(format!("offline conn {c}"));
        }
        Ok((c, snapshot_name(c)))
    } else {
        Err("uuid, username or conn_id required".to_string())
    }
}

/// 物品名（`minecraft:xxx` 或短名）或数字 id → 数字 id；未知拒绝（不静默回退）。
fn resolve_item(s: &str) -> Result<i32, String> {
    let t = s.trim();
    if t.is_empty() {
        return Err("item required".to_string());
    }
    if let Ok(n) = t.parse::<i32>() {
        if n > 0 && mc_registry::item_name(n as u32).is_some() {
            return Ok(n);
        }
        return Err(format!("unknown item: {s}"));
    }
    match mc_registry::item_id(t) {
        Some(id) => Ok(id as i32),
        None => Err(format!("unknown item: {s}")),
    }
}

#[derive(Debug, Deserialize)]
struct GiveReq {
    username: Option<String>,
    conn_id: Option<u64>,
    /// P51：稳定 UUID（与 username/conn_id 二选一，优先）。
    uuid: Option<String>,
    item: Option<String>,
    /// P29 新增：数字 id 直发（与 `item` 二选一，`item` 优先；旧字段不动）。
    item_id: Option<i32>,
    count: Option<i32>,
    /// P104：`survival`（默认，旧行为）或 `creative`（写入 9 格创造快捷栏）。
    #[serde(default)]
    target: Option<String>,
}

#[derive(Debug, Deserialize)]
struct KickReq {
    username: Option<String>,
    conn_id: Option<u64>,
    uuid: Option<String>,
}

/// P47：工具附魔开关（`none` / `fortune` / `silk_touch`），按连接设置，仅当前会话。
/// P47 游戏模式切换请求（username 或 conn_id + survival|creative）。
/// P82：切换成功后经 `mc_network::apply_gamemode` 联动真发 0x41（创造 `0x0D` /
/// 生存 `0x00`）；模式内存先生效，投递只影响即时显示。
#[derive(Debug, Deserialize)]
struct GamemodeReq {
    username: Option<String>,
    conn_id: Option<u64>,
    uuid: Option<String>,
    gamemode: Option<String>,
}

/// P53 A4：把模式同时写入内存与背包存档字段（设置落盘由 `save_inventory` 完成）。
fn persist_gamemode(state: &AdminState, conn: u64, user: &str, mode: mc_network::broadcast::GameMode) {
    if !state.drops.p53_features().2 {
        return;
    }
    let code = mc_network::gamemode_code(mode);
    if state.drops.set_persisted_settings(conn, code, state.drops.with_inventory(conn, |inv| inv.persisted_tool_enchant()).unwrap_or(0)) {
        state.drops.save_inventory(conn, user);
    }
}

fn handle_gamemode(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: GamemodeReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let mode = match req.gamemode.as_deref() {
        Some(s) => match mc_network::broadcast::GameMode::parse(s) {
            Some(v) => v,
            None => return AdminResponse::err(400, "gamemode must be survival|creative"),
        },
        None => return AdminResponse::err(400, "gamemode required"),
    };
    let (conn, user) = match resolve_conn(state, req.username.as_deref(), req.conn_id, req.uuid.as_deref()) {
        Ok(v) => v,
        Err(e) => return AdminResponse::err(400, e),
    };
    if !mc_network::apply_gamemode(&state.hub, conn, mode) {
        return AdminResponse::err(400, format!("offline conn {conn}"));
    }
    persist_gamemode(state, conn, &user, mode);
    AdminResponse::json(
        200,
        serde_json::json!({"ok": true, "conn_id": conn, "username": user, "gamemode": mode.as_str(), "persisted": state.drops.p53_features().2}),
    )
}

#[derive(Debug, Deserialize)]
struct ToolEnchantReq {
    username: Option<String>,
    conn_id: Option<u64>,
    uuid: Option<String>,
    enchant: Option<String>,
}

/// P47 工具档位/可挖方块表：所有 ID 直接来自 `mc_registry` 生成表，
/// 与挖掘判定用的 `mc_world::tools` 常量同源，不让面板自己猜数字。
fn handle_tools(state: &AdminState) -> AdminResponse {
    use mc_world::tools::{MINING_RULES, PICKAXES, TIER_NAMES};
    let tiers: Vec<serde_json::Value> = TIER_NAMES
        .iter()
        .enumerate()
        .map(|(tier, name)| {
            let tool = PICKAXES.iter().find(|p| p.tier as usize == tier);
            serde_json::json!({
                "tier": tier,
                "name": name,
                "item_id": tool.map(|p| p.item_id),
                "item": tool.map(|p| p.name),
            })
        })
        .collect();
    let tools: Vec<serde_json::Value> = PICKAXES
        .iter()
        .map(|p| serde_json::json!({
            "name": p.name,
            "item": format!("minecraft:{}", p.name),
            "item_id": p.item_id,
            "tier": p.tier,
            // P105：上限来自客户端全量表（不是手填），后台面板可直接显示。
            "max_damage": crate::admin_tool_durability::tool_max_damage(p.item_id),
        }))
        .collect();
    // P105：在线玩家手持工具的当前/最大耐久（与 tools[] 的静态上限互补）。
    let durability = crate::admin_tool_durability::durability_rows(state);
    let blocks: Vec<serde_json::Value> = MINING_RULES
        .iter()
        .map(|r| {
            serde_json::json!({
                "block": r.block_name,
                "block_id": r.block_id,
                "tier": r.tier,
                "tier_name": TIER_NAMES[r.tier as usize],
                "item_id": r.item_id,
                "item": mc_registry::item_name(r.item_id as u32),
                "fortune": r.fortune,
            })
        })
        .collect();
    AdminResponse::json(
        200,
        serde_json::json!({
            "ok": true,
            "tiers": tiers,
            "tools": tools,
            "blocks": blocks,
            "durability": durability,
            "note": "P105: 1 durability per successful dig, speed gate from client hardness + project tier speeds; enchant is per-conn server flag",
        }),
    )
}

fn handle_tool_enchant(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: ToolEnchantReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let name = match req.enchant.as_deref() {
        Some(s) => match mc_world::tools::ToolEnchant::parse(s) {
            Some(v) => v,
            None => return AdminResponse::err(400, "enchant must be none|fortune|silk_touch"),
        },
        None => return AdminResponse::err(400, "enchant required"),
    };
    let (conn, user) = match resolve_conn(state, req.username.as_deref(), req.conn_id, req.uuid.as_deref()) {
        Ok(v) => v,
        Err(e) => return AdminResponse::err(400, e),
    };
    state.drops.set_tool_enchant(conn, name);
    if state.drops.p53_features().2 {
        let mode = state.drops.with_inventory(conn, |inv| inv.persisted_gamemode()).unwrap_or(0);
        if state.drops.set_persisted_settings(conn, mode, mc_network::enchant_code(name)) {
            state.drops.save_inventory(conn, &user);
        }
    }
    AdminResponse::json(
        200,
        serde_json::json!({"ok": true, "conn_id": conn, "username": user, "enchant": name.as_str(), "persisted": state.drops.p53_features().2}),
    )
}

fn handle_online(state: &AdminState) -> AdminResponse {
    // 读锁内只拷贝快照（`snapshot` 内部处理），丢锁后组 JSON。
    let mut entries = state.hub.snapshot();
    entries.sort_by_key(|e| e.conn_id);
    let online: Vec<serde_json::Value> = entries
        .iter()
        .map(|e| {
            // P53：背包内的 XP/生存/疲劳/落盘设置一次拷贝，锁外组 JSON。
            let (xp, surv, exhaustion, pgm, pen) = state
                .drops
                .with_inventory(e.conn_id, |inv| {
                    (
                        inv.total_xp(),
                        inv.survival(),
                        inv.exhaustion(),
                        inv.persisted_gamemode(),
                        inv.persisted_tool_enchant(),
                    )
                })
                .unwrap_or((0, mc_world::SurvivalState::full(), 0.0, 0, 0));
            serde_json::json!({
                "conn_id": e.conn_id,
                "username": e.username,
                // P51：旧字段一个不删，只增稳定 UUID。
                "uuid": e.uuid,
                "addr": e.addr,
                "pos": [e.pos.0, e.pos.1, e.pos.2],
                "online_secs": e.online_secs,
                "gamemode": e.gamemode.as_str(),
                "tool_enchant": state.drops.tool_enchant(e.conn_id).as_str(),
                // P53 A1/A2/A4：后台联动新增列（旧字段保留）。
                "xp": xp,
                "health": surv.health,
                "food": surv.food,
                "saturation": surv.saturation,
                "exhaustion": exhaustion,
                "persisted_gamemode": if pgm == 1 { "creative" } else { "survival" },
                "persisted_tool_enchant": match pen { 1 => "fortune", 2 => "silk_touch", _ => "none" },
                "settings_persist": state.drops.p53_features().2,
            })
        })
        .collect();
    AdminResponse::json(
        200,
        serde_json::json!({"ok": true, "online": online, "count": online.len()}),
    )
}

fn handle_world(state: &AdminState) -> AdminResponse {
    let (xp_merge, hunger_detail, settings_persist, stats) = state.drops.p53_features();
    let ex = extras();
    let (broadcast_queue, broadcast_dropped, merged_blocks) = state.hub.throttle_stats();
    let (journal_seq, journal_count, oldest_kept, journal_bytes) = ex.store.as_ref()
        .and_then(|s| s.journal_stats().ok())
        .unwrap_or((0, 0, 0, 0));
    let (world_tick, weather_code) = ex.world_time.snapshot();
    AdminResponse::json(
        200,
        serde_json::json!({
            "ok": true,
            "seed": state.seed,
            "online": state.hub.len(),
            "override_count": state.mutable.override_count(),
            "dirty_chunks": state.mutable.dirty_len(),
            "drop_tick": state.drops.tick_count(),
            "world_dir": state.world_dir.display().to_string(),
            "view_distance": state.view_distance,
            // P52：只读，不新增 POST；面板世界状态卡 <pre> 自动显示。
            "socket_mode": socket_mode().as_str(),
            // P53：四项开关只读展示（写入只在 server.toml，启动期锁定）。
            "p53_features": {
                "xp_merge": xp_merge, "hunger_detail": hunger_detail,
                "settings_persist": settings_persist, "stats": stats,
            },
            // P54 A3/A5/A6/A8：新增统计与开关展示（旧字段全部保留）。
            "broadcast_queue": broadcast_queue,
            "broadcast_dropped": broadcast_dropped,
            "merged_blocks": merged_blocks,
            "broadcast_throttle": state.hub.throttle_enabled(),
            "broadcast_max_queue": state.hub.max_queue(),
            "journal_seq": journal_seq,
            "journal_bytes": journal_bytes,
            "journal_kept": journal_count,
            "oldest_kept": oldest_kept,
            "journal_trim": ex.journal_trim,
            "journal_keep": ex.journal_keep.load(Ordering::Relaxed),
            "world_time": world_tick,
            "weather": mc_world::world_time::Weather::from_code(weather_code).as_str(),
            "weather_until": ex.world_time.weather_until(),
            // P110/P122：渐变等级供后台展示；天气渐变开时 0x27 等级同步分步下发。
            "rain_level": ex.world_time.weather_levels().0,
            "thunder_level": ex.world_time.weather_levels().1,
            // P122：自动昼夜循环/时间同步开关与让位剩余（只读展示）。
            "world_time_cycle": ex.world_time.auto_cycle_enabled(),
            "time_sync": ex.world_time.time_sync_enabled(),
            "weather_ramp": ex.world_time.weather_ramp_enabled(),
            "manual_weather_remaining": ex.world_time.manual_weather_remaining(),
            "auto_elapsed": ex.world_time.auto_elapsed(),
            "craft_session_persist": ex.craft_persist,
            // P124：gamerule 四条真系统当前值（只读展示，POST /api/gamerule 同口径写）；
            // `gamerules_persisted=false` = legacy 无 store 模式，仅内存（见 gamerules_persisted）。
            "gamerules": {
                "doDaylightCycle": ex.world_time.do_daylight_cycle(),
                "doWeatherCycle": ex.world_time.do_weather_cycle(),
                "mobGriefing": ex.world_time.mob_griefing(),
                "keepInventory": ex.world_time.keep_inventory(),
            },
            "gamerules_persisted": ex.store.is_some(),
        }),
    )
}

fn handle_give(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: GiveReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let count = req.count.unwrap_or(1);
    if !(1..=GIVE_MAX_COUNT).contains(&count) {
        return AdminResponse::err(400, format!("count must be 1..={GIVE_MAX_COUNT}"));
    }
    // P29：`item`（名/数字串）优先，缺省时可用新增的 `item_id` 数字字段；响应形状不变。
    let item_id = match (req.item.as_deref(), req.item_id) {
        (Some(s), _) => match resolve_item(s) {
            Ok(id) => id,
            Err(e) => return AdminResponse::err(400, e),
        },
        (None, Some(n)) => {
            if n > 0 && mc_registry::item_name(n as u32).is_some() {
                n
            } else {
                return AdminResponse::err(400, format!("unknown item: {n}"));
            }
        }
        (None, None) => return AdminResponse::err(400, "item required"),
    };
    let (conn, user) = match resolve_conn(state, req.username.as_deref(), req.conn_id, req.uuid.as_deref()) {
        Ok(v) => v,
        Err(e) => return AdminResponse::err(400, e),
    };
    // P104：`target=creative` 写 9 格创造快捷栏（纯内存，S2C 单槽包 unicast）；
    // 缺省/`survival` 完全走旧路径（add_item + 全量背包同步 + 落盘），旧响应不变。
    let target = req.target.as_deref().unwrap_or("survival");
    match target {
        "creative" => {
            let Some((index, delivered)) =
                mc_network::give_creative(&state.drops, &state.hub, conn, item_id, count)
            else {
                return AdminResponse::err(400, format!("offline conn {conn}"));
            };
            AdminResponse::json(200, serde_json::json!({
                "ok": true, "target": "creative", "slot": index,
                "leftover": 0, "delivered": delivered,
            }))
        }
        "survival" => {
            // 计划 §5.3：背包锁内只做 `add_item`（结果带出）；落盘在锁外；
            // 组包纯函数；最后 unicast。永不丢物品：写入+落盘先生效，投递失败只影响即时显示。
            let leftover = match state.drops.with_inventory(conn, |inv| inv.add_item(item_id, count)) {
                Some(l) => l,
                None => return AdminResponse::err(400, format!("offline conn {conn}")),
            };
            state.drops.save_inventory(conn, &user);
            let delivered = match mc_network::login_route::drop_sync::build_full_inventory_body(
                &state.drops,
                conn,
            ) {
                Some(body) => {
                    state.hub.unicast(conn, mc_protocol::packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID, body)
                }
                None => false,
            };
            AdminResponse::json(
                200,
                serde_json::json!({"ok": true, "leftover": leftover, "delivered": delivered}),
            )
        }
        other => AdminResponse::err(400, format!("unknown target: {other} (expected survival|creative)")),
    }
}

fn handle_inventory(state: &AdminState, query: &str) -> AdminResponse {
    let username = query_param(query, "username");
    let conn_id = query_param(query, "conn_id").and_then(|s| s.parse::<u64>().ok());
    let uuid = query_param(query, "uuid");
    let (conn, user) = match resolve_conn(state, username.as_deref(), conn_id, uuid.as_deref()) {
        Ok(v) => v,
        Err(e) => return AdminResponse::err(400, e),
    };
    let Some((selected, slots)) =
        state.drops.with_inventory(conn, |inv| (inv.selected(), inv.to_protocol_slots()))
    else {
        return AdminResponse::err(400, format!("offline conn {conn}"));
    };
    let filled: Vec<[i64; 3]> = slots
        .iter()
        .enumerate()
        .filter_map(|(i, s)| {
            if s.is_empty() {
                None
            } else {
                Some([i as i64, s.item_id as i64, s.count as i64])
            }
        })
        .collect();
    // P29 新增：格子中文明细（`slots` 旧字段原样保留，只增不改）。
    let detail: Vec<serde_json::Value> = filled
        .iter()
        .map(|s| {
            let id = s[1] as u32;
            let (name, zh, cat) = admin_items::item_info_by_id(id)
                .map(|(n, z, c)| (n.to_string(), z.to_string(), c.to_string()))
                .unwrap_or((format!("unknown:{id}"), format!("unknown:{id}"), "其他".to_string()));
            serde_json::json!({
                "slot": s[0], "id": s[1], "count": s[2],
                "name": name, "name_zh": zh, "category": cat,
            })
        })
        .collect();
    AdminResponse::json(
        200,
        serde_json::json!({
            "ok": true,
            "username": user,
            "conn_id": conn,
            "selected": selected,
            "slots": filled,
            "slots_detail": detail,
        }),
    )
}

fn handle_kick(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: KickReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let (conn, user) = match resolve_conn(state, req.username.as_deref(), req.conn_id, req.uuid.as_deref()) {
        Ok(v) => v,
        Err(e) => return AdminResponse::err(400, e),
    };
    if state.hub.kick(conn) {
        AdminResponse::json(200, serde_json::json!({"ok": true, "kicked": true, "conn_id": conn, "username": user}))
    } else {
        AdminResponse::err(400, format!("offline conn {conn}"))
    }
}

/// P78 聊天广播请求体：纯文本 + overlay（false=聊天框，true=actionbar）。
#[derive(Deserialize)]
struct SayReq {
    text: String,
    #[serde(default)]
    overlay: bool,
}

/// P78 聊天最大长度（字符数；vanilla 玩家消息上限 256，NBT String 是 u16 长度，256 远小于上限）。
pub const SAY_MAX_CHARS: usize = 256;

/// P78 `/api/broadcast` 与 `/api/say` 共用 handler：SystemChat 全服扇出（`broadcast_all`，
/// 不按视距过滤；join/quit 公告走 net 侧开关，不走这里）。
/// 节流：`BroadcastHub::try_chat_gate` 按 `chat_min_interval_ms`（默认 1000ms）限频，
/// 过快返回 429（防刷屏）；空文本/超长/坏 json 返回 400。
fn handle_say(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: SayReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let text = req.text.trim();
    if text.is_empty() {
        return AdminResponse::err(400, "empty text");
    }
    if text.chars().count() > SAY_MAX_CHARS {
        return AdminResponse::err(400, "text too long (max 256 chars)");
    }
    if !state.hub.try_chat_gate() {
        return AdminResponse::err(429, "too many broadcasts, slow down");
    }
    let mut pkt = Vec::new();
    mc_protocol::packets::SystemChat { text: text.to_string(), overlay: req.overlay }
        .encode_body(&mut pkt);
    state.hub.broadcast_all(None, mc_protocol::packets::PLAY_SYSTEM_CHAT_S2C_ID, &pkt);
    // P97：say/broadcast 同入聊天日志（sender="server"，source="say"）；
    // 节流/坏请求已在上面返回，不进日志。
    state.hub.record_chat_log("server", text, "say");
    AdminResponse::json(
        200,
        serde_json::json!({"ok": true, "sent": state.hub.len(), "text": text, "overlay": req.overlay}),
    )
}

/// P97 `GET /api/chatlog`：hub 内存环形日志快照（老→新，空服也 200）。
fn handle_chatlog(state: &AdminState) -> AdminResponse {
    let messages: Vec<serde_json::Value> = state
        .hub
        .chatlog_snapshot()
        .iter()
        .map(|e| serde_json::json!({"ts_ms": e.ts_ms, "sender": e.sender, "text": e.text, "source": e.source}))
        .collect();
    AdminResponse::json(200, serde_json::json!({"ok": true, "messages": messages}))
}

fn handle_save(state: &AdminState) -> AdminResponse {
    // 沿用 autosave 语义：无脏 chunk 不碰盘。
    if state.mutable.dirty_len() == 0 {
        return AdminResponse::json(
            200,
            serde_json::json!({"ok": true, "saved": false, "overrides": state.mutable.override_count()}),
        );
    }
    match state.mutable.save_to_dir(&state.world_dir) {
        Ok(n) => AdminResponse::json(200, serde_json::json!({"ok": true, "saved": true, "overrides": n})),
        Err(e) => AdminResponse::err(500, format!("save failed: {e}")),
    }
}

/// P29 物品清单（全量 1658 项，服务端一次生成缓存，页面按需取一次）。
fn handle_items() -> AdminResponse {
    AdminResponse::raw(200, admin_items::items_catalog_json().to_vec())
}

/// P47 配方浏览：全部 1185 条（P59 全量），输入/输出均带注册名 + ID + 分类；
/// ID 来自同一张生成表，面板只展示、不自行拼数字。
/// P59 tag-native：负数 need id 是 CRAFT_TAGS 索引，name 记 `#tag{idx}` 并附成员名，
/// 避免旧 `item_name(huge u32) = null` 的不可读展示。
/// P60 追加 `shaped` + `shape`（去边稀疏格 [x, y, item_id]，tag 同 needs 口径）。
fn handle_recipes() -> AdminResponse {
    fn need_json(id: i32, count: i32) -> serde_json::Value {
        if id >= 0 {
            serde_json::json!({
                "item_id": id,
                "name": mc_registry::item_name(id as u32),
                "count": count,
            })
        } else {
            let members: Vec<serde_json::Value> = mc_world::crafting::CRAFT_TAGS
                .get((-id - 1) as usize)
                .copied()
                .unwrap_or(&[])
                .iter()
                .map(|m| {
                    serde_json::json!({
                        "item_id": m,
                        "name": mc_registry::item_name(*m as u32),
                    })
                })
                .collect();
            serde_json::json!({
                "item_id": id,
                "name": format!("#tag{}", -id),
                "count": count,
                "members": members,
            })
        }
    }
    let recipes: Vec<serde_json::Value> = mc_world::crafting::RECIPES
        .iter()
        .map(|r| {
            let needs: Vec<serde_json::Value> =
                r.needs.iter().map(|(id, count)| need_json(*id, *count)).collect();
            let shape: Vec<serde_json::Value> = r
                .cells
                .iter()
                .map(|(x, y, id)| {
                    let mut v = need_json(*id, 1);
                    v["x"] = serde_json::json!(x);
                    v["y"] = serde_json::json!(y);
                    v.as_object_mut().unwrap().remove("count");
                    v
                })
                .collect();
            let category = admin_items::item_info_by_id(r.result.0 as u32)
                .map(|(_, _, c)| c.to_string())
                .unwrap_or_else(|| "其他".to_string());
            serde_json::json!({
                "name": r.name,
                "needs": needs,
                "shaped": r.shaped,
                "shape": shape,
                "result": { "item_id": r.result.0, "count": r.result.1,
                            "name": mc_registry::item_name(r.result.0 as u32) },
                "category": category,
                "grids": [2, 3],
            })
        })
        .collect();
    AdminResponse::json(
        200,
        serde_json::json!({
            "ok": true,
            "count": recipes.len(),
            "recipes": recipes,
            "note": "P47: 2×2 player grid and 3×3 workbench share this table; no shaped matching",
        }),
    )
}

/// P47 工作台会话快照（P54 A8：附落盘/owner/last_saved；无 0x06 包）。
fn handle_craft9(state: &AdminState) -> AdminResponse {
    let persist_enabled = state.drops.craft_session_persist() && extras().craft_persist;
    let sessions: Vec<serde_json::Value> = state
        .hub
        .snapshot()
        .into_iter()
        .filter_map(|e| {
            state.drops.craft9_session(e.conn_id).map(|s| (e, s))
        })
        .map(|(entry, s)| {
            let owner = if entry.uuid.is_empty() { entry.username.clone() } else { entry.uuid.clone() };
            let (persisted, owner, last_saved) = state.drops.craft9_persisted_info(&owner);
            let grid: Vec<serde_json::Value> = s
                .grid
                .into_iter()
                .enumerate()
                .filter_map(|(i, stack)| {
                    stack.map(|(id, count)| {
                        serde_json::json!({
                            "slot": i + 1,
                            "item_id": id,
                            "name": mc_registry::item_name(id as u32),
                            "count": count,
                        })
                    })
                })
                .collect();
            serde_json::json!({
                "conn_id": entry.conn_id,
                "pos": [s.x, s.y, s.z],
                "grid": grid,
                "persisted": persisted,
                "owner": owner,
                "last_saved": last_saved,
            })
        })
        .collect();
    AdminResponse::json(200, serde_json::json!({
        "ok": true, "sessions": sessions, "persist_enabled": persist_enabled,
        // P55 B6：GUI 写死常开；菜单恒 12（真机已校准）。
        "screen_open": true,
        "menu_id": mc_protocol::packets::CRAFTING_MENU_TYPE_ID, "menu_id_verified": true,
    }))
}

// --- P53 A1/A2/A7：经验发放 / 生存调试 / 本地统计 ---

#[derive(Debug, Deserialize)]
struct PlayerReq {
    username: Option<String>,
    conn_id: Option<u64>,
    uuid: Option<String>,
    amount: Option<i32>,
    food: Option<i32>,
    saturation: Option<f32>,
    health: Option<f32>,
}

/// `YYYY-MM-DD` → 距 epoch 的天数（纯算法，无 chrono 依赖；非法返回 None）。
pub fn date_to_stat_day(s: &str) -> Option<u32> {
    let mut parts = s.split('-');
    let (y, m, d) = (parts.next()?.parse::<i64>().ok()?, parts.next()?.parse::<i64>().ok()?, parts.next()?.parse::<i64>().ok()?);
    if parts.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Howard Hinnant civil_from_days 逆运算（1970-01-01 = 0）。
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = m + if m > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    u32::try_from(era * 146_097 + doe - 719_468).ok()
}

fn handle_xp(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: PlayerReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let amount = req.amount.unwrap_or(0);
    if !(1..=i32::MAX).contains(&amount) {
        return AdminResponse::err(400, "amount must be positive");
    }
    let (conn, user) = match resolve_conn(state, req.username.as_deref(), req.conn_id, req.uuid.as_deref()) {
        Ok(v) => v,
        Err(e) => return AdminResponse::err(400, e),
    };
    let total = match state.drops.with_inventory(conn, |inv| inv.add_experience(amount)) {
        Some(v) => v,
        None => return AdminResponse::err(400, format!("offline conn {conn}")),
    };
    state.drops.save_inventory(conn, &user);
    let delivered = state.drops.with_inventory(conn, |inv| {
        (inv.xp_level(), inv.xp_progress())
    }).map(|(level, progress)| {
        let mut body = Vec::new();
        mc_protocol::packets::SetExperience { progress, level, total }.encode_body(&mut body);
        state.hub.unicast(conn, mc_protocol::packets::PLAY_SET_EXPERIENCE_S2C_ID, body)
    }).unwrap_or(false);
    AdminResponse::json(200, serde_json::json!({"ok": true, "total_xp": total, "delivered": delivered}))
}

fn handle_set_food(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: PlayerReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let food = match req.food {
        Some(v) if (0..=mc_world::survival::MAX_FOOD).contains(&v) => v,
        _ => return AdminResponse::err(400, "food must be 0..=20"),
    };
    let (conn, user) = match resolve_conn(state, req.username.as_deref(), req.conn_id, req.uuid.as_deref()) {
        Ok(v) => v,
        Err(e) => return AdminResponse::err(400, e),
    };
    let after = match state.drops.apply_survival(conn, |s| {
        s.food = food;
        if let Some(sat) = req.saturation {
            s.saturation = sat.clamp(0.0, mc_world::survival::MAX_SATURATION);
        }
        if let Some(hp) = req.health {
            s.health = hp.clamp(0.0, mc_world::survival::MAX_HEALTH);
        }
    }) {
        Some((s, _)) => s,
        None => return AdminResponse::err(400, format!("offline conn {conn}")),
    };
    state.drops.save_inventory(conn, &user);
    let body = mc_network::login_route::survival_sync::build_set_health_body(&after);
    let delivered = state.hub.unicast(conn, mc_protocol::packets::PLAY_SET_HEALTH_S2C_ID, body);
    AdminResponse::json(200, serde_json::json!({"ok": true, "food": after.food, "delivered": delivered}))
}

fn handle_stats(state: &AdminState, query: &str) -> AdminResponse {
    let username = query_param(query, "username");
    let uuid = query_param(query, "uuid");
    let identity = uuid.as_deref().or(username.as_deref());
    let Some(identity) = identity.filter(|s| !s.is_empty()) else {
        return AdminResponse::err(400, "username or uuid required");
    };
    let from = query_param(query, "from").and_then(|s| date_to_stat_day(&s));
    let to = query_param(query, "to").and_then(|s| date_to_stat_day(&s));
    let rows: Vec<serde_json::Value> = state
        .drops
        .stats_for(identity, from, to)
        .into_iter()
        .map(|(stat, day, count)| serde_json::json!({
            "stat_id": stat, "stat": mc_network::stat_name(stat),
            "day": day, "count": count,
        }))
        .collect();
    AdminResponse::json(200, serde_json::json!({
        "ok": true, "identity": identity, "stats": rows,
        "note": "P53 A7: server-local only; award_stats (B13) not sent",
    }))
}

// --- P54 批次 1 基础设施：广播限流 / journal 运维 / 时间天气 / 会话落盘 ---

#[derive(Debug, Deserialize)]
struct ThrottleReq {
    enabled: bool,
    max_queue: Option<usize>,
}

fn handle_broadcast_throttle(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: ThrottleReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    if let Some(max) = req.max_queue {
        if !(1..=65_536).contains(&max) {
            return AdminResponse::err(400, "max_queue must be 1..=65536");
        }
        state.hub.set_max_queue(max);
    }
    state.hub.set_throttle(req.enabled);
    let (queued, dropped, merged) = state.hub.throttle_stats();
    AdminResponse::json(200, serde_json::json!({
        "ok": true, "enabled": state.hub.throttle_enabled(),
        "max_queue": state.hub.max_queue(),
        "broadcast_queue": queued, "broadcast_dropped": dropped, "merged_blocks": merged,
        "note": "A3: default off; packet order changes, verify with two clients before enabling",
    }))
}

#[derive(Debug, Deserialize)]
struct TrimReq {
    keep: Option<u64>,
}

fn handle_journal_trim(state: &AdminState, body: &[u8]) -> AdminResponse {
    let ex = extras();
    // journal 裁剪写死恒开（基本运维能力，不再是配置）。
    let Some(store) = ex.store.as_deref() else {
        return AdminResponse::err(400, "journal trim requires redb storage");
    };
    let req: TrimReq = if body.is_empty() {
        TrimReq { keep: None }
    } else {
        match serde_json::from_slice(body) {
            Ok(r) => r,
            Err(_) => return AdminResponse::err(400, "bad json"),
        }
    };
    let keep = req.keep.unwrap_or_else(|| ex.journal_keep.load(Ordering::Relaxed)).max(1);
    // 与 60s autosave 同语义：先把 blocks 落盘再裁剪，绝不占唯一 50ms ticker。
    if state.mutable.dirty_len() > 0 {
        if let Err(e) = state.mutable.flush_to_store(state.drops.tick_count()) {
            return AdminResponse::err(500, format!("flush before trim failed: {e}"));
        }
    }
    match store.trim_journal(keep, true) {
        Ok(removed) => {
            let (seq, kept, oldest, bytes) = store.journal_stats().unwrap_or((0, 0, 0, 0));
            AdminResponse::json(200, serde_json::json!({
                "ok": true, "removed": removed, "keep": keep,
                "journal_seq": seq, "journal_kept": kept,
                "oldest_kept": oldest, "journal_bytes": bytes,
            }))
        }
        Err(e) => AdminResponse::err(500, format!("journal trim failed: {e}")),
    }
}

#[derive(Debug, Deserialize)]
struct TimeReq {
    tick: Option<i64>,
    preset: Option<String>,
}

fn handle_time_get() -> AdminResponse {
    let time = extras().world_time;
    let tick = time.tick();
    AdminResponse::json(200, serde_json::json!({
        "ok": true, "tick": tick, "day_time": tick % 24_000,
        "is_day": (0..13_000).contains(&(tick % 24_000)),
        "ticks_per_day": mc_world::world_time::TICKS_PER_DAY,
        // P122：时间同步开时 Join 直补当前 tick 且 ticker 周期/入夜/跨日同步；
        // 库缺省关时仍零时间包（旧包流）。POST /api/time 手动跳时立即全服直发。
        "time_sync": time.time_sync_enabled(),
        "auto_cycle": time.auto_cycle_enabled(),
        "note": "set_time 0x73 (Long+Bool); P122: Join resends current tick and unique ticker resyncs when time_sync is on",
    }))
}

fn handle_time_post(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: TimeReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let tick = match (req.preset.as_deref(), req.tick) {
        (Some("day"), _) => mc_world::world_time::DEFAULT_DAY_TICK,
        (Some("night"), _) => mc_world::world_time::DEFAULT_NIGHT_TICK,
        (Some(other), _) => return AdminResponse::err(400, format!("unknown time preset {other}")),
        (None, Some(t)) if (0..mc_world::world_time::TICKS_PER_DAY).contains(&t) => t,
        _ => return AdminResponse::err(400, "tick must be 0..24000 or preset day/night"),
    };
    let time = extras().world_time;
    time.set_tick(tick);
    if let Some(store) = extras().store.as_deref() {
        // P122：相位与自动循环位置同点落盘（手动跳时不改段剩余/elapsed，
        // 循环键组原样保持，仅 tick 键更新）。
        let cycle = time.cycle_snapshot();
        if let Err(e) = store.set_world_time(tick).and_then(|_| store.set_world_cycle(&cycle)) {
            return AdminResponse::err(500, format!("time persist failed: {e}"));
        }
    }
    // 管理员手动设置时间：给在线连接直发 set_time（不进 hub 合并队列、不改 Join 包序）。
    let mut body = Vec::new();
    mc_protocol::packets::encode_set_time_body(tick, true, &mut body);
    let delivered: Vec<u64> = state.hub.conn_ids().into_iter()
        .filter(|id| state.hub.unicast(*id, mc_protocol::packets::PLAY_SET_TIME_ID, body.clone()))
        .collect();
    AdminResponse::json(200, serde_json::json!({
        "ok": true, "tick": time.tick(), "delivered": delivered,
    }))
}

#[derive(Debug, Deserialize)]
struct WeatherReq {
    weather: String,
    duration_ticks: Option<i64>,
}

fn handle_weather_get() -> AdminResponse {
    let ex = extras();
    let (rain_level, thunder_level) = ex.world_time.weather_levels();
    AdminResponse::json(200, serde_json::json!({
        "ok": true,
        "weather": ex.world_time.weather().as_str(),
        "weather_until": ex.world_time.weather_until(),
        "weather_broadcast": true,
        // P110/P122：等级即线上渐变值；渐变开时 0x27 等级由 ticker 分步下发，
        // 关时仍按 P79 二值 snap（等级字段仅展示）。
        "rain_level": rain_level,
        "thunder_level": thunder_level,
        "weather_ramp": ex.world_time.weather_ramp_enabled(),
        "auto_cycle": ex.world_time.auto_cycle_enabled(),
        "manual_weather_remaining": ex.world_time.manual_weather_remaining(),
        "note": "GameEvent 0x27 real packets (reason 1/2/7/8, u8+f32 BE); POST /api/weather sets state + broadcasts to all online conns; P122 ramp steps levels when weather_ramp is on (snap when off)",
    }))
}

/// P79 `/api/weather`：设置服务端天气状态（400 口径与 P78 `/api/say` 同形：
/// 坏 json / 未知天气串 / duration 越界一律 400），落盘后真发包。
/// 不做 P78 式 1000ms 节流（与 `/api/time` 同口径：管理员状态端点幂等，
/// 抖动只会重复下发同一终态，不刷屏；聊天才需防刷节流门）。
/// P122：自动循环开时手动天气只让位（无 duration 让位
/// `MANUAL_WEATHER_HOLD_TICKS`，到期回被冻结的自动段），响应带
/// `manual_weather_remaining`；关时仍为旧永久/到期回晴口径。
fn handle_weather_post(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: WeatherReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let weather = match mc_world::world_time::Weather::parse(&req.weather) {
        Some(w) => w,
        None => return AdminResponse::err(400, "weather must be clear|rain|thunder"),
    };
    if let Some(d) = req.duration_ticks {
        if !(1..mc_world::world_time::TICKS_PER_DAY).contains(&d) {
            return AdminResponse::err(400, "duration_ticks must be 1..24000");
        }
    }
    let ex = extras();
    ex.world_time.set_weather(weather, req.duration_ticks);
    if let Some(store) = ex.store.as_deref() {
        // P122：天气与自动循环位置（手动让位剩余）同点落盘，重启相位连续。
        let cycle = ex.world_time.cycle_snapshot();
        if let Err(e) = store.set_weather(weather.code()).and_then(|_| store.set_world_cycle(&cycle)) {
            return AdminResponse::err(500, format!("weather persist failed: {e}"));
        }
    }
    // 真发包：渐变关时全服各收 P79 三包 snap；渐变开时只收 Begin/End 首包，
    // 等级由唯一 ticker 分步下发（见 broadcast_weather_transition）。
    // `delivered` 与 `/api/time` 同形（成功排队的 conn_id）。
    let delivered = if ex.world_time.weather_ramp_enabled() {
        mc_network::broadcast_weather_transition(&state.hub, weather)
    } else {
        mc_network::broadcast_weather(&state.hub, weather)
    };
    let (rain_level, thunder_level) = ex.world_time.weather_levels();
    AdminResponse::json(200, serde_json::json!({
        "ok": true, "weather": weather.as_str(),
        "weather_until": ex.world_time.weather_until(),
        "rain_level": rain_level,
        "thunder_level": thunder_level,
        "delivered": delivered,
        // P122：手动让位剩余（自动开且无 duration 时 = MANUAL_WEATHER_HOLD_TICKS，
        // 到期回到被冻结的自动段；自动关恒 0 且为旧永久/到期回晴口径）。
        "manual_weather_remaining": ex.world_time.manual_weather_remaining(),
        "auto_cycle": ex.world_time.auto_cycle_enabled(),
        "weather_ramp": ex.world_time.weather_ramp_enabled(),
        "note": "P79/P122: state + meta persisted, GameEvent 0x27 broadcast to all online conns (begin-only + stepped levels when ramp on, three-packet snap when off)",
    }))
}

/// P124 `POST /api/gamerule` 请求体：`value` 故意收 `Value` 以便非 bool
/// （字符串/数字/缺失）一律 400，与命令层 InvalidBool 反馈同口径拒绝。
#[derive(Debug, Deserialize)]
struct GameruleReq {
    rule: Option<String>,
    value: Option<serde_json::Value>,
}

/// P124：设置一条 gamerule——校验/写入共用 `WorldTimeState::set_gamerule`
/// （与玩家 `/gamerule` 命令同一函数，不另造验证）：未知规则 400
/// `Unknown gamerule: {rule}`；非 bool 值 400；落盘失败 500。
/// 无 store（legacy）时仅内存值，响应 `persisted:false` 明示不落盘。
fn handle_gamerule_post(body: &[u8]) -> AdminResponse {
    let req: GameruleReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let rule = match req.rule.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(r) => r.to_string(),
        None => return AdminResponse::err(400, "rule required"),
    };
    let value = match req.value.as_ref().and_then(|v| v.as_bool()) {
        Some(v) => v,
        None => return AdminResponse::err(400, "value must be bool (true|false)"),
    };
    let ex = extras();
    let persisted = ex.store.is_some();
    match ex.world_time.set_gamerule(&rule, value, ex.store.as_deref()) {
        Ok(Some(_)) => AdminResponse::json(
            200,
            serde_json::json!({"ok": true, "rule": rule, "value": value, "persisted": persisted}),
        ),
        Ok(None) => AdminResponse::err(400, format!("Unknown gamerule: {rule}")),
        Err(e) => AdminResponse::err(500, format!("gamerule persist failed: {e}")),
    }
}

#[derive(Debug, Deserialize)]
struct CraftClearReq {
    username: Option<String>,
    uuid: Option<String>,
    conn_id: Option<u64>,
}

fn handle_craft9_clear(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: CraftClearReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let owner = if let Some(uuid) = req.uuid.filter(|s| !s.is_empty()) {
        uuid
    } else if let Ok((conn, _)) = resolve_conn(state, req.username.as_deref(), req.conn_id, None) {
        state.hub.snapshot().into_iter().find(|e| e.conn_id == conn)
            .map(|e| if e.uuid.is_empty() { e.username } else { e.uuid })
            .unwrap_or_default()
    } else {
        String::new()
    };
    if owner.is_empty() {
        return AdminResponse::err(400, "cannot resolve craft session owner");
    }
    let conn = state.hub.find_conn_by_uuid(&owner).or_else(|| state.hub.find_conn_by_name(&owner));
    let removed = state.drops.clear_craft9(conn.unwrap_or(0), &owner);
    AdminResponse::json(200, serde_json::json!({"ok": true, "owner": owner, "removed": removed}))
}

/// 路由（纯构造响应；M1 只读：`/` + `/api/online` + `/api/world`）。
pub fn route(req: &HttpRequest, state: &AdminState) -> AdminResponse {
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") => AdminResponse::html(include_str!("admin_page.html")),
        ("GET", "/api/online") => handle_online(state),
        ("GET", "/api/world") => handle_world(state),
        ("GET", "/api/redstone") => crate::admin_redstone::handle_redstone_get(state),
        ("GET", "/api/items") => handle_items(),
        ("GET", "/api/tools") => handle_tools(state),
        ("GET", "/api/recipes") => handle_recipes(),
        ("GET", "/api/craft9") => handle_craft9(state),
        ("GET", "/api/inventory") => handle_inventory(state, &req.query),
        ("GET", "/api/stats") => handle_stats(state, &req.query),
        ("GET", "/api/advancements") => crate::admin_advancements::handle_advancements_get(state, &req.query),
        ("GET", "/api/tab") => crate::admin_tab::handle_tab_get(state),
        ("POST", "/api/tab") => crate::admin_tab::handle_tab_post(state, &req.body),
        ("GET", "/api/teams") => crate::admin_tab::handle_teams_get(state),
        ("POST", "/api/teams") => crate::admin_tab::handle_teams_post(state, &req.body),
        ("POST", "/api/teams/members") => crate::admin_tab::handle_team_members_post(state, &req.body),
        ("GET", "/api/chatlog") => handle_chatlog(state),
        ("GET", "/api/scoreboard") => crate::admin_scoreboard::handle_scoreboard_get(state),
        ("GET", "/api/effects") => crate::admin_potion_effects::handle_effects_get(state),
        ("POST", "/api/effect") => crate::admin_potion_effects::handle_effect_post(state, &req.body),
        ("POST", "/api/effect-clear") => {
            crate::admin_potion_effects::handle_effect_clear_post(state, &req.body)
        }
        ("GET", "/api/mobs") => crate::admin_mobs::handle_mobs_get(state),
        ("POST", "/api/mob-spawn") => crate::admin_mobs::handle_mob_spawn_post(state, &req.body),
        ("POST", "/api/mob-kill") => crate::admin_mobs::handle_mob_kill_post(state, &req.body),
        ("GET", "/api/trades") => crate::admin_trades::handle_trades_get(state),
        ("POST", "/api/trade-open") => crate::admin_trades::handle_trade_open_post(state, &req.body),
        ("GET", "/api/vehicles") => crate::admin_vehicles::handle_vehicles_get(state),
        ("POST", "/api/vehicle-spawn") => {
            crate::admin_vehicles::handle_vehicle_spawn_post(state, &req.body)
        }
        ("POST", "/api/effects/sound") => crate::admin_effects::handle_effects_sound_post(state, &req.body),
        ("POST", "/api/effects/particles") => {
            crate::admin_effects::handle_effects_particles_post(state, &req.body)
        }
        ("POST", "/api/effects/explode") => {
            crate::admin_effects::handle_effects_explode_post(state, &req.body)
        }
        ("POST", "/api/scoreboard/objectives") => crate::admin_scoreboard::handle_objectives_post(state, &req.body),
        ("POST", "/api/scoreboard/objectives/remove") => {
            crate::admin_scoreboard::handle_objectives_remove_post(state, &req.body)
        }
        ("POST", "/api/scoreboard/display") => crate::admin_scoreboard::handle_display_post(state, &req.body),
        ("POST", "/api/scoreboard/scores") => crate::admin_scoreboard::handle_scores_post(state, &req.body),
        ("POST", "/api/scoreboard/scores/reset") => {
            crate::admin_scoreboard::handle_scores_reset_post(state, &req.body)
        }
        ("GET", "/api/time") => handle_time_get(),
        ("POST", "/api/time") => handle_time_post(state, &req.body),
        ("GET", "/api/weather") => handle_weather_get(),
        ("POST", "/api/weather") => handle_weather_post(state, &req.body),
        // P124：gamerule 写入口（与玩家命令共用 set_gamerule；读在 GET /api/world）。
        ("POST", "/api/gamerule") => handle_gamerule_post(&req.body),
        ("POST", "/api/broadcast-throttle") => handle_broadcast_throttle(state, &req.body),
        ("POST", "/api/journal-trim") => handle_journal_trim(state, &req.body),
        ("POST", "/api/craft9-clear") | ("POST", "/api/craft9") => handle_craft9_clear(state, &req.body),
        ("POST", "/api/xp") => handle_xp(state, &req.body),
        ("POST", "/api/set-food") => handle_set_food(state, &req.body),
        ("POST", "/api/give") => handle_give(state, &req.body),
        ("POST", "/api/enchant") => crate::admin_enchant::handle_enchant_post(state, &req.body),
        // P106：旧连接级开关保留作调试覆盖（挖掘判定真组件优先、此开关仅回退）。
        ("POST", "/api/tool-enchant") => handle_tool_enchant(state, &req.body),
        ("POST", "/api/repair") => crate::admin_tool_durability::handle_repair(state, &req.body),
        ("POST", "/api/gamemode") => handle_gamemode(state, &req.body),
        ("POST", "/api/kick") => handle_kick(state, &req.body),
        ("POST", "/api/save") => handle_save(state),
        ("POST", "/api/say") | ("POST", "/api/broadcast") => handle_say(state, &req.body),
        _ => AdminResponse::err(404, "not found"),
    }
}

fn handle_one(stream: &mut TcpStream, state: &AdminState) {
    let resp = match read_http_request(stream) {
        Ok(req) => route(&req, state),
        Err(e) => AdminResponse::err(400, e),
    };
    write_response(stream, &resp);
}

/// 管理监听循环（`main.rs` 起独立线程跑这个；`shutdown` 由主循环/Ctrl-C 置位）。
/// `bind` 失败只记错返回（故障隔离：绝不影响 25565 游戏端口）。
pub fn serve_admin(bind: &str, state: AdminState, shutdown: Arc<AtomicBool>) {
    let listener = match TcpListener::bind(bind) {
        Ok(l) => l,
        Err(e) => {
            tracing::error!("admin bind {bind} failed ({e}), panel disabled, game server keeps running");
            return;
        }
    };
    tracing::info!("admin panel listening on {}", listener.local_addr().map(|a| a.to_string()).unwrap_or_default());
    serve_admin_on(listener, state, shutdown);
}

/// 已绑定 listener 上的服务循环（测试用 `:0` 临时端口时直接调这个）。
pub fn serve_admin_on(listener: TcpListener, state: AdminState, shutdown: Arc<AtomicBool>) {
    let _ = listener.set_nonblocking(true);
    loop {
        if shutdown.load(Ordering::SeqCst) {
            break;
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                handle_one(&mut stream, &state);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                tracing::warn!("admin accept failed ({e})");
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn test_state() -> AdminState {
        // 每个用例独立存档目录：背包落盘按 (dir,user,seed) 隔离，并行/复跑不串味。
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let base = std::env::temp_dir().join(format!("mc-admin-ut-{}-{n}", std::process::id()));
        AdminState {
            hub: Arc::new(mc_network::BroadcastHub::new()),
            drops: Arc::new(mc_network::DropState::new(base.clone(), 777)),
            mutable: Arc::new(mc_world::MutableWorld::new(777)),
            seed: 777,
            world_dir: base.join("world"),
            view_distance: 2,
        }
    }

    fn get(path: &str) -> HttpRequest {
        let (path, query) = match path.find('?') {
            Some(i) => (path[..i].to_string(), path[i + 1..].to_string()),
            None => (path.to_string(), String::new()),
        };
        HttpRequest { method: "GET".into(), path, query, body: Vec::new() }
    }

    fn post(path: &str, body: &str) -> HttpRequest {
        HttpRequest { method: "POST".into(), path: path.into(), query: String::new(), body: body.as_bytes().to_vec() }
    }

    fn body_json(resp: &AdminResponse) -> serde_json::Value {
        serde_json::from_slice(&resp.body).unwrap()
    }

    #[test]
    fn parse_head_routes_and_reads_content_length() {
        let (m, p, q, n) =
            parse_head("POST /api/give?x=1 HTTP/1.1\r\nContent-Length: 12\r\n").unwrap();
        assert_eq!((m.as_str(), p.as_str(), q.as_str(), n), ("POST", "/api/give", "x=1", 12));
        assert!(parse_head("DELETE / HTTP/1.1\r\n").is_err(), "only GET/POST are supported");
        assert!(parse_head("GET").is_err());
    }

    #[test]
    fn unknown_paths_404_and_bad_json_400() {
        let st = test_state();
        assert_eq!(route(&get("/nope"), &st).status, 404);
        assert_eq!(route(&post("/api/give", "{oops"), &st).status, 400);
        assert_eq!(route(&post("/api/kick", ""), &st).status, 400);
        // M1 只读端点：空服也 200。
        let w = route(&get("/api/world"), &st);
        assert_eq!(w.status, 200);
        let v = body_json(&w);
        assert_eq!(v["ok"], true);
        assert_eq!(v["seed"], 777);
        assert_eq!(v["online"], 0);
        let o = route(&get("/api/online"), &st);
        assert_eq!(body_json(&o)["count"], 0);
        let index = route(&get("/"), &st);
        assert_eq!(index.status, 200);
        assert!(index.body.windows(6).any(|w| w == b"fetch("), "page must drive the API with fetch");
    }

    #[test]
    fn world_endpoint_exposes_readonly_socket_mode() {
        let st = test_state();
        let w = route(&get("/api/world"), &st);
        let v = body_json(&w);
        let mode = v["socket_mode"].as_str().expect("socket_mode must be a read-only string");
        assert!(matches!(mode, "net" | "ecs"), "mode must be a known value: {mode}");
        // 旧字段全部保留，API 形状不破坏。
        assert_eq!(v["view_distance"], 2);
        assert_eq!(v["seed"], 777);
        assert_eq!(route(&post("/api/world", ""), &st).status, 404, "no write endpoint added");
        // P124：四条 gamerule 当前值已在 /api/world 暴露（未注入 extras 时为
        // 缺省原版值 + persisted=false 的 legacy 内存口径）。
        assert_eq!(
            v["gamerules"],
            serde_json::json!({
                "doDaylightCycle": true,
                "doWeatherCycle": true,
                "mobGriefing": true,
                "keepInventory": false,
            })
        );
        assert_eq!(v["gamerules_persisted"], false);
    }

    /// P124：`POST /api/gamerule` 校验口径与命令错误口径一致——坏 json /
    /// 缺 rule / 未知规则 / 非 bool 值（字符串、数字、缺失）一律 400 且带
    /// 原名；合法设置 200（未注入 store 时 persisted=false 明示仅内存）。
    /// 落盘重启恢复的真链路见 mc-world 单测与 gamerule_admin_e2e。
    #[test]
    fn gamerule_post_validates_like_command_and_reports_persisted_flag() {
        let st = test_state();
        assert_eq!(route(&post("/api/gamerule", "{oops"), &st).status, 400);
        assert_eq!(route(&post("/api/gamerule", r#"{"value":true}"#), &st).status, 400);
        assert_eq!(route(&post("/api/gamerule", r#"{"rule":"","value":true}"#), &st).status, 400);
        // 未知规则（含本轮范围外的原版名）：400 且错误回显原名。
        let r = route(&post("/api/gamerule", r#"{"rule":"doFireTick","value":false}"#), &st);
        assert_eq!(r.status, 400);
        assert!(
            body_json(&r)["error"].as_str().unwrap().contains("Unknown gamerule: doFireTick"),
            "error must echo rule: {}",
            String::from_utf8_lossy(&r.body)
        );
        let r = route(&post("/api/gamerule", r#"{"rule":"noSuchRule_xyz","value":true}"#), &st);
        assert_eq!(r.status, 400);
        assert!(body_json(&r)["error"].as_str().unwrap().contains("Unknown gamerule: noSuchRule_xyz"));
        // 非 bool 值：字符串 yes / 数字 1 / 缺失 value 全部 400（不得静默转真）。
        for bad in [
            r#"{"rule":"keepInventory","value":"yes"}"#,
            r#"{"rule":"keepInventory","value":"true"}"#,
            r#"{"rule":"keepInventory","value":1}"#,
            r#"{"rule":"keepInventory"}"#,
        ] {
            assert_eq!(route(&post("/api/gamerule", bad), &st).status, 400, "body={bad} must be rejected");
        }
        // 合法设置：200 + rule/value 回显 + 无 store 时 persisted=false。
        let r = route(&post("/api/gamerule", r#"{"rule":"keepInventory","value":true}"#), &st);
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["ok"], true);
        assert_eq!(v["rule"], "keepInventory");
        assert_eq!(v["value"], true);
        assert_eq!(v["persisted"], false, "unit-test extras have no store (legacy memory-only)");
    }

    #[test]
    fn give_rejects_unknown_item_bad_count_and_offline() {
        let st = test_state();
        // 未知物品 400（名称与数字 id 都要拦）。
        let r = route(&post("/api/give", r#"{"username":"Nobody","item":"minecraft:not_a_thing","count":1}"#), &st);
        assert_eq!(r.status, 400);
        let r = route(&post("/api/give", r#"{"username":"Nobody","item":"999999","count":1}"#), &st);
        assert_eq!(r.status, 400);
        assert_eq!(body_json(&r)["ok"], false);
        // 数量越界 400。
        for bad in ["0", "-3", "641"] {
            let r = route(
                &post("/api/give", &format!(r#"{{"username":"Nobody","item":"stone","count":{bad}}}"#)),
                &st,
            );
            assert_eq!(r.status, 400, "count={bad} must be rejected");
        }
        // 缺物品 400；离线用户 400（用户名精确匹配，大小写敏感）。
        let r = route(&post("/api/give", r#"{"username":"Nobody","count":1}"#), &st);
        assert_eq!(r.status, 400);
        st.hub.register_with_name(
            5,
            crossbeam_channel::unbounded().0,
            2,
            (0.0, 64.0, 0.0),
            "Somebody".into(),
            "127.0.0.1:1".into(),
        );
        let r = route(&post("/api/give", r#"{"username":"somebody","item":"stone","count":1}"#), &st);
        assert_eq!(r.status, 400, "name match must be case-sensitive");
        // kick 的离线语义；say/broadcast 真发包（P78，不再 501）。
        let r = route(&post("/api/kick", r#"{"username":"Nobody"}"#), &st);
        assert_eq!(r.status, 400);
        let r = route(&post("/api/broadcast", r#"{"text":"hi"}"#), &st);
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["ok"], true);
        let r = route(&get("/api/inventory?username=Nobody"), &st);
        assert_eq!(r.status, 400);
    }

    #[test]
    fn say_delivers_system_chat_to_all_and_throttles() {
        let st = test_state();
        let (atx, arx) = crossbeam_channel::unbounded();
        let (btx, brx) = crossbeam_channel::unbounded();
        st.hub.register_with_name(31, atx, 2, (0.0, 64.0, 0.0), "A".into(), "127.0.0.1:31".into());
        st.hub.register_with_name(32, btx, 2, (0.0, 64.0, 0.0), "B".into(), "127.0.0.1:32".into());
        // 坏 json / 空文本 / 超长一律 400（校验在节流门之前，不过门也不消耗额度）。
        assert_eq!(route(&post("/api/say", "{oops"), &st).status, 400);
        assert_eq!(route(&post("/api/say", r#"{"text":"  "}"#), &st).status, 400);
        let long = "x".repeat(257);
        assert_eq!(route(&post("/api/say", &format!(r#"{{"text":"{long}"}}"#)), &st).status, 400);
        // 首条：200，两端都收到 SystemChat（包号 124，包体可解，overlay=false）。
        let r = route(&post("/api/say", r#"{"text":"hello"}"#), &st);
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v, serde_json::json!({"ok": true, "sent": 2, "text": "hello", "overlay": false}));
        for rx in [&arx, &brx] {
            let pkt = rx.try_recv().expect("say must broadcast_all to every conn");
            assert_eq!(pkt.id, mc_protocol::packets::PLAY_SYSTEM_CHAT_S2C_ID);
            assert_eq!(mc_protocol::packets::PLAY_SYSTEM_CHAT_S2C_ID, 124);
            let (chat, used) = mc_protocol::packets::SystemChat::decode_body(&pkt.body).unwrap();
            assert_eq!(used, pkt.body.len());
            assert_eq!((chat.text.as_str(), chat.overlay), ("hello", false));
        }
        // 紧接着第二条：429（默认 1000ms 节流，防刷屏）；别名 /api/broadcast 同门。
        assert_eq!(route(&post("/api/say", r#"{"text":"again"}"#), &st).status, 429);
        assert_eq!(route(&post("/api/broadcast", r#"{"text":"again"}"#), &st).status, 429);
        assert!(arx.try_recv().is_err() && brx.try_recv().is_err(), "throttled say must not emit");
        // 间隔清零后放行；overlay=true 走 actionbar（末字节 01）。
        st.hub.set_chat_min_interval_ms(0);
        let r = route(&post("/api/broadcast", r#"{"text":"up","overlay":true}"#), &st);
        assert_eq!(r.status, 200);
        for rx in [&arx, &brx] {
            let pkt = rx.try_recv().unwrap();
            assert_eq!(pkt.id, 124);
            let (chat, _) = mc_protocol::packets::SystemChat::decode_body(&pkt.body).unwrap();
            assert_eq!((chat.text.as_str(), chat.overlay), ("up", true));
            assert_eq!(*pkt.body.last().unwrap(), 0x01);
        }
        // P97：两次成功 say 入聊天日志（server/say）；429 与坏请求不入。
        let r = route(&get("/api/chatlog"), &st);
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["ok"], true);
        let messages = v["messages"].as_array().expect("chatlog messages array");
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["sender"], "server");
        assert_eq!(messages[0]["text"], "hello");
        assert_eq!(messages[0]["source"], "say");
        assert!(messages[0]["ts_ms"].as_u64().expect("ts_ms number") > 0);
        assert_eq!(messages[1]["text"], "up");
    }

    /// P97：空服 chatlog 也 200 且为空数组（hub 新建、无任何记录）。
    #[test]
    fn chatlog_empty_is_ok() {
        let st = test_state();
        let r = route(&get("/api/chatlog"), &st);
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["ok"], true);
        assert_eq!(v["messages"].as_array().expect("messages").len(), 0);
    }

    /// P79：`/api/weather` 400 口径不变（坏 json / 未知天气 / duration 越界），
    /// 合法设置真发包（3 个 GameEvent，delivered 记成功排队的 conn）。
    #[test]
    fn weather_post_validates_and_broadcasts_game_event() {
        let st = test_state();
        // 400：坏 json / 空天气串（parse 失败）/ duration 越界（0 与 24000 都不行）。
        assert_eq!(route(&post("/api/weather", "{oops"), &st).status, 400);
        assert_eq!(route(&post("/api/weather", r#"{"weather":"fog"}"#), &st).status, 400);
        assert_eq!(route(&post("/api/weather", r#"{"weather":"rain","duration_ticks":0}"#), &st).status, 400);
        assert_eq!(route(&post("/api/weather", r#"{"weather":"rain","duration_ticks":24000}"#), &st).status, 400);
        // 注册两端：合法 rain 下发 200 + delivered 记两端 + 各收 3 个 0x27。
        let (atx, arx) = crossbeam_channel::unbounded();
        let (btx, brx) = crossbeam_channel::unbounded();
        st.hub.register_with_name(31, atx, 2, (0.0, 64.0, 0.0), "A".into(), "127.0.0.1:31".into());
        st.hub.register_with_name(32, btx, 2, (0.0, 64.0, 0.0), "B".into(), "127.0.0.1:32".into());
        let r = route(&post("/api/weather", r#"{"weather":"rain"}"#), &st);
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["weather"], "rain");
        assert_eq!(v["delivered"], serde_json::json!([31, 32]));
        for rx in [&arx, &brx] {
            for want in [1u8, 7, 8] {
                let pkt = rx.try_recv().expect("weather must fan out 3 GameEvents to every conn");
                assert_eq!(pkt.id, mc_protocol::packets::PLAY_GAME_EVENT_ID);
                assert_eq!(pkt.id, 0x27);
                let (ev, used) = mc_protocol::packets::GameEvent::decode_body(&pkt.body).unwrap();
                assert_eq!(used, pkt.body.len());
                assert_eq!(ev.reason, want);
            }
            assert!(rx.try_recv().is_err(), "exactly 3 weather packets per conn");
        }
        // GET 形状：广播开关恒开 + note 指向 0x27 实包（旧“no packet”已关闭）。
        let r = route(&get("/api/weather"), &st);
        assert_eq!(body_json(&r)["weather_broadcast"], true);
        // P110：后台展示渐变值（字段存在、0..=1）；包序/包体不变。
        for key in ["rain_level", "thunder_level"] {
            let v = body_json(&r)[key].as_f64().expect("ramp level must be a number");
            assert!((0.0..=1.0).contains(&v), "{key} out of range: {v}");
        }
        // P122：note 改述渐变分步下发口径（旧“display-only”仅指渐变关时的等级展示）。
        assert!(body_json(&r)["note"].as_str().unwrap().contains("ramp steps levels"));
        // 空服 POST 形状不变（delivered 为空数组，不 500）。
        let empty = test_state();
        let r = route(&post("/api/weather", r#"{"weather":"clear"}"#), &empty);
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["delivered"], serde_json::json!([]));
    }

    /// P88：`/api/effects/sound` + `/api/effects/particles` 路由接线冒烟
    ///（坏 json 透过路由到 handler 得 400；完整口径见 `admin_effects` 单测）。
    #[test]
    fn effects_routes_are_wired() {
        let st = test_state();
        assert_eq!(route(&post("/api/effects/sound", "{oops"), &st).status, 400);
        assert_eq!(route(&post("/api/effects/particles", "{oops"), &st).status, 400);
    }

    #[test]
    fn give_writes_save_and_delivers_to_online_conn() {
        let st = test_state();
        let (tx, rx) = crossbeam_channel::unbounded();
        st.hub.register_with_name(11, tx, 2, (0.0, 64.0, 0.0), "Giver".into(), "127.0.0.1:2".into());
        st.drops.load_inventory(11, "Giver");
        // 短名与 minecraft: 全名都要能用；count 缺省=1。
        let r = route(&post("/api/give", r#"{"username":"Giver","item":"cobblestone"}"#), &st);
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v, serde_json::json!({"ok": true, "leftover": 0, "delivered": true}));
        // unicast 出去的正是 Content 包（id 对、包体可解、含刚发的物）。
        let pkt = rx.try_recv().expect("give must unicast a sync packet");
        assert_eq!(pkt.id, mc_protocol::packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID);
        let (content, _) = mc_protocol::packets::SetContainerContent::decode_body(&pkt.body).unwrap();
        let cobble = mc_registry::item_id("minecraft:cobblestone").unwrap() as i32;
        assert!(content.slots.iter().any(|s| s.item_id == cobble && s.count == 1));
        // 复核端点看到同一终态；落盘文件存在（永不丢物品：掉线重进也在）。
        let r = route(&get("/api/inventory?username=Giver"), &st);
        assert_eq!(r.status, 200);
        let inv = body_json(&r);
        assert_eq!(inv["conn_id"], 11);
        assert!(inv["slots"].as_array().unwrap().iter().any(|s| s[1] == cobble && s[2] == 1));
        let dir = st.drops.save_dir();
        assert!(mc_world::PlayerInventory::save_path(&dir, "Giver", 777).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    // P104 `/api/give?target=creative` 的端到端断言见 tests/give_creative_target.rs
    //（admin.rs 已接近 2000 行预算，按 FILE_BUDGET 拆到独立测试文件）。
    #[test]
    fn give_reports_leftover_when_full_and_undelivered_when_gone() {
        let st = test_state();
        let stone = mc_registry::item_id("minecraft:stone").unwrap() as i32;
        // 背包可填充槽（27 主 + 9 快捷 + 1 副手）中空的 36 格全部塞满石头
        //（槽 36 已有开局石头，故只填 36 次；0-8 合成格 add_item 永不碰）。
        st.drops.load_inventory(21, "Full");
        st.drops.with_inventory(21, |inv| {
            for _ in 0..36 {
                assert_eq!(inv.add_item(stone, 64), 0);
            }
        });
        let (tx, rx) = crossbeam_channel::unbounded();
        st.hub.register_with_name(21, tx, 2, (0.0, 64.0, 0.0), "Full".into(), "127.0.0.1:3".into());
        // 满包：64 个 dirt 一个都装不下，leftover 如实返回 64，但包仍投递（全量同步）。
        let r = route(
            &post("/api/give", r#"{"username":"Full","item":"minecraft:dirt","count":64}"#),
            &st,
        );
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["leftover"], 64);
        assert_eq!(v["delivered"], true);
        assert!(rx.try_recv().is_ok());
        // 对端已走（receiver 丢了）：写入+落盘仍生效，delivered=false。
        drop(rx);
        st.hub.register_with_name(
            22,
            crossbeam_channel::unbounded().0,
            2,
            (0.0, 64.0, 0.0),
            "Gone".into(),
            "127.0.0.1:4".into(),
        );
        st.drops.load_inventory(22, "Gone");
        let (tx2, rx2) = crossbeam_channel::unbounded::<mc_network::QueuedPacket>();
        drop(rx2);
        st.hub.unregister(22);
        st.hub.register_with_name(22, tx2, 2, (0.0, 64.0, 0.0), "Gone".into(), "127.0.0.1:4".into());
        let r = route(&post("/api/give", r#"{"username":"Gone","item":"stone","count":5}"#), &st);
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["leftover"], 0);
        assert_eq!(v["delivered"], false, "dead outbox must report undelivered");
        // 但背包终态可查（永不丢物品）。
        let inv = route(&get("/api/inventory?username=Gone"), &st);
        let stone_total: i64 = body_json(&inv)["slots"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s[1] == stone as i64)
            .map(|s| s[2].as_i64().unwrap())
            .sum();
        assert!(stone_total >= 5 + 64, "starter stone + given stone must persist, got {stone_total}");
        let _ = std::fs::remove_dir_all(st.drops.save_dir());
    }

    #[test]
    fn kick_removes_online_entry_and_save_respects_dirty() {
        let st = test_state();
        let (tx, rx) = crossbeam_channel::unbounded();
        st.hub.register_with_name(31, tx, 2, (0.0, 64.0, 0.0), "KickMe".into(), "127.0.0.1:5".into());
        assert_eq!(body_json(&route(&get("/api/online"), &st))["count"], 1);
        let r = route(&post("/api/kick", r#"{"username":"KickMe"}"#), &st);
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["kicked"], true);
        let pkt = rx.try_recv().unwrap();
        assert_eq!(pkt.id, mc_network::ADMIN_KICK_PACKET_ID);
        // 干净世界：save 不碰盘。
        let dir = st.world_dir.clone();
        let _ = std::fs::remove_dir_all(&dir);
        let r = route(&post("/api/save", ""), &st);
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["saved"], false);
        assert!(!mc_world::MutableWorld::save_path(&dir, 777).exists());
        // 脏世界：找一格与石头不同的位置落子（基底恰为石头时会保稀疏删条目），
        // save 落盘且 overrides 对得上。
        let y = (60..300)
            .find(|&y| st.mutable.get(1, y, 1) != mc_world::STONE_BLOCK_ID)
            .expect("must find a non-stone cell");
        st.mutable.set(1, y, 1, mc_world::STONE_BLOCK_ID);
        let r = route(&post("/api/save", ""), &st);
        assert_eq!(body_json(&r), serde_json::json!({"ok": true, "saved": true, "overrides": 1}));
        assert!(mc_world::MutableWorld::save_path(&dir, 777).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn items_catalog_json_shape_and_cache() {
        // 形状：ok/count/items，条目含 id/注册名/中文名/分类，全量 1658 不清退。
        let st = test_state();
        let r = route(&get("/api/items"), &st);
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["ok"], true);
        assert_eq!(v["count"], 1658);
        let items = v["items"].as_array().unwrap();
        assert_eq!(items.len(), 1658);
        for it in items {
            assert!(it["id"].is_u64(), "missing id: {it}");
            assert!(it["name"].is_string(), "missing name: {it}");
            assert!(it["name_zh"].is_string(), "missing name_zh: {it}");
            assert!(it["category"].is_string(), "missing category: {it}");
        }
        let stone = items.iter().find(|e| e["name"] == "minecraft:stone").expect("stone in catalog");
        assert_eq!(stone["name_zh"], "石头");
        assert_eq!(stone["category"], "方块");
        // 表外回退：注册名原样、分类“其他”。
        let sword =
            items.iter().find(|e| e["name"] == "minecraft:diamond_sword").expect("sword in catalog");
        assert_eq!(sword["name_zh"], "minecraft:diamond_sword");
        assert_eq!(sword["category"], "其他");
        // 缓存：两次同一指针内容一致（OnceLock 只生成一次）。
        let a = crate::admin_items::items_catalog_json().as_ptr();
        let b = route(&get("/api/items"), &st).body.len();
        assert_eq!(b, crate::admin_items::items_catalog_json().len());
        assert_eq!(a, crate::admin_items::items_catalog_json().as_ptr());
    }

    #[test]
    fn gamemode_endpoint_defaults_survival_and_switches_per_conn() {
        let st = test_state();
        assert_eq!(route(&post("/api/gamemode", r#"{"username":"Nobody","gamemode":"creative"}"#), &st).status, 400);
        assert_eq!(route(&post("/api/gamemode", r#"{"username":"Nobody","gamemode":"spectator"}"#), &st).status, 400);
        let (tx, _rx) = crossbeam_channel::unbounded();
        st.hub.register_with_name(61, tx, 2, (0.0, 64.0, 0.0), "ModeUser".into(), "x".into());
        let online = body_json(&route(&get("/api/online"), &st));
        assert_eq!(online["online"][0]["gamemode"], "survival");
        let r = route(&post("/api/gamemode", r#"{"username":"ModeUser","gamemode":"creative"}"#), &st);
        assert_eq!(body_json(&r)["gamemode"], "creative");
        assert_eq!(body_json(&route(&get("/api/online"), &st))["online"][0]["gamemode"], "creative");
        let r = route(&post("/api/gamemode", r#"{"conn_id":61,"gamemode":"survival"}"#), &st);
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&route(&get("/api/online"), &st))["online"][0]["gamemode"], "survival");
    }

    /// P55 B6：后台不再控制工作台——只有只读会话快照，无开关、无 screen-open。
    /// 游戏内右键恒开 GUI（由 net 层 e2e 覆盖）。
    #[test]
    fn p55_workbench_gui_toggle_and_screen_open_api() {
        let st = test_state();
        let before = body_json(&route(&get("/api/craft9"), &st));
        assert_eq!(before["screen_open"], true);
        assert_eq!(before["menu_id_verified"], true);
        assert_eq!(before["menu_id"], 12);
        // 后台控制接口已删除：未知路径走 404。
        let r = route(&post("/api/workbench-gui", r#"{"enabled":true}"#), &st);
        assert_eq!(r.status, 404);
        let r = route(&post("/api/screen-open", r#"{"conn_id":77}"#), &st);
        assert_eq!(r.status, 404);
    }

    #[test]
    fn recipes_catalog_exposes_all_recipes_and_craft9_sessions() {
        let st = test_state();
        let r = route(&get("/api/recipes"), &st);
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["count"], mc_world::crafting::RECIPES.len() as i64);
        assert_eq!(v["count"], 1185);
        let recipes = v["recipes"].as_array().unwrap();
        let hay = recipes.iter().find(|x| x["name"] == "hay_block").unwrap();
        assert_eq!(hay["result"]["item_id"], mc_registry::item_id("minecraft:hay_block").unwrap() as i64);
        assert_eq!(hay["needs"][0]["item_id"], mc_registry::item_id("minecraft:wheat").unwrap() as i64);
        assert!(hay["needs"][0]["name"].is_string());
        // tag 需求展示口径：stick 是 TAG（木板），name 为 #tagN 并附成员名。
        let stick = recipes.iter().find(|x| x["name"] == "stick").unwrap();
        let tag_need = stick["needs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["item_id"].as_i64().unwrap_or(0) < 0)
            .unwrap();
        assert!(tag_need["name"].as_str().unwrap().starts_with("#tag"));
        assert!(tag_need["members"].as_array().unwrap().len() > 10);
        // P60 形状口径：stick 是竖列 2 格。
        assert_eq!(stick["shaped"], true);
        assert_eq!(stick["shape"].as_array().unwrap().len(), 2);
        assert!(hay["category"].is_string());
        let sessions = body_json(&route(&get("/api/craft9"), &st));
        assert_eq!(sessions["sessions"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn tools_catalog_is_table_driven_and_enchant_endpoint_sets_conn_state() {
        let st = test_state();
        let r = route(&get("/api/tools"), &st);
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["ok"], true);
        assert_eq!(v["tiers"].as_array().unwrap().len(), 7);
        let tools = v["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 6);
        let wood = tools.iter().find(|t| t["name"] == "wooden_pickaxe").unwrap();
        assert_eq!(wood["item_id"], mc_registry::item_id("minecraft:wooden_pickaxe").unwrap() as i64);
        assert_eq!(wood["tier"], 1);
        let blocks = v["blocks"].as_array().unwrap();
        let dia = blocks.iter().find(|b| b["block"] == "minecraft:diamond_ore").unwrap();
        assert_eq!(dia["block_id"], mc_registry::block_id("minecraft:diamond_ore").unwrap() as i64);
        assert_eq!(dia["tier"], 4);
        assert_eq!(dia["fortune"], true);
        // 离线/坏附魔 400；在线设置生效（默认无附魔）。
        assert_eq!(route(&post("/api/tool-enchant", r#"{"username":"Nobody","enchant":"fortune"}"#), &st).status, 400);
        assert_eq!(route(&post("/api/tool-enchant", r#"{"username":"Nobody","enchant":"nope"}"#), &st).status, 400);
        let (tx, _rx) = crossbeam_channel::unbounded();
        st.hub.register_with_name(51, tx, 2, (0.0, 64.0, 0.0), "Miner".into(), "x".into());
        assert_eq!(st.drops.tool_enchant(51), mc_world::tools::ToolEnchant::None);
        let r = route(&post("/api/tool-enchant", r#"{"username":"Miner","enchant":"silk_touch"}"#), &st);
        assert_eq!(body_json(&r)["enchant"], "silk_touch");
        assert_eq!(st.drops.tool_enchant(51), mc_world::tools::ToolEnchant::SilkTouch);
    }

    #[test]
    fn repair_route_is_wired_and_rejects_bad_json() {
        let st = test_state();
        assert_eq!(route(&post("/api/repair", "{oops"), &st).status, 400);
        let tools = body_json(&route(&get("/api/tools"), &st));
        assert!(tools["tools"][0]["max_damage"].is_number());
        assert!(tools["durability"].as_array().unwrap().is_empty());
    }

    #[test]
    fn give_accepts_numeric_item_id_and_inventory_adds_detail() {
        let st = test_state();
        let (tx, _rx) = crossbeam_channel::unbounded();
        st.hub.register_with_name(41, tx, 2, (0.0, 64.0, 0.0), "ItemUser".into(), "127.0.0.1:6".into());
        st.drops.load_inventory(41, "ItemUser");
        // P29 新增：数字 item_id 直发；旧响应形状精确不变（只增请求字段）。
        let dirt = mc_registry::item_id("minecraft:dirt").unwrap() as i32;
        let r = route(&post("/api/give", &format!(r#"{{"username":"ItemUser","item_id":{dirt},"count":5}}"#)), &st);
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r), serde_json::json!({"ok": true, "leftover": 0, "delivered": true}));
        // 数字 id 越界仍 400；item 与 item_id 双缺仍 400。
        let r = route(&post("/api/give", r#"{"username":"ItemUser","item_id":999999,"count":1}"#), &st);
        assert_eq!(r.status, 400);
        let r = route(&post("/api/give", r#"{"username":"ItemUser","count":1}"#), &st);
        assert_eq!(r.status, 400);
        // 复核：slots 旧字段原样 + slots_detail 中文明细。
        let inv = route(&get("/api/inventory?username=ItemUser"), &st);
        assert_eq!(inv.status, 200);
        let v = body_json(&inv);
        assert!(v["slots"].as_array().unwrap().iter().any(|s| s[1] == dirt as i64 && s[2] == 5));
        let det = v["slots_detail"].as_array().unwrap();
        let d = det.iter().find(|e| e["id"] == dirt as i64).expect("dirt in detail");
        assert_eq!(d["name"], "minecraft:dirt");
        assert_eq!(d["name_zh"], "泥土");
        assert_eq!(d["category"], "方块");
        let _ = std::fs::remove_dir_all(st.drops.save_dir());
    }

    /// P51：所有按玩家定位的端点都接受 uuid；旧 username/conn_id 字段继续可用。
    #[test]
    fn endpoints_resolve_player_by_uuid() {
        let st = test_state();
        let name = "UuidUser";
        let uuid = mc_protocol::packets::stable_offline_uuid(name).to_string();
        let (tx, rx) = crossbeam_channel::unbounded();
        st.hub.register_with_uuid(
            71,
            tx,
            2,
            (0.0, 64.0, 0.0),
            name.into(),
            "uuid-addr".into(),
            uuid.clone(),
        );
        st.drops.load_inventory(71, name);
        // /api/online 增 uuid 字段，旧字段不删。
        let online = body_json(&route(&get("/api/online"), &st));
        assert_eq!(online["online"][0]["uuid"], uuid);
        assert_eq!(online["online"][0]["username"], name);
        // give by uuid（大小写/无连字符归一）→ 客户端收到全量背包。
        let compact = uuid.replace('-', "").to_uppercase();
        let r = route(
            &post("/api/give", &format!(r#"{{"uuid":"{compact}","item":"stone","count":3}}"#)),
            &st,
        );
        assert_eq!(r.status, 200);
        assert!(rx.try_recv().is_ok());
        // inventory / gamemode / tool-enchant / kick 都按 uuid 定位。
        let inv = body_json(&route(&get(&format!("/api/inventory?uuid={uuid}")), &st));
        assert_eq!(inv["conn_id"], 71);
        assert_eq!(inv["username"], name);
        let r = route(&post("/api/gamemode", &format!(r#"{{"uuid":"{uuid}","gamemode":"creative"}}"#)), &st);
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["username"], name);
        let r = route(
            &post("/api/tool-enchant", &format!(r#"{{"uuid":"{uuid}","enchant":"fortune"}}"#)),
            &st,
        );
        assert_eq!(r.status, 200);
        assert_eq!(st.drops.tool_enchant(71), mc_world::tools::ToolEnchant::Fortune);
        let (ktx, krx) = crossbeam_channel::unbounded();
        st.hub.register_with_uuid(
            72,
            ktx,
            2,
            (0.0, 64.0, 0.0),
            "KickByUuid".into(),
            "x".into(),
            mc_protocol::packets::stable_offline_uuid("KickByUuid").to_string(),
        );
        let kick_uuid = mc_protocol::packets::stable_offline_uuid("KickByUuid").to_string();
        let r = route(&post("/api/kick", &format!(r#"{{"uuid":"{kick_uuid}"}}"#)), &st);
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["kicked"], true);
        assert_eq!(krx.try_recv().unwrap().id, mc_network::ADMIN_KICK_PACKET_ID);
        // 未知 uuid 400；旧用户名/conn_id 仍生效。
        assert_eq!(route(&post("/api/kick", r#"{"uuid":"00000000-0000-0000-0000-000000000000"}"#), &st).status, 400);
        assert_eq!(route(&post("/api/gamemode", r#"{"username":"UuidUser","gamemode":"survival"}"#), &st).status, 200);
        let _ = std::fs::remove_dir_all(st.drops.save_dir());
    }

    /// P53：日期 → 天数映射（epoch=0，月份边界正确）。
    #[test]
    fn date_to_stat_day_maps_epoch_and_modern_dates() {
        assert_eq!(date_to_stat_day("1970-01-01"), Some(0));
        assert_eq!(date_to_stat_day("1970-01-02"), Some(1));
        assert_eq!(date_to_stat_day("2000-01-01"), Some(10957));
        assert_eq!(date_to_stat_day("2026-11-27"), Some(WorldStoreDay::day(2026, 11, 27)));
        assert_eq!(date_to_stat_day("2026-13-01"), None);
        assert_eq!(date_to_stat_day("bad"), None);
    }

    // 参考值独立算一次，避免测试与被测函数共用同一实现。
    struct WorldStoreDay;
    impl WorldStoreDay {
        fn day(y: i64, m: i64, d: i64) -> u32 {
            let mut total = 0i64;
            for year in 1970..y {
                total += if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) { 366 } else { 365 };
            }
            let days = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
            for month in 1..m {
                total += days[(month - 1) as usize];
                if month == 2 && y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) {
                    total += 1;
                }
            }
            (total + d - 1) as u32
        }
    }

    /// P53 A1/A2/A7：`/api/xp`、`/api/online`、`/api/set-food`、`/api/stats` 全链路。
    #[test]
    fn p53_admin_endpoints_report_and_mutate_state() {
        let st = test_state();
        st.drops.set_p53_features(true, true, false, true);
        let uuid = mc_protocol::packets::stable_offline_uuid("P53Admin").to_string();
        let (tx, rx) = crossbeam_channel::unbounded();
        st.hub.register_with_uuid(81, tx, 2, (0.0, 64.0, 0.0), "P53Admin".into(), "x".into(), uuid.clone());
        st.drops.load_inventory_with_uuid(81, "P53Admin", &uuid);
        st.drops.set_player_identity(81, &uuid);

        let r = route(&post("/api/xp", r#"{"username":"P53Admin","amount":9}"#), &st);
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["total_xp"], 9);
        assert_eq!(rx.try_recv().unwrap().id, mc_protocol::packets::PLAY_SET_EXPERIENCE_S2C_ID);
        let r = route(&post("/api/set-food", r#"{"username":"P53Admin","food":7,"saturation":2.5}"#), &st);
        assert_eq!(r.status, 200);
        assert_eq!(rx.try_recv().unwrap().id, mc_protocol::packets::PLAY_SET_HEALTH_S2C_ID);
        let online = body_json(&route(&get("/api/online"), &st));
        let p = &online["online"][0];
        assert_eq!(p["xp"], 9);
        assert_eq!(p["food"], 7);
        assert_eq!(p["saturation"], 2.5);

        // 统计只本地累积，不发 awrard_stats（队列里没有 0x03）。
        st.drops.record_stat(81, mc_world::store::stat_id::MINED);
        st.drops.record_stat(81, mc_world::store::stat_id::DEATHS);
        let r = route(&get("/api/stats?uuid="), &st);
        assert_eq!(r.status, 400, "empty uuid is rejected");
        let r = route(&get(&format!("/api/stats?uuid={uuid}")), &st);
        assert_eq!(r.status, 200);
        let stats = body_json(&r)["stats"].as_array().unwrap().clone();
        assert_eq!(stats.len(), 2);
        assert_eq!(stats[0]["stat_id"], mc_world::store::stat_id::MINED as i64);
        assert_eq!(stats[0]["count"], 1);
        assert!(rx.try_recv().is_err(), "A7 must not send packets");
        let _ = std::fs::remove_dir_all(st.drops.save_dir());
    }

    /// P53 A4：后台切模式/附魔后落盘，换 conn 同名/同 UUID 重进仍生效。
    #[test]
    fn p53_settings_persist_across_reconnect() {
        let st = test_state();
        st.drops.set_p53_features(false, false, true, false);
        st.drops.set_hub(Arc::clone(&st.hub)); // serve() 在生产启动期注入
        let uuid = mc_protocol::packets::stable_offline_uuid("Reconnect").to_string();
        st.hub.register_with_uuid(91, crossbeam_channel::unbounded().0, 2, (0.0, 64.0, 0.0), "Reconnect".into(), "x".into(), uuid.clone());
        st.drops.load_inventory_with_uuid(91, "Reconnect", &uuid);
        assert_eq!(route(&post("/api/gamemode", r#"{"username":"Reconnect","gamemode":"creative"}"#), &st).status, 200);
        assert_eq!(route(&post("/api/tool-enchant", r#"{"username":"Reconnect","enchant":"silk_touch"}"#), &st).status, 200);
        let disk = st.drops.with_inventory(91, |inv| (inv.persisted_gamemode(), inv.persisted_tool_enchant())).unwrap();
        assert_eq!(disk, (1, 2));
        st.drops.unload_inventory(91, "Reconnect");
        st.hub.unregister(91);
        // 同名 + 同 UUID 重进：以落盘值作为权威内存初值。
        st.hub.register_with_uuid(92, crossbeam_channel::unbounded().0, 2, (0.0, 64.0, 0.0), "Reconnect".into(), "x".into(), uuid.clone());
        st.drops.load_inventory_with_uuid(92, "Reconnect", &uuid);
        st.drops.apply_persisted_settings(92);
        assert_eq!(st.hub.gamemode(92), mc_network::broadcast::GameMode::Creative);
        assert_eq!(st.drops.tool_enchant(92), mc_world::tools::ToolEnchant::SilkTouch);
        let p = &body_json(&route(&get("/api/online"), &st))["online"][0];
        assert_eq!(p["persisted_gamemode"], "creative");
        assert_eq!(p["persisted_tool_enchant"], "silk_touch");
        let _ = std::fs::remove_dir_all(st.drops.save_dir());
    }
}
