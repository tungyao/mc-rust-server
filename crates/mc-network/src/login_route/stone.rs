//! stone: P67 切石机窗口 2 的服务端权威 ClickContainer 处理。
//!
//! jar 真值（26.3 反编译）：`MenuType.STONECUTTER=24`，`INPUT_SLOT=0/RESULT_SLOT=1`，
//! 之后接标准背包 36 槽（窗口 2..=37）；配方选择经 `clickMenuButton` 即 C2S
//! container_button_click(0x11)，button = 配方下标。
//! 行为：输入格放料 -> 候选=results_for(input)；选中下标夹紧；拿结果扣 1 输入。

use crate::broadcast::QueuedPacket;
use crate::drop_state::DropState;
use mc_protocol::packets;
use mc_world::stonecutting;

/// 切石机界面标题（纯文本，OpenScreen 无名 StringTag 口径与工作台一致）。
pub const STONE_GUI_TITLE: &str = "Stonecutter";

/// 窗口槽 -> 玩家背包槽（2..=28 主包 9..=35；29..=37 快捷栏 36..=44，即 win+7）。
pub(crate) fn inv_slot(window_slot: i16) -> Option<i16> {
    match window_slot {
        2..=37 => Some(window_slot + 7),
        _ => None,
    }
}

fn selected_result(input: Option<(i32, i32)>, selected: usize) -> Option<(i32, i32)> {
    let (id, _) = input?;
    let list = stonecutting::results_for(id);
    list.get(selected.min(list.len().saturating_sub(1)))
        .copied()
        .filter(|_| !list.is_empty())
}

/// 组切石机全量同步包（0x12）：槽 0 输入、槽 1 当前选中产物、2..=37 背包镜像。
pub fn build_stone_content_body(ds: &DropState, conn: u64) -> Option<Vec<u8>> {
    let session = ds.stone_session(conn)?;
    let (slots, carried, state) = ds.with_inventory(conn, |inv| {
        (inv.to_protocol_slots(), inv.cursor_slot(), inv.next_state())
    })?;
    let mut window_slots = vec![packets::Slot::empty(); 38];
    window_slots[stonecutting::INPUT_SLOT as usize] = match session.input {
        Some((id, count)) => packets::Slot {
            components: Vec::new(),
            removed: Vec::new(),
            item_id: id,
            count,
            potion: None,
        },
        None => packets::Slot::empty(),
    };
    window_slots[stonecutting::RESULT_SLOT as usize] =
        match selected_result(session.input, session.selected) {
            Some((id, count)) => packets::Slot {
                components: Vec::new(),
                removed: Vec::new(),
                item_id: id,
                count,
                potion: None,
            },
            None => packets::Slot::empty(),
        };
    for w in stonecutting::INV_BEGIN..=stonecutting::INV_END {
        if let Some(p) = inv_slot(w) {
            window_slots[w as usize] = slots[p as usize].clone();
        }
    }
    let mut body = Vec::new();
    packets::SetContainerContent {
        window_id: stonecutting::WINDOW_ID,
        state_id: state,
        slots: window_slots,
        carried,
    }
    .encode_body(&mut body);
    Some(body)
}

/// Open Screen 0x3c 包体（menu=24）。
pub fn build_open_screen_body(menu_id: i32) -> Vec<u8> {
    let mut body = Vec::new();
    packets::OpenScreen {
        window_id: stonecutting::WINDOW_ID,
        menu_type: menu_id,
        title: STONE_GUI_TITLE.into(),
    }
    .encode_body(&mut body);
    body
}

/// 打开切石机 GUI：登记会话 -> `Open Screen(0x3c)` + `Content(0x12)`。
pub fn open_stone_gui(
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
    ds.open_stone(conn, x, y, z);
    let content = build_stone_content_body(ds, conn)?;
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

/// 配方选择（C2S 0x11）：button = 候选下标，越界夹紧；无输入时 no-op。
pub fn apply_button(ds: &DropState, conn: u64, button: i32) -> bool {
    if button < 0 {
        return false;
    }
    ds.with_stone(conn, |s| {
        let n = s
            .input
            .map(|(id, _)| stonecutting::results_for(id).len())
            .unwrap_or(0);
        if n == 0 {
            return false;
        }
        s.selected = (button as usize).min(n - 1);
        true
    })
    .unwrap_or(false)
}

/// 切石机点击（C2S 0x12，窗口 2）。返回 true=已处理。
pub fn apply_click(ds: &DropState, conn: u64, click: &packets::ContainerClick) -> bool {
    if click.container_id != stonecutting::WINDOW_ID {
        return false;
    }
    // 结果槽：只能拿走（PICKUP/QUICK_MOVE），不能手放。
    if click.slot == stonecutting::RESULT_SLOT {
        match click.click_type {
            packets::CLICK_PICKUP => {
                let took = ds.with_stone(conn, |s| {
                    let (out_id, out_count) = selected_result(s.input, s.selected)?;
                    let (in_id, in_count) = s.input?;
                    if in_count < 1 {
                        return None;
                    }
                    s.input = if in_count > 1 {
                        Some((in_id, in_count - 1))
                    } else {
                        None
                    };
                    if stonecutting::results_for(s.input.map(|(id, _)| id).unwrap_or(-1)).is_empty()
                    {
                        s.selected = 0;
                    }
                    Some((out_id, out_count))
                });
                let Some(Some((out_id, out_count))) = took else {
                    return true;
                };
                // 左键整份进光标/背包，右键 1 个（vanilla 口径简化：结果不可堆叠拆分问题不大）。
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
                let took = ds.with_stone(conn, |s| {
                    let (out_id, out_count) = selected_result(s.input, s.selected)?;
                    let (in_id, in_count) = s.input?;
                    if in_count < 1 {
                        return None;
                    }
                    s.input = if in_count > 1 {
                        Some((in_id, in_count - 1))
                    } else {
                        None
                    };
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
    // 输入槽。
    if click.slot == stonecutting::INPUT_SLOT {
        match click.click_type {
            packets::CLICK_PICKUP => {
                ds.with_stone(conn, |s| {
                    ds.with_inventory(conn, |inv| {
                        let mut cursor = inv.cursor();
                        let mut input = s.input;
                        // 与工作台合成格同语义：左键整栈交换，右键放 1/拿半。
                        if click.button == 0 {
                            std::mem::swap(&mut input, &mut cursor);
                        } else if let Some((cid, cc)) = cursor {
                            match input {
                                None => {
                                    input = Some((cid, 1));
                                    cursor = if cc > 1 { Some((cid, cc - 1)) } else { None };
                                }
                                Some((iid, ic)) if iid == cid => {
                                    input = Some((iid, ic + 1));
                                    cursor = if cc > 1 { Some((cid, cc - 1)) } else { None };
                                }
                                _ => {}
                            }
                        } else if let Some((iid, ic)) = input {
                            let take = (ic + 1) / 2;
                            cursor = Some((iid, take));
                            input = if ic > take {
                                Some((iid, ic - take))
                            } else {
                                None
                            };
                        }
                        // 输入变化 -> 选择夹紧。
                        if input.map(|(id, _)| id) != s.input.map(|(id, _)| id) {
                            s.selected = 0;
                        }
                        s.input = input;
                        inv.set_cursor(cursor);
                    });
                });
                return true;
            }
            packets::CLICK_QUICK_MOVE => {
                // 输入格 SHIFT -> 退回背包；背包 SHIFT（下面分支处理进料）。
                ds.with_stone(conn, |s| {
                    if let Some((id, count)) = s.input.take() {
                        ds.with_inventory(conn, |inv| {
                            let left = inv.add_item(id, count);
                            if left > 0 {
                                s.input = Some((id, left));
                            } else {
                                s.selected = 0;
                            }
                        });
                    }
                });
                return true;
            }
            packets::CLICK_THROW => {
                // 输入格扔：整格丢弃（与工作台合成格 THROW 一致，掉落由调用方刷出）。
                ds.with_stone(conn, |s| {
                    s.input = None;
                    s.selected = 0;
                });
                return true;
            }
            _ => return true,
        }
    }
    // 背包区 2..=37。
    if let Some(p) = inv_slot(click.slot) {
        match click.click_type {
            packets::CLICK_QUICK_MOVE => {
                // 背包 SHIFT：切石原料优先进输入格（空且可切），否则走普通背包内整理。
                let moved = ds.with_inventory(conn, |inv| inv.get(p as usize)).flatten();
                if let Some((id, count)) = moved {
                    if !stonecutting::results_for(id).is_empty() {
                        let placed = ds.with_stone(conn, |s| {
                            if s.input.is_none() {
                                s.input = Some((id, count));
                                s.selected = 0;
                                true
                            } else {
                                false
                            }
                        });
                        if placed == Some(true) {
                            ds.with_inventory(conn, |inv| {
                                inv.set_slot(p as usize, None);
                            });
                            return true;
                        }
                    }
                }
                ds.with_inventory(conn, |inv| {
                    inv.apply_click(p, click.button, click.click_type);
                });
                return true;
            }
            _ => {
                ds.with_inventory(conn, |inv| {
                    inv.apply_click(p, click.button, click.click_type);
                });
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn state() -> DropState {
        DropState::new(
            PathBuf::from(std::env::temp_dir().join(format!("mc-stone-ut-{}", std::process::id()))),
            777,
        )
    }

    #[test]
    fn window_slot_mapping_matches_stonecutter_menu() {
        assert_eq!(stonecutting::WINDOW_ID, 2);
        assert_eq!(stonecutting::INPUT_SLOT, 0);
        assert_eq!(stonecutting::RESULT_SLOT, 1);
        assert_eq!(inv_slot(2), Some(9));
        assert_eq!(inv_slot(28), Some(35));
        assert_eq!(inv_slot(29), Some(36));
        assert_eq!(inv_slot(37), Some(44));
        assert_eq!(inv_slot(1), None);
    }

    #[test]
    fn take_result_consumes_one_input() {
        let ds = state();
        let conn = 7u64;
        ds.load_inventory(conn, "StoneUT");
        assert!(open_stone_gui(&ds, conn, 0, 64, 0, packets::STONECUTTER_MENU_TYPE_ID).is_some());
        let stone = mc_world::drops::ITEM_STONE;
        let outs = stonecutting::results_for(stone);
        assert!(!outs.is_empty(), "stone must be stonecuttable");
        let (slab, slab_n) = outs[0];
        ds.with_inventory(conn, |inv| {
            inv.set_slot(9, Some((stone, 3)));
        });
        // 背包 SHIFT 进料。
        let click = packets::ContainerClick {
            container_id: 2,
            state_id: 1,
            slot: 2,
            button: 0,
            click_type: packets::CLICK_QUICK_MOVE,
        };
        assert!(apply_click(&ds, conn, &click));
        assert_eq!(ds.stone_session(conn).unwrap().input, Some((stone, 3)));
        // 选第 0 个候选，拿结果。
        assert!(apply_button(&ds, conn, 0));
        let take = packets::ContainerClick {
            container_id: 2,
            state_id: 2,
            slot: 1,
            button: 0,
            click_type: packets::CLICK_PICKUP,
        };
        assert!(apply_click(&ds, conn, &take));
        assert_eq!(ds.stone_session(conn).unwrap().input, Some((stone, 2)));
        let cursor = ds.with_inventory(conn, |inv| inv.cursor()).flatten();
        assert!(
            cursor.map(|(id, _)| id) == Some(slab) && cursor.unwrap().1 >= 1,
            "cursor={cursor:?} want slab {slab}x{slab_n}"
        );
    }
}
