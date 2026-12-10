//! scoreboard: P86 记分板 + 统计 S2C 扇出（只兼容 26.3/777）。
//!
//! 口径（Pumpkin `update_objectives.rs` / `update_score.rs` /
//! `display_objective.rs` / `award_stats.rs` 全文真值，只读参照、未提交进仓库；
//! 包号三方确认见 `play_scoreboard.rs` 模块头）：
//! - SetObjective（0x6C）：后台建 objective（name/displayname）全服广播 Create；
//!   Join 给新人 unicast 补齐既有 objectives（每队一个 Create 全量参数）。
//! - UpdateScore（0x70）：后台增减分全服广播；Join 补齐既有 scores（全量）。
//! - ResetScore（0x50，P110）：后台删分全服广播（objective Some=单榜 /
//!   None=该人全部），删后 Join 自然不再补齐（无需墓碑）。
//! - DisplayObjective（0x64）：后台设 display slot 全服广播；Join 补齐既有
//!   displays（按槽排序）；空串 = 清槽（hide 语义）。
//! - AwardStats（0x03）：挖掘/死亡等计数器变化时给本人 unicast（per-player 统计，
//!   不进全服广播）；Join 不补（事件驱动，见 `login.rs`）。
//! - 开关 `scoreboard` / `award_stats` 默认关闭，旧包流逐字节不变；生产入口显式打开。
//!
//! 残留：Styled 的完整 style NBT 不做（只发 Blank/Fixed/None）；
//! statistic_id 细分不做（只验 category）；记分板不落盘（内存态，重启清零，
//! 与队伍 `TabTeamState` 同形）。

use crate::broadcast::BroadcastHub;
use mc_protocol::packets;
use std::collections::BTreeMap;
use std::sync::RwLock;

/// 后台记分板操作错误（admin 层按此映射 400 文案）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScoreboardOpError {
    Exists(String),
    UnknownObjective(String),
    UnknownScore(String),
    BadName(String),
    BadEntity(String),
    BadSlot(String),
    BadText(String),
}

/// 单分条目：value + 可选展示（本服后台只发 value，display/number_format 保留扩展）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoreEntry {
    pub value: i32,
    pub display_name: Option<String>,
    pub number_format: Option<packets::NumberFormat>,
}

/// 管理面板展示的 objective 视图（scores 按 entity 排序）。
#[derive(Debug, Clone)]
pub struct ObjectiveView {
    pub name: String,
    pub info: packets::ObjectiveInfo,
    pub scores: Vec<ScoreView>,
}

/// 管理面板展示的单分视图。
#[derive(Debug, Clone)]
pub struct ScoreView {
    pub entity: String,
    pub value: i32,
}

/// 管理面板展示的 display 槽视图（按槽排序）。
#[derive(Debug, Clone)]
pub struct DisplayView {
    pub slot: i32,
    pub objective: String,
}

/// Hub 常驻的记分板状态（`BroadcastHub.scoreboards` 唯一实例；逻辑全在本文件，
/// `broadcast.rs` 只存字段不写逻辑）。
#[derive(Debug, Default)]
pub struct ScoreboardState {
    objectives: RwLock<BTreeMap<String, packets::ObjectiveInfo>>,
    scores: RwLock<BTreeMap<(String, String), ScoreEntry>>,
    displays: RwLock<BTreeMap<i32, String>>,
}

impl ScoreboardState {
    fn objectives(&self) -> std::sync::RwLockReadGuard<'_, BTreeMap<String, packets::ObjectiveInfo>> {
        self.objectives.read().unwrap_or_else(|p| p.into_inner())
    }

    fn scores(&self) -> std::sync::RwLockReadGuard<'_, BTreeMap<(String, String), ScoreEntry>> {
        self.scores.read().unwrap_or_else(|p| p.into_inner())
    }

    fn displays(&self) -> std::sync::RwLockReadGuard<'_, BTreeMap<i32, String>> {
        self.displays.read().unwrap_or_else(|p| p.into_inner())
    }
}

fn check_objective_name(name: &str) -> Result<(), ScoreboardOpError> {
    if name.is_empty() || name.chars().count() > packets::OBJECTIVE_NAME_LIMIT {
        return Err(ScoreboardOpError::BadName(name.to_string()));
    }
    Ok(())
}

fn check_entity_name(name: &str) -> Result<(), ScoreboardOpError> {
    if name.is_empty() || name.chars().count() > packets::SCORE_ENTITY_NAME_LIMIT {
        return Err(ScoreboardOpError::BadEntity(name.to_string()));
    }
    Ok(())
}

fn check_display_text(s: &str) -> Result<(), ScoreboardOpError> {
    if s.chars().count() > packets::SCOREBOARD_TEXT_MAX_CHARS {
        return Err(ScoreboardOpError::BadText(s.to_string()));
    }
    Ok(())
}

impl BroadcastHub {
    /// 记分板快照（objectives 按名排序，scores 按 (objective, entity) 排序，
    /// displays 按槽排序；admin `GET /api/scoreboard` 用）。
    pub fn scoreboard_snapshot(&self) -> (Vec<ObjectiveView>, Vec<DisplayView>) {
        let objectives = self.scoreboards.objectives();
        let scores = self.scoreboards.scores();
        let displays = self.scoreboards.displays();
        let mut out: Vec<ObjectiveView> = objectives
            .iter()
            .map(|(name, info)| {
                let mut sv: Vec<ScoreView> = scores
                    .iter()
                    .filter(|((obj, _), _)| obj == name)
                    .map(|((_, entity), e)| ScoreView { entity: entity.clone(), value: e.value })
                    .collect();
                sv.sort_by(|a, b| a.entity.cmp(&b.entity));
                ObjectiveView { name: name.clone(), info: info.clone(), scores: sv }
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        let mut disp: Vec<DisplayView> = displays
            .iter()
            .map(|(slot, obj)| DisplayView { slot: *slot, objective: obj.clone() })
            .collect();
        disp.sort_by_key(|d| d.slot);
        (out, disp)
    }

    /// 后台建 objective：校验通过则落库并全服广播 Create（含 display 参数）。
    pub fn create_objective(
        &self,
        name: String,
        info: packets::ObjectiveInfo,
    ) -> Result<(), ScoreboardOpError> {
        check_objective_name(&name)?;
        check_display_text(&info.display_name)?;
        {
            let mut objs = self.scoreboards.objectives.write().unwrap_or_else(|p| p.into_inner());
            if objs.contains_key(&name) {
                return Err(ScoreboardOpError::Exists(name));
            }
            objs.insert(name.clone(), info.clone());
        }
        let mut body = Vec::new();
        packets::SetObjective::create(&name, info).encode_body(&mut body);
        self.broadcast_all(None, packets::PLAY_SET_OBJECTIVE_S2C_ID, &body);
        Ok(())
    }

    /// 后台删 objective：落库移除 + 清掉其 scores + 清掉指向它的 displays（逐槽广播空串），
    /// 再全服广播 Remove。未知 objective 返回 Err。
    pub fn remove_objective(&self, name: &str) -> Result<(), ScoreboardOpError> {
        {
            let mut objs = self.scoreboards.objectives.write().unwrap_or_else(|p| p.into_inner());
            if objs.remove(name).is_none() {
                return Err(ScoreboardOpError::UnknownObjective(name.to_string()));
            }
        }
        {
            let mut scores = self.scoreboards.scores.write().unwrap_or_else(|p| p.into_inner());
            scores.retain(|(obj, _), _| obj != name);
        }
        let cleared: Vec<i32> = {
            let mut disp = self.scoreboards.displays.write().unwrap_or_else(|p| p.into_inner());
            let mut hit = Vec::new();
            disp.retain(|slot, obj| {
                if obj == name {
                    hit.push(*slot);
                    false
                } else {
                    true
                }
            });
            hit
        };
        for slot in cleared {
            let mut body = Vec::new();
            packets::DisplayObjective { slot, objective_name: String::new() }.encode_body(&mut body);
            self.broadcast_all(None, packets::PLAY_SET_DISPLAY_OBJECTIVE_S2C_ID, &body);
        }
        let mut body = Vec::new();
        packets::SetObjective::remove(name).encode_body(&mut body);
        self.broadcast_all(None, packets::PLAY_SET_OBJECTIVE_S2C_ID, &body);
        Ok(())
    }

    /// 后台设 display slot：slot 须落在 0..=18；objective 为空串时清槽（无需存在），
    /// 非空时须已存在。校验通过落库并全服广播 DisplayObjective。
    pub fn set_display_slot(
        &self,
        slot: i32,
        objective_name: String,
    ) -> Result<(), ScoreboardOpError> {
        if !(0..=packets::DISPLAY_SLOT_MAX).contains(&slot) {
            return Err(ScoreboardOpError::BadSlot(slot.to_string()));
        }
        if !objective_name.is_empty() {
            check_objective_name(&objective_name)?;
            if !self.scoreboards.objectives().contains_key(&objective_name) {
                return Err(ScoreboardOpError::UnknownObjective(objective_name));
            }
        }
        {
            let mut disp = self.scoreboards.displays.write().unwrap_or_else(|p| p.into_inner());
            if objective_name.is_empty() {
                disp.remove(&slot);
            } else {
                disp.insert(slot, objective_name.clone());
            }
        }
        let mut body = Vec::new();
        packets::DisplayObjective { slot, objective_name }.encode_body(&mut body);
        self.broadcast_all(None, packets::PLAY_SET_DISPLAY_OBJECTIVE_S2C_ID, &body);
        Ok(())
    }

    /// 后台增减分：objective 须存在，entity 须 1..=40 字符；落库并全服广播 UpdateScore。
    pub fn set_score(
        &self,
        objective: &str,
        entity: String,
        value: i32,
    ) -> Result<(), ScoreboardOpError> {
        check_objective_name(objective)?;
        check_entity_name(&entity)?;
        if !self.scoreboards.objectives().contains_key(objective) {
            return Err(ScoreboardOpError::UnknownObjective(objective.to_string()));
        }
        {
            let mut scores = self.scoreboards.scores.write().unwrap_or_else(|p| p.into_inner());
            scores.insert(
                (objective.to_string(), entity.clone()),
                ScoreEntry { value, display_name: None, number_format: None },
            );
        }
        let mut body = Vec::new();
        packets::UpdateScore::set(&entity, objective, value).encode_body(&mut body);
        self.broadcast_all(None, packets::PLAY_SET_SCORE_S2C_ID, &body);
        Ok(())
    }

    /// 后台删分：objective 为 Some 时只删该榜该人（榜须存在、分须存在）；
    /// None 时删该人的所有分（vanilla ResetScore 省略 objective 的语义）。
    /// 落库移除后全服广播 0x50 ResetScore（objective 原样回填）。
    pub fn remove_score(
        &self,
        objective: Option<&str>,
        entity: &str,
    ) -> Result<(), ScoreboardOpError> {
        check_entity_name(entity)?;
        if let Some(obj) = objective {
            check_objective_name(obj)?;
            if !self.scoreboards.objectives().contains_key(obj) {
                return Err(ScoreboardOpError::UnknownObjective(obj.to_string()));
            }
            let removed = {
                let mut scores = self.scoreboards.scores.write().unwrap_or_else(|p| p.into_inner());
                scores.remove(&(obj.to_string(), entity.to_string())).is_some()
            };
            if !removed {
                return Err(ScoreboardOpError::UnknownScore(format!("{entity}/{obj}")));
            }
        } else {
            let removed = {
                let mut scores = self.scoreboards.scores.write().unwrap_or_else(|p| p.into_inner());
                let before = scores.len();
                scores.retain(|(_, e), _| e != entity);
                before - scores.len()
            };
            if removed == 0 {
                return Err(ScoreboardOpError::UnknownScore(entity.to_string()));
            }
        }
        let mut body = Vec::new();
        packets::ResetScore::new(entity, objective.map(str::to_string)).encode_body(&mut body);
        self.broadcast_all(None, packets::PLAY_RESET_SCORE_S2C_ID, &body);
        Ok(())
    }

    /// Join 补齐（`enter_play_inner` Join 序列尾部，P85 队伍补齐之后调用，不插既有包序）：
    /// 1. 既有 objectives 逐个打成 Create 只 unicast 给新人（按名排序）；
    /// 2. 既有 scores 逐个打成 UpdateScore 只 unicast 给新人（按 (objective, entity) 排序）；
    /// 3. 既有 displays 逐个打成 DisplayObjective 只 unicast 给新人（按槽排序）。
    /// 空记分板时零包（旧包流逐字节不变由开关保证）。
    pub fn send_join_scoreboard(&self, conn_id: u64) {
        let objectives: Vec<(String, packets::ObjectiveInfo)> = self
            .scoreboards
            .objectives()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (name, info) in &objectives {
            let mut body = Vec::new();
            packets::SetObjective::create(name, info.clone()).encode_body(&mut body);
            self.unicast(conn_id, packets::PLAY_SET_OBJECTIVE_S2C_ID, body);
        }
        let scores: Vec<((String, String), ScoreEntry)> = self
            .scoreboards
            .scores()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for ((obj, entity), e) in &scores {
            let mut body = Vec::new();
            let mut pkt = packets::UpdateScore::set(entity, obj, e.value);
            pkt.display_name = e.display_name.clone();
            pkt.number_format = e.number_format.clone();
            pkt.encode_body(&mut body);
            self.unicast(conn_id, packets::PLAY_SET_SCORE_S2C_ID, body);
        }
        let displays: Vec<(i32, String)> = self
            .scoreboards
            .displays()
            .iter()
            .map(|(k, v)| (*k, v.clone()))
            .collect();
        for (slot, obj) in &displays {
            let mut body = Vec::new();
            packets::DisplayObjective { slot: *slot, objective_name: obj.clone() }.encode_body(&mut body);
            self.unicast(conn_id, packets::PLAY_SET_DISPLAY_OBJECTIVE_S2C_ID, body);
        }
    }

    /// 给单连接 unicast 一组 AwardStats（per-player 统计，不进全服广播）。
    /// 返回 false = 对端已走（调用方跳过）。
    pub fn unicast_award_stats(
        &self,
        conn_id: u64,
        entries: Vec<packets::StatisticEntry>,
    ) -> bool {
        let mut body = Vec::new();
        packets::AwardStats { entries }.encode_body(&mut body);
        self.unicast(conn_id, packets::PLAY_AWARD_STATS_S2C_ID, body)
    }

    /// 挖掘一次的 AwardStats 包体（category MINED + statistic=block_id + value=1）。
    /// `block_id` 取被挖方块的 block id（u16 → i32）；value 恒 1（绝对值口径，
    /// 后续接累计见模块头残留）。
    pub fn mined_award_body(block_id: u16) -> Vec<u8> {
        let mut body = Vec::new();
        packets::AwardStats {
            entries: vec![packets::StatisticEntry {
                category: packets::STAT_CATEGORY_MINED,
                statistic: block_id as i32,
                value: 1,
            }],
        }
        .encode_body(&mut body);
        body
    }

    /// 死亡一次的 AwardStats 包体（category CUSTOM + statistic Deaths(32) + value=1）。
    pub fn death_award_body() -> Vec<u8> {
        let mut body = Vec::new();
        packets::AwardStats {
            entries: vec![packets::StatisticEntry {
                category: packets::STAT_CATEGORY_CUSTOM,
                statistic: packets::CUSTOM_STAT_DEATHS,
                value: 1,
            }],
        }
        .encode_body(&mut body);
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hub_pair() -> (BroadcastHub, crossbeam_channel::Receiver<crate::QueuedPacket>, crossbeam_channel::Receiver<crate::QueuedPacket>) {
        let hub = BroadcastHub::new();
        let (atx, arx) = crossbeam_channel::unbounded();
        let (btx, brx) = crossbeam_channel::unbounded();
        hub.register_with_name(1, atx, 2, (0.0, 64.0, 0.0), "A".into(), "x".into());
        hub.register_with_name(2, btx, 2, (1.0, 64.0, 0.0), "B".into(), "y".into());
        (hub, arx, brx)
    }

    fn read_objective(rx: &crossbeam_channel::Receiver<crate::QueuedPacket>) -> packets::SetObjective {
        let pkt = rx.try_recv().expect("must receive SetObjective");
        assert_eq!(pkt.id, packets::PLAY_SET_OBJECTIVE_S2C_ID);
        assert_eq!(pkt.id, 0x6C);
        let (v, used) = packets::SetObjective::decode_body(&pkt.body).unwrap();
        assert_eq!(used, pkt.body.len());
        v
    }

    fn read_score(rx: &crossbeam_channel::Receiver<crate::QueuedPacket>) -> packets::UpdateScore {
        let pkt = rx.try_recv().expect("must receive UpdateScore");
        assert_eq!(pkt.id, packets::PLAY_SET_SCORE_S2C_ID);
        assert_eq!(pkt.id, 0x70);
        let (v, used) = packets::UpdateScore::decode_body(&pkt.body).unwrap();
        assert_eq!(used, pkt.body.len());
        v
    }

    fn read_reset(rx: &crossbeam_channel::Receiver<crate::QueuedPacket>) -> packets::ResetScore {
        let pkt = rx.try_recv().expect("must receive ResetScore");
        assert_eq!(pkt.id, packets::PLAY_RESET_SCORE_S2C_ID);
        assert_eq!(pkt.id, 0x50);
        let (v, used) = packets::ResetScore::decode_body(&pkt.body).unwrap();
        assert_eq!(used, pkt.body.len());
        v
    }

    fn read_display(rx: &crossbeam_channel::Receiver<crate::QueuedPacket>) -> packets::DisplayObjective {
        let pkt = rx.try_recv().expect("must receive DisplayObjective");
        assert_eq!(pkt.id, packets::PLAY_SET_DISPLAY_OBJECTIVE_S2C_ID);
        assert_eq!(pkt.id, 0x64);
        let (v, used) = packets::DisplayObjective::decode_body(&pkt.body).unwrap();
        assert_eq!(used, pkt.body.len());
        v
    }

    fn read_stats(rx: &crossbeam_channel::Receiver<crate::QueuedPacket>) -> packets::AwardStats {
        let pkt = rx.try_recv().expect("must receive AwardStats");
        assert_eq!(pkt.id, packets::PLAY_AWARD_STATS_S2C_ID);
        assert_eq!(pkt.id, 0x03);
        let (v, used) = packets::AwardStats::decode_body(&pkt.body).unwrap();
        assert_eq!(used, pkt.body.len());
        v
    }

    #[test]
    fn create_broadcasts_to_everyone_and_validates() {
        let (hub, arx, brx) = hub_pair();
        let info = packets::ObjectiveInfo::plain("Board");
        hub.create_objective("obj".into(), info.clone()).unwrap();
        for rx in [&arx, &brx] {
            let v = read_objective(rx);
            assert_eq!(v.mode, packets::ObjectiveMode::Add);
            assert_eq!(v.objective_name, "obj");
            assert_eq!(v.info.unwrap().display_name, "Board");
        }
        // 重名/坏名/超长文案拒绝且零包。
        assert!(hub.create_objective("obj".into(), info.clone()).is_err());
        assert!(hub.create_objective(String::new(), info.clone()).is_err());
        assert!(hub.create_objective("n".repeat(17), info.clone()).is_err());
        assert!(hub.create_objective("ok".into(), packets::ObjectiveInfo {
            display_name: "x".repeat(257), render_type: packets::RenderType::Integer, number_format: None,
        }).is_err());
        assert!(arx.try_recv().is_err() && brx.try_recv().is_err());
        // 快照按名排序。
        let (objs, _) = hub.scoreboard_snapshot();
        assert_eq!(objs.len(), 1);
        assert_eq!(objs[0].name, "obj");
    }

    #[test]
    fn display_validates_slot_and_existence() {
        let (hub, arx, brx) = hub_pair();
        hub.create_objective("obj".into(), packets::ObjectiveInfo::plain("B")).unwrap();
        for rx in [&arx, &brx] {
            let _ = read_objective(rx);
        }
        hub.set_display_slot(1, "obj".into()).unwrap();
        for rx in [&arx, &brx] {
            let v = read_display(rx);
            assert_eq!((v.slot, v.objective_name.as_str()), (1, "obj"));
        }
        // 未知槽位/未知 objective 拒绝且零包。
        assert!(hub.set_display_slot(-1, "obj".into()).is_err());
        assert!(hub.set_display_slot(19, "obj".into()).is_err());
        assert!(hub.set_display_slot(1, "nope".into()).is_err());
        assert!(arx.try_recv().is_err() && brx.try_recv().is_err());
        // 空串清槽合法。
        hub.set_display_slot(1, String::new()).unwrap();
        for rx in [&arx, &brx] {
            let v = read_display(rx);
            assert!(v.objective_name.is_empty());
        }
    }

    #[test]
    fn set_score_validates_and_broadcasts() {
        let (hub, arx, brx) = hub_pair();
        hub.create_objective("obj".into(), packets::ObjectiveInfo::plain("B")).unwrap();
        for rx in [&arx, &brx] {
            let _ = read_objective(rx);
        }
        hub.set_score("obj", "Steve".into(), 42).unwrap();
        for rx in [&arx, &brx] {
            let v = read_score(rx);
            assert_eq!((v.entity_name.as_str(), v.objective_name.as_str(), v.value), ("Steve", "obj", 42));
        }
        // 未知 objective/坏队员名拒绝且零包。
        assert!(hub.set_score("nope", "Steve".into(), 1).is_err());
        assert!(hub.set_score("obj", String::new(), 1).is_err());
        assert!(hub.set_score("obj", "p".repeat(41), 1).is_err());
        assert!(arx.try_recv().is_err() && brx.try_recv().is_err());
    }

    #[test]
    fn reset_score_broadcasts_and_validates() {
        let (hub, arx, brx) = hub_pair();
        hub.create_objective("obj".into(), packets::ObjectiveInfo::plain("B")).unwrap();
        hub.create_objective("other".into(), packets::ObjectiveInfo::plain("O")).unwrap();
        hub.set_score("obj", "Steve".into(), 42).unwrap();
        hub.set_score("other", "Steve".into(), 7).unwrap();
        hub.set_score("obj", "Alex".into(), 1).unwrap();
        for rx in [&arx, &brx] {
            while rx.try_recv().is_ok() {}
        }
        // 单榜删分：两端各收一个 0x50，objective 原样回填；快照只剩其它分。
        hub.remove_score(Some("obj"), "Steve").unwrap();
        for rx in [&arx, &brx] {
            let v = read_reset(rx);
            assert_eq!((v.entity_name.as_str(), v.objective_name.as_deref()), ("Steve", Some("obj")));
        }
        let (objs, _) = hub.scoreboard_snapshot();
        let steve_scores: Vec<_> = objs.iter().flat_map(|o| o.scores.iter())
            .filter(|s| s.entity == "Steve").collect();
        assert_eq!(steve_scores.len(), 1);
        assert_eq!(steve_scores[0].value, 7);
        // None = 清该人所有分（本例只剩 other/Steve）。
        hub.remove_score(None, "Steve").unwrap();
        for rx in [&arx, &brx] {
            let v = read_reset(rx);
            assert_eq!((v.entity_name.as_str(), v.objective_name), ("Steve", None));
        }
        // 未知榜 / 未知分 / 坏名 / 空人名拒绝且零包。
        assert!(hub.remove_score(Some("nope"), "Steve").is_err());
        assert!(hub.remove_score(Some("obj"), "Steve").is_err());
        assert!(hub.remove_score(None, "Nobody").is_err());
        assert!(hub.remove_score(Some("obj"), "").is_err());
        assert!(hub.remove_score(Some(""), "Alex").is_err());
        assert!(arx.try_recv().is_err() && brx.try_recv().is_err());
    }

    #[test]
    fn remove_clears_scores_and_displays() {
        let (hub, arx, brx) = hub_pair();
        hub.create_objective("obj".into(), packets::ObjectiveInfo::plain("B")).unwrap();
        hub.set_score("obj", "A".into(), 1).unwrap();
        hub.set_display_slot(1, "obj".into()).unwrap();
        for rx in [&arx, &brx] {
            while rx.try_recv().is_ok() {}
        }
        hub.remove_objective("obj").unwrap();
        // 两端各收：清槽空串 + Remove（顺序固定：先清槽后删榜）。
        for rx in [&arx, &brx] {
            let clear = read_display(rx);
            assert!(clear.objective_name.is_empty());
            assert_eq!(clear.slot, 1);
            let rm = read_objective(rx);
            assert_eq!(rm.mode, packets::ObjectiveMode::Remove);
            assert_eq!(rm.objective_name, "obj");
        }
        assert!(arx.try_recv().is_err() && brx.try_recv().is_err());
        let (objs, disp) = hub.scoreboard_snapshot();
        assert!(objs.is_empty() && disp.is_empty());
        assert!(hub.remove_objective("obj").is_err());
    }

    #[test]
    fn join_backfills_in_create_score_display_order() {
        let hub = BroadcastHub::new();
        hub.create_objective("b".into(), packets::ObjectiveInfo::plain("B")).unwrap();
        hub.create_objective("a".into(), packets::ObjectiveInfo::plain("A")).unwrap();
        hub.set_score("b", "Y".into(), 2).unwrap();
        hub.set_score("a", "X".into(), 1).unwrap();
        hub.set_display_slot(1, "a".into()).unwrap();
        let (atx, arx) = crossbeam_channel::unbounded();
        hub.register_with_name(9, atx, 2, (0.0, 64.0, 0.0), "N".into(), "x".into());
        hub.send_join_scoreboard(9);
        // objectives 按名排序：a 先 b 后。
        let o1 = read_objective(&arx);
        let o2 = read_objective(&arx);
        assert_eq!((o1.objective_name.as_str(), o2.objective_name.as_str()), ("a", "b"));
        // scores 按 (objective, entity) 排序。
        let s1 = read_score(&arx);
        let s2 = read_score(&arx);
        assert_eq!((s1.objective_name.as_str(), s2.objective_name.as_str()), ("a", "b"));
        // displays 按槽排序。
        let d = read_display(&arx);
        assert_eq!((d.slot, d.objective_name.as_str()), (1, "a"));
        assert!(arx.try_recv().is_err());
    }

    #[test]
    fn award_stats_helpers_are_byte_exact_and_unicast_only() {
        let (hub, arx, brx) = hub_pair();
        // 挖掘包体：MINED(0) + block 1 + 1。
        let mined = BroadcastHub::mined_award_body(1);
        assert_eq!(mined, vec![0x01, 0x00, 0x01, 0x01]);
        // 死亡包体：CUSTOM(8) + Deaths(32) + 1。
        let death = BroadcastHub::death_award_body();
        assert_eq!(death, vec![0x01, 0x08, 0x20, 0x01]);
        // unicast 只到目标连接。
        assert!(hub.unicast_award_stats(1, vec![packets::StatisticEntry {
            category: packets::STAT_CATEGORY_CUSTOM,
            statistic: packets::CUSTOM_STAT_DEATHS,
            value: 1,
        }]));
        let v = read_stats(&arx);
        assert_eq!(v.entries.len(), 1);
        assert_eq!(v.entries[0].category, 8);
        assert!(brx.try_recv().is_err());
        assert!(!hub.unicast_award_stats(999, vec![]), "offline unicast must fail");
    }
}
