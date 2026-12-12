//! anvil: P127 铁砧窗口 10（menu=`anvil`=8，双源见
//! `mc_protocol::packets::ANVIL_MENU_TYPE_ID` 头注）的服务端权威
//! ClickContainer 处理。
//!
//! 槽位（vanilla `AnvilMenu` / Pumpkin 26.3 handler 同序）：0 输入、
//! 1 附加（同种件或修理材料）、2 结果、3..=38 背包镜像。纯逻辑（合并公式、
//! 材料表、XP 基础价、附魔冲突拒绝）在 `mc_world::anvil`，本文件只管
//! 开窗/点击/取件/关窗与等级门槛叠加。
//!
//! 结算时序（与附魔台 P113 同权威口径）：
//! - **预览不消耗**：结果槽恒为纯函数 `(左,右,玩家等级)` 重算；
//! - **取走才扣料**：PICKUP/QUICK_MOVE 取结果时才扣左件 1（两类皆然）、
//!   右件按类扣（合并 1 / 材料按 `units`），并扣经验等级后由调用方补
//!   发 `SetExperience(0x69)`（复用 P106 路径）；
//! - **经验不足结果槽为空、取走无操作**（输入/材料/XP 全不动）；
//! - 取走前先验结果放得下（光标空或背包有同配空位），放不下则无操作
//!   （不吞产物，优于附魔台旧口径的直接入库丢弃余量）。
//!
//! 关窗/断线口径（沿用现有会话惯例，写明以免误读）：
//! - **关窗**（C2S container_close 窗口 10）：两槽退回背包（余量进空
//!   光标；再放不下则整段放回会话并重落盘，绝不吞物），会话与快照删除，
//!   未取结果自然消失（结果从不落盘）；
//! - **断线**（P113 模式）：会话按 `anvil|owner|pos` 落盘、内存会话清掉，
//!   重进同坐标右键恢复两槽；结果槽不落盘、重算得到。输入因此不是
//!   “退回背包”而是留在原砧快照（与附魔/锻造等会话断线口径一致）。
//!
//! 开关 `NetConfig::with_anvil_repair` 库默认关：关时连接层不进入本模块
//! 任何路径（不发 0x3c/0x12，窗口 10 的 click 原样忽略），既有包流逐字不变。
//! 改名（rename）与附魔书应用不在 v1：对应组合预览恒空（见 mc-world 头注）。

use crate::broadcast::QueuedPacket;
use crate::drop_state::DropState;
use mc_protocol::packets;
use mc_world::anvil;
use mc_world::inventory_components::StackWithComponents;
use mc_world::xp;

/// 界面标题（纯文本，OpenScreen 无名 StringTag 口径与其它窗口一致，P57 前科）。
pub const ANVIL_GUI_TITLE: &str = "Anvil";

/// 窗口槽 3..=38 -> 玩家槽 9..=44（win+6）。
pub(crate) fn inv_slot(window_slot: i16) -> Option<i16> {
    match window_slot {
        anvil::INV_BEGIN..=anvil::INV_END => Some(window_slot + 6),
        _ => None,
    }
}

/// 会话当前预览：纯函数结果再叠等级门槛（不足 → 空，与取走同一判定）。
fn session_outcome(
    session: &crate::drop_state::AnvilSession,
    player_level: i32,
) -> Option<anvil::AnvilOutcome> {
    let input = session.input.as_ref()?;
    let additional = session.additional.as_ref()?;
    let outcome = anvil::anvil_outcome(input, additional)?;
    anvil::affordable(&outcome, player_level).then_some(outcome)
}

/// 扣经验等级（保留当前等级内进度）：`total' = xp_for_level(lvl-cost) + 进度余量`。
fn deduct_xp_levels(inv: &mut mc_world::PlayerInventory, levels: i32) {
    let level = inv.xp_level();
    let total = inv.total_xp();
    let progress = (total - xp::xp_for_level(level)).max(0);
    inv.set_total_xp(xp::xp_for_level((level - levels).max(0)) + progress);
}

/// 组铁砧全量同步包（0x12）：槽 0 输入、1 附加、2 结果（皆带组件）、3..=38 背包。
pub fn build_anvil_content_body(ds: &DropState, conn: u64) -> Option<Vec<u8>> {
    let session = ds.anvil_session(conn)?;
    let (slots, carried, state, player_level) = ds.with_inventory(conn, |inv| {
        (
            inv.to_protocol_slots(),
            inv.cursor_slot(),
            inv.next_state(),
            inv.xp_level(),
        )
    })?;
    let mut window_slots = vec![packets::Slot::empty(); anvil::INV_END as usize + 1];
    if let Some(stack) = &session.input {
        window_slots[anvil::INPUT_SLOT as usize] = stack.to_protocol_slot();
    }
    if let Some(stack) = &session.additional {
        window_slots[anvil::ADDITIONAL_SLOT as usize] = stack.to_protocol_slot();
    }
    if let Some(out) = session_outcome(&session, player_level) {
        window_slots[anvil::RESULT_SLOT as usize] = out.stack.to_protocol_slot();
    }
    for w in anvil::INV_BEGIN..=anvil::INV_END {
        if let Some(p) = inv_slot(w) {
            window_slots[w as usize] = slots[p as usize].clone();
        }
    }
    let mut body = Vec::new();
    packets::SetContainerContent {
        window_id: anvil::WINDOW_ID,
        state_id: state,
        slots: window_slots,
        carried,
    }
    .encode_body(&mut body);
    Some(body)
}

/// Open Screen 0x3c 包体（menu=8）。
pub fn build_open_screen_body(menu_id: i32) -> Vec<u8> {
    let mut body = Vec::new();
    packets::OpenScreen {
        window_id: anvil::WINDOW_ID,
        menu_type: menu_id,
        title: ANVIL_GUI_TITLE.into(),
    }
    .encode_body(&mut body);
    body
}

/// 打开铁砧 GUI：登记会话 -> `Open Screen(0x3c)` + `Content(0x12)`，
/// 与附魔/锻造同序（无 ContainerData：本服 v1 不发 0x13 属性修价灰显，
/// 服务端预览为空即权威，见模块头）。
pub fn open_anvil_gui(
    ds: &DropState,
    conn: u64,
    x: i32,
    y: i32,
    z: i32,
    menu_id: i32,
) -> Option<Vec<QueuedPacket>> {
    if ds.with_inventory(conn, |_| ()).is_none() {
        return None;
    }
    ds.open_anvil(conn, x, y, z);
    let content = build_anvil_content_body(ds, conn)?;
    Some(vec![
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

/// 组件感知的「光标 <-> 会话槽」拾取（左键整栈交换 / 右键放 1 或拿半），
/// 与附魔台 `swap_with_cursor` 同语义（本窗两输入槽不限制物品种类：
/// 可用性由预览纯函数判定，vanilla 两槽同为 NormalSlot）。
fn swap_with_cursor(
    cursor: &mut Option<StackWithComponents>,
    target: &mut Option<StackWithComponents>,
    button: i8,
) {
    if button == 0 {
        std::mem::swap(cursor, target);
    } else if let Some(c) = cursor.clone() {
        if target
            .as_ref()
            .map(|t| {
                t.item_id == c.item_id
                    && t.components == c.components
                    && t.removed == c.removed
                    && t.potion == c.potion
            })
            .unwrap_or(true)
        {
            let mut t = target.take().unwrap_or(StackWithComponents {
                item_id: c.item_id,
                count: 0,
                potion: c.potion,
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

/// 两槽之一 SHIFT 退回背包（放不下部分留槽）；返回是否动过料。
fn return_slot_to_inventory(
    ds: &DropState,
    conn: u64,
    session: &mut crate::drop_state::AnvilSession,
    which_input: bool,
) {
    let slot = if which_input {
        &mut session.input
    } else {
        &mut session.additional
    };
    let Some(stack) = slot.take() else { return };
    ds.with_inventory(conn, |inv| {
        let left = inv.add_item_with_components(
            stack.item_id,
            stack.count,
            stack.potion,
            &stack.components,
            &stack.removed,
        );
        if left > 0 {
            *slot = Some(StackWithComponents {
                count: left,
                ..stack
            });
        }
    });
}

/// 取结果：定格预览 -> 验等级/落点 -> 扣料（左 1、右按类）+ 扣 XP +
/// 产物进光标/背包。返回 (已处理, 经验变化)；不可取时 (true, false) 无操作。
fn take_result(ds: &DropState, conn: u64, click: &packets::ContainerClick) -> (bool, bool) {
    let taken = ds.with_anvil(conn, |session| {
        let player_level = ds.with_inventory(conn, |inv| inv.xp_level()).unwrap_or(0);
        let outcome = session_outcome(session, player_level)?;
        // 落点预检：光标空（PICKUP 直接接管）或背包有同配空位（QUICK_MOVE
        // 必须进背包）。两者皆无则整单无操作，预览保留。
        let stack = outcome.stack.clone();
        let can_place = ds.with_inventory(conn, |inv| {
            (click.click_type == packets::CLICK_PICKUP && inv.cursor().is_none())
                || inv.free_slots_for_with_components(
                    stack.item_id,
                    stack.potion,
                    &stack.components,
                    &stack.removed,
                    stack.count,
                ) >= stack.count
        });
        if can_place != Some(true) {
            return None;
        }
        // 扣料：左件恒扣 1；右件合并扣 1、材料扣 units。
        let input = session.input.take()?;
        session.input = (input.count > 1).then_some(StackWithComponents {
            count: input.count - 1,
            ..input
        });
        let additional = session.additional.take()?;
        let right_cost = match outcome.kind {
            anvil::AnvilKind::Merge => 1,
            anvil::AnvilKind::Material { units } => units,
        };
        session.additional = (additional.count > right_cost).then_some(StackWithComponents {
            count: additional.count - right_cost,
            ..additional
        });
        ds.with_inventory(conn, |inv| {
            deduct_xp_levels(inv, outcome.xp_levels);
            if inv.cursor().is_none() && click.click_type == packets::CLICK_PICKUP {
                inv.set_cursor_with_components(Some(outcome.stack));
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
        Some(outcome.xp_levels > 0)
    });
    match taken {
        Some(Some(xp_changed)) => (true, xp_changed),
        // 无会话/无预览/等级不足/放不下：都属已处理无操作（窗内不外溢）。
        _ => (true, false),
    }
}

/// 铁砧点击（C2S 0x12，窗口 10）。返回 (已处理, 经验变化)。
pub fn apply_click(ds: &DropState, conn: u64, click: &packets::ContainerClick) -> (bool, bool) {
    if click.container_id != anvil::WINDOW_ID {
        return (false, false);
    }
    match click.slot {
        anvil::RESULT_SLOT => {
            if matches!(
                click.click_type,
                packets::CLICK_PICKUP | packets::CLICK_QUICK_MOVE
            ) {
                take_result(ds, conn, click)
            } else {
                (true, false)
            }
        }
        anvil::INPUT_SLOT | anvil::ADDITIONAL_SLOT => {
            let which_input = click.slot == anvil::INPUT_SLOT;
            match click.click_type {
                packets::CLICK_PICKUP => {
                    ds.with_anvil(conn, |session| {
                        ds.with_inventory(conn, |inv| {
                            let mut cursor = inv.cursor_with_components();
                            let target = if which_input {
                                &mut session.input
                            } else {
                                &mut session.additional
                            };
                            swap_with_cursor(&mut cursor, target, click.button);
                            inv.set_cursor_with_components(cursor);
                        });
                    });
                    (true, false)
                }
                packets::CLICK_QUICK_MOVE => {
                    ds.with_anvil(conn, |session| {
                        return_slot_to_inventory(ds, conn, session, which_input);
                    });
                    (true, false)
                }
                // THROW/CLONE/SWAP/QUICK_CRAFT 等：两槽不出料（关窗退料
                // 或 SHIFT 退背包是本服 v1 的正规回收路径）。
                _ => (true, false),
            }
        }
        _ => {
            if let Some(p) = inv_slot(click.slot) {
                // 背包 SHIFT：可损耗件优先进左槽；同种件/合法修理材料
                // 在左槽有料且右槽空时进右槽；其余走窗口 0 原语义。
                if click.click_type == packets::CLICK_QUICK_MOVE {
                    let moved = ds
                        .with_inventory(conn, |inv| inv.get_with_components(p as usize))
                        .flatten();
                    if let Some(stack) = moved {
                        let placed = ds.with_anvil(conn, |session| {
                            let damageable =
                                mc_world::tool_durability::max_damage_for(&stack).is_some();
                            if damageable && session.input.is_none() {
                                session.input = Some(stack.clone());
                                return true;
                            }
                            if session.additional.is_none() {
                                if let Some(left) = &session.input {
                                    if stack.item_id == left.item_id
                                        || anvil::is_repair_material_for(
                                            left.item_id,
                                            stack.item_id,
                                        )
                                    {
                                        session.additional = Some(stack.clone());
                                        return true;
                                    }
                                }
                            }
                            false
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

/// 关窗（C2S container_close 窗口 10，调用点在 login_route mod）：
/// 两槽退回背包 -> 余量进空光标 -> 仍放不下的部分放回原会话并重落盘
/// （退不下即不关窗，不吞物）。返回是否处理了会话（无会话 = false）。
/// 调用方随后刷背包全量（物品回包了，客户端要看见）。
pub fn close_anvil_gui(ds: &DropState, conn: u64) -> bool {
    // 无背包（未正常进 Play）时先别摘会话：摘了无处退料会吞物。
    if ds.with_inventory(conn, |_| ()).is_none() {
        return false;
    }
    let Some((pos, left, right)) = ds.close_anvil(conn) else {
        return false;
    };
    let mut leftovers: Vec<StackWithComponents> = Vec::new();
    ds.with_inventory(conn, |inv| {
        for stack in [left, right].into_iter().flatten() {
            let remaining = inv.add_item_with_components(
                stack.item_id,
                stack.count,
                stack.potion,
                &stack.components,
                &stack.removed,
            );
            if remaining > 0 {
                let rest = StackWithComponents {
                    count: remaining,
                    ..stack
                };
                if inv.cursor().is_none() {
                    inv.set_cursor_with_components(Some(rest));
                } else {
                    leftovers.push(rest);
                }
            }
        }
    });
    if !leftovers.is_empty() {
        ds.open_anvil(conn, pos.0, pos.1, pos.2);
        let mut it = leftovers.into_iter();
        ds.with_anvil(conn, |session| {
            if session.input.is_none() {
                session.input = it.next();
            }
            if session.additional.is_none() {
                session.additional = it.next();
            }
        });
        if let Some(owner) = ds.session_owner(conn) {
            ds.persist_anvil_session(conn, &owner);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn state() -> DropState {
        DropState::new(
            PathBuf::from(std::env::temp_dir().join(format!("mc-anvil-ut-{}", std::process::id()))),
            777,
        )
    }

    fn pick(name: &str, damage: i32) -> StackWithComponents {
        let item_id = mc_registry::item_id(&format!("minecraft:{name}")).unwrap() as i32;
        let mut s = StackWithComponents {
            item_id,
            count: 1,
            potion: None,
            components: Vec::new(),
            removed: Vec::new(),
        };
        s.set_damage(Some(damage));
        s
    }

    fn click(slot: i16, ty: u8) -> packets::ContainerClick {
        packets::ContainerClick {
            container_id: anvil::WINDOW_ID,
            state_id: 1,
            slot,
            button: 0,
            click_type: ty,
        }
    }

    fn content(ds: &DropState, conn: u64) -> packets::SetContainerContent {
        packets::SetContainerContent::decode_body(&build_anvil_content_body(ds, conn).unwrap())
            .unwrap()
            .0
    }

    fn open_with(ds: &DropState, conn: u64, left: StackWithComponents, right: StackWithComponents) {
        ds.load_inventory(conn, "AnvilUT");
        ds.with_inventory(conn, |inv| inv.set_total_xp(mc_world::xp::xp_for_level(10)));
        open_anvil_gui(ds, conn, 0, 64, 0, anvil::ANVIL_MENU_TYPE_ID).unwrap();
        ds.with_anvil(conn, |s| {
            s.input = Some(left);
            s.additional = Some(right);
        });
    }

    #[test]
    fn window_slot_mapping_and_open_packets() {
        assert_eq!(anvil::WINDOW_ID, 10);
        assert_eq!(inv_slot(3), Some(9));
        assert_eq!(inv_slot(38), Some(44));
        assert_eq!(inv_slot(2), None);
        let ds = state();
        let conn = 7u64;
        ds.load_inventory(conn, "AnvilOpen");
        let pkts = open_anvil_gui(&ds, conn, 0, 64, 0, anvil::ANVIL_MENU_TYPE_ID).unwrap();
        assert_eq!(pkts.len(), 2, "open is OpenScreen + Content only");
        assert_eq!(pkts[0].id, packets::PLAY_OPEN_SCREEN_S2C_ID);
        assert_eq!(pkts[1].id, packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID);
        let open = packets::OpenScreen::decode_body(&pkts[0].body).unwrap().0;
        assert_eq!(
            (open.window_id, open.menu_type),
            (10, 8),
            "window 10 / menu anvil=8 (dual-source)"
        );
        assert_eq!(open.title, "Anvil");
        // 标题无名 StringTag（P57 前科）：两 VarInt 后直接 0x08 类型字节、无根名。
        assert_eq!(
            pkts[0].body[2], 0x08,
            "unnamed string tag, no 2-byte root name"
        );
        let c = content(&ds, conn);
        assert_eq!(c.slots.len(), 39);
        assert_eq!(c.slots[anvil::RESULT_SLOT as usize], packets::Slot::empty());
    }

    #[test]
    fn merge_preview_no_consume_take_consumes_both_and_xp() {
        let ds = state();
        let conn = 9u64;
        open_with(
            &ds,
            conn,
            pick("diamond_sword", 500),
            pick("diamond_sword", 500),
        );
        // 预览：max 1561 两件各剩 1061 + 187 加成 → 满，即 damage 0；不扣料。
        let before = content(&ds, conn);
        let result = before.slots[anvil::RESULT_SLOT as usize].clone();
        assert_eq!(
            result.damage(),
            Some(0),
            "merge gold: 1061+1061+187 clamp to full"
        );
        let s = ds.anvil_session(conn).unwrap();
        assert!(
            s.input.is_some() && s.additional.is_some(),
            "preview must not consume inputs"
        );
        let before_xp = ds.with_inventory(conn, |inv| inv.total_xp()).unwrap();
        let before_level = ds.with_inventory(conn, |inv| inv.xp_level()).unwrap();
        // 取走：双槽各扣 1（皆空），产物进光标，扣 2 级。
        assert_eq!(
            apply_click(&ds, conn, &click(2, packets::CLICK_PICKUP)),
            (true, true)
        );
        let s = ds.anvil_session(conn).unwrap();
        assert!(
            s.input.is_none() && s.additional.is_none(),
            "take consumes both inputs"
        );
        let after_level = ds.with_inventory(conn, |inv| inv.xp_level()).unwrap();
        assert_eq!(after_level, before_level - 2, "merge costs 2 levels");
        assert!(ds.with_inventory(conn, |inv| inv.total_xp()).unwrap() < before_xp);
        let carried = ds
            .with_inventory(conn, |inv| inv.cursor_with_components())
            .flatten()
            .unwrap();
        assert_eq!(carried.damage(), Some(0));
        assert_eq!(carried.count, 1);
    }

    #[test]
    fn xp_insufficient_result_empty_and_take_is_noop() {
        let ds = state();
        let conn = 11u64;
        open_with(
            &ds,
            conn,
            pick("iron_pickaxe", 200),
            pick("iron_pickaxe", 200),
        );
        // 压到 1 级（合并价 2）：预览必空、取走无操作、料/XP 不动。
        ds.with_inventory(conn, |inv| inv.set_total_xp(mc_world::xp::xp_for_level(1)));
        assert_eq!(
            content(&ds, conn).slots[anvil::RESULT_SLOT as usize],
            packets::Slot::empty()
        );
        assert_eq!(
            apply_click(&ds, conn, &click(2, packets::CLICK_PICKUP)),
            (true, false)
        );
        let s = ds.anvil_session(conn).unwrap();
        assert!(
            s.input.is_some() && s.additional.is_some(),
            "insufficient xp must not consume"
        );
        assert_eq!(ds.with_inventory(conn, |inv| inv.xp_level()), Some(1));
    }

    #[test]
    fn material_take_consumes_units_and_xp() {
        let ds = state();
        let conn = 13u64;
        let mut ingots = pick("iron_ingot", 0);
        ingots.components.clear();
        ingots.count = 4;
        open_with(&ds, conn, pick("iron_pickaxe", 125), ingots);
        // 铁镐 max 250、每单位 62：125 损需 3 单位；预览不扣料。
        let preview = content(&ds, conn).slots[anvil::RESULT_SLOT as usize].clone();
        assert_eq!(preview.damage(), Some(0), "125 - 3*62 clamps to 0");
        assert_eq!(ds.anvil_session(conn).unwrap().additional.unwrap().count, 4);
        assert_eq!(
            apply_click(&ds, conn, &click(2, packets::CLICK_PICKUP)),
            (true, true)
        );
        let s = ds.anvil_session(conn).unwrap();
        assert!(s.input.is_none(), "left tool consumed");
        assert_eq!(s.additional.map(|a| a.count), Some(1), "4 - 3 units used");
        assert_eq!(
            ds.with_inventory(conn, |inv| inv.xp_level()),
            Some(10 - 3),
            "1 level per unit"
        );
    }

    #[test]
    fn enchant_conflict_rejects_merge() {
        let ds = state();
        let conn = 15u64;
        let mut a = pick("diamond_sword", 500);
        mc_world::enchanting::write_enchantment(&mut a, mc_world::enchanting::FORTUNE_HOLDER, 3);
        let mut b = a.clone();
        // 同附魔不同等级 → 拒绝（见 mc_world::anvil::merge_enchant_conflict）。
        mc_world::enchanting::write_enchantment(&mut b, mc_world::enchanting::FORTUNE_HOLDER, 2);
        open_with(&ds, conn, a, b);
        assert_eq!(
            content(&ds, conn).slots[anvil::RESULT_SLOT as usize],
            packets::Slot::empty(),
            "conflicting enchant merge must preview nothing"
        );
        assert_eq!(
            apply_click(&ds, conn, &click(2, packets::CLICK_PICKUP)),
            (true, false)
        );
        assert!(
            ds.anvil_session(conn).unwrap().input.is_some(),
            "rejected take keeps inputs"
        );
    }

    #[test]
    fn close_returns_inputs_to_backpack() {
        let ds = state();
        let conn = 17u64;
        open_with(
            &ds,
            conn,
            pick("iron_pickaxe", 200),
            pick("iron_pickaxe", 100),
        );
        assert!(close_anvil_gui(&ds, conn));
        assert!(ds.anvil_session(conn).is_none(), "session gone after close");
        let found = ds
            .with_inventory(conn, |inv| {
                (9..=44)
                    .filter_map(|i| inv.get_with_components(i))
                    .map(|s| (s.item_id, s.damage()))
                    .collect::<Vec<_>>()
            })
            .unwrap();
        let pick_id = pick("iron_pickaxe", 0).item_id;
        let damages: Vec<Option<i32>> = found
            .iter()
            .filter(|(id, _)| *id == pick_id)
            .map(|(_, d)| *d)
            .collect();
        assert_eq!(
            damages.len(),
            2,
            "both tools returned to backpack, got {found:?}"
        );
        assert!(damages.contains(&Some(200)) && damages.contains(&Some(100)));
        // 再关一次无会话 → false（不重复退料）。
        assert!(!close_anvil_gui(&ds, conn));
    }

    /// 断线恢复：redb 落盘后重进同坐标右键，结果纯函数重算得到（金例同上）。
    #[test]
    fn disconnect_reopen_restores_slots_and_recomputes_result() {
        use std::sync::Arc;
        let dir = std::env::temp_dir().join(format!(
            "mc-anvil-redb-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Arc::new(mc_world::store::WorldStore::open(&dir, 777).unwrap());
        let ds = DropState::with_store(dir.clone(), 777, Some(store));
        let uuid = "550e8400-e29b-41d4-a716-4466554400b1";
        ds.load_inventory_with_uuid(21, "AnvilDr", uuid);
        ds.with_inventory(21, |inv| inv.set_total_xp(mc_world::xp::xp_for_level(10)));
        let _ = open_anvil_gui(&ds, 21, 8, 64, 8, anvil::ANVIL_MENU_TYPE_ID).unwrap();
        ds.with_anvil(21, |s| {
            s.input = Some(pick("diamond_sword", 500));
            s.additional = Some(pick("diamond_sword", 500));
        });
        ds.unload_inventory(21, "AnvilDr");
        assert!(ds.anvil_session(21).is_none());
        // 重连：级 10 的背包读盘恢复；同坐标右键恢复两槽 + 预览重算。
        ds.load_inventory_with_uuid(22, "AnvilDr", uuid);
        let _ = open_anvil_gui(&ds, 22, 8, 64, 8, anvil::ANVIL_MENU_TYPE_ID).unwrap();
        let s = ds.anvil_session(22).expect("restored");
        assert_eq!(s.input.map(|i| i.damage()), Some(Some(500)));
        let result = content(&ds, 22).slots[anvil::RESULT_SLOT as usize].clone();
        assert_eq!(
            result.damage(),
            Some(0),
            "recomputed preview after reconnect"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clicks_from_other_windows_are_not_handled() {
        let ds = state();
        let conn = 23u64;
        ds.load_inventory(conn, "AnvilOther");
        let c = packets::ContainerClick {
            container_id: 13,
            state_id: 1,
            slot: 2,
            button: 0,
            click_type: packets::CLICK_PICKUP,
        };
        assert_eq!(apply_click(&ds, conn, &c), (false, false));
    }
}
