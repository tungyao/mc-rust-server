//! drop_state/survival: P40 生存状态的全局 ticker 推进与死亡闭环（只兼容 26.3/777）。
//!
//! 权威状态只在 `super::DropState::physics_tick` 的唯一 ticker 内推进；连接侧只发
//! SetHealth/背包/位置同步包（P18.1 R1：连接侧绝不 tick，避免多连接倍速）。
//! P62：死亡只记 Health 0（客户端弹死亡界面），等 C2S Client Command action 0
//! （Respawn 按钮）才走 `respawn`：先发 CB Respawn(0x54) 退出死亡界面，再按既有
//! 掉落路径生成 ItemEntity 并经 BroadcastHub fan-out，清空背包、满状态、回出生点
//!（PlayerPositionSync 0x49 + SetHealth + 全量 Content）。
//! P124：`keepInventory=true` 时 `respawn_prepare` 不 spill、不清空背包
//!（满血/满食与既有复活口径不变，效果仍清）；经验口径与现行死亡一致——
//! 本服死亡从不扣除 `total_xp`（无论规则开/关，`clear_all` 不碰 XP），
//! 本轮不改经验语义；`=false`（缺省）时与旧版逐字节一致。

use super::DropState;
use crate::login_route::survival_sync::build_set_health_body;
use mc_protocol::packets;
use mc_world::{MutableWorld, SurvivalState};
use std::sync::atomic::Ordering;

/// P62.1 复活参数：`respawn_prepare` 只改权威状态，自包（Respawn/区块/Content/
/// Position/Health）由连接侧直写，保证与原版 Join 同序；掉落广播走 hub。
pub(crate) struct RespawnPrep {
    pub items: Vec<mc_world::StackWithComponents>,
    pub death_pos: (f64, f64, f64),
    pub spawn: (i32, i32, i32),
    pub teleport_id: i32,
    pub gamemode: u8,
}

impl DropState {
    pub(crate) fn lock_surv(
        &self,
    ) -> std::sync::MutexGuard<'_, std::collections::HashMap<u64, SurvivalState>> {
        self.survival.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// 只读快照（Join 发包/测试）。
    pub fn survival_state(&self, conn_id: u64) -> Option<SurvivalState> {
        self.lock_surv().get(&conn_id).copied()
    }

    /// 原地修改生存状态，并同步写回背包（背包是存档真相源，断线/周期刷盘自动带上）。
    /// 返回修改后的快照。
    pub fn apply_survival<R>(
        &self,
        conn_id: u64,
        f: impl FnOnce(&mut SurvivalState) -> R,
    ) -> Option<(SurvivalState, R)> {
        let mut survs = self.lock_surv();
        let state = survs.get_mut(&conn_id)?;
        let out = f(state);
        let snapshot = *state;
        drop(survs);
        // 锁序恒为 survival → inventory（load_inventory 同序），避免死锁。
        if let Some(inv) = self.lock_invs().get_mut(&conn_id) {
            inv.set_survival(snapshot);
        }
        Some((snapshot, out))
    }

    /// P113：已装备盔甲（玩家槽 5..=8）的总保护等级；无背包/无盔甲为 0。
    /// 只读 inventory 锁（调用方须在 `apply_survival` 的 survival 锁之外调，
    /// 锁序仍为 survival → inventory，见 `apply_survival`）。
    pub fn equipped_protection_level(&self, conn_id: u64) -> i32 {
        self.with_inventory(conn_id, |inv| {
            let pieces: Vec<_> = (5..=8)
                .filter_map(|slot| inv.get_with_components(slot))
                .collect();
            mc_world::enchanting::total_protection_level(pieces.iter())
        })
        .unwrap_or(0)
    }

    /// 坠落伤害（连接侧落地判定调用）；返回扣血后的状态快照。
    /// P94：先过活跃效果被动钩子（Slow Falling 全免 / Jump Boost 按级减等效距离）。
    /// P113：装备保护等级 >0 时先算原始坠落伤害再经
    /// `enchanting::reduced_damage(.., Fall)` 减伤（分数伤害走 `hurt`）；
    /// 0 级走旧 `fall_damage` 整数口径，逐行为不变。
    pub fn apply_fall(&self, conn_id: u64, blocks: f64) -> Option<SurvivalState> {
        let effective = self.fall_blocks_after_effects(conn_id, blocks);
        let protection = self.equipped_protection_level(conn_id);
        let (after, _) = self.apply_survival(conn_id, |s| {
            if protection > 0 {
                let raw = (effective - mc_world::survival::FALL_SAFE_BLOCKS)
                    .floor()
                    .max(0.0) as f32;
                let reduced = mc_world::enchanting::reduced_damage(
                    raw,
                    protection,
                    mc_world::enchanting::DamageKind::Fall,
                );
                s.hurt(reduced);
            } else {
                s.fall_damage(effective);
            }
        })?;
        Some(after)
    }

    /// 进食：调用方负责先扣手持食物 1 个，这里只加饥饿/饱和。
    pub fn apply_food(&self, conn_id: u64, food: i32, saturation: f32) -> Option<SurvivalState> {
        let (after, _) = self.apply_survival(conn_id, |s| {
            s.eat(food, saturation);
        })?;
        Some(after)
    }

    /// 测试/配置：饥饿每 N 个全局 tick 扣一格（生产 400=20s）。
    pub fn set_hunger_ticks(&self, n: u64) {
        self.hunger_ticks.store(n.max(1), Ordering::Relaxed);
    }

    /// 测试/配置：饥饿见底后每 N 个全局 tick 扣 1 点血（生产 200=10s）。
    pub fn set_starvation_ticks(&self, n: u64) {
        self.starvation_ticks.store(n.max(1), Ordering::Relaxed);
    }

    pub fn hunger_ticks(&self) -> u64 {
        self.hunger_ticks.load(Ordering::Relaxed)
    }

    pub fn starvation_ticks(&self) -> u64 {
        self.starvation_ticks.load(Ordering::Relaxed)
    }

    /// 全服唯一 ticker 内调用：按全局 tick 模节拍推进饥饿与饿死伤害；
    /// 非满状态经 hub 发 SetHealth。P62：尸体不再自动复活，只等客户端重生按钮。
    pub(crate) fn tick_survival(&self) {
        let now = self.tick_count.load(Ordering::Relaxed);
        let hunger_due = now % self.hunger_ticks().max(1) == 0;
        let starve_due = now % self.starvation_ticks().max(1) == 0;
        // 注意：死亡检测必须每 tick 都跑（否则伤害恰好落在两个饥饿节拍之间时，
        // 尸体要等到下一个节拍才处理，甚至可能一直卡住）；只有衰减/扣血按节拍。
        let mut changed: Vec<(u64, SurvivalState)> = Vec::new();
        {
            let mut survs = self.lock_surv();
            let mut invs = self.lock_invs();
            for (conn_id, state) in survs.iter_mut() {
                if state.is_dead() {
                    // P62 尸体等待客户端重生按钮：不衰减、不饿伤、不自动复活。
                    // 致死一击已同步 Health 0（坠落走 apply_fall_and_sync，饿死走
                    // changed/unicast_health），客户端停在死亡界面直到点重生。
                    continue;
                }
                let mut dirty = false;
                if hunger_due && state.decay_one() {
                    dirty = true;
                }
                if starve_due && state.food == 0 {
                    state.starve_damage();
                    dirty = true;
                }
                if dirty {
                    if let Some(inv) = invs.get_mut(conn_id) {
                        inv.set_survival(*state);
                    }
                    changed.push((*conn_id, *state));
                }
            }
        }
        for (conn_id, state) in changed {
            self.unicast_health(conn_id, &state);
        }
    }

    /// 经广播 hub 给单连接排队一个 SetHealth（ticker 内无 socket）。
    pub(crate) fn unicast_health(&self, conn_id: u64, state: &SurvivalState) {
        let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(hub) = hub.as_ref() {
            hub.unicast(
                conn_id,
                packets::PLAY_SET_HEALTH_S2C_ID,
                build_set_health_body(state),
            );
        }
    }

    /// P62 重生按钮闭环（C2S Client Command action 0 触发）：活人不做事；
    /// 尸体走 `respawn_prepare`（权威状态切换）+ 连接侧直写自包
    ///（Respawn/区块/Content/Position/Health）+ `respawn_spawn_drops`（掉落广播）。
    ///
    /// P62.1：自包只经 hub 队列，排在直写的区块包之后会让客户端先收区块、
    /// 顺序与原版 Join（Login→Center→GameEvent→Batch→Position）对不上；
    /// 且旧实现根本不重发区块，客户端永远停在“加载地形中”。现拆成两段：
    /// `respawn_prepare` 只改权威状态并返回复活参数，自包由连接侧直写；
    /// `respawn_spawn_drops` 只负责掉落实体的 hub 广播（自己+视者）。
    /// 权威状态切换：尸体→满血（P124 `keepInventory=true` 时背包保留、掉落为空）；
    /// 返回复活参数（掉落物/死亡点/出生点/teleport/gamemode）。
    /// 非尸体返回 None（活人点按钮无事发生）。
    pub(crate) fn respawn_prepare(
        &self,
        conn_id: u64,
        world: &MutableWorld,
    ) -> Option<RespawnPrep> {
        if !self.survival_state(conn_id).is_some_and(|s| s.is_dead()) {
            return None;
        }
        // P53 A7：死亡计数在既有死亡路径本地累加（不发包、不新增 ticker）。
        self.record_stat(conn_id, mc_world::store::stat_id::DEATHS);
        // P94：死亡清效果（vanilla data_kept=0；Respawn 后客户端为新实体，不补发
        // RemoveMobEffect——与连接侧重生回城包序一同生效，见 mob_effects 头部）。
        self.clear_mob_effects(conn_id);
        // P117：重生取消蓄饮（尸体等待期间 pending 已在 ticker 死亡检查摘除，
        // 此处双保险：背包被清空重建，绝不能带旧 pending 结算到新背包）。
        self.cancel_pending_drink(conn_id);
        // P128：重生同样取消拉弓（尸体等待期间不得带旧 pending 发射到新背包）。
        self.cancel_pending_bow(conn_id);
        // P114：死亡清效果同步落空快照（防断线/停服刷盘前崩溃后重登复活旧效果）。
        self.persist_mob_effects(conn_id, None);
        // P53 A2：复活回满状态时疲劳度也归零（与背包存档同步）。
        self.exhaustions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(conn_id, 0.0);
        if let Some(inv) = self.lock_invs().get_mut(&conn_id) {
            inv.set_exhaustion(0.0);
        }
        let death_pos = self.death_position(conn_id, world);
        // P124 keepInventory：true 时保留背包全部槽位、不 spill（items 空），
        // 仍回满生存状态；false 时 collect + clear_all 与旧版逐字节一致。
        // XP 不在两条路径的任何一步被改动（现行死亡口径，见模块头）。
        let keep_inventory = self.world_time().keep_inventory();
        let items: Vec<mc_world::StackWithComponents> = {
            let mut invs = self.lock_invs();
            let Some(inv) = invs.get_mut(&conn_id) else {
                return None;
            };
            let items: Vec<mc_world::StackWithComponents> = if keep_inventory {
                Vec::new()
            } else {
                // P77/P100：死亡掉落带组分（背包 holder + 通用组件随掉落带出）。
                let items: Vec<mc_world::StackWithComponents> = (0..mc_world::inventory::SLOT_COUNT)
                    .filter_map(|i| inv.get_with_components(i))
                    .collect();
                inv.clear_all();
                items
            };
            inv.set_survival(SurvivalState::full());
            items
        };
        if let Some(state) = self.apply_survival(conn_id, |s| *s = SurvivalState::full()) {
            let _ = state;
        }
        let gamemode = {
            let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner());
            hub.as_ref()
                .map(|h| h.gamemode(conn_id))
                .unwrap_or_default()
        };
        let gm_id = match gamemode {
            crate::broadcast::GameMode::Creative => 1,
            _ => 0,
        };
        Some(RespawnPrep {
            items,
            death_pos,
            spawn: {
                let s = world.spawn_pos();
                (s.0, s.1, s.2)
            },
            teleport_id: self.alloc_id(),
            gamemode: gm_id,
        })
    }

    /// 掉落实体广播（复活后段）：死亡点生成 ItemEntity，自己+视者都收 Spawn/Data。
    /// 自包（Respawn/区块/Content/Position/Health）由连接侧直写，保证包序。
    pub(crate) fn respawn_spawn_drops(
        &self,
        conn_id: u64,
        world: &MutableWorld,
        items: Vec<mc_world::StackWithComponents>,
        death_pos: (f64, f64, f64),
    ) {
        let pos = death_pos;
        let spawn = world.spawn_pos();
        let chunk = mc_world::chunk_of_block(spawn.0, spawn.2);
        let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
        for stack in items {
            let (item_id, count, potion) = (stack.item_id, stack.count, stack.potion);
            let id = self.alloc_id();
            let rest = world.drop_rest_y(spawn.0, spawn.2, spawn.1) as f64;
            let spawned = {
                let mut entities = self.items.lock().unwrap_or_else(|p| p.into_inner());
                entities
                    .spawn_with_components(
                        id,
                        item_id,
                        count,
                        potion,
                        stack.components.clone(),
                        stack.removed.clone(),
                        pos.0 + 0.5,
                        pos.1,
                        pos.2 + 0.5,
                        rest,
                    )
                    .is_ok()
            };
            if !spawned {
                continue;
            }
            let mut spawn_body = Vec::new();
            packets::SpawnItemEntity {
                entity_id: id,
                uuid: mc_world::items::uuid_for_entity(id),
                x: pos.0 + 0.5,
                y: pos.1,
                z: pos.2 + 0.5,
                vel: packets::LpVec3::zero(),
                pitch: 0,
                yaw: 0,
                head_yaw: 0,
            }
            .encode_body(&mut spawn_body);
            let mut data_body = Vec::new();
            packets::ItemEntityData {
                entity_id: id,
                slot: packets::Slot {
                    components: stack.components.clone(),
                    removed: stack.removed.clone(),
                    count,
                    item_id,
                    potion,
                },
            }
            .encode_body(&mut data_body);
            if let Some(hub) = hub.as_ref() {
                hub.unicast(
                    conn_id,
                    packets::PLAY_SPAWN_ENTITY_S2C_ID,
                    spawn_body.clone(),
                );
                hub.unicast(
                    conn_id,
                    packets::PLAY_SET_ENTITY_DATA_S2C_ID,
                    data_body.clone(),
                );
                for viewer in hub.recipients_in_view(conn_id, chunk) {
                    hub.unicast(
                        viewer,
                        packets::PLAY_SPAWN_ENTITY_S2C_ID,
                        spawn_body.clone(),
                    );
                    hub.unicast(
                        viewer,
                        packets::PLAY_SET_ENTITY_DATA_S2C_ID,
                        data_body.clone(),
                    );
                    self.mark_known(viewer, id);
                }
            }
            self.mark_known(conn_id, id);
        }
        // 出生点同步给 hub（死亡点已废弃；视距/广播按出生点走）。
        if let Some(hub) = hub.as_ref() {
            hub.update_pos(
                conn_id,
                (spawn.0 as f64 + 0.5, spawn.1 as f64, spawn.2 as f64 + 0.5),
            );
        }
    }

    /// 死亡掉落位置优先用 hub 记录的最近位置，没注册时回出生点。
    fn death_position(&self, conn_id: u64, world: &MutableWorld) -> (f64, f64, f64) {
        let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner());
        let pos = hub.as_ref().and_then(|h| {
            h.snapshot()
                .into_iter()
                .find(|e| e.conn_id == conn_id)
                .map(|e| e.pos)
        });
        pos.unwrap_or_else(|| {
            let s = world.spawn_pos();
            (s.0 as f64 + 0.5, s.1 as f64, s.2 as f64 + 0.5)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drop_state::DropState;
    use mc_world::survival::{MAX_FOOD, MAX_HEALTH, MAX_SATURATION};
    use std::sync::Arc;

    fn ds() -> DropState {
        DropState::new(
            std::env::temp_dir().join(format!("mc-p40-surv-{}", std::process::id())),
            7,
        )
    }

    #[test]
    fn hunger_ticker_decays_and_starves_only_on_global_tick() {
        let state = ds();
        state.set_hunger_ticks(1);
        state.set_starvation_ticks(1);
        state.lock_surv().insert(
            3,
            SurvivalState {
                health: 20.0,
                food: 0,
                saturation: 0.0,
            },
        );
        // 不调用 ticker 时状态不变（连接侧绝不 tick）。
        assert_eq!(state.survival_state(3).unwrap().health, 20.0);
        // 直接验证 tick 主体（单测无 socket：hub 为 None，只改权威状态）。
        state.tick_survival();
        let after = state.survival_state(3).unwrap();
        assert_eq!(after.health, 19.0);
        assert_eq!(after.food, 0);
        assert_eq!(after.saturation, 0.0);
    }

    #[test]
    fn death_clears_inventory_drops_items_and_respawns_full() {
        let state = ds();
        let world = Arc::new(MutableWorld::new(7));
        state.load_inventory(9, "dead-player");
        state.with_inventory(9, |inv| {
            inv.set_slot(36, Some((mc_world::drops::ITEM_STONE, 5)));
        });
        state.apply_survival(9, |s| {
            *s = SurvivalState {
                health: 0.0,
                food: 3,
                saturation: 1.0,
            };
        });
        // P62：ticker 不再自动复活——尸体保持死亡、背包原样，等重生按钮。
        state.tick_survival();
        assert!(state.survival_state(9).unwrap().is_dead());
        assert!(!state
            .with_inventory(9, |inv| inv.is_empty())
            .unwrap_or(true));
        // 活人点重生按钮无事发生。
        assert!(state.respawn_prepare(7, &world).is_none());
        // 尸体点重生：prepare 切状态并返回掉落参数，再广播掉落。
        // P77：掉落带组分（石头无组分，None）。
        let prep = state
            .respawn_prepare(9, &world)
            .expect("corpse must revive");
        assert_eq!(
            prep.items,
            vec![mc_world::StackWithComponents {
                item_id: mc_world::drops::ITEM_STONE,
                count: 5,
                potion: None,
                components: Vec::new(),
                removed: Vec::new(),
            }]
        );
        assert!(state
            .with_inventory(9, |inv| inv.is_empty())
            .unwrap_or(false));
        let after = state.survival_state(9).unwrap();
        assert_eq!(
            (after.health, after.food, after.saturation),
            (MAX_HEALTH, MAX_FOOD, MAX_SATURATION)
        );
        state.respawn_spawn_drops(9, &world, prep.items, prep.death_pos);
        let drops = state.items.lock().unwrap();
        let ids = drops.ids();
        assert_eq!(ids.len(), 1, "inventory contents must become item entities");
        let e = drops.get(ids[0]).unwrap();
        assert_eq!(e.item_id, mc_world::drops::ITEM_STONE);
        assert_eq!(e.count, 5);
    }

    /// P124：`keepInventory=true` 死亡保留全部槽位（prep.items 空、不生成
    /// 掉落实体），满状态照常；经验与现行口径一致（不扣）。关回 false 后
    /// 同一玩家再次死亡立刻恢复旧 spill 行为（tick 无关的权威状态断言）。
    #[test]
    fn keep_inventory_true_retains_slots_and_xp_false_restores_spill() {
        let state = ds();
        let time = Arc::new(mc_world::world_time::WorldTimeState::default());
        state.set_world_time(Arc::clone(&time));
        let world = Arc::new(MutableWorld::new(7));
        state.load_inventory(10, "keeper");
        state.with_inventory(10, |inv| {
            inv.set_slot(36, Some((mc_world::drops::ITEM_STONE, 5)));
            inv.set_slot(9, Some((mc_world::drops::ITEM_STONE, 2)));
            inv.set_total_xp(42);
        });
        let die = |state: &DropState| {
            state.apply_survival(10, |s| {
                *s = SurvivalState { health: 0.0, food: 3, saturation: 1.0 };
            });
        };

        //=true：prep 不带掉落，背包槽位与 XP 原样，生存回满。
        time.set_gamerule(mc_world::gamerules::RULE_KEEP_INVENTORY, true, None).unwrap();
        die(&state);
        let prep = state.respawn_prepare(10, &world).expect("corpse must revive");
        assert!(prep.items.is_empty(), "keepInventory must not spill");
        assert_eq!(
            state.with_inventory(10, |inv| (inv.get(36), inv.get(9), inv.total_xp())),
            Some((Some((mc_world::drops::ITEM_STONE, 5)), Some((mc_world::drops::ITEM_STONE, 2)), 42)),
            "all slots and XP retained under keepInventory=true"
        );
        let after = state.survival_state(10).unwrap();
        assert_eq!(
            (after.health, after.food, after.saturation),
            (MAX_HEALTH, MAX_FOOD, MAX_SATURATION),
            "respawn still refills survival under keepInventory=true"
        );
        state.respawn_spawn_drops(10, &world, prep.items, prep.death_pos);
        assert!(state.items.lock().unwrap().ids().is_empty(), "no death drop entities must spawn");

        //=false（恢复缺省）：再次死亡恢复旧行为——spill 两槽、背包清空，
        // XP 仍按现行口径不变（42)，证明 false 路径与旧版一致。
        time.set_gamerule(mc_world::gamerules::RULE_KEEP_INVENTORY, false, None).unwrap();
        die(&state);
        let prep = state.respawn_prepare(10, &world).expect("corpse must revive again");
        assert_eq!(prep.items.len(), 2, "spill collects both retained stacks");
        assert!(state.with_inventory(10, |inv| inv.is_empty()).unwrap_or(false));
        assert_eq!(
            state.with_inventory(10, |inv| inv.total_xp()),
            Some(42),
            "current death口径 never deducts XP in either mode"
        );
        state.respawn_spawn_drops(10, &world, prep.items, prep.death_pos);
        // 同物品掉落入池时按现行规则合并（半径 1 格/上限 64)，故按总数量断言。
        let pool = state.items.lock().unwrap();
        let total: i32 = pool.ids().iter().filter_map(|id| pool.get(*id)).map(|e| e.count).sum();
        assert_eq!(total, 7, "false mode spills both stacks (5+2, merged in pool)");
    }

    /// P113：装备 Protection IV 四件套时坠落伤害按 EPF 减伤（16 级 → -64%）；
    /// 同条件无盔甲时走旧整数口径。
    #[test]
    fn apply_fall_respects_equipped_protection() {
        let state = ds();
        state.load_inventory(21, "FallProt");
        // 落 8 格：原始伤害 floor(8-3)=5。
        let plain = state.apply_fall(21, 8.0).unwrap();
        assert_eq!(plain.health, 15.0, "no armor: 20-5");
        // 复位满血后装备四件保护 IV。
        state.apply_survival(21, |s| *s = SurvivalState::full());
        let chest = mc_registry::item_id("minecraft:iron_chestplate").unwrap() as i32;
        state.with_inventory(21, |inv| {
            for slot in 5..=8 {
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
                inv.set_slot_with_components(slot, Some(st));
            }
        });
        assert_eq!(state.equipped_protection_level(21), 16);
        let after = state.apply_fall(21, 8.0).unwrap();
        // 5 * (1 - 0.64) = 1.8 → 18.2。
        assert!((after.health - 18.2).abs() < 1e-4, "health={}", after.health);
    }
}
