//! play_merchant: P108 村民交易 MVP 包（只兼容 26.3/777）。
//!
//! 双源/三源逐字段核对（无双源不猜字节；NBT/component 细节走 P100 可信 Slot 线格式）：
//! 1. **wiki 26.3 / protocol 777**（`minecraft.wiki/w/Java_Edition_protocol/Packets`
//!    §Merchant Offers / §Select Trade，2026-12-10 取）：
//!    - `clientbound merchant_offers` Play ID **53 = 0x35**，
//!      `serverbound select_trade` Play ID **52 = 0x34**；
//!    - offers 字段序：Window ID VarInt → Prefixed Array(Trade Item 买1 / Slot 产物 /
//!      Prefixed Optional Trade Item 买2 / Boolean 禁用 / Int 已用 / Int 上限 /
//!      Int XP / Int 特殊价 / Float 价格倍率 / Int 需求) → Villager Level VarInt →
//!      Experience VarInt → Is Regular Villager Boolean → Can Restock Boolean；
//!    - Trade Item = Item ID VarInt + Item Count VarInt + Prefixed Array of
//!      (Component type VarInt + Component data)，即 P100 `DataComponentPatch`
//!      无长度前缀形状（本文件复用 `decode_trusted_payload`/`encode_payload`）。
//! 2. **Pumpkin master e05410e 只读参照**（不进仓库）：
//!    `crates/pumpkin-protocol/src/java/client/play/merchant_offers.rs`
//!    `CMerchantOffers::write_packet_data` / `MerchantOffer::write`，与
//!    `codec/item_stack_seralizer.rs::serialize_item_cost_with_id`（item VarInt +
//!    count VarInt + comp_count VarInt + 每项 type VarInt + payload，无长度前缀）、
//!    `crates/pumpkin-protocol/src/java/server/play/select_trade.rs`
//!    `SSelectTrade { selected_slot: VarInt }`——字段序/类型与 wiki 逐项吻合。
//!    注意 uses/max_uses/xp/special_price/demand 是 **i32 大端 4 字节**、
//!    price_multiplier 是 **f32 大端 4 字节**（非 VarInt）。
//! 3. **本地 `data/777/packets.json`**（Pumpkin 26.3 Extractor 原样入库，SHA 见
//!    `data/777/SOURCE.md`）：`"merchant_offers":53` / `"select_trade":52`，
//!    与 `packet_id()` 生成表一致（下方常量测试锁定）。
//!
//! 真实客户端抓包（offers NBT 完整组件载荷）本机无 26.3.jar 未做；本阶段只用
//! P100 已双源确认的**无组分** Slot / 单 VarInt 组件价目表，不猜 NBT 细节。

use super::play_components::{decode_trusted_payload, ComponentEntry};
use super::play_entity::Slot;
use super::codec::{
    encode_packet, read_bool, read_f32_be, read_i32_be, write_bool, write_f32_be, write_i32_be,
};
use crate::{read_varint, write_varint, ProtocolError};

/// S2C Merchant Offers（生成表真值 53 = 0x35）。
pub const PLAY_MERCHANT_OFFERS_S2C_ID: i32 = super::packet_id("clientbound.play", "merchant_offers");
/// C2S Select Trade（生成表真值 52 = 0x34）。
pub const PLAY_SELECT_TRADE_C2S_ID: i32 = super::packet_id("serverbound.play", "select_trade");

/// 本服交易窗口号。已用：0 背包 / 1 工作台 / 2 切石机 / 3-5 炉 / 6 箱 /
/// 7 酿造 / 8 锻造；9 是第一个空闲号（10 留后续扩展）。
pub const MERCHANT_WINDOW_ID: i32 = 9;
/// 单包 offers 上限（防恶意 count 撑内存；与 P100 组件上限同口径）。
pub const MAX_OFFERS: i32 = 32;

/// 一条 "Trade Item"（买 1 / 买 2 的线格式；P100 无长度前缀组件补丁）。
#[derive(Debug, Clone, PartialEq)]
pub struct ItemCost {
    pub item_id: i32,
    pub count: i32,
    pub components: Vec<ComponentEntry>,
}

impl ItemCost {
    pub fn plain(item_id: i32, count: i32) -> Self {
        Self { item_id, count, components: Vec::new() }
    }

    /// Pumpkin `serialize_item_cost_with_id`：item VarInt + count VarInt +
    /// component_count VarInt + 每条 (type VarInt + payload 无长度前缀)。
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.item_id, out);
        write_varint(self.count, out);
        write_varint(self.components.len() as i32, out);
        for e in &self.components {
            write_varint(e.type_id, out);
            e.value.encode_payload(out);
        }
    }

    /// 可信解码：只接受 P100 已确认自定界的组件，未知/复杂/截断整包拒绝。
    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (item_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (count, n) = read_varint(&buf[off..])?;
        off += n;
        let (add, n) = read_varint(&buf[off..])?;
        off += n;
        if item_id < 0 || count < 0 || !(0..=256).contains(&add) {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut components = Vec::with_capacity(add as usize);
        for _ in 0..add {
            let (ty, n) = read_varint(&buf[off..])?;
            off += n;
            let (value, n) = decode_trusted_payload(ty, &buf[off..])?;
            off += n;
            components.push(ComponentEntry { type_id: ty, value });
        }
        Ok((Self { item_id, count, components }, off))
    }
}

/// 一条交易（字段序见文件头；uses/max/xp/special/demand 为 i32 大端）。
#[derive(Debug, Clone, PartialEq)]
pub struct MerchantOffer {
    pub cost_a: ItemCost,
    /// 产物走 P100 可信 Slot 线格式（组件保真，不猜 NBT）。
    pub output: Slot,
    pub cost_b: Option<ItemCost>,
    pub out_of_stock: bool,
    pub uses: i32,
    pub max_uses: i32,
    pub xp: i32,
    pub special_price: i32,
    pub price_multiplier: f32,
    pub demand: i32,
}

impl MerchantOffer {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        self.cost_a.encode_body(out);
        self.output.encode_body(out);
        write_bool(self.cost_b.is_some(), out);
        if let Some(b) = &self.cost_b {
            b.encode_body(out);
        }
        write_bool(self.out_of_stock, out);
        for v in [self.uses, self.max_uses, self.xp, self.special_price] {
            write_i32_be(v, out);
        }
        write_f32_be(self.price_multiplier, out);
        write_i32_be(self.demand, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (cost_a, n) = ItemCost::decode_body(&buf[off..])?;
        off += n;
        let (output, n) = Slot::decode_body(&buf[off..])?;
        off += n;
        let (has_b, n) = read_bool(&buf[off..])?;
        off += n;
        let cost_b = if has_b {
            let (b, n) = ItemCost::decode_body(&buf[off..])?;
            off += n;
            Some(b)
        } else {
            None
        };
        let (out_of_stock, n) = read_bool(&buf[off..])?;
        off += n;
        let mut ints = [0i32; 4];
        for v in &mut ints {
            let (x, n) = read_i32_be(&buf[off..])?;
            *v = x;
            off += n;
        }
        let (price_multiplier, n) = read_f32_be(&buf[off..])?;
        off += n;
        let (demand, n) = read_i32_be(&buf[off..])?;
        off += n;
        if ints[1] < 0 || ints[0] < 0 || ints[0] > ints[1] || !price_multiplier.is_finite() {
            return Err(ProtocolError::UnexpectedEof);
        }
        Ok((
            Self {
                cost_a,
                output,
                cost_b,
                out_of_stock,
                uses: ints[0],
                max_uses: ints[1],
                xp: ints[2],
                special_price: ints[3],
                price_multiplier,
                demand,
            },
            off,
        ))
    }
}

/// S2C Merchant Offers（0x35）。
#[derive(Debug, Clone, PartialEq)]
pub struct MerchantOffers {
    pub window_id: i32,
    pub offers: Vec<MerchantOffer>,
    pub villager_level: i32,
    pub experience: i32,
    pub is_regular_villager: bool,
    pub can_restock: bool,
}

impl MerchantOffers {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.window_id, out);
        write_varint(self.offers.len() as i32, out);
        for offer in &self.offers {
            offer.encode_body(out);
        }
        write_varint(self.villager_level, out);
        write_varint(self.experience, out);
        write_bool(self.is_regular_villager, out);
        write_bool(self.can_restock, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (window_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (count, n) = read_varint(&buf[off..])?;
        off += n;
        if window_id < 0 || !(0..=MAX_OFFERS).contains(&count) {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut offers = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let (o, n) = MerchantOffer::decode_body(&buf[off..])?;
            off += n;
            offers.push(o);
        }
        let (villager_level, n) = read_varint(&buf[off..])?;
        off += n;
        let (experience, n) = read_varint(&buf[off..])?;
        off += n;
        let (is_regular_villager, n) = read_bool(&buf[off..])?;
        off += n;
        let (can_restock, n) = read_bool(&buf[off..])?;
        off += n;
        if villager_level < 0 || experience < 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        Ok((
            Self {
                window_id,
                offers,
                villager_level,
                experience,
                is_regular_villager,
                can_restock,
            },
            off,
        ))
    }
}

pub fn encode_merchant_offers_packet(v: &MerchantOffers, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_MERCHANT_OFFERS_S2C_ID, &body, out);
}

/// C2S Select Trade（0x34）：仅 selected_slot VarInt（Pumpkin SSelectTrade 同形）。
pub fn decode_select_trade_c2s(buf: &[u8]) -> Result<(i32, usize), ProtocolError> {
    let (slot, n) = read_varint(buf)?;
    if slot < 0 {
        return Err(ProtocolError::UnexpectedEof);
    }
    Ok((slot, n))
}

pub fn encode_select_trade_c2s(slot: i32, out: &mut Vec<u8>) {
    write_varint(slot, out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::codec::decode_packet_id;

    fn offer() -> MerchantOffer {
        MerchantOffer {
            cost_a: ItemCost::plain(1, 4), // stone ×4
            output: Slot::plain(1, 1067),  // bread ×1
            cost_b: None,
            out_of_stock: false,
            uses: 0,
            max_uses: 12,
            xp: 1,
            special_price: 0,
            price_multiplier: 0.05,
            demand: 0,
        }
    }

    fn packets() -> MerchantOffers {
        MerchantOffers {
            window_id: MERCHANT_WINDOW_ID,
            offers: vec![offer()],
            villager_level: 1,
            experience: 0,
            is_regular_villager: true,
            can_restock: true,
        }
    }

    /// 逐字节真值（按三源字段序手算；1067 的 VarInt = AB 08；
    /// 0.05f32 BE = 3D 4C CC CD；四个计数/XP/特殊价/需求为 i32 BE）。
    fn expected_bytes() -> Vec<u8> {
        let mut b = vec![
            9, 1, // window=9, offers=1
            1, 4, 0, // cost_a: stone(1) ×4, 0 components
            1, 0xAB, 0x08, 0, 0, // output: bread(1067) ×1, 0 added, 0 removed
            0,       // cost_b absent
            0,       // out_of_stock=false
            0, 0, 0, 0,    // uses=0 i32 BE
            0, 0, 0, 12,   // max_uses=12
            0, 0, 0, 1,    // xp=1
            0, 0, 0, 0,    // special_price=0
            0x3D, 0x4C, 0xCC, 0xCD, // price_multiplier=0.05f32 BE
            0, 0, 0, 0,    // demand=0
            1, 0, 1, 1,    // villager_level=1, experience=0, regular, restock
        ];
        b
    }

    #[test]
    fn p108_ids_from_generated_table_and_wiki() {
        assert_eq!(PLAY_MERCHANT_OFFERS_S2C_ID, 0x35);
        assert_eq!(PLAY_SELECT_TRADE_C2S_ID, 0x34);
        assert_eq!(MERCHANT_WINDOW_ID, 9);
        assert_eq!(
            mc_registry::packet_id_in("clientbound.play", "merchant_offers"),
            Some(PLAY_MERCHANT_OFFERS_S2C_ID)
        );
        assert_eq!(
            mc_registry::packet_id_in("serverbound.play", "select_trade"),
            Some(PLAY_SELECT_TRADE_C2S_ID)
        );
    }

    #[test]
    fn p108_offers_exact_bytes_and_roundtrip() {
        let p = packets();
        let mut body = Vec::new();
        p.encode_body(&mut body);
        assert_eq!(body, expected_bytes(), "hand-computed 26.3 wire bytes");
        let (back, used) = MerchantOffers::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(back, p);
        // 整包 framing：包 ID 后紧跟包体，解码复原。
        let mut framed = Vec::new();
        encode_merchant_offers_packet(&p, &mut framed);
        let (len, n) = read_varint(&framed).unwrap();
        assert_eq!(len as usize, framed.len() - n);
        let (id, id_n) = decode_packet_id(&framed[n..]).unwrap();
        assert_eq!(id, PLAY_MERCHANT_OFFERS_S2C_ID);
        assert_eq!(&framed[n + id_n..], body.as_slice());
    }

    #[test]
    fn p108_offers_reject_every_truncation() {
        let body = expected_bytes();
        for n in 0..body.len() {
            assert!(
                MerchantOffers::decode_body(&body[..n]).is_err(),
                "truncated at {n} must reject"
            );
        }
        // 越界 count / 负 price multiplier / uses>max 也拒绝（不猜边界）。
        let mut bad = vec![9, 2]; // 声明 2 条但只有 1 条
        bad.extend_from_slice(&body[2..]);
        assert!(MerchantOffers::decode_body(&bad).is_err());
        // 用结构化方式改非法值更稳：uses 17 > max_uses 12。
        let mut o = offer();
        o.uses = 17;
        let mut nb = Vec::new();
        MerchantOffers {
            window_id: 9,
            offers: vec![o],
            villager_level: 1,
            experience: 0,
            is_regular_villager: true,
            can_restock: true,
        }
        .encode_body(&mut nb);
        assert!(MerchantOffers::decode_body(&nb).is_err());
    }

    #[test]
    fn p108_item_cost_and_output_use_p100_component_wire_format() {
        let mut cost = ItemCost::plain(1, 3);
        cost.components.push(ComponentEntry::damage(7));
        let mut out = Slot::plain(55, 1);
        out.set_damage(Some(2));
        let p = MerchantOffers {
            window_id: MERCHANT_WINDOW_ID,
            offers: vec![MerchantOffer {
                cost_a: cost.clone(),
                output: out.clone(),
                cost_b: Some(ItemCost::plain(1066, 2)), // wheat ×2
                out_of_stock: true,
                uses: 12,
                max_uses: 12,
                xp: 2,
                special_price: -1,
                price_multiplier: 0.2,
                demand: 1,
            }],
            villager_level: 2,
            experience: 10,
            is_regular_villager: true,
            can_restock: false,
        };
        let mut body = Vec::new();
        p.encode_body(&mut body);
        let (back, used) = MerchantOffers::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(back, p);
        assert_eq!(back.offers[0].output.damage(), Some(2));
        assert_eq!(back.offers[0].cost_a.components[0], ComponentEntry::damage(7));
        assert!(back.offers[0].out_of_stock);
        assert_eq!(back.offers[0].special_price, -1);
        // 未知组件 id 的无长度前缀载荷无法安全跳过 → 整包拒绝。
        let mut bad = Vec::new();
        let bad_offer = MerchantOffer {
            cost_a: ItemCost {
                item_id: 1,
                count: 1,
                components: vec![ComponentEntry::raw(777, vec![9, 9, 9])],
            },
            ..offer()
        };
        bad_offer.encode_body(&mut bad);
        assert!(MerchantOffer::decode_body(&bad).is_err());
    }

    #[test]
    fn p108_select_trade_exact_bytes_and_truncation() {
        let mut b = Vec::new();
        encode_select_trade_c2s(5, &mut b);
        assert_eq!(b, vec![5]);
        assert_eq!(decode_select_trade_c2s(&b).unwrap(), (5, 1));
        let mut b2 = Vec::new();
        encode_select_trade_c2s(300, &mut b2);
        assert_eq!(b2, vec![0xAC, 0x02]);
        assert_eq!(decode_select_trade_c2s(&b2).unwrap(), (300, 2));
        assert!(decode_select_trade_c2s(&[]).is_err());
        assert!(decode_select_trade_c2s(&[0xFF, 0xFF, 0xFF, 0xFF, 0x0F]).is_err());
        // 负数序号拒绝（不猜含义）。
        assert!(decode_select_trade_c2s(&[0xFF, 0xFF, 0xFF, 0xFF, 0x7F]).is_err());
    }
}
