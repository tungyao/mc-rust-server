//! play_equipment: P89 可见玩家装备同步 S2C（只兼容 26.3/777）。
//!
//! 口径（Pumpkin 真源现拉，只读参照、未进仓库；包号三方确认，不猜字节）：
//! - `set_equipment.rs::CSetEquipment`（26.3 分支，`V_1_16+` 口径）：
//!   `entity VarInt` + `equipment` 数组（每项 `slot i8` + `ItemStack`）；
//!   线序 `slot byte` 紧跟 `Slot`，`slot` 低 7 位是槽位，高位 `0x80` 是延续位：
//!   非末项置位（`slot | -128`），末项清零（`slot` 原值）；读侧 `value & 0x80 == 0`
//!   即末项终止（`slot = value & 0x7F`）。空数组无终止字节，读侧必然截断→整包拒绝。
//! - 包号：`pumpkin-data` 生成表 `packet.rs`（`SET_EQUIPMENT = 104`）+ 本仓库
//!   `data/777/packets.json`（`clientbound.play/set_equipment = 104`）+
//!   vanilla `ClientboundSetEquipmentPacket`（26.3 `0x68`，`entity + List<Pair<EquipmentSlot, ItemStack>>`，
//!   `CONTINUE_MASK = -128`，`shouldContinue ? slot | -128 : slot`）三方确认。
//! - 槽位（vanilla `EquipmentSlot` 声明顺序即 wire 值，26.3 含鞍具共 8 个；
//!   1.19 止于 HEAD=5，1.20.5+ 新增 BODY=6/SADDLE=7）：
//!   `MAINHAND=0 / OFFHAND=1 / FEET(boots)=2 / LEGS(leggings)=3 / CHEST(chestplate)=4 /`
//!   `HEAD(helmet)=5 / BODY=6 / SADDLE=7`。本服玩家只用前 6 个（主手/副手/四甲；
//!   BODY/SADDLE 无背包槽位，仅协议保留可解）。未知槽位（`>=8`）整包拒绝。
//! - Slot 复用已有容器 Slot 写器（`play_entity::Slot`：count VarInt + item VarInt +
//!   组分数 + potion_contents 组分 53 真载荷，P77/P83 口径）；未知 slot/空数组/
//!   截断一律 `UnexpectedEof` 整包拒绝，不跳过不断流。
//!
//! 残留：`Explode 0x24` 不做；BODY/SADDLE 无生产发送方（仅解码保留）；
//! SADDLE 马甲等实体装备后续按需扩展发送点。

use crate::packets::codec::encode_packet;
use crate::{read_varint, write_varint, ProtocolError};

use super::play_entity::Slot;

/// S2C SetEquipment：`set_equipment`（777 clientbound play = 104 = 0x68）。
pub const PLAY_SET_EQUIPMENT_S2C_ID: i32 = super::packet_id("clientbound.play", "set_equipment");

/// 延续位（高位 `0x80`）：非末项置位，末项清零（Pumpkin `slot | -128` 同口径）。
pub const EQUIPMENT_CONTINUE_MASK: u8 = 0x80;
/// 低 7 位槽位掩码。
pub const EQUIPMENT_SLOT_MASK: u8 = 0x7F;

/// 装备槽位（vanilla `EquipmentSlot` 声明顺序即 wire 值；26.3 含鞍具共 8 个）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EquipmentSlot {
    MainHand = 0,
    OffHand = 1,
    Boots = 2,
    Leggings = 3,
    Chestplate = 4,
    Helmet = 5,
    Body = 6,
    Saddle = 7,
}

impl EquipmentSlot {
    /// wire 低 7 位 → 槽位（`>=8` 未知整包拒绝）。
    pub fn decode(v: u8) -> Result<Self, ProtocolError> {
        match v {
            0 => Ok(Self::MainHand),
            1 => Ok(Self::OffHand),
            2 => Ok(Self::Boots),
            3 => Ok(Self::Leggings),
            4 => Ok(Self::Chestplate),
            5 => Ok(Self::Helmet),
            6 => Ok(Self::Body),
            7 => Ok(Self::Saddle),
            _ => Err(ProtocolError::UnexpectedEof),
        }
    }

    /// 槽位 → wire 低 7 位。
    pub fn encode(self) -> u8 {
        self as u8
    }
}

/// S2C SetEquipment（0x68）：`entity VarInt` + 至少 1 项 `(slot byte, Slot)`。
/// `slot byte = slot | (has_next ? 0x80 : 0x00)`（Pumpkin `slot | -128` 同口径）。
#[derive(Debug, Clone, PartialEq)]
pub struct SetEquipment {
    pub entity_id: i32,
    pub entries: Vec<(EquipmentSlot, Slot)>,
}

impl SetEquipment {
    /// 单槽构造（换主手/穿脱单件落点用；空 Slot 表示卸下，照发不跳过）。
    pub fn single(entity_id: i32, slot: EquipmentSlot, item: Slot) -> Self {
        Self {
            entity_id,
            entries: vec![(slot, item)],
        }
    }

    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        let last = self.entries.len().saturating_sub(1);
        for (i, (slot, item)) in self.entries.iter().enumerate() {
            let raw = slot.encode();
            if i != last {
                out.push(raw | EQUIPMENT_CONTINUE_MASK);
            } else {
                out.push(raw);
            }
            item.encode_body(out);
        }
    }

    /// 解码：至少 1 项；未知槽位/截断/空数组（仅 entity 无槽字节）整包拒绝；
    /// 末项后有多余字节（延续位提前清零的畸形）同样整包拒绝（包体必须精确耗尽）。
    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (entity_id, mut off) = read_varint(buf)?;
        let mut entries = Vec::new();
        // 至少 1 项：空数组（无槽字节）即截断，整包拒绝。
        if off >= buf.len() {
            return Err(ProtocolError::UnexpectedEof);
        }
        loop {
            if off >= buf.len() {
                return Err(ProtocolError::UnexpectedEof);
            }
            let raw = buf[off];
            off += 1;
            let slot = EquipmentSlot::decode(raw & EQUIPMENT_SLOT_MASK)?;
            let (item, n) = Slot::decode_body(&buf[off..])?;
            off += n;
            let has_next = (raw & EQUIPMENT_CONTINUE_MASK) != 0;
            entries.push((slot, item));
            if !has_next {
                break;
            }
            // 延续位上限：vanilla 最多 8 槽，超长必是畸形流，整包拒绝防 OOM。
            if entries.len() > 8 {
                return Err(ProtocolError::UnexpectedEof);
            }
        }
        if entries.is_empty() {
            return Err(ProtocolError::UnexpectedEof);
        }
        if off != buf.len() {
            return Err(ProtocolError::UnexpectedEof);
        }
        Ok((Self { entity_id, entries }, off))
    }
}

/// SetEquipment 打成完整线包（供服务端/测试模拟服务端）。
pub fn encode_set_equipment_packet(v: &SetEquipment, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_SET_EQUIPMENT_S2C_ID, &body, out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::codec::decode_packet_id;

    #[test]
    fn equipment_packet_id_matches_777_and_generated_table() {
        // data/777/packets.json：set_equipment=104；Pumpkin 生成表 SET_EQUIPMENT=104。
        assert_eq!(PLAY_SET_EQUIPMENT_S2C_ID, 104);
        assert_eq!(PLAY_SET_EQUIPMENT_S2C_ID, 0x68);
        assert_eq!(
            mc_registry::packet_id_in("clientbound.play", "set_equipment"),
            Some(104)
        );
    }

    #[test]
    fn equipment_slot_wire_values_match_vanilla_order() {
        // vanilla EquipmentSlot 声明顺序即值：MAINHAND=0 ..= SADDLE=7。
        for (slot, want) in [
            (EquipmentSlot::MainHand, 0),
            (EquipmentSlot::OffHand, 1),
            (EquipmentSlot::Boots, 2),
            (EquipmentSlot::Leggings, 3),
            (EquipmentSlot::Chestplate, 4),
            (EquipmentSlot::Helmet, 5),
            (EquipmentSlot::Body, 6),
            (EquipmentSlot::Saddle, 7),
        ] {
            assert_eq!(EquipmentSlot::decode(want).unwrap(), slot);
            assert_eq!(slot.encode(), want);
        }
        assert!(EquipmentSlot::decode(8).is_err());
        assert!(EquipmentSlot::decode(127).is_err());
    }

    #[test]
    fn single_mainhand_body_is_byte_exact() {
        // entity=42(1B) + slot 0x00(末项清零) + Slot(count=1/item=55/add=0/rm=0，共 4B)，总 6B。
        let v = SetEquipment::single(
            42,
            EquipmentSlot::MainHand,
            Slot {
                components: Vec::new(),
                removed: Vec::new(),
                count: 1,
                item_id: 55,
                potion: None,
            },
        );
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body, vec![0x2A, 0x00, 0x01, 0x37, 0x00, 0x00]);
        // entity 42 VarInt 1B + slot 1B + Slot 4B(count1+item55+add0+rm0) = 6B。
        assert_eq!(body.len(), 6);
        let (got, used) = SetEquipment::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // 组帧：包号 0x68。
        let mut pkt = Vec::new();
        encode_set_equipment_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_SET_EQUIPMENT_S2C_ID);
        assert_eq!(SetEquipment::decode_body(&pkt[n + m..]).unwrap().0, v);
    }

    #[test]
    fn armor_pair_uses_continuation_bit() {
        // Pumpkin 同例：chest(4)+legs(3)，首项置位 0x84，末项清零 0x03。
        let chest = Slot {
            components: Vec::new(),
            removed: Vec::new(),
            count: 1,
            item_id: 100,
            potion: None,
        };
        let legs = Slot {
            components: Vec::new(),
            removed: Vec::new(),
            count: 1,
            item_id: 101,
            potion: None,
        };
        let v = SetEquipment {
            entity_id: 42,
            entries: vec![
                (EquipmentSlot::Chestplate, chest),
                (EquipmentSlot::Leggings, legs),
            ],
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        // entity 0x2A + 0x84 + chest Slot(01 64 00 00) + 0x03 + legs Slot(01 65 00 00)。
        assert_eq!(body[0], 0x2A);
        assert_eq!(body[1], 0x84, "non-last must set 0x80");
        assert_eq!(body[6], 0x03, "last must clear 0x80");
        let (got, used) = SetEquipment::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // 空 Slot（卸下）照发：count=0 单字节 0x00。
        let clear = SetEquipment::single(7, EquipmentSlot::Helmet, Slot::empty());
        let mut cb = Vec::new();
        clear.encode_body(&mut cb);
        assert_eq!(cb, vec![0x07, 0x05, 0x00]);
        assert_eq!(SetEquipment::decode_body(&cb).unwrap().0, clear);
    }

    #[test]
    fn potion_slot_roundtrip() {
        // 药水瓶组分随包（P77 口径：53 + 在位/holder/无色/空效/无名）。
        let v = SetEquipment::single(
            9,
            EquipmentSlot::MainHand,
            Slot {
                components: Vec::new(),
                removed: Vec::new(),
                count: 1,
                item_id: 1271,
                potion: Some(0),
            },
        );
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = SetEquipment::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        assert_eq!(got.entries[0].1.potion, Some(0));
    }

    #[test]
    fn rejects_unknown_slot_empty_and_truncation() {
        let v = SetEquipment::single(
            42,
            EquipmentSlot::MainHand,
            Slot {
                components: Vec::new(),
                removed: Vec::new(),
                count: 1,
                item_id: 55,
                potion: None,
            },
        );
        let mut body = Vec::new();
        v.encode_body(&mut body);
        // 逐字节截断全拒绝。
        for cut in 1..body.len() {
            assert!(
                SetEquipment::decode_body(&body[..cut]).is_err(),
                "cut {cut}"
            );
        }
        assert!(SetEquipment::decode_body(&[]).is_err());
        // 空数组（仅 entity，无槽字节）拒绝。
        let mut entity_only = Vec::new();
        write_varint(42, &mut entity_only);
        assert!(SetEquipment::decode_body(&entity_only).is_err());
        // 未知槽位 8 拒绝（末项清零 0x08 + 空 Slot）。
        let mut bad_slot = vec![0x2A, 0x08, 0x00];
        assert!(SetEquipment::decode_body(&bad_slot).is_err());
        // 未知槽位 127 拒绝。
        bad_slot[1] = 0x7F;
        assert!(SetEquipment::decode_body(&bad_slot).is_err());
        // 延续位提前清零的畸形（两项但首项不清延续）：尾部多余即整包拒绝。
        let mut early_term = Vec::new();
        write_varint(42, &mut early_term);
        early_term.push(0x00);
        Slot {
            components: Vec::new(),
            removed: Vec::new(),
            count: 1,
            item_id: 55,
            potion: None,
        }
        .encode_body(&mut early_term);
        early_term.push(0x05);
        Slot::empty().encode_body(&mut early_term);
        // 首项已终止，后面多余字节必须拒绝。
        assert!(SetEquipment::decode_body(&early_term).is_err());
        // 末项置位的畸形（无终止）：读到 EOF 即拒绝。
        let mut no_term = Vec::new();
        write_varint(42, &mut no_term);
        no_term.push(0x80);
        Slot {
            components: Vec::new(),
            removed: Vec::new(),
            count: 1,
            item_id: 55,
            potion: None,
        }
        .encode_body(&mut no_term);
        assert!(SetEquipment::decode_body(&no_term).is_err());
        // 超长延续（9 项全置位）拒绝防 OOM。
        let mut long = Vec::new();
        write_varint(1, &mut long);
        for _ in 0..9 {
            long.push(0x80);
            Slot::empty().encode_body(&mut long);
        }
        assert!(SetEquipment::decode_body(&long).is_err());
    }
}
