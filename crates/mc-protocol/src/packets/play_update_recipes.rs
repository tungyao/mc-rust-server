//! play_update_recipes: P92 UpdateRecipes 全量同步 S2C（只兼容 26.3/777）。
//!
//! 口径（P92 最小可用；Pumpkin 只读参照，未提交进仓库）：
//! - 包号：本仓库 `data/777/packets.json`（`clientbound.play/update_recipes` = 136
//!   = `0x88`）。ID 由 `mc-registry` 生成表编译期派生，不手写字节。
//! - 包体：`VarInt 条数` + 逐条 `DynamicRecipe`；每条 =
//!   `type VarInt` + `group String` + `category VarInt` + 按 type 的载荷 + `result SlotDisplay`。
//! - type id 按 Pumpkin 真值（`recipe_book_add.rs` 的 display 口径）：
//!   0 shapeless / 1 shaped（带宽高 + w*h 格）/ 2 furnace（配料 + 产物；
//!   熔炉/高炉/烟熏/营火共用形状，生产 1185 条全是工作台配方故生产包无 2，
//!   编解码与单测用合成条目覆盖）。
//! - group 取原版 JSON `group` 真值（缺省 ""）；category 取原版 JSON `category`
//!   真值（building 0 / redstone 1 / equipment 2 / misc 3，缺省 3；food/blocks
//!   只出现在炉子 JSON，本表无条目，若出现按 Pumpkin 口径分别归入 3/0）。
//!   category 越界（>12）与未知 type 一律整包拒绝（P81/P82 同口径）。
//! - SlotDisplay 复用 `play_recipe_book` 的槽位展示（0 empty / 1 any_fuel /
//!   4 item / 5 item_stack / 10 composite；未知 slot 整包拒绝）。
//! - 本包是 26.3 客户端渲染配方书的前置全量（P83 只发了 Add/Settings 故空书）；
//!   Join 时先发 0x88 再发 0x4B（顺序单测 pin 住），Settings 把 crafting_open 翻 true。
//!
//! 偏差声明（2026-11-30 真机证伪，已回退，见下）：26.3 真 `update_recipes`
//! 是 `(itemSets: Map<ResourceKey<RecipePropertySet>, RecipePropertySet>,
//! stonecutterRecipes: SingleInputSet)`（jar `ClientboundUpdateRecipesPacket`
//! `javap -c` 直读：`ByteBufCodecs.map(ResourceKey.streamCodec,
//! RecipePropertySet.STREAM_CODEC)` + `SingleInputSet.noRecipeCodec()` 的 composite；
//! 后者 = 条目 list（空即 `0x00`）），根本没有“1185 条 DynamicRecipe”——P92 的 Pumpkin
//! 参照（`codec/recipe.rs` DynamicRecipe）是旧版形状。旧 1185 格式把 `count=1185`
//! 当 map 条目数喂给客户端，首个 key 的 Identifier 解析读到槽位 type 字节 `0x04`
//! 即崩溃（`IdentifierException: ... minecraft:\u0004`）。
//! 在 P93 按真值实现 itemSets/stonecutterRecipes 之前，Join 只发空真形
//! `[0x00, 0x00]`（空 map + 空 set，精确消费），与 P92 前（不发 0x88）等价。
//! `UpdateRecipe/UpdateRecipes` 1185 构建器保留给 P93 直接复用（display/slot
//! 映射仍是真格式的配料载荷基础），单测继续 pin 住。

use crate::packets::codec::{decode_string, encode_packet, encode_string};
use crate::packets::play_recipe_book::{
    SlotDisplay, RECIPE_CATEGORY_MAX, RECIPE_SHAPED_MAX_SIDE,
};
use crate::{read_varint, write_varint, ProtocolError};

/// S2C UpdateRecipes：`update_recipes`（777 clientbound play = 136 = 0x88）。
pub const PLAY_UPDATE_RECIPES_S2C_ID: i32 =
    super::packet_id("clientbound.play", "update_recipes");

/// Join 下发的空真形包体：空 itemSets map + 空 stonecutter set = `[0x00, 0x00]`
///（jar `ClientboundUpdateRecipesPacket.STREAM_CODEC` 真值；两种 codec 空容器
/// 均为单个 `0x00` VarInt；客户端精确消费，无需 display/slot 注册表）。
pub fn empty_update_recipes_body() -> Vec<u8> {
    vec![0x00, 0x00]
}

/// recipe type 0：无序（shapeless）。
pub const UPDATE_RECIPE_SHAPELESS: i32 = 0;
/// recipe type 1：定形（shaped，带宽高 + w*h 格）。
pub const UPDATE_RECIPE_SHAPED: i32 = 1;
/// recipe type 2：炉子系（smelting/blasting/smoking/campfire 共用形状；生产包无条目）。
pub const UPDATE_RECIPE_FURNACE: i32 = 2;

/// 单条全量配方（group/category 真值 + 按 type 的载荷 + 产物）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateRecipe {
    Shapeless { group: String, category: i32, ingredients: Vec<SlotDisplay>, result: SlotDisplay },
    Shaped { group: String, category: i32, width: i32, height: i32, slots: Vec<SlotDisplay>, result: SlotDisplay },
    Furnace { group: String, category: i32, ingredient: SlotDisplay, result: SlotDisplay },
}

impl UpdateRecipe {
    fn type_id(&self) -> i32 {
        match self {
            UpdateRecipe::Shapeless { .. } => UPDATE_RECIPE_SHAPELESS,
            UpdateRecipe::Shaped { .. } => UPDATE_RECIPE_SHAPED,
            UpdateRecipe::Furnace { .. } => UPDATE_RECIPE_FURNACE,
        }
    }

    fn check_category(category: i32) -> Result<(), ProtocolError> {
        if category < 0 || category > RECIPE_CATEGORY_MAX {
            return Err(ProtocolError::UnexpectedEof);
        }
        Ok(())
    }

    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.type_id(), out);
        match self {
            UpdateRecipe::Shapeless { group, category, ingredients, result } => {
                encode_string(group, out);
                write_varint(*category, out);
                write_varint(ingredients.len() as i32, out);
                for s in ingredients {
                    s.encode_body(out);
                }
                result.encode_body(out);
            }
            UpdateRecipe::Shaped { group, category, width, height, slots, result } => {
                encode_string(group, out);
                write_varint(*category, out);
                write_varint(*width, out);
                write_varint(*height, out);
                for s in slots {
                    s.encode_body(out);
                }
                result.encode_body(out);
            }
            UpdateRecipe::Furnace { group, category, ingredient, result } => {
                encode_string(group, out);
                write_varint(*category, out);
                ingredient.encode_body(out);
                result.encode_body(out);
            }
        }
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (ty, mut off) = read_varint(buf)?;
        match ty {
            UPDATE_RECIPE_SHAPELESS => {
                let (group, m) = decode_string(&buf[off..])?;
                off += m;
                let (category, m) = read_varint(&buf[off..])?;
                off += m;
                Self::check_category(category)?;
                let (n, m) = read_varint(&buf[off..])?;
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
                Ok((Self::Shapeless { group, category, ingredients, result }, off))
            }
            UPDATE_RECIPE_SHAPED => {
                let (group, m) = decode_string(&buf[off..])?;
                off += m;
                let (category, m) = read_varint(&buf[off..])?;
                off += m;
                Self::check_category(category)?;
                let (w, m) = read_varint(&buf[off..])?;
                off += m;
                let (h, m) = read_varint(&buf[off..])?;
                off += m;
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
                Ok((Self::Shaped { group, category, width: w, height: h, slots, result }, off))
            }
            UPDATE_RECIPE_FURNACE => {
                let (group, m) = decode_string(&buf[off..])?;
                off += m;
                let (category, m) = read_varint(&buf[off..])?;
                off += m;
                Self::check_category(category)?;
                let (ingredient, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                let (result, m) = SlotDisplay::decode_body(&buf[off..])?;
                off += m;
                Ok((Self::Furnace { group, category, ingredient, result }, off))
            }
            // 未知 type 整包拒绝（字段形状无从得知，跳不过）。
            _ => Err(ProtocolError::UnexpectedEof),
        }
    }
}

/// S2C UpdateRecipes（0x88）：VarInt 条数 + 逐条 DynamicRecipe。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateRecipes {
    pub recipes: Vec<UpdateRecipe>,
}

impl UpdateRecipes {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.recipes.len() as i32, out);
        for r in &self.recipes {
            r.encode_body(out);
        }
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (count, mut off) = read_varint(buf)?;
        if count < 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut recipes = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let (r, m) = UpdateRecipe::decode_body(&buf[off..])?;
            off += m;
            recipes.push(r);
        }
        Ok((Self { recipes }, off))
    }
}

/// UpdateRecipes 打成完整线包（供服务端/测试模拟服务端）。
pub fn encode_update_recipes_packet(v: &UpdateRecipes, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_UPDATE_RECIPES_S2C_ID, &body, out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::codec::decode_packet_id;
    use crate::read_varint;

    #[test]
    fn update_recipes_id_is_0x88() {
        assert_eq!(PLAY_UPDATE_RECIPES_S2C_ID, 136);
        assert_eq!(PLAY_UPDATE_RECIPES_S2C_ID, 0x88);
        assert_eq!(mc_registry::packet_id_in("clientbound.play", "update_recipes"), Some(136));
        assert_eq!((UPDATE_RECIPE_SHAPELESS, UPDATE_RECIPE_SHAPED, UPDATE_RECIPE_FURNACE), (0, 1, 2));
    }

    #[test]
    fn empty_true_shape_body_is_two_zero_bytes() {
        // Join 上路线体：空 itemSets map + 空 stonecutter set（jar 真值）。
        assert_eq!(empty_update_recipes_body(), vec![0x00, 0x00]);
    }

    #[test]
    fn minimal_shapeless_body_is_byte_exact() {
        // type 0 + group "ab" + category 0 + 1 料 item(4,id=1) + 产物 item_stack(5,id=2,count=1)。
        let v = UpdateRecipes {
            recipes: vec![UpdateRecipe::Shapeless {
                group: "ab".into(),
                category: 0,
                ingredients: vec![SlotDisplay::Item(1)],
                result: SlotDisplay::ItemStack { item: 2, count: 1 },
            }],
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body, vec![
            0x01, 0x00, 0x02, b'a', b'b', 0x00,
            0x01, 0x04, 0x01, 0x05, 0x02, 0x01, 0x00, 0x00,
        ]);
        let (got, used) = UpdateRecipes::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // framed 包号 0x88。
        let mut pkt = Vec::new();
        encode_update_recipes_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_UPDATE_RECIPES_S2C_ID);
        assert_eq!(id, 0x88);
        assert_eq!(UpdateRecipes::decode_body(&pkt[n + m..]).unwrap().0, v);
    }

    #[test]
    fn roundtrips_all_recipe_shapes() {
        let v = UpdateRecipes {
            recipes: vec![
                UpdateRecipe::Shaped {
                    group: "door".into(),
                    category: 1,
                    width: 2,
                    height: 3,
                    slots: vec![
                        SlotDisplay::Item(10), SlotDisplay::Item(10),
                        SlotDisplay::Composite(vec![SlotDisplay::Item(11), SlotDisplay::Item(12)]),
                        SlotDisplay::Item(11),
                        SlotDisplay::Empty, SlotDisplay::Empty,
                    ],
                    result: SlotDisplay::ItemStack { item: 20, count: 3 },
                },
                UpdateRecipe::Furnace {
                    group: "".into(),
                    category: 4,
                    ingredient: SlotDisplay::Item(30),
                    result: SlotDisplay::ItemStack { item: 31, count: 1 },
                },
                UpdateRecipe::Shapeless {
                    group: "".into(),
                    category: 3,
                    ingredients: vec![],
                    result: SlotDisplay::Item(40),
                },
            ],
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = UpdateRecipes::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // 空全量 roundtrip。
        let empty = UpdateRecipes { recipes: vec![] };
        let mut eb = Vec::new();
        empty.encode_body(&mut eb);
        assert_eq!(eb, vec![0x00]);
        assert_eq!(UpdateRecipes::decode_body(&eb).unwrap().0, empty);
    }

    #[test]
    fn rejects_unknown_type_and_malformed_bodies() {
        let good = UpdateRecipes {
            recipes: vec![UpdateRecipe::Shapeless {
                group: "x".into(),
                category: 3,
                ingredients: vec![SlotDisplay::Item(1)],
                result: SlotDisplay::Item(2),
            }],
        };
        let mut body = Vec::new();
        good.encode_body(&mut body);
        assert!(UpdateRecipes::decode_body(&[]).is_err());
        // 未知 type（3 / 6 / 99 / -1）：整包拒绝。
        // body[0] 是条数 1，body[1] 是首条 type。
        for bad_ty in [3i32, 6, 99, -1] {
            let mut b = body.clone();
            let mut tmp = Vec::new();
            write_varint(bad_ty, &mut tmp);
            b.splice(1..2, tmp);
            assert!(UpdateRecipes::decode_body(&b).is_err(), "type {bad_ty}");
        }
        // category 越界（13 / -1）整包拒绝：group "x" 编码为 [0x01,'x']，category 在索引 3。
        for bad in [13i32, -1] {
            let mut b = body.clone();
            let mut tmp = Vec::new();
            write_varint(bad, &mut tmp);
            // body 结构：[count][type][grouplen][x][category]... -> category 起始于 4（若 type 单字节）。
            b.splice(4..5, tmp);
            assert!(UpdateRecipes::decode_body(&b).is_err(), "category {bad}");
        }
        // 未知 slot type（11 / 99）：整包拒绝（首个 ingredient 的 type）。
        // 注：真注册表 0..10 全合法（P93 起含 tag=6 等），旧测试的 2/3/6 已转正。
        for bad_slot in [11i32, 99] {
            let mut b = body.clone();
            let mut tmp = Vec::new();
            write_varint(bad_slot, &mut tmp);
            // 首料 type 字节位置：count(1)+type(1)+grouplen(1)+x(1)+category(1)+ingcount(1)=6。
            b.splice(6..7, tmp);
            assert!(UpdateRecipes::decode_body(&b).is_err(), "slot {bad_slot}");
        }
        // 负条数 / 定形边长越界 / 截断全部拒绝。
        let mut neg = Vec::new();
        write_varint(-1, &mut neg);
        assert!(UpdateRecipes::decode_body(&neg).is_err());
        // 宽=4 越界（shaped 条目）。
        let mut shaped_bad = Vec::new();
        write_varint(1, &mut shaped_bad); // count
        write_varint(1, &mut shaped_bad); // type shaped
        encode_string("", &mut shaped_bad);
        write_varint(0, &mut shaped_bad);
        write_varint(4, &mut shaped_bad); // w=4
        write_varint(1, &mut shaped_bad); // h=1
        assert!(UpdateRecipes::decode_body(&shaped_bad).is_err());
        for cut in 1..body.len() {
            assert!(UpdateRecipes::decode_body(&body[..cut]).is_err(), "cut {cut}");
        }
    }
}
