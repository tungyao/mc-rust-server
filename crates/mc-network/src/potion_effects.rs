//! potion_effects: P94 药水效果的服务端落点（只兼容 26.3/777）。
//!
//! 口径（最小可用；字段含义与来源见 `mc_protocol::packets::play_mob_effect` 与
//! `mc_world::potion_effects`，包号/布局 Pumpkin 真源 + wiki + data/777 三方确认）：
//! - 本人：`UpdateMobEffect{entity=1(LoginPlay 实体), ...}`——本服每连接 LoginPlay
//!   实体恒为 1（`PLAYER_ENTITY_ID`），本人收到的效果包必须用 1 而非对外 id。
//!   经 hub `unicast` 排队（后台/过期路径）或连接侧直写（饮用路径，保序于 Ack 前）。
//! - 视者：vanilla 给「能看见该实体」的观察者发同一效果，实体 id 为该玩家在视者
//!   客户端的对外 id（hub `player_state` 的高位计数器，P43）。经 `hub.broadcast`
//!   按演员所在区块视距扇出（`except`=演员本人，与 0x08/0x68 同口径）；演员未登记
//!   对外实体（`player_visibility` 关）时视者收不到——其客户端本就没有该玩家实体，
//!   发包反而指错实体，故只发本人（残留：visibility 关时无第三人称效果表现）。
//! - 扇出成本 O(视距内连接)，无额外状态（视者已知晓演员 spawn 与否由 P43 known 集
//!   保证：能收到以其对外 id 为目标的包，前提正是已 spawn）。
//! - 到期/手动清除发 `RemoveMobEffect`（本人 + 视者同上两轨）；状态推进只在全服
//!   唯一 ticker（`DropState::tick_mob_effects`），连接侧绝不递减剩余时长。
//! - 后台手动施加（`POST /api/effect`）：`resolve_effect` 做 400 口径校验（未知
//!   效果/坏时长/坏等级），通过后 `apply_and_notify` 登记并双轨发包。管理员施加
//!   的瞬时类效果（instant_health 等）按定时效果存活（只有 HUD 表现、无周期结算，
//!   见 `mc_world::potion_effects` 偏差清单）；药水饮用路径的瞬时项走立即回/扣血、
//!   不进此表（见 `login_route::potion_drink`）。
//!
//! 残留：visibility 关时视者无效果表现；同效果「弱效果隐藏复活」不实现（简化合并）；
//! 喷溅/滞留药水投掷不在本任务（饮用路径只认 `minecraft:potion` 本体）。

use crate::broadcast::{chunk_of_pos, BroadcastHub};
use crate::drop_state::{AppliedEffect, DropState, PLAYER_ENTITY_ID};
use mc_protocol::packets::{RemoveMobEffect, UpdateMobEffect, PLAY_REMOVE_MOB_EFFECT_S2C_ID, PLAY_UPDATE_MOB_EFFECT_S2C_ID};
use mc_world::potion_effects::ActiveMobEffect;

/// 后台手动施加的最大时长（ticks）：1 小时（防误填天文数字把 HUD 时钟打爆；
/// -1 无限单独放行，见 `validate_duration`）。
pub const MOB_EFFECT_DURATION_MAX: i32 = 72_000;
/// 后台手动施加的等级上限（线包 VarInt amplifier，协议形状 0..=255）。
pub const MOB_EFFECT_AMPLIFIER_MAX: i32 = 255;

/// 后台手动施加校验错误（admin 层映射 400，与 P88 `EffectOpError` 同形）。
#[derive(Debug, Clone, PartialEq)]
pub enum MobEffectOpError {
    UnknownEffect(String),
    BadDuration(i32),
    BadAmplifier(i32),
}

/// 解析效果名/数字 id（管理员口径）：纯数字串 -> 注册表 id（0..=39）；否则按
/// `minecraft:` 全名或短名查表（`speed` / `minecraft:speed` 均可）。
pub fn resolve_effect(s: &str) -> Result<i32, MobEffectOpError> {
    let t = s.trim();
    if let Ok(n) = t.parse::<i32>() {
        return match mc_world::potion_effects::mob_effect_name(n) {
            Some(_) => Ok(n),
            None => Err(MobEffectOpError::UnknownEffect(s.to_string())),
        };
    }
    mc_world::potion_effects::mob_effect_id(t).ok_or_else(|| MobEffectOpError::UnknownEffect(s.to_string()))
}

/// 时长校验：-1（无限）或 1..=`MOB_EFFECT_DURATION_MAX`。
pub fn validate_duration(duration: i32) -> Result<i32, MobEffectOpError> {
    if duration == -1 || (1..=MOB_EFFECT_DURATION_MAX).contains(&duration) {
        Ok(duration)
    } else {
        Err(MobEffectOpError::BadDuration(duration))
    }
}

/// 等级校验：0..=255。
pub fn validate_amplifier(amplifier: i32) -> Result<i32, MobEffectOpError> {
    if (0..=MOB_EFFECT_AMPLIFIER_MAX).contains(&amplifier) {
        Ok(amplifier)
    } else {
        Err(MobEffectOpError::BadAmplifier(amplifier))
    }
}

/// UpdateMobEffect 包体（`entity_id` 由调用方按接收方视角给：本人 1、视者对外 id）。
pub fn update_body(entity_id: i32, e: &ActiveMobEffect) -> Vec<u8> {
    let mut body = Vec::new();
    UpdateMobEffect {
        entity_id,
        effect_id: e.effect_id,
        amplifier: e.amplifier,
        duration: e.remaining,
        flags: e.flags,
    }
    .encode_body(&mut body);
    body
}

/// RemoveMobEffect 包体（`entity_id` 口径同 [`update_body`]）。
pub fn remove_body(entity_id: i32, effect_id: i32) -> Vec<u8> {
    let mut body = Vec::new();
    RemoveMobEffect { entity_id, effect_id }.encode_body(&mut body);
    body
}

/// 向演员以外的视距内连接扇出一条 UpdateMobEffect（演员须有对外实体 id，
/// 否则零包返回 false——视者客户端没有该实体）。
pub fn send_update_to_viewers(hub: &BroadcastHub, actor: u64, e: &ActiveMobEffect) -> bool {
    let Some(state) = hub.player_state(actor) else { return false };
    let chunk = chunk_of_pos(state.pos);
    hub.broadcast(actor, chunk, PLAY_UPDATE_MOB_EFFECT_S2C_ID, &update_body(state.entity_id, e));
    true
}

/// 向演员以外的视距内连接扇出一条 RemoveMobEffect（口径同 [`send_update_to_viewers`]）。
pub fn send_remove_to_viewers(hub: &BroadcastHub, actor: u64, effect_id: i32) -> bool {
    let Some(state) = hub.player_state(actor) else { return false };
    let chunk = chunk_of_pos(state.pos);
    hub.broadcast(actor, chunk, PLAY_REMOVE_MOB_EFFECT_S2C_ID, &remove_body(state.entity_id, effect_id));
    true
}

/// 双轨发 RemoveMobEffect：本人 unicast（entity=1）+ 视者扇出（对外 id）。
/// 返回本人是否成功排队（hub 无此连接时 false）。
pub fn send_remove_notify(hub: &BroadcastHub, actor: u64, effect_id: i32) -> bool {
    let delivered = hub.unicast(actor, PLAY_REMOVE_MOB_EFFECT_S2C_ID, remove_body(PLAYER_ENTITY_ID, effect_id));
    send_remove_to_viewers(hub, actor, effect_id);
    delivered
}

/// 后台施加一站式：登记状态（简化合并）+ 变化时双轨发 UpdateMobEffect。
/// 无状态变化（同级更短/低级被忽略）时不发包，`changed=false` 如实回给调用方。
/// 非法形状返回 None（调用方须先经 `resolve_effect`/`validate_*` 把关，
/// 此处拒绝是双保险）。
pub fn apply_and_notify(
    hub: &BroadcastHub,
    drops: &DropState,
    conn_id: u64,
    effect_id: i32,
    amplifier: i32,
    duration: i32,
    flags: i8,
) -> Option<AppliedEffect> {
    let applied = drops.apply_mob_effect(conn_id, effect_id, amplifier, duration, flags)?;
    if applied.changed {
        hub.unicast(
            conn_id,
            PLAY_UPDATE_MOB_EFFECT_S2C_ID,
            update_body(PLAYER_ENTITY_ID, &applied.snapshot),
        );
        send_update_to_viewers(hub, conn_id, &applied.snapshot);
    }
    Some(applied)
}

/// 后台清除一站式：摘除指定效果（`Some(id)`）或全部（`None`），逐条双轨发
/// RemoveMobEffect；不存在时返回空表零包（幂等）。
pub fn clear_and_notify(
    hub: &BroadcastHub,
    drops: &DropState,
    conn_id: u64,
    effect_id: Option<i32>,
) -> Vec<ActiveMobEffect> {
    let removed = match effect_id {
        Some(id) => drops.remove_mob_effect(conn_id, id).into_iter().collect(),
        None => drops.clear_mob_effects(conn_id),
    };
    for e in &removed {
        send_remove_notify(hub, conn_id, e.effect_id);
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PlayerEntityState;
    use mc_world::potion_effects::{ActiveMobEffect, EFFECT_SPEED, EFFECT_STRENGTH, EFFECT_FLAGS_POTION};

    fn enable(hub: &BroadcastHub, conn: u64, id: i32, pos: (f64, f64, f64)) {
        hub.enable_player(conn, PlayerEntityState {
            entity_id: id,
            uuid: id as u128,
            pos,
            yaw: 0.0,
            pitch: 0.0,
        });
    }

    fn hub_pair() -> (BroadcastHub, crossbeam_channel::Receiver<crate::QueuedPacket>, crossbeam_channel::Receiver<crate::QueuedPacket>) {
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
        let dir = std::env::temp_dir().join(format!("mc-p94-net-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        DropState::new(dir, mc_world::DEFAULT_SEED)
    }

    #[test]
    fn resolve_and_validate_match_admin_400_caliber() {
        assert_eq!(resolve_effect("speed").unwrap(), EFFECT_SPEED);
        assert_eq!(resolve_effect("minecraft:strength").unwrap(), EFFECT_STRENGTH);
        assert_eq!(resolve_effect("4").unwrap(), EFFECT_STRENGTH);
        assert_eq!(resolve_effect(" 27 ").unwrap(), 27);
        assert_eq!(resolve_effect("breath_of_the_nautilus").unwrap(), 39);
        assert!(matches!(resolve_effect("nope"), Err(MobEffectOpError::UnknownEffect(_))));
        assert!(matches!(resolve_effect("40"), Err(MobEffectOpError::UnknownEffect(_))));
        assert!(matches!(resolve_effect("-1"), Err(MobEffectOpError::UnknownEffect(_))));
        assert!(matches!(resolve_effect(""), Err(MobEffectOpError::UnknownEffect(_))));
        assert_eq!(validate_duration(-1).unwrap(), -1);
        assert_eq!(validate_duration(1).unwrap(), 1);
        assert_eq!(validate_duration(72_000).unwrap(), 72_000);
        for bad in [0, -2, 72_001, i32::MAX] {
            assert!(matches!(validate_duration(bad), Err(MobEffectOpError::BadDuration(x)) if x == bad));
        }
        assert_eq!(validate_amplifier(0).unwrap(), 0);
        assert_eq!(validate_amplifier(255).unwrap(), 255);
        for bad in [-1, 256] {
            assert!(matches!(validate_amplifier(bad), Err(MobEffectOpError::BadAmplifier(x)) if x == bad));
        }
    }

    #[test]
    fn apply_and_notify_sends_self_entity1_and_viewer_outward_id() {
        let (hub, arx, brx) = hub_pair();
        let (ctx, crx) = crossbeam_channel::unbounded();
        hub.register(3, ctx, 2, (900.0, 64.0, 900.0));
        let ds = test_drops("notify");
        let applied = apply_and_notify(&hub, &ds, 1, EFFECT_STRENGTH, 0, 3600, EFFECT_FLAGS_POTION)
            .expect("valid apply");
        assert!(applied.changed && applied.created);
        // 本人：entity=1 的 UpdateMobEffect。
        let pkt = arx.try_recv().expect("actor must receive own update");
        assert_eq!(pkt.id, PLAY_UPDATE_MOB_EFFECT_S2C_ID);
        assert_eq!(pkt.id, 0x87);
        let (v, used) = UpdateMobEffect::decode_body(&pkt.body).unwrap();
        assert_eq!(used, pkt.body.len());
        assert_eq!(v, UpdateMobEffect {
            entity_id: PLAYER_ENTITY_ID,
            effect_id: EFFECT_STRENGTH,
            amplifier: 0,
            duration: 3600,
            flags: EFFECT_FLAGS_POTION,
        });
        // 视者：对外 id 版；远端零包。
        let pkt = brx.try_recv().expect("viewer must receive outward update");
        assert_eq!(pkt.id, PLAY_UPDATE_MOB_EFFECT_S2C_ID);
        let (v, _) = UpdateMobEffect::decode_body(&pkt.body).unwrap();
        assert_eq!(v.entity_id, 1_000_000_001);
        assert_eq!(v.effect_id, EFFECT_STRENGTH);
        assert!(crx.try_recv().is_err(), "far conn must not receive view effects");
        // 同级更短：状态不变、两轨零包。
        let again = apply_and_notify(&hub, &ds, 1, EFFECT_STRENGTH, 0, 1800, EFFECT_FLAGS_POTION).unwrap();
        assert!(!again.changed);
        assert!(arx.try_recv().is_err() && brx.try_recv().is_err(), "unchanged apply must not re-send");
        // 高级覆盖重发（II）。
        let up = apply_and_notify(&hub, &ds, 1, EFFECT_STRENGTH, 1, 1800, EFFECT_FLAGS_POTION).unwrap();
        assert!(up.changed);
        let pkt = arx.try_recv().expect("stronger apply must re-send");
        let (v, _) = UpdateMobEffect::decode_body(&pkt.body).unwrap();
        assert_eq!((v.amplifier, v.duration), (1, 1800));
        let _ = brx.try_recv().expect("viewer must receive stronger update");
    }

    #[test]
    fn clear_and_notify_sends_remove_on_both_tracks_and_is_idempotent() {
        let (hub, arx, brx) = hub_pair();
        let ds = test_drops("clear");
        apply_and_notify(&hub, &ds, 1, EFFECT_SPEED, 0, 3600, EFFECT_FLAGS_POTION).unwrap();
        apply_and_notify(&hub, &ds, 1, EFFECT_STRENGTH, 0, 3600, EFFECT_FLAGS_POTION).unwrap();
        let _ = arx.try_recv(); // drain updates (self)
        let _ = arx.try_recv();
        let _ = brx.try_recv(); // drain updates (viewer)
        let _ = brx.try_recv();
        // 只清 speed：两轨各一张 RemoveMobEffect(speed)。
        let removed = clear_and_notify(&hub, &ds, 1, Some(EFFECT_SPEED));
        assert_eq!(removed.len(), 1);
        let pkt = arx.try_recv().expect("actor must receive remove");
        assert_eq!(pkt.id, PLAY_REMOVE_MOB_EFFECT_S2C_ID);
        assert_eq!(pkt.id, 0x4F);
        let (v, _) = RemoveMobEffect::decode_body(&pkt.body).unwrap();
        assert_eq!(v, RemoveMobEffect { entity_id: PLAYER_ENTITY_ID, effect_id: EFFECT_SPEED });
        let pkt = brx.try_recv().expect("viewer must receive outward remove");
        let (v, _) = RemoveMobEffect::decode_body(&pkt.body).unwrap();
        assert_eq!(v.entity_id, 1_000_000_001);
        assert_eq!(v.effect_id, EFFECT_SPEED);
        // 不存在的效果再清：空表零包（幂等，后台可重放）。
        let none = clear_and_notify(&hub, &ds, 1, Some(EFFECT_SPEED));
        assert!(none.is_empty());
        assert!(arx.try_recv().is_err() && brx.try_recv().is_err());
        // 全清剩余 strength。
        let rest = clear_and_notify(&hub, &ds, 1, None);
        assert_eq!(rest.len(), 1);
        assert_eq!(rest[0].effect_id, EFFECT_STRENGTH);
        assert!(ds.active_effects(1).is_empty());
        let pkt = arx.try_recv().expect("clear-all must notify actor");
        assert_eq!(pkt.id, PLAY_REMOVE_MOB_EFFECT_S2C_ID);
        let _ = brx.try_recv().expect("clear-all must notify viewer");
    }

    #[test]
    fn without_outward_entity_viewers_get_nothing_but_self_still_notified() {
        // visibility 关：只有 register 无 enable_player -> 本人不缺包、视者零包。
        let hub = BroadcastHub::new();
        let (atx, arx) = crossbeam_channel::unbounded();
        let (btx, brx) = crossbeam_channel::unbounded();
        hub.register(1, atx, 2, (0.0, 64.0, 0.0));
        hub.register(2, btx, 2, (1.0, 64.0, 0.0));
        let ds = test_drops("noview");
        let e = ActiveMobEffect::new(EFFECT_SPEED, 0, 3600, EFFECT_FLAGS_POTION);
        assert!(!send_update_to_viewers(&hub, 1, &e), "no outward entity -> no viewer fan-out");
        assert!(brx.try_recv().is_err());
        // apply_and_notify 本人轨照常。
        let applied = apply_and_notify(&hub, &ds, 1, EFFECT_SPEED, 0, 3600, EFFECT_FLAGS_POTION).unwrap();
        assert!(applied.changed);
        let pkt = arx.try_recv().expect("self track must work without visibility");
        assert_eq!(pkt.id, PLAY_UPDATE_MOB_EFFECT_S2C_ID);
        assert!(brx.try_recv().is_err());
        // 过期清除同理：send_remove_notify 本人轨 true、视者零包。
        assert!(send_remove_notify(&hub, 1, EFFECT_SPEED));
        let pkt = arx.try_recv().expect("self remove must arrive");
        assert_eq!(pkt.id, PLAY_REMOVE_MOB_EFFECT_S2C_ID);
        assert!(brx.try_recv().is_err());
    }
}
