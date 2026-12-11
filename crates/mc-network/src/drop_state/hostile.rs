//! drop_state/hostile: P109 敌对 AI tick 与玩家受伤结算（只兼容 26.3/777）。
//!
//! 权威物理只在全服唯一 ticker（`super::tick::physics_tick`）推进：本模块的
//! `tick_hostile_combat` 与物品/经验球/生物游走同一 50ms 节拍，连接侧绝不 tick
//!（P18.1 R1）。玩家位置来自 `BroadcastHub` 的移动快照（连接侧每次移动包后
//! `update_pos`），死亡玩家被过滤，不攻击尸体（P62 尸体等重生按钮）。
//!
//! 纯逻辑（仇恨半径/追击方向/接触冷却/击退衰减）在 `mc_world::mob`；本文件只做
//! 网络接入：把玩家快照喂给 `tick_with_support_and_targets`，再把攻击意图落到
//! `SurvivalState::hurt` + `SetHealth 0x6A` 真包 + hub 视距扇出
//! `HurtAnimation 0x2B` / `DamageEvent 0x19`（双源见 `play_combat` 文件头）。
//! 玩家死亡沿用 P40/P62 的 SetHealth 0 → 死亡界面 → C2S Respawn 流程，不重做。

use super::DropState;
use mc_protocol::packets;
use mc_world::{hostile_in_aggro, HostileAttack};
use tracing::debug;

/// 到目标的平方水平距离（选最近玩家用；与 `hostile_in_aggro` 同口径）。
fn flat_dist2(from: (f64, f64, f64), to: (f64, f64, f64)) -> f64 {
    let dx = to.0 - from.0;
    let dz = to.2 - from.2;
    dx * dx + dz * dz
}

impl DropState {
    /// P109 唯一 ticker 内的敌对战斗推进。返回本 tick 实际造成的攻击数（诊断/单测）。
    /// `rest_for` 与被动生物同源（生产走 `MutableWorld::drop_rest_y` 的闭包）。
    pub(super) fn tick_hostile_combat<F>(&self, rest_for: F) -> usize
    where
        F: FnMut(f64, f64, f64) -> f64,
    {
        // 玩家位置快照：hub 可能未注入（旧单测入口）→ 没有目标，敌对退化为游走。
        let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let players: Vec<(u64, (f64, f64, f64))> = match &hub {
            Some(h) => h
                .snapshot()
                .into_iter()
                .filter(|e| self.survival_state(e.conn_id).is_some_and(|s| !s.is_dead()))
                .map(|e| (e.conn_id, e.pos))
                .collect(),
            None => Vec::new(),
        };

        // 纯逻辑 tick：池层只拿"最近仇恨目标坐标 + 不透明键(conn_id)"，
        // 距离/冷却/yaw 判定全在 mc_world::mob（同输入必得同结果，单测 pin）。
        let (_moved, attacks) = {
            let mut mobs = self.mobs.lock().unwrap_or_else(|p| p.into_inner());
            mobs.tick_with_support_and_targets(rest_for, |m| {
                players
                    .iter()
                    .filter(|(_, p)| hostile_in_aggro(m.pos, *p))
                    .min_by(|(_, a), (_, b)| {
                        flat_dist2(m.pos, *a).total_cmp(&flat_dist2(m.pos, *b))
                    })
                    .map(|(id, p)| (p.0, p.1, p.2, *id))
            })
        };

        for hit in &attacks {
            self.apply_hostile_hit(hit, hub.as_deref());
        }
        attacks.len()
    }

    /// 一次敌对命中：权威扣血 → SetHealth 真包 → HurtAnimation/DamageEvent 视距扇出。
    /// 客户端死亡由 Health 0 触发，复活走既有 C2S Client Command（P40/P62）。
    fn apply_hostile_hit(&self, hit: &HostileAttack, hub: Option<&crate::BroadcastHub>) {
        // P113：装备保护减伤（MobAttack 吃保护）；0 级时 reduced==原伤害，
        // 与旧 `hurt(hit.damage)` 逐行为一致。锁序：先 inventory(只读保护)
        // 后 survival(apply_survival 内 survival→inventory)，不嵌套持锁。
        let protection = self.equipped_protection_level(hit.target_key);
        let damage = mc_world::enchanting::reduced_damage(
            hit.damage,
            protection,
            mc_world::enchanting::DamageKind::MobAttack,
        );
        let Some((state, _)) = self.apply_survival(hit.target_key, |s| {
            s.hurt(damage);
        }) else {
            return; // 连接已卸载：安全忽略，不发包
        };
        // SetHealth 是所有受伤路径共用的真包（P40 饥饿/P94 药水同款）。
        self.unicast_health(hit.target_key, &state);

        let Some(hub) = hub else { return };
        // 视距以受击玩家为准（含本人）：hub.broadcast 排除 except，故先 unicast 本人。
        let player_pos = hub
            .conn_pos(hit.target_key)
            .map(|(p, _)| p)
            .unwrap_or(hit.mob_pos);
        let chunk =
            mc_world::chunk_of_block(player_pos.0.floor() as i32, player_pos.2.floor() as i32);

        let mut hurt = Vec::new();
        packets::HurtAnimation {
            entity_id: super::state::PLAYER_ENTITY_ID,
            yaw: hit.yaw,
        }
        .encode_body(&mut hurt);
        let mut damage = Vec::new();
        packets::DamageEvent::from_entity(
            super::state::PLAYER_ENTITY_ID,
            packets::DAMAGE_TYPE_MOB_ATTACK,
            Some(hit.mob_id),
            Some(hit.mob_id),
            Some(hit.mob_pos),
        )
        .encode_body(&mut damage);

        hub.unicast(
            hit.target_key,
            packets::PLAY_HURT_ANIMATION_S2C_ID,
            hurt.clone(),
        );
        hub.unicast(
            hit.target_key,
            packets::PLAY_DAMAGE_EVENT_S2C_ID,
            damage.clone(),
        );
        hub.broadcast(
            hit.target_key,
            chunk,
            packets::PLAY_HURT_ANIMATION_S2C_ID,
            &hurt,
        );
        hub.broadcast(
            hit.target_key,
            chunk,
            packets::PLAY_DAMAGE_EVENT_S2C_ID,
            &damage,
        );
        debug!(
            "hostile hit mob={} player_conn={} yaw={:.1} hp={}",
            hit.mob_id, hit.target_key, hit.yaw, state.health
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DropState;
    use crossbeam_channel::unbounded;
    use mc_world::{spec_by_name, SurvivalState};
    use std::sync::Arc;

    fn ds() -> Arc<DropState> {
        Arc::new(DropState::new(
            std::env::temp_dir().join(format!("mc-p109-hostile-ut-{}", std::process::id())),
            777,
        ))
    }

    /// 无 socket 的纯服务端验证：hub 队列可观测发包，权威 health 同步下降，
    /// 连续命中按 1s 冷却节流（冷却逻辑在 mc-world::mob 单测也单独 pin）。
    #[test]
    fn hostile_hit_lowers_health_and_queues_real_feedback_packets() {
        let state = ds();
        let hub = Arc::new(crate::BroadcastHub::new());
        state.set_hub(Arc::clone(&hub));
        let (tx, rx) = unbounded();
        hub.register(42, tx, 2, (0.5, 65.0, 0.5));
        state.lock_surv().insert(42, SurvivalState::full());

        let zombie = spec_by_name("zombie").unwrap().entity_type_id;
        state
            .mobs
            .lock()
            .unwrap()
            .spawn(1000, zombie, (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        state.set_hostile_combat_enabled(true);

        let hits = state.tick_hostile_combat(|_, _, _| 65.0);
        assert_eq!(hits, 1, "contact must produce exactly one hit per cooldown");
        assert_eq!(state.survival_state(42).unwrap().health, 18.0);
        let frames: Vec<_> = rx.try_iter().collect();
        assert!(
            frames
                .iter()
                .any(|f| f.id == packets::PLAY_SET_HEALTH_S2C_ID),
            "SetHealth 0x6A must be queued"
        );
        assert!(frames
            .iter()
            .any(|f| f.id == packets::PLAY_HURT_ANIMATION_S2C_ID));
        assert!(frames
            .iter()
            .any(|f| f.id == packets::PLAY_DAMAGE_EVENT_S2C_ID));
        let dmg = frames
            .iter()
            .find(|f| f.id == packets::PLAY_DAMAGE_EVENT_S2C_ID)
            .unwrap();
        let (ev, _) = packets::DamageEvent::decode_body(&dmg.body).unwrap();
        assert_eq!(ev.source_type_id, packets::DAMAGE_TYPE_MOB_ATTACK);
        assert_eq!(ev.source_cause_id, 1001, "mob entity id + 1");

        // 冷却窗口内不再扣血/不再发包。
        let hits = state.tick_hostile_combat(|_, _, _| 65.0);
        assert_eq!(hits, 0);
        assert_eq!(state.survival_state(42).unwrap().health, 18.0);
    }

    /// P113：装备 Protection IV 时敌对命中按 -16% 减伤（2.0 → 1.68）。
    #[test]
    fn hostile_hit_respects_equipped_protection() {
        let state = ds();
        let hub = Arc::new(crate::BroadcastHub::new());
        state.set_hub(Arc::clone(&hub));
        let (tx, _rx) = unbounded();
        hub.register(43, tx, 2, (0.5, 65.0, 0.5));
        state.load_inventory(43, "ProtFighter");
        let chest = mc_registry::item_id("minecraft:iron_chestplate").unwrap() as i32;
        state.with_inventory(43, |inv| {
            let mut st = mc_world::StackWithComponents {
                item_id: chest,
                count: 1,
                potion: None,
                components: Vec::new(),
                removed: Vec::new(),
            };
            mc_world::enchanting::write_enchantment(
                &mut st,
                mc_world::enchanting::PROTECTION_HOLDER,
                4,
            );
            inv.set_slot_with_components(6, Some(st));
        });
        let zombie = spec_by_name("zombie").unwrap().entity_type_id;
        state
            .mobs
            .lock()
            .unwrap()
            .spawn(2000, zombie, (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        state.set_hostile_combat_enabled(true);
        assert_eq!(state.tick_hostile_combat(|_, _, _| 65.0), 1);
        let hp = state.survival_state(43).unwrap().health;
        assert!((hp - 18.32).abs() < 1e-4, "protection IV must reduce 2.0 to 1.68, hp={hp}");
    }

    #[test]
    fn hostile_combat_off_keeps_p102_wander_and_never_attacks() {
        let state = ds();
        let hub = Arc::new(crate::BroadcastHub::new());
        state.set_hub(Arc::clone(&hub));
        let (tx, _rx) = unbounded();
        hub.register(42, tx, 2, (0.5, 65.0, 0.5));
        state.lock_surv().insert(42, SurvivalState::full());
        let zombie = spec_by_name("zombie").unwrap().entity_type_id;
        state
            .mobs
            .lock()
            .unwrap()
            .spawn(1000, zombie, (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        // 关开关：ticker 走 P102 的 tick_with_support，目标被忽略，玩家满血。
        assert!(!state.hostile_combat_enabled());
        let mut mobs = state.mobs.lock().unwrap();
        mobs.tick_with_support(|_, _, _| 65.0);
        drop(mobs);
        assert_eq!(state.survival_state(42).unwrap().health, 20.0);
    }
}
