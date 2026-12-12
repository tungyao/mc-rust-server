//! gamerules: P124 全服 gamerule 真系统状态（只兼容 26.3/777）。
//!
//! 本轮只做 4 条 bool 规则（世界级、全服一份）：
//! - `doDaylightCycle`（默认 true）：false 时世界 tick 相位冻结、ticker 不再
//!   发周期 `set_time`；天气段推进不受影响；手动改时间仍生效（见 `world_time`）。
//! - `doWeatherCycle`（默认 true）：false 时 P122 天气段不再自动切换，手动
//!   天气按 `world_time` 文档口径（无 duration 永久手动；显式 duration 仍以
//!   世界 tick 到期回晴）。
//! - `mobGriefing`（默认 true）：false 时爆炸不破坏方块、无弹坑掉落（见
//!   mc-network `drop_state::hostile` 结算入口）。
//! - `keepInventory`（默认 false）：true 时死亡保留背包全部槽位（见
//!   mc-network `drop_state::survival` 的 `respawn_prepare`）。
//!
//! 状态本体只持 4 个 `AtomicBool`（读取无锁、不进 play 热路径等待）；落盘由
//! `store::p124` 的 meta 四键组承担（与 P122 meta 六键组同先例：世界级单例
//! 元数据进 `meta` 表，旧库缺键按原版默认，不递增 `SCHEMA_VERSION`）。
//! 写入统一走 `WorldTimeState::set_gamerule`（先落盘后改内存），命令与后台
//! 共用该函数，不另造验证；无 store（legacy）时仅内存值，响应注明不落盘。
//!
//! 规则名/缺省值与 `mc-commands::GAMERULE_BOOL_RULES` 同源（命令声明层在
//! `mc-commands`，执行/玩法层在本模块）；一致性由 mc-network 的表对齐测试 pin。

use std::sync::atomic::{AtomicBool, Ordering};

/// 规则名常量（大小写敏感，与原版一致；执行层按原样匹配）。
pub const RULE_DO_DAYLIGHT_CYCLE: &str = "doDaylightCycle";
/// 见模块头。
pub const RULE_DO_WEATHER_CYCLE: &str = "doWeatherCycle";
/// 见模块头。
pub const RULE_MOB_GRIEFING: &str = "mobGriefing";
/// 见模块头。
pub const RULE_KEEP_INVENTORY: &str = "keepInventory";

/// 本轮支持的 4 条规则（名 + 原版缺省值），声明顺序即快照/展示顺序。
pub const GAMERULE_RULES: &[(&str, bool)] = &[
    (RULE_DO_DAYLIGHT_CYCLE, true),
    (RULE_DO_WEATHER_CYCLE, true),
    (RULE_MOB_GRIEFING, true),
    (RULE_KEEP_INVENTORY, false),
];

/// 4 条规则的值快照（落盘/恢复/后台展示共用）；`Default` = 原版缺省。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameRuleValues {
    pub do_daylight_cycle: bool,
    pub do_weather_cycle: bool,
    pub mob_griefing: bool,
    pub keep_inventory: bool,
}

impl Default for GameRuleValues {
    fn default() -> Self {
        Self {
            do_daylight_cycle: true,
            do_weather_cycle: true,
            mob_griefing: true,
            keep_inventory: false,
        }
    }
}

impl GameRuleValues {
    /// 按规则名取本快照的值（未知规则 `None`）。
    pub fn get(&self, rule: &str) -> Option<bool> {
        match rule {
            RULE_DO_DAYLIGHT_CYCLE => Some(self.do_daylight_cycle),
            RULE_DO_WEATHER_CYCLE => Some(self.do_weather_cycle),
            RULE_MOB_GRIEFING => Some(self.mob_griefing),
            RULE_KEEP_INVENTORY => Some(self.keep_inventory),
            _ => None,
        }
    }

    /// 按规则名写本快照的值（未知规则 `None`，快照不变）。
    pub fn set(&mut self, rule: &str, value: bool) -> Option<bool> {
        let slot = match rule {
            RULE_DO_DAYLIGHT_CYCLE => &mut self.do_daylight_cycle,
            RULE_DO_WEATHER_CYCLE => &mut self.do_weather_cycle,
            RULE_MOB_GRIEFING => &mut self.mob_griefing,
            RULE_KEEP_INVENTORY => &mut self.keep_inventory,
            _ => return None,
        };
        *slot = value;
        Some(value)
    }
}

/// 全服单例的原子规则状态：嵌在 `WorldTimeState` 里随既有共享 `Arc` 走
/// （admin / 命令 / 唯一 ticker 同一份），缺省为原版值。
#[derive(Debug)]
pub struct GameRulesState {
    do_daylight_cycle: AtomicBool,
    do_weather_cycle: AtomicBool,
    mob_griefing: AtomicBool,
    keep_inventory: AtomicBool,
}

impl Default for GameRulesState {
    fn default() -> Self {
        Self::from_values(GameRuleValues::default())
    }
}

impl GameRulesState {
    pub fn from_values(values: GameRuleValues) -> Self {
        Self {
            do_daylight_cycle: AtomicBool::new(values.do_daylight_cycle),
            do_weather_cycle: AtomicBool::new(values.do_weather_cycle),
            mob_griefing: AtomicBool::new(values.mob_griefing),
            keep_inventory: AtomicBool::new(values.keep_inventory),
        }
    }

    /// 当前值快照（4 条，声明顺序见 [`GAMERULE_RULES`]）。
    pub fn snapshot(&self) -> GameRuleValues {
        GameRuleValues {
            do_daylight_cycle: self.do_daylight_cycle(),
            do_weather_cycle: self.do_weather_cycle(),
            mob_griefing: self.mob_griefing(),
            keep_inventory: self.keep_inventory(),
        }
    }

    /// 整体装入一份快照（启动恢复用；逐条原子写，无锁等待）。
    pub fn set_values(&self, values: GameRuleValues) {
        self.do_daylight_cycle.store(values.do_daylight_cycle, Ordering::Relaxed);
        self.do_weather_cycle.store(values.do_weather_cycle, Ordering::Relaxed);
        self.mob_griefing.store(values.mob_griefing, Ordering::Relaxed);
        self.keep_inventory.store(values.keep_inventory, Ordering::Relaxed);
    }

    /// 规则现值（未知规则名返回 `None`，大小写敏感）。
    pub fn get(&self, rule: &str) -> Option<bool> {
        match rule {
            RULE_DO_DAYLIGHT_CYCLE => Some(self.do_daylight_cycle()),
            RULE_DO_WEATHER_CYCLE => Some(self.do_weather_cycle()),
            RULE_MOB_GRIEFING => Some(self.mob_griefing()),
            RULE_KEEP_INVENTORY => Some(self.keep_inventory()),
            _ => None,
        }
    }

    /// 规则赋值（未知规则名返回 `None` 且不新建；纯内存改，不落盘——
    /// 落盘顺序由 `WorldTimeState::set_gamerule` 统一保证）。
    pub fn set(&self, rule: &str, value: bool) -> Option<bool> {
        match rule {
            RULE_DO_DAYLIGHT_CYCLE => self.do_daylight_cycle.store(value, Ordering::Relaxed),
            RULE_DO_WEATHER_CYCLE => self.do_weather_cycle.store(value, Ordering::Relaxed),
            RULE_MOB_GRIEFING => self.mob_griefing.store(value, Ordering::Relaxed),
            RULE_KEEP_INVENTORY => self.keep_inventory.store(value, Ordering::Relaxed),
            _ => return None,
        }
        Some(value)
    }

    pub fn do_daylight_cycle(&self) -> bool {
        self.do_daylight_cycle.load(Ordering::Relaxed)
    }

    pub fn do_weather_cycle(&self) -> bool {
        self.do_weather_cycle.load(Ordering::Relaxed)
    }

    pub fn mob_griefing(&self) -> bool {
        self.mob_griefing.load(Ordering::Relaxed)
    }

    pub fn keep_inventory(&self) -> bool {
        self.keep_inventory.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_declared_table_and_values() {
        let state = GameRulesState::default();
        assert_eq!(state.snapshot(), GameRuleValues::default());
        for (name, default) in GAMERULE_RULES {
            assert_eq!(state.get(name), Some(*default), "rule {name}");
            assert_eq!(GameRuleValues::default().get(name), Some(*default), "values {name}");
        }
        assert_eq!(GAMERULE_RULES.len(), 4, "P124 scope is exactly four rules");
    }

    #[test]
    fn get_set_roundtrip_and_unknown_rule_is_none() {
        let state = GameRulesState::default();
        assert_eq!(state.set(RULE_KEEP_INVENTORY, true), Some(true));
        assert!(state.keep_inventory());
        assert_eq!(state.set(RULE_DO_DAYLIGHT_CYCLE, false), Some(false));
        assert!(!state.do_daylight_cycle());
        assert_eq!(
            state.snapshot(),
            GameRuleValues {
                do_daylight_cycle: false,
                do_weather_cycle: true,
                mob_griefing: true,
                keep_inventory: true,
            }
        );
        // 未知规则（包括仅大小写不同）：不新建、不改动既有值。
        assert_eq!(state.get("noSuchRule_xyz"), None);
        assert_eq!(state.set("noSuchRule_xyz", true), None);
        assert_eq!(state.get("keepinventory"), None);
        assert_eq!(state.get("doFireTick"), None, "out of P124 scope stays unknown");
        // 快照值对象的 set 同口径。
        let mut values = GameRuleValues::default();
        assert_eq!(values.set(RULE_MOB_GRIEFING, false), Some(false));
        assert!(!values.mob_griefing);
        assert_eq!(values.set("nope", true), None);
        assert_eq!(values.get("nope"), None);
    }

    #[test]
    fn set_values_replaces_whole_snapshot() {
        let state = GameRulesState::default();
        let values = GameRuleValues {
            do_daylight_cycle: false,
            do_weather_cycle: false,
            mob_griefing: false,
            keep_inventory: true,
        };
        state.set_values(values);
        assert_eq!(state.snapshot(), values);
    }
}
