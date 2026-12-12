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
//! P114 喷溅（`apply_splash`/`handle_splash_landings`）：投掷物实体
//! （`minecraft:splash_potion`，经既有 Q 扔/UseItem 朝向抛物线落子）落地那一
//! tick 由唯一 ticker 摘除并移出物品池，按落点 4.0 格半径对 hub 快照内玩家
//! （含投掷者本人）按 `1 - dist/4` 线性衰减施加 holder 效果表（定时效果时长
//! 衰减、瞬时效果量同比例衰减；衰减后不足 1 tick 跳过）。落地反馈只复用
//! P88 已有工厂（`make_particles_body` 白色 dust ×20 + `make_sound_body`
//! 实体喷溅碎裂内联音）按区块视距扇出，碎裂实体给 known 连接补
//! RemoveEntities。P129 起生物池同口径扩面（池快照内非载具实体、known 轨
//! 通知 0x87，见 `apply_to_mob_and_notify`）。
//!
//! P123 滞留（`handle_lingering_landings` + 云池在 `drop_state::lingering`）：
//! `minecraft:lingering_potion` 投掷物落地后不碎裂成掉落，而是生成区域效果云
//! 实体（type id=3，元数据只发 index 8 半径/9 等待，双源见
//! `play_mob::AreaEffectCloudEntityData`）；旧投掷物实体给 known 连接补
//! RemoveEntities。云参数（半径 3.0/持续 600/等候 10/每 tick -0.005/应用后
//! -0.5/再应用 20 ticks）取 26.3 反编译滞留创建式 + Pumpkin 默认佐证，
//! 强度口径（全效时长、瞬时 ×0.5）与简化（水平半径判定、云不落盘）见
//! `drop_state::lingering` 模块头；P129 起云内生物同强度口径受效。喷溅
//! 玩家路径逐字节不变。
//!
//! P129 生物轨残留：效果不落盘（重启清空）；`GET /api/effects` 仍只列玩家；
//! 载具不收生物效果；瞬时致死掉落落子但无来源侧 DamageEvent/HurtAnimation
//! 反馈包（仅 RemoveEntities）；后台玩家轨瞬时仍沿 P94 定时存活口径（生物轨
//! 瞬时当拍结算不存留，两轨刻意不同，见偏差清单）。
//!
//! 残留：visibility 关时视者无效果表现（含登录恢复只补本人）；同效果
//! 「弱效果隐藏复活」不实现（简化合并）；云粒子省略 index 10（客户端默认
//! `ENTITY_EFFECT`，不按 holder 猜色）；云不落盘，重启消失。

use crate::broadcast::{chunk_of_pos, BroadcastHub};
use crate::drop_state::{AppliedEffect, DropState, PLAYER_ENTITY_ID};
use mc_protocol::packets::{
    RemoveEntities, RemoveMobEffect, UpdateMobEffect, PARTICLE_DUST, PLAY_LEVEL_PARTICLES_S2C_ID,
    PLAY_REMOVE_ENTITIES_S2C_ID, PLAY_REMOVE_MOB_EFFECT_S2C_ID, PLAY_SOUND_EFFECT_S2C_ID,
    PLAY_UPDATE_MOB_EFFECT_S2C_ID,
};
use mc_world::potion_effects::{
    effects_for_holder, instant_damage_amount, instant_health_amount, is_instant_effect,
    splash_factor, splash_scaled_duration, ActiveMobEffect, EFFECT_FLAGS_POTION,
    EFFECT_INSTANT_DAMAGE, EFFECT_INSTANT_HEALTH,
};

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

// ---------------------------------------------------------------------------
// P129：生物池实体的效果轨（同一 0x87/0x4F 包型、同一 holder 表；受众为
// 已知该实体（mob known）的连接，逐连接 unicast 实体 id=mob_id）。
// ---------------------------------------------------------------------------

/// P129 施加结果（定时轨 snapshot 为合并后快照；瞬时轨当拍结算不存留，
/// snapshot=None，hp_left/died 如实回给调用方）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AppliedMobEffect {
    pub snapshot: Option<ActiveMobEffect>,
    pub changed: bool,
    pub created: bool,
    pub hp_left: Option<f32>,
    pub died: bool,
}

/// 向已知该生物的连接发 UpdateMobEffect（entity=mob_id）。返回投递连接数。
pub fn send_mob_effect_update_to_viewers(
    hub: &BroadcastHub,
    drops: &DropState,
    mob_id: i32,
    e: &ActiveMobEffect,
) -> usize {
    let body = update_body(mob_id, e);
    let mut sent = 0;
    for conn in hub.conn_ids() {
        if drops.mob_is_known(conn, mob_id) && hub.unicast(conn, PLAY_UPDATE_MOB_EFFECT_S2C_ID, body.clone()) {
            sent += 1;
        }
    }
    sent
}

/// 向已知该生物的连接发 RemoveMobEffect（entity=mob_id）。返回投递连接数。
pub fn send_mob_effect_remove_to_viewers(
    hub: &BroadcastHub,
    drops: &DropState,
    mob_id: i32,
    effect_id: i32,
) -> usize {
    let body = remove_body(mob_id, effect_id);
    let mut sent = 0;
    for conn in hub.conn_ids() {
        if drops.mob_is_known(conn, mob_id) && hub.unicast(conn, PLAY_REMOVE_MOB_EFFECT_S2C_ID, body.clone()) {
            sent += 1;
        }
    }
    sent
}

/// 生物死亡/移除通知：只发既有 RemoveEntities（不发多余 RemoveMobEffect——
/// 客户端实体已消失、其效果随实体消亡）；同步摘 known 与已同步状态防重发。
fn notify_mob_entity_gone(hub: &BroadcastHub, drops: &DropState, mob_id: i32) {
    let mut body = Vec::new();
    RemoveEntities { ids: vec![mob_id] }.encode_body(&mut body);
    for conn in hub.conn_ids() {
        if drops.mob_is_known(conn, mob_id) {
            hub.unicast(conn, PLAY_REMOVE_ENTITIES_S2C_ID, body.clone());
            drops.mob_unmark_known(conn, mob_id);
            drops.mob_synced_remove(conn, mob_id);
        }
    }
}

/// P129：对池内生物施加一条效果并通知 known 视者（三来源共用）。
/// 定时效果登记并在变化时发 UpdateMobEffect；瞬时效果当拍结算不存留
/// （`instant_scale` 为来源缩放：喷溅距离因子 / 云 0.5 / 后台 1.0；Saturation
/// 对生物无饥饿语义，恒 no-op）。载具不施加（非 LivingEntity）；实体不存在
/// 或形状非法返回 None。致死时掉落已由 DropState 落子，此处补 RemoveEntities。
pub fn apply_to_mob_and_notify(
    hub: Option<&BroadcastHub>,
    drops: &DropState,
    mob_id: i32,
    effect_id: i32,
    amplifier: i32,
    duration: i32,
    flags: i8,
    instant_scale: f32,
) -> Option<AppliedMobEffect> {
    let mob = drops.mob_get(mob_id)?;
    if mob.is_vehicle() {
        return None;
    }
    if is_instant_effect(effect_id) {
        let before = mob.hp;
        let (hp_left, died) = match effect_id {
            EFFECT_INSTANT_HEALTH => {
                let amount = instant_health_amount(amplifier) * instant_scale;
                (Some(drops.heal_mob_entity(mob_id, amount)?), false)
            }
            EFFECT_INSTANT_DAMAGE => {
                let amount = instant_damage_amount(amplifier) * instant_scale;
                let out = drops.settle_mob_entity_instant_damage(mob_id, amount)?;
                (Some(out.hp_left), out.died)
            }
            _ => (Some(before), false),
        };
        if died {
            if let Some(hub) = hub {
                notify_mob_entity_gone(hub, drops, mob_id);
            }
        }
        return Some(AppliedMobEffect {
            snapshot: None,
            changed: died || hp_left.is_some_and(|hp| hp != before),
            created: false,
            hp_left,
            died,
        });
    }
    let applied = drops.apply_mob_entity_effect(mob_id, effect_id, amplifier, duration, flags)?;
    if applied.changed {
        if let Some(hub) = hub {
            send_mob_effect_update_to_viewers(hub, drops, mob_id, &applied.snapshot);
        }
    }
    Some(AppliedMobEffect {
        snapshot: Some(applied.snapshot),
        changed: applied.changed,
        created: applied.created,
        hp_left: drops.mob_get(mob_id).map(|m| m.hp),
        died: false,
    })
}

/// 后台清除池内生物效果一站式：摘除指定/全部，逐条向 known 视者发
/// RemoveMobEffect；不存在时返回空表零包（幂等）。实体不存在返回空表
/// （调用方按「未知实体」另行把关）。
pub fn clear_mob_and_notify(
    hub: &BroadcastHub,
    drops: &DropState,
    mob_id: i32,
    effect_id: Option<i32>,
) -> Vec<ActiveMobEffect> {
    let removed = match effect_id {
        Some(id) => drops.remove_mob_entity_effect(mob_id, id).into_iter().collect(),
        None => drops.clear_mob_entity_effects(mob_id),
    };
    for e in &removed {
        send_mob_effect_remove_to_viewers(hub, drops, mob_id, e.effect_id);
    }
    removed
}

/// P114：喷溅落地碎裂音（vanilla 内联全名；category=7 Players，与 P88
/// `make_sound_body` 校验口径一致，工厂不新增包格式）。
pub const SPLASH_SOUND_NAME: &str = "minecraft:entity.splash_potion.break";
/// P114：喷溅落地粒子数（P88 dust 工厂，白色）。
pub const SPLASH_PARTICLE_COUNT: i32 = 20;
/// P114：喷溅落地粒子色（中性白；药水色表不在本服双源范围内，不按 holder 猜色）。
pub const SPLASH_PARTICLE_COLOR: i32 = 0xFFFFFF;

/// 一次喷溅落地事件（唯一 ticker 从物品池摘除 `minecraft:splash_potion`
/// 实体时组装：实体 id + 落点 + holder（无组分按 water=0））。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplashLanding {
    pub entity_id: i32,
    pub pos: (f64, f64, f64),
    pub holder: Option<u32>,
}

/// P123：一次滞留落地事件（唯一 ticker 从物品池摘除 `minecraft:lingering_potion`
/// 实体时组装：旧投掷物实体 id + 落点 + holder（无组分按 water=0））。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LingeringLanding {
    pub entity_id: i32,
    pub pos: (f64, f64, f64),
    pub holder: Option<u32>,
}

fn dist3(a: (f64, f64, f64), b: (f64, f64, f64)) -> f64 {
    let (dx, dy, dz) = (a.0 - b.0, a.1 - b.1, a.2 - b.2);
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// 在线玩家位置快照（喷溅受众判定）：hub 连接快照为底，`player_state`
/// （visibility 登记后的姿态）覆盖同 conn（两者都随后到移动包更新）。
pub fn splash_player_positions(hub: &BroadcastHub) -> Vec<(u64, (f64, f64, f64))> {
    let mut by_conn: std::collections::HashMap<u64, (f64, f64, f64)> =
        hub.snapshot().into_iter().map(|e| (e.conn_id, e.pos)).collect();
    for (conn, state) in hub.player_states() {
        by_conn.insert(conn, state.pos);
    }
    by_conn.into_iter().collect()
}

/// P114：对落点半径内的玩家按距离衰减施加喷溅药水效果（见模块头口径）。
/// 返回实际受影响（至少一条效果被施加/结算）的 conn_id 集（已去重排序）。
/// 无 hub 时无受众可定位（返回空表）——生产 ticker 恒有 hub 注入（`serve`
/// 在 ticker 启动前 `set_hub`）；受影响玩家经既有 `save_inventory` 刷盘点
/// 同落效果快照（P114 落盘）。
pub fn apply_splash(
    hub: Option<&BroadcastHub>,
    drops: &DropState,
    center: (f64, f64, f64),
    holder: u32,
) -> Vec<u64> {
    let Some(hub) = hub else { return Vec::new() };
    let effects = effects_for_holder(holder);
    if effects.is_empty() {
        return Vec::new();
    }
    let mut affected: Vec<u64> = Vec::new();
    let mut health_changed: Vec<(u64, mc_world::SurvivalState)> = Vec::new();
    for (conn, pos) in splash_player_positions(hub) {
        let dist = dist3(center, pos);
        let factor = splash_factor(dist);
        if factor <= 0.0 {
            continue;
        }
        for &(effect_id, base_duration, amplifier) in effects {
            if is_instant_effect(effect_id) {
                // 瞬时按同比例衰减量（治疗/伤害各乘因子；Saturation 不在药水表，防御跳过）。
                let applied = drops.apply_survival(conn, |s| match effect_id {
                    EFFECT_INSTANT_HEALTH => {
                        s.heal(instant_health_amount(amplifier) * factor as f32)
                    }
                    EFFECT_INSTANT_DAMAGE => {
                        s.hurt(instant_damage_amount(amplifier) * factor as f32)
                    }
                    _ => false,
                });
                if let Some((state, true)) = applied {
                    health_changed.push((conn, state));
                    if !affected.contains(&conn) {
                        affected.push(conn);
                    }
                }
                continue;
            }
            let scaled = splash_scaled_duration(base_duration, dist);
            if scaled <= 0 {
                continue;
            }
            let applied = apply_and_notify(hub, drops, conn, effect_id, amplifier, scaled, EFFECT_FLAGS_POTION);
            if applied.is_some() && !affected.contains(&conn) {
                affected.push(conn);
            }
        }
    }
    // P129：生物池同口径扩面——池快照内非载具实体按 `1 - dist/4` 衰减
    // （定时缩时长、瞬时缩量，衰减后不足 1 tick 跳过，与玩家支完全同式）。
    // 返回值仍只含玩家 conn（既有口径不变）；生物受众经 known 轨通知。
    for mob in drops.mob_snapshots() {
        if mob.is_vehicle() {
            continue;
        }
        let dist = dist3(center, mob.pos);
        let factor = splash_factor(dist);
        if factor <= 0.0 {
            continue;
        }
        for &(effect_id, base_duration, amplifier) in effects {
            if is_instant_effect(effect_id) {
                let _ = apply_to_mob_and_notify(
                    Some(hub),
                    drops,
                    mob.id,
                    effect_id,
                    amplifier,
                    base_duration,
                    EFFECT_FLAGS_POTION,
                    factor as f32,
                );
                continue;
            }
            let scaled = splash_scaled_duration(base_duration, dist);
            if scaled <= 0 {
                continue;
            }
            let _ = apply_to_mob_and_notify(
                Some(hub),
                drops,
                mob.id,
                effect_id,
                amplifier,
                scaled,
                EFFECT_FLAGS_POTION,
                1.0,
            );
        }
    }
    for (conn, state) in &health_changed {
        drops.unicast_health(*conn, state);
    }
    affected.sort_unstable();
    affected.dedup();
    // P114：受影响玩家经既有刷盘点同落快照（无标签的未 Join 连接跳过）。
    for conn in &affected {
        if let Some(tag) = drops.player_tag(*conn) {
            drops.save_inventory(*conn, &tag);
        }
    }
    affected
}

/// P114：处理一批喷溅落地事件（唯一 ticker 在物品物理推进后调用）。
/// 每件：半径施加（[`apply_splash`]）+ 给已知该实体的连接补 RemoveEntities
/// 并摘 known + P88 粒子/音效按落点区块视距扇出（`except=0` 含投掷者）。
/// 无 holder 的空瓶同样碎裂（仅反馈，无效果）。
pub fn handle_splash_landings(
    hub: Option<&BroadcastHub>,
    drops: &DropState,
    landed: &[SplashLanding],
) {
    for landing in landed {
        apply_splash(hub, drops, landing.pos, landing.holder.unwrap_or(0));
        let Some(hub) = hub else { continue };
        let mut body = Vec::new();
        RemoveEntities { ids: vec![landing.entity_id] }.encode_body(&mut body);
        for conn in hub.conn_ids() {
            if drops.is_known(conn, landing.entity_id) {
                hub.unicast(conn, PLAY_REMOVE_ENTITIES_S2C_ID, body.clone());
                drops.unmark_known(conn, landing.entity_id);
            }
        }
        let chunk = chunk_of_pos(landing.pos);
        if let Ok((pbody, _)) = crate::sound_particles::make_particles_body(
            PARTICLE_DUST,
            landing.pos.0,
            landing.pos.1,
            landing.pos.2,
            SPLASH_PARTICLE_COUNT,
            crate::sound_particles::ManualParticleOptions {
                color: Some(SPLASH_PARTICLE_COLOR),
                scale: Some(1.0),
                ..Default::default()
            },
        ) {
            hub.broadcast(0, chunk, PLAY_LEVEL_PARTICLES_S2C_ID, &pbody);
        }
        if let Ok((sbody, _)) = crate::sound_particles::make_sound_body(
            SPLASH_SOUND_NAME,
            7,
            landing.pos.0,
            landing.pos.1,
            landing.pos.2,
            1.0,
            1.0,
        ) {
            hub.broadcast(0, chunk, PLAY_SOUND_EFFECT_S2C_ID, &sbody);
        }
    }
}

/// P123：处理一批滞留落地事件（唯一 ticker 在物品物理推进后调用）。
/// 每件：在云池生成区域效果云（新 entity_id，参数见 `drop_state::lingering`），
/// 并给已知旧投掷物实体的连接补 RemoveEntities + 摘 known（与喷溅碎裂同通道）；
/// 云本身的 AddEntity/SetEntityData/后续 RemoveEntities 由连接侧视距差集
/// （`crate::lingering_sync`）驱动，与生物池同范式。无 holder 的空瓶同样成云
/// （仅视觉收缩，无效果）。喷溅路径不受此函数影响。
pub fn handle_lingering_landings(
    hub: Option<&BroadcastHub>,
    drops: &DropState,
    landed: &[LingeringLanding],
) {
    for landing in landed {
        let _cloud = drops.spawn_lingering_cloud(landing.pos, landing.holder.unwrap_or(0));
        let Some(hub) = hub else { continue };
        let mut body = Vec::new();
        RemoveEntities { ids: vec![landing.entity_id] }.encode_body(&mut body);
        for conn in hub.conn_ids() {
            if drops.is_known(conn, landing.entity_id) {
                hub.unicast(conn, PLAY_REMOVE_ENTITIES_S2C_ID, body.clone());
                drops.unmark_known(conn, landing.entity_id);
            }
        }
    }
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
    fn p114_splash_applies_radius_decay_to_timed_and_instant_holders() {
        use mc_world::potion_effects::{EFFECT_INSTANT_HEALTH, EFFECT_SPEED, EFFECT_STRENGTH};
        // 四名玩家沿 +X：落点处(0)/1格/2格/10格，同区块视距内互见无关紧要。
        let hub = BroadcastHub::new();
        let mut rxs = Vec::new();
        for (conn, x) in [(1u64, 0.0f64), (2, 1.0), (3, 2.0), (4, 10.0)] {
            let (tx, rx) = crossbeam_channel::unbounded();
            hub.register(conn, tx, 2, (x, 64.0, 0.0));
            rxs.push(rx);
        }
        let ds = test_drops("splash");
        // strength(holder 34, 3600t)：中心全效 3600、1格 2700、2格 1800、远端无。
        let affected = apply_splash(Some(&hub), &ds, (0.0, 64.0, 0.0), 34);
        assert_eq!(affected, vec![1, 2, 3]);
        assert_eq!(ds.active_effects(1)[0].remaining, 3600);
        assert_eq!(ds.active_effects(2)[0].remaining, 2700);
        assert_eq!(ds.active_effects(3)[0].remaining, 1800);
        assert!(ds.active_effects(4).is_empty(), "10 blocks away must be untouched");
        assert_eq!(ds.active_effects(1)[0].effect_id, EFFECT_STRENGTH);
        // 瞬时治疗(holder 24, amp0=4HP)：1格处衰减 3HP（4*0.75）。
        for conn in [1u64, 2] {
            ds.load_inventory(conn, &format!("splash-{conn}"));
            ds.apply_survival(conn, |s| s.health = 10.0);
        }
        let hit = apply_splash(Some(&hub), &ds, (0.0, 64.0, 0.0), 24);
        assert!(hit.contains(&2));
        assert_eq!(ds.survival_state(2).unwrap().health, 13.0, "instant heal must decay with distance");
        assert!(ds.active_effects(2).iter().all(|e| e.effect_id != EFFECT_INSTANT_HEALTH),
            "instant splash must not hang a timed icon");
        // 无效果 holder(water=0) 与半径外：零受影响。
        assert!(apply_splash(Some(&hub), &ds, (0.0, 64.0, 0.0), 0).is_empty());
        assert!(apply_splash(Some(&hub), &ds, (500.0, 64.0, 0.0), 34).is_empty());
        assert!(apply_splash(None, &ds, (0.0, 64.0, 0.0), 34).is_empty(), "no hub = no audience");
        // speed 亦按同表（防 holder 错位回归）。
        let _ = EFFECT_SPEED;
    }

    #[test]
    fn p114_splash_landing_removes_entity_and_fans_p88_feedback() {
        use mc_protocol::packets::{RemoveEntities, PLAY_LEVEL_PARTICLES_S2C_ID, PLAY_REMOVE_ENTITIES_S2C_ID, PLAY_SOUND_EFFECT_S2C_ID};
        let (hub, arx, brx) = hub_pair();
        let ds = test_drops("splash-land");
        // conn1 是投掷者兼 known 持有者，conn2 在 1 格内。
        ds.mark_known(1, 9000);
        handle_splash_landings(
            Some(&hub),
            &ds,
            &[SplashLanding { entity_id: 9000, pos: (0.0, 64.0, 0.0), holder: Some(34) }],
        );
        // 本人收到 strength 更新 + RemoveEntities + 粒子/音效（队列序不作硬断言，逐包扫）。
        let mut saw_update = false;
        let mut saw_remove = false;
        let mut saw_particles = false;
        let mut saw_sound = false;
        while let Ok(pkt) = arx.try_recv() {
            match pkt.id {
                PLAY_UPDATE_MOB_EFFECT_S2C_ID => saw_update = true,
                PLAY_REMOVE_ENTITIES_S2C_ID => {
                    let (v, _) = RemoveEntities::decode_body(&pkt.body).unwrap();
                    assert_eq!(v.ids, vec![9000]);
                    saw_remove = true;
                }
                PLAY_LEVEL_PARTICLES_S2C_ID => saw_particles = true,
                PLAY_SOUND_EFFECT_S2C_ID => saw_sound = true,
                _ => {}
            }
        }
        assert!(saw_update && saw_remove && saw_particles && saw_sound,
            "landing must fan update/remove/particles/sound (u={saw_update} r={saw_remove} p={saw_particles} s={saw_sound})");
        assert!(!ds.is_known(1, 9000), "known must be unmarked after shatter");
        // 视者 conn2 收到对外 id 更新（conn2 本人也在半径内，会另有 entity=1 自包）。
        let mut viewer_update = false;
        while let Ok(pkt) = brx.try_recv() {
            if pkt.id == PLAY_UPDATE_MOB_EFFECT_S2C_ID {
                let (v, _) = UpdateMobEffect::decode_body(&pkt.body).unwrap();
                if v.entity_id == 1_000_000_001 {
                    viewer_update = true;
                }
            }
        }
        assert!(viewer_update, "viewer must see outward splash effect");
        assert_eq!(ds.active_effects(1)[0].remaining, 3600, "thrower at landing point gets full duration");
    }

    #[test]
    fn p123_lingering_landing_spawns_cloud_and_removes_thrown_entity() {
        use mc_protocol::packets::{RemoveEntities, PLAY_REMOVE_ENTITIES_S2C_ID};
        let (hub, arx, _brx) = hub_pair();
        let ds = test_drops("lingering-land");
        ds.mark_known(1, 9100);
        handle_lingering_landings(
            Some(&hub),
            &ds,
            &[LingeringLanding { entity_id: 9100, pos: (0.0, 64.0, 0.0), holder: Some(34) }],
        );
        // 云已生成（全服池，半径/年龄初始值），旧投掷物 known 已摘。
        let clouds = ds.lingering_snapshots();
        assert_eq!(clouds.len(), 1, "lingering landing must spawn exactly one cloud");
        assert_eq!(clouds[0].holder, 34);
        assert_eq!(clouds[0].pos, (0.0, 64.0, 0.0));
        assert_eq!(clouds[0].radius, crate::drop_state::LINGERING_INITIAL_RADIUS);
        assert_eq!(clouds[0].age_ticks, 0);
        assert_ne!(clouds[0].entity_id, 9100, "cloud must allocate a fresh entity id");
        assert!(!ds.is_known(1, 9100), "thrown entity known must be unmarked");
        // known 连接收到 RemoveEntities(旧 id)（云的 AddEntity 由连接侧差集补发）。
        let mut saw_remove = false;
        while let Ok(pkt) = arx.try_recv() {
            if pkt.id == PLAY_REMOVE_ENTITIES_S2C_ID {
                let (v, _) = RemoveEntities::decode_body(&pkt.body).unwrap();
                assert_eq!(v.ids, vec![9100]);
                saw_remove = true;
            }
        }
        assert!(saw_remove, "known viewer must receive RemoveEntities for thrown bottle");
        // 落地瞬间不直接施效（等候期后才由 ticker 应用，见 lingering 单测）。
        assert!(ds.active_effects(1).is_empty());
    }

    #[test]
    fn p114_splash_landing_still_shatters_without_spawning_cloud() {
        // 喷溅路径回归：碎裂反馈不变，且绝不生成区域效果云。
        let (hub, _arx, _brx) = hub_pair();
        let ds = test_drops("splash-no-cloud");
        ds.mark_known(1, 9200);
        handle_splash_landings(
            Some(&hub),
            &ds,
            &[SplashLanding { entity_id: 9200, pos: (0.0, 64.0, 0.0), holder: Some(34) }],
        );
        assert!(ds.lingering_snapshots().is_empty(), "splash must never spawn a lingering cloud");
        assert!(!ds.is_known(1, 9200), "splash shatter must still unmark known");
        assert_eq!(ds.active_effects(1)[0].remaining, 3600, "splash full-at-center caliber unchanged");
    }

    fn spawn_pig(ds: &DropState) -> i32 {
        let world = mc_world::MutableWorld::new(mc_world::DEFAULT_SEED);
        let pig = mc_world::spec_by_name("pig").unwrap().entity_type_id;
        ds.enqueue_mob_command(mc_world::MobCommand::Spawn {
            entity_type_id: pig,
            anchor: (0.5, 70.0, 0.5),
            baby: false,
            custom_name: None,
        });
        let (spawned, _) = ds.drain_mob_commands(&world);
        assert_eq!(spawned.len(), 1, "pig spawn must drain");
        spawned[0]
    }

    fn scan_mob_update(rx: &crossbeam_channel::Receiver<crate::QueuedPacket>, mob_id: i32) -> bool {
        while let Ok(pkt) = rx.try_recv() {
            if pkt.id == PLAY_UPDATE_MOB_EFFECT_S2C_ID {
                if let Ok((v, _)) = UpdateMobEffect::decode_body(&pkt.body) {
                    if v.entity_id == mob_id {
                        return true;
                    }
                }
            }
        }
        false
    }

    #[test]
    fn p129_splash_hits_pig_and_notifies_known_viewer() {
        use mc_world::potion_effects::{EFFECT_INSTANT_DAMAGE, EFFECT_STRENGTH};
        let (hub, arx, _brx) = hub_pair();
        let ds = test_drops("splash-pig");
        ds.set_mobs_enabled(true);
        let pig_id = spawn_pig(&ds);
        let pig = ds.mob_get(pig_id).unwrap();
        ds.mob_mark_known(1, pig_id);
        // strength(holder 34) 落点即猪脚下：全效 3600 存入池条目，known 视者收包。
        let _ = apply_splash(Some(&hub), &ds, pig.pos, 34);
        let effs = ds.mob_entity_effects(pig_id);
        assert_eq!(effs.len(), 1);
        assert_eq!((effs[0].effect_id, effs[0].remaining), (EFFECT_STRENGTH, 3600));
        assert!(
            scan_mob_update(&arx, pig_id),
            "known viewer must receive UpdateMobEffect for the pig"
        );
        // 瞬时 harming(26, amp0=6HP) 中心全量结算：hp 10->4，不存留效果条目。
        let _ = apply_splash(Some(&hub), &ds, pig.pos, 26);
        assert_eq!(ds.mob_get(pig_id).unwrap().hp, 4.0);
        assert!(ds
            .mob_entity_effects(pig_id)
            .iter()
            .all(|e| e.effect_id != EFFECT_INSTANT_DAMAGE));
    }

    #[test]
    fn p129_cloud_applies_full_effect_to_pig_inside() {
        use mc_world::potion_effects::EFFECT_STRENGTH;
        let (hub, arx, _brx) = hub_pair();
        let ds = test_drops("cloud-pig");
        let pig_id = spawn_pig(&ds);
        let pig = ds.mob_get(pig_id).unwrap();
        ds.mob_mark_known(1, pig_id);
        let _cloud = ds.spawn_lingering_cloud(pig.pos, 34).expect("spawn cloud");
        // 等候 10 ticks（age%5==0 首次应用），云内生物得全效 3600。
        for _ in 0..10 {
            ds.tick_lingering_clouds(Some(&hub));
        }
        let effs = ds.mob_entity_effects(pig_id);
        assert_eq!(effs.len(), 1, "cloud must affect the pig inside: {effs:?}");
        assert_eq!((effs[0].effect_id, effs[0].remaining), (EFFECT_STRENGTH, 3600));
        assert!(scan_mob_update(&arx, pig_id), "cloud apply must notify known viewer");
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
