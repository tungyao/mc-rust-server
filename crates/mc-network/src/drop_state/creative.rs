//! drop_state/creative: P104 创造快捷栏 per-conn 权威状态（9 格，纯内存，断线清）。
//!
//! 选择「断线清」而非落盘：创造栏是客户端侧的创作草稿（vanilla 也是点击即建、断线即丢），
//! 本服 survival 背包/组件已走 players 存档，创造栏另起一份存档会把客户端草稿固化成
//! 服务端真相并影响 Join 包序；故这里只放 DropState 内存，断线随 `unload_inventory`
//! 一并清除，Join 不恢复（无落盘）。报告按此结论说明。
//!
//! 不解析任何组件：条目由 P100 delimited codec 产出的 `Slot` 原样保存（含未知 id Raw），
//! 读回/发包走可信编码，组件保真见 `login_route/creative_slot.rs`。

use crate::drop_state::state::DropState;
use mc_protocol::packets::{creative_hotbar_protocol_slot, Slot, CREATIVE_SLOT_COUNT};
use std::time::{Duration, Instant};

/// 畸形包日志节流窗口：同一连接 5 秒内最多记一条，避免恶意包刷日志。
pub const CREATIVE_REJECT_LOG_INTERVAL: Duration = Duration::from_secs(5);

/// 单连接 9 格创造快捷栏 + 畸形包计数/上次日志时刻。
#[derive(Debug)]
pub struct CreativeSlotState {
    pub slots: [Slot; CREATIVE_SLOT_COUNT],
    /// 累计被拒包数（节流时只增不记日志）。
    pub rejects: u64,
    pub last_reject_log: Option<Instant>,
}

impl Default for CreativeSlotState {
    fn default() -> Self {
        Self {
            slots: std::array::from_fn(|_| Slot::empty()),
            rejects: 0,
            last_reject_log: None,
        }
    }
}

impl DropState {
    /// 写一格（下标由 `creative_hotbar_index` 映射；越界 false）。
    pub fn creative_set(&self, conn_id: u64, index: usize, item: Slot) -> bool {
        if index >= CREATIVE_SLOT_COUNT {
            return false;
        }
        let mut map = self.creative.lock().unwrap_or_else(|p| p.into_inner());
        map.entry(conn_id).or_default().slots[index] = item;
        true
    }

    /// 回读一格（服务端写后读，供 S2C 单槽同步/测试断言）。
    pub fn creative_readback(&self, conn_id: u64, index: usize) -> Option<Slot> {
        if index >= CREATIVE_SLOT_COUNT {
            return None;
        }
        let map = self.creative.lock().unwrap_or_else(|p| p.into_inner());
        map.get(&conn_id).and_then(|s| s.slots.get(index)).cloned()
    }

    /// 全量快照（调试/测试用，顺序即格号 0..8）。
    pub fn creative_snapshot(&self, conn_id: u64) -> Option<[Slot; CREATIVE_SLOT_COUNT]> {
        let map = self.creative.lock().unwrap_or_else(|p| p.into_inner());
        map.get(&conn_id).map(|s| s.slots.clone())
    }

    /// 管理发放用：第一空格；全满回退 0 格（显式覆盖，响应里给出 `slot`）。
    pub fn creative_first_empty_or_zero(&self, conn_id: u64) -> usize {
        let map = self.creative.lock().unwrap_or_else(|p| p.into_inner());
        match map.get(&conn_id) {
            Some(s) => s.slots.iter().position(|it| it.count <= 0).unwrap_or(0),
            None => 0,
        }
    }

    /// 断线清理（在 `unload_inventory` 内调用，覆盖所有退出路径）。
    pub fn creative_clear_conn(&self, conn_id: u64) {
        let mut map = self.creative.lock().unwrap_or_else(|p| p.into_inner());
        map.remove(&conn_id);
    }

    /// 畸形包计数；返回 `true` 表示本次允许记日志（节流窗口外）。
    pub fn creative_note_reject(&self, conn_id: u64) -> bool {
        let mut map = self.creative.lock().unwrap_or_else(|p| p.into_inner());
        let st = map.entry(conn_id).or_default();
        st.rejects = st.rejects.saturating_add(1);
        let now = Instant::now();
        let due = st.last_reject_log.map_or(true, |t| {
            now.duration_since(t) >= CREATIVE_REJECT_LOG_INTERVAL
        });
        if due {
            st.last_reject_log = Some(now);
        }
        due
    }

    /// 累计被拒包数（诊断，测试可观测）。
    pub fn creative_reject_count(&self, conn_id: u64) -> u64 {
        let map = self.creative.lock().unwrap_or_else(|p| p.into_inner());
        map.get(&conn_id).map_or(0, |s| s.rejects)
    }
}

/// 9 格下标 → S2C 窗口 0 协议槽号（36..44），供发包侧共用同一映射。
pub fn creative_sync_slot(index: usize) -> Option<i16> {
    creative_hotbar_protocol_slot(index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_protocol::packets::ComponentEntry;

    fn ds() -> DropState {
        DropState::new(
            std::path::PathBuf::from("/tmp/opencode/p104-creative-slot-state"),
            42,
        )
    }

    #[test]
    fn p104_per_conn_slots_isolated_and_cleared() {
        let st = ds();
        let mut item = Slot::empty();
        item.count = 3;
        item.item_id = 55;
        item.set_component(ComponentEntry::enchantments(vec![(3, 1)]));
        assert!(st.creative_set(1, 0, item.clone()));
        assert_eq!(st.creative_readback(1, 0), Some(item.clone()));
        assert_eq!(st.creative_readback(2, 0), None, "per-conn isolation");
        assert!(!st.creative_set(1, 9, item.clone()), "9 slots only");
        assert_eq!(st.creative_first_empty_or_zero(1), 1);
        st.creative_clear_conn(1);
        assert_eq!(st.creative_readback(1, 0), None, "disconnect clears state");
    }

    #[test]
    fn p104_reject_log_is_throttled_but_count_kept() {
        let st = ds();
        assert!(st.creative_note_reject(7));
        assert!(!st.creative_note_reject(7));
        assert!(!st.creative_note_reject(7));
        assert_eq!(st.creative_reject_count(7), 3);
        assert_eq!(creative_sync_slot(0), Some(36));
        assert_eq!(creative_sync_slot(8), Some(44));
        assert_eq!(creative_sync_slot(9), None);
    }
}
