//! redstone: P101 红石信号 MVP + P112 时序组件补全（纯逻辑 + MutableWorld 集成），只兼容 26.3/777。
//!
//! 信号模型（任务书口径，简化清单见末尾与模块尾注释）：
//! - 源：红石块恒 15；红石火把恒 15（lit 态），但被相邻非火把源/通电线关闭（见
//!   `evaluate` 的两阶段规则）；拉杆 powered 时 15（拉杆状态是落盘的原始方块状态）。
//! - 线：同一水平相邻/上坡（y+1）/下坡（y-1）的十字邻接传播；平地每格 -1、
//!   上坡额外 -1、下坡不衰减。无源线功率 0。
//! - 响应：红石灯 lit、门 open+powered、活塞 extended（推链见 `plan_piston_push`）。
//! - P112 时序（唯一 50ms ticker 的 tick 计数，见 `RedstoneTemporal`）：中继器
//!   背面输入→正面输出、延迟档 delay(1..=4) tick 后应用（队列保脉冲宽）、侧面
//!   中继器/比较器输出>0 时 locked 保持输出；比较器比较/减法（背面 vs 侧面 max，
//!   背面容器读 `container_signal`）；观察者检测正前方原始方块变化发 2 tick 脉冲；
//!   石头按钮 20 tick / 木头按钮 30 tick 脉冲后自动归零；火把 60 tick 窗口内翻转
//!   >8 次则 burnout 熄灭 160 tick 再恢复（口径常量见各 `*_TICKS`；比较器迭代
//!   求值至多 4 轮收敛、火把决策仍用无火把阶段一功率，防自振荡）。
//!   时序状态不落盘（与派生 overlay 同口径）：重启后由原始 override 重注册，
//!   中继器待发队列/按钮剩余脉冲/观察者参照从零起算（已按压按钮的原始
//!   powered=true 会在重算时重新武装一个完整脉冲，见同步规则）。
//!
//! 派生状态语义（本实现二选一结论：**内存派生 overlay，不落盘**）：
//! 线的 power/连接、灯 lit、门 open/powered、火把 lit、活塞 extended 都是从原始
//! override（源+本体）确定性派生的**可见态**。它们只存 `MutableWorld` 的内存
//! derived 缓存，`generate_chunk` 编码时叠加（断线重进/重发区块看到同一可见态）；
//! 存档（稀疏 override / redb journal）只写原始方块。重启后 derived 为空，
//! `recompute_redstone_all` 按原始 override 重算得到同一派生（单测证明）。
//! 拉杆 powered、方块本体仍是原始状态，天然落盘；`MutableWorld::get` 返回原始态，
//! `visible_block` 返回派生可见态（挖掘掉落按原始态走，与既有非默认态掉落口径一致）。
//!
//! 不做（注释声明）：阳光传感器、漏斗、压力板（P112 边界）、藤蔓/线支撑校验、
//! 准连接、线连接的方向收尾（pair completion）、火把被自己所供线关闭的振荡
//! （两阶段规则主动排除；burnout 只计外部驱动翻转）、黏性活塞的粘连组拉动
//! （只拉正前方 1 格）、活塞头方块（extended 活塞前方格不放 piston_head，
//! 移动后的方块直接占位）、双箱合并读取（比较器按单格 27 槽会话读，见
//! `container_signal` 降级说明）、观察者检测「派生可见态变化」（只认原始态变化）。
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};

/// 方块坐标（与 `MutableWorld` 的 get/set 同口径）。
pub type Pos = (i32, i32, i32);

pub const MAX_SIGNAL: u8 = 15;
/// 单次重算的线网络上限（防 BFS 风暴；超限部分保留旧派生，下次编辑再算）。
pub const MAX_WIRE_CELLS: usize = 4096;
/// 活塞最大推动链长（原版 12）。
pub const MAX_PISTON_PUSH: usize = 12;

// ---------------------------------------------------------------------------
// blockstate 常量：全部经 mc-registry 生成表（BLOCKS/BLOCK_STATES）编译期查表，
// 不手写数字；单测断言实测值防数据漂移。状态索引公式的依据是
// `data/777/full/blocks.json` 的 properties 列表顺序（生成顺序）+ `properties.json`
// 的值域顺序（布尔为 [true, false]；枚举按表内顺序），并由 default_state_id 反推校验：
// - wire：order=[east,north,power,south,west]，值域 up=0/side=1/none=2、power 0..=15，
//   权重 432/144/9/3/1；默认 (none,none,0,none,none) → 偏移 1160 = 6727-5567 ✓
// - lever：order=[face,facing,powered]，权重 8/4/1；默认 face=wall(1)/north(0)/false(1) → 9 ✓
//   （26.3 LeverBlock 默认 FACE=WALL，见 jar 反编译）
// - door：order=[facing,half,hinge,open,powered]，权重 16/8/4/2/1；默认 north/lower/
//   left/false/false → 8+2+1=11 ✓
// - piston：order=[extended,facing]，权重 6/1；默认 false(1)/north(0) → 6 ✓
// ---------------------------------------------------------------------------

/// 红石块（单态，恒 15）。
pub const REDSTONE_BLOCK_ID: u16 =
    crate::registry_id(mc_registry::BLOCKS, "minecraft:redstone_block") as u16;
/// 红石线区间起点（east=up,north=up,power=0,south=up,west=up）。
pub const REDSTONE_WIRE_FIRST_ID: u16 =
    crate::state_index_id(mc_registry::BLOCK_STATES, "minecraft:redstone_wire", 0);
/// 红石线默认态（全 none / power=0），手持红石粉放置的原始态。
pub const REDSTONE_WIRE_DEFAULT_ID: u16 =
    crate::registry_id(mc_registry::BLOCKS, "minecraft:redstone_wire") as u16;
/// 线状态数：连接 3⁴ × power 16。
pub const REDSTONE_WIRE_STATE_COUNT: u16 = 1296;
/// 红石火把：索引 0=lit（点亮，默认态），1=熄灭。
pub const REDSTONE_TORCH_ON_ID: u16 =
    crate::state_index_id(mc_registry::BLOCK_STATES, "minecraft:redstone_torch", 0);
pub const REDSTONE_TORCH_OFF_ID: u16 =
    crate::state_index_id(mc_registry::BLOCK_STATES, "minecraft:redstone_torch", 1);
/// 红石灯：索引 0=lit（亮，luminance 15），默认态索引 1=unlit。
pub const REDSTONE_LAMP_LIT_ID: u16 =
    crate::state_index_id(mc_registry::BLOCK_STATES, "minecraft:redstone_lamp", 0);
pub const REDSTONE_LAMP_UNLIT_ID: u16 =
    crate::registry_id(mc_registry::BLOCKS, "minecraft:redstone_lamp") as u16;
/// 拉杆区间起点（face=floor,facing=north,powered=true）。
pub const LEVER_FIRST_ID: u16 =
    crate::state_index_id(mc_registry::BLOCK_STATES, "minecraft:lever", 0);
/// 拉杆默认态（face=wall,facing=north,powered=false）。
pub const LEVER_DEFAULT_ID: u16 = crate::registry_id(mc_registry::BLOCKS, "minecraft:lever") as u16;
pub const LEVER_STATE_COUNT: u16 = 24;
/// 活塞区间起点（extended=true,facing=north）；sticky 同构。
pub const PISTON_FIRST_ID: u16 =
    crate::state_index_id(mc_registry::BLOCK_STATES, "minecraft:piston", 0);
pub const PISTON_DEFAULT_ID: u16 =
    crate::registry_id(mc_registry::BLOCKS, "minecraft:piston") as u16;
pub const STICKY_PISTON_FIRST_ID: u16 =
    crate::state_index_id(mc_registry::BLOCK_STATES, "minecraft:sticky_piston", 0);
pub const PISTON_STATE_COUNT: u16 = 12;

// P112 状态位推导（依据 `data/777/full/blocks.json` 的 properties 列表顺序 +
// `data/777/properties.json` 的值域顺序；布尔 [true,false] 与 P101 同口径，
// 并用 default_state_id 反推校验）：
// - repeater：order=[delay,facing,locked,powered]，权重 16/4/2/1，64 态；
//   delay 1..=4（idx=delay-1）、facing 为 horizontal [north,south,west,east]；
//   默认 delay=1/north/false/false → 0+0+2+1=3，8707-8704 ✓
// - comparator：order=[facing,mode,powered]，权重 4/2/1，16 态；
//   facing horizontal、mode [compare,subtract]；默认 north/compare/false → 1 ✓
// - observer：order=[facing,powered]，权重 2/1，12 态；
//   facing [north,east,south,west,up,down]；默认反推 idx=2(south)/false → 5，
//   16838-16833 ✓（以表内值序为准，不按经验默认朝向猜）
// - button：order=[face,facing,powered]，权重 8/2/1，24 态；
//   face [floor,wall,ceiling]、facing horizontal；默认 wall/north/false → 9 ✓
// - 箱族容器：order=[facing,type,waterlogged] 4×3×2=24 态（比较器背面读取，
//   逐格按 27 槽信号，见 `container_signal` 降级口径）。

/// 中继器区间起点（delay=1,facing=north,locked=false,powered=false）。
pub const REPEATER_FIRST_ID: u16 =
    crate::state_index_id(mc_registry::BLOCK_STATES, "minecraft:repeater", 0);
pub const REPEATER_DEFAULT_ID: u16 =
    crate::registry_id(mc_registry::BLOCKS, "minecraft:repeater") as u16;
pub const REPEATER_STATE_COUNT: u16 = 64;
/// 比较器区间起点（facing=north,mode=compare,powered=false）。
pub const COMPARATOR_FIRST_ID: u16 =
    crate::state_index_id(mc_registry::BLOCK_STATES, "minecraft:comparator", 0);
pub const COMPARATOR_DEFAULT_ID: u16 =
    crate::registry_id(mc_registry::BLOCKS, "minecraft:comparator") as u16;
pub const COMPARATOR_STATE_COUNT: u16 = 16;
/// 观察者区间起点（facing=north,powered=true）；默认态见上推导（south/false）。
pub const OBSERVER_FIRST_ID: u16 =
    crate::state_index_id(mc_registry::BLOCK_STATES, "minecraft:observer", 0);
pub const OBSERVER_DEFAULT_ID: u16 =
    crate::registry_id(mc_registry::BLOCKS, "minecraft:observer") as u16;
pub const OBSERVER_STATE_COUNT: u16 = 12;
/// 石头按钮脉冲时长（tick）：原版石头按钮 20 tick（1s）。
pub const STONE_BUTTON_PULSE_TICKS: u64 = 20;
/// 木头按钮脉冲时长（tick）：原版木头按钮 30 tick（1.5s）。
pub const WOODEN_BUTTON_PULSE_TICKS: u64 = 30;
/// 观察者脉冲时长（tick）：原版观察者输出脉冲 2 tick。
pub const OBSERVER_PULSE_TICKS: u64 = 2;
/// 火把 burnout 口径：`TORCH_BURNOUT_WINDOW_TICKS` 窗口内翻转次数超过本值
/// （即第 9 次）触发，熄灭 `TORCH_BURNOUT_TICKS` 后恢复（原版 8 次/60/160）。
pub const TORCH_BURNOUT_TOGGLE_LIMIT: usize = 8;
pub const TORCH_BURNOUT_WINDOW_TICKS: u64 = 60;
pub const TORCH_BURNOUT_TICKS: u64 = 160;

/// 石头按钮名（`data/777/full/tags_item/stone_buttons.json` 的 values，逐字查表）。
pub const STONE_BUTTON_NAMES: [&str; 2] = [
    "minecraft:stone_button",
    "minecraft:polished_blackstone_button",
];
/// 木头按钮名（`data/777/full/tags_item/wooden_buttons.json` 的 values，逐字查表）。
pub const WOODEN_BUTTON_NAMES: [&str; 13] = [
    "minecraft:oak_button",
    "minecraft:spruce_button",
    "minecraft:birch_button",
    "minecraft:jungle_button",
    "minecraft:acacia_button",
    "minecraft:dark_oak_button",
    "minecraft:pale_oak_button",
    "minecraft:crimson_button",
    "minecraft:warped_button",
    "minecraft:mangrove_button",
    "minecraft:bamboo_button",
    "minecraft:cherry_button",
    "minecraft:poplar_button",
];

const fn button_first_id(name: &str) -> u16 {
    crate::state_index_id(mc_registry::BLOCK_STATES, name, 0)
}

/// 每种按钮 24 态区间起点（石头组顺序同 `STONE_BUTTON_NAMES`）。
pub const STONE_BUTTON_FIRST_IDS: [u16; 2] = [
    button_first_id(STONE_BUTTON_NAMES[0]),
    button_first_id(STONE_BUTTON_NAMES[1]),
];
/// 木头组区间起点（顺序同 `WOODEN_BUTTON_NAMES`）。
pub const WOODEN_BUTTON_FIRST_IDS: [u16; 13] = [
    button_first_id(WOODEN_BUTTON_NAMES[0]),
    button_first_id(WOODEN_BUTTON_NAMES[1]),
    button_first_id(WOODEN_BUTTON_NAMES[2]),
    button_first_id(WOODEN_BUTTON_NAMES[3]),
    button_first_id(WOODEN_BUTTON_NAMES[4]),
    button_first_id(WOODEN_BUTTON_NAMES[5]),
    button_first_id(WOODEN_BUTTON_NAMES[6]),
    button_first_id(WOODEN_BUTTON_NAMES[7]),
    button_first_id(WOODEN_BUTTON_NAMES[8]),
    button_first_id(WOODEN_BUTTON_NAMES[9]),
    button_first_id(WOODEN_BUTTON_NAMES[10]),
    button_first_id(WOODEN_BUTTON_NAMES[11]),
    button_first_id(WOODEN_BUTTON_NAMES[12]),
];
pub const BUTTON_STATE_COUNT: u16 = 24;

/// 箱族容器名（与 mc-world `drops::is_chest_block` 同族；每种 24 态，
///  比较器背面按格读取，末影箱的 per-player 语义不在内）。
pub const CONTAINER_CHEST_NAMES: [&str; 10] = [
    "minecraft:chest",
    "minecraft:trapped_chest",
    "minecraft:copper_chest",
    "minecraft:exposed_copper_chest",
    "minecraft:weathered_copper_chest",
    "minecraft:oxidized_copper_chest",
    "minecraft:waxed_copper_chest",
    "minecraft:waxed_exposed_copper_chest",
    "minecraft:waxed_weathered_copper_chest",
    "minecraft:waxed_oxidized_copper_chest",
];

const fn chest_first_id(name: &str) -> u16 {
    crate::state_index_id(mc_registry::BLOCK_STATES, name, 0)
}

/// 每种箱子 24 态区间起点（顺序与 `CONTAINER_CHEST_NAMES` 一致）。
pub const CONTAINER_CHEST_FIRST_IDS: [u16; 10] = [
    chest_first_id(CONTAINER_CHEST_NAMES[0]),
    chest_first_id(CONTAINER_CHEST_NAMES[1]),
    chest_first_id(CONTAINER_CHEST_NAMES[2]),
    chest_first_id(CONTAINER_CHEST_NAMES[3]),
    chest_first_id(CONTAINER_CHEST_NAMES[4]),
    chest_first_id(CONTAINER_CHEST_NAMES[5]),
    chest_first_id(CONTAINER_CHEST_NAMES[6]),
    chest_first_id(CONTAINER_CHEST_NAMES[7]),
    chest_first_id(CONTAINER_CHEST_NAMES[8]),
    chest_first_id(CONTAINER_CHEST_NAMES[9]),
];
pub const CONTAINER_CHEST_STATE_COUNT: u16 = 24;

/// 全部 `_door` 方块名（26.3 注册表内 22 种；每种 64 态，同一 open/powered 位权）。
pub const DOOR_NAMES: [&str; 22] = [
    "minecraft:iron_door",
    "minecraft:oak_door",
    "minecraft:spruce_door",
    "minecraft:birch_door",
    "minecraft:jungle_door",
    "minecraft:acacia_door",
    "minecraft:cherry_door",
    "minecraft:dark_oak_door",
    "minecraft:pale_oak_door",
    "minecraft:mangrove_door",
    "minecraft:poplar_door",
    "minecraft:bamboo_door",
    "minecraft:crimson_door",
    "minecraft:warped_door",
    "minecraft:copper_door",
    "minecraft:exposed_copper_door",
    "minecraft:weathered_copper_door",
    "minecraft:oxidized_copper_door",
    "minecraft:waxed_copper_door",
    "minecraft:waxed_exposed_copper_door",
    "minecraft:waxed_weathered_copper_door",
    "minecraft:waxed_oxidized_copper_door",
];

const fn door_first_id(name: &str) -> u16 {
    crate::state_index_id(mc_registry::BLOCK_STATES, name, 0)
}

/// 每种门 64 态区间起点（顺序与 `DOOR_NAMES` 一致）。
pub const DOOR_FIRST_IDS: [u16; 22] = [
    door_first_id(DOOR_NAMES[0]),
    door_first_id(DOOR_NAMES[1]),
    door_first_id(DOOR_NAMES[2]),
    door_first_id(DOOR_NAMES[3]),
    door_first_id(DOOR_NAMES[4]),
    door_first_id(DOOR_NAMES[5]),
    door_first_id(DOOR_NAMES[6]),
    door_first_id(DOOR_NAMES[7]),
    door_first_id(DOOR_NAMES[8]),
    door_first_id(DOOR_NAMES[9]),
    door_first_id(DOOR_NAMES[10]),
    door_first_id(DOOR_NAMES[11]),
    door_first_id(DOOR_NAMES[12]),
    door_first_id(DOOR_NAMES[13]),
    door_first_id(DOOR_NAMES[14]),
    door_first_id(DOOR_NAMES[15]),
    door_first_id(DOOR_NAMES[16]),
    door_first_id(DOOR_NAMES[17]),
    door_first_id(DOOR_NAMES[18]),
    door_first_id(DOOR_NAMES[19]),
    door_first_id(DOOR_NAMES[20]),
    door_first_id(DOOR_NAMES[21]),
];
pub const DOOR_STATE_COUNT: u16 = 64;

// ---------------------------------------------------------------------------
// 分类与状态位操作（纯函数，输入原始/可见 blockstate id）
// ---------------------------------------------------------------------------

fn in_range(id: u16, first: u16, count: u16) -> bool {
    id >= first && id < first + count
}

pub fn is_redstone_wire(id: u16) -> bool {
    in_range(id, REDSTONE_WIRE_FIRST_ID, REDSTONE_WIRE_STATE_COUNT)
}

/// 线连接值域（`properties.json` 的 redstone side 值序）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireSide {
    Up = 0,
    Side = 1,
    None = 2,
}

/// 线的 power 属性（0..=15）；非线返回 0。
pub fn wire_power(id: u16) -> u8 {
    if !is_redstone_wire(id) {
        return 0;
    }
    (((id - REDSTONE_WIRE_FIRST_ID) / 9) % 16) as u8
}

/// 由 (power, east, north, south, west) 组装线 blockstate（权重 432/144/9/3/1）。
pub fn wire_state(
    power: u8,
    east: WireSide,
    north: WireSide,
    south: WireSide,
    west: WireSide,
) -> u16 {
    REDSTONE_WIRE_FIRST_ID
        + (east as u16) * 432
        + (north as u16) * 144
        + (power.min(15) as u16) * 9
        + (south as u16) * 3
        + (west as u16)
}

pub fn is_redstone_block(id: u16) -> bool {
    id == REDSTONE_BLOCK_ID
}

pub fn is_redstone_torch(id: u16) -> bool {
    id == REDSTONE_TORCH_ON_ID || id == REDSTONE_TORCH_OFF_ID
}

pub fn torch_is_lit(id: u16) -> bool {
    id == REDSTONE_TORCH_ON_ID
}

pub fn is_lever(id: u16) -> bool {
    in_range(id, LEVER_FIRST_ID, LEVER_STATE_COUNT)
}

/// 拉杆 powered 位（末位权重 1，true 在前）：偶数索引为 powered。
pub fn lever_is_powered(id: u16) -> bool {
    is_lever(id) && (id - LEVER_FIRST_ID) % 2 == 0
}

pub fn lever_with_powered(id: u16, powered: bool) -> u16 {
    if !is_lever(id) {
        return id;
    }
    let idx = id - LEVER_FIRST_ID;
    // powered=true → 偶数位（true 在前），false → 奇数位（与默认 false=9 的奇偶一致）。
    LEVER_FIRST_ID + if powered { idx & !1 } else { idx | 1 }
}

pub fn lever_toggled(id: u16) -> u16 {
    if !is_lever(id) {
        return id;
    }
    LEVER_FIRST_ID + ((id - LEVER_FIRST_ID) ^ 1)
}

pub fn is_redstone_lamp(id: u16) -> bool {
    id == REDSTONE_LAMP_LIT_ID || id == REDSTONE_LAMP_UNLIT_ID
}

pub fn lamp_is_lit(id: u16) -> bool {
    id == REDSTONE_LAMP_LIT_ID
}

pub fn lamp_with_lit(lit: bool) -> u16 {
    if lit {
        REDSTONE_LAMP_LIT_ID
    } else {
        REDSTONE_LAMP_UNLIT_ID
    }
}

pub fn is_door(id: u16) -> bool {
    DOOR_FIRST_IDS
        .iter()
        .any(|&f| in_range(id, f, DOOR_STATE_COUNT))
}

/// 门 open 位（权重 2，true=0）：位为 0 表示 open。
pub fn door_is_open(id: u16) -> bool {
    is_door(id) && ((id - door_first_of(id)) >> 1) & 1 == 0
}

fn door_first_of(id: u16) -> u16 {
    DOOR_FIRST_IDS
        .iter()
        .copied()
        .find(|&f| in_range(id, f, DOOR_STATE_COUNT))
        .unwrap_or(id)
}

/// 门置通电态：powered 时 open+powered 两位清零（true 在前），断电时两位全置 1；
/// 其余属性（facing/half/hinge）原样保留。非门原样返回。
pub fn door_with_powered(id: u16, powered: bool) -> u16 {
    if !is_door(id) {
        return id;
    }
    let first = door_first_of(id);
    let idx = id - first;
    first + if powered { idx & !3 } else { idx | 3 }
}

pub fn is_piston(id: u16) -> bool {
    in_range(id, PISTON_FIRST_ID, PISTON_STATE_COUNT)
        || in_range(id, STICKY_PISTON_FIRST_ID, PISTON_STATE_COUNT)
}

pub fn piston_is_sticky(id: u16) -> bool {
    in_range(id, STICKY_PISTON_FIRST_ID, PISTON_STATE_COUNT)
}

/// 活塞 extended 位（首位权重 6，true 在前）：前 6 态为 extended。
pub fn piston_is_extended(id: u16) -> bool {
    if in_range(id, PISTON_FIRST_ID, PISTON_STATE_COUNT) {
        (id - PISTON_FIRST_ID) < 6
    } else if in_range(id, STICKY_PISTON_FIRST_ID, PISTON_STATE_COUNT) {
        (id - STICKY_PISTON_FIRST_ID) < 6
    } else {
        false
    }
}

pub fn piston_with_extended(id: u16, extended: bool) -> u16 {
    let first = if piston_is_sticky(id) {
        STICKY_PISTON_FIRST_ID
    } else if is_piston(id) {
        PISTON_FIRST_ID
    } else {
        return id;
    };
    let facing = (id - first) % 6;
    first + if extended { facing } else { 6 + facing }
}

/// 活塞 facing 索引（values=[north,east,south,west,up,down]）。
pub fn piston_facing_index(id: u16) -> u8 {
    if !is_piston(id) {
        return 0;
    }
    let first = if piston_is_sticky(id) {
        STICKY_PISTON_FIRST_ID
    } else {
        PISTON_FIRST_ID
    };
    ((id - first) % 6) as u8
}

/// facing 索引 → 单位向量（north=-z，与协议 face 口径一致）。
pub fn facing_vector(index: u8) -> Pos {
    match index % 6 {
        0 => (0, 0, -1), // north
        1 => (1, 0, 0),  // east
        2 => (0, 0, 1),  // south
        3 => (-1, 0, 0), // west
        4 => (0, 1, 0),  // up
        _ => (0, -1, 0), // down
    }
}

/// 水平朝向索引 → 单位向量。索引域是 `horizontal_facing` 的值序
/// [north,south,west,east]（`data/777/properties.json`，与可可代码同口径），
/// 不是六向 `facing_vector` 的域。
pub fn horizontal_facing_vector(index: u8) -> Pos {
    match index % 4 {
        0 => (0, 0, -1), // north
        1 => (0, 0, 1),  // south
        2 => (-1, 0, 0), // west
        _ => (1, 0, 0),  // east
    }
}

fn with_powered_bit(id: u16, first: u16, powered: bool) -> u16 {
    // powered 是末位属性（权重 1，true 的值序在前 → 偶数 idx）。
    let idx = id - first;
    first + if powered { idx & !1 } else { idx | 1 }
}

fn powered_bit(id: u16, first: u16) -> bool {
    (id - first) % 2 == 0
}

pub fn is_repeater(id: u16) -> bool {
    in_range(id, REPEATER_FIRST_ID, REPEATER_STATE_COUNT)
}

/// 中继器延迟档（1..=4）；非中继器返回 0（哨兵，调用方须先 `is_repeater`）。
pub fn repeater_delay(id: u16) -> u8 {
    if !is_repeater(id) {
        return 0;
    }
    (((id - REPEATER_FIRST_ID) / 16) + 1) as u8
}

/// 中继器水平朝向索引（0=north/1=south/2=west/3=east）；非中继器返回 0。
pub fn repeater_facing_index(id: u16) -> u8 {
    if !is_repeater(id) {
        return 0;
    }
    (((id - REPEATER_FIRST_ID) % 16) / 4) as u8
}

/// 中继器 locked 位（权重 2，true 在前 → 该位为 0）。
pub fn repeater_is_locked(id: u16) -> bool {
    is_repeater(id) && ((id - REPEATER_FIRST_ID) >> 1) & 1 == 0
}

pub fn repeater_is_powered(id: u16) -> bool {
    is_repeater(id) && powered_bit(id, REPEATER_FIRST_ID)
}

/// 中继器置输出/锁定态（delay/facing 保位；非中继器原样返回）。
pub fn repeater_with_state(id: u16, powered: bool, locked: bool) -> u16 {
    if !is_repeater(id) {
        return id;
    }
    let idx = id - REPEATER_FIRST_ID;
    REPEATER_FIRST_ID
        + (idx & !3)
        + if locked { 0 } else { 2 }
        + if powered { 0 } else { 1 }
}

/// 中继器置延迟档（1..=4，钳制）并保其余属性；非中继器原样返回。
pub fn repeater_with_delay(id: u16, delay: u8) -> u16 {
    if !is_repeater(id) {
        return id;
    }
    let d = (delay.clamp(1, 4) - 1) as u16;
    REPEATER_FIRST_ID + d * 16 + ((id - REPEATER_FIRST_ID) % 16)
}

pub fn is_comparator(id: u16) -> bool {
    in_range(id, COMPARATOR_FIRST_ID, COMPARATOR_STATE_COUNT)
}

/// 比较器水平朝向索引（0=north/1=south/2=west/3=east）；非比较器返回 0。
pub fn comparator_facing_index(id: u16) -> u8 {
    if !is_comparator(id) {
        return 0;
    }
    ((id - COMPARATOR_FIRST_ID) / 4) as u8
}

/// 比较器 subtract 模式（mode 值序 [compare,subtract]，权重 2）。
pub fn comparator_is_subtract(id: u16) -> bool {
    is_comparator(id) && ((id - COMPARATOR_FIRST_ID) >> 1) & 1 == 1
}

pub fn comparator_is_powered(id: u16) -> bool {
    is_comparator(id) && powered_bit(id, COMPARATOR_FIRST_ID)
}

pub fn comparator_with_powered(id: u16, powered: bool) -> u16 {
    if !is_comparator(id) {
        return id;
    }
    with_powered_bit(id, COMPARATOR_FIRST_ID, powered)
}

pub fn is_observer(id: u16) -> bool {
    in_range(id, OBSERVER_FIRST_ID, OBSERVER_STATE_COUNT)
}

/// 观察者六向朝向索引（values=[north,east,south,west,up,down]，同活塞 `facing_vector` 域）。
pub fn observer_facing_index(id: u16) -> u8 {
    if !is_observer(id) {
        return 0;
    }
    ((id - OBSERVER_FIRST_ID) / 2) as u8
}

pub fn observer_is_powered(id: u16) -> bool {
    is_observer(id) && powered_bit(id, OBSERVER_FIRST_ID)
}

pub fn observer_with_powered(id: u16, powered: bool) -> u16 {
    if !is_observer(id) {
        return id;
    }
    with_powered_bit(id, OBSERVER_FIRST_ID, powered)
}

/// 按钮材质组（脉冲时长口径，见 `STONE_BUTTON_PULSE_TICKS`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Stone,
    Wood,
}

fn button_first_of(id: u16) -> Option<u16> {
    STONE_BUTTON_FIRST_IDS
        .iter()
        .chain(WOODEN_BUTTON_FIRST_IDS.iter())
        .copied()
        .find(|&f| in_range(id, f, BUTTON_STATE_COUNT))
}

pub fn button_kind(id: u16) -> Option<ButtonKind> {
    if STONE_BUTTON_FIRST_IDS
        .iter()
        .any(|&f| in_range(id, f, BUTTON_STATE_COUNT))
    {
        Some(ButtonKind::Stone)
    } else if WOODEN_BUTTON_FIRST_IDS
        .iter()
        .any(|&f| in_range(id, f, BUTTON_STATE_COUNT))
    {
        Some(ButtonKind::Wood)
    } else {
        None
    }
}

pub fn is_button(id: u16) -> bool {
    button_first_of(id).is_some()
}

pub fn button_is_powered(id: u16) -> bool {
    match button_first_of(id) {
        Some(first) => powered_bit(id, first),
        None => false,
    }
}

pub fn button_with_powered(id: u16, powered: bool) -> u16 {
    match button_first_of(id) {
        Some(first) => with_powered_bit(id, first, powered),
        None => id,
    }
}

/// 按钮脉冲时长（tick）：石头 20 / 木头 30；非按钮返回 0。
pub fn button_pulse_ticks(id: u16) -> u64 {
    match button_kind(id) {
        Some(ButtonKind::Stone) => STONE_BUTTON_PULSE_TICKS,
        Some(ButtonKind::Wood) => WOODEN_BUTTON_PULSE_TICKS,
        None => 0,
    }
}

/// 箱族容器方块（比较器背面读取对象；任一朝向/类型/含水态均是）。
pub fn is_container_block(id: u16) -> bool {
    CONTAINER_CHEST_FIRST_IDS
        .iter()
        .any(|&f| in_range(id, f, CONTAINER_CHEST_STATE_COUNT))
}

/// 27 槽容器满载度→比较器输入信号（纯函数）：原版口径
/// `floor(Σ count/max_stack / 槽数 × 14) + (非空 ? 1 : 0)`，钳 15。
/// 降级：现有箱子会话（mc-network `ChestSession`）只有 (物品,数量) 且全局按
/// 64 堆叠，故 max_stack 一律按 64（不可堆叠物品会低读）；双箱左右半不合并，
/// 按归属格会话读（`slots` 长度即槽数，箱子恒 27）。
pub fn container_signal(slots: &[Option<(i32, i32)>]) -> u8 {
    if slots.is_empty() {
        return 0;
    }
    let mut sum: i64 = 0;
    let mut any = false;
    for s in slots.iter().flatten() {
        if s.1 > 0 {
            any = true;
            sum += i64::from(s.1.min(crate::items::MAX_STACK));
        }
    }
    if !any {
        return 0;
    }
    let v = sum * 14 / (slots.len() as i64 * i64::from(crate::items::MAX_STACK)) + 1;
    v.min(15) as u8
}

/// 是否与红石直接相关（线/源/响应方块本体或其任一状态）。
pub fn is_redstone_related(id: u16) -> bool {
    is_redstone_wire(id)
        || is_redstone_block(id)
        || is_redstone_torch(id)
        || is_lever(id)
        || is_redstone_lamp(id)
        || is_door(id)
        || is_piston(id)
        || is_repeater(id)
        || is_comparator(id)
        || is_observer(id)
        || is_button(id)
}

/// 可见态的信号强度（后台计数/诊断口径）：线=power，源/亮灯/开门/亮火把/伸出活塞=15，余 0。
pub fn signal_of_visible(id: u16) -> u8 {
    if is_redstone_wire(id) {
        wire_power(id)
    } else if is_redstone_block(id) {
        MAX_SIGNAL
    } else if is_redstone_torch(id) {
        if torch_is_lit(id) {
            MAX_SIGNAL
        } else {
            0
        }
    } else if is_lever(id) {
        if lever_is_powered(id) {
            MAX_SIGNAL
        } else {
            0
        }
    } else if is_redstone_lamp(id) {
        if lamp_is_lit(id) {
            MAX_SIGNAL
        } else {
            0
        }
    } else if is_door(id) {
        if door_is_open(id) {
            MAX_SIGNAL
        } else {
            0
        }
    } else if is_piston(id) {
        if piston_is_extended(id) {
            MAX_SIGNAL
        } else {
            0
        }
    } else if is_repeater(id) {
        // 可见态只有 powered 布尔位：强度真值在时序 committed（快照层覆盖），
        // 本函数按「通电即 15」给诊断近似（计数口径 signal>0 不受影响）。
        if repeater_is_powered(id) {
            MAX_SIGNAL
        } else {
            0
        }
    } else if is_comparator(id) {
        if comparator_is_powered(id) {
            MAX_SIGNAL
        } else {
            0
        }
    } else if is_observer(id) {
        if observer_is_powered(id) {
            MAX_SIGNAL
        } else {
            0
        }
    } else if is_button(id) {
        if button_is_powered(id) {
            MAX_SIGNAL
        } else {
            0
        }
    } else {
        0
    }
}

// ---------------------------------------------------------------------------
// 导电近似（生成表无 opacity/conductor 字段，MVP 启发式，见模块头声明）
// ---------------------------------------------------------------------------

/// 非导电透明材质的否决名单（玻璃全系、冰全系、树叶）：其余有默认态名且非植物者视为导电固体。
const NON_CONDUCTIVE_NAMES: &[&str] = &[
    "minecraft:ice",
    "minecraft:packed_ice",
    "minecraft:blue_ice",
    "minecraft:frosted_ice",
    "minecraft:powder_snow",
];

/// 固体弱导电近似：导电固体能被线/源弱供电并转激活相邻机构（原版弱供电），
/// 但不能反过来给线供强电（见 `wire_seed_strength` 只认强源）。
/// 活塞/门按原版非导电处理；灯为导电（与原版一致）；玻璃/冰/树叶/植物否决。
pub fn is_conductive_solid(id: u16) -> bool {
    if id == crate::AIR_BLOCK_ID || id == crate::WATER_BLOCK_ID {
        return false;
    }
    if is_redstone_wire(id)
        || is_redstone_torch(id)
        || is_lever(id)
        || is_door(id)
        || is_piston(id)
        || is_repeater(id)
        || is_comparator(id)
        || is_observer(id)
        || is_button(id)
    {
        // P112：中继器/比较器/按钮是小型器件不导电；观察者虽是不透明整块，
        // 本模型不把它当弱供电导体（降级：其上方线不能经它弱供电，见模块尾）。
        return false;
    }
    if is_redstone_lamp(id) || is_redstone_block(id) {
        return true;
    }
    if crate::worldgen::is_plant(id) {
        return false;
    }
    let Some(name) = mc_registry::block_name(id as u32) else {
        return false; // 非默认态：无现成口径，按非导电（MVP 残留）
    };
    if NON_CONDUCTIVE_NAMES.contains(&name) || name.contains("glass") || name.ends_with("_leaves") {
        return false;
    }
    true
}

// ---------------------------------------------------------------------------
// 纯信号求值：evaluate(get, seeds) → 线功率 / 火把通断 / 响应方块通电
// ---------------------------------------------------------------------------

const HORIZONTAL: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
const SIX: [Pos; 6] = [
    (1, 0, 0),
    (-1, 0, 0),
    (0, 1, 0),
    (0, -1, 0),
    (0, 0, 1),
    (0, 0, -1),
];

fn add(p: Pos, d: Pos) -> Pos {
    (p.0 + d.0, p.1 + d.1, p.2 + d.2)
}

fn neighbors6(p: Pos) -> [Pos; 6] {
    SIX.map(|d| add(p, d))
}

/// 线与线之间的十字邻接：水平 4 向 × dy∈{-1,0,+1}（同层/上坡格/下坡格）。
fn wire_step_neighbors<F: Fn(Pos) -> u16>(get: &F, p: Pos, out: &mut Vec<Pos>) {
    for (dx, dz) in HORIZONTAL {
        for dy in [-1, 0, 1] {
            let q = (p.0 + dx, p.1 + dy, p.2 + dz);
            if is_redstone_wire(get(q)) {
                out.push(q);
            }
        }
    }
}

/// 一次带时序量求值的输入快照（P112）：由 `MutableWorld` 的时序状态
/// （`RedstoneTemporal`）在每次重算前克隆生成；纯测试可直接构造。
/// 字段缺省（`Default`）时各组件回落原始 powered 位口径（旧 `evaluate` 语义），
/// 供未接入 ticker 的调用方/存量测试使用。
#[derive(Debug, Clone, Default)]
pub struct RedstoneDynamics {
    /// 当前全局 tick（唯一 50ms ticker 计数；比较/到期判定以此为准）。
    pub tick: u64,
    /// 中继器已生效输出强度（Pos → 0..=15）；缺格回落原始 powered 位。
    pub repeater_output: HashMap<Pos, u8>,
    /// 按钮脉冲到期 tick（exclusive：`tick < expiry` 时通电）；缺格回落原始 powered。
    pub button_expiry: HashMap<Pos, u64>,
    /// 观察者脉冲到期 tick（exclusive）；缺格回落原始 powered。
    pub observer_expiry: HashMap<Pos, u64>,
    /// 火把 burnout 熄灭至 tick（exclusive）；缺格视为无 burnout。
    pub torch_burnout_until: HashMap<Pos, u64>,
    /// 容器格 → 比较信号（0..=15，见 `container_signal`）；缺格按空容器 0。
    pub container_signal: HashMap<Pos, u8>,
}

fn dyn_button_on<F: Fn(Pos) -> u16>(get: &F, pos: Pos, dynamics: &RedstoneDynamics) -> bool {
    match dynamics.button_expiry.get(&pos) {
        Some(&expiry) => dynamics.tick < expiry,
        None => button_is_powered(get(pos)),
    }
}

fn dyn_observer_on<F: Fn(Pos) -> u16>(get: &F, pos: Pos, dynamics: &RedstoneDynamics) -> bool {
    match dynamics.observer_expiry.get(&pos) {
        Some(&expiry) => dynamics.tick < expiry,
        None => observer_is_powered(get(pos)),
    }
}

fn dyn_repeater_output<F: Fn(Pos) -> u16>(get: &F, pos: Pos, dynamics: &RedstoneDynamics) -> u8 {
    match dynamics.repeater_output.get(&pos) {
        Some(&v) => v.min(MAX_SIGNAL),
        None => {
            if repeater_is_powered(get(pos)) {
                MAX_SIGNAL
            } else {
                0
            }
        }
    }
}

/// 强源强度（粗：火把按 `torch_on` 映射决定，映射缺省时按 raw lit 态；
/// P112 扩展按钮/观察者（时序或原始 powered）、中继器已生效输出、比较器
/// 本轮迭代输出）。`comp` 为 None 时比较器视为 0（阶段一预备轮）。
/// 定向口径：中继器/比较器只给正面格供强电，观察者只给背面格供强电
/// （`target` = 被供格）；按钮与其余源全向。
fn strong_source_dyn<F: Fn(Pos) -> u16>(
    get: &F,
    pos: Pos,
    target: Pos,
    torch_on: Option<&HashMap<Pos, bool>>,
    include_torch: bool,
    dynamics: &RedstoneDynamics,
    comp: Option<&HashMap<Pos, u8>>,
) -> u8 {
    let id = get(pos);
    if is_redstone_block(id) {
        return MAX_SIGNAL;
    }
    if is_lever(id) && lever_is_powered(id) {
        return MAX_SIGNAL;
    }
    if is_redstone_torch(id) && include_torch {
        let on = torch_on
            .and_then(|m| m.get(&pos))
            .copied()
            .unwrap_or_else(|| torch_is_lit(id));
        if on {
            return MAX_SIGNAL;
        }
    }
    if is_button(id) && dyn_button_on(get, pos, dynamics) {
        return MAX_SIGNAL;
    }
    if is_observer(id) && dyn_observer_on(get, pos, dynamics) {
        let f = facing_vector(observer_facing_index(id));
        if target == (pos.0 - f.0, pos.1 - f.1, pos.2 - f.2) {
            return MAX_SIGNAL;
        }
        return 0;
    }
    if is_repeater(id) {
        let f = horizontal_facing_vector(repeater_facing_index(id));
        if target == (pos.0 + f.0, pos.1 + f.1, pos.2 + f.2) {
            return dyn_repeater_output(get, pos, dynamics);
        }
        return 0;
    }
    if is_comparator(id) {
        let f = horizontal_facing_vector(comparator_facing_index(id));
        if target == (pos.0 + f.0, pos.1 + f.1, pos.2 + f.2) {
            return comp.and_then(|m| m.get(&pos)).copied().unwrap_or(0);
        }
        return 0;
    }
    0
}

/// 线被单个邻格强源直接种子化的强度：邻格本身是强源，或邻格是导电固体且其邻格有强源
/// （原版：线从强供电块取得信号；弱供电块（只被线供电）不给线上电——此处只认强源一跳）。
/// 返回实际强度（中继器/比较器输出可 <15；其余源恒 15，与旧口径一致）。
fn wire_seed_strength_dyn<F: Fn(Pos) -> u16>(
    get: &F,
    w: Pos,
    torch_on: Option<&HashMap<Pos, bool>>,
    include_torch: bool,
    dynamics: &RedstoneDynamics,
    comp: Option<&HashMap<Pos, u8>>,
) -> u8 {
    let mut best = 0u8;
    for q in neighbors6(w) {
        best = best.max(strong_source_dyn(get, q, w, torch_on, include_torch, dynamics, comp));
        if best >= MAX_SIGNAL {
            return MAX_SIGNAL;
        }
    }
    for q in neighbors6(w) {
        if is_conductive_solid(get(q)) {
            for r in neighbors6(q) {
                best = best.max(strong_source_dyn(get, r, q, torch_on, include_torch, dynamics, comp));
                if best >= MAX_SIGNAL {
                    return MAX_SIGNAL;
                }
            }
        }
    }
    best
}

/// 线功率传播（最大堆松弛）：平地 -1、上坡 -2、下坡 -0（任务书 vanilla 基础版口径）。
fn propagate_wire_power<F: Fn(Pos) -> u16>(
    get: &F,
    wires: &HashSet<Pos>,
    seeds: &HashMap<Pos, u8>,
) -> HashMap<Pos, u8> {
    let mut powers: HashMap<Pos, u8> = HashMap::new();
    let mut heap = BinaryHeap::new();
    for (&pos, &p) in seeds {
        if p > 0 && wires.contains(&pos) {
            powers.insert(pos, p);
            heap.push((p, pos));
        }
    }
    let mut buf: Vec<Pos> = Vec::with_capacity(12);
    while let Some((power, pos)) = heap.pop() {
        if powers.get(&pos).copied().unwrap_or(0) != power {
            continue;
        }
        buf.clear();
        wire_step_neighbors(get, pos, &mut buf);
        for q in buf.drain(..) {
            if !wires.contains(&q) {
                continue;
            }
            let cost: u8 = match q.1 - pos.1 {
                1 => 2,
                -1 => 0,
                _ => 1,
            };
            let cand = power.saturating_sub(cost);
            if cand > 0 && cand > powers.get(&q).copied().unwrap_or(0) {
                powers.insert(q, cand);
                heap.push((cand, q));
            }
        }
    }
    // 补齐无源线为 0（调用方按缺省 0 也可，但显式更利于测试断言全集）。
    for &w in wires {
        powers.entry(w).or_insert(0);
    }
    powers
}

/// `pos` 是否被通电（火把熄灭规则与机构激活共用）：任一邻格是强源、通电线，
/// 或导电固体本身被强源/通电线供电（弱供电固体激活机构、但不给线供强电）。
fn cell_is_powered_dyn<F: Fn(Pos) -> u16>(
    get: &F,
    pos: Pos,
    wire_power_map: &HashMap<Pos, u8>,
    torch_on: Option<&HashMap<Pos, bool>>,
    include_torch: bool,
    dynamics: &RedstoneDynamics,
    comp: Option<&HashMap<Pos, u8>>,
) -> bool {
    for q in neighbors6(pos) {
        if strong_source_dyn(get, q, pos, torch_on, include_torch, dynamics, comp) > 0 {
            return true;
        }
        if wire_power_map.get(&q).copied().unwrap_or(0) > 0 {
            return true;
        }
        if is_conductive_solid(get(q)) {
            for r in neighbors6(q) {
                if strong_source_dyn(get, r, q, torch_on, include_torch, dynamics, comp) > 0
                    || wire_power_map.get(&r).copied().unwrap_or(0) > 0
                {
                    return true;
                }
            }
        }
    }
    false
}

/// 进入 `pos` 的信号强度（中继器/比较器读背/侧格用）：格本身是线取线功率、
/// 是源取源强度；否则取其六邻格中线功率/源强度的最大值（固体被弱供电的强度；
/// 容器满载度由比较器在背面特判，不经此函数）。`reader` 是消费该信号的格
/// （定向源以它为被供目标判正面/背面，与 `strong_source_dyn` 同口径）。
fn cell_signal_strength<F: Fn(Pos) -> u16>(
    get: &F,
    pos: Pos,
    reader: Pos,
    wire_power_map: &HashMap<Pos, u8>,
    torch_on: Option<&HashMap<Pos, bool>>,
    include_torch: bool,
    dynamics: &RedstoneDynamics,
    comp: Option<&HashMap<Pos, u8>>,
) -> u8 {
    let id = get(pos);
    if is_redstone_wire(id) {
        return wire_power_map.get(&pos).copied().unwrap_or(0);
    }
    let own = strong_source_dyn(get, pos, reader, torch_on, include_torch, dynamics, comp);
    if own > 0 {
        return own;
    }
    let mut best = 0u8;
    for q in neighbors6(pos) {
        best = best.max(wire_power_map.get(&q).copied().unwrap_or(0));
        best = best.max(strong_source_dyn(get, q, pos, torch_on, include_torch, dynamics, comp));
    }
    best
}

/// 比较器输出迭代一轮：背面（容器特判满载度/否则信号强度）对侧面最大值，
/// compare 模式背>=侧取背否则 0，subtract 模式背-侧（饱和）。
/// 侧格是容器不读满载度（原版侧面只读红石信号，经 `cell_signal_strength`）。
fn compute_comparator_outputs<F: Fn(Pos) -> u16>(
    get: &F,
    comparators: &HashSet<Pos>,
    wire_power_map: &HashMap<Pos, u8>,
    torch_on: Option<&HashMap<Pos, bool>>,
    include_torch: bool,
    dynamics: &RedstoneDynamics,
    current: &HashMap<Pos, u8>,
) -> HashMap<Pos, u8> {
    let mut out: HashMap<Pos, u8> = HashMap::new();
    for &c in comparators {
        let id = get(c);
        let f = horizontal_facing_vector(comparator_facing_index(id));
        let back = (c.0 - f.0, c.1 - f.1, c.2 - f.2);
        let back_sig = if is_container_block(get(back)) {
            dynamics.container_signal.get(&back).copied().unwrap_or(0)
        } else {
            cell_signal_strength(get, back, c, wire_power_map, torch_on, include_torch, dynamics, Some(current))
        };
        let side_a = (c.0 + f.2, c.1, c.2 - f.0);
        let side_b = (c.0 - f.2, c.1, c.2 + f.0);
        let side_sig = cell_signal_strength(get, side_a, c, wire_power_map, torch_on, include_torch, dynamics, Some(current))
            .max(cell_signal_strength(get, side_b, c, wire_power_map, torch_on, include_torch, dynamics, Some(current)));
        let v = if comparator_is_subtract(id) {
            back_sig.saturating_sub(side_sig)
        } else if back_sig >= side_sig {
            back_sig
        } else {
            0
        };
        out.insert(c, v);
    }
    out
}

/// 一次求值的完整结果（受影响线集合 + 每线功率 + 火把通断 + 候选机构通电
/// + P112 组件输出/输入快照：中继器已生效输出与本轮观测背面输入、比较器输出、
/// 按钮/观察者通电表，供时序层调度与 `desired_visible` 写派生态）。
#[derive(Debug, Clone, Default)]
pub struct RedstoneEval {
    pub wires: HashSet<Pos>,
    pub wire_power: HashMap<Pos, u8>,
    pub torch_on: HashMap<Pos, bool>,
    /// 灯/门/活塞候选格 → 是否通电（候选 = 与网络/种子相邻或本身是种子，含固体二跳）。
    pub powered: HashMap<Pos, bool>,
    /// 中继器格 → 已生效输出强度（本轮求值实际用的值）。
    pub repeater_output: HashMap<Pos, u8>,
    /// 中继器格 → 本轮观测到的背面输入强度（时序层据此排程，含锁定格原始输入）。
    pub repeater_input: HashMap<Pos, u8>,
    /// 中继器格 → 本轮是否被侧面中继器/比较器锁定。
    pub repeater_locked: HashMap<Pos, bool>,
    /// 比较器格 → 本轮输出强度（迭代收敛值）。
    pub comparator_output: HashMap<Pos, u8>,
    /// 按钮格 → 本轮是否通电（时序到期或原始 powered 回落）。
    pub button_on: HashMap<Pos, bool>,
    /// 观察者格 → 本轮是否通电（脉冲中或原始 powered 回落）。
    pub observer_on: HashMap<Pos, bool>,
}

impl RedstoneEval {
    pub fn wire_power_at(&self, pos: Pos) -> u8 {
        self.wire_power.get(&pos).copied().unwrap_or(0)
    }
}

/// 纯求值：`get` 返回原始 blockstate（MutableWorld::get 适配或测试 HashMap）。
/// `seeds` 是本次编辑触碰的格（已落子后的世界状态）；求值不改世界。
/// 无时序量版本：组件回落原始 powered 位（比较器仍按输入即时算出输出）。
pub fn evaluate<F: Fn(Pos) -> u16>(get: &F, seeds: &[Pos]) -> RedstoneEval {
    evaluate_dyn(get, seeds, &RedstoneDynamics::default())
}

/// 带时序快照的纯求值（P112）：`dynamics` 提供中继器已生效输出、按钮/观察者
/// 脉冲到期、火把 burnout 与容器满载度；求值本身不排程（排程在集成层）。
/// 网络发现会穿过中继器/比较器正面（前格线段纳入同一求值），线格上限口径
/// 不变（`MAX_WIRE_CELLS` 只数线格；组件经线/种子邻接发现，无独立大扫描）。
pub fn evaluate_dyn<F: Fn(Pos) -> u16>(
    get: &F,
    seeds: &[Pos],
    dynamics: &RedstoneDynamics,
) -> RedstoneEval {
    // 1) 发现线网络 + P112 组件（BFS，线格上限 MAX_WIRE_CELLS 不变）。
    let mut wires: HashSet<Pos> = HashSet::new();
    let mut queue: Vec<Pos> = Vec::new();
    let mut repeaters: HashSet<Pos> = HashSet::new();
    let mut comparators: HashSet<Pos> = HashSet::new();
    let mut observers: HashSet<Pos> = HashSet::new();
    let mut buttons: HashSet<Pos> = HashSet::new();
    let mut torches: HashSet<Pos> = HashSet::new();
    let try_add_wire = |p: Pos, wires: &mut HashSet<Pos>, queue: &mut Vec<Pos>| {
        if wires.len() < MAX_WIRE_CELLS && is_redstone_wire(get(p)) && wires.insert(p) {
            queue.push(p);
        }
    };
    let try_add_component = |p: Pos,
                                  repeaters: &mut HashSet<Pos>,
                                  comparators: &mut HashSet<Pos>,
                                  observers: &mut HashSet<Pos>,
                                  buttons: &mut HashSet<Pos>,
                                  torches: &mut HashSet<Pos>| {
        let id = get(p);
        if is_repeater(id) {
            repeaters.insert(p);
        } else if is_comparator(id) {
            comparators.insert(p);
        } else if is_observer(id) {
            observers.insert(p);
        } else if is_button(id) {
            buttons.insert(p);
        } else if is_redstone_torch(id) {
            torches.insert(p);
        }
    };
    for &s in seeds {
        try_add_wire(s, &mut wires, &mut queue);
        try_add_component(s, &mut repeaters, &mut comparators, &mut observers, &mut buttons, &mut torches);
        for q in neighbors6(s) {
            try_add_wire(q, &mut wires, &mut queue);
            try_add_component(q, &mut repeaters, &mut comparators, &mut observers, &mut buttons, &mut torches);
        }
        let mut buf = Vec::with_capacity(12);
        wire_step_neighbors(get, s, &mut buf);
        for q in buf {
            try_add_wire(q, &mut wires, &mut queue);
        }
    }
    // 组件正面/背面扩张与线 BFS 交替到不动点（中继器/比较器链、观察者背面线段）。
    let mut expanded: HashSet<Pos> = HashSet::new();
    loop {
        let mut buf: Vec<Pos> = Vec::with_capacity(12);
        while let Some(p) = queue.pop() {
            if wires.len() >= MAX_WIRE_CELLS {
                break;
            }
            buf.clear();
            wire_step_neighbors(get, p, &mut buf);
            for q in buf.drain(..) {
                try_add_wire(q, &mut wires, &mut queue);
            }
            for q in neighbors6(p) {
                try_add_component(q, &mut repeaters, &mut comparators, &mut observers, &mut buttons, &mut torches);
            }
        }
        if wires.len() >= MAX_WIRE_CELLS {
            break;
        }
        let mut progress = false;
        let directional: Vec<Pos> = repeaters
            .iter()
            .chain(comparators.iter())
            .copied()
            .collect();
        for c in directional {
            if !expanded.insert(c) {
                continue;
            }
            progress = true;
            let id = get(c);
            let f = if is_repeater(id) {
                horizontal_facing_vector(repeater_facing_index(id))
            } else {
                horizontal_facing_vector(comparator_facing_index(id))
            };
            let front = (c.0 + f.0, c.1 + f.1, c.2 + f.2);
            let back = (c.0 - f.0, c.1 - f.1, c.2 - f.2);
            for q in [front, back] {
                try_add_wire(q, &mut wires, &mut queue);
                try_add_component(q, &mut repeaters, &mut comparators, &mut observers, &mut buttons, &mut torches);
            }
            // 侧面组件（锁定方）也要发现：组件六邻格一并登记，正面扩张下一轮再处理。
            for q in neighbors6(c) {
                try_add_component(q, &mut repeaters, &mut comparators, &mut observers, &mut buttons, &mut torches);
            }
        }
        for o in observers.clone() {
            if !expanded.insert(o) {
                continue;
            }
            progress = true;
            let f = facing_vector(observer_facing_index(get(o)));
            let back = (o.0 - f.0, o.1 - f.1, o.2 - f.2);
            try_add_wire(back, &mut wires, &mut queue);
            try_add_component(back, &mut repeaters, &mut comparators, &mut observers, &mut buttons, &mut torches);
        }
        // 火把被发现后，其邻接线段（六邻 + 十字坡步）纳入网络。
        for t in torches.clone() {
            if !expanded.insert(t) {
                continue;
            }
            progress = true;
            for q in neighbors6(t) {
                try_add_wire(q, &mut wires, &mut queue);
            }
            let mut buf = Vec::with_capacity(12);
            wire_step_neighbors(get, t, &mut buf);
            for q in buf {
                try_add_wire(q, &mut wires, &mut queue);
            }
        }
        if !progress {
            break;
        }
    }

    // 2) 候选机构/火把：种子与线的一跳邻格（十字邻接简化），再加固体二跳邻格
    //    （线→固体→机构的弱供电路径要让机构成为候选）。
    let mut candidates: HashSet<Pos> = HashSet::new();
    let add_with_solid_hop = |p: Pos, candidates: &mut HashSet<Pos>| {
        candidates.insert(p);
        for q in neighbors6(p) {
            candidates.insert(q);
            if is_conductive_solid(get(q)) {
                for r in neighbors6(q) {
                    candidates.insert(r);
                }
            }
        }
    };
    for &s in seeds {
        add_with_solid_hop(s, &mut candidates);
    }
    for &w in &wires {
        add_with_solid_hop(w, &mut candidates);
    }
    // P112：组件格本身作根，使其正面直连的灯/活塞与背面机构都成为候选。
    for &c in repeaters
        .iter()
        .chain(comparators.iter())
        .chain(observers.iter())
        .chain(buttons.iter())
        .chain(torches.iter())
    {
        add_with_solid_hop(c, &mut candidates);
    }
    let torch_positions: Vec<Pos> = candidates
        .iter()
        .copied()
        .filter(|&p| is_redstone_torch(get(p)))
        .collect();

    // 3) 阶段一线功率（不含火把源；比较器输出迭代至多 4 轮）→ 决定火把通断：
    //    邻格被非火把源/线通电则熄灭。自己点亮的线不熄灭自己（避免振荡）。
    //    P112：burnout 活跃的火把在时序快照中强制熄灭（见 `dynamics`）。
    let wire_seeds = |torch_on: Option<&HashMap<Pos, bool>>,
                      comp: Option<&HashMap<Pos, u8>>|
     -> HashMap<Pos, u8> {
        wires
            .iter()
            .copied()
            .map(|w| {
                (
                    w,
                    wire_seed_strength_dyn(get, w, torch_on, torch_on.is_some(), dynamics, comp),
                )
            })
            .filter(|(_, p)| *p > 0)
            .collect()
    };
    let mut comparator_output: HashMap<Pos, u8> =
        comparators.iter().map(|&c| (c, 0)).collect();
    let mut power1 = propagate_wire_power(get, &wires, &wire_seeds(None, None));
    for _ in 0..4 {
        let new = compute_comparator_outputs(
            get,
            &comparators,
            &power1,
            None,
            false,
            dynamics,
            &comparator_output,
        );
        if new == comparator_output {
            break;
        }
        comparator_output = new;
        power1 = propagate_wire_power(
            get,
            &wires,
            &wire_seeds(None, Some(&comparator_output)),
        );
    }
    let mut torch_on: HashMap<Pos, bool> = HashMap::new();
    for &t in &torch_positions {
        let burned_out = dynamics
            .torch_burnout_until
            .get(&t)
            .map(|&until| dynamics.tick < until)
            .unwrap_or(false);
        let off = burned_out
            || cell_is_powered_dyn(get, t, &power1, None, false, dynamics, Some(&comparator_output));
        torch_on.insert(t, !off);
    }

    // 4) 阶段二线功率（含已定通断的火把源；比较器再迭代至多 4 轮）。
    let mut wire_power_map = propagate_wire_power(
        get,
        &wires,
        &wire_seeds(Some(&torch_on), Some(&comparator_output)),
    );
    for _ in 0..4 {
        let new = compute_comparator_outputs(
            get,
            &comparators,
            &wire_power_map,
            Some(&torch_on),
            true,
            dynamics,
            &comparator_output,
        );
        if new == comparator_output {
            break;
        }
        comparator_output = new;
        wire_power_map = propagate_wire_power(
            get,
            &wires,
            &wire_seeds(Some(&torch_on), Some(&comparator_output)),
        );
    }

    // 5) P112 组件快照：中继器输出/输入/锁定、按钮/观察者通电。
    let mut repeater_output: HashMap<Pos, u8> = HashMap::new();
    let mut repeater_input: HashMap<Pos, u8> = HashMap::new();
    let mut repeater_locked: HashMap<Pos, bool> = HashMap::new();
    for &r in &repeaters {
        repeater_output.insert(r, dyn_repeater_output(get, r, dynamics));
        let f = horizontal_facing_vector(repeater_facing_index(get(r)));
        let back = (r.0 - f.0, r.1 - f.1, r.2 - f.2);
        let input = cell_signal_strength(
            get,
            back,
            r,
            &wire_power_map,
            Some(&torch_on),
            true,
            dynamics,
            Some(&comparator_output),
        );
        repeater_input.insert(r, input);
        let side_a = (r.0 + f.2, r.1, r.2 - f.0);
        let side_b = (r.0 - f.2, r.1, r.2 + f.0);
        let locked = [side_a, side_b].iter().any(|&s| {
            let sid = get(s);
            (is_repeater(sid) && dyn_repeater_output(get, s, dynamics) > 0)
                || (is_comparator(sid)
                    && comparator_output.get(&s).copied().unwrap_or(0) > 0)
        });
        repeater_locked.insert(r, locked);
    }
    let button_on: HashMap<Pos, bool> = buttons
        .iter()
        .map(|&b| (b, dyn_button_on(get, b, dynamics)))
        .collect();
    let observer_on: HashMap<Pos, bool> = observers
        .iter()
        .map(|&o| (o, dyn_observer_on(get, o, dynamics)))
        .collect();

    // 6) 候选灯/门/活塞通电（最终口径）。
    let mut powered: HashMap<Pos, bool> = HashMap::new();
    for &p in &candidates {
        let id = get(p);
        if is_redstone_lamp(id) || is_door(id) || is_piston(id) {
            powered.insert(
                p,
                cell_is_powered_dyn(
                    get,
                    p,
                    &wire_power_map,
                    Some(&torch_on),
                    true,
                    dynamics,
                    Some(&comparator_output),
                ),
            );
        }
    }

    RedstoneEval {
        wires,
        wire_power: wire_power_map,
        torch_on,
        powered,
        repeater_output,
        repeater_input,
        repeater_locked,
        comparator_output,
        button_on,
        observer_on,
    }
}

/// 由求值结果给出单个格子的期望可见态（仅对线/灯/门/火把/活塞/中继器/
/// 比较器/观察者/按钮返回 Some；活塞伸出与否以 `powered` 为准，推链成败
/// 由集成层的边沿逻辑另行裁决）。
pub fn desired_visible<F: Fn(Pos) -> u16>(get: &F, eval: &RedstoneEval, pos: Pos) -> Option<u16> {
    let raw = get(pos);
    if is_redstone_wire(raw) {
        if !eval.wires.contains(&pos) {
            return None;
        }
        // East/North/South/West 四向连接（同层=Side；上坡格=Up；下坡格=Side 向下）。
        let east = if is_redstone_wire(get((pos.0 + 1, pos.1 + 1, pos.2))) {
            WireSide::Up
        } else if is_redstone_wire(get((pos.0 + 1, pos.1, pos.2)))
            || is_redstone_wire(get((pos.0 + 1, pos.1 - 1, pos.2)))
        {
            WireSide::Side
        } else {
            WireSide::None
        };
        let north = if is_redstone_wire(get((pos.0, pos.1 + 1, pos.2 - 1))) {
            WireSide::Up
        } else if is_redstone_wire(get((pos.0, pos.1, pos.2 - 1)))
            || is_redstone_wire(get((pos.0, pos.1 - 1, pos.2 - 1)))
        {
            WireSide::Side
        } else {
            WireSide::None
        };
        let south = if is_redstone_wire(get((pos.0, pos.1 + 1, pos.2 + 1))) {
            WireSide::Up
        } else if is_redstone_wire(get((pos.0, pos.1, pos.2 + 1)))
            || is_redstone_wire(get((pos.0, pos.1 - 1, pos.2 + 1)))
        {
            WireSide::Side
        } else {
            WireSide::None
        };
        let west = if is_redstone_wire(get((pos.0 - 1, pos.1 + 1, pos.2))) {
            WireSide::Up
        } else if is_redstone_wire(get((pos.0 - 1, pos.1, pos.2)))
            || is_redstone_wire(get((pos.0 - 1, pos.1 - 1, pos.2)))
        {
            WireSide::Side
        } else {
            WireSide::None
        };
        return Some(wire_state(
            eval.wire_power_at(pos),
            east,
            north,
            south,
            west,
        ));
    }
    if is_redstone_torch(raw) {
        return eval.torch_on.get(&pos).map(|&on| {
            if on {
                REDSTONE_TORCH_ON_ID
            } else {
                REDSTONE_TORCH_OFF_ID
            }
        });
    }
    if is_repeater(raw) {
        return eval.repeater_output.get(&pos).map(|&out| {
            repeater_with_state(
                raw,
                out > 0,
                eval.repeater_locked.get(&pos).copied().unwrap_or(false),
            )
        });
    }
    if is_comparator(raw) {
        return eval
            .comparator_output
            .get(&pos)
            .map(|&out| comparator_with_powered(raw, out > 0));
    }
    if is_observer(raw) {
        return eval
            .observer_on
            .get(&pos)
            .map(|&p| observer_with_powered(raw, p));
    }
    if is_button(raw) {
        return eval.button_on.get(&pos).map(|&p| button_with_powered(raw, p));
    }
    if is_redstone_lamp(raw) {
        return eval.powered.get(&pos).map(|&p| lamp_with_lit(p));
    }
    if is_door(raw) {
        return eval.powered.get(&pos).map(|&p| door_with_powered(raw, p));
    }
    if is_piston(raw) {
        return eval
            .powered
            .get(&pos)
            .map(|&p| piston_with_extended(raw, p));
    }
    None
}

// ---------------------------------------------------------------------------
// 活塞推链规划（纯函数；集成层在边沿时调用，规划成功才落子）
// ---------------------------------------------------------------------------

const fn immovable_range(name: &str, count: u16) -> (u16, u16) {
    (
        crate::state_index_id(mc_registry::BLOCK_STATES, name, 0),
        count,
    )
}

/// 不可推名单（原版不可推方块表口径）：基岩类 + 传送门框/命令块/结构类 + 活塞类本体。
/// 另由 `is_movable_block` 排除线/火把/拉杆/门/植物等易碎件（MVP：推不动即整链失败，
/// 原版对易碎件是打碎掉落，见残留）。
const IMMOVABLE_RANGES: [(u16, u16); 16] = [
    immovable_range("minecraft:barrier", 2),
    immovable_range("minecraft:end_portal_frame", 8),
    immovable_range("minecraft:end_gateway", 1),
    immovable_range("minecraft:command_block", 12),
    immovable_range("minecraft:repeating_command_block", 12),
    immovable_range("minecraft:chain_command_block", 12),
    immovable_range("minecraft:structure_block", 4),
    immovable_range("minecraft:jigsaw", 12),
    immovable_range("minecraft:light", 32),
    immovable_range("minecraft:spawner", 1),
    immovable_range("minecraft:trial_spawner", 12),
    immovable_range("minecraft:vault", 32),
    immovable_range("minecraft:reinforced_deepslate", 1),
    immovable_range("minecraft:piston_head", 24),
    immovable_range("minecraft:moving_piston", 12),
    (
        crate::registry_id(mc_registry::BLOCKS, "minecraft:bedrock") as u16,
        1,
    ),
];

pub fn is_immovable_block(id: u16) -> bool {
    IMMOVABLE_RANGES.iter().any(|&(f, c)| in_range(id, f, c)) || is_piston(id)
}

/// 可推方块：非不可推、非易碎红石件/门/植物/流体，且有默认态名（或灯/红石块）。
/// 非默认态（原木另一轴向、矿石变体部分态等）MVP 不可推（残留，见模块头）。
pub fn is_movable_block(id: u16) -> bool {
    if id == crate::AIR_BLOCK_ID || id == crate::WATER_BLOCK_ID || is_immovable_block(id) {
        return false;
    }
    if is_redstone_wire(id)
        || is_redstone_torch(id)
        || is_lever(id)
        || is_door(id)
        || is_repeater(id)
        || is_comparator(id)
        || is_observer(id)
        || is_button(id)
        || crate::worldgen::is_plant(id)
    {
        // P112 新器件与线/火把同口径：活塞推不动即整链失败（原版为打碎，降级）。
        return false;
    }
    if is_redstone_lamp(id) || is_redstone_block(id) {
        return true;
    }
    mc_registry::block_name(id as u32).is_some()
}

/// 一格搬运（from 的原始态将原样落到 to；集成层负责先清 from 再写 to，避免链内覆盖）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PistonMove {
    pub from: Pos,
    pub to: Pos,
    pub block_id: u16,
}

/// 伸出推链规划：沿 facing 收集可推链（≤12），链后第一格须可替换（空气/水）。
/// 成功返回搬运表（空表=前方无物、纯伸出）；失败（不可推物/超 12/无落点）返回 None。
pub fn plan_piston_push<F: Fn(Pos) -> u16>(get: &F, piston_pos: Pos) -> Option<Vec<PistonMove>> {
    let dir = facing_vector(piston_facing_index(get(piston_pos)));
    let mut chain: Vec<(Pos, u16)> = Vec::new();
    let mut step = 1i32;
    loop {
        let cell = add(piston_pos, (dir.0 * step, dir.1 * step, dir.2 * step));
        let id = get(cell);
        if crate::is_replaceable(id) {
            break;
        }
        if !is_movable_block(id) || chain.len() >= MAX_PISTON_PUSH {
            return None;
        }
        chain.push((cell, id));
        step += 1;
    }
    Some(
        chain
            .into_iter()
            .map(|(from, block_id)| PistonMove {
                from,
                to: add(from, dir),
                block_id,
            })
            .collect(),
    )
}

/// 黏性活塞收回拉动规划：头前第二格（piston+2·dir）的可推块拉回头格（piston+dir），
/// 头格须可替换。无物可拉返回空表；被挡返回 None（派生仍收回，块原地不动）。
pub fn plan_piston_pull<F: Fn(Pos) -> u16>(get: &F, piston_pos: Pos) -> Option<Vec<PistonMove>> {
    let dir = facing_vector(piston_facing_index(get(piston_pos)));
    let head_cell = add(piston_pos, dir);
    let beyond = add(piston_pos, (dir.0 * 2, dir.1 * 2, dir.2 * 2));
    let id = get(beyond);
    if crate::is_replaceable(id) {
        return Some(Vec::new());
    }
    if !is_movable_block(id) || !crate::is_replaceable(get(head_cell)) {
        return None;
    }
    Some(vec![PistonMove {
        from: beyond,
        to: head_cell,
        block_id: id,
    }])
}

// ---------------------------------------------------------------------------
// P112 时序状态（不落盘；唯一 50ms ticker 经 advance_redstone_to_tick 推进）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct ButtonTemporal {
    expiry: u64,
    last_raw_powered: bool,
}

#[derive(Debug, Clone, Copy)]
struct ObserverTemporal {
    front: Pos,
    last_front_id: u16,
    pulse_until: Option<u64>,
}

/// 红石时序状态（`MutableWorld` 内存字段，重启从零重注册）：
/// - `tick` 与全服唯一 ticker 的 tick_count 对齐（`advance_redstone_to_tick`
///   接收该计数；库内单测用 `advance_redstone_ticks` 自增）。
/// - 中继器：`repeater_committed` 已生效输出 + `repeater_pending` (到期tick,值)
///   队列（新观测值与队尾不同才入队，保脉冲宽；锁定时清空队列保持输出）。
/// - 按钮/观察者：到期 tick（exclusive）+ 原始 powered 上升沿同步（管理员直写
///   powered=true 也会武装一个完整脉冲；按压路径经 `arm_button_pulse`）。
/// - 观察者：正前方原始 blockstate 参照（变化即武装 2 tick 脉冲并更新参照；
///   首次登记只存参照不发脉冲）。
/// - 火把：上次通断 + 60 tick 窗口内翻转时间戳；>8 次置 burnout 至 tick+160。
/// - `comparator_output` 仅快照诊断用（后台信号强度真值），求值每轮自算。
#[derive(Debug, Default)]
pub struct RedstoneTemporal {
    tick: u64,
    repeater_committed: HashMap<Pos, u8>,
    repeater_pending: HashMap<Pos, VecDeque<(u64, u8)>>,
    comparator_output: HashMap<Pos, u8>,
    buttons: HashMap<Pos, ButtonTemporal>,
    observers: HashMap<Pos, ObserverTemporal>,
    torch_last_on: HashMap<Pos, bool>,
    torch_toggles: HashMap<Pos, Vec<u64>>,
    torch_burnout_until: HashMap<Pos, u64>,
    container_signal: HashMap<Pos, u8>,
}

// ---------------------------------------------------------------------------
// MutableWorld 集成：同步重算 + 派生缓存提交（编辑路径调用，非 ticker 轮询）
// ---------------------------------------------------------------------------

/// 一次重算对外可见的一格变化（旧/新均为客户端可见态）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RedstoneEffect {
    pub pos: Pos,
    pub old_id: u16,
    pub new_id: u16,
}

impl crate::MutableWorld {
    /// 以本次编辑格为种子同步重算受影响网络：提交派生缓存，并对活塞边沿执行推/拉
    /// （产生真实原始编辑）。返回可见态变化表（供网络层按既有 BlockUpdate 广播）。
    /// 最多 3 轮（推链改变世界后以搬运格为种子再算，防活塞互推无限循环）。
    pub fn recompute_redstone_around(&self, seeds: &[Pos]) -> Vec<RedstoneEffect> {
        if seeds.is_empty() {
            return Vec::new();
        }
        let get = |p: Pos| self.get(p.0, p.1, p.2);
        let mut orig: HashMap<Pos, u16> = HashMap::new();
        let mut affected: HashSet<Pos> = seeds.iter().copied().collect();
        let mut current_seeds: Vec<Pos> = seeds.to_vec();

        for _pass in 0..3 {
            // P112：先同步种子触及的时序登记（按钮上升沿/观察者参照/新器件入册），
            // 再以时序快照求值；火把翻转若触发 burnout 则换快照重评一次（至多两评）。
            self.sync_redstone_temporal_seeds(&current_seeds);
            let dynamics = self.redstone_dynamics_snapshot();
            let mut eval = evaluate_dyn(&get, &current_seeds, &dynamics);
            if self.record_torch_transitions(&eval) {
                let dyn2 = self.redstone_dynamics_snapshot();
                eval = evaluate_dyn(&get, &current_seeds, &dyn2);
                let _ = self.record_torch_transitions(&eval);
            }
            self.schedule_redstone_repeaters(&get, &eval);
            let mut desired: HashMap<Pos, u16> = HashMap::new();
            for &w in &eval.wires {
                if let Some(id) = desired_visible(&get, &eval, w) {
                    desired.insert(w, id);
                }
            }
            for &p in eval.powered.keys() {
                if let Some(id) = desired_visible(&get, &eval, p) {
                    desired.insert(p, id);
                }
            }
            for &t in eval.torch_on.keys() {
                if let Some(id) = desired_visible(&get, &eval, t) {
                    desired.insert(t, id);
                }
            }
            for &p in eval
                .repeater_output
                .keys()
                .chain(eval.comparator_output.keys())
                .chain(eval.button_on.keys())
                .chain(eval.observer_on.keys())
            {
                if let Some(id) = desired_visible(&get, &eval, p) {
                    desired.insert(p, id);
                }
            }
            for &s in &current_seeds {
                affected.insert(s);
            }
            // 活塞边沿：只在通电状态翻转时推/拉（持续通电不重复推）。
            let mut pushed_any = false;
            let mut push_seeds: Vec<Pos> = Vec::new();
            let piston_positions: Vec<Pos> = eval
                .powered
                .keys()
                .copied()
                .filter(|&p| is_piston(get(p)))
                .collect();
            for p in piston_positions {
                let raw = get(p);
                let was_visible = orig
                    .get(&p)
                    .copied()
                    .unwrap_or_else(|| self.visible_block(p.0, p.1, p.2));
                // 注意：orig 是重算开始时的可见态；边沿判断须用“上一轮提交后的可见态”，
                // 多轮时用当前 visible_block（本轮提交前）。第一轮两者一致。
                let prev_visible = if _pass == 0 {
                    was_visible
                } else {
                    self.visible_block(p.0, p.1, p.2)
                };
                let was_extended = piston_is_extended(prev_visible);
                let now_powered = eval.powered[&p];
                if now_powered && !was_extended {
                    match plan_piston_push(&get, p) {
                        Some(moves) => {
                            desired.insert(p, piston_with_extended(raw, true));
                            if !moves.is_empty() {
                                pushed_any = true;
                                self.apply_piston_moves(
                                    &moves,
                                    &mut orig,
                                    &mut affected,
                                    &mut push_seeds,
                                );
                                push_seeds.push(p);
                            }
                        }
                        None => {
                            desired.insert(p, piston_with_extended(raw, piston_is_extended(raw)));
                        }
                    }
                } else if !now_powered && was_extended {
                    desired.insert(p, piston_with_extended(raw, false));
                    if piston_is_sticky(raw) {
                        if let Some(moves) = plan_piston_pull(&get, p) {
                            if !moves.is_empty() {
                                pushed_any = true;
                                self.apply_piston_moves(
                                    &moves,
                                    &mut orig,
                                    &mut affected,
                                    &mut push_seeds,
                                );
                                push_seeds.push(p);
                            }
                        }
                    }
                }
            }
            // 提交派生态：与原始态相同则删缓存条目（保持“派生不落盘”最小面）。
            for (&pos, &id) in &desired {
                orig.entry(pos)
                    .or_insert_with(|| self.visible_block(pos.0, pos.1, pos.2));
                affected.insert(pos);
                if id == get(pos) {
                    self.set_derived_block(pos, None);
                } else {
                    self.set_derived_block(pos, Some(id));
                }
            }
            // 清理本轮种子/搬运格上过期的派生态（已挖走/已搬走的格不再是派生型时删条目）。
            for &pos in current_seeds.iter().chain(push_seeds.iter()) {
                if !desired.contains_key(&pos) {
                    self.set_derived_block(pos, None);
                }
            }
            if !pushed_any {
                break;
            }
            current_seeds = push_seeds;
        }

        let mut poss: Vec<Pos> = affected.into_iter().collect();
        poss.sort_unstable();
        poss.dedup();
        let mut effects = Vec::new();
        for pos in poss {
            let Some(&old_id) = orig.get(&pos) else {
                continue;
            };
            let new_id = self.visible_block(pos.0, pos.1, pos.2);
            if old_id != new_id {
                effects.push(RedstoneEffect {
                    pos,
                    old_id,
                    new_id,
                });
            }
        }
        effects
    }

    fn apply_piston_moves(
        &self,
        moves: &[PistonMove],
        orig: &mut HashMap<Pos, u16>,
        affected: &mut HashSet<Pos>,
        push_seeds: &mut Vec<Pos>,
    ) {
        for m in moves {
            orig.entry(m.from)
                .or_insert_with(|| self.visible_block(m.from.0, m.from.1, m.from.2));
            orig.entry(m.to)
                .or_insert_with(|| self.visible_block(m.to.0, m.to.1, m.to.2));
            affected.insert(m.from);
            affected.insert(m.to);
            push_seeds.push(m.from);
            push_seeds.push(m.to);
        }
        // 先清源格再写目标格：链内 to==from 的重叠在第二步落位后不被误清。
        for m in moves {
            self.set(m.from.0, m.from.1, m.from.2, crate::AIR_BLOCK_ID);
        }
        for m in moves {
            self.set(m.to.0, m.to.1, m.to.2, m.block_id);
        }
    }

    /// 全量重算（重启后、后台刷新口径）：以全部红石相关原始 override 为种子。
    pub fn recompute_redstone_all(&self) -> Vec<RedstoneEffect> {
        let seeds: Vec<Pos> = self
            .overrides_snapshot()
            .into_iter()
            .filter(|(_, id)| is_redstone_related(*id))
            .map(|(pos, _)| pos)
            .collect();
        self.recompute_redstone_around(&seeds)
    }

    /// P112：当前时序 tick（与全服唯一 ticker 的 tick_count 对齐；未接入
    /// ticker 时由 `advance_redstone_ticks` 自增）。
    pub fn redstone_tick(&self) -> u64 {
        self.lock_redstone_temporal().tick
    }

    fn redstone_dynamics_snapshot(&self) -> RedstoneDynamics {
        let t = self.lock_redstone_temporal();
        RedstoneDynamics {
            tick: t.tick,
            repeater_output: t.repeater_committed.clone(),
            button_expiry: t
                .buttons
                .iter()
                .map(|(&p, e)| (p, e.expiry))
                .collect(),
            observer_expiry: t
                .observers
                .iter()
                .filter_map(|(&p, e)| e.pulse_until.map(|u| (p, u)))
                .collect(),
            torch_burnout_until: t.torch_burnout_until.clone(),
            container_signal: t.container_signal.clone(),
        }
    }

    /// 同步种子触及格的时序登记（锁外预读世界、锁内只改表）：
    /// 新中继器按原始 powered 入册 committed；按钮原始 powered 上升沿武装脉冲；
    /// 观察者（本身入册存前方参照，正前方变化武装脉冲）；已挖走的器件摘除登记。
    fn sync_redstone_temporal_seeds(&self, seeds: &[Pos]) {
        let mut pre: HashMap<Pos, u16> = HashMap::new();
        for &s in seeds {
            pre.entry(s).or_insert_with(|| self.get(s.0, s.1, s.2));
            for q in neighbors6(s) {
                pre.entry(q).or_insert_with(|| self.get(q.0, q.1, q.2));
            }
            let sid = pre[&s];
            if is_observer(sid) {
                let f = facing_vector(observer_facing_index(sid));
                let front = (s.0 + f.0, s.1 + f.1, s.2 + f.2);
                pre.entry(front).or_insert_with(|| self.get(front.0, front.1, front.2));
            }
        }
        let tg = |p: Pos| pre.get(&p).copied().unwrap_or(crate::AIR_BLOCK_ID);
        let mut t = self.lock_redstone_temporal();
        let tick = t.tick;
        for &s in seeds {
            let id = tg(s);
            if is_repeater(id) {
                t.repeater_committed.entry(s).or_insert(if repeater_is_powered(id) {
                    MAX_SIGNAL
                } else {
                    0
                });
            } else {
                t.repeater_committed.remove(&s);
                t.repeater_pending.remove(&s);
            }
            if is_comparator(id) {
                t.comparator_output.entry(s).or_insert(
                    if comparator_is_powered(id) {
                        MAX_SIGNAL
                    } else {
                        0
                    },
                );
            } else {
                t.comparator_output.remove(&s);
            }
            if is_button(id) {
                let raw = button_is_powered(id);
                let e = t.buttons.entry(s).or_insert(ButtonTemporal {
                    expiry: 0,
                    last_raw_powered: false,
                });
                if raw && !e.last_raw_powered {
                    e.expiry = tick + button_pulse_ticks(id);
                }
                e.last_raw_powered = raw;
            } else {
                t.buttons.remove(&s);
            }
            if is_observer(id) {
                let f = facing_vector(observer_facing_index(id));
                let front = (s.0 + f.0, s.1 + f.1, s.2 + f.2);
                match t.observers.get(&s) {
                    Some(e) if e.front == front => {}
                    _ => {
                        t.observers.insert(
                            s,
                            ObserverTemporal {
                                front,
                                last_front_id: tg(front),
                                pulse_until: None,
                            },
                        );
                    }
                }
            } else {
                t.observers.remove(&s);
            }
            if !is_redstone_torch(id) {
                t.torch_last_on.remove(&s);
                t.torch_toggles.remove(&s);
                t.torch_burnout_until.remove(&s);
            }
            // 邻居观察者是否正盯着种子格：原始态变化即发脉冲（锁内已经由预读比对）。
            for q in neighbors6(s) {
                let qid = tg(q);
                if !is_observer(qid) {
                    continue;
                }
                let f = facing_vector(observer_facing_index(qid));
                if (q.0 + f.0, q.1 + f.1, q.2 + f.2) != s {
                    continue;
                }
                match t.observers.get_mut(&q) {
                    Some(e) if e.front == s => {
                        if e.last_front_id != id {
                            e.last_front_id = id;
                            e.pulse_until = Some(tick + OBSERVER_PULSE_TICKS);
                        }
                    }
                    _ => {
                        t.observers.insert(
                            q,
                            ObserverTemporal {
                                front: s,
                                last_front_id: id,
                                pulse_until: None,
                            },
                        );
                    }
                }
            }
        }
    }

    /// 火把通断翻转记账：60 tick 窗口内翻转 >8 次则置 burnout（返回 true =
    /// 触发，重算层换快照重评）。首次见到只存基线不计数；burnout 中不计数。
    fn record_torch_transitions(&self, eval: &RedstoneEval) -> bool {
        if eval.torch_on.is_empty() {
            return false;
        }
        let mut t = self.lock_redstone_temporal();
        let tick = t.tick;
        let mut triggered = false;
        let mut poss: Vec<Pos> = eval.torch_on.keys().copied().collect();
        poss.sort_unstable();
        for pos in poss {
            let on = eval.torch_on[&pos];
            if t.torch_burnout_until
                .get(&pos)
                .map(|&u| tick < u)
                .unwrap_or(false)
            {
                t.torch_last_on.insert(pos, on);
                continue;
            }
            match t.torch_last_on.get(&pos).copied() {
                None => {
                    t.torch_last_on.insert(pos, on);
                }
                Some(prev) if prev != on => {
                    t.torch_last_on.insert(pos, on);
                    let fire = {
                        let v = t.torch_toggles.entry(pos).or_default();
                        v.push(tick);
                        v.retain(|&ts| tick.saturating_sub(ts) < TORCH_BURNOUT_WINDOW_TICKS);
                        if v.len() > TORCH_BURNOUT_TOGGLE_LIMIT {
                            v.clear();
                            true
                        } else {
                            false
                        }
                    };
                    if fire {
                        t.torch_burnout_until
                            .insert(pos, tick + TORCH_BURNOUT_TICKS);
                        triggered = true;
                    }
                }
                Some(_) => {}
            }
        }
        triggered
    }

    /// 中继器排程：未锁定时把本轮观测输入（与已生效值/队尾不同才入队，
    /// 到期 tick = 当前 tick + delay 档）压入队列；锁定时清队列保持输出。
    /// 同时刷新比较器快照缓存（后台信号真值）。
    fn schedule_redstone_repeaters<F: Fn(Pos) -> u16>(&self, get: &F, eval: &RedstoneEval) {
        let mut plans: Vec<(Pos, u8, bool, u64)> = Vec::new();
        for &pos in eval.repeater_output.keys() {
            let input = eval.repeater_input.get(&pos).copied().unwrap_or(0);
            let locked = eval.repeater_locked.get(&pos).copied().unwrap_or(false);
            let delay = u64::from(repeater_delay(get(pos)).max(1));
            plans.push((pos, input, locked, delay));
        }
        if plans.is_empty() && eval.comparator_output.is_empty() {
            return;
        }
        let mut t = self.lock_redstone_temporal();
        let tick = t.tick;
        for (pos, input, locked, delay) in plans {
            let committed = *t
                .repeater_committed
                .entry(pos)
                .or_insert(eval.repeater_output[&pos].min(MAX_SIGNAL));
            if locked {
                t.repeater_pending.remove(&pos);
                continue;
            }
            let reference = t
                .repeater_pending
                .get(&pos)
                .and_then(|q| q.back())
                .map(|&(_, v)| v)
                .unwrap_or(committed);
            if input != reference {
                t.repeater_pending
                    .entry(pos)
                    .or_default()
                    .push_back((tick + delay, input.min(MAX_SIGNAL)));
            }
        }
        for (&pos, &out) in &eval.comparator_output {
            t.comparator_output.insert(pos, out);
        }
    }

    /// 武装/刷新按钮脉冲（到期 tick = 当前时序 tick + 该按钮脉冲时长）。
    /// 非按钮返回 false。按压路径（mc-network 右键）与原始上升沿同步两路共用本表，
    /// 按压时原始 powered 已由调用方落为 true，本函数只登记时序不改世界。
    pub fn arm_button_pulse(&self, pos: Pos) -> bool {
        let id = self.get(pos.0, pos.1, pos.2);
        if !is_button(id) {
            return false;
        }
        let mut t = self.lock_redstone_temporal();
        let expiry = t.tick + button_pulse_ticks(id);
        t.buttons.insert(
            pos,
            ButtonTemporal {
                expiry,
                last_raw_powered: true,
            },
        );
        true
    }

    /// 按压按钮（mc-world 侧完整入口）：原始 powered 落 true + 武装脉冲 +
    /// 同步重算；返回可见态变化表。非按钮返回空表。
    pub fn press_button(&self, pos: Pos) -> Vec<RedstoneEffect> {
        let id = self.get(pos.0, pos.1, pos.2);
        if !is_button(id) {
            return Vec::new();
        }
        if !button_is_powered(id) {
            self.set(pos.0, pos.1, pos.2, button_with_powered(id, true));
        }
        self.arm_button_pulse(pos);
        self.recompute_redstone_around(&[pos])
    }

    /// 同步容器满载度信号（mc-network 唯一 ticker 每拍从箱子会话算出后传入）：
    /// 与已存值不同的格以该格为种子重算（比较器随之更新），无变化不重算。
    pub fn sync_redstone_container_signals(
        &self,
        signals: &HashMap<Pos, u8>,
    ) -> Vec<RedstoneEffect> {
        let changed: Vec<Pos> = {
            let mut t = self.lock_redstone_temporal();
            let mut ch: Vec<Pos> = Vec::new();
            for (&pos, &v) in signals {
                if t.container_signal.get(&pos).copied() != Some(v.min(MAX_SIGNAL)) {
                    ch.push(pos);
                }
            }
            for &pos in t.container_signal.keys() {
                if !signals.contains_key(&pos) {
                    ch.push(pos);
                }
            }
            t.container_signal = signals
                .iter()
                .map(|(&p, &v)| (p, v.min(MAX_SIGNAL)))
                .collect();
            ch
        };
        if changed.is_empty() {
            return Vec::new();
        }
        self.recompute_redstone_around(&changed)
    }

    /// 推进时序到目标 tick（唯一 ticker 调用，target = 全局 tick_count）：
    /// 跳跃式前进（只在下一到期事件或 target 处停步重算），逐步应用到期事件
    /// （中继队列出队、按钮/观察者脉冲到期、火把 burnout 恢复）。target 不回退。
    pub fn advance_redstone_to_tick(&self, target: u64) -> Vec<RedstoneEffect> {
        let mut effects: Vec<RedstoneEffect> = Vec::new();
        loop {
            let (cur, next_due) = {
                let t = self.lock_redstone_temporal();
                let mut nd: Option<u64> = None;
                let upd = |v: u64, nd: &mut Option<u64>| {
                    if v > t.tick {
                        *nd = Some(nd.map_or(v, |x| x.min(v)));
                    }
                };
                for q in t.repeater_pending.values() {
                    if let Some(&(d, _)) = q.front() {
                        upd(d, &mut nd);
                    }
                }
                for e in t.buttons.values() {
                    upd(e.expiry, &mut nd);
                }
                for e in t.observers.values() {
                    if let Some(u) = e.pulse_until {
                        upd(u, &mut nd);
                    }
                }
                for &u in t.torch_burnout_until.values() {
                    upd(u, &mut nd);
                }
                (t.tick, nd)
            };
            if cur >= target {
                break;
            }
            let mut step = next_due.map_or(target, |d| d.min(target));
            if step <= cur {
                step = cur + 1;
            }
            let mut seeds: Vec<Pos> = Vec::new();
            {
                let mut t = self.lock_redstone_temporal();
                let prev = t.tick;
                t.tick = step;
                let rpos: Vec<Pos> = t.repeater_pending.keys().copied().collect();
                for pos in rpos {
                    let mut applied: Option<u8> = None;
                    if let Some(q) = t.repeater_pending.get_mut(&pos) {
                        while q.front().map(|&(d, _)| d <= step).unwrap_or(false) {
                            applied = Some(q.pop_front().unwrap().1);
                        }
                    }
                    if t.repeater_pending
                        .get(&pos)
                        .map(|q| q.is_empty())
                        .unwrap_or(true)
                    {
                        t.repeater_pending.remove(&pos);
                    }
                    if let Some(v) = applied {
                        t.repeater_committed.insert(pos, v);
                        seeds.push(pos);
                    }
                }
                for (&pos, e) in t.buttons.iter() {
                    if e.expiry > prev && e.expiry <= step {
                        seeds.push(pos);
                    }
                }
                for (&pos, e) in t.observers.iter() {
                    if let Some(u) = e.pulse_until {
                        if u > prev && u <= step {
                            seeds.push(pos);
                        }
                    }
                }
                for (&pos, &u) in t.torch_burnout_until.iter() {
                    if u > prev && u <= step {
                        seeds.push(pos);
                    }
                }
            }
            if !seeds.is_empty() {
                seeds.sort_unstable();
                seeds.dedup();
                effects.extend(self.recompute_redstone_around(&seeds));
            }
        }
        effects
    }

    /// 相对推进 n tick（库内测试/无 ticker 嵌入用；生产请用
    /// `advance_redstone_to_tick(全局 tick_count)`）。
    pub fn advance_redstone_ticks(&self, n: u64) -> Vec<RedstoneEffect> {
        let cur = self.redstone_tick();
        self.advance_redstone_to_tick(cur.saturating_add(n))
    }

    /// 后台只读快照：通电的红石相关格计数 + 按坐标序的前 `limit` 个样本（pos, signal, visible_id）。
    pub fn redstone_powered_snapshot(&self, limit: usize) -> (usize, Vec<(Pos, u8, u16)>) {
        // 中继器/比较器信号强度真值在时序表（可见态只有布尔位），先在锁内抄出。
        let (rep_out, comp_out) = {
            let t = self.lock_redstone_temporal();
            (t.repeater_committed.clone(), t.comparator_output.clone())
        };
        let mut rows: Vec<(Pos, u8, u16)> = self
            .overrides_snapshot()
            .into_iter()
            .filter(|(_, id)| is_redstone_related(*id))
            .filter_map(|(pos, _)| {
                let visible = self.visible_block(pos.0, pos.1, pos.2);
                let signal = if is_repeater(visible) {
                    rep_out.get(&pos).copied().unwrap_or(0)
                } else if is_comparator(visible) {
                    comp_out.get(&pos).copied().unwrap_or(0)
                } else {
                    signal_of_visible(visible)
                };
                (signal > 0).then_some((pos, signal, visible))
            })
            .collect();
        rows.sort_by_key(|r| r.0);
        let count = rows.len();
        rows.truncate(limit);
        (count, rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn world_of(entries: &[(Pos, u16)]) -> impl Fn(Pos) -> u16 {
        let map: HashMap<Pos, u16> = entries.iter().copied().collect();
        move |p: Pos| map.get(&p).copied().unwrap_or(crate::AIR_BLOCK_ID)
    }

    const STONE: u16 = crate::STONE_BLOCK_ID;

    #[test]
    fn p101_blockstate_ids_come_from_registry() {
        assert_eq!(REDSTONE_BLOCK_ID, 13078);
        assert_eq!(REDSTONE_WIRE_FIRST_ID, 5567);
        assert_eq!(REDSTONE_WIRE_DEFAULT_ID, 6727);
        assert_eq!(REDSTONE_TORCH_ON_ID, 8555);
        assert_eq!(REDSTONE_TORCH_OFF_ID, 8556);
        assert_eq!(REDSTONE_LAMP_LIT_ID, 11213);
        assert_eq!(REDSTONE_LAMP_UNLIT_ID, 11214);
        assert_eq!(LEVER_FIRST_ID, 8439);
        assert_eq!(LEVER_DEFAULT_ID, 8448);
        assert_eq!(PISTON_FIRST_ID, 2373);
        assert_eq!(PISTON_DEFAULT_ID, 2379);
        assert_eq!(
            Some(REDSTONE_WIRE_DEFAULT_ID as u32),
            mc_registry::block_id("minecraft:redstone_wire")
        );
        assert_eq!(
            Some(REDSTONE_LAMP_UNLIT_ID as u32),
            mc_registry::block_id("minecraft:redstone_lamp")
        );
        // 区间计数与生成表一致（防漂移）。
        assert_eq!(
            mc_registry::block_state_id("minecraft:redstone_wire", 1295),
            Some(6862)
        );
        assert_eq!(
            mc_registry::block_state_id("minecraft:redstone_wire", 1296),
            None
        );
        assert_eq!(
            mc_registry::block_state_id("minecraft:lever", 23),
            Some(8462)
        );
        assert_eq!(mc_registry::block_state_id("minecraft:lever", 24), None);
        assert_eq!(
            mc_registry::block_state_id("minecraft:oak_door", 63),
            Some(7306)
        );
        assert_eq!(mc_registry::block_state_id("minecraft:oak_door", 64), None);
        assert_eq!(DOOR_FIRST_IDS.len(), 22);
        for (i, first) in DOOR_FIRST_IDS.iter().enumerate() {
            assert_eq!(
                mc_registry::block_state_id(DOOR_NAMES[i], 0),
                Some(*first as u32),
                "door {} first-state drift",
                DOOR_NAMES[i]
            );
        }
    }

    #[test]
    fn p101_wire_state_formula_matches_default_and_power() {
        // 默认 (全 none, power=0) 必须等于注册表默认态——公式权重证据。
        assert_eq!(
            wire_state(
                0,
                WireSide::None,
                WireSide::None,
                WireSide::None,
                WireSide::None
            ),
            REDSTONE_WIRE_DEFAULT_ID
        );
        // 全 none + power=15 → 区间末态 6862。
        assert_eq!(
            wire_state(
                15,
                WireSide::None,
                WireSide::None,
                WireSide::None,
                WireSide::None
            ),
            6862
        );
        assert_eq!(wire_power(6862), 15);
        assert_eq!(wire_power(REDSTONE_WIRE_DEFAULT_ID), 0);
        // 单向 Side 连接不窜位：east=Side 其余 none/power=0。
        let id = wire_state(
            0,
            WireSide::Side,
            WireSide::None,
            WireSide::None,
            WireSide::None,
        );
        assert_eq!(id, REDSTONE_WIRE_DEFAULT_ID - 432);
    }

    #[test]
    fn p101_lever_toggle_flips_only_powered_bit() {
        assert!(!lever_is_powered(LEVER_DEFAULT_ID));
        let on = lever_toggled(LEVER_DEFAULT_ID);
        assert!(lever_is_powered(on));
        assert_eq!(on, LEVER_DEFAULT_ID - 1, "默认态翻转 powered 应只动末位");
        assert_eq!(lever_toggled(on), LEVER_DEFAULT_ID);
        assert_eq!(lever_with_powered(LEVER_DEFAULT_ID, true), on);
        assert_eq!(lever_with_powered(on, false), LEVER_DEFAULT_ID);
        // 任意面/朝向的拉杆翻转都只动末位。
        for idx in 0..24u16 {
            let id = LEVER_FIRST_ID + idx;
            assert_eq!(lever_toggled(lever_toggled(id)), id, "idx={idx}");
            assert_eq!(lever_is_powered(id), idx % 2 == 0, "idx={idx}");
        }
    }

    #[test]
    fn p101_door_powered_bits_preserve_other_attributes() {
        assert!(!door_is_open(
            crate::registry_id(mc_registry::BLOCKS, "minecraft:oak_door") as u16
        ));
        let def = 7254u16; // oak_door 默认（north/lower/left/closed/unpowered）
        let on = door_with_powered(def, true);
        assert!(door_is_open(on));
        assert_eq!(on, def - 3, "通电门只清 open+powered 两位（true 在前）");
        assert_eq!(door_with_powered(on, false), def);
        // 其它 facing/half/hinge 组合两位保位。
        for idx in 0..64u16 {
            let id = 7243 + idx;
            // 高位（facing/half/hinge）保位：以区间内索引掩码（起点 7243 非 4 对齐）。
            let hi = |x: u16| (x - 7243) & !3;
            assert_eq!(
                hi(door_with_powered(door_with_powered(id, true), false)),
                hi(id),
                "idx={idx}"
            );
            assert_eq!(
                hi(door_with_powered(door_with_powered(id, false), true)),
                hi(id),
                "idx={idx}"
            );
            assert_eq!(door_with_powered(id, true) - 7243, idx & !3, "idx={idx}");
            assert_eq!(door_with_powered(id, false) - 7243, idx | 3, "idx={idx}");
        }
    }

    #[test]
    fn p101_piston_state_mapping_preserves_facing() {
        // 默认 north/retracted；伸出只清 extended 位（前 6 态）。
        assert_eq!(
            piston_with_extended(PISTON_DEFAULT_ID, true),
            PISTON_FIRST_ID
        );
        assert_eq!(
            piston_with_extended(PISTON_FIRST_ID, false),
            PISTON_DEFAULT_ID
        );
        assert!(!piston_is_extended(PISTON_DEFAULT_ID));
        assert!(piston_is_extended(PISTON_FIRST_ID));
        assert_eq!(
            piston_facing_index(PISTON_DEFAULT_ID),
            0,
            "默认 facing=north"
        );
        assert_eq!(facing_vector(0), (0, 0, -1));
        assert_eq!(facing_vector(1), (1, 0, 0));
        assert_eq!(facing_vector(4), (0, 1, 0));
        // east 伸出 ↔ east 收回互翻、朝向不变。
        let east_retracted = PISTON_FIRST_ID + 6 + 1;
        assert_eq!(
            piston_with_extended(east_retracted, true),
            PISTON_FIRST_ID + 1
        );
        assert_eq!(piston_facing_index(east_retracted), 1);
    }

    #[test]
    fn p101_flat_wire_attenuation_chain_15_to_0() {
        let mut entries = vec![((0, 64, 0), REDSTONE_BLOCK_ID)];
        for x in 1..=17 {
            entries.push(((x, 64, 0), REDSTONE_WIRE_DEFAULT_ID));
        }
        let get = world_of(&entries);
        let ev = evaluate(&get, &[(1, 64, 0)]);
        assert_eq!(ev.wire_power_at((1, 64, 0)), 15, "紧邻红石块的线满功率");
        for x in 2..=15 {
            assert_eq!(
                ev.wire_power_at((x, 64, 0)),
                16 - x as u8,
                "x={x} 应衰减 1/格"
            );
        }
        assert_eq!(ev.wire_power_at((16, 64, 0)), 0);
        assert_eq!(ev.wire_power_at((17, 64, 0)), 0);
    }

    #[test]
    fn p101_no_source_wire_is_zero_and_lamp_unpowered() {
        let get = world_of(&[
            ((1, 64, 0), REDSTONE_WIRE_DEFAULT_ID),
            ((2, 64, 0), REDSTONE_WIRE_DEFAULT_ID),
            ((3, 64, 0), REDSTONE_LAMP_UNLIT_ID),
        ]);
        let ev = evaluate(&get, &[(2, 64, 0)]);
        assert_eq!(ev.wire_power_at((1, 64, 0)), 0);
        assert_eq!(ev.powered.get(&(3, 64, 0)), Some(&false));
        assert_eq!(
            desired_visible(&get, &ev, (3, 64, 0)),
            Some(REDSTONE_LAMP_UNLIT_ID)
        );
    }

    #[test]
    fn p101_uphill_costs_extra_downhill_free() {
        // 上坡：块(0,64) → 线(1,64)=15 → 上坡线(2,65)=13 → 再上坡(3,66)=11 → 平(4,66)=10。
        let get = world_of(&[
            ((0, 64, 0), REDSTONE_BLOCK_ID),
            ((1, 64, 0), REDSTONE_WIRE_DEFAULT_ID),
            ((2, 65, 0), REDSTONE_WIRE_DEFAULT_ID),
            ((3, 66, 0), REDSTONE_WIRE_DEFAULT_ID),
            ((4, 66, 0), REDSTONE_WIRE_DEFAULT_ID),
        ]);
        let ev = evaluate(&get, &[(1, 64, 0)]);
        assert_eq!(ev.wire_power_at((1, 64, 0)), 15);
        assert_eq!(ev.wire_power_at((2, 65, 0)), 13, "上坡每格额外 -1");
        assert_eq!(ev.wire_power_at((3, 66, 0)), 11);
        assert_eq!(ev.wire_power_at((4, 66, 0)), 10);
        // 下坡：块(0,66) → 线(1,66)=15 → 下坡(2,65)=15 不衰减 → 下坡(3,64)=15 → 平(4,64)=14。
        let get2 = world_of(&[
            ((0, 66, 0), REDSTONE_BLOCK_ID),
            ((1, 66, 0), REDSTONE_WIRE_DEFAULT_ID),
            ((2, 65, 0), REDSTONE_WIRE_DEFAULT_ID),
            ((3, 64, 0), REDSTONE_WIRE_DEFAULT_ID),
            ((4, 64, 0), REDSTONE_WIRE_DEFAULT_ID),
        ]);
        let ev2 = evaluate(&get2, &[(1, 66, 0)]);
        assert_eq!(ev2.wire_power_at((1, 66, 0)), 15);
        assert_eq!(ev2.wire_power_at((2, 65, 0)), 15, "下坡不衰减");
        assert_eq!(ev2.wire_power_at((3, 64, 0)), 15, "下坡不衰减");
        assert_eq!(ev2.wire_power_at((4, 64, 0)), 14, "下坡后平地恢复每格 -1");
    }

    #[test]
    fn p101_torch_is_constant_source_unless_adjacent_powered() {
        // 火把单独供线：线 15、灯亮。
        let get = world_of(&[
            ((0, 64, 0), REDSTONE_TORCH_ON_ID),
            ((1, 64, 0), REDSTONE_WIRE_DEFAULT_ID),
            ((2, 64, 0), REDSTONE_LAMP_UNLIT_ID),
        ]);
        let ev = evaluate(&get, &[(0, 64, 0)]);
        assert_eq!(ev.torch_on.get(&(0, 64, 0)), Some(&true));
        assert_eq!(ev.wire_power_at((1, 64, 0)), 15);
        assert_eq!(ev.powered.get(&(2, 64, 0)), Some(&true));

        // 火把上方贴红石块：火把被关闭，线只剩（无源）0，灯灭。
        let get2 = world_of(&[
            ((0, 64, 0), REDSTONE_TORCH_ON_ID),
            ((0, 65, 0), REDSTONE_BLOCK_ID),
            ((1, 64, 0), REDSTONE_WIRE_DEFAULT_ID),
            ((2, 64, 0), REDSTONE_LAMP_UNLIT_ID),
        ]);
        let ev2 = evaluate(&get2, &[(0, 64, 0)]);
        assert_eq!(
            ev2.torch_on.get(&(0, 64, 0)),
            Some(&false),
            "相邻 powered 应熄火把"
        );
        assert_eq!(
            desired_visible(&get2, &ev2, (0, 64, 0)),
            Some(REDSTONE_TORCH_OFF_ID)
        );
        assert_eq!(
            ev2.wire_power_at((1, 64, 0)),
            0,
            "红石块在斜对角不直供该线（十字邻接口径）"
        );
        assert_eq!(ev2.powered.get(&(2, 64, 0)), Some(&false));

        // 线被红石块供电、火把贴在线上方：火把被线关闭，线仍由红石块供电（无振荡回路）。
        let get3 = world_of(&[
            ((0, 64, 0), REDSTONE_BLOCK_ID),
            ((1, 64, 0), REDSTONE_WIRE_DEFAULT_ID),
            ((2, 64, 0), REDSTONE_WIRE_DEFAULT_ID),
            ((2, 65, 0), REDSTONE_TORCH_ON_ID),
        ]);
        let ev3 = evaluate(&get3, &[(2, 65, 0)]);
        assert_eq!(ev3.torch_on.get(&(2, 65, 0)), Some(&false));
        assert_eq!(ev3.wire_power_at((2, 64, 0)), 14);
    }

    #[test]
    fn p101_lever_on_off_drives_wire() {
        let on_id = lever_with_powered(LEVER_DEFAULT_ID, true);
        let get_on = world_of(&[
            ((0, 64, 0), on_id),
            ((1, 64, 0), REDSTONE_WIRE_DEFAULT_ID),
            ((2, 64, 0), REDSTONE_LAMP_UNLIT_ID),
        ]);
        let ev = evaluate(&get_on, &[(0, 64, 0)]);
        assert_eq!(ev.wire_power_at((1, 64, 0)), 15);
        assert_eq!(
            desired_visible(&get_on, &ev, (2, 64, 0)),
            Some(REDSTONE_LAMP_LIT_ID)
        );

        let get_off = world_of(&[
            ((0, 64, 0), LEVER_DEFAULT_ID),
            ((1, 64, 0), REDSTONE_WIRE_DEFAULT_ID),
            ((2, 64, 0), REDSTONE_LAMP_UNLIT_ID),
        ]);
        let ev2 = evaluate(&get_off, &[(0, 64, 0)]);
        assert_eq!(ev2.wire_power_at((1, 64, 0)), 0);
        assert_eq!(ev2.powered.get(&(2, 64, 0)), Some(&false));
    }

    #[test]
    fn p101_door_adjacent_to_powered_wire_opens() {
        let door = 7254u16;
        let get = world_of(&[
            ((0, 64, 0), REDSTONE_BLOCK_ID),
            ((1, 64, 0), REDSTONE_WIRE_DEFAULT_ID),
            ((2, 64, 0), door),
        ]);
        let ev = evaluate(&get, &[(1, 64, 0)]);
        assert_eq!(ev.powered.get(&(2, 64, 0)), Some(&true));
        let desired = desired_visible(&get, &ev, (2, 64, 0)).unwrap();
        assert!(door_is_open(desired));
        assert_eq!(
            desired, 7251,
            "默认门通电态 = 默认 - 3（open+powered 位清零）"
        );
        // 无电时同一门保持默认关闭态。
        let get2 = world_of(&[((2, 64, 0), door)]);
        let ev2 = evaluate(&get2, &[(2, 64, 0)]);
        assert_eq!(desired_visible(&get2, &ev2, (2, 64, 0)), Some(door));
    }

    #[test]
    fn p101_lamp_powered_through_conductive_solid_one_hop() {
        // 线 → 石头（弱供电固体）→ 灯：灯应亮；玻璃则不导电（MVP 否决名单）。
        let get = world_of(&[
            ((0, 64, 0), REDSTONE_BLOCK_ID),
            ((1, 64, 0), REDSTONE_WIRE_DEFAULT_ID),
            ((2, 64, 0), STONE),
            ((3, 64, 0), REDSTONE_LAMP_UNLIT_ID),
        ]);
        let ev = evaluate(&get, &[(1, 64, 0)]);
        assert_eq!(
            ev.powered.get(&(3, 64, 0)),
            Some(&true),
            "经导电固体一跳应激活灯"
        );
        assert!(is_conductive_solid(STONE));
        assert!(!is_conductive_solid(
            crate::registry_id(mc_registry::BLOCKS, "minecraft:glass") as u16
        ));
    }

    #[test]
    fn p101_wire_desired_state_carries_power_and_connections() {
        let get = world_of(&[
            ((0, 64, 0), REDSTONE_BLOCK_ID),
            ((1, 64, 0), REDSTONE_WIRE_DEFAULT_ID),
            ((2, 64, 0), REDSTONE_WIRE_DEFAULT_ID),
        ]);
        let ev = evaluate(&get, &[(1, 64, 0)]);
        // (1)：power=15，east 连线 → Side；其余 none。
        assert_eq!(
            desired_visible(&get, &ev, (1, 64, 0)),
            Some(wire_state(
                15,
                WireSide::Side,
                WireSide::None,
                WireSide::None,
                WireSide::None
            ))
        );
        // (2)：power=14，west 连线 → Side。
        assert_eq!(
            desired_visible(&get, &ev, (2, 64, 0)),
            Some(wire_state(
                14,
                WireSide::None,
                WireSide::None,
                WireSide::None,
                WireSide::Side
            ))
        );
        assert_eq!(
            wire_power(desired_visible(&get, &ev, (2, 64, 0)).unwrap()),
            14
        );
    }

    #[test]
    fn p101_piston_push_plans_chain_and_blocks() {
        // facing=north：链 石石 + 落点空气。
        let get = world_of(&[
            ((0, 64, 0), PISTON_DEFAULT_ID),
            ((0, 64, -1), STONE),
            ((0, 64, -2), STONE),
        ]);
        let moves = plan_piston_push(&get, (0, 64, 0)).expect("2 石可推");
        assert_eq!(moves.len(), 2);
        assert_eq!(
            moves[0],
            PistonMove {
                from: (0, 64, -1),
                to: (0, 64, -2),
                block_id: STONE
            }
        );
        assert_eq!(moves[1].to, (0, 64, -3));
        // 前方无物：纯伸出（空表）。
        let get2 = world_of(&[((0, 64, 0), PISTON_DEFAULT_ID)]);
        assert_eq!(plan_piston_push(&get2, (0, 64, 0)), Some(vec![]));
        // 基岩挡链：整链失败。
        let bedrock = crate::registry_id(mc_registry::BLOCKS, "minecraft:bedrock") as u16;
        let get3 = world_of(&[((0, 64, 0), PISTON_DEFAULT_ID), ((0, 64, -1), bedrock)]);
        assert_eq!(plan_piston_push(&get3, (0, 64, 0)), None);
        assert!(is_immovable_block(bedrock));
        // 12 石上限：12 可推、13 不可推。
        let mut e12 = vec![((0, 64, 0), PISTON_DEFAULT_ID)];
        for i in 1..=12 {
            e12.push(((0, 64, -i), STONE));
        }
        assert_eq!(
            plan_piston_push(&world_of(&e12), (0, 64, 0)).map(|v| v.len()),
            Some(12)
        );
        let mut e13 = e12.clone();
        e13.push(((0, 64, -13), STONE));
        assert_eq!(
            plan_piston_push(&world_of(&e13), (0, 64, 0)),
            None,
            "13 连超原版上限 12"
        );
    }

    #[test]
    fn p101_mutable_world_recompute_drives_lamp_and_undoes_on_dig() {
        let w = crate::MutableWorld::new(42);
        let (y, z) = (100, 0);
        w.set(0, y, z, REDSTONE_BLOCK_ID);
        w.set(1, y, z, REDSTONE_WIRE_DEFAULT_ID);
        w.set(2, y, z, REDSTONE_WIRE_DEFAULT_ID);
        w.set(3, y, z, REDSTONE_LAMP_UNLIT_ID);
        let effects = w.recompute_redstone_around(&[(0, y, z)]);
        assert_eq!(
            w.get(3, y, z),
            REDSTONE_LAMP_UNLIT_ID,
            "原始态仍是未亮灯（派生不写回原始）"
        );
        assert_eq!(w.visible_block(3, y, z), REDSTONE_LAMP_LIT_ID);
        assert!(effects.iter().any(|e| e.pos == (3, y, z)
            && e.new_id == REDSTONE_LAMP_LIT_ID
            && e.old_id == REDSTONE_LAMP_UNLIT_ID));
        assert_eq!(wire_power(w.visible_block(2, y, z)), 14);
        // 区块编码包含派生态（断线重进一致的载体）。
        let chunk = w.generate_chunk(mc_core::ChunkPos(0, 0));
        let in_chunk = |c: &crate::GeneratedChunk, x: i32, yy: i32, zz: i32| {
            let section = ((yy - crate::MIN_Y) >> 4) as usize;
            let ly = ((yy - crate::MIN_Y) & 15) as usize;
            c.sections[section][ly * 256 + zz as usize * 16 + x as usize]
        };
        assert_eq!(in_chunk(&chunk, 3, y, z), REDSTONE_LAMP_LIT_ID);
        // 挖掉红石块 → 重算：灯灭、线归零。
        w.set(0, y, z, crate::AIR_BLOCK_ID);
        let effects2 = w.recompute_redstone_around(&[(0, y, z)]);
        assert_eq!(w.visible_block(3, y, z), REDSTONE_LAMP_UNLIT_ID);
        assert!(effects2
            .iter()
            .any(|e| e.pos == (3, y, z) && e.new_id == REDSTONE_LAMP_UNLIT_ID));
    }

    #[test]
    fn p101_mutable_world_piston_pushes_once_and_retracts_without_pull() {
        let w = crate::MutableWorld::new(7);
        let (y, z) = (100, 10);
        w.set(20, y, z, PISTON_DEFAULT_ID); // facing=north（-z）
        w.set(20, y, z - 1, STONE);
        let lever_on = lever_with_powered(LEVER_DEFAULT_ID, true);
        w.set(21, y, z, lever_on);
        w.recompute_redstone_around(&[(21, y, z)]);
        assert_eq!(
            w.visible_block(20, y, z),
            PISTON_FIRST_ID,
            "拉杆通电 → 活塞伸出（派生态）"
        );
        assert_eq!(
            w.get(20, y, z - 1),
            crate::AIR_BLOCK_ID,
            "石头被推走，源格清空"
        );
        assert_eq!(w.get(20, y, z - 2), STONE, "石头前进一格（原始编辑落盘）");
        // 再算一次（持续通电）：不得重复推。
        w.recompute_redstone_around(&[(21, y, z)]);
        assert_eq!(w.get(20, y, z - 2), STONE);
        assert_eq!(
            w.get(20, y, z - 3),
            crate::AIR_BLOCK_ID,
            "持续通电不得二次推进"
        );
        // 拉杆关：活塞收回派生态，石头留在原处（普通活塞不拉）。
        w.set(21, y, z, LEVER_DEFAULT_ID);
        w.recompute_redstone_around(&[(21, y, z)]);
        assert_eq!(w.visible_block(20, y, z), PISTON_DEFAULT_ID);
        assert_eq!(w.get(20, y, z - 2), STONE);
    }

    #[test]
    fn p101_mutable_world_sticky_piston_pulls_on_retract() {
        let w = crate::MutableWorld::new(8);
        let (y, z) = (100, 30);
        w.set(40, y, z, STICKY_PISTON_FIRST_ID + 6); // sticky, north, retracted
        w.set(40, y, z - 1, STONE);
        w.set(41, y, z, lever_with_powered(LEVER_DEFAULT_ID, true));
        w.recompute_redstone_around(&[(41, y, z)]);
        assert!(piston_is_extended(w.visible_block(40, y, z)));
        assert_eq!(w.get(40, y, z - 2), STONE);
        w.set(41, y, z, LEVER_DEFAULT_ID);
        w.recompute_redstone_around(&[(41, y, z)]);
        assert!(!piston_is_extended(w.visible_block(40, y, z)));
        assert_eq!(w.get(40, y, z - 1), STONE, "黏性收回应拉回一格");
        assert_eq!(w.get(40, y, z - 2), crate::AIR_BLOCK_ID);
    }

    #[test]
    fn p101_restart_equivalence_derived_recomputed_from_persisted_sources() {
        let dir = std::env::temp_dir().join(format!("mc-p101-rt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (lamp, wire2, wire1, block, lever) = (
            (3, 100, 0),
            (2, 100, 0),
            (1, 100, 0),
            (0, 100, 0),
            (2, 101, 0),
        );
        let w = crate::MutableWorld::new(99);
        w.set(block.0, block.1, block.2, REDSTONE_BLOCK_ID);
        w.set(wire1.0, wire1.1, wire1.2, REDSTONE_WIRE_DEFAULT_ID);
        w.set(wire2.0, wire2.1, wire2.2, REDSTONE_WIRE_DEFAULT_ID);
        w.set(lamp.0, lamp.1, lamp.2, REDSTONE_LAMP_UNLIT_ID);
        w.set(
            lever.0,
            lever.1,
            lever.2,
            lever_with_powered(LEVER_DEFAULT_ID, true),
        );
        w.recompute_redstone_all();
        assert_eq!(
            w.visible_block(lamp.0, lamp.1, lamp.2),
            REDSTONE_LAMP_LIT_ID
        );
        let before_lamp = w.visible_block(lamp.0, lamp.1, lamp.2);
        let before_w1 = w.visible_block(wire1.0, wire1.1, wire1.2);
        let before_w2 = w.visible_block(wire2.0, wire2.1, wire2.2);
        w.save_to_dir(&dir).unwrap();

        // 重启等价：新世界读回原始 override；派生为空（未落盘）→ 重算后与重启前逐格一致。
        let w2 = crate::MutableWorld::load_from_dir(&dir, 99).unwrap();
        assert_eq!(
            w2.get(lamp.0, lamp.1, lamp.2),
            REDSTONE_LAMP_UNLIT_ID,
            "派生态不落盘：读回仍原始态"
        );
        assert_eq!(
            w2.visible_block(lamp.0, lamp.1, lamp.2),
            REDSTONE_LAMP_UNLIT_ID,
            "重算前无派生缓存"
        );
        assert!(
            lever_is_powered(w2.get(lever.0, lever.1, lever.2)),
            "拉杆开态是原始状态，应落盘"
        );
        w2.recompute_redstone_all();
        assert_eq!(w2.visible_block(lamp.0, lamp.1, lamp.2), before_lamp);
        assert_eq!(w2.visible_block(wire1.0, wire1.1, wire1.2), before_w1);
        assert_eq!(w2.visible_block(wire2.0, wire2.1, wire2.2), before_w2);
        assert_eq!(
            w2.generate_chunk(mc_core::ChunkPos(0, 0)).sections,
            w.generate_chunk(mc_core::ChunkPos(0, 0)).sections,
            "重建世界后区块编码应逐节一致"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- P112 时序组件 ----

    fn repeater_id(delay: u8, facing_h: u8, locked: bool, powered: bool) -> u16 {
        REPEATER_FIRST_ID
            + (delay - 1) as u16 * 16
            + facing_h as u16 * 4
            + if locked { 0 } else { 2 }
            + if powered { 0 } else { 1 }
    }

    fn comparator_id(facing_h: u8, subtract: bool, powered: bool) -> u16 {
        COMPARATOR_FIRST_ID
            + facing_h as u16 * 4
            + if subtract { 2 } else { 0 }
            + if powered { 0 } else { 1 }
    }

    fn observer_id(facing6: u8, powered: bool) -> u16 {
        OBSERVER_FIRST_ID + facing6 as u16 * 2 + if powered { 0 } else { 1 }
    }

    #[test]
    fn p112_blockstate_ids_come_from_registry_table() {
        // 区间起点/默认态/计数全部来自 data/777/full/blocks.json（实测值锁定）。
        assert_eq!(REPEATER_FIRST_ID, 8704);
        assert_eq!(REPEATER_DEFAULT_ID, 8707);
        assert_eq!(
            mc_registry::block_state_id("minecraft:repeater", 63),
            Some(8767)
        );
        assert_eq!(mc_registry::block_state_id("minecraft:repeater", 64), None);
        assert_eq!(COMPARATOR_FIRST_ID, 13030);
        assert_eq!(COMPARATOR_DEFAULT_ID, 13031);
        assert_eq!(
            mc_registry::block_state_id("minecraft:comparator", 15),
            Some(13045)
        );
        assert_eq!(mc_registry::block_state_id("minecraft:comparator", 16), None);
        assert_eq!(OBSERVER_FIRST_ID, 16833);
        assert_eq!(OBSERVER_DEFAULT_ID, 16838);
        assert_eq!(
            mc_registry::block_state_id("minecraft:observer", 11),
            Some(16844)
        );
        assert_eq!(STONE_BUTTON_FIRST_IDS[0], 8565);
        assert_eq!(STONE_BUTTON_FIRST_IDS[1], 26102);
        assert_eq!(WOODEN_BUTTON_FIRST_IDS[0], 12418);
        assert_eq!(
            mc_registry::block_id("minecraft:stone_button"),
            Some(8574)
        );
        assert_eq!(mc_registry::block_state_id("minecraft:oak_button", 0), Some(12418));
        assert_eq!(mc_registry::block_state_id("minecraft:oak_button", 24), None);

        // 默认态分解（properties.json 值序 + 布尔 [true,false]，见常数区推导）。
        assert_eq!(repeater_delay(REPEATER_DEFAULT_ID), 1);
        assert_eq!(repeater_facing_index(REPEATER_DEFAULT_ID), 0, "north");
        assert!(!repeater_is_locked(REPEATER_DEFAULT_ID));
        assert!(!repeater_is_powered(REPEATER_DEFAULT_ID));
        assert_eq!(comparator_facing_index(COMPARATOR_DEFAULT_ID), 0, "north");
        assert!(!comparator_is_subtract(COMPARATOR_DEFAULT_ID));
        assert!(!comparator_is_powered(COMPARATOR_DEFAULT_ID));
        assert_eq!(
            observer_facing_index(OBSERVER_DEFAULT_ID),
            2,
            "默认态偏移 5 = facing idx2(south)*2 + powered=false，按表反推"
        );
        assert!(!observer_is_powered(OBSERVER_DEFAULT_ID));
        let stone_def = crate::registry_id(mc_registry::BLOCKS, "minecraft:stone_button") as u16;
        assert!(!button_is_powered(stone_def));
        assert_eq!(button_kind(stone_def), Some(ButtonKind::Stone));
        assert_eq!(button_pulse_ticks(stone_def), 20);
        let oak_def = crate::registry_id(mc_registry::BLOCKS, "minecraft:oak_button") as u16;
        assert_eq!(button_kind(oak_def), Some(ButtonKind::Wood));
        assert_eq!(button_pulse_ticks(oak_def), 30);
        assert_eq!(button_pulse_ticks(STONE), 0, "非按钮哨兵 0");

        // 全区间往返：powered/locked/delay/mode 位操作只动目标位。
        for idx in 0..64u16 {
            let id = REPEATER_FIRST_ID + idx;
            assert_eq!(
                repeater_with_state(id, repeater_is_powered(id), repeater_is_locked(id)),
                id,
                "repeater idx={idx}"
            );
            assert_eq!(repeater_with_delay(id, repeater_delay(id)), id, "delay idx={idx}");
        }
        for idx in 0..16u16 {
            let id = COMPARATOR_FIRST_ID + idx;
            assert_eq!(comparator_with_powered(id, comparator_is_powered(id)), id);
            assert_eq!(comparator_is_subtract(id), idx >> 1 & 1 == 1, "mode idx={idx}");
        }
        for idx in 0..12u16 {
            let id = OBSERVER_FIRST_ID + idx;
            assert_eq!(observer_with_powered(id, observer_is_powered(id)), id);
            assert_eq!(observer_facing_index(id), (idx / 2) as u8);
        }
        for &first in STONE_BUTTON_FIRST_IDS.iter().chain(WOODEN_BUTTON_FIRST_IDS.iter()) {
            for idx in 0..24u16 {
                let id = first + idx;
                assert_eq!(button_with_powered(id, button_is_powered(id)), id, "button idx={idx}");
            }
        }
        // horizontal 朝向值序 [north,south,west,east]。
        assert_eq!(horizontal_facing_vector(0), (0, 0, -1));
        assert_eq!(horizontal_facing_vector(1), (0, 0, 1));
        assert_eq!(horizontal_facing_vector(2), (-1, 0, 0));
        assert_eq!(horizontal_facing_vector(3), (1, 0, 0));
        // 箱族容器识别（任一态）与非容器否决。
        assert!(is_container_block(crate::drops::CHEST_BLOCK_ID));
        assert!(is_container_block(CONTAINER_CHEST_FIRST_IDS[9] + 5));
        assert!(!is_container_block(STONE));
    }

    #[test]
    fn p112_container_signal_formula() {
        let empty: [Option<(i32, i32)>; 27] = [None; 27];
        assert_eq!(container_signal(&empty), 0);
        let mut one = [None; 27];
        one[0] = Some((1, 1));
        assert_eq!(container_signal(&one), 1, "任一非空至少 1");
        let full = [Some((1, 64)); 27];
        assert_eq!(container_signal(&full), 15);
        // 13 满栈 + 1 半栈：floor(864/1728*14)+1 = 8。
        let mut half = [None; 27];
        for s in half.iter_mut().take(13) {
            *s = Some((1, 64));
        }
        half[13] = Some((1, 32));
        assert_eq!(container_signal(&half), 8);
        assert_eq!(container_signal(&[]), 0, "空槽表哨兵");
    }

    #[test]
    fn p112_repeater_pure_direction_and_locked_flag() {
        // facing=east 中继器（delay=1）：正面线得已生效输出 7，背面线不受正向输出影响。
        let r = repeater_id(1, 3, false, false);
        let dynamics = RedstoneDynamics {
            repeater_output: HashMap::from([((2, 64, 0), 7)]),
            ..Default::default()
        };
        let get = world_of(&[
            ((1, 64, 0), REDSTONE_WIRE_DEFAULT_ID),
            ((2, 64, 0), r),
            ((3, 64, 0), REDSTONE_WIRE_DEFAULT_ID),
        ]);
        let ev = evaluate_dyn(&get, &[(2, 64, 0)], &dynamics);
        assert_eq!(ev.wire_power_at((3, 64, 0)), 7, "正面线取中继器输出强度");
        assert_eq!(ev.wire_power_at((1, 64, 0)), 0, "背面线不吃中继器输出（定向）");
        assert_eq!(ev.repeater_input.get(&(2, 64, 0)), Some(&0));
        assert_eq!(ev.repeater_locked.get(&(2, 64, 0)), Some(&false));
        // desired 派生态 powered=true 且保 delay/facing。
        let vis = desired_visible(&get, &ev, (2, 64, 0)).unwrap();
        assert!(repeater_is_powered(vis));
        assert_eq!(repeater_delay(vis), 1);
        assert_eq!(repeater_facing_index(vis), 3);

        // 侧面已通电中继器 → locked 位为真（不要求其朝向，见模块口径）。
        let locker = repeater_id(1, 0, false, false);
        let mut dynamics2 = dynamics.clone();
        dynamics2
            .repeater_output
            .insert((2, 64, 1), 15);
        let get2 = world_of(&[
            ((2, 64, 0), r),
            ((3, 64, 0), REDSTONE_WIRE_DEFAULT_ID),
            ((2, 64, 1), locker),
        ]);
        let ev2 = evaluate_dyn(&get2, &[(2, 64, 0)], &dynamics2);
        assert_eq!(ev2.repeater_locked.get(&(2, 64, 0)), Some(&true));
        assert!(repeater_is_locked(desired_visible(&get2, &ev2, (2, 64, 0)).unwrap()));
    }

    #[test]
    fn p112_repeater_delay_two_ticks_mutable_world() {
        let w = crate::MutableWorld::new(112);
        let y = 100;
        let lever_on = lever_with_powered(LEVER_DEFAULT_ID, true);
        w.set(0, y, 0, lever_on);
        w.set(1, y, 0, REDSTONE_WIRE_DEFAULT_ID);
        // delay=2、facing=east：背=西(1)，正=东(3)。
        w.set(2, y, 0, repeater_id(2, 3, false, false));
        w.set(3, y, 0, REDSTONE_WIRE_DEFAULT_ID);
        w.set(4, y, 0, REDSTONE_LAMP_UNLIT_ID);
        w.recompute_redstone_around(&[(0, y, 0)]);
        assert_eq!(wire_power(w.visible_block(1, y, 0)), 15, "输入线已通电");
        assert_eq!(
            w.visible_block(4, y, 0),
            REDSTONE_LAMP_UNLIT_ID,
            "delay 未到期输出仍 0"
        );
        assert!(!repeater_is_powered(w.visible_block(2, y, 0)));
        w.advance_redstone_ticks(1);
        assert_eq!(w.visible_block(4, y, 0), REDSTONE_LAMP_UNLIT_ID, "第 1 tick 未到档");
        w.advance_redstone_ticks(1);
        assert_eq!(w.redstone_tick(), 2);
        assert_eq!(w.visible_block(4, y, 0), REDSTONE_LAMP_LIT_ID, "第 2 tick 输出生效");
        assert!(repeater_is_powered(w.visible_block(2, y, 0)));
        assert_eq!(wire_power(w.visible_block(3, y, 0)), 15);
        // 关闭输入同样延迟 2 tick。
        w.set(0, y, 0, LEVER_DEFAULT_ID);
        w.recompute_redstone_around(&[(0, y, 0)]);
        w.advance_redstone_ticks(1);
        assert_eq!(w.visible_block(4, y, 0), REDSTONE_LAMP_LIT_ID, "关闭也延迟");
        w.advance_redstone_ticks(1);
        assert_eq!(w.visible_block(4, y, 0), REDSTONE_LAMP_UNLIT_ID);
        assert_eq!(wire_power(w.visible_block(3, y, 0)), 0);
    }

    #[test]
    fn p112_repeater_lock_holds_output_until_unlock() {
        let w = crate::MutableWorld::new(113);
        let y = 100;
        let on = lever_with_powered(LEVER_DEFAULT_ID, true);
        w.set(0, y, 0, on); // 主输入拉杆
        w.set(1, y, 0, REDSTONE_WIRE_DEFAULT_ID);
        w.set(2, y, 0, repeater_id(1, 3, false, false)); // R：east，delay1
        w.set(3, y, 0, REDSTONE_WIRE_DEFAULT_ID);
        w.set(4, y, 0, REDSTONE_LAMP_UNLIT_ID);
        w.set(2, y, 1, repeater_id(1, 0, false, false)); // L：north（正面=R 格）
        w.set(2, y, 2, on); // 锁定拉杆（L 的背面源）
        w.recompute_redstone_around(&[(0, y, 0)]);
        w.advance_redstone_ticks(1); // R、L 输出均生效
        assert_eq!(w.visible_block(4, y, 0), REDSTONE_LAMP_LIT_ID);
        assert!(repeater_is_locked(w.visible_block(2, y, 0)), "L 通电应锁定 R");
        // 主输入关：锁定期间输出保持。
        w.set(0, y, 0, LEVER_DEFAULT_ID);
        w.recompute_redstone_around(&[(0, y, 0)]);
        w.advance_redstone_ticks(3);
        assert_eq!(w.visible_block(4, y, 0), REDSTONE_LAMP_LIT_ID, "锁定时背面变化被忽略");
        assert!(repeater_is_powered(w.visible_block(2, y, 0)));
        // 解锁：L 退出先走其自身 1 tick 延迟，之后 R 再走 1 tick。
        w.set(2, y, 2, LEVER_DEFAULT_ID);
        w.recompute_redstone_around(&[(2, y, 2)]);
        w.advance_redstone_ticks(1);
        assert_eq!(w.visible_block(4, y, 0), REDSTONE_LAMP_LIT_ID, "L 刚退出，R 尚未更新");
        assert!(!repeater_is_locked(w.visible_block(2, y, 0)));
        w.advance_redstone_ticks(1);
        assert_eq!(w.visible_block(4, y, 0), REDSTONE_LAMP_UNLIT_ID, "解锁后 R 响应新输入 0");
    }

    #[test]
    fn p112_observer_two_tick_pulse_on_front_change() {
        let w = crate::MutableWorld::new(114);
        let y = 100;
        // observer facing=east（六向 idx1）：前=(6) 石头，后=(4) 线 → (3) 灯。
        w.set(5, y, 0, observer_id(1, false));
        w.set(6, y, 0, STONE);
        w.set(4, y, 0, REDSTONE_WIRE_DEFAULT_ID);
        w.set(3, y, 0, REDSTONE_LAMP_UNLIT_ID);
        w.recompute_redstone_around(&[(5, y, 0)]);
        assert_eq!(
            w.visible_block(3, y, 0),
            REDSTONE_LAMP_UNLIT_ID,
            "登记时只存参照、不发脉冲"
        );
        // 非正前方格变化不触发。
        w.set(5, y + 1, 0, STONE);
        w.recompute_redstone_around(&[(5, y + 1, 0)]);
        assert_eq!(w.visible_block(3, y, 0), REDSTONE_LAMP_UNLIT_ID);
        // 正前方 石头→泥土：2 tick 脉冲。
        w.set(6, y, 0, crate::DIRT_BLOCK_ID);
        w.recompute_redstone_around(&[(6, y, 0)]);
        assert_eq!(w.visible_block(3, y, 0), REDSTONE_LAMP_LIT_ID, "变化格当拍发脉冲");
        assert!(observer_is_powered(w.visible_block(5, y, 0)));
        assert_eq!(wire_power(w.visible_block(4, y, 0)), 15, "脉冲只供背面线");
        w.advance_redstone_ticks(1);
        assert_eq!(w.visible_block(3, y, 0), REDSTONE_LAMP_LIT_ID, "第 2 tick 仍在脉冲内");
        w.advance_redstone_ticks(1);
        assert_eq!(w.visible_block(3, y, 0), REDSTONE_LAMP_UNLIT_ID, "2 tick 后归零");
        assert!(!observer_is_powered(w.visible_block(5, y, 0)));
        // 再变一次（泥土→石头）再发一个 2 tick 脉冲。
        w.set(6, y, 0, STONE);
        w.recompute_redstone_around(&[(6, y, 0)]);
        assert_eq!(w.visible_block(3, y, 0), REDSTONE_LAMP_LIT_ID);
        w.advance_redstone_ticks(2);
        assert_eq!(w.visible_block(3, y, 0), REDSTONE_LAMP_UNLIT_ID);
    }

    #[test]
    fn p112_button_pulse_lengths_stone_and_wood() {
        let w = crate::MutableWorld::new(115);
        let y = 100;
        let stone_btn =
            crate::registry_id(mc_registry::BLOCKS, "minecraft:stone_button") as u16;
        let oak_btn = crate::registry_id(mc_registry::BLOCKS, "minecraft:oak_button") as u16;
        // 石头按钮（x=0..2）
        w.set(0, y, 0, stone_btn);
        w.set(1, y, 0, REDSTONE_WIRE_DEFAULT_ID);
        w.set(2, y, 0, REDSTONE_LAMP_UNLIT_ID);
        // 木头按钮（x=10..12）
        w.set(10, y, 0, oak_btn);
        w.set(11, y, 0, REDSTONE_WIRE_DEFAULT_ID);
        w.set(12, y, 0, REDSTONE_LAMP_UNLIT_ID);
        w.press_button((0, y, 0));
        assert_eq!(w.visible_block(2, y, 0), REDSTONE_LAMP_LIT_ID);
        assert!(button_is_powered(w.visible_block(0, y, 0)));
        w.advance_redstone_ticks(19);
        assert!(button_is_powered(w.visible_block(0, y, 0)), "at tick 19 仍通电");
        w.advance_redstone_ticks(1); // tick 20
        assert!(!button_is_powered(w.visible_block(0, y, 0)), "石头 20 tick 到期归零");
        assert_eq!(w.visible_block(2, y, 0), REDSTONE_LAMP_UNLIT_ID);
        // 木头按钮在 tick20 按压：30 tick。
        w.press_button((10, y, 0));
        assert_eq!(w.visible_block(12, y, 0), REDSTONE_LAMP_LIT_ID);
        w.advance_redstone_ticks(29); // tick 49
        assert!(button_is_powered(w.visible_block(10, y, 0)));
        w.advance_redstone_ticks(1); // tick 50
        assert!(!button_is_powered(w.visible_block(10, y, 0)), "木头 30 tick 到期归零");

        // 原始直写 powered=true 的按钮（管理员路径）：重算上升沿武装完整脉冲。
        let zb = crate::registry_id(mc_registry::BLOCKS, "minecraft:birch_button") as u16;
        w.set(20, y, 0, button_with_powered(zb, true));
        w.set(21, y, 0, REDSTONE_WIRE_DEFAULT_ID);
        w.set(22, y, 0, REDSTONE_LAMP_UNLIT_ID);
        w.recompute_redstone_around(&[(20, y, 0)]);
        assert_eq!(w.visible_block(22, y, 0), REDSTONE_LAMP_LIT_ID);
        w.advance_redstone_ticks(30);
        assert_eq!(w.visible_block(22, y, 0), REDSTONE_LAMP_UNLIT_ID);
    }

    #[test]
    fn p112_comparator_compare_subtract_and_container_back() {
        // 纯口径：背面容器信号 10（dynamics 注入），compare/subtract 对侧面 4。
        let chest = crate::drops::CHEST_BLOCK_ID;
        let mut entries: Vec<(Pos, u16)> = vec![
            ((0, 64, 0), chest),
            ((1, 64, 0), comparator_id(3, false, false)), // east compare
            ((2, 64, 0), REDSTONE_WIRE_DEFAULT_ID),
            ((1, 64, -13), REDSTONE_BLOCK_ID),
        ];
        for z in -12..=-1 {
            entries.push(((1, 64, z), REDSTONE_WIRE_DEFAULT_ID));
        }
        let mut dynamics = RedstoneDynamics::default();
        dynamics.container_signal.insert((0, 64, 0), 10);
        let get = world_of(&entries);
        let ev = evaluate_dyn(&get, &[(1, 64, 0)], &dynamics);
        assert_eq!(ev.wire_power_at((1, 64, -1)), 4, "侧面线衰减至 4");
        assert_eq!(ev.comparator_output.get(&(1, 64, 0)), Some(&10), "背10>=侧4 取背");
        assert_eq!(ev.wire_power_at((2, 64, 0)), 10);

        // subtract 模式：10-4=6。
        entries[1].1 = comparator_id(3, true, false);
        let get2 = world_of(&entries);
        let ev2 = evaluate_dyn(&get2, &[(1, 64, 0)], &dynamics);
        assert_eq!(ev2.comparator_output.get(&(1, 64, 0)), Some(&6));
        assert_eq!(ev2.wire_power_at((2, 64, 0)), 6);

        // 侧面强源 15：compare 时背<侧→0，subtract 饱和→0。
        let get3 = world_of(&[
            ((0, 64, 0), chest),
            ((1, 64, 0), comparator_id(3, false, false)),
            ((2, 64, 0), REDSTONE_WIRE_DEFAULT_ID),
            ((1, 64, -1), REDSTONE_BLOCK_ID),
        ]);
        let ev3 = evaluate_dyn(&get3, &[(1, 64, 0)], &dynamics);
        assert_eq!(ev3.comparator_output.get(&(1, 64, 0)), Some(&0));
        let get4 = world_of(&[
            ((0, 64, 0), chest),
            ((1, 64, 0), comparator_id(3, true, false)),
            ((2, 64, 0), REDSTONE_WIRE_DEFAULT_ID),
            ((1, 64, -1), REDSTONE_BLOCK_ID),
        ]);
        let ev4 = evaluate_dyn(&get4, &[(1, 64, 0)], &dynamics);
        assert_eq!(ev4.comparator_output.get(&(1, 64, 0)), Some(&0));

        // MutableWorld 容器同步路径：信号表变化触发同格比较器重算。
        let w = crate::MutableWorld::new(116);
        w.set(0, 100, 0, chest);
        w.set(1, 100, 0, comparator_id(3, false, false));
        w.set(2, 100, 0, REDSTONE_WIRE_DEFAULT_ID);
        w.set(3, 100, 0, REDSTONE_LAMP_UNLIT_ID);
        w.recompute_redstone_around(&[(1, 100, 0)]);
        assert_eq!(w.visible_block(3, 100, 0), REDSTONE_LAMP_UNLIT_ID, "无信号按空容器");
        w.sync_redstone_container_signals(&HashMap::from([((0, 100, 0), 12)]));
        assert_eq!(wire_power(w.visible_block(2, 100, 0)), 12);
        assert_eq!(w.visible_block(3, 100, 0), REDSTONE_LAMP_LIT_ID);
        w.sync_redstone_container_signals(&HashMap::from([((0, 100, 0), 0)]));
        assert_eq!(w.visible_block(3, 100, 0), REDSTONE_LAMP_UNLIT_ID);
    }

    #[test]
    fn p112_torch_burnout_after_nine_rapid_toggles() {
        let w = crate::MutableWorld::new(117);
        let y = 100;
        w.set(0, y, 1, LEVER_DEFAULT_ID); // 拉杆与火把相邻（z+1）
        w.set(0, y, 0, REDSTONE_TORCH_ON_ID);
        w.set(1, y, 0, REDSTONE_WIRE_DEFAULT_ID);
        w.set(2, y, 0, REDSTONE_LAMP_UNLIT_ID);
        let set_lever = |on: bool| {
            w.set(
                0,
                y,
                1,
                if on {
                    lever_with_powered(LEVER_DEFAULT_ID, true)
                } else {
                    LEVER_DEFAULT_ID
                },
            );
            w.recompute_redstone_around(&[(0, y, 1)]);
        };
        set_lever(false);
        assert_eq!(w.visible_block(2, y, 0), REDSTONE_LAMP_LIT_ID, "火把亮");
        // 同 tick 高频翻转：第 9 次翻转触发 burnout。
        for i in 1..=9 {
            set_lever(i % 2 == 1);
        }
        // 此时拉杆为开（火把本应灭）；再关拉杆，burnout 中仍强制灭。
        set_lever(false);
        assert_eq!(
            w.visible_block(0, y, 0),
            REDSTONE_TORCH_OFF_ID,
            "burnout 熄灭不应随拉杆关闭恢复"
        );
        assert_eq!(w.visible_block(2, y, 0), REDSTONE_LAMP_UNLIT_ID);
        w.advance_redstone_ticks(159);
        assert_eq!(w.visible_block(0, y, 0), REDSTONE_TORCH_OFF_ID, "160 tick 未满");
        w.advance_redstone_ticks(1); // tick 160 恢复窗口
        assert_eq!(w.visible_block(0, y, 0), REDSTONE_TORCH_ON_ID, "burnout 到期恢复");
        assert_eq!(w.visible_block(2, y, 0), REDSTONE_LAMP_LIT_ID);
        // 恢复后单次翻转不再触发 burnout（历史已清）。
        set_lever(true);
        set_lever(false);
        assert_eq!(w.visible_block(0, y, 0), REDSTONE_TORCH_ON_ID);
    }
}
