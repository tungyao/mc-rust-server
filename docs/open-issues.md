# 未解决问题（真机反馈，2026-11-30 夜，用户原版 26.3 实测）

> 本文件记录已定位但未动手（或判定为非 bug）的真机问题。修完一项即删一节，
> 对应任务见 `tasks/`（`python scripts/task.py list --status todo`）。

## Issue 1：砍树干“动画播两次”——已定位到服务端双特效，真修，待复验

- **用户原话**：打碎动画播放了 2 次，第二次才掉落（挖的是树干）。
- **关键新证据（2026-12-01）**：用户报“放置原木也有砍伐的动画”。
  放置不可能触发挖掘进度，唯一能让放置播碎裂特效的就是服务端在
  `apply_block_outcome` 里对放置也发的 LevelEvent 2001（碎裂声+碎裂粒子）。
  同一处代码对真破坏还**同时**发 2001 + 显式 LevelParticles——客户端收到
  2001 本就自带一套粒子+音，第二套是重复的，视觉上“播两次”。
- **根因**：P88 口径错误。原版破坏只发 LevelEvent 2001（客户端自带粒子+音），
  不另发 LevelParticles；放置不发 2001。我们两处多发：破坏 2001+粒子双发，
  放置误发 2001。
- **修复**：`block_edit.rs` 碎裂特效只跟真破坏走（new air），只发 2001，
  不再发 LevelParticles；放置不再发任何碎裂特效。`broadcast_break_effects`、
  单测、e2e（`dig_broadcasts_level_event_only_to_viewer` /
  `place_emits_no_break_effects`）同步收敛；删掉已无用的 `break_particles_body`。
- **验证**：`sound_particles` lib 6/6 + e2e 3/3；`play_actions` 15/15、
  `destroy_stage` 4/4、`infra_batch1_e2e` 2/2；`live_bot smoke` PASS。
  （`dig_hold` 仿真此前已证服务端 START→STOP 单循环、无中途回滚。）
- **待用户复验**：修复服已重启，进服贴身砍一根孤立原木 + 放一根原木，
  预期都是一次效果、无重播。若还有“两次”，报时间点+坐标按秒捞包。
- **状态**：已修，待真机确认后关闭。

## Issue 2：工作台合成菜单（配方书）依旧没有内容——待 P93 真格式重写

- **现状（有意为之，先保进服）**：Join 只发空真形——`0x88` 发 `[0x00, 0x00]`
  （空 itemSets map + 空 stonecutter set）、`0x4B` 发空 Add
 （`replace=true` + 0 条目，体 `[0x00, 0x01]`，线序已按 jar 真值翻为 entries 先行）。
  配方书回到 P83 前的空白行为：界面能开、书是空的。
- **为什么不能直接发 1185 条**：真机已证伪两次——
  - `0x4B` 自定格式 → `DecoderException: recipe_book_add` + `No value with id 11`
    （`debug/disconnect-2026-11-30_22.57.32-client.txt`）；
  - `0x88` 1185 DynamicRecipe 自定格式 → `IdentifierException: ... minecraft:\u0004`
    （`debug/disconnect-2026-11-30_23.15.08-client.txt`）。
  真包与自定格式完全错位，见 `play_recipe_book.rs` / `play_update_recipes.rs` 模块头。
- **jar 真值（已用 `javap -c` 从本地 `26.3.jar` 逐字节确认，未入库）**：
  - `ClientboundRecipeBookAddPacket = (entries: List<Entry>, replace: bool)`，
    线序 `[entries...][replace]`；`Entry = (RecipeDisplayEntry, flags u8)`；
    `RecipeDisplayEntry = (displayId VarInt, display 类型注册表派发,
    group OptionalVarInt, category category注册表 id,
    craftingRequirements optional(list(Ingredient)))`。
  - `ClientboundUpdateRecipesPacket = (itemSets map, stonecutterRecipes set)`，
    空即 `[0x00, 0x00]`。
  - `ClientboundCommandsPacket` argument 节点 = name String + parser **注册表 VarInt id**
    （`bool=0/float=1/double=2/integer=3/long=4/string=5`，`bootstrap` 注册顺序）
    + props（bool 无载荷 / string `writeEnum` 序号 / 数字系 flags+BE 界值）——**已修完**。
- **P93 范围**：按以上真值实现 display/slot 类型注册表 + 各完整形（含 craftingStation）
  + category 注册表 + Ingredient codec + group/requirements + displayId 口径，
  恢复 1185 下发（构建器 `recipe_book_add_entries` / `update_recipes_entries` 已保留，
  单测照 pin，可直接复用）；`minecraft:*` parser 系、stonecutter 真内容、
  `place_ghost_recipe` 0x40 可分批。
- **验收**：原版客户端进服不掉线 + 配方书四页非空 + 绿书默认展开 + `/` 命令补全不断线。
- **状态**：`tasks/p93-recipe-book-true-format`（todo），明天做。
