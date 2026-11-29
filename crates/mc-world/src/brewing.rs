//! brewing: P69 酿造配方表（scripts/gen_brewing.py 从 jar 直提数据生成；勿手改）。
//! input（瓶子物品 + potion_contents 类型）+ reagent（试剂物品）
//! -> output（瓶子物品 + potion_contents 类型）。类型是组分，B返工起随包发送
//! （Slot potion 字段 = vanilla holder id，见 HANDOFF §5.62），服务端仍按槽跟踪。

use crate::registry_id;

// === GEN-CONSTS-START === (scripts/gen_brewing.py 生成；勿手改)
const ITEM_BLAZE_POWDER: i32 = registry_id(mc_registry::ITEMS, "minecraft:blaze_powder") as i32; // 1274
const ITEM_BREEZE_ROD: i32 = registry_id(mc_registry::ITEMS, "minecraft:breeze_rod") as i32; // 1373
const ITEM_COBWEB: i32 = registry_id(mc_registry::ITEMS, "minecraft:cobweb") as i32; // 237
const ITEM_DRAGON_BREATH: i32 = registry_id(mc_registry::ITEMS, "minecraft:dragon_breath") as i32; // 1441
const ITEM_FERMENTED_SPIDER_EYE: i32 = registry_id(mc_registry::ITEMS, "minecraft:fermented_spider_eye") as i32; // 1273
const ITEM_GHAST_TEAR: i32 = registry_id(mc_registry::ITEMS, "minecraft:ghast_tear") as i32; // 1267
const ITEM_GLASS_BOTTLE: i32 = registry_id(mc_registry::ITEMS, "minecraft:glass_bottle") as i32; // 1270
const ITEM_GLISTERING_MELON_SLICE: i32 = registry_id(mc_registry::ITEMS, "minecraft:glistering_melon_slice") as i32; // 1279
const ITEM_GLOWSTONE_DUST: i32 = registry_id(mc_registry::ITEMS, "minecraft:glowstone_dust") as i32; // 1189
const ITEM_GOLDEN_CARROT: i32 = registry_id(mc_registry::ITEMS, "minecraft:golden_carrot") as i32; // 1383
const ITEM_GUNPOWDER: i32 = registry_id(mc_registry::ITEMS, "minecraft:gunpowder") as i32; // 1064
const ITEM_LINGERING_POTION: i32 = registry_id(mc_registry::ITEMS, "minecraft:lingering_potion") as i32; // 1445
const ITEM_MAGMA_CREAM: i32 = registry_id(mc_registry::ITEMS, "minecraft:magma_cream") as i32; // 1275
const ITEM_NETHER_WART: i32 = registry_id(mc_registry::ITEMS, "minecraft:nether_wart") as i32; // 1269
const ITEM_PHANTOM_MEMBRANE: i32 = registry_id(mc_registry::ITEMS, "minecraft:phantom_membrane") as i32; // 973
const ITEM_POTION: i32 = registry_id(mc_registry::ITEMS, "minecraft:potion") as i32; // 1271
const ITEM_PUFFERFISH: i32 = registry_id(mc_registry::ITEMS, "minecraft:pufferfish") as i32; // 1193
const ITEM_RABBIT_FOOT: i32 = registry_id(mc_registry::ITEMS, "minecraft:rabbit_foot") as i32; // 1403
const ITEM_REDSTONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:redstone") as i32; // 824
const ITEM_SLIME_BLOCK: i32 = registry_id(mc_registry::ITEMS, "minecraft:slime_block") as i32; // 831
const ITEM_SPIDER_EYE: i32 = registry_id(mc_registry::ITEMS, "minecraft:spider_eye") as i32; // 1272
const ITEM_SPLASH_POTION: i32 = registry_id(mc_registry::ITEMS, "minecraft:splash_potion") as i32; // 1442
const ITEM_STONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:stone") as i32; // 1
const ITEM_SUGAR: i32 = registry_id(mc_registry::ITEMS, "minecraft:sugar") as i32; // 1217
const ITEM_TURTLE_HELMET: i32 = registry_id(mc_registry::ITEMS, "minecraft:turtle_helmet") as i32; // 1001
// === GEN-CONSTS-END ===

// === GEN-POTIONS-START === (scripts/gen_brewing.py 生成；勿手改)
/// 药水类型表（potion_contents 真值，排序确定性；会话里只存下标）。
pub const POTIONS: &[&str] = &[
    "minecraft:awkward",
    "minecraft:fire_resistance",
    "minecraft:harming",
    "minecraft:healing",
    "minecraft:infested",
    "minecraft:invisibility",
    "minecraft:leaping",
    "minecraft:long_fire_resistance",
    "minecraft:long_invisibility",
    "minecraft:long_leaping",
    "minecraft:long_night_vision",
    "minecraft:long_poison",
    "minecraft:long_regeneration",
    "minecraft:long_slow_falling",
    "minecraft:long_slowness",
    "minecraft:long_strength",
    "minecraft:long_swiftness",
    "minecraft:long_turtle_master",
    "minecraft:long_water_breathing",
    "minecraft:long_weakness",
    "minecraft:mundane",
    "minecraft:night_vision",
    "minecraft:oozing",
    "minecraft:poison",
    "minecraft:regeneration",
    "minecraft:slow_falling",
    "minecraft:slowness",
    "minecraft:strength",
    "minecraft:strong_harming",
    "minecraft:strong_healing",
    "minecraft:strong_leaping",
    "minecraft:strong_poison",
    "minecraft:strong_regeneration",
    "minecraft:strong_slowness",
    "minecraft:strong_strength",
    "minecraft:strong_swiftness",
    "minecraft:strong_turtle_master",
    "minecraft:swiftness",
    "minecraft:thick",
    "minecraft:turtle_master",
    "minecraft:water",
    "minecraft:water_breathing",
    "minecraft:weakness",
    "minecraft:weaving",
    "minecraft:wind_charged",
];
// === GEN-POTIONS-END ===

// === GEN-HOLDERS-START === (scripts/gen_brewing.py 生成；勿手改)
/// POTIONS 下标 -> vanilla `minecraft:potion` holder id（`PotionIds` 顺序真值）。
/// POTIONS 为字母序（含配方 45 种，无 luck）；holder 为注册表序（含 luck=39）。
pub const POTION_HOLDER_IDS: &[u32] = &[
    3, // minecraft:awkward
    11, // minecraft:fire_resistance
    26, // minecraft:harming
    24, // minecraft:healing
    45, // minecraft:infested
    6, // minecraft:invisibility
    8, // minecraft:leaping
    12, // minecraft:long_fire_resistance
    7, // minecraft:long_invisibility
    9, // minecraft:long_leaping
    5, // minecraft:long_night_vision
    29, // minecraft:long_poison
    32, // minecraft:long_regeneration
    41, // minecraft:long_slow_falling
    17, // minecraft:long_slowness
    35, // minecraft:long_strength
    14, // minecraft:long_swiftness
    20, // minecraft:long_turtle_master
    23, // minecraft:long_water_breathing
    38, // minecraft:long_weakness
    1, // minecraft:mundane
    4, // minecraft:night_vision
    44, // minecraft:oozing
    28, // minecraft:poison
    31, // minecraft:regeneration
    40, // minecraft:slow_falling
    16, // minecraft:slowness
    34, // minecraft:strength
    27, // minecraft:strong_harming
    25, // minecraft:strong_healing
    10, // minecraft:strong_leaping
    30, // minecraft:strong_poison
    33, // minecraft:strong_regeneration
    18, // minecraft:strong_slowness
    36, // minecraft:strong_strength
    15, // minecraft:strong_swiftness
    21, // minecraft:strong_turtle_master
    13, // minecraft:swiftness
    2, // minecraft:thick
    19, // minecraft:turtle_master
    0, // minecraft:water
    22, // minecraft:water_breathing
    37, // minecraft:weakness
    43, // minecraft:weaving
    42, // minecraft:wind_charged
];
// === GEN-HOLDERS-END ===

/// POTIONS 下标 -> holder id（越界返回 `u32::MAX` 哨兵，不 panic）。
pub fn potion_holder_id(idx: usize) -> u32 {
    POTION_HOLDER_IDS.get(idx).copied().unwrap_or(u32::MAX)
}

/// holder id -> POTIONS 下标（luck 等配方未覆盖类型返回 None）。
pub fn potion_index_from_holder(holder: u32) -> Option<usize> {
    POTION_HOLDER_IDS.iter().position(|h| *h == holder)
}

/// 药水类型名 -> 下标（未知返回 None）。
pub fn potion_index(name: &str) -> Option<usize> {
    POTIONS.iter().position(|p| *p == name)
}

// === GEN-TABLE-START === (scripts/gen_brewing.py 生成；勿手改)
/// 酿造配方：(瓶子, 输入类型下标, 试剂, 产物瓶子, 输出类型下标, 配方名)。
pub const BREWING: &[(i32, usize, i32, i32, usize, &str)] = &[
    (ITEM_LINGERING_POTION, 0, ITEM_BLAZE_POWDER, ITEM_LINGERING_POTION, 27, "brewing_lingering_potion_awkward_blaze_powder"),
    (ITEM_LINGERING_POTION, 0, ITEM_BREEZE_ROD, ITEM_LINGERING_POTION, 44, "brewing_lingering_potion_awkward_breeze_rod"),
    (ITEM_LINGERING_POTION, 0, ITEM_COBWEB, ITEM_LINGERING_POTION, 43, "brewing_lingering_potion_awkward_cobweb"),
    (ITEM_LINGERING_POTION, 0, ITEM_GHAST_TEAR, ITEM_LINGERING_POTION, 24, "brewing_lingering_potion_awkward_ghast_tear"),
    (ITEM_LINGERING_POTION, 0, ITEM_GLISTERING_MELON_SLICE, ITEM_LINGERING_POTION, 3, "brewing_lingering_potion_awkward_glistering_melon_slice"),
    (ITEM_LINGERING_POTION, 0, ITEM_GOLDEN_CARROT, ITEM_LINGERING_POTION, 21, "brewing_lingering_potion_awkward_golden_carrot"),
    (ITEM_LINGERING_POTION, 0, ITEM_MAGMA_CREAM, ITEM_LINGERING_POTION, 1, "brewing_lingering_potion_awkward_magma_cream"),
    (ITEM_LINGERING_POTION, 0, ITEM_PHANTOM_MEMBRANE, ITEM_LINGERING_POTION, 25, "brewing_lingering_potion_awkward_phantom_membrane"),
    (ITEM_LINGERING_POTION, 0, ITEM_PUFFERFISH, ITEM_LINGERING_POTION, 41, "brewing_lingering_potion_awkward_pufferfish"),
    (ITEM_LINGERING_POTION, 0, ITEM_RABBIT_FOOT, ITEM_LINGERING_POTION, 6, "brewing_lingering_potion_awkward_rabbit_foot"),
    (ITEM_LINGERING_POTION, 0, ITEM_SLIME_BLOCK, ITEM_LINGERING_POTION, 22, "brewing_lingering_potion_awkward_slime_block"),
    (ITEM_LINGERING_POTION, 0, ITEM_SPIDER_EYE, ITEM_LINGERING_POTION, 23, "brewing_lingering_potion_awkward_spider_eye"),
    (ITEM_LINGERING_POTION, 0, ITEM_STONE, ITEM_LINGERING_POTION, 4, "brewing_lingering_potion_awkward_stone"),
    (ITEM_LINGERING_POTION, 0, ITEM_SUGAR, ITEM_LINGERING_POTION, 37, "brewing_lingering_potion_awkward_sugar"),
    (ITEM_LINGERING_POTION, 0, ITEM_TURTLE_HELMET, ITEM_LINGERING_POTION, 39, "brewing_lingering_potion_awkward_turtle_helmet"),
    (ITEM_LINGERING_POTION, 1, ITEM_REDSTONE, ITEM_LINGERING_POTION, 7, "brewing_lingering_potion_fire_resistance_redstone"),
    (ITEM_LINGERING_POTION, 2, ITEM_GLOWSTONE_DUST, ITEM_LINGERING_POTION, 28, "brewing_lingering_potion_harming_glowstone_dust"),
    (ITEM_LINGERING_POTION, 3, ITEM_FERMENTED_SPIDER_EYE, ITEM_LINGERING_POTION, 2, "brewing_lingering_potion_healing_fermented_spider_eye"),
    (ITEM_LINGERING_POTION, 3, ITEM_GLOWSTONE_DUST, ITEM_LINGERING_POTION, 29, "brewing_lingering_potion_healing_glowstone_dust"),
    (ITEM_LINGERING_POTION, 5, ITEM_REDSTONE, ITEM_LINGERING_POTION, 8, "brewing_lingering_potion_invisibility_redstone"),
    (ITEM_LINGERING_POTION, 6, ITEM_FERMENTED_SPIDER_EYE, ITEM_LINGERING_POTION, 26, "brewing_lingering_potion_leaping_fermented_spider_eye"),
    (ITEM_LINGERING_POTION, 6, ITEM_GLOWSTONE_DUST, ITEM_LINGERING_POTION, 30, "brewing_lingering_potion_leaping_glowstone_dust"),
    (ITEM_LINGERING_POTION, 6, ITEM_REDSTONE, ITEM_LINGERING_POTION, 9, "brewing_lingering_potion_leaping_redstone"),
    (ITEM_LINGERING_POTION, 9, ITEM_FERMENTED_SPIDER_EYE, ITEM_LINGERING_POTION, 14, "brewing_lingering_potion_long_leaping_fermented_spider_eye"),
    (ITEM_LINGERING_POTION, 10, ITEM_FERMENTED_SPIDER_EYE, ITEM_LINGERING_POTION, 8, "brewing_lingering_potion_long_night_vision_fermented_spider_eye"),
    (ITEM_LINGERING_POTION, 11, ITEM_FERMENTED_SPIDER_EYE, ITEM_LINGERING_POTION, 2, "brewing_lingering_potion_long_poison_fermented_spider_eye"),
    (ITEM_LINGERING_POTION, 16, ITEM_FERMENTED_SPIDER_EYE, ITEM_LINGERING_POTION, 14, "brewing_lingering_potion_long_swiftness_fermented_spider_eye"),
    (ITEM_LINGERING_POTION, 21, ITEM_FERMENTED_SPIDER_EYE, ITEM_LINGERING_POTION, 5, "brewing_lingering_potion_night_vision_fermented_spider_eye"),
    (ITEM_LINGERING_POTION, 21, ITEM_REDSTONE, ITEM_LINGERING_POTION, 10, "brewing_lingering_potion_night_vision_redstone"),
    (ITEM_LINGERING_POTION, 23, ITEM_FERMENTED_SPIDER_EYE, ITEM_LINGERING_POTION, 2, "brewing_lingering_potion_poison_fermented_spider_eye"),
    (ITEM_LINGERING_POTION, 23, ITEM_GLOWSTONE_DUST, ITEM_LINGERING_POTION, 31, "brewing_lingering_potion_poison_glowstone_dust"),
    (ITEM_LINGERING_POTION, 23, ITEM_REDSTONE, ITEM_LINGERING_POTION, 11, "brewing_lingering_potion_poison_redstone"),
    (ITEM_LINGERING_POTION, 24, ITEM_GLOWSTONE_DUST, ITEM_LINGERING_POTION, 32, "brewing_lingering_potion_regeneration_glowstone_dust"),
    (ITEM_LINGERING_POTION, 24, ITEM_REDSTONE, ITEM_LINGERING_POTION, 12, "brewing_lingering_potion_regeneration_redstone"),
    (ITEM_LINGERING_POTION, 25, ITEM_REDSTONE, ITEM_LINGERING_POTION, 13, "brewing_lingering_potion_slow_falling_redstone"),
    (ITEM_LINGERING_POTION, 26, ITEM_GLOWSTONE_DUST, ITEM_LINGERING_POTION, 33, "brewing_lingering_potion_slowness_glowstone_dust"),
    (ITEM_LINGERING_POTION, 26, ITEM_REDSTONE, ITEM_LINGERING_POTION, 14, "brewing_lingering_potion_slowness_redstone"),
    (ITEM_LINGERING_POTION, 27, ITEM_GLOWSTONE_DUST, ITEM_LINGERING_POTION, 34, "brewing_lingering_potion_strength_glowstone_dust"),
    (ITEM_LINGERING_POTION, 27, ITEM_REDSTONE, ITEM_LINGERING_POTION, 15, "brewing_lingering_potion_strength_redstone"),
    (ITEM_LINGERING_POTION, 29, ITEM_FERMENTED_SPIDER_EYE, ITEM_LINGERING_POTION, 28, "brewing_lingering_potion_strong_healing_fermented_spider_eye"),
    (ITEM_LINGERING_POTION, 31, ITEM_FERMENTED_SPIDER_EYE, ITEM_LINGERING_POTION, 28, "brewing_lingering_potion_strong_poison_fermented_spider_eye"),
    (ITEM_LINGERING_POTION, 37, ITEM_FERMENTED_SPIDER_EYE, ITEM_LINGERING_POTION, 26, "brewing_lingering_potion_swiftness_fermented_spider_eye"),
    (ITEM_LINGERING_POTION, 37, ITEM_GLOWSTONE_DUST, ITEM_LINGERING_POTION, 35, "brewing_lingering_potion_swiftness_glowstone_dust"),
    (ITEM_LINGERING_POTION, 37, ITEM_REDSTONE, ITEM_LINGERING_POTION, 16, "brewing_lingering_potion_swiftness_redstone"),
    (ITEM_LINGERING_POTION, 39, ITEM_GLOWSTONE_DUST, ITEM_LINGERING_POTION, 36, "brewing_lingering_potion_turtle_master_glowstone_dust"),
    (ITEM_LINGERING_POTION, 39, ITEM_REDSTONE, ITEM_LINGERING_POTION, 17, "brewing_lingering_potion_turtle_master_redstone"),
    (ITEM_LINGERING_POTION, 40, ITEM_BLAZE_POWDER, ITEM_LINGERING_POTION, 20, "brewing_lingering_potion_water_blaze_powder"),
    (ITEM_LINGERING_POTION, 41, ITEM_REDSTONE, ITEM_LINGERING_POTION, 18, "brewing_lingering_potion_water_breathing_redstone"),
    (ITEM_LINGERING_POTION, 40, ITEM_BREEZE_ROD, ITEM_LINGERING_POTION, 20, "brewing_lingering_potion_water_breeze_rod"),
    (ITEM_LINGERING_POTION, 40, ITEM_COBWEB, ITEM_LINGERING_POTION, 20, "brewing_lingering_potion_water_cobweb"),
    (ITEM_LINGERING_POTION, 40, ITEM_FERMENTED_SPIDER_EYE, ITEM_LINGERING_POTION, 42, "brewing_lingering_potion_water_fermented_spider_eye"),
    (ITEM_LINGERING_POTION, 40, ITEM_GHAST_TEAR, ITEM_LINGERING_POTION, 20, "brewing_lingering_potion_water_ghast_tear"),
    (ITEM_LINGERING_POTION, 40, ITEM_GLISTERING_MELON_SLICE, ITEM_LINGERING_POTION, 20, "brewing_lingering_potion_water_glistering_melon_slice"),
    (ITEM_LINGERING_POTION, 40, ITEM_GLOWSTONE_DUST, ITEM_LINGERING_POTION, 38, "brewing_lingering_potion_water_glowstone_dust"),
    (ITEM_LINGERING_POTION, 40, ITEM_MAGMA_CREAM, ITEM_LINGERING_POTION, 20, "brewing_lingering_potion_water_magma_cream"),
    (ITEM_LINGERING_POTION, 40, ITEM_NETHER_WART, ITEM_LINGERING_POTION, 0, "brewing_lingering_potion_water_nether_wart"),
    (ITEM_LINGERING_POTION, 40, ITEM_RABBIT_FOOT, ITEM_LINGERING_POTION, 20, "brewing_lingering_potion_water_rabbit_foot"),
    (ITEM_LINGERING_POTION, 40, ITEM_REDSTONE, ITEM_LINGERING_POTION, 20, "brewing_lingering_potion_water_redstone"),
    (ITEM_LINGERING_POTION, 40, ITEM_SLIME_BLOCK, ITEM_LINGERING_POTION, 20, "brewing_lingering_potion_water_slime_block"),
    (ITEM_LINGERING_POTION, 40, ITEM_SPIDER_EYE, ITEM_LINGERING_POTION, 20, "brewing_lingering_potion_water_spider_eye"),
    (ITEM_LINGERING_POTION, 40, ITEM_STONE, ITEM_LINGERING_POTION, 20, "brewing_lingering_potion_water_stone"),
    (ITEM_LINGERING_POTION, 40, ITEM_SUGAR, ITEM_LINGERING_POTION, 20, "brewing_lingering_potion_water_sugar"),
    (ITEM_LINGERING_POTION, 42, ITEM_REDSTONE, ITEM_LINGERING_POTION, 19, "brewing_lingering_potion_weakness_redstone"),
    (ITEM_POTION, 0, ITEM_BLAZE_POWDER, ITEM_POTION, 27, "brewing_potion_awkward_blaze_powder"),
    (ITEM_POTION, 0, ITEM_BREEZE_ROD, ITEM_POTION, 44, "brewing_potion_awkward_breeze_rod"),
    (ITEM_POTION, 0, ITEM_COBWEB, ITEM_POTION, 43, "brewing_potion_awkward_cobweb"),
    (ITEM_POTION, 0, ITEM_GHAST_TEAR, ITEM_POTION, 24, "brewing_potion_awkward_ghast_tear"),
    (ITEM_POTION, 0, ITEM_GLISTERING_MELON_SLICE, ITEM_POTION, 3, "brewing_potion_awkward_glistering_melon_slice"),
    (ITEM_POTION, 0, ITEM_GOLDEN_CARROT, ITEM_POTION, 21, "brewing_potion_awkward_golden_carrot"),
    (ITEM_POTION, 0, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 0, "brewing_potion_awkward_gunpowder"),
    (ITEM_POTION, 0, ITEM_MAGMA_CREAM, ITEM_POTION, 1, "brewing_potion_awkward_magma_cream"),
    (ITEM_POTION, 0, ITEM_PHANTOM_MEMBRANE, ITEM_POTION, 25, "brewing_potion_awkward_phantom_membrane"),
    (ITEM_POTION, 0, ITEM_PUFFERFISH, ITEM_POTION, 41, "brewing_potion_awkward_pufferfish"),
    (ITEM_POTION, 0, ITEM_RABBIT_FOOT, ITEM_POTION, 6, "brewing_potion_awkward_rabbit_foot"),
    (ITEM_POTION, 0, ITEM_SLIME_BLOCK, ITEM_POTION, 22, "brewing_potion_awkward_slime_block"),
    (ITEM_POTION, 0, ITEM_SPIDER_EYE, ITEM_POTION, 23, "brewing_potion_awkward_spider_eye"),
    (ITEM_POTION, 0, ITEM_STONE, ITEM_POTION, 4, "brewing_potion_awkward_stone"),
    (ITEM_POTION, 0, ITEM_SUGAR, ITEM_POTION, 37, "brewing_potion_awkward_sugar"),
    (ITEM_POTION, 0, ITEM_TURTLE_HELMET, ITEM_POTION, 39, "brewing_potion_awkward_turtle_helmet"),
    (ITEM_POTION, 1, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 1, "brewing_potion_fire_resistance_gunpowder"),
    (ITEM_POTION, 1, ITEM_REDSTONE, ITEM_POTION, 7, "brewing_potion_fire_resistance_redstone"),
    (ITEM_POTION, 2, ITEM_GLOWSTONE_DUST, ITEM_POTION, 28, "brewing_potion_harming_glowstone_dust"),
    (ITEM_POTION, 2, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 2, "brewing_potion_harming_gunpowder"),
    (ITEM_POTION, 3, ITEM_FERMENTED_SPIDER_EYE, ITEM_POTION, 2, "brewing_potion_healing_fermented_spider_eye"),
    (ITEM_POTION, 3, ITEM_GLOWSTONE_DUST, ITEM_POTION, 29, "brewing_potion_healing_glowstone_dust"),
    (ITEM_POTION, 3, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 3, "brewing_potion_healing_gunpowder"),
    (ITEM_POTION, 4, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 4, "brewing_potion_infested_gunpowder"),
    (ITEM_POTION, 5, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 5, "brewing_potion_invisibility_gunpowder"),
    (ITEM_POTION, 5, ITEM_REDSTONE, ITEM_POTION, 8, "brewing_potion_invisibility_redstone"),
    (ITEM_POTION, 6, ITEM_FERMENTED_SPIDER_EYE, ITEM_POTION, 26, "brewing_potion_leaping_fermented_spider_eye"),
    (ITEM_POTION, 6, ITEM_GLOWSTONE_DUST, ITEM_POTION, 30, "brewing_potion_leaping_glowstone_dust"),
    (ITEM_POTION, 6, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 6, "brewing_potion_leaping_gunpowder"),
    (ITEM_POTION, 6, ITEM_REDSTONE, ITEM_POTION, 9, "brewing_potion_leaping_redstone"),
    (ITEM_POTION, 7, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 7, "brewing_potion_long_fire_resistance_gunpowder"),
    (ITEM_POTION, 8, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 8, "brewing_potion_long_invisibility_gunpowder"),
    (ITEM_POTION, 9, ITEM_FERMENTED_SPIDER_EYE, ITEM_POTION, 14, "brewing_potion_long_leaping_fermented_spider_eye"),
    (ITEM_POTION, 9, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 9, "brewing_potion_long_leaping_gunpowder"),
    (ITEM_POTION, 10, ITEM_FERMENTED_SPIDER_EYE, ITEM_POTION, 8, "brewing_potion_long_night_vision_fermented_spider_eye"),
    (ITEM_POTION, 10, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 10, "brewing_potion_long_night_vision_gunpowder"),
    (ITEM_POTION, 11, ITEM_FERMENTED_SPIDER_EYE, ITEM_POTION, 2, "brewing_potion_long_poison_fermented_spider_eye"),
    (ITEM_POTION, 11, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 11, "brewing_potion_long_poison_gunpowder"),
    (ITEM_POTION, 12, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 12, "brewing_potion_long_regeneration_gunpowder"),
    (ITEM_POTION, 13, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 13, "brewing_potion_long_slow_falling_gunpowder"),
    (ITEM_POTION, 14, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 14, "brewing_potion_long_slowness_gunpowder"),
    (ITEM_POTION, 15, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 15, "brewing_potion_long_strength_gunpowder"),
    (ITEM_POTION, 16, ITEM_FERMENTED_SPIDER_EYE, ITEM_POTION, 14, "brewing_potion_long_swiftness_fermented_spider_eye"),
    (ITEM_POTION, 16, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 16, "brewing_potion_long_swiftness_gunpowder"),
    (ITEM_POTION, 17, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 17, "brewing_potion_long_turtle_master_gunpowder"),
    (ITEM_POTION, 18, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 18, "brewing_potion_long_water_breathing_gunpowder"),
    (ITEM_POTION, 19, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 19, "brewing_potion_long_weakness_gunpowder"),
    (ITEM_POTION, 20, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 20, "brewing_potion_mundane_gunpowder"),
    (ITEM_POTION, 21, ITEM_FERMENTED_SPIDER_EYE, ITEM_POTION, 5, "brewing_potion_night_vision_fermented_spider_eye"),
    (ITEM_POTION, 21, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 21, "brewing_potion_night_vision_gunpowder"),
    (ITEM_POTION, 21, ITEM_REDSTONE, ITEM_POTION, 10, "brewing_potion_night_vision_redstone"),
    (ITEM_POTION, 22, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 22, "brewing_potion_oozing_gunpowder"),
    (ITEM_POTION, 23, ITEM_FERMENTED_SPIDER_EYE, ITEM_POTION, 2, "brewing_potion_poison_fermented_spider_eye"),
    (ITEM_POTION, 23, ITEM_GLOWSTONE_DUST, ITEM_POTION, 31, "brewing_potion_poison_glowstone_dust"),
    (ITEM_POTION, 23, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 23, "brewing_potion_poison_gunpowder"),
    (ITEM_POTION, 23, ITEM_REDSTONE, ITEM_POTION, 11, "brewing_potion_poison_redstone"),
    (ITEM_POTION, 24, ITEM_GLOWSTONE_DUST, ITEM_POTION, 32, "brewing_potion_regeneration_glowstone_dust"),
    (ITEM_POTION, 24, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 24, "brewing_potion_regeneration_gunpowder"),
    (ITEM_POTION, 24, ITEM_REDSTONE, ITEM_POTION, 12, "brewing_potion_regeneration_redstone"),
    (ITEM_POTION, 25, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 25, "brewing_potion_slow_falling_gunpowder"),
    (ITEM_POTION, 25, ITEM_REDSTONE, ITEM_POTION, 13, "brewing_potion_slow_falling_redstone"),
    (ITEM_POTION, 26, ITEM_GLOWSTONE_DUST, ITEM_POTION, 33, "brewing_potion_slowness_glowstone_dust"),
    (ITEM_POTION, 26, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 26, "brewing_potion_slowness_gunpowder"),
    (ITEM_POTION, 26, ITEM_REDSTONE, ITEM_POTION, 14, "brewing_potion_slowness_redstone"),
    (ITEM_POTION, 27, ITEM_GLOWSTONE_DUST, ITEM_POTION, 34, "brewing_potion_strength_glowstone_dust"),
    (ITEM_POTION, 27, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 27, "brewing_potion_strength_gunpowder"),
    (ITEM_POTION, 27, ITEM_REDSTONE, ITEM_POTION, 15, "brewing_potion_strength_redstone"),
    (ITEM_POTION, 28, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 28, "brewing_potion_strong_harming_gunpowder"),
    (ITEM_POTION, 29, ITEM_FERMENTED_SPIDER_EYE, ITEM_POTION, 28, "brewing_potion_strong_healing_fermented_spider_eye"),
    (ITEM_POTION, 29, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 29, "brewing_potion_strong_healing_gunpowder"),
    (ITEM_POTION, 30, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 30, "brewing_potion_strong_leaping_gunpowder"),
    (ITEM_POTION, 31, ITEM_FERMENTED_SPIDER_EYE, ITEM_POTION, 28, "brewing_potion_strong_poison_fermented_spider_eye"),
    (ITEM_POTION, 31, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 31, "brewing_potion_strong_poison_gunpowder"),
    (ITEM_POTION, 32, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 32, "brewing_potion_strong_regeneration_gunpowder"),
    (ITEM_POTION, 33, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 33, "brewing_potion_strong_slowness_gunpowder"),
    (ITEM_POTION, 34, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 34, "brewing_potion_strong_strength_gunpowder"),
    (ITEM_POTION, 35, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 35, "brewing_potion_strong_swiftness_gunpowder"),
    (ITEM_POTION, 36, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 36, "brewing_potion_strong_turtle_master_gunpowder"),
    (ITEM_POTION, 37, ITEM_FERMENTED_SPIDER_EYE, ITEM_POTION, 26, "brewing_potion_swiftness_fermented_spider_eye"),
    (ITEM_POTION, 37, ITEM_GLOWSTONE_DUST, ITEM_POTION, 35, "brewing_potion_swiftness_glowstone_dust"),
    (ITEM_POTION, 37, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 37, "brewing_potion_swiftness_gunpowder"),
    (ITEM_POTION, 37, ITEM_REDSTONE, ITEM_POTION, 16, "brewing_potion_swiftness_redstone"),
    (ITEM_POTION, 38, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 38, "brewing_potion_thick_gunpowder"),
    (ITEM_POTION, 39, ITEM_GLOWSTONE_DUST, ITEM_POTION, 36, "brewing_potion_turtle_master_glowstone_dust"),
    (ITEM_POTION, 39, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 39, "brewing_potion_turtle_master_gunpowder"),
    (ITEM_POTION, 39, ITEM_REDSTONE, ITEM_POTION, 17, "brewing_potion_turtle_master_redstone"),
    (ITEM_POTION, 40, ITEM_BLAZE_POWDER, ITEM_POTION, 20, "brewing_potion_water_blaze_powder"),
    (ITEM_POTION, 41, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 41, "brewing_potion_water_breathing_gunpowder"),
    (ITEM_POTION, 41, ITEM_REDSTONE, ITEM_POTION, 18, "brewing_potion_water_breathing_redstone"),
    (ITEM_POTION, 40, ITEM_BREEZE_ROD, ITEM_POTION, 20, "brewing_potion_water_breeze_rod"),
    (ITEM_POTION, 40, ITEM_COBWEB, ITEM_POTION, 20, "brewing_potion_water_cobweb"),
    (ITEM_POTION, 40, ITEM_FERMENTED_SPIDER_EYE, ITEM_POTION, 42, "brewing_potion_water_fermented_spider_eye"),
    (ITEM_POTION, 40, ITEM_GHAST_TEAR, ITEM_POTION, 20, "brewing_potion_water_ghast_tear"),
    (ITEM_POTION, 40, ITEM_GLISTERING_MELON_SLICE, ITEM_POTION, 20, "brewing_potion_water_glistering_melon_slice"),
    (ITEM_POTION, 40, ITEM_GLOWSTONE_DUST, ITEM_POTION, 38, "brewing_potion_water_glowstone_dust"),
    (ITEM_POTION, 40, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 40, "brewing_potion_water_gunpowder"),
    (ITEM_POTION, 40, ITEM_MAGMA_CREAM, ITEM_POTION, 20, "brewing_potion_water_magma_cream"),
    (ITEM_POTION, 40, ITEM_NETHER_WART, ITEM_POTION, 0, "brewing_potion_water_nether_wart"),
    (ITEM_POTION, 40, ITEM_RABBIT_FOOT, ITEM_POTION, 20, "brewing_potion_water_rabbit_foot"),
    (ITEM_POTION, 40, ITEM_REDSTONE, ITEM_POTION, 20, "brewing_potion_water_redstone"),
    (ITEM_POTION, 40, ITEM_SLIME_BLOCK, ITEM_POTION, 20, "brewing_potion_water_slime_block"),
    (ITEM_POTION, 40, ITEM_SPIDER_EYE, ITEM_POTION, 20, "brewing_potion_water_spider_eye"),
    (ITEM_POTION, 40, ITEM_STONE, ITEM_POTION, 20, "brewing_potion_water_stone"),
    (ITEM_POTION, 40, ITEM_SUGAR, ITEM_POTION, 20, "brewing_potion_water_sugar"),
    (ITEM_POTION, 42, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 42, "brewing_potion_weakness_gunpowder"),
    (ITEM_POTION, 42, ITEM_REDSTONE, ITEM_POTION, 19, "brewing_potion_weakness_redstone"),
    (ITEM_POTION, 43, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 43, "brewing_potion_weaving_gunpowder"),
    (ITEM_POTION, 44, ITEM_GUNPOWDER, ITEM_SPLASH_POTION, 44, "brewing_potion_wind_charged_gunpowder"),
    (ITEM_SPLASH_POTION, 0, ITEM_BLAZE_POWDER, ITEM_SPLASH_POTION, 27, "brewing_splash_potion_awkward_blaze_powder"),
    (ITEM_SPLASH_POTION, 0, ITEM_BREEZE_ROD, ITEM_SPLASH_POTION, 44, "brewing_splash_potion_awkward_breeze_rod"),
    (ITEM_SPLASH_POTION, 0, ITEM_COBWEB, ITEM_SPLASH_POTION, 43, "brewing_splash_potion_awkward_cobweb"),
    (ITEM_SPLASH_POTION, 0, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 0, "brewing_splash_potion_awkward_dragon_breath"),
    (ITEM_SPLASH_POTION, 0, ITEM_GHAST_TEAR, ITEM_SPLASH_POTION, 24, "brewing_splash_potion_awkward_ghast_tear"),
    (ITEM_SPLASH_POTION, 0, ITEM_GLISTERING_MELON_SLICE, ITEM_SPLASH_POTION, 3, "brewing_splash_potion_awkward_glistering_melon_slice"),
    (ITEM_SPLASH_POTION, 0, ITEM_GOLDEN_CARROT, ITEM_SPLASH_POTION, 21, "brewing_splash_potion_awkward_golden_carrot"),
    (ITEM_SPLASH_POTION, 0, ITEM_MAGMA_CREAM, ITEM_SPLASH_POTION, 1, "brewing_splash_potion_awkward_magma_cream"),
    (ITEM_SPLASH_POTION, 0, ITEM_PHANTOM_MEMBRANE, ITEM_SPLASH_POTION, 25, "brewing_splash_potion_awkward_phantom_membrane"),
    (ITEM_SPLASH_POTION, 0, ITEM_PUFFERFISH, ITEM_SPLASH_POTION, 41, "brewing_splash_potion_awkward_pufferfish"),
    (ITEM_SPLASH_POTION, 0, ITEM_RABBIT_FOOT, ITEM_SPLASH_POTION, 6, "brewing_splash_potion_awkward_rabbit_foot"),
    (ITEM_SPLASH_POTION, 0, ITEM_SLIME_BLOCK, ITEM_SPLASH_POTION, 22, "brewing_splash_potion_awkward_slime_block"),
    (ITEM_SPLASH_POTION, 0, ITEM_SPIDER_EYE, ITEM_SPLASH_POTION, 23, "brewing_splash_potion_awkward_spider_eye"),
    (ITEM_SPLASH_POTION, 0, ITEM_STONE, ITEM_SPLASH_POTION, 4, "brewing_splash_potion_awkward_stone"),
    (ITEM_SPLASH_POTION, 0, ITEM_SUGAR, ITEM_SPLASH_POTION, 37, "brewing_splash_potion_awkward_sugar"),
    (ITEM_SPLASH_POTION, 0, ITEM_TURTLE_HELMET, ITEM_SPLASH_POTION, 39, "brewing_splash_potion_awkward_turtle_helmet"),
    (ITEM_SPLASH_POTION, 1, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 1, "brewing_splash_potion_fire_resistance_dragon_breath"),
    (ITEM_SPLASH_POTION, 1, ITEM_REDSTONE, ITEM_SPLASH_POTION, 7, "brewing_splash_potion_fire_resistance_redstone"),
    (ITEM_SPLASH_POTION, 2, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 2, "brewing_splash_potion_harming_dragon_breath"),
    (ITEM_SPLASH_POTION, 2, ITEM_GLOWSTONE_DUST, ITEM_SPLASH_POTION, 28, "brewing_splash_potion_harming_glowstone_dust"),
    (ITEM_SPLASH_POTION, 3, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 3, "brewing_splash_potion_healing_dragon_breath"),
    (ITEM_SPLASH_POTION, 3, ITEM_FERMENTED_SPIDER_EYE, ITEM_SPLASH_POTION, 2, "brewing_splash_potion_healing_fermented_spider_eye"),
    (ITEM_SPLASH_POTION, 3, ITEM_GLOWSTONE_DUST, ITEM_SPLASH_POTION, 29, "brewing_splash_potion_healing_glowstone_dust"),
    (ITEM_SPLASH_POTION, 4, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 4, "brewing_splash_potion_infested_dragon_breath"),
    (ITEM_SPLASH_POTION, 5, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 5, "brewing_splash_potion_invisibility_dragon_breath"),
    (ITEM_SPLASH_POTION, 5, ITEM_REDSTONE, ITEM_SPLASH_POTION, 8, "brewing_splash_potion_invisibility_redstone"),
    (ITEM_SPLASH_POTION, 6, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 6, "brewing_splash_potion_leaping_dragon_breath"),
    (ITEM_SPLASH_POTION, 6, ITEM_FERMENTED_SPIDER_EYE, ITEM_SPLASH_POTION, 26, "brewing_splash_potion_leaping_fermented_spider_eye"),
    (ITEM_SPLASH_POTION, 6, ITEM_GLOWSTONE_DUST, ITEM_SPLASH_POTION, 30, "brewing_splash_potion_leaping_glowstone_dust"),
    (ITEM_SPLASH_POTION, 6, ITEM_REDSTONE, ITEM_SPLASH_POTION, 9, "brewing_splash_potion_leaping_redstone"),
    (ITEM_SPLASH_POTION, 7, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 7, "brewing_splash_potion_long_fire_resistance_dragon_breath"),
    (ITEM_SPLASH_POTION, 8, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 8, "brewing_splash_potion_long_invisibility_dragon_breath"),
    (ITEM_SPLASH_POTION, 9, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 9, "brewing_splash_potion_long_leaping_dragon_breath"),
    (ITEM_SPLASH_POTION, 9, ITEM_FERMENTED_SPIDER_EYE, ITEM_SPLASH_POTION, 14, "brewing_splash_potion_long_leaping_fermented_spider_eye"),
    (ITEM_SPLASH_POTION, 10, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 10, "brewing_splash_potion_long_night_vision_dragon_breath"),
    (ITEM_SPLASH_POTION, 10, ITEM_FERMENTED_SPIDER_EYE, ITEM_SPLASH_POTION, 8, "brewing_splash_potion_long_night_vision_fermented_spider_eye"),
    (ITEM_SPLASH_POTION, 11, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 11, "brewing_splash_potion_long_poison_dragon_breath"),
    (ITEM_SPLASH_POTION, 11, ITEM_FERMENTED_SPIDER_EYE, ITEM_SPLASH_POTION, 2, "brewing_splash_potion_long_poison_fermented_spider_eye"),
    (ITEM_SPLASH_POTION, 12, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 12, "brewing_splash_potion_long_regeneration_dragon_breath"),
    (ITEM_SPLASH_POTION, 13, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 13, "brewing_splash_potion_long_slow_falling_dragon_breath"),
    (ITEM_SPLASH_POTION, 14, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 14, "brewing_splash_potion_long_slowness_dragon_breath"),
    (ITEM_SPLASH_POTION, 15, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 15, "brewing_splash_potion_long_strength_dragon_breath"),
    (ITEM_SPLASH_POTION, 16, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 16, "brewing_splash_potion_long_swiftness_dragon_breath"),
    (ITEM_SPLASH_POTION, 16, ITEM_FERMENTED_SPIDER_EYE, ITEM_SPLASH_POTION, 14, "brewing_splash_potion_long_swiftness_fermented_spider_eye"),
    (ITEM_SPLASH_POTION, 17, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 17, "brewing_splash_potion_long_turtle_master_dragon_breath"),
    (ITEM_SPLASH_POTION, 18, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 18, "brewing_splash_potion_long_water_breathing_dragon_breath"),
    (ITEM_SPLASH_POTION, 19, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 19, "brewing_splash_potion_long_weakness_dragon_breath"),
    (ITEM_SPLASH_POTION, 20, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 20, "brewing_splash_potion_mundane_dragon_breath"),
    (ITEM_SPLASH_POTION, 21, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 21, "brewing_splash_potion_night_vision_dragon_breath"),
    (ITEM_SPLASH_POTION, 21, ITEM_FERMENTED_SPIDER_EYE, ITEM_SPLASH_POTION, 5, "brewing_splash_potion_night_vision_fermented_spider_eye"),
    (ITEM_SPLASH_POTION, 21, ITEM_REDSTONE, ITEM_SPLASH_POTION, 10, "brewing_splash_potion_night_vision_redstone"),
    (ITEM_SPLASH_POTION, 22, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 22, "brewing_splash_potion_oozing_dragon_breath"),
    (ITEM_SPLASH_POTION, 23, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 23, "brewing_splash_potion_poison_dragon_breath"),
    (ITEM_SPLASH_POTION, 23, ITEM_FERMENTED_SPIDER_EYE, ITEM_SPLASH_POTION, 2, "brewing_splash_potion_poison_fermented_spider_eye"),
    (ITEM_SPLASH_POTION, 23, ITEM_GLOWSTONE_DUST, ITEM_SPLASH_POTION, 31, "brewing_splash_potion_poison_glowstone_dust"),
    (ITEM_SPLASH_POTION, 23, ITEM_REDSTONE, ITEM_SPLASH_POTION, 11, "brewing_splash_potion_poison_redstone"),
    (ITEM_SPLASH_POTION, 24, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 24, "brewing_splash_potion_regeneration_dragon_breath"),
    (ITEM_SPLASH_POTION, 24, ITEM_GLOWSTONE_DUST, ITEM_SPLASH_POTION, 32, "brewing_splash_potion_regeneration_glowstone_dust"),
    (ITEM_SPLASH_POTION, 24, ITEM_REDSTONE, ITEM_SPLASH_POTION, 12, "brewing_splash_potion_regeneration_redstone"),
    (ITEM_SPLASH_POTION, 25, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 25, "brewing_splash_potion_slow_falling_dragon_breath"),
    (ITEM_SPLASH_POTION, 25, ITEM_REDSTONE, ITEM_SPLASH_POTION, 13, "brewing_splash_potion_slow_falling_redstone"),
    (ITEM_SPLASH_POTION, 26, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 26, "brewing_splash_potion_slowness_dragon_breath"),
    (ITEM_SPLASH_POTION, 26, ITEM_GLOWSTONE_DUST, ITEM_SPLASH_POTION, 33, "brewing_splash_potion_slowness_glowstone_dust"),
    (ITEM_SPLASH_POTION, 26, ITEM_REDSTONE, ITEM_SPLASH_POTION, 14, "brewing_splash_potion_slowness_redstone"),
    (ITEM_SPLASH_POTION, 27, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 27, "brewing_splash_potion_strength_dragon_breath"),
    (ITEM_SPLASH_POTION, 27, ITEM_GLOWSTONE_DUST, ITEM_SPLASH_POTION, 34, "brewing_splash_potion_strength_glowstone_dust"),
    (ITEM_SPLASH_POTION, 27, ITEM_REDSTONE, ITEM_SPLASH_POTION, 15, "brewing_splash_potion_strength_redstone"),
    (ITEM_SPLASH_POTION, 28, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 28, "brewing_splash_potion_strong_harming_dragon_breath"),
    (ITEM_SPLASH_POTION, 29, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 29, "brewing_splash_potion_strong_healing_dragon_breath"),
    (ITEM_SPLASH_POTION, 29, ITEM_FERMENTED_SPIDER_EYE, ITEM_SPLASH_POTION, 28, "brewing_splash_potion_strong_healing_fermented_spider_eye"),
    (ITEM_SPLASH_POTION, 30, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 30, "brewing_splash_potion_strong_leaping_dragon_breath"),
    (ITEM_SPLASH_POTION, 31, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 31, "brewing_splash_potion_strong_poison_dragon_breath"),
    (ITEM_SPLASH_POTION, 31, ITEM_FERMENTED_SPIDER_EYE, ITEM_SPLASH_POTION, 28, "brewing_splash_potion_strong_poison_fermented_spider_eye"),
    (ITEM_SPLASH_POTION, 32, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 32, "brewing_splash_potion_strong_regeneration_dragon_breath"),
    (ITEM_SPLASH_POTION, 33, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 33, "brewing_splash_potion_strong_slowness_dragon_breath"),
    (ITEM_SPLASH_POTION, 34, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 34, "brewing_splash_potion_strong_strength_dragon_breath"),
    (ITEM_SPLASH_POTION, 35, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 35, "brewing_splash_potion_strong_swiftness_dragon_breath"),
    (ITEM_SPLASH_POTION, 36, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 36, "brewing_splash_potion_strong_turtle_master_dragon_breath"),
    (ITEM_SPLASH_POTION, 37, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 37, "brewing_splash_potion_swiftness_dragon_breath"),
    (ITEM_SPLASH_POTION, 37, ITEM_FERMENTED_SPIDER_EYE, ITEM_SPLASH_POTION, 26, "brewing_splash_potion_swiftness_fermented_spider_eye"),
    (ITEM_SPLASH_POTION, 37, ITEM_GLOWSTONE_DUST, ITEM_SPLASH_POTION, 35, "brewing_splash_potion_swiftness_glowstone_dust"),
    (ITEM_SPLASH_POTION, 37, ITEM_REDSTONE, ITEM_SPLASH_POTION, 16, "brewing_splash_potion_swiftness_redstone"),
    (ITEM_SPLASH_POTION, 38, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 38, "brewing_splash_potion_thick_dragon_breath"),
    (ITEM_SPLASH_POTION, 39, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 39, "brewing_splash_potion_turtle_master_dragon_breath"),
    (ITEM_SPLASH_POTION, 39, ITEM_GLOWSTONE_DUST, ITEM_SPLASH_POTION, 36, "brewing_splash_potion_turtle_master_glowstone_dust"),
    (ITEM_SPLASH_POTION, 39, ITEM_REDSTONE, ITEM_SPLASH_POTION, 17, "brewing_splash_potion_turtle_master_redstone"),
    (ITEM_SPLASH_POTION, 40, ITEM_BLAZE_POWDER, ITEM_SPLASH_POTION, 20, "brewing_splash_potion_water_blaze_powder"),
    (ITEM_SPLASH_POTION, 41, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 41, "brewing_splash_potion_water_breathing_dragon_breath"),
    (ITEM_SPLASH_POTION, 41, ITEM_REDSTONE, ITEM_SPLASH_POTION, 18, "brewing_splash_potion_water_breathing_redstone"),
    (ITEM_SPLASH_POTION, 40, ITEM_BREEZE_ROD, ITEM_SPLASH_POTION, 20, "brewing_splash_potion_water_breeze_rod"),
    (ITEM_SPLASH_POTION, 40, ITEM_COBWEB, ITEM_SPLASH_POTION, 20, "brewing_splash_potion_water_cobweb"),
    (ITEM_SPLASH_POTION, 40, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 40, "brewing_splash_potion_water_dragon_breath"),
    (ITEM_SPLASH_POTION, 40, ITEM_FERMENTED_SPIDER_EYE, ITEM_SPLASH_POTION, 42, "brewing_splash_potion_water_fermented_spider_eye"),
    (ITEM_SPLASH_POTION, 40, ITEM_GHAST_TEAR, ITEM_SPLASH_POTION, 20, "brewing_splash_potion_water_ghast_tear"),
    (ITEM_SPLASH_POTION, 40, ITEM_GLISTERING_MELON_SLICE, ITEM_SPLASH_POTION, 20, "brewing_splash_potion_water_glistering_melon_slice"),
    (ITEM_SPLASH_POTION, 40, ITEM_GLOWSTONE_DUST, ITEM_SPLASH_POTION, 38, "brewing_splash_potion_water_glowstone_dust"),
    (ITEM_SPLASH_POTION, 40, ITEM_MAGMA_CREAM, ITEM_SPLASH_POTION, 20, "brewing_splash_potion_water_magma_cream"),
    (ITEM_SPLASH_POTION, 40, ITEM_NETHER_WART, ITEM_SPLASH_POTION, 0, "brewing_splash_potion_water_nether_wart"),
    (ITEM_SPLASH_POTION, 40, ITEM_RABBIT_FOOT, ITEM_SPLASH_POTION, 20, "brewing_splash_potion_water_rabbit_foot"),
    (ITEM_SPLASH_POTION, 40, ITEM_REDSTONE, ITEM_SPLASH_POTION, 20, "brewing_splash_potion_water_redstone"),
    (ITEM_SPLASH_POTION, 40, ITEM_SLIME_BLOCK, ITEM_SPLASH_POTION, 20, "brewing_splash_potion_water_slime_block"),
    (ITEM_SPLASH_POTION, 40, ITEM_SPIDER_EYE, ITEM_SPLASH_POTION, 20, "brewing_splash_potion_water_spider_eye"),
    (ITEM_SPLASH_POTION, 40, ITEM_STONE, ITEM_SPLASH_POTION, 20, "brewing_splash_potion_water_stone"),
    (ITEM_SPLASH_POTION, 40, ITEM_SUGAR, ITEM_SPLASH_POTION, 20, "brewing_splash_potion_water_sugar"),
    (ITEM_SPLASH_POTION, 42, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 42, "brewing_splash_potion_weakness_dragon_breath"),
    (ITEM_SPLASH_POTION, 42, ITEM_REDSTONE, ITEM_SPLASH_POTION, 19, "brewing_splash_potion_weakness_redstone"),
    (ITEM_SPLASH_POTION, 43, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 43, "brewing_splash_potion_weaving_dragon_breath"),
    (ITEM_SPLASH_POTION, 44, ITEM_DRAGON_BREATH, ITEM_LINGERING_POTION, 44, "brewing_splash_potion_wind_charged_dragon_breath"),
];
// === GEN-TABLE-END ===

/// 默认药水类型（/api/give 的无组分瓶子与原版水瓶一致，均为 water）。
pub const DEFAULT_POTION: &str = "minecraft:water";

/// 酿造匹配（瓶子 + 类型 + 试剂全命中）。
pub fn brew_result(bottle: i32, potion: usize, reagent: i32) -> Option<(i32, usize)> {
    BREWING.iter().find(|(b, p, r, _, _, _)| *b == bottle && *p == potion && *r == reagent)
        .map(|(_, _, _, ob, op, _)| (*ob, *op))
}

/// 酿造窗口/槽位/数据（jar BrewingStandMenu/BrewingStandBlockEntity 真值）。
/// 槽 0/1/2 药水瓶、3 试剂、4 燃料；之后接标准背包 36 槽（窗口 5..=40）。
pub const WINDOW_ID: i32 = 7;
pub const BOTTLE_BEGIN: i16 = 0;
pub const BOTTLE_END: i16 = 2;
pub const REAGENT_SLOT: i16 = 3;
pub const FUEL_SLOT: i16 = 4;
/// 窗口内背包区 5..=40 -> 玩家槽 player=win（5->9 … 40->44，其中 5..=31 主包 9..=35）。
pub const INV_BEGIN: i16 = 5;
pub const INV_END: i16 = 40;
/// ContainerData 下标（jar 真值）：0=brewTime/1=fuel/2=totalBrew/3=totalFuel。
pub const DATA_BREW_TIME: usize = 0;
pub const DATA_FUEL: usize = 1;
pub const DATA_TOTAL_BREW: usize = 2;
pub const DATA_TOTAL_FUEL: usize = 3;
/// 酿造耗时（jar BREWING_TIME_SECONDS=20，即 400 ticks）与燃料
/// （jar DEFAULT_FUEL_USES=20：1 烈焰粉 = 20 次酿造，每次耗 1 格）。
pub const BREW_TICKS: i32 = 400;
pub const FUEL_USES_PER_POWDER: i32 = 20;

/// 药水瓶物品判定（瓶槽只收这四种；烈焰粉走燃料槽，见服务端）。
pub fn is_bottle_item(id: i32) -> bool {
    id == ITEM_POTION || id == ITEM_SPLASH_POTION
        || id == ITEM_LINGERING_POTION || id == ITEM_GLASS_BOTTLE
}

/// 瓶槽堆叠上限（jar `BrewingStandMenu$PotionSlot.getMaxStackSize` 真值 iconst_1）。
/// 三种药水原版物品上限本就是 1（`items.json` 的 `max_stack_size`）；玻璃瓶
/// 物品上限虽为 64，但瓶槽内同样只放 1（与原版槽口径一致）。
pub const BOTTLE_SLOT_MAX: i32 = 1;

/// 线上 potion_contents 组分携带判定：三种药水瓶带组分发包，玻璃瓶永远无组分
/// （jar 真值：玻璃瓶无 `potion_contents` 默认值，见 `data/777/full/items.json`；
/// 药水三瓶 + 箭有默认值，箭不在酿造口径内）。
pub fn carries_potion_contents(id: i32) -> bool {
    id == ITEM_POTION || id == ITEM_SPLASH_POTION || id == ITEM_LINGERING_POTION
}

/// 默认药水类型下标（水瓶，见 DEFAULT_POTION）。
pub fn default_potion() -> usize {
    potion_index(DEFAULT_POTION).expect("POTIONS must contain water")
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pi(name: &str) -> usize { potion_index(name).unwrap() }
    #[test]
    fn brewing_covers_jar_truth() {
        assert_eq!(BREWING.len(), 279, "P69 jar 直提 brewing 总数");
        let potion = mc_registry::item_id("minecraft:potion").unwrap() as i32;
        let splash = mc_registry::item_id("minecraft:splash_potion").unwrap() as i32;
        let lingering = mc_registry::item_id("minecraft:lingering_potion").unwrap() as i32;
        let wart = mc_registry::item_id("minecraft:nether_wart").unwrap() as i32;
        let powder = mc_registry::item_id("minecraft:gunpowder").unwrap() as i32;
        let blaze = mc_registry::item_id("minecraft:blaze_powder").unwrap() as i32;
        assert_eq!(brew_result(potion, pi("minecraft:water"), wart), Some((potion, pi("minecraft:awkward"))), "水瓶+地狱疣=粗制");
        assert_eq!(brew_result(potion, pi("minecraft:awkward"), blaze), Some((potion, pi("minecraft:strength"))), "粗制+烈焰粉=力量");
        assert_eq!(brew_result(potion, pi("minecraft:awkward"), powder), Some((splash, pi("minecraft:awkward"))), "火药变喷溅瓶");
        assert_eq!(brew_result(lingering, pi("minecraft:awkward"), powder), None, "滞留瓶加火药无配方");
    }
    #[test]
    fn potion_holder_ids_match_jar_registry_order() {
        // jar `PotionIds` 顺序真值（B返工，见 HANDOFF §5.62）：water=0 … infested=45。
        assert_eq!(POTIONS.len(), 45);
        assert_eq!(POTION_HOLDER_IDS.len(), 45);
        assert_eq!(potion_holder_id(pi("minecraft:water")), 0);
        assert_eq!(potion_holder_id(pi("minecraft:mundane")), 1);
        assert_eq!(potion_holder_id(pi("minecraft:thick")), 2);
        assert_eq!(potion_holder_id(pi("minecraft:awkward")), 3);
        assert_eq!(potion_holder_id(pi("minecraft:strength")), 34);
        assert_eq!(potion_holder_id(pi("minecraft:infested")), 45);
        assert_eq!(potion_index_from_holder(0), Some(pi("minecraft:water")));
        assert_eq!(potion_index_from_holder(34), Some(pi("minecraft:strength")));
        assert_eq!(potion_index_from_holder(39), None, "luck 无配方覆盖");
        assert_eq!(potion_index_from_holder(999), None);
    }
}

