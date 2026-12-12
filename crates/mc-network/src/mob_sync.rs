//! mob_sync: P102 生物同步与攻击结算（只兼容 26.3/777）。
//!
//! 与物品同步同范式、独立文件：物理只在全服唯一 ticker（见
//! `drop_state::tick::physics_tick`），本模块只做连接侧差集——
//! - 视距 known（per-conn 独立集，在 `DropState`）：进视距补发
//!   `AddEntity(0x01)` + `SetEntityData(0x65)`，出视距/死亡/被清除发
//!   `RemoveEntities(0x4E)`；
//! - 位置变化走 `entity_position_sync(0x23)` 绝对坐标（含 on-ground），
//!   hp/名字变化补 `SetEntityData(0x65)`；
//! - 攻击命中在本连接的 play_loop 内结算：空手保留 P102 的 2.0 基线，手持剑/镐
//!   按 `mc_world::tools::mob_attack_damage` 档位分档（P109，理想化非 vanilla）；
//!   死亡走现有掉落/经验球池落子并同步；P109 还给被打的生物广播
//!   HurtAnimation/DamageEvent（双源见 `play_combat` 文件头）并施加简化击退。
//!
//! 本文件是 sync 层（发包），池本体在 `mc-world::mob`、池接入在
//! `drop_state::mob`，三层分文件避免单文件超限。

use crate::chunk_view::ChunkView;
use crate::drop_state::{DropState, MobSyncedState};
use crate::login_route::drop_sync::{
    broadcast_entity_to_viewers, broadcast_orb_to_viewers, send_orb_spawn, send_spawn,
};
use crate::login_route::login::{write_packet_any, PlayOptions};
use mc_protocol::packets;
use mc_world::{MobEntity, MutableWorld, MOB_BAREHAND_DAMAGE};
use std::collections::HashSet;
use std::io;
use tokio::io::{AsyncRead, AsyncWrite};
use tracing::debug;

/// P109：玩家近战冷却（tick，50ms/拍 → 0.5s，与 vanilla 攻击间隔同量级）。
/// 只在敌对战斗开关打开时生效；关闭时保留 P102 的"每包都结算"口径。
pub const PLAYER_ATTACK_COOLDOWN_TICKS: u64 = 10;

/// 攻击距离上限（眼位到生物脚中心，格；MVP 简化，不做方块遮挡射线判定，
/// vanilla 的可见性/遮挡精确判定留 p109）。
pub const MOB_ATTACK_RANGE: f64 = 8.0;

fn data_body(mob: &MobEntity) -> Vec<u8> {
    let mut body = Vec::new();
    packets::MobEntityData {
        entity_id: mob.id,
        // P132：flags 拆分边界——bit0（on-fire）不再被苦力怕引信借用
        // （P120 代偿已移除，见 `creeper_data_body`）；其余生物此前也
        // 恒 0，故现全实体恒 0，`MobEntityData` 包流对非苦力怕不变。
        flags: 0,
        custom_name: mob.custom_name.clone(),
        no_gravity: false,
        health: mob.hp,
        baby: mob.baby,
    }
    .encode_body(&mut body);
    body
}

/// P132：苦力怕真 swell 元数据包体（index 16 VarInt swell_dir + 18
/// Boolean ignited；双源见 `play_mob::CreeperEntityData`）。只在
/// swell_dir 翻转（点火 -1→1 / 泄压 1→-1）或首次进视距时发——进度
/// 与闪烁由客户端按方向本地累加，故一次引信至多 2 包（P120 代偿
/// 约 10 包/次，见测试注）。`ignited` 恒 false：邻近点火不等于手动
/// 火石点火（置真会顶回泄压方向），火石点火未实现。
fn creeper_data_body(mob: &MobEntity) -> Vec<u8> {
    let mut body = Vec::new();
    packets::CreeperEntityData {
        entity_id: mob.id,
        swell_dir: mob.creeper_swell_dir(),
        ignited: false,
    }
    .encode_body(&mut body);
    body
}

pub(crate) fn spawn_body(mob: &MobEntity) -> Vec<u8> {
    let mut body = Vec::new();
    packets::SpawnMobEntity {
        entity_id: mob.id,
        uuid: mob.uuid,
        entity_type_id: mob.entity_type_id,
        x: mob.pos.0,
        y: mob.pos.1,
        z: mob.pos.2,
        vel: packets::LpVec3 {
            x: mob.vel.0,
            y: mob.vel.1,
            z: mob.vel.2,
        },
        pitch: packets::angle_byte(mob.pitch),
        yaw: packets::angle_byte(mob.yaw),
        head_yaw: packets::angle_byte(mob.yaw),
    }
    .encode_body(&mut body);
    body
}

fn teleport_body(mob: &MobEntity) -> Vec<u8> {
    let mut body = Vec::new();
    packets::TeleportEntitySync {
        entity_id: mob.id,
        x: mob.pos.0,
        y: mob.pos.1,
        z: mob.pos.2,
        yaw: mob.yaw,
        pitch: mob.pitch,
        on_ground: mob.on_ground,
    }
    .encode_body(&mut body);
    body
}

async fn send_mob_remove<S: AsyncRead + AsyncWrite + Unpin>(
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
        drops.mob_unmark_known(opts.conn_id, *id);
    }
    Ok(())
}

/// 攻击结算结果（供 play_loop 记录/单测断言）。
#[derive(Debug, Clone, PartialEq)]
pub enum MobAttackOutcome {
    /// 开关关 / 目标不存在 / 超距 / 包非法：安全忽略，不发包。
    Ignored,
    Hit {
        hp_left: f32,
    },
    Died {
        entity: MobEntity,
    },
}

/// 连接侧生物同步 tick（每 50ms，由 `tick_drops` 与超时分支共用同一节拍调用；
/// 绝不推进物理，只做队列 drain（兜底，ticker 已 drain 时为空）+ 差集发包）。
pub(crate) async fn tick_mobs<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    drops: &DropState,
    view: &ChunkView,
) -> io::Result<()> {
    if !opts.with_mobs && !opts.with_vehicles {
        return Ok(());
    }
    if let Some(world) = opts.mutable_world.as_deref() {
        drops.drain_mob_commands(world);
    }
    // P107：同一个池里既有生物也有载具，按各自开关过滤；载具无元数据/游走差集。
    let snapshots: Vec<MobEntity> = drops
        .mob_snapshots()
        .into_iter()
        .filter(|m| {
            if m.is_vehicle() {
                opts.with_vehicles && drops.vehicles_enabled()
            } else {
                opts.with_mobs
            }
        })
        .collect();
    let center = view.center();
    let radius = view.radius();
    let in_view: HashSet<i32> = snapshots
        .iter()
        .filter(|m| {
            (m.chunk.0 - center.0).abs() <= radius && (m.chunk.1 - center.1).abs() <= radius
        })
        .map(|m| m.id)
        .collect();

    // 出视距/已消失（死亡、kill-all、despawn）→ Remove 并 unmark。
    let gone: Vec<i32> = drops
        .mob_known_ids(opts.conn_id)
        .into_iter()
        .filter(|id| !in_view.contains(id))
        .collect();
    send_mob_remove(stream, opts, drops, &gone).await?;

    for mob in &snapshots {
        if !in_view.contains(&mob.id) {
            continue;
        }
        if !drops.mob_is_known(opts.conn_id, mob.id) {
            write_packet_any(
                stream,
                packets::PLAY_SPAWN_ENTITY_S2C_ID,
                &spawn_body(mob),
                opts.threshold,
            )
            .await?;
            // P107：载具是非生物实体，不发 LivingEntity 元数据（索引语义不同）；
            // 位置差也由 MoveVehicle(0x3A) 单独驱动，不走 Teleport 0x23。
            if mob.is_vehicle() {
                drops.mob_mark_known(opts.conn_id, mob.id);
                drops.mob_set_synced(opts.conn_id, mob.id, MobSyncedState::from_mob(mob));
                continue;
            }
            let data = data_body(mob);
            write_packet_any(
                stream,
                packets::PLAY_SET_ENTITY_DATA_S2C_ID,
                &data,
                opts.threshold,
            )
            .await?;
            // P132：苦力怕进视距补发真 swell_dir（首次可见时若已在点火，
            // 客户端据此从本地 0 起累加；非苦力怕不受影响）。须排在
            // `MobEntityData` 之后：后者 index16 是 Ageable 的 baby
            // Boolean，与苦力怕 index16 VarInt 同号，后发者为准。
            if mob.is_creeper() {
                write_packet_any(
                    stream,
                    packets::PLAY_SET_ENTITY_DATA_S2C_ID,
                    &creeper_data_body(mob),
                    opts.threshold,
                )
                .await?;
            }
            // P129：新视者进入视距（known 建立点）补发现行全部效果（只在此发，
            // 每 tick 差集不重发；到期/施加另行经 known 轨通知）。
            let mut effects = mob.effects.clone();
            effects.sort_by_key(|e| e.effect_id);
            for e in &effects {
                let mut body = Vec::new();
                packets::UpdateMobEffect {
                    entity_id: mob.id,
                    effect_id: e.effect_id,
                    amplifier: e.amplifier,
                    duration: e.remaining,
                    flags: e.flags,
                }
                .encode_body(&mut body);
                write_packet_any(
                    stream,
                    packets::PLAY_UPDATE_MOB_EFFECT_S2C_ID,
                    &body,
                    opts.threshold,
                )
                .await?;
            }
            drops.mob_mark_known(opts.conn_id, mob.id);
            drops.mob_set_synced(opts.conn_id, mob.id, MobSyncedState::from_mob(mob));
            continue;
        }
        if mob.is_vehicle() {
            // 已 known 的载具：位置由乘客移动包的 MoveVehicle 同步，这里不差集发包。
            continue;
        }
        let cur = MobSyncedState::from_mob(mob);
        let Some(prev) = drops.mob_synced_state(opts.conn_id, mob.id) else {
            // known 但无已同步状态（刚标记）：按位置补一次 Teleport 对齐。
            write_packet_any(
                stream,
                packets::PLAY_ENTITY_POSITION_SYNC_S2C_ID,
                &teleport_body(mob),
                opts.threshold,
            )
            .await?;
            // P132：同上，苦力怕补一次当前 swell_dir（缺该包客户端方向
            // 仍停留在缺省 -1，点火中首次可见会漏膨胀）。
            if mob.is_creeper() {
                write_packet_any(
                    stream,
                    packets::PLAY_SET_ENTITY_DATA_S2C_ID,
                    &creeper_data_body(mob),
                    opts.threshold,
                )
                .await?;
            }
            drops.mob_set_synced(opts.conn_id, mob.id, cur);
            continue;
        };
        if !prev.same_place(&cur) {
            write_packet_any(
                stream,
                packets::PLAY_ENTITY_POSITION_SYNC_S2C_ID,
                &teleport_body(mob),
                opts.threshold,
            )
            .await?;
        }
        if !prev.same_data(&cur) {
            write_packet_any(
                stream,
                packets::PLAY_SET_ENTITY_DATA_S2C_ID,
                &data_body(mob),
                opts.threshold,
            )
            .await?;
        }
        // P132：swell_dir 独立差分——只在点火/泄压翻转时发一包
        // `CreeperEntityData`（频控 = 方向变化驱动，无周期重发；引信
        // 进行中的逐 tick 推进不发包，进度由客户端本地累加）。
        // 与 hp/名字同拍变化时排在 `MobEntityData` 之后。
        if mob.is_creeper() && prev.creeper_swell_dir != cur.creeper_swell_dir {
            write_packet_any(
                stream,
                packets::PLAY_SET_ENTITY_DATA_S2C_ID,
                &creeper_data_body(mob),
                opts.threshold,
            )
            .await?;
        }
        if prev != cur {
            drops.mob_set_synced(opts.conn_id, mob.id, cur);
        }
    }
    drops.mob_synced_retain(opts.conn_id, &in_view);
    Ok(())
}

/// 攻击命中结算（play_loop 的 Attack 分支调用）。`eye` 为攻击者眼位、
/// `world` 用于死亡掉落落点。死亡时：先给攻击者发 Remove（mob），再把
/// 掉落/经验球落入现有池并同步给攻击者与视距内其它连接（与挖掘掉落同序）。
fn broadcast_mob_hurt(opts: &PlayOptions, mob: &MobEntity, eye: (f64, f64, f64)) {
    let Some(hub) = &opts.hub else { return };
    let chunk = mc_world::chunk_of_block(mob.pos.0.floor() as i32, mob.pos.2.floor() as i32);
    let mut hurt = Vec::new();
    packets::HurtAnimation {
        entity_id: mob.id,
        yaw: mc_world::yaw_toward(mob.pos, (eye.0, eye.2)) as f32,
    }
    .encode_body(&mut hurt);
    let mut damage = Vec::new();
    packets::DamageEvent::from_entity(
        mob.id,
        packets::DAMAGE_TYPE_PLAYER_ATTACK,
        Some(crate::drop_state::PLAYER_ENTITY_ID),
        Some(crate::drop_state::PLAYER_ENTITY_ID),
        Some(eye),
    )
    .encode_body(&mut damage);
    // 攻击者本人 + 视距内其它连接（hub.broadcast 排除 except，故补一次 unicast）。
    hub.unicast(
        opts.conn_id,
        packets::PLAY_HURT_ANIMATION_S2C_ID,
        hurt.clone(),
    );
    hub.unicast(
        opts.conn_id,
        packets::PLAY_DAMAGE_EVENT_S2C_ID,
        damage.clone(),
    );
    hub.broadcast(
        opts.conn_id,
        chunk,
        packets::PLAY_HURT_ANIMATION_S2C_ID,
        &hurt,
    );
    hub.broadcast(
        opts.conn_id,
        chunk,
        packets::PLAY_DAMAGE_EVENT_S2C_ID,
        &damage,
    );
}

pub(crate) async fn handle_mob_attack<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    drops: &DropState,
    world: &MutableWorld,
    eye: (f64, f64, f64),
    target_id: i32,
) -> io::Result<MobAttackOutcome> {
    if !opts.with_mobs {
        return Ok(MobAttackOutcome::Ignored);
    }
    let Some(mob) = drops.mob_get(target_id) else {
        return Ok(MobAttackOutcome::Ignored);
    };
    let target_center = (mob.pos.0, mob.pos.1 + 0.5, mob.pos.2);
    let dx = target_center.0 - eye.0;
    let dy = target_center.1 - eye.1;
    let dz = target_center.2 - eye.2;
    if (dx * dx + dy * dy + dz * dz).sqrt() > MOB_ATTACK_RANGE {
        debug!("mob attack ignored out of range target={target_id}");
        return Ok(MobAttackOutcome::Ignored);
    }
    // 手持档位 → 伤害：关敌对开关时恒用 P102 的 2.0 空手基线（包流/数值逐字节不变）。
    let damage = if opts.with_hostile_combat {
        if !drops.try_player_attack(opts.conn_id, PLAYER_ATTACK_COOLDOWN_TICKS) {
            debug!("player attack ignored cooldown conn={}", opts.conn_id);
            return Ok(MobAttackOutcome::Ignored);
        }
        let held = drops
            .with_inventory(opts.conn_id, |inv| inv.held().map(|(id, _)| id))
            .flatten();
        mc_world::tools::mob_attack_damage(held)
    } else {
        MOB_BAREHAND_DAMAGE
    };
    // P130：本路径持有攻击者 conn，是全仓唯一能归因「玩家亲手击杀」的
    // 死亡路径（村民致死时在池层先记声望 −20 再走死亡清理）；敌对/箭矢路径
    // 仍走无归因的 apply_mob_damage，不伪造归因。
    let Some(outcome) = drops.apply_mob_damage_by_player(target_id, damage, opts.conn_id) else {
        return Ok(MobAttackOutcome::Ignored);
    };
    if opts.with_hostile_combat {
        // P109：受伤反馈真包 + 击退速度分量（简化，不做 vanilla 抗性/碰撞）。
        broadcast_mob_hurt(opts, &outcome.entity, eye);
        {
            let mut mobs = drops.mobs.lock().unwrap_or_else(|p| p.into_inner());
            mobs.knockback(target_id, dx, dz);
        }
    }
    if !outcome.died {
        return Ok(MobAttackOutcome::Hit {
            hp_left: outcome.hp_left,
        });
    }
    let dead = outcome.entity.clone();
    // 攻击者先看生物消失；其它视者由各自 tick 的差集补 Remove（不共用物品 known）。
    send_mob_remove(stream, opts, drops, &[dead.id]).await?;
    drops.mob_synced_remove(opts.conn_id, dead.id);
    // 死亡掉落：落入现有物品/经验球池（同一落点口径），即时同步给攻击者+视者；
    // 即时失败不回滚死亡（池里已有实体，未同步的连接由 tick 差集补发）。
    let (bx, bz, by) = (
        dead.pos.0.floor() as i32,
        dead.pos.2.floor() as i32,
        dead.pos.1.floor() as i32,
    );
    let rest = world.drop_rest_y(bx, bz, by) as f64;
    let chunk = mc_world::chunk_of_block(bx, bz);
    for (item_id, count) in dead.death_drops() {
        let id = drops.alloc_id();
        let touched = {
            let mut items = drops.items.lock().unwrap_or_else(|p| p.into_inner());
            match items.spawn(
                id,
                item_id,
                count,
                dead.pos.0,
                dead.pos.1 + 0.5,
                dead.pos.2,
                rest,
            ) {
                Ok(t) => t,
                Err(e) => {
                    debug!("mob death drop spawn failed id={id} ({e})");
                    continue;
                }
            }
        };
        for tid in touched {
            if tid == id {
                let _ = send_spawn(stream, opts, drops, tid).await;
            }
            broadcast_entity_to_viewers(opts, drops, chunk, tid);
        }
    }
    let xp = dead.death_xp();
    if xp > 0 {
        let id = drops.alloc_id();
        let spawned = {
            let mut orbs = drops.orbs.lock().unwrap_or_else(|p| p.into_inner());
            orbs.spawn(id, xp, dead.pos.0, dead.pos.1 + 0.5, dead.pos.2, rest)
                .is_ok()
        };
        if spawned {
            let _ = send_orb_spawn(stream, opts, drops, id).await;
            broadcast_orb_to_viewers(opts, drops, chunk, id);
        }
    }
    Ok(MobAttackOutcome::Died { entity: dead })
}

/// 交互包（右键）：本阶段只确认目标存在后安全忽略（无玩法效果；
/// 喂食/繁殖归 p108、村民交易归 p108、骑乘归 p107，均在此入口扩展）。
pub(crate) fn handle_mob_interact(opts: &PlayOptions, drops: &DropState, entity_id: i32) -> bool {
    if !opts.with_mobs {
        return false;
    }
    drops.mob_get(entity_id).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_and_data_bodies_roundtrip() {
        let mut mobs = mc_world::MobEntities::new();
        let pig = mc_world::spec_by_name("pig").unwrap().entity_type_id;
        mobs.spawn(1000, pig, (1.5, 65.0, 2.5), 65.0, true, Some("Babe".into()))
            .unwrap();
        let mob = mobs.get(1000).unwrap().clone();
        let (spawn, used) = packets::SpawnMobEntity::decode_body(&spawn_body(&mob)).unwrap();
        assert_eq!(spawn.entity_type_id, pig);
        assert_eq!(spawn.entity_id, 1000);
        assert_eq!((spawn.x, spawn.y, spawn.z), (1.5, 65.0, 2.5));
        assert!(used > 0);
        let (data, _) = packets::MobEntityData::decode_body(&data_body(&mob)).unwrap();
        assert_eq!(data.entity_id, 1000);
        assert_eq!(data.health, 10.0);
        assert!(data.baby);
        assert_eq!(data.custom_name.as_deref(), Some("Babe"));
        assert!(!data.no_gravity);
    }

    #[test]
    fn fusing_creeper_sends_swell_dir_not_flash_flag() {
        // P132 期望变更（有据）：P120 用 MobEntityData.flags bit0 以
        // 150ms 相位翻转代偿闪烁；双源确认真字段为 index16 VarInt
        // swell_dir（-1/1）后改发 `CreeperEntityData`，flags 恒 0。
        // 包量：旧相位每 3 tick 翻转、30 tick 引信约 10 个相位
        // → 约 10 包/引信/视者；新口径方向翻转才发（点火+泄压至多
        // 2 包；引爆时实体直接移除、不再发泄压包）。
        let mut mob = {
            let mut mobs = mc_world::MobEntities::new();
            let creeper = mc_world::spec_by_name("creeper").unwrap().entity_type_id;
            mobs.spawn(1000, creeper, (1.5, 65.0, 2.5), 65.0, false, None)
                .unwrap();
            mobs.get(1000).unwrap().clone()
        };
        // 未点火：flags 0、swell_dir -1、ignited false。
        let (data, _) = packets::MobEntityData::decode_body(&data_body(&mob)).unwrap();
        assert_eq!(data.flags, 0, "unfused creeper keeps P102 zero flags");
        let (creep, _) = packets::CreeperEntityData::decode_body(&creeper_data_body(&mob)).unwrap();
        assert_eq!(
            creep,
            packets::CreeperEntityData { entity_id: 1000, swell_dir: -1, ignited: false }
        );
        // 点火：flags 仍 0（bit0 代偿已移除），swell_dir 翻为 1；
        // ignited 保持 false（邻近点火 != 手动火石点火，见协议层注）。
        mob.creeper_fuse_ticks = mc_world::CREEPER_FUSE_TICKS;
        assert!(mob.is_fusing());
        let (data, _) = packets::MobEntityData::decode_body(&data_body(&mob)).unwrap();
        assert_eq!(data.flags, 0, "fusing creeper must not borrow flags bit0 anymore");
        let (creep, _) = packets::CreeperEntityData::decode_body(&creeper_data_body(&mob)).unwrap();
        assert_eq!(creep.swell_dir, 1, "fusing direction +1");
        assert!(!creep.ignited, "proximity fuse must not set manual-ignite flag");
        // 客户端本地累加模型（vanilla/Pumpkin 同款 tick 口径，
        // swell += dir 钳 0..30）：点火期间进度单调递增，泄压后回落。
        // 服务端在此期间不逐 tick 发包——方向不变即零差分。
        let mut client_swell: i32 = 0;
        while mob.creeper_fuse_ticks > 1 {
            assert_eq!(mob.creeper_swell_dir(), 1, "direction stays +1 while fusing");
            let prev = client_swell;
            client_swell = (client_swell + mob.creeper_swell_dir())
                .clamp(0, i32::from(mc_world::CREEPER_FUSE_TICKS));
            assert!(client_swell > prev, "client swelling must increase while fusing");
            mob.creeper_fuse_ticks -= 1;
        }
        assert_eq!(client_swell, 29, "after 29 fusing ticks client swell is 29/30");
        // 泄压（模拟目标离开）：swell_dir 回 -1，客户端膨胀随之回落。
        mob.creeper_fuse_ticks = 0;
        assert_eq!(mob.creeper_swell_dir(), -1, "defused direction back to -1");
        let (creep, _) = packets::CreeperEntityData::decode_body(&creeper_data_body(&mob)).unwrap();
        assert_eq!(creep.swell_dir, -1);
        client_swell = (client_swell + creep.swell_dir).clamp(0, 30);
        assert_eq!(client_swell, 28, "defuse tick decrements client swelling by 1");
    }

    #[test]
    fn synced_state_compares_place_and_data_separately() {
        let mut mobs = mc_world::MobEntities::new();
        let pig = mc_world::spec_by_name("pig").unwrap().entity_type_id;
        mobs.spawn(1000, pig, (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        let a = MobSyncedState::from_mob(mobs.get(1000).unwrap());
        let mut moved = a.clone();
        moved.pos.0 += 1.0;
        assert!(!a.same_place(&moved));
        assert!(
            a.same_data(&moved),
            "pure move must not trigger metadata resend"
        );
        let mut hurt = a.clone();
        hurt.hp = 8.0;
        assert!(a.same_place(&hurt));
        assert!(!a.same_data(&hurt));
        // P132：swell_dir 翻转走独立差分（CreeperEntityData 包），不进
        // same_data——纯点火/泄压不得触发 MobEntityData 重发，但字段
        // 不等会让 tick 落盘新已同步状态（prev != cur）。
        let mut swell = a.clone();
        swell.creeper_swell_dir = 1;
        assert!(a.same_place(&swell));
        assert!(
            a.same_data(&swell),
            "swell_dir is a separate diff channel, not MobEntityData"
        );
        assert_ne!(a, swell, "swell flip must update stored synced state");
        assert_eq!(a.creeper_swell_dir, -1, "pig (non-creeper) swell sentinel");
    }
}
