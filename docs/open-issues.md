# 未解决问题（真机反馈，2026-11-30 夜，用户原版 26.3 实测）

> 本文件记录已定位但未动手（或判定为非 bug）的真机问题。修完一项即删一节，
> 对应任务见 `tasks/`（`python scripts/task.py list --status todo`）。

## Issue 1：砍树干“动画播两次、第二次才掉落”——已证伪为服务端问题，无需改代码

- **用户原话**：打碎动画播放了 2 次，第二次才掉落（挖的是树干）。
- **服务端追踪结论（2026-11-30，用临时 `dig trace` 复现，定位后已删除）**：
  当晚用户亲手挖的 4 个方块，每一个都是严格的一次循环、零回滚：
  - 橡木原木 `(359,72,384)`：START（seq=1，仅 ack）→ 3.0s → STOP（seq=2）→ 真落子 + 掉 1 原木
  - 草方块 `(360,71,382)`：START（seq=3）→ 1.1s → STOP（seq=4）→ 真落子 + 掉 2
  - 草方块 `(363,71,381)`：START（seq=5）→ 0.9s → STOP（seq=6）→ 真落子 + 掉 2
  - 橡木原木 `(359,73,384)`：START（seq=7）→ 3.2s → STOP（seq=8）→ 真落子 + 掉 1
  - 全程无 ABORT、无 rollback 重发、无重复 STOP。
- **根因（站位，不是 bug）**：用户当时站 `(359.5~360.2, 72, 381.4)`，
  脚到树干残桩距离 **3.2 格**，而拾取半径只有 **1.5 格**
  （`crates/mc-world/src/items.rs: PICKUP_RADIUS`，原版同量级接触拾取）。
  第一根树干碎后掉落物躺在 3 米外的树桩上够不着，看起来像“碎了但没掉”；
  走近砍第二根（或路过）才把东西捡进包，看起来像“第二次才掉”。
  两根树干各需一次 3 秒徒手动画（原版橡木 hardness 2.0 同步），“两次动画”本身正常。
- **复验方法**：贴着树干站（1 格内）空手砍一根，应一次动画、一碎就进包。
  若贴身仍复現“重播”，再把临时追踪加回来抓（见 HANDOFF §5.82 前身做法）。
- **2026-12-01 用户复报**：近/远均为两次。bot 仿真（`live_bot dig_hold`：
  放石头→START(600)→按住 3s→STOP(601)）两次 PASS：按住期仅 Ack 无
  BlockUpdate 回滚，STOP 一次落空。服务端单循环已证，追踪已删、干净服已重启。
  真机双播仍缺包证据：下次复现请给时间点+坐标（F3），我按该窗口捞服务端
  START/STOP 序列再定。
- **状态**：关闭（vanilla 一致行为）。拾取半径如需放宽到原版精确值，另起任务，
  当前 1.5 与原版（~1 格接触）同量级，不做。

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
