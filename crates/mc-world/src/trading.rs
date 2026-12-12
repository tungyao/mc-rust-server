//! trading: P108 村民交易 MVP 的纯逻辑（服务端权威，无 IO，只兼容 26.3/777）。
//! P121 补全库存落盘 / 补货窗口 / demand 价格（线格式与基础价目表不变）。
//!
//! 价目表来源：**本项目自定的简化 MVP 项目表（非 vanilla 精确价目表）**。
//! 物品 id 不手写，全部经 `mc_registry::item_id("minecraft:...")` 从
//! `data/777/items.json`（Pumpkin 26.3 Extractor，SHA 见 data/777/SOURCE.md）
//! 生成表查得；买 1 / 买 2 / 产物的基础数量、使用上限、库存、XP 是本任务为可测闭环
//! 设定的常量（真实村民职业不做，见残留；声望见 P130 段）。开局背包 hotbar 36 有
//! 64 石头（P18 `STARTER_STONE_COUNT`），故 buy#0 用「石头 ×4 → 面包」便于 e2e 验证。
//!
//! 每村民固定 5 条 offers（确定性派生，不随机）；服务端权威的可变部分
//! （已用次数 / 剩余库存 / special_price / demand 与补货元数据）由网络层
//! `DropState::trade_runtime` 按 (entity_id, 下标) 维护，并经 redb 独立
//! `trade_states` 表按 entity_id 落盘（见 `store::p121`，不改 `entities` v1 布局）；
//! 本模块只提供规格与背包事务：
//! - 扣成本/给产物都走 P100 组件保真 API（`get_with_components` /
//!   `set_slot_with_components` / `add_item_with_components`），不猜组件字节；
//!   组件物品报价维持 P108 简化形状（plain 物品、无组件载荷），完整 NBT 组件载荷不扩；
//! - 事务先完整校验（成本足 + 产物放得下）再落子，避免扣了成本吞掉产物；
//! - 交易只扫主背包 9..=35 与快捷栏 36..=44，不动合成格/盔甲/副手。
//!
//! P121 价格/补货口径（来源双核对，细节待真机校准处具名常量）：
//! - 工作时段与每日补货上限：minecraft.wiki Villager §Working/§Schedules
//!   （Java 工作时段 tick 2000 起、9000 转 Gather，工作时到工作站补货、每日两次）与
//!   minecraft.wiki Trading §Trades/§Sale prices（工作站补货、每日两次）双源一致；
//!   另 Wikily「Villager Restocking」页交叉核对工作 08:00-15:00、每日 2 次、
//!   第二次需距第一次逾两分钟、需求在补货时更新。
//! - 需求初值与补货更新式：minecraft.wiki Trading §Sale prices 记初值
//!   `-2 × 库存`、补货时 `- (剩余可购次数) + 2 × (实际购买次数)`，最终价公式中
//!   demand 以 `max(0, demand)` 计、价格只作用于买 1、钳制在 1..=64（堆叠上限）。
//!   demand 是全局一路价格修正（落盘于 `TradeUseState::demand`）；确切 vanilla
//!   `goSetDemand` 内部合并细节未在本仓双源逐行核过，下面常量注明待 26.3 真机
//!   校准，不声称验过。
//! - 声望（P130，per (村民, 玩家) 单标量）：方向与量级双源核对——
//!   minecraft.wiki Villager §Gossiping 表记每次交易 gossip 增益 4、上限 25、
//!   倍率 1，击杀目击为 `major_negative` 增益 25、上限 100、倍率 −5（即声望
//!   −125/次、上限 −500），且总声望 = 各 gossip 值 × 倍率之和；
//!   minecraft.wiki Trading §Sale prices 的 Java 公式为
//!   `min(max(floor(p·(m·max(0,d)+1)) − floor(m·r) − hero项, 1), 堆叠上限)`，
//!   声望按玩家逐村民跟踪、只影响买 1、最终价钳制 1..=堆叠上限，与本服
//!   P121 公式同形。本服取任务指定的简化刻度（交易 +2、亲手击杀 −20、
//!   `special_price = clamp(−floor(rep/5), −10, +10)`，见下方具名常量）：
//!   方向与钳制口径有双源依据，但增益/除数**不是 vanilla 值**，登记为
//!   「本服简化值待校准（26.3 真机）」；不做 gossip 衰减/传播/多类型拆分。
//! - 工作站绑定：原版要求村民抵达自有工作站（Wikily：距工作站中心 1.73 格内；
//!   wiki Villager §Working 同义）。本服村民无职业/工作站认领（P108 残留），
//!   补货推进不查距离，仅查工作时段 + 次数/冷却；`RESTOCK_WORKSTATION_REACH_BLOCKS`
//!   只登记口径，待职业/AI 接入后启用。

use std::sync::OnceLock;

use mc_protocol::packets::{ItemCost, MerchantOffer, Slot};

use crate::inventory::{PlayerInventory, HOTBAR_END, HOTBAR_START, MAIN_END, MAIN_START};

/// P121 补货工作时段起（当日 tick，08:00）：wiki Villager Java 日程表 Work 行 +
/// Wikily Restocking「08:00-15:00」双源一致。
pub const RESTOCK_WORK_START_TICK: i64 = 2_000;
/// P121 补货工作时段止（不含，15:00 时转 Gather）：wiki Villager 日程表 Gather 行
/// （tick 9000）+ Wikily「to 15:00」双源一致；区间为 [start, end)。
pub const RESTOCK_WORK_END_TICK: i64 = 9_000;
/// P121 每日补货次数上限：wiki Villager §Working「Two times a day」+ Trading
/// §Trades「up to twice per day」+ Wikily「Restocks per day: 2」三源一致。
pub const MAX_RESTOCKS_PER_WINDOW: i32 = 2;
/// P121 补货计数窗口重置（tick）：RestocksToday 语义为「距上次补货 10 分钟内已补
/// 次数，逾 10 分钟归零」（wiki Entity_format / Villager 数据值，两处镜像一致）。
/// 本服以全局 ticker tick 差实现同语义（无墙钟、无自建计时器）。
pub const RESTOCK_RESET_TICKS: u64 = 12_000;
/// P121 第二次补货间隔（tick，2 分钟）：Wikily「second needs more than 2 minutes
/// since the first」单源 + jar `shouldRestock` 分析页（2400 tick）旁证；
/// **待 26.3 真机校准**，不声称已验。
pub const RESTOCK_SECOND_COOLDOWN_TICKS: u64 = 2_400;
/// P121 工作站抵达半径口径登记（格，原版距自有工作站中心 1.73 格）：Wikily 单源 +
/// wiki Villager §Working「reach」段同义。**本服无职业/工作站认领，未启用此判定**，
/// 待职业系统接入后启用并真机校准。
pub const RESTOCK_WORKSTATION_REACH_BLOCKS: f64 = 1.73;
/// P121 demand 落盘/更新钳制界（防损坏记录或长年漂移撑爆 i32；待真机校准）。
pub const DEMAND_MIN: i32 = -10_000;
pub const DEMAND_MAX: i32 = 10_000;
/// P121 最终价下界：wiki Trading §Sale prices「no quantity can go lower than 1」。
pub const TRADE_PRICE_MIN: i32 = 1;
/// P121 最终价上界（堆叠上限）：wiki Trading §Sale prices「or higher than the
/// stack size」。
pub const TRADE_PRICE_MAX: i32 = 64;

/// P130 声望范围钳制（本服简化单标量池；防长年漂移/损坏记录撑爆 i32）。
/// 区间取对称有界值，价格效果另由 [`REPUTATION_SPECIAL_MIN`]..=[`REPUTATION_SPECIAL_MAX`]
/// 与最终价 1..=64 双重饱和（见 [`special_price_for_reputation`]）。
pub const REPUTATION_MIN: i32 = -1000;
pub const REPUTATION_MAX: i32 = 1000;
/// P130 交易成功声望增量（本服简化值待校准）：wiki Villager §Gossiping 的
/// `trading` gossip 为增益 4、上限 25、倍率 1；本服单池简化取 +2（任务指定刻度）。
pub const REPUTATION_TRADE_DELTA: i32 = 2;
/// P130 玩家亲手击杀该村民的声望增量（本服简化值待校准）：wiki 同表
/// `major_negative` 为增益 25 × 倍率 −5 = −125/次（且原版只记目击到的其它
/// 村民，本轮不做 gossip 传播）；本服只对被亲手击杀的该村民记 −20（任务
/// 指定刻度），随后其声望行随村民死亡清理一并删除（见 DropState::forget_trade_state）。
pub const REPUTATION_KILL_DELTA: i32 = -20;
/// P130 声望→折价除数：`special = clamp(−floor(rep/除数), MIN, MAX)`。
/// vanilla Trading 公式是 `−floor(price_multiplier × rep)`（按报价倍率缩放），
/// 本服简化为与报价无关的固定除数 5，**本服简化值待校准（26.3 真机）**。
pub const REPUTATION_SPECIAL_DIVISOR: i32 = 5;
/// P130 逐人 special_price 下界（最大折扣，买 1 数量）：声望再高也不过此界。
pub const REPUTATION_SPECIAL_MIN: i32 = -10;
/// P130 逐人 special_price 上界（最大涨价，买 1 数量）：声望再低也不过此界。
pub const REPUTATION_SPECIAL_MAX: i32 = 10;

/// P130：声望落盘/运行钳制（越界输入收回有界区间，与 demand 落盘口径同例）。
pub fn clamp_reputation(reputation: i32) -> i32 {
    reputation.clamp(REPUTATION_MIN, REPUTATION_MAX)
}

/// P130：在当前声望上施加增量并钳制（饱和加法，`i32` 输入永不溢出/回绕）。
pub fn apply_reputation_delta(reputation: i32, delta: i32) -> i32 {
    clamp_reputation(reputation).saturating_add(delta).clamp(REPUTATION_MIN, REPUTATION_MAX)
}

/// P130：声望 → 逐人 `special_price`（仅买 1 价格修正贡献项）：
/// `clamp(−floor(rep / 5), −10, +10)`。
/// `floor` 用 `div_euclid`（除数为正时即数学 floor）：负声望 −1..=−5 已是 +1
/// 罚价、−6 起 +2，与公式字面一致；调用方仍须经最终价 1..=64 兜底。
pub fn special_price_for_reputation(reputation: i32) -> i32 {
    let rep = clamp_reputation(reputation);
    (-rep.div_euclid(REPUTATION_SPECIAL_DIVISOR)).clamp(REPUTATION_SPECIAL_MIN, REPUTATION_SPECIAL_MAX)
}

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
    /// 初始 demand（= -2 × stock，wiki Trading §Sale prices；可变运行态在 `TradeUseState`）。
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
            demand: -32,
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
            demand: -16,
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
            demand: -32,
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
            demand: -32,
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
            demand: -24,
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
/// P121 起四字段随 `trade_states` 表落盘：`uses`/`stock` 为 P108 既有计数，
/// `special_price` 为**全局**落盘项（现行写入方恒写 0，仅保留形状；
/// admin `/api/trades` 无玩家上下文，只显示此全局项）、`demand`（初值见规格表，
/// 成功交易不改、补货时按 wiki 公式更新）。P130 起逐人声望折价不入此结构：
/// 它按 (村民, 玩家身份) 独立存 `trade_reputations` 表，结算/发包经
/// [`offer_for_with_reputation`] 把声望项叠加到此全局项之上。
#[derive(Debug, Clone, PartialEq)]
pub struct TradeUseState {
    pub uses: i32,
    pub stock: i32,
    pub special_price: i32,
    pub demand: i32,
}

impl TradeUseState {
    pub fn new(spec: &TradeSpec) -> Self {
        Self { uses: 0, stock: spec.stock, special_price: 0, demand: spec.demand }
    }
    pub fn exhausted(&self, spec: &TradeSpec) -> bool {
        self.uses >= spec.max_uses || self.stock <= 0
    }
    pub fn record_success(&mut self) {
        self.uses += 1;
        self.stock -= 1;
    }

    /// 落盘读回的防御钳制：旧库/损坏值不得撑出协议可表达范围
    /// （uses ≤ max_uses 是 MerchantOffer 解码硬约束）。
    pub fn sanitized_for_spec(&self, spec: &TradeSpec) -> Self {
        Self {
            uses: self.uses.clamp(0, spec.max_uses.max(0)),
            stock: self.stock.clamp(0, spec.stock.max(0)),
            special_price: self.special_price.clamp(-64, 64),
            demand: self.demand.clamp(DEMAND_MIN, DEMAND_MAX),
        }
    }

    /// 补货落子（只由全局 ticker 经 DropState 调用）：按 wiki Trading §Sale prices
    /// 更新 demand（`- 剩余可购 + 2 × 实际购买`，购买数为上次补货以来 uses，
    /// 因 uses 在此归零），再重置 uses/stock。全局 special_price 与逐人声望
    /// （P130 独立表）都不动：补货不洗声望。
    pub fn apply_restock(&mut self, spec: &TradeSpec) {
        let purchased = self.uses.clamp(0, spec.max_uses.max(0));
        let remaining = (spec.max_uses - purchased).max(0);
        self.demand = (self.demand - remaining + 2 * purchased).clamp(DEMAND_MIN, DEMAND_MAX);
        self.uses = 0;
        self.stock = spec.stock;
    }
}

/// P121 每村民补货元数据（随 `trade_states` 落盘；以全局 ticker tick 为唯一时钟）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TradeRestockMeta {
    pub last_restock_tick: Option<u64>,
    pub restocks_today: i32,
}

impl TradeRestockMeta {
    /// 当日 tick 是否在工作时段 [2000, 9000)（wiki Villager 日程 + Wikily，双源）。
    pub fn in_work_window(day_tick: i64) -> bool {
        let t = day_tick.rem_euclid(crate::world_time::TICKS_PER_DAY);
        (RESTOCK_WORK_START_TICK..RESTOCK_WORK_END_TICK).contains(&t)
    }

    /// 当前窗口有效补货次数：逾 `RESTOCK_RESET_TICKS`（10 分钟）未补货视为新窗口归零
    /// （RestocksToday 语义，见常量头）；tick 回退（饱和差 0）按未重置处理。
    pub fn effective_restocks(&self, now_tick: u64) -> i32 {
        match self.last_restock_tick {
            None => 0,
            Some(last) if now_tick.saturating_sub(last) >= RESTOCK_RESET_TICKS => 0,
            Some(_) => self.restocks_today.clamp(0, MAX_RESTOCKS_PER_WINDOW),
        }
    }

    /// 此刻（工作时段 + 次数未满 + 第二次冷却已过）是否允许补货。
    /// 「至少一条耗尽」由调用方先行判定（对应 vanilla needsRestock）。
    pub fn can_restock_at(&self, now_tick: u64, day_tick: i64) -> bool {
        if !Self::in_work_window(day_tick) {
            return false;
        }
        let count = self.effective_restocks(now_tick);
        if count >= MAX_RESTOCKS_PER_WINDOW {
            return false;
        }
        if count >= 1 {
            let elapsed = self
                .last_restock_tick
                .map(|last| now_tick.saturating_sub(last))
                .unwrap_or(u64::MAX);
            if elapsed < RESTOCK_SECOND_COOLDOWN_TICKS {
                return false;
            }
        }
        true
    }

    /// 登记一次补货（计数按有效窗口递增并封顶，时刻取全局 tick）。
    pub fn record_restock(&mut self, now_tick: u64) {
        self.restocks_today =
            (self.effective_restocks(now_tick) + 1).clamp(0, MAX_RESTOCKS_PER_WINDOW);
        self.last_restock_tick = Some(now_tick);
    }
}

/// P121 单村民交易快照（redb `trade_states` 表值；见 `store::p121` 编解码）。
#[derive(Debug, Clone, PartialEq)]
pub struct VillagerTradeSnapshot {
    /// 保存时刻的全局 ticker tick（恢复后仅作诊断/元数据锚点，补货冷却用
    /// meta.last_restock_tick 与新进程 tick 基线比较）。
    pub saved_tick: u64,
    pub last_restock_tick: Option<u64>,
    pub restocks_today: i32,
    /// 按规格表下标顺序的每条报价状态（长度 = 规格数；旧库缺键默认满库存）。
    pub offers: Vec<TradeUseState>,
}

/// demand 修正后的买 1 基准价（不含任何 special）：P121 口径
/// `floor(base × (1 + price_multiplier × max(0, demand)))`，非有限值饱和到 i32 上限。
/// 全局与逐人两条最终价路径共用此函数，保证同源。
fn demand_adjusted_base(spec: &TradeSpec, state: &TradeUseState) -> i32 {
    let demand = state.demand.max(0) as f32;
    let adjusted = (spec.cost_a.count as f32 * (1.0 + spec.price_multiplier * demand)).floor();
    if adjusted.is_finite() { adjusted as i32 } else { i32::MAX }
}

/// P121 最终价（仅买 1 受价格波动影响，wiki Trading 口径，**全局项口径**）：
///
/// `clamp(floor(base × (1 + price_multiplier × max(0, demand))) + special_price, 1, 64)`
///
/// 此函数只含全局落盘 `special_price`（恒 0），供无玩家上下文的全局视图
/// （admin `/api/trades`）与旧测试路径使用；正式逐人结算/发包走
/// [`effective_cost_a_count_with_reputation`]。结果有界钳制：不低于 1、不过 64，
/// 负 demand 不降价（`max(0, demand)`），负 special_price 也不会打穿下界。
pub fn effective_cost_a_count(spec: &TradeSpec, state: &TradeUseState) -> i32 {
    demand_adjusted_base(spec, state)
        .saturating_add(state.special_price)
        .clamp(TRADE_PRICE_MIN, TRADE_PRICE_MAX)
}

/// P130 最终价（逐人，正式 offers 预览与 `select_trade` 结算的**唯一**同源公式）：
///
/// `clamp(demand基准价 + 全局 special_price + special_for_reputation(rep), 1, 64)`
///
/// 声望项经 [`special_price_for_reputation`] 有界化（钳制 −10..=+10）后叠加；
/// 全局项现恒 0 时即纯声望项。客户端只有序号可发、没有价格可发，结算恒由
/// 本函数按服务端当前声望重算，旧预览价无法绕过。
pub fn effective_cost_a_count_with_reputation(
    spec: &TradeSpec,
    state: &TradeUseState,
    reputation: i32,
) -> i32 {
    demand_adjusted_base(spec, state)
        .saturating_add(state.special_price)
        .saturating_add(special_price_for_reputation(reputation))
        .clamp(TRADE_PRICE_MIN, TRADE_PRICE_MAX)
}

/// 把规格 + 可变状态渲染为协议 offers 条目（不改变规格；线格式与 P108 一致）。
/// P121：买 1 数量上线为最终价（见 [`effective_cost_a_count`]），`special_price`/
/// `demand` 取全局运行态；服务端结算必须按同一最终价扣款。
/// 逐人路径用 [`offer_for_with_reputation`]（本函数等价于声望 0）。
pub fn offer_for(spec: &TradeSpec, state: &TradeUseState) -> MerchantOffer {
    let mut cost_a = spec.cost_a.clone();
    cost_a.count = effective_cost_a_count(spec, state);
    MerchantOffer {
        cost_a,
        output: spec.output.clone(),
        cost_b: spec.cost_b.clone(),
        out_of_stock: state.exhausted(spec),
        uses: state.uses,
        max_uses: spec.max_uses,
        xp: spec.villager_xp,
        special_price: state.special_price,
        price_multiplier: spec.price_multiplier,
        demand: state.demand,
    }
}

/// P130：逐人 offers 条目（`merchant_offers` 线格式不变）。买 1 数量取
/// [`effective_cost_a_count_with_reputation`]，上线 `special_price` 为该玩家
/// 当前总项（全局落盘项 + 声望项；全局现恒 0 时即纯声望项）；
/// `demand`/uses/stock 仍是全局运行态，不因玩家而异。
pub fn offer_for_with_reputation(spec: &TradeSpec, state: &TradeUseState, reputation: i32) -> MerchantOffer {
    let mut offer = offer_for(spec, state);
    offer.cost_a.count = effective_cost_a_count_with_reputation(spec, state, reputation);
    offer.special_price = state
        .special_price
        .saturating_add(special_price_for_reputation(reputation));
    offer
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
/// 按规格基础价结算（兼容入口；实时交易走 [`apply_trade_with_price`]）。
pub fn apply_trade(inv: &mut PlayerInventory, spec: &TradeSpec) -> Result<(), TradeError> {
    apply_trade_with_price(inv, spec, spec.cost_a.count)
}

/// P121：按最终价 `price_a`（买 1）结算；买 2 数量与产物口径不变。
/// `price_a` 必须由调用方经 [`effective_cost_a_count`] 从同一运行态算得，
/// 与 `merchant_offers` 上线买 1 数量同源（防客户端显示与扣款不一致）。
pub fn apply_trade_with_price(
    inv: &mut PlayerInventory,
    spec: &TradeSpec,
    price_a: i32,
) -> Result<(), TradeError> {
    if price_a < TRADE_PRICE_MIN {
        return Err(TradeError::MissingCostA);
    }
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
    if available(inv, spec.cost_a.item_id) < price_a {
        return Err(TradeError::MissingCostA);
    }
    if let Some(b) = &spec.cost_b {
        if available(inv, b.item_id) < b.count {
            return Err(TradeError::MissingCostB);
        }
    }
    consume(inv, spec.cost_a.item_id, price_a);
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

    #[test]
    fn p121_initial_demand_is_minus_two_times_stock_and_price_clamps() {
        let specs = villager_trade_specs();
        for spec in &specs {
            assert_eq!(spec.demand, -2 * spec.stock, "initial demand = -2*stock (wiki Trading)");
            let st = TradeUseState::new(spec);
            assert_eq!(st.demand, spec.demand);
            assert_eq!(st.special_price, 0);
            // 负 demand 不降价：最终价 = 基础价。
            assert_eq!(effective_cost_a_count(spec, &st), spec.cost_a.count);
            assert_eq!(offer_for(spec, &st).cost_a.count, spec.cost_a.count);
        }
        // demand 驱动涨价：spec0 基础 4、multiplier 0.05；demand=20 → floor(4*2)=8。
        let spec = &specs[0];
        let mut st = TradeUseState::new(spec);
        st.demand = 0;
        assert_eq!(effective_cost_a_count(spec, &st), 4);
        st.demand = 5;
        assert_eq!(effective_cost_a_count(spec, &st), 5, "floor(4*(1+0.05*5))");
        st.demand = 20;
        assert_eq!(effective_cost_a_count(spec, &st), 8);
        assert_eq!(offer_for(spec, &st).cost_a.count, 8, "offer wire price follows demand");
        assert_eq!(offer_for(spec, &st).demand, 20);
        // 钳制：超高 demand 封顶 64（堆叠上限），负 special_price 不打穿 1，非负价不出现。
        st.demand = 100_000;
        assert_eq!(effective_cost_a_count(spec, &st), TRADE_PRICE_MAX);
        st.demand = 0;
        st.special_price = -64;
        assert_eq!(effective_cost_a_count(spec, &st), TRADE_PRICE_MIN);
        st.special_price = -1;
        assert!(effective_cost_a_count(spec, &st) >= 1);
    }

    #[test]
    fn p121_restock_updates_demand_and_resets_uses_stock() {
        let spec = villager_trade_specs().remove(0); // max_uses 12, stock 16, demand -32
        let mut st = TradeUseState::new(&spec);
        for _ in 0..12 {
            st.record_success();
        }
        assert!(st.exhausted(&spec));
        assert_eq!(st.demand, -32, "demand does not move on trade itself (updates at restock)");
        st.apply_restock(&spec);
        // demand = -32 - (12-12) + 2*12 = -8；uses/stock 复位。
        assert_eq!(st.demand, -8);
        assert_eq!((st.uses, st.stock), (0, spec.stock));
        assert!(!st.exhausted(&spec));
        // 未交易补货：demand 减剩余可购次数。
        let mut fresh = TradeUseState::new(&spec);
        fresh.apply_restock(&spec);
        assert_eq!(fresh.demand, -32 - 12);
        // 落盘防御钳制：越界值收回协议范围。
        let wild = TradeUseState { uses: 999, stock: -3, special_price: 999, demand: 999_999 };
        let clean = wild.sanitized_for_spec(&spec);
        assert_eq!((clean.uses, clean.stock), (spec.max_uses, 0));
        assert_eq!((clean.special_price, clean.demand), (64, DEMAND_MAX));
    }

    #[test]
    fn p121_restock_meta_window_cooldown_and_daily_limit() {
        // 工作时段 [2000, 9000)。
        assert!(TradeRestockMeta::in_work_window(2_000));
        assert!(TradeRestockMeta::in_work_window(8_999));
        assert!(!TradeRestockMeta::in_work_window(1_999));
        assert!(!TradeRestockMeta::in_work_window(9_000));
        assert!(!TradeRestockMeta::in_work_window(24_000 + 1_000), "wraps by day length");
        let mut meta = TradeRestockMeta::default();
        assert!(meta.can_restock_at(10_000, 3_000), "first restock in window");
        meta.record_restock(10_000);
        assert_eq!(meta.effective_restocks(10_000), 1);
        assert!(!meta.can_restock_at(10_000 + 100, 3_000), "second blocked during cooldown");
        let t2 = 10_000 + RESTOCK_SECOND_COOLDOWN_TICKS;
        assert!(meta.can_restock_at(t2, 3_000), "second allowed after 2400 ticks");
        meta.record_restock(t2);
        assert_eq!(meta.effective_restocks(t2), 2);
        assert!(!meta.can_restock_at(t2 + RESTOCK_SECOND_COOLDOWN_TICKS, 3_000), "daily cap 2");
        // 逾 10 分钟窗口重置（RestocksToday 语义）：次数归零，可再补。
        let t3 = t2 + RESTOCK_RESET_TICKS;
        assert_eq!(meta.effective_restocks(t3), 0);
        assert!(meta.can_restock_at(t3, 3_000));
        // 时段外永不放行（哪怕冷却已过）。
        assert!(!meta.can_restock_at(t3, 1_000));
    }

    #[test]
    fn p121_apply_trade_with_price_charges_effective_price_only() {
        let mut inv = PlayerInventory::new();
        inv.slots_hotbar_starter(); // 64 stone at 36
        let specs = villager_trade_specs();
        let st = TradeUseState::new(&specs[0]);
        let price = effective_cost_a_count(&specs[0], &st);
        assert_eq!(price, 4);
        apply_trade_with_price(&mut inv, &specs[0], price).unwrap();
        assert_eq!(inv.get(36), Some((mc_registry::item_id("minecraft:stone").unwrap() as i32, 60)));
        // 超出库存的最终价整笔失败、不扣款。
        assert_eq!(
            apply_trade_with_price(&mut inv, &specs[0], 61),
            Err(TradeError::MissingCostA)
        );
        assert_eq!(inv.get(36), Some((mc_registry::item_id("minecraft:stone").unwrap() as i32, 60)));
        assert_eq!(apply_trade_with_price(&mut inv, &specs[0], 0), Err(TradeError::MissingCostA));
    }

    /// P130 金例：spec0 基础价 4、demand 初值 −32（基准价=4）。
    /// 交易后 rep 每 +2：0→2→4→6，special 0→0→0→−1，下一次报价 4→3；
    /// 不同玩家（rep 10 vs 0）同村民价 2 vs 4；击杀 −20 后 special 转正涨价。
    #[test]
    fn p130_reputation_golden_prices_and_clamps() {
        let spec = villager_trade_specs().remove(0);
        let st = TradeUseState::new(&spec);
        assert_eq!(effective_cost_a_count_with_reputation(&spec, &st, 0), 4);
        assert_eq!(special_price_for_reputation(0), 0);
        // 连续 3 次成功交易（+2/次）：前两笔声望未跨除数门槛，第三笔后变便宜。
        let mut rep = 0;
        for expected_next_special in [0, 0, -1] {
            rep = apply_reputation_delta(rep, REPUTATION_TRADE_DELTA);
            assert_eq!(special_price_for_reputation(rep), expected_next_special);
        }
        assert_eq!(rep, 6);
        let offer = offer_for_with_reputation(&spec, &st, rep);
        assert_eq!(offer.cost_a.count, 3, "next quote cheaper after 3 trades");
        assert_eq!(offer.special_price, -1);
        assert_eq!(offer.demand, st.demand, "demand stays global, reputation does not touch it");
        // 不同玩家同一村民：rep=10 → special −2 → 价 2；rep=0 → 价 4。
        assert_eq!(effective_cost_a_count_with_reputation(&spec, &st, 10), 2);
        assert_eq!(offer_for_with_reputation(&spec, &st, 10).special_price, -2);
        assert_eq!(offer_for(&spec, &st).cost_a.count, 4, "global view ignores reputation");
        // 亲手击杀 −20：rep 6 → −14 → special +3 → 价 7；rep 0 → −20 → +4 → 价 8。
        assert_eq!(apply_reputation_delta(6, REPUTATION_KILL_DELTA), -14);
        assert_eq!(effective_cost_a_count_with_reputation(&spec, &st, -14), 7);
        assert_eq!(effective_cost_a_count_with_reputation(&spec, &st, -20), 8);
        // floor 语义（div_euclid）：负声望 −1..=−5 均为 +1，−6 起 +2。
        assert_eq!(special_price_for_reputation(-1), 1);
        assert_eq!(special_price_for_reputation(-5), 1);
        assert_eq!(special_price_for_reputation(-6), 2);
        assert_eq!(special_price_for_reputation(4), 0);
        assert_eq!(special_price_for_reputation(5), -1);
        // 饱和：声望区间与 special 区间双钳制，最终价再由 1..=64 兜底。
        assert_eq!(apply_reputation_delta(REPUTATION_MAX, REPUTATION_TRADE_DELTA), REPUTATION_MAX);
        assert_eq!(apply_reputation_delta(REPUTATION_MIN, REPUTATION_KILL_DELTA), REPUTATION_MIN);
        assert_eq!(special_price_for_reputation(100_000), REPUTATION_SPECIAL_MIN);
        assert_eq!(special_price_for_reputation(-100_000), REPUTATION_SPECIAL_MAX);
        assert_eq!(effective_cost_a_count_with_reputation(&spec, &st, REPUTATION_MAX), TRADE_PRICE_MIN);
        assert_eq!(effective_cost_a_count_with_reputation(&spec, &st, REPUTATION_MIN), 14);
        // 全局项非零时叠加（现行写入方恒 0，此路只保形状一致）。
        let mut with_global = TradeUseState::new(&spec);
        with_global.special_price = 2;
        assert_eq!(effective_cost_a_count_with_reputation(&spec, &with_global, 10), 4);
        assert_eq!(offer_for_with_reputation(&spec, &with_global, 10).special_price, 0);
    }
}
