//! admin_effects: P88 音效/粒子后台手动触发（只兼容 26.3/777）。
//!
//! 从 `admin.rs` 拆出（文件预算 2000 行所迫）：
//! `POST /api/effects/sound`（手动音效：sound + 可选 category/volume/pitch +
//! 必选 x/y/z，按方块视距扇出）、
//! `POST /api/effects/particles`（手动粒子：particle + 必选 x/y/z + 可选
//! count/blockstate/color/scale 与 P119 复杂参数 power/roll/delay/
//! water_blocks/burst_impulse/item/item_count/target_*/duration/
//! dest_*/entity_id/eye_height/ticks，按方块视距扇出）、
//! `POST /api/effects/explode`（P110 手动爆炸：0x24，必选 x/y/z + 可选
//! radius/sound，全服广播）。
//! 与 P78 `/api/say` 同口径：走 hub 直发，不走 net 开关，空服也 200
//! （视距内无接收方即零包）。包体口径见
//! `mc-protocol/src/packets/play_effects.rs` 与
//! `mc-network/src/sound_particles.rs`（400 口径由 `make_*` 统一校验）。

use serde::Deserialize;

use super::admin::{AdminResponse, AdminState};

/// P88 手动音效请求（sound 必选：注册表数字 id 或 `minecraft:` 全名内联；
/// category 缺省 7=Players；volume/pitch 缺省 1.0；x/y/z 必选）。
#[derive(Deserialize)]
struct SoundReq {
    sound: Option<String>,
    category: Option<i32>,
    x: Option<f64>,
    y: Option<f64>,
    z: Option<f64>,
    volume: Option<f32>,
    pitch: Option<f32>,
}

/// P88 手动粒子请求（particle 必选：注册表数字 id；block 系须带 blockstate；
/// dust 系 color/scale 缺省红/1.0；count 缺省 10；x/y/z 必选）。
/// P119 追加可选字段（全部缺省向后兼容，旧请求逐字节不变）：
/// power（dragon_breath/effect/instant_effect，缺省 1.0）、
/// roll（sculk_charge，缺省 0.0）、delay（shriek，缺省 0）、
/// water_blocks（geyser 系，缺省 1）、burst_impulse（geyser_base/poof，缺省 1.0）、
/// item+item_count（item 粒子，item 必填、count 缺省 1）、
/// target_x/y/z+duration（trail，target 三须同给、缺省原点，duration 缺省 10）、
/// dest_x/y/z 或 entity_id+eye_height + ticks（vibration，缺省块源=粒子方块、
/// ticks 缺省 10）。ARGB 色粒子（entity_effect/tinted_leaves/flash）的
/// color 传有符号 i32（如全红=-65536），缺省 -1。
#[derive(Deserialize)]
struct ParticlesReq {
    particle: Option<i32>,
    x: Option<f64>,
    y: Option<f64>,
    z: Option<f64>,
    count: Option<i32>,
    blockstate: Option<i32>,
    color: Option<i32>,
    scale: Option<f32>,
    power: Option<f32>,
    roll: Option<f32>,
    delay: Option<i32>,
    water_blocks: Option<i32>,
    burst_impulse: Option<f32>,
    item: Option<i32>,
    item_count: Option<i32>,
    target_x: Option<f64>,
    target_y: Option<f64>,
    target_z: Option<f64>,
    duration: Option<i32>,
    dest_x: Option<f64>,
    dest_y: Option<f64>,
    dest_z: Option<f64>,
    entity_id: Option<i32>,
    eye_height: Option<f32>,
    ticks: Option<i32>,
}

/// P110 手动爆炸请求（x/y/z 必选；radius 缺省 4.0；sound 缺省 vanilla 全名）。
#[derive(Deserialize)]
struct ExplodeReq {
    sound: Option<String>,
    x: Option<f64>,
    y: Option<f64>,
    z: Option<f64>,
    radius: Option<f32>,
}

fn explode_error(e: mc_network::explode::ExplodeOpError) -> AdminResponse {
    use mc_network::explode::ExplodeOpError::*;
    match e {
        BadSound(s) => AdminResponse::err(400, format!("bad sound {s:?}")),
        BadPos(m) => AdminResponse::err(400, format!("bad pos: {m}")),
        BadRadius(r) => AdminResponse::err(400, format!("bad radius {r} (must be finite and >= 0)")),
    }
}

fn effect_error(e: mc_network::EffectOpError) -> AdminResponse {
    use mc_network::EffectOpError::*;
    match e {
        BadSound(s) => AdminResponse::err(400, format!("bad sound {s:?}")),
        BadCategory(c) => AdminResponse::err(400, format!("category must be 0..=10, got {c}")),
        BadPos(m) => AdminResponse::err(400, format!("bad pos: {m}")),
        BadVolume(v) => AdminResponse::err(400, format!("bad volume {v} (must be finite)")),
        BadPitch(p) => AdminResponse::err(400, format!("bad pitch {p} (must be finite)")),
        UnknownParticle(p) => AdminResponse::err(400, format!("unknown particle {p}")),
        MissingBlockState(p) => {
            AdminResponse::err(400, format!("blockstate required for block-family particle {p}"))
        }
        BadState(s) => AdminResponse::err(400, format!("bad blockstate {s}")),
        BadCount(c) => AdminResponse::err(400, format!("count must be 1..=1000, got {c}")),
        BadColor(m) => AdminResponse::err(400, format!("bad color: {m}")),
        BadScale(s) => AdminResponse::err(400, format!("bad scale {s} (must be finite)")),
        BadPower(v) => AdminResponse::err(400, format!("bad power {v} (must be finite)")),
        BadRoll(v) => AdminResponse::err(400, format!("bad roll {v} (must be finite)")),
        BadBurstImpulse(v) => {
            AdminResponse::err(400, format!("bad burst_impulse {v} (must be finite)"))
        }
        BadDelay(d) => AdminResponse::err(400, format!("bad delay {d} (must be >= 0)")),
        BadWaterBlocks(w) => {
            AdminResponse::err(400, format!("bad water_blocks {w} (must be >= 1)"))
        }
        MissingItem(p) => {
            AdminResponse::err(400, format!("item required for item particle {p}"))
        }
        BadItem(i) => AdminResponse::err(400, format!("bad item {i} (must be >= 1)")),
        BadItemCount(c) => {
            AdminResponse::err(400, format!("bad item_count {c} (must be 1..=99)"))
        }
        BadDuration(d) => AdminResponse::err(400, format!("bad duration {d} (must be >= 0)")),
        BadTicks(t) => AdminResponse::err(400, format!("bad ticks {t} (must be >= 0)")),
        BadEntity(e) => AdminResponse::err(400, format!("bad entity_id {e} (must be >= 0)")),
        BadEyeHeight(v) => {
            AdminResponse::err(400, format!("bad eye_height {v} (must be finite)"))
        }
        BadTarget(m) => AdminResponse::err(400, format!("bad target: {m}")),
    }
}

/// P88 `POST /api/effects/sound`：手动音效，按给定方块视距扇出。
/// 400 口径：坏 json / 缺 sound / 空名·超 256 / 数字 id 越界 / category 非 0..=10 /
/// 缺 x/y/z / 坐标越界·非有限 / volume/pitch 非有限（P85/P86 同形）。
pub(crate) fn handle_effects_sound_post(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: SoundReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let sound = match req.sound.as_deref() {
        Some(s) if !s.trim().is_empty() => s,
        _ => return AdminResponse::err(400, "sound required"),
    };
    let (x, y, z) = match (req.x, req.y, req.z) {
        (Some(x), Some(y), Some(z)) => (x, y, z),
        _ => return AdminResponse::err(400, "x/y/z required"),
    };
    let (body, (bx, _, bz)) = match mc_network::sound_particles::make_sound_body(
        sound,
        req.category.unwrap_or(7),
        x,
        y,
        z,
        req.volume.unwrap_or(1.0),
        req.pitch.unwrap_or(1.0),
    ) {
        Ok(ok) => ok,
        Err(e) => return effect_error(e),
    };
    let chunk = mc_world::chunk_of_block(bx, bz);
    let sent = state.hub.recipients_in_view(0, chunk).len();
    state.hub.broadcast(0, chunk, mc_protocol::packets::PLAY_SOUND_EFFECT_S2C_ID, &body);
    AdminResponse::json(200, serde_json::json!({"ok": true, "sent": sent}))
}

/// P88 `POST /api/effects/particles`：手动粒子，按给定方块视距扇出。
/// 400 口径：坏 json / 缺 particle / 缺 x/y/z / 未知 id /
/// block 系缺 blockstate（或负）/ count 非 1..=1000 / dust scale 非有限；
/// P119：target_*/dest_* 三元组须同给，复杂型缺参/坏参由 `make_*` 统一 400。
pub(crate) fn handle_effects_particles_post(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: ParticlesReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let particle = match req.particle {
        Some(p) => p,
        _ => return AdminResponse::err(400, "particle required"),
    };
    let (x, y, z) = match (req.x, req.y, req.z) {
        (Some(x), Some(y), Some(z)) => (x, y, z),
        _ => return AdminResponse::err(400, "x/y/z required"),
    };
    let target = match (req.target_x, req.target_y, req.target_z) {
        (Some(tx), Some(ty), Some(tz)) => Some((tx, ty, tz)),
        (None, None, None) => None,
        _ => return AdminResponse::err(400, "target_x/target_y/target_z required together"),
    };
    let vibration_dest = match (req.dest_x, req.dest_y, req.dest_z) {
        (Some(dx), Some(dy), Some(dz)) => Some((dx, dy, dz)),
        (None, None, None) => None,
        _ => return AdminResponse::err(400, "dest_x/dest_y/dest_z required together"),
    };
    let opts = mc_network::ManualParticleOptions {
        blockstate: req.blockstate,
        color: req.color,
        scale: req.scale,
        power: req.power,
        roll: req.roll,
        delay: req.delay,
        water_blocks: req.water_blocks,
        burst_impulse: req.burst_impulse,
        item: req.item,
        item_count: req.item_count,
        target,
        duration: req.duration,
        vibration_dest,
        vibration_entity: req.entity_id,
        eye_height: req.eye_height,
        ticks: req.ticks,
    };
    let (body, (bx, _, bz)) = match mc_network::sound_particles::make_particles_body(
        particle,
        x,
        y,
        z,
        req.count.unwrap_or(10),
        opts,
    ) {
        Ok(ok) => ok,
        Err(e) => return effect_error(e),
    };
    let chunk = mc_world::chunk_of_block(bx, bz);
    let sent = state.hub.recipients_in_view(0, chunk).len();
    state.hub.broadcast(0, chunk, mc_protocol::packets::PLAY_LEVEL_PARTICLES_S2C_ID, &body);
    AdminResponse::json(200, serde_json::json!({"ok": true, "sent": sent}))
}

/// P110 `POST /api/effects/explode`：全服广播一个 0x24 Explode（最小实现）。
/// 400 口径：坏 json / 缺 x/y/z / 坏音名 / 坐标越界·非有限 / 半径非有限或负数。
pub(crate) fn handle_effects_explode_post(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: ExplodeReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let (x, y, z) = match (req.x, req.y, req.z) {
        (Some(x), Some(y), Some(z)) => (x, y, z),
        _ => return AdminResponse::err(400, "x/y/z required"),
    };
    let sent = match mc_network::explode::broadcast_explode(
        &state.hub,
        x,
        y,
        z,
        req.radius.unwrap_or(mc_network::explode::DEFAULT_EXPLODE_RADIUS),
        req.sound.as_deref().unwrap_or(mc_network::explode::DEFAULT_EXPLODE_SOUND),
    ) {
        Ok(n) => n,
        Err(e) => return explode_error(e),
    };
    AdminResponse::json(200, serde_json::json!({"ok": true, "sent": sent}))
}

#[cfg(test)]
mod tests {
    use crate::admin::{AdminResponse, AdminState};
    use super::*;

    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    fn test_state() -> AdminState {
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let base = std::env::temp_dir().join(format!("mc-fx-ut-{}-{n}", std::process::id()));
        AdminState {
            hub: std::sync::Arc::new(mc_network::BroadcastHub::new()),
            drops: std::sync::Arc::new(mc_network::DropState::new(base.clone(), 777)),
            mutable: std::sync::Arc::new(mc_world::MutableWorld::new(777)),
            seed: 777,
            world_dir: base.join("world"),
            view_distance: 2,
        }
    }

    fn body_json(resp: &AdminResponse) -> serde_json::Value {
        serde_json::from_slice(&resp.body).unwrap()
    }

    /// P88：两端点 400 口径与 P85/P86 同形；合法触发按视距扇出
    ///（`sent` 记视距内接收者数），空服 200。
    #[test]
    fn effects_handlers_validate_and_fan_out_in_view() {
        let st = test_state();
        // 400：坏 json / 缺 sound / 空 sound / 坏 category / 缺坐标。
        assert_eq!(handle_effects_sound_post(&st, b"{oops").status, 400);
        assert_eq!(handle_effects_sound_post(&st, br#"{"x":0,"y":64,"z":0}"#).status, 400);
        assert_eq!(handle_effects_sound_post(&st, br#"{"sound":"","x":0,"y":64,"z":0}"#).status, 400);
        assert_eq!(
            handle_effects_sound_post(&st, br#"{"sound":"m:a","category":11,"x":0,"y":64,"z":0}"#).status,
            400
        );
        assert_eq!(handle_effects_sound_post(&st, br#"{"sound":"m:a","x":0,"y":64}"#).status, 400);
        // 400：粒子坏 json / 缺 particle / 未知 id / 未实现 data 型 / block 系缺 state。
        assert_eq!(handle_effects_particles_post(&st, b"{oops").status, 400);
        assert_eq!(handle_effects_particles_post(&st, br#"{"x":0,"y":64,"z":0}"#).status, 400);
        assert_eq!(
            handle_effects_particles_post(&st, br#"{"particle":128,"x":0,"y":64,"z":0}"#).status,
            400
        );
        assert_eq!(
            handle_effects_particles_post(&st, br#"{"particle":57,"x":0,"y":64,"z":0}"#).status,
            400
        );
        assert_eq!(
            handle_effects_particles_post(&st, br#"{"particle":1,"x":0,"y":64,"z":0}"#).status,
            400
        );
        // 空服合法触发 200（sent=0，不 500）。
        let r = handle_effects_sound_post(
            &st,
            br#"{"sound":"minecraft:entity.player.levelup","x":0,"y":64,"z":0}"#,
        );
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["sent"], 0);
        let r = handle_effects_particles_post(
            &st,
            br#"{"particle":1,"blockstate":1,"x":0,"y":64,"z":0}"#,
        );
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["sent"], 0);
        // 注册近端（同区块）+ 远端（视距外）：近端收包，远端收不到，sent=1。
        let (atx, arx) = crossbeam_channel::unbounded();
        let (btx, brx) = crossbeam_channel::unbounded();
        st.hub.register_with_name(41, atx, 2, (0.5, 64.0, 0.5), "Near".into(), "127.0.0.1:41".into());
        st.hub.register_with_name(42, btx, 2, (900.5, 64.0, 900.5), "Far".into(), "127.0.0.1:42".into());
        let r = handle_effects_sound_post(&st, br#"{"sound":"5","category":4,"x":0,"y":64,"z":0}"#);
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["sent"], 1);
        let pkt = arx.try_recv().expect("near conn must receive the manual sound");
        assert_eq!(pkt.id, mc_protocol::packets::PLAY_SOUND_EFFECT_S2C_ID);
        assert_eq!(pkt.id, 0x77);
        let (v, used) = mc_protocol::packets::SoundEffect::decode_body(&pkt.body).unwrap();
        assert_eq!(used, pkt.body.len());
        assert_eq!(v.sound, mc_protocol::packets::SoundEventRef::Registry(5));
        assert!(brx.try_recv().is_err(), "far conn must not receive view effects");
        let r = handle_effects_particles_post(
            &st,
            br#"{"particle":21,"color":16711680,"scale":1.0,"x":0,"y":64,"z":0}"#,
        );
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["sent"], 1);
        let pkt = arx.try_recv().expect("near conn must receive the manual particles");
        assert_eq!(pkt.id, mc_protocol::packets::PLAY_LEVEL_PARTICLES_S2C_ID);
        assert_eq!(pkt.id, 0x30);
        let (p, used) = mc_protocol::packets::LevelParticles::decode_body(&pkt.body).unwrap();
        assert_eq!(used, pkt.body.len());
        assert_eq!(p.particle_id, mc_protocol::packets::PARTICLE_DUST);
        assert!(brx.try_recv().is_err());
        // P119：item 粒子（57）带 item 参 200 且 data 按模板序；缺参/半拉 target 400。
        let r = handle_effects_particles_post(
            &st,
            br#"{"particle":57,"item":55,"item_count":2,"x":0,"y":64,"z":0}"#,
        );
        assert_eq!(r.status, 200);
        let pkt = arx.try_recv().expect("near conn must receive the manual item particle");
        let (p, used) = mc_protocol::packets::LevelParticles::decode_body(&pkt.body).unwrap();
        assert_eq!(used, pkt.body.len());
        assert_eq!(p.particle_id, mc_protocol::packets::PARTICLE_ITEM);
        assert_eq!(p.data, mc_protocol::packets::ParticleData::Item { item_id: 55, count: 2 });
        assert_eq!(
            handle_effects_particles_post(
                &st,
                br#"{"particle":57,"item":0,"x":0,"y":64,"z":0}"#
            )
            .status,
            400
        );
        assert_eq!(
            handle_effects_particles_post(
                &st,
                br#"{"particle":59,"target_x":1,"x":0,"y":64,"z":0}"#
            )
            .status,
            400
        );
        // P119：trail 带完整 target 200；vibration entity 源 200。
        assert_eq!(
            handle_effects_particles_post(
                &st,
                br#"{"particle":59,"target_x":1,"target_y":65,"target_z":2,"duration":30,"color":1122867,"x":0,"y":64,"z":0}"#
            )
            .status,
            200
        );
        let pkt = arx.try_recv().expect("near conn must receive the manual trail");
        let (p, _) = mc_protocol::packets::LevelParticles::decode_body(&pkt.body).unwrap();
        assert_eq!(
            p.data,
            mc_protocol::packets::ParticleData::Trail {
                target: (1.0, 65.0, 2.0),
                color: 1122867,
                duration: 30
            }
        );
        assert_eq!(
            handle_effects_particles_post(
                &st,
                br#"{"particle":58,"entity_id":42,"eye_height":1.62,"ticks":5,"x":0,"y":64,"z":0}"#
            )
            .status,
            200
        );
        let pkt = arx.try_recv().expect("near conn must receive the manual vibration");
        let (p, _) = mc_protocol::packets::LevelParticles::decode_body(&pkt.body).unwrap();
        assert_eq!(
            p.data,
            mc_protocol::packets::ParticleData::Vibration {
                source: mc_protocol::packets::VibrationSource::Entity {
                    entity_id: 42,
                    eye_height: 1.62
                },
                ticks: 5
            }
        );
        assert!(brx.try_recv().is_err());
    }

    /// P110：爆炸端点 400 全形 + 空服 200 + 全服扇出（远近都收，0x50 非 0x24 不混）。
    #[test]
    fn effects_explode_handler_validates_and_broadcasts_globally() {
        let st = test_state();
        assert_eq!(handle_effects_explode_post(&st, b"{oops").status, 400);
        assert_eq!(handle_effects_explode_post(&st, br#"{"x":0,"y":64}"#).status, 400);
        assert_eq!(handle_effects_explode_post(&st, br#"{"sound":"","x":0,"y":64,"z":0}"#).status, 400);
        assert_eq!(
            handle_effects_explode_post(&st, br#"{"sound":"m:a","x":0,"y":64,"z":0,"radius":-1}"#).status,
            400
        );
        assert_eq!(
            handle_effects_explode_post(&st, br#"{"sound":"m:a","x":1e400,"y":64,"z":0}"#).status,
            400
        );
        // 空服合法 200（sent=0）。
        let r = handle_effects_explode_post(&st, br#"{"x":0,"y":64,"z":0}"#);
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["sent"], 0);
        // 远近两端都收到 0x24，包体可解。
        let (atx, arx) = crossbeam_channel::unbounded();
        let (btx, brx) = crossbeam_channel::unbounded();
        st.hub.register_with_name(41, atx, 2, (0.5, 64.0, 0.5), "Near".into(), "127.0.0.1:41".into());
        st.hub.register_with_name(42, btx, 2, (900.5, 64.0, 900.5), "Far".into(), "127.0.0.1:42".into());
        let r = handle_effects_explode_post(&st, br#"{"x":0,"y":64,"z":0,"radius":6.5}"#);
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["sent"], 2);
        for rx in [&arx, &brx] {
            let pkt = rx.try_recv().unwrap();
            assert_eq!(pkt.id, mc_protocol::packets::PLAY_EXPLODE_S2C_ID);
            assert_eq!(pkt.id, 0x24);
            let (v, used) = mc_protocol::packets::Explode::decode_body(&pkt.body).unwrap();
            assert_eq!(used, pkt.body.len());
            assert_eq!(v.radius, 6.5);
            assert_eq!(v.particle, mc_protocol::packets::PARTICLE_EXPLOSION_EMITTER);
        }
    }
}
