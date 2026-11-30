//! recipe_book: P83 配方书 Join 下发（只兼容 26.3/777）。
//!
//! 口径（最小可用，字段含义见 `mc_protocol::packets::play_recipe_book`）：
//! Join 完成后直写两个包：Settings（8 bool 全关，过滤关闭）+ Add
//!（`replace=true` + 本服 1185 条全量）。内容对所有连接相同，直接走本人 socket
//! 直写，不进 hub 合并队列（与 P82 0x41 同形）。
//!
//! 生成规则（`0311` 起草，二选一已锁定，不两种混用）：
//! - 条目来源：`mc_world::crafting::RECIPES` 全量（1185 条，`check_recipes.py`
//!   复核 0 缺失 0 重复；去重后数 = 原数，无需去重）。
//! - `shaped=true` → display type 1：宽高取 `cells` 去边包络（max_x+1/max_y+1），
//!   格子行序（y 行 x 列）逐格填料（空缺填 `Empty`），产物走 `ItemStack`。
//! - `shaped=false` → display type 0：`needs` 逐条目发一格（count>1 不展开，
//!   客户端仅展示，匹配语义仍走服务端 `RECIPES`；条目名/顺序即表序）。
//! - 炉子系（type 2）：1185 表全是工作台配方，生产包里 0 条；编解码支持 type 2，
//!   单测用合成条目覆盖（`fuel=AnyFuel` 口径见协议层）。
//! - tag 料：Pumpkin 同款 composite 口径（**非首成员展开**）：成员数 1 → `Item`，
//!   多成员 → `Composite`（裸物品 id 数组），解析不到 → `Empty`。
//!   燃料格恒 `AnyFuel`（type 1；仅合成测试条目出现，生产包无炉子条目）。
//! - category：1185 表无 vanilla category 字段，统一填 3（crafting misc），细分后续接。
//! - flags：Join 是 `replace=true` 全量替换，按 Pumpkin `entry_flags` 全填 0。
//! - 条目名：`Recipe.name` 原样（不补 `minecraft:` 命名空间；旧 custom 条目同样原样）。
//! - 物品 id：与本服 Slot 同口径（`mc_registry::ITEMS` 生成表）；与 Pumpkin
//!   `item.id` 是否逐项同值未核对，真机配方书目视回归待补跑（见 HANDOFF §5.72）。

use mc_protocol::packets::{
    RecipeBookAdd, RecipeBookEntry, RecipeBookSettings, RecipeDisplay, SlotDisplay,
    RECIPE_CATEGORY_CRAFTING_MISC,
};

/// Join 下发的条目数（= `RECIPES.len()`；单测用字面量 1185 双 pin，表漂移即失败）。
pub const RECIPE_BOOK_ENTRY_COUNT: usize = 1185;

/// Join 下发的 Settings 包体（8×`0x00`，全关）。
pub fn recipe_book_settings_body() -> Vec<u8> {
    let mut body = Vec::new();
    RecipeBookSettings::default_closed().encode_body(&mut body);
    body
}

/// tag/单物品成员列表 → 槽位展示（Pumpkin 同款 composite 口径，可单测，二选一已锁定）。
///
/// - 空集 → `Empty`（未知 tag 索引，生成器保证生产中不出现）；
/// - 单成员 → `Item`（Pumpkin 同款退化）；
/// - 多成员 → `Composite`（裸物品 id 数组，逐个隐含 type=4）。
pub fn slot_display_for_members(members: &[i32], out: &mut Vec<u8>) {
    match members {
        [] => SlotDisplay::Empty.encode_body(out),
        [one] => SlotDisplay::Item(*one).encode_body(out),
        many => SlotDisplay::Composite(many.to_vec()).encode_body(out),
    }
}

/// 由 1185 表构造完整 Add（`replace=true`；调用方编码或检查）。
pub fn recipe_book_add_entries() -> RecipeBookAdd {
    let mut entries = Vec::with_capacity(mc_world::crafting::RECIPES.len());
    for r in mc_world::crafting::RECIPES {
        let result = SlotDisplay::ItemStack { item: r.result.0, count: r.result.1 };
        let display = if r.shaped && !r.cells.is_empty() {
            let w = r.cells.iter().map(|c| c.0).max().unwrap_or(0) + 1;
            let h = r.cells.iter().map(|c| c.1).max().unwrap_or(0) + 1;
            let mut slots = Vec::with_capacity((w as usize) * (h as usize));
            for y in 0..h {
                for x in 0..w {
                    match r.cells.iter().find(|c| c.0 == x && c.1 == y) {
                        Some(c) if c.2 >= 0 => slots.push(SlotDisplay::Item(c.2)),
                        Some(c) => {
                            let members = mc_world::crafting::tag_members_of(c.2);
                            slots.push(match members {
                                [] => SlotDisplay::Empty,
                                [one] => SlotDisplay::Item(*one),
                                many => SlotDisplay::Composite(many.to_vec()),
                            });
                        }
                        None => slots.push(SlotDisplay::Empty),
                    }
                }
            }
            RecipeDisplay::Shaped {
                width: w as i32,
                height: h as i32,
                slots,
                result,
            }
        } else {
            // shapeless：needs 逐条目一格；count 不展开（展示用，见模块头）。
            let mut ingredients = Vec::with_capacity(r.needs.len());
            for (need, _) in r.needs {
                let slot = if *need >= 0 {
                    SlotDisplay::Item(*need)
                } else {
                    match mc_world::crafting::tag_members_of(*need) {
                        [] => SlotDisplay::Empty,
                        [one] => SlotDisplay::Item(*one),
                        many => SlotDisplay::Composite(many.to_vec()),
                    }
                };
                ingredients.push(slot);
            }
            RecipeDisplay::Shapeless { ingredients, result }
        };
        entries.push(RecipeBookEntry {
            name: r.name.to_string(),
            category: RECIPE_CATEGORY_CRAFTING_MISC,
            display,
            flags: 0,
        });
    }
    RecipeBookAdd { replace: true, entries }
}

/// Join 下发的 Add 包体（`replace=true` + 1185 条）。
pub fn recipe_book_add_body() -> Vec<u8> {
    let mut body = Vec::new();
    recipe_book_add_entries().encode_body(&mut body);
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_protocol::packets::{
        RecipeBookAdd as Add, RECIPE_DISPLAY_SHAPED, RECIPE_DISPLAY_SHAPELESS,
    };

    #[test]
    fn add_covers_the_whole_1185_table_exactly() {
        // exact 数双 pin：字面量 + 表长 + 生成条目数三者一致（表漂移即失败）。
        assert_eq!(mc_world::crafting::RECIPES.len(), 1185);
        assert_eq!(RECIPE_BOOK_ENTRY_COUNT, 1185);
        let add = recipe_book_add_entries();
        assert!(add.replace);
        assert_eq!(add.entries.len(), 1185);
        assert_eq!(add.entries.len(), RECIPE_BOOK_ENTRY_COUNT);
        // 首条即表序（gen 按名排序追加；产物/名原样）。
        assert_eq!(add.entries[0].name, mc_world::crafting::RECIPES[0].name);
        // 全条目：flags 全 0（replace 全量）+ category 全 3 + 名非空 + display 非空。
        for e in &add.entries {
            assert_eq!(e.flags, 0);
            assert_eq!(e.category, RECIPE_CATEGORY_CRAFTING_MISC);
            assert!(!e.name.is_empty());
        }
        // display 分布 = 表的 shaped 分布（生产包只有 0/1，无炉子条目，见模块头）。
        let shaped_n = mc_world::crafting::RECIPES.iter().filter(|r| r.shaped).count();
        let mut shaped_seen = 0;
        let mut shapeless_seen = 0;
        for e in &add.entries {
            match &e.display {
                mc_protocol::packets::RecipeDisplay::Shaped { .. } => shaped_seen += 1,
                mc_protocol::packets::RecipeDisplay::Shapeless { .. } => shapeless_seen += 1,
                mc_protocol::packets::RecipeDisplay::Furnace { .. } => {
                    panic!("production Add must not contain furnace entries")
                }
            }
        }
        assert!(shaped_n > 0 && shaped_n < 1185);
        assert_eq!(shaped_seen, shaped_n);
        assert_eq!(shapeless_seen, 1185 - shaped_n);
    }

    #[test]
    fn shaped_entry_carries_trimmed_cells_and_dims() {
        // acacia_door：cells 包络 w=2/h=3（6 格行序），逐字节结构可解回。
        let add = recipe_book_add_entries();
        let e = add.entries.iter().find(|e| e.name == "acacia_door").expect("acacia_door");
        match &e.display {
            mc_protocol::packets::RecipeDisplay::Shaped { width, height, slots, result } => {
                assert_eq!((*width, *height), (2, 3));
                assert_eq!(slots.len(), 6);
                assert!(slots.iter().all(|s| matches!(s, SlotDisplay::Item(_))));
                assert!(matches!(result, SlotDisplay::ItemStack { count: 3, .. }));
            }
            other => panic!("acacia_door must be shaped, got {other:?}"),
        }
        // 稀疏形：acacia_button（shapeless，单料单格）。
        let e = add.entries.iter().find(|e| e.name == "acacia_button").expect("acacia_button");
        match &e.display {
            mc_protocol::packets::RecipeDisplay::Shapeless { ingredients, result } => {
                assert_eq!(ingredients.len(), 1);
                assert!(matches!(result, SlotDisplay::ItemStack { count: 1, .. }));
            }
            other => panic!("acacia_button must be shapeless, got {other:?}"),
        }
    }

    #[test]
    fn tag_ingredient_uses_composite_not_first_member() {
        // 二选一锁定：Pumpkin 同款 composite 口径（acacia_planks 的料 tag 多成员）。
        let add = recipe_book_add_entries();
        let e = add.entries.iter().find(|e| e.name == "acacia_planks").expect("acacia_planks");
        match &e.display {
            mc_protocol::packets::RecipeDisplay::Shapeless { ingredients, .. } => {
                assert_eq!(ingredients.len(), 1);
                match &ingredients[0] {
                    SlotDisplay::Composite(members) => {
                        assert!(members.len() > 1, "tag must stay composite, not first-member");
                        assert_eq!(
                            members.len(),
                            mc_world::crafting::tag_members_of(
                                mc_world::crafting::RECIPES
                                    .iter()
                                    .find(|r| r.name == "acacia_planks")
                                    .unwrap()
                                    .needs[0]
                                    .0
                            )
                            .len()
                        );
                    }
                    other => panic!("tag ingredient must be composite, got {other:?}"),
                }
            }
            other => panic!("acacia_planks must be shapeless, got {other:?}"),
        }
        // 纯函数口径 pin：空→Empty / 单→Item / 多→Composite（生产表无单成员 tag，
        // 此分支仅合成输入覆盖，防首成员展开回潮）。
        let mut out = Vec::new();
        slot_display_for_members(&[], &mut out);
        assert_eq!(out, vec![0x00]);
        out.clear();
        slot_display_for_members(&[7], &mut out);
        assert_eq!(out, vec![0x04, 0x07]);
        out.clear();
        slot_display_for_members(&[7, 8, 300], &mut out);
        assert_eq!(out, vec![0x0A, 0x03, 0x07, 0x08, 0xAC, 0x02]);
    }

    #[test]
    fn full_1185_add_body_decodes_exactly() {
        // 生产包体自洽：解回条目数 1185 + 精确消费 + 首条名一致。
        let body = recipe_book_add_body();
        let (got, used) = Add::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert!(got.replace);
        assert_eq!(got.entries.len(), 1185);
        assert_eq!(got.entries[0].name, mc_world::crafting::RECIPES[0].name);
        // Settings 生产包体：8×0x00 全关。
        assert_eq!(recipe_book_settings_body(), vec![0u8; 8]);
    }

    #[test]
    fn display_type_ids_match_pumpkin_vocab() {
        // 类型 id 锚点（生产包实际出现的只有 0/1；2 由协议层合成条目覆盖）。
        assert_eq!((RECIPE_DISPLAY_SHAPELESS, RECIPE_DISPLAY_SHAPED), (0, 1));
        for e in recipe_book_add_entries().entries {
            match e.display {
                mc_protocol::packets::RecipeDisplay::Shapeless { .. }
                | mc_protocol::packets::RecipeDisplay::Shaped { .. } => {}
                mc_protocol::packets::RecipeDisplay::Furnace { .. } => {
                    panic!("no furnace entries from the crafting table")
                }
            }
        }
    }
}
