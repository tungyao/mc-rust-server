//! play_entity: 物品掉落实体 + 背包同步包，只兼容 26.3/777。
//!
//! ID 来源：minecraft.wiki Play 包表（777，实测见 `docs/packet-map-777.md` §7）：
//! - S2C `add_entity` 0x01：SpawnEntity（掉落物用，type=`minecraft:item`=72）
//! - S2C `set_entity_data` 0x65：SetEntityData（物品栈元数据 index 8 type Slot(7)）
//! - S2C `remove_entities` 0x4E：RemoveEntities（despawn/拾取）
//! - S2C `entity_position_sync` 0x23：TeleportEntity 线性路径（掉落/下落同步用绝对坐标）
//! - S2C `move_entity_pos` 0x36：UpdateEntityPosition 线性差量（实现+单测，运行时优先用 0x23）
//! - S2C `take_item_entity` 0x7F：PickupItem 拾取动画（collector=LoginPlay entity_id=1）
//! - S2C `container_set_content` 0x12 / `container_set_slot` 0x14：背包同步（window 0）
//! - C2S `set_carried_item` 0x36：SetHeldItem（**Short** 0..=8，与 S2C 0x6B VarInt 不同）
//! - C2S `container_click` 0x12：ClickContainer（PICKUP/SWAP/QUICK_MOVE/THROW 已实现；
//!   changedSlots/carried 按 jar 实测线格式跳过、不做 hash 校验，见 §7）
//!
//! P18 范围：掉落看得见（Spawn+Metadata）、下落同步（0x23 Teleport）、拾取动画（0x7F
//! 可选但实现）、背包同步（Content/Slot）。窗口整理（ClickContainer 解析）留后续。

use crate::packets::codec::{encode_packet, read_bool, read_f32_be, read_f64_be, write_bool, write_f32_be, write_f64_be};
use crate::{read_varint, write_varint, ProtocolError};

// 以下包 ID 全部编译期从 `mc-registry` 由 data/777/packets.json 生成的 PACKETS 表派生。

/// S2C Spawn Entity（掉落物）：`add_entity`。
pub const PLAY_SPAWN_ENTITY_S2C_ID: i32 = super::packet_id("clientbound.play", "add_entity");
/// S2C Set Entity Metadata：`set_entity_data`。
pub const PLAY_SET_ENTITY_DATA_S2C_ID: i32 = super::packet_id("clientbound.play", "set_entity_data");
/// S2C Remove Entities：`remove_entities`。
pub const PLAY_REMOVE_ENTITIES_S2C_ID: i32 = super::packet_id("clientbound.play", "remove_entities");
/// S2C Entity Position Sync：`entity_position_sync`（线性路径，绝对坐标同步）。
/// 0x23 历史上被误称为 TeleportEntity（Pumpkin 的 `teleport_entity` 是另一个包 0x80）；
/// 包体不变，仅名字改正。
pub const PLAY_ENTITY_POSITION_SYNC_S2C_ID: i32 = super::packet_id("clientbound.play", "entity_position_sync");
/// S2C Update Entity Position：`move_entity_pos`（线性差量 step=0）。
pub const PLAY_UPDATE_ENTITY_POS_S2C_ID: i32 = super::packet_id("clientbound.play", "move_entity_pos");
/// S2C Update Entity Position and Rotation：`move_entity_pos_rot`（差量 + 角度，step=0）。
pub const PLAY_UPDATE_ENTITY_POS_ROT_S2C_ID: i32 = super::packet_id("clientbound.play", "move_entity_pos_rot");
/// S2C Update Entity Rotation：`move_entity_rot`（角度）。
pub const PLAY_UPDATE_ENTITY_ROT_S2C_ID: i32 = super::packet_id("clientbound.play", "move_entity_rot");
/// S2C Pickup Item：`take_item_entity`（拾取动画，不删实体不加背包，需另发 Remove+背包）。
pub const PLAY_PICKUP_ITEM_S2C_ID: i32 = super::packet_id("clientbound.play", "take_item_entity");
/// S2C Set Container Content：`container_set_content`（window 0=玩家背包）。
pub const PLAY_SET_CONTAINER_CONTENT_S2C_ID: i32 = super::packet_id("clientbound.play", "container_set_content");
/// S2C Set Container Slot：`container_set_slot`（window 0=玩家背包）。
pub const PLAY_SET_CONTAINER_SLOT_S2C_ID: i32 = super::packet_id("clientbound.play", "container_set_slot");
/// P68: S2C Set Container Data（0x13，生成表真值）：炉子进度/火候同步。
/// jar 真值（AbstractFurnaceMenu ContainerData）：0=litTimeRemaining、1=litTotalTime、2=cookingTimer、3=cookingTotalTime。
pub const PLAY_SET_CONTAINER_DATA_S2C_ID: i32 = super::packet_id("clientbound.play", "container_set_data");
/// S2C Open Screen：`open_screen`（777 clientbound play = 60 = 0x3c，数据表真值）。
pub const PLAY_OPEN_SCREEN_S2C_ID: i32 = super::packet_id("clientbound.play", "open_screen");

/// `minecraft:menu` 注册表里 `crafting`（工作台）的菜单类型 ID = **12（jar 逆向确认）**。
///
/// 依据：官方 26.3 release 客户端 jar（`client.jar` 41,483,720 B，version manifest
/// `latest.release=26.3`）反编译：
/// - `net.minecraft.world.inventory.MenuType` 的静态注册顺序为
///   generic_9x1..9x6(0–5), generic_3x3(6), crafter_3x3(7), anvil(8), beacon(9),
///   blast_furnace(10), brewing_stand(11), **crafting(12)**, …；内建注册表从 0 递增。
/// - `ClientboundOpenScreenPacket.STREAM_CODEC` = `CONTAINER_ID`(VarInt) +
///   `ByteBufCodecs.registry(Registries.MENU)`(VarInt) + `ComponentSerialization.TRUSTED_STREAM_CODEC`，
///   **只有三个字段，无 menu 附加 NBT**。
/// - 标题：纯文本 component；**2026-11-27 真机校准**：客户端对具名写法报
///   `open_screen ... found 10 bytes extra`，故标题是**无名** StringTag
///  （`0x08` + payload 直写，无空根名），不是 `writeNbt` 具名形式。
/// `server.toml::workbench_menu_id` 仍可覆盖以便 A/B；真机抓包可作为最终复核。
pub const CRAFTING_MENU_TYPE_ID: i32 = 12;
/// P127 铁砧菜单 `anvil` = **8**（双源一致才发 GUI，不猜字节）：
/// 1. jar 源：上方 `MenuType.<clinit>` 注册序 `generic_9x1..9x6(0–5),
///    generic_3x3(6), crafter_3x3(7), anvil(8), …`（与已真机校准的
///    crafting=12 同一推导链互证）。
/// 2. Pumpkin 源（只读参照，**26.3 钉版** `0.2.2+26.3-26.60`）：
///    `crates/pumpkin-data/src/generated/screen.rs` 的 `WindowType` 枚举序
///    `Generic9x1(0)/…/Crafter3x3(7)/Anvil(8)/Beacon(9)/…`，与其
///    `assets/screens.json` 同序列表一致。
/// 注意：Pumpkin master 在 26.3 之后插入了 `Jukebox`（会把 Anvil 推到 9），
/// 那是新版本口径，**不适用**于本服 26.3/777 目标——引用 Pumpkin 时必须
/// 钉 26.3 版本。标题口径同工作台（P57）：纯文本无名 StringTag
/// （`OpenScreen::encode_body` 已是该形），无 menu 附加字段。
pub const ANVIL_MENU_TYPE_ID: i32 = 8;
/// P106: 同一条 `MenuType.<clinit>` 推导链的 enchantment（紧随 crafting=12）。
pub const ENCHANTMENT_MENU_TYPE_ID: i32 = 13;
/// P67: jar MenuType.<clinit> ldc顺序真值 crafting(12) enchantment(13) furnace(14) grindstone(15) hopper(16) lectern(17) loom(18) merchant(19) shulker_box(20) smithing(21) smoker(22) cartography_table(23) stonecutter(24)；切石机 INPUT=0/RESULT=1，经C2S container_button_click(0x11)选配方。
pub const FURNACE_MENU_TYPE_ID: i32 = 14;
pub const BLAST_FURNACE_MENU_TYPE_ID: i32 = 10;
pub const SMOKER_MENU_TYPE_ID: i32 = 22;
pub const BREWING_STAND_MENU_TYPE_ID: i32 = 11;
pub const SMITHING_MENU_TYPE_ID: i32 = 21;
pub const STONECUTTER_MENU_TYPE_ID: i32 = 24;
/// P108 村民交易菜单 `merchant` = **19**：与上方 `MenuType.<clinit>` 注册序
/// （crafting=12 / smithing=21 / stonecutter=24 已逐项校准）同一推导链，jar 头注已记。
pub const MERCHANT_MENU_TYPE_ID: i32 = 19;
/// P96 箱子菜单类型 ID = **2**（`generic_9x3`，单箱 27 槽）。双源确认（不猜字节）：
/// 1. jar 源：上方 `MenuType.<clinit>` 注册顺序真值 `generic_9x1..9x6(0–5)`，
///    故 generic_9x3 为第 3 个 = 2（且与已校准的 crafting=12 同一推导链互证：
///    0..5 六个 generic_9xN、6 generic_3x3、7 crafter、8 anvil、9 beacon、
///    10 blast_furnace、11 brewing_stand、**12 crafting**，与真机 12 一致）。
/// 2. Pumpkin 源（只读参照，master）：`crates/pumpkin-data/src/generated/screen.rs`
///    的 `WindowType` 枚举序 Generic9x1(0)/Generic9x2(1)/Generic9x3(2)/… 与
///    `assets/screens.json` 的同序列表一致，其 `GenericContainerScreenHandler::
///    create_generic_9x3` 明确「Creates a generic 9x3 container (single chest)」。
/// 两源同得 2 才发 GUI；数值对不上时应停发而非猜（见 mc-network chest 头注）。
pub const GENERIC_9X3_MENU_TYPE_ID: i32 = 2;
/// P115 双格箱菜单 `generic_9x6` = **5**：同一 `MenuType.<clinit>` 注册序
/// `generic_9x1..9x6(0–5)` 的第 6 个（9x3=2 同链已校准互证）；Pumpkin
/// `WindowType` 枚举序 Generic9x6 下标亦为 5，双源一致才发双格 GUI。
pub const GENERIC_9X6_MENU_TYPE_ID: i32 = 5;
/// P96 C2S 关闭容器：`container_close`（777 serverbound.play=19，生成表真值；
/// Pumpkin `SCloseContainer` 同形：仅 VarInt window_id 一个字段）。
pub const PLAY_CLOSE_CONTAINER_C2S_ID: i32 = super::packet_id("serverbound.play", "container_close");
/// P96 S2C 关闭容器：`container_close`（777 clientbound.play=17，生成表真值）。
/// 本任务只消费 C2S 侧（回收会话）；S2C 侧暂不发送（见 chest 头注残留）。
pub const PLAY_CLOSE_CONTAINER_S2C_ID: i32 = super::packet_id("clientbound.play", "container_close");
/// C2S Set Held Item / Click Container 的 ID 见 `play_block`
///（`PLAY_SET_HELD_ITEM_C2S_ID` 0x36 / `PLAY_CLICK_CONTAINER_C2S_ID` 0x12）：
/// C2S 0x36 是 Short（本文件 `decode_set_held_item_c2s`），注意 S2C 同名包是 VarInt。
/// S2C Set Held Slot：`set_held_slot`（clientbound.play=107=0x6B，生成表断言锁定）——
/// 服务端→客户端同步选中快捷栏（VarInt 0..=8）；Join 时必发一次，对齐客户端默认选 0。
pub const PLAY_SET_HELD_SLOT_S2C_ID: i32 = super::packet_id("clientbound.play", "set_held_slot");
/// S2C Set Experience：`set_experience`（clientbound.play 105 = 0x69，777 生成表查得）。
pub const PLAY_SET_EXPERIENCE_S2C_ID: i32 = super::packet_id("clientbound.play", "set_experience");

/// S2C Set Held Slot 包体：VarInt 选中槽 0..=8（越界由调用方保证不发送）。
pub fn encode_set_held_slot_s2c(slot: u8) -> Vec<u8> {
    let mut out = Vec::new();
    write_varint(slot as i32, &mut out);
    out
}

/// `minecraft:item` 在 EntityType 注册表中的位置，编译期从 `mc-registry` 由
/// data/777/entities.json 生成的 ENTITIES 表派生（26.3 实测值 72）。
pub const ITEM_ENTITY_TYPE_ID: i32 = super::entity_id("minecraft:item");

/// P31 `minecraft:experience_orb` 在 EntityType 注册表中的位置，编译期从 `mc-registry`
/// 由 data/777/entities.json 生成的 ENTITIES 表派生（26.3 实测值 50）。
pub const EXPERIENCE_ORB_ENTITY_TYPE_ID: i32 = super::entity_id("minecraft:experience_orb");

/// P43 `minecraft:player` 在 EntityType 注册表中的位置（data/777/entities.json = 159）。
/// 注意：`add_entity` 的本地玩家实体不能被客户端自己 Spawn（wiki Spawn Entity），
/// 本服只对**其它连接**发这个 type 的 Spawn，自己仍用 LoginPlay 的 entity_id=1。
pub const PLAYER_ENTITY_TYPE_ID: i32 = super::entity_id("minecraft:player");

/// 玩家背包窗口 ID（window 0）。
/// P67 C2S ContainerButtonClick 包 ID（serverbound.play=17=0x11，生成表真值）。
pub const PLAY_CONTAINER_BUTTON_CLICK_C2S_ID: i32 = 17;
pub const PLAYER_INVENTORY_WINDOW_ID: i32 = 0;
/// 玩家背包槽位数（container_set_content 的 Slot 数组长度，见 Inventory 窗口表）。
pub const PLAYER_INVENTORY_SLOT_COUNT: usize = 46;

/// Slot 空（count=0，后无字段）。
pub const SLOT_EMPTY_COUNT: i32 = 0;

fn read_short_be(buf: &[u8]) -> Result<(i16, usize), ProtocolError> {
    if buf.len() < 2 {
        return Err(ProtocolError::UnexpectedEof);
    }
    Ok((i16::from_be_bytes([buf[0], buf[1]]), 2))
}

fn write_short_be(v: i16, out: &mut Vec<u8>) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn read_uuid(buf: &[u8]) -> Result<(u128, usize), ProtocolError> {
    if buf.len() < 16 {
        return Err(ProtocolError::UnexpectedEof);
    }
    let mut b = [0u8; 16];
    b.copy_from_slice(&buf[..16]);
    Ok((u128::from_be_bytes(b), 16))
}

fn write_uuid(v: u128, out: &mut Vec<u8>) {
    out.extend_from_slice(&v.to_be_bytes());
}

// ---------------------------------------------------------------------------
// Slot（背包/实体元数据）：空，或无 component 的普通物品，或带
// potion_contents 组分的药水瓶（B返工真值路线）。P100 起扩展为有序组件 patch：
// `potion` 朴素条目（53）+ `components` 其余 added 条目（保序）+ `removed` 移除表。
// 通用 codec 与 122 条注册表在 `play_components`（双源见该文件头注）。
// 线格式（jar 26.3 `ItemStack$1` + `DataComponentPatch` STREAM_CODEC）：count VarInt；
// count<=0 时结束；否则 item_id VarInt + add数 VarInt + remove数 VarInt；
// add 条目逐个为组分类型 VarInt + 载荷（无长度前缀，组分 codec 自定界）。
// potion_contents（注册序第 53 个）：载荷 = potion是否在位 u8 + 在位时 holder VarInt
// （`PotionIds` 顺序：water=0 … infested=45）+ customColor是否在位 u8（本服永 0）
// + customEffects 个数 VarInt（本服永 0）+ customName是否在位 u8（本服永 0）。
// 可信解码：(0,0) 无组分、53 朴素形与双源确认组件接受，其余整包拒绝（无长度前缀
// 跳不过，报错不断流错位，沿用旧口径）；P100 起 remove≠0 与多条 added 合法接受。
// `potion` 字段语义不变：`minecraft:potion` holder id（非 POTIONS 下标，映射见
// `mc_world::brewing::{potion_holder_id,potion_index_from_holder}`）。
// 编码序：`components` 按序在前，朴素 potion 条目（若 `potion`=Some 且 components
// 无 53 条目）在其后合成追加；纯 potion/纯无组分时与 P74 逐字节一致（金标准在单测）。
// ---------------------------------------------------------------------------

use super::play_components::ComponentEntry;
pub use super::play_components::angle_byte;
pub use super::play_components::POTION_CONTENTS_COMPONENT;

/// 普通物品栈；药水瓶可带 `potion` 类型（`None` = 无组分），其余组件在 `components`（有序、不含朴素 53）。
#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    pub count: i32,
    pub item_id: i32,
    /// `minecraft:potion` holder id（`Some` 时按 potion_contents 组分发包，朴素载荷）。
    pub potion: Option<u32>,
    /// 其余 added 组件（保序；非朴素 53 载荷只能经 delimited 入口以 Raw(53) 在此出现）。
    pub components: Vec<ComponentEntry>,
    /// removed 组件类型号（patch 语义：删除该类型、回原型默认）。
    pub removed: Vec<i32>,
}

impl Slot {
    pub fn empty() -> Self {
        Self {
            count: 0,
            item_id: 0,
            potion: None,
            components: Vec::new(),
            removed: Vec::new(),
        }
    }

    /// 无组分 plain 构造（旧调用方糖）：`potion=None`、组件空。
    pub fn plain(count: i32, item_id: i32) -> Self {
        Self {
            count,
            item_id,
            potion: None,
            components: Vec::new(),
            removed: Vec::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.count <= 0
    }
}

// ---------------------------------------------------------------------------
// LpVec3（Spawn/速度用，见 Data types#LpVec3）：0 向量编 1 字节 0x00。
// ---------------------------------------------------------------------------

/// 低精度速度向量（与 wiki 伪代码同构，大小端按“前 2 字节小端、后 4 字节大端”）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LpVec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

// ---------------------------------------------------------------------------
// Spawn Entity（掉落物）：entity_id + uuid + type(72) + xyz + LpVec3 + 角度 + data(0)。
// ---------------------------------------------------------------------------

/// 掉落物生成（S2C 0x01，`minecraft:item`，data=0 无额外 Object data）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpawnItemEntity {
    pub entity_id: i32,
    pub uuid: u128,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub vel: LpVec3,
    pub pitch: u8,
    pub yaw: u8,
    pub head_yaw: u8,
}

impl SpawnItemEntity {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        write_uuid(self.uuid, out);
        write_varint(ITEM_ENTITY_TYPE_ID, out);
        write_f64_be(self.x, out);
        write_f64_be(self.y, out);
        write_f64_be(self.z, out);
        self.vel.encode_body(out);
        out.push(self.pitch);
        out.push(self.yaw);
        out.push(self.head_yaw);
        write_varint(0, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (entity_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (uuid, n) = read_uuid(&buf[off..])?;
        off += n;
        let (typ, n) = read_varint(&buf[off..])?;
        off += n;
        if typ != ITEM_ENTITY_TYPE_ID {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (x, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (y, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (z, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (vel, n) = LpVec3::decode_body(&buf[off..])?;
        off += n;
        if buf.len() < off + 3 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (pitch, yaw, head_yaw) = (buf[off], buf[off + 1], buf[off + 2]);
        off += 3;
        let (data, n) = read_varint(&buf[off..])?;
        off += n;
        if data != 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        Ok((
            Self {
                entity_id,
                uuid,
                x,
                y,
                z,
                vel,
                pitch,
                yaw,
                head_yaw,
            },
            off,
        ))
    }
}

pub fn encode_spawn_item_packet(v: &SpawnItemEntity, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_SPAWN_ENTITY_S2C_ID, &body, out);
}

// ---------------------------------------------------------------------------
// P31 经验球生成：复用 add_entity 包体（wiki §Spawn Entity 对全部实体通用），
// 只把 type 换成 50（minecraft:experience_orb），data 仍为 0。
// data/777/packets.json 没有 spawn_experience_orb 的 ID，故不猜新包，保守复用已验证包。
// ---------------------------------------------------------------------------

/// 经验球生成（S2C 0x01，`minecraft:experience_orb`，data=0）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpawnExperienceOrb {
    pub entity_id: i32,
    pub uuid: u128,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub vel: LpVec3,
    pub pitch: u8,
    pub yaw: u8,
    pub head_yaw: u8,
}

impl SpawnExperienceOrb {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        write_uuid(self.uuid, out);
        write_varint(EXPERIENCE_ORB_ENTITY_TYPE_ID, out);
        write_f64_be(self.x, out);
        write_f64_be(self.y, out);
        write_f64_be(self.z, out);
        self.vel.encode_body(out);
        out.push(self.pitch);
        out.push(self.yaw);
        out.push(self.head_yaw);
        write_varint(0, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (entity_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (uuid, n) = read_uuid(&buf[off..])?;
        off += n;
        let (typ, n) = read_varint(&buf[off..])?;
        off += n;
        if typ != EXPERIENCE_ORB_ENTITY_TYPE_ID {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (x, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (y, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (z, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (vel, n) = LpVec3::decode_body(&buf[off..])?;
        off += n;
        if buf.len() < off + 3 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (pitch, yaw, head_yaw) = (buf[off], buf[off + 1], buf[off + 2]);
        off += 3;
        let (data, n) = read_varint(&buf[off..])?;
        off += n;
        if data != 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        Ok((
            Self {
                entity_id,
                uuid,
                x,
                y,
                z,
                vel,
                pitch,
                yaw,
                head_yaw,
            },
            off,
        ))
    }
}

pub fn encode_spawn_experience_orb_packet(v: &SpawnExperienceOrb, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_SPAWN_ENTITY_S2C_ID, &body, out);
}

// ---------------------------------------------------------------------------
// P43 玩家实体生成：复用 `add_entity` 已验证包体，type=159、data=0。
// 来源：minecraft.wiki 26.3/777 §Spawn Entity（字段顺序与 item/orb 完全一致，
// 只有 Type 不同）+ §Object data（player 不在需要 Data 的实体列表里，故 data=0）。
// ---------------------------------------------------------------------------

/// 玩家实体生成（S2C `add_entity`，`minecraft:player`=159，data=0）。
///
/// 只发给视距内**其它**连接；客户端自己的实体由 LoginPlay 隐式创建（wiki 明确
/// 不可对本地玩家发此包）。entity_id 是服务端分配的对外唯一 id，不是 1。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpawnPlayerEntity {
    pub entity_id: i32,
    pub uuid: u128,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub vel: LpVec3,
    pub pitch: u8,
    pub yaw: u8,
    pub head_yaw: u8,
}

impl SpawnPlayerEntity {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        write_uuid(self.uuid, out);
        write_varint(PLAYER_ENTITY_TYPE_ID, out);
        write_f64_be(self.x, out);
        write_f64_be(self.y, out);
        write_f64_be(self.z, out);
        self.vel.encode_body(out);
        out.push(self.pitch);
        out.push(self.yaw);
        out.push(self.head_yaw);
        write_varint(0, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (entity_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (uuid, n) = read_uuid(&buf[off..])?;
        off += n;
        let (typ, n) = read_varint(&buf[off..])?;
        off += n;
        if typ != PLAYER_ENTITY_TYPE_ID {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (x, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (y, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (z, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (vel, n) = LpVec3::decode_body(&buf[off..])?;
        off += n;
        if buf.len() < off + 3 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (pitch, yaw, head_yaw) = (buf[off], buf[off + 1], buf[off + 2]);
        off += 3;
        let (data, n) = read_varint(&buf[off..])?;
        off += n;
        if data != 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        Ok((
            Self {
                entity_id,
                uuid,
                x,
                y,
                z,
                vel,
                pitch,
                yaw,
                head_yaw,
            },
            off,
        ))
    }
}

pub fn encode_spawn_player_packet(v: &SpawnPlayerEntity, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_SPAWN_ENTITY_S2C_ID, &body, out);
}

// ---------------------------------------------------------------------------
// Set Entity Data：entity_id + [index 8 u8, type 7 varint, Slot] + 0xFF。
// ---------------------------------------------------------------------------

/// 掉落物物品栈元数据（S2C 0x65，index 8 / type Slot(7)）。
#[derive(Debug, Clone, PartialEq)]
pub struct ItemEntityData {
    pub entity_id: i32,
    pub slot: Slot,
}

impl ItemEntityData {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        out.push(8);
        write_varint(7, out);
        self.slot.encode_body(out);
        out.push(0xFF);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (entity_id, n) = read_varint(&buf[off..])?;
        off += n;
        if buf.len() < off + 1 || buf[off] != 8 {
            return Err(ProtocolError::UnexpectedEof);
        }
        off += 1;
        let (typ, n) = read_varint(&buf[off..])?;
        off += n;
        if typ != 7 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (slot, n) = Slot::decode_body(&buf[off..])?;
        off += n;
        if buf.len() <= off || buf[off] != 0xFF {
            return Err(ProtocolError::UnexpectedEof);
        }
        off += 1;
        Ok((Self { entity_id, slot }, off))
    }
}

pub fn encode_set_entity_data_packet(v: &ItemEntityData, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_SET_ENTITY_DATA_S2C_ID, &body, out);
}

// ---------------------------------------------------------------------------
// P31 经验球元数据（S2C 0x65）：index 8 / type VarInt(1) / 经验值 VarInt + 0xFF。
// wiki Entity metadata §Experience Orb：index 8 = VarInt(1) = 「orb 拾取时给的经验」。
// ---------------------------------------------------------------------------

/// 经验球的经验值元数据（决定客户端渲染大小与球内数值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XpOrbEntityData {
    pub entity_id: i32,
    pub amount: i32,
}

impl XpOrbEntityData {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        out.push(8);
        write_varint(1, out); // EntityDataSerializers.INT
        write_varint(self.amount, out);
        out.push(0xFF);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (entity_id, n) = read_varint(&buf[off..])?;
        off += n;
        if buf.len() <= off || buf[off] != 8 {
            return Err(ProtocolError::UnexpectedEof);
        }
        off += 1;
        let (typ, n) = read_varint(&buf[off..])?;
        off += n;
        if typ != 1 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (amount, n) = read_varint(&buf[off..])?;
        off += n;
        if buf.len() <= off || buf[off] != 0xFF {
            return Err(ProtocolError::UnexpectedEof);
        }
        off += 1;
        Ok((Self { entity_id, amount }, off))
    }
}

pub fn encode_xp_orb_data_packet(v: &XpOrbEntityData, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_SET_ENTITY_DATA_S2C_ID, &body, out);
}

// ---------------------------------------------------------------------------
// Remove Entities：Prefixed Array VarInt。
// ---------------------------------------------------------------------------

/// 实体销毁（S2C 0x4E，despawn/拾取）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveEntities {
    pub ids: Vec<i32>,
}

impl RemoveEntities {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.ids.len() as i32, out);
        for id in &self.ids {
            write_varint(*id, out);
        }
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (len, n) = read_varint(&buf[off..])?;
        off += n;
        if len < 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut ids = Vec::with_capacity(len as usize);
        for _ in 0..len {
            let (id, n) = read_varint(&buf[off..])?;
            off += n;
            ids.push(id);
        }
        Ok((Self { ids }, off))
    }
}

pub fn encode_remove_entities_packet(v: &RemoveEntities, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_REMOVE_ENTITIES_S2C_ID, &body, out);
}

// ---------------------------------------------------------------------------
// Teleport Entity（entity_position_sync 0x23，线性路径）：entity + path=0 + xyz +
// yaw/pitch f32 + on_ground。运行时掉落同步用它（绝对坐标，不依赖差量基准）。
// ---------------------------------------------------------------------------

/// 实体传送/位置同步（S2C 0x23，线性路径 path=0）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TeleportEntitySync {
    pub entity_id: i32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
}

impl TeleportEntitySync {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        write_varint(0, out);
        write_f64_be(self.x, out);
        write_f64_be(self.y, out);
        write_f64_be(self.z, out);
        write_f32_be(self.yaw, out);
        write_f32_be(self.pitch, out);
        write_bool(self.on_ground, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (entity_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (path, n) = read_varint(&buf[off..])?;
        off += n;
        if path != 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (x, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (y, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (z, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (yaw, n) = read_f32_be(&buf[off..])?;
        off += n;
        let (pitch, n) = read_f32_be(&buf[off..])?;
        off += n;
        let (on_ground, n) = read_bool(&buf[off..])?;
        off += n;
        Ok((
            Self {
                entity_id,
                x,
                y,
                z,
                yaw,
                pitch,
                on_ground,
            },
            off,
        ))
    }
}

pub fn encode_teleport_entity_packet(v: &TeleportEntitySync, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_ENTITY_POSITION_SYNC_S2C_ID, &body, out);
}

// ---------------------------------------------------------------------------
// Update Entity Position（move_entity_pos 0x36，step=0 线性差量）：
// properties bit0=on_ground，高位 step 数（本实现只发 0，即单组 Short 差量）。
// ---------------------------------------------------------------------------

/// 实体位置差量（S2C 0x36，step=0；差量=(新-旧)*4096，四舍五入 clamp 到 i16）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdateEntityPos {
    pub entity_id: i32,
    pub on_ground: bool,
    pub dx: i16,
    pub dy: i16,
    pub dz: i16,
}

impl UpdateEntityPos {
    /// 由新旧绝对坐标算差量（与客户端 fixed-point 12 位小数一致）。
    pub fn delta(old: f64, new: f64) -> i16 {
        ((new - old) * 4096.0).round().clamp(i16::MIN as f64, i16::MAX as f64) as i16
    }

    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        write_varint(if self.on_ground { 1 } else { 0 }, out);
        write_short_be(self.dx, out);
        write_short_be(self.dy, out);
        write_short_be(self.dz, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (entity_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (props, n) = read_varint(&buf[off..])?;
        off += n;
        if props >> 1 != 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (dx, n) = read_short_be(&buf[off..])?;
        off += n;
        let (dy, n) = read_short_be(&buf[off..])?;
        off += n;
        let (dz, n) = read_short_be(&buf[off..])?;
        off += n;
        Ok((
            Self {
                entity_id,
                on_ground: props & 1 != 0,
                dx,
                dy,
                dz,
            },
            off,
        ))
    }
}

pub fn encode_update_entity_pos_packet(v: &UpdateEntityPos, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_UPDATE_ENTITY_POS_S2C_ID, &body, out);
}

// ---------------------------------------------------------------------------
// P43 Update Entity Position and Rotation（move_entity_pos_rot 55/0x37）：
// entity_id VarInt + properties VarInt(bit0 on_ground，高位 step=0) +
// 3×Short 差量 + yaw/pitch Angle（新角度，不是差量）。
// Update Entity Rotation（move_entity_rot 57/0x39）：
// entity_id VarInt + on_ground Boolean + yaw/pitch Angle。
// 来源：minecraft.wiki 26.3/777 §Update Entity Position and Rotation /
// §Update Entity Rotation（与已实现的 0x36 同一 Properties/差量口径）。
// ---------------------------------------------------------------------------

/// 实体位置+朝向差量（S2C `move_entity_pos_rot`，step=0）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdateEntityPosRot {
    pub entity_id: i32,
    pub on_ground: bool,
    pub dx: i16,
    pub dy: i16,
    pub dz: i16,
    pub yaw: u8,
    pub pitch: u8,
}

impl UpdateEntityPosRot {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        write_varint(if self.on_ground { 1 } else { 0 }, out);
        write_short_be(self.dx, out);
        write_short_be(self.dy, out);
        write_short_be(self.dz, out);
        out.push(self.yaw);
        out.push(self.pitch);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (entity_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (props, n) = read_varint(&buf[off..])?;
        off += n;
        if props >> 1 != 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (dx, n) = read_short_be(&buf[off..])?;
        off += n;
        let (dy, n) = read_short_be(&buf[off..])?;
        off += n;
        let (dz, n) = read_short_be(&buf[off..])?;
        off += n;
        if buf.len() < off + 2 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (yaw, pitch) = (buf[off], buf[off + 1]);
        off += 2;
        Ok((
            Self {
                entity_id,
                on_ground: props & 1 != 0,
                dx,
                dy,
                dz,
                yaw,
                pitch,
            },
            off,
        ))
    }
}

pub fn encode_update_entity_pos_rot_packet(v: &UpdateEntityPosRot, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_UPDATE_ENTITY_POS_ROT_S2C_ID, &body, out);
}

/// 实体朝向（S2C `move_entity_rot`）：绝对角度 + on_ground。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdateEntityRot {
    pub entity_id: i32,
    pub on_ground: bool,
    pub yaw: u8,
    pub pitch: u8,
}

impl UpdateEntityRot {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        write_bool(self.on_ground, out);
        out.push(self.yaw);
        out.push(self.pitch);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (entity_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (on_ground, n) = read_bool(&buf[off..])?;
        off += n;
        if buf.len() < off + 2 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (yaw, pitch) = (buf[off], buf[off + 1]);
        off += 2;
        Ok((Self { entity_id, on_ground, yaw, pitch }, off))
    }
}

pub fn encode_update_entity_rot_packet(v: &UpdateEntityRot, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_UPDATE_ENTITY_ROT_S2C_ID, &body, out);
}

// ---------------------------------------------------------------------------
// Pickup Item（take_item_entity 0x7F）：纯拾取动画，不删实体不加背包。
// ---------------------------------------------------------------------------

/// 拾取动画（S2C 0x7F；collector 取 LoginPlay entity_id=1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TakeItemEntity {
    pub collected_id: i32,
    pub collector_id: i32,
    pub count: i32,
}

impl TakeItemEntity {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.collected_id, out);
        write_varint(self.collector_id, out);
        write_varint(self.count, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (collected_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (collector_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (count, n) = read_varint(&buf[off..])?;
        off += n;
        Ok((Self { collected_id, collector_id, count }, off))
    }
}

pub fn encode_take_item_packet(v: &TakeItemEntity, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_PICKUP_ITEM_S2C_ID, &body, out);
}

// ---------------------------------------------------------------------------
// P31 Set Experience（S2C 0x69）：Float 进度 + VarInt 等级 + VarInt 总经验。
// 来源：wiki §Set Experience（ID 105/0x69）+ data/777/packets.json set_experience。
// ---------------------------------------------------------------------------

/// 经验/等级同步包体（客户端经验条与等级显示）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SetExperience {
    /// 当前等级内进度 0.0..=1.0。
    pub progress: f32,
    pub level: i32,
    /// 总经验值（wiki Total Experience）。
    pub total: i32,
}

impl SetExperience {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_f32_be(self.progress, out);
        write_varint(self.level, out);
        write_varint(self.total, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (progress, n) = read_f32_be(&buf[off..])?;
        off += n;
        let (level, n) = read_varint(&buf[off..])?;
        off += n;
        let (total, n) = read_varint(&buf[off..])?;
        off += n;
        Ok((Self { progress, level, total }, off))
    }
}

pub fn encode_set_experience_packet(v: &SetExperience, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_SET_EXPERIENCE_S2C_ID, &body, out);
}

// ---------------------------------------------------------------------------
// Open Screen（S2C 0x3c）：B6 工作台 GUI 骨架（包 ID 是数据表真值，菜单 ID 推导）。
// ---------------------------------------------------------------------------

/// 打开客户端容器界面。线格式（**2026-11-27 真机抓包校准**：客户端
/// `PacketDecoder` 报 `open_screen ... found 10 bytes extra`，证明标题是
/// **无名 NBT tag**——`0x08` 后直接跟 payload（u16be 长度 + UTF-8），
/// **没有**具名根的 2 字节空名；之前按 `writeNbt` 具名写多 2 字节是错的）：
/// VarInt window_id + VarInt menu_type + 无名 StringTag title，
/// **无 menu 附加字段**（`StreamCodec.composite` 只有三项）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenScreen {
    pub window_id: i32,
    pub menu_type: i32,
    /// 纯文本标题：无名 StringTag（tag id `0x08` + payload 直写，
    /// 无空根名；真机 `10 bytes extra` 证明具名写法多 2 字节）。
    pub title: String,
}

impl OpenScreen {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.window_id, out);
        write_varint(self.menu_type, out);
        // 无名 tag：类型字节 + payload（u16be 长度 + UTF-8），无根名。
        out.push(crate::packets::nbt::TAG_STRING);
        crate::packets::nbt::NbtTag::String(self.title.clone()).write_payload(out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (window_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (menu_type, n) = read_varint(&buf[off..])?;
        off += n;
        if buf.get(off) != Some(&crate::packets::nbt::TAG_STRING) {
            return Err(ProtocolError::UnexpectedEof);
        }
        off += 1;
        match crate::packets::nbt::read_nbt_payload(crate::packets::nbt::TAG_STRING, &buf[off..]) {
            Ok((crate::packets::nbt::NbtTag::String(title), n)) => Ok((Self { window_id, menu_type, title }, off + n)),
            _ => Err(ProtocolError::UnexpectedEof),
        }
    }
}

pub fn encode_open_screen_packet(v: &OpenScreen, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_OPEN_SCREEN_S2C_ID, &body, out);
}

// ---------------------------------------------------------------------------
// 背包同步（window 0）：Content=全量 46 槽 + 手持物；Slot=单槽。
// ---------------------------------------------------------------------------

/// 全量背包（S2C 0x12，window 0，46 槽 + 手持空）。
#[derive(Debug, Clone, PartialEq)]
pub struct SetContainerContent {
    pub window_id: i32,
    pub state_id: i32,
    pub slots: Vec<Slot>,
    pub carried: Slot,
}

impl SetContainerContent {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.window_id, out);
        write_varint(self.state_id, out);
        write_varint(self.slots.len() as i32, out);
        for s in &self.slots {
            s.encode_body(out);
        }
        self.carried.encode_body(out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (window_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (state_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (len, n) = read_varint(&buf[off..])?;
        off += n;
        if len < 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut slots = Vec::with_capacity(len as usize);
        for _ in 0..len {
            let (s, n) = Slot::decode_body(&buf[off..])?;
            off += n;
            slots.push(s);
        }
        let (carried, n) = Slot::decode_body(&buf[off..])?;
        off += n;
        Ok((Self { window_id, state_id, slots, carried }, off))
    }
}

pub fn encode_set_container_content_packet(v: &SetContainerContent, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_SET_CONTAINER_CONTENT_S2C_ID, &body, out);
}

/// 单槽背包（S2C 0x14，window 0）。
#[derive(Debug, Clone, PartialEq)]
pub struct SetContainerSlot {
    pub window_id: i32,
    pub state_id: i32,
    pub slot: i16,
    pub data: Slot,
}

impl SetContainerSlot {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.window_id, out);
        write_varint(self.state_id, out);
        write_short_be(self.slot, out);
        self.data.encode_body(out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (window_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (state_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (slot, n) = read_short_be(&buf[off..])?;
        off += n;
        let (data, n) = Slot::decode_body(&buf[off..])?;
        off += n;
        Ok((Self { window_id, state_id, slot, data }, off))
    }
}

pub fn encode_set_container_slot_packet(v: &SetContainerSlot, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_SET_CONTAINER_SLOT_S2C_ID, &body, out);
}

// ---------------------------------------------------------------------------
// P68 Set Container Data（S2C 0x13）：VarInt window + Short property + Short value。
// 来源：wiki ClientboundContainerSetDataPacket + data/777/packets.json container_set_data。
// ---------------------------------------------------------------------------

/// 容器数据同步包体（炉子：0=剩余燃烧、1=燃料总量、2=烧制进度、3=烧制总量）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetContainerData {
    pub window_id: i32,
    pub property: i16,
    pub value: i16,
}

impl SetContainerData {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.window_id, out);
        write_short_be(self.property, out);
        write_short_be(self.value, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (window_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (property, n) = read_short_be(&buf[off..])?;
        off += n;
        let (value, n) = read_short_be(&buf[off..])?;
        off += n;
        Ok((Self { window_id, property, value }, off))
    }
}

// ---------------------------------------------------------------------------
// C2S Set Held Item（0x36）：Short BE 0..=8，越界返回错误（调用方忽略不断线）。
// ---------------------------------------------------------------------------

/// 解析 C2S SetHeldItem（Short；C2S 用 Short，S2C 同名包用 VarInt，不要混）。
pub fn decode_set_held_item_c2s(buf: &[u8]) -> Result<(u8, usize), ProtocolError> {
    let (v, n) = read_short_be(buf)?;
    if !(0..=8).contains(&v) {
        return Err(ProtocolError::UnexpectedEof);
    }
    if buf.len() != n {
        return Err(ProtocolError::UnexpectedEof);
    }
    Ok((v as u8, n))
}

// ---------------------------------------------------------------------------
// C2S Container Click（0x12）：只解析 container/state/slot/button/click_type，
// changedSlots + carriedItem 按 jar 实测 777 线格式跳过（不校验 hash）：
// container VarInt + state VarInt + slot ShortBE + button Byte + clickType VarInt(0..=6)
// + changedSlots(VarInt 条数 + [ShortBE 槽 + hashed 栈]*) + carried(hashed 栈)；
// hashed 栈 = Bool(1B) + [VarInt 物品 + VarInt 数量 + patchmap[
//   added(VarInt 条数 + [VarInt 组件 + I32BE hash]*) + removed(VarInt 条数 + VarInt 组件*)]]。
// 计数设上限防恶意包撑内存；clickType>6 拒绝（777 只有 0..=6）。
// ---------------------------------------------------------------------------

/// C2S 点击类型（ContainerInput ordinal，jar 实测 PICKUP=0..PICKUP_ALL=6）。
pub const CLICK_PICKUP: u8 = 0;
/// Shift+点击整栈搬运。
pub const CLICK_QUICK_MOVE: u8 = 1;
/// 数字键：点击槽 <-> 快捷栏 button 槽交换。
pub const CLICK_SWAP: u8 = 2;
/// 背包打开时按 Q：扔点击槽里的东西（jar `ContainerInput::THROW` id=4；
/// button=0 扔 1 个，button=1 扔整栈；要求光标为空，否则原版无操作）。
pub const CLICK_THROW: u8 = 4;
/// 创造模式中键克隆整组（jar `ContainerInput::CLONE` id=3；生存服恒无操作，
/// 本服生存玩法写死，见 gameplay 硬编码）。
pub const CLICK_CLONE: u8 = 3;
/// 拖拽分堆（jar `ContainerInput::QUICK_CRAFT` id=5）：button = phase + 4*mode；phase 0/1/2 = 起拖
///（左/右/中），划过加槽/落子；mode 0/1/2 = 左/右/中；中键拖拽生存服无操作。
pub const CLICK_QUICK_CRAFT: u8 = 5;
/// 双击收集（jar `ContainerInput::PICKUP_ALL` id=6）：全菜单同种进光标直到满栈。
pub const CLICK_PICKUP_ALL: u8 = 6;
/// 点到窗口外（jar `AbstractContainerMenu.SLOT_CLICKED_OUTSIDE = -999`）：
/// PICKUP 在此表示扔光标的东西（左键整栈，右键 1 个），其它类型无操作。
pub const SLOT_CLICKED_OUTSIDE: i16 = -999;

/// C2S ContainerClick（0x12）解析结果（changedSlots/carried 已跳过不返回）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContainerClick {
    pub container_id: i32,
    pub state_id: i32,
    pub slot: i16,
    pub button: i8,
    pub click_type: u8,
}

fn skip_varint(buf: &[u8], off: &mut usize) -> Result<(), ProtocolError> {
    let (_, n) = read_varint(&buf[*off..])?;
    *off += n;
    Ok(())
}

fn skip_bytes(buf: &[u8], off: &mut usize, n: usize) -> Result<(), ProtocolError> {
    if buf.len() < *off + n {
        return Err(ProtocolError::UnexpectedEof);
    }
    *off += n;
    Ok(())
}

/// 跳过一个 HashedPatchMap：added(条数 + [组件 VarInt + I32 hash]*) + removed(条数 + 组件 VarInt*)。
fn skip_patchmap(buf: &[u8], off: &mut usize) -> Result<(), ProtocolError> {
    let (added, n) = read_varint(&buf[*off..])?;
    if !(0..=256).contains(&added) {
        return Err(ProtocolError::UnexpectedEof);
    }
    *off += n;
    for _ in 0..added {
        skip_varint(buf, off)?;
        skip_bytes(buf, off, 4)?;
    }
    let (removed, n) = read_varint(&buf[*off..])?;
    if !(0..=256).contains(&removed) {
        return Err(ProtocolError::UnexpectedEof);
    }
    *off += n;
    for _ in 0..removed {
        skip_varint(buf, off)?;
    }
    Ok(())
}

/// 跳过一个 HashedStack：Bool(1B) + [物品 VarInt + 数量 VarInt + patchmap]。
fn skip_hashed_stack(buf: &[u8], off: &mut usize) -> Result<(), ProtocolError> {
    let (present, n) = read_bool(&buf[*off..])?;
    *off += n;
    if !present {
        return Ok(());
    }
    skip_varint(buf, off)?;
    skip_varint(buf, off)?;
    skip_patchmap(buf, off)
}

/// P67 C2S ContainerButtonClick(0x11)：切石机等经 clickMenuButton 选配方，包体=container VarInt + button VarInt。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContainerButtonClick {
    pub container_id: i32,
    pub button: i32,
}

/// 解析 C2S ContainerButtonClick(0x11)。
pub fn decode_container_button_click(buf: &[u8]) -> Result<(ContainerButtonClick, usize), ProtocolError> {
    let (container_id, n) = read_varint(buf)?;
    let (button, m) = read_varint(&buf[n..])?;
    Ok((ContainerButtonClick { container_id, button }, n + m))
}

/// P96：解析 C2S 关闭容器（`container_close`，包体仅 VarInt window_id；
/// Pumpkin `SCloseContainer { window_id: VarInt }` 同形）。越界/截断返回 Err，
/// 调用方只忽略不断线（与其它点击解析同口径）。
pub fn decode_close_container(buf: &[u8]) -> Result<(i32, usize), ProtocolError> {
    read_varint(buf)
}

/// 解析 C2S ContainerClick（0x12），changedSlots/carried 只跳过。
pub fn decode_container_click(buf: &[u8]) -> Result<(ContainerClick, usize), ProtocolError> {
    let mut off = 0;
    let (container_id, n) = read_varint(&buf[off..])?;
    off += n;
    let (state_id, n) = read_varint(&buf[off..])?;
    off += n;
    let (slot, n) = read_short_be(&buf[off..])?;
    off += n;
    if buf.len() <= off {
        return Err(ProtocolError::UnexpectedEof);
    }
    let button = buf[off] as i8;
    off += 1;
    let (click_type, n) = read_varint(&buf[off..])?;
    off += n;
    if !(0..=6).contains(&click_type) {
        return Err(ProtocolError::UnexpectedEof);
    }
    let (changed, n) = read_varint(&buf[off..])?;
    if !(0..=64).contains(&changed) {
        return Err(ProtocolError::UnexpectedEof);
    }
    off += n;
    for _ in 0..changed {
        let (_, n) = read_short_be(&buf[off..])?;
        off += n;
        skip_hashed_stack(buf, &mut off)?;
    }
    skip_hashed_stack(buf, &mut off)?;
    Ok((
        ContainerClick {
            container_id,
            state_id,
            slot,
            button,
            click_type: click_type as u8,
        },
        off,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::codec::decode_packet_id;

    #[test]
    fn entity_packet_ids_match_777() {
        assert_eq!(PLAY_SPAWN_ENTITY_S2C_ID, 0x01);
        assert_eq!(PLAY_SET_ENTITY_DATA_S2C_ID, 0x65);
        assert_eq!(PLAY_REMOVE_ENTITIES_S2C_ID, 0x4E);
        assert_eq!(PLAY_ENTITY_POSITION_SYNC_S2C_ID, 0x23);
        assert_eq!(PLAY_UPDATE_ENTITY_POS_S2C_ID, 0x36);
        assert_eq!(PLAY_PICKUP_ITEM_S2C_ID, 0x7F);
        assert_eq!(PLAY_SET_CONTAINER_CONTENT_S2C_ID, 0x12);
        assert_eq!(PLAY_SET_CONTAINER_SLOT_S2C_ID, 0x14);
        assert_eq!(PLAY_SET_CONTAINER_DATA_S2C_ID, 0x13);
        assert_eq!(super::super::play_block::PLAY_SET_HELD_ITEM_C2S_ID, 0x36);
        assert_eq!(super::super::play_block::PLAY_CLICK_CONTAINER_C2S_ID, 0x12);
        assert_eq!(PLAY_SET_HELD_SLOT_S2C_ID, 0x6B);
        assert_eq!(ITEM_ENTITY_TYPE_ID, 72);
        // P31：从 data/777 生成表查得，不允许硬编码猜测。
        assert_eq!(PLAY_SET_EXPERIENCE_S2C_ID, 105);
        assert_eq!(EXPERIENCE_ORB_ENTITY_TYPE_ID, 50);
    }

    /// P118/P68：`container_set_data`(0x13) 金标准字节 + 往返。
    /// 线格式（wiki Set Container Property）：WindowID VarInt +
    /// Property ShortBE + Value ShortBE；附魔窗 window=13、属性 0..=9，
    /// 负值（无 clue 时 -1）走 two's complement ShortBE。
    #[test]
    fn set_container_data_golden_bytes_and_roundtrip() {
        let cases: &[(SetContainerData, &[u8])] = &[
            (
                SetContainerData { window_id: 13, property: 0, value: 1 },
                &[0x0d, 0x00, 0x00, 0x00, 0x01],
            ),
            (
                SetContainerData { window_id: 13, property: 9, value: -1 },
                &[0x0d, 0x00, 0x09, 0xff, 0xff],
            ),
            (
                SetContainerData { window_id: 13, property: 3, value: 0x5678 },
                &[0x0d, 0x00, 0x03, 0x56, 0x78],
            ),
            (
                // 炉子窗号沿用同一编码形态（P68），值域含进度 >255。
                SetContainerData { window_id: 3, property: 2, value: 300 },
                &[0x03, 0x00, 0x02, 0x01, 0x2c],
            ),
        ];
        for (pkt, golden) in cases {
            let mut body = Vec::new();
            pkt.encode_body(&mut body);
            assert_eq!(body.as_slice(), *golden, "golden bytes for {pkt:?}");
            let (decoded, used) = SetContainerData::decode_body(&body).unwrap();
            assert_eq!(decoded, *pkt);
            assert_eq!(used, golden.len());
        }
        // 包号双查：生成表常量即 0x13（data/777 packets.json container_set_data=19）。
        assert_eq!(PLAY_SET_CONTAINER_DATA_S2C_ID, 19);
        assert_eq!(PLAY_SET_CONTAINER_DATA_S2C_ID, 0x13);
    }

    /// P55 B6：`open_screen` 包体按官方 26.3 客户端 jar 逆向断言（菜单 ID 已确认；
    /// 2026-11-27 真机 `10 bytes extra` 校准标题为**无名** StringTag）。
    #[test]
    fn open_screen_body_layout_verified_from_26_3_jar() {
        // 包 ID 来自 data/777/packets.json；菜单 ID 来自客户端 jar 逆向；
        // 标题形式由真机 DecoderException（10 bytes extra）校准：无名 tag。
        assert_eq!(PLAY_OPEN_SCREEN_S2C_ID, 0x3c);
        assert_eq!(CRAFTING_MENU_TYPE_ID, 12, "MenuType.CRAFTING is 13th builtin menu (0-based 12)");
        let pkt = OpenScreen {
            window_id: 1, // CRAFT9_WINDOW_ID（mc-world）；协议层不依赖游戏 crate
            menu_type: CRAFTING_MENU_TYPE_ID,
            title: "Crafting".into(),
        };
        let mut body = Vec::new();
        pkt.encode_body(&mut body);
        // 1 (window) + 12 (menu) + unnamed NBT String tag:
        //   0x08 (TAG_String) + 0x00 0x08 (len) + "Crafting"（无空根名）
        assert_eq!(body, [0x01, 0x0c, 0x08, 0x00, 0x08, b'C', b'r', b'a', b'f', b't', b'i', b'n', b'g']);
        let (decoded, used) = OpenScreen::decode_body(&body).unwrap();
        assert_eq!(decoded, pkt);
        assert_eq!(used, body.len(), "no extra NBT may follow the title");
        let mut framed = Vec::new();
        encode_open_screen_packet(&pkt, &mut framed);
        assert_eq!(framed[0] as usize, body.len() + 1, "VarInt packet id 0x3c is 1 byte");
        assert_eq!(framed[1], PLAY_OPEN_SCREEN_S2C_ID as u8);
        assert_eq!(&framed[2..], body.as_slice());
    }

    /// P96：箱子菜单 ID 与关闭容器包 ID 锁定（双源见常量头注；包 ID 来自生成表）。
    #[test]
    fn p96_chest_menu_and_close_ids_match_dual_source() {
        // jar 注册序 generic_9x1..9x6(0–5) 与 Pumpkin generated WindowType 枚举序同得 2。
        assert_eq!(GENERIC_9X3_MENU_TYPE_ID, 2, "generic_9x3 is 3rd builtin menu (0-based 2)");
        assert_eq!(GENERIC_9X6_MENU_TYPE_ID, 5, "generic_9x6 is 6th builtin menu (0-based 5)");
        assert_eq!(PLAY_CLOSE_CONTAINER_C2S_ID, 19, "777 serverbound.play container_close");
        assert_eq!(PLAY_CLOSE_CONTAINER_S2C_ID, 17, "777 clientbound.play container_close");
        // C2S 包体仅 VarInt window_id（Pumpkin SCloseContainer 同形）。
        let mut b = Vec::new();
        write_varint(6, &mut b);
        let (win, used) = decode_close_container(&b).unwrap();
        assert_eq!(win, 6);
        assert_eq!(used, b.len());
        assert!(decode_close_container(&[]).is_err());
    }

    /// P31：经验球 Spawn/Data 与 SetExperience 的包体往返（保守复用已验证布局）。
    /// P43：新包 ID 与实体类型全部来自 data/777 生成表，不手写猜测。
    #[test]
    fn p43_player_packet_ids_and_type_from_registry() {
        assert_eq!(PLAY_UPDATE_ENTITY_POS_S2C_ID, 54);
        assert_eq!(PLAY_UPDATE_ENTITY_POS_ROT_S2C_ID, 55);
        assert_eq!(PLAY_UPDATE_ENTITY_ROT_S2C_ID, 57);
        assert_eq!(PLAYER_ENTITY_TYPE_ID, 159);
        assert_eq!(mc_registry::entity_id("minecraft:player"), Some(159));
        assert_eq!(mc_registry::packet_id_in("clientbound.play", "move_entity_pos_rot"), Some(55));
        assert_eq!(mc_registry::packet_id_in("clientbound.play", "move_entity_rot"), Some(57));
    }

    #[test]
    fn p43_player_spawn_rot_and_angle_roundtrip() {
        let p = SpawnPlayerEntity {
            entity_id: 1_000_000_000,
            uuid: 0x0102030405060708090a0b0c0d0e0f10,
            x: 369.5,
            y: 73.0,
            z: 381.5,
            vel: LpVec3::zero(),
            pitch: 0,
            yaw: 64,
            head_yaw: 64,
        };
        let mut body = Vec::new();
        p.encode_body(&mut body);
        let (got, used) = SpawnPlayerEntity::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, p);
        // 不能被 item/orb 解码器误收（type 校验不同）。
        assert!(SpawnItemEntity::decode_body(&body).is_err());
        assert!(SpawnExperienceOrb::decode_body(&body).is_err());
        let mut pkt = Vec::new();
        encode_spawn_player_packet(&p, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, _) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_SPAWN_ENTITY_S2C_ID);

        let pr = UpdateEntityPosRot {
            entity_id: p.entity_id,
            on_ground: true,
            dx: 4096,
            dy: -1,
            dz: 0,
            yaw: 64,
            pitch: 128,
        };
        let mut body = Vec::new();
        pr.encode_body(&mut body);
        let (got, used) = UpdateEntityPosRot::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, pr);
        let mut pkt = Vec::new();
        encode_update_entity_pos_rot_packet(&pr, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, _) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_UPDATE_ENTITY_POS_ROT_S2C_ID);

        let r = UpdateEntityRot {
            entity_id: p.entity_id,
            on_ground: false,
            yaw: 192,
            pitch: 32,
        };
        let mut body = Vec::new();
        r.encode_body(&mut body);
        let (got, used) = UpdateEntityRot::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, r);
        let mut pkt = Vec::new();
        encode_update_entity_rot_packet(&r, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, _) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_UPDATE_ENTITY_ROT_S2C_ID);

        assert_eq!(angle_byte(0.0), 0);
        assert_eq!(angle_byte(90.0), 64);
        assert_eq!(angle_byte(180.0), 128);
        assert_eq!(angle_byte(270.0), 192);
        assert_eq!(angle_byte(360.0), 0);
        assert_eq!(angle_byte(-90.0), 192);
    }

    #[test]
    fn p31_xp_packets_roundtrip() {
        let v = SpawnExperienceOrb {
            entity_id: 1001,
            uuid: 0x0102030405060708090a0b0c0d0e0f10,
            x: 369.5,
            y: 73.0,
            z: 381.5,
            vel: LpVec3::zero(),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = SpawnExperienceOrb::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // 物品 Spawn 不能误收经验球（type 校验不同），反之亦然。
        assert!(SpawnItemEntity::decode_body(&body).is_err());
        let mut pkt = Vec::new();
        encode_spawn_experience_orb_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, _) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_SPAWN_ENTITY_S2C_ID);

        let d = XpOrbEntityData { entity_id: 1001, amount: 3 };
        let mut body = Vec::new();
        d.encode_body(&mut body);
        let (got, used) = XpOrbEntityData::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, d);
        assert!(ItemEntityData::decode_body(&body).is_err());
        assert!(XpOrbEntityData::decode_body(&body[..body.len() - 1]).is_err());

        let e = SetExperience { progress: 0.5, level: 1, total: 11 };
        let mut body = Vec::new();
        e.encode_body(&mut body);
        let (got, used) = SetExperience::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, e);
        let mut pkt = Vec::new();
        encode_set_experience_packet(&e, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, _) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_SET_EXPERIENCE_S2C_ID);
    }

    #[test]
    fn set_held_slot_s2c_is_varint_roundtrip() {
        // S2C 0x6B 包体是单个 VarInt（与 C2S 0x36 Short 不同，jar 布局，勿改）。
        for slot in 0..=8u8 {
            let b = encode_set_held_slot_s2c(slot);
            assert_eq!(crate::read_varint(&b).unwrap().0, slot as i32);
        }
    }

    #[test]
    fn slot_empty_and_plain_roundtrip() {
        let e = Slot::empty();
        let mut b = Vec::new();
        e.encode_body(&mut b);
        assert_eq!(b, vec![0]);
        assert_eq!(Slot::decode_body(&b).unwrap().0, e);

        let s = Slot {
            components: Vec::new(),
            removed: Vec::new(),
            count: 3,
            item_id: 55,
            potion: None,
        };
        let mut b = Vec::new();
        s.encode_body(&mut b);
        let (got, used) = Slot::decode_body(&b).unwrap();
        assert_eq!(used, b.len());
        assert_eq!(got, s);
        // 旧包（add=0/remove=0）解码为无组分。
        let mut old = Vec::new();
        write_varint(1, &mut old);
        write_varint(55, &mut old);
        write_varint(0, &mut old);
        write_varint(0, &mut old);
        assert_eq!(
            Slot::decode_body(&old).unwrap().0,
            Slot {
                components: Vec::new(),
                removed: Vec::new(),
                count: 1,
                item_id: 55,
                potion: None
            }
        );
        // 未知组分仍拒绝（避免错位流）。
        let mut bad = Vec::new();
        write_varint(1, &mut bad);
        write_varint(55, &mut bad);
        write_varint(1, &mut bad);
        write_varint(0, &mut bad);
        assert!(Slot::decode_body(&bad).is_err());
        assert!(Slot::decode_body(&[]).is_err());
    }

    #[test]
    fn slot_potion_contents_truth_bytes() {
        // B返工真值（jar 26.3，见 HANDOFF §5.62）：组分 id 53，
        // 载荷 = 01 holder 00 00 00；holder 为 `minecraft:potion` 注册表 id
        //（water=0/mundane=1/thick=2/awkward=3/strength=34）。
        // 水瓶（item 1271）：count 01 | item 1271 | add 01 rem 00 | comp 53 | 01 00 00 00 00。
        let s = Slot {
            components: Vec::new(),
            removed: Vec::new(),
            count: 1,
            item_id: 1271,
            potion: Some(0),
        };
        let mut b = Vec::new();
        s.encode_body(&mut b);
        assert_eq!(b, vec![1, 247, 9, 1, 0, 53, 1, 0, 0, 0, 0]);
        let (got, used) = Slot::decode_body(&b).unwrap();
        assert_eq!(used, b.len());
        assert_eq!(got, s);
        // 粗制药水（holder 3）：载荷 01 03 00 00 00。
        let t = Slot {
            components: Vec::new(),
            removed: Vec::new(),
            count: 1,
            item_id: 1271,
            potion: Some(3),
        };
        let mut tb = Vec::new();
        t.encode_body(&mut tb);
        assert_eq!(tb, vec![1, 247, 9, 1, 0, 53, 1, 3, 0, 0, 0]);
        assert_eq!(Slot::decode_body(&tb).unwrap().0, t);
        // 力量（holder 34，喷溅瓶 item 1442）：载荷 01 22 00 00 00。
        let u = Slot {
            components: Vec::new(),
            removed: Vec::new(),
            count: 1,
            item_id: 1442,
            potion: Some(34),
        };
        let mut ub = Vec::new();
        u.encode_body(&mut ub);
        assert_eq!(ub, vec![1, 162, 11, 1, 0, 53, 1, 34, 0, 0, 0]);
        assert_eq!(Slot::decode_body(&ub).unwrap().0, u);
        // 玻璃瓶（item 1270）无组分：旧形状逐字节不变。
        let g = Slot {
            components: Vec::new(),
            removed: Vec::new(),
            count: 1,
            item_id: 1270,
            potion: None,
        };
        let mut gb = Vec::new();
        g.encode_body(&mut gb);
        assert_eq!(gb, vec![1, 246, 9, 0, 0]);
        // add=2 / remove!=0 / 非朴素载荷一律拒绝。
        let mut bad_add = Vec::new();
        write_varint(1, &mut bad_add);
        write_varint(1442, &mut bad_add);
        write_varint(2, &mut bad_add);
        write_varint(0, &mut bad_add);
        write_varint(POTION_CONTENTS_COMPONENT, &mut bad_add);
        write_varint(27, &mut bad_add);
        assert!(Slot::decode_body(&bad_add).is_err());
        let mut bad_rm = Vec::new();
        write_varint(1, &mut bad_rm);
        write_varint(1271, &mut bad_rm);
        write_varint(1, &mut bad_rm);
        write_varint(1, &mut bad_rm);
        write_varint(POTION_CONTENTS_COMPONENT, &mut bad_rm);
        write_varint(0, &mut bad_rm);
        assert!(Slot::decode_body(&bad_rm).is_err());
        // 自造旧常量 777 已死：按 777 解码必须失败（香草真值优先）。
        let mut fake = Vec::new();
        write_varint(1, &mut fake);
        write_varint(1271, &mut fake);
        write_varint(1, &mut fake);
        write_varint(0, &mut fake);
        write_varint(777, &mut fake);
        write_varint(0, &mut fake);
        assert!(Slot::decode_body(&fake).is_err());
    }

    #[test]
    fn lpvec3_zero_and_samples_roundtrip() {
        let mut b = Vec::new();
        LpVec3::zero().encode_body(&mut b);
        assert_eq!(b, vec![0]);
        assert_eq!(LpVec3::decode_body(&b).unwrap().0, LpVec3::zero());

        // wiki 样本：(1,0,-1) 编码断言。
        let mut b = Vec::new();
        LpVec3 { x: 1.0, y: 0.0, z: -1.0 }.encode_body(&mut b);
        assert_eq!(b, vec![0xF1, 0xFF, 0x00, 0x00, 0xFF, 0xFF]);
        let (got, used) = LpVec3::decode_body(&b).unwrap();
        assert_eq!(used, b.len());
        assert!((got.x - 1.0).abs() < 0.01 && got.y.abs() < 0.01 && (got.z + 1.0).abs() < 0.01);

        // 小速度往返误差在量化精度内。
        for v in [LpVec3 { x: 0.1, y: 0.25, z: -0.05 }, LpVec3 { x: 2.0, y: -1.0, z: 0.5 }] {
            let mut b = Vec::new();
            v.encode_body(&mut b);
            let (got, used) = LpVec3::decode_body(&b).unwrap();
            assert_eq!(used, b.len());
            assert!((got.x - v.x).abs() < 0.05, "x {v:?} -> {got:?}");
            assert!((got.y - v.y).abs() < 0.05, "y {v:?} -> {got:?}");
            assert!((got.z - v.z).abs() < 0.05, "z {v:?} -> {got:?}");
        }
        assert!(LpVec3::decode_body(&[]).is_err());
    }

    #[test]
    fn spawn_item_roundtrip_and_wire_id() {
        let v = SpawnItemEntity {
            entity_id: 1001,
            uuid: 0x0102030405060708090a0b0c0d0e0f10,
            x: 369.5,
            y: 73.0,
            z: 381.5,
            vel: LpVec3::zero(),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = SpawnItemEntity::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // type 非 72 拒绝；data 非 0 拒绝（entity_id=1001 占 2 字节 VarInt，type 在 [18]）。
        let mut bad = body.clone();
        bad[18] = 73;
        assert!(SpawnItemEntity::decode_body(&bad).is_err());

        let mut pkt = Vec::new();
        encode_spawn_item_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, _) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_SPAWN_ENTITY_S2C_ID);
    }

    #[test]
    fn entity_data_metadata_roundtrip() {
        let v = ItemEntityData {
            entity_id: 1001,
            slot: Slot {
                components: Vec::new(),
                removed: Vec::new(),
                count: 1,
                item_id: 55,
                potion: None,
            },
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = ItemEntityData::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // 缺 terminator 报错。
        assert!(ItemEntityData::decode_body(&body[..body.len() - 1]).is_err());

        let mut pkt = Vec::new();
        encode_set_entity_data_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, _) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_SET_ENTITY_DATA_S2C_ID);
    }

    #[test]
    fn remove_entities_roundtrip() {
        let v = RemoveEntities { ids: vec![1001, 1002, 300000] };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = RemoveEntities::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        assert!(RemoveEntities::decode_body(&[]).is_err());

        let mut pkt = Vec::new();
        encode_remove_entities_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, _) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_REMOVE_ENTITIES_S2C_ID);
    }

    #[test]
    fn teleport_entity_sync_roundtrip() {
        let v = TeleportEntitySync {
            entity_id: 1001,
            x: 1.5,
            y: 70.0,
            z: -3.25,
            yaw: 10.0,
            pitch: -5.0,
            on_ground: true,
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = TeleportEntitySync::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // stepped 路径拒绝（entity_id=1001 占 2 字节，path 在 [2]）。
        let mut bad = body.clone();
        bad[2] = 1;
        assert!(TeleportEntitySync::decode_body(&bad).is_err());

        let mut pkt = Vec::new();
        encode_teleport_entity_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, _) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_ENTITY_POSITION_SYNC_S2C_ID);
    }

    #[test]
    fn update_entity_pos_delta_and_roundtrip() {
        assert_eq!(UpdateEntityPos::delta(10.0, 10.0), 0);
        assert_eq!(UpdateEntityPos::delta(0.0, 1.0), 4096);
        assert_eq!(UpdateEntityPos::delta(0.0, 0.0002), 1);
        // 超大位移 clamp 到 i16。
        assert_eq!(UpdateEntityPos::delta(0.0, 100.0), i16::MAX);
        assert_eq!(UpdateEntityPos::delta(0.0, -100.0), i16::MIN);

        let v = UpdateEntityPos {
            entity_id: 7,
            on_ground: true,
            dx: 12,
            dy: -3,
            dz: 4096,
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = UpdateEntityPos::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        let v2 = UpdateEntityPos {
            entity_id: 7,
            on_ground: false,
            dx: 0,
            dy: 0,
            dz: 0,
        };
        let mut b2 = Vec::new();
        v2.encode_body(&mut b2);
        assert_eq!(UpdateEntityPos::decode_body(&b2).unwrap().0, v2);
        // stepped (properties>>1 != 0) 拒绝。
        let mut bad = b2.clone();
        bad[1] = 3;
        assert!(UpdateEntityPos::decode_body(&bad).is_err());
    }

    #[test]
    fn take_item_roundtrip() {
        let v = TakeItemEntity {
            collected_id: 1001,
            collector_id: 1,
            count: 3,
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = TakeItemEntity::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);

        let mut pkt = Vec::new();
        encode_take_item_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, _) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_PICKUP_ITEM_S2C_ID);
    }

    #[test]
    fn container_content_and_slot_roundtrip() {
        let mut slots = vec![Slot::empty(); PLAYER_INVENTORY_SLOT_COUNT];
        slots[36] = Slot {
            components: Vec::new(),
            removed: Vec::new(),
            count: 64,
            item_id: 1,
            potion: None,
        };
        slots[9] = Slot {
            components: Vec::new(),
            removed: Vec::new(),
            count: 3,
            item_id: 55,
            potion: None,
        };
        let v = SetContainerContent {
            window_id: 0,
            state_id: 5,
            slots: slots.clone(),
            carried: Slot::empty(),
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = SetContainerContent::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);

        let mut pkt = Vec::new();
        encode_set_container_content_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, _) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_SET_CONTAINER_CONTENT_S2C_ID);

        let s = SetContainerSlot {
            window_id: 0,
            state_id: 6,
            slot: 36,
            data: Slot {
                components: Vec::new(),
                removed: Vec::new(),
                count: 63,
                item_id: 1,
                potion: None,
            },
        };
        let mut b2 = Vec::new();
        s.encode_body(&mut b2);
        let (got2, used2) = SetContainerSlot::decode_body(&b2).unwrap();
        assert_eq!(used2, b2.len());
        assert_eq!(got2, s);

        let mut pkt2 = Vec::new();
        encode_set_container_slot_packet(&s, &mut pkt2);
        let (_, n) = read_varint(&pkt2).unwrap();
        let (id, _) = decode_packet_id(&pkt2[n..]).unwrap();
        assert_eq!(id, PLAY_SET_CONTAINER_SLOT_S2C_ID);
    }

    #[test]
    fn container_click_decode_and_skip() {
        use super::{CLICK_PICKUP, CLICK_SWAP};
        // container=0 varint, state=3 varint, slot=37 short, button=0, type=PICKUP,
        // changedSlots=1 [(slot=37 short, hashed present + item varint + count varint + 空 patchmap)],
        // carried=空(0x00)。changed/carried 只跳过，返回头字段。
        let mut b = Vec::new();
        write_varint(0, &mut b);
        write_varint(3, &mut b);
        b.extend_from_slice(&37i16.to_be_bytes());
        b.push(0);
        write_varint(CLICK_PICKUP as i32, &mut b);
        write_varint(1, &mut b);
        b.extend_from_slice(&37i16.to_be_bytes());
        write_bool(true, &mut b);
        write_varint(55, &mut b);
        write_varint(1, &mut b);
        write_varint(0, &mut b);
        write_varint(0, &mut b);
        write_bool(false, &mut b);
        let (got, used) = decode_container_click(&b).unwrap();
        assert_eq!(used, b.len());
        assert_eq!(
            got,
            ContainerClick {
                container_id: 0,
                state_id: 3,
                slot: 37,
                button: 0,
                click_type: CLICK_PICKUP
            }
        );
        // SWAP 头字段同样解析。
        let mut c = Vec::new();
        write_varint(0, &mut c);
        write_varint(4, &mut c);
        c.extend_from_slice(&9i16.to_be_bytes());
        c.push(2);
        write_varint(CLICK_SWAP as i32, &mut c);
        write_varint(0, &mut c);
        write_bool(false, &mut c);
        let (got2, used2) = decode_container_click(&c).unwrap();
        assert_eq!(used2, c.len());
        assert_eq!(got2.button, 2);
        assert_eq!(got2.click_type, CLICK_SWAP);
        // 非法：clickType 越界 / 截断 / changedSlots 过大。
        let mut bad = c.clone();
        bad[5] = 7;
        assert!(decode_container_click(&bad).is_err());
        assert!(decode_container_click(&b[..b.len() - 1]).is_err());
        let mut many = Vec::new();
        write_varint(0, &mut many);
        write_varint(0, &mut many);
        many.extend_from_slice(&0i16.to_be_bytes());
        many.push(0);
        write_varint(0, &mut many);
        write_varint(99, &mut many);
        assert!(decode_container_click(&many).is_err());
    }

    #[test]
    fn container_click_throw_mode_decodes() {
        // P19：背包打开时按 Q 走 THROW（`ContainerInput` id=4，button 0=1 个/1=整栈）。
        assert_eq!(CLICK_THROW, 4);
        let mut b = Vec::new();
        write_varint(0, &mut b);
        write_varint(9, &mut b);
        b.extend_from_slice(&37i16.to_be_bytes());
        b.push(1);
        write_varint(CLICK_THROW as i32, &mut b);
        write_varint(0, &mut b);
        write_bool(false, &mut b);
        let (got, used) = decode_container_click(&b).unwrap();
        assert_eq!(used, b.len());
        assert_eq!(
            got,
            ContainerClick {
                container_id: 0,
                state_id: 9,
                slot: 37,
                button: 1,
                click_type: CLICK_THROW
            }
        );
    }

    #[test]
    fn set_held_item_c2s_is_short_not_varint() {
        // 0..=8 合法（Short BE），且整个包体恰 2 字节。
        for slot in 0..=8i16 {
            let mut b = vec![(slot >> 8) as u8, slot as u8];
            assert_eq!(decode_set_held_item_c2s(&b).unwrap().0, slot as u8);
            b.push(0);
            assert!(decode_set_held_item_c2s(&b).is_err(), "trailing byte must fail");
        }
        assert!(decode_set_held_item_c2s(&[0, 9]).is_err());
        assert!(decode_set_held_item_c2s(&[0]).is_err());
        assert!(decode_set_held_item_c2s(&[]).is_err());
    }
}
