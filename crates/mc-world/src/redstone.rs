//! redstone: P101 红石信号 MVP（纯逻辑 + MutableWorld 集成），只兼容 26.3/777。
//!
//! 信号模型（任务书口径，简化清单见末尾与模块尾注释）：
//! - 源：红石块恒 15；红石火把恒 15（lit 态），但被相邻非火把源/通电线关闭（见
//!   `evaluate` 的两阶段规则）；拉杆 powered 时 15（拉杆状态是落盘的原始方块状态）。
//! - 线：同一水平相邻/上坡（y+1）/下坡（y-1）的十字邻接传播；平地每格 -1、
//!   上坡额外 -1、下坡不衰减。无源线功率 0。
//! - 响应：红石灯 lit、门 open+powered、活塞 extended（推链见 `plan_piston_push`）。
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
//! 不做（注释声明）：中继器、比较器、观察者、阳光传感器、漏斗/容器信号、压力板、
//! 按钮脉冲、藤蔓/线支撑校验、准连接、线连接的方向收尾（pair completion）、
//! 火把被自己所供线关闭的振荡（buring out）、黏性活塞的粘连组拉动（只拉正前方 1 格）、
//! 活塞头方块（extended 活塞前方格不放 piston_head，移动后的方块直接占位）。
use std::collections::{BinaryHeap, HashMap, HashSet};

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

/// 是否与红石直接相关（线/源/响应方块本体或其任一状态）。
pub fn is_redstone_related(id: u16) -> bool {
    is_redstone_wire(id)
        || is_redstone_block(id)
        || is_redstone_torch(id)
        || is_lever(id)
        || is_redstone_lamp(id)
        || is_door(id)
        || is_piston(id)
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
    if is_redstone_wire(id) || is_redstone_torch(id) || is_lever(id) || is_door(id) || is_piston(id)
    {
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

/// 强源强度（粗：火把按 `torch_on` 映射决定，映射缺省时按 raw lit 态）。
fn strong_source<F: Fn(Pos) -> u16>(
    get: &F,
    pos: Pos,
    torch_on: Option<&HashMap<Pos, bool>>,
    include_torch: bool,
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
    0
}

/// 线被单个邻格强源直接种子化的强度：邻格本身是强源，或邻格是导电固体且其邻格有强源
/// （原版：线从强供电块取得信号；弱供电块（只被线供电）不给线上电——此处只认强源一跳）。
fn wire_seed_strength<F: Fn(Pos) -> u16>(
    get: &F,
    w: Pos,
    torch_on: Option<&HashMap<Pos, bool>>,
    include_torch: bool,
) -> u8 {
    for q in neighbors6(w) {
        if strong_source(get, q, torch_on, include_torch) > 0 {
            return MAX_SIGNAL;
        }
    }
    for q in neighbors6(w) {
        if is_conductive_solid(get(q)) {
            for r in neighbors6(q) {
                if strong_source(get, r, torch_on, include_torch) > 0 {
                    return MAX_SIGNAL;
                }
            }
        }
    }
    0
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
fn cell_is_powered<F: Fn(Pos) -> u16>(
    get: &F,
    pos: Pos,
    wire_power_map: &HashMap<Pos, u8>,
    torch_on: Option<&HashMap<Pos, bool>>,
    include_torch: bool,
) -> bool {
    for q in neighbors6(pos) {
        if strong_source(get, q, torch_on, include_torch) > 0 {
            return true;
        }
        if wire_power_map.get(&q).copied().unwrap_or(0) > 0 {
            return true;
        }
        if is_conductive_solid(get(q)) {
            for r in neighbors6(q) {
                if strong_source(get, r, torch_on, include_torch) > 0
                    || wire_power_map.get(&r).copied().unwrap_or(0) > 0
                {
                    return true;
                }
            }
        }
    }
    false
}

/// 一次求值的完整结果（受影响线集合 + 每线功率 + 火把通断 + 候选机构通电）。
#[derive(Debug, Clone, Default)]
pub struct RedstoneEval {
    pub wires: HashSet<Pos>,
    pub wire_power: HashMap<Pos, u8>,
    pub torch_on: HashMap<Pos, bool>,
    /// 灯/门/活塞候选格 → 是否通电（候选 = 与网络/种子相邻或本身是种子，含固体二跳）。
    pub powered: HashMap<Pos, bool>,
}

impl RedstoneEval {
    pub fn wire_power_at(&self, pos: Pos) -> u8 {
        self.wire_power.get(&pos).copied().unwrap_or(0)
    }
}

/// 纯求值：`get` 返回原始 blockstate（MutableWorld::get 适配或测试 HashMap）。
/// `seeds` 是本次编辑触碰的格（已落子后的世界状态）；求值不改世界。
pub fn evaluate<F: Fn(Pos) -> u16>(get: &F, seeds: &[Pos]) -> RedstoneEval {
    // 1) 发现线网络（BFS，上限 MAX_WIRE_CELLS）。
    let mut wires: HashSet<Pos> = HashSet::new();
    let mut queue: Vec<Pos> = Vec::new();
    let mut try_add_wire = |p: Pos, wires: &mut HashSet<Pos>, queue: &mut Vec<Pos>| {
        if wires.len() < MAX_WIRE_CELLS && is_redstone_wire(get(p)) && wires.insert(p) {
            queue.push(p);
        }
    };
    for &s in seeds {
        try_add_wire(s, &mut wires, &mut queue);
        for q in neighbors6(s) {
            try_add_wire(q, &mut wires, &mut queue);
        }
        let mut buf = Vec::with_capacity(12);
        wire_step_neighbors(get, s, &mut buf);
        for q in buf {
            try_add_wire(q, &mut wires, &mut queue);
        }
    }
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
    let torch_positions: Vec<Pos> = candidates
        .iter()
        .copied()
        .filter(|&p| is_redstone_torch(get(p)))
        .collect();

    // 3) 阶段一线功率（不含火把源）→ 决定火把通断：邻格被非火把源/线通电则熄灭。
    //    自己点亮的线不熄灭自己（避免振荡；原版 burnout 时序简化，见模块头）。
    let seed1: HashMap<Pos, u8> = wires
        .iter()
        .copied()
        .map(|w| (w, wire_seed_strength(get, w, None, false)))
        .filter(|(_, p)| *p > 0)
        .collect();
    let power1 = propagate_wire_power(get, &wires, &seed1);
    let mut torch_on: HashMap<Pos, bool> = HashMap::new();
    for &t in &torch_positions {
        let off = cell_is_powered(get, t, &power1, None, false);
        torch_on.insert(t, !off);
    }

    // 4) 阶段二线功率（含已定通断的火把源）。
    let seed2: HashMap<Pos, u8> = wires
        .iter()
        .copied()
        .map(|w| (w, wire_seed_strength(get, w, Some(&torch_on), true)))
        .filter(|(_, p)| *p > 0)
        .collect();
    let wire_power_map = propagate_wire_power(get, &wires, &seed2);

    // 5) 候选灯/门/活塞通电（最终口径）。
    let mut powered: HashMap<Pos, bool> = HashMap::new();
    for &p in &candidates {
        let id = get(p);
        if is_redstone_lamp(id) || is_door(id) || is_piston(id) {
            powered.insert(
                p,
                cell_is_powered(get, p, &wire_power_map, Some(&torch_on), true),
            );
        }
    }

    RedstoneEval {
        wires,
        wire_power: wire_power_map,
        torch_on,
        powered,
    }
}

/// 由求值结果给出单个格子的期望可见态（仅对线/灯/门/火把/活塞返回 Some；
/// 活塞伸出与否以 `powered` 为准，推链成败由集成层的边沿逻辑另行裁决）。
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
        || crate::worldgen::is_plant(id)
    {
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
            let eval = evaluate(&get, &current_seeds);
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

    /// 后台只读快照：通电的红石相关格计数 + 按坐标序的前 `limit` 个样本（pos, signal, visible_id）。
    pub fn redstone_powered_snapshot(&self, limit: usize) -> (usize, Vec<(Pos, u8, u16)>) {
        let mut rows: Vec<(Pos, u8, u16)> = self
            .overrides_snapshot()
            .into_iter()
            .filter(|(_, id)| is_redstone_related(*id))
            .filter_map(|(pos, _)| {
                let visible = self.visible_block(pos.0, pos.1, pos.2);
                let signal = signal_of_visible(visible);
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
}
