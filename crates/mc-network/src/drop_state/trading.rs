//! drop_state/trading: P108 交易会话与使用次数/库存的服务端权威状态（只兼容 26.3/777）。
//!
//! 与 P102 生物池同范式：admin 线程只经 `DropState` 的 Mutex 写入会话/开关
//! （或经 `BroadcastHub::unicast` 入队发包），绝不直写玩家 socket。
//! 可变部分按 (村民 entity_id, 报价下标) 存 `TradeUseState`，规格表来自
//! `mc_world::trading` 的项目简化价目表；断线只清会话，不重置使用次数/库存。

use super::DropState;
use mc_world::{TradeSpec, TradeUseState};
use std::sync::atomic::Ordering;

impl DropState {
    /// `serve()` 从 `NetConfig.with_trading` 一次性注入；默认关，旧包流不变。
    pub fn set_trading_enabled(&self, enabled: bool) {
        self.trading_enabled.store(enabled, Ordering::Relaxed);
    }

    pub fn trading_enabled(&self) -> bool {
        self.trading_enabled.load(Ordering::Relaxed)
    }

    /// 右键村民/后台开窗时登记 per-conn 交易会话（conn → 村民 entity_id）。
    pub fn trade_session_set(&self, conn_id: u64, villager_id: i32) {
        self.trade_sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(conn_id, villager_id);
    }

    pub fn trade_session(&self, conn_id: u64) -> Option<i32> {
        self.trade_sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&conn_id)
            .copied()
    }

    pub fn trade_session_clear(&self, conn_id: u64) {
        self.trade_sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&conn_id);
    }

    /// 当前 (村民, 下标) 的可变状态；首次访问按规格初始化（uses=0, stock=表值）。
    pub fn trade_use_state(&self, villager_id: i32, index: usize, spec: &TradeSpec) -> TradeUseState {
        self.trade_runtime
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry((villager_id, index))
            .or_insert_with(|| TradeUseState::new(spec))
            .clone()
    }

    /// 一次成功交易后推进次数/库存（只由连接侧权威线程调用）。
    pub fn trade_record_success(&self, villager_id: i32, index: usize, spec: &TradeSpec) {
        let mut map = self.trade_runtime.lock().unwrap_or_else(|p| p.into_inner());
        map.entry((villager_id, index))
            .or_insert_with(|| TradeUseState::new(spec))
            .record_success();
    }

    /// 运行态条目数（后台 GET /api/trades 与单测诊断用）。
    pub fn trade_runtime_len(&self) -> usize {
        self.trade_runtime
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .len()
    }

    pub(crate) fn trade_forget_conn(&self, conn_id: u64) {
        self.trade_session_clear(conn_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_and_runtime_are_independent_per_conn_and_mob() {
        let dir = std::env::temp_dir().join(format!("mc-p108-trade-{}", std::process::id()));
        let ds = DropState::new(dir.clone(), 7);
        assert!(!ds.trading_enabled());
        ds.set_trading_enabled(true);
        assert!(ds.trading_enabled());
        ds.trade_session_set(11, 1000);
        ds.trade_session_set(12, 1001);
        assert_eq!(ds.trade_session(11), Some(1000));
        ds.trade_forget_conn(11);
        assert_eq!(ds.trade_session(11), None);
        assert_eq!(ds.trade_session(12), Some(1001));
        let specs = mc_world::villager_trade_specs();
        let a = ds.trade_use_state(1001, 0, &specs[0]);
        assert_eq!(a.uses, 0);
        ds.trade_record_success(1001, 0, &specs[0]);
        let b = ds.trade_use_state(1001, 0, &specs[0]);
        assert_eq!(b.uses, 1);
        assert_eq!(b.stock, specs[0].stock - 1);
        let other = ds.trade_use_state(1001, 1, &specs[1]);
        assert_eq!(other.uses, 0, "different offer index must not share state");
        let _ = std::fs::remove_dir_all(dir);
    }
}
