//! play_mob_effect: P94 UpdateMobEffect + RemoveMobEffect S2C（只兼容 26.3/777）。
//!
//! 口径（三方确认，不猜字节）：
//! - 包号：本仓库 `data/777/packets.json`（`clientbound.play/update_mob_effect`=135 /
//!   `remove_mob_effect`=79）+ minecraft.wiki 26.3/777 Play 表（`Entity Effect`=135 /
//!   `Remove Entity Effect`=79）+ Pumpkin 生成表 `packet.rs` 同值三方确认；ID 由
//!   `mc-registry` 生成表经 [`super::packet_id`] 编译期派生（禁止手写数字）。
//! - 布局：Pumpkin（master，V_26_3=777）`update_mob_effect.rs::CUpdateMobEffect`
//!   （entity VarInt / effect VarInt / amplifier VarInt（>=1.20.5 口径）/
//!   duration VarInt / flags i8；1.19..1.20.5 才多写一个 bool，26.3 不写）与
//!   `remove_mob_effect.rs::CRemoveMobEffect`（entity VarInt / effect VarInt）
//!   + wiki 26.3 对应章节（Entity Effect：Entity ID VarInt / Effect ID VarInt /
//!   Amplifier VarInt（客户端按 amplifier+1 显示等级）/ Duration VarInt ticks
//!   （-1 为无限）/ Flags Byte：0x01 ambient、0x02 show particles、0x04 show icon、
//!   0x08 blend）双源逐字段一致。
//! - Effect ID 为 `minecraft:mob_effect` 注册表顺序号（0..=39，见
//!   `mc_world::potion_effects`）；本文件只验形状范围（非负 / amplifier 0..=255 /
//!   duration >= -1 / flags 仅低 4 位），不查注册表（同 `play_effects` 粒子口径）。
//!
//! 残留：vanilla 客户端在 duration 归零后也会自行摘除图标；本服由唯一 ticker 在
//! 到期时补发 RemoveMobEffect 与服务端状态对齐（见 mc-network `potion_effects`）。

use crate::{read_varint, write_varint, ProtocolError};

use super::codec::encode_packet as encode_frame;

/// S2C UpdateMobEffect：`update_mob_effect`（777 clientbound play = 135 = 0x87）。
pub const PLAY_UPDATE_MOB_EFFECT_S2C_ID: i32 =
    super::packet_id("clientbound.play", "update_mob_effect");
/// S2C RemoveMobEffect：`remove_mob_effect`（777 clientbound play = 79 = 0x4F）。
pub const PLAY_REMOVE_MOB_EFFECT_S2C_ID: i32 =
    super::packet_id("clientbound.play", "remove_mob_effect");

/// flags 位（wiki Entity Effect）：信标环境效果（蓝色边框图标）。
pub const MOB_EFFECT_FLAG_AMBIENT: i8 = 0x01;
/// flags 位：显示效果粒子。
pub const MOB_EFFECT_FLAG_SHOW_PARTICLES: i8 = 0x02;
/// flags 位：HUD 显示图标。
pub const MOB_EFFECT_FLAG_SHOW_ICON: i8 = 0x04;
/// flags 位：硬编码淡入混合（darkness/nausea 等专用，药水恒不置位）。
pub const MOB_EFFECT_FLAG_BLEND: i8 = 0x08;
/// flags 合法掩码（低 4 位；高位出现整包拒绝——形状未知不猜）。
const MOB_EFFECT_FLAGS_KNOWN_MASK: i8 = 0x0F;
/// 无限时长（wiki：Duration=-1 为无限）。
pub const MOB_EFFECT_DURATION_INFINITE: i32 = -1;

/// S2C Entity Effect（0x87）：给某实体挂上/刷新一条状态效果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdateMobEffect {
    pub entity_id: i32,
    pub effect_id: i32,
    /// 0=I 级、1=II 级…（客户端显示 amplifier+1）；合法 0..=255。
    pub amplifier: i32,
    /// 剩余时长 ticks；-1 为无限，其余须 >=0。
    pub duration: i32,
    /// 位图 Byte：ambient/show_particles/show_icon/blend（见文件头）。
    pub flags: i8,
}

impl UpdateMobEffect {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        write_varint(self.effect_id, out);
        write_varint(self.amplifier, out);
        write_varint(self.duration, out);
        out.push(self.flags as u8);
    }

    /// 解码拒绝（Task 铁律：拒解未知位整包拒绝）：entity/effect 负数、amplifier
    /// 越出 0..=255、duration < -1、flags 高位（非 0x0F 掩码内）出现、截断。
    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (entity_id, mut off) = read_varint(buf)?;
        let (effect_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (amplifier, n) = read_varint(&buf[off..])?;
        off += n;
        let (duration, n) = read_varint(&buf[off..])?;
        off += n;
        let flags = *buf.get(off).ok_or(ProtocolError::UnexpectedEof)? as i8;
        off += 1;
        if entity_id < 0 || effect_id < 0 || !(0..=255).contains(&amplifier) || duration < -1 {
            return Err(ProtocolError::UnexpectedEof);
        }
        if flags & !MOB_EFFECT_FLAGS_KNOWN_MASK != 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        Ok((Self { entity_id, effect_id, amplifier, duration, flags }, off))
    }
}

/// UpdateMobEffect 打成完整线包（供服务端/测试模拟服务端）。
pub fn encode_update_mob_effect_packet(v: &UpdateMobEffect, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_frame(PLAY_UPDATE_MOB_EFFECT_S2C_ID, &body, out);
}

/// S2C Remove Entity Effect（0x4F）：摘除某实体的指定效果（不存在时客户端无操作）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoveMobEffect {
    pub entity_id: i32,
    pub effect_id: i32,
}

impl RemoveMobEffect {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        write_varint(self.effect_id, out);
    }

    /// 解码拒绝：entity/effect 负数、截断（VarInt 自身形状由 read_varint 保证）。
    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (entity_id, mut off) = read_varint(buf)?;
        let (effect_id, n) = read_varint(&buf[off..])?;
        off += n;
        if entity_id < 0 || effect_id < 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        Ok((Self { entity_id, effect_id }, off))
    }
}

/// RemoveMobEffect 打成完整线包。
pub fn encode_remove_mob_effect_packet(v: &RemoveMobEffect, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_frame(PLAY_REMOVE_MOB_EFFECT_S2C_ID, &body, out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::codec::decode_packet_id;
    use crate::read_varint;

    #[test]
    fn mob_effect_packet_ids_match_777_and_generated_table() {
        // data/777/packets.json + wiki 777 Play 表：update=135 / remove=79。
        assert_eq!(PLAY_UPDATE_MOB_EFFECT_S2C_ID, 135);
        assert_eq!(PLAY_UPDATE_MOB_EFFECT_S2C_ID, 0x87);
        assert_eq!(PLAY_REMOVE_MOB_EFFECT_S2C_ID, 79);
        assert_eq!(PLAY_REMOVE_MOB_EFFECT_S2C_ID, 0x4F);
        assert_eq!(
            mc_registry::packet_id_in("clientbound.play", "update_mob_effect"),
            Some(PLAY_UPDATE_MOB_EFFECT_S2C_ID)
        );
        assert_eq!(
            mc_registry::packet_id_in("clientbound.play", "remove_mob_effect"),
            Some(PLAY_REMOVE_MOB_EFFECT_S2C_ID)
        );
        assert_eq!(MOB_EFFECT_DURATION_INFINITE, -1);
        assert_eq!(MOB_EFFECT_FLAG_SHOW_PARTICLES | MOB_EFFECT_FLAG_SHOW_ICON, 0x06);
    }

    #[test]
    fn update_mob_effect_body_is_byte_exact() {
        // 本人强度 I：entity=1 / effect=4(strength) / amp=0 / duration=3600 / flags=0x06。
        // VarInt(3600) = 0x90 0x1C；共 5B（1+1+1+2+1=6B，逐字节钉住见下）。
        let v = UpdateMobEffect {
            entity_id: 1,
            effect_id: 4,
            amplifier: 0,
            duration: 3600,
            flags: 0x06,
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body, vec![0x01, 0x04, 0x00, 0x90, 0x1C, 0x06]);
        let (got, used) = UpdateMobEffect::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // 组帧：包号 0x87（VarInt 两字节 0x87 0x01）。
        let mut pkt = Vec::new();
        encode_update_mob_effect_packet(&v, &mut pkt);
        assert_eq!(pkt[0], 8, "总长 VarInt(len=8)");
        assert_eq!(&pkt[1..3], &[0x87, 0x01], "packet id 135 的 VarInt 编码");
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_UPDATE_MOB_EFFECT_S2C_ID);
        assert_eq!(UpdateMobEffect::decode_body(&pkt[n + m..]).unwrap().0, v);
    }

    #[test]
    fn update_mob_effect_variants_roundtrip() {
        // 视者视角对外实体（高位 id）+ 强效 II + 长时 + ambient/show_icon（0x05）。
        let v = UpdateMobEffect {
            entity_id: 1_000_000_001,
            effect_id: 27, // slow_falling
            amplifier: 1,
            duration: 9600,
            flags: 0x05,
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = UpdateMobEffect::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // 无限时长 -1（VarInt 五字节 FF FF FF FF 0F）可往返；flags=0 全清亦合法。
        let inf = UpdateMobEffect { duration: -1, flags: 0, amplifier: 255, ..v };
        let mut ib = Vec::new();
        inf.encode_body(&mut ib);
        assert_eq!(UpdateMobEffect::decode_body(&ib).unwrap().0, inf);
        // duration=0 合法形状（Pumpkin 对 duration=1 的瞬时项也走此包形，不在此拒绝）。
        let zero = UpdateMobEffect { duration: 0, ..v };
        let mut zb = Vec::new();
        zero.encode_body(&mut zb);
        assert_eq!(UpdateMobEffect::decode_body(&zb).unwrap().0, zero);
    }

    #[test]
    fn update_mob_effect_rejects_truncation_and_unknown_bits() {
        let v = UpdateMobEffect {
            entity_id: 1,
            effect_id: 4,
            amplifier: 0,
            duration: 3600,
            flags: 0x06,
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        for cut in 1..body.len() {
            assert!(UpdateMobEffect::decode_body(&body[..cut]).is_err(), "cut {cut}");
        }
        assert!(UpdateMobEffect::decode_body(&[]).is_err());
        // flags 高位（0x10 / 负数 i8 全高位）整包拒绝（未知位不猜）。
        for bad_flags in [0x10i8, 0x20, -1, 0x7F] {
            let bad = UpdateMobEffect { flags: bad_flags, ..v };
            let mut bb = Vec::new();
            bad.encode_body(&mut bb);
            assert!(UpdateMobEffect::decode_body(&bb).is_err(), "flags {bad_flags:#x}");
        }
        // 负 entity / 负 effect / amp 越界（256 与 -1）/ duration < -1 全拒绝。
        for bad in [
            UpdateMobEffect { entity_id: -1, ..v },
            UpdateMobEffect { effect_id: -5, ..v },
            UpdateMobEffect { amplifier: 256, ..v },
            UpdateMobEffect { amplifier: -1, ..v },
            UpdateMobEffect { duration: -2, ..v },
        ] {
            let mut bb = Vec::new();
            bad.encode_body(&mut bb);
            assert!(UpdateMobEffect::decode_body(&bb).is_err(), "bad {bad:?}");
        }
    }

    #[test]
    fn remove_mob_effect_body_is_byte_exact_and_rejects() {
        // entity=1 / effect=4，共 2B。
        let v = RemoveMobEffect { entity_id: 1, effect_id: 4 };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body, vec![0x01, 0x04]);
        let (got, used) = RemoveMobEffect::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // 组帧：包号 79 单字节 0x4F。
        let mut pkt = Vec::new();
        encode_remove_mob_effect_packet(&v, &mut pkt);
        assert_eq!(pkt, vec![0x03, 0x4F, 0x01, 0x04]);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_REMOVE_MOB_EFFECT_S2C_ID);
        assert_eq!(RemoveMobEffect::decode_body(&pkt[n + m..]).unwrap().0, v);
        // 对外实体大 id 往返。
        let big = RemoveMobEffect { entity_id: 1_000_000_042, effect_id: 39 };
        let mut bb = Vec::new();
        big.encode_body(&mut bb);
        assert_eq!(RemoveMobEffect::decode_body(&bb).unwrap().0, big);
        // 截断/负数拒绝。
        assert!(RemoveMobEffect::decode_body(&[]).is_err());
        assert!(RemoveMobEffect::decode_body(&[0x01]).is_err());
        for bad in [
            RemoveMobEffect { entity_id: -1, effect_id: 4 },
            RemoveMobEffect { entity_id: 1, effect_id: -1 },
        ] {
            let mut bb = Vec::new();
            bad.encode_body(&mut bb);
            assert!(RemoveMobEffect::decode_body(&bb).is_err(), "bad {bad:?}");
        }
    }
}
