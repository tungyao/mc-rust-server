//! drop_state/growth: 作物/新植物/树苗/树叶的跟踪与生长（只兼容 26.3/777）。
//!
//! 登记/摘除/骨粉同步/测试钩子（`pub`，外部 API 不变）+ 全服唯一 ticker 内的
//! 四个推进（`tick_crops`/`tick_plants`/`tick_saplings`/`tick_leaves`，
//! `pub(super)` 供 `tick::physics_tick` 调用，连接侧绝不调用）。

use super::sessions::{CropEntry, PlantEntry};
use super::DropState;
use crate::broadcast::BroadcastHub;
use crate::timer_spec;
use mc_world::store::{TimerKind, TimerRecord};
use mc_world::MutableWorld;
use std::collections::HashMap;
use std::sync::atomic::Ordering;

impl DropState {
    /// P22：按 `(now - planted) / interval` 算应处 age，到阶段即
    /// `world.set` + 缓存失效 + hub 广播 BlockUpdate（`u64::MAX` 占位 except，
    /// 全体视距内连接都收，含种植者本人）；方块已不是预期旧阶段（被挖/被改）
    /// 则静默摘除，不广播。
    /// P27：interval 按脚下土壤动态取——仍是耕地才减半（`stage_ticks / 2`），
    /// 否则普通速度（耕地被挖/被换后自动回落，无需 retime；只前进不回退）。
    pub(super) fn tick_crops(&self, world: &MutableWorld) {
        let now = self.tick_count.load(Ordering::Relaxed);
        let global = self.stage_ticks.load(Ordering::Relaxed).max(1);
        let due: Vec<(
            (i32, i32, i32),
            u8,
            u64,
            u8,
            &'static mc_world::crops::CropSpec,
        )> = {
            let crops = self.crops.lock().unwrap_or_else(|p| p.into_inner());
            crops
                .iter()
                .map(|(pos, e)| {
                    let soil = world.get(pos.0, pos.1 - 1, pos.2);
                    // 生产用各自表的每阶段 tick（当前四种均为 1200，与小麦一致）；
                    // set_stage_ticks 一旦调小则对全体作物生效（测试钩子，旧语义不变）。
                    let base = if global == mc_world::WHEAT_TICKS_PER_STAGE {
                        e.crop.ticks_per_stage
                    } else {
                        global
                    }
                    .max(1);
                    let interval = if soil == mc_world::FARMLAND_BLOCK_ID {
                        (base / 2).max(1)
                    } else {
                        base
                    };
                    let want = ((now.saturating_sub(e.planted_tick)) / interval)
                        .min(e.crop.max_age as u64) as u8;
                    (*pos, e.stage, e.planted_tick, want, e.crop)
                })
                .filter(|(_, old, _, want, _)| want != old)
                .collect()
        };
        if due.is_empty() {
            return;
        }
        let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let cache = self.cache.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let mut updates: HashMap<(TimerKind, (i32, i32, i32)), TimerRecord> = HashMap::new();
        let mut stale = Vec::new();
        for ((x, y, z), old_stage, planted, want, crop) in due {
            let expected_old = mc_world::crop_stage_id(crop, old_stage);
            if world.get(x, y, z) != expected_old {
                // 已被挖掉或改掉：摘除跟踪，不广播（挖掘路径的 BlockUpdate 已发出）。
                self.crops.lock().unwrap_or_else(|p| p.into_inner()).remove(&(x, y, z));
                stale.push((TimerKind::Crop, (x, y, z)));
                continue;
            }
            if want <= old_stage {
                continue;
            }
            let new_id = mc_world::crop_stage_id(crop, want);
            world.set(x, y, z, new_id);
            if let Some(cache) = &cache {
                cache.invalidate(mc_world::chunk_of_block(x, z));
            }
            if let Some(hub) = &hub {
                let mut body = Vec::new();
                mc_protocol::packets::BlockUpdate { x, y, z, block_id: new_id as i32 }
                    .encode_body(&mut body);
                hub.broadcast(
                    u64::MAX,
                    mc_world::chunk_of_block(x, z),
                    mc_protocol::packets::PLAY_BLOCK_UPDATE_S2C_ID,
                    &body,
                );
            }
            if let Some(e) = self.crops.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&(x, y, z))
            {
                e.stage = want;
            }
            // P39：stage 更新而 planted 不变（口径与内存一致）；同 tick 多条按 pos 去重。
            updates.insert(
                (TimerKind::Crop, (x, y, z)),
                TimerRecord {
                    kind: TimerKind::Crop,
                    pos: (x, y, z),
                    planted_tick: planted,
                    stage: want,
                    spec: timer_spec::p33(crop),
                },
            );
        }
        // 锁已全部释放才做 redb IO（P38 锁纪律）；每 tick 至多一个事务。
        self.clear_timers(&stale);
        self.persist_timers(&updates.into_values().collect::<Vec<_>>());
    }

    /// P22：种下登记（UseItemOn 种植路径调用，落子成功后）。
    /// 旧签名按小麦登记（旧调用方/单测行为不变）；P33 新作物走 [`Self::plant_crop_spec`]。
    pub fn plant_crop(&self, x: i32, y: i32, z: i32) {
        self.plant_crop_spec(&mc_world::crops::WHEAT, x, y, z);
    }

    /// P33：按作物规格登记（种植路由已从种子映射到 `crop`，不再假定小麦）。
    pub fn plant_crop_spec(
        &self,
        crop: &'static mc_world::crops::CropSpec,
        x: i32,
        y: i32,
        z: i32,
    ) {
        let now = self.tick_count.load(Ordering::Relaxed);
        {
            self.crops.lock().unwrap_or_else(|p| p.into_inner()).insert(
                (x, y, z),
                CropEntry { planted_tick: now, stage: 0, crop },
            );
        }
        // P39：种下即写一条 timer，并把当前全局 tick 存为断点基线。
        self.persist_timers(&[TimerRecord {
            kind: TimerKind::Crop,
            pos: (x, y, z),
            planted_tick: now,
            stage: 0,
            spec: timer_spec::p33(crop),
        }]);
    }

    /// P27：某作物的当前跟踪阶段（骨粉同步/e2e 断言用；未跟踪返回 None）。
    pub fn crop_stage(&self, x: i32, y: i32, z: i32) -> Option<u8> {
        self.crops.lock().unwrap_or_else(|p| p.into_inner()).get(&(x, y, z)).map(|e| e.stage)
    }

    /// P27：骨粉推进后同步跟踪（方块已由 `decide_bonemeal` 落子）：
    /// 已跟踪 → stage 更新为催熟后值（ticker 后续从此继续，不跳变）；
    /// 未跟踪（重启后未认领等边缘）→ 按现状补登记，避免此后生长停滞。
    /// 旧签名按小麦同步（旧调用方/单测行为不变）；P33 走 [`Self::apply_bonemeal_crop_spec`]。
    pub fn apply_bonemeal_crop(&self, x: i32, y: i32, z: i32, new_stage: u8) {
        self.apply_bonemeal_crop_spec(&mc_world::crops::WHEAT, x, y, z, new_stage);
    }

    /// P33：按作物规格同步骨粉催熟后的阶段。
    pub fn apply_bonemeal_crop_spec(
        &self,
        crop: &'static mc_world::crops::CropSpec,
        x: i32,
        y: i32,
        z: i32,
        new_stage: u8,
    ) {
        let now = self.tick_count.load(Ordering::Relaxed);
        let rec = {
            let mut crops = self.crops.lock().unwrap_or_else(|p| p.into_inner());
            match crops.get_mut(&(x, y, z)) {
                Some(e) => {
                    e.stage = new_stage;
                    TimerRecord {
                        kind: TimerKind::Crop,
                        pos: (x, y, z),
                        planted_tick: e.planted_tick,
                        stage: new_stage,
                        spec: timer_spec::p33(crop),
                    }
                }
                None => {
                    crops.insert(
                        (x, y, z),
                        CropEntry { planted_tick: now, stage: new_stage, crop },
                    );
                    TimerRecord {
                        kind: TimerKind::Crop,
                        pos: (x, y, z),
                        planted_tick: now,
                        stage: new_stage,
                        spec: timer_spec::p33(crop),
                    }
                }
            }
        };
        // P39：骨粉推进后同步 stage（planted 不变），避免重启回到催熟前阶段。
        self.persist_timers(&[rec]);
    }

    /// P22：挖掉/移除时摘除跟踪（挖掘路径调用；ticker 内的懒摘除是兜底）。
    pub fn uproot_crop(&self, x: i32, y: i32, z: i32) {
        let removed = self.crops.lock().unwrap_or_else(|p| p.into_inner()).remove(&(x, y, z));
        if removed.is_some() {
            self.clear_timer(TimerKind::Crop, (x, y, z));
        }
    }

    /// P22：跟踪中的作物数（e2e/诊断用）。
    pub fn crop_count(&self) -> usize {
        self.crops.lock().unwrap_or_else(|p| p.into_inner()).len()
    }

    /// P22/P33 测试钩子：覆盖每阶段 tick 数（生产值 `WHEAT_TICKS_PER_STAGE` = 1200，
    /// 即 60s；e2e/单测用小值加速，验证真实 ticker 路径而非伪造时钟）。
    /// 一旦调离生产值，对**所有**作物统一生效（四种作物生产值相同）。
    pub fn set_stage_ticks(&self, n: u64) {
        self.stage_ticks.store(n.max(1), Ordering::Relaxed);
    }

    /// P22 测试钩子：把某作物的种下 tick 改写为指定值（模拟流逝），返回是否命中。
    /// 生产代码不用；`set_stage_ticks` 调小间隔后一般不需要它。
    /// 注意：`planted_tick` 是绝对 tick（`tick_count` 坐标系），回拨过大—
    /// 即早于 `tick_count` 减去 `stage_ticks*7`—会直接跳到成熟，这是预期语义。
    pub fn retime_crop(&self, x: i32, y: i32, z: i32, planted_tick: u64) -> bool {
        let rec = {
            let mut crops = self.crops.lock().unwrap_or_else(|p| p.into_inner());
            match crops.get_mut(&(x, y, z)) {
                Some(e) => {
                    e.planted_tick = planted_tick;
                    Some(TimerRecord {
                        kind: TimerKind::Crop,
                        pos: (x, y, z),
                        planted_tick,
                        stage: e.stage,
                        spec: timer_spec::p33(e.crop),
                    })
                }
                None => None,
            }
        };
        if let Some(rec) = rec {
            self.persist_timers(&[rec]);
            true
        } else {
            false
        }
    }

    // -----------------------------------------------------------------------
    // P37：新植物跟踪与生长（与旧 crops/saplings 分表，旧行为不受影响）
    // -----------------------------------------------------------------------

    /// 新植物种下登记。`facing` 只对可可有意义（0..3）。
    pub fn plant_kind(
        &self,
        kind: mc_world::crops::PlantKind,
        x: i32,
        y: i32,
        z: i32,
        facing: u8,
    ) {
        let now = self.tick_count.load(Ordering::Relaxed);
        {
            self.plants.lock().unwrap_or_else(|p| p.into_inner()).insert(
                (x, y, z),
                PlantEntry { kind, planted_tick: now, stage: 0, facing, fruit_done: false },
            );
        }
        // P39：P37 五种模型统一登记，age/tree/vertical/side 各有自己的 spec 编号。
        self.persist_timers(&[Self::plant_timer(kind, (x, y, z), now, 0, false)]);
    }

    /// 新植物挖掉/连带摘除（ticker 内的懒摘除是兜底）。
    pub fn uproot_plant(&self, x: i32, y: i32, z: i32) {
        let removed = self.plants.lock().unwrap_or_else(|p| p.into_inner()).remove(&(x, y, z));
        if let Some(e) = removed {
            self.clear_timer(Self::plant_timer_kind(e.kind), (x, y, z));
        }
    }

    /// 跟踪中的新植物数（e2e/诊断用）。
    pub fn plant_count(&self) -> usize {
        self.plants.lock().unwrap_or_else(|p| p.into_inner()).len()
    }

    /// 新植物当前阶段（age/高度；树恒 0）。
    pub fn plant_stage(&self, x: i32, y: i32, z: i32) -> Option<u8> {
        self.plants.lock().unwrap_or_else(|p| p.into_inner()).get(&(x, y, z)).map(|e| e.stage)
    }

    /// P37 测试钩子：整体调整新植物每阶段 tick（生产值同小麦 1200）。
    pub fn set_plant_ticks(&self, n: u64) {
        self.plant_ticks.store(n.max(1), Ordering::Relaxed);
    }

    /// 骨粉推进后同步新植物跟踪（方块已由 `decide_bonemeal` 落子）。
    pub fn apply_bonemeal_plant(&self, world: &MutableWorld, x: i32, y: i32, z: i32, new_id: u16) {
        use mc_world::crops::{vertical_spec_of, PlantKind};
        let stage = match mc_world::plant_at(new_id) {
            Some((PlantKind::Age(_), age)) => age,
            Some((PlantKind::Side(_), age)) => age,
            Some((PlantKind::Vertical(spec), _)) => {
                // 竖向：从基部往上数已长段数（点击哪一段都不影响计数）。
                let mut base_y = y;
                while vertical_spec_of(world.get(x, base_y - 1, z)).map(|s| s.name) == Some(spec.name) {
                    base_y -= 1;
                }
                let mut h = 0u8;
                while vertical_spec_of(world.get(x, base_y + h as i32, z)).map(|s| s.name) == Some(spec.name) {
                    h += 1;
                }
                h.saturating_sub(1)
            }
            _ => 0,
        };
        let now = self.tick_count.load(Ordering::Relaxed);
        let rec = {
            let mut plants = self.plants.lock().unwrap_or_else(|p| p.into_inner());
            match plants.get_mut(&(x, y, z)) {
                Some(e) => {
                    e.stage = e.stage.max(stage);
                    Some(Self::plant_timer(e.kind, (x, y, z), e.planted_tick, e.stage, e.fruit_done))
                }
                None => {
                    let kind = mc_world::plant_at(new_id).map(|(k, _)| k).unwrap_or(
                        mc_world::crops::PlantKind::Age(&mc_world::crops::NETHER_WART),
                    );
                    plants.insert(
                        (x, y, z),
                        PlantEntry {
                            kind,
                            planted_tick: now,
                            stage,
                            facing: 0,
                            fruit_done: false,
                        },
                    );
                    Some(Self::plant_timer(kind, (x, y, z), now, stage, false))
                }
            }
        };
        // P39：骨粉后 planted 不变、stage 与内存同步，重启不回退到催熟前。
        if let Some(rec) = rec {
            self.persist_timers(&[rec]);
        }
    }

    /// P37：按物种规格立即长树（骨粉/ticker 共用），土壤与占位口径同 P26。
    pub fn grow_tree_kind_now(
        &self,
        world: &MutableWorld,
        x: i32,
        y: i32,
        z: i32,
        spec: &'static mc_world::crops::TreeSpec,
    ) -> bool {
        if world.get(x, y, z) != spec.sapling_id {
            self.uproot_plant(x, y, z);
            return false;
        }
        if !mc_world::is_crop_soil(world.get(x, y - 1, z)) {
            self.uproot_plant(x, y, z);
            return false;
        }
        let mut placed = Vec::new();
        for (pos, id) in mc_world::crops::sapling_tree_blocks(spec, x, y, z) {
            if pos == (x, y, z) || world.get(pos.0, pos.1, pos.2) == mc_world::AIR_BLOCK_ID {
                world.set(pos.0, pos.1, pos.2, id);
                placed.push((pos, id));
            }
        }
        let mut chunks = std::collections::HashSet::new();
        for ((bx, _, bz), _) in &placed {
            chunks.insert(mc_world::chunk_of_block(*bx, *bz));
        }
        let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let cache = self.cache.lock().unwrap_or_else(|p| p.into_inner()).clone();
        if let Some(cache) = &cache {
            for c in chunks {
                cache.invalidate(c);
            }
        }
        if let Some(hub) = &hub {
            // P80：同 section 多格合批 0x56，单格仍 0x08（`broadcast_placed` 内部分流）。
            Self::broadcast_placed(hub, &placed);
        }
        self.uproot_plant(x, y, z);
        true
    }

    fn emit_block_update(&self, hub: &std::sync::Arc<BroadcastHub>, x: i32, y: i32, z: i32, id: u16) {
        let mut body = Vec::new();
        mc_protocol::packets::BlockUpdate { x, y, z, block_id: id as i32 }.encode_body(&mut body);
        hub.broadcast(
            u64::MAX,
            mc_world::chunk_of_block(x, z),
            mc_protocol::packets::PLAY_BLOCK_UPDATE_S2C_ID,
            &body,
        );
    }

    /// P80：多格落子按 section 合批广播（长树/世界编辑类调用）。
    ///
    /// - `placed` 按 [`mc_protocol::packets::section_of_block`] 分组（BTreeMap，
    ///   section 坐标升序广播，包序确定）；
    /// - 组内 ≥2 格 → 一个 `SectionBlocksUpdate`（0x56，Pumpkin 26.3 口径，
    ///   无 suppress_light_updates 字段）；
    /// - 组内单格 → 沿用 0x08（[`Self::emit_block_update`]，既有包流逐字节不变）。
    /// 广播口径与 0x08 完全相同：全体扇出（`except=u64::MAX`，操作者本人也经
    /// outbox 收包）+ 视距按该 section 所属 chunk 判定（section x/z 即 chunk x/z）。
    pub(super) fn broadcast_placed(hub: &std::sync::Arc<BroadcastHub>, placed: &[((i32, i32, i32), u16)]) {
        use std::collections::BTreeMap;
        let mut groups: BTreeMap<(i32, i32, i32), Vec<(i32, i32, i32, u16)>> = BTreeMap::new();
        for ((x, y, z), id) in placed {
            groups
                .entry(mc_protocol::packets::section_of_block(*x, *y, *z))
                .or_default()
                .push((*x, *y, *z, *id));
        }
        for (section, cells) in &groups {
            if cells.len() < 2 {
                let (x, y, z, id) = cells[0];
                let mut body = Vec::new();
                mc_protocol::packets::BlockUpdate { x, y, z, block_id: id as i32 }
                    .encode_body(&mut body);
                hub.broadcast(
                    u64::MAX,
                    mc_world::chunk_of_block(x, z),
                    mc_protocol::packets::PLAY_BLOCK_UPDATE_S2C_ID,
                    &body,
                );
                continue;
            }
            let entries = cells
                .iter()
                .map(|(x, y, z, id)| mc_protocol::packets::SectionBlockEntry {
                    x: *x,
                    y: *y,
                    z: *z,
                    block_id: *id,
                })
                .collect();
            let update = mc_protocol::packets::SectionBlocksUpdate::new(*section, entries);
            let mut body = Vec::new();
            update.encode_body(&mut body);
            hub.broadcast(
                u64::MAX,
                mc_core::ChunkPos(section.0, section.2),
                mc_protocol::packets::PLAY_SECTION_BLOCKS_UPDATE_S2C_ID,
                &body,
            );
        }
    }

    /// 新植物单格成长的缓存失效 + hub 广播。
    fn commit_plant_block(&self, x: i32, y: i32, z: i32, id: u16) {
        if let Some(cache) = self.cache.lock().unwrap_or_else(|p| p.into_inner()).clone() {
            cache.invalidate(mc_world::chunk_of_block(x, z));
        }
        if let Some(hub) = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone() {
            self.emit_block_update(&hub, x, y, z, id);
        }
    }

    /// P37 生长间隔：生产用各自规格；测试钩子一旦调离生产值则全体统一生效。
    /// 耕地加速只对原本适用的 age 作物开启（瓜梗/南瓜梗/火把花/猪笼草）。
    fn plant_interval(&self, spec_ticks: u64, farmland_boost: bool, soil: u16) -> u64 {
        let global = self.plant_ticks.load(Ordering::Relaxed);
        let base = if global == mc_world::WHEAT_TICKS_PER_STAGE { spec_ticks } else { global }.max(1);
        if farmland_boost && soil == mc_world::FARMLAND_BLOCK_ID {
            (base / 2).max(1)
        } else {
            base
        }
    }

    /// 全服唯一 50ms ticker 内推进全部新植物；连接侧绝不调用。
    pub(super) fn tick_plants(&self, world: &MutableWorld) {
        use mc_world::crops::{
            age_for_elapsed, age_stage_id, cocoa_state, fruit_neighbors, pitcher_states,
            vertical_spec_of, PlantKind,
        };
        let now = self.tick_count.load(Ordering::Relaxed);
        let entries: Vec<((i32, i32, i32), PlantEntry)> = self
            .plants
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|(pos, e)| (*pos, *e))
            .collect();
        // P39：同一 tick 的多次推进按 pos 去重，循环结束后一次性写 redb。
        let mut updates: HashMap<(TimerKind, (i32, i32, i32)), TimerRecord> = HashMap::new();
        for ((x, y, z), e) in entries {
            match e.kind {
                PlantKind::Age(spec) => {
                    let old_id = if spec.name == "pitcher_crop" {
                        pitcher_states(e.stage).0
                    } else {
                        age_stage_id(spec, e.stage)
                    };
                    if world.get(x, y, z) != old_id {
                        self.uproot_plant(x, y, z);
                        continue;
                    }
                    let interval = self.plant_interval(
                        spec.ticks_per_stage,
                        spec.farmland_boost,
                        world.get(x, y - 1, z),
                    );
                    let want = age_for_elapsed(now - e.planted_tick, interval, spec.max_age);
                    if want > e.stage {
                        let new_id = age_stage_id(spec, want);
                        world.set(x, y, z, new_id);
                        self.commit_plant_block(x, y, z, new_id);
                        if spec.name == "pitcher_crop" {
                            let (_, upper) = pitcher_states(want);
                            if world.get(x, y + 1, z) == mc_world::AIR_BLOCK_ID {
                                world.set(x, y + 1, z, upper);
                                self.commit_plant_block(x, y + 1, z, upper);
                            }
                        }
                        let mut grown = e;
                        grown.stage = want;
                        if let Some(slot) = self.plants.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&(x, y, z)) {
                            *slot = grown;
                        }
                        updates.insert(
                            (TimerKind::Crop, (x, y, z)),
                            Self::plant_timer(PlantKind::Age(spec), (x, y, z), e.planted_tick, want, e.fruit_done),
                        );
                    }
                    // 瓜果：成熟后在邻格落整块瓜（每株仅一次）。
                    if !e.fruit_done && want >= spec.max_age {
                        if let Some(fruit) = spec.fruit {
                            if let Some((fx, fy, fz)) = fruit_neighbors(x, y, z)
                                .into_iter()
                                .find(|p| mc_world::is_replaceable(world.get(p.0, p.1, p.2)))
                            {
                                world.set(fx, fy, fz, fruit.block_id);
                                self.commit_plant_block(fx, fy, fz, fruit.block_id);
                                if let Some(slot) =
                                    self.plants.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&(x, y, z))
                                {
                                    slot.fruit_done = true;
                                }
                                updates.insert(
                                    (TimerKind::Crop, (x, y, z)),
                                    Self::plant_timer(PlantKind::Age(spec), (x, y, z), e.planted_tick, want, true),
                                );
                            }
                        }
                    }
                }
                PlantKind::Tree(spec) => {
                    let interval = self.plant_interval(spec.grow_ticks, false, world.get(x, y - 1, z));
                    if now.saturating_sub(e.planted_tick) >= interval {
                        self.grow_tree_kind_now(world, x, y, z, spec);
                    } else if world.get(x, y, z) != spec.sapling_id {
                        self.uproot_plant(x, y, z);
                    }
                }
                PlantKind::Vertical(spec) => {
                    if vertical_spec_of(world.get(x, y, z)).map(|s| s.name) != Some(spec.name) {
                        self.uproot_plant(x, y, z);
                        continue;
                    }
                    if e.stage >= spec.max_height - 1 {
                        continue;
                    }
                    let interval = self.plant_interval(spec.ticks_per_stage, false, world.get(x, y - 1, z));
                    if now.saturating_sub(e.planted_tick) < interval {
                        continue;
                    }
                    // stage=0 表示只有基部，新一段落在 y+1；stage=1 落在 y+2。
                    let (nx, ny, nz) = (x, y + e.stage as i32 + 1, z);
                    if world.get(nx, ny, nz) != mc_world::AIR_BLOCK_ID {
                        continue;
                    }
                    let new_id = (spec.state_fn)(e.stage);
                    world.set(nx, ny, nz, new_id);
                    self.commit_plant_block(nx, ny, nz, new_id);
                    if let Some(slot) = self.plants.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&(x, y, z)) {
                        slot.stage += 1;
                        slot.planted_tick = now;
                    }
                    // P39：竖著作物每长一段把 planted 重置为 now（与内存同口径）。
                    updates.insert(
                        (TimerKind::Crop, (x, y, z)),
                        Self::plant_timer(PlantKind::Vertical(spec), (x, y, z), now, e.stage + 1, false),
                    );
                }
                PlantKind::Side(spec) => {
                    if world.get(x, y, z) != cocoa_state(e.stage, e.facing) {
                        self.uproot_plant(x, y, z);
                        continue;
                    }
                    let (sx, sy, sz) = mc_world::crops::cocoa_support_pos(x, y, z, e.facing);
                    if world.get(sx, sy, sz) != spec.support_id {
                        self.uproot_plant(x, y, z);
                        continue;
                    }
                    let interval = self.plant_interval(spec.ticks_per_stage, false, world.get(sx, sy, sz));
                    let want = age_for_elapsed(now - e.planted_tick, interval, spec.max_age);
                    if want > e.stage {
                        let new_id = cocoa_state(want, e.facing);
                        world.set(x, y, z, new_id);
                        self.commit_plant_block(x, y, z, new_id);
                        if let Some(slot) = self.plants.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&(x, y, z)) {
                            slot.stage = want;
                        }
                        updates.insert(
                            (TimerKind::Crop, (x, y, z)),
                            Self::plant_timer(PlantKind::Side(spec), (x, y, z), e.planted_tick, want, false),
                        );
                    }
                }
            }
        }
        // P39：锁已释放，才把本 tick 的阶段推进合成一个事务写盘。
        self.persist_timers(&updates.into_values().collect::<Vec<_>>());
    }

    /// P26：种下树苗登记（UseItemOn 种植路径调用，落子成功后）。
    pub fn plant_sapling(&self, x: i32, y: i32, z: i32) {
        let now = self.tick_count.load(Ordering::Relaxed);
        {
            self.saplings
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert((x, y, z), now);
        }
        // P39：橡树苗 spec=0（P37 其它树种走 plants 表，spec 带 TREE tag）。
        self.persist_timers(&[TimerRecord {
            kind: TimerKind::Sapling,
            pos: (x, y, z),
            planted_tick: now,
            stage: 0,
            spec: 0,
        }]);
    }

    /// P26：树苗被挖/所在土被挖时摘除跟踪（挖掘路径调用；ticker 懒摘除是兜底）。
    pub fn uproot_sapling(&self, x: i32, y: i32, z: i32) {
        let removed = self.saplings.lock().unwrap_or_else(|p| p.into_inner()).remove(&(x, y, z));
        if removed.is_some() {
            self.clear_timer(TimerKind::Sapling, (x, y, z));
        }
    }

    /// P26：跟踪中的树苗数（e2e/诊断用）。
    pub fn sapling_count(&self) -> usize {
        self.saplings.lock().unwrap_or_else(|p| p.into_inner()).len()
    }

    /// P26 测试钩子：覆盖树苗生长 tick 数（生产 `SAPLING_GROW_TICKS` = 7200 ≈ 6min）。
    pub fn set_sapling_ticks(&self, n: u64) {
        self.sapling_ticks.store(n.max(1), Ordering::Relaxed);
    }

    /// P27：立即长树（骨粉催熟用；ticker 到期长树复用同一函数）：
    /// - 树苗格已不是树苗（被挖/被改）→ 摘除跟踪，返回 false；
    /// - 土壤（y-1）不是草/泥土/耕地 → 摘除跟踪，返回 false；
    /// - 否则按 `mc_world::sapling_oak_blocks` 落子（树苗格恒变原木，其余只在空气时放，
    ///   被占跳过不覆盖玩家建筑），受影响 chunk 失效，多格变更按 section 合批 hub 广播
    ///   （同 section ≥2 格走 0x56，单格仍 0x08，见 `broadcast_placed`），
    ///   摘除跟踪，返回 true。
    pub fn grow_sapling_now(&self, world: &MutableWorld, x: i32, y: i32, z: i32) -> bool {
        if world.get(x, y, z) != mc_world::OAK_SAPLING_BLOCK_ID {
            self.uproot_sapling(x, y, z);
            return false;
        }
        let soil = world.get(x, y - 1, z);
        if !mc_world::is_crop_soil(soil) {
            self.uproot_sapling(x, y, z);
            return false;
        }
        let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let cache = self.cache.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let mut placed: Vec<((i32, i32, i32), u16)> = Vec::new();
        for (pos, id) in mc_world::sapling_oak_blocks(x, y, z) {
            if pos == (x, y, z) {
                world.set(pos.0, pos.1, pos.2, id);
                placed.push((pos, id));
            } else if world.get(pos.0, pos.1, pos.2) == mc_world::AIR_BLOCK_ID {
                world.set(pos.0, pos.1, pos.2, id);
                placed.push((pos, id));
            }
        }
        if let Some(cache) = &cache {
            use std::collections::HashSet;
            let mut chunks: HashSet<mc_core::ChunkPos> = HashSet::new();
            for ((bx, _, bz), _) in &placed {
                chunks.insert(mc_world::chunk_of_block(*bx, *bz));
            }
            for c in chunks {
                cache.invalidate(c);
            }
        }
        if let Some(hub) = &hub {
            // P80：同 section 多格合批 0x56，单格仍 0x08（`broadcast_placed` 内部分流）。
            Self::broadcast_placed(hub, &placed);
        }
        self.uproot_sapling(x, y, z);
        true
    }

    /// P26：树苗到期长成小橡树（全服唯一 ticker 内，连接侧绝不调用）。
    /// 到期条件：`now - planted >= sapling_ticks`；落子走 [`Self::grow_sapling_now`]。
    pub(super) fn tick_saplings(&self, world: &MutableWorld) {
        let now = self.tick_count.load(Ordering::Relaxed);
        let interval = self.sapling_ticks.load(Ordering::Relaxed).max(1);
        let due: Vec<(i32, i32, i32)> = {
            let saplings = self.saplings.lock().unwrap_or_else(|p| p.into_inner());
            saplings
                .iter()
                .filter(|(_, planted)| now.saturating_sub(**planted) >= interval)
                .map(|(pos, _)| *pos)
                .collect()
        };
        if due.is_empty() {
            return;
        }
        for (x, y, z) in due {
            self.grow_sapling_now(world, x, y, z);
        }
    }

    /// P27 测试钩子：覆盖树叶 decay 延迟（生产 `LEAF_DECAY_TICKS` = 100 ≈ 5s）。
    pub fn set_leaf_decay_ticks(&self, n: u64) {
        self.leaf_decay_ticks.store(n.max(1), Ordering::Relaxed);
    }

    /// P27：decay 观察中的树叶数（e2e/诊断用）。
    pub fn leaf_pending_count(&self) -> usize {
        self.pending_leaves.lock().unwrap_or_else(|p| p.into_inner()).len()
    }

    /// P27：原木被挖后，把周围 [`mc_world::LEAF_DECAY_RADIUS`] 内树叶纳入 decay 观察
    ///（挖掘路径调用；`or_insert` 保留最早登记时刻，多次挖同一片不续命）。
    pub fn schedule_leaf_decay_around(&self, world: &MutableWorld, x: i32, y: i32, z: i32) {
        let now = self.tick_count.load(Ordering::Relaxed);
        let r = mc_world::LEAF_DECAY_RADIUS;
        let mut added = Vec::new();
        {
            let mut pending = self.pending_leaves.lock().unwrap_or_else(|p| p.into_inner());
            for dx in -r..=r {
                for dy in -r..=r {
                    for dz in -r..=r {
                        let p = (x + dx, y + dy, z + dz);
                        let id = world.get(p.0, p.1, p.2);
                        if id == mc_world::OAK_LEAVES_BLOCK_ID
                            || mc_world::crops::tree_spec_for_leaves(id).is_some()
                        {
                            // or_insert 保留最早登记时刻，多次挖同一片不续命。
                            if let std::collections::hash_map::Entry::Vacant(e) = pending.entry(p) {
                                e.insert(now);
                                added.push(p);
                            }
                        }
                    }
                }
            }
        }
        // P39：新登记的观察写 timer；已有观察不续命、不重写。
        self.persist_timers(&added.into_iter().map(|pos| TimerRecord {
            kind: TimerKind::Leaf,
            pos,
            planted_tick: now,
            stage: 0,
            spec: 0,
        }).collect::<Vec<_>>());
    }

    /// P27：半径内是否有橡木原木（有即有支撑，不 decay；简化判定，见 HANDOFF §5）。
    fn has_log_nearby(world: &MutableWorld, x: i32, y: i32, z: i32) -> bool {
        let r = mc_world::LEAF_DECAY_RADIUS;
        for dx in -r..=r {
            for dy in -r..=r {
                for dz in -r..=r {
                    let id = world.get(x + dx, y + dy, z + dz);
                    if id == mc_world::OAK_LOG_BLOCK_ID
                        || mc_world::crops::tree_spec_for_log(id).is_some()
                    {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// P27：失支撑树叶随全局 ticker 消失（连接侧绝不调用）：
    /// - 已不是树叶（被挖/被改）→ 摘除观察；半径内有原木 → 有支撑，摘除观察；
    /// - 否则登记满 `leaf_decay_ticks` 后：设空气 + decay 掉落生成实体
    ///  （`leaf_decay_drops`：树苗/木棍口径 + 1/200 苹果）+ 缓存失效 + hub 广播。
    ///   掉落实体靠各连接 `tick_drops` 的视距补发自动同步（ticker 内无 socket，不直接发包）。
    pub(super) fn tick_leaves(&self, world: &MutableWorld) {
        let now = self.tick_count.load(Ordering::Relaxed);
        let delay = self.leaf_decay_ticks.load(Ordering::Relaxed).max(1);
        let due: Vec<(i32, i32, i32)> = {
            let pending = self.pending_leaves.lock().unwrap_or_else(|p| p.into_inner());
            pending
                .iter()
                .filter(|(_, since)| now.saturating_sub(**since) >= delay)
                .map(|(pos, _)| *pos)
                .collect()
        };
        if due.is_empty() {
            return;
        }
        let hub = self.hub.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let cache = self.cache.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let mut stale = Vec::new();
        for (x, y, z) in due {
            let leaf = world.get(x, y, z);
            let is_leaf = leaf == mc_world::OAK_LEAVES_BLOCK_ID
                || mc_world::crops::tree_spec_for_leaves(leaf).is_some();
            if !is_leaf {
                self.pending_leaves.lock().unwrap_or_else(|p| p.into_inner()).remove(&(x, y, z));
                stale.push((TimerKind::Leaf, (x, y, z)));
                continue;
            }
            if Self::has_log_nearby(world, x, y, z) {
                self.pending_leaves.lock().unwrap_or_else(|p| p.into_inner()).remove(&(x, y, z));
                stale.push((TimerKind::Leaf, (x, y, z)));
                continue;
            }
            world.set(x, y, z, mc_world::AIR_BLOCK_ID);
            // 橡树沿用 P27 苹果口径；新树种按各自树叶掉落（对应树苗/木棍）。
            let decay = if leaf == mc_world::OAK_LEAVES_BLOCK_ID {
                mc_world::drops::leaf_decay_drops(x, y, z, world.seed())
            } else {
                mc_world::drops_for_block(leaf, x, y, z, world.seed())
            };
            for d in decay {
                let rest = world.drop_rest_y(x, z, y) as f64;
                let mut items = self.items.lock().unwrap_or_else(|p| p.into_inner());
                let _ = items.spawn(
                    self.alloc_id(),
                    d.item_id,
                    d.count,
                    x as f64 + 0.5,
                    y as f64 + 0.5,
                    z as f64 + 0.5,
                    rest,
                );
            }
            if let Some(cache) = &cache {
                cache.invalidate(mc_world::chunk_of_block(x, z));
            }
            if let Some(hub) = &hub {
                let mut body = Vec::new();
                mc_protocol::packets::BlockUpdate { x, y, z, block_id: mc_world::AIR_BLOCK_ID as i32 }
                    .encode_body(&mut body);
                hub.broadcast(
                    u64::MAX,
                    mc_world::chunk_of_block(x, z),
                    mc_protocol::packets::PLAY_BLOCK_UPDATE_S2C_ID,
                    &body,
                );
            }
            self.pending_leaves.lock().unwrap_or_else(|p| p.into_inner()).remove(&(x, y, z));
            stale.push((TimerKind::Leaf, (x, y, z)));
        }
        // P39：观察结束（decay/被挖/恢复支撑）都删 timer，重启不再重复 decay。
        self.clear_timers(&stale);
    }
}
