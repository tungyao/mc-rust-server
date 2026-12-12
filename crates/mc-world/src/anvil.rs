//! anvil: P127 铁砧纯逻辑——同种合并修理 + 材料修理（无 IO、无发包）。
//!
//! 槽位（vanilla `AnvilMenu` / Pumpkin 26.3 `AnvilScreenHandler` 同序）：
//! 0 输入（待修件）、1 附加（同种件或修理材料）、2 结果，之后接玩家背包
//! 36 槽（窗口 3..=38 -> 玩家槽 9..=44，win+6，与附魔台同映射）。
//!
//! **合并公式**（依据等级 B：Pumpkin 26.3 `anvil_screen_handler.rs:create_result`
//! 的工具合并分支，与 vanilla 一致——本服按任务口径原样取用）:
//! ```text
//! remaining_i   = max_damage_i - damage_i        （damage 缺省 0，钳 0..=max）
//! merged_damage = max(0, max_damage
//!                    - (remaining_l + remaining_r + max_damage*12/100))
//! ```
//! `max_damage*12/100` 为整数除（向下取整）；结果耐久钳在上限内（damage ≥ 0）。
//! 仅当 `merged_damage < damage_l`（真有修复收益：左件已损且合并后更耐用）
//! 才有结果；双双完好 / 右件无贡献时结果为空（vanilla 同分支的
//! `result_damage < result.get_damage()` 守卫）。
//!
//! **附魔口径（v1 简化，与 vanilla 的差异写明）**：结果组件取**左件**全套
//! （含 `enchantments`、自定义名等，右件组件一律丢弃后者除外）。为避免
//! 静默吞没右件附魔，本服**拒绝合并**于：右件带有左件所没有的附魔，或同一
//! 附魔左右等级不同（vanilla 会合并升级/叠加新附魔，此为有意偏离，见
//! [`merge_enchant_conflict`]）。右件附魔与左件完全一致时放行（结果即左件
//! 附魔，无信息损失）。改名（rename）与附魔书应用不在 v1：相应组合无结果。
//!
//! **材料修理**（依据等级 B：仓库 `data/777/full/items.json` 的
//! `minecraft:repairable` 组件（75 件）与 `tags_item/*.json` 成员表交叉
//! 解析得到的修理材料表，见 [`REPAIRABLE`] 头注与 `scripts/gen_anvil.py`；
//! 每单位材料修复量与消耗条数口径取 Pumpkin 26.3 handler 的材料分支，
//! 与 vanilla 一致）：
//! ```text
//! per_unit       = max_damage / 4                 （整除；left 已损才成立）
//! units_needed   = ceil(damage_l / per_unit)
//! units_used     = min(units_needed, 右槽数量)
//! result_damage  = damage_l - min(damage_l, units_used * per_unit)
//! ```
//! 右槽非左件的合法修理材料时逐件判定（[`is_repair_material_for`]）。
//!
//! **XP 成本（本服简化，具名常量；依据等级 B 的“基础价”部分）**：合并
//! [`MERGE_XP_LEVEL_COST`]=2 级、材料修理每单位
//! [`MATERIAL_XP_PER_UNIT`]=1 级，与 Pumpkin/vanilla 的 `price += 2`（合并）
//! / `price += 1`（每单位材料）同值；**简化掉**的部分（与 vanilla 的差异）:
//! 不计 `repair_cost` 组件的 prior-work 税（左右件该组件不读）、不计附魔
//! 合并费、不设 40 级“太贵”上限（等级门槛只看本服基础价）。扣除语义与
//! 结果预览的等级门槛在 GUI 层（mc-network `login_route::anvil`）：
//! 玩家等级 < 成本时结果槽为空、取走无操作（与附魔台 P113 同权威口径）。
//!
//! GUI 层（开窗/点击/取件/落盘）在 mc-network；本模块只出纯函数。

use crate::inventory_components::StackWithComponents;

/// 本服铁砧窗口 ID。现有占用（以代码常量为准，2026-12 核查）：0 玩家背包、
/// 1 工作台（`crafting::CRAFT9_WINDOW_ID`）、2 切石机、3/4/5 炉子三类、
/// 6 箱子、7 酿造、8 锻造、9 交易、13 附魔台——取首个空位 10
/// （11/12/14.. 亦空，但 10 为最小空位，单测 pin 不撞号）。
pub const WINDOW_ID: i32 = 10;
/// 26.3 菜单类型 `anvil`（双源见 mc-protocol `ANVIL_MENU_TYPE_ID` 头注）。
pub const ANVIL_MENU_TYPE_ID: i32 = mc_protocol::packets::ANVIL_MENU_TYPE_ID;
pub const INPUT_SLOT: i16 = 0;
pub const ADDITIONAL_SLOT: i16 = 1;
pub const RESULT_SLOT: i16 = 2;
/// 窗口 3..=38 -> 玩家背包 9..=44（win+6）。
pub const INV_BEGIN: i16 = 3;
pub const INV_END: i16 = 38;

/// 合并耐久加成百分比（vanilla/Pumpkin 同值，依据等级 B，见模块头）。
pub const MERGE_BONUS_PERCENT: i32 = 12;
/// 合并一次的基础经验等级价（Pumpkin/vanilla `price += 2`；本服简化常量）。
pub const MERGE_XP_LEVEL_COST: i32 = 2;
/// 材料修理每单位材料的基础经验等级价（Pumpkin/vanilla `price += 1`/单位）。
pub const MATERIAL_XP_PER_UNIT: i32 = 1;
/// 材料修理：每单位材料修复 `max_damage / MATERIAL_REPAIR_DIVISOR` 点
/// （整除；vanilla/Pumpkin 同口径，依据等级 B）。
pub const MATERIAL_REPAIR_DIVISOR: i32 = 4;

/// 铁砧方块的三段磨损状态（data/777/full/blocks.json：anvil 520 /
/// chipped_anvil 521 / damaged_anvil 522，各 4 个朝向状态连续排列；
/// 单测 pin 首状态 12962..12973 全区间）。朝向由放置时的玩家朝向决定，
/// 本服放置恒 default 状态，但右键判定认全 12 个状态以兼容原生地形放置。
pub fn is_anvil_block(state: u16) -> bool {
    // 每段 4 个 facing 状态连续；区间由生成表首状态派生（见单测 pin）。
    const FIRST: u16 = crate::state_index_id(mc_registry::BLOCK_STATES, "minecraft:anvil", 0);
    const LAST: u16 =
        crate::state_index_id(mc_registry::BLOCK_STATES, "minecraft:damaged_anvil", 3);
    (FIRST..=LAST).contains(&state)
}

/// 该栈剩余耐久：`max_damage_for - damage`，钳 `0..=max`；非可损耗物品
/// （无上限）返回 `None`。
pub fn remaining_durability(stack: &StackWithComponents) -> Option<i32> {
    let max = crate::tool_durability::max_damage_for(stack)?;
    let used = stack.damage().unwrap_or(0).clamp(0, max);
    Some(max - used)
}

/// 合并后的 damage（纯数值公式，见模块头；供金例单测直接钉数值）。
/// `max_damage` 取左件口径；调用方须保证两件已损判定另行处理
/// （[`merge_outcome`] 内含收益守卫）。
pub fn merged_damage(max_damage: i32, damage_l: i32, damage_r: i32) -> i32 {
    let max = max_damage.max(0);
    let rem_l = (max - damage_l.clamp(0, max)).max(0);
    let rem_r = (max - damage_r.clamp(0, i32::MAX)).max(0);
    // rem_r 以右件自身上限计（同物品 id 时与 max 相同；自定义上限件才可能差）。
    let remaining = rem_l + rem_r + max * MERGE_BONUS_PERCENT / 100;
    (max - remaining).max(0)
}

/// 附魔冲突（v1 拒绝合并口径，见模块头）：右件带有左件没有的附魔，或同一
/// 附魔 holder 左右等级不同。无 `enchantments` 组件按空表（两件皆无附魔时
/// 不冲突）。
pub fn merge_enchant_conflict(left: &StackWithComponents, right: &StackWithComponents) -> bool {
    let l = left.enchantments().unwrap_or_default();
    let r = right.enchantments().unwrap_or_default();
    r.iter().any(|(holder, level)| {
        l.iter()
            .find(|(lh, _)| lh == holder)
            .map(|(_, ll)| ll != level)
            .unwrap_or(true)
    })
}

/// 合并结果的产生方式（结算时据此扣右槽：合并整件扣 1、材料按单位扣）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnvilKind {
    /// 左右同种合并（右槽扣 1 件）。
    Merge,
    /// 材料修理（右槽扣 `units` 单位）。
    Material { units: i32 },
}

/// 预览/取走共用的结果（组件取左件、count=1）+ 经验等级成本。
#[derive(Debug, Clone, PartialEq)]
pub struct AnvilOutcome {
    pub stack: StackWithComponents,
    pub kind: AnvilKind,
    pub xp_levels: i32,
}

/// 同种合并预览（不查 XP）：左右物品 id 全等、皆可损耗、无附魔冲突、且
/// 合并后 damage 真下降时返回结果（公式见模块头）。
pub fn merge_outcome(
    left: &StackWithComponents,
    right: &StackWithComponents,
) -> Option<AnvilOutcome> {
    if left.item_id != right.item_id || left.count <= 0 || right.count <= 0 {
        return None;
    }
    let max_l = crate::tool_durability::max_damage_for(left)?;
    let max_r = crate::tool_durability::max_damage_for(right)?;
    if merge_enchant_conflict(left, right) {
        return None;
    }
    let dmg_l = left.damage().unwrap_or(0).clamp(0, max_l);
    let dmg_r = right.damage().unwrap_or(0).clamp(0, max_r);
    // 右件剩余按其自身上限计；同 id 同上限时与 merged_damage(max_l,..) 等价。
    let rem_r = max_r - dmg_r;
    let bonus = max_l * MERGE_BONUS_PERCENT / 100;
    let remaining = (max_l - dmg_l) + rem_r + bonus;
    let merged = (max_l - remaining).max(0);
    if merged >= dmg_l {
        return None; // 无收益（双双完好、或右件补不回头）：vanilla 同守卫。
    }
    let mut stack = left.clone();
    stack.count = 1;
    stack.set_damage(Some(merged));
    Some(AnvilOutcome {
        stack,
        kind: AnvilKind::Merge,
        xp_levels: MERGE_XP_LEVEL_COST,
    })
}

/// 材料修理预览（不查 XP）：左件已损、右件是左件的合法修理材料时返回
/// 结果（公式见模块头；`per_unit<=0` 的极小上限物品无材料结果，与
/// Pumpkin 的 `repair_amount<=0` 早退一致）。
pub fn material_outcome(
    left: &StackWithComponents,
    right: &StackWithComponents,
) -> Option<AnvilOutcome> {
    if left.count <= 0 || right.count <= 0 || !is_repair_material_for(left.item_id, right.item_id) {
        return None;
    }
    let max = crate::tool_durability::max_damage_for(left)?;
    let dmg = left.damage().unwrap_or(0).clamp(0, max);
    if dmg <= 0 {
        return None;
    }
    let per_unit = max / MATERIAL_REPAIR_DIVISOR;
    if per_unit <= 0 {
        return None;
    }
    let units_needed = (dmg + per_unit - 1) / per_unit;
    let units = units_needed.min(right.count);
    if units <= 0 {
        return None;
    }
    let repaired = (units * per_unit).min(dmg);
    let mut stack = left.clone();
    stack.count = 1;
    stack.set_damage(Some(dmg - repaired));
    Some(AnvilOutcome {
        stack,
        kind: AnvilKind::Material { units },
        xp_levels: MATERIAL_XP_PER_UNIT * units,
    })
}

/// 当前两槽的预览结果（不查玩家等级；等级门槛由 GUI 层叠加）：
/// 先合并（同种件）后材料（两类右槽互斥——修理材料不是待修件本身，
/// 顺序只影响“物品既是自身又是自身材料”的不存在情形）。
pub fn anvil_outcome(
    left: &StackWithComponents,
    right: &StackWithComponents,
) -> Option<AnvilOutcome> {
    merge_outcome(left, right).or_else(|| material_outcome(left, right))
}

/// 等级门槛：玩家等级 ≥ 成本才可预览/取走（与附魔台权威口径同形态）。
pub fn affordable(outcome: &AnvilOutcome, player_level: i32) -> bool {
    player_level >= outcome.xp_levels
}

// ---------------------------------------------------------------------------
// 修理材料表（生成区）：`scripts/gen_anvil.py` 从
// `data/777/full/items.json` 的 `minecraft:repairable` 组件 + `tags_item`
// 成员表派生（标签递归展开）；勿手改，改数据后重跑脚本（`--check` 校验）。
// 表外物品（无 repairable 组件，如 bow）无材料结果。
// ---------------------------------------------------------------------------

/// `(待修物品, [合法修理材料])`，全名口径（`minecraft:` 前缀），共 75 件。
#[rustfmt::skip]
pub const REPAIRABLE: &[(&str, &[&str])] = &[
    // === GEN-REPAIRABLE-START ===
    ("minecraft:chainmail_boots", &["minecraft:iron_ingot"]),
    ("minecraft:chainmail_chestplate", &["minecraft:iron_ingot"]),
    ("minecraft:chainmail_helmet", &["minecraft:iron_ingot"]),
    ("minecraft:chainmail_leggings", &["minecraft:iron_ingot"]),
    ("minecraft:copper_axe", &["minecraft:copper_ingot"]),
    ("minecraft:copper_boots", &["minecraft:copper_ingot"]),
    ("minecraft:copper_chestplate", &["minecraft:copper_ingot"]),
    ("minecraft:copper_helmet", &["minecraft:copper_ingot"]),
    ("minecraft:copper_hoe", &["minecraft:copper_ingot"]),
    ("minecraft:copper_leggings", &["minecraft:copper_ingot"]),
    ("minecraft:copper_pickaxe", &["minecraft:copper_ingot"]),
    ("minecraft:copper_shovel", &["minecraft:copper_ingot"]),
    ("minecraft:copper_spear", &["minecraft:copper_ingot"]),
    ("minecraft:copper_sword", &["minecraft:copper_ingot"]),
    ("minecraft:diamond_axe", &["minecraft:diamond"]),
    ("minecraft:diamond_boots", &["minecraft:diamond"]),
    ("minecraft:diamond_chestplate", &["minecraft:diamond"]),
    ("minecraft:diamond_helmet", &["minecraft:diamond"]),
    ("minecraft:diamond_hoe", &["minecraft:diamond"]),
    ("minecraft:diamond_leggings", &["minecraft:diamond"]),
    ("minecraft:diamond_pickaxe", &["minecraft:diamond"]),
    ("minecraft:diamond_shovel", &["minecraft:diamond"]),
    ("minecraft:diamond_spear", &["minecraft:diamond"]),
    ("minecraft:diamond_sword", &["minecraft:diamond"]),
    ("minecraft:elytra", &["minecraft:phantom_membrane"]),
    ("minecraft:golden_axe", &["minecraft:gold_ingot"]),
    ("minecraft:golden_boots", &["minecraft:gold_ingot"]),
    ("minecraft:golden_chestplate", &["minecraft:gold_ingot"]),
    ("minecraft:golden_helmet", &["minecraft:gold_ingot"]),
    ("minecraft:golden_hoe", &["minecraft:gold_ingot"]),
    ("minecraft:golden_leggings", &["minecraft:gold_ingot"]),
    ("minecraft:golden_pickaxe", &["minecraft:gold_ingot"]),
    ("minecraft:golden_shovel", &["minecraft:gold_ingot"]),
    ("minecraft:golden_spear", &["minecraft:gold_ingot"]),
    ("minecraft:golden_sword", &["minecraft:gold_ingot"]),
    ("minecraft:iron_axe", &["minecraft:iron_ingot"]),
    ("minecraft:iron_boots", &["minecraft:iron_ingot"]),
    ("minecraft:iron_chestplate", &["minecraft:iron_ingot"]),
    ("minecraft:iron_helmet", &["minecraft:iron_ingot"]),
    ("minecraft:iron_hoe", &["minecraft:iron_ingot"]),
    ("minecraft:iron_leggings", &["minecraft:iron_ingot"]),
    ("minecraft:iron_pickaxe", &["minecraft:iron_ingot"]),
    ("minecraft:iron_shovel", &["minecraft:iron_ingot"]),
    ("minecraft:iron_spear", &["minecraft:iron_ingot"]),
    ("minecraft:iron_sword", &["minecraft:iron_ingot"]),
    ("minecraft:leather_boots", &["minecraft:leather"]),
    ("minecraft:leather_chestplate", &["minecraft:leather"]),
    ("minecraft:leather_helmet", &["minecraft:leather"]),
    ("minecraft:leather_leggings", &["minecraft:leather"]),
    ("minecraft:mace", &["minecraft:breeze_rod"]),
    ("minecraft:netherite_axe", &["minecraft:netherite_ingot"]),
    ("minecraft:netherite_boots", &["minecraft:netherite_ingot"]),
    ("minecraft:netherite_chestplate", &["minecraft:netherite_ingot"]),
    ("minecraft:netherite_helmet", &["minecraft:netherite_ingot"]),
    ("minecraft:netherite_hoe", &["minecraft:netherite_ingot"]),
    ("minecraft:netherite_leggings", &["minecraft:netherite_ingot"]),
    ("minecraft:netherite_pickaxe", &["minecraft:netherite_ingot"]),
    ("minecraft:netherite_shovel", &["minecraft:netherite_ingot"]),
    ("minecraft:netherite_spear", &["minecraft:netherite_ingot"]),
    ("minecraft:netherite_sword", &["minecraft:netherite_ingot"]),
    ("minecraft:shield", &["minecraft:oak_planks", "minecraft:spruce_planks", "minecraft:birch_planks", "minecraft:jungle_planks", "minecraft:acacia_planks", "minecraft:dark_oak_planks", "minecraft:pale_oak_planks", "minecraft:crimson_planks", "minecraft:warped_planks", "minecraft:mangrove_planks", "minecraft:bamboo_planks", "minecraft:cherry_planks", "minecraft:poplar_planks"]),
    ("minecraft:stone_axe", &["minecraft:cobblestone", "minecraft:blackstone", "minecraft:cobbled_deepslate"]),
    ("minecraft:stone_hoe", &["minecraft:cobblestone", "minecraft:blackstone", "minecraft:cobbled_deepslate"]),
    ("minecraft:stone_pickaxe", &["minecraft:cobblestone", "minecraft:blackstone", "minecraft:cobbled_deepslate"]),
    ("minecraft:stone_shovel", &["minecraft:cobblestone", "minecraft:blackstone", "minecraft:cobbled_deepslate"]),
    ("minecraft:stone_spear", &["minecraft:cobblestone", "minecraft:blackstone", "minecraft:cobbled_deepslate"]),
    ("minecraft:stone_sword", &["minecraft:cobblestone", "minecraft:blackstone", "minecraft:cobbled_deepslate"]),
    ("minecraft:turtle_helmet", &["minecraft:turtle_scute"]),
    ("minecraft:wolf_armor", &["minecraft:armadillo_scute"]),
    ("minecraft:wooden_axe", &["minecraft:oak_planks", "minecraft:spruce_planks", "minecraft:birch_planks", "minecraft:jungle_planks", "minecraft:acacia_planks", "minecraft:dark_oak_planks", "minecraft:pale_oak_planks", "minecraft:crimson_planks", "minecraft:warped_planks", "minecraft:mangrove_planks", "minecraft:bamboo_planks", "minecraft:cherry_planks", "minecraft:poplar_planks"]),
    ("minecraft:wooden_hoe", &["minecraft:oak_planks", "minecraft:spruce_planks", "minecraft:birch_planks", "minecraft:jungle_planks", "minecraft:acacia_planks", "minecraft:dark_oak_planks", "minecraft:pale_oak_planks", "minecraft:crimson_planks", "minecraft:warped_planks", "minecraft:mangrove_planks", "minecraft:bamboo_planks", "minecraft:cherry_planks", "minecraft:poplar_planks"]),
    ("minecraft:wooden_pickaxe", &["minecraft:oak_planks", "minecraft:spruce_planks", "minecraft:birch_planks", "minecraft:jungle_planks", "minecraft:acacia_planks", "minecraft:dark_oak_planks", "minecraft:pale_oak_planks", "minecraft:crimson_planks", "minecraft:warped_planks", "minecraft:mangrove_planks", "minecraft:bamboo_planks", "minecraft:cherry_planks", "minecraft:poplar_planks"]),
    ("minecraft:wooden_shovel", &["minecraft:oak_planks", "minecraft:spruce_planks", "minecraft:birch_planks", "minecraft:jungle_planks", "minecraft:acacia_planks", "minecraft:dark_oak_planks", "minecraft:pale_oak_planks", "minecraft:crimson_planks", "minecraft:warped_planks", "minecraft:mangrove_planks", "minecraft:bamboo_planks", "minecraft:cherry_planks", "minecraft:poplar_planks"]),
    ("minecraft:wooden_spear", &["minecraft:oak_planks", "minecraft:spruce_planks", "minecraft:birch_planks", "minecraft:jungle_planks", "minecraft:acacia_planks", "minecraft:dark_oak_planks", "minecraft:pale_oak_planks", "minecraft:crimson_planks", "minecraft:warped_planks", "minecraft:mangrove_planks", "minecraft:bamboo_planks", "minecraft:cherry_planks", "minecraft:poplar_planks"]),
    ("minecraft:wooden_sword", &["minecraft:oak_planks", "minecraft:spruce_planks", "minecraft:birch_planks", "minecraft:jungle_planks", "minecraft:acacia_planks", "minecraft:dark_oak_planks", "minecraft:pale_oak_planks", "minecraft:crimson_planks", "minecraft:warped_planks", "minecraft:mangrove_planks", "minecraft:bamboo_planks", "minecraft:cherry_planks", "minecraft:poplar_planks"]),
// === GEN-REPAIRABLE-END ===
];

/// 待修物品的合法修理材料物品 id 列表（表外/不可修返回空表）。
pub fn repair_materials(item_id: i32) -> Vec<i32> {
    let Some((_, name)) = mc_registry::ITEMS
        .iter()
        .find(|(id, _)| *id as i32 == item_id)
    else {
        return Vec::new();
    };
    let Some((_, mats)) = REPAIRABLE.iter().find(|(n, _)| n == name) else {
        return Vec::new();
    };
    mats.iter()
        .filter_map(|m| mc_registry::item_id(m).map(|id| id as i32))
        .collect()
}

/// `material_id` 是否是 `item_id` 的合法修理材料（数据表直查）。
pub fn is_repair_material_for(item_id: i32, material_id: i32) -> bool {
    repair_materials(item_id).contains(&material_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_protocol::packets::ComponentEntry;

    fn stack(item_id: i32, damage: i32) -> StackWithComponents {
        let mut s = StackWithComponents {
            item_id,
            count: 1,
            potion: None,
            components: Vec::new(),
            removed: Vec::new(),
        };
        s.set_damage(Some(damage));
        s
    }

    fn named(name: &str) -> i32 {
        mc_registry::item_id(&format!("minecraft:{name}")).unwrap() as i32
    }

    #[test]
    fn window_and_block_pins() {
        assert_eq!(WINDOW_ID, 10);
        assert_eq!(
            ANVIL_MENU_TYPE_ID, 8,
            "menu 双源值（jar 注册序 + Pumpkin 26.3 枚举序）"
        );
        assert_eq!((INPUT_SLOT, ADDITIONAL_SLOT, RESULT_SLOT), (0, 1, 2));
        assert_eq!((INV_BEGIN, INV_END), (3, 38));
        // 方块状态：anvil/chipped/damaged 各 4 状态 = 12962..=12973。
        assert!(is_anvil_block(12962));
        assert!(is_anvil_block(12973));
        assert!(!is_anvil_block(12961));
        assert!(!is_anvil_block(12974));
        assert!(!is_anvil_block(0));
    }

    /// 合并公式金例（数值钉死）：钻石剑 max=1561，两件各损 500。
    #[test]
    fn merge_formula_goldens() {
        // remaining = 1061+1061+1561*12/100(=187) = 2309 → damage 钳 0。
        assert_eq!(1561 * 12 / 100, 187);
        assert_eq!(merged_damage(1561, 500, 500), 0);
        // 铁镐 max=250：左损 200(剩 50)、右损 200(剩 50)、加成 30 → 剩 130 → damage 120。
        assert_eq!(merged_damage(250, 200, 200), 120);
        // 左损 240(剩 10) 右完好(剩 250) +30 → 满 → 0。
        assert_eq!(merged_damage(250, 240, 0), 0);
        // 双双完好 → 0（无收益守卫在 outcome 层拒绝，金例只钉公式值）。
        assert_eq!(merged_damage(250, 0, 0), 0);

        let sword = named("diamond_sword");
        let out = merge_outcome(&stack(sword, 500), &stack(sword, 500)).unwrap();
        assert_eq!(out.stack.damage(), Some(0));
        assert_eq!(out.kind, AnvilKind::Merge);
        assert_eq!(out.xp_levels, MERGE_XP_LEVEL_COST);

        let pick = named("iron_pickaxe");
        let out = merge_outcome(&stack(pick, 200), &stack(pick, 200)).unwrap();
        assert_eq!(out.stack.damage(), Some(120), "iron pickaxe merge gold");
        // 左件完好无收益 → 无结果。
        assert!(merge_outcome(&stack(pick, 0), &stack(pick, 200)).is_none());
        assert!(merge_outcome(&stack(pick, 0), &stack(pick, 0)).is_none());
        // 异种（剑+镐）不合并。
        assert!(merge_outcome(&stack(sword, 500), &stack(pick, 200)).is_none());
        // 非损耗同种（圆石）不合并。
        let stone = named("cobblestone");
        assert!(merge_outcome(&stack(stone, 0), &stack(stone, 0)).is_none());
    }

    #[test]
    fn merge_enchant_conflict_rules() {
        let sword = named("diamond_sword");
        let with = |holder: i32, lv: i32| {
            let mut s = stack(sword, 500);
            crate::enchanting::write_enchantment(&mut s, holder, lv);
            s
        };
        let sharp = crate::enchanting::FORTUNE_HOLDER;
        // 右件多带附魔 → 拒绝（丢弃即吞附魔）。
        assert!(merge_enchant_conflict(
            &with(sharp, 3),
            &with(crate::enchanting::UNBREAKING_HOLDER, 3)
        ));
        // 同附魔等级不同 → 拒绝（vanilla 会升级，本服拒绝并留未取材料）。
        assert!(merge_enchant_conflict(&with(sharp, 3), &with(sharp, 4)));
        assert!(merge_outcome(&with(sharp, 3), &with(sharp, 4)).is_none());
        // 完全一致 → 放行，结果取左件附魔（无损失）。
        let out = merge_outcome(&with(sharp, 3), &with(sharp, 3)).unwrap();
        assert_eq!(out.stack.enchantments(), Some(vec![(sharp, 3)]));
        // 左有右无 → 放行（左件附魔保留）。
        assert!(merge_outcome(&with(sharp, 3), &stack(sword, 500)).is_some());
        // 皆无附魔不冲突。
        assert!(!merge_enchant_conflict(&stack(sword, 1), &stack(sword, 1)));
    }

    #[test]
    fn material_formula_goldens() {
        let pick = named("iron_pickaxe"); // max 250, per 62
        let ingot = named("iron_ingot");
        let mut right = stack(ingot, 0);
        right.count = 4;
        // 损 125 → ceil(125/62)=3 单位 → 修 186(min 125) → 0；XP 3。
        let out = material_outcome(&stack(pick, 125), &right).unwrap();
        assert_eq!(out.stack.damage(), Some(0));
        assert_eq!(out.kind, AnvilKind::Material { units: 3 });
        assert_eq!(out.xp_levels, 3);
        // 材料不足：2 单位只修 124 → 损 1（125-124）。
        right.count = 2;
        let out = material_outcome(&stack(pick, 125), &right).unwrap();
        assert_eq!(out.stack.damage(), Some(1));
        assert_eq!(out.kind, AnvilKind::Material { units: 2 });
        // 损 62 → 恰 1 单位全满；完好件无材料结果。
        assert_eq!(
            material_outcome(&stack(pick, 62), &right)
                .unwrap()
                .stack
                .damage(),
            Some(0)
        );
        assert!(material_outcome(&stack(pick, 0), &right).is_none());
        // 错材料（钻石修铁镐）拒绝；钻石修钻石镐放行（per=390，损 500 → 2 单位修 780→0）。
        let dia = named("diamond");
        let dpick = named("diamond_pickaxe");
        assert!(material_outcome(&stack(pick, 100), &stack(dia, 0)).is_none());
        let out = material_outcome(&stack(dpick, 500), &{
            let mut r = stack(dia, 0);
            r.count = 1;
            r
        })
        .unwrap();
        assert_eq!(out.stack.damage(), Some(110), "500 - 1561/4=390 → 110");
        assert_eq!(out.xp_levels, 1);
    }

    #[test]
    fn repairable_table_matches_repo_data_shape() {
        assert_eq!(
            REPAIRABLE.len(),
            75,
            "items.json repairable 组件恰 75 件（脚本派生）"
        );
        // 每件与每种材料都必须在注册表里（查表失败 = 数据漂移或拼写错）。
        for (item, mats) in REPAIRABLE {
            assert!(
                mc_registry::item_id(item).is_some(),
                "unknown repairable item {item}"
            );
            assert!(!mats.is_empty(), "{item} has no materials");
            for m in *mats {
                assert!(
                    mc_registry::item_id(m).is_some(),
                    "unknown material {m} for {item}"
                );
            }
        }
        // 金例钉子（与 data/777/full/items.json + tags_item 对读一致）。
        let cases: &[(&str, &[&str])] = &[
            ("diamond_pickaxe", &["minecraft:diamond"]),
            ("iron_chestplate", &["minecraft:iron_ingot"]),
            (
                "stone_sword",
                &[
                    "minecraft:cobblestone",
                    "minecraft:blackstone",
                    "minecraft:cobbled_deepslate",
                ],
            ),
            ("elytra", &["minecraft:phantom_membrane"]),
            ("mace", &["minecraft:breeze_rod"]),
            ("turtle_helmet", &["minecraft:turtle_scute"]),
            ("wolf_armor", &["minecraft:armadillo_scute"]),
            ("leather_boots", &["minecraft:leather"]),
        ];
        for (item, want) in cases {
            let id = named(item.strip_prefix("minecraft:").unwrap_or(item));
            let got: Vec<i32> = want
                .iter()
                .map(|m| named(m.strip_prefix("minecraft:").unwrap()))
                .collect();
            assert_eq!(&repair_materials(id), &got, "materials for {item}");
        }
        // 木器经 #minecraft:planks 标签展开（含 oak_planks 在内 13 种）。
        let wood = repair_materials(named("wooden_pickaxe"));
        assert_eq!(wood.len(), 13);
        assert!(wood.contains(&named("oak_planks")));
        // 表外物品：bow 无 repairable 组件。
        assert!(repair_materials(named("bow")).is_empty());
        assert!(repair_materials(named("dirt")).is_empty());
        // 组件保真：结果保留左件非 damage 组件（附魔/自定义 max_damage）。
        let mut left = stack(named("diamond_sword"), 500);
        left.components.push(ComponentEntry::max_damage(2000));
        let out = material_outcome(&left, &stack(named("diamond"), 0));
        // 自定义 max=2000 时 per=500、损 500 → 1 单位满修且保留该组件。
        let out = out.unwrap();
        assert_eq!(out.stack.damage(), Some(0));
        assert!(
            out.stack.components.iter().any(|c| c.type_id == 2),
            "max_damage component preserved"
        );
    }

    #[test]
    fn outcome_helper_gates() {
        let sword = named("diamond_sword");
        let out = anvil_outcome(&stack(sword, 500), &stack(sword, 500)).unwrap();
        assert!(affordable(&out, 2));
        assert!(!affordable(&out, 1));
        assert_eq!(remaining_durability(&stack(sword, 500)), Some(1061));
        // 结果栈 count 恒 1、组件取左件（附魔保真已在冲突测试钉）。
        assert_eq!(out.stack.count, 1);
    }
}
