//! broadcast 事件层：进退服公告/天气扇出自由函数与视距判定辅助（P25/P51/P78/P79）。

use mc_core::ChunkPos;

use super::hub::BroadcastHub;

/// unix 毫秒（P78 聊天节流门时钟；回拨时 saturating，不误杀）。
pub(super) fn unix_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// P78 进服公告：`"<name> joined the game"` SystemChat 全服扇出（本人不收）。
/// 调用方保证 Join 序列已完成（不插 Join 包序）；开关由 `PlayOptions.chat_broadcast` 控制。
pub fn announce_join(hub: &BroadcastHub, conn_id: u64, username: &str) {
    let mut body = Vec::new();
    mc_protocol::packets::SystemChat::join(username).encode_body(&mut body);
    hub.broadcast_all(Some(conn_id), mc_protocol::packets::PLAY_SYSTEM_CHAT_S2C_ID, &body);
}

/// P79 天气 GameEvent 扇出（`0x27`，u8 reason + f32 BE；Pumpkin 源码确认）。
///
/// 天气是全局状态，不按视距过滤（与 `broadcast_all` 同口径，全服在线都收）。
/// 包序列固定 3 包（level 二值，不做渐变）：
/// - `Clear` → `[EndRaining(2, 0.0), RainLevel(7, 0.0), ThunderLevel(8, 0.0)]`；
/// - `Rain` → `[BeginRaining(1, 0.0), RainLevel(7, 1.0), ThunderLevel(8, 0.0)]`；
/// - `Thunder` → `[BeginRaining(1, 0.0), RainLevel(7, 1.0), ThunderLevel(8, 1.0)]`。
pub fn weather_bodies(weather: mc_world::world_time::Weather) -> Vec<Vec<u8>> {
    let (rain, thunder) = weather.level_targets();
    weather_bodies_at(weather, rain, thunder)
}

/// P122：指定等级的 3 包天气序列（Begin/End 按目标天气，等级按给定值）。
/// Join 中途加入场景用：目标天气的 Begin/End + 当前（渐变中途）等级，
/// 后续步进由 ticker 继续同一序列，不跳终态。
pub fn weather_bodies_at(
    weather: mc_world::world_time::Weather,
    rain_level: f32,
    thunder_level: f32,
) -> Vec<Vec<u8>> {
    use mc_world::world_time::Weather as W;
    let begin = match weather {
        W::Clear => mc_protocol::packets::GameEvent::end_raining(),
        W::Rain | W::Thunder => mc_protocol::packets::GameEvent::begin_raining(),
    };
    let events = [
        begin,
        mc_protocol::packets::GameEvent::rain_level(rain_level),
        mc_protocol::packets::GameEvent::thunder_level(thunder_level),
    ];
    events.iter().map(|e| {
        let mut body = Vec::new();
        e.encode_body(&mut body);
        body
    }).collect()
}

/// P122：渐变切换首包——只有 Begin/End（reason 1/2），等级随后由
/// [`broadcast_weather_levels`] 分步下发（共 10 步）。与 P79 三包序的关系：
/// 渐变期序列演进为 `Begin/End` → 逐级变化的等级包 → 末步即终态等级，
/// 不再额外补发三包终态（见 `world_time` 模块渐变口径）。
pub fn weather_transition_bodies(weather: mc_world::world_time::Weather) -> Vec<Vec<u8>> {
    use mc_world::world_time::Weather as W;
    let event = match weather {
        W::Clear => mc_protocol::packets::GameEvent::end_raining(),
        W::Rain | W::Thunder => mc_protocol::packets::GameEvent::begin_raining(),
    };
    let mut body = Vec::new();
    event.encode_body(&mut body);
    vec![body]
}

/// P122：一步等级包（`Some` 一侧才发，顺序雨后雷，与 P79 三包序同位）。
pub fn weather_level_bodies(rain_level: Option<f32>, thunder_level: Option<f32>) -> Vec<Vec<u8>> {
    let mut events = Vec::new();
    if let Some(level) = rain_level {
        events.push(mc_protocol::packets::GameEvent::rain_level(level));
    }
    if let Some(level) = thunder_level {
        events.push(mc_protocol::packets::GameEvent::thunder_level(level));
    }
    events.iter().map(|e| {
        let mut body = Vec::new();
        e.encode_body(&mut body);
        body
    }).collect()
}

fn broadcast_game_event_bodies(hub: &BroadcastHub, bodies: &[Vec<u8>]) -> Vec<u64> {
    if bodies.is_empty() {
        return Vec::new();
    }
    let mut delivered: Vec<u64> = hub
        .conn_ids()
        .into_iter()
        .filter(|id| {
            bodies.iter().all(|b| {
                hub.unicast(*id, mc_protocol::packets::PLAY_GAME_EVENT_ID, b.clone())
            })
        })
        .collect();
    delivered.sort_unstable();
    delivered
}

/// P79：把 `weather` 对应的 3 个 GameEvent 发给全服所有在线连接。
/// 返回成功排队（3 包全部 `try_send` 成功）的 conn_id 列表（已排序；
/// 调用方如 `/api/weather` 记 `delivered`，与 `/api/time` 同形）。
/// 对端已走只跳过（`unicast` 失败返回 false），绝不阻塞判定线程。
pub fn broadcast_weather(hub: &BroadcastHub, weather: mc_world::world_time::Weather) -> Vec<u64> {
    broadcast_game_event_bodies(hub, &weather_bodies(weather))
}

/// P122：渐变切换首包全服扇出（仅 Begin/End 1 包），等级步进随后由
/// [`broadcast_weather_levels`] 承担；返回值同 [`broadcast_weather`]。
pub fn broadcast_weather_transition(hub: &BroadcastHub, weather: mc_world::world_time::Weather) -> Vec<u64> {
    broadcast_game_event_bodies(hub, &weather_transition_bodies(weather))
}

/// P122：一步等级全服扇出（只发 `Some` 侧；双 `None` 不发包、返回空）。
pub fn broadcast_weather_levels(hub: &BroadcastHub, rain_level: Option<f32>, thunder_level: Option<f32>) -> Vec<u64> {
    broadcast_game_event_bodies(hub, &weather_level_bodies(rain_level, thunder_level))
}

/// P97 玩家聊天文本校验（与 Pumpkin `validate_chat_message` 的非安全
/// 检查同口径）：非空（去空白后）、≤256 字符、无 `§`/控制字符/DEL；
/// 以 `/` 开头的是命令通道（`chat_command`），不是普通聊天，直接拒。
pub fn player_chat_text_valid(text: &str) -> bool {
    !text.trim().is_empty()
        && text.chars().count() <= 256
        && !text.starts_with('/')
        && !text.chars().any(|c| c == '§' || c < ' ' || c == '\x7f')
}

/// P97 玩家聊天广播（路径 B，SystemChat 回退）：C2S `chat` 文本以
/// `"<名字> 文本"` 的 SystemChat 全服扇出（含发送者本人，与 vanilla
/// 「含发送者」口径一致），并记聊天日志。调用方已做文本校验与节流。
/// 不走真 PlayerChat 的原因见 `play_player_chat.rs` 文件头（离线无
/// session 密钥/签名链，且每接收者 GlobalIndex 无法在此环境真机验证）。
pub fn broadcast_player_chat(hub: &BroadcastHub, username: &str, text: &str) {
    let mut body = Vec::new();
    mc_protocol::packets::SystemChat::chat(format!("<{username}> {text}")).encode_body(&mut body);
    hub.broadcast_all(None, mc_protocol::packets::PLAY_SYSTEM_CHAT_S2C_ID, &body);
    hub.record_chat_log(username, text, "player");
}

/// P78 退服公告：`"<name> left the game"` SystemChat 全服扇出（逝者不收）。
/// 调用方在 `hub.unregister` 之前调（退出路径唯一清理点，见 `enter_play_with_options`）。
pub fn announce_quit(hub: &BroadcastHub, conn_id: u64, username: &str) {
    let mut body = Vec::new();
    mc_protocol::packets::SystemChat::quit(username).encode_body(&mut body);
    hub.broadcast_all(Some(conn_id), mc_protocol::packets::PLAY_SYSTEM_CHAT_S2C_ID, &body);
}

/// 玩家实体的视距区块判定与方块/掉落同口径（供 player_visibility 复用）。
pub(crate) fn chunk_of_pos(pos: (f64, f64, f64)) -> ChunkPos {
    // 与 `ChunkView::chunk_of_block` 同口径（floor + div_euclid），非有限坐标钳制。
    let bx = pos.0.floor().clamp(-30_000_000.0, 30_000_000.0) as i32;
    let bz = pos.2.floor().clamp(-30_000_000.0, 30_000_000.0) as i32;
    ChunkPos(bx.div_euclid(16), bz.div_euclid(16))
}

pub(crate) fn chunk_in_view(center: ChunkPos, radius: i32, chunk: ChunkPos) -> bool {
    (chunk.0 - center.0).abs() <= radius && (chunk.1 - center.1).abs() <= radius
}
