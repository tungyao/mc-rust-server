//! play_chat: SystemChat S2C（Play CB `system_chat`），只兼容 26.3/777。
//!
//! 口径（三方交叉确认，刻意不用 PlayerChatMessage——要签名/session 密钥，
//! 见 Pumpkin `player_chat_message.rs` 的 global_index/signature/salt/previous_messages，
//! 本任务不做；只做服务端直发的 SystemChat）：
//! - 包 ID：`system_chat` = **124**（`0x7C`）。本仓库 `data/777/packets.json`
//!   `clientbound.play/system_chat` = 124；Pumpkin 生成表
//!   `pumpkin-data/.../packet.rs` `SYSTEM_CHAT = PacketId(124)`；minecraft.wiki
//!   777 Play 表同值。ID 由 `mc-registry` 生成表编译期派生，不手写字节。
//! - 包体（Pumpkin `system_chat_message.rs::CSystemChatMessage::write_packet_data`，
//!   26.3 分支 `write_component(content) + write_bool(overlay)`）：
//!   `TextComponent`（网络 NBT，无名 tag：tag id + payload）+ overlay `bool`（u8 0/1）。
//! - 26.3（>=1.20.3）component 走 NBT 而非 JSON（Pumpkin `write_component`：
//!   `encode_for_version` 即 NbtTag 序列化字节）；纯文本无样式时是 StringTag
//!   （`0x08 + u16be len + utf8`），与 OpenScreen 标题同形（见 `play_entity.rs`
//!   真机校准：无名 tag，无空根名）。
//! - overlay=false 进聊天框，true 进 actionbar（hotbar 上方）。

use crate::packets::codec::{decode_packet_id, encode_packet, read_bool, write_bool};
use crate::{read_varint, ProtocolError};

/// SystemChat S2C 包 ID（Play CB `system_chat`，777 = 124 = 0x7C）。
pub const PLAY_SYSTEM_CHAT_S2C_ID: i32 = super::packet_id("clientbound.play", "system_chat");

/// S2C SystemChat：纯文本 component + overlay。
///
/// 只发纯文本（无样式/无 extra）：线上为无名 StringTag + overlay 字节。
/// 带样式的 compound 由调用方以后扩展，本结构不接受（`decode_body` 遇到非
/// StringTag 直接报错，避免错位整条流，沿用本库 Slot 的口径）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemChat {
    pub text: String,
    pub overlay: bool,
}

impl SystemChat {
    /// 普通聊天框消息（overlay=false）。
    pub fn chat(text: impl Into<String>) -> Self {
        Self { text: text.into(), overlay: false }
    }

    /// actionbar 消息（overlay=true，hotbar 上方）。
    pub fn actionbar(text: impl Into<String>) -> Self {
        Self { text: text.into(), overlay: true }
    }

    /// 进服公告体（`"<name> joined the game"`，vanilla 口径）。
    pub fn join(name: &str) -> Self {
        Self::chat(format!("{name} joined the game"))
    }

    /// 退服公告体（`"<name> left the game"`，vanilla 口径）。
    pub fn quit(name: &str) -> Self {
        Self::chat(format!("{name} left the game"))
    }

    pub fn encode_body(&self, out: &mut Vec<u8>) {
        // 无名 tag：类型字节 + payload（u16be 长度 + UTF-8），无根名。
        out.push(crate::packets::nbt::TAG_STRING);
        crate::packets::nbt::NbtTag::String(self.text.clone()).write_payload(out);
        write_bool(self.overlay, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        if buf.first() != Some(&crate::packets::nbt::TAG_STRING) {
            return Err(ProtocolError::UnexpectedEof);
        }
        match crate::packets::nbt::read_nbt_payload(crate::packets::nbt::TAG_STRING, &buf[1..]) {
            Ok((crate::packets::nbt::NbtTag::String(text), n)) => {
                let (overlay, m) = read_bool(&buf[1 + n..]).map_err(|_| ProtocolError::UnexpectedEof)?;
                Ok((Self { text, overlay }, 1 + n + m))
            }
            _ => Err(ProtocolError::UnexpectedEof),
        }
    }
}

/// SystemChat 打成完整线包（供服务端/测试模拟服务端）。
pub fn encode_system_chat_packet(v: &SystemChat, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_SYSTEM_CHAT_S2C_ID, &body, out);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_chat_id_is_124() {
        assert_eq!(PLAY_SYSTEM_CHAT_S2C_ID, 124);
        assert_eq!(mc_registry::packet_id_in("clientbound.play", "system_chat"), Some(124));
    }

    #[test]
    fn system_chat_plain_body_is_byte_exact() {
        // 纯文本 "hi" 聊天框：08 + u16be(2) + "hi" + 00。
        let mut body = Vec::new();
        SystemChat::chat("hi").encode_body(&mut body);
        assert_eq!(body, vec![0x08, 0x00, 0x02, b'h', b'i', 0x00]);
        // actionbar 只差末字节 01。
        let mut ab = Vec::new();
        SystemChat::actionbar("hi").encode_body(&mut ab);
        assert_eq!(ab, vec![0x08, 0x00, 0x02, b'h', b'i', 0x01]);
        // 空串：08 + 00 00 + overlay。
        let mut empty = Vec::new();
        SystemChat::chat("").encode_body(&mut empty);
        assert_eq!(empty, vec![0x08, 0x00, 0x00, 0x00]);
    }

    #[test]
    fn system_chat_roundtrip_and_framed_packet() {
        for v in [SystemChat::chat("hello 世界"), SystemChat::actionbar("x"), SystemChat::join("Steve"), SystemChat::quit("Alex")] {
            let mut body = Vec::new();
            v.encode_body(&mut body);
            let (got, used) = SystemChat::decode_body(&body).unwrap();
            assert_eq!(got, v);
            assert_eq!(used, body.len());
            let mut pkt = Vec::new();
            encode_system_chat_packet(&v, &mut pkt);
            let (_, n) = read_varint(&pkt).unwrap();
            let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
            assert_eq!(id, PLAY_SYSTEM_CHAT_S2C_ID);
            let (decoded, _) = SystemChat::decode_body(&pkt[n + m..]).unwrap();
            assert_eq!(decoded, v);
        }
        assert_eq!(SystemChat::join("Steve").text, "Steve joined the game");
        assert_eq!(SystemChat::quit("Alex").text, "Alex left the game");
        assert!(!SystemChat::join("S").overlay);
    }

    #[test]
    fn system_chat_rejects_non_string_component_and_truncation() {
        // compound tag 头不是 StringTag，拒绝（不错位）。
        assert!(SystemChat::decode_body(&[0x0A, 0x00]).is_err());
        assert!(SystemChat::decode_body(&[]).is_err());
        // 缺 overlay 字节，拒绝。
        assert!(SystemChat::decode_body(&[0x08, 0x00, 0x01, b'a']).is_err());
        // 非法 bool 值，拒绝。
        assert!(SystemChat::decode_body(&[0x08, 0x00, 0x01, b'a', 0x02]).is_err());
    }
}
