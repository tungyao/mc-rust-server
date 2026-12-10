//! inventory: 服务端权威玩家背包（36 格主+快捷栏口径，46 槽全量同步），只兼容 26.3/777。
//!
//! 槽位（Inventory 窗口表 Player Inventory，与 `container_set_content` 46 槽一致）：
//! 0=合成输出 1-4=合成输入 5-8=盔甲 9-35=主背包 36-44=快捷栏 45=副手。
//! P18 只用 9-35 与 36-44（拾取填充），`selected` 0..=8 对应 36+selected（C2S 0x36）。
//! 全量同步发 `SetContainerContent`（46 槽），拾取/放置发 `SetContainerSlot`（单槽）。
//!
//! 存档：`player-<user>-<seed>.dat`（seed 隔离），与 overrides 存档同目录。
//! 键用稳定用户名而非 uuid：离线模式 `offline_uuid` 每次登录随机 v4（见
//! `mc_protocol::packets::login::offline_uuid`），uuid 作键则重连永远 miss；
//! 用户名在离线模式是稳定身份。在线模式落地后应切回 uuid 键（TODO）。
//!
//! P40：加入生存三字段（health/food/saturation）并设存档 v3（= v2 + 12B 尾部生存字段），
//! v1/v2 旧档仍可读、生存值取默认满状态；redb `players` 表对应 v2 记录（见 store.rs）。
//! P53：v4 = v3 + 尾部 6B（exhaustion f32 BE + gamemode u8 + tool_enchant u8）；
//! v1–v3 旧档兼容读，缺省 0 / survival / none；redb `players` v3 同口径。
//! P40 合成：槽 1–4 现在允许 PICKUP 放入/取出原料，槽 0 是只读结果槽（点击走
//! `craft_result`）；9–45 的 PICKUP/SWAP/QUICK_MOVE/THROW 语义一字未改。
//! P77 背包组分存储：槽位 `potion`（vanilla holder id）随背包持久化（存档 v5 / redb v4），
//! 普通槽逐字节不变；药水瓶仅同类型合并，存档缺字段回退 None，不断会话。
//! P100 通用组件：每槽另存有序 added 组件 + removed 表（`inventory_components.rs`，
//! 存档 v6 / redb players 记录 v5）；potion 行为逐字节不变，旧档缺组件 = 空。

use std::io::{Read, Write};
use std::path::Path;

use crate::items::MAX_STACK;

/// 全量同步槽位数（container_set_content 固定 46）。
pub const SLOT_COUNT: usize = 46;
/// 主背包槽范围。
pub const MAIN_START: usize = 9;
pub const MAIN_END: usize = 35;
/// 快捷栏槽范围。
pub const HOTBAR_START: usize = 36;
pub const HOTBAR_END: usize = 44;

/// 存档魔数 + 版本（自有格式，与 P17 overrides 存档同目录、seed 隔离）。
/// v2 = v1 + 尾部 4 字节总经验（P31）；v3 = v2 + 尾部 12 字节生存状态（P40：
/// health f32 BE + food i32 BE + saturation f32 BE）；v4 = v3 + 尾部 6 字节
/// （P53：exhaustion f32 BE + gamemode u8 + tool_enchant u8）；v5 = v4 + 每条目
/// 组分（P77：槽u8+物品i32+数量i32+组分标志u8+标志为1时holder u32 BE，仅
/// `carries_potion_contents` 三种药水瓶有效，其它槽标志恒 0）。
/// v6 = v5 + 每条目通用组件块（P100：added 条数 u16 + [type i32 + 载荷长 u32 + 载荷] +
/// removed 条数 u16 + [type i32]，编码见 `inventory_components::encode_components_block`）。
/// v1–v5 旧档仍可读，XP/生存/疲劳/设置/组分/通用组件分别缺省 0 / 满状态 / 0 / survival,none / None / 空。
const SAVE_MAGIC: [u8; 4] = *b"P18I";
const SAVE_VERSION: u8 = 6;
const LEGACY_SAVE_VERSION: u8 = 1;
const LEGACY_SAVE_VERSION_V2: u8 = 2;
const LEGACY_SAVE_VERSION_V3: u8 = 3;
const LEGACY_SAVE_VERSION_V4: u8 = 4;
const LEGACY_SAVE_VERSION_V5: u8 = 5;

/// P53 A4：游戏模式存档码（与 `mc_network::GameMode` 的 as_str 顺序无关，固定映射）。
pub const SETTINGS_GAMEMODE_SURVIVAL: u8 = 0;
pub const SETTINGS_GAMEMODE_CREATIVE: u8 = 1;
/// P53 A4：工具附魔存档码（none / fortune / silk_touch）。
pub const SETTINGS_ENCHANT_NONE: u8 = 0;
pub const SETTINGS_ENCHANT_FORTUNE: u8 = 1;
pub const SETTINGS_ENCHANT_SILK_TOUCH: u8 = 2;
/// 新背包开局石头数（hotbar 槽 36）。
pub const STARTER_COUNT: i32 = 64;

/// 服务端权威玩家背包（单玩家实例；多连接按 conn_id 各持一份，见 net 层 DropState）。
#[derive(Debug, Clone)]
pub struct PlayerInventory {
    pub(crate) slots: [Option<(i32, i32)>; SLOT_COUNT],
    /// P77：每槽药水组分（vanilla `minecraft:potion` holder id；仅三种药水瓶有效，
    /// 其它槽恒 None；`None` = 无组分旧形状，普通槽逐字节不变）。
    pub(crate) slot_potions: [Option<u32>; SLOT_COUNT],
    /// P100：每槽其余 added 组件（有序、不含朴素 potion 53；空槽恒空，见 `components_at`）。
    pub(crate) slot_components: [Vec<mc_protocol::packets::ComponentEntry>; SLOT_COUNT],
    /// P100：每槽 removed 组件类型号表（空槽恒空）。
    pub(crate) slot_removed: [Vec<i32>; SLOT_COUNT],
    selected: u8,
    state_id: i32,
    /// 鼠标手持栈（ContainerClick 拖拽中转；不存盘，断线时 `stow_cursor` 收回）。
    pub(crate) cursor: Option<(i32, i32)>,
    /// P77：光标组分 sidecar（与 cursor 同物时有效；断线收回背包时保留类型）。
    pub(crate) cursor_potion: Option<u32>,
    /// P100：光标其余 added 组件（与 cursor 同物时有效；旧 `set_cursor*` 无组件 API 时清空）。
    pub(crate) cursor_components: Vec<mc_protocol::packets::ComponentEntry>,
    /// P100：光标 removed 表。
    pub(crate) cursor_removed: Vec<i32>,
    /// P31 总经验值（与背包同文件存盘；旧存档缺省 0）。
    total_xp: i32,
    /// P40 生存状态（与背包同文件/同 redb 记录存盘；旧档默认满血满饥饿）。
    survival: crate::survival::SurvivalState,
    /// P53 A2：疲劳度浮点伴随状态（旧档缺字段按 0 处理）。
    exhaustion: f32,
    /// P53 A4：跨重连持久化的后台设置（旧档默认 survival / none）。
    gamemode: u8,
    tool_enchant: u8,
}

impl Default for PlayerInventory {
    fn default() -> Self {
        Self {
            slots: [None; SLOT_COUNT],
            slot_potions: [None; SLOT_COUNT],
            slot_components: std::array::from_fn(|_| Vec::new()),
            slot_removed: std::array::from_fn(|_| Vec::new()),
            selected: 0,
            state_id: 1,
            cursor: None,
            cursor_potion: None,
            cursor_components: Vec::new(),
            cursor_removed: Vec::new(),
            total_xp: 0,
            survival: crate::survival::SurvivalState::full(),
            exhaustion: 0.0,
            gamemode: SETTINGS_GAMEMODE_SURVIVAL,
            tool_enchant: SETTINGS_ENCHANT_NONE,
        }
    }
}

impl PlayerInventory {
    pub fn new() -> Self {
        Self::default()
    }

    /// 鼠标手持栈（同步给客户端 carried 用）。
    pub fn cursor(&self) -> Option<(i32, i32)> {
        self.cursor
    }

    /// P47 工作台会话用：直接设置光标栈（背包 2×2 的 click 语义不变）。
    /// P77：清组分（旧调用方无组分概念，防 stale 串到新瓶上；组分经 sidecar/新 API 传递）。
    pub fn set_cursor(&mut self, stack: Option<(i32, i32)>) {
        self.cursor = stack;
        self.cursor_potion = None;
        self.cursor_components.clear();
        self.cursor_removed.clear();
    }

    /// 手持栈搬回背包（断线时调用，避免凭空消失；实在装不下才丢弃）。
    /// P77：光标组分随收回保留（见 `inventory_potion.rs`）。
    pub fn stow_cursor(&mut self) {
        while let Some((id, c)) = self.cursor {
            let pot = self.cursor_potion();
            let (comps, rm) = (self.cursor_components.clone(), self.cursor_removed.clone());
            let left = self.add_item_with_components(id, c, pot, &comps, &rm);
            if left >= c {
                self.cursor = None;
                self.cursor_potion = None;
                self.cursor_components.clear();
                self.cursor_removed.clear();
                break;
            }
            self.cursor = if left > 0 { Some((id, left)) } else { None };
            if self.cursor.is_none() {
                self.cursor_potion = None;
                self.cursor_components.clear();
                self.cursor_removed.clear();
            }
        }
    }

    /// 集装箱点击应用（玩家背包窗口；返回 true=状态变了）：
    /// P40 起 PICKUP 额外接受合成格 1..=4；SWAP/QUICK_MOVE/THROW 仍只处理 9..=45。
    /// - PICKUP(0) 左键 button=0：拿起整栈 / 放下 / 同物合并 / 异物交换；
    ///   右键 button=1：放一 / 拿半（向上取整）。
    /// - SWAP(2)：button=快捷栏序号 0..=8，与点击槽交换。
    /// - QUICK_MOVE(1)：整栈搬到另一分区（主包<->快捷栏），先合并后进空槽。
    /// 其它类型/越界槽返回 false（调用方全量同步，把客户端预测回滚）。
    pub fn apply_click(&mut self, slot: i16, button: i8, click_type: u8) -> bool {
        match click_type {
            0 => self.click_pickup(slot, button),
            1 => self.click_quick_move(slot),
            // P60：合成格 1..=4 的数字键交换走格↔快捷栏（原版 SWAP 口径）。
            2 if (1..=4).contains(&slot) => self.swap_grid_hotbar(slot, button),
            2 => self.click_swap_hotbar(slot, button),
            _ => false,
        }
    }

    /// P40：点击合成结果槽（0）= 权威配方判定 + 扣 1-4 格原料 + 结果给光标（同物已满则
    /// 溢出进背包）。两种鼠标键都取结果（原版左/右点击结果槽都是取走整份）。
    /// 不匹配时返回 None，调用方保持结果槽为空、不扣任何原料。
    pub fn craft_result(&mut self, button: i8) -> Option<(i32, i32)> {
        if button != 0 && button != 1 {
            return None;
        }
        let mut grid = [None; crate::crafting::GRID_SIZE];
        for (i, slot) in grid.iter_mut().enumerate() {
            *slot = self.slots[1 + i];
        }
        // P69：vanilla 未命中时回落特殊分支（transmute/dye/repair 等，不走 GUI）。
        let Some(recipe) = crate::crafting::match_recipe(grid) else {
            return self.craft_result_special(button);
        };
        let (id, count) = recipe.result;
        // 光标为空直接拿；同物未满则合并、装不下的部分进背包；异物则拒绝（不吞光标物品）。
        // P77：合成产物恒非药水，清组分（防 stale）。
        match self.cursor {
            None => {
                self.cursor = Some((id, count));
                self.cursor_potion = None;
                self.cursor_components.clear();
                self.cursor_removed.clear();
            }
            Some((cid, cc)) if cid == id => {
                let take = (crate::items::MAX_STACK - cc).min(count);
                self.cursor = Some((id, cc + take));
                let left = count - take;
                if left > 0 {
                    self.add_item(id, left);
                }
            }
            _ => return None,
        }
        // 原料在校验通过后才扣：consume_grid 只会取对应 ID 的数量。
        if crate::crafting::consume_grid(&mut grid, recipe) {
            for (i, slot) in grid.into_iter().enumerate() {
                self.slots[1 + i] = slot;
                if slot.is_none() {
                    self.slot_potions[1 + i] = None;
                    self.clear_slot_components(1 + i);
                }
            }
        }
        self.slots[crate::crafting::RESULT_SLOT] = None;
        self.slot_potions[crate::crafting::RESULT_SLOT] = None;
        self.clear_slot_components(crate::crafting::RESULT_SLOT);
        Some((id, count))
    }

    /// P69：2×2 特殊合成回落（vanilla 未命中时走 `special::match_special`）。
    /// 光标语义与 [`Self::craft_result`] 一致，消耗走 `consume_special`（逐格扣数）。
    fn craft_result_special(&mut self, button: i8) -> Option<(i32, i32)> {
        if button != 0 && button != 1 {
            return None;
        }
        let grid = [self.slots[1], self.slots[2], self.slots[3], self.slots[4]];
        let hit = crate::special::match_special(&grid)?;
        let (id, count) = hit.output;
        match self.cursor {
            None => {
                self.cursor = Some((id, count));
                self.cursor_potion = None;
                self.cursor_components.clear();
                self.cursor_removed.clear();
            }
            Some((cid, cc)) if cid == id => {
                let take = (crate::items::MAX_STACK - cc).min(count);
                self.cursor = Some((id, cc + take));
                let left = count - take;
                if left > 0 {
                    self.add_item(id, left);
                }
            }
            _ => return None,
        }
        let mut grid = grid;
        if crate::special::consume_special(&mut grid, &hit) {
            for (i, slot) in grid.into_iter().enumerate() {
                self.slots[1 + i] = slot;
                if slot.is_none() {
                    self.slot_potions[1 + i] = None;
                    self.clear_slot_components(1 + i);
                }
            }
        }
        self.slots[crate::crafting::RESULT_SLOT] = None;
        self.slot_potions[crate::crafting::RESULT_SLOT] = None;
        self.clear_slot_components(crate::crafting::RESULT_SLOT);
        Some((id, count))
    }

    /// P56 / 26.3 jar `InventoryMenu.quickMoveStack(player, 0)` +
    /// `AbstractContainerMenu.doClick` QUICK_MOVE 循环：SHIFT 点结果槽时把已算出的结果
    /// 整份搬进背包（jar: `moveItemStackTo(stack, 9, 45, true)`），`ResultSlot.onTake`
    /// 逐格扣原料，客户端再重算结果并重复搬运。这里按同一口径循环“匹配→扣料→入包”。
    /// P73：vanilla 用尽后特殊分支同样多轮 + 背包补料（与工作台 SHIFT 同口径，
    /// 锁定首个特殊命中，详见函数体）；放不下整份结果时直接停止，绝不吞原料。
    /// P73：特殊分支多轮 + 背包补料（与工作台 SHIFT 同口径）：锁定首个特殊命中
    /// （`name` + 产物），循环“匹配（同名）→扣料→入包→背包补空格”；补料谓词走
    /// `special::special_refill_accept`（定形类按槽位角色，无序类按类任意料）。
    /// 放不下整份结果时直接停止，绝不吞原料；料留在格子里（与工作台一致）。
    /// 返回本次连续合成次数。
    pub fn craft_result_quick_move(&mut self) -> usize {
        let mut crafted = 0;
        loop {
            let mut grid = [None; crate::crafting::GRID_SIZE];
            for (i, slot) in grid.iter_mut().enumerate() {
                *slot = self.slots[1 + i];
            }
            // P73：vanilla 循环耗尽后，特殊分支多轮收尾（含背包补料）。
            let Some(recipe) = crate::crafting::match_recipe(grid) else {
                let Some(first) = crate::special::match_special(&grid) else {
                    break;
                };
                let (lock_name, lock_out) = (first.name, first.output.0);
                loop {
                    let mut grid = [None; crate::crafting::GRID_SIZE];
                    for (i, slot) in grid.iter_mut().enumerate() {
                        *slot = self.slots[1 + i];
                    }
                    let Some(hit) = crate::special::match_special(&grid) else {
                        break;
                    };
                    if hit.name != lock_name {
                        break;
                    }
                    let (id, count) = hit.output;
                    if self.free_slots_for(id, count) < count {
                        break;
                    }
                    let mut grid = grid;
                    if !crate::special::consume_special(&mut grid, &hit) {
                        break;
                    }
                    for (i, slot) in grid.into_iter().enumerate() {
                        self.slots[1 + i] = slot;
                        if slot.is_none() {
                            self.slot_potions[1 + i] = None;
                            self.clear_slot_components(1 + i);
                        }
                    }
                    // 先补料后入库：本轮产物不参与补料（否则同物配方会把刚修好的
                    // 剑又拉回格子，产物应进包；补料只用轮前背包余料）。
                    self.refill_special_grid(lock_name, lock_out);
                    assert_eq!(self.add_item(id, count), 0, "capacity pre-checked");
                    self.slots[crate::crafting::RESULT_SLOT] = None;
                    self.slot_potions[crate::crafting::RESULT_SLOT] = None;
                    self.clear_slot_components(crate::crafting::RESULT_SLOT);
                    crafted += 1;
                }
                break;
            };
            let (id, count) = recipe.result;
            if self.free_slots_for(id, count) < count {
                break;
            }
            if !crate::crafting::consume_grid(&mut grid, recipe) {
                break;
            }
            for (i, slot) in grid.into_iter().enumerate() {
                self.slots[1 + i] = slot;
                if slot.is_none() {
                    self.slot_potions[1 + i] = None;
                    self.clear_slot_components(1 + i);
                }
            }
            assert_eq!(self.add_item(id, count), 0, "capacity pre-checked");
            self.slots[crate::crafting::RESULT_SLOT] = None;
            self.slot_potions[crate::crafting::RESULT_SLOT] = None;
            self.clear_slot_components(crate::crafting::RESULT_SLOT);
            crafted += 1;
        }
        crafted
    }

    /// P73：特殊 SHIFT 背包补料。空格按槽位谓词从背包（`MAIN_START..=45`）逐槽搬料，
    /// 每补一槽就重判锁定配方、命中即停（避免多余料破坏件数敏感配方，如 repair
    /// 第三槽会失配）；repair 锁定每槽只搬 1 件（jar `canCombine` 要求两槽恰 1 件，
    /// 整叠搬入会破坏配对），其余类按槽最多 9 件（与工作台 `take_from_inventory`
    /// 同口径）。返回是否补了 ≥1 格；料留在格子里（与工作台一致）。
    fn refill_special_grid(&mut self, lock_name: &'static str, lock_out: i32) -> bool {
        // repair 的件数敏感：多 1 件即失配，宁可逐件补。
        let per_slot = if lock_name == "repair_item" { 1 } else { 9 };
        let mut filled = false;
        for idx in 0..crate::crafting::GRID_SIZE {
            if self.slots[1 + idx].is_some() {
                continue;
            }
            let mut take = None;
            for t in MAIN_START..=45 {
                if let Some((id, c)) = self.slots[t] {
                    if crate::special::special_refill_accept(lock_name, lock_out, idx, id) {
                        take = Some((t, id, c, self.slot_potions[t], self.slot_components[t].clone(), self.slot_removed[t].clone()));
                        break;
                    }
                }
            }
            let Some((t, id, c, pot, comps, rm)) = take else {
                continue;
            };
            let mv = c.min(per_slot);
            if c > mv {
                self.slots[t] = Some((id, c - mv));
            } else {
                self.slots[t] = None;
                self.slot_potions[t] = None;
                self.clear_slot_components(t);
            }
            self.slots[1 + idx] = Some((id, mv));
            self.slot_potions[1 + idx] = pot;
            self.slot_components[1 + idx] = comps;
            self.slot_removed[1 + idx] = rm;
            filled = true;
            // 够配即停。
            let mut grid = [None; crate::crafting::GRID_SIZE];
            for (i, slot) in grid.iter_mut().enumerate() {
                *slot = self.slots[1 + i];
            }
            if crate::special::match_special(&grid).is_some_and(|h| h.name == lock_name) {
                break;
            }
        }
        filled
    }

    /// P56 / 26.3 jar `InventoryMenu.slotsChanged` → `CraftingMenu.slotChangedCraftingGrid`：
    /// 结果槽是服务端按合成格算出来的（`resultSlots.setItem(0, result)`），不是手放进去的。
    /// 这里给出要写进全量/单槽同步包槽 0 的协议 Slot；没有配方时为空。
    pub fn craft_result_protocol_slot(&self) -> mc_protocol::packets::Slot {
        let mut grid = [None; crate::crafting::GRID_SIZE];
        for (i, slot) in grid.iter_mut().enumerate() {
            *slot = self.slots[1 + i];
        }
        match crate::crafting::match_recipe(grid) {
            Some(recipe) => mc_protocol::packets::Slot {
                components: Vec::new(),
                removed: Vec::new(),
                item_id: recipe.result.0,
                count: recipe.result.1,
                potion: None,
            },
            // P69：结果槽显示同样回落特殊分支（与 craft_result 一致）。
            None => match crate::special::match_special(&grid) {
                Some(hit) => mc_protocol::packets::Slot {
                    components: Vec::new(),
                    removed: Vec::new(),
                    item_id: hit.output.0,
                    count: hit.output.1,
                    potion: None,
                },
                None => mc_protocol::packets::Slot::empty(),
            },
        }
    }

    /// P56 / 26.3 jar `AbstractContainerMenu.doClick` SWAP 分支作用于 `ResultSlot`：
    /// button 0..=8 = 快捷栏槽 36..44，button 40 = 副手槽 45。jar 里结果槽
    /// `mayPlace()==false`，所以目标槽非空时 jar 直接 no-op；本服另外要求光标为空
    /// （避免重复产物）。成功时权威合成结果直接落进该槽，原槽清空；越界一律无操作。
    pub fn craft_result_swap(&mut self, button: i8) -> bool {
        if !(0..=8).contains(&button) && button != 40 {
            return false;
        }
        let idx = if button == 40 { 45 } else { HOTBAR_START + button as usize };
        if self.cursor.is_some() || self.slots[idx].is_some() {
            return false;
        }
        let Some((id, count)) = self.craft_result(0) else {
            return false;
        };
        self.slots[idx] = Some((id, count));
        self.slot_potions[idx] = None;
        self.clear_slot_components(idx);
        self.cursor = None;
        self.cursor_potion = None;
        self.cursor_components.clear();
        self.cursor_removed.clear();
        true
    }

    /// P56 / 26.3 jar `InventoryMenu.quickMoveStack` 对合成格 1..=4 的 SHIFT：
    /// `moveItemStackTo(stack, 9, 45, false)` —— 先同物合并，再填入空格（主包+快捷栏，
    /// 不含副手 45）。旧实现的 `click_quick_move` 只认 9..=45，格内 SHIFT 是 no-op。
    /// P77：组分随槽走（仅同 holder 可合并）。
    pub fn quick_move_grid_slot(&mut self, slot: i16) -> bool {
        if !(1..=4).contains(&slot) {
            return false;
        }
        let idx = slot as usize;
        let Some((id, original)) = self.slots[idx] else {
            return false;
        };
        let want = self.slot_potions[idx];
        let want_comps = self.slot_components[idx].clone();
        let want_rm = self.slot_removed[idx].clone();
        let mut count = original;
        for t in (MAIN_START..=MAIN_END).chain(HOTBAR_START..=HOTBAR_END) {
            if count <= 0 {
                break;
            }
            if let Some((tid, tc)) = self.slots[t] {
                if tid == id && tc < MAX_STACK && self.slot_potions[t] == want && self.slot_components[t] == want_comps && self.slot_removed[t] == want_rm {
                    let take = (MAX_STACK - tc).min(count);
                    self.slots[t] = Some((id, tc + take));
                    count -= take;
                }
            }
        }
        for t in (HOTBAR_START..=HOTBAR_END).chain(MAIN_START..=MAIN_END) {
            if count <= 0 {
                break;
            }
            if self.slots[t].is_none() {
                let take = MAX_STACK.min(count);
                self.slots[t] = Some((id, take));
                self.slot_potions[t] = want;
                self.slot_components[t] = want_comps.clone();
                self.slot_removed[t] = want_rm.clone();
                count -= take;
            }
        }
        if count > 0 {
            self.slots[idx] = Some((id, count));
        } else {
            self.slots[idx] = None;
            self.slot_potions[idx] = None;
            self.clear_slot_components(idx);
        }
        count < original
    }

    /// 可操作槽（P60：主背包 9-35、快捷栏 36-44、副手 45，外加盔甲 5-8；
    /// 盔甲槽按普通槽处理——本服盔甲无属性加成（纯装饰），vanilla 的装备类型
    /// 限制在此不做，免得"穿脱弹回"；合成/结果 0-4 不碰）。
    /// SWAP / QUICK_MOVE / THROW 继续走这里。
    fn play_slot(&self, slot: i16) -> Option<usize> {
        if (5..=8).contains(&slot) || (9..=45).contains(&slot) {
            Some(slot as usize)
        } else {
            None
        }
    }

    /// P60 数字键交换（窗口 0 合成格 1..=4）：与快捷栏/副手互换（原版 SWAP 口径，
    /// button 0..=8 ↔ 36..44，40 ↔ 副手 45；合成格什么都接受）。结果槽/盔甲槽不进此函数。
    /// P77：组分随槽走。
    pub fn swap_grid_hotbar(&mut self, slot: i16, button: i8) -> bool {
        if !(1..=4).contains(&slot) {
            return false;
        }
        let hidx = match button {
            0..=8 => HOTBAR_START + button as usize,
            40 => 45,
            _ => return false,
        };
        let idx = slot as usize;
        if self.slots[idx].is_none() && self.slots[hidx].is_none() {
            return false;
        }
        self.slots.swap(idx, hidx);
        self.slot_potions.swap(idx, hidx);
        self.slot_components.swap(idx, hidx);
        self.slot_removed.swap(idx, hidx);
        true
    }

    /// P40 合成格 + P60 盔甲格：1-4、5-8 也允许 PICKUP（放/取原料/穿脱）；
    /// 盔甲按普通槽处理（见 [`Self::play_slot`]）。槽 0 结果由 `craft_result` 处理。
    /// 只扩展 PICKUP，不改 9-45 原有语义。
    fn pickup_slot(&self, slot: i16) -> Option<usize> {
        if (1..=4).contains(&slot) || (5..=8).contains(&slot) || (9..=45).contains(&slot) {
            Some(slot as usize)
        } else {
            None
        }
    }

    fn click_pickup(&mut self, slot: i16, button: i8) -> bool {
        let idx = match self.pickup_slot(slot) {
            Some(i) => i,
            None => return false,
        };
        // P77+P100：槽/光标组分（potion 消毒比较 + 通用组件表全等才合并；非载体 potion 恒 None）。
        let slot_pot = self.slot_potions[idx];
        let cur_pot = self.cursor_potion;
        let slot_eq = match self.slots[idx] {
            Some((id, _)) => Self::sanitized_potion(id, slot_pot),
            None => None,
        };
        let cur_eq = match self.cursor {
            Some((id, _)) => Self::sanitized_potion(id, cur_pot),
            None => None,
        };
        let (slot_comps, slot_rm) = self.slot_patch(idx);
        let (cur_comps, cur_rm) = self.cursor_patch();
        let same_patch = slot_comps == cur_comps && slot_rm == cur_rm;
        if button == 0 {
            match (self.slots[idx], self.cursor) {
                (None, None) => false,
                (Some(stack), None) => {
                    self.cursor = Some(stack);
                    self.cursor_potion = slot_eq;
                    self.cursor_components = slot_comps;
                    self.cursor_removed = slot_rm;
                    self.slots[idx] = None;
                    self.slot_potions[idx] = None;
                    self.clear_slot_components(idx);
                    true
                }
                (None, Some(c)) => {
                    self.slots[idx] = Some(c);
                    self.slot_potions[idx] = cur_eq;
                    self.slot_components[idx] = cur_comps;
                    self.slot_removed[idx] = cur_rm;
                    self.cursor = None;
                    self.cursor_potion = None;
                    self.cursor_components.clear();
                    self.cursor_removed.clear();
                    true
                }
                (Some((aid, ac)), Some((bid, bc))) if aid == bid && slot_eq == cur_eq && same_patch => {
                    let room = MAX_STACK - ac;
                    if room <= 0 {
                        return false;
                    }
                    let take = room.min(bc);
                    self.slots[idx] = Some((aid, ac + take));
                    // 组分不变（同类型合并，含同组件表）。
                    if bc > take {
                        self.cursor = Some((bid, bc - take));
                    } else {
                        self.cursor = None;
                        self.cursor_potion = None;
                        self.cursor_components.clear();
                        self.cursor_removed.clear();
                    }
                    true
                }
                (Some(a), Some(b)) => {
                    self.slots[idx] = Some(b);
                    self.slot_potions[idx] = cur_eq;
                    self.slot_components[idx] = cur_comps;
                    self.slot_removed[idx] = cur_rm;
                    self.cursor = Some(a);
                    self.cursor_potion = slot_eq;
                    self.cursor_components = slot_comps;
                    self.cursor_removed = slot_rm;
                    true
                }
            }
        } else if button == 1 {
            match (self.slots[idx], self.cursor) {
                (None, None) => false,
                (None, Some((bid, bc))) => {
                    self.slots[idx] = Some((bid, 1));
                    self.slot_potions[idx] = cur_eq;
                    self.slot_components[idx] = cur_comps;
                    self.slot_removed[idx] = cur_rm;
                    if bc > 1 {
                        self.cursor = Some((bid, bc - 1));
                    } else {
                        self.cursor = None;
                        self.cursor_potion = None;
                        self.cursor_components.clear();
                        self.cursor_removed.clear();
                    }
                    true
                }
                (Some((aid, ac)), None) => {
                    let take = (ac + 1) / 2;
                    self.cursor = Some((aid, take));
                    self.cursor_potion = slot_eq;
                    self.cursor_components = slot_comps;
                    self.cursor_removed = slot_rm;
                    if ac > take {
                        self.slots[idx] = Some((aid, ac - take));
                    } else {
                        self.slots[idx] = None;
                        self.slot_potions[idx] = None;
                        self.clear_slot_components(idx);
                    }
                    true
                }
                (Some((aid, ac)), Some((bid, bc))) if aid == bid && slot_eq == cur_eq && same_patch && ac < MAX_STACK => {
                    self.slots[idx] = Some((aid, ac + 1));
                    if bc > 1 {
                        self.cursor = Some((bid, bc - 1));
                    } else {
                        self.cursor = None;
                        self.cursor_potion = None;
                        self.cursor_components.clear();
                        self.cursor_removed.clear();
                    }
                    true
                }
                _ => false,
            }
        } else {
            false
        }
    }

    fn click_swap_hotbar(&mut self, slot: i16, button: i8) -> bool {
        let idx = match self.play_slot(slot) {
            Some(i) => i,
            None => return false,
        };
        // P60：原版 SWAP 口径 button 0..=8 ↔ 快捷栏，40 ↔ 副手 45。
        let hidx = match button {
            0..=8 => HOTBAR_START + button as usize,
            40 => 45,
            _ => return false,
        };
        if idx == hidx {
            return false;
        }
        self.slots.swap(idx, hidx);
        self.slot_potions.swap(idx, hidx);
        self.slot_components.swap(idx, hidx);
        self.slot_removed.swap(idx, hidx);
        true
    }

    /// P60 拖拽分配纯函数：光标 `total` 个 `id` 分到各格（当前内容 `cur`），
    /// 返回每格拿走量 + 光标剩余。非法内容格（异物/已满）跳过。
    /// 左键均分（floor，余数留光标；货不够分格 per=0 时返回 None = 整单不动，
    /// 原版口径）；右键每格 1 个直到光标空。工作台/背包两窗共用。
    /// P77：组分版见 `drag_split_with_potion`（仅同 holder 可合并）。
    pub fn drag_split(id: i32, total: i32, left: bool, cur: &[Option<(i32, i32)>]) -> Option<(Vec<i32>, i32)> {
        Self::drag_split_with_potion(id, total, None, left, &cur.iter().map(|s| s.map(|(a, b)| (a, b, None))).collect::<Vec<_>>())
    }

    /// P60 拖拽分堆落子（窗口 0：合成格 1..=4 + 背包 9..=45；结果槽 0 / 盔甲 5..8 不可进）。
    /// `cursor` 为光标（调用方传入传出）。任一槽非法则整单 no-op、光标不动，返回 false。
    /// P77：光标组分随落子保留（见 `inventory_potion.rs`）。
    pub fn apply_drag_end(&mut self, cursor: &mut Option<(i32, i32)>, left: bool, slots: &[i16]) -> bool {
        // 旧口径（无组分）：光标组分按 None 处理；组分版走 `apply_drag_end_with_potion`。
        let mut cur_potion: Option<(i32, i32, Option<u32>)> = cursor.map(|(id, c)| (id, c, None));
        // 若调用方光标实际带组分（inventory.cursor_potion），此处无法得知；
        // 背包窗口 0 的拖拽经 `handle_drag_w0` 走新口径，旧口径仅兼容单测/非药水路径。
        let ok = self.apply_drag_end_with_potion(&mut cur_potion, left, slots);
        if ok {
            *cursor = cur_potion.map(|(id, c, _)| (id, c));
        }
        ok
    }

    /// P60 双击收集（窗口 0）：光标为空时先拿起点击槽（整栈，同 PICKUP），
    /// 再把合成格 1..=4 + 背包 9..=45 的同种收到光标直到满栈（结果槽不动）。
    /// P77：仅同 holder 可收集（不同类型不混）。
    pub fn collect_all(&mut self, clicked: i16) -> bool {
        let mut changed = false;
        if self.cursor.is_none() {
            let idx = match clicked {
                1..=4 | 9..=45 => clicked as usize,
                _ => return false,
            };
            let Some(stack) = self.slots[idx].take() else {
                return false;
            };
            let pot = self.slot_potions[idx];
            let (comps, rm) = self.slot_patch(idx);
            self.slot_potions[idx] = None;
            self.clear_slot_components(idx);
            self.cursor = Some(stack);
            self.cursor_potion = Self::sanitized_potion(stack.0, pot);
            self.cursor_components = comps;
            self.cursor_removed = rm;
            changed = true;
        }
        let Some((id, mut total)) = self.cursor else {
            return false;
        };
        let want = self.cursor_potion();
        let (want_comps, want_rm) = self.cursor_patch();
        if total >= MAX_STACK {
            return changed;
        }
        for idx in (1..=4).chain(9..=45) {
            if total >= MAX_STACK {
                break;
            }
            if let Some((cid, c)) = self.slots[idx] {
                if cid != id || self.slot_potions[idx] != want || self.slot_components[idx] != want_comps || self.slot_removed[idx] != want_rm {
                    continue;
                }
                let take = (MAX_STACK - total).min(c);
                if c > take {
                    self.slots[idx] = Some((id, c - take));
                } else {
                    self.slots[idx] = None;
                    self.slot_potions[idx] = None;
                    self.clear_slot_components(idx);
                }
                total += take;
                changed = true;
            }
        }
        self.cursor = Some((id, total));
        changed
    }

    fn click_quick_move(&mut self, slot: i16) -> bool {
        let idx = match self.play_slot(slot) {
            Some(i) => i,
            None => return false,
        };
        let (id, mut count) = match self.slots[idx] {
            Some(s) => s,
            None => return false,
        };
        let want = self.slot_potions[idx];
        let want_comps = self.slot_components[idx].clone();
        let want_rm = self.slot_removed[idx].clone();
        // 目标分区：主包 <-> 快捷栏（副手 45 视为快捷栏侧，搬进主包）。
        let targets: Vec<usize> = if (MAIN_START..=MAIN_END).contains(&idx) {
            (HOTBAR_START..=HOTBAR_END).collect()
        } else {
            (MAIN_START..=MAIN_END).collect()
        };
        let mut moved = false;
        for t in targets {
            if count <= 0 {
                break;
            }
            match self.slots[t] {
                Some((tid, tc)) if tid == id && self.slot_potions[t] == want && self.slot_components[t] == want_comps && self.slot_removed[t] == want_rm && tc < MAX_STACK => {
                    let take = (MAX_STACK - tc).min(count);
                    self.slots[t] = Some((tid, tc + take));
                    count -= take;
                    moved = true;
                }
                None => {
                    let take = MAX_STACK.min(count);
                    self.slots[t] = Some((id, take));
                    self.slot_potions[t] = want;
                    self.slot_components[t] = want_comps.clone();
                    self.slot_removed[t] = want_rm.clone();
                    count -= take;
                    moved = true;
                }
                _ => {}
            }
        }
        if !moved {
            return false;
        }
        if count > 0 {
            self.slots[idx] = Some((id, count));
        } else {
            self.slots[idx] = None;
            self.slot_potions[idx] = None;
            self.clear_slot_components(idx);
        }
        true
    }

    pub fn selected(&self) -> u8 {
        self.selected
    }

    pub fn set_selected(&mut self, v: u8) {
        if v <= 8 {
            self.selected = v;
        }
    }

    pub fn selected_slot_index(&self) -> usize {
        HOTBAR_START + self.selected as usize
    }

    pub fn state_id(&self) -> i32 {
        self.state_id
    }

    /// P56 / 26.3 jar `AbstractContainerMenu.incrementStateId()`:
    /// `stateId = stateId + 1 & Short.MAX_VALUE`（15 位回绕：0x7fff → 0）。
    /// 正常会话的 state id 远小于 32768，既有包流逐字节不变；只在长会话回绕时生效。
    pub fn next_state(&mut self) -> i32 {
        self.state_id = (self.state_id + 1) & 0x7fff;
        self.state_id
    }

    // ---- P31 经验（与背包同存档；SetExperience 三字段由 xp 模块换算） ----

    /// 当前总经验值。
    pub fn total_xp(&self) -> i32 {
        self.total_xp
    }

    /// 拾取经验球后累加（返回新的总值；溢出钳制到 i32::MAX）。
    pub fn add_experience(&mut self, amount: i32) -> i32 {
        self.total_xp = (self.total_xp as i64 + amount.max(0) as i64).clamp(0, i32::MAX as i64) as i32;
        self.total_xp
    }

    /// 直接覆盖总经验（读盘/测试用；负值归零）。
    pub fn set_total_xp(&mut self, total: i32) {
        self.total_xp = total.max(0);
    }

    /// 当前经验等级。
    pub fn xp_level(&self) -> i32 {
        crate::xp::level_for_xp(self.total_xp)
    }

    /// 当前等级的经验条进度 0.0..=1.0。
    pub fn xp_progress(&self) -> f32 {
        crate::xp::xp_progress(self.total_xp)
    }

    // ---- P40 生存（与背包同存档/同 redb 记录） ----

    /// 当前生存状态（生命/饥饿/饱和）的只读快照。
    pub fn survival(&self) -> crate::survival::SurvivalState {
        self.survival
    }

    /// 覆盖生存状态（读盘/复活/测试）。保存前会钳制到合法范围。
    pub fn set_survival(&mut self, s: crate::survival::SurvivalState) {
        self.survival = s.sanitize();
    }

    /// 对生存状态做原地修改（ticker/进食/伤害入口）。
    pub fn with_survival<R>(&mut self, f: impl FnOnce(&mut crate::survival::SurvivalState) -> R) -> R {
        f(&mut self.survival)
    }

    // ---- P53：疲劳度 + 跨重连设置（与背包同存档） ----

    pub fn exhaustion(&self) -> f32 {
        self.exhaustion
    }

    pub fn set_exhaustion(&mut self, value: f32) {
        self.exhaustion = crate::survival::sanitize_exhaustion(value);
    }

    /// P53 A4：模式存档码（0=survival，1=creative；非法值归零）。
    pub fn persisted_gamemode(&self) -> u8 {
        if self.gamemode == SETTINGS_GAMEMODE_CREATIVE {
            SETTINGS_GAMEMODE_CREATIVE
        } else {
            SETTINGS_GAMEMODE_SURVIVAL
        }
    }

    pub fn set_persisted_gamemode(&mut self, code: u8) {
        self.gamemode = if code == SETTINGS_GAMEMODE_CREATIVE {
            SETTINGS_GAMEMODE_CREATIVE
        } else {
            SETTINGS_GAMEMODE_SURVIVAL
        };
    }

    /// P53 A4：附魔存档码（0=none，1=fortune，2=silk_touch；非法值归零）。
    pub fn persisted_tool_enchant(&self) -> u8 {
        match self.tool_enchant {
            SETTINGS_ENCHANT_FORTUNE => SETTINGS_ENCHANT_FORTUNE,
            SETTINGS_ENCHANT_SILK_TOUCH => SETTINGS_ENCHANT_SILK_TOUCH,
            _ => SETTINGS_ENCHANT_NONE,
        }
    }

    pub fn set_persisted_tool_enchant(&mut self, code: u8) {
        self.tool_enchant = match code {
            SETTINGS_ENCHANT_FORTUNE => SETTINGS_ENCHANT_FORTUNE,
            SETTINGS_ENCHANT_SILK_TOUCH => SETTINGS_ENCHANT_SILK_TOUCH,
            _ => SETTINGS_ENCHANT_NONE,
        };
    }

    /// 清空所有槽（死亡掉落用；光标也收回后丢弃）。
    /// P77：组分一并清空。
    pub fn clear_all(&mut self) {
        for slot in self.slots.iter_mut() {
            *slot = None;
        }
        for p in self.slot_potions.iter_mut() {
            *p = None;
        }
        for c in self.slot_components.iter_mut() {
            c.clear();
        }
        for r in self.slot_removed.iter_mut() {
            r.clear();
        }
        self.cursor = None;
        self.cursor_potion = None;
        self.cursor_components.clear();
        self.cursor_removed.clear();
    }

    pub fn get(&self, idx: usize) -> Option<(i32, i32)> {
        self.slots.get(idx).copied().flatten()
    }

    /// 直接写入指定槽（P36 存储原型的读盘/迁移辅助；不校验堆叠上限，
    /// 调用方负责合法性）。生产逻辑仍走 `add_item`/`apply_click`。
    /// P77：清组分（防 stale；组分经 `set_slot_with_potion` 写入）。
    pub fn set_slot(&mut self, idx: usize, stack: Option<(i32, i32)>) -> bool {
        if idx >= SLOT_COUNT {
            return false;
        }
        self.slots[idx] = stack;
        self.slot_potions[idx] = None;
        self.clear_slot_components(idx);
        true
    }

    /// 读盘恢复 state_id（P36 存储原型用；钳制到 >=1 与旧读盘口径一致）。
    pub fn set_state_id(&mut self, v: i32) {
        self.state_id = v.max(1);
    }

    pub fn is_empty(&self) -> bool {
        self.slots.iter().all(|s| s.is_none())
    }

    /// 非空槽数（诊断/测试用）。
    pub fn filled_count(&self) -> usize {
        self.slots.iter().filter(|s| s.is_some()).count()
    }

    /// 新背包开局：hotbar 槽 36 给 64 石头（保证“放置扣 1”可验证；生存模式替换）。
    pub fn slots_hotbar_starter(&mut self) {
        self.slots[HOTBAR_START] = Some((crate::drops::ITEM_STONE, STARTER_COUNT));
        self.slot_potions[HOTBAR_START] = None;
        self.clear_slot_components(HOTBAR_START);
    }

    /// 手持槽物品（selected 对应快捷栏槽）。
    pub fn held(&self) -> Option<(i32, i32)> {
        self.get(self.selected_slot_index())
    }

    /// 拾取入库：先填同物品未满栈（只扫主背包 9-35 与快捷栏 36-44，不碰合成/盔甲槽），
    /// 再找空槽（**快捷栏 36-44 优先**，与原版一致；主背包 9-35 其次；副手 45 最后）；
    /// 返回未装下的剩余数量（0=全装下）。
    /// P47：不修改背包，预估还能放下多少个 `item_id`（SHIFT 连续合成前的能力检查，
    /// 保证扣了合成原料后不会吞掉放不下的产物）。
    /// P77：组分版见 `inventory_potion.rs`（仅同 holder 可合并）。
    pub fn free_slots_for(&self, item_id: i32, limit: i32) -> i32 {
        self.free_slots_for_with_potion(item_id, None, limit)
    }

    pub fn add_item(&mut self, item_id: i32, count: i32) -> i32 {
        self.add_item_with_potion(item_id, count, None)
    }

    /// 手持槽扣 1（放置成功用）；返回 (item_id, 剩余count)；空手返回 None。
    /// P77：剩余栈保留组分。
    pub fn consume_held(&mut self) -> Option<(i32, i32)> {
        let idx = self.selected_slot_index();
        let (id, c) = self.slots[idx]?;
        if c <= 1 {
            self.slots[idx] = None;
            self.slot_potions[idx] = None;
            self.clear_slot_components(idx);
            Some((id, 0))
        } else {
            self.slots[idx] = Some((id, c - 1));
            Some((id, c - 1))
        }
    }

    /// Q 扔手持（P19；原版 `ServerboundPlayerActionPacket$Action` DROP 语义）：
    /// `all=false`（DROP_ITEM=5，Q）扔 1 个，`all=true`（DROP_ALL_ITEMS=4，Ctrl+Q）
    /// 扔整栈；返回 (item_id, 扔出数量)。空手返回 None（调用方只 ack，不落子不断线）。
    /// P77：组分版见 `inventory_potion.rs`。
    pub fn throw_held(&mut self, all: bool) -> Option<(i32, i32)> {
        self.throw_held_full(all).map(|(id, c, _)| (id, c))
    }

    /// 背包打开时按 Q（P19；原版 `AbstractContainerMenu.doClick` 的 THROW 分支）：
    /// 要求光标为空（手持栈时原版无操作，返回 None）；button=0 扔 1 个，
    /// button=1 扔整栈；其它 button/越界槽/空槽返回 None。
    /// 返回 (item_id, 扔出数量)，调用方在脚下生成掉落实体。
    /// P77：组分版见 `inventory_potion.rs`。
    pub fn throw_from_slot(&mut self, slot: i16, button: i8) -> Option<(i32, i32)> {
        self.throw_from_slot_full(slot, button).map(|(id, c, _)| (id, c))
    }

    /// P60：按背包下标扔（工作台窗口 1 的背包槽 window-1 即下标；与
    /// `throw_from_slot` 同口径：光标须空，button 0 扔 1 个、1 扔整组）。
    /// P77：组分版见 `inventory_potion.rs`。
    pub fn throw_from_index(&mut self, idx: usize, button: i8) -> Option<(i32, i32)> {
        self.throw_from_index_full(idx, button).map(|(id, c, _)| (id, c))
    }

    /// 全量同步槽（46 个 Slot，空位 count=0）。
    /// P77：背包组分随包（载体+holder 才带 53，其它逐字节不变）。
    pub fn to_protocol_slots(&self) -> Vec<mc_protocol::packets::Slot> {
        self.slots
            .iter()
            .enumerate()
            .map(|(i, s)| match s {
                Some((id, c)) => mc_protocol::packets::Slot {
                    components: self.slot_components[i].clone(),
                    removed: self.slot_removed[i].clone(),
                    count: *c,
                    item_id: *id,
                    potion: self.potion_at(i),
                },
                None => mc_protocol::packets::Slot::empty(),
            })
            .collect()
    }

    pub fn protocol_slot(&self, idx: usize) -> mc_protocol::packets::Slot {
        match self.get(idx) {
            Some((id, c)) => {
                let (components, removed) = self.slot_patch(idx);
                mc_protocol::packets::Slot {
                    components,
                    removed,
                    count: c,
                    item_id: id,
                    potion: self.potion_at(idx),
                }
            }
            None => mc_protocol::packets::Slot::empty(),
        }
    }

    /// 鼠标手持同步槽（Content carried 用）。
    /// P77：光标组分随包（载体+holder 才带 53）。P100：其余组件随包。
    pub fn cursor_slot(&self) -> mc_protocol::packets::Slot {
        match self.cursor {
            Some((id, c)) => {
                let (components, removed) = self.cursor_patch();
                mc_protocol::packets::Slot {
                    components,
                    removed,
                    count: c,
                    item_id: id,
                    potion: self.cursor_potion(),
                }
            }
            None => mc_protocol::packets::Slot::empty(),
        }
    }

    /// 存档路径：`dir/player-<user>-<seed>.dat`（user 为稳定用户名，见模块文档）。
    pub fn save_path(dir: &Path, user_tag: &str, seed: i64) -> std::path::PathBuf {
        dir.join(format!("player-{user_tag}-{seed}.dat"))
    }

    /// 落盘（tmp+rename 原子替换）：魔数/版本/selected/state/条目
    /// （v1–v4：槽u8+物品i32+数量i32；v5：+组分标志u8+标志为1时holder u32 BE；
    /// v6：+P100 组件块）+ 尾部 4B 总经验（v2+）+ 12B 生存状态（v3+）+ 6B 疲劳/设置（v4+，P53）。
    /// P77/P100：仅载体 potion 标志可为 1；旧档缺组分/组件回退 None/空，不断会话。
    pub fn save_to_dir(&self, dir: &Path, user_tag: &str, seed: i64) -> std::io::Result<usize> {
        std::fs::create_dir_all(dir)?;
        let mut entries = Vec::new();
        for (i, s) in self.slots.iter().enumerate() {
            if let Some((id, c)) = s {
                let (comps, rm) = self.slot_patch(i);
                entries.push((i as u8, *id, *c, self.slot_potions[i], comps, rm));
            }
        }
        let path = Self::save_path(dir, user_tag, seed);
        let tmp = path.with_extension("tmp");
        let mut buf = Vec::with_capacity(12 + entries.len() * 14 + 4 + 12 + 6);
        buf.extend_from_slice(&SAVE_MAGIC);
        buf.push(SAVE_VERSION);
        buf.push(self.selected);
        buf.extend_from_slice(&self.state_id.to_be_bytes());
        buf.extend_from_slice(&(entries.len() as u16).to_be_bytes());
        for (slot, id, count, pot, comps, rm) in &entries {
            buf.push(*slot);
            buf.extend_from_slice(&id.to_be_bytes());
            buf.extend_from_slice(&count.to_be_bytes());
            let sanitized = Self::sanitized_potion(*id, *pot);
            if let Some(h) = sanitized {
                buf.push(1);
                buf.extend_from_slice(&h.to_be_bytes());
            } else {
                buf.push(0);
            }
            let (added, removed) = Self::sanitized_stack_components(*id, sanitized, comps.clone(), rm.clone());
            crate::inventory_components::encode_components_block(&mut buf, &added, &removed);
        }
        // v2：尾部追加总经验（i32 BE）；旧版本文件无此字段，读盘按 0 处理。
        buf.extend_from_slice(&self.total_xp.to_be_bytes());
        // v3：生存三字段（f32/i32/f32 BE），旧版本文件无此字段，读盘按满状态处理。
        buf.extend_from_slice(&self.survival.health.to_be_bytes());
        buf.extend_from_slice(&self.survival.food.to_be_bytes());
        buf.extend_from_slice(&self.survival.saturation.to_be_bytes());
        // v4（P53）/v5：exhaustion f32 BE + gamemode u8 + tool_enchant u8。
        buf.extend_from_slice(&self.exhaustion.to_be_bytes());
        buf.push(self.gamemode);
        buf.push(self.tool_enchant);
        {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(&buf)?;
            f.flush()?;
        }
        std::fs::rename(&tmp, &path)?;
        Ok(entries.len())
    }

    /// 读盘（缺文件=空背包，返回 (inventory, is_new)；损坏报错由调用方回退空背包）。
    /// P77/P100：v6 条目带 potion + 通用组件块，v5 带 potion，v1–v4 旧档缺省回退，不断会话。
    pub fn load_from_dir(dir: &Path, user_tag: &str, seed: i64) -> std::io::Result<(Self, bool)> {
        let path = Self::save_path(dir, user_tag, seed);
        let mut f = match std::fs::File::open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Self::new(), true)),
            Err(e) => return Err(e),
        };
        let mut head = [0u8; 12];
        f.read_exact(&mut head).map_err(|e| std::io::Error::new(e.kind(), format!("{}: 头损坏 ({e})", path.display())))?;
        if head[0..4] != SAVE_MAGIC {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{}: 魔数不符（非 P18 背包存档）", path.display())));
        }
        if head[4] != SAVE_VERSION
            && head[4] != LEGACY_SAVE_VERSION
            && head[4] != LEGACY_SAVE_VERSION_V2
            && head[4] != LEGACY_SAVE_VERSION_V3
            && head[4] != LEGACY_SAVE_VERSION_V4
            && head[4] != LEGACY_SAVE_VERSION_V5
        {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{}: 版本 {} 不支持", path.display(), head[4])));
        }
        let version = head[4];
        let mut inv = Self::new();
        inv.selected = if head[5] <= 8 { head[5] } else { 0 };
        inv.state_id = i32::from_be_bytes(head[6..10].try_into().unwrap()).max(1);
        let count = u16::from_be_bytes(head[10..12].try_into().unwrap()) as usize;
        if count > SLOT_COUNT {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{}: 条目数 {count} 过大", path.display())));
        }
        for _ in 0..count {
            if version == SAVE_VERSION || version == LEGACY_SAVE_VERSION_V5 {
                // v5/v6：9B + 1B 标志 + 标志为1时4B holder（v6 再加组件块）。
                let mut e = [0u8; 9];
                f.read_exact(&mut e).map_err(|e| std::io::Error::new(e.kind(), format!("{}: 条目截断 ({e})", path.display())))?;
                let slot = e[0] as usize;
                let id = i32::from_be_bytes(e[1..5].try_into().unwrap());
                let c = i32::from_be_bytes(e[5..9].try_into().unwrap());
                let mut flag = [0u8; 1];
                f.read_exact(&mut flag).map_err(|e| std::io::Error::new(e.kind(), format!("{}: 组分标志截断 ({e})", path.display())))?;
                let pot = if flag[0] == 1 {
                    let mut h = [0u8; 4];
                    f.read_exact(&mut h).map_err(|e| std::io::Error::new(e.kind(), format!("{}: 组分截断 ({e})", path.display())))?;
                    Some(u32::from_be_bytes(h))
                } else if flag[0] == 0 {
                    None
                } else {
                    return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{}: 组分标志 {} 非法", path.display(), flag[0])));
                };
                let patch = if version == SAVE_VERSION {
                    Some(crate::inventory_components::read_components_block(&mut f).map_err(|e| std::io::Error::new(e.kind(), format!("{}: 组件块截断 ({e})", path.display())))?)
                } else {
                    None
                };
                if slot < SLOT_COUNT && id > 0 && c > 0 && c <= MAX_STACK {
                    inv.slots[slot] = Some((id, c));
                    let sanitized = Self::sanitized_potion(id, pot);
                    inv.slot_potions[slot] = sanitized;
                    if let Some((added, removed)) = patch {
                        let (a, r) = Self::sanitized_stack_components(id, sanitized, added, removed);
                        inv.slot_components[slot] = a;
                        inv.slot_removed[slot] = r;
                    }
                }
            } else {
                let mut e = [0u8; 9];
                f.read_exact(&mut e).map_err(|e| std::io::Error::new(e.kind(), format!("{}: 条目截断 ({e})", path.display())))?;
                let slot = e[0] as usize;
                let id = i32::from_be_bytes(e[1..5].try_into().unwrap());
                let c = i32::from_be_bytes(e[5..9].try_into().unwrap());
                if slot < SLOT_COUNT && id > 0 && c > 0 && c <= MAX_STACK {
                    inv.slots[slot] = Some((id, c));
                }
            }
        }
        // v2+ 尾部 4 字节总经验；v1 无此字段，XP 缺省 0（向后兼容旧存档）。
        if version == SAVE_VERSION || version == LEGACY_SAVE_VERSION_V2 || version == LEGACY_SAVE_VERSION_V3 || version == LEGACY_SAVE_VERSION_V4 || version == LEGACY_SAVE_VERSION_V5 {
            let mut xp = [0u8; 4];
            f.read_exact(&mut xp).map_err(|e| std::io::Error::new(e.kind(), format!("{}: 经验字段截断 ({e})", path.display())))?;
            inv.total_xp = i32::from_be_bytes(xp).max(0);
        }
        // v3+ 生存三字段；v1/v2 无此字段，生存状态取默认满值（向后兼容）。
        if version == SAVE_VERSION || version == LEGACY_SAVE_VERSION_V3 || version == LEGACY_SAVE_VERSION_V4 || version == LEGACY_SAVE_VERSION_V5 {
            let mut health = [0u8; 4];
            let mut food = [0u8; 4];
            let mut sat = [0u8; 4];
            f.read_exact(&mut health)
                .map_err(|e| std::io::Error::new(e.kind(), format!("{}: 生命字段截断 ({e})", path.display())))?;
            f.read_exact(&mut food).map_err(|e| std::io::Error::new(e.kind(), format!("{}: 饥饿字段截断 ({e})", path.display())))?;
            f.read_exact(&mut sat).map_err(|e| std::io::Error::new(e.kind(), format!("{}: 饱和字段截断 ({e})", path.display())))?;
            inv.set_survival(crate::survival::SurvivalState {
                health: f32::from_be_bytes(health),
                food: i32::from_be_bytes(food),
                saturation: f32::from_be_bytes(sat),
            });
        }
        // v4+ 疲劳/设置；v1–v3 旧档缺字段按 0 / survival / none（向后兼容）。
        // P77/P100：v5/v6 与 v4 同尾部（组分/组件块在条目区，不在尾部）。
        if version == SAVE_VERSION || version == LEGACY_SAVE_VERSION_V4 || version == LEGACY_SAVE_VERSION_V5 {
            let mut ex = [0u8; 4];
            f.read_exact(&mut ex).map_err(|e| std::io::Error::new(e.kind(), format!("{}: 疲劳字段截断 ({e})", path.display())))?;
            let mut flags = [0u8; 2];
            f.read_exact(&mut flags).map_err(|e| std::io::Error::new(e.kind(), format!("{}: 设置字段截断 ({e})", path.display())))?;
            inv.set_exhaustion(f32::from_be_bytes(ex));
            inv.set_persisted_gamemode(flags[0]);
            inv.set_persisted_tool_enchant(flags[1]);
        }
        let mut tail = [0u8; 1];
        if f.read(&mut tail)? != 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{}: 文件尾有多余字节", path.display())));
        }
        Ok((inv, false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pickup_merges_and_overflows_to_empty() {
        let mut inv = PlayerInventory::new();
        // 空槽顺序快捷栏优先：先落 36。
        assert_eq!(inv.add_item(55, 3), 0);
        assert_eq!(inv.get(36), Some((55, 3)));
        // 同物品继续合并到第一栈。
        assert_eq!(inv.add_item(55, 61), 0);
        assert_eq!(inv.get(36), Some((55, 64)));
        // 64 满后溢出到下一快捷栏槽。
        assert_eq!(inv.add_item(55, 2), 0);
        assert_eq!(inv.get(37), Some((55, 2)));
        // 背包同步 46 槽。
        assert_eq!(inv.to_protocol_slots().len(), SLOT_COUNT);
    }

    #[test]
    fn consume_held_decrements_and_clears() {
        let mut inv = PlayerInventory::new();
        inv.set_selected(0);
        assert_eq!(inv.consume_held(), None);
        inv.add_item(1, 2);
        // add 先填快捷栏 36，手持 36 为空 → 仍 None；手动选中验证用快捷栏槽。
        inv.slots[36] = Some((1, 2));
        assert_eq!(inv.consume_held(), Some((1, 1)));
        assert_eq!(inv.get(36), Some((1, 1)));
        assert_eq!(inv.consume_held(), Some((1, 0)));
        assert_eq!(inv.get(36), None);
        assert_eq!(inv.consume_held(), None);
    }

    #[test]
    fn throw_held_single_all_and_empty() {
        let mut inv = PlayerInventory::new();
        inv.set_selected(0);
        assert_eq!(inv.throw_held(false), None, "empty hand throws nothing");
        assert_eq!(inv.throw_held(true), None);
        inv.slots[36] = Some((1, 3));
        // Q：扔 1 个，槽剩 2。
        assert_eq!(inv.throw_held(false), Some((1, 1)));
        assert_eq!(inv.get(36), Some((1, 2)));
        // Ctrl+Q：整组扔完，槽变空。
        assert_eq!(inv.throw_held(true), Some((1, 2)));
        assert_eq!(inv.get(36), None);
        // 单个整组扔：一次清空。
        inv.slots[36] = Some((55, 1));
        assert_eq!(inv.throw_held(true), Some((55, 1)));
        assert_eq!(inv.get(36), None);
        inv.slots[36] = Some((55, 1));
        assert_eq!(inv.throw_held(false), Some((55, 1)));
        assert_eq!(inv.get(36), None);
    }

    #[test]
    fn throw_from_slot_button_cursor_and_bounds() {
        let mut inv = PlayerInventory::new();
        inv.slots[9] = Some((55, 10));
        // button=0 扔 1 个。
        assert_eq!(inv.throw_from_slot(9, 0), Some((55, 1)));
        assert_eq!(inv.get(9), Some((55, 9)));
        // button=1 扔整栈。
        assert_eq!(inv.throw_from_slot(9, 1), Some((55, 9)));
        assert_eq!(inv.get(9), None);
        // 空槽/越界/非法 button 无操作。
        assert_eq!(inv.throw_from_slot(9, 0), None);
        assert_eq!(inv.throw_from_slot(0, 0), None, "crafting slots untouched");
        assert_eq!(inv.throw_from_slot(46, 0), None);
        assert_eq!(inv.throw_from_slot(-999, 0), None);
        inv.slots[10] = Some((1, 5));
        assert_eq!(inv.throw_from_slot(10, 2), None);
        assert_eq!(inv.get(10), Some((1, 5)));
        // 光标上有东西时按 Q：原版无操作（doClick THROW 要求 carried 为空）。
        inv.cursor = Some((62, 3));
        assert_eq!(inv.throw_from_slot(10, 0), None);
        assert_eq!(inv.throw_from_slot(10, 1), None);
        assert_eq!(inv.get(10), Some((1, 5)));
        assert_eq!(inv.cursor(), Some((62, 3)));
    }

    #[test]
    fn selected_maps_to_hotbar_and_clamps() {
        let mut inv = PlayerInventory::new();
        inv.set_selected(3);
        assert_eq!(inv.selected_slot_index(), 39);
        inv.set_selected(9);
        assert_eq!(inv.selected(), 3, "越界 selected 必须忽略");
    }

    #[test]
    fn save_load_roundtrip_and_seed_isolation() {
        let dir = std::env::temp_dir().join(format!("mc-p18-inv-{}-rt", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut inv = PlayerInventory::new();
        inv.set_selected(2);
        inv.add_item(55, 5);
        inv.slots[37] = Some((1, 64));
        inv.next_state();
        assert_eq!(inv.save_to_dir(&dir, "uuid-tag", 42).unwrap(), 2);
        let (back, is_new) = PlayerInventory::load_from_dir(&dir, "uuid-tag", 42).unwrap();
        assert!(!is_new);
        assert_eq!(back.selected(), 2);
        assert_eq!(back.get(36), Some((55, 5)));
        assert_eq!(back.get(37), Some((1, 64)));
        // seed 隔离：换 seed 读到新背包。
        let (_, is_new2) = PlayerInventory::load_from_dir(&dir, "uuid-tag", 43).unwrap();
        assert!(is_new2);
        // 缺文件=新背包。
        let (_, is_new3) = PlayerInventory::load_from_dir(&dir, "nobody", 42).unwrap();
        assert!(is_new3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_save_errors() {
        let dir = std::env::temp_dir().join(format!("mc-p18-inv-{}-bad", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(PlayerInventory::save_path(&dir, "u", 9), b"NOPE").unwrap();
        assert!(PlayerInventory::load_from_dir(&dir, "u", 9).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// P31：XP 与背包同文件 roundtrip；v1 旧存档没有 XP 字段，读回缺省 0。
    #[test]
    fn xp_save_load_roundtrip_and_legacy_version() {
        let dir = std::env::temp_dir().join(format!("mc-p31-xp-{}-rt", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut inv = PlayerInventory::new();
        inv.add_item(55, 3);
        assert_eq!(inv.add_experience(5), 5);
        assert_eq!(inv.add_experience(3), 8);
        assert_eq!(inv.xp_level(), 1, "level 1 starts at 7 total XP");
        inv.save_to_dir(&dir, "xp-user", 77).unwrap();
        let (back, is_new) = PlayerInventory::load_from_dir(&dir, "xp-user", 77).unwrap();
        assert!(!is_new);
        assert_eq!(back.total_xp(), 8);
        assert_eq!(back.get(36), Some((55, 3)), "add_item fills the hotbar first");
        // 手写一份 v1 文件（魔数/版本1/selected/state/0 条目，无 XP 尾字段）。
        let mut legacy = b"P18I".to_vec();
        legacy.push(1);
        legacy.push(0);
        legacy.extend_from_slice(&1i32.to_be_bytes());
        legacy.extend_from_slice(&0u16.to_be_bytes());
        std::fs::write(PlayerInventory::save_path(&dir, "legacy", 77), &legacy).unwrap();
        let (old, is_new) = PlayerInventory::load_from_dir(&dir, "legacy", 77).unwrap();
        assert!(!is_new && old.total_xp() == 0, "legacy v1 save must default XP to 0");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn click_pickup_take_place_merge_swap() {
        let mut inv = PlayerInventory::new();
        inv.slots[9] = Some((55, 10));
        // 左键拿起整栈。
        assert!(inv.apply_click(9, 0, 0));
        assert_eq!(inv.get(9), None);
        assert_eq!(inv.cursor(), Some((55, 10)));
        // 左键放到空槽。
        assert!(inv.apply_click(37, 0, 0));
        assert_eq!(inv.get(37), Some((55, 10)));
        assert_eq!(inv.cursor(), None);
        // 同物合并：槽 37 有 10，手持 60 → 槽满 64，手持剩 6。
        inv.cursor = Some((55, 60));
        assert!(inv.apply_click(37, 0, 0));
        assert_eq!(inv.get(37), Some((55, 64)));
        assert_eq!(inv.cursor(), Some((55, 6)));
        // 异物交换。
        inv.slots[38] = Some((1, 3));
        assert!(inv.apply_click(38, 0, 0));
        assert_eq!(inv.get(38), Some((55, 6)));
        assert_eq!(inv.cursor(), Some((1, 3)));
        // 合成结果槽 0 不碰；盔甲槽 5 按普通槽放下（P60，当前光标是换来的 (1,3)）。
        assert!(!inv.apply_click(0, 0, 0));
        assert!(inv.apply_click(5, 0, 0));
        assert_eq!(inv.get(5), Some((1, 3)));
        assert_eq!(inv.cursor(), None);
        // 窗外点击是空操作。
        assert!(!inv.apply_click(-999, 0, 0));
        assert!(!inv.apply_click(46, 0, 0));
    }

    #[test]
    fn click_pickup_right_place_one_take_half() {
        let mut inv = PlayerInventory::new();
        // 右键放一：手持 5 → 槽 1，手持 4。
        inv.cursor = Some((55, 5));
        assert!(inv.apply_click(37, 1, 0));
        assert_eq!(inv.get(37), Some((55, 1)));
        assert_eq!(inv.cursor(), Some((55, 4)));
        // 右键同物再放一。
        assert!(inv.apply_click(37, 1, 0));
        assert_eq!(inv.get(37), Some((55, 2)));
        assert_eq!(inv.cursor(), Some((55, 3)));
        // 右键拿半：槽 9 有 7 → 手持 4，槽剩 3。
        inv.cursor = None;
        inv.slots[9] = Some((62, 7));
        assert!(inv.apply_click(9, 1, 0));
        assert_eq!(inv.cursor(), Some((62, 4)));
        assert_eq!(inv.get(9), Some((62, 3)));
        // 右键异物不碰。
        inv.cursor = Some((55, 1));
        assert!(!inv.apply_click(9, 1, 0));
        assert_eq!(inv.cursor(), Some((55, 1)));
    }

    #[test]
    fn click_swap_hotbar_and_quick_move() {
        let mut inv = PlayerInventory::new();
        inv.slots[9] = Some((55, 5));
        inv.slots[36] = Some((1, 64));
        // 数字键 1：槽 9 <-> 快捷栏 37（空）= 搬过去。
        assert!(inv.apply_click(9, 1, 2));
        assert_eq!(inv.get(9), None);
        assert_eq!(inv.get(37), Some((55, 5)));
        // Shift 点击快捷栏 37 → 搬回主包（先合并后进空槽：9 空）。
        assert!(inv.apply_click(37, 0, 1));
        assert_eq!(inv.get(37), None);
        assert_eq!(inv.get(9), Some((55, 5)));
        // Shift 点击主包 9（cobble×3）：快捷栏无同物，进首个空槽 37。
        inv.slots[9] = Some((62, 3));
        assert!(inv.apply_click(9, 0, 1));
        assert_eq!(inv.get(9), None);
        assert_eq!(inv.get(37), Some((62, 3)));
        // 越界 button 拒绝。
        assert!(!inv.apply_click(9, 9, 2));
        // 未知类型拒绝。
        assert!(!inv.apply_click(9, 0, 9));
    }

    /// P40：合成格可 PICKUP，结果槽点击扣原料；9-45 语义不变。
    #[test]
    fn crafting_grid_pickup_and_result_consumes_inputs() {
        let mut inv = PlayerInventory::new();
        // 从主包拿一个原木放进合成格 1。
        inv.slots[9] = Some((crate::drops::ITEM_OAK_LOG, 1));
        assert!(inv.apply_click(9, 0, 0));
        assert!(inv.apply_click(1, 0, 0));
        assert_eq!(inv.get(1), Some((crate::drops::ITEM_OAK_LOG, 1)));
        // 点结果槽 → 4 木板进光标、原料清空。
        assert_eq!(inv.craft_result(0), Some((crate::drops::ITEM_OAK_PLANKS, 4)));
        assert_eq!(inv.cursor(), Some((crate::drops::ITEM_OAK_PLANKS, 4)));
        assert_eq!(inv.get(1), None);
        // 结果槽 0 仍不可直接 PICKUP；盔甲槽 5 按普通槽放下（P60）再拿回；
        // 合成格仍不能 THROW/SWAP/QUICK_MOVE（走专用路径）。
        assert!(!inv.apply_click(0, 0, 0));
        assert!(inv.apply_click(5, 0, 0));
        assert_eq!(inv.get(5), Some((crate::drops::ITEM_OAK_PLANKS, 4)));
        assert!(inv.apply_click(5, 0, 0));
        assert_eq!(inv.get(5), None);
        assert_eq!(inv.cursor(), Some((crate::drops::ITEM_OAK_PLANKS, 4)));
        // 空合成格可用光标里的木板放入/取回（只扩展 PICKUP，不碰盔甲/快捷栏语义）。
        assert!(inv.apply_click(2, 0, 0));
        assert_eq!(inv.get(2), Some((crate::drops::ITEM_OAK_PLANKS, 4)));
        assert!(inv.apply_click(2, 0, 0));
        assert_eq!(inv.get(2), None);
        assert!(inv.apply_click(9, 0, 0), "stow cursor back to main inventory");
        assert_eq!(inv.cursor(), None);
        assert!(!inv.apply_click(1, 0, 1));
        assert!(!inv.apply_click(1, 0, 2));
        assert_eq!(inv.throw_from_slot(1, 0), None);
    }

    /// P40：生存状态随背包存档 roundtrip，v1/v2 旧档读回满状态。
    #[test]
    fn survival_save_load_roundtrip_and_legacy_defaults() {
        let dir = std::env::temp_dir().join(format!("mc-p40-surv-{}-rt", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut inv = PlayerInventory::new();
        inv.add_item(55, 3);
        inv.set_survival(crate::survival::SurvivalState {
            health: 11.5,
            food: 7,
            saturation: 2.0,
        });
        inv.save_to_dir(&dir, "surv-user", 88).unwrap();
        let (back, _) = PlayerInventory::load_from_dir(&dir, "surv-user", 88).unwrap();
        assert_eq!(back.survival(), inv.survival());
        // v2 旧档（XP=5，无生存字段）仍可读，生存取默认满值。
        let mut v2 = b"P18I".to_vec();
        v2.push(2);
        v2.push(0);
        v2.extend_from_slice(&1i32.to_be_bytes());
        v2.extend_from_slice(&0u16.to_be_bytes());
        v2.extend_from_slice(&5i32.to_be_bytes());
        std::fs::write(PlayerInventory::save_path(&dir, "v2", 88), &v2).unwrap();
        let (old, _) = PlayerInventory::load_from_dir(&dir, "v2", 88).unwrap();
        assert_eq!(old.total_xp(), 5);
        assert_eq!(old.survival(), crate::survival::SurvivalState::full());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// P53：v4 疲劳/设置 roundtrip；v3 旧档缺 6B 时按 0/survival/none 兼容读。
    #[test]
    fn p53_exhaustion_and_settings_save_load_legacy_v3() {
        let dir = std::env::temp_dir().join(format!("mc-p53-inv-{}-rt", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut inv = PlayerInventory::new();
        inv.set_exhaustion(2.25);
        inv.set_persisted_gamemode(SETTINGS_GAMEMODE_CREATIVE);
        inv.set_persisted_tool_enchant(SETTINGS_ENCHANT_SILK_TOUCH);
        inv.save_to_dir(&dir, "p53", 99).unwrap();
        let (back, _) = PlayerInventory::load_from_dir(&dir, "p53", 99).unwrap();
        assert_eq!(back.exhaustion(), 2.25);
        assert_eq!(back.persisted_gamemode(), SETTINGS_GAMEMODE_CREATIVE);
        assert_eq!(back.persisted_tool_enchant(), SETTINGS_ENCHANT_SILK_TOUCH);
        // 手写 v3（XP + 生存 12B，无 P53 尾部）。
        let mut v3 = b"P18I".to_vec();
        v3.push(3);
        v3.push(0);
        v3.extend_from_slice(&1i32.to_be_bytes());
        v3.extend_from_slice(&0u16.to_be_bytes());
        v3.extend_from_slice(&7i32.to_be_bytes());
        v3.extend_from_slice(&9.5f32.to_be_bytes());
        v3.extend_from_slice(&6i32.to_be_bytes());
        v3.extend_from_slice(&1.5f32.to_be_bytes());
        std::fs::write(PlayerInventory::save_path(&dir, "old", 99), &v3).unwrap();
        let (old, _) = PlayerInventory::load_from_dir(&dir, "old", 99).unwrap();
        assert_eq!(old.total_xp(), 7);
        assert_eq!(old.exhaustion(), 0.0);
        assert_eq!(old.persisted_gamemode(), SETTINGS_GAMEMODE_SURVIVAL);
        assert_eq!(old.persisted_tool_enchant(), SETTINGS_ENCHANT_NONE);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cursor_not_persisted_but_stowed_on_unload() {
        let dir = std::env::temp_dir().join(format!("mc-p18-inv-{}-cur", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut inv = PlayerInventory::new();
        inv.add_item(55, 5);
        inv.cursor = Some((62, 3));
        inv.next_state();
        inv.save_to_dir(&dir, "u", 9).unwrap();
        let (back, _) = PlayerInventory::load_from_dir(&dir, "u", 9).unwrap();
        assert_eq!(back.cursor(), None, "cursor 不进存档");
        // stow 把手持收回背包。
        inv.stow_cursor();
        assert_eq!(inv.cursor(), None);
        assert!(inv.to_protocol_slots().iter().any(|s| *s != mc_protocol::packets::Slot::empty() && s.item_id == 62));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- P56：26.3 jar 对齐（InventoryMenu / AbstractContainerMenu） ----

    /// jar `InventoryMenu`: RESULT_SLOT=0 / CRAFT_SLOT_START=1..4 / INV 9..36 /
    /// USE_ROW 36..45 / SHIELD_SLOT=45；`AbstractContainerMenu.SLOT_CLICKED_OUTSIDE=-999`。
    #[test]
    fn p56_window0_slot_layout_matches_inventory_menu() {
        assert_eq!(crate::crafting::RESULT_SLOT, 0);
        assert_eq!(crate::crafting::GRID_SIZE, 4);
        assert_eq!(MAIN_START, 9);
        assert_eq!(MAIN_END, 35);
        assert_eq!(HOTBAR_START, 36);
        assert_eq!(HOTBAR_END, 44);
        assert_eq!(SLOT_COUNT, 46);
        assert_eq!(crate::crafting::CRAFT9_RESULT_SLOT, 0);
        assert_eq!(crate::crafting::CRAFT9_WINDOW_ID, 1);
    }

    /// jar `CraftingMenu.slotChangedCraftingGrid`：结果槽由服务端算出并同步。
    #[test]
    fn p56_result_protocol_slot_is_server_computed() {
        let mut inv = PlayerInventory::new();
        assert_eq!(inv.craft_result_protocol_slot(), mc_protocol::packets::Slot::empty());
        inv.slots[1] = Some((crate::drops::ITEM_OAK_LOG, 1));
        let slot = inv.craft_result_protocol_slot();
        assert_eq!(slot.item_id, crate::drops::ITEM_OAK_PLANKS);
        assert_eq!(slot.count, 4);
        assert_eq!(inv.get(0), None, "结果不写进背包槽 0（只读结果槽）");
    }

    /// jar `ResultSlot.mayPlace()==false`：结果槽只能由配方引擎写入。
    #[test]
    fn p56_result_slot_rejects_hand_placement() {
        let mut inv = PlayerInventory::new();
        inv.set_cursor(Some((crate::drops::ITEM_OAK_LOG, 1)));
        // PICKUP / SWAP / QUICK_MOVE / THROW 都不能把手持物放进槽 0。
        assert!(!inv.apply_click(0, 0, 0));
        assert!(!inv.apply_click(0, 0, 1));
        assert!(!inv.apply_click(0, 0, 2));
        assert_eq!(inv.get(0), None);
        assert_eq!(inv.cursor(), Some((crate::drops::ITEM_OAK_LOG, 1)));
        inv.set_cursor(None);
    }

    /// jar `AbstractContainerMenu.doClick` QUICK_MOVE 循环 + `ResultSlot.onTake`：
    /// SHIFT 结果槽把连续合成的产物入包并逐格扣原料（背包 2×2 不补料）。
    #[test]
    fn p56_shift_result_crafts_repeatedly_and_stows() {
        let mut inv = PlayerInventory::new();
        // 左列竖摆 2 木板 → 木棍（横摆是压力板，原版口径）。
        inv.slots[1] = Some((crate::drops::ITEM_OAK_PLANKS, 1));
        inv.slots[3] = Some((crate::drops::ITEM_OAK_PLANKS, 1));
        assert_eq!(inv.craft_result_quick_move(), 1, "two planks -> four sticks");
        assert_eq!(inv.slots[1], None);
        assert_eq!(inv.slots[3], None);
        assert_eq!(inv.cursor(), None, "SHIFT never touches the cursor");
        let sticks = crate::crafting::RECIPES.iter().find(|r| r.name == "stick").unwrap().result.0;
        assert_eq!(inv.get(36), Some((sticks, 4)), "result lands in hotbar first");
        assert_eq!(inv.craft_result_quick_move(), 0, "no inputs left, no extra craft");
        // 子集语义：单格 2 原木也能做（连做 2 次，耗尽为止；原版 SHIFT 同理）。
        inv.slots[1] = Some((crate::drops::ITEM_OAK_LOG, 2));
        assert_eq!(inv.craft_result_quick_move(), 2);
        assert_eq!(inv.slots[1], None);
        let planks_total: i32 = (9..=44).filter_map(|s| inv.get(s)).filter(|(id, _)| *id == crate::drops::ITEM_OAK_PLANKS).map(|(_, c)| c).sum();
        assert_eq!(planks_total, 8);
    }

    /// jar `AbstractContainerMenu.doClick` SWAP 只在目标槽为空时把结果放进去。
    #[test]
    fn p56_swap_result_into_empty_hotbar_or_offhand() {
        let mut inv = PlayerInventory::new();
        inv.slots[1] = Some((crate::drops::ITEM_OAK_LOG, 1));
        inv.set_cursor(Some((crate::drops::ITEM_STICK, 1)));
        assert!(!inv.craft_result_swap(0), "occupied cursor never crafts via SWAP");
        inv.set_cursor(None);
        // button 0 把 4 木板放进快捷栏 36。
        assert!(inv.craft_result_swap(0));
        assert_eq!(inv.get(36), Some((crate::drops::ITEM_OAK_PLANKS, 4)));
        assert_eq!(inv.get(1), None);
        assert_eq!(inv.cursor(), None);
        // 目标槽非空 → no-op，原料保留。
        inv.slots[1] = Some((crate::drops::ITEM_OAK_LOG, 1));
        assert!(!inv.craft_result_swap(0));
        assert_eq!(inv.slots[1], Some((crate::drops::ITEM_OAK_LOG, 1)));
        // button 40 = 副手槽 45。
        assert!(inv.craft_result_swap(40));
        assert_eq!(inv.get(45), Some((crate::drops::ITEM_OAK_PLANKS, 4)));
        assert!(!inv.craft_result_swap(9));
    }

    /// jar `InventoryMenu.quickMoveStack` 对 1..=4 的 SHIFT：`moveItemStackTo(9, 45, false)`。
    #[test]
    fn p56_quick_move_grid_slot_into_main_or_hotbar() {
        let mut inv = PlayerInventory::new();
        inv.slots[1] = Some((crate::drops::ITEM_OAK_LOG, 3));
        assert!(inv.quick_move_grid_slot(1));
        assert_eq!(inv.get(1), None);
        assert_eq!(inv.get(36), Some((crate::drops::ITEM_OAK_LOG, 3)));
        // 同物合并不新开槽。
        inv.slots[2] = Some((crate::drops::ITEM_OAK_LOG, 2));
        assert!(inv.quick_move_grid_slot(2));
        assert_eq!(inv.get(36), Some((crate::drops::ITEM_OAK_LOG, 5)));
        assert_eq!(inv.get(2), None);
        assert!(!inv.quick_move_grid_slot(1), "empty grid slot does nothing");
        assert!(!inv.quick_move_grid_slot(5), "armor slot is not a craft grid slot");
    }

    /// jar `AbstractContainerMenu.incrementStateId()`：`(state + 1) & Short.MAX_VALUE`。
    #[test]
    fn p56_state_id_wraps_at_short_max() {
        let mut inv = PlayerInventory::new();
        assert_eq!(inv.state_id(), 1);
        inv.set_state_id(0x7fff);
        assert_eq!(inv.next_state(), 0);
        assert_eq!(inv.next_state(), 1);
        inv.set_state_id(123);
        assert_eq!(inv.next_state(), 124);
    }

    #[test]
    fn p60_drag_split_math_matches_vanilla() {
        // 左键均分：10 个分 3 格 → 3/3/3，余 1 留光标。
        let (takes, rest) = PlayerInventory::drag_split(7, 10, true, &[None, None, None]).unwrap();
        assert_eq!(takes, vec![3, 3, 3]);
        assert_eq!(rest, 1);
        // 货不够分格：1 个分 4 格 → 整单不动。
        assert!(PlayerInventory::drag_split(7, 1, true, &[None, None, None, None]).is_none());
        // 右键：每格 1 个直到光标空。
        let (takes, rest) = PlayerInventory::drag_split(7, 2, false, &[None, None, None]).unwrap();
        assert_eq!(takes, vec![1, 1, 0]);
        assert_eq!(rest, 0);
        // 异物/满格跳过：格 1 是别的物品 → 只分格 0/2。
        let cur = [Some((7, 1)), Some((8, 5)), None];
        let (takes, rest) = PlayerInventory::drag_split(7, 6, true, &cur).unwrap();
        assert_eq!(takes, vec![3, 0, 3]);
        assert_eq!(rest, 0);
        // 全满无处可分 → None。
        assert!(PlayerInventory::drag_split(7, 5, true, &[Some((7, 64))]).is_none());
    }

    #[test]
    fn p60_drag_end_window0_places_and_collects() {
        let mut inv = PlayerInventory::new();
        // 左键拖 10 个过 3 个空格：3/3/3，余 1。
        let mut cursor = Some((7, 10));
        assert!(inv.apply_drag_end(&mut cursor, true, &[9, 10, 11]));
        assert_eq!(cursor, Some((7, 1)));
        assert_eq!(inv.get(9), Some((7, 3)));
        assert_eq!(inv.get(11), Some((7, 3)));
        // 非法槽（结果槽 0）→ 整单不动。
        let mut cursor = Some((7, 5));
        assert!(!inv.apply_drag_end(&mut cursor, true, &[9, 0]));
        assert_eq!(cursor, Some((7, 5)));
        assert_eq!(inv.get(9), Some((7, 3)));
        // 双击收集：光标 1 个 + 各处同种 → 收到满栈。
        inv.slots[12] = Some((7, 60));
        inv.slots[36] = Some((7, 10));
        inv.set_cursor(Some((7, 1)));
        assert!(inv.collect_all(9));
        assert_eq!(inv.cursor(), Some((7, 64)));
        assert_eq!(inv.get(12), Some((7, 6)));
        // 收集起点：光标空 + 点有货槽 → 先拿起再收集。
        inv.set_cursor(None);
        assert!(inv.collect_all(12));
        assert_eq!(inv.cursor(), Some((7, 16)));
        assert_eq!(inv.get(12), None);
        assert_eq!(inv.get(36), None);
    }

    #[test]
    fn p60_armor_slots_behave_like_plain_slots() {
        let mut inv = PlayerInventory::new();
        // P60 盔甲槽按普通槽处理（穿脱/交换/扔不再弹回；本服盔甲无属性，
        // vanilla 装备类型限制在此不做）。
        inv.set_cursor(Some((7, 3)));
        assert!(inv.apply_click(5, 0, 0));
        assert_eq!(inv.get(5), Some((7, 3)));
        assert_eq!(inv.cursor(), None);
        assert!(inv.apply_click(5, 0, 0));
        assert_eq!(inv.get(5), None);
        assert_eq!(inv.cursor(), Some((7, 3)));
        inv.set_cursor(None);
        // 数字键与快捷栏交换。
        inv.slots[5] = Some((7, 1));
        inv.slots[36] = Some((8, 2));
        assert!(inv.apply_click(5, 0, 2));
        assert_eq!(inv.get(5), Some((8, 2)));
        assert_eq!(inv.get(36), Some((7, 1)));
        // SHIFT 进包，Q 扔。
        assert!(inv.apply_click(5, 0, 1));
        assert_eq!(inv.get(5), None);
        inv.slots[6] = Some((8, 3));
        assert_eq!(inv.throw_from_slot(6, 0), Some((8, 1)));
        assert_eq!(inv.get(6), Some((8, 2)));
    }

    /// P69: 2x2 backpack falls back to the special branch when vanilla misses.
    #[test]
    fn p69_inventory_special_repair_falls_back() {
        let sword = mc_registry::item_id("minecraft:iron_sword").unwrap() as i32;
        let mut inv = PlayerInventory::new();
        inv.slots[1] = Some((sword, 1));
        inv.slots[2] = Some((sword, 1));
        // Result slot shows the special output.
        let slot = inv.craft_result_protocol_slot();
        assert_eq!(
            slot,
            mc_protocol::packets::Slot {
                components: Vec::new(),
                removed: Vec::new(),
                item_id: sword,
                count: 1,
                potion: None
            }
        );
        // Take: grid clears, cursor holds the product.
        assert_eq!(inv.craft_result(0), Some((sword, 1)));
        assert_eq!(inv.get(1), None);
        assert_eq!(inv.get(2), None);
        assert_eq!(inv.cursor(), Some((sword, 1)));
    }
    /// P73: 特殊 SHIFT 有背包补料的多轮合成（格 2 剑 + 包 2 剑 → 修 2 把，
    /// 与工作台 SHIFT 同口径；旧口径只做格内余量单轮）。
    /// jar `RepairItemRecipe.canCombine` 要求每槽恰 1 件，故 repair 补料按槽 1 件
    /// （其余特殊类沿工作台口径按槽 ≤9 件）；产物合并优先（`add_item`）不影响配对。
    #[test]
    fn p73_special_shift_refills_from_bag() {
        let sword = mc_registry::item_id("minecraft:iron_sword").unwrap() as i32;
        let mut inv = PlayerInventory::new();
        inv.slots[1] = Some((sword, 1));
        inv.slots[2] = Some((sword, 1));
        inv.slots[9] = Some((sword, 1));
        inv.slots[10] = Some((sword, 1));
        // 4 剑全配对：格内 1 对 + 背包 1 对 → 2 轮；产物后入库不参与补料，
        // 剩 2（格 s1 1 把 + 包 s36 1 把），守恒。
        assert_eq!(inv.craft_result_quick_move(), 2);
        // 背包两原剑耗尽（按槽序先耗 s9 再耗 s10）。
        assert_eq!(inv.get(9), None);
        assert_eq!(inv.get(10), None);
        // 守恒：4 剑进 → 2 轮各 -1 → 剩 2。
        let total: i32 = (1..=4).chain(9..=45).filter_map(|s| inv.get(s)).filter(|(id, _)| *id == sword).map(|(_, c)| c).sum();
        assert_eq!(total, 2);
        assert_eq!(inv.cursor(), None, "SHIFT never touches the cursor");
    }
}
