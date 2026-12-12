//! drop_state/mob: P102 生物池的 net 侧接入（只兼容 26.3/777）。
//!
//! 职责边界：本文件只管池/队列/known/已同步状态与落盘恢复（服务端权威状态），
//! 发包在 `crate::mob_sync`（连接侧 tick 与攻击结算落子），物理推进在全服唯一
//! ticker（`physics_tick`）。后台线程只经 [`DropState::enqueue_mob_command`]
//! 入队，绝不直写 socket；执行（drain）在 ticker 或连接侧 mob tick 时统一发生。

use super::mob_effects::AppliedEffect;
use super::DropState;
use mc_world::potion_effects::ActiveMobEffect;
use mc_world::{MobCommand, MobDamageOutcome, MobEntity, MobRecord, MutableWorld};
use std::collections::HashSet;
use std::sync::atomic::Ordering;
use tracing::warn;

/// per-conn 上次已发给该客户端的生物状态（位置/朝向/落地/hp/名字）。
/// 与上次值不等即补发 Teleport 0x23（位置类变化）或 SetEntityData 0x65（hp/名字变化）。
#[derive(Debug, Clone, PartialEq)]
pub struct MobSyncedState {
    pub pos: (f64, f64, f64),
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub hp: f32,
    pub custom_name: Option<String>,
    /// P132：苦力怕真 swell 方向（-1 未点火/泄压、1 点火中；非苦力怕恒 -1，
    /// 见 [`MobEntity::creeper_swell_dir`]）。与 `same_data`（hp/名字，
    /// 走 `MobEntityData`）分开差分：本字段变化走独立的
    /// `CreeperEntityData` 包（index 16/18），连接侧只做差集发包、
    /// 不推进引信（推进只在唯一 ticker）。P120 的闪烁相位已移除。
    pub creeper_swell_dir: i32,
}

impl MobSyncedState {
    pub fn from_mob(mob: &MobEntity) -> Self {
        Self {
            pos: mob.pos,
            yaw: mob.yaw,
            pitch: mob.pitch,
            on_ground: mob.on_ground,
            hp: mob.hp,
            custom_name: mob.custom_name.clone(),
            creeper_swell_dir: mob.creeper_swell_dir(),
        }
    }

    /// 位置类（pos/yaw/pitch/on_ground）与元数据类（hp/名字）是否与另一快照相同。
    pub fn same_place(&self, other: &Self) -> bool {
        self.pos == other.pos
            && self.yaw == other.yaw
            && self.pitch == other.pitch
            && self.on_ground == other.on_ground
    }

    /// 只比走 `MobEntityData` 的 hp/名字；swell_dir 走独立差分
    /// （见字段注），不在此比——纯点火/泄压不触发 `MobEntityData` 重发。
    pub fn same_data(&self, other: &Self) -> bool {
        self.hp == other.hp && self.custom_name == other.custom_name
    }
}

impl DropState {
    /// P102：由 `serve()` 从 `NetConfig.with_mobs` 一次性注入（连接侧开关走 PlayOptions）。
    pub fn set_mobs_enabled(&self, enabled: bool) {
        self.mobs_enabled.store(enabled, Ordering::Relaxed);
    }

    pub fn mobs_enabled(&self) -> bool {
        self.mobs_enabled.load(Ordering::Relaxed)
    }

    /// P109：由 `serve()` 从 `NetConfig.with_hostile_combat` 一次性注入（连接侧
    /// 开关走 `PlayOptions`）。库默认关，关时 ticker 不追击、连接侧不改包流。
    pub fn set_hostile_combat_enabled(&self, enabled: bool) {
        self.hostile_combat_enabled
            .store(enabled, Ordering::Relaxed);
    }

    pub fn hostile_combat_enabled(&self) -> bool {
        self.hostile_combat_enabled.load(Ordering::Relaxed)
    }

    /// P109：玩家近战冷却（只用全局 tick 计数，无墙钟）。返回 `true` 表示本次
    /// 出手可以结算并占用冷却；`false` 表示冷却未走完（安全忽略，不断线）。
    pub(crate) fn try_player_attack(&self, conn_id: u64, cooldown_ticks: u64) -> bool {
        let now = self.tick_count.load(Ordering::Relaxed);
        let mut map = self
            .player_attack_tick
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        match map.get(&conn_id) {
            Some(last) if now.saturating_sub(*last) < cooldown_ticks => false,
            _ => {
                map.insert(conn_id, now);
                true
            }
        }
    }

    /// 后台/测试入队一条生物命令（只入队，不落子、不发包）。
    pub fn enqueue_mob_command(&self, cmd: MobCommand) {
        self.mob_pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(cmd);
    }

    /// 当前待执行队列长度（诊断/单测）。
    pub fn mob_pending_len(&self) -> usize {
        self.mob_pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .len()
    }

    /// 执行待执行队列（ticker 或连接侧 mob tick 调用，有世界时才可落子）。
    /// 生成分配 id 走全局分配器；清除不掉落。结构变更（生成/清除）后落盘整表。
    /// 返回 `(spawned_ids, killed_ids)`。
    pub fn drain_mob_commands(&self, world: &MutableWorld) -> (Vec<i32>, Vec<i32>) {
        let cmds: Vec<MobCommand> =
            std::mem::take(&mut *self.mob_pending.lock().unwrap_or_else(|p| p.into_inner()));
        if cmds.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let mut spawned = Vec::new();
        let mut killed = Vec::new();
        for cmd in cmds {
            match cmd {
                MobCommand::Spawn {
                    entity_type_id,
                    anchor,
                    baby,
                    custom_name,
                } => {
                    let id = self.alloc_id();
                    let (bx, bz, by) = (
                        anchor.0.floor() as i32,
                        anchor.2.floor() as i32,
                        anchor.1.floor() as i32,
                    );
                    let rest = world.drop_rest_y(bx, bz, by) as f64;
                    let pos = (anchor.0, rest, anchor.2);
                    let ok = {
                        let mut mobs = self.mobs.lock().unwrap_or_else(|p| p.into_inner());
                        mobs.spawn(id, entity_type_id, pos, rest, baby, custom_name)
                            .is_ok()
                    };
                    if ok {
                        spawned.push(id);
                    } else {
                        warn!("mob spawn failed type={entity_type_id} anchor={anchor:?}");
                    }
                }
                MobCommand::Kill { id } => {
                    let removed = self
                        .mobs
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .remove(id)
                        .is_some();
                    if removed {
                        // P121：村民被清除时连带删 `trade_states` 记录（防孤儿残留）。
                        self.forget_trade_state(id);
                        killed.push(id);
                    }
                }
                MobCommand::KillAll => {
                    let ids = self.mobs.lock().unwrap_or_else(|p| p.into_inner()).clear();
                    for id in &ids {
                        self.forget_trade_state(*id);
                    }
                    killed.extend(ids);
                }
            }
        }
        if !spawned.is_empty() || !killed.is_empty() {
            self.persist_mobs();
        }
        (spawned, killed)
    }

    /// 生物快照（克隆；后台列表/同步层差集用，绝不推进物理）。
    pub fn mob_snapshots(&self) -> Vec<MobEntity> {
        self.mobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .snapshots()
    }

    pub fn mob_get(&self, id: i32) -> Option<MobEntity> {
        self.mobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(id)
            .cloned()
    }

    /// 造成伤害（池层结算；死亡已移出池并由本函数落盘，掉落由调用方落子）。
    /// 无归因入口：敌对生物/爆炸/箭矢等非玩家近战路径走这里，不记声望
    /// （不伪造击杀归因）。
    pub fn apply_mob_damage(&self, id: i32, damage: f32) -> Option<MobDamageOutcome> {
        self.apply_mob_damage_inner(id, damage, None)
    }

    /// 玩家近战造成伤害（唯一能拿到击杀者的死亡路径，`mob_sync` 攻击结算专用）：
    /// 目标为村民且本次致死时，先给攻击者记亲手击杀声望 −20（P130），随即按
    /// P121 死亡口径清该村民交易/声望行（村民已离池，行不得留作孤儿；本轮
    /// 不做跨村民 gossip 传播，−20 不转移到其他村民）。
    pub fn apply_mob_damage_by_player(
        &self,
        id: i32,
        damage: f32,
        conn_id: u64,
    ) -> Option<MobDamageOutcome> {
        self.apply_mob_damage_inner(id, damage, Some(conn_id))
    }

    fn apply_mob_damage_inner(
        &self,
        id: i32,
        damage: f32,
        killer_conn: Option<u64>,
    ) -> Option<MobDamageOutcome> {
        let out = {
            let mut mobs = self.mobs.lock().unwrap_or_else(|p| p.into_inner());
            mobs.apply_damage(id, damage)?
        };
        if out.died {
            if let Some(conn) = killer_conn {
                if mc_world::is_villager(out.entity.entity_type_id) {
                    self.trade_reputation_adjust_for_conn(
                        conn,
                        id,
                        mc_world::REPUTATION_KILL_DELTA,
                    );
                }
            }
            // P121：死亡村民同清交易落盘记录（与 Kill 口径一致）；P130 声望
            // 行在 forget 内同点连带删除（记 −20 在此之前，见上）。
            self.forget_trade_state(id);
            self.persist_mobs();
        }
        Some(out)
    }

    // ---- P129 生物池药水效果（与玩家同一状态形状；内存态不落盘，发包在
    // `crate::potion_effects` 的 mob 轨，推进在唯一 ticker 的 mob tick 内） ----

    /// 施加/合并一条池内实体的定时效果（不发包；瞬时效果由调用方先行结算）。
    pub fn apply_mob_entity_effect(
        &self,
        mob_id: i32,
        effect_id: i32,
        amplifier: i32,
        duration: i32,
        flags: i8,
    ) -> Option<AppliedEffect> {
        let mut mobs = self.mobs.lock().unwrap_or_else(|p| p.into_inner());
        let applied = mobs.apply_effect(mob_id, effect_id, amplifier, duration, flags)?;
        Some(AppliedEffect {
            snapshot: applied.snapshot,
            changed: applied.changed,
            created: applied.created,
        })
    }

    /// 池内实体当前效果快照（按 effect_id 排序；不存在为空）。
    pub fn mob_entity_effects(&self, mob_id: i32) -> Vec<ActiveMobEffect> {
        let mobs = self.mobs.lock().unwrap_or_else(|p| p.into_inner());
        mobs.effects_of(mob_id)
    }

    /// 摘除池内实体一条效果并返回快照（不发包）。
    pub fn remove_mob_entity_effect(&self, mob_id: i32, effect_id: i32) -> Option<ActiveMobEffect> {
        let mut mobs = self.mobs.lock().unwrap_or_else(|p| p.into_inner());
        mobs.remove_effect(mob_id, effect_id)
    }

    /// 清空池内实体全部效果并返回快照（不发包）。
    pub fn clear_mob_entity_effects(&self, mob_id: i32) -> Vec<ActiveMobEffect> {
        let mut mobs = self.mobs.lock().unwrap_or_else(|p| p.into_inner());
        mobs.clear_effects(mob_id)
    }

    /// 瞬时回血（钳规格上限）；返回结算后 hp（实体不存在 None）。
    pub fn heal_mob_entity(&self, mob_id: i32, amount: f32) -> Option<f32> {
        let mut mobs = self.mobs.lock().unwrap_or_else(|p| p.into_inner());
        mobs.heal(mob_id, amount)
    }

    /// 瞬时伤害结算：走既有 `apply_mob_damage`（池内摘除/落盘/清交易）；致死时
    /// 按死亡掉落表以尸体 `rest_y` 落子（喷溅/云/后台路径无世界句柄时的口径，
    /// 与苦力怕路径同表、同步由物品差集补发）。返回结算结果供上层发 Remove。
    pub fn settle_mob_entity_instant_damage(
        &self,
        mob_id: i32,
        amount: f32,
    ) -> Option<MobDamageOutcome> {
        let out = self.apply_mob_damage(mob_id, amount)?;
        if out.died {
            let rest = out.entity.rest_y;
            self.spawn_mob_death_drops_with_rest(&out.entity, rest);
        }
        Some(out)
    }

    /// 死亡掉落入池（rest 版；与苦力怕爆炸路径共用同一落子逻辑）。
    pub(crate) fn spawn_mob_death_drops_with_rest(&self, dead: &MobEntity, rest: f64) {
        for (item_id, count) in dead.death_drops() {
            let id = self.alloc_id();
            let mut items = self.items.lock().unwrap_or_else(|p| p.into_inner());
            if let Err(e) = items.spawn(id, item_id, count, dead.pos.0, dead.pos.1 + 0.5, dead.pos.2, rest) {
                warn!("mob death drop spawn failed id={id} ({e})");
            }
        }
        let xp = dead.death_xp();
        if xp > 0 {
            let id = self.alloc_id();
            let mut orbs = self.orbs.lock().unwrap_or_else(|p| p.into_inner());
            if orbs.spawn(id, xp, dead.pos.0, dead.pos.1 + 0.5, dead.pos.2, rest).is_err() {
                warn!("mob death xp spawn failed id={id}");
            }
        }
    }

    // ---- 独立 known 集（与物品/经验球完全隔离，防 despawn 差集误杀） ----

    fn lock_mob_known(
        &self,
    ) -> std::sync::MutexGuard<'_, std::collections::HashMap<u64, HashSet<i32>>> {
        self.mob_known.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn mob_mark_known(&self, conn_id: u64, id: i32) {
        self.lock_mob_known().entry(conn_id).or_default().insert(id);
    }

    pub fn mob_unmark_known(&self, conn_id: u64, id: i32) {
        if let Some(set) = self.lock_mob_known().get_mut(&conn_id) {
            set.remove(&id);
        }
    }

    pub fn mob_is_known(&self, conn_id: u64, id: i32) -> bool {
        self.lock_mob_known()
            .get(&conn_id)
            .map(|s| s.contains(&id))
            .unwrap_or(false)
    }

    pub fn mob_known_ids(&self, conn_id: u64) -> Vec<i32> {
        self.lock_mob_known()
            .get(&conn_id)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }

    fn lock_mob_synced(
        &self,
    ) -> std::sync::MutexGuard<
        '_,
        std::collections::HashMap<u64, std::collections::HashMap<i32, MobSyncedState>>,
    > {
        self.mob_synced.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn mob_synced_state(&self, conn_id: u64, id: i32) -> Option<MobSyncedState> {
        self.lock_mob_synced()
            .get(&conn_id)
            .and_then(|m| m.get(&id))
            .cloned()
    }

    pub(crate) fn mob_set_synced(&self, conn_id: u64, id: i32, state: MobSyncedState) {
        self.lock_mob_synced()
            .entry(conn_id)
            .or_default()
            .insert(id, state);
    }

    /// 死亡即时移除时清掉该条已同步状态（不影响其它生物）。
    pub(crate) fn mob_synced_remove(&self, conn_id: u64, id: i32) {
        if let Some(map) = self.lock_mob_synced().get_mut(&conn_id) {
            map.remove(&id);
        }
    }

    /// 同步层收尾：已发状态只留当前视距内 id（防内存无限增长）。
    pub(crate) fn mob_synced_retain(&self, conn_id: u64, keep: &HashSet<i32>) {
        if let Some(map) = self.lock_mob_synced().get_mut(&conn_id) {
            map.retain(|id, _| keep.contains(id));
        }
    }

    /// 断线清理生物连接态（known + 已同步位置）+ P107 载具乘坐关系（下船）。
    pub(crate) fn mob_forget_conn(&self, conn_id: u64) {
        self.lock_mob_known().remove(&conn_id);
        self.lock_mob_synced().remove(&conn_id);
        self.vehicle_forget_conn(conn_id);
    }

    // ---- 落盘：redb `entities` 整表替换；无 store（legacy）为内存模式 no-op ----

    /// 把当前池整表写盘（结构变更后与现有刷盘点共用同一入口，节流见 tick 的 200-tick 周期）。
    pub fn persist_mobs(&self) {
        let Some(store) = &self.store else { return };
        let records = self
            .mobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .records();
        if let Err(e) = store.save_mobs(&records) {
            warn!("redb mobs save failed seed={} ({e})", self.seed);
        }
    }

    /// 构造时读 `entities` 表：暂存记录 + 把全局分配器抬过最大旧 id。
    /// 分配器不变性：恢复生物沿用原 entity_id（uuid 由 id 派生、跨重启稳定），
    /// 抬高 `next_id` 后同进程新分配（物品/经验球/新生物）永不与恢复条目撞号。
    pub(super) fn load_restored_mob_records(&self) {
        let Some(store) = &self.store else { return };
        match store.load_mobs() {
            Ok(records) => {
                if let Some(max_id) = records.iter().map(|r| r.id).max() {
                    // fetch_max 只增不减；max_id+1 可能溢出时钳到 i32::MAX。
                    let floor = max_id
                        .saturating_add(1)
                        .max(crate::drop_state::FIRST_DROP_ENTITY_ID);
                    let _ = self.next_id.fetch_max(floor, Ordering::SeqCst);
                }
                *self.restored_mobs.lock().unwrap_or_else(|p| p.into_inner()) = records;
            }
            Err(e) => warn!("redb mobs load failed seed={} ({e})", self.seed),
        }
    }

    /// serve 启动时（有世界）把暂存记录按当前支撑面落子。重复调用第二次为 no-op。
    /// 返回成功恢复条数。
    pub fn adopt_persisted_mobs(&self, world: &MutableWorld) -> usize {
        let records: Vec<MobRecord> =
            std::mem::take(&mut *self.restored_mobs.lock().unwrap_or_else(|p| p.into_inner()));
        let mut adopted = 0usize;
        for mut rec in records {
            let (bx, bz, by) = (
                rec.pos.0.floor() as i32,
                rec.pos.2.floor() as i32,
                rec.pos.1.floor() as i32,
            );
            let rest = world.drop_rest_y(bx, bz, by) as f64;
            rec.pos.1 = rest;
            let ok = {
                let mut mobs = self.mobs.lock().unwrap_or_else(|p| p.into_inner());
                mobs.insert_restored(&rec, rest).is_ok()
            };
            if ok {
                adopted += 1;
            } else {
                warn!(
                    "restored mob skipped id={} type={}",
                    rec.id, rec.entity_type_id
                );
            }
        }
        adopted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_world::spec_by_name;
    use mc_world::store::WorldStore;
    use std::sync::Arc;

    fn pig_type() -> i32 {
        spec_by_name("pig").unwrap().entity_type_id
    }

    #[test]
    fn drain_spawn_kill_and_allocator_sharing() {
        let dir = std::env::temp_dir().join(format!("mc-p102-drain-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let drops = DropState::new(dir.clone(), 42);
        drops.set_mobs_enabled(true);
        let world = MutableWorld::new(42);
        // 后台只入队：入队后池仍为空，drain 才落子（与 HTTP handler 同口径）。
        drops.enqueue_mob_command(MobCommand::Spawn {
            entity_type_id: pig_type(),
            anchor: (10.5, 70.0, 10.5),
            baby: false,
            custom_name: Some("Piggie".into()),
        });
        assert_eq!(drops.mob_pending_len(), 1);
        assert!(drops.mob_snapshots().is_empty());
        let (spawned, _) = drops.drain_mob_commands(&world);
        assert_eq!(spawned.len(), 1);
        let id = spawned[0];
        assert_eq!(
            drops.mob_get(id).unwrap().custom_name.as_deref(),
            Some("Piggie")
        );
        // 生物 id 与物品共用分配器：下一个 alloc 必不等于生物 id 且单调递增。
        let item_id = drops.alloc_id();
        assert_ne!(item_id, id);
        assert!(item_id > id);
        // kill-all 只清除不掉落（池清空）。
        drops.enqueue_mob_command(MobCommand::KillAll);
        let (_, killed) = drops.drain_mob_commands(&world);
        assert_eq!(killed, vec![id]);
        assert!(drops.mob_snapshots().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn persisted_mobs_recover_with_allocator_bumped() {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() % 1_000_000_000)
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("mc-p102-persist-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let world = MutableWorld::new(7);
        let store = Arc::new(WorldStore::open(&dir, 7).unwrap());
        {
            let drops = DropState::with_store(dir.clone(), 7, Some(Arc::clone(&store)));
            drops.set_mobs_enabled(true);
            drops.enqueue_mob_command(MobCommand::Spawn {
                entity_type_id: pig_type(),
                anchor: (5.5, 70.0, 5.5),
                baby: false,
                custom_name: None,
            });
            let (spawned, _) = drops.drain_mob_commands(&world);
            assert_eq!(spawned.len(), 1);
            // 伤害后 hp=8 应随恢复保留（结构变更/周期刷盘都走整表替换）。
            drops.apply_mob_damage(spawned[0], 2.0).unwrap();
            drops.persist_mobs();
        }
        {
            // 新进程：构造时分配器已抬过旧生物 id，adopt 后 hp/类型/坐标恢复。
            let drops2 = DropState::with_store(dir.clone(), 7, Some(Arc::clone(&store)));
            drops2.set_mobs_enabled(true);
            let adopted = drops2.adopt_persisted_mobs(&world);
            assert_eq!(adopted, 1);
            let mob = drops2.mob_snapshots()[0].clone();
            assert_eq!(mob.hp, 8.0);
            assert_eq!(mob.entity_type_id, pig_type());
            let fresh = drops2.alloc_id();
            assert!(
                fresh > mob.id,
                "allocator must stay above restored mob ids (fresh={fresh} mob={})",
                mob.id
            );
            // 重复 adopt 无操作。
            assert_eq!(drops2.adopt_persisted_mobs(&world), 0);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mob_known_is_independent_from_item_known() {
        let dir = std::env::temp_dir().join(format!("mc-p102-known-{}", std::process::id()));
        let drops = DropState::new(dir, 1);
        drops.mob_mark_known(9, 1000);
        assert!(drops.mob_is_known(9, 1000));
        assert!(!drops.is_known(9, 1000), "item known must not see mob ids");
        drops.mob_unmark_known(9, 1000);
        assert!(!drops.mob_is_known(9, 1000));
    }
}
