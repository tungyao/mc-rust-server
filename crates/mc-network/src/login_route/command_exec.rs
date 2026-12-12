//! command_exec: P95 C2S 命令真执行 + 补全响应（logic 侧，只兼容 26.3/777）。
//!
//! 线程/所有权纪律（沿 P52 三任务结构与 ADMIN_KICK 范式）：本模块只被
//! `play_loop` 调用——net 模式下 `play_loop` 是持有本连接 stream 的任务，
//! ECS 模式下它是 logic 任务（经 `EcsSocket` 唯一 Outbound 队列落到 writer
//! 任务写真实 socket）。给执行者本人的反馈/响应走 `write_packet_any` 直写
//! 本连接（与重生/背包全量同步在 `play_loop` 的直写同形）；跨连接的广播与
//! 状态联动一律走 hub 队列（`unicast`/`broadcast_all`，由各接收方自己的
//! `play_loop` 排空代写），admin 线程从不写 socket、也不在这里被调用。
//! 权威状态只经既有函数修改：gamemode=`apply_gamemode`（hub 内存 + 0x41，
//! 并按后台同口径落盘）、weather/time=`WorldTimeState`（同一 Arc，ticker
//! 与 admin 共用）+ `broadcast_weather`/set_time unicast 扇出、
//! say=hub `broadcast_all`（与 `/api/say` 同 handler 口径含节流门）。
//!
//! 已支持（按 `mc-commands` 声明树执行）：help、gamemode、weather、time、
//! say、gamerule（get 单段 + set 双段，P124 起接真系统）、op 仅回明确不支持。
//! 补全：`command_suggestion`（0x0F）按声明树字面量前缀回 `command_suggestions`。
//!
//! 未支持/残留：
//! - `give`：P87 声明树 7 个 literal 里没有它（节点数 15 已三处 pin），按树
//!   执行判未知命令回失败反馈；背包权威路径（`add_item` +
//!   `build_full_inventory_body`）现成，后续扩声明树时再接。
//! - `gamerule`（P124）：4 条真系统经 `WorldTimeState::set_gamerule` 同一入口
//!   校验+落盘（redb meta 四键组）+改内存，状态随共享 `world_time` Arc 全服
//!   一份，ticker/爆炸结算/死亡复活共读同一原子组；无 store（legacy，
//!   `opts.drops` 缺失或其 redb 为 None）时仅内存值，set/get 反馈后缀
//!   `(not persisted)` 注明不落盘。表外规则名回 `Unknown gamerule`，不假装
//!   生效；不发 `game_rule_values`（CB 40）同步包（任务口径：hub 无需广播）。
//! - `op`：全仓无 OP/权限名单存储，执行恒回不支持反馈（绝不假授权）。
//! - 非字面量补全后补：`op` 玩家名、time 整数、say 贪婪文本候选恒空（范围仍回）。
//! - 签名命令 `chat_command_signed`（SB 8）不解析，走 `play_loop` 默认忽略不断线。

use super::login::write_packet_any;
use super::PlayOptions;
use mc_protocol::packets;
use std::io;
use tokio::io::{AsyncRead, AsyncWrite};

/// say 文本上限（字符；与后台 `/api/say` 的 `SAY_MAX_CHARS` 同口径）。
pub const COMMAND_SAY_MAX_CHARS: usize = 256;

/// 给执行者本人发一条 SystemChat 反馈（只直写本连接，不进 hub、不广播）。
async fn send_feedback<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    text: &str,
) -> io::Result<()> {
    let mut body = Vec::new();
    packets::SystemChat::chat(text.to_string()).encode_body(&mut body);
    write_packet_any(
        stream,
        packets::PLAY_SYSTEM_CHAT_S2C_ID,
        &body,
        opts.threshold,
    )
    .await
}

/// help 正文：声明树每个 literal 一行用法（真相源 `BUILTIN_COMMAND_SPECS`）。
fn help_text() -> String {
    let mut out = String::from("Available commands:");
    for spec in mc_commands::BUILTIN_COMMAND_SPECS {
        out.push_str(&format!(
            "\n{} - {}",
            mc_commands::usage_of(spec.name),
            spec.desc
        ));
    }
    out
}

// --- P124 gamerule：状态住共享 `WorldTimeState` 原子组，本模块只做反馈转发 ---
// 校验/写入唯一入口 = `WorldTimeState::set_gamerule`（后台 POST 共用）；
// 本模块不再持任何进程级 map。有效 store = `opts.drops` 的 redb（生产恒同
// 一份 `shared_store`）；缺失即 legacy 内存模式，反馈注明不落盘。

/// 本连接上下文的有效落盘 store（无 drops / legacy 无 redb 时为 `None`）。
fn gamerule_store(opts: &PlayOptions) -> Option<std::sync::Arc<mc_world::store::WorldStore>> {
    opts.drops.as_ref().and_then(|drops| drops.store_arc())
}

/// 无 store 时的反馈后缀（明示仅内存；格式前缀与旧版逐字保留）。
fn not_persisted_suffix(store_present: bool) -> &'static str {
    if store_present {
        ""
    } else {
        " (not persisted)"
    }
}

/// 执行一条已解码的 `chat_command`（C2S 0x07）。
///
/// 解析失败/未知命令/参数错回失败反馈给执行者本人；写 socket 失败才向上抛
/// （`play_loop` 走统一断线清理，与其它分支同口径）。绝不因命令内容断线。
pub async fn handle_chat_command<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    conn_user: &str,
    command: &str,
) -> io::Result<()> {
    let parsed = match mc_commands::parse_command(command) {
        Ok(p) => p,
        Err(e) => {
            debug_bad_command(opts, command, &e.feedback());
            return send_feedback(stream, opts, &e.feedback()).await;
        }
    };
    match parsed.name.as_str() {
        "help" => send_feedback(stream, opts, &help_text()).await,
        "gamemode" => {
            let raw = &parsed.args[0];
            let Some(mode) = crate::broadcast::GameMode::parse(raw) else {
                return send_feedback(
                    stream,
                    opts,
                    &format!("Unknown gamemode: {raw} (expected survival|creative)"),
                )
                .await;
            };
            match &opts.hub {
                Some(hub) => {
                    if !crate::player_abilities::apply_gamemode(hub, opts.conn_id, mode) {
                        return send_feedback(
                            stream,
                            opts,
                            "Gamemode unavailable (connection not registered)",
                        )
                        .await;
                    }
                }
                None => {
                    // 无 hub 的旧入口退化（与 Join abilities 直补同口径）：直写 0x41
                    // 给本人；无 hub 模式内存可写，生产入口恒有 hub 不走此路。
                    let body = crate::player_abilities::abilities_body(mode);
                    write_packet_any(
                        stream,
                        packets::PLAY_PLAYER_ABILITIES_S2C_ID,
                        &body,
                        opts.threshold,
                    )
                    .await?;
                }
            }
            // 与后台 `/api/gamemode` 的 persist_gamemode 同口径（仅 settings_persist 开时）。
            if opts.settings_persist {
                if let Some(drops) = &opts.drops {
                    let enchant = drops
                        .with_inventory(opts.conn_id, |inv| inv.persisted_tool_enchant())
                        .unwrap_or(0);
                    if drops.set_persisted_settings(
                        opts.conn_id,
                        crate::gamemode_code(mode),
                        enchant,
                    ) {
                        drops.save_inventory(opts.conn_id, conn_user);
                    }
                }
            }
            send_feedback(stream, opts, &format!("Set gamemode to {}", mode.as_str())).await
        }
        "weather" => {
            let raw = &parsed.args[0];
            let Some(weather) = mc_world::world_time::Weather::parse(raw) else {
                return send_feedback(
                    stream,
                    opts,
                    &format!("Unknown weather: {raw} (expected clear|rain|thunder)"),
                )
                .await;
            };
            opts.world_time.set_weather(weather, None);
            // P122：渐变开时与后台同口径只发 Begin/End 首包，等级步由唯一
            // ticker 分步下发；渐变关仍是 P79 三包 snap（本人也在内）。
            let ramp = opts.world_time.weather_ramp_enabled();
            match &opts.hub {
                Some(hub) => {
                    if ramp {
                        crate::broadcast::broadcast_weather_transition(hub, weather);
                    } else {
                        crate::broadcast::broadcast_weather(hub, weather);
                    }
                }
                None => {
                    // 无 hub 时只给本连接直写（旧入口退化口径）：渐变开 1 包、关 3 包。
                    let bodies = if ramp {
                        crate::broadcast::weather_transition_bodies(weather)
                    } else {
                        crate::broadcast::weather_bodies(weather)
                    };
                    for body in bodies {
                        write_packet_any(
                            stream,
                            packets::PLAY_GAME_EVENT_ID,
                            &body,
                            opts.threshold,
                        )
                        .await?;
                    }
                }
            }
            send_feedback(
                stream,
                opts,
                &format!("Set weather to {}", weather.as_str()),
            )
            .await
        }
        "time" => {
            // parse 层已校验 0..=24000 整数；此处只落状态与发包（同 `/api/time`）。
            let tick: i64 = parsed.args[0].parse().unwrap_or(0);
            opts.world_time.set_tick(tick);
            let mut body = Vec::new();
            packets::encode_set_time_body(tick, true, &mut body);
            match &opts.hub {
                Some(hub) => {
                    for conn_id in hub.conn_ids() {
                        hub.unicast(conn_id, packets::PLAY_SET_TIME_ID, body.clone());
                    }
                }
                None => {
                    write_packet_any(stream, packets::PLAY_SET_TIME_ID, &body, opts.threshold)
                        .await?;
                }
            }
            send_feedback(stream, opts, &format!("Set time to {tick}")).await
        }
        "say" => {
            let message = &parsed.args[0];
            if message.chars().count() > COMMAND_SAY_MAX_CHARS {
                return send_feedback(
                    stream,
                    opts,
                    &format!("Message too long (max {COMMAND_SAY_MAX_CHARS} chars)"),
                )
                .await;
            }
            let mut body = Vec::new();
            packets::SystemChat::chat(format!("[Server] {message}")).encode_body(&mut body);
            match &opts.hub {
                Some(hub) => {
                    // 与后台 `/api/say` 同节流门；超频回失败反馈（不刷屏、不断线）。
                    if !hub.try_chat_gate() {
                        return send_feedback(stream, opts, "Too many broadcasts, slow down").await;
                    }
                    hub.broadcast_all(None, packets::PLAY_SYSTEM_CHAT_S2C_ID, &body);
                }
                None => {
                    write_packet_any(
                        stream,
                        packets::PLAY_SYSTEM_CHAT_S2C_ID,
                        &body,
                        opts.threshold,
                    )
                    .await?;
                }
            }
            Ok(())
        }
        "gamerule" => {
            // 非 bool 值已由 parse 层拒绝（InvalidBool 反馈见文件头分发前拦截）；
            // 未知规则名在此按现行口径回 `Unknown gamerule: {rule}`（不新建）。
            let rule = &parsed.args[0];
            let store = gamerule_store(opts);
            let suffix = not_persisted_suffix(store.is_some());
            match parsed.args.get(1) {
                None => match opts.world_time.gamerule(rule) {
                    Some(value) => {
                        send_feedback(stream, opts, &format!("Game rule {rule} is {value}{suffix}"))
                            .await
                    }
                    None => send_feedback(stream, opts, &format!("Unknown gamerule: {rule}")).await,
                },
                Some(raw) => {
                    let value = raw == "true";
                    match opts.world_time.set_gamerule(rule, value, store.as_deref()) {
                        Ok(Some(_)) => {
                            send_feedback(
                                stream,
                                opts,
                                &format!("Game rule {rule} set to {value}{suffix}"),
                            )
                            .await
                        }
                        Ok(None) => {
                            send_feedback(stream, opts, &format!("Unknown gamerule: {rule}")).await
                        }
                        Err(e) => {
                            send_feedback(
                                stream,
                                opts,
                                &format!("Failed to set gamerule {rule}: {e}"),
                            )
                            .await
                        }
                    }
                }
            }
        }
        "op" => {
            // 全仓无 OP 存储：明确不支持，不假授权（残留见模块头）。
            send_feedback(stream, opts, "op is not supported on this server").await
        }
        // parse_command 只会产出声明树内的名字；此分支是防御兜底（仍只回反馈）。
        other => send_feedback(stream, opts, &format!("Unknown command: {other}")).await,
    }
}

/// 回应一条补全请求（C2S `command_suggestion` 0x0F → S2C 同号响应包）。
pub async fn handle_suggestion_request<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    request: &packets::CommandSuggestionRequest,
) -> io::Result<()> {
    let outcome = mc_commands::suggest_command(&request.text);
    let response = packets::CommandSuggestions {
        transaction_id: request.transaction_id,
        start: outcome.start,
        length: outcome.length,
        matches: outcome
            .matches
            .into_iter()
            .map(packets::CommandSuggestionMatch::new)
            .collect(),
    };
    let mut body = Vec::new();
    response.encode_body(&mut body);
    write_packet_any(
        stream,
        packets::PLAY_COMMAND_SUGGESTIONS_S2C_ID,
        &body,
        opts.threshold,
    )
    .await
}

fn debug_bad_command(opts: &PlayOptions, command: &str, feedback: &str) {
    tracing::debug!(
        "play conn_id={} bad chat_command {:?}: {}",
        opts.conn_id,
        command,
        feedback
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// P124：命令子集改走共享 `WorldTimeState` 同一入口——缺省、set/get 往返、
    /// 未知规则不新建、legacy 无 store 仅内存（反馈后缀口径）；状态对象为
    /// 用例本地新建，不再有进程级全局存储污染并行测试。
    #[test]
    fn gamerule_get_set_subset_roundtrips() {
        use mc_world::world_time::WorldTimeState;
        use std::sync::Arc;
        let time = Arc::new(WorldTimeState::default());
        // 缺省值来自 GAMERULE_BOOL_RULES 子集表（4 条真系统，见对齐断言）。
        assert_eq!(time.gamerule("doDaylightCycle"), Some(true));
        assert_eq!(time.gamerule("doWeatherCycle"), Some(true));
        assert_eq!(time.gamerule("mobGriefing"), Some(true));
        assert_eq!(time.gamerule("keepInventory"), Some(false));
        assert_eq!(time.gamerule("noSuchRule_xyz"), None);
        assert_eq!(time.gamerule("doFireTick"), None, "out-of-scope rules must stay unknown");
        // set 后 get 读回新值；未知规则 set 不新建（store=None 即 legacy 内存模式）。
        assert_eq!(time.set_gamerule("keepInventory", true, None).unwrap(), Some(true));
        assert_eq!(time.gamerule("keepInventory"), Some(true));
        assert_eq!(time.set_gamerule("keepInventory", false, None).unwrap(), Some(false));
        assert_eq!(time.set_gamerule("noSuchRule_xyz", true, None).unwrap(), None);
        assert_eq!(time.gamerule("noSuchRule_xyz"), None);
        // legacy 后缀口径：有 store 空串、无 store 明示 (not persisted)。
        assert_eq!(not_persisted_suffix(false), " (not persisted)");
        assert_eq!(not_persisted_suffix(true), "");
        // 一份状态的改动不串到另一份新建状态（无全局 map 回归）。
        let other = WorldTimeState::default();
        assert_eq!(other.gamerule("keepInventory"), Some(false));
    }

    /// P124：声明层子集表（`mc-commands`）与玩法层规则表（`mc-world`）必须
    /// 同名、同缺省、同条数——防两处漂移后补全候选与执行口径分叉。
    #[test]
    fn gamerule_declared_table_matches_world_rules() {
        assert_eq!(
            mc_commands::GAMERULE_BOOL_RULES,
            mc_world::gamerules::GAMERULE_RULES,
            "declared gamerule table must match the P124 world rules exactly"
        );
        assert_eq!(mc_commands::GAMERULE_BOOL_RULES.len(), 4);
    }

    #[test]
    fn help_text_lists_every_declared_command() {
        let text = help_text();
        for spec in mc_commands::BUILTIN_COMMAND_SPECS {
            assert!(
                text.contains(&format!("/{}", spec.name)),
                "help missing /{}",
                spec.name
            );
        }
        assert!(text.contains("/gamerule <rule> [value]"));
    }
}
