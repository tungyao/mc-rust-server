//! play_combat: P109 战斗反馈包（HurtAnimation 0x2B / DamageEvent 0x19），只兼容 26.3/777。
//!
//! 双源依据（硬要求，无双源不碰；包 ID 另由生成表编译期派生断言）：
//! - `packet_id()` 生成表 `data/777/packets.json`（Pumpkin 26.3 Extractor 抓取，见
//!   `data/777/SOURCE.md`）：clientbound.play `hurt_animation`=43=`0x2B`、
//!   `damage_event`=25=`0x19`、`animate`=2=`0x02`（本任务不实现挥臂，见下）。
//! - wiki 26.3 §Hurt Animation：`Entity ID VarInt + Yaw Float`（方向为伤害来源相对
//!   受击者的 yaw，Float = 4 字节大端）。
//! - Pumpkin `crates/pumpkin-protocol/src/java/client/play/hurt_animation.rs`：
//!   `CHurtAnimation { entity_id: VarInt, yaw: f32 }`，写 `write_var_int` + `write_f32_be`。
//! - wiki 26.3 §Damage Event：`Entity ID VarInt + Source Type ID VarInt +
//!   Source Cause ID VarInt + Source Direct ID VarInt + Source Position
//!   Prefixed Optional (Boolean + X/Y/Z Double)`，**没有死亡 bool 字段**。
//! - Pumpkin `crates/pumpkin-protocol/src/java/client/play/damage_event.rs`：
//!   `CDamageEvent { entity_id, source_type_id, source_cause_id, source_direct_id,
//!   source_position: Option<Vector3<f64>> }`，cause/direct 的实体 id 写 `id+1`
//!   （0 = 无），可选位置前置 Boolean；无死亡标志。两源字段序/类型完全一致。
//! - `animate 0x02` 在 26.3 **不是**挥臂包：Pumpkin 26.3 把挥臂拆为独立的
//!   `swing_animation`（`CSwingArm`），`CEntityAnimation` 只剩 0=离开床等动作。
//!   故本任务只做受伤反馈两包，不实现 animate（任务允许「可不做」）。
//!
//! 未知位口径：`decode_body` 对非法 Optional Boolean（非 0/1）、截断、尾部多余字节
//! 一律返回 `ProtocolError`（整包拒绝），不猜布局、不半包接受；发包侧只走
//! `encode_body`/`write_packet_any`，解析失败不会触发断线（无 C2S 变体）。
//!
//! Damage Type ID 不是猜数字：`data/777/vanilla_config/registry_19.bin` 是抓取的
//! 原版 `minecraft:damage_type` registry_data 包体（见 `data/manifest.json`），
//! 条目 28 = `minecraft:mob_attack`、34 = `minecraft:player_attack`（客户端 Join
//! 时收到同一份注册表，故 id 自洽）。P125 同法按该文件条目序解析：首条目即
//! `minecraft:arrow`（序号 0；同序数到 mob_attack 恰 28、player_attack 恰 34，
//! 与上方既有针一一对照，故 arrow=0 不是猜数字）。

use crate::packets::codec::{
    read_bool, read_f32_be, read_f64_be, write_bool, write_f32_be, write_f64_be,
};
use crate::{read_varint, write_varint, ProtocolError};

/// S2C Hurt Animation（clientbound.play `hurt_animation`，生成表真值 43 = 0x2B）。
pub const PLAY_HURT_ANIMATION_S2C_ID: i32 = super::packet_id("clientbound.play", "hurt_animation");
/// S2C Damage Event（clientbound.play `damage_event`，生成表真值 25 = 0x19）。
pub const PLAY_DAMAGE_EVENT_S2C_ID: i32 = super::packet_id("clientbound.play", "damage_event");

/// `minecraft:damage_type` registry id（见文件头，来自抓取的 registry_19.bin）。
pub const DAMAGE_TYPE_ARROW: i32 = 0;
/// `minecraft:damage_type` registry id（见文件头，来自抓取的 registry_19.bin）。
pub const DAMAGE_TYPE_MOB_ATTACK: i32 = 28;
/// 玩家近战伤害类型（同上，条目 34）。
pub const DAMAGE_TYPE_PLAYER_ATTACK: i32 = 34;

/// 无责任实体时 cause/direct 写 0（wiki/Pumpkin 同口径）。
pub const DAMAGE_SOURCE_NONE: i32 = 0;

/// `Hurt Animation` 包体：受伤实体 + 伤害来源方向 yaw。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HurtAnimation {
    pub entity_id: i32,
    pub yaw: f32,
}

impl HurtAnimation {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        write_f32_be(self.yaw, out);
    }

    /// 严格解析：仅接受恰好一个 VarInt + 一个 f32，尾部多余字节整包拒绝。
    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (entity_id, off) = read_varint(buf)?;
        let (yaw, n) = read_f32_be(&buf[off..])?;
        let used = off + n;
        if used != buf.len() {
            return Err(ProtocolError::UnexpectedEof);
        }
        Ok((Self { entity_id, yaw }, used))
    }
}

/// `Damage Event` 包体：受伤实体 + 伤害类型 + 责任/直接来源（实体 id + 1，0=无）
/// + 可选来源坐标（Boolean 前缀 + 3×Double BE）。无死亡标志位。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DamageEvent {
    pub entity_id: i32,
    pub source_type_id: i32,
    pub source_cause_id: i32,
    pub source_direct_id: i32,
    pub source_position: Option<(f64, f64, f64)>,
}

impl DamageEvent {
    /// 有责任实体时把它的真实 id 转成线上的 `id+1`（wiki §Damage Event）。
    pub fn from_entity(
        entity_id: i32,
        source_type_id: i32,
        cause_entity_id: Option<i32>,
        direct_entity_id: Option<i32>,
        source_position: Option<(f64, f64, f64)>,
    ) -> Self {
        Self {
            entity_id,
            source_type_id,
            source_cause_id: cause_entity_id
                .map(|id| id + 1)
                .unwrap_or(DAMAGE_SOURCE_NONE),
            source_direct_id: direct_entity_id
                .map(|id| id + 1)
                .unwrap_or(DAMAGE_SOURCE_NONE),
            source_position,
        }
    }

    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        write_varint(self.source_type_id, out);
        write_varint(self.source_cause_id, out);
        write_varint(self.source_direct_id, out);
        write_bool(self.source_position.is_some(), out);
        if let Some((x, y, z)) = self.source_position {
            write_f64_be(x, out);
            write_f64_be(y, out);
            write_f64_be(z, out);
        }
    }

    /// 严格解析：未知 Optional Boolean（非 0/1）、截断、尾部多余字节一律整包拒绝。
    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0usize;
        let (entity_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (source_type_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (source_cause_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (source_direct_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (present, n) = read_bool(&buf[off..])?;
        off += n;
        let source_position = if present {
            let (x, n) = read_f64_be(&buf[off..])?;
            off += n;
            let (y, n) = read_f64_be(&buf[off..])?;
            off += n;
            let (z, n) = read_f64_be(&buf[off..])?;
            off += n;
            Some((x, y, z))
        } else {
            None
        };
        if off != buf.len() {
            return Err(ProtocolError::UnexpectedEof);
        }
        Ok((
            Self {
                entity_id,
                source_type_id,
                source_cause_id,
                source_direct_id,
                source_position,
            },
            off,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_ids_match_generated_table_and_wiki_777() {
        assert_eq!(PLAY_HURT_ANIMATION_S2C_ID, 0x2B, "wiki hurt_animation");
        assert_eq!(PLAY_DAMAGE_EVENT_S2C_ID, 0x19, "wiki damage_event");
        assert_eq!(
            mc_registry::packet_id_in("clientbound.play", "hurt_animation"),
            Some(PLAY_HURT_ANIMATION_S2C_ID)
        );
        assert_eq!(
            mc_registry::packet_id_in("clientbound.play", "damage_event"),
            Some(PLAY_DAMAGE_EVENT_S2C_ID)
        );
        assert_eq!(DAMAGE_TYPE_ARROW, 0, "registry_19.bin first entry minecraft:arrow");
        assert_eq!(DAMAGE_TYPE_MOB_ATTACK, 28);
        assert_eq!(DAMAGE_TYPE_PLAYER_ATTACK, 34);
    }

    #[test]
    fn hurt_animation_roundtrip_is_varint_plus_f32_be() {
        let p = HurtAnimation {
            entity_id: 1000,
            yaw: -90.0,
        };
        let mut b = Vec::new();
        p.encode_body(&mut b);
        assert_eq!(b.len(), 2 + 4, "VarInt(1000)=2 + f32=4");
        assert_eq!(&b[..2], &[0xE8, 0x07]);
        assert_eq!(&b[2..], &(-90.0f32).to_be_bytes());
        let (back, used) = HurtAnimation::decode_body(&b).unwrap();
        assert_eq!(used, b.len());
        assert_eq!(back, p);
    }

    #[test]
    fn damage_event_roundtrip_covers_optional_source_position() {
        for p in [
            DamageEvent::from_entity(1, DAMAGE_TYPE_MOB_ATTACK, Some(1000), Some(1000), None),
            DamageEvent::from_entity(
                1000,
                DAMAGE_TYPE_PLAYER_ATTACK,
                Some(1),
                Some(1),
                Some((1.5, 66.0, -2.5)),
            ),
            DamageEvent::from_entity(1, 10, None, None, Some((0.0, 0.0, 0.0))),
        ] {
            let mut b = Vec::new();
            p.encode_body(&mut b);
            let (back, used) = DamageEvent::decode_body(&b).unwrap();
            assert_eq!(used, b.len());
            assert_eq!(back, p);
        }
        // 责任/直接来源写 id+1（1000 → 1001），0 表示无。
        let p = DamageEvent::from_entity(1, 28, Some(1000), None, None);
        let mut b = Vec::new();
        p.encode_body(&mut b);
        assert_eq!(b, vec![1, 28, 0xE9, 0x07, 0, 0]);
    }

    #[test]
    fn unknown_bits_reject_whole_packet_without_partial_accept() {
        // HurtAnimation：截断 / 尾部多余字节整包拒绝。
        let mut b = Vec::new();
        HurtAnimation {
            entity_id: 7,
            yaw: 1.0,
        }
        .encode_body(&mut b);
        assert!(HurtAnimation::decode_body(&b[..3]).is_err());
        let mut extra = b.clone();
        extra.push(0);
        assert!(HurtAnimation::decode_body(&extra).is_err());
        assert!(HurtAnimation::decode_body(&[]).is_err());

        // DamageEvent：非法 Optional Boolean（2）、截断、尾部多余字节都拒绝。
        let mut d = Vec::new();
        DamageEvent::from_entity(1, 28, Some(1000), Some(1000), None).encode_body(&mut d);
        let mut bad_flag = d.clone();
        *bad_flag.last_mut().unwrap() = 2;
        assert!(DamageEvent::decode_body(&bad_flag).is_err());
        assert!(DamageEvent::decode_body(&d[..d.len() - 1]).is_err());
        let mut extra = d.clone();
        extra.push(0x7F);
        assert!(DamageEvent::decode_body(&extra).is_err());
        // 声明有位置但只给 2 个 Double：截断拒绝（不猜第三个）。
        let mut cut = Vec::new();
        DamageEvent::from_entity(1, 28, None, None, Some((1.0, 2.0, 3.0))).encode_body(&mut cut);
        assert!(DamageEvent::decode_body(&cut[..cut.len() - 1]).is_err());
    }
}
