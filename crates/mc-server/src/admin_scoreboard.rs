//! admin_scoreboard: P86 记分板后台端点（只兼容 26.3/777）。
//!
//! 从 `admin.rs` 拆出（文件预算 2000 行所迫）：
//! `GET /api/scoreboard`（快照：objectives + displays）、
//! `POST /api/scoreboard/objectives`（建榜广播 Create）、
//! `POST /api/scoreboard/objectives/remove`（删榜广播 Remove + 清槽）、
//! `POST /api/scoreboard/display`（设槽广播 DisplayObjective，空串清槽）、
//! `POST /api/scoreboard/scores`（增减分广播 UpdateScore）、
//! `POST /api/scoreboard/scores/reset`（P110 删分广播 ResetScore；
//! objective 省略 = 清该玩家全部分）。
//! 与 P78 `/api/say` 同口径：走 hub 直发，不走 net 开关，空服也 200
//! （`broadcast_all` 无接收方即空操作）。包体口径见
//! `mc-protocol/src/packets/play_scoreboard.rs` 与 `mc-network/src/scoreboard.rs`。

use serde::Deserialize;

use super::admin::{AdminResponse, AdminState};

/// P86 建榜请求（display_name 缺省用 name；render_type 缺省 0=Integer）。
#[derive(Deserialize)]
struct ObjectiveCreateReq {
    name: Option<String>,
    display_name: Option<String>,
    render_type: Option<i32>,
}

/// P86 删榜请求。
#[derive(Deserialize)]
struct ObjectiveRemoveReq {
    name: Option<String>,
}

/// P86 设槽请求（objective 为空串时清槽）。
#[derive(Deserialize)]
struct DisplayReq {
    slot: Option<i32>,
    objective: Option<String>,
}

/// P86 增减分请求。
#[derive(Deserialize)]
struct ScoreReq {
    objective: Option<String>,
    player: Option<String>,
    value: Option<i32>,
}

/// P110 删分请求（objective 省略/空 = 清该玩家全部分）。
#[derive(Deserialize)]
struct ScoreResetReq {
    objective: Option<String>,
    player: Option<String>,
}

/// P86 `GET /api/scoreboard`：记分板全表（objectives 按名排序，displays 按槽排序）。
pub(crate) fn handle_scoreboard_get(state: &AdminState) -> AdminResponse {
    let (objs, disp) = state.hub.scoreboard_snapshot();
    let objectives: Vec<serde_json::Value> = objs
        .iter()
        .map(|o| {
            serde_json::json!({
                "name": o.name,
                "display_name": o.info.display_name,
                "render_type": o.info.render_type as i32,
                "scores": o.scores.iter().map(|s| serde_json::json!({"player": s.entity, "value": s.value})).collect::<Vec<_>>(),
            })
        })
        .collect();
    let displays: Vec<serde_json::Value> = disp
        .iter()
        .map(|d| serde_json::json!({"slot": d.slot, "objective": d.objective}))
        .collect();
    AdminResponse::json(
        200,
        serde_json::json!({"ok": true, "count": objectives.len(), "objectives": objectives, "displays": displays}),
    )
}

/// P86 `POST /api/scoreboard/objectives`：建榜并全服广播 Create。
/// 400 口径：坏 json / 缺名 / 空名·超 16 字符 / 文案超 256 / render 非 0..=1 / 重名。
pub(crate) fn handle_objectives_post(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: ObjectiveCreateReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let name = match req.name.as_deref() {
        Some(n) if !n.is_empty() && n.chars().count() <= mc_protocol::packets::OBJECTIVE_NAME_LIMIT => {
            n.to_string()
        }
        _ => return AdminResponse::err(400, "name required (1..=16 chars)"),
    };
    let display_name = req.display_name.unwrap_or_else(|| name.clone());
    if display_name.chars().count() > mc_protocol::packets::SCOREBOARD_TEXT_MAX_CHARS {
        return AdminResponse::err(400, "display_name too long (max 256 chars)");
    }
    let render_type = match req.render_type.unwrap_or(0) {
        0 => mc_protocol::packets::RenderType::Integer,
        1 => mc_protocol::packets::RenderType::Hearts,
        _ => return AdminResponse::err(400, "render_type must be 0 (integer) or 1 (hearts)"),
    };
    let info = mc_protocol::packets::ObjectiveInfo {
        display_name,
        render_type,
        number_format: None,
    };
    match state.hub.create_objective(name.clone(), info) {
        Ok(()) => AdminResponse::json(
            200,
            serde_json::json!({"ok": true, "name": name, "sent": state.hub.len()}),
        ),
        Err(mc_network::ScoreboardOpError::Exists(_)) => {
            AdminResponse::err(400, format!("objective {name} exists"))
        }
        Err(e) => AdminResponse::err(400, format!("bad objective: {e:?}")),
    }
}

/// P86 `POST /api/scoreboard/objectives/remove`：删榜并全服广播 Remove（+清槽）。
/// 400 口径：坏 json / 缺名 / 未知榜。
pub(crate) fn handle_objectives_remove_post(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: ObjectiveRemoveReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let name = match req.name.as_deref() {
        Some(n) if !n.is_empty() => n,
        _ => return AdminResponse::err(400, "name required"),
    };
    match state.hub.remove_objective(name) {
        Ok(()) => AdminResponse::json(
            200,
            serde_json::json!({"ok": true, "name": name, "sent": state.hub.len()}),
        ),
        Err(_) => AdminResponse::err(400, format!("unknown objective {name}")),
    }
}

/// P86 `POST /api/scoreboard/display`：设槽并全服广播 DisplayObjective。
/// 400 口径：坏 json / 缺槽 / 槽越界（0..=18）/ 未知榜（非空时）。
pub(crate) fn handle_display_post(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: DisplayReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let slot = match req.slot {
        Some(s) => s,
        None => return AdminResponse::err(400, "slot required (0..=18)"),
    };
    let objective = match req.objective {
        Some(o) => o,
        None => return AdminResponse::err(400, "objective required (empty clears)"),
    };
    match state.hub.set_display_slot(slot, objective.clone()) {
        Ok(()) => AdminResponse::json(
            200,
            serde_json::json!({"ok": true, "slot": slot, "objective": objective, "sent": state.hub.len()}),
        ),
        Err(mc_network::ScoreboardOpError::BadSlot(_)) => {
            AdminResponse::err(400, "slot must be 0..=18")
        }
        Err(mc_network::ScoreboardOpError::UnknownObjective(_)) => {
            AdminResponse::err(400, format!("unknown objective {objective}"))
        }
        Err(e) => AdminResponse::err(400, format!("bad display: {e:?}")),
    }
}

/// P86 `POST /api/scoreboard/scores`：增减分并全服广播 UpdateScore。
/// 400 口径：坏 json / 缺榜·缺人 / 坏名 / 未知榜。
pub(crate) fn handle_scores_post(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: ScoreReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let objective = match req.objective.as_deref() {
        Some(o) if !o.is_empty() => o,
        _ => return AdminResponse::err(400, "objective required"),
    };
    let player = match req.player.as_deref() {
        Some(p) if !p.is_empty() && p.chars().count() <= mc_protocol::packets::SCORE_ENTITY_NAME_LIMIT => {
            p.to_string()
        }
        _ => return AdminResponse::err(400, "player required (1..=40 chars)"),
    };
    let value = match req.value {
        Some(v) => v,
        None => return AdminResponse::err(400, "value required"),
    };
    match state.hub.set_score(objective, player.clone(), value) {
        Ok(()) => AdminResponse::json(
            200,
            serde_json::json!({"ok": true, "objective": objective, "player": player, "value": value, "sent": state.hub.len()}),
        ),
        Err(mc_network::ScoreboardOpError::UnknownObjective(_)) => {
            AdminResponse::err(400, format!("unknown objective {objective}"))
        }
        Err(e) => AdminResponse::err(400, format!("bad score: {e:?}")),
    }
}

/// P110 `POST /api/scoreboard/scores/reset`：删分并全服广播 ResetScore。
/// objective 省略或空串 = 清该玩家全部分；给出时须为已知榜且分存在。
/// 400 口径：坏 json / 缺玩家 / 坏名 / 未知榜 / 未知分。
pub(crate) fn handle_scores_reset_post(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: ScoreResetReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let player = match req.player.as_deref() {
        Some(p) if !p.is_empty() && p.chars().count() <= mc_protocol::packets::SCORE_ENTITY_NAME_LIMIT => {
            p.to_string()
        }
        _ => return AdminResponse::err(400, "player required (1..=40 chars)"),
    };
    let objective = req.objective.as_deref().filter(|o| !o.is_empty());
    match state.hub.remove_score(objective, &player) {
        Ok(()) => AdminResponse::json(
            200,
            serde_json::json!({"ok": true, "player": player,
                "objective": objective, "sent": state.hub.len()}),
        ),
        Err(mc_network::ScoreboardOpError::UnknownObjective(_)) => {
            AdminResponse::err(400, format!("unknown objective {}", objective.unwrap_or("")))
        }
        Err(mc_network::ScoreboardOpError::UnknownScore(_)) => {
            AdminResponse::err(400, format!("unknown score for {player}"))
        }
        Err(e) => AdminResponse::err(400, format!("bad reset: {e:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::super::admin::{route, AdminState, HttpRequest};
    use std::sync::atomic::AtomicU64;

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn test_state() -> AdminState {
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let base = std::env::temp_dir().join(format!("mc-admin-scoreboard-ut-{n}-{}", std::process::id()));
        AdminState {
            hub: std::sync::Arc::new(mc_network::BroadcastHub::new()),
            drops: std::sync::Arc::new(mc_network::DropState::new(base.clone(), 777)),
            mutable: std::sync::Arc::new(mc_world::MutableWorld::new(777)),
            seed: 777,
            world_dir: base.join("world"),
            view_distance: 2,
        }
    }

    fn get(path: &str) -> HttpRequest {
        let (path, query) = match path.find('?') {
            Some(i) => (path[..i].to_string(), path[i + 1..].to_string()),
            None => (path.to_string(), String::new()),
        };
        HttpRequest { method: "GET".into(), path, query, body: Vec::new() }
    }

    fn post(path: &str, body: &str) -> HttpRequest {
        HttpRequest { method: "POST".into(), path: path.into(), query: String::new(), body: body.as_bytes().to_vec() }
    }

    fn body_json(resp: &super::super::admin::AdminResponse) -> serde_json::Value {
        serde_json::from_slice(&resp.body).unwrap()
    }

    #[test]
    fn scoreboard_get_starts_empty() {
        let st = test_state();
        let r = route(&get("/api/scoreboard"), &st);
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["count"], 0);
        assert_eq!(v["objectives"], serde_json::json!([]));
        assert_eq!(v["displays"], serde_json::json!([]));
    }

    #[test]
    fn objectives_crud_validates_and_broadcasts_create_remove() {
        let st = test_state();
        // 400：坏 json / 缺名 / 空名 / 超 16 / render 越界 / 文案超长。
        assert_eq!(route(&post("/api/scoreboard/objectives", "{oops"), &st).status, 400);
        assert_eq!(route(&post("/api/scoreboard/objectives", r#"{}"#), &st).status, 400);
        assert_eq!(route(&post("/api/scoreboard/objectives", r#"{"name":""}"#), &st).status, 400);
        assert_eq!(
            route(&post("/api/scoreboard/objectives", &format!(r#"{{"name":"{}"}}"#, "n".repeat(17))), &st)
                .status,
            400
        );
        assert_eq!(
            route(&post("/api/scoreboard/objectives", r#"{"name":"t","render_type":2}"#), &st).status,
            400
        );
        assert_eq!(
            route(
                &post("/api/scoreboard/objectives", &format!(r#"{{"name":"t","display_name":"{}"}}"#, "x".repeat(257))),
                &st
            )
            .status,
            400
        );
        // 注册两端：建榜 200 + 两端各收 Create（包体可解）。
        let (atx, arx) = crossbeam_channel::unbounded();
        let (btx, brx) = crossbeam_channel::unbounded();
        st.hub.register_with_name(31, atx, 2, (0.0, 64.0, 0.0), "A".into(), "127.0.0.1:31".into());
        st.hub.register_with_name(32, btx, 2, (0.0, 64.0, 0.0), "B".into(), "127.0.0.1:32".into());
        let r = route(&post("/api/scoreboard/objectives", r#"{"name":"obj","display_name":"Board"}"#), &st);
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r), serde_json::json!({"ok": true, "name": "obj", "sent": 2}));
        for rx in [&arx, &brx] {
            let pkt = rx.try_recv().expect("create must broadcast to every conn");
            assert_eq!(pkt.id, 0x6C);
            let (v, used) = mc_protocol::packets::SetObjective::decode_body(&pkt.body).unwrap();
            assert_eq!(used, pkt.body.len());
            assert_eq!(v.mode, mc_protocol::packets::ObjectiveMode::Add);
            assert_eq!(v.objective_name, "obj");
            assert_eq!(v.info.unwrap().display_name, "Board");
        }
        // 重名 400 且零包。
        assert_eq!(
            route(&post("/api/scoreboard/objectives", r#"{"name":"obj"}"#), &st).status,
            400
        );
        assert!(arx.try_recv().is_err() && brx.try_recv().is_err());
        // 删榜 200 + 两端各收 Remove。
        let r = route(&post("/api/scoreboard/objectives/remove", r#"{"name":"obj"}"#), &st);
        assert_eq!(r.status, 200);
        for rx in [&arx, &brx] {
            let pkt = rx.try_recv().unwrap();
            assert_eq!(pkt.id, 0x6C);
            let (v, _) = mc_protocol::packets::SetObjective::decode_body(&pkt.body).unwrap();
            assert_eq!(v.mode, mc_protocol::packets::ObjectiveMode::Remove);
        }
        assert_eq!(route(&post("/api/scoreboard/objectives/remove", r#"{"name":"obj"}"#), &st).status, 400);
        assert_eq!(route(&post("/api/scoreboard/objectives/remove", "{oops"), &st).status, 400);
        // GET 终态空。
        let v = body_json(&route(&get("/api/scoreboard"), &st));
        assert_eq!(v["count"], 0);
    }

    #[test]
    fn display_and_scores_validate_and_broadcast() {
        let st = test_state();
        let (atx, arx) = crossbeam_channel::unbounded();
        let (btx, brx) = crossbeam_channel::unbounded();
        st.hub.register_with_name(31, atx, 2, (0.0, 64.0, 0.0), "A".into(), "127.0.0.1:31".into());
        st.hub.register_with_name(32, btx, 2, (0.0, 64.0, 0.0), "B".into(), "127.0.0.1:32".into());
        // 先建榜（广播 Create，两端先消费掉）。
        assert_eq!(route(&post("/api/scoreboard/objectives", r#"{"name":"obj"}"#), &st).status, 200);
        for rx in [&arx, &brx] {
            let _ = rx.try_recv().unwrap();
        }
        // 400：坏 json / 缺槽 / 槽越界 / 缺榜 / 未知榜。
        assert_eq!(route(&post("/api/scoreboard/display", "{oops"), &st).status, 400);
        assert_eq!(route(&post("/api/scoreboard/display", r#"{"objective":"obj"}"#), &st).status, 400);
        assert_eq!(route(&post("/api/scoreboard/display", r#"{"slot":19,"objective":"obj"}"#), &st).status, 400);
        assert_eq!(route(&post("/api/scoreboard/display", r#"{"slot":1}"#), &st).status, 400);
        assert_eq!(route(&post("/api/scoreboard/display", r#"{"slot":1,"objective":"nope"}"#), &st).status, 400);
        // 设槽 200 + 两端各收 DisplayObjective（0x64 可解）。
        let r = route(&post("/api/scoreboard/display", r#"{"slot":1,"objective":"obj"}"#), &st);
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["sent"], 2);
        for rx in [&arx, &brx] {
            let pkt = rx.try_recv().expect("display must broadcast");
            assert_eq!(pkt.id, 0x64);
            let (v, used) = mc_protocol::packets::DisplayObjective::decode_body(&pkt.body).unwrap();
            assert_eq!(used, pkt.body.len());
            assert_eq!((v.slot, v.objective_name.as_str()), (1, "obj"));
        }
        // 400：坏 json / 缺榜·缺人 / 坏人名 / 未知榜 / 缺分。
        assert_eq!(route(&post("/api/scoreboard/scores", "{oops"), &st).status, 400);
        assert_eq!(route(&post("/api/scoreboard/scores", r#"{"player":"A","value":1}"#), &st).status, 400);
        assert_eq!(route(&post("/api/scoreboard/scores", r#"{"objective":"obj","value":1}"#), &st).status, 400);
        assert_eq!(
            route(&post("/api/scoreboard/scores", &format!(r#"{{"objective":"obj","player":"{}","value":1}}"#, "p".repeat(41))), &st)
                .status,
            400
        );
        assert_eq!(
            route(&post("/api/scoreboard/scores", r#"{"objective":"nope","player":"A","value":1}"#), &st).status,
            400
        );
        assert_eq!(
            route(&post("/api/scoreboard/scores", r#"{"objective":"obj","player":"A"}"#), &st).status,
            400
        );
        // 设分 200 + 两端各收 UpdateScore（0x70 可解，负分合法）。
        let r = route(&post("/api/scoreboard/scores", r#"{"objective":"obj","player":"A","value":-5}"#), &st);
        assert_eq!(r.status, 200);
        for rx in [&arx, &brx] {
            let pkt = rx.try_recv().unwrap();
            assert_eq!(pkt.id, 0x70);
            let (v, _) = mc_protocol::packets::UpdateScore::decode_body(&pkt.body).unwrap();
            assert_eq!((v.entity_name.as_str(), v.value), ("A", -5));
        }
        // GET 终态：1 榜 1 分 1 槽。
        let v = body_json(&route(&get("/api/scoreboard"), &st));
        assert_eq!(v["count"], 1);
        assert_eq!(v["objectives"][0]["name"], "obj");
        assert_eq!(v["objectives"][0]["scores"][0]["player"], "A");
        assert_eq!(v["displays"][0]["slot"], 1);
        // 清槽：空串合法，两端收空 DisplayObjective。
        assert_eq!(route(&post("/api/scoreboard/display", r#"{"slot":1,"objective":""}"#), &st).status, 200);
        for rx in [&arx, &brx] {
            let pkt = rx.try_recv().unwrap();
            let (v, _) = mc_protocol::packets::DisplayObjective::decode_body(&pkt.body).unwrap();
            assert!(v.objective_name.is_empty());
        }
    }

    /// P110：删分端点 400 全形 + 单榜/全清两种 200，两端各收 0x50 可解，GET 终态清空。
    #[test]
    fn scores_reset_validates_and_broadcasts() {
        let st = test_state();
        let (atx, arx) = crossbeam_channel::unbounded();
        let (btx, brx) = crossbeam_channel::unbounded();
        st.hub.register_with_name(31, atx, 2, (0.0, 64.0, 0.0), "A".into(), "127.0.0.1:31".into());
        st.hub.register_with_name(32, btx, 2, (0.0, 64.0, 0.0), "B".into(), "127.0.0.1:32".into());
        assert_eq!(route(&post("/api/scoreboard/objectives", r#"{"name":"obj"}"#), &st).status, 200);
        assert_eq!(route(&post("/api/scoreboard/objectives", r#"{"name":"other"}"#), &st).status, 200);
        for rx in [&arx, &brx] {
            while rx.try_recv().is_ok() {}
        }
        assert_eq!(route(&post("/api/scoreboard/scores", r#"{"objective":"obj","player":"A","value":5}"#), &st).status, 200);
        assert_eq!(route(&post("/api/scoreboard/scores", r#"{"objective":"other","player":"A","value":7}"#), &st).status, 200);
        for rx in [&arx, &brx] {
            while rx.try_recv().is_ok() {}
        }
        // 400：坏 json / 缺玩家 / 空玩家 / 超长玩家 / 未知榜 / 未知分。
        assert_eq!(route(&post("/api/scoreboard/scores/reset", "{oops"), &st).status, 400);
        assert_eq!(route(&post("/api/scoreboard/scores/reset", r#"{}"#), &st).status, 400);
        assert_eq!(route(&post("/api/scoreboard/scores/reset", r#"{"player":""}"#), &st).status, 400);
        assert_eq!(
            route(&post("/api/scoreboard/scores/reset", &format!(r#"{{"player":"{}"}}"#, "p".repeat(41))), &st).status,
            400
        );
        assert_eq!(
            route(&post("/api/scoreboard/scores/reset", r#"{"objective":"nope","player":"A"}"#), &st).status,
            400
        );
        assert_eq!(
            route(&post("/api/scoreboard/scores/reset", r#"{"objective":"obj","player":"Nobody"}"#), &st).status,
            400
        );
        assert!(arx.try_recv().is_err() && brx.try_recv().is_err());
        // 单榜删分 200 + 两端各收 0x50（objective=obj）。
        let r = route(&post("/api/scoreboard/scores/reset", r#"{"objective":"obj","player":"A"}"#), &st);
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["sent"], 2);
        for rx in [&arx, &brx] {
            let pkt = rx.try_recv().unwrap();
            assert_eq!(pkt.id, 0x50);
            let (v, used) = mc_protocol::packets::ResetScore::decode_body(&pkt.body).unwrap();
            assert_eq!(used, pkt.body.len());
            assert_eq!((v.entity_name.as_str(), v.objective_name.as_deref()), ("A", Some("obj")));
        }
        // 省略 objective = 清全部（A 只剩 other/7）。
        let r = route(&post("/api/scoreboard/scores/reset", r#"{"player":"A"}"#), &st);
        assert_eq!(r.status, 200);
        for rx in [&arx, &brx] {
            let pkt = rx.try_recv().unwrap();
            assert_eq!(pkt.id, 0x50);
            let (v, _) = mc_protocol::packets::ResetScore::decode_body(&pkt.body).unwrap();
            assert_eq!((v.entity_name.as_str(), v.objective_name), ("A", None));
        }
        let v = body_json(&route(&get("/api/scoreboard"), &st));
        assert_eq!(v["objectives"][0]["scores"], serde_json::json!([]));
        assert_eq!(v["objectives"][1]["scores"], serde_json::json!([]));
    }
}
