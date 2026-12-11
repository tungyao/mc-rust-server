//! drop_state/drink_hold: P117 蓄饮（举起药水等待）状态表（只兼容 26.3/777）。
//!
//! 口径：
//! - 范围只含既有喝药路径覆盖的物品——`minecraft:potion` 本体且 holder
//!   至少一条效果（登记在连接侧 `potion_drink::begin_drink_hold` 判定，
//!   本文件只管 pending 表）。`minecraft:splash_potion` 右键仍即时投掷，
//!   不走蓄饮；牛奶/食物不走本表（沿用既有吃食路径）；滞留药水无区域
//!   效果云实体模型，不做（残留见 potion_drink 模块头）。
//! - 到期由全服唯一 ticker（`physics_tick` → `potion_drink::tick_pending_drinks`）
//!   判定；本文件只供登记/取消/到期摘取，连接侧绝不倒计时、不推进 tick。
//! - 取消规则（摘除 pending 即取消，物品不消耗、不发包）：
//!   1. 松开右键：C2S PlayerAction status=`RELEASE_USE_ITEM`(6)（mod.rs）；
//!   2. 切手持槽：C2S Set Held Item 且主手选中槽变化、且 pending 为主手；
//!   3. 断线：`unload_inventory` 同步摘除；
//!   4. 重生：`respawn_prepare` 摘除；
//!   5. 窗口操作冲突：C2S Click Container / Set Creative Mode Slot 摘除；
//!   6. 死亡：ticker 摘取时发现生存状态已死亡即丢弃（不结算）；
//!   7. 到期复核失败：槽内物品/holder 与登记时不一致（例：容器操作绕过
//!      上述钩子改了槽）——在结算入口判定，不消耗。
//! - 重复 Use Item：已有 pending 时保留首个登记（不重置计时、不重复登记）。

use super::sessions::PendingDrink;
use super::DropState;
use std::sync::atomic::Ordering;

/// P117 蓄饮时长（ticks）：vanilla 药水饮用 32 ticks。
/// 来源双证：minecraft.wiki Potion 页 infobox「Consumption time: 32 game
/// ticks (1.6 seconds)」；vanilla 26.3 `Consumable` 组件
/// `DEFAULT_CONSUME_SECONDS = 1.6F` 且 `consumeTicks() = (int)(consumeSeconds * 20.0F)`
/// = 32，药水/牛奶的默认饮用组件（`defaultDrink`）沿用该默认秒数。
/// 相位（起始 tick 算不算第 1 tick）待真机校准，±1 tick 不影响状态机口径。
pub const DRINK_HOLD_TICKS: u64 = 32;

impl DropState {
    /// P117：蓄饮开关注入（`serve` 按 NetConfig.drink_hold 调用一次；库默认关）。
    pub fn set_drink_hold(&self, enabled: bool) {
        self.drink_hold_enabled.store(enabled, Ordering::Relaxed);
    }

    pub fn drink_hold_enabled(&self) -> bool {
        self.drink_hold_enabled.load(Ordering::Relaxed)
    }

    /// 登记一次蓄饮（连接侧 Use Item 命中可饮药水时调用）。
    /// 已有 pending 时保留首个（不重置开始 tick），返回 false 表示未新登记。
    pub fn begin_pending_drink(&self, conn_id: u64, pending: PendingDrink) -> bool {
        let mut map = self
            .pending_drinks
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if map.contains_key(&conn_id) {
            return false;
        }
        map.insert(conn_id, pending);
        true
    }

    /// 当前蓄饮进行态快照（连接侧切槽等取消钩子判定用；无则 None）。
    pub fn pending_drink(&self, conn_id: u64) -> Option<PendingDrink> {
        self.pending_drinks
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&conn_id)
            .copied()
    }

    /// 取消蓄饮：摘除 pending（物品不消耗、零发包）。返回是否确实摘除过。
    /// 断线（`unload_inventory`）与重生（`respawn_prepare`）共用此入口。
    pub fn cancel_pending_drink(&self, conn_id: u64) -> bool {
        self.pending_drinks
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&conn_id)
            .is_some()
    }

    /// 开关关闭时清空全部 pending（ticker 侧每 tick 调用：关闭即全取消，
    /// 不结算、不消耗）。表为空时只是零成本空转，开关注入后不再回关。
    pub fn clear_pending_drinks(&self) {
        self.pending_drinks
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
    }

    /// ticker 摘取到期项：`now_tick >= start_tick + DRINK_HOLD_TICKS` 的
    /// pending 从表摘除并返回（调用方随后结算）；已死亡连接的 pending
    /// 直接丢弃（死亡取消，不返回）。未到期项原样保留。
    pub fn take_due_pending_drinks(&self, now_tick: u64) -> Vec<(u64, PendingDrink)> {
        // 锁序：survival → pending_drinks（与 apply_survival 的
        // survival → inventory 同向；pending 锁无人反序持有）。
        let dead: std::collections::HashSet<u64> = {
            let survs = self.survival.lock().unwrap_or_else(|p| p.into_inner());
            survs
                .iter()
                .filter(|(_, s)| s.is_dead())
                .map(|(c, _)| *c)
                .collect()
        };
        let mut map = self
            .pending_drinks
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let mut due = Vec::new();
        let conns: Vec<u64> = map.keys().copied().collect();
        for conn in conns {
            let p = map[&conn];
            if dead.contains(&conn) {
                map.remove(&conn); // 死亡取消：丢弃，不结算
            } else if now_tick >= p.start_tick.saturating_add(DRINK_HOLD_TICKS) {
                due.push((conn, map.remove(&conn).unwrap()));
            }
        }
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drop_state::PendingDrink;

    fn test_drops(tag: &str) -> DropState {
        let dir = std::env::temp_dir().join(format!("mc-p117-dh-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        DropState::new(dir, 1)
    }

    fn pending(start_tick: u64) -> PendingDrink {
        PendingDrink {
            slot_idx: 36,
            hand: 0,
            item_id: mc_world::drops::ITEM_POTION,
            holder: 34,
            start_tick,
            feet: (0.5, 64.0, 0.5),
            look: (0.0, 0.0),
        }
    }

    #[test]
    fn begin_keeps_first_and_cancel_clears() {
        let ds = test_drops("begin");
        assert!(ds.begin_pending_drink(1, pending(10)));
        // 重复登记不覆盖首个（开始 tick 不重置）。
        assert!(!ds.begin_pending_drink(1, pending(99)));
        assert_eq!(ds.pending_drink(1).unwrap().start_tick, 10);
        assert!(ds.cancel_pending_drink(1));
        assert!(ds.pending_drink(1).is_none());
        assert!(!ds.cancel_pending_drink(1), "重复取消幂等");
        assert!(!ds.drink_hold_enabled(), "库默认关，旧包流不变");
    }

    #[test]
    fn due_only_at_start_plus_32_ticks() {
        let ds = test_drops("due");
        ds.begin_pending_drink(1, pending(100));
        assert!(
            ds.take_due_pending_drinks(131).is_empty(),
            "31 ticks 未满不得结算"
        );
        assert!(ds.pending_drink(1).is_some());
        let due = ds.take_due_pending_drinks(132);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].0, 1);
        assert!(ds.pending_drink(1).is_none(), "到期摘取后表内不再保留");
        assert!(
            ds.take_due_pending_drinks(500).is_empty(),
            "已摘取不重复返回"
        );
    }

    #[test]
    fn dead_conn_pending_is_dropped_not_due() {
        let ds = test_drops("dead");
        ds.load_inventory(1, "DeadDrinker");
        ds.apply_survival(1, |s| s.health = 0.0);
        ds.begin_pending_drink(1, pending(0));
        assert!(
            ds.take_due_pending_drinks(10_000).is_empty(),
            "死亡必须取消而非结算"
        );
        assert!(ds.pending_drink(1).is_none(), "死亡 pending 已被摘除");
    }

    #[test]
    fn unload_inventory_cancels_pending() {
        let ds = test_drops("unload");
        ds.load_inventory(1, "GoneDrinker");
        ds.begin_pending_drink(1, pending(0));
        ds.unload_inventory(1, "GoneDrinker");
        assert!(ds.pending_drink(1).is_none(), "断线必须取消蓄饮");
        assert!(ds.take_due_pending_drinks(10_000).is_empty());
    }
}
