//! play_block_entity: P115 S2C `block_entity_data` 0x06（只兼容 26.3/777）。
//!
//! 布局与数值双源确认，不猜字节：
//! - 包号：本地生成表 `data/777/packets.json` clientbound.play `block_entity_data`=6
//!   + minecraft.wiki 26.3 Play 表 `block_entity_data` 6 (0x6) + Pumpkin
//!   `packet.rs` 的 `BLOCK_ENTITY_DATA`(6)，三方一致；ID 由生成表编译期派生。
//! - 包体：wiki 26.3 Packets 页 `Block Entity Data`（Location: Position /
//!   Type: VarInt，`minecraft:block_entity_type` 注册表 ID / NBT Data）与
//!   Pumpkin `crates/pumpkin-protocol/.../block_entity_data.rs::CBlockEntityData`
//!   （location BlockPos + type VarInt + nbt_data 原始字节；1.20.2+ 无名 NBT）
//!   同序。vanilla 26.3 `ClientboundBlockEntityDataPacket.STREAM_CODEC` 亦为
//!   `BlockPos + registry(BLOCK_ENTITY_TYPE) + TRUSTED_COMPOUND_TAG` 三段同序。
//! - 箱子 BlockEntityType ID = **1**（双源，P96 时缺此证据故未发）：
//!   源 1（Pumpkin Extractor 提取表，仓库 `data/777/full/blocks.json`，上游
//!   Pumpkin `assets/blocks.json`）：`block_entity_types[1] = "chest"`，且全部
//!   chest/铜箱状态的 `block_entity_type` 字段恒为 1（216 态）、
//!   trapped_chest 为 2、furnace 为 0，序与注册表下标一致。
//!   源 2（vanilla 26.3 反编译 `BlockEntityTypes.java` 静态注册序，
//!   Mojang 官方映射逐字副本）：首个 `register(...)` 为 FURNACE（行 20），
//!   第二个为 CHEST（行 21-23，含铜箱），故 chest 注册表 ID = 1（0 起）。
//!   两源同得 1 才发包；wiki 只给注册表名（`Block_entity_format` 按字母列名，
//!   无数字 ID），仓库 `data/777/vanilla_config/` 经逐文件核查只含同步型
//!   数据注册表（biome/chat_type/…共 32 个），`block_entity_type` 是静态
//!   内置注册表、不走 config 下发，故该候选源无此项（已核查，无冲突）。
//! - NBT 载荷口径（重要）：vanilla `BlockEntity.getUpdatePacket()` 默认
//!   返回 null、`getUpdateTag()` 默认返回空 CompoundTag，且 26.3
//!   `ChestBlockEntity` 未覆写二者——原版箱子根本不发 0x06，箱盖开合走
//!   block_event、内容走容器包。Pumpkin issue #4466 亦证明：容器 BE 把
//!   完整 Items 塞进 0x06 会让 Java 客户端解码崩溃。故本实现在箱子开窗时
//!   只发空组分无名 NBT（`[0x0A, 0x00]`，即 vanilla 默认 update tag），
//!   内容同步仍只由 SetContainerContent/SetContainerSlot 负责。

use crate::packets::codec::{encode_packet, read_i64_be, write_i64_be};
use crate::{read_varint, write_varint, ProtocolError};

use super::play_block::{pack_block_pos, unpack_block_pos};

/// S2C Block Entity Data：`block_entity_data`（777 clientbound play = 6 = 0x06）。
pub const PLAY_BLOCK_ENTITY_DATA_S2C_ID: i32 =
    super::packet_id("clientbound.play", "block_entity_data");

/// `minecraft:chest` 在 `minecraft:block_entity_type` 注册表中的 ID = **1**。
/// 双源同得 1（见文件头：Pumpkin Extractor 表 `block_entity_types[1]` +
/// vanilla 26.3 `BlockEntityTypes` 注册序 FURNACE→CHEST）。铜箱在 vanilla
/// 注册为同一个 CHEST 类型（`Util.copyAndAdd(Blocks.COPPER_CHEST.asList(), Blocks.CHEST)`），
/// 提取表里铜箱状态的 `block_entity_type` 同为 1，故箱子全家共用此 ID。
pub const CHEST_BLOCK_ENTITY_TYPE_ID: i32 = 1;
/// `minecraft:trapped_chest` 的 BlockEntityType ID = **2**（同上双源：
/// 提取表 `block_entity_types[2]="trapped_chest"` + 注册序第三个 TRAPPED_CHEST）。
/// 陷阱箱单开时 0x06 用此类型；铜箱与普通箱同为 1（见上）。
pub const TRAPPED_CHEST_BLOCK_ENTITY_TYPE_ID: i32 = 2;
/// `minecraft:ender_chest` 的 BlockEntityType ID = **3**（P126，双源同得 3）：
/// 源 1（Pumpkin Extractor 表，仓库 `data/777/full/blocks.json`）：
/// `block_entity_types[3]="ender_chest"`，且 8 个 ender_chest 状态的
/// `block_entity_type` 字段恒 3；源 2（vanilla 26.3 `BlockEntityTypes`
/// 静态注册序 FURNACE→CHEST→TRAPPED_CHEST→ENDER_CHEST，与上面 chest=1/
/// trapped=2 同链逐项对齐）。末影箱开窗时 0x06 用此类型 + 空组分 NBT
/// （口径与普通箱一致，见文件头 NBT 载荷说明）。
pub const ENDER_CHEST_BLOCK_ENTITY_TYPE_ID: i32 = 3;

/// 空组分无名 NBT（vanilla `BlockEntity.getUpdateTag()` 默认值）：Compound 头 + End。
pub const EMPTY_COMPOUND_TAG: [u8; 2] = [0x0A, 0x00];

/// S2C Block Entity Data 包体：Position + VarInt type + 无名 NBT 原始字节。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockEntityData {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    /// `minecraft:block_entity_type` 注册表 ID（箱子 = [`CHEST_BLOCK_ENTITY_TYPE_ID`]）。
    pub type_id: i32,
    /// 无名 NBT 原始字节（1.20.2+ 线格式；本服箱子恒 [`EMPTY_COMPOUND_TAG`]）。
    pub tag: Vec<u8>,
}

impl BlockEntityData {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_i64_be(pack_block_pos(self.x, self.y, self.z) as i64, out);
        write_varint(self.type_id, out);
        out.extend_from_slice(&self.tag);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (pos, n) = read_i64_be(buf)?;
        let (x, y, z) = unpack_block_pos(pos as u64);
        let (type_id, m) = read_varint(&buf[n..])?;
        let tag = buf[n + m..].to_vec();
        Ok((Self { x, y, z, type_id, tag }, buf.len()))
    }

    /// 箱子开窗用：type=chest(1) + 空组分 NBT（口径见文件头）。
    pub fn chest_empty(x: i32, y: i32, z: i32) -> Self {
        Self::empty_at(x, y, z, CHEST_BLOCK_ENTITY_TYPE_ID)
    }

    /// 指定 BlockEntityType + 空组分 NBT（陷阱箱开窗用 type=2）。
    pub fn empty_at(x: i32, y: i32, z: i32, type_id: i32) -> Self {
        Self { x, y, z, type_id, tag: EMPTY_COMPOUND_TAG.to_vec() }
    }
}

/// 打成完整线包（供服务端/测试模拟服务端）。
pub fn encode_block_entity_data_packet(v: &BlockEntityData, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_BLOCK_ENTITY_DATA_S2C_ID, &body, out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::codec::decode_packet_id;

    #[test]
    fn block_entity_data_id_and_chest_type_dual_source() {
        assert_eq!(PLAY_BLOCK_ENTITY_DATA_S2C_ID, 6);
        assert_eq!(PLAY_BLOCK_ENTITY_DATA_S2C_ID, 0x06);
        assert_eq!(
            mc_registry::packet_id_in("clientbound.play", "block_entity_data"),
            Some(6)
        );
        // 双源同得的箱子 BlockEntityType ID（源出处见文件头，禁止单源改值）。
        assert_eq!(CHEST_BLOCK_ENTITY_TYPE_ID, 1);
        assert_eq!(TRAPPED_CHEST_BLOCK_ENTITY_TYPE_ID, 2);
        assert_eq!(ENDER_CHEST_BLOCK_ENTITY_TYPE_ID, 3, "P126 dual-source ender BE type");
    }

    #[test]
    fn chest_empty_body_is_byte_exact_and_roundtrips() {
        // pos(1,64,2) 打包 = (1<<38)|(2<<12)|64 = 0x0000_0040_0000_2040（BE 8B），
        // 再 VarInt type=1（0x01）+ 空组分无名 NBT（0x0A 0x00）。
        let v = BlockEntityData::chest_empty(1, 64, 2);
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body, vec![0x00, 0x00, 0x00, 0x40, 0x00, 0x00, 0x20, 0x40, 0x01, 0x0A, 0x00]);
        let (got, used) = BlockEntityData::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // framed 包号 6/0x06。
        let mut pkt = Vec::new();
        encode_block_entity_data_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_BLOCK_ENTITY_DATA_S2C_ID);
        assert_eq!(BlockEntityData::decode_body(&pkt[n + m..]).unwrap().0, v);
    }

    #[test]
    fn negative_pos_and_generic_tag_roundtrip_and_truncation_rejected() {
        let v = BlockEntityData {
            x: -300,
            y: -64,
            z: 12345,
            type_id: 2,
            tag: vec![0x0A, 0x08, 0x00, 0x01, b'a', 0x00],
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = BlockEntityData::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // pos(8B)+type VarInt(1B) 被截断必拒（tag 是尾随原始字节，截 tag 内部不拒，
        // 与 Pumpkin raw nbt_data 透传口径一致）。
        for cut in 0..9 {
            assert!(BlockEntityData::decode_body(&body[..cut]).is_err(), "cut {cut}");
        }
        assert!(BlockEntityData::decode_body(&[]).is_err());
    }
}
