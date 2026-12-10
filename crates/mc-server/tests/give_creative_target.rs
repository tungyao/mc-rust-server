//! P104 `/api/give` 新增 `target=creative|survival` 端到端（从 admin.rs 拆出，文件预算）。
//! creative：写 9 格创造栏 + unicast 可解包的 0x14 单槽包；
//! 旧默认（无 target）：完全保持 survival 的 add_item + 0x12 全量同步 + 响应形状。
use mc_server::admin::{route, AdminResponse, AdminState, HttpRequest};
use std::sync::atomic::{AtomicU64, Ordering};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn state() -> AdminState {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let base = std::env::temp_dir().join(format!("mc-p104-give-{}-{n}", std::process::id()));
    AdminState {
        hub: std::sync::Arc::new(mc_network::BroadcastHub::new()),
        drops: std::sync::Arc::new(mc_network::DropState::new(base.clone(), 777)),
        mutable: std::sync::Arc::new(mc_world::MutableWorld::new(777)),
        seed: 777,
        world_dir: base.join("world"),
        view_distance: 2,
    }
}

fn post(body: &str) -> HttpRequest {
    HttpRequest {
        method: "POST".into(),
        path: "/api/give".into(),
        query: String::new(),
        body: body.as_bytes().to_vec(),
    }
}

fn json(resp: &AdminResponse) -> serde_json::Value {
    serde_json::from_slice(&resp.body).unwrap()
}

#[test]
fn p104_give_target_creative_writes_state_and_sends_decodable_slot_packet() {
    let st = state();
    let (tx, rx) = crossbeam_channel::unbounded::<mc_network::QueuedPacket>();
    st.hub.register_with_name(
        31,
        tx,
        2,
        (0.0, 64.0, 0.0),
        "Creative".into(),
        "127.0.0.1:31".into(),
    );
    st.drops.load_inventory(31, "Creative");
    let sword = mc_registry::item_id("minecraft:diamond_sword").unwrap() as i32;

    let r = route(
        &post(
            r#"{"username":"Creative","item":"minecraft:diamond_sword","count":2,"target":"creative"}"#,
        ),
        &st,
    );
    assert_eq!(r.status, 200);
    assert_eq!(
        json(&r),
        serde_json::json!({"ok": true, "target": "creative", "slot": 0, "leftover": 0, "delivered": true})
    );
    assert_eq!(st.drops.creative_readback(31, 0).unwrap().item_id, sword);
    let pkt = rx.try_recv().expect("creative give must unicast one 0x14");
    assert_eq!(pkt.id, mc_protocol::packets::PLAY_SET_CONTAINER_SLOT_S2C_ID);
    let (sent, used) = mc_protocol::packets::SetContainerSlot::decode_body(&pkt.body).unwrap();
    assert_eq!(used, pkt.body.len());
    assert_eq!(
        sent.slot, 36,
        "creative slot 0 maps to window-0 hotbar slot 36"
    );
    assert_eq!(sent.data.item_id, sword);
    assert_eq!(sent.data.count, 2);

    // 非法 target 400，且不改创造栏。
    let bad = route(
        &post(r#"{"username":"Creative","item":"stone","target":"nope"}"#),
        &st,
    );
    assert_eq!(bad.status, 400);
    assert_eq!(st.drops.creative_readback(31, 0).unwrap().item_id, sword);

    // 旧默认（无 target）= survival：仍是 Content 全量同步，响应无 target 字段，创造栏不变。
    let r = route(
        &post(r#"{"username":"Creative","item":"stone","count":1}"#),
        &st,
    );
    assert_eq!(r.status, 200);
    assert!(
        json(&r).get("target").is_none(),
        "legacy response shape unchanged"
    );
    let pkt = rx.try_recv().expect("survival give must unicast one 0x12");
    assert_eq!(
        pkt.id,
        mc_protocol::packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID
    );
    assert_eq!(st.drops.creative_readback(31, 0).unwrap().item_id, sword);

    let _ = std::fs::remove_dir_all(&st.drops.save_dir());
}

#[test]
fn p104_give_target_survival_explicit_keeps_legacy_behavior() {
    let st = state();
    let (tx, rx) = crossbeam_channel::unbounded::<mc_network::QueuedPacket>();
    st.hub.register_with_name(
        32,
        tx,
        2,
        (0.0, 64.0, 0.0),
        "Survivor".into(),
        "127.0.0.1:32".into(),
    );
    st.drops.load_inventory(32, "Survivor");
    let r = route(
        &post(r#"{"username":"Survivor","item":"stone","count":3,"target":"survival"}"#),
        &st,
    );
    assert_eq!(r.status, 200);
    assert_eq!(
        json(&r),
        serde_json::json!({"ok": true, "leftover": 0, "delivered": true})
    );
    let pkt = rx.try_recv().unwrap();
    assert_eq!(
        pkt.id,
        mc_protocol::packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID
    );
    assert_eq!(
        st.drops.creative_readback(32, 0),
        None,
        "survival target never touches creative slots"
    );
    let _ = std::fs::remove_dir_all(&st.drops.save_dir());
}
