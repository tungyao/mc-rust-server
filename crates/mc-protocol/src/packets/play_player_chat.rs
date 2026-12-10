//! play_player_chat: 玩家聊天 C2S `chat`（serverbound Play 9）解析，只兼容 26.3/777。
//! 本文件只做「解析 C2S + 钉住 S2C 包号」；广播走 SystemChat 回退（见下「方案结论」）。
//!
//! ## 三方核对（ID 与字段布局）
//! - 包号：本地 `data/777/packets.json`（`serverbound.play/chat`=9、
//!   `clientbound.play/player_chat`=66、`disguised_chat`=33）；Pumpkin 26.3
//!   `pumpkin-data/src/generated/packet.rs`（`CHAT`=9、`PLAYER_CHAT`=66、
//!   `DISGUISED_CHAT`=33）；minecraft.wiki 26.3（777）Play 表同值（9=0x09、
//!   66=0x42、33=0x21）。ID 由 `mc-registry` 生成表编译期派生，不手写。
//! - C2S `chat` 字段（Pumpkin `server/play/chat_message.rs::SChatMessage::read`
//!   与 wiki「Chat Message」逐项一致）：`Message` String(256) + `Timestamp`
//!   i64 BE + `Salt` i64 BE + `Signature` PrefixedOptional（bool + 256 字节）
//!   + `MessageCount` VarInt + `Acknowledged` Fixed BitSet(20)=3 字节 +
//!   `Checksum` u8（1.21.5+）。后三项与签名无关、恒在场，解析必须全吃。
//! - S2C `player_chat` 字段（Pumpkin `client/play/player_chat_message.rs`
//!   `CPlayerChatMessage::write_packet_data` 与 wiki「Player Chat Message」
//!   一致）：`GlobalIndex` VarInt（每接收者独立计数）+ `Sender` UUID +
//!   `Index` VarInt（每发送者会话内计数）+ `Signature` PrefixedOptional256 +
//!   Body{`Message`、`Timestamp`、`Salt`、`PreviousMessages` PrefixedArray(20)
//!   of{`MessageID` VarInt（0 时跟 256 字节签名，否则是接收者 MRU 缓存下标+1）}}
//!   + `UnsignedContent` PrefixedOptional 组件 + `FilterType` VarInt
//!   (+BitSet) + `ChatType` ID-or + `SenderName` 组件 + `TargetName` 可空。
//!
//! ## 离线模式下「真 PlayerChat 全量」需要什么（方案 A 可行性）
//! 本服是离线模式（无 Mojang 登录/会话密钥；PlayerInfo 从不发
//! INITIALIZE_CHAT，见 `play_info.rs` 残留）。签名链的每一环都缺：
//! 1. 会话密钥：真客户端加入未加密（离线）服务器时不建 chat session、
//!    C2S 只发无签名消息（signature=None）；服务端也无从验证（Pumpkin
//!    `validate_chat_session` 要对 Mojang 公钥验签）。Pumpkin 仅在
//!    `allow_chat_reports=true`（断言要求 online_mode）时走安全校验：
//!    签名长 256 且非空、时间戳新鲜、会话未过期、last-seen 校验器、
//!    checksum 全过；离线默认（false）全部跳过、只查超长/非法字符。
//! 2. 签名本身：wiki 载明签名是对 (1, 发送者UUID, 会话UUID, 会话内索引,
//!    salt, timestamp/1000, 文本长, 文本, last-seen 签名集) 的 SHA256+RSA。
//!    发送者无私钥时只能缺省；接收方无会话公钥也验不了。原版客户端收到
//!    无签名 PlayerChat 会当「未验证」显示（除非用户开了「只显示安全
//!    聊天」），但这要求字段自洽：每接收者 GlobalIndex 连续、每发送者
//!    Index 连续、时间戳新鲜、PreviousMessages 与接收者 MRU 缓存对齐。
//! 3. Pumpkin 的离线/非安全路径刻意绕开真包：构造 system 型
//!    PlayerChatMessage 后由 `OutgoingChatMessage::create` 降级为
//!    DisguisedChat（33），内容预装饰为 `<名字> 文本`、sender_name 空、
//!    chat_type 用内部 RAW（wire=8，即注册表 id 7）。本服同步的原版
//!    chat_type 注册表只有 7 项（id 0..6，`data/777/vanilla_config/`
//!    registry_01 首项 `minecraft:chat`=0），id 7 的语义无 wiki/本地
//!    数据背书，本环境也无真机可验，故不照抄该写法。
//!
//! ## 方案结论：选路径 B（SystemChat 回退）
//! 优先级「玩家能互发 > 形式纯正」：解析 C2S 后以 SystemChat（124，
//! 组件文本 `<名字> 文本`，overlay=false）全服广播——与 P78 的
//! join/quit、`/api/say` 同包同路径，显示行为在本仓库已实证（wiki
//! 矩阵：SystemChat 在 Full/CommandsOnly 均显示）。已知与 vanilla
//! 的偏差：无 sender UUID/Index/签名/聊天类型注册表格式化，不可按
//! UUID 屏蔽、不可举报、CommandsOnly 客户端也会看见；真玩家聊天需
//! 待签名链（会话密钥交换 + INITIALIZE_CHAT + 每接收者 GlobalIndex/
//! MRU + 每发送者 Index/时间戳窗口）完整落地后另开任务。
//! S2C `player_chat`(66)/`disguised_chat`(33) 常量仅钉号备查，本路径不发。

use crate::packets::codec::{encode_string, read_bool, read_i64_be, write_bool, write_i64_be};
use crate::{read_varint, write_varint, ProtocolError};

/// C2S 玩家聊天包 ID（Play SB `chat`，777 = 9 = 0x09）。
pub const PLAY_CHAT_C2S_ID: i32 = super::packet_id("serverbound.play", "chat");
/// S2C PlayerChat 包 ID（Play CB `player_chat`，777 = 66 = 0x42）。仅备查，路径 B 不发。
pub const PLAY_PLAYER_CHAT_S2C_ID: i32 = super::packet_id("clientbound.play", "player_chat");
/// S2C DisguisedChat 包 ID（Play CB `disguised_chat`，777 = 33 = 0x21）。仅备查，本路径不发。
pub const PLAY_DISGUISED_CHAT_S2C_ID: i32 = super::packet_id("clientbound.play", "disguised_chat");

/// C2S `chat`（serverbound Play 9）：文本 + i64 时间戳 + i64 salt +
/// PrefixedOptional 签名（恒空或 256 字节）+ MessageCount + Acknowledged
/// 3 字节 + Checksum u8。离线客户端恒无签名；本服只取文本，其余字段
/// 只解析校验（截断/错位一律整包拒绝），不验签、不参与广播。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessageC2S {
    /// 聊天文本（String(256) 口径；字符上限在网络层校验）。
    pub message: String,
    /// 客户端时间戳（毫秒）。离线不校验新鲜度，仅解析。
    pub timestamp: i64,
    /// 签名盐。离线不验签，仅解析。
    pub salt: i64,
    /// 签名（前缀 bool + 256 字节）；离线客户端为 None，本服不验签。
    pub signature: Option<Vec<u8>>,
    /// 客户端已见签名消息计数（VarInt）。仅解析。
    pub message_count: i32,
    /// Acknowledged Fixed BitSet(20)：3 字节。仅解析。
    pub acknowledged: [u8; 3],
    /// 1.21.5+ checksum（u8）。仅解析。
    pub checksum: u8,
}

/// 字符串字节上界（256 字符的最坏 UTF-8 形态远小于此；防畸形长度头）。
const MAX_CHAT_BYTES: usize = 4096;

impl ChatMessageC2S {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        encode_string(&self.message, out);
        write_i64_be(self.timestamp, out);
        write_i64_be(self.salt, out);
        write_bool(self.signature.is_some(), out);
        if let Some(sig) = &self.signature {
            out.extend_from_slice(sig);
        }
        write_varint(self.message_count, out);
        out.extend_from_slice(&self.acknowledged);
        out.push(self.checksum);
    }

    /// 严格解析：任一段截断/长度非法/尾随残字节都整包拒绝（调用方只丢包不断线）。
    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        // 消息：VarInt 字节长 + 严格 UTF-8（畸形文本整包拒，不用 lossy 掩盖）。
        let (len, n) = read_varint(buf)?;
        if len < 0 || len as usize > MAX_CHAT_BYTES {
            return Err(ProtocolError::UnexpectedEof);
        }
        let end = n + len as usize;
        if buf.len() < end {
            return Err(ProtocolError::UnexpectedEof);
        }
        let message = std::str::from_utf8(&buf[n..end])
            .map_err(|_| ProtocolError::UnexpectedEof)?
            .to_owned();
        let rest = &buf[end..];
        let (timestamp, a) = read_i64_be(rest)?;
        let (salt, b) = read_i64_be(&rest[a..])?;
        let (has_sig, c) = read_bool(&rest[a + b..]).map_err(|_| ProtocolError::UnexpectedEof)?;
        let mut off = a + b + c;
        let signature = if has_sig {
            let sig = rest
                .get(off..off + 256)
                .ok_or(ProtocolError::UnexpectedEof)?;
            off += 256;
            Some(sig.to_vec())
        } else {
            None
        };
        let tail = &rest[off..];
        let (message_count, d) = read_varint(tail)?;
        let ack = tail.get(d..d + 3).ok_or(ProtocolError::UnexpectedEof)?;
        let mut acknowledged = [0u8; 3];
        acknowledged.copy_from_slice(ack);
        let checksum = *tail.get(d + 3).ok_or(ProtocolError::UnexpectedEof)?;
        let used = end + off + d + 3 + 1;
        if used != buf.len() {
            return Err(ProtocolError::UnexpectedEof);
        }
        Ok((
            Self {
                message,
                timestamp,
                salt,
                signature,
                message_count,
                acknowledged,
                checksum,
            },
            used,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unsigned(text: &str) -> ChatMessageC2S {
        ChatMessageC2S {
            message: text.into(),
            timestamp: 1_700_000_000_000,
            salt: 42,
            signature: None,
            message_count: 0,
            acknowledged: [0, 0, 0],
            checksum: 0,
        }
    }

    #[test]
    fn chat_packet_ids_are_9_66_33() {
        assert_eq!(PLAY_CHAT_C2S_ID, 9);
        assert_eq!(PLAY_PLAYER_CHAT_S2C_ID, 66);
        assert_eq!(PLAY_DISGUISED_CHAT_S2C_ID, 33);
        assert_eq!(
            mc_registry::packet_id_in("serverbound.play", "chat"),
            Some(9)
        );
        assert_eq!(
            mc_registry::packet_id_in("clientbound.play", "player_chat"),
            Some(66)
        );
        assert_eq!(
            mc_registry::packet_id_in("clientbound.play", "disguised_chat"),
            Some(33)
        );
    }

    #[test]
    fn unsigned_chat_roundtrip_and_exact_tail() {
        let v = unsigned("hello 世界");
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = ChatMessageC2S::decode_body(&body).unwrap();
        assert_eq!(got, v);
        assert_eq!(used, body.len());
        // 尾布局钉死：sig bool(00) + count VarInt(00) + ack 3×00 + checksum 00。
        assert_eq!(body.len(), 1 + "hello 世界".len() + 8 + 8 + 1 + 1 + 3 + 1);
        assert_eq!(
            &body[body.len() - 6..],
            &[0x00, 0x00, 0x00, 0x00, 0x00, 0x00]
        );
    }

    #[test]
    fn signed_chat_roundtrip_keeps_256_byte_signature() {
        let mut v = unsigned("signed hi");
        v.signature = Some(vec![0xAB; 256]);
        v.message_count = 7;
        v.acknowledged = [0x12, 0x34, 0x56];
        v.checksum = 0x7F;
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = ChatMessageC2S::decode_body(&body).unwrap();
        assert_eq!(got, v);
        assert_eq!(used, body.len());
    }

    #[test]
    fn chat_rejects_truncation_bad_flag_and_trailing_bytes() {
        let mut body = Vec::new();
        unsigned("hi").encode_body(&mut body);
        // 每个前缀截断都拒（含空包）。
        for cut in 0..body.len() {
            assert!(
                ChatMessageC2S::decode_body(&body[..cut]).is_err(),
                "cut {cut} must reject"
            );
        }
        // 尾随残字节拒。
        let mut extra = body.clone();
        extra.push(0x00);
        assert!(ChatMessageC2S::decode_body(&extra).is_err());
        // 签名 bool 非 0/1 拒。
        let mut signed = unsigned("hi");
        signed.signature = Some(vec![7u8; 256]);
        let mut sb = Vec::new();
        signed.encode_body(&mut sb);
        // 签名 bool 位于 message+ts+salt 之后：encode_string("hi")=3 字节。
        let mut bad = sb.clone();
        bad[3 + 16] = 0x02;
        assert!(
            ChatMessageC2S::decode_body(&bad).is_err(),
            "sig flag 2 must reject"
        );
        // 签名存在但不足 256 字节拒。
        let mut short_sig = unsigned("hi");
        short_sig.signature = Some(vec![1u8; 255]);
        let mut bb = Vec::new();
        short_sig.encode_body(&mut bb);
        assert!(
            ChatMessageC2S::decode_body(&bb).is_err(),
            "255-byte signature must reject"
        );
        // 非法 UTF-8 文本拒（0xFF 不是合法 UTF-8 起始字节）。
        let mut bad_utf8 = Vec::new();
        crate::packets::codec::encode_string("\u{fffd}", &mut bad_utf8);
        bad_utf8[1] = 0xFF;
        bad_utf8.extend_from_slice(&body[3..]);
        assert!(ChatMessageC2S::decode_body(&bad_utf8).is_err());
        // 负长度头拒。
        let mut neg = Vec::new();
        write_varint(-1, &mut neg);
        neg.extend_from_slice(&body[1..]);
        assert!(ChatMessageC2S::decode_body(&neg).is_err());
    }
}
