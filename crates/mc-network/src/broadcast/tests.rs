//! broadcast 单测（原 `broadcast.rs` 末尾 `mod tests` 整体搬迁，行为不变）。

use super::*;
use mc_core::ChunkPos;

fn hub_with(a_pos: (f64, f64, f64), b_pos: (f64, f64, f64)) -> (BroadcastHub, crossbeam_channel::Receiver<QueuedPacket>, crossbeam_channel::Receiver<QueuedPacket>) {
    let hub = BroadcastHub::new();
    let (atx, arx) = crossbeam_channel::unbounded();
    let (btx, brx) = crossbeam_channel::unbounded();
    hub.register(1, atx, 2, a_pos);
    hub.register(2, btx, 2, b_pos);
    (hub, arx, brx)
}

#[test]
fn broadcast_reaches_viewer_in_range_but_not_far_connection() {
    // A(1) 与 B(2) 同在出生区块；事件也在出生区块。
    let (hub, arx, brx) = hub_with((369.5, 73.0, 381.5), (373.5, 73.0, 381.5));
    // 远端 C 在 100 格外（半径 2 视距外）。
    let (ctx, crx) = crossbeam_channel::unbounded();
    hub.register(3, ctx, 2, (600.5, 73.0, 700.5));
    assert_eq!(hub.len(), 3);
    let chunk = ChunkPos(23, 23);
    hub.broadcast(1, chunk, 0x08, &[1, 2, 3]);
    // A（操作者）不收；B 收到；C 收不到。
    assert!(arx.try_recv().is_err());
    let got = brx.try_recv().unwrap();
    assert_eq!((got.id, got.body), (0x08, vec![1, 2, 3]));
    assert!(crx.try_recv().is_err());
}

#[test]
fn update_pos_moves_broadcast_set_and_unregister_clears() {
    let (hub, _arx, brx) = hub_with((369.5, 73.0, 381.5), (373.5, 73.0, 381.5));
    let chunk = ChunkPos(23, 23);
    // B 走远（同 C 位置）后不再收到出生区块广播。
    hub.update_pos(2, (600.5, 73.0, 700.5));
    assert_eq!(hub.recipients_in_view(1, chunk), Vec::<u64>::new());
    // B 走回后恢复。
    hub.update_pos(2, (373.5, 73.0, 381.5));
    assert_eq!(hub.recipients_in_view(1, chunk), vec![2]);
    hub.broadcast(1, chunk, 0x08, &[]);
    assert!(brx.try_recv().is_ok());
    // 注销后幽灵通道不留存：unicast 失败，recipients 为空。
    hub.unregister(2);
    assert!(!hub.contains(2));
    assert!(hub.contains(1));
    assert_eq!(hub.len(), 1);
    assert!(!hub.unicast(2, 0x08, vec![]));
    hub.unregister(2);
}

#[test]
fn snapshot_reports_name_addr_pos_and_uptime() {
    let hub = BroadcastHub::new();
    let (atx, _arx) = crossbeam_channel::unbounded();
    hub.register(1, atx, 2, (369.5, 73.0, 381.5));
    // 旧 register 用户名/地址为空，快照仍可用（位置/时长正常）。
    let snap = hub.snapshot();
    assert_eq!(snap.len(), 1);
    assert_eq!(snap[0].conn_id, 1);
    assert!(snap[0].username.is_empty());
    assert_eq!(snap[0].pos, (369.5, 73.0, 381.5));
    assert_eq!(snap[0].radius, 2);
}

#[test]
fn register_with_name_snapshot_and_find_by_name() {
    let hub = BroadcastHub::new();
    let (atx, _arx) = crossbeam_channel::unbounded();
    let (btx, _brx) = crossbeam_channel::unbounded();
    hub.register_with_name(
        7,
        atx,
        4,
        (1.5, 64.0, 2.5),
        "Steve".into(),
        "127.0.0.1:50001".into(),
    );
    hub.register_with_name(9, btx, 4, (3.5, 64.0, 4.5), "Alex".into(), "127.0.0.1:50002".into());
    let mut snap = hub.snapshot();
    snap.sort_by_key(|e| e.conn_id);
    assert_eq!(snap.len(), 2);
    assert_eq!(snap[0].username, "Steve");
    assert_eq!(snap[0].addr, "127.0.0.1:50001");
    assert_eq!(snap[1].username, "Alex");
    // 精确匹配：大小写敏感。
    assert_eq!(hub.find_conn_by_name("Steve"), Some(7));
    assert_eq!(hub.find_conn_by_name("steve"), None);
    assert_eq!(hub.find_conn_by_name("Nobody"), None);
    // 位置更新后快照跟随。
    hub.update_pos(7, (10.5, 70.0, 20.5));
    let e = hub.snapshot().into_iter().find(|e| e.conn_id == 7).unwrap();
    assert_eq!(e.pos, (10.5, 70.0, 20.5));
    // 注销后快照消失、按名查找同步消失（无幽灵在线）。
    hub.unregister(7);
    assert!(hub.snapshot().iter().all(|e| e.conn_id != 7));
    assert_eq!(hub.find_conn_by_name("Steve"), None);
}

/// P51：UUID 注册/快照/查找（旧用户名入口仍返回空 uuid）。
#[test]
fn register_with_uuid_snapshot_and_find_by_uuid() {
    let hub = BroadcastHub::new();
    let (atx, _arx) = crossbeam_channel::unbounded();
    let (btx, _brx) = crossbeam_channel::unbounded();
    let a_uuid = mc_protocol::packets::stable_offline_uuid("Alpha").to_string();
    let b_uuid = mc_protocol::packets::stable_offline_uuid("Beta").to_string();
    hub.register_with_uuid(
        3, atx, 2, (0.0, 64.0, 0.0), "Alpha".into(), "addr-a".into(), a_uuid.clone(),
    );
    hub.register_with_uuid(
        4, btx, 2, (0.0, 64.0, 0.0), "Beta".into(), "addr-b".into(), b_uuid.clone(),
    );
    let snap = hub.snapshot();
    assert_eq!(snap.iter().find(|e| e.conn_id == 3).unwrap().uuid, a_uuid);
    assert_eq!(snap.iter().find(|e| e.conn_id == 4).unwrap().uuid, b_uuid);
    assert_eq!(hub.find_conn_by_uuid(&a_uuid), Some(3));
    assert_eq!(hub.find_conn_by_uuid(&b_uuid), Some(4));
    assert_eq!(hub.find_conn_by_uuid(&a_uuid.to_uppercase()), Some(3), "UUID 大小写无关");
    assert_eq!(hub.find_conn_by_uuid("not-a-uuid"), None);
    assert_eq!(hub.find_conn_by_uuid(""), None);
    hub.unregister(3);
    assert_eq!(hub.find_conn_by_uuid(&a_uuid), None);
    // 旧入口没有 uuid，不会被查到，但旧字段保持可用。
    let (ctx, _crx) = crossbeam_channel::unbounded();
    hub.register_with_name(5, ctx, 2, (0.0, 64.0, 0.0), "Legacy".into(), "addr-c".into());
    assert!(hub.snapshot().iter().find(|e| e.conn_id == 5).unwrap().uuid.is_empty());
    assert_eq!(hub.find_conn_by_name("Legacy"), Some(5));
}

#[test]
fn gamemode_defaults_survival_and_is_per_conn() {
    let hub = BroadcastHub::new();
    let (atx, _arx) = crossbeam_channel::unbounded();
    let (btx, _brx) = crossbeam_channel::unbounded();
    hub.register_with_name(1, atx, 2, (0.0, 64.0, 0.0), "A".into(), "x".into());
    hub.register_with_name(2, btx, 2, (0.0, 64.0, 0.0), "B".into(), "y".into());
    assert_eq!(hub.gamemode(1), GameMode::Survival);
    assert_eq!(GameMode::parse("creative"), Some(GameMode::Creative));
    assert!(hub.set_gamemode(1, GameMode::Creative));
    assert_eq!(hub.gamemode(1), GameMode::Creative);
    assert_eq!(hub.gamemode(2), GameMode::Survival);
    assert!(!hub.set_gamemode(99, GameMode::Creative));
    let snap = hub.snapshot();
    assert_eq!(snap.iter().find(|e| e.conn_id == 1).unwrap().gamemode, GameMode::Creative);
    assert_eq!(snap.iter().find(|e| e.conn_id == 2).unwrap().gamemode, GameMode::Survival);
}

#[test]
fn kick_signals_only_target_and_fails_when_offline() {
    let hub = BroadcastHub::new();
    let (atx, arx) = crossbeam_channel::unbounded();
    let (btx, brx) = crossbeam_channel::unbounded();
    hub.register_with_name(1, atx, 2, (0.0, 64.0, 0.0), "A".into(), "x".into());
    hub.register_with_name(2, btx, 2, (0.0, 64.0, 0.0), "B".into(), "y".into());
    assert!(hub.kick(1));
    let pkt = arx.try_recv().unwrap();
    assert_eq!(pkt.id, super::ADMIN_KICK_PACKET_ID);
    assert!(brx.try_recv().is_err(), "kick must not disturb other connections");
    assert!(!hub.kick(999), "kick of offline conn must fail");
}

#[test]
fn player_known_set_is_per_viewer_and_dedupes() {
    let hub = BroadcastHub::new();
    let (atx, _arx) = crossbeam_channel::unbounded();
    let (btx, _brx) = crossbeam_channel::unbounded();
    hub.register(1, atx, 2, (0.0, 64.0, 0.0));
    hub.register(2, btx, 2, (4.0, 64.0, 0.0));
    let a = PlayerEntityState { entity_id: 1_000_000_000, uuid: 11, pos: (0.0, 64.0, 0.0), yaw: 0.0, pitch: 0.0 };
    let b = PlayerEntityState { entity_id: 1_000_000_001, uuid: 22, pos: (4.0, 64.0, 0.0), yaw: 0.0, pitch: 0.0 };
    hub.enable_player(1, a);
    hub.enable_player(2, b);
    assert_eq!(hub.player_state(1), Some(a));
    assert!(hub.mark_player_known(2, a.entity_id));
    assert!(!hub.mark_player_known(2, a.entity_id), "second Spawn must be suppressed");
    assert!(!hub.is_player_known(1, a.entity_id), "known sets are per viewer");
    assert_eq!(hub.player_known_ids(2), vec![a.entity_id]);
    hub.unmark_player_known(2, a.entity_id);
    assert!(hub.mark_player_known(2, a.entity_id), "after Remove a re-Spawn is allowed");
    hub.update_player_pose(1, (1.0, 65.0, 2.0), 90.0, -10.0);
    assert_eq!(hub.player_state(1).unwrap().pos, (1.0, 65.0, 2.0));
    assert_eq!(hub.player_state(1).unwrap().yaw, 90.0);
}

#[test]
fn unregister_clears_player_state_and_viewer_known_entries() {
    let hub = BroadcastHub::new();
    let (atx, _arx) = crossbeam_channel::unbounded();
    let (btx, _brx) = crossbeam_channel::unbounded();
    hub.register(1, atx, 2, (0.0, 64.0, 0.0));
    hub.register(2, btx, 2, (4.0, 64.0, 0.0));
    let a = PlayerEntityState { entity_id: 1_000_000_002, uuid: 33, pos: (0.0, 64.0, 0.0), yaw: 0.0, pitch: 0.0 };
    hub.enable_player(1, a);
    assert!(hub.mark_player_known(2, a.entity_id));
    hub.unregister(1);
    assert!(hub.player_state(1).is_none());
    assert!(!hub.is_player_known(2, a.entity_id));
    assert!(hub.player_known_ids(1).is_empty());
    assert!(hub.player_states().is_empty());
}

fn block_update_body(x: i32, y: i32, z: i32, id: i32) -> Vec<u8> {
    let mut body = Vec::new();
    mc_protocol::packets::BlockUpdate { x, y, z, block_id: id }.encode_body(&mut body);
    body
}

#[test]
fn throttle_defaults_off_and_leaves_packet_stream_unchanged() {
    let (hub, _arx, brx) = hub_with((0.0, 64.0, 0.0), (1.0, 64.0, 0.0));
    assert!(!hub.throttle_enabled());
    assert_eq!(hub.max_queue(), DEFAULT_BROADCAST_MAX_QUEUE);
    assert_eq!(hub.throttle_stats(), (0, 0, 0));
    hub.broadcast(1, ChunkPos(0, 0), mc_protocol::packets::PLAY_BLOCK_UPDATE_S2C_ID, &[1, 2]);
    let got = brx.try_recv().unwrap();
    assert_eq!((got.id, got.body), (mc_protocol::packets::PLAY_BLOCK_UPDATE_S2C_ID, vec![1, 2]));
    assert!(hub.drain_throttled(2).is_empty(), "no hidden queue when disabled");
}

#[test]
fn throttle_merges_only_block_update_and_acks_stay_direct() {
    let (hub, arx, brx) = hub_with((0.0, 64.0, 0.0), (1.0, 64.0, 0.0));
    hub.set_throttle(true);
    let chunk = ChunkPos(0, 0);
    let id = mc_protocol::packets::PLAY_BLOCK_UPDATE_S2C_ID;
    hub.broadcast(1, chunk, id, &block_update_body(1, 70, 1, 1));
    hub.broadcast(1, chunk, id, &block_update_body(2, 71, 1, 2));
    hub.broadcast(1, chunk, id, &block_update_body(1, 70, 1, 9));
    // 不同包（掉落 Spawn）不合并：排两项。
    hub.broadcast(1, chunk, 0x01, &[7, 7]);
    assert!(brx.try_recv().is_err(), "throttled packets wait for the 50ms drain");
    let (queued, dropped, merged) = hub.throttle_stats();
    assert_eq!((queued, dropped, merged), (3, 0, 1), "only same-position updates merge");
    // Ack 永远直连本人，不进 hub 合并队列（P52 红线）。
    assert!(hub.unicast(1, mc_protocol::packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID, vec![3]));
    let ack = arx.try_recv().unwrap();
    assert_eq!(ack.id, mc_protocol::packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID);
    assert_eq!(hub.throttle_stats().2, 1, "Ack must never be merged");
    let drained = hub.drain_throttled(2);
    assert_eq!(drained.len(), 3);
    assert_eq!(drained[0].id, id);
    assert_eq!(drained[0].body, block_update_body(1, 70, 1, 9), "last write wins");
    assert_eq!(drained[1].id, id);
    assert_eq!(drained[1].body, block_update_body(2, 71, 1, 2), "other position stays");
    assert_eq!(drained[2].id, 0x01);
    assert_eq!(hub.throttle_stats().0, 0);
    assert!(hub.drain_throttled(2).is_empty());
    hub.set_throttle(false);
}

#[test]
fn throttle_drops_new_packets_at_queue_limit() {
    let (hub, _arx, _brx) = hub_with((0.0, 64.0, 0.0), (1.0, 64.0, 0.0));
    hub.set_throttle(true);
    hub.set_max_queue(2);
    hub.broadcast(1, ChunkPos(0, 0), 0x01, &[1]);
    hub.broadcast(1, ChunkPos(0, 0), 0x01, &[2]);
    hub.broadcast(1, ChunkPos(0, 0), 0x01, &[3]);
    assert_eq!(hub.throttle_stats(), (2, 1, 0));
    assert_eq!(hub.drain_throttled(2).len(), 2);
}

/// P79：天气扇出包序列固定（Clear/Rain/Thunder 各 3 包，reason 按
/// Begin/End + RainLevel + ThunderLevel；level 二值，包体 5 字节）。
#[test]
fn weather_bodies_cover_all_states_byte_exact() {
    use mc_world::world_time::Weather as W;
    // Clear：End(2,0) + RainLevel(7,0) + ThunderLevel(8,0)。
    let clear = super::weather_bodies(W::Clear);
    assert_eq!(clear.len(), 3);
    assert_eq!(clear[0], vec![0x02, 0x00, 0x00, 0x00, 0x00]);
    assert_eq!(clear[1], vec![0x07, 0x00, 0x00, 0x00, 0x00]);
    assert_eq!(clear[2], vec![0x08, 0x00, 0x00, 0x00, 0x00]);
    // Rain：Begin(1,0) + RainLevel(7,1.0) + ThunderLevel(8,0)。
    let rain = super::weather_bodies(W::Rain);
    assert_eq!(rain.len(), 3);
    assert_eq!(rain[0], vec![0x01, 0x00, 0x00, 0x00, 0x00]);
    assert_eq!(rain[1], vec![0x07, 0x3F, 0x80, 0x00, 0x00]);
    assert_eq!(rain[2], vec![0x08, 0x00, 0x00, 0x00, 0x00]);
    // Thunder：Begin(1,0) + RainLevel(7,1.0) + ThunderLevel(8,1.0)。
    let thunder = super::weather_bodies(W::Thunder);
    assert_eq!(thunder.len(), 3);
    assert_eq!(thunder[0], vec![0x01, 0x00, 0x00, 0x00, 0x00]);
    assert_eq!(thunder[1], vec![0x07, 0x3F, 0x80, 0x00, 0x00]);
    assert_eq!(thunder[2], vec![0x08, 0x3F, 0x80, 0x00, 0x00]);
    // 包体都能按 GameEvent 解回（reason/value 与上面逐字节断言一致）。
    for (bodies, reasons) in [
        (clear, [2u8, 7, 8]),
        (rain, [1u8, 7, 8]),
        (thunder, [1u8, 7, 8]),
    ] {
        for (body, reason) in bodies.iter().zip(reasons) {
            let (ev, used) = mc_protocol::packets::GameEvent::decode_body(body).unwrap();
            assert_eq!(used, body.len());
            assert_eq!(ev.reason, reason);
        }
    }
}

/// P79：`broadcast_weather` 全服扇出（不按视距；已注销的收不到；返回值排序）。
#[test]
fn broadcast_weather_reaches_everyone_regardless_of_distance() {
    use mc_world::world_time::Weather as W;
    let (hub, arx, brx) = hub_with((0.0, 64.0, 0.0), (1.0, 64.0, 0.0));
    // 远端 C 在视距外：`broadcast` 到不了，`broadcast_weather` 必须到。
    let (ctx, crx) = crossbeam_channel::unbounded();
    hub.register(3, ctx, 2, (600.5, 73.0, 700.5));
    let delivered = super::broadcast_weather(&hub, W::Rain);
    assert_eq!(delivered, vec![1, 2, 3]);
    for rx in [&arx, &brx, &crx] {
        for want in [1u8, 7, 8] {
            let pkt = rx.try_recv().expect("weather must fan out 3 GameEvents to every conn");
            assert_eq!(pkt.id, mc_protocol::packets::PLAY_GAME_EVENT_ID);
            assert_eq!(pkt.id, 0x27);
            let (ev, used) = mc_protocol::packets::GameEvent::decode_body(&pkt.body).unwrap();
            assert_eq!(used, pkt.body.len());
            assert_eq!(ev.reason, want);
        }
        assert!(rx.try_recv().is_err(), "exactly 3 weather packets per conn");
    }
    // 已注销的收不到，也不进 delivered。
    hub.unregister(3);
    let delivered = super::broadcast_weather(&hub, W::Clear);
    assert_eq!(delivered, vec![1, 2]);
    assert!(crx.try_recv().is_err());
    for rx in [&arx, &brx] {
        let pkt = rx.try_recv().unwrap();
        assert_eq!(pkt.id, 0x27);
        let (ev, _) = mc_protocol::packets::GameEvent::decode_body(&pkt.body).unwrap();
        assert_eq!(ev.reason, 2, "clear starts with EndRaining");
    }
}
/// P122：渐变包序——切换只有 Begin/End 首包，等级步只发变化侧，
/// 指定等级三包（Join 中途补发）Begin/End + 当前等级逐字节可解。
#[test]
fn weather_ramp_transition_and_level_bodies_are_stepped() {
    use mc_world::world_time::Weather as W;
    let decode = |body: &[u8]| mc_protocol::packets::GameEvent::decode_body(body).unwrap().0;
    // 首包：晴 End(2)、雨/雷 Begin(1)，各 1 包。
    assert_eq!(super::weather_transition_bodies(W::Clear).len(), 1);
    assert_eq!(decode(&super::weather_transition_bodies(W::Clear)[0]).reason, 2);
    assert_eq!(decode(&super::weather_transition_bodies(W::Thunder)[0]).reason, 1);
    // 等级步：双侧 / 单侧（雨恒定时只发雷量）/ 空（不发）。
    let both = super::weather_level_bodies(Some(0.5), Some(0.5));
    assert_eq!(both.len(), 2);
    assert_eq!(decode(&both[0]).reason, 7);
    assert_eq!(decode(&both[0]).value, 0.5);
    assert_eq!(decode(&both[1]).reason, 8);
    let thunder_only = super::weather_level_bodies(None, Some(0.25));
    assert_eq!(thunder_only.len(), 1);
    assert_eq!(decode(&thunder_only[0]).reason, 8);
    assert_eq!(decode(&thunder_only[0]).value, 0.25);
    assert!(super::weather_level_bodies(None, None).is_empty());
    // 指定等级三包与二值 snap 同形（Join 补发中途等级用）。
    let at = super::weather_bodies_at(W::Rain, 0.4, 0.0);
    assert_eq!(at.len(), 3);
    assert_eq!(decode(&at[0]).reason, 1);
    assert_eq!(decode(&at[1]).value, 0.4);
    assert_eq!(decode(&at[2]).value, 0.0);
    assert_eq!(super::weather_bodies_at(W::Thunder, 1.0, 1.0), super::weather_bodies(W::Thunder));

    // 扇出：首包 1 个/人，等级步只发单侧 1 个/人，双 None 全员不收。
    let (hub, arx, brx) = hub_with((0.0, 64.0, 0.0), (1.0, 64.0, 0.0));
    assert_eq!(super::broadcast_weather_transition(&hub, W::Rain), vec![1, 2]);
    for rx in [&arx, &brx] {
        let pkt = rx.try_recv().unwrap();
        assert_eq!(decode(&pkt.body).reason, 1);
        assert!(rx.try_recv().is_err(), "transition is exactly one packet");
    }
    assert_eq!(super::broadcast_weather_levels(&hub, None, Some(0.5)), vec![1, 2]);
    for rx in [&arx, &brx] {
        let pkt = rx.try_recv().unwrap();
        assert_eq!(decode(&pkt.body).reason, 8);
        assert!(rx.try_recv().is_err());
    }
    assert!(super::broadcast_weather_levels(&hub, None, None).is_empty());
    assert!(arx.try_recv().is_err(), "empty step must not fan out");
}

/// P78：`broadcast_all` 全服扇出（不按视距过滤；`except` 本人不收）。
#[test]
fn broadcast_all_reaches_everyone_except_sender_regardless_of_distance() {
    let (hub, arx, brx) = hub_with((0.0, 64.0, 0.0), (1.0, 64.0, 0.0));
    // 远端 C 在视距外：`broadcast` 到不了，`broadcast_all` 必须到。
    let (ctx, crx) = crossbeam_channel::unbounded();
    hub.register(3, ctx, 2, (600.5, 73.0, 700.5));
    let id = mc_protocol::packets::PLAY_SYSTEM_CHAT_S2C_ID;
    hub.broadcast_all(Some(1), id, &[9, 9]);
    assert!(arx.try_recv().is_err(), "sender must not receive its own announcement");
    assert_eq!(brx.try_recv().unwrap().body, vec![9, 9]);
    assert_eq!(crx.try_recv().unwrap().id, id, "chat ignores view distance");
    // None = 全发（含调用者自己，/api/say 口径）。
    hub.broadcast_all(None, id, &[7]);
    assert!(arx.try_recv().is_ok());
    assert!(brx.try_recv().is_ok());
    assert!(crx.try_recv().is_ok());
    // 已注销的连接收不到。
    hub.unregister(3);
    hub.broadcast_all(None, id, &[7]);
    assert!(crx.try_recv().is_err());
}

/// P78：聊天节流门默认 1000ms；首放行、紧跟拒绝、间隔 0 恒放行。
#[test]
fn chat_gate_defaults_to_1s_and_zero_disables() {
    let hub = BroadcastHub::new();
    assert_eq!(hub.chat_min_interval_ms(), DEFAULT_CHAT_MIN_INTERVAL_MS);
    assert_eq!(DEFAULT_CHAT_MIN_INTERVAL_MS, 1000);
    assert!(hub.try_chat_gate(), "first broadcast passes");
    assert!(!hub.try_chat_gate(), "immediate second broadcast is throttled");
    hub.set_chat_min_interval_ms(0);
    assert_eq!(hub.chat_min_interval_ms(), 0);
    assert!(hub.try_chat_gate());
    assert!(hub.try_chat_gate(), "interval 0 never throttles");
}

/// P84：挖掘目标记住/取走/换目标语义（纯状态，不发包）。
#[test]
fn dig_target_set_take_and_retarget() {
    let hub = BroadcastHub::new();
    let (atx, _arx) = crossbeam_channel::unbounded();
    hub.register(1, atx, 2, (0.0, 64.0, 0.0));
    assert_eq!(hub.dig_target(1), None);
    assert!(!hub.cancel_dig_overlay(1), "no target → no broadcast");
    hub.set_dig_target(1, 369, 72, 381);
    assert_eq!(hub.dig_target(1), Some((369, 72, 381)));
    // 换目标：调用方先取走旧格（此处只 pin 状态口径，发包顺序由 e2e 覆盖）。
    hub.set_dig_target(1, 370, 72, 381);
    assert_eq!(hub.dig_target(1), Some((370, 72, 381)));
    assert_eq!(hub.take_dig_target(1), Some((370, 72, 381)));
    assert_eq!(hub.dig_target(1), None);
    assert_eq!(hub.take_dig_target(1), None);
    // 注销清状态（断线 255 由注销前的 cancel_dig_overlay 先发）。
    hub.set_dig_target(1, 369, 72, 381);
    hub.unregister(1);
    assert_eq!(hub.dig_target(1), None);
    assert!(!hub.cancel_dig_overlay(1));
}

/// P84：取消 overlay 发 stage 255 给视距内视者（entity=操作者对外 id），
/// 操作者本人与视距外零包；第二次取消无操作。
#[test]
fn dig_overlay_cancel_reaches_viewers_but_not_far_connection() {
    // A(1) 与 B(2) 同在出生区块；远端 C 在视距外。
    let (hub, arx, brx) = hub_with((369.5, 73.0, 381.5), (373.5, 73.0, 381.5));
    let (ctx, crx) = crossbeam_channel::unbounded();
    hub.register(3, ctx, 2, (600.5, 73.0, 700.5));
    hub.enable_player(
        1,
        PlayerEntityState {
            entity_id: 1_000_000_007,
            uuid: 7,
            pos: (369.5, 73.0, 381.5),
            yaw: 0.0,
            pitch: 0.0,
        },
    );
    hub.set_dig_target(1, 369, 72, 381);
    assert!(hub.cancel_dig_overlay(1), "active target must cancel");
    // B 收到 0x05：entity=操作者对外 id + pos + stage 255。
    let got = brx.try_recv().expect("viewer must receive the cancel");
    assert_eq!(got.id, mc_protocol::packets::PLAY_BLOCK_DESTRUCTION_S2C_ID);
    assert_eq!(got.id, 0x05);
    let p = mc_protocol::packets::BlockDestruction::decode_body(&got.body).unwrap().0;
    assert_eq!(
        p,
        mc_protocol::packets::BlockDestruction {
            entity_id: 1_000_000_007,
            x: 369,
            y: 72,
            z: 381,
            stage: mc_protocol::packets::DESTROY_STAGE_CANCEL,
        }
    );
    assert_eq!(p.stage, 255);
    // A（本人，except）与 C（视距外）零包。
    assert!(arx.try_recv().is_err(), "actor must not receive its own overlay");
    assert!(crx.try_recv().is_err(), "far connection must receive nothing");
    // 目标已取走：第二次取消无操作、无新包。
    assert!(!hub.cancel_dig_overlay(1), "second cancel must be a no-op");
    assert!(brx.try_recv().is_err());
}

/// P84：无对外玩家登记时 entity 回退 `PLAYER_ENTITY_ID`（与接线同口径），
/// 视距过滤不变。
#[test]
fn dig_overlay_cancel_falls_back_to_entity_1_without_player_state() {
    let (hub, _arx, brx) = hub_with((369.5, 73.0, 381.5), (373.5, 73.0, 381.5));
    hub.set_dig_target(1, 369, 72, 381);
    assert!(hub.cancel_dig_overlay(1));
    let got = brx.try_recv().expect("viewer must receive the cancel");
    let p = mc_protocol::packets::BlockDestruction::decode_body(&got.body).unwrap().0;
    assert_eq!(p.entity_id, crate::drop_state::PLAYER_ENTITY_ID);
    assert_eq!((p.x, p.y, p.z, p.stage), (369, 72, 381, 255));
}

/// P97：玩家聊天广播走 SystemChat（124）全服（含发送者本人，
/// `<名字> 文本`），并入聊天日志；视距外也达。
#[test]
fn broadcast_player_chat_reaches_all_and_logs() {
    let hub = BroadcastHub::new();
    let (atx, arx) = crossbeam_channel::unbounded();
    let (btx, brx) = crossbeam_channel::unbounded();
    hub.register_with_name(1, atx, 2, (0.0, 64.0, 0.0), "Alice".into(), "a".into());
    hub.register_with_name(2, btx, 2, (600.0, 64.0, 700.0), "Bob".into(), "b".into());
    super::broadcast_player_chat(&hub, "Alice", "hello all");
    for rx in [&arx, &brx] {
        let got = rx.try_recv().expect("player chat must fan out to every conn");
        assert_eq!(got.id, mc_protocol::packets::PLAY_SYSTEM_CHAT_S2C_ID);
        assert_eq!(got.id, 124);
        let (chat, used) = mc_protocol::packets::SystemChat::decode_body(&got.body).unwrap();
        assert_eq!(used, got.body.len());
        assert_eq!((chat.text.as_str(), chat.overlay), ("<Alice> hello all", false));
    }
    let log = hub.chatlog_snapshot();
    assert_eq!(log.len(), 1);
    assert_eq!((log[0].sender.as_str(), log[0].text.as_str(), log[0].source.as_str()), ("Alice", "hello all", "player"));
    assert!(log[0].ts_ms > 0);
}

/// P97：聊天日志是环形缓冲（超容量丢最旧、顺序老→新）。
#[test]
fn chatlog_ring_drops_oldest_past_capacity() {
    let hub = BroadcastHub::new();
    let cap = super::DEFAULT_CHAT_LOG_CAPACITY;
    for i in 0..(cap + 5) {
        hub.record_chat_log("S", &format!("m{i}"), "say");
    }
    let log = hub.chatlog_snapshot();
    assert_eq!(log.len(), cap);
    assert_eq!(log[0].text, "m5", "oldest five dropped");
    assert_eq!(log[cap - 1].text, format!("m{}", cap + 4));
}

/// P97：玩家聊天文本校验口径（256 字符/非空/无非法字符/非命令）。
#[test]
fn player_chat_text_validity_rules() {
    assert!(super::player_chat_text_valid("hello"));
    assert!(super::player_chat_text_valid(&"x".repeat(256)));
    assert!(!super::player_chat_text_valid(&"x".repeat(257)));
    assert!(!super::player_chat_text_valid(""));
    assert!(!super::player_chat_text_valid("   "));
    assert!(!super::player_chat_text_valid("/say hi"), "commands go via chat_command, not chat");
    assert!(!super::player_chat_text_valid("bad §color"));
    assert!(!super::player_chat_text_valid("bad\nline"));
    assert!(!super::player_chat_text_valid("bad\x7fchar"));
}
