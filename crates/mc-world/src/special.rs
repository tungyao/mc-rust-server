//! special: P69 特殊合成表（scripts/gen_special.py 从 jar 直提数据生成；勿手改）。
//! 覆盖全部非 shaped/shapeless 类型：transmute33（含 map_cloning）/dye6/imbue1/
//! bannerduplicate16（1 条参数规则）/decorated1/rocket1/star1/fade1/mapext1/repair1/
//! shield1/bookcloning1。tag 不展开，运行时按成员归属匹配。
//! MVP（见 HANDOFF §5.58）：多重集匹配（位置无关）；无 NBT/耐久/药水颜色/地图缩放跟踪。

use crate::registry_id;

// === GEN-CONSTS-START === (scripts/gen_special.py 生成；勿手改)
const ITEM_ABANDONED_CAMP_MAP: i32 = registry_id(mc_registry::ITEMS, "minecraft:abandoned_camp_map") as i32; // 1253
const ITEM_ANGLER_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:angler_pottery_sherd") as i32; // 1598
const ITEM_ARCHER_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:archer_pottery_sherd") as i32; // 1599
const ITEM_ARMS_UP_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:arms_up_pottery_sherd") as i32; // 1600
const ITEM_ARROW: i32 = registry_id(mc_registry::ITEMS, "minecraft:arrow") as i32; // 1009
const ITEM_BLACK_BANNER: i32 = registry_id(mc_registry::ITEMS, "minecraft:black_banner") as i32; // 1432
const ITEM_BLACK_BUNDLE: i32 = registry_id(mc_registry::ITEMS, "minecraft:black_bundle") as i32; // 1169
const ITEM_BLACK_DYE: i32 = registry_id(mc_registry::ITEMS, "minecraft:black_dye") as i32; // 1214
const ITEM_BLACK_SHULKER_BOX: i32 = registry_id(mc_registry::ITEMS, "minecraft:black_shulker_box") as i32; // 672
const ITEM_BLADE_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:blade_pottery_sherd") as i32; // 1601
const ITEM_BLUE_BANNER: i32 = registry_id(mc_registry::ITEMS, "minecraft:blue_banner") as i32; // 1428
const ITEM_BLUE_BUNDLE: i32 = registry_id(mc_registry::ITEMS, "minecraft:blue_bundle") as i32; // 1165
const ITEM_BLUE_DYE: i32 = registry_id(mc_registry::ITEMS, "minecraft:blue_dye") as i32; // 1210
const ITEM_BLUE_SHULKER_BOX: i32 = registry_id(mc_registry::ITEMS, "minecraft:blue_shulker_box") as i32; // 668
const ITEM_BREWER_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:brewer_pottery_sherd") as i32; // 1602
const ITEM_BRICK: i32 = registry_id(mc_registry::ITEMS, "minecraft:brick") as i32; // 1142
const ITEM_BROWN_BANNER: i32 = registry_id(mc_registry::ITEMS, "minecraft:brown_banner") as i32; // 1429
const ITEM_BROWN_BUNDLE: i32 = registry_id(mc_registry::ITEMS, "minecraft:brown_bundle") as i32; // 1166
const ITEM_BROWN_DYE: i32 = registry_id(mc_registry::ITEMS, "minecraft:brown_dye") as i32; // 1211
const ITEM_BROWN_SHULKER_BOX: i32 = registry_id(mc_registry::ITEMS, "minecraft:brown_shulker_box") as i32; // 669
const ITEM_BUNDLE: i32 = registry_id(mc_registry::ITEMS, "minecraft:bundle") as i32; // 1153
const ITEM_BURIED_ANCIENT_CITY_MAP: i32 = registry_id(mc_registry::ITEMS, "minecraft:buried_ancient_city_map") as i32; // 1250
const ITEM_BURIED_MINESHAFT_MAP: i32 = registry_id(mc_registry::ITEMS, "minecraft:buried_mineshaft_map") as i32; // 1251
const ITEM_BURIED_TREASURE_MAP: i32 = registry_id(mc_registry::ITEMS, "minecraft:buried_treasure_map") as i32; // 1249
const ITEM_BURIED_TRIAL_CHAMBERS_MAP: i32 = registry_id(mc_registry::ITEMS, "minecraft:buried_trial_chambers_map") as i32; // 1241
const ITEM_BURN_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:burn_pottery_sherd") as i32; // 1603
const ITEM_CREEPER_HEAD: i32 = registry_id(mc_registry::ITEMS, "minecraft:creeper_head") as i32; // 1388
const ITEM_CYAN_BANNER: i32 = registry_id(mc_registry::ITEMS, "minecraft:cyan_banner") as i32; // 1426
const ITEM_CYAN_BUNDLE: i32 = registry_id(mc_registry::ITEMS, "minecraft:cyan_bundle") as i32; // 1163
const ITEM_CYAN_DYE: i32 = registry_id(mc_registry::ITEMS, "minecraft:cyan_dye") as i32; // 1208
const ITEM_CYAN_SHULKER_BOX: i32 = registry_id(mc_registry::ITEMS, "minecraft:cyan_shulker_box") as i32; // 666
const ITEM_DANGER_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:danger_pottery_sherd") as i32; // 1604
const ITEM_DECORATED_POT: i32 = registry_id(mc_registry::ITEMS, "minecraft:decorated_pot") as i32; // 392
const ITEM_DESERT_PYRAMID_MAP: i32 = registry_id(mc_registry::ITEMS, "minecraft:desert_pyramid_map") as i32; // 1252
const ITEM_DESERT_VILLAGE_MAP: i32 = registry_id(mc_registry::ITEMS, "minecraft:desert_village_map") as i32; // 1244
const ITEM_DIAMOND: i32 = registry_id(mc_registry::ITEMS, "minecraft:diamond") as i32; // 1012
const ITEM_DRAGON_HEAD: i32 = registry_id(mc_registry::ITEMS, "minecraft:dragon_head") as i32; // 1389
const ITEM_EXPLORER_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:explorer_pottery_sherd") as i32; // 1605
const ITEM_FEATHER: i32 = registry_id(mc_registry::ITEMS, "minecraft:feather") as i32; // 1063
const ITEM_FILLED_MAP: i32 = registry_id(mc_registry::ITEMS, "minecraft:filled_map") as i32; // 1238
const ITEM_FIRE_CHARGE: i32 = registry_id(mc_registry::ITEMS, "minecraft:fire_charge") as i32; // 1369
const ITEM_FIREWORK_ROCKET: i32 = registry_id(mc_registry::ITEMS, "minecraft:firework_rocket") as i32; // 1393
const ITEM_FIREWORK_STAR: i32 = registry_id(mc_registry::ITEMS, "minecraft:firework_star") as i32; // 1394
const ITEM_FLOW_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:flow_pottery_sherd") as i32; // 1606
const ITEM_FRIEND_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:friend_pottery_sherd") as i32; // 1607
const ITEM_GLOWSTONE_DUST: i32 = registry_id(mc_registry::ITEMS, "minecraft:glowstone_dust") as i32; // 1189
const ITEM_GOLD_NUGGET: i32 = registry_id(mc_registry::ITEMS, "minecraft:gold_nugget") as i32; // 1268
const ITEM_GRAY_BANNER: i32 = registry_id(mc_registry::ITEMS, "minecraft:gray_banner") as i32; // 1424
const ITEM_GRAY_BUNDLE: i32 = registry_id(mc_registry::ITEMS, "minecraft:gray_bundle") as i32; // 1161
const ITEM_GRAY_DYE: i32 = registry_id(mc_registry::ITEMS, "minecraft:gray_dye") as i32; // 1206
const ITEM_GRAY_SHULKER_BOX: i32 = registry_id(mc_registry::ITEMS, "minecraft:gray_shulker_box") as i32; // 664
const ITEM_GREEN_BANNER: i32 = registry_id(mc_registry::ITEMS, "minecraft:green_banner") as i32; // 1430
const ITEM_GREEN_BUNDLE: i32 = registry_id(mc_registry::ITEMS, "minecraft:green_bundle") as i32; // 1167
const ITEM_GREEN_DYE: i32 = registry_id(mc_registry::ITEMS, "minecraft:green_dye") as i32; // 1212
const ITEM_GREEN_SHULKER_BOX: i32 = registry_id(mc_registry::ITEMS, "minecraft:green_shulker_box") as i32; // 670
const ITEM_GUNPOWDER: i32 = registry_id(mc_registry::ITEMS, "minecraft:gunpowder") as i32; // 1064
const ITEM_GUSTER_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:guster_pottery_sherd") as i32; // 1608
const ITEM_HEART_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:heart_pottery_sherd") as i32; // 1609
const ITEM_HEARTBREAK_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:heartbreak_pottery_sherd") as i32; // 1610
const ITEM_HOWL_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:howl_pottery_sherd") as i32; // 1611
const ITEM_JUNGLE_PYRAMID_MAP: i32 = registry_id(mc_registry::ITEMS, "minecraft:jungle_pyramid_map") as i32; // 1242
const ITEM_LEATHER_BOOTS: i32 = registry_id(mc_registry::ITEMS, "minecraft:leather_boots") as i32; // 1071
const ITEM_LEATHER_CHESTPLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:leather_chestplate") as i32; // 1069
const ITEM_LEATHER_HELMET: i32 = registry_id(mc_registry::ITEMS, "minecraft:leather_helmet") as i32; // 1068
const ITEM_LEATHER_HORSE_ARMOR: i32 = registry_id(mc_registry::ITEMS, "minecraft:leather_horse_armor") as i32; // 1411
const ITEM_LEATHER_LEGGINGS: i32 = registry_id(mc_registry::ITEMS, "minecraft:leather_leggings") as i32; // 1070
const ITEM_LIGHT_BLUE_BANNER: i32 = registry_id(mc_registry::ITEMS, "minecraft:light_blue_banner") as i32; // 1420
const ITEM_LIGHT_BLUE_BUNDLE: i32 = registry_id(mc_registry::ITEMS, "minecraft:light_blue_bundle") as i32; // 1157
const ITEM_LIGHT_BLUE_DYE: i32 = registry_id(mc_registry::ITEMS, "minecraft:light_blue_dye") as i32; // 1202
const ITEM_LIGHT_BLUE_SHULKER_BOX: i32 = registry_id(mc_registry::ITEMS, "minecraft:light_blue_shulker_box") as i32; // 660
const ITEM_LIGHT_GRAY_BANNER: i32 = registry_id(mc_registry::ITEMS, "minecraft:light_gray_banner") as i32; // 1425
const ITEM_LIGHT_GRAY_BUNDLE: i32 = registry_id(mc_registry::ITEMS, "minecraft:light_gray_bundle") as i32; // 1162
const ITEM_LIGHT_GRAY_DYE: i32 = registry_id(mc_registry::ITEMS, "minecraft:light_gray_dye") as i32; // 1207
const ITEM_LIGHT_GRAY_SHULKER_BOX: i32 = registry_id(mc_registry::ITEMS, "minecraft:light_gray_shulker_box") as i32; // 665
const ITEM_LIME_BANNER: i32 = registry_id(mc_registry::ITEMS, "minecraft:lime_banner") as i32; // 1422
const ITEM_LIME_BUNDLE: i32 = registry_id(mc_registry::ITEMS, "minecraft:lime_bundle") as i32; // 1159
const ITEM_LIME_DYE: i32 = registry_id(mc_registry::ITEMS, "minecraft:lime_dye") as i32; // 1204
const ITEM_LIME_SHULKER_BOX: i32 = registry_id(mc_registry::ITEMS, "minecraft:lime_shulker_box") as i32; // 662
const ITEM_LINGERING_POTION: i32 = registry_id(mc_registry::ITEMS, "minecraft:lingering_potion") as i32; // 1445
const ITEM_MAGENTA_BANNER: i32 = registry_id(mc_registry::ITEMS, "minecraft:magenta_banner") as i32; // 1419
const ITEM_MAGENTA_BUNDLE: i32 = registry_id(mc_registry::ITEMS, "minecraft:magenta_bundle") as i32; // 1156
const ITEM_MAGENTA_DYE: i32 = registry_id(mc_registry::ITEMS, "minecraft:magenta_dye") as i32; // 1201
const ITEM_MAGENTA_SHULKER_BOX: i32 = registry_id(mc_registry::ITEMS, "minecraft:magenta_shulker_box") as i32; // 659
const ITEM_MAP: i32 = registry_id(mc_registry::ITEMS, "minecraft:map") as i32; // 1382
const ITEM_MINER_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:miner_pottery_sherd") as i32; // 1612
const ITEM_MOURNER_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:mourner_pottery_sherd") as i32; // 1613
const ITEM_OCEAN_MONUMENT_MAP: i32 = registry_id(mc_registry::ITEMS, "minecraft:ocean_monument_map") as i32; // 1239
const ITEM_ORANGE_BANNER: i32 = registry_id(mc_registry::ITEMS, "minecraft:orange_banner") as i32; // 1418
const ITEM_ORANGE_BUNDLE: i32 = registry_id(mc_registry::ITEMS, "minecraft:orange_bundle") as i32; // 1155
const ITEM_ORANGE_DYE: i32 = registry_id(mc_registry::ITEMS, "minecraft:orange_dye") as i32; // 1200
const ITEM_ORANGE_SHULKER_BOX: i32 = registry_id(mc_registry::ITEMS, "minecraft:orange_shulker_box") as i32; // 658
const ITEM_PAPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:paper") as i32; // 1145
const ITEM_PIGLIN_HEAD: i32 = registry_id(mc_registry::ITEMS, "minecraft:piglin_head") as i32; // 1390
const ITEM_PINK_BANNER: i32 = registry_id(mc_registry::ITEMS, "minecraft:pink_banner") as i32; // 1423
const ITEM_PINK_BUNDLE: i32 = registry_id(mc_registry::ITEMS, "minecraft:pink_bundle") as i32; // 1160
const ITEM_PINK_DYE: i32 = registry_id(mc_registry::ITEMS, "minecraft:pink_dye") as i32; // 1205
const ITEM_PINK_SHULKER_BOX: i32 = registry_id(mc_registry::ITEMS, "minecraft:pink_shulker_box") as i32; // 663
const ITEM_PLAINS_VILLAGE_MAP: i32 = registry_id(mc_registry::ITEMS, "minecraft:plains_village_map") as i32; // 1245
const ITEM_PLAYER_HEAD: i32 = registry_id(mc_registry::ITEMS, "minecraft:player_head") as i32; // 1386
const ITEM_PLENTY_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:plenty_pottery_sherd") as i32; // 1614
const ITEM_PRIZE_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:prize_pottery_sherd") as i32; // 1615
const ITEM_PURPLE_BANNER: i32 = registry_id(mc_registry::ITEMS, "minecraft:purple_banner") as i32; // 1427
const ITEM_PURPLE_BUNDLE: i32 = registry_id(mc_registry::ITEMS, "minecraft:purple_bundle") as i32; // 1164
const ITEM_PURPLE_DYE: i32 = registry_id(mc_registry::ITEMS, "minecraft:purple_dye") as i32; // 1209
const ITEM_PURPLE_SHULKER_BOX: i32 = registry_id(mc_registry::ITEMS, "minecraft:purple_shulker_box") as i32; // 667
const ITEM_RED_BANNER: i32 = registry_id(mc_registry::ITEMS, "minecraft:red_banner") as i32; // 1431
const ITEM_RED_BUNDLE: i32 = registry_id(mc_registry::ITEMS, "minecraft:red_bundle") as i32; // 1168
const ITEM_RED_DYE: i32 = registry_id(mc_registry::ITEMS, "minecraft:red_dye") as i32; // 1213
const ITEM_RED_SHULKER_BOX: i32 = registry_id(mc_registry::ITEMS, "minecraft:red_shulker_box") as i32; // 671
const ITEM_SAVANNA_VILLAGE_MAP: i32 = registry_id(mc_registry::ITEMS, "minecraft:savanna_village_map") as i32; // 1246
const ITEM_SCRAPE_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:scrape_pottery_sherd") as i32; // 1616
const ITEM_SHEAF_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:sheaf_pottery_sherd") as i32; // 1617
const ITEM_SHELTER_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:shelter_pottery_sherd") as i32; // 1618
const ITEM_SHIELD: i32 = registry_id(mc_registry::ITEMS, "minecraft:shield") as i32; // 1446
const ITEM_SHULKER_BOX: i32 = registry_id(mc_registry::ITEMS, "minecraft:shulker_box") as i32; // 656
const ITEM_SKELETON_SKULL: i32 = registry_id(mc_registry::ITEMS, "minecraft:skeleton_skull") as i32; // 1384
const ITEM_SKULL_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:skull_pottery_sherd") as i32; // 1619
const ITEM_SNORT_POTTERY_SHERD: i32 = registry_id(mc_registry::ITEMS, "minecraft:snort_pottery_sherd") as i32; // 1620
const ITEM_SNOWY_VILLAGE_MAP: i32 = registry_id(mc_registry::ITEMS, "minecraft:snowy_village_map") as i32; // 1247
const ITEM_SWAMP_HUT_MAP: i32 = registry_id(mc_registry::ITEMS, "minecraft:swamp_hut_map") as i32; // 1243
const ITEM_TAIGA_VILLAGE_MAP: i32 = registry_id(mc_registry::ITEMS, "minecraft:taiga_village_map") as i32; // 1248
const ITEM_TIPPED_ARROW: i32 = registry_id(mc_registry::ITEMS, "minecraft:tipped_arrow") as i32; // 1444
const ITEM_WARM_OCEAN_RUINS_MAP: i32 = registry_id(mc_registry::ITEMS, "minecraft:warm_ocean_ruins_map") as i32; // 1254
const ITEM_WHITE_BANNER: i32 = registry_id(mc_registry::ITEMS, "minecraft:white_banner") as i32; // 1417
const ITEM_WHITE_BUNDLE: i32 = registry_id(mc_registry::ITEMS, "minecraft:white_bundle") as i32; // 1154
const ITEM_WHITE_DYE: i32 = registry_id(mc_registry::ITEMS, "minecraft:white_dye") as i32; // 1199
const ITEM_WHITE_SHULKER_BOX: i32 = registry_id(mc_registry::ITEMS, "minecraft:white_shulker_box") as i32; // 657
const ITEM_WITHER_SKELETON_SKULL: i32 = registry_id(mc_registry::ITEMS, "minecraft:wither_skeleton_skull") as i32; // 1385
const ITEM_WOLF_ARMOR: i32 = registry_id(mc_registry::ITEMS, "minecraft:wolf_armor") as i32; // 1004
const ITEM_WOODLAND_MANSION_MAP: i32 = registry_id(mc_registry::ITEMS, "minecraft:woodland_mansion_map") as i32; // 1240
const ITEM_WRITABLE_BOOK: i32 = registry_id(mc_registry::ITEMS, "minecraft:writable_book") as i32; // 1371
const ITEM_WRITTEN_BOOK: i32 = registry_id(mc_registry::ITEMS, "minecraft:written_book") as i32; // 1372
const ITEM_YELLOW_BANNER: i32 = registry_id(mc_registry::ITEMS, "minecraft:yellow_banner") as i32; // 1421
const ITEM_YELLOW_BUNDLE: i32 = registry_id(mc_registry::ITEMS, "minecraft:yellow_bundle") as i32; // 1158
const ITEM_YELLOW_DYE: i32 = registry_id(mc_registry::ITEMS, "minecraft:yellow_dye") as i32; // 1203
const ITEM_YELLOW_SHULKER_BOX: i32 = registry_id(mc_registry::ITEMS, "minecraft:yellow_shulker_box") as i32; // 661
const ITEM_ZOMBIE_HEAD: i32 = registry_id(mc_registry::ITEMS, "minecraft:zombie_head") as i32; // 1387
// === GEN-CONSTS-END ===

// === GEN-TAGS-START === (scripts/gen_special.py 生成；勿手改)
/// 标签成员表（负数 id 引用，`-(index+1)`）。
pub static SPECIAL_TAGS: &[&[i32]] = &[
    &[ITEM_BLACK_BANNER, ITEM_BLUE_BANNER, ITEM_BROWN_BANNER, ITEM_CYAN_BANNER, ITEM_GRAY_BANNER, ITEM_GREEN_BANNER, ITEM_LIGHT_BLUE_BANNER, ITEM_LIGHT_GRAY_BANNER, ITEM_LIME_BANNER, ITEM_MAGENTA_BANNER, ITEM_ORANGE_BANNER, ITEM_PINK_BANNER, ITEM_PURPLE_BANNER, ITEM_RED_BANNER, ITEM_WHITE_BANNER, ITEM_YELLOW_BANNER], // minecraft:banners
    &[ITEM_WRITABLE_BOOK], // minecraft:book_cloning_target
    &[ITEM_BLACK_BUNDLE, ITEM_BLUE_BUNDLE, ITEM_BROWN_BUNDLE, ITEM_BUNDLE, ITEM_CYAN_BUNDLE, ITEM_GRAY_BUNDLE, ITEM_GREEN_BUNDLE, ITEM_LIGHT_BLUE_BUNDLE, ITEM_LIGHT_GRAY_BUNDLE, ITEM_LIME_BUNDLE, ITEM_MAGENTA_BUNDLE, ITEM_ORANGE_BUNDLE, ITEM_PINK_BUNDLE, ITEM_PURPLE_BUNDLE, ITEM_RED_BUNDLE, ITEM_WHITE_BUNDLE, ITEM_YELLOW_BUNDLE], // minecraft:bundles
    &[ITEM_ABANDONED_CAMP_MAP, ITEM_BURIED_ANCIENT_CITY_MAP, ITEM_BURIED_MINESHAFT_MAP, ITEM_BURIED_TREASURE_MAP, ITEM_BURIED_TRIAL_CHAMBERS_MAP, ITEM_DESERT_PYRAMID_MAP, ITEM_DESERT_VILLAGE_MAP, ITEM_FILLED_MAP, ITEM_JUNGLE_PYRAMID_MAP, ITEM_OCEAN_MONUMENT_MAP, ITEM_PLAINS_VILLAGE_MAP, ITEM_SAVANNA_VILLAGE_MAP, ITEM_SNOWY_VILLAGE_MAP, ITEM_SWAMP_HUT_MAP, ITEM_TAIGA_VILLAGE_MAP, ITEM_WARM_OCEAN_RUINS_MAP, ITEM_WOODLAND_MANSION_MAP], // minecraft:clonable_maps
    &[ITEM_ANGLER_POTTERY_SHERD, ITEM_ARCHER_POTTERY_SHERD, ITEM_ARMS_UP_POTTERY_SHERD, ITEM_BLADE_POTTERY_SHERD, ITEM_BREWER_POTTERY_SHERD, ITEM_BRICK, ITEM_BURN_POTTERY_SHERD, ITEM_DANGER_POTTERY_SHERD, ITEM_EXPLORER_POTTERY_SHERD, ITEM_FLOW_POTTERY_SHERD, ITEM_FRIEND_POTTERY_SHERD, ITEM_GUSTER_POTTERY_SHERD, ITEM_HEART_POTTERY_SHERD, ITEM_HEARTBREAK_POTTERY_SHERD, ITEM_HOWL_POTTERY_SHERD, ITEM_MINER_POTTERY_SHERD, ITEM_MOURNER_POTTERY_SHERD, ITEM_PLENTY_POTTERY_SHERD, ITEM_PRIZE_POTTERY_SHERD, ITEM_SCRAPE_POTTERY_SHERD, ITEM_SHEAF_POTTERY_SHERD, ITEM_SHELTER_POTTERY_SHERD, ITEM_SKULL_POTTERY_SHERD, ITEM_SNORT_POTTERY_SHERD], // minecraft:decorated_pot_ingredients
    &[ITEM_BLACK_DYE, ITEM_BLUE_DYE, ITEM_BROWN_DYE, ITEM_CYAN_DYE, ITEM_GRAY_DYE, ITEM_GREEN_DYE, ITEM_LIGHT_BLUE_DYE, ITEM_LIGHT_GRAY_DYE, ITEM_LIME_DYE, ITEM_MAGENTA_DYE, ITEM_ORANGE_DYE, ITEM_PINK_DYE, ITEM_PURPLE_DYE, ITEM_RED_DYE, ITEM_WHITE_DYE, ITEM_YELLOW_DYE], // minecraft:dyes
    &[ITEM_FILLED_MAP], // minecraft:extendable_maps
    &[ITEM_BLACK_SHULKER_BOX, ITEM_BLUE_SHULKER_BOX, ITEM_BROWN_SHULKER_BOX, ITEM_CYAN_SHULKER_BOX, ITEM_GRAY_SHULKER_BOX, ITEM_GREEN_SHULKER_BOX, ITEM_LIGHT_BLUE_SHULKER_BOX, ITEM_LIGHT_GRAY_SHULKER_BOX, ITEM_LIME_SHULKER_BOX, ITEM_MAGENTA_SHULKER_BOX, ITEM_ORANGE_SHULKER_BOX, ITEM_PINK_SHULKER_BOX, ITEM_PURPLE_SHULKER_BOX, ITEM_RED_SHULKER_BOX, ITEM_SHULKER_BOX, ITEM_WHITE_SHULKER_BOX, ITEM_YELLOW_SHULKER_BOX], // minecraft:shulker_boxes
    &[ITEM_CREEPER_HEAD, ITEM_DRAGON_HEAD, ITEM_PIGLIN_HEAD, ITEM_PLAYER_HEAD, ITEM_SKELETON_SKULL, ITEM_WITHER_SKELETON_SKULL, ITEM_ZOMBIE_HEAD], // minecraft:skulls
];
const TAG_BANNERS: i32 = -1;
const TAG_BOOK_CLONING_TARGET: i32 = -2;
const TAG_BUNDLES: i32 = -3;
const TAG_CLONABLE_MAPS: i32 = -4;
const TAG_DECORATED_POT_INGREDIENTS: i32 = -5;
const TAG_DYES: i32 = -6;
const TAG_EXTENDABLE_MAPS: i32 = -7;
const TAG_SHULKER_BOXES: i32 = -8;
const TAG_SKULLS: i32 = -9;
// === GEN-TAGS-END ===

// === GEN-TABLES-START === (scripts/gen_special.py 生成；勿手改)
/// 转化配方：(输入料, 材料, 产物, 数量, 配方名)。map_cloning 另见 MAP_CLONE。
pub const TRANSMUTE: &[(i32, i32, i32, i32, &str)] = &[
    (TAG_BUNDLES, ITEM_BLACK_DYE, ITEM_BLACK_BUNDLE, 1, "black_bundle"),
    (TAG_SHULKER_BOXES, ITEM_BLACK_DYE, ITEM_BLACK_SHULKER_BOX, 1, "black_shulker_box"),
    (TAG_BUNDLES, ITEM_BLUE_DYE, ITEM_BLUE_BUNDLE, 1, "blue_bundle"),
    (TAG_SHULKER_BOXES, ITEM_BLUE_DYE, ITEM_BLUE_SHULKER_BOX, 1, "blue_shulker_box"),
    (TAG_BUNDLES, ITEM_BROWN_DYE, ITEM_BROWN_BUNDLE, 1, "brown_bundle"),
    (TAG_SHULKER_BOXES, ITEM_BROWN_DYE, ITEM_BROWN_SHULKER_BOX, 1, "brown_shulker_box"),
    (TAG_BUNDLES, ITEM_CYAN_DYE, ITEM_CYAN_BUNDLE, 1, "cyan_bundle"),
    (TAG_SHULKER_BOXES, ITEM_CYAN_DYE, ITEM_CYAN_SHULKER_BOX, 1, "cyan_shulker_box"),
    (TAG_BUNDLES, ITEM_GRAY_DYE, ITEM_GRAY_BUNDLE, 1, "gray_bundle"),
    (TAG_SHULKER_BOXES, ITEM_GRAY_DYE, ITEM_GRAY_SHULKER_BOX, 1, "gray_shulker_box"),
    (TAG_BUNDLES, ITEM_GREEN_DYE, ITEM_GREEN_BUNDLE, 1, "green_bundle"),
    (TAG_SHULKER_BOXES, ITEM_GREEN_DYE, ITEM_GREEN_SHULKER_BOX, 1, "green_shulker_box"),
    (TAG_BUNDLES, ITEM_LIGHT_BLUE_DYE, ITEM_LIGHT_BLUE_BUNDLE, 1, "light_blue_bundle"),
    (TAG_SHULKER_BOXES, ITEM_LIGHT_BLUE_DYE, ITEM_LIGHT_BLUE_SHULKER_BOX, 1, "light_blue_shulker_box"),
    (TAG_BUNDLES, ITEM_LIGHT_GRAY_DYE, ITEM_LIGHT_GRAY_BUNDLE, 1, "light_gray_bundle"),
    (TAG_SHULKER_BOXES, ITEM_LIGHT_GRAY_DYE, ITEM_LIGHT_GRAY_SHULKER_BOX, 1, "light_gray_shulker_box"),
    (TAG_BUNDLES, ITEM_LIME_DYE, ITEM_LIME_BUNDLE, 1, "lime_bundle"),
    (TAG_SHULKER_BOXES, ITEM_LIME_DYE, ITEM_LIME_SHULKER_BOX, 1, "lime_shulker_box"),
    (TAG_BUNDLES, ITEM_MAGENTA_DYE, ITEM_MAGENTA_BUNDLE, 1, "magenta_bundle"),
    (TAG_SHULKER_BOXES, ITEM_MAGENTA_DYE, ITEM_MAGENTA_SHULKER_BOX, 1, "magenta_shulker_box"),
    (TAG_BUNDLES, ITEM_ORANGE_DYE, ITEM_ORANGE_BUNDLE, 1, "orange_bundle"),
    (TAG_SHULKER_BOXES, ITEM_ORANGE_DYE, ITEM_ORANGE_SHULKER_BOX, 1, "orange_shulker_box"),
    (TAG_BUNDLES, ITEM_PINK_DYE, ITEM_PINK_BUNDLE, 1, "pink_bundle"),
    (TAG_SHULKER_BOXES, ITEM_PINK_DYE, ITEM_PINK_SHULKER_BOX, 1, "pink_shulker_box"),
    (TAG_BUNDLES, ITEM_PURPLE_DYE, ITEM_PURPLE_BUNDLE, 1, "purple_bundle"),
    (TAG_SHULKER_BOXES, ITEM_PURPLE_DYE, ITEM_PURPLE_SHULKER_BOX, 1, "purple_shulker_box"),
    (TAG_BUNDLES, ITEM_RED_DYE, ITEM_RED_BUNDLE, 1, "red_bundle"),
    (TAG_SHULKER_BOXES, ITEM_RED_DYE, ITEM_RED_SHULKER_BOX, 1, "red_shulker_box"),
    (TAG_BUNDLES, ITEM_WHITE_DYE, ITEM_WHITE_BUNDLE, 1, "white_bundle"),
    (TAG_SHULKER_BOXES, ITEM_WHITE_DYE, ITEM_WHITE_SHULKER_BOX, 1, "white_shulker_box"),
    (TAG_BUNDLES, ITEM_YELLOW_DYE, ITEM_YELLOW_BUNDLE, 1, "yellow_bundle"),
    (TAG_SHULKER_BOXES, ITEM_YELLOW_DYE, ITEM_YELLOW_SHULKER_BOX, 1, "yellow_shulker_box"),
];
/// 地图复制：(可复制图 tag, 空图, 最少, 最多)；产物=同图，数量=1+空图数。
pub const MAP_CLONE: (i32, i32, i32, i32) = (TAG_CLONABLE_MAPS, ITEM_MAP, 1, 8);
/// 染色配方：(目标, 产物, 配方名)；染料统一走 DYE_TAG。
pub const DYE_TARGETS: &[(i32, i32, &str)] = &[
    (ITEM_LEATHER_BOOTS, ITEM_LEATHER_BOOTS, "leather_boots_dyed"),
    (ITEM_LEATHER_CHESTPLATE, ITEM_LEATHER_CHESTPLATE, "leather_chestplate_dyed"),
    (ITEM_LEATHER_HELMET, ITEM_LEATHER_HELMET, "leather_helmet_dyed"),
    (ITEM_LEATHER_HORSE_ARMOR, ITEM_LEATHER_HORSE_ARMOR, "leather_horse_armor_dyed"),
    (ITEM_LEATHER_LEGGINGS, ITEM_LEATHER_LEGGINGS, "leather_leggings_dyed"),
    (ITEM_WOLF_ARMOR, ITEM_WOLF_ARMOR, "wolf_armor_dyed"),
];
pub const DYE_TAG: i32 = TAG_DYES;
/// 毒箭：(箭, 滞留瓶, 产物, 数量)。
pub const IMBUE: (i32, i32, i32, i32) = (ITEM_ARROW, ITEM_LINGERING_POTION, ITEM_TIPPED_ARROW, 8);
/// 旗复制：同色旗颜色表（16 色，参数规则：2 面同色旗 -> 2 面同色旗）。
pub const BANNER_COLORS: &[i32] = &[
    ITEM_BLACK_BANNER, ITEM_BLUE_BANNER, ITEM_BROWN_BANNER, ITEM_CYAN_BANNER, ITEM_GRAY_BANNER, ITEM_GREEN_BANNER, ITEM_LIGHT_BLUE_BANNER, ITEM_LIGHT_GRAY_BANNER, ITEM_LIME_BANNER, ITEM_MAGENTA_BANNER, ITEM_ORANGE_BANNER, ITEM_PINK_BANNER, ITEM_PURPLE_BANNER, ITEM_RED_BANNER, ITEM_WHITE_BANNER, ITEM_YELLOW_BANNER,
];
/// 饰纹陶罐四槽料（back/front/left/right，均为同 tag）。
pub const DECORATED: [i32; 4] = [TAG_DECORATED_POT_INGREDIENTS, TAG_DECORATED_POT_INGREDIENTS, TAG_DECORATED_POT_INGREDIENTS, TAG_DECORATED_POT_INGREDIENTS];
/// 烟花火箭：(火药, 纸, 星，纸为必备，星可选）-> 火箭×3。
pub const ROCKET: (i32, i32, i32, i32, i32) = (ITEM_GUNPOWDER, ITEM_PAPER, ITEM_FIREWORK_STAR, ITEM_FIREWORK_ROCKET, 3);
/// 烟花之星：(染料, 火药, [形状料…], 光尘/钻石, 荧石, 产物）。
pub const STAR_DYE: i32 = TAG_DYES;
pub const STAR_FUEL: i32 = ITEM_GUNPOWDER;
pub const STAR_SHAPES: &[i32] = &[ITEM_FEATHER, TAG_SKULLS, ITEM_FIRE_CHARGE, ITEM_GOLD_NUGGET];
pub const STAR_TRAIL: i32 = ITEM_DIAMOND;
pub const STAR_TWINKLE: i32 = ITEM_GLOWSTONE_DUST;
pub const STAR_OUT: i32 = ITEM_FIREWORK_STAR;
/// 星渐变：(星, 染料, 产物）。
pub const FADE: (i32, i32, i32) = (ITEM_FIREWORK_STAR, TAG_DYES, ITEM_FIREWORK_STAR);
/// 地图扩展：(可扩展图 tag, 纸）-> 同图×1（缩放等级无 NBT 口径，按原样返图）。
pub const MAPEXT: (i32, i32) = (TAG_EXTENDABLE_MAPS, ITEM_PAPER);
/// 盾徽：(盾, 旗 tag, 产物盾）。
pub const SHIELD: (i32, i32, i32) = (ITEM_SHIELD, TAG_BANNERS, ITEM_SHIELD);
/// 书复制：(成书, 可书写书 tag, 产物成书）；源书不消耗（原版抄写口径）。
pub const BOOK: (i32, i32, i32) = (ITEM_WRITTEN_BOOK, TAG_BOOK_CLONING_TARGET, ITEM_WRITTEN_BOOK);
// === GEN-TABLES-END ===


/// P73 手写区（非生成）：特殊匹配器 + 消耗口径。
///
/// 口径（26.3 jar 反编译，见 HANDOFF §5.61）：
/// - 定形（shaped-like，需 3x3 精确位置，2x2 背包格永远不命中）：
///   imbue（中央滞留瓶 + 环箭 8，`ImbueRecipe.matches` 要求 width=height=3 且
///   中央为 source）、decorated（菱形 back=(1,0)/left=(0,1)/right=(2,1)/
///   front=(1,2)，`DecoratedPotRecipe.matches` 按 `(x,y)` 取格）、mapext
///   （纸 `###/#x#/`###，中央成图，`MapExtendingRecipe.pattern`）。
/// - 无序（shapeless-like，多重集，2x2/3x3 通用，线性 `getItem(I)` 遍历）：
///   transmute（含 map_cloning）/dye/banner/rocket/star/fade/shield/book/repair。
/// - 格计数（jar 按非空格计数，不按件数）：rocket 纸槽恰 1/火药槽 1..3/星槽任意；
///   star 火药槽恰 1/染料槽≥1/形状·径迹·闪烁槽各≤1；book 成书槽恰 1 + 空书槽≥1
///   （产物数=空书槽数，源书不消耗）；repair 两槽同物且每槽恰 1 件。
/// 命中返回产物 + 逐格扣数（每槽扣 1 件，原版逐槽 shrink 口径；map_cloning 例外，
/// 整叠扣、产物=1+空图件数）；无命中返回 None（调用方回落 vanilla，绝不吞料）。
/// MVP 残留（Slot 无 component codec，见 §5.58/§5.61）：耐久/附魔合并、旗图案/
/// 旗图案/盾徽转移、地图缩放等级、药水/烟火 NBT、成书代数范围均不跟踪，只做合二为一/
/// 原样返图；repair 不校验可修理组件（同物双 1 件即合，2 泥土亦合，文档化放宽）；
/// banner 不校验空白/图案面（同色双旗即复制）；dye 不校验 DYE 组件。

/// 特殊命中：产物 + 逐格扣数（(格下标, 扣数)）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecialHit {
    pub output: (i32, i32),
    pub takes: Vec<(usize, i32)>,
    pub name: &'static str,
}

fn tag_members(tag_id: i32) -> &'static [i32] {
    if tag_id >= 0 {
        return &[];
    }
    SPECIAL_TAGS.get((-tag_id - 1) as usize).copied().unwrap_or(&[])
}

fn accepts(need: i32, have: i32) -> bool {
    if need >= 0 {
        need == have
    } else {
        tag_members(need).contains(&have)
    }
}

fn occupied(grid: &[Option<(i32, i32)>]) -> Vec<(usize, i32, i32)> {
    grid.iter().enumerate().filter_map(|(i, s)| s.map(|(id, c)| (i, id, c))).collect()
}

/// 逐格扣数（takes 为 (下标, 扣数)；扣完为 0 则清空）。扣数不足返回 false（不改格）。
pub fn consume_special(grid: &mut [Option<(i32, i32)>], hit: &SpecialHit) -> bool {
    for (idx, take) in &hit.takes {
        match grid[*idx] {
            Some((_, c)) if c >= *take => {}
            _ => return false,
        }
    }
    for (idx, take) in &hit.takes {
        match grid[*idx] {
            Some((id, c)) if c > *take => grid[*idx] = Some((id, c - take)),
            _ => grid[*idx] = None,
        }
    }
    true
}

fn match_transmute(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    if occ.len() != 2 {
        return None;
    }
    // 地图复制优先（输入为 clonable + 空图 1..8 张 -> 同图 1+n 张）。
    let (in_need, mat_item, mn, mx) = MAP_CLONE;
    let mut empties = 0;
    let mut filled = None;
    for (idx, id, c) in occ {
        if accepts(in_need, *id) && filled.is_none() {
            filled = Some((*idx, *id, *c));
        } else if *id == mat_item {
            empties += *c;
        } else {
            empties = -999;
        }
    }
    if let Some((fidx, fid, _)) = filled {
        if empties >= mn && empties <= mx {
            let takes: Vec<(usize, i32)> = occ.iter().map(|(i, _, c)| (*i, *c)).collect();
            let _ = fidx;
            return Some(SpecialHit {
                output: (fid, 1 + empties),
                takes,
                name: "map_cloning",
            });
        }
    }
    // 普通转化：输入×1 + 材料×1 -> 产物×count。
    for (t_in, t_mat, out, count, name) in TRANSMUTE {
        let mut take_in = None;
        let mut take_mat = None;
        for (idx, id, c) in occ {
            if take_in.is_none() && accepts(*t_in, *id) && *c >= 1 {
                take_in = Some((*idx, *id));
            } else if take_mat.is_none() && accepts(*t_mat, *id) && *c >= 1 {
                take_mat = Some((*idx, *id));
            } else {
                take_in = None;
                take_mat = None;
                break;
            }
        }
        match (take_in, take_mat) {
            (Some((ii, _)), Some((mi, _))) if ii != mi => {
                return Some(SpecialHit { output: (*out, *count), takes: vec![(ii, 1), (mi, 1)], name })
            }
            _ => {}
        }
    }
    None
}

fn match_dye(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    if occ.len() < 2 {
        return None;
    }
    for (tgt, out, name) in DYE_TARGETS {
        let mut take_tgt = None;
        let mut dye_takes = Vec::new();
        let mut ok = true;
        for (idx, id, c) in occ {
            if take_tgt.is_none() && *id == *tgt && *c >= 1 {
                take_tgt = Some(*idx);
            } else if accepts(DYE_TAG, *id) && *c >= 1 {
                dye_takes.push((*idx, 1));
            } else {
                ok = false;
                break;
            }
        }
        if ok {
            if let Some(ti) = take_tgt {
                if !dye_takes.is_empty() {
                    let mut takes = vec![(ti, 1)];
                    takes.extend(dye_takes);
                    return Some(SpecialHit { output: (*out, 1), takes, name });
                }
            }
        }
    }
    None
}

fn match_imbue(grid: &[Option<(i32, i32)>]) -> Option<SpecialHit> {
    // jar ImbueRecipe.matches（定形 3x3）：width=height=3、9 格全非空，
    // 中央 (1,1)=idx4 为 source（滞留瓶），其余 8 格为 material（箭）。
    if grid.len() != 9 {
        return None;
    }
    let (mat, src, out, count) = IMBUE;
    let mut takes = Vec::with_capacity(9);
    for (idx, slot) in grid.iter().enumerate() {
        let Some((id, c)) = slot else { return None };
        if *c < 1 {
            return None;
        }
        if idx == 4 {
            if *id != src {
                return None;
            }
        } else if *id != mat {
            return None;
        }
        takes.push((idx, 1));
    }
    Some(SpecialHit { output: (out, count), takes, name: "tipped_arrow" })
}

fn match_banner(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    if occ.len() != 2 {
        return None;
    }
    let (a, b) = (occ[0], occ[1]);
    if a.1 == b.1 && BANNER_COLORS.contains(&a.1) && a.2 >= 1 && b.2 >= 1 {
        return Some(SpecialHit {
            output: (a.1, 2),
            takes: vec![(a.0, 1), (b.0, 1)],
            name: "banner_duplicate",
        });
    }
    None
}

fn match_decorated(grid: &[Option<(i32, i32)>]) -> Option<SpecialHit> {
    // jar DecoratedPotRecipe.matches（定形 3x3 菱形）：width=height=3 且恰 4 料，
    // back=(1,0)=idx1、left=(0,1)=idx3、right=(2,1)=idx5、front=(1,2)=idx7。
    if grid.len() != 9 {
        return None;
    }
    const NEED_IDX: [usize; 4] = [1, 3, 5, 7];
    let mut takes = Vec::with_capacity(4);
    for (idx, slot) in grid.iter().enumerate() {
        match slot {
            Some((id, c)) => {
                if !NEED_IDX.contains(&idx) {
                    return None;
                }
                if *c < 1 || !DECORATED.iter().any(|need| accepts(*need, *id)) {
                    return None;
                }
                takes.push((idx, 1));
            }
            None => {
                if NEED_IDX.contains(&idx) {
                    return None;
                }
            }
        }
    }
    let decorated_pot = ITEM_DECORATED_POT;
    Some(SpecialHit {
        output: (decorated_pot, 1),
        takes,
        name: "decorated_pot",
    })
}

fn match_rocket(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    // jar FireworkRocketRecipe.matches（无序）：纸槽恰 1、火药槽 1..3（按槽计数，
    // 非件数），其余槽须为星；每槽扣 1（原版逐槽 shrink 口径）。
    let (fuel, shell, star_item, out, count) = ROCKET;
    let mut shells = 0;
    let mut powders = 0;
    for (_, id, _) in occ {
        if *id == shell {
            shells += 1;
        } else if *id == fuel {
            powders += 1;
        } else if *id != star_item {
            return None;
        }
    }
    if shells != 1 || powders < 1 || powders > 3 {
        return None;
    }
    let takes: Vec<(usize, i32)> = occ.iter().map(|(i, _, _)| (*i, 1)).collect();
    Some(SpecialHit { output: (out, count), takes, name: "firework_rocket" })
}

fn match_star(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    // jar FireworkStarRecipe.matches（无序，按槽计数）：火药槽恰 1、染料槽≥1、
    // 形状/径迹/闪烁槽各≤1；其余一律不命中。每槽扣 1。
    let mut fuels = 0;
    let mut dyes = 0;
    let mut shapes = 0;
    let mut trails = 0;
    let mut twinkles = 0;
    for (_, id, _) in occ {
        if *id == STAR_FUEL {
            fuels += 1;
        } else if accepts(STAR_DYE, *id) {
            dyes += 1;
        } else if STAR_SHAPES.iter().any(|need| accepts(*need, *id)) {
            shapes += 1;
        } else if *id == STAR_TRAIL {
            trails += 1;
        } else if *id == STAR_TWINKLE {
            twinkles += 1;
        } else {
            return None;
        }
    }
    if fuels != 1 || dyes < 1 || shapes > 1 || trails > 1 || twinkles > 1 {
        return None;
    }
    let takes: Vec<(usize, i32)> = occ.iter().map(|(i, _, _)| (*i, 1)).collect();
    Some(SpecialHit { output: (STAR_OUT, 1), takes, name: "firework_star" })
}

fn match_fade(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    if occ.len() != 2 {
        return None;
    }
    let (tgt, dye, out) = FADE;
    let mut take_t = None;
    let mut take_d = None;
    for (idx, id, c) in occ {
        if take_t.is_none() && *id == tgt && *c >= 1 {
            take_t = Some(*idx);
        } else if take_d.is_none() && accepts(dye, *id) && *c >= 1 {
            take_d = Some(*idx);
        } else {
            return None;
        }
    }
    match (take_t, take_d) {
        (Some(ti), Some(di)) if ti != di => {
            Some(SpecialHit { output: (out, 1), takes: vec![(ti, 1), (di, 1)], name: "firework_star_fade" })
        }
        _ => None,
    }
}

fn match_mapext(grid: &[Option<(i32, i32)>]) -> Option<SpecialHit> {
    // jar MapExtendingRecipe（定形 3x3）：pattern `###/#x#/`###，中央成图、
    // 其余 8 格纸，9 格全非空。原版产物=同图缩放+1（MAP_POST_PROCESSING.SCALE，
    // 无 NBT 跟踪，按原样返图，残留见 §5.61）。
    if grid.len() != 9 {
        return None;
    }
    let (map_need, paper) = MAPEXT;
    let mut center = None;
    let mut takes = Vec::with_capacity(9);
    for (idx, slot) in grid.iter().enumerate() {
        let Some((id, _)) = slot else { return None };
        if idx == 4 {
            if !accepts(map_need, *id) {
                return None;
            }
            center = Some(*id);
        } else if *id != paper {
            return None;
        }
        takes.push((idx, 1));
    }
    let fid = center?;
    Some(SpecialHit { output: (fid, 1), takes, name: "map_extending" })
}

fn match_repair(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    if occ.len() != 2 {
        return None;
    }
    let (a, b) = (occ[0], occ[1]);
    // jar RepairItemRecipe.canCombine（无序）：同物、每槽恰 1 件，且双方须带
    // MAX_DAMAGE + DAMAGE 组件。Slot 无 component 解码，组件项无法校验
    // （残留 §5.61，宁可放宽不错杀）；只收紧件数口径（原版 count==1）。
    // 耐久/附魔合并算法同样无 NBT 口径，合二为一（残留）。
    if a.1 == b.1 && a.2 == 1 && b.2 == 1 {
        // 排除 banner（走复制规则）与 transmute/dye 已命中形状：调用方顺序保证。
        return Some(SpecialHit {
            output: (a.1, 1),
            takes: vec![(a.0, 1), (b.0, 1)],
            name: "repair_item",
        });
    }
    None
}

fn match_shield(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    if occ.len() != 2 {
        return None;
    }
    let (tgt, banner_need, out) = SHIELD;
    let mut take_s = None;
    let mut take_b = None;
    for (idx, id, c) in occ {
        if take_s.is_none() && *id == tgt && *c >= 1 {
            take_s = Some(*idx);
        } else if take_b.is_none() && accepts(banner_need, *id) && *c >= 1 {
            take_b = Some(*idx);
        } else {
            return None;
        }
    }
    match (take_s, take_b) {
        (Some(si), Some(bi)) if si != bi => {
            Some(SpecialHit { output: (out, 1), takes: vec![(si, 1), (bi, 1)], name: "shield_decoration" })
        }
        _ => None,
    }
}

fn match_book(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    // jar BookCloningRecipe.matches（无序）：成书槽恰 1（须带 WRITTEN_BOOK_CONTENT
    // 且代数在允许范围，无 NBT 跟踪，残留）+ 空书槽≥1；其余不允许。
    // jar assemble：产物数=空书槽数（`createWithOriginalComponents(result, book,
    // 空书槽数-1)` 即 result.count + 槽数 - 1 = 槽数）；源书不消耗（原版抄写口径）。
    let (src, mat_need, out) = BOOK;
    let mut written = 0;
    let mut blanks = 0;
    for (_, id, _) in occ {
        if *id == src {
            written += 1;
        } else if accepts(mat_need, *id) {
            blanks += 1;
        } else {
            return None;
        }
    }
    if written != 1 || blanks < 1 {
        return None;
    }
    let takes: Vec<(usize, i32)> = occ
        .iter()
        .filter(|(_, id, _)| accepts(mat_need, *id))
        .map(|(i, _, _)| (*i, 1))
        .collect();
    Some(SpecialHit { output: (out, blanks), takes, name: "book_cloning" })
}

/// 特殊合成总入口（vanilla 未命中时的回落分支；定形类要求 3x3 切片，
/// 无序类 2x2/3x3 通用，见本文件 P73 口径说明）。
/// 顺序： imbue/decorated/rocket/star/fade/mapext/map_clone/transmute/dye/
/// banner/shield/book/repair（repair 最末，避免吞掉同物双件的其它规则）。
pub fn match_special(grid: &[Option<(i32, i32)>]) -> Option<SpecialHit> {
    let occ = occupied(grid);
    if occ.is_empty() {
        return None;
    }
    match_imbue(grid)
        .or_else(|| match_decorated(grid))
        .or_else(|| match_rocket(&occ))
        .or_else(|| match_star(&occ))
        .or_else(|| match_fade(&occ))
        .or_else(|| match_mapext(grid))
        .or_else(|| match_transmute(&occ))
        .or_else(|| match_dye(&occ))
        .or_else(|| match_banner(&occ))
        .or_else(|| match_shield(&occ))
        .or_else(|| match_book(&occ))
        .or_else(|| match_repair(&occ))
}

/// P73：特殊 SHIFT 补料谓词。锁定命中（`name` + 产物 `out_id`）后，空格按位接受：
/// 定形类按槽位角色接受（imbue 中央滞留瓶/环箭；decorated 仅菱形四槽；
/// mapext 中央成图/环纸）；无序类接受该类任意料（重匹配兜底结构校验）。
/// book 只补空书（源书不消耗，不补第二本成书）。
pub fn special_refill_accept(name: &str, out_id: i32, idx: usize, id: i32) -> bool {
    match name {
        "tipped_arrow" => {
            if idx == 4 {
                id == IMBUE.1
            } else {
                id == IMBUE.0
            }
        }
        "decorated_pot" => {
            matches!(idx, 1 | 3 | 5 | 7) && DECORATED.iter().any(|need| accepts(*need, id))
        }
        "map_extending" => {
            if idx == 4 {
                id == out_id
            } else {
                id == MAPEXT.1
            }
        }
        "map_cloning" => accepts(MAP_CLONE.0, id) || id == MAP_CLONE.1,
        "banner_duplicate" => id == out_id,
        "repair_item" => id == out_id,
        "firework_rocket" => {
            let (fuel, shell, star_item, _, _) = ROCKET;
            id == fuel || id == shell || id == star_item
        }
        "firework_star" => {
            id == STAR_FUEL
                || accepts(STAR_DYE, id)
                || STAR_SHAPES.iter().any(|need| accepts(*need, id))
                || id == STAR_TRAIL
                || id == STAR_TWINKLE
        }
        "firework_star_fade" => id == FADE.0 || accepts(FADE.1, id),
        "shield_decoration" => id == SHIELD.0 || accepts(SHIELD.1, id),
        "book_cloning" => accepts(BOOK.1, id),
        _ => {
            // transmute32/dye6：按配方名回查生成行。
            if let Some((t_in, t_mat, _, _, _)) = TRANSMUTE.iter().find(|r| r.4 == name) {
                accepts(*t_in, id) || accepts(*t_mat, id)
            } else if let Some((tgt, _, _)) = DYE_TARGETS.iter().find(|r| r.2 == name) {
                id == *tgt || accepts(DYE_TAG, id)
            } else {
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn id(name: &str) -> i32 {
        mc_registry::item_id(name).unwrap() as i32
    }
    fn grid4(cells: &[Option<(i32, i32)>]) -> Vec<Option<(i32, i32)>> {
        let mut g = vec![None; 4];
        for (i, c) in cells.iter().enumerate() {
            g[i] = *c;
        }
        g
    }
    fn grid9(cells: &[(usize, Option<(i32, i32)>)]) -> Vec<Option<(i32, i32)>> {
        let mut g = vec![None; 9];
        for (i, c) in cells {
            g[*i] = *c;
        }
        g
    }
    #[test]
    fn special_covers_jar_truth() {
        assert_eq!(TRANSMUTE.len(), 32, "P69 transmute（除 map_cloning）行数");
        assert_eq!(DYE_TARGETS.len(), 6, "P69 dye 目标数");
        assert_eq!(BANNER_COLORS.len(), 16, "P69 banner 颜色数");
        assert_eq!(MAP_CLONE.2, 1);
        assert_eq!(MAP_CLONE.3, 8);
        // bundle 染色：黑 bundle + 黑染料 -> 黑 bundle（无序，换位仍命中）。
        let g = grid4(&[Some((id("minecraft:black_dye"), 1)), Some((id("minecraft:black_bundle"), 1))]);
        let hit = match_special(&g).expect("black bundle transmute");
        assert_eq!(hit.output, (id("minecraft:black_bundle"), 1));
        // 皮革靴 + 红染料 -> 皮革靴。
        let g = grid4(&[Some((id("minecraft:leather_boots"), 1)), Some((id("minecraft:red_dye"), 1))]);
        let hit = match_special(&g).expect("leather dye");
        assert_eq!(hit.output, (id("minecraft:leather_boots"), 1));
        // 盾 + 白旗 -> 盾（无序，换位仍命中）。
        let g = grid4(&[Some((id("minecraft:white_banner"), 1)), Some((id("minecraft:shield"), 1))]);
        let hit = match_special(&g).expect("shield deco");
        assert_eq!(hit.output, (id("minecraft:shield"), 1));
        // 两把同剑（每把 1 件）-> 修一件。
        let g = grid4(&[Some((id("minecraft:iron_sword"), 1)), Some((id("minecraft:iron_sword"), 1))]);
        let hit = match_special(&g).expect("repair");
        assert_eq!(hit.output, (id("minecraft:iron_sword"), 1));
        // 同色双旗 -> 双旗（复制，无序）。
        let g = grid4(&[Some((id("minecraft:red_banner"), 1)), Some((id("minecraft:red_banner"), 1))]);
        let hit = match_special(&g).expect("banner dup");
        assert_eq!(hit.output, (id("minecraft:red_banner"), 2));
        // 火箭：纸 + 火药 -> 火箭×3（无序）。
        let g = grid4(&[Some((id("minecraft:gunpowder"), 1)), Some((id("minecraft:paper"), 1))]);
        let hit = match_special(&g).expect("rocket");
        assert_eq!(hit.output, (id("minecraft:firework_rocket"), 3));
        // vanilla 形状不受影响：单木板无特殊命中。
        let g = grid4(&[Some((id("minecraft:oak_planks"), 1))]);
        assert!(match_special(&g).is_none());
        // 空格无命中。
        let g: Vec<Option<(i32, i32)>> = vec![None; 9];
        assert!(match_special(&g).is_none());
    }
    #[test]
    fn special_imbue_is_shaped() {
        let arrow = id("minecraft:arrow");
        let pot = id("minecraft:lingering_potion");
        // 定形：中央滞留瓶 + 环箭 8 -> 毒箭 8。
        let mut cells = vec![];
        for i in 0..9 {
            cells.push((i, Some((if i == 4 { pot } else { arrow }, 1))));
        }
        let g = grid9(&cells);
        let hit = match_special(&g).expect("imbue shaped");
        assert_eq!(hit.output, (id("minecraft:tipped_arrow"), 8));
        assert_eq!(hit.takes.len(), 9);
        // 错序反例：滞留瓶放角落 -> 无命中。
        let mut cells = vec![];
        for i in 0..9 {
            cells.push((i, Some((if i == 0 { pot } else { arrow }, 1))));
        }
        assert!(match_special(&grid9(&cells)).is_none(), "potion must be center");
        // 2x2 背包格永远不命中（原版要工作台）。
        let g = grid4(&[
            Some((arrow, 4)),
            Some((arrow, 4)),
            Some((pot, 1)),
            None,
        ]);
        assert!(match_special(&g).is_none(), "imbue needs 3x3");
    }
    #[test]
    fn special_decorated_is_shaped_diamond() {
        let brick = id("minecraft:brick");
        // 定形菱形 back=1/left=3/right=5/front=7。
        let g = grid9(&[
            (1, Some((brick, 1))),
            (3, Some((brick, 1))),
            (5, Some((brick, 1))),
            (7, Some((brick, 1))),
        ]);
        let hit = match_special(&g).expect("decorated diamond");
        assert_eq!(hit.output, (id("minecraft:decorated_pot"), 1));
        // 错序反例：四角放料 -> 无命中。
        let g = grid9(&[
            (0, Some((brick, 1))),
            (2, Some((brick, 1))),
            (6, Some((brick, 1))),
            (8, Some((brick, 1))),
        ]);
        assert!(match_special(&g).is_none(), "sherds must be diamond");
        // 2x2 四料 -> 无命中。
        let g = grid4(&[
            Some((brick, 1)),
            Some((brick, 1)),
            Some((brick, 1)),
            Some((brick, 1)),
        ]);
        assert!(match_special(&g).is_none(), "decorated needs 3x3");
    }
    #[test]
    fn special_mapext_is_shaped_and_returns_same_map() {
        let filled = id("minecraft:filled_map");
        let paper = id("minecraft:paper");
        let mut cells = vec![];
        for i in 0..9 {
            cells.push((i, Some((if i == 4 { filled } else { paper }, 1))));
        }
        let g = grid9(&cells);
        let hit = match_special(&g).expect("map extending shaped");
        // 原样返图（缩放等级无 NBT 口径，残留）。
        assert_eq!(hit.output, (filled, 1));
        assert_eq!(hit.takes.len(), 9);
        // 错序反例：中央放纸 -> 无命中。
        let mut cells = vec![];
        for i in 0..9 {
            cells.push((i, Some((if i == 4 { paper } else { filled }, 1))));
        }
        assert!(match_special(&grid9(&cells)).is_none(), "map must be center");
        // 2x2 成图 + 纸 -> 无命中（原版要工作台）。
        let g = grid4(&[Some((filled, 1)), Some((paper, 1))]);
        assert!(match_special(&g).is_none(), "mapext needs 3x3");
    }
    #[test]
    fn special_rocket_counts_slots() {
        let paper = id("minecraft:paper");
        let powder = id("minecraft:gunpowder");
        let star = id("minecraft:firework_star");
        // 纸 + 2 火药槽 + 星 -> 命中。
        let g = grid4(&[Some((paper, 1)), Some((powder, 2)), Some((powder, 1))]);
        let hit = match_special(&g).expect("rocket 2 powder slots");
        assert_eq!(hit.output, (id("minecraft:firework_rocket"), 3));
        // 双纸槽 -> 无命中（jar 纸恰 1 槽）。
        let g = grid4(&[Some((paper, 1)), Some((paper, 1)), Some((powder, 1))]);
        assert!(match_special(&g).is_none(), "exactly one paper slot");
        // 4 火药槽 -> 无命中（jar 火药槽 ≤3）。
        let g = grid9(&[
            (0, Some((paper, 1))),
            (1, Some((powder, 1))),
            (2, Some((powder, 1))),
            (3, Some((powder, 1))),
            (4, Some((powder, 1))),
        ]);
        assert!(match_special(&g).is_none(), "at most 3 powder slots");
        // 星可选：纸 + 火药 + 星 -> 命中。
        let g = grid4(&[Some((paper, 1)), Some((powder, 1)), Some((star, 1))]);
        assert!(match_special(&g).is_some(), "star is optional extra");
    }
    #[test]
    fn special_star_counts_slots() {
        let fuel = id("minecraft:gunpowder");
        let dye = id("minecraft:red_dye");
        let feather = id("minecraft:feather");
        // 火药 + 染料 + 羽毛 -> 命中。
        let g = grid4(&[Some((fuel, 1)), Some((dye, 1)), Some((feather, 1))]);
        let hit = match_special(&g).expect("star");
        assert_eq!(hit.output, (id("minecraft:firework_star"), 1));
        // 形状走 tag（骷髅头 skulls tag）-> 命中。
        let skull = id("minecraft:skeleton_skull");
        let g = grid4(&[Some((fuel, 1)), Some((dye, 1)), Some((skull, 1))]);
        assert!(match_special(&g).is_some(), "skull shape via tag");
        // 双火药槽 -> 无命中。
        let g = grid4(&[Some((fuel, 1)), Some((fuel, 1)), Some((dye, 1))]);
        assert!(match_special(&g).is_none(), "exactly one fuel slot");
        // 无染料 -> 无命中。
        let g = grid4(&[Some((fuel, 1)), Some((feather, 1))]);
        assert!(match_special(&g).is_none(), "dye required");
        // 双形状 -> 无命中。
        let g = grid9(&[
            (0, Some((fuel, 1))),
            (1, Some((dye, 1))),
            (2, Some((feather, 1))),
            (3, Some((id("minecraft:fire_charge"), 1))),
        ]);
        assert!(match_special(&g).is_none(), "at most one shape");
    }
    #[test]
    fn special_fade_book_repair_transfer() {
        // 渐变：星 + 染料（无序）。
        let g = grid4(&[
            Some((id("minecraft:green_dye"), 1)),
            Some((id("minecraft:firework_star"), 1)),
        ]);
        let hit = match_special(&g).expect("fade");
        assert_eq!(hit.output, (id("minecraft:firework_star"), 1));
        // 双染料 -> 无命中。
        let g = grid4(&[
            Some((id("minecraft:green_dye"), 1)),
            Some((id("minecraft:red_dye"), 1)),
        ]);
        assert!(match_special(&g).is_none());
        // 书：1 成书 + 2 空书 -> 2 成书，只扣空书。
        let g = grid4(&[
            Some((id("minecraft:written_book"), 1)),
            Some((id("minecraft:writable_book"), 1)),
            Some((id("minecraft:writable_book"), 3)),
        ]);
        let hit = match_special(&g).expect("book cloning x2");
        assert_eq!(hit.output, (id("minecraft:written_book"), 2));
        assert_eq!(hit.takes.len(), 2);
        // 双成书 -> repair 命中（合二为一；原版书无耐久不命中，此处为 Slot 无组件
        // 口径下的文档化放宽，见文件头残留说明）。
        let g = grid4(&[
            Some((id("minecraft:written_book"), 1)),
            Some((id("minecraft:written_book"), 1)),
        ]);
        let hit = match_special(&g).expect("double written falls to repair");
        assert_eq!(hit.name, "repair_item");
        // 修理：2 件叠 + 1 件 -> 无命中（jar 每槽恰 1 件）。
        let g = grid4(&[
            Some((id("minecraft:iron_sword"), 2)),
            Some((id("minecraft:iron_sword"), 1)),
        ]);
        assert!(match_special(&g).is_none(), "repair needs count==1 each");
        // 地图复制：1 成图 + 3 空图（整叠）-> 4 成图。
        let g = grid4(&[
            Some((id("minecraft:filled_map"), 1)),
            Some((id("minecraft:map"), 3)),
        ]);
        let hit = match_special(&g).expect("map cloning");
        assert_eq!(hit.output, (id("minecraft:filled_map"), 4));
    }
}
