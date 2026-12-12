//! vehicle: P131 船浮力纯逻辑（服务端权威，无 IO，只兼容 26.3/777）。
//!
//! 口径（简化理想化，非 vanilla 精确浮力，逐条写明依据等级）：
//! - 水面高度：采样列内最高水格按 `level` 折算——满格 `level=0` 时水面 = 格顶
//!   （`y+1`），`level=1..=7` 的流水面按 `(8-level)/8` 格高递减，`level>=8`
//!   （falling 态）钳到最小 1/8 格高。`level` 经 [`crate::fluid::water_level`]
//!   从 `data/777/full/blocks.json` 的水 state 序（89..104）解码，本模块不写死
//!   数字。1/8 台阶是 vanilla 流体高度的通用量级，但本仓生成表未逐 state 给出
//!   渲染高度，本折算记为【自定简化】，待真机/双源校准。
//! - 吃水偏移 [`BOAT_DRAFT_OFFSET`] = 0.35 格（船底沉在水面下 0.35）。依据等级：
//!   任务示例值（「表面−0.35 格一类」）的自定简化值；量级与生成表互证——
//!   `data/777/full/entities.json::oak_boat` 的 `dimension=[1.375, 0.5625]`
//!   （船体高 0.5625，吃水 0.35 后船顶面高出水面 0.2125，接近其
//!   `boat.ride_height=0.1875` 的乘客座高量级），但**不是** vanilla 浮力双源
//!   校准值，真机手感差异列残留。
//! - 趋近方式：位置 Y 向目标平滑趋近，每 tick 最大步长
//!   [`BOAT_MAX_STEP_PER_TICK`]（防瞬跳抽搐）；不做速度积分/波浪/倾斜。
//! - 采样范围有界：脚下中心列 + 四角列（偏移 [`BOAT_SAMPLE_HALF_EXTENT`]，
//!   取船宽 1.375 的一半，来源同上 `dimension[0]/2`），每列只在脚格 ±
//!   [`BOAT_SAMPLE_HALF_WINDOW`] 的竖直窗口内找水；固体支撑只在中心列向下
//!   有界扫描 [`BOAT_SUPPORT_SCAN_DEPTH`] 格（跳过空气/水）。不做全图/整列
//!   扫描，成本见模块尾注。
//! - 矿车不在本模块：`shape` 状态序无既有已验解码、且缺速度/轨网连通/
//!   动力轨建模，按 P131 门禁 defer（见 `mob.rs` 载具分支注释）。
//!
//! 调用方只在全服唯一 ticker（`DropState::physics_tick`）的载具 tick 里调用，
//! 连接侧绝不采样推进。`block_at` 生产为 `MutableWorld::get`，既有接口零新增。
//!
//! 成本估算：每船每 tick 最多 5 列 × 5 格（水面）+ 48 格（中心列支撑，命中
//! 固体即停，浅水通常 1~2 格）≈ ≤73 次 `block_at` 查询；`MutableWorld::get`
//! 是 override 哈希查 + 基底 chunk 缓存数组读。按 100 艘船、20 tick/s 估算
//! ≈ 14.6 万次查询/秒，远小于每 tick 已有的整列 `drop_rest_y` 生成扫描。

use crate::fluid::{is_water, water_level};
use crate::{AIR_BLOCK_ID, MIN_Y};

/// 船体吃水偏移（格）：目标船底 Y = 水面 − 本值。简化自定值，见模块头依据等级。
pub const BOAT_DRAFT_OFFSET: f64 = 0.35;
/// 浮力趋近每 tick 最大步长（格/tick）：50ms 一拍 ⇒ ≈1.0 格/秒，防跳变。
pub const BOAT_MAX_STEP_PER_TICK: f64 = 0.05;
/// 四角采样偏移（格）：船宽生成表真值 1.375（`oak_boat.dimension[0]`）的一半。
pub const BOAT_SAMPLE_HALF_EXTENT: f64 = 0.6875;
/// 每列竖直采样半窗（格）：脚格 ±2 共 5 格。窗口随船移动，沉底的船每 tick
/// 仍能看到上方两格内的水面候选并持续上浮，无需整列扫描。
pub const BOAT_SAMPLE_HALF_WINDOW: i32 = 2;
/// 中心列固体支撑向下扫描深度（格）：与生产 `rest_y_for` 的 48 格近距口径同量级；
/// 超过此深仍无固体（深水）时支撑记为 [`MIN_Y`]，吃水目标自然占优。
pub const BOAT_SUPPORT_SCAN_DEPTH: i32 = 48;

/// 单个水格的水面高度（格，世界 Y）：`level=0` 满格 ⇒ `y+1`；
/// `level=1..=7` 按 `(8-level)/8` 格高；`level>=8` 钳到 1/8 格高（见模块头）。
pub fn water_cell_surface_y(block_y: i32, level: u8) -> f64 {
    let eff = level.min(7);
    block_y as f64 + (8 - eff) as f64 / 8.0
}

/// 船采样到的最高水面（格，世界 Y），无水返回 `None`。
///
/// 采样点：中心 `(x, z)` 与四角 `(x±0.6875, z±0.6875)`，每点取其列、脚格
/// ±[`BOAT_SAMPLE_HALF_WINDOW`] 窗口内的全部水格，逐格折算后取最大值。
/// 纯函数（`block_at` 注入），同输入必得同输出，单测金例 pin。
pub fn boat_water_surface_y<F: Fn(i32, i32, i32) -> u16>(
    block_at: &F,
    pos: (f64, f64, f64),
) -> Option<f64> {
    if !pos.0.is_finite() || !pos.1.is_finite() || !pos.2.is_finite() {
        return None;
    }
    let feet_y = pos.1.floor() as i32;
    let h = BOAT_SAMPLE_HALF_EXTENT;
    let mut best: Option<f64> = None;
    for (dx, dz) in [(0.0, 0.0), (h, h), (h, -h), (-h, h), (-h, -h)] {
        let bx = (pos.0 + dx).floor() as i32;
        let bz = (pos.2 + dz).floor() as i32;
        for y in (feet_y - BOAT_SAMPLE_HALF_WINDOW)..=(feet_y + BOAT_SAMPLE_HALF_WINDOW) {
            let id = block_at(bx, y, bz);
            if let Some(level) = water_level(id) {
                let s = water_cell_surface_y(y, level);
                best = Some(best.map_or(s, |b: f64| b.max(s)));
            }
        }
    }
    best
}

/// 中心列固体支撑顶（格，世界 Y）：从脚格向下有界扫描，第一非空气非水格的
/// 顶部；48 格内无固体（深水/虚空列）回落 [`MIN_Y`]。
/// 与 [`crate::fluid::swim_state`] 跳过水找支撑同口径、但深度有界。
pub fn boat_solid_support_y<F: Fn(i32, i32, i32) -> u16>(
    block_at: &F,
    pos: (f64, f64, f64),
) -> f64 {
    if !pos.0.is_finite() || !pos.1.is_finite() || !pos.2.is_finite() {
        return MIN_Y as f64;
    }
    let bx = pos.0.floor() as i32;
    let bz = pos.2.floor() as i32;
    let feet_y = pos.1.floor() as i32;
    for y in (feet_y - BOAT_SUPPORT_SCAN_DEPTH..=feet_y).rev() {
        let id = block_at(bx, y, bz);
        if id != AIR_BLOCK_ID && !is_water(id) {
            return (y + 1) as f64;
        }
    }
    MIN_Y as f64
}

/// 向目标 Y 平滑趋近（纯函数）：差值钳到 ±[`BOAT_MAX_STEP_PER_TICK`]；
/// 非有限输入原样返回 `current_y`（不把船写到 NaN）。
pub fn boat_step_toward(current_y: f64, target_y: f64) -> f64 {
    if !current_y.is_finite() || !target_y.is_finite() {
        return current_y;
    }
    let d = target_y - current_y;
    if d > BOAT_MAX_STEP_PER_TICK {
        current_y + BOAT_MAX_STEP_PER_TICK
    } else if d < -BOAT_MAX_STEP_PER_TICK {
        current_y - BOAT_MAX_STEP_PER_TICK
    } else {
        target_y
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fluid::water_state_id;
    use std::collections::HashMap;

    fn world_with(blocks: &[(i32, i32, i32, u16)]) -> impl Fn(i32, i32, i32) -> u16 {
        let m: HashMap<(i32, i32, i32), u16> = blocks
            .iter()
            .map(|&(x, y, z, id)| ((x, y, z), id))
            .collect();
        move |x, y, z| m.get(&(x, y, z)).copied().unwrap_or(AIR_BLOCK_ID)
    }

    /// 金例：level 折算（满格=格顶；1/3/7 台阶；8+ falling 钳 1/8）。
    #[test]
    fn water_cell_surface_level_gold_examples() {
        assert_eq!(
            water_cell_surface_y(63, 0),
            64.0,
            "level=0 source: surface = cell top"
        );
        assert_eq!(water_cell_surface_y(63, 1), 63.875);
        assert_eq!(water_cell_surface_y(63, 3), 63.625);
        assert_eq!(water_cell_surface_y(63, 7), 63.125);
        assert_eq!(
            water_cell_surface_y(63, 8),
            63.125,
            "falling levels clamp to 1/8 height"
        );
        assert_eq!(water_cell_surface_y(63, 15), 63.125);
        // 经真实 state 序解码的水格与金例一致（89=level0 的生成表锚点）。
        let get = world_with(&[(0, 63, 0, water_state_id(3))]);
        assert_eq!(boat_water_surface_y(&get, (0.5, 63.0, 0.5)), Some(63.625));
    }

    /// 最高水面取跨列最大值；窗口外（±2 之外）的水不计；无水为 None。
    #[test]
    fn boat_surface_is_highest_sampled_and_window_bounded() {
        let stone = crate::STONE_BLOCK_ID;
        let get = world_with(&[
            // 中心列：石 62、水 63(level0) ⇒ 64.0
            (0, 62, 0, stone),
            (0, 63, 0, water_state_id(0)),
            // 四角列之一：水 63(level3) ⇒ 63.625（低于中心，不该赢）
            (1, 63, 1, water_state_id(3)),
            // 窗口外上方：水 70 不计（脚格 63 的窗口只到 65）
            (0, 70, 0, water_state_id(0)),
        ]);
        assert_eq!(boat_water_surface_y(&get, (0.5, 63.0, 0.5)), Some(64.0));
        // 中心列无水、仅四角列有水（level7@63）：角采样生效 ⇒ 63.125。
        let corner_only = world_with(&[(0, 62, 0, stone), (1, 63, -1, water_state_id(7))]);
        assert_eq!(
            boat_water_surface_y(&corner_only, (0.5, 63.0, 0.5)),
            Some(63.125),
            "corner column water must count"
        );
        // 三格以下的深水超出窗口：不计。
        let deep_only = world_with(&[(0, 59, 0, water_state_id(0))]);
        assert_eq!(boat_water_surface_y(&deep_only, (0.5, 63.0, 0.5)), None);
        let dry = world_with(&[(0, 62, 0, stone)]);
        assert_eq!(boat_water_surface_y(&dry, (0.5, 63.0, 0.5)), None);
    }

    /// 固体支撑跳过水/空气；无固体回落 MIN_Y；步长钳制纯函数金例。
    #[test]
    fn solid_support_skips_water_and_step_clamps() {
        let stone = crate::STONE_BLOCK_ID;
        let get = world_with(&[
            (0, 60, 0, stone),
            (0, 61, 0, water_state_id(0)),
            (0, 62, 0, water_state_id(1)),
        ]);
        assert_eq!(boat_solid_support_y(&get, (0.5, 63.0, 0.5)), 61.0);
        let empty = world_with(&[]);
        assert_eq!(boat_solid_support_y(&empty, (0.5, 63.0, 0.5)), MIN_Y as f64);
        assert_eq!(boat_step_toward(63.0, 63.65), 63.0 + BOAT_MAX_STEP_PER_TICK);
        assert_eq!(boat_step_toward(66.0, 62.0), 66.0 - BOAT_MAX_STEP_PER_TICK);
        assert_eq!(boat_step_toward(63.63, 63.65), 63.65);
        assert_eq!(boat_step_toward(f64::NAN, 63.0).is_nan(), true);
        assert_eq!(boat_step_toward(63.0, f64::INFINITY), 63.0);
    }
}
