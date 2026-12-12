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
//!
//! P120：LOS 遮挡（池层 tick 内含直线门，见 `mc_world::mob::has_line_of_sight`；
//! 本文件选目标时也先 LOS 过滤再取最近，两处同口径 `MutableWorld::get`）；
//! 苦力怕引爆结算（Explode 0x24 广播复用 P110 工厂 + 半径衰减伤害复用上方
//! `apply_hostile_hit` 路径 + 弹坑经 `MutableWorld::set` 权威落盘 + BlockUpdate
//! 广播 + 被炸方块按现行掉落表）。
//! P125：骷髅开火意图（`outcome.shots`，池层已过 LOS/距离/冷却门）落子进箭池，
//! 同拍推进箭物理并结算命中（见 `drop_state::projectile`）；受伤包 source type
//! 分流 mob_attack（近战/爆炸）与 arrow（见 `apply_hostile_hit_with_source`）。

use super::DropState;
use mc_protocol::packets;
use mc_world::{
    creeper_explosion_damage, entity_eye_pos, has_line_of_sight, hostile_in_aggro, player_eye_pos,
    CreeperExplosion, HostileAttack, MobEntity, MutableWorld,
};
use tracing::debug;

/// 到目标的平方水平距离（选最近玩家用；与 `hostile_in_aggro` 同口径）。
fn flat_dist2(from: (f64, f64, f64), to: (f64, f64, f64)) -> f64 {
    let dx = to.0 - from.0;
    let dz = to.2 - from.2;
    dx * dx + dz * dz
}

impl DropState {
    /// P109 唯一 ticker 内的敌对战斗推进。返回本 tick 攻击意图数 + 引爆数
    /// + 箭命中数（P125；无箭时与旧口径逐字节一致，诊断/单测用）。
    /// `rest_for` 与被动生物同源（生产走
    /// `MutableWorld::drop_rest_y` 的闭包）；`world` 供 LOS 方块查询与
    /// 苦力怕弹坑的权威编辑（P120），仍只由全服 ticker 调用。
    pub(super) fn tick_hostile_combat<F>(&self, world: &MutableWorld, rest_for: F) -> usize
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
        // P120：选目标先距离（<16）再 LOS（实体眼→玩家眼直线无完全不透明
        // 方块，见 has_line_of_sight 口径）过滤后取最近；池层 tick 内对选中
        // 目标还有同口径的二次门（双保险，选中者必过第一道）。
        let outcome = {
            let mut mobs = self.mobs.lock().unwrap_or_else(|p| p.into_inner());
            mobs.tick_with_support_targets_and_los(
                rest_for,
                |m| {
                    players
                        .iter()
                        .filter(|(_, p)| hostile_in_aggro(m.pos, *p))
                        .filter(|(_, p)| {
                            has_line_of_sight(entity_eye_pos(m), player_eye_pos(*p), |x, y, z| {
                                world.get(x, y, z)
                            })
                        })
                        .min_by(|(_, a), (_, b)| {
                            flat_dist2(m.pos, *a).total_cmp(&flat_dist2(m.pos, *b))
                        })
                        .map(|(id, p)| (p.0, p.1, p.2, *id))
                },
                |x, y, z| world.get(x, y, z),
            )
        };

        // P129：本拍到期的生物效果向 known 视者补 RemoveMobEffect（0x4F）。
        if let Some(h) = hub.as_deref() {
            for expired in &outcome.effect_expired {
                crate::potion_effects::send_mob_effect_remove_to_viewers(
                    h,
                    self,
                    expired.mob_id,
                    expired.effect_id,
                );
            }
        }
        // P131：同拍浮力挪动的船经现行载具同步扇出（MoveVehicle 给骑乘者+
        // 视距内 known 视者）；普通生物 moved 仍走连接侧差集，本 helper 只认船。
        self.broadcast_boat_moves(&outcome.moved);
        for hit in &outcome.attacks {
            self.apply_hostile_hit(hit, hub.as_deref());
        }
        // P120：苦力怕引爆在本 ticker 内结算（广播/伤害/弹坑/掉落/落盘）。
        for boom in &outcome.explosions {
            self.apply_creeper_explosion(world, boom, &players, hub.as_deref());
        }
        // P125：骷髅开火意图落子（共享分配器）后同拍推进箭池并结算命中；
        // 无箭时两步都是空转（旧计数：近战+引爆逐字节不变）。
        for shot in &outcome.shots {
            self.spawn_arrow_shot(shot);
        }
        let arrow_hits = self.tick_arrows(world, &players, hub.as_deref());
        outcome.attacks.len() + outcome.explosions.len() + arrow_hits
    }

    /// 一次敌对命中：权威扣血 → SetHealth 真包 → HurtAnimation/DamageEvent 视距扇出。
    /// 客户端死亡由 Health 0 触发，复活走既有 C2S Client Command（P40/P62）。
    /// 近战/爆炸口径：source type=mob_attack、cause=direct=发起生物（见下 _with_source）。
    fn apply_hostile_hit(&self, hit: &HostileAttack, hub: Option<&crate::BroadcastHub>) {
        self.apply_hostile_hit_with_source(
            hit,
            hub,
            packets::DAMAGE_TYPE_MOB_ATTACK,
            Some(hit.mob_id),
            Some(hit.mob_id),
        );
    }

    /// 同上但 DamageEvent 来源可分流（P125 箭命中用）：source type 由调用方给
    /// （arrow=0，registry_19 首条目，见 play_combat 文件头；近战仍 28），
    /// cause=责任实体（骷髅）、direct=直接实体（箭本身），来源坐标取
    /// `hit.mob_pos` 字段——箭路径传箭尖位置、近战路径传生物脚点（既有口径）。
    /// protection 减伤仍按 `MobAttack` 类口径（`protection_applies` 三类之一，
    /// 箭伤吃保护，与近战同公式；0 级时 reduced==原伤害逐字节不变）。
    pub(super) fn apply_hostile_hit_with_source(
        &self,
        hit: &HostileAttack,
        hub: Option<&crate::BroadcastHub>,
        damage_type_id: i32,
        cause_id: Option<i32>,
        direct_id: Option<i32>,
    ) {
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
            damage_type_id,
            cause_id,
            direct_id,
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

    /// P120 一次苦力怕引爆结算（只在唯一 ticker 内被 `tick_hostile_combat` 调）：
    /// 1) 玩家半径伤害走既有 `apply_hostile_hit`（P113 protection 按 MobAttack
    ///    减伤 + SetHealth + HurtAnimation/DamageEvent(mob_attack, cause=苦力怕)）；
    /// 2) 其它生物同公式伤害（生物侧护甲本轮不做——P120 范围外）+ 受击反馈包，
    ///    致死者按死亡掉落表经池落子；
    /// 3) 弹坑：爆心球半径内非空气方块经 `MutableWorld::set` 变空气（redb 模式
    ///    自动进 journal、与玩家挖掘同一落盘路径；见 `apply_crater`），逐格
    ///    广播 BlockUpdate，被炸方块按现行 `drops_for_block` 掉落表入物品池；
    ///    P124 `mobGriefing=false` 时整步跳过（不毁方块、不生成弹坑掉落），
    ///    实体伤害/Explode/生物自身掉落照常；
    /// 4) 苦力怕自身按死亡掉落表入池（火药 + 经验球），本体已由池 tick 移出；
    /// 5) `Explode 0x24` 经 P110 工厂全服广播（布局不变：无破坏列表字段）。
    /// 伤害距离口径：脚点到脚点 3D 距离线性衰减（见 `creeper_explosion_damage`）。
    fn apply_creeper_explosion(
        &self,
        world: &MutableWorld,
        boom: &CreeperExplosion,
        players: &[(u64, (f64, f64, f64))],
        hub: Option<&crate::BroadcastHub>,
    ) {
        let center = (boom.pos.0, boom.pos.1 + 0.85, boom.pos.2);
        let mut dead_mobs: Vec<MobEntity> = Vec::new();

        // 玩家：复用单次命中的同一条结算链（逐人伤害量不同）。
        for (conn, ppos) in players {
            if !self.survival_state(*conn).is_some_and(|s| !s.is_dead()) {
                continue;
            }
            let dist = dist3(boom.pos, *ppos);
            let damage = creeper_explosion_damage(dist);
            if damage <= 0.0 {
                continue;
            }
            self.apply_hostile_hit(
                &HostileAttack {
                    mob_id: boom.mob_id,
                    target_key: *conn,
                    damage,
                    mob_pos: boom.pos,
                    yaw: mc_world::yaw_toward(*ppos, (boom.pos.0, boom.pos.2)) as f32,
                },
                hub,
            );
        }

        // 其它生物（苦力怕本体已移出池，不在快照内；名单外生物同公式）。
        for victim in self.mob_snapshots() {
            if victim.id == boom.mob_id {
                continue;
            }
            let damage = creeper_explosion_damage(dist3(boom.pos, victim.pos));
            if damage <= 0.0 {
                continue;
            }
            let Some(out) = self.apply_mob_damage(victim.id, damage) else {
                continue;
            };
            if let Some(h) = hub {
                broadcast_mob_explosion_hurt(h, &out.entity, boom);
            }
            if out.died {
                dead_mobs.push(out.entity);
            }
        }

        // 弹坑（权威方块编辑 + 同步广播 + 掉落），在死亡掉落落子之前做完，
        // 使掉落物的支撑高度按弹坑后地形重算。
        self.apply_crater(world, center, hub);

        // 死亡掉落：受害生物 + 苦力怕自身（快照死亡掉落表：火药等 + 经验）。
        for dead in &dead_mobs {
            self.spawn_mob_death_drops(world, dead);
        }
        self.spawn_mob_death_drops(world, &boom.entity);

        // Explode 0x24：复用 P110 广播工厂（包布局不改，radius=爆炸强度）。
        if let Some(h) = hub {
            if let Err(e) = crate::explode::broadcast_explode(
                h,
                center.0,
                center.1,
                center.2,
                mc_world::CREEPER_EXPLODE_RADIUS,
                crate::explode::DEFAULT_EXPLODE_SOUND,
            ) {
                debug!(
                    "creeper explode broadcast failed mob={} ({e:?})",
                    boom.mob_id
                );
            }
        }
        // 结构已变更（苦力怕/受害生物移出池）：沿既有生物表刷盘点落盘。
        self.persist_mobs();
        debug!(
            "creeper exploded mob={} at {:?} dead_mobs={}",
            boom.mob_id,
            boom.pos,
            dead_mobs.len()
        );
    }

    /// 生物死亡掉落入池（苦力怕爆炸路径专用；与玩家击杀口径一致：物品/经验
    /// 球走共享分配器 + 既有物品/经验球池，连接侧差集同步负责发包，本函数
    /// 不直发，因为 ticker 线程没有连接流）。
    pub(super) fn spawn_mob_death_drops(&self, world: &MutableWorld, dead: &MobEntity) {
        let (bx, bz, by) = (
            dead.pos.0.floor() as i32,
            dead.pos.2.floor() as i32,
            dead.pos.1.floor() as i32,
        );
        let rest = world.drop_rest_y(bx, bz, by) as f64;
        self.spawn_mob_death_drops_with_rest(dead, rest);
    }

    /// P120 弹坑：爆心球（方块中心距爆心 ≤ [`mc_world::CREEPER_CRATER_RADIUS`]）
    /// 内非空气方块经 `world.set` 销毁 → `BlockUpdate(air)` 按区块广播 +
    /// 区块缓存失效；被炸方块按现行掉落表 `drops_for_block` 入物品池。
    /// 口径选择（任务二选一）：**按现行掉落表掉落**（与手动挖掘同表）。
    /// 全部经现行服务端权威编辑路径（`MutableWorld` override + dirty，
    /// redb 模式自动记 journal old→new，与玩家编辑一致落盘），不另造
    /// 不落盘的地形改动。支撑被毁的作物/树叶由各自 ticker 的预期态检查
    /// 自行摘除（残留见模块头：不做连锁反应结算）。
    ///
    /// P124：本函数是全仓唯一的弹坑/爆炸毁方块结算入口（苦力怕为当前唯一
    /// 爆炸源；后台 `/api/effects/explode` 只发包不毁方块）。`mobGriefing`
    /// 关时守卫在此直接返回——不毁任何方块、不生成弹坑掉落、不发
    /// BlockUpdate，今后任何共用本入口的爆炸源一并受控。
    fn apply_crater(
        &self,
        world: &MutableWorld,
        center: (f64, f64, f64),
        hub: Option<&crate::BroadcastHub>,
    ) {
        if !self.world_time().mob_griefing() {
            debug!("creeper crater suppressed by mobGriefing=false at {center:?}");
            return;
        }
        let r = mc_world::CREEPER_CRATER_RADIUS;
        let ri = r.ceil() as i32;
        let (cx, cy, cz) = (
            center.0.floor() as i32,
            center.1.floor() as i32,
            center.2.floor() as i32,
        );
        let mut destroyed: Vec<((i32, i32, i32), u16)> = Vec::new();
        for bx in cx - ri..=cx + ri {
            for by in cy - ri..=cy + ri {
                for bz in cz - ri..=cz + ri {
                    let d = dist3(center, (bx as f64 + 0.5, by as f64 + 0.5, bz as f64 + 0.5));
                    if d > r {
                        continue;
                    }
                    let old = world.get(bx, by, bz);
                    if old == mc_world::AIR_BLOCK_ID {
                        continue;
                    }
                    world.set(bx, by, bz, mc_world::AIR_BLOCK_ID);
                    destroyed.push(((bx, by, bz), old));
                }
            }
        }
        if destroyed.is_empty() {
            return;
        }
        let cache = self.cache.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let mut chunks = std::collections::HashSet::new();
        for ((x, y, z), old) in &destroyed {
            // 被炸方块掉落：现行掉落表（与手挖同口径，含概率分支同种子）。
            for drop in mc_world::drops_for_block(*old, *x, *y, *z, self.seed) {
                let id = self.alloc_id();
                let mut items = self.items.lock().unwrap_or_else(|p| p.into_inner());
                if let Err(e) = items.spawn(
                    id,
                    drop.item_id,
                    drop.count,
                    *x as f64 + 0.5,
                    *y as f64 + 0.5,
                    *z as f64 + 0.5,
                    (*y + 1) as f64,
                ) {
                    debug!("crater block drop spawn failed id={id} ({e})");
                }
            }
            let chunk = mc_world::chunk_of_block(*x, *z);
            if chunks.insert(chunk) {
                if let Some(c) = &cache {
                    c.invalidate(chunk);
                }
            }
            if let Some(h) = hub {
                let mut body = Vec::new();
                packets::BlockUpdate {
                    x: *x,
                    y: *y,
                    z: *z,
                    block_id: mc_world::AIR_BLOCK_ID as i32,
                }
                .encode_body(&mut body);
                h.broadcast(u64::MAX, chunk, packets::PLAY_BLOCK_UPDATE_S2C_ID, &body);
            }
        }
        debug!("creeper crater destroyed {} blocks", destroyed.len());
    }
}

/// 脚点到脚点 3D 距离（爆炸伤害口径）。
fn dist3(a: (f64, f64, f64), b: (f64, f64, f64)) -> f64 {
    let dx = a.0 - b.0;
    let dy = a.1 - b.1;
    let dz = a.2 - b.2;
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// 生物被爆炸波及的受击反馈：HurtAnimation(朝向爆心） + DamageEvent
/// (mob_attack，cause/direct=苦力怕），按受害者区块视距扇出（except=0 全体）。
fn broadcast_mob_explosion_hurt(
    hub: &crate::BroadcastHub,
    victim: &MobEntity,
    boom: &CreeperExplosion,
) {
    let chunk = mc_world::chunk_of_block(victim.pos.0.floor() as i32, victim.pos.2.floor() as i32);
    let mut hurt = Vec::new();
    packets::HurtAnimation {
        entity_id: victim.id,
        yaw: mc_world::yaw_toward(victim.pos, (boom.pos.0, boom.pos.2)) as f32,
    }
    .encode_body(&mut hurt);
    let mut damage = Vec::new();
    packets::DamageEvent::from_entity(
        victim.id,
        packets::DAMAGE_TYPE_MOB_ATTACK,
        Some(boom.mob_id),
        Some(boom.mob_id),
        Some(boom.pos),
    )
    .encode_body(&mut damage);
    hub.broadcast(0, chunk, packets::PLAY_HURT_ANIMATION_S2C_ID, &hurt);
    hub.broadcast(0, chunk, packets::PLAY_DAMAGE_EVENT_S2C_ID, &damage);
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
        let world = MutableWorld::new(777);

        let hits = state.tick_hostile_combat(&world, |_, _, _| 65.0);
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
        let hits = state.tick_hostile_combat(&world, |_, _, _| 65.0);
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
        let world = MutableWorld::new(777);
        assert_eq!(state.tick_hostile_combat(&world, |_, _, _| 65.0), 1);
        let hp = state.survival_state(43).unwrap().health;
        assert!(
            (hp - 18.32).abs() < 1e-4,
            "protection IV must reduce 2.0 to 1.68, hp={hp}"
        );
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

    /// P120 确定性测试世界：清出基底地形，y=64 平整石板地板（脚点 65）。
    fn cleared_world() -> MutableWorld {
        let w = MutableWorld::new(777);
        floor_world(&w);
        w
    }

    fn floor_world(w: &MutableWorld) {
        for x in -4..=12 {
            for y in 63..=70 {
                for z in -4..=8 {
                    w.set(x, y, z, mc_world::AIR_BLOCK_ID);
                }
            }
            for z in -4..=8 {
                w.set(x, 64, z, mc_world::STONE_BLOCK_ID);
            }
        }
    }

    fn pool_has_item(state: &DropState, item_name: &str) -> bool {
        let want = mc_registry::item_id(item_name).unwrap() as i32;
        let ids = state.items.lock().unwrap().ids();
        ids.iter().any(|id| {
            state
                .items
                .lock()
                .unwrap()
                .get(*id)
                .is_some_and(|e| e.item_id == want)
        })
    }

    /// P120 LOS（网络层）：墙后玩家不被仇恨/不受伤；拆墙后恢复追击并命中。
    #[test]
    fn hostile_behind_wall_does_not_aggro_until_wall_removed() {
        let state = ds();
        let hub = Arc::new(crate::BroadcastHub::new());
        state.set_hub(Arc::clone(&hub));
        let (tx, _rx) = unbounded();
        hub.register(42, tx, 2, (6.5, 65.0, 0.5));
        state.lock_surv().insert(42, SurvivalState::full());
        let world = cleared_world();
        // 长墙（z 全幅）挡住全部眼线。
        for z in -4..=8 {
            for y in [65, 66] {
                world.set(3, y, z, mc_world::STONE_BLOCK_ID);
            }
        }
        let zombie = spec_by_name("zombie").unwrap().entity_type_id;
        state
            .mobs
            .lock()
            .unwrap()
            .spawn(4000, zombie, (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        state.set_hostile_combat_enabled(true);
        for _ in 0..30 {
            assert_eq!(
                state.tick_hostile_combat(&world, |_, _, _| 65.0),
                0,
                "walled-off: no hits"
            );
        }
        assert_eq!(state.survival_state(42).unwrap().health, 20.0);
        // 拆墙 → 恢复仇恨追击直至接触命中。
        for z in -4..=8 {
            for y in [65, 66] {
                world.set(3, y, z, mc_world::AIR_BLOCK_ID);
            }
        }
        let mut hit = false;
        for _ in 0..300 {
            if state.tick_hostile_combat(&world, |_, _, _| 65.0) > 0 {
                hit = true;
                break;
            }
        }
        assert!(hit, "clear LOS must re-aggro and land a hit");
        assert_eq!(state.survival_state(42).unwrap().health, 18.0);
    }

    /// P120 全链路：苦力怕追近 → 点火 → 引爆（玩家衰减伤 + Explode 0x24 +
    /// 弹坑 BlockUpdate/方块掉落 + 自身火药掉落 + 波及猪致死掉落）。
    #[test]
    fn creeper_chases_ignites_and_explodes_with_crater_and_drops() {
        let state = ds();
        let hub = Arc::new(crate::BroadcastHub::new());
        state.set_hub(Arc::clone(&hub));
        let (tx, rx) = unbounded();
        hub.register(44, tx, 2, (5.5, 65.0, 0.5));
        state.lock_surv().insert(44, SurvivalState::full());
        let world = cleared_world();
        let creeper = spec_by_name("creeper").unwrap().entity_type_id;
        let pig = spec_by_name("pig").unwrap().entity_type_id;
        state
            .mobs
            .lock()
            .unwrap()
            .spawn(3000, creeper, (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        state
            .mobs
            .lock()
            .unwrap()
            .spawn(3001, pig, (1.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        state.set_hostile_combat_enabled(true);

        let mut saw_fusing = false;
        let mut exploded = false;
        for _ in 0..200 {
            let n = state.tick_hostile_combat(&world, |_, _, _| 65.0);
            if state.mob_get(3000).is_some_and(|m| m.is_fusing()) {
                saw_fusing = true;
            }
            if n > 0 {
                exploded = true;
                break;
            }
        }
        assert!(saw_fusing, "approach must ignite the fuse");
        assert!(exploded, "fuse must complete and explode");
        assert!(
            state.mob_get(3000).is_none(),
            "exploded creeper leaves no entity"
        );
        // 玩家在爆心约 3 格（衰减公式中心 24 → 半径 6，3 格 ≈ 12 伤）。
        let hp = state.survival_state(44).unwrap().health;
        assert!(
            (hp - 8.0).abs() < 0.6,
            "falloff damage at ~3 blocks, hp={hp}"
        );

        let frames: Vec<_> = rx.try_iter().collect();
        // Explode 0x24 真包（P110 工厂布局：可解码 + 半径 3）。
        let boom = frames
            .iter()
            .find(|f| f.id == packets::PLAY_EXPLODE_S2C_ID)
            .expect("Explode 0x24 must be broadcast");
        let (ex, _) = packets::Explode::decode_body(&boom.body).unwrap();
        assert_eq!(ex.radius, mc_world::CREEPER_EXPLODE_RADIUS);
        // 玩家 DamageEvent（mob_attack，cause=苦力怕 id+1）。
        assert!(
            frames.iter().any(|f| {
                f.id == packets::PLAY_DAMAGE_EVENT_S2C_ID
                    && packets::DamageEvent::decode_body(&f.body)
                        .is_ok_and(|(d, _)| d.entity_id == 1 && d.source_cause_id == 3001)
            }),
            "player DamageEvent from creeper must be queued"
        );
        // 弹坑：爆心正下方地板格被毁且 BlockUpdate(air) 已广播该格。
        assert_eq!(
            world.get(2, 64, 0),
            mc_world::AIR_BLOCK_ID,
            "crater destroys floor"
        );
        assert!(
            frames.iter().any(|f| {
                f.id == packets::PLAY_BLOCK_UPDATE_S2C_ID
                    && packets::BlockUpdate::decode_body(&f.body)
                        .is_ok_and(|(b, _)| b.x == 2 && b.y == 64 && b.z == 0 && b.block_id == 0)
            }),
            "crater BlockUpdate must be broadcast"
        );
        // 波及的猪致死：池移除 + 猪肉入掉落池；苦力怕火药 + 被炸石头(圆石）入池。
        assert!(state.mob_get(3001).is_none(), "pig caught in blast dies");
        assert!(
            pool_has_item(&state, "minecraft:gunpowder"),
            "creeper drops gunpowder"
        );
        assert!(
            pool_has_item(&state, "minecraft:porkchop"),
            "blasted pig drops porkchop"
        );
        assert!(
            pool_has_item(&state, "minecraft:cobblestone"),
            "crater blocks drop per table"
        );
    }

    /// P120 泄压（网络层）：点火后玩家离开点火距离 → 引信取消、不再引爆。
    #[test]
    fn creeper_fuse_defuses_when_player_leaves_in_ticker() {
        let state = ds();
        let hub = Arc::new(crate::BroadcastHub::new());
        state.set_hub(Arc::clone(&hub));
        let (tx, _rx) = unbounded();
        hub.register(45, tx, 2, (2.5, 65.0, 0.5));
        state.lock_surv().insert(45, SurvivalState::full());
        let world = cleared_world();
        let creeper = spec_by_name("creeper").unwrap().entity_type_id;
        state
            .mobs
            .lock()
            .unwrap()
            .spawn(5000, creeper, (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        state.set_hostile_combat_enabled(true);
        state.tick_hostile_combat(&world, |_, _, _| 65.0);
        assert!(
            state.mob_get(5000).is_some_and(|m| m.is_fusing()),
            "ignites at 2 blocks"
        );
        // 玩家退到 10 格外（仍在仇恨半径内、远离点火距离）→ 泄压恢复追击。
        hub.update_pos(45, (10.5, 65.0, 0.5));
        state.tick_hostile_combat(&world, |_, _, _| 65.0);
        assert!(
            !state.mob_get(5000).unwrap().is_fusing(),
            "leaving fuse range defuses in the ticker"
        );
        for _ in 0..2 * mc_world::CREEPER_FUSE_TICKS {
            assert_eq!(state.tick_hostile_combat(&world, |_, _, _| 65.0), 0);
        }
        assert!(
            state.mob_get(5000).is_some(),
            "defused creeper stays alive and keeps chasing"
        );
        assert_eq!(state.survival_state(45).unwrap().health, 20.0);
    }

    /// P120 弹坑落盘：redb 模式下弹坑经 `MutableWorld::set` 进 journal，
    /// flush 后重开世界仍为已被炸毁的空气（与玩家编辑同一落盘路径）。
    #[test]
    fn creeper_crater_persists_through_world_store_journal() {
        let dir = std::env::temp_dir().join(format!("mc-p120-crater-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Arc::new(mc_world::store::WorldStore::open(&dir, 777).unwrap());
        let world = MutableWorld::with_store(777, Arc::clone(&store)).unwrap();
        floor_world(&world);
        let state = ds();
        let hub = Arc::new(crate::BroadcastHub::new());
        state.set_hub(Arc::clone(&hub));
        let (tx, _rx) = unbounded();
        hub.register(46, tx, 2, (2.5, 65.0, 0.5));
        state.lock_surv().insert(46, SurvivalState::full());
        let creeper = spec_by_name("creeper").unwrap().entity_type_id;
        state
            .mobs
            .lock()
            .unwrap()
            .spawn(6000, creeper, (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        state.set_hostile_combat_enabled(true);
        for _ in 0..80 {
            state.tick_hostile_combat(&world, |_, _, _| 65.0);
            if state.mob_get(6000).is_none() {
                break;
            }
        }
        assert!(state.mob_get(6000).is_none(), "creeper exploded");
        assert_eq!(world.get(0, 64, 0), mc_world::AIR_BLOCK_ID);
        let flushed = world.flush_to_store(99).unwrap();
        assert!(flushed > 0, "crater edits must be journaled");
        drop(world);
        drop(store);
        let reopened_store = Arc::new(mc_world::store::WorldStore::open(&dir, 777).unwrap());
        let reopened = MutableWorld::with_store(777, reopened_store).unwrap();
        assert_eq!(
            reopened.get(0, 64, 0),
            mc_world::AIR_BLOCK_ID,
            "crater block must persist after reopen"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// P125 全链路：骷髅在 LOS 通畅 6 格处首 tick 开火 → 箭命中玩家 →
    /// Protection IV 减伤后 4.0×(1-16%)=3.36，hp=16.64；DamageEvent 为
    /// arrow 型（cause=骷髅、direct=箭实体）；命中后箭池回收为空。
    #[test]
    fn skeleton_arrow_hits_player_with_protection_reduction() {
        let state = ds();
        let hub = Arc::new(crate::BroadcastHub::new());
        state.set_hub(Arc::clone(&hub));
        let (tx, rx) = unbounded();
        hub.register(47, tx, 2, (6.5, 65.0, 0.5));
        state.lock_surv().insert(47, SurvivalState::full());
        state.load_inventory(47, "ArrowTarget");
        let chest = mc_registry::item_id("minecraft:iron_chestplate").unwrap() as i32;
        state.with_inventory(47, |inv| {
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
        let world = cleared_world();
        let skeleton = spec_by_name("skeleton").unwrap().entity_type_id;
        state
            .mobs
            .lock()
            .unwrap()
            .spawn(7000, skeleton, (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        state.set_hostile_combat_enabled(true);

        let mut hit = false;
        for _ in 0..60 {
            state.tick_hostile_combat(&world, |_, _, _| 65.0);
            if state.survival_state(47).unwrap().health < 20.0 {
                hit = true;
                break;
            }
        }
        assert!(hit, "skeleton arrow must hit the player in range with LOS");
        assert_eq!(mc_world::ARROW_DAMAGE, 4.0);
        let hp = state.survival_state(47).unwrap().health;
        assert!(
            (hp - 16.64).abs() < 1e-4,
            "Protection IV must reduce arrow 4.0 to 3.36 (hp={hp})"
        );
        assert!(
            state.arrow_snapshots().is_empty(),
            "hitting arrow must be recycled, pool empty"
        );
        let frames: Vec<_> = rx.try_iter().collect();
        let dmg = frames
            .iter()
            .find(|f| {
                f.id == packets::PLAY_DAMAGE_EVENT_S2C_ID
                    && packets::DamageEvent::decode_body(&f.body)
                        .is_ok_and(|(d, _)| d.entity_id == 1)
            })
            .expect("player arrow DamageEvent must be queued");
        let (ev, _) = packets::DamageEvent::decode_body(&dmg.body).unwrap();
        assert_eq!(ev.source_type_id, packets::DAMAGE_TYPE_ARROW);
        assert_eq!(ev.source_cause_id, 7001, "cause = skeleton id + 1");
        assert_ne!(ev.source_direct_id, 7001, "direct must be the arrow, not the skeleton");
        assert!(ev.source_direct_id > 1, "direct = arrow id + 1");
        assert!(frames
            .iter()
            .any(|f| f.id == packets::PLAY_HURT_ANIMATION_S2C_ID));
        assert!(frames
            .iter()
            .any(|f| f.id == packets::PLAY_SET_HEALTH_S2C_ID));
    }

    /// P125：墙后骷髅不射（LOS 不通脱战口径，与 P120 僵尸墙测同构）：
    /// 多拍后玩家满血、箭池为空、tick 无任何命中计数。
    #[test]
    fn skeleton_behind_wall_does_not_shoot_any_arrow() {
        let state = ds();
        let hub = Arc::new(crate::BroadcastHub::new());
        state.set_hub(Arc::clone(&hub));
        let (tx, _rx) = unbounded();
        hub.register(48, tx, 2, (6.5, 65.0, 0.5));
        state.lock_surv().insert(48, SurvivalState::full());
        let world = cleared_world();
        for z in -4..=8 {
            for y in [65, 66] {
                world.set(3, y, z, mc_world::STONE_BLOCK_ID);
            }
        }
        let skeleton = spec_by_name("skeleton").unwrap().entity_type_id;
        state
            .mobs
            .lock()
            .unwrap()
            .spawn(8000, skeleton, (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        state.set_hostile_combat_enabled(true);
        for _ in 0..45 {
            assert_eq!(
                state.tick_hostile_combat(&world, |_, _, _| 65.0),
                0,
                "walled-off skeleton: no melee, no arrow hit"
            );
            assert!(
                state.arrow_snapshots().is_empty(),
                "walled-off skeleton must never spawn an arrow"
            );
        }
        assert_eq!(state.survival_state(48).unwrap().health, 20.0);
    }

    /// P124：`mobGriefing=false` 时苦力怕照常引爆（玩家/生物实体伤害 +
    /// Explode 0x24 + 生物自身掉落），但弹坑整步跳过：地板完好、无
    /// BlockUpdate、无弹坑方块掉落（tick 驱动，无 sleep）。
    #[test]
    fn creeper_explosion_with_mob_griefing_off_harms_entities_without_crater() {
        let state = ds();
        // 与生产同构：gamerules 随 world_time 共享 Arc，ticker 经此读取。
        let time = Arc::new(mc_world::world_time::WorldTimeState::default());
        assert_eq!(
            time.set_gamerule(mc_world::gamerules::RULE_MOB_GRIEFING, false, None).unwrap(),
            Some(false)
        );
        state.set_world_time(Arc::clone(&time));
        let hub = Arc::new(crate::BroadcastHub::new());
        state.set_hub(Arc::clone(&hub));
        let (tx, rx) = unbounded();
        hub.register(47, tx, 2, (5.5, 65.0, 0.5));
        state.lock_surv().insert(47, SurvivalState::full());
        let world = cleared_world();
        let creeper = spec_by_name("creeper").unwrap().entity_type_id;
        let pig = spec_by_name("pig").unwrap().entity_type_id;
        state
            .mobs
            .lock()
            .unwrap()
            .spawn(7000, creeper, (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        state
            .mobs
            .lock()
            .unwrap()
            .spawn(7001, pig, (1.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        state.set_hostile_combat_enabled(true);

        let mut exploded = false;
        for _ in 0..200 {
            if state.tick_hostile_combat(&world, |_, _, _| 65.0) > 0 {
                exploded = true;
                break;
            }
        }
        assert!(exploded, "fuse must still complete with mobGriefing off");
        assert!(state.mob_get(7000).is_none(), "creeper still explodes/dies");
        // 实体伤害不变：玩家在爆心约 3 格衰减伤、波及猪仍致死掉落。
        let hp = state.survival_state(47).unwrap().health;
        assert!((hp - 8.0).abs() < 0.6, "entity damage must be unchanged, hp={hp}");
        assert!(state.mob_get(7001).is_none(), "pig dies from entity damage");
        assert!(pool_has_item(&state, "minecraft:porkchop"), "mob death drop stays");
        assert!(pool_has_item(&state, "minecraft:gunpowder"), "creeper own drop stays");

        let frames: Vec<_> = rx.try_iter().collect();
        // Explode 包照常广播。
        assert!(
            frames.iter().any(|f| f.id == packets::PLAY_EXPLODE_S2C_ID),
            "Explode 0x24 must still broadcast"
        );
        // 方块零破坏：爆心正下方及整层地板完好，无 BlockUpdate，无弹坑掉落。
        assert_eq!(world.get(2, 64, 0), mc_world::STONE_BLOCK_ID, "floor must stay intact");
        assert_eq!(world.get(0, 64, 0), mc_world::STONE_BLOCK_ID, "floor must stay intact");
        assert!(
            !frames.iter().any(|f| f.id == packets::PLAY_BLOCK_UPDATE_S2C_ID),
            "no crater BlockUpdate under mobGriefing=false"
        );
        assert!(
            !pool_has_item(&state, "minecraft:cobblestone"),
            "no crater block drops under mobGriefing=false"
        );
    }

    /// P129：生物效果到期（在 mob tick 内摘除）后，known 视者收到
    /// RemoveMobEffect(entity=生物 id)；到期前不发、到期后不重发。
    #[test]
    fn p129_mob_effect_expiry_notifies_known_viewer_remove() {
        use mc_world::potion_effects::{EFFECT_FLAGS_POTION, EFFECT_SPEED};
        let state = ds();
        let hub = Arc::new(crate::BroadcastHub::new());
        state.set_hub(Arc::clone(&hub));
        let (tx, rx) = unbounded();
        hub.register(49, tx, 2, (0.5, 65.0, 0.5));
        let pig = spec_by_name("pig").unwrap().entity_type_id;
        state
            .mobs
            .lock()
            .unwrap()
            .spawn(9000, pig, (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        state.mob_mark_known(49, 9000);
        state
            .apply_mob_entity_effect(9000, EFFECT_SPEED, 0, 3, EFFECT_FLAGS_POTION)
            .unwrap();
        let world = MutableWorld::new(777);
        // 2 tick 未到期：队列无 RemoveMobEffect。
        for _ in 0..2 {
            state.tick_hostile_combat(&world, |_, _, _| 65.0);
        }
        assert_eq!(state.mob_entity_effects(9000).len(), 1);
        let _ = rx.try_iter().collect::<Vec<_>>();
        // 第 3 tick 到期摘除 + 通知。
        state.tick_hostile_combat(&world, |_, _, _| 65.0);
        assert!(state.mob_entity_effects(9000).is_empty(), "expired at tick 3");
        let frames: Vec<_> = rx.try_iter().collect();
        let rm = frames
            .iter()
            .find(|f| f.id == packets::PLAY_REMOVE_MOB_EFFECT_S2C_ID)
            .expect("expiry must queue RemoveMobEffect");
        let (v, _) = packets::RemoveMobEffect::decode_body(&rm.body).unwrap();
        assert_eq!(v, packets::RemoveMobEffect { entity_id: 9000, effect_id: EFFECT_SPEED });
    }
}
