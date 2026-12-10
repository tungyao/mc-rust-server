//! login_route/creative_slot: P104 创造槽连接侧入口（C2S 0x39 → 9 格状态 → 单槽回同步）。
//!
//! 布局双源与包 ID 三方依据见 `mc_protocol::packets::play_creative_slot` 文件头；
//! 此处只负责：开关门 → 安全解码 → 写 per-conn 状态 → 回读 → S2C 窗口 0 单槽包。
//! 任何解码失败/槽号越界都只丢该包（节流 debug），绝不断线；关开关零解析零发包。
//!
//! S2C 复用 `container_set_slot` 0x14（wiki：window 0 的 36..45 即使在创造/其它窗口打开
//! 时也允许更新），槽号 36+i 对应 9 格快捷栏第 i 格；Slot 用可信 `encode_body`。
//! 服务端状态保留 delimited 透传的未知组件（读回保真）；S2C 只发本服可信解码器能完整
//! 解出的组件（P100 口径），避免未知 id 进入可信包导致客户端/自测解包失败。

use super::login::{write_packet_any, PlayOptions};
use crate::broadcast::BroadcastHub;
use crate::drop_state::creative::creative_sync_slot;
use crate::drop_state::DropState;
use mc_protocol::packets::{
    creative_hotbar_index, data_component_name, decode_creative_slot_c2s, decode_trusted_payload,
    CreativeSlotPacket, SetContainerSlot, Slot, PLAY_SET_CONTAINER_SLOT_S2C_ID,
};
use tokio::io::{AsyncRead, AsyncWrite};
use tracing::debug;

/// 窗口 0 = 玩家背包（与既有背包同步一致）；创造快捷栏映射到其中 36..44。
const PLAYER_INVENTORY_WINDOW_ID: i32 = 0;
/// 创造发放的单栈上限（P100 max_stack_size 合法域上界 1..=99）。
const CREATIVE_GIVE_MAX_STACK: i32 = 99;

/// 处理 C2S 0x39。返回是否真的写入并回同步了一格。
/// 写失败（socket 断开）向上抛 io 错误，由 play_loop 统一清理；解码错误只丢包。
pub async fn handle_creative_slot_c2s<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    uuid: &uuid::Uuid,
    payload: &[u8],
) -> std::io::Result<bool> {
    // 开关关：连解码都不做（0x39 仍安全忽略），包流/日志都不变。
    if !opts.with_creative_slot {
        return Ok(false);
    }
    let Some(drops) = &opts.drops else {
        return Ok(false);
    };
    let pkt: CreativeSlotPacket = match decode_creative_slot_c2s(payload) {
        Ok((pkt, _)) => pkt,
        Err(e) => {
            if drops.creative_note_reject(opts.conn_id) {
                debug!("play uuid={uuid} bad creative slot 0x39 dropped (no disconnect): {e}");
            }
            return Ok(false);
        }
    };
    let Some(index) = creative_hotbar_index(pkt.slot) else {
        if drops.creative_note_reject(opts.conn_id) {
            debug!(
                "play uuid={uuid} creative slot {} outside 9-slot hotbar, ignored",
                pkt.slot
            );
        }
        return Ok(false);
    };
    drops.creative_set(opts.conn_id, index, pkt.item);
    // 写后回读：用服务端权威状态组 S2C 包（客户端预测与服务端不一致时以回读为准）。
    let Some(readback) = drops.creative_readback(opts.conn_id, index) else {
        return Ok(false);
    };
    let Some(protocol_slot) = creative_sync_slot(index) else {
        return Ok(false);
    };
    let body = encode_creative_slot_sync(protocol_slot, &readback);
    write_packet_any(
        stream,
        PLAY_SET_CONTAINER_SLOT_S2C_ID,
        &body,
        opts.threshold,
    )
    .await?;
    Ok(true)
}

/// S2C 可信形状只发本服能完整解码的组件（P100 存储层同口径）：
/// delimited 入口透传的未知 id / 无网络 codec 的复杂载荷留在服务端状态里，
/// 但不会写进可信包，避免客户端解不了包或本服自测解码失败。
fn sanitize_for_s2c(item: &Slot) -> Slot {
    let mut out = item.clone();
    out.components.retain(|e| {
        let payload = e.payload_bytes();
        matches!(decode_trusted_payload(e.type_id, &payload), Ok((_, used)) if used == payload.len())
    });
    out.removed.retain(|id| data_component_name(*id).is_some());
    out
}

/// 组 S2C `container_set_slot` 0x14 包体：window 0 + state 0 + Short 槽号 + 可信 Slot。
pub fn encode_creative_slot_sync(protocol_slot: i16, item: &Slot) -> Vec<u8> {
    let mut body = Vec::new();
    SetContainerSlot {
        window_id: PLAYER_INVENTORY_WINDOW_ID,
        state_id: 0,
        slot: protocol_slot,
        data: sanitize_for_s2c(item),
    }
    .encode_body(&mut body);
    body
}

/// 管理发放到创造快捷栏：写状态 + 向在线连接排队单槽 S2C 包。
/// 返回 `(9 格下标, unicast 是否成功)`；离线 conn 返回 None。
/// 第一空格优先，全满则覆盖 0 格（调用方响应里给出写入格号）。
/// 与 `/api/give` 的 survival 分支共用同一 item_id/count 解析，旧默认行为不变。
pub fn give_creative(
    drops: &DropState,
    hub: &BroadcastHub,
    conn_id: u64,
    item_id: i32,
    count: i32,
) -> Option<(usize, bool)> {
    if drops.with_inventory(conn_id, |_| ()).is_none() {
        return None;
    }
    let index = drops.creative_first_empty_or_zero(conn_id);
    let slot = Slot {
        count: count.clamp(1, CREATIVE_GIVE_MAX_STACK),
        item_id,
        potion: None,
        components: Vec::new(),
        removed: Vec::new(),
    };
    drops.creative_set(conn_id, index, slot.clone());
    let protocol_slot = creative_sync_slot(index)?;
    let body = encode_creative_slot_sync(protocol_slot, &slot);
    let delivered = hub.unicast(conn_id, PLAY_SET_CONTAINER_SLOT_S2C_ID, body);
    Some((index, delivered))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broadcast::QueuedPacket;
    use mc_protocol::packets::ComponentEntry;

    #[test]
    fn p104_sync_body_decodes_and_keeps_components() {
        let mut item = Slot {
            count: 1,
            item_id: 55,
            potion: None,
            components: Vec::new(),
            removed: Vec::new(),
        };
        item.set_component(ComponentEntry::enchantments(vec![(3, 2)]));
        let body = encode_creative_slot_sync(44, &item);
        let (got, used) = SetContainerSlot::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got.window_id, 0);
        assert_eq!(got.slot, 44);
        assert_eq!(got.data, item);
        assert_eq!(got.data.enchantments(), Some(vec![(3, 2)]));
    }

    #[test]
    fn p104_give_creative_writes_state_and_queues_packet() {
        let drops = DropState::new(
            std::path::PathBuf::from("/tmp/opencode/p104-creative-give"),
            7,
        );
        let hub = BroadcastHub::new();
        // 无在线 conn：离线返回 None（与 /api/give 口径一致）。
        assert!(give_creative(&drops, &hub, 999, 1, 1).is_none());
        // 建一个 conn 背包登记（give 用 with_inventory 判在线）。
        drops.load_inventory(5, "giver");
        let (tx, rx) = crossbeam_channel::unbounded::<QueuedPacket>();
        hub.register(5, tx, 2, (0.0, 0.0, 0.0));
        let (idx, delivered) = give_creative(&drops, &hub, 5, 55, 640).unwrap();
        assert_eq!(idx, 0);
        assert!(delivered);
        let readback = drops.creative_readback(5, idx).unwrap();
        assert_eq!(readback.item_id, 55);
        assert_eq!(readback.count, 99, "creative give clamps to max stack size");
        // 第二次发放落到下一空格，不覆盖第一格。
        let (idx2, _) = give_creative(&drops, &hub, 5, 1, 1).unwrap();
        assert_eq!(idx2, 1);
        assert_eq!(drops.creative_readback(5, 0).unwrap().item_id, 55);
        // 注册侧收到的是可解包的 0x14（组件为空）。
        let pkt = rx.try_recv().expect("creative give must queue one packet");
        assert_eq!(pkt.id, PLAY_SET_CONTAINER_SLOT_S2C_ID);
        let (sent, used) = SetContainerSlot::decode_body(&pkt.body).unwrap();
        assert_eq!(used, pkt.body.len());
        assert_eq!(sent.slot, 36);
        assert_eq!(sent.data, readback);
    }
}
