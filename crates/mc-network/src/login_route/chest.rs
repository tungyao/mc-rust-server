//! chest: P96 普通箱子窗口 6（generic_9x3，27 槽）的服务端权威
//! ClickContainer 处理 + 右键开窗；P115 补双格 54 槽、观看者实时同步与
//! `block_entity_data 0x06`（双源后接线）。
//!
//! 协议（双源，不猜字节）：
//! - 菜单类型 `generic_9x3` = **2**、`generic_9x6` = **5**。源 1（jar）：
//!   `MenuType.<clinit>` 注册序 `generic_9x1..9x6(0–5)`（与已真机校准的
//!   crafting=12 同一推导链，见 `mc_protocol::packets::GENERIC_9X3_MENU_TYPE_ID`
//!   与 `GENERIC_9X6_MENU_TYPE_ID` 头注）。源 2（Pumpkin 只读参照，master）：
//!   `crates/pumpkin-data/src/generated/screen.rs` 的 `WindowType` 枚举序
//!   Generic9x1/9x2/Generic9x3…（下标 2，Generic9x6 下标 5），与其
//!   `assets/screens.json` 列表一致。两源同得才发 GUI（开关关时完全不发，
//!   见 NetConfig::chest_container）。
//! - 开窗包序照抄炉子/切石机：`OpenScreen(0x3c)` → `Content(0x12)` 同序直写；
//!   P115 起在其前补发 `BlockEntityData(0x06)`（见下）。
//! - `block_entity_data(0x06)`（P115 双源后接线）：包 ID 6 三源一致（本地
//!   生成表 + wiki 26.3 Play 表 + Pumpkin `packet.rs`）；包体
//!   `Position + VarInt type + 无名 NBT` 三源同序（wiki Packets 页、Pumpkin
//!   `CBlockEntityData`、vanilla 26.3 `ClientboundBlockEntityDataPacket`
//!   的 STREAM_CODEC）。箱子 BlockEntityType ID = **1** 双源同得：源 1 =
//!   Pumpkin Extractor 表（仓库 `data/777/full/blocks.json` 上游 Pumpkin
//!   `assets/blocks.json` 的 `block_entity_types[1]="chest"`，全部 chest/
//!   铜箱状态 `block_entity_type` 恒 1）；源 2 = vanilla 26.3 反编译
//!   `BlockEntityTypes.java` 静态注册序（FURNACE 第 1 行 20、CHEST 第 2 行
//!   21-23，故 chest=1）。完整证据对照见 `mc_protocol::packets::play_block_entity`
//!   文件头（wiki 只给注册表名无数字 ID；`data/777/vanilla_config/` 逐文件
//!   核查只有 config 同步型注册表，静态 `block_entity_type` 不在其中）。
//!   载荷口径：vanilla `BlockEntity.getUpdatePacket()` 默认 null、
//!   `getUpdateTag()` 默认空组分，且 `ChestBlockEntity` 未覆写——原版箱子
//!   不发 0x06、更不把 Items 塞进去（Pumpkin issue #4466 证明塞 Items 会
//!   让 Java 客户端解崩）。故开窗时只发 type=1 + 空组分无名 NBT
//!   （`[0x0A,0x00]`，即 vanilla 默认 update tag 的形状），内容仍只走
//!   容器同步包；双格两半各发一包。
//!
//! 会话语义（选定，抄营火共享、不抄炉子 per-owner）：内容按方块坐标全服
//! 唯一（`DropState::chest`，键 = pos，落盘键 `chest|x,y,z` 无 owner）。
//! 多人同开同一箱子看同一份、改同一份（同一把锁内原子应用，每次点击／
//! 关窗／断线直写落盘）。不做「单人独占锁」拒绝第二人。
//!
//! 双格箱（P115）：只合并普通箱 `minecraft:chest`（陷阱箱/铜箱不合并，
//! 按单箱 27 槽；此为任务口径，vanilla 陷阱箱其实也会配对，有意偏离）。
//! 配对判定在 `mc_world::drops::chest_layout_at`（vanilla ChestBlock 的
//! facing/type 规则，本服放置恒 default 的 SINGLE/SINGLE 相邻也折算成对）。
//! 开窗给 54 槽（menu `generic_9x6`=5）：窗口 0..=26 = FIRST 半身
//! （RIGHT 折算位）、27..=53 = SECOND 半身（LEFT 折算位）、54..=89 背包镜像；
//! 任一槽编辑映射回对应单箱坐标的 27 槽存储（`chest|x,y,z` 与 P96 单箱
//! 完全兼容，新旧存档互通）。背包 SHIFT 入箱按 FIRST→SECOND 顺序填。
//! 破坏一半口径：被破坏半身内容 spill、其 `chest|..` 快照删除；另一半
//! 内容与快照原样保留；**全部含该 pos 的观看关系被清**（单格看被破坏箱的、
//! 双格看任一半的都算），调用方据此向被关窗者发 S2C `container_close`，
//! 重开幸存半身即普通单格 27 槽窗口。
//!
//! 观看者实时同步（P115）：任一观看者点击改动箱格后，服务端对该布局的
//! 全部其他观看者逐人发 `SetContainerSlot(0x14)`（复用既有单槽包，不新增
//! 格式）：按各自布局映射窗口槽号（:first 0..=26、second 27..=53，单格
//! 观看者只收自己那半的变更）、state_id 取收件人自己的下一状态号。
//! 操作者本人仍收全量 Content（既有回滚口径不变）；不改箱格的点击
//! （只动自己背包/光标）不广播。无 hub 的旧入口同步包无处投递（单连接
//! 模式下也无人可同步）。断线/关窗清 watching 沿用 P96 口径。
//!
//! 末影箱（P126）：菜单与标题双源核实后接线，与坐标箱同走窗口 6 但
//! 会话分表隔离。菜单：**没有独立的末影菜单类型**——源 1（jar）
//! `MenuType.<clinit>` 注册序 `generic_9x1..9x6(0–5)` 全表无 ender 项、
//! 且 vanilla 26.3 `ChestMenu.threeRows(container…)` 以
//! `MenuType.GENERIC_9x3` 构造（与单箱同链）；源 2（Pumpkin master
//! 只读参照）`WindowType` 枚举序 Generic9x1/9x2/Generic9x3… 无 Ender
//! 变体、Generic9x3 下标同为 2。另 minecraft.wiki 协议 Inventory 页
//! 明文「type 2 generic_9x3 用于 Ender Chest」互证，三源同得
//! **generic_9x3 = 2**（复用 `GENERIC_9X3_MENU_TYPE_ID`，不新增菜单型）。
//! 标题双源：wiki 末影箱 GUI 通称 + lang 键 `container.enderchest` =
//! "Ender Chest"（与单箱 "Chest"/双格 "Large Chest" 同纯文本口径）。
//! BlockEntityData 类型 = **3**（提取表 `block_entity_types[3]` +
//! `BlockEntityTypes` 注册序 FURNACE→CHEST→TRAPPED→ENDER，双源见
//! `mc_protocol::packets::play_block_entity` 文件头）。
//! 内容 per-player：见 `drop_state::ender_chest`（键 `ender|<identity>`
//! 双键镜像，破坏不 spill、相邻不合并、观看同步恒为空——末影变更绝
//! 不广播给同坐标的双格/单格坐标箱观看者，反之亦然）。
//! 破坏掉落按现行掉落表（同名物品 ×1，`drops_for_block` 口径）不变；
//! vanilla 非精准采集掉 8 黑曜石的偏差本轮不做（残留）。
//!
//! 残留（MVP 不做）：拖拽分堆（QUICK_CRAFT 中间步静默、落子 no-op）、
//! 双击收集（PICKUP_ALL）、潜行右键贴箱放置（与炉子等现有开窗分支同
//! 口径：身份不分 sneak）、箱内存药水类型（potion_contents 与炉子输入格
//! 同简化，进箱成无组分瓶）、箱子上方压实心方块/猫坐时 vanilla 禁开窗
//! （isChestBlockedAt）未实现、被破坏瞬间正开窗者除 container_close 外
//! 无强制回滚其客户端预测（关窗后重开即拉齐）。

use crate::broadcast::QueuedPacket;
use crate::drop_state::{ChestWatch, DropState};
use mc_protocol::packets;
use mc_world::drops::ChestLayout;

/// 本服箱子窗口号（空位：0 玩家 / 1 工作台 / 2 切石机 / 3–5 炉子 / 7 酿造 / 8 锻造）。
pub const WINDOW_ID: i32 = 6;
/// generic_9x3 单半槽数（9×3）；双格每半同为 27。
pub const CHEST_SLOT_COUNT: usize = 27;
/// 双格箱总槽数（9×6，前后两半各 27）。
pub const DOUBLE_CHEST_SLOT_COUNT: usize = 54;
/// 单格窗口背包区起止（27..=53 主包、54..=62 快捷栏，见 `inv_slot`）。
pub const INV_BEGIN: i16 = 27;
pub const INV_END: i16 = 62;
/// 箱子界面标题（纯文本，OpenScreen 无名 StringTag 口径与其它窗口一致）。
pub const CHEST_GUI_TITLE: &str = "Chest";
/// 双格箱界面标题（vanilla `container.chestDouble` 英文文案）。
pub const DOUBLE_CHEST_GUI_TITLE: &str = "Large Chest";
/// 末影箱界面标题（vanilla `container.enderchest` 英文文案；双源见文件头）。
pub const ENDER_CHEST_GUI_TITLE: &str = "Ender Chest";
/// 满栈上限（与 `PlayerInventory` 同口径：物品表统一 64）。
const MAX_STACK: i32 = 64;

/// 布局箱格总数（单格 27 / 双格 54）。
fn layout_chest_count(watch: &ChestWatch) -> usize {
    if watch.is_double() {
        DOUBLE_CHEST_SLOT_COUNT
    } else {
        CHEST_SLOT_COUNT
    }
}

/// 窗口槽 -> 玩家背包槽：背包区自箱格区之后紧排（主包 27 在前、快捷栏 9 在后）。
/// 单格 chest_count=27：27..=53 → 9..=35、54..=62 → 36..=44（即 win−18）；
/// 双格 chest_count=54：54..=80 → 9..=35、81..=89 → 36..=44（即 win−45）。
/// 两式统一为 win − chest_count + 9。
pub(crate) fn inv_slot(window_slot: i16, chest_count: usize) -> Option<i16> {
    let w = window_slot as i32;
    let begin = chest_count as i32;
    if (begin..begin + 36).contains(&w) {
        Some(window_slot - chest_count as i16 + 9)
    } else {
        None
    }
}

/// 窗口箱格槽 -> (坐标, 半身内格号)：0..=26 FIRST、27..=53 SECOND（双格）。
fn window_slot_to_chest(
    watch: &ChestWatch,
    window_slot: i16,
) -> Option<((i32, i32, i32), usize)> {
    let s = window_slot as i32;
    if (0..27).contains(&s) {
        Some((watch.first, s as usize))
    } else if watch.is_double() && (27..54).contains(&s) {
        Some((watch.second?, (s - 27) as usize))
    } else {
        None
    }
}

/// (坐标, 半身内格号) -> 该观看者布局下的窗口箱格槽（同步广播映射用）。
fn chest_to_window_slot(
    watch: &ChestWatch,
    pos: (i32, i32, i32),
    cell: usize,
) -> Option<i16> {
    if pos == watch.first {
        Some(cell as i16)
    } else if watch.second == Some(pos) {
        Some(27 + cell as i16)
    } else {
        None
    }
}

/// 箱格 `(id, count)` -> 协议 Slot（无组分口径与 P96 一致）。
fn chest_cell_slot(cell: Option<(i32, i32)>) -> packets::Slot {
    match cell {
        Some((id, count)) => packets::Slot {
            item_id: id,
            count,
            potion: None,
            components: Vec::new(),
            removed: Vec::new(),
        },
        None => packets::Slot::empty(),
    }
}

/// 组箱子全量同步包（0x12）：箱格区（单 27 / 双 54）+ 背包镜像 + carried。
/// P126：本连接在看末影箱（`ender_watch`）时分发到末影全量（异空间 27 格），
/// 与坐标箱布局互斥——两条路径的观看登记分表，此处按登记种类二选一。
pub fn build_chest_content_body(ds: &DropState, conn: u64) -> Option<Vec<u8>> {
    if ds.ender_watch(conn).is_some() {
        return build_ender_content_body(ds, conn);
    }
    let watch = ds.chest_layout(conn)?;
    let chest_count = layout_chest_count(&watch);
    let (slots, carried, state) = ds.with_inventory(conn, |inv| {
        (inv.to_protocol_slots(), inv.cursor_slot(), inv.next_state())
    })?;
    let mut window_slots = vec![packets::Slot::empty(); chest_count + 36];
    for (half, pos) in watch.positions().iter().enumerate() {
        let session = ds.chest_session_at(*pos)?;
        assert_eq!(session.slots.len(), CHEST_SLOT_COUNT);
        for (i, cell) in session.slots.iter().enumerate() {
            window_slots[half * CHEST_SLOT_COUNT + i] = chest_cell_slot(*cell);
        }
    }
    for w in chest_count as i16..(chest_count + 36) as i16 {
        if let Some(p) = inv_slot(w, chest_count) {
            window_slots[w as usize] = slots[p as usize].clone();
        }
    }
    let mut body = Vec::new();
    packets::SetContainerContent {
        window_id: WINDOW_ID,
        state_id: state,
        slots: window_slots,
        carried,
    }
    .encode_body(&mut body);
    Some(body)
}

/// 组末影箱全量同步包（0x12）：异空间 27 格 + 背包镜像（27..=62）+ carried，
/// 槽位布局与单格坐标箱完全同形（generic_9x3）。
pub fn build_ender_content_body(ds: &DropState, conn: u64) -> Option<Vec<u8>> {
    let session = ds.ender_session(conn)?;
    let (slots, carried, state) = ds.with_inventory(conn, |inv| {
        (inv.to_protocol_slots(), inv.cursor_slot(), inv.next_state())
    })?;
    let mut window_slots = vec![packets::Slot::empty(); CHEST_SLOT_COUNT + 36];
    for (i, cell) in session.slots.iter().enumerate() {
        window_slots[i] = chest_cell_slot(*cell);
    }
    for w in CHEST_SLOT_COUNT as i16..(CHEST_SLOT_COUNT + 36) as i16 {
        if let Some(p) = inv_slot(w, CHEST_SLOT_COUNT) {
            window_slots[w as usize] = slots[p as usize].clone();
        }
    }
    let mut body = Vec::new();
    packets::SetContainerContent {
        window_id: WINDOW_ID,
        state_id: state,
        slots: window_slots,
        carried,
    }
    .encode_body(&mut body);
    Some(body)
}

/// Open Screen 0x3c 包体（单格 menu=generic_9x3=2 / 双格 menu=generic_9x6=5）。
pub fn build_open_screen_body(menu_id: i32, title: &str) -> Vec<u8> {
    let mut body = Vec::new();
    packets::OpenScreen {
        window_id: WINDOW_ID,
        menu_type: menu_id,
        title: title.into(),
    }
    .encode_body(&mut body);
    body
}

/// 组某箱坐标的 0x06 包体（普通/铜箱 type=1、陷阱箱 type=2，空组分 NBT；
/// 口径见文件头与 mc-protocol play_block_entity 的双源注释）。
fn build_block_entity_data_body(pos: (i32, i32, i32), be_type_id: i32) -> Vec<u8> {
    let mut body = Vec::new();
    packets::BlockEntityData::empty_at(pos.0, pos.1, pos.2, be_type_id).encode_body(&mut body);
    body
}

/// 打开箱子 GUI：登记观看关系（共享格按 pos 认领）-> 每半身一包
/// `BlockEntityData(0x06)` + `Open Screen(0x3c)` + `Content(0x12)`。
/// `layout` 由调用方按世界判定（`mc_world::drops::chest_layout_at`）；
/// `menu_id` 须与布局匹配（单格 2 / 双格 5，见 `GENERIC_9X*_MENU_TYPE_ID`）；
/// `be_type_id` 为该箱的 BlockEntityType（普通/铜箱 1、陷阱箱 2，双格恒 1）。
pub fn open_chest_gui(
    ds: &DropState,
    conn: u64,
    layout: ChestLayout,
    menu_id: i32,
    be_type_id: i32,
) -> Option<Vec<QueuedPacket>> {
    if ds.with_inventory(conn, |_| ()).is_none() {
        return None;
    }
    let (first, second) = match layout {
        ChestLayout::Single(p) => (p, None),
        ChestLayout::Double { first, second } => (first, Some(second)),
    };
    ds.open_chest_pair(conn, first, second);
    let content = build_chest_content_body(ds, conn)?;
    let mut out = Vec::new();
    for pos in [first].into_iter().chain(second) {
        out.push(QueuedPacket {
            id: packets::PLAY_BLOCK_ENTITY_DATA_S2C_ID,
            body: build_block_entity_data_body(pos, be_type_id),
        });
    }
    let title = if second.is_some() {
        DOUBLE_CHEST_GUI_TITLE
    } else {
        CHEST_GUI_TITLE
    };
    out.push(QueuedPacket {
        id: packets::PLAY_OPEN_SCREEN_S2C_ID,
        body: build_open_screen_body(menu_id, title),
    });
    out.push(QueuedPacket {
        id: packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID,
        body: content,
    });
    Some(out)
}

/// P126 打开末影箱 GUI：登记观看（owner 键，`pos` 仅来源坐标）->
/// `BlockEntityData(0x06)`（type=ender_chest=3、空组分、坐标 = 被点方块）
/// + `OpenScreen(0x3c)`（menu=generic_9x3=2、标题 "Ender Chest"）
/// + `Content(0x12)`（63 槽）。相邻末影箱不合并：布局恒单格 27 槽，
/// 调用方禁止对末影箱走 `chest_layout_at` 双格判定。
/// 无身份/无背包时返回 None 不发包（坐标箱同口径）。
pub fn open_ender_chest_gui(
    ds: &DropState,
    conn: u64,
    pos: (i32, i32, i32),
) -> Option<Vec<QueuedPacket>> {
    if ds.with_inventory(conn, |_| ()).is_none() {
        return None;
    }
    if !ds.open_ender_chest(conn, pos) {
        return None;
    }
    let content = build_ender_content_body(ds, conn)?;
    Some(vec![
        QueuedPacket {
            id: packets::PLAY_BLOCK_ENTITY_DATA_S2C_ID,
            body: build_block_entity_data_body(pos, packets::ENDER_CHEST_BLOCK_ENTITY_TYPE_ID),
        },
        QueuedPacket {
            id: packets::PLAY_OPEN_SCREEN_S2C_ID,
            body: build_open_screen_body(
                packets::GENERIC_9X3_MENU_TYPE_ID,
                ENDER_CHEST_GUI_TITLE,
            ),
        },
        QueuedPacket {
            id: packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID,
            body: content,
        },
    ])
}

/// 把 `(id, count)` 放进箱子：先合同物空格补满、再进空槽（与背包 `add_item`
/// 同口径）。返回放不下剩余量。
fn insert_into_chest(
    slots: &mut [Option<(i32, i32)>; CHEST_SLOT_COUNT],
    item_id: i32,
    mut count: i32,
) -> i32 {
    for cell in slots.iter_mut() {
        if count <= 0 {
            break;
        }
        if let Some((id, c)) = *cell {
            if id == item_id && c < MAX_STACK {
                let take = (MAX_STACK - c).min(count);
                *cell = Some((id, c + take));
                count -= take;
            }
        }
    }
    for cell in slots.iter_mut() {
        if count <= 0 {
            break;
        }
        if cell.is_none() {
            let take = MAX_STACK.min(count);
            *cell = Some((item_id, take));
            count -= take;
        }
    }
    count
}

/// 箱格 PICKUP（左键整栈交换/合并，右键放 1／拿半；与背包 `click_pickup`
/// 同语义，炉子输入格同款写法）。光标组分不保持（`set_cursor` 清组分，
/// 与炉子一致，见头注残留）。
fn pickup_chest_slot(
    slots: &mut [Option<(i32, i32)>; CHEST_SLOT_COUNT],
    inv: &mut mc_world::PlayerInventory,
    slot: usize,
    button: i8,
) {
    let mut cursor = inv.cursor();
    let mut cell = slots[slot];
    if button == 0 {
        match (cell, cursor) {
            (None, None) => {}
            (Some(st), None) => {
                cursor = Some(st);
                cell = None;
            }
            (None, Some(c)) => {
                cell = Some(c);
                cursor = None;
            }
            (Some((aid, ac)), Some((bid, bc))) if aid == bid => {
                let take = (MAX_STACK - ac).max(0).min(bc);
                if take > 0 {
                    cell = Some((aid, ac + take));
                    cursor = if bc > take {
                        Some((bid, bc - take))
                    } else {
                        None
                    };
                }
            }
            (Some(a), Some(b)) => {
                cell = Some(b);
                cursor = Some(a);
            }
        }
    } else if button == 1 {
        match (cell, cursor) {
            (None, None) => {}
            (None, Some((bid, bc))) => {
                cell = Some((bid, 1));
                cursor = if bc > 1 { Some((bid, bc - 1)) } else { None };
            }
            (Some((aid, ac)), None) => {
                let take = (ac + 1) / 2;
                cursor = Some((aid, take));
                cell = if ac > take {
                    Some((aid, ac - take))
                } else {
                    None
                };
            }
            (Some((aid, ac)), Some((bid, bc))) if aid == bid && ac < MAX_STACK => {
                cell = Some((aid, ac + 1));
                cursor = if bc > 1 { Some((bid, bc - 1)) } else { None };
            }
            _ => {}
        }
    }
    slots[slot] = cell;
    inv.set_cursor(cursor);
}

/// 箱子点击（C2S 0x12，窗口 6）。返回 `(已处理, 待掉落的被扔栈)`；
/// 已处理必为 true 的调用方随后发全量同步（客户端预测不一致时回滚）。
/// 处理后直写该坐标共享格落盘（不断线丢失口径，见 session_persist）。
/// 不回同步包给其他观看者（走 `apply_click_and_sync`）。
pub fn apply_click(
    ds: &DropState,
    conn: u64,
    click: &packets::ContainerClick,
) -> (bool, Option<(i32, i32, Option<u32>)>) {
    let (handled, thrown, _sync) = apply_click_and_sync(ds, conn, click);
    (handled, thrown)
}

/// 箱子点击 + 观看者同步：同 `apply_click`，另返回给其他观看者的单槽同步包
/// `(conn_id, QueuedPacket)`（SetContainerSlot 0x14，调用方经 hub unicast）。
/// 差分口径：点前快照布局内两半全部箱格，点后逐格比对，变更格才广播；
/// 收件人含单格/双格混合布局（按各自布局映射槽号，不在其布局内的格跳过）。
pub fn apply_click_and_sync(
    ds: &DropState,
    conn: u64,
    click: &packets::ContainerClick,
) -> (bool, Option<(i32, i32, Option<u32>)>, Vec<(u64, QueuedPacket)>) {
    // P126 会话种类隔离（硬门禁）：末影观看者走异空间路径且**恒不产生
    // 观看者同步包**——返回的同步列表为空，同坐标的坐标箱观看者（及
    // 任何他人）收不到末影格变更；反向由下方坐标路径的登记分表保证
    //（`chest_viewers_of` 只枚举 `chest_watch`，从不枚举末影观看者）。
    if ds.ender_watch(conn).is_some() {
        if click.container_id != WINDOW_ID {
            return (false, None, Vec::new());
        }
        let (handled, thrown) = apply_ender_click_inner(ds, conn, click);
        if handled {
            ds.persist_ender_chest(conn);
        }
        return (handled, thrown, Vec::new());
    }
    let Some(watch) = ds.chest_layout(conn) else {
        return (false, None, Vec::new());
    };
    if click.container_id != WINDOW_ID {
        return (false, None, Vec::new());
    }
    let before: Vec<((i32, i32, i32), [Option<(i32, i32)>; CHEST_SLOT_COUNT])> = watch
        .positions()
        .iter()
        .filter_map(|p| ds.chest_session_at(*p).map(|s| (*p, s.slots)))
        .collect();
    let (handled, thrown) = apply_click_inner(ds, conn, &watch, click);
    if !handled {
        return (false, None, Vec::new());
    }
    for pos in watch.positions() {
        ds.persist_chest_pos(pos);
    }
    // 箱格差分（按坐标+半身内格号）。
    let mut changed: Vec<((i32, i32, i32), usize, Option<(i32, i32)>)> = Vec::new();
    for (pos, old_slots) in &before {
        if let Some(now) = ds.chest_session_at(*pos) {
            for (i, (old, new)) in old_slots.iter().zip(now.slots.iter()).enumerate() {
                if old != new {
                    changed.push((*pos, i, *new));
                }
            }
        }
    }
    if changed.is_empty() {
        return (true, thrown, Vec::new());
    }
    // 其他观看者（任一半身布局包含操作布局任一坐标者；操作者本人不收）。
    let mut viewers: Vec<u64> = Vec::new();
    for pos in watch.positions() {
        for v in ds.chest_viewers_of(pos) {
            if v != conn && !viewers.contains(&v) {
                viewers.push(v);
            }
        }
    }
    let mut sync = Vec::new();
    for viewer in viewers {
        // P126 隔离守卫：末影观看者（正常由互斥登记不可能同时在坐标表）
        // 绝不接收坐标箱差分同步。
        if ds.ender_watch(viewer).is_some() {
            continue;
        }
        let Some(vwatch) = ds.chest_layout(viewer) else { continue };
        // state_id 取收件人自己的下一状态号（同一批包共用一次取号）。
        let mut state: Option<i32> = None;
        for (pos, cell, value) in &changed {
            let Some(wslot) = chest_to_window_slot(&vwatch, *pos, *cell) else {
                continue;
            };
            if state.is_none() {
                state = ds.with_inventory(viewer, |inv| inv.next_state());
                if state.is_none() {
                    break;
                }
            }
            let mut body = Vec::new();
            packets::SetContainerSlot {
                window_id: WINDOW_ID,
                state_id: state.unwrap_or(0),
                slot: wslot,
                data: chest_cell_slot(*value),
            }
            .encode_body(&mut body);
            sync.push((
                viewer,
                QueuedPacket {
                    id: packets::PLAY_SET_CONTAINER_SLOT_S2C_ID,
                    body,
                },
            ));
        }
    }
    (true, thrown, sync)
}

fn apply_click_inner(
    ds: &DropState,
    conn: u64,
    watch: &ChestWatch,
    click: &packets::ContainerClick,
) -> (bool, Option<(i32, i32, Option<u32>)>) {
    // 箱格区（单格 0..=26 / 双格 0..=53，按半身映射回单箱坐标）。
    if let Some((pos, slot)) = window_slot_to_chest(watch, click.slot) {
        match click.click_type {
            packets::CLICK_PICKUP => {
                ds.with_chest_at(pos, |s| {
                    ds.with_inventory(conn, |inv| {
                        pickup_chest_slot(&mut s.slots, inv, slot, click.button)
                    });
                });
                return (true, None);
            }
            packets::CLICK_QUICK_MOVE => {
                // 箱格 SHIFT -> 进背包（放不下留箱）。
                ds.with_chest_at(pos, |s| {
                    if let Some((id, count)) = s.slots[slot].take() {
                        ds.with_inventory(conn, |inv| {
                            let left = inv.add_item(id, count);
                            if left > 0 {
                                s.slots[slot] = Some((id, left));
                            }
                        });
                    }
                });
                return (true, None);
            }
            packets::CLICK_SWAP => {
                // 数字键：箱格 <-> 快捷栏（button 0..=8；40=副手，与背包区同口径）。
                let hidx = match click.button {
                    0..=8 => 36usize + click.button as usize,
                    40 => 45usize,
                    _ => return (true, None),
                };
                ds.with_chest_at(pos, |s| {
                    ds.with_inventory(conn, |inv| {
                        let hot = inv.get(hidx);
                        let cell = s.slots[slot];
                        inv.set_slot(hidx, cell);
                        s.slots[slot] = hot;
                    });
                });
                return (true, None);
            }
            packets::CLICK_THROW => {
                // Q 扔：要求光标为空（vanilla doClick 口径）；button 0=1 个、1=整栈。
                // 被扔栈交回调用方生成物品实体（与背包 THROW 同路径，不凭空销毁）。
                let mut thrown = None;
                ds.with_chest_at(pos, |s| {
                    ds.with_inventory(conn, |inv| {
                        if inv.cursor().is_some() {
                            return;
                        }
                        if let Some((id, count)) = s.slots[slot] {
                            let n = if click.button == 1 { count } else { 1 };
                            s.slots[slot] = if count > n {
                                Some((id, count - n))
                            } else {
                                None
                            };
                            thrown = Some((id, n, None));
                        }
                    });
                });
                return (true, thrown);
            }
            // CLONE（生存无）/ QUICK_CRAFT 拖拽 / PICKUP_ALL 双击收集：本窗残留
            // no-op（调用方仍发全量同步回滚客户端预测，不凭空改状态）。
            _ => return (true, None),
        }
    }
    // 背包区（单格窗口 27..=62 / 双格窗口 54..=89）。
    if let Some(p) = inv_slot(click.slot, layout_chest_count(watch)) {
        match click.click_type {
            packets::CLICK_QUICK_MOVE => {
                // 背包 SHIFT -> 进箱（合同物堆叠优先、再进空槽；双格按
                // FIRST→SECOND 半身顺序填，放不下留包）。
                let stack = ds.with_inventory(conn, |inv| inv.get(p as usize)).flatten();
                if let Some((id, count)) = stack {
                    let mut leftover = count;
                    for half_pos in watch.positions() {
                        if leftover <= 0 {
                            break;
                        }
                        leftover = ds
                            .with_chest_at(half_pos, |s| insert_into_chest(&mut s.slots, id, leftover))
                            .unwrap_or(leftover);
                    }
                    ds.with_inventory(conn, |inv| {
                        inv.set_slot(
                            p as usize,
                            if leftover > 0 {
                                Some((id, leftover))
                            } else {
                                None
                            },
                        );
                    });
                }
                return (true, None);
            }
            packets::CLICK_THROW => {
                // 与窗口 0 同口径（含组分经 sidecar 保留）：交给调用方生成掉落。
                let thrown = ds
                    .with_inventory(conn, |inv| {
                        inv.throw_from_index_full(p as usize, click.button)
                    })
                    .flatten();
                return (true, thrown);
            }
            _ => {
                // PICKUP/SWAP 等：直接走背包既有准测（p 已在 9..=44 可操作区）。
                ds.with_inventory(conn, |inv| {
                    inv.apply_click(p, click.button, click.click_type);
                });
                return (true, None);
            }
        }
    }
    (false, None)
}

/// P126 末影箱点击内层：27 异空间格（0..=26）+ 背包镜像（27..=62），
/// 操作语义与单格坐标箱逐项同形（PICKUP/QUICK_MOVE/SWAP/THROW），
/// 落子目标是调用者自己的异空间（`with_ender_chest`），不是坐标格。
/// 拖拽/双击收集等残留与坐标箱同口径 no-op（调用方发全量回滚预测）。
fn apply_ender_click_inner(
    ds: &DropState,
    conn: u64,
    click: &packets::ContainerClick,
) -> (bool, Option<(i32, i32, Option<u32>)>) {
    // 异空间格区（0..=26）。
    if (0..27).contains(&click.slot) {
        let slot = click.slot as usize;
        match click.click_type {
            packets::CLICK_PICKUP => {
                ds.with_ender_chest(conn, |s| {
                    ds.with_inventory(conn, |inv| {
                        pickup_chest_slot(&mut s.slots, inv, slot, click.button)
                    });
                });
                return (true, None);
            }
            packets::CLICK_QUICK_MOVE => {
                ds.with_ender_chest(conn, |s| {
                    if let Some((id, count)) = s.slots[slot].take() {
                        ds.with_inventory(conn, |inv| {
                            let left = inv.add_item(id, count);
                            if left > 0 {
                                s.slots[slot] = Some((id, left));
                            }
                        });
                    }
                });
                return (true, None);
            }
            packets::CLICK_SWAP => {
                let hidx = match click.button {
                    0..=8 => 36usize + click.button as usize,
                    40 => 45usize,
                    _ => return (true, None),
                };
                ds.with_ender_chest(conn, |s| {
                    ds.with_inventory(conn, |inv| {
                        let hot = inv.get(hidx);
                        let cell = s.slots[slot];
                        inv.set_slot(hidx, cell);
                        s.slots[slot] = hot;
                    });
                });
                return (true, None);
            }
            packets::CLICK_THROW => {
                let mut thrown = None;
                ds.with_ender_chest(conn, |s| {
                    ds.with_inventory(conn, |inv| {
                        if inv.cursor().is_some() {
                            return;
                        }
                        if let Some((id, count)) = s.slots[slot] {
                            let n = if click.button == 1 { count } else { 1 };
                            s.slots[slot] =
                                if count > n { Some((id, count - n)) } else { None };
                            thrown = Some((id, n, None));
                        }
                    });
                });
                return (true, thrown);
            }
            _ => return (true, None),
        }
    }
    // 背包镜像区（27..=62，与单格坐标箱同映射）。
    if let Some(p) = inv_slot(click.slot, CHEST_SLOT_COUNT) {
        match click.click_type {
            packets::CLICK_QUICK_MOVE => {
                // 背包 SHIFT -> 进异空间（合同物优先、再进空槽；放不下留包）。
                let stack = ds.with_inventory(conn, |inv| inv.get(p as usize)).flatten();
                if let Some((id, count)) = stack {
                    let leftover = ds
                        .with_ender_chest(conn, |s| insert_into_chest(&mut s.slots, id, count))
                        .unwrap_or(count);
                    ds.with_inventory(conn, |inv| {
                        inv.set_slot(
                            p as usize,
                            if leftover > 0 { Some((id, leftover)) } else { None },
                        );
                    });
                }
                return (true, None);
            }
            packets::CLICK_THROW => {
                let thrown = ds
                    .with_inventory(conn, |inv| inv.throw_from_index_full(p as usize, click.button))
                    .flatten();
                return (true, thrown);
            }
            _ => {
                ds.with_inventory(conn, |inv| {
                    inv.apply_click(p, click.button, click.click_type);
                });
                return (true, None);
            }
        }
    }
    (false, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn state() -> DropState {
        DropState::new(
            PathBuf::from(std::env::temp_dir().join(format!("mc-chest-ut-{}", std::process::id()))),
            777,
        )
    }

    fn dirt() -> i32 {
        mc_registry::item_id("minecraft:dirt").unwrap() as i32
    }

    fn click(slot: i16, button: i8, ty: u8) -> packets::ContainerClick {
        packets::ContainerClick {
            container_id: WINDOW_ID,
            state_id: 1,
            slot,
            button,
            click_type: ty,
        }
    }

    fn single(pos: (i32, i32, i32)) -> ChestLayout {
        ChestLayout::Single(pos)
    }

    fn find_packet<'a>(pkts: &'a [QueuedPacket], id: i32) -> &'a QueuedPacket {
        pkts.iter().find(|p| p.id == id).expect("packet present")
    }

    #[test]
    fn window_and_slot_mapping_matches_generic_9x3() {
        assert_eq!(
            WINDOW_ID, 6,
            "next free server window id (7/8 brewing/smithing kept)"
        );
        assert_eq!(packets::GENERIC_9X3_MENU_TYPE_ID, 2);
        assert_eq!(packets::GENERIC_9X6_MENU_TYPE_ID, 5);
        assert_eq!(CHEST_SLOT_COUNT, 27);
        assert_eq!(DOUBLE_CHEST_SLOT_COUNT, 54);
        // 单格背包映射（P96 口径不变）。
        assert_eq!(inv_slot(27, 27), Some(9), "main bag first slot");
        assert_eq!(inv_slot(53, 27), Some(35), "main bag last slot");
        assert_eq!(inv_slot(54, 27), Some(36), "hotbar first slot");
        assert_eq!(inv_slot(62, 27), Some(44), "hotbar last slot");
        assert_eq!(inv_slot(26, 27), None);
        assert_eq!(inv_slot(63, 27), None);
        // 双格背包映射：54..=80 主包、81..=89 快捷栏。
        assert_eq!(inv_slot(54, 54), Some(9));
        assert_eq!(inv_slot(80, 54), Some(35));
        assert_eq!(inv_slot(81, 54), Some(36));
        assert_eq!(inv_slot(89, 54), Some(44));
        assert_eq!(inv_slot(53, 54), None);
        assert_eq!(inv_slot(90, 54), None);
        // 开单格：0x06(type=1 空组分) 在最前，随后 OpenScreen + Content(63)。
        let ds = state();
        ds.load_inventory(21, "ChestMapUT");
        let pkts = open_chest_gui(&ds, 21, single((0, 64, 0)), packets::GENERIC_9X3_MENU_TYPE_ID, packets::CHEST_BLOCK_ENTITY_TYPE_ID).unwrap();
        assert_eq!(pkts[0].id, packets::PLAY_BLOCK_ENTITY_DATA_S2C_ID);
        let be = packets::BlockEntityData::decode_body(&pkts[0].body).unwrap().0;
        assert_eq!((be.x, be.y, be.z), (0, 64, 0));
        assert_eq!(be.type_id, packets::CHEST_BLOCK_ENTITY_TYPE_ID);
        assert_eq!(be.tag, packets::EMPTY_COMPOUND_TAG.to_vec());
        let open_pkt = find_packet(&pkts, packets::PLAY_OPEN_SCREEN_S2C_ID);
        let open = packets::OpenScreen::decode_body(&open_pkt.body).unwrap().0;
        assert_eq!((open.window_id, open.menu_type), (WINDOW_ID, 2));
        assert_eq!(open.title, CHEST_GUI_TITLE);
        let content_pkt = find_packet(&pkts, packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID);
        let content = packets::SetContainerContent::decode_body(&content_pkt.body)
            .unwrap()
            .0;
        assert_eq!(content.window_id, WINDOW_ID);
        assert_eq!(content.slots.len(), 63, "27 chest + 36 player slots");
        // 陷阱箱单开：0x06 类型为 trapped_chest=2（不是普通箱的 1）。
        ds.load_inventory(23, "ChestTrappedUT");
        let pkts = open_chest_gui(
            &ds,
            23,
            single((3, 64, 3)),
            packets::GENERIC_9X3_MENU_TYPE_ID,
            packets::TRAPPED_CHEST_BLOCK_ENTITY_TYPE_ID,
        )
        .unwrap();
        let be = packets::BlockEntityData::decode_body(&pkts[0].body).unwrap().0;
        assert_eq!(be.type_id, packets::TRAPPED_CHEST_BLOCK_ENTITY_TYPE_ID);
        assert_eq!((be.x, be.y, be.z), (3, 64, 3));
    }

    #[test]
    fn pickup_quick_move_swap_and_throw_route_between_chest_and_bag() {
        let ds = state();
        let conn = 22u64;
        ds.load_inventory(conn, "ChestRouteUT");
        let d = dirt();
        assert!(open_chest_gui(&ds, conn, single((1, 64, 1)), packets::GENERIC_9X3_MENU_TYPE_ID, packets::CHEST_BLOCK_ENTITY_TYPE_ID).is_some());
        // 背包 SHIFT（窗口 27 = 背包 9）：5 泥土进箱槽 0。
        ds.with_inventory(conn, |inv| {
            inv.set_slot(9, Some((d, 5)));
        });
        assert!(apply_click(&ds, conn, &click(27, 0, packets::CLICK_QUICK_MOVE)).0);
        assert_eq!(ds.chest_session(conn).unwrap().slots[0], Some((d, 5)));
        assert_eq!(ds.with_inventory(conn, |inv| inv.get(9)), Some(None));
        // 箱格 PICKUP 左键：整栈拿起；再点空格放回（槽 3）。
        assert!(apply_click(&ds, conn, &click(0, 0, packets::CLICK_PICKUP)).0);
        assert_eq!(
            ds.with_inventory(conn, |inv| inv.cursor()),
            Some(Some((d, 5)))
        );
        assert!(apply_click(&ds, conn, &click(3, 0, packets::CLICK_PICKUP)).0);
        assert_eq!(ds.chest_session(conn).unwrap().slots[3], Some((d, 5)));
        // 右键：空格放 1（光标再拿 5 放槽 4 应进 1）。
        ds.with_inventory(conn, |inv| inv.set_cursor(Some((d, 5))));
        assert!(apply_click(&ds, conn, &click(4, 1, packets::CLICK_PICKUP)).0);
        assert_eq!(ds.chest_session(conn).unwrap().slots[4], Some((d, 1)));
        assert_eq!(
            ds.with_inventory(conn, |inv| inv.cursor()),
            Some(Some((d, 4)))
        );
        ds.with_inventory(conn, |inv| inv.set_cursor(None));
        // 箱格 SHIFT：槽 3 的 5 泥土回背包（先合同物空格 9）。
        assert!(apply_click(&ds, conn, &click(3, 0, packets::CLICK_QUICK_MOVE)).0);
        assert_eq!(ds.chest_session(conn).unwrap().slots[3], None);
        // add_item 空槽先填快捷栏（36 是开局石头，故落 37）。
        assert_eq!(
            ds.with_inventory(conn, |inv| inv.get(37)),
            Some(Some((d, 5)))
        );
        // 数字键：箱槽 4（1 泥）<-> 快捷栏 0（背包 36，石 2）。
        let stone = mc_world::drops::ITEM_STONE;
        ds.with_inventory(conn, |inv| {
            inv.set_slot(36, Some((stone, 2)));
        });
        assert!(apply_click(&ds, conn, &click(4, 0, packets::CLICK_SWAP)).0);
        assert_eq!(ds.chest_session(conn).unwrap().slots[4], Some((stone, 2)));
        assert_eq!(
            ds.with_inventory(conn, |inv| inv.get(36)),
            Some(Some((d, 1)))
        );
        // Q 扔箱格整栈（光标须空）：返回被扔栈，槽清空。
        let (handled, thrown) = apply_click(&ds, conn, &click(4, 1, packets::CLICK_THROW));
        assert!(handled);
        assert_eq!(thrown, Some((stone, 2, None)));
        assert_eq!(ds.chest_session(conn).unwrap().slots[4], None);
        // 光标非空时扔箱格无操作（vanilla 口径）。
        ds.with_chest(conn, |s| s.slots[5] = Some((d, 3)));
        ds.with_inventory(conn, |inv| inv.set_cursor(Some((d, 3))));
        let (_, thrown2) = apply_click(&ds, conn, &click(5, 1, packets::CLICK_THROW));
        assert_eq!(thrown2, None);
        assert_eq!(ds.chest_session(conn).unwrap().slots[5], Some((d, 3)));
        // 错窗口直接拒。
        let mut bad = click(0, 0, packets::CLICK_PICKUP);
        bad.container_id = 3;
        assert!(!apply_click(&ds, conn, &bad).0);
    }

    #[test]
    fn viewers_share_one_chest_and_close_keeps_contents() {
        let ds = state();
        assert!(
            open_chest_gui(&ds, 31, single((7, 64, 7)), packets::GENERIC_9X3_MENU_TYPE_ID, packets::CHEST_BLOCK_ENTITY_TYPE_ID).is_none(),
            "no inventory loaded -> no open (furnace parity)"
        );
        ds.load_inventory(31, "ChestShareA");
        ds.load_inventory(32, "ChestShareB");
        let d = dirt();
        assert!(open_chest_gui(&ds, 31, single((7, 64, 7)), packets::GENERIC_9X3_MENU_TYPE_ID, packets::CHEST_BLOCK_ENTITY_TYPE_ID).is_some());
        assert!(open_chest_gui(&ds, 32, single((7, 64, 7)), packets::GENERIC_9X3_MENU_TYPE_ID, packets::CHEST_BLOCK_ENTITY_TYPE_ID).is_some());
        ds.with_chest(31, |s| s.slots[10] = Some((d, 7)));
        assert_eq!(
            ds.chest_session(32).unwrap().slots[10],
            Some((d, 7)),
            "two viewers see the same shared chest (pos-keyed, campfire parity)"
        );
        // A 关窗：观看关系清除、共享内容保留；B 再看仍在；换坐标互不串。
        ds.close_chest(31);
        assert!(ds.chest_session(31).is_none());
        assert_eq!(ds.chest_session(32).unwrap().slots[10], Some((d, 7)));
        assert!(open_chest_gui(&ds, 31, single((8, 64, 7)), packets::GENERIC_9X3_MENU_TYPE_ID, packets::CHEST_BLOCK_ENTITY_TYPE_ID).is_some());
        assert_eq!(
            ds.chest_session(31).unwrap().slots[10],
            None,
            "different pos = different chest"
        );
    }

    #[test]
    fn double_open_maps_both_halves_and_shift_inserts_first_half_first() {
        let ds = state();
        let conn = 41u64;
        ds.load_inventory(conn, "ChestDoubleUT");
        let d = dirt();
        let first = (1, 64, 1);
        let second = (0, 64, 1);
        let layout = ChestLayout::Double { first, second };
        let pkts = open_chest_gui(&ds, conn, layout, packets::GENERIC_9X6_MENU_TYPE_ID, packets::CHEST_BLOCK_ENTITY_TYPE_ID).unwrap();
        // 两半各一包 0x06（坐标为两半箱），再 OpenScreen(menu=5) + Content(90)。
        let bes: Vec<(i32, i32, i32)> = pkts
            .iter()
            .filter(|p| p.id == packets::PLAY_BLOCK_ENTITY_DATA_S2C_ID)
            .map(|p| {
                let be = packets::BlockEntityData::decode_body(&p.body).unwrap().0;
                assert_eq!(be.type_id, packets::CHEST_BLOCK_ENTITY_TYPE_ID);
                (be.x, be.y, be.z)
            })
            .collect();
        assert_eq!(bes, vec![first, second]);
        let open = packets::OpenScreen::decode_body(
            &find_packet(&pkts, packets::PLAY_OPEN_SCREEN_S2C_ID).body,
        )
        .unwrap()
        .0;
        assert_eq!((open.window_id, open.menu_type, open.title.as_str()), (WINDOW_ID, 5, DOUBLE_CHEST_GUI_TITLE));
        let content = packets::SetContainerContent::decode_body(
            &find_packet(&pkts, packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID).body,
        )
        .unwrap()
        .0;
        assert_eq!(content.slots.len(), 90, "54 chest + 36 player slots");
        // 背包槽 9（泥土预置见下）镜像在窗口 54。
        ds.with_inventory(conn, |inv| inv.set_slot(9, Some((d, 5))));
        let body = build_chest_content_body(&ds, conn).unwrap();
        let content = packets::SetContainerContent::decode_body(&body).unwrap().0;
        assert_eq!(content.slots[54].item_id, d);
        assert_eq!(content.slots[54].count, 5);
        // 背包 SHIFT（窗口 54）：进 FIRST 半身槽 0（双格先半顺序）。
        assert!(apply_click(&ds, conn, &click(54, 0, packets::CLICK_QUICK_MOVE)).0);
        assert_eq!(ds.chest_session_at(first).unwrap().slots[0], Some((d, 5)));
        // 窗口槽 30 = SECOND 半身格 3：光标放 5 泥土进去，映射回 second 坐标。
        ds.with_inventory(conn, |inv| inv.set_cursor(Some((d, 5))));
        assert!(apply_click(&ds, conn, &click(30, 0, packets::CLICK_PICKUP)).0);
        assert_eq!(ds.chest_session_at(second).unwrap().slots[3], Some((d, 5)));
        assert_eq!(ds.chest_session_at(first).unwrap().slots[3], None);
        // 窗口槽 2 = FIRST 格 2：箱格 SHIFT 回背包（槽 3 先合同物？背包空槽在快捷栏）。
        ds.with_chest_at(first, |s| s.slots[2] = Some((d, 4)));
        assert!(apply_click(&ds, conn, &click(2, 0, packets::CLICK_QUICK_MOVE)).0);
        assert_eq!(ds.chest_session_at(first).unwrap().slots[2], None);
    }

    #[test]
    fn viewer_sync_broadcasts_changed_slots_per_viewer_layout() {
        let ds = state();
        ds.load_inventory(51, "ChestSyncA");
        ds.load_inventory(52, "ChestSyncB");
        ds.load_inventory(53, "ChestSyncC");
        let d = dirt();
        let pos = (5, 64, 5);
        // 三人单格同开同一箱：A 存入后 B/C 各收一包单槽同步（槽 0 = 5 泥）。
        for c in [51u64, 52, 53] {
            assert!(open_chest_gui(&ds, c, single(pos), packets::GENERIC_9X3_MENU_TYPE_ID, packets::CHEST_BLOCK_ENTITY_TYPE_ID).is_some());
        }
        ds.with_inventory(51, |inv| inv.set_cursor(Some((d, 5))));
        let (handled, _thrown, sync) = apply_click_and_sync(&ds, 51, &click(0, 0, packets::CLICK_PICKUP));
        assert!(handled);
        assert_eq!(sync.len(), 2, "one SetContainerSlot per other viewer: {sync:?}");
        let mut recipients: Vec<u64> = sync.iter().map(|(v, _)| *v).collect();
        recipients.sort_unstable();
        assert_eq!(recipients, vec![52, 53]);
        for (_, pkt) in &sync {
            assert_eq!(pkt.id, packets::PLAY_SET_CONTAINER_SLOT_S2C_ID);
            let s = packets::SetContainerSlot::decode_body(&pkt.body).unwrap().0;
            assert_eq!(s.window_id, WINDOW_ID);
            assert_eq!(s.slot, 0);
            assert_eq!((s.data.item_id, s.data.count), (d, 5));
        }
        // 只动自己背包（箱格无变更）的点击不广播。
        ds.with_inventory(51, |inv| inv.set_slot(9, Some((d, 1))));
        let (handled, _, sync2) = apply_click_and_sync(&ds, 51, &click(27, 0, packets::CLICK_PICKUP));
        assert!(handled, "inventory pickup in chest window still handled");
        assert!(sync2.is_empty(), "no chest cell changed -> no viewer sync");
        // 双格映射：A 双格改 SECOND 格 3，B 双格收窗口槽 30，C 单格看 SECOND
        // 坐标只收自己布局内的槽 3；A 本人不收。
        let first = (6, 64, 6);
        let second = (7, 64, 6);
        let double = ChestLayout::Double { first, second };
        for c in [51u64, 52] {
            assert!(open_chest_gui(&ds, c, double, packets::GENERIC_9X6_MENU_TYPE_ID, packets::CHEST_BLOCK_ENTITY_TYPE_ID).is_some());
        }
        assert!(open_chest_gui(&ds, 53, single(second), packets::GENERIC_9X3_MENU_TYPE_ID, packets::CHEST_BLOCK_ENTITY_TYPE_ID).is_some());
        ds.with_inventory(51, |inv| inv.set_cursor(Some((d, 2))));
        let (handled, _, sync3) = apply_click_and_sync(&ds, 51, &click(30, 0, packets::CLICK_PICKUP));
        assert!(handled);
        assert_eq!(sync3.len(), 2, "B (double) + C (single second) sync: {sync3:?}");
        for (viewer, pkt) in &sync3 {
            let s = packets::SetContainerSlot::decode_body(&pkt.body).unwrap().0;
            assert_eq!((s.data.item_id, s.data.count), (d, 2));
            if *viewer == 52 {
                assert_eq!(s.slot, 30, "double viewer sees second-half cell 3 at window 30");
            } else {
                assert_eq!(*viewer, 53);
                assert_eq!(s.slot, 3, "single viewer of second half sees cell 3");
            }
        }
    }

    #[test]
    fn double_break_half_closes_viewers_and_survivor_reopens_single() {
        let ds = state();
        ds.load_inventory(61, "ChestBreakA");
        ds.load_inventory(62, "ChestBreakB");
        let d = dirt();
        let first = (9, 64, 9);
        let second = (10, 64, 9);
        let double = ChestLayout::Double { first, second };
        assert!(open_chest_gui(&ds, 61, double, packets::GENERIC_9X6_MENU_TYPE_ID, packets::CHEST_BLOCK_ENTITY_TYPE_ID).is_some());
        assert!(open_chest_gui(&ds, 62, double, packets::GENERIC_9X6_MENU_TYPE_ID, packets::CHEST_BLOCK_ENTITY_TYPE_ID).is_some());
        ds.with_chest_at(first, |s| s.slots[1] = Some((d, 3)));
        ds.with_chest_at(second, |s| s.slots[2] = Some((d, 4)));
        // 破坏 FIRST 半身：返回被关窗者（两名双格观看者），内容只 spill 该半。
        let (stacks, closed) = ds.take_chest_contents(first);
        assert_eq!(stacks, vec![(d, 3)]);
        let mut sorted = closed.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, vec![61, 62]);
        assert!(ds.chest_layout(61).is_none() && ds.chest_layout(62).is_none());
        // 幸存半身以单格重开：27 槽半、内容完整（槽 2 的 4 泥）。
        let pkts = open_chest_gui(&ds, 61, single(second), packets::GENERIC_9X3_MENU_TYPE_ID, packets::CHEST_BLOCK_ENTITY_TYPE_ID).unwrap();
        let content = packets::SetContainerContent::decode_body(
            &find_packet(&pkts, packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID).body,
        )
        .unwrap()
        .0;
        assert_eq!(content.slots.len(), 63);
        assert_eq!((content.slots[2].item_id, content.slots[2].count), (d, 4));
    }

    #[test]
    fn ender_open_packets_menu_title_be_and_63_slots() {
        let ds = state();
        // 无背包（未 load）不开窗，与坐标箱同口径。
        assert!(open_ender_chest_gui(&ds, 91, (4, 64, 4)).is_none());
        ds.load_inventory(91, "EnderOpenUT");
        let pkts = open_ender_chest_gui(&ds, 91, (4, 64, 4)).unwrap();
        assert_eq!(pkts.len(), 3, "0x06 + OpenScreen + Content");
        assert_eq!(pkts[0].id, packets::PLAY_BLOCK_ENTITY_DATA_S2C_ID);
        let be = packets::BlockEntityData::decode_body(&pkts[0].body).unwrap().0;
        assert_eq!((be.x, be.y, be.z), (4, 64, 4));
        assert_eq!(be.type_id, packets::ENDER_CHEST_BLOCK_ENTITY_TYPE_ID, "ender BE type=3 dual-source");
        assert_eq!(be.tag, packets::EMPTY_COMPOUND_TAG.to_vec());
        let open = packets::OpenScreen::decode_body(&pkts[1].body).unwrap().0;
        assert_eq!(
            (open.window_id, open.menu_type, open.title.as_str()),
            (WINDOW_ID, packets::GENERIC_9X3_MENU_TYPE_ID, ENDER_CHEST_GUI_TITLE)
        );
        assert_eq!(open.menu_type, 2, "generic_9x3 dual-source (jar order + Pumpkin WindowType)");
        assert_eq!(open.title, "Ender Chest");
        let content = packets::SetContainerContent::decode_body(&pkts[2].body).unwrap().0;
        assert_eq!(content.slots.len(), 63, "27 ender + 36 player slots");
        assert!(ds.ender_watch(91).is_some());
        assert!(ds.chest_layout(91).is_none(), "ender viewing must not register a chest layout");
    }

    #[test]
    fn ender_two_players_isolated_adjacent_no_merge_and_clicks_route() {
        let ds = state();
        ds.load_inventory(81, "EnderIsoA");
        ds.load_inventory(82, "EnderIsoB");
        let d = dirt();
        let stone = mc_world::drops::ITEM_STONE;
        let pos = (2, 64, 2);
        // 双玩家同坐标开末影箱：各看各的异空间。
        assert!(open_ender_chest_gui(&ds, 81, pos).is_some());
        assert!(open_ender_chest_gui(&ds, 82, pos).is_some());
        ds.with_inventory(81, |inv| inv.set_cursor(Some((d, 5))));
        let (handled, _, sync) = apply_click_and_sync(&ds, 81, &click(0, 0, packets::CLICK_PICKUP));
        assert!(handled);
        assert!(sync.is_empty(), "ender clicks never produce viewer sync");
        assert_eq!(ds.ender_session(81).unwrap().slots[0], Some((d, 5)));
        assert_eq!(ds.ender_session(82).unwrap().slots[0], None, "B must not see A's ender space");
        ds.with_inventory(82, |inv| inv.set_cursor(Some((stone, 3))));
        assert!(apply_click(&ds, 82, &click(1, 0, packets::CLICK_PICKUP)).0);
        assert_eq!(ds.ender_session(82).unwrap().slots[1], Some((stone, 3)));
        assert_eq!(ds.ender_session(81).unwrap().slots[1], None);
        // A 的异空间 SHIFT 回背包、背包 SHIFT 再入异空间（点击路由通）。
        assert!(apply_click(&ds, 81, &click(0, 0, packets::CLICK_QUICK_MOVE)).0);
        assert_eq!(ds.ender_session(81).unwrap().slots[0], None);
        ds.with_inventory(81, |inv| inv.set_slot(9, Some((d, 5))));
        assert!(apply_click(&ds, 81, &click(27, 0, packets::CLICK_QUICK_MOVE)).0);
        assert_eq!(ds.ender_session(81).unwrap().slots[0], Some((d, 5)));
        // 相邻末影箱不合并：A 在邻格重开仍是单格 27 槽菜单（menu 2 / 63 槽），
        // 且看到同一份玩家异空间（不是双格、不是按坐标的新空箱）。
        let pkts = open_ender_chest_gui(&ds, 81, (3, 64, 2)).unwrap();
        let open = packets::OpenScreen::decode_body(
            &find_packet(&pkts, packets::PLAY_OPEN_SCREEN_S2C_ID).body,
        )
        .unwrap()
        .0;
        assert_eq!(open.menu_type, 2, "adjacent ender chests must not merge into generic_9x6");
        let content = packets::SetContainerContent::decode_body(
            &find_packet(&pkts, packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID).body,
        )
        .unwrap()
        .0;
        assert_eq!(content.slots.len(), 63);
        assert_eq!((content.slots[0].item_id, content.slots[0].count), (d, 5));
        // 错窗口号对末影观看者同样拒绝。
        let mut bad = click(0, 0, packets::CLICK_PICKUP);
        bad.container_id = 3;
        assert!(!apply_click(&ds, 81, &bad).0);
    }

    #[test]
    fn ender_changes_never_sync_to_chest_viewer_same_pos_and_vice_versa() {
        // 反例测试：末影观看者 A 与坐标箱观看者 B/C 在**同一坐标**开窗，
        // 任何一方的格变更都不得同步给另一方（会话种类隔离）。
        let ds = state();
        ds.load_inventory(71, "EnderSyncA");
        ds.load_inventory(72, "ChestSyncB");
        ds.load_inventory(73, "ChestSyncC");
        let d = dirt();
        let stone = mc_world::drops::ITEM_STONE;
        let pos = (6, 64, 6);
        assert!(open_ender_chest_gui(&ds, 71, pos).is_some());
        assert!(open_chest_gui(&ds, 72, single(pos), packets::GENERIC_9X3_MENU_TYPE_ID, packets::CHEST_BLOCK_ENTITY_TYPE_ID).is_some());
        assert!(open_chest_gui(&ds, 73, single(pos), packets::GENERIC_9X3_MENU_TYPE_ID, packets::CHEST_BLOCK_ENTITY_TYPE_ID).is_some());
        // A 改末影格 0：同步列表必须为空（B/C 都是坐标箱观看者，零接收）。
        ds.with_inventory(71, |inv| inv.set_cursor(Some((d, 5))));
        let (handled, _, sync) = apply_click_and_sync(&ds, 71, &click(0, 0, packets::CLICK_PICKUP));
        assert!(handled);
        assert!(sync.is_empty(), "ender change must not broadcast to chest viewers: {sync:?}");
        assert_eq!(ds.chest_session(72).unwrap().slots[0], None, "chest at same pos unchanged");
        // B 改坐标箱格 0：只同步给另一名坐标箱观看者 C，绝不给末影观看者 A。
        ds.with_inventory(72, |inv| inv.set_cursor(Some((stone, 3))));
        let (handled, _, sync2) = apply_click_and_sync(&ds, 72, &click(0, 0, packets::CLICK_PICKUP));
        assert!(handled);
        let recipients: Vec<u64> = sync2.iter().map(|(v, _)| *v).collect();
        assert_eq!(recipients, vec![73], "only the other chest viewer syncs: {sync2:?}");
        assert_eq!(ds.ender_session(71).unwrap().slots[0], Some((d, 5)), "ender space unchanged by chest click");
        assert_eq!(ds.chest_session(73).unwrap().slots[0], Some((stone, 3)));
    }

    #[test]
    fn ender_break_keeps_contents_and_reopens_anywhere() {
        let ds = state();
        ds.load_inventory(95, "EnderBreakA");
        ds.load_inventory(96, "EnderBreakB");
        let d = dirt();
        let stone = mc_world::drops::ITEM_STONE;
        let pos = (8, 64, 8);
        assert!(open_ender_chest_gui(&ds, 95, pos).is_some());
        ds.with_inventory(95, |inv| inv.set_cursor(Some((d, 4))));
        assert!(apply_click(&ds, 95, &click(2, 0, packets::CLICK_PICKUP)).0);
        // 同坐标坐标箱观看者 B 及其内容在末影破坏时不受影响。
        assert!(open_chest_gui(&ds, 96, single(pos), packets::GENERIC_9X3_MENU_TYPE_ID, packets::CHEST_BLOCK_ENTITY_TYPE_ID).is_some());
        ds.with_inventory(96, |inv| inv.set_cursor(Some((stone, 2))));
        assert!(apply_click(&ds, 96, &click(2, 0, packets::CLICK_PICKUP)).0);
        // 末影方块被挖（分流路径）：只关 A 的末影窗，无 spill 返回值。
        let closed = ds.ender_chest_broken(pos);
        assert_eq!(closed, vec![95]);
        assert!(ds.ender_watch(95).is_none());
        assert!(ds.chest_layout(96).is_some(), "chest viewer at same pos keeps watching");
        assert_eq!(ds.chest_session(96).unwrap().slots[2], Some((stone, 2)));
        // 任意坐标重开末影箱：格 2 的泥土完好（全量包为准）。
        let pkts = open_ender_chest_gui(&ds, 95, (20, 64, 20)).unwrap();
        let content = packets::SetContainerContent::decode_body(
            &find_packet(&pkts, packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID).body,
        )
        .unwrap()
        .0;
        assert_eq!((content.slots[2].item_id, content.slots[2].count), (d, 4));
        // 关窗（C2S close 同路径）：只清观看，内容仍在。
        ds.close_ender_chest(95);
        assert!(ds.ender_watch(95).is_none());
        assert!(open_ender_chest_gui(&ds, 95, pos).is_some());
        assert_eq!(ds.ender_session(95).unwrap().slots[2], Some((d, 4)));
    }
}
