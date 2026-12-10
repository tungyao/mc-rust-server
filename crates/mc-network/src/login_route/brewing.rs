//! brewing: P69 酿造台窗口 7 的服务端权威 ClickContainer 处理 + 酿造进度推进。
//!
//! jar 真值（26.3 反编译）：`MenuType.BREWING_STAND=11`，
//! `BrewingStandMenu` 瓶 0/1/2 + 试剂 3 + 燃料 4，之后接标准背包 36 槽
//! （窗口 5..=40）；`BrewingStandBlockEntity` DATA 下标
//! 0=brewTime/1=fuel/2=totalBrew/3=totalFuel（S2C 0x13 差量同步）；
//! BREWING_TIME_SECONDS=20（400 ticks），1 烈焰粉 = 20 次酿造（每次耗 1 格）。
//!
//! 药水类型是 potion_contents 组分，B返工起随 Slot 发包（三种药水瓶带组分，
//! 玻璃瓶无；`Slot::potion` = vanilla `minecraft:potion` holder id，jar 真值见
//! HANDOFF §5.62）；服务端仍按槽跟踪（新放入默认为 water）。瓶槽上限 1
//! （jar `PotionSlot.getMaxStackSize`）；取瓶/换瓶经 `cursor_potion` sidecar
//! 保类型；断料/断燃料暂停不归零。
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
/// B返工：药水瓶带 potion_contents 组分（POTIONS 下标→holder 换算；玻璃瓶无组分，
/// 其它槽无组分）。光标瓶若与 sidecar 同物，同样叠加组分（客户端光标显示类型）。
pub fn build_brewing_content_body(ds: &DropState, conn: u64) -> Option<Vec<u8>> {
    let session = ds.brew_session(conn)?;
    let (slots, mut carried, state) = ds.with_inventory(conn, |inv| {
        (inv.to_protocol_slots(), inv.cursor_slot(), inv.next_state())
    })?;
    let mut window_slots = vec![packets::Slot::empty(); 41];
    for (i, b) in session.bottles.iter().enumerate() {
        window_slots[i] = match b {
            Some((id, count, pot)) => packets::Slot {
                components: Vec::new(),
                removed: Vec::new(),
                item_id: *id,
                count: *count,
                potion: if B::carries_potion_contents(*id) {
                    Some(B::potion_holder_id(*pot))
                } else {
                    None
                },
            },
            None => packets::Slot::empty(),
        };
    }
    window_slots[B::REAGENT_SLOT as usize] = match session.reagent {
        Some((id, count)) => packets::Slot {
            components: Vec::new(),
            removed: Vec::new(),
            item_id: id,
            count,
            potion: None,
        },
        None => packets::Slot::empty(),
    };
    window_slots[B::FUEL_SLOT as usize] = match session.fuel {
        Some((id, count)) => packets::Slot {
            components: Vec::new(),
            removed: Vec::new(),
            item_id: id,
            count,
            potion: None,
        },
        None => packets::Slot::empty(),
    };
    for w in B::INV_BEGIN..=B::INV_END {
        if let Some(p) = inv_slot(w) {
            window_slots[w as usize] = slots[p as usize].clone();
        }
    }
    // 光标瓶显示类型：sidecar 与光标同物才叠加（光标在别处动过即不同步，不可信）。
    if let Some((sid, spot)) = session.cursor_potion {
        if !carried.is_empty() && carried.item_id == sid && B::carries_potion_contents(sid) {
            carried.potion = Some(B::potion_holder_id(spot));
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

/// 瓶槽 PICKUP（左键拿/放/交换，右键放 1/拿半；只收药水瓶四种，上限 1）。
/// B返工：取瓶/换瓶保类型——经 `sidecar`（`BrewSession::cursor_potion`）传递：
/// 取出时记下类型，放回/换入时同物品即恢复；槽被占（已有 1 个）时合并 no-op；
/// 槽内类型跟瓶走，交换时两侧类型互换，绝不重置为默认。
/// 新放入的外来瓶子（sidecar 无匹配）记 water 默认，与原版水瓶一致。
/// 光标物品与 sidecar 不符时 sidecar 作废（光标在别处动过，类型不可信）。
fn pickup_bottle(
    slot: &mut Option<(i32, i32, usize)>,
    cursor: &mut Option<(i32, i32)>,
    button: i8,
    sidecar: &mut Option<(i32, usize)>,
) {
    if let Some((cid, _)) = *cursor {
        if sidecar.map(|(sid, _)| sid) != Some(cid) {
            *sidecar = None;
        }
    } else {
        *sidecar = None;
    }
    let take_type = |cid: i32| sidecar.filter(|(sid, _)| *sid == cid).map(|(_, p)| p);
    if button == 0 {
        match (*slot, *cursor) {
            (None, None) => {}
            (Some((id, c, pot)), None) => {
                *cursor = Some((id, c));
                *slot = None;
                *sidecar = Some((id, pot));
            }
            (None, Some((cid, cc))) if B::is_bottle_item(cid) => {
                let pot = take_type(cid).unwrap_or_else(B::default_potion);
                *slot = Some((cid, B::BOTTLE_SLOT_MAX.min(cc), pot));
                let rest = cc - B::BOTTLE_SLOT_MAX.min(cc);
                *cursor = if rest > 0 { Some((cid, rest)) } else { None };
                if cursor.is_none() {
                    *sidecar = None;
                }
            }
            // 同种同类型且槽已有瓶：上限 1，无操作（B批前此处合并堆叠）。
            // 同物品但类型不同（sidecar 证明光标类型）则走下面的交换分支。
            (Some((sid, _, spot)), Some((cid, _)))
                if sid == cid && B::is_bottle_item(cid) && take_type(cid) == Some(spot) => {}
            (a, b) => {
                // 交换：光标须是瓶子（否则 no-op）；类型跟瓶走（两侧互换）。
                // 光标栈超过上限 1 时拒绝交换（避免槽内出现超限栈）。
                if let Some((cid, cc)) = b {
                    if B::is_bottle_item(cid) && cc <= B::BOTTLE_SLOT_MAX {
                        let pot = take_type(cid).unwrap_or_else(B::default_potion);
                        *slot = Some((cid, cc, pot));
                        *cursor = a.map(|(id, c, _)| (id, c));
                        *sidecar = a.map(|(id, _, p)| (id, p));
                    }
                } else {
                    *slot = None;
                    *cursor = a.map(|(id, c, _)| (id, c));
                    *sidecar = a.map(|(id, _, p)| (id, p));
                }
            }
        }
    } else {
        match (*slot, *cursor) {
            (None, Some((cid, cc))) if B::is_bottle_item(cid) => {
                let pot = take_type(cid).unwrap_or_else(B::default_potion);
                *slot = Some((cid, 1, pot));
                *cursor = if cc > 1 { Some((cid, cc - 1)) } else { None };
                if cursor.is_none() {
                    *sidecar = None;
                }
            }
            // 同种：槽已有瓶即满，无操作。
            (Some(_), Some((cid, _))) if B::is_bottle_item(cid) => {}
            (Some((sid, sc, pot)), None) => {
                let take = (sc + 1) / 2;
                *cursor = Some((sid, take));
                *slot = if sc > take {
                    Some((sid, sc - take, pot))
                } else {
                    None
                };
                *sidecar = Some((sid, pot));
            }
            _ => {}
        }
    }
}

/// 光标/sidecar 一致性 reconciler：任何非瓶槽点击都可能改变光标内容，
/// 光标物品与 sidecar 不符（或光标为空）即清 sidecar，防止旧类型串到新瓶上。
fn sync_sidecar(session: &mut crate::drop_state::BrewSession, cursor: &Option<(i32, i32)>) {
    match (cursor, session.cursor_potion) {
        (Some((cid, _)), Some((sid, _))) if *cid == sid => {}
        _ => session.cursor_potion = None,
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
                *slot = if sc > take {
                    Some((sid, sc - take))
                } else {
                    None
                };
            }
            _ => {}
        }
    }
}

/// 燃料槽口径（jar `DataComponents.BREWING_FUEL` 组件口径的等价实现）。
/// jar 真值（`data/777/full/items.json` components 全表核查，B返工）：全 1658 物品中
/// 仅 `minecraft:blaze_powder` 携带 `minecraft:brewing_fuel` 组件，其余（包括
/// 下界合金锭/烈焰棒等）一律无该组件；故按物品 id 只收烈焰粉与组件口径等价。
/// 若后续 jar 新增 BREWING_FUEL 物品，此处需同步放行（见 HANDOFF §5.62 残留）。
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
                            pickup_bottle(slot, &mut cursor, click.button, &mut s.cursor_potion);
                        }
                        sync_sidecar(s, &cursor);
                        inv.set_cursor(cursor);
                    });
                });
                return true;
            }
            packets::CLICK_QUICK_MOVE => {
                ds.with_brew(conn, |s| {
                    if let Some((id, count, pot)) = s.bottles[idx].take() {
                        // P77：瓶进包带组分（同 holder 合并，不同类型另起槽；普通槽不变）。
                        let holder = B::potion_holder_id(pot);
                        ds.with_inventory(conn, |inv| {
                            let left = inv.add_item_with_potion(id, count, Some(holder));
                            if left > 0 {
                                // 背包塞不下：余数留槽，类型保留（不断会话）。
                                s.bottles[idx] = Some((id, left, pot));
                            }
                            sync_sidecar(s, &inv.cursor());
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
                    ds.with_inventory(conn, |inv| {
                        sync_sidecar(s, &inv.cursor());
                    });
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
                        sync_sidecar(s, &cursor);
                        inv.set_cursor(cursor);
                    });
                });
                return true;
            }
            packets::CLICK_QUICK_MOVE => {
                ds.with_brew(conn, |s| {
                    let slot = if is_fuel { &mut s.fuel } else { &mut s.reagent };
                    if let Some((id, count)) = slot.take() {
                        let cur = ds.with_inventory(conn, |inv| {
                            let left = inv.add_item(id, count);
                            if left > 0 {
                                *slot = Some((id, left));
                            }
                            inv.cursor()
                        });
                        if let Some(cur) = cur {
                            sync_sidecar(s, &cur);
                        }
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
                    ds.with_inventory(conn, |inv| {
                        sync_sidecar(s, &inv.cursor());
                    });
                });
                return true;
            }
            _ => return true,
        }
    }
    // 背包区 5..=40：SHIFT 按瓶/燃料/试剂归属进料。
    if let Some(p) = inv_slot(click.slot) {
        if click.click_type == packets::CLICK_QUICK_MOVE {
            // P77：读全量（含组分），SHIFT 进瓶保留背包 holder（旧口径恒 water 会丢类型）。
            let moved = ds
                .with_inventory(conn, |inv| inv.get_with_potion(p as usize))
                .flatten();
            if let Some((id, count, pot)) = moved {
                // 返回值：搬进酿造槽的数量（0=未搬，走背包内 SHIFT）。
                let placed = ds.with_brew(conn, |s| {
                    if B::is_bottle_item(id) {
                        if let Some(b) = s.bottles.iter_mut().find(|b| b.is_none()) {
                            // 瓶槽上限 1：SHIFT 一次只进 1 瓶，余数留背包；
                            // 组分跟瓶走（背包有 holder 即保留，无则 water 默认）。
                            let take = B::BOTTLE_SLOT_MAX.min(count);
                            let pot_idx = pot
                                .and_then(|h| B::potion_index_from_holder(h))
                                .unwrap_or_else(B::default_potion);
                            *b = Some((id, take, pot_idx));
                            return take;
                        }
                        return 0;
                    }
                    if fuel_accepts(id) {
                        if s.fuel.is_none() {
                            s.fuel = Some((id, count));
                            return count;
                        }
                        return 0;
                    }
                    if s.reagent.is_none() {
                        s.reagent = Some((id, count));
                        return count;
                    }
                    0
                });
                if let Some(n) = placed {
                    if n > 0 {
                        ds.with_inventory(conn, |inv| {
                            if count > n {
                                // 余数留包，组分保留（同类型合并口径由 set 保持）。
                                inv.set_slot_with_potion(p as usize, Some((id, count - n, pot)));
                            } else {
                                inv.set_slot_with_potion(p as usize, None);
                            }
                        });
                        return true;
                    }
                }
            }
            ds.with_inventory(conn, |inv| {
                inv.apply_click(p, click.button, click.click_type);
            });
            ds.with_brew(conn, |s| {
                ds.with_inventory(conn, |inv| {
                    sync_sidecar(s, &inv.cursor());
                });
            });
            return true;
        }
        ds.with_inventory(conn, |inv| {
            inv.apply_click(p, click.button, click.click_type);
        });
        ds.with_brew(conn, |s| {
            ds.with_inventory(conn, |inv| {
                sync_sidecar(s, &inv.cursor());
            });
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
            PathBuf::from(std::env::temp_dir().join(format!("mc-brew-ut-{}", std::process::id()))),
            777,
        )
    }

    #[test]
    fn window_slot_mapping_matches_brewing_menu() {
        assert_eq!(B::WINDOW_ID, 7);
        assert_eq!(
            (
                B::BOTTLE_BEGIN,
                B::BOTTLE_END,
                B::REAGENT_SLOT,
                B::FUEL_SLOT
            ),
            (0, 2, 3, 4)
        );
        assert_eq!(inv_slot(5), Some(9));
        assert_eq!(inv_slot(40), Some(44));
        assert_eq!(inv_slot(4), None);
    }

    #[test]
    fn feed_bottles_reagent_fuel_and_brew_one_round() {
        let ds = state();
        let conn = 11u64;
        ds.load_inventory(conn, "BrewUT");
        assert!(
            open_brewing_gui(&ds, conn, 0, 64, 0, packets::BREWING_STAND_MENU_TYPE_ID).is_some()
        );
        let potion = mc_world::drops::ITEM_POTION;
        let wart = mc_world::drops::ITEM_NETHER_WART;
        let blaze = mc_world::drops::ITEM_BLAZE_POWDER;
        ds.with_inventory(conn, |inv| {
            inv.set_slot(9, Some((potion, 2)));
            inv.set_slot(10, Some((wart, 3)));
            inv.set_slot(11, Some((blaze, 1)));
        });
        let click = |slot, button, ty| packets::ContainerClick {
            container_id: B::WINDOW_ID,
            state_id: 0,
            slot,
            button,
            click_type: ty,
        };
        // 背包 SHIFT：瓶只进 1（槽上限 1，余数留背包），疣->试剂，粉->燃料。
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
        assert!(apply_click(
            &ds,
            conn,
            &click(7, 0, packets::CLICK_QUICK_MOVE)
        ));
        let s = ds.brew_session(conn).unwrap();
        assert_eq!(s.bottles[0], Some((potion, 1, B::default_potion())));
        assert_eq!(
            ds.with_inventory(conn, |inv| inv.get(9)),
            Some(Some((potion, 1))),
            "remainder stays"
        );
        assert!(s.reagent == Some((wart, 3)) && s.fuel == Some((blaze, 1)));
        // 推进 400 ticks：一轮酿造完成（试剂-1，燃料粉耗 1 格 20 用量-1，瓶变 awkward）。
        for _ in 0..B::BREW_TICKS {
            ds.tick_brewing();
        }
        let s = ds.brew_session(conn).unwrap();
        assert_eq!(s.reagent, Some((wart, 2)), "reagent -1");
        assert_eq!(
            s.fuel_uses,
            B::FUEL_USES_PER_POWDER - 1,
            "1 powder -> 20 uses, 1 spent"
        );
        assert!(s.fuel.is_none(), "powder stack consumed");
        let awkward = B::potion_index("minecraft:awkward").unwrap();
        assert_eq!(
            s.bottles[0].map(|(_, _, p)| p),
            Some(awkward),
            "water+nether_wart=awkward"
        );
        // 全量包瓶槽带真组分（id 53 + holder=awkward holder 3），玻璃瓶无组分。
        let body = build_brewing_content_body(&ds, conn).unwrap();
        let (content, _) = packets::SetContainerContent::decode_body(&body).unwrap();
        let awkward_holder = B::potion_holder_id(awkward);
        assert_eq!(awkward_holder, 3, "awkward holder 真值");
        assert_eq!(
            content.slots[0],
            packets::Slot {
                components: Vec::new(),
                removed: Vec::new(),
                count: 1,
                item_id: potion,
                potion: Some(3)
            }
        );
        assert_eq!(content.carried, packets::Slot::empty());
        let _ = std::fs::remove_dir_all(ds.save_dir());
    }

    #[test]
    fn bottle_cap_one_and_take_swap_preserve_type() {
        let ds = state();
        let conn = 21u64;
        ds.load_inventory(conn, "BrewCapUT");
        assert!(
            open_brewing_gui(&ds, conn, 0, 64, 0, packets::BREWING_STAND_MENU_TYPE_ID).is_some()
        );
        let potion = mc_world::drops::ITEM_POTION;
        let water = B::default_potion();
        let awkward = B::potion_index("minecraft:awkward").unwrap();
        let click = |slot, button, ty| packets::ContainerClick {
            container_id: B::WINDOW_ID,
            state_id: 0,
            slot,
            button,
            click_type: ty,
        };
        // 1) 光标 1 水瓶放入空槽 1：记 water 默认，光标清空。
        ds.with_brew(conn, |s| {
            s.bottles[0] = Some((potion, 1, awkward));
        });
        ds.with_inventory(conn, |inv| {
            inv.set_cursor(Some((potion, 1)));
        });
        assert!(apply_click(&ds, conn, &click(1, 0, packets::CLICK_PICKUP)));
        let s = ds.brew_session(conn).unwrap();
        assert_eq!(s.bottles[1], Some((potion, 1, water)));
        assert_eq!(ds.with_inventory(conn, |inv| inv.cursor()), Some(None));
        // 2) 空光标取出槽 0 awkward：类型进 sidecar。
        assert!(apply_click(&ds, conn, &click(0, 0, packets::CLICK_PICKUP)));
        let s = ds.brew_session(conn).unwrap();
        assert!(s.bottles[0].is_none());
        assert_eq!(s.cursor_potion, Some((potion, awkward)));
        let body = build_brewing_content_body(&ds, conn).unwrap();
        let (content, _) = packets::SetContainerContent::decode_body(&body).unwrap();
        assert_eq!(
            content.carried,
            packets::Slot {
                components: Vec::new(),
                removed: Vec::new(),
                count: 1,
                item_id: potion,
                potion: Some(3)
            },
            "光标 awkward 瓶带 holder=3 组分"
        );
        // 3) 放回空槽 0：sidecar 恢复 awkward（旧口径会重置为 water）。
        assert!(apply_click(&ds, conn, &click(0, 0, packets::CLICK_PICKUP)));
        let s = ds.brew_session(conn).unwrap();
        assert_eq!(s.bottles[0], Some((potion, 1, awkward)));
        assert_eq!(s.cursor_potion, None);
        // 4) 取出槽 1 water，再点槽 0 awkward：交换，两侧类型互换。
        assert!(apply_click(&ds, conn, &click(1, 0, packets::CLICK_PICKUP)));
        assert!(apply_click(&ds, conn, &click(0, 0, packets::CLICK_PICKUP)));
        let s = ds.brew_session(conn).unwrap();
        assert_eq!(s.bottles[0], Some((potion, 1, water)), "槽得 water");
        assert_eq!(
            ds.with_inventory(conn, |inv| inv.cursor()),
            Some(Some((potion, 1)))
        );
        assert_eq!(s.cursor_potion, Some((potion, awkward)), "光标得 awkward");
        // 5) 光标 awkward 点 awkward 槽 2：同种同类型且槽已有瓶，上限 1，无操作。
        ds.with_brew(conn, |s| {
            s.bottles[2] = Some((potion, 1, awkward));
        });
        assert!(apply_click(&ds, conn, &click(2, 0, packets::CLICK_PICKUP)));
        let s = ds.brew_session(conn).unwrap();
        assert_eq!(s.bottles[2], Some((potion, 1, awkward)));
        assert_eq!(
            ds.with_inventory(conn, |inv| inv.cursor()),
            Some(Some((potion, 1)))
        );
        // 6) 右键同种点被占槽：不叠加。
        assert!(apply_click(&ds, conn, &click(2, 1, packets::CLICK_PICKUP)));
        let s = ds.brew_session(conn).unwrap();
        assert_eq!(s.bottles[2], Some((potion, 1, awkward)), "右键同种不叠加");
        let _ = std::fs::remove_dir_all(ds.save_dir());
    }

    #[test]
    fn reagent_outage_pauses_and_resumes() {
        let ds = state();
        let conn = 31u64;
        ds.load_inventory(conn, "BrewPauseUT");
        assert!(
            open_brewing_gui(&ds, conn, 0, 64, 0, packets::BREWING_STAND_MENU_TYPE_ID).is_some()
        );
        let potion = mc_world::drops::ITEM_POTION;
        let wart = mc_world::drops::ITEM_NETHER_WART;
        let blaze = mc_world::drops::ITEM_BLAZE_POWDER;
        ds.with_brew(conn, |s| {
            s.bottles[0] = Some((potion, 1, B::default_potion()));
            s.reagent = Some((wart, 1));
            s.fuel = Some((blaze, 1));
        });
        for _ in 0..100 {
            ds.tick_brewing();
        }
        let mid = ds.brew_session(conn).unwrap().remaining;
        assert!(mid < B::BREW_TICKS && mid > 0, "酿造中 remaining={mid}");
        // 断料：推进 50 ticks，进度冻结不归零。
        ds.with_brew(conn, |s| {
            s.reagent = None;
        });
        for _ in 0..50 {
            ds.tick_brewing();
        }
        assert_eq!(ds.brew_session(conn).unwrap().remaining, mid, "暂停不归零");
        // 来料续跑：补 1 疣，完成本轮。
        ds.with_brew(conn, |s| {
            s.reagent = Some((wart, 1));
        });
        for _ in 0..B::BREW_TICKS {
            ds.tick_brewing();
        }
        let s = ds.brew_session(conn).unwrap();
        let awkward = B::potion_index("minecraft:awkward").unwrap();
        assert_eq!(s.bottles[0].map(|(_, _, p)| p), Some(awkward), "续跑完成");
        assert!(s.reagent.is_none(), "试剂耗尽");
        let _ = std::fs::remove_dir_all(ds.save_dir());
    }

    /// P77：背包 SHIFT 进瓶保留 holder；瓶槽 QUICK_MOVE 回包保留 holder。
    /// 瓶槽交换栈>1 按 vanilla `PotionSlot.getMaxStackSize == 1` 拒绝（左键交换 no-op，
    /// 先右键放 1；文档化 + 单测锁定）。
    #[test]
    fn p77_shift_and_quick_move_preserve_holder_and_stack_reject() {
        let ds = state();
        let conn = 41u64;
        ds.load_inventory(conn, "BrewP77UT");
        assert!(
            open_brewing_gui(&ds, conn, 0, 64, 0, packets::BREWING_STAND_MENU_TYPE_ID).is_some()
        );
        let potion = mc_world::drops::ITEM_POTION;
        let awkward = B::potion_index("minecraft:awkward").unwrap();
        let awkward_holder = B::potion_holder_id(awkward);
        let click = |slot, button, ty| packets::ContainerClick {
            container_id: B::WINDOW_ID,
            state_id: 0,
            slot,
            button,
            click_type: ty,
        };
        // 背包 strength 瓶 SHIFT 进空瓶槽：组分跟瓶走（非 water 默认）。
        let strength = B::potion_index("minecraft:strength").unwrap();
        let strength_holder = B::potion_holder_id(strength);
        ds.with_inventory(conn, |inv| {
            inv.set_slot_with_potion(9, Some((potion, 2, Some(strength_holder))));
        });
        assert!(apply_click(
            &ds,
            conn,
            &click(5, 0, packets::CLICK_QUICK_MOVE)
        ));
        let s = ds.brew_session(conn).unwrap();
        assert_eq!(
            s.bottles[0],
            Some((potion, 1, strength)),
            "SHIFT preserves backpack holder"
        );
        assert_eq!(
            ds.with_inventory(conn, |inv| inv.get_with_potion(9)),
            Some(Some((potion, 1, Some(strength_holder)))),
            "remainder keeps type"
        );
        // 瓶槽 QUICK_MOVE 回包：同 holder 合并（slot9 余 1 + 瓶 1 -> 2），不同 holder 另起槽（starter 石头占 36）。
        assert!(apply_click(
            &ds,
            conn,
            &click(0, 0, packets::CLICK_QUICK_MOVE)
        ));
        assert_eq!(
            ds.brew_session(conn).unwrap().bottles[0],
            None,
            "bottle slot emptied"
        );
        assert_eq!(
            ds.with_inventory(conn, |inv| inv.get_with_potion(9)),
            Some(Some((potion, 2, Some(strength_holder)))),
            "same holder merges back"
        );
        // 栈>1 交换拒绝：瓶槽 awkward x1，光标 strength x2 左键交换 no-op。
        // 口径：vanilla 瓶槽上限 1（`PotionSlot.getMaxStackSize == 1`），栈>1 进槽会超限，
        // 故拒绝（先右键放 1）；此处 inventory 光标组分恒 None（类型在 sidecar），不断会话。
        ds.with_brew(conn, |s| {
            s.bottles[1] = Some((potion, 1, awkward));
        });
        ds.with_inventory(conn, |inv| {
            inv.set_cursor(Some((potion, 2)));
        });
        // sidecar 需与光标同物（strength）才可信；瓶槽是 awkward，交换应拒绝。
        ds.with_brew(conn, |s| {
            s.cursor_potion = Some((potion, strength));
        });
        assert!(apply_click(&ds, conn, &click(1, 0, packets::CLICK_PICKUP)));
        let s = ds.brew_session(conn).unwrap();
        assert_eq!(
            s.bottles[1],
            Some((potion, 1, awkward)),
            "stack>1 left-click swap must reject (vanilla max 1)"
        );
        assert_eq!(
            ds.with_inventory(conn, |inv| inv.cursor()),
            Some(Some((potion, 2))),
            "cursor stack untouched"
        );
        assert_eq!(
            s.cursor_potion,
            Some((potion, strength)),
            "sidecar preserved"
        );
        // 右键放 1 仍可用（先放 1 口径）：空槽 2 awkward 已占，选空槽 0（刚 QUICK_MOVE 已空）。
        assert!(apply_click(&ds, conn, &click(0, 1, packets::CLICK_PICKUP)));
        let _ = std::fs::remove_dir_all(ds.save_dir());
        // 包体：瓶槽 strength 带 53+holder。
        let body = build_brewing_content_body(&ds, conn).unwrap();
        let (content, _) = packets::SetContainerContent::decode_body(&body).unwrap();
        assert_eq!(content.slots[0].potion, Some(strength_holder));
        assert_eq!(awkward_holder, 3, "awkward holder 真值锁定");
    }
}
