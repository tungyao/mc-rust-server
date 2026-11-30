//! sound_particles: P88 音效/粒子服务端落点（只兼容 26.3/777）。
//!
//! 口径（最小可用，不做全量事件表；字段含义见
//! `mc_protocol::packets::play_effects`，包号/布局 Pumpkin 真源 + wiki +
//! data/777 三方确认）：
//! - 方块破坏/放置（`apply_block_outcome` 内实际落子时）：LevelEvent 2001
//!  （`data` = 旧 blockstate（破坏）/ 新 blockstate（放置），global=false）+
//!   LevelParticles `block`(1)（同 blockstate，方块中心，30 粒；客户端收到
//!   2001 自带破坏粒子+破坏音，本组为强调）。走 `hub.broadcast` 视距扇出
//!   （`except` = 操作者，Ack 仍只回本人；与 0x08 同口径）。
//! - 爆炸/TNT：本服无爆炸系统（无 TNT 点燃/苦力怕），只提供
//!   `broadcast_explosion`（LevelEvent 1023 + global=true 全服 `broadcast_all`）
//!   供未来/TNT/后台手动触发；vanilla 真爆炸走 `Explode` 0x24（残留，不做）。
//! - 进服/重生/传送：SoundEffect 一次（`entity.player.levelup` 内联，
//!   category Players，音量 1.0/音高 1.0/seed 0，直写本人，不进 hub）。
//!   传送路径只有 Join 首发与重生回城两处（本服无 /tp），两处各一次，不重复。
//! - 后台手动触发（`POST /api/effects/sound` + `/api/effects/particles`，
//!   见 `mc-server/src/admin_effects.rs`）：`make_sound_body` /
//!   `make_particles_body` 做 400 口径校验（坏名/坏分类/坏坐标/未知或未实现粒子/
//!   缺 blockstate/坏 count），通过后按给定方块视距扇出，返回接收者数。
//! - 开关 `sound_particles` 默认关闭，旧包流逐字节不变；生产入口显式打开。
//!
//! 残留：爆炸完整表现（Explode 0x24 knockback/粒子池）；item/vibration/trail
//! 等复杂粒子 data；SoundEvent registry id 发送（服务端恒内联）；
//! AdminState 无声音/粒子快照（无状态可查，纯触发）。

use crate::broadcast::BroadcastHub;
use mc_protocol::packets::{
    LevelEvent, LevelParticles, ParticleData, SoundCategory, SoundEffect, SoundEventRef,
    LEVEL_EVENT_BLOCK_BREAK, LEVEL_EVENT_EXPLOSION_STANDIN, PARTICLE_BLOCK,
    PARTICLE_BLOCK_CRUMBLE, PARTICLE_BLOCK_MARKER, PARTICLE_DUST,
    PARTICLE_DUST_COLOR_TRANSITION, PARTICLE_DUST_PILLAR, PARTICLE_FALLING_DUST,
    PARTICLE_MAX_KNOWN_ID, PLAY_LEVEL_EVENT_S2C_ID, PLAY_LEVEL_PARTICLES_S2C_ID,
};
use mc_world::AIR_BLOCK_ID;

/// 进服/重生/传送提示音（vanilla 全名；服务端恒内联，不查注册表）。
pub const JOIN_SOUND_NAME: &str = "minecraft:entity.player.levelup";
/// 重生/传送提示音（与进服同音，一次性反馈；传送路径只有重生回城）。
pub const RESPAWN_SOUND_NAME: &str = "minecraft:entity.player.levelup";
/// 提示音分类（玩家相关；Pumpkin `SoundCategory::Players` = 7）。
pub const ANNOUNCE_SOUND_CATEGORY: SoundCategory = SoundCategory::Players;
/// 提示音音量/音高（vanilla 上限 1.0/0.5..=2.0 内取值，原样透传）。
pub const ANNOUNCE_VOLUME: f32 = 1.0;
pub const ANNOUNCE_PITCH: f32 = 1.0;
/// 提示音 seed（选声变体用；固定 0 保证同包可复现，vanilla 用随机）。
pub const ANNOUNCE_SEED: i64 = 0;

/// 破坏粒子预设：方块中心 + 30 粒 + 0.5  spread + 0.3 同速（Pumpkin 三轴同值）。
pub const BREAK_PARTICLE_COUNT: i32 = 30;
pub const BREAK_PARTICLE_SPREAD: f32 = 0.5;
pub const BREAK_PARTICLE_SPEED: f32 = 0.3;

/// 后台手动触发校验错误（admin 层按此映射 400 文案，与 P85/P86 同形）。
#[derive(Debug, Clone, PartialEq)]
pub enum EffectOpError {
    BadSound(String),
    BadCategory(i32),
    BadPos(String),
    BadVolume(f32),
    BadPitch(f32),
    UnknownParticle(i32),
    UnsupportedParticle(i32),
    MissingBlockState(i32),
    BadState(i32),
    BadCount(i32),
    BadColor(String),
    BadScale(f32),
}

/// 进服提示音包体（本人直写；pos 取脚底中心，×8 定点由 codec 一次缩放）。
pub fn join_sound_body(pos: (f64, f64, f64)) -> Vec<u8> {
    let mut body = Vec::new();
    SoundEffect::direct(
        JOIN_SOUND_NAME,
        ANNOUNCE_SOUND_CATEGORY,
        pos,
        ANNOUNCE_VOLUME,
        ANNOUNCE_PITCH,
        ANNOUNCE_SEED,
    )
    .encode_body(&mut body);
    body
}

/// 重生/传送提示音包体（与进服同音；pos 取重生脚底中心）。
pub fn respawn_sound_body(pos: (f64, f64, f64)) -> Vec<u8> {
    let mut body = Vec::new();
    SoundEffect::direct(
        RESPAWN_SOUND_NAME,
        ANNOUNCE_SOUND_CATEGORY,
        pos,
        ANNOUNCE_VOLUME,
        ANNOUNCE_PITCH,
        ANNOUNCE_SEED,
    )
    .encode_body(&mut body);
    body
}

/// 方块破坏/放置 LevelEvent 包体（2001；破坏取旧 blockstate，放置取新；
// global=false，客户端按距离衰减，与 0x08 视距扇出同口径）。
pub fn break_level_event_body(x: i32, y: i32, z: i32, blockstate: i32) -> Vec<u8> {
    let mut body = Vec::new();
    LevelEvent {
        event: LEVEL_EVENT_BLOCK_BREAK,
        x,
        y,
        z,
        data: blockstate,
        disable_relative_volume: false,
    }
    .encode_body(&mut body);
    body
}

/// 方块破坏/放置粒子包体（`block`(1) 同 blockstate；方块中心；30 粒固定预设）。
pub fn break_particles_body(x: i32, y: i32, z: i32, blockstate: i32) -> Vec<u8> {
    let mut body = Vec::new();
    LevelParticles::uniform(
        PARTICLE_BLOCK,
        ParticleData::BlockState { state: blockstate },
        (x as f64 + 0.5, y as f64 + 0.5, z as f64 + 0.5),
        (BREAK_PARTICLE_SPREAD, BREAK_PARTICLE_SPREAD, BREAK_PARTICLE_SPREAD),
        BREAK_PARTICLE_SPEED,
        BREAK_PARTICLE_COUNT,
    )
    .encode_body(&mut body);
    body
}

/// 爆炸 LevelEvent 包体（1023 wither 占位 + global=true；vanilla 真爆炸走
/// `Explode` 0x24，本任务不做，见模块头残留）。
pub fn explosion_level_event_body(x: i32, y: i32, z: i32) -> Vec<u8> {
    let mut body = Vec::new();
    LevelEvent {
        event: LEVEL_EVENT_EXPLOSION_STANDIN,
        x,
        y,
        z,
        data: 0,
        disable_relative_volume: true,
    }
    .encode_body(&mut body);
    body
}

/// 破坏/放置效果扇出（视距内其它连接；`except` = 操作者本人；
// `new_id == AIR` 为破坏（data 取旧），否则为放置/替换（data 取新））。
/// 无变化（old==new）直接返回（回滚包不带效果）。
pub fn broadcast_break_effects(
    hub: &BroadcastHub,
    except: u64,
    x: i32,
    y: i32,
    z: i32,
    old_id: u16,
    new_id: u16,
) {
    if old_id == new_id {
        return;
    }
    let state = if new_id == AIR_BLOCK_ID { old_id } else { new_id } as i32;
    let chunk = mc_world::chunk_of_block(x, z);
    hub.broadcast(except, chunk, PLAY_LEVEL_EVENT_S2C_ID, &break_level_event_body(x, y, z, state));
    hub.broadcast(
        except,
        chunk,
        PLAY_LEVEL_PARTICLES_S2C_ID,
        &break_particles_body(x, y, z, state),
    );
}

/// 爆炸效果全服扇出（不按视距过滤，与天气 `broadcast_all` 同口径）。
pub fn broadcast_explosion(hub: &BroadcastHub, x: i32, y: i32, z: i32) {
    hub.broadcast_all(None, PLAY_LEVEL_EVENT_S2C_ID, &explosion_level_event_body(x, y, z));
}

// ---------------------------------------------------------------------------
// 后台手动触发（`POST /api/effects/sound` + `/api/effects/particles`）。
// ---------------------------------------------------------------------------

/// 世界边境（与 `broadcast::chunk_of_pos` 钳制同口径；超出即 400）。
pub const EFFECT_POS_LIMIT: f64 = 30_000_000.0;
/// 声音名长度上限（P85/P86 文案 256 同口径；codec 上限 32767，此处从严）。
pub const EFFECT_SOUND_NAME_LIMIT: usize = 256;
/// 手动粒子 count 范围（防刷屏；破坏预设 30 在此区间内）。
pub const EFFECT_PARTICLE_COUNT_MIN: i32 = 1;
pub const EFFECT_PARTICLE_COUNT_MAX: i32 = 1000;

fn check_effect_pos(x: f64, y: f64, z: f64) -> Result<(i32, i32, i32), EffectOpError> {
    for (name, v) in [("x", x), ("y", y), ("z", z)] {
        if !v.is_finite() || v.abs() > EFFECT_POS_LIMIT {
            return Err(EffectOpError::BadPos(format!("{name} out of range")));
        }
    }
    Ok((x.floor() as i32, y.floor() as i32, z.floor() as i32))
}

/// 后台手动音效包体：`sound` 为注册表数字 id（`Registry`）或全名内联
///（`Direct`，建议 `minecraft:` 全名）；`category` 0..=10（Pumpkin 顺序）；
/// volume/pitch 须有限（vanilla 客户端自行 cap 0..=1 / 0.5..=2.0）。
/// 返回（包体，方块坐标）；调用方按方块视距扇出。
pub fn make_sound_body(
    sound: &str,
    category: i32,
    x: f64,
    y: f64,
    z: f64,
    volume: f32,
    pitch: f32,
) -> Result<(Vec<u8>, (i32, i32, i32)), EffectOpError> {
    let sound_ref = if let Ok(id) = sound.trim().parse::<i32>() {
        if !(0..=u16::MAX as i32).contains(&id) {
            return Err(EffectOpError::BadSound(sound.to_string()));
        }
        SoundEventRef::Registry(id as u16)
    } else {
        let name = sound.trim().to_string();
        if name.is_empty() || name.chars().count() > EFFECT_SOUND_NAME_LIMIT {
            return Err(EffectOpError::BadSound(sound.to_string()));
        }
        SoundEventRef::Direct { name, fixed_range: None }
    };
    if !(0..=10).contains(&category) {
        return Err(EffectOpError::BadCategory(category));
    }
    let category = SoundCategory::decode(category).map_err(|_| EffectOpError::BadCategory(category))?;
    if !volume.is_finite() {
        return Err(EffectOpError::BadVolume(volume));
    }
    if !pitch.is_finite() {
        return Err(EffectOpError::BadPitch(pitch));
    }
    let (bx, by, bz) = check_effect_pos(x, y, z)?;
    let mut body = Vec::new();
    SoundEffect {
        sound: sound_ref,
        category,
        x: (x * 8.0) as i32,
        y: (y * 8.0) as i32,
        z: (z * 8.0) as i32,
        volume,
        pitch,
        seed: ANNOUNCE_SEED,
    }
    .encode_body(&mut body);
    Ok((body, (bx, by, bz)))
}

/// block 系粒子 id（本服实现 data 的子集；与 codec `BLOCK_STATE_PARTICLES` 同集合）。
fn is_block_state_particle(particle: i32) -> bool {
    matches!(
        particle,
        PARTICLE_BLOCK
            | PARTICLE_BLOCK_MARKER
            | PARTICLE_FALLING_DUST
            | PARTICLE_DUST_PILLAR
            | PARTICLE_BLOCK_CRUMBLE
    )
}

/// data 型但本服未实现的粒子（与 codec 拒绝表同集合；出现即 400）。
fn is_unsupported_particle(particle: i32) -> bool {
    matches!(particle, 7 | 8 | 9 | 10 | 15 | 23 | 28 | 46 | 48 | 52 | 56 | 57 | 58 | 59 | 115)
}

/// 后台手动粒子包体：`particle` 为注册表数字 id；block 系须带 `blockstate`
///（>=0）；dust 系 color/scale 缺省（红/1.0，transition 红→绿）；count 1..=1000；
/// 未知 id（<0/>127）或未实现 data 型即 400。返回（包体，方块坐标）。
#[allow(clippy::too_many_arguments)]
pub fn make_particles_body(
    particle: i32,
    x: f64,
    y: f64,
    z: f64,
    count: i32,
    blockstate: Option<i32>,
    color: Option<i32>,
    scale: Option<f32>,
) -> Result<(Vec<u8>, (i32, i32, i32)), EffectOpError> {
    if !(0..=PARTICLE_MAX_KNOWN_ID).contains(&particle) {
        return Err(EffectOpError::UnknownParticle(particle));
    }
    if is_unsupported_particle(particle) {
        return Err(EffectOpError::UnsupportedParticle(particle));
    }
    if !(EFFECT_PARTICLE_COUNT_MIN..=EFFECT_PARTICLE_COUNT_MAX).contains(&count) {
        return Err(EffectOpError::BadCount(count));
    }
    let data = if is_block_state_particle(particle) {
        let state = blockstate.ok_or(EffectOpError::MissingBlockState(particle))?;
        if state < 0 {
            return Err(EffectOpError::BadState(state));
        }
        ParticleData::BlockState { state }
    } else if particle == PARTICLE_DUST {
        let scale = scale.unwrap_or(1.0);
        if !scale.is_finite() {
            return Err(EffectOpError::BadScale(scale));
        }
        ParticleData::Dust { color: color.unwrap_or(0xFF0000), scale }
    } else if particle == PARTICLE_DUST_COLOR_TRANSITION {
        let scale = scale.unwrap_or(1.0);
        if !scale.is_finite() {
            return Err(EffectOpError::BadScale(scale));
        }
        ParticleData::DustTransition {
            from_color: color.unwrap_or(0xFF0000),
            to_color: 0x00FF00,
            scale,
        }
    } else {
        ParticleData::None
    };
    let (bx, by, bz) = check_effect_pos(x, y, z)?;
    let mut body = Vec::new();
    LevelParticles::uniform(
        particle,
        data,
        (x, y, z),
        (BREAK_PARTICLE_SPREAD, BREAK_PARTICLE_SPREAD, BREAK_PARTICLE_SPREAD),
        BREAK_PARTICLE_SPEED,
        count,
    )
    .encode_body(&mut body);
    Ok((body, (bx, by, bz)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_protocol::packets::PARTICLE_ITEM;
    use mc_protocol::packets::{
        LevelEvent as PLevelEvent, LevelParticles as PLevelParticles, SoundEffect as PSoundEffect,
    };

    #[test]
    fn join_and_respawn_sound_bodies_decode_exactly() {
        for body in [join_sound_body((369.5, 73.0, 381.5)), respawn_sound_body((0.5, 70.0, 0.5))] {
            let (v, used) = PSoundEffect::decode_body(&body).unwrap();
            assert_eq!(used, body.len());
            assert_eq!(
                v.sound,
                SoundEventRef::Direct {
                    name: JOIN_SOUND_NAME.into(),
                    fixed_range: None
                }
            );
            assert_eq!(v.category, SoundCategory::Players);
            assert_eq!((v.volume, v.pitch, v.seed), (1.0, 1.0, 0));
        }
        let (j, _) = PSoundEffect::decode_body(&join_sound_body((1.0, 2.0, 3.0))).unwrap();
        assert_eq!((j.x, j.y, j.z), (8, 16, 24), "×8 定点一次缩放");
    }

    #[test]
    fn break_bodies_carry_blockstate_and_center() {
        // 破坏（新 air）：data 取旧；放置（旧 air）：data 取新。
        let lv = break_level_event_body(369, 72, 381, 9);
        let (e, used) = PLevelEvent::decode_body(&lv).unwrap();
        assert_eq!(used, lv.len());
        assert_eq!(
            e,
            PLevelEvent {
                event: LEVEL_EVENT_BLOCK_BREAK,
                x: 369,
                y: 72,
                z: 381,
                data: 9,
                disable_relative_volume: false
            }
        );
        let pt = break_particles_body(369, 72, 381, 9);
        let (p, used) = PLevelParticles::decode_body(&pt).unwrap();
        assert_eq!(used, pt.len());
        assert_eq!(p.particle_id, PARTICLE_BLOCK);
        assert_eq!(p.data, ParticleData::BlockState { state: 9 });
        assert_eq!((p.x, p.y, p.z), (369.5, 72.5, 381.5), "方块中心");
        assert_eq!(p.count, BREAK_PARTICLE_COUNT);
        // 爆炸占位：1023 + global=true。
        let boom = explosion_level_event_body(0, 64, 0);
        let (b, _) = PLevelEvent::decode_body(&boom).unwrap();
        assert_eq!(b.event, LEVEL_EVENT_EXPLOSION_STANDIN);
        assert!(b.disable_relative_volume);
        assert_eq!(b.data, 0);
    }

    #[test]
    fn broadcast_break_effects_fans_out_in_view_only() {
        let hub = BroadcastHub::new();
        let (atx, arx) = crossbeam_channel::unbounded();
        let (btx, brx) = crossbeam_channel::unbounded();
        hub.register(1, atx, 2, (369.5, 73.0, 381.5));
        hub.register(2, btx, 2, (373.5, 73.0, 381.5));
        let (ctx, crx) = crossbeam_channel::unbounded();
        hub.register(3, ctx, 2, (900.5, 73.0, 900.5));
        // 破坏草（9→air）：视者收到 2001 + block 粒子，操作者/远端收不到。
        broadcast_break_effects(&hub, 1, 369, 72, 381, 9, AIR_BLOCK_ID);
        assert!(arx.try_recv().is_err(), "operator must not receive own effects");
        assert!(crx.try_recv().is_err(), "far conn must not receive view effects");
        let first = brx.try_recv().unwrap();
        let second = brx.try_recv().unwrap();
        assert_eq!(first.id, PLAY_LEVEL_EVENT_S2C_ID);
        assert_eq!(second.id, PLAY_LEVEL_PARTICLES_S2C_ID);
        let (e, _) = PLevelEvent::decode_body(&first.body).unwrap();
        assert_eq!((e.event, e.x, e.y, e.z, e.data), (2001, 369, 72, 381, 9));
        let (p, _) = PLevelParticles::decode_body(&second.body).unwrap();
        assert_eq!(p.particle_id, PARTICLE_BLOCK);
        assert_eq!(p.data, ParticleData::BlockState { state: 9 });
        assert_eq!((p.x, p.y, p.z), (369.5, 72.5, 381.5));
        // 放置（air→石头 1）：data 取新。
        broadcast_break_effects(&hub, 1, 370, 72, 381, AIR_BLOCK_ID, 1);
        let first = brx.try_recv().unwrap();
        let (e, _) = PLevelEvent::decode_body(&first.body).unwrap();
        assert_eq!((e.event, e.data), (2001, 1));
        let second = brx.try_recv().unwrap();
        assert_eq!(second.id, PLAY_LEVEL_PARTICLES_S2C_ID);
        let (p, _) = PLevelParticles::decode_body(&second.body).unwrap();
        assert_eq!(p.data, ParticleData::BlockState { state: 1 });
        // 无变化不扇出（回滚包不带效果）。
        broadcast_break_effects(&hub, 1, 370, 72, 381, 1, 1);
        assert!(brx.try_recv().is_err());
    }

    #[test]
    fn broadcast_explosion_reaches_everyone_regardless_of_distance() {
        let hub = BroadcastHub::new();
        let (atx, arx) = crossbeam_channel::unbounded();
        let (btx, brx) = crossbeam_channel::unbounded();
        hub.register(1, atx, 2, (0.0, 64.0, 0.0));
        hub.register(2, btx, 2, (900.5, 73.0, 900.5));
        broadcast_explosion(&hub, 0, 64, 0);
        for rx in [&arx, &brx] {
            let pkt = rx.try_recv().expect("explosion must fan out to every conn");
            assert_eq!(pkt.id, PLAY_LEVEL_EVENT_S2C_ID);
            let (e, _) = PLevelEvent::decode_body(&pkt.body).unwrap();
            assert_eq!(e.event, LEVEL_EVENT_EXPLOSION_STANDIN);
            assert!(e.disable_relative_volume);
        }
    }

    #[test]
    fn make_sound_body_validates_like_admin_400() {
        // 全名内联 + 数字 registry id 双分支。
        let (body, pos) =
            make_sound_body("minecraft:entity.player.levelup", 7, 1.0, 64.0, 1.0, 1.0, 1.0).unwrap();
        assert_eq!(pos, (1, 64, 1));
        let (v, _) = PSoundEffect::decode_body(&body).unwrap();
        assert_eq!(v.category, SoundCategory::Players);
        assert_eq!((v.x, v.y, v.z), (8, 512, 8));
        let (body, _) = make_sound_body("5", 4, 0.0, 64.0, 0.0, 0.5, 1.0).unwrap();
        let (v, _) = PSoundEffect::decode_body(&body).unwrap();
        assert_eq!(v.sound, SoundEventRef::Registry(5));
        // 400 口径：空名/超长名/坏分类/坏坐标/非有限 volume-pitch。
        assert!(matches!(
            make_sound_body("", 7, 0.0, 64.0, 0.0, 1.0, 1.0),
            Err(EffectOpError::BadSound(_))
        ));
        assert!(matches!(
            make_sound_body(&"x".repeat(257), 7, 0.0, 64.0, 0.0, 1.0, 1.0),
            Err(EffectOpError::BadSound(_))
        ));
        assert!(matches!(
            make_sound_body("m:a", 11, 0.0, 64.0, 0.0, 1.0, 1.0),
            Err(EffectOpError::BadCategory(11))
        ));
        assert!(matches!(
            make_sound_body("m:a", 7, f64::NAN, 64.0, 0.0, 1.0, 1.0),
            Err(EffectOpError::BadPos(_))
        ));
        assert!(matches!(
            make_sound_body("m:a", 7, 0.0, 64.0, 0.0, f32::INFINITY, 1.0),
            Err(EffectOpError::BadVolume(_))
        ));
        assert!(matches!(
            make_sound_body("m:a", 7, 0.0, 64.0, 0.0, 1.0, f32::NEG_INFINITY),
            Err(EffectOpError::BadPitch(_))
        ));
        assert!(matches!(
            make_sound_body("99999999", 7, 0.0, 64.0, 0.0, 1.0, 1.0),
            Err(EffectOpError::BadSound(_))
        ));
    }

    #[test]
    fn make_particles_body_validates_like_admin_400() {
        // block 系带 blockstate；dust 缺省红/1.0；None 型零 data。
        let (body, pos) =
            make_particles_body(PARTICLE_BLOCK, 1.0, 64.0, 1.0, 10, Some(9), None, None).unwrap();
        assert_eq!(pos, (1, 64, 1));
        let (p, _) = PLevelParticles::decode_body(&body).unwrap();
        assert_eq!(p.data, ParticleData::BlockState { state: 9 });
        assert_eq!(p.count, 10);
        let (body, _) =
            make_particles_body(PARTICLE_DUST, 0.0, 64.0, 0.0, 5, None, None, None).unwrap();
        let (p, _) = PLevelParticles::decode_body(&body).unwrap();
        assert_eq!(p.data, ParticleData::Dust { color: 0xFF0000, scale: 1.0 });
        let (body, _) = make_particles_body(69, 0.0, 64.0, 0.0, 1, None, None, None).unwrap();
        let (p, _) = PLevelParticles::decode_body(&body).unwrap();
        assert_eq!(p.data, ParticleData::None);
        // 400 口径：未知 id/未实现 data 型/缺 blockstate/负 state/坏 count。
        assert!(matches!(
            make_particles_body(128, 0.0, 64.0, 0.0, 1, None, None, None),
            Err(EffectOpError::UnknownParticle(128))
        ));
        assert!(matches!(
            make_particles_body(-1, 0.0, 64.0, 0.0, 1, None, None, None),
            Err(EffectOpError::UnknownParticle(-1))
        ));
        assert!(matches!(
            make_particles_body(PARTICLE_ITEM, 0.0, 64.0, 0.0, 1, None, None, None),
            Err(EffectOpError::UnsupportedParticle(57))
        ));
        assert!(matches!(
            make_particles_body(PARTICLE_BLOCK, 0.0, 64.0, 0.0, 1, None, None, None),
            Err(EffectOpError::MissingBlockState(1))
        ));
        assert!(matches!(
            make_particles_body(PARTICLE_FALLING_DUST, 0.0, 64.0, 0.0, 1, Some(-2), None, None),
            Err(EffectOpError::BadState(-2))
        ));
        assert!(matches!(
            make_particles_body(PARTICLE_BLOCK, 0.0, 64.0, 0.0, 0, Some(1), None, None),
            Err(EffectOpError::BadCount(0))
        ));
        assert!(matches!(
            make_particles_body(PARTICLE_DUST, 0.0, 64.0, 0.0, 1, None, None, Some(f32::NAN)),
            Err(EffectOpError::BadScale(_))
        ));
    }
}
