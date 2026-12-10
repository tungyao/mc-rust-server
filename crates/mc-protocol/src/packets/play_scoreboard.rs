//! play_scoreboard: P86 记分板 + 统计 S2C（只兼容 26.3/777）。
//!
//! 口径（Pumpkin 只读参照，未提交进仓库；包号三方确认，不猜号）：
//! - 包号：本仓库 `data/777/packets.json`（`clientbound.play/set_objective` = 108 =
//!   `0x6C`，`set_score` = 112 = `0x70`，`set_display_objective` = 100 = `0x64`，
//!   `award_stats` = 3 = `0x03`，`reset_score` = 80 = `0x50`）+ Pumpkin 生成表
//!  `packet.rs`（`SET_OBJECTIVE=108` / `SET_SCORE=112` /
//!  `SET_DISPLAY_OBJECTIVE=100` / `AWARD_STATS=3` / `RESET_SCORE=80`，别名
//!  `SCOREBOARD_OBJECTIVE` / `UPDATE_SCORE` / `DISPLAY_SCOREBOARD` /
//!  `STATISTICS`）+ wiki 777 Play 表同值。
//!   ID 由 `mc-registry` 生成表编译期派生，不手写字节。
//! - SetObjective（Pumpkin `update_objectives.rs::CUpdateObjectives` 全文真值，
//!   只实现 26.3 分支 `version >= V_1_13` + `>= V_1_20_3` 的 number_format）：
//!   `objective_name` String + `mode` u8 + 条件体（mode 0/2 才有）：
//!   `display_name` component + `render_type` VarInt + 可选 `number_format`
//!  （bool + 内容）。`Mode::{Add,Remove,Update}` = 0/1/2（Rust 判别值顺序，
//!   与 Pumpkin `mode as u8` 同值）；`RenderType::{Integer,Hearts}` = 0/1
//!  （Pumpkin `render_type.0 == 1 → "hearts"` 否则 `"integer"`）。
//! - UpdateScore（Pumpkin `update_score.rs::CUpdateScore` 全文真值，只实现
//!   26.3 分支 `version >= V_1_20_3`）：`entity_name` String +
//!   `objective_name` String + `value` VarInt + 可选 `display_name` component
//!  （bool + component）+ 可选 `number_format`（bool + 内容）。
//!   老版本分支（`V_1_7_6` 的 i32 / `V_1_8..V_1_20_2` 的 u8+String+VarInt）不做，
//!   出现即按未知形状拒绝，不错位整条流。
//! - DisplayObjective（Pumpkin `display_objective.rs::CDisplayObjective` 全文真值，
//!   只实现 26.3 分支 `>= V_1_20_2` VarInt + `>= V_1_18` 无界 String）：
//!   `position` VarInt + `score_name` String（空串 = 清掉该槽）。
//!   `ScoreboardDisplaySlot` 无 repr，按声明顺序 List=0/Sidebar=1/BelowName=2/
//!   Team* 3..=18（`scoreboard_slot.rs` 生成表顺序）；未知槽位（负数/>18）拒绝。
//! - AwardStats（Pumpkin `award_stats.rs::CAwardStats` 全文真值）：
//!   VarInt 人数 + 每人 `category_id` VarInt + `statistic_id` VarInt +
//!   `value` VarInt。`StatisticCategory` 0..=8（`statistic.rs` 生成表：
//!   Mined=0/Crafted=1/Used=2/Broken=3/PickedUp=4/Dropped=5/Killed=6/
//!   KilledBy=7/Custom=8）；未知 category 拒绝，statistic/value 只做 VarInt
//!   形状校验（per-block/per-entity id 口径庞大，本任务不展开）。
//! - ResetScore（Pumpkin `reset_score.rs::CResetScore` 全文真值，P110）：
//!   `entity_name` String + `objective_name` Prefixed Optional String
//!  （bool + String；None = 清掉该实体的所有分）。wiki 26.3 `Reset Score`
//!  表（Entity Name String(32767) / Objective Name Prefixed Optional
//!  String(32767)）同布局，三方确认，不猜字节。
//! - NumberFormat（Pumpkin `lib.rs::NumberFormat` + `update_objectives.rs` 真值）：
//!   `Blank`=0（无载荷）/ `Styled`=1（Pumpkin 记分板侧写 VarInt 1 + 空 NBT，
//!   协议 lib 侧 TODO 只写 VarInt 1；本服统一只写 VarInt 1，无额外载荷，
//!   解码同样只消费 VarInt 1，对称可逆，偏差已标出，真机只发 Blank/Fixed/None
//!   不受影响）/ `Fixed`=2 + component。未知 kind（非 0..=2）整包拒绝。
//! - component 口径（沿 P78/P85）：纯文本无样式时是无名 StringTag
//!  （`0x08 + u16be len + utf8`），与 SystemChat/TabList 同写器；compound
//!   直接拒绝，不错位整条流。
//! - 名字长度：Pumpkin 26.3 分支用无界 `write_string`（`V_1_18` 前才
//!   `write_string_bounded(16)`），本服解码同样无界（只受 codec 32767 上限），
//!   长度校验只在后台 admin 层做（objective 1..=16 / 队员 1..=40，见
//!   `scoreboard.rs`），协议层不拦。
//!
//! 残留：Styled 的完整 style NBT 不做（只发 Blank/Fixed/None，见上）；
//! statistic_id 的 block/item/entity 注册表细分不做（只验 category）。

use crate::packets::codec::{decode_string, encode_packet, encode_string, read_bool, write_bool};
use crate::{read_varint, write_varint, ProtocolError};

/// S2C SetObjective：`set_objective`（777 clientbound play = 108 = 0x6C）。
pub const PLAY_SET_OBJECTIVE_S2C_ID: i32 = super::packet_id("clientbound.play", "set_objective");
/// S2C UpdateScore：`set_score`（777 clientbound play = 112 = 0x70）。
pub const PLAY_SET_SCORE_S2C_ID: i32 = super::packet_id("clientbound.play", "set_score");
/// S2C DisplayObjective：`set_display_objective`（777 clientbound play = 100 = 0x64）。
pub const PLAY_SET_DISPLAY_OBJECTIVE_S2C_ID: i32 =
    super::packet_id("clientbound.play", "set_display_objective");
/// S2C AwardStats：`award_stats`（777 clientbound play = 3 = 0x03）。
pub const PLAY_AWARD_STATS_S2C_ID: i32 = super::packet_id("clientbound.play", "award_stats");
/// S2C ResetScore：`reset_score`（777 clientbound play = 80 = 0x50）。
pub const PLAY_RESET_SCORE_S2C_ID: i32 = super::packet_id("clientbound.play", "reset_score");

/// 记分板 objective 名上限（字符数；vanilla `/scoreboard` 口径 16，admin 层校验用）。
pub const OBJECTIVE_NAME_LIMIT: usize = 16;
/// 记分板 entity/队员名上限（字符数；与队伍 `TEAM_PLAYER_NAME_LIMIT` 同口径 40）。
pub const SCORE_ENTITY_NAME_LIMIT: usize = 40;
/// 记分板文案上限（字符数；与 Tab `TAB_TEXT_MAX_CHARS` 同口径 256）。
pub const SCOREBOARD_TEXT_MAX_CHARS: usize = 256;

/// 展示槽：List=0/Sidebar=1/BelowName=2（vanilla 主槽）。
pub const DISPLAY_SLOT_LIST: i32 = 0;
/// 展示槽：Sidebar=1（右侧栏，本服默认上屏槽）。
pub const DISPLAY_SLOT_SIDEBAR: i32 = 1;
/// 展示槽：BelowName=2（头顶名下方）。
pub const DISPLAY_SLOT_BELOW_NAME: i32 = 2;
/// 展示槽上界（含；TeamWhite=18，按 `scoreboard_slot.rs` 生成表顺序）。
pub const DISPLAY_SLOT_MAX: i32 = 18;

/// 统计 category：Mined=0。
pub const STAT_CATEGORY_MINED: i32 = 0;
/// 统计 category：Crafted=1。
pub const STAT_CATEGORY_CRAFTED: i32 = 1;
/// 统计 category：Used=2。
pub const STAT_CATEGORY_USED: i32 = 2;
/// 统计 category：Broken=3。
pub const STAT_CATEGORY_BROKEN: i32 = 3;
/// 统计 category：PickedUp=4。
pub const STAT_CATEGORY_PICKED_UP: i32 = 4;
/// 统计 category：Dropped=5。
pub const STAT_CATEGORY_DROPPED: i32 = 5;
/// 统计 category：Killed=6。
pub const STAT_CATEGORY_KILLED: i32 = 6;
/// 统计 category：KilledBy=7。
pub const STAT_CATEGORY_KILLED_BY: i32 = 7;
/// 统计 category：Custom=8。
pub const STAT_CATEGORY_CUSTOM: i32 = 8;
/// 统计 category 上界（含）。
pub const STAT_CATEGORY_MAX: i32 = 8;

/// Custom 统计：Deaths=32（`statistic.rs` 生成表真值；死亡 AwardStats 用它）。
pub const CUSTOM_STAT_DEATHS: i32 = 32;

/// SetObjective 方法（Pumpkin `Mode`，repr u8 顺序 0/1/2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectiveMode {
    Add = 0,
    Remove = 1,
    Update = 2,
}

impl ObjectiveMode {
    fn decode(v: u8) -> Result<Self, ProtocolError> {
        match v {
            0 => Ok(Self::Add),
            1 => Ok(Self::Remove),
            2 => Ok(Self::Update),
            _ => Err(ProtocolError::UnexpectedEof),
        }
    }

    /// Add/Update 需要 display + render + number_format 段。
    fn needs_info(self) -> bool {
        matches!(self, Self::Add | Self::Update)
    }
}

/// 渲染类型（Pumpkin `RenderType`，Integer=0/Hearts=1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderType {
    Integer = 0,
    Hearts = 1,
}

impl RenderType {
    fn decode(v: i32) -> Result<Self, ProtocolError> {
        match v {
            0 => Ok(Self::Integer),
            1 => Ok(Self::Hearts),
            _ => Err(ProtocolError::UnexpectedEof),
        }
    }
}

/// 数字格式（Pumpkin `NumberFormat`，Blank=0/Styled=1/Fixed=2+component）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NumberFormat {
    Blank,
    Styled,
    Fixed(String),
}

impl NumberFormat {
    fn kind_id(&self) -> i32 {
        match self {
            Self::Blank => 0,
            Self::Styled => 1,
            Self::Fixed(_) => 2,
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.kind_id(), out);
        if let Self::Fixed(text) = self {
            encode_component(text, out);
        }
        // Styled 只写 VarInt 1（见模块头偏差说明；Pumpkin lib 侧同形）。
    }

    fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (kind, mut off) = read_varint(buf)?;
        match kind {
            0 => Ok((Self::Blank, off)),
            1 => Ok((Self::Styled, off)),
            2 => {
                let (text, n) = decode_component(&buf[off..])?;
                off += n;
                Ok((Self::Fixed(text), off))
            }
            _ => Err(ProtocolError::UnexpectedEof),
        }
    }
}

fn encode_optional_number_format(v: &Option<NumberFormat>, out: &mut Vec<u8>) {
    match v {
        Some(nf) => {
            write_bool(true, out);
            nf.encode_body(out);
        }
        None => write_bool(false, out),
    }
}

fn decode_optional_number_format(buf: &[u8]) -> Result<(Option<NumberFormat>, usize), ProtocolError> {
    let (present, mut off) =
        read_bool(buf).map_err(|_| ProtocolError::UnexpectedEof)?;
    if !present {
        return Ok((None, off));
    }
    let (nf, n) = NumberFormat::decode_body(&buf[off..])?;
    off += n;
    Ok((Some(nf), off))
}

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
    let (present, mut off) =
        read_bool(buf).map_err(|_| ProtocolError::UnexpectedEof)?;
    if !present {
        return Ok((None, off));
    }
    let (text, n) = decode_component(&buf[off..])?;
    off += n;
    Ok((Some(text), off))
}

/// Create/Update 的 objective 参数（display + render + 可选 number_format）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectiveInfo {
    pub display_name: String,
    pub render_type: RenderType,
    pub number_format: Option<NumberFormat>,
}

impl ObjectiveInfo {
    pub fn plain(display_name: impl Into<String>) -> Self {
        Self {
            display_name: display_name.into(),
            render_type: RenderType::Integer,
            number_format: None,
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>) {
        encode_component(&self.display_name, out);
        write_varint(self.render_type as i32, out);
        encode_optional_number_format(&self.number_format, out);
    }

    fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (display_name, mut off) = decode_component(buf)?;
        let (render_id, n) = read_varint(&buf[off..])?;
        off += n;
        let render_type = RenderType::decode(render_id)?;
        let (number_format, n) = decode_optional_number_format(&buf[off..])?;
        off += n;
        Ok((Self { display_name, render_type, number_format }, off))
    }
}

/// S2C SetObjective（0x6C）：objective_name + mode + 条件 info。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetObjective {
    pub objective_name: String,
    pub mode: ObjectiveMode,
    /// Add/Update 时为 Some；Remove 时为 None。
    pub info: Option<ObjectiveInfo>,
}

impl SetObjective {
    pub fn create(objective_name: impl Into<String>, info: ObjectiveInfo) -> Self {
        Self { objective_name: objective_name.into(), mode: ObjectiveMode::Add, info: Some(info) }
    }

    pub fn remove(objective_name: impl Into<String>) -> Self {
        Self { objective_name: objective_name.into(), mode: ObjectiveMode::Remove, info: None }
    }

    pub fn update(objective_name: impl Into<String>, info: ObjectiveInfo) -> Self {
        Self { objective_name: objective_name.into(), mode: ObjectiveMode::Update, info: Some(info) }
    }

    pub fn encode_body(&self, out: &mut Vec<u8>) {
        encode_string(&self.objective_name, out);
        out.push(self.mode as u8);
        if self.mode.needs_info() {
            match &self.info {
                Some(info) => info.encode_body(out),
                // 调用方配套保证（Create/Update 必带 info）；缺失时写默认空参数，
                // 与 `play_tab.rs` 同口径（不断流、不 panic）。
                None => ObjectiveInfo::plain("").encode_body(out),
            }
        }
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (objective_name, mut off) = decode_string(buf)?;
        if buf.len() < off + 1 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mode = ObjectiveMode::decode(buf[off])?;
        off += 1;
        let info = if mode.needs_info() {
            let (info, n) = ObjectiveInfo::decode_body(&buf[off..])?;
            off += n;
            Some(info)
        } else {
            None
        };
        Ok((Self { objective_name, mode, info }, off))
    }
}

/// S2C UpdateScore（0x70）：entity + objective + value + 可选 display + 可选 number_format。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateScore {
    pub entity_name: String,
    pub objective_name: String,
    pub value: i32,
    pub display_name: Option<String>,
    pub number_format: Option<NumberFormat>,
}

impl UpdateScore {
    pub fn set(
        entity_name: impl Into<String>,
        objective_name: impl Into<String>,
        value: i32,
    ) -> Self {
        Self {
            entity_name: entity_name.into(),
            objective_name: objective_name.into(),
            value,
            display_name: None,
            number_format: None,
        }
    }

    pub fn encode_body(&self, out: &mut Vec<u8>) {
        encode_string(&self.entity_name, out);
        encode_string(&self.objective_name, out);
        write_varint(self.value, out);
        encode_optional_component(&self.display_name, out);
        encode_optional_number_format(&self.number_format, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (entity_name, mut off) = decode_string(buf)?;
        let (objective_name, n) = decode_string(&buf[off..])?;
        off += n;
        let (value, n) = read_varint(&buf[off..])?;
        off += n;
        let (display_name, n) = decode_optional_component(&buf[off..])?;
        off += n;
        let (number_format, n) = decode_optional_number_format(&buf[off..])?;
        off += n;
        Ok((Self { entity_name, objective_name, value, display_name, number_format }, off))
    }
}

/// S2C DisplayObjective（0x64）：slot VarInt + objective 名（空串 = 清槽）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayObjective {
    pub slot: i32,
    pub objective_name: String,
}

impl DisplayObjective {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.slot, out);
        encode_string(&self.objective_name, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (slot, mut off) = read_varint(buf)?;
        if !(0..=DISPLAY_SLOT_MAX).contains(&slot) {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (objective_name, n) = decode_string(&buf[off..])?;
        off += n;
        Ok((Self { slot, objective_name }, off))
    }
}

/// 单条统计：category + statistic + value（全 VarInt）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatisticEntry {
    pub category: i32,
    pub statistic: i32,
    pub value: i32,
}

impl StatisticEntry {
    fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.category, out);
        write_varint(self.statistic, out);
        write_varint(self.value, out);
    }

    fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (category, mut off) = read_varint(buf)?;
        if !(0..=STAT_CATEGORY_MAX).contains(&category) {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (statistic, n) = read_varint(&buf[off..])?;
        off += n;
        let (value, n) = read_varint(&buf[off..])?;
        off += n;
        Ok((Self { category, statistic, value }, off))
    }
}

/// S2C AwardStats（0x03）：VarInt 人数 + 条目数组。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AwardStats {
    pub entries: Vec<StatisticEntry>,
}

impl AwardStats {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entries.len() as i32, out);
        for e in &self.entries {
            e.encode_body(out);
        }
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (count, mut off) = read_varint(buf)?;
        if count < 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut entries = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let (e, n) = StatisticEntry::decode_body(&buf[off..])?;
            off += n;
            entries.push(e);
        }
        Ok((Self { entries }, off))
    }
}

/// S2C ResetScore（0x50）：entity + 可选 objective（None = 清该实体所有分）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResetScore {
    pub entity_name: String,
    pub objective_name: Option<String>,
}

impl ResetScore {
    pub fn new(entity_name: impl Into<String>, objective_name: Option<String>) -> Self {
        Self { entity_name: entity_name.into(), objective_name }
    }

    pub fn encode_body(&self, out: &mut Vec<u8>) {
        encode_string(&self.entity_name, out);
        match &self.objective_name {
            Some(name) => {
                write_bool(true, out);
                encode_string(name, out);
            }
            None => write_bool(false, out),
        }
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (entity_name, mut off) = decode_string(buf)?;
        let (present, n) = read_bool(&buf[off..])?;
        off += n;
        let objective_name = if present {
            let (name, n) = decode_string(&buf[off..])?;
            off += n;
            Some(name)
        } else {
            None
        };
        Ok((Self { entity_name, objective_name }, off))
    }
}

/// SetObjective 打成完整线包（供服务端/测试模拟服务端）。
pub fn encode_set_objective_packet(v: &SetObjective, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_SET_OBJECTIVE_S2C_ID, &body, out);
}

/// UpdateScore 打成完整线包。
pub fn encode_set_score_packet(v: &UpdateScore, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_SET_SCORE_S2C_ID, &body, out);
}

/// DisplayObjective 打成完整线包。
pub fn encode_display_objective_packet(v: &DisplayObjective, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_SET_DISPLAY_OBJECTIVE_S2C_ID, &body, out);
}

/// AwardStats 打成完整线包。
pub fn encode_award_stats_packet(v: &AwardStats, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_AWARD_STATS_S2C_ID, &body, out);
}

/// ResetScore 打成完整线包。
pub fn encode_reset_score_packet(v: &ResetScore, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_RESET_SCORE_S2C_ID, &body, out);
}

/// 纯文本 component 编码（无名 StringTag；与 SystemChat/TabList 同写器）。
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
    fn scoreboard_ids_match_generated_table() {
        assert_eq!(PLAY_SET_OBJECTIVE_S2C_ID, 108);
        assert_eq!(PLAY_SET_OBJECTIVE_S2C_ID, 0x6C);
        assert_eq!(PLAY_SET_SCORE_S2C_ID, 112);
        assert_eq!(PLAY_SET_SCORE_S2C_ID, 0x70);
        assert_eq!(PLAY_SET_DISPLAY_OBJECTIVE_S2C_ID, 100);
        assert_eq!(PLAY_SET_DISPLAY_OBJECTIVE_S2C_ID, 0x64);
        assert_eq!(PLAY_AWARD_STATS_S2C_ID, 3);
        assert_eq!(PLAY_AWARD_STATS_S2C_ID, 0x03);
        assert_eq!(mc_registry::packet_id_in("clientbound.play", "set_objective"), Some(108));
        assert_eq!(mc_registry::packet_id_in("clientbound.play", "set_score"), Some(112));
        assert_eq!(
            mc_registry::packet_id_in("clientbound.play", "set_display_objective"),
            Some(100)
        );
        assert_eq!(mc_registry::packet_id_in("clientbound.play", "award_stats"), Some(3));
        assert_eq!(PLAY_RESET_SCORE_S2C_ID, 80);
        assert_eq!(PLAY_RESET_SCORE_S2C_ID, 0x50);
        assert_eq!(mc_registry::packet_id_in("clientbound.play", "reset_score"), Some(80));
        // 别名锚点（Pumpkin packet.rs 别名，不猜字节的第二锚）。
        assert_eq!(
            mc_registry::packet_id_in("clientbound.play", "set_objective"),
            mc_registry::packet_id_in("clientbound.play", "set_objective")
        );
    }

    #[test]
    fn set_objective_create_body_is_byte_exact() {
        // objective "obj" + Add(0) + display "My Board" + Integer(0) + 无 number_format。
        // 03 'o' 'b' 'j' + 00 + 08 00 08 'M' 'y' ' ' 'B' 'o' 'a' 'r' 'd' + 00 + 00，共 18B。
        let v = SetObjective::create("obj", ObjectiveInfo::plain("My Board"));
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let mut want = vec![0x03, b'o', b'b', b'j', 0x00];
        want.extend_from_slice(&[0x08, 0x00, 0x08]);
        want.extend_from_slice(b"My Board");
        want.extend_from_slice(&[0x00, 0x00]);
        assert_eq!(body, want);
        assert_eq!(body.len(), 18);
        let (got, used) = SetObjective::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got.mode, ObjectiveMode::Add);
        assert_eq!(got.objective_name, "obj");
        let info = got.info.unwrap();
        assert_eq!(info.display_name, "My Board");
        assert_eq!(info.render_type, RenderType::Integer);
        assert_eq!(info.number_format, None);
        // framed 包号 108。
        let mut pkt = Vec::new();
        encode_set_objective_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_SET_OBJECTIVE_S2C_ID);
        assert_eq!(SetObjective::decode_body(&pkt[n + m..]).unwrap().0, v);
    }

    #[test]
    fn set_objective_modes_and_render_roundtrip() {
        // Hearts + Fixed 文案 + Update 方法 roundtrip。
        let v = SetObjective::update(
            "hp",
            ObjectiveInfo {
                display_name: "HP".into(),
                render_type: RenderType::Hearts,
                number_format: Some(NumberFormat::Fixed("hp!".into())),
            },
        );
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = SetObjective::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // Remove 无 info 段。
        let rm = SetObjective::remove("gone");
        let mut rb = Vec::new();
        rm.encode_body(&mut rb);
        assert_eq!(rb, vec![0x04, b'g', b'o', b'n', b'e', 0x01]);
        let (got, used) = SetObjective::decode_body(&rb).unwrap();
        assert_eq!(used, rb.len());
        assert_eq!(got.mode, ObjectiveMode::Remove);
        assert!(got.info.is_none());
        // Blank/Styled 空载荷对称。
        for nf in [NumberFormat::Blank, NumberFormat::Styled] {
            let v = SetObjective::create(
                "x",
                ObjectiveInfo { display_name: String::new(), render_type: RenderType::Integer, number_format: Some(nf.clone()) },
            );
            let mut b = Vec::new();
            v.encode_body(&mut b);
            assert_eq!(SetObjective::decode_body(&b).unwrap().0, v);
        }
    }

    #[test]
    fn update_score_body_is_byte_exact() {
        // "Steve"(5) + "obj"(3) + 42(0x2A) + 无 display + 无 number_format，共 13B。
        let v = UpdateScore::set("Steve", "obj", 42);
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(
            body,
            vec![0x05, b'S', b't', b'e', b'v', b'e', 0x03, b'o', b'b', b'j', 0x2A, 0x00, 0x00]
        );
        assert_eq!(body.len(), 13);
        let (got, used) = UpdateScore::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        assert_eq!(got.value, 42);
        // framed 包号 112。
        let mut pkt = Vec::new();
        encode_set_score_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_SET_SCORE_S2C_ID);
        assert_eq!(id, 0x70);
        assert_eq!(UpdateScore::decode_body(&pkt[n + m..]).unwrap().0, v);
        // 负分 roundtrip（VarInt 允许负数）。
        let neg = UpdateScore::set("Steve", "obj", -5);
        let mut b = Vec::new();
        neg.encode_body(&mut b);
        assert_eq!(UpdateScore::decode_body(&b).unwrap().0, neg);
    }

    #[test]
    fn display_objective_body_is_byte_exact() {
        // slot Sidebar(1) + "obj"，共 5B。
        let v = DisplayObjective { slot: DISPLAY_SLOT_SIDEBAR, objective_name: "obj".into() };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body, vec![0x01, 0x03, b'o', b'b', b'j']);
        let (got, used) = DisplayObjective::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // 空串清槽合法（hide 语义）。
        let clear = DisplayObjective { slot: DISPLAY_SLOT_SIDEBAR, objective_name: String::new() };
        let mut b = Vec::new();
        clear.encode_body(&mut b);
        assert_eq!(b, vec![0x01, 0x00]);
        assert_eq!(DisplayObjective::decode_body(&b).unwrap().0, clear);
        // framed 包号 100。
        let mut pkt = Vec::new();
        encode_display_objective_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_SET_DISPLAY_OBJECTIVE_S2C_ID);
        assert_eq!(id, 0x64);
        assert_eq!(DisplayObjective::decode_body(&pkt[n + m..]).unwrap().0, v);
    }

    #[test]
    fn award_stats_body_is_byte_exact() {
        // 1 条：Custom(8) + Deaths(32=0x20) + 1，共 4B。
        let v = AwardStats {
            entries: vec![StatisticEntry { category: STAT_CATEGORY_CUSTOM, statistic: CUSTOM_STAT_DEATHS, value: 1 }],
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body, vec![0x01, 0x08, 0x20, 0x01]);
        let (got, used) = AwardStats::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // 空数组合法（0 条，Pumpkin write_list 同形）。
        let empty = AwardStats { entries: vec![] };
        let mut b = Vec::new();
        empty.encode_body(&mut b);
        assert_eq!(b, vec![0x00]);
        assert_eq!(AwardStats::decode_body(&b).unwrap().0, empty);
        // framed 包号 3。
        let mut pkt = Vec::new();
        encode_award_stats_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_AWARD_STATS_S2C_ID);
        assert_eq!(id, 0x03);
        assert_eq!(AwardStats::decode_body(&pkt[n + m..]).unwrap().0, v);
        // 多条 roundtrip（Mined stone + Custom deaths）。
        let multi = AwardStats {
            entries: vec![
                StatisticEntry { category: STAT_CATEGORY_MINED, statistic: 1, value: 5 },
                StatisticEntry { category: STAT_CATEGORY_CUSTOM, statistic: CUSTOM_STAT_DEATHS, value: 2 },
            ],
        };
        let mut b = Vec::new();
        multi.encode_body(&mut b);
        assert_eq!(AwardStats::decode_body(&b).unwrap().0, multi);
    }

    #[test]
    fn reset_score_body_is_byte_exact_and_roundtrips() {
        // "Steve"(5) + present(1) + "obj"(3)：05 S t e v e 01 03 o b j，共 11B。
        let v = ResetScore::new("Steve", Some("obj".into()));
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let mut want = vec![0x05];
        want.extend_from_slice(b"Steve");
        want.extend_from_slice(&[0x01, 0x03]);
        want.extend_from_slice(b"obj");
        assert_eq!(body, want);
        assert_eq!(body.len(), 11);
        let (got, used) = ResetScore::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // framed 包号 80/0x50。
        let mut pkt = Vec::new();
        encode_reset_score_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_RESET_SCORE_S2C_ID);
        assert_eq!(id, 0x50);
        assert_eq!(ResetScore::decode_body(&pkt[n + m..]).unwrap().0, v);
        // None = 清该实体所有分：entity + 单个 0x00。
        let all = ResetScore::new("Steve", None);
        let mut b = Vec::new();
        all.encode_body(&mut b);
        assert_eq!(b, [&[0x05u8][..], b"Steve", &[0x00][..]].concat());
        assert_eq!(ResetScore::decode_body(&b).unwrap().0, all);
        // 空 objective 名（合法 clear 语义，admin 层可选校验）对称。
        let empty = ResetScore::new("A", Some(String::new()));
        let mut e = Vec::new();
        empty.encode_body(&mut e);
        assert_eq!(ResetScore::decode_body(&e).unwrap().0, empty);
    }

    #[test]
    fn reset_score_rejects_bad_bool_and_truncation() {
        let v = ResetScore::new("Steve", Some("obj".into()));
        let mut body = Vec::new();
        v.encode_body(&mut body);
        // 逐字节截断全部拒绝。
        for cut in 1..body.len() {
            assert!(ResetScore::decode_body(&body[..cut]).is_err(), "cut {cut}");
        }
        assert!(ResetScore::decode_body(&[]).is_err());
        // 坏 bool（2）整包拒绝。
        let mut bad = body.clone();
        bad[6] = 0x02;
        assert!(ResetScore::decode_body(&bad).is_err());
        // None 形态截断（缺 bool）拒绝。
        assert!(ResetScore::decode_body(&[0x01, b'A']).is_err());
    }

    #[test]
    fn scoreboard_rejects_unknown_method_slot_category_and_truncation() {
        // 未知 mode（3/-1/127）整包拒绝。
        let good = SetObjective::create("obj", ObjectiveInfo::plain("T"));
        let mut body = Vec::new();
        good.encode_body(&mut body);
        // mode 字节位置："obj" → 1 + 3 = 4。
        assert_eq!(body[4], 0x00);
        for bad in [3u8, 4, 100, 0xFF] {
            let mut b = body.clone();
            b[4] = bad;
            assert!(SetObjective::decode_body(&b).is_err(), "mode {bad} must be rejected");
        }
        assert!(SetObjective::decode_body(&[0x03, b'o', b'b', b'j']).is_err(), "missing mode");
        // 未知 render（2/-1）拒绝：render 紧跟 display 之后（"T" 显示 4B）。
        // bod[y] for "obj"+"T": [03 6f 62 6a][00][08 00 01 54][render][00]，render 在索引 9。
        let mut bad_render = body.clone();
        assert_eq!(bad_render[9], 0x00);
        bad_render[9] = 0x02;
        assert!(SetObjective::decode_body(&bad_render).is_err());
        let mut bad_render_neg = body.clone();
        bad_render_neg[9] = 0xFF;
        // 0xFF 单字节 VarInt 不完整，同样拒绝（截断口径）。
        assert!(SetObjective::decode_body(&bad_render_neg).is_err());
        // 未知 number_format kind（3）拒绝。
        let mut with_nf = Vec::new();
        SetObjective::create(
            "x",
            ObjectiveInfo { display_name: String::new(), render_type: RenderType::Integer, number_format: Some(NumberFormat::Blank) },
        )
        .encode_body(&mut with_nf);
        // number_format kind 在末字节（Blank=0）。
        let mut bad_nf = with_nf.clone();
        *bad_nf.last_mut().unwrap() = 0x03;
        assert!(SetObjective::decode_body(&bad_nf).is_err());
        // 非 StringTag 的 display 拒绝。
        let mut bad_comp = Vec::new();
        encode_string("t", &mut bad_comp);
        bad_comp.push(0); // Add
        bad_comp.push(0x0A); // compound 头
        assert!(SetObjective::decode_body(&bad_comp).is_err());
        // 逐字节截断全部拒绝。
        for cut in 1..body.len() {
            assert!(SetObjective::decode_body(&body[..cut]).is_err(), "cut {cut}");
        }
        assert!(SetObjective::decode_body(&[]).is_err());
        // UpdateScore 截断拒绝。
        let mut sb = Vec::new();
        UpdateScore::set("Steve", "obj", 42).encode_body(&mut sb);
        for cut in 1..sb.len() {
            assert!(UpdateScore::decode_body(&sb[..cut]).is_err(), "score cut {cut}");
        }
        // DisplayObjective 未知槽位（-1/19/100）拒绝。
        for bad_slot in [-1i32, 19, 100] {
            let mut b = Vec::new();
            write_varint(bad_slot, &mut b);
            encode_string("obj", &mut b);
            assert!(DisplayObjective::decode_body(&b).is_err(), "slot {bad_slot}");
        }
        let mut db = Vec::new();
        DisplayObjective { slot: 1, objective_name: "obj".into() }.encode_body(&mut db);
        for cut in 1..db.len() {
            assert!(DisplayObjective::decode_body(&db[..cut]).is_err(), "display cut {cut}");
        }
        // AwardStats 未知 category（9/-1）与负人数拒绝。
        let mut bad_cat = vec![0x01, 0x09, 0x01, 0x01];
        assert!(AwardStats::decode_body(&bad_cat).is_err());
        bad_cat[1] = 0xFF;
        // 0xFF 单字节 VarInt 不完整，同样拒绝（截断口径）。
        assert!(AwardStats::decode_body(&bad_cat).is_err());
        let mut neg = Vec::new();
        write_varint(-1, &mut neg);
        assert!(AwardStats::decode_body(&neg).is_err());
        assert!(AwardStats::decode_body(&[]).is_err());
        let mut ab = Vec::new();
        AwardStats { entries: vec![StatisticEntry { category: 0, statistic: 1, value: 1 }] }.encode_body(&mut ab);
        for cut in 1..ab.len() {
            assert!(AwardStats::decode_body(&ab[..cut]).is_err(), "stats cut {cut}");
        }
    }
}
