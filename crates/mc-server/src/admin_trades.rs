//! admin_trades: P108 交易后台端点（只兼容 26.3/777）。
//!
//! - `GET /api/trades`：列村民与每村民 5 条 offers（含服务端使用次数/库存）；
//! - `POST /api/trade-open {username, entity_id}`：只入队（写 DropState 会话 +
//!   `BroadcastHub::unicast` 两个 S2C 包），admin 线程绝不直写 socket。
//!
//! 400 口径与既有端点同形：坏 json / 缺字段 / 未在线 / 非村民 / 未知实体 /
//! 交易开关未开（库默认关，生产 main 开）。

use serde::Deserialize;

use super::admin::{AdminResponse, AdminState};

#[derive(Deserialize)]
struct TradeOpenReq {
    username: Option<String>,
    entity_id: Option<i32>,
}

fn require_trading(state: &AdminState) -> Result<(), AdminResponse> {
    if state.drops.trading_enabled() {
        Ok(())
    } else {
        Err(AdminResponse::err(400, "trading disabled (with_trading=false)"))
    }
}

/// `GET /api/trades`：村民快照 + 固定报价表 + 运行态（不推进任何状态）。
pub(crate) fn handle_trades_get(state: &AdminState) -> AdminResponse {
    let specs = mc_world::villager_trade_specs();
    let villagers: Vec<serde_json::Value> = state
        .drops
        .mob_snapshots()
        .into_iter()
        .filter(|m| mc_world::is_villager(m.entity_type_id))
        .map(|m| {
            // P121：补货元数据（全局 tick + 世界时间时段，只读诊断，不推进状态）。
            let meta = state.drops.trade_restock_meta(m.id);
            let now_tick = state.drops.tick_count();
            let offers: Vec<serde_json::Value> = specs
                .iter()
                .enumerate()
                .map(|(i, spec)| {
                    let st = state.drops.trade_use_state(m.id, i, spec);
                    serde_json::json!({
                        "index": i,
                        "cost_a": {"item_id": spec.cost_a.item_id, "count": spec.cost_a.count},
                        "cost_b": spec.cost_b.as_ref().map(|b| serde_json::json!({
                            "item_id": b.item_id, "count": b.count
                        })),
                        "output": {"item_id": spec.output.item_id, "count": spec.output.count},
                        "uses": st.uses,
                        "max_uses": spec.max_uses,
                        "stock": st.stock,
                        "out_of_stock": st.exhausted(spec),
                        "xp": spec.villager_xp,
                        // P121 新增（只加字段，向后兼容）：基础价即 cost_a.count 不变，
                        // 最终价/需求/特殊价取运行态。
                        // P130：本端点是无玩家上下文的全局视图，`special_price` 与
                        // `effective_cost_a_count` 只显示落盘全局项（现恒 0）；逐人
                        // 声望折价只体现在该玩家的 merchant_offers 包与结算里，
                        // 不在此全局视图聚合/猜测任何玩家身份（攻击面：不冒充身份）。
                        "effective_cost_a_count": mc_world::effective_cost_a_count(spec, &st),
                        "demand": st.demand,
                        "special_price": st.special_price,
                        "price_multiplier": spec.price_multiplier,
                    })
                })
                .collect();
            let exhausted_offers = offers
                .iter()
                .filter(|o| o["out_of_stock"].as_bool() == Some(true))
                .count();
            serde_json::json!({
                "id": m.id,
                "entity_type_id": m.entity_type_id,
                "pos": [m.pos.0, m.pos.1, m.pos.2],
                "custom_name": m.custom_name,
                "offers": offers,
                // P121 新增：补货窗口状态（次数为当前计数窗口内的有效次数）。
                "restocks_today": meta.effective_restocks(now_tick),
                "last_restock_tick": meta.last_restock_tick,
                "exhausted_offers": exhausted_offers,
                "can_restock_now": meta.can_restock_at(now_tick, state.drops.world_time().tick()),
            })
        })
        .collect();
    AdminResponse::json(
        200,
        serde_json::json!({
            "enabled": state.drops.trading_enabled(),
            "window_id": mc_protocol::packets::MERCHANT_WINDOW_ID,
            "menu_type": mc_protocol::packets::MERCHANT_MENU_TYPE_ID,
            // P121 新增（向后兼容）：补货窗口常量口径（见 mc_world::trading）。
            "restock_max_per_window": mc_world::MAX_RESTOCKS_PER_WINDOW,
            "restock_work_window": [mc_world::RESTOCK_WORK_START_TICK, mc_world::RESTOCK_WORK_END_TICK],
            "villagers": villagers,
        }),
    )
}

/// `POST /api/trade-open`：经 mc-network 唯一入口入队；返回 queued=true。
pub(crate) fn handle_trade_open_post(state: &AdminState, body: &[u8]) -> AdminResponse {
    if let Err(e) = require_trading(state) {
        return e;
    }
    let req: TradeOpenReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let username = match req.username.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(u) => u,
        None => return AdminResponse::err(400, "username required"),
    };
    let Some(entity_id) = req.entity_id else {
        return AdminResponse::err(400, "entity_id required");
    };
    match mc_network::queue_trade_open(&state.hub, &state.drops, username, entity_id) {
        Ok(conn) => AdminResponse::json(
            200,
            serde_json::json!({
                "ok": true, "queued": true,
                "username": username, "entity_id": entity_id, "conn_id": conn,
            }),
        ),
        Err(e) => AdminResponse::err(400, e),
    }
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
        let base = std::env::temp_dir().join(format!("mc-trades-ut-{}-{n}", std::process::id()));
        let drops = Arc::new(mc_network::DropState::new(base.clone(), 777));
        drops.set_mobs_enabled(true);
        drops.set_trading_enabled(enabled);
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
        HttpRequest { method: "GET".into(), path: path.into(), query: String::new(), body: Vec::new() }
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

    fn spawn_villager(st: &AdminState) -> i32 {
        st.drops.enqueue_mob_command(mc_world::MobCommand::Spawn {
            entity_type_id: mc_world::villager_entity_type_id(),
            anchor: (0.5, 66.0, 0.5),
            baby: false,
            custom_name: Some("Merchant".into()),
        });
        let (ids, _) = st.drops.drain_mob_commands(&st.mutable);
        ids[0]
    }

    #[test]
    fn trades_get_lists_villagers_and_fixed_offers() {
        let st = test_state(true);
        let empty = body_json(&route(&get("/api/trades"), &st));
        assert_eq!(empty["enabled"], true);
        assert_eq!(empty["villagers"].as_array().unwrap().len(), 0);
        let id = spawn_villager(&st);
        let full = body_json(&route(&get("/api/trades"), &st));
        let v = &full["villagers"][0];
        assert_eq!(v["id"], id);
        assert_eq!(v["custom_name"], "Merchant");
        assert_eq!(v["offers"].as_array().unwrap().len(), 5);
        assert_eq!(v["offers"][0]["uses"], 0);
        assert_eq!(v["offers"][0]["out_of_stock"], false);
        assert_eq!(v["offers"][0]["cost_a"]["count"], 4);
        // P121 新增字段：最终价=基础价（demand 为负不降价），需求/特价/倍率与补货元数据可见。
        assert_eq!(v["offers"][0]["effective_cost_a_count"], 4);
        assert_eq!(v["offers"][0]["demand"], -32);
        assert_eq!(v["offers"][0]["special_price"], 0);
        assert_eq!(v["restocks_today"], 0);
        assert_eq!(v["last_restock_tick"], serde_json::Value::Null);
        assert_eq!(v["exhausted_offers"], 0);
        assert_eq!(full["restock_max_per_window"], 2);
        assert_eq!(full["restock_work_window"], serde_json::json!([2000, 9000]));
        let _ = std::fs::remove_dir_all(st.drops.save_dir());
    }

    #[test]
    fn trade_open_only_queues_and_validates_inputs() {
        let st = test_state(true);
        let id = spawn_villager(&st);
        // 400 口径：坏 json / 缺参 / 未知实体 / 非村民 / 离线。
        assert_eq!(route(&post("/api/trade-open", "{oops"), &st).status, 400);
        assert_eq!(route(&post("/api/trade-open", r#"{"username":"A"}"#), &st).status, 400);
        assert_eq!(
            route(&post("/api/trade-open", &format!(r#"{{"username":"Ghost","entity_id":{id}}}"#)), &st).status,
            400
        );
        assert_eq!(
            route(&post("/api/trade-open", r#"{"username":"A","entity_id":9999}"#), &st).status,
            400
        );
        let (_tx, _rx) = crossbeam_channel::unbounded();
        st.hub.register_with_name(7, _tx, 2, (0.5, 66.0, 0.5), "Alice".into(), "127.0.0.1:7".into());
        // 合法开窗：只入队，DropState 会话登记，socket 由连接侧 outbox 代写。
        let r = route(&post("/api/trade-open", &format!(r#"{{"username":"Alice","entity_id":{id}}}"#)), &st);
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["queued"], true);
        assert_eq!(v["conn_id"], 7);
        assert_eq!(st.drops.trade_session(7), Some(id));
        let _ = std::fs::remove_dir_all(st.drops.save_dir());
    }

    /// P130：逐人声望不进全局视图——给某身份抬声望后，/api/trades 仍显示
    /// 全局 special_price=0 与全局最终价（基础价 4，不冒充该玩家折价）。
    #[test]
    fn trades_get_global_view_ignores_per_player_reputation() {
        let st = test_state(true);
        let id = spawn_villager(&st);
        st.drops.trade_reputation_adjust(id, "uuid-alice", 10);
        let full = body_json(&route(&get("/api/trades"), &st));
        assert_eq!(full["villagers"][0]["offers"][0]["special_price"], 0);
        assert_eq!(full["villagers"][0]["offers"][0]["effective_cost_a_count"], 4);
        let _ = std::fs::remove_dir_all(st.drops.save_dir());
    }

    #[test]
    fn trade_endpoints_reject_when_disabled() {
        let st = test_state(false);
        assert_eq!(
            route(&post("/api/trade-open", r#"{"username":"A","entity_id":1}"#), &st).status,
            400
        );
        assert_eq!(body_json(&route(&get("/api/trades"), &st))["enabled"], false);
        let _ = std::fs::remove_dir_all(st.drops.save_dir());
    }
}
