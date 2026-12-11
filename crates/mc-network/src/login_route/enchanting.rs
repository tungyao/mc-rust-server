//! enchanting: P106 附魔台窗口 13（menu=13）的服务端权威 ClickContainer 处理。
//!
//! 槽位（26.3 `EnchantmentMenu` 简化口径）：0 输入、1 青金石、2 结果、3..=38 背包镜像。
//! 结果槽带 `enchantments` 组件 + glint=true；取结果时扣 1 输入 + 青金石 + 经验。
//! 附魔选择/消耗口径见 `mc_world::enchanting` 模块头（简化并在报告列偏差）。
//! 开关 `NetConfig::with_enchant_table` 默认关：关时不发 0x3c/0x12，click 原样忽略。
//!
//! P113 升级：结果预览/取走改走 3 行候选——`session.selected` 未选时取
//! 最高可负担行（兼容旧「点结果槽即取」单选体验），选行后（C2S
//! ContainerButtonClick 0x11，button=行号，见 `mod.rs` 接线与切石机同款
//! 包型）按所选行结算；不可负担行预览为空、取走无操作。
//! 书架 power 由连接层在开窗/每次点击前按世界刷新进会话
//! （`refresh_enchant_power_from_world`），候选等级由 power 驱动。

use crate::broadcast::QueuedPacket;
use crate::drop_state::DropState;
use mc_protocol::packets;
use mc_world::enchanting;
use mc_world::inventory_components::StackWithComponents;

pub const ENCHANT_GUI_TITLE: &str = "Enchanting";

/// 窗口槽 3..=38 -> 玩家槽 9..=44（win+6）。
pub(crate) fn inv_slot(window_slot: i16) -> Option<i16> {
    match window_slot {
        enchanting::INV_BEGIN..=enchanting::INV_END => Some(window_slot + 6),
        _ => None,
    }
}

/// 会话当前应预览/可取走的结果：已选行走该行（不可负担 → None），
/// 未选行走最高可负担行（旧单选体验的平滑承接）。power 取会话快照。
fn session_outcome(
    session: &crate::drop_state::EnchantSession,
    player_level: i32,
    seed: i64,
) -> Option<enchanting::EnchantOutcome> {
    let input = session.input.as_ref()?;
    let lapis = session.lapis.map(|(_, c)| c).unwrap_or(0);
    match session.selected {
        Some(slot) => enchanting::result_for_at_slot(
            input,
            lapis,
            player_level,
            seed,
            session.power,
            slot,
        ),
        None => {
            enchanting::best_affordable_outcome(input, lapis, player_level, seed, session.power)
        }
    }
}

/// 选行（C2S 0x11 ContainerButtonClick，button = 候选行号 0..=2）。
/// 越界忽略；无会话忽略。返回是否登记了选择。
pub fn apply_button(ds: &DropState, conn: u64, button: i32) -> bool {
    if !(0..enchanting::CANDIDATE_SLOTS as i32).contains(&button) {
        return false;
    }
    ds.with_enchant(conn, |s| s.selected = Some(button as usize))
        .is_some()
}

fn lapis_slot(count: i32) -> packets::Slot {
    packets::Slot {
        components: Vec::new(),
        removed: Vec::new(),
        item_id: enchanting::LAPIS_ITEM_ID,
        count,
        potion: None,
    }
}

/// 组附魔台全量同步包（0x12）：槽 0 输入（带组件）、1 青金石、2 结果（带组件）、3..=38 背包。
pub fn build_enchant_content_body(ds: &DropState, conn: u64) -> Option<Vec<u8>> {
    let session = ds.enchant_session(conn)?;
    let (slots, carried, state, player_level) = ds.with_inventory(conn, |inv| {
        (
            inv.to_protocol_slots(),
            inv.cursor_slot(),
            inv.next_state(),
            inv.xp_level(),
        )
    })?;
    let mut window_slots = vec![packets::Slot::empty(); enchanting::INV_END as usize + 1];
    if let Some(stack) = &session.input {
        window_slots[enchanting::INPUT_SLOT as usize] = stack.to_protocol_slot();
    }
    if let Some((_, count)) = session.lapis {
        if count > 0 {
            window_slots[enchanting::LAPIS_SLOT as usize] = lapis_slot(count);
        }
    }
    if let Some(out) = session_outcome(&session, player_level, ds.seed()) {
        window_slots[enchanting::RESULT_SLOT as usize] = out.stack.to_protocol_slot();
    }
    for w in enchanting::INV_BEGIN..=enchanting::INV_END {
        if let Some(p) = inv_slot(w) {
            window_slots[w as usize] = slots[p as usize].clone();
        }
    }
    let mut body = Vec::new();
    packets::SetContainerContent {
        window_id: enchanting::WINDOW_ID,
        state_id: state,
        slots: window_slots,
        carried,
    }
    .encode_body(&mut body);
    Some(body)
}

/// Open Screen 0x3c 包体（menu=13）。
pub fn build_open_screen_body(menu_id: i32) -> Vec<u8> {
    let mut body = Vec::new();
    packets::OpenScreen {
        window_id: enchanting::WINDOW_ID,
        menu_type: menu_id,
        title: ENCHANT_GUI_TITLE.into(),
    }
    .encode_body(&mut body);
    body
}

/// 打开附魔台 GUI：登记会话 -> `Open Screen(0x3c)` + `Content(0x12)`。
/// 旧入口（power=None 保留既有/置 0），供无世界上下文的调用与单测。
pub fn open_enchant_gui(
    ds: &DropState,
    conn: u64,
    x: i32,
    y: i32,
    z: i32,
    menu_id: i32,
) -> Option<[QueuedPacket; 2]> {
    open_enchant_gui_with_power(ds, conn, x, y, z, menu_id, None)
}

/// 带书架 power 开窗（生产入口由 `mod.rs` 按世界算好传入）。
pub fn open_enchant_gui_with_power(
    ds: &DropState,
    conn: u64,
    x: i32,
    y: i32,
    z: i32,
    menu_id: i32,
    power: Option<i32>,
) -> Option<[QueuedPacket; 2]> {
    if ds.with_inventory(conn, |_| ()).is_none() {
        return None;
    }
    ds.open_enchant_with_power(conn, x, y, z, power);
    let content = build_enchant_content_body(ds, conn)?;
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

/// 组件感知的「光标 <-> 会话槽」拾取（左键整栈交换 / 右键放 1 或拿半）。
/// `accept` 限制可放入的物品（输入槽只收可附魔物，青金石槽只收青金石）。
fn swap_with_cursor(
    cursor: &mut Option<StackWithComponents>,
    target: &mut Option<StackWithComponents>,
    button: i8,
    accept: impl Fn(&StackWithComponents) -> bool,
) {
    if button == 0 {
        if cursor.as_ref().map(|c| accept(c)).unwrap_or(true) {
            std::mem::swap(cursor, target);
        }
    } else if let Some(c) = cursor.clone() {
        if accept(&c)
            && target
                .as_ref()
                .map(|t| t.item_id == c.item_id)
                .unwrap_or(true)
        {
            let mut t = target.take().unwrap_or(StackWithComponents {
                item_id: c.item_id,
                count: 0,
                potion: None,
                components: c.components.clone(),
                removed: c.removed.clone(),
            });
            t.count = (t.count + 1).min(mc_world::items::MAX_STACK);
            *cursor = if c.count > 1 {
                Some(StackWithComponents {
                    count: c.count - 1,
                    ..c
                })
            } else {
                None
            };
            *target = Some(t);
        }
    } else if let Some(t) = target.clone() {
        let half = (t.count + 1) / 2;
        *target = if t.count > half {
            Some(StackWithComponents {
                count: t.count - half,
                ..t.clone()
            })
        } else {
            None
        };
        *cursor = Some(StackWithComponents { count: half, ..t });
    }
}

/// 取结果：扣输入 1 + 青金石 + 经验，产物带组件进光标/背包。返回 (已处理, 经验变化)。
fn take_result(ds: &DropState, conn: u64, click: &packets::ContainerClick) -> (bool, bool) {
    let taken = ds.with_enchant(conn, |session| {
        let (player_level, seed) = ds
            .with_inventory(conn, |inv| (inv.xp_level(), ds.seed()))
            .unwrap_or((0, ds.seed()));
        let Some(input) = session.input.clone() else {
            return None;
        };
        // 与预览同一口径（选行优先，否则最高可负担行；power 为会话快照，
        // 连接层已在点击前刷新）。outcome 在扣减会话前定格。
        let outcome = session_outcome(session, player_level, seed)?;
        if let Some((id, count)) = session.lapis.as_mut() {
            *count -= outcome.lapis_cost;
            if *count <= 0 {
                session.lapis = None;
            } else {
                let _ = id;
            }
        }
        session.input = if input.count > 1 {
            Some(StackWithComponents {
                count: input.count - 1,
                ..input
            })
        } else {
            None
        };
        ds.with_inventory(conn, |inv| {
            inv.set_total_xp(inv.total_xp() - outcome.xp_cost);
            let stack = outcome.stack;
            if inv.cursor().is_none() && click.click_type == packets::CLICK_PICKUP {
                inv.set_cursor_with_components(Some(stack));
            } else {
                let _ = inv.add_item_with_components(
                    stack.item_id,
                    stack.count,
                    stack.potion,
                    &stack.components,
                    &stack.removed,
                );
            }
        });
        Some(outcome.xp_cost > 0)
    });
    match taken {
        Some(Some(xp_changed)) => (true, xp_changed),
        Some(None) => (true, false),
        None => (true, false),
    }
}

/// 附魔台点击（C2S 0x12，窗口 13）。返回 (已处理, 经验变化)。
pub fn apply_click(ds: &DropState, conn: u64, click: &packets::ContainerClick) -> (bool, bool) {
    if click.container_id != enchanting::WINDOW_ID {
        return (false, false);
    }
    match click.slot {
        enchanting::RESULT_SLOT => {
            if matches!(
                click.click_type,
                packets::CLICK_PICKUP | packets::CLICK_QUICK_MOVE
            ) {
                take_result(ds, conn, click)
            } else {
                (true, false)
            }
        }
        enchanting::INPUT_SLOT | enchanting::LAPIS_SLOT => {
            ds.with_enchant(conn, |session| {
                ds.with_inventory(conn, |inv| {
                    let mut cursor = inv.cursor_with_components();
                    if click.slot == enchanting::INPUT_SLOT {
                        let mut target = session.input.take();
                        swap_with_cursor(&mut cursor, &mut target, click.button, |c| {
                            enchanting::is_enchantable(c.item_id)
                        });
                        session.input = target;
                    } else {
                        let mut target = session.lapis.map(|(id, count)| StackWithComponents {
                            item_id: id,
                            count,
                            potion: None,
                            components: Vec::new(),
                            removed: Vec::new(),
                        });
                        swap_with_cursor(&mut cursor, &mut target, click.button, |c| {
                            c.item_id == enchanting::LAPIS_ITEM_ID
                        });
                        session.lapis = target.map(|t| (t.item_id, t.count));
                    }
                    inv.set_cursor_with_components(cursor);
                });
            });
            (true, false)
        }
        _ => {
            if let Some(p) = inv_slot(click.slot) {
                // 背包 SHIFT：可附魔物品优先进输入格，青金石进青金石槽。
                if click.click_type == packets::CLICK_QUICK_MOVE {
                    let moved = ds
                        .with_inventory(conn, |inv| inv.get_with_components(p as usize))
                        .flatten();
                    if let Some(stack) = moved {
                        let placed = ds.with_enchant(conn, |session| {
                            if enchanting::is_enchantable(stack.item_id) && session.input.is_none()
                            {
                                session.input = Some(stack.clone());
                                true
                            } else if stack.item_id == enchanting::LAPIS_ITEM_ID
                                && session.lapis.is_none()
                            {
                                session.lapis = Some((stack.item_id, stack.count));
                                true
                            } else {
                                false
                            }
                        });
                        if placed == Some(true) {
                            ds.with_inventory(conn, |inv| {
                                inv.set_slot_with_components(p as usize, None)
                            });
                            return (true, false);
                        }
                    }
                }
                ds.with_inventory(conn, |inv| {
                    inv.apply_click(p, click.button, click.click_type);
                });
                return (true, false);
            }
            (true, false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn state() -> DropState {
        DropState::new(
            PathBuf::from(
                std::env::temp_dir().join(format!("mc-enchant-ut-{}", std::process::id())),
            ),
            777,
        )
    }

    #[test]
    fn window_slot_mapping_and_open_packets() {
        assert_eq!(enchanting::WINDOW_ID, 13);
        assert_eq!(inv_slot(3), Some(9));
        assert_eq!(inv_slot(38), Some(44));
        assert_eq!(inv_slot(2), None);
        let ds = state();
        let conn = 7u64;
        ds.load_inventory(conn, "EnchantUT");
        let pkts =
            open_enchant_gui(&ds, conn, 0, 64, 0, enchanting::ENCHANTMENT_MENU_TYPE_ID).unwrap();
        assert_eq!(pkts[0].id, packets::PLAY_OPEN_SCREEN_S2C_ID);
        assert_eq!(pkts[1].id, packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID);
        let open = packets::OpenScreen::decode_body(&pkts[0].body).unwrap().0;
        assert_eq!((open.window_id, open.menu_type), (13, 13));
        let content = packets::SetContainerContent::decode_body(&pkts[1].body)
            .unwrap()
            .0;
        assert_eq!(content.slots.len(), 39);
        assert_eq!(
            content.slots[enchanting::RESULT_SLOT as usize],
            packets::Slot::empty()
        );
    }

    #[test]
    fn shift_place_lapis_and_tool_then_take_result_with_components() {
        let ds = state();
        let conn = 9u64;
        ds.load_inventory(conn, "EnchantFlow");
        ds.open_enchant(conn, 0, 64, 0);
        ds.with_inventory(conn, |inv| {
            inv.set_total_xp(mc_world::xp::xp_for_level(10));
            inv.set_slot(9, Some((mc_world::tools::PICKAXES[3].item_id, 1)));
            inv.set_slot(10, Some((enchanting::LAPIS_ITEM_ID, 3)));
        });
        let click = |slot, ty| packets::ContainerClick {
            container_id: enchanting::WINDOW_ID,
            state_id: 1,
            slot,
            button: 0,
            click_type: ty,
        };
        assert_eq!(
            apply_click(&ds, conn, &click(3, packets::CLICK_QUICK_MOVE)),
            (true, false)
        );
        assert_eq!(
            apply_click(&ds, conn, &click(4, packets::CLICK_QUICK_MOVE)),
            (true, false)
        );
        let session = ds.enchant_session(conn).unwrap();
        assert!(session.input.is_some() && session.lapis == Some((enchanting::LAPIS_ITEM_ID, 3)));
        let content = packets::SetContainerContent::decode_body(
            &build_enchant_content_body(&ds, conn).unwrap(),
        )
        .unwrap()
        .0;
        let result = content.slots[enchanting::RESULT_SLOT as usize].clone();
        assert_ne!(result, packets::Slot::empty());
        assert!(result.enchantments().is_some());
        assert_eq!(result.glint(), Some(true));
        let before_xp = ds.with_inventory(conn, |inv| inv.total_xp()).unwrap();
        assert_eq!(
            apply_click(&ds, conn, &click(2, packets::CLICK_PICKUP)),
            (true, true)
        );
        let after = ds.enchant_session(conn).unwrap();
        assert!(after.input.is_none(), "one input consumed");
        assert!(
            after.lapis.map(|(_, c)| c < 3).unwrap_or(true),
            "lapis must be consumed by result level"
        );
        let xp = ds.with_inventory(conn, |inv| inv.total_xp()).unwrap();
        assert!(xp < before_xp);
        let carried = ds
            .with_inventory(conn, |inv| inv.cursor_with_components())
            .flatten()
            .unwrap();
        assert!(carried.to_protocol_slot().enchantments().is_some());
        assert_eq!(carried.to_protocol_slot().glint(), Some(true));
        // 组件驱动工具判定（silk/fortune 由组件决定，不再依赖连接开关）。
        let ec = mc_world::enchanting::tool_enchant_from_components(&carried.components);
        assert!(ec.is_some());
    }

    /// P113：选行按钮（0x11 同款 apply_button）锁定行号结算；
    /// 未选时仍是旧体验（最高可负担行）。
    #[test]
    fn selected_slot_locks_preview_and_take_to_that_row() {
        let ds = state();
        let conn = 13u64;
        ds.load_inventory(conn, "EnchantSel");
        ds.open_enchant(conn, 0, 64, 0);
        ds.with_inventory(conn, |inv| {
            inv.set_total_xp(mc_world::xp::xp_for_level(10));
        });
        ds.with_enchant(conn, |s| {
            s.input = Some(mc_world::inventory_components::StackWithComponents {
                item_id: mc_world::tools::PICKAXES[3].item_id,
                count: 1,
                potion: None,
                components: Vec::new(),
                removed: Vec::new(),
            });
            s.lapis = Some((enchanting::LAPIS_ITEM_ID, 3));
        });
        let content = |ds: &DropState| {
            packets::SetContainerContent::decode_body(&build_enchant_content_body(ds, conn).unwrap())
                .unwrap()
                .0
        };
        // 未选：power=0 时最高可负担行为第 2 行（required=3，lapis 3 全扣可下行）。
        let preview = content(&ds).slots[enchanting::RESULT_SLOT as usize].clone();
        assert!(preview.enchantments().is_some());
        // 选第 0 行后预览变为该行结果（与纯函数该行一致），取走只扣 1 青金石。
        let cand0 = mc_world::enchanting::candidate_at_slot(
            mc_world::tools::PICKAXES[3].item_id,
            ds.seed(),
            10,
            3,
            0,
            0,
        )
        .unwrap();
        assert!(apply_button(&ds, conn, 0));
        assert!(!apply_button(&ds, conn, 3), "row 3 out of range");
        assert!(!apply_button(&ds, conn, -1));
        let preview0 = content(&ds).slots[enchanting::RESULT_SLOT as usize].clone();
        assert_eq!(
            preview0.enchantments(),
            Some(vec![(cand0.def.holder, cand0.level)]),
            "preview must lock to selected row 0"
        );
        let click = packets::ContainerClick {
            container_id: enchanting::WINDOW_ID,
            state_id: 1,
            slot: enchanting::RESULT_SLOT,
            button: 0,
            click_type: packets::CLICK_PICKUP,
        };
        assert_eq!(apply_click(&ds, conn, &click), (true, true));
        let after = ds.enchant_session(conn).unwrap();
        assert_eq!(after.lapis, Some((enchanting::LAPIS_ITEM_ID, 3 - cand0.lapis_cost)));
        assert!(after.input.is_none());
    }

    /// P113：选中不可负担行时预览为空、取走无操作（不降级到别的行）。
    #[test]
    fn selected_unaffordable_row_shows_nothing_and_take_is_noop() {
        let ds = state();
        let conn = 15u64;
        ds.load_inventory(conn, "EnchantUnaffordable");
        ds.open_enchant(conn, 0, 64, 0);
        ds.with_inventory(conn, |inv| {
            inv.set_total_xp(mc_world::xp::xp_for_level(10));
        });
        ds.with_enchant(conn, |s| {
            s.input = Some(mc_world::inventory_components::StackWithComponents {
                item_id: mc_world::tools::PICKAXES[3].item_id,
                count: 1,
                potion: None,
                components: Vec::new(),
                removed: Vec::new(),
            });
            // 只有 1 青金石：第 2 行（required=3, power=0）不可负担。
            s.lapis = Some((enchanting::LAPIS_ITEM_ID, 1));
            s.selected = Some(2);
        });
        let content =
            packets::SetContainerContent::decode_body(&build_enchant_content_body(&ds, conn).unwrap())
                .unwrap()
                .0;
        assert_eq!(
            content.slots[enchanting::RESULT_SLOT as usize],
            packets::Slot::empty()
        );
        let click = packets::ContainerClick {
            container_id: enchanting::WINDOW_ID,
            state_id: 1,
            slot: enchanting::RESULT_SLOT,
            button: 0,
            click_type: packets::CLICK_PICKUP,
        };
        assert_eq!(apply_click(&ds, conn, &click), (true, false));
        let after = ds.enchant_session(conn).unwrap();
        assert!(after.input.is_some(), "unaffordable take must not consume input");
        assert_eq!(after.lapis, Some((enchanting::LAPIS_ITEM_ID, 1)));
    }

    /// P113：会话 power 进入候选（与 mc-world 同 key 结果一致）。
    #[test]
    fn session_power_drives_preview_candidate() {
        let ds = state();
        let conn = 17u64;
        ds.load_inventory(conn, "EnchantPower");
        ds.with_inventory(conn, |inv| {
            inv.set_total_xp(mc_world::xp::xp_for_level(30));
        });
        open_enchant_gui_with_power(
            &ds,
            conn,
            0,
            64,
            0,
            enchanting::ENCHANTMENT_MENU_TYPE_ID,
            Some(15),
        )
        .unwrap();
        assert_eq!(ds.enchant_session(conn).unwrap().power, 15);
        let pick = mc_world::tools::PICKAXES[3].item_id;
        ds.with_enchant(conn, |s| {
            s.input = Some(mc_world::inventory_components::StackWithComponents {
                item_id: pick,
                count: 1,
                potion: None,
                components: Vec::new(),
                removed: Vec::new(),
            });
            s.lapis = Some((enchanting::LAPIS_ITEM_ID, 64));
        });
        let content =
            packets::SetContainerContent::decode_body(&build_enchant_content_body(&ds, conn).unwrap())
                .unwrap()
                .0;
        let want = mc_world::enchanting::best_affordable_candidate(pick, ds.seed(), 30, 64, 15)
            .expect("power15 candidate affordable at 30/64");
        let preview = content.slots[enchanting::RESULT_SLOT as usize].clone();
        assert_eq!(preview.enchantments(), Some(vec![(want.def.holder, want.level)]));
        // 刷新 power 回 0 后预览随之变化为 power0 的最高行（会话级刷新入口）。
        assert!(ds.refresh_enchant_power(conn, 0));
        let want0 = mc_world::enchanting::best_affordable_candidate(pick, ds.seed(), 30, 64, 0)
            .expect("power0 candidate");
        let content0 =
            packets::SetContainerContent::decode_body(&build_enchant_content_body(&ds, conn).unwrap())
                .unwrap()
                .0;
        assert_eq!(
            content0.slots[enchanting::RESULT_SLOT as usize].enchantments(),
            Some(vec![(want0.def.holder, want0.level)])
        );
    }

    #[test]
    fn clicks_from_other_windows_are_not_handled() {
        let ds = state();
        let conn = 11u64;
        ds.load_inventory(conn, "OtherWin");
        let click = packets::ContainerClick {
            container_id: 6,
            state_id: 1,
            slot: 2,
            button: 0,
            click_type: packets::CLICK_PICKUP,
        };
        assert_eq!(apply_click(&ds, conn, &click), (false, false));
    }
}
