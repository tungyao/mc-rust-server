//! lingering_sync: P123 区域效果云连接侧同步（只兼容 26.3/777）。
//!
//! 与生物同步同范式、独立 known 分表：云位置终身固定（无物理/无移动包），
//! 连接侧每 50ms 只按快照做视距差集——进视距补发 `AddEntity(0x01)`（type=
//! `area_effect_cloud` 生成表 id）+ `SetEntityData(0x65)`（半径/等待，
//! index 双源见 `play_mob::AreaEffectCloudEntityData`）；半径/等待变化补
//! `SetEntityData`；出视距/到期/被移除发 `RemoveEntities(0x4E)`。
//! 云的推进只在全服唯一 ticker（`DropState::tick_lingering_clouds`），
//! 本模块绝不推进云时间（P18.1 R1），只读快照发包。开关关时零包。

use crate::chunk_view::ChunkView;
use crate::drop_state::{CloudSyncedState, DropState, LingeringCloud};
use crate::login_route::login::{write_packet_any, PlayOptions};
use mc_protocol::packets;
use std::collections::HashSet;
use std::io;
use tokio::io::{AsyncRead, AsyncWrite};

pub(crate) fn spawn_body(cloud: &LingeringCloud) -> Vec<u8> {
    let mut body = Vec::new();
    packets::SpawnMobEntity {
        entity_id: cloud.entity_id,
        uuid: cloud.uuid,
        entity_type_id: crate::drop_state::lingering_cloud_entity_type_id(),
        x: cloud.pos.0,
        y: cloud.pos.1,
        z: cloud.pos.2,
        vel: packets::LpVec3::zero(),
        pitch: 0,
        yaw: 0,
        head_yaw: 0,
    }
    .encode_body(&mut body);
    body
}

pub(crate) fn data_body(cloud: &LingeringCloud) -> Vec<u8> {
    let mut body = Vec::new();
    packets::AreaEffectCloudEntityData {
        entity_id: cloud.entity_id,
        radius: cloud.radius,
        waiting: cloud.is_waiting(),
    }
    .encode_body(&mut body);
    body
}

async fn send_cloud_remove<S: AsyncRead + AsyncWrite + Unpin>(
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
        drops.cloud_unmark_known(opts.conn_id, *id);
        drops.cloud_synced_remove(opts.conn_id, *id);
    }
    Ok(())
}

/// 连接侧云同步 tick（每 50ms，由 `tick_drops` 与生物同步同一节拍调用）。
pub(crate) async fn tick_lingering_clouds<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    drops: &DropState,
    view: &ChunkView,
) -> io::Result<()> {
    if !drops.potion_effects_enabled() {
        return Ok(());
    }
    let snapshots = drops.lingering_snapshots();
    let center = view.center();
    let radius = view.radius();
    let in_view: HashSet<i32> = snapshots
        .iter()
        .filter(|c| {
            (c.chunk.0 - center.0).abs() <= radius && (c.chunk.1 - center.1).abs() <= radius
        })
        .map(|c| c.entity_id)
        .collect();

    // 出视距/已到期（池中消失）→ Remove 并摘 known（与生物差集同口径）。
    let gone: Vec<i32> = drops
        .cloud_known_ids(opts.conn_id)
        .into_iter()
        .filter(|id| !in_view.contains(id))
        .collect();
    send_cloud_remove(stream, opts, drops, &gone).await?;

    for cloud in &snapshots {
        if !in_view.contains(&cloud.entity_id) {
            continue;
        }
        if !drops.cloud_is_known(opts.conn_id, cloud.entity_id) {
            write_packet_any(
                stream,
                packets::PLAY_SPAWN_ENTITY_S2C_ID,
                &spawn_body(cloud),
                opts.threshold,
            )
            .await?;
            write_packet_any(
                stream,
                packets::PLAY_SET_ENTITY_DATA_S2C_ID,
                &data_body(cloud),
                opts.threshold,
            )
            .await?;
            drops.cloud_mark_known(opts.conn_id, cloud.entity_id);
            drops.cloud_set_synced(
                opts.conn_id,
                cloud.entity_id,
                CloudSyncedState::from_cloud(cloud),
            );
            continue;
        }
        // 已 known：云不移动，只在半径/等待变化时补元数据（收缩每 tick 发生，
        // 故在云存续期近乎每拍一包 —— 与 vanilla synched-data 脏标记同口径）。
        let cur = CloudSyncedState::from_cloud(cloud);
        if drops.cloud_synced_state(opts.conn_id, cloud.entity_id) != Some(cur) {
            write_packet_any(
                stream,
                packets::PLAY_SET_ENTITY_DATA_S2C_ID,
                &data_body(cloud),
                opts.threshold,
            )
            .await?;
            drops.cloud_set_synced(opts.conn_id, cloud.entity_id, cur);
        }
    }
    drops.cloud_synced_retain(opts.conn_id, &in_view);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_and_data_bodies_roundtrip_with_cloud_type() {
        let dir = std::env::temp_dir().join(format!("mc-p123-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let drops = DropState::new(dir, 1);
        let cloud = drops
            .spawn_lingering_cloud((1.5, 65.0, 2.5), 34)
            .expect("spawn");
        let (spawn, used) = packets::SpawnMobEntity::decode_body(&spawn_body(&cloud)).unwrap();
        assert!(used > 0);
        assert_eq!(
            spawn.entity_type_id, 3,
            "area_effect_cloud type id from generated table"
        );
        assert_eq!(spawn.entity_id, cloud.entity_id);
        assert_eq!((spawn.x, spawn.y, spawn.z), (1.5, 65.0, 2.5));
        let (data, used) =
            packets::AreaEffectCloudEntityData::decode_body(&data_body(&cloud)).unwrap();
        assert_eq!(used, data_body(&cloud).len());
        assert_eq!(data.entity_id, cloud.entity_id);
        assert_eq!(data.radius, cloud.radius);
        assert!(data.waiting, "fresh cloud (age 0) must sync waiting=true");
        // 技术开关关时连接侧零包由 tick 头部门控保证（单测见 potion_effects e2e switch-off）。
        assert!(!drops.potion_effects_enabled());
    }
}
