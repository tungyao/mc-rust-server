//! chest: P96 普通箱子窗口 6（generic_9x3，27 槽）的服务端权威
//! ClickContainer 处理 + 右键开窗。
//!
//! 协议（双源，不猜字节）：
//! - 菜单类型 `generic_9x3` = **2**。源 1（jar）：`MenuType.<clinit>` 注册序
//!   `generic_9x1..9x6(0–5)`（与已真机校准的 crafting=12 同一推导链，见
//!   `mc_protocol::packets::GENERIC_9X3_MENU_TYPE_ID` 头注）。源 2（Pumpkin
//!   只读参照，master）：`crates/pumpkin-data/src/generated/screen.rs` 的
//!   `WindowType` 枚举序 Generic9x1/9x2/Generic9x3…（下标 2），与其
//!   `assets/screens.json` 列表一致；Pumpkin 的
//!   `GenericContainerScreenHandler::create_generic_9x3` 亦注明「single chest」
//!   且槽序为「先容器格、后玩家背包（主包 27 + 快捷栏 9）」，与本文件一致。
//!   两源同得 2 才发 GUI（开关关时完全不发，见 NetConfig::chest_container）。
//! - 开窗包序照抄炉子/切石机：`OpenScreen(0x3c)` → `Content(0x12)` 同序直写。
//! - `block_entity_data(0x06)` **本任务不发**：包 ID 本地生成表（6）与 Pumpkin
//!   `packet.rs`(6) 及包体布局（pos + VarInt type + 无名 NBT，Pumpkin
//!   `block_entity_data.rs`）虽可双源，但箱子 BlockEntityType 的 VarInt 数值
//!   在本地 `data/777` 无注册表、Pumpkin master 亦无生成表可核，26.3 客户端
//!   组件化后箱子 NBT 的 Items 编码未经 jar 核验；原版箱盖开合本就走
//!   block_event 观看人数而非 0x06。猜发会触发客户端 `extra bytes` 断线，
//!   故跳过——不影响容器存取/持久化（服务端权威在 redb `block_entities`）。
//!
//! 会话语义（选定，抄营火共享、不抄炉子 per-owner）：内容按方块坐标全服
//! 唯一（`DropState::chest`，键 = pos，落盘键 `chest|x,y,z` 无 owner）。
//! 多人同开同一箱子看同一份、改同一份（同一把锁内原子应用，每次点击／
//! 关窗／断线直写落盘）；另一名观看者不会实时收到同步包（残留：下次点击
//! 自己那侧或重开才拉齐）。不做「单人独占锁」拒绝第二人。
//!
//! 残留（MVP 不做）：双格箱配对（相邻两箱各是独立 27 槽，不合并 54）、
//! 末影箱 per-player 背包（`is_chest_block` 明确排除）、拖拽分堆
//! （QUICK_CRAFT 中间步静默、落子 no-op）、双击收集（PICKUP_ALL）、
//! 潜行右键贴箱放置（与炉子等现有开窗分支同口径：身份不分 sneak）、
//! 箱内存药水类型（potion_contents 与炉子输入格同简化，进箱成无组分瓶）、
//! 破坏时正开着窗的旁观者不会被强制关窗（观看关系会被清，点击走无会话
//! 的回滚路径）。

use crate::broadcast::QueuedPacket;
use crate::drop_state::{ChestSession, DropState};
use mc_protocol::packets;

/// 本服箱子窗口号（空位：0 玩家 / 1 工作台 / 2 切石机 / 3–5 炉子 / 7 酿造 / 8 锻造）。
pub const WINDOW_ID: i32 = 6;
/// generic_9x3 槽数（9×3）。
pub const CHEST_SLOT_COUNT: usize = 27;
/// 之后接标准背包 36 槽：窗口 27..=53 主包（背包 9..=35）、54..=62 快捷栏
/// （背包 36..=44），两者同为 win−18（与 Pumpkin `add_player_slots` 同序）。
pub const INV_BEGIN: i16 = 27;
pub const INV_END: i16 = 62;
/// 箱子界面标题（纯文本，OpenScreen 无名 StringTag 口径与其它窗口一致）。
pub const CHEST_GUI_TITLE: &str = "Chest";
/// 满栈上限（与 `PlayerInventory` 同口径：物品表统一 64）。
const MAX_STACK: i32 = 64;

/// 窗口槽 -> 玩家背包槽（27..=53 → 9..=35；54..=62 → 36..=44，即 win−18）。
pub(crate) fn inv_slot(window_slot: i16) -> Option<i16> {
    match window_slot {
        INV_BEGIN..=INV_END => Some(window_slot - 18),
        _ => None,
    }
}

/// 组箱子全量同步包（0x12）：槽 0..=26 箱子、27..=62 背包镜像 + carried。
pub fn build_chest_content_body(ds: &DropState, conn: u64) -> Option<Vec<u8>> {
    let session = ds.chest_session(conn)?;
    let (slots, carried, state) = ds.with_inventory(conn, |inv| {
        (inv.to_protocol_slots(), inv.cursor_slot(), inv.next_state())
    })?;
    assert_eq!(session.slots.len(), CHEST_SLOT_COUNT);
    let mut window_slots = vec![packets::Slot::empty(); 63];
    for (i, cell) in session.slots.iter().enumerate() {
        window_slots[i] = match cell {
            Some((id, count)) => packets::Slot {
                item_id: *id,
                count: *count,
                potion: None,
                components: Vec::new(),
                removed: Vec::new(),
            },
            None => packets::Slot::empty(),
        };
    }
    for w in INV_BEGIN..=INV_END {
        if let Some(p) = inv_slot(w) {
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

/// Open Screen 0x3c 包体（menu=generic_9x3=2）。
pub fn build_open_screen_body(menu_id: i32) -> Vec<u8> {
    let mut body = Vec::new();
    packets::OpenScreen {
        window_id: WINDOW_ID,
        menu_type: menu_id,
        title: CHEST_GUI_TITLE.into(),
    }
    .encode_body(&mut body);
    body
}

/// 打开箱子 GUI：登记观看关系（共享格按 pos 认领）-> `Open Screen(0x3c)` + `Content(0x12)`。
pub fn open_chest_gui(
    ds: &DropState,
    conn: u64,
    x: i32,
    y: i32,
    z: i32,
    menu_id: i32,
) -> Option<[QueuedPacket; 2]> {
    if ds.with_inventory(conn, |_| ()).is_none() {
        return None;
    }
    ds.open_chest(conn, x, y, z);
    let content = build_chest_content_body(ds, conn)?;
    Some([
        QueuedPacket {
            id: packets::PLAY_OPEN_SCREEN_S2C_ID,
            body: build_open_screen_body(menu_id),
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
    s: &mut ChestSession,
    inv: &mut mc_world::PlayerInventory,
    slot: usize,
    button: i8,
) {
    let mut cursor = inv.cursor();
    let mut cell = s.slots[slot];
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
    s.slots[slot] = cell;
    inv.set_cursor(cursor);
}

/// 箱子点击（C2S 0x12，窗口 6）。返回 `(已处理, 待掉落的被扔栈)`；
/// 已处理必为 true 的调用方随后发全量同步（客户端预测不一致时回滚）。
/// 处理后直写该坐标共享格落盘（不断线丢失口径，见 session_persist）。
pub fn apply_click(
    ds: &DropState,
    conn: u64,
    click: &packets::ContainerClick,
) -> (bool, Option<(i32, i32, Option<u32>)>) {
    let Some(session) = ds.chest_session(conn) else {
        return (false, None);
    };
    if click.container_id != WINDOW_ID {
        return (false, None);
    }
    let pos = (session.x, session.y, session.z);
    let out = apply_click_inner(ds, conn, click);
    if out.0 {
        ds.persist_chest_pos(pos);
    }
    out
}

fn apply_click_inner(
    ds: &DropState,
    conn: u64,
    click: &packets::ContainerClick,
) -> (bool, Option<(i32, i32, Option<u32>)>) {
    // 箱格区 0..=26。
    if (0..=26).contains(&click.slot) {
        let slot = click.slot as usize;
        match click.click_type {
            packets::CLICK_PICKUP => {
                ds.with_chest(conn, |s| {
                    ds.with_inventory(conn, |inv| pickup_chest_slot(s, inv, slot, click.button));
                });
                return (true, None);
            }
            packets::CLICK_QUICK_MOVE => {
                // 箱格 SHIFT -> 进背包（放不下留箱）。
                ds.with_chest(conn, |s| {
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
                ds.with_chest(conn, |s| {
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
                ds.with_chest(conn, |s| {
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
    // 背包区 27..=62。
    if let Some(p) = inv_slot(click.slot) {
        match click.click_type {
            packets::CLICK_QUICK_MOVE => {
                // 背包 SHIFT -> 进箱（合同物堆叠优先、再进空槽；放不下留包）。
                let stack = ds.with_inventory(conn, |inv| inv.get(p as usize)).flatten();
                if let Some((id, count)) = stack {
                    let leftover = ds
                        .with_chest(conn, |s| insert_into_chest(&mut s.slots, id, count))
                        .unwrap_or(count);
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

    #[test]
    fn window_and_slot_mapping_matches_generic_9x3() {
        assert_eq!(
            WINDOW_ID, 6,
            "next free server window id (7/8 brewing/smithing kept)"
        );
        assert_eq!(packets::GENERIC_9X3_MENU_TYPE_ID, 2);
        assert_eq!(CHEST_SLOT_COUNT, 27);
        assert_eq!(inv_slot(27), Some(9), "main bag first slot");
        assert_eq!(inv_slot(53), Some(35), "main bag last slot");
        assert_eq!(inv_slot(54), Some(36), "hotbar first slot");
        assert_eq!(inv_slot(62), Some(44), "hotbar last slot");
        assert_eq!(inv_slot(26), None);
        assert_eq!(inv_slot(63), None);
        // 63 槽全量与会话 27 槽长度同源。
        let ds = state();
        ds.load_inventory(21, "ChestMapUT");
        let pkts = open_chest_gui(&ds, 21, 0, 64, 0, packets::GENERIC_9X3_MENU_TYPE_ID).unwrap();
        assert_eq!(pkts[0].id, packets::PLAY_OPEN_SCREEN_S2C_ID);
        let open = packets::OpenScreen::decode_body(&pkts[0].body).unwrap().0;
        assert_eq!((open.window_id, open.menu_type), (WINDOW_ID, 2));
        let content = packets::SetContainerContent::decode_body(&pkts[1].body)
            .unwrap()
            .0;
        assert_eq!(content.window_id, WINDOW_ID);
        assert_eq!(content.slots.len(), 63, "27 chest + 36 player slots");
    }

    #[test]
    fn pickup_quick_move_swap_and_throw_route_between_chest_and_bag() {
        let ds = state();
        let conn = 22u64;
        ds.load_inventory(conn, "ChestRouteUT");
        let d = dirt();
        assert!(open_chest_gui(&ds, conn, 1, 64, 1, packets::GENERIC_9X3_MENU_TYPE_ID).is_some());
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
        ds.with_inventory(conn, |inv| inv.set_cursor(Some((d, 1))));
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
            open_chest_gui(&ds, 31, 7, 64, 7, packets::GENERIC_9X3_MENU_TYPE_ID).is_none(),
            "no inventory loaded -> no open (furnace parity)"
        );
        ds.load_inventory(31, "ChestShareA");
        ds.load_inventory(32, "ChestShareB");
        let d = dirt();
        assert!(open_chest_gui(&ds, 31, 7, 64, 7, packets::GENERIC_9X3_MENU_TYPE_ID).is_some());
        assert!(open_chest_gui(&ds, 32, 7, 64, 7, packets::GENERIC_9X3_MENU_TYPE_ID).is_some());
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
        assert!(open_chest_gui(&ds, 31, 8, 64, 7, packets::GENERIC_9X3_MENU_TYPE_ID).is_some());
        assert_eq!(
            ds.chest_session(31).unwrap().slots[10],
            None,
            "different pos = different chest"
        );
    }
}
