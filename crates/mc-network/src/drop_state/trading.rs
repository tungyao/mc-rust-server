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
    /// 非村民调用亦安全：无记录即空操作）。
    pub(crate) fn forget_trade_state(&self, villager_id: i32) {
        self.trade_runtime
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|(id, _), _| *id != villager_id);
        self.trade_meta
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&villager_id);
        if let Some(store) = &self.store {
            if let Err(e) = store.delete_trade_state(villager_id) {
                warn!("redb trade_states delete failed villager={villager_id} ({e})");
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
            if let Some(body) = crate::login_route::merchant::build_merchant_offers_body(self, villager_id) {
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
}
