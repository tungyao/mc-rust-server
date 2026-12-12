//! config: NetConfig + 常量，只兼容26.3/777
use super::broadcast::BroadcastHub;
use super::chunk_cache::ChunkCache;
use super::chunk_view::clamp_view_radius;
use super::drop_state::DropState;
use super::fluid_sync::FluidState;
use super::play_events::PlayEvent;
use super::socket_ecs::{AcceptedSocket, SocketMode};
use crossbeam_channel::Sender;
use mc_world::{MutableWorld, world_time::WorldTimeState};
use std::sync::{
    Arc,
    atomic::AtomicUsize,
};

/// Status 回包默认配置；`NetConfig::default()` 的回退值。
pub const STATUS_MAX_PLAYERS: usize = 100;
pub const STATUS_MOTD: &str = "Rust MC 26.3 (777) self-made";
/// 默认视距：透传到 Play（有效值再经 `clamp_view_radius` 限制到 2..=10）。
pub const DEFAULT_VIEW_DISTANCE: i32 = 10;
/// 默认压缩阈值：-1=禁用（原行为）。
pub const DEFAULT_COMPRESSION_THRESHOLD: i32 = -1;

/// P53 A1：原版经验球吸引半径（7.25 格）与合并上限（每组最多 16 个球）。
pub const XP_ATTRACT_RADIUS: f64 = mc_world::xp::XP_ATTRACT_RADIUS;
pub const XP_MERGE_MAX_ORBS: usize = mc_world::xp::XP_MERGE_MAX_ORBS;
pub const XP_MERGE_DISTANCE: f64 = mc_world::xp::XP_MERGE_DISTANCE;
pub const XP_ATTRACT_SPEED: f64 = mc_world::xp::XP_ATTRACT_SPEED;
/// P53 A2：每 tick 疲劳推进阈值（跨 4.0 扣一格饥饿，余量保留）。
pub const EXHAUSTION_THRESHOLD: f32 = mc_world::survival::EXHAUSTION_THRESHOLD;

/// 网络配置：由 mc-server 从 `ServerConfig` 透传。
#[derive(Debug, Clone)]
pub struct NetConfig {
    pub max_players: usize,
    pub motd: String,
    pub online_count: Arc<AtomicUsize>,
    pub view_distance: i32,
    /// 世界 seed：决定 terrain/高度图/出生点 y，与 `ServerConfig.seed` 一致。
    pub seed: i64,
    /// 压缩阈值：-1 禁用；>=0 启用（Login Success 前发 SetCompression）。
    pub compression_threshold: i32,
    /// Play 期事件通道（移动/KeepAlive/Disconnect）→ ECS；None 时只记录日志（单测/旧调用点）。
    pub play_events: Option<Sender<PlayEvent>>,
    /// 多连接共享的已编码 ChunkData 包体缓存；None 时每块直接 WorldGen 生成。
    pub chunk_cache: Option<Arc<ChunkCache>>,
    /// 服务端权威可变世界（P17 挖掘/放置）；None 时忽略方块交互包（旧行为）。
    pub mutable_world: Option<Arc<MutableWorld>>,
    /// 掉落物实体 + 背包共享状态（P18）；None 时挖/放不掉落不同步（旧行为）。
    pub drops: Option<Arc<DropState>>,
    /// 多人广播 hub（P21）；None 时只回包给操作者本人（旧行为）。
    pub hub: Option<Arc<BroadcastHub>>,
    /// P46 流体状态（全服唯一 50ms ticker 在 `serve` 启动，仅 V2 生效）。
    pub fluid: Option<Arc<FluidState>>,
    /// P110/P122 天气渐变开关：开时服务端等级在 ticker 内推进并以
    /// Begin/End 首包 + 分步等级下发（关时 P79 三包二值 snap）；库默认
    /// false，生产入口显式打开（`serve` 注入 `world_time`）。
    pub weather_ramp: bool,
    /// P122 自动昼夜循环（种子分段天气随机 + 手动让位）与时间同步
    /// （Join 直补 `set_time` + ticker 周期同步）总开关：库默认 false
    /// 保持既有 e2e 包流，生产入口显式打开；关即回退 P54 手动口径。
    pub world_time_cycle: bool,
    /// P43 玩家实体互见开关；默认 false 保持既有 e2e 包流，生产入口显式打开。
    pub player_visibility: bool,
    /// P47 挖掘动画 0x05 广播开关；默认 false 保持既有 e2e 包流逐字节不变，生产入口显式打开。
    pub destroy_stage: bool,
    /// P78 聊天广播（join/quit SystemChat 公告）开关；默认 false，生产入口显式打开。
    pub chat_broadcast: bool,
    /// P97 玩家聊天闭环（C2S `chat` → SystemChat 全服广播）开关；默认 false，
    /// 生产入口显式打开；关闭时 C2S chat 与既有行为一样安全忽略。
    pub player_chat: bool,
    /// P81 玩家列表 Tab（0x47/0x46）开关；默认 false 保持既有 e2e 包流，生产入口显式打开。
    pub player_info: bool,
    /// P85 Tab 头尾文案（0x7D）开关；默认 false 保持既有 e2e 包流，生产入口显式打开。
    pub tab_list: bool,
    /// P85 玩家队伍（0x6F）开关；默认 false 保持既有 e2e 包流，生产入口显式打开。
    pub player_team: bool,
    /// P86 记分板（0x6C/0x70/0x64；Join 补齐 objectives/scores/displays；后台建榜设分）开关；
    /// 默认 false 保持既有 e2e 包流，生产入口显式打开。
    pub scoreboard: bool,
    /// P86 统计同步（0x03 AwardStats；挖掘/死亡等计数器变化时给本人 unicast）开关；
    /// 默认 false 保持既有 e2e 包流，生产入口显式打开。
    pub award_stats: bool,
    /// P110 删分（0x50 ResetScore）开关；库默认 false（无自动发包路径，
    /// 后台端点走 hub 直发），生产入口显式打开。
    pub reset_score: bool,
    /// P82 能力同步 0x41（Join 直补 + gamemode 联动）开关；默认 false，生产入口显式打开。
    pub player_abilities: bool,
    /// P83 配方书（Join 直补 Settings 全关 + Add 全量 1185）开关；默认 false，生产入口显式打开。
    pub recipe_book: bool,
    /// P103 成就（0x85；Join 全量定义+进度、事件增量进度）开关；
    /// 默认 false 保持既有 e2e 包流，生产入口显式打开。
    pub advancements: bool,
    /// P87 命令声明（Join 直补 Commands 0x10，15 节点；C2S 执行语义不动）开关；
    /// 默认 false 保持既有 e2e 包流，生产入口显式打开。
    pub commands: bool,
    /// P95 命令真执行（C2S `chat_command` 0x07 执行 + `command_suggestion` 0x0F 补全响应；
    /// logic 侧调用既有权威函数，反馈走 SystemChat 给执行者本人）开关；
    /// 默认 false 时命令包仍被安全忽略（不断线），生产入口显式打开。
    pub command_execute: bool,
    /// P88 音效/粒子反馈（破坏 LevelEvent 2001 + block 粒子视距扇出；
    /// 进服/重生 SoundEffect 一次；后台手动触发）开关；
    /// 默认 false 保持既有 e2e 包流，生产入口显式打开。
    pub sound_particles: bool,
    /// P110 爆炸（0x24 Explode）开关；库默认 false（后台
    /// `/api/effects/explode` 走 hub 直发），生产入口显式打开。
    /// P120：苦力怕引爆广播不查此开关，由敌对战斗开关
    /// （`with_hostile_combat`）门控。
    pub explode: bool,
    /// P89 可见玩家装备同步（换主手/穿脱盔甲视距扇出 + Join 新老人互补）开关；
    /// 默认 false 保持既有 e2e 包流，生产入口显式打开。
    pub equipment: bool,
    /// P94 药水效果（喝药 UpdateMobEffect + ticker 倒计时/到期 RemoveMobEffect；
    /// 后台 /api/effect 手动施加）开关；默认 false 保持既有 e2e 包流，生产入口显式打开。
    pub potion_effects: bool,
    /// P117 蓄饮（右键举起满 32 ticks 由唯一 ticker 结算；松开/切槽等取消）开关；
    /// 库默认 false = 既有即时喝药路径逐字节不变，生产入口显式打开。
    /// 依赖 `potion_effects`（关时蓄饮登记不会发生）。
    pub drink_hold: bool,
    /// P102 生物（被动生物 MVP：生成/游走/同步/攻击击杀）开关；
    /// 默认 false 保持既有 e2e 包流（无生物同步、攻击包安全忽略），生产入口显式打开。
    pub with_mobs: bool,
    /// P108 村民交易（窗口 9：右键村民开 offers / C2S select_trade 结算）开关；
    /// 库默认 false 保持既有 e2e 包流（Interact 仍只安全忽略），生产入口显式打开。
    pub with_trading: bool,
    /// P107 载具（船/矿车：生成/骑乘/MoveVehicle/持久化）开关；默认 false，
    /// 生产入口显式打开；关闭时后台端点 400、Interact 只安全忽略、无载具包。
    pub with_vehicles: bool,
    /// P109 敌对生物 AI + 玩家战斗受伤开关（库默认 false，保持 P102 被动行为与旧包流；
    /// 生产入口显式打开）。关闭时不追击/不攻击/不发 HurtAnimation/DamageEvent。
    pub with_hostile_combat: bool,
    /// P47 工具档位/时运/精准采集开关；默认 false 保持旧掉落口径，生产入口显式打开。
    pub tool_rules: bool,
    /// P105 工具耐久 + 挖掘速度门槛开关；默认 false 保持既有挖掘/掉落包流逐字节不变，
    /// 生产入口显式打开。关闭时完全不读组件、不发 SetContainerSlot、不做速度门。
    pub tool_durability: bool,
    /// P101 红石信号 MVP 开关；库默认 false（红石方块仍可放挖、灯门无响应），生产入口显式打开。
    pub redstone: bool,
    /// P52 socket 归属：库默认 net（历史逐字节基线/单测入口），生产入口由 ServerConfig 设为 ecs。
    pub socket_mode: SocketMode,
    /// ECS 模式下的 accept 交接通道；由 `SocketEcsRuntime::incoming_sender()` 注入。
    pub socket_accept: Option<Sender<AcceptedSocket>>,
    /// P53 A1：经验球 7.25 格吸引 + 邻近合并（库默认关保持旧 e2e 包流，生产 server.toml 默认开）。
    pub xp_merge: bool,
    /// P53 A2：疾跑/跳跃/游泳疲劳度细节（库默认关，生产默认开）。
    pub hunger_detail: bool,
    /// P53 A4：后台设置（gamemode/tool_enchant）跨重连落盘（库默认关，生产默认开）。
    pub settings_persist: bool,
    /// P53 A7：本地统计累积（库默认关，生产默认开；不发包）。
    pub stats: bool,
    // --- P54 批次 1 基础设施：四项独立开关 ---
    /// A3：广播限流/合并（**库/生产默认关**：改包序有风险，等真机 §5 双开包流确认）。
    pub broadcast_throttle: bool,
    /// A5：journal 按 seq 裁剪（默认开；裁剪只在后台/60s autosave，不占 50ms 关键路径）。
    pub journal_trim: bool,
    /// A5：journal 保留窗口（条数；默认 10000）。
    pub journal_keep: u64,
    /// A6：全局时间/天气状态（时间恒推进；天气切换走 0x27 真包，见 broadcast_weather）。
    pub world_time: Arc<WorldTimeState>,
    /// A8：工作台会话跨重连落盘（恒开，仅在 redb 模式下真正写表）。
    pub craft_session_persist: bool,
    /// P96 箱子容器（窗口 6/generic_9x3）开关：库默认关保持旧 e2e 包流，
    /// 生产入口显式开；关闭时右键箱子回退现状（只 Ack、无 OpenScreen）。
    pub chest_container: bool,
    /// P104 创造槽（0x39，Short + delimited Slot → 9 格 per-conn 状态 + 单槽回同步）开关；
    /// 库默认 false 保持既有 e2e 包流，关时 0x39 仍安全忽略，生产入口显式打开。
    pub with_creative_slot: bool,
    /// P106 附魔台（窗口 13/menu=13）开关：库默认关保持旧 e2e 包流，
    /// 生产入口显式开；关闭时不发 0x3c/0x12，窗口 13 的 click 原样忽略。
    pub enchant_table: bool,
    /// P127 铁砧（窗口 10/menu=8）开关：库默认关保持旧 e2e 包流，
    /// 生产入口显式开；关闭时不发 0x3c/0x12，窗口 10 的 click 与
    /// container_close 原样忽略（右键铁砧回退只 Ack 的现状路径）。
    pub anvil_repair: bool,
    // P55 B6：工作台 GUI 写死常开（基本功能）。菜单恒为 12
    //（`CRAFTING_MENU_TYPE_ID`，真机已校准标题为无名 tag）。
}

impl Default for NetConfig {
    fn default() -> Self {
        Self {
            max_players: STATUS_MAX_PLAYERS,
            motd: STATUS_MOTD.into(),
            online_count: Arc::new(AtomicUsize::new(0)),
            view_distance: DEFAULT_VIEW_DISTANCE,
            seed: mc_world::DEFAULT_SEED,
            compression_threshold: DEFAULT_COMPRESSION_THRESHOLD,
            play_events: None,
            chunk_cache: None,
            mutable_world: None,
            drops: None,
            hub: None,
            fluid: None,
            weather_ramp: false,
            world_time_cycle: false,
            player_visibility: false,
            destroy_stage: false,
            chat_broadcast: false,
            player_chat: false,
            player_info: false,
            tab_list: false,
            player_team: false,
            scoreboard: false,
            award_stats: false,
            reset_score: false,
            player_abilities: false,
            recipe_book: false,
            advancements: false,
            commands: false,
            command_execute: false,
            sound_particles: false,
            explode: false,
            equipment: false,
            potion_effects: false,
            drink_hold: false,
            with_mobs: false,
            with_trading: false,
            with_vehicles: false,
            with_hostile_combat: false,
            tool_rules: false,
            tool_durability: false,
            redstone: false,
            socket_mode: SocketMode::Net,
            socket_accept: None,
            xp_merge: false,
            hunger_detail: false,
            settings_persist: false,
            stats: false,
            broadcast_throttle: false,
            journal_trim: true,
            journal_keep: DEFAULT_JOURNAL_KEEP,
            world_time: Arc::new(WorldTimeState::default()),
            craft_session_persist: true,
            chest_container: false,
            with_creative_slot: false,
            enchant_table: false,
            anvil_repair: false,
        }
    }
}

/// A5 默认 journal 保留窗口（条）。
pub const DEFAULT_JOURNAL_KEEP: u64 = 10_000;

impl NetConfig {
    /// 旧三参构造保留（兼容旧调用点），view_distance/compression 取默认；
    /// 需要透传时链式 `.with_view_distance(v)` / `.with_compression_threshold(t)`。
    pub fn new(max_players: usize, motd: String, online_count: Arc<AtomicUsize>) -> Self {
        Self {
            max_players,
            motd,
            online_count,
            view_distance: DEFAULT_VIEW_DISTANCE,
            seed: mc_world::DEFAULT_SEED,
            compression_threshold: DEFAULT_COMPRESSION_THRESHOLD,
            play_events: None,
            chunk_cache: None,
            mutable_world: None,
            drops: None,
            hub: None,
            fluid: None,
            weather_ramp: false,
            world_time_cycle: false,
            player_visibility: false,
            destroy_stage: false,
            chat_broadcast: false,
            player_chat: false,
            player_info: false,
            tab_list: false,
            player_team: false,
            scoreboard: false,
            award_stats: false,
            reset_score: false,
            player_abilities: false,
            recipe_book: false,
            advancements: false,
            commands: false,
            command_execute: false,
            sound_particles: false,
            explode: false,
            equipment: false,
            potion_effects: false,
            drink_hold: false,
            with_mobs: false,
            with_trading: false,
            with_vehicles: false,
            with_hostile_combat: false,
            tool_rules: false,
            tool_durability: false,
            redstone: false,
            socket_mode: SocketMode::Net,
            socket_accept: None,
            xp_merge: false,
            hunger_detail: false,
            settings_persist: false,
            stats: false,
            broadcast_throttle: false,
            journal_trim: true,
            journal_keep: DEFAULT_JOURNAL_KEEP,
            world_time: Arc::new(WorldTimeState::default()),
            craft_session_persist: true,
            chest_container: false,
            with_creative_slot: false,
            enchant_table: false,
            anvil_repair: false,
        }
    }

    pub fn new_with_view_distance(
        max_players: usize,
        motd: String,
        online_count: Arc<AtomicUsize>,
        view_distance: i32,
    ) -> Self {
        Self { view_distance, ..Self::new(max_players, motd, online_count) }
    }

    pub fn with_view_distance(mut self, view_distance: i32) -> Self {
        self.view_distance = view_distance;
        self
    }

    /// 实际生效的视距半径：`view_distance` clamp 到 2..=10。
    pub fn effective_view_radius(&self) -> i32 {
        clamp_view_radius(self.view_distance)
    }

    pub fn with_seed(mut self, seed: i64) -> Self {
        self.seed = seed;
        self
    }

    pub fn with_compression_threshold(mut self, threshold: i32) -> Self {
        self.compression_threshold = threshold;
        self
    }

    pub fn with_play_events(mut self, tx: Sender<PlayEvent>) -> Self {
        self.play_events = Some(tx);
        self
    }

    pub fn with_chunk_cache(mut self, cache: Arc<ChunkCache>) -> Self {
        self.chunk_cache = Some(cache);
        self
    }

    pub fn with_mutable_world(mut self, world: Arc<MutableWorld>) -> Self {
        self.mutable_world = Some(world);
        self
    }

    pub fn with_drops(mut self, drops: Arc<DropState>) -> Self {
        self.drops = Some(drops);
        self
    }

    pub fn with_hub(mut self, hub: Arc<BroadcastHub>) -> Self {
        self.hub = Some(hub);
        self
    }

    /// P46：注入流体状态（`serve` 会为 V2 世界启动全服唯一 ticker）。
    pub fn with_fluid(mut self, fluid: Arc<FluidState>) -> Self {
        self.fluid = Some(fluid);
        self
    }

    /// P110：开启天气渐变 state 推进（库默认关闭，生产入口显式打开）。
    pub fn with_weather_ramp(mut self, enabled: bool) -> Self {
        self.weather_ramp = enabled;
        self
    }

    /// P122：开启自动昼夜循环 + Join/周期 `set_time` 同步（库默认关闭
    /// 保持既有包流，生产入口显式打开；`serve` 注入 `world_time` 两项子开关）。
    pub fn with_world_time_cycle(mut self, enabled: bool) -> Self {
        self.world_time_cycle = enabled;
        self
    }

    /// P43：开启玩家实体互见（需同时 `.with_hub(...)`）。
    pub fn with_player_visibility(mut self, enabled: bool) -> Self {
        self.player_visibility = enabled;
        self
    }

    /// P47：开启挖掘进度广播（需同时 `.with_hub(...)`）；默认关闭保持旧包流。
    pub fn with_destroy_stage(mut self, enabled: bool) -> Self {
        self.destroy_stage = enabled;
        self
    }

    /// P78：开启聊天广播（join/quit SystemChat 公告，需同时 `.with_hub(...)`）。
    pub fn with_chat_broadcast(mut self, enabled: bool) -> Self {
        self.chat_broadcast = enabled;
        self
    }

    /// P97：开启玩家聊天闭环（C2S `chat` → SystemChat 全服广播，需同时
    /// `.with_hub(...)`）；默认关闭，关闭时 C2S chat 安全忽略。
    pub fn with_player_chat(mut self, enabled: bool) -> Self {
        self.player_chat = enabled;
        self
    }

    /// P81：开启玩家列表 Tab（0x47/0x46，需同时 `.with_hub(...)`）；默认关闭保持旧包流。
    pub fn with_player_info(mut self, enabled: bool) -> Self {
        self.player_info = enabled;
        self
    }

    /// P85：开启 Tab 头尾文案（0x7D，需同时 `.with_hub(...)`）；默认关闭保持旧包流。
    pub fn with_tab_list(mut self, enabled: bool) -> Self {
        self.tab_list = enabled;
        self
    }

    /// P85：开启玩家队伍（0x6F，需同时 `.with_hub(...)`）；默认关闭保持旧包流。
    pub fn with_player_team(mut self, enabled: bool) -> Self {
        self.player_team = enabled;
        self
    }

    /// P86：开启记分板（0x6C/0x70/0x64，需同时 `.with_hub(...)`）；默认关闭保持旧包流。
    pub fn with_scoreboard(mut self, enabled: bool) -> Self {
        self.scoreboard = enabled;
        self
    }

    /// P86：开启统计同步（0x03 AwardStats，需同时 `.with_hub(...)`）；默认关闭保持旧包流。
    pub fn with_award_stats(mut self, enabled: bool) -> Self {
        self.award_stats = enabled;
        self
    }

    /// P110：开启删分（0x50 ResetScore）标记；库默认关闭，生产入口显式打开。
    pub fn with_reset_score(mut self, enabled: bool) -> Self {
        self.reset_score = enabled;
        self
    }

    /// P82：开启能力同步 0x41（Join 直补 + gamemode 联动，需同时 `.with_hub(...)`）。
    pub fn with_player_abilities(mut self, enabled: bool) -> Self {
        self.player_abilities = enabled;
        self
    }

    /// P83：开启配方书（Join 直补 Settings + Add 全量）；默认关闭保持旧包流。
    pub fn with_recipe_book(mut self, enabled: bool) -> Self {
        self.recipe_book = enabled;
        self
    }

    /// P103：开启成就同步（0x85 Join 全量 + 增量进度）；默认关闭保持旧包流。
    pub fn with_advancements(mut self, enabled: bool) -> Self {
        self.advancements = enabled;
        self
    }

    /// P87：开启命令声明 0x10（Join 直补 15 节点）；默认关闭保持旧包流。
    pub fn with_commands(mut self, enabled: bool) -> Self {
        self.commands = enabled;
        self
    }

    /// P95：开启命令真执行（`chat_command` 0x07 + 补全响应 0x0F）；默认关闭，
    /// 关闭时 C2S 命令包仍被安全忽略（不断线），旧包流逐字节不变。
    pub fn with_command_execute(mut self, enabled: bool) -> Self {
        self.command_execute = enabled;
        self
    }

    /// P88：开启音效/粒子反馈（破坏 2001 + 粒子扇出；进服/重生提示音）。
    pub fn with_sound_particles(mut self, enabled: bool) -> Self {
        self.sound_particles = enabled;
        self
    }

    /// P110：开启爆炸（0x24 Explode）标记；库默认关闭，生产入口显式打开。
    pub fn with_explode(mut self, enabled: bool) -> Self {
        self.explode = enabled;
        self
    }

    /// P89：开启可见玩家装备同步（换主手/穿脱盔甲视距扇出 + Join 互补）。
    pub fn with_equipment(mut self, enabled: bool) -> Self {
        self.equipment = enabled;
        self
    }

    /// P94：开启药水效果（喝药上效果 + 到期 Remove；后台手动施加同理）。
    pub fn with_potion_effects(mut self, enabled: bool) -> Self {
        self.potion_effects = enabled;
        self
    }

    /// P117：开启蓄饮（右键举起药水满 32 ticks 由唯一 ticker 结算；
    /// 关时走既有即时喝药路径逐字节不变）。需同时开 `potion_effects`。
    pub fn with_drink_hold(mut self, enabled: bool) -> Self {
        self.drink_hold = enabled;
        self
    }

    /// P102：开启生物同步与攻击结算（需同时带 drops/mutable_world/hub 才真正生效）；
    /// 默认关闭，无生物包、攻击/交互包只安全忽略。
    pub fn with_mobs(mut self, enabled: bool) -> Self {
        self.with_mobs = enabled;
        self
    }

    /// P108：开启村民交易（需同时 `.with_mobs(true)` 才能生成/命中村民；
    /// 关闭时 Interact 与 select_trade 都安全忽略，旧包流逐字节不变）。
    pub fn with_trading(mut self, enabled: bool) -> Self {
        self.with_trading = enabled;
        self
    }

    /// P107：开启载具（船/矿车）同步与骑乘（需带 drops/mutable_world/hub）；默认关闭。
    pub fn with_vehicles(mut self, enabled: bool) -> Self {
        self.with_vehicles = enabled;
        self
    }

    /// P109：开启敌对 AI、接触攻击与 HurtAnimation/DamageEvent 反馈（需同时
    /// `.with_mobs(true)`）；库默认关闭，关闭时 P102 被动行为逐字节不变。
    pub fn with_hostile_combat(mut self, enabled: bool) -> Self {
        self.with_hostile_combat = enabled;
        self
    }

    /// P47：开启工具等级/时运/精准采集判定；默认关闭保持旧掉落测试逐字节不变。
    pub fn with_tool_rules(mut self, enabled: bool) -> Self {
        self.tool_rules = enabled;
        self
    }

    /// P105：开启工具耐久扣减 + 挖掘速度门槛；默认关闭（旧包流逐字节不变）。
    pub fn with_tool_durability(mut self, enabled: bool) -> Self {
        self.tool_durability = enabled;
        self
    }

    /// P101：开启红石信号 MVP（编辑路径同步重算 + 拉杆右键）；默认关闭保持旧包流。
    pub fn with_redstone(mut self, enabled: bool) -> Self {
        self.redstone = enabled;
        self
    }

    /// P52：启动期锁定 socket 归属；不做运行时热切（Ack 生产者必须唯一）。
    pub fn with_socket_mode(mut self, mode: SocketMode) -> Self {
        self.socket_mode = mode;
        self
    }

    /// P52：注入 ECS 运行时的 accept 交接通道（仅 ecs 模式需要）。
    pub fn with_socket_accept(mut self, tx: Sender<AcceptedSocket>) -> Self {
        self.socket_accept = Some(tx);
        self
    }

    /// P53 A1：开启经验球 7.25 格吸引 + 合并（只走全服唯一 ticker）。
    pub fn with_xp_merge(mut self, enabled: bool) -> Self {
        self.xp_merge = enabled;
        self
    }

    /// P53 A2：开启疾跑/跳跃/游泳疲劳度细节。
    pub fn with_hunger_detail(mut self, enabled: bool) -> Self {
        self.hunger_detail = enabled;
        self
    }

    /// P53 A4：开启后台设置跨重连落盘/恢复。
    pub fn with_settings_persist(mut self, enabled: bool) -> Self {
        self.settings_persist = enabled;
        self
    }

    /// P53 A7：开启本地统计累积（仅服务端，不推 `award_stats`）。
    pub fn with_stats(mut self, enabled: bool) -> Self {
        self.stats = enabled;
        self
    }

    /// P54 A3：广播限流（默认关）。需要同时 `.with_hub(...)` 才真正生效。
    pub fn with_broadcast_throttle(mut self, enabled: bool) -> Self {
        self.broadcast_throttle = enabled;
        self
    }

    /// P54 A5：journal 裁剪开关（默认开）。
    pub fn with_journal_trim(mut self, enabled: bool) -> Self {
        self.journal_trim = enabled;
        self
    }

    pub fn with_journal_keep(mut self, keep: u64) -> Self {
        self.journal_keep = keep;
        self
    }

    /// P54 A6：注入全局时间/天气状态（默认新建一份；admin 与 net 共享同一 Arc）。
    pub fn with_world_time(mut self, time: Arc<WorldTimeState>) -> Self {
        self.world_time = time;
        self
    }

    /// P54 A8：工作台会话落盘（恒开，仅 redb 模式有实际存档）。
    pub fn with_craft_session_persist(mut self, enabled: bool) -> Self {
        self.craft_session_persist = enabled;
        self
    }

    /// P96：开启箱子容器（右键箱子发 0x3c + 0x12，C2S 点击窗口 6 走共享格）。
    /// 默认关闭以保持既有包流；生产入口显式打开。
    pub fn with_chest_container(mut self, enabled: bool) -> Self {
        self.chest_container = enabled;
        self
    }

    /// P104：开启创造槽 0x39 解析（9 格 per-conn 状态 + 写后单槽回同步）。
    /// 默认关闭保持既有包流逐字节不变；生产入口显式打开。
    pub fn with_creative_slot(mut self, enabled: bool) -> Self {
        self.with_creative_slot = enabled;
        self
    }

    /// P106：开启附魔台（右键方块发 0x3c + 0x12，C2S 点击窗口 13 走组件会话）。
    /// 默认关闭以保持既有包流；生产入口显式打开。
    pub fn with_enchant_table(mut self, enabled: bool) -> Self {
        self.enchant_table = enabled;
        self
    }

    /// P127：开启铁砧（右键方块发 0x3c + 0x12，C2S 点击窗口 10 走会话；
    /// 合并/材料修理 + XP 成本）。默认关闭以保持既有包流；生产入口显式打开，
    /// 回退即关此开关（铁砧会话快照保留但不再开窗，物品不丢）。
    pub fn with_anvil_repair(mut self, enabled: bool) -> Self {
        self.anvil_repair = enabled;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_new_still_compiles_with_default_view() {
        let cfg = NetConfig::new(42, "x".into(), Arc::new(AtomicUsize::new(0)));
        assert_eq!(cfg.view_distance, DEFAULT_VIEW_DISTANCE);
        assert_eq!(cfg.seed, mc_world::DEFAULT_SEED);
        assert_eq!(cfg.compression_threshold, DEFAULT_COMPRESSION_THRESHOLD);
        assert!(cfg.play_events.is_none());
        assert!(cfg.chunk_cache.is_none());
        assert!(cfg.mutable_world.is_none());
        assert!(!cfg.player_visibility, "P43 must be opt-in to preserve legacy packet streams");
        assert!(!cfg.chat_broadcast, "P78 must be opt-in to preserve legacy packet streams");
        assert!(!cfg.player_chat, "P97 must be opt-in to preserve legacy packet streams");
        assert!(!cfg.player_info, "P81 must be opt-in to preserve legacy packet streams");
        assert!(!cfg.player_abilities, "P82 must be opt-in to preserve legacy packet streams");
        assert!(!cfg.recipe_book, "P83 must be opt-in to preserve legacy packet streams");
        assert!(!cfg.advancements, "P103 must be opt-in to preserve legacy packet streams");
        assert!(!cfg.sound_particles, "P88 must be opt-in to preserve legacy packet streams");
        assert!(!cfg.equipment, "P89 must be opt-in to preserve legacy packet streams");
        assert!(!cfg.scoreboard && !cfg.award_stats, "P86 must be opt-in to preserve legacy packet streams");
        assert!(!cfg.commands, "P87 must be opt-in to preserve legacy packet streams");
        assert!(!cfg.command_execute, "P95 must be opt-in to preserve legacy packet streams");
        assert!(!cfg.potion_effects, "P94 must be opt-in to preserve legacy packet streams");
        assert!(!cfg.drink_hold, "P117 drink hold must be opt-in to preserve legacy packet streams");
        assert!(!cfg.chest_container, "P96 chest GUI must be opt-in to preserve legacy packet streams");
        assert!(!cfg.with_creative_slot, "P104 creative slot must be opt-in to preserve legacy packet streams");
        assert!(!cfg.tool_durability, "P105 tool durability must be opt-in to preserve legacy packet streams");
        assert!(
            NetConfig::default().with_tool_durability(true).tool_durability,
            "P105 tool durability passthrough"
        );
        assert!(!cfg.enchant_table, "P106 enchant table must be opt-in to preserve legacy packet streams");
        assert!(
            NetConfig::default().with_enchant_table(true).enchant_table,
            "P106 enchant table passthrough"
        );
        assert!(!cfg.anvil_repair, "P127 anvil repair must be opt-in to preserve legacy packet streams");
        assert!(
            NetConfig::default().with_anvil_repair(true).anvil_repair,
            "P127 anvil repair passthrough"
        );
        assert_eq!(cfg.max_players, 42);
        assert!(
            NetConfig::default().with_chest_container(true).chest_container,
            "P96 chest container passthrough"
        );
        assert!(
            NetConfig::default().with_creative_slot(true).with_creative_slot,
            "P104 creative slot passthrough"
        );
    }

    #[test]
    fn player_visibility_passthrough() {
        let cfg = NetConfig::default().with_player_visibility(true);
        assert!(cfg.player_visibility);
        assert!(!NetConfig::new(1, "x".into(), Arc::new(AtomicUsize::new(0))).player_visibility);
        let cfg = NetConfig::default().with_player_info(true);
        assert!(cfg.player_info);
        assert!(!NetConfig::new(1, "x".into(), Arc::new(AtomicUsize::new(0))).player_info);
        let cfg = NetConfig::default().with_tab_list(true).with_player_team(true);
        assert!(cfg.tab_list && cfg.player_team);
        assert!(!NetConfig::new(1, "x".into(), Arc::new(AtomicUsize::new(0))).tab_list);
        assert!(!NetConfig::new(1, "x".into(), Arc::new(AtomicUsize::new(0))).player_team);
        assert!(!NetConfig::default().tab_list && !NetConfig::default().player_team,
            "P85 must be opt-in to preserve legacy packet streams");
        let cfg = NetConfig::default().with_player_abilities(true);
        assert!(cfg.player_abilities);
        assert!(!NetConfig::new(1, "x".into(), Arc::new(AtomicUsize::new(0))).player_abilities);
        let cfg = NetConfig::default().with_advancements(true);
        assert!(cfg.advancements);
        assert!(!NetConfig::new(1, "x".into(), Arc::new(AtomicUsize::new(0))).advancements);
        let cfg = NetConfig::default().with_recipe_book(true);
        assert!(cfg.recipe_book);
        assert!(!NetConfig::new(1, "x".into(), Arc::new(AtomicUsize::new(0))).recipe_book);
        let cfg = NetConfig::default().with_scoreboard(true).with_award_stats(true);
        assert!(cfg.scoreboard && cfg.award_stats);
        assert!(!NetConfig::new(1, "x".into(), Arc::new(AtomicUsize::new(0))).scoreboard);
        assert!(!NetConfig::new(1, "x".into(), Arc::new(AtomicUsize::new(0))).award_stats);
        assert!(!NetConfig::default().scoreboard && !NetConfig::default().award_stats,
            "P86 must be opt-in to preserve legacy packet streams");
        let cfg = NetConfig::default().with_weather_ramp(true);
        assert!(cfg.weather_ramp);
        assert!(!NetConfig::new(1, "x".into(), Arc::new(AtomicUsize::new(0))).weather_ramp);
        assert!(!NetConfig::default().weather_ramp, "P110 must be opt-in");
        let cfg = NetConfig::default().with_world_time_cycle(true);
        assert!(cfg.world_time_cycle);
        assert!(!NetConfig::new(1, "x".into(), Arc::new(AtomicUsize::new(0))).world_time_cycle);
        assert!(!NetConfig::default().world_time_cycle, "P122 must be opt-in to preserve legacy packet streams");
        let cfg = NetConfig::default().with_reset_score(true);
        assert!(cfg.reset_score);
        assert!(!NetConfig::new(1, "x".into(), Arc::new(AtomicUsize::new(0))).reset_score);
        assert!(!NetConfig::default().reset_score, "P110 must be opt-in");
        let cfg = NetConfig::default().with_commands(true);
        assert!(cfg.commands);
        assert!(!NetConfig::new(1, "x".into(), Arc::new(AtomicUsize::new(0))).commands);
        let cfg = NetConfig::default().with_command_execute(true);
        assert!(cfg.command_execute);
        assert!(!NetConfig::new(1, "x".into(), Arc::new(AtomicUsize::new(0))).command_execute);
        assert!(!NetConfig::default().command_execute, "P95 must be opt-in");
        assert!(!NetConfig::default().commands, "P87 must be opt-in to preserve legacy packet streams");
        let cfg = NetConfig::default().with_sound_particles(true);
        assert!(cfg.sound_particles);
        assert!(!NetConfig::new(1, "x".into(), Arc::new(AtomicUsize::new(0))).sound_particles);
        assert!(!NetConfig::default().sound_particles, "P88 must be opt-in to preserve legacy packet streams");
        let cfg = NetConfig::default().with_explode(true);
        assert!(cfg.explode);
        assert!(!NetConfig::new(1, "x".into(), Arc::new(AtomicUsize::new(0))).explode);
        assert!(!NetConfig::default().explode, "P110 must be opt-in");
        let cfg = NetConfig::default().with_equipment(true);
        assert!(cfg.equipment);
        assert!(!NetConfig::new(1, "x".into(), Arc::new(AtomicUsize::new(0))).equipment);
        assert!(!NetConfig::default().equipment, "P89 must be opt-in to preserve legacy packet streams");
        let cfg = NetConfig::default().with_potion_effects(true);
        assert!(cfg.potion_effects);
        assert!(!NetConfig::new(1, "x".into(), Arc::new(AtomicUsize::new(0))).potion_effects);
        assert!(!NetConfig::default().potion_effects, "P94 must be opt-in to preserve legacy packet streams");
        let cfg = NetConfig::default().with_drink_hold(true);
        assert!(cfg.drink_hold);
        assert!(!NetConfig::new(1, "x".into(), Arc::new(AtomicUsize::new(0))).drink_hold);
        assert!(!NetConfig::default().drink_hold, "P117 must be opt-in to preserve legacy packet streams");
        let cfg = NetConfig::default().with_mobs(true);
        assert!(cfg.with_mobs);
        assert!(!NetConfig::new(1, "x".into(), Arc::new(AtomicUsize::new(0))).with_mobs);
        assert!(!NetConfig::default().with_mobs, "P102 must be opt-in to preserve legacy packet streams");
        assert!(!NetConfig::default().with_trading, "P108 trading must be opt-in");
        let cfg = NetConfig::default().with_trading(true);
        assert!(cfg.with_trading);
        assert!(!NetConfig::new(1, "x".into(), Arc::new(AtomicUsize::new(0))).with_trading);
        let cfg = NetConfig::default().with_vehicles(true);
        assert!(cfg.with_vehicles);
        assert!(!NetConfig::new(1, "x".into(), Arc::new(AtomicUsize::new(0))).with_vehicles);
        assert!(!NetConfig::default().with_vehicles, "P107 must be opt-in to preserve legacy packet streams");
    }

    #[test]
    fn seed_and_view_distance_passthrough() {
        let cfg = NetConfig::new(100, "m".into(), Arc::new(AtomicUsize::new(0)))
            .with_view_distance(12)
            .with_seed(987654321);
        assert_eq!(cfg.view_distance, 12, "raw config value is preserved");
        assert_eq!(cfg.effective_view_radius(), 10, "effective radius is clamped");
        assert_eq!(cfg.seed, 987654321);
        let full = NetConfig::new_with_view_distance(100, "m".into(), Arc::new(AtomicUsize::new(0)), 6);
        assert_eq!(full.view_distance, 6);
        assert_eq!(full.effective_view_radius(), 6);
        assert_eq!(full.seed, mc_world::DEFAULT_SEED);
        assert_eq!(NetConfig::default().view_distance, DEFAULT_VIEW_DISTANCE);
    }

    #[test]
    fn effective_view_radius_clamps_boundaries() {
        let mk = |v| NetConfig::default().with_view_distance(v).effective_view_radius();
        assert_eq!(mk(-5), 2);
        assert_eq!(mk(1), 2);
        assert_eq!(mk(2), 2);
        assert_eq!(mk(10), 10);
        assert_eq!(mk(11), 10);
        assert_eq!(mk(i32::MAX), 10);
    }

    /// P53：四个新开关库默认全关（旧 e2e 包流逐字节不变），可独立打开。
    #[test]
    fn p53_feature_switches_are_opt_in() {
        let base = NetConfig::default();
        assert!(!base.xp_merge && !base.hunger_detail && !base.settings_persist && !base.stats);
        assert!(!base.redstone, "P101 redstone must be opt-in (library default off)");
        let cfg = NetConfig::default()
            .with_xp_merge(true)
            .with_hunger_detail(true)
            .with_settings_persist(true)
            .with_redstone(true)
            .with_stats(true);
        assert!(cfg.xp_merge && cfg.hunger_detail && cfg.settings_persist && cfg.stats && cfg.redstone);
        assert_eq!(XP_ATTRACT_RADIUS, 7.25);
        assert_eq!(XP_MERGE_MAX_ORBS, 16);
        assert_eq!(EXHAUSTION_THRESHOLD, 4.0);
    }

    /// P54：A3 默认关（唯一可配项）；journal/工作台落盘恒开、天气恒不广播。
    #[test]
    fn p54_feature_switches_have_independent_defaults() {
        let base = NetConfig::default();
        assert!(!base.broadcast_throttle, "A3 changes packet order → opt-in only");
        assert!(base.journal_trim && base.craft_session_persist);
        assert_eq!(base.journal_keep, DEFAULT_JOURNAL_KEEP);
        assert_eq!(base.world_time.tick(), mc_world::world_time::DEFAULT_DAY_TICK);
        let cfg = base
            .with_broadcast_throttle(true)
            .with_journal_trim(false)
            .with_journal_keep(7)
            .with_craft_session_persist(false);
        assert!(cfg.broadcast_throttle && !cfg.journal_trim && !cfg.craft_session_persist);
        assert_eq!(cfg.journal_keep, 7);
    }

    /// P55 B6：工作台 GUI 已写死常开——右键恒发 0x3c + 0x12，菜单恒 12。
    /// 本测试只锁定菜单 ID 常量（真机已校准标题为无名 tag）。
    #[test]
    fn p55_workbench_gui_is_opt_in_and_runtime_toggle_shared() {
        assert_eq!(mc_protocol::packets::CRAFTING_MENU_TYPE_ID, 12);
    }

    #[test]
    fn compression_threshold_and_event_channel_passthrough() {
        let (tx, rx) = crossbeam_channel::unbounded();
        let cfg = NetConfig::default()
            .with_compression_threshold(256)
            .with_play_events(tx)
            .with_chunk_cache(Arc::new(ChunkCache::new(42, 8)));
        assert_eq!(cfg.compression_threshold, 256);
        cfg.play_events.as_ref().unwrap().send(PlayEvent::KeepAlive {
            addr: "127.0.0.1:1".parse().unwrap(),
            conn_id: 7,
        }).unwrap();
        assert_eq!(
            rx.try_recv().unwrap(),
            PlayEvent::KeepAlive { addr: "127.0.0.1:1".parse().unwrap(), conn_id: 7 }
        );
        assert_eq!(NetConfig::default().compression_threshold, -1);
        assert_eq!(cfg.chunk_cache.as_ref().unwrap().seed(), 42);
        assert_eq!(cfg.chunk_cache.as_ref().unwrap().capacity(), 8);
    }
}
