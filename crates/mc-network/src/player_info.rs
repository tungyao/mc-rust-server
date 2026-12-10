//! player_info: P81 玩家列表 Tab 实包扇出（只兼容 26.3/777）。
//!
//! 口径（Pumpkin `player_info_update.rs` 全文真值，只读参照、未提交进仓库）：
//! Join 完成后给全服发 ADD_PLAYER（uuid + name，properties 空列表）+
//! UPDATE_LISTED(true) + UPDATE_LATENCY（真 RTT，首次回显前 0）+ UPDATE_GAME_MODE
//!（跟随 P47 模式，hub 登记值）；ADD_PLAYER 之后再发 DISPLAY_NAME/PRIORITY/HAT
//! extras 包（0xE0）；心跳（KeepAlive 回显）刷新 LATENCY；断线发 PlayerRemove
//!（0x46）。与 P43 `player_visibility` 的实体互见独立：本模块只用 hub 快照
//!（username/uuid/gamemode/latency_ms/hat），不依赖对外实体 id；开关
//! `player_info` 默认关闭，旧包流逐字节不变。
//!
//! P99 真 LATENCY：hub 按连接记最近一次 KeepAlive 发送的 (seq, 时刻)，回显序号
//! 一致时算 RTT 并 EMA 平滑（见 `smoothed_latency_ms`）；序号语义与 15s 超时
//! 路径一律不动（`play_loop` 只在既有发送成功后补记时刻）。
//!
//! 残留：INITIALIZE_CHAT 不发（要 session 密钥体系：会话 UUID/公钥签名/到期，
//! 本服离线无 Mojang 会话，明确不做）；皮肤 properties 签名链不做（空列表，
//! 离线模式无真皮肤来源，不编造签名）；HAT 只在 Join 时按背包头槽（5）快照
//! 一次（后续穿脱不重发 UPDATE_HAT，装备本体走 P89 SetEquipment）；
//! DISPLAY_NAME 恒为用户名纯文本（后台 `/api/tab` 只有 header/footer 文案，
//! 无玩家级自定义显示名可透传，盘点后不硬接）。

use crate::broadcast::{BroadcastHub, GameMode};
use mc_protocol::packets;
use std::time::Instant;
use uuid::Uuid;

/// LATENCY 的 EMA 平滑系数（新样本权重）：首样本直接采用，后续取均值平滑。
pub const LATENCY_EMA_ALPHA: f64 = 0.5;

/// RTT 样本（毫秒，发送→回显，饱和非负防时钟回拨）。
pub fn rtt_ms(sent_at: Instant, echoed_at: Instant) -> i32 {
    echoed_at
        .saturating_duration_since(sent_at)
        .as_millis()
        .min(i32::MAX as u128) as i32
}

/// EMA 平滑：无历史时取样本本身，否则 alpha 加权（结果四舍五入、非负）。
pub fn smoothed_latency_ms(prev: Option<i32>, sample_ms: i32) -> i32 {
    let sample = sample_ms.max(0) as f64;
    match prev {
        None => sample as i32,
        Some(p) => ((p.max(0) as f64) * (1.0 - LATENCY_EMA_ALPHA) + sample * LATENCY_EMA_ALPHA)
            .round() as i32,
    }
}

/// P99：记一次 KeepAlive 发送时刻到 hub（调用方在既有写成功后调用，不改序号语义）。
pub fn note_keepalive_sent(hub: &BroadcastHub, conn_id: u64, seq: i64, at: Instant) {
    hub.note_keepalive_sent(conn_id, seq, at);
}

/// `GameMode` → UPDATE_GAME_MODE 的 VarInt（0 生存 / 1 创造，与存档码同值）。
pub fn gamemode_id(mode: GameMode) -> i32 {
    match mode {
        GameMode::Survival => 0,
        GameMode::Creative => 1,
    }
}

fn full_entry(username: &str, uuid: Uuid, mode: GameMode, latency_ms: i32) -> packets::PlayerInfoEntry {
    packets::PlayerInfoEntry::full(
        username.to_string(),
        uuid,
        gamemode_id(mode),
        true,
        latency_ms,
    )
}

/// ADD_PLAYER 之后补发的 extras 条目（0xE0）：显示名=用户名纯文本、
/// 优先级=连接序号序（conn_id 升序排名，小整数）、HAT=Join 快照的头槽穿戴。
fn extras_entry(username: &str, uuid: Uuid, priority: i32, hat: bool) -> packets::PlayerInfoEntry {
    packets::PlayerInfoEntry::extras(username.to_string(), uuid, priority, hat)
}

fn join_body(username: &str, uuid: Uuid, mode: GameMode, latency_ms: i32) -> Vec<u8> {
    let mut body = Vec::new();
    packets::PlayerInfoUpdate {
        actions: packets::PLAYER_INFO_ACTIONS_JOIN,
        players: vec![full_entry(username, uuid, mode, latency_ms)],
    }
    .encode_body(&mut body);
    body
}

fn extras_body(username: &str, uuid: Uuid, priority: i32, hat: bool) -> Vec<u8> {
    let mut body = Vec::new();
    packets::PlayerInfoUpdate {
        actions: packets::PLAYER_INFO_ACTIONS_EXTRAS,
        players: vec![extras_entry(username, uuid, priority, hat)],
    }
    .encode_body(&mut body);
    body
}

/// Join 完成后的 Tab 全网状同步（hub 注册之后、Join 序列完成之后调用，不插包序）：
/// 1. 把已在线旧人的条目逐个打成**一个** 0x47 包，只发给新人；
/// 2. 把新人的条目 0x47 发给**全服**（含新人自己，客户端需要自己的 Tab 条目）。
/// 旧人 uuid 解析失败（旧 `register` 入口无 uuid）时跳过该条目，不阻断其它人。
pub fn send_join_player_info(
    hub: &BroadcastHub,
    conn_id: u64,
    username: &str,
    uuid: Uuid,
    mode: GameMode,
) {
    // P99：优先级按 conn_id 升序排名（新连接序号最大，排在最后）；快照含新人自己，
    // 其实时 latency_ms/hat 也在此一并读取（首次回显前 latency=0、新人 hat 由调用方
    // 在调用前按背包头槽写入 hub）。
    let snap = hub.snapshot();
    let mut ranked: Vec<u64> = snap.iter().map(|e| e.conn_id).collect();
    ranked.sort_unstable();
    let priority_of = |id: u64| -> i32 {
        ranked.iter().position(|&c| c == id).map(|i| i as i32).unwrap_or(0)
    };
    let self_entry = snap.iter().find(|e| e.conn_id == conn_id);
    let (self_latency, self_hat) = match self_entry {
        Some(e) => (e.latency_ms, e.hat),
        None => (0, false),
    };
    let existing: Vec<(String, String, GameMode, i32, bool, u64)> = snap
        .into_iter()
        .filter(|e| e.conn_id != conn_id)
        .map(|e| (e.username, e.uuid, e.gamemode, e.latency_ms, e.hat, e.conn_id))
        .collect();
    let mut players = Vec::new();
    let mut old_extras = Vec::new();
    for (name, id_str, gm, lat, hat, cid) in &existing {
        let Ok(uid) = Uuid::parse_str(id_str) else {
            continue;
        };
        players.push(full_entry(name, uid, *gm, *lat));
        old_extras.push(extras_entry(name, uid, priority_of(*cid), *hat));
    }
    if !players.is_empty() {
        let mut body = Vec::new();
        packets::PlayerInfoUpdate {
            actions: packets::PLAYER_INFO_ACTIONS_JOIN,
            players,
        }
        .encode_body(&mut body);
        hub.unicast(conn_id, packets::PLAY_PLAYER_INFO_UPDATE_S2C_ID, body);
    }
    let body = join_body(username, uuid, mode, self_latency);
    hub.broadcast_all(None, packets::PLAY_PLAYER_INFO_UPDATE_S2C_ID, &body);
    // P99：ADD_PLAYER 之后补发 extras（显示名/优先级/帽子）：新人全服一份，
    // 旧人各一份只 unicast 给新人（网状补齐，与上面的 full 条目同形）。
    let body = extras_body(username, uuid, priority_of(conn_id), self_hat);
    hub.broadcast_all(None, packets::PLAY_PLAYER_INFO_UPDATE_S2C_ID, &body);
    if !old_extras.is_empty() {
        let mut body = Vec::new();
        packets::PlayerInfoUpdate {
            actions: packets::PLAYER_INFO_ACTIONS_EXTRAS,
            players: old_extras,
        }
        .encode_body(&mut body);
        hub.unicast(conn_id, packets::PLAY_PLAYER_INFO_UPDATE_S2C_ID, body);
    }
}

/// KeepAlive 回显时的 Tab 延迟刷新（P99 真 RTT：序号匹配最近发送才更新并 EMA
/// 平滑，不匹配只重发当前平滑值；从未测得时发 0）。
///
/// 只带 LATENCY 的 0x47（actions=0x10），全服扇出（含自己；延迟条是给别人看的，
/// 自己收到自己的无副作用）。`echoed_at` 由调用方传当前时刻（单测注入固定时钟
/// 即可精确断言计算）。调用方保证 Join 已完成（uuid 即本人身份）。
/// 返回本次广播的延迟毫秒（hub 快照里的平滑值）。
pub fn refresh_latency(hub: &BroadcastHub, conn_id: u64, uuid: Uuid, echo: i64, echoed_at: Instant) -> i32 {
    let latency = hub.note_keepalive_echo(conn_id, echo, echoed_at);
    let mut body = Vec::new();
    packets::PlayerInfoUpdate {
        actions: packets::PLAYER_INFO_ACTIONS_LATENCY,
        players: vec![packets::PlayerInfoEntry::latency_only(uuid, latency)],
    }
    .encode_body(&mut body);
    hub.broadcast_all(None, packets::PLAY_PLAYER_INFO_UPDATE_S2C_ID, &body);
    latency
}

/// 断线时的 Tab 移除（0x46）：在 `hub.unregister` 之前调用（之后快照里找不到 uuid）。
///
/// 只发给其它在线连接（逝者不收）；从未注册（Join 序列失败）或 uuid 缺失时零包。
pub fn announce_leave_info(hub: &BroadcastHub, conn_id: u64) {
    let id_str = hub
        .snapshot()
        .into_iter()
        .find(|e| e.conn_id == conn_id)
        .map(|e| e.uuid);
    let Some(id_str) = id_str else { return };
    let Ok(uid) = Uuid::parse_str(&id_str) else { return };
    let mut body = Vec::new();
    packets::PlayerInfoRemove { uuids: vec![uid] }.encode_body(&mut body);
    hub.broadcast_all(Some(conn_id), packets::PLAY_PLAYER_INFO_REMOVE_S2C_ID, &body);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hub_pair() -> (BroadcastHub, crossbeam_channel::Receiver<crate::QueuedPacket>, crossbeam_channel::Receiver<crate::QueuedPacket>) {
        let hub = BroadcastHub::new();
        let (atx, arx) = crossbeam_channel::unbounded();
        let (btx, brx) = crossbeam_channel::unbounded();
        let a_uuid = mc_protocol::packets::stable_offline_uuid("InfoA").to_string();
        let b_uuid = mc_protocol::packets::stable_offline_uuid("InfoB").to_string();
        hub.register_with_uuid(1, atx, 2, (0.0, 64.0, 0.0), "InfoA".into(), "a".into(), a_uuid);
        hub.register_with_uuid(2, btx, 2, (1.0, 64.0, 0.0), "InfoB".into(), "b".into(), b_uuid);
        (hub, arx, brx)
    }

    fn read_info(rx: &crossbeam_channel::Receiver<crate::QueuedPacket>) -> packets::PlayerInfoUpdate {
        let pkt = rx.try_recv().expect("must receive PlayerInfoUpdate");
        assert_eq!(pkt.id, packets::PLAY_PLAYER_INFO_UPDATE_S2C_ID);
        assert_eq!(pkt.id, 0x47);
        let (v, used) = packets::PlayerInfoUpdate::decode_body(&pkt.body).unwrap();
        assert_eq!(used, pkt.body.len());
        v
    }

    #[test]
    fn join_sync_gives_everyone_a_full_mesh() {
        let (hub, arx, brx) = hub_pair();
        let b_uuid = mc_protocol::packets::stable_offline_uuid("InfoB");
        let a_uuid = mc_protocol::packets::stable_offline_uuid("InfoA");
        // A 头槽穿戴（Join 快照路径）：B 补齐的 extras 应带 hat=true。
        assert!(hub.set_hat(1, true));
        assert!(!hub.set_hat(99, true));
        // B 进服：A 收到 B 的完整条目（uuid+名字+四分支全带，延迟首次回显前 0）+
        // ADD 之后的 extras 包（显示名=用户名、优先级按 conn 序、hat）。
        send_join_player_info(&hub, 2, "InfoB", b_uuid, GameMode::Survival);
        let to_a = read_info(&arx);
        assert_eq!(to_a.actions, 0x1D);
        assert_eq!(to_a.players.len(), 1);
        assert_eq!(to_a.players[0].uuid, b_uuid);
        assert_eq!(to_a.players[0].name.as_deref(), Some("InfoB"));
        assert!(to_a.players[0].properties.is_empty());
        assert_eq!(to_a.players[0].gamemode, Some(0));
        assert_eq!(to_a.players[0].listed, Some(true));
        assert_eq!(to_a.players[0].latency, Some(0), "no keepalive echo yet -> 0");
        let to_a_ex = read_info(&arx);
        assert_eq!(to_a_ex.actions, 0xE0);
        assert_eq!(to_a_ex.players[0].uuid, b_uuid);
        assert_eq!(to_a_ex.players[0].display_name.as_deref(), Some("InfoB"));
        assert_eq!(to_a_ex.players[0].priority, Some(1), "conn 2 ranks after conn 1");
        assert_eq!(to_a_ex.players[0].hat, Some(false));
        assert_eq!(to_a_ex.players[0].name, None);
        assert_eq!(to_a_ex.players[0].latency, None);
        // B 收到四包，顺序固定：旧人 A full（unicast）+ 自己 full（broadcast）+
        // 自己 extras（broadcast）+ 旧人 A extras（unicast）。
        let old = read_info(&brx);
        assert_eq!(old.actions, 0x1D);
        assert_eq!(old.players.len(), 1);
        assert_eq!(old.players[0].name.as_deref(), Some("InfoA"));
        assert_eq!(old.players[0].uuid, a_uuid);
        assert_eq!(old.players[0].latency, Some(0));
        let me = read_info(&brx);
        assert_eq!(me.players.len(), 1);
        assert_eq!(me.players[0].uuid, b_uuid);
        let me_ex = read_info(&brx);
        assert_eq!(me_ex.actions, 0xE0);
        assert_eq!(me_ex.players[0].display_name.as_deref(), Some("InfoB"));
        assert_eq!(me_ex.players[0].priority, Some(1));
        let old_ex = read_info(&brx);
        assert_eq!(old_ex.actions, 0xE0);
        assert_eq!(old_ex.players[0].uuid, a_uuid);
        assert_eq!(old_ex.players[0].display_name.as_deref(), Some("InfoA"));
        assert_eq!(old_ex.players[0].priority, Some(0));
        assert_eq!(old_ex.players[0].hat, Some(true), "A wore a helmet at join snapshot");
        assert!(arx.try_recv().is_err() && brx.try_recv().is_err());
    }

    #[test]
    fn join_first_player_only_gets_self_and_creative_maps_to_1() {
        let hub = BroadcastHub::new();
        let (atx, arx) = crossbeam_channel::unbounded();
        hub.register_with_uuid(
            1, atx, 2, (0.0, 64.0, 0.0),
            "Solo".into(), "a".into(),
            mc_protocol::packets::stable_offline_uuid("Solo").to_string(),
        );
        assert_eq!(gamemode_id(GameMode::Survival), 0);
        assert_eq!(gamemode_id(GameMode::Creative), 1);
        hub.set_gamemode(1, GameMode::Creative);
        send_join_player_info(
            &hub, 1, "Solo",
            mc_protocol::packets::stable_offline_uuid("Solo"),
            hub.gamemode(1),
        );
        let me = read_info(&arx);
        assert_eq!(me.players.len(), 1);
        assert_eq!(me.players[0].gamemode, Some(1));
        assert_eq!(me.players[0].latency, Some(0));
        // 无旧人时：full + extras 两包（extras 只发自己这一份，无旧人补齐）。
        let ex = read_info(&arx);
        assert_eq!(ex.actions, 0xE0);
        assert_eq!(ex.players[0].display_name.as_deref(), Some("Solo"));
        assert_eq!(ex.players[0].priority, Some(0));
        assert_eq!(ex.players[0].hat, Some(false));
        assert!(arx.try_recv().is_err());
    }

    #[test]
    fn latency_refresh_is_latency_only_and_reaches_everyone() {
        let (hub, arx, brx) = hub_pair();
        let a_uuid = mc_protocol::packets::stable_offline_uuid("InfoA");
        // 固定时钟注入：send@0ms → echo@120ms = 首样本 120；下一跳 40ms →
        // EMA(120,40)=80。两次都只带 LATENCY 且全服收到。
        let t0 = Instant::now();
        assert_eq!(hub.snapshot().iter().find(|e| e.conn_id == 1).unwrap().latency_ms, 0);
        note_keepalive_sent(&hub, 1, 7, t0);
        let got = refresh_latency(&hub, 1, a_uuid, 7, t0 + std::time::Duration::from_millis(120));
        assert_eq!(got, 120);
        for rx in [&arx, &brx] {
            let v = read_info(rx);
            assert_eq!(v.actions, packets::PLAYER_INFO_ACTIONS_LATENCY);
            assert_eq!(v.actions, 0x10);
            assert_eq!(v.players.len(), 1);
            assert_eq!(v.players[0].uuid, a_uuid);
            assert_eq!(v.players[0].name, None);
            assert_eq!(v.players[0].gamemode, None);
            assert_eq!(v.players[0].listed, None);
            assert_eq!(v.players[0].latency, Some(120));
        }
        // 序号不匹配的迟到回显不更新（仍广播当前平滑值 120）。
        let t1 = t0 + std::time::Duration::from_secs(1);
        note_keepalive_sent(&hub, 1, 8, t1);
        let got = refresh_latency(&hub, 1, a_uuid, 7, t1 + std::time::Duration::from_millis(10));
        assert_eq!(got, 120, "stale echo must not overwrite the smoothed value");
        for rx in [&arx, &brx] {
            assert_eq!(read_info(rx).players[0].latency, Some(120));
        }
        // 匹配的下一跳 40ms：EMA (120+40)/2 = 80，快照同步更新。
        let got = refresh_latency(&hub, 1, a_uuid, 8, t1 + std::time::Duration::from_millis(40));
        assert_eq!(got, 80);
        for rx in [&arx, &brx] {
            assert_eq!(read_info(rx).players[0].latency, Some(80));
        }
        assert_eq!(hub.snapshot().iter().find(|e| e.conn_id == 1).unwrap().latency_ms, 80);
        assert_eq!(hub.snapshot().iter().find(|e| e.conn_id == 2).unwrap().latency_ms, 0);
        assert!(arx.try_recv().is_err() && brx.try_recv().is_err());
        // 纯函数锚点：时钟回拨饱和为 0、负样本钳 0。
        assert_eq!(rtt_ms(t0 + std::time::Duration::from_millis(5), t0), 0);
        assert_eq!(smoothed_latency_ms(None, -3), 0);
        assert_eq!(smoothed_latency_ms(Some(101), 0), 51, "101*0.5 rounds to 51");
    }

    #[test]
    fn leave_sends_remove_to_others_only_and_unknown_is_noop() {
        let (hub, arx, brx) = hub_pair();
        let a_uuid = mc_protocol::packets::stable_offline_uuid("InfoA");
        announce_leave_info(&hub, 1);
        // B 收到 0x46（uuid=A）；A 自己收不到。
        let pkt = brx.try_recv().expect("viewer must receive PlayerInfoRemove");
        assert_eq!(pkt.id, packets::PLAY_PLAYER_INFO_REMOVE_S2C_ID);
        assert_eq!(pkt.id, 0x46);
        let (rm, used) = packets::PlayerInfoRemove::decode_body(&pkt.body).unwrap();
        assert_eq!(used, pkt.body.len());
        assert_eq!(rm.uuids, vec![a_uuid]);
        assert!(arx.try_recv().is_err(), "leaver must not be notified about itself");
        // 未注册的 conn：零包（Join 序列失败路径）。
        announce_leave_info(&hub, 999);
        assert!(brx.try_recv().is_err());
    }
}
