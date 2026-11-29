//! brewing: P69 酿造台窗口 7 的服务端权威 ClickContainer 处理 + 酿造进度推进。
//!
//! jar 真值（26.3 反编译）：`MenuType.BREWING_STAND=11`，
//! `BrewingStandMenu` 瓶 0/1/2 + 试剂 3 + 燃料 4，之后接标准背包 36 槽
//! （窗口 5..=40）；`BrewingStandBlockEntity` DATA 下标
//! 0=brewTime/1=fuel/2=totalBrew/3=totalFuel（S2C 0x13 差量同步）；
//! BREWING_TIME_SECONDS=20（400 ticks），1 烈焰粉 = 20 次酿造（每次耗 1 格）。
//!
//! 药水类型是 potion_contents 组分；本服 Slot 无 component codec
//! （见 mc-protocol Slot 注释），故类型由服务端 BrewSession 按槽跟踪
//! （新放入的瓶子默认为 water，与原版水瓶一致）；显示口径见 HANDOFF §5.58。
//! 进度由全服唯一 ticker 推进（`DropState::tick_brewing`，锁序 brew→inventory→hub）。

use crate::broadcast::QueuedPacket;
use crate::drop_state::DropState;
use mc_protocol::packets;
use mc_world::brewing as B;

/// 酿造台界面标题（纯文本，OpenScreen 无名 StringTag 口径与工作台一致）。
pub const BREWING_GUI_TITLE: &str = "Brewing Stand";

/// 窗口槽 -> 玩家背包槽（5..=40 主包 9..=35；快捷栏 36..44，即 win+4）。
pub(crate) fn inv_slot(window_slot: i16) -> Option<i16> {
    match window_slot {
        5..=40 => Some(window_slot + 4),
        _ => None,
    }
}

/// 组酿造台全量同步包（0x12）：槽 0/1/2 药水瓶、3 试剂、4 燃料、5..=40 背包镜像。
/// 瓶子只同步物品/数量（类型无 component 口径，服务端会话里跟踪）。
pub fn build_brewing_content_body(ds: &DropState, conn: u64) -> Option<Vec<u8>> {
    let session = ds.brew_session(conn)?;
    let (slots, carried, state) =
        ds.with_inventory(conn, |inv| (inv.to_protocol_slots(), inv.cursor_slot(), inv.next_state()))?;
    let mut window_slots = vec![packets::Slot::empty(); 41];
    for (i, b) in session.bottles.iter().enumerate() {
        window_slots[i] = match b {
            Some((id, count, _)) => packets::Slot { item_id: *id, count: *count },
            None => packets::Slot::empty(),
        };
    }
    window_slots[B::REAGENT_SLOT as usize] = match session.reagent {
        Some((id, count)) => packets::Slot { item_id: id, count },
        None => packets::Slot::empty(),
    };
    window_slots[B::FUEL_SLOT as usize] = match session.fuel {
        Some((id, count)) => packets::Slot { item_id: id, count },
        None => packets::Slot::empty(),
    };
    for w in B::INV_BEGIN..=B::INV_END {
        if let Some(p) = inv_slot(w) {
            window_slots[w as usize] = slots[p as usize];
        }
    }
    let mut body = Vec::new();
    packets::SetContainerContent {
        window_id: B::WINDOW_ID,
        state_id: state,
        slots: window_slots,
        carried,
    }
    .encode_body(&mut body);
    Some(body)
}

/// Open Screen 0x3c 包体（menu=11）。
pub fn build_open_screen_body(menu_id: i32) -> Vec<u8> {
    let mut body = Vec::new();
    packets::OpenScreen {
        window_id: B::WINDOW_ID,
        menu_type: menu_id,
        title: BREWING_GUI_TITLE.into(),
    }
    .encode_body(&mut body);
    body
}

/// 打开酿造台 GUI：登记会话 -> `Open Screen(0x3c)` + `Content(0x12)`。
pub fn open_brewing_gui(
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
    ds.open_brew(conn, x, y, z);
    let content = build_brewing_content_body(ds, conn)?;
    Some([
        QueuedPacket { id: packets::PLAY_OPEN_SCREEN_S2C_ID, body: build_open_screen_body(menu_id) },
        QueuedPacket { id: packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID, body: content },
    ])
}

/// 瓶槽 PICKUP（左键整栈交换，右键放 1/拿半；只收药水瓶四种）。
/// 新放入的瓶子类型记为 water 默认；槽内同种合并保留原类型（见 HANDOFF §5.58）。
fn pickup_bottle(
    slot: &mut Option<(i32, i32, usize)>,
    cursor: &mut Option<(i32, i32)>,
    button: i8,
) {
    if button == 0 {
        match (*slot, *cursor) {
            (None, None) => {}
            (Some((id, c, _)), None) => {
                *cursor = Some((id, c));
                *slot = None;
            }
            (None, Some((cid, cc))) if B::is_bottle_item(cid) => {
                *slot = Some((cid, cc, B::default_potion()));
                *cursor = None;
            }
            (Some((sid, sc, pot)), Some((cid, cc)))
                if sid == cid && B::is_bottle_item(cid) =>
            {
                *slot = Some((sid, sc + cc, pot));
                *cursor = None;
            }
            (a, b) => {
                // 交换：光标须是瓶子（否则 no-op）；槽类型随光标重置为默认。
                if let Some((cid, cc)) = b {
                    if B::is_bottle_item(cid) {
                        *slot = Some((cid, cc, B::default_potion()));
                        *cursor = a.map(|(id, c, _)| (id, c));
                    }
                } else {
                    *slot = None;
                    *cursor = a.map(|(id, c, _)| (id, c));
                }
            }
        }
    } else {
        match (*slot, *cursor) {
            (None, Some((cid, cc))) if B::is_bottle_item(cid) => {
                *slot = Some((cid, 1, B::default_potion()));
                *cursor = if cc > 1 { Some((cid, cc - 1)) } else { None };
            }
            (Some((sid, sc, pot)), Some((cid, cc)))
                if sid == cid && B::is_bottle_item(cid) =>
            {
                *slot = Some((sid, sc + 1, pot));
                *cursor = if cc > 1 { Some((cid, cc - 1)) } else { None };
            }
            (Some((sid, sc, pot)), None) => {
                let take = (sc + 1) / 2;
                *cursor = Some((sid, take));
                *slot = if sc > take { Some((sid, sc - take, pot)) } else { None };
            }
            _ => {}
        }
    }
}

/// 普通槽 PICKUP（试剂槽任意物品；燃料槽仅烈焰粉，由 `gate` 判定）。
fn pickup_plain(
    slot: &mut Option<(i32, i32)>,
    cursor: &mut Option<(i32, i32)>,
    button: i8,
    gate: impl Fn(i32) -> bool,
) {
    if button == 0 {
        match (*slot, *cursor) {
            (None, None) => {}
            (Some(s), None) => {
                *cursor = Some(s);
                *slot = None;
            }
            (None, Some(c)) if gate(c.0) => {
                *slot = Some(c);
                *cursor = None;
            }
            (Some((aid, ac)), Some((bid, bc))) if aid == bid && gate(bid) => {
                *slot = Some((aid, ac + bc));
                *cursor = None;
            }
            _ => {}
        }
    } else {
        match (*slot, *cursor) {
            (None, Some((cid, cc))) if gate(cid) => {
                *slot = Some((cid, 1));
                *cursor = if cc > 1 { Some((cid, cc - 1)) } else { None };
            }
            (Some((sid, sc)), Some((cid, cc))) if sid == cid && gate(cid) => {
                *slot = Some((sid, sc + 1));
                *cursor = if cc > 1 { Some((cid, cc - 1)) } else { None };
            }
            (Some((sid, sc)), None) => {
                let take = (sc + 1) / 2;
                *cursor = Some((sid, take));
                *slot = if sc > take { Some((sid, sc - take)) } else { None };
            }
            _ => {}
        }
    }
}

/// 燃料槽口径（jar 是 `DataComponents.BREWING_FUEL` 组件；本服无组件口径，
/// 按物品 id 收烈焰粉，见 HANDOFF §5.58）。
pub fn fuel_accepts(item: i32) -> bool {
    Some(item) == mc_registry::item_id("minecraft:blaze_powder").map(|v| v as i32)
}

/// 酿造台点击（C2S 0x12，窗口 7）。返回 true=已处理。
pub fn apply_click(ds: &DropState, conn: u64, click: &packets::ContainerClick) -> bool {
    if click.container_id != B::WINDOW_ID {
        return false;
    }
    // 瓶槽 0/1/2。
    if (B::BOTTLE_BEGIN..=B::BOTTLE_END).contains(&click.slot) {
        let idx = (click.slot - B::BOTTLE_BEGIN) as usize;
        match click.click_type {
            packets::CLICK_PICKUP => {
                ds.with_brew(conn, |s| {
                    ds.with_inventory(conn, |inv| {
                        let mut cursor = inv.cursor();
                        if let Some(slot) = s.bottles.get_mut(idx) {
                            pickup_bottle(slot, &mut cursor, click.button);
                        }
                        inv.set_cursor(cursor);
                    });
                });
                return true;
            }
            packets::CLICK_QUICK_MOVE => {
                ds.with_brew(conn, |s| {
                    if let Some((id, count, _)) = s.bottles[idx].take() {
                        ds.with_inventory(conn, |inv| {
                            let left = inv.add_item(id, count);
                            if left > 0 {
                                s.bottles[idx] = Some((id, left, B::default_potion()));
                            }
                        });
                    }
                });
                return true;
            }
            packets::CLICK_THROW => {
                ds.with_brew(conn, |s| {
                    if let Some(slot) = s.bottles.get_mut(idx) {
                        *slot = None;
                    }
                });
                return true;
            }
            _ => return true,
        }
    }
    // 试剂槽 3 / 燃料槽 4。
    if click.slot == B::REAGENT_SLOT || click.slot == B::FUEL_SLOT {
        let is_fuel = click.slot == B::FUEL_SLOT;
        match click.click_type {
            packets::CLICK_PICKUP => {
                ds.with_brew(conn, |s| {
                    ds.with_inventory(conn, |inv| {
                        let mut cursor = inv.cursor();
                        let slot = if is_fuel { &mut s.fuel } else { &mut s.reagent };
                        if is_fuel {
                            pickup_plain(slot, &mut cursor, click.button, fuel_accepts);
                        } else {
                            pickup_plain(slot, &mut cursor, click.button, |_| true);
                        }
                        inv.set_cursor(cursor);
                    });
                });
                return true;
            }
            packets::CLICK_QUICK_MOVE => {
                ds.with_brew(conn, |s| {
                    let slot = if is_fuel { &mut s.fuel } else { &mut s.reagent };
                    if let Some((id, count)) = slot.take() {
                        ds.with_inventory(conn, |inv| {
                            let left = inv.add_item(id, count);
                            if left > 0 {
                                *slot = Some((id, left));
                            }
                        });
                    }
                });
                return true;
            }
            packets::CLICK_THROW => {
                ds.with_brew(conn, |s| {
                    if is_fuel {
                        s.fuel = None;
                    } else {
                        s.reagent = None;
                    }
                });
                return true;
            }
            _ => return true,
        }
    }
    // 背包区 5..=40：SHIFT 按瓶/燃料/试剂归属进料。
    if let Some(p) = inv_slot(click.slot) {
        if click.click_type == packets::CLICK_QUICK_MOVE {
            let moved = ds.with_inventory(conn, |inv| inv.get(p as usize)).flatten();
            if let Some((id, count)) = moved {
                let placed = ds.with_brew(conn, |s| {
                    if B::is_bottle_item(id) {
                        if let Some(b) = s.bottles.iter_mut().find(|b| b.is_none()) {
                            *b = Some((id, count, B::default_potion()));
                            return true;
                        }
                        return false;
                    }
                    if fuel_accepts(id) {
                        if s.fuel.is_none() {
                            s.fuel = Some((id, count));
                            return true;
                        }
                        return false;
                    }
                    if s.reagent.is_none() {
                        s.reagent = Some((id, count));
                        return true;
                    }
                    false
                });
                if placed == Some(true) {
                    ds.with_inventory(conn, |inv| {
                        inv.set_slot(p as usize, None);
                    });
                    return true;
                }
            }
            ds.with_inventory(conn, |inv| {
                inv.apply_click(p, click.button, click.click_type);
            });
            return true;
        }
        ds.with_inventory(conn, |inv| {
            inv.apply_click(p, click.button, click.click_type);
        });
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn state() -> DropState {
        DropState::new(PathBuf::from(std::env::temp_dir().join(format!("mc-brew-ut-{}", std::process::id()))), 777)
    }

    #[test]
    fn window_slot_mapping_matches_brewing_menu() {
        assert_eq!(B::WINDOW_ID, 7);
        assert_eq!((B::BOTTLE_BEGIN, B::BOTTLE_END, B::REAGENT_SLOT, B::FUEL_SLOT), (0, 2, 3, 4));
        assert_eq!(inv_slot(5), Some(9));
        assert_eq!(inv_slot(40), Some(44));
        assert_eq!(inv_slot(4), None);
    }

    #[test]
    fn feed_bottles_reagent_fuel_and_brew_one_round() {
        let ds = state();
        let conn = 11u64;
        ds.load_inventory(conn, "BrewUT");
        assert!(open_brewing_gui(&ds, conn, 0, 64, 0, packets::BREWING_STAND_MENU_TYPE_ID).is_some());
        let potion = mc_world::drops::ITEM_POTION;
        let wart = mc_world::drops::ITEM_NETHER_WART;
        let blaze = mc_world::drops::ITEM_BLAZE_POWDER;
        ds.with_inventory(conn, |inv| {
            inv.set_slot(9, Some((potion, 2)));
            inv.set_slot(10, Some((wart, 3)));
            inv.set_slot(11, Some((blaze, 1)));
        });
        let click = |slot, button, ty| packets::ContainerClick {
            container_id: B::WINDOW_ID, state_id: 0, slot, button, click_type: ty,
        };
        // 背包 SHIFT：瓶->0/1，疣->试剂，粉->燃料。
        assert!(apply_click(&ds, conn, &click(5, 0, packets::CLICK_QUICK_MOVE)));
        assert!(apply_click(&ds, conn, &click(6, 0, packets::CLICK_QUICK_MOVE)));
        assert!(apply_click(&ds, conn, &click(7, 0, packets::CLICK_QUICK_MOVE)));
        let s = ds.brew_session(conn).unwrap();
        assert!(s.bottles[0].is_some() && s.reagent == Some((wart, 3)) && s.fuel == Some((blaze, 1)));
        // 推进 400 ticks：一轮酿造完成（试剂-1，燃料粉耗 1 格 20 用量-1，瓶变 awkward）。
        for _ in 0..B::BREW_TICKS {
            ds.tick_brewing();
        }
        let s = ds.brew_session(conn).unwrap();
        assert_eq!(s.reagent, Some((wart, 2)), "reagent -1");
        assert_eq!(s.fuel_uses, B::FUEL_USES_PER_POWDER - 1, "1 powder -> 20 uses, 1 spent");
        assert!(s.fuel.is_none(), "powder stack consumed");
        let awkward = B::potion_index("minecraft:awkward").unwrap();
        assert_eq!(s.bottles[0].map(|(_, _, p)| p), Some(awkward), "water+nether_wart=awkward");
        let _ = std::fs::remove_dir_all(ds.save_dir());
    }
}
