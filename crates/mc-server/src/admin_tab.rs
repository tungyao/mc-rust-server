//! admin_tab: P85 Tab 头尾文案 + 玩家队伍后台端点（只兼容 26.3/777）。
//!
//! 从 `admin.rs` 拆出（文件预算 2000 行，见 `scripts/check_budget.sh`）：
//! `GET|POST /api/tab`（文案模板 + 全服重发 0x7D）、`GET /api/teams`（队伍快照）、
//! `POST /api/teams`（建队广播 Create）、`POST /api/teams/members`（加减员广播
//! Add/RemovePlayers）。与 P78 `/api/say` 同口径：走 hub 直发，不走 net 开关，
//! 空服也 200（`broadcast_all` 无接收方即空操作）。包体口径见
//! `mc-protocol/src/packets/play_tab.rs` 与 `mc-network/src/tab_team.rs`。

use serde::Deserialize;

use super::admin::{AdminResponse, AdminState};

/// P85 Tab 文案请求（header/footer 模板，可只给其一；`{online}` 发送时替换为在线数）。
#[derive(Deserialize)]
struct TabReq {
    header: Option<String>,
    footer: Option<String>,
}

fn check_tab_text(s: &str) -> Result<(), AdminResponse> {
    if s.chars().count() > mc_network::TAB_TEXT_MAX_CHARS {
        return Err(AdminResponse::err(400, "text too long (max 256 chars)"));
    }
    Ok(())
}

/// P85 `GET /api/tab`：当前文案模板 + 在线数（渲染由客户端收包完成，这里只回模板）。
pub(crate) fn handle_tab_get(state: &AdminState) -> AdminResponse {
    let (header, footer) = state.hub.tab_templates();
    AdminResponse::json(
        200,
        serde_json::json!({"ok": true, "header": header, "footer": footer, "online": state.hub.len()}),
    )
}

/// P85 `POST /api/tab`：改文案模板并全服重发 0x7D（`broadcast_all` 口径，不按视距过滤）。
/// 至少给一个字段；超长 400；空串合法（空 header/footer 即清掉对应行）。
pub(crate) fn handle_tab_post(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: TabReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    if req.header.is_none() && req.footer.is_none() {
        return AdminResponse::err(400, "header or footer required");
    }
    if let Some(h) = &req.header {
        if let Err(e) = check_tab_text(h) {
            return e;
        }
    }
    if let Some(f) = &req.footer {
        if let Err(e) = check_tab_text(f) {
            return e;
        }
    }
    let (mut header, mut footer) = state.hub.tab_templates();
    if let Some(h) = req.header {
        header = h;
    }
    if let Some(f) = req.footer {
        footer = f;
    }
    state.hub.set_tab_text(header.clone(), footer.clone());
    state.hub.broadcast_tab_list();
    AdminResponse::json(
        200,
        serde_json::json!({"ok": true, "header": header, "footer": footer, "sent": state.hub.len()}),
    )
}

/// P85 建队请求（display/prefix/suffix 默认空串·display 缺省用队名；
/// 可见性/碰撞默认 `always`；color 缺省 reset；flags 默认 0；members 默认空）。
#[derive(Deserialize)]
struct TeamCreateReq {
    name: Option<String>,
    display_name: Option<String>,
    prefix: Option<String>,
    suffix: Option<String>,
    nametag_visibility: Option<String>,
    collision_rule: Option<String>,
    color: Option<i32>,
    friendly_flags: Option<i8>,
    members: Option<Vec<String>>,
}

/// P85 队员增减请求（action 只能是 `add` / `remove`）。
#[derive(Deserialize)]
struct TeamMembersReq {
    team: Option<String>,
    player: Option<String>,
    action: Option<String>,
}

fn team_view_json(v: &mc_network::TeamView) -> serde_json::Value {
    serde_json::json!({
        "name": v.name,
        "display_name": v.info.display_name,
        "prefix": v.info.prefix,
        "suffix": v.info.suffix,
        "nametag_visibility": v.info.nametag_visibility,
        "collision_rule": v.info.collision_rule,
        "color": v.info.color,
        "friendly_flags": v.info.friendly_flags,
        "members": v.members,
    })
}

/// P85 `GET /api/teams`：队伍全表（按队名排序，见 `team_snapshot`）。
pub(crate) fn handle_teams_get(state: &AdminState) -> AdminResponse {
    let teams: Vec<serde_json::Value> =
        state.hub.team_snapshot().iter().map(team_view_json).collect();
    AdminResponse::json(200, serde_json::json!({"ok": true, "count": teams.len(), "teams": teams}))
}

/// P85 `POST /api/teams`：建队并全服广播 Create（含初始队员）。
/// 400 口径：坏 json / 缺名 / 空名·超 16 字符 / 重名 / 未知可见性·碰撞值 / color 越界 / 坏队员名。
pub(crate) fn handle_teams_post(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: TeamCreateReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let name = match req.name.as_deref() {
        Some(n) if !n.is_empty() && n.chars().count() <= mc_protocol::packets::TEAM_NAME_LIMIT => n.to_string(),
        _ => return AdminResponse::err(400, "name required (1..=16 chars)"),
    };
    let nametag = req.nametag_visibility.as_deref().unwrap_or("always");
    if mc_protocol::packets::nametag_visibility_to_id(nametag).is_none() {
        return AdminResponse::err(400, "nametag_visibility must be always|never|hideForOtherTeams|hideForOwnTeam");
    }
    let collision = req.collision_rule.as_deref().unwrap_or("always");
    if mc_protocol::packets::collision_rule_to_id(collision).is_none() {
        return AdminResponse::err(400, "collision_rule must be always|never|pushOtherTeams|pushOwnTeam");
    }
    if let Some(c) = req.color {
        if !(0..=mc_protocol::packets::TEAM_COLOR_MAX).contains(&c) {
            return AdminResponse::err(400, "color must be 0..=20 (reset = omit)");
        }
    }
    let members = req.members.unwrap_or_default();
    for m in &members {
        if m.is_empty() || m.chars().count() > mc_protocol::packets::TEAM_PLAYER_NAME_LIMIT {
            return AdminResponse::err(400, "bad member name (1..=40 chars)");
        }
    }
    let info = mc_protocol::packets::TeamInfo {
        display_name: req.display_name.unwrap_or_else(|| name.clone()),
        prefix: req.prefix.unwrap_or_default(),
        suffix: req.suffix.unwrap_or_default(),
        nametag_visibility: nametag.to_string(),
        collision_rule: collision.to_string(),
        color: req.color,
        friendly_flags: req.friendly_flags.unwrap_or(0),
    };
    match state.hub.create_team(name.clone(), info, members) {
        Ok(()) => AdminResponse::json(
            200,
            serde_json::json!({"ok": true, "name": name, "sent": state.hub.len()}),
        ),
        Err(mc_network::TeamOpError::Exists(_)) => {
            AdminResponse::err(400, format!("team {name} exists"))
        }
        Err(e) => AdminResponse::err(400, format!("bad team: {e:?}")),
    }
}

/// P85 `POST /api/teams/members`：加/减队员并全服广播 AddPlayers/RemovePlayers。
/// 已在队（add）/不在队（remove）时幂等成功但零包（返回 added/removed=false）。
pub(crate) fn handle_team_members_post(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: TeamMembersReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let team = match req.team.as_deref() {
        Some(t) if !t.is_empty() => t,
        _ => return AdminResponse::err(400, "team required"),
    };
    let player = match req.player.as_deref() {
        Some(p) if !p.is_empty() && p.chars().count() <= mc_protocol::packets::TEAM_PLAYER_NAME_LIMIT => p,
        _ => return AdminResponse::err(400, "player required (1..=40 chars)"),
    };
    match req.action.as_deref() {
        Some("add") => match state.hub.add_team_members(team, &[player.to_string()]) {
            Ok(added) => AdminResponse::json(
                200,
                serde_json::json!({"ok": true, "team": team, "player": player, "action": "add",
                    "added": !added.is_empty(), "sent": state.hub.len()}),
            ),
            Err(_) => AdminResponse::err(400, format!("unknown team {team}")),
        },
        Some("remove") => match state.hub.remove_team_members(team, &[player.to_string()]) {
            Ok(removed) => AdminResponse::json(
                200,
                serde_json::json!({"ok": true, "team": team, "player": player, "action": "remove",
                    "removed": !removed.is_empty(), "sent": state.hub.len()}),
            ),
            Err(_) => AdminResponse::err(400, format!("unknown team {team}")),
        },
        _ => AdminResponse::err(400, "action must be add|remove"),
    }
}

#[cfg(test)]
mod tests {
    use super::super::admin::{route, AdminState, HttpRequest};
    use std::sync::atomic::AtomicU64;

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn test_state() -> AdminState {
        // 每个用例独立存档目录：与 `admin.rs` 的同名 helper 同形，跨模块不共用。
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let base = std::env::temp_dir().join(format!("mc-admin-tab-ut-{}-{n}", std::process::id()));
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
    fn tab_post_validates_and_broadcasts_tab_list() {
        let st = test_state();
        // 默认文案：header 与 STATUS_MOTD 同值，footer 含 {online} 占位。
        let r = route(&get("/api/tab"), &st);
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["header"], "Rust MC 26.3 (777) self-made");
        assert_eq!(v["footer"], "在线 {online} 人");
        assert_eq!(v["online"], 0);
        // 400：坏 json / 两字段全缺 / 超长（校验在前，不改模板不发包）。
        assert_eq!(route(&post("/api/tab", "{oops"), &st).status, 400);
        assert_eq!(route(&post("/api/tab", r#"{}"#), &st).status, 400);
        let long = "x".repeat(257);
        assert_eq!(route(&post("/api/tab", &format!(r#"{{"header":"{long}"}}"#)), &st).status, 400);
        assert_eq!(route(&post("/api/tab", &format!(r#"{{"footer":"{long}"}}"#)), &st).status, 400);
        // 注册两端：改文案 200 + 两端各收一个 0x7D（包体可解，footer 已渲染在线数）。
        let (atx, arx) = crossbeam_channel::unbounded();
        let (btx, brx) = crossbeam_channel::unbounded();
        st.hub.register_with_name(31, atx, 2, (0.0, 64.0, 0.0), "A".into(), "127.0.0.1:31".into());
        st.hub.register_with_name(32, btx, 2, (0.0, 64.0, 0.0), "B".into(), "127.0.0.1:32".into());
        let r = route(&post("/api/tab", r#"{"header":"Hi","footer":"on={online}"}"#), &st);
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["sent"], 2);
        for rx in [&arx, &brx] {
            let pkt = rx.try_recv().expect("tab post must broadcast_all to every conn");
            assert_eq!(pkt.id, mc_protocol::packets::PLAY_TAB_LIST_S2C_ID);
            assert_eq!(pkt.id, 0x7D);
            let (tab, used) = mc_protocol::packets::TabList::decode_body(&pkt.body).unwrap();
            assert_eq!(used, pkt.body.len());
            assert_eq!((tab.header.as_str(), tab.footer.as_str()), ("Hi", "on=2"));
        }
        // 只给一个字段时另一个保持（footer 沿用上次）。
        let r = route(&post("/api/tab", r#"{"header":"Yo"}"#), &st);
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["footer"], "on={online}");
        let pkt = arx.try_recv().unwrap();
        let (tab, _) = mc_protocol::packets::TabList::decode_body(&pkt.body).unwrap();
        assert_eq!((tab.header.as_str(), tab.footer.as_str()), ("Yo", "on=2"));
        // 空串合法（清掉对应行）。
        assert_eq!(route(&post("/api/tab", r#"{"header":"","footer":""}"#), &st).status, 200);
        let (header, footer) = st.hub.tab_templates();
        assert!(header.is_empty() && footer.is_empty());
    }

    #[test]
    fn teams_crud_validates_and_broadcasts_create_add_remove() {
        let st = test_state();
        // 默认全体队已存在（空成员）。
        let r = route(&get("/api/teams"), &st);
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["count"], 1);
        assert_eq!(v["teams"][0]["name"], "all");
        assert_eq!(v["teams"][0]["members"], serde_json::json!([]));
        // 400：坏 json / 缺名 / 空名 / 超 16 字符 / 未知可见性·碰撞 / color 越界 / 坏队员名。
        assert_eq!(route(&post("/api/teams", "{oops"), &st).status, 400);
        assert_eq!(route(&post("/api/teams", r#"{}"#), &st).status, 400);
        assert_eq!(route(&post("/api/teams", r#"{"name":""}"#), &st).status, 400);
        assert_eq!(route(&post("/api/teams", &format!(r#"{{"name":"{}"}}"#, "n".repeat(17))), &st).status, 400);
        assert_eq!(route(&post("/api/teams", r#"{"name":"t","nametag_visibility":"sometimes"}"#), &st).status, 400);
        assert_eq!(route(&post("/api/teams", r#"{"name":"t","collision_rule":"nope"}"#), &st).status, 400);
        assert_eq!(route(&post("/api/teams", r#"{"name":"t","color":21}"#), &st).status, 400);
        assert_eq!(route(&post("/api/teams", r#"{"name":"t","color":-1}"#), &st).status, 400);
        assert_eq!(route(&post("/api/teams", &format!(r#"{{"name":"t","members":["{}"]}}"#, "p".repeat(41))), &st).status, 400);
        // 注册两端：建队 200 + 两端各收 Create（含初始队员 + params 可解）。
        let (atx, arx) = crossbeam_channel::unbounded();
        let (btx, brx) = crossbeam_channel::unbounded();
        st.hub.register_with_name(31, atx, 2, (0.0, 64.0, 0.0), "A".into(), "127.0.0.1:31".into());
        st.hub.register_with_name(32, btx, 2, (0.0, 64.0, 0.0), "B".into(), "127.0.0.1:32".into());
        let r = route(
            &post("/api/teams", r#"{"name":"red","display_name":"Red","color":12,"members":["A"]}"#),
            &st,
        );
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r), serde_json::json!({"ok": true, "name": "red", "sent": 2}));
        for rx in [&arx, &brx] {
            let pkt = rx.try_recv().expect("team create must broadcast to every conn");
            assert_eq!(pkt.id, 0x6F);
            let (team, used) = mc_protocol::packets::PlayerTeam::decode_body(&pkt.body).unwrap();
            assert_eq!(used, pkt.body.len());
            assert_eq!(team.method, mc_protocol::packets::TeamMethod::Create);
            assert_eq!(team.team_name, "red");
            assert_eq!(team.players, vec!["A".to_string()]);
            let info = team.info.unwrap();
            assert_eq!(info.display_name, "Red");
            assert_eq!(info.color, Some(12));
        }
        // 重名 400 且零包。
        assert_eq!(route(&post("/api/teams", r#"{"name":"red"}"#), &st).status, 400);
        assert!(arx.try_recv().is_err() && brx.try_recv().is_err());
        // 加队员：200 + 两端各收 AddPlayers；重复加幂等零包。
        let r = route(&post("/api/teams/members", r#"{"team":"red","player":"B","action":"add"}"#), &st);
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["added"], true);
        for rx in [&arx, &brx] {
            let pkt = rx.try_recv().expect("team add must broadcast AddPlayers");
            let (team, _) = mc_protocol::packets::PlayerTeam::decode_body(&pkt.body).unwrap();
            assert_eq!(team.method, mc_protocol::packets::TeamMethod::AddPlayers);
            assert_eq!((team.team_name.as_str(), team.players), ("red", vec!["B".to_string()]));
        }
        let r = route(&post("/api/teams/members", r#"{"team":"red","player":"B","action":"add"}"#), &st);
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["added"], false);
        assert!(arx.try_recv().is_err() && brx.try_recv().is_err());
        // 减队员：200 + 两端各收 RemovePlayers；未知队伍/坏动作/缺字段 400。
        let r = route(&post("/api/teams/members", r#"{"team":"red","player":"A","action":"remove"}"#), &st);
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["removed"], true);
        for rx in [&arx, &brx] {
            let pkt = rx.try_recv().unwrap();
            let (team, _) = mc_protocol::packets::PlayerTeam::decode_body(&pkt.body).unwrap();
            assert_eq!(team.method, mc_protocol::packets::TeamMethod::RemovePlayers);
            assert_eq!(team.players, vec!["A".to_string()]);
        }
        assert_eq!(route(&post("/api/teams/members", r#"{"team":"nope","player":"A","action":"add"}"#), &st).status, 400);
        assert_eq!(route(&post("/api/teams/members", r#"{"team":"red","player":"A","action":"kick"}"#), &st).status, 400);
        assert_eq!(route(&post("/api/teams/members", r#"{"team":"red","action":"add"}"#), &st).status, 400);
        assert_eq!(route(&post("/api/teams/members", "{oops"), &st).status, 400);
        // GET 终态：red 成员只剩 B（按快照排序，all 在前）。
        let v = body_json(&route(&get("/api/teams"), &st));
        assert_eq!(v["count"], 2);
        assert_eq!(v["teams"][1]["name"], "red");
        assert_eq!(v["teams"][1]["members"], serde_json::json!(["B"]));
    }
}
