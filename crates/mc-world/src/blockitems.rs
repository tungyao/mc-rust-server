//! blockitems: P64 通用方块物品口径（同名即方块物品），只兼容 26.3/777。
//!
//! 背景：`block_for_item` 手写 match 每加一种方块就漏一种（P28 圆石、P63 木板都是
//! “右键只 ack → 客户端幽灵块连扣 → 下次同步又恢复”）。26.3 注册表里同名
//! 物品↔方块共 1129 对，全部可统一驱动：物品 `minecraft:X` 当且仅当存在同名
//! 方块 `minecraft:X` 时可放置（放出该方块的 default_state），挖掉默认掉回同名物品。
//!
//! 拒绝表（功能冲突，原版右键无事发生）：`air`（空槽标记，id 0）、`wheat`
//!（作物方块同名但小麦物品不可手放、也不是食物；吃/种路径不受影响）。
//! 其余同名对（含支撑物如火把/梯子、双格门/床、蛋糕）按简化口径直接放置
//! default_state，不做支撑/多格校验——挖掉同名返还，不断链，不凭空销毁。
//! 例外（P101）：红石粉 `minecraft:redstone` 无同名方块，但原版放出红石线，
//! 特配此一对（见下两函数显式臂）。其余名字对不上的（绊线钩等）保持旧行为只 ack。
//!
//! 性能：`ITEMS`（1658）× `block_id` 线性查表只在首次使用时建一次（OnceLock）。

use std::collections::HashMap;
use std::sync::OnceLock;

/// 同名也不映射的物品（见模块文档）。
const DENY_ITEMS: &[&str] = &["minecraft:air", "minecraft:wheat"];

fn table() -> &'static HashMap<i32, u16> {
    static MAP: OnceLock<HashMap<i32, u16>> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut m = HashMap::new();
        for (id, name) in mc_registry::ITEMS.iter() {
            if DENY_ITEMS.contains(name) {
                continue;
            }
            if let Some(bid) = mc_registry::block_id(name) {
                m.insert(*id as i32, bid as u16);
            }
        }
        m
    })
}

/// P101：红石粉物品（编译期查生成表）。
const ITEM_REDSTONE_DUST: i32 = crate::registry_id(mc_registry::ITEMS, "minecraft:redstone") as i32;

/// 手持物品 → 可放置方块 default_state（同名口径；`drops::block_for_item` 的
/// 手写特例优先命中，本函数只接未知物品）。P101 例外：红石粉 → 红石线默认态。
pub(crate) fn block_state_for_item(item_id: i32) -> Option<u16> {
    if item_id == ITEM_REDSTONE_DUST {
        return Some(crate::redstone::REDSTONE_WIRE_DEFAULT_ID);
    }
    table().get(&item_id).copied()
}

/// 方块 → 同名掉落物品（`drops_for_block` 默认臂；crops/特殊臂优先命中）。
/// 非默认态查不到名时返回 None（行为与旧默认臂一致：不掉）。
pub(crate) fn item_for_block_state(block_id: u16) -> Option<i32> {
    // P101：红石线任意状态挖掉返还红石粉（无同名物品，不能走通用反查）。
    if crate::redstone::is_redstone_wire(block_id) {
        return Some(ITEM_REDSTONE_DUST);
    }
    let name = mc_registry::block_name(block_id as u32)?;
    if DENY_ITEMS.contains(&name) {
        return None;
    }
    // 反查一致：该物品确实映射回一个方块（防短名歧义）。
    let iid = mc_registry::item_id(name)? as i32;
    if block_state_for_item(iid).is_none() {
        return None;
    }
    Some(iid)
}

/// 该方块是否有同名物品（即可放置判定口径，见 `mutable::is_placeable`）。
pub(crate) fn is_block_item(block_id: u16) -> bool {
    item_for_block_state(block_id).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_name_table_covers_hundreds_and_denies_air_wheat() {
        let n = table().len();
        assert!(n >= 1100, "want 1100+ same-name pairs, got {n}");
        // P63 木板：通用口径直接覆盖，不再依赖手写 arm。
        assert_eq!(
            block_state_for_item(crate::drops::ITEM_OAK_PLANKS),
            Some(crate::OAK_PLANKS_BLOCK_ID)
        );
        assert_eq!(block_state_for_item(crate::drops::ITEM_STONE), Some(crate::STONE_BLOCK_ID));
        // 拒绝表：空气（空槽标记）与小麦（作物）不可手放。
        assert_eq!(block_state_for_item(0), None);
        assert_eq!(block_state_for_item(crate::drops::ITEM_WHEAT), None);
        // 名字对不上的保持 None（旧行为：只 ack）。
        // P101 例外：红石粉 → 红石线默认态（唯一特配）。
        assert_eq!(block_state_for_item(crate::drops::ITEM_STICK), None);
        assert_eq!(block_state_for_item(crate::drops::ITEM_COAL), None);
        assert_eq!(
            block_state_for_item(crate::registry_id(mc_registry::ITEMS, "minecraft:redstone") as i32),
            Some(crate::redstone::REDSTONE_WIRE_DEFAULT_ID)
        );
    }

    #[test]
    fn reverse_lookup_round_trips_and_rejects_non_default() {
        assert_eq!(
            item_for_block_state(crate::OAK_PLANKS_BLOCK_ID),
            Some(crate::drops::ITEM_OAK_PLANKS)
        );
        // 空气/水没有同名物品（空气还被拒绝表挡掉）。
        assert_eq!(item_for_block_state(crate::AIR_BLOCK_ID), None);
        assert_eq!(item_for_block_state(crate::WATER_BLOCK_ID), None);
        // P101：线任意状态返还红石粉；默认态可放置判定随之成立。
        assert_eq!(
            item_for_block_state(crate::redstone::REDSTONE_WIRE_DEFAULT_ID),
            Some(crate::registry_id(mc_registry::ITEMS, "minecraft:redstone") as i32)
        );
        assert!(is_block_item(crate::redstone::REDSTONE_WIRE_DEFAULT_ID));
    }
}
