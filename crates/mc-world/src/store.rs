//! store: P36 世界存储原型 —— 自有格式（redb），**不做 Anvil 兼容**。
//!
//! 前提：`WorldGen` 确定性，地形本身不入盘；只存"与基底不同的方块"（稀疏 override）、
//! 玩家背包/XP、成长计时与一条逻辑编辑日志。磁盘真相源是单个 redb 文件
//! `world/state-<seed>.redb`（每 seed 一个库，延续 P17/P18 的 seed 隔离习惯）。
//!
//! P36.2 起本模块接入生产路径：`main.rs` 启动时打开/迁移本库，`MutableWorld` 把编辑
//! 暂存为 [`BlockEdit`]，`persist.rs` 的 60s/断线/退出触发点用一个写事务把
//! `blocks` + `journal` 落盘；玩家背包/XP 由 `DropState` 经 [`WorldStore::save_player`]
//! 写同一库。协议发包与权威判定逻辑不变，旧格式可通过配置开关回退。
//! 生产落地与迁移分阶段见 `docs/world-storage-plan.md`。
//!
//! 关键取舍：
//! - 选 `redb`（纯 Rust、MVCC、ACID、零拷贝读）而非自造 Anvil / LSM / 列式压缩格式；
//!   单写者 + 多读者并发模型天然匹配"net 线程写、ECS 读"的现状。
//! - 每个 flush 是一个 redb 写事务：崩溃时旧超级块仍有效，不需要 tmp+rename。
//! - `journal` 是逻辑编辑日志（事件溯源），`blocks`/`players`/`timers` 是同一事务内
//!   更新的物化视图；`blocks` 提供 O(log N) 随机读，`journal` 提供重放/审计/未来 undo。

use std::collections::HashMap;
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use redb::{Database, ReadableTable, TableDefinition, WriteTransaction};

use crate::inventory::{PlayerInventory, SLOT_COUNT};
use crate::mutable::WORLD_TOP_Y;
use crate::MIN_Y;

// ---------------------------------------------------------------------------
// schema 常量与表定义
// ---------------------------------------------------------------------------

/// 本原型的 on-disk schema 版本；不兼容变更必须递增并由迁移工具处理。
pub const SCHEMA_VERSION: u32 = 1;
/// 写入 meta 的格式标识，便于未来识别"这个库是哪个实现写的"。
pub const GENERATOR: &str = "mc-world::store redb v1 (P36 prototype)";

const META: TableDefinition<&str, &[u8]> = TableDefinition::new("meta");
const BLOCKS: TableDefinition<&[u8], &[u8]> = TableDefinition::new("blocks");
const JOURNAL: TableDefinition<u64, &[u8]> = TableDefinition::new("journal");
const PLAYERS: TableDefinition<&str, &[u8]> = TableDefinition::new("players");
const TIMERS: TableDefinition<&[u8], &[u8]> = TableDefinition::new("timers");
/// P53 A7：本地统计表（无客户端包）。key = `uuid|stat_id|day_bucket`，value = u64；
/// 同时按用户名写兼容镜像键（与 players 表同口径），旧库缺表视为空。
const STATS: TableDefinition<&str, u64> = TableDefinition::new("stats");
/// P54 A8：工作台会话快照表（逻辑容器 id → 10 槽快照 + owner/last_saved）。
/// key = `craft9|<uuid>|<x>,<y>,<z>`；旧库缺表按空处理，不递增 SCHEMA_VERSION
/// （与 P53 `stats` 表同样只增不删，v4 存档/stats 布局逐字节不变）。
const BLOCK_ENTITIES: TableDefinition<&str, &[u8]> = TableDefinition::new("block_entities");
/// P103：per-player 成就进度表（独立于 `players` 记录，不改其 v1–v4 布局）。
/// key = 身份（稳定 UUID 主键 / 用户名镜像键，与 `stats` 表同口径），
/// value = 编码条目（见 `encode_advancements`）；旧库缺表视为空，
/// 不递增 SCHEMA_VERSION（与 P53 `stats` / P54 `block_entities` 同先例）。
const ADVANCEMENTS: TableDefinition<&str, &[u8]> = TableDefinition::new("advancements");
/// P114：per-player 活跃药水效果表（独立于 `players` 记录，不改其 v1–v5 布局）。
/// key = 身份（稳定 UUID 主键 / 用户名镜像键，与 `stats` 表同口径），
/// value = 效果快照（见 `p114::encode_mob_effects`）；旧库缺表视为空，
/// 不递增 SCHEMA_VERSION（与 P53 `stats` / P103 `advancements` 同先例）。
const MOB_EFFECTS: TableDefinition<&str, &[u8]> = TableDefinition::new("mob_effects");
/// P121：per-村民交易状态表（独立于 `entities` 记录，不改其 v1 布局）。
/// key = 村民 entity_id（i32，与 `entities` 表同命名空间），
/// value = 交易快照（见 `p121::encode_trade_state`）；旧库缺表视为空（默认满库存），
/// 不递增 SCHEMA_VERSION（与 P102 `entities` / P114 `mob_effects` 同先例：
/// 独立小表可按实体单键即时写，交易成功不必重写整张 mob 表）。
const TRADE_STATES: TableDefinition<i32, &[u8]> = TableDefinition::new("trade_states");
/// P130：per (村民, 玩家身份) 声望表（扩 `trade_states` 体系的新键前缀表）。
/// key = `rep|<entity_id>|<identity>`，value = 声望小 codec（见 `p130`）；
/// 旧库缺表视为空（默认声望 0），不递增 SCHEMA_VERSION，与 P121 同先例。
const TRADE_REPUTATIONS: TableDefinition<&str, &[u8]> = TableDefinition::new("trade_reputations");

/// stat_id 是本服内部口径（不占用客户端 stat 注册表，也不发包）。
pub mod stat_id {
    pub const MINED: u32 = 1;
    pub const PLACED: u32 = 2;
    pub const DEATHS: u32 = 3;
}

const META_SCHEMA: &str = "schema";
const META_SEED: &str = "seed";
const META_SEQ: &str = "journal_seq";
const META_TICK: &str = "tick_offset";
const META_GENERATOR: &str = "generator";
/// P54 A6：全局时间/天气（缺省 = 1000 tick / 晴）。
const META_WORLD_TIME: &str = "world_time";
const META_WEATHER: &str = "weather";
/// P122 自动昼夜循环位置（缺键 = 旧档，按第 0 段兼容恢复；值均为 u64 BE）。
const META_WORLD_ELAPSED: &str = "world_elapsed";
const META_WEATHER_SEGMENT: &str = "weather_segment";
const META_WEATHER_SEGMENT_WEATHER: &str = "weather_seg_weather";
const META_WEATHER_SEGMENT_LEFT: &str = "weather_seg_left";
const META_WEATHER_MANUAL_LEFT: &str = "weather_manual_left";
const META_WEATHER_UNTIL: &str = "weather_until";
/// P124 gamerule 四条真系统（meta 四键组，与 P122 六键组同先例：世界级单例
/// 元数据；缺键 = 原版默认，值 u64 0/1 与 `world_time`/`weather` 同编码）。
const META_GAMERULE_DO_DAYLIGHT_CYCLE: &str = "gamerule_do_daylight_cycle";
const META_GAMERULE_DO_WEATHER_CYCLE: &str = "gamerule_do_weather_cycle";
const META_GAMERULE_MOB_GRIEFING: &str = "gamerule_mob_griefing";
const META_GAMERULE_KEEP_INVENTORY: &str = "gamerule_keep_inventory";

/// 日志操作码（与 `Op` 一一对应，落盘 u8）。
pub mod op_code {
    pub const BLOCK_SET: u8 = 1;
    pub const BLOCK_CLEAR: u8 = 2;
    pub const PLAYER_SAVE: u8 = 3;
    pub const TIMER_SET: u8 = 4;
    /// P39：删除一条 timer（挖掉/到期/骨粉长树时清理）。
    pub const TIMER_CLEAR: u8 = 5;
}

/// 逻辑编辑类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    BlockSet,
    BlockClear,
    PlayerSave,
    TimerSet,
    /// P39：timer 行被删除，`new=u16::MAX` 表示删除条目。
    TimerClear,
}

impl Op {
    fn code(self) -> u8 {
        match self {
            Op::BlockSet => op_code::BLOCK_SET,
            Op::BlockClear => op_code::BLOCK_CLEAR,
            Op::PlayerSave => op_code::PLAYER_SAVE,
            Op::TimerSet => op_code::TIMER_SET,
            Op::TimerClear => op_code::TIMER_CLEAR,
        }
    }

    fn from_code(c: u8) -> Result<Self, StoreError> {
        match c {
            op_code::BLOCK_SET => Ok(Op::BlockSet),
            op_code::BLOCK_CLEAR => Ok(Op::BlockClear),
            op_code::PLAYER_SAVE => Ok(Op::PlayerSave),
            op_code::TIMER_SET => Ok(Op::TimerSet),
            op_code::TIMER_CLEAR => Ok(Op::TimerClear),
            other => Err(StoreError::BadRecord(format!("unknown journal op {other}"))),
        }
    }
}

/// 一条可重放的编辑记录（33 字节定长值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JournalRecord {
    pub seq: u64,
    pub op: Op,
    /// 编辑发生时的全局 tick（生长计时恢复用；玩家背包/迁移可为 0）。
    pub tick: u64,
    /// conn_id；系统产生的编辑（ticker / 迁移）为 0。
    pub actor: u64,
    pub pos: (i32, i32, i32),
    /// 旧值（方块 ID / timer kind）；无旧值为 u16::MAX。
    pub old: u16,
    /// 新值（方块 ID / timer stage）；`BlockClear` 用 u16::MAX 表示删除条目。
    pub new: u16,
}

/// 成长计时种类：与 §5.18–20 的作物/树苗/树叶观察一一对应。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimerKind {
    Crop = 1,
    Sapling = 2,
    Leaf = 3,
}

impl TimerKind {
    fn code(self) -> u8 {
        self as u8
    }

    fn from_code(c: u8) -> Result<Self, StoreError> {
        match c {
            1 => Ok(TimerKind::Crop),
            2 => Ok(TimerKind::Sapling),
            3 => Ok(TimerKind::Leaf),
            other => Err(StoreError::BadRecord(format!("unknown timer kind {other}"))),
        }
    }
}

/// 一条持久化的成长计时（10 字节定长值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimerRecord {
    pub kind: TimerKind,
    pub pos: (i32, i32, i32),
    /// 种下/登记时的全局 tick。配合 meta 的 `tick_offset` 跨重启续算。
    pub planted_tick: u64,
    pub stage: u8,
    /// 作物规格 ID（未来按 `CropSpec` 查表；原型直接存编号）。
    pub spec: u8,
}

mod mobs; // P102：redb `entities` 表（活体生物；旧库缺表按空）
mod p54;
mod p103;
mod p114; // P114：redb `mob_effects` 表（活跃药水效果；旧库缺表按空）
mod p121; // P121：redb `trade_states` 表（村民交易状态；旧库缺表按满库存默认）
mod p124; // P124：redb meta gamerule 四键组（世界级单例；旧库缺键按原版默认）
mod p130; // P130：redb `trade_reputations` 表（村民逐人声望；旧库缺表按 0 声望默认）
pub use p130::villager_reputation_key;
pub use p54::{
    anvil_session_key, brew_session_key, campfire_state_key, chest_state_key, craft_container_key,
    enchant_session_key, ender_chest_key, furnace_session_key, smith_session_key, stone_session_key,
    CraftSnapshot,
    WorldTimeCycleRecord,
};

/// 一条待刷盘的方块编辑（内存热层 → redb 的桥）。
///
/// `old`/`new` 采用 override 口径：`u16::MAX` = 没有 override（回落到确定性基底）。
/// `new == u16::MAX` 表示设回基底值，刷盘时记 `BlockClear`；否则记 `BlockSet`。
/// `actor` 是 conn_id（系统/ticker/未标注的调用方为 0），`tick` 是全局物理 tick。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockEdit {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub old: u16,
    pub new: u16,
    pub actor: u64,
    pub tick: u64,
}

/// 一次性迁移报告（写 `world/migration-<seed>.json`，失败只影响诊断）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationReport {
    pub seed: i64,
    /// 本次启动是否真的执行了迁移（以 redb 库新建为唯一判据）。
    pub ran: bool,
    /// 迁入的 P17W 方块条数。
    pub blocks: usize,
    /// 迁入的 P18I 玩家用户名。
    pub players: Vec<String>,
    /// 已改名为 `.bak` 的旧文件数。
    pub renamed: usize,
    /// redb 已存在但旧文件仍在（按设计忽略，供调用方 warn）。
    pub legacy_ignored: usize,
    /// Unix 秒；仅诊断用，不引 chrono。
    pub timestamp: u64,
}

impl MigrationReport {
    fn skipped(seed: i64, legacy_ignored: usize) -> Self {
        Self {
            seed,
            ran: false,
            blocks: 0,
            players: Vec::new(),
            renamed: 0,
            legacy_ignored,
            timestamp: now_secs(),
        }
    }

    /// 手写极简 JSON：mc-world 不依赖 serde_json，字段全是标量/字符串数组。
    fn to_json(&self) -> String {
        // 用户名是 Minecraft 名（ASCII）；过滤掉会破坏 JSON 的字符即可，不引 serde_json。
        let players = self
            .players
            .iter()
            .map(|p| {
                let safe: String = p.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')).collect();
                format!("\"{safe}\"")
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "{{\"seed\":{},\"ran\":{},\"blocks\":{},\"players\":[{}],\"renamed\":{},\"legacy_ignored\":{},\"timestamp\":{}}}",
            self.seed, self.ran, self.blocks, players, self.renamed, self.legacy_ignored, self.timestamp
        )
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

// ---------------------------------------------------------------------------
// 错误
// ---------------------------------------------------------------------------

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("redb: {0}")]
    Redb(#[from] redb::Error),
    #[error("legacy save corrupt: {0}")]
    Legacy(String),
    #[error("schema version {0} unsupported (expected {1})")]
    Version(u32, u32),
    #[error("seed mismatch: file={0} requested={1}")]
    Seed(i64, i64),
    #[error("generator version mismatch: file={0} requested={1}")]
    GeneratorVersion(u32, u32),
    #[error("bad record: {0}")]
    BadRecord(String),
}

macro_rules! impl_redb_from {
    ($($t:ty),+ $(,)?) => {
        $(
            impl From<$t> for StoreError {
                fn from(e: $t) -> Self {
                    StoreError::Redb(redb::Error::from(e))
                }
            }
        )+
    };
}

impl_redb_from!(redb::DatabaseError, redb::TableError, redb::StorageError, redb::TransactionError, redb::CommitError,);

// ---------------------------------------------------------------------------
// 字节编码工具（定长、BE，避免引入 bincode/postcard 等额外依赖）
// ---------------------------------------------------------------------------

fn take<const N: usize>(buf: &[u8], off: usize) -> Result<[u8; N], StoreError> {
    buf.get(off..off + N)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| StoreError::BadRecord(format!("record truncated at {off} (need {N} bytes)")))
}

fn block_key(x: i32, y: i32, z: i32) -> [u8; 12] {
    let mut k = [0u8; 12];
    k[0..4].copy_from_slice(&x.to_be_bytes());
    k[4..8].copy_from_slice(&y.to_be_bytes());
    k[8..12].copy_from_slice(&z.to_be_bytes());
    k
}

fn timer_key(kind: TimerKind, pos: (i32, i32, i32)) -> [u8; 13] {
    let mut k = [0u8; 13];
    k[0] = kind.code();
    k[1..5].copy_from_slice(&pos.0.to_be_bytes());
    k[5..9].copy_from_slice(&pos.1.to_be_bytes());
    k[9..13].copy_from_slice(&pos.2.to_be_bytes());
    k
}

fn encode_journal(r: &JournalRecord) -> Vec<u8> {
    let mut b = Vec::with_capacity(33);
    b.push(r.op.code());
    b.extend_from_slice(&r.tick.to_be_bytes());
    b.extend_from_slice(&r.actor.to_be_bytes());
    b.extend_from_slice(&r.pos.0.to_be_bytes());
    b.extend_from_slice(&r.pos.1.to_be_bytes());
    b.extend_from_slice(&r.pos.2.to_be_bytes());
    b.extend_from_slice(&r.old.to_be_bytes());
    b.extend_from_slice(&r.new.to_be_bytes());
    b
}

fn decode_journal(seq: u64, b: &[u8]) -> Result<JournalRecord, StoreError> {
    if b.len() != 33 {
        return Err(StoreError::BadRecord(format!("journal value len {} != 33", b.len())));
    }
    Ok(JournalRecord {
        seq,
        op: Op::from_code(b[0])?,
        tick: u64::from_be_bytes(take::<8>(b, 1)?),
        actor: u64::from_be_bytes(take::<8>(b, 9)?),
        pos: (i32::from_be_bytes(take::<4>(b, 17)?), i32::from_be_bytes(take::<4>(b, 21)?), i32::from_be_bytes(take::<4>(b, 25)?)),
        old: u16::from_be_bytes(take::<2>(b, 29)?),
        new: u16::from_be_bytes(take::<2>(b, 31)?),
    })
}

/// 玩家记录：
/// - v1：`version u8(1) | selected u8 | state i32 | xp i32 | slot_count u8`
/// - v2（P40）：`version u8(2) | selected u8 | state i32 | xp i32 |
///   health f32 | food i32 | saturation f32 | slot_count u8`
/// - v3（P53）：v2 + `exhaustion f32 | gamemode u8 | tool_enchant u8`（在 slot_count 前）。
/// - v4（P77）：v3 + 每条目组分（`slot u8 | item i32 | count i32 | potion_flag u8 | holder u32?`；
///   仅载体有效，其它标志恒 0；旧记录缺组分回退 None）。
/// - v5（P100）：v4 + 每条目通用组件块（同 legacy .dat v6 条目尾形）；
///   DB `SCHEMA_VERSION` 不递增（先例 P77 record v4 同样不动 schema；旧记录全版本可读）。
/// v1–v3 旧记录仍可读，生存/疲劳/设置/组分分别缺省满状态 / 0 / survival,none / None
/// （与 `.dat` v1–v4 同口径）。
fn encode_player(inv: &PlayerInventory) -> Vec<u8> {
    let mut b = Vec::with_capacity(29 + SLOT_COUNT * 14);
    b.push(5);
    b.push(inv.selected());
    b.extend_from_slice(&inv.state_id().to_be_bytes());
    b.extend_from_slice(&inv.total_xp().to_be_bytes());
    let surv = inv.survival();
    b.extend_from_slice(&surv.health.to_be_bytes());
    b.extend_from_slice(&surv.food.to_be_bytes());
    b.extend_from_slice(&surv.saturation.to_be_bytes());
    b.extend_from_slice(&inv.exhaustion().to_be_bytes());
    b.push(inv.persisted_gamemode());
    b.push(inv.persisted_tool_enchant());
    let entries: Vec<(usize, i32, i32, Option<u32>, Vec<mc_protocol::packets::ComponentEntry>, Vec<i32>)> = (0..SLOT_COUNT)
        .filter_map(|i| inv.get_with_components(i).map(|s| (i, s.item_id, s.count, s.potion, s.components, s.removed)))
        .collect();
    b.push(entries.len() as u8);
    for (slot, id, count, pot, comps, rm) in entries {
        b.push(slot as u8);
        b.extend_from_slice(&id.to_be_bytes());
        b.extend_from_slice(&count.to_be_bytes());
        let sanitized = PlayerInventory::sanitized_potion(id, pot);
        if let Some(h) = sanitized {
            b.push(1);
            b.extend_from_slice(&h.to_be_bytes());
        } else {
            b.push(0);
        }
        let (added, removed) = PlayerInventory::sanitized_stack_components(id, sanitized, comps, rm);
        crate::inventory_components::encode_components_block(&mut b, &added, &removed);
    }
    b
}

fn decode_player(b: &[u8]) -> Result<PlayerInventory, StoreError> {
    let (version, header_len) = match b.first().copied() {
        Some(1) => (1u8, 11usize),
        Some(2) => (2u8, 23usize),
        Some(3) => (3u8, 29usize),
        Some(4) => (4u8, 29usize),
        Some(5) => (5u8, 29usize),
        _ => return Err(StoreError::BadRecord("bad player record header".into())),
    };
    if b.len() < header_len {
        return Err(StoreError::BadRecord("truncated player record header".into()));
    }
    let selected = b[1];
    let state = i32::from_be_bytes(take::<4>(b, 2)?);
    let xp = i32::from_be_bytes(take::<4>(b, 6)?);
    let count = b[header_len - 1] as usize;
    if count > SLOT_COUNT {
        return Err(StoreError::BadRecord(format!("too many player slots {count}")));
    }
    let mut inv = PlayerInventory::new();
    inv.set_selected(selected);
    inv.set_state_id(state);
    inv.set_total_xp(xp);
    if version >= 2 {
        let health = f32::from_be_bytes(take::<4>(b, 10)?);
        let food = i32::from_be_bytes(take::<4>(b, 14)?);
        let saturation = f32::from_be_bytes(take::<4>(b, 18)?);
        inv.set_survival(crate::survival::SurvivalState { health, food, saturation });
    }
    if version >= 3 {
        inv.set_exhaustion(f32::from_be_bytes(take::<4>(b, 22)?));
        inv.set_persisted_gamemode(b[26]);
        inv.set_persisted_tool_enchant(b[27]);
    }
    let mut off = header_len;
    for _ in 0..count {
        if off + 9 > b.len() {
            return Err(StoreError::BadRecord("truncated player slot".into()));
        }
        let slot = b[off] as usize;
        let id = i32::from_be_bytes(take::<4>(b, off + 1)?);
        let n = i32::from_be_bytes(take::<4>(b, off + 5)?);
        off += 9;
        if slot >= SLOT_COUNT || id <= 0 || n <= 0 {
            return Err(StoreError::BadRecord(format!("invalid player slot {slot}/{id}/{n}")));
        }
        if version == 4 || version == 5 {
            if off >= b.len() {
                return Err(StoreError::BadRecord("truncated potion flag".into()));
            }
            let flag = b[off];
            off += 1;
            let mut pot: Option<u32> = None;
            if flag == 1 {
                if off + 4 > b.len() {
                    return Err(StoreError::BadRecord("truncated potion holder".into()));
                }
                pot = Some(u32::from_be_bytes(take::<4>(b, off)?));
                off += 4;
            } else if flag != 0 {
                return Err(StoreError::BadRecord(format!("bad potion flag {flag}")));
            }
            if version == 5 {
                let (added, removed) = crate::inventory_components::decode_components_block(b, &mut off).map_err(StoreError::BadRecord)?;
                inv.set_slot_with_components(
                    slot,
                    Some(crate::inventory_components::StackWithComponents {
                        item_id: id,
                        count: n,
                        potion: pot,
                        components: added,
                        removed,
                    }),
                );
            } else if let Some(h) = pot {
                inv.set_slot_with_potion(slot, Some((id, n, Some(h))));
            } else {
                inv.set_slot(slot, Some((id, n)));
            }
        } else {
            inv.set_slot(slot, Some((id, n)));
        }
    }
    if off != b.len() {
        return Err(StoreError::BadRecord("trailing bytes in player record".into()));
    }
    Ok(inv)
}

fn encode_timer(t: &TimerRecord) -> Vec<u8> {
    let mut b = Vec::with_capacity(10);
    b.extend_from_slice(&t.planted_tick.to_be_bytes());
    b.push(t.stage);
    b.push(t.spec);
    b
}

fn decode_timer(kind: TimerKind, pos: (i32, i32, i32), b: &[u8]) -> Result<TimerRecord, StoreError> {
    if b.len() != 10 {
        return Err(StoreError::BadRecord(format!("timer value len {} != 10", b.len())));
    }
    Ok(TimerRecord {
        kind,
        pos,
        planted_tick: u64::from_be_bytes(take::<8>(b, 0)?),
        stage: b[8],
        spec: b[9],
    })
}

// ---------------------------------------------------------------------------
// meta 读写
// ---------------------------------------------------------------------------

fn meta_get(tx: &WriteTransaction, key: &str) -> Result<Option<Vec<u8>>, StoreError> {
    let t = tx.open_table(META)?;
    let out = t.get(key)?.map(|g| g.value().to_vec());
    Ok(out)
}

fn meta_u64(tx: &WriteTransaction, key: &str) -> Result<Option<u64>, StoreError> {
    match meta_get(tx, key)? {
        Some(b) => Ok(Some(u64::from_be_bytes(take::<8>(&b, 0)?))),
        None => Ok(None),
    }
}

fn meta_put(tx: &WriteTransaction, key: &str, value: &[u8]) -> Result<(), StoreError> {
    let mut t = tx.open_table(META)?;
    t.insert(key, value)?;
    Ok(())
}

/// 只读 meta（不占用唯一写者）。
fn meta_u64_read(db: &Database, key: &str) -> Result<Option<u64>, StoreError> {
    let tx = db.begin_read()?;
    let t = tx.open_table(META)?;
    let out = t.get(key)?.map(|g| g.value().to_vec());
    drop(t);
    match out {
        Some(b) => Ok(Some(u64::from_be_bytes(take::<8>(&b, 0)?))),
        None => Ok(None),
    }
}

/// 只读字符串 meta。
fn meta_str_read(db: &Database, key: &str) -> Result<Option<String>, StoreError> {
    let tx = db.begin_read()?;
    let t = tx.open_table(META)?;
    let out = t.get(key)?.map(|g| String::from_utf8_lossy(g.value()).into_owned());
    drop(t);
    Ok(out)
}

/// `meta.generator` 的 P44 扩展：在原有标识后追加 `|worldgen=<1|2>`，
/// 老库里没有该后缀时按 v1（legacy）解释，绝不猜成 v2。
const GENERATOR_VERSION_MARK: &str = "|worldgen=";

fn generator_value(version: u32) -> String {
    format!("{GENERATOR}{GENERATOR_VERSION_MARK}{version}")
}

fn parse_generator(value: &str) -> Result<(u32, bool), StoreError> {
    let Some(suffix) = value.rsplit_once(GENERATOR_VERSION_MARK) else {
        return Ok((1, false));
    };
    let n: u32 = suffix.1.trim().parse().map_err(|_| StoreError::BadRecord(format!("bad generator version in meta: {value:?}")))?;
    if crate::worldgen::GeneratorVersion::from_number(n).is_none() {
        return Err(StoreError::BadRecord(format!("unsupported generator version {n} in meta")));
    }
    Ok((n, true))
}

// ---------------------------------------------------------------------------
// WorldStore
// ---------------------------------------------------------------------------

/// 一个 seed 的存储库。`Database` 内部自带文件锁与 MVCC：`WorldStore` 可 `Arc` 共享，
/// 同一时刻只有一个写事务，读事务并发无锁。
#[derive(Debug)]
pub struct WorldStore {
    db: Database,
    seed: i64,
    path: PathBuf,
}

impl WorldStore {
    /// 库文件路径：`dir/state-<seed>.redb`（seed 隔离，与旧档同目录但不同名）。
    pub fn store_path(dir: &Path, seed: i64) -> PathBuf {
        dir.join(format!("state-{seed}.redb"))
    }

    /// 打开（不存在则创建并初始化 schema）。生产接入时只在启动调用一次。
    pub fn open(dir: &Path, seed: i64) -> Result<Self, StoreError> {
        Self::open_at(Self::store_path(dir, seed), seed)
    }

    /// 直接从路径打开；测试用它验证 seed/schema 防串档。
    pub fn open_at(path: PathBuf, seed: i64) -> Result<Self, StoreError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let exists = path.exists();
        let db = if exists { Database::open(&path)? } else { Database::create(&path)? };
        if !exists {
            let tx = db.begin_write()?;
            // open_table 即建表；显式打开保证文件布局稳定。
            let _ = tx.open_table(META)?;
            let _ = tx.open_table(BLOCKS)?;
            let _ = tx.open_table(JOURNAL)?;
            let _ = tx.open_table(PLAYERS)?;
            let _ = tx.open_table(TIMERS)?;
            let _ = tx.open_table(STATS)?;
            let _ = tx.open_table(BLOCK_ENTITIES)?;
            let _ = tx.open_table(ADVANCEMENTS)?;
            let _ = tx.open_table(MOB_EFFECTS)?;
            let v = SCHEMA_VERSION.to_be_bytes();
            meta_put(&tx, META_SCHEMA, v.as_slice())?;
            let s = seed.to_be_bytes();
            meta_put(&tx, META_SEED, s.as_slice())?;
            let zero = 0u64.to_be_bytes();
            meta_put(&tx, META_SEQ, zero.as_slice())?;
            meta_put(&tx, META_TICK, zero.as_slice())?;
            // P44：新库默认 v1；v2 只能由显式配置经 ensure_generator_version 写入。
            let g = generator_value(1);
            meta_put(&tx, META_GENERATOR, g.as_bytes())?;
            tx.commit()?;
        } else {
            let tx = db.begin_write()?;
            let schema = match meta_get(&tx, META_SCHEMA)? {
                Some(b) => u32::from_be_bytes(take::<4>(&b, 0)?),
                None => return Err(StoreError::Legacy("meta.schema missing".into())),
            };
            if schema != SCHEMA_VERSION {
                return Err(StoreError::Version(schema, SCHEMA_VERSION));
            }
            let file_seed = match meta_get(&tx, META_SEED)? {
                Some(b) => i64::from_be_bytes(take::<8>(&b, 0)?),
                None => return Err(StoreError::Legacy("meta.seed missing".into())),
            };
            if file_seed != seed {
                return Err(StoreError::Seed(file_seed, seed));
            }
            // 只读校验，不提交任何变更。
            drop(tx);
        }
        Ok(Self { db, seed, path })
    }

    pub fn seed(&self) -> i64 {
        self.seed
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 存档记录的生成器版本：缺 `meta.generator` 或老格式（无后缀）按 v1。
    pub fn generator_version(&self) -> Result<u32, StoreError> {
        match meta_str_read(&self.db, META_GENERATOR)? {
            Some(value) => Ok(parse_generator(&value)?.0),
            None => Ok(1),
        }
    }

    /// 启动校验：存档版本与请求版本不一致时拒绝，绝不静默混用两种基底。
    pub fn validate_generator_version(&self, version: u32) -> Result<(), StoreError> {
        let stored = self.generator_version()?;
        if stored != version {
            return Err(StoreError::GeneratorVersion(stored, version));
        }
        Ok(())
    }

    /// 启动入口：先校验，再在老库缺版本后缀时补写（新库初始化已写 v1）。
    pub fn ensure_generator_version(&self, version: u32) -> Result<(), StoreError> {
        self.validate_generator_version(version)?;
        let has_mark = match meta_str_read(&self.db, META_GENERATOR)? {
            Some(value) => parse_generator(&value)?.1,
            None => false,
        };
        if has_mark {
            return Ok(());
        }
        let value = generator_value(version);
        self.with_write(|tx, _| meta_put(tx, META_GENERATOR, value.as_bytes()))
    }

    /// 显式改写版本（仅供未来迁移工具使用；正常启动请用 ensure）。
    pub fn set_generator_version(&self, version: u32) -> Result<(), StoreError> {
        if crate::worldgen::GeneratorVersion::from_number(version).is_none() {
            return Err(StoreError::BadRecord(format!("unsupported generator version {version}")));
        }
        let value = generator_value(version);
        self.with_write(|tx, _| meta_put(tx, META_GENERATOR, value.as_bytes()))
    }

    /// 当前全局 tick 偏移：重启时用它初始化 `DropState::tick_count`，使持久化的
    /// `planted_tick` 与 `now.saturating_sub(planted)` 仍然自洽（§5.18–20）。
    pub fn tick_offset(&self) -> Result<u64, StoreError> {
        Ok(meta_u64_read(&self.db, META_TICK)?.unwrap_or(0))
    }

    pub fn set_tick_offset(&self, tick: u64) -> Result<(), StoreError> {
        self.with_write(|tx, _| {
            let b = tick.to_be_bytes();
            meta_put(tx, META_TICK, b.as_slice())
        })
    }

    /// P36.2 生产入口：打开（必要时先迁移）并保存迁移报告。
    ///
    /// 幂等判据只有一条：`state-<seed>.redb` 在打开前是否存在。新建库时扫
    /// `overrides-<seed>.dat` 与 `player-*-<seed>.dat`，按文档事务迁入，写
    /// `migration-<seed>.json`，旧文件改名 `.bak` 保留（不删除）。任一步失败会
    /// 回滚新建的库文件，下次启动重试；已存在库时只报告遗留旧档数量，不读取。
    pub fn open_with_migration(dir: &Path, seed: i64) -> Result<(Self, MigrationReport), StoreError> {
        let path = Self::store_path(dir, seed);
        let existed = path.exists();
        let store = Self::open(dir, seed)?;
        if existed {
            let ignored = legacy_files(dir, seed).len();
            return Ok((store, MigrationReport::skipped(seed, ignored)));
        }
        let result = (|| {
            let mut report = MigrationReport {
                seed,
                ran: true,
                blocks: 0,
                players: Vec::new(),
                renamed: 0,
                legacy_ignored: 0,
                timestamp: now_secs(),
            };
            let mut to_rename = Vec::new();
            // 方块档：一个事务内写全部 blocks + journal(BlockSet)。
            let p17 = crate::mutable::MutableWorld::save_path(dir, seed);
            if p17.exists() {
                report.blocks = store.migrate_legacy_p17(dir, seed)?;
                to_rename.push(p17);
            }
            // 背包档：扫描真实文件名（用户名键），v1/v2 由 load_from_dir 兼容。
            for (tag, p18) in legacy_players(dir, seed) {
                if store.migrate_legacy_p18(dir, &tag, seed)? {
                    report.players.push(tag);
                    to_rename.push(p18);
                }
            }
            // 全部数据事务成功后才改名旧档；改名失败则回滚改名 + 删除新库，下次重试。
            let mut done = Vec::new();
            for path in &to_rename {
                if rename_backup(path).is_ok() {
                    done.push(path);
                }
            }
            if done.len() != to_rename.len() {
                for path in &done {
                    let _ = std::fs::rename(backup_path(path), path);
                }
                return Err(StoreError::Io(std::io::Error::new(std::io::ErrorKind::Other, "renaming legacy saves to .bak failed")));
            }
            report.renamed = done.len();
            // 报告写失败只影响诊断，不影响数据。
            let report_path = dir.join(format!("migration-{seed}.json"));
            if let Some(parent) = report_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let _ = std::fs::write(report_path, report.to_json());
            Ok(report)
        })();
        match result {
            Ok(report) => Ok((store, report)),
            Err(e) => {
                // 迁移失败：删掉刚建的库，保留全部旧档，下次启动重跑（幂等）。
                drop(store);
                let _ = std::fs::remove_file(&path);
                Err(e)
            }
        }
    }

    /// 一个写事务内提交一批方块编辑：`blocks` 物化视图 + `journal(old→new, actor, tick)`。
    /// 调用方（内存热层）只在成功后清 dirty，失败可原样重试。
    pub fn flush_blocks(&self, edits: &[BlockEdit]) -> Result<usize, StoreError> {
        if edits.is_empty() {
            return Ok(0);
        }
        self.with_write(|tx, seq| {
            for e in edits {
                let op = if e.new == u16::MAX { Op::BlockClear } else { Op::BlockSet };
                Self::put_block(tx, seq, e.x, e.y, e.z, e.new, op, e.tick, e.actor)?;
            }
            Ok(edits.len())
        })
    }

    /// 统一写入口：所有修改都在一个 redb 写事务内完成，日志序号同事务递增。
    fn with_write<R>(&self, f: impl FnOnce(&WriteTransaction, &mut u64) -> Result<R, StoreError>) -> Result<R, StoreError> {
        let tx = self.db.begin_write()?;
        let mut seq = meta_u64(&tx, META_SEQ)?.unwrap_or(0);
        let out = f(&tx, &mut seq)?;
        let b = seq.to_be_bytes();
        meta_put(&tx, META_SEQ, b.as_slice())?;
        tx.commit()?;
        Ok(out)
    }

    /// 在已有事务内写一条方块记录 + 一条日志（迁移/批量刷盘复用）。
    fn put_block(tx: &WriteTransaction, seq: &mut u64, x: i32, y: i32, z: i32, id: u16, op: Op, tick: u64, actor: u64) -> Result<(), StoreError> {
        let key = block_key(x, y, z);
        let mut blocks = tx.open_table(BLOCKS)?;
        let old = blocks.get(key.as_slice())?.map(|g| u16::from_be_bytes(g.value().try_into().unwrap())).unwrap_or(u16::MAX);
        if op == Op::BlockClear {
            blocks.remove(key.as_slice())?;
        } else {
            let v = id.to_be_bytes();
            blocks.insert(key.as_slice(), v.as_slice())?;
        }
        drop(blocks);
        let rec = JournalRecord {
            seq: *seq,
            op,
            tick,
            actor,
            pos: (x, y, z),
            old,
            new: if op == Op::BlockClear { u16::MAX } else { id },
        };
        append_journal(tx, seq, &rec)
    }

    /// 读单方块（只查稀疏 override 表；未覆盖的方块由调用方回落到确定性基底）。
    /// y 越界返回 None（与 `MutableWorld::get` 的空气口径区分）。
    pub fn block(&self, x: i32, y: i32, z: i32) -> Result<Option<u16>, StoreError> {
        if !(MIN_Y..=WORLD_TOP_Y).contains(&y) {
            return Ok(None);
        }
        let tx = self.db.begin_read()?;
        let t = tx.open_table(BLOCKS)?;
        let key = block_key(x, y, z);
        Ok(t.get(key.as_slice())?.map(|g| u16::from_be_bytes(g.value().try_into().unwrap())))
    }

    /// 写一条方块编辑（`tick=0, actor=0` 的便捷入口）。
    pub fn set_block(&self, x: i32, y: i32, z: i32, id: u16) -> Result<(), StoreError> {
        self.set_block_with(x, y, z, id, 0, 0)
    }

    /// 带 tick/actor 的写（生产接入时由 net 线程传 conn_id，ticker 传 0）。
    pub fn set_block_with(&self, x: i32, y: i32, z: i32, id: u16, tick: u64, actor: u64) -> Result<(), StoreError> {
        if !(MIN_Y..=WORLD_TOP_Y).contains(&y) {
            return Ok(());
        }
        self.with_write(|tx, seq| Self::put_block(tx, seq, x, y, z, id, Op::BlockSet, tick, actor))
    }

    /// 删除 override 条目（设回基底值时调用，保持稀疏）。
    pub fn clear_block(&self, x: i32, y: i32, z: i32) -> Result<(), StoreError> {
        self.with_write(|tx, seq| Self::put_block(tx, seq, x, y, z, 0, Op::BlockClear, 0, 0))
    }

    /// 写玩家背包 + XP（一个事务内更新 `players` 与 `journal`）。
    pub fn save_player(&self, tag: &str, inv: &PlayerInventory) -> Result<(), StoreError> {
        let bytes = encode_player(inv);
        self.with_write(|tx, seq| {
            {
                let mut t = tx.open_table(PLAYERS)?;
                t.insert(tag, bytes.as_slice())?;
            }
            let tick = meta_u64(tx, META_TICK)?.unwrap_or(0);
            let rec = JournalRecord {
                seq: *seq,
                op: Op::PlayerSave,
                tick,
                actor: 0,
                pos: (0, 0, 0),
                old: 0,
                new: 0,
            };
            append_journal(tx, seq, &rec)
        })
    }

    /// 读玩家背包 + XP；无记录返回 None（生产层据此给新背包开局石头）。
    pub fn load_player(&self, tag: &str) -> Result<Option<PlayerInventory>, StoreError> {
        let tx = self.db.begin_read()?;
        let t = tx.open_table(PLAYERS)?;
        match t.get(tag)? {
            Some(g) => Ok(Some(decode_player(g.value())?)),
            None => Ok(None),
        }
    }

    /// P51：players 表的全部键（迁移扫描用；只读快照）。
    pub fn player_keys(&self) -> Result<Vec<String>, StoreError> {
        let tx = self.db.begin_read()?;
        let t = tx.open_table(PLAYERS)?;
        let mut out = Vec::new();
        for entry in t.iter()? {
            let (key, _) = entry?;
            out.push(key.value().to_string());
        }
        out.sort();
        Ok(out)
    }

    /// P51：把一个 players 记录复制到新键（**保留旧键做兜底**，幂等）。
    /// 返回 false = 新键已存在，未做任何写入。
    pub fn copy_player_key(&self, old: &str, new: &str) -> Result<bool, StoreError> {
        if old == new || self.load_player(new)?.is_some() {
            return Ok(false);
        }
        let Some(inv) = self.load_player(old)? else {
            return Ok(false);
        };
        self.save_player(new, &inv)?;
        Ok(true)
    }

    // --- P53 A7：本地统计（只服务端累积；B13 才推 award_stats） ---

    /// 统计键：`身份|stat_id|距 epoch 天数`（身份为稳定 UUID；用户名兼容镜像另写一份）。
    pub fn stat_key(identity: &str, stat: u32, day: u32) -> String {
        format!("{identity}|{stat}|{day}")
    }

    /// 当前 UTC 天数（面板时间范围筛选按天，避免引入时间戳列）。
    pub fn current_stat_day() -> u32 {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        (secs / 86_400) as u32
    }

    /// 累加一条统计（旧库缺 `stats` 表时由 `open_table` 惰性建表）。
    pub fn record_stat(&self, identity: &str, stat: u32, delta: u64) -> Result<(), StoreError> {
        if identity.is_empty() || delta == 0 {
            return Ok(());
        }
        let key = Self::stat_key(identity, stat, Self::current_stat_day());
        self.with_write(|tx, _seq| {
            let mut t = tx.open_table(STATS)?;
            let old = t.get(key.as_str())?.map(|v| v.value()).unwrap_or(0);
            t.insert(key.as_str(), old.saturating_add(delta))?;
            Ok(())
        })
    }

    /// 按身份与 [from_day, to_day]（含端点）读统计；缺表/越界都视为空。
    /// 返回 `(stat_id, day, count)`，按 stat_id/day 排序，面板可直接作表格。
    pub fn stats_between(&self, identity: &str, from_day: Option<u32>, to_day: Option<u32>) -> Result<Vec<(u32, u32, u64)>, StoreError> {
        let tx = self.db.begin_read()?;
        let Ok(t) = tx.open_table(STATS) else {
            return Ok(Vec::new());
        };
        let prefix = format!("{identity}|");
        let mut out = Vec::new();
        for entry in t.iter()? {
            let (k, v) = entry?;
            let key = k.value();
            let Some(rest) = key.strip_prefix(&prefix) else {
                continue;
            };
            let mut parts = rest.split('|');
            let (Some(stat), Some(day)) = (parts.next(), parts.next()) else {
                continue;
            };
            let (Ok(stat), Ok(day)) = (stat.parse::<u32>(), day.parse::<u32>()) else {
                continue;
            };
            if from_day.is_some_and(|f| day < f) || to_day.is_some_and(|t| day > t) {
                continue;
            }
            out.push((stat, day, v.value()));
        }
        out.sort();
        Ok(out)
    }

    /// 写成长计时（作物/树苗/树叶观察），让 §5.18–20 的跨重启计时可恢复。
    pub fn set_timer(&self, kind: TimerKind, pos: (i32, i32, i32), planted_tick: u64, stage: u8, spec: u8) -> Result<(), StoreError> {
        let key = timer_key(kind, pos);
        let value = encode_timer(&TimerRecord { kind, pos, planted_tick, stage, spec });
        self.with_write(|tx, seq| {
            {
                let mut t = tx.open_table(TIMERS)?;
                t.insert(key.as_slice(), value.as_slice())?;
            }
            let rec = JournalRecord {
                seq: *seq,
                op: Op::TimerSet,
                tick: planted_tick,
                actor: 0,
                pos,
                old: kind.code() as u16,
                new: stage as u16,
            };
            append_journal(tx, seq, &rec)
        })
    }

    pub fn timer(&self, kind: TimerKind, pos: (i32, i32, i32)) -> Result<Option<TimerRecord>, StoreError> {
        let tx = self.db.begin_read()?;
        let t = tx.open_table(TIMERS)?;
        let key = timer_key(kind, pos);
        let stored_kind = TimerKind::from_code(key[0])?;
        debug_assert_eq!(stored_kind, kind);
        match t.get(key.as_slice())? {
            Some(g) => Ok(Some(decode_timer(kind, pos, g.value())?)),
            None => Ok(None),
        }
    }

    /// P39 生产入口：一批 timer 更新 + 当前全局 tick 基线，在**同一个事务**落盘。
    ///
    /// `tick_offset` 是 `DropState::tick_count`（全服唯一物理 ticker），重启后
    /// `now = tick_offset`，于是 `now - planted_tick` 继续按原进度推进（§3.6）。
    /// 每条更新仍记一条 `TimerSet` journal，`tick` 保持 planted tick 口径不变。
    pub fn set_timers(&self, timers: &[TimerRecord], tick_offset: u64) -> Result<usize, StoreError> {
        if timers.is_empty() {
            return Ok(0);
        }
        self.with_write(|tx, seq| {
            {
                let mut t = tx.open_table(TIMERS)?;
                for rec in timers {
                    let key = timer_key(rec.kind, rec.pos);
                    let value = encode_timer(rec);
                    t.insert(key.as_slice(), value.as_slice())?;
                }
            }
            let b = tick_offset.to_be_bytes();
            meta_put(tx, META_TICK, b.as_slice())?;
            for rec in timers {
                append_journal(
                    tx,
                    seq,
                    &JournalRecord {
                        seq: *seq,
                        op: Op::TimerSet,
                        tick: rec.planted_tick,
                        actor: 0,
                        pos: rec.pos,
                        old: rec.kind.code() as u16,
                        new: rec.stage as u16,
                    },
                )?;
            }
            Ok(timers.len())
        })
    }

    /// P39：删除一条 timer（挖掉/取消/到期完成），并记一条 `TimerClear` journal。
    /// 返回 `true` 表示本来有这一行；`tick` 沿用当前 tick_offset 基线。
    pub fn delete_timer(&self, kind: TimerKind, pos: (i32, i32, i32)) -> Result<bool, StoreError> {
        self.with_write(|tx, seq| {
            let key = timer_key(kind, pos);
            let removed = {
                let mut t = tx.open_table(TIMERS)?;
                let was_present = t.remove(key.as_slice())?.is_some();
                was_present
            };
            if removed {
                let tick = meta_u64(tx, META_TICK)?.unwrap_or(0);
                append_journal(
                    tx,
                    seq,
                    &JournalRecord {
                        seq: *seq,
                        op: Op::TimerClear,
                        tick,
                        actor: 0,
                        pos,
                        old: kind.code() as u16,
                        new: u16::MAX,
                    },
                )?;
            }
            Ok(removed)
        })
    }

    /// P39：启动认领用——列出当前全部 timer（`DropState::with_store` 一次读入内存）。
    pub fn timers(&self) -> Result<Vec<TimerRecord>, StoreError> {
        let tx = self.db.begin_read()?;
        let t = tx.open_table(TIMERS)?;
        let mut out = Vec::new();
        for item in t.iter()? {
            let (k, v) = item?;
            let kb = k.value();
            let kind = TimerKind::from_code(kb[0])?;
            let pos = (i32::from_be_bytes(take::<4>(kb, 1)?), i32::from_be_bytes(take::<4>(kb, 5)?), i32::from_be_bytes(take::<4>(kb, 9)?));
            out.push(decode_timer(kind, pos, v.value())?);
        }
        Ok(out)
    }

    /// 日志条数（= 下一个 seq）。
    pub fn journal_len(&self) -> Result<u64, StoreError> {
        Ok(meta_u64_read(&self.db, META_SEQ)?.unwrap_or(0))
    }

    /// 按 seq 升序列出全部编辑（事件溯源回放入口）。
    pub fn replay(&self) -> Result<Vec<JournalRecord>, StoreError> {
        let tx = self.db.begin_read()?;
        let t = tx.open_table(JOURNAL)?;
        let mut out = Vec::new();
        for item in t.iter()? {
            let (k, v) = item?;
            out.push(decode_journal(k.value(), v.value())?);
        }
        Ok(out)
    }

    /// 只回放方块编辑，得到"当前 override 集合"；用于自检 `blocks` 物化视图。
    /// `BlockClear` 的 `new=u16::MAX` 表示删除条目。
    pub fn replay_blocks(&self) -> Result<HashMap<(i32, i32, i32), u16>, StoreError> {
        let mut out = HashMap::new();
        for rec in self.replay()? {
            match rec.op {
                Op::BlockSet => {
                    out.insert(rec.pos, rec.new);
                }
                Op::BlockClear => {
                    out.remove(&rec.pos);
                }
                Op::PlayerSave | Op::TimerSet | Op::TimerClear => {}
            }
        }
        Ok(out)
    }

    /// 列出当前所有方块 override（诊断/迁移校验用）。
    pub fn blocks(&self) -> Result<Vec<((i32, i32, i32), u16)>, StoreError> {
        let tx = self.db.begin_read()?;
        let t = tx.open_table(BLOCKS)?;
        let mut out = Vec::new();
        for item in t.iter()? {
            let (k, v) = item?;
            let kb = k.value();
            let pos = (i32::from_be_bytes(take::<4>(kb, 0)?), i32::from_be_bytes(take::<4>(kb, 4)?), i32::from_be_bytes(take::<4>(kb, 8)?));
            out.push((pos, u16::from_be_bytes(v.value().try_into().unwrap())));
        }
        Ok(out)
    }

    /// 一次性迁移旧 P17W 方块档（在单个事务内写入所有记录，避免逐条提交）。
    /// 旧文件保持原样，由调用方决定改名 `.bak` 或保留（见设计文档迁移策略）。
    pub fn migrate_legacy_p17(&self, dir: &Path, seed: i64) -> Result<usize, StoreError> {
        let entries = parse_p17(&crate::mutable::MutableWorld::save_path(dir, seed), seed)?;
        self.with_write(|tx, seq| {
            let tick = meta_u64(tx, META_TICK)?.unwrap_or(0);
            for ((x, y, z), id) in &entries {
                Self::put_block(tx, seq, *x, *y, *z, *id, Op::BlockSet, tick, 0)?;
            }
            Ok(entries.len())
        })
    }

    /// 一次性迁移旧 P18I 背包/XP 档（v1/v2 都由 `load_from_dir` 兼容读取）。
    pub fn migrate_legacy_p18(&self, dir: &Path, tag: &str, seed: i64) -> Result<bool, StoreError> {
        let path = PlayerInventory::save_path(dir, tag, seed);
        if !path.exists() {
            return Ok(false);
        }
        let (inv, is_new) = PlayerInventory::load_from_dir(dir, tag, seed).map_err(|e| StoreError::Legacy(format!("{}: {e}", path.display())))?;
        if is_new {
            return Ok(false);
        }
        self.save_player(tag, &inv)?;
        Ok(true)
    }

    /// 触发 redb 空闲页回收（可选维护操作；生产可在低峰期调用）。
    pub fn compact(&mut self) -> Result<bool, redb::CompactionError> {
        self.db.compact()
    }
}

fn append_journal(tx: &WriteTransaction, seq: &mut u64, rec: &JournalRecord) -> Result<(), StoreError> {
    let mut t = tx.open_table(JOURNAL)?;
    let bytes = encode_journal(rec);
    t.insert(*seq, bytes.as_slice())?;
    *seq += 1;
    Ok(())
}

/// `path` → `path.bak`（旧档改名保留，回退时改回原名即可）。
fn backup_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".bak");
    PathBuf::from(name)
}

fn rename_backup(path: &Path) -> std::io::Result<()> {
    let bak = backup_path(path);
    if bak.exists() {
        let _ = std::fs::remove_file(&bak);
    }
    std::fs::rename(path, bak)
}

/// 扫描 `player-<user>-<seed>.dat`（只认当前 seed；用户名可能含 '-'，取中间全部）。
pub(crate) fn legacy_players(dir: &Path, seed: i64) -> Vec<(String, PathBuf)> {
    let prefix = "player-";
    let suffix = format!("-{seed}.dat");
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(rest) = name.strip_prefix(prefix) {
                if let Some(tag) = rest.strip_suffix(&suffix) {
                    if !tag.is_empty() {
                        out.push((tag.to_string(), entry.path()));
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// 启动时发现库已存在但旧文件仍在：只计数供调用方 warn，绝不读取/覆盖。
fn legacy_files(dir: &Path, seed: i64) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let p17 = crate::mutable::MutableWorld::save_path(dir, seed);
    if p17.exists() {
        out.push(p17);
    }
    out.extend(legacy_players(dir, seed).into_iter().map(|(_, p)| p));
    out
}

/// 解析旧 `overrides-<seed>.dat`（P17W v1）：魔数/版本/seed/条数 + 14B 条目。
/// seed 必须与目标库一致，防止把别的世界迁进来。
fn parse_p17(path: &Path, seed: i64) -> Result<Vec<((i32, i32, i32), u16)>, StoreError> {
    let mut f = File::open(path)?;
    let mut head = [0u8; 17];
    f.read_exact(&mut head).map_err(|e| StoreError::Legacy(format!("{}: header ({e})", path.display())))?;
    if &head[0..4] != b"P17W" {
        return Err(StoreError::Legacy(format!("{}: bad magic", path.display())));
    }
    if head[4] != 1 {
        return Err(StoreError::Legacy(format!("{}: unsupported version {}", path.display(), head[4])));
    }
    let file_seed = i64::from_be_bytes(take::<8>(&head, 5)?);
    if file_seed != seed {
        return Err(StoreError::Legacy(format!("{}: seed {file_seed} != target {seed}", path.display())));
    }
    let count = u32::from_be_bytes(take::<4>(&head, 13)?) as usize;
    if count > 16_000_000 {
        return Err(StoreError::Legacy(format!("{}: too many entries {count}", path.display())));
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let mut e = [0u8; 14];
        f.read_exact(&mut e).map_err(|err| StoreError::Legacy(format!("{}: entry truncated ({err})", path.display())))?;
        let x = i32::from_be_bytes(take::<4>(&e, 0)?);
        let y = i32::from_be_bytes(take::<4>(&e, 4)?);
        let z = i32::from_be_bytes(take::<4>(&e, 8)?);
        let id = u16::from_be_bytes(take::<2>(&e, 12)?);
        if (MIN_Y..=WORLD_TOP_Y).contains(&y) {
            out.push(((x, y, z), id));
        }
    }
    let mut tail = [0u8; 1];
    if f.read(&mut tail)? != 0 {
        return Err(StoreError::Legacy(format!("{}: trailing bytes", path.display())));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// 单测：最小闭环
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AIR_BLOCK_ID, DIRT_BLOCK_ID, STONE_BLOCK_ID};
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn tmp(tag: &str) -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("mc-p36-store-{}-{tag}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn cleanup(dir: &Path) {
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn block_edits_survive_close_and_reopen() {
        let dir = tmp("blocks");
        let seed = 42;
        {
            let s = WorldStore::open(&dir, seed).unwrap();
            assert_eq!(s.seed(), seed);
            assert!(s.path().ends_with("state-42.redb"));
            s.set_block(10, 0, 10, STONE_BLOCK_ID).unwrap();
            s.set_block_with(-5, 100, -7, DIRT_BLOCK_ID, 7, 99).unwrap();
            assert_eq!(s.block(10, 0, 10).unwrap(), Some(STONE_BLOCK_ID));
            assert_eq!(s.journal_len().unwrap(), 2);
        }
        let s = WorldStore::open(&dir, seed).unwrap();
        assert_eq!(s.block(10, 0, 10).unwrap(), Some(STONE_BLOCK_ID));
        assert_eq!(s.block(-5, 100, -7).unwrap(), Some(DIRT_BLOCK_ID));
        assert_eq!(s.block(1, 2, 3).unwrap(), None, "unset blocks are not rows");
        let recs = s.replay().unwrap();
        assert_eq!(recs.iter().map(|r| r.seq).collect::<Vec<_>>(), vec![0, 1]);
        assert_eq!(recs[1].tick, 7);
        assert_eq!(recs[1].actor, 99);
        assert_eq!(recs[1].new, DIRT_BLOCK_ID);
        cleanup(&dir);
    }

    #[test]
    fn inventory_and_xp_roundtrip_after_reopen() {
        let dir = tmp("player");
        {
            let s = WorldStore::open(&dir, 7).unwrap();
            let mut inv = PlayerInventory::new();
            inv.set_selected(2);
            inv.set_slot(9, Some((55, 5)));
            inv.set_slot(37, Some((1, 64)));
            inv.set_total_xp(8);
            inv.next_state();
            s.save_player("alice-tag", &inv).unwrap();
            assert_eq!(s.load_player("alice-tag").unwrap().unwrap().state_id(), inv.state_id());
        }
        let s = WorldStore::open(&dir, 7).unwrap();
        let back = s.load_player("alice-tag").unwrap().unwrap();
        assert_eq!(back.selected(), 2);
        assert_eq!(back.get(9), Some((55, 5)));
        assert_eq!(back.get(37), Some((1, 64)));
        assert_eq!(back.total_xp(), 8);
        assert!(s.load_player("nobody").unwrap().is_none());
        cleanup(&dir);
    }

    #[test]
    fn journal_replay_reconstructs_materialized_blocks() {
        let dir = tmp("replay");
        let s = WorldStore::open(&dir, 1).unwrap();
        s.set_block(3, 70, 4, DIRT_BLOCK_ID).unwrap();
        s.set_block(3, 70, 4, STONE_BLOCK_ID).unwrap();
        s.clear_block(3, 70, 4).unwrap();
        assert_eq!(s.block(3, 70, 4).unwrap(), None);
        let rows: HashMap<_, _> = s.blocks().unwrap().into_iter().collect();
        assert!(rows.is_empty(), "setting back to base removes the override row");
        let recs = s.replay().unwrap();
        assert_eq!(recs.len(), 3);
        assert_eq!(recs[2].op, Op::BlockClear);
        assert_eq!(recs[2].new, u16::MAX);
        assert!(s.replay_blocks().unwrap().is_empty());
        // 新增一条后物化视图与回放结果一致。
        s.set_block(8, 8, 8, STONE_BLOCK_ID).unwrap();
        assert_eq!(s.replay_blocks().unwrap(), s.blocks().unwrap().into_iter().collect());
        cleanup(&dir);
    }

    #[test]
    fn timers_persist_for_growth_resume() {
        let dir = tmp("timers");
        let seed = 3;
        {
            let s = WorldStore::open(&dir, seed).unwrap();
            s.set_tick_offset(400).unwrap();
            s.set_timer(TimerKind::Crop, (5, 71, 5), 120, 3, 0).unwrap();
            s.set_timer(TimerKind::Sapling, (9, 71, 9), 200, 0, 0).unwrap();
            s.set_timer(TimerKind::Leaf, (7, 80, 7), 350, 0, 0).unwrap();
        }
        let s = WorldStore::open(&dir, seed).unwrap();
        assert_eq!(s.tick_offset().unwrap(), 400);
        let crop = s.timer(TimerKind::Crop, (5, 71, 5)).unwrap().unwrap();
        assert_eq!(crop.planted_tick, 120);
        assert_eq!(crop.stage, 3);
        assert_eq!(crop.kind, TimerKind::Crop);
        assert!(s.timer(TimerKind::Sapling, (5, 71, 5)).unwrap().is_none());
        assert!(s.timer(TimerKind::Leaf, (7, 80, 7)).unwrap().is_some());
        assert_eq!(s.replay().unwrap().iter().filter(|r| r.op == Op::TimerSet).count(), 3);
        cleanup(&dir);
    }

    /// P39：批量 timer 写入与删除的 journal/回放口径（tick_offset 同事务更新）。
    #[test]
    fn timer_batch_set_clear_and_tick_offset_roundtrip() {
        let dir = tmp("timer-batch");
        let seed = 9;
        {
            let s = WorldStore::open(&dir, seed).unwrap();
            let a = TimerRecord {
                kind: TimerKind::Crop,
                pos: (1, 71, 1),
                planted_tick: 10,
                stage: 2,
                spec: 0,
            };
            let b = TimerRecord {
                kind: TimerKind::Sapling,
                pos: (2, 71, 2),
                planted_tick: 10,
                stage: 0,
                spec: 0,
            };
            assert_eq!(s.set_timers(&[a, b], 1234).unwrap(), 2);
            assert_eq!(s.tick_offset().unwrap(), 1234);
            assert!(s.delete_timer(TimerKind::Crop, (1, 71, 1)).unwrap());
            assert!(!s.delete_timer(TimerKind::Crop, (1, 71, 1)).unwrap(), "delete is idempotent");
            assert_eq!(s.timers().unwrap().len(), 1);
        }
        let s = WorldStore::open(&dir, seed).unwrap();
        assert_eq!(s.tick_offset().unwrap(), 1234);
        let all = s.timers().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].kind, TimerKind::Sapling);
        assert_eq!(all[0].planted_tick, 10);
        let recs = s.replay().unwrap();
        assert_eq!(recs.len(), 3, "2 TimerSet + 1 TimerClear");
        assert_eq!(recs[0].op, Op::TimerSet);
        assert_eq!(recs[0].tick, 10, "TimerSet tick stays planted tick");
        assert_eq!(recs[2].op, Op::TimerClear);
        assert_eq!(recs[2].tick, 1234, "TimerClear tick uses current offset");
        assert_eq!(recs[2].new, u16::MAX);
        assert!(s.replay_blocks().unwrap().is_empty(), "timers do not alter blocks");
        cleanup(&dir);
    }

    #[test]
    fn migrates_legacy_p17_and_p18_files() {
        let dir = tmp("migrate");
        let seed = 12345;
        // 用生产 API 生成真实旧档（P17W v1 / P18I v2）。
        let legacy_world = crate::MutableWorld::new(seed);
        // y=0 可能落在洞穴里（基底已是空气），选一个与基底不同的值保证生成 override。
        let base = legacy_world.get(10, 0, 10);
        let changed = if base == AIR_BLOCK_ID { STONE_BLOCK_ID } else { AIR_BLOCK_ID };
        let _ = legacy_world.set(10, 0, 10, changed);
        let _ = legacy_world.set(11, 100, 11, STONE_BLOCK_ID);
        assert_eq!(legacy_world.save_to_dir(&dir).unwrap(), 2);

        let mut legacy_inv = PlayerInventory::new();
        legacy_inv.set_selected(1);
        legacy_inv.set_slot(36, Some((1, 63)));
        legacy_inv.set_total_xp(5);
        legacy_inv.save_to_dir(&dir, "bob", seed).unwrap();

        let s = WorldStore::open(&dir, seed).unwrap();
        assert_eq!(s.migrate_legacy_p17(&dir, seed).unwrap(), 2);
        assert!(s.migrate_legacy_p18(&dir, "bob", seed).unwrap());
        assert!(!s.migrate_legacy_p18(&dir, "nobody", seed).unwrap());

        assert_eq!(s.block(10, 0, 10).unwrap(), Some(changed));
        assert_eq!(s.block(11, 100, 11).unwrap(), Some(STONE_BLOCK_ID));
        let back = s.load_player("bob").unwrap().unwrap();
        assert_eq!(back.selected(), 1);
        assert_eq!(back.get(36), Some((1, 63)));
        assert_eq!(back.total_xp(), 5);
        assert_eq!(s.journal_len().unwrap(), 3, "2 block edits + 1 player save");

        drop(s);
        let again = WorldStore::open(&dir, seed).unwrap();
        assert_eq!(again.block(10, 0, 10).unwrap(), Some(changed));
        assert_eq!(again.load_player("bob").unwrap().unwrap().total_xp(), 5);
        assert!(crate::mutable::MutableWorld::save_path(&dir, seed).exists(), "legacy file kept");
        cleanup(&dir);
    }

    #[test]
    fn rejects_wrong_seed_and_schema_version() {
        let dir = tmp("guard");
        let src = {
            let s = WorldStore::open(&dir, 7).unwrap();
            s.set_block(1, 1, 1, STONE_BLOCK_ID).unwrap();
            s.path().to_path_buf()
        };
        let wrong_seed = dir.join("state-99.redb");
        std::fs::copy(&src, &wrong_seed).unwrap();
        assert!(matches!(WorldStore::open_at(wrong_seed, 99), Err(StoreError::Seed(7, 99))));

        let wrong_schema = dir.join("state-100.redb");
        std::fs::copy(&src, &wrong_schema).unwrap();
        {
            let db = Database::open(&wrong_schema).unwrap();
            let tx = db.begin_write().unwrap();
            let v = 999u32.to_be_bytes();
            meta_put(&tx, META_SCHEMA, v.as_slice()).unwrap();
            tx.commit().unwrap();
        }
        assert!(matches!(WorldStore::open_at(wrong_schema, 100), Err(StoreError::Version(999, 1))));
        cleanup(&dir);
    }

    /// 普通 `#[test]` 计时打印：10k 条方块编辑一次事务写入 + 重放量级参考。
    #[test]
    fn bulk_write_and_replay_smoke() {
        let dir = tmp("bulk");
        let s = WorldStore::open(&dir, 77).unwrap();
        let t0 = std::time::Instant::now();
        s.with_write(|tx, seq| {
            for i in 0..10_000i32 {
                WorldStore::put_block(tx, seq, i, 64, -i, STONE_BLOCK_ID, Op::BlockSet, 0, 0)?;
            }
            Ok(())
        })
        .unwrap();
        let written = t0.elapsed();
        let t1 = std::time::Instant::now();
        let recs = s.replay().unwrap();
        let replayed = t1.elapsed();
        assert_eq!(recs.len(), 10_000);
        assert_eq!(s.blocks().unwrap().len(), 10_000);
        eprintln!("p36 bulk: 10000 edits committed in {written:?}, replay in {replayed:?}");
        cleanup(&dir);
    }

    /// P36.2 生产闭环：内存编辑 + 背包/XP → flush → 重开仍在，journal 带 old→new/actor/tick。
    #[test]
    fn production_flush_survives_reopen_with_actor_and_tick() {
        use std::sync::Arc;
        let dir = tmp("prod");
        let seed = 5150;
        let (x, y, z) = {
            let s = crate::WorldGen::new(seed).spawn_pos();
            (s.0, s.1 - 1, s.2)
        };
        {
            let store = Arc::new(WorldStore::open(&dir, seed).unwrap());
            let world = crate::MutableWorld::with_store(seed, Arc::clone(&store)).unwrap();
            let mut inv = PlayerInventory::new();
            inv.set_slot(36, Some((55, 3)));
            inv.set_total_xp(11);
            inv.set_selected(2);
            // 挖：基底草 → 空气（override 记录 air）；放：空气 → 石头（y=100 基底为空气）。
            assert_ne!(world.get(x, y, z), AIR_BLOCK_ID);
            world.set_with_context(x, y, z, AIR_BLOCK_ID, 7, 31);
            world.set_with_context(10, 100, 10, STONE_BLOCK_ID, 8, 32);
            assert_eq!(world.dirty_len(), 2);
            store.save_player("alice", &inv).unwrap();
            assert_eq!(world.flush_to_store(99).unwrap(), 2, "one transaction for both edits");
            assert_eq!(world.dirty_len(), 0);
            assert_eq!(world.override_count(), 2);
            assert!(world.take_edits().is_empty());
        }
        let reopened = Arc::new(WorldStore::open(&dir, seed).unwrap());
        let world = crate::MutableWorld::with_store(seed, Arc::clone(&reopened)).unwrap();
        assert_eq!(world.get(x, y, z), AIR_BLOCK_ID);
        assert_eq!(world.get(10, 100, 10), STONE_BLOCK_ID);
        assert_eq!(world.dirty_len(), 0);
        let back = reopened.load_player("alice").unwrap().unwrap();
        assert_eq!(back.selected(), 2);
        assert_eq!(back.get(36), Some((55, 3)));
        assert_eq!(back.total_xp(), 11);
        let records: Vec<_> = reopened.replay().unwrap().into_iter().filter(|r| r.op != Op::PlayerSave).collect();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].pos, (x, y, z));
        assert_eq!(records[0].old, u16::MAX, "no override before digging");
        assert_eq!(records[0].new, AIR_BLOCK_ID);
        assert_eq!((records[0].actor, records[0].tick), (7, 31));
        assert_eq!(records[1].pos, (10, 100, 10));
        assert_eq!(records[1].new, STONE_BLOCK_ID);
        assert_eq!((records[1].actor, records[1].tick), (8, 32));
        assert_eq!(reopened.replay_blocks().unwrap(), reopened.blocks().unwrap().into_iter().collect());
        cleanup(&dir);
    }

    /// 一次性迁移的编排：真实旧档 → redb → 旧档改名 .bak → 报告 → 重开不再重跑。
    #[test]
    fn open_with_migration_renames_legacy_files_and_is_idempotent() {
        use std::sync::Arc;
        let dir = tmp("mig-prod");
        let seed = 777;
        let legacy = crate::MutableWorld::new(seed);
        assert_eq!(legacy.set(10, 100, 10, STONE_BLOCK_ID), AIR_BLOCK_ID);
        assert_eq!(legacy.set(11, 100, 11, DIRT_BLOCK_ID), AIR_BLOCK_ID);
        assert_eq!(legacy.save_to_dir(&dir).unwrap(), 2);
        let mut inv = PlayerInventory::new();
        inv.set_total_xp(17);
        inv.set_slot(36, Some((1, 42)));
        inv.save_to_dir(&dir, "carol", seed).unwrap();

        let (store, report) = WorldStore::open_with_migration(&dir, seed).unwrap();
        assert!(report.ran);
        assert_eq!(report.seed, seed);
        assert_eq!(report.blocks, 2);
        assert_eq!(report.players, vec!["carol".to_string()]);
        assert_eq!(report.renamed, 2);
        assert_eq!(report.legacy_ignored, 0);
        assert!(!crate::mutable::MutableWorld::save_path(&dir, seed).exists());
        assert!(backup_path(&crate::mutable::MutableWorld::save_path(&dir, seed)).exists());
        let p18 = PlayerInventory::save_path(&dir, "carol", seed);
        assert!(!p18.exists());
        assert!(backup_path(&p18).exists());
        let manifest = std::fs::read_to_string(dir.join(format!("migration-{seed}.json"))).unwrap();
        assert!(manifest.contains("\"blocks\":2") && manifest.contains("carol"));
        assert_eq!(store.load_player("carol").unwrap().unwrap().total_xp(), 17);
        assert_eq!(store.journal_len().unwrap(), 3, "2 BlockSet + 1 PlayerSave");
        drop(store);

        // 第二次打开：库已存在，迁移不重跑，journal 条数不变。
        let (again, report2) = WorldStore::open_with_migration(&dir, seed).unwrap();
        assert!(!report2.ran);
        assert_eq!(again.journal_len().unwrap(), 3);
        let world = crate::MutableWorld::with_store(seed, Arc::new(again)).unwrap();
        assert_eq!(world.get(10, 100, 10), STONE_BLOCK_ID);
        assert_eq!(world.get(11, 100, 11), DIRT_BLOCK_ID);
        cleanup(&dir);
    }

    /// P40：生存字段随 players 表 roundtrip；v1 旧记录（无生存字段）读回满状态。
    #[test]
    fn player_record_survival_roundtrip_and_legacy_v1() {
        let dir = tmp("player-survival");
        let store = WorldStore::open(&dir, 70).unwrap();
        let mut inv = PlayerInventory::new();
        inv.add_item(55, 3);
        inv.set_survival(crate::survival::SurvivalState {
            health: 9.5,
            food: 4,
            saturation: 1.0,
        });
        store.save_player("survivor", &inv).unwrap();
        let back = store.load_player("survivor").unwrap().unwrap();
        assert_eq!(back.survival(), inv.survival());
        assert_eq!(back.total_xp(), inv.total_xp());
        // v1 旧记录（无生存字段）经 decode_player 读回仍是满状态。
        let mut v1 = vec![1u8, 0];
        v1.extend_from_slice(&1i32.to_be_bytes());
        v1.extend_from_slice(&7i32.to_be_bytes());
        v1.push(0);
        let old = decode_player(&v1).unwrap();
        assert_eq!(old.total_xp(), 7);
        assert_eq!(old.survival(), crate::survival::SurvivalState::full());
        cleanup(&dir);
    }

    /// 库已存在时遗留的旧档只 warn 不读取；seed 不匹配的玩家文件不扫进来。
    #[test]
    fn existing_store_ignores_legacy_files_and_wrong_seed() {
        let dir = tmp("ignore-legacy");
        let seed = 88;
        {
            let s = WorldStore::open(&dir, seed).unwrap();
            s.set_block(1, 100, 1, STONE_BLOCK_ID).unwrap();
        }
        let legacy = crate::MutableWorld::new(seed);
        legacy.set(2, 100, 2, DIRT_BLOCK_ID);
        legacy.save_to_dir(&dir).unwrap();
        let mut inv = PlayerInventory::new();
        inv.set_total_xp(42);
        inv.save_to_dir(&dir, "dave", seed).unwrap();
        inv.save_to_dir(&dir, "other-seed", 999).unwrap();
        let (s, report) = WorldStore::open_with_migration(&dir, seed).unwrap();
        assert!(!report.ran);
        assert_eq!(report.legacy_ignored, 2, "only current-seed files count");
        assert!(s.block(2, 100, 2).unwrap().is_none());
        assert!(s.load_player("dave").unwrap().is_none());
        assert!(crate::mutable::MutableWorld::save_path(&dir, seed).exists(), "legacy file untouched");
        cleanup(&dir);
    }

    /// P44：`meta.generator` 记录生成器版本；启动校验不一致必须拒绝，不静默混用。
    #[test]
    fn generator_version_is_recorded_checked_and_rejected_on_mismatch() {
        use std::sync::Arc;
        let dir = tmp("genver");
        let seed = 909;
        let s = WorldStore::open(&dir, seed).unwrap();
        assert_eq!(s.generator_version().unwrap(), 1, "new store defaults to legacy v1");
        s.ensure_generator_version(1).unwrap();
        assert_eq!(s.generator_version().unwrap(), 1);
        // 显式切到 v2（只允许新库/新 seed）。
        s.set_generator_version(2).unwrap();
        assert_eq!(s.generator_version().unwrap(), 2);
        assert!(matches!(s.validate_generator_version(1), Err(StoreError::GeneratorVersion(2, 1))));
        drop(s);
        let again = WorldStore::open(&dir, seed).unwrap();
        assert_eq!(again.generator_version().unwrap(), 2, "version survives reopen");
        again.ensure_generator_version(2).unwrap();
        assert!(matches!(
            crate::MutableWorld::with_store_and_version(seed, Arc::new(again), crate::GeneratorVersion::V1,),
            Err(StoreError::GeneratorVersion(2, 1))
        ));
        cleanup(&dir);
    }

    /// P53：players v3 疲劳/设置 roundtrip；v2 旧记录读回缺省值。
    #[test]
    fn player_v3_exhaustion_and_settings_roundtrip_and_v2_compat() {
        let dir = tmp("p53-player-v3");
        let seed = 911;
        let s = WorldStore::open(&dir, seed).unwrap();
        let mut inv = PlayerInventory::new();
        inv.set_total_xp(12);
        inv.set_exhaustion(3.5);
        inv.set_persisted_gamemode(crate::inventory::SETTINGS_GAMEMODE_CREATIVE);
        inv.set_persisted_tool_enchant(crate::inventory::SETTINGS_ENCHANT_FORTUNE);
        s.save_player("uuid-p53", &inv).unwrap();
        let back = s.load_player("uuid-p53").unwrap().unwrap();
        assert_eq!(back.exhaustion(), 3.5);
        assert_eq!(back.persisted_gamemode(), crate::inventory::SETTINGS_GAMEMODE_CREATIVE);
        assert_eq!(back.persisted_tool_enchant(), crate::inventory::SETTINGS_ENCHANT_FORTUNE);
        let raw = s.db.begin_read().unwrap();
        let t = raw.open_table(PLAYERS).unwrap();
        let mut v2 = t.get("uuid-p53").unwrap().unwrap().value().to_vec();
        drop(t);
        drop(raw);
        v2[0] = 2;
        v2.drain(22..28); // 去掉 v3 的 6B 尾部（从 exhaustion 到 flags）
        drop(s);
        {
            let db = Database::open(&WorldStore::store_path(&dir, seed)).unwrap();
            let tx = db.begin_write().unwrap();
            {
                let mut t = tx.open_table(PLAYERS).unwrap();
                t.insert("legacy-v2", v2.as_slice()).unwrap();
            }
            tx.commit().unwrap();
        }
        let again = WorldStore::open(&dir, seed).unwrap();
        let old = again.load_player("legacy-v2").unwrap().unwrap();
        assert_eq!(old.total_xp(), 12);
        assert_eq!(old.exhaustion(), 0.0);
        assert_eq!(old.persisted_gamemode(), crate::inventory::SETTINGS_GAMEMODE_SURVIVAL);
        assert_eq!(old.persisted_tool_enchant(), crate::inventory::SETTINGS_ENCHANT_NONE);
        cleanup(&dir);
    }

    /// P77：players 组分 roundtrip（P100 起当前编码 v5）；v3 旧记录缺组分回退 None。
    #[test]
    fn p77_player_v4_potion_roundtrip_and_v3_compat() {
        let dir = tmp("p77-player-v4");
        let seed = 914;
        let s = WorldStore::open(&dir, seed).unwrap();
        let mut inv = PlayerInventory::new();
        let potion = crate::drops::ITEM_POTION;
        let awkward = crate::brewing::potion_index("minecraft:awkward").unwrap();
        let holder = crate::brewing::potion_holder_id(awkward);
        inv.set_slot_with_potion(9, Some((potion, 2, Some(holder))));
        inv.set_slot(10, Some((crate::STONE_BLOCK_ID as i32, 3)));
        s.save_player("uuid-p77", &inv).unwrap();
        let back = s.load_player("uuid-p77").unwrap().unwrap();
        assert_eq!(back.get_with_potion(9), Some((potion, 2, Some(holder))));
        assert_eq!(back.potion_at(10), None, "stone stays component-free");
        // 包体：药水瓶带 53，石头无组分。
        let slots = back.to_protocol_slots();
        assert_eq!(slots[9].potion, Some(holder));
        assert_eq!(slots[10].potion, None);
        // v3 旧记录（无组分尾）回退 None，不断会话。
        let raw = s.db.begin_read().unwrap();
        let t = raw.open_table(PLAYERS).unwrap();
        let v3 = t.get("uuid-p77").unwrap().unwrap().value().to_vec();
        drop(t);
        drop(raw);
        // v4->v3：版本号改 3，并逐条目去掉 flag/holder（本测仅 1 药水条目）。
        // 简化：手写一条 v3 记录（同槽无组分），验证缺省。
        let mut manual = vec![3u8, 0];
        manual.extend_from_slice(&1i32.to_be_bytes());
        manual.extend_from_slice(&0i32.to_be_bytes());
        manual.extend_from_slice(&20.0f32.to_be_bytes());
        manual.extend_from_slice(&20i32.to_be_bytes());
        manual.extend_from_slice(&5.0f32.to_be_bytes());
        manual.extend_from_slice(&0.0f32.to_be_bytes());
        manual.push(0);
        manual.push(0);
        manual.push(1);
        manual.push(9);
        manual.extend_from_slice(&potion.to_be_bytes());
        manual.extend_from_slice(&1i32.to_be_bytes());
        assert_eq!(v3[0], 5, "current encode must be v5 (P100)");
        drop(s);
        {
            let db = Database::open(&WorldStore::store_path(&dir, seed)).unwrap();
            let tx = db.begin_write().unwrap();
            {
                let mut t = tx.open_table(PLAYERS).unwrap();
                t.insert("legacy-v3", manual.as_slice()).unwrap();
            }
            tx.commit().unwrap();
        }
        let again = WorldStore::open(&dir, seed).unwrap();
        let old = again.load_player("legacy-v3").unwrap().unwrap();
        assert_eq!(old.get(9), Some((potion, 1)));
        assert_eq!(old.potion_at(9), None, "v3 legacy falls back to None");
        cleanup(&dir);
    }

    /// P100：players 记录 v5 通用组件 roundtrip；手写 v4 记录（potion 标志、无组件块）兼容读。
    #[test]
    fn p100_player_v5_components_roundtrip_and_v4_compat() {
        use mc_protocol::packets::ComponentEntry;
        let dir = tmp("p100-player-v5");
        let seed = 915;
        let s = WorldStore::open(&dir, seed).unwrap();
        let mut inv = PlayerInventory::new();
        let stack = crate::inventory_components::StackWithComponents {
            item_id: 55,
            count: 1,
            potion: None,
            components: vec![ComponentEntry::damage(37), ComponentEntry::enchantments(vec![(3, 2)])],
            removed: vec![19],
        };
        inv.set_slot_with_components(9, Some(stack.clone()));
        s.save_player("uuid-p100", &inv).unwrap();
        let back = s.load_player("uuid-p100").unwrap().unwrap();
        assert_eq!(back.get_with_components(9), Some(stack), "v5 generic components must survive");
        assert_eq!(back.protocol_slot(9).damage(), Some(37));
        assert_eq!(back.protocol_slot(9).removed, vec![19]);
        drop(s);
        // 手写 v4 记录：header v3 形（29B）+ 1 条目（slot/id/count/potion_flag=1+holder）。
        let potion = crate::drops::ITEM_POTION;
        let holder = crate::brewing::potion_holder_id(crate::brewing::potion_index("minecraft:awkward").unwrap());
        let mut v4 = vec![4u8, 0];
        v4.extend_from_slice(&1i32.to_be_bytes());
        v4.extend_from_slice(&0i32.to_be_bytes());
        v4.extend_from_slice(&20.0f32.to_be_bytes());
        v4.extend_from_slice(&20i32.to_be_bytes());
        v4.extend_from_slice(&5.0f32.to_be_bytes());
        v4.extend_from_slice(&0.0f32.to_be_bytes());
        v4.push(0);
        v4.push(0);
        v4.push(1);
        v4.push(9);
        v4.extend_from_slice(&potion.to_be_bytes());
        v4.extend_from_slice(&2i32.to_be_bytes());
        v4.push(1);
        v4.extend_from_slice(&holder.to_be_bytes());
        {
            let db = Database::open(&WorldStore::store_path(&dir, seed)).unwrap();
            let tx = db.begin_write().unwrap();
            {
                let mut t = tx.open_table(PLAYERS).unwrap();
                t.insert("legacy-v4", v4.as_slice()).unwrap();
            }
            tx.commit().unwrap();
        }
        let again = WorldStore::open(&dir, seed).unwrap();
        let old = again.load_player("legacy-v4").unwrap().unwrap();
        assert_eq!(old.get_with_potion(9), Some((potion, 2, Some(holder))), "v4 potion preserved");
        assert_eq!(old.components_at(9), (Vec::new(), Vec::new()), "v4 has no generic components");
        cleanup(&dir);
    }

    /// P53 A7：stats 表累加/范围筛选/旧库缺表视为空。
    #[test]
    fn stats_accumulate_and_filter_by_day() {
        let dir = tmp("p53-stats");
        let seed = 912;
        let s = WorldStore::open(&dir, seed).unwrap();
        assert!(s.stats_between("nobody", None, None).unwrap().is_empty());
        let day = WorldStore::current_stat_day();
        s.record_stat("uuid-a", stat_id::MINED, 2).unwrap();
        s.record_stat("uuid-a", stat_id::MINED, 3).unwrap();
        s.record_stat("uuid-a", stat_id::DEATHS, 1).unwrap();
        s.record_stat("PlayerA", stat_id::MINED, 2).unwrap();
        let all = s.stats_between("uuid-a", None, None).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0], (stat_id::MINED, day, 5));
        assert_eq!(all[1], (stat_id::DEATHS, day, 1));
        assert!(s.stats_between("uuid-a", Some(day + 1), None).unwrap().is_empty());
        assert_eq!(s.stats_between("uuid-a", None, Some(day)).unwrap().len(), 2);
        drop(s);
        let reopened = WorldStore::open(&dir, seed).unwrap();
        assert_eq!(reopened.stats_between("PlayerA", None, None).unwrap()[0].2, 2);
        cleanup(&dir);
    }

    /// 老库 `meta.generator` 无 `|worldgen=` 后缀时按 v1 解释并可补写。
    #[test]
    fn legacy_generator_meta_is_treated_as_v1() {
        let dir = tmp("genver-legacy");
        let seed = 910;
        let path = WorldStore::store_path(&dir, seed);
        {
            let s = WorldStore::open(&dir, seed).unwrap();
            drop(s);
            let db = Database::open(&path).unwrap();
            let tx = db.begin_write().unwrap();
            meta_put(&tx, META_GENERATOR, GENERATOR.as_bytes()).unwrap();
            tx.commit().unwrap();
        }
        let s = WorldStore::open(&dir, seed).unwrap();
        assert_eq!(s.generator_version().unwrap(), 1);
        s.ensure_generator_version(1).unwrap();
        assert!(meta_str_read(&s.db, META_GENERATOR).unwrap().unwrap().contains("worldgen=1"));
        cleanup(&dir);
    }

    /// P54 A5：journal 按 seq 保留窗口；未确认 blocks 落盘时必须拒绝裁剪。
    #[test]
    fn journal_trim_keeps_recent_window_and_requires_flushed_blocks() {
        let dir = tmp("journal-trim");
        let seed = 911;
        let s = WorldStore::open(&dir, seed).unwrap();
        for i in 0..10 {
            s.set_block(i, 100, i, STONE_BLOCK_ID).unwrap();
        }
        assert_eq!(s.journal_stats().unwrap().0, 10);
        assert!(s.trim_journal(4, false).is_err(), "must not trim before blocks are flushed");
        let removed = s.trim_journal(4, true).unwrap();
        assert_eq!(removed, 6);
        let (seq, count, oldest, _bytes) = s.journal_stats().unwrap();
        assert_eq!(seq, 10, "seq is monotonic across trims");
        assert_eq!(count, 4);
        assert_eq!(oldest, 6);
        assert_eq!(s.replay().unwrap().len(), 4);
        assert_eq!(s.block(9, 100, 9).unwrap(), Some(STONE_BLOCK_ID), "retained edits still replayable");
        drop(s);
        let reopened = WorldStore::open(&dir, seed).unwrap();
        assert_eq!(reopened.journal_stats().unwrap().1, 4);
        cleanup(&dir);
    }

    /// P54 A6：时间/天气写入 meta，缺省回退由 WorldTimeState 处理。
    #[test]
    fn world_time_and_weather_persist_in_meta() {
        let dir = tmp("world-time-meta");
        let seed = 912;
        let s = WorldStore::open(&dir, seed).unwrap();
        assert_eq!(s.world_time().unwrap(), None);
        assert_eq!(s.weather().unwrap(), None);
        s.set_world_time(13_000).unwrap();
        s.set_weather(2).unwrap();
        drop(s);
        let reopened = WorldStore::open(&dir, seed).unwrap();
        assert_eq!(reopened.world_time().unwrap(), Some(13_000));
        assert_eq!(reopened.weather().unwrap(), Some(2));
        cleanup(&dir);
    }

    /// P54 A8：工作台快照在关闭/重开后保持 10 槽内容与 owner/last_saved。
    #[test]
    fn craft_snapshot_survives_reopen() {
        let dir = tmp("craft-snapshot");
        let seed = 913;
        let owner = "550e8400-e29b-41d4-a716-446655440000";
        let pos = (5, 70, 8);
        let key = craft_container_key(owner, pos);
        let mut grid = [None; 10];
        grid[1] = Some((42, 9));
        grid[9] = Some((7, -3));
        let snap = CraftSnapshot {
            owner: owner.into(),
            pos,
            last_saved: 1_700_000_000,
            grid,
        };
        {
            let s = WorldStore::open(&dir, seed).unwrap();
            s.save_craft_snapshot(&snap).unwrap();
            assert_eq!(s.craft_snapshots().unwrap().len(), 1);
        }
        let s = WorldStore::open(&dir, seed).unwrap();
        assert_eq!(s.load_craft_snapshot(&key).unwrap(), Some(snap));
        assert!(s.delete_craft_snapshot(&key).unwrap());
        assert!(!s.delete_craft_snapshot(&key).unwrap());
        assert!(s.craft_snapshots().unwrap().is_empty());
        drop(s);
        cleanup(&dir);
    }
}
