//! world_time: A6 全局时间/天气服务端状态（P54 起，P122 自动循环）。
//!
//! 现状核查（P122 动手前）：
//! - `tick` 已由全服唯一 50ms ticker 推进（`DropState::physics_tick`），
//!   但此前**从不主动同步在线玩家**：只有 `/api/time` 手动设置时直发一次
//!   `set_time 0x73`，Join 也不发时间，进服玩家用客户端本地时钟，与服务端
//!   tick 脱节（服务端夜晚、新人看到白天）。P122 补 Join 直补 + ticker 周期同步。
//! - 天气此前只有手动切换 + `duration` 到期回晴（P54/P79 二值 snap）；
//!   P110 的等级渐变只推服务端展示 state，不下发。P122 在开关开启时把
//!   等级步进真正下发到 `game_event 0x27`（见下方渐变口径）。
//!
//! 口径：
//! - `tick` 是原版 `set_time 0x73` 的 long tick（24000 = 一天），由**全服唯一**
//!   50ms 物理 ticker 推进（挂在 `DropState::physics_tick` 里，绝不随连接数倍增）。
//!   一个完整昼夜 = 24000 tick，`rem_euclid(24000)` 模运算。
//! - 自动循环（开关 `auto_cycle`，库默认关、生产开）：天气按**种子分段序列**
//!   在 ticker 内转换，不依赖真实墙钟。种子派生见 [`seed_derived_start_tick`] /
//!   [`weather_segment_weather`] / [`weather_segment_duration`]：同一 seed +
//!   同一已流逝自动 tick 数（`auto_elapsed`，手动让位期冻结），结果一致。
//! - 手动覆盖：`set_weather`（`/api/weather`、`/weather` 命令同源）在自动开启时
//!   先让位 [`MANUAL_WEATHER_HOLD_TICKS`]（无显式 `duration` 时）或显式
//!   `duration_ticks`：期间自动段剩余冻结、种子序列不消耗；到期回到被冻结的
//!   自动段天气并续算该段。关 `auto_cycle` 即回退 P54 手动/到期回晴口径。
//! - 天气等级渐变（开关 `weather_ramp`，库默认关、生产开）：状态切换时先发
//!   Begin/End（reason 1/2），随后 ticker 每 [`WEATHER_LEVEL_STEP_TICKS`] tick
//!   发一次变化了的 Rain/ThunderLevel（reason 7/8，f32），共
//!   `WEATHER_RAMP_TICKS / WEATHER_LEVEL_STEP_TICKS = 10` 步（步长 0.1）、
//!   总时长 [`WEATHER_RAMP_TICKS`]（100 tick ≈ 5s）；到达目标即停，不重发终态。
//!   开关关时仍是 P79 三包二值 snap：`[Begin/End, RainLevel, ThunderLevel]`。
//! - 时间同步（开关 `time_sync`，库默认关、生产开）：Join 直补当前
//!   `set_time(tick, advance=true)`；ticker 在周期点 / 进入夜晚 / 跨日界时
//!   全服直发 `set_time`（`advance_tick_report().time_sync_due`，发送门在
//!   `physics_tick`）。开关关时 Join 不发时间（既有包流逐字节不变）。
//! - 落盘：`tick` / `weather` 沿用既有 meta 键；P122 新增一组 meta 键保存
//!   自动循环位置（见 `store::WorldTimeCycleRecord`），重启后昼夜相位与
//!   天气段剩余连续。渐变等级不跨重启续算，恢复时按当前天气终态等级。
//! - 缺省（无 seed 构造的 `Default`）仍 = 白天(1000 tick)/晴，保持 P54 库口径；
//!   `from_store(seed)` 的新建档用种子派生起始 tick（见函数文档）。
//! - P124 gamerule（嵌在本状态的 `gamerules` 原子组，见 `gamerules` 模块）：
//!   `doDaylightCycle=false` 时 tick 相位冻结、`advance_tick_report` 不再报
//!   `time_sync_due`（ticker 不发周期 `set_time`），手动 `set_tick`（`/api/time`
//!   与 `/time` 命令）仍改相位并由调用方发 `set_time`；天气段/`manual_remaining`/
//!   渐变仍按 ticker 调用计数推进，不受此条影响（显式 `duration` 的到期回晴以
//!   世界 tick 为时钟，冻结期间不触发，恢复后照常到期）。
//!   `doWeatherCycle=false` 时自动段整体停摆（`auto_cycle` 生产开关不变）：
//!   段计数/让位剩余冻结保留；手动 `set_weather` 无 duration = 永久手动、
//!   有显式 duration = 世界 tick 到期回晴（即 `auto_cycle` 关时的 P54 口径）；
//!   重新开启本规则时把未到期的显式 duration 折算为手动让位（到期恢复自动段，
//!   与 `auto_cycle` 关→开折算同一 helper）。

use crate::store::WorldTimeCycleRecord;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};

/// 原版一天 tick 数（set_time 口径；50ms/tick → 一天 = 20 分钟真实时间）。
pub const TICKS_PER_DAY: i64 = 24_000;
/// 缺省白天时刻（客户端默认 1000 = 日出后；仅 `WorldTimeState::default()` 用）。
pub const DEFAULT_DAY_TICK: i64 = 1_000;
/// 缺省夜晚时刻。
pub const DEFAULT_NIGHT_TICK: i64 = 13_000;
/// P110/P122 渐变总时长（long tick；100 tick ≈ 5s）。等级在 ticker 内按
/// `1/WEATHER_RAMP_TICKS` 向目标推进；线上发包步长见 [`WEATHER_LEVEL_STEP_TICKS`]。
pub const WEATHER_RAMP_TICKS: i64 = 100;
/// P122 渐变发包步进 tick 数：每 10 tick（0.5s）发一次变化的等级包，
/// 全程 10 步、每步 0.1（`WEATHER_LEVEL_STEP_TICKS / WEATHER_RAMP_TICKS`）。
pub const WEATHER_LEVEL_STEP_TICKS: i64 = 10;
/// P122 ticker 周期时间同步间隔（1200 tick ≈ 60s 真实时间；24000 可整除，
/// 跨日后相位不变）。另有进入夜晚（[`DEFAULT_NIGHT_TICK`]）与跨日界（24000→0）
/// 两个相位点强制同步。
pub const TIME_SYNC_INTERVAL_TICKS: i64 = 1_200;
/// P122 手动设天气（无显式 `duration_ticks`）后自动随机让位时长：
/// 12000 tick = 半个游戏日 ≈ 10 分钟真实时间。开关位置见模块文档；
/// 关 `auto_cycle` 即恢复“手动永久、只有显式 duration 到期回晴”的旧口径。
pub const MANUAL_WEATHER_HOLD_TICKS: i64 = 12_000;

/// 种子派生起始 tick 的窗口：`0..SEED_START_TICK_SPAN`（日出到日落前，保证
/// 新建世界在白天出生；落点本身由种子哈希决定，见 [`seed_derived_start_tick`]）。
pub const SEED_START_TICK_SPAN: i64 = 12_000;

// P122 种子派生盐（splitmix64 输入盐；与世界生成 seed 本身分离，避免与
// 地形/出生点派生共用同一哈希流而互相关联）。
const SEED_SALT_START_TICK: u64 = 0xA076_1D64_78BD_642F;
const SEED_SALT_SEGMENT_WEATHER: u64 = 0xE703_7ED1_A0B4_28DB;
const SEED_SALT_SEGMENT_DURATION: u64 = 0x8EBC_6AF0_9C88_C6E3;

/// splitmix64 终结器：确定性、无外部依赖；同 (seed, salt, index) 必同输出。
fn seed_mix(seed: i64, salt: u64, index: u64) -> u64 {
    let mut z = (seed as u64) ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = z.wrapping_add(index.wrapping_mul(0xD1B5_4A32_D192_ED03));
    z ^= z >> 30;
    z = z.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z ^= z >> 27;
    z = z.wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    z
}

/// P122 种子派生起始 tick：`mix(seed, START_SALT, 0) % SEED_START_TICK_SPAN`。
/// 同一 seed 必得同一落点；新建档（meta 无 `world_time`）时使用，
/// 已有存档的 tick 优先（重启相位连续，不重掷）。
pub fn seed_derived_start_tick(seed: i64) -> i64 {
    (seed_mix(seed, SEED_SALT_START_TICK, 0) % SEED_START_TICK_SPAN as u64) as i64
}

// 天气段持续时长区间（tick）。量级参照原版天气周期：晴 12000..180000、
// 雨 12000..24000、雷 3600..15600（原版 `ServerLevel` 天气计时量级）；本服
// 取子区间缩短等待（晴上限收到 36000），具体数值待真机校准（P122 具名常量）。
/// 晴段持续区间 [tick]（≈10..30 分钟真实时间）。
pub const WEATHER_CLEAR_MIN_TICKS: i64 = 12_000;
/// 晴段持续区间上限 [tick]。
pub const WEATHER_CLEAR_MAX_TICKS: i64 = 36_000;
/// 雨段持续区间 [tick]（10..20 分钟，与原版雨量级一致）。
pub const WEATHER_RAIN_MIN_TICKS: i64 = 12_000;
pub const WEATHER_RAIN_MAX_TICKS: i64 = 24_000;
/// 雷暴段持续区间 [tick]（3..13 分钟，与原版雷量级一致）。
pub const WEATHER_THUNDER_MIN_TICKS: i64 = 3_600;
pub const WEATHER_THUNDER_MAX_TICKS: i64 = 15_600;
// 天气段选择权重（百分比，待真机校准）：晴 55% / 雨 30% / 雷 15%。
// 连续段同天气会被跳过合并（见 advance_tick_report），实际切换必为异天气。
const WEATHER_WEIGHT_CLEAR_PCT: u64 = 55;
const WEATHER_WEIGHT_RAIN_PCT: u64 = 30;

/// P122 种子派生的第 `segment_index` 段天气（`mix(seed, WEATHER_SALT, idx) % 100`
/// 落入权重区间）。第 0 段恒为晴：新建世界缺省晴天（P54 基线不变），
/// 其后从第 1 段起按种子序列；相邻同名段在 ticker 转换时跳过合并。
pub fn weather_segment_weather(seed: i64, segment_index: u64) -> Weather {
    if segment_index == 0 {
        return Weather::Clear;
    }
    let roll = seed_mix(seed, SEED_SALT_SEGMENT_WEATHER, segment_index) % 100;
    if roll < WEATHER_WEIGHT_CLEAR_PCT {
        Weather::Clear
    } else if roll < WEATHER_WEIGHT_CLEAR_PCT + WEATHER_WEIGHT_RAIN_PCT {
        Weather::Rain
    } else {
        Weather::Thunder
    }
}

/// P122 种子派生的第 `segment_index` 段持续 tick：
/// `min + mix(seed, DURATION_SALT, idx) % (max - min + 1)`，区间按天气取
/// [`WEATHER_CLEAR_MIN_TICKS`] 等常量（量级来源见常量注释，待真机校准）。
pub fn weather_segment_duration(seed: i64, segment_index: u64, weather: Weather) -> i64 {
    let (min, max) = match weather {
        Weather::Clear => (WEATHER_CLEAR_MIN_TICKS, WEATHER_CLEAR_MAX_TICKS),
        Weather::Rain => (WEATHER_RAIN_MIN_TICKS, WEATHER_RAIN_MAX_TICKS),
        Weather::Thunder => (WEATHER_THUNDER_MIN_TICKS, WEATHER_THUNDER_MAX_TICKS),
    };
    let span = (max - min + 1) as u64;
    min + (seed_mix(seed, SEED_SALT_SEGMENT_DURATION, segment_index) % span) as i64
}

/// 天气（服务端状态；数值只用于本地存档/API，不是网络包 type 值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Weather {
    #[default]
    Clear,
    Rain,
    Thunder,
}

impl Weather {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Clear => "clear",
            Self::Rain => "rain",
            Self::Thunder => "thunder",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "clear" | "sunny" | "晴" | "0" => Some(Self::Clear),
            "rain" | "rainy" | "雨" | "1" => Some(Self::Rain),
            "thunder" | "thunderstorm" | "雷暴" | "2" => Some(Self::Thunder),
            _ => None,
        }
    }

    pub fn code(self) -> u8 {
        match self {
            Self::Clear => 0,
            Self::Rain => 1,
            Self::Thunder => 2,
        }
    }

    /// 存档/后台整数值 → 天气（未知值按晴，保持旧档兼容）。
    pub fn from_code(c: u8) -> Self {
        match c {
            1 => Self::Rain,
            2 => Self::Thunder,
            _ => Self::Clear,
        }
    }

    /// 该天气的等级终态 `(rain, thunder)`（渐变目标，前三包 snap 同口径）。
    pub fn level_targets(self) -> (f32, f32) {
        match self {
            Self::Clear => (0.0, 0.0),
            Self::Rain => (1.0, 0.0),
            Self::Thunder => (1.0, 1.0),
        }
    }
}

/// P122 一次等级步进发包内容：当前等级全量快照 + 相对上次已发值的变化位
/// （`physics_tick` 只发变化位为真的一侧，避免静止等级重复刷屏）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeatherLevelStep {
    pub rain: f32,
    pub thunder: f32,
    pub rain_changed: bool,
    pub thunder_changed: bool,
}

/// P122 唯一 ticker 单步报告：天气是否切换（新天气）、等级是否到发包步点、
/// 时间是否到同步点。`advance_tick() -> bool` 是其兼容封装（天气切换为真）。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WorldTickReport {
    pub weather_changed: Option<Weather>,
    pub level_step: Option<WeatherLevelStep>,
    pub time_sync_due: bool,
}

/// 全局时间/天气状态：一个进程一份，`Arc` 进 `NetConfig` 与 admin 注入口。
#[derive(Debug)]
pub struct WorldTimeState {
    tick: AtomicI64,
    weather: AtomicU64,
    /// absolut long tick；到达后天气回晴（自动关时）/ 恢复自动段（自动开时，
    /// 此时同时由 `manual_remaining` 计时，本字段只作展示/旧口径兼容）。
    weather_until: AtomicI64,
    /// 是否自动推进 tick（生产开；旧测试入口关可保持逐字节包流）。
    advance: AtomicBool,
    /// P110/P122：是否推进并下发渐变等级（库默认关；生产从 NetConfig 注入开）。
    weather_ramp: AtomicBool,
    /// 渐变中的雨量/雷量（f32 位模式存原子；渐变开时即线上等级，亦供后台展示）。
    rain_level: AtomicU32,
    thunder_level: AtomicU32,
    // --- P122 自动循环状态（开关关时全部冻结，旧行为逐字节不变） ---
    seed: AtomicI64,
    /// 自动循环开关（库默认关，生产 `serve` 从 NetConfig 注入）。
    auto_cycle: AtomicBool,
    /// Join/周期 `set_time` 同步开关（库默认关，生产随自动循环注入）。
    time_sync: AtomicBool,
    /// 已流逝自动 tick 数（手动让位期冻结；同 seed+同此值必同天气段）。
    elapsed: AtomicI64,
    segment_index: AtomicU64,
    segment_weather: AtomicU64,
    segment_remaining: AtomicI64,
    /// 手动让位剩余 tick（>0 时自动段冻结；0 = 自动段正在计时）。
    manual_remaining: AtomicI64,
    /// 上次天气目标切换以来的 tick 数（渐变步点计数，切换时清零）。
    ramp_elapsed: AtomicI64,
    /// 本次渐变起始等级（位模式；切换/开启渐变时捕获，等级按起止插值，
    /// 避免逐 tick 累计 f32 误差多出一个终态碎步）。
    ramp_from_rain: AtomicU32,
    ramp_from_thunder: AtomicU32,
    /// 上次已下发的等级（位模式；step 只发相对此值的变化位）。
    emitted_rain: AtomicU32,
    emitted_thunder: AtomicU32,
    /// P124 gamerule 原子组（4 条真系统；随既有共享 `Arc` 全服一份，
    /// `from_store` 经 meta 四键组恢复，缺键回原版缺省）。
    gamerules: crate::gamerules::GameRulesState,
}

impl Default for WorldTimeState {
    fn default() -> Self {
        // 无 seed 的库缺省口径（P54）：白天 1000/晴；种子取 0 初始化第 0 段，
        // 之后若开启自动循环，序列由 seed 0 确定性派生（生产走 from_store）。
        Self {
            tick: AtomicI64::new(DEFAULT_DAY_TICK),
            weather: AtomicU64::new(Weather::Clear.code() as u64),
            weather_until: AtomicI64::new(0),
            advance: AtomicBool::new(true),
            weather_ramp: AtomicBool::new(false),
            rain_level: AtomicU32::new(0.0f32.to_bits()),
            thunder_level: AtomicU32::new(0.0f32.to_bits()),
            seed: AtomicI64::new(0),
            auto_cycle: AtomicBool::new(false),
            time_sync: AtomicBool::new(false),
            elapsed: AtomicI64::new(0),
            segment_index: AtomicU64::new(0),
            segment_weather: AtomicU64::new(Weather::Clear.code() as u64),
            segment_remaining: AtomicI64::new(weather_segment_duration(0, 0, Weather::Clear)),
            manual_remaining: AtomicI64::new(0),
            ramp_elapsed: AtomicI64::new(WEATHER_RAMP_TICKS),
            ramp_from_rain: AtomicU32::new(0.0f32.to_bits()),
            ramp_from_thunder: AtomicU32::new(0.0f32.to_bits()),
            emitted_rain: AtomicU32::new(0.0f32.to_bits()),
            emitted_thunder: AtomicU32::new(0.0f32.to_bits()),
            gamerules: crate::gamerules::GameRulesState::default(),
        }
    }
}

impl WorldTimeState {
    /// P122：按种子新建（起始 tick 种子派生、第 0 段恒晴）。
    pub fn from_seed(seed: i64) -> Self {
        let me = Self::default();
        me.seed.store(seed, Ordering::Relaxed);
        me.tick.store(seed_derived_start_tick(seed), Ordering::Relaxed);
        me.reset_cycle_to_segment0();
        me
    }

    fn reset_cycle_to_segment0(&self) {
        let seed = self.seed.load(Ordering::Relaxed);
        self.segment_index.store(0, Ordering::Relaxed);
        self.segment_weather.store(Weather::Clear.code() as u64, Ordering::Relaxed);
        self.segment_remaining.store(weather_segment_duration(seed, 0, Weather::Clear), Ordering::Relaxed);
        self.elapsed.store(0, Ordering::Relaxed);
        self.manual_remaining.store(0, Ordering::Relaxed);
        self.weather_until.store(0, Ordering::Relaxed);
    }

    /// 从存档恢复：`world_time`/`weather` 已有键优先（相位连续）；P122 循环键
    /// （`world_cycle`）齐全时一并恢复自动段位置。旧档缺循环键时按第 0 段以
    /// 当前存档天气初始化（`elapsed=0`，此后序列由 seed 确定性派生）。
    pub fn from_store(store: Option<&crate::store::WorldStore>, seed: i64) -> Self {
        let me = Self::from_seed(seed);
        let Some(store) = store else { return me };
        if let Some(v) = store.world_time().ok().flatten() {
            me.tick.store(v.rem_euclid(TICKS_PER_DAY), Ordering::Relaxed);
        }
        if let Some(v) = store.weather().ok().flatten() {
            me.weather.store(Weather::from_code(v).code() as u64, Ordering::Relaxed);
        }
        match store.world_cycle().ok().flatten() {
            Some(cycle) => {
                me.elapsed.store(cycle.elapsed.max(0), Ordering::Relaxed);
                me.segment_index.store(cycle.segment_index, Ordering::Relaxed);
                me.segment_weather.store(Weather::from_code(cycle.segment_weather).code() as u64, Ordering::Relaxed);
                let remaining = if cycle.segment_remaining > 0 {
                    cycle.segment_remaining
                } else {
                    weather_segment_duration(seed, cycle.segment_index, me.segment_weather())
                };
                me.segment_remaining.store(remaining, Ordering::Relaxed);
                me.manual_remaining.store(cycle.manual_remaining.max(0), Ordering::Relaxed);
                me.weather_until.store(cycle.weather_until.rem_euclid(TICKS_PER_DAY), Ordering::Relaxed);
                if cycle.weather_until <= 0 {
                    me.weather_until.store(0, Ordering::Relaxed);
                }
            }
            None => {
                // 旧档/新建档：当前天气即第 0 段天气，段长按该天气种子派生。
                let w = me.weather();
                me.segment_weather.store(w.code() as u64, Ordering::Relaxed);
                me.segment_remaining.store(weather_segment_duration(seed, 0, w), Ordering::Relaxed);
            }
        }
        // P124：gamerule 四键组恢复（旧库缺键整组/逐条回原版缺省；读失败回缺省，
        // 与 tick/weather 既有 `.ok()` 兼容口径一致）。
        if let Ok(values) = store.gamerules() {
            me.gamerules.set_values(values);
        }
        // 渐变不跨重启续算：等级按当前天气终态恢复（已下发值同口径）。
        let (rain, thunder) = me.weather().level_targets();
        me.rain_level.store(rain.to_bits(), Ordering::Relaxed);
        me.thunder_level.store(thunder.to_bits(), Ordering::Relaxed);
        me.emitted_rain.store(rain.to_bits(), Ordering::Relaxed);
        me.emitted_thunder.store(thunder.to_bits(), Ordering::Relaxed);
        me.ramp_from_rain.store(rain.to_bits(), Ordering::Relaxed);
        me.ramp_from_thunder.store(thunder.to_bits(), Ordering::Relaxed);
        me.ramp_elapsed.store(WEATHER_RAMP_TICKS, Ordering::Relaxed);
        me
    }

    pub fn seed(&self) -> i64 {
        self.seed.load(Ordering::Relaxed)
    }

    pub fn tick(&self) -> i64 {
        self.tick.load(Ordering::Relaxed)
    }

    pub fn set_tick(&self, tick: i64) {
        // 手动跳时间只改昼夜相位：天气段剩余与 elapsed 不动（同 seed+elapsed
        // 的天气序列不受手动时间跳变影响）；同步由调用方直发 set_time。
        self.tick.store(tick.rem_euclid(TICKS_PER_DAY), Ordering::Relaxed);
    }

    /// 唯一 50ms ticker 调用：推进 long tick、天气计时与等级步进。
    /// 返回 `true` 表示天气发生了切换（兼容封装，见 [`Self::advance_tick_report`]）。
    pub fn advance_tick(&self) -> bool {
        self.advance_tick_report().weather_changed.is_some()
    }

    /// P122 ticker 单步：推进 tick 后依次处理手动让位 / 自动段 / 到期回晴，
    /// 最后推进渐变等级。调用方（`physics_tick`）按报告发 Begin/等级步/set_time；
    /// 同步与渐变的发送门控在调用方按本状态开关判断。P124：`doDaylightCycle`
    /// 关时本步不自增相位、不报 `time_sync_due`；`doWeatherCycle` 关时走到期
    /// 回晴分支且不推进自动段（见模块头）。
    pub fn advance_tick_report(&self) -> WorldTickReport {
        if !self.advance.load(Ordering::Relaxed) {
            return WorldTickReport::default();
        }
        // P124 doDaylightCycle：关时相位冻结（不自增、不报同步点），但天气段/
        // 让位/渐变仍按本次调用计数推进（见模块头口径）；开时与 P122 逐字节一致。
        let daylight_on = self.gamerules.do_daylight_cycle();
        let prev_tick = self.tick.load(Ordering::Relaxed);
        let tick_now = if daylight_on {
            self.tick.fetch_add(1, Ordering::Relaxed);
            let t = self.tick.load(Ordering::Relaxed);
            if t >= TICKS_PER_DAY {
                self.tick.store(t.rem_euclid(TICKS_PER_DAY), Ordering::Relaxed);
            }
            self.tick.load(Ordering::Relaxed)
        } else {
            prev_tick
        };
        let time_sync_due = daylight_on
            && (tick_now % TIME_SYNC_INTERVAL_TICKS == 0
                || (prev_tick == DEFAULT_NIGHT_TICK - 1 && tick_now == DEFAULT_NIGHT_TICK)
                || (prev_tick == TICKS_PER_DAY - 1 && tick_now == 0));

        let mut weather_changed: Option<Weather> = None;
        // P124 doWeatherCycle：自动段须生产 `auto_cycle` 与本规则同开才推进；
        // 任一关都走下方 P54 到期回晴分支（段计数/让位剩余不被本分支触碰，冻结保留）。
        if self.auto_cycle.load(Ordering::Relaxed) && self.gamerules.do_weather_cycle() {
            let manual = self.manual_remaining.load(Ordering::Relaxed);
            if manual > 0 {
                // 手动让位：自动段剩余与 elapsed 冻结，只数让位剩余。
                let left = manual - 1;
                self.manual_remaining.store(left, Ordering::Relaxed);
                if left == 0 {
                    self.weather_until.store(0, Ordering::Relaxed);
                    let target = self.segment_weather();
                    if target != self.weather() {
                        self.weather.store(target.code() as u64, Ordering::Relaxed);
                        weather_changed = Some(target);
                        self.reset_ramp_tracking();
                    }
                }
            } else {
                self.elapsed.fetch_add(1, Ordering::Relaxed);
                let left = self.segment_remaining.load(Ordering::Relaxed) - 1;
                if left <= 0 {
                    // 段到期：取下一段异天气（同名段跳过合并，避免无变化切换）。
                    let seed = self.seed.load(Ordering::Relaxed);
                    let current = self.weather();
                    let mut idx = self.segment_index.load(Ordering::Relaxed) + 1;
                    let mut next = weather_segment_weather(seed, idx);
                    while next == current {
                        idx += 1;
                        next = weather_segment_weather(seed, idx);
                    }
                    self.segment_index.store(idx, Ordering::Relaxed);
                    self.segment_weather.store(next.code() as u64, Ordering::Relaxed);
                    self.segment_remaining.store(weather_segment_duration(seed, idx, next), Ordering::Relaxed);
                    self.weather.store(next.code() as u64, Ordering::Relaxed);
                    weather_changed = Some(next);
                    self.reset_ramp_tracking();
                } else {
                    self.segment_remaining.store(left, Ordering::Relaxed);
                }
            }
        } else {
            // P54 旧口径：到期回晴（恒报切换，调用方按旧行为广播，含本已晴的边角）。
            let until = self.weather_until.load(Ordering::Relaxed);
            if until > 0 && tick_now == until {
                self.weather.store(Weather::Clear.code() as u64, Ordering::Relaxed);
                self.weather_until.store(0, Ordering::Relaxed);
                self.manual_remaining.store(0, Ordering::Relaxed);
                weather_changed = Some(Weather::Clear);
                self.reset_ramp_tracking();
            }
        }

        let level_step = self.ramp_levels();
        WorldTickReport { weather_changed, level_step, time_sync_due }
    }

    pub fn set_advance(&self, enabled: bool) {
        self.advance.store(enabled, Ordering::Relaxed);
    }

    /// P110/P122：开/关渐变推进与下发（库默认关；生产入口由 NetConfig 注入）。
    /// 开启瞬间按当前等级捕获渐变起点（此前手动 snap 的等级差由此平滑补完）。
    pub fn set_weather_ramp(&self, enabled: bool) {
        let was = self.weather_ramp.swap(enabled, Ordering::Relaxed);
        if enabled && !was {
            self.reset_ramp_tracking();
        }
    }

    pub fn weather_ramp_enabled(&self) -> bool {
        self.weather_ramp.load(Ordering::Relaxed)
    }

    /// P122：开/关自动天气循环（库默认关；生产入口由 NetConfig 注入）。
    /// 开启后 `set_weather` 的手动语义变为“让位 [`MANUAL_WEATHER_HOLD_TICKS`]
    /// 或显式 duration，到期恢复被冻结的自动段”；关闭即回 P54 手动口径。
    pub fn set_auto_cycle(&self, enabled: bool) {
        self.auto_cycle.store(enabled, Ordering::Relaxed);
        // 关→开切换时折算未到期的显式 duration（`weather_until`）为让位剩余，
        // 否则自动分支会忽略该字段、手动天气迟迟不恢复自动段。
        if enabled {
            self.fold_weather_until_into_manual_hold();
        }
    }

    pub fn auto_cycle_enabled(&self) -> bool {
        self.auto_cycle.load(Ordering::Relaxed)
    }

    /// 把未到期的显式 `duration`（`weather_until`）折算为手动让位剩余
    /// （调用方须处于“自动生效”语境：`set_auto_cycle(true)` 或
    /// `doWeatherCycle` 关→开）；已有让位剩余时不覆盖。
    fn fold_weather_until_into_manual_hold(&self) {
        if self.manual_remaining.load(Ordering::Relaxed) == 0 {
            let until = self.weather_until.load(Ordering::Relaxed);
            if until > 0 {
                let delta = (until - self.tick.load(Ordering::Relaxed)).rem_euclid(TICKS_PER_DAY);
                self.manual_remaining.store(if delta == 0 { 1 } else { delta }, Ordering::Relaxed);
            }
        }
    }

    // --- P124 gamerule 读写（命令与后台共用 `set_gamerule` 一个入口） ---

    /// 规则现值（未知规则名返回 `None`）；无锁原子读。
    pub fn gamerule(&self, rule: &str) -> Option<bool> {
        self.gamerules.get(rule)
    }

    /// 四条规则快照（后台 `GET /api/world` 展示与启动恢复共用）。
    pub fn gamerule_values(&self) -> crate::gamerules::GameRuleValues {
        self.gamerules.snapshot()
    }

    pub fn do_daylight_cycle(&self) -> bool {
        self.gamerules.do_daylight_cycle()
    }

    pub fn do_weather_cycle(&self) -> bool {
        self.gamerules.do_weather_cycle()
    }

    pub fn mob_griefing(&self) -> bool {
        self.gamerules.mob_griefing()
    }

    pub fn keep_inventory(&self) -> bool {
        self.gamerules.keep_inventory()
    }

    /// 统一设置入口：先校验（未知规则 `Ok(None)`、不写盘、不改内存），
    /// 有 store 时先落盘（失败原样返回 `Err` 且内存不变），成功后才改原子值。
    /// `doWeatherCycle` 关→开且 `auto_cycle` 开时把未到期显式 duration 折算为
    /// 手动让位（与 `set_auto_cycle` 关→开同一 helper）。
    /// 无 store（legacy）时只改内存——调用方须在响应中注明不落盘。
    pub fn set_gamerule(
        &self,
        rule: &str,
        value: bool,
        store: Option<&crate::store::WorldStore>,
    ) -> Result<Option<bool>, crate::store::StoreError> {
        if self.gamerules.get(rule).is_none() {
            return Ok(None);
        }
        if let Some(store) = store {
            store.set_gamerule(rule, value)?;
        }
        self.gamerules.set(rule, value);
        if rule == crate::gamerules::RULE_DO_WEATHER_CYCLE
            && value
            && self.auto_cycle.load(Ordering::Relaxed)
        {
            self.fold_weather_until_into_manual_hold();
        }
        Ok(Some(value))
    }

    /// P122：开/关 Join 直补与 ticker 周期 `set_time` 同步（库默认关）。
    pub fn set_time_sync(&self, enabled: bool) {
        self.time_sync.store(enabled, Ordering::Relaxed);
    }

    pub fn time_sync_enabled(&self) -> bool {
        self.time_sync.load(Ordering::Relaxed)
    }

    /// 当前自动段天气（手动让位期为被冻结的段天气；到期恢复的目标）。
    fn segment_weather(&self) -> Weather {
        Weather::from_code(self.segment_weather.load(Ordering::Relaxed) as u8)
    }

    /// 已流逝自动 tick 数（手动让位期冻结；重启经 meta 恢复）。
    pub fn auto_elapsed(&self) -> i64 {
        self.elapsed.load(Ordering::Relaxed)
    }

    pub fn weather_segment_index(&self) -> u64 {
        self.segment_index.load(Ordering::Relaxed)
    }

    pub fn weather_segment_remaining(&self) -> i64 {
        self.segment_remaining.load(Ordering::Relaxed)
    }

    /// 手动让位剩余 tick（0 = 自动段正在计时；自动关时 ticker 不计时，
    /// 仅恢复存档可能带入非零值，重新开启自动后继续让位）。
    pub fn manual_weather_remaining(&self) -> i64 {
        self.manual_remaining.load(Ordering::Relaxed)
    }

    /// 天气目标切换时复位渐变步点：等级保持当前值（尚未步进），已下发值以此为基。
    fn reset_ramp_tracking(&self) {
        self.ramp_elapsed.store(0, Ordering::Relaxed);
        let (rain, thunder) = self.weather_levels();
        self.ramp_from_rain.store(rain.to_bits(), Ordering::Relaxed);
        self.ramp_from_thunder.store(thunder.to_bits(), Ordering::Relaxed);
        self.emitted_rain.store(rain.to_bits(), Ordering::Relaxed);
        self.emitted_thunder.store(thunder.to_bits(), Ordering::Relaxed);
    }

    /// 唯一 ticker 内的等级推进：雨目标=晴 0.0 / 雨·雷 1.0，雷目标=仅雷 1.0。
    /// 每 tick 步进 `1/WEATHER_RAMP_TICKS`；每 [`WEATHER_LEVEL_STEP_TICKS`] tick
    /// 或到达终态的那一 tick 产出一个 [`WeatherLevelStep`]（须等级已开），
    /// 无变化不产出（避免终态重复发包）。
    fn ramp_levels(&self) -> Option<WeatherLevelStep> {
        if !self.weather_ramp.load(Ordering::Relaxed) {
            return None;
        }
        let elapsed = (self.ramp_elapsed.fetch_add(1, Ordering::Relaxed) + 1).min(WEATHER_RAMP_TICKS);
        self.ramp_elapsed.store(elapsed, Ordering::Relaxed);
        let w = self.weather();
        let (rain_target, thunder_target) = w.level_targets();
        // 按捕获起点插值（而非逐 tick 累加）：步值精确、终态精确收敛，
        // 全程恰 `RAMP/STEP` 个发包步，无累计误差碎步。
        let t = elapsed as f32 / WEATHER_RAMP_TICKS as f32;
        let from_rain = f32::from_bits(self.ramp_from_rain.load(Ordering::Relaxed));
        let from_thunder = f32::from_bits(self.ramp_from_thunder.load(Ordering::Relaxed));
        let rain = if elapsed >= WEATHER_RAMP_TICKS {
            rain_target
        } else {
            (from_rain + (rain_target - from_rain) * t).clamp(0.0, 1.0)
        };
        let thunder = if elapsed >= WEATHER_RAMP_TICKS {
            thunder_target
        } else {
            (from_thunder + (thunder_target - from_thunder) * t).clamp(0.0, 1.0)
        };
        self.rain_level.store(rain.to_bits(), Ordering::Relaxed);
        self.thunder_level.store(thunder.to_bits(), Ordering::Relaxed);

        let reached = elapsed >= WEATHER_RAMP_TICKS;
        if elapsed % WEATHER_LEVEL_STEP_TICKS != 0 && !reached {
            return None;
        }
        let emitted_rain = self.emitted_rain.load(Ordering::Relaxed);
        let emitted_thunder = self.emitted_thunder.load(Ordering::Relaxed);
        let rain_changed = rain.to_bits() != emitted_rain;
        let thunder_changed = thunder.to_bits() != emitted_thunder;
        if !rain_changed && !thunder_changed {
            return None;
        }
        self.emitted_rain.store(rain.to_bits(), Ordering::Relaxed);
        self.emitted_thunder.store(thunder.to_bits(), Ordering::Relaxed);
        Some(WeatherLevelStep { rain, thunder, rain_changed, thunder_changed })
    }

    /// 当前渐变等级（后台展示 + 线上发包共用同一状态；开关关时恒为旧值，
    /// 线上仍按 P79 二值 snap 由调用方决定）。
    pub fn weather_levels(&self) -> (f32, f32) {
        (
            f32::from_bits(self.rain_level.load(Ordering::Relaxed)),
            f32::from_bits(self.thunder_level.load(Ordering::Relaxed)),
        )
    }

    pub fn weather(&self) -> Weather {
        Weather::from_code(self.weather.load(Ordering::Relaxed) as u8)
    }

    /// 设置天气（手动入口，`/api/weather` 与 `/weather` 命令同源）；
    /// `duration_ticks=Some(n)` 表示 n 个 long tick 后切换（0/越界 = 无显式值）。
    /// 自动循环关（P54 口径）：到期回晴，`None` = 永久手动。
    /// 自动循环开（P122 口径）：`Some(n)` 让位 n tick、`None` 让位
    /// [`MANUAL_WEATHER_HOLD_TICKS`]，到期恢复被冻结的自动段天气并续算该段。
    /// P124：`doWeatherCycle=false` 时即使 `auto_cycle` 开也按上行 P54 口径
    /// （手动等同自动关时：无 duration 永久手动、有 duration 到期回晴），
    /// 且不产生让位剩余；重新开启规则时未到期 duration 由 `set_gamerule`
    /// 折算为让位（见模块头）。
    pub fn set_weather(&self, weather: Weather, duration_ticks: Option<i64>) {
        let old = self.weather();
        self.weather.store(weather.code() as u64, Ordering::Relaxed);
        let until = match duration_ticks {
            Some(n) if n > 0 && n < TICKS_PER_DAY => {
                (self.tick.load(Ordering::Relaxed) + n).rem_euclid(TICKS_PER_DAY)
            }
            _ => 0,
        };
        self.weather_until.store(until, Ordering::Relaxed);
        if self.auto_cycle.load(Ordering::Relaxed) && self.gamerules.do_weather_cycle() {
            let hold = match duration_ticks {
                Some(n) if n > 0 && n < TICKS_PER_DAY => n,
                _ => MANUAL_WEATHER_HOLD_TICKS,
            };
            self.manual_remaining.store(hold, Ordering::Relaxed);
        } else {
            self.manual_remaining.store(0, Ordering::Relaxed);
        }
        if weather != old {
            self.reset_ramp_tracking();
        }
    }

    pub fn weather_until(&self) -> i64 {
        self.weather_until.load(Ordering::Relaxed)
    }

    /// 存档快照（由 ticker periodic 或 API 显式调用写 meta）。
    pub fn snapshot(&self) -> (i64, u8) {
        (self.tick.load(Ordering::Relaxed), self.weather().code())
    }

    /// P122 自动循环位置快照（与 `snapshot()` 同一落盘点写入 meta 循环键组）。
    pub fn cycle_snapshot(&self) -> WorldTimeCycleRecord {
        WorldTimeCycleRecord {
            elapsed: self.elapsed.load(Ordering::Relaxed),
            segment_index: self.segment_index.load(Ordering::Relaxed),
            segment_weather: self.segment_weather().code(),
            segment_remaining: self.segment_remaining.load(Ordering::Relaxed),
            manual_remaining: self.manual_remaining.load(Ordering::Relaxed),
            weather_until: self.weather_until.load(Ordering::Relaxed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_daylight_and_clear() {
        let state = WorldTimeState::default();
        assert_eq!(state.tick(), DEFAULT_DAY_TICK);
        assert_eq!(state.weather(), Weather::Clear);
        assert_eq!(Weather::parse("thunderstorm"), Some(Weather::Thunder));
    }

    #[test]
    fn ticker_wraps_day_and_expires_weather() {
        let state = WorldTimeState::default();
        state.set_tick(TICKS_PER_DAY - 1);
        state.set_weather(Weather::Rain, Some(2));
        assert!(!state.advance_tick(), "tick 0 crosses day, weather not yet expired");
        assert_eq!(state.tick(), 0);
        assert_eq!(state.weather(), Weather::Rain);
        assert!(state.advance_tick(), "weather must expire inside the unique ticker");
        assert_eq!(state.weather(), Weather::Clear);
        assert_eq!(state.weather_until(), 0);
    }

    #[test]
    fn weather_ramp_is_opt_in_and_state_only() {
        let state = WorldTimeState::default();
        assert_eq!(state.weather_levels(), (0.0, 0.0));
        state.set_weather(Weather::Thunder, None);
        for _ in 0..WEATHER_RAMP_TICKS + 5 {
            state.advance_tick();
        }
        // 库默认关：ticker 不改等级（线上仍 P79 二值 snap）。
        assert_eq!(state.weather_levels(), (0.0, 0.0));
        // 生产注入开：100 tick 渐进到 1.0，雷量同步、雨量因雷=1.0。
        state.set_weather_ramp(true);
        let mut prev = state.weather_levels();
        for _ in 0..WEATHER_RAMP_TICKS {
            state.advance_tick();
            let now = state.weather_levels();
            assert!(now.0 >= prev.0 && now.1 >= prev.1);
            prev = now;
        }
        // f32 累计（step=0.01）用近似断言，终点由 min/max 钳到目标附近。
        let (r, t) = state.weather_levels();
        assert!((r - 1.0).abs() < 1e-5 && (t - 1.0).abs() < 1e-5, "got {r}/{t}");
        // 回晴渐降到 0.0，且过期返回 bool 语义不变（无 duration → 不返回 true）。
        state.set_weather(Weather::Clear, None);
        for _ in 0..WEATHER_RAMP_TICKS {
            state.advance_tick();
        }
        let (r, t) = state.weather_levels();
        assert!(r.abs() < 1e-5 && t.abs() < 1e-5, "down-ramp got {r}/{t}");
        // 普通雨：只推雨量，雷量保持 0。
        state.set_weather(Weather::Rain, None);
        for _ in 0..WEATHER_RAMP_TICKS {
            state.advance_tick();
        }
        let (r, t) = state.weather_levels();
        assert!((r - 1.0).abs() < 1e-5 && t == 0.0, "got {r}/{t}");
    }

    #[test]
    fn manual_advance_switch_does_not_change_state() {
        let state = WorldTimeState::default();
        state.set_advance(false);
        let t = state.tick();
        assert!(!state.advance_tick());
        assert_eq!(state.tick(), t);
    }

    /// P122：种子派生起始 tick 与分段序列（pin 值防哈希口径漂移；同 seed
    /// 同已流逝 tick 必同序列，异 seed 起始与序列不同）。
    #[test]
    fn seed_derived_start_and_segments_are_deterministic() {
        assert_eq!(seed_derived_start_tick(777), 1_662);
        assert_eq!(seed_derived_start_tick(777), seed_derived_start_tick(777));
        assert_ne!(seed_derived_start_tick(777), seed_derived_start_tick(42));
        for seed in [777i64, 42, 0, -5, 123_456_789] {
            let start = seed_derived_start_tick(seed);
            assert!((0..SEED_START_TICK_SPAN).contains(&start), "seed {seed} start {start} must be daylight");
        }
        // 第 0 段恒晴，段长在晴区间内；其余段长落入各自区间。
        assert_eq!(weather_segment_weather(777, 0), Weather::Clear);
        for idx in 0..64u64 {
            for w in [Weather::Clear, Weather::Rain, Weather::Thunder] {
                let d = weather_segment_duration(777, idx, w);
                let (min, max) = match w {
                    Weather::Clear => (WEATHER_CLEAR_MIN_TICKS, WEATHER_CLEAR_MAX_TICKS),
                    Weather::Rain => (WEATHER_RAIN_MIN_TICKS, WEATHER_RAIN_MAX_TICKS),
                    Weather::Thunder => (WEATHER_THUNDER_MIN_TICKS, WEATHER_THUNDER_MAX_TICKS),
                };
                assert!((min..=max).contains(&d), "idx {idx} {w:?} duration {d}");
            }
        }
        // 同 seed 两份状态：跑满至少 3 次切换，(elapsed, weather) 序列逐项一致，
        // 每次切换必为异天气（同名段已合并跳过）。
        let run = |seed: i64| -> Vec<(i64, Weather)> {
            let s = WorldTimeState::from_seed(seed);
            s.set_auto_cycle(true);
            let mut transitions = Vec::new();
            let mut prev = s.weather();
            for _ in 0..300_000 {
                let report = s.advance_tick_report();
                if let Some(w) = report.weather_changed {
                    assert_ne!(w, prev, "auto transition must change weather");
                    transitions.push((s.auto_elapsed(), w));
                    prev = w;
                    if transitions.len() == 3 {
                        break;
                    }
                }
            }
            transitions
        };
        let a = run(777);
        let b = run(777);
        assert_eq!(a.len(), 3);
        assert_eq!(a, b, "same seed + same elapsed must reproduce the same sequence");
        assert_eq!(a[0].0, weather_segment_duration(777, 0, Weather::Clear));
        assert_ne!(run(42), a, "different seed must not share the pinned sequence");
    }

    /// P122：时间同步点——周期整点、进入夜晚、跨日界三种到点口径。
    #[test]
    fn time_sync_due_at_period_nightfall_and_day_wrap() {
        let s = WorldTimeState::from_seed(777);
        s.set_auto_cycle(true);
        s.set_tick(TIME_SYNC_INTERVAL_TICKS - 1);
        assert!(s.advance_tick_report().time_sync_due, "periodic sync point");
        assert_eq!(s.tick(), TIME_SYNC_INTERVAL_TICKS);
        s.set_tick(DEFAULT_NIGHT_TICK - 1);
        let report = s.advance_tick_report();
        assert_eq!(s.tick(), DEFAULT_NIGHT_TICK);
        assert!(report.time_sync_due, "entering night must sync");
        s.set_tick(TICKS_PER_DAY - 1);
        let report = s.advance_tick_report();
        assert_eq!(s.tick(), 0);
        assert!(report.time_sync_due, "day wrap must sync");
        // 普通 tick 不触发同步（set_time 按点下发，不是每 tick 刷屏）。
        s.set_tick(DEFAULT_DAY_TICK + 3);
        assert!(!s.advance_tick_report().time_sync_due);
    }

    /// P122：手动覆盖让位——无 duration 让位 MANUAL_WEATHER_HOLD_TICKS，
    /// 期间自动段与 elapsed 冻结，到期恢复被冻结段并续算；显式 duration 同口径。
    #[test]
    fn manual_weather_override_pauses_auto_then_resumes_segment() {
        let s = WorldTimeState::from_seed(42);
        s.set_auto_cycle(true);
        let seg0_len = weather_segment_duration(42, 0, Weather::Clear);
        for _ in 0..100 {
            s.advance_tick_report();
        }
        assert_eq!(s.auto_elapsed(), 100);
        assert_eq!(s.weather_segment_remaining(), seg0_len - 100);

        s.set_weather(Weather::Rain, None);
        assert_eq!(s.manual_weather_remaining(), MANUAL_WEATHER_HOLD_TICKS);
        for i in 0..MANUAL_WEATHER_HOLD_TICKS - 1 {
            let report = s.advance_tick_report();
            assert!(report.weather_changed.is_none(), "hold tick {i} must not switch");
            assert_eq!(s.weather(), Weather::Rain);
        }
        assert_eq!(s.auto_elapsed(), 100, "elapsed frozen during manual hold");
        assert_eq!(s.weather_segment_remaining(), seg0_len - 100, "segment frozen during hold");
        // 最后一 tick：让位到期 → 回到被冻结段天气（晴），同 tick 报切换。
        let report = s.advance_tick_report();
        assert_eq!(report.weather_changed, Some(Weather::Clear));
        assert_eq!(s.manual_weather_remaining(), 0);
        assert_eq!(s.weather_until(), 0);
        // 续算该段剩余后切换到下一异天气段（seed 42 第 1 段 = 雷）。
        let left = s.weather_segment_remaining();
        let mut changed = None;
        for _ in 0..left {
            if let Some(w) = s.advance_tick_report().weather_changed {
                changed = Some(w);
            }
        }
        assert_eq!(changed, Some(weather_segment_weather(42, 1)));
        assert_eq!(s.weather_segment_index(), 1);

        // 显式 duration：让位 n tick 后同样恢复自动段（不清零整段）。
        let s2 = WorldTimeState::from_seed(42);
        s2.set_auto_cycle(true);
        s2.advance_tick_report();
        s2.set_weather(Weather::Thunder, Some(10));
        assert_eq!(s2.manual_weather_remaining(), 10);
        assert!(s2.weather_until() > 0);
        for _ in 0..9 {
            assert!(s2.advance_tick_report().weather_changed.is_none());
        }
        let report = s2.advance_tick_report();
        assert_eq!(report.weather_changed, Some(Weather::Clear), "expiry must resume auto segment");
        assert_eq!(s2.weather_until(), 0);

        // 自动关时回 P54 口径：None 永久手动、无让位（既有用例同样覆盖到期回晴）。
        let s3 = WorldTimeState::default();
        s3.set_weather(Weather::Rain, None);
        assert_eq!(s3.manual_weather_remaining(), 0);
        for _ in 0..50 {
            assert!(!s3.advance_tick());
        }
        assert_eq!(s3.weather(), Weather::Rain);

        // 关→开切换：自动关时设的显式 duration 在开启瞬间折算为让位剩余，
        // 到期回到自动段（seed 0 第 0 段恒晴），不被自动分支忽略。
        let s4 = WorldTimeState::default();
        s4.set_weather(Weather::Rain, Some(10));
        assert_eq!(s4.manual_weather_remaining(), 0);
        s4.set_auto_cycle(true);
        assert_eq!(s4.manual_weather_remaining(), 10);
        for _ in 0..9 {
            assert!(s4.advance_tick_report().weather_changed.is_none());
        }
        assert_eq!(s4.advance_tick_report().weather_changed, Some(Weather::Clear));
    }

    /// P122：渐变步进值序列——10 步发包（每步 +0.1）、终态只报一次、
    /// 静止侧不重复报（雨变雷时只报雷量变化）。
    #[test]
    fn weather_ramp_emits_ten_stepped_levels_without_duplicates() {
        let s = WorldTimeState::default();
        s.set_weather_ramp(true);
        s.set_weather(Weather::Thunder, None);
        let mut steps = Vec::new();
        for _ in 0..WEATHER_RAMP_TICKS + 50 {
            if let Some(step) = s.advance_tick_report().level_step {
                steps.push(step);
            }
        }
        let expected = (WEATHER_RAMP_TICKS / WEATHER_LEVEL_STEP_TICKS) as usize;
        assert_eq!(steps.len(), expected, "exactly one packet step per step interval: {steps:?}");
        for (i, step) in steps.iter().enumerate() {
            let want = (i as f32 + 1.0) * 0.1;
            assert!((step.rain - want).abs() < 1e-4, "step {i} rain {} want {want}", step.rain);
            assert!((step.thunder - want).abs() < 1e-4, "step {i} thunder {} want {want}", step.thunder);
            assert!(step.rain_changed && step.thunder_changed);
        }
        assert_eq!(steps.last().unwrap().rain, 1.0);
        assert_eq!(steps.last().unwrap().thunder, 1.0);
        // 终态后不再产步（无重复终态包）。
        for _ in 0..30 {
            assert!(s.advance_tick_report().level_step.is_none());
        }
        // 雷→雨：雨量恒 1.0 只动雷量，step 只报雷侧变化。
        s.set_weather(Weather::Rain, None);
        let mut steps = Vec::new();
        for _ in 0..WEATHER_RAMP_TICKS + 10 {
            if let Some(step) = s.advance_tick_report().level_step {
                steps.push(step);
            }
        }
        assert_eq!(steps.len(), expected);
        for step in &steps {
            assert!(!step.rain_changed && step.thunder_changed, "rain stays at target: {step:?}");
            assert_eq!(step.rain, 1.0);
        }
        assert_eq!(steps.last().unwrap().thunder, 0.0);
    }

    /// P122：重启恢复相位——tick/天气/自动段位置/让位剩余经 meta 循环键组
    /// 恢复；旧档只缺循环键时按当前天气初始化第 0 段（兼容路径）。
    #[test]
    fn restart_restores_cycle_phase_and_legacy_fallback() {
        use crate::store::WorldStore;
        let dir = std::env::temp_dir().join(format!("mc-world-time-p122-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let seed = 123;
        let store = WorldStore::open(&dir, seed).unwrap();
        let s = WorldTimeState::from_seed(seed);
        s.set_auto_cycle(true);
        for _ in 0..5_000 {
            s.advance_tick_report();
        }
        s.set_weather(Weather::Thunder, None);
        for _ in 0..100 {
            s.advance_tick_report();
        }
        let (tick, weather_code) = s.snapshot();
        let cycle = s.cycle_snapshot();
        store.set_world_time(tick).unwrap();
        store.set_weather(weather_code).unwrap();
        store.set_world_cycle(&cycle).unwrap();
        drop(store);

        let reopened_store = WorldStore::open(&dir, seed).unwrap();
        assert_eq!(reopened_store.world_cycle().unwrap(), Some(cycle));
        let restored = WorldTimeState::from_store(Some(&reopened_store), seed);
        assert_eq!(restored.tick(), tick);
        assert_eq!(restored.weather(), Weather::Thunder);
        assert_eq!(restored.auto_elapsed(), cycle.elapsed);
        assert_eq!(restored.weather_segment_index(), cycle.segment_index);
        assert_eq!(restored.weather_segment_remaining(), cycle.segment_remaining);
        assert_eq!(restored.manual_weather_remaining(), cycle.manual_remaining);
        assert_eq!(restored.cycle_snapshot(), cycle);
        // 恢复后行为连续：让位走完回到被冻结段（种子第 0 段恒晴）。
        restored.set_auto_cycle(true);
        let left = restored.manual_weather_remaining();
        let mut changed = None;
        for _ in 0..left {
            if let Some(w) = restored.advance_tick_report().weather_changed {
                changed = Some(w);
            }
        }
        assert_eq!(changed, Some(Weather::Clear));
        let _ = std::fs::remove_dir_all(&dir);

        // 旧档（只有 world_time/weather 两键）：tick/天气优先恢复，第 0 段按
        // 当前天气派生段长，此后序列仍由同 seed 确定性派生。
        let dir2 = std::env::temp_dir().join(format!("mc-world-time-p122-legacy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir2);
        let legacy = WorldStore::open(&dir2, seed).unwrap();
        legacy.set_world_time(13_000).unwrap();
        legacy.set_weather(1).unwrap();
        drop(legacy);
        let legacy_store = WorldStore::open(&dir2, seed).unwrap();
        let restored_legacy = WorldTimeState::from_store(Some(&legacy_store), seed);
        assert_eq!(restored_legacy.tick(), 13_000);
        assert_eq!(restored_legacy.weather(), Weather::Rain);
        assert_eq!(restored_legacy.auto_elapsed(), 0);
        assert_eq!(
            restored_legacy.weather_segment_remaining(),
            weather_segment_duration(seed, 0, Weather::Rain)
        );
        let _ = std::fs::remove_dir_all(&dir2);
    }

    /// P124：`doDaylightCycle=false` 相位冻结且不报同步点，天气段仍推进；
    /// 手动 `set_tick` 仍改相位；恢复后自增与同步点照常（tick 驱动，无 sleep）。
    #[test]
    fn gamerule_do_daylight_cycle_freezes_phase_but_weather_advances() {
        use crate::gamerules::RULE_DO_DAYLIGHT_CYCLE;
        let s = WorldTimeState::from_seed(42);
        s.set_auto_cycle(true);
        // 置于周期同步点前一 tick：开时下一步即报同步（基线口径）。
        s.set_tick(TIME_SYNC_INTERVAL_TICKS - 1);
        assert!(s.advance_tick_report().time_sync_due, "baseline sync point");
        assert_eq!(s.tick(), TIME_SYNC_INTERVAL_TICKS);

        assert_eq!(s.set_gamerule(RULE_DO_DAYLIGHT_CYCLE, false, None).unwrap(), Some(false));
        let frozen = s.tick();
        let seg_left = s.weather_segment_remaining();
        // 同步点/入夜点/跨日界三种点位在冻结期都不报、tick 不动。
        for preset in [TIME_SYNC_INTERVAL_TICKS - 1, DEFAULT_NIGHT_TICK - 1, TICKS_PER_DAY - 1] {
            s.set_tick(preset);
            for _ in 0..5 {
                assert!(!s.advance_tick_report().time_sync_due, "frozen tick at {preset} must not sync");
            }
            assert_eq!(s.tick(), preset % TICKS_PER_DAY, "manual set_tick still moves phase while frozen");
        }
        // 手动改相位到冻结值后：天气段仍按调用计数推进并切换（不受本条影响）。
        s.set_tick(frozen);
        let mut changed = None;
        for _ in 0..seg_left {
            let report = s.advance_tick_report();
            assert!(!report.time_sync_due);
            assert_eq!(s.tick(), frozen, "phase stays frozen while weather advances");
            if let Some(w) = report.weather_changed {
                changed = Some(w);
            }
        }
        assert_eq!(changed, Some(weather_segment_weather(42, 1)), "segment must switch under frozen daylight");
        assert!(s.auto_elapsed() > 0, "weather elapsed advances under frozen daylight");

        // 恢复默认：自增恢复，下一步到同步点照常报。
        assert_eq!(s.set_gamerule(RULE_DO_DAYLIGHT_CYCLE, true, None).unwrap(), Some(true));
        s.set_tick(TIME_SYNC_INTERVAL_TICKS - 1);
        assert!(s.advance_tick_report().time_sync_due, "restored rule must sync again");
        assert_eq!(s.tick(), TIME_SYNC_INTERVAL_TICKS);
    }

    /// P124：`doDaylightCycle=false` 时以世界 tick 为时钟的显式 duration 不到期
    /// （`auto_cycle` 关口径），恢复后照常到期回晴（tick 驱动）。
    #[test]
    fn gamerule_do_daylight_cycle_freezes_weather_until_expiry() {
        use crate::gamerules::RULE_DO_DAYLIGHT_CYCLE;
        let s = WorldTimeState::default();
        s.set_gamerule(RULE_DO_DAYLIGHT_CYCLE, false, None).unwrap();
        s.set_weather(Weather::Rain, Some(10));
        for _ in 0..50 {
            assert!(!s.advance_tick(), "frozen clock must not expire duration weather");
        }
        assert_eq!(s.weather(), Weather::Rain);
        s.set_gamerule(RULE_DO_DAYLIGHT_CYCLE, true, None).unwrap();
        let mut expired = false;
        for _ in 0..20 {
            if s.advance_tick() {
                expired = true;
                break;
            }
        }
        assert!(expired, "resumed clock must expire duration weather");
        assert_eq!(s.weather(), Weather::Clear);
    }

    /// P124：`doWeatherCycle=false` 自动段停摆（当前天气/段计数冻结）；手动无
    /// duration 永久手动、有 duration 到期回晴；重开规则把未到期 duration
    /// 折算为让位，到期恢复自动段（tick 驱动，无 sleep）。
    #[test]
    fn gamerule_do_weather_cycle_halts_auto_and_manual_coexists() {
        use crate::gamerules::RULE_DO_WEATHER_CYCLE;
        let s = WorldTimeState::from_seed(42);
        s.set_auto_cycle(true);
        for _ in 0..100 {
            s.advance_tick_report();
        }
        let (elapsed, seg_left, seg_idx) = (s.auto_elapsed(), s.weather_segment_remaining(), s.weather_segment_index());
        assert_eq!(s.set_gamerule(RULE_DO_WEATHER_CYCLE, false, None).unwrap(), Some(false));
        // 跑满整段长度的若干倍：无切换、段状态逐字冻结。
        for _ in 0..seg_left.saturating_mul(2).max(100) {
            assert!(s.advance_tick_report().weather_changed.is_none(), "weather cycle off must not switch");
        }
        assert_eq!(s.weather(), Weather::Clear);
        assert_eq!((s.auto_elapsed(), s.weather_segment_remaining(), s.weather_segment_index()), (elapsed, seg_left, seg_idx));

        // 手动无 duration：永久手动，不产生让位剩余（等同自动关时）。
        s.set_weather(Weather::Thunder, None);
        assert_eq!(s.manual_weather_remaining(), 0);
        assert_eq!(s.weather_until(), 0);
        for _ in 0..200 {
            assert!(s.advance_tick_report().weather_changed.is_none());
        }
        assert_eq!(s.weather(), Weather::Thunder);

        // 手动有 duration：世界 tick 到期回晴（自动关口径），不恢复自动段。
        s.set_weather(Weather::Rain, Some(10));
        assert_eq!(s.manual_weather_remaining(), 0);
        assert!(s.weather_until() > 0);
        let mut changed = None;
        for _ in 0..10 {
            changed = s.advance_tick_report().weather_changed.or(changed);
        }
        assert_eq!(changed, Some(Weather::Clear), "explicit duration expires to clear while cycle off");
        assert_eq!(s.weather(), Weather::Clear);
        assert_eq!(s.auto_elapsed(), elapsed, "segment still frozen after duration expiry");

        // 重开规则：未到期 duration 折算为让位（10 tick 后回冻结段恒晴即不变天，
        // 再续算完冻结段剩余后切换下一异天气段）。
        s.set_weather(Weather::Thunder, Some(10));
        assert_eq!(s.set_gamerule(RULE_DO_WEATHER_CYCLE, true, None).unwrap(), Some(true));
        assert_eq!(s.manual_weather_remaining(), 10, "re-enable must fold pending duration into a hold");
        assert_eq!(s.weather(), Weather::Thunder);
        for _ in 0..10 {
            s.advance_tick_report();
        }
        assert_eq!(s.manual_weather_remaining(), 0);
        assert_eq!(s.weather(), Weather::Clear, "hold expiry resumes frozen segment (seg0 clear)");
        let mut changed = None;
        for _ in 0..s.weather_segment_remaining() {
            changed = s.advance_tick_report().weather_changed.or(changed);
        }
        assert_eq!(changed, Some(weather_segment_weather(42, 1)), "frozen segment resumes after re-enable");
    }

    /// P124：统一入口校验/落盘顺序——未知规则不写盘不改内存；有 store 时先落盘
    /// 再改内存，`from_store` 重开恢复四条；旧库缺键回原版缺省（tick 驱动外）。
    #[test]
    fn gamerule_set_entry_persists_then_applies_and_restores() {
        use crate::gamerules::{GameRuleValues, RULE_DO_DAYLIGHT_CYCLE, RULE_KEEP_INVENTORY, RULE_MOB_GRIEFING};
        use crate::store::WorldStore;
        let dir = std::env::temp_dir().join(format!("mc-world-time-p124-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let seed = 124;
        let store = WorldStore::open(&dir, seed).unwrap();
        let s = WorldTimeState::from_store(Some(&store), seed);
        assert_eq!(s.gamerule_values(), GameRuleValues::default(), "old db missing keys = vanilla defaults");

        // 未知规则：Ok(None)，既不改内存也不落盘。
        assert_eq!(s.set_gamerule("doFireTick", false, Some(&store)).unwrap(), None);
        assert_eq!(s.set_gamerule("noSuchRule_xyz", true, Some(&store)).unwrap(), None);
        assert_eq!(s.gamerule_values(), GameRuleValues::default());
        assert_eq!(store.gamerules().unwrap(), GameRuleValues::default());
        assert_eq!(store.gamerule(RULE_KEEP_INVENTORY).unwrap(), None, "unknown set must not write a key");

        // 已知规则：落盘后内存同步（store 读回新值即落盘证明）。
        assert_eq!(s.set_gamerule(RULE_KEEP_INVENTORY, true, Some(&store)).unwrap(), Some(true));
        assert_eq!(s.set_gamerule(RULE_DO_DAYLIGHT_CYCLE, false, Some(&store)).unwrap(), Some(false));
        assert_eq!(s.set_gamerule(RULE_MOB_GRIEFING, false, Some(&store)).unwrap(), Some(false));
        assert!(s.keep_inventory() && !s.do_daylight_cycle() && !s.mob_griefing() && s.do_weather_cycle());
        assert_eq!(store.gamerule(RULE_KEEP_INVENTORY).unwrap(), Some(true));
        drop(store);

        // 重启恢复：同一 seed 新开 store + from_store，四条非缺省值全恢复。
        let reopened = WorldStore::open(&dir, seed).unwrap();
        let restored = WorldTimeState::from_store(Some(&reopened), seed);
        assert_eq!(
            restored.gamerule_values(),
            GameRuleValues { do_daylight_cycle: false, do_weather_cycle: true, mob_griefing: false, keep_inventory: true }
        );
        // 恢复默认：显式写回缺省后行为与旧版一致（tick 重新自增）。
        restored.set_gamerule(RULE_DO_DAYLIGHT_CYCLE, true, Some(&reopened)).unwrap();
        restored.set_gamerule(RULE_KEEP_INVENTORY, false, Some(&reopened)).unwrap();
        restored.set_gamerule(RULE_MOB_GRIEFING, true, Some(&reopened)).unwrap();
        let t0 = restored.tick();
        restored.advance_tick_report();
        assert_eq!(restored.tick(), t0 + 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
