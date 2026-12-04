//! recipe_book: P93 配方书 Join 真格式下发（只兼容 26.3/777）。
//!
//! 口径（真值，见 `mc_protocol::packets::play_recipe_book` 模块头）：
//! Join 完成后直写三个包：UpdateRecipes（0x88 空真形 `[0x00,0x00]`，见下）→
//! Add（0x4B 真格式全量 1185，`replace=true`）→ Settings（crafting_open=true，其余关）。
//! 内容对所有连接相同，直接走本人 socket 直写，不进 hub 合并队列（与 P82 0x41 同形）。
//!
//! 生成规则（二选一已锁定）：
//! - 条目来源：`mc_world::crafting::RECIPES` 全量（1185 条，`check_recipes.py`
//!   复核 0 缺失 0 重复；顺序即 Join 下发顺序，`id` 为表序 `0..1185`，与
//!   `RecipeManager.unpackRecipeInfo` 的 `nextDisplayId = result.size()` 同口径）。
//! - `shaped=true` → display type 1：宽高取 `cells` 去边包络（max_x+1/max_y+1），
//!   格子行序（y 行 x 列）逐格填料（空缺填 `Empty`），产物走 `ItemStack`，另带
//!   `craftingStation = Item(crafting_table)`（与 `ShapedRecipe.display()` 同形）。
//! - `shaped=false` → display type 0：`needs` 逐条目发一格（count 不展开，展示用），
//!   另带产物 + 工作台站（与 `ShapelessRecipe.display()` 同形）。
//! - 配料槽位恒 `Tag`（type 6，直接 HolderSet 列表形）：单物品 need → 1 成员 Tag；
//!   tag need → 成员表全量 Tag；未知 tag（成员空，生产中不出现）→ `Empty`
//!   （Tag 空集是非法的 `Ingredient`，此处只能退化为空槽，requirements 侧跳过该料）。
//!   旧 `Item`/`Composite` 口径已废（P83 自定形，真机证伪；真值恒 Tag，见 `Ingredient.display()`）。
//! - `craftingRequirements`（`placementInfo.ingredients()` 同口径）：`Some(非空料列表)`，
//!   shapeless 为全 needs，shaped 为网格行序非空格；special 本表无，故恒 `Some`。
//! - `group`（`unpackRecipeInfo` 同口径）：组串为空 → `None`（线 `0x00`）；否则按表序首次
//!   出现分配 `0,1,2...`（线 `index+1`）。
//! - `category`：按 `Recipe.category` 真值（原版 JSON category：building 0 / redstone 1 /
//!   equipment 2 / misc 3；分布 493/120/108/464，exact pin；与 `RECIPE_BOOK_CATEGORY`
//!   真注册表 id 一致）。
//! - `flags`：Join 全量替换恒 0（notification/highlight 全关）。
//! - `UpdateRecipes`：仍发空真形 `[0x00,0x00]`（空 itemSets map + 空 stonecutter set）。
//!   空形是 jar 真值且被原版精确消费；真内容（itemSets/stonecutterRecipes）是切石机 UI 与
//!   属性同步口径，与配方书渲染无关，本任务不做（见残留）。
//! - 物品 id：`mc_registry::ITEMS` 生成表（vanilla 注册表 id，同 Slot 口径）。
//!
//! 残留：UpdateRecipes 真内容（itemSets 9 键 + stonecutter 真集）、`place_ghost_recipe` 0x40 不做。

use mc_protocol::packets::{
    Ingredient, RecipeBookAdd, RecipeBookEntry, RecipeBookSettings, RecipeDisplay, SlotDisplay,
    UpdateRecipe, UpdateRecipes,
};

/// Join 下发的条目数（= `RECIPES.len()`；单测用字面量 1185 双 pin，表漂移即失败）。
pub const RECIPE_BOOK_ENTRY_COUNT: usize = 1185;

/// P92：UpdateRecipes 全量条数（= 1185，与 Add 同表；exact pin；构建器保留不上路线）。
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

/// 工作台站槽位（`ShapedRecipe.display()` / `ShapelessRecipe.display()` 真值：
/// `SlotDisplay.ItemSlotDisplay(Items.CRAFTING_TABLE)`）。
fn crafting_station_slot() -> SlotDisplay {
    let id = mc_registry::item_id("minecraft:crafting_table").expect("items.json must contain crafting_table") as i32;
    SlotDisplay::Item(id)
}

/// need（物品 id / 负 tag）→ 真形配料槽位（恒 `Tag`，见模块头）。
fn tag_slot_for_need(need: i32) -> SlotDisplay {
    if need >= 0 {
        SlotDisplay::Tag(vec![need])
    } else {
        match mc_world::crafting::tag_members_of(need) {
            [] => SlotDisplay::Empty,
            many => SlotDisplay::Tag(many.to_vec()),
        }
    }
}

/// cell（sparse 格料）→ 真形配料槽位（与 need 同口径）。
fn tag_slot_for_cell(cell: i32) -> SlotDisplay {
    tag_slot_for_need(cell)
}

/// need → 真形 requirement 配料（裸 HolderSet）。未知 tag（成员空）返回 `None`（调用方跳过）。
fn ingredient_for_need(need: i32) -> Option<Ingredient> {
    if need >= 0 {
        Some(Ingredient(vec![need]))
    } else {
        match mc_world::crafting::tag_members_of(need) {
            [] => None,
            many => Some(Ingredient(many.to_vec())),
        }
    }
}

/// 由 1185 表构造完整真格式 Add（`replace=true`，Join 上路线）。
pub fn recipe_book_add_entries() -> RecipeBookAdd {
    // group 表：非空组串按表序首次出现分配 0,1,2...（与 unpackRecipeInfo 同口径）。
    let mut groups: Vec<&'static str> = Vec::new();
    for r in mc_world::crafting::RECIPES {
        if !r.group.is_empty() && !groups.contains(&r.group) {
            groups.push(r.group);
        }
    }
    let station = crafting_station_slot();
    let mut entries = Vec::with_capacity(mc_world::crafting::RECIPES.len());
    for (idx, r) in mc_world::crafting::RECIPES.iter().enumerate() {
        let group = if r.group.is_empty() {
            None
        } else {
            Some(groups.iter().position(|g| *g == r.group).expect("group table built above") as i32)
        };
        let result = SlotDisplay::ItemStack { item: r.result.0, count: r.result.1 };
        let (display, requirements) = if r.shaped && !r.cells.is_empty() {
            let w = r.cells.iter().map(|c| c.0).max().unwrap_or(0) + 1;
            let h = r.cells.iter().map(|c| c.1).max().unwrap_or(0) + 1;
            let mut slots = Vec::with_capacity((w as usize) * (h as usize));
            let mut reqs = Vec::new();
            for y in 0..h {
                for x in 0..w {
                    match r.cells.iter().find(|c| c.0 == x && c.1 == y) {
                        Some(c) => {
                            slots.push(tag_slot_for_cell(c.2));
                            if let Some(ing) = ingredient_for_need(c.2) {
                                reqs.push(ing);
                            }
                        }
                        None => slots.push(SlotDisplay::Empty),
                    }
                }
            }
            let display = RecipeDisplay::Shaped {
                width: w as i32,
                height: h as i32,
                slots,
                result,
                station: station.clone(),
            };
            (display, Some(reqs))
        } else {
            // shapeless：needs 逐条目一格；requirements 同序。
            let mut ingredients = Vec::with_capacity(r.needs.len());
            let mut reqs = Vec::with_capacity(r.needs.len());
            for (need, _) in r.needs {
                ingredients.push(tag_slot_for_need(*need));
                if let Some(ing) = ingredient_for_need(*need) {
                    reqs.push(ing);
                }
            }
            let display = RecipeDisplay::Shapeless {
                ingredients,
                result,
                station: station.clone(),
            };
            (display, Some(reqs))
        };
        entries.push(RecipeBookEntry {
            id: idx as i32,
            display,
            group,
            category: r.category,
            requirements,
            flags: 0,
        });
    }
    RecipeBookAdd { replace: true, entries }
}

/// Join 下发的 Add 包体（P93 真格式全量 1185，`replace=true`）。
pub fn recipe_book_add_body() -> Vec<u8> {
    let mut body = Vec::new();
    recipe_book_add_entries().encode_body(&mut body);
    body
}

/// 由 1185 表构造完整 UpdateRecipes（P92 全量；调用方编码或检查；不上路线，保留给后续真内容）。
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
                        Some(c) => slots.push(tag_slot_for_cell(c.2)),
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
                ingredients.push(tag_slot_for_need(*need));
            }
            recipes.push(UpdateRecipe::Shapeless { group, category, ingredients, result });
        }
    }
    UpdateRecipes { recipes }
}

/// Join 下发的 UpdateRecipes 包体（空真形 `[0x00, 0x00]`，见模块头）。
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
        assert_eq!(mc_world::crafting::RECIPES.len(), 1185);
        assert_eq!(RECIPE_BOOK_ENTRY_COUNT, 1185);
        let add = recipe_book_add_entries();
        assert!(add.replace);
        assert_eq!(add.entries.len(), 1185);
        assert_eq!(add.entries.len(), RECIPE_BOOK_ENTRY_COUNT);
        // id 按表序 0..1185（与 unpackRecipeInfo 的 nextDisplayId 同口径）。
        for (i, e) in add.entries.iter().enumerate() {
            assert_eq!(e.id, i as i32, "display id must be table order");
        }
        // 全条目：flags 全 0（replace 全量）+ category 真值 + requirements 恒 Some。
        for (e, r) in add.entries.iter().zip(mc_world::crafting::RECIPES.iter()) {
            assert_eq!(e.flags, 0);
            assert_eq!(e.category, r.category, "category must follow table {}", r.name);
            assert!(e.requirements.is_some(), "crafting requirements must be Some {}", r.name);
        }
        // category 四页非全零 + exact 分布 493/120/108/464。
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
        // display 分布 = 表的 shaped 分布（生产包只有 0/1，无炉子条目）。
        let shaped_n = mc_world::crafting::RECIPES.iter().filter(|r| r.shaped).count();
        let mut shaped_seen = 0;
        let mut shapeless_seen = 0;
        for e in &add.entries {
            match &e.display {
                mc_protocol::packets::RecipeDisplay::Shaped { .. } => shaped_seen += 1,
                mc_protocol::packets::RecipeDisplay::Shapeless { .. } => shapeless_seen += 1,
                other => panic!("production Add must not contain furnace/stonecutter/smithing, got {other:?}"),
            }
        }
        assert!(shaped_n > 0 && shaped_n < 1185);
        assert_eq!(shaped_seen, shaped_n);
        assert_eq!(shapeless_seen, 1185 - shaped_n);
        assert_eq!(shaped_n, 827);
        // 配料槽位恒 Tag/Empty（真值恒 Tag，旧 Item/Composite 口径已废）。
        for e in &add.entries {
            let slots: Vec<&SlotDisplay> = match &e.display {
                mc_protocol::packets::RecipeDisplay::Shapeless { ingredients, .. } => ingredients.iter().collect(),
                mc_protocol::packets::RecipeDisplay::Shaped { slots, .. } => slots.iter().collect(),
                _ => unreachable!(),
            };
            for s in slots {
                assert!(matches!(s, SlotDisplay::Tag(_) | SlotDisplay::Empty),
                    "ingredient slots must be Tag/Empty, got {s:?}");
                if let SlotDisplay::Tag(members) = s {
                    assert!(!members.is_empty(), "Tag must be non-empty direct set");
                    for m in members {
                        assert!(*m >= 0, "tag member must be item id");
                    }
                }
            }
            // 站恒 Item(crafting_table)。
            let station_ok = match &e.display {
                mc_protocol::packets::RecipeDisplay::Shapeless { station, .. } => station,
                mc_protocol::packets::RecipeDisplay::Shaped { station, .. } => station,
                _ => unreachable!(),
            };
            assert!(matches!(station_ok, SlotDisplay::Item(_)), "station must be Item");
        }
    }

    #[test]
    fn shaped_entry_carries_trimmed_cells_dims_and_station() {
        // acacia_door：cells 包络 w=2/h=3（6 格行序），逐格 Tag + 工作台站。
        let add = recipe_book_add_entries();
        let e = add.entries.iter().find(|e| {
            mc_world::crafting::RECIPES[e.id as usize].name == "acacia_door"
        }).expect("acacia_door");
        assert_eq!(e.category, 1, "acacia_door JSON category redstone");
        match &e.display {
            mc_protocol::packets::RecipeDisplay::Shaped { width, height, slots, result, station } => {
                assert_eq!((*width, *height), (2, 3));
                assert_eq!(slots.len(), 6);
                assert!(slots.iter().all(|s| matches!(s, SlotDisplay::Tag(_))));
                assert!(matches!(result, SlotDisplay::ItemStack { count: 3, .. }));
                assert!(matches!(station, SlotDisplay::Item(_)));
                // requirements = 6 个非空 Tag（placement 行序）。
                let reqs = e.requirements.as_ref().expect("door requirements");
                assert_eq!(reqs.len(), 6);
            }
            other => panic!("acacia_door must be shaped, got {other:?}"),
        }
        // 稀疏形：acacia_button（shapeless，单料单 Tag，category redstone）。
        let e = add.entries.iter().find(|e| {
            mc_world::crafting::RECIPES[e.id as usize].name == "acacia_button"
        }).expect("acacia_button");
        assert_eq!(e.category, 1);
        match &e.display {
            mc_protocol::packets::RecipeDisplay::Shapeless { ingredients, result, station } => {
                assert_eq!(ingredients.len(), 1);
                assert!(matches!(ingredients[0], SlotDisplay::Tag(_)));
                assert!(matches!(result, SlotDisplay::ItemStack { count: 1, .. }));
                assert!(matches!(station, SlotDisplay::Item(_)));
                assert_eq!(e.requirements.as_ref().unwrap().len(), 1);
            }
            other => panic!("acacia_button must be shapeless, got {other:?}"),
        }
        // building 页示例：acacia_planks（shapeless，category building=0）。
        let e = add.entries.iter().find(|e| {
            mc_world::crafting::RECIPES[e.id as usize].name == "acacia_planks"
        }).expect("acacia_planks");
        assert_eq!(e.category, 0);
    }

    #[test]
    fn tag_ingredient_is_tag_not_composite() {
        // 二选一锁定：真值恒 Tag（`Ingredient.display()` = `TagSlotDisplay`）。
        let add = recipe_book_add_entries();
        let e = add.entries.iter().find(|e| {
            mc_world::crafting::RECIPES[e.id as usize].name == "acacia_planks"
        }).expect("acacia_planks");
        match &e.display {
            mc_protocol::packets::RecipeDisplay::Shapeless { ingredients, .. } => {
                assert_eq!(ingredients.len(), 1);
                match &ingredients[0] {
                    SlotDisplay::Tag(members) => {
                        assert!(members.len() > 1, "tag must stay multi-member");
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
                    other => panic!("tag ingredient must be Tag, got {other:?}"),
                }
            }
            other => panic!("acacia_planks must be shapeless, got {other:?}"),
        }
    }

    #[test]
    fn group_mapping_follows_unpack_recipe_info() {
        // 组串为空 → None；否则按表序首次出现分配序号（exact pin 两例）。
        let add = recipe_book_add_entries();
        // 无组配方：activator_rail（JSON 无 group 键 → ""）→ None。
        let e = add.entries.iter().find(|e| {
            mc_world::crafting::RECIPES[e.id as usize].name == "activator_rail"
        }).unwrap();
        assert_eq!(e.group, None);
        // 有组配方：首个 "boat" 组即序号 0（表序首个非空组）。
        let first_grouped = mc_world::crafting::RECIPES.iter().find(|r| !r.group.is_empty()).unwrap();
        let e = add.entries.iter().find(|e| {
            mc_world::crafting::RECIPES[e.id as usize].name == first_grouped.name
        }).unwrap();
        assert_eq!(e.group, Some(0));
        // 同组同号：同组两配方序号一致。
        let same: Vec<_> = mc_world::crafting::RECIPES.iter()
            .zip(add.entries.iter())
            .filter(|(r, _)| r.group == first_grouped.group)
            .map(|(_, e)| e.group)
            .collect();
        assert!(same.len() > 1);
        assert!(same.iter().all(|g| *g == Some(0)));
    }

    #[test]
    fn join_add_body_is_full_true_1185_and_self_decodes() {
        // Join 上路线体：真格式全量 1185（replace=true），自编码解回 1185 + 精确消费。
        let body = recipe_book_add_body();
        // 体量 sanity：1185 真条目约数百 KB（单包 < 2MB 上限，Join 可发）。
        assert!(body.len() > 10_000, "full Add must be sizable, got {}", body.len());
        assert!(body.len() < 2_000_000, "Add must fit single packet, got {}", body.len());
        let (got, used) = Add::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert!(got.replace);
        assert_eq!(got.entries.len(), 1185);
        assert_eq!(got.entries.len(), RECIPE_BOOK_ENTRY_COUNT);
        // 首条即表序 id=0，category 与表一致。
        assert_eq!(got.entries[0].id, 0);
        assert_eq!(got.entries[0].category, mc_world::crafting::RECIPES[0].category);
        // Settings 生产包体：P92 crafting_open=true（[1,0,0,0,0,0,0,0]）。
        assert_eq!(recipe_book_settings_body(), vec![1, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn display_type_ids_match_true_registry() {
        // 类型 id 锚点（生产包实际出现的只有 0/1；2/3/4 由协议层对称覆盖）。
        assert_eq!((RECIPE_DISPLAY_SHAPELESS, RECIPE_DISPLAY_SHAPED), (0, 1));
        for e in recipe_book_add_entries().entries {
            match e.display {
                mc_protocol::packets::RecipeDisplay::Shapeless { .. }
                | mc_protocol::packets::RecipeDisplay::Shaped { .. } => {}
                _ => {
                    panic!("no furnace/stonecutter/smithing entries from the crafting table")
                }
            }
        }
    }

    #[test]
    fn join_update_body_is_empty_true_shape_while_builder_still_covers_1185() {
        assert_eq!(update_recipes_body(), vec![0x00, 0x00]);
        assert_eq!(mc_world::crafting::RECIPES.len(), 1185);
        assert_eq!(UPDATE_RECIPES_ENTRY_COUNT, 1185);
        let ur = update_recipes_entries();
        assert_eq!(ur.recipes.len(), 1185);
        assert_eq!(ur.recipes.len(), UPDATE_RECIPES_ENTRY_COUNT);
        match &ur.recipes[0] {
            UpdateRecipe::Shaped { group, category, .. } => {
                assert_eq!(group, mc_world::crafting::RECIPES[0].group);
                assert_eq!(*category, mc_world::crafting::RECIPES[0].category);
            }
            other => panic!("first recipe must be shaped, got {other:?}"),
        }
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
        let shaped_n = mc_world::crafting::RECIPES.iter().filter(|r| r.shaped).count();
        let shaped_seen = ur
            .recipes
            .iter()
            .filter(|r| matches!(r, UpdateRecipe::Shaped { .. }))
            .count();
        assert_eq!(shaped_n, 827);
        assert_eq!(shaped_seen, shaped_n);
        let mut enc = Vec::new();
        ur.encode_body(&mut enc);
        let (got, used) = UR::decode_body(&enc).unwrap();
        assert_eq!(used, enc.len());
        assert_eq!(got.recipes.len(), 1185);
    }

    #[test]
    fn join_packet_order_is_update_then_add_then_settings() {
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
