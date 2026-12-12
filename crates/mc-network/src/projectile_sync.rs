//! projectile_sync: P125 箭连接侧同步（只兼容 26.3/777）。
//!
//! 与生物同步（`mob_sync`）同范式、独立 known 分表：箭的生成/移动/移除对视距
//! 内玩家发既有实体包，**不新增包型**——
//! - 进视距（或首次出现）补发 `AddEntity(0x01)`（type=arrow 生成表 id=6，
//!   data=0）+ 初速度（LpVec3）与朝向随 SpawnMobEntity 同包带出；
//! - 存续期每 tick 位置变化补发绝对坐标同步 `entity_position_sync(0x23)`
//!   （与生物同口径，不要求插值优化）；
//! - 出视距/命中回收/TTL 到期（池中消失）发 `RemoveEntities(0x4E)`。
//! 箭没有元数据字段需求，故不发 SetEntityData（生物的拉弓姿态通道同理未用，
//! 理由见 `mc_world::mob` 开火处注释）。
//!
//! 推进只在全服唯一 ticker（敌对路径为 `DropState::tick_hostile_combat`
//! 内的箭 tick；P128 非敌对时为同 ticker 的玩家箭步），
//! 本模块绝不推进箭时间（P18.1 R1），只读快照做差集发包。敌对战斗开关关
//! 且池空、known 空时本入口直接返回，旧包流逐字节不变（P128 玩家箭使
//! 「关时池必空」不再恒成立，故门控改为池/known 皆空才短路）。
//!
//! 同步成本估算（报告口径）：每支存续箭 × 每名视距内玩家 × 每 tick 一包
//! 0x23：包体 ≈ VarInt(id 2~3B) + path(1B) + 3×f64(24B) + 2×f32(8B) +
//! on-ground(1B) ≈ 37~38B，含帧头约 41B；50ms 一拍共 20 包/秒 ≈ 0.8KB/s。
//! 一支箭飞行（≤120 tick TTL）全程约 ≤4.9KB/人；Spawn/Remove 各一次可忽略。

use crate::chunk_view::ChunkView;
use crate::drop_state::{ArrowSyncedState, DropState};
use crate::login_route::login::{write_packet_any, PlayOptions};
use mc_protocol::packets;
use mc_world::projectile::ArrowEntity;
use std::collections::HashSet;
use std::io;
use tokio::io::{AsyncRead, AsyncWrite};

fn lpv(vel: (f64, f64, f64)) -> packets::LpVec3 {
    // Spawn 的 LpVec3 是 1/128 格精度短整形（协议层钳制）：箭速度先按 tick
    // 位移口径给（格/tick），与生物 Spawn 的 vel 字段同口径（生物 vel 为
    // 格/tick 量级）；后续每 tick 由 0x23 绝对位置纠正，不依赖此近似值。
    packets::LpVec3 {
        x: vel.0 * mc_world::PROJECTILE_TICK_SECONDS,
        y: vel.1 * mc_world::PROJECTILE_TICK_SECONDS,
        z: vel.2 * mc_world::PROJECTILE_TICK_SECONDS,
    }
}

pub(crate) fn spawn_body(arrow: &ArrowEntity) -> Vec<u8> {
    let mut body = Vec::new();
    packets::SpawnMobEntity {
        entity_id: arrow.id,
        uuid: arrow.uuid,
        entity_type_id: arrow.entity_type_id,
        x: arrow.pos.0,
        y: arrow.pos.1,
        z: arrow.pos.2,
        vel: lpv(arrow.vel),
        pitch: packets::angle_byte(arrow.pitch),
        yaw: packets::angle_byte(arrow.yaw),
        head_yaw: packets::angle_byte(arrow.yaw),
    }
    .encode_body(&mut body);
    body
}

fn teleport_body(arrow: &ArrowEntity) -> Vec<u8> {
    let mut body = Vec::new();
    packets::TeleportEntitySync {
        entity_id: arrow.id,
        x: arrow.pos.0,
        y: arrow.pos.1,
        z: arrow.pos.2,
        yaw: arrow.yaw,
        pitch: arrow.pitch,
        on_ground: false,
    }
    .encode_body(&mut body);
    body
}

async fn send_arrow_remove<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    drops: &DropState,
    ids: &[i32],
) -> io::Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let mut body = Vec::new();
    packets::RemoveEntities { ids: ids.to_vec() }.encode_body(&mut body);
    write_packet_any(
        stream,
        packets::PLAY_REMOVE_ENTITIES_S2C_ID,
        &body,
        opts.threshold,
    )
    .await?;
    for id in ids {
        drops.arrow_unmark_known(opts.conn_id, *id);
        drops.arrow_synced_remove(opts.conn_id, *id);
    }
    Ok(())
}

/// 连接侧箭同步 tick（每 50ms，由 `tick_drops` 与生物同步同一节拍调用；
/// 绝不推进物理，只做视距差集发包）。敌对战斗关且池空、known 空时零包
/// 返回（旧口径）；P128 玩家箭存续/刚回收（known 未清）期间照常差集，
/// 不依赖敌对开关。
pub(crate) async fn tick_arrows<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    drops: &DropState,
    view: &ChunkView,
) -> io::Result<()> {
    let snapshots = drops.arrow_snapshots();
    let combat_on = opts.with_hostile_combat && drops.hostile_combat_enabled();
    if !combat_on && snapshots.is_empty() && drops.arrow_known_ids(opts.conn_id).is_empty() {
        return Ok(());
    }
    let center = view.center();
    let radius = view.radius();
    let in_view: HashSet<i32> = snapshots
        .iter()
        .filter(|a| {
            (a.chunk.0 - center.0).abs() <= radius && (a.chunk.1 - center.1).abs() <= radius
        })
        .map(|a| a.id)
        .collect();

    // 出视距/已回收（命中/阻挡/TTL，均表现为池中消失）→ Remove 并摘 known。
    let gone: Vec<i32> = drops
        .arrow_known_ids(opts.conn_id)
        .into_iter()
        .filter(|id| !in_view.contains(id))
        .collect();
    send_arrow_remove(stream, opts, drops, &gone).await?;

    for arrow in &snapshots {
        if !in_view.contains(&arrow.id) {
            continue;
        }
        let cur = ArrowSyncedState::from_arrow(arrow);
        if !drops.arrow_is_known(opts.conn_id, arrow.id) {
            write_packet_any(
                stream,
                packets::PLAY_SPAWN_ENTITY_S2C_ID,
                &spawn_body(arrow),
                opts.threshold,
            )
            .await?;
            drops.arrow_mark_known(opts.conn_id, arrow.id);
            drops.arrow_set_synced(opts.conn_id, arrow.id, cur);
            continue;
        }
        // 已 known：位置/朝向变化才补绝对同步（每 tick 全量一支箭，见模块头成本）。
        if drops.arrow_synced_state(opts.conn_id, arrow.id) != Some(cur) {
            write_packet_any(
                stream,
                packets::PLAY_ENTITY_POSITION_SYNC_S2C_ID,
                &teleport_body(arrow),
                opts.threshold,
            )
            .await?;
            drops.arrow_set_synced(opts.conn_id, arrow.id, cur);
        }
    }
    drops.arrow_synced_retain(opts.conn_id, &in_view);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_and_teleport_bodies_roundtrip_with_arrow_type() {
        let mut pool = mc_world::ProjectileEntities::new();
        pool.spawn(
            1000,
            (1.5, 65.9, 2.5),
            (30.0, 2.0, 0.0),
            Some(mc_world::ProjectileOwner::Mob(7000)),
        )
        .unwrap();
        let arrow = pool.get(1000).unwrap().clone();
        let (spawn, used) = packets::SpawnMobEntity::decode_body(&spawn_body(&arrow)).unwrap();
        assert!(used > 0);
        assert_eq!(
            spawn.entity_type_id, 6,
            "arrow type id from registry tables"
        );
        assert_eq!(spawn.entity_id, 1000);
        assert_eq!((spawn.x, spawn.y, spawn.z), (1.5, 65.9, 2.5));
        assert_eq!(spawn.uuid, arrow.uuid);
        let mut moved = arrow.clone();
        moved.pos.0 += 1.5;
        let (tp, used) = packets::TeleportEntitySync::decode_body(&teleport_body(&moved)).unwrap();
        assert_eq!(used, teleport_body(&moved).len());
        assert_eq!(tp.entity_id, 1000);
        assert_eq!((tp.x, tp.y, tp.z), (3.0, 65.9, 2.5));
        assert!(!tp.on_ground, "arrows are never on-ground in sync packets");
        // 状态差量：位置变了才算变化（纯朝向变化同样要重发 0x23 带新角度）。
        let a = ArrowSyncedState::from_arrow(&arrow);
        let b = ArrowSyncedState::from_arrow(&moved);
        assert_ne!(a, b);
        assert_eq!(a, ArrowSyncedState::from_arrow(&arrow));
    }
}
