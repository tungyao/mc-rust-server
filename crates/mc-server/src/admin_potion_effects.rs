//! admin_potion_effects: P94 药水效果后台联动（只兼容 26.3/777）。
//!
//! 从 `admin.rs` 拆出（文件预算所迫），模式抄 P88 `admin_effects.rs`：
//! - `GET /api/effects`：列在线玩家当前活跃效果（hub 快照定在线集，
//!   DropState 内存表为真相源；无效果者 `effects: []` 如实列出）。
//! - `POST /api/effect` `{username|conn_id|uuid, effect, duration_ticks?, amplifier?}`：
//!   手动施加（effect 收 `minecraft:speed` 全名/`speed` 短名/数字 id 串或数字，
//!   duration_ticks 缺省 3600、amplifier 缺省 0；校验口径见
//!   `mc_network::potion_effects::{resolve_effect, validate_duration, validate_amplifier}`，
//!   400 与 P85/P86 同形；离线用户 400）。施加即双轨发 UpdateMobEffect
//!   （本人 entity=1 + 视者对外 id；同级更短被忽略时 `changed=false` 如实回包零包）。
//! - `POST /api/effect-clear` `{username|conn_id|uuid, effect?}`：清指定效果或全部，
//!   逐条双轨发 RemoveMobEffect；未生效/未指定效果不存在时幂等 200 空表，
//!   仅未知效果名本身 400。
//! - P129：两端点另收 `entity_id` 生物分支（与玩家定位字段互斥——两者都缺或
//!   都有均 400；实体不存在/为载具 400）。施加同校验口径，通知走 known 视者轨
//!   （entity=生物 id）；瞬时效果当拍结算不存留（回包 `instant:true`）；
//!   `GET /api/effects` 仍只列玩家（生物效果诊断另行，残留）。
//!
//! 与 P88 音效端点同口径：走 hub 直发、不查开关注；但到期/周期推进仍只在全服
//! 唯一 ticker（生产入口 NetConfig 开关开时倒计时，关时手动施加只挂不走，见报告）。
//! 包体口径见 `mc-protocol/src/packets/play_mob_effect.rs` 与
//! `mc-network/src/potion_effects.rs`；状态见 `drop_state::mob_effects`（只存内存）。

use serde::Deserialize;

use super::admin::{resolve_conn, AdminResponse, AdminState};

/// P94 手动施加请求（effect 为字符串名或数字 id 的灵活解码见 `effect_id_value`）。
#[derive(Deserialize)]
struct EffectReq {
    username: Option<String>,
    conn_id: Option<u64>,
    uuid: Option<String>,
    /// P129：生物池实体 id 分支（与上面玩家定位字段互斥）。
    entity_id: Option<i32>,
    effect: Option<serde_json::Value>,
    effect_id: Option<i32>,
    duration_ticks: Option<i32>,
    amplifier: Option<i32>,
}

/// P94 手动清除请求（effect 缺省清全部）。
#[derive(Deserialize)]
struct EffectClearReq {
    username: Option<String>,
    conn_id: Option<u64>,
    uuid: Option<String>,
    /// P129：生物池实体 id 分支（与上面玩家定位字段互斥）。
    entity_id: Option<i32>,
    effect: Option<serde_json::Value>,
    effect_id: Option<i32>,
}

/// effect 字段灵活取值：`effect_id` 数字字段优先，其次 `effect`（数字或名字符串）。
fn effect_arg(req_effect: &Option<serde_json::Value>, req_id: Option<i32>) -> Option<String> {
    if let Some(id) = req_id {
        return Some(id.to_string());
    }
    match req_effect {
        Some(serde_json::Value::String(s)) => Some(s.clone()),
        Some(serde_json::Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

/// P129 目标形状口径：玩家定位（username/conn_id/uuid 任一出现）与 `entity_id`
/// 必须恰有一个；都缺、都有均 400（先于一切其它校验）。
fn target_shape_ok(player_present: bool, entity_id: Option<i32>) -> Result<(), AdminResponse> {
    match (player_present, entity_id) {
        (true, Some(_)) => Err(AdminResponse::err(
            400,
            "specify either a player target (uuid/username/conn_id) or entity_id, not both",
        )),
        (false, None) => Err(AdminResponse::err(
            400,
            "uuid, username, conn_id or entity_id required",
        )),
        _ => Ok(()),
    }
}

fn effect_json(e: &mc_world::potion_effects::ActiveMobEffect) -> serde_json::Value {
    serde_json::json!({
        "effect_id": e.effect_id,
        "effect": mc_world::potion_effects::mob_effect_name(e.effect_id).unwrap_or("minecraft:unknown"),
        "amplifier": e.amplifier,
        "duration_ticks": e.duration,
        "remaining_ticks": e.remaining,
        "flags": e.flags,
    })
}

/// `GET /api/effects`：在线玩家（按 conn_id 排序）各自的当前活跃效果全表。
pub(crate) fn handle_effects_get(state: &AdminState) -> AdminResponse {
    let mut entries = state.hub.snapshot();
    entries.sort_by_key(|e| e.conn_id);
    let online: Vec<serde_json::Value> = entries
        .iter()
        .map(|e| {
            let effects: Vec<serde_json::Value> =
                state.drops.active_effects(e.conn_id).iter().map(effect_json).collect();
            serde_json::json!({
                "conn_id": e.conn_id,
                "username": e.username,
                "uuid": e.uuid,
                "effects": effects,
            })
        })
        .collect();
    AdminResponse::json(200, serde_json::json!({"ok": true, "online": online, "count": online.len()}))
}

/// `POST /api/effect`：手动施加一条效果（双轨发 UpdateMobEffect）。
/// 400 口径：坏 json / 缺 effect / 未知效果 / duration 非 (-1 或 1..=72000) /
/// amplifier 非 0..=255 / 用户离线（`resolve_conn` 同形）/ 玩家与 entity_id
/// 定位同缺或同有 / entity_id 不存在或为载具（P129）。
pub(crate) fn handle_effect_post(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: EffectReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let player_present = req.username.is_some() || req.conn_id.is_some() || req.uuid.is_some();
    if let Err(resp) = target_shape_ok(player_present, req.entity_id) {
        return resp;
    }
    let effect_s = match effect_arg(&req.effect, req.effect_id) {
        Some(s) if !s.trim().is_empty() => s,
        _ => return AdminResponse::err(400, "effect required"),
    };
    let effect_id = match mc_network::potion_effects::resolve_effect(&effect_s) {
        Ok(id) => id,
        Err(mc_network::MobEffectOpError::UnknownEffect(s)) => {
            return AdminResponse::err(400, format!("unknown effect {s:?}"))
        }
        Err(_) => return AdminResponse::err(400, "bad effect"),
    };
    let duration = match mc_network::potion_effects::validate_duration(req.duration_ticks.unwrap_or(3600)) {
        Ok(d) => d,
        Err(mc_network::MobEffectOpError::BadDuration(d)) => {
            return AdminResponse::err(400, format!("duration_ticks must be -1 or 1..=72000, got {d}"))
        }
        Err(_) => return AdminResponse::err(400, "bad duration_ticks"),
    };
    let amplifier = match mc_network::potion_effects::validate_amplifier(req.amplifier.unwrap_or(0)) {
        Ok(a) => a,
        Err(mc_network::MobEffectOpError::BadAmplifier(a)) => {
            return AdminResponse::err(400, format!("amplifier must be 0..=255, got {a}"))
        }
        Err(_) => return AdminResponse::err(400, "bad amplifier"),
    };
    // P129 生物分支：实体须存在且非载具（载具非 LivingEntity，不收效果）。
    if let Some(entity_id) = req.entity_id {
        let Some(mob) = state.drops.mob_get(entity_id) else {
            return AdminResponse::err(400, format!("unknown entity_id {entity_id}"));
        };
        if mob.is_vehicle() {
            return AdminResponse::err(400, "entity_id must be a living mob (vehicles take no mob effects)");
        }
        let applied = match mc_network::apply_to_mob_and_notify(
            Some(&state.hub),
            &state.drops,
            entity_id,
            effect_id,
            amplifier,
            duration,
            mc_world::potion_effects::EFFECT_FLAGS_POTION,
            1.0,
        ) {
            Some(a) => a,
            None => return AdminResponse::err(400, "effect rejected"),
        };
        if let Some(snapshot) = applied.snapshot {
            return AdminResponse::json(
                200,
                serde_json::json!({
                    "ok": true,
                    "entity_id": entity_id,
                    "effect": effect_json(&snapshot),
                    "changed": applied.changed,
                    "created": applied.created,
                }),
            );
        }
        // 瞬时：当拍已结算不存留，回包如实带 hp_left/died（合成快照仅供形状）。
        let synthetic = mc_world::potion_effects::ActiveMobEffect::new(
            effect_id,
            amplifier,
            duration,
            mc_world::potion_effects::EFFECT_FLAGS_POTION,
        );
        return AdminResponse::json(
            200,
            serde_json::json!({
                "ok": true,
                "entity_id": entity_id,
                "effect": effect_json(&synthetic),
                "changed": applied.changed,
                "created": false,
                "instant": true,
                "hp_left": applied.hp_left,
                "died": applied.died,
            }),
        );
    }
    let (conn, user) = match resolve_conn(state, req.username.as_deref(), req.conn_id, req.uuid.as_deref()) {
        Ok(v) => v,
        Err(e) => return AdminResponse::err(400, e),
    };
    let applied = match mc_network::apply_and_notify(
        &state.hub,
        &state.drops,
        conn,
        effect_id,
        amplifier,
        duration,
        mc_world::potion_effects::EFFECT_FLAGS_POTION,
    ) {
        Some(a) => a,
        None => return AdminResponse::err(400, "effect rejected"),
    };
    AdminResponse::json(
        200,
        serde_json::json!({
            "ok": true,
            "conn_id": conn,
            "username": user,
            "effect": effect_json(&applied.snapshot),
            "changed": applied.changed,
            "created": applied.created,
        }),
    )
}

/// `POST /api/effect-clear`：清指定效果或全部（双轨发 RemoveMobEffect）。
/// 400 口径：坏 json / 未知效果名 / 用户离线 / 定位同缺或同有 / entity_id
/// 不存在或为载具（P129）；清不存在的效果幂等 200。
pub(crate) fn handle_effect_clear_post(state: &AdminState, body: &[u8]) -> AdminResponse {
    let req: EffectClearReq = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return AdminResponse::err(400, "bad json"),
    };
    let player_present = req.username.is_some() || req.conn_id.is_some() || req.uuid.is_some();
    if let Err(resp) = target_shape_ok(player_present, req.entity_id) {
        return resp;
    }
    let only = match effect_arg(&req.effect, req.effect_id) {
        Some(s) if !s.trim().is_empty() => {
            match mc_network::potion_effects::resolve_effect(&s) {
                Ok(id) => Some(id),
                Err(_) => return AdminResponse::err(400, format!("unknown effect {s:?}")),
            }
        }
        _ => None,
    };
    // P129 生物分支：同 effect-post 的存在/载具口径；清不存在的效果幂等 200。
    if let Some(entity_id) = req.entity_id {
        let Some(mob) = state.drops.mob_get(entity_id) else {
            return AdminResponse::err(400, format!("unknown entity_id {entity_id}"));
        };
        if mob.is_vehicle() {
            return AdminResponse::err(400, "entity_id must be a living mob (vehicles take no mob effects)");
        }
        let removed = mc_network::clear_mob_and_notify(&state.hub, &state.drops, entity_id, only);
        let removed_json: Vec<serde_json::Value> = removed.iter().map(effect_json).collect();
        return AdminResponse::json(
            200,
            serde_json::json!({"ok": true, "entity_id": entity_id, "removed": removed_json}),
        );
    }
    let (conn, user) = match resolve_conn(state, req.username.as_deref(), req.conn_id, req.uuid.as_deref()) {
        Ok(v) => v,
        Err(e) => return AdminResponse::err(400, e),
    };
    let removed = mc_network::clear_and_notify(&state.hub, &state.drops, conn, only);
    let removed_json: Vec<serde_json::Value> = removed.iter().map(effect_json).collect();
    AdminResponse::json(
        200,
        serde_json::json!({"ok": true, "conn_id": conn, "username": user, "removed": removed_json}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admin::AdminResponse as AR;

    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    fn test_state() -> AdminState {
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let base = std::env::temp_dir().join(format!("mc-p94-admin-{n}-{}", std::process::id()));
        AdminState {
            hub: std::sync::Arc::new(mc_network::BroadcastHub::new()),
            drops: std::sync::Arc::new(mc_network::DropState::new(base.clone(), 777)),
            mutable: std::sync::Arc::new(mc_world::MutableWorld::new(777)),
            seed: 777,
            world_dir: base.join("world"),
            view_distance: 2,
        }
    }

    fn body_json(resp: &AR) -> serde_json::Value {
        serde_json::from_slice(&resp.body).unwrap()
    }

    fn register_steve(st: &AdminState) -> crossbeam_channel::Receiver<mc_network::QueuedPacket> {
        let (tx, rx) = crossbeam_channel::unbounded();
        st.hub.register_with_name(41, tx, 2, (0.5, 64.0, 0.5), "Steve".into(), "127.0.0.1:41".into());
        rx
    }

    /// P94：三端点 400 口径与 P85/P88 同形；施加真发 UpdateMobEffect(135)、
    /// 清除真发 RemoveMobEffect(79)、列表与_drop state 同步。
    #[test]
    fn effect_handlers_validate_apply_list_and_clear() {
        use mc_world::potion_effects::{EFFECT_SPEED, EFFECT_STRENGTH};
        let st = test_state();
        let rx = register_steve(&st);
        // 列表初始：Steve 在线但无效果。
        let r = handle_effects_get(&st);
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["count"], 1);
        assert_eq!(v["online"][0]["username"], "Steve");
        assert_eq!(v["online"][0]["effects"].as_array().unwrap().len(), 0);
        // 400：坏 json / 缺 effect / 未知效果 / 坏时长(0/超120000)/坏等级(256)/离线用户。
        assert_eq!(handle_effect_post(&st, b"{oops").status, 400);
        assert_eq!(handle_effect_post(&st, br#"{"username":"Steve"}"#).status, 400);
        assert_eq!(handle_effect_post(&st, br#"{"username":"Steve","effect":"minecraft:nope"}"#).status, 400);
        assert_eq!(
            handle_effect_post(&st, br#"{"username":"Steve","effect":"speed","duration_ticks":0}"#).status,
            400
        );
        assert_eq!(
            handle_effect_post(&st, br#"{"username":"Steve","effect":"speed","duration_ticks":72001}"#).status,
            400
        );
        assert_eq!(
            handle_effect_post(&st, br#"{"username":"Steve","effect":"speed","amplifier":256}"#).status,
            400
        );
        assert_eq!(
            handle_effect_post(&st, br#"{"username":"Ghost","effect":"speed"}"#).status,
            400,
            "offline user must be 400 like /api/give"
        );
        assert_eq!(handle_effect_clear_post(&st, b"{oops").status, 400);
        assert_eq!(
            handle_effect_clear_post(&st, br#"{"username":"Steve","effect":"minecraft:nope"}"#).status,
            400
        );
        // 合法施加 strength I 3600：200 + 本人收到 0x87(entity=1)。
        let r = handle_effect_post(
            &st,
            br#"{"username":"Steve","effect":"minecraft:strength","duration_ticks":3600,"amplifier":0}"#,
        );
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["effect"]["effect_id"], EFFECT_STRENGTH);
        assert_eq!(v["effect"]["effect"], "minecraft:strength");
        assert_eq!(v["effect"]["remaining_ticks"], 3600);
        assert_eq!(v["changed"], true);
        let pkt = rx.try_recv().expect("apply must unicast UpdateMobEffect to actor");
        assert_eq!(pkt.id, mc_protocol::packets::PLAY_UPDATE_MOB_EFFECT_S2C_ID);
        assert_eq!(pkt.id, 135);
        let (u, used) = mc_protocol::packets::UpdateMobEffect::decode_body(&pkt.body).unwrap();
        assert_eq!(used, pkt.body.len());
        assert_eq!((u.entity_id, u.effect_id, u.amplifier, u.duration, u.flags), (1, EFFECT_STRENGTH, 0, 3600, 0x06));
        // 数字 id 形式 + 缺省时长/等级：speed 缺省 3600/0。
        let r = handle_effect_post(&st, br#"{"username":"Steve","effect":0}"#);
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["effect"]["effect_id"], EFFECT_SPEED);
        assert_eq!(body_json(&r)["effect"]["duration_ticks"], 3600);
        let _ = rx.try_recv().expect("second apply must notify");
        // 同级更短再施加：changed=false 零包（诚实回包，不假装刷新）。
        let r = handle_effect_post(
            &st,
            br#"{"username":"Steve","effect":"strength","duration_ticks":60}"#,
        );
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["changed"], false);
        assert!(rx.try_recv().is_err(), "unchanged apply must not send packets");
        // 列表：两效果按 id 升序（speed=0 在 strength=4 前）。
        let v = body_json(&handle_effects_get(&st));
        let effs = v["online"][0]["effects"].as_array().unwrap();
        assert_eq!(effs.len(), 2);
        assert_eq!(effs[0]["effect"], "minecraft:speed");
        assert_eq!(effs[1]["effect"], "minecraft:strength");
        assert_eq!(effs[1]["remaining_ticks"], 3600);
        // 清指定 speed：removed 一条 + RemoveMobEffect(79) 本人包。
        let r = handle_effect_clear_post(&st, br#"{"username":"Steve","effect":"speed"}"#);
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["removed"].as_array().unwrap().len(), 1);
        let pkt = rx.try_recv().expect("clear must notify actor");
        assert_eq!(pkt.id, mc_protocol::packets::PLAY_REMOVE_MOB_EFFECT_S2C_ID);
        assert_eq!(pkt.id, 79);
        let (rm, _) = mc_protocol::packets::RemoveMobEffect::decode_body(&pkt.body).unwrap();
        assert_eq!(rm, mc_protocol::packets::RemoveMobEffect { entity_id: 1, effect_id: EFFECT_SPEED });
        // 再清不存在的 speed：幂等 200 空表零包。
        let r = handle_effect_clear_post(&st, br#"{"username":"Steve","effect":"speed"}"#);
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["removed"].as_array().unwrap().len(), 0);
        assert!(rx.try_recv().is_err());
        // 全清剩余 strength。
        let r = handle_effect_clear_post(&st, br#"{"username":"Steve"}"#);
        assert_eq!(body_json(&r)["removed"].as_array().unwrap().len(), 1);
        let _ = rx.try_recv().expect("clear-all must notify");
        assert!(st.drops.active_effects(41).is_empty());
        assert_eq!(body_json(&handle_effects_get(&st))["online"][0]["effects"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn effect_post_supports_conn_id_and_infinite_duration() {
        let st = test_state();
        let _rx = register_steve(&st);
        let r = handle_effect_post(&st, br#"{"conn_id":41,"effect_id":13,"duration_ticks":-1}"#);
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["effect"]["effect"], "minecraft:invisibility");
        assert_eq!(v["effect"]["remaining_ticks"], -1);
        // conn_id 离线 400。
        assert_eq!(handle_effect_post(&st, br#"{"conn_id":999,"effect":"speed"}"#).status, 400);
        // 无定位字段 400（resolve_conn 同形）。
        assert_eq!(handle_effect_post(&st, br#"{"effect":"speed"}"#).status, 400);
    }

    /// P129：entity_id 生物分支——施加/清除/互斥与未知实体 400、瞬时当拍结算、
    /// known 视者收到以生物 id 为实体的 0x87/0x4F。
    #[test]
    fn p129_entity_branch_apply_clear_and_shape_rules() {
        use mc_world::potion_effects::{EFFECT_INSTANT_DAMAGE, EFFECT_STRENGTH};
        let st = test_state();
        let rx = register_steve(&st);
        // 生成一只猪（走既有后台队列 + drain，与生产同入口）。
        let pig_type = mc_world::spec_by_name("pig").unwrap().entity_type_id;
        st.drops.enqueue_mob_command(mc_world::MobCommand::Spawn {
            entity_type_id: pig_type,
            anchor: (0.5, 70.0, 0.5),
            baby: false,
            custom_name: None,
        });
        let (spawned, _) = st.drops.drain_mob_commands(&st.mutable);
        assert_eq!(spawned.len(), 1);
        let pig_id = spawned[0];
        st.drops.mob_mark_known(41, pig_id);
        let body = |extra: &str| -> Vec<u8> {
            format!(r#"{{"entity_id":{pig_id}{extra}}}"#).into_bytes()
        };
        // 400：玩家定位与 entity_id 同有 / 未知实体 / 未知效果。
        assert_eq!(
            handle_effect_post(&st, format!(r#"{{"username":"Steve","entity_id":{pig_id},"effect":"speed"}}"#).as_bytes()).status,
            400,
            "player + entity both present must be 400"
        );
        assert_eq!(handle_effect_post(&st, br#"{"entity_id":999999,"effect":"speed"}"#).status, 400);
        assert_eq!(handle_effect_post(&st, &body(r#","effect":"minecraft:nope""#)).status, 400);
        assert_eq!(handle_effect_clear_post(&st, br#"{"entity_id":999999}"#).status, 400);
        assert_eq!(
            handle_effect_clear_post(&st, format!(r#"{{"conn_id":41,"entity_id":{pig_id}}}"#).as_bytes()).status,
            400,
            "clear: player + entity both present must be 400"
        );
        // 合法施加 strength：200 + known 视者收到 0x87(entity=猪)。
        let r = handle_effect_post(&st, &body(r#","effect":"strength","duration_ticks":3600"#));
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["entity_id"], pig_id);
        assert_eq!(v["effect"]["effect_id"], EFFECT_STRENGTH);
        assert_eq!(v["changed"], true);
        let pkt = rx.try_recv().expect("known viewer must receive mob UpdateMobEffect");
        assert_eq!(pkt.id, mc_protocol::packets::PLAY_UPDATE_MOB_EFFECT_S2C_ID);
        let (u, _) = mc_protocol::packets::UpdateMobEffect::decode_body(&pkt.body).unwrap();
        assert_eq!((u.entity_id, u.effect_id), (pig_id, EFFECT_STRENGTH));
        assert_eq!(st.drops.mob_entity_effects(pig_id).len(), 1);
        // 瞬时 harming：当拍 -6 HP（10->4）、不存留、回包 instant/died=false。
        let r = handle_effect_post(&st, &body(r#","effect":"instant_damage""#));
        assert_eq!(r.status, 200);
        let v = body_json(&r);
        assert_eq!(v["instant"], true);
        assert_eq!(v["hp_left"], 4.0, "instant damage must settle immediately: {v}");
        assert_eq!(v["died"], false);
        assert!(st
            .drops
            .mob_entity_effects(pig_id)
            .iter()
            .all(|e| e.effect_id != EFFECT_INSTANT_DAMAGE));
        assert_eq!(st.drops.mob_get(pig_id).unwrap().hp, 4.0);
        // 清除 strength：200 removed 一条 + 0x4F(entity=猪)；再清幂等空表。
        let r = handle_effect_clear_post(&st, &body(r#","effect":"strength""#));
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["removed"].as_array().unwrap().len(), 1);
        let pkt = rx.try_recv().expect("known viewer must receive mob RemoveMobEffect");
        assert_eq!(pkt.id, mc_protocol::packets::PLAY_REMOVE_MOB_EFFECT_S2C_ID);
        let (rm, _) = mc_protocol::packets::RemoveMobEffect::decode_body(&pkt.body).unwrap();
        assert_eq!(rm, mc_protocol::packets::RemoveMobEffect { entity_id: pig_id, effect_id: EFFECT_STRENGTH });
        let r = handle_effect_clear_post(&st, &body(r#","effect":"strength""#));
        assert_eq!(r.status, 200);
        assert_eq!(body_json(&r)["removed"].as_array().unwrap().len(), 0);
        assert!(rx.try_recv().is_err());
    }
}
