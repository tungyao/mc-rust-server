//! play_mob: P102 生物实体同步包 + C2S 攻击/交互，只兼容 26.3/777。
//!
//! 双源依据（本任务硬要求，无双源不碰）：
//! - 包 ID 全部由 `data/777` 生成表编译期派生（attack=1、interact=26、
//!   add_entity=1、set_entity_data=0x65、remove_entities=0x4E、
//!   entity_position_sync=0x23 均与 wiki 777 表一致，见 `docs/packet-map-777.md`
//!   §7 与生成表断言测试）。
//! - C2S `attack`（wiki §Attack：仅 Entity ID VarInt；Pumpkin
//!   `SAttack { entity_id: VarInt }` 同形）。
//! - C2S `interact`（wiki §Interact 777 字段表：Entity ID VarInt + Hand
//!   VarInt Enum + Target offset LpVec3 + Sneak Boolean；Pumpkin 26.1+
//!   `SInteract` 分支同序同类型、无额外 type 枚举字段）。
//!   注：wiki 表格 Hand 行备注仍写旧 “Only if Type…” 字样，但字段表本身
//!   已无 Type 行，与 Pumpkin 26.1+ 实现一致，按字段表实现。
//! - S2C `add_entity` 复用已验证的物品/玩家同款包体（type 由实体决定，
//!   猪/牛/羊/鸡 type id 查 registry ENTITIES 生成表，见 `entity_id`）。
//! - S2C `set_entity_data` 生物字段（wiki Entity metadata 26.3 + Pumpkin
//!   tracked_data 双源）：index 0 Byte(0) flags、index 2 Optional Text
//!   Component(6) custom name、index 3 Boolean(8) name visible、
//!   index 5 Boolean(8) no-gravity（注意是独立布尔字段，非 flags 位）、
//!   index 9 Float(3) health（LivingEntity）、index 16 Boolean(8) baby
//!   （AgeableMob，本阶段四种动物均属 Animal→AgeableMob 链）。
//!   类型特定变体/声音字段（猪 18/19/20 等）取默认值不发。
//!
//! 本阶段不发 HurtAnimation/DamageEvent（归 p109），攻击只走本文件解析。

use crate::packets::codec::{
    encode_packet, read_bool, read_f32_be, read_f64_be, write_bool, write_f32_be, write_f64_be,
};
use crate::{read_varint, write_varint, ProtocolError};

/// C2S Attack（serverbound.play `attack`，生成表真值 1）。
pub const PLAY_ATTACK_C2S_ID: i32 = super::packet_id("serverbound.play", "attack");
/// C2S Interact（serverbound.play `interact`，生成表真值 26）。
pub const PLAY_INTERACT_C2S_ID: i32 = super::packet_id("serverbound.play", "interact");

// ---------------------------------------------------------------------------
// Spawn Entity（add_entity 0x01）：与物品/经验球/玩家同款包体，仅 type 不同。
// ---------------------------------------------------------------------------

/// 通用生物生成（type 为 registry ENTITIES id，如猪 101）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpawnMobEntity {
    pub entity_id: i32,
    pub uuid: u128,
    pub entity_type_id: i32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub vel: super::play_entity::LpVec3,
    pub pitch: u8,
    pub yaw: u8,
    pub head_yaw: u8,
}

impl SpawnMobEntity {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        out.extend_from_slice(&self.uuid.to_be_bytes());
        write_varint(self.entity_type_id, out);
        write_f64_be(self.x, out);
        write_f64_be(self.y, out);
        write_f64_be(self.z, out);
        self.vel.encode_body(out);
        out.push(self.pitch);
        out.push(self.yaw);
        out.push(self.head_yaw);
        write_varint(0, out); // Object data：四种被动生物均为 0
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (entity_id, n) = read_varint(&buf[off..])?;
        off += n;
        if buf.len() < off + 16 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let uuid = u128::from_be_bytes(buf[off..off + 16].try_into().unwrap());
        off += 16;
        let (entity_type_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (x, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (y, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (z, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (vel, n) = super::play_entity::LpVec3::decode_body(&buf[off..])?;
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
                entity_type_id,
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

pub fn encode_spawn_mob_packet(v: &SpawnMobEntity, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(super::play_entity::PLAY_SPAWN_ENTITY_S2C_ID, &body, out);
}

// ---------------------------------------------------------------------------
// Set Entity Data（0x65）：生物元数据（见文件头双源字段表）。
// ---------------------------------------------------------------------------

/// 元数据 type id（wiki Entity metadata 类型表 26.3 真值）。
pub const META_TYPE_BYTE: i32 = 0;
pub const META_TYPE_FLOAT: i32 = 3;
pub const META_TYPE_OPTIONAL_COMPONENT: i32 = 6;
pub const META_TYPE_BOOLEAN: i32 = 8;

fn encode_component(text: &str, out: &mut Vec<u8>) {
    // 纯文本 Text Component：无名 StringTag（与 SystemChat/OpenScreen 同写器）。
    out.push(crate::packets::nbt::TAG_STRING);
    crate::packets::nbt::NbtTag::String(text.to_string()).write_payload(out);
}

fn decode_component(buf: &[u8]) -> Result<(String, usize), ProtocolError> {
    if buf.first() != Some(&crate::packets::nbt::TAG_STRING) {
        return Err(ProtocolError::UnexpectedEof);
    }
    match crate::packets::nbt::read_nbt_payload(crate::packets::nbt::TAG_STRING, &buf[1..]) {
        Ok((crate::packets::nbt::NbtTag::String(text), n)) => Ok((text, 1 + n)),
        _ => Err(ProtocolError::UnexpectedEof),
    }
}

/// 生物元数据：flags(0) / custom name(2,3) / no-gravity(5) / health(9) / baby(16)。
#[derive(Debug, Clone, PartialEq)]
pub struct MobEntityData {
    pub entity_id: i32,
    /// Entity index 0 flags 位掩码（bit0 on-fire 等；本阶段恒 0 或调用方给定位）。
    pub flags: u8,
    pub custom_name: Option<String>,
    pub no_gravity: bool,
    pub health: f32,
    pub baby: bool,
}

impl MobEntityData {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        // index 0：Byte flags
        out.push(0);
        write_varint(META_TYPE_BYTE, out);
        out.push(self.flags);
        // index 2：Optional Text Component（bool 在位 + 组件），index 3：可见性
        out.push(2);
        write_varint(META_TYPE_OPTIONAL_COMPONENT, out);
        match &self.custom_name {
            Some(name) => {
                write_bool(true, out);
                encode_component(name, out);
            }
            None => write_bool(false, out),
        }
        out.push(3);
        write_varint(META_TYPE_BOOLEAN, out);
        write_bool(self.custom_name.is_some(), out);
        // index 5：Boolean no-gravity（独立字段，不是 flags 位）
        out.push(5);
        write_varint(META_TYPE_BOOLEAN, out);
        write_bool(self.no_gravity, out);
        // index 9：Float health（LivingEntity）
        out.push(9);
        write_varint(META_TYPE_FLOAT, out);
        write_f32_be(self.health, out);
        // index 16：Boolean baby（AgeableMob）
        out.push(16);
        write_varint(META_TYPE_BOOLEAN, out);
        write_bool(self.baby, out);
        out.push(0xFF);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (entity_id, n) = read_varint(&buf[off..])?;
        off += n;
        let mut flags = 0u8;
        let mut custom_name = None;
        let mut name_visible = false;
        let mut no_gravity = false;
        let mut health = 0.0f32;
        let mut baby = false;
        loop {
            if buf.len() <= off {
                return Err(ProtocolError::UnexpectedEof);
            }
            let index = buf[off];
            off += 1;
            if index == 0xFF {
                break;
            }
            let (typ, n) = read_varint(&buf[off..])?;
            off += n;
            match index {
                0 if typ == META_TYPE_BYTE => {
                    if buf.len() <= off {
                        return Err(ProtocolError::UnexpectedEof);
                    }
                    flags = buf[off];
                    off += 1;
                }
                2 if typ == META_TYPE_OPTIONAL_COMPONENT => {
                    let (present, n) = read_bool(&buf[off..])?;
                    off += n;
                    if present {
                        let (text, n) = decode_component(&buf[off..])?;
                        off += n;
                        custom_name = Some(text);
                    }
                }
                3 if typ == META_TYPE_BOOLEAN => {
                    let (v, n) = read_bool(&buf[off..])?;
                    off += n;
                    name_visible = v;
                }
                5 if typ == META_TYPE_BOOLEAN => {
                    let (v, n) = read_bool(&buf[off..])?;
                    off += n;
                    no_gravity = v;
                }
                9 if typ == META_TYPE_FLOAT => {
                    let (v, n) = read_f32_be(&buf[off..])?;
                    off += n;
                    health = v;
                }
                16 if typ == META_TYPE_BOOLEAN => {
                    let (v, n) = read_bool(&buf[off..])?;
                    off += n;
                    baby = v;
                }
                _ => return Err(ProtocolError::UnexpectedEof),
            }
        }
        let _ = name_visible;
        Ok((
            Self {
                entity_id,
                flags,
                custom_name,
                no_gravity,
                health,
                baby,
            },
            off,
        ))
    }
}

pub fn encode_mob_data_packet(v: &MobEntityData, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(super::play_entity::PLAY_SET_ENTITY_DATA_S2C_ID, &body, out);
}

// ---------------------------------------------------------------------------
// C2S Attack（0x01）：仅 Entity ID VarInt（双源见文件头）。
// ---------------------------------------------------------------------------

/// 解析 C2S Attack 包体，返回被攻击实体 id 与消费字节数。
pub fn decode_attack_c2s(buf: &[u8]) -> Result<(i32, usize), ProtocolError> {
    read_varint(buf)
}

pub fn encode_attack_c2s(entity_id: i32, out: &mut Vec<u8>) {
    write_varint(entity_id, out);
}

// ---------------------------------------------------------------------------
// C2S Interact（0x1A）：Entity VarInt + Hand VarInt + Target LpVec3 + Sneak Bool。
// ---------------------------------------------------------------------------

/// 解析结果（右键交互；本阶段只安全解析、不产生玩法效果，p108 扩展）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MobInteract {
    pub entity_id: i32,
    pub hand: i32,
    pub target: super::play_entity::LpVec3,
    pub sneaking: bool,
}

pub fn decode_interact_c2s(buf: &[u8]) -> Result<(MobInteract, usize), ProtocolError> {
    let mut off = 0;
    let (entity_id, n) = read_varint(&buf[off..])?;
    off += n;
    let (hand, n) = read_varint(&buf[off..])?;
    off += n;
    if !(0..=1).contains(&hand) {
        return Err(ProtocolError::UnexpectedEof);
    }
    let (target, n) = super::play_entity::LpVec3::decode_body(&buf[off..])?;
    off += n;
    let (sneaking, n) = read_bool(&buf[off..])?;
    off += n;
    Ok((
        MobInteract {
            entity_id,
            hand,
            target,
            sneaking,
        },
        off,
    ))
}

pub fn encode_interact_c2s(v: &MobInteract, out: &mut Vec<u8>) {
    write_varint(v.entity_id, out);
    write_varint(v.hand, out);
    v.target.encode_body(out);
    write_bool(v.sneaking, out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::play_entity::LpVec3;

    #[test]
    fn packet_ids_match_generated_table_and_wiki_777() {
        assert_eq!(PLAY_ATTACK_C2S_ID, 1);
        assert_eq!(PLAY_INTERACT_C2S_ID, 26);
        assert_eq!(
            mc_registry::packet_id_in("serverbound.play", "attack"),
            Some(1)
        );
        assert_eq!(
            mc_registry::packet_id_in("serverbound.play", "interact"),
            Some(26)
        );
        assert_eq!(super::super::play_entity::PLAY_SPAWN_ENTITY_S2C_ID, 0x01);
        assert_eq!(super::super::play_entity::PLAY_SET_ENTITY_DATA_S2C_ID, 0x65);
    }

    #[test]
    fn spawn_mob_roundtrip_preserves_type_id() {
        let pig = mc_registry::entity_id("minecraft:pig").unwrap() as i32;
        let v = SpawnMobEntity {
            entity_id: 1000,
            uuid: 0x1234_5678_9abc_def0,
            entity_type_id: pig,
            x: 1.5,
            y: 65.0,
            z: -2.5,
            vel: LpVec3::zero(),
            pitch: 0,
            yaw: 128,
            head_yaw: 128,
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (back, used) = SpawnMobEntity::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(back, v);
        assert_eq!(back.entity_type_id, 101, "pig type id from generated table");
    }

    #[test]
    fn mob_data_roundtrip_covers_baby_health_name_and_no_gravity() {
        for data in [
            MobEntityData {
                entity_id: 1000,
                flags: 0,
                custom_name: None,
                no_gravity: false,
                health: 10.0,
                baby: false,
            },
            MobEntityData {
                entity_id: 1001,
                flags: 0,
                custom_name: Some("Babe".into()),
                no_gravity: true,
                health: 4.0,
                baby: true,
            },
            MobEntityData {
                entity_id: 1002,
                flags: 1,
                custom_name: Some("小猪".into()),
                no_gravity: false,
                health: 8.5,
                baby: false,
            },
        ] {
            let mut body = Vec::new();
            data.encode_body(&mut body);
            assert_eq!(*body.last().unwrap(), 0xFF);
            let (back, used) = MobEntityData::decode_body(&body).unwrap();
            assert_eq!(used, body.len());
            assert_eq!(back, data);
        }
        // 索引布局抽查：第一个条目必须是 index 0 / type Byte(0)。
        let mut body = Vec::new();
        MobEntityData {
            entity_id: 7,
            flags: 0,
            custom_name: None,
            no_gravity: false,
            health: 10.0,
            baby: false,
        }
        .encode_body(&mut body);
        assert_eq!(
            &body[..5],
            &[7, 0, 0, 0, 2],
            "entity varint + index0 + type0 + flags0 + next index2"
        );
    }

    #[test]
    fn attack_and_interact_layouts_roundtrip() {
        // Attack：仅 VarInt（1000 = 0xE8 0x07，LEB128 有符号 VarInt 的正数编码）。
        let mut body = Vec::new();
        encode_attack_c2s(1000, &mut body);
        assert_eq!(body, vec![0xE8, 0x07]);
        assert_eq!(decode_attack_c2s(&body).unwrap(), (1000, 2));
        assert!(decode_attack_c2s(&[]).is_err());

        // Interact：entity + hand + LpVec3(0) + sneak=false。
        let v = MobInteract {
            entity_id: 1000,
            hand: 0,
            target: LpVec3::zero(),
            sneaking: false,
        };
        let mut body = Vec::new();
        encode_interact_c2s(&v, &mut body);
        assert_eq!(body, vec![0xE8, 0x07, 0x00, 0x00, 0x00]);
        assert_eq!(decode_interact_c2s(&body).unwrap().0, v);
        // 非法 hand 拒绝（不猜其它布局）。
        let mut bad = Vec::new();
        crate::write_varint(1000, &mut bad);
        crate::write_varint(9, &mut bad);
        bad.push(0);
        bad.push(0);
        assert!(decode_interact_c2s(&bad).is_err());
    }
}
