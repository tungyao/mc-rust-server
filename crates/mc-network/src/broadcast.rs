//! broadcast: per-player 写通道 hub（P21 多人同服可见），只兼容 26.3/777。
//!
//! 设计（HANDOFF §5.1 的 per-player 写通道方向）：socket 仍在 net 线程、每个
//! `play_loop` 独占自己的 `TcpStream`、ECS 依然不写 socket。新增一个全服共享的
//! `BroadcastHub`（`conn_id → 发送端 + 位置/视距快照`）：
//!
//! - A 的权威判定线程（仍是 A 自己的 `play_loop`）把 `BlockUpdate` / 掉落
//!   `Spawn`+`Data` / `Remove` / `TakeItem` 按原始包体投递给**视距内其它连接**的
//!   队列；各连接的 `play_loop` 在 tick 间隙排空自己队列写入自己 socket。
//! - `Ack` 只回操作者本人，绝不广播（客户端序列预测是 per-connection 的）。
//! - 视距用**接收方**的 `last_pos` + `radius`（切比雪夫，含 `ChunkView` 同口径）；
//!   跨区块移动后 `update_pos` 即时更新，广播集自然跟随，无需等节流 flush。
//! - 锁粒度：单把 `RwLock<HashMap>` 只做注册/注销/位置更新与接收集快照；
//!   广播先在读锁内拷贝目标发送端，丢锁后再 `try_send`（无界队列，永不阻塞
//!   判定线程）；发送失败（对端已走）只跳过，真正的清理在 `enter_play_with_options`
//!   退出路径与 `Disconnect` 唯一删除点汇合（`unregister`），不留幽灵通道。
//!
//! 不同步（MVP 外，留 TODO）：挖掘动画 `Set Block Destroy Stage 0x05`（P43 仍未做）。
//!
//! P84 收尾：START(0)→stage 0 点亮 / ABORT(2)・STOP(3)→255 取消 / 换目标旧格
//! 255 / 断线 255，全部经 `BroadcastHub::broadcast` 扇给视距内其它连接
//! （`Ack` 仍只回操作者本人）；每连接记住一个进行中目标（见 `dig_targets`）。
//! 无计时模型，不按方块硬度推进 1..9（映射函数见
//! `mc_protocol::packets::destroy_stage_for_progress`，起点 0.0→0 先行 pin 住）。
//!
//! P43 玩家实体互见：每个注册连接可额外登记一个“对外玩家实体”（`entity_id` 为
//! 独立分配的高位唯一 id，自己客户端仍是 LoginPlay 的 1）。hub 同时保存
//! `conn_id → 玩家实体快照` 与 `viewer_conn_id → 已 Spawn 给该视者的玩家 id 集`，
//! `player_visibility` 模块据此做 Spawn / 位置 / Remove 的视距同步；开关由
//! `PlayOptions::player_visibility` 控制，旧入口默认关闭（旧包流逐字节不变）。
//!
//! 本文件为目录模块门面（P90 纯拆分，零行为变更）：类型见 `types`，
//! 注册表见 `hub`，在场状态见 `presence`，扇出/节流见 `fanout`，事件见 `events`。

mod events;
mod fanout;
mod hub;
mod presence;
#[cfg(test)]
mod tests;
mod types;

pub use events::{announce_join, announce_quit, broadcast_player_chat, broadcast_weather, broadcast_weather_levels, broadcast_weather_transition, player_chat_text_valid, weather_bodies, weather_bodies_at, weather_level_bodies, weather_transition_bodies};
pub(crate) use events::{chunk_in_view, chunk_of_pos};
pub use hub::BroadcastHub;
pub use types::{
    ChatLogEntry, GameMode, OnlineEntry, PlayerEntityState, QueuedPacket, ADMIN_KICK_PACKET_ID,
    DEFAULT_BROADCAST_MAX_QUEUE, DEFAULT_CHAT_LOG_CAPACITY, DEFAULT_CHAT_MIN_INTERVAL_MS,
};
