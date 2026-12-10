//! admin_redstone: P101 `GET /api/redstone` 只读快照（拆出避 admin.rs 文件预算）。
//!
//! 范式与 `/api/world` 一致：直接读 `AdminState.mutable`（启动期 pinned 的同一
//! `Arc<MutableWorld>`），短临界区取快照后组 JSON，不写世界、不新增 POST。
//! 返回：通电红石格计数（线 power>0 / 亮灯 / 开门 / 亮火把 / 拉杆开 / 红石块 /
//! 伸出活塞，口径见 `mc_world::redstone::signal_of_visible`）与按坐标序的前 N 个样本。
use crate::admin::{AdminResponse, AdminState};

/// 样本上限（只读诊断，不全量回传）。
pub const REDSTONE_SAMPLE_LIMIT: usize = 20;

pub fn handle_redstone_get(state: &AdminState) -> AdminResponse {
    let (powered_count, samples) = state
        .mutable
        .redstone_powered_snapshot(REDSTONE_SAMPLE_LIMIT);
    let samples: Vec<serde_json::Value> = samples
        .into_iter()
        .map(|(pos, signal, block_id)| {
            serde_json::json!({
                "pos": [pos.0, pos.1, pos.2],
                "signal": signal,
                "block_id": block_id,
            })
        })
        .collect();
    AdminResponse::json(
        200,
        serde_json::json!({
            "ok": true,
            "powered_count": powered_count,
            "sample_limit": REDSTONE_SAMPLE_LIMIT,
            "samples": samples,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admin::{route, HttpRequest};
    use std::sync::Arc;

    fn test_state() -> (AdminState, Arc<mc_world::MutableWorld>) {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let base =
            std::env::temp_dir().join(format!("mc-admin-redstone-{}-{n}", std::process::id()));
        let mutable = Arc::new(mc_world::MutableWorld::new(777));
        let state = AdminState {
            hub: Arc::new(mc_network::BroadcastHub::new()),
            drops: Arc::new(mc_network::DropState::new(base.clone(), 777)),
            mutable: Arc::clone(&mutable),
            seed: 777,
            world_dir: base.join("world"),
            view_distance: 2,
        };
        (state, mutable)
    }

    fn req(method: &str, path: &str) -> HttpRequest {
        HttpRequest {
            method: method.into(),
            path: path.into(),
            query: String::new(),
            body: Vec::new(),
        }
    }

    fn body_json(resp: &AdminResponse) -> serde_json::Value {
        serde_json::from_slice(&resp.body).unwrap()
    }

    /// P101：后台只读联动——放红石块+线+灯并重算后，计数含亮灯与线，样本带坐标；
    /// POST 无写端点（404）。未通电的世界计数为 0（只读不触发重算）。
    #[test]
    fn redstone_endpoint_reports_powered_count_and_samples_readonly() {
        let (state, mutable) = test_state();
        // 空世界只读：200 且计数 0。
        let r = route(&req("GET", "/api/redstone"), &state);
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["powered_count"], 0);
        assert_eq!(v["samples"], serde_json::json!([]));

        // 布线：红石块 - 线 - 灯（y=100 空域），重算后 GET 应报告通电格。
        mutable.set(0, 100, 0, mc_world::redstone::REDSTONE_BLOCK_ID);
        mutable.set(1, 100, 0, mc_world::redstone::REDSTONE_WIRE_DEFAULT_ID);
        mutable.set(2, 100, 0, mc_world::redstone::REDSTONE_LAMP_UNLIT_ID);
        mutable.recompute_redstone_all();
        let r = route(&req("GET", "/api/redstone"), &state);
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["ok"], true);
        // 红石块 + 通电线 + 亮灯 = 3。
        assert_eq!(v["powered_count"], 3);
        let samples = v["samples"].as_array().expect("samples array");
        assert_eq!(samples.len(), 3);
        assert!(
            samples
                .iter()
                .any(|s| s["pos"] == serde_json::json!([2, 100, 0]) && s["signal"] == 15),
            "样本应含亮灯坐标: {samples:?}"
        );
        assert!(
            samples
                .iter()
                .any(|s| s["pos"] == serde_json::json!([1, 100, 0]) && s["signal"] == 15),
            "样本应含满功率线坐标: {samples:?}"
        );
        // 只读：POST 无端点。
        assert_eq!(route(&req("POST", "/api/redstone"), &state).status, 404);
    }
}
