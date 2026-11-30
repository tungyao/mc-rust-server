//! recipe_book: P83 配方书 Join 下发 + P92 空书修复（只兼容 26.3/777）。
//!
//! 口径（最小可用，字段含义见 `mc_protocol::packets::{play_recipe_book, play_update_recipes}`）：
//! Join 完成后直写三个包：UpdateRecipes（0x88 全量 1185）→ Add（0x4B 空 replace，
//! 2026-11-30 真机回退）→ Settings（crafting_open=true，其余关）。内容对所有连接相同，
//! 直接走本人 socket 直写，不进 hub 合并队列（与 P82 0x41 同形）。
//!
//! 生成规则（`0311` 起草，二选一已锁定，不两种混用；P92 补分类/组真值）：
//! - 条目来源：`mc_world::crafting::RECIPES` 全量（1185 条，`check_recipes.py`
//!   复核 0 缺失 0 重复；去重后数 = 原数，无需去重）。
//! - `shaped=true` → display type 1：宽高取 `cells` 去边包络（max_x+1/max_y+1），
//!   格子行序（y 行 x 列）逐格填料（空缺填 `Empty`），产物走 `ItemStack`。
//! - `shaped=false` → display type 0：`needs` 逐条目发一格（count>1 不展开，
//!   客户端仅展示，匹配语义仍走服务端 `RECIPES`；条目名/顺序即表序）。
//! - 炉子系（type 2）：1185 表全是工作台配方，生产包里 0 条；编解码支持 type 2，
//!   单测用合成条目覆盖（`fuel=AnyFuel` 口径见协议层；UpdateRecipes 炉子为配料+产物最小形）。
//! - tag 料：Pumpkin 同款 composite 口径（**非首成员展开**）：成员数 1 → `Item`，
//!   多成员 → `Composite`（裸物品 id 数组），解析不到 → `Empty`。
//!   燃料格恒 `AnyFuel`（type 1；仅合成测试条目出现，生产包无炉子条目）。
//! - category：P92 起按 `Recipe.category` 真值（原版 JSON category：building 0 /
//!   redstone 1 / equipment 2 / misc 3，缺省 3；分布 493/120/108/464，exact pin）。
//! - group：P92 起按 `Recipe.group` 真值（原版 JSON group，缺省 ""；展示/同步用）。
//! - flags：Join 是 `replace=true` 全量替换，按 Pumpkin `entry_flags` 全填 0。
//! - 条目名：`Recipe.name` 原样（不补 `minecraft:` 命名空间；旧 custom 条目同样原样）。
//! - 物品 id：与本服 Slot 同口径（`mc_registry::ITEMS` 生成表）；与 Pumpkin
//!   `item.id` 是否逐项同值未核对，真机配方书目视回归待补跑（见 HANDOFF §5.81）。

use mc_protocol::packets::{
    RecipeBookAdd, RecipeBookEntry, RecipeBookSettings, RecipeDisplay, SlotDisplay, UpdateRecipe,
    UpdateRecipes,
};

/// Join 下发的条目数（= `RECIPES.len()`；单测用字面量 1185 双 pin，表漂移即失败）。
pub const RECIPE_BOOK_ENTRY_COUNT: usize = 1185;

/// P92：UpdateRecipes 全量条数（= 1185，与 Add 同表；exact pin）。
pub const UPDATE_RECIPES_ENTRY_COUNT: usize = 1185;

/// P92：UpdateRecipes category 分布 exact pin（building/redstone/equipment/misc）。
pub const UPDATE_RECIPES_CATEGORY_DISTRIBUTION: (usize, usize, usize, usize) = (493, 120, 108, 464);

/// Join 下发的 Settings 包体（P92：crafting_open=true，其余关，即 `[1,0,0,0,0,0,0,0]`）。
pub fn recipe_book_settings_body() -> Vec<u8> {
    let mut body = Vec::new();
    RecipeBookSettings::default_crafting_open().encode_body(&mut body);
    body
}

/// P92 Join 包序（先 0x88 再 0x4B 再 0x4D；顺序单测 pin 住，不插既有包序）。
pub fn join_recipe_book_packet_order() -> [i32; 3] {
    [
        mc_protocol::packets::PLAY_UPDATE_RECIPES_S2C_ID,
        mc_protocol::packets::PLAY_RECIPE_BOOK_ADD_S2C_ID,
        mc_protocol::packets::PLAY_RECIPE_BOOK_SETTINGS_S2C_ID,
    ]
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

fn slot_for_need(need: i32) -> SlotDisplay {
    if need >= 0 {
        SlotDisplay::Item(need)
    } else {
        match mc_world::crafting::tag_members_of(need) {
            [] => SlotDisplay::Empty,
            [one] => SlotDisplay::Item(*one),
            many => SlotDisplay::Composite(many.to_vec()),
        }
    }
}

fn slot_for_cell(cell: i32) -> SlotDisplay {
    slot_for_need(cell)
}

/// 由 1185 表构造完整 Add（`replace=true`）。
///
/// 当前不上路线（Join 发空 Add，见 `recipe_book_add_body`）：保留给 P93 真格式
/// 直接复用，单测继续 pin 住表→展示映射。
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
                        Some(c) => slots.push(slot_for_cell(c.2)),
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
                ingredients.push(slot_for_need(*need));
            }
            RecipeDisplay::Shapeless { ingredients, result }
        };
        entries.push(RecipeBookEntry {
            name: r.name.to_string(),
            category: r.category,
            display,
            flags: 0,
        });
    }
    RecipeBookAdd { replace: true, entries }
}

/// Join 下发的 Add 包体。
///
/// 2026-11-30 真机证伪：旧 1185 条自定格式被原版解码器拒绝（`No value with id 11`，
/// 直接断线），在 P93 按 jar 真值（entries 先行 + `RecipeDisplayEntry` 完整形）重写
/// codecs 之前，只发空 Add（`replace=true` + 0 条目，体 `[0x00, 0x01]`）。
/// 配方书回到 P83 前的空白行为，先保证能进服。1185 构建器
/// （`recipe_book_add_entries`）保留给 P93 直接复用，单测继续 pin 住表映射。
pub fn recipe_book_add_body() -> Vec<u8> {
    let mut body = Vec::new();
    RecipeBookAdd { replace: true, entries: Vec::new() }.encode_body(&mut body);
    body
}

/// 由 1185 表构造完整 UpdateRecipes（P92 全量；调用方编码或检查）。
pub fn update_recipes_entries() -> UpdateRecipes {
    let mut recipes = Vec::with_capacity(mc_world::crafting::RECIPES.len());
    for r in mc_world::crafting::RECIPES {
        let result = SlotDisplay::ItemStack { item: r.result.0, count: r.result.1 };
        let group = r.group.to_string();
        let category = r.category;
        if r.shaped && !r.cells.is_empty() {
            let w = r.cells.iter().map(|c| c.0).max().unwrap_or(0) + 1;
            let h = r.cells.iter().map(|c| c.1).max().unwrap_or(0) + 1;
            let mut slots = Vec::with_capacity((w as usize) * (h as usize));
            for y in 0..h {
                for x in 0..w {
                    match r.cells.iter().find(|c| c.0 == x && c.1 == y) {
                        Some(c) => slots.push(slot_for_cell(c.2)),
                        None => slots.push(SlotDisplay::Empty),
                    }
                }
            }
            recipes.push(UpdateRecipe::Shaped {
                group,
                category,
                width: w as i32,
                height: h as i32,
                slots,
                result,
            });
        } else {
            let mut ingredients = Vec::with_capacity(r.needs.len());
            for (need, _) in r.needs {
                ingredients.push(slot_for_need(*need));
            }
            recipes.push(UpdateRecipe::Shapeless { group, category, ingredients, result });
        }
    }
    UpdateRecipes { recipes }
}

/// Join 下发的 UpdateRecipes 包体。
///
/// 2026-11-30 真机证伪：旧 1185 条 DynamicRecipe 自定形被原版拒绝
///（`IdentifierException: ... minecraft:\u0004`；真 `update_recipes` 是
/// `(itemSets map, stonecutterRecipes set)`，见 `play_update_recipes` 头部）。
/// 在 P93 按真值实现之前，只发空真形 `[0x00, 0x00]`。1185 构建器
///（`update_recipes_entries`）保留给 P93 直接复用，单测继续 pin 住表映射。
pub fn update_recipes_body() -> Vec<u8> {
    mc_protocol::packets::empty_update_recipes_body()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_protocol::packets::{
        RecipeBookAdd as Add, UpdateRecipes as UR, RECIPE_DISPLAY_SHAPED,
        RECIPE_DISPLAY_SHAPELESS,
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
        // 全条目：flags 全 0（replace 全量）+ category 真值 + 名非空。
        for (e, r) in add.entries.iter().zip(mc_world::crafting::RECIPES.iter()) {
            assert_eq!(e.flags, 0);
            assert_eq!(e.category, r.category, "category must follow table {}", r.name);
            assert!(!e.name.is_empty());
        }
        // P92：category 四页非全零 + exact 分布 493/120/108/464。
        let (mut b, mut re, mut eq, mut mi) = (0, 0, 0, 0);
        for e in &add.entries {
            match e.category {
                0 => b += 1,
                1 => re += 1,
                2 => eq += 1,
                3 => mi += 1,
                other => panic!("unexpected category {other}"),
            }
        }
        assert!(b > 0 && re > 0 && eq > 0 && mi > 0, "crafting four pages must be non-empty");
        assert_eq!((b, re, eq, mi), UPDATE_RECIPES_CATEGORY_DISTRIBUTION);
        assert_eq!((b, re, eq, mi), (493, 120, 108, 464));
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
        assert_eq!(shaped_n, 827);
    }

    #[test]
    fn shaped_entry_carries_trimmed_cells_and_dims() {
        // acacia_door：cells 包络 w=2/h=3（6 格行序），逐字节结构可解回。
        let add = recipe_book_add_entries();
        let e = add.entries.iter().find(|e| e.name == "acacia_door").expect("acacia_door");
        assert_eq!(e.category, 1, "acacia_door JSON category redstone");
        match &e.display {
            mc_protocol::packets::RecipeDisplay::Shaped { width, height, slots, result } => {
                assert_eq!((*width, *height), (2, 3));
                assert_eq!(slots.len(), 6);
                assert!(slots.iter().all(|s| matches!(s, SlotDisplay::Item(_))));
                assert!(matches!(result, SlotDisplay::ItemStack { count: 3, .. }));
            }
            other => panic!("acacia_door must be shaped, got {other:?}"),
        }
        // 稀疏形：acacia_button（shapeless，单料单格，category redstone）。
        let e = add.entries.iter().find(|e| e.name == "acacia_button").expect("acacia_button");
        assert_eq!(e.category, 1);
        match &e.display {
            mc_protocol::packets::RecipeDisplay::Shapeless { ingredients, result } => {
                assert_eq!(ingredients.len(), 1);
                assert!(matches!(result, SlotDisplay::ItemStack { count: 1, .. }));
            }
            other => panic!("acacia_button must be shapeless, got {other:?}"),
        }
        // building 页示例：acacia_planks（shapeless，category building=0）。
        let e = add.entries.iter().find(|e| e.name == "acacia_planks").expect("acacia_planks");
        assert_eq!(e.category, 0);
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
    fn join_add_body_is_empty_replace_while_builder_still_covers_1185() {
        // Join 上路线体：空 Add（replace=true + 0 条目），精确消费。
        // 真机已证伪 1185 自定格式（`No value with id 11` 断线），P93 真格式前保底可解。
        let body = recipe_book_add_body();
        assert_eq!(body, vec![0x00, 0x01]);
        let (got, used) = Add::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert!(got.replace);
        assert!(got.entries.is_empty());
        // 构建器保留给 P93：1185 表→展示映射仍全量 pin（不上路线）。
        let add = recipe_book_add_entries();
        assert!(add.replace);
        assert_eq!(add.entries.len(), 1185);
        assert_eq!(add.entries.len(), RECIPE_BOOK_ENTRY_COUNT);
        // Settings 生产包体：P92 crafting_open=true（[1,0,0,0,0,0,0,0]）。
        assert_eq!(recipe_book_settings_body(), vec![1, 0, 0, 0, 0, 0, 0, 0]);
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

    #[test]
    fn join_update_body_is_empty_true_shape_while_builder_still_covers_1185() {
        // Join 上路线体：空真形 `[0x00, 0x00]`（空 map + 空 set；真机证伪旧 1185 自定形后回退）。
        assert_eq!(update_recipes_body(), vec![0x00, 0x00]);
        // 构建器保留给 P93：1185 表映射仍全量 pin（不上路线）。
        assert_eq!(mc_world::crafting::RECIPES.len(), 1185);
        assert_eq!(UPDATE_RECIPES_ENTRY_COUNT, 1185);
        let ur = update_recipes_entries();
        assert_eq!(ur.recipes.len(), 1185);
        assert_eq!(ur.recipes.len(), UPDATE_RECIPES_ENTRY_COUNT);
        // 首条即表序；group/category 与表一致。
        match &ur.recipes[0] {
            UpdateRecipe::Shaped { group, category, .. } => {
                assert_eq!(group, mc_world::crafting::RECIPES[0].group);
                assert_eq!(*category, mc_world::crafting::RECIPES[0].category);
            }
            other => panic!("first recipe must be shaped, got {other:?}"),
        }
        // category 四页非全零 + exact 分布。
        let (mut b, mut re, mut eq, mut mi) = (0, 0, 0, 0);
        for r in &ur.recipes {
            let cat = match r {
                UpdateRecipe::Shapeless { category, .. } => *category,
                UpdateRecipe::Shaped { category, .. } => *category,
                UpdateRecipe::Furnace { category, .. } => *category,
            };
            match cat {
                0 => b += 1,
                1 => re += 1,
                2 => eq += 1,
                3 => mi += 1,
                o => panic!("unexpected category {o}"),
            }
        }
        assert_eq!((b, re, eq, mi), UPDATE_RECIPES_CATEGORY_DISTRIBUTION);
        // type 分布 = 表 shaped 分布。
        let shaped_n = mc_world::crafting::RECIPES.iter().filter(|r| r.shaped).count();
        let shaped_seen = ur
            .recipes
            .iter()
            .filter(|r| matches!(r, UpdateRecipe::Shaped { .. }))
            .count();
        assert_eq!(shaped_n, 827);
        assert_eq!(shaped_seen, shaped_n);
        // 构建器自洽（不上路线）：自编码解回 1185 + 精确消费。
        let mut enc = Vec::new();
        ur.encode_body(&mut enc);
        let (got, used) = UR::decode_body(&enc).unwrap();
        assert_eq!(used, enc.len());
        assert_eq!(got.recipes.len(), 1185);
    }

    #[test]
    fn join_packet_order_is_update_then_add_then_settings() {
        // P92 包序 pin：0x88 → 0x4B → 0x4D（不插既有 P82 0x41/天气包序）。
        let order = join_recipe_book_packet_order();
        assert_eq!(
            order,
            [
                mc_protocol::packets::PLAY_UPDATE_RECIPES_S2C_ID,
                mc_protocol::packets::PLAY_RECIPE_BOOK_ADD_S2C_ID,
                mc_protocol::packets::PLAY_RECIPE_BOOK_SETTINGS_S2C_ID,
            ]
        );
        assert_eq!(order, [0x88, 0x4B, 0x4D]);
        assert_eq!(order, [136, 75, 77]);
    }
}
