//! drop_state/bow_hold: P128 玩家拉弓（持普通弓蓄力）状态表（只兼容 26.3/777）。
//!
//! 口径（与 P117 蓄饮分表并行，互不干扰）：
//! - 范围只含普通弓 `minecraft:bow`（登记判定在连接侧
//!   `login_route::bow::begin_bow_draw`，本文件只管 pending 表）；
//!   十字弓本轮不做（蓄力模型为一次装填，与拉弓松开语义不同）。
//! - 与 `drink_hold` 开关无关（判断依据：蓄饮开关只门控药水消耗品的
//!   「举起 32 ticks 后结算」状态机；拉弓是武器发射、松开即结算事件,
//!   不经该到期结算路径，故独立行为——开关关时拉弓照常工作，
//!   开关开时拉弓也不进蓄饮表）。
//! - 无到期结算：松开右键（PlayerAction RELEASE_USE_ITEM(6)，序号三源见
//!   `PLAYER_ACTION_RELEASE_USE_ITEM` 常量注：Pumpkin 移位映射 + vanilla
//!   26.3 枚举序 + mineflayer javap 对照）即在连接侧按全局 ticker 的
//!   `tick_count` 差解算并发射；本表只供登记/摘除/取消，连接侧绝不
//!   倒计时、不推进 tick（蓄力 tick 只来自唯一全局 ticker）。
//! - 取消规则（摘除 pending 即取消，箭不消耗、不发包）：
//!   1. 切手持槽：C2S Set Held Item 且主手选中槽变化、且 pending 为主手；
//!   2. 断线：`unload_inventory` 同步摘除；
//!   3. 重生：`respawn_prepare` 摘除；
//!   4. 窗口操作冲突：C2S Click Container / Set Creative Mode Slot 摘除；
//!   5. 发射复核失败（松开时槽内已不是登记时的弓）：在结算入口判定。
//! - 重复 Use Item：已有 pending 时保留首个登记（不重置蓄力起点）。

use super::sessions::PendingBow;
use super::DropState;

impl DropState {
    /// 登记一次拉弓（连接侧 Use Item 命中普通弓时调用）。
    /// 已有 pending 时保留首个（不重置开始 tick），返回 false 表示未新登记。
    pub fn begin_pending_bow(&self, conn_id: u64, pending: PendingBow) -> bool {
        let mut map = self.pending_bows.lock().unwrap_or_else(|p| p.into_inner());
        if map.contains_key(&conn_id) {
            return false;
        }
        map.insert(conn_id, pending);
        true
    }

    /// 当前拉弓进行态快照（连接侧切槽等取消钩子判定用；无则 None）。
    pub fn pending_bow(&self, conn_id: u64) -> Option<PendingBow> {
        self.pending_bows
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&conn_id)
            .copied()
    }

    /// 摘除并返回拉弓进行态（松开右键结算入口用；无则 None）。
    pub fn take_pending_bow(&self, conn_id: u64) -> Option<PendingBow> {
        self.pending_bows
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&conn_id)
    }

    /// 取消拉弓：摘除 pending（箭不消耗、零发包）。返回是否确实摘除过。
    /// 断线（`unload_inventory`）与重生（`respawn_prepare`）共用此入口。
    pub fn cancel_pending_bow(&self, conn_id: u64) -> bool {
        self.pending_bows
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&conn_id)
            .is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drop_state::PendingBow;

    fn test_drops(tag: &str) -> DropState {
        let dir = std::env::temp_dir().join(format!("mc-p128-bh-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        DropState::new(dir, 1)
    }

    fn pending(start_tick: u64) -> PendingBow {
        PendingBow {
            slot_idx: 36,
            hand: 0,
            item_id: mc_world::drops::ITEM_BOW,
            start_tick,
        }
    }

    #[test]
    fn begin_keeps_first_and_cancel_clears() {
        let ds = test_drops("begin");
        assert!(ds.begin_pending_bow(1, pending(10)));
        // 重复登记不覆盖首个（蓄力起点不重置）。
        assert!(!ds.begin_pending_bow(1, pending(99)));
        assert_eq!(ds.pending_bow(1).unwrap().start_tick, 10);
        assert!(ds.take_pending_bow(1).is_some());
        assert!(ds.pending_bow(1).is_none(), "松开摘取后表内不再保留");
        assert!(ds.take_pending_bow(1).is_none(), "重复摘取幂等");
        assert!(ds.begin_pending_bow(1, pending(50)));
        assert!(ds.cancel_pending_bow(1));
        assert!(ds.pending_bow(1).is_none());
        assert!(!ds.cancel_pending_bow(1), "重复取消幂等");
        // 与蓄饮分表：拉弓登记不产生蓄饮 pending，反之亦然。
        assert!(ds.pending_drink(1).is_none(), "拉弓表与蓄饮表隔离");
    }

    #[test]
    fn unload_inventory_cancels_pending_bow() {
        let ds = test_drops("unload");
        ds.load_inventory(1, "ArcherGone");
        ds.begin_pending_bow(1, pending(0));
        ds.unload_inventory(1, "ArcherGone");
        assert!(ds.pending_bow(1).is_none(), "断线必须取消拉弓");
    }
}
