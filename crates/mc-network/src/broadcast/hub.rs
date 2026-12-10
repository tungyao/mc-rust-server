//! broadcast 注册表层：`BroadcastHub` struct 定义与连接注册/快照/查找/注销/位姿方法。
//!
//! 玩家实体互见（P43）与挖掘动画目标（P84）的状态字段也在本 struct 上，
//! 方法实现见 `presence`；扇出/节流方法见 `fanout`；事件公告见 `events`。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
use std::sync::{Mutex, RwLock};
use std::time::Instant;

use super::types::{
    GameMode, HubConn, OnlineEntry, PendingOutbox, QueuedPacket, DEFAULT_BROADCAST_MAX_QUEUE,
};

/// 全服共享的广播 hub（`Arc` 进 `NetConfig`/`PlayOptions`）。
pub struct BroadcastHub {
    pub(super) conns: RwLock<HashMap<u64, HubConn>>,
    /// P54 A3：限流开关（默认关，改包序有风险，等真机 §5 双开包流确认）。
    pub(super) throttle: AtomicBool,
    /// 每个接收连接最多排多少个包；满后**新包**丢弃（BlockUpdate 合并不占新槽）。
    pub(super) max_queue: AtomicUsize,
    pub(super) queued: AtomicU64,
    pub(super) dropped: AtomicU64,
    pub(super) merged_blocks: AtomicU64,
    /// P43：`owner_conn_id → 该玩家对外的实体快照`；只在开关打开时登记。
    pub(super) players: RwLock<HashMap<u64, super::types::PlayerEntityState>>,
    /// P84：`owner_conn_id → 进行中的挖掘目标`（START 登记，供 ABORT/STOP/
    /// 换目标/断线发 stage 255 取消；创造/Q 扔从不登记，见 `login_route`）。
    /// 只在 `destroy_stage` 开关打开时写入，旧包流不受影响。
    pub(super) dig_targets: RwLock<HashMap<u64, (i32, i32, i32)>>,
    /// P78：上次成功聊天广播的 unix millis（`/api/say` 防刷屏节流门）；join/quit 公告不走这里。
    pub(super) chat_last_ms: AtomicU64,
    /// P78：两次成功聊天广播的最短间隔（毫秒，默认 1000，可调；0 = 不限）。
    pub(super) chat_min_interval_ms: AtomicU64,
    /// P97：聊天日志环形缓冲（最近 `DEFAULT_CHAT_LOG_CAPACITY` 条）。
    pub(super) chat_log: RwLock<std::collections::VecDeque<super::types::ChatLogEntry>>,
    /// P43：`viewer_conn_id → 已发给该视者的玩家实体 id`（独立的 known 集，
    /// 绝不复用 `DropState::known`，后者只跟踪 item/orb，差集兜底会误删玩家）。
    pub(super) player_known: RwLock<HashMap<u64, HashSet<i32>>>,
    /// P85：Tab 头尾文案模板 + 队伍表（状态与逻辑见 `tab_team::TabTeamState`，
    /// 本文件只存字段；`broadcast_tab_list` / 队伍扇出走 `tab_team.rs`）。
    pub(crate) tab_teams: crate::tab_team::TabTeamState,
    /// P86：记分板 objectives/scores/displays（状态与逻辑见 `scoreboard::ScoreboardState`，
    /// 本文件只存字段；扇出走 `scoreboard.rs`）。
    pub(crate) scoreboards: crate::scoreboard::ScoreboardState,
}

impl std::fmt::Debug for BroadcastHub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BroadcastHub").field("len", &self.len()).finish()
    }
}

impl BroadcastHub {
    pub fn new() -> Self {
        Self {
            conns: RwLock::new(HashMap::new()),
            throttle: AtomicBool::new(false),
            max_queue: AtomicUsize::new(DEFAULT_BROADCAST_MAX_QUEUE),
            queued: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            merged_blocks: AtomicU64::new(0),
            players: RwLock::new(HashMap::new()),
            dig_targets: RwLock::new(HashMap::new()),
            player_known: RwLock::new(HashMap::new()),
            tab_teams: crate::tab_team::TabTeamState::default(),
            scoreboards: crate::scoreboard::ScoreboardState::default(),
            chat_last_ms: AtomicU64::new(0),
            chat_min_interval_ms: AtomicU64::new(super::types::DEFAULT_CHAT_MIN_INTERVAL_MS),
            chat_log: RwLock::new(std::collections::VecDeque::new()),
        }
    }

    /// P54 A3：默认合并队列上限（纯服务端参数，可由 admin 调整）。
    pub const DEFAULT_MAX_QUEUE: usize = 256;

    /// 当前在线连接数（测试/诊断用）。
    pub fn len(&self) -> usize {
        self.conns.read().unwrap_or_else(|p| p.into_inner()).len()
    }

    pub fn contains(&self, conn_id: u64) -> bool {
        self.conns.read().unwrap_or_else(|p| p.into_inner()).contains_key(&conn_id)
    }

    /// 视者自己的位置快照与半径（玩家实体视距判定用）。
    pub fn conn_pos(&self, conn_id: u64) -> Option<((f64, f64, f64), i32)> {
        self.conns.read().unwrap_or_else(|p| p.into_inner())
            .get(&conn_id).map(|c| (c.pos, c.radius))
    }

    /// 注册连接的写队列（Join 序列完成后、进 `play_loop` 前调用，保证接收方
    /// 已持有完整视距区块，广播包不会排在区块包前面）。
    pub fn register(
        &self,
        conn_id: u64,
        tx: crossbeam_channel::Sender<QueuedPacket>,
        radius: i32,
        pos: (f64, f64, f64),
    ) {
        self.register_with_name(conn_id, tx, radius, pos, String::new(), String::new());
    }

    /// P25：带用户名/地址的注册（Play Join 完成后调用；旧 `register` 保留给旧单测）。
    /// 无 UUID 信息，快照的 `uuid` 为空串（旧调用方语义不变）。
    pub fn register_with_name(
        &self,
        conn_id: u64,
        tx: crossbeam_channel::Sender<QueuedPacket>,
        radius: i32,
        pos: (f64, f64, f64),
        username: String,
        addr: String,
    ) {
        self.register_with_uuid(conn_id, tx, radius, pos, username, addr, String::new());
    }

    /// P51：带稳定 UUID 的注册（生产入口使用；用户名仍保留展示/兼容）。
    pub fn register_with_uuid(
        &self,
        conn_id: u64,
        tx: crossbeam_channel::Sender<QueuedPacket>,
        radius: i32,
        pos: (f64, f64, f64),
        username: String,
        addr: String,
        uuid: String,
    ) {
        self.conns
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .insert(
                conn_id,
                HubConn {
                    tx,
                    pending: Mutex::new(PendingOutbox::default()),
                    radius,
                    pos,
                    gamemode: GameMode::Survival,
                    username,
                    uuid,
                    addr,
                    since: Instant::now(),
                    keepalive_sent: None,
                    latency_ms: None,
                    hat: false,
                },
            );
    }

    /// P25：在线快照（读锁内只做内存拷贝，丢锁后算时长；调用方拿到快照后再
    /// `unicast`/`broadcast`，绝不在持 hub 读锁时调它们，见计划 §6.2）。
    pub fn snapshot(&self) -> Vec<OnlineEntry> {
        let now = Instant::now();
        self.conns
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|(id, c)| OnlineEntry {
                conn_id: *id,
                username: c.username.clone(),
                uuid: c.uuid.clone(),
                addr: c.addr.clone(),
                pos: c.pos,
                radius: c.radius,
                gamemode: c.gamemode,
                online_secs: now.duration_since(c.since).as_secs(),
                latency_ms: c.latency_ms.unwrap_or(0),
                hat: c.hat,
            })
            .collect()
    }

    /// P25：按用户名精确匹配（大小写敏感）找 conn_id；重名/离线返回 `None`。
    /// 离线模式同名即同一身份：先后上线只会留一个 hub 条目（旧连接退出即注销），
    /// 同时在线的同名连接取 conn_id 最大者（最新注册）。
    pub fn find_conn_by_name(&self, username: &str) -> Option<u64> {
        self.conns
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|(_, c)| c.username == username)
            .map(|(id, _)| *id)
            .max()
    }

    /// P51：按稳定 UUID 查在线连接（大小写/连字符归一，按 UUID 值比较）。
    /// 旧注册入口的 UUID 为空串，不会被误匹配。同时在线同一身份取最新 conn_id。
    pub fn find_conn_by_uuid(&self, uuid: &str) -> Option<u64> {
        let wanted = uuid::Uuid::parse_str(uuid.trim()).ok()?;
        self.conns
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|(_, c)| uuid::Uuid::parse_str(&c.uuid).ok() == Some(wanted))
            .map(|(id, _)| *id)
            .max()
    }

    /// 注销连接（`enter_play_with_options` 退出路径，与 `Disconnect` 投递同点，
    /// 覆盖所有退出分支；重复注销无害）。
    pub fn unregister(&self, conn_id: u64) {
        self.conns.write().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        // P43：与该连接绑定的玩家实体/known 一并清理（先摘掉其它视者 known 里的
        // 残留 id，调用方在此之前已广播 RemoveEntities，这里只做状态收尾）。
        // 先放掉 players 写锁再拿 player_known 写锁（同 `enable_player` 的锁序，避免嵌套）。
        let removed = self.players.write().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        if let Some(state) = removed {
            for ids in self.player_known.write().unwrap_or_else(|p| p.into_inner()).values_mut() {
                ids.remove(&state.entity_id);
            }
        }
        self.player_known.write().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        // P84：进行中挖掘目标一并清除（残留 255 由断线路径的 `cancel_dig_overlay`
        // 先发，这里只清状态；开关关时从无登记，无操作）。
        self.dig_targets.write().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
    }

    /// 全部已登记视者的 conn_id（断开广播 Remove 用）。
    pub fn conn_ids(&self) -> Vec<u64> {
        self.conns.read().unwrap_or_else(|p| p.into_inner()).keys().copied().collect()
    }

    /// 更新接收视距快照（每个移动包后调用；只改本连接条目，写锁极短）。
    pub fn update_pos(&self, conn_id: u64, pos: (f64, f64, f64)) {
        if let Some(c) = self.conns.write().unwrap_or_else(|p| p.into_inner()).get_mut(&conn_id) {
            c.pos = pos;
        }
    }

    /// P47：设置本连接游戏模式（管理面板调用）；离线返回 false。
    pub fn set_gamemode(&self, conn_id: u64, mode: GameMode) -> bool {
        if let Some(c) = self.conns.write().unwrap_or_else(|p| p.into_inner()).get_mut(&conn_id) {
            c.gamemode = mode;
            true
        } else {
            false
        }
    }

    /// P47：读取连接游戏模式（无 hub 的旧入口按生存处理，由调用方 `unwrap_or_default`）。
    pub fn gamemode(&self, conn_id: u64) -> GameMode {
        self.conns
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(&conn_id)
            .map(|c| c.gamemode)
            .unwrap_or_default()
    }

    /// P99：记一次 KeepAlive 发送（seq 不动，只记发送时刻供回显测 RTT）。
    /// 连接未注册（Join 序列里 hub 尚未登记）时无操作，调用方在注册后补记首跳。
    pub fn note_keepalive_sent(&self, conn_id: u64, seq: i64, at: Instant) {
        if let Some(c) = self.conns.write().unwrap_or_else(|p| p.into_inner()).get_mut(&conn_id) {
            c.keepalive_sent = Some((seq, at));
        }
    }

    /// P99：收到 KeepAlive 回显后测 RTT 并 EMA 平滑存入快照（见 `player_info`）。
    /// 序号与最近发送不一致（迟到/重复回显）时不更新、只返回当前平滑值；
    /// 从未测得时返回 0（快照口径：首次回显前发 0）。返回当前 Tab 延迟毫秒。
    pub fn note_keepalive_echo(&self, conn_id: u64, echo: i64, at: Instant) -> i32 {
        let mut guard = self.conns.write().unwrap_or_else(|p| p.into_inner());
        let Some(c) = guard.get_mut(&conn_id) else { return 0 };
        if let Some((seq, sent)) = c.keepalive_sent {
            if seq == echo {
                let sample = crate::player_info::rtt_ms(sent, at);
                let smoothed = crate::player_info::smoothed_latency_ms(c.latency_ms, sample);
                c.latency_ms = Some(smoothed);
                c.keepalive_sent = None;
                return smoothed;
            }
        }
        c.latency_ms.unwrap_or(0)
    }

    /// P99：设置头槽穿戴标记（Join 时按背包 5 快照；离线返回 false）。
    pub fn set_hat(&self, conn_id: u64, hat: bool) -> bool {
        if let Some(c) = self.conns.write().unwrap_or_else(|p| p.into_inner()).get_mut(&conn_id) {
            c.hat = hat;
            true
        } else {
            false
        }
    }
}
