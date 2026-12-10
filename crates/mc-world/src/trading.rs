//! trading: P108 村民交易 MVP 的纯逻辑（服务端权威，无 IO，只兼容 26.3/777）。
//!
//! 价目表来源：**本项目自定的简化 MVP 项目表（非 vanilla 精确价目表）**。
//! 物品 id 不手写，全部经 `mc_registry::item_id("minecraft:...")` 从
//! `data/777/items.json`（Pumpkin 26.3 Extractor，SHA 见 data/777/SOURCE.md）
//! 生成表查得；买 1 / 买 2 / 产物的数量、使用上限、库存、XP 是本任务为可测闭环
//! 设定的常量（真实村民职业/声望/需求公式不做，见残留）。开局背包 hotbar 36 有
//! 64 石头（P18 `STARTER_STONE_COUNT`），故 buy#0 用「石头 ×4 → 面包」便于 e2e 验证。
//!
//! 每村民固定 5 条 offers（确定性派生，不随机）；服务端权威的可变部分
//! （已用次数 / 剩余库存）由网络层 `DropState::trade_runtime` 按 (entity_id, 下标)
//! 维护，本模块只提供规格与背包事务：
//! - 扣成本/给产物都走 P100 组件保真 API（`get_with_components` /
//!   `set_slot_with_components` / `add_item_with_components`），不猜组件字节；
//! - 事务先完整校验（成本足 + 产物放得下）再落子，避免扣了成本吞掉产物；
//! - 交易只扫主背包 9..=35 与快捷栏 36..=44，不动合成格/盔甲/副手。

use std::sync::OnceLock;

use mc_protocol::packets::{ItemCost, MerchantOffer, Slot};

use crate::inventory::{PlayerInventory, HOTBAR_END, HOTBAR_START, MAIN_END, MAIN_START};

/// 村民 registry 实体类型 id（26.3 生成表：`minecraft:villager` = 143）。
/// `mc_registry::entity_id` 非 const，故用 OnceLock 缓存查表结果（防漂移，不写死）。
pub fn villager_entity_type_id() -> i32 {
    static ID: OnceLock<i32> = OnceLock::new();
    *ID.get_or_init(|| {
        mc_registry::entity_id("minecraft:villager")
            .expect("villager entity type missing from generated registry") as i32
    })
}

pub fn is_villager(entity_type_id: i32) -> bool {
    entity_type_id == villager_entity_type_id()
}

/// 一条固定报价（简化项目表；字段语义与 wiki 26.3 Merchant Offers 对齐）。
#[derive(Debug, Clone, PartialEq)]
pub struct TradeSpec {
    pub cost_a: ItemCost,
    pub output: Slot,
    pub cost_b: Option<ItemCost>,
    /// 使用上限（uses 达上限即 out_of_stock；MVP 不做按天补货，见残留）。
    pub max_uses: i32,
    /// 村民每次交易获得的 XP（写进 offers 包，不做村民等级进阶）。
    pub villager_xp: i32,
    pub special_price: i32,
    pub price_multiplier: f32,
    pub demand: i32,
    /// 本服简化「村民库存」：每次成功 -1，归零即不可交易。
    pub stock: i32,
}

/// 固定 5 条报价（每次调用构造；表很小，避免全局可变状态）。
pub fn villager_trade_specs() -> Vec<TradeSpec> {
    let id = |name: &str| {
        mc_registry::item_id(&format!("minecraft:{name}"))
            .unwrap_or_else(|| panic!("trade item missing from generated registry: {name}"))
            as i32
    };
    let plain = |name: &str, count: i32| ItemCost::plain(id(name), count);
    let out = |name: &str, count: i32| Slot::plain(count, id(name));
    vec![
        // buy#0：开局 64 石头即可完成，e2e 闭环锚点。
        TradeSpec {
            cost_a: plain("stone", 4),
            output: out("bread", 1),
            cost_b: None,
            max_uses: 12,
            villager_xp: 1,
            special_price: 0,
            price_multiplier: 0.05,
            demand: 0,
            stock: 16,
        },
        TradeSpec {
            cost_a: plain("emerald", 1),
            output: out("iron_ingot", 1),
            cost_b: None,
            max_uses: 8,
            villager_xp: 2,
            special_price: 0,
            price_multiplier: 0.05,
            demand: 0,
            stock: 8,
        },
        TradeSpec {
            cost_a: plain("wheat", 2),
            output: out("emerald", 1),
            cost_b: None,
            max_uses: 16,
            villager_xp: 1,
            special_price: 0,
            price_multiplier: 0.05,
            demand: 0,
            stock: 16,
        },
        TradeSpec {
            cost_a: plain("cobblestone", 4),
            output: out("oak_planks", 4),
            cost_b: None,
            max_uses: 16,
            villager_xp: 1,
            special_price: 0,
            price_multiplier: 0.05,
            demand: 0,
            stock: 16,
        },
        TradeSpec {
            cost_a: plain("coal", 1),
            output: out("bread", 2),
            cost_b: Some(plain("stick", 1)),
            max_uses: 12,
            villager_xp: 1,
            special_price: 0,
            price_multiplier: 0.2,
            demand: 1,
            stock: 12,
        },
    ]
}

/// 报价数量（测试/后台列表共用；避免各处手写 5）。
pub fn trade_count() -> usize {
    static COUNT: OnceLock<usize> = OnceLock::new();
    *COUNT.get_or_init(|| villager_trade_specs().len())
}

/// 一条报价的可变服务端状态（按 (村民 id, 报价下标) 存于 DropState）。
#[derive(Debug, Clone, PartialEq)]
pub struct TradeUseState {
    pub uses: i32,
    pub stock: i32,
}

impl TradeUseState {
    pub fn new(spec: &TradeSpec) -> Self {
        Self { uses: 0, stock: spec.stock }
    }
    pub fn exhausted(&self, spec: &TradeSpec) -> bool {
        self.uses >= spec.max_uses || self.stock <= 0
    }
    pub fn record_success(&mut self) {
        self.uses += 1;
        self.stock -= 1;
    }
}

/// 把规格 + 可变状态渲染为协议 offers 条目（不改变规格）。
pub fn offer_for(spec: &TradeSpec, state: &TradeUseState) -> MerchantOffer {
    MerchantOffer {
        cost_a: spec.cost_a.clone(),
        output: spec.output.clone(),
        cost_b: spec.cost_b.clone(),
        out_of_stock: state.exhausted(spec),
        uses: state.uses,
        max_uses: spec.max_uses,
        xp: spec.villager_xp,
        special_price: spec.special_price,
        price_multiplier: spec.price_multiplier,
        demand: spec.demand,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TradeError {
    /// 没有打开的交易会话 / 目标不是村民。
    NoSession,
    /// 序号越界。
    BadIndex,
    /// 使用次数已到上限。
    Exhausted,
    /// 村民库存不足。
    OutOfStock,
    /// 成本不足（买 1）。
    MissingCostA,
    /// 成本不足（买 2）。
    MissingCostB,
    /// 产物放不进背包。
    NoRoom,
}

impl TradeError {
    pub fn message(self) -> &'static str {
        match self {
            Self::NoSession => "交易窗口未打开或村民不存在",
            Self::BadIndex => "交易序号无效",
            Self::Exhausted => "该交易已用尽次数",
            Self::OutOfStock => "村民库存不足",
            Self::MissingCostA => "缺少买入物品 1",
            Self::MissingCostB => "缺少买入物品 2",
            Self::NoRoom => "背包放不下交易产物",
        }
    }
}

/// 主背包 + 快捷栏中可支付数量（按物品 id 计；成本用无组分物品表）。
fn available(inv: &PlayerInventory, item_id: i32) -> i32 {
    (MAIN_START..=HOTBAR_END)
        .filter(|&i| (i <= MAIN_END || i >= HOTBAR_START))
        .filter_map(|i| inv.get_with_components(i))
        .filter(|s| s.item_id == item_id && s.count > 0)
        .map(|s| s.count)
        .sum()
}

/// 从主背包/快捷栏扣 `need` 个 `item_id`；剩余栈保留 P100 组件/药水。
fn consume(inv: &mut PlayerInventory, item_id: i32, mut need: i32) {
    for i in MAIN_START..=HOTBAR_END {
        if need <= 0 {
            break;
        }
        if !(i <= MAIN_END || i >= HOTBAR_START) {
            continue;
        }
        let Some(mut stack) = inv.get_with_components(i) else { continue };
        if stack.item_id != item_id || stack.count <= 0 {
            continue;
        }
        let take = stack.count.min(need);
        stack.count -= take;
        need -= take;
        inv.set_slot_with_components(i, (stack.count > 0).then_some(stack));
    }
}

/// 完整校验后原子落子：先查产物空间与两项成本，再扣成本、给产物（P100 保真）。
pub fn apply_trade(inv: &mut PlayerInventory, spec: &TradeSpec) -> Result<(), TradeError> {
    let out = &spec.output;
    let room = inv.free_slots_for_with_components(
        out.item_id,
        out.potion,
        &out.components,
        &out.removed,
        out.count,
    );
    if room < out.count || out.count <= 0 {
        return Err(TradeError::NoRoom);
    }
    if available(inv, spec.cost_a.item_id) < spec.cost_a.count {
        return Err(TradeError::MissingCostA);
    }
    if let Some(b) = &spec.cost_b {
        if available(inv, b.item_id) < b.count {
            return Err(TradeError::MissingCostB);
        }
    }
    consume(inv, spec.cost_a.item_id, spec.cost_a.count);
    if let Some(b) = &spec.cost_b {
        consume(inv, b.item_id, b.count);
    }
    inv.add_item_with_components(
        out.item_id,
        out.count,
        out.potion,
        &out.components,
        &out.removed,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prices_come_from_registry_and_table_has_five_entries() {
        assert_eq!(villager_entity_type_id(), 143);
        let specs = villager_trade_specs();
        assert_eq!(specs.len(), 5);
        assert_eq!(trade_count(), 5);
        assert_eq!(specs[0].cost_a, ItemCost::plain(mc_registry::item_id("minecraft:stone").unwrap() as i32, 4));
        assert_eq!(specs[0].output.item_id, mc_registry::item_id("minecraft:bread").unwrap() as i32);
        assert!(specs.iter().all(|s| s.max_uses > 0 && s.stock > 0));
        // 全部 plain（不猜组件字节）：买 2 只在一条报价上出现。
        assert_eq!(specs.iter().filter(|s| s.cost_b.is_some()).count(), 1);
        assert!(specs.iter().all(|s| s.cost_a.components.is_empty() && s.output.components.is_empty()));
    }

    #[test]
    fn trade_transaction_consumes_both_costs_and_preserves_components() {
        let mut inv = PlayerInventory::new();
        inv.slots_hotbar_starter(); // 64 stone at 36
        inv.set_slot(9, Some((mc_registry::item_id("minecraft:stick").unwrap() as i32, 3)));
        let specs = villager_trade_specs();
        apply_trade(&mut inv, &specs[0]).unwrap();
        assert_eq!(inv.get(36), Some((mc_registry::item_id("minecraft:stone").unwrap() as i32, 60)));
        let bread = mc_registry::item_id("minecraft:bread").unwrap() as i32;
        assert!((0..46).any(|i| inv.get(i) == Some((bread, 1))), "trade output must enter inventory");
        // 买 1 + 买 2 双成本：石头不够时整笔失败且不吞产物。
        let before = inv.filled_count();
        assert_eq!(apply_trade(&mut inv, &specs[4]), Err(TradeError::MissingCostA));
        assert_eq!(inv.filled_count(), before);
        // 带组件的产物经 P100 API 保真落子（栈上 damage 不丢）。
        let mut custom = specs[0].clone();
        custom.output.set_damage(Some(3));
        inv.set_slot_with_components(
            11,
            Some(crate::StackWithComponents {
                item_id: mc_registry::item_id("minecraft:stone").unwrap() as i32,
                count: 8,
                potion: None,
                components: vec![mc_protocol::packets::ComponentEntry::damage(9)],
                removed: Vec::new(),
            }),
        );
        apply_trade(&mut inv, &custom).unwrap();
        assert_eq!(inv.get_with_components(11).unwrap().damage(), Some(9));
    }

    #[test]
    fn runtime_uses_and_stock_drive_exhaustion() {
        let spec = villager_trade_specs().remove(0);
        let mut st = TradeUseState::new(&spec);
        let offer = offer_for(&spec, &st);
        assert!(!offer.out_of_stock);
        assert_eq!(offer.uses, 0);
        assert_eq!(offer.max_uses, spec.max_uses);
        for _ in 0..spec.max_uses {
            st.record_success();
        }
        assert!(st.exhausted(&spec));
        assert!(offer_for(&spec, &st).out_of_stock);
    }
}
