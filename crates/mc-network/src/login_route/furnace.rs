//! furnace: P68 炉子/高炉/烟熏炉窗口 3/4/5 的服务端权威 ClickContainer 处理 + 营火右键放/取。
//!
//! jar 真值（26.3 反编译）：`AbstractFurnaceMenu` INPUT=0/FUEL=1/RESULT=2，
//! 之后接标准背包 36 槽（窗口 3..=38）；`AbstractFurnaceBlockEntity$1`
//! ContainerData 下标 0=litTime/1=litTotal/2=progress/3=total（S2C 0x13 差量同步）。
//! MenuType 真值见 P67（furnace=14、blast=10、smoker=22）；进度由全服唯一 ticker
//! 推进（`DropState::tick_furnaces`），连接侧只做点击与取餐经验发放（0x69 复用）。
//! 营火原版无 GUI：右键放料/空手取餐，不开窗（见 `interact_campfire`）。

use crate::broadcast::QueuedPacket;
use crate::drop_state::{CampfireSession, DropState, FurnaceSession};
use mc_protocol::packets;
use mc_world::furnace as F;

/// 炉子界面标题（纯文本，OpenScreen 无名 StringTag 口径与工作台/切石机一致）。
pub fn gui_title(kind: F::FurnaceKind) -> &'static str {
    match kind {
        F::FurnaceKind::Furnace => "Furnace",
        F::FurnaceKind::Blast => "Blast Furnace",
        F::FurnaceKind::Smoker => "Smoker",
    }
}

/// 窗口槽 -> 玩家背包槽（3..=38 主包 9..=35；快捷栏 36..=44，即 win+6）。
pub(crate) fn inv_slot(window_slot: i16) -> Option<i16> {
    match window_slot {
        F::INV_BEGIN..=F::INV_END => Some(window_slot + 6),
        _ => None,
    }
}

/// 输入变化后重算烧制总量并清进度（输入 id 不变只增减数量时保留进度）。
fn sync_total(s: &mut FurnaceSession, prev_input: Option<i32>) {
    let cur = s.input.map(|(id, _)| id);
    if cur != prev_input {
        s.progress = 0;
    }
    s.total = F::effective_time(
        s.kind,
        s.input
            .and_then(|(id, _)| F::recipe_for(s.kind, id))
            .map(|r| r.time)
            .unwrap_or(200),
    );
}

/// 组炉子全量同步包（0x12）：槽 0 输入、1 燃料、2 结果、3..=38 背包镜像。
pub fn build_furnace_content_body(ds: &DropState, conn: u64) -> Option<Vec<u8>> {
    let session = ds.furnace_session(conn)?;
    let (window, _) = F::window_menu(session.kind);
    let (slots, carried, state) = ds.with_inventory(conn, |inv| {
        (inv.to_protocol_slots(), inv.cursor_slot(), inv.next_state())
    })?;
    let mut window_slots = vec![packets::Slot::empty(); 39];
    window_slots[F::INPUT_SLOT as usize] = match session.input {
        Some((id, count)) => packets::Slot {
            components: Vec::new(),
            removed: Vec::new(),
            item_id: id,
            count,
            potion: None,
        },
        None => packets::Slot::empty(),
    };
    window_slots[F::FUEL_SLOT as usize] = match session.fuel {
        Some((id, count)) => packets::Slot {
            components: Vec::new(),
            removed: Vec::new(),
            item_id: id,
            count,
            potion: None,
        },
        None => packets::Slot::empty(),
    };
    window_slots[F::RESULT_SLOT as usize] = match session.result {
        Some((id, count)) => packets::Slot {
            components: Vec::new(),
            removed: Vec::new(),
            item_id: id,
            count,
            potion: None,
        },
        None => packets::Slot::empty(),
    };
    for w in F::INV_BEGIN..=F::INV_END {
        if let Some(p) = inv_slot(w) {
            window_slots[w as usize] = slots[p as usize].clone();
        }
    }
    let mut body = Vec::new();
    packets::SetContainerContent {
        window_id: window,
        state_id: state,
        slots: window_slots,
        carried,
    }
    .encode_body(&mut body);
    Some(body)
}

/// Open Screen 0x3c 包体（menu 按炉种）。
pub fn build_open_screen_body(kind: F::FurnaceKind) -> Vec<u8> {
    let (window, menu) = F::window_menu(kind);
    let mut body = Vec::new();
    packets::OpenScreen {
        window_id: window,
        menu_type: menu,
        title: gui_title(kind).into(),
    }
    .encode_body(&mut body);
    body
}

/// 打开炉子 GUI：登记会话 -> `Open Screen(0x3c)` + `Content(0x12)`。
pub fn open_furnace_gui(
    ds: &DropState,
    conn: u64,
    x: i32,
    y: i32,
    z: i32,
    kind: F::FurnaceKind,
) -> Option<[QueuedPacket; 2]> {
    if ds.with_inventory(conn, |_| ()).is_none() {
        return None;
    }
    ds.open_furnace(conn, x, y, z, kind);
    let content = build_furnace_content_body(ds, conn)?;
    Some([
        QueuedPacket {
            id: packets::PLAY_OPEN_SCREEN_S2C_ID,
            body: build_open_screen_body(kind),
        },
        QueuedPacket {
            id: packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID,
            body: content,
        },
    ])
}

/// 炉子点击（C2S 0x12，窗口 3/4/5）。返回（已处理，待发经验值）。
/// 经验在取餐时按 `xp_due.floor()` 一次发放（0x69 由调用方直写，复用 P31 通道）。
pub fn apply_click(ds: &DropState, conn: u64, click: &packets::ContainerClick) -> (bool, i32) {
    let session = ds.furnace_session(conn);
    let Some(session) = session else {
        return (false, 0);
    };
    let (window, _) = F::window_menu(session.kind);
    if click.container_id != window {
        return (false, 0);
    }
    // 结果槽：只能拿走（PICKUP/QUICK_MOVE），不能手放；拿走即发经验。
    if click.slot == F::RESULT_SLOT {
        match click.click_type {
            packets::CLICK_PICKUP => {
                let took = ds.with_furnace(conn, |s| {
                    let (oid, oc) = s.result?;
                    s.result = None;
                    let xp = s.xp_due.floor() as i32;
                    s.xp_due -= xp as f32;
                    Some((oid, oc, xp))
                });
                let Some(Some((oid, oc, xp))) = took else {
                    return (true, 0);
                };
                if xp > 0 {
                    ds.with_inventory(conn, |inv| {
                        inv.add_experience(xp);
                    });
                }
                if click.button == 1 {
                    // 右键拿 1，剩下进包（stone 口径）。
                    ds.with_inventory(conn, |inv| {
                        if inv.cursor().is_none() {
                            inv.set_cursor(Some((oid, 1)));
                            if oc > 1 {
                                let _ = inv.add_item(oid, oc - 1);
                            }
                        } else {
                            restore_result(ds, conn, oid, inv.add_item(oid, oc));
                        }
                    });
                } else {
                    ds.with_inventory(conn, |inv| {
                        if inv.cursor().is_none() {
                            inv.set_cursor(Some((oid, oc)));
                        } else {
                            restore_result(ds, conn, oid, inv.add_item(oid, oc));
                        }
                    });
                }
                return (true, xp);
            }
            packets::CLICK_QUICK_MOVE => {
                let took = ds.with_furnace(conn, |s| {
                    let (oid, oc) = s.result?;
                    s.result = None;
                    let xp = s.xp_due.floor() as i32;
                    s.xp_due -= xp as f32;
                    Some((oid, oc, xp))
                });
                if let Some(Some((oid, oc, xp))) = took {
                    ds.with_inventory(conn, |inv| {
                        if xp > 0 {
                            inv.add_experience(xp);
                        }
                        restore_result(ds, conn, oid, inv.add_item(oid, oc));
                    });
                    return (true, xp);
                }
                return (true, 0);
            }
            _ => return (true, 0), // THROW/CLONE 等：结果槽永远 no-op（stone 一致）。
        }
    }
    // 输入槽。
    if click.slot == F::INPUT_SLOT {
        match click.click_type {
            packets::CLICK_PICKUP => {
                ds.with_furnace(conn, |s| {
                    ds.with_inventory(conn, |inv| {
                        let prev = s.input.map(|(id, _)| id);
                        let mut cursor = inv.cursor();
                        let mut input = s.input;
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
                        s.input = input;
                        inv.set_cursor(cursor);
                        sync_total(s, prev);
                    });
                });
                return (true, 0);
            }
            packets::CLICK_QUICK_MOVE => {
                // 输入格 SHIFT -> 退回背包。
                ds.with_furnace(conn, |s| {
                    let prev = s.input.map(|(id, _)| id);
                    if let Some((id, count)) = s.input.take() {
                        ds.with_inventory(conn, |inv| {
                            let left = inv.add_item(id, count);
                            if left > 0 {
                                s.input = Some((id, left));
                            }
                        });
                    }
                    sync_total(s, prev);
                });
                return (true, 0);
            }
            packets::CLICK_THROW => {
                ds.with_furnace(conn, |s| {
                    let prev = s.input.map(|(id, _)| id);
                    s.input = None;
                    sync_total(s, prev);
                });
                return (true, 0);
            }
            _ => return (true, 0),
        }
    }
    // 燃料槽：只收燃料（`fuel_ticks.is_some()`），其它手放 no-op。
    if click.slot == F::FUEL_SLOT {
        match click.click_type {
            packets::CLICK_PICKUP => {
                ds.with_furnace(conn, |s| {
                    ds.with_inventory(conn, |inv| {
                        let mut cursor = inv.cursor();
                        let mut fuel = s.fuel;
                        if click.button == 0 {
                            // 左键：空手拿走；手持燃料才可交换/放入。
                            match cursor {
                                None => {
                                    std::mem::swap(&mut fuel, &mut cursor);
                                }
                                Some((cid, _)) if F::fuel_ticks(cid).is_some() => {
                                    std::mem::swap(&mut fuel, &mut cursor);
                                }
                                _ => {}
                            }
                        } else if let Some((cid, cc)) = cursor {
                            if F::fuel_ticks(cid).is_some() {
                                match fuel {
                                    None => {
                                        fuel = Some((cid, 1));
                                        cursor = if cc > 1 { Some((cid, cc - 1)) } else { None };
                                    }
                                    Some((fid, fc)) if fid == cid => {
                                        fuel = Some((fid, fc + 1));
                                        cursor = if cc > 1 { Some((cid, cc - 1)) } else { None };
                                    }
                                    _ => {}
                                }
                            }
                        } else if let Some((fid, fc)) = fuel {
                            let take = (fc + 1) / 2;
                            cursor = Some((fid, take));
                            fuel = if fc > take {
                                Some((fid, fc - take))
                            } else {
                                None
                            };
                        }
                        s.fuel = fuel;
                        inv.set_cursor(cursor);
                    });
                });
                return (true, 0);
            }
            packets::CLICK_QUICK_MOVE => {
                ds.with_furnace(conn, |s| {
                    if let Some((id, count)) = s.fuel.take() {
                        ds.with_inventory(conn, |inv| {
                            let left = inv.add_item(id, count);
                            if left > 0 {
                                s.fuel = Some((id, left));
                            }
                        });
                    }
                });
                return (true, 0);
            }
            packets::CLICK_THROW => {
                ds.with_furnace(conn, |s| {
                    s.fuel = None;
                });
                return (true, 0);
            }
            _ => return (true, 0),
        }
    }
    // 背包区。
    if let Some(p) = inv_slot(click.slot) {
        match click.click_type {
            packets::CLICK_QUICK_MOVE => {
                // 背包 SHIFT：可烧优先进输入格（空时），燃料其次进燃料格（空时）。
                let moved = ds.with_inventory(conn, |inv| inv.get(p as usize)).flatten();
                if let Some((id, count)) = moved {
                    let kind = ds.furnace_session(conn).map(|s| s.kind);
                    if let Some(kind) = kind {
                        if F::recipe_for(kind, id).is_some() {
                            let placed = ds.with_furnace(conn, |s| {
                                if s.input.is_none() {
                                    let prev = None;
                                    s.input = Some((id, count));
                                    sync_total(s, prev);
                                    true
                                } else {
                                    false
                                }
                            });
                            if placed == Some(true) {
                                ds.with_inventory(conn, |inv| {
                                    inv.set_slot(p as usize, None);
                                });
                                return (true, 0);
                            }
                        }
                        if F::fuel_ticks(id).is_some() {
                            let placed = ds.with_furnace(conn, |s| {
                                if s.fuel.is_none() {
                                    s.fuel = Some((id, count));
                                    true
                                } else {
                                    false
                                }
                            });
                            if placed == Some(true) {
                                ds.with_inventory(conn, |inv| {
                                    inv.set_slot(p as usize, None);
                                });
                                return (true, 0);
                            }
                        }
                    }
                }
                ds.with_inventory(conn, |inv| {
                    inv.apply_click(p, click.button, click.click_type);
                });
                return (true, 0);
            }
            _ => {
                ds.with_inventory(conn, |inv| {
                    inv.apply_click(p, click.button, click.click_type);
                });
                return (true, 0);
            }
        }
    }
    (false, 0)
}

/// 背包满时取餐多余部分退回结果槽（vanilla 口径：拿不走就留下，不消失）。
fn restore_result(ds: &DropState, conn: u64, item: i32, leftover: i32) {
    if leftover > 0 {
        ds.with_furnace(conn, |s| {
            s.result = Some((item, leftover));
        });
    }
}

/// 营火右键结果：放料 / 取餐 / 空取（无物可取，调用方发刷新）/ 无操作（走通用路径）。
pub enum CampAction {
    Placed,
    Took {
        xp: i32,
    },
    /// P70：空手取但格里没东西（被别人先拿走 / 本来就空）：
    /// 调用方回窗口 0 全量做显式刷新，不再落通用放置路径。
    Empty,
    None,
}

/// 右键营火：手持可烤食物 -> 首空格放 1 个（扣手持 1）；空手 -> 取首个成品
/// （无成品则取首个在烤，vanilla 口径有啥拿啥）；营火满/手持不可烤则无操作。
/// 调用方负责成功后发窗口 0 全量（+ 取餐经验 0x69）。
/// P70：共享格按 pos 全服唯一；放/取在同一把锁内原子完成并直写 redb。
pub fn interact_campfire(ds: &DropState, conn: u64, x: i32, y: i32, z: i32) -> CampAction {
    ds.open_campfire(conn, x, y, z);
    let held = ds.with_inventory(conn, |inv| inv.held()).flatten();
    if let Some((hid, _)) = held {
        if F::campfire_recipe_for(hid).is_none() {
            return CampAction::None; // 不可烤：继续走通用放置/ack 路径。
        }
        let placed = ds
            .with_campfire(conn, |s: &mut CampfireSession| {
                if let Some(slot) = s.slots.iter_mut().find(|sl| sl.is_none()) {
                    *slot = Some((hid, 1, 0));
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if placed {
            ds.with_inventory(conn, |inv| {
                inv.consume_held();
            });
            // P70：放料直写（不断线丢失）+ 调用方广播脉冲。
            ds.persist_campfire_pos((x, y, z));
            return CampAction::Placed;
        }
        return CampAction::None;
    }
    // 空手取餐。
    let took = ds
        .with_campfire(conn, |s: &mut CampfireSession| {
            let idx = s
                .slots
                .iter()
                .position(|sl| matches!(sl, Some((_, _, p)) if *p < 0))
                .or_else(|| s.slots.iter().position(|sl| sl.is_some()))?;
            let (id, count, prog) = s.slots[idx].take().unwrap();
            let mut xp = 0;
            if prog < 0 {
                // 成品：按产物找配方累积经验（营火产物唯一，无歧义）。
                if let Some(r) = F::CAMPFIRE.iter().find(|r| r.output == id) {
                    s.xp_due += r.xp;
                    xp = s.xp_due.floor() as i32;
                    s.xp_due -= xp as f32;
                }
            }
            Some((id, count, prog, xp))
        })
        .flatten();
    match took {
        Some((id, count, prog, xp)) => {
            if xp > 0 {
                ds.with_inventory(conn, |inv| {
                    inv.add_experience(xp);
                });
            }
            ds.with_inventory(conn, |inv| {
                if inv.cursor().is_none() {
                    inv.set_cursor(Some((id, count)));
                } else {
                    let left = inv.add_item(id, count);
                    if left > 0 {
                        // 背包满且光标被占：多余退回营火首空格（不消失）。
                        ds.with_campfire(conn, |s: &mut CampfireSession| {
                            if let Some(slot) = s.slots.iter_mut().find(|sl| sl.is_none()) {
                                *slot = Some((id, left, prog));
                            }
                        });
                    }
                }
            });
            // P70：取餐直写（不断线丢失）+ 调用方广播脉冲。
            ds.persist_campfire_pos((x, y, z));
            CampAction::Took { xp }
        }
        // P70：格里没东西（竞态失败 / 本来就空）：显式 Empty，调用方刷新。
        None => CampAction::Empty,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn state() -> DropState {
        DropState::new(
            PathBuf::from(
                std::env::temp_dir().join(format!("mc-furnace-ut-{}", std::process::id())),
            ),
            777,
        )
    }

    fn iron() -> (i32, i32, i32) {
        (
            mc_registry::item_id("minecraft:raw_iron").unwrap() as i32,
            mc_registry::item_id("minecraft:iron_ingot").unwrap() as i32,
            mc_registry::item_id("minecraft:coal").unwrap() as i32,
        )
    }

    #[test]
    fn window_slot_mapping_matches_furnace_menu() {
        assert_eq!(
            (F::WINDOW_FURNACE, F::WINDOW_BLAST, F::WINDOW_SMOKER),
            (3, 4, 5)
        );
        assert_eq!((F::INPUT_SLOT, F::FUEL_SLOT, F::RESULT_SLOT), (0, 1, 2));
        assert_eq!(
            F::window_menu(F::FurnaceKind::Furnace),
            (3, packets::FURNACE_MENU_TYPE_ID)
        );
        assert_eq!(
            F::window_menu(F::FurnaceKind::Blast),
            (4, packets::BLAST_FURNACE_MENU_TYPE_ID)
        );
        assert_eq!(
            F::window_menu(F::FurnaceKind::Smoker),
            (5, packets::SMOKER_MENU_TYPE_ID)
        );
        assert_eq!(packets::FURNACE_MENU_TYPE_ID, 14);
        assert_eq!(packets::BLAST_FURNACE_MENU_TYPE_ID, 10);
        assert_eq!(packets::SMOKER_MENU_TYPE_ID, 22);
        assert_eq!(inv_slot(3), Some(9));
        assert_eq!(inv_slot(38), Some(44));
        assert_eq!(inv_slot(2), None);
    }

    #[test]
    fn cook_cycle_tick_then_take_with_xp() {
        let ds = state();
        let conn = 11u64;
        ds.load_inventory(conn, "FurnaceUT");
        let (raw, ingot, coal) = iron();
        assert!(open_furnace_gui(&ds, conn, 0, 64, 0, F::FurnaceKind::Furnace).is_some());
        ds.with_furnace(conn, |s| {
            s.input = Some((raw, 2));
            s.fuel = Some((coal, 1));
            sync_total(s, None);
        })
        .unwrap();
        // 200 tick 烧好 1 个（total=200，coal 1600 点火）。
        for _ in 0..250 {
            ds.tick_furnaces();
        }
        let s = ds.furnace_session(conn).unwrap();
        assert_eq!(s.input, Some((raw, 1)), "输入扣 1");
        assert_eq!(s.result, Some((ingot, 1)), "产出 1 铁锭");
        // 取餐：光标拿货 + 经验（2 件×0.7=1.4 → 发 1，余 0.4）。
        ds.with_furnace(conn, |s| {
            s.input = Some((raw, 1));
            s.result = Some((ingot, 2));
            s.xp_due = 1.4;
        })
        .unwrap();
        let click = packets::ContainerClick {
            container_id: 3,
            state_id: 1,
            slot: 2,
            button: 0,
            click_type: packets::CLICK_PICKUP,
        };
        let (handled, xp) = apply_click(&ds, conn, &click);
        assert!(handled);
        assert_eq!(xp, 1);
        assert_eq!(
            ds.with_inventory(conn, |inv| inv.cursor()),
            Some(Some((ingot, 2)))
        );
        assert!((ds.furnace_session(conn).unwrap().xp_due - 0.4).abs() < 1e-6);
    }

    #[test]
    fn fuel_slot_rejects_non_fuel() {
        let ds = state();
        let conn = 12u64;
        ds.load_inventory(conn, "FurnaceUT2");
        assert!(open_furnace_gui(&ds, conn, 1, 64, 0, F::FurnaceKind::Furnace).is_some());
        let (raw, _, _) = iron();
        // 光标拿石头（非燃料）左键点燃料槽 -> 拒绝。
        let stone = mc_registry::item_id("minecraft:stone").unwrap() as i32;
        ds.with_inventory(conn, |inv| {
            inv.set_cursor(Some((stone, 3)));
        });
        let click = packets::ContainerClick {
            container_id: 3,
            state_id: 1,
            slot: 1,
            button: 0,
            click_type: packets::CLICK_PICKUP,
        };
        assert!(apply_click(&ds, conn, &click).0);
        assert_eq!(ds.furnace_session(conn).unwrap().fuel, None);
        assert_eq!(
            ds.with_inventory(conn, |inv| inv.cursor()),
            Some(Some((stone, 3)))
        );
    }

    #[test]
    fn campfire_place_cook_take() {
        let ds = state();
        let conn = 13u64;
        ds.load_inventory(conn, "CampUT");
        let beef = mc_registry::item_id("minecraft:beef").unwrap() as i32;
        let cooked = mc_registry::item_id("minecraft:cooked_beef").unwrap() as i32;
        ds.with_inventory(conn, |inv| {
            inv.set_slot(inv.selected_slot_index(), Some((beef, 4)));
        });
        assert!(matches!(
            interact_campfire(&ds, conn, 0, 64, 0),
            CampAction::Placed
        ));
        assert_eq!(
            ds.campfire_session(conn).unwrap().slots[0],
            Some((beef, 1, 0))
        );
        // 600 tick 烤好。
        for _ in 0..600 {
            ds.tick_furnaces();
        }
        assert!(matches!(
            ds.campfire_session(conn).unwrap().slots[0],
            Some((id, 1, -1)) if id == cooked
        ));
        // 空手取餐。
        ds.with_inventory(conn, |inv| {
            inv.set_slot(inv.selected_slot_index(), None);
        });
        match interact_campfire(&ds, conn, 0, 64, 0) {
            CampAction::Took { xp: _ } => {}
            _ => panic!("want take"),
        }
        assert_eq!(
            ds.with_inventory(conn, |inv| inv.cursor()),
            Some(Some((cooked, 1)))
        );
        assert_eq!(ds.campfire_session(conn).unwrap().slots[0], None);
    }
}
