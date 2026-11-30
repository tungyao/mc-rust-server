//! furnace: P68 炉子全家配方表（scripts/gen_furnace.py 从 jar 直提数据生成；勿手改）。
//! 四类：smelting / blasting / smoking / campfire_cooking（文件数 73/25/9/9，
//! tag 输入展开成成员行，工具列表配料逐件展开；`input` -> `(output, count, time, xp)`）。
//! 窗口/槽位/燃料见本文件手写区（jar AbstractFurnaceMenu 真值：槽 0 输入/1 燃料/2 结果）。

use crate::registry_id;
use mc_protocol::packets;

// === GEN-CONSTS-START === (scripts/gen_furnace.py 生成；勿手改)
const ITEM_ACACIA_LEAVES: i32 = registry_id(mc_registry::ITEMS, "minecraft:acacia_leaves") as i32; // 219
const ITEM_ACACIA_LOG: i32 = registry_id(mc_registry::ITEMS, "minecraft:acacia_log") as i32; // 167
const ITEM_ACACIA_WOOD: i32 = registry_id(mc_registry::ITEMS, "minecraft:acacia_wood") as i32; // 207
const ITEM_ANCIENT_DEBRIS: i32 = registry_id(mc_registry::ITEMS, "minecraft:ancient_debris") as i32; // 111
const ITEM_AZALEA_LEAVES: i32 = registry_id(mc_registry::ITEMS, "minecraft:azalea_leaves") as i32; // 227
const ITEM_BAKED_POTATO: i32 = registry_id(mc_registry::ITEMS, "minecraft:baked_potato") as i32; // 1380
const ITEM_BASALT: i32 = registry_id(mc_registry::ITEMS, "minecraft:basalt") as i32; // 436
const ITEM_BEEF: i32 = registry_id(mc_registry::ITEMS, "minecraft:beef") as i32; // 1260
const ITEM_BIRCH_LEAVES: i32 = registry_id(mc_registry::ITEMS, "minecraft:birch_leaves") as i32; // 217
const ITEM_BIRCH_LOG: i32 = registry_id(mc_registry::ITEMS, "minecraft:birch_log") as i32; // 165
const ITEM_BIRCH_WOOD: i32 = registry_id(mc_registry::ITEMS, "minecraft:birch_wood") as i32; // 205
const ITEM_BLACK_GLAZED_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:black_glazed_terracotta") as i32; // 688
const ITEM_BLACK_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:black_terracotta") as i32; // 576
const ITEM_BLUE_GLAZED_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:blue_glazed_terracotta") as i32; // 684
const ITEM_BLUE_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:blue_terracotta") as i32; // 572
const ITEM_BRICK: i32 = registry_id(mc_registry::ITEMS, "minecraft:brick") as i32; // 1142
const ITEM_BROWN_GLAZED_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:brown_glazed_terracotta") as i32; // 685
const ITEM_BROWN_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:brown_terracotta") as i32; // 573
const ITEM_CACTUS: i32 = registry_id(mc_registry::ITEMS, "minecraft:cactus") as i32; // 413
const ITEM_CHAINMAIL_BOOTS: i32 = registry_id(mc_registry::ITEMS, "minecraft:chainmail_boots") as i32; // 1079
const ITEM_CHAINMAIL_CHESTPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:chainmail_chestplate") as i32; // 1077
const ITEM_CHAINMAIL_HELMET: i32 = registry_id(mc_registry::ITEMS, "minecraft:chainmail_helmet") as i32; // 1076
const ITEM_CHAINMAIL_LEGGINGS: i32 = registry_id(mc_registry::ITEMS, "minecraft:chainmail_leggings") as i32; // 1078
const ITEM_CHARCOAL: i32 = registry_id(mc_registry::ITEMS, "minecraft:charcoal") as i32; // 1011
const ITEM_CHERRY_LEAVES: i32 = registry_id(mc_registry::ITEMS, "minecraft:cherry_leaves") as i32; // 220
const ITEM_CHERRY_LOG: i32 = registry_id(mc_registry::ITEMS, "minecraft:cherry_log") as i32; // 168
const ITEM_CHERRY_WOOD: i32 = registry_id(mc_registry::ITEMS, "minecraft:cherry_wood") as i32; // 208
const ITEM_CHICKEN: i32 = registry_id(mc_registry::ITEMS, "minecraft:chicken") as i32; // 1262
const ITEM_CHORUS_FRUIT: i32 = registry_id(mc_registry::ITEMS, "minecraft:chorus_fruit") as i32; // 1434
const ITEM_CLAY: i32 = registry_id(mc_registry::ITEMS, "minecraft:clay") as i32; // 415
const ITEM_CLAY_BALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:clay_ball") as i32; // 1143
const ITEM_COAL: i32 = registry_id(mc_registry::ITEMS, "minecraft:coal") as i32; // 1010
const ITEM_COAL_ORE: i32 = registry_id(mc_registry::ITEMS, "minecraft:coal_ore") as i32; // 93
const ITEM_COBBLED_DEEPSLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:cobbled_deepslate") as i32; // 9
const ITEM_COBBLESTONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:cobblestone") as i32; // 62
const ITEM_COD: i32 = registry_id(mc_registry::ITEMS, "minecraft:cod") as i32; // 1190
const ITEM_COOKED_BEEF: i32 = registry_id(mc_registry::ITEMS, "minecraft:cooked_beef") as i32; // 1261
const ITEM_COOKED_CHICKEN: i32 = registry_id(mc_registry::ITEMS, "minecraft:cooked_chicken") as i32; // 1263
const ITEM_COOKED_COD: i32 = registry_id(mc_registry::ITEMS, "minecraft:cooked_cod") as i32; // 1194
const ITEM_COOKED_MUTTON: i32 = registry_id(mc_registry::ITEMS, "minecraft:cooked_mutton") as i32; // 1416
const ITEM_COOKED_PORKCHOP: i32 = registry_id(mc_registry::ITEMS, "minecraft:cooked_porkchop") as i32; // 1098
const ITEM_COOKED_RABBIT: i32 = registry_id(mc_registry::ITEMS, "minecraft:cooked_rabbit") as i32; // 1401
const ITEM_COOKED_SALMON: i32 = registry_id(mc_registry::ITEMS, "minecraft:cooked_salmon") as i32; // 1195
const ITEM_COPPER_AXE: i32 = registry_id(mc_registry::ITEMS, "minecraft:copper_axe") as i32; // 1033
const ITEM_COPPER_BOOTS: i32 = registry_id(mc_registry::ITEMS, "minecraft:copper_boots") as i32; // 1075
const ITEM_COPPER_CHESTPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:copper_chestplate") as i32; // 1073
const ITEM_COPPER_HELMET: i32 = registry_id(mc_registry::ITEMS, "minecraft:copper_helmet") as i32; // 1072
const ITEM_COPPER_HOE: i32 = registry_id(mc_registry::ITEMS, "minecraft:copper_hoe") as i32; // 1034
const ITEM_COPPER_HORSE_ARMOR: i32 = registry_id(mc_registry::ITEMS, "minecraft:copper_horse_armor") as i32; // 1406
const ITEM_COPPER_INGOT: i32 = registry_id(mc_registry::ITEMS, "minecraft:copper_ingot") as i32; // 1020
const ITEM_COPPER_LEGGINGS: i32 = registry_id(mc_registry::ITEMS, "minecraft:copper_leggings") as i32; // 1074
const ITEM_COPPER_NAUTILUS_ARMOR: i32 = registry_id(mc_registry::ITEMS, "minecraft:copper_nautilus_armor") as i32; // 1489
const ITEM_COPPER_NUGGET: i32 = registry_id(mc_registry::ITEMS, "minecraft:copper_nugget") as i32; // 1457
const ITEM_COPPER_ORE: i32 = registry_id(mc_registry::ITEMS, "minecraft:copper_ore") as i32; // 97
const ITEM_COPPER_PICKAXE: i32 = registry_id(mc_registry::ITEMS, "minecraft:copper_pickaxe") as i32; // 1032
const ITEM_COPPER_SHOVEL: i32 = registry_id(mc_registry::ITEMS, "minecraft:copper_shovel") as i32; // 1031
const ITEM_COPPER_SPEAR: i32 = registry_id(mc_registry::ITEMS, "minecraft:copper_spear") as i32; // 1449
const ITEM_COPPER_SWORD: i32 = registry_id(mc_registry::ITEMS, "minecraft:copper_sword") as i32; // 1030
const ITEM_CRACKED_DEEPSLATE_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:cracked_deepslate_bricks") as i32; // 456
const ITEM_CRACKED_DEEPSLATE_TILES: i32 = registry_id(mc_registry::ITEMS, "minecraft:cracked_deepslate_tiles") as i32; // 458
const ITEM_CRACKED_NETHER_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:cracked_nether_bricks") as i32; // 499
const ITEM_CRACKED_POLISHED_BLACKSTONE_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:cracked_polished_blackstone_bricks") as i32; // 1548
const ITEM_CRACKED_STONE_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:cracked_stone_bricks") as i32; // 451
const ITEM_CYAN_GLAZED_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:cyan_glazed_terracotta") as i32; // 682
const ITEM_CYAN_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:cyan_terracotta") as i32; // 570
const ITEM_DARK_OAK_LEAVES: i32 = registry_id(mc_registry::ITEMS, "minecraft:dark_oak_leaves") as i32; // 221
const ITEM_DARK_OAK_LOG: i32 = registry_id(mc_registry::ITEMS, "minecraft:dark_oak_log") as i32; // 170
const ITEM_DARK_OAK_WOOD: i32 = registry_id(mc_registry::ITEMS, "minecraft:dark_oak_wood") as i32; // 210
const ITEM_DEEPSLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:deepslate") as i32; // 8
const ITEM_DEEPSLATE_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:deepslate_bricks") as i32; // 455
const ITEM_DEEPSLATE_COAL_ORE: i32 = registry_id(mc_registry::ITEMS, "minecraft:deepslate_coal_ore") as i32; // 94
const ITEM_DEEPSLATE_COPPER_ORE: i32 = registry_id(mc_registry::ITEMS, "minecraft:deepslate_copper_ore") as i32; // 98
const ITEM_DEEPSLATE_DIAMOND_ORE: i32 = registry_id(mc_registry::ITEMS, "minecraft:deepslate_diamond_ore") as i32; // 108
const ITEM_DEEPSLATE_EMERALD_ORE: i32 = registry_id(mc_registry::ITEMS, "minecraft:deepslate_emerald_ore") as i32; // 104
const ITEM_DEEPSLATE_GOLD_ORE: i32 = registry_id(mc_registry::ITEMS, "minecraft:deepslate_gold_ore") as i32; // 100
const ITEM_DEEPSLATE_IRON_ORE: i32 = registry_id(mc_registry::ITEMS, "minecraft:deepslate_iron_ore") as i32; // 96
const ITEM_DEEPSLATE_LAPIS_ORE: i32 = registry_id(mc_registry::ITEMS, "minecraft:deepslate_lapis_ore") as i32; // 106
const ITEM_DEEPSLATE_REDSTONE_ORE: i32 = registry_id(mc_registry::ITEMS, "minecraft:deepslate_redstone_ore") as i32; // 102
const ITEM_DEEPSLATE_TILES: i32 = registry_id(mc_registry::ITEMS, "minecraft:deepslate_tiles") as i32; // 457
const ITEM_DIAMOND: i32 = registry_id(mc_registry::ITEMS, "minecraft:diamond") as i32; // 1012
const ITEM_DIAMOND_ORE: i32 = registry_id(mc_registry::ITEMS, "minecraft:diamond_ore") as i32; // 107
const ITEM_DRIED_KELP: i32 = registry_id(mc_registry::ITEMS, "minecraft:dried_kelp") as i32; // 1257
const ITEM_EMERALD: i32 = registry_id(mc_registry::ITEMS, "minecraft:emerald") as i32; // 1013
const ITEM_EMERALD_ORE: i32 = registry_id(mc_registry::ITEMS, "minecraft:emerald_ore") as i32; // 103
const ITEM_FLOWERING_AZALEA_LEAVES: i32 = registry_id(mc_registry::ITEMS, "minecraft:flowering_azalea_leaves") as i32; // 228
const ITEM_GLASS: i32 = registry_id(mc_registry::ITEMS, "minecraft:glass") as i32; // 231
const ITEM_GOLD_INGOT: i32 = registry_id(mc_registry::ITEMS, "minecraft:gold_ingot") as i32; // 1022
const ITEM_GOLD_NUGGET: i32 = registry_id(mc_registry::ITEMS, "minecraft:gold_nugget") as i32; // 1268
const ITEM_GOLD_ORE: i32 = registry_id(mc_registry::ITEMS, "minecraft:gold_ore") as i32; // 99
const ITEM_GOLDEN_AXE: i32 = registry_id(mc_registry::ITEMS, "minecraft:golden_axe") as i32; // 1043
const ITEM_GOLDEN_BOOTS: i32 = registry_id(mc_registry::ITEMS, "minecraft:golden_boots") as i32; // 1091
const ITEM_GOLDEN_CHESTPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:golden_chestplate") as i32; // 1089
const ITEM_GOLDEN_HELMET: i32 = registry_id(mc_registry::ITEMS, "minecraft:golden_helmet") as i32; // 1088
const ITEM_GOLDEN_HOE: i32 = registry_id(mc_registry::ITEMS, "minecraft:golden_hoe") as i32; // 1044
const ITEM_GOLDEN_HORSE_ARMOR: i32 = registry_id(mc_registry::ITEMS, "minecraft:golden_horse_armor") as i32; // 1408
const ITEM_GOLDEN_LEGGINGS: i32 = registry_id(mc_registry::ITEMS, "minecraft:golden_leggings") as i32; // 1090
const ITEM_GOLDEN_NAUTILUS_ARMOR: i32 = registry_id(mc_registry::ITEMS, "minecraft:golden_nautilus_armor") as i32; // 1486
const ITEM_GOLDEN_PICKAXE: i32 = registry_id(mc_registry::ITEMS, "minecraft:golden_pickaxe") as i32; // 1042
const ITEM_GOLDEN_SHOVEL: i32 = registry_id(mc_registry::ITEMS, "minecraft:golden_shovel") as i32; // 1041
const ITEM_GOLDEN_SPEAR: i32 = registry_id(mc_registry::ITEMS, "minecraft:golden_spear") as i32; // 1451
const ITEM_GOLDEN_SWORD: i32 = registry_id(mc_registry::ITEMS, "minecraft:golden_sword") as i32; // 1040
const ITEM_GRAY_GLAZED_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:gray_glazed_terracotta") as i32; // 680
const ITEM_GRAY_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:gray_terracotta") as i32; // 568
const ITEM_GREEN_DYE: i32 = registry_id(mc_registry::ITEMS, "minecraft:green_dye") as i32; // 1212
const ITEM_GREEN_GLAZED_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:green_glazed_terracotta") as i32; // 686
const ITEM_GREEN_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:green_terracotta") as i32; // 574
const ITEM_IRON_AXE: i32 = registry_id(mc_registry::ITEMS, "minecraft:iron_axe") as i32; // 1048
const ITEM_IRON_BOOTS: i32 = registry_id(mc_registry::ITEMS, "minecraft:iron_boots") as i32; // 1083
const ITEM_IRON_CHESTPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:iron_chestplate") as i32; // 1081
const ITEM_IRON_HELMET: i32 = registry_id(mc_registry::ITEMS, "minecraft:iron_helmet") as i32; // 1080
const ITEM_IRON_HOE: i32 = registry_id(mc_registry::ITEMS, "minecraft:iron_hoe") as i32; // 1049
const ITEM_IRON_HORSE_ARMOR: i32 = registry_id(mc_registry::ITEMS, "minecraft:iron_horse_armor") as i32; // 1407
const ITEM_IRON_INGOT: i32 = registry_id(mc_registry::ITEMS, "minecraft:iron_ingot") as i32; // 1018
const ITEM_IRON_LEGGINGS: i32 = registry_id(mc_registry::ITEMS, "minecraft:iron_leggings") as i32; // 1082
const ITEM_IRON_NAUTILUS_ARMOR: i32 = registry_id(mc_registry::ITEMS, "minecraft:iron_nautilus_armor") as i32; // 1485
const ITEM_IRON_NUGGET: i32 = registry_id(mc_registry::ITEMS, "minecraft:iron_nugget") as i32; // 1456
const ITEM_IRON_ORE: i32 = registry_id(mc_registry::ITEMS, "minecraft:iron_ore") as i32; // 95
const ITEM_IRON_PICKAXE: i32 = registry_id(mc_registry::ITEMS, "minecraft:iron_pickaxe") as i32; // 1047
const ITEM_IRON_SHOVEL: i32 = registry_id(mc_registry::ITEMS, "minecraft:iron_shovel") as i32; // 1046
const ITEM_IRON_SPEAR: i32 = registry_id(mc_registry::ITEMS, "minecraft:iron_spear") as i32; // 1450
const ITEM_IRON_SWORD: i32 = registry_id(mc_registry::ITEMS, "minecraft:iron_sword") as i32; // 1045
const ITEM_JUNGLE_LEAVES: i32 = registry_id(mc_registry::ITEMS, "minecraft:jungle_leaves") as i32; // 218
const ITEM_JUNGLE_LOG: i32 = registry_id(mc_registry::ITEMS, "minecraft:jungle_log") as i32; // 166
const ITEM_JUNGLE_WOOD: i32 = registry_id(mc_registry::ITEMS, "minecraft:jungle_wood") as i32; // 206
const ITEM_KELP: i32 = registry_id(mc_registry::ITEMS, "minecraft:kelp") as i32; // 328
const ITEM_LAPIS_LAZULI: i32 = registry_id(mc_registry::ITEMS, "minecraft:lapis_lazuli") as i32; // 1014
const ITEM_LAPIS_ORE: i32 = registry_id(mc_registry::ITEMS, "minecraft:lapis_ore") as i32; // 105
const ITEM_LEAF_LITTER: i32 = registry_id(mc_registry::ITEMS, "minecraft:leaf_litter") as i32; // 331
const ITEM_LIGHT_BLUE_GLAZED_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:light_blue_glazed_terracotta") as i32; // 676
const ITEM_LIGHT_BLUE_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:light_blue_terracotta") as i32; // 564
const ITEM_LIGHT_GRAY_GLAZED_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:light_gray_glazed_terracotta") as i32; // 681
const ITEM_LIGHT_GRAY_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:light_gray_terracotta") as i32; // 569
const ITEM_LIME_DYE: i32 = registry_id(mc_registry::ITEMS, "minecraft:lime_dye") as i32; // 1204
const ITEM_LIME_GLAZED_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:lime_glazed_terracotta") as i32; // 678
const ITEM_LIME_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:lime_terracotta") as i32; // 566
const ITEM_MAGENTA_GLAZED_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:magenta_glazed_terracotta") as i32; // 675
const ITEM_MAGENTA_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:magenta_terracotta") as i32; // 563
const ITEM_MANGROVE_LEAVES: i32 = registry_id(mc_registry::ITEMS, "minecraft:mangrove_leaves") as i32; // 223
const ITEM_MANGROVE_LOG: i32 = registry_id(mc_registry::ITEMS, "minecraft:mangrove_log") as i32; // 171
const ITEM_MANGROVE_WOOD: i32 = registry_id(mc_registry::ITEMS, "minecraft:mangrove_wood") as i32; // 211
const ITEM_MUTTON: i32 = registry_id(mc_registry::ITEMS, "minecraft:mutton") as i32; // 1415
const ITEM_NETHER_BRICK: i32 = registry_id(mc_registry::ITEMS, "minecraft:nether_brick") as i32; // 1396
const ITEM_NETHER_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:nether_bricks") as i32; // 498
const ITEM_NETHER_GOLD_ORE: i32 = registry_id(mc_registry::ITEMS, "minecraft:nether_gold_ore") as i32; // 109
const ITEM_NETHER_QUARTZ_ORE: i32 = registry_id(mc_registry::ITEMS, "minecraft:nether_quartz_ore") as i32; // 110
const ITEM_NETHERITE_SCRAP: i32 = registry_id(mc_registry::ITEMS, "minecraft:netherite_scrap") as i32; // 1024
const ITEM_NETHERRACK: i32 = registry_id(mc_registry::ITEMS, "minecraft:netherrack") as i32; // 433
const ITEM_OAK_LEAVES: i32 = registry_id(mc_registry::ITEMS, "minecraft:oak_leaves") as i32; // 215
const ITEM_OAK_LOG: i32 = registry_id(mc_registry::ITEMS, "minecraft:oak_log") as i32; // 163
const ITEM_OAK_WOOD: i32 = registry_id(mc_registry::ITEMS, "minecraft:oak_wood") as i32; // 203
const ITEM_ORANGE_GLAZED_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:orange_glazed_terracotta") as i32; // 674
const ITEM_ORANGE_POPLAR_LEAVES: i32 = registry_id(mc_registry::ITEMS, "minecraft:orange_poplar_leaves") as i32; // 225
const ITEM_ORANGE_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:orange_terracotta") as i32; // 562
const ITEM_PALE_OAK_LEAVES: i32 = registry_id(mc_registry::ITEMS, "minecraft:pale_oak_leaves") as i32; // 222
const ITEM_PALE_OAK_LOG: i32 = registry_id(mc_registry::ITEMS, "minecraft:pale_oak_log") as i32; // 169
const ITEM_PALE_OAK_WOOD: i32 = registry_id(mc_registry::ITEMS, "minecraft:pale_oak_wood") as i32; // 209
const ITEM_PINK_GLAZED_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:pink_glazed_terracotta") as i32; // 679
const ITEM_PINK_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:pink_terracotta") as i32; // 567
const ITEM_POLISHED_BLACKSTONE_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_blackstone_bricks") as i32; // 1545
const ITEM_POPLAR_LOG: i32 = registry_id(mc_registry::ITEMS, "minecraft:poplar_log") as i32; // 172
const ITEM_POPLAR_WOOD: i32 = registry_id(mc_registry::ITEMS, "minecraft:poplar_wood") as i32; // 212
const ITEM_POPPED_CHORUS_FRUIT: i32 = registry_id(mc_registry::ITEMS, "minecraft:popped_chorus_fruit") as i32; // 1435
const ITEM_PORKCHOP: i32 = registry_id(mc_registry::ITEMS, "minecraft:porkchop") as i32; // 1097
const ITEM_POTATO: i32 = registry_id(mc_registry::ITEMS, "minecraft:potato") as i32; // 1379
const ITEM_PURPLE_GLAZED_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:purple_glazed_terracotta") as i32; // 683
const ITEM_PURPLE_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:purple_terracotta") as i32; // 571
const ITEM_QUARTZ: i32 = registry_id(mc_registry::ITEMS, "minecraft:quartz") as i32; // 1015
const ITEM_QUARTZ_BLOCK: i32 = registry_id(mc_registry::ITEMS, "minecraft:quartz_block") as i32; // 557
const ITEM_RABBIT: i32 = registry_id(mc_registry::ITEMS, "minecraft:rabbit") as i32; // 1400
const ITEM_RAW_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:raw_copper") as i32; // 1019
const ITEM_RAW_GOLD: i32 = registry_id(mc_registry::ITEMS, "minecraft:raw_gold") as i32; // 1021
const ITEM_RAW_IRON: i32 = registry_id(mc_registry::ITEMS, "minecraft:raw_iron") as i32; // 1017
const ITEM_RED_GLAZED_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:red_glazed_terracotta") as i32; // 687
const ITEM_RED_POPLAR_LEAVES: i32 = registry_id(mc_registry::ITEMS, "minecraft:red_poplar_leaves") as i32; // 224
const ITEM_RED_SAND: i32 = registry_id(mc_registry::ITEMS, "minecraft:red_sand") as i32; // 91
const ITEM_RED_SANDSTONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:red_sandstone") as i32; // 644
const ITEM_RED_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:red_terracotta") as i32; // 575
const ITEM_REDSTONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:redstone") as i32; // 824
const ITEM_REDSTONE_ORE: i32 = registry_id(mc_registry::ITEMS, "minecraft:redstone_ore") as i32; // 101
const ITEM_RESIN_BRICK: i32 = registry_id(mc_registry::ITEMS, "minecraft:resin_brick") as i32; // 1397
const ITEM_RESIN_CLUMP: i32 = registry_id(mc_registry::ITEMS, "minecraft:resin_clump") as i32; // 486
const ITEM_SALMON: i32 = registry_id(mc_registry::ITEMS, "minecraft:salmon") as i32; // 1191
const ITEM_SAND: i32 = registry_id(mc_registry::ITEMS, "minecraft:sand") as i32; // 88
const ITEM_SANDSTONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:sandstone") as i32; // 234
const ITEM_SEA_PICKLE: i32 = registry_id(mc_registry::ITEMS, "minecraft:sea_pickle") as i32; // 249
const ITEM_SMOOTH_BASALT: i32 = registry_id(mc_registry::ITEMS, "minecraft:smooth_basalt") as i32; // 438
const ITEM_SMOOTH_QUARTZ: i32 = registry_id(mc_registry::ITEMS, "minecraft:smooth_quartz") as i32; // 372
const ITEM_SMOOTH_RED_SANDSTONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:smooth_red_sandstone") as i32; // 373
const ITEM_SMOOTH_SANDSTONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:smooth_sandstone") as i32; // 374
const ITEM_SMOOTH_STONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:smooth_stone") as i32; // 375
const ITEM_SPONGE: i32 = registry_id(mc_registry::ITEMS, "minecraft:sponge") as i32; // 229
const ITEM_SPRUCE_LEAVES: i32 = registry_id(mc_registry::ITEMS, "minecraft:spruce_leaves") as i32; // 216
const ITEM_SPRUCE_LOG: i32 = registry_id(mc_registry::ITEMS, "minecraft:spruce_log") as i32; // 164
const ITEM_SPRUCE_WOOD: i32 = registry_id(mc_registry::ITEMS, "minecraft:spruce_wood") as i32; // 204
const ITEM_STONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:stone") as i32; // 1
const ITEM_STONE_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:stone_bricks") as i32; // 449
const ITEM_STRIPPED_ACACIA_LOG: i32 = registry_id(mc_registry::ITEMS, "minecraft:stripped_acacia_log") as i32; // 182
const ITEM_STRIPPED_ACACIA_WOOD: i32 = registry_id(mc_registry::ITEMS, "minecraft:stripped_acacia_wood") as i32; // 194
const ITEM_STRIPPED_BIRCH_LOG: i32 = registry_id(mc_registry::ITEMS, "minecraft:stripped_birch_log") as i32; // 180
const ITEM_STRIPPED_BIRCH_WOOD: i32 = registry_id(mc_registry::ITEMS, "minecraft:stripped_birch_wood") as i32; // 192
const ITEM_STRIPPED_CHERRY_LOG: i32 = registry_id(mc_registry::ITEMS, "minecraft:stripped_cherry_log") as i32; // 183
const ITEM_STRIPPED_CHERRY_WOOD: i32 = registry_id(mc_registry::ITEMS, "minecraft:stripped_cherry_wood") as i32; // 195
const ITEM_STRIPPED_DARK_OAK_LOG: i32 = registry_id(mc_registry::ITEMS, "minecraft:stripped_dark_oak_log") as i32; // 184
const ITEM_STRIPPED_DARK_OAK_WOOD: i32 = registry_id(mc_registry::ITEMS, "minecraft:stripped_dark_oak_wood") as i32; // 196
const ITEM_STRIPPED_JUNGLE_LOG: i32 = registry_id(mc_registry::ITEMS, "minecraft:stripped_jungle_log") as i32; // 181
const ITEM_STRIPPED_JUNGLE_WOOD: i32 = registry_id(mc_registry::ITEMS, "minecraft:stripped_jungle_wood") as i32; // 193
const ITEM_STRIPPED_MANGROVE_LOG: i32 = registry_id(mc_registry::ITEMS, "minecraft:stripped_mangrove_log") as i32; // 186
const ITEM_STRIPPED_MANGROVE_WOOD: i32 = registry_id(mc_registry::ITEMS, "minecraft:stripped_mangrove_wood") as i32; // 198
const ITEM_STRIPPED_OAK_LOG: i32 = registry_id(mc_registry::ITEMS, "minecraft:stripped_oak_log") as i32; // 178
const ITEM_STRIPPED_OAK_WOOD: i32 = registry_id(mc_registry::ITEMS, "minecraft:stripped_oak_wood") as i32; // 190
const ITEM_STRIPPED_PALE_OAK_LOG: i32 = registry_id(mc_registry::ITEMS, "minecraft:stripped_pale_oak_log") as i32; // 185
const ITEM_STRIPPED_PALE_OAK_WOOD: i32 = registry_id(mc_registry::ITEMS, "minecraft:stripped_pale_oak_wood") as i32; // 197
const ITEM_STRIPPED_POPLAR_LOG: i32 = registry_id(mc_registry::ITEMS, "minecraft:stripped_poplar_log") as i32; // 187
const ITEM_STRIPPED_POPLAR_WOOD: i32 = registry_id(mc_registry::ITEMS, "minecraft:stripped_poplar_wood") as i32; // 199
const ITEM_STRIPPED_SPRUCE_LOG: i32 = registry_id(mc_registry::ITEMS, "minecraft:stripped_spruce_log") as i32; // 179
const ITEM_STRIPPED_SPRUCE_WOOD: i32 = registry_id(mc_registry::ITEMS, "minecraft:stripped_spruce_wood") as i32; // 191
const ITEM_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:terracotta") as i32; // 596
const ITEM_WET_SPONGE: i32 = registry_id(mc_registry::ITEMS, "minecraft:wet_sponge") as i32; // 230
const ITEM_WHITE_GLAZED_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:white_glazed_terracotta") as i32; // 673
const ITEM_WHITE_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:white_terracotta") as i32; // 561
const ITEM_YELLOW_GLAZED_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:yellow_glazed_terracotta") as i32; // 677
const ITEM_YELLOW_POPLAR_LEAVES: i32 = registry_id(mc_registry::ITEMS, "minecraft:yellow_poplar_leaves") as i32; // 226
const ITEM_YELLOW_TERRACOTTA: i32 = registry_id(mc_registry::ITEMS, "minecraft:yellow_terracotta") as i32; // 565
// === GEN-CONSTS-END ===

/// 炉子配方行：输入物品 -> 产物/数量/烧制 ticks/经验。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CookRecipe {
    pub input: i32,
    pub output: i32,
    pub count: i32,
    pub time: i32,
    pub xp: f32,
    pub name: &'static str,
}

// === GEN-TABLE-SMELTING-START === (scripts/gen_furnace.py 生成；勿手改)
pub const SMELTING: &[CookRecipe] = &[
    CookRecipe { input: ITEM_POTATO, output: ITEM_BAKED_POTATO, count: 1, time: 200, xp: 0.35, name: "baked_potato" },
    CookRecipe { input: ITEM_BLACK_TERRACOTTA, output: ITEM_BLACK_GLAZED_TERRACOTTA, count: 1, time: 200, xp: 0.1, name: "black_glazed_terracotta" },
    CookRecipe { input: ITEM_BLUE_TERRACOTTA, output: ITEM_BLUE_GLAZED_TERRACOTTA, count: 1, time: 200, xp: 0.1, name: "blue_glazed_terracotta" },
    CookRecipe { input: ITEM_CLAY_BALL, output: ITEM_BRICK, count: 1, time: 200, xp: 0.3, name: "brick" },
    CookRecipe { input: ITEM_BROWN_TERRACOTTA, output: ITEM_BROWN_GLAZED_TERRACOTTA, count: 1, time: 200, xp: 0.1, name: "brown_glazed_terracotta" },
    CookRecipe { input: ITEM_ACACIA_LOG, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_ACACIA_WOOD, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_BIRCH_LOG, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_BIRCH_WOOD, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_CHERRY_LOG, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_CHERRY_WOOD, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_DARK_OAK_LOG, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_DARK_OAK_WOOD, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_JUNGLE_LOG, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_JUNGLE_WOOD, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_MANGROVE_LOG, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_MANGROVE_WOOD, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_OAK_LOG, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_OAK_WOOD, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_PALE_OAK_LOG, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_PALE_OAK_WOOD, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_POPLAR_LOG, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_POPLAR_WOOD, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_SPRUCE_LOG, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_SPRUCE_WOOD, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_STRIPPED_ACACIA_LOG, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_STRIPPED_ACACIA_WOOD, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_STRIPPED_BIRCH_LOG, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_STRIPPED_BIRCH_WOOD, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_STRIPPED_CHERRY_LOG, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_STRIPPED_CHERRY_WOOD, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_STRIPPED_DARK_OAK_LOG, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_STRIPPED_DARK_OAK_WOOD, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_STRIPPED_JUNGLE_LOG, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_STRIPPED_JUNGLE_WOOD, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_STRIPPED_MANGROVE_LOG, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_STRIPPED_MANGROVE_WOOD, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_STRIPPED_OAK_LOG, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_STRIPPED_OAK_WOOD, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_STRIPPED_PALE_OAK_LOG, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_STRIPPED_PALE_OAK_WOOD, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_STRIPPED_POPLAR_LOG, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_STRIPPED_POPLAR_WOOD, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_STRIPPED_SPRUCE_LOG, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_STRIPPED_SPRUCE_WOOD, output: ITEM_CHARCOAL, count: 1, time: 200, xp: 0.15, name: "charcoal" },
    CookRecipe { input: ITEM_COAL_ORE, output: ITEM_COAL, count: 1, time: 200, xp: 0.1, name: "coal_from_smelting_coal_ore" },
    CookRecipe { input: ITEM_DEEPSLATE_COAL_ORE, output: ITEM_COAL, count: 1, time: 200, xp: 0.1, name: "coal_from_smelting_deepslate_coal_ore" },
    CookRecipe { input: ITEM_BEEF, output: ITEM_COOKED_BEEF, count: 1, time: 200, xp: 0.35, name: "cooked_beef" },
    CookRecipe { input: ITEM_CHICKEN, output: ITEM_COOKED_CHICKEN, count: 1, time: 200, xp: 0.35, name: "cooked_chicken" },
    CookRecipe { input: ITEM_COD, output: ITEM_COOKED_COD, count: 1, time: 200, xp: 0.35, name: "cooked_cod" },
    CookRecipe { input: ITEM_MUTTON, output: ITEM_COOKED_MUTTON, count: 1, time: 200, xp: 0.35, name: "cooked_mutton" },
    CookRecipe { input: ITEM_PORKCHOP, output: ITEM_COOKED_PORKCHOP, count: 1, time: 200, xp: 0.35, name: "cooked_porkchop" },
    CookRecipe { input: ITEM_RABBIT, output: ITEM_COOKED_RABBIT, count: 1, time: 200, xp: 0.35, name: "cooked_rabbit" },
    CookRecipe { input: ITEM_SALMON, output: ITEM_COOKED_SALMON, count: 1, time: 200, xp: 0.35, name: "cooked_salmon" },
    CookRecipe { input: ITEM_COPPER_ORE, output: ITEM_COPPER_INGOT, count: 1, time: 200, xp: 0.7, name: "copper_ingot_from_smelting_copper_ore" },
    CookRecipe { input: ITEM_DEEPSLATE_COPPER_ORE, output: ITEM_COPPER_INGOT, count: 1, time: 200, xp: 0.7, name: "copper_ingot_from_smelting_deepslate_copper_ore" },
    CookRecipe { input: ITEM_RAW_COPPER, output: ITEM_COPPER_INGOT, count: 1, time: 200, xp: 0.7, name: "copper_ingot_from_smelting_raw_copper" },
    CookRecipe { input: ITEM_COPPER_AXE, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_smelting" },
    CookRecipe { input: ITEM_COPPER_BOOTS, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_smelting" },
    CookRecipe { input: ITEM_COPPER_CHESTPLATE, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_smelting" },
    CookRecipe { input: ITEM_COPPER_HELMET, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_smelting" },
    CookRecipe { input: ITEM_COPPER_HOE, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_smelting" },
    CookRecipe { input: ITEM_COPPER_HORSE_ARMOR, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_smelting" },
    CookRecipe { input: ITEM_COPPER_LEGGINGS, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_smelting" },
    CookRecipe { input: ITEM_COPPER_NAUTILUS_ARMOR, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_smelting" },
    CookRecipe { input: ITEM_COPPER_PICKAXE, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_smelting" },
    CookRecipe { input: ITEM_COPPER_SHOVEL, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_smelting" },
    CookRecipe { input: ITEM_COPPER_SPEAR, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_smelting" },
    CookRecipe { input: ITEM_COPPER_SWORD, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_smelting" },
    CookRecipe { input: ITEM_DEEPSLATE_BRICKS, output: ITEM_CRACKED_DEEPSLATE_BRICKS, count: 1, time: 200, xp: 0.1, name: "cracked_deepslate_bricks" },
    CookRecipe { input: ITEM_DEEPSLATE_TILES, output: ITEM_CRACKED_DEEPSLATE_TILES, count: 1, time: 200, xp: 0.1, name: "cracked_deepslate_tiles" },
    CookRecipe { input: ITEM_NETHER_BRICKS, output: ITEM_CRACKED_NETHER_BRICKS, count: 1, time: 200, xp: 0.1, name: "cracked_nether_bricks" },
    CookRecipe { input: ITEM_POLISHED_BLACKSTONE_BRICKS, output: ITEM_CRACKED_POLISHED_BLACKSTONE_BRICKS, count: 1, time: 200, xp: 0.1, name: "cracked_polished_blackstone_bricks" },
    CookRecipe { input: ITEM_STONE_BRICKS, output: ITEM_CRACKED_STONE_BRICKS, count: 1, time: 200, xp: 0.1, name: "cracked_stone_bricks" },
    CookRecipe { input: ITEM_CYAN_TERRACOTTA, output: ITEM_CYAN_GLAZED_TERRACOTTA, count: 1, time: 200, xp: 0.1, name: "cyan_glazed_terracotta" },
    CookRecipe { input: ITEM_COBBLED_DEEPSLATE, output: ITEM_DEEPSLATE, count: 1, time: 200, xp: 0.1, name: "deepslate" },
    CookRecipe { input: ITEM_DEEPSLATE_DIAMOND_ORE, output: ITEM_DIAMOND, count: 1, time: 200, xp: 1.0, name: "diamond_from_smelting_deepslate_diamond_ore" },
    CookRecipe { input: ITEM_DIAMOND_ORE, output: ITEM_DIAMOND, count: 1, time: 200, xp: 1.0, name: "diamond_from_smelting_diamond_ore" },
    CookRecipe { input: ITEM_KELP, output: ITEM_DRIED_KELP, count: 1, time: 200, xp: 0.1, name: "dried_kelp_from_smelting" },
    CookRecipe { input: ITEM_DEEPSLATE_EMERALD_ORE, output: ITEM_EMERALD, count: 1, time: 200, xp: 1.0, name: "emerald_from_smelting_deepslate_emerald_ore" },
    CookRecipe { input: ITEM_EMERALD_ORE, output: ITEM_EMERALD, count: 1, time: 200, xp: 1.0, name: "emerald_from_smelting_emerald_ore" },
    CookRecipe { input: ITEM_RED_SAND, output: ITEM_GLASS, count: 1, time: 200, xp: 0.1, name: "glass" },
    CookRecipe { input: ITEM_SAND, output: ITEM_GLASS, count: 1, time: 200, xp: 0.1, name: "glass" },
    CookRecipe { input: ITEM_DEEPSLATE_GOLD_ORE, output: ITEM_GOLD_INGOT, count: 1, time: 200, xp: 1.0, name: "gold_ingot_from_smelting_deepslate_gold_ore" },
    CookRecipe { input: ITEM_GOLD_ORE, output: ITEM_GOLD_INGOT, count: 1, time: 200, xp: 1.0, name: "gold_ingot_from_smelting_gold_ore" },
    CookRecipe { input: ITEM_NETHER_GOLD_ORE, output: ITEM_GOLD_INGOT, count: 1, time: 200, xp: 1.0, name: "gold_ingot_from_smelting_nether_gold_ore" },
    CookRecipe { input: ITEM_RAW_GOLD, output: ITEM_GOLD_INGOT, count: 1, time: 200, xp: 1.0, name: "gold_ingot_from_smelting_raw_gold" },
    CookRecipe { input: ITEM_GOLDEN_AXE, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_smelting" },
    CookRecipe { input: ITEM_GOLDEN_BOOTS, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_smelting" },
    CookRecipe { input: ITEM_GOLDEN_CHESTPLATE, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_smelting" },
    CookRecipe { input: ITEM_GOLDEN_HELMET, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_smelting" },
    CookRecipe { input: ITEM_GOLDEN_HOE, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_smelting" },
    CookRecipe { input: ITEM_GOLDEN_HORSE_ARMOR, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_smelting" },
    CookRecipe { input: ITEM_GOLDEN_LEGGINGS, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_smelting" },
    CookRecipe { input: ITEM_GOLDEN_NAUTILUS_ARMOR, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_smelting" },
    CookRecipe { input: ITEM_GOLDEN_PICKAXE, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_smelting" },
    CookRecipe { input: ITEM_GOLDEN_SHOVEL, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_smelting" },
    CookRecipe { input: ITEM_GOLDEN_SPEAR, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_smelting" },
    CookRecipe { input: ITEM_GOLDEN_SWORD, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_smelting" },
    CookRecipe { input: ITEM_GRAY_TERRACOTTA, output: ITEM_GRAY_GLAZED_TERRACOTTA, count: 1, time: 200, xp: 0.1, name: "gray_glazed_terracotta" },
    CookRecipe { input: ITEM_CACTUS, output: ITEM_GREEN_DYE, count: 1, time: 200, xp: 1.0, name: "green_dye" },
    CookRecipe { input: ITEM_GREEN_TERRACOTTA, output: ITEM_GREEN_GLAZED_TERRACOTTA, count: 1, time: 200, xp: 0.1, name: "green_glazed_terracotta" },
    CookRecipe { input: ITEM_DEEPSLATE_IRON_ORE, output: ITEM_IRON_INGOT, count: 1, time: 200, xp: 0.7, name: "iron_ingot_from_smelting_deepslate_iron_ore" },
    CookRecipe { input: ITEM_IRON_ORE, output: ITEM_IRON_INGOT, count: 1, time: 200, xp: 0.7, name: "iron_ingot_from_smelting_iron_ore" },
    CookRecipe { input: ITEM_RAW_IRON, output: ITEM_IRON_INGOT, count: 1, time: 200, xp: 0.7, name: "iron_ingot_from_smelting_raw_iron" },
    CookRecipe { input: ITEM_CHAINMAIL_BOOTS, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_smelting" },
    CookRecipe { input: ITEM_CHAINMAIL_CHESTPLATE, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_smelting" },
    CookRecipe { input: ITEM_CHAINMAIL_HELMET, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_smelting" },
    CookRecipe { input: ITEM_CHAINMAIL_LEGGINGS, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_smelting" },
    CookRecipe { input: ITEM_IRON_AXE, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_smelting" },
    CookRecipe { input: ITEM_IRON_BOOTS, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_smelting" },
    CookRecipe { input: ITEM_IRON_CHESTPLATE, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_smelting" },
    CookRecipe { input: ITEM_IRON_HELMET, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_smelting" },
    CookRecipe { input: ITEM_IRON_HOE, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_smelting" },
    CookRecipe { input: ITEM_IRON_HORSE_ARMOR, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_smelting" },
    CookRecipe { input: ITEM_IRON_LEGGINGS, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_smelting" },
    CookRecipe { input: ITEM_IRON_NAUTILUS_ARMOR, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_smelting" },
    CookRecipe { input: ITEM_IRON_PICKAXE, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_smelting" },
    CookRecipe { input: ITEM_IRON_SHOVEL, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_smelting" },
    CookRecipe { input: ITEM_IRON_SPEAR, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_smelting" },
    CookRecipe { input: ITEM_IRON_SWORD, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_smelting" },
    CookRecipe { input: ITEM_DEEPSLATE_LAPIS_ORE, output: ITEM_LAPIS_LAZULI, count: 1, time: 200, xp: 0.2, name: "lapis_lazuli_from_smelting_deepslate_lapis_ore" },
    CookRecipe { input: ITEM_LAPIS_ORE, output: ITEM_LAPIS_LAZULI, count: 1, time: 200, xp: 0.2, name: "lapis_lazuli_from_smelting_lapis_ore" },
    CookRecipe { input: ITEM_ACACIA_LEAVES, output: ITEM_LEAF_LITTER, count: 1, time: 200, xp: 0.1, name: "leaf_litter" },
    CookRecipe { input: ITEM_AZALEA_LEAVES, output: ITEM_LEAF_LITTER, count: 1, time: 200, xp: 0.1, name: "leaf_litter" },
    CookRecipe { input: ITEM_BIRCH_LEAVES, output: ITEM_LEAF_LITTER, count: 1, time: 200, xp: 0.1, name: "leaf_litter" },
    CookRecipe { input: ITEM_CHERRY_LEAVES, output: ITEM_LEAF_LITTER, count: 1, time: 200, xp: 0.1, name: "leaf_litter" },
    CookRecipe { input: ITEM_DARK_OAK_LEAVES, output: ITEM_LEAF_LITTER, count: 1, time: 200, xp: 0.1, name: "leaf_litter" },
    CookRecipe { input: ITEM_FLOWERING_AZALEA_LEAVES, output: ITEM_LEAF_LITTER, count: 1, time: 200, xp: 0.1, name: "leaf_litter" },
    CookRecipe { input: ITEM_JUNGLE_LEAVES, output: ITEM_LEAF_LITTER, count: 1, time: 200, xp: 0.1, name: "leaf_litter" },
    CookRecipe { input: ITEM_MANGROVE_LEAVES, output: ITEM_LEAF_LITTER, count: 1, time: 200, xp: 0.1, name: "leaf_litter" },
    CookRecipe { input: ITEM_OAK_LEAVES, output: ITEM_LEAF_LITTER, count: 1, time: 200, xp: 0.1, name: "leaf_litter" },
    CookRecipe { input: ITEM_ORANGE_POPLAR_LEAVES, output: ITEM_LEAF_LITTER, count: 1, time: 200, xp: 0.1, name: "leaf_litter" },
    CookRecipe { input: ITEM_PALE_OAK_LEAVES, output: ITEM_LEAF_LITTER, count: 1, time: 200, xp: 0.1, name: "leaf_litter" },
    CookRecipe { input: ITEM_RED_POPLAR_LEAVES, output: ITEM_LEAF_LITTER, count: 1, time: 200, xp: 0.1, name: "leaf_litter" },
    CookRecipe { input: ITEM_SPRUCE_LEAVES, output: ITEM_LEAF_LITTER, count: 1, time: 200, xp: 0.1, name: "leaf_litter" },
    CookRecipe { input: ITEM_YELLOW_POPLAR_LEAVES, output: ITEM_LEAF_LITTER, count: 1, time: 200, xp: 0.1, name: "leaf_litter" },
    CookRecipe { input: ITEM_LIGHT_BLUE_TERRACOTTA, output: ITEM_LIGHT_BLUE_GLAZED_TERRACOTTA, count: 1, time: 200, xp: 0.1, name: "light_blue_glazed_terracotta" },
    CookRecipe { input: ITEM_LIGHT_GRAY_TERRACOTTA, output: ITEM_LIGHT_GRAY_GLAZED_TERRACOTTA, count: 1, time: 200, xp: 0.1, name: "light_gray_glazed_terracotta" },
    CookRecipe { input: ITEM_SEA_PICKLE, output: ITEM_LIME_DYE, count: 1, time: 200, xp: 0.1, name: "lime_dye_from_smelting" },
    CookRecipe { input: ITEM_LIME_TERRACOTTA, output: ITEM_LIME_GLAZED_TERRACOTTA, count: 1, time: 200, xp: 0.1, name: "lime_glazed_terracotta" },
    CookRecipe { input: ITEM_MAGENTA_TERRACOTTA, output: ITEM_MAGENTA_GLAZED_TERRACOTTA, count: 1, time: 200, xp: 0.1, name: "magenta_glazed_terracotta" },
    CookRecipe { input: ITEM_NETHERRACK, output: ITEM_NETHER_BRICK, count: 1, time: 200, xp: 0.1, name: "nether_brick" },
    CookRecipe { input: ITEM_ANCIENT_DEBRIS, output: ITEM_NETHERITE_SCRAP, count: 1, time: 200, xp: 2.0, name: "netherite_scrap" },
    CookRecipe { input: ITEM_ORANGE_TERRACOTTA, output: ITEM_ORANGE_GLAZED_TERRACOTTA, count: 1, time: 200, xp: 0.1, name: "orange_glazed_terracotta" },
    CookRecipe { input: ITEM_PINK_TERRACOTTA, output: ITEM_PINK_GLAZED_TERRACOTTA, count: 1, time: 200, xp: 0.1, name: "pink_glazed_terracotta" },
    CookRecipe { input: ITEM_CHORUS_FRUIT, output: ITEM_POPPED_CHORUS_FRUIT, count: 1, time: 200, xp: 0.1, name: "popped_chorus_fruit" },
    CookRecipe { input: ITEM_PURPLE_TERRACOTTA, output: ITEM_PURPLE_GLAZED_TERRACOTTA, count: 1, time: 200, xp: 0.1, name: "purple_glazed_terracotta" },
    CookRecipe { input: ITEM_NETHER_QUARTZ_ORE, output: ITEM_QUARTZ, count: 1, time: 200, xp: 0.2, name: "quartz" },
    CookRecipe { input: ITEM_RED_TERRACOTTA, output: ITEM_RED_GLAZED_TERRACOTTA, count: 1, time: 200, xp: 0.1, name: "red_glazed_terracotta" },
    CookRecipe { input: ITEM_DEEPSLATE_REDSTONE_ORE, output: ITEM_REDSTONE, count: 1, time: 200, xp: 0.7, name: "redstone_from_smelting_deepslate_redstone_ore" },
    CookRecipe { input: ITEM_REDSTONE_ORE, output: ITEM_REDSTONE, count: 1, time: 200, xp: 0.7, name: "redstone_from_smelting_redstone_ore" },
    CookRecipe { input: ITEM_RESIN_CLUMP, output: ITEM_RESIN_BRICK, count: 1, time: 200, xp: 0.1, name: "resin_brick" },
    CookRecipe { input: ITEM_BASALT, output: ITEM_SMOOTH_BASALT, count: 1, time: 200, xp: 0.1, name: "smooth_basalt" },
    CookRecipe { input: ITEM_QUARTZ_BLOCK, output: ITEM_SMOOTH_QUARTZ, count: 1, time: 200, xp: 0.1, name: "smooth_quartz" },
    CookRecipe { input: ITEM_RED_SANDSTONE, output: ITEM_SMOOTH_RED_SANDSTONE, count: 1, time: 200, xp: 0.1, name: "smooth_red_sandstone" },
    CookRecipe { input: ITEM_SANDSTONE, output: ITEM_SMOOTH_SANDSTONE, count: 1, time: 200, xp: 0.1, name: "smooth_sandstone" },
    CookRecipe { input: ITEM_STONE, output: ITEM_SMOOTH_STONE, count: 1, time: 200, xp: 0.1, name: "smooth_stone" },
    CookRecipe { input: ITEM_WET_SPONGE, output: ITEM_SPONGE, count: 1, time: 200, xp: 0.15, name: "sponge" },
    CookRecipe { input: ITEM_COBBLESTONE, output: ITEM_STONE, count: 1, time: 200, xp: 0.1, name: "stone" },
    CookRecipe { input: ITEM_CLAY, output: ITEM_TERRACOTTA, count: 1, time: 200, xp: 0.35, name: "terracotta" },
    CookRecipe { input: ITEM_WHITE_TERRACOTTA, output: ITEM_WHITE_GLAZED_TERRACOTTA, count: 1, time: 200, xp: 0.1, name: "white_glazed_terracotta" },
    CookRecipe { input: ITEM_YELLOW_TERRACOTTA, output: ITEM_YELLOW_GLAZED_TERRACOTTA, count: 1, time: 200, xp: 0.1, name: "yellow_glazed_terracotta" },
];
// === GEN-TABLE-SMELTING-END ===

// === GEN-TABLE-BLASTING-START === (scripts/gen_furnace.py 生成；勿手改)
pub const BLASTING: &[CookRecipe] = &[
    CookRecipe { input: ITEM_COAL_ORE, output: ITEM_COAL, count: 1, time: 200, xp: 0.1, name: "coal_from_blasting_coal_ore" },
    CookRecipe { input: ITEM_DEEPSLATE_COAL_ORE, output: ITEM_COAL, count: 1, time: 200, xp: 0.1, name: "coal_from_blasting_deepslate_coal_ore" },
    CookRecipe { input: ITEM_COPPER_ORE, output: ITEM_COPPER_INGOT, count: 1, time: 200, xp: 0.7, name: "copper_ingot_from_blasting_copper_ore" },
    CookRecipe { input: ITEM_DEEPSLATE_COPPER_ORE, output: ITEM_COPPER_INGOT, count: 1, time: 200, xp: 0.7, name: "copper_ingot_from_blasting_deepslate_copper_ore" },
    CookRecipe { input: ITEM_RAW_COPPER, output: ITEM_COPPER_INGOT, count: 1, time: 200, xp: 0.7, name: "copper_ingot_from_blasting_raw_copper" },
    CookRecipe { input: ITEM_COPPER_AXE, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_blasting" },
    CookRecipe { input: ITEM_COPPER_BOOTS, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_blasting" },
    CookRecipe { input: ITEM_COPPER_CHESTPLATE, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_blasting" },
    CookRecipe { input: ITEM_COPPER_HELMET, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_blasting" },
    CookRecipe { input: ITEM_COPPER_HOE, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_blasting" },
    CookRecipe { input: ITEM_COPPER_HORSE_ARMOR, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_blasting" },
    CookRecipe { input: ITEM_COPPER_LEGGINGS, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_blasting" },
    CookRecipe { input: ITEM_COPPER_NAUTILUS_ARMOR, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_blasting" },
    CookRecipe { input: ITEM_COPPER_PICKAXE, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_blasting" },
    CookRecipe { input: ITEM_COPPER_SHOVEL, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_blasting" },
    CookRecipe { input: ITEM_COPPER_SPEAR, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_blasting" },
    CookRecipe { input: ITEM_COPPER_SWORD, output: ITEM_COPPER_NUGGET, count: 1, time: 200, xp: 0.1, name: "copper_nugget_from_blasting" },
    CookRecipe { input: ITEM_DEEPSLATE_DIAMOND_ORE, output: ITEM_DIAMOND, count: 1, time: 200, xp: 1.0, name: "diamond_from_blasting_deepslate_diamond_ore" },
    CookRecipe { input: ITEM_DIAMOND_ORE, output: ITEM_DIAMOND, count: 1, time: 200, xp: 1.0, name: "diamond_from_blasting_diamond_ore" },
    CookRecipe { input: ITEM_DEEPSLATE_EMERALD_ORE, output: ITEM_EMERALD, count: 1, time: 200, xp: 1.0, name: "emerald_from_blasting_deepslate_emerald_ore" },
    CookRecipe { input: ITEM_EMERALD_ORE, output: ITEM_EMERALD, count: 1, time: 200, xp: 1.0, name: "emerald_from_blasting_emerald_ore" },
    CookRecipe { input: ITEM_DEEPSLATE_GOLD_ORE, output: ITEM_GOLD_INGOT, count: 1, time: 200, xp: 1.0, name: "gold_ingot_from_blasting_deepslate_gold_ore" },
    CookRecipe { input: ITEM_GOLD_ORE, output: ITEM_GOLD_INGOT, count: 1, time: 200, xp: 1.0, name: "gold_ingot_from_blasting_gold_ore" },
    CookRecipe { input: ITEM_NETHER_GOLD_ORE, output: ITEM_GOLD_INGOT, count: 1, time: 200, xp: 1.0, name: "gold_ingot_from_blasting_nether_gold_ore" },
    CookRecipe { input: ITEM_RAW_GOLD, output: ITEM_GOLD_INGOT, count: 1, time: 200, xp: 1.0, name: "gold_ingot_from_blasting_raw_gold" },
    CookRecipe { input: ITEM_GOLDEN_AXE, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_blasting" },
    CookRecipe { input: ITEM_GOLDEN_BOOTS, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_blasting" },
    CookRecipe { input: ITEM_GOLDEN_CHESTPLATE, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_blasting" },
    CookRecipe { input: ITEM_GOLDEN_HELMET, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_blasting" },
    CookRecipe { input: ITEM_GOLDEN_HOE, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_blasting" },
    CookRecipe { input: ITEM_GOLDEN_HORSE_ARMOR, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_blasting" },
    CookRecipe { input: ITEM_GOLDEN_LEGGINGS, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_blasting" },
    CookRecipe { input: ITEM_GOLDEN_NAUTILUS_ARMOR, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_blasting" },
    CookRecipe { input: ITEM_GOLDEN_PICKAXE, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_blasting" },
    CookRecipe { input: ITEM_GOLDEN_SHOVEL, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_blasting" },
    CookRecipe { input: ITEM_GOLDEN_SPEAR, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_blasting" },
    CookRecipe { input: ITEM_GOLDEN_SWORD, output: ITEM_GOLD_NUGGET, count: 1, time: 200, xp: 0.1, name: "gold_nugget_from_blasting" },
    CookRecipe { input: ITEM_DEEPSLATE_IRON_ORE, output: ITEM_IRON_INGOT, count: 1, time: 200, xp: 0.7, name: "iron_ingot_from_blasting_deepslate_iron_ore" },
    CookRecipe { input: ITEM_IRON_ORE, output: ITEM_IRON_INGOT, count: 1, time: 200, xp: 0.7, name: "iron_ingot_from_blasting_iron_ore" },
    CookRecipe { input: ITEM_RAW_IRON, output: ITEM_IRON_INGOT, count: 1, time: 200, xp: 0.7, name: "iron_ingot_from_blasting_raw_iron" },
    CookRecipe { input: ITEM_CHAINMAIL_BOOTS, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_blasting" },
    CookRecipe { input: ITEM_CHAINMAIL_CHESTPLATE, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_blasting" },
    CookRecipe { input: ITEM_CHAINMAIL_HELMET, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_blasting" },
    CookRecipe { input: ITEM_CHAINMAIL_LEGGINGS, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_blasting" },
    CookRecipe { input: ITEM_IRON_AXE, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_blasting" },
    CookRecipe { input: ITEM_IRON_BOOTS, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_blasting" },
    CookRecipe { input: ITEM_IRON_CHESTPLATE, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_blasting" },
    CookRecipe { input: ITEM_IRON_HELMET, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_blasting" },
    CookRecipe { input: ITEM_IRON_HOE, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_blasting" },
    CookRecipe { input: ITEM_IRON_HORSE_ARMOR, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_blasting" },
    CookRecipe { input: ITEM_IRON_LEGGINGS, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_blasting" },
    CookRecipe { input: ITEM_IRON_NAUTILUS_ARMOR, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_blasting" },
    CookRecipe { input: ITEM_IRON_PICKAXE, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_blasting" },
    CookRecipe { input: ITEM_IRON_SHOVEL, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_blasting" },
    CookRecipe { input: ITEM_IRON_SPEAR, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_blasting" },
    CookRecipe { input: ITEM_IRON_SWORD, output: ITEM_IRON_NUGGET, count: 1, time: 200, xp: 0.1, name: "iron_nugget_from_blasting" },
    CookRecipe { input: ITEM_DEEPSLATE_LAPIS_ORE, output: ITEM_LAPIS_LAZULI, count: 1, time: 200, xp: 0.2, name: "lapis_lazuli_from_blasting_deepslate_lapis_ore" },
    CookRecipe { input: ITEM_LAPIS_ORE, output: ITEM_LAPIS_LAZULI, count: 1, time: 200, xp: 0.2, name: "lapis_lazuli_from_blasting_lapis_ore" },
    CookRecipe { input: ITEM_ANCIENT_DEBRIS, output: ITEM_NETHERITE_SCRAP, count: 1, time: 200, xp: 2.0, name: "netherite_scrap_from_blasting" },
    CookRecipe { input: ITEM_NETHER_QUARTZ_ORE, output: ITEM_QUARTZ, count: 1, time: 200, xp: 0.2, name: "quartz_from_blasting" },
    CookRecipe { input: ITEM_DEEPSLATE_REDSTONE_ORE, output: ITEM_REDSTONE, count: 1, time: 200, xp: 0.7, name: "redstone_from_blasting_deepslate_redstone_ore" },
    CookRecipe { input: ITEM_REDSTONE_ORE, output: ITEM_REDSTONE, count: 1, time: 200, xp: 0.7, name: "redstone_from_blasting_redstone_ore" },
];
// === GEN-TABLE-BLASTING-END ===

// === GEN-TABLE-SMOKING-START === (scripts/gen_furnace.py 生成；勿手改)
pub const SMOKING: &[CookRecipe] = &[
    CookRecipe { input: ITEM_POTATO, output: ITEM_BAKED_POTATO, count: 1, time: 200, xp: 0.35, name: "baked_potato_from_smoking" },
    CookRecipe { input: ITEM_BEEF, output: ITEM_COOKED_BEEF, count: 1, time: 200, xp: 0.35, name: "cooked_beef_from_smoking" },
    CookRecipe { input: ITEM_CHICKEN, output: ITEM_COOKED_CHICKEN, count: 1, time: 200, xp: 0.35, name: "cooked_chicken_from_smoking" },
    CookRecipe { input: ITEM_COD, output: ITEM_COOKED_COD, count: 1, time: 200, xp: 0.35, name: "cooked_cod_from_smoking" },
    CookRecipe { input: ITEM_MUTTON, output: ITEM_COOKED_MUTTON, count: 1, time: 200, xp: 0.35, name: "cooked_mutton_from_smoking" },
    CookRecipe { input: ITEM_PORKCHOP, output: ITEM_COOKED_PORKCHOP, count: 1, time: 200, xp: 0.35, name: "cooked_porkchop_from_smoking" },
    CookRecipe { input: ITEM_RABBIT, output: ITEM_COOKED_RABBIT, count: 1, time: 200, xp: 0.35, name: "cooked_rabbit_from_smoking" },
    CookRecipe { input: ITEM_SALMON, output: ITEM_COOKED_SALMON, count: 1, time: 200, xp: 0.35, name: "cooked_salmon_from_smoking" },
    CookRecipe { input: ITEM_KELP, output: ITEM_DRIED_KELP, count: 1, time: 200, xp: 0.1, name: "dried_kelp_from_smoking" },
];
// === GEN-TABLE-SMOKING-END ===

// === GEN-TABLE-CAMPFIRE-START === (scripts/gen_furnace.py 生成；勿手改)
pub const CAMPFIRE: &[CookRecipe] = &[
    CookRecipe { input: ITEM_POTATO, output: ITEM_BAKED_POTATO, count: 1, time: 600, xp: 0.35, name: "baked_potato_from_campfire_cooking" },
    CookRecipe { input: ITEM_BEEF, output: ITEM_COOKED_BEEF, count: 1, time: 600, xp: 0.35, name: "cooked_beef_from_campfire_cooking" },
    CookRecipe { input: ITEM_CHICKEN, output: ITEM_COOKED_CHICKEN, count: 1, time: 600, xp: 0.35, name: "cooked_chicken_from_campfire_cooking" },
    CookRecipe { input: ITEM_COD, output: ITEM_COOKED_COD, count: 1, time: 600, xp: 0.35, name: "cooked_cod_from_campfire_cooking" },
    CookRecipe { input: ITEM_MUTTON, output: ITEM_COOKED_MUTTON, count: 1, time: 600, xp: 0.35, name: "cooked_mutton_from_campfire_cooking" },
    CookRecipe { input: ITEM_PORKCHOP, output: ITEM_COOKED_PORKCHOP, count: 1, time: 600, xp: 0.35, name: "cooked_porkchop_from_campfire_cooking" },
    CookRecipe { input: ITEM_RABBIT, output: ITEM_COOKED_RABBIT, count: 1, time: 600, xp: 0.35, name: "cooked_rabbit_from_campfire_cooking" },
    CookRecipe { input: ITEM_SALMON, output: ITEM_COOKED_SALMON, count: 1, time: 600, xp: 0.35, name: "cooked_salmon_from_campfire_cooking" },
    CookRecipe { input: ITEM_KELP, output: ITEM_DRIED_KELP, count: 1, time: 600, xp: 0.1, name: "dried_kelp_from_campfire_cooking" },
];
// === GEN-TABLE-CAMPFIRE-END ===

/// 炉子种类（窗口与菜单见手写区 KIND_*）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FurnaceKind { Furnace, Blast, Smoker }

/// 该输入在该炉子里的配方（同输入多行取首行；tag 展开后同输入不会多产物）。
pub fn recipe_for(kind: FurnaceKind, input: i32) -> Option<&'static CookRecipe> {
    let table = match kind {
        FurnaceKind::Furnace => SMELTING,
        FurnaceKind::Blast => BLASTING,
        FurnaceKind::Smoker => SMOKING,
    };
    table.iter().find(|r| r.input == input)
}

/// 营火输入的配方（免燃料，单格 600 tick；4 格并行由会话层做 4 份进度）。
pub fn campfire_recipe_for(input: i32) -> Option<&'static CookRecipe> {
    CAMPFIRE.iter().find(|r| r.input == input)
}

/// P68 手写区（非生成）：窗口/槽位/燃料/菜单映射。
///
/// jar 真值（26.3 反编译 `AbstractFurnaceMenu`）：`INGREDIENT_SLOT=0`、
/// `FUEL_SLOT=1`、`RESULT_SLOT=2`，之后接标准背包 36 槽；
/// `AbstractFurnaceBlockEntity$1` ContainerData 下标：0=litTimeRemaining、
/// 1=litTotalTime、2=cookingTimer、3=cookingTotalTime（S2C 0x13 container_set_data）。
/// MenuType 真值（`MenuType.<clinit>` ldc 序，见 P67）：furnace=14、blast_furnace=10、
/// smoker=22；营火原版无 GUI，本服 MVP 同样不开窗（右键放料/取餐），窗口 6 保留未用。
pub const WINDOW_FURNACE: i32 = 3;
pub const WINDOW_BLAST: i32 = 4;
pub const WINDOW_SMOKER: i32 = 5;
/// 营火无 GUI（原版即如此）：右键放料/取餐，不开窗；该窗口号保留不断言占用。
pub const WINDOW_CAMPFIRE: i32 = 6;
pub const INPUT_SLOT: i16 = 0;
pub const FUEL_SLOT: i16 = 1;
pub const RESULT_SLOT: i16 = 2;
/// 窗口内背包区 3..=38 -> 玩家槽 player=win+6（3->9 主包起 … 38->44 快捷栏末）。
pub const INV_BEGIN: i16 = 3;
pub const INV_END: i16 = 38;
/// 高炉/烟熏炉 2 倍速（jar `BlastFurnaceBlockEntity`/`SmokerBlockEntity` 的
/// `getBurnDuration` 口径简化：同 cookingtime 下每 tick 进 2）。
pub const SPEED_FAST: i32 = 2;

/// 炉子种类 ->（窗口号，菜单 id）。
pub fn window_menu(kind: FurnaceKind) -> (i32, i32) {
    match kind {
        FurnaceKind::Furnace => (WINDOW_FURNACE, packets::FURNACE_MENU_TYPE_ID),
        FurnaceKind::Blast => (WINDOW_BLAST, packets::BLAST_FURNACE_MENU_TYPE_ID),
        FurnaceKind::Smoker => (WINDOW_SMOKER, packets::SMOKER_MENU_TYPE_ID),
    }
}

/// 燃料表：物品 -> 可烧 ticks（1 物品 = time/200 个产物… fuel_ticks/time 件）。
/// 口径：原版 wiki Fuel 页 Java Edition 真值（lava 20000 / coal_block 16000 / kelp_block 4000 /
/// blaze_rod 2400 / coal&charcoal 1600 / boat&raft系 1200 / log&wood&stem&hyphae&planks&工作台系 300 /
/// door&sign&木工具 200 / 木slab 150 / button&sapling&stick&bowl&羊毛块系 100 / 羊毛毯 67 /
/// bamboo&脚手架&cushion&羊毛slab 50；JE/BE 差异处取 JE，如木 slab JE 150/BE 300、bow/crossbow JE 300/BE 200、bowl JE 100/BE 200）。
/// jar 侧燃料是 `DataComponents.COOKING_FUEL` 组件（`AbstractFurnaceBlockEntity.getBurnDuration`
/// 读组件），无写死 int 常量可提，故用 wiki 真值并在此注明；木种按名字前缀判定
/// （剥皮 `stripped_` 去皮后看前缀，石/铁/铜变体与化石橡木板明确不烧，见单测）。
/// 残留见 HANDOFF §5.60（当时仅收 300/100/200 子集，本批按名全量补齐）。
pub fn fuel_ticks(item: i32) -> Option<i32> {
    // 显式高价值燃料（名字精确匹配）。
    if item == registry_id(mc_registry::ITEMS, "minecraft:lava_bucket") as i32 {
        return Some(20000);
    }
    if item == registry_id(mc_registry::ITEMS, "minecraft:coal_block") as i32 {
        return Some(16000);
    }
    if item == registry_id(mc_registry::ITEMS, "minecraft:dried_kelp_block") as i32 {
        return Some(4000);
    }
    if item == registry_id(mc_registry::ITEMS, "minecraft:blaze_rod") as i32 {
        return Some(2400);
    }
    if item == registry_id(mc_registry::ITEMS, "minecraft:coal") as i32 {
        return Some(1600);
    }
    if item == registry_id(mc_registry::ITEMS, "minecraft:charcoal") as i32 {
        return Some(1600);
    }
    if item == registry_id(mc_registry::ITEMS, "minecraft:bamboo") as i32 {
        return Some(50);
    }
    if item == registry_id(mc_registry::ITEMS, "minecraft:stick") as i32 {
        return Some(100);
    }
    if item == registry_id(mc_registry::ITEMS, "minecraft:dried_kelp") as i32 {
        return Some(200);
    }
    if item == registry_id(mc_registry::ITEMS, "minecraft:bowl") as i32 {
        return Some(100); // JE 100（BE 200，取 JE）。
    }
    if item == registry_id(mc_registry::ITEMS, "minecraft:scaffolding") as i32 {
        return Some(50);
    }
    // 木质前缀判定（含 nether/poplar/bamboo；stripped_ 去皮后再看）。
    fn is_wooden(name: &str) -> bool {
        const WOOD: &[&str] = &[
            "oak",
            "spruce",
            "birch",
            "jungle",
            "acacia",
            "cherry",
            "dark_oak",
            "pale_oak",
            "mangrove",
            "poplar",
            "bamboo",
            "crimson",
            "warped",
        ];
        let base = name.strip_prefix("minecraft:").unwrap_or(name);
        let base = base.strip_prefix("stripped_").unwrap_or(base);
        WOOD.iter().any(|w| base.starts_with(&format!("{w}_")))
    }
    let name = mc_registry::item_name(item as u32)?;
    // 1200 档：船/筏（含箱船/箱筏，后缀即覆盖）。
    if name.ends_with("_boat") || name.ends_with("_raft") {
        return Some(1200);
    }
    // 300 档：原木/木/菌柄/菌丝体（含剥皮，沿用旧通配）。
    if name.ends_with("_log")
        || name.ends_with("_wood")
        || name.ends_with("_stem")
        || name.ends_with("_hyphae")
        || name.ends_with("_planks")
    {
        return Some(300);
    }
    // 300 档：整件精确匹配（工作台四件套/织布机/书架系/讲台/堆肥/箱/桶/探测器/点唱机/音符盒/梯子/红树根/钓竿/弓弩/竹块系）。
    if matches!(
        name,
        "minecraft:crafting_table"
            | "minecraft:cartography_table"
            | "minecraft:fletching_table"
            | "minecraft:smithing_table"
            | "minecraft:loom"
            | "minecraft:bookshelf"
            | "minecraft:chiseled_bookshelf"
            | "minecraft:lectern"
            | "minecraft:composter"
            | "minecraft:chest"
            | "minecraft:trapped_chest"
            | "minecraft:barrel"
            | "minecraft:daylight_detector"
            | "minecraft:jukebox"
            | "minecraft:note_block"
            | "minecraft:ladder"
            | "minecraft:mangrove_roots"
            | "minecraft:fishing_rod"
            | "minecraft:bow"
            | "minecraft:crossbow"
            | "minecraft:bamboo_mosaic"
            | "minecraft:bamboo_block"
            | "minecraft:stripped_bamboo_block"
    ) {
        return Some(300);
    }
    // 300 档：木质后缀（banner/shelf 全收；stairs/fence/gate/trapdoor/pressure_plate 仅木质）。
    if name.ends_with("_banner") || name.ends_with("_shelf") {
        return Some(300);
    }
    if name.ends_with("_stairs") && is_wooden(name) {
        return Some(300);
    }
    if (name.ends_with("_fence")
        || name.ends_with("_fence_gate")
        || name.ends_with("_trapdoor")
        || name.ends_with("_pressure_plate"))
        && is_wooden(name)
    {
        return Some(300);
    }
    // 200 档：木门/告示牌（含悬挂，告示牌全是木质故不另判）/木工具。
    if name.ends_with("_sign") {
        return Some(200);
    }
    if name.ends_with("_door") && is_wooden(name) {
        return Some(200);
    }
    if name.starts_with("minecraft:wooden_") {
        return Some(200);
    }
    // 150 档：木质 slab（JE 150 / BE 300，取 JE；羊毛 slab 另算 50，is_wooden 已天然排除）。
    if name.ends_with("_slab") && is_wooden(name) {
        return Some(150);
    }
    // 100 档：树苗/菌索相关小件。
    if name.ends_with("_sapling")
        || matches!(
            name,
            "minecraft:mangrove_propagule"
                | "minecraft:azalea"
                | "minecraft:flowering_azalea"
                | "minecraft:dead_bush"
                | "minecraft:leaf_litter"
                | "minecraft:short_dry_grass"
                | "minecraft:tall_dry_grass"
        )
    {
        return Some(100);
    }
    // 100 档：羊毛块/羊毛楼梯；木按钮。
    if name.ends_with("_wool") || name.ends_with("_wool_stairs") {
        return Some(100);
    }
    if name.ends_with("_button") && is_wooden(name) {
        return Some(100);
    }
    // 67 档：羊毛毯（苔藓毯不烧）。
    if name.ends_with("_carpet") && !name.contains("moss") {
        return Some(67);
    }
    // 50 档：坐垫/羊毛 slab。
    if name.ends_with("_cushion") || name.ends_with("_wool_slab") {
        return Some(50);
    }
    None
}

/// 高炉/烟熏炉有效烧制时间（半速 100 tick 口径：配方 time 按 SPEED_FAST 折算）。
pub fn effective_time(kind: FurnaceKind, time: i32) -> i32 {
    match kind {
        FurnaceKind::Furnace => time,
        FurnaceKind::Blast | FurnaceKind::Smoker => (time / SPEED_FAST).max(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn names(table: &[CookRecipe]) -> std::collections::HashSet<&str> {
        table.iter().map(|r| r.name).collect()
    }
    #[test]
    fn furnace_covers_jar_truth() {
        assert_eq!(names(SMELTING).len(), 73, "P68 minecraft:smelting 配方文件数");
        assert_eq!(names(BLASTING).len(), 25, "P68 minecraft:blasting 配方文件数");
        assert_eq!(names(SMOKING).len(), 9, "P68 minecraft:smoking 配方文件数");
        assert_eq!(names(CAMPFIRE).len(), 9, "P68 minecraft:campfire_cooking 配方文件数");
        let iron = mc_registry::item_id("minecraft:raw_iron").unwrap() as i32;
        let ingot = mc_registry::item_id("minecraft:iron_ingot").unwrap() as i32;
        let r = recipe_for(FurnaceKind::Furnace, iron).expect("raw_iron 可烧");
        assert_eq!((r.output, r.time), (ingot, 200));
        let rb = recipe_for(FurnaceKind::Blast, iron).expect("高炉可烧 raw_iron");
        assert_eq!(rb.output, ingot);
        assert!(recipe_for(FurnaceKind::Smoker, iron).is_none(), "烟熏炉不收矿");
        let potato = mc_registry::item_id("minecraft:potato").unwrap() as i32;
        let baked = mc_registry::item_id("minecraft:baked_potato").unwrap() as i32;
        assert_eq!(recipe_for(FurnaceKind::Smoker, potato).unwrap().output, baked);
        assert_eq!(campfire_recipe_for(potato).unwrap().time, 600);
        let log = mc_registry::item_id("minecraft:oak_log").unwrap() as i32;
        let charcoal = mc_registry::item_id("minecraft:charcoal").unwrap() as i32;
        assert_eq!(recipe_for(FurnaceKind::Furnace, log).unwrap().output, charcoal, "logs_that_burn tag 展开");
        let sand = mc_registry::item_id("minecraft:sand").unwrap() as i32;
        let glass = mc_registry::item_id("minecraft:glass").unwrap() as i32;
        assert_eq!(recipe_for(FurnaceKind::Furnace, sand).unwrap().output, glass, "smelts_to_glass tag 展开");
        let pick = mc_registry::item_id("minecraft:iron_pickaxe").unwrap() as i32;
        let nugget = mc_registry::item_id("minecraft:iron_nugget").unwrap() as i32;
        assert_eq!(recipe_for(FurnaceKind::Blast, pick).unwrap().output, nugget, "工具列表配料展开");
    }
    #[test]
    fn fuel_covers_basics() {
        let coal = mc_registry::item_id("minecraft:coal").unwrap() as i32;
        assert_eq!(fuel_ticks(coal), Some(1600));
        let stick = mc_registry::item_id("minecraft:stick").unwrap() as i32;
        assert_eq!(fuel_ticks(stick), Some(100));
        let stone = mc_registry::item_id("minecraft:stone").unwrap() as i32;
        assert_eq!(fuel_ticks(stone), None);
        // A批：全木种通配 + 干海带/碗/树苗。
        for (name, want) in [
            ("minecraft:oak_log", 300),
            ("minecraft:birch_log", 300),
            ("minecraft:acacia_wood", 300),
            ("minecraft:crimson_stem", 300),
            ("minecraft:warped_hyphae", 300),
            ("minecraft:spruce_planks", 300),
            ("minecraft:dark_oak_sapling", 100),
            ("minecraft:dried_kelp", 200),
            ("minecraft:bowl", 100),
            ("minecraft:dried_kelp_block", 4000),
            ("minecraft:blaze_rod", 2400),
            ("minecraft:lava_bucket", 20000),
            // P75：wiki JE 全量（船/工作台系/门签工具/木slab/按钮羊毛/毯垫）。
            ("minecraft:oak_boat", 1200),
            ("minecraft:bamboo_raft", 1200),
            ("minecraft:oak_chest_boat", 1200),
            ("minecraft:bamboo_chest_raft", 1200),
            ("minecraft:crafting_table", 300),
            ("minecraft:bookshelf", 300),
            ("minecraft:chest", 300),
            ("minecraft:ladder", 300),
            ("minecraft:oak_stairs", 300),
            ("minecraft:oak_fence", 300),
            ("minecraft:oak_trapdoor", 300),
            ("minecraft:oak_pressure_plate", 300),
            ("minecraft:white_banner", 300),
            ("minecraft:oak_shelf", 300),
            ("minecraft:bow", 300),
            ("minecraft:fishing_rod", 300),
            ("minecraft:oak_door", 200),
            ("minecraft:oak_sign", 200),
            ("minecraft:oak_hanging_sign", 200),
            ("minecraft:wooden_pickaxe", 200),
            ("minecraft:oak_slab", 150),
            ("minecraft:bamboo_mosaic_slab", 150),
            ("minecraft:oak_button", 100),
            ("minecraft:mangrove_propagule", 100),
            ("minecraft:azalea", 100),
            ("minecraft:dead_bush", 100),
            ("minecraft:white_wool", 100),
            ("minecraft:white_wool_stairs", 100),
            ("minecraft:white_carpet", 67),
            ("minecraft:bamboo", 50),
            ("minecraft:scaffolding", 50),
            ("minecraft:white_cushion", 50),
            ("minecraft:white_wool_slab", 50),
        ] {
            let id = mc_registry::item_id(name).unwrap() as i32;
            assert_eq!(fuel_ticks(id), Some(want), "fuel {name}");
        }
        // 非燃料反例：石/铁/铜变体、苔藓毯、粘性后缀勿误杀。
        for name in [
            "minecraft:stone_slab",
            "minecraft:iron_door",
            "minecraft:copper_door",
            "minecraft:stone_button",
            "minecraft:stone_pressure_plate",
            "minecraft:iron_trapdoor",
            "minecraft:petrified_oak_slab",
            "minecraft:moss_carpet",
            "minecraft:sticky_piston",
            "minecraft:debug_stick",
            "minecraft:enchanting_table",
            "minecraft:muddy_mangrove_roots",
            "minecraft:stone",
        ] {
            let id = mc_registry::item_id(name).unwrap() as i32;
            assert_eq!(fuel_ticks(id), None, "non-fuel {name}");
        }
    }
}

