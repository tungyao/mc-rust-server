//! player_info: P81 玩家列表 Tab 实包扇出（只兼容 26.3/777）。
//!
//! 口径（Pumpkin `player_info_update.rs` 全文真值，只读参照、未提交进仓库）：
//! Join 完成后给全服发 ADD_PLAYER（uuid + name，properties 暂空列表）+
//! UPDATE_LISTED(true) + UPDATE_LATENCY（固定值）+ UPDATE_GAME_MODE（跟随 P47
//! 模式，hub 登记值）；心跳（KeepAlive 回显）刷新 LATENCY；断线发 PlayerRemove
//!（0x46）。与 P43 `player_visibility` 的实体互见独立：本模块只用 hub 快照
//!（username/uuid/gamemode），不依赖对外实体 id；开关 `player_info` 默认关闭，
//! 旧包流逐字节不变。
//!
//! 残留：INITIALIZE_CHAT（要 session 密钥体系）/ DISPLAY_NAME / PRIORITY / HAT
//! 均不发；皮肤 properties 签名链不做（空列表）；LATENCY 是固定值，真 RTT 后续接。

use crate::broadcast::{BroadcastHub, GameMode};
use mc_protocol::packets;
use uuid::Uuid;

/// Tab 延迟固定值（毫秒；KeepAlive RTT 真值后续接，单测锁定此值防漂移）。
pub const PLAYER_INFO_LATENCY_MS: i32 = 50;

/// `GameMode` → UPDATE_GAME_MODE 的 VarInt（0 生存 / 1 创造，与存档码同值）。
pub fn gamemode_id(mode: GameMode) -> i32 {
    match mode {
        GameMode::Survival => 0,
        GameMode::Creative => 1,
    }
}

fn full_entry(username: &str, uuid: Uuid, mode: GameMode) -> packets::PlayerInfoEntry {
    packets::PlayerInfoEntry::full(
        username.to_string(),
        uuid,
        gamemode_id(mode),
        true,
        PLAYER_INFO_LATENCY_MS,
    )
}

fn join_body(username: &str, uuid: Uuid, mode: GameMode) -> Vec<u8> {
    let mut body = Vec::new();
    packets::PlayerInfoUpdate {
        actions: packets::PLAYER_INFO_ACTIONS_JOIN,
        players: vec![full_entry(username, uuid, mode)],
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
    let existing: Vec<(String, String, GameMode)> = hub
        .snapshot()
        .into_iter()
        .filter(|e| e.conn_id != conn_id)
        .map(|e| (e.username, e.uuid, e.gamemode))
        .collect();
    let mut players = Vec::new();
    for (name, id_str, gm) in existing {
        let Ok(uid) = Uuid::parse_str(&id_str) else {
            continue;
        };
        players.push(full_entry(&name, uid, gm));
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
    let body = join_body(username, uuid, mode);
    hub.broadcast_all(None, packets::PLAY_PLAYER_INFO_UPDATE_S2C_ID, &body);
}

/// KeepAlive 回显时的 Tab 延迟刷新（固定值，真 RTT 后续接）。
///
/// 只带 LATENCY 的 0x47（actions=0x10），全服扇出（含自己；延迟条是给别人看的，
/// 自己收到自己的无副作用）。调用方保证 Join 已完成（uuid 即本人身份）。
pub fn refresh_latency(hub: &BroadcastHub, uuid: Uuid) {
    let mut body = Vec::new();
    packets::PlayerInfoUpdate {
        actions: packets::PLAYER_INFO_ACTIONS_LATENCY,
        players: vec![packets::PlayerInfoEntry::latency_only(uuid, PLAYER_INFO_LATENCY_MS)],
    }
    .encode_body(&mut body);
    hub.broadcast_all(None, packets::PLAY_PLAYER_INFO_UPDATE_S2C_ID, &body);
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
        // B 进服：A 收到 B 的完整条目（uuid+名字+四分支全带）。
        send_join_player_info(&hub, 2, "InfoB", b_uuid, GameMode::Survival);
        let to_a = read_info(&arx);
        assert_eq!(to_a.actions, 0x1D);
        assert_eq!(to_a.players.len(), 1);
        assert_eq!(to_a.players[0].uuid, b_uuid);
        assert_eq!(to_a.players[0].name.as_deref(), Some("InfoB"));
        assert!(to_a.players[0].properties.is_empty());
        assert_eq!(to_a.players[0].gamemode, Some(0));
        assert_eq!(to_a.players[0].listed, Some(true));
        assert_eq!(to_a.players[0].latency, Some(PLAYER_INFO_LATENCY_MS));
        // B 收到两包：旧人 A（unicast）+ 自己（broadcast），顺序固定。
        let old = read_info(&brx);
        assert_eq!(old.actions, 0x1D);
        assert_eq!(old.players.len(), 1);
        assert_eq!(old.players[0].name.as_deref(), Some("InfoA"));
        assert_eq!(old.players[0].uuid, mc_protocol::packets::stable_offline_uuid("InfoA"));
        let me = read_info(&brx);
        assert_eq!(me.players.len(), 1);
        assert_eq!(me.players[0].uuid, b_uuid);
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
        assert!(arx.try_recv().is_err(), "no old players means exactly one packet");
    }

    #[test]
    fn latency_refresh_is_latency_only_and_reaches_everyone() {
        let (hub, arx, brx) = hub_pair();
        let a_uuid = mc_protocol::packets::stable_offline_uuid("InfoA");
        refresh_latency(&hub, a_uuid);
        for rx in [&arx, &brx] {
            let v = read_info(rx);
            assert_eq!(v.actions, packets::PLAYER_INFO_ACTIONS_LATENCY);
            assert_eq!(v.actions, 0x10);
            assert_eq!(v.players.len(), 1);
            assert_eq!(v.players[0].uuid, a_uuid);
            assert_eq!(v.players[0].name, None);
            assert_eq!(v.players[0].gamemode, None);
            assert_eq!(v.players[0].listed, None);
            assert_eq!(v.players[0].latency, Some(PLAYER_INFO_LATENCY_MS));
        }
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
