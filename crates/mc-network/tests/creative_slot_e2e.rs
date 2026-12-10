//! P104 创造槽 socket e2e：0x39（Short + delimited Slot + 附魔组件）→ 服务端不崩不断线
//! + 写后单槽回读同步；`give_creative`（`/api/give?target=creative` 同一入口）→ 玩家收到
//! 可解包的 0x14 单槽包；再次回读原槽组件保真；畸形/未知组件包只丢包、流不断。
//! 开关关时同一个 0x39 被安全忽略，不产生任何单槽包。
mod common;

use common::*;
use mc_network::{give_creative, BroadcastHub, DropState, NetConfig};
use mc_protocol::packets::{self, ComponentEntry, SetContainerSlot};
use std::sync::Arc;
use std::time::Duration;

const ENCH: [(i32, i32); 2] = [(3, 2), (5, 1)];

fn creative_frame(slot: i16, item_id: i32, with_ench: bool) -> Vec<u8> {
    let mut item = packets::Slot {
        count: 1,
        item_id,
        potion: None,
        components: Vec::new(),
        removed: Vec::new(),
    };
    if with_ench {
        item.set_component(ComponentEntry::enchantments(ENCH.to_vec()));
    }
    let mut body = Vec::new();
    packets::encode_creative_slot_c2s(&packets::CreativeSlotPacket { slot, item }, &mut body);
    body
}

async fn send_frame(s: &mut tokio::net::TcpStream, id: i32, body: &[u8]) {
    mc_network::framing::write_packet(s, id, body)
        .await
        .unwrap();
}

/// 读到一条 0x14 单槽包并解包；期间其它包（KeepAlive 等）跳过。
async fn read_slot_packet(s: &mut tokio::net::TcpStream) -> SetContainerSlot {
    for _ in 0..80 {
        let (id, body) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_SET_CONTAINER_SLOT_S2C_ID {
            return SetContainerSlot::decode_body(&body).unwrap().0;
        }
    }
    panic!("no container_set_slot 0x14 from creative slot");
}

/// 畸形包之后再发一个合法 0x39，若仍有 0x14 回包则证明 TCP 流没错位、连接没断。
async fn assert_alive_by_creative_write(s: &mut tokio::net::TcpStream, slot: i16, id: i32) {
    send_frame(
        s,
        packets::PLAY_SET_CREATIVE_SLOT_C2S_ID,
        &creative_frame(slot, id, false),
    )
    .await;
    let got = read_slot_packet(s).await;
    assert_eq!(
        got.slot, slot,
        "stream still aligned after malformed packet"
    );
}

#[tokio::test]
async fn p104_creative_slot_e2e_roundtrip_and_admin_give() {
    let item_id = mc_registry::item_id("diamond_sword").unwrap() as i32;
    let drops = Arc::new(DropState::new(
        std::path::PathBuf::from("/tmp/opencode/p104-creative-e2e"),
        mc_world::DEFAULT_SEED,
    ));
    let hub = Arc::new(BroadcastHub::new());
    let cfg = NetConfig::default()
        .with_seed(mc_world::DEFAULT_SEED)
        .with_view_distance(2)
        .with_drops(Arc::clone(&drops))
        .with_hub(Arc::clone(&hub))
        .with_creative_slot(true);
    let addr = spawn_server(cfg).await;
    let mut s = login_and_join(addr, "P104Creative", 2).await;
    let conn = hub
        .find_conn_by_name("P104Creative")
        .expect("joined conn registered");

    // 1) C2S 0x39 带附魔组件（delimited 形状），服务端写 9 格状态并回读单槽同步。
    send_frame(
        &mut s,
        packets::PLAY_SET_CREATIVE_SLOT_C2S_ID,
        &creative_frame(36, item_id, true),
    )
    .await;
    let synced = read_slot_packet(&mut s).await;
    assert_eq!(synced.window_id, 0);
    assert_eq!(synced.slot, 36, "hotbar.0 => window 0 slot 36");
    assert_eq!(synced.data.item_id, item_id);
    assert_eq!(synced.data.enchantments(), Some(ENCH.to_vec()));
    assert_eq!(drops.creative_readback(conn, 0).unwrap(), synced.data);

    // 2) admin give creative（与 /api/give?target=creative 共用入口）→ 玩家收到可解包 0x14。
    let (idx, delivered) = give_creative(
        &drops,
        &hub,
        conn,
        mc_registry::item_id("stone").unwrap() as i32,
        3,
    )
    .unwrap();
    assert_eq!(idx, 1, "first empty slot after creative click");
    assert!(delivered);
    let given = read_slot_packet(&mut s).await;
    assert_eq!(given.slot, 37);
    assert_eq!(
        given.data.item_id,
        mc_registry::item_id("stone").unwrap() as i32
    );
    assert_eq!(given.data.count, 3);

    // 3) 再次读回第 0 格：附魔组件保真（give 没有覆盖它）。
    let again = drops.creative_readback(conn, 0).unwrap();
    assert_eq!(
        again.enchantments(),
        Some(ENCH.to_vec()),
        "components survive readback"
    );

    // 4) 畸形截断包只丢包；紧随其后的合法包仍能收到单槽回包（流未错位、未断线）。
    send_frame(
        &mut s,
        packets::PLAY_SET_CREATIVE_SLOT_C2S_ID,
        &[0, 36, 1, 55],
    )
    .await;
    assert_alive_by_creative_write(&mut s, 39, item_id).await;
    assert!(drops.creative_reject_count(conn) >= 1);

    let mut unknown = packets::Slot {
        count: 1,
        item_id: 55,
        potion: None,
        components: Vec::new(),
        removed: Vec::new(),
    };
    unknown.set_component(ComponentEntry::raw(777, vec![9, 8, 7]));
    let mut body = Vec::new();
    packets::encode_creative_slot_c2s(
        &packets::CreativeSlotPacket {
            slot: 38,
            item: unknown,
        },
        &mut body,
    );
    send_frame(&mut s, packets::PLAY_SET_CREATIVE_SLOT_C2S_ID, &body).await;
    let echoed = read_slot_packet(&mut s).await;
    assert_eq!(echoed.slot, 38);
    assert_eq!(
        echoed.data.component(777),
        None,
        "S2C trusted shape carries only known components"
    );
    assert_eq!(
        drops.creative_readback(conn, 2).unwrap().component(777),
        Some(&packets::ComponentValue::Raw(vec![9, 8, 7])),
        "delimited passthrough preserved in server state"
    );
    assert_alive_by_creative_write(&mut s, 40, item_id).await;
}

#[tokio::test]
async fn p104_creative_slot_disabled_is_safely_ignored() {
    let cfg = NetConfig::default().with_view_distance(2);
    let addr = spawn_server(cfg).await;
    let mut s = login_and_join(addr, "P104Off", 2).await;
    send_frame(
        &mut s,
        packets::PLAY_SET_CREATIVE_SLOT_C2S_ID,
        &creative_frame(36, 1, true),
    )
    .await;
    // 关开关不解析、不写状态、不发单槽包；读超时（而不是 EOF）说明连接仍在、包流未错位。
    match read_frame_timeout(&mut s, Duration::from_millis(800)).await {
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
        Ok((id, _)) => panic!("disabled creative slot must emit nothing, got {id:#04x}"),
        Err(e) => panic!("connection dropped with creative slot disabled: {e}"),
    }
}
