//! stonecutting: P67 切石机配方表（scripts/gen_stonecutting.py 从 jar 直提数据生成；勿手改）。
//! 输入均为单物品（26.3 实测 351 条零 tag），`input` -> `(output, count)`。

use crate::registry_id;

// === GEN-CONSTS-START === (scripts/gen_stonecutting.py 生成；勿手改)
const ITEM_ANDESITE: i32 = registry_id(mc_registry::ITEMS, "minecraft:andesite") as i32; // 6
const ITEM_ANDESITE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:andesite_slab") as i32; // 815
const ITEM_ANDESITE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:andesite_stairs") as i32; // 798
const ITEM_ANDESITE_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:andesite_wall") as i32; // 541
const ITEM_BASALT: i32 = registry_id(mc_registry::ITEMS, "minecraft:basalt") as i32; // 436
const ITEM_BLACK_CONCRETE: i32 = registry_id(mc_registry::ITEMS, "minecraft:black_concrete") as i32; // 704
const ITEM_BLACK_CONCRETE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:black_concrete_slab") as i32; // 736
const ITEM_BLACK_CONCRETE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:black_concrete_stairs") as i32; // 720
const ITEM_BLACKSTONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:blackstone") as i32; // 1537
const ITEM_BLACKSTONE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:blackstone_slab") as i32; // 1538
const ITEM_BLACKSTONE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:blackstone_stairs") as i32; // 1539
const ITEM_BLACKSTONE_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:blackstone_wall") as i32; // 546
const ITEM_BLUE_CONCRETE: i32 = registry_id(mc_registry::ITEMS, "minecraft:blue_concrete") as i32; // 700
const ITEM_BLUE_CONCRETE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:blue_concrete_slab") as i32; // 732
const ITEM_BLUE_CONCRETE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:blue_concrete_stairs") as i32; // 716
const ITEM_BRICK_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:brick_slab") as i32; // 361
const ITEM_BRICK_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:brick_stairs") as i32; // 493
const ITEM_BRICK_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:brick_wall") as i32; // 533
const ITEM_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:bricks") as i32; // 376
const ITEM_BROWN_CONCRETE: i32 = registry_id(mc_registry::ITEMS, "minecraft:brown_concrete") as i32; // 701
const ITEM_BROWN_CONCRETE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:brown_concrete_slab") as i32; // 733
const ITEM_BROWN_CONCRETE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:brown_concrete_stairs") as i32; // 717
const ITEM_CHISELED_CINNABAR: i32 = registry_id(mc_registry::ITEMS, "minecraft:chiseled_cinnabar") as i32; // 52
const ITEM_CHISELED_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:chiseled_copper") as i32; // 131
const ITEM_CHISELED_DEEPSLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:chiseled_deepslate") as i32; // 459
const ITEM_CHISELED_NETHER_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:chiseled_nether_bricks") as i32; // 500
const ITEM_CHISELED_POLISHED_BLACKSTONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:chiseled_polished_blackstone") as i32; // 1544
const ITEM_CHISELED_QUARTZ_BLOCK: i32 = registry_id(mc_registry::ITEMS, "minecraft:chiseled_quartz_block") as i32; // 556
const ITEM_CHISELED_RED_SANDSTONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:chiseled_red_sandstone") as i32; // 645
const ITEM_CHISELED_RESIN_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:chiseled_resin_bricks") as i32; // 492
const ITEM_CHISELED_SANDSTONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:chiseled_sandstone") as i32; // 235
const ITEM_CHISELED_STONE_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:chiseled_stone_bricks") as i32; // 452
const ITEM_CHISELED_SULFUR: i32 = registry_id(mc_registry::ITEMS, "minecraft:chiseled_sulfur") as i32; // 39
const ITEM_CHISELED_TUFF: i32 = registry_id(mc_registry::ITEMS, "minecraft:chiseled_tuff") as i32; // 16
const ITEM_CHISELED_TUFF_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:chiseled_tuff_bricks") as i32; // 25
const ITEM_CINNABAR: i32 = registry_id(mc_registry::ITEMS, "minecraft:cinnabar") as i32; // 40
const ITEM_CINNABAR_BRICK_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:cinnabar_brick_slab") as i32; // 49
const ITEM_CINNABAR_BRICK_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:cinnabar_brick_stairs") as i32; // 50
const ITEM_CINNABAR_BRICK_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:cinnabar_brick_wall") as i32; // 51
const ITEM_CINNABAR_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:cinnabar_bricks") as i32; // 48
const ITEM_CINNABAR_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:cinnabar_slab") as i32; // 41
const ITEM_CINNABAR_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:cinnabar_stairs") as i32; // 42
const ITEM_CINNABAR_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:cinnabar_wall") as i32; // 43
const ITEM_COBBLED_DEEPSLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:cobbled_deepslate") as i32; // 9
const ITEM_COBBLED_DEEPSLATE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:cobbled_deepslate_slab") as i32; // 819
const ITEM_COBBLED_DEEPSLATE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:cobbled_deepslate_stairs") as i32; // 802
const ITEM_COBBLED_DEEPSLATE_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:cobbled_deepslate_wall") as i32; // 549
const ITEM_COBBLESTONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:cobblestone") as i32; // 62
const ITEM_COBBLESTONE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:cobblestone_slab") as i32; // 360
const ITEM_COBBLESTONE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:cobblestone_stairs") as i32; // 409
const ITEM_COBBLESTONE_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:cobblestone_wall") as i32; // 531
const ITEM_COPPER_BLOCK: i32 = registry_id(mc_registry::ITEMS, "minecraft:copper_block") as i32; // 120
const ITEM_COPPER_GRATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:copper_grate") as i32; // 1621
const ITEM_CUT_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:cut_copper") as i32; // 139
const ITEM_CUT_COPPER_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:cut_copper_slab") as i32; // 155
const ITEM_CUT_COPPER_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:cut_copper_stairs") as i32; // 147
const ITEM_CUT_RED_SANDSTONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:cut_red_sandstone") as i32; // 646
const ITEM_CUT_RED_SANDSTONE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:cut_red_sandstone_slab") as i32; // 367
const ITEM_CUT_SANDSTONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:cut_sandstone") as i32; // 236
const ITEM_CUT_SANDSTONE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:cut_sandstone_slab") as i32; // 358
const ITEM_CYAN_CONCRETE: i32 = registry_id(mc_registry::ITEMS, "minecraft:cyan_concrete") as i32; // 698
const ITEM_CYAN_CONCRETE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:cyan_concrete_slab") as i32; // 730
const ITEM_CYAN_CONCRETE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:cyan_concrete_stairs") as i32; // 714
const ITEM_DARK_PRISMARINE: i32 = registry_id(mc_registry::ITEMS, "minecraft:dark_prismarine") as i32; // 639
const ITEM_DARK_PRISMARINE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:dark_prismarine_slab") as i32; // 371
const ITEM_DARK_PRISMARINE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:dark_prismarine_stairs") as i32; // 642
const ITEM_DEEPSLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:deepslate") as i32; // 8
const ITEM_DEEPSLATE_BRICK_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:deepslate_brick_slab") as i32; // 821
const ITEM_DEEPSLATE_BRICK_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:deepslate_brick_stairs") as i32; // 804
const ITEM_DEEPSLATE_BRICK_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:deepslate_brick_wall") as i32; // 551
const ITEM_DEEPSLATE_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:deepslate_bricks") as i32; // 455
const ITEM_DEEPSLATE_TILE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:deepslate_tile_slab") as i32; // 822
const ITEM_DEEPSLATE_TILE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:deepslate_tile_stairs") as i32; // 805
const ITEM_DEEPSLATE_TILE_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:deepslate_tile_wall") as i32; // 552
const ITEM_DEEPSLATE_TILES: i32 = registry_id(mc_registry::ITEMS, "minecraft:deepslate_tiles") as i32; // 457
const ITEM_DIORITE: i32 = registry_id(mc_registry::ITEMS, "minecraft:diorite") as i32; // 4
const ITEM_DIORITE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:diorite_slab") as i32; // 818
const ITEM_DIORITE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:diorite_stairs") as i32; // 801
const ITEM_DIORITE_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:diorite_wall") as i32; // 545
const ITEM_END_STONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:end_stone") as i32; // 509
const ITEM_END_STONE_BRICK_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:end_stone_brick_slab") as i32; // 811
const ITEM_END_STONE_BRICK_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:end_stone_brick_stairs") as i32; // 793
const ITEM_END_STONE_BRICK_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:end_stone_brick_wall") as i32; // 544
const ITEM_END_STONE_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:end_stone_bricks") as i32; // 510
const ITEM_EXPOSED_CHISELED_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:exposed_chiseled_copper") as i32; // 132
const ITEM_EXPOSED_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:exposed_copper") as i32; // 121
const ITEM_EXPOSED_COPPER_GRATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:exposed_copper_grate") as i32; // 1622
const ITEM_EXPOSED_CUT_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:exposed_cut_copper") as i32; // 140
const ITEM_EXPOSED_CUT_COPPER_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:exposed_cut_copper_slab") as i32; // 156
const ITEM_EXPOSED_CUT_COPPER_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:exposed_cut_copper_stairs") as i32; // 148
const ITEM_GRANITE: i32 = registry_id(mc_registry::ITEMS, "minecraft:granite") as i32; // 2
const ITEM_GRANITE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:granite_slab") as i32; // 814
const ITEM_GRANITE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:granite_stairs") as i32; // 797
const ITEM_GRANITE_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:granite_wall") as i32; // 537
const ITEM_GRAY_CONCRETE: i32 = registry_id(mc_registry::ITEMS, "minecraft:gray_concrete") as i32; // 696
const ITEM_GRAY_CONCRETE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:gray_concrete_slab") as i32; // 728
const ITEM_GRAY_CONCRETE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:gray_concrete_stairs") as i32; // 712
const ITEM_GREEN_CONCRETE: i32 = registry_id(mc_registry::ITEMS, "minecraft:green_concrete") as i32; // 702
const ITEM_GREEN_CONCRETE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:green_concrete_slab") as i32; // 734
const ITEM_GREEN_CONCRETE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:green_concrete_stairs") as i32; // 718
const ITEM_LIGHT_BLUE_CONCRETE: i32 = registry_id(mc_registry::ITEMS, "minecraft:light_blue_concrete") as i32; // 692
const ITEM_LIGHT_BLUE_CONCRETE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:light_blue_concrete_slab") as i32; // 724
const ITEM_LIGHT_BLUE_CONCRETE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:light_blue_concrete_stairs") as i32; // 708
const ITEM_LIGHT_GRAY_CONCRETE: i32 = registry_id(mc_registry::ITEMS, "minecraft:light_gray_concrete") as i32; // 697
const ITEM_LIGHT_GRAY_CONCRETE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:light_gray_concrete_slab") as i32; // 729
const ITEM_LIGHT_GRAY_CONCRETE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:light_gray_concrete_stairs") as i32; // 713
const ITEM_LIME_CONCRETE: i32 = registry_id(mc_registry::ITEMS, "minecraft:lime_concrete") as i32; // 694
const ITEM_LIME_CONCRETE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:lime_concrete_slab") as i32; // 726
const ITEM_LIME_CONCRETE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:lime_concrete_stairs") as i32; // 710
const ITEM_MAGENTA_CONCRETE: i32 = registry_id(mc_registry::ITEMS, "minecraft:magenta_concrete") as i32; // 691
const ITEM_MAGENTA_CONCRETE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:magenta_concrete_slab") as i32; // 723
const ITEM_MAGENTA_CONCRETE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:magenta_concrete_stairs") as i32; // 707
const ITEM_MOSSY_COBBLESTONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:mossy_cobblestone") as i32; // 393
const ITEM_MOSSY_COBBLESTONE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:mossy_cobblestone_slab") as i32; // 810
const ITEM_MOSSY_COBBLESTONE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:mossy_cobblestone_stairs") as i32; // 792
const ITEM_MOSSY_COBBLESTONE_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:mossy_cobblestone_wall") as i32; // 532
const ITEM_MOSSY_STONE_BRICK_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:mossy_stone_brick_slab") as i32; // 808
const ITEM_MOSSY_STONE_BRICK_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:mossy_stone_brick_stairs") as i32; // 790
const ITEM_MOSSY_STONE_BRICK_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:mossy_stone_brick_wall") as i32; // 536
const ITEM_MOSSY_STONE_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:mossy_stone_bricks") as i32; // 450
const ITEM_MUD_BRICK_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:mud_brick_slab") as i32; // 363
const ITEM_MUD_BRICK_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:mud_brick_stairs") as i32; // 495
const ITEM_MUD_BRICK_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:mud_brick_wall") as i32; // 539
const ITEM_MUD_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:mud_bricks") as i32; // 454
const ITEM_NETHER_BRICK_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:nether_brick_slab") as i32; // 364
const ITEM_NETHER_BRICK_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:nether_brick_stairs") as i32; // 502
const ITEM_NETHER_BRICK_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:nether_brick_wall") as i32; // 540
const ITEM_NETHER_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:nether_bricks") as i32; // 498
const ITEM_ORANGE_CONCRETE: i32 = registry_id(mc_registry::ITEMS, "minecraft:orange_concrete") as i32; // 690
const ITEM_ORANGE_CONCRETE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:orange_concrete_slab") as i32; // 722
const ITEM_ORANGE_CONCRETE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:orange_concrete_stairs") as i32; // 706
const ITEM_OXIDIZED_CHISELED_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:oxidized_chiseled_copper") as i32; // 134
const ITEM_OXIDIZED_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:oxidized_copper") as i32; // 123
const ITEM_OXIDIZED_COPPER_GRATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:oxidized_copper_grate") as i32; // 1624
const ITEM_OXIDIZED_CUT_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:oxidized_cut_copper") as i32; // 142
const ITEM_OXIDIZED_CUT_COPPER_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:oxidized_cut_copper_slab") as i32; // 158
const ITEM_OXIDIZED_CUT_COPPER_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:oxidized_cut_copper_stairs") as i32; // 150
const ITEM_PINK_CONCRETE: i32 = registry_id(mc_registry::ITEMS, "minecraft:pink_concrete") as i32; // 695
const ITEM_PINK_CONCRETE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:pink_concrete_slab") as i32; // 727
const ITEM_PINK_CONCRETE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:pink_concrete_stairs") as i32; // 711
const ITEM_POLISHED_ANDESITE: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_andesite") as i32; // 7
const ITEM_POLISHED_ANDESITE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_andesite_slab") as i32; // 817
const ITEM_POLISHED_ANDESITE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_andesite_stairs") as i32; // 800
const ITEM_POLISHED_BASALT: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_basalt") as i32; // 437
const ITEM_POLISHED_BLACKSTONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_blackstone") as i32; // 1541
const ITEM_POLISHED_BLACKSTONE_BRICK_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_blackstone_brick_slab") as i32; // 1546
const ITEM_POLISHED_BLACKSTONE_BRICK_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_blackstone_brick_stairs") as i32; // 1547
const ITEM_POLISHED_BLACKSTONE_BRICK_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_blackstone_brick_wall") as i32; // 548
const ITEM_POLISHED_BLACKSTONE_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_blackstone_bricks") as i32; // 1545
const ITEM_POLISHED_BLACKSTONE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_blackstone_slab") as i32; // 1542
const ITEM_POLISHED_BLACKSTONE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_blackstone_stairs") as i32; // 1543
const ITEM_POLISHED_BLACKSTONE_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_blackstone_wall") as i32; // 547
const ITEM_POLISHED_CINNABAR: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_cinnabar") as i32; // 44
const ITEM_POLISHED_CINNABAR_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_cinnabar_slab") as i32; // 45
const ITEM_POLISHED_CINNABAR_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_cinnabar_stairs") as i32; // 46
const ITEM_POLISHED_CINNABAR_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_cinnabar_wall") as i32; // 47
const ITEM_POLISHED_DEEPSLATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_deepslate") as i32; // 10
const ITEM_POLISHED_DEEPSLATE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_deepslate_slab") as i32; // 820
const ITEM_POLISHED_DEEPSLATE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_deepslate_stairs") as i32; // 803
const ITEM_POLISHED_DEEPSLATE_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_deepslate_wall") as i32; // 550
const ITEM_POLISHED_DIORITE: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_diorite") as i32; // 5
const ITEM_POLISHED_DIORITE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_diorite_slab") as i32; // 809
const ITEM_POLISHED_DIORITE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_diorite_stairs") as i32; // 791
const ITEM_POLISHED_GRANITE: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_granite") as i32; // 3
const ITEM_POLISHED_GRANITE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_granite_slab") as i32; // 806
const ITEM_POLISHED_GRANITE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_granite_stairs") as i32; // 788
const ITEM_POLISHED_SULFUR: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_sulfur") as i32; // 31
const ITEM_POLISHED_SULFUR_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_sulfur_slab") as i32; // 32
const ITEM_POLISHED_SULFUR_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_sulfur_stairs") as i32; // 33
const ITEM_POLISHED_SULFUR_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_sulfur_wall") as i32; // 34
const ITEM_POLISHED_TUFF: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_tuff") as i32; // 17
const ITEM_POLISHED_TUFF_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_tuff_slab") as i32; // 18
const ITEM_POLISHED_TUFF_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_tuff_stairs") as i32; // 19
const ITEM_POLISHED_TUFF_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:polished_tuff_wall") as i32; // 20
const ITEM_PRISMARINE: i32 = registry_id(mc_registry::ITEMS, "minecraft:prismarine") as i32; // 637
const ITEM_PRISMARINE_BRICK_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:prismarine_brick_slab") as i32; // 370
const ITEM_PRISMARINE_BRICK_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:prismarine_brick_stairs") as i32; // 641
const ITEM_PRISMARINE_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:prismarine_bricks") as i32; // 638
const ITEM_PRISMARINE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:prismarine_slab") as i32; // 369
const ITEM_PRISMARINE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:prismarine_stairs") as i32; // 640
const ITEM_PRISMARINE_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:prismarine_wall") as i32; // 534
const ITEM_PURPLE_CONCRETE: i32 = registry_id(mc_registry::ITEMS, "minecraft:purple_concrete") as i32; // 699
const ITEM_PURPLE_CONCRETE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:purple_concrete_slab") as i32; // 731
const ITEM_PURPLE_CONCRETE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:purple_concrete_stairs") as i32; // 715
const ITEM_PURPUR_BLOCK: i32 = registry_id(mc_registry::ITEMS, "minecraft:purpur_block") as i32; // 399
const ITEM_PURPUR_PILLAR: i32 = registry_id(mc_registry::ITEMS, "minecraft:purpur_pillar") as i32; // 400
const ITEM_PURPUR_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:purpur_slab") as i32; // 368
const ITEM_PURPUR_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:purpur_stairs") as i32; // 401
const ITEM_QUARTZ_BLOCK: i32 = registry_id(mc_registry::ITEMS, "minecraft:quartz_block") as i32; // 557
const ITEM_QUARTZ_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:quartz_bricks") as i32; // 558
const ITEM_QUARTZ_PILLAR: i32 = registry_id(mc_registry::ITEMS, "minecraft:quartz_pillar") as i32; // 559
const ITEM_QUARTZ_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:quartz_slab") as i32; // 365
const ITEM_QUARTZ_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:quartz_stairs") as i32; // 560
const ITEM_RED_CONCRETE: i32 = registry_id(mc_registry::ITEMS, "minecraft:red_concrete") as i32; // 703
const ITEM_RED_CONCRETE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:red_concrete_slab") as i32; // 735
const ITEM_RED_CONCRETE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:red_concrete_stairs") as i32; // 719
const ITEM_RED_NETHER_BRICK_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:red_nether_brick_slab") as i32; // 816
const ITEM_RED_NETHER_BRICK_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:red_nether_brick_stairs") as i32; // 799
const ITEM_RED_NETHER_BRICK_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:red_nether_brick_wall") as i32; // 542
const ITEM_RED_NETHER_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:red_nether_bricks") as i32; // 653
const ITEM_RED_SANDSTONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:red_sandstone") as i32; // 644
const ITEM_RED_SANDSTONE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:red_sandstone_slab") as i32; // 366
const ITEM_RED_SANDSTONE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:red_sandstone_stairs") as i32; // 647
const ITEM_RED_SANDSTONE_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:red_sandstone_wall") as i32; // 535
const ITEM_RESIN_BRICK_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:resin_brick_slab") as i32; // 490
const ITEM_RESIN_BRICK_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:resin_brick_stairs") as i32; // 489
const ITEM_RESIN_BRICK_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:resin_brick_wall") as i32; // 491
const ITEM_RESIN_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:resin_bricks") as i32; // 488
const ITEM_SANDSTONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:sandstone") as i32; // 234
const ITEM_SANDSTONE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:sandstone_slab") as i32; // 357
const ITEM_SANDSTONE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:sandstone_stairs") as i32; // 512
const ITEM_SANDSTONE_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:sandstone_wall") as i32; // 543
const ITEM_SMOOTH_QUARTZ: i32 = registry_id(mc_registry::ITEMS, "minecraft:smooth_quartz") as i32; // 372
const ITEM_SMOOTH_QUARTZ_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:smooth_quartz_slab") as i32; // 813
const ITEM_SMOOTH_QUARTZ_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:smooth_quartz_stairs") as i32; // 796
const ITEM_SMOOTH_RED_SANDSTONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:smooth_red_sandstone") as i32; // 373
const ITEM_SMOOTH_RED_SANDSTONE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:smooth_red_sandstone_slab") as i32; // 807
const ITEM_SMOOTH_RED_SANDSTONE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:smooth_red_sandstone_stairs") as i32; // 789
const ITEM_SMOOTH_SANDSTONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:smooth_sandstone") as i32; // 374
const ITEM_SMOOTH_SANDSTONE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:smooth_sandstone_slab") as i32; // 812
const ITEM_SMOOTH_SANDSTONE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:smooth_sandstone_stairs") as i32; // 795
const ITEM_SMOOTH_STONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:smooth_stone") as i32; // 375
const ITEM_SMOOTH_STONE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:smooth_stone_slab") as i32; // 356
const ITEM_STONE: i32 = registry_id(mc_registry::ITEMS, "minecraft:stone") as i32; // 1
const ITEM_STONE_BRICK_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:stone_brick_slab") as i32; // 362
const ITEM_STONE_BRICK_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:stone_brick_stairs") as i32; // 494
const ITEM_STONE_BRICK_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:stone_brick_wall") as i32; // 538
const ITEM_STONE_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:stone_bricks") as i32; // 449
const ITEM_STONE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:stone_slab") as i32; // 355
const ITEM_STONE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:stone_stairs") as i32; // 794
const ITEM_SULFUR: i32 = registry_id(mc_registry::ITEMS, "minecraft:sulfur") as i32; // 26
const ITEM_SULFUR_BRICK_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:sulfur_brick_slab") as i32; // 36
const ITEM_SULFUR_BRICK_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:sulfur_brick_stairs") as i32; // 37
const ITEM_SULFUR_BRICK_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:sulfur_brick_wall") as i32; // 38
const ITEM_SULFUR_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:sulfur_bricks") as i32; // 35
const ITEM_SULFUR_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:sulfur_slab") as i32; // 28
const ITEM_SULFUR_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:sulfur_stairs") as i32; // 29
const ITEM_SULFUR_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:sulfur_wall") as i32; // 30
const ITEM_TUFF: i32 = registry_id(mc_registry::ITEMS, "minecraft:tuff") as i32; // 12
const ITEM_TUFF_BRICK_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:tuff_brick_slab") as i32; // 22
const ITEM_TUFF_BRICK_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:tuff_brick_stairs") as i32; // 23
const ITEM_TUFF_BRICK_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:tuff_brick_wall") as i32; // 24
const ITEM_TUFF_BRICKS: i32 = registry_id(mc_registry::ITEMS, "minecraft:tuff_bricks") as i32; // 21
const ITEM_TUFF_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:tuff_slab") as i32; // 13
const ITEM_TUFF_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:tuff_stairs") as i32; // 14
const ITEM_TUFF_WALL: i32 = registry_id(mc_registry::ITEMS, "minecraft:tuff_wall") as i32; // 15
const ITEM_WAXED_CHISELED_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_chiseled_copper") as i32; // 135
const ITEM_WAXED_COPPER_BLOCK: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_copper_block") as i32; // 124
const ITEM_WAXED_COPPER_GRATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_copper_grate") as i32; // 1625
const ITEM_WAXED_CUT_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_cut_copper") as i32; // 143
const ITEM_WAXED_CUT_COPPER_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_cut_copper_slab") as i32; // 159
const ITEM_WAXED_CUT_COPPER_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_cut_copper_stairs") as i32; // 151
const ITEM_WAXED_EXPOSED_CHISELED_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_exposed_chiseled_copper") as i32; // 136
const ITEM_WAXED_EXPOSED_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_exposed_copper") as i32; // 125
const ITEM_WAXED_EXPOSED_COPPER_GRATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_exposed_copper_grate") as i32; // 1626
const ITEM_WAXED_EXPOSED_CUT_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_exposed_cut_copper") as i32; // 144
const ITEM_WAXED_EXPOSED_CUT_COPPER_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_exposed_cut_copper_slab") as i32; // 160
const ITEM_WAXED_EXPOSED_CUT_COPPER_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_exposed_cut_copper_stairs") as i32; // 152
const ITEM_WAXED_OXIDIZED_CHISELED_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_oxidized_chiseled_copper") as i32; // 138
const ITEM_WAXED_OXIDIZED_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_oxidized_copper") as i32; // 127
const ITEM_WAXED_OXIDIZED_COPPER_GRATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_oxidized_copper_grate") as i32; // 1628
const ITEM_WAXED_OXIDIZED_CUT_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_oxidized_cut_copper") as i32; // 146
const ITEM_WAXED_OXIDIZED_CUT_COPPER_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_oxidized_cut_copper_slab") as i32; // 162
const ITEM_WAXED_OXIDIZED_CUT_COPPER_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_oxidized_cut_copper_stairs") as i32; // 154
const ITEM_WAXED_WEATHERED_CHISELED_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_weathered_chiseled_copper") as i32; // 137
const ITEM_WAXED_WEATHERED_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_weathered_copper") as i32; // 126
const ITEM_WAXED_WEATHERED_COPPER_GRATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_weathered_copper_grate") as i32; // 1627
const ITEM_WAXED_WEATHERED_CUT_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_weathered_cut_copper") as i32; // 145
const ITEM_WAXED_WEATHERED_CUT_COPPER_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_weathered_cut_copper_slab") as i32; // 161
const ITEM_WAXED_WEATHERED_CUT_COPPER_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:waxed_weathered_cut_copper_stairs") as i32; // 153
const ITEM_WEATHERED_CHISELED_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:weathered_chiseled_copper") as i32; // 133
const ITEM_WEATHERED_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:weathered_copper") as i32; // 122
const ITEM_WEATHERED_COPPER_GRATE: i32 = registry_id(mc_registry::ITEMS, "minecraft:weathered_copper_grate") as i32; // 1623
const ITEM_WEATHERED_CUT_COPPER: i32 = registry_id(mc_registry::ITEMS, "minecraft:weathered_cut_copper") as i32; // 141
const ITEM_WEATHERED_CUT_COPPER_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:weathered_cut_copper_slab") as i32; // 157
const ITEM_WEATHERED_CUT_COPPER_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:weathered_cut_copper_stairs") as i32; // 149
const ITEM_WHITE_CONCRETE: i32 = registry_id(mc_registry::ITEMS, "minecraft:white_concrete") as i32; // 689
const ITEM_WHITE_CONCRETE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:white_concrete_slab") as i32; // 721
const ITEM_WHITE_CONCRETE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:white_concrete_stairs") as i32; // 705
const ITEM_YELLOW_CONCRETE: i32 = registry_id(mc_registry::ITEMS, "minecraft:yellow_concrete") as i32; // 693
const ITEM_YELLOW_CONCRETE_SLAB: i32 = registry_id(mc_registry::ITEMS, "minecraft:yellow_concrete_slab") as i32; // 725
const ITEM_YELLOW_CONCRETE_STAIRS: i32 = registry_id(mc_registry::ITEMS, "minecraft:yellow_concrete_stairs") as i32; // 709
// === GEN-CONSTS-END ===

// === GEN-TABLE-START === (scripts/gen_stonecutting.py 生成；勿手改)
/// 切石配方：(输入物品, 输出物品, 输出数量, 配方名)。同输入多输出，按表序（配方名排序，确定性）。
pub const STONECUTTING: &[(i32, i32, i32, &str)] = &[
    (ITEM_ANDESITE, ITEM_ANDESITE_SLAB, 2, "andesite_slab_from_andesite_stonecutting"),
    (ITEM_ANDESITE, ITEM_ANDESITE_STAIRS, 1, "andesite_stairs_from_andesite_stonecutting"),
    (ITEM_ANDESITE, ITEM_ANDESITE_WALL, 1, "andesite_wall_from_andesite_stonecutting"),
    (ITEM_BLACK_CONCRETE, ITEM_BLACK_CONCRETE_SLAB, 2, "black_concrete_slab_from_black_concrete_stonecutting"),
    (ITEM_BLACK_CONCRETE, ITEM_BLACK_CONCRETE_STAIRS, 1, "black_concrete_stairs_from_black_concrete_stonecutting"),
    (ITEM_BLACKSTONE, ITEM_BLACKSTONE_SLAB, 2, "blackstone_slab_from_blackstone_stonecutting"),
    (ITEM_BLACKSTONE, ITEM_BLACKSTONE_STAIRS, 1, "blackstone_stairs_from_blackstone_stonecutting"),
    (ITEM_BLACKSTONE, ITEM_BLACKSTONE_WALL, 1, "blackstone_wall_from_blackstone_stonecutting"),
    (ITEM_BLUE_CONCRETE, ITEM_BLUE_CONCRETE_SLAB, 2, "blue_concrete_slab_from_blue_concrete_stonecutting"),
    (ITEM_BLUE_CONCRETE, ITEM_BLUE_CONCRETE_STAIRS, 1, "blue_concrete_stairs_from_blue_concrete_stonecutting"),
    (ITEM_BRICKS, ITEM_BRICK_SLAB, 2, "brick_slab_from_bricks_stonecutting"),
    (ITEM_BRICKS, ITEM_BRICK_STAIRS, 1, "brick_stairs_from_bricks_stonecutting"),
    (ITEM_BRICKS, ITEM_BRICK_WALL, 1, "brick_wall_from_bricks_stonecutting"),
    (ITEM_BROWN_CONCRETE, ITEM_BROWN_CONCRETE_SLAB, 2, "brown_concrete_slab_from_brown_concrete_stonecutting"),
    (ITEM_BROWN_CONCRETE, ITEM_BROWN_CONCRETE_STAIRS, 1, "brown_concrete_stairs_from_brown_concrete_stonecutting"),
    (ITEM_CINNABAR, ITEM_CHISELED_CINNABAR, 1, "chiseled_cinnabar_from_cinnabar_stonecutting"),
    (ITEM_COPPER_BLOCK, ITEM_CHISELED_COPPER, 4, "chiseled_copper_from_copper_block_stonecutting"),
    (ITEM_CUT_COPPER, ITEM_CHISELED_COPPER, 1, "chiseled_copper_from_cut_copper_stonecutting"),
    (ITEM_COBBLED_DEEPSLATE, ITEM_CHISELED_DEEPSLATE, 1, "chiseled_deepslate_from_cobbled_deepslate_stonecutting"),
    (ITEM_DEEPSLATE, ITEM_CHISELED_DEEPSLATE, 1, "chiseled_deepslate_from_deepslate_stonecutting"),
    (ITEM_NETHER_BRICKS, ITEM_CHISELED_NETHER_BRICKS, 1, "chiseled_nether_bricks_from_nether_bricks_stonecutting"),
    (ITEM_BLACKSTONE, ITEM_CHISELED_POLISHED_BLACKSTONE, 1, "chiseled_polished_blackstone_from_blackstone_stonecutting"),
    (ITEM_POLISHED_BLACKSTONE, ITEM_CHISELED_POLISHED_BLACKSTONE, 1, "chiseled_polished_blackstone_from_polished_blackstone_stonecutting"),
    (ITEM_QUARTZ_BLOCK, ITEM_CHISELED_QUARTZ_BLOCK, 1, "chiseled_quartz_block_from_quartz_block_stonecutting"),
    (ITEM_RED_SANDSTONE, ITEM_CHISELED_RED_SANDSTONE, 1, "chiseled_red_sandstone_from_red_sandstone_stonecutting"),
    (ITEM_RESIN_BRICKS, ITEM_CHISELED_RESIN_BRICKS, 1, "chiseled_resin_bricks_from_resin_bricks_stonecutting"),
    (ITEM_SANDSTONE, ITEM_CHISELED_SANDSTONE, 1, "chiseled_sandstone_from_sandstone_stonecutting"),
    (ITEM_STONE_BRICKS, ITEM_CHISELED_STONE_BRICKS, 1, "chiseled_stone_bricks_from_stone_bricks_stonecutting"),
    (ITEM_STONE, ITEM_CHISELED_STONE_BRICKS, 1, "chiseled_stone_bricks_from_stone_stonecutting"),
    (ITEM_SULFUR, ITEM_CHISELED_SULFUR, 1, "chiseled_sulfur_from_sulfur_stonecutting"),
    (ITEM_POLISHED_TUFF, ITEM_CHISELED_TUFF_BRICKS, 1, "chiseled_tuff_bricks_from_polished_tuff_stonecutting"),
    (ITEM_TUFF_BRICKS, ITEM_CHISELED_TUFF_BRICKS, 1, "chiseled_tuff_bricks_from_tuff_bricks_stonecutting"),
    (ITEM_TUFF, ITEM_CHISELED_TUFF_BRICKS, 1, "chiseled_tuff_bricks_from_tuff_stonecutting"),
    (ITEM_TUFF, ITEM_CHISELED_TUFF, 1, "chiseled_tuff_from_tuff_stonecutting"),
    (ITEM_CINNABAR_BRICKS, ITEM_CINNABAR_BRICK_SLAB, 2, "cinnabar_brick_slab_from_cinnabar_bricks_stonecutting"),
    (ITEM_CINNABAR, ITEM_CINNABAR_BRICK_SLAB, 2, "cinnabar_brick_slab_from_cinnabar_stonecutting"),
    (ITEM_POLISHED_CINNABAR, ITEM_CINNABAR_BRICK_SLAB, 2, "cinnabar_brick_slab_from_polished_cinnabar_stonecutting"),
    (ITEM_CINNABAR_BRICKS, ITEM_CINNABAR_BRICK_STAIRS, 1, "cinnabar_brick_stairs_from_cinnabar_bricks_stonecutting"),
    (ITEM_CINNABAR, ITEM_CINNABAR_BRICK_STAIRS, 1, "cinnabar_brick_stairs_from_cinnabar_stonecutting"),
    (ITEM_POLISHED_CINNABAR, ITEM_CINNABAR_BRICK_STAIRS, 1, "cinnabar_brick_stairs_from_polished_cinnabar_stonecutting"),
    (ITEM_CINNABAR_BRICKS, ITEM_CINNABAR_BRICK_WALL, 1, "cinnabar_brick_wall_from_cinnabar_bricks_stonecutting"),
    (ITEM_CINNABAR, ITEM_CINNABAR_BRICK_WALL, 1, "cinnabar_brick_wall_from_cinnabar_stonecutting"),
    (ITEM_POLISHED_CINNABAR, ITEM_CINNABAR_BRICK_WALL, 1, "cinnabar_brick_wall_from_polished_cinnabar_stonecutting"),
    (ITEM_CINNABAR, ITEM_CINNABAR_BRICKS, 1, "cinnabar_bricks_from_cinnabar_stonecutting"),
    (ITEM_POLISHED_CINNABAR, ITEM_CINNABAR_BRICKS, 1, "cinnabar_bricks_from_polished_cinnabar_stonecutting"),
    (ITEM_CINNABAR, ITEM_CINNABAR_SLAB, 2, "cinnabar_slab_from_cinnabar_stonecutting"),
    (ITEM_CINNABAR, ITEM_CINNABAR_STAIRS, 1, "cinnabar_stairs_from_cinnabar_stonecutting"),
    (ITEM_CINNABAR, ITEM_CINNABAR_WALL, 1, "cinnabar_wall_from_cinnabar_stonecutting"),
    (ITEM_DEEPSLATE, ITEM_COBBLED_DEEPSLATE, 1, "cobbled_deepslate_from_deepslate_stonecutting"),
    (ITEM_COBBLED_DEEPSLATE, ITEM_COBBLED_DEEPSLATE_SLAB, 2, "cobbled_deepslate_slab_from_cobbled_deepslate_stonecutting"),
    (ITEM_DEEPSLATE, ITEM_COBBLED_DEEPSLATE_SLAB, 2, "cobbled_deepslate_slab_from_deepslate_stonecutting"),
    (ITEM_COBBLED_DEEPSLATE, ITEM_COBBLED_DEEPSLATE_STAIRS, 1, "cobbled_deepslate_stairs_from_cobbled_deepslate_stonecutting"),
    (ITEM_DEEPSLATE, ITEM_COBBLED_DEEPSLATE_STAIRS, 1, "cobbled_deepslate_stairs_from_deepslate_stonecutting"),
    (ITEM_COBBLED_DEEPSLATE, ITEM_COBBLED_DEEPSLATE_WALL, 1, "cobbled_deepslate_wall_from_cobbled_deepslate_stonecutting"),
    (ITEM_DEEPSLATE, ITEM_COBBLED_DEEPSLATE_WALL, 1, "cobbled_deepslate_wall_from_deepslate_stonecutting"),
    (ITEM_STONE, ITEM_COBBLESTONE, 1, "cobblestone_from_stone_stonecutting"),
    (ITEM_COBBLESTONE, ITEM_COBBLESTONE_SLAB, 2, "cobblestone_slab_from_cobblestone_stonecutting"),
    (ITEM_STONE, ITEM_COBBLESTONE_SLAB, 2, "cobblestone_slab_from_stone_stonecutting"),
    (ITEM_COBBLESTONE, ITEM_COBBLESTONE_STAIRS, 1, "cobblestone_stairs_from_cobblestone_stonecutting"),
    (ITEM_STONE, ITEM_COBBLESTONE_STAIRS, 1, "cobblestone_stairs_from_stone_stonecutting"),
    (ITEM_COBBLESTONE, ITEM_COBBLESTONE_WALL, 1, "cobblestone_wall_from_cobblestone_stonecutting"),
    (ITEM_STONE, ITEM_COBBLESTONE_WALL, 1, "cobblestone_wall_from_stone_stonecutting"),
    (ITEM_COPPER_BLOCK, ITEM_COPPER_GRATE, 4, "copper_grate_from_copper_block_stonecutting"),
    (ITEM_COPPER_BLOCK, ITEM_CUT_COPPER, 4, "cut_copper_from_copper_block_stonecutting"),
    (ITEM_COPPER_BLOCK, ITEM_CUT_COPPER_SLAB, 8, "cut_copper_slab_from_copper_block_stonecutting"),
    (ITEM_CUT_COPPER, ITEM_CUT_COPPER_SLAB, 2, "cut_copper_slab_from_cut_copper_stonecutting"),
    (ITEM_COPPER_BLOCK, ITEM_CUT_COPPER_STAIRS, 4, "cut_copper_stairs_from_copper_block_stonecutting"),
    (ITEM_CUT_COPPER, ITEM_CUT_COPPER_STAIRS, 1, "cut_copper_stairs_from_cut_copper_stonecutting"),
    (ITEM_RED_SANDSTONE, ITEM_CUT_RED_SANDSTONE, 1, "cut_red_sandstone_from_red_sandstone_stonecutting"),
    (ITEM_CUT_RED_SANDSTONE, ITEM_CUT_RED_SANDSTONE_SLAB, 2, "cut_red_sandstone_slab_from_cut_red_sandstone_stonecutting"),
    (ITEM_RED_SANDSTONE, ITEM_CUT_RED_SANDSTONE_SLAB, 2, "cut_red_sandstone_slab_from_red_sandstone_stonecutting"),
    (ITEM_SANDSTONE, ITEM_CUT_SANDSTONE, 1, "cut_sandstone_from_sandstone_stonecutting"),
    (ITEM_CUT_SANDSTONE, ITEM_CUT_SANDSTONE_SLAB, 2, "cut_sandstone_slab_from_cut_sandstone_stonecutting"),
    (ITEM_SANDSTONE, ITEM_CUT_SANDSTONE_SLAB, 2, "cut_sandstone_slab_from_sandstone_stonecutting"),
    (ITEM_CYAN_CONCRETE, ITEM_CYAN_CONCRETE_SLAB, 2, "cyan_concrete_slab_from_cyan_concrete_stonecutting"),
    (ITEM_CYAN_CONCRETE, ITEM_CYAN_CONCRETE_STAIRS, 1, "cyan_concrete_stairs_from_cyan_concrete_stonecutting"),
    (ITEM_DARK_PRISMARINE, ITEM_DARK_PRISMARINE_SLAB, 2, "dark_prismarine_slab_from_dark_prismarine_stonecutting"),
    (ITEM_DARK_PRISMARINE, ITEM_DARK_PRISMARINE_STAIRS, 1, "dark_prismarine_stairs_from_dark_prismarine_stonecutting"),
    (ITEM_COBBLED_DEEPSLATE, ITEM_DEEPSLATE_BRICK_SLAB, 2, "deepslate_brick_slab_from_cobbled_deepslate_stonecutting"),
    (ITEM_DEEPSLATE_BRICKS, ITEM_DEEPSLATE_BRICK_SLAB, 2, "deepslate_brick_slab_from_deepslate_bricks_stonecutting"),
    (ITEM_DEEPSLATE, ITEM_DEEPSLATE_BRICK_SLAB, 2, "deepslate_brick_slab_from_deepslate_stonecutting"),
    (ITEM_POLISHED_DEEPSLATE, ITEM_DEEPSLATE_BRICK_SLAB, 2, "deepslate_brick_slab_from_polished_deepslate_stonecutting"),
    (ITEM_COBBLED_DEEPSLATE, ITEM_DEEPSLATE_BRICK_STAIRS, 1, "deepslate_brick_stairs_from_cobbled_deepslate_stonecutting"),
    (ITEM_DEEPSLATE_BRICKS, ITEM_DEEPSLATE_BRICK_STAIRS, 1, "deepslate_brick_stairs_from_deepslate_bricks_stonecutting"),
    (ITEM_DEEPSLATE, ITEM_DEEPSLATE_BRICK_STAIRS, 1, "deepslate_brick_stairs_from_deepslate_stonecutting"),
    (ITEM_POLISHED_DEEPSLATE, ITEM_DEEPSLATE_BRICK_STAIRS, 1, "deepslate_brick_stairs_from_polished_deepslate_stonecutting"),
    (ITEM_COBBLED_DEEPSLATE, ITEM_DEEPSLATE_BRICK_WALL, 1, "deepslate_brick_wall_from_cobbled_deepslate_stonecutting"),
    (ITEM_DEEPSLATE_BRICKS, ITEM_DEEPSLATE_BRICK_WALL, 1, "deepslate_brick_wall_from_deepslate_bricks_stonecutting"),
    (ITEM_DEEPSLATE, ITEM_DEEPSLATE_BRICK_WALL, 1, "deepslate_brick_wall_from_deepslate_stonecutting"),
    (ITEM_POLISHED_DEEPSLATE, ITEM_DEEPSLATE_BRICK_WALL, 1, "deepslate_brick_wall_from_polished_deepslate_stonecutting"),
    (ITEM_COBBLED_DEEPSLATE, ITEM_DEEPSLATE_BRICKS, 1, "deepslate_bricks_from_cobbled_deepslate_stonecutting"),
    (ITEM_DEEPSLATE, ITEM_DEEPSLATE_BRICKS, 1, "deepslate_bricks_from_deepslate_stonecutting"),
    (ITEM_POLISHED_DEEPSLATE, ITEM_DEEPSLATE_BRICKS, 1, "deepslate_bricks_from_polished_deepslate_stonecutting"),
    (ITEM_COBBLED_DEEPSLATE, ITEM_DEEPSLATE_TILE_SLAB, 2, "deepslate_tile_slab_from_cobbled_deepslate_stonecutting"),
    (ITEM_DEEPSLATE_BRICKS, ITEM_DEEPSLATE_TILE_SLAB, 2, "deepslate_tile_slab_from_deepslate_bricks_stonecutting"),
    (ITEM_DEEPSLATE, ITEM_DEEPSLATE_TILE_SLAB, 2, "deepslate_tile_slab_from_deepslate_stonecutting"),
    (ITEM_DEEPSLATE_TILES, ITEM_DEEPSLATE_TILE_SLAB, 2, "deepslate_tile_slab_from_deepslate_tiles_stonecutting"),
    (ITEM_POLISHED_DEEPSLATE, ITEM_DEEPSLATE_TILE_SLAB, 2, "deepslate_tile_slab_from_polished_deepslate_stonecutting"),
    (ITEM_COBBLED_DEEPSLATE, ITEM_DEEPSLATE_TILE_STAIRS, 1, "deepslate_tile_stairs_from_cobbled_deepslate_stonecutting"),
    (ITEM_DEEPSLATE_BRICKS, ITEM_DEEPSLATE_TILE_STAIRS, 1, "deepslate_tile_stairs_from_deepslate_bricks_stonecutting"),
    (ITEM_DEEPSLATE, ITEM_DEEPSLATE_TILE_STAIRS, 1, "deepslate_tile_stairs_from_deepslate_stonecutting"),
    (ITEM_DEEPSLATE_TILES, ITEM_DEEPSLATE_TILE_STAIRS, 1, "deepslate_tile_stairs_from_deepslate_tiles_stonecutting"),
    (ITEM_POLISHED_DEEPSLATE, ITEM_DEEPSLATE_TILE_STAIRS, 1, "deepslate_tile_stairs_from_polished_deepslate_stonecutting"),
    (ITEM_COBBLED_DEEPSLATE, ITEM_DEEPSLATE_TILE_WALL, 1, "deepslate_tile_wall_from_cobbled_deepslate_stonecutting"),
    (ITEM_DEEPSLATE_BRICKS, ITEM_DEEPSLATE_TILE_WALL, 1, "deepslate_tile_wall_from_deepslate_bricks_stonecutting"),
    (ITEM_DEEPSLATE, ITEM_DEEPSLATE_TILE_WALL, 1, "deepslate_tile_wall_from_deepslate_stonecutting"),
    (ITEM_DEEPSLATE_TILES, ITEM_DEEPSLATE_TILE_WALL, 1, "deepslate_tile_wall_from_deepslate_tiles_stonecutting"),
    (ITEM_POLISHED_DEEPSLATE, ITEM_DEEPSLATE_TILE_WALL, 1, "deepslate_tile_wall_from_polished_deepslate_stonecutting"),
    (ITEM_COBBLED_DEEPSLATE, ITEM_DEEPSLATE_TILES, 1, "deepslate_tiles_from_cobbled_deepslate_stonecutting"),
    (ITEM_DEEPSLATE_BRICKS, ITEM_DEEPSLATE_TILES, 1, "deepslate_tiles_from_deepslate_bricks_stonecutting"),
    (ITEM_DEEPSLATE, ITEM_DEEPSLATE_TILES, 1, "deepslate_tiles_from_deepslate_stonecutting"),
    (ITEM_POLISHED_DEEPSLATE, ITEM_DEEPSLATE_TILES, 1, "deepslate_tiles_from_polished_deepslate_stonecutting"),
    (ITEM_DIORITE, ITEM_DIORITE_SLAB, 2, "diorite_slab_from_diorite_stonecutting"),
    (ITEM_DIORITE, ITEM_DIORITE_STAIRS, 1, "diorite_stairs_from_diorite_stonecutting"),
    (ITEM_DIORITE, ITEM_DIORITE_WALL, 1, "diorite_wall_from_diorite_stonecutting"),
    (ITEM_END_STONE_BRICKS, ITEM_END_STONE_BRICK_SLAB, 2, "end_stone_brick_slab_from_end_stone_bricks_stonecutting"),
    (ITEM_END_STONE, ITEM_END_STONE_BRICK_SLAB, 2, "end_stone_brick_slab_from_end_stone_stonecutting"),
    (ITEM_END_STONE_BRICKS, ITEM_END_STONE_BRICK_STAIRS, 1, "end_stone_brick_stairs_from_end_stone_bricks_stonecutting"),
    (ITEM_END_STONE, ITEM_END_STONE_BRICK_STAIRS, 1, "end_stone_brick_stairs_from_end_stone_stonecutting"),
    (ITEM_END_STONE_BRICKS, ITEM_END_STONE_BRICK_WALL, 1, "end_stone_brick_wall_from_end_stone_bricks_stonecutting"),
    (ITEM_END_STONE, ITEM_END_STONE_BRICK_WALL, 1, "end_stone_brick_wall_from_end_stone_stonecutting"),
    (ITEM_END_STONE, ITEM_END_STONE_BRICKS, 1, "end_stone_bricks_from_end_stone_stonecutting"),
    (ITEM_EXPOSED_COPPER, ITEM_EXPOSED_CHISELED_COPPER, 4, "exposed_chiseled_copper_from_exposed_copper_stonecutting"),
    (ITEM_EXPOSED_CUT_COPPER, ITEM_EXPOSED_CHISELED_COPPER, 1, "exposed_chiseled_copper_from_exposed_cut_copper_stonecutting"),
    (ITEM_EXPOSED_COPPER, ITEM_EXPOSED_COPPER_GRATE, 4, "exposed_copper_grate_from_exposed_copper_stonecutting"),
    (ITEM_EXPOSED_COPPER, ITEM_EXPOSED_CUT_COPPER, 4, "exposed_cut_copper_from_exposed_copper_stonecutting"),
    (ITEM_EXPOSED_COPPER, ITEM_EXPOSED_CUT_COPPER_SLAB, 8, "exposed_cut_copper_slab_from_exposed_copper_stonecutting"),
    (ITEM_EXPOSED_CUT_COPPER, ITEM_EXPOSED_CUT_COPPER_SLAB, 2, "exposed_cut_copper_slab_from_exposed_cut_copper_stonecutting"),
    (ITEM_EXPOSED_COPPER, ITEM_EXPOSED_CUT_COPPER_STAIRS, 4, "exposed_cut_copper_stairs_from_exposed_copper_stonecutting"),
    (ITEM_EXPOSED_CUT_COPPER, ITEM_EXPOSED_CUT_COPPER_STAIRS, 1, "exposed_cut_copper_stairs_from_exposed_cut_copper_stonecutting"),
    (ITEM_GRANITE, ITEM_GRANITE_SLAB, 2, "granite_slab_from_granite_stonecutting"),
    (ITEM_GRANITE, ITEM_GRANITE_STAIRS, 1, "granite_stairs_from_granite_stonecutting"),
    (ITEM_GRANITE, ITEM_GRANITE_WALL, 1, "granite_wall_from_granite_stonecutting"),
    (ITEM_GRAY_CONCRETE, ITEM_GRAY_CONCRETE_SLAB, 2, "gray_concrete_slab_from_gray_concrete_stonecutting"),
    (ITEM_GRAY_CONCRETE, ITEM_GRAY_CONCRETE_STAIRS, 1, "gray_concrete_stairs_from_gray_concrete_stonecutting"),
    (ITEM_GREEN_CONCRETE, ITEM_GREEN_CONCRETE_SLAB, 2, "green_concrete_slab_from_green_concrete_stonecutting"),
    (ITEM_GREEN_CONCRETE, ITEM_GREEN_CONCRETE_STAIRS, 1, "green_concrete_stairs_from_green_concrete_stonecutting"),
    (ITEM_LIGHT_BLUE_CONCRETE, ITEM_LIGHT_BLUE_CONCRETE_SLAB, 2, "light_blue_concrete_slab_from_light_blue_concrete_stonecutting"),
    (ITEM_LIGHT_BLUE_CONCRETE, ITEM_LIGHT_BLUE_CONCRETE_STAIRS, 1, "light_blue_concrete_stairs_from_light_blue_concrete_stonecutting"),
    (ITEM_LIGHT_GRAY_CONCRETE, ITEM_LIGHT_GRAY_CONCRETE_SLAB, 2, "light_gray_concrete_slab_from_light_gray_concrete_stonecutting"),
    (ITEM_LIGHT_GRAY_CONCRETE, ITEM_LIGHT_GRAY_CONCRETE_STAIRS, 1, "light_gray_concrete_stairs_from_light_gray_concrete_stonecutting"),
    (ITEM_LIME_CONCRETE, ITEM_LIME_CONCRETE_SLAB, 2, "lime_concrete_slab_from_lime_concrete_stonecutting"),
    (ITEM_LIME_CONCRETE, ITEM_LIME_CONCRETE_STAIRS, 1, "lime_concrete_stairs_from_lime_concrete_stonecutting"),
    (ITEM_MAGENTA_CONCRETE, ITEM_MAGENTA_CONCRETE_SLAB, 2, "magenta_concrete_slab_from_magenta_concrete_stonecutting"),
    (ITEM_MAGENTA_CONCRETE, ITEM_MAGENTA_CONCRETE_STAIRS, 1, "magenta_concrete_stairs_from_magenta_concrete_stonecutting"),
    (ITEM_MOSSY_COBBLESTONE, ITEM_MOSSY_COBBLESTONE_SLAB, 2, "mossy_cobblestone_slab_from_mossy_cobblestone_stonecutting"),
    (ITEM_MOSSY_COBBLESTONE, ITEM_MOSSY_COBBLESTONE_STAIRS, 1, "mossy_cobblestone_stairs_from_mossy_cobblestone_stonecutting"),
    (ITEM_MOSSY_COBBLESTONE, ITEM_MOSSY_COBBLESTONE_WALL, 1, "mossy_cobblestone_wall_from_mossy_cobblestone_stonecutting"),
    (ITEM_MOSSY_STONE_BRICKS, ITEM_MOSSY_STONE_BRICK_SLAB, 2, "mossy_stone_brick_slab_from_mossy_stone_bricks_stonecutting"),
    (ITEM_MOSSY_STONE_BRICKS, ITEM_MOSSY_STONE_BRICK_STAIRS, 1, "mossy_stone_brick_stairs_from_mossy_stone_bricks_stonecutting"),
    (ITEM_MOSSY_STONE_BRICKS, ITEM_MOSSY_STONE_BRICK_WALL, 1, "mossy_stone_brick_wall_from_mossy_stone_bricks_stonecutting"),
    (ITEM_MUD_BRICKS, ITEM_MUD_BRICK_SLAB, 2, "mud_brick_slab_from_mud_bricks_stonecutting"),
    (ITEM_MUD_BRICKS, ITEM_MUD_BRICK_STAIRS, 1, "mud_brick_stairs_from_mud_bricks_stonecutting"),
    (ITEM_MUD_BRICKS, ITEM_MUD_BRICK_WALL, 1, "mud_brick_wall_from_mud_bricks_stonecutting"),
    (ITEM_NETHER_BRICKS, ITEM_NETHER_BRICK_SLAB, 2, "nether_brick_slab_from_nether_bricks_stonecutting"),
    (ITEM_NETHER_BRICKS, ITEM_NETHER_BRICK_STAIRS, 1, "nether_brick_stairs_from_nether_bricks_stonecutting"),
    (ITEM_NETHER_BRICKS, ITEM_NETHER_BRICK_WALL, 1, "nether_brick_wall_from_nether_bricks_stonecutting"),
    (ITEM_ORANGE_CONCRETE, ITEM_ORANGE_CONCRETE_SLAB, 2, "orange_concrete_slab_from_orange_concrete_stonecutting"),
    (ITEM_ORANGE_CONCRETE, ITEM_ORANGE_CONCRETE_STAIRS, 1, "orange_concrete_stairs_from_orange_concrete_stonecutting"),
    (ITEM_OXIDIZED_COPPER, ITEM_OXIDIZED_CHISELED_COPPER, 4, "oxidized_chiseled_copper_from_oxidized_copper_stonecutting"),
    (ITEM_OXIDIZED_CUT_COPPER, ITEM_OXIDIZED_CHISELED_COPPER, 1, "oxidized_chiseled_copper_from_oxidized_cut_copper_stonecutting"),
    (ITEM_OXIDIZED_COPPER, ITEM_OXIDIZED_COPPER_GRATE, 4, "oxidized_copper_grate_from_oxidized_copper_stonecutting"),
    (ITEM_OXIDIZED_COPPER, ITEM_OXIDIZED_CUT_COPPER, 4, "oxidized_cut_copper_from_oxidized_copper_stonecutting"),
    (ITEM_OXIDIZED_COPPER, ITEM_OXIDIZED_CUT_COPPER_SLAB, 8, "oxidized_cut_copper_slab_from_oxidized_copper_stonecutting"),
    (ITEM_OXIDIZED_CUT_COPPER, ITEM_OXIDIZED_CUT_COPPER_SLAB, 2, "oxidized_cut_copper_slab_from_oxidized_cut_copper_stonecutting"),
    (ITEM_OXIDIZED_COPPER, ITEM_OXIDIZED_CUT_COPPER_STAIRS, 4, "oxidized_cut_copper_stairs_from_oxidized_copper_stonecutting"),
    (ITEM_OXIDIZED_CUT_COPPER, ITEM_OXIDIZED_CUT_COPPER_STAIRS, 1, "oxidized_cut_copper_stairs_from_oxidized_cut_copper_stonecutting"),
    (ITEM_PINK_CONCRETE, ITEM_PINK_CONCRETE_SLAB, 2, "pink_concrete_slab_from_pink_concrete_stonecutting"),
    (ITEM_PINK_CONCRETE, ITEM_PINK_CONCRETE_STAIRS, 1, "pink_concrete_stairs_from_pink_concrete_stonecutting"),
    (ITEM_ANDESITE, ITEM_POLISHED_ANDESITE, 1, "polished_andesite_from_andesite_stonecutting"),
    (ITEM_ANDESITE, ITEM_POLISHED_ANDESITE_SLAB, 2, "polished_andesite_slab_from_andesite_stonecutting"),
    (ITEM_POLISHED_ANDESITE, ITEM_POLISHED_ANDESITE_SLAB, 2, "polished_andesite_slab_from_polished_andesite_stonecutting"),
    (ITEM_ANDESITE, ITEM_POLISHED_ANDESITE_STAIRS, 1, "polished_andesite_stairs_from_andesite_stonecutting"),
    (ITEM_POLISHED_ANDESITE, ITEM_POLISHED_ANDESITE_STAIRS, 1, "polished_andesite_stairs_from_polished_andesite_stonecutting"),
    (ITEM_BASALT, ITEM_POLISHED_BASALT, 1, "polished_basalt_from_basalt_stonecutting"),
    (ITEM_BLACKSTONE, ITEM_POLISHED_BLACKSTONE_BRICK_SLAB, 2, "polished_blackstone_brick_slab_from_blackstone_stonecutting"),
    (ITEM_POLISHED_BLACKSTONE_BRICKS, ITEM_POLISHED_BLACKSTONE_BRICK_SLAB, 2, "polished_blackstone_brick_slab_from_polished_blackstone_bricks_stonecutting"),
    (ITEM_POLISHED_BLACKSTONE, ITEM_POLISHED_BLACKSTONE_BRICK_SLAB, 2, "polished_blackstone_brick_slab_from_polished_blackstone_stonecutting"),
    (ITEM_BLACKSTONE, ITEM_POLISHED_BLACKSTONE_BRICK_STAIRS, 1, "polished_blackstone_brick_stairs_from_blackstone_stonecutting"),
    (ITEM_POLISHED_BLACKSTONE_BRICKS, ITEM_POLISHED_BLACKSTONE_BRICK_STAIRS, 1, "polished_blackstone_brick_stairs_from_polished_blackstone_bricks_stonecutting"),
    (ITEM_POLISHED_BLACKSTONE, ITEM_POLISHED_BLACKSTONE_BRICK_STAIRS, 1, "polished_blackstone_brick_stairs_from_polished_blackstone_stonecutting"),
    (ITEM_BLACKSTONE, ITEM_POLISHED_BLACKSTONE_BRICK_WALL, 1, "polished_blackstone_brick_wall_from_blackstone_stonecutting"),
    (ITEM_POLISHED_BLACKSTONE_BRICKS, ITEM_POLISHED_BLACKSTONE_BRICK_WALL, 1, "polished_blackstone_brick_wall_from_polished_blackstone_bricks_stonecutting"),
    (ITEM_POLISHED_BLACKSTONE, ITEM_POLISHED_BLACKSTONE_BRICK_WALL, 1, "polished_blackstone_brick_wall_from_polished_blackstone_stonecutting"),
    (ITEM_BLACKSTONE, ITEM_POLISHED_BLACKSTONE_BRICKS, 1, "polished_blackstone_bricks_from_blackstone_stonecutting"),
    (ITEM_POLISHED_BLACKSTONE, ITEM_POLISHED_BLACKSTONE_BRICKS, 1, "polished_blackstone_bricks_from_polished_blackstone_stonecutting"),
    (ITEM_BLACKSTONE, ITEM_POLISHED_BLACKSTONE, 1, "polished_blackstone_from_blackstone_stonecutting"),
    (ITEM_BLACKSTONE, ITEM_POLISHED_BLACKSTONE_SLAB, 2, "polished_blackstone_slab_from_blackstone_stonecutting"),
    (ITEM_POLISHED_BLACKSTONE, ITEM_POLISHED_BLACKSTONE_SLAB, 2, "polished_blackstone_slab_from_polished_blackstone_stonecutting"),
    (ITEM_BLACKSTONE, ITEM_POLISHED_BLACKSTONE_STAIRS, 1, "polished_blackstone_stairs_from_blackstone_stonecutting"),
    (ITEM_POLISHED_BLACKSTONE, ITEM_POLISHED_BLACKSTONE_STAIRS, 1, "polished_blackstone_stairs_from_polished_blackstone_stonecutting"),
    (ITEM_BLACKSTONE, ITEM_POLISHED_BLACKSTONE_WALL, 1, "polished_blackstone_wall_from_blackstone_stonecutting"),
    (ITEM_POLISHED_BLACKSTONE, ITEM_POLISHED_BLACKSTONE_WALL, 1, "polished_blackstone_wall_from_polished_blackstone_stonecutting"),
    (ITEM_CINNABAR, ITEM_POLISHED_CINNABAR, 1, "polished_cinnabar_from_cinnabar_stonecutting"),
    (ITEM_CINNABAR, ITEM_POLISHED_CINNABAR_SLAB, 2, "polished_cinnabar_slab_from_cinnabar_stonecutting"),
    (ITEM_POLISHED_CINNABAR, ITEM_POLISHED_CINNABAR_SLAB, 2, "polished_cinnabar_slab_from_polished_cinnabar_stonecutting"),
    (ITEM_CINNABAR, ITEM_POLISHED_CINNABAR_STAIRS, 1, "polished_cinnabar_stairs_from_cinnabar_stonecutting"),
    (ITEM_POLISHED_CINNABAR, ITEM_POLISHED_CINNABAR_STAIRS, 1, "polished_cinnabar_stairs_from_polished_cinnabar_stonecutting"),
    (ITEM_CINNABAR, ITEM_POLISHED_CINNABAR_WALL, 1, "polished_cinnabar_wall_from_cinnabar_stonecutting"),
    (ITEM_POLISHED_CINNABAR, ITEM_POLISHED_CINNABAR_WALL, 1, "polished_cinnabar_wall_from_polished_cinnabar_stonecutting"),
    (ITEM_COBBLED_DEEPSLATE, ITEM_POLISHED_DEEPSLATE, 1, "polished_deepslate_from_cobbled_deepslate_stonecutting"),
    (ITEM_DEEPSLATE, ITEM_POLISHED_DEEPSLATE, 1, "polished_deepslate_from_deepslate_stonecutting"),
    (ITEM_COBBLED_DEEPSLATE, ITEM_POLISHED_DEEPSLATE_SLAB, 2, "polished_deepslate_slab_from_cobbled_deepslate_stonecutting"),
    (ITEM_DEEPSLATE, ITEM_POLISHED_DEEPSLATE_SLAB, 2, "polished_deepslate_slab_from_deepslate_stonecutting"),
    (ITEM_POLISHED_DEEPSLATE, ITEM_POLISHED_DEEPSLATE_SLAB, 2, "polished_deepslate_slab_from_polished_deepslate_stonecutting"),
    (ITEM_COBBLED_DEEPSLATE, ITEM_POLISHED_DEEPSLATE_STAIRS, 1, "polished_deepslate_stairs_from_cobbled_deepslate_stonecutting"),
    (ITEM_DEEPSLATE, ITEM_POLISHED_DEEPSLATE_STAIRS, 1, "polished_deepslate_stairs_from_deepslate_stonecutting"),
    (ITEM_POLISHED_DEEPSLATE, ITEM_POLISHED_DEEPSLATE_STAIRS, 1, "polished_deepslate_stairs_from_polished_deepslate_stonecutting"),
    (ITEM_COBBLED_DEEPSLATE, ITEM_POLISHED_DEEPSLATE_WALL, 1, "polished_deepslate_wall_from_cobbled_deepslate_stonecutting"),
    (ITEM_DEEPSLATE, ITEM_POLISHED_DEEPSLATE_WALL, 1, "polished_deepslate_wall_from_deepslate_stonecutting"),
    (ITEM_POLISHED_DEEPSLATE, ITEM_POLISHED_DEEPSLATE_WALL, 1, "polished_deepslate_wall_from_polished_deepslate_stonecutting"),
    (ITEM_DIORITE, ITEM_POLISHED_DIORITE, 1, "polished_diorite_from_diorite_stonecutting"),
    (ITEM_DIORITE, ITEM_POLISHED_DIORITE_SLAB, 2, "polished_diorite_slab_from_diorite_stonecutting"),
    (ITEM_POLISHED_DIORITE, ITEM_POLISHED_DIORITE_SLAB, 2, "polished_diorite_slab_from_polished_diorite_stonecutting"),
    (ITEM_DIORITE, ITEM_POLISHED_DIORITE_STAIRS, 1, "polished_diorite_stairs_from_diorite_stonecutting"),
    (ITEM_POLISHED_DIORITE, ITEM_POLISHED_DIORITE_STAIRS, 1, "polished_diorite_stairs_from_polished_diorite_stonecutting"),
    (ITEM_GRANITE, ITEM_POLISHED_GRANITE, 1, "polished_granite_from_granite_stonecutting"),
    (ITEM_GRANITE, ITEM_POLISHED_GRANITE_SLAB, 2, "polished_granite_slab_from_granite_stonecutting"),
    (ITEM_POLISHED_GRANITE, ITEM_POLISHED_GRANITE_SLAB, 2, "polished_granite_slab_from_polished_granite_stonecutting"),
    (ITEM_GRANITE, ITEM_POLISHED_GRANITE_STAIRS, 1, "polished_granite_stairs_from_granite_stonecutting"),
    (ITEM_POLISHED_GRANITE, ITEM_POLISHED_GRANITE_STAIRS, 1, "polished_granite_stairs_from_polished_granite_stonecutting"),
    (ITEM_SULFUR, ITEM_POLISHED_SULFUR, 1, "polished_sulfur_from_sulfur_stonecutting"),
    (ITEM_POLISHED_SULFUR, ITEM_POLISHED_SULFUR_SLAB, 2, "polished_sulfur_slab_from_polished_sulfur_stonecutting"),
    (ITEM_SULFUR, ITEM_POLISHED_SULFUR_SLAB, 2, "polished_sulfur_slab_from_sulfur_stonecutting"),
    (ITEM_POLISHED_SULFUR, ITEM_POLISHED_SULFUR_STAIRS, 1, "polished_sulfur_stairs_from_polished_sulfur_stonecutting"),
    (ITEM_SULFUR, ITEM_POLISHED_SULFUR_STAIRS, 1, "polished_sulfur_stairs_from_sulfur_stonecutting"),
    (ITEM_POLISHED_SULFUR, ITEM_POLISHED_SULFUR_WALL, 1, "polished_sulfur_wall_from_polished_sulfur_stonecutting"),
    (ITEM_SULFUR, ITEM_POLISHED_SULFUR_WALL, 1, "polished_sulfur_wall_from_sulfur_stonecutting"),
    (ITEM_TUFF, ITEM_POLISHED_TUFF, 1, "polished_tuff_from_tuff_stonecutting"),
    (ITEM_POLISHED_TUFF, ITEM_POLISHED_TUFF_SLAB, 2, "polished_tuff_slab_from_polished_tuff_stonecutting"),
    (ITEM_TUFF, ITEM_POLISHED_TUFF_SLAB, 2, "polished_tuff_slab_from_tuff_stonecutting"),
    (ITEM_POLISHED_TUFF, ITEM_POLISHED_TUFF_STAIRS, 1, "polished_tuff_stairs_from_polished_tuff_stonecutting"),
    (ITEM_TUFF, ITEM_POLISHED_TUFF_STAIRS, 1, "polished_tuff_stairs_from_tuff_stonecutting"),
    (ITEM_POLISHED_TUFF, ITEM_POLISHED_TUFF_WALL, 1, "polished_tuff_wall_from_polished_tuff_stonecutting"),
    (ITEM_TUFF, ITEM_POLISHED_TUFF_WALL, 1, "polished_tuff_wall_from_tuff_stonecutting"),
    (ITEM_PRISMARINE_BRICKS, ITEM_PRISMARINE_BRICK_SLAB, 2, "prismarine_brick_slab_from_prismarine_bricks_stonecutting"),
    (ITEM_PRISMARINE_BRICKS, ITEM_PRISMARINE_BRICK_STAIRS, 1, "prismarine_brick_stairs_from_prismarine_bricks_stonecutting"),
    (ITEM_PRISMARINE, ITEM_PRISMARINE_SLAB, 2, "prismarine_slab_from_prismarine_stonecutting"),
    (ITEM_PRISMARINE, ITEM_PRISMARINE_STAIRS, 1, "prismarine_stairs_from_prismarine_stonecutting"),
    (ITEM_PRISMARINE, ITEM_PRISMARINE_WALL, 1, "prismarine_wall_from_prismarine_stonecutting"),
    (ITEM_PURPLE_CONCRETE, ITEM_PURPLE_CONCRETE_SLAB, 2, "purple_concrete_slab_from_purple_concrete_stonecutting"),
    (ITEM_PURPLE_CONCRETE, ITEM_PURPLE_CONCRETE_STAIRS, 1, "purple_concrete_stairs_from_purple_concrete_stonecutting"),
    (ITEM_PURPUR_BLOCK, ITEM_PURPUR_PILLAR, 1, "purpur_pillar_from_purpur_block_stonecutting"),
    (ITEM_PURPUR_BLOCK, ITEM_PURPUR_SLAB, 2, "purpur_slab_from_purpur_block_stonecutting"),
    (ITEM_PURPUR_BLOCK, ITEM_PURPUR_STAIRS, 1, "purpur_stairs_from_purpur_block_stonecutting"),
    (ITEM_QUARTZ_BLOCK, ITEM_QUARTZ_BRICKS, 1, "quartz_bricks_from_quartz_block_stonecutting"),
    (ITEM_QUARTZ_BLOCK, ITEM_QUARTZ_PILLAR, 1, "quartz_pillar_from_quartz_block_stonecutting"),
    (ITEM_QUARTZ_BLOCK, ITEM_QUARTZ_SLAB, 2, "quartz_slab_from_quartz_block_stonecutting"),
    (ITEM_QUARTZ_BLOCK, ITEM_QUARTZ_STAIRS, 1, "quartz_stairs_from_quartz_block_stonecutting"),
    (ITEM_RED_CONCRETE, ITEM_RED_CONCRETE_SLAB, 2, "red_concrete_slab_from_red_concrete_stonecutting"),
    (ITEM_RED_CONCRETE, ITEM_RED_CONCRETE_STAIRS, 1, "red_concrete_stairs_from_red_concrete_stonecutting"),
    (ITEM_RED_NETHER_BRICKS, ITEM_RED_NETHER_BRICK_SLAB, 2, "red_nether_brick_slab_from_red_nether_bricks_stonecutting"),
    (ITEM_RED_NETHER_BRICKS, ITEM_RED_NETHER_BRICK_STAIRS, 1, "red_nether_brick_stairs_from_red_nether_bricks_stonecutting"),
    (ITEM_RED_NETHER_BRICKS, ITEM_RED_NETHER_BRICK_WALL, 1, "red_nether_brick_wall_from_red_nether_bricks_stonecutting"),
    (ITEM_RED_SANDSTONE, ITEM_RED_SANDSTONE_SLAB, 2, "red_sandstone_slab_from_red_sandstone_stonecutting"),
    (ITEM_RED_SANDSTONE, ITEM_RED_SANDSTONE_STAIRS, 1, "red_sandstone_stairs_from_red_sandstone_stonecutting"),
    (ITEM_RED_SANDSTONE, ITEM_RED_SANDSTONE_WALL, 1, "red_sandstone_wall_from_red_sandstone_stonecutting"),
    (ITEM_RESIN_BRICKS, ITEM_RESIN_BRICK_SLAB, 2, "resin_brick_slab_from_resin_bricks_stonecutting"),
    (ITEM_RESIN_BRICKS, ITEM_RESIN_BRICK_STAIRS, 1, "resin_brick_stairs_from_resin_bricks_stonecutting"),
    (ITEM_RESIN_BRICKS, ITEM_RESIN_BRICK_WALL, 1, "resin_brick_wall_from_resin_bricks_stonecutting"),
    (ITEM_SANDSTONE, ITEM_SANDSTONE_SLAB, 2, "sandstone_slab_from_sandstone_stonecutting"),
    (ITEM_SANDSTONE, ITEM_SANDSTONE_STAIRS, 1, "sandstone_stairs_from_sandstone_stonecutting"),
    (ITEM_SANDSTONE, ITEM_SANDSTONE_WALL, 1, "sandstone_wall_from_sandstone_stonecutting"),
    (ITEM_SMOOTH_QUARTZ, ITEM_SMOOTH_QUARTZ_SLAB, 2, "smooth_quartz_slab_from_smooth_quartz_stonecutting"),
    (ITEM_SMOOTH_QUARTZ, ITEM_SMOOTH_QUARTZ_STAIRS, 1, "smooth_quartz_stairs_from_smooth_quartz_stonecutting"),
    (ITEM_SMOOTH_RED_SANDSTONE, ITEM_SMOOTH_RED_SANDSTONE_SLAB, 2, "smooth_red_sandstone_slab_from_smooth_red_sandstone_stonecutting"),
    (ITEM_SMOOTH_RED_SANDSTONE, ITEM_SMOOTH_RED_SANDSTONE_STAIRS, 1, "smooth_red_sandstone_stairs_from_smooth_red_sandstone_stonecutting"),
    (ITEM_SMOOTH_SANDSTONE, ITEM_SMOOTH_SANDSTONE_SLAB, 2, "smooth_sandstone_slab_from_smooth_sandstone_stonecutting"),
    (ITEM_SMOOTH_SANDSTONE, ITEM_SMOOTH_SANDSTONE_STAIRS, 1, "smooth_sandstone_stairs_from_smooth_sandstone_stonecutting"),
    (ITEM_SMOOTH_STONE, ITEM_SMOOTH_STONE_SLAB, 2, "smooth_stone_slab_from_smooth_stone_stonecutting"),
    (ITEM_STONE_BRICKS, ITEM_STONE_BRICK_SLAB, 2, "stone_brick_slab_from_stone_bricks_stonecutting"),
    (ITEM_STONE, ITEM_STONE_BRICK_SLAB, 2, "stone_brick_slab_from_stone_stonecutting"),
    (ITEM_STONE_BRICKS, ITEM_STONE_BRICK_STAIRS, 1, "stone_brick_stairs_from_stone_bricks_stonecutting"),
    (ITEM_STONE, ITEM_STONE_BRICK_STAIRS, 1, "stone_brick_stairs_from_stone_stonecutting"),
    (ITEM_STONE_BRICKS, ITEM_STONE_BRICK_WALL, 1, "stone_brick_wall_from_stone_bricks_stonecutting"),
    (ITEM_STONE, ITEM_STONE_BRICK_WALL, 1, "stone_brick_wall_from_stone_stonecutting"),
    (ITEM_STONE, ITEM_STONE_BRICKS, 1, "stone_bricks_from_stone_stonecutting"),
    (ITEM_STONE, ITEM_STONE_SLAB, 2, "stone_slab_from_stone_stonecutting"),
    (ITEM_STONE, ITEM_STONE_STAIRS, 1, "stone_stairs_from_stone_stonecutting"),
    (ITEM_POLISHED_SULFUR, ITEM_SULFUR_BRICK_SLAB, 2, "sulfur_brick_slab_from_polished_sulfur_stonecutting"),
    (ITEM_SULFUR_BRICKS, ITEM_SULFUR_BRICK_SLAB, 2, "sulfur_brick_slab_from_sulfur_bricks_stonecutting"),
    (ITEM_SULFUR, ITEM_SULFUR_BRICK_SLAB, 2, "sulfur_brick_slab_from_sulfur_stonecutting"),
    (ITEM_POLISHED_SULFUR, ITEM_SULFUR_BRICK_STAIRS, 1, "sulfur_brick_stairs_from_polished_sulfur_stonecutting"),
    (ITEM_SULFUR_BRICKS, ITEM_SULFUR_BRICK_STAIRS, 1, "sulfur_brick_stairs_from_sulfur_bricks_stonecutting"),
    (ITEM_SULFUR, ITEM_SULFUR_BRICK_STAIRS, 1, "sulfur_brick_stairs_from_sulfur_stonecutting"),
    (ITEM_POLISHED_SULFUR, ITEM_SULFUR_BRICK_WALL, 1, "sulfur_brick_wall_from_polished_sulfur_stonecutting"),
    (ITEM_SULFUR_BRICKS, ITEM_SULFUR_BRICK_WALL, 1, "sulfur_brick_wall_from_sulfur_bricks_stonecutting"),
    (ITEM_SULFUR, ITEM_SULFUR_BRICK_WALL, 1, "sulfur_brick_wall_from_sulfur_stonecutting"),
    (ITEM_POLISHED_SULFUR, ITEM_SULFUR_BRICKS, 1, "sulfur_bricks_from_polished_sulfur_stonecutting"),
    (ITEM_SULFUR, ITEM_SULFUR_BRICKS, 1, "sulfur_bricks_from_sulfur_stonecutting"),
    (ITEM_SULFUR, ITEM_SULFUR_SLAB, 2, "sulfur_slab_from_sulfur_stonecutting"),
    (ITEM_SULFUR, ITEM_SULFUR_STAIRS, 1, "sulfur_stairs_from_sulfur_stonecutting"),
    (ITEM_SULFUR, ITEM_SULFUR_WALL, 1, "sulfur_wall_from_sulfur_stonecutting"),
    (ITEM_POLISHED_TUFF, ITEM_TUFF_BRICK_SLAB, 2, "tuff_brick_slab_from_polished_tuff_stonecutting"),
    (ITEM_TUFF_BRICKS, ITEM_TUFF_BRICK_SLAB, 2, "tuff_brick_slab_from_tuff_bricks_stonecutting"),
    (ITEM_TUFF, ITEM_TUFF_BRICK_SLAB, 2, "tuff_brick_slab_from_tuff_stonecutting"),
    (ITEM_POLISHED_TUFF, ITEM_TUFF_BRICK_STAIRS, 1, "tuff_brick_stairs_from_polished_tuff_stonecutting"),
    (ITEM_TUFF_BRICKS, ITEM_TUFF_BRICK_STAIRS, 1, "tuff_brick_stairs_from_tuff_bricks_stonecutting"),
    (ITEM_TUFF, ITEM_TUFF_BRICK_STAIRS, 1, "tuff_brick_stairs_from_tuff_stonecutting"),
    (ITEM_POLISHED_TUFF, ITEM_TUFF_BRICK_WALL, 1, "tuff_brick_wall_from_polished_tuff_stonecutting"),
    (ITEM_TUFF_BRICKS, ITEM_TUFF_BRICK_WALL, 1, "tuff_brick_wall_from_tuff_bricks_stonecutting"),
    (ITEM_TUFF, ITEM_TUFF_BRICK_WALL, 1, "tuff_brick_wall_from_tuff_stonecutting"),
    (ITEM_POLISHED_TUFF, ITEM_TUFF_BRICKS, 1, "tuff_bricks_from_polished_tuff_stonecutting"),
    (ITEM_TUFF, ITEM_TUFF_BRICKS, 1, "tuff_bricks_from_tuff_stonecutting"),
    (ITEM_TUFF, ITEM_TUFF_SLAB, 2, "tuff_slab_from_tuff_stonecutting"),
    (ITEM_TUFF, ITEM_TUFF_STAIRS, 1, "tuff_stairs_from_tuff_stonecutting"),
    (ITEM_TUFF, ITEM_TUFF_WALL, 1, "tuff_wall_from_tuff_stonecutting"),
    (ITEM_WAXED_COPPER_BLOCK, ITEM_WAXED_CHISELED_COPPER, 4, "waxed_chiseled_copper_from_waxed_copper_block_stonecutting"),
    (ITEM_WAXED_CUT_COPPER, ITEM_WAXED_CHISELED_COPPER, 1, "waxed_chiseled_copper_from_waxed_cut_copper_stonecutting"),
    (ITEM_WAXED_COPPER_BLOCK, ITEM_WAXED_COPPER_GRATE, 4, "waxed_copper_grate_from_waxed_copper_block_stonecutting"),
    (ITEM_WAXED_COPPER_BLOCK, ITEM_WAXED_CUT_COPPER, 4, "waxed_cut_copper_from_waxed_copper_block_stonecutting"),
    (ITEM_WAXED_COPPER_BLOCK, ITEM_WAXED_CUT_COPPER_SLAB, 8, "waxed_cut_copper_slab_from_waxed_copper_block_stonecutting"),
    (ITEM_WAXED_CUT_COPPER, ITEM_WAXED_CUT_COPPER_SLAB, 2, "waxed_cut_copper_slab_from_waxed_cut_copper_stonecutting"),
    (ITEM_WAXED_COPPER_BLOCK, ITEM_WAXED_CUT_COPPER_STAIRS, 4, "waxed_cut_copper_stairs_from_waxed_copper_block_stonecutting"),
    (ITEM_WAXED_CUT_COPPER, ITEM_WAXED_CUT_COPPER_STAIRS, 1, "waxed_cut_copper_stairs_from_waxed_cut_copper_stonecutting"),
    (ITEM_WAXED_EXPOSED_COPPER, ITEM_WAXED_EXPOSED_CHISELED_COPPER, 4, "waxed_exposed_chiseled_copper_from_waxed_exposed_copper_stonecutting"),
    (ITEM_WAXED_EXPOSED_CUT_COPPER, ITEM_WAXED_EXPOSED_CHISELED_COPPER, 1, "waxed_exposed_chiseled_copper_from_waxed_exposed_cut_copper_stonecutting"),
    (ITEM_WAXED_EXPOSED_COPPER, ITEM_WAXED_EXPOSED_COPPER_GRATE, 4, "waxed_exposed_copper_grate_from_waxed_exposed_copper_stonecutting"),
    (ITEM_WAXED_EXPOSED_COPPER, ITEM_WAXED_EXPOSED_CUT_COPPER, 4, "waxed_exposed_cut_copper_from_waxed_exposed_copper_stonecutting"),
    (ITEM_WAXED_EXPOSED_COPPER, ITEM_WAXED_EXPOSED_CUT_COPPER_SLAB, 8, "waxed_exposed_cut_copper_slab_from_waxed_exposed_copper_stonecutting"),
    (ITEM_WAXED_EXPOSED_CUT_COPPER, ITEM_WAXED_EXPOSED_CUT_COPPER_SLAB, 2, "waxed_exposed_cut_copper_slab_from_waxed_exposed_cut_copper_stonecutting"),
    (ITEM_WAXED_EXPOSED_COPPER, ITEM_WAXED_EXPOSED_CUT_COPPER_STAIRS, 4, "waxed_exposed_cut_copper_stairs_from_waxed_exposed_copper_stonecutting"),
    (ITEM_WAXED_EXPOSED_CUT_COPPER, ITEM_WAXED_EXPOSED_CUT_COPPER_STAIRS, 1, "waxed_exposed_cut_copper_stairs_from_waxed_exposed_cut_copper_stonecutting"),
    (ITEM_WAXED_OXIDIZED_COPPER, ITEM_WAXED_OXIDIZED_CHISELED_COPPER, 4, "waxed_oxidized_chiseled_copper_from_waxed_oxidized_copper_stonecutting"),
    (ITEM_WAXED_OXIDIZED_CUT_COPPER, ITEM_WAXED_OXIDIZED_CHISELED_COPPER, 1, "waxed_oxidized_chiseled_copper_from_waxed_oxidized_cut_copper_stonecutting"),
    (ITEM_WAXED_OXIDIZED_COPPER, ITEM_WAXED_OXIDIZED_COPPER_GRATE, 4, "waxed_oxidized_copper_grate_from_waxed_oxidized_copper_stonecutting"),
    (ITEM_WAXED_OXIDIZED_COPPER, ITEM_WAXED_OXIDIZED_CUT_COPPER, 4, "waxed_oxidized_cut_copper_from_waxed_oxidized_copper_stonecutting"),
    (ITEM_WAXED_OXIDIZED_COPPER, ITEM_WAXED_OXIDIZED_CUT_COPPER_SLAB, 8, "waxed_oxidized_cut_copper_slab_from_waxed_oxidized_copper_stonecutting"),
    (ITEM_WAXED_OXIDIZED_CUT_COPPER, ITEM_WAXED_OXIDIZED_CUT_COPPER_SLAB, 2, "waxed_oxidized_cut_copper_slab_from_waxed_oxidized_cut_copper_stonecutting"),
    (ITEM_WAXED_OXIDIZED_COPPER, ITEM_WAXED_OXIDIZED_CUT_COPPER_STAIRS, 4, "waxed_oxidized_cut_copper_stairs_from_waxed_oxidized_copper_stonecutting"),
    (ITEM_WAXED_OXIDIZED_CUT_COPPER, ITEM_WAXED_OXIDIZED_CUT_COPPER_STAIRS, 1, "waxed_oxidized_cut_copper_stairs_from_waxed_oxidized_cut_copper_stonecutting"),
    (ITEM_WAXED_WEATHERED_COPPER, ITEM_WAXED_WEATHERED_CHISELED_COPPER, 4, "waxed_weathered_chiseled_copper_from_waxed_weathered_copper_stonecutting"),
    (ITEM_WAXED_WEATHERED_CUT_COPPER, ITEM_WAXED_WEATHERED_CHISELED_COPPER, 1, "waxed_weathered_chiseled_copper_from_waxed_weathered_cut_copper_stonecutting"),
    (ITEM_WAXED_WEATHERED_COPPER, ITEM_WAXED_WEATHERED_COPPER_GRATE, 4, "waxed_weathered_copper_grate_from_waxed_weathered_copper_stonecutting"),
    (ITEM_WAXED_WEATHERED_COPPER, ITEM_WAXED_WEATHERED_CUT_COPPER, 4, "waxed_weathered_cut_copper_from_waxed_weathered_copper_stonecutting"),
    (ITEM_WAXED_WEATHERED_COPPER, ITEM_WAXED_WEATHERED_CUT_COPPER_SLAB, 8, "waxed_weathered_cut_copper_slab_from_waxed_weathered_copper_stonecutting"),
    (ITEM_WAXED_WEATHERED_CUT_COPPER, ITEM_WAXED_WEATHERED_CUT_COPPER_SLAB, 2, "waxed_weathered_cut_copper_slab_from_waxed_weathered_cut_copper_stonecutting"),
    (ITEM_WAXED_WEATHERED_COPPER, ITEM_WAXED_WEATHERED_CUT_COPPER_STAIRS, 4, "waxed_weathered_cut_copper_stairs_from_waxed_weathered_copper_stonecutting"),
    (ITEM_WAXED_WEATHERED_CUT_COPPER, ITEM_WAXED_WEATHERED_CUT_COPPER_STAIRS, 1, "waxed_weathered_cut_copper_stairs_from_waxed_weathered_cut_copper_stonecutting"),
    (ITEM_WEATHERED_COPPER, ITEM_WEATHERED_CHISELED_COPPER, 4, "weathered_chiseled_copper_from_weathered_copper_stonecutting"),
    (ITEM_WEATHERED_CUT_COPPER, ITEM_WEATHERED_CHISELED_COPPER, 1, "weathered_chiseled_copper_from_weathered_cut_copper_stonecutting"),
    (ITEM_WEATHERED_COPPER, ITEM_WEATHERED_COPPER_GRATE, 4, "weathered_copper_grate_from_weathered_copper_stonecutting"),
    (ITEM_WEATHERED_COPPER, ITEM_WEATHERED_CUT_COPPER, 4, "weathered_cut_copper_from_weathered_copper_stonecutting"),
    (ITEM_WEATHERED_COPPER, ITEM_WEATHERED_CUT_COPPER_SLAB, 8, "weathered_cut_copper_slab_from_weathered_copper_stonecutting"),
    (ITEM_WEATHERED_CUT_COPPER, ITEM_WEATHERED_CUT_COPPER_SLAB, 2, "weathered_cut_copper_slab_from_weathered_cut_copper_stonecutting"),
    (ITEM_WEATHERED_COPPER, ITEM_WEATHERED_CUT_COPPER_STAIRS, 4, "weathered_cut_copper_stairs_from_weathered_copper_stonecutting"),
    (ITEM_WEATHERED_CUT_COPPER, ITEM_WEATHERED_CUT_COPPER_STAIRS, 1, "weathered_cut_copper_stairs_from_weathered_cut_copper_stonecutting"),
    (ITEM_WHITE_CONCRETE, ITEM_WHITE_CONCRETE_SLAB, 2, "white_concrete_slab_from_white_concrete_stonecutting"),
    (ITEM_WHITE_CONCRETE, ITEM_WHITE_CONCRETE_STAIRS, 1, "white_concrete_stairs_from_white_concrete_stonecutting"),
    (ITEM_YELLOW_CONCRETE, ITEM_YELLOW_CONCRETE_SLAB, 2, "yellow_concrete_slab_from_yellow_concrete_stonecutting"),
    (ITEM_YELLOW_CONCRETE, ITEM_YELLOW_CONCRETE_STAIRS, 1, "yellow_concrete_stairs_from_yellow_concrete_stonecutting"),
];
// === GEN-TABLE-END ===

/// P67 窗口/槽位（jar StonecutterMenu 真值：INPUT=0/RESULT=1，之后接标准背包36槽）。
pub const WINDOW_ID: i32 = 2;
pub const INPUT_SLOT: i16 = 0;
pub const RESULT_SLOT: i16 = 1;
/// 窗口内背包区 2..=37 -> 玩家槽 player=win+7（2->9主包起 … 37->44快捷栏末）。
pub const INV_BEGIN: i16 = 2;
pub const INV_END: i16 = 37;

/// 输入物品的全部切石产物（表序）。
pub fn results_for(input: i32) -> Vec<(i32, i32)> {
    STONECUTTING.iter().filter(|(i, _, _, _)| *i == input).map(|(_, o, c, _)| (*o, *c)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stonecutting_covers_jar_truth() {
        assert_eq!(STONECUTTING.len(), 351, "P67 jar直提切石配方总数");
        let stone = mc_registry::item_id("minecraft:stone").unwrap() as i32;
        let slab = mc_registry::item_id("minecraft:stone_slab").unwrap() as i32;
        assert!(results_for(stone).contains(&(slab, 2)), "stone->stone_slabx2");
        let andesite = mc_registry::item_id("minecraft:andesite").unwrap() as i32;
        assert!(results_for(andesite).len() >= 3, "andesite一进多出");
        let cob = mc_registry::item_id("minecraft:cobblestone").unwrap() as i32;
        assert!(!results_for(cob).is_empty(), "cobblestone有切石产物");
    }
}

