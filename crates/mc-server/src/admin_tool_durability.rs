//! admin_tool_durability: P105 后台联动（独立小模块避 `admin.rs` 预算）。
//!
//! - `GET /api/tools` 增补：每档工具的 `max_damage`（编译期取自 26.3 客户端
//!   `full/items.json`）与在线玩家手持工具的 `durability` 当前/上限快照；
//! - `POST /api/repair {username, slot}`：把指定槽的 damage 组件写 0（修满），
//!   落盘 + 全量背包单播（复用 P25 `give` 的 admin 范式）。

use serde::Deserialize;

use super::admin::{resolve_conn, AdminResponse, AdminState};
use mc_protocol::packets::ComponentEntry;
use mc_world::inventory_components::StackWithComponents;

#[derive(Deserialize)]
struct RepairReq {
    username: Option<String>,
    conn_id: Option<u64>,
    uuid: Option<String>,
    slot: Option<usize>,
}

/// `/api/tools.tools[]` 的耐久上限列；非可损耗物品为 `None`。
pub(crate) fn tool_max_damage(item_id: i32) -> Option<i32> {
    mc_world::tool_durability::tool_max_damage(item_id)
}

/// 在线玩家手持工具耐久快照（`GET /api/tools.durability`）。
pub(crate) fn durability_rows(state: &AdminState) -> Vec<serde_json::Value> {
    let mut rows = Vec::new();
    for entry in state.hub.snapshot() {
        let row = state
            .drops
            .with_inventory(entry.conn_id, |inv| {
                let idx = inv.selected_slot_index();
                let stack = inv.get_with_components(idx)?;
                let max = mc_world::tool_durability::max_damage_for(&stack)?;
                Some(serde_json::json!({
                    "conn_id": entry.conn_id,
                    "username": entry.username,
                    "slot": idx,
                    "item_id": stack.item_id,
                    "item": mc_registry::item_name(stack.item_id as u32),
                    "damage": stack.damage().unwrap_or(0),
                    "max_damage": max,
                }))
            })
            .flatten();
        if let Some(row) = row {
            rows.push(row);
        }
    }
    rows.sort_by_key(|r| r["conn_id"].as_u64().unwrap_or(0));
    rows
}

/// `POST /api/repair`：修满指定槽耐久（damage→0），落盘并给本人推全量背包同步。
pub(crate) fn handle_repair(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: RepairReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let Some(slot) = req.slot else {
        return AdminResponse::err(400, "slot required");
    };
    if slot >= mc_world::inventory::SLOT_COUNT {
        return AdminResponse::err(400, format!("slot must be 0..{}", mc_world::inventory::SLOT_COUNT));
    }
    let (conn, user) = match resolve_conn(state, req.username.as_deref(), req.conn_id, req.uuid.as_deref()) {
        Ok(v) => v,
        Err(e) => return AdminResponse::err(400, e),
    };
    let max = state
        .drops
        .with_inventory(conn, |inv| {
            let Some(mut stack) = inv.get_with_components(slot) else {
                return None;
            };
            if !mc_world::tool_durability::repair(&mut stack) {
                return None;
            }
            let max = mc_world::tool_durability::max_damage_for(&stack)?;
            inv.set_slot_with_components(slot, Some(stack));
            Some(max)
        })
        .flatten();
    let Some(max) = max else {
        return AdminResponse::err(400, "slot has no repairable tool");
    };
    state.drops.save_inventory(conn, &user);
    let delivered = match mc_network::login_route::drop_sync::build_full_inventory_body(&state.drops, conn) {
        Some(body) => state
            .hub
            .unicast(conn, mc_protocol::packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID, body),
        None => false,
    };
    AdminResponse::json(
        200,
        serde_json::json!({
            "ok": true, "conn_id": conn, "username": user, "slot": slot,
            "damage": 0, "max_damage": max, "delivered": delivered,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_world::DEFAULT_SEED;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn test_state() -> AdminState {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let base = std::env::temp_dir().join(format!("mc-admin-p105-{}-{n}", std::process::id()));
        AdminState {
            hub: Arc::new(mc_network::BroadcastHub::new()),
            drops: Arc::new(mc_network::DropState::new(base.clone(), DEFAULT_SEED)),
            mutable: Arc::new(mc_world::MutableWorld::new(DEFAULT_SEED)),
            seed: DEFAULT_SEED,
            world_dir: base.join("world"),
            view_distance: 2,
        }
    }

    fn damaged_tool(item_id: i32, damage: i32) -> StackWithComponents {
        StackWithComponents {
            item_id,
            count: 1,
            potion: None,
            components: vec![ComponentEntry::damage(damage)],
            removed: Vec::new(),
        }
    }

    #[test]
    fn repair_resets_damage_and_snapshot_reports_current_and_max() {
        let st = test_state();
        let (tx, _rx) = crossbeam_channel::unbounded();
        st.hub.register_with_name(71, tx, 2, (0.0, 64.0, 0.0), "Fixer".into(), "uuid-71".into());
        st.drops.load_inventory(71, "Fixer");
        let pick = mc_registry::item_id("minecraft:iron_pickaxe").unwrap() as i32;
        assert_eq!(tool_max_damage(pick), Some(250));
        assert_eq!(
            st.drops.with_inventory(71, |inv| {
                inv.set_slot_with_components(36, Some(damaged_tool(pick, 249)));
                inv.get_with_components(36).unwrap().damage()
            }),
            Some(Some(249))
        );
        let rows = durability_rows(&st);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["username"], "Fixer");
        assert_eq!(rows[0]["damage"], 249);
        assert_eq!(rows[0]["max_damage"], 250);
        let r = handle_repair(&st, br#"{"username":"Fixer","slot":36}"#);
        assert_eq!(r.status, 200);
        let v: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
        assert_eq!(v["damage"], 0);
        assert_eq!(v["max_damage"], 250);
        assert_eq!(v["delivered"], true);
        assert_eq!(
            st.drops.with_inventory(71, |inv| inv.get_with_components(36).unwrap().damage()),
            Some(Some(0))
        );
        // 坏请求：离线 / 缺 slot / 越界 / 空槽 / 非工具。
        assert_eq!(handle_repair(&st, br#"{"username":"Nobody","slot":36}"#).status, 400);
        assert_eq!(handle_repair(&st, br#"{"username":"Fixer"}"#).status, 400);
        assert_eq!(handle_repair(&st, br#"{"username":"Fixer","slot":99}"#).status, 400);
        assert_eq!(handle_repair(&st, br#"{"username":"Fixer","slot":0}"#).status, 400);
        st.drops.with_inventory(71, |inv| {
            inv.set_slot_with_components(37, Some(damaged_tool(
                mc_registry::item_id("minecraft:dirt").unwrap() as i32, 1,
            )));
        });
        assert_eq!(handle_repair(&st, br#"{"username":"Fixer","slot":37}"#).status, 400);
    }
}
