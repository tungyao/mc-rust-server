# 未解决问题（真机反馈，2026-11-30 夜，用户原版 26.3 实测）

> 本文件记录已定位但未动手（或判定为非 bug）的真机问题。修完一项即删一节，
> 对应任务见 `tasks/`（`python scripts/task.py list --status todo`）。

## Issue 1：砍树干“动画播两次、第二次才掉落”——真根因：STOP 后卡 620ms，修好待复验

- **用户原话**：打碎动画播放了 2 次，第二次才掉落（挖的是树干）；贴身也一样，
  和距离无关；关键细节：“第一次裂纹走完时方块消失，然后又播一次碎裂动画才掉落”。
- **包序列铁证（2026-12-01 临时 `TEMP-DIG-TRACE-4`，已删）**：两次真机挖掘都是
  教科书单循环——`(357,72,390)` START seq=1 → 3.0s → STOP seq=2 → `140->0` + drops=1；
  `(361,72,391)` 放置 seq=3 → START seq=4 → 3.0s → STOP seq=5 → `140->0` + drops=1。
  零回滚、零重复。
- **但 STOP→落包之间卡了 623ms / 622ms**（两次一秒不差）：裂纹播完那一刻方块
  还在，0.6 秒后才消失+迸发+掉落——体感正是“播完一次、停一下、又播一次才掉”。
- **根因**：挖原木必走 `apply_dig_effects → schedule_leaf_decay_around`，
  半径 3 的 343 次 `world.get`，而 `WorldGen::generate` 无缓存、每次整块重算
  （debug 下单次 1.7ms），343 次 = 633ms（实测同值），全程堵在 play 循环里，
  BlockUpdate 发不出去。石头/草不触发树叶扫描所以没事——这也解释了为什么
  bot（只挖石头）和之前的排查都没复现。
- **修复**：基底 chunk 只由 (seed, version) 决定、实例内不可变，给
  `MutableWorld` 加 64 块小缓存（`try_lock` 回落直算，永不死锁；淘汰只清不清）。
  同值复测 343 次 `get` 从 633ms → 1.9ms。回归：mc-world 218、mc-network lib 202、
  sound_particles e2e 3/3、play_actions 15/15、destroy_stage、admin_e2e 全绿；
  `live_bot smoke` / `dig_hold` PASS（按住期只剩 Ack，无中途包）。
- **待用户复验**：修复服已重启，贴身砍一根孤立原木。预期一次裂纹、一碎就掉。
- **状态**：已修，待真机确认后关闭；另：P88 双特效（放置播砍伐动画/挖掘双爆）
  已在 `6ffac7c` 修掉，放置已确认正常。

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
