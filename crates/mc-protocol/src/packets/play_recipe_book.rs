//! play_recipe_book: P83 配方书 S2C（只兼容 26.3/777）。
//!
//! 口径（Pumpkin 只读参照，未提交进仓库；本任务是**最小可用**，不是全特性）：
//! - 包号：本仓库 `data/777/packets.json`（`clientbound.play/recipe_book_add` = 75
//!   = `0x4B`，`recipe_book_remove` = 76 = `0x4C`，`recipe_book_settings` = 77 =
//!   `0x4D`）。ID 由 `mc-registry` 生成表编译期派生，不手写字节。
//! - Settings 包体（Pumpkin `recipe_book_settings.rs::CRecipeBookSettings` 全文真值）：
//!   8 bool，顺序 crafting_open/filtering、furnace_open/filtering、
//!   blast_furnace_open/filtering、smoker_open/filtering。本服 Join 只发全关
//!  （`default_closed`，8×`0x00`）。
//! - Add/Remove 包体：**2026-11-30 真机已证伪** —— 原版 `recipe_book_add` 解码器
//!   拒绝本服格式（`DecoderException: Failed to decode packet
//!   'clientbound/minecraft:recipe_book_add'`，`Caused by: IllegalArgumentException:
//!   No value with id 11`，见 `debug/disconnect-2026-11-30_*.log`）。
//!   jar 真值（`26.3.jar`，`javap -c` 直读，未混淆）：
//!   `ClientboundRecipeBookAddPacket = (entries: List<Entry>, replace: bool)`，
//!   线序 **[entries...][replace]**（replace 殿后，本服旧格式写反而是错的）；
//!   `Entry = (contents: RecipeDisplayEntry, flags: u8)`（**无 name、无 category 裸字段**）；
//!   `RecipeDisplayEntry = (id: RecipeDisplayId VarInt, display: RecipeDisplay 类型派发,
//!   group: OptionalVarInt, category: category注册表id, craftingRequirements:
//!   optional(list(Ingredient)))`；display/slot 均为类型注册表派发（各带 craftingStation
//!   等完整字段），不是裸 VarInt id。本服旧格式（replace 先行 + name/category/display/flags
//!   自定形）在第一条目即错位，客户端把 `acacia_boat` 的名长 11 当注册表 id 读而崩溃。
//!   在 P93 按以上真值重写 codecs 之前，**Join 只发空 Add（replace=true + 0 条目，
//!   体 `[0x00, 0x01]`，任意布局下精确消费且可解）**，配方书回到 P83 前的空白行为，
//!   先保证能进服。`recipe_book_add_entries()` 1185 构建器保留（P93 真格式的表→展示
//!   映射直接复用，单测继续 pin 住 1185/分类分布）。
//! - 类型 id id 表（旧 Pumpkin 口径，已证伪，仅供 P93 重写参考，不再上路）：
//!   display 0 shapeless / 1 shaped / 2 furnace；slot 0 empty / 1 any_fuel /
//!   4 item / 5 item_stack / 10 composite；entry flags `0x01` notification /
//!   `0x02` highlight；category 0..12。
//! - 未知 display/slot 类型、越界 category（>12）、flags 非低 2 位一律整包拒绝
//!   （P81/P82 同口径：形状跳不过，报错不断流错位）。本拒绝只作用本服解码与测试，
//!   不改变 Pumpkin/原版行为。
//! - Remove：本服最小口径 = 条目名数组（Pumpkin 线上是 display-id VarInt 数组，
//!   本服为可读性用人名，偏差已标出；服务端当前不下发，编解码先行）。
//! - 残留：`place_ghost_recipe`（0x40，C2S 占位回包触发的服务端回显）不做；
//!   `update_recipes`（0x88 全量同步注册表）见 `play_update_recipes`（P92 已补）；
//!   category 细分（P92 已按原版 JSON 真值填 building/redstone/equipment/misc，不再全 3）。

use crate::packets::codec::{
    decode_string, encode_packet, encode_string, read_bool, write_bool,
};
use crate::{read_varint, write_varint, ProtocolError};

/// S2C RecipeBook Add：`recipe_book_add`（777 clientbound play = 75 = 0x4B）。
pub const PLAY_RECIPE_BOOK_ADD_S2C_ID: i32 =
    super::packet_id("clientbound.play", "recipe_book_add");
/// S2C RecipeBook Remove：`recipe_book_remove`（777 clientbound play = 76 = 0x4C）。
pub const PLAY_RECIPE_BOOK_REMOVE_S2C_ID: i32 =
    super::packet_id("clientbound.play", "recipe_book_remove");
/// S2C RecipeBook Settings：`recipe_book_settings`（777 clientbound play = 77 = 0x4D）。
pub const PLAY_RECIPE_BOOK_SETTINGS_S2C_ID: i32 =
    super::packet_id("clientbound.play", "recipe_book_settings");

/// display type 0：无序（shapeless）。
pub const RECIPE_DISPLAY_SHAPELESS: i32 = 0;
/// display type 1：定形（shaped，带宽高 + w*h 格）。
pub const RECIPE_DISPLAY_SHAPED: i32 = 1;
/// display type 2：炉子系（furnace/blast/smoker/campfire 共用形状）。
pub const RECIPE_DISPLAY_FURNACE: i32 = 2;

/// slot type 0：空格。
pub const SLOT_DISPLAY_EMPTY: i32 = 0;
/// slot type 1：任意燃料（炉子燃料格）。
pub const SLOT_DISPLAY_ANY_FUEL: i32 = 1;
/// slot type 4：单个物品（VarInt item id）。
pub const SLOT_DISPLAY_ITEM: i32 = 4;
/// slot type 5：物品栈（VarInt item id + VarInt count）。
pub const SLOT_DISPLAY_ITEM_STACK: i32 = 5;
/// slot type 10：多选一（VarInt 人数 + 裸物品 id 数组，逐个隐含 type=4，不嵌套）。
pub const SLOT_DISPLAY_COMPOSITE: i32 = 10;

/// entry flags `0x01`：客户端 toast 通知。
pub const RECIPE_ENTRY_NOTIFICATION: u8 = 0x01;
/// entry flags `0x02`：高亮新配方。
pub const RECIPE_ENTRY_HIGHLIGHT: u8 = 0x02;
/// entry flags 合法掩码（低 2 位；其它位出现整包拒绝）。
pub const RECIPE_ENTRY_KNOWN_FLAGS: u8 = 0x03;

/// category 0：crafting building。
pub const RECIPE_CATEGORY_CRAFTING_BUILDING: i32 = 0;
/// category 1：crafting redstone。
pub const RECIPE_CATEGORY_CRAFTING_REDSTONE: i32 = 1;
/// category 2：crafting equipment。
pub const RECIPE_CATEGORY_CRAFTING_EQUIPMENT: i32 = 2;
/// category 3：crafting misc（P92 前 Join 下发的 1185 条统一填此值；P92 起按原版 JSON 真值细分）。
pub const RECIPE_CATEGORY_CRAFTING_MISC: i32 = 3;
/// category 4：furnace food。
pub const RECIPE_CATEGORY_FURNACE_FOOD: i32 = 4;
/// category 5：furnace blocks。
pub const RECIPE_CATEGORY_FURNACE_BLOCKS: i32 = 5;
/// category 6：furnace misc。
pub const RECIPE_CATEGORY_FURNACE_MISC: i32 = 6;
/// category 7：blast furnace blocks。
pub const RECIPE_CATEGORY_BLAST_FURNACE_BLOCKS: i32 = 7;
/// category 8：blast furnace misc。
pub const RECIPE_CATEGORY_BLAST_FURNACE_MISC: i32 = 8;
/// category 9：smoker food。
pub const RECIPE_CATEGORY_SMOKER_FOOD: i32 = 9;
/// category 12：campfire（10/11 无定义，跳过）。
pub const RECIPE_CATEGORY_CAMPFIRE: i32 = 12;
/// category 合法上界（含；解码时 `>12` 整包拒绝）。
pub const RECIPE_CATEGORY_MAX: i32 = 12;

/// 定形显示边长上界（原版工作台 3x3；解码时宽高须落在 1..=3）。
pub const RECIPE_SHAPED_MAX_SIDE: i32 = 3;

/// 槽位展示：type VarInt + 按 type 的载荷（见模块头类型 id 表）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotDisplay {
    Empty,
    AnyFuel,
    Item(i32),
    ItemStack { item: i32, count: i32 },
    Composite(Vec<i32>),
}

impl SlotDisplay {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        match self {
            SlotDisplay::Empty => write_varint(SLOT_DISPLAY_EMPTY, out),
            SlotDisplay::AnyFuel => write_varint(SLOT_DISPLAY_ANY_FUEL, out),
            SlotDisplay::Item(item) => {
                write_varint(SLOT_DISPLAY_ITEM, out);
                write_varint(*item, out);
            }
            SlotDisplay::ItemStack { item, count } => {
                write_varint(SLOT_DISPLAY_ITEM_STACK, out);
                write_varint(*item, out);
                write_varint(*count, out);
            }
            SlotDisplay::Composite(items) => {
                write_varint(SLOT_DISPLAY_COMPOSITE, out);
                write_varint(items.len() as i32, out);
                for item in items {
                    write_varint(*item, out);
                }
            }
        }
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (ty, mut off) = read_varint(buf)?;
        match ty {
            SLOT_DISPLAY_EMPTY => Ok((SlotDisplay::Empty, off)),
            SLOT_DISPLAY_ANY_FUEL => Ok((SlotDisplay::AnyFuel, off)),
            SLOT_DISPLAY_ITEM => {
                let (item, n) = read_varint(&buf[off..])?;
                off += n;
                Ok((SlotDisplay::Item(item), off))
            }
            SLOT_DISPLAY_ITEM_STACK => {
                let (item, n) = read_varint(&buf[off..])?;
                off += n;
                let (count, n) = read_varint(&buf[off..])?;
                off += n;
                // 产物栈恒有数量；0/负数不是合法展示，整包拒绝。
                if count < 1 {
                    return Err(ProtocolError::UnexpectedEof);
                }
                Ok((SlotDisplay::ItemStack { item, count }, off))
            }
            SLOT_DISPLAY_COMPOSITE => {
                let (n, m) = read_varint(&buf[off..])?;
                off += m;
                // 空 composite 无意义（Pumpkin 口径单成员退化为 item），拒绝。
                if n < 1 {
                    return Err(ProtocolError::UnexpectedEof);
                }
                let mut items = Vec::with_capacity(n as usize);
                for _ in 0..n {
                    let (item, m) = read_varint(&buf[off..])?;
                    off += m;
                    items.push(item);
                }
                Ok((SlotDisplay::Composite(items), off))
            }
            // 2/3/6..9 等未实现 slot 类型：形状跳不过，整包拒绝。
            _ => Err(ProtocolError::UnexpectedEof),
        }
    }
}

/// 配方展示：display VarInt + 按 type 的载荷 + （条目层）flags。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecipeDisplay {
    Shapeless { ingredients: Vec<SlotDisplay>, result: SlotDisplay },
    Shaped { width: i32, height: i32, slots: Vec<SlotDisplay>, result: SlotDisplay },
    Furnace { ingredient: SlotDisplay, fuel: SlotDisplay, result: SlotDisplay },
}

impl RecipeDisplay {
    fn type_id(&self) -> i32 {
        match self {
            RecipeDisplay::Shapeless { .. } => RECIPE_DISPLAY_SHAPELESS,
            RecipeDisplay::Shaped { .. } => RECIPE_DISPLAY_SHAPED,
            RecipeDisplay::Furnace { .. } => RECIPE_DISPLAY_FURNACE,
        }
    }

    fn encode_payload(&self, out: &mut Vec<u8>) {
        match self {
            RecipeDisplay::Shapeless { ingredients, result } => {
                write_varint(ingredients.len() as i32, out);
                for ing in ingredients {
                    ing.encode_body(out);
                }
                result.encode_body(out);
            }
            RecipeDisplay::Shaped { width, height, slots, result } => {
                write_varint(*width, out);
                write_varint(*height, out);
                for s in slots {
                    s.encode_body(out);
                }
                result.encode_body(out);
            }
            RecipeDisplay::Furnace { ingredient, fuel, result } => {
                ingredient.encode_body(out);
                fuel.encode_body(out);
                result.encode_body(out);
            }
        }
    }

    fn decode_payload(
        ty: i32,
        buf: &[u8],
    ) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        match ty {
            RECIPE_DISPLAY_SHAPELESS => {
                let (n, m) = read_varint(buf)?;
                off += m;
                if n < 0 {
                    return Err(ProtocolError::UnexpectedEof);
                }
                let mut ingredients = Vec::with_capacity(n as usize);
                for _ in 0..n {
                    let (s, m) = SlotDisplay::decode_body(&buf[off..])?;
                    off += m;
                    ingredients.push(s);
                }
                let (result, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                Ok((RecipeDisplay::Shapeless { ingredients, result }, off))
            }
            RECIPE_DISPLAY_SHAPED => {
                let (w, m) = read_varint(buf)?;
                off += m;
                let (h, m) = read_varint(&buf[off..])?;
                off += m;
                // 定形边长 1..=3（原版工作台上限）；越界整包拒绝。
                if w < 1 || w > RECIPE_SHAPED_MAX_SIDE || h < 1 || h > RECIPE_SHAPED_MAX_SIDE {
                    return Err(ProtocolError::UnexpectedEof);
                }
                let mut slots = Vec::with_capacity((w * h) as usize);
                for _ in 0..w * h {
                    let (s, m) = SlotDisplay::decode_body(&buf[off..])?;
                    off += m;
                    slots.push(s);
                }
                let (result, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                Ok((RecipeDisplay::Shaped { width: w, height: h, slots, result }, off))
            }
            RECIPE_DISPLAY_FURNACE => {
                let (ingredient, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                let (fuel, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                let (result, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                Ok((RecipeDisplay::Furnace { ingredient, fuel, result }, off))
            }
            // 未知 display type 整包拒绝（字段形状无从得知，跳不过）。
            _ => Err(ProtocolError::UnexpectedEof),
        }
    }
}

/// 配方书条目：name + category + display + flags。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeBookEntry {
    pub name: String,
    pub category: i32,
    pub display: RecipeDisplay,
    pub flags: u8,
}

impl RecipeBookEntry {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        encode_string(&self.name, out);
        write_varint(self.category, out);
        write_varint(self.display.type_id(), out);
        out.push(self.flags);
        self.display.encode_payload(out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (name, mut off) = decode_string(buf)?;
        let (category, m) = read_varint(&buf[off..])?;
        off += m;
        // category 只认 0..=12（10/11 未定义但落在界内，按 Pumpkin 表透传）。
        if category < 0 || category > RECIPE_CATEGORY_MAX {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (ty, m) = read_varint(&buf[off..])?;
        off += m;
        if buf.len() < off + 1 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let flags = buf[off];
        off += 1;
        // flags 只认低 2 位（notification/highlight）；其它位整包拒绝。
        if flags & !RECIPE_ENTRY_KNOWN_FLAGS != 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (display, m) = RecipeDisplay::decode_payload(ty, &buf[off..])?;
        off += m;
        Ok((Self { name, category, display, flags }, off))
    }
}

/// S2C RecipeBookAdd（0x4B）：条目数组 + replace（**真序 entries 先行、replace 殿后**，
/// jar `ClientboundRecipeBookAddPacket.STREAM_CODEC` 真值；2026-11-30 前曾写反，已修正）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeBookAdd {
    pub replace: bool,
    pub entries: Vec<RecipeBookEntry>,
}

impl RecipeBookAdd {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entries.len() as i32, out);
        for e in &self.entries {
            e.encode_body(out);
        }
        write_bool(self.replace, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (count, mut off) = read_varint(buf)?;
        if count < 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut entries = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let (e, m) = RecipeBookEntry::decode_body(&buf[off..])?;
            off += m;
            entries.push(e);
        }
        let (replace, m) =
            read_bool(&buf[off..]).map_err(|_| ProtocolError::UnexpectedEof)?;
        off += m;
        Ok((Self { replace, entries }, off))
    }
}

/// RecipeBookAdd 打成完整线包（供服务端/测试模拟服务端）。
pub fn encode_recipe_book_add_packet(v: &RecipeBookAdd, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_RECIPE_BOOK_ADD_S2C_ID, &body, out);
}

/// S2C RecipeBookRemove（0x4C）：条目名数组（本服口径；Pumpkin 侧是 display-id 数组，见模块头）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeBookRemove {
    pub names: Vec<String>,
}

impl RecipeBookRemove {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.names.len() as i32, out);
        for n in &self.names {
            encode_string(n, out);
        }
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (count, mut off) = read_varint(buf)?;
        if count < 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut names = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let (n, m) = decode_string(&buf[off..])?;
            off += m;
            names.push(n);
        }
        Ok((Self { names }, off))
    }
}

/// RecipeBookRemove 打成完整线包。
pub fn encode_recipe_book_remove_packet(v: &RecipeBookRemove, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_RECIPE_BOOK_REMOVE_S2C_ID, &body, out);
}

/// S2C RecipeBookSettings（0x4D）：8 bool，Pumpkin 顺序
///（crafting 开/过滤、furnace 开/过滤、blast 开/过滤、smoker 开/过滤）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecipeBookSettings {
    pub crafting_open: bool,
    pub crafting_filtering: bool,
    pub furnace_open: bool,
    pub furnace_filtering: bool,
    pub blast_furnace_open: bool,
    pub blast_furnace_filtering: bool,
    pub smoker_open: bool,
    pub smoker_filtering: bool,
}

impl RecipeBookSettings {
    /// Join 下发形状：全关（过滤关闭，行为单测锁定）。
    pub const fn default_closed() -> Self {
        Self {
            crafting_open: false,
            crafting_filtering: false,
            furnace_open: false,
            furnace_filtering: false,
            blast_furnace_open: false,
            blast_furnace_filtering: false,
            smoker_open: false,
            smoker_filtering: false,
        }
    }

    /// P92 Join 下发形状：crafting_open 翻 true（绿书默认展开，过滤保持关闭）。
    /// 原版客户端无全量 UpdateRecipes 时配方书为空，open=true 让有条目时默认可见。
    pub const fn default_crafting_open() -> Self {
        Self {
            crafting_open: true,
            crafting_filtering: false,
            furnace_open: false,
            furnace_filtering: false,
            blast_furnace_open: false,
            blast_furnace_filtering: false,
            smoker_open: false,
            smoker_filtering: false,
        }
    }

    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_bool(self.crafting_open, out);
        write_bool(self.crafting_filtering, out);
        write_bool(self.furnace_open, out);
        write_bool(self.furnace_filtering, out);
        write_bool(self.blast_furnace_open, out);
        write_bool(self.blast_furnace_filtering, out);
        write_bool(self.smoker_open, out);
        write_bool(self.smoker_filtering, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        if buf.len() < 8 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut off = 0;
        let mut next = || {
            let (b, m) = read_bool(&buf[off..]).map_err(|_| ProtocolError::UnexpectedEof)?;
            off += m;
            Ok::<bool, ProtocolError>(b)
        };
        let v = Self {
            crafting_open: next()?,
            crafting_filtering: next()?,
            furnace_open: next()?,
            furnace_filtering: next()?,
            blast_furnace_open: next()?,
            blast_furnace_filtering: next()?,
            smoker_open: next()?,
            smoker_filtering: next()?,
        };
        Ok((v, off))
    }
}

/// RecipeBookSettings 打成完整线包。
pub fn encode_recipe_book_settings_packet(v: &RecipeBookSettings, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_RECIPE_BOOK_SETTINGS_S2C_ID, &body, out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::codec::decode_packet_id;
    use crate::read_varint;

    #[test]
    fn recipe_book_ids_are_0x4b_0x4c_0x4d() {
        assert_eq!(PLAY_RECIPE_BOOK_ADD_S2C_ID, 75);
        assert_eq!(PLAY_RECIPE_BOOK_ADD_S2C_ID, 0x4B);
        assert_eq!(PLAY_RECIPE_BOOK_REMOVE_S2C_ID, 76);
        assert_eq!(PLAY_RECIPE_BOOK_REMOVE_S2C_ID, 0x4C);
        assert_eq!(PLAY_RECIPE_BOOK_SETTINGS_S2C_ID, 77);
        assert_eq!(PLAY_RECIPE_BOOK_SETTINGS_S2C_ID, 0x4D);
        assert_eq!(mc_registry::packet_id_in("clientbound.play", "recipe_book_add"), Some(75));
        assert_eq!(mc_registry::packet_id_in("clientbound.play", "recipe_book_remove"), Some(76));
        assert_eq!(mc_registry::packet_id_in("clientbound.play", "recipe_book_settings"), Some(77));
        // 类型 id 表与 Pumpkin 常量同值（猜字节关闭的锚点）。
        assert_eq!((RECIPE_DISPLAY_SHAPELESS, RECIPE_DISPLAY_SHAPED, RECIPE_DISPLAY_FURNACE), (0, 1, 2));
        assert_eq!((SLOT_DISPLAY_EMPTY, SLOT_DISPLAY_ANY_FUEL, SLOT_DISPLAY_ITEM,
            SLOT_DISPLAY_ITEM_STACK, SLOT_DISPLAY_COMPOSITE), (0, 1, 4, 5, 10));
        assert_eq!((RECIPE_ENTRY_NOTIFICATION, RECIPE_ENTRY_HIGHLIGHT, RECIPE_ENTRY_KNOWN_FLAGS), (0x01, 0x02, 0x03));
        assert_eq!((RECIPE_CATEGORY_CRAFTING_BUILDING, RECIPE_CATEGORY_CRAFTING_REDSTONE,
            RECIPE_CATEGORY_CRAFTING_EQUIPMENT, RECIPE_CATEGORY_CRAFTING_MISC), (0, 1, 2, 3));
        assert_eq!((RECIPE_CATEGORY_FURNACE_FOOD, RECIPE_CATEGORY_FURNACE_BLOCKS,
            RECIPE_CATEGORY_FURNACE_MISC), (4, 5, 6));
        assert_eq!((RECIPE_CATEGORY_BLAST_FURNACE_BLOCKS, RECIPE_CATEGORY_BLAST_FURNACE_MISC,
            RECIPE_CATEGORY_SMOKER_FOOD, RECIPE_CATEGORY_CAMPFIRE), (7, 8, 9, 12));
    }

    #[test]
    fn settings_all_closed_is_8_zero_bytes() {
        // Join 下发形状：8×0x00（Pumpkin 顺序，见模块头）。
        let v = RecipeBookSettings::default_closed();
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body, vec![0u8; 8]);
        let (got, used) = RecipeBookSettings::decode_body(&body).unwrap();
        assert_eq!(used, 8);
        assert_eq!(got, v);
        assert!(!got.crafting_open && !got.crafting_filtering);
        assert!(!got.furnace_open && !got.furnace_filtering);
        assert!(!got.blast_furnace_open && !got.blast_furnace_filtering);
        assert!(!got.smoker_open && !got.smoker_filtering);
        // framed 包号 0x4D。
        let mut pkt = Vec::new();
        encode_recipe_book_settings_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_RECIPE_BOOK_SETTINGS_S2C_ID);
        assert_eq!(id, 0x4D);
        assert_eq!(RecipeBookSettings::decode_body(&pkt[n + m..]).unwrap().0, v);
        // 截断（0..8 前缀）与非法 bool 值（0x02）全部拒绝。
        for cut in 0..8 {
            assert!(RecipeBookSettings::decode_body(&body[..cut]).is_err(), "cut {cut}");
        }
        let mut bad = body.clone();
        bad[3] = 0x02;
        assert!(RecipeBookSettings::decode_body(&bad).is_err());
    }

    #[test]
    fn settings_mixed_pattern_roundtrips_in_pumpkin_order() {
        // 位置敏感：逐个开，证明顺序不是“8 个一样的 bool”。
        let v = RecipeBookSettings {
            crafting_open: true, crafting_filtering: false,
            furnace_open: true, furnace_filtering: false,
            blast_furnace_open: true, blast_furnace_filtering: false,
            smoker_open: true, smoker_filtering: false,
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body, vec![1, 0, 1, 0, 1, 0, 1, 0]);
        assert_eq!(RecipeBookSettings::decode_body(&body).unwrap().0, v);
    }

    #[test]
    fn settings_crafting_open_is_1_0_then_6_zeros() {
        // P92 Join 下发形状：crafting_open=true，其余全关（含 filtering 全关）。
        let v = RecipeBookSettings::default_crafting_open();
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body, vec![1, 0, 0, 0, 0, 0, 0, 0]);
        assert!(v.crafting_open && !v.crafting_filtering);
        assert!(!v.furnace_open && !v.furnace_filtering);
        assert!(!v.blast_furnace_open && !v.blast_furnace_filtering);
        assert!(!v.smoker_open && !v.smoker_filtering);
        assert_eq!(RecipeBookSettings::decode_body(&body).unwrap().0, v);
    }

    #[test]
    fn add_minimal_body_is_byte_exact() {
        // replace=true + 1 条（name "ab"，category 3，shapeless，flags 0，
        // 1 料 item(4,id=1)，产物 item_stack(5,id=2,count=1)），共 14B。
        // 真序：[count][entries...][replace]（jar 真值；旧格式曾把 replace 放首字节）。
        let v = RecipeBookAdd {
            replace: true,
            entries: vec![RecipeBookEntry {
                name: "ab".into(),
                category: RECIPE_CATEGORY_CRAFTING_MISC,
                display: RecipeDisplay::Shapeless {
                    ingredients: vec![SlotDisplay::Item(1)],
                    result: SlotDisplay::ItemStack { item: 2, count: 1 },
                },
                flags: 0,
            }],
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body, vec![
            0x01, 0x02, b'a', b'b', 0x03, 0x00, 0x00,
            0x01, 0x04, 0x01, 0x05, 0x02, 0x01, 0x01,
        ]);
        let (got, used) = RecipeBookAdd::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // framed 包号 0x4B。
        let mut pkt = Vec::new();
        encode_recipe_book_add_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_RECIPE_BOOK_ADD_S2C_ID);
        assert_eq!(id, 0x4B);
        assert_eq!(RecipeBookAdd::decode_body(&pkt[n + m..]).unwrap().0, v);
    }

    #[test]
    fn add_roundtrips_all_display_and_slot_shapes() {
        let v = RecipeBookAdd {
            replace: false,
            entries: vec![
                RecipeBookEntry {
                    name: "shaped_door".into(),
                    category: RECIPE_CATEGORY_CRAFTING_BUILDING,
                    display: RecipeDisplay::Shaped {
                        width: 2, height: 3,
                        slots: vec![
                            SlotDisplay::Item(10), SlotDisplay::Item(10),
                            SlotDisplay::Composite(vec![11, 12]),
                            SlotDisplay::Item(11),
                            SlotDisplay::Empty, SlotDisplay::Empty,
                        ],
                        result: SlotDisplay::ItemStack { item: 20, count: 3 },
                    },
                    flags: RECIPE_ENTRY_NOTIFICATION | RECIPE_ENTRY_HIGHLIGHT,
                },
                RecipeBookEntry {
                    name: "smelted".into(),
                    category: RECIPE_CATEGORY_FURNACE_FOOD,
                    display: RecipeDisplay::Furnace {
                        ingredient: SlotDisplay::Item(30),
                        fuel: SlotDisplay::AnyFuel,
                        result: SlotDisplay::ItemStack { item: 31, count: 1 },
                    },
                    flags: RECIPE_ENTRY_NOTIFICATION,
                },
                RecipeBookEntry {
                    name: "camp".into(),
                    category: RECIPE_CATEGORY_CAMPFIRE,
                    display: RecipeDisplay::Shapeless {
                        ingredients: vec![],
                        result: SlotDisplay::Item(40),
                    },
                    flags: 0,
                },
            ],
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = RecipeBookAdd::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // 空 Add（replace=true + 0 条目）：Join 下发形状，体 `[0x00, 0x01]`。
        // 原版按真序 [count=0][replace] 精确消费（P93 真格式落地前保底可解）。
        let empty = RecipeBookAdd { replace: true, entries: vec![] };
        let mut eb = Vec::new();
        empty.encode_body(&mut eb);
        assert_eq!(eb, vec![0x00, 0x01]);
        assert_eq!(RecipeBookAdd::decode_body(&eb).unwrap().0, empty);
    }

    #[test]
    fn add_rejects_unknown_types_and_malformed_bodies() {
        let good = RecipeBookAdd {
            replace: true,
            entries: vec![RecipeBookEntry {
                name: "x".into(),
                category: 3,
                display: RecipeDisplay::Shapeless {
                    ingredients: vec![SlotDisplay::Item(1)],
                    result: SlotDisplay::Item(2),
                },
                flags: 0,
            }],
        };
        let mut body = Vec::new();
        good.encode_body(&mut body);
        assert!(RecipeBookAdd::decode_body(&[]).is_err());
        // 未知 display type（3 / 99）：整包拒绝。
        for bad_ty in [3i32, 6, 99, -1] {
            let mut b = body.clone();
            // display type 字节位置：count(0) + namelen(1) + "x"(2) + category(3) = 4。
            let mut tmp = Vec::new();
            write_varint(bad_ty, &mut tmp);
            b.splice(4..5, tmp);
            assert!(RecipeBookAdd::decode_body(&b).is_err(), "display {bad_ty}");
        }
        // 未知 slot type（2 / 3 / 6 / 99）：整包拒绝。
        for bad_slot in [2i32, 3, 6, 99] {
            let mut b = body.clone();
            let mut tmp = Vec::new();
            write_varint(bad_slot, &mut tmp);
            // slot type 字节位置：首个 ingredient 的 type（索引 7）。
            b.splice(7..8, tmp);
            assert!(RecipeBookAdd::decode_body(&b).is_err(), "slot {bad_slot}");
        }
        // category 越界（13 / -1）与 flags 高位（0x04 / 0xFF）整包拒绝。
        for (idx, bad) in [(3u8, 13i32), (3, -1)] {
            let mut b = body.clone();
            let mut tmp = Vec::new();
            write_varint(bad, &mut tmp);
            b.splice(idx as usize..idx as usize + 1, tmp);
            assert!(RecipeBookAdd::decode_body(&b).is_err(), "category {bad}");
        }
        for bad_flag in [0x04u8, 0x08, 0xFF] {
            let mut b = body.clone();
            b[5] = bad_flag; // flags 字节位置
            assert!(RecipeBookAdd::decode_body(&b).is_err(), "flags {bad_flag:#04x}");
        }
        // item_stack count=0、空 composite、定形边长越界、负人数：全部拒绝。
        assert!(SlotDisplay::decode_body(&[0x05, 0x01, 0x00]).is_err());
        assert!(SlotDisplay::decode_body(&[0x0A, 0x00]).is_err());
        // 拼一个“宽=4”的 shaped 条目（display 1 + w 4，超 3x3 上界）。
        let mut shaped_bad = vec![0x01];
        shaped_bad.extend_from_slice(&[0x01, b'y', 0x03, 0x01, 0x00]);
        shaped_bad.extend_from_slice(&[0x04, 0x00, 0x00, 0x00, 0x00, 0x00]);
        assert!(RecipeBookAdd::decode_body(&shaped_bad).is_err());
        let mut neg = Vec::new();
        write_varint(-1, &mut neg);
        assert!(RecipeBookAdd::decode_body(&neg).is_err());
        // 逐字节截断全部拒绝（末字节除外，已在全长覆盖）。
        for cut in 1..body.len() {
            assert!(RecipeBookAdd::decode_body(&body[..cut]).is_err(), "cut {cut}");
        }
    }

    #[test]
    fn remove_roundtrips_names_and_rejects_garbage() {
        let v = RecipeBookRemove { names: vec!["acacia_boat".into(), "stone".into()] };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body[0], 0x02);
        let (got, used) = RecipeBookRemove::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        let empty = RecipeBookRemove { names: vec![] };
        let mut eb = Vec::new();
        empty.encode_body(&mut eb);
        assert_eq!(eb, vec![0x00]);
        assert_eq!(RecipeBookRemove::decode_body(&eb).unwrap().0, empty);
        // framed 包号 0x4C。
        let mut pkt = Vec::new();
        encode_recipe_book_remove_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_RECIPE_BOOK_REMOVE_S2C_ID);
        assert_eq!(id, 0x4C);
        assert_eq!(RecipeBookRemove::decode_body(&pkt[n + m..]).unwrap().0, v);
        // 负人数 / 截断拒绝。
        let mut neg = Vec::new();
        write_varint(-2, &mut neg);
        assert!(RecipeBookRemove::decode_body(&neg).is_err());
        assert!(RecipeBookRemove::decode_body(&[]).is_err());
        assert!(RecipeBookRemove::decode_body(&body[..body.len() - 1]).is_err());
    }
}
