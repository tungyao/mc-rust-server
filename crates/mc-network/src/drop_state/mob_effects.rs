//! drop_state/mob_effects: P94 活跃药水效果的服务端状态与唯一 ticker 推进
//!（只兼容 26.3/777）。
//!
//! - 状态以内存（`DropState::mob_effects`，per-conn）为运行时真相源；P114 起
//!   随既有刷盘时机落盘到 redb 独立 `mob_effects` 表（不改 `players` 记录
//!   v1–v5 / legacy `.dat` v1–v6 布局，旧库缺表/缺键默认无效果）：刷盘点即
//!   背包既有刷盘点——`save_inventory`（拾取/进食/喝药等即时刷盘）、
//!   `save_all_inventories`（60s 周期 + 停服全量）、断线 `unload_inventory`；
//!   登录 `load_inventory` 按存盘 tick 扣离线时长恢复（过期不恢复，见
//!   `mc_world::potion_effects::restored_effects`）。legacy 无 redb 模式退化为
//!   进程内身份键内存兜底（同进程重连可恢复，重启失效，见 `mob_effect_mem`）。
//! - 推进只在全服唯一 50ms ticker 的 `physics_tick` 内（`tick_mob_effects`，
//!   开关关时跳过）；连接侧（饮用/后台施加）只登记状态并立即发 UpdateMobEffect，
//!   **绝不**在连接侧递减剩余时长（P18.1 R1：连接侧绝不 tick）。
//! - 周期结算：Regeneration 每 `50 >> amp` ticks 回 1 HP（钳上限）、
//!   Poison 每 `25 >> amp` ticks 扣 1 HP 且不低于 1 HP（wiki 逐级表，见
//!   `mc_world::potion_effects`）；变化经 hub 补 SetHealth，与 `tick_survival` 同口径。
//! - 到期摘除后经 hub 发 RemoveMobEffect（本人 entity=1；视者用对外实体 id，
//!   无对外实体时只发本人——视者未 spawn 该玩家时其客户端也没有该实体）。
//!   发包组装在 `crate::potion_effects`，本文件只做状态推进与投递编排。
//! - 死亡：`respawn_prepare` 清空该连接全部效果（不补发 Remove——Respawn 后
//!   客户端是新实体，与 vanilla data_kept=0 一致）；断线 `unload_inventory` 同理清除。

use super::DropState;
use mc_world::potion_effects::{ActiveMobEffect, EFFECT_JUMP_BOOST, EFFECT_SLOW_FALLING};
use mc_world::SurvivalState;
use std::sync::atomic::Ordering;

/// 施加结果快照（调用方据 `changed` 决定是否重发 UpdateMobEffect）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AppliedEffect {
    /// 合并后的当前活跃效果（未变化时为既存快照，时长为剩余值）。
    pub snapshot: ActiveMobEffect,
    /// 状态是否发生变化（新建或覆盖）；false = 同级更短/低级被忽略，线包免发。
    pub changed: bool,
    /// 是否为新建条目（此前无同效果）。
    pub created: bool,
}

impl DropState {
    pub(super) fn lock_effects(
        &self,
    ) -> std::sync::MutexGuard<'_, std::collections::HashMap<u64, Vec<ActiveMobEffect>>> {
        self.mob_effects.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// P94：药水效果开关注入（`serve` 按 NetConfig 调用一次；库默认关）。
    pub fn set_potion_effects(&self, enabled: bool) {
        self.potion_effects_enabled.store(enabled, Ordering::Relaxed);
    }

    pub fn potion_effects_enabled(&self) -> bool {
        self.potion_effects_enabled.load(Ordering::Relaxed)
    }

    /// P114：本连接的效果存档身份（稳定 UUID 主键在前、用户名镜像在后），
    /// 与背包/成就同口径；各锁只顺序取快照、从不嵌套持有（避免锁序倒置）。
    /// `user_tag` 已知时（如 `save_all_inventories` 持 tags 锁内）免再锁 tags。
    fn mob_effect_identities(&self, conn_id: u64, user_tag: Option<&str>) -> Vec<String> {
        let uuid = self.lock_uuids().get(&conn_id).cloned();
        let tag = match user_tag {
            Some(t) => Some(t.to_string()),
            None => self.player_tag(conn_id),
        };
        let mut out = Vec::new();
        for id in uuid.into_iter().chain(tag) {
            if !id.is_empty() && !out.contains(&id) {
                out.push(id);
            }
        }
        out
    }

    /// P114：把当前活跃效果快照落盘（redb `mob_effects` 表或 legacy 内存兜底，
    /// 双键镜像）。只在既有背包刷盘点调用（见模块头）；无身份（未 Join）时 no-op。
    /// 空快照同样写入（计数 0），使清除/到期在下个刷盘点覆盖旧快照。
    pub(crate) fn persist_mob_effects(&self, conn_id: u64, user_tag: Option<&str>) {
        let identities = self.mob_effect_identities(conn_id, user_tag);
        if identities.is_empty() {
            return;
        }
        let snapshot = self.active_effects(conn_id);
        let saved_tick = self.tick_count.load(Ordering::Relaxed);
        if let Some(store) = &self.store {
            for identity in &identities {
                if let Err(e) = store.save_mob_effects(identity, saved_tick, &snapshot) {
                    tracing::warn!("redb mob_effects write failed identity={identity} ({e})");
                }
            }
        } else {
            let mut mem = self.mob_effect_mem.lock().unwrap_or_else(|p| p.into_inner());
            for identity in identities {
                mem.insert(identity, (saved_tick, snapshot.clone()));
            }
        }
    }

    /// P114：登录时恢复已存效果（UUID 主键优先、用户名镜像兜底），按全局 tick
    /// 差扣离线时长、过期不恢复；无记录（旧档）为空。恢复结果写入运行时表
    /// （调用方 `load_inventory` 后经 `active_effects` 读到并发包）。
    pub(crate) fn restore_mob_effects(&self, conn_id: u64) -> Vec<ActiveMobEffect> {
        let identities = self.mob_effect_identities(conn_id, None);
        let mut stored: Option<(u64, Vec<ActiveMobEffect>)> = None;
        if let Some(store) = &self.store {
            for identity in &identities {
                match store.load_mob_effects(identity) {
                    Ok(Some(found)) => {
                        stored = Some(found);
                        break;
                    }
                    Ok(None) => {}
                    Err(e) => {
                        tracing::warn!("redb mob_effects load failed identity={identity} ({e})");
                    }
                }
            }
        } else {
            let mem = self.mob_effect_mem.lock().unwrap_or_else(|p| p.into_inner());
            for identity in &identities {
                if let Some(found) = mem.get(identity) {
                    stored = Some(found.clone());
                    break;
                }
            }
        }
        let now = self.tick_count.load(Ordering::Relaxed);
        let restored = match stored {
            Some((saved_tick, effects)) => {
                mc_world::potion_effects::restored_effects(saved_tick, effects, now)
            }
            None => Vec::new(),
        };
        {
            let mut map = self.lock_effects();
            if restored.is_empty() {
                map.remove(&conn_id);
            } else {
                map.insert(conn_id, restored.clone());
            }
        }
        restored
    }

    /// 登记/合并一条效果（不发包；发包由调用方用 `crate::potion_effects` 完成）。
    /// 非法形状（未注册效果 id / amplifier 越界 / duration 为 0 或 < -1）返回 None。
    pub fn apply_mob_effect(
        &self,
        conn_id: u64,
        effect_id: i32,
        amplifier: i32,
        duration: i32,
        flags: i8,
    ) -> Option<AppliedEffect> {
        if mc_world::potion_effects::mob_effect_name(effect_id).is_none() {
            return None;
        }
        if !(0..=255).contains(&amplifier) || duration == 0 || duration < -1 {
            return None;
        }
        let mut map = self.lock_effects();
        let list = map.entry(conn_id).or_default();
        if let Some(existing) = list.iter_mut().find(|e| e.effect_id == effect_id) {
            let changed = existing.merge_incoming(amplifier, duration, flags);
            return Some(AppliedEffect { snapshot: *existing, changed, created: false });
        }
        let fresh = ActiveMobEffect::new(effect_id, amplifier, duration, flags);
        list.push(fresh);
        Some(AppliedEffect { snapshot: fresh, changed: true, created: true })
    }

    /// 摘除一条效果并返回其快照（无此效果返回 None；发包由调用方负责）。
    pub fn remove_mob_effect(&self, conn_id: u64, effect_id: i32) -> Option<ActiveMobEffect> {
        let mut map = self.lock_effects();
        let list = map.get_mut(&conn_id)?;
        let pos = list.iter().position(|e| e.effect_id == effect_id)?;
        let removed = list.remove(pos);
        if list.is_empty() {
            map.remove(&conn_id);
        }
        Some(removed)
    }

    /// 清空该连接全部效果并返回被清快照（按 effect_id 排序；断线/重生内部用）。
    pub fn clear_mob_effects(&self, conn_id: u64) -> Vec<ActiveMobEffect> {
        let mut removed = self.lock_effects().remove(&conn_id).unwrap_or_default();
        removed.sort_by_key(|e| e.effect_id);
        removed
    }

    /// 当前活跃效果快照（按 effect_id 排序；供后台列表与测试）。
    pub fn active_effects(&self, conn_id: u64) -> Vec<ActiveMobEffect> {
        let mut list = self.lock_effects().get(&conn_id).cloned().unwrap_or_default();
        list.sort_by_key(|e| e.effect_id);
        list
    }

    /// 指定效果的当前 amplifier（无则 None；坠落减伤等被动钩子用）。
    pub fn effect_amplifier(&self, conn_id: u64, effect_id: i32) -> Option<i32> {
        self.lock_effects()
            .get(&conn_id)
            .and_then(|l| l.iter().find(|e| e.effect_id == effect_id))
            .map(|e| e.amplifier)
    }

    /// P94 被动钩子：坠落等效距离（Slow Falling 全免、Jump Boost 每级减 1 格；
    /// vanilla 口径：缓慢坠落使落地伤害归零、跳跃提升按 potency 减免）。
    pub fn fall_blocks_after_effects(&self, conn_id: u64, blocks: f64) -> f64 {
        if self.effect_amplifier(conn_id, EFFECT_SLOW_FALLING).is_some() {
            return 0.0;
        }
        match self.effect_amplifier(conn_id, EFFECT_JUMP_BOOST) {
            Some(amp) => (blocks - (amp as f64 + 1.0)).max(0.0),
            None => blocks,
        }
    }

    /// 全服唯一 ticker 内调用：推进全部活跃效果（递减/周期结算/到期摘除）。
    /// 锁序：先只持 effects 锁推进并收集事件，放锁后依次去拿 survival（apply_survival
    /// 内部 survival→inventory）与 hub 克隆发包，与 `tick_furnaces` 同纪律。
    pub(crate) fn tick_mob_effects(&self) {
        // --- pass 1：只持 effects 锁递减，收集到期与周期结算事件 ---
        let mut expired: Vec<(u64, i32)> = Vec::new();
        let mut dues: Vec<(u64, ActiveMobEffect)> = Vec::new();
        {
            let mut map = self.lock_effects();
            let mut empty_conns: Vec<u64> = Vec::new();
            for (conn, list) in map.iter_mut() {
                let mut keep: Vec<ActiveMobEffect> = Vec::with_capacity(list.len());
                for mut e in list.drain(..) {
                    let is_due = {
                        // tick_one 内部先 elapsed+1；periodic_due 看更新后的 elapsed。
                        let dead = e.tick_one();
                        if dead {
                            expired.push((*conn, e.effect_id));
                            continue;
                        }
                        e.periodic_due()
                    };
                    if is_due {
                        dues.push((*conn, e));
                    }
                    keep.push(e);
                }
                if keep.is_empty() {
                    empty_conns.push(*conn);
                } else {
                    *list = keep;
                }
            }
            for conn in empty_conns {
                map.remove(&conn);
            }
        }
        // --- pass 2：周期结算改生存数值（回/扣血各 1 HP），变化者补 SetHealth ---
        if !dues.is_empty() {
            let mut health_changed: Vec<(u64, SurvivalState)> = Vec::new();
            for (conn, e) in &dues {
                let applied = self.apply_survival(*conn, |s| match e.effect_id {
                    mc_world::potion_effects::EFFECT_REGENERATION => s.heal(1.0),
                    mc_world::potion_effects::EFFECT_POISON => {
                        // vanilla：不低于 1 HP（已死亡/1 HP 时无变化）。
                        if s.health > 1.0 {
                            s.health = (s.health - 1.0).max(1.0);
                            true
                        } else {
                            false
                        }
                    }
                    _ => false,
                });
                if let Some((state, true)) = applied {
                    health_changed.push((*conn, state));
                }
            }
            for (conn, state) in health_changed {
                self.unicast_health(conn, &state);
            }
        }
        // --- pass 3：到期发 RemoveMobEffect（本人 + 视者对外 id），无 hub 只记状态 ---
        if !expired.is_empty() {
            let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
            if let Some(hub) = hub.as_ref() {
                for (conn, effect_id) in &expired {
                    crate::potion_effects::send_remove_notify(hub, *conn, *effect_id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_world::potion_effects::{
        EFFECT_POISON, EFFECT_REGENERATION, EFFECT_SLOW_FALLING, EFFECT_SPEED, EFFECT_STRENGTH,
        EFFECT_FLAGS_POTION,
    };
    use std::path::PathBuf;

    fn test_drops(tag: &str) -> DropState {
        let dir = std::env::temp_dir().join(format!("mc-p94-ds-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        DropState::new(dir, mc_world::DEFAULT_SEED)
    }

    fn ensure_survival(ds: &DropState, conn: u64) {
        if ds.survival_state(conn).is_none() {
            ds.load_inventory(conn, &format!("p94-{conn}"));
        }
    }

    #[test]
    fn apply_merges_and_validates_shapes() {
        let ds = test_drops("merge");
        let a = ds
            .apply_mob_effect(1, EFFECT_STRENGTH, 0, 3600, EFFECT_FLAGS_POTION)
            .expect("valid strength");
        assert!(a.changed && a.created);
        assert_eq!(a.snapshot.remaining, 3600);
        // 同级更短：不变化（免发包），快照为既存剩余值。
        let b = ds
            .apply_mob_effect(1, EFFECT_STRENGTH, 0, 1800, EFFECT_FLAGS_POTION)
            .expect("valid shorter");
        assert!(!b.changed && !b.created);
        assert_eq!(b.snapshot.remaining, 3600);
        // 高级覆盖。
        let c = ds
            .apply_mob_effect(1, EFFECT_STRENGTH, 1, 1800, EFFECT_FLAGS_POTION)
            .expect("valid stronger");
        assert!(c.changed && !c.created);
        assert_eq!((c.snapshot.amplifier, c.snapshot.remaining), (1, 1800));
        // 非法形状全拒绝。
        assert!(ds.apply_mob_effect(1, 999, 0, 100, 0x06).is_none(), "unknown effect id");
        assert!(ds.apply_mob_effect(1, EFFECT_SPEED, 256, 100, 0x06).is_none());
        assert!(ds.apply_mob_effect(1, EFFECT_SPEED, -1, 100, 0x06).is_none());
        assert!(ds.apply_mob_effect(1, EFFECT_SPEED, 0, 0, 0x06).is_none());
        assert!(ds.apply_mob_effect(1, EFFECT_SPEED, 0, -2, 0x06).is_none());
        assert!(ds.apply_mob_effect(1, EFFECT_SPEED, 0, -1, 0x06).is_some(), "infinite ok");
        // 列表按 effect_id 排序；摘除/清空语义。
        let list = ds.active_effects(1);
        assert_eq!(list.iter().map(|e| e.effect_id).collect::<Vec<_>>(), vec![EFFECT_SPEED, EFFECT_STRENGTH]);
        assert_eq!(ds.effect_amplifier(1, EFFECT_STRENGTH), Some(1));
        assert!(ds.remove_mob_effect(1, EFFECT_SPEED).is_some());
        assert!(ds.remove_mob_effect(1, EFFECT_SPEED).is_none());
        let cleared = ds.clear_mob_effects(1);
        assert_eq!(cleared.len(), 1);
        assert!(ds.active_effects(1).is_empty());
        let _ = PathBuf::new();
    }

    #[test]
    fn tick_expires_short_effect_and_infinite_survives() {
        let ds = test_drops("expire");
        ds.apply_mob_effect(7, EFFECT_SPEED, 0, 3, EFFECT_FLAGS_POTION).unwrap();
        ds.apply_mob_effect(7, EFFECT_STRENGTH, 0, -1, EFFECT_FLAGS_POTION).unwrap();
        // 未调 ticker 时剩余不变（连接侧绝不 tick 的状态级佐证）。
        assert_eq!(ds.active_effects(7).len(), 2);
        assert_eq!(ds.active_effects(7)[0].remaining, 3);
        ds.tick_mob_effects();
        ds.tick_mob_effects();
        assert_eq!(ds.active_effects(7).len(), 2, "2 ticks: still alive");
        ds.tick_mob_effects();
        let left = ds.active_effects(7);
        assert_eq!(left.len(), 1, "speed must expire on 3rd tick");
        assert_eq!(left[0].effect_id, EFFECT_STRENGTH, "infinite survives");
        for _ in 0..50 {
            ds.tick_mob_effects();
        }
        assert_eq!(ds.active_effects(7).len(), 1);
    }

    #[test]
    fn tick_regeneration_heals_and_poison_floors_at_one() {
        let ds = test_drops("periodic");
        ensure_survival(&ds, 3);
        ds.apply_survival(3, |s| {
            s.health = 10.0;
        });
        // Regeneration II(amp1)：间隔 25 ticks；冲 24 ticks 不应回血，第 25 tick 回 1。
        ds.apply_mob_effect(3, EFFECT_REGENERATION, 1, 900, EFFECT_FLAGS_POTION).unwrap();
        for _ in 0..24 {
            ds.tick_mob_effects();
        }
        assert_eq!(ds.survival_state(3).unwrap().health, 10.0, "no heal before first interval");
        ds.tick_mob_effects();
        assert_eq!(ds.survival_state(3).unwrap().health, 11.0, "heal 1 HP at tick 25");
        // Poison I：间隔 25 ticks，每次 -1 且不破 1 HP。
        ds.remove_mob_effect(3, EFFECT_REGENERATION);
        ds.apply_survival(3, |s| {
            s.health = 2.5;
        });
        ds.apply_mob_effect(3, EFFECT_POISON, 0, 900, EFFECT_FLAGS_POTION).unwrap();
        for _ in 0..25 {
            ds.tick_mob_effects();
        }
        assert_eq!(ds.survival_state(3).unwrap().health, 1.5);
        for _ in 0..25 {
            ds.tick_mob_effects();
        }
        assert_eq!(ds.survival_state(3).unwrap().health, 1.0, "poison floors at 1 HP");
        for _ in 0..50 {
            ds.tick_mob_effects();
        }
        assert_eq!(ds.survival_state(3).unwrap().health, 1.0, "poison cannot kill");
        assert!(!ds.survival_state(3).unwrap().is_dead());
    }

    #[test]
    fn slow_falling_negates_fall_damage_and_jump_boost_reduces() {
        let ds = test_drops("fall");
        ensure_survival(&ds, 5);
        // 无效果：落 10 格 -> floor(10-3)=7。
        let after = ds.apply_fall(5, 10.0).unwrap();
        assert_eq!(after.health, 13.0);
        // Slow Falling：全免。
        ds.apply_survival(5, |s| s.health = 20.0);
        ds.apply_mob_effect(5, EFFECT_SLOW_FALLING, 0, 1800, EFFECT_FLAGS_POTION).unwrap();
        assert_eq!(ds.fall_blocks_after_effects(5, 10.0), 0.0);
        let after = ds.apply_fall(5, 10.0).unwrap();
        assert_eq!(after.health, 20.0, "slow falling negates fall damage");
        // Jump Boost I：等效距离 -1 => 落 10 格按 9 格结算 -> 6 点。
        ds.remove_mob_effect(5, EFFECT_SLOW_FALLING);
        ds.apply_mob_effect(5, mc_world::potion_effects::EFFECT_JUMP_BOOST, 0, 3600, EFFECT_FLAGS_POTION).unwrap();
        assert_eq!(ds.fall_blocks_after_effects(5, 10.0), 9.0);
        ds.apply_survival(5, |s| s.health = 20.0);
        let after = ds.apply_fall(5, 10.0).unwrap();
        assert_eq!(after.health, 14.0);
    }

    #[test]
    fn p114_effects_persist_across_redb_restart_and_expire_offline() {
        use std::sync::Arc;
        let dir = std::env::temp_dir().join(format!("mc-p114-ds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let seed = 114;
        let uuid = "22222222-2222-4222-8222-222222222222";
        let store = Arc::new(mc_world::store::WorldStore::open(&dir, seed).unwrap());
        // 第一进程：登录 -> 施加 strength(3600)/speed(50) -> 断线刷盘（既有落点）。
        let ds1 = DropState::with_store(dir.clone(), seed, Some(Arc::clone(&store)));
        ds1.load_inventory_with_uuid(1, "Alice", uuid);
        ds1.apply_mob_effect(1, EFFECT_STRENGTH, 0, 3600, EFFECT_FLAGS_POTION).unwrap();
        ds1.apply_mob_effect(1, EFFECT_SPEED, 0, 50, EFFECT_FLAGS_POTION).unwrap();
        ds1.unload_inventory(1, "Alice");
        assert!(ds1.active_effects(1).is_empty(), "unload must clear runtime table");
        // 重启（新 DropState 同 store）：直接重进应全额恢复（tick 基线同为 0）。
        drop(ds1);
        let ds2 = DropState::with_store(dir.clone(), seed, Some(Arc::clone(&store)));
        ds2.load_inventory_with_uuid(2, "Alice", uuid);
        let back = ds2.active_effects(2);
        assert_eq!(back.len(), 2, "both effects must survive redb restart: {back:?}");
        assert_eq!(back[0].remaining, 50);
        assert_eq!(back[1].remaining, 3600);
        // 断线 30 ticks（服务端在线、全局 tick 推进）后重进：剩余同步扣减。
        ds2.unload_inventory(2, "Alice");
        ds2.tick_count.fetch_add(30, std::sync::atomic::Ordering::Relaxed);
        ds2.load_inventory_with_uuid(3, "Alice", uuid);
        let back = ds2.active_effects(3);
        assert_eq!(back[0].remaining, 20, "speed must lose 30 offline ticks");
        assert_eq!(back[1].remaining, 3570, "strength must lose 30 offline ticks");
        // 再离线 100 ticks：speed(20) 过期不恢复，strength 仍剩 3470。
        ds2.unload_inventory(3, "Alice");
        ds2.tick_count.fetch_add(100, std::sync::atomic::Ordering::Relaxed);
        ds2.load_inventory_with_uuid(4, "Alice", uuid);
        let back = ds2.active_effects(4);
        assert_eq!(back.len(), 1, "expired speed must not restore: {back:?}");
        assert_eq!((back[0].effect_id, back[0].remaining), (EFFECT_STRENGTH, 3470));
        // 从未有过效果的旧档身份：无记录为空（兼容），不断线。
        ds2.load_inventory_with_uuid(9, "OldTimer", "33333333-3333-4333-8333-333333333333");
        assert!(ds2.active_effects(9).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn p114_legacy_memory_fallback_restores_within_same_process() {
        let ds = test_drops("legacy-persist");
        let uuid = "44444444-4444-4444-8444-444444444444";
        ds.load_inventory_with_uuid(1, "Bob", uuid);
        ds.apply_mob_effect(1, EFFECT_STRENGTH, 0, 3600, EFFECT_FLAGS_POTION).unwrap();
        ds.save_inventory(1, "Bob"); // 既有即时刷盘点同落快照
        ds.unload_inventory(1, "Bob");
        ds.load_inventory_with_uuid(2, "Bob", uuid);
        let back = ds.active_effects(2);
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].effect_id, EFFECT_STRENGTH);
    }

    #[test]
    fn potion_effects_switch_defaults_off_and_toggles() {
        let ds = test_drops("switch");
        assert!(!ds.potion_effects_enabled(), "library default must stay off (legacy packet streams)");
        ds.set_potion_effects(true);
        assert!(ds.potion_effects_enabled());
        ds.set_potion_effects(false);
        assert!(!ds.potion_effects_enabled());
    }
}
