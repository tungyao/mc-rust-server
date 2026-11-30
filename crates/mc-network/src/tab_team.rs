//! tab_team: P85 Tab 头尾文案 + 玩家队伍实包扇出（只兼容 26.3/777）。
//!
//! 口径（Pumpkin `tab_list.rs` / `set_player_team.rs` 全文真值，只读参照、未提交
//! 进仓库；包号三方确认见 `play_tab.rs` 模块头）：
//! - TabList（0x7D）：Join 完成后全服广播一次（header 模板原文 + footer 的
//!   `{online}` 占位替换为当前在线数）；后台 `/api/tab` 改文案后全服重发；
//!   退服后重发（注销之后，在线数已是最新，逝者不收）。
//! - 队伍（0x6F）：hub 常驻队伍表（默认全体队 `all`；后台可建队）；每人进服先
//!   unicast 补齐既有队伍状态（每队一个 Create，成员全量），再把新人加入默认队
//!   并全服广播 AddPlayers（含新人自己，客户端需要自己的队员身份，与 P81 0x47
//!   同形）；退服从所有队伍移除并向其它在线广播 RemovePlayers（注销前，逝者不收）。
//! - 开关 `tab_list` / `player_team` 默认关闭，旧包流逐字节不变；生产入口显式打开。
//!
//! 残留：队伍删除端点不做（删队需求出现再加，只增不减避免误删同步）；
//! display/prefix/suffix 带样式 component 不做（只纯文本，见 `play_tab.rs`）；
//! `{online}` 只替换 footer/header 中的字面占位，不做其它模板语法。

use crate::broadcast::BroadcastHub;
use mc_protocol::packets;
use std::collections::{BTreeSet, HashMap};
use std::sync::RwLock;

/// 默认 Tab 头（与 `NetConfig::STATUS_MOTD` 同值，刻意解耦：hub 不依赖 config）。
pub const DEFAULT_TAB_HEADER: &str = "Rust MC 26.3 (777) self-made";
/// 默认 Tab 尾模板（`{online}` 发送时替换为当前在线数）。
pub const DEFAULT_TAB_FOOTER: &str = "在线 {online} 人";
/// 默认全体队伍名（≤16 字符，vanilla 队名上限）。
pub const DEFAULT_TEAM_NAME: &str = "all";
/// 默认全体队伍显示名。
pub const DEFAULT_TEAM_DISPLAY: &str = "All Players";
/// Tab 文案上限（字符数；与 `/api/say` 的 `SAY_MAX_CHARS` 同口径）。
pub const TAB_TEXT_MAX_CHARS: usize = 256;

/// 在线数占位（header/footer 模板通用）。
pub const ONLINE_PLACEHOLDER: &str = "{online}";

/// 队伍条目：参数 + 有序队员名（BTreeSet 保证快照/包体顺序确定，单测可锁定）。
#[derive(Debug, Clone)]
pub struct TeamEntry {
    pub info: packets::TeamInfo,
    pub members: BTreeSet<String>,
}

/// Hub 常驻的 Tab/队伍状态（`BroadcastHub.tab_teams` 唯一实例；逻辑全在本文件，
/// `broadcast.rs` 只存字段不写逻辑）。
#[derive(Debug)]
pub struct TabTeamState {
    header: RwLock<String>,
    footer: RwLock<String>,
    teams: RwLock<HashMap<String, TeamEntry>>,
}

impl Default for TabTeamState {
    fn default() -> Self {
        let mut teams = HashMap::new();
        teams.insert(
            DEFAULT_TEAM_NAME.to_string(),
            TeamEntry { info: packets::TeamInfo::plain(DEFAULT_TEAM_DISPLAY), members: BTreeSet::new() },
        );
        Self {
            header: RwLock::new(DEFAULT_TAB_HEADER.to_string()),
            footer: RwLock::new(DEFAULT_TAB_FOOTER.to_string()),
            teams: RwLock::new(teams),
        }
    }
}

/// 后台建队/成员操作错误（admin 层按此映射 400 文案）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TeamOpError {
    Exists(String),
    UnknownTeam(String),
    BadName(String),
    BadMember(String),
}

/// 管理面板展示的队伍视图（`GET /api/teams` 直接序列化）。
#[derive(Debug, Clone)]
pub struct TeamView {
    pub name: String,
    pub info: packets::TeamInfo,
    pub members: Vec<String>,
}

/// 渲染 Tab 文案（`{online}` 替换为在线数；header/footer 模板通用）。
pub fn render_tab_text(template: &str, online: usize) -> String {
    template.replace(ONLINE_PLACEHOLDER, &online.to_string())
}

impl BroadcastHub {
    /// 当前文案模板（未渲染；admin `GET /api/tab` 用）。
    pub fn tab_templates(&self) -> (String, String) {
        (
            self.tab_teams.header.read().unwrap_or_else(|p| p.into_inner()).clone(),
            self.tab_teams.footer.read().unwrap_or_else(|p| p.into_inner()).clone(),
        )
    }

    /// 设置文案模板（校验由 admin 层做；只存不发，发送走 `broadcast_tab_list`）。
    pub fn set_tab_text(&self, header: String, footer: String) {
        *self.tab_teams.header.write().unwrap_or_else(|p| p.into_inner()) = header;
        *self.tab_teams.footer.write().unwrap_or_else(|p| p.into_inner()) = footer;
    }

    /// 按当前模板 + 指定在线数打 TabList 包体。
    pub fn tab_list_body(&self, online: usize) -> Vec<u8> {
        let (header, footer) = self.tab_templates();
        let mut body = Vec::new();
        packets::TabList {
            header: render_tab_text(&header, online),
            footer: render_tab_text(&footer, online),
        }
        .encode_body(&mut body);
        body
    }

    /// 全服重发当前 Tab 文案（在线数取调用时刻 `hub.len()`；Join/后台改文案共用）。
    pub fn broadcast_tab_list(&self) {
        let body = self.tab_list_body(self.len());
        self.broadcast_all(None, packets::PLAY_TAB_LIST_S2C_ID, &body);
    }

    /// 退服后重发 Tab（调用方保证已 `unregister`，在线数已是最新；逝者不收）。
    pub fn announce_leave_tab_list(&self, conn_id: u64) {
        let body = self.tab_list_body(self.len());
        self.broadcast_all(Some(conn_id), packets::PLAY_TAB_LIST_S2C_ID, &body);
    }

    /// 队伍快照（按队名排序；admin `GET /api/teams` 用）。
    pub fn team_snapshot(&self) -> Vec<TeamView> {
        let mut out: Vec<TeamView> = self
            .tab_teams
            .teams
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|(name, e)| TeamView {
                name: name.clone(),
                info: e.info.clone(),
                members: e.members.iter().cloned().collect(),
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    /// 后台建队：校验通过则落库并全服广播 Create（含初始队员，可空）。
    pub fn create_team(
        &self,
        name: String,
        info: packets::TeamInfo,
        members: Vec<String>,
    ) -> Result<(), TeamOpError> {
        if name.is_empty() || name.chars().count() > packets::TEAM_NAME_LIMIT {
            return Err(TeamOpError::BadName(name));
        }
        for m in &members {
            if m.is_empty() || m.chars().count() > packets::TEAM_PLAYER_NAME_LIMIT {
                return Err(TeamOpError::BadMember(m.clone()));
            }
        }
        let entry = TeamEntry { info: info.clone(), members: members.iter().cloned().collect() };
        {
            let mut teams = self.tab_teams.teams.write().unwrap_or_else(|p| p.into_inner());
            if teams.contains_key(&name) {
                return Err(TeamOpError::Exists(name));
            }
            teams.insert(name.clone(), entry);
        }
        let mut body = Vec::new();
        packets::PlayerTeam::create(&name, info, members).encode_body(&mut body);
        self.broadcast_all(None, packets::PLAY_SET_PLAYER_TEAM_S2C_ID, &body);
        Ok(())
    }

    /// 后台加队员：返回实际新增（已在队的不重复广播）；未知队伍返回 Err。
    pub fn add_team_members(
        &self,
        team: &str,
        players: &[String],
    ) -> Result<Vec<String>, TeamOpError> {
        for p in players {
            if p.is_empty() || p.chars().count() > packets::TEAM_PLAYER_NAME_LIMIT {
                return Err(TeamOpError::BadMember(p.clone()));
            }
        }
        let added: Vec<String> = {
            let mut teams = self.tab_teams.teams.write().unwrap_or_else(|p| p.into_inner());
            let Some(entry) = teams.get_mut(team) else {
                return Err(TeamOpError::UnknownTeam(team.to_string()));
            };
            let mut added = Vec::new();
            for p in players {
                if entry.members.insert(p.clone()) {
                    added.push(p.clone());
                }
            }
            added
        };
        if !added.is_empty() {
            let mut body = Vec::new();
            packets::PlayerTeam::add_players(team, added.clone()).encode_body(&mut body);
            self.broadcast_all(None, packets::PLAY_SET_PLAYER_TEAM_S2C_ID, &body);
        }
        Ok(added)
    }

    /// 后台移除队员：返回实际移除；未知队伍返回 Err；移除为空时零包。
    pub fn remove_team_members(
        &self,
        team: &str,
        players: &[String],
    ) -> Result<Vec<String>, TeamOpError> {
        let removed: Vec<String> = {
            let mut teams = self.tab_teams.teams.write().unwrap_or_else(|p| p.into_inner());
            let Some(entry) = teams.get_mut(team) else {
                return Err(TeamOpError::UnknownTeam(team.to_string()));
            };
            let mut removed = Vec::new();
            for p in players {
                if entry.members.remove(p) {
                    removed.push(p.clone());
                }
            }
            removed
        };
        if !removed.is_empty() {
            let mut body = Vec::new();
            packets::PlayerTeam::remove_players(team, removed.clone()).encode_body(&mut body);
            self.broadcast_all(None, packets::PLAY_SET_PLAYER_TEAM_S2C_ID, &body);
        }
        Ok(removed)
    }

    /// Join 补齐 + 默认队吸纳（`enter_play_inner` Join 序列尾部调用，不插既有包序）：
    /// 1. 把既有队伍逐个打成 Create（含全量成员）只 unicast 给新人；
    /// 2. 默认队存在时把新人加入并全服广播 AddPlayers（含新人自己）。
    /// 默认队被后台删掉后不再自动重建（新人只补齐既有，不吸纳）。
    pub fn send_join_teams(&self, conn_id: u64, username: &str) {
        let snapshot = self.team_snapshot();
        for view in &snapshot {
            let mut body = Vec::new();
            packets::PlayerTeam::create(&view.name, view.info.clone(), view.members.clone())
                .encode_body(&mut body);
            self.unicast(conn_id, packets::PLAY_SET_PLAYER_TEAM_S2C_ID, body);
        }
        if snapshot.iter().any(|v| v.name == DEFAULT_TEAM_NAME) {
            // 已在队内（重名复进的极窄竞态）时 `add_team_members` 返回空且零包，不打扰全服。
            let _ = self.add_team_members(DEFAULT_TEAM_NAME, &[username.to_string()]);
        }
    }

    /// 退服清队伍（退出路径注销前调用）：把玩家从所有队伍移除，
    /// 每队向其它在线广播 RemovePlayers（逝者不收）；从未入队时零包。
    pub fn announce_leave_teams(&self, conn_id: u64, username: &str) {
        let teams: Vec<String> = {
            let mut guard = self.tab_teams.teams.write().unwrap_or_else(|p| p.into_inner());
            let mut hit = Vec::new();
            for (name, entry) in guard.iter_mut() {
                if entry.members.remove(username) {
                    hit.push(name.clone());
                }
            }
            hit
        };
        for team in teams {
            let mut body = Vec::new();
            packets::PlayerTeam::remove_players(&team, vec![username.to_string()])
                .encode_body(&mut body);
            self.broadcast_all(Some(conn_id), packets::PLAY_SET_PLAYER_TEAM_S2C_ID, &body);
        }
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

    fn read_tab(rx: &crossbeam_channel::Receiver<crate::QueuedPacket>) -> packets::TabList {
        let pkt = rx.try_recv().expect("must receive TabList");
        assert_eq!(pkt.id, packets::PLAY_TAB_LIST_S2C_ID);
        assert_eq!(pkt.id, 0x7D);
        let (v, used) = packets::TabList::decode_body(&pkt.body).unwrap();
        assert_eq!(used, pkt.body.len());
        v
    }

    fn read_team(rx: &crossbeam_channel::Receiver<crate::QueuedPacket>) -> packets::PlayerTeam {
        let pkt = rx.try_recv().expect("must receive PlayerTeam");
        assert_eq!(pkt.id, packets::PLAY_SET_PLAYER_TEAM_S2C_ID);
        assert_eq!(pkt.id, 0x6F);
        let (v, used) = packets::PlayerTeam::decode_body(&pkt.body).unwrap();
        assert_eq!(used, pkt.body.len());
        v
    }

    #[test]
    fn default_templates_and_online_placeholder() {
        let hub = BroadcastHub::new();
        assert_eq!(hub.tab_templates(), (DEFAULT_TAB_HEADER.into(), DEFAULT_TAB_FOOTER.into()));
        assert_eq!(render_tab_text("在线 {online} 人", 3), "在线 3 人");
        assert_eq!(render_tab_text("no placeholder", 3), "no placeholder");
        assert!(hub.team_snapshot().iter().any(|v| v.name == DEFAULT_TEAM_NAME && v.members.is_empty()));
    }

    #[test]
    fn broadcast_tab_list_reaches_everyone_with_fresh_count() {
        let (hub, arx, brx) = hub_pair();
        hub.set_tab_text("H".into(), "在线 {online} 人".into());
        hub.broadcast_tab_list();
        for rx in [&arx, &brx] {
            let v = read_tab(rx);
            assert_eq!((v.header.as_str(), v.footer.as_str()), ("H", "在线 2 人"));
        }
        assert!(arx.try_recv().is_err() && brx.try_recv().is_err());
    }

    #[test]
    fn leave_tab_goes_to_others_only() {
        let (hub, arx, brx) = hub_pair();
        hub.unregister(1);
        hub.announce_leave_tab_list(1);
        assert!(arx.try_recv().is_err(), "leaver must not receive its own leave tab");
        let v = read_tab(&brx);
        assert_eq!(v.footer, "在线 1 人", "count is post-unregister");
    }

    #[test]
    fn join_teams_backfills_then_adds_newcomer() {
        let hub = BroadcastHub::new();
        let (atx, arx) = crossbeam_channel::unbounded();
        hub.register_with_name(1, atx, 2, (0.0, 64.0, 0.0), "A".into(), "x".into());
        // A 进服：补齐空默认队 + 自己被吸纳广播。
        hub.send_join_teams(1, "A");
        let backfill = read_team(&arx);
        assert_eq!(backfill.method, packets::TeamMethod::Create);
        assert_eq!(backfill.team_name, DEFAULT_TEAM_NAME);
        assert!(backfill.players.is_empty());
        let add = read_team(&arx);
        assert_eq!(add.method, packets::TeamMethod::AddPlayers);
        assert_eq!(add.players, vec!["A".to_string()]);
        assert!(arx.try_recv().is_err());
        // B 进服前先注册（生产 Join 序列已注册，见 enter_play_inner）。
        let (btx, brx) = crossbeam_channel::unbounded();
        hub.register_with_name(2, btx, 2, (1.0, 64.0, 0.0), "B".into(), "y".into());
        hub.send_join_teams(2, "B");
        // B 收到补齐（含 A）+ 自己的吸纳。
        let backfill_b = read_team(&brx);
        assert_eq!(backfill_b.method, packets::TeamMethod::Create);
        assert_eq!(backfill_b.players, vec!["A".to_string()]);
        let add_b = read_team(&brx);
        assert_eq!(add_b.players, vec!["B".to_string()]);
        // A 只收到 B 的吸纳（补齐只给新人）。
        let to_a = read_team(&arx);
        assert_eq!(to_a.method, packets::TeamMethod::AddPlayers);
        assert_eq!(to_a.team_name, DEFAULT_TEAM_NAME);
        assert_eq!(to_a.players, vec!["B".to_string()]);
        assert!(arx.try_recv().is_err() && brx.try_recv().is_err());
    }

    #[test]
    fn leave_teams_removes_and_notifies_others_only() {
        let (hub, arx, brx) = hub_pair();
        hub.send_join_teams(1, "A");
        hub.send_join_teams(2, "B");
        for rx in [&arx, &brx] {
            while rx.try_recv().is_ok() {}
        }
        hub.announce_leave_teams(1, "A");
        assert!(arx.try_recv().is_err(), "leaver must not be notified");
        let rm = read_team(&brx);
        assert_eq!(rm.method, packets::TeamMethod::RemovePlayers);
        assert_eq!(rm.team_name, DEFAULT_TEAM_NAME);
        assert_eq!(rm.players, vec!["A".to_string()]);
        // 未入队玩家退服零包。
        hub.announce_leave_teams(99, "Ghost");
        assert!(brx.try_recv().is_err());
    }

    #[test]
    fn team_ops_validate_and_broadcast() {
        let (hub, arx, brx) = hub_pair();
        // 建队广播 Create（含初始队员）。
        let info = packets::TeamInfo::plain("Red Team");
        hub.create_team("red".into(), info.clone(), vec!["A".into()]).unwrap();
        for rx in [&arx, &brx] {
            let v = read_team(rx);
            assert_eq!(v.method, packets::TeamMethod::Create);
            assert_eq!(v.team_name, "red");
            assert_eq!(v.players, vec!["A".to_string()]);
            assert_eq!(v.info.unwrap().display_name, "Red Team");
        }
        // 重名/坏名/坏队员拒绝且零包。
        assert!(hub.create_team("red".into(), info.clone(), vec![]).is_err());
        assert!(hub.create_team(String::new(), info.clone(), vec![]).is_err());
        assert!(hub.create_team("a".repeat(17), info.clone(), vec![]).is_err());
        assert!(hub.create_team("ok".into(), info.clone(), vec!["p".repeat(41)]).is_err());
        assert!(hub.create_team("ok".into(), info.clone(), vec![String::new()]).is_err());
        assert!(arx.try_recv().is_err() && brx.try_recv().is_err());
        // 加队员：只广播新增；重复加零包。
        let added = hub.add_team_members("red", &["B".into(), "A".into()]).unwrap();
        assert_eq!(added, vec!["B".to_string()]);
        for rx in [&arx, &brx] {
            let v = read_team(rx);
            assert_eq!(v.method, packets::TeamMethod::AddPlayers);
            assert_eq!(v.players, vec!["B".to_string()]);
        }
        assert!(hub.add_team_members("red", &["A".into()]).unwrap().is_empty());
        assert!(arx.try_recv().is_err() && brx.try_recv().is_err());
        assert!(hub.add_team_members("nope", &["A".into()]).is_err());
        // 移除队员：只广播实际移除；未知队伍拒绝。
        let removed = hub.remove_team_members("red", &["A".into(), "Ghost".into()]).unwrap();
        assert_eq!(removed, vec!["A".to_string()]);
        for rx in [&arx, &brx] {
            let v = read_team(rx);
            assert_eq!(v.method, packets::TeamMethod::RemovePlayers);
            assert_eq!(v.players, vec!["A".to_string()]);
        }
        assert!(hub.remove_team_members("red", &["Ghost".into()]).unwrap().is_empty());
        assert!(hub.remove_team_members("nope", &["A".into()]).is_err());
        assert!(arx.try_recv().is_err() && brx.try_recv().is_err());
        // 快照按队名排序。
        let names: Vec<String> = hub.team_snapshot().into_iter().map(|v| v.name).collect();
        assert_eq!(names, vec![DEFAULT_TEAM_NAME.to_string(), "red".to_string()]);
    }
}
