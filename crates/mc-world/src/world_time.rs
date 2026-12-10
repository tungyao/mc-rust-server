//! world_time: A6 全局时间/天气服务端状态（P54 batch1-infra）。
//!
//! 口径：
//! - `tick` 是原版 `set_time 0x73` 的 long tick（24000 = 一天），由**全服唯一**
//!   50ms 物理 ticker 推进（挂在 `DropState::physics_tick` 里，绝不随连接数倍增）。
//! - `weather` / `weather_until` 在服务端推进并落盘；天气切换走 `game_event 0x27`
//!   真包（P79 起：u8 reason + f32 BE，reason 1/2/7/8，Pumpkin 源码确认）：
//!   `/api/weather` 设置后全服广播、到期回晴由唯一 ticker 广播、进服按当前天气直补。
//!   旧“0x27 type 未确认不发包”口径已关闭，见 HANDOFF §5.68。
//! - 时间/天气缺省 = 白天(1000 tick)/晴；旧存档缺 `meta.world_time`/`meta.weather`
//!   时按缺省读，不触碰 P53 的 v4 存档/stats 表。
//! - P110 渐变（仅服务端 state + 后台展示）：`rain_level` / `thunder_level`
//!   在唯一 ticker 内按 `WEATHER_RAMP_TICKS` 向目标推进；**不改 0x27 包序/包体**，
//!   线上仍是 P79 二值 snap（reason 1/2 + 7/8 的 1.0/0.0）。库默认关，生产开。
//! - 本轮选择「手动切换 + 可选 duration 到期回晴」，不做 seed 派生的随机昼夜循环：
//!   自动循环会改变现有真机截图/存档基线，且 §5.2 Q6 尚未给出用户决策。

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};

/// 原版一天 tick 数（set_time 口径）。
pub const TICKS_PER_DAY: i64 = 24_000;
/// 缺省白天时刻（客户端默认 1000 = 日出后）。
pub const DEFAULT_DAY_TICK: i64 = 1000;
/// 缺省夜晚时刻。
pub const DEFAULT_NIGHT_TICK: i64 = 13_000;
/// P110 渐变时长（long tick；50ms/tick → 100 tick ≈ 5s）。仅本地 state 展示用，
/// 不是协议常量：0x27 仍按 P79 二值 snap 下发。
pub const WEATHER_RAMP_TICKS: i64 = 100;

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
}

/// 全局时间/天气状态：一个进程一份，`Arc` 进 `NetConfig` 与 admin 注入口。
#[derive(Debug)]
pub struct WorldTimeState {
    tick: AtomicI64,
    weather: AtomicU64,
    ///  absolut long tick；到达后天气回晴（0 = 永久）。
    weather_until: AtomicI64,
    /// 天气切换走 `game_event 0x27` 真包（P79，见 `mc-network::broadcast_weather`）；
    /// 本开关已写死恒开（基本功能，不再可配）。
    /// 是否自动推进 tick（生产开；旧测试入口关可保持逐字节包流）。
    advance: AtomicBool,
    /// P110：是否推进渐变等级（库默认关；生产从 NetConfig 注入开）。
    weather_ramp: AtomicBool,
    /// 渐变中的雨量/雷量（f32 位模式存原子；仅后台展示，不下发）。
    rain_level: AtomicU32,
    thunder_level: AtomicU32,
}

impl Default for WorldTimeState {
    fn default() -> Self {
        Self {
            tick: AtomicI64::new(DEFAULT_DAY_TICK),
            weather: AtomicU64::new(Weather::Clear.code() as u64),
            weather_until: AtomicI64::new(0),
            advance: AtomicBool::new(true),
            weather_ramp: AtomicBool::new(false),
            rain_level: AtomicU32::new(0.0f32.to_bits()),
            thunder_level: AtomicU32::new(0.0f32.to_bits()),
        }
    }
}

impl WorldTimeState {
    /// 从存档恢复（缺键/损坏按缺省白天/晴）。种子不参与循环：本轮只手动切换。
    pub fn from_store(store: Option<&crate::store::WorldStore>, seed: i64) -> Self {
        let me = Self::default();
        let Some(store) = store else { return me };
        if let Some(v) = store.world_time().ok().flatten() {
            me.tick.store(v.rem_euclid(TICKS_PER_DAY), Ordering::Relaxed);
        }
        if let Some(v) = store.weather().ok().flatten() {
            me.weather.store(Weather::from_code(v).code() as u64, Ordering::Relaxed);
        }
        let _ = seed; // 保留参数以便未来 seed 派生；本轮明确不使用。
        me
    }

    pub fn tick(&self) -> i64 {
        self.tick.load(Ordering::Relaxed)
    }

    pub fn set_tick(&self, tick: i64) {
        self.tick.store(tick.rem_euclid(TICKS_PER_DAY), Ordering::Relaxed);
    }

    /// 唯一 50ms ticker 调用：推进 long tick，并在到期时把天气切回晴。
    /// 返回 `true` 表示天气发生了切换（调用方可记录日志；当前不发包）。
    pub fn advance_tick(&self) -> bool {
        if !self.advance.load(Ordering::Relaxed) {
            return false;
        }
        self.tick.fetch_add(1, Ordering::Relaxed);
        let t = self.tick.load(Ordering::Relaxed);
        if t >= TICKS_PER_DAY {
            self.tick.store(t.rem_euclid(TICKS_PER_DAY), Ordering::Relaxed);
        }
        // P110：只推进本地展示用等级，绝不动 0x27 包流（线上仍二值 snap）。
        self.ramp_levels();
        let until = self.weather_until.load(Ordering::Relaxed);
        if until > 0 && self.tick.load(Ordering::Relaxed) == until {
            self.weather.store(Weather::Clear.code() as u64, Ordering::Relaxed);
            self.weather_until.store(0, Ordering::Relaxed);
            true
        } else {
            false
        }
    }

    pub fn set_advance(&self, enabled: bool) {
        self.advance.store(enabled, Ordering::Relaxed);
    }

    /// P110：开/关渐变推进（库默认关；生产入口由 NetConfig 注入）。
    pub fn set_weather_ramp(&self, enabled: bool) {
        self.weather_ramp.store(enabled, Ordering::Relaxed);
    }

    /// 唯一 ticker 内的等级推进：雨目标=晴 0.0 / 雨·雷 1.0，雷目标=仅雷 1.0。
    fn ramp_levels(&self) {
        if !self.weather_ramp.load(Ordering::Relaxed) {
            return;
        }
        let w = self.weather();
        let rain_target = if matches!(w, Weather::Rain | Weather::Thunder) { 1.0 } else { 0.0 };
        let thunder_target = if w == Weather::Thunder { 1.0 } else { 0.0 };
        let step = 1.0 / WEATHER_RAMP_TICKS as f32;
        let approach = |cur: f32, target: f32| {
            let diff = target - cur;
            // 末步直接吸附目标，避免 f32 累计残差（展示值收敛到精确 0.0/1.0）。
            if diff.abs() <= step {
                target
            } else {
                cur + step * diff.signum()
            }
        };
        let rain = approach(f32::from_bits(self.rain_level.load(Ordering::Relaxed)), rain_target);
        let thunder = approach(f32::from_bits(self.thunder_level.load(Ordering::Relaxed)), thunder_target);
        self.rain_level.store(rain.to_bits(), Ordering::Relaxed);
        self.thunder_level.store(thunder.to_bits(), Ordering::Relaxed);
    }

    /// P110 当前渐变等级（后台展示用；不参与 0x27 发包）。
    pub fn weather_levels(&self) -> (f32, f32) {
        (
            f32::from_bits(self.rain_level.load(Ordering::Relaxed)),
            f32::from_bits(self.thunder_level.load(Ordering::Relaxed)),
        )
    }

    pub fn weather(&self) -> Weather {
        Weather::from_code(self.weather.load(Ordering::Relaxed) as u8)
    }

    /// 设置天气；`duration_ticks=Some(n)` 表示 n 个 long tick 后回晴（0 = 永久）。
    pub fn set_weather(&self, weather: Weather, duration_ticks: Option<i64>) {
        self.weather.store(weather.code() as u64, Ordering::Relaxed);
        let until = match duration_ticks {
            Some(n) if n > 0 && n < TICKS_PER_DAY => {
                (self.tick.load(Ordering::Relaxed) + n).rem_euclid(TICKS_PER_DAY)
            }
            _ => 0,
        };
        self.weather_until.store(until, Ordering::Relaxed);
    }

    pub fn weather_until(&self) -> i64 {
        self.weather_until.load(Ordering::Relaxed)
    }

    /// 存档快照（由 ticker  periodic 或 API 显式调用写 meta）。
    pub fn snapshot(&self) -> (i64, u8) {
        (self.tick.load(Ordering::Relaxed), self.weather().code())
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
}
