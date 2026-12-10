//! play_creative_slot: C2S `set_creative_mode_slot`（0x39）codec（P104，只兼容 26.3/777）。
//!
//! 布局双源确认（动手前逐条核对，不猜字节）：
//! - 源A（26.3 反编译官方映射源码，`ServerboundSetCreativeModeSlotPacket.java`）：
//!   `record(short slotNum, ItemStack itemStack)`，`STREAM_CODEC = composite(ByteBufCodecs.SHORT,
//!   ItemStack.validatedStreamCodec(ItemStack.OPTIONAL_UNTRUSTED_STREAM_CODEC))`。
//!   `ItemStack.java`：`OPTIONAL_UNTRUSTED_STREAM_CODEC = createOptionalStreamCodec(
//!   DataComponentPatch.DELIMITED_STREAM_CODEC)`；`createOptionalStreamCodec` 先读 VarInt count，
//!   count<=0 即空栈并结束，否则 Item VarInt + patch。
//!   `DataComponentPatch.java`：`DELIMITED_STREAM_CODEC` 每条 added = `type VarInt + len VarInt +
//!   len 字节载荷`，再读 removed 的 type VarInt（positiveCount/negativeCount 先各 VarInt）。
//!   —— 即 `Slot::decode_body_delimited` 的形状。
//! - 源B（Pumpkin master e05410e 只读参照）：
//!   `pumpkin-protocol/src/java/server/play/set_creative_slot.rs`：`slot: i16`，
//!   `read` 在 >=1.20.5 用 `get_u16_be() as i16`（等同 BE short），在 >=1.21.5 用
//!   `ItemStackSerializer::read_length_prefixed_optional`；
//!   `codec/item_stack_seralizer.rs::read_length_prefixed_component` 明确 `id VarInt + byte_len VarInt
//!   + byte_len 字节`，与源A DELIMITED 逐字节同构。
//! - 源C（minecraft.wiki 26.3 Play 包表）：`Serverbound set_creative_mode_slot, Play ID: 57 (0x39)`，
//!   字段 `Slot: Short`、`Clicked Item: Slot`；本地 `data/777/packets.json`
//!   `serverbound.play.set_creative_mode_slot = 57 = 0x39` 三方一致。
//!
//! 结论：**slot 是 2 字节大端 Short（i16），不是 VarInt**；**Slot 是 delimited/untrusted 形状
//! （每条组件有 VarInt 字节长），不是可信 S2C 形状**。误按 VarInt/可信形状解析会错位整条 TCP 流，
//! 因此任何越界/截断/尾部残留一律整包拒绝（丢包不断线，由调用方处理），未知组件 id 在
//! delimited 路里按字节长原样透传（见 P100 `play_components.rs` 头部策略）。

use super::play_entity::Slot;
use crate::ProtocolError;

/// 包 ID 沿用 `play_block::PLAY_SET_CREATIVE_SLOT_C2S_ID`（0x39，三方来源见模块头），
/// 此处不重复定义，避免 `packets::*` 重导出歧义。
/// 本服维护的创造快捷栏格数（vanilla 客户端创造栏 9 格热键栏，对应窗口 0 的 36..44）。
pub const CREATIVE_SLOT_COUNT: usize = 9;
/// 窗口 0 中热键栏第一格协议号（wiki Slot id：hotbar.0 = 36）。
pub const CREATIVE_HOTBAR_BASE: i16 = 36;
/// 创造模式“销毁物品”槽号（vanilla -1：客户端删栈，服务端不生成物品）。
pub const CREATIVE_DESTROY_SLOT: i16 = -1;

/// 一条 C2S 创造槽写入：Short 槽号 + delimited Slot。
#[derive(Debug, Clone, PartialEq)]
pub struct CreativeSlotPacket {
    pub slot: i16,
    pub item: Slot,
}

/// 槽号 → 本服 9 格快捷栏下标。
/// vanilla 客户端在创造菜单里发的是 InventoryMenu 槽号：热键栏 36..44；
/// 同时兼容 0..8（简单客户端/脚本按可见格发号），两者都映到同一组 9 格。
/// -1（销毁）/9..35（主背包、护甲）/45（副手）/越界 → None（安全忽略，不写状态）。
pub fn creative_hotbar_index(slot: i16) -> Option<usize> {
    if (CREATIVE_HOTBAR_BASE..CREATIVE_HOTBAR_BASE + CREATIVE_SLOT_COUNT as i16).contains(&slot) {
        Some((slot - CREATIVE_HOTBAR_BASE) as usize)
    } else if (0..CREATIVE_SLOT_COUNT as i16).contains(&slot) {
        Some(slot as usize)
    } else {
        None
    }
}

/// 9 格快捷栏下标 → 窗口 0 协议槽号（用于 S2C 单槽同步）。
pub fn creative_hotbar_protocol_slot(index: usize) -> Option<i16> {
    if index < CREATIVE_SLOT_COUNT {
        Some(CREATIVE_HOTBAR_BASE + index as i16)
    } else {
        None
    }
}

/// 解 C2S 0x39 包体：`i16 BE slot` + `Slot::decode_body_delimited`。
/// 只接受**整包精确消费**：尾部多字节按畸形包拒绝（防止错位后续包流）。
pub fn decode_creative_slot_c2s(buf: &[u8]) -> Result<(CreativeSlotPacket, usize), ProtocolError> {
    if buf.len() < 2 {
        return Err(ProtocolError::UnexpectedEof);
    }
    let slot = i16::from_be_bytes([buf[0], buf[1]]);
    let (item, used) = Slot::decode_body_delimited(&buf[2..])?;
    let total = 2usize
        .checked_add(used)
        .ok_or(ProtocolError::UnexpectedEof)?;
    if total != buf.len() {
        return Err(ProtocolError::UnexpectedEof);
    }
    Ok((CreativeSlotPacket { slot, item }, total))
}

/// C2S 形状编码（自测/机器人用；线上服务端只解码）。
pub fn encode_creative_slot_c2s(pkt: &CreativeSlotPacket, out: &mut Vec<u8>) {
    out.extend_from_slice(&pkt.slot.to_be_bytes());
    pkt.item.encode_body_delimited(out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::{ComponentEntry, ComponentValue, PLAY_SET_CREATIVE_SLOT_C2S_ID};

    fn slot_with_enchant() -> Slot {
        let mut s = Slot {
            count: 1,
            item_id: 55,
            potion: None,
            components: Vec::new(),
            removed: Vec::new(),
        };
        s.set_component(ComponentEntry::enchantments(vec![(3, 2), (5, 1)]));
        s
    }

    #[test]
    fn p104_id_and_short_be_layout_not_varint() {
        assert_eq!(PLAY_SET_CREATIVE_SLOT_C2S_ID, 0x39);
        let pkt = CreativeSlotPacket {
            slot: 36,
            item: slot_with_enchant(),
        };
        let mut b = Vec::new();
        encode_creative_slot_c2s(&pkt, &mut b);
        // 36 = 00 24（BE short）；VarInt 36 应是单字节 24 —— 首字节必须是 00。
        assert_eq!(&b[..2], &[0x00, 0x24]);
        let (got, used) = decode_creative_slot_c2s(&b).unwrap();
        assert_eq!(used, b.len());
        assert_eq!(got, pkt);
        assert_eq!(got.item.enchantments(), Some(vec![(3, 2), (5, 1)]));
        // 负数槽号（-1 销毁）也走 2 字节 short（FF FF），不会与 VarInt 混淆。
        let mut d = Vec::new();
        encode_creative_slot_c2s(
            &CreativeSlotPacket {
                slot: -1,
                item: Slot::empty(),
            },
            &mut d,
        );
        assert_eq!(d, vec![0xFF, 0xFF, 0]);
    }

    #[test]
    fn p104_delimited_payload_shape_and_roundtrip() {
        let pkt = CreativeSlotPacket {
            slot: 44,
            item: slot_with_enchant(),
        };
        let mut b = Vec::new();
        encode_creative_slot_c2s(&pkt, &mut b);
        // slot 00 2C | count 1 | item 55 | add 1 | remove 0 |
        // type 13 | len 5 | 02 03 02 05 01
        assert_eq!(b, vec![0, 44, 1, 55, 1, 0, 13, 5, 2, 3, 2, 5, 1]);
        assert_eq!(decode_creative_slot_c2s(&b).unwrap().0, pkt);
    }

    #[test]
    fn p104_truncated_and_trailing_bytes_rejected() {
        assert!(decode_creative_slot_c2s(&[]).is_err());
        assert!(decode_creative_slot_c2s(&[0]).is_err());
        // 空栈（count=0）合法且整包 3 字节。
        assert!(decode_creative_slot_c2s(&[0, 36, 0]).is_ok());
        // 有 count 无 item。
        assert!(decode_creative_slot_c2s(&[0, 36, 1]).is_err());
        // 组件长度声称 5 字节只给 2 字节。
        let bad = [0, 36, 1, 55, 1, 0, 13, 5, 1, 2];
        assert!(decode_creative_slot_c2s(&bad).is_err());
        // 合法包后追加 1 字节：拒绝，绝不放过错位流。
        let mut b = Vec::new();
        encode_creative_slot_c2s(
            &CreativeSlotPacket {
                slot: 36,
                item: slot_with_enchant(),
            },
            &mut b,
        );
        b.push(0x7F);
        assert!(decode_creative_slot_c2s(&b).is_err());
    }

    #[test]
    fn p104_unknown_component_id_is_preserved_not_rejected() {
        let mut item = Slot {
            count: 1,
            item_id: 55,
            potion: None,
            components: Vec::new(),
            removed: Vec::new(),
        };
        item.set_component(ComponentEntry::raw(777, vec![9, 8, 7]));
        item.set_component(ComponentEntry::damage(4));
        let pkt = CreativeSlotPacket { slot: 36, item };
        let mut b = Vec::new();
        encode_creative_slot_c2s(&pkt, &mut b);
        let (got, used) = decode_creative_slot_c2s(&b).unwrap();
        assert_eq!(used, b.len());
        assert_eq!(got, pkt);
        assert_eq!(
            got.item.component(777),
            Some(&ComponentValue::Raw(vec![9, 8, 7]))
        );
        assert_eq!(got.item.damage(), Some(4));
        // 原字节重编码完全一致（未知 id 没有结构化丢失）。
        let mut again = Vec::new();
        encode_creative_slot_c2s(&got, &mut again);
        assert_eq!(again, b);
    }

    #[test]
    fn p104_hotbar_index_mapping() {
        assert_eq!(creative_hotbar_index(36), Some(0));
        assert_eq!(creative_hotbar_index(44), Some(8));
        assert_eq!(creative_hotbar_index(0), Some(0));
        assert_eq!(creative_hotbar_index(8), Some(8));
        assert_eq!(creative_hotbar_index(CREATIVE_DESTROY_SLOT), None);
        assert_eq!(creative_hotbar_index(9), None);
        assert_eq!(creative_hotbar_index(35), None);
        assert_eq!(creative_hotbar_index(45), None);
        assert_eq!(creative_hotbar_index(i16::MIN), None);
        assert_eq!(creative_hotbar_protocol_slot(0), Some(36));
        assert_eq!(creative_hotbar_protocol_slot(8), Some(44));
        assert_eq!(creative_hotbar_protocol_slot(9), None);
    }
}
