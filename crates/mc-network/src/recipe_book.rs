//! recipe_book: P93 配方书 Join 真格式下发 + P98 残留三件（只兼容 26.3/777）。
//!
//! 口径（真值，见 `mc_protocol::packets::play_recipe_book` 模块头）：
//! Join 完成后直写三个包：UpdateRecipes（0x88 真内容：9 属性集 + 351 切石机，见下）→
//! Add（0x4B 真格式全量 1185，`replace=true`）→ Settings（crafting_open=true，其余关）。
//! 内容对所有连接相同，直接走本人 socket 直写，不进 hub 合并队列（与 P82 0x41 同形）。
//! P98 C2S `place_recipe`（0x27）处理在 `login_route::place_recipe`：能真填
//! 则按服务端权威合成落格（结果槽由既有同步结算），不能真填则回 S2C
//! `place_ghost_recipe`（0x40）幽灵预览；开关跟随本模块 `recipe_book`。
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
//! - 配料槽位恒 `Tag`（type 6，HolderSet）：单物品 need → 1 成员直接形 Tag；
//!   tag need 若成员集恰等于某个原版 item 标签（`named_tag_for_need` 的 28 组，
//!   数据源 `data/777/full/tags_item` 全表 + Configuration 期下发的
//!   UpdateTags `minecraft:item` 注册表交叉核对，单测 pin）→ 具名形 Tag
//!   （`VarInt(0)` + 标签名，与 vanilla `Ingredient.display()` 同口径）；
//!   其余 tag need（选项列表并集，无对应标签）→ 成员表全量直接形 Tag；
//!   未知 tag（成员空，生产中不出现）→ `Empty`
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
//! - `UpdateRecipes`（P98 真内容，替代旧空真形 `[0x00,0x00]`）：`itemSets` 9 键
//!   按 `RecipePropertySet` 注册序（smithing_base/template/addition、
//!   furnace/blast_furnace/smoker/campfire_input、brewing_input、brewing_reagent），
//!   内容按 26.3 `RecipeManager.RECIPE_PROPERTY_SETS` 提取器口径从本服配方表
//!   （`mc_world::{smithing,furnace,brewing}` 生成表，均 jar 直提）并集得出，
//!   集内排序去重（客户端按集合语义查键，顺序无关）；`stonecutterRecipes` 为
//!   `mc_world::stonecutting::STONECUTTING` 全量 351 条（单物品输入直接形
//!   HolderSet + 产物 ItemStack 展示形）。旧 P92“1185 条”构建器已按真机
//!   证伪结论删除，不再上路线。
//! - 物品 id：`mc_registry::ITEMS` 生成表（vanilla 注册表 id，同 Slot 口径）。
//!
//! 残留：配方书条目仍只有工作台 1185 条（炉子/切石机/锻造展示条目不进
//!   RecipeBookAdd，相应菜单的 `place_recipe` 由服务端安全忽略，见
//!   `login_route::place_recipe`）；选项列表配料保持直接形（与 vanilla 一致）。

use mc_protocol::packets::{
    HolderSet, Ingredient, RecipeBookAdd, RecipeBookEntry, RecipeBookSettings, RecipeDisplay,
    SlotDisplay, StonecutterRecipeEntry, UpdateRecipes,
};

/// Join 下发的条目数（= `RECIPES.len()`；单测用字面量 1185 双 pin，表漂移即失败）。
pub const RECIPE_BOOK_ENTRY_COUNT: usize = 1185;

/// 配方表全量条数（= 1185，与 Add 同表；exact pin。P98 起真 UpdateRecipes
/// 不再按此条数发“1185 条配方”，此常量只保留工作台表规模 pin）。
pub const UPDATE_RECIPES_ENTRY_COUNT: usize = 1185;

/// 工作台配方 category 分布 exact pin（building/redstone/equipment/misc，
/// 与 `RECIPE_BOOK_ENTRY_COUNT` 同表，Add 四页分布以此为准；P92 命名沿用）。
pub const UPDATE_RECIPES_CATEGORY_DISTRIBUTION: (usize, usize, usize, usize) = (493, 120, 108, 464);

/// P98：真 UpdateRecipes 的 itemSets 键数（`RecipePropertySet` 26.3 注册序 9 键）。
pub const UPDATE_RECIPES_ITEM_SET_COUNT: usize = 9;

/// P98：真 UpdateRecipes 的切石机条数（= `STONECUTTING.len()`，jar 直提 351）。
pub const UPDATE_RECIPES_STONECUTTER_COUNT: usize = 351;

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

/// P98 具名标签表：need（负 tag id = `-(CRAFT_TAGS 索引+1)`）→ 原版 item 标签名。
///
/// 盘点口径（2026-12，数据实测）：`CRAFT_TAGS` 共 147 组，其中恰 28 组成员集
/// 与 `data/777/full/tags_item` 236 个标签文件之一解析后的成员集完全相等
/// （含经 `#tag` 引用展开的结果）；其余 119 组全是 `TAG_ALT_*` 选项列表并集
/// （如 15 色床互染），无对应标签，vanilla 里本就是直接 HolderSet，保持直接形。
/// 同一成员集有多个标签名时（9 组，如 planks 与 wooden_tool_materials 成员
/// 相同、stone_crafting_materials 与 stone_tool_materials 成员相同），取配方
/// JSON 实际引用的名字；客户端按集合解析，展示与成员完全一致。
/// 完备性由单测对 Configuration 期下发的 UpdateTags `minecraft:item` 注册表
/// （原版抓包 `update_tags.bin`，本服 Join 时整包下发）逐组反向核对：
/// 某组在抓包里存在同成员集标签，当且仅当此表给出名字且集合相等。
pub fn named_tag_for_need(need: i32) -> Option<&'static str> {
    Some(match need {
        -1 => "minecraft:logs",
        -2 => "minecraft:acacia_logs",
        -3 => "minecraft:planks",
        -4 => "minecraft:wooden_slabs",
        -5 => "minecraft:bamboo_blocks",
        -6 => "minecraft:birch_logs",
        -68 => "minecraft:wool",
        -113 => "minecraft:stone_crafting_materials",
        -117 => "minecraft:eggs",
        -122 => "minecraft:mushrooms",
        -123 => "minecraft:coals",
        -124 => "minecraft:cherry_logs",
        -131 => "minecraft:copper_tool_materials",
        -132 => "minecraft:metal_nuggets",
        -133 => "minecraft:crimson_stems",
        -134 => "minecraft:dark_oak_logs",
        -135 => "minecraft:diamond_tool_materials",
        -136 => "minecraft:gold_tool_materials",
        -137 => "minecraft:iron_tool_materials",
        -138 => "minecraft:jungle_logs",
        -139 => "minecraft:mangrove_logs",
        -140 => "minecraft:oak_logs",
        -141 => "minecraft:pale_oak_logs",
        -142 => "minecraft:poplar_logs",
        -144 => "minecraft:smelts_to_glass",
        -145 => "minecraft:soul_fire_base_blocks",
        -146 => "minecraft:spruce_logs",
        -147 => "minecraft:warped_stems",
        _ => return None,
    })
}

/// need（物品 id / 负 tag）→ 真形配料槽位（恒 `Tag`，见模块头）。
fn tag_slot_for_need(need: i32) -> SlotDisplay {
    if need >= 0 {
        SlotDisplay::Tag(HolderSet::Direct(vec![need]))
    } else if let Some(name) = named_tag_for_need(need) {
        // 具名组在生产表中成员恒非空（单测对 UpdateTags 抓包 pin）。
        SlotDisplay::Tag(HolderSet::Named(name.to_string()))
    } else {
        match mc_world::crafting::tag_members_of(need) {
            [] => SlotDisplay::Empty,
            many => SlotDisplay::Tag(HolderSet::Direct(many.to_vec())),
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
        Some(Ingredient::direct(vec![need]))
    } else if let Some(name) = named_tag_for_need(need) {
        Some(Ingredient::named(name))
    } else {
        match mc_world::crafting::tag_members_of(need) {
            [] => None,
            many => Some(Ingredient::direct(many.to_vec())),
        }
    }
}

/// 单条配方的展示形 + craftingRequirements（Add 条目与 P98 幽灵包共用，
/// 保证两处 display 逐字节一致）。
fn display_and_requirements(
    r: &mc_world::crafting::Recipe,
    station: &SlotDisplay,
) -> (RecipeDisplay, Option<Vec<Ingredient>>) {
    let result = SlotDisplay::ItemStack { item: r.result.0, count: r.result.1 };
    if r.shaped && !r.cells.is_empty() {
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
        (
            RecipeDisplay::Shaped {
                width: w as i32,
                height: h as i32,
                slots,
                result,
                station: station.clone(),
            },
            Some(reqs),
        )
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
        (
            RecipeDisplay::Shapeless {
                ingredients,
                result,
                station: station.clone(),
            },
            Some(reqs),
        )
    }
}

/// 按 display id（= 配方表序）取单条展示形（P98 PlaceGhostRecipe 用；
/// 越界返回 `None`，调用方安全忽略）。与 Add 同表同口径。
pub fn recipe_display_for_id(display_id: i32) -> Option<RecipeDisplay> {
    let r = mc_world::crafting::RECIPES.get(display_id as usize)?;
    // display_id-as-usize 对负数会变成巨大值、get 必 None，已在上行覆盖。
    Some(display_and_requirements(r, &crafting_station_slot()).0)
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
        let (display, requirements) = display_and_requirements(r, &station);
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

/// 排序去重（属性集是集合语义；发送序确定便于单测 pin）。
fn sorted_union(mut items: Vec<i32>) -> Vec<i32> {
    items.sort_unstable();
    items.dedup();
    items
}

/// smithing 料展开：正数是物品 id，负数是 `SMITH_TAGS` 标签引用（`-(index+1)`）。
fn smith_need_items(need: i32, out: &mut Vec<i32>) {
    if need >= 0 {
        out.push(need);
    } else if let Some(members) =
        mc_world::smithing::SMITH_TAGS.get((-need - 1) as usize)
    {
        out.extend_from_slice(members);
    }
}

/// 由本服配方表构造真 UpdateRecipes（P98；Join 上路线）。
///
/// `itemSets` 9 键按 `RecipePropertySet` 26.3 注册序，内容按
/// `RecipeManager.RECIPE_PROPERTY_SETS` 提取器口径并集：
/// smithing 三槽取 transform/trim 两表的 template/base/addition 列展开；
/// furnace 四类输入取各自表 `input` 列并集（生成表已把 tag 输入展开成行，
/// 并集与 vanilla 对 Ingredient.items() 取并集等价）；
/// brewing_input 取酿造表瓶子列并集（实测即 potion/splash/lingering 三瓶），
/// brewing_reagent 取试剂列并集。切石机取 `STONECUTTING` 全表序。
pub fn update_recipes_entries() -> UpdateRecipes {
    // smithing 三集：transform (template, base, addition, output, count, name)；
    // trim (template, base, addition, pattern, name)。
    let (mut s_base, mut s_template, mut s_addition) = (Vec::new(), Vec::new(), Vec::new());
    for (t, b, a, _, _, _) in mc_world::smithing::TRANSFORM {
        smith_need_items(*t, &mut s_template);
        smith_need_items(*b, &mut s_base);
        smith_need_items(*a, &mut s_addition);
    }
    for (t, b, a, _, _) in mc_world::smithing::TRIM {
        smith_need_items(*t, &mut s_template);
        smith_need_items(*b, &mut s_base);
        smith_need_items(*a, &mut s_addition);
    }
    let furnace_inputs = |table: &[mc_world::furnace::CookRecipe]| {
        sorted_union(table.iter().map(|r| r.input).collect())
    };
    // brewing: (瓶子, 输入药水下标, 试剂, 产物瓶, 输出下标, 名)。
    let (mut brew_in, mut brew_reagent) = (Vec::new(), Vec::new());
    for row in mc_world::brewing::BREWING {
        brew_in.push(row.0);
        brew_reagent.push(row.2);
    }
    let item_sets = vec![
        ("minecraft:smithing_base".to_string(), sorted_union(s_base)),
        ("minecraft:smithing_template".to_string(), sorted_union(s_template)),
        ("minecraft:smithing_addition".to_string(), sorted_union(s_addition)),
        (
            "minecraft:furnace_input".to_string(),
            furnace_inputs(mc_world::furnace::SMELTING),
        ),
        (
            "minecraft:blast_furnace_input".to_string(),
            furnace_inputs(mc_world::furnace::BLASTING),
        ),
        (
            "minecraft:smoker_input".to_string(),
            furnace_inputs(mc_world::furnace::SMOKING),
        ),
        (
            "minecraft:campfire_input".to_string(),
            furnace_inputs(mc_world::furnace::CAMPFIRE),
        ),
        ("minecraft:brewing_input".to_string(), sorted_union(brew_in)),
        ("minecraft:brewing_reagent".to_string(), sorted_union(brew_reagent)),
    ];
    let stonecutter_recipes = mc_world::stonecutting::STONECUTTING
        .iter()
        .map(|(input, output, count, _name)| StonecutterRecipeEntry {
            input: HolderSet::Direct(vec![*input]),
            result: SlotDisplay::ItemStack { item: *output, count: *count },
        })
        .collect();
    UpdateRecipes { item_sets, stonecutter_recipes }
}

/// Join 下发的 UpdateRecipes 包体（P98 真内容：9 集 + 351 切石机，见模块头）。
pub fn update_recipes_body() -> Vec<u8> {
    let mut body = Vec::new();
    update_recipes_entries().encode_body(&mut body);
    body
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
                if let SlotDisplay::Tag(set) = s {
                    match set {
                        HolderSet::Direct(members) => {
                            assert!(!members.is_empty(), "Tag must be non-empty direct set");
                            for m in members {
                                assert!(*m >= 0, "tag member must be item id");
                            }
                        }
                        HolderSet::Named(name) => {
                            assert!(!name.is_empty(), "named Tag must carry a tag name");
                        }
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
        // P98：acacia_planks 的料恰是原版标签 acacia_logs → 具名形（具名表 pin 见
        // `named_tag_table_matches_vanilla_item_tags_exactly`）；选项列表配料
        // （dye_black_bed 的 15 色床并集）无对应标签 → 直接形全量成员。
        let add = recipe_book_add_entries();
        let by_name = |name: &str| {
            add.entries
                .iter()
                .find(|e| mc_world::crafting::RECIPES[e.id as usize].name == name)
                .unwrap_or_else(|| panic!("{name}"))
        };
        let e = by_name("acacia_planks");
        match &e.display {
            mc_protocol::packets::RecipeDisplay::Shapeless { ingredients, .. } => {
                assert_eq!(ingredients.len(), 1);
                assert_eq!(
                    ingredients[0],
                    SlotDisplay::Tag(HolderSet::named("minecraft:acacia_logs")),
                    "exact-tag ingredient must use named HolderSet"
                );
                let reqs = e.requirements.as_ref().unwrap();
                assert_eq!(reqs[0], Ingredient::named("minecraft:acacia_logs"));
            }
            other => panic!("acacia_planks must be shapeless, got {other:?}"),
        }
        // stick（#minecraft:planks，两格）→ 具名 planks（与 wooden_tool_materials
        // 同成员，配方 JSON 实际用 planks，见具名表注释）。
        let stick = by_name("stick");
        match &stick.display {
            mc_protocol::packets::RecipeDisplay::Shaped { slots, .. } => {
                assert_eq!(slots.len(), 2);
                assert!(slots.iter().all(|s| *s == SlotDisplay::Tag(HolderSet::named("minecraft:planks"))));
            }
            other => panic!("stick must be shaped, got {other:?}"),
        }
        // dye_black_bed：第二料是选项列表（15 色床），无标签 → 直接形多成员。
        let dye = by_name("dye_black_bed");
        match &dye.display {
            mc_protocol::packets::RecipeDisplay::Shapeless { ingredients, .. } => {
                assert_eq!(ingredients.len(), 2);
                match &ingredients[1] {
                    SlotDisplay::Tag(HolderSet::Direct(members)) => {
                        assert_eq!(members.len(), 15, "ALT choice list stays direct multi-member");
                    }
                    other => panic!("dye choice ingredient must be direct Tag, got {other:?}"),
                }
            }
            other => panic!("dye_black_bed must be shapeless, got {other:?}"),
        }
    }

    #[test]
    fn named_tag_table_matches_vanilla_item_tags_exactly() {
        // P98 具名表完备性 pin：对 Configuration 期下发的原版 UpdateTags 抓包
        // （`minecraft:item` 注册表 236 标签）逐组核对 CRAFT_TAGS 全部 147 组：
        // 有同成员集标签 ⇔ 具名表给出名字、且该名字的成员集与本组相等。
        use mc_protocol::packets::{ConfigUpdateTags, vanilla_config_777};
        let (cap, used) =
            ConfigUpdateTags::decode_body(vanilla_config_777::VANILLA_CONFIG_UPDATE_TAGS_BODY_777)
                .expect("vanilla update_tags capture must decode");
        assert_eq!(used, vanilla_config_777::VANILLA_CONFIG_UPDATE_TAGS_BODY_777.len());
        let item_reg = cap
            .registries
            .iter()
            .find(|r| r.registry_id == "minecraft:item")
            .expect("vanilla capture must carry minecraft:item tags");
        let sorted_set = |mut v: Vec<i32>| {
            v.sort_unstable();
            v.dedup();
            v
        };
        let mut named_count = 0usize;
        for (idx, members) in mc_world::crafting::CRAFT_TAGS.iter().enumerate() {
            let need = -(idx as i32) - 1;
            let want = sorted_set(members.to_vec());
            let same: Vec<&str> = item_reg
                .tags
                .iter()
                .filter(|t| sorted_set(t.entries.clone()) == want)
                .map(|t| t.name.as_str())
                .collect();
            match named_tag_for_need(need) {
                Some(name) => {
                    named_count += 1;
                    assert!(!same.is_empty(), "need {need} named {name} but no vanilla tag has its members");
                    let entry = item_reg
                        .tags
                        .iter()
                        .find(|t| t.name == name)
                        .unwrap_or_else(|| panic!("named tag {name} must exist in vanilla item tags"));
                    assert_eq!(sorted_set(entry.entries.clone()), want, "named tag {name} members must equal CRAFT_TAGS[{idx}]");
                }
                None => {
                    assert!(same.is_empty(), "need {need} has vanilla tags {same:?} with identical members but table gives no name");
                }
            }
        }
        assert_eq!(mc_world::crafting::CRAFT_TAGS.len(), 147);
        assert_eq!(named_count, 28, "exactly the 28 exact-tag sets go named");
        // 全表槽位口径：每个 need 的槽位形态与具名表一致（具名/直接单物品/直接标签）。
        for r in mc_world::crafting::RECIPES {
            for (need, _) in r.needs {
                let slot = tag_slot_for_need(*need);
                if *need >= 0 {
                    assert_eq!(slot, SlotDisplay::Tag(HolderSet::Direct(vec![*need])));
                } else if let Some(name) = named_tag_for_need(*need) {
                    assert_eq!(slot, SlotDisplay::Tag(HolderSet::Named(name.to_string())));
                }
            }
        }
        // 负 need 但无具名表项时必须是直接多成员（或未知空集退化 Empty）。
        assert_eq!(named_tag_for_need(1), None);
        assert_eq!(named_tag_for_need(0), None);
        assert_eq!(named_tag_for_need(-999), None);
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
    fn join_update_body_is_true_content_9_sets_and_351_stonecutter() {
        // P98 真内容：不再是 [0x00,0x00] 空形，也不再是 P92 的 1185 条旧形。
        let body = update_recipes_body();
        assert_ne!(body, vec![0x00, 0x00], "join must send true UpdateRecipes content");
        assert!(body.len() > 1_000 && body.len() < 100_000, "true UpdateRecipes size sane, got {}", body.len());
        let (got, used) = UR::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        let ur = update_recipes_entries();
        assert_eq!(got, ur);
        // 9 键注册序 exact（RecipePropertySet 26.3 序；brewing 两键单数）。
        let keys: Vec<&str> = ur.item_sets.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            keys,
            [
                "minecraft:smithing_base",
                "minecraft:smithing_template",
                "minecraft:smithing_addition",
                "minecraft:furnace_input",
                "minecraft:blast_furnace_input",
                "minecraft:smoker_input",
                "minecraft:campfire_input",
                "minecraft:brewing_input",
                "minecraft:brewing_reagent",
            ]
        );
        assert_eq!(ur.item_sets.len(), UPDATE_RECIPES_ITEM_SET_COUNT);
        assert_eq!(UPDATE_RECIPES_ITEM_SET_COUNT, 9);
        // 每集非空、排序去重、物品 id 合法。
        for (key, items) in &ur.item_sets {
            assert!(!items.is_empty(), "{key} must be non-empty");
            assert!(items.windows(2).all(|w| w[0] < w[1]), "{key} must be sorted deduped");
            assert!(items.iter().all(|i| *i >= 0), "{key} item ids must be >= 0");
        }
        let set_of = |key: &str| ur.item_sets.iter().find(|(k, _)| k == key).unwrap().1.clone();
        // brewing_input 实测三瓶（potion/splash/lingering）——与酿造 JSON 输入项一致。
        let potion = mc_registry::item_id("minecraft:potion").unwrap() as i32;
        let splash = mc_registry::item_id("minecraft:splash_potion").unwrap() as i32;
        let lingering = mc_registry::item_id("minecraft:lingering_potion").unwrap() as i32;
        let mut want_brew = vec![potion, splash, lingering];
        want_brew.sort_unstable();
        assert_eq!(set_of("minecraft:brewing_input"), want_brew);
        // brewing_reagent = 酿造表试剂列并集（21 件，独立复算防列错位）。
        let mut want_reag: Vec<i32> = mc_world::brewing::BREWING.iter().map(|r| r.2).collect();
        want_reag.sort_unstable();
        want_reag.dedup();
        assert_eq!(set_of("minecraft:brewing_reagent"), want_reag);
        assert_eq!(want_reag.len(), 21);
        // furnace 四输入集 = 各表 input 并集（与 blast/smoker 等互不串列）。
        for (key, table) in [
            ("minecraft:furnace_input", mc_world::furnace::SMELTING),
            ("minecraft:blast_furnace_input", mc_world::furnace::BLASTING),
            ("minecraft:smoker_input", mc_world::furnace::SMOKING),
            ("minecraft:campfire_input", mc_world::furnace::CAMPFIRE),
        ] {
            let mut want: Vec<i32> = table.iter().map(|r| r.input).collect();
            want.sort_unstable();
            want.dedup();
            assert_eq!(set_of(key), want, "{key} must be its own table's input union");
        }
        // smithing_addition 含 trim 材料集（11）+ netherite_tool_materials（1，已含）；
        // smithing_base 含 trimmable armor（29）等，独立展开复算一遍防槽列错位。
        let expand = |need: i32, out: &mut Vec<i32>| {
            if need >= 0 {
                out.push(need);
            } else if let Some(m) = mc_world::smithing::SMITH_TAGS.get((-need - 1) as usize) {
                out.extend_from_slice(m);
            }
        };
        let (mut wb, mut wt, mut wa) = (Vec::new(), Vec::new(), Vec::new());
        for (t, b, a, _, _, _) in mc_world::smithing::TRANSFORM {
            expand(*t, &mut wt);
            expand(*b, &mut wb);
            expand(*a, &mut wa);
        }
        for (t, b, a, _, _) in mc_world::smithing::TRIM {
            expand(*t, &mut wt);
            expand(*b, &mut wb);
            expand(*a, &mut wa);
        }
        for (v, key) in [(wb, "minecraft:smithing_base"), (wt, "minecraft:smithing_template"), (wa, "minecraft:smithing_addition")] {
            let mut want = v;
            want.sort_unstable();
            want.dedup();
            assert_eq!(set_of(key), want, "{key} union mismatch");
        }
        // 切石机 351 条与表一一对应（表序、单物品直输入、产物 ItemStack）。
        assert_eq!(ur.stonecutter_recipes.len(), 351);
        assert_eq!(ur.stonecutter_recipes.len(), UPDATE_RECIPES_STONECUTTER_COUNT);
        assert_eq!(mc_world::stonecutting::STONECUTTING.len(), 351);
        for (e, (input, output, count, _name)) in
            ur.stonecutter_recipes.iter().zip(mc_world::stonecutting::STONECUTTING.iter())
        {
            assert_eq!(e.input, HolderSet::Direct(vec![*input]));
            assert_eq!(e.result, SlotDisplay::ItemStack { item: *output, count: *count });
        }
        // 工作台表规模 pin 不变（Add 的 1185 与四页分布常量仍成立）。
        assert_eq!(mc_world::crafting::RECIPES.len(), 1185);
        assert_eq!(UPDATE_RECIPES_ENTRY_COUNT, 1185);
        assert_eq!(UPDATE_RECIPES_CATEGORY_DISTRIBUTION, (493, 120, 108, 464));
    }

    #[test]
    fn recipe_display_for_id_matches_add_entries() {
        // P98 幽灵包取数口径：单条 display 与 Add 对应条目逐项一致；越界 None。
        let add = recipe_book_add_entries();
        for id in [0i32, 7, 1184] {
            assert_eq!(recipe_display_for_id(id), Some(add.entries[id as usize].display.clone()));
        }
        assert_eq!(recipe_display_for_id(1185), None);
        assert_eq!(recipe_display_for_id(-1), None);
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
