//! drop_state/trading: P108 交易会话与使用次数/库存的服务端权威状态（只兼容 26.3/777）。
//! P121：每村民状态（uses/stock/special_price/demand + 补货元数据）落 redb 独立
//! `trade_states` 表、重启恢复；补货只由全服唯一 ticker 的 `tick_trade_restocks`
//! 按全局 tick 计数推进（无墙钟、无自建计时器，跳 tick 快进同样正确）。
//!
//! 与 P102 生物池同范式：admin 线程只经 `DropState` 的 Mutex 写入会话/开关
//! （或经 `BroadcastHub::unicast` 入队发包），绝不直写玩家 socket。
//! 可变部分按 (村民 entity_id, 报价下标) 存 `TradeUseState`，规格表来自
//! `mc_world::trading` 的项目简化价目表；断线只清会话，不重置使用次数/库存。
//!
//! 落盘纪律（仿 P114 `mob_effects` 独立表先例）：
//! - 交易成功在结算线程即时单键落盘（`trade_record_success` 内，与调用方既有
//!   `save_inventory` 即时刷盘同点，**不另开 ticker 事务**）；补货在 ticker 内
//!   落盘该村民快照。每次落盘是一个 redb 写事务（单键覆盖）。
//! - P130 声望独立同纪律：逐人声望进 `trade_reputations` 表（键
//!   `rep|<entity>|<identity>`），只在交易成功（+2）与玩家亲手击杀（−20）时
//!   单键即时写（UUID/用户名双键镜像，与背包/效果身份口径一致）；正式逐人
//!   报价/结算经 `trade_record_success_for_conn` 同步推进，不另开 ticker 事务。
//! - legacy 无 store 模式：运行态 map 本身即同进程真相（重连不丢，重启失效），
//!   与 mob_effects 的 legacy 内存兜底同口径。
//! - 锁序恒为 trade_runtime → trade_meta（快照先克隆后放锁再做 IO）。

use super::DropState;
use mc_world::{TradeRestockMeta, TradeSpec, TradeUseState, VillagerTradeSnapshot};
use std::sync::atomic::Ordering;
use tracing::warn;

impl DropState {
    /// `serve()` 从 `NetConfig.with_trading` 一次性注入；默认关，旧包流不变。
    pub fn set_trading_enabled(&self, enabled: bool) {
        self.trading_enabled.store(enabled, Ordering::Relaxed);
    }

    pub fn trading_enabled(&self) -> bool {
        self.trading_enabled.load(Ordering::Relaxed)
    }

    /// 右键村民/后台开窗时登记 per-conn 交易会话（conn → 村民 entity_id）。
    pub fn trade_session_set(&self, conn_id: u64, villager_id: i32) {
        self.trade_sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(conn_id, villager_id);
    }

    pub fn trade_session(&self, conn_id: u64) -> Option<i32> {
        self.trade_sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&conn_id)
            .copied()
    }

    pub fn trade_session_clear(&self, conn_id: u64) {
        self.trade_sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&conn_id);
    }

    /// 当前 (村民, 下标) 的可变状态；首次访问按规格初始化
    /// （uses=0、stock=表值、demand=规格初值、special_price=0；旧库无落盘记录同此）。
    pub fn trade_use_state(&self, villager_id: i32, index: usize, spec: &TradeSpec) -> TradeUseState {
        self.trade_runtime
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry((villager_id, index))
            .or_insert_with(|| TradeUseState::new(spec))
            .clone()
    }

    /// 一次成功交易后推进次数/库存并即时落盘（只由连接侧权威线程调用；
    /// demand 不在此改——按 wiki 口径在补货时更新，见 `TradeUseState::apply_restock`）。
    pub fn trade_record_success(&self, villager_id: i32, index: usize, spec: &TradeSpec) {
        {
            let mut map = self.trade_runtime.lock().unwrap_or_else(|p| p.into_inner());
            map.entry((villager_id, index))
                .or_insert_with(|| TradeUseState::new(spec))
                .record_success();
        }
        self.persist_trade_state(villager_id);
    }

    // --- P130：per (村民, 玩家身份) 声望（独立表 `trade_reputations`） ---

    /// 本连接的声望身份集（稳定 UUID 主键在前、用户名镜像在后，与背包/
    /// `mob_effects` 同口径；各锁只顺序取快照不嵌套）。未 Join（无身份）为空。
    fn trade_reputation_identities(&self, conn_id: u64) -> Vec<String> {
        let uuid = self.lock_uuids().get(&conn_id).cloned();
        let tag = self.player_tag(conn_id);
        let mut out = Vec::new();
        for id in uuid.into_iter().chain(tag) {
            if !id.is_empty() && !out.contains(&id) {
                out.push(id);
            }
        }
        out
    }

    /// 某 (村民, 身份) 的当前声望（无记录 = 0；空身份 = 0）。
    pub fn trade_reputation(&self, villager_id: i32, identity: &str) -> i32 {
        if identity.is_empty() {
            return 0;
        }
        self.trade_reputations
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&(villager_id, identity.to_string()))
            .copied()
            .unwrap_or(0)
    }

    /// 本连接对某村民的声望（按 UUID→用户名镜像依次查首个命中；无命中 = 0）。
    pub fn trade_reputation_for_conn(&self, conn_id: u64, villager_id: i32) -> i32 {
        let identities = self.trade_reputation_identities(conn_id);
        if identities.is_empty() {
            return 0;
        }
        let map = self.trade_reputations.lock().unwrap_or_else(|p| p.into_inner());
        identities
            .iter()
            .find_map(|id| map.get(&(villager_id, id.clone())).copied())
            .unwrap_or(0)
    }

    /// 声望落盘（单键即时写；legacy 模式运行态即真相源，no-op；失败只告警，
    /// 运行态已更新，不断线——与 trade_states 落盘纪律同口径）。
    fn persist_trade_reputation(&self, villager_id: i32, identities: &[String], reputation: i32) {
        let Some(store) = &self.store else { return };
        for identity in identities {
            if let Err(e) = store.save_villager_reputation(villager_id, identity, reputation) {
                warn!("redb trade_reputations write failed villager={villager_id} identity={identity} ({e})");
            }
        }
    }

    /// 在某 (村民, 身份) 声望上施加增量并落盘，返回新声望（钳制见 mc_world）。
    /// 空身份不写任何行并返回 0（不伪造归因）。
    pub fn trade_reputation_adjust(&self, villager_id: i32, identity: &str, delta: i32) -> i32 {
        if identity.is_empty() {
            return 0;
        }
        let next = mc_world::apply_reputation_delta(self.trade_reputation(villager_id, identity), delta);
        self.trade_reputations
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert((villager_id, identity.to_string()), next);
        self.persist_trade_reputation(villager_id, &[identity.to_string()], next);
        next
    }

    /// 在本连接对某村民的声望上施加增量并双键镜像落盘，返回新声望。
    /// 无身份（未 Join）不写行、返回 0。
    pub fn trade_reputation_adjust_for_conn(&self, conn_id: u64, villager_id: i32, delta: i32) -> i32 {
        let identities = self.trade_reputation_identities(conn_id);
        if identities.is_empty() {
            return 0;
        }
        let current = {
            let map = self.trade_reputations.lock().unwrap_or_else(|p| p.into_inner());
            identities
                .iter()
                .find_map(|id| map.get(&(villager_id, id.clone())).copied())
                .unwrap_or(0)
        };
        let next = mc_world::apply_reputation_delta(current, delta);
        {
            let mut map = self.trade_reputations.lock().unwrap_or_else(|p| p.into_inner());
            for id in &identities {
                map.insert((villager_id, id.clone()), next);
            }
        }
        self.persist_trade_reputation(villager_id, &identities, next);
        next
    }

    /// 一次成功交易后推进全局次数/库存**并**抬本连接的逐人声望（+2）。
    /// 正式结算路径（`handle_select_trade`）专用：价格先以旧声望结算，
    /// 本函数在扣款成功之后才调用，故失败交易永不虚增声望；
    /// 无连接身份时只推进全局项（声望侧 no-op）。
    pub fn trade_record_success_for_conn(&self, villager_id: i32, index: usize, spec: &TradeSpec, conn_id: u64) {
        self.trade_record_success(villager_id, index, spec);
        self.trade_reputation_adjust_for_conn(conn_id, villager_id, mc_world::REPUTATION_TRADE_DELTA);
    }

    /// 运行态条目数（后台 GET /api/trades 与单测诊断用）。
    pub fn trade_runtime_len(&self) -> usize {
        self.trade_runtime
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .len()
    }

    /// P121：某村民补货元数据（无记录 = 从未补货）。
    pub fn trade_restock_meta(&self, villager_id: i32) -> TradeRestockMeta {
        self.trade_meta
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&villager_id)
            .copied()
            .unwrap_or_default()
    }

    /// P121：收集某村民全量快照（未触达报价补默认态；克隆后放锁，IO 不占锁）。
    fn trade_snapshot(&self, villager_id: i32) -> VillagerTradeSnapshot {
        let specs = mc_world::villager_trade_specs();
        let offers: Vec<TradeUseState> = specs
            .iter()
            .enumerate()
            .map(|(i, spec)| self.trade_use_state(villager_id, i, spec))
            .collect();
        let meta = self.trade_restock_meta(villager_id);
        VillagerTradeSnapshot {
            saved_tick: self.tick_count.load(Ordering::Relaxed),
            last_restock_tick: meta.last_restock_tick,
            restocks_today: meta.restocks_today,
            offers,
        }
    }

    /// P121：单键即时落盘（redb 模式；legacy 模式运行态即真相源，no-op）。
    /// 调用点只有交易成功与 ticker 补货两处，均不新开 ticker 事务。
    pub fn persist_trade_state(&self, villager_id: i32) {
        let Some(store) = &self.store else { return };
        let snapshot = self.trade_snapshot(villager_id);
        if let Err(e) = store.save_trade_state(villager_id, &snapshot) {
            warn!("redb trade_states write failed villager={villager_id} ({e})");
        }
    }

    /// P121：村民被清除/死亡时清运行态并删落盘记录（防同 id 孤儿状态残留；
    /// 非村民调用亦安全：无记录即空操作）。P130：同点连带删该村民全部逐人
    /// 声望行（运行态 + `trade_reputations` 表前缀行），与 records 同生命周期。
    pub(crate) fn forget_trade_state(&self, villager_id: i32) {
        self.trade_runtime
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|(id, _), _| *id != villager_id);
        self.trade_meta
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&villager_id);
        self.trade_reputations
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|(id, _), _| *id != villager_id);
        if let Some(store) = &self.store {
            if let Err(e) = store.delete_trade_state(villager_id) {
                warn!("redb trade_states delete failed villager={villager_id} ({e})");
            }
            if let Err(e) = store.delete_villager_reputations(villager_id) {
                warn!("redb trade_reputations delete failed villager={villager_id} ({e})");
            }
        }
    }

    /// P121：全服唯一 ticker 内调用——工作时段内、至少一条报价耗尽、且补货窗口
    /// （每日 2 次 + 第二次冷却 + 10 分钟重置，见 `TradeRestockMeta`）允许的村民补货。
    /// 只用全局 tick 计数判冷却、世界时间 tick 判时段：跳 tick 快进（一拍跨过
    /// 冷却）同样正确，连接侧绝不推进。补货后经 hub 给正开着该村民交易窗的
    /// 玩家补发全量 offers（价格在补货时变化，wiki 口径）；无 hub 只记状态。
    pub(crate) fn tick_trade_restocks(&self) {
        if !self.trading_enabled() {
            return;
        }
        let specs = mc_world::villager_trade_specs();
        if specs.is_empty() {
            return;
        }
        let now_tick = self.tick_count.load(Ordering::Relaxed);
        let day_tick = self.world_time().tick();
        if !TradeRestockMeta::in_work_window(day_tick) {
            return;
        }
        let villagers: Vec<i32> = self
            .mob_snapshots()
            .into_iter()
            .filter(|m| mc_world::is_villager(m.entity_type_id))
            .map(|m| m.id)
            .collect();
        let mut restocked: Vec<i32> = Vec::new();
        for villager_id in villagers {
            let any_exhausted = specs
                .iter()
                .enumerate()
                .any(|(i, spec)| self.trade_use_state(villager_id, i, spec).exhausted(spec));
            if !any_exhausted {
                continue;
            }
            if !self.trade_restock_meta(villager_id).can_restock_at(now_tick, day_tick) {
                continue;
            }
            {
                let mut map = self.trade_runtime.lock().unwrap_or_else(|p| p.into_inner());
                for (i, spec) in specs.iter().enumerate() {
                    map.entry((villager_id, i))
                        .or_insert_with(|| TradeUseState::new(spec))
                        .apply_restock(spec);
                }
            }
            {
                let mut meta = self.trade_meta.lock().unwrap_or_else(|p| p.into_inner());
                meta.entry(villager_id).or_default().record_restock(now_tick);
            }
            self.persist_trade_state(villager_id);
            restocked.push(villager_id);
        }
        if restocked.is_empty() {
            return;
        }
        let sessions: Vec<(u64, i32)> = self
            .trade_sessions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|(_, villager)| restocked.contains(villager))
            .map(|(conn, villager)| (*conn, *villager))
            .collect();
        if sessions.is_empty() {
            return;
        }
        let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let Some(hub) = hub else { return };
        for (conn, villager_id) in sessions {
            // P130：补货后按各会话连接的逐人声望分别重建 offers（同村民不同价）。
            if let Some(body) = crate::login_route::merchant::build_merchant_offers_body_for_conn(self, villager_id, conn) {
                hub.unicast(conn, mc_protocol::packets::PLAY_MERCHANT_OFFERS_S2C_ID, body);
            }
        }
    }

    pub(crate) fn trade_forget_conn(&self, conn_id: u64) {
        self.trade_session_clear(conn_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn spawn_villager(ds: &DropState) -> i32 {
        ds.enqueue_mob_command(mc_world::MobCommand::Spawn {
            entity_type_id: mc_world::villager_entity_type_id(),
            anchor: (0.5, 70.0, 0.5),
            baby: false,
            custom_name: None,
        });
        let world = mc_world::MutableWorld::new(7);
        ds.drain_mob_commands(&world).0[0]
    }

    #[test]
    fn session_and_runtime_are_independent_per_conn_and_mob() {
        let dir = std::env::temp_dir().join(format!("mc-p108-trade-{}", std::process::id()));
        let ds = DropState::new(dir.clone(), 7);
        assert!(!ds.trading_enabled());
        ds.set_trading_enabled(true);
        assert!(ds.trading_enabled());
        ds.trade_session_set(11, 1000);
        ds.trade_session_set(12, 1001);
        assert_eq!(ds.trade_session(11), Some(1000));
        ds.trade_forget_conn(11);
        assert_eq!(ds.trade_session(11), None);
        assert_eq!(ds.trade_session(12), Some(1001));
        let specs = mc_world::villager_trade_specs();
        let a = ds.trade_use_state(1001, 0, &specs[0]);
        assert_eq!(a.uses, 0);
        ds.trade_record_success(1001, 0, &specs[0]);
        let b = ds.trade_use_state(1001, 0, &specs[0]);
        assert_eq!(b.uses, 1);
        assert_eq!(b.stock, specs[0].stock - 1);
        let other = ds.trade_use_state(1001, 1, &specs[1]);
        assert_eq!(other.uses, 0, "different offer index must not share state");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// P121：交易消耗 → 即时落盘 → 新 DropState（同 redb store）恢复 uses/stock；
    /// 旧库无记录默认满库存。
    #[test]
    fn trade_state_persists_across_restart_and_old_db_defaults_full() {
        let dir = std::env::temp_dir().join(format!("mc-p121-restart-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Arc::new(mc_world::store::WorldStore::open(&dir, 7).unwrap());
        let specs = mc_world::villager_trade_specs();
        let id;
        {
            let ds = DropState::with_store(dir.clone(), 7, Some(Arc::clone(&store)));
            ds.set_mobs_enabled(true);
            ds.set_trading_enabled(true);
            id = spawn_villager(&ds);
            // 旧库兼容：全新村民满库存、零使用、初值 demand。
            let fresh = ds.trade_use_state(id, 0, &specs[0]);
            assert_eq!((fresh.uses, fresh.stock, fresh.demand), (0, specs[0].stock, specs[0].demand));
            for _ in 0..3 {
                ds.trade_record_success(id, 0, &specs[0]);
            }
            // record_success 内已即时落盘：不经任何刷盘点、直查 store 应可见。
            let saved = store.load_trade_state(id).unwrap().expect("instant persist on trade success");
            assert_eq!(saved.offers[0].uses, 3);
            assert_eq!(saved.offers[0].stock, specs[0].stock - 3);
        }
        {
            // 重启（新 DropState 同 store）：恢复交易消耗（含另一条报价的默认满库存）。
            let ds2 = DropState::with_store(dir.clone(), 7, Some(Arc::clone(&store)));
            let back = ds2.trade_use_state(id, 0, &specs[0]);
            assert_eq!((back.uses, back.stock), (3, specs[0].stock - 3), "uses/stock must survive restart");
            assert_eq!(back.demand, specs[0].demand);
            let other = ds2.trade_use_state(id, 1, &specs[1]);
            assert_eq!((other.uses, other.stock), (0, specs[1].stock));
            // 从未出现过的 entity_id（旧存档村民）：默认满库存，不报错。
            let ghost = ds2.trade_use_state(999_999, 0, &specs[0]);
            assert_eq!((ghost.uses, ghost.stock), (0, specs[0].stock));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// P121：补货冷却前后状态——时段外不补、冷却内不补、冷却到期补、每日上限与窗口重置。
    /// 全程只推进全局 tick 计数 + 世界时间 tick（ticker 快进同口径）。
    #[test]
    fn restock_respects_work_window_cooldown_and_daily_limit() {
        let dir = std::env::temp_dir().join(format!("mc-p121-restock-{}", std::process::id()));
        let ds = DropState::new(dir.clone(), 7);
        ds.set_mobs_enabled(true);
        ds.set_trading_enabled(true);
        let time = Arc::new(mc_world::world_time::WorldTimeState::default());
        ds.set_world_time(Arc::clone(&time));
        let id = spawn_villager(&ds);
        let specs = mc_world::villager_trade_specs();
        let exhaust = |ds: &DropState| {
            // spec0 上限 12：打满任一报价即触发补货需求。
            let cur = ds.trade_use_state(id, 0, &specs[0]).uses;
            for _ in cur..specs[0].max_uses {
                ds.trade_record_success(id, 0, &specs[0]);
            }
            assert!(ds.trade_use_state(id, 0, &specs[0]).exhausted(&specs[0]));
        };

        // 1) 夜里（时段外）：tick 不补货。
        exhaust(&ds);
        time.set_tick(1_000);
        ds.tick_count.store(10_000, Ordering::Relaxed);
        ds.tick_trade_restocks();
        assert!(ds.trade_use_state(id, 0, &specs[0]).exhausted(&specs[0]), "no restock outside work window");

        // 2) 工作时段到达：首次补货即时生效（uses/stock 复位、demand 按公式更新）。
        time.set_tick(3_000);
        let demand_before = ds.trade_use_state(id, 0, &specs[0]).demand;
        ds.tick_trade_restocks();
        let after = ds.trade_use_state(id, 0, &specs[0]);
        assert_eq!((after.uses, after.stock), (0, specs[0].stock));
        assert_eq!(after.demand, demand_before + 24, "12 purchases: -0 remaining +2*12");
        assert_eq!(ds.trade_restock_meta(id).restocks_today, 1);

        // 3) 冷却未过（100 ticks 后再次耗尽）：不补。
        exhaust(&ds);
        ds.tick_count.store(10_100, Ordering::Relaxed);
        ds.tick_trade_restocks();
        assert!(ds.trade_use_state(id, 0, &specs[0]).exhausted(&specs[0]), "second restock blocked by cooldown");

        // 4) 跳 tick 快进越过 2400 冷却：同口径一拍补货成功（第二次）。
        ds.tick_count.store(10_000 + mc_world::RESTOCK_SECOND_COOLDOWN_TICKS, Ordering::Relaxed);
        ds.tick_trade_restocks();
        assert!(!ds.trade_use_state(id, 0, &specs[0]).exhausted(&specs[0]));
        assert_eq!(ds.trade_restock_meta(id).restocks_today, 2);

        // 5) 当日上限 2 已满：冷却过后仍不补（窗口未重置）。
        exhaust(&ds);
        ds.tick_count.store(10_000 + mc_world::RESTOCK_SECOND_COOLDOWN_TICKS * 2, Ordering::Relaxed);
        ds.tick_trade_restocks();
        assert!(ds.trade_use_state(id, 0, &specs[0]).exhausted(&specs[0]), "daily cap blocks third restock");

        // 6) 距上次补货逾 10 分钟（12000 ticks）窗口重置：可再次补货。
        let last = ds.trade_restock_meta(id).last_restock_tick.unwrap();
        ds.tick_count.store(last + mc_world::RESTOCK_RESET_TICKS, Ordering::Relaxed);
        time.set_tick(4_000);
        ds.tick_trade_restocks();
        assert!(!ds.trade_use_state(id, 0, &specs[0]).exhausted(&specs[0]), "window reset allows restock");
        assert_eq!(ds.trade_restock_meta(id).restocks_today, 1, "reset count restarts at 1");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn forget_trade_state_clears_runtime_meta_and_store() {
        let dir = std::env::temp_dir().join(format!("mc-p121-forget-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Arc::new(mc_world::store::WorldStore::open(&dir, 7).unwrap());
        let ds = DropState::with_store(dir.clone(), 7, Some(Arc::clone(&store)));
        ds.set_mobs_enabled(true);
        let id = spawn_villager(&ds);
        let specs = mc_world::villager_trade_specs();
        ds.trade_record_success(id, 0, &specs[0]);
        assert!(store.load_trade_state(id).unwrap().is_some());
        ds.forget_trade_state(id);
        assert!(store.load_trade_state(id).unwrap().is_none());
        let fresh = ds.trade_use_state(id, 0, &specs[0]);
        assert_eq!((fresh.uses, fresh.stock), (0, specs[0].stock), "forgotten state restarts full");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// P130：交易成功（for_conn 路径）逐人 +2；3 笔后声望 6、下一次报价
    /// 变便宜（spec0 基准价 4 → 3）；无身份连接不虚增；双玩家价格分离。
    #[test]
    fn p130_trade_success_raises_own_reputation_and_cheapens_next_quote() {
        let dir = std::env::temp_dir().join(format!("mc-p130-trade-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ds = DropState::new(dir.clone(), 7);
        ds.set_mobs_enabled(true);
        ds.set_trading_enabled(true);
        let id = spawn_villager(&ds);
        let specs = mc_world::villager_trade_specs();
        ds.load_inventory_with_uuid(41, "Alice", "uuid-alice");
        ds.load_inventory_with_uuid(42, "Bob", "uuid-bob");

        let price_for = |conn: u64| {
            let rep = ds.trade_reputation_for_conn(conn, id);
            let st = ds.trade_use_state(id, 0, &specs[0]);
            mc_world::effective_cost_a_count_with_reputation(&specs[0], &st, rep)
        };
        assert_eq!(price_for(41), 4, "fresh reputation 0 pays base price");
        for _ in 0..3 {
            ds.trade_record_success_for_conn(id, 0, &specs[0], 41);
        }
        assert_eq!(ds.trade_reputation_for_conn(41, id), 6, "3 successful trades: +2 each");
        assert_eq!(ds.trade_reputation_for_conn(42, id), 0, "other player untouched");
        assert_eq!(price_for(41), 3, "next quote cheaper at rep 6 (special -1)");
        assert_eq!(price_for(42), 4, "same villager, different player, different price");
        // 全局交易计数照常推进（所有玩家共享 uses/stock）。
        assert_eq!(ds.trade_use_state(id, 0, &specs[0]).uses, 3);
        // 无连接身份（未 Join）：只推进全局项，不伪造声望行。
        ds.trade_record_success_for_conn(id, 1, &specs[1], 999);
        assert_eq!(ds.trade_reputation_for_conn(999, id), 0);
        assert_eq!(ds.trade_reputation(id, ""), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// P130：亲手击杀 −20（归因到击杀连接身份）；随后村民删除（Kill 命令 /
    /// forget）连带清其全部逐人声望行且落盘同步删除、其它村民不受影响。
    #[test]
    fn p130_kill_delta_and_villager_removal_clears_all_reputations() {
        let dir = std::env::temp_dir().join(format!("mc-p130-forget-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Arc::new(mc_world::store::WorldStore::open(&dir, 7).unwrap());
        let ds = DropState::with_store(dir.clone(), 7, Some(Arc::clone(&store)));
        ds.set_mobs_enabled(true);
        let id = spawn_villager(&ds);
        let other = spawn_villager(&ds);
        ds.load_inventory_with_uuid(41, "Alice", "uuid-alice");
        ds.load_inventory_with_uuid(42, "Bob", "uuid-bob");
        assert_eq!(ds.trade_reputation_adjust_for_conn(41, id, 6), 6);
        assert_eq!(
            ds.trade_reputation_adjust_for_conn(41, id, mc_world::REPUTATION_KILL_DELTA),
            -14,
            "hand kill: 6 - 20 = -14 for the killer only"
        );
        assert_eq!(ds.trade_reputation_for_conn(42, id), 0, "kill attribution must not leak to others");
        assert_eq!(store.load_villager_reputation(id, "uuid-alice").unwrap(), Some(-14));
        ds.trade_reputation_adjust(other, "alice", 10);

        // 村民被 Kill 命令清除 → forget 点连带清运行态与落盘声望行。
        ds.enqueue_mob_command(mc_world::MobCommand::Kill { id });
        let world = mc_world::MutableWorld::new(7);
        let (_, killed) = ds.drain_mob_commands(&world);
        assert_eq!(killed, vec![id]);
        assert_eq!(ds.trade_reputation_for_conn(41, id), 0, "dead villager rows cleared");
        assert_eq!(store.load_villager_reputation(id, "uuid-alice").unwrap(), None);
        assert_eq!(store.load_villager_reputation(id, "Alice").unwrap(), None, "mirror key cleared too");
        assert_eq!(
            store.load_villager_reputation(other, "alice").unwrap(),
            Some(10),
            "other villager reputation untouched"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// P130：重启恢复——新 DropState（同 store）读回逐人声望；旧库无声望行
    /// 时默认 0（与 trade_states v1 共存，见 store 层测试）。
    #[test]
    fn p130_reputation_survives_restart() {
        let dir = std::env::temp_dir().join(format!("mc-p130-restart-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Arc::new(mc_world::store::WorldStore::open(&dir, 7).unwrap());
        let id;
        {
            let ds = DropState::with_store(dir.clone(), 7, Some(Arc::clone(&store)));
            ds.set_mobs_enabled(true);
            id = spawn_villager(&ds);
            ds.load_inventory_with_uuid(41, "Alice", "uuid-alice");
            for _ in 0..5 {
                ds.trade_reputation_adjust_for_conn(41, id, mc_world::REPUTATION_TRADE_DELTA);
            }
            assert_eq!(ds.trade_reputation_for_conn(41, id), 10);
        }
        {
            let ds2 = DropState::with_store(dir.clone(), 7, Some(Arc::clone(&store)));
            ds2.load_inventory_with_uuid(43, "Alice", "uuid-alice");
            assert_eq!(ds2.trade_reputation_for_conn(43, id), 10, "reputation must survive restart");
            ds2.load_inventory_with_uuid(44, "Carol", "uuid-carol");
            assert_eq!(ds2.trade_reputation_for_conn(44, id), 0, "newcomer defaults to 0");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// P130：玩家近战致死路径——非致死不记击杀声望；致死时先记 −20 归因
    /// （池层顺序）再随死亡清理删行，mob 与声望行都不留孤儿。
    #[test]
    fn p130_player_lethal_damage_cleans_reputation_rows_on_death() {
        let dir = std::env::temp_dir().join(format!("mc-p130-kill-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Arc::new(mc_world::store::WorldStore::open(&dir, 7).unwrap());
        let ds = DropState::with_store(dir.clone(), 7, Some(Arc::clone(&store)));
        ds.set_mobs_enabled(true);
        let id = spawn_villager(&ds);
        ds.load_inventory_with_uuid(41, "Alice", "uuid-alice");
        ds.trade_reputation_adjust_for_conn(41, id, 6);
        let hit = ds.apply_mob_damage_by_player(id, 1.0, 41).unwrap();
        assert!(!hit.died);
        assert_eq!(ds.trade_reputation_for_conn(41, id), 6, "non-lethal hit must not apply kill delta");
        let lethal = ds.apply_mob_damage_by_player(id, 999.0, 41).unwrap();
        assert!(lethal.died);
        assert!(ds.mob_get(id).is_none());
        assert_eq!(ds.trade_reputation_for_conn(41, id), 0, "dead villager reputation rows are cleaned");
        assert_eq!(store.load_villager_reputation(id, "uuid-alice").unwrap(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
