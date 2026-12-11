//! sound_particles: P88 音效/粒子服务端落点（只兼容 26.3/777）。
//!
//! 口径（最小可用，不做全量事件表；字段含义见
//! `mc_protocol::packets::play_effects`，包号/布局 Pumpkin 真源 + wiki +
//! data/777 三方确认）：
//! - 方块破坏（`apply_block_outcome` 内真落子时）：只发 LevelEvent 2001
//!  （`data` = 旧 blockstate，global=false；原版口径：客户端收到 2001 自带
//!   破坏粒子+破坏音，不再另发 LevelParticles，否则视觉上“播两次”）。
//!   放置不发碎裂特效（原版放置无 2001，否则放方块也播“砍伐动画”）。
//!   走 `hub.broadcast` 视距扇出（`except` = 操作者，Ack 仍只回本人；
//!   与 0x08 同口径）。本人直写一份（破坏确认，见 block_edit）。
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
//! 残留：爆炸完整表现（Explode 0x24 knockback/粒子池仍空，见
//! `mc-protocol::packets::play_explode` P119 判断注）；
//! SoundEvent registry id 发送（服务端恒内联）；
//! AdminState 无声音/粒子快照（无状态可查，纯触发）。
//! P119：P110 残留的 15 型复杂粒子（geyser 系/dragon_breath/effect/
//! entity_effect/tinted_leaves/sculk_charge/flash/instant_effect/item/
//! vibration/trail/shriek）已在 codec 层实现并经本模块工厂可选参数发射
//!（双源对照表见 `mc-protocol::packets::play_effects` 模块头；旧参数路径
//! 逐字节不变，开关关闭时旧包流同样不变）。

use crate::broadcast::BroadcastHub;
use mc_protocol::packets::{
    LevelEvent, LevelParticles, ParticleData, SoundCategory, SoundEffect, SoundEventRef,
    VibrationSource, LEVEL_EVENT_BLOCK_BREAK, LEVEL_EVENT_EXPLOSION_STANDIN, PARTICLE_BLOCK,
    PARTICLE_BLOCK_CRUMBLE, PARTICLE_BLOCK_MARKER, PARTICLE_DRAGON_BREATH, PARTICLE_DUST,
    PARTICLE_DUST_COLOR_TRANSITION, PARTICLE_DUST_PILLAR, PARTICLE_EFFECT,
    PARTICLE_ENTITY_EFFECT, PARTICLE_FALLING_DUST, PARTICLE_FLASH, PARTICLE_GEYSER,
    PARTICLE_GEYSER_BASE, PARTICLE_GEYSER_POOF, PARTICLE_GEYSER_PLUME, PARTICLE_INSTANT_EFFECT,
    PARTICLE_ITEM, PARTICLE_MAX_KNOWN_ID, PARTICLE_SCULK_CHARGE, PARTICLE_SHRIEK,
    PARTICLE_TINTED_LEAVES, PARTICLE_TRAIL, PARTICLE_VIBRATION, PLAY_LEVEL_EVENT_S2C_ID,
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
    MissingBlockState(i32),
    BadState(i32),
    BadCount(i32),
    BadColor(String),
    BadScale(f32),
    /// P119：spell/power 系非有限 power。
    BadPower(f32),
    /// P119：sculk_charge 非有限 roll。
    BadRoll(f32),
    /// P119：geyser_base/poof 非有限 burst impulse。
    BadBurstImpulse(f32),
    /// P119：shriek 负 delay。
    BadDelay(i32),
    /// P119：geyser 非正 water_blocks。
    BadWaterBlocks(i32),
    /// P119：item 粒子缺 item（注册表 id 必填）。
    MissingItem(i32),
    /// P119：item id 非法（<=0；0=air 与模板非空约束冲突）。
    BadItem(i32),
    /// P119：item count 非 1..=99。
    BadItemCount(i32),
    /// P119：trail 负 duration。
    BadDuration(i32),
    /// P119：vibration 负 ticks。
    BadTicks(i32),
    /// P119：vibration entity 源负 entity_id。
    BadEntity(i32),
    /// P119：vibration entity eye_height 非有限。
    BadEyeHeight(f32),
    /// P119：trail target 非有限/越界。
    BadTarget(String),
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

/// 方块破坏 LevelEvent 包体（2001；data 取被破坏的旧 blockstate；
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

/// 破坏效果扇出（视距内其它连接；`except` = 操作者本人；仅真破坏
/// `new_id == AIR` 才发 2001，放置/替换不发碎裂特效）。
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
    if old_id == new_id || new_id != AIR_BLOCK_ID {
        return;
    }
    let chunk = mc_world::chunk_of_block(x, z);
    hub.broadcast(
        except,
        chunk,
        PLAY_LEVEL_EVENT_S2C_ID,
        &break_level_event_body(x, y, z, old_id as i32),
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

/// P119 后台手动粒子可选参数（全部缺省向后兼容：旧 blockstate/color/scale
/// 路径逐字节不变；新字段仅对相应粒子型生效，其余型忽略）。
/// 字段含义与缺省值见 [`make_particles_body`] 文档。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ManualParticleOptions {
    /// block 系：blockstate 全局 palette id（>=0，必填）。
    pub blockstate: Option<i32>,
    /// dust 系起始色 / spell 系 RGB 色 / color 系 ARGB 色 / trail 色。
    pub color: Option<i32>,
    /// dust 系缩放（有限）。
    pub scale: Option<f32>,
    /// dragon_breath/effect/instant_effect 功率（有限，缺省 1.0）。
    pub power: Option<f32>,
    /// sculk_charge 滚转角（有限，缺省 0.0）。
    pub roll: Option<f32>,
    /// shriek 延迟 tick（>=0，缺省 0）。
    pub delay: Option<i32>,
    /// geyser 系水量（>=1，缺省 1）。
    pub water_blocks: Option<i32>,
    /// geyser_base/poof 起始冲量（有限，缺省 1.0）。
    pub burst_impulse: Option<f32>,
    /// item 粒子物品注册表 id（必填，>=1；0=air 不可）。
    pub item: Option<i32>,
    /// item 粒子数量（1..=99，缺省 1）。
    pub item_count: Option<i32>,
    /// trail 目标点（缺省粒子原点坐标，须有限且在世界边境内）。
    pub target: Option<(f64, f64, f64)>,
    /// trail 存活 tick（>=0，缺省 10）。
    pub duration: Option<i32>,
    /// vibration block 源目标方块坐标（缺省粒子所在方块，须有限且在边境内）。
    pub vibration_dest: Option<(f64, f64, f64)>,
    /// vibration entity 源实体 id（>=0；在位时优先于 vibration_dest）。
    pub vibration_entity: Option<i32>,
    /// vibration entity 源眼高（有限，缺省 1.62）。
    pub eye_height: Option<f32>,
    /// vibration 到达 tick（>=0，缺省 10）。
    pub ticks: Option<i32>,
}

/// 后台手动粒子包体：`particle` 为注册表数字 id；block 系须带 `blockstate`
///（>=0）；dust 系 color/scale 缺省（红/1.0，transition 红→绿）；count 1..=1000；
/// P119 起十五型复杂粒子按 `opts` 发射（缺省见 [`ManualParticleOptions`]、
/// ARGB color 系缺省 -1=全白不透明）；未知 id（<0/>127）即 400。
/// 返回（包体，方块坐标）。
pub fn make_particles_body(
    particle: i32,
    x: f64,
    y: f64,
    z: f64,
    count: i32,
    opts: ManualParticleOptions,
) -> Result<(Vec<u8>, (i32, i32, i32)), EffectOpError> {
    if !(0..=PARTICLE_MAX_KNOWN_ID).contains(&particle) {
        return Err(EffectOpError::UnknownParticle(particle));
    }
    if !(EFFECT_PARTICLE_COUNT_MIN..=EFFECT_PARTICLE_COUNT_MAX).contains(&count) {
        return Err(EffectOpError::BadCount(count));
    }
    let blockstate = opts.blockstate;
    let color = opts.color;
    let scale = opts.scale;
    let checked_power = |v: Option<f32>| -> Result<f32, EffectOpError> {
        let power = v.unwrap_or(1.0);
        if !power.is_finite() {
            return Err(EffectOpError::BadPower(power));
        }
        Ok(power)
    };
    let checked_water_blocks = |v: Option<i32>| -> Result<i32, EffectOpError> {
        let water_blocks = v.unwrap_or(1);
        if water_blocks < 1 {
            return Err(EffectOpError::BadWaterBlocks(water_blocks));
        }
        Ok(water_blocks)
    };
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
    } else if matches!(particle, PARTICLE_GEYSER | PARTICLE_GEYSER_PLUME) {
        ParticleData::Geyser { water_blocks: checked_water_blocks(opts.water_blocks)? }
    } else if matches!(particle, PARTICLE_GEYSER_BASE | PARTICLE_GEYSER_POOF) {
        let burst = opts.burst_impulse.unwrap_or(1.0);
        if !burst.is_finite() {
            return Err(EffectOpError::BadBurstImpulse(burst));
        }
        ParticleData::GeyserBase {
            water_blocks: checked_water_blocks(opts.water_blocks)?,
            burst_impulse_base: burst,
        }
    } else if particle == PARTICLE_DRAGON_BREATH {
        ParticleData::Power { power: checked_power(opts.power)? }
    } else if matches!(particle, PARTICLE_EFFECT | PARTICLE_INSTANT_EFFECT) {
        ParticleData::Spell { color: color.unwrap_or(0xFF0000), power: checked_power(opts.power)? }
    } else if matches!(
        particle,
        PARTICLE_ENTITY_EFFECT | PARTICLE_TINTED_LEAVES | PARTICLE_FLASH
    ) {
        // ARGB 色：缺省 -1（不透明白；alpha=0 客户端不可见）。
        ParticleData::Color { color: color.unwrap_or(-1) }
    } else if particle == PARTICLE_SCULK_CHARGE {
        let roll = opts.roll.unwrap_or(0.0);
        if !roll.is_finite() {
            return Err(EffectOpError::BadRoll(roll));
        }
        ParticleData::SculkCharge { roll }
    } else if particle == PARTICLE_SHRIEK {
        let delay = opts.delay.unwrap_or(0);
        if delay < 0 {
            return Err(EffectOpError::BadDelay(delay));
        }
        ParticleData::Shriek { delay }
    } else if particle == PARTICLE_ITEM {
        let item_id = opts.item.ok_or(EffectOpError::MissingItem(particle))?;
        if item_id <= 0 {
            return Err(EffectOpError::BadItem(item_id));
        }
        let item_count = opts.item_count.unwrap_or(1);
        if !(1..=99).contains(&item_count) {
            return Err(EffectOpError::BadItemCount(item_count));
        }
        ParticleData::Item { item_id, count: item_count }
    } else if particle == PARTICLE_VIBRATION {
        let ticks = opts.ticks.unwrap_or(10);
        if ticks < 0 {
            return Err(EffectOpError::BadTicks(ticks));
        }
        let source = if let Some(entity_id) = opts.vibration_entity {
            if entity_id < 0 {
                return Err(EffectOpError::BadEntity(entity_id));
            }
            let eye_height = opts.eye_height.unwrap_or(1.62);
            if !eye_height.is_finite() {
                return Err(EffectOpError::BadEyeHeight(eye_height));
            }
            VibrationSource::Entity { entity_id, eye_height }
        } else {
            let (dx, dy, dz) = match opts.vibration_dest {
                Some(d) => check_effect_pos(d.0, d.1, d.2)
                    .map_err(|_| EffectOpError::BadTarget("vibration dest out of range".into()))?,
                None => (x.floor() as i32, y.floor() as i32, z.floor() as i32),
            };
            VibrationSource::Block { x: dx, y: dy, z: dz }
        };
        ParticleData::Vibration { source, ticks }
    } else if particle == PARTICLE_TRAIL {
        let duration = opts.duration.unwrap_or(10);
        if duration < 0 {
            return Err(EffectOpError::BadDuration(duration));
        }
        let target = match opts.target {
            Some(t) => {
                check_effect_pos(t.0, t.1, t.2)
                    .map_err(|_| EffectOpError::BadTarget("trail target out of range".into()))?;
                t
            }
            None => (x, y, z),
        };
        ParticleData::Trail { target, color: color.unwrap_or(0xFFFFFF), duration }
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
        // 破坏 2001：data 取被破坏的旧 blockstate；客户端收到自带粒子+音，
        // 服务端不再另发 LevelParticles（与 2001 重复，真机“播两次”）。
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
        // 破坏草（9→air）：视者只收 2001（客户端自带粒子+音），操作者/远端收不到。
        broadcast_break_effects(&hub, 1, 369, 72, 381, 9, AIR_BLOCK_ID);
        assert!(arx.try_recv().is_err(), "operator must not receive own effects");
        assert!(crx.try_recv().is_err(), "far conn must not receive view effects");
        let first = brx.try_recv().unwrap();
        assert_eq!(first.id, PLAY_LEVEL_EVENT_S2C_ID);
        let (e, _) = PLevelEvent::decode_body(&first.body).unwrap();
        assert_eq!((e.event, e.x, e.y, e.z, e.data), (2001, 369, 72, 381, 9));
        assert!(brx.try_recv().is_err(), "break must not fan out a second particles packet");
        // 放置（air→石头 1）：不发碎裂特效（原版放置无 2001）。
        broadcast_break_effects(&hub, 1, 370, 72, 381, AIR_BLOCK_ID, 1);
        assert!(brx.try_recv().is_err(), "place must not fan out break effects");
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
        let (body, pos) = make_particles_body(
            PARTICLE_BLOCK,
            1.0,
            64.0,
            1.0,
            10,
            ManualParticleOptions { blockstate: Some(9), ..Default::default() },
        )
        .unwrap();
        assert_eq!(pos, (1, 64, 1));
        let (p, _) = PLevelParticles::decode_body(&body).unwrap();
        assert_eq!(p.data, ParticleData::BlockState { state: 9 });
        assert_eq!(p.count, 10);
        let (body, _) = make_particles_body(
            PARTICLE_DUST,
            0.0,
            64.0,
            0.0,
            5,
            ManualParticleOptions::default(),
        )
        .unwrap();
        let (p, _) = PLevelParticles::decode_body(&body).unwrap();
        assert_eq!(p.data, ParticleData::Dust { color: 0xFF0000, scale: 1.0 });
        let (body, _) =
            make_particles_body(69, 0.0, 64.0, 0.0, 1, ManualParticleOptions::default()).unwrap();
        let (p, _) = PLevelParticles::decode_body(&body).unwrap();
        assert_eq!(p.data, ParticleData::None);
        // 400 口径：未知 id/缺 blockstate/负 state/坏 count/坏 scale。
        assert!(matches!(
            make_particles_body(128, 0.0, 64.0, 0.0, 1, ManualParticleOptions::default()),
            Err(EffectOpError::UnknownParticle(128))
        ));
        assert!(matches!(
            make_particles_body(-1, 0.0, 64.0, 0.0, 1, ManualParticleOptions::default()),
            Err(EffectOpError::UnknownParticle(-1))
        ));
        assert!(matches!(
            make_particles_body(PARTICLE_ITEM, 0.0, 64.0, 0.0, 1, ManualParticleOptions::default()),
            Err(EffectOpError::MissingItem(57))
        ));
        assert!(matches!(
            make_particles_body(PARTICLE_BLOCK, 0.0, 64.0, 0.0, 1, ManualParticleOptions::default()),
            Err(EffectOpError::MissingBlockState(1))
        ));
        assert!(matches!(
            make_particles_body(
                PARTICLE_FALLING_DUST,
                0.0,
                64.0,
                0.0,
                1,
                ManualParticleOptions { blockstate: Some(-2), ..Default::default() }
            ),
            Err(EffectOpError::BadState(-2))
        ));
        assert!(matches!(
            make_particles_body(
                PARTICLE_BLOCK,
                0.0,
                64.0,
                0.0,
                0,
                ManualParticleOptions { blockstate: Some(1), ..Default::default() }
            ),
            Err(EffectOpError::BadCount(0))
        ));
        assert!(matches!(
            make_particles_body(
                PARTICLE_DUST,
                0.0,
                64.0,
                0.0,
                1,
                ManualParticleOptions { scale: Some(f32::NAN), ..Default::default() }
            ),
            Err(EffectOpError::BadScale(_))
        ));
        // P119 复杂型缺省组包（item 带 id、trail 缺省目标=原点、vibration 缺省块源）。
        let (body, _) = make_particles_body(
            PARTICLE_ITEM,
            0.0,
            64.0,
            0.0,
            1,
            ManualParticleOptions { item: Some(55), ..Default::default() },
        )
        .unwrap();
        let (p, _) = PLevelParticles::decode_body(&body).unwrap();
        assert_eq!(p.data, ParticleData::Item { item_id: 55, count: 1 });
        let (body, _) = make_particles_body(
            mc_protocol::packets::PARTICLE_TRAIL,
            1.0,
            64.0,
            2.0,
            1,
            ManualParticleOptions::default(),
        )
        .unwrap();
        let (p, _) = PLevelParticles::decode_body(&body).unwrap();
        assert_eq!(
            p.data,
            ParticleData::Trail { target: (1.0, 64.0, 2.0), color: 0xFFFFFF, duration: 10 }
        );
        let (body, _) = make_particles_body(
            mc_protocol::packets::PARTICLE_VIBRATION,
            3.7,
            64.2,
            -1.2,
            1,
            ManualParticleOptions::default(),
        )
        .unwrap();
        let (p, _) = PLevelParticles::decode_body(&body).unwrap();
        assert_eq!(
            p.data,
            ParticleData::Vibration {
                source: VibrationSource::Block { x: 3, y: 64, z: -2 },
                ticks: 10
            }
        );
        // P119 400 口径：坏 item/count、负 delay、非正 water_blocks。
        assert!(matches!(
            make_particles_body(
                PARTICLE_ITEM,
                0.0,
                64.0,
                0.0,
                1,
                ManualParticleOptions { item: Some(0), ..Default::default() }
            ),
            Err(EffectOpError::BadItem(0))
        ));
        assert!(matches!(
            make_particles_body(
                PARTICLE_ITEM,
                0.0,
                64.0,
                0.0,
                1,
                ManualParticleOptions { item: Some(1), item_count: Some(100), ..Default::default() }
            ),
            Err(EffectOpError::BadItemCount(100))
        ));
        assert!(matches!(
            make_particles_body(
                mc_protocol::packets::PARTICLE_SHRIEK,
                0.0,
                64.0,
                0.0,
                1,
                ManualParticleOptions { delay: Some(-1), ..Default::default() }
            ),
            Err(EffectOpError::BadDelay(-1))
        ));
        assert!(matches!(
            make_particles_body(
                mc_protocol::packets::PARTICLE_GEYSER,
                0.0,
                64.0,
                0.0,
                1,
                ManualParticleOptions { water_blocks: Some(0), ..Default::default() }
            ),
            Err(EffectOpError::BadWaterBlocks(0))
        ));
    }
}
