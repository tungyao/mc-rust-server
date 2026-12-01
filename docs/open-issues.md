# 未解决问题（真机反馈，2026-11-30 夜，用户原版 26.3 实测）

> 本文件记录已定位但未动手（或判定为非 bug）的真机问题。修完一项即删一节，
> 对应任务见 `tasks/`（`python scripts/task.py list --status todo`）。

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
