//! drop_state: 掉落物实体 + 背包的 net 线程共享状态，只兼容 26.3/777。
//!
//! 设计（P17 模式的延续）：socket 仍在 net 线程，ECS 没有写通道，因此掉落物的
//! 生成/同步/拾取判定与背包同步都在 net 线程完成（权威逻辑见
//! `mc_world::{ItemEntities, PlayerInventory}` 纯逻辑模块，本文件只做
//! 并发容器 + 存档 + 发包所需的派生状态）。
//!
//! - `items`：全服唯一的 `ItemEntities`（entity_id 全局自增，`next_id` 从 1000 起，
//!   与 LoginPlay entity_id=1 不冲突，永不复用，重启后从 1000 重新开始）。
//! - `orbs`（P31）：独立的 `XpOrbEntities` 经验球池，共用上面的全局 id 分配；
//!   物理与 items 同在全服唯一 ticker 推进，拾取/视距同步在连接侧做。
//! - `inventories`：conn_id → 背包；Join 时按用户名读盘（缺文件=新背包+石头开局），
//!   拾取/放置/断线时刷盘（`player-<user>-<seed>.dat`，seed 隔离；键用用户名而非 uuid，
//!   因离线模式 uuid 每次随机，见 `mc_world::inventory` 文档）。
//! - `known`：conn_id → 该连接已见实体（视距过滤：离开视距发 Remove，进入补发）。

use mc_world::crops::PlantKind;
use mc_world::store::{craft_container_key, CraftSnapshot, TimerKind, TimerRecord, WorldStore};
use mc_world::survival::Activity;
use mc_world::{ItemEntities, MutableWorld, PlayerInventory, SurvivalState, XpOrbEntities};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};
use tracing::{debug, warn};

use super::broadcast::BroadcastHub;
use super::chunk_cache::ChunkCache;
use super::timer_spec::{self, Restored};
mod timer_io;
mod survival;
mod gameplay;
mod session_persist;
pub use gameplay::{enchant_code, gamemode_code, stat_name};

/// 全服掉落物物理节拍（ms）：只由 [`DropState::start_global_tick`] 的一个 ticker 驱动。
pub const DROP_TICK_MS: u64 = 50;

/// 掉落物 entity_id 起始（避开 LoginPlay entity_id=1）。
pub const FIRST_DROP_ENTITY_ID: i32 = 1000;
/// 拾取动画 collector（本服 LoginPlay entity_id 恒为 1）。
pub const PLAYER_ENTITY_ID: i32 = 1;
/// 新背包开局石头数量（ hotbar 槽 36），保证“放置扣 1”可验证；后续按生存模式替换。
pub const STARTER_STONE_COUNT: i32 = mc_world::inventory::STARTER_COUNT;
/// P40 饥饿节拍：生产 400 ticks = 20s 扣一格（饱和优先）；测试经 `set_hunger_ticks` 调小。
pub const DEFAULT_HUNGER_TICKS: u64 = 400;
/// P40 饥饿扣血节拍：生产 200 ticks = 10s 扣 1 点；测试可经 `set_starvation_ticks` 调小。
pub const DEFAULT_STARVATION_TICKS: u64 = 200;

/// P47 工作台会话：右键放置 `crafting_table` 后按连接登记，槽 0 结果 + 1..=9 合成格。
/// **MVP**：只存内存会话（不写存档），断线即丢；背包本体仍由 `PlayerInventory` 持久化。
#[derive(Debug, Clone)]
pub struct Craft9Session {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub grid: [Option<(i32, i32)>; mc_world::crafting::GRID9_SIZE],
}

/// P60 拖拽分堆（QUICK_CRAFT）进行态：按连接记录起始窗口/左右键/已划过槽。
/// 任何非拖拽点击、断线都会清掉；end 时按 vanilla 口径从光标均分。
/// P67 切石机会话：右键切石机方块后按连接登记；input 输入格，selected 配方下标。
#[derive(Debug, Clone)]
pub struct StoneSession {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub input: Option<(i32, i32)>,
    pub selected: usize,
}

/// P68 炉子会话：右键炉子/高炉/烟熏炉后按连接登记；槽 0 输入/1 燃料/2 结果。
/// **MVP**：只存内存会话（不写存档），断线即丢（与 StoneSession 同口径）；
/// 进度由全服唯一 ticker 推进（连接侧绝不 tick，P18.1 R1）。
#[derive(Debug, Clone)]
pub struct FurnaceSession {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub kind: mc_world::furnace::FurnaceKind,
    pub input: Option<(i32, i32)>,
    pub fuel: Option<(i32, i32)>,
    pub result: Option<(i32, i32)>,
    pub progress: i32,
    pub total: i32,
    pub lit_left: i32,
    pub lit_total: i32,
    /// 已烧出但未领取的经验（取餐时 floor 后经 0x69 发放，余数保留）。
    pub xp_due: f32,
    /// 上次已同步的 ContainerData 四值（0x13 差量发送用）。
    pub last_data: [i32; 4],
}

/// P68 营火会话：右键营火后按连接登记；4 格并行、无燃料、无 GUI（原版即无 GUI）。
/// 每格 `(输入, 数量, 进度)`，`progress < 0` 表示已烤好（取餐前为成品）。
/// **MVP**：内存会话不存档；多人同营火各看各的 4 格（见 HANDOFF §5.57）。
#[derive(Debug, Clone)]
pub struct CampfireSession {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub slots: [Option<(i32, i32, i32)>; 4],
    /// 已烤好但未领取的经验（取餐时 floor 后经 0x69 发放，余数保留）。
    pub xp_due: f32,
}

/// P69 锻造会话：右键锻造台后按连接登记；槽 template/base/addition。
/// **MVP**：只存内存会话（不写存档），断线即丢（与 StoneSession 同口径）。
#[derive(Debug, Clone)]
pub struct SmithSession {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub template: Option<(i32, i32)>,
    pub base: Option<(i32, i32)>,
    pub addition: Option<(i32, i32)>,
}

/// P69 酿造会话：右键酿造台后按连接登记；3 瓶 + 试剂 + 燃料。
/// 瓶内药水类型是 potion_contents 组分（Slot 无 component 口径），按槽跟踪
/// （新放入记 water 默认，见 HANDOFF §5.58）；进度由全服唯一 ticker 推进。
/// **MVP**：只存内存会话（不写存档），断线即丢。
#[derive(Debug, Clone)]
pub struct BrewSession {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    /// 3 瓶：`(物品, 数量, potion 下标)`，下标进 [`mc_world::brewing::POTIONS`]。
    pub bottles: [Option<(i32, i32, usize)>; 3],
    pub reagent: Option<(i32, i32)>,
    pub fuel: Option<(i32, i32)>,
    /// 剩余 ticks（0=空闲；data0），总量（data2）。
    pub remaining: i32,
    pub total: i32,
    /// 燃料剩余用量（data1）与总量（data3，1 烈焰粉=20）。
    pub fuel_uses: i32,
    pub fuel_total: i32,
    /// 上次已同步的 ContainerData 四值（0x13 差量发送用）。
    pub last_data: [i32; 4],
}

#[derive(Debug, Clone)]
pub struct DragState {
    pub window: i32,
    pub left: bool,
    pub slots: Vec<i16>,
}

/// P22/P33 作物条目：种下时的全局 tick + 上次已广播的 age + 作物规格。
/// 生长只由全服唯一 ticker 推进（P18.1 R1：连接侧绝不 tick），阶段变更经
/// `MutableWorld::set` 落子并走 hub 广播 fan-out；挖掉后由挖掘路径显式摘除。
#[derive(Debug, Clone, Copy)]
struct CropEntry {
    planted_tick: u64,
    stage: u8,
    /// P33：按作物自己的 base/max_age 计算阶段与落子（小麦仍是同一张表的一项）。
    crop: &'static mc_world::crops::CropSpec,
}

/// P37 新植物条目：五种生长模型共用一个跟踪 map。
/// `stage` 在 age 模型里是 age，在竖向模型里是已长高度（0=基部），
/// 在树模型里恒 0（单次到期），在侧面模型里是 age。
#[derive(Debug, Clone, Copy)]
struct PlantEntry {
    kind: mc_world::crops::PlantKind,
    planted_tick: u64,
    stage: u8,
    /// 可可的 facing 索引（0..3），其它模型为 0。
    facing: u8,
    /// 瓜果已落过一颗（MVP：每株只结一次）。
    fruit_done: bool,
}

/// net 线程共享的掉落/背包状态（`Arc` 进 `PlayOptions`）。
///
/// 物理权威（下落/age/despawn/支撑重算）只由 [`Self::start_global_tick`] 启动的
/// **单个** ticker 驱动，与本文件的连接态无关；每个连接只做拾取/视距同步。
#[derive(Debug)]
pub struct DropState {
    pub items: Mutex<ItemEntities>,
    /// P31 经验球独立实体池（entity_id 与物品共用 `alloc_id`，不会冲突）。
    /// 物理只由 [`Self::physics_tick`] 推进，连接侧绝不 tick（P18.1 R1）。
    pub orbs: Mutex<XpOrbEntities>,
    inventories: Mutex<HashMap<u64, PlayerInventory>>,
    /// P40 per-conn 生存状态（health/food/saturation）；与背包同锁外独立，
    /// 只在全服唯一 ticker 内推进（连接侧只发包/应用伤害结果）。
    survival: Mutex<HashMap<u64, SurvivalState>>,
    /// P40 饥饿/饿死节拍（全局 tick 计数；测试可调小加速）。
    hunger_ticks: AtomicU64,
    starvation_ticks: AtomicU64,
    known: Mutex<HashMap<u64, HashSet<i32>>>,
    next_id: AtomicI32,
    /// 物理 tick 次数（只统计 `ItemEntities::tick()`，与在线连接数无关；测试可观测）。
    tick_count: AtomicU64,
    /// P22 作物：(x,y,z) → 条目；种下时登记，挖掉时摘除，生长由全局 ticker 推进。
    crops: Mutex<HashMap<(i32, i32, i32), CropEntry>>,
    /// P22 每阶段 tick 数（生产 1200；测试可经 `set_stage_ticks` 调小）。
    stage_ticks: AtomicU64,
    /// P26 树苗：(x,y,z) → 种下 tick；到期长成小橡树，挖苗/挖土取消（仿 `uproot_crop`）。
    /// 另起同构结构而不复用 `crops`（理由见 `tick_saplings`）：作物是多阶段 age 推进，
    /// 树苗是单次到期替换为多格树，计时（固定 7200）与落子（57 格广播）语义完全不同，
    /// 共用一个 map 会把阶段/间隔耦合在一起，重启认领与摘除条件也不同（树苗多查土壤）。
    saplings: Mutex<HashMap<(i32, i32, i32), u64>>,
    /// P26 树苗生长 tick 数（生产 `SAPLING_GROW_TICKS` = 7200 ≈ 6min；测试调小）。
    sapling_ticks: AtomicU64,
    /// P37：新植物（新 age 作物/新树苗/竖向/侧面/瓜果梗）跟踪。
    /// 与旧 `crops`/`saplings` 分表，避免改变 P22/P26/P33 的计数与摘除语义。
    plants: Mutex<HashMap<(i32, i32, i32), PlantEntry>>,
    /// P37：新植物每阶段 tick 的生产值（`WHEAT_TICKS_PER_STAGE`），测试可整体调小。
    plant_ticks: AtomicU64,
    /// P27 失支撑树叶：pos → 登记时的全局 tick；到期且半径内无原木即 decay。
    /// 登记只由原木被挖触发（`schedule_leaf_decay_around`），自然树天然有支撑，
    /// 无需全世界扫描（见 HANDOFF §5）。
    pending_leaves: Mutex<HashMap<(i32, i32, i32), u64>>,
    /// P27 树叶 decay 延迟 tick 数（生产 `LEAF_DECAY_TICKS` = 100 ≈ 5s；测试调小）。
    leaf_decay_ticks: AtomicU64,
    /// P22 生长广播用 hub（`serve` 在 world+drops+hub 齐备时注入；None 则生长只落子不广播）。
    hub: Mutex<Option<Arc<BroadcastHub>>>,
    /// P22 生长缓存失效用（同上；None 则跳过失效，下次编辑时自然重编）。
    cache: Mutex<Option<Arc<ChunkCache>>>,
    /// 全服 ticker 是否已启动（每份 DropState 至多一个）。
    tick_started: AtomicBool,
    /// 当前代 ticker 的停止标志；每次 `start_global_tick` 装一个全新的 Arc。
    /// `stop` 只置旧代标志，`restart` 装新标志，旧线程即使还在 sleep 也不会误读新标志。
    stop_flag: Mutex<Option<Arc<AtomicBool>>>,
    save_dir: PathBuf,
    seed: i64,
    /// P36.2：redb 模式共享存储（`new()` 仍为 None，旧路径逐字节不变）。
    store: Option<Arc<WorldStore>>,
    /// P39：构造时从 redb `timers` 一次读入、尚未被 `adopt_existing_*` 认领的记录。
    /// 树叶观察在构造时直接进 `pending_leaves`；其余三类由 `serve` 的认领入口消耗。
    restored_timers: Mutex<Vec<TimerRecord>>,
    /// conn_id → 用户名（redb 的 players 表兼容镜像键；load/unload 时维护）。
    player_tags: Mutex<HashMap<u64, String>>,
    /// P51：conn_id → 稳定 UUID 字符串（存档主键；旧入口未绑定时退化成用户名键）。
    player_uuids: Mutex<HashMap<u64, String>>,
    /// P47 工具附魔开关（时运/精准采集）：服务端权威的连接态，默认无附魔；
    /// 不解析 Slot data component（需注册表驱动解码，猜字节会错位 TCP 流），
    /// 由管理面板 `/api/tool-enchant` 设置，挖掘判定经 `drops_for_block_with_tool` 读取。
    tool_enchants: Mutex<HashMap<u64, mc_world::tools::ToolEnchant>>,
    /// P47 工作台 3×3 会话（仅当前连接/进程内；无 block entity 存档 MVP）。
    craft9: Mutex<HashMap<u64, Craft9Session>>,
    /// P67 切石机会话（P70 起断线落盘 + 重进恢复，见 session_persist）。
    stone: Mutex<HashMap<u64, StoneSession>>,
    /// P68 炉子会话（P70 起断线落盘 + 重进恢复，进度/经验一并落盘）。
    furnace: Mutex<HashMap<u64, FurnaceSession>>,
    /// P70 营火共享格：全服唯一，按方块 pos 键（多人同看同取；断线不丢）。
    /// 谁在看哪堆火另记 `campfire_watch`（断线只清观看关系，不清共享格）。
    campfire: Mutex<HashMap<(i32, i32, i32), CampfireSession>>,
    /// P70 营火观看关系：conn_id → 火堆 pos（断线清理）。
    campfire_watch: Mutex<HashMap<u64, (i32, i32, i32)>>,
    /// P69 锻造/酿造会话（P70 起断线落盘 + 重进恢复，瓶内类型一并落盘）。
    smith: Mutex<HashMap<u64, SmithSession>>,
    brew: Mutex<HashMap<u64, BrewSession>>,
    /// P60 拖拽分堆进行态（QUICK_CRAFT 起拖→加槽→落子；非拖拽点击/断线清零）。
    drag: Mutex<HashMap<u64, DragState>>,
    // --- P53 批次 1：四项独立开关 + 纯服务端状态（全服唯一 ticker 推进） ---
    xp_merge_enabled: AtomicBool,
    hunger_detail_enabled: AtomicBool,
    settings_persist_enabled: AtomicBool,
    stats_enabled: AtomicBool,
    /// P54 A8：工作台会话落盘开关（默认开；仅 redb 模式生效）。
    craft_persist_enabled: AtomicBool,
    /// P54 A6：全服时间/天气（挂同一唯一 ticker，不随连接数倍增）。
    world_time: Mutex<Option<Arc<mc_world::world_time::WorldTimeState>>>,
    /// per-conn 活动标记（连接侧只设置，ticker 才推进疲劳度）。
    activities: Mutex<HashMap<u64, Activity>>,
    /// per-conn 疲劳度浮点伴随状态（与背包 exhaustion 字段同步落盘）。
    exhaustions: Mutex<HashMap<u64, f32>>,
    /// per-conn 上次已同步的经验球位置（0x23 位置差；新实体由 Spawn 路径处理）。
    orb_synced: Mutex<HashMap<u64, HashMap<i32, (f64, f64, f64)>>>,
    /// Join 读盘得到的后台设置（hub 注册后应用，避免改 Join 包序）。
    pending_settings: Mutex<HashMap<u64, (u8, u8)>>,
    /// legacy（无 redb）模式的内存统计兜底；redb 模式真相源是 `stats` 表。
    stats_mem: Mutex<HashMap<(String, u32, u32), u64>>,
}

impl DropState {
    /// 旧稀疏档模式（测试/显式 legacy 配置）。生产 redb 模式请用 `with_store`。
    pub fn new(save_dir: PathBuf, seed: i64) -> Self {
        Self::with_store(save_dir, seed, None)
    }

    /// redb / legacy 双模式构造；背包读写只改这两个入口，发包与判定逻辑不变。
    ///
    /// P39 redb 模式：启动时把 `meta.tick_offset` 恢复为全局 tick 基线，并一次读入
    /// `timers`（树叶观察直接进内存，其余留给 `adopt_existing_*` 按原 planted/stage
    /// 认领）。legacy 模式（`store=None`）完全不变：tick 从 0 起、认领重计时。
    pub fn with_store(save_dir: PathBuf, seed: i64, store: Option<Arc<WorldStore>>) -> Self {
        let tick_offset = store
            .as_ref()
            .map(|s| s.tick_offset().unwrap_or_else(|e| {
                warn!("redb tick_offset load failed seed={seed} ({e})");
                0
            }))
            .unwrap_or(0);
        let me = Self {
            items: Mutex::new(ItemEntities::new()),
            orbs: Mutex::new(XpOrbEntities::new()),
            inventories: Mutex::new(HashMap::new()),
            survival: Mutex::new(HashMap::new()),
            hunger_ticks: AtomicU64::new(DEFAULT_HUNGER_TICKS),
            starvation_ticks: AtomicU64::new(DEFAULT_STARVATION_TICKS),
            known: Mutex::new(HashMap::new()),
            next_id: AtomicI32::new(FIRST_DROP_ENTITY_ID),
            tick_count: AtomicU64::new(tick_offset),
            crops: Mutex::new(HashMap::new()),
            stage_ticks: AtomicU64::new(mc_world::WHEAT_TICKS_PER_STAGE),
            saplings: Mutex::new(HashMap::new()),
            sapling_ticks: AtomicU64::new(mc_world::SAPLING_GROW_TICKS),
            plants: Mutex::new(HashMap::new()),
            plant_ticks: AtomicU64::new(mc_world::WHEAT_TICKS_PER_STAGE),
            pending_leaves: Mutex::new(HashMap::new()),
            leaf_decay_ticks: AtomicU64::new(mc_world::LEAF_DECAY_TICKS),
            hub: Mutex::new(None),
            cache: Mutex::new(None),
            tick_started: AtomicBool::new(false),
            stop_flag: Mutex::new(None),
            save_dir,
            seed,
            store,
            restored_timers: Mutex::new(Vec::new()),
            player_tags: Mutex::new(HashMap::new()),
            player_uuids: Mutex::new(HashMap::new()),
            tool_enchants: Mutex::new(HashMap::new()),
            craft9: Mutex::new(HashMap::new()),
            stone: Mutex::new(HashMap::new()),
            furnace: Mutex::new(HashMap::new()),
            campfire: Mutex::new(HashMap::new()),
            campfire_watch: Mutex::new(HashMap::new()),
            smith: Mutex::new(HashMap::new()),
            brew: Mutex::new(HashMap::new()),
            drag: Mutex::new(HashMap::new()),
            xp_merge_enabled: AtomicBool::new(false),
            hunger_detail_enabled: AtomicBool::new(false),
            settings_persist_enabled: AtomicBool::new(false),
            stats_enabled: AtomicBool::new(false),
            craft_persist_enabled: AtomicBool::new(true),
            world_time: Mutex::new(None),
            activities: Mutex::new(HashMap::new()),
            exhaustions: Mutex::new(HashMap::new()),
            orb_synced: Mutex::new(HashMap::new()),
            pending_settings: Mutex::new(HashMap::new()),
            stats_mem: Mutex::new(HashMap::new()),
        };
        if let Some(store) = &me.store {
            match store.timers() {
                Ok(timers) => {
                    let mut pending = me.pending_leaves.lock().unwrap_or_else(|p| p.into_inner());
                    let mut restored = me.restored_timers.lock().unwrap_or_else(|p| p.into_inner());
                    for rec in timers {
                        match Restored::from_record(&rec) {
                            Some(Restored::Leaf) => {
                                pending.entry(rec.pos).or_insert(rec.planted_tick);
                            }
                            Some(_) => restored.push(rec),
                            None => warn!("redb timer ignored: unknown spec={} kind={:?}", rec.spec, rec.kind),
                        }
                    }
                }
                Err(e) => warn!("redb timers load failed seed={} ({e})", me.seed),
            }
        }
        me
    }

    pub fn seed(&self) -> i64 {
        self.seed
    }

    /// 背包存档目录（P25 管理面板测试定位落盘文件用；生产路径不变）。
    pub fn save_dir(&self) -> PathBuf {
        self.save_dir.clone()
    }

    /// 全服物理 tick 次数；仅 `physics_tick` 递增，连接侧不会改动。
    pub fn tick_count(&self) -> u64 {
        self.tick_count.load(Ordering::Relaxed)
    }

    /// 启动全服唯一的掉落物理 ticker（50ms 一次）：支撑重算 + 物理 + despawn。
    ///
    /// - 用独立 `std::thread` 而非 tokio task：`DropState::new` 在单测（无 runtime）
    ///   里也会被调用，本函数只在显式调用时启动，不依赖任何 runtime。
    /// - 重复调用只生效一次（返回 `false`）；多连接共享同一份 `Arc<DropState>`，
    ///   不会因为连接数增加而产生第二份物理 tick。
    /// - 显式停止用 [`Self::stop_global_tick`]：线程在下一个 50ms 周期检查停止标志后
    ///   退出（最多再等一个节拍，不再多跑一次 `physics_tick`）。停止后可再次 start：
    ///   `tick_count` **不重置**、继续累加；实体/背包等服务端状态也原样保留。
    /// - 每代 ticker 用独立的 `Arc<AtomicBool>`：stop 只影响旧代，restart 装新标志，
    ///   旧线程即使仍在 sleep 也不会因共用标志被复位而变成第二个 ticker。
    /// - 服务端状态级验证；真机手感 T1–T13 仍需人工确认。
    pub fn start_global_tick(self: &Arc<Self>, world: Arc<MutableWorld>) -> bool {
        // 与 stop 共用同一把锁：tick_started 切换与 stop_flag 安装必须原子，
        // 否则 stop 与 restart 交错时会误停新代，或留下一个无人能停的幽灵 ticker。
        let mut guard = self.stop_flag.lock().unwrap_or_else(|p| p.into_inner());
        if self.tick_started.swap(true, Ordering::SeqCst) {
            return false;
        }
        let stop = Arc::new(AtomicBool::new(false));
        *guard = Some(Arc::clone(&stop));
        drop(guard);

        let me = Arc::clone(self);
        let thread_stop = Arc::clone(&stop);
        let spawned = std::thread::Builder::new()
            .name("mc-drop-tick".to_string())
            .spawn(move || {
                let stop = thread_stop;
                let period = Duration::from_millis(DROP_TICK_MS);
                let mut next = Instant::now();
                loop {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    next += period;
                    let now = Instant::now();
                    if next > now {
                        std::thread::sleep(next - now);
                    } else {
                        // 落后超过一个节拍：重新对齐，避免忙等追帧。
                        next = now + period;
                    }
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    me.physics_tick(&world);
                }
            });
        match spawned {
            Ok(_) => true,
            Err(e) => {
                warn!("start global drop tick failed ({e})");
                stop.store(true, Ordering::SeqCst);
                let mut guard = self.stop_flag.lock().unwrap_or_else(|p| p.into_inner());
                self.tick_started.store(false, Ordering::SeqCst);
                *guard = None;
                false
            }
        }
    }

    /// 停止全服唯一的掉落物理 ticker（幂等）。
    ///
    /// - 返回 `true` 表示确实停了一个运行中的 ticker；`false` 表示当前没有 ticker。
    /// - 只置停止标志、不 join：线程在下一个 50ms 检查点自行退出；`tick_count`
    ///   不重置，实体/背包状态也不动。之后可再次调用 [`Self::start_global_tick`]，
    ///   新代 ticker 从原计数继续累加。
    /// - 服务端状态级验证；真机手感 T1–T13 仍需人工确认。
    pub fn stop_global_tick(&self) -> bool {
        // 与 start 同一把锁：先确认是哪一代、再置停，避免新代标志被旧 stop 误伤。
        let guard = self.stop_flag.lock().unwrap_or_else(|p| p.into_inner());
        if !self.tick_started.swap(false, Ordering::SeqCst) {
            return false;
        }
        if let Some(stop) = guard.as_ref() {
            stop.store(true, Ordering::SeqCst);
        }
        true
    }

    /// 全服唯一物理 tick：支撑被挖空的重算与 `ItemEntities::tick()` 在同一把写锁内，
    /// 避免连接侧看到「已解除静息但还没下落」的中间态。
    fn physics_tick(&self, world: &MutableWorld) {
        // P54 A6：时间/天气随**本唯一 ticker**推进（每连接不重复）；天气到期只切
        // 服务端状态，`0x27` 天气 type 未真机确认，绝不猜字节发广播。
        let time = self.world_time();
        let weather_changed = time.advance_tick();
        if weather_changed {
            debug!("world weather expired → clear (server state only; 0x27 type unconfirmed)");
        }
        let now_tick = self.tick_count.load(Ordering::Relaxed) + 1;
        if now_tick % 200 == 0 {
            if let Some(store) = &self.store {
                let (tick, weather) = time.snapshot();
                if let Err(e) = store.set_world_time(tick).and_then(|_| store.set_weather(weather)) {
                    debug!("world time persist failed ({e})");
                }
            }
        }
        let mut items = self.items.lock().unwrap_or_else(|p| p.into_inner());
        let unsupported = items
            .find_unsupported(|s| world.get(s.0, s.1, s.2) != mc_world::AIR_BLOCK_ID);
        for (id, s) in unsupported {
            let new_rest = world.drop_rest_y(s.0, s.2, s.1) as f64;
            items.resume_fall(id, new_rest);
        }
        items.tick();
        self.tick_count.fetch_add(1, Ordering::Relaxed);
        drop(items);
        // P22 作物生长：同一 ticker 内推进，与掉落物理同节拍（50ms），连接侧不参与。
        self.tick_crops(world);
        // P37 新植物生长：与旧作物/树苗同一个 50ms ticker，连接侧绝不推进。
        self.tick_plants(world);
        // P26 树苗生长：同一 ticker 内推进，连接侧绝不碰（P18.1 R1 不重犯）。
        self.tick_saplings(world);
        // P27 树叶 decay：同一 ticker 内推进，连接侧绝不碰。
        self.tick_leaves(world);
        // P31 经验球物理：与掉落物同一全服 ticker、同一节拍（50ms），连接侧绝不 tick。
        // 放在原有作物/树苗/树叶之后，保持旧行为时序不变；锁顺序恒为 items → orbs
        //（连接侧不同时持两把锁），避免死锁。
        let mut orbs = self.orbs.lock().unwrap_or_else(|p| p.into_inner());
        let unsupported =
            orbs.find_unsupported(|s| world.get(s.0, s.1, s.2) != mc_world::AIR_BLOCK_ID);
        for (id, s) in unsupported {
            let new_rest = world.drop_rest_y(s.0, s.2, s.1) as f64;
            orbs.resume_fall(id, new_rest);
        }
        orbs.tick();
        drop(orbs);
        // P53 A1：7.25 格吸引 + 邻近合并（总经验守恒）只在本唯一 ticker 内做；
        // 连接侧只按快照差集发 0x23/0x4E，绝不推进时间/IPO。
        if self.xp_merge_enabled.load(Ordering::Relaxed) {
            self.tick_xp_attract_merge();
        }
        // P53 A2：疲劳度只在本 ticker 内推进（疾跑/跳跃/游泳标记由连接侧写入）。
        if self.hunger_detail_enabled.load(Ordering::Relaxed) {
            self.tick_activity_exhaustion();
        }
        // P40 生存：饥饿衰减/饿死伤害在本唯一 ticker 内推进，连接侧绝不 tick
        //（P18.1 R1 不重犯）。P62：尸体只等客户端重生按钮，不自动复活。
        self.tick_survival();
        // P68 炉子/营火烧制：同一唯一 ticker 内推进，连接侧绝不碰。
        self.tick_furnaces();
        // P69 酿造：同一唯一 ticker 内推进，连接侧绝不碰。
        self.tick_brewing();
    }

    /// P68：推进全部炉子会话（燃料消耗 + 进度 + 产物 + 0x12/0x13 差量同步）。
    /// 锁顺序恒为 furnace → inventory → hub 克隆，连接侧同序，绝不反序。
    pub(crate) fn tick_furnaces(&self) {
        use mc_world::furnace as F;
        // --- pass 1：只持 furnace 锁推进，记下槽位/数据变化的连接 ---
        // 槽位变化 -> 下发 0x12 全量；纯数据变化（进度/火候）-> 只下发 0x13，
        // 避免全量包与 click 回包错位（bot 按序读包，旧全量会盖住新状态）。
        let dirty: Vec<(u64, FurnaceSession, bool)> = {
            let mut map = self.furnace.lock().unwrap_or_else(|p| p.into_inner());
            let mut out = Vec::new();
            for (conn, s) in map.iter_mut() {
                let recipe = s.input.and_then(|(id, _)| F::recipe_for(s.kind, id));
                let want_total = recipe.map(|r| F::effective_time(s.kind, r.time)).unwrap_or(F::effective_time(s.kind, 200));
                if s.total != want_total {
                    s.total = want_total;
                    s.progress = 0;
                }
                let accepts = match (recipe, s.result) {
                    (Some(r), None) => Some(r),
                    (Some(r), Some((rid, rc))) if rid == r.output && rc + r.count <= 64 => Some(r),
                    _ => None,
                };
                if s.lit_left > 0 {
                    s.lit_left -= 1;
                }
                let lit = s.lit_left > 0;
                let mut slots_dirty = false;
                if !lit && accepts.is_some() {
                    // 点火：耗 1 燃料（lava_bucket 回空桶进燃料格；堆叠异常时空桶丢失见 HANDOFF §5.57）。
                    if let Some((fid, fc)) = s.fuel {
                        if let Some(burn) = F::fuel_ticks(fid) {
                            let bucket = mc_registry::item_id("minecraft:bucket").unwrap_or(0) as i32;
                            let lava = mc_registry::item_id("minecraft:lava_bucket").unwrap_or(0) as i32;
                            if fid == lava && fc == 1 {
                                s.fuel = Some((bucket, 1));
                            } else {
                                s.fuel = if fc > 1 { Some((fid, fc - 1)) } else { None };
                            }
                            s.lit_left = burn;
                            s.lit_total = burn;
                            slots_dirty = true;
                        }
                    }
                }
                if s.lit_left > 0 && accepts.is_some() {
                    let r = accepts.unwrap();
                    let speed = if matches!(s.kind, F::FurnaceKind::Furnace) { 1 } else { F::SPEED_FAST };
                    s.progress += speed;
                    if s.progress >= s.total {
                        // 出炉：输入-1，结果叠加，经验入账待领。
                        if let Some((iid, ic)) = s.input {
                            s.input = if ic > 1 { Some((iid, ic - 1)) } else { None };
                        }
                        s.result = match s.result {
                            None => Some((r.output, r.count)),
                            Some((rid, rc)) => Some((rid, rc + r.count)),
                        };
                        s.xp_due += r.xp;
                        s.progress = 0;
                        slots_dirty = true;
                    }
                } else if accepts.is_none() && s.progress > 0 {
                    // 断料/满格：按 jar 口径回冷（每次 -2，不直接清零）。
                    s.progress = (s.progress - 2).max(0);
                }
                let now = [s.lit_left, s.lit_total, s.progress, s.total];
                if slots_dirty || now != s.last_data {
                    out.push((*conn, s.clone(), slots_dirty));
                }
                s.last_data = now;
            }
            out
        };
        // --- 营火：全服唯一共享格（按 pos 键，多人同看同取；无 GUI，无需同步）。
        // 烤好一批的位置记下来，放锁后直写 redb（P38 锁纪律：IO 不占会话锁）。
        let camp_done: Vec<(i32, i32, i32)> = {
            let mut map = self.campfire.lock().unwrap_or_else(|p| p.into_inner());
            let mut done = Vec::new();
            for (pos, s) in map.iter_mut() {
                for slot in s.slots.iter_mut() {
                    if let Some((id, count, prog)) = *slot {
                        if prog < 0 {
                            continue; // 已烤好等取
                        }
                        if F::campfire_recipe_for(id).is_none() {
                            *slot = None; // 非法输入清掉（防旧存档口径漂移）
                            continue;
                        }
                        let np = prog + 1;
                        if np >= 600 {
                            // 烤好：同格变成品（progress=-1 标记）。
                            if let Some(r) = F::campfire_recipe_for(id) {
                                *slot = Some((r.output, count * r.count, -1));
                                done.push(*pos);
                            }
                        } else {
                            *slot = Some((id, count, np));
                        }
                    }
                }
            }
            done
        };
        self.persist_campfire_list(&camp_done);
        if dirty.is_empty() {
            return;
        }
        let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let Some(hub) = hub else { return };
        for (conn, sess, slots_dirty) in dirty {
            let (window, _) = F::window_menu(sess.kind);
            if slots_dirty {
                let body = crate::login_route::furnace::build_furnace_content_body(self, conn);
                if let Some(body) = body {
                    hub.unicast(conn, mc_protocol::packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID, body);
                }
            }
            for (i, v) in [sess.lit_left, sess.lit_total, sess.progress, sess.total].iter().enumerate() {
                let vv = (*v).clamp(0, i16::MAX as i32) as i16;
                let mut db = Vec::new();
                mc_protocol::packets::SetContainerData { window_id: window, property: i as i16, value: vv }
                    .encode_body(&mut db);
                hub.unicast(conn, mc_protocol::packets::PLAY_SET_CONTAINER_DATA_S2C_ID, db);
            }
        }
    }

    /// P69：推进全部酿造会话（燃料 + 进度 + 瓶内转化 + 0x12/0x13 差量同步）。
    /// 锁顺序恒为 brew → inventory → hub 克隆，连接侧同序，绝不反序。
    /// 口径（jar `BrewingStandBlockEntity.serverTick` 真值）：
    /// 400 ticks/轮；1 烈焰粉 = 20 次酿造（每次耗 1 用量 + 1 试剂）；
    /// 瓶子原位转化（数量保留）；中途断料/断燃料则进度清零重来。
    pub(crate) fn tick_brewing(&self) {
        use mc_world::brewing as B;
        let blaze = mc_registry::item_id("minecraft:blaze_powder").unwrap_or(0) as i32;
        // --- pass 1：只持 brew 锁推进，记下槽位/数据变化的连接 ---
        // 槽位变化 -> 下发 0x12 全量；纯数据变化（进度/燃料）-> 只下发 0x13，
        // 避免全量包与 click 回包错位（bot 按序读包，旧全量会盖住新状态）。
        let dirty: Vec<(u64, BrewSession, bool)> = {
            let mut map = self.brew.lock().unwrap_or_else(|p| p.into_inner());
            let mut out = Vec::new();
            for (conn, s) in map.iter_mut() {
                let mut slots_dirty = false;
                // 燃料：用量耗尽且燃料格有烈焰粉 -> 耗 1 粉，补 20 用量。
                if s.fuel_uses <= 0 {
                    if let Some((fid, fc)) = s.fuel {
                        if fid == blaze {
                            s.fuel = if fc > 1 { Some((fid, fc - 1)) } else { None };
                            s.fuel_uses = B::FUEL_USES_PER_POWDER;
                            s.fuel_total = B::FUEL_USES_PER_POWDER;
                            slots_dirty = true;
                        }
                    }
                }
                // 可酿造：试剂在 + 燃料有余 + 至少一瓶命中配方。
                let mut hits: [Option<(i32, usize)>; 3] = [None, None, None];
                if let Some((rid, _)) = s.reagent {
                    if s.fuel_uses > 0 {
                        for (i, b) in s.bottles.iter().enumerate() {
                            if let Some((bid, _, pot)) = b {
                                if let Some((ob, op)) = B::brew_result(*bid, *pot, rid) {
                                    hits[i] = Some((ob, op));
                                }
                            }
                        }
                    }
                }
                if hits.iter().any(|h| h.is_some()) {
                    if s.remaining <= 0 {
                        s.remaining = B::BREW_TICKS;
                        s.total = B::BREW_TICKS;
                    }
                    s.remaining -= 1;
                    if s.remaining <= 0 {
                        // 开锅：每瓶原位转化（数量保留），试剂-1，燃料用量-1。
                        for (i, h) in hits.into_iter().enumerate() {
                            if let Some((ob, op)) = h {
                                if let Some((_, c, _)) = s.bottles[i] {
                                    s.bottles[i] = Some((ob, c, op));
                                }
                            }
                        }
                        if let Some((_, rc)) = s.reagent {
                            s.reagent = if rc > 1 {
                                s.reagent.map(|(id, _)| (id, rc - 1))
                            } else {
                                None
                            };
                        }
                        s.fuel_uses -= 1;
                        s.remaining = 0;
                        slots_dirty = true;
                    }
                } else if s.remaining > 0 {
                    // 断料/断燃料/无命中：进度清零（MVP 口径，见 HANDOFF §5.58）。
                    s.remaining = 0;
                }
                let now = [s.remaining, s.fuel_uses, s.total, s.fuel_total];
                if slots_dirty || now != s.last_data {
                    out.push((*conn, s.clone(), slots_dirty));
                }
                s.last_data = now;
            }
            out
        };
        if dirty.is_empty() {
            return;
        }
        let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let Some(hub) = hub else { return };
        for (conn, sess, slots_dirty) in dirty {
            if slots_dirty {
                let body = crate::login_route::brewing::build_brewing_content_body(self, conn);
                if let Some(body) = body {
                    hub.unicast(conn, mc_protocol::packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID, body);
                }
            }
            for (i, v) in [sess.remaining, sess.fuel_uses, sess.total, sess.fuel_total].iter().enumerate() {
                let vv = (*v).clamp(0, i16::MAX as i32) as i16;
                let mut db = Vec::new();
                mc_protocol::packets::SetContainerData { window_id: mc_world::brewing::WINDOW_ID, property: i as i16, value: vv }
                    .encode_body(&mut db);
                hub.unicast(conn, mc_protocol::packets::PLAY_SET_CONTAINER_DATA_S2C_ID, db);
            }
        }
    }

    /// P22：按 `(now - planted) / interval` 算应处 age，到阶段即
    /// `world.set` + 缓存失效 + hub 广播 BlockUpdate（`u64::MAX` 占位 except，
    /// 全体视距内连接都收，含种植者本人）；方块已不是预期旧阶段（被挖/被改）
    /// 则静默摘除，不广播。
    /// P27：interval 按脚下土壤动态取——仍是耕地才减半（`stage_ticks / 2`），
    /// 否则普通速度（耕地被挖/被换后自动回落，无需 retime；只前进不回退）。
    fn tick_crops(&self, world: &MutableWorld) {
        let now = self.tick_count.load(Ordering::Relaxed);
        let global = self.stage_ticks.load(Ordering::Relaxed).max(1);
        let due: Vec<(
            (i32, i32, i32),
            u8,
            u64,
            u8,
            &'static mc_world::crops::CropSpec,
        )> = {
            let crops = self.crops.lock().unwrap_or_else(|p| p.into_inner());
            crops
                .iter()
                .map(|(pos, e)| {
                    let soil = world.get(pos.0, pos.1 - 1, pos.2);
                    // 生产用各自表的每阶段 tick（当前四种均为 1200，与小麦一致）；
                    // set_stage_ticks 一旦调小则对全体作物生效（测试钩子，旧语义不变）。
                    let base = if global == mc_world::WHEAT_TICKS_PER_STAGE {
                        e.crop.ticks_per_stage
                    } else {
                        global
                    }
                    .max(1);
                    let interval = if soil == mc_world::FARMLAND_BLOCK_ID {
                        (base / 2).max(1)
                    } else {
                        base
                    };
                    let want = ((now.saturating_sub(e.planted_tick)) / interval)
                        .min(e.crop.max_age as u64) as u8;
                    (*pos, e.stage, e.planted_tick, want, e.crop)
                })
                .filter(|(_, old, _, want, _)| want != old)
                .collect()
        };
        if due.is_empty() {
            return;
        }
        let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let cache = self.cache.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let mut updates: HashMap<(TimerKind, (i32, i32, i32)), TimerRecord> = HashMap::new();
        let mut stale = Vec::new();
        for ((x, y, z), old_stage, planted, want, crop) in due {
            let expected_old = mc_world::crop_stage_id(crop, old_stage);
            if world.get(x, y, z) != expected_old {
                // 已被挖掉或改掉：摘除跟踪，不广播（挖掘路径的 BlockUpdate 已发出）。
                self.crops.lock().unwrap_or_else(|p| p.into_inner()).remove(&(x, y, z));
                stale.push((TimerKind::Crop, (x, y, z)));
                continue;
            }
            if want <= old_stage {
                continue;
            }
            let new_id = mc_world::crop_stage_id(crop, want);
            world.set(x, y, z, new_id);
            if let Some(cache) = &cache {
                cache.invalidate(mc_world::chunk_of_block(x, z));
            }
            if let Some(hub) = &hub {
                let mut body = Vec::new();
                mc_protocol::packets::BlockUpdate { x, y, z, block_id: new_id as i32 }
                    .encode_body(&mut body);
                hub.broadcast(
                    u64::MAX,
                    mc_world::chunk_of_block(x, z),
                    mc_protocol::packets::PLAY_BLOCK_UPDATE_S2C_ID,
                    &body,
                );
            }
            if let Some(e) = self.crops.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&(x, y, z))
            {
                e.stage = want;
            }
            // P39：stage 更新而 planted 不变（口径与内存一致）；同 tick 多条按 pos 去重。
            updates.insert(
                (TimerKind::Crop, (x, y, z)),
                TimerRecord {
                    kind: TimerKind::Crop,
                    pos: (x, y, z),
                    planted_tick: planted,
                    stage: want,
                    spec: timer_spec::p33(crop),
                },
            );
        }
        // 锁已全部释放才做 redb IO（P38 锁纪律）；每 tick 至多一个事务。
        self.clear_timers(&stale);
        self.persist_timers(&updates.into_values().collect::<Vec<_>>());
    }

    /// P22：种下登记（UseItemOn 种植路径调用，落子成功后）。
    /// 旧签名按小麦登记（旧调用方/单测行为不变）；P33 新作物走 [`Self::plant_crop_spec`]。
    pub fn plant_crop(&self, x: i32, y: i32, z: i32) {
        self.plant_crop_spec(&mc_world::crops::WHEAT, x, y, z);
    }

    /// P33：按作物规格登记（种植路由已从种子映射到 `crop`，不再假定小麦）。
    pub fn plant_crop_spec(
        &self,
        crop: &'static mc_world::crops::CropSpec,
        x: i32,
        y: i32,
        z: i32,
    ) {
        let now = self.tick_count.load(Ordering::Relaxed);
        {
            self.crops.lock().unwrap_or_else(|p| p.into_inner()).insert(
                (x, y, z),
                CropEntry { planted_tick: now, stage: 0, crop },
            );
        }
        // P39：种下即写一条 timer，并把当前全局 tick 存为断点基线。
        self.persist_timers(&[TimerRecord {
            kind: TimerKind::Crop,
            pos: (x, y, z),
            planted_tick: now,
            stage: 0,
            spec: timer_spec::p33(crop),
        }]);
    }

    /// P27：某作物的当前跟踪阶段（骨粉同步/e2e 断言用；未跟踪返回 None）。
    pub fn crop_stage(&self, x: i32, y: i32, z: i32) -> Option<u8> {
        self.crops.lock().unwrap_or_else(|p| p.into_inner()).get(&(x, y, z)).map(|e| e.stage)
    }

    /// P27：骨粉推进后同步跟踪（方块已由 `decide_bonemeal` 落子）：
    /// 已跟踪 → stage 更新为催熟后值（ticker 后续从此继续，不跳变）；
    /// 未跟踪（重启后未认领等边缘）→ 按现状补登记，避免此后生长停滞。
    /// 旧签名按小麦同步（旧调用方/单测行为不变）；P33 走 [`Self::apply_bonemeal_crop_spec`]。
    pub fn apply_bonemeal_crop(&self, x: i32, y: i32, z: i32, new_stage: u8) {
        self.apply_bonemeal_crop_spec(&mc_world::crops::WHEAT, x, y, z, new_stage);
    }

    /// P33：按作物规格同步骨粉催熟后的阶段。
    pub fn apply_bonemeal_crop_spec(
        &self,
        crop: &'static mc_world::crops::CropSpec,
        x: i32,
        y: i32,
        z: i32,
        new_stage: u8,
    ) {
        let now = self.tick_count.load(Ordering::Relaxed);
        let rec = {
            let mut crops = self.crops.lock().unwrap_or_else(|p| p.into_inner());
            match crops.get_mut(&(x, y, z)) {
                Some(e) => {
                    e.stage = new_stage;
                    TimerRecord {
                        kind: TimerKind::Crop,
                        pos: (x, y, z),
                        planted_tick: e.planted_tick,
                        stage: new_stage,
                        spec: timer_spec::p33(crop),
                    }
                }
                None => {
                    crops.insert(
                        (x, y, z),
                        CropEntry { planted_tick: now, stage: new_stage, crop },
                    );
                    TimerRecord {
                        kind: TimerKind::Crop,
                        pos: (x, y, z),
                        planted_tick: now,
                        stage: new_stage,
                        spec: timer_spec::p33(crop),
                    }
                }
            }
        };
        // P39：骨粉推进后同步 stage（planted 不变），避免重启回到催熟前阶段。
        self.persist_timers(&[rec]);
    }

    /// P22：挖掉/移除时摘除跟踪（挖掘路径调用；ticker 内的懒摘除是兜底）。
    pub fn uproot_crop(&self, x: i32, y: i32, z: i32) {
        let removed = self.crops.lock().unwrap_or_else(|p| p.into_inner()).remove(&(x, y, z));
        if removed.is_some() {
            self.clear_timer(TimerKind::Crop, (x, y, z));
        }
    }

    /// P22：跟踪中的作物数（e2e/诊断用）。
    pub fn crop_count(&self) -> usize {
        self.crops.lock().unwrap_or_else(|p| p.into_inner()).len()
    }

    /// P22/P33 测试钩子：覆盖每阶段 tick 数（生产值 `WHEAT_TICKS_PER_STAGE` = 1200，
    /// 即 60s；e2e/单测用小值加速，验证真实 ticker 路径而非伪造时钟）。
    /// 一旦调离生产值，对**所有**作物统一生效（四种作物生产值相同）。
    pub fn set_stage_ticks(&self, n: u64) {
        self.stage_ticks.store(n.max(1), Ordering::Relaxed);
    }

    /// P22：注入生长广播 hub（`serve` 在配置齐备时调用一次；测试可直接调）。
    pub fn set_hub(&self, hub: Arc<BroadcastHub>) {
        *self.hub.lock().unwrap_or_else(|p| p.into_inner()) = Some(hub);
    }

    /// P22：注入生长缓存失效用 cache（同上）。
    pub fn set_cache(&self, cache: Arc<ChunkCache>) {
        *self.cache.lock().unwrap_or_else(|p| p.into_inner()) = Some(cache);
    }

    /// P54 A6：注入全局时间/天气状态（与 admin 共用同一 Arc）。
    pub fn set_world_time(&self, time: Arc<mc_world::world_time::WorldTimeState>) {
        *self.world_time.lock().unwrap_or_else(|p| p.into_inner()) = Some(time);
    }

    /// P54 A6：后台读取同一个状态（缺省新建一份，便于单测/legacy 入口）。
    pub fn world_time(&self) -> Arc<mc_world::world_time::WorldTimeState> {
        self.world_time.lock().unwrap_or_else(|p| p.into_inner())
            .clone().unwrap_or_else(|| Arc::new(mc_world::world_time::WorldTimeState::default()))
    }

    /// P54 A8：工作台会话落盘开关（默认开）。
    pub fn set_craft_session_persist(&self, enabled: bool) {
        self.craft_persist_enabled.store(enabled, Ordering::Relaxed);
    }

    /// P54 A8：读取会话落盘状态（`DropState` 共享给 admin）。
    pub fn craft_session_persist(&self) -> bool {
        self.craft_persist_enabled.load(Ordering::Relaxed)
    }

    /// P22 测试钩子：把某作物的种下 tick 改写为指定值（模拟流逝），返回是否命中。
    /// 生产代码不用；`set_stage_ticks` 调小间隔后一般不需要它。
    /// 注意：`planted_tick` 是绝对 tick（`tick_count` 坐标系），回拨过大—
    /// 即早于 `tick_count` 减去 `stage_ticks*7`—会直接跳到成熟，这是预期语义。
    pub fn retime_crop(&self, x: i32, y: i32, z: i32, planted_tick: u64) -> bool {
        let rec = {
            let mut crops = self.crops.lock().unwrap_or_else(|p| p.into_inner());
            match crops.get_mut(&(x, y, z)) {
                Some(e) => {
                    e.planted_tick = planted_tick;
                    Some(TimerRecord {
                        kind: TimerKind::Crop,
                        pos: (x, y, z),
                        planted_tick,
                        stage: e.stage,
                        spec: timer_spec::p33(e.crop),
                    })
                }
                None => None,
            }
        };
        if let Some(rec) = rec {
            self.persist_timers(&[rec]);
            true
        } else {
            false
        }
    }

    // -----------------------------------------------------------------------
    // P37：新植物跟踪与生长（与旧 crops/saplings 分表，旧行为不受影响）
    // -----------------------------------------------------------------------

    /// 新植物种下登记。`facing` 只对可可有意义（0..3）。
    pub fn plant_kind(
        &self,
        kind: mc_world::crops::PlantKind,
        x: i32,
        y: i32,
        z: i32,
        facing: u8,
    ) {
        let now = self.tick_count.load(Ordering::Relaxed);
        {
            self.plants.lock().unwrap_or_else(|p| p.into_inner()).insert(
                (x, y, z),
                PlantEntry { kind, planted_tick: now, stage: 0, facing, fruit_done: false },
            );
        }
        // P39：P37 五种模型统一登记，age/tree/vertical/side 各有自己的 spec 编号。
        self.persist_timers(&[Self::plant_timer(kind, (x, y, z), now, 0, false)]);
    }

    /// 新植物挖掉/连带摘除（ticker 内的懒摘除是兜底）。
    pub fn uproot_plant(&self, x: i32, y: i32, z: i32) {
        let removed = self.plants.lock().unwrap_or_else(|p| p.into_inner()).remove(&(x, y, z));
        if let Some(e) = removed {
            self.clear_timer(Self::plant_timer_kind(e.kind), (x, y, z));
        }
    }

    /// 跟踪中的新植物数（e2e/诊断用）。
    pub fn plant_count(&self) -> usize {
        self.plants.lock().unwrap_or_else(|p| p.into_inner()).len()
    }

    /// 新植物当前阶段（age/高度；树恒 0）。
    pub fn plant_stage(&self, x: i32, y: i32, z: i32) -> Option<u8> {
        self.plants.lock().unwrap_or_else(|p| p.into_inner()).get(&(x, y, z)).map(|e| e.stage)
    }

    /// P37 测试钩子：整体调整新植物每阶段 tick（生产值同小麦 1200）。
    pub fn set_plant_ticks(&self, n: u64) {
        self.plant_ticks.store(n.max(1), Ordering::Relaxed);
    }

    /// 骨粉推进后同步新植物跟踪（方块已由 `decide_bonemeal` 落子）。
    pub fn apply_bonemeal_plant(&self, world: &MutableWorld, x: i32, y: i32, z: i32, new_id: u16) {
        use mc_world::crops::{vertical_spec_of, PlantKind};
        let stage = match mc_world::plant_at(new_id) {
            Some((PlantKind::Age(_), age)) => age,
            Some((PlantKind::Side(_), age)) => age,
            Some((PlantKind::Vertical(spec), _)) => {
                // 竖向：从基部往上数已长段数（点击哪一段都不影响计数）。
                let mut base_y = y;
                while vertical_spec_of(world.get(x, base_y - 1, z)).map(|s| s.name) == Some(spec.name) {
                    base_y -= 1;
                }
                let mut h = 0u8;
                while vertical_spec_of(world.get(x, base_y + h as i32, z)).map(|s| s.name) == Some(spec.name) {
                    h += 1;
                }
                h.saturating_sub(1)
            }
            _ => 0,
        };
        let now = self.tick_count.load(Ordering::Relaxed);
        let rec = {
            let mut plants = self.plants.lock().unwrap_or_else(|p| p.into_inner());
            match plants.get_mut(&(x, y, z)) {
                Some(e) => {
                    e.stage = e.stage.max(stage);
                    Some(Self::plant_timer(e.kind, (x, y, z), e.planted_tick, e.stage, e.fruit_done))
                }
                None => {
                    let kind = mc_world::plant_at(new_id).map(|(k, _)| k).unwrap_or(
                        mc_world::crops::PlantKind::Age(&mc_world::crops::NETHER_WART),
                    );
                    plants.insert(
                        (x, y, z),
                        PlantEntry {
                            kind,
                            planted_tick: now,
                            stage,
                            facing: 0,
                            fruit_done: false,
                        },
                    );
                    Some(Self::plant_timer(kind, (x, y, z), now, stage, false))
                }
            }
        };
        // P39：骨粉后 planted 不变、stage 与内存同步，重启不回退到催熟前。
        if let Some(rec) = rec {
            self.persist_timers(&[rec]);
        }
    }

    /// P37：按物种规格立即长树（骨粉/ticker 共用），土壤与占位口径同 P26。
    pub fn grow_tree_kind_now(
        &self,
        world: &MutableWorld,
        x: i32,
        y: i32,
        z: i32,
        spec: &'static mc_world::crops::TreeSpec,
    ) -> bool {
        if world.get(x, y, z) != spec.sapling_id {
            self.uproot_plant(x, y, z);
            return false;
        }
        if !mc_world::is_crop_soil(world.get(x, y - 1, z)) {
            self.uproot_plant(x, y, z);
            return false;
        }
        let mut placed = Vec::new();
        for (pos, id) in mc_world::crops::sapling_tree_blocks(spec, x, y, z) {
            if pos == (x, y, z) || world.get(pos.0, pos.1, pos.2) == mc_world::AIR_BLOCK_ID {
                world.set(pos.0, pos.1, pos.2, id);
                placed.push((pos, id));
            }
        }
        let mut chunks = std::collections::HashSet::new();
        for ((bx, _, bz), _) in &placed {
            chunks.insert(mc_world::chunk_of_block(*bx, *bz));
        }
        let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let cache = self.cache.lock().unwrap_or_else(|p| p.into_inner()).clone();
        if let Some(cache) = &cache {
            for c in chunks {
                cache.invalidate(c);
            }
        }
        if let Some(hub) = &hub {
            for ((bx, by, bz), id) in &placed {
                self.emit_block_update(&hub, *bx, *by, *bz, *id);
            }
        }
        self.uproot_plant(x, y, z);
        true
    }

    fn emit_block_update(&self, hub: &std::sync::Arc<BroadcastHub>, x: i32, y: i32, z: i32, id: u16) {
        let mut body = Vec::new();
        mc_protocol::packets::BlockUpdate { x, y, z, block_id: id as i32 }.encode_body(&mut body);
        hub.broadcast(
            u64::MAX,
            mc_world::chunk_of_block(x, z),
            mc_protocol::packets::PLAY_BLOCK_UPDATE_S2C_ID,
            &body,
        );
    }

    /// 新植物单格成长的缓存失效 + hub 广播。
    fn commit_plant_block(&self, x: i32, y: i32, z: i32, id: u16) {
        if let Some(cache) = self.cache.lock().unwrap_or_else(|p| p.into_inner()).clone() {
            cache.invalidate(mc_world::chunk_of_block(x, z));
        }
        if let Some(hub) = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone() {
            self.emit_block_update(&hub, x, y, z, id);
        }
    }

    /// P37 生长间隔：生产用各自规格；测试钩子一旦调离生产值则全体统一生效。
    /// 耕地加速只对原本适用的 age 作物开启（瓜梗/南瓜梗/火把花/猪笼草）。
    fn plant_interval(&self, spec_ticks: u64, farmland_boost: bool, soil: u16) -> u64 {
        let global = self.plant_ticks.load(Ordering::Relaxed);
        let base = if global == mc_world::WHEAT_TICKS_PER_STAGE { spec_ticks } else { global }.max(1);
        if farmland_boost && soil == mc_world::FARMLAND_BLOCK_ID {
            (base / 2).max(1)
        } else {
            base
        }
    }

    /// 全服唯一 50ms ticker 内推进全部新植物；连接侧绝不调用。
    fn tick_plants(&self, world: &MutableWorld) {
        use mc_world::crops::{
            age_for_elapsed, age_stage_id, cocoa_state, fruit_neighbors, pitcher_states,
            vertical_spec_of, PlantKind,
        };
        let now = self.tick_count.load(Ordering::Relaxed);
        let entries: Vec<((i32, i32, i32), PlantEntry)> = self
            .plants
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|(pos, e)| (*pos, *e))
            .collect();
        // P39：同一 tick 的多次推进按 pos 去重，循环结束后一次性写 redb。
        let mut updates: HashMap<(TimerKind, (i32, i32, i32)), TimerRecord> = HashMap::new();
        for ((x, y, z), e) in entries {
            match e.kind {
                PlantKind::Age(spec) => {
                    let old_id = if spec.name == "pitcher_crop" {
                        pitcher_states(e.stage).0
                    } else {
                        age_stage_id(spec, e.stage)
                    };
                    if world.get(x, y, z) != old_id {
                        self.uproot_plant(x, y, z);
                        continue;
                    }
                    let interval = self.plant_interval(
                        spec.ticks_per_stage,
                        spec.farmland_boost,
                        world.get(x, y - 1, z),
                    );
                    let want = age_for_elapsed(now - e.planted_tick, interval, spec.max_age);
                    if want > e.stage {
                        let new_id = age_stage_id(spec, want);
                        world.set(x, y, z, new_id);
                        self.commit_plant_block(x, y, z, new_id);
                        if spec.name == "pitcher_crop" {
                            let (_, upper) = pitcher_states(want);
                            if world.get(x, y + 1, z) == mc_world::AIR_BLOCK_ID {
                                world.set(x, y + 1, z, upper);
                                self.commit_plant_block(x, y + 1, z, upper);
                            }
                        }
                        let mut grown = e;
                        grown.stage = want;
                        if let Some(slot) = self.plants.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&(x, y, z)) {
                            *slot = grown;
                        }
                        updates.insert(
                            (TimerKind::Crop, (x, y, z)),
                            Self::plant_timer(PlantKind::Age(spec), (x, y, z), e.planted_tick, want, e.fruit_done),
                        );
                    }
                    // 瓜果：成熟后在邻格落整块瓜（每株仅一次）。
                    if !e.fruit_done && want >= spec.max_age {
                        if let Some(fruit) = spec.fruit {
                            if let Some((fx, fy, fz)) = fruit_neighbors(x, y, z)
                                .into_iter()
                                .find(|p| mc_world::is_replaceable(world.get(p.0, p.1, p.2)))
                            {
                                world.set(fx, fy, fz, fruit.block_id);
                                self.commit_plant_block(fx, fy, fz, fruit.block_id);
                                if let Some(slot) =
                                    self.plants.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&(x, y, z))
                                {
                                    slot.fruit_done = true;
                                }
                                updates.insert(
                                    (TimerKind::Crop, (x, y, z)),
                                    Self::plant_timer(PlantKind::Age(spec), (x, y, z), e.planted_tick, want, true),
                                );
                            }
                        }
                    }
                }
                PlantKind::Tree(spec) => {
                    let interval = self.plant_interval(spec.grow_ticks, false, world.get(x, y - 1, z));
                    if now.saturating_sub(e.planted_tick) >= interval {
                        self.grow_tree_kind_now(world, x, y, z, spec);
                    } else if world.get(x, y, z) != spec.sapling_id {
                        self.uproot_plant(x, y, z);
                    }
                }
                PlantKind::Vertical(spec) => {
                    if vertical_spec_of(world.get(x, y, z)).map(|s| s.name) != Some(spec.name) {
                        self.uproot_plant(x, y, z);
                        continue;
                    }
                    if e.stage >= spec.max_height - 1 {
                        continue;
                    }
                    let interval = self.plant_interval(spec.ticks_per_stage, false, world.get(x, y - 1, z));
                    if now.saturating_sub(e.planted_tick) < interval {
                        continue;
                    }
                    // stage=0 表示只有基部，新一段落在 y+1；stage=1 落在 y+2。
                    let (nx, ny, nz) = (x, y + e.stage as i32 + 1, z);
                    if world.get(nx, ny, nz) != mc_world::AIR_BLOCK_ID {
                        continue;
                    }
                    let new_id = (spec.state_fn)(e.stage);
                    world.set(nx, ny, nz, new_id);
                    self.commit_plant_block(nx, ny, nz, new_id);
                    if let Some(slot) = self.plants.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&(x, y, z)) {
                        slot.stage += 1;
                        slot.planted_tick = now;
                    }
                    // P39：竖著作物每长一段把 planted 重置为 now（与内存同口径）。
                    updates.insert(
                        (TimerKind::Crop, (x, y, z)),
                        Self::plant_timer(PlantKind::Vertical(spec), (x, y, z), now, e.stage + 1, false),
                    );
                }
                PlantKind::Side(spec) => {
                    if world.get(x, y, z) != cocoa_state(e.stage, e.facing) {
                        self.uproot_plant(x, y, z);
                        continue;
                    }
                    let (sx, sy, sz) = mc_world::crops::cocoa_support_pos(x, y, z, e.facing);
                    if world.get(sx, sy, sz) != spec.support_id {
                        self.uproot_plant(x, y, z);
                        continue;
                    }
                    let interval = self.plant_interval(spec.ticks_per_stage, false, world.get(sx, sy, sz));
                    let want = age_for_elapsed(now - e.planted_tick, interval, spec.max_age);
                    if want > e.stage {
                        let new_id = cocoa_state(want, e.facing);
                        world.set(x, y, z, new_id);
                        self.commit_plant_block(x, y, z, new_id);
                        if let Some(slot) = self.plants.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&(x, y, z)) {
                            slot.stage = want;
                        }
                        updates.insert(
                            (TimerKind::Crop, (x, y, z)),
                            Self::plant_timer(PlantKind::Side(spec), (x, y, z), e.planted_tick, want, false),
                        );
                    }
                }
            }
        }
        // P39：锁已释放，才把本 tick 的阶段推进合成一个事务写盘。
        self.persist_timers(&updates.into_values().collect::<Vec<_>>());
    }

    /// P26：种下树苗登记（UseItemOn 种植路径调用，落子成功后）。
    pub fn plant_sapling(&self, x: i32, y: i32, z: i32) {
        let now = self.tick_count.load(Ordering::Relaxed);
        {
            self.saplings
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert((x, y, z), now);
        }
        // P39：橡树苗 spec=0（P37 其它树种走 plants 表，spec 带 TREE tag）。
        self.persist_timers(&[TimerRecord {
            kind: TimerKind::Sapling,
            pos: (x, y, z),
            planted_tick: now,
            stage: 0,
            spec: 0,
        }]);
    }

    /// P26：树苗被挖/所在土被挖时摘除跟踪（挖掘路径调用；ticker 懒摘除是兜底）。
    pub fn uproot_sapling(&self, x: i32, y: i32, z: i32) {
        let removed = self.saplings.lock().unwrap_or_else(|p| p.into_inner()).remove(&(x, y, z));
        if removed.is_some() {
            self.clear_timer(TimerKind::Sapling, (x, y, z));
        }
    }

    /// P26：跟踪中的树苗数（e2e/诊断用）。
    pub fn sapling_count(&self) -> usize {
        self.saplings.lock().unwrap_or_else(|p| p.into_inner()).len()
    }

    /// P26 测试钩子：覆盖树苗生长 tick 数（生产 `SAPLING_GROW_TICKS` = 7200 ≈ 6min）。
    pub fn set_sapling_ticks(&self, n: u64) {
        self.sapling_ticks.store(n.max(1), Ordering::Relaxed);
    }

    /// P27：立即长树（骨粉催熟用；ticker 到期长树复用同一函数）：
    /// - 树苗格已不是树苗（被挖/被改）→ 摘除跟踪，返回 false；
    /// - 土壤（y-1）不是草/泥土/耕地 → 摘除跟踪，返回 false；
    /// - 否则按 `mc_world::sapling_oak_blocks` 落子（树苗格恒变原木，其余只在空气时放，
    ///   被占跳过不覆盖玩家建筑），受影响 chunk 失效，多格变更逐格 hub 广播，
    ///   摘除跟踪，返回 true。
    pub fn grow_sapling_now(&self, world: &MutableWorld, x: i32, y: i32, z: i32) -> bool {
        if world.get(x, y, z) != mc_world::OAK_SAPLING_BLOCK_ID {
            self.uproot_sapling(x, y, z);
            return false;
        }
        let soil = world.get(x, y - 1, z);
        if !mc_world::is_crop_soil(soil) {
            self.uproot_sapling(x, y, z);
            return false;
        }
        let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let cache = self.cache.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let mut placed: Vec<((i32, i32, i32), u16)> = Vec::new();
        for (pos, id) in mc_world::sapling_oak_blocks(x, y, z) {
            if pos == (x, y, z) {
                world.set(pos.0, pos.1, pos.2, id);
                placed.push((pos, id));
            } else if world.get(pos.0, pos.1, pos.2) == mc_world::AIR_BLOCK_ID {
                world.set(pos.0, pos.1, pos.2, id);
                placed.push((pos, id));
            }
        }
        if let Some(cache) = &cache {
            use std::collections::HashSet;
            let mut chunks: HashSet<mc_core::ChunkPos> = HashSet::new();
            for ((bx, _, bz), _) in &placed {
                chunks.insert(mc_world::chunk_of_block(*bx, *bz));
            }
            for c in chunks {
                cache.invalidate(c);
            }
        }
        if let Some(hub) = &hub {
            for ((bx, by, bz), id) in &placed {
                let mut body = Vec::new();
                mc_protocol::packets::BlockUpdate { x: *bx, y: *by, z: *bz, block_id: *id as i32 }
                    .encode_body(&mut body);
                hub.broadcast(
                    u64::MAX,
                    mc_world::chunk_of_block(*bx, *bz),
                    mc_protocol::packets::PLAY_BLOCK_UPDATE_S2C_ID,
                    &body,
                );
            }
        }
        self.uproot_sapling(x, y, z);
        true
    }

    /// P26：树苗到期长成小橡树（全服唯一 ticker 内，连接侧绝不调用）。
    /// 到期条件：`now - planted >= sapling_ticks`；落子走 [`Self::grow_sapling_now`]。
    fn tick_saplings(&self, world: &MutableWorld) {
        let now = self.tick_count.load(Ordering::Relaxed);
        let interval = self.sapling_ticks.load(Ordering::Relaxed).max(1);
        let due: Vec<(i32, i32, i32)> = {
            let saplings = self.saplings.lock().unwrap_or_else(|p| p.into_inner());
            saplings
                .iter()
                .filter(|(_, planted)| now.saturating_sub(**planted) >= interval)
                .map(|(pos, _)| *pos)
                .collect()
        };
        if due.is_empty() {
            return;
        }
        for (x, y, z) in due {
            self.grow_sapling_now(world, x, y, z);
        }
    }

    /// P27 测试钩子：覆盖树叶 decay 延迟（生产 `LEAF_DECAY_TICKS` = 100 ≈ 5s）。
    pub fn set_leaf_decay_ticks(&self, n: u64) {
        self.leaf_decay_ticks.store(n.max(1), Ordering::Relaxed);
    }

    /// P27：decay 观察中的树叶数（e2e/诊断用）。
    pub fn leaf_pending_count(&self) -> usize {
        self.pending_leaves.lock().unwrap_or_else(|p| p.into_inner()).len()
    }

    /// P27：原木被挖后，把周围 [`mc_world::LEAF_DECAY_RADIUS`] 内树叶纳入 decay 观察
    ///（挖掘路径调用；`or_insert` 保留最早登记时刻，多次挖同一片不续命）。
    pub fn schedule_leaf_decay_around(&self, world: &MutableWorld, x: i32, y: i32, z: i32) {
        let now = self.tick_count.load(Ordering::Relaxed);
        let r = mc_world::LEAF_DECAY_RADIUS;
        let mut added = Vec::new();
        {
            let mut pending = self.pending_leaves.lock().unwrap_or_else(|p| p.into_inner());
            for dx in -r..=r {
                for dy in -r..=r {
                    for dz in -r..=r {
                        let p = (x + dx, y + dy, z + dz);
                        let id = world.get(p.0, p.1, p.2);
                        if id == mc_world::OAK_LEAVES_BLOCK_ID
                            || mc_world::crops::tree_spec_for_leaves(id).is_some()
                        {
                            // or_insert 保留最早登记时刻，多次挖同一片不续命。
                            if let std::collections::hash_map::Entry::Vacant(e) = pending.entry(p) {
                                e.insert(now);
                                added.push(p);
                            }
                        }
                    }
                }
            }
        }
        // P39：新登记的观察写 timer；已有观察不续命、不重写。
        self.persist_timers(&added.into_iter().map(|pos| TimerRecord {
            kind: TimerKind::Leaf,
            pos,
            planted_tick: now,
            stage: 0,
            spec: 0,
        }).collect::<Vec<_>>());
    }

    /// P27：半径内是否有橡木原木（有即有支撑，不 decay；简化判定，见 HANDOFF §5）。
    fn has_log_nearby(world: &MutableWorld, x: i32, y: i32, z: i32) -> bool {
        let r = mc_world::LEAF_DECAY_RADIUS;
        for dx in -r..=r {
            for dy in -r..=r {
                for dz in -r..=r {
                    let id = world.get(x + dx, y + dy, z + dz);
                    if id == mc_world::OAK_LOG_BLOCK_ID
                        || mc_world::crops::tree_spec_for_log(id).is_some()
                    {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// P27：失支撑树叶随全局 ticker 消失（连接侧绝不调用）：
    /// - 已不是树叶（被挖/被改）→ 摘除观察；半径内有原木 → 有支撑，摘除观察；
    /// - 否则登记满 `leaf_decay_ticks` 后：设空气 + decay 掉落生成实体
    ///  （`leaf_decay_drops`：树苗/木棍口径 + 1/200 苹果）+ 缓存失效 + hub 广播。
    ///   掉落实体靠各连接 `tick_drops` 的视距补发自动同步（ticker 内无 socket，不直接发包）。
    fn tick_leaves(&self, world: &MutableWorld) {
        let now = self.tick_count.load(Ordering::Relaxed);
        let delay = self.leaf_decay_ticks.load(Ordering::Relaxed).max(1);
        let due: Vec<(i32, i32, i32)> = {
            let pending = self.pending_leaves.lock().unwrap_or_else(|p| p.into_inner());
            pending
                .iter()
                .filter(|(_, since)| now.saturating_sub(**since) >= delay)
                .map(|(pos, _)| *pos)
                .collect()
        };
        if due.is_empty() {
            return;
        }
        let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let cache = self.cache.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let mut stale = Vec::new();
        for (x, y, z) in due {
            let leaf = world.get(x, y, z);
            let is_leaf = leaf == mc_world::OAK_LEAVES_BLOCK_ID
                || mc_world::crops::tree_spec_for_leaves(leaf).is_some();
            if !is_leaf {
                self.pending_leaves.lock().unwrap_or_else(|p| p.into_inner()).remove(&(x, y, z));
                stale.push((TimerKind::Leaf, (x, y, z)));
                continue;
            }
            if Self::has_log_nearby(world, x, y, z) {
                self.pending_leaves.lock().unwrap_or_else(|p| p.into_inner()).remove(&(x, y, z));
                stale.push((TimerKind::Leaf, (x, y, z)));
                continue;
            }
            world.set(x, y, z, mc_world::AIR_BLOCK_ID);
            // 橡树沿用 P27 苹果口径；新树种按各自树叶掉落（对应树苗/木棍）。
            let decay = if leaf == mc_world::OAK_LEAVES_BLOCK_ID {
                mc_world::drops::leaf_decay_drops(x, y, z, world.seed())
            } else {
                mc_world::drops_for_block(leaf, x, y, z, world.seed())
            };
            for d in decay {
                let rest = world.drop_rest_y(x, z, y) as f64;
                let mut items = self.items.lock().unwrap_or_else(|p| p.into_inner());
                let _ = items.spawn(
                    self.alloc_id(),
                    d.item_id,
                    d.count,
                    x as f64 + 0.5,
                    y as f64 + 0.5,
                    z as f64 + 0.5,
                    rest,
                );
            }
            if let Some(cache) = &cache {
                cache.invalidate(mc_world::chunk_of_block(x, z));
            }
            if let Some(hub) = &hub {
                let mut body = Vec::new();
                mc_protocol::packets::BlockUpdate { x, y, z, block_id: mc_world::AIR_BLOCK_ID as i32 }
                    .encode_body(&mut body);
                hub.broadcast(
                    u64::MAX,
                    mc_world::chunk_of_block(x, z),
                    mc_protocol::packets::PLAY_BLOCK_UPDATE_S2C_ID,
                    &body,
                );
            }
            self.pending_leaves.lock().unwrap_or_else(|p| p.into_inner()).remove(&(x, y, z));
            stale.push((TimerKind::Leaf, (x, y, z)));
        }
        // P39：观察结束（decay/被挖/恢复支撑）都删 timer，重启不再重复 decay。
        self.clear_timers(&stale);
    }

    /// 分配全局唯一 entity_id（永不复用）。
    pub fn alloc_id(&self) -> i32 {
        self.next_id.fetch_add(1, Ordering::SeqCst)
    }

    fn lock_invs(&self) -> std::sync::MutexGuard<'_, HashMap<u64, PlayerInventory>> {
        self.inventories.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn lock_known(&self) -> std::sync::MutexGuard<'_, HashMap<u64, HashSet<i32>>> {
        self.known.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn lock_tags(&self) -> std::sync::MutexGuard<'_, HashMap<u64, String>> {
        self.player_tags.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn lock_uuids(&self) -> std::sync::MutexGuard<'_, HashMap<u64, String>> {
        self.player_uuids.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// P51：绑定本连接的稳定 UUID（Join 前调用）。未绑定时存档链路退化为旧用户名键。
    pub fn set_player_identity(&self, conn_id: u64, uuid: &str) {
        self.lock_uuids().insert(conn_id, uuid.to_string());
    }

    /// P51：带稳定 UUID 的 Join 读盘（生产入口）。
    pub fn load_inventory_with_uuid(&self, conn_id: u64, user_tag: &str, uuid: &str) -> (usize, u8) {
        self.set_player_identity(conn_id, uuid);
        let out = self.load_inventory(conn_id, user_tag);
        // P54 A8：重连 Join 恢复 3×3 会话（只填内存，不补发 0x12，Join 包序不变）。
        self.restore_craft9(conn_id);
        // P70：重连 Join 恢复 stone/furnace/smithing/brewing 会话（同上，GUI 重开即见）。
        self.restore_window_sessions(conn_id, uuid);
        out
    }

    /// 只读当前后端一个键；缺档/损坏都返回 None（调用方据此开局+石头）。
    fn read_stored_player(&self, tag: &str) -> Option<PlayerInventory> {
        match &self.store {
            Some(store) => store.load_player(tag).unwrap_or_else(|e| {
                warn!("redb player load failed tag={tag} seed={} ({e})", self.seed);
                None
            }),
            None => {
                // 注意 load_from_dir 的缺文件是 Ok((new, true))，不是 Err；
                // 必须按 is_new 判缺档，否则会误把空背包当命中（丢兜底/开局石头）。
                let (inv, is_new) =
                    PlayerInventory::load_from_dir(&self.save_dir, tag, self.seed)
                        .unwrap_or_else(|e| {
                            warn!("player load failed tag={tag} seed={} ({e})", self.seed);
                            (PlayerInventory::new(), true)
                        });
                if is_new { None } else { Some(inv) }
            }
        }
    }

    /// 把一份背包写到当前后端（redb 一个事务写 players + journal）。
    /// P51：有稳定 UUID 时主键写 uuid，另写一份用户名键作**兼容镜像**
    /// （旧工具/旧入口仍可按用户名读，迁移报告不会因此丢失数据）。
    fn persist_inventory(&self, conn_id: u64, user_tag: &str, inv: &PlayerInventory) {
        let uuid = self.lock_uuids().get(&conn_id).cloned();
        let keys: Vec<&str> = match uuid.as_deref() {
            Some(u) if u != user_tag => vec![u, user_tag],
            _ => vec![user_tag],
        };
        for tag in keys {
            if let Some(store) = &self.store {
                if let Err(e) = store.save_player(tag, inv) {
                    warn!("redb player save failed tag={tag} seed={} ({e})", self.seed);
                }
            } else if let Err(e) = inv.save_to_dir(&self.save_dir, tag, self.seed) {
                warn!("player save failed tag={tag} seed={} ({e})", self.seed);
            }
        }
    }

    /// Join 时调入背包：优先稳定 UUID 键，缺档时回退旧用户名键；
    /// 都没有则新背包 + 石头开局。UUID 是主键，随机 v4 不再影响身份。
    pub fn load_inventory(&self, conn_id: u64, user_tag: &str) -> (usize, u8) {
        let uuid = self.lock_uuids().get(&conn_id).cloned();
        let primary = uuid.as_deref().unwrap_or(user_tag);
        let mut found = self.read_stored_player(primary);
        if found.is_none() && primary != user_tag {
            found = self.read_stored_player(user_tag);
        }
        let is_new = found.is_none();
        let mut inv = found.unwrap_or_default();
        if is_new && inv.is_empty() {
            inv.slots_hotbar_starter();
        }
        let held = inv.selected();
        let filled = inv.filled_count();
        self.lock_tags().insert(conn_id, user_tag.to_string());
        // P40：生存状态跟随背包读盘（旧档满状态）；与背包一起由本连接负责刷盘。
        self.survival.lock().unwrap_or_else(|p| p.into_inner()).insert(conn_id, inv.survival());
        // P53：疲劳度与后台设置随背包一起读盘（旧档缺省 0 / survival / none）。
        self.exhaustions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(conn_id, inv.exhaustion());
        self.pending_settings
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(
                conn_id,
                (inv.persisted_gamemode(), inv.persisted_tool_enchant()),
            );
        self.lock_invs().insert(conn_id, inv);
        self.lock_known().insert(conn_id, HashSet::new());
        let _ = (filled, held);
        (filled, held)
    }

    /// 断线时刷盘 + 释放连接状态（known/背包内存；手持栈先收回背包再存）。
    pub fn unload_inventory(&self, conn_id: u64, user_tag: &str) {
        // P54 A8：断线写会话快照（uuid 还在 map 里，取到主键后再清连接态）。
        self.persist_craft9(conn_id, user_tag);
        // P70：四种窗口会话断线落盘（之后清内存；重进 restore）。
        self.persist_window_sessions(conn_id, user_tag);
        self.craft9.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        self.stone.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        self.furnace.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        self.smith.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        self.brew.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        // P70：营火只清观看关系 + 直写共享格（不断线丢失；共享格留给其他观看者）。
        let watched = self.campfire_watch.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        if let Some(pos) = watched {
            self.persist_campfire_pos(pos);
        }
        self.drag.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        self.lock_tags().remove(&conn_id);
        self.survival.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        // P53：连接级玩法状态随断线清理；背包里的存档字段保留。
        self.activities.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        self.exhaustions.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        self.orb_synced.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        self.pending_settings.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        if let Some(mut inv) = self.lock_invs().remove(&conn_id) {
            inv.stow_cursor();
            self.persist_inventory(conn_id, user_tag, &inv);
        }
        self.lock_uuids().remove(&conn_id);
        self.lock_known().remove(&conn_id);
    }

    /// 背包刷盘（拾取/放置后调用）。
    pub fn save_inventory(&self, conn_id: u64, user_tag: &str) {
        if let Some(inv) = self.lock_invs().get(&conn_id) {
            self.persist_inventory(conn_id, user_tag, inv);
        }
    }

    /// 60s 周期/退出时把全部在线背包 + XP 刷到当前后端（redb 模式一次一人一事务）。
    pub fn save_all_inventories(&self) {
        if self.store.is_none() {
            return;
        }
        let tick = self.tick_count.load(Ordering::Relaxed);
        {
            let tags = self.lock_tags();
            let invs = self.lock_invs();
            for (conn_id, inv) in invs.iter() {
                if let Some(tag) = tags.get(conn_id) {
                    self.persist_inventory(*conn_id, tag, inv);
                }
            }
        }
        // P39：60s/退出也刷一次 tick 基线（即使这期间没有任何 timer 变化），
        // 使重启后的 now 尽量贴近停机时刻；timer 写入本身已同事务更新基线。
        if let Some(store) = &self.store {
            if let Err(e) = store.set_tick_offset(tick) {
                warn!("redb tick_offset save failed seed={} tick={tick} ({e})", self.seed);
            }
        }
    }

    /// 本连接的用户名标签（redb/legacy 存档键；P40 进食后刷盘用）。
    pub fn player_tag(&self, conn_id: u64) -> Option<String> {
        self.lock_tags().get(&conn_id).cloned()
    }

    /// P47：本连接当前工具附魔（默认无；只查内存，不碰 Socket/磁盘）。
    pub fn tool_enchant(&self, conn_id: u64) -> mc_world::tools::ToolEnchant {
        self.tool_enchants
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&conn_id)
            .copied()
            .unwrap_or_default()
    }

    /// P47：管理面板设置本连接的工具附魔开关（仅当前会话，跨重启回默认）。
    pub fn set_tool_enchant(&self, conn_id: u64, enchant: mc_world::tools::ToolEnchant) {
        self.tool_enchants
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(conn_id, enchant);
    }

    /// P47：放置工作台后开一个 3×3 会话（同格重复开保留已放原料；跨格重开清空）。
    pub fn open_craft9(&self, conn_id: u64, x: i32, y: i32, z: i32) {
        let mut sessions = self.craft9.lock().unwrap_or_else(|p| p.into_inner());
        let same = sessions.get(&conn_id).map(|s| (s.x, s.y, s.z) == (x, y, z)).unwrap_or(false);
        if !same {
            sessions.insert(
                conn_id,
                Craft9Session { x, y, z, grid: [None; mc_world::crafting::GRID9_SIZE] },
            );
        }
    }

    /// P67：放置/右键切石机后开会话（同格重复开保留输入与选择；跨格重开先落旧盘）。
    pub fn open_stone(&self, conn_id: u64, x: i32, y: i32, z: i32) {
        let same = self
            .stone
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&conn_id)
            .map(|s| (s.x, s.y, s.z) == (x, y, z))
            .unwrap_or(false);
        if same {
            return;
        }
        // P70 换窗：旧会话先落盘（不断线丢失口径），再建新会话。
        if let Some(owner) = self.session_owner(conn_id) {
            self.persist_stone_session(conn_id, &owner);
        }
        self.stone.lock().unwrap_or_else(|p| p.into_inner()).insert(
            conn_id,
            StoneSession { x, y, z, input: None, selected: 0 },
        );
    }

    /// P67：关闭切石机会话（输入格内物品由调用方先退回背包；此处只删会话）。
    pub fn close_stone(&self, conn_id: u64) {
        self.stone.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
    }

    /// P67：切石机会话快照。
    pub fn stone_session(&self, conn_id: u64) -> Option<StoneSession> {
        self.stone.lock().unwrap_or_else(|p| p.into_inner()).get(&conn_id).cloned()
    }

    /// P67：在会话锁内执行闭包（锁顺序：先 stone、再 inventory）。
    pub fn with_stone<R>(&self, conn_id: u64, f: impl FnOnce(&mut StoneSession) -> R) -> Option<R> {
        self.stone.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&conn_id).map(f)
    }

    /// P68：右键炉子/高炉/烟熏炉后开会话（同格重复开保留进度；换格/换种先落旧盘）。
    pub fn open_furnace(&self, conn_id: u64, x: i32, y: i32, z: i32, kind: mc_world::furnace::FurnaceKind) {
        let same = self
            .furnace
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&conn_id)
            .map(|s| (s.x, s.y, s.z, s.kind) == (x, y, z, kind))
            .unwrap_or(false);
        if same {
            return;
        }
        // P70 换窗：旧会话先落盘（不断线丢失口径），再建新会话。
        if let Some(owner) = self.session_owner(conn_id) {
            self.persist_furnace_session(conn_id, &owner);
        }
        self.furnace.lock().unwrap_or_else(|p| p.into_inner()).insert(
                conn_id,
                FurnaceSession {
                    x,
                    y,
                    z,
                    kind,
                    input: None,
                    fuel: None,
                    result: None,
                    progress: 0,
                    total: mc_world::furnace::effective_time(kind, 200),
                    lit_left: 0,
                    lit_total: 0,
                    xp_due: 0.0,
                    last_data: [0, 0, 0, 0],
                },
            );
    }

    /// P68：炉子会话快照。
    pub fn furnace_session(&self, conn_id: u64) -> Option<FurnaceSession> {
        self.furnace.lock().unwrap_or_else(|p| p.into_inner()).get(&conn_id).cloned()
    }

    /// P68：在会话锁内执行闭包（锁顺序：先 furnace、再 inventory，绝不反序）。
    pub fn with_furnace<R>(&self, conn_id: u64, f: impl FnOnce(&mut FurnaceSession) -> R) -> Option<R> {
        self.furnace.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&conn_id).map(f)
    }

    /// P70：右键营火后登记观看关系；共享格按 pos 全服唯一（无 owner）。
    /// 内存缺失时从 redb 认领（重启/重进恢复）；同格重复开保留 4 格。
    pub fn open_campfire(&self, conn_id: u64, x: i32, y: i32, z: i32) {
        let pos = (x, y, z);
        let created = {
            let mut watch = self.campfire_watch.lock().unwrap_or_else(|p| p.into_inner());
            watch.insert(conn_id, pos);
            let mut shared = self.campfire.lock().unwrap_or_else(|p| p.into_inner());
            if shared.contains_key(&pos) {
                false
            } else {
                shared.insert(pos, CampfireSession { x, y, z, slots: [None, None, None, None], xp_due: 0.0 });
                true
            }
        };
        // 新建条目才需要认领（锁外 IO；已有非空条目不覆盖，见 load 内口径）。
        if created {
            self.load_campfire_pos(pos);
        }
    }

    /// P70：营火共享格快照（按观看关系定位；未登记返回 None）。
    pub fn campfire_session(&self, conn_id: u64) -> Option<CampfireSession> {
        let pos = self.campfire_watch.lock().unwrap_or_else(|p| p.into_inner()).get(&conn_id).copied()?;
        self.campfire.lock().unwrap_or_else(|p| p.into_inner()).get(&pos).cloned()
    }

    /// P70：在营火共享格锁内执行闭包（锁顺序：先 campfire、再 inventory）。
    /// 取食竞态在此原子完成：同一格同时只能被一个闭包拿走。
    pub fn with_campfire<R>(&self, conn_id: u64, f: impl FnOnce(&mut CampfireSession) -> R) -> Option<R> {
        let pos = self.campfire_watch.lock().unwrap_or_else(|p| p.into_inner()).get(&conn_id).copied()?;
        self.campfire.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&pos).map(f)
    }

    /// P69：右键锻造台后开会话（同格重复开保留三槽；跨格重开先落旧盘）。
    pub fn open_smith(&self, conn_id: u64, x: i32, y: i32, z: i32) {
        let same = self
            .smith
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&conn_id)
            .map(|s| (s.x, s.y, s.z) == (x, y, z))
            .unwrap_or(false);
        if same {
            return;
        }
        // P70 换窗：旧会话先落盘（不断线丢失口径），再建新会话。
        if let Some(owner) = self.session_owner(conn_id) {
            self.persist_smith_session(conn_id, &owner);
        }
        self.smith.lock().unwrap_or_else(|p| p.into_inner()).insert(
            conn_id,
            SmithSession { x, y, z, template: None, base: None, addition: None },
        );
    }

    /// P69：锻造会话快照。
    pub fn smith_session(&self, conn_id: u64) -> Option<SmithSession> {
        self.smith.lock().unwrap_or_else(|p| p.into_inner()).get(&conn_id).cloned()
    }

    /// P69：在锻造会话锁内执行闭包（锁顺序：先 smith、再 inventory，绝不反序）。
    pub fn with_smith<R>(&self, conn_id: u64, f: impl FnOnce(&mut SmithSession) -> R) -> Option<R> {
        self.smith.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&conn_id).map(f)
    }

    /// P69：右键酿造台后开会话（同格重复开保留 3 瓶 + 试剂 + 燃料 + 进度；换格先落旧盘）。
    pub fn open_brew(&self, conn_id: u64, x: i32, y: i32, z: i32) {
        let same = self
            .brew
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&conn_id)
            .map(|s| (s.x, s.y, s.z) == (x, y, z))
            .unwrap_or(false);
        if same {
            return;
        }
        // P70 换窗：旧会话先落盘（不断线丢失口径），再建新会话。
        if let Some(owner) = self.session_owner(conn_id) {
            self.persist_brew_session(conn_id, &owner);
        }
        self.brew.lock().unwrap_or_else(|p| p.into_inner()).insert(
                conn_id,
                BrewSession {
                    x,
                    y,
                    z,
                    bottles: [None, None, None],
                    reagent: None,
                    fuel: None,
                    remaining: 0,
                    total: mc_world::brewing::BREW_TICKS,
                    fuel_uses: 0,
                    fuel_total: mc_world::brewing::FUEL_USES_PER_POWDER,
                    last_data: [0, 0, 0, 0],
                },
            );
    }

    /// P69：酿造会话快照。
    pub fn brew_session(&self, conn_id: u64) -> Option<BrewSession> {
        self.brew.lock().unwrap_or_else(|p| p.into_inner()).get(&conn_id).cloned()
    }

    /// P69：在酿造会话锁内执行闭包（锁顺序：先 brew、再 inventory，绝不反序）。
    pub fn with_brew<R>(&self, conn_id: u64, f: impl FnOnce(&mut BrewSession) -> R) -> Option<R> {
        self.brew.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&conn_id).map(f)
    }

    /// P47：离开/关闭会话（背包原样保留，光标由 `stow_cursor` 在断线时收回）。
    pub fn close_craft9(&self, conn_id: u64) {
        self.craft9.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
    }

    /// P47：会话快照（后台/测试可见）。
    pub fn craft9_session(&self, conn_id: u64) -> Option<Craft9Session> {
        self.craft9.lock().unwrap_or_else(|p| p.into_inner()).get(&conn_id).cloned()
    }

    /// P47：在会话锁内执行闭包（调用方负责背包锁顺序：先 craft9、再 inventory，绝不反序）。
    pub fn with_craft9<R>(
        &self,
        conn_id: u64,
        f: impl FnOnce(&mut Craft9Session) -> R,
    ) -> Option<R> {
        self.craft9
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_mut(&conn_id)
            .map(f)
    }

    /// P60 拖拽起拖：记录窗口 + 左右键，清空已划过槽（同一连接重起即覆盖）。
    pub fn drag_begin(&self, conn_id: u64, window: i32, left: bool) {
        self.drag.lock().unwrap_or_else(|p| p.into_inner()).insert(
            conn_id,
            DragState { window, left, slots: Vec::new() },
        );
    }

    /// P60 拖拽加槽：窗口须与起拖一致；重复划过同一格只记一次。无进行态返回 false。
    pub fn drag_add(&self, conn_id: u64, window: i32, slot: i16) -> bool {
        match self.drag.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&conn_id) {
            Some(d) if d.window == window => {
                if !d.slots.contains(&slot) {
                    d.slots.push(slot);
                }
                true
            }
            _ => false,
        }
    }

    /// P60 拖拽落子：取出并清除进行态（无则返回 None，调用方 no-op）。
    pub fn drag_take(&self, conn_id: u64) -> Option<DragState> {
        self.drag.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id)
    }

    /// P60：任何非拖拽点击/断线清掉进行态（vanilla 重置口径）。
    pub fn drag_clear(&self, conn_id: u64) {
        self.drag.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
    }

    /// P47：全部工作台会话（后台诊断）。
    pub fn craft9_sessions(&self) -> Vec<Craft9Session> {
        self.craft9.lock().unwrap_or_else(|p| p.into_inner()).values().cloned().collect()
    }

    // --- P54 A8：工作台会话纯服务端落盘（不发 0x06、不改包流） ---

    fn craft_owner(&self, conn_id: u64, user_tag: &str) -> String {
        self.lock_uuids().get(&conn_id).cloned().unwrap_or_else(|| user_tag.to_string())
    }

    /// Join 时按稳定 UUID 恢复上次断开的会话（仅内存，不补发任何包，Join 八段逐字节不变）。
    pub fn restore_craft9(&self, conn_id: u64) {
        if !self.craft_session_persist() {
            return;
        }
        let Some(store) = &self.store else { return };
        let owner = self.craft_owner(conn_id, "");
        if owner.is_empty() {
            return;
        }
        for snap in store.craft_snapshots().unwrap_or_default() {
            if snap.owner == owner {
                let mut grid = [None; mc_world::crafting::GRID9_SIZE];
                grid.copy_from_slice(&snap.grid[1..=mc_world::crafting::GRID9_SIZE]);
                self.craft9.lock().unwrap_or_else(|p| p.into_inner()).insert(
                    conn_id,
                    Craft9Session { x: snap.pos.0, y: snap.pos.1, z: snap.pos.2, grid },
                );
                debug!("craft9 session restored conn_id={conn_id} owner={owner}");
                return;
            }
        }
    }

    /// 断开时写盘（调用点在 `unload_inventory`，uuid/背包锁已释放后再碰 redb）。
    fn persist_craft9(&self, conn_id: u64, user_tag: &str) {
        if !self.craft_session_persist() {
            return;
        }
        let Some(store) = &self.store else { return };
        let Some(session) = self.craft9_session(conn_id) else { return };
        let owner = self.craft_owner(conn_id, user_tag);
        if owner.is_empty() {
            return;
        }
        let last_saved = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        // window 槽 0 是结果槽（服务端只按配方计算、不落盘），1..=9 才是合成格。
        let mut grid = [None; 10];
        grid[1..=mc_world::crafting::GRID9_SIZE].copy_from_slice(&session.grid);
        let snap = CraftSnapshot {
            owner,
            pos: (session.x, session.y, session.z),
            last_saved,
            grid,
        };
        if let Err(e) = store.save_craft_snapshot(&snap) {
            warn!("craft9 persist failed conn_id={conn_id} ({e})");
        }
    }

    /// 后台 `/api/craft9`：`(是否已落盘, owner, last_saved_unix)`。
    pub fn craft9_persisted_info(&self, owner: &str) -> (bool, String, u64) {
        let Some(store) = &self.store else { return (false, owner.to_string(), 0) };
        for snap in store.craft_snapshots().unwrap_or_default() {
            if snap.owner == owner {
                return (true, snap.owner, snap.last_saved);
            }
        }
        (false, owner.to_string(), 0)
    }

    /// 后台「清空会话」：同时清内存与落盘快照。
    pub fn clear_craft9(&self, conn_id: u64, owner: &str) -> bool {
        self.craft9.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        let Some(store) = &self.store else { return false };
        let mut removed = false;
        match store.craft_snapshots() {
            Ok(snaps) => {
                for snap in snaps {
                    if snap.owner == owner {
                        let key = craft_container_key(&snap.owner, snap.pos);
                        match store.delete_craft_snapshot(&key) {
                            Ok(true) => removed = true,
                            Ok(false) => {}
                            Err(e) => warn!("craft9 delete failed ({e})"),
                        }
                    }
                }
            }
            Err(e) => warn!("craft9 list failed ({e})"),
        }
        removed
    }

    /// 对背包加独占锁执行闭包（调用方负责发包/刷盘）。
    pub fn with_inventory<R>(&self, conn_id: u64, f: impl FnOnce(&mut PlayerInventory) -> R) -> Option<R> {
        self.lock_invs().get_mut(&conn_id).map(f)
    }

    pub fn mark_known(&self, conn_id: u64, id: i32) {
        self.lock_known().entry(conn_id).or_default().insert(id);
    }

    pub fn unmark_known(&self, conn_id: u64, id: i32) {
        if let Some(set) = self.lock_known().get_mut(&conn_id) {
            set.remove(&id);
        }
    }

    pub fn is_known(&self, conn_id: u64, id: i32) -> bool {
        self.lock_known().get(&conn_id).map(|s| s.contains(&id)).unwrap_or(false)
    }

    pub fn known_ids(&self, conn_id: u64) -> Vec<i32> {
        self.lock_known().get(&conn_id).map(|s| s.iter().copied().collect()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests;
