//! place_recipe: P98 C2S `place_recipe`（0x27）服务端权威落格处理。
//!
//! 语义双源（Pumpkin `handle_place_recipe` 与 vanilla 26.3
//! `ServerGamePacketListenerImpl.handlePlaceRecipe` → `ServerPlaceRecipe`）：
//! 玩家在背包窗口 0（2×2）或工作台窗口 1（3×3 会话）点配方书条目时，服务端
//! 先尝试把配料**真实**填进合成格（材料池 = 玩家背包 9–45 + 当前合成格，
//! 与 vanilla `fillStackedContents` 同口径）；成功发容器同步、结果槽由既有
//! 服务端权威合成结算（窗口 0 走 `craft_result_protocol_slot`、窗口 1 走
//! `match_recipe_9`）。材料不足/版式放不下时清空合成格（格内物品退回背包，
//! 装不下才留在格内，永不丢物）并走幽灵路径——由调用方回 S2C
//! `place_ghost_recipe`（0x40，`PlaceGhostRecipe`）只显示半透明预览。
//! 填充量口径与 vanilla `calculateAmountToCraft` 一致：Shift（`use_max_items`）
//! 取最大可合成份数（封顶单栈 64）；重复点同一已摆好的配方逐次 +1 份；
//! 其余情形填 1 份。Pumpkin handler 的“先清空再按可得量填部分格”与 vanilla
//! “不足即整单幽灵”不同，本服按 vanilla 整单语义实现（部分填会破坏配方
//! 形状并让结果槽落空，属错误状态）。
//!
//! 开关：跟随配方书既有开关（`opts.recipe_book`，库默认关、生产开），
//! 本模块不新增开关；开关关时 Join 不发 Add、客户端也不会发出此包，
//! 服务端即便收到也由 `play_loop` 直接忽略（见 mod.rs 分发处）。
//! 不支持的范围（安全忽略）：未知 display id、窗口 0/1 之外容器
//! （炉子/切石机/锻造菜单无 Add 条目，客户端不会合法发出对应 id）、
//! 工作台窗口无会话。合成格不存药水组分（与 craft9 会话既有口径一致）；
//! 背包源栈被部分取用时余量保留其组分。

use crate::drop_state::DropState;
use mc_protocol::packets::PlaceRecipe;
use mc_world::crafting::{self, Recipe};
use mc_world::inventory::{PlayerInventory, MAIN_START};
use mc_world::items::MAX_STACK;

/// 一次 place_recipe 的裁决结果（调用方据此决定发什么包）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceRecipeOutcome {
    /// 忽略：未知 id/容器、无工作台会话、或“已摆好再 +1 份但料不足”
    /// （vanilla 此情形原地不动）。状态不变，调用方不发同步。
    Ignored,
    /// 已真填：合成格已按服务端权威合成规则落料，调用方发容器同步
    /// （结果槽随同步由既有匹配结算）。
    Filled,
    /// 幽灵：材料不足/版式放不下，合成格已清空（物品退回背包），
    /// 调用方先发 `place_ghost_recipe` 再发容器同步。
    Ghost,
}

/// 版式落位：返回 (格下标, need) 列表（行序），版式放不进网格返回 `None`。
/// shaped 按去边版式锚在网格左上（与 Pumpkin 的 pattern 行序映射一致；
/// 本服匹配允许平移/镜像，锚点只影响落位不影响结算）；
/// shapeless 按 `needs` 逐单位展开依次占格。
fn placement_slots(recipe: &Recipe, gw: usize, gh: usize) -> Option<Vec<(usize, i32)>> {
    if recipe.shaped && !recipe.cells.is_empty() {
        let mut slots: Vec<(usize, i32)> = recipe
            .cells
            .iter()
            .map(|(x, y, need)| {
                if (*x as usize) < gw && (*y as usize) < gh {
                    Some(((*y as usize) * gw + (*x as usize), *need))
                } else {
                    None
                }
            })
            .collect::<Option<Vec<_>>>()?;
        slots.sort_by_key(|(idx, _)| *idx);
        Some(slots)
    } else {
        let units: usize = recipe.needs.iter().map(|(_, n)| (*n).max(0) as usize).sum();
        if units == 0 || units > gw * gh {
            return None;
        }
        let mut slots = Vec::with_capacity(units);
        let mut idx = 0usize;
        for (need, count) in recipe.needs {
            for _ in 0..(*count).max(0) {
                slots.push((idx, *need));
                idx += 1;
            }
        }
        Some(slots)
    }
}

/// 背包源栈快照（槽 9–45 升序；与 craft9 补料同口径，不碰护甲/合成格）。
fn inv_stacks(inv: &PlayerInventory) -> Vec<(i32, i32)> {
    (MAIN_START..=45).filter_map(|s| inv.get(s)).filter(|(_, c)| *c > 0).collect()
}

/// 池内能被 `need` 接受且总量最大的物品（平局取先出现的栈；
/// vanilla 的分配同样是每配料槽选定一个具体物品，本模块照此）。
fn choose_best_id(pool: &[(i32, i32)], need: i32) -> Option<(i32, i32)> {
    let mut best: Option<(i32, i32)> = None;
    let mut seen: Vec<i32> = Vec::new();
    for (id, _) in pool {
        if !seen.contains(id) {
            seen.push(*id);
        }
    }
    for id in seen {
        if !crafting::need_accepts(need, id) {
            continue;
        }
        let total: i32 = pool.iter().filter(|(i, _)| *i == id).map(|(_, c)| *c).sum();
        if total <= 0 {
            continue;
        }
        if best.map_or(true, |(_, bt)| total > bt) {
            best = Some((id, total));
        }
    }
    best
}

/// 在池克隆上模拟“每格放 `amount` 件”，可行才返回 true（池被消耗）。
fn sim_try(slots: &[(usize, i32)], amount: i32, pool: &mut [(i32, i32)]) -> bool {
    for (_, need) in slots {
        let Some((chosen, total)) = choose_best_id(pool, *need) else {
            return false;
        };
        if total < amount {
            return false;
        }
        let mut left = amount;
        for (id, count) in pool.iter_mut() {
            if left <= 0 {
                break;
            }
            if *id == chosen && *count > 0 {
                let take = (*count).min(left);
                *count -= take;
                left -= take;
            }
        }
        if left > 0 {
            return false;
        }
    }
    true
}

/// 当前格是否恰是本配方的落位形态（版式格有可接受的料、其余格空）。
fn recipe_matches(slots: &[(usize, i32)], grid: &[Option<(i32, i32)>]) -> bool {
    let mut need_by_idx: Vec<Option<i32>> = vec![None; grid.len()];
    for (idx, need) in slots {
        need_by_idx[*idx] = Some(*need);
    }
    for (idx, stack) in grid.iter().enumerate() {
        match (need_by_idx[idx], stack) {
            (Some(need), Some((id, c))) => {
                if *c <= 0 || !crafting::need_accepts(need, *id) {
                    return false;
                }
            }
            (Some(_), None) => return false,
            (None, Some((_, c))) if *c > 0 => return false,
            _ => {}
        }
    }
    true
}

/// 清空格子：格内物品退回背包（装不下的剩余留在原格，绝不凭空丢弃）。
fn clear_grid(grid: &mut [Option<(i32, i32)>], inv: &mut PlayerInventory) {
    for slot in grid.iter_mut() {
        if let Some((id, c)) = *slot {
            if c <= 0 {
                *slot = None;
                continue;
            }
            let leftover = inv.add_item(id, c);
            *slot = if leftover > 0 { Some((id, leftover)) } else { None };
        }
    }
}

/// 从背包真取 `amount` 件指定物品（槽序升序；余量栈保留药水组分）。
/// 返回实际取到件数（调用方已预检，正常恒等于 amount）。
fn take_from_inv(inv: &mut PlayerInventory, chosen: i32, amount: i32) -> i32 {
    let mut left = amount;
    for s in MAIN_START..=45 {
        if left <= 0 {
            break;
        }
        if let Some((id, c, pot)) = inv.get_with_potion(s) {
            if id != chosen || c <= 0 {
                continue;
            }
            let take = c.min(left);
            if c > take {
                inv.set_slot_with_potion(s, Some((id, c - take, pot)));
            } else {
                inv.set_slot_with_potion(s, None);
            }
            left -= take;
        }
    }
    amount - left
}

/// 核心落格（纯状态机）：`grid` 为目标网格行序（2×2 的 4 格或 3×3 的 9 格），
/// `inv` 为玩家背包（源池 9–45；grid 由调用方从真实存储摘出再写回）。
fn execute_core(
    grid: &mut [Option<(i32, i32)>],
    inv: &mut PlayerInventory,
    recipe: &Recipe,
    use_max: bool,
    gw: usize,
) -> PlaceRecipeOutcome {
    let gh = if gw == 0 { 0 } else { grid.len() / gw };
    let Some(slots) = placement_slots(recipe, gw, gh) else {
        // 版式放不进这个网格：整单进幽灵路径（先清空，物品退包）。
        clear_grid(grid, inv);
        return PlaceRecipeOutcome::Ghost;
    };
    // 材料池 = 背包源栈 + 当前格内栈（vanilla fillStackedContents 口径）。
    let mut pool0 = inv_stacks(inv);
    pool0.extend(grid.iter().flatten().copied().filter(|(_, c)| *c > 0));
    // 填充份数（vanilla calculateAmountToCraft 三分支）：
    let amount: i32 = if use_max {
        match (1..=MAX_STACK).rev().find(|a| sim_try(&slots, *a, &mut pool0.clone())) {
            Some(a) => a,
            None => {
                clear_grid(grid, inv);
                return PlaceRecipeOutcome::Ghost;
            }
        }
    } else if recipe_matches(&slots, grid) {
        // 已摆好同一版式：逐份 +1；加不出一份则原地不动（vanilla 同口径）。
        let min_grid = slots
            .iter()
            .filter_map(|(idx, _)| grid[*idx].map(|(_, c)| c))
            .min()
            .unwrap_or(0);
        let want = min_grid + 1;
        if want > MAX_STACK || !sim_try(&slots, want, &mut pool0.clone()) {
            return PlaceRecipeOutcome::Ignored;
        }
        want
    } else if sim_try(&slots, 1, &mut pool0.clone()) {
        1
    } else {
        clear_grid(grid, inv);
        return PlaceRecipeOutcome::Ghost;
    };
    // 真填：先清格退包再逐格取料；取料意外失败则整单回滚再走幽灵清格，
    // 保证料不丢、不半填（模拟与真填的选料口径一致，正常不会走到回滚）。
    let inv_snap = inv.clone();
    let grid_snap: Vec<Option<(i32, i32)>> = grid.to_vec();
    clear_grid(grid, inv);
    for (idx, need) in &slots {
        let pool = inv_stacks(inv);
        let chosen = choose_best_id(&pool, *need).map(|(id, _)| id);
        let taken = chosen.map(|id| take_from_inv(inv, id, amount));
        match (chosen, taken) {
            (Some(id), Some(n)) if n >= amount => {
                grid[*idx] = Some((id, amount));
            }
            _ => {
                *inv = inv_snap;
                grid.copy_from_slice(&grid_snap);
                clear_grid(grid, inv);
                return PlaceRecipeOutcome::Ghost;
            }
        }
    }
    PlaceRecipeOutcome::Filled
}

/// 应用一次 C2S PlaceRecipe；返回裁决（状态已在 `ds` 内落定，调用方仅需发同步）。
/// 容器 0 = 玩家背包 2×2（格在背包槽 1–4）；容器 1 = 工作台会话 3×3
/// （无会话时忽略）；其它容器一律忽略。
pub fn apply_place_recipe(
    ds: &DropState,
    conn: u64,
    packet: &PlaceRecipe,
) -> PlaceRecipeOutcome {
    if packet.recipe_display_id < 0 {
        return PlaceRecipeOutcome::Ignored;
    }
    let Some(recipe) = crafting::RECIPES.get(packet.recipe_display_id as usize) else {
        return PlaceRecipeOutcome::Ignored;
    };
    match packet.container_id {
        0 => {
            // 背包克隆上演算（组分/状态不半途写回），Ignored 时整单丢弃克隆。
            let Some(mut inv) = ds.with_inventory(conn, |inv| inv.clone()) else {
                return PlaceRecipeOutcome::Ignored;
            };
            let mut grid = [None; crafting::GRID_SIZE];
            for (i, slot) in grid.iter_mut().enumerate() {
                *slot = inv.get(1 + i);
            }
            let orig_grid = grid;
            let outcome = execute_core(&mut grid, &mut inv, recipe, packet.use_max_items, 2);
            if outcome == PlaceRecipeOutcome::Ignored {
                return outcome;
            }
            // 只写回变化的格（未变化格不动，保留其药水组分旁路）。
            for (i, slot) in grid.iter().enumerate() {
                if *slot != orig_grid[i] {
                    inv.set_slot(1 + i, *slot);
                }
            }
            ds.with_inventory(conn, |real| *real = inv);
            outcome
        }
        1 => {
            let Some(session) = ds.craft9_session(conn) else {
                return PlaceRecipeOutcome::Ignored;
            };
            let Some(mut inv) = ds.with_inventory(conn, |inv| inv.clone()) else {
                return PlaceRecipeOutcome::Ignored;
            };
            let mut grid = session.grid;
            let outcome =
                execute_core(&mut grid, &mut inv, recipe, packet.use_max_items, 3);
            if outcome == PlaceRecipeOutcome::Ignored {
                return outcome;
            }
            ds.with_inventory(conn, |real| *real = inv);
            ds.with_craft9(conn, |s| s.grid = grid);
            outcome
        }
        _ => PlaceRecipeOutcome::Ignored,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static SEQ: AtomicUsize = AtomicUsize::new(0);

    fn state() -> DropState {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        DropState::new(
            PathBuf::from(std::env::temp_dir().join(format!("mc-place-recipe-ut-{}-{n}", std::process::id()))),
            777,
        )
    }

    fn recipe_id(name: &str) -> i32 {
        crafting::RECIPES.iter().position(|r| r.name == name).unwrap() as i32
    }

    fn pkt(container: i32, name: &str, use_max: bool) -> PlaceRecipe {
        PlaceRecipe {
            container_id: container,
            recipe_display_id: recipe_id(name),
            use_max_items: use_max,
        }
    }

    fn cleanup(ds: &DropState) {
        let _ = std::fs::remove_dir_all(ds.save_dir());
    }

    #[test]
    fn workbench_fill_places_real_items_and_result_slot_settles() {
        // crafting_table（2×2 planks 标签）：背包 4 木板 → 真填 4 格，结果槽出工作台。
        let ds = state();
        let planks = mc_world::drops::ITEM_OAK_PLANKS;
        ds.load_inventory(7, "PlaceW1");
        ds.with_inventory(7, |inv| {
            inv.set_slot(9, Some((planks, 4)));
        });
        ds.open_craft9(7, 0, 64, 0);
        assert_eq!(
            apply_place_recipe(&ds, 7, &pkt(1, "crafting_table", false)),
            PlaceRecipeOutcome::Filled
        );
        let grid = ds.craft9_session(7).unwrap().grid;
        assert_eq!(grid[0], Some((planks, 1)));
        assert_eq!(grid[1], Some((planks, 1)));
        assert_eq!(grid[3], Some((planks, 1)));
        assert_eq!(grid[4], Some((planks, 1)));
        assert!(grid.iter().enumerate().all(|(i, s)| (i == 0 || i == 1 || i == 3 || i == 4) || s.is_none()));
        assert_eq!(ds.with_inventory(7, |inv| inv.get(9)), Some(None), "ingredients consumed from backpack");
        // 结果槽由既有工作台同步结算：crafting_table x1。
        let body = crate::login_route::craft9::build_craft9_content_body(&ds, 7).expect("content");
        let (c, _) = mc_protocol::packets::SetContainerContent::decode_body(&body).unwrap();
        let table = crafting::RECIPES.iter().find(|r| r.name == "crafting_table").unwrap().result;
        assert_eq!(
            c.slots[mc_world::crafting::CRAFT9_RESULT_SLOT as usize],
            mc_protocol::packets::Slot { item_id: table.0, count: table.1, potion: None, components: Vec::new(), removed: Vec::new() }
        );
        cleanup(&ds);
    }

    #[test]
    fn workbench_repeat_click_increments_then_stops_without_change() {
        // 已摆好再点（非 Shift）：逐份 +1；料尽时原地不动（Ignored，格不变）。
        let ds = state();
        let planks = mc_world::drops::ITEM_OAK_PLANKS;
        ds.load_inventory(7, "PlaceW1Inc");
        ds.with_inventory(7, |inv| inv.set_slot(9, Some((planks, 8))));
        ds.open_craft9(7, 0, 64, 0);
        // 不放任何预置格：首次填 1 份（每格 1）。
        assert_eq!(apply_place_recipe(&ds, 7, &pkt(1, "crafting_table", false)), PlaceRecipeOutcome::Filled);
        assert_eq!(ds.craft9_session(7).unwrap().grid[0], Some((planks, 1)));
        // 再点：版式已匹配 → 每格变 2（池中背包剩 4 + 格内 4 = 8，够一份加量）。
        assert_eq!(apply_place_recipe(&ds, 7, &pkt(1, "crafting_table", false)), PlaceRecipeOutcome::Filled);
        assert_eq!(ds.craft9_session(7).unwrap().grid[0], Some((planks, 2)));
        // 再点：需每格 3（pool 只剩 4 在背包 + 8 在格 = 12 < 16）→ Ignored 且格不变。
        let before = ds.craft9_session(7).unwrap().grid;
        assert_eq!(apply_place_recipe(&ds, 7, &pkt(1, "crafting_table", false)), PlaceRecipeOutcome::Ignored);
        assert_eq!(ds.craft9_session(7).unwrap().grid, before);
        cleanup(&ds);
    }

    #[test]
    fn workbench_use_max_fills_biggest_craftable() {
        // Shift 点按：9 木板 → 每格 2（最大整份数），背包剩 1。
        let ds = state();
        let planks = mc_world::drops::ITEM_OAK_PLANKS;
        ds.load_inventory(7, "PlaceW1Max");
        ds.with_inventory(7, |inv| inv.set_slot(9, Some((planks, 9))));
        ds.open_craft9(7, 0, 64, 0);
        assert_eq!(apply_place_recipe(&ds, 7, &pkt(1, "crafting_table", true)), PlaceRecipeOutcome::Filled);
        let grid = ds.craft9_session(7).unwrap().grid;
        assert_eq!(grid[0], Some((planks, 2)));
        assert_eq!(ds.with_inventory(7, |inv| inv.get(9)), Some(Some((planks, 1))));
        cleanup(&ds);
    }

    #[test]
    fn missing_materials_go_ghost_and_clear_grid_back_to_inventory() {
        // 无木板点 crafting_table：幽灵裁决，预置在格里的石头退回背包、格清空。
        let ds = state();
        let stone = mc_world::drops::ITEM_STONE;
        ds.load_inventory(7, "PlaceGhost");
        // 去掉开局 starter 石头（hotbar 64），让退回计数可精确断言。
        ds.with_inventory(7, |inv| {
            inv.set_slot(36, None);
        });
        ds.open_craft9(7, 0, 64, 0);
        ds.with_craft9(7, |s| s.grid[8] = Some((stone, 1)));
        assert_eq!(
            apply_place_recipe(&ds, 7, &pkt(1, "crafting_table", false)),
            PlaceRecipeOutcome::Ghost
        );
        assert!(ds.craft9_session(7).unwrap().grid.iter().all(|s| s.is_none()));
        let total_stone = ds
            .with_inventory(7, |inv| {
                (9..=45).filter_map(|i| inv.get(i)).filter(|(id, _)| *id == stone).map(|(_, c)| c).sum::<i32>()
            })
            .unwrap();
        assert_eq!(total_stone, 1, "grid stone must be returned, never lost");
        cleanup(&ds);
    }

    #[test]
    fn player_inventory_2x2_fill_and_result() {
        // 窗口 0：stick（竖两格 planks）真填到背包合成格 1/3，结果槽出 4 木棍。
        let ds = state();
        let planks = mc_world::drops::ITEM_OAK_PLANKS;
        ds.load_inventory(7, "PlaceW0");
        ds.with_inventory(7, |inv| inv.set_slot(9, Some((planks, 2))));
        assert_eq!(apply_place_recipe(&ds, 7, &pkt(0, "stick", false)), PlaceRecipeOutcome::Filled);
        let inv = ds.with_inventory(7, |inv| inv.clone()).unwrap();
        assert_eq!(inv.get(1), Some((planks, 1)));
        assert_eq!(inv.get(2), None);
        assert_eq!(inv.get(3), Some((planks, 1)));
        assert_eq!(inv.get(4), None);
        assert_eq!(inv.get(9), None, "both planks consumed");
        let stick = crafting::RECIPES.iter().find(|r| r.name == "stick").unwrap().result;
        assert_eq!(
            inv.craft_result_protocol_slot(),
            mc_protocol::packets::Slot { item_id: stick.0, count: stick.1, potion: None, components: Vec::new(), removed: Vec::new() }
        );
        cleanup(&ds);
    }

    #[test]
    fn oversized_for_2x2_and_unknowns_are_safe() {
        let ds = state();
        let wheat = mc_world::drops::ITEM_WHEAT;
        ds.load_inventory(7, "PlaceSafe");
        ds.with_inventory(7, |inv| {
            inv.set_slot(9, Some((wheat, 9)));
            inv.set_slot(1, Some((mc_world::drops::ITEM_STONE, 1)));
        });
        // hay_block 是 3×3 的 9 格无序料，2×2 放不下 → 幽灵并退格。
        assert_eq!(apply_place_recipe(&ds, 7, &pkt(0, "hay_block", false)), PlaceRecipeOutcome::Ghost);
        let inv = ds.with_inventory(7, |inv| inv.clone()).unwrap();
        assert_eq!(inv.get(1), None, "grid cleared on ghost");
        assert_eq!(inv.get(9), Some((wheat, 9)), "backpack untouched by ghost (no fill attempted)");
        // 未知 id / 未知容器 / 工作台无会话：一律 Ignored 且状态不变。
        ds.open_craft9(7, 0, 64, 0);
        let before = ds.craft9_session(7).unwrap().grid;
        assert_eq!(
            apply_place_recipe(&ds, 7, &PlaceRecipe { container_id: 1, recipe_display_id: 1185, use_max_items: false }),
            PlaceRecipeOutcome::Ignored
        );
        assert_eq!(
            apply_place_recipe(&ds, 7, &PlaceRecipe { container_id: 2, recipe_display_id: 0, use_max_items: false }),
            PlaceRecipeOutcome::Ignored
        );
        assert_eq!(ds.craft9_session(7).unwrap().grid, before);
        // 新连接无工作台会话：窗口 1 忽略。
        ds.load_inventory(8, "PlaceNoSession");
        assert_eq!(apply_place_recipe(&ds, 8, &pkt(1, "stick", false)), PlaceRecipeOutcome::Ignored);
        cleanup(&ds);
    }

    #[test]
    fn shaped_nonplacement_grid_item_is_returned_on_fill() {
        // 工作台 stick（3×3 左锚）版式外格有石头：真填时退回背包并清空版式外格。
        let ds = state();
        let planks = mc_world::drops::ITEM_OAK_PLANKS;
        let stone = mc_world::drops::ITEM_STONE;
        ds.load_inventory(7, "PlaceRet");
        ds.with_inventory(7, |inv| {
            inv.set_slot(36, None); // 去掉 starter 石头 64，计数精确。
            inv.set_slot(9, Some((planks, 2)));
        });
        ds.open_craft9(7, 0, 64, 0);
        ds.with_craft9(7, |s| s.grid[8] = Some((stone, 1)));
        assert_eq!(apply_place_recipe(&ds, 7, &pkt(1, "stick", false)), PlaceRecipeOutcome::Filled);
        let grid = ds.craft9_session(7).unwrap().grid;
        assert_eq!(grid[0], Some((planks, 1)));
        assert_eq!(grid[3], Some((planks, 1)));
        assert_eq!(grid[8], None, "non-placement slot cleared");
        let total_stone = ds
            .with_inventory(7, |inv| {
                (9..=45).filter_map(|i| inv.get(i)).filter(|(id, _)| *id == stone).map(|(_, c)| c).sum::<i32>()
            })
            .unwrap();
        assert_eq!(total_stone, 1);
        cleanup(&ds);
    }
}
