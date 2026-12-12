//! P95：命令真执行 + 补全响应 e2e（显式 `.with_command_execute(true)`；
//! 库默认关时命令包被安全忽略的主路径另测）。包号/布局见
//! `mc-protocol::packets::play_command_execute` 头（Pumpkin/wikidata/777 三方）。
mod common;

use common::*;
use mc_network::{BroadcastHub, DropState, NetConfig, WorldTimeState};
use mc_protocol::packets;
use mc_world::world_time::Weather;
use mc_world::MutableWorld;
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

fn tmp_dir(tag: &str) -> std::path::PathBuf {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    std::env::temp_dir().join(format!("mc-cmdexec-e2e-{}-{}-{n}", std::process::id(), tag))
}

/// 一服三件套（与 weather e2e 同形）：hub + drops + mutable + 共享 world_time。
struct Fixture {
    hub: Arc<BroadcastHub>,
    world_time: Arc<WorldTimeState>,
    dir: std::path::PathBuf,
    addr: std::net::SocketAddr,
}

async fn spawn_fixture_async(tag: &str, execute: bool) -> Fixture {
    let world_time = Arc::new(WorldTimeState::default());
    let dir = tmp_dir(tag);
    let drops = Arc::new(DropState::new(dir.clone(), 777));
    let hub = Arc::new(BroadcastHub::new());
    let mutable = Arc::new(MutableWorld::new(777));
    let config = NetConfig::new(100, "p95-cmdexec".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_hub(Arc::clone(&hub))
        .with_drops(Arc::clone(&drops))
        .with_mutable_world(Arc::clone(&mutable))
        .with_world_time(Arc::clone(&world_time))
        .with_commands(true)
        .with_player_abilities(true)
        .with_command_execute(execute);
    let addr = spawn_server(config).await;
    Fixture {
        hub,
        world_time,
        dir,
        addr,
    }
}

/// 排空 Join 余包（300ms 无包即安静；与 weather e2e 同口径）。
async fn drain_leftovers(stream: &mut tokio::net::TcpStream) {
    loop {
        match tokio::time::timeout(
            Duration::from_millis(300),
            read_frame_timeout(stream, Duration::from_secs(1)),
        )
        .await
        {
            Ok(Ok(_)) => {}
            _ => break,
        }
    }
}

async fn send_chat_command(stream: &mut tokio::net::TcpStream, command: &str) {
    let mut pkt = Vec::new();
    packets::encode_chat_command_packet(
        &packets::ChatCommand {
            command: command.into(),
        },
        &mut pkt,
    );
    stream.write_all(&pkt).await.unwrap();
}

async fn send_suggestion(stream: &mut tokio::net::TcpStream, id: i32, text: &str) {
    let mut pkt = Vec::new();
    packets::encode_command_suggestion_request_packet(
        &packets::CommandSuggestionRequest {
            transaction_id: id,
            text: text.into(),
        },
        &mut pkt,
    );
    stream.write_all(&pkt).await.unwrap();
}

/// 读到首条包含 `needle` 的 SystemChat（跳过其它包），返回全文。
async fn read_system_chat_until(
    stream: &mut tokio::net::TcpStream,
    needle: &str,
    who: &str,
) -> String {
    for _ in 0..64 {
        let (id, payload) = read_frame_timeout(stream, Duration::from_secs(10))
            .await
            .unwrap_or_else(|e| panic!("{who}: waiting SystemChat {needle:?}: {e}"));
        if id == packets::PLAY_SYSTEM_CHAT_S2C_ID {
            let (msg, _) = packets::SystemChat::decode_body(&payload).unwrap();
            if msg.text.contains(needle) {
                return msg.text;
            }
        }
    }
    panic!("{who}: SystemChat containing {needle:?} never arrived");
}

/// 读到首条补全响应并解码。
async fn read_suggestions_until(
    stream: &mut tokio::net::TcpStream,
    who: &str,
) -> packets::CommandSuggestions {
    for _ in 0..64 {
        let (id, payload) = read_frame_timeout(stream, Duration::from_secs(10))
            .await
            .unwrap_or_else(|e| panic!("{who}: waiting CommandSuggestions: {e}"));
        if id == packets::PLAY_COMMAND_SUGGESTIONS_S2C_ID {
            assert_eq!(id, 0x0F, "command_suggestions packet id must be 15 (0x0F)");
            let (v, used) = packets::CommandSuggestions::decode_body(&payload).unwrap();
            assert_eq!(used, payload.len());
            return v;
        }
    }
    panic!("{who}: CommandSuggestions never arrived");
}

fn hub_gamemode(fx: &Fixture, username: &str) -> Option<mc_network::GameMode> {
    fx.hub
        .snapshot()
        .into_iter()
        .find(|e| e.username == username)
        .map(|e| e.gamemode)
}

#[tokio::test]
async fn chat_command_gamemode_creative_takes_effect_and_stays_connected() {
    let fx = spawn_fixture_async("gamemode", true).await;
    let mut a = login_and_join(fx.addr, "CmdGM", 2).await;
    drain_leftovers(&mut a).await;
    assert_eq!(
        hub_gamemode(&fx, "CmdGM"),
        Some(mc_network::GameMode::Survival)
    );

    send_chat_command(&mut a, "gamemode creative").await;
    // 成功反馈给本人（SystemChat）+ 模式内存已切换。
    let text = read_system_chat_until(&mut a, "creative", "A(gamemode)").await;
    assert!(
        text.contains("gamemode"),
        "feedback must name gamemode: {text}"
    );
    assert_eq!(
        hub_gamemode(&fx, "CmdGM"),
        Some(mc_network::GameMode::Creative)
    );
    // abilities 联动 0x41（创造标志）在其后到达（hub unicast，loop 尾排空）。
    let mut saw_abilities = false;
    for _ in 0..16 {
        let (id, payload) = read_frame_timeout(&mut a, Duration::from_secs(5))
            .await
            .unwrap();
        if id == packets::PLAY_PLAYER_ABILITIES_S2C_ID {
            let (ab, used) = packets::PlayerAbilities::decode_body(&payload).unwrap();
            assert_eq!(used, payload.len());
            assert_eq!(ab.flags, 0x0D, "creative abilities flags");
            saw_abilities = true;
            break;
        }
    }
    assert!(
        saw_abilities,
        "must receive PlayerAbilities 0x41 after /gamemode creative"
    );

    // 不断线：其后还能执行下一条命令（切回生存 + 再查模式）。
    send_chat_command(&mut a, "gamemode survival").await;
    let text = read_system_chat_until(&mut a, "survival", "A(gamemode back)").await;
    assert!(text.contains("gamemode"), "feedback: {text}");
    assert_eq!(
        hub_gamemode(&fx, "CmdGM"),
        Some(mc_network::GameMode::Survival)
    );
    let _ = std::fs::remove_dir_all(&fx.dir);
}

#[tokio::test]
async fn unknown_and_bad_commands_fail_without_disconnect() {
    let fx = spawn_fixture_async("unknown", true).await;
    let mut a = login_and_join(fx.addr, "CmdBad", 2).await;
    drain_leftovers(&mut a).await;

    // 未知命令 → 失败反馈（不断线，模式不变）。
    send_chat_command(&mut a, "definitelynotacommand xyz").await;
    let text = read_system_chat_until(&mut a, "Unknown command", "A(unknown)").await;
    assert!(
        text.contains("definitelynotacommand"),
        "feedback must echo name: {text}"
    );
    assert_eq!(
        hub_gamemode(&fx, "CmdBad"),
        Some(mc_network::GameMode::Survival)
    );

    // 参数错 → 失败反馈（坏模式名；模式不变）。
    send_chat_command(&mut a, "gamemode bogusmode").await;
    let text = read_system_chat_until(&mut a, "Unknown gamemode", "A(bad mode)").await;
    assert!(text.contains("bogusmode"), "feedback: {text}");
    assert_eq!(
        hub_gamemode(&fx, "CmdBad"),
        Some(mc_network::GameMode::Survival)
    );

    // 畸形 chat_command 整包拒绝（坏字符串长度）后仍在线：紧接着 help 应答。
    mc_network::framing::write_packet(&mut a, packets::PLAY_CHAT_COMMAND_C2S_ID, &[0x40, b'x'])
        .await
        .unwrap();
    send_chat_command(&mut a, "help").await;
    let text =
        read_system_chat_until(&mut a, "Available commands", "A(help after malformed)").await;
    assert!(
        text.contains("/gamemode"),
        "help must list commands: {text}"
    );
    assert!(
        text.contains("/gamerule"),
        "help must list gamerule: {text}"
    );
    let _ = std::fs::remove_dir_all(&fx.dir);
}

#[tokio::test]
async fn time_weather_and_say_commands_take_effect() {
    let fx = spawn_fixture_async("timeweather", true).await;
    let mut a = login_and_join(fx.addr, "CmdTW", 2).await;
    let mut b = login_and_join(fx.addr, "CmdOther", 2).await;
    drain_leftovers(&mut a).await;
    drain_leftovers(&mut b).await;

    // /time：共享状态落 tick + 自己收到 set_time(0x73) + 反馈。
    send_chat_command(&mut a, "time 13000").await;
    let text = read_system_chat_until(&mut a, "13000", "A(time)").await;
    assert!(text.contains("time"), "feedback: {text}");
    // 全服唯一 ticker 在持续推进 tick，断言落在设置点之后一小窗内（防 flake）。
    let tick_now = fx.world_time.tick().rem_euclid(24_000);
    assert!(
        (13_000..14_000).contains(&tick_now),
        "world_time tick must be ~13000, got {tick_now}"
    );
    let mut saw_set_time = false;
    for _ in 0..16 {
        let (id, payload) = read_frame_timeout(&mut a, Duration::from_secs(5))
            .await
            .unwrap();
        if id == packets::PLAY_SET_TIME_ID {
            assert_eq!(payload.len(), 9, "set_time body = i64 + bool");
            saw_set_time = true;
            break;
        }
    }
    assert!(saw_set_time, "must receive set_time after /time 13000");

    // /weather：共享状态 + 全服 GameEvent 0x27（B 也收到）+ 反馈给执行者。
    send_chat_command(&mut a, "weather rain").await;
    let text = read_system_chat_until(&mut a, "rain", "A(weather)").await;
    assert!(text.contains("weather"), "feedback: {text}");
    assert_eq!(fx.world_time.weather(), Weather::Rain);
    // B 侧应收到 BeginRaining(1)（跳过其间其它包）。
    let mut saw_rain = false;
    for _ in 0..16 {
        let (id, payload) = read_frame_timeout(&mut b, Duration::from_secs(5))
            .await
            .unwrap();
        if id == packets::PLAY_GAME_EVENT_ID {
            let (ev, _) = packets::GameEvent::decode_body(&payload).unwrap();
            if ev.reason == 1 {
                saw_rain = true;
                break;
            }
        }
    }
    assert!(
        saw_rain,
        "other conn must receive weather GameEvent after /weather rain"
    );

    // /say：全服 SystemChat（B 收到，含执行者自己的回显）。
    send_chat_command(&mut a, "say hello everyone").await;
    let text_b = read_system_chat_until(&mut b, "hello everyone", "B(say)").await;
    assert!(
        text_b.contains("[Server]"),
        "say must be server-prefixed: {text_b}"
    );
    let _ = std::fs::remove_dir_all(&fx.dir);
}

#[tokio::test]
async fn suggestion_request_answers_with_literal_prefix_matches() {
    let fx = spawn_fixture_async("suggest", true).await;
    let mut a = login_and_join(fx.addr, "CmdSug", 2).await;
    drain_leftovers(&mut a).await;

    // 首词 literal 前缀：/gamem → gamemode，范围覆盖已输 token。
    send_suggestion(&mut a, 42, "/gamem").await;
    let v = read_suggestions_until(&mut a, "A(/gamem)").await;
    assert_eq!(v.transaction_id, 42);
    assert_eq!((v.start, v.length), (1, 5));
    assert!(
        v.matches.iter().any(|m| m.suggestion == "gamemode"),
        "matches: {:?}",
        v.matches
    );

    // 参数字面量：/gamemode c → creative，范围在参数 token 上。
    send_suggestion(&mut a, 43, "/gamemode c").await;
    let v = read_suggestions_until(&mut a, "A(/gamemode c)").await;
    assert_eq!(v.transaction_id, 43);
    assert_eq!((v.start, v.length), (10, 1));
    assert!(
        v.matches.iter().any(|m| m.suggestion == "creative"),
        "matches: {:?}",
        v.matches
    );

    // 空参数位：/weather <光标> → clear/rain/thunder 全列，length 0。
    send_suggestion(&mut a, 44, "/weather ").await;
    let v = read_suggestions_until(&mut a, "A(/weather )").await;
    assert_eq!(v.transaction_id, 44);
    assert_eq!(v.length, 0);
    for want in ["clear", "rain", "thunder"] {
        assert!(
            v.matches.iter().any(|m| m.suggestion == want),
            "missing {want}: {:?}",
            v.matches
        );
    }

    // 畸形补全请求整包拒绝后仍在线：紧接着的合法请求照样应答。
    mc_network::framing::write_packet(
        &mut a,
        packets::PLAY_COMMAND_SUGGESTION_C2S_ID,
        &[0x01, 0x40, b'x'],
    )
    .await
    .unwrap();
    send_suggestion(&mut a, 45, "/help ").await;
    let v = read_suggestions_until(&mut a, "A(after malformed)").await;
    assert_eq!(v.transaction_id, 45);
    assert!(
        v.matches.is_empty(),
        "/help has no argument matches: {:?}",
        v.matches
    );
    let _ = std::fs::remove_dir_all(&fx.dir);
}

/// P124：`/gamerule` set/get 真生效于共享 `world_time`（ticker/爆炸/死亡共读
/// 同一原子组）；未知规则与非 bool 值按现行错误口径回反馈且不断线。
/// 本夹具 drops 为 legacy 无 store 模式，set/get 反馈须注明 `(not persisted)`；
/// 落盘重启恢复另由 mc-world 单测与 gamerule_admin_e2e 覆盖。
#[tokio::test]
async fn gamerule_command_set_get_and_error_discipline_take_effect() {
    let fx = spawn_fixture_async("gamerule", true).await;
    let mut a = login_and_join(fx.addr, "CmdGR", 2).await;
    drain_leftovers(&mut a).await;

    // get 缺省（单段查询子集不变）。
    send_chat_command(&mut a, "gamerule keepInventory").await;
    let text = read_system_chat_until(&mut a, "keepInventory is false", "A(gr get default)").await;
    assert!(text.contains("Game rule keepInventory is false"), "feedback: {text}");
    assert!(text.contains("(not persisted)"), "legacy mode must note memory-only: {text}");

    // set 真值落共享状态（非进程内私有 map）。
    send_chat_command(&mut a, "gamerule keepInventory true").await;
    let text = read_system_chat_until(&mut a, "set to true", "A(gr set true)").await;
    assert!(text.contains("Game rule keepInventory set to true"), "feedback: {text}");
    assert!(text.contains("(not persisted)"), "legacy mode must note memory-only: {text}");
    assert_eq!(fx.world_time.gamerule("keepInventory"), Some(true), "shared state must change");

    // doDaylightCycle 同口径落共享状态，随后恢复默认（tick 恢复推进）。
    send_chat_command(&mut a, "gamerule doDaylightCycle false").await;
    let _ = read_system_chat_until(&mut a, "doDaylightCycle set to false", "A(gr daylight)").await;
    assert_eq!(fx.world_time.gamerule("doDaylightCycle"), Some(false));

    // 未知规则（含本轮范围外原版名）：明确未知反馈，不新建、不改状态。
    send_chat_command(&mut a, "gamerule noSuchRule_xyz true").await;
    let text = read_system_chat_until(&mut a, "Unknown gamerule: noSuchRule_xyz", "A(gr unknown)").await;
    assert!(text.contains("Unknown gamerule"), "feedback: {text}");
    send_chat_command(&mut a, "gamerule doFireTick true").await;
    let _ = read_system_chat_until(&mut a, "Unknown gamerule: doFireTick", "A(gr out of scope)").await;
    assert_eq!(fx.world_time.gamerule("doFireTick"), None);

    // 非 bool 值：parse 层现行口径拒绝（InvalidBool)，状态不变。
    send_chat_command(&mut a, "gamerule keepInventory yes").await;
    let text = read_system_chat_until(&mut a, "Invalid bool value", "A(gr bad bool)").await;
    assert!(text.contains("yes"), "feedback must echo bad value: {text}");
    assert_eq!(fx.world_time.gamerule("keepInventory"), Some(true), "bad bool must not change state");

    // 不断线：其后 get 读回真值；再恢复两条缺省收尾。
    send_chat_command(&mut a, "gamerule keepInventory").await;
    let _ = read_system_chat_until(&mut a, "keepInventory is true", "A(gr get true)").await;
    send_chat_command(&mut a, "gamerule keepInventory false").await;
    let _ = read_system_chat_until(&mut a, "keepInventory set to false", "A(gr restore keep)").await;
    send_chat_command(&mut a, "gamerule doDaylightCycle true").await;
    let _ = read_system_chat_until(&mut a, "doDaylightCycle set to true", "A(gr restore daylight)").await;
    assert_eq!(fx.world_time.gamerule("keepInventory"), Some(false));
    assert_eq!(fx.world_time.gamerule("doDaylightCycle"), Some(true));
    let _ = std::fs::remove_dir_all(&fx.dir);
}

#[tokio::test]
async fn command_execute_off_ignores_packets_without_disconnect() {
    let fx = spawn_fixture_async("off", false).await;
    let mut a = login_and_join(fx.addr, "CmdOff", 2).await;
    drain_leftovers(&mut a).await;

    // 关时发 gamemode：无反馈、无模式变化（连接不断、包被安全忽略）。
    send_chat_command(&mut a, "gamemode creative").await;
    send_suggestion(&mut a, 9, "/gamemode c").await;
    let quiet = tokio::time::timeout(
        Duration::from_millis(800),
        read_frame_timeout(&mut a, Duration::from_secs(2)),
    )
    .await;
    assert!(
        quiet.is_err(),
        "command_execute off must stay silent, got {quiet:?}"
    );
    assert_eq!(
        hub_gamemode(&fx, "CmdOff"),
        Some(mc_network::GameMode::Survival)
    );
    let _ = std::fs::remove_dir_all(&fx.dir);
}
