//! play_update_recipes: P98 UpdateRecipes 真格式 S2C（只兼容 26.3/777）。
//!
//! 真值口径（26.3 反编译 + wiki 26.3 + go-mcjava/starling codec + minecraft-data
//! 26.2 三方确认；Pumpkin 只有 `raw_data` 透传定义、从不发送，不作形状依据）：
//! - 包号：本仓库 `data/777/packets.json`（`clientbound.play/update_recipes` = 136
//!   = `0x88`）。ID 由 `mc-registry` 生成表编译期派生，不手写字节。
//! - 包体（`ClientboundUpdateRecipesPacket` record，26.3 反编译 verbatim）：
//!   `itemSets: Map<ResourceKey<RecipePropertySet>, RecipePropertySet>` +
//!   `stonecutterRecipes: SingleInputSet`，codec 为
//!   `composite(map(ResourceKey.streamCodec(TYPE_KEY), RecipePropertySet.STREAM_CODEC),
//!   SingleInputSet.noRecipeCodec())`。线格式：
//!   VarInt 条目数 + 逐条 [Identifier String + `RecipePropertySet`]
//!   （后者 = `list(Item)`：VarInt 数 + 逐个 VarInt 物品 id），
//!   然后 VarInt 条数 + 逐条切石机条目
//!   （`Ingredient.CONTENTS` HolderSet + 结果 `SlotDisplay`，
//!   `SelectableRecipe.noRecipeCodec` 只带 optionDisplay 无回链配方）。
//! - 9 个属性集键（`RecipePropertySet` 26.3 注册序）：smithing_base /
//!   smithing_template / smithing_addition / furnace_input /
//!   blast_furnace_input / smoker_input / campfire_input / brewing_input /
//!   brewing_reagent（`minecraft:` 命名空间；注意 brewing 两键是单数）。
//!   集内容由服务端按 `RecipeManager.RECIPE_PROPERTY_SETS` 提取器从本服配方表
//!   并集得出（见 `mc-network::recipe_book::update_recipes_entries`）。
//! - 历史偏差已删除：P92 的“1185 条 DynamicRecipe”旧形是 1.21.2 之前口径，
//!   2026-11-30 真机已证伪并回退空真形 `[0x00, 0x00]`；P98 起 Join 直接发
//!   真内容（9 集 + 351 条切石机），旧 `UpdateRecipe` 枚举不再保留。
//! - 解码拒绝：负条数/负物品 id、空属性集键、切石机输入为空直接 HolderSet、
//!   未知 SlotDisplay 类型、截断（形状跳不过，整包拒绝；与本仓库其它包同口径）。

use crate::packets::codec::{decode_string, encode_packet, encode_string};
use crate::packets::play_recipe_book::{HolderSet, SlotDisplay};
use crate::{read_varint, write_varint, ProtocolError};

/// S2C UpdateRecipes：`update_recipes`（777 clientbound play = 136 = 0x88）。
pub const PLAY_UPDATE_RECIPES_S2C_ID: i32 =
    super::packet_id("clientbound.play", "update_recipes");

/// Join 下发的空真形包体：空 itemSets map + 空 stonecutter set = `[0x00, 0x00]`
///（jar `ClientboundUpdateRecipesPacket.STREAM_CODEC` 真值；P98 起 Join 不再
/// 发空形，此函数只保留空包语义供单测/回退对照）。
pub fn empty_update_recipes_body() -> Vec<u8> {
    vec![0x00, 0x00]
}

/// 切石机条目（`SingleInputEntry`）：输入 HolderSet + 结果 SlotDisplay。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StonecutterRecipeEntry {
    pub input: HolderSet,
    pub result: SlotDisplay,
}

/// S2C UpdateRecipes（0x88）：`itemSets`（属性集键 -> 物品 id 列表）+
/// `stonecutterRecipes`（切石机条目列表）。顺序按服务端发送序保留
/// （客户端按键/按输入查集，顺序不影响语义；服务端发送序本身确定）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateRecipes {
    pub item_sets: Vec<(String, Vec<i32>)>,
    pub stonecutter_recipes: Vec<StonecutterRecipeEntry>,
}

impl UpdateRecipes {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.item_sets.len() as i32, out);
        for (key, items) in &self.item_sets {
            encode_string(key, out);
            write_varint(items.len() as i32, out);
            for item in items {
                write_varint(*item, out);
            }
        }
        write_varint(self.stonecutter_recipes.len() as i32, out);
        for e in &self.stonecutter_recipes {
            e.input.encode_body(out);
            e.result.encode_body(out);
        }
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (n_sets, mut off) = read_varint(buf)?;
        if n_sets < 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut item_sets = Vec::with_capacity(n_sets as usize);
        for _ in 0..n_sets {
            let (key, m) = decode_string(&buf[off..])?;
            off += m;
            if key.is_empty() {
                return Err(ProtocolError::UnexpectedEof);
            }
            let (n_items, m) = read_varint(&buf[off..])?;
            off += m;
            if n_items < 0 {
                return Err(ProtocolError::UnexpectedEof);
            }
            let mut items = Vec::with_capacity(n_items as usize);
            for _ in 0..n_items {
                let (item, m) = read_varint(&buf[off..])?;
                off += m;
                if item < 0 {
                    return Err(ProtocolError::UnexpectedEof);
                }
                items.push(item);
            }
            item_sets.push((key, items));
        }
        let (n_stone, m) = read_varint(&buf[off..])?;
        off += m;
        if n_stone < 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut stonecutter_recipes = Vec::with_capacity(n_stone as usize);
        for _ in 0..n_stone {
            let (input, m) = HolderSet::decode_body(&buf[off..])?;
            off += m;
            let (result, m) = SlotDisplay::decode_body(&buf[off..])?;
            off += m;
            stonecutter_recipes.push(StonecutterRecipeEntry { input, result });
        }
        Ok((Self { item_sets, stonecutter_recipes }, off))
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
    }

    #[test]
    fn empty_true_shape_body_is_two_zero_bytes() {
        // 空 map + 空 set 的精确线形；与空结构体编码一致。
        assert_eq!(empty_update_recipes_body(), vec![0x00, 0x00]);
        let empty = UpdateRecipes { item_sets: vec![], stonecutter_recipes: vec![] };
        let mut b = Vec::new();
        empty.encode_body(&mut b);
        assert_eq!(b, vec![0x00, 0x00]);
        let (got, used) = UpdateRecipes::decode_body(&b).unwrap();
        assert_eq!(used, b.len());
        assert_eq!(got, empty);
    }

    #[test]
    fn minimal_body_is_byte_exact() {
        // 1 集 ("minecraft:brewing_input"=[4,7]) + 1 切石条目 (direct[4] -> ItemStack 2x1)。
        let v = UpdateRecipes {
            item_sets: vec![("minecraft:brewing_input".to_string(), vec![4, 7])],
            stonecutter_recipes: vec![StonecutterRecipeEntry {
                input: HolderSet::Direct(vec![4]),
                result: SlotDisplay::ItemStack { item: 2, count: 1 },
            }],
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let mut expect = vec![0x01, 0x17]; // 集数 1 + 键名长度 23
        expect.extend_from_slice(b"minecraft:brewing_input");
        expect.extend_from_slice(&[0x02, 0x04, 0x07]); // 2 件 [4,7]
        // 切石条目数 1 + 输入直接形 [1] + 结果 ItemStack(2x1, 空补丁)。
        expect.extend_from_slice(&[0x01, 0x02, 0x04, 0x05, 0x02, 0x01, 0x00, 0x00]);
        assert_eq!(body, expect);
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
    fn roundtrips_named_stonecutter_input_and_multiple_sets() {
        let v = UpdateRecipes {
            item_sets: vec![
                ("minecraft:furnace_input".to_string(), vec![10, 20, 30]),
                ("minecraft:brewing_reagent".to_string(), vec![99]),
            ],
            stonecutter_recipes: vec![
                StonecutterRecipeEntry {
                    input: HolderSet::Named("minecraft:planks".to_string()),
                    result: SlotDisplay::Item(7),
                },
                StonecutterRecipeEntry {
                    input: HolderSet::Direct(vec![1, 2]),
                    result: SlotDisplay::ItemStack { item: 3, count: 2 },
                },
            ],
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = UpdateRecipes::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
    }

    #[test]
    fn rejects_malformed_bodies() {
        let good = UpdateRecipes {
            item_sets: vec![("minecraft:furnace_input".to_string(), vec![1])],
            stonecutter_recipes: vec![StonecutterRecipeEntry {
                input: HolderSet::Direct(vec![1]),
                result: SlotDisplay::Item(2),
            }],
        };
        let mut body = Vec::new();
        good.encode_body(&mut body);
        assert!(UpdateRecipes::decode_body(&[]).is_err());
        // 负集数 / 负切石条数（尾部计数）拒绝。
        let mut neg = Vec::new();
        write_varint(-1, &mut neg);
        assert!(UpdateRecipes::decode_body(&neg).is_err());
        // 空属性集键拒绝（[集数=1][键名长度=0][物品数=0][切石数=0]）。
        assert!(UpdateRecipes::decode_body(&[0x01, 0x00, 0x00, 0x00]).is_err());
        // 负物品 id 拒绝。
        let mut neg_item = vec![0x01, 0x01, b'k'];
        write_varint(1, &mut neg_item);
        write_varint(-1, &mut neg_item);
        neg_item.push(0x00);
        assert!(UpdateRecipes::decode_body(&neg_item).is_err());
        // 负物品数拒绝。
        let mut neg_n = vec![0x01, 0x01, b'k'];
        write_varint(-1, &mut neg_n);
        assert!(UpdateRecipes::decode_body(&neg_n).is_err());
        // 切石输入空直接集（HolderSet 线 `0x01`）拒绝：构造 [0 集][1 条][输入=01][结果=Item]。
        let mut empty_in = vec![0x00, 0x01, 0x01, 0x04, 0x02];
        assert!(UpdateRecipes::decode_body(&empty_in).is_err());
        empty_in.clear();
        // 未知 SlotDisplay 类型（11）拒绝。
        let mut bad_slot = vec![0x00, 0x01, 0x02, 0x01, 0x0B];
        assert!(UpdateRecipes::decode_body(&bad_slot).is_err());
        bad_slot.clear();
        // 截断全部拒绝。
        for cut in 0..body.len() {
            assert!(UpdateRecipes::decode_body(&body[..cut]).is_err(), "cut {cut}");
        }
        // 负切石条数：把编码尾部第一字节（切石计数）替换为 -1 的 VarInt。
        // body 结构尾部含结果 Item(type=4,item=2) 两字节，计数在其前；直接拼最小负尾包：
        let mut neg_stone = vec![0x00u8];
        write_varint(-1, &mut neg_stone);
        assert_eq!(neg_stone, vec![0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x0F]);
        assert!(UpdateRecipes::decode_body(&neg_stone).is_err());
    }
}
