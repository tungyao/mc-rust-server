//! play_explode: P110 `Explode` 0x24 S2C（只兼容 26.3/777）。
//!
//! 布局双源确认，不猜字节：
//! - Pumpkin `client/play/explode.rs::CExplosion::write_packet_data`
//!   （V_26_3 分支，`>= V_1_21_9` + `>= V_26_3`）：
//!   `x/y/z f64 BE` + `radius f32 BE` + `block_count i32 BE` +
//!   `knockback: Option<Vector3<f64>>`（bool + 3×f64 BE / 单 0x00）+
//!   `particle VarInt` + `IdOr<SoundEvent>` + `block_particles_pool_size VarInt` +
//!   `play_sound bool`（26.3 新增，Pumpkin 恒写 true）。
//! - minecraft.wiki 26.3 `Java Edition protocol/Packets#Explosion` 同序：
//!   X/Y/Z Double / Radius Float / Block Count Int / Player Delta Velocity
//!   Prefixed Optional Double / Explosion Particle ID VarInt / Explosion Sound
//!   ID or Sound Event / Block Particle Alternatives Prefixed Array /
//!   Play Sound Boolean。
//! - 包号：`data/777/packets.json` `clientbound.play/explode` = 36 = 0x24
//!   + wiki Play 表 36 (0x24) + Pumpkin `EXPLODE=36`（三方一致）。
//!   ID 由 `mc-registry` 生成表编译期派生，不手写字节。
//!
//! 最小实现口径：粒子恒用 `minecraft:explosion_emitter`（wiki Particles 页该
//! 粒子 data 为 None，故不写 data 段；registry id 29 = Pumpkin 26.3 单测真值 +
//! wiki 26.2 particle 表第 30 项一致），block 粒子池恒空（长度前缀 0x00，
//! 无元素，wiki 的 Scaling/Speed/Weight 为数组元素内部字段，空数组不出现），
//! `block_count` 本服传 0（不做方块破坏清单），`knockback` 传 None（无实体物理）。
//! 拒绝负数/越界/非空池/截断，不错位整条流。
//! P119 判断：池元素布局已由 vanilla 26.3 `ExplosionParticleInfo`
//! 核实（`ParticleOptions` + Float scaling + Float speed），但填充非空池
//! 会改变爆炸包形状且当前无调用方需要（后台爆炸保持空池、旧 e2e 逐字节
//! 不变）；如需启用，再在此补元素 codec 与 API 参数。

use crate::packets::codec::{
    encode_packet, read_bool, read_f32_be, read_f64_be, read_i32_be, write_bool, write_f32_be,
    write_f64_be, write_i32_be,
};
use crate::{read_varint, write_varint, ProtocolError};

use super::play_effects::SoundEventRef;

/// S2C Explode：`explode`（777 clientbound play = 36 = 0x24）。
pub const PLAY_EXPLODE_S2C_ID: i32 = super::packet_id("clientbound.play", "explode");
/// `minecraft:explosion_emitter` 注册表 id（26.3；Pumpkin 单测 29 + wiki particle 表第 30 项）。
pub const PARTICLE_EXPLOSION_EMITTER: i32 = 29;
/// 粒子 id 上界（与本仓库 `play_effects::PARTICLE_MAX_KNOWN_ID` 同口径）。
pub const EXPLODE_PARTICLE_MAX: i32 = super::play_effects::PARTICLE_MAX_KNOWN_ID;

/// 服务端爆炸包（26.3/777）。`play_sound` 恒 true（Pumpkin 26.3 分支）。
#[derive(Debug, Clone, PartialEq)]
pub struct Explode {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    /// 视觉半径/强度（f32 BE）。
    pub radius: f32,
    /// 破坏方块数；本服最小实现恒 0（不做破坏清单）。
    pub block_count: i32,
    /// 击退速度；None = 客户端无速度变化。
    pub knockback: Option<(f64, f64, f64)>,
    /// 粒子注册表 id（默认 `PARTICLE_EXPLOSION_EMITTER`）。
    pub particle: i32,
    /// 爆炸音（`IdOr<SoundEvent>`，与 SoundEffect 同布局）。
    pub sound: SoundEventRef,
    /// 破坏粒子池大小；本服最小实现恒 0（空数组，无元素字节）。
    pub block_particles_pool_size: i32,
}

impl Explode {
    /// 最小构造：位置 + 强度 + 粒子/音；无击退、无破坏清单、空粒子池。
    pub fn new(x: f64, y: f64, z: f64, radius: f32, sound: SoundEventRef) -> Self {
        Self {
            x,
            y,
            z,
            radius,
            block_count: 0,
            knockback: None,
            particle: PARTICLE_EXPLOSION_EMITTER,
            sound,
            block_particles_pool_size: 0,
        }
    }

    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_f64_be(self.x, out);
        write_f64_be(self.y, out);
        write_f64_be(self.z, out);
        write_f32_be(self.radius, out);
        write_i32_be(self.block_count, out);
        match self.knockback {
            Some((x, y, z)) => {
                write_bool(true, out);
                write_f64_be(x, out);
                write_f64_be(y, out);
                write_f64_be(z, out);
            }
            None => write_bool(false, out),
        }
        write_varint(self.particle, out);
        self.sound.encode_body(out);
        write_varint(self.block_particles_pool_size, out);
        // 26.3 新增：是否播放爆炸音（Pumpkin 恒写 true）。
        write_bool(true, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (x, mut off) = read_f64_be(buf)?;
        let (y, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (z, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (radius, n) = read_f32_be(&buf[off..])?;
        off += n;
        let (block_count, n) = read_i32_be(&buf[off..])?;
        if block_count < 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        off += n;
        let (has_knockback, n) = read_bool(&buf[off..])?;
        off += n;
        let knockback = if has_knockback {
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
        let (particle, n) = read_varint(&buf[off..])?;
        if !(0..=EXPLODE_PARTICLE_MAX).contains(&particle) {
            return Err(ProtocolError::UnexpectedEof);
        }
        off += n;
        let (sound, n) = SoundEventRef::decode_body(&buf[off..])?;
        off += n;
        let (pool, n) = read_varint(&buf[off..])?;
        // 本服最小实现只支持空池；非空池的条目字节未实现，整包拒绝。
        if pool != 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        off += n;
        let (_, n) = read_bool(&buf[off..])?;
        off += n;
        Ok((
            Self {
                x,
                y,
                z,
                radius,
                block_count,
                knockback,
                particle,
                sound,
                block_particles_pool_size: pool,
            },
            off,
        ))
    }
}

/// 打成完整线包（供服务端/测试模拟服务端）。
pub fn encode_explode_packet(v: &Explode, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_EXPLODE_S2C_ID, &body, out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::codec::decode_packet_id;

    #[test]
    fn explode_id_matches_generated_table() {
        assert_eq!(PLAY_EXPLODE_S2C_ID, 36);
        assert_eq!(PLAY_EXPLODE_S2C_ID, 0x24);
        assert_eq!(mc_registry::packet_id_in("clientbound.play", "explode"), Some(36));
        assert_eq!(PARTICLE_EXPLOSION_EMITTER, 29);
    }

    #[test]
    fn explode_minimal_body_is_byte_exact() {
        // x=1.0/y=2.0/z=3.0 (3×8B) + radius 4.0 (4B) + count 0 (4B) +
        // knockback None (1B) + particle 29 (1B) + sound Registry(7) → VarInt 8 (1B) +
        // pool 0 (1B) + play_sound true (1B) = 37B。
        let v = Explode::new(1.0, 2.0, 3.0, 4.0, SoundEventRef::Registry(7));
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body.len(), 37);
        let mut want = Vec::new();
        for d in [1.0f64, 2.0, 3.0] {
            want.extend_from_slice(&d.to_be_bytes());
        }
        want.extend_from_slice(&4.0f32.to_be_bytes());
        want.extend_from_slice(&0i32.to_be_bytes());
        want.push(0x00);
        want.push(29);
        want.push(8); // registry id 7 + 1
        want.push(0x00);
        want.push(0x01);
        assert_eq!(body, want);
        let (got, used) = Explode::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // framed 包号 36/0x24。
        let mut pkt = Vec::new();
        encode_explode_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_EXPLODE_S2C_ID);
        assert_eq!(id, 0x24);
        assert_eq!(Explode::decode_body(&pkt[n + m..]).unwrap().0, v);
    }

    #[test]
    fn explode_knockback_and_direct_sound_roundtrip() {
        let v = Explode {
            knockback: Some((0.5, 1.5, -2.5)),
            sound: SoundEventRef::Direct {
                name: "minecraft:entity.generic.explode".into(),
                fixed_range: Some(16.0),
            },
            ..Explode::new(0.0, 64.0, 0.0, 4.0, SoundEventRef::Registry(0))
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = Explode::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        assert_eq!(got.knockback, Some((0.5, 1.5, -2.5)));
        assert_eq!(got.sound, v.sound);
    }

    #[test]
    fn explode_rejects_bad_values_and_truncation() {
        let v = Explode::new(1.0, 2.0, 3.0, 4.0, SoundEventRef::Registry(7));
        let mut body = Vec::new();
        v.encode_body(&mut body);
        for cut in 1..body.len() {
            assert!(Explode::decode_body(&body[..cut]).is_err(), "cut {cut}");
        }
        assert!(Explode::decode_body(&[]).is_err());
        // 粒子 id 越界（VarInt 128，占 2B，替换原 29 单字节需重建）。
        let mut over = Vec::new();
        let bad = Explode { particle: 128, ..v.clone() };
        bad.encode_body(&mut over);
        assert!(Explode::decode_body(&over).is_err());
        // block_count 负数拒绝。
        let mut neg = Vec::new();
        Explode { block_count: -1, ..v.clone() }.encode_body(&mut neg);
        assert!(Explode::decode_body(&neg).is_err());
        // 非空粒子池拒绝（最小实现不支持池内元素）。
        let mut pool = Vec::new();
        Explode { block_particles_pool_size: 1, ..v.clone() }.encode_body(&mut pool);
        assert!(Explode::decode_body(&pool).is_err());
        // 坏 bool（击退标志 2）拒绝：偏移 24+4+4 = 32。
        let mut bad_bool = body.clone();
        assert_eq!(bad_bool[32], 0x00);
        bad_bool[32] = 0x02;
        assert!(Explode::decode_body(&bad_bool).is_err());
    }
}
