//! admin_mobs: P102 生物后台端点（只兼容 26.3/777）。
//!
//! 从 `admin.rs` 拆出（文件预算）：
//! - `POST /api/mob-spawn` `{type, category?, near?, baby?, custom_name?}`：只入队
//!   （`DropState::enqueue_mob_command`），落子由全服 ticker / 连接侧 mob tick
//!   drain 执行并经差集同步发包——admin 线程绝不直写 socket、也不直接落子池。
//!   P109：`category:"hostile"` 才能生成敌对（僵尸/骷髅/蜘蛛）；P120 加苦力怕
//!   （同走 `hostile_spec_by_name`，进池后由敌对 AI 点火引爆）；不传 category
//!   仍按 P102 被动语义（传 `"type":"zombie"` 不指定类别依旧 400）。
//!   P116：`category:"villager"` 生成村民（`mc_world::villager_spec()` 的
//!   类别是独立的 `Villager`，此前面板生成不了村民、交易列表只能列池里已有的）；
//!   形状与 passive/hostile 完全一致，进池后 `/api/mobs` 列出、
//!   `/api/trades` 与 `/api/trade-open` 按既有口径工作。
//! - `POST /api/mob-kill` `{id}` 或 `{all:true}`：同样只入队清除（不掉落）。
//! - `GET /api/mobs`：当前池快照列表（类型/坐标/hp 等）。
//!
//! 400 口径与既有端点同形：坏 json / 缺 type / 未支持的实体类型 /
//! `near` 用户不在线 / kill 缺 id 与 all / 生物开关未开（库默认关，
//! 生产 main 开）。

use serde::Deserialize;

use super::admin::{AdminResponse, AdminState};

#[derive(Deserialize)]
struct MobSpawnReq {
    #[serde(rename = "type")]
    mob_type: Option<String>,
    /// P109：`"hostile"` 生成敌对；P116：`"villager"` 生成村民；
    /// 缺省/`"passive"` 保持 P102 被动语义。
    category: Option<String>,
    near: Option<String>,
    #[serde(default)]
    baby: bool,
    custom_name: Option<String>,
}

#[derive(Deserialize)]
struct MobKillReq {
    id: Option<i32>,
    #[serde(default)]
    all: bool,
}

fn require_mobs(state: &AdminState) -> Result<(), AdminResponse> {
    if state.drops.mobs_enabled() {
        Ok(())
    } else {
        Err(AdminResponse::err(400, "mobs disabled (with_mobs=false)"))
    }
}

/// `POST /api/mob-spawn`：解析类型与锚点后只入队，返回 queued（最终 entity_id
/// 由 drain 时分配，结果见 `GET /api/mobs`）。
pub(crate) fn handle_mob_spawn_post(state: &AdminState, body: &[u8]) -> AdminResponse {
    if let Err(e) = require_mobs(state) {
        return e;
    }
    let req: MobSpawnReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let name = match req
        .mob_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(n) => n,
        None => return AdminResponse::err(400, "type required"),
    };
    let category = req
        .category
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("passive")
        .to_ascii_lowercase();
    let spec =
        match category.as_str() {
            "passive" => mc_world::spec_by_name(name)
                .filter(|s| s.category == mc_world::MobCategory::Passive),
            "hostile" => mc_world::hostile_spec_by_name(name),
            // P116：村民类别独立（`villager_spec().category == Villager`），同被动口径按名查规格再验类别。
            "villager" => mc_world::spec_by_name(name)
                .filter(|s| s.category == mc_world::MobCategory::Villager),
            _ => None,
        };
    let Some(spec) = spec else {
        return AdminResponse::err(
            400,
            format!("unsupported mob type: {name} (category={category})"),
        );
    };
    // 锚点：near 在线玩家脚边（+2 格东），缺省出生点脚边（同一偏移口径）。
    let anchor = match req.near.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(user) => {
            let Some(conn) = state.hub.find_conn_by_name(user) else {
                return AdminResponse::err(400, format!("offline: {user}"));
            };
            let Some((pos, _radius)) = state.hub.conn_pos(conn) else {
                return AdminResponse::err(400, format!("offline: {user}"));
            };
            (pos.0 + 2.0, pos.1, pos.2)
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
    let custom_name = req.custom_name.filter(|s| !s.trim().is_empty());
    state
        .drops
        .enqueue_mob_command(mc_world::MobCommand::Spawn {
            entity_type_id: spec.entity_type_id,
            anchor,
            baby: req.baby,
            custom_name,
        });
    AdminResponse::json(
        200,
        serde_json::json!({
            "ok": true,
            "queued": true,
            "type": spec.name,
            "category": spec.category.as_str(),
            "entity_type_id": spec.entity_type_id,
            "anchor": [anchor.0, anchor.1, anchor.2],
            "baby": req.baby,
        }),
    )
}

/// `POST /api/mob-kill`：`{all:true}` 清全部，否则按 id 清一只（不掉落）。
pub(crate) fn handle_mob_kill_post(state: &AdminState, body: &[u8]) -> AdminResponse {
    if let Err(e) = require_mobs(state) {
        return e;
    }
    let req: MobKillReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    if req.all {
        state
            .drops
            .enqueue_mob_command(mc_world::MobCommand::KillAll);
        return AdminResponse::json(
            200,
            serde_json::json!({"ok": true, "queued": true, "all": true}),
        );
    }
    match req.id {
        Some(id) => {
            state
                .drops
                .enqueue_mob_command(mc_world::MobCommand::Kill { id });
            AdminResponse::json(
                200,
                serde_json::json!({"ok": true, "queued": true, "id": id}),
            )
        }
        None => AdminResponse::err(400, "id or all=true required"),
    }
}

/// `GET /api/mobs`：池快照（不 drain、不推进物理；开关关时如实报 enabled=false）。
pub(crate) fn handle_mobs_get(state: &AdminState) -> AdminResponse {
    let mobs: Vec<serde_json::Value> = state
        .drops
        .mob_snapshots()
        .iter()
        .map(|m| {
            serde_json::json!({
                "id": m.id,
                "type": m.type_name(),
                "category": m.category().map(|c| c.as_str()),
                "entity_type_id": m.entity_type_id,
                "pos": [m.pos.0, m.pos.1, m.pos.2],
                "anchor": [m.anchor.0, m.anchor.1, m.anchor.2],
                "yaw": m.yaw,
                "pitch": m.pitch,
                "hp": m.hp,
                "max_hp": m.max_hp(),
                "baby": m.baby,
                "custom_name": m.custom_name,
                "age_ticks": m.age_ticks,
            })
        })
        .collect();
    AdminResponse::json(
        200,
        serde_json::json!({
            "ok": true,
            "enabled": state.drops.mobs_enabled(),
            "count": mobs.len(),
            "pending": state.drops.mob_pending_len(),
            "mobs": mobs,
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
        let base = std::env::temp_dir().join(format!("mc-mobs-ut-{}-{n}", std::process::id()));
        let drops = Arc::new(mc_network::DropState::new(base.clone(), 777));
        drops.set_mobs_enabled(enabled);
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

    /// P102：spawn 只入队（池仍空），ticker drain 后 GET 可见；kill 入队清除；
    /// 未支持类型/离线 near/缺参/开关关一律 400（admin 不直写 socket 的边界由代码结构保证）。
    #[test]
    fn mob_spawn_queue_kill_and_list_via_routes() {
        let st = test_state(true);
        // 400 口径：坏 json / 缺 type / 未支持类型（zombie 不在被动表）/ near 离线 / kill 缺参。
        assert_eq!(route(&post("/api/mob-spawn", "{oops"), &st).status, 400);
        assert_eq!(
            route(&post("/api/mob-spawn", r#"{"near":"Ghost"}"#), &st).status,
            400
        );
        assert_eq!(
            route(&post("/api/mob-spawn", r#"{"type":"zombie"}"#), &st).status,
            400
        );
        assert_eq!(
            route(
                &post("/api/mob-spawn", r#"{"type":"pig","near":"Ghost"}"#),
                &st
            )
            .status,
            400
        );
        assert_eq!(route(&post("/api/mob-kill", r#"{}"#), &st).status, 400);

        // 注册 near 玩家后合法 spawn：只入队，GET 仍为空但 pending=1。
        st.hub.register_with_name(
            7,
            crossbeam_channel::unbounded().0,
            2,
            (0.5, 66.0, 0.5),
            "Farmer".into(),
            "127.0.0.1:7".into(),
        );
        let r = route(
            &post("/api/mob-spawn", r#"{"type":"pig","near":"Farmer"}"#),
            &st,
        );
        assert_eq!(
            r.status,
            200,
            "spawn should queue: {}",
            String::from_utf8_lossy(&r.body)
        );
        let v = body_json(&r);
        assert_eq!(v["queued"], true);
        assert_eq!(v["type"], "pig");
        assert_eq!(
            v["entity_type_id"],
            mc_registry::entity_id("minecraft:pig").unwrap()
        );
        let list = body_json(&route(&get("/api/mobs"), &st));
        assert_eq!(
            list["count"], 0,
            "queued spawn must not appear before drain"
        );
        assert_eq!(list["pending"], 1);
        assert_eq!(list["enabled"], true);

        // 模拟 ticker drain 后池内出现猪（hp=10）。
        let (spawned, _) = st.drops.drain_mob_commands(&st.mutable);
        assert_eq!(spawned.len(), 1);
        let list = body_json(&route(&get("/api/mobs"), &st));
        assert_eq!(list["count"], 1);
        let mob = &list["mobs"][0];
        assert_eq!(mob["id"], spawned[0]);
        assert_eq!(mob["type"], "pig");
        assert_eq!(mob["hp"], 10.0);
        assert_eq!(mob["baby"], false);

        // kill by id：入队后 drain 清除（不掉落语义在池层，清掉即不可见）。
        let r = route(
            &post("/api/mob-kill", &format!(r#"{{"id":{}}}"#, spawned[0])),
            &st,
        );
        assert_eq!(r.status, 200);
        let (_, killed) = st.drops.drain_mob_commands(&st.mutable);
        assert_eq!(killed, spawned);
        assert_eq!(body_json(&route(&get("/api/mobs"), &st))["count"], 0);

        // 再生成一只并 all 清除。
        assert_eq!(
            route(
                &post("/api/mob-spawn", r#"{"type":"minecraft:chicken"}"#),
                &st
            )
            .status,
            200
        );
        st.drops.drain_mob_commands(&st.mutable);
        assert_eq!(
            body_json(&route(&get("/api/mobs"), &st))["mobs"][0]["type"],
            "chicken"
        );
        assert_eq!(
            route(&post("/api/mob-kill", r#"{"all":true}"#), &st).status,
            200
        );
        st.drops.drain_mob_commands(&st.mutable);
        assert_eq!(body_json(&route(&get("/api/mobs"), &st))["count"], 0);
    }

    #[test]
    fn mob_endpoints_reject_when_disabled() {
        let st = test_state(false);
        assert_eq!(
            route(&post("/api/mob-spawn", r#"{"type":"pig"}"#), &st).status,
            400
        );
        assert_eq!(
            route(&post("/api/mob-kill", r#"{"all":true}"#), &st).status,
            400
        );
        let list = body_json(&route(&get("/api/mobs"), &st));
        assert_eq!(list["enabled"], false);
        assert_eq!(list["count"], 0);
        let _ = std::fs::remove_dir_all(st.drops.save_dir());
    }

    /// P109：category 缺省仍是 P102 被动语义；`category:"hostile"` 才能生成敌对，
    /// GET 列表带 category 字段；未知类别 400。
    #[test]
    fn hostile_category_spawn_and_list() {
        let st = test_state(true);
        assert_eq!(
            route(&post("/api/mob-spawn", r#"{"type":"zombie"}"#), &st).status,
            400,
            "old no-category request keeps P102 semantics"
        );
        assert_eq!(
            route(
                &post("/api/mob-spawn", r#"{"type":"zombie","category":"weird"}"#),
                &st
            )
            .status,
            400
        );
        let r = route(
            &post(
                "/api/mob-spawn",
                r#"{"type":"zombie","category":"hostile"}"#,
            ),
            &st,
        );
        assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
        let v = body_json(&r);
        assert_eq!(v["category"], "hostile");
        assert_eq!(
            v["entity_type_id"],
            mc_registry::entity_id("minecraft:zombie").unwrap()
        );
        let r = route(
            &post(
                "/api/mob-spawn",
                r#"{"type":"minecraft:skeleton","category":"hostile"}"#,
            ),
            &st,
        );
        assert_eq!(r.status, 200);
        assert_eq!(st.drops.mob_pending_len(), 2);
        st.drops.drain_mob_commands(&st.mutable);
        let list = body_json(&route(&get("/api/mobs"), &st));
        assert_eq!(list["count"], 2);
        let cats: Vec<&str> = list["mobs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["category"].as_str().unwrap())
            .collect();
        assert_eq!(cats, vec!["hostile", "hostile"]);
        let _ = std::fs::remove_dir_all(st.drops.save_dir());
    }

    /// P120：苦力怕走 `category:"hostile"` 同一入口进池（type id 查生成表=32，
    /// 类别 hostile；不带 category 仍按被动语义 400）。
    #[test]
    fn creeper_hostile_category_spawn() {
        let st = test_state(true);
        assert_eq!(
            route(&post("/api/mob-spawn", r#"{"type":"creeper"}"#), &st).status,
            400,
            "creeper without category keeps passive semantics"
        );
        let r = route(
            &post(
                "/api/mob-spawn",
                r#"{"type":"creeper","category":"hostile"}"#,
            ),
            &st,
        );
        assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
        let v = body_json(&r);
        assert_eq!(v["category"], "hostile");
        assert_eq!(v["type"], "creeper");
        assert_eq!(
            v["entity_type_id"],
            mc_registry::entity_id("minecraft:creeper").unwrap()
        );
        let (spawned, _) = st.drops.drain_mob_commands(&st.mutable);
        assert_eq!(spawned.len(), 1);
        let mob = st.drops.mob_get(spawned[0]).expect("creeper in pool");
        assert_eq!(mob.category(), Some(mc_world::MobCategory::Hostile));
        assert!(mob.is_creeper());
        let _ = std::fs::remove_dir_all(st.drops.save_dir());
    }

    /// P116：`category:"villager"` 与 passive/hostile 同一请求形状；进池后
    /// `/api/mobs` 列为 villager、`/api/trades` 可见、`/api/trade-open` 可开窗。
    /// 不带 category 的 villager 请求仍走被动语义（400），类别配错类型/未知类别也 400。
    #[test]
    fn villager_category_spawn_list_and_trade() {
        let st = test_state(true);
        st.drops.set_trading_enabled(true);
        assert_eq!(
            route(&post("/api/mob-spawn", r#"{"type":"villager"}"#), &st).status,
            400,
            "old no-category request keeps passive semantics"
        );
        assert_eq!(
            route(
                &post("/api/mob-spawn", r#"{"type":"pig","category":"villager"}"#),
                &st
            )
            .status,
            400,
            "villager category must reject non-villager types"
        );
        assert_eq!(
            route(
                &post(
                    "/api/mob-spawn",
                    r#"{"type":"villager","category":"weird"}"#
                ),
                &st
            )
            .status,
            400
        );
        let r = route(
            &post(
                "/api/mob-spawn",
                r#"{"type":"minecraft:villager","category":"villager"}"#,
            ),
            &st,
        );
        assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
        let v = body_json(&r);
        assert_eq!(v["category"], "villager");
        assert_eq!(v["type"], "villager");
        assert_eq!(v["entity_type_id"], mc_world::villager_entity_type_id());
        assert_eq!(st.drops.mob_pending_len(), 1);
        let (spawned, _) = st.drops.drain_mob_commands(&st.mutable);
        assert_eq!(spawned.len(), 1);
        let list = body_json(&route(&get("/api/mobs"), &st));
        assert_eq!(list["count"], 1);
        assert_eq!(list["mobs"][0]["type"], "villager");
        assert_eq!(list["mobs"][0]["category"], "villager");
        assert_eq!(list["mobs"][0]["hp"], 20.0);
        // 交易卡：后端生成的村民必须在 /api/trades 中可列、且能开交易窗。
        let trades = body_json(&route(&get("/api/trades"), &st));
        assert_eq!(trades["villagers"].as_array().unwrap().len(), 1);
        assert_eq!(trades["villagers"][0]["id"], spawned[0]);
        let (ttx, _trx) = crossbeam_channel::unbounded();
        st.hub.register_with_name(
            7,
            ttx,
            2,
            (0.5, 66.0, 0.5),
            "Trader".into(),
            "127.0.0.1:7".into(),
        );
        let r = route(
            &post(
                "/api/trade-open",
                &format!(r#"{{"username":"Trader","entity_id":{}}}"#, spawned[0]),
            ),
            &st,
        );
        assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
        assert_eq!(body_json(&r)["queued"], true);
        assert_eq!(st.drops.trade_session(7), Some(spawned[0]));
        let _ = std::fs::remove_dir_all(st.drops.save_dir());
    }
}
