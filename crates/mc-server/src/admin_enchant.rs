//! admin_enchant: P106 `POST /api/enchant` 真附魔组件写入（不碰旧连接级开关）。
//!
//! 旧 `POST /api/tool-enchant` 保留为调试覆盖（连接级 ToolEnchant 开关），
//! 挖掘判定的优先级见 `login_route::mod`：**物品组件优先，开关仅回退**。
//! 本端点只改背包槽组件的 `enchantments`(13) + `enchantment_glint_override`(21)，
//! 写盘后给在线连接补发一次 window 0 全量（0x12）。

use crate::admin::{resolve_conn, AdminResponse, AdminState};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct EnchantReq {
    username: Option<String>,
    conn_id: Option<u64>,
    uuid: Option<String>,
    slot: usize,
    enchant: String,
    level: i32,
}

pub fn handle_enchant_post(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: EnchantReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    if req.slot >= mc_world::inventory::SLOT_COUNT {
        return AdminResponse::err(400, "slot out of range");
    }
    let Some(def) = mc_world::enchanting::def_by_name(&req.enchant) else {
        return AdminResponse::err(
            400,
            "unsupported enchant (fortune|silk_touch|protection|unbreaking)",
        );
    };
    if !(1..=def.max_level).contains(&req.level) {
        return AdminResponse::err(400, format!("level must be 1..={}", def.max_level));
    }
    let (conn, user) = match resolve_conn(
        state,
        req.username.as_deref(),
        req.conn_id,
        req.uuid.as_deref(),
    ) {
        Ok(v) => v,
        Err(e) => return AdminResponse::err(400, e),
    };
    let stack = state
        .drops
        .with_inventory(conn, |inv| {
            let Some(mut stack) = inv.get_with_components(req.slot) else {
                return None;
            };
            mc_world::enchanting::write_enchantment(&mut stack, def.holder, req.level);
            inv.set_slot_with_components(req.slot, Some(stack.clone()));
            Some(stack)
        })
        .flatten();
    let Some(stack) = stack else {
        return AdminResponse::err(400, format!("empty slot {} for conn {conn}", req.slot));
    };
    state.drops.save_inventory(conn, &user);
    let delivered =
        match mc_network::login_route::drop_sync::build_full_inventory_body(&state.drops, conn) {
            Some(body) => state.hub.unicast(
                conn,
                mc_protocol::packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID,
                body,
            ),
            None => false,
        };
    AdminResponse::json(
        200,
        serde_json::json!({
            "ok": true,
            "conn_id": conn,
            "username": user,
            "slot": req.slot,
            "enchant": def.name,
            "level": req.level,
            "holder": def.holder,
            "glint": true,
            "enchantments": stack.to_protocol_slot().enchantments().unwrap_or_default(),
            "delivered": delivered,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn test_state() -> AdminState {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let base =
            std::env::temp_dir().join(format!("mc-enchant-admin-ut-{}-{n}", std::process::id()));
        AdminState {
            hub: Arc::new(mc_network::BroadcastHub::new()),
            drops: Arc::new(mc_network::DropState::new(base.clone(), 777)),
            mutable: Arc::new(mc_world::MutableWorld::new(777)),
            seed: 777,
            world_dir: base.join("world"),
            view_distance: 2,
        }
    }

    #[test]
    fn write_component_to_backpack_slot_and_report() {
        let st = test_state();
        let (tx, _rx) = crossbeam_channel::unbounded();
        st.hub
            .register_with_name(71, tx, 2, (0.0, 64.0, 0.0), "Enchanter".into(), "x".into());
        st.drops.load_inventory(71, "Enchanter");
        let pick = mc_world::tools::PICKAXES[0].item_id;
        st.drops
            .with_inventory(71, |inv| inv.set_slot(9, Some((pick, 1))));
        let body = br#"{"username":"Enchanter","slot":9,"enchant":"fortune","level":2}"#;
        let resp = handle_enchant_post(&st, body);
        assert_eq!(resp.status, 200);
        let v: serde_json::Value = serde_json::from_slice(&resp.body).unwrap();
        assert_eq!(v["holder"], mc_world::enchanting::FORTUNE_HOLDER);
        assert_eq!(v["glint"], true);
        assert_eq!(
            v["enchantments"],
            serde_json::json!([[mc_world::enchanting::FORTUNE_HOLDER, 2]])
        );
        let slot = st
            .drops
            .with_inventory(71, |inv| inv.get_with_components(9))
            .flatten()
            .unwrap();
        let proto = slot.to_protocol_slot();
        assert_eq!(
            proto.enchantments(),
            Some(vec![(mc_world::enchanting::FORTUNE_HOLDER, 2)])
        );
        assert_eq!(proto.glint(), Some(true));
        // 旧连接级开关没被本端点改动（调试覆盖与真组件解耦）。
        assert_eq!(
            st.drops.tool_enchant(71),
            mc_world::tools::ToolEnchant::None
        );
    }

    #[test]
    fn rejects_bad_requests_and_empty_slots() {
        let st = test_state();
        for body in [
            &b"{oops"[..],
            br#"{"username":"Nobody","slot":9,"enchant":"fortune","level":1}"#,
            br#"{"username":"Nobody","slot":9,"enchant":"nope","level":1}"#,
            br#"{"username":"Nobody","slot":99,"enchant":"fortune","level":1}"#,
        ] {
            assert_eq!(handle_enchant_post(&st, body).status, 400);
        }
        let (tx, _rx) = crossbeam_channel::unbounded();
        st.hub
            .register_with_name(72, tx, 2, (0.0, 64.0, 0.0), "Empty".into(), "x".into());
        assert_eq!(
            handle_enchant_post(
                &st,
                br#"{"username":"Empty","slot":9,"enchant":"fortune","level":4}"#
            )
            .status,
            400,
            "fortune max level 3"
        );
        assert_eq!(
            handle_enchant_post(
                &st,
                br#"{"username":"Empty","slot":9,"enchant":"fortune","level":1}"#
            )
            .status,
            400,
            "empty slot"
        );
    }
}
