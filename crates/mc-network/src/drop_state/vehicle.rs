//! drop_state/vehicle: P107 载具乘客登记与断线清理（只兼容 26.3/777）。
//!
//! 载具本体复用 P102 `MobEntities` 池（category=Vehicle）与 redb `entities` 表；
//! 本文件只管 **运行时单乘客关系**（vehicle id → conn_id）与独立开关：
//! 不落盘（重启/断线没人骑），发包在 `crate::vehicle_sync`，物理不在连接侧。

use super::DropState;
use mc_protocol::packets;
use std::collections::HashMap;
use std::sync::atomic::Ordering;

impl DropState {
    /// `serve()` 从 `NetConfig.with_vehicles` 一次性注入（连接侧走 PlayOptions）。
    pub fn set_vehicles_enabled(&self, enabled: bool) {
        self.vehicles_enabled.store(enabled, Ordering::Relaxed);
    }

    pub fn vehicles_enabled(&self) -> bool {
        self.vehicles_enabled.load(Ordering::Relaxed)
    }

    fn lock_vehicle_passengers(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<i32, u64>> {
        self.vehicle_passengers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
    }

    /// 查载具当前乘客（单乘客 MVP；第二人右键会被拒绝）。
    pub fn vehicle_rider(&self, vehicle_id: i32) -> Option<u64> {
        self.lock_vehicle_passengers().get(&vehicle_id).copied()
    }

    /// 查某连接正在骑的载具（乘客移动包驱动位置用）。
    pub fn vehicle_of_rider(&self, conn_id: u64) -> Option<i32> {
        self.lock_vehicle_passengers()
            .iter()
            .find(|(_, c)| **c == conn_id)
            .map(|(v, _)| *v)
    }

    /// 登记乘客（覆盖旧值；返回被替换的旧乘客 conn_id）。
    pub fn vehicle_set_passenger(&self, vehicle_id: i32, conn_id: u64) -> Option<u64> {
        self.lock_vehicle_passengers().insert(vehicle_id, conn_id)
    }

    /// 清空某载具乘客（下船；返回原乘客 conn_id）。
    pub fn vehicle_clear_passenger(&self, vehicle_id: i32) -> Option<u64> {
        self.lock_vehicle_passengers().remove(&vehicle_id)
    }

    /// 快照（后台 `GET /api/vehicles` 展示谁在骑；只读）。
    pub fn vehicle_riders_snapshot(&self) -> Vec<(i32, u64)> {
        let mut v: Vec<_> = self
            .lock_vehicle_passengers()
            .iter()
            .map(|(id, c)| (*id, *c))
            .collect();
        v.sort();
        v
    }

    /// 断线：清掉该连接所有乘坐关系，并向已知该载具的视者补发空
    /// `SetPassengers`（下船包；不写盘、不影响载具本体）。返回清掉的 vehicle id。
    pub(crate) fn vehicle_forget_conn(&self, conn_id: u64) -> Vec<i32> {
        let cleared: Vec<i32> = {
            let mut map = self.lock_vehicle_passengers();
            let ids: Vec<i32> = map
                .iter()
                .filter(|(_, c)| **c == conn_id)
                .map(|(v, _)| *v)
                .collect();
            for id in &ids {
                map.remove(id);
            }
            ids
        };
        if cleared.is_empty() {
            return cleared;
        }
        let hub = self
            .hub
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let Some(hub) = hub {
            let mut body = Vec::new();
            for vehicle_id in &cleared {
                body.clear();
                packets::SetPassengers { entity_id: *vehicle_id, passengers: vec![] }
                    .encode_body(&mut body);
                for viewer in hub.conn_ids() {
                    if self.mob_is_known(viewer, *vehicle_id) {
                        hub.unicast(viewer, packets::PLAY_SET_PASSENGERS_S2C_ID, body.clone());
                    }
                }
            }
        }
        cleared
    }
}

#[cfg(test)]
mod tests {
    use crate::DropState;

    fn state() -> DropState {
        let dir = std::env::temp_dir().join(format!("mc-p107-vehicle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        DropState::new(dir, 777)
    }

    #[test]
    fn switch_defaults_off_and_passenger_registry_is_single_rider() {
        let ds = state();
        assert!(!ds.vehicles_enabled());
        ds.set_vehicles_enabled(true);
        assert!(ds.vehicles_enabled());
        assert!(ds.vehicle_of_rider(9).is_none());
        ds.vehicle_set_passenger(1000, 9);
        assert_eq!(ds.vehicle_rider(1000), Some(9));
        assert_eq!(ds.vehicle_of_rider(9), Some(1000));
        assert_eq!(ds.vehicle_riders_snapshot(), vec![(1000, 9)]);
        // 第二人上同一载具会覆盖（规则层 vehicle_sync 会先检查占用，不调到这里）。
        ds.vehicle_set_passenger(1000, 10);
        assert_eq!(ds.vehicle_rider(1000), Some(10));
        assert_eq!(ds.vehicle_of_rider(9), None);
        assert_eq!(ds.vehicle_clear_passenger(1000), Some(10));
        assert!(ds.vehicle_rider(1000).is_none());
        let _ = std::fs::remove_dir_all(ds.save_dir());
    }

    #[test]
    fn forget_conn_clears_riding_vehicle() {
        let ds = state();
        ds.vehicle_set_passenger(1000, 7);
        ds.vehicle_set_passenger(1001, 8);
        assert_eq!(ds.vehicle_forget_conn(7), vec![1000]);
        assert!(ds.vehicle_rider(1000).is_none());
        assert_eq!(ds.vehicle_rider(1001), Some(8));
        assert!(ds.vehicle_forget_conn(7).is_empty());
        let _ = std::fs::remove_dir_all(ds.save_dir());
    }
}
