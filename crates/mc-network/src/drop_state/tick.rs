//! drop_state/tick: 全服唯一 50ms ticker 与炉子/酿造推进（只兼容 26.3/777）。
//!
//! `start/stop_global_tick` + `physics_tick`（支撑重算/掉落物理/生长/经验球/
//! 饥饿/烧制/酿造的调用链；锁顺序恒为 items → orbs，连接侧绝不 tick）与
//! 炉子/营火（`tick_furnaces`）、酿造（`tick_brewing`）的会话推进。
//! 作物/植物/树苗/树叶的生长 tick 本体见 `growth`（`pub(super)` 供本函数调用）。

use super::sessions::{BrewSession, FurnaceSession};
use super::state::DROP_TICK_MS;
use super::DropState;
use mc_world::MutableWorld;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};
use tracing::{debug, warn};

impl DropState {
    /// 启动全服唯一的掉落物理 ticker（50ms 一次）：支撑重算 + 物理 + despawn。
    ///
    /// - 用独立 `std::thread` 而非 tokio task：`DropState::new` 在单测（无 runtime）
    ///   里也会被调用，本函数只在显式调用时启动，不依赖任何 runtime。
    /// - 重复调用只生效一次（返回 `false`）；多连接共享同一份 `Arc<DropState>`，
    ///   不会因为连接数增加而产生第二份物理 tick。
    /// - 显式停止用 [`Self::stop_global_tick`]：线程在下一个 50ms 周期检查停止标志后
    ///   退出（最多再等一个节拍，不再多跑一次 `physics_tick`）。停止后可再次 start：
    ///   `tick_count` **不重置**、继续累加；实体/背包等服务端状态也原样保留。
    /// - 每代 ticker 用独立的 `Arc<AtomicBool>`：stop 只影响旧代，restart 装新标志，
    ///   旧线程即使仍在 sleep 也不会因共用标志被复位而变成第二个 ticker。
    /// - 服务端状态级验证；真机手感 T1–T13 仍需人工确认。
    pub fn start_global_tick(self: &Arc<Self>, world: Arc<MutableWorld>) -> bool {
        // 与 stop 共用同一把锁：tick_started 切换与 stop_flag 安装必须原子，
        // 否则 stop 与 restart 交错时会误停新代，或留下一个无人能停的幽灵 ticker。
        let mut guard = self.stop_flag.lock().unwrap_or_else(|p| p.into_inner());
        if self.tick_started.swap(true, Ordering::SeqCst) {
            return false;
        }
        let stop = Arc::new(AtomicBool::new(false));
        *guard = Some(Arc::clone(&stop));
        drop(guard);

        let me = Arc::clone(self);
        let thread_stop = Arc::clone(&stop);
        let spawned = std::thread::Builder::new()
            .name("mc-drop-tick".to_string())
            .spawn(move || {
                let stop = thread_stop;
                let period = Duration::from_millis(DROP_TICK_MS);
                let mut next = Instant::now();
                loop {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    next += period;
                    let now = Instant::now();
                    if next > now {
                        std::thread::sleep(next - now);
                    } else {
                        // 落后超过一个节拍：重新对齐，避免忙等追帧。
                        next = now + period;
                    }
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    me.physics_tick(&world);
                }
            });
        match spawned {
            Ok(_) => true,
            Err(e) => {
                warn!("start global drop tick failed ({e})");
                stop.store(true, Ordering::SeqCst);
                let mut guard = self.stop_flag.lock().unwrap_or_else(|p| p.into_inner());
                self.tick_started.store(false, Ordering::SeqCst);
                *guard = None;
                false
            }
        }
    }

    /// 停止全服唯一的掉落物理 ticker（幂等）。
    ///
    /// - 返回 `true` 表示确实停了一个运行中的 ticker；`false` 表示当前没有 ticker。
    /// - 只置停止标志、不 join：线程在下一个 50ms 检查点自行退出；`tick_count`
    ///   不重置，实体/背包状态也不动。之后可再次调用 [`Self::start_global_tick`]，
    ///   新代 ticker 从原计数继续累加。
    /// - 服务端状态级验证；真机手感 T1–T13 仍需人工确认。
    pub fn stop_global_tick(&self) -> bool {
        // 与 start 同一把锁：先确认是哪一代、再置停，避免新代标志被旧 stop 误伤。
        let guard = self.stop_flag.lock().unwrap_or_else(|p| p.into_inner());
        if !self.tick_started.swap(false, Ordering::SeqCst) {
            return false;
        }
        if let Some(stop) = guard.as_ref() {
            stop.store(true, Ordering::SeqCst);
        }
        true
    }

    /// P112：红石时序开关注入（`serve` 按 NetConfig.redstone 调用一次；库默认关）。
    pub fn set_redstone_enabled(&self, enabled: bool) {
        self.redstone_enabled.store(enabled, Ordering::Relaxed);
    }

    pub fn redstone_enabled(&self) -> bool {
        self.redstone_enabled.load(Ordering::Relaxed)
    }

    /// 全服唯一物理 tick：支撑被挖空的重算与 `ItemEntities::tick()` 在同一把写锁内，
    /// 避免连接侧看到「已解除静息但还没下落」的中间态。
    pub(super) fn physics_tick(&self, world: &MutableWorld) {
        // P54 A6：时间/天气随**本唯一 ticker**推进（每连接不重复）。
        // P79：天气切换是真实状态变化，给全服补 0x27；P122：报告驱动——
        // 切换时渐变开只发 Begin/End 首包（等级由后续步进承担），渐变关仍是
        // P79 三包 snap；等级步只发变化侧；周期/相位点全服直发 set_time。
        // hub 未注入（旧单测入口）时只记日志，不断言、不发包。
        let time = self.world_time();
        let report = time.advance_tick_report();
        let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
        if let Some(hub) = &hub {
            if let Some(new_weather) = report.weather_changed {
                let delivered = if time.weather_ramp_enabled() {
                    crate::broadcast::broadcast_weather_transition(hub, new_weather)
                } else {
                    crate::broadcast::broadcast_weather(hub, new_weather)
                };
                debug!("world weather changed → {new_weather:?} (0x27 broadcast delivered={delivered:?})");
            }
            if time.weather_ramp_enabled() {
                if let Some(step) = report.level_step {
                    let rain = step.rain_changed.then_some(step.rain);
                    let thunder = step.thunder_changed.then_some(step.thunder);
                    crate::broadcast::broadcast_weather_levels(hub, rain, thunder);
                }
            }
            if time.time_sync_enabled() && report.time_sync_due {
                let mut body = Vec::new();
                mc_protocol::packets::encode_set_time_body(time.tick(), true, &mut body);
                for conn_id in hub.conn_ids() {
                    hub.unicast(conn_id, mc_protocol::packets::PLAY_SET_TIME_ID, body.clone());
                }
            }
        } else if report.weather_changed.is_some() {
            debug!("world weather changed → {:?} (no hub; server state only)", report.weather_changed);
        }
        let now_tick = self.tick_count.load(Ordering::Relaxed) + 1;
        if now_tick % 200 == 0 {
            if let Some(store) = &self.store {
                let (tick, weather) = time.snapshot();
                let cycle = time.cycle_snapshot();
                if let Err(e) = store.set_world_time(tick)
                    .and_then(|_| store.set_weather(weather))
                    .and_then(|_| store.set_world_cycle(&cycle))
                {
                    debug!("world time persist failed ({e})");
                }
            }
            // P102/P107：生物与载具位置/hp 的周期落盘跟随同一 200-tick 节流点
            // （结构变更在 drain/死亡时即时写；两者共用 redb entities 表）。
            if self.mobs_enabled() || self.vehicles_enabled() {
                self.persist_mobs();
            }
        }
        let mut items = self.items.lock().unwrap_or_else(|p| p.into_inner());
        let unsupported = items
            .find_unsupported(|s| world.get(s.0, s.1, s.2) != mc_world::AIR_BLOCK_ID);
        for (id, s) in unsupported {
            let new_rest = world.drop_rest_y(s.0, s.2, s.1) as f64;
            items.resume_fall(id, new_rest);
        }
        items.tick();
        // P114：喷溅药水落地碎裂——物品物理推进后、仍在本 ticker 内摘除已落地的
        // splash_potion 实体（普通物品不受影响，照常可拾取）；效果结算
        // 放锁后经 potion_effects 处理（半径衰减 + P88 反馈 + RemoveEntities）。
        // P123：滞留药水落地同口径摘除，但改生成区域效果云（不碎裂成掉落）；
        // 两条路径只按 item_id 分流，喷溅结算逐字节不变。开关关时两者都不触发，
        // 旧包流不变（普通物品式可拾取）。
        let (landed_splash, landed_lingering): (
            Vec<crate::potion_effects::SplashLanding>,
            Vec<crate::potion_effects::LingeringLanding>,
        ) = if self.potion_effects_enabled() {
            let mut splash = Vec::new();
            let mut lingering = Vec::new();
            for id in items.ids() {
                if let Some(e) = items.get(id) {
                    if e.item_id == mc_world::drops::ITEM_SPLASH_POTION && e.on_ground {
                        splash.push(crate::potion_effects::SplashLanding {
                            entity_id: e.id,
                            pos: e.pos,
                            holder: e.potion,
                        });
                    } else if e.item_id == mc_world::drops::ITEM_LINGERING_POTION && e.on_ground {
                        lingering.push(crate::potion_effects::LingeringLanding {
                            entity_id: e.id,
                            pos: e.pos,
                            holder: e.potion,
                        });
                    }
                }
            }
            for l in &splash {
                items.remove(l.entity_id);
            }
            for l in &lingering {
                items.remove(l.entity_id);
            }
            (splash, lingering)
        } else {
            (Vec::new(), Vec::new())
        };
        self.tick_count.fetch_add(1, Ordering::Relaxed);
        drop(items);
        if !landed_splash.is_empty() {
            let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
            crate::potion_effects::handle_splash_landings(hub.as_deref(), self, &landed_splash);
        }
        if !landed_lingering.is_empty() {
            let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
            crate::potion_effects::handle_lingering_landings(hub.as_deref(), self, &landed_lingering);
        }
        // P22 作物生长：同一 ticker 内推进，与掉落物理同节拍（50ms），连接侧不参与。
        self.tick_crops(world);
        // P37 新植物生长：与旧作物/树苗同一个 50ms ticker，连接侧绝不推进。
        self.tick_plants(world);
        // P26 树苗生长：同一 ticker 内推进，连接侧绝不碰（P18.1 R1 不重犯）。
        self.tick_saplings(world);
        // P27 树叶 decay：同一 ticker 内推进，连接侧绝不碰。
        self.tick_leaves(world);
        // P31 经验球物理：与掉落物同一全服 ticker、同一节拍（50ms），连接侧绝不 tick。
        // 放在原有作物/树苗/树叶之后，保持旧行为时序不变；锁顺序恒为 items → orbs
        //（连接侧不同时持两把锁），避免死锁。
        let mut orbs = self.orbs.lock().unwrap_or_else(|p| p.into_inner());
        let unsupported =
            orbs.find_unsupported(|s| world.get(s.0, s.1, s.2) != mc_world::AIR_BLOCK_ID);
        for (id, s) in unsupported {
            let new_rest = world.drop_rest_y(s.0, s.2, s.1) as f64;
            orbs.resume_fall(id, new_rest);
        }
        orbs.tick();
        drop(orbs);
        // P53 A1：7.25 格吸引 + 邻近合并（总经验守恒）只在本唯一 ticker 内做；
        // 连接侧只按快照差集发 0x23/0x4E，绝不推进时间/IPO。
        if self.xp_merge_enabled.load(Ordering::Relaxed) {
            self.tick_xp_attract_merge();
        }
        // P102 生物：与物品/经验球同一全服唯一 50ms ticker、同一节拍推进；
        // 先 drain 后台队列（生成落点在此算），再游走/重力/落点。锁序恒为
        // items → orbs → mobs（各段不嵌套持锁），连接侧绝不 tick。
        // P128：敌对路径未跑（生物关或敌对关）时，玩家箭仍须由本唯一 ticker
        // 推进（池内此时只可能为玩家箭——骷髅开火只在敌对路径内落子；
        // 池空零成本短路，旧包流不变）。敌对路径跑过时其内已含箭步，不重复。
        let hostile_ran = (self.mobs_enabled() || self.vehicles_enabled())
            && self.hostile_combat_enabled();
        if self.mobs_enabled() || self.vehicles_enabled() {
            self.drain_mob_commands(world);
            let rest_for = |x: f64, y: f64, z: f64| {
                let (bx, bz, by) = (x.floor() as i32, z.floor() as i32, y.floor() as i32);
                // 生物脚下通常离支撑面很近：向下扫有限格找支撑（world.get 走基底缓存），
                // 扫不到再回落整列 drop_rest_y（洞穴深处等罕见列）。
                for yy in ((by - 48).max(mc_world::MIN_Y)..=by - 1).rev() {
                    if world.get(bx, yy, bz) != mc_world::AIR_BLOCK_ID {
                        return (yy + 1) as f64;
                    }
                }
                world.drop_rest_y(bx, bz, by) as f64
            };
            if self.hostile_combat_enabled() {
                // P109：同一 50ms 拍、同一支撑闭包；仇恨目标/攻击意图由 hostile 模块
                // 从 hub 玩家快照派生，权威扣血与真包也在 ticker 内完成（无 socket）。
                self.tick_hostile_combat(world, &rest_for);
            } else {
                // P102 原路径（敌对关时目标恒 None，移动语义逐字节不变）:
                // - P129：取完整 outcome 转发本拍到期效果的 RemoveMobEffect；
                // - P131：`block_at` 传真世界（原 `tick_with_support` 传恒 AIR
                //   桩）仅供船浮力采样水面，LOS 只在敌对目标时才被查；
                //   浮力挪动的船经现行载具同步（MoveVehicle）扇出旁观者。
                let outcome = {
                    let mut mobs = self.mobs.lock().unwrap_or_else(|p| p.into_inner());
                    mobs.tick_with_support_targets_and_los(
                        rest_for,
                        |_| None,
                        |x, y, z| world.get(x, y, z),
                    )
                };
                if !outcome.effect_expired.is_empty() {
                    let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
                    if let Some(hub) = hub.as_deref() {
                        for expired in &outcome.effect_expired {
                            crate::potion_effects::send_mob_effect_remove_to_viewers(
                                hub,
                                self,
                                expired.mob_id,
                                expired.effect_id,
                            );
                        }
                    }
                }
                self.broadcast_boat_moves(&outcome.moved);
            }
        }
        if !hostile_ran {
            let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
            self.tick_player_arrows(world, hub.as_deref());
        }
        // P53 A2：疲劳度只在本 ticker 内推进（疾跑/跳跃/游泳标记由连接侧写入）。
        if self.hunger_detail_enabled.load(Ordering::Relaxed) {
            self.tick_activity_exhaustion();
        }
        // P40 生存：饥饿衰减/饿死伤害在本唯一 ticker 内推进，连接侧绝不 tick
        //（P18.1 R1 不重犯）。P62：尸体只等客户端重生按钮，不自动复活。
        self.tick_survival();
        // P68 炉子/营火烧制：同一唯一 ticker 内推进，连接侧绝不碰。
        self.tick_furnaces();
        // P69 酿造：同一唯一 ticker 内推进，连接侧绝不碰。
        self.tick_brewing();
        // P94 药水效果：同一唯一 ticker 内倒计时/周期结算/到期摘除（开关关时跳过，
        // 旧包流逐字节不变）；连接侧只登记状态，绝不递减剩余时长（P18.1 R1）。
        if self.potion_effects_enabled() {
            self.tick_mob_effects();
        }
        // P121 交易补货：同一唯一 ticker 以全局 tick 计数判冷却、世界时间 tick 判
        // 工作时段（开关关时整段跳过，旧包流不变）；连接侧只结算交易、绝不推进补货。
        if self.trading_enabled() {
            self.tick_trade_restocks();
        }
        // P123 区域效果云：同唯一 ticker 内推进年龄/半径/施效/消亡（开关关时
        // 跳过且池必空——落地转换同开关门控）；连接侧只差集发包，绝不 tick 云。
        if self.potion_effects_enabled() {
            let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
            self.tick_lingering_clouds(hub.as_deref());
        }
        // P117 蓄饮：同一唯一 ticker 摘取到期 pending 并经 hub 结算（满
        // DRINK_HOLD_TICKS）；开关关时整表清空不结算，旧包流逐字节不变。
        // 连接侧只登记/取消（RELEASE/切槽/容器/断线/重生），绝不倒计时。
        {
            let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
            crate::login_route::potion_drink::tick_pending_drinks(
                hub.as_deref(),
                self,
                world,
                self.tick_count.load(Ordering::Relaxed),
            );
        }
        // P112 红石时序：中继器延迟/按钮脉冲/观察者脉冲/火把 burnout 只由本
        // 唯一 ticker 推进（now_tick 与 tick_count 同口径）；容器满载度先从
        // 箱子会话同步（变化才触发比较器重算），再推进到期事件。可见变化经
        // hub 广播 BlockUpdate + 缓存失效（同生长口径，except=u64::MAX 全体）。
        // 开关关（默认）整段跳过：不推进时序、不同步容器，旧行为逐字节不变。
        if self.redstone_enabled() {
            let mut signals: std::collections::HashMap<(i32, i32, i32), u8> =
                std::collections::HashMap::new();
            {
                let chest = self.chest.lock().unwrap_or_else(|p| p.into_inner());
                for (pos, sess) in chest.iter() {
                    signals.insert(
                        *pos,
                        mc_world::redstone::container_signal(&sess.slots),
                    );
                }
            }
            let mut effects = world.sync_redstone_container_signals(&signals);
            effects.extend(world.advance_redstone_to_tick(now_tick));
            if !effects.is_empty() {
                let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
                let cache = self.cache.lock().unwrap_or_else(|p| p.into_inner()).clone();
                for e in effects {
                    if let Some(cache) = &cache {
                        cache.invalidate(mc_world::chunk_of_block(e.pos.0, e.pos.2));
                    }
                    if let Some(hub) = &hub {
                        let mut body = Vec::new();
                        mc_protocol::packets::BlockUpdate {
                            x: e.pos.0,
                            y: e.pos.1,
                            z: e.pos.2,
                            block_id: e.new_id as i32,
                        }
                        .encode_body(&mut body);
                        hub.broadcast(
                            u64::MAX,
                            mc_world::chunk_of_block(e.pos.0, e.pos.2),
                            mc_protocol::packets::PLAY_BLOCK_UPDATE_S2C_ID,
                            &body,
                        );
                    }
                }
            }
        }
    }

    /// P68：推进全部炉子会话（燃料消耗 + 进度 + 产物 + 0x12/0x13 差量同步）。
    /// 锁顺序恒为 furnace → inventory → hub 克隆，连接侧同序，绝不反序。
    pub(crate) fn tick_furnaces(&self) {
        use mc_world::furnace as F;
        // --- pass 1：只持 furnace 锁推进，记下槽位/数据变化的连接 ---
        // 槽位变化 -> 下发 0x12 全量；纯数据变化（进度/火候）-> 只下发 0x13，
        // 避免全量包与 click 回包错位（bot 按序读包，旧全量会盖住新状态）。
        let dirty: Vec<(u64, FurnaceSession, bool)> = {
            let mut map = self.furnace.lock().unwrap_or_else(|p| p.into_inner());
            let mut out = Vec::new();
            for (conn, s) in map.iter_mut() {
                let recipe = s.input.and_then(|(id, _)| F::recipe_for(s.kind, id));
                let want_total = recipe.map(|r| F::effective_time(s.kind, r.time)).unwrap_or(F::effective_time(s.kind, 200));
                if s.total != want_total {
                    s.total = want_total;
                    s.progress = 0;
                }
                let accepts = match (recipe, s.result) {
                    (Some(r), None) => Some(r),
                    (Some(r), Some((rid, rc))) if rid == r.output && rc + r.count <= 64 => Some(r),
                    _ => None,
                };
                if s.lit_left > 0 {
                    s.lit_left -= 1;
                }
                let lit = s.lit_left > 0;
                let mut slots_dirty = false;
                if !lit && accepts.is_some() {
                    // 点火：耗 1 燃料（lava_bucket 回空桶进燃料格；堆叠异常时空桶丢失见 HANDOFF §5.57）。
                    if let Some((fid, fc)) = s.fuel {
                        if let Some(burn) = F::fuel_ticks(fid) {
                            let bucket = mc_registry::item_id("minecraft:bucket").unwrap_or(0) as i32;
                            let lava = mc_registry::item_id("minecraft:lava_bucket").unwrap_or(0) as i32;
                            if fid == lava && fc == 1 {
                                s.fuel = Some((bucket, 1));
                            } else {
                                s.fuel = if fc > 1 { Some((fid, fc - 1)) } else { None };
                            }
                            s.lit_left = burn;
                            s.lit_total = burn;
                            slots_dirty = true;
                        }
                    }
                }
                if s.lit_left > 0 && accepts.is_some() {
                    let r = accepts.unwrap();
                    let speed = if matches!(s.kind, F::FurnaceKind::Furnace) { 1 } else { F::SPEED_FAST };
                    s.progress += speed;
                    if s.progress >= s.total {
                        // 出炉：输入-1，结果叠加，经验入账待领。
                        if let Some((iid, ic)) = s.input {
                            s.input = if ic > 1 { Some((iid, ic - 1)) } else { None };
                        }
                        s.result = match s.result {
                            None => Some((r.output, r.count)),
                            Some((rid, rc)) => Some((rid, rc + r.count)),
                        };
                        s.xp_due += r.xp;
                        s.progress = 0;
                        slots_dirty = true;
                    }
                } else if accepts.is_none() && s.progress > 0 {
                    // 断料/满格：按 jar 口径回冷（每次 -2，不直接清零）。
                    s.progress = (s.progress - 2).max(0);
                }
                let now = [s.lit_left, s.lit_total, s.progress, s.total];
                if slots_dirty || now != s.last_data {
                    out.push((*conn, s.clone(), slots_dirty));
                }
                s.last_data = now;
            }
            out
        };
        // --- 营火：全服唯一共享格（按 pos 键，多人同看同取；无 GUI，无需同步）。
        // 烤好一批的位置记下来，放锁后直写 redb（P38 锁纪律：IO 不占会话锁）。
        let camp_done: Vec<(i32, i32, i32)> = {
            let mut map = self.campfire.lock().unwrap_or_else(|p| p.into_inner());
            let mut done = Vec::new();
            for (pos, s) in map.iter_mut() {
                for slot in s.slots.iter_mut() {
                    if let Some((id, count, prog)) = *slot {
                        if prog < 0 {
                            continue; // 已烤好等取
                        }
                        if F::campfire_recipe_for(id).is_none() {
                            *slot = None; // 非法输入清掉（防旧存档口径漂移）
                            continue;
                        }
                        let np = prog + 1;
                        if np >= 600 {
                            // 烤好：同格变成品（progress=-1 标记）。
                            if let Some(r) = F::campfire_recipe_for(id) {
                                *slot = Some((r.output, count * r.count, -1));
                                done.push(*pos);
                            }
                        } else {
                            *slot = Some((id, count, np));
                        }
                    }
                }
            }
            done
        };
        self.persist_campfire_list(&camp_done);
        if dirty.is_empty() {
            return;
        }
        let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let Some(hub) = hub else { return };
        for (conn, sess, slots_dirty) in dirty {
            let (window, _) = F::window_menu(sess.kind);
            // A批定性：ticker 下发的窗号可追踪（race 期间非零窗 0x12 来源排查用）。
            debug!("tick_furnaces push conn={conn} win={window} slots_dirty={slots_dirty}");
            if slots_dirty {
                let body = crate::login_route::furnace::build_furnace_content_body(self, conn);
                if let Some(body) = body {
                    hub.unicast(conn, mc_protocol::packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID, body);
                }
            }
            for (i, v) in [sess.lit_left, sess.lit_total, sess.progress, sess.total].iter().enumerate() {
                let vv = (*v).clamp(0, i16::MAX as i32) as i16;
                let mut db = Vec::new();
                mc_protocol::packets::SetContainerData { window_id: window, property: i as i16, value: vv }
                    .encode_body(&mut db);
                hub.unicast(conn, mc_protocol::packets::PLAY_SET_CONTAINER_DATA_S2C_ID, db);
            }
        }
    }

    /// P69：推进全部酿造会话（燃料 + 进度 + 瓶内转化 + 0x12/0x13 差量同步）。
    /// 锁顺序恒为 brew → inventory → hub 克隆，连接侧同序，绝不反序。
    /// 口径（jar `BrewingStandBlockEntity.serverTick` 真值）：
    /// 400 ticks/轮；1 烈焰粉 = 20 次酿造（每次耗 1 用量 + 1 试剂）；
    /// 瓶子原位转化（数量保留）；B返工起中途断料/断燃料时进度暂停不归零
    /// （`remaining` 冻结，来料续跑；旧归零口径见 HANDOFF §5.58）。
    pub(crate) fn tick_brewing(&self) {
        use mc_world::brewing as B;
        let blaze = mc_registry::item_id("minecraft:blaze_powder").unwrap_or(0) as i32;
        // --- pass 1：只持 brew 锁推进，记下槽位/数据变化的连接 ---
        // 槽位变化 -> 下发 0x12 全量；纯数据变化（进度/燃料）-> 只下发 0x13，
        // 避免全量包与 click 回包错位（bot 按序读包，旧全量会盖住新状态）。
        let dirty: Vec<(u64, BrewSession, bool)> = {
            let mut map = self.brew.lock().unwrap_or_else(|p| p.into_inner());
            let mut out = Vec::new();
            for (conn, s) in map.iter_mut() {
                let mut slots_dirty = false;
                // 燃料：用量耗尽且燃料格有烈焰粉 -> 耗 1 粉，补 20 用量。
                if s.fuel_uses <= 0 {
                    if let Some((fid, fc)) = s.fuel {
                        if fid == blaze {
                            s.fuel = if fc > 1 { Some((fid, fc - 1)) } else { None };
                            s.fuel_uses = B::FUEL_USES_PER_POWDER;
                            s.fuel_total = B::FUEL_USES_PER_POWDER;
                            slots_dirty = true;
                        }
                    }
                }
                // 可酿造：试剂在 + 燃料有余 + 至少一瓶命中配方。
                let mut hits: [Option<(i32, usize)>; 3] = [None, None, None];
                if let Some((rid, _)) = s.reagent {
                    if s.fuel_uses > 0 {
                        for (i, b) in s.bottles.iter().enumerate() {
                            if let Some((bid, _, pot)) = b {
                                if let Some((ob, op)) = B::brew_result(*bid, *pot, rid) {
                                    hits[i] = Some((ob, op));
                                }
                            }
                        }
                    }
                }
                if hits.iter().any(|h| h.is_some()) {
                    if s.remaining <= 0 {
                        s.remaining = B::BREW_TICKS;
                        s.total = B::BREW_TICKS;
                    }
                    s.remaining -= 1;
                    if s.remaining <= 0 {
                        // 开锅：每瓶原位转化（数量保留），试剂-1，燃料用量-1。
                        for (i, h) in hits.into_iter().enumerate() {
                            if let Some((ob, op)) = h {
                                if let Some((_, c, _)) = s.bottles[i] {
                                    s.bottles[i] = Some((ob, c, op));
                                }
                            }
                        }
                        if let Some((_, rc)) = s.reagent {
                            s.reagent = if rc > 1 {
                                s.reagent.map(|(id, _)| (id, rc - 1))
                            } else {
                                None
                            };
                        }
                        s.fuel_uses -= 1;
                        s.remaining = 0;
                        slots_dirty = true;
                    }
                } else if s.remaining > 0 {
                    // B返工：断料/断燃料/无命中时暂停不归零（remaining 冻结，来料续跑；
                    // P70 persist 的 remaining/total 口径不变，见 HANDOFF §5.62）。
                    // 注意：暂停期间数据无变化，不会产生脏推送（见下面的 last_data 比较）。
                }
                let now = [s.remaining, s.fuel_uses, s.total, s.fuel_total];
                if slots_dirty || now != s.last_data {
                    out.push((*conn, s.clone(), slots_dirty));
                }
                s.last_data = now;
            }
            out
        };
        if dirty.is_empty() {
            return;
        }
        let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let Some(hub) = hub else { return };
        for (conn, sess, slots_dirty) in dirty {
            // A批定性：ticker 下发的窗号可追踪（race 期间非零窗 0x12 来源排查用）。
            debug!("tick_brewing push conn={conn} win={} slots_dirty={slots_dirty}", mc_world::brewing::WINDOW_ID);
            if slots_dirty {
                let body = crate::login_route::brewing::build_brewing_content_body(self, conn);
                if let Some(body) = body {
                    hub.unicast(conn, mc_protocol::packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID, body);
                }
            }
            for (i, v) in [sess.remaining, sess.fuel_uses, sess.total, sess.fuel_total].iter().enumerate() {
                let vv = (*v).clamp(0, i16::MAX as i32) as i16;
                let mut db = Vec::new();
                mc_protocol::packets::SetContainerData { window_id: mc_world::brewing::WINDOW_ID, property: i as i16, value: vv }
                    .encode_body(&mut db);
                hub.unicast(conn, mc_protocol::packets::PLAY_SET_CONTAINER_DATA_S2C_ID, db);
            }
        }
    }
}
