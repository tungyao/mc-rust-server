//! enchanting: P106 附魔台纯逻辑（holder 常量 + 确定性选附魔 + 消耗口径，无 IO）。
//!
//! **holder id 双源**（26.3/777）：
//! 1. 本地 `data/777/vanilla_config/registry_21.bin`：Config 期抓包得到的
//!    `minecraft:enchantment` 注册表（首字节 VarInt 21 + registry key + VarInt 43 +
//!    43 条定义，按注册表序）。逐项提取得 fortune=13、protection=28、silk_touch=34、
//!    unbreaking=40；26.3 比 1.21.6 多一条 lunge=21。
//! 2. Prismarine `minecraft-data` `pc/1.21.6/enchantments.json`（字母序 registry id：
//!    fortune=13、protection=27、silk_touch=33、unbreaking=39）+ Pumpkin
//!    `pumpkin-data/src/generated/enchantments.rs`（名称 / max_level / supported_items）。
//!    26.3 新增 lunge=21 使 id≥21 相对 1.21.6 整体 +1；**以本地 777 抓包为准**，
//!    Prismarine/Pumpkin 只作名称、最大等级与可用物品的交叉核对。
//!
//! **MVP 简化口径**（与原版 EnchantmentMenu/EnchantmentHelper 的偏差）：
//! - 原版按附魔权重 + 书籍架 power(0..15) + 每次重 roll 三槽候选；本实现按
//!   `(seed, item_id, xp level, lapis)` 确定性 hash 从**本服已实现效果列表**选 1 条。
//! - 青金石消耗 = 所选等级（wiki「Enchanting Table：lapis cost = enchantment power」）。
//! - 经验消耗 = `xp_for_level(level)` 总经验（原版按槽位上方显示的等级数扣，
//!   本实现直接按等级起点扣，避免浮点进度误差）。
//! - **书架加成未实现**（按 0 处理）：不做周围 15 个 bookshelf 的 power 累加，
//!   也不做 3 槽候选/重 roll；报告需列此偏差。
//! - protection/unbreaking 只写入组件作为展示（无伤害/耐久玩法），fortune/silk_touch
//!   驱动 [`crate::tools::drops_for_block_with_tool`]。

use crate::inventory_components::StackWithComponents;
use crate::tools::{ToolEnchant, PICKAXES};
use mc_protocol::packets::{ComponentEntry, Slot, ENCHANTMENTS_COMPONENT};

/// 附魔台窗口 ID（0..=8 已由背包/工作台/切石机/炉子/箱子/酿造/锻造占用，取 13）。
pub const WINDOW_ID: i32 = 13;
/// 26.3 jar `MenuType.<clinit>` 注册序的 enchantment（与 crafting=12 同一推导链；协议层 pin）。
pub const ENCHANTMENT_MENU_TYPE_ID: i32 = mc_protocol::packets::ENCHANTMENT_MENU_TYPE_ID;
pub const INPUT_SLOT: i16 = 0;
pub const LAPIS_SLOT: i16 = 1;
pub const RESULT_SLOT: i16 = 2;
/// 窗口 3..=38 -> 玩家背包 9..=44（win+6）。
pub const INV_BEGIN: i16 = 3;
pub const INV_END: i16 = 38;

pub const ENCHANTING_TABLE_BLOCK_ID: u16 =
    crate::registry_id(mc_registry::BLOCKS, "minecraft:enchanting_table") as u16;
pub const LAPIS_ITEM_ID: i32 =
    crate::registry_id(mc_registry::ITEMS, "minecraft:lapis_lazuli") as i32;

/// 777 抓包注册表 holder id（见模块头双源说明）。
pub const FORTUNE_HOLDER: i32 = 13;
pub const SILK_TOUCH_HOLDER: i32 = 34;
pub const PROTECTION_HOLDER: i32 = 28;
pub const UNBREAKING_HOLDER: i32 = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnchantKind {
    /// 驱动时运额外掉落（tools.rs）。
    Fortune,
    /// 驱动精准采集（tools.rs）。优先级高于 fortune。
    SilkTouch,
    /// 仅有显示，无伤害玩法。
    Protection,
    /// 仅有显示，无耐久玩法。
    Unbreaking,
}

#[derive(Debug, Clone, Copy)]
pub struct EnchantDef {
    pub holder: i32,
    pub name: &'static str,
    pub max_level: i32,
    pub kind: EnchantKind,
    /// 是否真影响玩法（报告口径：protection/unbreaking 仅展示）。
    pub gameplay: bool,
}

/// 本服已支持附魔（按 777 holder id 排序；只用这 4 条做确定性选择）。
pub const SUPPORTED: &[EnchantDef] = &[
    EnchantDef {
        holder: FORTUNE_HOLDER,
        name: "fortune",
        max_level: 3,
        kind: EnchantKind::Fortune,
        gameplay: true,
    },
    EnchantDef {
        holder: PROTECTION_HOLDER,
        name: "protection",
        max_level: 4,
        kind: EnchantKind::Protection,
        gameplay: false,
    },
    EnchantDef {
        holder: SILK_TOUCH_HOLDER,
        name: "silk_touch",
        max_level: 1,
        kind: EnchantKind::SilkTouch,
        gameplay: true,
    },
    EnchantDef {
        holder: UNBREAKING_HOLDER,
        name: "unbreaking",
        max_level: 3,
        kind: EnchantKind::Unbreaking,
        gameplay: false,
    },
];

const SELECT_SALT: i64 = 0x454e43484e54; // "ENCHNT"

pub fn def_by_name(name: &str) -> Option<&'static EnchantDef> {
    let n = name.trim().to_ascii_lowercase();
    SUPPORTED.iter().find(|d| d.name == n)
}

pub fn def_by_holder(holder: i32) -> Option<&'static EnchantDef> {
    SUPPORTED.iter().find(|d| d.holder == holder)
}

/// 777 抓包里的完整 43 条名称（按注册表序；test 用，供 holder id 复核）。
pub const REGISTRY_ORDER_777: &[&str] = &[
    "aqua_affinity",
    "bane_of_arthropods",
    "binding_curse",
    "blast_protection",
    "breach",
    "channeling",
    "density",
    "depth_strider",
    "efficiency",
    "feather_falling",
    "fire_aspect",
    "fire_protection",
    "flame",
    "fortune",
    "frost_walker",
    "impaling",
    "infinity",
    "knockback",
    "looting",
    "loyalty",
    "luck_of_the_sea",
    "lunge",
    "lure",
    "mending",
    "multishot",
    "piercing",
    "power",
    "projectile_protection",
    "protection",
    "punch",
    "quick_charge",
    "respiration",
    "riptide",
    "sharpness",
    "silk_touch",
    "smite",
    "soul_speed",
    "sweeping_edge",
    "swift_sneak",
    "thorns",
    "unbreaking",
    "vanishing_curse",
    "wind_burst",
];

fn is_armor(item_id: i32) -> bool {
    let Some(name) = mc_registry::item_name(item_id as u32) else {
        return false;
    };
    ["_helmet", "_chestplate", "_leggings", "_boots"]
        .iter()
        .any(|suffix| name.ends_with(suffix))
}

/// 该物品可用的已实现附魔（镐 → 时运/精准；盔甲 → 保护/耐久；其它 → 空）。
pub fn eligible(item_id: i32) -> Vec<&'static EnchantDef> {
    if PICKAXES.iter().any(|p| p.item_id == item_id) {
        SUPPORTED
            .iter()
            .filter(|d| matches!(d.kind, EnchantKind::Fortune | EnchantKind::SilkTouch))
            .collect()
    } else if is_armor(item_id) {
        SUPPORTED
            .iter()
            .filter(|d| matches!(d.kind, EnchantKind::Protection | EnchantKind::Unbreaking))
            .collect()
    } else {
        Vec::new()
    }
}

pub fn is_enchantable(item_id: i32) -> bool {
    !eligible(item_id).is_empty()
}

/// 确定性选 1 条附魔 + 等级（详见模块头简化口径）。等级不超过玩家经验等级。
pub fn select(
    item_id: i32,
    seed: i64,
    player_level: i32,
    lapis: i32,
) -> Option<(&'static EnchantDef, i32)> {
    if player_level < 1 || lapis < 1 {
        return None;
    }
    let list = eligible(item_id);
    if list.is_empty() {
        return None;
    }
    let h = crate::drops::hash_pos(seed ^ SELECT_SALT, item_id, player_level, lapis);
    let def = list[(h as usize) % list.len()];
    let level = (1 + (h >> 32) as i32 % def.max_level)
        .min(player_level)
        .max(1);
    Some((def, level))
}

/// 结果栈 + 消耗（经验按 `xp_for_level` 总经验；青金石按等级）。
#[derive(Debug, Clone)]
pub struct EnchantOutcome {
    pub stack: StackWithComponents,
    pub def: &'static EnchantDef,
    pub level: i32,
    pub xp_cost: i32,
    pub lapis_cost: i32,
}

/// 给一栈写附魔组件（同 holder 覆盖；glint=true），返回是否发生变化。
pub fn write_enchantment(stack: &mut StackWithComponents, holder: i32, level: i32) -> bool {
    let mut slot = stack.to_protocol_slot();
    let mut list = slot.enchantments().unwrap_or_default();
    list.retain(|(id, _)| *id != holder);
    list.push((holder, level));
    slot.set_enchantments(Some(list));
    slot.set_component(ComponentEntry::glint(true));
    let changed = slot.components != stack.components || slot.removed != stack.removed;
    stack.components = slot.components;
    stack.removed = slot.removed;
    changed
}

/// 附魔台结果（不改变输入；调用方在取结果时扣输入 1 + 青金石/经验）。
pub fn result_for(
    input: &StackWithComponents,
    lapis: i32,
    player_level: i32,
    seed: i64,
) -> Option<EnchantOutcome> {
    if input.count < 1 || input.item_id <= 0 {
        return None;
    }
    let (def, level) = select(input.item_id, seed, player_level, lapis)?;
    let lapis_cost = level;
    let xp_cost = crate::xp::xp_for_level(level);
    if lapis < lapis_cost || player_level < level {
        return None;
    }
    let mut stack = input.clone();
    stack.count = 1;
    write_enchantment(&mut stack, def.holder, level);
    Some(EnchantOutcome {
        stack,
        def,
        level,
        xp_cost,
        lapis_cost,
    })
}

/// 组件 → 工具附魔（真组件优先：silk_touch > fortune；无组件时返回 None 让调用方回退开关）。
pub fn tool_enchant_from_components(components: &[ComponentEntry]) -> Option<ToolEnchant> {
    let slot = Slot {
        components: components.to_vec(),
        removed: Vec::new(),
        count: 1,
        item_id: 0,
        potion: None,
    };
    let list = slot.enchantments()?;
    // 组件里出现多条时按 777 holder id 表识别，优先精准采集（原版冲突时 silk 生效）。
    if list
        .iter()
        .any(|(id, lv)| *id == SILK_TOUCH_HOLDER && *lv >= 1)
    {
        Some(ToolEnchant::SilkTouch)
    } else if list
        .iter()
        .any(|(id, lv)| *id == FORTUNE_HOLDER && *lv >= 1)
    {
        Some(ToolEnchant::Fortune)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 直接从 777 抓包验 holder id：扫描 VarInt 长度前缀的 `minecraft:<name>`，
    /// 取按注册表序严格递增的 43 条（定义内部的同名 effect 会被递增序列跳过）。
    #[test]
    fn holder_ids_match_777_registry_capture() {
        let bytes = include_bytes!("../../../data/777/vanilla_config/registry_21.bin");
        let mut seq: Vec<&str> = Vec::new();
        let mut i = 0usize;
        while i < bytes.len() {
            let len = bytes[i] as usize;
            if len > 0 && len < 128 && i + 1 + len <= bytes.len() {
                let s = &bytes[i + 1..i + 1 + len];
                if let Ok(s) = std::str::from_utf8(s) {
                    if let Some(name) = s.strip_prefix("minecraft:") {
                        if REGISTRY_ORDER_777.contains(&name)
                            && seq.last().map(|last| name > *last).unwrap_or(true)
                        {
                            seq.push(REGISTRY_ORDER_777.iter().find(|n| **n == name).unwrap());
                        }
                    }
                }
            }
            i += 1;
        }
        assert_eq!(seq.len(), 43, "777 registry must contain 43 enchantments");
        let id_of = |name: &str| seq.iter().position(|n| *n == name).unwrap() as i32;
        assert_eq!(id_of("fortune"), FORTUNE_HOLDER);
        assert_eq!(id_of("protection"), PROTECTION_HOLDER);
        assert_eq!(id_of("silk_touch"), SILK_TOUCH_HOLDER);
        assert_eq!(id_of("unbreaking"), UNBREAKING_HOLDER);
    }

    #[test]
    fn window_slots_and_block_ids() {
        assert_eq!(WINDOW_ID, 13);
        assert_eq!(ENCHANTMENT_MENU_TYPE_ID, 13);
        assert_eq!((INPUT_SLOT, LAPIS_SLOT, RESULT_SLOT), (0, 1, 2));
        assert_eq!((INV_BEGIN, INV_END), (3, 38));
        assert_eq!(LAPIS_ITEM_ID, 1014);
        assert!(ENCHANTING_TABLE_BLOCK_ID > 0);
        assert_eq!(def_by_name("FORTUNE").unwrap().holder, FORTUNE_HOLDER);
        assert_eq!(def_by_holder(SILK_TOUCH_HOLDER).unwrap().name, "silk_touch");
    }

    #[test]
    fn deterministic_result_writes_enchantments_and_glint() {
        let pick = PICKAXES[3].item_id; // 铁镐
        let mut input = StackWithComponents {
            item_id: pick,
            count: 2,
            potion: None,
            components: Vec::new(),
            removed: Vec::new(),
        };
        let out = result_for(&input, 3, 10, 777).expect("iron pickaxe enchantable");
        assert_eq!(out.stack.count, 1, "result consumes one input");
        assert_eq!(input.count, 2, "input not mutated here");
        assert_eq!(out.lapis_cost, out.level);
        assert_eq!(out.xp_cost, crate::xp::xp_for_level(out.level));
        let slot = out.stack.to_protocol_slot();
        assert_eq!(slot.enchantments(), Some(vec![(out.def.holder, out.level)]));
        assert_eq!(slot.glint(), Some(true));
        assert_eq!(
            result_for(&input, 3, 10, 777).unwrap().stack,
            out.stack,
            "same seed/xp/lapis must be deterministic"
        );
        assert!(result_for(&input, 0, 10, 777).is_none(), "lapis required");
        assert!(result_for(&input, 3, 0, 777).is_none(), "xp level required");
        let book = crate::registry_id(mc_registry::ITEMS, "minecraft:book") as i32;
        input.item_id = book;
        assert!(result_for(&input, 3, 10, 777).is_none(), "unsupported item");
    }

    #[test]
    fn components_drive_tool_enchant_and_silk_wins() {
        let mut stack = StackWithComponents {
            item_id: PICKAXES[0].item_id,
            count: 1,
            potion: None,
            components: Vec::new(),
            removed: Vec::new(),
        };
        assert_eq!(tool_enchant_from_components(&stack.components), None);
        write_enchantment(&mut stack, FORTUNE_HOLDER, 2);
        assert_eq!(
            tool_enchant_from_components(&stack.components),
            Some(ToolEnchant::Fortune)
        );
        write_enchantment(&mut stack, SILK_TOUCH_HOLDER, 1);
        let list = stack.to_protocol_slot().enchantments().unwrap();
        assert!(list.contains(&(FORTUNE_HOLDER, 2)) && list.contains(&(SILK_TOUCH_HOLDER, 1)));
        assert_eq!(
            tool_enchant_from_components(&stack.components),
            Some(ToolEnchant::SilkTouch)
        );
        // Raw 组件载荷也走 Slot 口径解析（保真入口）。
        let raw = ComponentEntry::raw(ENCHANTMENTS_COMPONENT, vec![1, 13, 2]);
        assert_eq!(
            tool_enchant_from_components(&[raw]),
            Some(ToolEnchant::Fortune)
        );
    }
}
