//! equipment: P89 可见玩家装备同步服务端落点（只兼容 26.3/777）。
//!
//! 口径（最小可用，不做全量事件表；字段含义见
//! `mc_protocol::packets::play_equipment`，包号/布局 Pumpkin 真源 + wiki +
//! data/777 三方确认）：
//! - 背包槽位 → 装备槽位（wiki `Player Inventory` + `EquipmentSlot` 声明顺序双确认）：
//!   背包 5=头盔→HEAD(5)、6=胸甲→CHEST(4)、7=护腿→LEGS(3)、8=靴子→FEET(2)、
//!   45=副手→OFFHAND(1)、选中快捷栏→MAINHAND(0)。BODY(6)/SADDLE(7) 无背包槽位，
//!   仅协议保留可解，无生产发送方。
//! - 单槽更新（换主手/穿脱单件）：`SetEquipment{entity, [(slot, Slot)]}` 单项包，
//!   空 Slot 照发（卸下即清零，客户端清渲染）；经 `hub.broadcast` 视距扇出
//!   （`except` = 操作者，Ack 只回本人；与 0x08/挖掘动画同口径）。
//! - Join 互补（记分板补齐之后、能力直补之前，不插既有包序）：新人收视距内旧人
//!   当前装备（每人一个多项包，只含非空槽，全空零包），旧人收新人当前装备
//!   （一个多项包视距扇出，全空零包）。开关 `equipment` 默认关，旧包流逐字节不变。
//!
//! 残留：BODY/SADDLE 生产发送方（无背包槽位）；创造槽/其它窗口改背包的 held 联动
//! （仅窗口 0 + C2S 0x36 两处触发，其它窗口改 held 暂不扇出，后续按需扩展）；
//! 换目标/断线无需清装备（RemoveEntities 已清整实体，客户端一并清渲染）。

use crate::broadcast::{chunk_in_view, chunk_of_pos, BroadcastHub};
use crate::drop_state::DropState;
use mc_protocol::packets::{self, EquipmentSlot, SetEquipment, Slot};

/// 背包盔甲槽 → 装备槽位（wiki Player Inventory 5-8 = head/chest/legs/feet）。
pub fn inv_slot_to_equipment(inv_idx: usize) -> Option<EquipmentSlot> {
    match inv_idx {
        5 => Some(EquipmentSlot::Helmet),
        6 => Some(EquipmentSlot::Chestplate),
        7 => Some(EquipmentSlot::Leggings),
        8 => Some(EquipmentSlot::Boots),
        45 => Some(EquipmentSlot::OffHand),
        _ => None,
    }
}

/// 背包 6 个可见槽位（头/胸/腿/靴/副手 + 选中主手）：快照用下标表。
/// 主手下标需按选中动态算，调用方用 `selected_slot_index` 另取。
pub const ARMOR_INV_INDICES: [usize; 5] = [5, 6, 7, 8, 45];

/// 当前主手装备项（选中快捷栏槽，含组分；空手为空 Slot 照发不清跳）。
pub fn held_entry(drops: &DropState, conn: u64) -> Option<(EquipmentSlot, Slot)> {
    drops.with_inventory(conn, |inv| {
        let idx = inv.selected_slot_index();
        (EquipmentSlot::MainHand, inv.protocol_slot(idx))
    })
}

/// 当前全量可见装备（主手 + 四甲 + 副手，**只含非空槽**；全空返回空 Vec，调用方零包跳过）。
/// Join 互补用：新人默认空渲染与缺项一致，无需显式清零。
pub fn snapshot_entries(drops: &DropState, conn: u64) -> Vec<(EquipmentSlot, Slot)> {
    let Some(v) = drops.with_inventory(conn, |inv| {
        let mut out = Vec::new();
        let held_idx = inv.selected_slot_index();
        let held = inv.protocol_slot(held_idx);
        if !held.is_empty() {
            out.push((EquipmentSlot::MainHand, held));
        }
        for &idx in &ARMOR_INV_INDICES {
            let s = inv.protocol_slot(idx);
            if s.is_empty() {
                continue;
            }
            let slot = inv_slot_to_equipment(idx).expect("armor table must map");
            out.push((slot, s));
        }
        out
    }) else {
        return Vec::new();
    };
    v
}

/// 单槽视距扇出（`except` = 操作者本人；无对外实体 id 时零包返回 false）。
pub fn broadcast_single(hub: &BroadcastHub, actor: u64, slot: EquipmentSlot, item: Slot) -> bool {
    let Some(state) = hub.player_state(actor) else {
        return false;
    };
    let mut body = Vec::new();
    SetEquipment::single(state.entity_id, slot, item).encode_body(&mut body);
    let chunk = chunk_of_pos(state.pos);
    hub.broadcast(actor, chunk, packets::PLAY_SET_EQUIPMENT_S2C_ID, &body);
    true
}

/// 换主手联动：当前选中槽快照即发（含空手清零），视距扇出。
pub fn broadcast_held_change(hub: &BroadcastHub, drops: &DropState, actor: u64) -> bool {
    let Some((slot, item)) = held_entry(drops, actor) else {
        return false;
    };
    broadcast_single(hub, actor, slot, item)
}

/// 背包单槽联动（盔甲 5-8 / 副手 45 / 主手下标）：快照当前值即发（含空清零）。
/// 非装备槽（合成/主包/快捷栏非选中）返回 false，无操作。
pub fn broadcast_inv_change(
    hub: &BroadcastHub,
    drops: &DropState,
    actor: u64,
    inv_idx: usize,
) -> bool {
    // 主手下标是动态的：命中选中槽即按 MAINHAND 发。
    let is_held = drops
        .with_inventory(actor, |inv| inv.selected_slot_index() == inv_idx)
        .unwrap_or(false);
    if is_held {
        return broadcast_held_change(hub, drops, actor);
    }
    let Some(slot) = inv_slot_to_equipment(inv_idx) else {
        return false;
    };
    let Some(item) = drops.with_inventory(actor, |inv| inv.protocol_slot(inv_idx)) else {
        return false;
    };
    broadcast_single(hub, actor, slot, item)
}

/// Join 互补（记分板补齐之后调用，不插既有包序；开关由 `PlayOptions.equipment` 控制）：
/// 1. 视距内旧人当前装备逐人打成**一个**多项包，只 unicast 给新人（全空零包）；
/// 2. 新人当前装备打成一个多项包，视距扇出给旧人（全空零包）。
/// 无 drops/hub/对外实体时零包，不阻断 Join。
pub fn send_join_equipment(hub: &BroadcastHub, drops: &DropState, newcomer: u64) {
    let Some(new_state) = hub.player_state(newcomer) else {
        return;
    };
    let Some((new_pos, new_radius)) = hub.conn_pos(newcomer) else {
        return;
    };
    let new_chunk = chunk_of_pos(new_pos);
    // 1. 旧人 → 新人（视距内才补；每人一个多项包；全空跳过）。
    for (conn, state) in hub.player_states() {
        if conn == newcomer {
            continue;
        }
        let old_chunk = chunk_of_pos(state.pos);
        if !chunk_in_view(chunk_of_pos(new_pos), new_radius, old_chunk) {
            continue;
        }
        let entries = snapshot_entries(drops, conn);
        if entries.is_empty() {
            continue;
        }
        let mut body = Vec::new();
        SetEquipment {
            entity_id: state.entity_id,
            entries,
        }
        .encode_body(&mut body);
        hub.unicast(newcomer, packets::PLAY_SET_EQUIPMENT_S2C_ID, body);
    }
    // 2. 新人 → 旧人（视距扇出；全空零包）。
    let new_entries = snapshot_entries(drops, newcomer);
    if new_entries.is_empty() {
        return;
    }
    let mut body = Vec::new();
    SetEquipment {
        entity_id: new_state.entity_id,
        entries: new_entries,
    }
    .encode_body(&mut body);
    hub.broadcast(
        newcomer,
        new_chunk,
        packets::PLAY_SET_EQUIPMENT_S2C_ID,
        &body,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PlayerEntityState;

    fn enable(hub: &BroadcastHub, conn: u64, id: i32, pos: (f64, f64, f64)) {
        hub.enable_player(
            conn,
            PlayerEntityState {
                entity_id: id,
                uuid: id as u128,
                pos,
                yaw: 0.0,
                pitch: 0.0,
            },
        );
    }

    fn hub_pair() -> (
        BroadcastHub,
        crossbeam_channel::Receiver<crate::QueuedPacket>,
        crossbeam_channel::Receiver<crate::QueuedPacket>,
    ) {
        let hub = BroadcastHub::new();
        let (atx, arx) = crossbeam_channel::unbounded();
        let (btx, brx) = crossbeam_channel::unbounded();
        hub.register(1, atx, 2, (0.0, 64.0, 0.0));
        hub.register(2, btx, 2, (1.0, 64.0, 0.0));
        enable(&hub, 1, 1_000_000_001, (0.0, 64.0, 0.0));
        enable(&hub, 2, 1_000_000_002, (1.0, 64.0, 0.0));
        (hub, arx, brx)
    }

    fn test_drops(tag: &str) -> DropState {
        let dir = std::env::temp_dir().join(format!("mc-p89-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        DropState::new(dir, mc_world::DEFAULT_SEED)
    }

    fn ensure_inv(ds: &DropState, conn: u64) {
        // with_inventory None → 先 load（新背包+石头开局），保证条目存在。
        if ds.with_inventory(conn, |_| ()).is_none() {
            ds.load_inventory(conn, &format!("p89-{conn}"));
        }
    }

    #[test]
    fn armor_table_matches_wiki_inventory_order() {
        // wiki Player Inventory 5-8 = head/chest/legs/feet.
        assert_eq!(inv_slot_to_equipment(5), Some(EquipmentSlot::Helmet));
        assert_eq!(inv_slot_to_equipment(6), Some(EquipmentSlot::Chestplate));
        assert_eq!(inv_slot_to_equipment(7), Some(EquipmentSlot::Leggings));
        assert_eq!(inv_slot_to_equipment(8), Some(EquipmentSlot::Boots));
        assert_eq!(inv_slot_to_equipment(45), Some(EquipmentSlot::OffHand));
        assert_eq!(inv_slot_to_equipment(0), None);
        assert_eq!(inv_slot_to_equipment(9), None);
        assert_eq!(inv_slot_to_equipment(36), None);
    }

    #[test]
    fn broadcast_single_fans_out_in_view_only() {
        let (hub, arx, brx) = hub_pair();
        // 主手单槽扇出：视者收到 0x68，操作者/远端收不到。
        let (ctx, crx) = crossbeam_channel::unbounded();
        hub.register(3, ctx, 2, (900.0, 64.0, 900.0));
        let item = Slot {
            components: Vec::new(),
            removed: Vec::new(),
            count: 1,
            item_id: 55,
            potion: None,
        };
        assert!(broadcast_single(
            &hub,
            1,
            EquipmentSlot::MainHand,
            item.clone()
        ));
        assert!(
            arx.try_recv().is_err(),
            "operator must not receive own equipment"
        );
        assert!(
            crx.try_recv().is_err(),
            "far conn must not receive view equipment"
        );
        let pkt = brx.try_recv().unwrap();
        assert_eq!(pkt.id, packets::PLAY_SET_EQUIPMENT_S2C_ID);
        assert_eq!(pkt.id, 0x68);
        let (v, used) = SetEquipment::decode_body(&pkt.body).unwrap();
        assert_eq!(used, pkt.body.len());
        assert_eq!(v.entity_id, 1_000_000_001);
        assert_eq!(v.entries, vec![(EquipmentSlot::MainHand, item)]);
    }

    #[test]
    fn join_complement_gives_newcomer_old_and_old_newcomer() {
        let hub = BroadcastHub::new();
        let (atx, arx) = crossbeam_channel::unbounded();
        let (btx, brx) = crossbeam_channel::unbounded();
        hub.register(1, atx, 2, (0.0, 64.0, 0.0));
        hub.register(2, btx, 2, (1.0, 64.0, 0.0));
        enable(&hub, 1, 1_000_000_011, (0.0, 64.0, 0.0));
        enable(&hub, 2, 1_000_000_012, (1.0, 64.0, 0.0));
        let ds = test_drops("join");
        ensure_inv(&ds, 1);
        ensure_inv(&ds, 2);
        // 旧人 1 胸甲 + 副手（数量/槽位只验编解码，不验物品合法性）。
        // 先清空开局石头，避免主手干扰计数。
        ds.with_inventory(1, |inv| {
            inv.clear_all();
            inv.set_slot(6, Some((100, 1)));
            inv.set_slot(45, Some((101, 1)));
        });
        // 新人 2 主手石头（选中 0 → 背包 36）。
        ds.with_inventory(2, |inv| {
            inv.clear_all();
            inv.set_slot(36, Some((1, 3)));
        });
        send_join_equipment(&hub, &ds, 2);
        // 新人收到旧人多项包（胸甲 + 副手，无主手空项）。
        let pkt = brx.try_recv().expect("newcomer must receive old equipment");
        assert_eq!(pkt.id, packets::PLAY_SET_EQUIPMENT_S2C_ID);
        let (v, used) = SetEquipment::decode_body(&pkt.body).unwrap();
        assert_eq!(used, pkt.body.len());
        assert_eq!(v.entity_id, 1_000_000_011);
        assert_eq!(v.entries.len(), 2);
        assert!(v.entries.contains(&(
            EquipmentSlot::Chestplate,
            Slot {
                components: Vec::new(),
                removed: Vec::new(),
                count: 1,
                item_id: 100,
                potion: None
            }
        )));
        assert!(v.entries.contains(&(
            EquipmentSlot::OffHand,
            Slot {
                components: Vec::new(),
                removed: Vec::new(),
                count: 1,
                item_id: 101,
                potion: None
            }
        )));
        // 旧人收到新人主手包（单项）。
        let pkt = arx
            .try_recv()
            .expect("old viewer must receive newcomer equipment");
        let (v, used) = SetEquipment::decode_body(&pkt.body).unwrap();
        assert_eq!(used, pkt.body.len());
        assert_eq!(v.entity_id, 1_000_000_012);
        assert_eq!(
            v.entries,
            vec![(
                EquipmentSlot::MainHand,
                Slot {
                    components: Vec::new(),
                    removed: Vec::new(),
                    count: 3,
                    item_id: 1,
                    potion: None
                }
            )]
        );
    }

    #[test]
    fn join_complement_skips_empty_and_out_of_view() {
        let hub = BroadcastHub::new();
        let (atx, arx) = crossbeam_channel::unbounded();
        let (btx, brx) = crossbeam_channel::unbounded();
        hub.register(1, atx, 2, (0.0, 64.0, 0.0));
        hub.register(2, btx, 2, (900.0, 64.0, 900.0));
        enable(&hub, 1, 1_000_000_021, (0.0, 64.0, 0.0));
        enable(&hub, 2, 1_000_000_022, (900.0, 64.0, 900.0));
        let ds = test_drops("join-empty");
        ensure_inv(&ds, 1);
        ensure_inv(&ds, 2);
        // 旧人全空 + 新人全空 → 零包（开局石头主手非空？先清空再验空路径）。
        ds.with_inventory(1, |inv| inv.clear_all());
        ds.with_inventory(2, |inv| inv.clear_all());
        send_join_equipment(&hub, &ds, 2);
        assert!(arx.try_recv().is_err());
        assert!(brx.try_recv().is_err());
        // 旧人有胸甲但在视距外 → 新人收不到。
        ds.with_inventory(1, |inv| {
            inv.set_slot(6, Some((100, 1)));
        });
        send_join_equipment(&hub, &ds, 2);
        assert!(
            brx.try_recv().is_err(),
            "out-of-view old equipment must not reach newcomer"
        );
    }
}
