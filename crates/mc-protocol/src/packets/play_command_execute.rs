//! play_command_execute: P95 命令执行/补全三包（只兼容 26.3/777）。
//!
//! 双源确认（不猜字节）——ID 与布局各有两源，ID 走 `mc-registry` 生成表
//! `packet_id()` 编译期派生（`data/777/packets.json` 原样入库，见其
//! `SOURCE.md`：Pumpkin 26.3 Extractor 提取）：
//! - `chat_command`（C2S，本仓库 `serverbound.play/chat_command` = 7 = `0x07`）：
//!   minecraft.wiki 26.3/777「Chat Command」= 单 `String(32767)`（不含 `/`）；
//!   Pumpkin `crates/pumpkin-protocol/src/java/server/play/chat_command.rs`
//!   `SChatCommand::read` = `get_str_borrowed()` 单字符串，同形。
//! - `command_suggestion`（C2S 请求补全，本仓库名是单数 `command_suggestion`，
//!   `serverbound.play/command_suggestion` = 15 = `0x0F`）：wiki「Command
//!   Suggestions Request」= `VarInt 事务ID + String(32500)`（文本含 `/`，到光标为止）；
//!   Pumpkin `.../server/play/command_suggestion.rs` `SCommandSuggestion`
//!   在 `>=V_1_13` 分支 = `get_var_int() + get_str_borrowed()`，26.3 恒走此分支。
//! - `command_suggestions`（S2C 响应，本仓库 `clientbound.play/command_suggestions`
//!   = 15 = `0x0F`）：wiki「Command Suggestions Response」=
//!   `VarInt ID + VarInt Start + VarInt Length + Prefixed Array<Match>`，
//!   `Match = String + Prefixed Optional<TextComponent> tooltip`；
//!   Pumpkin `.../client/play/command_suggestions.rs`
//!   `CCommandSuggestions::write_packet_data`（`>=V_1_13`）与
//!   `CommandSuggestion::write`（`String + bool + 可选 component`）逐字段同形。
//! - tooltip component 只支持纯文本无名 StringTag（与 P78 SystemChat 同写器）；
//!   compound 等带样式组件整包拒绝，避免错位整条流。
//!
//! 残留：签名命令 `chat_command_signed`（SB 8）不做（要签名链，与 P78
//! PlayerChat 同口径）；`minecraft:*` parser 不在本文件（声明树归 P87）。

use crate::packets::codec::{encode_packet, encode_string, read_bool, write_bool};
use crate::{read_varint, write_varint, ProtocolError};

/// C2S Chat Command：`chat_command`（777 serverbound play = 7 = 0x07）。
pub const PLAY_CHAT_COMMAND_C2S_ID: i32 = super::packet_id("serverbound.play", "chat_command");
/// C2S Command Suggestions Request：`command_suggestion`（777 SB play = 15 = 0x0F，单数名）。
pub const PLAY_COMMAND_SUGGESTION_C2S_ID: i32 =
    super::packet_id("serverbound.play", "command_suggestion");
/// S2C Command Suggestions Response：`command_suggestions`（777 CB play = 15 = 0x0F）。
pub const PLAY_COMMAND_SUGGESTIONS_S2C_ID: i32 =
    super::packet_id("clientbound.play", "command_suggestions");

/// wiki `String(32767)` 上限（按字符计；此处按字节从严，命令文本恒 ASCII 短串）。
pub const MAX_CHAT_COMMAND_CHARS: usize = 32_767;
/// wiki 请求文本 `String(32500)` 上限。
pub const MAX_SUGGESTION_TEXT_CHARS: usize = 32_500;
/// 单条补全候选上限（防炸包；本服候选至多 12 条规则名，远低于此）。
pub const MAX_SUGGESTION_MATCHES: usize = 256;

/// 有界字符串解码：负长/超限/截断/非 UTF-8 一律整包拒绝（不 lossy 吞字节）。
fn decode_bounded_string(buf: &[u8], max_chars: usize) -> Result<(String, usize), ProtocolError> {
    let (len, n) = read_varint(buf)?;
    if len < 0 || len as usize > max_chars * 3 + 3 {
        return Err(ProtocolError::UnexpectedEof);
    }
    let end = n
        .checked_add(len as usize)
        .ok_or(ProtocolError::UnexpectedEof)?;
    if buf.len() < end {
        return Err(ProtocolError::UnexpectedEof);
    }
    let s = String::from_utf8(buf[n..end].to_vec()).map_err(|_| ProtocolError::UnexpectedEof)?;
    if s.chars().count() > max_chars {
        return Err(ProtocolError::UnexpectedEof);
    }
    Ok((s, end))
}

/// C2S `chat_command`（0x07）：单个命令字符串（不含前导 `/`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatCommand {
    pub command: String,
}

impl ChatCommand {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        encode_string(&self.command, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (command, used) = decode_bounded_string(buf, MAX_CHAT_COMMAND_CHARS)?;
        Ok((Self { command }, used))
    }
}

/// `chat_command` 打成完整线包（供测试/机器人模拟客户端）。
pub fn encode_chat_command_packet(v: &ChatCommand, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_CHAT_COMMAND_C2S_ID, &body, out);
}

/// C2S `command_suggestion`（0x0F）：事务 ID + 到光标为止的全部文本（含 `/`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSuggestionRequest {
    pub transaction_id: i32,
    pub text: String,
}

impl CommandSuggestionRequest {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.transaction_id, out);
        encode_string(&self.text, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (transaction_id, n) = read_varint(buf)?;
        let (text, m) = decode_bounded_string(&buf[n..], MAX_SUGGESTION_TEXT_CHARS)?;
        Ok((
            Self {
                transaction_id,
                text,
            },
            n + m,
        ))
    }
}

/// `command_suggestion` 打成完整线包（供测试/机器人模拟客户端）。
pub fn encode_command_suggestion_request_packet(v: &CommandSuggestionRequest, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_COMMAND_SUGGESTION_C2S_ID, &body, out);
}

/// S2C 补全候选条目：文本 + 可选纯文本 tooltip（无样式 StringTag）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSuggestionMatch {
    pub suggestion: String,
    pub tooltip: Option<String>,
}

impl CommandSuggestionMatch {
    pub fn new(suggestion: impl Into<String>) -> Self {
        Self {
            suggestion: suggestion.into(),
            tooltip: None,
        }
    }

    pub fn with_tooltip(suggestion: impl Into<String>, tooltip: impl Into<String>) -> Self {
        Self {
            suggestion: suggestion.into(),
            tooltip: Some(tooltip.into()),
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>) {
        encode_string(&self.suggestion, out);
        match &self.tooltip {
            Some(text) => {
                write_bool(true, out);
                // 纯文本 component：无名 StringTag（与 SystemChat 同写器）。
                out.push(crate::packets::nbt::TAG_STRING);
                crate::packets::nbt::NbtTag::String(text.clone()).write_payload(out);
            }
            None => write_bool(false, out),
        }
    }

    fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (suggestion, mut off) = decode_bounded_string(buf, MAX_CHAT_COMMAND_CHARS)?;
        let (has_tooltip, n) = read_bool(&buf[off..])?;
        off += n;
        let tooltip = if has_tooltip {
            if buf[off..].first() != Some(&crate::packets::nbt::TAG_STRING) {
                return Err(ProtocolError::UnexpectedEof);
            }
            match crate::packets::nbt::read_nbt_payload(
                crate::packets::nbt::TAG_STRING,
                &buf[off + 1..],
            ) {
                Ok((crate::packets::nbt::NbtTag::String(text), m)) => {
                    off += 1 + m;
                    Some(text)
                }
                _ => return Err(ProtocolError::UnexpectedEof),
            }
        } else {
            None
        };
        Ok((
            Self {
                suggestion,
                tooltip,
            },
            off,
        ))
    }
}

/// S2C `command_suggestions`（0x0F）：事务 ID + 替换范围 + 候选数组。
///
/// `start`/`length` 是原文本（含前导 `/`）中待替换段的字节偏移/字节长
/// （ASCII 命令文本与字符下标同值；Pumpkin `handle_command_suggestion`
/// 同样以字节偏移计算，见文件头）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSuggestions {
    pub transaction_id: i32,
    pub start: i32,
    pub length: i32,
    pub matches: Vec<CommandSuggestionMatch>,
}

impl CommandSuggestions {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.transaction_id, out);
        write_varint(self.start, out);
        write_varint(self.length, out);
        write_varint(self.matches.len() as i32, out);
        for m in &self.matches {
            m.encode_body(out);
        }
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (transaction_id, n) = read_varint(buf)?;
        let (start, m) = read_varint(&buf[n..])?;
        let (length, k) = read_varint(&buf[n + m..])?;
        if start < 0 || length < 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut off = n + m + k;
        let (count, n2) = read_varint(&buf[off..])?;
        off += n2;
        if count < 0 || count as usize > MAX_SUGGESTION_MATCHES {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut matches = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let (entry, used) = CommandSuggestionMatch::decode_body(&buf[off..])?;
            off += used;
            matches.push(entry);
        }
        Ok((
            Self {
                transaction_id,
                start,
                length,
                matches,
            },
            off,
        ))
    }
}

/// `command_suggestions` 打成完整线包（供服务端/测试模拟服务端）。
pub fn encode_command_suggestions_packet(v: &CommandSuggestions, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_COMMAND_SUGGESTIONS_S2C_ID, &body, out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::codec::decode_packet_id;

    #[test]
    fn ids_match_generated_table_and_literals() {
        assert_eq!(
            (
                PLAY_CHAT_COMMAND_C2S_ID,
                PLAY_COMMAND_SUGGESTION_C2S_ID,
                PLAY_COMMAND_SUGGESTIONS_S2C_ID
            ),
            (7, 15, 15)
        );
        assert_eq!(PLAY_CHAT_COMMAND_C2S_ID, 0x07);
        assert_eq!(
            mc_registry::packet_id_in("serverbound.play", "chat_command"),
            Some(7)
        );
        assert_eq!(
            mc_registry::packet_id_in("serverbound.play", "command_suggestion"),
            Some(15)
        );
        assert_eq!(
            mc_registry::packet_id_in("clientbound.play", "command_suggestions"),
            Some(15)
        );
    }

    #[test]
    fn chat_command_body_is_byte_exact() {
        // String "gamemode creative"：0x11(17) + ascii。
        let mut body = Vec::new();
        ChatCommand {
            command: "gamemode creative".into(),
        }
        .encode_body(&mut body);
        assert_eq!(body.len(), 18);
        assert_eq!(body[0], 17);
        assert_eq!(&body[1..], b"gamemode creative");
        let (got, used) = ChatCommand::decode_body(&body).unwrap();
        assert_eq!(got.command, "gamemode creative");
        assert_eq!(used, body.len());
        // 空串合法解码（执行层再判空命令报错，不在 codec 层猜语义）。
        let mut empty = Vec::new();
        ChatCommand {
            command: String::new(),
        }
        .encode_body(&mut empty);
        assert_eq!(empty, vec![0x00]);
        assert_eq!(ChatCommand::decode_body(&empty).unwrap().0.command, "");
        // framed 包号 0x07。
        let mut pkt = Vec::new();
        encode_chat_command_packet(
            &ChatCommand {
                command: "help".into(),
            },
            &mut pkt,
        );
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_CHAT_COMMAND_C2S_ID);
        assert_eq!(
            ChatCommand::decode_body(&pkt[n + m..]).unwrap().0.command,
            "help"
        );
    }

    #[test]
    fn suggestion_request_body_is_byte_exact() {
        // VarInt(42) + String(11) "/gamemode c"。
        let v = CommandSuggestionRequest {
            transaction_id: 42,
            text: "/gamemode c".into(),
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body[0], 42);
        assert_eq!(body[1], 11);
        assert_eq!(&body[2..], b"/gamemode c");
        let (got, used) = CommandSuggestionRequest::decode_body(&body).unwrap();
        assert_eq!(got, v);
        assert_eq!(used, body.len());
        let mut pkt = Vec::new();
        encode_command_suggestion_request_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_COMMAND_SUGGESTION_C2S_ID);
        assert_eq!(
            CommandSuggestionRequest::decode_body(&pkt[n + m..])
                .unwrap()
                .0,
            v
        );
    }

    #[test]
    fn suggestions_response_body_is_byte_exact() {
        // id=42 start=10 len=1, 1 条 "creative" 无 tooltip：
        // 2A 0A 01 01 08 'creative' 00。
        let v = CommandSuggestions {
            transaction_id: 42,
            start: 10,
            length: 1,
            matches: vec![CommandSuggestionMatch::new("creative")],
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(
            body,
            vec![42, 10, 1, 1, 8, b'c', b'r', b'e', b'a', b't', b'i', b'v', b'e', 0]
        );
        let (got, used) = CommandSuggestions::decode_body(&body).unwrap();
        assert_eq!(got, v);
        assert_eq!(used, body.len());
        // 带 tooltip：bool 01 + StringTag(08 + u16be len + utf8)。
        let w = CommandSuggestions {
            transaction_id: 7,
            start: 1,
            length: 2,
            matches: vec![
                CommandSuggestionMatch::with_tooltip("gamemode", "切换模式"),
                CommandSuggestionMatch::new("gamerule"),
            ],
        };
        let mut wb = Vec::new();
        w.encode_body(&mut wb);
        let (got, used) = CommandSuggestions::decode_body(&wb).unwrap();
        assert_eq!(got, w);
        assert_eq!(used, wb.len());
        assert_eq!(got.matches[0].tooltip.as_deref(), Some("切换模式"));
        assert_eq!(got.matches[1].tooltip, None);
        // 空候选合法（未知命令补全回空表，客户端自理）。
        let e = CommandSuggestions {
            transaction_id: 1,
            start: 0,
            length: 0,
            matches: vec![],
        };
        let mut eb = Vec::new();
        e.encode_body(&mut eb);
        assert_eq!(eb, vec![1, 0, 0, 0]);
        assert_eq!(CommandSuggestions::decode_body(&eb).unwrap().0, e);
        // framed 包号 0x0F。
        let mut pkt = Vec::new();
        encode_command_suggestions_packet(&w, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_COMMAND_SUGGESTIONS_S2C_ID);
        assert_eq!(CommandSuggestions::decode_body(&pkt[n + m..]).unwrap().0, w);
    }

    #[test]
    fn malformed_bodies_are_rejected() {
        // chat_command：截断 / 负长 / 超限 / 非 UTF-8。
        assert!(ChatCommand::decode_body(&[]).is_err());
        assert!(ChatCommand::decode_body(&[0x05, b'a']).is_err());
        let mut neg = Vec::new();
        write_varint(-1, &mut neg);
        assert!(ChatCommand::decode_body(&neg).is_err());
        let mut huge = Vec::new();
        write_varint(MAX_CHAT_COMMAND_CHARS as i32 * 3 + 4, &mut huge);
        huge.extend_from_slice(b"abc");
        assert!(ChatCommand::decode_body(&huge).is_err());
        assert!(
            ChatCommand::decode_body(&[0x01, 0xFF]).is_err(),
            "invalid utf-8 must reject"
        );
        // suggestion request：缺文本 / 截断逐字节。
        let req = CommandSuggestionRequest {
            transaction_id: 42,
            text: "/gamemode c".into(),
        };
        let mut rb = Vec::new();
        req.encode_body(&mut rb);
        for cut in 0..rb.len() {
            assert!(
                CommandSuggestionRequest::decode_body(&rb[..cut]).is_err(),
                "cut {cut}"
            );
        }
        // suggestions：负 start/length、负数/超限候选数、tooltip bool 非 0/1、
        // tooltip 非 StringTag、逐字节截断。
        let v = CommandSuggestions {
            transaction_id: 42,
            start: 10,
            length: 1,
            matches: vec![CommandSuggestionMatch::with_tooltip("creative", "创造")],
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        for cut in 0..body.len() {
            assert!(
                CommandSuggestions::decode_body(&body[..cut]).is_err(),
                "cut {cut}"
            );
        }
        let mut bad_start = Vec::new();
        write_varint(1, &mut bad_start);
        write_varint(-1, &mut bad_start);
        write_varint(0, &mut bad_start);
        write_varint(0, &mut bad_start);
        assert!(CommandSuggestions::decode_body(&bad_start).is_err());
        let mut bad_count = Vec::new();
        write_varint(1, &mut bad_count);
        write_varint(0, &mut bad_count);
        write_varint(0, &mut bad_count);
        write_varint(MAX_SUGGESTION_MATCHES as i32 + 1, &mut bad_count);
        assert!(CommandSuggestions::decode_body(&bad_count).is_err());
        let mut neg_count = Vec::new();
        write_varint(1, &mut neg_count);
        write_varint(0, &mut neg_count);
        write_varint(0, &mut neg_count);
        write_varint(-1, &mut neg_count);
        assert!(CommandSuggestions::decode_body(&neg_count).is_err());
        // tooltip bool = 0x02 拒绝（find 其位置：count 后 string + bool）。
        let mut bad_bool = body.clone();
        // "creative" 串长前缀之后的首字节 bool：定位 ascii 串尾。
        let pos = bad_bool.windows(8).position(|w| w == b"creative").unwrap() + 8;
        bad_bool[pos] = 0x02;
        assert!(CommandSuggestions::decode_body(&bad_bool).is_err());
        // tooltip component 非 StringTag（改成 compound tag 头 0x0A）拒绝。
        let mut bad_tag = body.clone();
        bad_tag[pos + 1] = 0x0A;
        assert!(CommandSuggestions::decode_body(&bad_tag).is_err());
    }
}
