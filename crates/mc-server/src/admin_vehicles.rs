//! admin_vehicles: P107 载具后台端点（只兼容 26.3/777）。
//!
//! - `POST /api/vehicle-spawn` `{type, pos?}`：只入队
//!   `DropState::enqueue_mob_command`（与 `/api/mob-spawn` 同范式），落子由
//!   全服唯一 ticker / 连接侧 tick drain 执行；admin 线程不直写 socket/池。
//!   `type` 取 `boat`（777 无裸 boat，映射到 oak_boat）/`oak_boat`/`minecart`；
//!   `pos` 可选 `[x,y,z]`，缺省出生点旁。
//! - `GET /api/vehicles`：池内 category=Vehicle 的快照 + 当前乘客 conn_id。
//!
//! 400 口径同既有端点：坏 json / 缺 type / 未支持类型 / 非法 pos / 载具开关关。

use serde::Deserialize;

use super::admin::{AdminResponse, AdminState};

#[derive(Deserialize)]
struct VehicleSpawnReq {
    #[serde(rename = "type")]
    vehicle_type: Option<String>,
    /// 可选绝对坐标 [x, y, z]（有限数）；缺省出生点旁。
    pos: Option<[f64; 3]>,
}

fn require_vehicles(state: &AdminState) -> Result<(), AdminResponse> {
    if state.drops.vehicles_enabled() {
        Ok(())
    } else {
        Err(AdminResponse::err(
            400,
            "vehicles disabled (with_vehicles=false)",
        ))
    }
}

/// `POST /api/vehicle-spawn`：解析类型/坐标后只入队，返回 queued（最终 entity_id
/// 由 drain 分配，结果见 `GET /api/vehicles`）。
pub(crate) fn handle_vehicle_spawn_post(state: &AdminState, body: &[u8]) -> AdminResponse {
    if let Err(e) = require_vehicles(state) {
        return e;
    }
    let req: VehicleSpawnReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let name = match req
        .vehicle_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(n) => n,
        None => return AdminResponse::err(400, "type required"),
    };
    let Some(spec) = mc_world::spec_by_name(name) else {
        return AdminResponse::err(400, format!("unsupported vehicle type: {name}"));
    };
    if !matches!(spec.category, mc_world::MobCategory::Vehicle) {
        return AdminResponse::err(400, format!("not a vehicle type: {name}"));
    }
    let anchor = match req.pos {
        Some(p) => {
            if !p.iter().all(|v| v.is_finite()) {
                return AdminResponse::err(400, "pos must be finite");
            }
            (p[0], p[1], p[2])
        }
        None => {
            let spawn = state.mutable.spawn_pos();
            (
                spawn.0 as f64 + 0.5 + 2.0,
                spawn.1 as f64,
                spawn.2 as f64 + 0.5,
            )
        }
    };
    state
        .drops
        .enqueue_mob_command(mc_world::MobCommand::Spawn {
            entity_type_id: spec.entity_type_id,
            anchor,
            baby: false,
            custom_name: None,
        });
    AdminResponse::json(
        200,
        serde_json::json!({
            "ok": true,
            "queued": true,
            "type": spec.name,
            "entity_type_id": spec.entity_type_id,
            "anchor": [anchor.0, anchor.1, anchor.2],
        }),
    )
}

/// `GET /api/vehicles`：载具快照（不 drain、不推进物理；开关关时如实报 enabled=false）。
pub(crate) fn handle_vehicles_get(state: &AdminState) -> AdminResponse {
    let vehicles: Vec<serde_json::Value> = state
        .drops
        .mob_snapshots()
        .iter()
        .filter(|m| m.is_vehicle())
        .map(|m| {
            serde_json::json!({
                "id": m.id,
                "type": m.type_name(),
                "entity_type_id": m.entity_type_id,
                "pos": [m.pos.0, m.pos.1, m.pos.2],
                "yaw": m.yaw,
                "pitch": m.pitch,
                "passenger": state.drops.vehicle_rider(m.id),
            })
        })
        .collect();
    AdminResponse::json(
        200,
        serde_json::json!({
            "ok": true,
            "enabled": state.drops.vehicles_enabled(),
            "count": vehicles.len(),
            "pending": state.drops.mob_pending_len(),
            "vehicles": vehicles,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admin::{route, HttpRequest};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn test_state(enabled: bool) -> AdminState {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let base = std::env::temp_dir().join(format!("mc-vehicles-ut-{}-{n}", std::process::id()));
        let drops = Arc::new(mc_network::DropState::new(base.clone(), 777));
        drops.set_vehicles_enabled(enabled);
        AdminState {
            hub: Arc::new(mc_network::BroadcastHub::new()),
            drops,
            mutable: Arc::new(mc_world::MutableWorld::new(777)),
            seed: 777,
            world_dir: base.join("world"),
            view_distance: 2,
        }
    }

    fn get(path: &str) -> HttpRequest {
        HttpRequest {
            method: "GET".into(),
            path: path.into(),
            query: String::new(),
            body: Vec::new(),
        }
    }

    fn post(path: &str, body: &str) -> HttpRequest {
        HttpRequest {
            method: "POST".into(),
            path: path.into(),
            query: String::new(),
            body: body.as_bytes().to_vec(),
        }
    }

    fn body_json(resp: &AdminResponse) -> serde_json::Value {
        serde_json::from_slice(&resp.body).unwrap()
    }

    #[test]
    fn vehicle_spawn_queue_and_list_via_routes() {
        let st = test_state(true);
        // 400：坏 json / 缺 type / 生物类型（猪不是载具）/ 非法 pos。
        assert_eq!(route(&post("/api/vehicle-spawn", "{oops"), &st).status, 400);
        assert_eq!(route(&post("/api/vehicle-spawn", "{}"), &st).status, 400);
        assert_eq!(
            route(&post("/api/vehicle-spawn", r#"{"type":"pig"}"#), &st).status,
            400
        );
        assert_eq!(
            route(&post("/api/vehicle-spawn", r#"{"type":"boat","pos":[1,2]}"#), &st).status,
            400
        );

        let r = route(&post("/api/vehicle-spawn", r#"{"type":"boat","pos":[10,70,20]}"#), &st);
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["queued"], true);
        assert_eq!(v["type"], "boat");
        assert_eq!(
            v["entity_type_id"],
            mc_registry::entity_id("minecraft:oak_boat").unwrap()
        );
        // 只入队：GET 仍为空但 pending=1。
        let list = body_json(&route(&get("/api/vehicles"), &st));
        assert_eq!(list["count"], 0);
        assert_eq!(list["pending"], 1);
        assert_eq!(list["enabled"], true);

        // ticker drain 后可见；猪等生物不会混进 /api/vehicles。
        st.drops.drain_mob_commands(&st.mutable);
        let list = body_json(&route(&get("/api/vehicles"), &st));
        assert_eq!(list["count"], 1);
        assert_eq!(list["vehicles"][0]["type"], "boat");
        let pos = list["vehicles"][0]["pos"].as_array().unwrap();
        assert_eq!(
            (pos[0].as_f64().unwrap(), pos[1].as_f64().unwrap(), pos[2].as_f64().unwrap()),
            (10.0, 70.0, 20.0)
        );
        let boat_id = list["vehicles"][0]["id"].as_i64().unwrap() as i32;
        st.drops.vehicle_set_passenger(boat_id, 42);
        assert_eq!(
            body_json(&route(&get("/api/vehicles"), &st))["vehicles"][0]["passenger"],
            serde_json::json!(42)
        );

        // 矿车独立类型。
        assert_eq!(
            route(&post("/api/vehicle-spawn", r#"{"type":"minecart"}"#), &st).status,
            200
        );
        st.drops.drain_mob_commands(&st.mutable);
        assert_eq!(body_json(&route(&get("/api/vehicles"), &st))["count"], 2);
        let _ = std::fs::remove_dir_all(st.drops.save_dir());
    }

    #[test]
    fn vehicle_endpoints_reject_when_disabled() {
        let st = test_state(false);
        assert_eq!(
            route(&post("/api/vehicle-spawn", r#"{"type":"boat"}"#), &st).status,
            400
        );
        let list = body_json(&route(&get("/api/vehicles"), &st));
        assert_eq!(list["enabled"], false);
        assert_eq!(list["count"], 0);
        let _ = std::fs::remove_dir_all(st.drops.save_dir());
    }
}
