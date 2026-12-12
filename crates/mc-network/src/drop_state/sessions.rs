//! drop_state/sessions: 连接/方块会话与生长跟踪条目类型（只兼容 26.3/777）。
//!
//! 纯类型定义，无 `DropState` 方法实现：工作台/切石机/炉子/营火/锻造/酿造会话与
//! 拖拽进行态（断线落盘见 `session_persist`）+ 作物/新植物跟踪条目（生长见 `growth`）。
//! `CropEntry`/`PlantEntry` 为 `pub(super)`（仅 `drop_state` 子树内可见），
//! 其余会话类型保持 `pub`（外部 `crate::drop_state::{...Session}` 路径不变）。

/// P47 工作台会话：右键放置 `crafting_table` 后按连接登记，槽 0 结果 + 1..=9 合成格。
/// **MVP**：只存内存会话（不写存档），断线即丢；背包本体仍由 `PlayerInventory` 持久化。
#[derive(Debug, Clone)]
pub struct Craft9Session {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub grid: [Option<(i32, i32)>; mc_world::crafting::GRID9_SIZE],
}

/// P60 拖拽分堆（QUICK_CRAFT）进行态：按连接记录起始窗口/左右键/已划过槽。
/// 任何非拖拽点击、断线都会清掉；end 时按 vanilla 口径从光标均分。
/// P67 切石机会话：右键切石机方块后按连接登记；input 输入格，selected 配方下标。
#[derive(Debug, Clone)]
pub struct StoneSession {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub input: Option<(i32, i32)>,
    pub selected: usize,
}

/// P68 炉子会话：右键炉子/高炉/烟熏炉后按连接登记；槽 0 输入/1 燃料/2 结果。
/// **MVP**：只存内存会话（不写存档），断线即丢（与 StoneSession 同口径）；
/// 进度由全服唯一 ticker 推进（连接侧绝不 tick，P18.1 R1）。
#[derive(Debug, Clone)]
pub struct FurnaceSession {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub kind: mc_world::furnace::FurnaceKind,
    pub input: Option<(i32, i32)>,
    pub fuel: Option<(i32, i32)>,
    pub result: Option<(i32, i32)>,
    pub progress: i32,
    pub total: i32,
    pub lit_left: i32,
    pub lit_total: i32,
    /// 已烧出但未领取的经验（取餐时 floor 后经 0x69 发放，余数保留）。
    pub xp_due: f32,
    /// 上次已同步的 ContainerData 四值（0x13 差量发送用）。
    pub last_data: [i32; 4],
}

/// P68 营火会话：右键营火后按连接登记；4 格并行、无燃料、无 GUI（原版即无 GUI）。
/// 每格 `(输入, 数量, 进度)`，`progress < 0` 表示已烤好（取餐前为成品）。
/// **MVP**：内存会话不存档；多人同营火各看各的 4 格（见 HANDOFF §5.57）。
#[derive(Debug, Clone)]
pub struct CampfireSession {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub slots: [Option<(i32, i32, i32)>; 4],
    /// 已烤好但未领取的经验（取餐时 floor 后经 0x69 发放，余数保留）。
    pub xp_due: f32,
}

/// P96 箱子共享格：右键箱子后按方块 pos 全服唯一登记（抄营火共享口径，
/// 不抄炉子 per-owner）：多人同开同一坐标看同一份 27 槽。
/// 每格只存 `(物品 id, 数量)`（组分不在本任务范围，见 `login_route::chest` 头注）。
#[derive(Debug, Clone)]
pub struct ChestSession {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub slots: [Option<(i32, i32)>; 27],
}

/// P115 箱子观看布局（conn 登记）：`first` = vanilla 双格 FIRST 半身坐标
/// （单格时即被点箱子）；`second` = SECOND 半身（仅双格有）。
/// 窗口槽映射：first 占 0..=26、second 占 27..=53（单格只有前半）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChestWatch {
    pub first: (i32, i32, i32),
    pub second: Option<(i32, i32, i32)>,
}

/// P126 末影箱异空间：内容按**玩家身份**唯一（内存键 = 主身份字符串，
/// 落盘键 `ender|<identity>` 双键镜像，见 `drop_state::ender_chest`），
/// 与被打开方块的坐标无关——同一玩家在任意末影箱看到同一份 27 槽，
/// 不同玩家互不可见。每格只存 `(物品 id, 数量)`（与普通箱同简化口径）。
#[derive(Debug, Clone)]
pub struct EnderChestSession {
    pub slots: [Option<(i32, i32)>; 27],
}

/// P126 末影箱观看登记（conn 登记）：`owner` 是内容键（主身份），
/// `pos` 仅是开窗来源方块坐标（发 0x06 与破坏时关窗定位用），**不参与
/// 内容寻址**。与 [`ChestWatch`] 分表登记、互斥（一 conn 同时只看一种
/// 窗口 6），观看者同步按种类隔离（末影内容永不广播给坐标箱观看者）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnderChestWatch {
    pub owner: String,
    pub pos: (i32, i32, i32),
}

impl ChestWatch {
    /// 布局内全部箱子坐标（单格 1 个、双格 [first, second]）。
    pub fn positions(&self) -> Vec<(i32, i32, i32)> {
        let mut v = vec![self.first];
        if let Some(s) = self.second {
            v.push(s);
        }
        v
    }

    /// 该坐标是否在本布局内（破坏关窗/同步广播的观看者判定用）。
    pub fn contains(&self, pos: (i32, i32, i32)) -> bool {
        self.first == pos || self.second == Some(pos)
    }

    pub fn is_double(&self) -> bool {
        self.second.is_some()
    }
}

/// P106 附魔台会话：右键附魔台后按连接登记；槽 0 输入、1 青金石、2 结果。
/// 输入/结果带通用组件（真附魔写 `enchantments` + glint），青金石只需 id/数量。
/// P113：新增 `power`（开窗/点击时按书架圈刷新，钳 0..=15）与
/// `selected`（3 行候选选行，`None`=未选→预览/取走最高可负担行，
/// 兼容旧「点结果槽即取」），断线经 `session_persist` 按
/// stone/furnace 同口径落盘恢复（见 `encode_enchant`）。
#[derive(Debug, Clone)]
pub struct EnchantSession {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub input: Option<mc_world::inventory_components::StackWithComponents>,
    pub lapis: Option<(i32, i32)>,
    /// 书架 power 快照（开窗/每次点击前由连接层按世界刷新；0=无书架/未知）。
    pub power: i32,
    /// 选中的候选行（0..=2）；未选为 None。
    pub selected: Option<usize>,
    /// P118：上次已同步的 ContainerData 10 值（0x13 差量用）；
    /// `None` = 从未同步（开窗全量发）。不落盘（纯函数重算），
    /// 随会话删除（关窗/断线）自然消失，不残留。
    pub last_data: Option<[i16; mc_world::enchanting::CONTAINER_DATA_COUNT]>,
}

/// P127 铁砧会话：右键铁砧后按连接登记；槽 0 输入 / 1 附加，两槽皆带
/// 通用组件（左件的 damage/enchantments 全在栈里，结果是纯函数重算、
/// 不落盘；断线经 `session_persist` 按 P113 附魔同口径落盘恢复）。
#[derive(Debug, Clone)]
pub struct AnvilSession {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub input: Option<mc_world::inventory_components::StackWithComponents>,
    pub additional: Option<mc_world::inventory_components::StackWithComponents>,
}

/// P69 锻造会话：右键锻造台后按连接登记；槽 template/base/addition。
/// **MVP**：只存内存会话（不写存档），断线即丢（与 StoneSession 同口径）。
#[derive(Debug, Clone)]
pub struct SmithSession {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub template: Option<(i32, i32)>,
    pub base: Option<(i32, i32)>,
    pub addition: Option<(i32, i32)>,
}

/// P69 酿造会话：右键酿造台后按连接登记；3 瓶 + 试剂 + 燃料。
/// 瓶内药水类型是 potion_contents 组分（B返工起随 Slot 发包，
/// `mc_protocol::packets::Slot::potion` = vanilla `minecraft:potion` holder id，
/// 映射见 `mc_world::brewing::{potion_holder_id,potion_index_from_holder}`），
/// 服务端仍按槽跟踪（新放入记 water 默认，见 HANDOFF §5.62）；进度由全服唯一
/// ticker 推进。
/// **MVP**：只存内存会话（不写存档），断线经 session_persist 落盘恢复。
#[derive(Debug, Clone)]
pub struct BrewSession {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    /// 3 瓶：`(物品, 数量, potion 下标)`，下标进 [`mc_world::brewing::POTIONS`]。
    pub bottles: [Option<(i32, i32, usize)>; 3],
    pub reagent: Option<(i32, i32)>,
    pub fuel: Option<(i32, i32)>,
    /// 光标上瓶子的类型 sidecar（取瓶/换瓶保类型用；背包槽无组分存储，
    /// 进背包即丢，见 HANDOFF §5.62）：`(物品, potion 下标)`，光标物品不符即清。
    pub cursor_potion: Option<(i32, usize)>,
    /// 剩余 ticks（0=空闲/待启动；暂停时保持冻结值，来料续跑，见 tick_brewing），
    /// 总量（data2）。
    pub remaining: i32,
    pub total: i32,
    /// 燃料剩余用量（data1）与总量（data3，1 烈焰粉=20）。
    pub fuel_uses: i32,
    pub fuel_total: i32,
    /// 上次已同步的 ContainerData 四值（0x13 差量发送用）。
    pub last_data: [i32; 4],
}

#[derive(Debug, Clone)]
pub struct DragState {
    pub window: i32,
    pub left: bool,
    pub slots: Vec<i16>,
}

/// P22/P33 作物条目：种下时的全局 tick + 上次已广播的 age + 作物规格。
/// 生长只由全服唯一 ticker 推进（P18.1 R1：连接侧绝不 tick），阶段变更经
/// `MutableWorld::set` 落子并走 hub 广播 fan-out；挖掉后由挖掘路径显式摘除。
#[derive(Debug, Clone, Copy)]
pub(super) struct CropEntry {
    pub(super) planted_tick: u64,
    pub(super) stage: u8,
    /// P33：按作物自己的 base/max_age 计算阶段与落子（小麦仍是同一张表的一项）。
    pub(super) crop: &'static mc_world::crops::CropSpec,
}

/// P117 蓄饮进行态（per-conn）：右键开始饮用后登记，满
/// [`super::drink_hold::DRINK_HOLD_TICKS`] 由唯一 ticker 到期结算；
/// 松开右键/切槽/断线/重生/容器操作在结算前摘除即取消（不消耗物品）。
/// 只覆盖既有喝药路径的物品：`minecraft:potion` 本体且 holder 有效果
/// （喷溅/滞留瓶、牛奶、食物不走此表）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PendingDrink {
    /// 背包槽下标（protocol 槽位口径：主手选中的 36..=44 或副手 45）。
    pub slot_idx: usize,
    /// Use Item 的 hand（0=主手、1=副手）。
    pub hand: i32,
    /// 开始时的物品 id（到期复核仍是同一物品才结算）。
    pub item_id: i32,
    /// 开始时解析出的 holder（无组分按 0/water；到期须与当前槽 holder 一致）。
    pub holder: u32,
    /// 开始时的全局 tick（`DropState::tick_count` 快照，只读不推进）。
    pub start_tick: u64,
    /// 开始时的脚位置（满包返瓶脚下掉落实体落点用）。
    pub feet: (f64, f64, f64),
    /// 开始时的朝向 yaw/pitch（同上）。
    pub look: (f32, f32),
}

/// P128 玩家拉弓进行态（per-conn，与 [`PendingDrink`] 分表登记，互不干扰）：
/// 右键持普通弓（`minecraft:bow`）开始蓄力后登记；松开右键
/// （PlayerAction RELEASE_USE_ITEM(6)）时按全局 ticker 的 `tick_count` 差
/// 解算拉力并发射（见 `login_route::bow`）；切槽/断线/重生/开窗在发射前摘除
/// 即取消（不消耗箭）。蓄力只读全局 tick 快照，连接侧不倒计时。
/// 与蓄饮开关无关：弓不是消耗品状态机，`drink_hold` 关时本表照常工作。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PendingBow {
    /// 背包槽下标（protocol 槽位口径：主手选中的 36..=44 或副手 45）。
    pub slot_idx: usize,
    /// Use Item 的 hand（0=主手、1=副手）。
    pub hand: i32,
    /// 开始时的手持物品 id（普通弓；松开须复核仍是同一物品才发射）。
    pub item_id: i32,
    /// 开始时的全局 tick（`DropState::tick_count` 快照，只读不推进）。
    pub start_tick: u64,
}

/// P37 新植物条目：五种生长模型共用一个跟踪 map。
/// `stage` 在 age 模型里是 age，在竖向模型里是已长高度（0=基部），
/// 在树模型里恒 0（单次到期），在侧面模型里是 age。
#[derive(Debug, Clone, Copy)]
pub(super) struct PlantEntry {
    pub(super) kind: mc_world::crops::PlantKind,
    pub(super) planted_tick: u64,
    pub(super) stage: u8,
    /// 可可的 facing 索引（0..3），其它模型为 0。
    pub(super) facing: u8,
    /// 瓜果已落过一颗（MVP：每株只结一次）。
    pub(super) fruit_done: bool,
}
