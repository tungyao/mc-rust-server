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

    /// P131：浮力 tick 挪动过的船经现行载具同步扇出旁观者——沿用 P107
    /// `vehicle_sync::on_player_move` 口径：`MoveVehicle(0x3A)`（无 entity id
    /// 的广播包，线格式不变）发给骑乘者本人 + 视距内已知该船的连接；
    /// 空船无骑乘者时只发 known 视者。非船 id 直接跳过（普通生物仍走连接侧
    /// Teleport 差集）。只由全服唯一 ticker 在池 tick 后调用（连接侧不推进）。
    /// 已知限制：发给非骑乘视者的同型包在真客户端眼中没有实体号锚点，
    /// 旁观者对空船/他人船的吃水修正以本包为准的程度需真机复验（P107 口径沿用）。
    pub(super) fn broadcast_boat_moves(&self, moved_ids: &[i32]) {
        if moved_ids.is_empty() || !self.vehicles_enabled() {
            return;
        }
        let hub = self
            .hub
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let Some(hub) = hub else { return };
        for id in moved_ids {
            let Some(boat) = self.mob_get(*id) else {
                continue;
            };
            if !boat.is_boat() {
                continue;
            }
            let mut body = Vec::new();
            packets::MoveVehicle {
                x: boat.pos.0,
                y: boat.pos.1,
                z: boat.pos.2,
                yaw: boat.yaw,
                pitch: boat.pitch,
            }
            .encode_body(&mut body);
            let rider = self.vehicle_rider(boat.id);
            if let Some(r) = rider {
                hub.unicast(r, packets::PLAY_MOVE_VEHICLE_S2C_ID, body.clone());
            }
            let chunk = crate::broadcast::chunk_of_pos(boat.pos);
            for viewer in hub.recipients_in_view(rider.unwrap_or(0), chunk) {
                if self.mob_is_known(viewer, boat.id) {
                    hub.unicast(viewer, packets::PLAY_MOVE_VEHICLE_S2C_ID, body.clone());
                }
            }
        }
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

    /// P131：浮力挪船的 MoveVehicle(0x3A) 扇出——骑乘者本人 + known 视者都
    /// 收到新 Y；空船（无骑乘者）只发 known 视者，未知该船的连接不收。
    #[test]
    fn boat_move_broadcast_reaches_rider_and_known_viewer_only() {
        use crossbeam_channel::unbounded;
        use mc_protocol::packets;
        use std::sync::Arc;

        let ds = state();
        ds.set_vehicles_enabled(true);
        let hub = Arc::new(crate::BroadcastHub::new());
        ds.set_hub(Arc::clone(&hub));
        let (tx_rider, rx_rider) = unbounded();
        let (tx_viewer, rx_viewer) = unbounded();
        hub.register(42, tx_rider, 2, (0.5, 63.5, 0.5));
        hub.register(43, tx_viewer, 2, (0.5, 63.5, 0.5));

        let boat_ty = mc_world::spec_by_name("boat").unwrap().entity_type_id;
        {
            let mut mobs = ds.mobs.lock().unwrap();
            mobs.spawn(7000, boat_ty, (0.5, 63.0, 0.5), 63.0, false, None)
                .unwrap();
            mobs.spawn(7001, boat_ty, (0.5, 63.0, 0.5), 63.0, false, None)
                .unwrap();
            mobs.get_mut(7000).unwrap().pos.1 = 63.35;
            mobs.get_mut(7001).unwrap().pos.1 = 63.35;
        }
        ds.vehicle_set_passenger(7000, 42);
        ds.mob_mark_known(42, 7000);
        ds.mob_mark_known(43, 7000);
        ds.mob_mark_known(43, 7001); // 7001 空船：只有视者 known

        ds.broadcast_boat_moves(&[7000, 7001]);

        let rider_ys: Vec<f64> = rx_rider
            .try_iter()
            .filter(|f| f.id == packets::PLAY_MOVE_VEHICLE_S2C_ID)
            .map(|f| packets::MoveVehicle::decode_body(&f.body).unwrap().0.y)
            .collect();
        assert_eq!(rider_ys, vec![63.35], "rider gets own boat buoyancy update only");
        let viewer_ys: Vec<f64> = rx_viewer
            .try_iter()
            .filter(|f| f.id == packets::PLAY_MOVE_VEHICLE_S2C_ID)
            .map(|f| packets::MoveVehicle::decode_body(&f.body).unwrap().0.y)
            .collect();
        assert_eq!(viewer_ys.len(), 2, "known viewer gets both boats: {viewer_ys:?}");
        assert!(viewer_ys.iter().all(|y| (*y - 63.35).abs() < 1e-12));
        let _ = std::fs::remove_dir_all(ds.save_dir());
    }

    /// P131 全链路：唯一 ticker 的 physics_tick 让湖中空船浮到吃水线，
    /// 并把 MoveVehicle 新 Y 广播给 known 视者（无 socket、同步驱动）。
    #[test]
    fn physics_tick_floats_boat_and_broadcasts_move_vehicle() {
        use crossbeam_channel::unbounded;
        use mc_protocol::packets;
        use mc_world::MutableWorld;
        use std::sync::Arc;

        let ds = state();
        ds.set_vehicles_enabled(true);
        let hub = Arc::new(crate::BroadcastHub::new());
        ds.set_hub(Arc::clone(&hub));
        let (tx, rx) = unbounded();
        hub.register(44, tx, 2, (0.5, 63.65, 0.5));
        ds.mob_mark_known(44, 7002);

        let world = MutableWorld::new(777);
        for x in -2..=2 {
            for z in -2..=2 {
                world.set(x, 62, z, mc_world::STONE_BLOCK_ID);
                world.set(x, 63, z, mc_world::water_state_id(0));
                for y in 64..=70 {
                    world.set(x, y, z, mc_world::AIR_BLOCK_ID);
                }
            }
        }
        let boat_ty = mc_world::spec_by_name("boat").unwrap().entity_type_id;
        {
            let mut mobs = ds.mobs.lock().unwrap();
            // 空船：不登记乘客，直接入池（生成落点由 drain 同口径，这里直放池）。
            mobs.spawn(7002, boat_ty, (0.5, 63.0, 0.5), 63.0, false, None)
                .unwrap();
        }
        for _ in 0..20 {
            ds.physics_tick(&world);
        }
        let boat = ds.mob_get(7002).unwrap();
        let draft_y = 64.0 - mc_world::BOAT_DRAFT_OFFSET;
        assert!(
            (boat.pos.1 - draft_y).abs() < 1e-9,
            "empty boat floats to draft line via physics_tick: {}",
            boat.pos.1
        );
        let ys: Vec<f64> = rx
            .try_iter()
            .filter(|f| f.id == packets::PLAY_MOVE_VEHICLE_S2C_ID)
            .map(|f| packets::MoveVehicle::decode_body(&f.body).unwrap().0.y)
            .collect();
        assert!(!ys.is_empty(), "viewer must see MoveVehicle buoyancy updates");
        assert!(ys.windows(2).all(|w| w[1] >= w[0]), "Y rises monotonically: {ys:?}");
        assert!(
            (ys.last().unwrap() - draft_y).abs() < 1e-9,
            "last broadcast Y is the draft line: {ys:?}"
        );
        let _ = std::fs::remove_dir_all(ds.save_dir());
    }
}
