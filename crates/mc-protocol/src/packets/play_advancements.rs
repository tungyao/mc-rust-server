//! play_advancements: P103 成就同步 S2C UpdateAdvancements（只兼容 26.3/777）。
//!
//! 口径（双源确认，Pumpkin 只读参照 + minecraft.wiki 26.3 协议表；另以 26.3
//! 反编译 `ClientboundUpdateAdvancementsPacket`/`Advancement(Holder)`/
//! `DisplayInfo`/`AdvancementType`/`ItemStackTemplate` 交叉核对）：
//! - 包号：`data/777/packets.json`（`clientbound.play/update_advancements` = 133 =
//!   `0x85`）+ Pumpkin 生成表同值。ID 由 `mc-registry` 生成表编译期派生
//!   （`packet_id()`），不手写字节。
//! - 顶层线序（Pumpkin `update_advancement.rs::CUpdateAdvancements` 26.3 分支 +
//!   vanilla `STREAM_CODEC`）：`reset: bool` → `added: list<PositionedAdvancement>`
//!   → `removed: list<Identifier>` → `progress: map<Identifier, AdvancementProgress>`
//!   → `show_advancements: bool`（原生 tick `flushDirty(player, true)` 恒 true）。
//! - `PositionedAdvancement` = `AdvancementHolder`（`id: Identifier` + `Advancement`）
//!   + `x: f32 BE` + `y: f32 BE`。**26.3 起位置移出 display**（Pumpkin 注释
//!   "Since 26.3 the position ... is sent per advancement" 与 vanilla
//!   `PositionedAdvancement` 记录一致）；wiki 协议表仍把 X/Y 列在 display 内，
//!   属未更新的旧布局，本服按 26.3 原版/Pumpkin 从 holder 之后发。
//! - `Advancement` 线上只含：`parent: optional Identifier` +
//!   `display: optional DisplayInfo` + `requirements: list<list<String>>` +
//!   `sends_telemetry: bool`。**rewards/criteria 定义不上线**（vanilla 解码固定
//!   `AdvancementRewards.EMPTY`/`Map.of()`）；`announce_to_chat` 同样不上线
//!   （vanilla `fromNetwork` 写死 false，服务端公告用本地定义表，见
//!   mc-network `advancements` 模块）。criteria 的 name+trigger 与 rewards 只存在
//!   于服务端定义表（本仓库 `data/777/full/advancements.json` 生成），不冒充线字段。
//! - `DisplayInfo` 线序（Pumpkin + vanilla `serializeToNetwork`）：
//!   `title: Component` → `description: Component` →
//!   `icon: ItemStackTemplate`（`item Holder` VarInt + `count` VarInt +
//!   `DataComponentPatch`，空补丁 = `VarInt 0,0`）→ `frame: VarInt Enum`
//!   （`AdvancementType`: task=0/challenge=1/goal=2，wiki 与 Pumpkin `FrameType`
//!   同值）→ `flags: Int BE`（0x01=有背景/0x02=show_toast/0x04=hidden）→
//!   `background: Identifier`（仅 flag 0x01 置位时）。
//! - `AdvancementProgress` = `map<String, CriterionProgress>`：条数 VarInt +
//!   每条 `criterion: String` + `optional Instant`（bool + 有则 `Long BE`
//!   epoch-milli，`ByteBufCodecs.INSTANT` = `LONG.map(Instant::ofEpochMilli)`）。
//! - Component 口径：`Plain` = 无名 StringTag（同 SystemChat/记分板）；
//!   `Translate(key)` = compound `{"translate": key}`（与原版 datapack
//!   display title/description 的 translate 形态一致，客户端按语言文件渲染）。
//!   其它 component 形态（带 style/extra 的 compound）解码拒绝，不猜形状。
//! - 未知形状一律整包拒绝：frame ∉ 0..=2、flags 高位、非空 icon 补丁、负计数、
//!   超上限计数、截断。frame 上限有表（AdvancementType 三值）才发，未知不发。
//!
//! 残留：`select_advancements_tab`（0x57，C2S SeenAdvancements/选页签）不做；
//! rewards 经验/配方解锁与 announce_to_chat 公告不在此包内，见服务端模块残留。

use crate::packets::codec::{
    decode_string, encode_packet, encode_string, read_bool, read_f32_be, write_bool, write_f32_be,
};
use crate::{read_varint, write_varint, ProtocolError};

/// S2C UpdateAdvancements：`update_advancements`（777 clientbound play = 133 = 0x85）。
pub const PLAY_UPDATE_ADVANCEMENTS_S2C_ID: i32 =
    super::packet_id("clientbound.play", "update_advancements");

/// frame：task（0）。
pub const ADVANCEMENT_FRAME_TASK: i32 = 0;
/// frame：challenge（1）。
pub const ADVANCEMENT_FRAME_CHALLENGE: i32 = 1;
/// frame：goal（2）。
pub const ADVANCEMENT_FRAME_GOAL: i32 = 2;

/// 单包条数上限（防恶意/损坏计数放大分配；真值 1866 条定义远低于此）。
pub const MAX_ADVANCEMENT_COUNT: i32 = 100_000;

/// 展示框类型（`AdvancementType`/`FrameType`，VarInt 0/1/2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdvancementFrame {
    Task,
    Challenge,
    Goal,
}

impl AdvancementFrame {
    pub fn id(self) -> i32 {
        match self {
            AdvancementFrame::Task => ADVANCEMENT_FRAME_TASK,
            AdvancementFrame::Challenge => ADVANCEMENT_FRAME_CHALLENGE,
            AdvancementFrame::Goal => ADVANCEMENT_FRAME_GOAL,
        }
    }

    fn decode(v: i32) -> Result<Self, ProtocolError> {
        match v {
            ADVANCEMENT_FRAME_TASK => Ok(Self::Task),
            ADVANCEMENT_FRAME_CHALLENGE => Ok(Self::Challenge),
            ADVANCEMENT_FRAME_GOAL => Ok(Self::Goal),
            _ => Err(ProtocolError::UnexpectedEof),
        }
    }
}

/// 成就文案组件：纯文本或翻译键（原版 datapack display 形态）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdvancementText {
    Plain(String),
    Translate(String),
}

impl AdvancementText {
    pub fn plain(text: impl Into<String>) -> Self {
        Self::Plain(text.into())
    }

    pub fn translate(key: impl Into<String>) -> Self {
        Self::Translate(key.into())
    }

    fn encode_body(&self, out: &mut Vec<u8>) {
        match self {
            AdvancementText::Plain(text) => encode_component_plain(text, out),
            AdvancementText::Translate(key) => {
                out.push(crate::packets::nbt::TAG_COMPOUND);
                crate::packets::nbt::NbtTag::compound(vec![(
                    "translate",
                    crate::packets::nbt::NbtTag::String(key.clone()),
                )])
                .write_payload(out);
            }
        }
    }

    fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        match buf.first().copied() {
            Some(crate::packets::nbt::TAG_STRING) => {
                let (text, n) = decode_component_plain(buf)?;
                Ok((Self::Plain(text), n))
            }
            Some(crate::packets::nbt::TAG_COMPOUND) => {
                let (tag, n) = crate::packets::nbt::read_nbt_payload(
                    crate::packets::nbt::TAG_COMPOUND,
                    &buf[1..],
                )
                .map_err(|_| ProtocolError::UnexpectedEof)?;
                let crate::packets::nbt::NbtTag::Compound(c) = tag else {
                    return Err(ProtocolError::UnexpectedEof);
                };
                let mut key: Option<String> = None;
                for (name, value) in c.iter() {
                    // 本服只认 {"translate": String} 单键形态（与产物对称）。
                    if name != "translate" || key.is_some() {
                        return Err(ProtocolError::UnexpectedEof);
                    }
                    match value {
                        crate::packets::nbt::NbtTag::String(s) => key = Some(s.clone()),
                        _ => return Err(ProtocolError::UnexpectedEof),
                    }
                }
                match key {
                    Some(k) => Ok((Self::Translate(k), 1 + n)),
                    None => Err(ProtocolError::UnexpectedEof),
                }
            }
            _ => Err(ProtocolError::UnexpectedEof),
        }
    }
}

/// icon：`ItemStackTemplate` 空补丁形态（item 注册表 id + count）。
/// 非空 `DataComponentPatch` 解码拒绝（本服产物恒空补丁，见模块头）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdvancementIcon {
    pub item_id: i32,
    pub count: i32,
}

impl AdvancementIcon {
    fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.item_id, out);
        write_varint(self.count, out);
        // 空 DataComponentPatch（DataComponentPatch.encode 空分支：0,0）。
        write_varint(0, out);
        write_varint(0, out);
    }

    fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (item_id, mut off) = read_varint(buf)?;
        let (count, n) = read_varint(&buf[off..])?;
        off += n;
        let (added, n) = read_varint(&buf[off..])?;
        off += n;
        let (removed, n) = read_varint(&buf[off..])?;
        off += n;
        if item_id < 0 || count < 1 || added != 0 || removed != 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        Ok((Self { item_id, count }, off))
    }
}

/// DisplayInfo 线上形态（announce_to_chat 不上线，见模块头）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdvancementDisplay {
    pub title: AdvancementText,
    pub description: AdvancementText,
    pub icon: AdvancementIcon,
    pub frame: AdvancementFrame,
    pub background: Option<String>,
    pub show_toast: bool,
    pub hidden: bool,
}

impl AdvancementDisplay {
    fn encode_body(&self, out: &mut Vec<u8>) {
        self.title.encode_body(out);
        self.description.encode_body(out);
        self.icon.encode_body(out);
        write_varint(self.frame.id(), out);
        let mut flags: i32 = 0;
        if self.background.is_some() {
            flags |= 0x01;
        }
        if self.show_toast {
            flags |= 0x02;
        }
        if self.hidden {
            flags |= 0x04;
        }
        out.extend_from_slice(&flags.to_be_bytes());
        if let Some(bg) = &self.background {
            encode_string(bg, out);
        }
    }

    fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (title, mut off) = AdvancementText::decode_body(buf)?;
        let (description, n) = AdvancementText::decode_body(&buf[off..])?;
        off += n;
        let (icon, n) = AdvancementIcon::decode_body(&buf[off..])?;
        off += n;
        let (frame_id, n) = read_varint(&buf[off..])?;
        off += n;
        let frame = AdvancementFrame::decode(frame_id)?;
        if buf.len() < off + 4 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let flags = i32::from_be_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]);
        off += 4;
        if flags & !0x07 != 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let background = if flags & 0x01 != 0 {
            let (bg, n) = decode_string(&buf[off..])?;
            off += n;
            Some(bg)
        } else {
            None
        };
        Ok((
            Self {
                title,
                description,
                icon,
                frame,
                background,
                show_toast: flags & 0x02 != 0,
                hidden: flags & 0x04 != 0,
            },
            off,
        ))
    }
}

/// 单条新增定义（`AdvancementHolder` + 26.3 的 per-advancement x/y）。
#[derive(Debug, Clone, PartialEq)]
pub struct AdvancementDefinition {
    pub id: String,
    pub parent: Option<String>,
    pub display: Option<AdvancementDisplay>,
    pub requirements: Vec<Vec<String>>,
    pub send_telemetry: bool,
    pub x: f32,
    pub y: f32,
}

impl AdvancementDefinition {
    fn encode_body(&self, out: &mut Vec<u8>) {
        encode_string(&self.id, out);
        match &self.parent {
            Some(p) => {
                write_bool(true, out);
                encode_string(p, out);
            }
            None => write_bool(false, out),
        }
        match &self.display {
            Some(d) => {
                write_bool(true, out);
                d.encode_body(out);
            }
            None => write_bool(false, out),
        }
        write_varint(self.requirements.len() as i32, out);
        for group in &self.requirements {
            write_varint(group.len() as i32, out);
            for name in group {
                encode_string(name, out);
            }
        }
        write_bool(self.send_telemetry, out);
        // 26.3：位置在 holder 之后（PositionedAdvancement），不在 display 内。
        write_f32_be(self.x, out);
        write_f32_be(self.y, out);
    }

    fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (id, mut off) = decode_string(buf)?;
        let (has_parent, n) = read_bool(&buf[off..]).map_err(|_| ProtocolError::UnexpectedEof)?;
        off += n;
        let parent = if has_parent {
            let (p, n) = decode_string(&buf[off..])?;
            off += n;
            Some(p)
        } else {
            None
        };
        let (has_display, n) = read_bool(&buf[off..]).map_err(|_| ProtocolError::UnexpectedEof)?;
        off += n;
        let display = if has_display {
            let (d, n) = AdvancementDisplay::decode_body(&buf[off..])?;
            off += n;
            Some(d)
        } else {
            None
        };
        let (group_count, n) = read_varint(&buf[off..])?;
        off += n;
        check_count(group_count)?;
        let mut requirements = Vec::with_capacity(group_count as usize);
        for _ in 0..group_count {
            let (size, n) = read_varint(&buf[off..])?;
            off += n;
            check_count(size)?;
            let mut group = Vec::with_capacity(size as usize);
            for _ in 0..size {
                let (name, n) = decode_string(&buf[off..])?;
                off += n;
                group.push(name);
            }
            requirements.push(group);
        }
        let (send_telemetry, n) =
            read_bool(&buf[off..]).map_err(|_| ProtocolError::UnexpectedEof)?;
        off += n;
        let (x, n) = read_f32_be(&buf[off..])?;
        off += n;
        let (y, n) = read_f32_be(&buf[off..])?;
        off += n;
        Ok((Self { id, parent, display, requirements, send_telemetry, x, y }, off))
    }
}

/// 单 criterion 进度：名 + 可选达成时间（epoch-milli）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdvancementCriterionProgress {
    pub name: String,
    pub date_ms: Option<i64>,
}

/// 单成就进度（`AdvancementProgress` map 的一条）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdvancementProgressEntry {
    pub id: String,
    pub criteria: Vec<AdvancementCriterionProgress>,
}

/// S2C UpdateAdvancements（0x85）：reset + added + removed + progress + show。
#[derive(Debug, Clone, PartialEq)]
pub struct UpdateAdvancements {
    pub reset: bool,
    pub added: Vec<AdvancementDefinition>,
    pub removed: Vec<String>,
    pub progress: Vec<AdvancementProgressEntry>,
    pub show_advancements: bool,
}

impl UpdateAdvancements {
    /// Join 首包形态：reset 清客户端旧树 + 全量 added + 已得进度。
    pub fn join(added: Vec<AdvancementDefinition>, progress: Vec<AdvancementProgressEntry>) -> Self {
        Self { reset: true, added, removed: Vec::new(), progress, show_advancements: true }
    }

    /// 增量形态：只发变化的进度（不带定义）。
    pub fn progress_only(progress: Vec<AdvancementProgressEntry>) -> Self {
        Self { reset: false, added: Vec::new(), removed: Vec::new(), progress, show_advancements: true }
    }

    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_bool(self.reset, out);
        write_varint(self.added.len() as i32, out);
        for def in &self.added {
            def.encode_body(out);
        }
        write_varint(self.removed.len() as i32, out);
        for id in &self.removed {
            encode_string(id, out);
        }
        write_varint(self.progress.len() as i32, out);
        for entry in &self.progress {
            encode_string(&entry.id, out);
            write_varint(entry.criteria.len() as i32, out);
            for crit in &entry.criteria {
                encode_string(&crit.name, out);
                match crit.date_ms {
                    Some(ms) => {
                        write_bool(true, out);
                        out.extend_from_slice(&ms.to_be_bytes());
                    }
                    None => write_bool(false, out),
                }
            }
        }
        write_bool(self.show_advancements, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (reset, mut off) = read_bool(buf).map_err(|_| ProtocolError::UnexpectedEof)?;
        let (count, n) = read_varint(&buf[off..])?;
        off += n;
        check_count(count)?;
        let mut added = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let (def, n) = AdvancementDefinition::decode_body(&buf[off..])?;
            off += n;
            added.push(def);
        }
        let (count, n) = read_varint(&buf[off..])?;
        off += n;
        check_count(count)?;
        let mut removed = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let (id, n) = decode_string(&buf[off..])?;
            off += n;
            removed.push(id);
        }
        let (count, n) = read_varint(&buf[off..])?;
        off += n;
        check_count(count)?;
        let mut progress = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let (id, n) = decode_string(&buf[off..])?;
            off += n;
            let (ccount, n) = read_varint(&buf[off..])?;
            off += n;
            check_count(ccount)?;
            let mut criteria = Vec::with_capacity(ccount as usize);
            for _ in 0..ccount {
                let (name, n) = decode_string(&buf[off..])?;
                off += n;
                let (has_date, n) =
                    read_bool(&buf[off..]).map_err(|_| ProtocolError::UnexpectedEof)?;
                off += n;
                let date_ms = if has_date {
                    if buf.len() < off + 8 {
                        return Err(ProtocolError::UnexpectedEof);
                    }
                    let ms = i64::from_be_bytes(buf[off..off + 8].try_into().unwrap());
                    off += 8;
                    Some(ms)
                } else {
                    None
                };
                criteria.push(AdvancementCriterionProgress { name, date_ms });
            }
            progress.push(AdvancementProgressEntry { id, criteria });
        }
        let (show_advancements, n) =
            read_bool(&buf[off..]).map_err(|_| ProtocolError::UnexpectedEof)?;
        off += n;
        Ok((Self { reset, added, removed, progress, show_advancements }, off))
    }
}

/// UpdateAdvancements 打成完整线包。
pub fn encode_update_advancements_packet(v: &UpdateAdvancements, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_UPDATE_ADVANCEMENTS_S2C_ID, &body, out);
}

fn check_count(count: i32) -> Result<(), ProtocolError> {
    if count < 0 || count > MAX_ADVANCEMENT_COUNT {
        return Err(ProtocolError::UnexpectedEof);
    }
    Ok(())
}

/// 纯文本 component 编码（无名 StringTag；与 SystemChat/记分板同写器）。
fn encode_component_plain(text: &str, out: &mut Vec<u8>) {
    out.push(crate::packets::nbt::TAG_STRING);
    crate::packets::nbt::NbtTag::String(text.to_string()).write_payload(out);
}

/// 纯文本 component 解码（非 StringTag 直接拒绝，不错位整条流）。
fn decode_component_plain(buf: &[u8]) -> Result<(String, usize), ProtocolError> {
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
    use crate::read_varint;

    fn sample_display() -> AdvancementDisplay {
        AdvancementDisplay {
            title: AdvancementText::translate("advancements.story.root.title"),
            description: AdvancementText::translate("advancements.story.root.description"),
            icon: AdvancementIcon { item_id: 9, count: 1 },
            frame: AdvancementFrame::Task,
            background: Some("minecraft:gui/advancements/backgrounds/stone".into()),
            show_toast: false,
            hidden: false,
        }
    }

    fn sample_def() -> AdvancementDefinition {
        AdvancementDefinition {
            id: "minecraft:story/root".into(),
            parent: None,
            display: Some(sample_display()),
            requirements: vec![vec!["crafting_table".into()]],
            send_telemetry: true,
            x: 0.0,
            y: 1.75,
        }
    }

    #[test]
    fn update_advancements_id_is_0x85_from_generated_table() {
        assert_eq!(PLAY_UPDATE_ADVANCEMENTS_S2C_ID, 133);
        assert_eq!(PLAY_UPDATE_ADVANCEMENTS_S2C_ID, 0x85);
        assert_eq!(
            mc_registry::packet_id_in("clientbound.play", "update_advancements"),
            Some(133)
        );
        assert_eq!(
            (ADVANCEMENT_FRAME_TASK, ADVANCEMENT_FRAME_CHALLENGE, ADVANCEMENT_FRAME_GOAL),
            (0, 1, 2)
        );
    }

    #[test]
    fn join_form_definition_and_progress_roundtrip_and_framed() {
        // Join 形态：reset=true + 1 条带 display 定义 + 1 条进度（含日期/无日期各一）。
        let v = UpdateAdvancements {
            reset: true,
            added: vec![sample_def()],
            removed: vec![],
            progress: vec![AdvancementProgressEntry {
                id: "minecraft:story/root".into(),
                criteria: vec![
                    AdvancementCriterionProgress { name: "crafting_table".into(), date_ms: Some(1_700_000_000_000) },
                    AdvancementCriterionProgress { name: "other".into(), date_ms: None },
                ],
            }],
            show_advancements: true,
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body[0], 0x01, "reset=true first byte");
        let (got, used) = UpdateAdvancements::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // framed 包号 133。
        let mut pkt = Vec::new();
        encode_update_advancements_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_UPDATE_ADVANCEMENTS_S2C_ID);
        assert_eq!(id, 0x85);
        assert_eq!(UpdateAdvancements::decode_body(&pkt[n + m..]).unwrap().0, v);
    }

    #[test]
    fn progress_only_and_removed_forms_roundtrip() {
        // 增量形态：reset=false、added 空、removed 清单 + 进度。
        let v = UpdateAdvancements {
            reset: false,
            added: vec![],
            removed: vec!["minecraft:story/root".into(), "minecraft:story/mine_stone".into()],
            progress: vec![AdvancementProgressEntry {
                id: "minecraft:story/mine_stone".into(),
                criteria: vec![AdvancementCriterionProgress {
                    name: "get_stone".into(),
                    date_ms: Some(42),
                }],
            }],
            show_advancements: false,
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body[0], 0x00, "reset=false first byte");
        let (got, used) = UpdateAdvancements::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // 空包（四计数全零）合法。
        let empty = UpdateAdvancements::progress_only(vec![]);
        let mut eb = Vec::new();
        empty.encode_body(&mut eb);
        assert_eq!(eb, vec![0x00, 0x00, 0x00, 0x00, 0x01]);
        assert_eq!(UpdateAdvancements::decode_body(&eb).unwrap().0, empty);
        // 无 display、无 parent 的定义 roundtrip（recipes 类隐藏条目形态）。
        let hidden = UpdateAdvancements::join(
            vec![AdvancementDefinition {
                id: "minecraft:recipes/root".into(),
                parent: None,
                display: None,
                requirements: vec![],
                send_telemetry: false,
                x: 0.0,
                y: 0.0,
            }],
            vec![],
        );
        let mut hb = Vec::new();
        hidden.encode_body(&mut hb);
        assert_eq!(UpdateAdvancements::decode_body(&hb).unwrap().0, hidden);
        // Plain 文本（非 translate）roundtrip。
        let mut plain = sample_display();
        plain.title = AdvancementText::plain("Hello");
        plain.frame = AdvancementFrame::Goal;
        plain.background = None;
        plain.show_toast = true;
        plain.hidden = true;
        let pv = UpdateAdvancements::join(
            vec![AdvancementDefinition { display: Some(plain), ..sample_def() }],
            vec![],
        );
        let mut pb = Vec::new();
        pv.encode_body(&mut pb);
        assert_eq!(UpdateAdvancements::decode_body(&pb).unwrap().0, pv);
    }

    #[test]
    fn rejects_unknown_frame_flags_patch_and_truncation() {
        let v = UpdateAdvancements::join(vec![sample_def()], vec![]);
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert!(UpdateAdvancements::decode_body(&[]).is_err());
        // 逐字节截断全部拒绝。
        for cut in 1..body.len() {
            assert!(UpdateAdvancements::decode_body(&body[..cut]).is_err(), "cut {cut}");
        }
        // 未知 frame（3/-1）：重编码带坏 frame 的定义直接断言拒绝。
        for bad in [3i32, -1, 99] {
            let bad_def = sample_def();
            // frame 无 setter 外的构造：用 encode 后改字节不稳定，改走 decode 侧手拼。
            let mut b = Vec::new();
            write_bool(true, &mut b);
            write_varint(1, &mut b);
            encode_string(&bad_def.id, &mut b);
            write_bool(false, &mut b);
            write_bool(true, &mut b);
            bad_def.display.as_ref().unwrap().title.encode_body(&mut b);
            bad_def.display.as_ref().unwrap().description.encode_body(&mut b);
            bad_def.display.as_ref().unwrap().icon.encode_body(&mut b);
            write_varint(bad, &mut b);
            assert!(UpdateAdvancements::decode_body(&b).is_err(), "frame {bad}");
        }
        // 非空 icon 补丁（added=1…）拒绝：手拼到 icon 后截断补丁计数。
        {
            let mut b = Vec::new();
            write_bool(true, &mut b);
            write_varint(1, &mut b);
            encode_string("minecraft:story/root", &mut b);
            write_bool(false, &mut b);
            write_bool(true, &mut b);
            sample_display().title.encode_body(&mut b);
            sample_display().description.encode_body(&mut b);
            write_varint(9, &mut b);
            write_varint(1, &mut b);
            write_varint(1, &mut b); // added=1 非空补丁 → 拒绝（不猜载荷形状）
            write_varint(0, &mut b);
            assert!(UpdateAdvancements::decode_body(&b).is_err(), "non-empty icon patch");
        }
        // flags 高位（0x08）拒绝。
        {
            let mut b = Vec::new();
            write_bool(true, &mut b);
            write_varint(1, &mut b);
            encode_string("minecraft:story/root", &mut b);
            write_bool(false, &mut b);
            write_bool(true, &mut b);
            let d = sample_display();
            d.title.encode_body(&mut b);
            d.description.encode_body(&mut b);
            d.icon.encode_body(&mut b);
            write_varint(0, &mut b);
            b.extend_from_slice(&8i32.to_be_bytes());
            assert!(UpdateAdvancements::decode_body(&b).is_err(), "flags high bit");
        }
        // 负计数拒绝。
        let mut neg = vec![0x01];
        write_varint(-1, &mut neg);
        assert!(UpdateAdvancements::decode_body(&neg).is_err(), "negative added count");
        // 非 translate/string 的 component（compound 带 style 键）拒绝。
        {
            let mut b = Vec::new();
            write_bool(true, &mut b);
            write_varint(1, &mut b);
            encode_string("minecraft:story/root", &mut b);
            write_bool(false, &mut b);
            write_bool(true, &mut b);
            b.push(crate::packets::nbt::TAG_COMPOUND);
            crate::packets::nbt::NbtTag::compound(vec![
                ("translate", crate::packets::nbt::NbtTag::String("k".into())),
                ("color", crate::packets::nbt::NbtTag::String("red".into())),
            ])
            .write_payload(&mut b);
            assert!(UpdateAdvancements::decode_body(&b).is_err(), "compound with extra key");
        }
    }
}
