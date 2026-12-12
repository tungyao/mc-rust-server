//! explode: P110 `Explode` 0x24 服务端最小触发（只兼容 26.3/777）。
//!
//! 本模块给后台 `POST /api/effects/explode` 提供组包 + 全服扇出入口（与天气
//! `broadcast_all` 同口径，视距外也收到——爆炸是全域事件）；P120 起苦力怕
//! 引爆（敌对 AI）复用同一 `broadcast_explode` 工厂作生产爆炸源。
//! 包体布局见 `mc_protocol::packets::play_explode`
//!（Pumpkin + wiki 26.3 + data/777 三方）。
//!
//! 残留：破坏方块列表 / 粒子池 / 逐玩家 knockback 不做（最小实现恒 0/None/空池）。

use crate::broadcast::BroadcastHub;
use mc_protocol::packets::{Explode, SoundEventRef, PLAY_EXPLODE_S2C_ID};

/// 默认爆炸音（vanilla `entity.generic.explode` 全名，内联 Direct 发送）。
pub const DEFAULT_EXPLODE_SOUND: &str = "minecraft:entity.generic.explode";
/// 默认爆炸半径（强度；与 Pumpkin 示例一致，后台可覆写）。
pub const DEFAULT_EXPLODE_RADIUS: f32 = 4.0;
/// 声音名长度上限（与 P88 `EFFECT_SOUND_NAME_LIMIT` 同口径）。
pub const EXPLODE_SOUND_NAME_LIMIT: usize = 256;
/// 坐标上限（与 P88 `EFFECT_POS_LIMIT` 同口径）。
pub const EXPLODE_POS_LIMIT: f64 = 30_000_000.0;

#[derive(Debug, Clone, PartialEq)]
pub enum ExplodeOpError {
    BadSound(String),
    BadPos(String),
    BadRadius(f32),
}

/// 组一个最小 Explode 包体：位置 + 强度 + 粒子/音（无击退、无破坏清单）。
/// `sound` 可为注册表数字 id 或 `minecraft:` 全名（与 P88 手动音效同口径）。
pub fn make_explode_body(
    sound: &str,
    x: f64,
    y: f64,
    z: f64,
    radius: f32,
) -> Result<Vec<u8>, ExplodeOpError> {
    let sound_ref = if let Ok(id) = sound.trim().parse::<i32>() {
        if !(0..=u16::MAX as i32).contains(&id) {
            return Err(ExplodeOpError::BadSound(sound.to_string()));
        }
        SoundEventRef::Registry(id as u16)
    } else {
        let name = sound.trim().to_string();
        if name.is_empty() || name.chars().count() > EXPLODE_SOUND_NAME_LIMIT {
            return Err(ExplodeOpError::BadSound(sound.to_string()));
        }
        SoundEventRef::Direct { name, fixed_range: None }
    };
    for (axis, v) in [("x", x), ("y", y), ("z", z)] {
        if !v.is_finite() || v.abs() > EXPLODE_POS_LIMIT {
            return Err(ExplodeOpError::BadPos(format!("{axis} out of range")));
        }
    }
    if !radius.is_finite() || radius < 0.0 {
        return Err(ExplodeOpError::BadRadius(radius));
    }
    let mut body = Vec::new();
    Explode::new(x, y, z, radius, sound_ref).encode_body(&mut body);
    Ok(body)
}

/// 全服广播一个 Explode，返回接收者数（无接收方即 0，不报错）。
pub fn broadcast_explode(
    hub: &BroadcastHub,
    x: f64,
    y: f64,
    z: f64,
    radius: f32,
    sound: &str,
) -> Result<usize, ExplodeOpError> {
    let body = make_explode_body(sound, x, y, z, radius)?;
    hub.broadcast_all(None, PLAY_EXPLODE_S2C_ID, &body);
    Ok(hub.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_protocol::packets::{Explode, SoundEventRef};

    #[test]
    fn make_explode_body_is_decodable_and_validates() {
        let body = make_explode_body(DEFAULT_EXPLODE_SOUND, 1.0, 64.0, 2.0, 4.0).unwrap();
        let (v, used) = Explode::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!((v.x, v.y, v.z, v.radius), (1.0, 64.0, 2.0, 4.0));
        assert_eq!(v.knockback, None);
        assert_eq!(v.block_count, 0);
        assert_eq!(v.block_particles_pool_size, 0);
        assert_eq!(v.sound, SoundEventRef::Direct {
            name: DEFAULT_EXPLODE_SOUND.into(),
            fixed_range: None,
        });
        // 注册表数字 id 分支。
        let body = make_explode_body("7", 0.0, 0.0, 0.0, 1.0).unwrap();
        let (v, used) = Explode::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(v.sound, SoundEventRef::Registry(7));
        // 400 口径：坏音名/坐标/半径。
        assert!(matches!(make_explode_body("", 0.0, 0.0, 0.0, 1.0), Err(ExplodeOpError::BadSound(_))));
        assert!(matches!(make_explode_body("70000", 0.0, 0.0, 0.0, 1.0), Err(ExplodeOpError::BadSound(_))));
        assert!(matches!(make_explode_body("m:a", f64::NAN, 0.0, 0.0, 1.0), Err(ExplodeOpError::BadPos(_))));
        assert!(matches!(make_explode_body("m:a", 0.0, 0.0, 0.0, -1.0), Err(ExplodeOpError::BadRadius(_))));
        assert!(matches!(make_explode_body("m:a", 0.0, 0.0, 0.0, f32::NAN), Err(ExplodeOpError::BadRadius(_))));
    }

    #[test]
    fn broadcast_explode_fans_out_to_every_connection() {
        let hub = BroadcastHub::new();
        let (atx, arx) = crossbeam_channel::unbounded();
        let (btx, brx) = crossbeam_channel::unbounded();
        hub.register_with_name(1, atx, 2, (0.0, 64.0, 0.0), "A".into(), "x".into());
        hub.register_with_name(2, btx, 2, (700.0, 64.0, 0.0), "B".into(), "y".into());
        assert_eq!(broadcast_explode(&hub, 0.0, 64.0, 0.0, 4.0, DEFAULT_EXPLODE_SOUND), Ok(2));
        for rx in [&arx, &brx] {
            let pkt = rx.try_recv().unwrap();
            assert_eq!(pkt.id, PLAY_EXPLODE_S2C_ID);
            let (v, used) = Explode::decode_body(&pkt.body).unwrap();
            assert_eq!(used, pkt.body.len());
            assert_eq!(v.radius, 4.0);
        }
    }
}
