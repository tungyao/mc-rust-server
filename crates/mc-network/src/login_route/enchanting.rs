//! enchanting: P106 附魔台窗口 13（menu=13）的服务端权威 ClickContainer 处理。
//!
//! 槽位（26.3 `EnchantmentMenu` 简化口径）：0 输入、1 青金石、2 结果、3..=38 背包镜像。
//! 结果槽带 `enchantments` 组件 + glint=true；取结果时扣 1 输入 + 青金石 + 经验。
//! 附魔选择/消耗口径见 `mc_world::enchanting` 模块头（简化并在报告列偏差）。
//! 开关 `NetConfig::with_enchant_table` 默认关：关时不发 0x3c/0x12，click 原样忽略。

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
    if let Some(input) = &session.input {
        if let Some(out) = enchanting::result_for(
            input,
            session.lapis.map(|(_, c)| c).unwrap_or(0),
            player_level,
            ds.seed(),
        ) {
            window_slots[enchanting::RESULT_SLOT as usize] = out.stack.to_protocol_slot();
        }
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
pub fn open_enchant_gui(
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
    ds.open_enchant(conn, x, y, z);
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
        let lapis = session.lapis.map(|(_, c)| c).unwrap_or(0);
        let Some(input) = session.input.clone() else {
            return None;
        };
        let outcome = enchanting::result_for(&input, lapis, player_level, seed)?;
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
