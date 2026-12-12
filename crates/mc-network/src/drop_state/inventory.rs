//! drop_state/inventory: 背包/身份/known 视距集与共享注入器（只兼容 26.3/777）。
//!
//! Join 读盘/断线刷盘/周期刷盘（UUID 主键 + 用户名兼容镜像）+ 工具附魔 +
//! `known` 视距集 + hub/cache/worldtime/会话落盘开关注入器（`pub`，外部 API 不变）。

use super::DropState;
use crate::broadcast::BroadcastHub;
use crate::chunk_cache::ChunkCache;
use mc_world::PlayerInventory;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tracing::warn;

impl DropState {
    /// P22：注入生长广播 hub（`serve` 在配置齐备时调用一次；测试可直接调）。
    pub fn set_hub(&self, hub: Arc<BroadcastHub>) {
        *self.hub.lock().unwrap_or_else(|p| p.into_inner()) = Some(hub);
    }

    /// P22：注入生长缓存失效用 cache（同上）。
    pub fn set_cache(&self, cache: Arc<ChunkCache>) {
        *self.cache.lock().unwrap_or_else(|p| p.into_inner()) = Some(cache);
    }

    /// P54 A6：注入全局时间/天气状态（与 admin 共用同一 Arc）。
    pub fn set_world_time(&self, time: Arc<mc_world::world_time::WorldTimeState>) {
        *self.world_time.lock().unwrap_or_else(|p| p.into_inner()) = Some(time);
    }

    /// P124：当前 redb store 的 Arc 句柄（`None` = legacy 无 store 模式；
    /// 命令执行 `/gamerule` 经此决定是否落盘，见 `command_exec`）。
    pub fn store_arc(&self) -> Option<Arc<mc_world::store::WorldStore>> {
        self.store.clone()
    }

    /// P54 A6：后台读取同一个状态（缺省新建一份，便于单测/legacy 入口）。
    pub fn world_time(&self) -> Arc<mc_world::world_time::WorldTimeState> {
        self.world_time.lock().unwrap_or_else(|p| p.into_inner())
            .clone().unwrap_or_else(|| Arc::new(mc_world::world_time::WorldTimeState::default()))
    }

    /// P54 A8：工作台会话落盘开关（默认开）。
    pub fn set_craft_session_persist(&self, enabled: bool) {
        self.craft_persist_enabled.store(enabled, Ordering::Relaxed);
    }

    /// P54 A8：读取会话落盘状态（`DropState` 共享给 admin）。
    pub fn craft_session_persist(&self) -> bool {
        self.craft_persist_enabled.load(Ordering::Relaxed)
    }

    /// 分配全局唯一 entity_id（永不复用）。
    pub fn alloc_id(&self) -> i32 {
        self.next_id.fetch_add(1, Ordering::SeqCst)
    }

    pub(super) fn lock_invs(&self) -> std::sync::MutexGuard<'_, HashMap<u64, PlayerInventory>> {
        self.inventories.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn lock_known(&self) -> std::sync::MutexGuard<'_, HashMap<u64, HashSet<i32>>> {
        self.known.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(super) fn lock_tags(&self) -> std::sync::MutexGuard<'_, HashMap<u64, String>> {
        self.player_tags.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(super) fn lock_uuids(&self) -> std::sync::MutexGuard<'_, HashMap<u64, String>> {
        self.player_uuids.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// P51：绑定本连接的稳定 UUID（Join 前调用）。未绑定时存档链路退化为旧用户名键。
    pub fn set_player_identity(&self, conn_id: u64, uuid: &str) {
        self.lock_uuids().insert(conn_id, uuid.to_string());
    }

    /// P51：带稳定 UUID 的 Join 读盘（生产入口）。
    pub fn load_inventory_with_uuid(&self, conn_id: u64, user_tag: &str, uuid: &str) -> (usize, u8) {
        self.set_player_identity(conn_id, uuid);
        let out = self.load_inventory(conn_id, user_tag);
        // P54 A8：重连 Join 恢复 3×3 会话（只填内存，不补发 0x12，Join 包序不变）。
        self.restore_craft9(conn_id);
        // P70：重连 Join 恢复 stone/furnace/smithing/brewing 会话（同上，GUI 重开即见）。
        self.restore_window_sessions(conn_id, uuid);
        out
    }

    /// 只读当前后端一个键；缺档/损坏都返回 None（调用方据此开局+石头）。
    pub(super) fn read_stored_player(&self, tag: &str) -> Option<PlayerInventory> {
        match &self.store {
            Some(store) => store.load_player(tag).unwrap_or_else(|e| {
                warn!("redb player load failed tag={tag} seed={} ({e})", self.seed);
                None
            }),
            None => {
                // 注意 load_from_dir 的缺文件是 Ok((new, true))，不是 Err；
                // 必须按 is_new 判缺档，否则会误把空背包当命中（丢兜底/开局石头）。
                let (inv, is_new) =
                    PlayerInventory::load_from_dir(&self.save_dir, tag, self.seed)
                        .unwrap_or_else(|e| {
                            warn!("player load failed tag={tag} seed={} ({e})", self.seed);
                            (PlayerInventory::new(), true)
                        });
                if is_new { None } else { Some(inv) }
            }
        }
    }

    /// 把一份背包写到当前后端（redb 一个事务写 players + journal）。
    /// P51：有稳定 UUID 时主键写 uuid，另写一份用户名键作**兼容镜像**
    /// （旧工具/旧入口仍可按用户名读，迁移报告不会因此丢失数据）。
    fn persist_inventory(&self, conn_id: u64, user_tag: &str, inv: &PlayerInventory) {
        let uuid = self.lock_uuids().get(&conn_id).cloned();
        let keys: Vec<&str> = match uuid.as_deref() {
            Some(u) if u != user_tag => vec![u, user_tag],
            _ => vec![user_tag],
        };
        for tag in keys {
            if let Some(store) = &self.store {
                if let Err(e) = store.save_player(tag, inv) {
                    warn!("redb player save failed tag={tag} seed={} ({e})", self.seed);
                }
            } else if let Err(e) = inv.save_to_dir(&self.save_dir, tag, self.seed) {
                warn!("player save failed tag={tag} seed={} ({e})", self.seed);
            }
        }
    }

    /// Join 时调入背包：优先稳定 UUID 键，缺档时回退旧用户名键；
    /// 都没有则新背包 + 石头开局。UUID 是主键，随机 v4 不再影响身份。
    pub fn load_inventory(&self, conn_id: u64, user_tag: &str) -> (usize, u8) {
        let uuid = self.lock_uuids().get(&conn_id).cloned();
        let primary = uuid.as_deref().unwrap_or(user_tag);
        let mut found = self.read_stored_player(primary);
        if found.is_none() && primary != user_tag {
            found = self.read_stored_player(user_tag);
        }
        let is_new = found.is_none();
        let mut inv = found.unwrap_or_default();
        if is_new && inv.is_empty() {
            inv.slots_hotbar_starter();
        }
        let held = inv.selected();
        let filled = inv.filled_count();
        self.lock_tags().insert(conn_id, user_tag.to_string());
        // P40：生存状态跟随背包读盘（旧档满状态）；与背包一起由本连接负责刷盘。
        self.survival.lock().unwrap_or_else(|p| p.into_inner()).insert(conn_id, inv.survival());
        // P53：疲劳度与后台设置随背包一起读盘（旧档缺省 0 / survival / none）。
        self.exhaustions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(conn_id, inv.exhaustion());
        self.pending_settings
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(
                conn_id,
                (inv.persisted_gamemode(), inv.persisted_tool_enchant()),
            );
        self.lock_invs().insert(conn_id, inv);
        // P114：随背包一起恢复活跃效果（旧档无记录为空；过期按全局 tick 差不恢复）。
        // 身份须在 tags/uuids 登记之后取——本函数前段已插入二者。
        self.restore_mob_effects(conn_id);
        self.lock_known().insert(conn_id, HashSet::new());
        let _ = (filled, held);
        (filled, held)
    }

    /// 断线时刷盘 + 释放连接状态（known/背包内存；手持栈先收回背包再存）。
    /// P77：光标 sidecar 断线收回背包时保留类型（brew cursor_potion 同物即带回）。
    pub fn unload_inventory(&self, conn_id: u64, user_tag: &str) {
        // P77：先把酿造 sidecar 同步进光标组分（断线收回前保留类型），再走 P70 落盘；
        // sidecar 与光标同物才可信（光标在别处动过即不同步，防串类型）。
        let sidecar = self.brew.lock().unwrap_or_else(|p| p.into_inner()).get(&conn_id).and_then(|s| s.cursor_potion);
        if let Some((sid, spot)) = sidecar {
            let holder = mc_world::brewing::potion_holder_id(spot);
            let applied = self.lock_invs().get_mut(&conn_id).map(|inv| {
                match inv.cursor() {
                    Some((cid, _)) if cid == sid && mc_world::brewing::carries_potion_contents(sid) => {
                        let cur = inv.cursor_with_potion();
                        if let Some((id, c, _)) = cur {
                            inv.set_cursor_with_potion(Some((id, c, Some(holder))));
                            true
                        } else {
                            false
                        }
                    }
                    _ => false,
                }
            }).unwrap_or(false);
            let _ = applied;
        }
        // P54 A8：断线写会话快照（uuid 还在 map 里，取到主键后再清连接态）。
        self.persist_craft9(conn_id, user_tag);
        // P70：四种窗口会话断线落盘（之后清内存；重进 restore）。
        self.persist_window_sessions(conn_id, user_tag);
        self.persist_window_sessions(conn_id, user_tag);
        self.craft9.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        self.stone.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        self.furnace.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        self.smith.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        self.brew.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        // P113：附魔会话已在上方 persist_window_sessions 落盘，此处清内存
        // （重进由 restore_window_sessions 填回；不留连接级僵尸会话）。
        self.enchant.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        // P127：铁砧会话已在上方 persist_window_sessions 落盘，此处清内存
        // （结果不落盘、重算得到；重进同坐标右键即见两槽）。
        self.anvil.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        // P70：营火只清观看关系 + 直写共享格（不断线丢失；共享格留给其他观看者）。
        let watched = self.campfire_watch.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        if let Some(pos) = watched {
            self.persist_campfire_pos(pos);
        }
        // P96：箱子同样只清观看关系；27 槽内容按 pos 留在共享格/redb（重进同坐标仍见）。
        self.close_chest(conn_id);
        // P126：末影箱观看关系同步在断线回收（落盘在 close 内完成）；
        // 异空间内存按玩家保留，重进任意末影箱仍见（坐标无关）。
        self.close_ender_chest(conn_id);
        self.drag.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        // P104：创造快捷栏只存内存、断线清（选择不落盘，见 creative.rs 头）。
        self.creative_clear_conn(conn_id);
        self.lock_tags().remove(&conn_id);
        self.survival.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        // P53：连接级玩法状态随断线清理；背包里的存档字段保留。
        self.activities.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        self.exhaustions.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        self.orb_synced.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        self.pending_settings.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        // P114：断线刷盘点——先落活跃效果快照（剩余时长 + 当前全局 tick），
        // 再清运行时表（tags 已摘除，故显式传 user_tag 作镜像键）。
        self.persist_mob_effects(conn_id, Some(user_tag));
        self.mob_effects.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        // P117：断线取消蓄饮（pending 不落盘、物品留在刷盘背包里）。
        self.cancel_pending_drink(conn_id);
        // P128：断线取消拉弓（pending 不落盘、箭留在刷盘背包里、不发射）。
        self.cancel_pending_bow(conn_id);
        if let Some(mut inv) = self.lock_invs().remove(&conn_id) {
            inv.stow_cursor();
            self.persist_inventory(conn_id, user_tag, &inv);
        }
        self.lock_uuids().remove(&conn_id);
        self.lock_known().remove(&conn_id);
        // P102：生物 known/已同步位置随断线清理（与物品 known 同点）。
        self.mob_forget_conn(conn_id);
        // P123：区域效果云连接态随断线清理（云本体是全服池，不随单连接消失）。
        self.cloud_forget_conn(conn_id);
        // P125：箭连接态随断线清理（箭本体是全服池，不随单连接消失）。
        self.arrow_forget_conn(conn_id);
        // P108：打开的村民交易会话随断线清理；使用次数/库存是全服状态不随连接重置。
        self.trade_forget_conn(conn_id);
    }

    /// 背包刷盘（拾取/放置后调用）。
    pub fn save_inventory(&self, conn_id: u64, user_tag: &str) {
        if let Some(inv) = self.lock_invs().get(&conn_id) {
            self.persist_inventory(conn_id, user_tag, inv);
        }
        // P114：与背包同一既有刷盘点落效果快照（喝药/进食/拾取后即时生效）。
        self.persist_mob_effects(conn_id, Some(user_tag));
    }

    /// 60s 周期/退出时把全部在线背包 + XP 刷到当前后端（redb 模式一次一人一事务）。
    pub fn save_all_inventories(&self) {
        if self.store.is_none() {
            return;
        }
        let tick = self.tick_count.load(Ordering::Relaxed);
        {
            let tags = self.lock_tags();
            let invs = self.lock_invs();
            for (conn_id, inv) in invs.iter() {
                if let Some(tag) = tags.get(conn_id) {
                    self.persist_inventory(*conn_id, tag, inv);
                    // P114：60s 周期/停服全量同点落效果（tag 已在手，不再锁 tags）。
                    self.persist_mob_effects(*conn_id, Some(tag));
                }
            }
        }
        // P102：60s/退出刷盘点同样整表写活体生物（与背包同节拍，不另开 ticker）。
        self.persist_mobs();
        // P39：60s/退出也刷一次 tick 基线（即使这期间没有任何 timer 变化），
        // 使重启后的 now 尽量贴近停机时刻；timer 写入本身已同事务更新基线。
        if let Some(store) = &self.store {
            if let Err(e) = store.set_tick_offset(tick) {
                warn!("redb tick_offset save failed seed={} tick={tick} ({e})", self.seed);
            }
        }
    }

    /// 本连接的用户名标签（redb/legacy 存档键；P40 进食后刷盘用）。
    pub fn player_tag(&self, conn_id: u64) -> Option<String> {
        self.lock_tags().get(&conn_id).cloned()
    }

    /// P47：本连接当前工具附魔（默认无；只查内存，不碰 Socket/磁盘）。
    pub fn tool_enchant(&self, conn_id: u64) -> mc_world::tools::ToolEnchant {
        self.tool_enchants
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&conn_id)
            .copied()
            .unwrap_or_default()
    }

    /// P47：管理面板设置本连接的工具附魔开关（仅当前会话，跨重启回默认）。
    pub fn set_tool_enchant(&self, conn_id: u64, enchant: mc_world::tools::ToolEnchant) {
        self.tool_enchants
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(conn_id, enchant);
    }

    pub fn with_inventory<R>(&self, conn_id: u64, f: impl FnOnce(&mut PlayerInventory) -> R) -> Option<R> {
        self.lock_invs().get_mut(&conn_id).map(f)
    }

    pub fn mark_known(&self, conn_id: u64, id: i32) {
        self.lock_known().entry(conn_id).or_default().insert(id);
    }

    pub fn unmark_known(&self, conn_id: u64, id: i32) {
        if let Some(set) = self.lock_known().get_mut(&conn_id) {
            set.remove(&id);
        }
    }

    pub fn is_known(&self, conn_id: u64, id: i32) -> bool {
        self.lock_known().get(&conn_id).map(|s| s.contains(&id)).unwrap_or(false)
    }

    pub fn known_ids(&self, conn_id: u64) -> Vec<i32> {
        self.lock_known().get(&conn_id).map(|s| s.iter().copied().collect()).unwrap_or_default()
    }
}
