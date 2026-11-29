//! smithing: P69 锻造配方表（scripts/gen_smithing.py 从 jar 直提数据生成；勿手改）。
//! smithing_transform 12（template + base + addition -> result）/ smithing_trim 18
//! （template + base + addition -> base 原样；饰纹无 NBT 口径，只校验三槽合法）。
//! tag 输入不展开，运行时按成员归属匹配（与 gen_recipes.py 同一套 tags_item 口径）。

use crate::registry_id;

// === GEN-CONSTS-START === (scripts/gen_smithing.py 生成；勿手改)
const ITEM_AMETHYST_SHARD: i32 = registry_id(mc_registry::ITEMS, "minecraft:amethyst_shard") as i32; // 1016
const ITEM_BOLT_ARMOR_TRIM_SMITHING_TEMPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:bolt_armor_trim_smithing_template") as i32; // 1597
const ITEM_CHAINMAIL_BOOTS: i32 = registry_id(mc_registry::ITEMS, "minecraft:chainmail_boots") as i32; // 1079
const ITEM_CHAINMAIL_CHESTPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:chainmail_chestplate") as i32; // 1077
const ITEM_CHAINMAIL_HELMET: i32 = registry_id(mc_registry::ITEMS, "minecraft:chainmail_helmet") as i32; // 1076
const ITEM_CHAINMAIL_LEGGINGS: i32 = registry_id(mc_registry::ITEMS, "minecraft:chainmail_leggings") as i32; // 1078
const ITEM_COAST_ARMOR_TRIM_SMITHING_TEMPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:coast_armor_trim_smithing_template") as i32; // 1582
const ITEM_COPPER_BOOTS: i32 = registry_id(mc_registry::ITEMS, "minecraft:copper_boots") as i32; // 1075
const ITEM_COPPER_CHESTPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:copper_chestplate") as i32; // 1073
const ITEM_COPPER_HELMET: i32 = registry_id(mc_registry::ITEMS, "minecraft:copper_helmet") as i32; // 1072
const ITEM_COPPER_INGOT: i32 = registry_id(mc_registry::ITEMS, "minecraft:copper_ingot") as i32; // 1020
const ITEM_COPPER_LEGGINGS: i32 = registry_id(mc_registry::ITEMS, "minecraft:copper_leggings") as i32; // 1074
const ITEM_DIAMOND: i32 = registry_id(mc_registry::ITEMS, "minecraft:diamond") as i32; // 1012
const ITEM_DIAMOND_AXE: i32 = registry_id(mc_registry::ITEMS, "minecraft:diamond_axe") as i32; // 1053
const ITEM_DIAMOND_BOOTS: i32 = registry_id(mc_registry::ITEMS, "minecraft:diamond_boots") as i32; // 1087
const ITEM_DIAMOND_CHESTPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:diamond_chestplate") as i32; // 1085
const ITEM_DIAMOND_HELMET: i32 = registry_id(mc_registry::ITEMS, "minecraft:diamond_helmet") as i32; // 1084
const ITEM_DIAMOND_HOE: i32 = registry_id(mc_registry::ITEMS, "minecraft:diamond_hoe") as i32; // 1054
const ITEM_DIAMOND_HORSE_ARMOR: i32 = registry_id(mc_registry::ITEMS, "minecraft:diamond_horse_armor") as i32; // 1409
const ITEM_DIAMOND_LEGGINGS: i32 = registry_id(mc_registry::ITEMS, "minecraft:diamond_leggings") as i32; // 1086
const ITEM_DIAMOND_NAUTILUS_ARMOR: i32 = registry_id(mc_registry::ITEMS, "minecraft:diamond_nautilus_armor") as i32; // 1487
const ITEM_DIAMOND_PICKAXE: i32 = registry_id(mc_registry::ITEMS, "minecraft:diamond_pickaxe") as i32; // 1052
const ITEM_DIAMOND_SHOVEL: i32 = registry_id(mc_registry::ITEMS, "minecraft:diamond_shovel") as i32; // 1051
const ITEM_DIAMOND_SPEAR: i32 = registry_id(mc_registry::ITEMS, "minecraft:diamond_spear") as i32; // 1452
const ITEM_DIAMOND_SWORD: i32 = registry_id(mc_registry::ITEMS, "minecraft:diamond_sword") as i32; // 1050
const ITEM_DUNE_ARMOR_TRIM_SMITHING_TEMPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:dune_armor_trim_smithing_template") as i32; // 1581
const ITEM_EMERALD: i32 = registry_id(mc_registry::ITEMS, "minecraft:emerald") as i32; // 1013
const ITEM_EYE_ARMOR_TRIM_SMITHING_TEMPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:eye_armor_trim_smithing_template") as i32; // 1585
const ITEM_FLOW_ARMOR_TRIM_SMITHING_TEMPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:flow_armor_trim_smithing_template") as i32; // 1596
const ITEM_GOLD_INGOT: i32 = registry_id(mc_registry::ITEMS, "minecraft:gold_ingot") as i32; // 1022
const ITEM_GOLDEN_BOOTS: i32 = registry_id(mc_registry::ITEMS, "minecraft:golden_boots") as i32; // 1091
const ITEM_GOLDEN_CHESTPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:golden_chestplate") as i32; // 1089
const ITEM_GOLDEN_HELMET: i32 = registry_id(mc_registry::ITEMS, "minecraft:golden_helmet") as i32; // 1088
const ITEM_GOLDEN_LEGGINGS: i32 = registry_id(mc_registry::ITEMS, "minecraft:golden_leggings") as i32; // 1090
const ITEM_HOST_ARMOR_TRIM_SMITHING_TEMPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:host_armor_trim_smithing_template") as i32; // 1595
const ITEM_IRON_BOOTS: i32 = registry_id(mc_registry::ITEMS, "minecraft:iron_boots") as i32; // 1083
const ITEM_IRON_CHESTPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:iron_chestplate") as i32; // 1081
const ITEM_IRON_HELMET: i32 = registry_id(mc_registry::ITEMS, "minecraft:iron_helmet") as i32; // 1080
const ITEM_IRON_INGOT: i32 = registry_id(mc_registry::ITEMS, "minecraft:iron_ingot") as i32; // 1018
const ITEM_IRON_LEGGINGS: i32 = registry_id(mc_registry::ITEMS, "minecraft:iron_leggings") as i32; // 1082
const ITEM_LAPIS_LAZULI: i32 = registry_id(mc_registry::ITEMS, "minecraft:lapis_lazuli") as i32; // 1014
const ITEM_LEATHER_BOOTS: i32 = registry_id(mc_registry::ITEMS, "minecraft:leather_boots") as i32; // 1071
const ITEM_LEATHER_CHESTPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:leather_chestplate") as i32; // 1069
const ITEM_LEATHER_HELMET: i32 = registry_id(mc_registry::ITEMS, "minecraft:leather_helmet") as i32; // 1068
const ITEM_LEATHER_LEGGINGS: i32 = registry_id(mc_registry::ITEMS, "minecraft:leather_leggings") as i32; // 1070
const ITEM_NETHERITE_AXE: i32 = registry_id(mc_registry::ITEMS, "minecraft:netherite_axe") as i32; // 1058
const ITEM_NETHERITE_BOOTS: i32 = registry_id(mc_registry::ITEMS, "minecraft:netherite_boots") as i32; // 1095
const ITEM_NETHERITE_CHESTPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:netherite_chestplate") as i32; // 1093
const ITEM_NETHERITE_HELMET: i32 = registry_id(mc_registry::ITEMS, "minecraft:netherite_helmet") as i32; // 1092
const ITEM_NETHERITE_HOE: i32 = registry_id(mc_registry::ITEMS, "minecraft:netherite_hoe") as i32; // 1059
const ITEM_NETHERITE_HORSE_ARMOR: i32 = registry_id(mc_registry::ITEMS, "minecraft:netherite_horse_armor") as i32; // 1410
const ITEM_NETHERITE_INGOT: i32 = registry_id(mc_registry::ITEMS, "minecraft:netherite_ingot") as i32; // 1023
const ITEM_NETHERITE_LEGGINGS: i32 = registry_id(mc_registry::ITEMS, "minecraft:netherite_leggings") as i32; // 1094
const ITEM_NETHERITE_NAUTILUS_ARMOR: i32 = registry_id(mc_registry::ITEMS, "minecraft:netherite_nautilus_armor") as i32; // 1488
const ITEM_NETHERITE_PICKAXE: i32 = registry_id(mc_registry::ITEMS, "minecraft:netherite_pickaxe") as i32; // 1057
const ITEM_NETHERITE_SHOVEL: i32 = registry_id(mc_registry::ITEMS, "minecraft:netherite_shovel") as i32; // 1056
const ITEM_NETHERITE_SPEAR: i32 = registry_id(mc_registry::ITEMS, "minecraft:netherite_spear") as i32; // 1453
const ITEM_NETHERITE_SWORD: i32 = registry_id(mc_registry::ITEMS, "minecraft:netherite_sword") as i32; // 1055
const ITEM_NETHERITE_UPGRADE_SMITHING_TEMPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:netherite_upgrade_smithing_template") as i32; // 1579
const ITEM_QUARTZ: i32 = registry_id(mc_registry::ITEMS, "minecraft:quartz") as i32; // 1015
const ITEM_RAISER_ARMOR_TRIM_SMITHING_TEMPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:raiser_armor_trim_smithing_template") as i32; // 1594
const ITEM_REDSTONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:redstone") as i32; // 824
const ITEM_RESIN_BRICK: i32 = registry_id(mc_registry::ITEMS, "minecraft:resin_brick") as i32; // 1397
const ITEM_RIB_ARMOR_TRIM_SMITHING_TEMPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:rib_armor_trim_smithing_template") as i32; // 1589
const ITEM_SENTRY_ARMOR_TRIM_SMITHING_TEMPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:sentry_armor_trim_smithing_template") as i32; // 1580
const ITEM_SHAPER_ARMOR_TRIM_SMITHING_TEMPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:shaper_armor_trim_smithing_template") as i32; // 1592
const ITEM_SILENCE_ARMOR_TRIM_SMITHING_TEMPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:silence_armor_trim_smithing_template") as i32; // 1593
const ITEM_SNOUT_ARMOR_TRIM_SMITHING_TEMPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:snout_armor_trim_smithing_template") as i32; // 1588
const ITEM_SPIRE_ARMOR_TRIM_SMITHING_TEMPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:spire_armor_trim_smithing_template") as i32; // 1590
const ITEM_TIDE_ARMOR_TRIM_SMITHING_TEMPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:tide_armor_trim_smithing_template") as i32; // 1587
const ITEM_TURTLE_HELMET: i32 = registry_id(mc_registry::ITEMS, "minecraft:turtle_helmet") as i32; // 1001
const ITEM_VEX_ARMOR_TRIM_SMITHING_TEMPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:vex_armor_trim_smithing_template") as i32; // 1586
const ITEM_WARD_ARMOR_TRIM_SMITHING_TEMPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:ward_armor_trim_smithing_template") as i32; // 1584
const ITEM_WAYFINDER_ARMOR_TRIM_SMITHING_TEMPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:wayfinder_armor_trim_smithing_template") as i32; // 1591
const ITEM_WILD_ARMOR_TRIM_SMITHING_TEMPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:wild_armor_trim_smithing_template") as i32; // 1583
// === GEN-CONSTS-END ===

// === GEN-TAGS-START === (scripts/gen_smithing.py 生成；勿手改)
/// 标签成员表（need id < 0 引用，`-(index+1)`）。
pub static SMITH_TAGS: &[&[i32]] = &[
    &[ITEM_NETHERITE_INGOT], // minecraft:netherite_tool_materials
    &[ITEM_AMETHYST_SHARD, ITEM_COPPER_INGOT, ITEM_DIAMOND, ITEM_EMERALD, ITEM_GOLD_INGOT, ITEM_IRON_INGOT, ITEM_LAPIS_LAZULI, ITEM_NETHERITE_INGOT, ITEM_QUARTZ, ITEM_REDSTONE, ITEM_RESIN_BRICK], // minecraft:trim_materials
    &[ITEM_CHAINMAIL_BOOTS, ITEM_CHAINMAIL_CHESTPLATE, ITEM_CHAINMAIL_HELMET, ITEM_CHAINMAIL_LEGGINGS, ITEM_COPPER_BOOTS, ITEM_COPPER_CHESTPLATE, ITEM_COPPER_HELMET, ITEM_COPPER_LEGGINGS, ITEM_DIAMOND_BOOTS, ITEM_DIAMOND_CHESTPLATE, ITEM_DIAMOND_HELMET, ITEM_DIAMOND_LEGGINGS, ITEM_GOLDEN_BOOTS, ITEM_GOLDEN_CHESTPLATE, ITEM_GOLDEN_HELMET, ITEM_GOLDEN_LEGGINGS, ITEM_IRON_BOOTS, ITEM_IRON_CHESTPLATE, ITEM_IRON_HELMET, ITEM_IRON_LEGGINGS, ITEM_LEATHER_BOOTS, ITEM_LEATHER_CHESTPLATE, ITEM_LEATHER_HELMET, ITEM_LEATHER_LEGGINGS, ITEM_NETHERITE_BOOTS, ITEM_NETHERITE_CHESTPLATE, ITEM_NETHERITE_HELMET, ITEM_NETHERITE_LEGGINGS, ITEM_TURTLE_HELMET], // minecraft:trimmable_armor
];
const TAG_NETHERITE_TOOL_MATERIALS: i32 = -1;
const TAG_TRIM_MATERIALS: i32 = -2;
const TAG_TRIMMABLE_ARMOR: i32 = -3;
// === GEN-TAGS-END ===

// === GEN-TRANSFORM-START === (scripts/gen_smithing.py 生成；勿手改)
/// 升级配方：template 物品 + base 料 + addition 料 -> (产物, 数量, 配方名)。
pub const TRANSFORM: &[(i32, i32, i32, i32, i32, &str)] = &[
    (ITEM_NETHERITE_UPGRADE_SMITHING_TEMPLATE, ITEM_DIAMOND_AXE, TAG_NETHERITE_TOOL_MATERIALS, ITEM_NETHERITE_AXE, 1, "netherite_axe_smithing"),
    (ITEM_NETHERITE_UPGRADE_SMITHING_TEMPLATE, ITEM_DIAMOND_BOOTS, TAG_NETHERITE_TOOL_MATERIALS, ITEM_NETHERITE_BOOTS, 1, "netherite_boots_smithing"),
    (ITEM_NETHERITE_UPGRADE_SMITHING_TEMPLATE, ITEM_DIAMOND_CHESTPLATE, TAG_NETHERITE_TOOL_MATERIALS, ITEM_NETHERITE_CHESTPLATE, 1, "netherite_chestplate_smithing"),
    (ITEM_NETHERITE_UPGRADE_SMITHING_TEMPLATE, ITEM_DIAMOND_HELMET, TAG_NETHERITE_TOOL_MATERIALS, ITEM_NETHERITE_HELMET, 1, "netherite_helmet_smithing"),
    (ITEM_NETHERITE_UPGRADE_SMITHING_TEMPLATE, ITEM_DIAMOND_HOE, TAG_NETHERITE_TOOL_MATERIALS, ITEM_NETHERITE_HOE, 1, "netherite_hoe_smithing"),
    (ITEM_NETHERITE_UPGRADE_SMITHING_TEMPLATE, ITEM_DIAMOND_HORSE_ARMOR, TAG_NETHERITE_TOOL_MATERIALS, ITEM_NETHERITE_HORSE_ARMOR, 1, "netherite_horse_armor_smithing"),
    (ITEM_NETHERITE_UPGRADE_SMITHING_TEMPLATE, ITEM_DIAMOND_LEGGINGS, TAG_NETHERITE_TOOL_MATERIALS, ITEM_NETHERITE_LEGGINGS, 1, "netherite_leggings_smithing"),
    (ITEM_NETHERITE_UPGRADE_SMITHING_TEMPLATE, ITEM_DIAMOND_NAUTILUS_ARMOR, TAG_NETHERITE_TOOL_MATERIALS, ITEM_NETHERITE_NAUTILUS_ARMOR, 1, "netherite_nautilus_armor_smithing"),
    (ITEM_NETHERITE_UPGRADE_SMITHING_TEMPLATE, ITEM_DIAMOND_PICKAXE, TAG_NETHERITE_TOOL_MATERIALS, ITEM_NETHERITE_PICKAXE, 1, "netherite_pickaxe_smithing"),
    (ITEM_NETHERITE_UPGRADE_SMITHING_TEMPLATE, ITEM_DIAMOND_SHOVEL, TAG_NETHERITE_TOOL_MATERIALS, ITEM_NETHERITE_SHOVEL, 1, "netherite_shovel_smithing"),
    (ITEM_NETHERITE_UPGRADE_SMITHING_TEMPLATE, ITEM_DIAMOND_SPEAR, TAG_NETHERITE_TOOL_MATERIALS, ITEM_NETHERITE_SPEAR, 1, "netherite_spear_smithing"),
    (ITEM_NETHERITE_UPGRADE_SMITHING_TEMPLATE, ITEM_DIAMOND_SWORD, TAG_NETHERITE_TOOL_MATERIALS, ITEM_NETHERITE_SWORD, 1, "netherite_sword_smithing"),
];
// === GEN-TRANSFORM-END ===

// === GEN-TRIM-START === (scripts/gen_smithing.py 生成；勿手改)
/// 饰纹配方：template 物品 + base 料 + addition 料 -> base 原样（pattern 仅记录样式 id）。
pub const TRIM: &[(i32, i32, i32, &str, &str)] = &[
    (ITEM_BOLT_ARMOR_TRIM_SMITHING_TEMPLATE, TAG_TRIMMABLE_ARMOR, TAG_TRIM_MATERIALS, "minecraft:bolt", "bolt_armor_trim_smithing_template_smithing_trim"),
    (ITEM_COAST_ARMOR_TRIM_SMITHING_TEMPLATE, TAG_TRIMMABLE_ARMOR, TAG_TRIM_MATERIALS, "minecraft:coast", "coast_armor_trim_smithing_template_smithing_trim"),
    (ITEM_DUNE_ARMOR_TRIM_SMITHING_TEMPLATE, TAG_TRIMMABLE_ARMOR, TAG_TRIM_MATERIALS, "minecraft:dune", "dune_armor_trim_smithing_template_smithing_trim"),
    (ITEM_EYE_ARMOR_TRIM_SMITHING_TEMPLATE, TAG_TRIMMABLE_ARMOR, TAG_TRIM_MATERIALS, "minecraft:eye", "eye_armor_trim_smithing_template_smithing_trim"),
    (ITEM_FLOW_ARMOR_TRIM_SMITHING_TEMPLATE, TAG_TRIMMABLE_ARMOR, TAG_TRIM_MATERIALS, "minecraft:flow", "flow_armor_trim_smithing_template_smithing_trim"),
    (ITEM_HOST_ARMOR_TRIM_SMITHING_TEMPLATE, TAG_TRIMMABLE_ARMOR, TAG_TRIM_MATERIALS, "minecraft:host", "host_armor_trim_smithing_template_smithing_trim"),
    (ITEM_RAISER_ARMOR_TRIM_SMITHING_TEMPLATE, TAG_TRIMMABLE_ARMOR, TAG_TRIM_MATERIALS, "minecraft:raiser", "raiser_armor_trim_smithing_template_smithing_trim"),
    (ITEM_RIB_ARMOR_TRIM_SMITHING_TEMPLATE, TAG_TRIMMABLE_ARMOR, TAG_TRIM_MATERIALS, "minecraft:rib", "rib_armor_trim_smithing_template_smithing_trim"),
    (ITEM_SENTRY_ARMOR_TRIM_SMITHING_TEMPLATE, TAG_TRIMMABLE_ARMOR, TAG_TRIM_MATERIALS, "minecraft:sentry", "sentry_armor_trim_smithing_template_smithing_trim"),
    (ITEM_SHAPER_ARMOR_TRIM_SMITHING_TEMPLATE, TAG_TRIMMABLE_ARMOR, TAG_TRIM_MATERIALS, "minecraft:shaper", "shaper_armor_trim_smithing_template_smithing_trim"),
    (ITEM_SILENCE_ARMOR_TRIM_SMITHING_TEMPLATE, TAG_TRIMMABLE_ARMOR, TAG_TRIM_MATERIALS, "minecraft:silence", "silence_armor_trim_smithing_template_smithing_trim"),
    (ITEM_SNOUT_ARMOR_TRIM_SMITHING_TEMPLATE, TAG_TRIMMABLE_ARMOR, TAG_TRIM_MATERIALS, "minecraft:snout", "snout_armor_trim_smithing_template_smithing_trim"),
    (ITEM_SPIRE_ARMOR_TRIM_SMITHING_TEMPLATE, TAG_TRIMMABLE_ARMOR, TAG_TRIM_MATERIALS, "minecraft:spire", "spire_armor_trim_smithing_template_smithing_trim"),
    (ITEM_TIDE_ARMOR_TRIM_SMITHING_TEMPLATE, TAG_TRIMMABLE_ARMOR, TAG_TRIM_MATERIALS, "minecraft:tide", "tide_armor_trim_smithing_template_smithing_trim"),
    (ITEM_VEX_ARMOR_TRIM_SMITHING_TEMPLATE, TAG_TRIMMABLE_ARMOR, TAG_TRIM_MATERIALS, "minecraft:vex", "vex_armor_trim_smithing_template_smithing_trim"),
    (ITEM_WARD_ARMOR_TRIM_SMITHING_TEMPLATE, TAG_TRIMMABLE_ARMOR, TAG_TRIM_MATERIALS, "minecraft:ward", "ward_armor_trim_smithing_template_smithing_trim"),
    (ITEM_WAYFINDER_ARMOR_TRIM_SMITHING_TEMPLATE, TAG_TRIMMABLE_ARMOR, TAG_TRIM_MATERIALS, "minecraft:wayfinder", "wayfinder_armor_trim_smithing_template_smithing_trim"),
    (ITEM_WILD_ARMOR_TRIM_SMITHING_TEMPLATE, TAG_TRIMMABLE_ARMOR, TAG_TRIM_MATERIALS, "minecraft:wild", "wild_armor_trim_smithing_template_smithing_trim"),
];
// === GEN-TRIM-END ===

/// P69 窗口/槽位（jar SmithingMenu 真值：TEMPLATE=0/BASE=1/ADDITION=2/RESULT=3）。
pub const WINDOW_ID: i32 = 8;
pub const TEMPLATE_SLOT: i16 = 0;
pub const BASE_SLOT: i16 = 1;
pub const ADDITION_SLOT: i16 = 2;
pub const RESULT_SLOT: i16 = 3;
/// 窗口内背包区 4..=39 -> 玩家槽 player=win+5（4->9 主包起 … 39->44 快捷栏末）。
pub const INV_BEGIN: i16 = 4;
pub const INV_END: i16 = 39;

fn tag_members(tag_id: i32) -> &'static [i32] {
    if tag_id >= 0 { return &[]; }
    SMITH_TAGS.get((-tag_id - 1) as usize).copied().unwrap_or(&[])
}

fn accepts(need: i32, have: i32) -> bool {
    if need >= 0 { need == have } else { tag_members(need).contains(&have) }
}

/// 升级匹配：三槽 (template, base, addition) 全命中才有产物。
pub fn transform_result(template: i32, base: i32, addition: i32) -> Option<(i32, i32)> {
    TRANSFORM.iter().find(|(t, b, a, _, _, _)| {
        *t == template && accepts(*b, base) && accepts(*a, addition)
    }).map(|(_, _, _, o, c, _)| (*o, *c))
}

/// 饰纹匹配：产物 = base 原样（仅校验三槽合法 + 模板对得上）。
pub fn trim_result(template: i32, base: i32, addition: i32) -> Option<(i32, i32)> {
    TRIM.iter().find(|(t, b, a, _, _)| {
        *t == template && accepts(*b, base) && accepts(*a, addition)
    }).map(|_| (base, 1))
}

/// 任一锻造产物（升级优先，饰纹次之；两表 template 无交集，顺序无歧义）。
pub fn smithing_result(template: i32, base: i32, addition: i32) -> Option<(i32, i32)> {
    transform_result(template, base, addition).or_else(|| trim_result(template, base, addition))
}

/// SHIFT 进料路由（粗口径：任一表接受即对应槽；调用方再按空槽落子）。
pub fn is_template(id: i32) -> bool {
    TRANSFORM.iter().any(|(t, _, _, _, _, _)| *t == id)
        || TRIM.iter().any(|(t, _, _, _, _)| *t == id)
}
pub fn accepts_base(id: i32) -> bool {
    TRANSFORM.iter().any(|(_, b, _, _, _, _)| accepts(*b, id))
        || TRIM.iter().any(|(_, b, _, _, _)| accepts(*b, id))
}
pub fn accepts_addition(id: i32) -> bool {
    TRANSFORM.iter().any(|(_, _, a, _, _, _)| accepts(*a, id))
        || TRIM.iter().any(|(_, _, a, _, _)| accepts(*a, id))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn names(rows: &[(&str,)]) -> usize { rows.len() }
    #[test]
    fn smithing_covers_jar_truth() {
        assert_eq!(TRANSFORM.len(), 12, "P69 jar 直提 transform 总数");
        assert_eq!(TRIM.len(), 18, "P69 jar 直提 trim 总数");
        let _ = names(&[]);
        let tpl = mc_registry::item_id("minecraft:netherite_upgrade_smithing_template").unwrap() as i32;
        let axe = mc_registry::item_id("minecraft:diamond_axe").unwrap() as i32;
        let ingot = mc_registry::item_id("minecraft:netherite_ingot").unwrap() as i32;
        let naxe = mc_registry::item_id("minecraft:netherite_axe").unwrap() as i32;
        assert_eq!(transform_result(tpl, axe, ingot), Some((naxe, 1)), "钻石斧+模板+锭=下界合金斧");
        let stone = mc_registry::item_id("minecraft:stone").unwrap() as i32;
        assert_eq!(transform_result(tpl, stone, ingot), None, "石头不能升级");
        let bolt = mc_registry::item_id("minecraft:bolt_armor_trim_smithing_template").unwrap() as i32;
        let chest = mc_registry::item_id("minecraft:diamond_chestplate").unwrap() as i32;
        let quartz = mc_registry::item_id("minecraft:quartz").unwrap() as i32;
        assert_eq!(trim_result(bolt, chest, quartz), Some((chest, 1)), "饰纹产物=盔甲原样");
        assert_eq!(trim_result(bolt, stone, quartz), None, "石头不能饰纹");
        assert_eq!(smithing_result(tpl, axe, ingot), Some((naxe, 1)));
    }
}

