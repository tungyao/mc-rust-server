# 未解决问题（真机反馈，2026-11-30 夜，用户原版 26.3 实测）

> 本文件记录已定位但未动手（或判定为非 bug）的真机问题。修完一项即删一节，
> 对应任务见 `tasks/`（`python scripts/task.py list --status todo`）。

> 2026-12-04：Issue 2（配方书空书）已由 P93 关闭——Join 下发真格式 Add 全量 1185
> （id 按表序 / Tag 配料 / 工作台站 / group+requirements 真值），空 Add 保底逻辑已删除。
> 剩余真机目视回归（四页非空 + 绿书默认展开 + 进服不断线）见 `docs/real-machine-checklist.md`，
> 通过后即算关闭；`UpdateRecipes` 真内容（itemSets/stonecutter）与 `place_ghost_recipe`
> 0x40 仍是后续项，不阻塞本书。
