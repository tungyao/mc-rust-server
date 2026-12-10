//! play_recipe_book: P93 配方书 S2C 真格式（只兼容 26.3/777）。
//!
//! 口径（26.3 反编译真值，mc-packet-reference 26.x verbatim + 本地 `26.3.jar` `javap -c` 交叉确认，
//! Pumpkin 只读参照，未提交进仓库）：
//! - 包号：`data/777/packets.json`（`clientbound.play/recipe_book_add` = 75 = `0x4B`，
//!   `recipe_book_remove` = 76 = `0x4C`，`recipe_book_settings` = 77 = `0x4D`）。
//!   ID 由 `mc-registry` 生成表编译期派生，不手写字节。
//! - Add 包体（`ClientboundRecipeBookAddPacket.STREAM_CODEC`）：
//!   `entries: List<Entry>` + `replace: bool`，线序 **[entries...][replace]**（replace 殿后）。
//!   `Entry = (contents: RecipeDisplayEntry, flags: u8)`（`FLAG_NOTIFICATION=1` / `FLAG_HIGHLIGHT=2`）。
//! - `RecipeDisplayEntry.STREAM_CODEC`（`RecipeDisplayEntry.java:19-31`）：
//!   `id: RecipeDisplayId`（`VAR_INT index`）+ `display: RecipeDisplay`（注册表派发）+
//!   `group: OPTIONAL_VAR_INT`（`0`=absent，否则 `index+1`，见 `ByteBufCodecs.java:118-120`）+
//!   `category: registry(RECIPE_BOOK_CATEGORY)`（VarInt 注册表 id）+
//!   `craftingRequirements: optional(list(Ingredient))`（bool + 有位时 `list`）。
//! - `RecipeDisplay.STREAM_CODEC`（`RecipeDisplay.java:14-15`）：`registry(RECIPE_DISPLAY)` 派发。
//!   注册表顺序即 `RecipeDisplays.bootstrap`（`RecipeDisplays.java:7-11`）：
//!   `crafting_shapeless=0` / `crafting_shaped=1` / `furnace=2` / `stonecutter=3` / `smithing=4`。
//! - `SlotDisplay.STREAM_CODEC`（`SlotDisplay.java:39-40`）：`registry(SLOT_DISPLAY)` 派发。
//!   注册表顺序即 `SlotDisplays.bootstrap`（`SlotDisplays.java:7-17`）：
//!   `empty=0` / `any_fuel=1` / `with_any_potion=2` / `only_with_component=3` / `item=4` /
//!   `item_stack=5` / `tag=6` / `dyed=7` / `smithing_trim=8` / `with_remainder=9` / `composite=10`。
//!   旧实现把 tag 料编成 `composite(10)`（成员裸物品数组），真值是 `tag(6)`（HolderSet）。
//!   旧 `0/1/4/5/10` 与真值恰好同值，P93 起 tag 走 6，composite 只用于嵌套 SlotDisplay 列表。
//! - `ShapedCraftingRecipeDisplay.STREAM_CODEC`（`ShapedCraftingRecipeDisplay.java:24-36`）：
//!   `width VAR_INT` + `height VAR_INT` + `ingredients list(SlotDisplay)` +
//!   `result SlotDisplay` + `craftingStation SlotDisplay`。
//! - `ShapelessCraftingRecipeDisplay.STREAM_CODEC`（`ShapelessCraftingRecipeDisplay.java:20-28`）：
//!   `ingredients list` + `result` + `craftingStation`。
//! - `FurnaceRecipeDisplay.STREAM_CODEC`（`FurnaceRecipeDisplay.java:24-38`）：
//!   `ingredient` + `fuel` + `result` + `craftingStation` + `duration VAR_INT` + `experience FLOAT BE`。
//! - `StonecutterRecipeDisplay`：`input` + `result` + `craftingStation`。
//! - `SmithingRecipeDisplay`：`template` + `base` + `addition` + `result` + `craftingStation`。
//! - `Ingredient.CONTENTS_STREAM_CODEC`（`Ingredient.java:27-28`）：`holderSet(ITEM)`，
//!   即 `ByteBufCodecs.holderSet`（`ByteBufCodecs.java:698-733`）：直接列表形为
//!   `VarInt(N+1)` + N 个 `Holder<Item>`；具名形为 `VarInt(0)` + `Identifier`。
//!   `Holder<Item>` 即 `Item.STREAM_CODEC`（`Item.java:117`）= `holderRegistry(ITEM)` = VarInt 物品注册表 id。
//!   P98 起两种形态都支持编解码（[`HolderSet`]）：服务端对“成员集恰等于某个原版
//!   item 标签”的配料发具名形（客户端经 Configuration 期 UpdateTags 的
//!   `minecraft:item` 标签表解析，与 vanilla `Ingredient.display()` 同口径），
//!   其余（单物品/选项列表）发直接形；具体标签名表在 `mc-network::recipe_book`。
//! - P98 新增两包（均 26.3 wiki + go-mcjava 26.3 codec + vanilla 26.3 反编译三方确认）：
//!   C2S `place_recipe`（serverbound 39 = `0x27`）= `containerId VarInt` +
//!   `recipeDisplayId VarInt` + `useMaxItems bool`（玩家点配方书条目）；
//!   S2C `place_ghost_recipe`（clientbound 64 = `0x40`）= `containerId VarInt` +
//!   `RecipeDisplay`（服务端真填失败时通知 UI 显示幽灵预览，见 `PlaceGhostRecipe`）。
//! - `RecipeDisplayEntry.group` 的 `OptionalInt` 按 `unpackRecipeInfo`（`RecipeManager.java:187-218`）
//!   语义：组串为空 → absent（线 `0x00`）；否则按表序首次出现分配 `0,1,2...`（线 `index+1`）。
//! - `craftingRequirements` 按同函数：special → `None`（线 `0x00`）；否则
//!   `Some(placementInfo.ingredients())`（shapeless 全料 / shaped 非空格；线 `0x01` + 列表）。
//! - `RecipeDisplayId` 即 `index`（`RecipeDisplayId.java:8-10`）：VarInt 顺序号（本服按表序 `0..1185`）。
//! - `category` 注册表顺序即 `RecipeBookCategories` 静态注册序
//!   （`RecipeBookCategories.java:7-19`）：`crafting_building_blocks=0` / `crafting_redstone=1` /
//!   `crafting_equipment=2` / `crafting_misc=3` / `furnace_food=4` / `furnace_blocks=5` /
//!   `furnace_misc=6` / `blast_furnace_blocks=7` / `blast_furnace_misc=8` / `smoker_food=9` /
//!   `stonecutter=10` / `smithing=11` / `campfire=12`。本服 crafting 四页 `0..3` 与真值一致。
//! - `ItemStackTemplate.STREAM_CODEC`（`ItemStackTemplate.java:30-38`）：
//!   `item Holder` + `count VAR_INT` + `components DataComponentPatch`。
//!   空补丁即 `VarInt(0)` + `VarInt(0)`（`DataComponentPatch.java:90-94`），本服产物恒空补丁。
//! - Remove 包体（`ClientboundRecipeBookRemovePacket.STREAM_CODEC`）：`list(RecipeDisplayId)`，
//!   即 `VarInt 条数` + 逐个 VarInt id。旧实现是条目名数组，已按真值修正（服务端当前不下发）。
//! - Settings 包体（`CRecipeBookSettings`）：8 bool（crafting 开/过滤、furnace 开/过滤、
//!   blast 开/过滤、smoker 开/过滤），与旧实现一致，不动。
//!
//! 偏差声明（刻意最小可用）：
//! - Tag 的 HolderSet 直接/具名两形都支持（P98）；具名形要求标签名非空，
//!   直接形空集与负数条目拒绝（`Ingredient` 不能为空集，vanilla 同口径）。
//!   服务端只对“成员集恰等于原版 item 标签”的 28 组发具名形，其余保持直接形
//!   （选项列表配料在 vanilla 里本就是直接 HolderSet）。
//! - `ItemStackSlotDisplay` 只支持空补丁（`0,0`）；非空补丁解码拒绝（本服产物恒无组分）。
//! - `Stonecutter`/`Smithing` display 只做编解码对称（生产包只有 crafting `0/1`，单测覆盖）。
//! - 未知 display/slot 类型、越界 category（>12）、未知 component/pattern id 整包拒绝
//!   （P81/P82 同口径：形状跳不过，报错不断流错位）。

use crate::packets::codec::{
    decode_string, encode_packet, encode_string, read_bool, read_f32_be, write_bool, write_f32_be,
};
use crate::{read_varint, write_varint, ProtocolError};

/// S2C RecipeBook Add：`recipe_book_add`（777 clientbound play = 75 = 0x4B）。
pub const PLAY_RECIPE_BOOK_ADD_S2C_ID: i32 =
    super::packet_id("clientbound.play", "recipe_book_add");
/// S2C RecipeBook Remove：`recipe_book_remove`（777 clientbound play = 76 = 0x4C，真形为 display-id 数组）。
pub const PLAY_RECIPE_BOOK_REMOVE_S2C_ID: i32 =
    super::packet_id("clientbound.play", "recipe_book_remove");
/// S2C RecipeBook Settings：`recipe_book_settings`（777 clientbound play = 77 = 0x4D）。
pub const PLAY_RECIPE_BOOK_SETTINGS_S2C_ID: i32 =
    super::packet_id("clientbound.play", "recipe_book_settings");
/// C2S PlaceRecipe：`place_recipe`（777 serverbound play = 39 = 0x27；玩家点配方书条目）。
pub const PLAY_PLACE_RECIPE_C2S_ID: i32 =
    super::packet_id("serverbound.play", "place_recipe");
/// S2C PlaceGhostRecipe：`place_ghost_recipe`（777 clientbound play = 64 = 0x40）。
pub const PLAY_PLACE_GHOST_RECIPE_S2C_ID: i32 =
    super::packet_id("clientbound.play", "place_ghost_recipe");

/// display type：crafting_shapeless（`RecipeDisplays.bootstrap` 第 0 个）。
pub const RECIPE_DISPLAY_SHAPELESS: i32 = 0;
/// display type：crafting_shaped（第 1 个）。
pub const RECIPE_DISPLAY_SHAPED: i32 = 1;
/// display type：furnace（第 2 个；熔炉/高炉/烟熏/营火共用形状）。
pub const RECIPE_DISPLAY_FURNACE: i32 = 2;
/// display type：stonecutter（第 3 个；生产包无条目，编解码对称保留）。
pub const RECIPE_DISPLAY_STONECUTTER: i32 = 3;
/// display type：smithing（第 4 个；生产包无条目，编解码对称保留）。
pub const RECIPE_DISPLAY_SMITHING: i32 = 4;

/// slot type：empty（`SlotDisplays.bootstrap` 第 0 个）。
pub const SLOT_DISPLAY_EMPTY: i32 = 0;
/// slot type：any_fuel（第 1 个）。
pub const SLOT_DISPLAY_ANY_FUEL: i32 = 1;
/// slot type：with_any_potion（第 2 个）。
pub const SLOT_DISPLAY_WITH_ANY_POTION: i32 = 2;
/// slot type：only_with_component（第 3 个）。
pub const SLOT_DISPLAY_ONLY_WITH_COMPONENT: i32 = 3;
/// slot type：item（第 4 个；Holder<Item> = VarInt 物品注册表 id）。
pub const SLOT_DISPLAY_ITEM: i32 = 4;
/// slot type：item_stack（第 5 个；ItemStackTemplate = item + count + 空补丁）。
pub const SLOT_DISPLAY_ITEM_STACK: i32 = 5;
/// slot type：tag（第 6 个；HolderSet<Item> 直接列表形；旧实现误用 composite(10)，P93 已修正）。
pub const SLOT_DISPLAY_TAG: i32 = 6;
/// slot type：dyed（第 7 个，demo）。
pub const SLOT_DISPLAY_DYED: i32 = 7;
/// slot type：smithing_trim（第 8 个，demo）。
pub const SLOT_DISPLAY_SMITHING_TRIM: i32 = 8;
/// slot type：with_remainder（第 9 个）。
pub const SLOT_DISPLAY_WITH_REMAINDER: i32 = 9;
/// slot type：composite（第 10 个；SlotDisplay 列表）。
pub const SLOT_DISPLAY_COMPOSITE: i32 = 10;

/// entry flags `0x01`：客户端 toast 通知。
pub const RECIPE_ENTRY_NOTIFICATION: u8 = 0x01;
/// entry flags `0x02`：高亮新配方。
pub const RECIPE_ENTRY_HIGHLIGHT: u8 = 0x02;
/// entry flags 合法掩码（低 2 位；其它位出现整包拒绝）。
pub const RECIPE_ENTRY_KNOWN_FLAGS: u8 = 0x03;

/// category 0：crafting_building_blocks（真注册表 id 0）。
pub const RECIPE_CATEGORY_CRAFTING_BUILDING: i32 = 0;
/// category 1：crafting_redstone。
pub const RECIPE_CATEGORY_CRAFTING_REDSTONE: i32 = 1;
/// category 2：crafting_equipment。
pub const RECIPE_CATEGORY_CRAFTING_EQUIPMENT: i32 = 2;
/// category 3：crafting_misc。
pub const RECIPE_CATEGORY_CRAFTING_MISC: i32 = 3;
/// category 4：furnace_food。
pub const RECIPE_CATEGORY_FURNACE_FOOD: i32 = 4;
/// category 5：furnace_blocks。
pub const RECIPE_CATEGORY_FURNACE_BLOCKS: i32 = 5;
/// category 6：furnace_misc。
pub const RECIPE_CATEGORY_FURNACE_MISC: i32 = 6;
/// category 7：blast_furnace_blocks。
pub const RECIPE_CATEGORY_BLAST_FURNACE_BLOCKS: i32 = 7;
/// category 8：blast_furnace_misc。
pub const RECIPE_CATEGORY_BLAST_FURNACE_MISC: i32 = 8;
/// category 9：smoker_food。
pub const RECIPE_CATEGORY_SMOKER_FOOD: i32 = 9;
/// category 10：stonecutter（真注册表 id 10；旧实现注释“10/11 无定义”有误，按真值修正）。
pub const RECIPE_CATEGORY_STONECUTTER: i32 = 10;
/// category 11：smithing（真注册表 id 11）。
pub const RECIPE_CATEGORY_SMITHING: i32 = 11;
/// category 12：campfire。
pub const RECIPE_CATEGORY_CAMPFIRE: i32 = 12;
/// category 合法上界（含；解码时 `>12` 整包拒绝）。
pub const RECIPE_CATEGORY_MAX: i32 = 12;

/// 定形显示边长上界（原版工作台 3x3；解码时宽高须落在 1..=3）。
pub const RECIPE_SHAPED_MAX_SIDE: i32 = 3;

/// HolderSet<Item>（`ByteBufCodecs.holderSet(ITEM)`，P98 双形）：直接列表形为
/// `VarInt(N+1)` + N 个 VarInt 物品 id；具名形为 `VarInt(0)` + `Identifier`
/// （String 编码的标签名，如 `minecraft:planks`）。两种都是合法 HolderSet，
/// 客户端对具名形按其标签注册表（Configuration 期 UpdateTags 下发的
/// `minecraft:item` 标签）解析成员。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HolderSet {
    /// 直接列表形：显式物品 id 列表（单物品/选项列表配料，vanilla 同口径）。
    Direct(Vec<i32>),
    /// 具名形：原版 item 标签名（如 `minecraft:planks`，不带 `#` 前缀）。
    Named(String),
}

impl HolderSet {
    /// 直接形便捷构造。
    pub fn direct(members: Vec<i32>) -> Self {
        HolderSet::Direct(members)
    }

    /// 具名形便捷构造（标签名不带 `#` 前缀）。
    pub fn named(name: impl Into<String>) -> Self {
        HolderSet::Named(name.into())
    }

    /// 直接形才有本地成员列表；具名形返回 `None`（成员须查标签表，本类型不解析）。
    pub fn members(&self) -> Option<&[i32]> {
        match self {
            HolderSet::Direct(m) => Some(m),
            HolderSet::Named(_) => None,
        }
    }

    pub fn encode_body(&self, out: &mut Vec<u8>) {
        match self {
            HolderSet::Direct(members) => {
                write_varint(members.len() as i32 + 1, out);
                for m in members {
                    write_varint(*m, out);
                }
            }
            HolderSet::Named(name) => {
                write_varint(0, out);
                encode_string(name, out);
            }
        }
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (n1, mut off) = read_varint(buf)?;
        if n1 == 0 {
            // 具名形（0 + Identifier）：标签名须非空（空名无从解析，整包拒绝）。
            let (name, m) = decode_string(&buf[off..])?;
            off += m;
            if name.is_empty() {
                return Err(ProtocolError::UnexpectedEof);
            }
            return Ok((HolderSet::Named(name), off));
        }
        let n = n1 - 1;
        if n < 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        // 空直接集（N=0，即线 `0x01`）是非法 Ingredient（"Ingredients can't be empty"），拒绝。
        if n == 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut out = Vec::with_capacity(n as usize);
        for _ in 0..n {
            let (item, m) = read_varint(&buf[off..])?;
            off += m;
            if item < 0 {
                return Err(ProtocolError::UnexpectedEof);
            }
            out.push(item);
        }
        Ok((HolderSet::Direct(out), off))
    }
}

/// OPTIONAL_VAR_INT（`ByteBufCodecs.java:118-120`）：`0`=absent，否则 `index+1`。
fn encode_optional_var_int(v: Option<i32>, out: &mut Vec<u8>) {
    match v {
        None => write_varint(0, out),
        Some(i) => write_varint(i + 1, out),
    }
}

fn decode_optional_var_int(buf: &[u8]) -> Result<(Option<i32>, usize), ProtocolError> {
    let (raw, n) = read_varint(buf)?;
    if raw < 0 {
        return Err(ProtocolError::UnexpectedEof);
    }
    if raw == 0 {
        Ok((None, n))
    } else {
        Ok((Some(raw - 1), n))
    }
}

/// 槽位展示：type VarInt（真注册表 id）+ 按 type 的载荷。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotDisplay {
    Empty,
    AnyFuel,
    WithAnyPotion(Box<SlotDisplay>),
    OnlyWithComponent { source: Box<SlotDisplay>, component: i32 },
    Item(i32),
    ItemStack { item: i32, count: i32 },
    Tag(HolderSet),
    Dyed { dye: Box<SlotDisplay>, target: Box<SlotDisplay> },
    SmithingTrim { base: Box<SlotDisplay>, material: Box<SlotDisplay>, pattern: i32 },
    WithRemainder { input: Box<SlotDisplay>, remainder: Box<SlotDisplay> },
    Composite(Vec<SlotDisplay>),
}

impl SlotDisplay {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        match self {
            SlotDisplay::Empty => write_varint(SLOT_DISPLAY_EMPTY, out),
            SlotDisplay::AnyFuel => write_varint(SLOT_DISPLAY_ANY_FUEL, out),
            SlotDisplay::WithAnyPotion(inner) => {
                write_varint(SLOT_DISPLAY_WITH_ANY_POTION, out);
                inner.encode_body(out);
            }
            SlotDisplay::OnlyWithComponent { source, component } => {
                write_varint(SLOT_DISPLAY_ONLY_WITH_COMPONENT, out);
                source.encode_body(out);
                write_varint(*component, out);
            }
            SlotDisplay::Item(item) => {
                write_varint(SLOT_DISPLAY_ITEM, out);
                write_varint(*item, out);
            }
            SlotDisplay::ItemStack { item, count } => {
                write_varint(SLOT_DISPLAY_ITEM_STACK, out);
                write_varint(*item, out);
                write_varint(*count, out);
                // 空 DataComponentPatch（DataComponentPatch.java:90-94）。
                write_varint(0, out);
                write_varint(0, out);
            }
            SlotDisplay::Tag(set) => {
                write_varint(SLOT_DISPLAY_TAG, out);
                set.encode_body(out);
            }
            SlotDisplay::Dyed { dye, target } => {
                write_varint(SLOT_DISPLAY_DYED, out);
                dye.encode_body(out);
                target.encode_body(out);
            }
            SlotDisplay::SmithingTrim { base, material, pattern } => {
                write_varint(SLOT_DISPLAY_SMITHING_TRIM, out);
                base.encode_body(out);
                material.encode_body(out);
                write_varint(*pattern, out);
            }
            SlotDisplay::WithRemainder { input, remainder } => {
                write_varint(SLOT_DISPLAY_WITH_REMAINDER, out);
                input.encode_body(out);
                remainder.encode_body(out);
            }
            SlotDisplay::Composite(items) => {
                write_varint(SLOT_DISPLAY_COMPOSITE, out);
                write_varint(items.len() as i32, out);
                for item in items {
                    item.encode_body(out);
                }
            }
        }
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (ty, mut off) = read_varint(buf)?;
        match ty {
            SLOT_DISPLAY_EMPTY => Ok((SlotDisplay::Empty, off)),
            SLOT_DISPLAY_ANY_FUEL => Ok((SlotDisplay::AnyFuel, off)),
            SLOT_DISPLAY_WITH_ANY_POTION => {
                let (inner, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                Ok((SlotDisplay::WithAnyPotion(Box::new(inner)), off))
            }
            SLOT_DISPLAY_ONLY_WITH_COMPONENT => {
                let (source, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                let (component, m) = read_varint(&buf[off..])?;
                off += m;
                if component < 0 {
                    return Err(ProtocolError::UnexpectedEof);
                }
                Ok((SlotDisplay::OnlyWithComponent { source: Box::new(source), component }, off))
            }
            SLOT_DISPLAY_ITEM => {
                let (item, n) = read_varint(&buf[off..])?;
                off += n;
                if item < 0 {
                    return Err(ProtocolError::UnexpectedEof);
                }
                Ok((SlotDisplay::Item(item), off))
            }
            SLOT_DISPLAY_ITEM_STACK => {
                let (item, n) = read_varint(&buf[off..])?;
                off += n;
                let (count, n) = read_varint(&buf[off..])?;
                off += n;
                if item < 0 || count < 1 {
                    return Err(ProtocolError::UnexpectedEof);
                }
                // 只支持空补丁（本服产物恒无组分；非空拒绝，见模块头）。
                let (add, n) = read_varint(&buf[off..])?;
                off += n;
                let (remove, n) = read_varint(&buf[off..])?;
                off += n;
                if add != 0 || remove != 0 {
                    return Err(ProtocolError::UnexpectedEof);
                }
                Ok((SlotDisplay::ItemStack { item, count }, off))
            }
            SLOT_DISPLAY_TAG => {
                let (set, m) = HolderSet::decode_body(&buf[off..])?;
                off += m;
                Ok((SlotDisplay::Tag(set), off))
            }
            SLOT_DISPLAY_DYED => {
                let (dye, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                let (target, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                Ok((SlotDisplay::Dyed { dye: Box::new(dye), target: Box::new(target) }, off))
            }
            SLOT_DISPLAY_SMITHING_TRIM => {
                let (base, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                let (material, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                let (pattern, m) = read_varint(&buf[off..])?;
                off += m;
                if pattern < 0 {
                    return Err(ProtocolError::UnexpectedEof);
                }
                Ok((SlotDisplay::SmithingTrim {
                    base: Box::new(base),
                    material: Box::new(material),
                    pattern,
                }, off))
            }
            SLOT_DISPLAY_WITH_REMAINDER => {
                let (input, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                let (remainder, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                Ok((SlotDisplay::WithRemainder {
                    input: Box::new(input),
                    remainder: Box::new(remainder),
                }, off))
            }
            SLOT_DISPLAY_COMPOSITE => {
                let (n, m) = read_varint(&buf[off..])?;
                off += m;
                if n < 1 {
                    return Err(ProtocolError::UnexpectedEof);
                }
                let mut items = Vec::with_capacity(n as usize);
                for _ in 0..n {
                    let (s, m) = SlotDisplay::decode_body(&buf[off..])?;
                    off += m;
                    items.push(s);
                }
                Ok((SlotDisplay::Composite(items), off))
            }
            _ => Err(ProtocolError::UnexpectedEof),
        }
    }
}

/// 配料（requirements 用）：裸 HolderSet（无外层 type id，直接/具名双形见 [`HolderSet`]）。
/// 与 `SlotDisplay::Tag` 同载荷，单独编解码以贴合 `Ingredient.CONTENTS_STREAM_CODEC`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ingredient(pub HolderSet);

impl Ingredient {
    /// 直接列表形配料（单物品或选项列表）。
    pub fn direct(members: Vec<i32>) -> Self {
        Ingredient(HolderSet::Direct(members))
    }

    /// 具名标签配料（`name` 为不带 `#` 的标签名，如 `minecraft:planks`）。
    pub fn named(name: impl Into<String>) -> Self {
        Ingredient(HolderSet::Named(name.into()))
    }

    /// 直接形的成员列表；具名形返回 `None`。
    pub fn members(&self) -> Option<&[i32]> {
        self.0.members()
    }

    pub fn encode_body(&self, out: &mut Vec<u8>) {
        self.0.encode_body(out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (set, n) = HolderSet::decode_body(buf)?;
        Ok((Self(set), n))
    }
}

/// 配方展示：display VarInt（真注册表 id）+ 按 type 的载荷（含 craftingStation）。
#[derive(Debug, Clone, PartialEq)]
pub enum RecipeDisplay {
    Shapeless { ingredients: Vec<SlotDisplay>, result: SlotDisplay, station: SlotDisplay },
    Shaped { width: i32, height: i32, slots: Vec<SlotDisplay>, result: SlotDisplay, station: SlotDisplay },
    Furnace {
        ingredient: SlotDisplay,
        fuel: SlotDisplay,
        result: SlotDisplay,
        station: SlotDisplay,
        duration: i32,
        experience: f32,
    },
    Stonecutter { input: SlotDisplay, result: SlotDisplay, station: SlotDisplay },
    Smithing {
        template: SlotDisplay,
        base: SlotDisplay,
        addition: SlotDisplay,
        result: SlotDisplay,
        station: SlotDisplay,
    },
}

impl RecipeDisplay {
    fn type_id(&self) -> i32 {
        match self {
            RecipeDisplay::Shapeless { .. } => RECIPE_DISPLAY_SHAPELESS,
            RecipeDisplay::Shaped { .. } => RECIPE_DISPLAY_SHAPED,
            RecipeDisplay::Furnace { .. } => RECIPE_DISPLAY_FURNACE,
            RecipeDisplay::Stonecutter { .. } => RECIPE_DISPLAY_STONECUTTER,
            RecipeDisplay::Smithing { .. } => RECIPE_DISPLAY_SMITHING,
        }
    }

    fn encode_payload(&self, out: &mut Vec<u8>) {
        match self {
            RecipeDisplay::Shapeless { ingredients, result, station } => {
                write_varint(ingredients.len() as i32, out);
                for ing in ingredients {
                    ing.encode_body(out);
                }
                result.encode_body(out);
                station.encode_body(out);
            }
            RecipeDisplay::Shaped { width, height, slots, result, station } => {
                write_varint(*width, out);
                write_varint(*height, out);
                write_varint(slots.len() as i32, out);
                for s in slots {
                    s.encode_body(out);
                }
                result.encode_body(out);
                station.encode_body(out);
            }
            RecipeDisplay::Furnace { ingredient, fuel, result, station, duration, experience } => {
                ingredient.encode_body(out);
                fuel.encode_body(out);
                result.encode_body(out);
                station.encode_body(out);
                write_varint(*duration, out);
                write_f32_be(*experience, out);
            }
            RecipeDisplay::Stonecutter { input, result, station } => {
                input.encode_body(out);
                result.encode_body(out);
                station.encode_body(out);
            }
            RecipeDisplay::Smithing { template, base, addition, result, station } => {
                template.encode_body(out);
                base.encode_body(out);
                addition.encode_body(out);
                result.encode_body(out);
                station.encode_body(out);
            }
        }
    }

    fn decode_payload(ty: i32, buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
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
                let (station, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                Ok((RecipeDisplay::Shapeless { ingredients, result, station }, off))
            }
            RECIPE_DISPLAY_SHAPED => {
                let (w, m) = read_varint(buf)?;
                off += m;
                let (h, m) = read_varint(&buf[off..])?;
                off += m;
                if w < 1 || w > RECIPE_SHAPED_MAX_SIDE || h < 1 || h > RECIPE_SHAPED_MAX_SIDE {
                    return Err(ProtocolError::UnexpectedEof);
                }
                let (n, m) = read_varint(&buf[off..])?;
                off += m;
                if n != w * h {
                    return Err(ProtocolError::UnexpectedEof);
                }
                let mut slots = Vec::with_capacity(n as usize);
                for _ in 0..n {
                    let (s, m) = SlotDisplay::decode_body(&buf[off..])?;
                    off += m;
                    slots.push(s);
                }
                let (result, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                let (station, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                Ok((RecipeDisplay::Shaped { width: w, height: h, slots, result, station }, off))
            }
            RECIPE_DISPLAY_FURNACE => {
                let (ingredient, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                let (fuel, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                let (result, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                let (station, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                let (duration, m) = read_varint(&buf[off..])?;
                off += m;
                if duration < 0 {
                    return Err(ProtocolError::UnexpectedEof);
                }
                let (experience, m) = read_f32_be(&buf[off..])?;
                off += m;
                Ok((RecipeDisplay::Furnace { ingredient, fuel, result, station, duration, experience }, off))
            }
            RECIPE_DISPLAY_STONECUTTER => {
                let (input, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                let (result, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                let (station, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                Ok((RecipeDisplay::Stonecutter { input, result, station }, off))
            }
            RECIPE_DISPLAY_SMITHING => {
                let (template, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                let (base, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                let (addition, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                let (result, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                let (station, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                Ok((RecipeDisplay::Smithing { template, base, addition, result, station }, off))
            }
            _ => Err(ProtocolError::UnexpectedEof),
        }
    }
}

/// 配方书条目：真形 `RecipeDisplayEntry`（id + display + group + category + requirements + flags）。
#[derive(Debug, Clone, PartialEq)]
pub struct RecipeBookEntry {
    pub id: i32,
    pub display: RecipeDisplay,
    pub group: Option<i32>,
    pub category: i32,
    pub requirements: Option<Vec<Ingredient>>,
    pub flags: u8,
}

impl RecipeBookEntry {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.id, out);
        write_varint(self.display.type_id(), out);
        self.display.encode_payload(out);
        encode_optional_var_int(self.group, out);
        write_varint(self.category, out);
        match &self.requirements {
            None => write_bool(false, out),
            Some(list) => {
                write_bool(true, out);
                write_varint(list.len() as i32, out);
                for ing in list {
                    ing.encode_body(out);
                }
            }
        }
        out.push(self.flags);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (id, mut off) = read_varint(buf)?;
        if id < 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (ty, m) = read_varint(&buf[off..])?;
        off += m;
        let (display, m) = RecipeDisplay::decode_payload(ty, &buf[off..])?;
        off += m;
        let (group, m) = decode_optional_var_int(&buf[off..])?;
        off += m;
        if let Some(g) = group {
            if g < 0 {
                return Err(ProtocolError::UnexpectedEof);
            }
        }
        let (category, m) = read_varint(&buf[off..])?;
        off += m;
        if category < 0 || category > RECIPE_CATEGORY_MAX {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (has_req, m) = read_bool(&buf[off..]).map_err(|_| ProtocolError::UnexpectedEof)?;
        off += m;
        let requirements = if has_req {
            let (n, m) = read_varint(&buf[off..])?;
            off += m;
            if n < 0 {
                return Err(ProtocolError::UnexpectedEof);
            }
            let mut list = Vec::with_capacity(n as usize);
            for _ in 0..n {
                let (ing, m) = Ingredient::decode_body(&buf[off..])?;
                off += m;
                list.push(ing);
            }
            Some(list)
        } else {
            None
        };
        if buf.len() < off + 1 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let flags = buf[off];
        off += 1;
        if flags & !RECIPE_ENTRY_KNOWN_FLAGS != 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        Ok((Self { id, display, group, category, requirements, flags }, off))
    }
}

/// S2C RecipeBookAdd（0x4B）：条目数组 + replace（真序 entries 先行、replace 殿后）。
#[derive(Debug, Clone, PartialEq)]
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

/// S2C RecipeBookRemove（0x4C）：真形 = display-id 数组（`list(RecipeDisplayId)`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeBookRemove {
    pub ids: Vec<i32>,
}

impl RecipeBookRemove {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.ids.len() as i32, out);
        for id in &self.ids {
            write_varint(*id, out);
        }
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (count, mut off) = read_varint(buf)?;
        if count < 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut ids = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let (id, m) = read_varint(&buf[off..])?;
            off += m;
            if id < 0 {
                return Err(ProtocolError::UnexpectedEof);
            }
            ids.push(id);
        }
        Ok((Self { ids }, off))
    }
}

/// RecipeBookRemove 打成完整线包。
pub fn encode_recipe_book_remove_packet(v: &RecipeBookRemove, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_RECIPE_BOOK_REMOVE_S2C_ID, &body, out);
}

/// S2C RecipeBookSettings（0x4D）：8 bool，顺序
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

/// C2S PlaceRecipe（0x27，P98）：玩家在打开的容器（背包窗口 0 = 2×2 / 工作台
/// 窗口 1 = 3×3）点配方书条目时发出。线格式（26.3 wiki `place_recipe`：Window ID
/// VarInt + Recipe ID VarInt + Make all Boolean；go-mcjava 26.3 `PlaceRecipe.Read`
/// 与 Pumpkin `SPlaceRecipe`（>=1.21.2 分支）三方一致）：
/// `containerId VarInt` + `recipeDisplayId VarInt`（= RecipeBookAdd 的条目 id，
/// 本服按表序 0..1185）+ `useMaxItems bool`（Shift 点按时为 true）。
/// 语义（vanilla `ServerPlaceRecipe`）：服务端先把配料真填进容器合成格
/// （材料不足则进幽灵路径，见 [`PlaceGhostRecipe`]）；本服按服务端权威合成
/// 口径落格并由既有同步结算结果槽。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaceRecipe {
    pub container_id: i32,
    pub recipe_display_id: i32,
    pub use_max_items: bool,
}

impl PlaceRecipe {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.container_id, out);
        write_varint(self.recipe_display_id, out);
        write_bool(self.use_max_items, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (container_id, mut off) = read_varint(buf)?;
        if container_id < 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (recipe_display_id, m) = read_varint(&buf[off..])?;
        off += m;
        if recipe_display_id < 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (use_max_items, m) =
            read_bool(&buf[off..]).map_err(|_| ProtocolError::UnexpectedEof)?;
        off += m;
        Ok((Self { container_id, recipe_display_id, use_max_items }, off))
    }
}

/// PlaceRecipe 打成完整线包（供测试模拟客户端）。
pub fn encode_place_recipe_packet(v: &PlaceRecipe, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_PLACE_RECIPE_C2S_ID, &body, out);
}

/// S2C PlaceGhostRecipe（0x40，P98）：对 C2S PlaceRecipe 的响应之一——服务端
/// 判定真填不可行（材料不足等）时发出，通知客户端 UI 把配方以幽灵（半透明
/// 预览）方式填进容器合成格，不占用真实物品、不结算结果。线格式（26.3 wiki
/// `place_ghost_recipe`：Window ID VarInt + Recipe Display；go-mcjava 26.3
/// `WritePlaceGhost` 与 vanilla 26.3 `ClientboundPlaceGhostRecipePacket`
/// `(containerId, RecipeDisplay)` 三方一致；RecipeDisplay 编解码复用本文件
/// 的注册表派发，与 RecipeBookAdd 条目里的 display 同形）。
/// 注：Pumpkin 的 `CPlaceGhostRecipe`（`u8 window + String recipe_id`）是
/// 1.21.2 之前的旧形状，与 26.3 真值不符，不采纳。
#[derive(Debug, Clone, PartialEq)]
pub struct PlaceGhostRecipe {
    pub container_id: i32,
    pub display: RecipeDisplay,
}

impl PlaceGhostRecipe {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.container_id, out);
        write_varint(self.display.type_id(), out);
        self.display.encode_payload(out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (container_id, mut off) = read_varint(buf)?;
        if container_id < 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (ty, m) = read_varint(&buf[off..])?;
        off += m;
        let (display, m) = RecipeDisplay::decode_payload(ty, &buf[off..])?;
        off += m;
        Ok((Self { container_id, display }, off))
    }
}

/// PlaceGhostRecipe 打成完整线包（供服务端/测试模拟服务端）。
pub fn encode_place_ghost_recipe_packet(v: &PlaceGhostRecipe, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_PLACE_GHOST_RECIPE_S2C_ID, &body, out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::codec::{decode_packet_id, decode_string, encode_string};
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
        // 类型 id 表与真注册表顺序同值（SlotDisplays/RecipeDisplays bootstrap 顺序）。
        assert_eq!((RECIPE_DISPLAY_SHAPELESS, RECIPE_DISPLAY_SHAPED, RECIPE_DISPLAY_FURNACE,
            RECIPE_DISPLAY_STONECUTTER, RECIPE_DISPLAY_SMITHING), (0, 1, 2, 3, 4));
        assert_eq!((SLOT_DISPLAY_EMPTY, SLOT_DISPLAY_ANY_FUEL, SLOT_DISPLAY_WITH_ANY_POTION,
            SLOT_DISPLAY_ONLY_WITH_COMPONENT, SLOT_DISPLAY_ITEM, SLOT_DISPLAY_ITEM_STACK,
            SLOT_DISPLAY_TAG, SLOT_DISPLAY_DYED, SLOT_DISPLAY_SMITHING_TRIM,
            SLOT_DISPLAY_WITH_REMAINDER, SLOT_DISPLAY_COMPOSITE), (0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10));
        assert_eq!((RECIPE_ENTRY_NOTIFICATION, RECIPE_ENTRY_HIGHLIGHT, RECIPE_ENTRY_KNOWN_FLAGS), (0x01, 0x02, 0x03));
        assert_eq!((RECIPE_CATEGORY_CRAFTING_BUILDING, RECIPE_CATEGORY_CRAFTING_REDSTONE,
            RECIPE_CATEGORY_CRAFTING_EQUIPMENT, RECIPE_CATEGORY_CRAFTING_MISC), (0, 1, 2, 3));
        assert_eq!((RECIPE_CATEGORY_FURNACE_FOOD, RECIPE_CATEGORY_FURNACE_BLOCKS,
            RECIPE_CATEGORY_FURNACE_MISC), (4, 5, 6));
        assert_eq!((RECIPE_CATEGORY_BLAST_FURNACE_BLOCKS, RECIPE_CATEGORY_BLAST_FURNACE_MISC,
            RECIPE_CATEGORY_SMOKER_FOOD, RECIPE_CATEGORY_STONECUTTER,
            RECIPE_CATEGORY_SMITHING, RECIPE_CATEGORY_CAMPFIRE), (7, 8, 9, 10, 11, 12));
    }

    #[test]
    fn settings_all_closed_is_8_zero_bytes() {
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
        let mut pkt = Vec::new();
        encode_recipe_book_settings_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_RECIPE_BOOK_SETTINGS_S2C_ID);
        assert_eq!(id, 0x4D);
        assert_eq!(RecipeBookSettings::decode_body(&pkt[n + m..]).unwrap().0, v);
        for cut in 0..8 {
            assert!(RecipeBookSettings::decode_body(&body[..cut]).is_err(), "cut {cut}");
        }
        let mut bad = body.clone();
        bad[3] = 0x02;
        assert!(RecipeBookSettings::decode_body(&bad).is_err());
    }

    #[test]
    fn settings_mixed_pattern_roundtrips_in_pumpkin_order() {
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
        let v = RecipeBookSettings::default_crafting_open();
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body, vec![1, 0, 0, 0, 0, 0, 0, 0]);
        assert!(v.crafting_open && !v.crafting_filtering);
        assert!(!got_furnace(&v));
        assert_eq!(RecipeBookSettings::decode_body(&body).unwrap().0, v);
    }

    fn got_furnace(v: &RecipeBookSettings) -> bool {
        v.furnace_open || v.furnace_filtering
    }

    #[test]
    fn true_entry_minimal_body_is_byte_exact() {
        // 真形最小条目：id=0 + display shapeless(0) + 1 个 Tag 料 + 结果 ItemStack + 工作台站 +
        // group=None(0x00) + category=3 + requirements=Some(1 个单物品 Ingredient) + flags=0。
        // Tag 单成员直接形：[type=6][N+1=2][item=1]；Ingredient 同载荷。
        // ItemStack：[type=5][item=2][count=1][add=0][remove=0]。
        let station = SlotDisplay::Item(405);
        let v = RecipeBookAdd {
            replace: true,
            entries: vec![RecipeBookEntry {
                id: 0,
                display: RecipeDisplay::Shapeless {
                    ingredients: vec![SlotDisplay::Tag(HolderSet::Direct(vec![1]))],
                    result: SlotDisplay::ItemStack { item: 2, count: 1 },
                    station,
                },
                group: None,
                category: RECIPE_CATEGORY_CRAFTING_MISC,
                requirements: Some(vec![Ingredient::direct(vec![1])]),
                flags: 0,
            }],
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body, vec![
            0x01, // count=1
            0x00, // id=0
            0x00, // display shapeless
            0x01, // 1 ingredient
            0x06, 0x02, 0x01, // Tag([1])
            0x05, 0x02, 0x01, 0x00, 0x00, // ItemStack(2x1)
            0x04, 0x95, 0x03, // Item(405): 405 = 3*128+21 -> VarInt 95 03
            0x00, // group=None
            0x03, // category misc
            0x01, // requirements Some
            0x01, // 1 ingredient
            0x02, 0x01, // HolderSet direct [1]
            0x00, // flags
            0x01, // replace=true
        ]);
        let (got, used) = RecipeBookAdd::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        let mut pkt = Vec::new();
        encode_recipe_book_add_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_RECIPE_BOOK_ADD_S2C_ID);
        assert_eq!(id, 0x4B);
        assert_eq!(RecipeBookAdd::decode_body(&pkt[n + m..]).unwrap().0, v);
    }

    #[test]
    fn true_entry_roundtrips_all_display_and_slot_shapes() {
        let station = SlotDisplay::Item(405);
        let v = RecipeBookAdd {
            replace: false,
            entries: vec![
                RecipeBookEntry {
                    id: 7,
                    display: RecipeDisplay::Shaped {
                        width: 2, height: 3,
                        slots: vec![
                            SlotDisplay::Tag(HolderSet::Direct(vec![10, 11])),
                            SlotDisplay::Item(10),
                            SlotDisplay::Empty,
                            SlotDisplay::Composite(vec![SlotDisplay::Item(11), SlotDisplay::Empty]),
                            SlotDisplay::WithAnyPotion(Box::new(SlotDisplay::Item(12))),
                            SlotDisplay::WithRemainder {
                                input: Box::new(SlotDisplay::Item(13)),
                                remainder: Box::new(SlotDisplay::Empty),
                            },
                        ],
                        result: SlotDisplay::ItemStack { item: 20, count: 3 },
                        station: station.clone(),
                    },
                    group: Some(2),
                    category: RECIPE_CATEGORY_CRAFTING_BUILDING,
                    requirements: Some(vec![Ingredient::direct(vec![10, 11]), Ingredient::direct(vec![10])]),
                    flags: RECIPE_ENTRY_NOTIFICATION | RECIPE_ENTRY_HIGHLIGHT,
                },
                RecipeBookEntry {
                    id: 8,
                    display: RecipeDisplay::Furnace {
                        ingredient: SlotDisplay::Tag(HolderSet::Direct(vec![30])),
                        fuel: SlotDisplay::AnyFuel,
                        result: SlotDisplay::ItemStack { item: 31, count: 1 },
                        station: SlotDisplay::Item(61),
                        duration: 200,
                        experience: 0.35,
                    },
                    group: None,
                    category: RECIPE_CATEGORY_FURNACE_FOOD,
                    requirements: Some(vec![Ingredient::direct(vec![30])]),
                    flags: RECIPE_ENTRY_NOTIFICATION,
                },
                RecipeBookEntry {
                    id: 9,
                    display: RecipeDisplay::Shapeless {
                        ingredients: vec![],
                        result: SlotDisplay::Item(40),
                        station: station.clone(),
                    },
                    group: None,
                    category: RECIPE_CATEGORY_CAMPFIRE,
                    requirements: None,
                    flags: 0,
                },
            ],
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = RecipeBookAdd::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        let empty = RecipeBookAdd { replace: true, entries: vec![] };
        let mut eb = Vec::new();
        empty.encode_body(&mut eb);
        assert_eq!(eb, vec![0x00, 0x01]);
        assert_eq!(RecipeBookAdd::decode_body(&eb).unwrap().0, empty);
    }

    #[test]
    fn true_entry_rejects_unknown_types_and_malformed_bodies() {
        let station = SlotDisplay::Item(405);
        let good = RecipeBookAdd {
            replace: true,
            entries: vec![RecipeBookEntry {
                id: 0,
                display: RecipeDisplay::Shapeless {
                    ingredients: vec![SlotDisplay::Tag(HolderSet::Direct(vec![1]))],
                    result: SlotDisplay::Item(2),
                    station,
                },
                group: None,
                category: 3,
                requirements: Some(vec![Ingredient::direct(vec![1])]),
                flags: 0,
            }],
        };
        let mut body = Vec::new();
        good.encode_body(&mut body);
        assert!(RecipeBookAdd::decode_body(&[]).is_err());
        // 未知 display type（5 / 99）：整包拒绝。
        // body 结构：[count][id][display_ty]... -> display_ty 在索引 2。
        for bad_ty in [5i32, 6, 99, -1] {
            let mut b = body.clone();
            let mut tmp = Vec::new();
            write_varint(bad_ty, &mut tmp);
            b.splice(2..3, tmp);
            assert!(RecipeBookAdd::decode_body(&b).is_err(), "display {bad_ty}");
        }
        // 未知 slot type（11 / 99）：整包拒绝（首个 ingredient 的 type，索引 4）。
        for bad_slot in [11i32, 99] {
            let mut b = body.clone();
            let mut tmp = Vec::new();
            write_varint(bad_slot, &mut tmp);
            // 首料 type 字节位置：count(0)+id(1)+display(2)+ingcount(3)=4。
            b.splice(4..5, tmp);
            assert!(RecipeBookAdd::decode_body(&b).is_err(), "slot {bad_slot}");
        }
        // 具名 Tag 截断拒绝：[06][00] 后没有 Identifier、或名字符串被截断。
        assert!(SlotDisplay::decode_body(&[0x06, 0x00]).is_err(), "named tag missing name");
        assert!(SlotDisplay::decode_body(&[0x06, 0x00, 0x05, b'a', b'b']).is_err(), "named tag truncated name");
        assert!(Ingredient::decode_body(&[0x00]).is_err(), "named ingredient missing name");
        // 空 Tag 直接集（N=0，即线 0x01）与空具名（[00][00]）拒绝（Ingredient 不能为空）。
        assert!(SlotDisplay::decode_body(&[0x06, 0x01]).is_err());
        assert!(SlotDisplay::decode_body(&[0x06, 0x00, 0x00]).is_err());
        assert!(Ingredient::decode_body(&[0x01]).is_err());
        // 非空补丁的 ItemStack 拒绝。
        assert!(SlotDisplay::decode_body(&[0x05, 0x01, 0x01, 0x01, 0x00]).is_err());
        // category 越界（13 / -1）与 flags 高位（0x04 / 0xFF）整包拒绝。
        for bad in [13i32, -1] {
            // 为避免硬编码索引漂移，这里重编码带坏 category 的条目直接断言拒绝。
            let mut bad_body = Vec::new();
            let mut bad_add = good.clone();
            bad_add.entries[0].category = bad;
            bad_add.encode_body(&mut bad_body);
            assert!(RecipeBookAdd::decode_body(&bad_body).is_err(), "category {bad}");
        }
        for bad_flag in [0x04u8, 0x08, 0xFF] {
            let mut bad_body = Vec::new();
            let mut bad_add = good.clone();
            bad_add.entries[0].flags = bad_flag;
            bad_add.encode_body(&mut bad_body);
            assert!(RecipeBookAdd::decode_body(&bad_body).is_err(), "flags {bad_flag:#04x}");
        }
        // shaped 宽高越界 / 格数与 w*h 不一致拒绝。
        {
            let shaped_bad = RecipeDisplay::Shaped {
                width: 4, height: 1,
                slots: vec![SlotDisplay::Empty; 4],
                result: SlotDisplay::Item(1),
                station: SlotDisplay::Item(405),
            };
            let mut bad_body = Vec::new();
            write_varint(4, &mut bad_body);
            shaped_bad.encode_payload(&mut bad_body);
            assert!(RecipeDisplay::decode_payload(1, &bad_body).is_err());
        }
        // 负人数 / 截断全部拒绝。
        let mut neg = Vec::new();
        write_varint(-1, &mut neg);
        assert!(RecipeBookAdd::decode_body(&neg).is_err());
        for cut in 1..body.len() {
            assert!(RecipeBookAdd::decode_body(&body[..cut]).is_err(), "cut {cut}");
        }
    }

    #[test]
    fn remove_roundtrips_ids_and_rejects_garbage() {
        // 真形：VarInt 条数 + 逐个 VarInt id。
        let v = RecipeBookRemove { ids: vec![0, 7, 1184] };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body[0], 0x03);
        let (got, used) = RecipeBookRemove::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        let empty = RecipeBookRemove { ids: vec![] };
        let mut eb = Vec::new();
        empty.encode_body(&mut eb);
        assert_eq!(eb, vec![0x00]);
        assert_eq!(RecipeBookRemove::decode_body(&eb).unwrap().0, empty);
        let mut pkt = Vec::new();
        encode_recipe_book_remove_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_RECIPE_BOOK_REMOVE_S2C_ID);
        assert_eq!(id, 0x4C);
        assert_eq!(RecipeBookRemove::decode_body(&pkt[n + m..]).unwrap().0, v);
        let mut neg = Vec::new();
        write_varint(-2, &mut neg);
        assert!(RecipeBookRemove::decode_body(&neg).is_err());
        assert!(RecipeBookRemove::decode_body(&[]).is_err());
        assert!(RecipeBookRemove::decode_body(&body[..body.len() - 1]).is_err());
        // 旧名数组格式不再上路：服务端从不下发 Remove，此处仅锁定真形 roundtrip。
        // 注：旧名载荷首字节是名长，恰好能被误读成“条数”（如 "acacia_boat" 首字节 0x0B
        // 会被读成 11 个 id），属于垃圾解析，不做兼容保证。
        let mut named = Vec::new();
        encode_string("acacia_boat", &mut named);
        let (garbage, _) = RecipeBookRemove::decode_body(&named).unwrap();
        assert_eq!(garbage.ids.len(), 11);
        assert_ne!(garbage.ids, v.ids);
        let _ = decode_string(&named);
    }

    #[test]
    fn named_holder_set_roundtrips_and_is_byte_exact() {
        // P98 具名形：Tag = [type 6][0x00][len]["minecraft:planks"]；Ingredient 同载荷脱type。
        let tag = SlotDisplay::Tag(HolderSet::Named("minecraft:planks".into()));
        let mut body = Vec::new();
        tag.encode_body(&mut body);
        let mut expect = vec![0x06, 0x00];
        encode_string("minecraft:planks", &mut expect);
        assert_eq!(body, expect);
        let (got, used) = SlotDisplay::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, tag);
        // Ingredient 具名 roundtrip + 与直接形互不混淆。
        let ing = Ingredient::named("minecraft:logs");
        let mut ib = Vec::new();
        ing.encode_body(&mut ib);
        assert_eq!(&ib[..2], &[0x00, 0x0E][..], "named prefix 0 + len(minecraft:logs)=14");
        let (igot, iused) = Ingredient::decode_body(&ib).unwrap();
        assert_eq!(iused, ib.len());
        assert_eq!(igot, ing);
        assert_eq!(igot.members(), None);
        assert_eq!(Ingredient::direct(vec![1, 2]).members(), Some(&[1, 2][..]));
        // Add 条目带具名 Tag + 具名 requirements 整体 roundtrip。
        let v = RecipeBookAdd {
            replace: true,
            entries: vec![RecipeBookEntry {
                id: 3,
                display: RecipeDisplay::Shapeless {
                    ingredients: vec![SlotDisplay::Tag(HolderSet::Named("minecraft:planks".into()))],
                    result: SlotDisplay::ItemStack { item: 9, count: 4 },
                    station: SlotDisplay::Item(405),
                },
                group: None,
                category: 3,
                requirements: Some(vec![Ingredient::named("minecraft:planks")]),
                flags: 0,
            }],
        };
        let mut ab = Vec::new();
        v.encode_body(&mut ab);
        let (agot, aused) = RecipeBookAdd::decode_body(&ab).unwrap();
        assert_eq!(aused, ab.len());
        assert_eq!(agot, v);
    }

    #[test]
    fn place_recipe_and_ghost_ids_and_byte_exact_bodies() {
        // 包号 pin（777：serverbound place_recipe=39、clientbound place_ghost_recipe=64）。
        assert_eq!(PLAY_PLACE_RECIPE_C2S_ID, 39);
        assert_eq!(PLAY_PLACE_RECIPE_C2S_ID, 0x27);
        assert_eq!(PLAY_PLACE_GHOST_RECIPE_S2C_ID, 64);
        assert_eq!(PLAY_PLACE_GHOST_RECIPE_S2C_ID, 0x40);
        assert_eq!(mc_registry::packet_id_in("serverbound.play", "place_recipe"), Some(39));
        assert_eq!(mc_registry::packet_id_in("clientbound.play", "place_ghost_recipe"), Some(64));
        // PlaceRecipe：container VarInt + recipe VarInt + useMax bool。
        let pr = PlaceRecipe { container_id: 1, recipe_display_id: 7, use_max_items: true };
        let mut body = Vec::new();
        pr.encode_body(&mut body);
        assert_eq!(body, vec![0x01, 0x07, 0x01]);
        let (got, used) = PlaceRecipe::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, pr);
        let mut pkt = Vec::new();
        encode_place_recipe_packet(&pr, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_PLACE_RECIPE_C2S_ID);
        assert_eq!(PlaceRecipe::decode_body(&pkt[n + m..]).unwrap().0, pr);
        // 负 container/recipe、坏 bool、截断拒绝。
        let mut neg = Vec::new();
        write_varint(-1, &mut neg);
        write_varint(0, &mut neg);
        neg.push(0);
        assert!(PlaceRecipe::decode_body(&neg).is_err());
        let mut neg2 = Vec::new();
        write_varint(0, &mut neg2);
        write_varint(-3, &mut neg2);
        neg2.push(0);
        assert!(PlaceRecipe::decode_body(&neg2).is_err());
        assert!(PlaceRecipe::decode_body(&[0x00, 0x00, 0x02]).is_err());
        assert!(PlaceRecipe::decode_body(&[0x01, 0x07]).is_err());
        assert!(PlaceRecipe::decode_body(&[]).is_err());
        // PlaceGhostRecipe：container VarInt + RecipeDisplay（type + 载荷）。
        let ghost = PlaceGhostRecipe {
            container_id: 0,
            display: RecipeDisplay::Shaped {
                width: 2,
                height: 2,
                slots: vec![
                    SlotDisplay::Tag(HolderSet::Named("minecraft:planks".into())),
                    SlotDisplay::Tag(HolderSet::Direct(vec![63])),
                    SlotDisplay::Empty,
                    SlotDisplay::Empty,
                ],
                result: SlotDisplay::ItemStack { item: 405, count: 1 },
                station: SlotDisplay::Item(405),
            },
        };
        let mut gb = Vec::new();
        ghost.encode_body(&mut gb);
        assert_eq!(gb[0], 0x00, "container 0");
        assert_eq!(gb[1], 0x01, "display shaped type 1");
        let (ggot, gused) = PlaceGhostRecipe::decode_body(&gb).unwrap();
        assert_eq!(gused, gb.len());
        assert_eq!(ggot, ghost);
        let mut gpkt = Vec::new();
        encode_place_ghost_recipe_packet(&ghost, &mut gpkt);
        let (_, n) = read_varint(&gpkt).unwrap();
        let (id, m) = decode_packet_id(&gpkt[n..]).unwrap();
        assert_eq!(id, PLAY_PLACE_GHOST_RECIPE_S2C_ID);
        assert_eq!(id, 0x40);
        assert_eq!(PlaceGhostRecipe::decode_body(&gpkt[n + m..]).unwrap().0, ghost);
        // 负 container、未知 display type、截断拒绝。
        let mut bad = Vec::new();
        write_varint(-1, &mut bad);
        bad.extend_from_slice(&gb[1..]);
        assert!(PlaceGhostRecipe::decode_body(&bad).is_err(), "negative container varint");
        let mut bad2 = gb.clone();
        bad2[1] = 99;
        assert!(PlaceGhostRecipe::decode_body(&bad2).is_err(), "unknown display type");
        for cut in 1..gb.len() {
            assert!(PlaceGhostRecipe::decode_body(&gb[..cut]).is_err(), "cut {cut}");
        }
    }
}
