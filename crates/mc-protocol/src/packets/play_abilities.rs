//! play_abilities: P82 能力同步 S2C（只兼容 26.3/777）。
//!
//! 口径（三方确认，以 Pumpkin 源码为准，只读参照、未提交进仓库）：
//! - 包号：本仓库 `data/777/packets.json`（`clientbound.play/player_abilities` = 65
//!   = `0x41`）。ID 由 `mc-registry` 生成表编译期派生，不手写字节。
//! - 包体（Pumpkin `player_abilities.rs::CPlayerAbilities::write_packet_data` 全文真值）：
//!   `i8 flags` + `f32 BE flying_speed` + `f32 BE field_of_view`，共 9 字节。
//! - flags：`0x01` 无敌（创造）/ `0x02` 正在飞 / `0x04` 允许飞 / `0x08` 创造
//!   （疾速挖掘）。默认 `flying_speed` 0.05、`fov` 0.1。
//! - 高位处理（本任务选**拒绝**，与 P81 未实现位整包拒绝同口径）：Pumpkin 本体写包时
//!   不校验 flags；但本服 `decode_body` 只接受低 4 位，高位一旦出现整包拒绝
//!   （字段形状无歧义可跳，拒绝防错位整条流）。本拒绝只作用于本服解码与测试
//!   模拟客户端，不改变 Pumpkin/原版行为。
//! - C2S `player_abilities`（SB 40）：客户端飞行状态上报，本服忽略
//!   （服务端权威：飞行位只影响客户端表现，移动/挖掘判定不动）。

use crate::packets::codec::{encode_packet, read_f32_be, write_f32_be};
use crate::ProtocolError;

/// S2C Player Abilities：`player_abilities`（777 clientbound play = 65 = 0x41）。
pub const PLAY_PLAYER_ABILITIES_S2C_ID: i32 =
    super::packet_id("clientbound.play", "player_abilities");

/// `0x01` 无敌（创造模式）。
pub const PLAYER_ABILITIES_INVULNERABLE: i8 = 0x01;
/// `0x02` 正在飞（客户端双击空格后自己置位；服务端从不主动置位）。
pub const PLAYER_ABILITIES_FLYING: i8 = 0x02;
/// `0x04` 允许飞（创造）。
pub const PLAYER_ABILITIES_ALLOW_FLYING: i8 = 0x04;
/// `0x08` 创造模式（疾速挖掘）。
pub const PLAYER_ABILITIES_CREATIVE_MODE: i8 = 0x08;

/// 本任务支持的 flags 掩码（低 4 位；高位出现解码拒绝）。
pub const PLAYER_ABILITIES_KNOWN_FLAGS: i8 = 0x0F;

/// 默认飞行速度（Pumpkin 真值）。
pub const PLAYER_ABILITIES_DEFAULT_FLYING_SPEED: f32 = 0.05;
/// 默认视场修正（Pumpkin 真值）。
pub const PLAYER_ABILITIES_DEFAULT_FOV: f32 = 0.1;

/// 创造模式 flags（无敌 + 允许飞 + 创造 = `0x0D`；`0x02` 正在飞由客户端自己置位，
/// 服务端 Join/切换时从不主动置位）。
pub const PLAYER_ABILITIES_FLAGS_CREATIVE: i8 =
    PLAYER_ABILITIES_INVULNERABLE | PLAYER_ABILITIES_ALLOW_FLYING | PLAYER_ABILITIES_CREATIVE_MODE;
/// 生存模式 flags（`0x00`；从创造切回生存时飞行位自然清零，见 P82 口径）。
pub const PLAYER_ABILITIES_FLAGS_SURVIVAL: i8 = 0x00;

/// S2C PlayerAbilities（0x41）：i8 flags + f32 BE + f32 BE。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerAbilities {
    pub flags: i8,
    pub flying_speed: f32,
    pub field_of_view: f32,
}

impl PlayerAbilities {
    /// 创造模式能力（flags `0x0D` + 默认速度）。
    pub fn creative() -> Self {
        Self {
            flags: PLAYER_ABILITIES_FLAGS_CREATIVE,
            flying_speed: PLAYER_ABILITIES_DEFAULT_FLYING_SPEED,
            field_of_view: PLAYER_ABILITIES_DEFAULT_FOV,
        }
    }

    /// 生存模式能力（flags `0x00` + 默认速度；飞行中切生存先清 `0x02` 即落到此值）。
    pub fn survival() -> Self {
        Self {
            flags: PLAYER_ABILITIES_FLAGS_SURVIVAL,
            flying_speed: PLAYER_ABILITIES_DEFAULT_FLYING_SPEED,
            field_of_view: PLAYER_ABILITIES_DEFAULT_FOV,
        }
    }

    /// 按创造/生存二值构造（`true` = 创造）。
    pub fn for_creative(creative: bool) -> Self {
        if creative {
            Self::creative()
        } else {
            Self::survival()
        }
    }

    pub fn encode_body(&self, out: &mut Vec<u8>) {
        out.push(self.flags as u8);
        write_f32_be(self.flying_speed, out);
        write_f32_be(self.field_of_view, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        if buf.len() < 9 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let flags = buf[0] as i8;
        // 仅低 4 位有效（Pumpkin 真值位）；高位出现整包拒绝（P81 同口径）。
        if flags & !PLAYER_ABILITIES_KNOWN_FLAGS != 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (flying_speed, _) = read_f32_be(&buf[1..])?;
        let (field_of_view, _) = read_f32_be(&buf[5..])?;
        Ok((Self { flags, flying_speed, field_of_view }, 9))
    }
}

/// PlayerAbilities 打成完整线包（供服务端/测试模拟服务端）。
pub fn encode_player_abilities_packet(v: &PlayerAbilities, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_PLAYER_ABILITIES_S2C_ID, &body, out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::codec::decode_packet_id;
    use crate::read_varint;

    #[test]
    fn player_abilities_id_is_0x41() {
        assert_eq!(PLAY_PLAYER_ABILITIES_S2C_ID, 65);
        assert_eq!(PLAY_PLAYER_ABILITIES_S2C_ID, 0x41);
        assert_eq!(
            mc_registry::packet_id_in("clientbound.play", "player_abilities"),
            Some(65)
        );
    }

    #[test]
    fn flags_and_defaults_match_pumpkin() {
        assert_eq!(PLAYER_ABILITIES_INVULNERABLE, 0x01);
        assert_eq!(PLAYER_ABILITIES_FLYING, 0x02);
        assert_eq!(PLAYER_ABILITIES_ALLOW_FLYING, 0x04);
        assert_eq!(PLAYER_ABILITIES_CREATIVE_MODE, 0x08);
        assert_eq!(PLAYER_ABILITIES_KNOWN_FLAGS, 0x0F);
        assert_eq!(PLAYER_ABILITIES_FLAGS_CREATIVE, 0x0D);
        assert_eq!(PLAYER_ABILITIES_FLAGS_SURVIVAL, 0x00);
        assert_eq!(PLAYER_ABILITIES_DEFAULT_FLYING_SPEED, 0.05);
        assert_eq!(PLAYER_ABILITIES_DEFAULT_FOV, 0.1);
    }

    #[test]
    fn creative_body_is_byte_exact() {
        // 创造：flags 0x0D + 0.05f32 BE(3D 4C CC CD) + 0.1f32 BE(3D CC CC CD)，共 9B。
        let v = PlayerAbilities::creative();
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(
            body,
            vec![0x0D, 0x3D, 0x4C, 0xCC, 0xCD, 0x3D, 0xCC, 0xCC, 0xCD]
        );
        assert_eq!(body.len(), 9);
        assert_eq!(&body[1..5], &0.05f32.to_be_bytes());
        assert_eq!(&body[5..9], &0.1f32.to_be_bytes());
        let (got, used) = PlayerAbilities::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got.flags, 0x0D);
        assert_eq!(got.flying_speed, 0.05);
        assert_eq!(got.field_of_view, 0.1);
    }

    #[test]
    fn survival_body_is_byte_exact_and_clears_flying() {
        // 生存：flags 0x00（飞行中切生存先清 0x02 即落到此值）+ 同样默认速度。
        let v = PlayerAbilities::survival();
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(
            body,
            vec![0x00, 0x3D, 0x4C, 0xCC, 0xCD, 0x3D, 0xCC, 0xCC, 0xCD]
        );
        let (got, used) = PlayerAbilities::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        assert_eq!(got.flags & PLAYER_ABILITIES_FLYING, 0);
        assert_eq!(PlayerAbilities::for_creative(true), PlayerAbilities::creative());
        assert_eq!(PlayerAbilities::for_creative(false), PlayerAbilities::survival());
    }

    #[test]
    fn abilities_roundtrip_and_framed_packet() {
        for v in [PlayerAbilities::creative(), PlayerAbilities::survival()] {
            let mut body = Vec::new();
            v.encode_body(&mut body);
            let (got, used) = PlayerAbilities::decode_body(&body).unwrap();
            assert_eq!(got, v);
            assert_eq!(used, body.len());
            let mut pkt = Vec::new();
            encode_player_abilities_packet(&v, &mut pkt);
            let (_, n) = read_varint(&pkt).unwrap();
            let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
            assert_eq!(id, PLAY_PLAYER_ABILITIES_S2C_ID);
            assert_eq!(id, 0x41);
            let (decoded, _) = PlayerAbilities::decode_body(&pkt[n + m..]).unwrap();
            assert_eq!(decoded, v);
        }
    }

    #[test]
    fn abilities_rejects_truncation_and_unknown_flag_bits() {
        let mut body = Vec::new();
        PlayerAbilities::creative().encode_body(&mut body);
        assert!(PlayerAbilities::decode_body(&[]).is_err());
        // 逐字节前缀全部拒绝（1..9）。
        for cut in 1..body.len() {
            assert!(
                PlayerAbilities::decode_body(&body[..cut]).is_err(),
                "truncated at {cut} must be rejected"
            );
        }
        // 高位（0x10/0x20/0x40/0x80/0xFF，含负数 i8）整包拒绝。
        for bad in [0x10u8, 0x1D, 0x20, 0x40, 0x80, 0xFF] {
            let mut b = body.clone();
            b[0] = bad;
            assert!(
                PlayerAbilities::decode_body(&b).is_err(),
                "flags {bad:#04x} must be rejected"
            );
        }
        // 低 4 位任意组合合法（0x02 正在飞由客户端置位，解码形状相同）。
        for ok in [0x00u8, 0x01, 0x02, 0x07, 0x0D, 0x0F] {
            let mut b = body.clone();
            b[0] = ok;
            let (got, used) = PlayerAbilities::decode_body(&b).unwrap();
            assert_eq!(used, b.len());
            assert_eq!(got.flags, ok as i8);
        }
    }
}
