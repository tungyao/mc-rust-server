//! admin_advancements: P116 只读成就端点（只兼容 26.3/777）。
//!
//! - `GET /api/advancements`：不带身份参数时只回定义规模（总数 1866、
//!   可见树条数）与存储模式；带 `?uuid=` / `?username=`（也接受 `?identity=`，
//!   优先级 uuid > username > identity，与 `/api/stats` 同口径）查单个玩家。
//! - 数据真相源只有 P103 一份：`DropState::advancements_query_for`
//!   （redb `advancements` 表 + 进程内存镜像 `advancement_mem`，双键镜像
//!   合并取最早日期），本端点不新造任何状态、不写盘。
//! - 已知玩家（在线 / 已加载 / 有成就落盘行 / 有玩家存档之一，判定在
//!   DropState 层）返回 200：`progressed_count`（有任意 criterion 进度的
//!   成就条数）、`unlocked_count`（全部 requirements 组均满足的条数）、
//!   `criteria_granted` 与逐条明细（含每 criterion 的 `date_ms`）。
//!   离线玩家可查（查的是落盘/镜像真相源，与在线无关）。
//! - 未知玩家（无任何上述记录）400 `not found: <identity>`，错误口径与
//!   既有按玩家端点一致（400 + `{ok:false,error}`）；不带空身份参数
//!   （如 `?uuid=`）400 `username or uuid required`（同 `/api/stats`）。
//! - 降级口径：redb 模式（`storage_mode:"redb"`, `persistent:true`）旧库
//!   无 `advancements` 表视为零进度（P103 读口径），已知玩家仍 200 空列表；
//!   legacy 无 redb 模式（`storage_mode:"legacy-memory"`, `persistent:false`）
//!   进度只在进程内存，重启即丢（定义总数恒为静态表 1866，不受影响）。

use std::collections::BTreeMap;

use super::admin::{query_param, AdminResponse, AdminState};

fn frame_str(f: mc_protocol::packets::AdvancementFrame) -> &'static str {
    match f {
        mc_protocol::packets::AdvancementFrame::Task => "task",
        mc_protocol::packets::AdvancementFrame::Challenge => "challenge",
        mc_protocol::packets::AdvancementFrame::Goal => "goal",
    }
}

/// uuid 文本归一比较（大小写/连字符无关，与 hub `find_conn_by_uuid` 同口径）。
fn uuid_text_eq(a: &str, b: &str) -> bool {
    let norm = |s: &str| s.trim().replace('-', "").to_ascii_lowercase();
    !a.trim().is_empty() && norm(a) == norm(b)
}

/// `GET /api/advancements`：见模块头。
pub(crate) fn handle_advancements_get(state: &AdminState, query: &str) -> AdminResponse {
    let persistent = state.drops.has_store();
    let storage_mode = if persistent { "redb" } else { "legacy-memory" };
    let note = if persistent {
        "P103: progress read from the redb `advancements` table / in-process mirror; an old DB without that table reads as empty progress"
    } else {
        "legacy (no redb): progress is kept only in process memory and is lost on restart; definition_count is always the static P103 table"
    };
    let defs = mc_network::advancements::definitions();
    let definition_count = defs.len();
    let visible_count = defs.iter().filter(|d| d.display.is_some()).count();

    let uuid_q = query_param(query, "uuid");
    let username_q = query_param(query, "username");
    let identity_q = query_param(query, "identity");
    let any_param = uuid_q.is_some() || username_q.is_some() || identity_q.is_some();
    let pick = |v: &Option<String>| {
        v.as_ref()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let identity = pick(&uuid_q).or_else(|| pick(&username_q)).or_else(|| pick(&identity_q));

    if !any_param {
        return AdminResponse::json(
            200,
            serde_json::json!({
                "ok": true,
                "definition_count": definition_count,
                "visible_count": visible_count,
                "identity": null,
                "online": false,
                "known": false,
                "persistent": persistent,
                "storage_mode": storage_mode,
                "progressed_count": 0,
                "unlocked_count": 0,
                "criteria_granted": 0,
                "advancements": [],
                "note": note,
            }),
        );
    }
    let Some(identity) = identity else {
        return AdminResponse::err(400, "username or uuid required");
    };

    // 在线条目：username 精确匹配，或 uuid 归一匹配（与 hub 同口径）。
    let online_entry = state
        .hub
        .snapshot()
        .into_iter()
        .find(|e| e.username == identity || uuid_text_eq(&e.uuid, &identity));

    // 候选身份 = 查询身份 + 在线条目的规范 uuid/username（双键镜像合并，取最早日期）。
    let mut candidates: Vec<String> = vec![identity.clone()];
    if let Some(e) = &online_entry {
        for cand in [&e.uuid, &e.username] {
            if !cand.is_empty() && !candidates.iter().any(|c| c == cand) {
                candidates.push(cand.clone());
            }
        }
    }
    let mut merged: BTreeMap<String, BTreeMap<String, i64>> = BTreeMap::new();
    let mut any_snapshot = false;
    for cand in &candidates {
        if let Some(snap) = state.drops.advancements_query_for(cand) {
            any_snapshot = true;
            for (adv, crits) in snap {
                let slot = merged.entry(adv).or_default();
                for (crit, date) in crits {
                    let prev = slot.entry(crit).or_insert(date);
                    if date < *prev {
                        *prev = date;
                    }
                }
            }
        }
    }
    if online_entry.is_some() && !any_snapshot {
        // 在线玩家按定义已知（零进度）：读真相源空快照，不伪造任何条目。
        merged = state.drops.advancements_for(&identity);
        any_snapshot = true;
    }
    if !any_snapshot {
        return AdminResponse::err(400, format!("not found: {identity}"));
    }

    let mut rows: Vec<serde_json::Value> = Vec::new();
    let mut unlocked_count = 0usize;
    let mut criteria_granted = 0usize;
    for (adv, crits) in &merged {
        let def = mc_network::advancements::definition(adv);
        // requirements 是 AND-of-OR 组：每组任一 criterion 已得即满足该组。
        let done = def.is_some_and(|d| {
            d.requirements
                .iter()
                .all(|g| g.iter().any(|c| crits.contains_key(*c)))
        });
        if done {
            unlocked_count += 1;
        }
        criteria_granted += crits.len();
        let criteria_total = def.map(|d| d.criteria.len()).unwrap_or(crits.len());
        let criteria: Vec<serde_json::Value> = crits
            .iter()
            .map(|(name, date_ms)| serde_json::json!({"name": name, "date_ms": date_ms}))
            .collect();
        rows.push(serde_json::json!({
            "id": adv,
            "parent": def.and_then(|d| d.parent),
            "visible": def.is_some_and(|d| d.display.is_some()),
            "frame": def.and_then(|d| d.display).map(|disp| frame_str(disp.frame)),
            "done": done,
            "criteria_done": crits.len(),
            "criteria_total": criteria_total,
            "criteria": criteria,
        }));
    }

    AdminResponse::json(
        200,
        serde_json::json!({
            "ok": true,
            "definition_count": definition_count,
            "visible_count": visible_count,
            "identity": identity,
            "online": online_entry.is_some(),
            "known": true,
            "persistent": persistent,
            "storage_mode": storage_mode,
            "progressed_count": rows.len(),
            "unlocked_count": unlocked_count,
            "criteria_granted": criteria_granted,
            "advancements": rows,
            "note": note,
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

    fn test_state(drops: Arc<mc_network::DropState>) -> AdminState {
        AdminState {
            hub: Arc::new(mc_network::BroadcastHub::new()),
            drops,
            mutable: Arc::new(mc_world::MutableWorld::new(777)),
            seed: 777,
            world_dir: std::path::PathBuf::new(),
            view_distance: 2,
        }
    }

    fn legacy_state() -> AdminState {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let base = std::env::temp_dir().join(format!("mc-p116-adv-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        test_state(Arc::new(mc_network::DropState::new(base, 777)))
    }

    fn get(path: &str) -> HttpRequest {
        let (p, q) = match path.find('?') {
            Some(i) => (&path[..i], &path[i + 1..]),
            None => (path, ""),
        };
        HttpRequest {
            method: "GET".into(),
            path: p.into(),
            query: q.into(),
            body: Vec::new(),
        }
    }

    fn body_json(resp: &AdminResponse) -> serde_json::Value {
        serde_json::from_slice(&resp.body).unwrap()
    }

    fn row<'a>(v: &'a serde_json::Value, id: &str) -> &'a serde_json::Value {
        v["advancements"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap_or_else(|| panic!("row {id} missing in {v}"))
    }

    /// 无身份参数只回定义规模；未知玩家与空身份参数同既有 400 口径。
    #[test]
    fn summary_unknown_and_empty_param() {
        let st = legacy_state();
        let r = route(&get("/api/advancements"), &st);
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["ok"], true);
        assert_eq!(v["definition_count"], 1866);
        assert_eq!(v["visible_count"], 126);
        assert_eq!(v["storage_mode"], "legacy-memory");
        assert_eq!(v["persistent"], false);
        assert_eq!(v["advancements"], serde_json::json!([]));

        let r = route(&get("/api/advancements?username=Ghost"), &st);
        assert_eq!(r.status, 400);
        let v = body_json(&r);
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("not found: Ghost"), "{v}");

        assert_eq!(route(&get("/api/advancements?uuid="), &st).status, 400);
        assert_eq!(route(&get("/api/advancements?username="), &st).status, 400);
        let _ = std::fs::remove_dir_all(st.drops.save_dir());
    }

    /// 有进度：在线按 username/uuid（归一）查同一真相源；下线后仍可查
    /// （legacy 内存镜像），`online` 如实翻转，不伪造条目。
    #[test]
    fn known_player_progress_online_then_offline() {
        let st = legacy_state();
        let name = "AdvUser";
        let uuid = mc_protocol::packets::stable_offline_uuid(name).to_string();
        st.drops.load_inventory_with_uuid(1, name, &uuid);
        assert!(st.drops.grant_advancement(1, "minecraft:story/root", "crafting_table", 100));
        assert!(st.drops.grant_advancement(1, "minecraft:story/mine_stone", "get_stone", 200));
        st.hub.register_with_uuid(
            1,
            crossbeam_channel::unbounded().0,
            2,
            (0.5, 66.0, 0.5),
            name.into(),
            "127.0.0.1:1".into(),
            uuid.clone(),
        );

        let r = route(&get("/api/advancements?username=AdvUser"), &st);
        assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
        let v = body_json(&r);
        assert_eq!(v["identity"], "AdvUser");
        assert_eq!(v["online"], true);
        assert_eq!(v["known"], true);
        assert_eq!(v["definition_count"], 1866);
        assert_eq!(v["progressed_count"], 2);
        assert_eq!(v["unlocked_count"], 2);
        assert_eq!(v["criteria_granted"], 2);
        let root = row(&v, "minecraft:story/root");
        assert_eq!(root["done"], true);
        assert_eq!(root["visible"], true);
        assert_eq!(root["criteria"][0]["name"], "crafting_table");
        assert_eq!(root["criteria"][0]["date_ms"], 100);
        assert_eq!(row(&v, "minecraft:story/mine_stone")["criteria"][0]["date_ms"], 200);

        // uuid 查询（紧凑大写形态经 hub 在线条目归一到规范键）。
        let compact = uuid.replace('-', "").to_uppercase();
        let r = route(&get(&format!("/api/advancements?uuid={compact}")), &st);
        assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
        assert_eq!(body_json(&r)["progressed_count"], 2);

        // 下线（仅注销 hub；背包连接态不卸载）后仍按落盘/镜像真相源可查。
        st.hub.unregister(1);
        let r = route(&get(&format!("/api/advancements?uuid={uuid}")), &st);
        assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
        let v = body_json(&r);
        assert_eq!(v["online"], false);
        assert_eq!(v["progressed_count"], 2);
        let _ = std::fs::remove_dir_all(st.drops.save_dir());
    }

    /// redb：旧库无 `advancements` 表时已知零进度玩家 200 空列表；
    /// 有落盘行后重启（新 DropState、无内存）按 uuid 仍可查到进度；
    /// 从未有任何记录者 400。`persistent/storage_mode` 如实报 redb。
    #[test]
    fn redb_old_db_without_table_and_persisted_progress() {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let base = std::env::temp_dir().join(format!("mc-p116-adv-redb-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let store = Arc::new(mc_world::store::WorldStore::open(&base, 777).unwrap());
        assert!(!store.has_advancements("anyone"), "fresh DB has no advancements table");

        // 写方（旧玩家只存背包、从不授予成就 => 无 advancements 表；
        // 进度玩家授予一条 => 两键落 `advancements` 表）。
        let writer = Arc::new(mc_network::DropState::with_store(
            base.clone(),
            777,
            Some(Arc::clone(&store)),
        ));
        let old_uuid = mc_protocol::packets::stable_offline_uuid("OldTimer").to_string();
        writer.load_inventory_with_uuid(1, "OldTimer", &old_uuid);
        writer.save_inventory(1, "OldTimer");
        let prog_uuid = mc_protocol::packets::stable_offline_uuid("ProgUser").to_string();
        writer.load_inventory_with_uuid(2, "ProgUser", &prog_uuid);
        assert!(writer.grant_advancement(2, "minecraft:story/root", "crafting_table", 4242));
        assert!(store.has_advancements(&prog_uuid));
        assert!(!store.has_advancements(&old_uuid), "zero-progress player has no row");

        // 读方：全新内存/连接表（模拟重启），只有 redb 真相源。
        let reader = Arc::new(mc_network::DropState::with_store(
            base.clone(),
            777,
            Some(Arc::clone(&store)),
        ));
        let st = test_state(reader);

        // 旧库无表 + 已知玩家（玩家存档在）=> 200 空进度，定义总数不变。
        let r = route(&get("/api/advancements?username=OldTimer"), &st);
        assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
        let v = body_json(&r);
        assert_eq!(v["storage_mode"], "redb");
        assert_eq!(v["persistent"], true);
        assert_eq!(v["definition_count"], 1866);
        assert_eq!(v["progressed_count"], 0);
        assert_eq!(v["advancements"], serde_json::json!([]));

        // 已落盘进度离线可查（uuid 主键）。
        let r = route(&get(&format!("/api/advancements?uuid={prog_uuid}")), &st);
        assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
        let v = body_json(&r);
        assert_eq!(v["online"], false);
        assert_eq!(v["progressed_count"], 1);
        assert_eq!(row(&v, "minecraft:story/root")["criteria"][0]["date_ms"], 4242);

        // 从未有任何记录 => 400 not found（且不被空镜像污染成已知）。
        let r = route(&get("/api/advancements?username=NobodyHere"), &st);
        assert_eq!(r.status, 400);
        assert_eq!(
            route(&get("/api/advancements?username=NobodyHere"), &st).status,
            400,
            "repeated unknown query must stay unknown"
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
