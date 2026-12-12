//! drop_state/state: `DropState` struct 定义与基础构造/访问器（只兼容 26.3/777）。
//!
//! 字段可见性沿用 P90 `pub(super)` 做法：`items`/`orbs` 保持 `pub`
//!（`drop_sync` 连接侧直接锁），其余字段 `pub(super)`（仅 `drop_state`
//! 子树内可见）；外部一律经既有 `pub` 方法访问，外部 API 零变更。

use super::creative::CreativeSlotState;
use super::sessions::{
    AnvilSession, BrewSession, CampfireSession, ChestSession, ChestWatch, Craft9Session, CropEntry,
    DragState,
    EnchantSession, EnderChestSession, EnderChestWatch, FurnaceSession, PendingBow, PendingDrink,
    PlantEntry, SmithSession, StoneSession,
};
use crate::broadcast::BroadcastHub;
use crate::chunk_cache::ChunkCache;
use crate::timer_spec::Restored;
use mc_world::store::{TimerRecord, WorldStore};
use mc_world::survival::Activity;
use mc_world::tools::ToolEnchant;
use mc_world::world_time::WorldTimeState;
use mc_world::{
    ItemEntities, MobEntities, PlayerInventory, ProjectileEntities, SurvivalState, XpOrbEntities,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering},
    Arc, Mutex,
};
use tracing::warn;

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
    /// P102 生物独立实体池（entity_id 与物品/经验球共用 `alloc_id`，永不冲突；
    /// 物理只由 [`Self::physics_tick`] 的全服唯一 ticker 推进，known 集独立于物品）。
    pub mobs: Mutex<MobEntities>,
    /// P123 区域效果云池（滞留药水落地生成；纯内存不落盘，重启即消失——
    /// 与效果云短命语义一致；推进只由全服唯一 ticker，known/同步量独立分表）。
    pub(super) lingering_clouds: Mutex<Vec<super::lingering::LingeringCloud>>,
    pub(super) cloud_known: Mutex<HashMap<u64, HashSet<i32>>>,
    /// per-conn 上次已发给客户端的云半径/等待状态（差量补 `SetEntityData`）。
    pub(super) cloud_synced: Mutex<HashMap<u64, HashMap<i32, super::lingering::CloudSyncedState>>>,
    /// P125 箭池（骷髅射出；纯内存**不落盘**，重启即消失，与掉落物不同）：
    /// 物理只由全服唯一 ticker 经 `tick_hostile_combat` 内的箭 tick 推进，
    /// 连接侧只做视距差集发包（`crate::projectile_sync`），known 独立分表。
    pub(super) arrows: Mutex<ProjectileEntities>,
    pub(super) arrow_known: Mutex<HashMap<u64, HashSet<i32>>>,
    /// per-conn 上次已发给客户端的箭位置/朝向（差量补绝对位置同步 0x23）。
    pub(super) arrow_synced:
        Mutex<HashMap<u64, HashMap<i32, super::projectile::ArrowSyncedState>>>,
    pub(super) inventories: Mutex<HashMap<u64, PlayerInventory>>,
    /// P104 创造快捷栏 9 格 per-conn 状态（纯内存，断线清；不落盘，见 creative.rs 头）。
    pub(super) creative: Mutex<HashMap<u64, CreativeSlotState>>,
    /// P40 per-conn 生存状态（health/food/saturation）；与背包同锁外独立，
    /// 只在全服唯一 ticker 内推进（连接侧只发包/应用伤害结果）。
    pub(super) survival: Mutex<HashMap<u64, SurvivalState>>,
    /// P40 饥饿/饿死节拍（全局 tick 计数；测试可调小加速）。
    pub(super) hunger_ticks: AtomicU64,
    pub(super) starvation_ticks: AtomicU64,
    pub(super) known: Mutex<HashMap<u64, HashSet<i32>>>,
    pub(super) next_id: AtomicI32,
    /// 物理 tick 次数（只统计 `ItemEntities::tick()`，与在线连接数无关；测试可观测）。
    pub(super) tick_count: AtomicU64,
    /// P22 作物：(x,y,z) → 条目；种下时登记，挖掉时摘除，生长由全局 ticker 推进。
    pub(super) crops: Mutex<HashMap<(i32, i32, i32), CropEntry>>,
    /// P22 每阶段 tick 数（生产 1200；测试可经 `set_stage_ticks` 调小）。
    pub(super) stage_ticks: AtomicU64,
    /// P26 树苗：(x,y,z) → 种下 tick；到期长成小橡树，挖苗/挖土取消（仿 `uproot_crop`）。
    /// 另起同构结构而不复用 `crops`（理由见 `tick_saplings`）：作物是多阶段 age 推进，
    /// 树苗是单次到期替换为多格树，计时（固定 7200）与落子（57 格广播）语义完全不同，
    /// 共用一个 map 会把阶段/间隔耦合在一起，重启认领与摘除条件也不同（树苗多查土壤）。
    pub(super) saplings: Mutex<HashMap<(i32, i32, i32), u64>>,
    /// P26 树苗生长 tick 数（生产 `SAPLING_GROW_TICKS` = 7200 ≈ 6min；测试调小）。
    pub(super) sapling_ticks: AtomicU64,
    /// P37：新植物（新 age 作物/新树苗/竖向/侧面/瓜果梗）跟踪。
    /// 与旧 `crops`/`saplings` 分表，避免改变 P22/P26/P33 的计数与摘除语义。
    pub(super) plants: Mutex<HashMap<(i32, i32, i32), PlantEntry>>,
    /// P37：新植物每阶段 tick 的生产值（`WHEAT_TICKS_PER_STAGE`），测试可整体调小。
    pub(super) plant_ticks: AtomicU64,
    /// P27 失支撑树叶：pos → 登记时的全局 tick；到期且半径内无原木即 decay。
    /// 登记只由原木被挖触发（`schedule_leaf_decay_around`），自然树天然有支撑，
    /// 无需全世界扫描（见 HANDOFF §5）。
    pub(super) pending_leaves: Mutex<HashMap<(i32, i32, i32), u64>>,
    /// P27 树叶 decay 延迟 tick 数（生产 `LEAF_DECAY_TICKS` = 100 ≈ 5s；测试调小）。
    pub(super) leaf_decay_ticks: AtomicU64,
    /// P22 生长广播用 hub（`serve` 在 world+drops+hub 齐备时注入；None 则生长只落子不广播）。
    pub(super) hub: Mutex<Option<Arc<BroadcastHub>>>,
    /// P22 生长缓存失效用（同上；None 则跳过失效，下次编辑时自然重编）。
    pub(super) cache: Mutex<Option<Arc<ChunkCache>>>,
    /// 全服 ticker 是否已启动（每份 DropState 至多一个）。
    pub(super) tick_started: AtomicBool,
    /// 当前代 ticker 的停止标志；每次 `start_global_tick` 装一个全新的 Arc。
    /// `stop` 只置旧代标志，`restart` 装新标志，旧线程即使还在 sleep 也不会误读新标志。
    pub(super) stop_flag: Mutex<Option<Arc<AtomicBool>>>,
    pub(super) save_dir: PathBuf,
    pub(super) seed: i64,
    /// P36.2：redb 模式共享存储（`new()` 仍为 None，旧路径逐字节不变）。
    pub(super) store: Option<Arc<WorldStore>>,
    /// P39：构造时从 redb `timers` 一次读入、尚未被 `adopt_existing_*` 认领的记录。
    /// 树叶观察在构造时直接进 `pending_leaves`；其余三类由 `serve` 的认领入口消耗。
    pub(super) restored_timers: Mutex<Vec<TimerRecord>>,
    /// conn_id → 用户名（redb 的 players 表兼容镜像键；load/unload 时维护）。
    pub(super) player_tags: Mutex<HashMap<u64, String>>,
    /// P51：conn_id → 稳定 UUID 字符串（存档主键；旧入口未绑定时退化成用户名键）。
    pub(super) player_uuids: Mutex<HashMap<u64, String>>,
    /// P47 工具附魔开关（时运/精准采集）：服务端权威的连接态，默认无附魔；
    /// 不解析 Slot data component（需注册表驱动解码，猜字节会错位 TCP 流），
    /// 由管理面板 `/api/tool-enchant` 设置，挖掘判定经 `drops_for_block_with_tool` 读取。
    pub(super) tool_enchants: Mutex<HashMap<u64, ToolEnchant>>,
    /// P47 工作台 3×3 会话（仅当前连接/进程内；无 block entity 存档 MVP）。
    pub(super) craft9: Mutex<HashMap<u64, Craft9Session>>,
    /// P67 切石机会话（P70 起断线落盘 + 重进恢复，见 session_persist）。
    pub(super) stone: Mutex<HashMap<u64, StoneSession>>,
    /// P106 附魔台会话（仅内存，断线即丢；输入带组件）。
    pub(super) enchant: Mutex<HashMap<u64, EnchantSession>>,
    /// P127 铁砧会话（P113 起断线落盘 + 重进恢复，两槽带组件；结果不落盘）。
    pub(super) anvil: Mutex<HashMap<u64, AnvilSession>>,
    /// P68 炉子会话（P70 起断线落盘 + 重进恢复，进度/经验一并落盘）。
    pub(super) furnace: Mutex<HashMap<u64, FurnaceSession>>,
    /// P70 营火共享格：全服唯一，按方块 pos 键（多人同看同取；断线不丢）。
    /// 谁在看哪堆火另记 `campfire_watch`（断线只清观看关系，不清共享格）。
    pub(super) campfire: Mutex<HashMap<(i32, i32, i32), CampfireSession>>,
    /// P70 营火观看关系：conn_id → 火堆 pos（断线清理）。
    pub(super) campfire_watch: Mutex<HashMap<u64, (i32, i32, i32)>>,
    /// P96 箱子共享格：全服唯一，按方块 pos 键（多人同看同取，断线不丢）。
    /// 谁在看哪箱另记 `chest_watch`（断线只清观看关系，不清共享格）。
    pub(super) chest: Mutex<HashMap<(i32, i32, i32), ChestSession>>,
    /// P96/P115 箱子观看关系：conn_id → 布局（first 必填、second 仅双格；
    /// 断线/关窗清理。P115 前为 conn → 单 pos，双格观看经此扩展）。
    pub(super) chest_watch: Mutex<HashMap<u64, ChestWatch>>,
    /// P126 末影箱异空间：按玩家主身份键（稳定 UUID 优先、用户名兜底），
    /// 与按坐标的 `chest` 表彻底分开（防同步/破坏串扰）；断线不删本表
    /// （内容是玩家财产，关窗/断线只清观看关系并落盘）。
    pub(super) ender_chests: Mutex<HashMap<String, EnderChestSession>>,
    /// P126 末影箱观看关系：conn_id → (owner, 开窗坐标)。与 `chest_watch`
    /// 互斥登记；`pos` 只供 0x06/破坏关窗定位，不参与内容寻址。
    pub(super) ender_watch: Mutex<HashMap<u64, EnderChestWatch>>,
    /// P69 锻造/酿造会话（P70 起断线落盘 + 重进恢复，瓶内类型一并落盘）。
    pub(super) smith: Mutex<HashMap<u64, SmithSession>>,
    pub(super) brew: Mutex<HashMap<u64, BrewSession>>,
    /// P60 拖拽分堆进行态（QUICK_CRAFT 起拖→加槽→落子；非拖拽点击/断线清零）。
    pub(super) drag: Mutex<HashMap<u64, DragState>>,
    // --- P53 批次 1：四项独立开关 + 纯服务端状态（全服唯一 ticker 推进） ---
    pub(super) xp_merge_enabled: AtomicBool,
    pub(super) hunger_detail_enabled: AtomicBool,
    pub(super) settings_persist_enabled: AtomicBool,
    pub(super) stats_enabled: AtomicBool,
    /// P54 A8：工作台会话落盘开关（默认开；仅 redb 模式生效）。
    pub(super) craft_persist_enabled: AtomicBool,
    /// P54 A6：全服时间/天气（挂同一唯一 ticker，不随连接数倍增）。
    pub(super) world_time: Mutex<Option<Arc<WorldTimeState>>>,
    /// per-conn 活动标记（连接侧只设置，ticker 才推进疲劳度）。
    pub(super) activities: Mutex<HashMap<u64, Activity>>,
    /// per-conn 疲劳度浮点伴随状态（与背包 exhaustion 字段同步落盘）。
    pub(super) exhaustions: Mutex<HashMap<u64, f32>>,
    /// per-conn 上次已同步的经验球位置（0x23 位置差；新实体由 Spawn 路径处理）。
    pub(super) orb_synced: Mutex<HashMap<u64, HashMap<i32, (f64, f64, f64)>>>,
    /// Join 读盘得到的后台设置（hub 注册后应用，避免改 Join 包序）。
    pub(super) pending_settings: Mutex<HashMap<u64, (u8, u8)>>,
    /// legacy（无 redb）模式的内存统计兜底；redb 模式真相源是 `stats` 表。
    pub(super) stats_mem: Mutex<HashMap<(String, u32, u32), u64>>,
    /// P94：per-conn 活跃药水效果（conn_id -> 效果列表）。P114 起随背包既有
    /// 刷盘点落 redb `mob_effects` 表、登录恢复（见 `drop_state::mob_effects`）；
    /// 推进只由唯一 ticker 的 `tick_mob_effects` 做，连接侧绝不 tick。
    pub(super) mob_effects: Mutex<HashMap<u64, Vec<mc_world::potion_effects::ActiveMobEffect>>>,
    /// P94：药水效果开关（库默认关，`serve` 按 NetConfig 注入；关时 ticker 不推进、
    /// 饮用路径不生效，旧 e2e 包流逐字节不变）。
    pub(super) potion_effects_enabled: AtomicBool,
    /// P117 蓄饮开关（库默认关，`serve` 按 NetConfig.drink_hold 注入；关时
    /// Use Item 走既有即时喝药路径逐字节不变、ticker 不登记到期结算）。
    /// 与 `potion_effects` 并联：蓄饮只挂在药水效果路径之上。
    pub(super) drink_hold_enabled: AtomicBool,
    /// P117 蓄饮进行态：conn_id → PendingDrink（纯内存会话，断线即清；
    /// 到期结算只由唯一 ticker 推进，连接侧只登记/取消，绝不倒计时）。
    pub(super) pending_drinks: Mutex<HashMap<u64, PendingDrink>>,
    /// P128 玩家拉弓进行态：conn_id → PendingBow（纯内存会话，断线即清；
    /// 与蓄饮分表、不受 `drink_hold` 开关影响；蓄力计时只读唯一全局 ticker
    /// 的 `tick_count`，连接侧只登记/摘除，绝不倒计时或自排时器）。
    pub(super) pending_bows: Mutex<HashMap<u64, PendingBow>>,
    /// P112：红石时序推进开关（库默认关，`serve` 按 NetConfig.redstone 注入；
    /// 关时唯一 ticker 不推进中继器/脉冲、不在 tick 同步容器信号，旧行为不变）。
    pub(super) redstone_enabled: AtomicBool,
    /// P114：legacy（无 redb）模式效果快照内存兜底（身份键，与 advancements 同口径；
    /// redb 模式真相源是 `mob_effects` 表，legacy 仅同进程重连可恢复）。
    pub(super) mob_effect_mem: Mutex<HashMap<String, (u64, Vec<mc_world::potion_effects::ActiveMobEffect>)>>,
    // --- P108 交易：开关 / per-conn 村民会话 / (村民 entity_id, 下标) → 可变状态 ---
    pub(super) trading_enabled: AtomicBool,
    pub(super) trade_sessions: Mutex<HashMap<u64, i32>>,
    pub(super) trade_runtime: Mutex<HashMap<(i32, usize), mc_world::TradeUseState>>,
    /// P121：每村民补货元数据（上次补货全局 tick + 窗口内次数；与 trade_runtime
    /// 同落 redb `trade_states` 表，键 entity_id；旧库无记录默认未补货）。
    pub(super) trade_meta: Mutex<HashMap<i32, mc_world::TradeRestockMeta>>,
    /// P130：per (村民 entity_id, 玩家身份) 声望（落 redb `trade_reputations` 表，
    /// 键 `rep|<entity>|<identity>`；旧库无记录默认 0。村民死亡/清除时由
    /// `forget_trade_state` 连带整村民删除，与 trade_states 同清理点）。
    pub(super) trade_reputations: Mutex<HashMap<(i32, String), i32>>,
    // --- P107 载具：独立开关 + 单乘客登记（复用生物池/known/redb entities 表） ---
    /// P107：库默认关，`serve()` 从 `NetConfig.with_vehicles` 注入；
    /// 关闭时后台端点 400、Interact 只安全忽略、不发任何载具包。
    pub(super) vehicles_enabled: AtomicBool,
    /// P107：vehicle entity id → 当前唯一乘客 conn_id（单乘客 MVP；
    /// 运行时状态不落盘，断线/下船即清空）。反向查询线性扫表（载具数很少）。
    pub(super) vehicle_passengers: Mutex<HashMap<i32, u64>>,
    // --- P102 生物：开关 / 待执行队列 / 独立 known 与已同步位置 / 启动恢复暂存 ---
    pub(super) mobs_enabled: AtomicBool,
    /// P109：敌对 AI/战斗开关（库默认关；由 `NetConfig.with_hostile_combat` 在
    /// 启动唯一 ticker 前注入）。关时 ticker 只做 P102 被动游走，连接侧不换包流。
    pub(super) hostile_combat_enabled: AtomicBool,
    /// P109：玩家近战冷却（conn_id → 上次成功出手的全局 tick；只由连接侧在
    /// 攻击包路径读写，关开关时完全不走）。
    pub(super) player_attack_tick: Mutex<HashMap<u64, u64>>,
    pub(super) mob_pending: Mutex<Vec<mc_world::MobCommand>>,
    pub(super) mob_known: Mutex<HashMap<u64, HashSet<i32>>>,
    /// per-conn 上次已发给客户端的生物状态（位置差补 0x23、hp/名字差补 0x65）。
    pub(super) mob_synced: Mutex<HashMap<u64, HashMap<i32, super::mob::MobSyncedState>>>,
    /// 构造时从 redb `entities` 读入、尚未 `adopt_persisted_mobs` 的记录：
    /// 构造时只把分配器抬过最大旧 id（防与恢复生物撞 id），实体落子在 serve 时按世界重算支撑。
    pub(super) restored_mobs: Mutex<Vec<mc_world::MobRecord>>,
    /// P103 成就进度内存镜像（身份键：UUID 主键 + 用户名镜像）；
    /// redb 模式真相源是 `advancements` 表，legacy 模式仅进程内保留。
    pub(super) advancement_mem: Mutex<
        HashMap<String, std::collections::BTreeMap<String, std::collections::BTreeMap<String, i64>>>,
    >,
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
            mobs: Mutex::new(MobEntities::new()),
            lingering_clouds: Mutex::new(Vec::new()),
            cloud_known: Mutex::new(HashMap::new()),
            cloud_synced: Mutex::new(HashMap::new()),
            arrows: Mutex::new(ProjectileEntities::new()),
            arrow_known: Mutex::new(HashMap::new()),
            arrow_synced: Mutex::new(HashMap::new()),
            inventories: Mutex::new(HashMap::new()),
            creative: Mutex::new(HashMap::new()),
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
            enchant: Mutex::new(HashMap::new()),
            anvil: Mutex::new(HashMap::new()),
            furnace: Mutex::new(HashMap::new()),
            campfire: Mutex::new(HashMap::new()),
            campfire_watch: Mutex::new(HashMap::new()),
            chest: Mutex::new(HashMap::new()),
            chest_watch: Mutex::new(HashMap::new()),
            ender_chests: Mutex::new(HashMap::new()),
            ender_watch: Mutex::new(HashMap::new()),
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
            mob_effects: Mutex::new(HashMap::new()),
            potion_effects_enabled: AtomicBool::new(false),
            drink_hold_enabled: AtomicBool::new(false),
            pending_drinks: Mutex::new(HashMap::new()),
            pending_bows: Mutex::new(HashMap::new()),
            redstone_enabled: AtomicBool::new(false),
            mob_effect_mem: Mutex::new(HashMap::new()),
            trading_enabled: AtomicBool::new(false),
            trade_sessions: Mutex::new(HashMap::new()),
            trade_runtime: Mutex::new(HashMap::new()),
            trade_meta: Mutex::new(HashMap::new()),
            trade_reputations: Mutex::new(HashMap::new()),
            vehicles_enabled: AtomicBool::new(false),
            vehicle_passengers: Mutex::new(HashMap::new()),
            mobs_enabled: AtomicBool::new(false),
            hostile_combat_enabled: AtomicBool::new(false),
            player_attack_tick: Mutex::new(HashMap::new()),
            mob_pending: Mutex::new(Vec::new()),
            mob_known: Mutex::new(HashMap::new()),
            mob_synced: Mutex::new(HashMap::new()),
            restored_mobs: Mutex::new(Vec::new()),
            advancement_mem: Mutex::new(HashMap::new()),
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
            // P102：恢复活体生物——先只暂存记录并抬高分配器（防新物品/经验球与
            // 恢复生物撞 id），真正落子在 serve 的 adopt_persisted_mobs（有世界时重算支撑）。
            me.load_restored_mob_records();
            // P121：一次读入 `trade_states` 全表进运行态（entity_id → 每条报价状态 +
            // 补货元数据）。旧库缺表/缺键为空：首次访问仍按规格满库存初始化；
            // 读回值按现规格防御钳制（防规格表漂移/损坏记录撑出协议范围）。
            match store.load_all_trade_states() {
                Ok(states) => {
                    let specs = mc_world::villager_trade_specs();
                    let mut runtime = me.trade_runtime.lock().unwrap_or_else(|p| p.into_inner());
                    let mut meta = me.trade_meta.lock().unwrap_or_else(|p| p.into_inner());
                    for (entity_id, snap) in states {
                        for (i, raw) in snap.offers.iter().enumerate() {
                            if let Some(spec) = specs.get(i) {
                                runtime.insert((entity_id, i), raw.sanitized_for_spec(spec));
                            }
                        }
                        meta.insert(
                            entity_id,
                            mc_world::TradeRestockMeta {
                                last_restock_tick: snap.last_restock_tick,
                                restocks_today: snap.restocks_today,
                            },
                        );
                    }
                }
                Err(e) => warn!("redb trade_states load failed seed={} ({e})", me.seed),
            }
            // P130：一次读入 `trade_reputations` 全表进运行态（(村民, 身份) → 声望）。
            // 旧库缺表为空：首次访问仍按 0 声望处理；读回值已经 codec 严格校验
            // （区间内），直接入表。
            match store.load_all_villager_reputations() {
                Ok(rows) => {
                    let mut map = me.trade_reputations.lock().unwrap_or_else(|p| p.into_inner());
                    for (entity_id, identity, reputation) in rows {
                        map.insert((entity_id, identity), reputation);
                    }
                }
                Err(e) => warn!("redb trade_reputations load failed seed={} ({e})", me.seed),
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
}
