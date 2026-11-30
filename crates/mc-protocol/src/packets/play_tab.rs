//! play_tab: TabList 头尾 + SetPlayerTeam 队伍（S2C，Play CB），只兼容 26.3/777。
//!
//! 口径（三方交叉确认，以 Pumpkin 源码为准，只读参照、未提交进仓库）：
//! - 包号：本仓库 `data/777/packets.json`（clientbound.play `tab_list` = 125 =
//!   `0x7D`，`set_player_team` = 111 = `0x6F`）；Pumpkin 生成表
//!   `pumpkin-data/.../packet.rs`（`TAB_LIST = PacketId(125)`，
//!   `SET_PLAYER_TEAM = PacketId(111)`，别名 `PLAYER_LIST_HEADER_AND_FOOTER`）
//!   + minecraft.wiki 777 Play 表同值。ID 由 `mc-registry` 生成表编译期派生，不手写字节。
//! - TabList（Pumpkin `tab_list.rs::CTabList`）：`header` TextComponent +
//!   `footer` TextComponent，26.3（>=1.20.3）走网络 NBT（`write_component` 即
//!   `encode_for_version`）；纯文本无样式时是 StringTag（`0x08 + u16be len + utf8`），
//!   与 SystemChat 同形（见 `play_chat.rs`），本模块复用同一写器。
//! - Teams（Pumpkin `set_player_team.rs::CSetPlayerTeam`，只实现 26.3 分支
//!   `version >= V_26_2`，低于此版本的老布局（legacy String bounded/display 在后、
//!   color i8 等）不做，出现即按未知 method/截断拒绝，不错位整条流）：
//!   `team_name` String + `method` i8 + 方法体：
//!   - Create(0)/Update(2)：`display_name` component + `player_prefix` component +
//!     `player_suffix` component + `nametag_visibility` VarInt + `collision_rule`
//!     VarInt + `has_color` bool + 可选 `color` VarInt + `friendly_flags` i8；
//!   - Create(0)/AddPlayers(3)/RemovePlayers(4)：VarInt 人数 + 每人 String（≤40 字符）；
//!   - Remove(1)：无附加字段（只有 team_name + method）。
//! - `nametag_visibility`（Pumpkin `nametag_visibility_to_id`）：
//!   `always`=0 / `never`=1 / `hideForOtherTeams`=2 / `hideForOwnTeam`=3；
//!   `collision_rule`（`collision_rule_to_id`）：`always`=0 / `never`=1 /
//!   `pushOtherTeams`=2 / `pushOwnTeam`=3；其它值解码拒绝（vanilla 只发 0..=3）。
//! - `color`（Pumpkin 26.2+ 分支 `color >= 0 && color != 21 → present`）：
//!   vanilla ChatFormatting 0..=20（0-15 颜色 + 16-20 格式），21 = reset = 缺席；
//!   `Some(0..=20)` 编码为 true+VarInt，其它（None/21/负数/越界）编码为 false；
//!   解码 true 后值须落在 0..=20，否则整包拒绝（Pumpkin 永远不会写 true+21）。
//! - 纯文本限定（沿用 SystemChat 口径）：display/prefix/suffix 只接受 StringTag，
//!   遇到 compound 等直接拒绝，避免错位整条流；带样式 component 由调用方以后扩展。
//! - team_name 上限 16 字符（vanilla `String(16)`；Pumpkin 老版本分支同 bound 16）；
//!   队员名每人上限 40 字符（Pumpkin `write_string_bounded(player, 40)`）；超限拒绝。
//! - 未知 method（非 0..=4，含负数）整包拒绝（形状未知，跳不过）；人数负数拒绝。
//!
//! 残留：队伍 `friendlyFlags` 位含义（vanilla bit0 allow-friendly-fire / bit1
//! see-friendly-invisibles）本服只透传 i8，不解释；INITIALIZE_CHAT 等 Tab 扩展位
//! 见 `play_info.rs`，与本包无关。

use crate::packets::codec::{decode_string, encode_packet, encode_string, read_bool, write_bool};
use crate::{read_varint, write_varint, ProtocolError};

/// S2C TabList 头尾：`tab_list`（777 clientbound play = 125 = 0x7D）。
pub const PLAY_TAB_LIST_S2C_ID: i32 = super::packet_id("clientbound.play", "tab_list");
/// S2C 队伍：`set_player_team`（777 clientbound play = 111 = 0x6F）。
pub const PLAY_SET_PLAYER_TEAM_S2C_ID: i32 =
    super::packet_id("clientbound.play", "set_player_team");

/// 队伍队员名上限（字符数；Pumpkin `write_string_bounded(player, 40)`）。
pub const TEAM_PLAYER_NAME_LIMIT: usize = 40;
/// 队伍名上限（字符数；vanilla `String(16)`，Pumpkin 老分支 bound 16）。
pub const TEAM_NAME_LIMIT: usize = 16;
/// 队伍颜色有效范围（vanilla ChatFormatting 0..=20；21 = reset = 缺席）。
pub const TEAM_COLOR_MAX: i32 = 20;

/// 队伍方法（Pumpkin `TeamMethod`，repr i8）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamMethod {
    Create = 0,
    Remove = 1,
    Update = 2,
    AddPlayers = 3,
    RemovePlayers = 4,
}

impl TeamMethod {
    fn decode(v: i8) -> Result<Self, ProtocolError> {
        match v {
            0 => Ok(Self::Create),
            1 => Ok(Self::Remove),
            2 => Ok(Self::Update),
            3 => Ok(Self::AddPlayers),
            4 => Ok(Self::RemovePlayers),
            _ => Err(ProtocolError::UnexpectedEof),
        }
    }

    /// Create/Update 需要 params 段。
    fn needs_params(self) -> bool {
        matches!(self, Self::Create | Self::Update)
    }

    /// Create/Add/Remove 需要队员名单段。
    fn needs_players(self) -> bool {
        matches!(self, Self::Create | Self::AddPlayers | Self::RemovePlayers)
    }
}

/// `nametag_visibility` 字符串 → 线上 VarInt（Pumpkin `nametag_visibility_to_id`）。
pub fn nametag_visibility_to_id(s: &str) -> Option<i32> {
    match s {
        "always" => Some(0),
        "never" => Some(1),
        "hideForOtherTeams" => Some(2),
        "hideForOwnTeam" => Some(3),
        _ => None,
    }
}

/// 线上 VarInt → `nametag_visibility` 字符串；未知值拒绝（vanilla 只发 0..=3）。
pub fn nametag_visibility_from_id(v: i32) -> Option<&'static str> {
    match v {
        0 => Some("always"),
        1 => Some("never"),
        2 => Some("hideForOtherTeams"),
        3 => Some("hideForOwnTeam"),
        _ => None,
    }
}

/// `collision_rule` 字符串 → 线上 VarInt（Pumpkin `collision_rule_to_id`）。
pub fn collision_rule_to_id(s: &str) -> Option<i32> {
    match s {
        "always" => Some(0),
        "never" => Some(1),
        "pushOtherTeams" => Some(2),
        "pushOwnTeam" => Some(3),
        _ => None,
    }
}

/// 线上 VarInt → `collision_rule` 字符串；未知值拒绝。
pub fn collision_rule_from_id(v: i32) -> Option<&'static str> {
    match v {
        0 => Some("always"),
        1 => Some("never"),
        2 => Some("pushOtherTeams"),
        3 => Some("pushOwnTeam"),
        _ => None,
    }
}

/// Create/Update 的队伍参数（26.3 线序：display + prefix + suffix +
/// nametag VarInt + collision VarInt + [bool + 可选 color VarInt] + friendly_flags i8）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamInfo {
    /// 队伍显示名（纯文本）。
    pub display_name: String,
    /// 成员名前缀（纯文本，Tab/头顶名装饰）。
    pub prefix: String,
    /// 成员名后缀（纯文本）。
    pub suffix: String,
    /// `always` / `never` / `hideForOtherTeams` / `hideForOwnTeam`。
    pub nametag_visibility: String,
    /// `always` / `never` / `pushOtherTeams` / `pushOwnTeam`。
    pub collision_rule: String,
    /// `None` = reset（缺席）；`Some(0..=20)` = ChatFormatting 颜色/格式。
    pub color: Option<i32>,
    /// 友好火力等位掩码（vanilla bit0 allow-friendly-fire /
    /// bit1 see-friendly-invisibles），本服只透传不解释。
    pub friendly_flags: i8,
}

impl TeamInfo {
    /// 默认队伍参数（全体队：无装饰、永见、可推、reset 色、无 flags）。
    pub fn plain(display_name: impl Into<String>) -> Self {
        Self {
            display_name: display_name.into(),
            prefix: String::new(),
            suffix: String::new(),
            nametag_visibility: "always".into(),
            collision_rule: "always".into(),
            color: None,
            friendly_flags: 0,
        }
    }

    /// color 是否线上 present（Pumpkin 口径：`>= 0 && != 21`）。
    fn color_present(&self) -> bool {
        matches!(self.color, Some(c) if c >= 0 && c <= TEAM_COLOR_MAX)
    }

    fn encode_body(&self, out: &mut Vec<u8>) {
        encode_component(&self.display_name, out);
        encode_component(&self.prefix, out);
        encode_component(&self.suffix, out);
        // 未知可见性字符串编码时按 `always`(0) 兜底（解码侧严格拒绝，保证
        // 服务端发出的永远是 vanilla 可解的；行为单测锁定此兜底）。
        write_varint(nametag_visibility_to_id(&self.nametag_visibility).unwrap_or(0), out);
        write_varint(collision_rule_to_id(&self.collision_rule).unwrap_or(0), out);
        if self.color_present() {
            write_bool(true, out);
            write_varint(self.color.unwrap_or(0), out);
        } else {
            write_bool(false, out);
        }
        out.push(self.friendly_flags as u8);
    }

    fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (display_name, n) = decode_component(&buf[off..])?;
        off += n;
        let (prefix, n) = decode_component(&buf[off..])?;
        off += n;
        let (suffix, n) = decode_component(&buf[off..])?;
        off += n;
        let (nametag, n) = read_varint(&buf[off..])?;
        off += n;
        let (collision, n) = read_varint(&buf[off..])?;
        off += n;
        let nametag_visibility = nametag_visibility_from_id(nametag)
            .ok_or(ProtocolError::UnexpectedEof)?
            .to_string();
        let collision_rule = collision_rule_from_id(collision)
            .ok_or(ProtocolError::UnexpectedEof)?
            .to_string();
        let (has_color, n) =
            read_bool(&buf[off..]).map_err(|_| ProtocolError::UnexpectedEof)?;
        off += n;
        let color = if has_color {
            let (c, n) = read_varint(&buf[off..])?;
            off += n;
            if !(0..=TEAM_COLOR_MAX).contains(&c) {
                return Err(ProtocolError::UnexpectedEof);
            }
            Some(c)
        } else {
            None
        };
        if buf.len() < off + 1 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let friendly_flags = buf[off] as i8;
        off += 1;
        Ok((
            Self {
                display_name,
                prefix,
                suffix,
                nametag_visibility,
                collision_rule,
                color,
                friendly_flags,
            },
            off,
        ))
    }
}

/// S2C TabList 头尾：两个纯文本 component（header + footer）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabList {
    pub header: String,
    pub footer: String,
}

impl TabList {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        encode_component(&self.header, out);
        encode_component(&self.footer, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (header, n) = decode_component(buf)?;
        let (footer, m) = decode_component(&buf[n..])?;
        Ok((Self { header, footer }, n + m))
    }
}

/// S2C SetPlayerTeam（0x6F）：team_name + method + 方法体。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerTeam {
    pub team_name: String,
    pub method: TeamMethod,
    /// Create/Update 时为 Some；其它方法为 None。
    pub info: Option<TeamInfo>,
    /// Create/Add/Remove 时的队员名单；Remove(1)/Update(2) 为空。
    pub players: Vec<String>,
}

impl PlayerTeam {
    /// Create 包（params + 初始队员名单，可空）。
    pub fn create(
        team_name: impl Into<String>,
        info: TeamInfo,
        players: Vec<String>,
    ) -> Self {
        Self { team_name: team_name.into(), method: TeamMethod::Create, info: Some(info), players }
    }

    /// Remove 包（只有队名）。
    pub fn remove(team_name: impl Into<String>) -> Self {
        Self { team_name: team_name.into(), method: TeamMethod::Remove, info: None, players: Vec::new() }
    }

    /// Update 包（只有 params）。
    pub fn update(team_name: impl Into<String>, info: TeamInfo) -> Self {
        Self { team_name: team_name.into(), method: TeamMethod::Update, info: Some(info), players: Vec::new() }
    }

    /// AddPlayers 包。
    pub fn add_players(team_name: impl Into<String>, players: Vec<String>) -> Self {
        Self { team_name: team_name.into(), method: TeamMethod::AddPlayers, info: None, players }
    }

    /// RemovePlayers 包。
    pub fn remove_players(team_name: impl Into<String>, players: Vec<String>) -> Self {
        Self { team_name: team_name.into(), method: TeamMethod::RemovePlayers, info: None, players }
    }

    pub fn encode_body(&self, out: &mut Vec<u8>) {
        encode_string(&self.team_name, out);
        out.push(self.method as u8);
        if self.method.needs_params() {
            // 调用方配套保证（Create/Update 必带 info）；缺失时写默认空参数，
            // 与 `play_info.rs` 的位/字段默认值口径一致（不断流、不 panic）。
            match &self.info {
                Some(info) => info.encode_body(out),
                None => TeamInfo::plain("").encode_body(out),
            }
        }
        if self.method.needs_players() {
            write_varint(self.players.len() as i32, out);
            for p in &self.players {
                encode_string(p, out);
            }
        }
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (team_name, mut off) = decode_string(buf)?;
        if team_name.chars().count() > TEAM_NAME_LIMIT {
            return Err(ProtocolError::UnexpectedEof);
        }
        if buf.len() < off + 1 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let method = TeamMethod::decode(buf[off] as i8)?;
        off += 1;
        let info = if method.needs_params() {
            let (info, n) = TeamInfo::decode_body(&buf[off..])?;
            off += n;
            Some(info)
        } else {
            None
        };
        let mut players = Vec::new();
        if method.needs_players() {
            let (count, n) = read_varint(&buf[off..])?;
            off += n;
            if count < 0 {
                return Err(ProtocolError::UnexpectedEof);
            }
            for _ in 0..count {
                let (p, n) = decode_string(&buf[off..])?;
                off += n;
                if p.chars().count() > TEAM_PLAYER_NAME_LIMIT {
                    return Err(ProtocolError::UnexpectedEof);
                }
                players.push(p);
            }
        }
        Ok((Self { team_name, method, info, players }, off))
    }
}

/// TabList 打成完整线包（供服务端/测试模拟服务端）。
pub fn encode_tab_list_packet(v: &TabList, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_TAB_LIST_S2C_ID, &body, out);
}

/// PlayerTeam 打成完整线包。
pub fn encode_player_team_packet(v: &PlayerTeam, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_SET_PLAYER_TEAM_S2C_ID, &body, out);
}

/// 纯文本 component 编码（无名 StringTag；与 SystemChat 同写器）。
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::codec::decode_packet_id;

    #[test]
    fn tab_and_team_ids_match_generated_table() {
        assert_eq!(PLAY_TAB_LIST_S2C_ID, 125);
        assert_eq!(PLAY_TAB_LIST_S2C_ID, 0x7D);
        assert_eq!(PLAY_SET_PLAYER_TEAM_S2C_ID, 111);
        assert_eq!(PLAY_SET_PLAYER_TEAM_S2C_ID, 0x6F);
        assert_eq!(mc_registry::packet_id_in("clientbound.play", "tab_list"), Some(125));
        assert_eq!(mc_registry::packet_id_in("clientbound.play", "set_player_team"), Some(111));
    }

    #[test]
    fn tab_list_body_is_byte_exact() {
        // header "Hi" + footer ""：08 00 02 'H' 'i' + 08 00 00，共 8B。
        let mut body = Vec::new();
        TabList { header: "Hi".into(), footer: String::new() }.encode_body(&mut body);
        assert_eq!(body, vec![0x08, 0x00, 0x02, b'H', b'i', 0x08, 0x00, 0x00]);
        assert_eq!(body.len(), 8);
        let (got, used) = TabList::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got.header, "Hi");
        assert_eq!(got.footer, "");
        // 中文 roundtrip。
        let v = TabList { header: "欢迎".into(), footer: "在线 2".into() };
        let mut b = Vec::new();
        v.encode_body(&mut b);
        let (got, used) = TabList::decode_body(&b).unwrap();
        assert_eq!(used, b.len());
        assert_eq!(got, v);
        // framed 包号 125。
        let mut pkt = Vec::new();
        encode_tab_list_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_TAB_LIST_S2C_ID);
        assert_eq!(TabList::decode_body(&pkt[n + m..]).unwrap().0, v);
    }

    #[test]
    fn tab_list_rejects_non_string_component_and_truncation() {
        // compound 头拒绝。
        assert!(TabList::decode_body(&[0x0A, 0x00]).is_err());
        assert!(TabList::decode_body(&[]).is_err());
        let mut full = Vec::new();
        TabList { header: "AB".into(), footer: "CD".into() }.encode_body(&mut full);
        // 逐字节前缀全部拒绝（末字节除外，已在上式覆盖全长）。
        for cut in 1..full.len() {
            assert!(TabList::decode_body(&full[..cut]).is_err(), "cut at {cut} must fail");
        }
        // 非法 bool 不影响本包（无 bool 字段），但缺 footer 拒绝。
        assert!(TabList::decode_body(&full[..6]).is_err());
    }

    #[test]
    fn team_create_body_is_byte_exact() {
        // team "all" + Create(0) + 默认空 params（display/prefix/suffix 空串、
        // nametag 0/always、collision 0/always、无色、flags 0）+ 队员 ["Steve"]。
        let v = PlayerTeam::create("all", TeamInfo::plain(""), vec!["Steve".into()]);
        assert_eq!(v.team_name, "all");
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let mut want = vec![0x03, b'a', b'l', b'l', 0x00];
        want.extend_from_slice(&[0x08, 0x00, 0x00]); // display ""
        want.extend_from_slice(&[0x08, 0x00, 0x00]); // prefix ""
        want.extend_from_slice(&[0x08, 0x00, 0x00]); // suffix ""
        want.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]); // nametag 0 + collision 0 + has_color false + flags 0
        want.extend_from_slice(&[0x01, 0x05, b'S', b't', b'e', b'v', b'e']); // 1 人 + "Steve"
        assert_eq!(body, want);
        let (got, used) = PlayerTeam::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got.method, TeamMethod::Create);
        assert_eq!(got.team_name, "all");
        let info = got.info.unwrap();
        assert_eq!(info.nametag_visibility, "always");
        assert_eq!(info.collision_rule, "always");
        assert_eq!(info.color, None);
        assert_eq!(info.friendly_flags, 0);
        assert_eq!(got.players, vec!["Steve".to_string()]);
    }

    #[test]
    fn team_color_and_visibility_roundtrip() {
        // 有色（red=12）+ 非默认可见性/碰撞 + flags：逐字节可解回。
        let info = TeamInfo {
            display_name: "Red".into(),
            prefix: "[".into(),
            suffix: "]".into(),
            nametag_visibility: "hideForOtherTeams".into(),
            collision_rule: "pushOwnTeam".into(),
            color: Some(12),
            friendly_flags: 3,
        };
        let v = PlayerTeam::update("red", info.clone());
        let mut body = Vec::new();
        v.encode_body(&mut body);
        // nametag hideForOtherTeams=2、collision pushOwnTeam=3、true+12、flags 3 落在固定偏移。
        let (got, used) = PlayerTeam::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        let back = got.info.unwrap();
        assert_eq!(back, info);
        // Mapper 全覆盖。
        for (s, id) in [("always", 0), ("never", 1), ("hideForOtherTeams", 2), ("hideForOwnTeam", 3)] {
            assert_eq!(nametag_visibility_to_id(s), Some(id));
            assert_eq!(nametag_visibility_from_id(id), Some(s));
        }
        for (s, id) in [("always", 0), ("never", 1), ("pushOtherTeams", 2), ("pushOwnTeam", 3)] {
            assert_eq!(collision_rule_to_id(s), Some(id));
            assert_eq!(collision_rule_from_id(id), Some(s));
        }
        assert_eq!(nametag_visibility_to_id("sometimes"), None);
        assert_eq!(collision_rule_from_id(9), None);
        // 无效 color 编码时按缺席写 false（不断流；单测锁定兜底）。
        let mut b = Vec::new();
        TeamInfo { color: Some(21), ..TeamInfo::plain("") }.encode_body(&mut b);
        let (back, _) = TeamInfo::decode_body(&b).unwrap();
        assert_eq!(back.color, None);
    }

    #[test]
    fn team_all_methods_roundtrip_and_framed() {
        let info = TeamInfo::plain("T");
        let cases = vec![
            PlayerTeam::create("a", info.clone(), vec![]),
            PlayerTeam::create("b", info.clone(), vec!["x".into(), "y".into()]),
            PlayerTeam::remove("gone"),
            PlayerTeam::update("u", info.clone()),
            PlayerTeam::add_players("a", vec!["z".into()]),
            PlayerTeam::remove_players("a", vec![]),
        ];
        for v in cases {
            let mut body = Vec::new();
            v.encode_body(&mut body);
            let (got, used) = PlayerTeam::decode_body(&body).unwrap();
            assert_eq!(got, v);
            assert_eq!(used, body.len());
            let mut pkt = Vec::new();
            encode_player_team_packet(&v, &mut pkt);
            let (_, n) = read_varint(&pkt).unwrap();
            let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
            assert_eq!(id, PLAY_SET_PLAYER_TEAM_S2C_ID);
            assert_eq!(PlayerTeam::decode_body(&pkt[n + m..]).unwrap().0, v);
        }
    }

    #[test]
    fn team_rejects_unknown_method_and_truncation_and_limits() {
        let good = PlayerTeam::create("all", TeamInfo::plain("T"), vec!["Steve".into()]);
        let mut body = Vec::new();
        good.encode_body(&mut body);
        // method 字节位置 = team_name 段之后（"all" → 1 + 3 = 4）。
        assert_eq!(body[4], 0x00);
        // 未知 method（5/-1/127）整包拒绝。
        for bad in [5i8, -1, 100, 127] {
            let mut b = body.clone();
            b[4] = bad as u8;
            assert!(PlayerTeam::decode_body(&b).is_err(), "method {bad} must be rejected");
        }
        // 逐字节前缀全部拒绝。
        for cut in 1..body.len() {
            assert!(PlayerTeam::decode_body(&body[..cut]).is_err(), "cut at {cut} must fail");
        }
        assert!(PlayerTeam::decode_body(&[]).is_err());
        // team_name 超 16 字符拒绝（17 个 'a'）。
        let mut over = Vec::new();
        PlayerTeam::create("a".repeat(17), TeamInfo::plain(""), vec![]).encode_body(&mut over);
        assert!(PlayerTeam::decode_body(&over).is_err());
        // 16 字符边界合法。
        let mut edge = Vec::new();
        PlayerTeam::remove("a".repeat(16)).encode_body(&mut edge);
        assert!(PlayerTeam::decode_body(&edge).is_ok());
        // 队员名超 40 字符拒绝。
        let mut over_p = Vec::new();
        PlayerTeam::add_players("t", vec!["p".repeat(41)]).encode_body(&mut over_p);
        assert!(PlayerTeam::decode_body(&over_p).is_err());
        // 人数负数拒绝。
        let mut neg = Vec::new();
        encode_string("t", &mut neg);
        neg.push(3); // AddPlayers
        write_varint(-1, &mut neg);
        assert!(PlayerTeam::decode_body(&neg).is_err());
        // 未知 nametag/collision id 拒绝。
        let mut bad_vis = body.clone();
        // nametag VarInt 紧跟三个空 component 之后：4(team) + 1(method) + 9 = 14。
        bad_vis[14] = 0x09;
        assert!(PlayerTeam::decode_body(&bad_vis).is_err());
        // true + color 21（reset 矛盾）拒绝。
        let mut bad_color = Vec::new();
        TeamInfo { color: Some(12), ..TeamInfo::plain("") }.encode_body(&mut bad_color);
        // has_color 字节位置：3(display) + 3(prefix) + 3(suffix) + 1(nametag) + 1(collision) = 11。
        assert_eq!(bad_color[11], 0x01);
        bad_color[12] = 21;
        let mut wrapped = Vec::new();
        encode_string("t", &mut wrapped);
        wrapped.push(2); // Update
        wrapped.extend_from_slice(&bad_color);
        assert!(PlayerTeam::decode_body(&wrapped).is_err());
        // 非 StringTag 的 display 拒绝。
        let mut bad_comp = Vec::new();
        encode_string("t", &mut bad_comp);
        bad_comp.push(0); // Create
        bad_comp.push(0x0A); // compound 头
        assert!(PlayerTeam::decode_body(&bad_comp).is_err());
    }
}
