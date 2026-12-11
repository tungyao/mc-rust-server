//! tool_durability: P105 工具耐久 + 挖掘速度门槛的**纯逻辑**（无 socket / 无 ticker）。
//!
//! 真值来源：
//! - `damage` / `max_damage` 组件 id 与 codec 沿用 P100（`mc_protocol::packets`），
//!   本模块只经 `StackWithComponents` 读写这两个组件；
//! - 耐久上限取自 `mc_registry::item_max_damage`（编译期生成自
//!   `data/777/full/items.json` 的 `minecraft:max_damage`，26.3/777 客户端全量表），
//!   不是手写常量；栈自带 `max_damage` 组件时优先用它；
//! - 时长门槛的硬度取自 `mc_registry::block_hardness`（`full/blocks.json` 的
//!   `hardness`），工具速度系数 `TIER_SPEEDS` 是**项目常量**（非 vanilla 精确
//!   逐工具速度表，见报告偏差声明）。
//!
//! MVP 边界：每次成功挖掘固定扣 1 点；耐久耗尽即坏掉（调用方清空该槽，原版是
//! 消失 + 破损音效，本 MVP 不播音效）；只覆盖镐/铲/斧/锄/剪刀，剑/盔甲/其它
//! 物品仍按现行规则（徒手不扣耐久、不做速度门）。
//!
//! P113 unbreaking：栈带 `unbreaking` 组件时，消耗前先按
//! [`crate::enchanting::unbreaking_spares_damage`] 做确定性概率判定
//! （消耗概率 `1/(level+1)`）。生产路径（mc-network 同步层）必须调用
//! [`apply_consume_with_seed`] 并给逐次变化的种子（世界 seed ⊕ 连接 ⊕
//! 全局 tick ⊕ 已损耐久）；无种子旧入口 [`apply_consume`] 用栈内容派生
//! 种子（见该函数文档对同栈连省的说明）。被省时返回
//! [`DurabilityAction::Spared`]，栈不改、调用方不发同步（无变化可发）。

use crate::inventory_components::StackWithComponents;
use crate::tools::{
    ToolSpec, TIER_COPPER, TIER_DIAMOND, TIER_IRON, TIER_NETHERITE, TIER_STONE, TIER_WOOD,
};

macro_rules! dig_tool {
    ($name:literal, $tier:expr) => {
        ToolSpec {
            item_id: crate::registry_id(mc_registry::ITEMS, concat!("minecraft:", $name)) as i32,
            tier: $tier,
            name: $name,
        }
    };
}

/// 参与耐久/速度门的可挖掘工具（不含剑/盔甲；金色工具按 stone 档速度处理）。
pub const DIG_TOOLS: &[ToolSpec] = &[
    dig_tool!("wooden_pickaxe", TIER_WOOD),
    dig_tool!("wooden_shovel", TIER_WOOD),
    dig_tool!("wooden_axe", TIER_WOOD),
    dig_tool!("wooden_hoe", TIER_WOOD),
    dig_tool!("stone_pickaxe", TIER_STONE),
    dig_tool!("stone_shovel", TIER_STONE),
    dig_tool!("stone_axe", TIER_STONE),
    dig_tool!("stone_hoe", TIER_STONE),
    dig_tool!("copper_pickaxe", TIER_COPPER),
    dig_tool!("copper_shovel", TIER_COPPER),
    dig_tool!("copper_axe", TIER_COPPER),
    dig_tool!("copper_hoe", TIER_COPPER),
    dig_tool!("iron_pickaxe", TIER_IRON),
    dig_tool!("iron_shovel", TIER_IRON),
    dig_tool!("iron_axe", TIER_IRON),
    dig_tool!("iron_hoe", TIER_IRON),
    dig_tool!("diamond_pickaxe", TIER_DIAMOND),
    dig_tool!("diamond_shovel", TIER_DIAMOND),
    dig_tool!("diamond_axe", TIER_DIAMOND),
    dig_tool!("diamond_hoe", TIER_DIAMOND),
    dig_tool!("netherite_pickaxe", TIER_NETHERITE),
    dig_tool!("netherite_shovel", TIER_NETHERITE),
    dig_tool!("netherite_axe", TIER_NETHERITE),
    dig_tool!("netherite_hoe", TIER_NETHERITE),
    dig_tool!("golden_pickaxe", TIER_STONE),
    dig_tool!("golden_shovel", TIER_STONE),
    dig_tool!("golden_axe", TIER_STONE),
    dig_tool!("golden_hoe", TIER_STONE),
    dig_tool!("shears", TIER_IRON),
];

/// 手持物品 → 参与 P105 的工具档位；非挖掘工具（含空手）返回 `None`。
pub fn dig_tool(item_id: Option<i32>) -> Option<&'static ToolSpec> {
    DIG_TOOLS.iter().find(|t| Some(t.item_id) == item_id)
}

/// 工具类型的耐久上限（客户端全量表，非工具返回 `None`）。
pub fn tool_max_damage(item_id: i32) -> Option<i32> {
    mc_registry::item_max_damage(item_id as u32)
}

/// 该栈的有效上限：栈自带 `max_damage` 组件优先（P100 双源确认的 id 3/2），
/// 其次工具类型表；都不是可损耗物品则 `None`。
pub fn max_damage_for(stack: &StackWithComponents) -> Option<i32> {
    stack
        .max_damage()
        .filter(|v| *v > 0)
        .or_else(|| tool_max_damage(stack.item_id))
        .filter(|v| *v > 0)
}

/// 一次成功挖掘后的耐久动作（纯判定，不改栈）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DurabilityAction {
    /// 非可损耗工具：不扣、不发包（现行规则不变）。
    NoTool,
    /// 写回 damage = 该值（客户端耐久条可见）。
    Damage(i32),
    /// 耐久耗尽：调用方清空该槽（工具消失）。
    Broken,
    /// P113：unbreaking 判定省掉这一次（栈不改、调用方不发同步）。
    Spared,
}

/// 扣 1 点耐久的判定（带 unbreaking 种子）：先查栈上 unbreaking 等级，
/// 判定省掉则返回 [`DurabilityAction::Spared`]（哪怕只差 1 点到上限也不会
/// 因这一次坏掉）；否则 `used + 1 >= max` 即坏掉。使用值缺省为 0。
pub fn consume_with_seed(stack: &StackWithComponents, seed: i64) -> DurabilityAction {
    let Some(max) = max_damage_for(stack) else {
        return DurabilityAction::NoTool;
    };
    let lv = crate::enchanting::unbreaking_level(stack);
    if lv > 0 && crate::enchanting::unbreaking_spares_damage(lv, seed) {
        return DurabilityAction::Spared;
    }
    let used = stack.damage().unwrap_or(0).max(0);
    if used.saturating_add(1) >= max {
        DurabilityAction::Broken
    } else {
        DurabilityAction::Damage(used + 1)
    }
}

/// 旧无种子入口的派生种子：由 (物品, 已损耐久, 数量) 经 splitmix 混合派生。
/// 同栈同状态重复调用必得同判定（可能连省）——这是无 nonce 时的固有限制，
/// 生产路径请用 [`consume_with_seed`] 给逐次变化的种子。本入口仅为旧
/// 调用方/单测保留确定性；无 unbreaking 组件时与旧行为逐字节一致。
fn legacy_derived_seed(stack: &StackWithComponents) -> i64 {
    let used = stack.damage().unwrap_or(0).max(0) as i64;
    crate::drops::hash_pos(0x554e_4253, stack.item_id, used as i32, stack.count) as i64
}

/// 扣 1 点耐久的判定：使用值缺省为 0；`used + 1 >= max` 即坏掉。
/// 带 unbreaking 组件时用派生种子判定（见 [`legacy_derived_seed`]）。
pub fn consume(stack: &StackWithComponents) -> DurabilityAction {
    // 无 unbreaking 时判定与旧口径一致；派生种子只影响带该组件的栈。
    if crate::enchanting::unbreaking_level(stack) <= 0 {
        let Some(max) = max_damage_for(stack) else {
            return DurabilityAction::NoTool;
        };
        let used = stack.damage().unwrap_or(0).max(0);
        return if used.saturating_add(1) >= max {
            DurabilityAction::Broken
        } else {
            DurabilityAction::Damage(used + 1)
        };
    }
    consume_with_seed(stack, legacy_derived_seed(stack))
}

/// 权威扣 1（带种子版）：写回 damage 组件；`Broken` 时不改栈（调用方清槽）；
/// `Spared`/`NoTool` 不改栈。
pub fn apply_consume_with_seed(stack: &mut StackWithComponents, seed: i64) -> DurabilityAction {
    match consume_with_seed(stack, seed) {
        DurabilityAction::Damage(v) => {
            stack.set_damage(Some(v));
            DurabilityAction::Damage(v)
        }
        other => other,
    }
}

/// 权威扣 1：写回 damage 组件；`Broken` 时本函数不改栈，由调用方清槽。
/// 带 unbreaking 时用派生种子（局限见 [`consume`] 文档）；生产同步路径
/// 应改用 [`apply_consume_with_seed`]。
pub fn apply_consume(stack: &mut StackWithComponents) -> DurabilityAction {
    match consume(stack) {
        DurabilityAction::Damage(v) => {
            stack.set_damage(Some(v));
            DurabilityAction::Damage(v)
        }
        other => other,
    }
}

/// 后台修理：damage 写 0（满耐久），非可损耗物品返回 false。
pub fn repair(stack: &mut StackWithComponents) -> bool {
    if max_damage_for(stack).is_none() {
        return false;
    }
    stack.set_damage(Some(0));
    true
}

/// 项目常量：各档工具的简化挖掘速度系数（近似原版量级，**不是** vanilla 逐工具速度表）。
pub const TIER_SPEEDS: [f32; 7] = [1.0, 2.0, 4.0, 5.0, 6.0, 8.0, 9.0];
/// 最低门槛：防止 hardness=0 的方块被零延迟快速点击绕过。
pub const MIN_DIG_MS_FLOOR: u64 = 50;
/// 无硬度数据时的兜底硬度（阶段方块/新方块）。
pub const DEFAULT_HARDNESS: f32 = 0.5;

/// 挖该方块所需最短毫秒：`ceil(hardness * 1.5 * 1000 / tier_speed)`，
/// 下限 `MIN_DIG_MS_FLOOR`。硬度来自客户端全量表，速度来自上面的项目常量。
pub fn min_dig_ms(block_id: u16, tier: u8) -> u64 {
    let hardness = mc_registry::block_hardness(u32::from(block_id))
        .unwrap_or(DEFAULT_HARDNESS)
        .max(0.0);
    let speed = TIER_SPEEDS
        .get(usize::from(tier))
        .copied()
        .unwrap_or(1.0)
        .max(1.0);
    let ms = (hardness * 1.5 * 1000.0 / speed).ceil() as u64;
    ms.max(MIN_DIG_MS_FLOOR)
}

/// START→STOP 的最短时长判定；`elapsed_ms` 只能用收到包的时间戳之差计算。
pub fn speed_gate_pass(required_ms: u64, elapsed_ms: u64) -> bool {
    elapsed_ms >= required_ms
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_protocol::packets::{ComponentEntry, Slot};

    fn stack(item_id: i32, damage: Option<i32>, max: Option<i32>) -> StackWithComponents {
        let mut slot = Slot::empty();
        slot.item_id = item_id;
        slot.count = 1;
        slot.set_damage(damage);
        if let Some(m) = max {
            slot.set_component(ComponentEntry::max_damage(m));
        }
        StackWithComponents {
            item_id: slot.item_id,
            count: slot.count,
            potion: None,
            components: slot.components,
            removed: slot.removed,
        }
    }

    #[test]
    fn caps_come_from_client_data() {
        for (name, cap) in [
            ("wooden_pickaxe", 59),
            ("stone_pickaxe", 131),
            ("copper_pickaxe", 190),
            ("iron_pickaxe", 250),
            ("diamond_pickaxe", 1561),
            ("netherite_pickaxe", 2031),
        ] {
            let id = mc_registry::item_id(&format!("minecraft:{name}")).unwrap() as i32;
            assert_eq!(tool_max_damage(id), Some(cap), "wrong cap for {name}");
            let s = stack(id, None, None);
            assert_eq!(max_damage_for(&s), Some(cap));
            assert_eq!(consume(&s), DurabilityAction::Damage(1));
        }
        // 非工具保底：徒手/石块不扣耐久。
        assert!(dig_tool(None).is_none());
        assert!(dig_tool(Some(mc_registry::item_id("minecraft:dirt").unwrap() as i32)).is_none());
        assert_eq!(
            consume(&stack(mc_registry::item_id("minecraft:dirt").unwrap() as i32, None, None)),
            DurabilityAction::NoTool
        );
    }

    #[test]
    fn damage_decrements_and_exhaustion_breaks() {
        let id = mc_registry::item_id("minecraft:wooden_pickaxe").unwrap() as i32;
        let mut s = stack(id, Some(57), None);
        assert_eq!(apply_consume(&mut s), DurabilityAction::Damage(58));
        assert_eq!(s.damage(), Some(58), "damage component must be written back");
        assert_eq!(apply_consume(&mut s), DurabilityAction::Broken);
        assert_eq!(s.damage(), Some(58), "broken tool is cleared by caller, not mutated here");
        // damage 缺省按 0。
        let mut fresh = stack(id, None, None);
        assert_eq!(apply_consume(&mut fresh), DurabilityAction::Damage(1));
        assert_eq!(fresh.damage(), Some(1));
    }

    #[test]
    fn stack_max_damage_component_overrides_tool_table() {
        let id = mc_registry::item_id("minecraft:wooden_pickaxe").unwrap() as i32;
        let s = stack(id, Some(9), Some(10));
        assert_eq!(max_damage_for(&s), Some(10));
        assert_eq!(consume(&s), DurabilityAction::Broken, "custom short tool breaks at 9+1>=10");
        let mut s = stack(id, Some(7), Some(10));
        assert_eq!(apply_consume(&mut s), DurabilityAction::Damage(8));
        assert_eq!(s.max_damage(), Some(10), "max_damage component preserved");
        assert!(repair(&mut s));
        assert_eq!(s.damage(), Some(0));
        assert_eq!(s.max_damage(), Some(10));
    }

    #[test]
    fn speed_threshold_uses_hardness_and_tier_and_rejects_fast_clicks() {
        let stone = mc_registry::block_id("minecraft:stone").unwrap() as u16;
        let obsidian = mc_registry::block_id("minecraft:obsidian").unwrap() as u16;
        // stone hardness 1.5, wood speed 2 -> 1125ms；netherite speed 9 -> 250ms。
        assert_eq!(min_dig_ms(stone, TIER_WOOD), 1125);
        assert_eq!(min_dig_ms(stone, TIER_NETHERITE), 250);
        // 下限防零硬度绕过。
        assert!(min_dig_ms(u16::MAX, TIER_WOOD) >= MIN_DIG_MS_FLOOR);
        assert!(min_dig_ms(obsidian, TIER_NETHERITE) > min_dig_ms(stone, TIER_NETHERITE));
        let required = min_dig_ms(stone, TIER_WOOD);
        assert!(!speed_gate_pass(required, required - 1), "fast START/STOP must not break");
        assert!(speed_gate_pass(required, required));
        assert!(speed_gate_pass(required, required + 10_000));
    }

    /// P113：unbreaking 组件让消耗按固定种子概率省下（等级越高越省）。
    #[test]
    fn unbreaking_spares_durability_by_seeded_probability() {
        let id = mc_registry::item_id("minecraft:wooden_pickaxe").unwrap() as i32;
        fn with_unbreaking(id: i32, damage: i32, lv: i32) -> StackWithComponents {
            let mut s = stack(id, Some(damage), None);
            crate::enchanting::write_enchantment(
                &mut s,
                crate::enchanting::UNBREAKING_HOLDER,
                lv,
            );
            s
        }
        // 固定种子序列：分别找一个「省」与「耗」的种子（分布由 enchanting 单测 pin，
        // 这里只断言两类必存在且判定与纯函数一致）。
        let lv = 3;
        let spare_seed = (0..10_000i64)
            .find(|s| crate::enchanting::unbreaking_spares_damage(lv, *s))
            .expect("some seed must spare at lv3");
        let spend_seed = (0..10_000i64)
            .find(|s| !crate::enchanting::unbreaking_spares_damage(lv, *s))
            .expect("some seed must consume at lv3");
        let mut s = with_unbreaking(id, 10, lv);
        assert_eq!(apply_consume_with_seed(&mut s, spare_seed), DurabilityAction::Spared);
        assert_eq!(s.damage(), Some(10), "spared must not change damage");
        assert_eq!(
            crate::enchanting::unbreaking_level(&s),
            3,
            "enchantments preserved through durability path"
        );
        assert_eq!(apply_consume_with_seed(&mut s, spend_seed), DurabilityAction::Damage(11));
        assert_eq!(s.damage(), Some(11));
        // 临界坏掉前一击被省时不坏；该省掉。
        let mut crit = with_unbreaking(id, 58, lv);
        assert_eq!(apply_consume_with_seed(&mut crit, spare_seed), DurabilityAction::Spared);
        assert_eq!(apply_consume_with_seed(&mut crit, spend_seed), DurabilityAction::Broken);
        // 分布：lv3 在 1000 个固定种子下省的次数显著高于 lv1。
        let spared3 = (0..1000i64)
            .filter(|sd| consume_with_seed(&with_unbreaking(id, 0, 3), *sd) == DurabilityAction::Spared)
            .count();
        let spared1 = (0..1000i64)
            .filter(|sd| consume_with_seed(&with_unbreaking(id, 0, 1), *sd) == DurabilityAction::Spared)
            .count();
        assert!(spared3 > spared1 + 100, "lv3={spared3} must spare far more than lv1={spared1}");
        // 无组件的旧路径逐行为不变。
        let plain = stack(id, Some(10), None);
        assert_eq!(consume_with_seed(&plain, spare_seed), DurabilityAction::Damage(11));
        assert_eq!(consume(&plain), DurabilityAction::Damage(11));
    }
}
