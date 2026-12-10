//! broadcast 类型层：排队包/游戏模式/合并键/连接条目/在线快照/玩家实体快照与常量。
//!
//! 纯类型与常量定义，无 `BroadcastHub` 方法实现（见 `hub`/`presence`/`fanout`/`events`）。

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::Instant;

/// 排队给其它连接 `play_loop` 代写的原始 S2C 包（包 ID + 未压缩包体；
///
/// 接收方用自己的 `threshold` 经 `write_packet_any` 写出）。
#[derive(Debug, Clone)]
pub struct QueuedPacket {
    pub id: i32,
    pub body: Vec<u8>,
}

/// P47 游戏模式：默认生存；创造模式即时破坏不扣物品、放置不消耗手持。
/// P82 飞行能力已落地（Player Abilities 0x41 真发包，见 `player_abilities`）：
/// 创造下发 flags `0x0D`（无敌+允许飞+创造）、生存下发 `0x00`；服务端仍做权威校验
/// （飞行位只影响客户端表现，移动/挖掘判定不动）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GameMode {
    #[default]
    Survival,
    Creative,
}

impl GameMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Survival => "survival",
            Self::Creative => "creative",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "survival" | "survive" | "0" => Some(Self::Survival),
            "creative" | "creativity" | "1" => Some(Self::Creative),
            _ => None,
        }
    }
}

/// P54 A3：合并队列的键 = (chunk_x, chunk_z, section_y, x, y, z)；
/// 只在同 chunk 同 section 的**同一格**上合并 `BlockUpdate`，绝不合 Ack/其它包。
pub(super) type MergeKey = (i32, i32, i16, i32, i32, i32);

#[derive(Default)]
pub(super) struct PendingOutbox {
    pub(super) queue: VecDeque<QueuedPacket>,
    /// MergeKey → queue 下标（替换后包序位置保持不变）。
    pub(super) index: HashMap<MergeKey, usize>,
}

pub(super) struct HubConn {
    pub(super) tx: crossbeam_channel::Sender<QueuedPacket>,
    /// P54 A3：默认空；只有 `throttle` 打开时 `broadcast` 才写这里。
    pub(super) pending: Mutex<PendingOutbox>,
    pub(super) radius: i32,
    pub(super) gamemode: GameMode,
    pub(super) pos: (f64, f64, f64),
    /// P25 管理面板：Join 完成时的用户名（大小写精确匹配即显示名）。
    pub(super) username: String,
    /// P51：稳定身份 UUID 字符串（离线用户名派生；旧 `register` 入口为空串）。
    pub(super) uuid: String,
    /// P25 管理面板：对端地址（`SocketAddr` 字符串形式，仅展示/诊断用）。
    pub(super) addr: String,
    /// P25 管理面板：注册时刻（`snapshot` 由此算在线时长）。
    pub(super) since: Instant,
    /// P99：最近一次 KeepAlive 发送的 (seq, 时刻)；回显序号匹配才测 RTT，未测为 None。
    pub(super) keepalive_sent: Option<(i64, Instant)>,
    /// P99：EMA 平滑后的 Tab 延迟（毫秒）；首次回显前为 None（快照报 0）。
    pub(super) latency_ms: Option<i32>,
    /// P99：头槽（背包 5）是否穿戴，Join 时快照一次（见 `player_info` 模块头）。
    pub(super) hat: bool,
}

/// P25 管理面板在线条目（`snapshot` 快照的一行；`pos` 为 hub 记录的最近位置）。
#[derive(Debug, Clone)]
pub struct OnlineEntry {
    pub conn_id: u64,
    pub username: String,
    /// P51：稳定 UUID（规范小写字符串）；旧注册入口为空串。
    pub uuid: String,
    pub addr: String,
    pub pos: (f64, f64, f64),
    pub radius: i32,
    /// P47 新增字段：旧字段不变，只增 gamemode。
    pub gamemode: GameMode,
    /// 注册至今的秒数（快照时刻计算）。
    pub online_secs: u64,
    /// P99：EMA 平滑延迟毫秒（首次 KeepAlive 回显前为 0）。
    pub latency_ms: i32,
    /// P99：Join 快照的头槽穿戴标记（背包 5 非空为 true）。
    pub hat: bool,
}

/// P25 管理面板踢人信号：不是真实包 ID（真实包 ID 均为非负 varint），
/// `play_loop` 在 `drain_outbox` 看到它即主动退出走统一清理路径
/// （`unload`/`unregister`/`Disconnect`，与断线完全一致）。
/// 这就是计划 §6.4 的备选"admin 指令通道"：不断线猜包、不手写踢出包体。
pub const ADMIN_KICK_PACKET_ID: i32 = -1;

/// P54 A3：每连接合并队列默认上限（纯服务端背压参数）。
pub const DEFAULT_BROADCAST_MAX_QUEUE: usize = 256;

/// P43：一个连接对外的玩家实体快照（位置/朝向随 C2S 移动包更新）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerEntityState {
    /// 对外唯一实体 id（不等于 1，也不与掉落/经验球 id 冲突）。
    pub entity_id: i32,
    pub uuid: u128,
    pub pos: (f64, f64, f64),
    pub yaw: f32,
    pub pitch: f32,
}

/// P78 聊天广播节流默认：两次成功广播的最短间隔（毫秒，防刷屏）。
/// 只约束服务端入口（`/api/say`、管理后台群发）；join/quit 公告是服务端事件，不限。
pub const DEFAULT_CHAT_MIN_INTERVAL_MS: u64 = 1000;

/// P97 聊天日志环形缓冲容量（内存保留最近 N 条玩家聊天 + 后台 say）。
pub const DEFAULT_CHAT_LOG_CAPACITY: usize = 200;

/// P97 聊天日志条目（admin `GET /api/chatlog` 直出；join/quit 公告不入日志）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatLogEntry {
    /// unix 毫秒时间戳（记录时刻）。
    pub ts_ms: u64,
    /// 发送者名：玩家聊天是用户名；后台 say 是 `"server"`。
    pub sender: String,
    /// 原始聊天文本（不含 `<名字>` 装饰前缀）。
    pub text: String,
    /// 来源：`"player"`（C2S chat）或 `"say"`（`/api/say`、`/api/broadcast`）。
    pub source: String,
}
