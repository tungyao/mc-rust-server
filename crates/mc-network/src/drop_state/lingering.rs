//! drop_state/lingering: P123 区域效果云池（滞留药水落地生成，只兼容 26.3/777）。
//!
//! 口径与数值来源（双源/26.3 反编译，见 `play_mob::AreaEffectCloudEntityData`）：
//! - 滞留云参数取 26.3 反编译 `ThrownLingeringPotion.onHitAsPotion` + `AreaEffectCloud`：
//!   半径 3.0、持续 600 ticks、`RadiusOnUse=-0.5`、`WaitTime=10`、
//!   `RadiusPerTick=-3.0/600=-0.005`、再应用延迟 20 ticks（类默认，滞留不覆盖）、
//!   应用检查每 5 ticks（`TIME_BETWEEN_APPLICATIONS`）、半径下限 0.5、瞬时效果
//!   因子 0.5；Pumpkin `area_effect_cloud.rs` 默认（3.0/600/-3÷600/20）逐项佐证。
//! - 强度口径（本服定义并测试）：云内玩家得 holder 全表定时时长（无距离衰减，
//!   与喷溅 4 格线性衰减不同；边界即半径）、瞬时量 ×0.5；同一玩家每 20 ticks
//!   最多被同一云应用一次（`victims` 表），每次应用后半径 -0.5。
//! - 受众：在线玩家（经既有活跃效果表 `apply_and_notify` 施加）与生物池实体
//!   （P129 起同口径：定时全效、瞬时 ×0.5、20 tick 再应用，载具除外）。
//! - 生命周期：只在本内存池，**不落盘**（重启即消失，与效果云短命语义一致）；
//!   推进只在全服唯一 ticker（`physics_tick` → `tick_lingering_clouds`），
//!   连接侧只做视距差集发包（`crate::lingering_sync`），绝不推进云时间。
//! - 判定简化：水平距离 ≤ 半径且垂直 |dy| ≤ 1.0（vanilla 为包围盒重叠，
//!   无真实碰撞箱扫描，见常量注）。

use super::DropState;
use crate::broadcast::BroadcastHub;
use mc_core::ChunkPos;
use mc_world::potion_effects::{
    effects_for_holder, instant_damage_amount, instant_health_amount, is_instant_effect,
    EFFECT_FLAGS_POTION, EFFECT_INSTANT_DAMAGE, EFFECT_INSTANT_HEALTH,
};
use std::collections::{HashMap, HashSet};

/// 滞留云初始半径（格）：26.3 `ThrownLingeringPotion.setRadius(3.0F)`。
pub const LINGERING_INITIAL_RADIUS: f32 = 3.0;
/// 滞留云持续时长（ticks）：`setDuration(600)`（30s，`wait` 之外另行起算）。
pub const CLOUD_DURATION_TICKS: i32 = 600;
/// 滞留云等候期（ticks）：`setWaitTime(10)`；期间不收缩、不施效、Waiting=true。
pub const CLOUD_WAIT_TICKS: i32 = 10;
/// 每 tick 半径变化：`-radius/duration` = -3.0/600 = -0.005（滞留创建式）。
pub const CLOUD_RADIUS_PER_TICK: f32 = -0.005;
/// 每次成功应用后半径变化：`setRadiusOnUse(-0.5F)`（源码写法即 3.0/600 的负值锚）。
pub const CLOUD_RADIUS_ON_USE: f32 = -0.5;
/// 同一受众再应用间隔（ticks）：类默认 `DEFAULT_REAPPLICATION_DELAY=20`。
pub const CLOUD_REAPPLICATION_DELAY_TICKS: i32 = 20;
/// 应用检查节拍（ticks）：`TIME_BETWEEN_APPLICATIONS=5`（tickCount % 5 == 0）。
pub const CLOUD_APPLICATION_INTERVAL_TICKS: i32 = 5;
/// 半径下限（格）：低于此值云消亡（类常量 `MINIMAL_RADIUS=0.5`）。
pub const CLOUD_MIN_RADIUS: f32 = 0.5;
/// 瞬时效果在云中的量因子：vanilla 云内瞬时结算恒 ×0.5（与喷溅距离衰减无关）。
pub const CLOUD_INSTANT_FACTOR: f32 = 0.5;
/// 垂直容差（格，本服简化口径）：云高 0.5 的包围盒重叠近似为 |dy| ≤ 1.0。
pub const CLOUD_VERTICAL_TOLERANCE: f64 = 1.0;

/// 区域效果云实体类型 id（生成表查得：`data/777/entities.json`
/// `area_effect_cloud=3` + Pumpkin `entity_type.rs` AREA_EFFECT_CLOUD id=3 双源）。
pub fn lingering_cloud_entity_type_id() -> i32 {
    mc_registry::entity_id("minecraft:area_effect_cloud")
        .unwrap_or_else(|| panic!("area_effect_cloud missing from registry ENTITIES")) as i32
}

/// 单朵区域效果云（服务端权威状态；同步面见 `crate::lingering_sync`）。
#[derive(Debug, Clone, PartialEq)]
pub struct LingeringCloud {
    pub entity_id: i32,
    pub uuid: u128,
    pub pos: (f64, f64, f64),
    /// 药水 holder id（无组分按 0=water，无效果但云实体仍存在并收缩）。
    pub holder: u32,
    /// 当前半径（格，唯一 ticker 每 tick 按常量推进）。
    pub radius: f32,
    /// 自生成起推进的 tick 数（只在唯一 ticker 内递增）。
    pub age_ticks: u64,
    pub chunk: ChunkPos,
    /// conn_id → 下次可被本云应用的云年龄（再应用延迟表，纯内存）。
    pub(crate) victims: HashMap<u64, u64>,
    /// P129：mob entity_id → 下次可被本云应用的云年龄（与玩家表同口径）。
    pub(crate) mob_victims: HashMap<i32, u64>,
}

impl LingeringCloud {
    /// 等候期标记：年龄 < `CLOUD_WAIT_TICKS` 时为 true（对应元数据 index 9）。
    pub fn is_waiting(&self) -> bool {
        self.age_ticks < CLOUD_WAIT_TICKS as u64
    }
}

/// per-conn 上次已发给客户端的云状态（半径/等待差量补 `SetEntityData`）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CloudSyncedState {
    pub radius: f32,
    pub waiting: bool,
}

impl CloudSyncedState {
    pub fn from_cloud(cloud: &LingeringCloud) -> Self {
        Self {
            radius: cloud.radius,
            waiting: cloud.is_waiting(),
        }
    }
}

/// 一次应用计划（锁外施效用：持云快照的 holder 与受众 conn/mob 集）。
struct CloudApplicationPlan {
    holder: u32,
    victims: Vec<u64>,
    mob_victims: Vec<i32>,
}

impl DropState {
    /// 生成一朵滞留云（分配全局 entity_id；坐标非有限返回 None）。
    /// 调用方为唯一 ticker 的落地转换（`potion_effects::handle_lingering_landings`）。
    pub fn spawn_lingering_cloud(
        &self,
        pos: (f64, f64, f64),
        holder: u32,
    ) -> Option<LingeringCloud> {
        if !pos.0.is_finite() || !pos.1.is_finite() || !pos.2.is_finite() {
            return None;
        }
        let id = self.alloc_id();
        let cloud = LingeringCloud {
            entity_id: id,
            uuid: mc_world::items::uuid_for_entity(id),
            pos,
            holder,
            radius: LINGERING_INITIAL_RADIUS,
            age_ticks: 0,
            chunk: mc_world::chunk_of_block(pos.0.floor() as i32, pos.2.floor() as i32),
            victims: HashMap::new(),
            mob_victims: HashMap::new(),
        };
        self.lingering_clouds
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(cloud.clone());
        Some(cloud)
    }

    /// 云快照（连接侧差集/诊断用，绝不推进云时间）。
    pub fn lingering_snapshots(&self) -> Vec<LingeringCloud> {
        self.lingering_clouds
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn lingering_get(&self, id: i32) -> Option<LingeringCloud> {
        self.lingering_clouds
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .find(|c| c.entity_id == id)
            .cloned()
    }

    /// 唯一 ticker 推进全部云：年龄/半径/消亡判定与应用计划在云锁内完成，
    /// 实际施效（活跃效果表/生存/发包）在放锁后经既有路径完成。
    /// 返回本 tick 消亡（已移出池）的云 id 集；连接侧差集据快照消失补发
    /// `RemoveEntities`（与生物池同口径），此处不直接发包。
    pub(crate) fn tick_lingering_clouds(&self, hub: Option<&BroadcastHub>) -> Vec<i32> {
        let positions: Vec<(u64, (f64, f64, f64))> = hub
            .map(crate::potion_effects::splash_player_positions)
            .unwrap_or_default();
        // P129：云内生物受众快照（非载具；判定式与玩家同口径：水平半径 + |dy|≤1）。
        let mob_positions: Vec<(i32, (f64, f64, f64))> = self
            .mob_snapshots()
            .into_iter()
            .filter(|m| !m.is_vehicle())
            .map(|m| (m.id, m.pos))
            .collect();
        let mut expired: Vec<i32> = Vec::new();
        let mut plans: Vec<CloudApplicationPlan> = Vec::new();
        {
            let mut clouds = self
                .lingering_clouds
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let wait = CLOUD_WAIT_TICKS as u64;
            let duration = CLOUD_DURATION_TICKS as u64;
            let interval = CLOUD_APPLICATION_INTERVAL_TICKS as u64;
            let mut i = 0;
            while i < clouds.len() {
                let cloud = &mut clouds[i];
                cloud.age_ticks += 1;
                let age = cloud.age_ticks;
                let mut discard = false;
                if age >= wait {
                    cloud.radius += CLOUD_RADIUS_PER_TICK;
                    if cloud.radius < CLOUD_MIN_RADIUS {
                        discard = true;
                    } else if age >= wait + duration {
                        discard = true;
                    }
                }
                if !discard
                    && age >= wait
                    && age % interval == 0
                    && !effects_for_holder(cloud.holder).is_empty()
                {
                    let reapply_at = age + CLOUD_REAPPLICATION_DELAY_TICKS as u64;
                    cloud.victims.retain(|_, next| *next > age);
                    let mut victims: Vec<u64> = Vec::new();
                    for &(conn, pos) in &positions {
                        if cloud.victims.contains_key(&conn) {
                            continue;
                        }
                        let dx = pos.0 - cloud.pos.0;
                        let dz = pos.2 - cloud.pos.2;
                        let r = cloud.radius as f64;
                        if dx * dx + dz * dz > r * r {
                            continue;
                        }
                        if (pos.1 - cloud.pos.1).abs() > CLOUD_VERTICAL_TOLERANCE {
                            continue;
                        }
                        victims.push(conn);
                        cloud.victims.insert(conn, reapply_at);
                        cloud.radius += CLOUD_RADIUS_ON_USE;
                        if cloud.radius < CLOUD_MIN_RADIUS {
                            discard = true;
                            break;
                        }
                    }
                    // P129：生物受众同式判定与再应用延迟（radiusOnUse 同计）。
                    cloud.mob_victims.retain(|_, next| *next > age);
                    let mut mob_victims: Vec<i32> = Vec::new();
                    if !discard {
                        for &(mob_id, pos) in &mob_positions {
                            if cloud.mob_victims.contains_key(&mob_id) {
                                continue;
                            }
                            let dx = pos.0 - cloud.pos.0;
                            let dz = pos.2 - cloud.pos.2;
                            let r = cloud.radius as f64;
                            if dx * dx + dz * dz > r * r {
                                continue;
                            }
                            if (pos.1 - cloud.pos.1).abs() > CLOUD_VERTICAL_TOLERANCE {
                                continue;
                            }
                            mob_victims.push(mob_id);
                            cloud.mob_victims.insert(mob_id, reapply_at);
                            cloud.radius += CLOUD_RADIUS_ON_USE;
                            if cloud.radius < CLOUD_MIN_RADIUS {
                                discard = true;
                                break;
                            }
                        }
                    }
                    if !victims.is_empty() || !mob_victims.is_empty() {
                        plans.push(CloudApplicationPlan {
                            holder: cloud.holder,
                            victims,
                            mob_victims,
                        });
                    }
                }
                if discard {
                    expired.push(cloud.entity_id);
                    clouds.remove(i);
                } else {
                    i += 1;
                }
            }
        }
        // 放锁后施效：定时走 apply_and_notify（既有双轨发包口径）、瞬时走生存结算。
        if let Some(hub) = hub {
            for plan in &plans {
                let effects = effects_for_holder(plan.holder);
                let mut affected: Vec<u64> = Vec::new();
                let mut health_changed: Vec<(u64, mc_world::SurvivalState)> = Vec::new();
                for &conn in &plan.victims {
                    for &(effect_id, base_duration, amplifier) in effects {
                        if is_instant_effect(effect_id) {
                            let applied = self.apply_survival(conn, |s| match effect_id {
                                EFFECT_INSTANT_HEALTH => {
                                    s.heal(instant_health_amount(amplifier) * CLOUD_INSTANT_FACTOR)
                                }
                                EFFECT_INSTANT_DAMAGE => {
                                    s.hurt(instant_damage_amount(amplifier) * CLOUD_INSTANT_FACTOR)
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
                        if crate::potion_effects::apply_and_notify(
                            hub,
                            self,
                            conn,
                            effect_id,
                            amplifier,
                            base_duration,
                            EFFECT_FLAGS_POTION,
                        )
                        .is_some()
                            && !affected.contains(&conn)
                        {
                            affected.push(conn);
                        }
                    }
                }
                // P129：生物受众同口径——定时全效时长、瞬时 ×0.5（apply 轨内结算）。
                for &mob_id in &plan.mob_victims {
                    for &(effect_id, base_duration, amplifier) in effects {
                        let _ = crate::potion_effects::apply_to_mob_and_notify(
                            Some(hub),
                            self,
                            mob_id,
                            effect_id,
                            amplifier,
                            base_duration,
                            EFFECT_FLAGS_POTION,
                            CLOUD_INSTANT_FACTOR,
                        );
                    }
                }
                for &(conn, ref state) in &health_changed {
                    self.unicast_health(conn, state);
                }
                // 与 P114 喷溅同口径：受影响玩家经既有刷盘点同落效果快照。
                for &conn in &affected {
                    if let Some(tag) = self.player_tag(conn) {
                        self.save_inventory(conn, &tag);
                    }
                }
            }
        }
        expired
    }

    // ---- 独立 known 集（与物品/经验球/生物完全隔离，防差集误杀） ----

    fn lock_cloud_known(&self) -> std::sync::MutexGuard<'_, HashMap<u64, HashSet<i32>>> {
        self.cloud_known.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn cloud_mark_known(&self, conn_id: u64, id: i32) {
        self.lock_cloud_known()
            .entry(conn_id)
            .or_default()
            .insert(id);
    }

    pub(crate) fn cloud_unmark_known(&self, conn_id: u64, id: i32) {
        if let Some(set) = self.lock_cloud_known().get_mut(&conn_id) {
            set.remove(&id);
        }
    }

    pub(crate) fn cloud_is_known(&self, conn_id: u64, id: i32) -> bool {
        self.lock_cloud_known()
            .get(&conn_id)
            .map(|s| s.contains(&id))
            .unwrap_or(false)
    }

    pub(crate) fn cloud_known_ids(&self, conn_id: u64) -> Vec<i32> {
        self.lock_cloud_known()
            .get(&conn_id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }

    fn lock_cloud_synced(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<u64, HashMap<i32, CloudSyncedState>>> {
        self.cloud_synced.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn cloud_synced_state(&self, conn_id: u64, id: i32) -> Option<CloudSyncedState> {
        self.lock_cloud_synced()
            .get(&conn_id)
            .and_then(|m| m.get(&id))
            .copied()
    }

    pub(crate) fn cloud_set_synced(&self, conn_id: u64, id: i32, state: CloudSyncedState) {
        self.lock_cloud_synced()
            .entry(conn_id)
            .or_default()
            .insert(id, state);
    }

    pub(crate) fn cloud_synced_remove(&self, conn_id: u64, id: i32) {
        if let Some(map) = self.lock_cloud_synced().get_mut(&conn_id) {
            map.remove(&id);
        }
    }

    pub(crate) fn cloud_synced_retain(&self, conn_id: u64, keep: &HashSet<i32>) {
        if let Some(map) = self.lock_cloud_synced().get_mut(&conn_id) {
            map.retain(|id, _| keep.contains(id));
        }
    }

    /// 断线清理云连接态（known + 已同步状态；云本体是全服池，不随单连接消失）。
    pub(crate) fn cloud_forget_conn(&self, conn_id: u64) {
        self.lock_cloud_known().remove(&conn_id);
        self.lock_cloud_synced().remove(&conn_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PlayerEntityState;

    fn test_drops(tag: &str) -> DropState {
        let dir = std::env::temp_dir().join(format!("mc-p123-ling-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        DropState::new(dir, mc_world::DEFAULT_SEED)
    }

    fn hub_with(positions: &[(u64, (f64, f64, f64))]) -> BroadcastHub {
        let hub = BroadcastHub::new();
        for &(conn, pos) in positions {
            let (tx, _rx) = crossbeam_channel::unbounded();
            hub.register(conn, tx, 2, pos);
            hub.enable_player(
                conn,
                PlayerEntityState {
                    entity_id: 1_000_000_000 + conn as i32,
                    uuid: conn as u128,
                    pos,
                    yaw: 0.0,
                    pitch: 0.0,
                },
            );
            // 丢弃 receiver 句柄无碍：hub 只持 sender 克隆，队列无人读时 unicast 仍入队成功。
            std::mem::forget(_rx);
        }
        hub
    }

    #[test]
    fn spawn_defaults_and_allocator_sharing() {
        assert_eq!(
            lingering_cloud_entity_type_id(),
            3,
            "area_effect_cloud type id from generated table"
        );
        assert_eq!(CLOUD_RADIUS_PER_TICK, -3.0f32 / 600.0f32);
        let ds = test_drops("spawn");
        let cloud = ds
            .spawn_lingering_cloud((0.5, 65.0, 0.5), 34)
            .expect("finite pos must spawn");
        assert_eq!(cloud.radius, LINGERING_INITIAL_RADIUS);
        assert_eq!(cloud.age_ticks, 0);
        assert!(cloud.is_waiting(), "age 0 < wait 10 must start waiting");
        assert_eq!(
            cloud.uuid,
            mc_world::items::uuid_for_entity(cloud.entity_id)
        );
        let next = ds.alloc_id();
        assert!(
            next > cloud.entity_id,
            "cloud ids share the global allocator"
        );
        assert!(ds.spawn_lingering_cloud((f64::NAN, 0.0, 0.0), 34).is_none());
        // known 独立分表：物品 known 不得看到云 id。
        ds.cloud_mark_known(9, cloud.entity_id);
        assert!(ds.cloud_is_known(9, cloud.entity_id));
        assert!(
            !ds.is_known(9, cloud.entity_id),
            "item known must not see cloud ids"
        );
    }

    #[test]
    fn empty_cloud_expires_by_radius_floor_after_wait_plus_500_ticks() {
        let ds = test_drops("expire");
        let cloud = ds
            .spawn_lingering_cloud((0.5, 65.0, 0.5), 0)
            .expect("spawn");
        // 等候 10 ticks 不收缩；此后每 tick -0.005：半径触 0.5 下限约在
        // 第 510 tick（10 wait + 500 active；f32 累加误差容忍 ±5 tick）。
        let mut expired_at = None;
        for tick in 1..=620 {
            let expired = ds.tick_lingering_clouds(None);
            if expired.contains(&cloud.entity_id) {
                expired_at = Some(tick);
                break;
            }
        }
        let at = expired_at.expect("empty cloud must expire by radius floor");
        assert!(
            (505..=515).contains(&at),
            "radius floor discard near tick 510, got {at}"
        );
        // 到期不可复现为 600 duration 上限（半径先触底）——顺序与 vanilla 一致。
        assert!(ds.lingering_snapshots().is_empty());
        assert!(ds.lingering_get(cloud.entity_id).is_none());
    }

    #[test]
    fn tick_applies_full_effect_after_wait_then_shrinks_and_expires_inside() {
        use mc_world::potion_effects::{EFFECT_INSTANT_HEALTH, EFFECT_STRENGTH};
        let ds = test_drops("apply");
        let hub = hub_with(&[(1, (0.0, 64.0, 0.0)), (2, (10.0, 64.0, 0.0))]);
        let cloud = ds
            .spawn_lingering_cloud((0.0, 64.0, 0.0), 34)
            .expect("spawn strength cloud");
        // 等候期内不施效（age 1..9）。
        for _ in 0..9 {
            assert!(ds.tick_lingering_clouds(Some(&hub)).is_empty());
        }
        assert!(
            ds.active_effects(1).is_empty(),
            "waiting cloud must not apply"
        );
        assert!(
            ds.lingering_get(cloud.entity_id).unwrap().is_waiting(),
            "age 9 < wait 10"
        );
        // age 10：首次应用（10 % 5 == 0 且已过等候），全效 3600（无距离衰减）。
        let _ = ds.tick_lingering_clouds(Some(&hub));
        let active = ds.active_effects(1);
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].effect_id, EFFECT_STRENGTH);
        assert_eq!(
            active[0].remaining, 3600,
            "cloud inside must get full holder duration"
        );
        assert!(
            ds.active_effects(2).is_empty(),
            "10 blocks away must be untouched"
        );
        // 半径：age10 收缩后 2.995，再 -0.5（radiusOnUse）= 2.495。
        let snap = ds.lingering_get(cloud.entity_id).expect("cloud alive");
        assert!(
            (snap.radius - 2.495).abs() < 1e-4,
            "radius after first use {}",
            snap.radius
        );
        assert!(!snap.is_waiting());
        // 玩家持续站在云内：每 20 ticks 再应用一次并 -0.5，约 age 90 前后自耗消亡。
        let mut gone = false;
        for _ in 0..200 {
            ds.tick_lingering_clouds(Some(&hub));
            if ds.lingering_get(cloud.entity_id).is_none() {
                gone = true;
                break;
            }
        }
        assert!(gone, "cloud consumed by repeated applications must expire");
        // 瞬时口径：healing 云内每次 +4*0.5=2 HP（再应用延迟内不重复结算）。
        let ds2 = test_drops("instant");
        let hub2 = hub_with(&[(1, (0.0, 64.0, 0.0))]);
        ds2.load_inventory(1, "instant-cloud");
        ds2.apply_survival(1, |s| s.health = 10.0);
        let _c2 = ds2
            .spawn_lingering_cloud((0.0, 64.0, 0.0), 24)
            .expect("spawn");
        for _ in 0..10 {
            ds2.tick_lingering_clouds(Some(&hub2));
        }
        assert_eq!(
            ds2.survival_state(1).unwrap().health,
            12.0,
            "instant heal x0.5 once at age 10"
        );
        for _ in 0..10 {
            ds2.tick_lingering_clouds(Some(&hub2));
        }
        assert_eq!(
            ds2.survival_state(1).unwrap().health,
            12.0,
            "reapplication delay must block repeats"
        );
        assert!(ds2
            .active_effects(1)
            .iter()
            .all(|e| e.effect_id != EFFECT_INSTANT_HEALTH));
    }
}
