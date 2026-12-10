//! play_info: P81 玩家列表 Tab（只兼容 26.3/777）。
//!
//! 口径（三方确认，以 Pumpkin 源码为准）：
//! - 包号：本仓库 `data/777/packets.json`（`clientbound.play/player_info_update` = 71
//!   = `0x47`，`player_info_remove` = 70 = `0x46`）；Pumpkin 生成表
//!   `pumpkin-data/.../packet.rs`（`PLAYER_INFO_UPDATE = PacketId(71)`，
//!   与我们 jar 包号一致）+ wiki 777 Play 表同值。ID 由 `mc-registry` 生成表
//!   编译期派生，不手写字节。
//! - 包体（Pumpkin `player_info_update.rs::CPlayerInfoUpdate::write_packet_data` 全文真值，
//!   只读参照、未提交进仓库）：`u8 actions` bitmask + 玩家列表（先 VarInt 人数，
//!   每人先 16 字节 uuid，再按 bitmask 位顺序写字段）。
//! - Flags：`0x01 ADD_PLAYER`（name String + properties 列表 `[name/value/optional signature]`）/
//!   `0x02 INITIALIZE_CHAT`（optional{session uuid+i64+key+sig}）/ `0x04 UPDATE_GAME_MODE`（VarInt）/
//!   `0x08 UPDATE_LISTED`（bool）/ `0x10 UPDATE_LATENCY`（VarInt）/ `0x20 UPDATE_DISPLAY_NAME`
//!   （optional TextComponent）/ `0x40 UPDATE_LIST_PRIORITY`（VarInt）/ `0x80 UPDATE_HAT`（bool）。
//! - P81 实现四分支：ADD_PLAYER（properties 编解码先行，值可空）+ UPDATE_GAME_MODE +
//!   UPDATE_LISTED + UPDATE_LATENCY。P99 追加三分支（字段顺序在 LATENCY 之后，
//!   按 bit 升序）：UPDATE_DISPLAY_NAME（optional 纯文本 TextComponent）/
//!   UPDATE_LIST_PRIORITY（VarInt）/ UPDATE_HAT（bool）。`0x02 INITIALIZE_CHAT`
//!   及保留位一旦出现仍整包拒绝（session 签名链字段形状未实现，跳不过，
//!   报错不断流错位，沿用本库口径）；`0x00`（空更新，只有 uuid）合法通过。
//! - 移除包 `player_info_remove`（0x46）：Pumpkin 有 `player_remove` 对照实现；
//!   包体 = VarInt 人数 + 每人 16 字节 uuid（与 `RemoveEntities` 的 VarInt 数组不同，
//!   不要混）。
//! - 残留：INITIALIZE_CHAT（要 session 密钥体系）不做；皮肤 properties 签名链
//!   （Mojang 会话，本服离线无真皮肤来源）不做，只发空列表、不编造签名。

use crate::packets::codec::{
    decode_string, encode_packet, encode_string, read_bool, write_bool,
};
use crate::{read_varint, write_varint, ProtocolError};
use uuid::Uuid;

/// S2C Player Info Update：`player_info_update`（777 clientbound play = 71 = 0x47）。
pub const PLAY_PLAYER_INFO_UPDATE_S2C_ID: i32 =
    super::packet_id("clientbound.play", "player_info_update");
/// S2C Player Info Remove：`player_info_remove`（777 clientbound play = 70 = 0x46）。
pub const PLAY_PLAYER_INFO_REMOVE_S2C_ID: i32 =
    super::packet_id("clientbound.play", "player_info_remove");

/// `0x01 ADD_PLAYER`：name String + properties 列表。
pub const PLAYER_INFO_ADD_PLAYER: u8 = 0x01;
/// `0x02 INITIALIZE_CHAT`：本任务不支持（出现即整包拒绝）。
pub const PLAYER_INFO_INITIALIZE_CHAT: u8 = 0x02;
/// `0x04 UPDATE_GAME_MODE`：VarInt（0 生存 / 1 创造，与存档码同值）。
pub const PLAYER_INFO_UPDATE_GAME_MODE: u8 = 0x04;
/// `0x08 UPDATE_LISTED`：bool（是否在 Tab 列表显示）。
pub const PLAYER_INFO_UPDATE_LISTED: u8 = 0x08;
/// `0x10 UPDATE_LATENCY`：VarInt（毫秒）。
pub const PLAYER_INFO_UPDATE_LATENCY: u8 = 0x10;
/// `0x20 UPDATE_DISPLAY_NAME`：optional 纯文本 TextComponent（bool + 无名 StringTag）。
pub const PLAYER_INFO_UPDATE_DISPLAY_NAME: u8 = 0x20;
/// `0x40 UPDATE_LIST_PRIORITY`：VarInt（Tab 排序优先级，值越小越靠前）。
pub const PLAYER_INFO_UPDATE_LIST_PRIORITY: u8 = 0x40;
/// `0x80 UPDATE_HAT`：bool（是否戴帽[头槽穿戴]）。
pub const PLAYER_INFO_UPDATE_HAT: u8 = 0x80;

/// 支持的位掩码子集（七分支；INITIALIZE_CHAT/保留位出现即拒绝）。
pub const PLAYER_INFO_SUPPORTED_ACTIONS: u8 = PLAYER_INFO_ADD_PLAYER
    | PLAYER_INFO_UPDATE_GAME_MODE
    | PLAYER_INFO_UPDATE_LISTED
    | PLAYER_INFO_UPDATE_LATENCY
    | PLAYER_INFO_UPDATE_DISPLAY_NAME
    | PLAYER_INFO_UPDATE_LIST_PRIORITY
    | PLAYER_INFO_UPDATE_HAT;

/// Join 发的新人条目掩码：ADD + GAME_MODE + LISTED + LATENCY（= 0x1D）。
/// P99 的 DISPLAY/PRIORITY/HAT 不在此包，ADD 之后单独发 extras 包（见下）。
pub const PLAYER_INFO_ACTIONS_JOIN: u8 = PLAYER_INFO_ADD_PLAYER
    | PLAYER_INFO_UPDATE_GAME_MODE
    | PLAYER_INFO_UPDATE_LISTED
    | PLAYER_INFO_UPDATE_LATENCY;
/// Join 补发掩码：DISPLAY_NAME + LIST_PRIORITY + HAT（= 0xE0），ADD_PLAYER 之后发。
pub const PLAYER_INFO_ACTIONS_EXTRAS: u8 = PLAYER_INFO_UPDATE_DISPLAY_NAME
    | PLAYER_INFO_UPDATE_LIST_PRIORITY
    | PLAYER_INFO_UPDATE_HAT;
/// 心跳刷新的延迟掩码：LATENCY（= 0x10）。
pub const PLAYER_INFO_ACTIONS_LATENCY: u8 = PLAYER_INFO_UPDATE_LATENCY;

/// 玩家属性项（ADD_PLAYER 的 properties 列表元素；皮肤签名链不做，只走空列表，
/// 编解码先行供后续接签名）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerProperty {
    pub name: String,
    pub value: String,
    pub signature: Option<String>,
}

impl PlayerProperty {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        encode_string(&self.name, out);
        encode_string(&self.value, out);
        match &self.signature {
            Some(sig) => {
                write_bool(true, out);
                encode_string(sig, out);
            }
            None => write_bool(false, out),
        }
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (name, n) = decode_string(&buf[off..])?;
        off += n;
        let (value, n) = decode_string(&buf[off..])?;
        off += n;
        let (has_sig, n) = read_bool(&buf[off..]).map_err(|_| ProtocolError::UnexpectedEof)?;
        off += n;
        let signature = if has_sig {
            let (sig, n) = decode_string(&buf[off..])?;
            off += n;
            Some(sig)
        } else {
            None
        };
        Ok((Self { name, value, signature }, off))
    }
}

/// 玩家条目：uuid + 按 actions 位顺序排列的可选字段。
///
/// 编码时位与字段必须配套（位 set 而字段为 None 时写该字段默认值，
/// 便于调用方拼包；解码时位 set 则字段为 Some，否则为 None）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerInfoEntry {
    pub uuid: Uuid,
    /// ADD_PLAYER（0x01）：显示名。
    pub name: Option<String>,
    /// ADD_PLAYER（0x01）：属性列表（本服只发空列表）。
    pub properties: Vec<PlayerProperty>,
    /// UPDATE_GAME_MODE（0x04）：0 生存 / 1 创造。
    pub gamemode: Option<i32>,
    /// UPDATE_LISTED（0x08）。
    pub listed: Option<bool>,
    /// UPDATE_LATENCY（0x10）：毫秒。
    pub latency: Option<i32>,
    /// UPDATE_DISPLAY_NAME（0x20）：optional 纯文本；位 set 且组件缺席时为 None
    /// （只能靠 actions 位区分「未设置」与「设为无」，生产发送方恒发纯文本）。
    pub display_name: Option<String>,
    /// UPDATE_LIST_PRIORITY（0x40）：Tab 排序优先级（VarInt）。
    pub priority: Option<i32>,
    /// UPDATE_HAT（0x80）：头槽是否穿戴（Tab 帽子图标）。
    pub hat: Option<bool>,
}

impl PlayerInfoEntry {
    /// Join 用的完整条目（ADD+GAME_MODE+LISTED+LATENCY 四分支全带）。
    pub fn full(name: String, uuid: Uuid, gamemode: i32, listed: bool, latency: i32) -> Self {
        Self {
            uuid,
            name: Some(name),
            properties: Vec::new(),
            gamemode: Some(gamemode),
            listed: Some(listed),
            latency: Some(latency),
            display_name: None,
            priority: None,
            hat: None,
        }
    }

    /// Join 补发条目（DISPLAY_NAME+PRIORITY+HAT 三分支全带，ADD_PLAYER 之后发）。
    pub fn extras(display_name: String, uuid: Uuid, priority: i32, hat: bool) -> Self {
        Self {
            uuid,
            name: None,
            properties: Vec::new(),
            gamemode: None,
            listed: None,
            latency: None,
            display_name: Some(display_name),
            priority: Some(priority),
            hat: Some(hat),
        }
    }

    /// 心跳刷新用的延迟条目（只带 LATENCY）。
    pub fn latency_only(uuid: Uuid, latency: i32) -> Self {
        Self {
            uuid,
            name: None,
            properties: Vec::new(),
            gamemode: None,
            listed: None,
            latency: Some(latency),
            display_name: None,
            priority: None,
            hat: None,
        }
    }

    fn encode_with(&self, actions: u8, out: &mut Vec<u8>) {
        out.extend_from_slice(self.uuid.as_bytes());
        if actions & PLAYER_INFO_ADD_PLAYER != 0 {
            encode_string(self.name.as_deref().unwrap_or(""), out);
            write_varint(self.properties.len() as i32, out);
            for p in &self.properties {
                p.encode_body(out);
            }
        }
        if actions & PLAYER_INFO_UPDATE_GAME_MODE != 0 {
            write_varint(self.gamemode.unwrap_or(0), out);
        }
        if actions & PLAYER_INFO_UPDATE_LISTED != 0 {
            write_bool(self.listed.unwrap_or(false), out);
        }
        if actions & PLAYER_INFO_UPDATE_LATENCY != 0 {
            write_varint(self.latency.unwrap_or(0), out);
        }
        if actions & PLAYER_INFO_UPDATE_DISPLAY_NAME != 0 {
            encode_optional_component(&self.display_name, out);
        }
        if actions & PLAYER_INFO_UPDATE_LIST_PRIORITY != 0 {
            write_varint(self.priority.unwrap_or(0), out);
        }
        if actions & PLAYER_INFO_UPDATE_HAT != 0 {
            write_bool(self.hat.unwrap_or(false), out);
        }
    }

    fn decode_with(buf: &[u8], actions: u8) -> Result<(Self, usize), ProtocolError> {
        if buf.len() < 16 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut b = [0u8; 16];
        b.copy_from_slice(&buf[..16]);
        let uuid = Uuid::from_bytes(b);
        let mut off = 16;
        let mut entry = Self {
            uuid,
            name: None,
            properties: Vec::new(),
            gamemode: None,
            listed: None,
            latency: None,
            display_name: None,
            priority: None,
            hat: None,
        };
        if actions & PLAYER_INFO_ADD_PLAYER != 0 {
            let (name, n) = decode_string(&buf[off..])?;
            off += n;
            let (count, n) = read_varint(&buf[off..])?;
            off += n;
            if count < 0 {
                return Err(ProtocolError::UnexpectedEof);
            }
            for _ in 0..count {
                let (p, n) = PlayerProperty::decode_body(&buf[off..])?;
                off += n;
                entry.properties.push(p);
            }
            entry.name = Some(name);
        }
        if actions & PLAYER_INFO_UPDATE_GAME_MODE != 0 {
            let (mode, n) = read_varint(&buf[off..])?;
            off += n;
            entry.gamemode = Some(mode);
        }
        if actions & PLAYER_INFO_UPDATE_LISTED != 0 {
            let (listed, n) = read_bool(&buf[off..]).map_err(|_| ProtocolError::UnexpectedEof)?;
            off += n;
            entry.listed = Some(listed);
        }
        if actions & PLAYER_INFO_UPDATE_LATENCY != 0 {
            let (latency, n) = read_varint(&buf[off..])?;
            off += n;
            entry.latency = Some(latency);
        }
        if actions & PLAYER_INFO_UPDATE_DISPLAY_NAME != 0 {
            let (text, n) = decode_optional_component(&buf[off..])?;
            off += n;
            entry.display_name = text;
        }
        if actions & PLAYER_INFO_UPDATE_LIST_PRIORITY != 0 {
            let (priority, n) = read_varint(&buf[off..])?;
            off += n;
            entry.priority = Some(priority);
        }
        if actions & PLAYER_INFO_UPDATE_HAT != 0 {
            let (hat, n) = read_bool(&buf[off..]).map_err(|_| ProtocolError::UnexpectedEof)?;
            off += n;
            entry.hat = Some(hat);
        }
        Ok((entry, off))
    }
}

/// 纯文本 component 编码（无名 StringTag；与 TabList/SystemChat 同写器）。
fn encode_component(text: &str, out: &mut Vec<u8>) {
    out.push(crate::packets::nbt::TAG_STRING);
    crate::packets::nbt::NbtTag::String(text.to_string()).write_payload(out);
}

/// 纯文本 component 解码（非 StringTag 直接拒绝，不错位整条流）。
fn decode_component(buf: &[u8]) -> Result<(String, usize), ProtocolError> {
    if buf.first() != Some(&crate::packets::nbt::TAG_STRING) {
        return Err(ProtocolError::UnexpectedEof);
    }
    match crate::packets::nbt::read_nbt_payload(crate::packets::nbt::TAG_STRING, &buf[1..]) {
        Ok((crate::packets::nbt::NbtTag::String(text), n)) => Ok((text, 1 + n)),
        _ => Err(ProtocolError::UnexpectedEof),
    }
}

/// optional component（DISPLAY_NAME 形状：bool present + 纯文本；与记分板同口径）。
fn encode_optional_component(v: &Option<String>, out: &mut Vec<u8>) {
    match v {
        Some(text) => {
            write_bool(true, out);
            encode_component(text, out);
        }
        None => write_bool(false, out),
    }
}

fn decode_optional_component(buf: &[u8]) -> Result<(Option<String>, usize), ProtocolError> {
    let (present, mut off) = read_bool(buf).map_err(|_| ProtocolError::UnexpectedEof)?;
    if !present {
        return Ok((None, off));
    }
    let (text, n) = decode_component(&buf[off..])?;
    off += n;
    Ok((Some(text), off))
}

/// S2C PlayerInfoUpdate（0x47）：u8 actions + 玩家数组。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerInfoUpdate {
    pub actions: u8,
    pub players: Vec<PlayerInfoEntry>,
}

impl PlayerInfoUpdate {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        out.push(self.actions);
        write_varint(self.players.len() as i32, out);
        for p in &self.players {
            p.encode_with(self.actions, out);
        }
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        if buf.is_empty() {
            return Err(ProtocolError::UnexpectedEof);
        }
        let actions = buf[0];
        // 未实现的位（INITIALIZE_CHAT/保留位）字段形状未知，
        // 跳不过，整包拒绝（不错位整条流）。
        if actions & !PLAYER_INFO_SUPPORTED_ACTIONS != 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (count, mut off) = read_varint(&buf[1..])?;
        off += 1;
        if count < 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut players = Vec::new();
        for _ in 0..count {
            let (p, n) = PlayerInfoEntry::decode_with(&buf[off..], actions)?;
            off += n;
            players.push(p);
        }
        Ok((Self { actions, players }, off))
    }
}

/// PlayerInfoUpdate 打成完整线包（供服务端/测试模拟服务端）。
pub fn encode_player_info_update_packet(v: &PlayerInfoUpdate, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_PLAYER_INFO_UPDATE_S2C_ID, &body, out);
}

/// S2C PlayerInfoRemove（0x46）：VarInt 人数 + 每人 16 字节 uuid。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerInfoRemove {
    pub uuids: Vec<Uuid>,
}

impl PlayerInfoRemove {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.uuids.len() as i32, out);
        for u in &self.uuids {
            out.extend_from_slice(u.as_bytes());
        }
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (count, mut off) = read_varint(buf)?;
        if count < 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut uuids = Vec::new();
        for _ in 0..count {
            if buf.len() < off + 16 {
                return Err(ProtocolError::UnexpectedEof);
            }
            let mut b = [0u8; 16];
            b.copy_from_slice(&buf[off..off + 16]);
            off += 16;
            uuids.push(Uuid::from_bytes(b));
        }
        Ok((Self { uuids }, off))
    }
}

/// PlayerInfoRemove 打成完整线包。
pub fn encode_player_info_remove_packet(v: &PlayerInfoRemove, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_PLAYER_INFO_REMOVE_S2C_ID, &body, out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::codec::decode_packet_id;

    /// Steve 的稳定离线 UUID（与 `stable_offline_uuid("Steve")` 同值，包体真值锚点）。
    fn steve_uuid() -> Uuid {
        Uuid::parse_str("5627dd98-e6be-3c21-b8a8-e92344183641").unwrap()
    }

    #[test]
    fn player_info_ids_are_0x47_and_0x46() {
        assert_eq!(PLAY_PLAYER_INFO_UPDATE_S2C_ID, 71);
        assert_eq!(PLAY_PLAYER_INFO_UPDATE_S2C_ID, 0x47);
        assert_eq!(PLAY_PLAYER_INFO_REMOVE_S2C_ID, 70);
        assert_eq!(PLAY_PLAYER_INFO_REMOVE_S2C_ID, 0x46);
        assert_eq!(
            mc_registry::packet_id_in("clientbound.play", "player_info_update"),
            Some(71)
        );
        assert_eq!(
            mc_registry::packet_id_in("clientbound.play", "player_info_remove"),
            Some(70)
        );
    }

    #[test]
    fn join_body_is_byte_exact() {
        // 生产 Join 形状：actions=0x1D(ADD+MODE+LISTED+LATENCY) + 1 人 +
        // uuid(16) + name(VarInt 5 + "Steve") + 空 properties(00) +
        // gamemode 0(00) + listed true(01) + latency 50(0x32)。
        let v = PlayerInfoUpdate {
            actions: PLAYER_INFO_ACTIONS_JOIN,
            players: vec![PlayerInfoEntry::full("Steve".into(), steve_uuid(), 0, true, 50)],
        };
        assert_eq!(PLAYER_INFO_ACTIONS_JOIN, 0x1D);
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let mut want = vec![0x1D, 0x01];
        want.extend_from_slice(steve_uuid().as_bytes());
        want.extend_from_slice(&[0x05, b'S', b't', b'e', b'v', b'e', 0x00, 0x00, 0x01, 0x32]);
        assert_eq!(body, want);
        assert_eq!(body.len(), 28);
        // 解回逐字段一致，且包体被精确消费。
        let (got, used) = PlayerInfoUpdate::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got.actions, 0x1D);
        assert_eq!(got.players.len(), 1);
        let p = &got.players[0];
        assert_eq!(p.uuid, steve_uuid());
        assert_eq!(p.name.as_deref(), Some("Steve"));
        assert!(p.properties.is_empty());
        assert_eq!(p.gamemode, Some(0));
        assert_eq!(p.listed, Some(true));
        assert_eq!(p.latency, Some(50));
    }

    #[test]
    fn extras_body_is_byte_exact() {
        // P99 extras 包：actions=0xE0 + 1 人 + uuid(16) + display present(01) +
        // 纯文本 component(08 00 05 "Steve") + priority 2(02) + hat true(01)。
        let v = PlayerInfoUpdate {
            actions: PLAYER_INFO_ACTIONS_EXTRAS,
            players: vec![PlayerInfoEntry::extras("Steve".into(), steve_uuid(), 2, true)],
        };
        assert_eq!(PLAYER_INFO_ACTIONS_EXTRAS, 0xE0);
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let mut want = vec![0xE0, 0x01];
        want.extend_from_slice(steve_uuid().as_bytes());
        want.extend_from_slice(&[0x01, 0x08, 0x00, 0x05, b'S', b't', b'e', b'v', b'e', 0x02, 0x01]);
        assert_eq!(body, want);
        let (got, used) = PlayerInfoUpdate::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        assert_eq!(got.players[0].display_name.as_deref(), Some("Steve"));
        assert_eq!(got.players[0].priority, Some(2));
        assert_eq!(got.players[0].hat, Some(true));
    }

    #[test]
    fn player_info_roundtrip_branches_and_framed_packet() {
        let alex = Uuid::parse_str("36532b5e-c442-3dbb-a24c-c7e55d0f979a").unwrap();
        let cases = vec![
            // 延迟单分支（心跳刷新形状）。
            PlayerInfoUpdate {
                actions: PLAYER_INFO_ACTIONS_LATENCY,
                players: vec![PlayerInfoEntry::latency_only(alex, 50)],
            },
            // 空更新（只有 uuid）。
            PlayerInfoUpdate {
                actions: 0x00,
                players: vec![PlayerInfoEntry {
                    uuid: alex,
                    name: None,
                    properties: vec![],
                    gamemode: None,
                    listed: None,
                    latency: None,
                    display_name: None,
                    priority: None,
                    hat: None,
                }],
            },
            // P99 extras 单包（DISPLAY_NAME 纯文本 + PRIORITY + HAT）。
            PlayerInfoUpdate {
                actions: PLAYER_INFO_ACTIONS_EXTRAS,
                players: vec![PlayerInfoEntry::extras("Steve".into(), steve_uuid(), 2, true)],
            },
            // DISPLAY_NAME 位 set 但组件缺席（optional None）。
            PlayerInfoUpdate {
                actions: PLAYER_INFO_UPDATE_DISPLAY_NAME,
                players: vec![PlayerInfoEntry {
                    uuid: alex,
                    name: None,
                    properties: vec![],
                    gamemode: None,
                    listed: None,
                    latency: None,
                    display_name: None,
                    priority: None,
                    hat: None,
                }],
            },
            // 多人 + 带签名属性（后续皮肤链形状，编解码先行）。
            PlayerInfoUpdate {
                actions: PLAYER_INFO_ADD_PLAYER | PLAYER_INFO_UPDATE_LISTED,
                players: vec![
                    PlayerInfoEntry {
                        uuid: steve_uuid(),
                        name: Some("Steve".into()),
                        properties: vec![PlayerProperty {
                            name: "textures".into(),
                            value: "abc".into(),
                            signature: Some("sig".into()),
                        }],
                        gamemode: None,
                        listed: Some(false),
                        latency: None,
                        display_name: None,
                        priority: None,
                        hat: None,
                    },
                    PlayerInfoEntry {
                        uuid: alex,
                        name: Some("Alex".into()),
                        properties: vec![],
                        gamemode: None,
                        listed: Some(true),
                        latency: None,
                        display_name: None,
                        priority: None,
                        hat: None,
                    },
                ],
            },
            // 空玩家列表。
            PlayerInfoUpdate { actions: PLAYER_INFO_ACTIONS_LATENCY, players: vec![] },
        ];
        for v in cases {
            let mut body = Vec::new();
            v.encode_body(&mut body);
            let (got, used) = PlayerInfoUpdate::decode_body(&body).unwrap();
            assert_eq!(got, v);
            assert_eq!(used, body.len());
            let mut pkt = Vec::new();
            encode_player_info_update_packet(&v, &mut pkt);
            let (_, n) = read_varint(&pkt).unwrap();
            let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
            assert_eq!(id, PLAY_PLAYER_INFO_UPDATE_S2C_ID);
            let (decoded, _) = PlayerInfoUpdate::decode_body(&pkt[n + m..]).unwrap();
            assert_eq!(decoded, v);
        }
    }

    #[test]
    fn player_info_rejects_unsupported_bits_and_truncation() {
        let good = PlayerInfoUpdate {
            actions: PLAYER_INFO_ACTIONS_JOIN,
            players: vec![PlayerInfoEntry::full("Steve".into(), steve_uuid(), 1, true, 50)],
        };
        let mut body = Vec::new();
        good.encode_body(&mut body);
        assert!(PlayerInfoUpdate::decode_body(&[]).is_err());
        // 未实现位（INITIALIZE_CHAT 0x02 / 保留位）：含 0x02 的掩码整包拒绝（P99 后
        // DISPLAY/PRIORITY/HAT 已实现，不再在此列）。
        for bad in [0x02u8, 0x03, 0x1F, 0xFF] {
            let mut b = body.clone();
            b[0] = bad;
            assert!(
                PlayerInfoUpdate::decode_body(&b).is_err(),
                "actions {bad:#04x} must be rejected"
            );
        }
        // 位掩码本身合法但包体被截断：逐字节前缀全部拒绝（末字节除外，已在上式覆盖全长）。
        for cut in 1..body.len() {
            assert!(
                PlayerInfoUpdate::decode_body(&body[..cut]).is_err(),
                "truncated at {cut} must be rejected"
            );
        }
        // 非法 listed 值（0x02 不是 bool）。
        let mut bad_bool = body.clone();
        let listed_at = body.len() - 2;
        bad_bool[listed_at] = 0x02;
        assert!(PlayerInfoUpdate::decode_body(&bad_bool).is_err());
        // 负人数。
        let mut neg = vec![0x1D];
        write_varint(-1, &mut neg);
        assert!(PlayerInfoUpdate::decode_body(&neg).is_err());
    }

    #[test]
    fn player_info_remove_roundtrip_and_rejections() {
        let uuids = vec![steve_uuid(), Uuid::nil()];
        let v = PlayerInfoRemove { uuids: uuids.clone() };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        // count(1B) + 2×16B = 33B。
        assert_eq!(body.len(), 33);
        assert_eq!(body[0], 0x02);
        assert_eq!(&body[1..17], steve_uuid().as_bytes());
        let (got, used) = PlayerInfoRemove::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got.uuids, uuids);
        // 空列表 roundtrip。
        let empty = PlayerInfoRemove { uuids: vec![] };
        let mut eb = Vec::new();
        empty.encode_body(&mut eb);
        assert_eq!(eb, vec![0x00]);
        assert_eq!(PlayerInfoRemove::decode_body(&eb).unwrap().0, empty);
        // framed 包号 70。
        let mut pkt = Vec::new();
        encode_player_info_remove_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_PLAYER_INFO_REMOVE_S2C_ID);
        assert_eq!(PlayerInfoRemove::decode_body(&pkt[n + m..]).unwrap().0, v);
        // 截断/负数拒绝。
        assert!(PlayerInfoRemove::decode_body(&[]).is_err());
        assert!(PlayerInfoRemove::decode_body(&body[..32]).is_err());
        let mut neg = Vec::new();
        write_varint(-2, &mut neg);
        assert!(PlayerInfoRemove::decode_body(&neg).is_err());
    }
}
