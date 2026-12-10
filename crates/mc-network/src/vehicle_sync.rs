//! vehicle_sync: P107 载具连接侧同步（只兼容 26.3/777）。
//!
//! 与 `mob_sync` 同范式：载具本体复用 `MobEntities` 池（category=Vehicle）、
//! 视距 known 复用 `mob_known`、落盘复用 redb `entities` 表（MobRecord）。
//! 本文件只做连接侧发包：
//! - 右键（C2S Interact 0x1A，双源见 play_mob 文件头）→ `SetPassengers(0x6D)`；
//!   潜行右键已骑乘的载具 → 空数组下船。单乘客 MVP。
//! - 玩家移动包（C2S 0x1E/0x1F）→ 服务端按玩家坐标/朝向更新载具，
//!   `MoveVehicle(0x3A)` 发给骑乘者本人 + 视距内已知该载具的连接。
//! - 断线：`DropState::vehicle_forget_conn` 清乘客并补全空 SetPassengers。
//!
//! 不做：物理碰撞/浮力/轨道吸附/矿车动力/多乘客（见任务报告残留）。

use crate::broadcast::chunk_of_pos;
use crate::drop_state::{DropState, PLAYER_ENTITY_ID};
use crate::login_route::login::{write_packet_any, PlayOptions};
use mc_protocol::packets;
use std::io;
use tokio::io::{AsyncRead, AsyncWrite};
use tracing::debug;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum VehicleInteractOutcome {
    /// 开关关 / 目标不存在 / 非载具 / 载具被占 / 规则不允许：无包。
    Ignored,
    Mounted { vehicle_id: i32 },
    Dismounted { vehicle_id: i32 },
}

fn set_passengers_body(vehicle_id: i32, passengers: &[i32]) -> Vec<u8> {
    let mut body = Vec::new();
    packets::SetPassengers {
        entity_id: vehicle_id,
        passengers: passengers.to_vec(),
    }
    .encode_body(&mut body);
    body
}

fn move_vehicle_body(v: &packets::MoveVehicle) -> Vec<u8> {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    body
}

/// 视者眼中的骑乘者 entity id：骑乘者自己的客户端用 LoginPlay 的 1，
/// 其它视者用 player_visibility 分配的高位对外 id（未注册时保守用 1）。
fn rider_id_for_viewer(opts: &PlayOptions, viewer: u64, rider: u64) -> i32 {
    if viewer == rider {
        return PLAYER_ENTITY_ID;
    }
    opts.hub
        .as_ref()
        .and_then(|hub| hub.player_state(rider))
        .map(|s| s.entity_id)
        .unwrap_or(PLAYER_ENTITY_ID)
}

/// C2S Interact 的载具分支：非潜行右键空车 = 上船，潜行右键自己骑的车 = 下船。
pub(crate) async fn handle_interact<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    drops: &DropState,
    act: &packets::MobInteract,
) -> io::Result<VehicleInteractOutcome> {
    if !opts.with_vehicles || !drops.vehicles_enabled() {
        return Ok(VehicleInteractOutcome::Ignored);
    }
    let Some(vehicle) = drops.mob_get(act.entity_id) else {
        return Ok(VehicleInteractOutcome::Ignored);
    };
    if !vehicle.is_vehicle() {
        return Ok(VehicleInteractOutcome::Ignored);
    }
    let current_rider = drops.vehicle_rider(vehicle.id);

    if act.sneaking {
        if current_rider != Some(opts.conn_id) {
            return Ok(VehicleInteractOutcome::Ignored);
        }
        drops.vehicle_clear_passenger(vehicle.id);
        let body = set_passengers_body(vehicle.id, &[]);
        write_packet_any(
            stream,
            packets::PLAY_SET_PASSENGERS_S2C_ID,
            &body,
            opts.threshold,
        )
        .await?;
        if let Some(hub) = &opts.hub {
            for viewer in hub.conn_ids() {
                if viewer != opts.conn_id && drops.mob_is_known(viewer, vehicle.id) {
                    hub.unicast(viewer, packets::PLAY_SET_PASSENGERS_S2C_ID, body.clone());
                }
            }
        }
        debug!("vehicle {} dismounted by conn {}", vehicle.id, opts.conn_id);
        return Ok(VehicleInteractOutcome::Dismounted {
            vehicle_id: vehicle.id,
        });
    }

    // 单乘客：占用中或本连接已在别的载具上 → 安全忽略（不踢人、不抢座）。
    if current_rider.is_some() || drops.vehicle_of_rider(opts.conn_id).is_some() {
        return Ok(VehicleInteractOutcome::Ignored);
    }
    drops.vehicle_set_passenger(vehicle.id, opts.conn_id);
    let own = set_passengers_body(vehicle.id, &[PLAYER_ENTITY_ID]);
    write_packet_any(
        stream,
        packets::PLAY_SET_PASSENGERS_S2C_ID,
        &own,
        opts.threshold,
    )
    .await?;
    if let Some(hub) = &opts.hub {
        for viewer in hub.conn_ids() {
            if viewer == opts.conn_id || !drops.mob_is_known(viewer, vehicle.id) {
                continue;
            }
            let id = rider_id_for_viewer(opts, viewer, opts.conn_id);
            let body = set_passengers_body(vehicle.id, &[id]);
            hub.unicast(viewer, packets::PLAY_SET_PASSENGERS_S2C_ID, body);
        }
    }
    debug!("vehicle {} mounted by conn {}", vehicle.id, opts.conn_id);
    Ok(VehicleInteractOutcome::Mounted {
        vehicle_id: vehicle.id,
    })
}

/// C2S 玩家移动包（Pos/PosRot）后的载具位置同步：服务端权威更新池内坐标，
/// 再发 MoveVehicle(0x3A) 给本人 + 视距内已知该载具的连接（复用 mob_known）。
/// 返回是否真的更新了载具（供 play_loop 日志/单测断言）。
pub(crate) async fn on_player_move<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    drops: &DropState,
    conn_id: u64,
    new_pos: (f64, f64, f64),
    yaw: f32,
    pitch: f32,
) -> io::Result<bool> {
    if !opts.with_vehicles || !drops.vehicles_enabled() {
        return Ok(false);
    }
    let Some(vehicle_id) = drops.vehicle_of_rider(conn_id) else {
        return Ok(false);
    };
    {
        let mut mobs = drops.mobs.lock().unwrap_or_else(|p| p.into_inner());
        // teleport 同时刷新 chunk（视距过滤）与 on_ground/vel，位置由玩家移动包驱动。
        mobs.teleport(vehicle_id, new_pos, yaw, pitch, new_pos.1);
    }
    let mv = packets::MoveVehicle {
        x: new_pos.0,
        y: new_pos.1,
        z: new_pos.2,
        yaw,
        pitch,
    };
    let body = move_vehicle_body(&mv);
    write_packet_any(
        stream,
        packets::PLAY_MOVE_VEHICLE_S2C_ID,
        &body,
        opts.threshold,
    )
    .await?;
    if let Some(hub) = &opts.hub {
        let chunk = chunk_of_pos((new_pos.0, new_pos.1, new_pos.2));
        for viewer in hub.recipients_in_view(conn_id, chunk) {
            if viewer != conn_id && drops.mob_is_known(viewer, vehicle_id) {
                hub.unicast(viewer, packets::PLAY_MOVE_VEHICLE_S2C_ID, body.clone());
            }
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bodies_are_wire_exact() {
        let body = set_passengers_body(1000, &[]);
        assert_eq!(body, vec![0xE8, 0x07, 0x00]);
        let (v, used) = packets::SetPassengers::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(v.entity_id, 1000);
        assert!(v.passengers.is_empty());

        let body = set_passengers_body(1000, &[PLAYER_ENTITY_ID]);
        let (v, _) = packets::SetPassengers::decode_body(&body).unwrap();
        assert_eq!(v.passengers, vec![1]);

        let body = move_vehicle_body(&packets::MoveVehicle {
            x: 1.5,
            y: 65.0,
            z: -2.0,
            yaw: 90.0,
            pitch: 0.0,
        });
        let (v, used) = packets::MoveVehicle::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!((v.x, v.y, v.z), (1.5, 65.0, -2.0));
        assert_eq!((v.yaw, v.pitch), (90.0, 0.0));
    }
}
