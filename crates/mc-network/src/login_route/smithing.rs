//! smithing: P69 锻造台窗口 8 的服务端权威 ClickContainer 处理。
//!
//! jar 真值（26.3 反编译）：`MenuType.SMITHING=21`，`SmithingMenu`
//! TEMPLATE_SLOT=0/BASE_SLOT=1/ADDITIONAL_SLOT=2/RESULT_SLOT=3，
//! 之后接标准背包 36 槽（窗口 4..=39）。无配方选择按钮（C2S 0x11 不用），
//! 结果由三槽输入直接算出；取货时三槽各扣 1（`ItemCombinerMenu.onTake`
//! 收缩三格输入口径，见 HANDOFF §5.58）。
//! 行为：三格放料 -> 结果=smithing_result；选中无歧义（两表 template 无交集）。

use crate::broadcast::QueuedPacket;
use crate::drop_state::DropState;
use mc_protocol::packets;
use mc_world::smithing;

/// 锻造台界面标题（纯文本，OpenScreen 无名 StringTag 口径与工作台一致）。
pub const SMITHING_GUI_TITLE: &str = "Smithing Table";

/// 窗口槽 -> 玩家背包槽（4..=39 主包 9..=35；快捷栏 36..44，即 win+5）。
pub(crate) fn inv_slot(window_slot: i16) -> Option<i16> {
    match window_slot {
        4..=39 => Some(window_slot + 5),
        _ => None,
    }
}

fn current_result(
    template: Option<(i32, i32)>,
    base: Option<(i32, i32)>,
    addition: Option<(i32, i32)>,
) -> Option<(i32, i32)> {
    let (t, _) = template?;
    let (b, _) = base?;
    let (a, _) = addition?;
    smithing::smithing_result(t, b, a)
}

/// 组锻造台全量同步包（0x12）：槽 0/1/2 三输入、槽 3 当前产物、4..=39 背包镜像。
pub fn build_smithing_content_body(ds: &DropState, conn: u64) -> Option<Vec<u8>> {
    let session = ds.smith_session(conn)?;
    let (slots, carried, state) = ds.with_inventory(conn, |inv| {
        (inv.to_protocol_slots(), inv.cursor_slot(), inv.next_state())
    })?;
    let mut window_slots = vec![packets::Slot::empty(); 40];
    for (i, opt) in [session.template, session.base, session.addition]
        .into_iter()
        .enumerate()
    {
        window_slots[i] = match opt {
            Some((id, count)) => packets::Slot {
                components: Vec::new(),
                removed: Vec::new(),
                item_id: id,
                count,
                potion: None,
            },
            None => packets::Slot::empty(),
        };
    }
    window_slots[smithing::RESULT_SLOT as usize] =
        match current_result(session.template, session.base, session.addition) {
            Some((id, count)) => packets::Slot {
                components: Vec::new(),
                removed: Vec::new(),
                item_id: id,
                count,
                potion: None,
            },
            None => packets::Slot::empty(),
        };
    for w in smithing::INV_BEGIN..=smithing::INV_END {
        if let Some(p) = inv_slot(w) {
            window_slots[w as usize] = slots[p as usize].clone();
        }
    }
    let mut body = Vec::new();
    packets::SetContainerContent {
        window_id: smithing::WINDOW_ID,
        state_id: state,
        slots: window_slots,
        carried,
    }
    .encode_body(&mut body);
    Some(body)
}

/// Open Screen 0x3c 包体（menu=21）。
pub fn build_open_screen_body(menu_id: i32) -> Vec<u8> {
    let mut body = Vec::new();
    packets::OpenScreen {
        window_id: smithing::WINDOW_ID,
        menu_type: menu_id,
        title: SMITHING_GUI_TITLE.into(),
    }
    .encode_body(&mut body);
    body
}

/// 打开锻造台 GUI：登记会话 -> `Open Screen(0x3c)` + `Content(0x12)`。
pub fn open_smithing_gui(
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
    ds.open_smith(conn, x, y, z);
    let content = build_smithing_content_body(ds, conn)?;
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

/// 输入槽 PICKUP 通语义（左键整栈交换，右键放 1/拿半），与切石机输入槽一致。
fn pickup_slot(slot: &mut Option<(i32, i32)>, cursor: &mut Option<(i32, i32)>, button: i8) {
    if button == 0 {
        std::mem::swap(slot, cursor);
    } else if let Some((cid, cc)) = *cursor {
        match *slot {
            None => {
                *slot = Some((cid, 1));
                *cursor = if cc > 1 { Some((cid, cc - 1)) } else { None };
            }
            Some((iid, ic)) if iid == cid => {
                *slot = Some((iid, ic + 1));
                *cursor = if cc > 1 { Some((cid, cc - 1)) } else { None };
            }
            _ => {}
        }
    } else if let Some((iid, ic)) = *slot {
        let take = (ic + 1) / 2;
        *cursor = Some((iid, take));
        *slot = if ic > take {
            Some((iid, ic - take))
        } else {
            None
        };
    }
}

/// 锻造台点击（C2S 0x12，窗口 8）。返回 true=已处理。
pub fn apply_click(ds: &DropState, conn: u64, click: &packets::ContainerClick) -> bool {
    if click.container_id != smithing::WINDOW_ID {
        return false;
    }
    // 结果槽：只能拿走（PICKUP/QUICK_MOVE），不能手放；拿走时三输入各扣 1。
    if click.slot == smithing::RESULT_SLOT {
        match click.click_type {
            packets::CLICK_PICKUP => {
                let took = ds.with_smith(conn, |s| {
                    let (out_id, out_count) = current_result(s.template, s.base, s.addition)?;
                    for slot in [&mut s.template, &mut s.base, &mut s.addition] {
                        match slot {
                            Some((_, c)) if *c > 1 => *c -= 1,
                            Some(_) => *slot = None,
                            None => return None,
                        }
                    }
                    Some((out_id, out_count))
                });
                let Some(Some((out_id, out_count))) = took else {
                    return true;
                };
                if click.button == 1 {
                    ds.with_inventory(conn, |inv| {
                        let one = (out_id, 1);
                        if inv.cursor().is_none() {
                            inv.set_cursor(Some(one));
                            if out_count > 1 {
                                let _ = inv.add_item(out_id, out_count - 1);
                            }
                        } else {
                            let _ = inv.add_item(out_id, out_count);
                        }
                    });
                } else {
                    ds.with_inventory(conn, |inv| {
                        if inv.cursor().is_none() {
                            inv.set_cursor(Some((out_id, out_count)));
                        } else {
                            let _ = inv.add_item(out_id, out_count);
                        }
                    });
                }
                return true;
            }
            packets::CLICK_QUICK_MOVE => {
                let took = ds.with_smith(conn, |s| {
                    let (out_id, out_count) = current_result(s.template, s.base, s.addition)?;
                    for slot in [&mut s.template, &mut s.base, &mut s.addition] {
                        match slot {
                            Some((_, c)) if *c > 1 => *c -= 1,
                            Some(_) => *slot = None,
                            None => return None,
                        }
                    }
                    Some((out_id, out_count))
                });
                if let Some(Some((out_id, out_count))) = took {
                    ds.with_inventory(conn, |inv| {
                        let _ = inv.add_item(out_id, out_count);
                    });
                }
                return true;
            }
            _ => return true, // THROW/CLONE 等：结果槽永远 no-op。
        }
    }
    // 输入槽 0/1/2。
    if matches!(click.slot, 0..=2) {
        match click.click_type {
            packets::CLICK_PICKUP => {
                ds.with_smith(conn, |s| {
                    ds.with_inventory(conn, |inv| {
                        let mut cursor = inv.cursor();
                        let slot = match click.slot {
                            0 => &mut s.template,
                            1 => &mut s.base,
                            _ => &mut s.addition,
                        };
                        pickup_slot(slot, &mut cursor, click.button);
                        inv.set_cursor(cursor);
                    });
                });
                return true;
            }
            packets::CLICK_QUICK_MOVE => {
                ds.with_smith(conn, |s| {
                    let slot = match click.slot {
                        0 => &mut s.template,
                        1 => &mut s.base,
                        _ => &mut s.addition,
                    };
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
                ds.with_smith(conn, |s| {
                    let slot = match click.slot {
                        0 => &mut s.template,
                        1 => &mut s.base,
                        _ => &mut s.addition,
                    };
                    *slot = None;
                });
                return true;
            }
            _ => return true,
        }
    }
    // 背包区 4..=39：SHIFT 按 template/base/addition 归属进料。
    if let Some(p) = inv_slot(click.slot) {
        if click.click_type == packets::CLICK_QUICK_MOVE {
            let moved = ds.with_inventory(conn, |inv| inv.get(p as usize)).flatten();
            if let Some((id, count)) = moved {
                let placed = ds.with_smith(conn, |s| {
                    if s.template.is_none() && smithing::is_template(id) {
                        s.template = Some((id, count));
                        return true;
                    }
                    if s.base.is_none() && smithing::accepts_base(id) {
                        s.base = Some((id, count));
                        return true;
                    }
                    if s.addition.is_none() && smithing::accepts_addition(id) {
                        s.addition = Some((id, count));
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
        DropState::new(
            PathBuf::from(std::env::temp_dir().join(format!("mc-smith-ut-{}", std::process::id()))),
            777,
        )
    }

    #[test]
    fn window_slot_mapping_matches_smithing_menu() {
        assert_eq!(smithing::WINDOW_ID, 8);
        assert_eq!(
            (
                smithing::TEMPLATE_SLOT,
                smithing::BASE_SLOT,
                smithing::ADDITION_SLOT,
                smithing::RESULT_SLOT
            ),
            (0, 1, 2, 3)
        );
        assert_eq!(inv_slot(4), Some(9));
        assert_eq!(inv_slot(39), Some(44));
        assert_eq!(inv_slot(3), None);
    }

    #[test]
    fn take_result_consumes_all_three_inputs() {
        let ds = state();
        let conn = 9u64;
        ds.load_inventory(conn, "SmithUT");
        assert!(open_smithing_gui(&ds, conn, 0, 64, 0, packets::SMITHING_MENU_TYPE_ID).is_some());
        let tpl =
            mc_registry::item_id("minecraft:netherite_upgrade_smithing_template").unwrap() as i32;
        let axe = mc_registry::item_id("minecraft:diamond_axe").unwrap() as i32;
        let ingot = mc_registry::item_id("minecraft:netherite_ingot").unwrap() as i32;
        let naxe = mc_registry::item_id("minecraft:netherite_axe").unwrap() as i32;
        ds.with_inventory(conn, |inv| {
            inv.set_slot(9, Some((tpl, 2)));
            inv.set_slot(10, Some((axe, 3)));
            inv.set_slot(11, Some((ingot, 4)));
        });
        let click = |slot, button, ty| packets::ContainerClick {
            container_id: smithing::WINDOW_ID,
            state_id: 0,
            slot,
            button,
            click_type: ty,
        };
        // 背包 SHIFT 依次进 template/base/addition。
        assert!(apply_click(
            &ds,
            conn,
            &click(4, 0, packets::CLICK_QUICK_MOVE)
        ));
        assert!(apply_click(
            &ds,
            conn,
            &click(5, 0, packets::CLICK_QUICK_MOVE)
        ));
        assert!(apply_click(
            &ds,
            conn,
            &click(6, 0, packets::CLICK_QUICK_MOVE)
        ));
        let s = ds.smith_session(conn).unwrap();
        assert_eq!(s.template, Some((tpl, 2)));
        assert_eq!(s.base, Some((axe, 3)));
        assert_eq!(s.addition, Some((ingot, 4)));
        // 拿结果：三输入各扣 1，光标拿下界合金斧。
        assert!(apply_click(&ds, conn, &click(3, 0, packets::CLICK_PICKUP)));
        let s = ds.smith_session(conn).unwrap();
        assert_eq!(
            (s.template, s.base, s.addition),
            (Some((tpl, 1)), Some((axe, 2)), Some((ingot, 3)))
        );
        let cursor = ds.with_inventory(conn, |inv| inv.cursor()).flatten();
        assert_eq!(cursor, Some((naxe, 1)));
        let _ = std::fs::remove_dir_all(ds.save_dir());
    }
}
