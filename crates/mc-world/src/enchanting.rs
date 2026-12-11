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
//! **P113 口径**（在 P106 简化之上补全，仍与原版 EnchantmentMenu/
//! EnchantmentHelper 有偏差，逐条列明）：
//! - **书架 power**：[`bookshelf_power_with`] 按具名常量
//!   `BOOKSHELF_RING_RADIUS=2`、`BOOKSHELF_MIN_DY=0`、`BOOKSHELF_MAX_DY=1`
//!   （台面同层与上一层、`max(|dx|,|dz|)==2` 的一圈）计数 `minecraft:bookshelf`，
//!   间隙格（台与书架之间、半距位置）须为空气（`BOOKSHELF_REQUIRE_CLEAR_GAP`），
//!   上限 [`MAX_BOOKSHELF_POWER`]=15。**数据源边界**：仓库内 `data/777`
//!   只确认 bookshelf/enchanting_table 的 blockstate id（3835/11185，见单测 pin），
//!   P106 旧注释只确认「15 个 bookshelf」上限；**几何/间隙/贡献方块集合无法
//!   从仓库内双源确认**，故集中写成常量 + 纯函数，并注明真机校准点：真机
//!   需逐格核对（距离 1/2/3、dy -1/0/1/2、间隙有块、chiseled_bookshelf 与
//!   新 shelf 方块是否贡献）后才能声称与 vanilla 一致，本模块不声称已验。
//! - **3 槽候选**：[`candidates`] 按 `(seed, item_id, xp_level, lapis, slot)`
//!   确定性 hash 生成 3 行，`required_level` 由 power 驱动且严格递增
//!   （公式见 [`candidate_required_level`] 文档）；本服口径
//!   `lapis_cost = required_level`、`xp_cost = xp_for_level(required_level)`
//!   沿用 P106（非 vanilla 的每行 1/2/3 青金石，见候选等级条目）。
//! - **迁移口径**：旧 [`select`]/[`result_for`] 冻结为 P106 单选路径
//!   （power 隐含 0、无 slot 概念、level 即 required/lapis），逐字节兼容
//!   旧调用；新代码走 [`result_for_at_slot`]/[`best_affordable_outcome`]。
//!   GUI（mc-network）平滑升级：未发送选行按钮时预览/取走「最高可负担
//!   候选」（与旧「点结果槽即取」体验一致），发送选行后按所选行结算。
//! - **protection 真效果**：[`reduced_damage`] 按总保护等级对
//!   `MobAttack`/`Fall`/`Generic` 伤害做 EPF 减伤（上限 80%），接线点见
//!   mc-network 的敌对命中与坠落入口（`Starvation`/`Magic` 不吃保护）。
//! - **unbreaking 真效果**：[`unbreaking_spares_damage`] 按等级以
//!   `1/(level+1)` 的消耗概率做确定性判定（种子由调用方给固定/逐次
//!   nonce），接 P105 工具耐久消耗路径（见 `tool_durability`）。
//! - fortune/silk_touch 驱动 [`crate::tools::drops_for_block_with_tool`]。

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

/// `minecraft:bookshelf` 的唯一 blockstate（data/777/full/blocks.json：
/// bookshelf id 221、default_state 3835、states 仅 1 条；单测 pin）。
pub const BOOKSHELF_BLOCK_ID: u16 =
    crate::registry_id(mc_registry::BLOCKS, "minecraft:bookshelf") as u16;
/// 书架圈半径：只计水平切比雪夫距离（`max(|dx|,|dz|)`）恰等于此值的格子。
/// 真机校准点：与 vanilla 的「距台 2 格」是否含角格、是否量欧氏/曼哈顿距离，
/// 须真机逐格核对（见模块头数据源边界）。
pub const BOOKSHELF_RING_RADIUS: i32 = 2;
/// 书架圈的竖直范围（含端点）：台面同层（dy=0）与上一层（dy=1），共 2 层。
/// 真机校准点：dy 是否含台下层（-1）在内须真机核对。
pub const BOOKSHELF_MIN_DY: i32 = 0;
pub const BOOKSHELF_MAX_DY: i32 = 1;
/// 台与书架之间的半距格（偏移除以 2 向零取整处）须为空气书架才计数。
/// 真机校准点：间隙规则本身（有块/空气、是否只查同层）未经仓库双源确认。
pub const BOOKSHELF_REQUIRE_CLEAR_GAP: bool = true;
/// 书架 power 上限（P106 旧注释「周围 15 个 bookshelf」与本常量同源）。
pub const MAX_BOOKSHELF_POWER: i32 = 15;
/// 经典 3 行候选的行数。
pub const CANDIDATE_SLOTS: usize = 3;

/// P118 ContainerData 属性总数（S2C 0x13 `container_set_data`，menu=13）。
///
/// 双源（26.3）：wiki Java Edition protocol「Set Container Property」
/// Enchantment Table 表（属性 0–9）与 26.3 反编译 `EnchantmentMenu`
/// 构造器 `addDataSlot` 顺序（costs[0..3]、enchantmentSeed、
/// enchantClue[0..3]、levelClue[0..3]）逐项一致，共 10 个，
/// 不是「3 行等级 + 种子」的 4 个。
pub const CONTAINER_DATA_COUNT: usize = 10;
/// 属性 0/1/2：三行所需玩家等级（costs，上→下）。
pub const DATA_PROP_COST_BASE: usize = 0;
/// 属性 3：enchantment seed（线格式为 Short，int 种子截断低 16 位；
/// 客户端仅用它初始化 SGA 附魔名伪字，见 `EnchantmentNames.initSeed`）。
pub const DATA_PROP_SEED: usize = 3;
/// 属性 4/5/6：三行 hover 显示的附魔 holder id（enchantClue，无则 -1）。
pub const DATA_PROP_CLUE_BASE: usize = 4;
/// 属性 7/8/9：三行 hover 显示的附魔等级（levelClue，无则 -1）。
pub const DATA_PROP_LEVEL_BASE: usize = 7;

/// 该 blockstate 是否为普通书架（贡献 power）。
/// 现只认 `minecraft:bookshelf`；chiseled_bookshelf 等贡献与否是真机校准点，
/// 确认前不计数（其多状态区间见 `mc_registry::BLOCK_STATES`）。
pub fn is_bookshelf_block(state: u16) -> bool {
    state == BOOKSHELF_BLOCK_ID
}

/// 书架计数纯函数：枚举 `BOOKSHELF_RING_RADIUS` 一圈 ×
/// `BOOKSHELF_MIN_DY..=BOOKSHELF_MAX_DY` 两层的格子，
/// `block_at(x,y,z)` 返回 blockstate id。间隙规则见常量文档。
/// 结果钳制到 `0..=MAX_BOOKSHELF_POWER`。
pub fn bookshelf_power_with<F>(table: (i32, i32, i32), block_at: F) -> i32
where
    F: Fn(i32, i32, i32) -> u16,
{
    let (tx, ty, tz) = table;
    let mut count = 0i32;
    for dy in BOOKSHELF_MIN_DY..=BOOKSHELF_MAX_DY {
        for dx in -BOOKSHELF_RING_RADIUS..=BOOKSHELF_RING_RADIUS {
            for dz in -BOOKSHELF_RING_RADIUS..=BOOKSHELF_RING_RADIUS {
                if dx.abs().max(dz.abs()) != BOOKSHELF_RING_RADIUS {
                    continue;
                }
                let (x, y, z) = (tx + dx, ty + dy, tz + dz);
                if !is_bookshelf_block(block_at(x, y, z)) {
                    continue;
                }
                if BOOKSHELF_REQUIRE_CLEAR_GAP {
                    let gap = block_at(tx + dx / 2, ty + dy, tz + dz / 2);
                    if gap != crate::AIR_BLOCK_ID {
                        continue;
                    }
                }
                count += 1;
            }
        }
    }
    count.clamp(0, MAX_BOOKSHELF_POWER)
}

/// 在真实世界里数附魔台 `(x,y,z)` 周围的书架 power。
pub fn bookshelf_power_at(world: &crate::MutableWorld, x: i32, y: i32, z: i32) -> i32 {
    bookshelf_power_with((x, y, z), |bx, by, bz| world.get(bx, by, bz))
}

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
    /// 经 [`reduced_damage`] 在敌对/坠落伤害入口真实减伤（P113）。
    Protection,
    /// 经 [`unbreaking_spares_damage`] 在工具耐久消耗路径真实省耐久（P113）。
    Unbreaking,
}

#[derive(Debug, Clone, Copy)]
pub struct EnchantDef {
    pub holder: i32,
    pub name: &'static str,
    pub max_level: i32,
    pub kind: EnchantKind,
    /// 是否真影响玩法（P113 起四条均有真实效果，见各变体文档）。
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
        gameplay: true,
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
        gameplay: true,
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

/// 【legacy·冻结】P106 单选：确定性选 1 条附魔 + 等级（power 隐含 0，
/// 无 slot 概念，level 即 required/lapis）。新代码请用 [`candidate_at_slot`]；
/// 本函数逐字节保留仅为旧调用/旧单测兼容（迁移口径见模块头）。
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

// ---------------------------------------------------------------------------
// P113：3 槽候选（power 驱动、严格递增、确定性）
// ---------------------------------------------------------------------------

/// 槽位混合盐（slot 进 hash，与 legacy 的 `SELECT_SALT` 分开避免串扰）。
const SLOT_SALT: i64 = 0x5103_5e17;
/// 附魔条目选择盐（与等级 roll 分开，固定种子下可 pin）。
const DEF_SALT: i64 = 0xdef0_0001;
/// 附魔等级 roll 盐。
const LEVEL_SALT: i64 = 0x1e9e_0002;

/// 一行候选（纯数据，不含结果栈；钱数口径见模块头）。
#[derive(Debug, Clone, Copy)]
pub struct EnchantCandidate {
    /// 行号 0/1/2（GUI 选行按钮即此值）。
    pub slot: usize,
    pub def: &'static EnchantDef,
    /// 写入组件的附魔等级（`1..=def.max_level`，且不超过 `required_level`）。
    pub level: i32,
    /// 本行要求的玩家等级（power 驱动、随 slot 严格递增）。
    pub required_level: i32,
    /// 青金石消耗（本服口径 = `required_level`，沿用 P106）。
    pub lapis_cost: i32,
    /// 经验消耗（`xp_for_level(required_level)` 总经验起点扣）。
    pub xp_cost: i32,
}

impl EnchantCandidate {
    /// 玩家等级与青金石是否足够本行。
    pub fn affordable(&self, player_level: i32, lapis: i32) -> bool {
        player_level >= self.required_level && lapis >= self.lapis_cost
    }
}

/// 候选所需等级的纯公式（power 驱动且严格递增）：
///
/// - `p = clamp(power, 0, 15)`
/// - 第 0 行基数：`1 + h0 % (1 + p/2)`（p=0 恒 1；p=15 取 1..=8）
/// - 第 s≥1 行增量：`1 + hs % (1 + p/3)` 累加（p=0 恒 +1；p=15 取 1..=6）
///
/// `hs = hash_pos(seed ^ SLOT_SALT ^ (s * 0x9e37) ^ p, item, xp_level, lapis)`，
/// 即确定性键含 `(seed, item_id, xp_level, lapis, slot)` 与 power。
/// 于是 p=0 时恰为 `[1, 2, 3]`；p=15 时第 2 行最高 8+6+6=20。
/// 这是本服简化公式（非 vanilla 逐行公式），分布须真机校准后才可声称一致。
pub fn candidate_required_level(
    power: i32,
    slot: usize,
    seed: i64,
    item_id: i32,
    player_level: i32,
    lapis: i32,
) -> i32 {
    let p = power.clamp(0, MAX_BOOKSHELF_POWER);
    let h = |s: usize| -> u64 {
        crate::drops::hash_pos(
            seed ^ SLOT_SALT ^ (s as i64).wrapping_mul(0x9e37) ^ p as i64,
            item_id,
            player_level,
            lapis,
        )
    };
    let mut level = 1 + (h(0) % (1 + (p / 2) as u64)) as i32;
    let inc_span = 1 + (p / 3) as u64;
    for s in 1..=slot.min(CANDIDATE_SLOTS - 1) {
        level += 1 + (h(s) % inc_span) as i32;
    }
    level
}

/// 生成某一行的候选（无可附魔条目或 `slot>=3` 时 `None`）。
/// 本函数只给候选本身，不做可负担裁剪——可负担性见
/// [`EnchantCandidate::affordable`]，供 GUI 灰显/禁止选择用。
pub fn candidate_at_slot(
    item_id: i32,
    seed: i64,
    player_level: i32,
    lapis: i32,
    power: i32,
    slot: usize,
) -> Option<EnchantCandidate> {
    if slot >= CANDIDATE_SLOTS {
        return None;
    }
    let list = eligible(item_id);
    if list.is_empty() {
        return None;
    }
    let required_level =
        candidate_required_level(power, slot, seed, item_id, player_level, lapis);
    let dh = crate::drops::hash_pos(
        seed ^ DEF_SALT ^ (slot as i64).wrapping_mul(0x9e37),
        item_id,
        player_level,
        lapis,
    );
    let def = list[(dh as usize) % list.len()];
    let lh = crate::drops::hash_pos(
        seed ^ LEVEL_SALT ^ (slot as i64).wrapping_mul(0x85eb),
        item_id,
        player_level,
        lapis,
    );
    let level = (1 + (lh % def.max_level as u64) as i32).min(required_level).max(1);
    Some(EnchantCandidate {
        slot,
        def,
        level,
        required_level,
        lapis_cost: required_level,
        xp_cost: crate::xp::xp_for_level(required_level),
    })
}

/// 全部 3 行候选（物品不可附魔时全 `None`）。
pub fn candidates(
    item_id: i32,
    seed: i64,
    player_level: i32,
    lapis: i32,
    power: i32,
) -> [Option<EnchantCandidate>; CANDIDATE_SLOTS] {
    [
        candidate_at_slot(item_id, seed, player_level, lapis, power, 0),
        candidate_at_slot(item_id, seed, player_level, lapis, power, 1),
        candidate_at_slot(item_id, seed, player_level, lapis, power, 2),
    ]
}

/// 最高的可负担行（GUI 未选行时的默认预览/取走口径，平滑承接旧单选）。
pub fn best_affordable_candidate(
    item_id: i32,
    seed: i64,
    player_level: i32,
    lapis: i32,
    power: i32,
) -> Option<EnchantCandidate> {
    candidates(item_id, seed, player_level, lapis, power)
        .into_iter()
        .flatten()
        .rev()
        .find(|c| c.affordable(player_level, lapis))
}

/// 结果栈 + 消耗。
/// `level` 是写入组件的附魔等级；`required_level`/`slot`/`power` 为 P113
/// 新增字段（legacy [`result_for`] 填 `required_level=level, slot=0, power=0`
/// 以保持旧口径）。经验按 `xp_for_level(required_level)`；青金石按本行口径。
#[derive(Debug, Clone)]
pub struct EnchantOutcome {
    pub stack: StackWithComponents,
    pub def: &'static EnchantDef,
    pub level: i32,
    pub required_level: i32,
    /// 候选行号（legacy 路径恒 0）。
    pub slot: usize,
    /// 生成时的书架 power（legacy 路径恒 0）。
    pub power: i32,
    pub xp_cost: i32,
    pub lapis_cost: i32,
}

fn outcome_for_candidate(
    input: &StackWithComponents,
    cand: &EnchantCandidate,
    power: i32,
) -> EnchantOutcome {
    let mut stack = input.clone();
    stack.count = 1;
    write_enchantment(&mut stack, cand.def.holder, cand.level);
    EnchantOutcome {
        stack,
        def: cand.def,
        level: cand.level,
        required_level: cand.required_level,
        slot: cand.slot,
        power: power.clamp(0, MAX_BOOKSHELF_POWER),
        xp_cost: cand.xp_cost,
        lapis_cost: cand.lapis_cost,
    }
}

/// 指定行结果（不可负担时 `None`；不改变输入）。
pub fn result_for_at_slot(
    input: &StackWithComponents,
    lapis: i32,
    player_level: i32,
    seed: i64,
    power: i32,
    slot: usize,
) -> Option<EnchantOutcome> {
    if input.count < 1 || input.item_id <= 0 {
        return None;
    }
    let cand = candidate_at_slot(input.item_id, seed, player_level, lapis, power, slot)?;
    if !cand.affordable(player_level, lapis) {
        return None;
    }
    Some(outcome_for_candidate(input, &cand, power))
}

/// P118：算附魔菜单（menu=13）10 个 ContainerData 属性的当前值（纯函数，
/// 线格式 ShortBE 的值域；编码复用 mc-protocol `SetContainerData` 0x13）。
///
/// 语义与 vanilla `EnchantmentMenu.slotsChanged` 对齐到本服候选口径：
/// - 无输入/不可附魔：costs=0、clue/level=-1（种子属性仍发，vanilla
///   种子 DataSlot 在构造时即登记，与输入无关）。
/// - 有候选：cost = 该行 `required_level`（P113 公式不动）；若
///   `cost < 行号+1` 按 vanilla 归零（本服 required 恒 ≥ 行号+1，
///   该分支只作口径对齐），cost>0 时 clue=holder id、level=候选等级。
/// - 种子属性 = `seed` 截断低 16 位（与炉子等同包的 Short 值一致）；
///   本服候选由 world seed 哈希驱动，故发该截断值。
/// 不可负担（等级/青金石不足）不影响这 10 个值：costs/clue 仍照发，
/// 灰显由客户端按 vanilla 规则（xp < cost 或 lapis < 行号+1）自理，
/// 服务端仍以结果槽预览空/取走无操作为权威兜底（见 mc-network 接线）。
pub fn container_data_values(
    input: Option<&StackWithComponents>,
    lapis: i32,
    player_level: i32,
    seed: i64,
    power: i32,
) -> [i16; CONTAINER_DATA_COUNT] {
    let mut v = [0i16; CONTAINER_DATA_COUNT];
    v[DATA_PROP_SEED] = seed as i16;
    for i in DATA_PROP_CLUE_BASE..CONTAINER_DATA_COUNT {
        v[i] = -1;
    }
    let Some(input) = input else { return v };
    if input.count < 1 || input.item_id <= 0 {
        return v;
    }
    for (slot, cand) in candidates(input.item_id, seed, player_level, lapis, power)
        .iter()
        .enumerate()
    {
        let Some(c) = cand else { continue };
        let mut cost = c.required_level;
        if cost < slot as i32 + 1 {
            cost = 0;
        }
        v[DATA_PROP_COST_BASE + slot] = cost.clamp(0, i16::MAX as i32) as i16;
        if cost > 0 {
            v[DATA_PROP_CLUE_BASE + slot] = c.def.holder.clamp(-1, i16::MAX as i32) as i16;
            v[DATA_PROP_LEVEL_BASE + slot] = c.level.clamp(0, i16::MAX as i32) as i16;
        }
    }
    v
}

/// 最高可负担行结果（GUI 默认口径；不可负担任何行时 `None`）。
pub fn best_affordable_outcome(
    input: &StackWithComponents,
    lapis: i32,
    player_level: i32,
    seed: i64,
    power: i32,
) -> Option<EnchantOutcome> {
    if input.count < 1 || input.item_id <= 0 {
        return None;
    }
    let cand = best_affordable_candidate(input.item_id, seed, player_level, lapis, power)?;
    Some(outcome_for_candidate(input, &cand, power))
}

// ---------------------------------------------------------------------------
// P113：protection 减伤纯函数
// ---------------------------------------------------------------------------

/// 伤害类型（决定保护附魔是否生效；本服伤害来源由此分流）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DamageKind {
    /// 敌对生物攻击（P109）。
    MobAttack,
    /// 坠落（P40：超过 3 格部分）。
    Fall,
    /// 其它可吃保护的通用伤害（预留入口）。
    Generic,
    /// 饿死（不吃保护；结算走 `starve_damage` 独立路径）。
    Starvation,
    /// 药水瞬伤等魔法伤害（不吃本服保护；结算走药水路径）。
    Magic,
}

impl DamageKind {
    /// 本服口径：保护附魔只对这三类生效（Starvation/Magic 明确不生效）。
    pub fn protection_applies(self) -> bool {
        matches!(self, DamageKind::MobAttack | DamageKind::Fall | DamageKind::Generic)
    }
}

/// 每级保护的 EPF（有效保护点）。vanilla 量级：Protection 每级 1 点。
pub const PROTECTION_EPF_PER_LEVEL: f32 = 1.0;
/// EPF 上限钳制（对应 80% 减伤上限）。
pub const PROTECTION_EPF_CAP: f32 = 20.0;
/// 每点 EPF 的伤害减免比例（4% × 20 = 80% 封顶）。
pub const PROTECTION_REDUCTION_PER_EPF: f32 = 0.04;
/// 单件盔甲保护等级上限（取 `protection` 的 max_level=4）。
pub const PROTECTION_MAX_LEVEL_PER_PIECE: i32 = 4;

/// 某栈上 `holder` 附魔的有效等级（同 holder 取最大、钳到 `max_level`）。
/// 组件解析走协议 Slot 口径（含 Raw），与工具判定同路。
pub fn enchantment_level_in_stack(stack: &StackWithComponents, holder: i32, max_level: i32) -> i32 {
    stack
        .enchantments()
        .unwrap_or_default()
        .into_iter()
        .filter(|(id, _)| *id == holder)
        .map(|(_, lv)| lv.clamp(0, max_level))
        .max()
        .unwrap_or(0)
}

/// 组件表版 [`enchantment_level_in_stack`]（伤害/耐久入口手里只有组件时用）。
pub fn enchantment_level_in_components(
    components: &[ComponentEntry],
    holder: i32,
    max_level: i32,
) -> i32 {
    let slot = Slot {
        components: components.to_vec(),
        removed: Vec::new(),
        count: 1,
        item_id: 0,
        potion: None,
    };
    slot.enchantments()
        .unwrap_or_default()
        .into_iter()
        .filter(|(id, _)| *id == holder)
        .map(|(_, lv)| lv.clamp(0, max_level))
        .max()
        .unwrap_or(0)
}

/// 已装备盔甲栈集合的总保护等级（每件钳 0..=4 后求和；
/// 调用方须只传已装备件，未装备不应计入）。
pub fn total_protection_level<'a>(stacks: impl IntoIterator<Item = &'a StackWithComponents>) -> i32 {
    stacks
        .into_iter()
        .map(|s| enchantment_level_in_stack(s, PROTECTION_HOLDER, PROTECTION_MAX_LEVEL_PER_PIECE))
        .sum()
}

/// 总保护等级 + 伤害类型 → 减伤比例（`0.0..=0.8`，上限由 EPF_CAP 钳）。
/// 非法（负等级）按 0；不生效的伤害类型恒 0。
pub fn protection_damage_reduction(total_protection: i32, kind: DamageKind) -> f32 {
    if !kind.protection_applies() || total_protection <= 0 {
        return 0.0;
    }
    let epf = ((total_protection as f32) * PROTECTION_EPF_PER_LEVEL).min(PROTECTION_EPF_CAP);
    (epf * PROTECTION_REDUCTION_PER_EPF).clamp(0.0, 0.8)
}

/// 保护后的伤害：`raw * (1 - reduction)`。
/// `raw` 非有限或 ≤0 时结果为 0（防御损坏输入，绝不产出 NaN 伤害）。
pub fn reduced_damage(raw: f32, total_protection: i32, kind: DamageKind) -> f32 {
    if !raw.is_finite() || raw <= 0.0 {
        return 0.0;
    }
    let r = protection_damage_reduction(total_protection, kind);
    (raw * (1.0 - r)).max(0.0)
}

// ---------------------------------------------------------------------------
// P113：unbreaking 确定性概率判定纯函数
// ---------------------------------------------------------------------------

/// `unbreaking` 等级上限（取其 max_level=3）。
pub const UNBREAKING_MAX_LEVEL: i32 = 3;
/// unbreaking 判定盐（与选附魔盐分开，固定种子可 pin）。
const UNBREAKING_SALT: i64 = 0x554e_4252; // "UNBR"

/// 栈上 unbreaking 有效等级（钳 0..=3）。
pub fn unbreaking_level(stack: &StackWithComponents) -> i32 {
    enchantment_level_in_stack(stack, UNBREAKING_HOLDER, UNBREAKING_MAX_LEVEL)
}

/// 组件表版 unbreaking 等级。
pub fn unbreaking_level_from_components(components: &[ComponentEntry]) -> i32 {
    enchantment_level_in_components(components, UNBREAKING_HOLDER, UNBREAKING_MAX_LEVEL)
}

/// 这次耐久消耗是否被 unbreaking 省掉（确定性、固定种子可测）：
/// 消耗概率 = `1/(level+1)`（等级越高越可能保住耐久，平均耐久 ×(level+1)，
/// 与 vanilla unbreaking 的量级一致）；判定 =
/// `hash_pos(seed ^ UNBREAKING_SALT, level, 0, 0) % (level+1) != 0`。
/// `level<=0` 恒不省；`level` 钳到 3。生产路径须逐次给变化的 `seed`
/// （如世界 seed ⊕ 连接 ⊕ 全局 tick ⊕ 已损耐久），否则同一坏种子会永远
/// 省或永远耗；纯函数单测用固定种子 pin 分布。
pub fn unbreaking_spares_damage(level: i32, seed: i64) -> bool {
    let lv = level.clamp(0, UNBREAKING_MAX_LEVEL);
    if lv <= 0 {
        return false;
    }
    let h = crate::drops::hash_pos(seed ^ UNBREAKING_SALT, lv, 0, 0);
    h % (lv as u64 + 1) != 0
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

/// 【legacy·冻结】P106 单选结果（不改变输入；新代码走
/// [`result_for_at_slot`]/[`best_affordable_outcome`]）。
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
        required_level: level,
        slot: 0,
        power: 0,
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

    // --- P113: bookshelf power ---

    #[test]
    fn bookshelf_block_id_matches_777_full_table() {
        // data/777/full/blocks.json: bookshelf default_state_id=3835 (single state).
        assert_eq!(BOOKSHELF_BLOCK_ID, 3835);
        assert_eq!(ENCHANTING_TABLE_BLOCK_ID, 11185);
        assert!(is_bookshelf_block(BOOKSHELF_BLOCK_ID));
        assert!(!is_bookshelf_block(ENCHANTING_TABLE_BLOCK_ID));
        assert_eq!(MAX_BOOKSHELF_POWER, 15);
    }

    #[test]
    fn bookshelf_power_ring_height_gap_and_cap() {
        use std::collections::HashMap;
        let table = (10, 64, 10);
        let mut map: HashMap<(i32, i32, i32), u16> = HashMap::new();
        fn power_of(
            m: &HashMap<(i32, i32, i32), u16>,
            table: (i32, i32, i32),
        ) -> i32 {
            bookshelf_power_with(table, |x, y, z| {
                m.get(&(x, y, z)).copied().unwrap_or(crate::AIR_BLOCK_ID)
            })
        }
        // 空世界 power=0；距离 1 / 距离 3 / dy=-1 / dy=2 都不计。
        assert_eq!(power_of(&map, table), 0);
        for (dx, dy, dz) in [(1, 0, 0), (3, 0, 0), (2, -1, 0), (2, 2, 0), (0, 0, 3)] {
            map.insert((table.0 + dx, table.1 + dy, table.2 + dz), BOOKSHELF_BLOCK_ID);
            assert_eq!(
                power_of(&map, table),
                0,
                "dx={dx} dy={dy} dz={dz} must not count"
            );
            map.clear();
        }
        // 一圈位置（max==2，含角）× 两层（dy 0/1）= 32 格，全放书架且间隙空气 → 钳 15。
        for dy in BOOKSHELF_MIN_DY..=BOOKSHELF_MAX_DY {
            for dx in -2i32..=2 {
                for dz in -2i32..=2 {
                    if dx.abs().max(dz.abs()) == 2 {
                        map.insert(
                            (table.0 + dx, table.1 + dy, table.2 + dz),
                            BOOKSHELF_BLOCK_ID,
                        );
                    }
                }
            }
        }
        assert_eq!(power_of(&map, table), MAX_BOOKSHELF_POWER);
        // 间隙有块：第 (2,0,0) 书架的间隙 (1,0,0) 放石头 → 少计 1（16→15 仍钳，
        // 故先清掉其余只留两本对比）。
        map.clear();
        map.insert((12, 64, 10), BOOKSHELF_BLOCK_ID);
        assert_eq!(power_of(&map, table), 1, "clear gap counts");
        map.insert((11, 64, 10), crate::STONE_BLOCK_ID);
        assert_eq!(power_of(&map, table), 0, "blocked gap must not count");
        // 角格与边格都在圈上。
        map.clear();
        map.insert((8, 65, 8), BOOKSHELF_BLOCK_ID); // (-2,+1,-2) 角
        map.insert((10, 64, 12), BOOKSHELF_BLOCK_ID); // (0,0,+2) 边
        assert_eq!(power_of(&map, table), 2);
    }

    #[test]
    fn bookshelf_power_at_reads_mutable_world() {
        let world = crate::MutableWorld::new(777);
        let (x, y, z) = (100, 64, 100);
        world.set(x, y, z, ENCHANTING_TABLE_BLOCK_ID);
        assert_eq!(bookshelf_power_at(&world, x, y, z), 0);
        // 间隙格保持基底的可能非空气，故先把两层间隙清成空气再放书架。
        for dy in 0..=1 {
            for dx in -2i32..=2 {
                for dz in -2i32..=2 {
                    if dx.abs().max(dz.abs()) == 2 {
                        world.set(x + dx, y + dy, z + dz, BOOKSHELF_BLOCK_ID);
                    } else if dx.abs().max(dz.abs()) == 1 {
                        world.set(x + dx, y + dy, z + dz, crate::AIR_BLOCK_ID);
                    }
                }
            }
        }
        assert_eq!(bookshelf_power_at(&world, x, y, z), MAX_BOOKSHELF_POWER);
    }

    // --- P113: 3-slot candidates ---

    #[test]
    fn candidates_are_deterministic_increasing_and_power_driven() {
        let pick = PICKAXES[3].item_id;
        // power=0 恰 [1,2,3]（公式钉死），且与 key 无关。
        for seed in [0, 777, -5] {
            let cs = candidates(pick, seed, 10, 3, 0);
            let reqs: Vec<i32> = cs.iter().map(|c| c.unwrap().required_level).collect();
            assert_eq!(reqs, vec![1, 2, 3], "power0 seed={seed}");
        }
        // 任意 power 下严格递增、lapis 与 required 同值、xp 为其起点总经验。
        for power in [0, 1, 7, 15, 99] {
            let cs = candidates(pick, 777, 30, 64, power);
            let reqs: Vec<i32> = cs.iter().map(|c| c.unwrap().required_level).collect();
            assert!(reqs[0] < reqs[1] && reqs[1] < reqs[2], "power={power} reqs={reqs:?}");
            for c in cs.iter().map(|c| c.unwrap()) {
                assert_eq!(c.lapis_cost, c.required_level);
                assert_eq!(c.xp_cost, crate::xp::xp_for_level(c.required_level));
                assert!((1..=c.def.max_level).contains(&c.level), "enchant level in range");
                assert!(c.level <= c.required_level);
            }
        }
        // power 上界由公式给出：p=15 时第 0 行 ≤8、每步增量 ≤6，故第 2 行 ≤20。
        assert!(candidates(pick, 777, 30, 64, 15)[2].unwrap().required_level <= 20);
        assert_eq!(
            candidate_required_level(15, 2, 777, pick, 30, 64),
            candidates(pick, 777, 30, 64, 15)[2].unwrap().required_level
        );
        // 确定性：同 (seed,item,xp,lapis,slot,power) 必同；换 slot 必不同行语义。
        let a = candidate_at_slot(pick, 777, 10, 3, 0, 2).unwrap();
        let b = candidate_at_slot(pick, 777, 10, 3, 0, 2).unwrap();
        assert_eq!(
            (a.slot, a.def.holder, a.level, a.required_level),
            (b.slot, b.def.holder, b.level, b.required_level),
            "same key must be deterministic"
        );
        assert_eq!(a.slot, 2);
        assert!(candidate_at_slot(pick, 777, 10, 3, 0, 3).is_none(), "slot>=3 invalid");
        let book = crate::registry_id(mc_registry::ITEMS, "minecraft:book") as i32;
        assert!(candidates(book, 777, 10, 3, 0).iter().all(|c| c.is_none()));
        // power 钳制：>15 与 15 同结果，<0 与 0 同结果。
        assert_eq!(
            candidate_required_level(99, 2, 777, pick, 30, 64),
            candidate_required_level(15, 2, 777, pick, 30, 64)
        );
        assert_eq!(
            candidate_required_level(-3, 2, 777, pick, 30, 64),
            candidate_required_level(0, 2, 777, pick, 30, 64)
        );
    }

    #[test]
    fn result_at_slot_and_best_affordable_respect_costs() {
        let pick = PICKAXES[3].item_id;
        let input = StackWithComponents {
            item_id: pick,
            count: 1,
            potion: None,
            components: Vec::new(),
            removed: Vec::new(),
        };
        // power=0, lapis=3, xp=10 → 三行全可负担，最好的是第 2 行（required=3）。
        let best = best_affordable_outcome(&input, 3, 10, 777, 0).expect("affordable");
        assert_eq!((best.slot, best.required_level, best.lapis_cost), (2, 3, 3));
        assert_eq!(best.xp_cost, crate::xp::xp_for_level(3));
        assert_eq!(best.stack.to_protocol_slot().enchantments(), Some(vec![(best.def.holder, best.level)]));
        // lapis=1 → 只第 0 行可负担；取第 2 行必须 None（不静默降级）。
        let low = best_affordable_outcome(&input, 1, 10, 777, 0).unwrap();
        assert_eq!((low.slot, low.lapis_cost), (0, 1));
        assert!(result_for_at_slot(&input, 1, 10, 777, 0, 2).is_none());
        assert_eq!(result_for_at_slot(&input, 1, 10, 777, 0, 0).unwrap().slot, 0);
        // xp 不足同样拒绝高行：player=2 时第 2 行（required=3）不可取。
        assert!(result_for_at_slot(&input, 3, 2, 777, 0, 2).is_none());
        assert_eq!(best_affordable_outcome(&input, 3, 2, 777, 0).unwrap().slot, 1);
        // 输入未变（纯函数）。
        assert_eq!(input.count, 1);
        assert!(input.components.is_empty());
    }

    // --- P118: ContainerData 10 属性 ---

    #[test]
    fn container_data_empty_input_zeroes_costs_and_clues_but_keeps_seed() {
        let v = container_data_values(None, 0, 10, 777, 0);
        assert_eq!(v, [0, 0, 0, 777, -1, -1, -1, -1, -1, -1]);
        // 种子截断低 16 位（Short 线格式）。
        assert_eq!(container_data_values(None, 0, 0, 0x1234_5678, 0)[DATA_PROP_SEED], 0x5678);
        // 不可附魔输入（书）与空输入同口径。
        let book = crate::registry_id(mc_registry::ITEMS, "minecraft:book") as i32;
        let st = StackWithComponents {
            item_id: book,
            count: 1,
            potion: None,
            components: Vec::new(),
            removed: Vec::new(),
        };
        assert_eq!(container_data_values(Some(&st), 3, 10, 777, 0), v);
    }

    #[test]
    fn container_data_matches_candidates_at_power0_and_power15() {
        let pick = PICKAXES[3].item_id;
        let st = StackWithComponents {
            item_id: pick,
            count: 1,
            potion: None,
            components: Vec::new(),
            removed: Vec::new(),
        };
        for power in [0, 15] {
            let v = container_data_values(Some(&st), 64, 30, 777, power);
            let cs = candidates(pick, 777, 30, 64, power);
            for i in 0..3 {
                let c = cs[i].unwrap();
                assert_eq!(v[DATA_PROP_COST_BASE + i] as i32, c.required_level, "power={power} row={i}");
                assert_eq!(v[DATA_PROP_CLUE_BASE + i] as i32, c.def.holder, "power={power} row={i}");
                assert_eq!(v[DATA_PROP_LEVEL_BASE + i] as i32, c.level, "power={power} row={i}");
            }
        }
        // power=0 时 costs 恰 [1,2,3]。
        let v0 = container_data_values(Some(&st), 3, 10, 777, 0);
        assert_eq!(&v0[DATA_PROP_COST_BASE..DATA_PROP_COST_BASE + 3], &[1, 2, 3]);
    }

    #[test]
    fn container_data_present_even_when_unaffordable() {
        // 等级/青金石不足时 costs/clue 仍照发（灰显由客户端按 cost 与
        // lapis 槽自理）；服务端权威兜底是预览空，不在此裁剪。
        let pick = PICKAXES[3].item_id;
        let st = StackWithComponents {
            item_id: pick,
            count: 1,
            potion: None,
            components: Vec::new(),
            removed: Vec::new(),
        };
        let broke = container_data_values(Some(&st), 0, 0, 777, 0);
        let rich = container_data_values(Some(&st), 3, 10, 777, 0);
        assert_eq!(&broke[DATA_PROP_COST_BASE..DATA_PROP_COST_BASE + 3], &[1, 2, 3]);
        assert!(
            broke[DATA_PROP_CLUE_BASE..DATA_PROP_CLUE_BASE + 3]
                .iter()
                .all(|c| *c >= 0),
            "clues remain visible for hover even when unaffordable: {broke:?}"
        );
        // 10 属性恒定：种子属性不随输入/afford 变化（同 seed）。
        assert_eq!(broke[DATA_PROP_SEED], rich[DATA_PROP_SEED]);
        assert_eq!(CONTAINER_DATA_COUNT, 10);
    }

    // --- P113: protection ---

    #[test]
    fn protection_reduction_formula_and_clamps() {
        // 0 级不变；单件 IV(4 级) -16%；满套 16 级 -64%；超限钳到 80%。
        assert_eq!(reduced_damage(10.0, 0, DamageKind::MobAttack), 10.0);
        assert!((reduced_damage(10.0, 4, DamageKind::MobAttack) - 8.4).abs() < 1e-5);
        assert!((reduced_damage(10.0, 16, DamageKind::Fall) - 3.6).abs() < 1e-5);
        assert!((reduced_damage(10.0, 16, DamageKind::Generic) - 3.6).abs() < 1e-5);
        assert!((reduced_damage(10.0, 100, DamageKind::MobAttack) - 2.0).abs() < 1e-5, "EPF cap 20 = 80%");
        assert!((protection_damage_reduction(100, DamageKind::MobAttack) - 0.8).abs() < 1e-6);
        // Starvation/Magic 不吃保护。
        assert_eq!(reduced_damage(10.0, 16, DamageKind::Starvation), 10.0);
        assert_eq!(reduced_damage(10.0, 16, DamageKind::Magic), 10.0);
        // 防御：负等级当 0；非有限/非正伤害归 0；结果不为负、不超原值。
        assert_eq!(reduced_damage(10.0, -4, DamageKind::MobAttack), 10.0);
        assert_eq!(reduced_damage(f32::NAN, 16, DamageKind::MobAttack), 0.0);
        assert_eq!(reduced_damage(-1.0, 16, DamageKind::MobAttack), 0.0);
        for lv in -1..=40 {
            let v = reduced_damage(7.5, lv, DamageKind::Fall);
            assert!((0.0..=7.5).contains(&v), "lv={lv} v={v}");
        }
    }

    #[test]
    fn protection_level_sums_equipped_pieces_clamped_per_piece() {
        let mk = |holder: i32, lv: i32| {
            let mut s = StackWithComponents {
                item_id: 1,
                count: 1,
                potion: None,
                components: Vec::new(),
                removed: Vec::new(),
            };
            write_enchantment(&mut s, holder, lv);
            s
        };
        // 两件 IV + 一件 II + 无附魔件 = 10；单件超限（9）钳 4。
        let pieces = [
            mk(PROTECTION_HOLDER, 4),
            mk(PROTECTION_HOLDER, 4),
            mk(PROTECTION_HOLDER, 2),
            mk(FORTUNE_HOLDER, 3),
        ];
        assert_eq!(total_protection_level(pieces.iter()), 10);
        assert_eq!(total_protection_level([mk(PROTECTION_HOLDER, 9)].iter()), 4);
        assert_eq!(enchantment_level_in_stack(&pieces[3], PROTECTION_HOLDER, 4), 0);
        assert_eq!(unbreaking_level(&mk(UNBREAKING_HOLDER, 9)), 3, "unbreaking clamps to max 3");
        assert_eq!(unbreaking_level_from_components(&pieces[0].components), 0);
    }

    // --- P113: unbreaking ---

    #[test]
    fn unbreaking_probability_grows_with_level_fixed_seed() {
        // level 0 永不省；固定种子序列下分布近似 50%/66%/75%（容差放宽到 ±8%）。
        assert!(unbreaking_spares_damage(0, 42) == false);
        assert!(!unbreaking_spares_damage(0, 12345));
        // 同种子同结果（可测）。
        assert_eq!(unbreaking_spares_damage(3, 777), unbreaking_spares_damage(3, 777));
        for (lv, expect_pm10) in [(1, 500), (2, 667), (3, 750)] {
            let spared = (0..1000i64).filter(|s| unbreaking_spares_damage(lv, *s)).count() as i32;
            assert!(
                (spared - expect_pm10).abs() <= 80,
                "level={lv} spared={spared} want ~{expect_pm10}"
            );
        }
        // 等级钳制：>3 与 3 同判定逐种子一致。
        for s in [0, 1, 42, 777, 9999] {
            assert_eq!(unbreaking_spares_damage(9, s), unbreaking_spares_damage(3, s));
            assert_eq!(unbreaking_spares_damage(-2, s), false);
        }
    }
}
