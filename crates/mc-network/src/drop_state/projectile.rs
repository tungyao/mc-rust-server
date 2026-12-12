//! drop_state/projectile: P125 箭池的 net 侧接入（只兼容 26.3/777）。
//!
//! 职责边界：池本体在 `mc_world::projectile`（物理/碰撞纯逻辑）；本文件只管
//! 共享分配器落子、唯一 ticker 内的箭 tick 与命中结算（玩家走既有受伤路径、
//! 生物走既有扣血/掉落路径）、独立 known/已同步状态。发包在
//! `crate::projectile_sync`（连接侧差集）；**不落盘**（重启即消失，已在
//! `mc_world::projectile` 模块头写明）。
//!
//! 推进只发生在全服唯一 ticker 的 `tick_hostile_combat` 内（骷髅开火意图
//! 落子 + 箭物理同一拍），连接侧绝不推进箭时间（P18.1 R1）。

use super::DropState;
use crate::broadcast::BroadcastHub;
use mc_protocol::packets;
use mc_world::projectile::{ArrowEntity, ProjectileOwner};
use mc_world::{ArrowMobHit, ArrowPlayerHit, HostileAttack, MutableWorld, SkeletonShot};
use std::collections::{HashMap, HashSet};
use tracing::debug;

/// per-conn 上次已发给该客户端的箭状态（位置/朝向差量补 0x23）。
/// 箭无元数据字段（不发 SetEntityData），故只有位置类状态。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArrowSyncedState {
    pub pos: (f64, f64, f64),
    pub yaw: f32,
    pub pitch: f32,
}

impl ArrowSyncedState {
    pub fn from_arrow(arrow: &ArrowEntity) -> Self {
        Self {
            pos: arrow.pos,
            yaw: arrow.yaw,
            pitch: arrow.pitch,
        }
    }
}

impl DropState {
    /// 箭快照（连接侧差集/诊断用，绝不推进物理）。
    pub(crate) fn arrow_snapshots(&self) -> Vec<ArrowEntity> {
        self.arrows
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .snapshots()
    }

    pub(crate) fn arrow_get(&self, id: i32) -> Option<ArrowEntity> {
        self.arrows
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(id)
            .cloned()
    }

    /// 一次骷髅开火落子（只由唯一 ticker 在开火意图出现时调用）：分配全局
    /// entity_id（与物品/生物共用分配器，永不冲突）并写入箭池。箭不落盘：
    /// 这里没有任何 persist 调用，重启后池为空、半途箭直接消失。
    pub(super) fn spawn_arrow_shot(&self, shot: &SkeletonShot) -> Option<ArrowEntity> {
        let id = self.alloc_id();
        let mut arrows = self.arrows.lock().unwrap_or_else(|p| p.into_inner());
        if let Err(e) = arrows.spawn(
            id,
            shot.origin,
            shot.velocity,
            Some(ProjectileOwner::Mob(shot.owner_id)),
        ) {
            debug!("arrow spawn failed id={id} ({e})");
            return None;
        }
        arrows.get(id).cloned()
    }

    /// 一次玩家开火落子（P128，只由连接侧松开结算在验核通过后调用）：
    /// 分配全局 entity_id（与物品/生物共用分配器，永不冲突）并以本箭伤害
    /// 写入箭池。落子只入池、不推进物理——箭的位移/命中只由全服唯一
    /// ticker 的 `tick_arrows` 推进（敌对路径在 `tick_hostile_combat` 内，
    /// 非敌对时由 `tick_player_arrows` 同拍补推进，见 tick.rs）。箭不落盘，
    /// 与骷髅箭同口径。返回落子快照（校验失败则 None：箭已在结算入口
    /// 扣过的不在这里复核，见 `login_route::bow` 的顺序说明）。
    pub(crate) fn spawn_player_arrow(&self, shot: &mc_world::PlayerBowShot) -> Option<ArrowEntity> {
        let id = self.alloc_id();
        let mut arrows = self.arrows.lock().unwrap_or_else(|p| p.into_inner());
        if let Err(e) = arrows.spawn_with_damage(
            id,
            shot.origin,
            shot.velocity,
            Some(ProjectileOwner::Player(shot.owner_conn)),
            shot.damage,
        ) {
            debug!("player arrow spawn failed id={id} ({e})");
            return None;
        }
        arrows.get(id).cloned()
    }

    /// 非敌对战斗路径下（P128）的玩家箭推进：与 `tick_hostile_combat` 内的
    /// 箭步同口径（玩家快照同为 hub 在线且未死亡过滤；生物目标同为
    /// `tick_arrows` 内快照），只是不含骷髅开火/近战步。池空时零成本短路
    /// （`tick_arrows` 内部门控），旧包流不变。只由唯一 ticker 调用。
    pub(super) fn tick_player_arrows(
        &self,
        world: &MutableWorld,
        hub: Option<&BroadcastHub>,
    ) -> usize {
        if self
            .arrows
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_empty()
        {
            return 0;
        }
        let players: Vec<(u64, (f64, f64, f64))> = match hub {
            Some(h) => h
                .snapshot()
                .into_iter()
                .filter(|e| self.survival_state(e.conn_id).is_some_and(|s| !s.is_dead()))
                .map(|e| (e.conn_id, e.pos))
                .collect(),
            None => Vec::new(),
        };
        self.tick_arrows(world, &players, hub)
    }

    /// 唯一 ticker 内的箭推进 + 命中结算（在骷髅开火落子之后、同一拍调用，
    /// 故新箭当拍即飞一格）。`players` 为 (conn_id, 脚点) 且死亡已过滤；
    /// 生物目标用 tick 当刻快照（同拍已死亡者不在内，不会鞭尸）。
    /// 返回本拍结算的命中数（玩家+生物；方块阻挡/TTL 回收不计入）。
    pub(super) fn tick_arrows(
        &self,
        world: &MutableWorld,
        players: &[(u64, (f64, f64, f64))],
        hub: Option<&BroadcastHub>,
    ) -> usize {
        // 空池短路：无箭时连生物快照都不取（旧路径逐字节不变）。
        if self
            .arrows
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_empty()
        {
            return 0;
        }
        // 载具（船/矿车）不是生物目标，不列入命中名单（箭穿过载具继续飞）。
        let mob_targets: Vec<(i32, (f64, f64, f64))> = self
            .mob_snapshots()
            .iter()
            .filter(|m| !m.is_vehicle())
            .map(|m| (m.id, m.pos))
            .collect();
        let outcome = {
            let mut arrows = self.arrows.lock().unwrap_or_else(|p| p.into_inner());
            arrows.tick(|x, y, z| world.get(x, y, z), players, &mob_targets)
        };
        let mut hits = 0;
        for hit in &outcome.player_hits {
            self.apply_arrow_hit_player(hit, hub);
            hits += 1;
        }
        for hit in &outcome.mob_hits {
            if self.apply_arrow_hit_mob(world, hit, hub) {
                hits += 1;
            }
        }
        hits
    }

    /// 箭命中玩家：复用既有受伤路径（`apply_hostile_hit_with_source`：
    /// protection 减伤 + SetHealth + HurtAnimation 全套；source type=arrow
    /// （registry_19 首条目，见 play_combat 文件头），cause=owner 骷髅，
    /// direct=箭实体，source 坐标=命中瞬间箭尖位置）。
    fn apply_arrow_hit_player(&self, hit: &ArrowPlayerHit, hub: Option<&BroadcastHub>) {
        let (cause, mob_id) = match hit.owner {
            Some(ProjectileOwner::Mob(id)) => (Some(id), id),
            // P128 玩家箭：cause 沿 P125 预留写法恒本地玩家实体 1（与其它
            // 玩家视角无全局玩家实体 id 的现行广播口径一致，不另立新口径）。
            Some(ProjectileOwner::Player(_)) => {
                (Some(super::PLAYER_ENTITY_ID), super::PLAYER_ENTITY_ID)
            }
            None => (None, 0),
        };
        self.apply_hostile_hit_with_source(
            &HostileAttack {
                mob_id,
                target_key: hit.target_key,
                damage: hit.damage,
                mob_pos: hit.pos,
                yaw: mc_world::yaw_toward(hit.target_pos, (hit.pos.0, hit.pos.2)) as f32,
            },
            hub,
            packets::DAMAGE_TYPE_ARROW,
            cause,
            Some(hit.arrow_id),
        );
    }

    /// 箭命中生物：走既有扣血路径（`apply_mob_damage`，归零即移出池）→
    /// 受击反馈（HurtAnimation 朝箭尖来向 + DamageEvent arrow，cause=owner、
    /// direct=箭）→ 死亡掉落/经验（与苦力怕波及生物同一 `spawn_mob_death_drops`）；
    /// 未死时按箭水平速度方向追加既有击退分量。生物侧护甲本轮不做（与
    /// P120 爆炸波及口径一致，残留）。
    /// 返回是否实际结算（目标在结算前已消失则 false 安全跳过）。
    fn apply_arrow_hit_mob(
        &self,
        world: &MutableWorld,
        hit: &ArrowMobHit,
        hub: Option<&BroadcastHub>,
    ) -> bool {
        let Some(out) = self.apply_mob_damage(hit.mob_id, hit.damage) else {
            return false;
        };
        if let Some(h) = hub {
            broadcast_mob_arrow_hurt(h, &out.entity, hit);
        }
        if out.died {
            self.spawn_mob_death_drops(world, &out.entity);
        } else {
            let mut mobs = self.mobs.lock().unwrap_or_else(|p| p.into_inner());
            mobs.knockback(hit.mob_id, hit.vel.0, hit.vel.2);
        }
        true
    }

    // ---- 独立 known 集（与物品/经验球/生物/云完全隔离，防差集误杀） ----

    fn lock_arrow_known(&self) -> std::sync::MutexGuard<'_, HashMap<u64, HashSet<i32>>> {
        self.arrow_known.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn arrow_mark_known(&self, conn_id: u64, id: i32) {
        self.lock_arrow_known()
            .entry(conn_id)
            .or_default()
            .insert(id);
    }

    pub(crate) fn arrow_unmark_known(&self, conn_id: u64, id: i32) {
        if let Some(set) = self.lock_arrow_known().get_mut(&conn_id) {
            set.remove(&id);
        }
    }

    pub(crate) fn arrow_is_known(&self, conn_id: u64, id: i32) -> bool {
        self.lock_arrow_known()
            .get(&conn_id)
            .map(|s| s.contains(&id))
            .unwrap_or(false)
    }

    pub(crate) fn arrow_known_ids(&self, conn_id: u64) -> Vec<i32> {
        self.lock_arrow_known()
            .get(&conn_id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }

    fn lock_arrow_synced(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<u64, HashMap<i32, ArrowSyncedState>>> {
        self.arrow_synced.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn arrow_synced_state(&self, conn_id: u64, id: i32) -> Option<ArrowSyncedState> {
        self.lock_arrow_synced()
            .get(&conn_id)
            .and_then(|m| m.get(&id))
            .copied()
    }

    pub(crate) fn arrow_set_synced(&self, conn_id: u64, id: i32, state: ArrowSyncedState) {
        self.lock_arrow_synced()
            .entry(conn_id)
            .or_default()
            .insert(id, state);
    }

    /// 消失即时清掉该条已同步状态（不影响其它箭）。
    pub(crate) fn arrow_synced_remove(&self, conn_id: u64, id: i32) {
        if let Some(map) = self.lock_arrow_synced().get_mut(&conn_id) {
            map.remove(&id);
        }
    }

    pub(crate) fn arrow_synced_retain(&self, conn_id: u64, keep: &HashSet<i32>) {
        if let Some(map) = self.lock_arrow_synced().get_mut(&conn_id) {
            map.retain(|id, _| keep.contains(id));
        }
    }

    /// 断线清理箭连接态（known + 已同步状态；箭本体是全服池，不随单连接消失）。
    pub(crate) fn arrow_forget_conn(&self, conn_id: u64) {
        self.lock_arrow_known().remove(&conn_id);
        self.lock_arrow_synced().remove(&conn_id);
    }
}

/// 生物被箭命中的受击反馈：HurtAnimation（yaw 朝箭尖）+ DamageEvent
/// (arrow，cause=owner，可为 None；direct=箭实体），按受害者区块视距扇出
/// （except=0 全体，与爆炸波及生物同口径）。
fn broadcast_mob_arrow_hurt(hub: &BroadcastHub, victim: &mc_world::MobEntity, hit: &ArrowMobHit) {
    let chunk = mc_world::chunk_of_block(victim.pos.0.floor() as i32, victim.pos.2.floor() as i32);
    let mut hurt = Vec::new();
    packets::HurtAnimation {
        entity_id: victim.id,
        yaw: mc_world::yaw_toward(victim.pos, (hit.pos.0, hit.pos.2)) as f32,
    }
    .encode_body(&mut hurt);
    let cause = match hit.owner {
        Some(ProjectileOwner::Mob(id)) => Some(id),
        Some(ProjectileOwner::Player(_)) => Some(super::PLAYER_ENTITY_ID),
        None => None,
    };
    let mut damage = Vec::new();
    packets::DamageEvent::from_entity(
        victim.id,
        packets::DAMAGE_TYPE_ARROW,
        cause,
        Some(hit.arrow_id),
        Some(hit.pos),
    )
    .encode_body(&mut damage);
    hub.broadcast(0, chunk, packets::PLAY_HURT_ANIMATION_S2C_ID, &hurt);
    hub.broadcast(0, chunk, packets::PLAY_DAMAGE_EVENT_S2C_ID, &damage);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossbeam_channel::unbounded;
    use mc_world::spec_by_name;
    use std::sync::Arc;

    fn test_state(tag: &str) -> Arc<DropState> {
        Arc::new(DropState::new(
            std::env::temp_dir().join(format!("mc-p125-arrow-{tag}-{}", std::process::id())),
            777,
        ))
    }

    fn clear_path(world: &MutableWorld) {
        for x in -2..=10 {
            for y in 65..=68 {
                for z in -2..=4 {
                    world.set(x, y, z, mc_world::AIR_BLOCK_ID);
                }
            }
            for z in -2..=4 {
                world.set(x, 64, z, mc_world::STONE_BLOCK_ID);
            }
        }
    }

    #[test]
    fn spawn_arrow_shot_allocates_shared_id_and_records_owner() {
        let state = test_state("spawn");
        let shot =
            mc_world::skeleton_shot(7000, (0.5, 66.74, 0.5), (6.5, 66.62, 0.5), 42, 1).unwrap();
        let arrow = state.spawn_arrow_shot(&shot).expect("finite shot spawns");
        assert_eq!(
            arrow.entity_type_id, 6,
            "arrow type id from registry tables"
        );
        assert_eq!(
            arrow.owner,
            Some(ProjectileOwner::Mob(7000)),
            "skeleton is the owner"
        );
        assert_eq!(arrow.age_ticks, 0);
        let next = state.alloc_id();
        assert!(next > arrow.id, "arrows share the global allocator");
        // known 独立分表：物品 known 不得看到箭 id。
        state.arrow_mark_known(9, arrow.id);
        assert!(state.arrow_is_known(9, arrow.id));
        assert!(
            !state.is_known(9, arrow.id),
            "item known must not see arrow ids"
        );
        assert!(
            !state.mob_is_known(9, arrow.id),
            "mob known must not see arrow ids"
        );
    }

    /// 网络结算：箭先命中半路的猪（扣血不致死 + 反馈包），箭回收且不波及玩家。
    #[test]
    fn arrow_tick_settles_mob_hit_with_feedback_and_recycles() {
        let state = test_state("mobhit");
        let hub = Arc::new(crate::BroadcastHub::new());
        state.set_hub(Arc::clone(&hub));
        let (tx, rx) = unbounded();
        hub.register(99, tx, 2, (3.5, 65.0, 0.5));
        let world = MutableWorld::new(777);
        clear_path(&world);
        let pig = spec_by_name("pig").unwrap().entity_type_id;
        state
            .mobs
            .lock()
            .unwrap()
            .spawn(3001, pig, (3.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        // 直射一箭（owner=7000 的假骷髅口径，只测结算链）；玩家在箭路更远处。
        let players = [(7u64, (8.5, 65.0, 0.5))];
        let shot = SkeletonShot {
            owner_id: 7000,
            target_key: 7,
            origin: (0.5, 65.9, 0.5),
            velocity: (30.0, 0.0, 0.0),
            damage: mc_world::ARROW_DAMAGE,
        };
        let arrow = state.spawn_arrow_shot(&shot).unwrap();
        let mut settled = false;
        for _ in 0..10 {
            if state.tick_arrows(&world, &players, Some(&hub)) > 0 {
                settled = true;
                break;
            }
        }
        assert!(settled, "arrow must settle a mob hit within a few ticks");
        let pig_now = state
            .mob_get(3001)
            .expect("pig survives one 4-damage arrow");
        assert!(
            (pig_now.hp - (10.0 - mc_world::ARROW_DAMAGE)).abs() < 1e-4,
            "pig hp {} after one arrow",
            pig_now.hp
        );
        assert!(state.arrow_get(arrow.id).is_none(), "hit arrow is recycled");
        let frames: Vec<_> = rx.try_iter().collect();
        let dmg = frames
            .iter()
            .find(|f| f.id == packets::PLAY_DAMAGE_EVENT_S2C_ID)
            .expect("mob arrow DamageEvent must be broadcast");
        let (ev, _) = packets::DamageEvent::decode_body(&dmg.body).unwrap();
        assert_eq!(ev.entity_id, 3001);
        assert_eq!(ev.source_type_id, packets::DAMAGE_TYPE_ARROW);
        assert_eq!(ev.source_cause_id, 7001, "cause = skeleton owner id + 1");
        assert_eq!(ev.source_direct_id, arrow.id + 1, "direct = arrow id + 1");
    }
}
