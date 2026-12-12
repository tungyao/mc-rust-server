//! login_route: Login离线流程 Start→[SetCompression]→Success→Ack→Config(Finish→Ack)→enter_play(真下发)
//! Play 期：KeepAlive + C2S 移动包；移动包经 crossbeam channel 投递 ECS（PlayEvent），
//! 同时 net 线程自身按玩家跨区块动态补发有效视距区块并卸载越界区块。
//! 视距来自 `ServerConfig.view_distance`（`clamp_view_radius` 限制 2..=10），
//! 区块包体优先走共享 `ChunkCache`；连接结束在所有退出路径恰好投递一次 Disconnect。
use tokio::io::{AsyncRead, AsyncWrite};
pub mod anvil; // P127：铁砧窗口 10（menu=8，合并 + 材料修理，带组件）
pub mod block_edit;
pub mod bow; // P128：玩家持普通弓拉弓/松开发射（UseItem 登记 + RELEASE 结算）
pub mod chest;
pub mod command_exec;
pub mod creative_slot; // P104：0x39 → 9 格创造栏 + S2C 单槽同步
pub mod brewing;
pub mod craft9;
pub mod crops;
pub mod drop_sync;
pub mod enchanting; // P106：附魔台窗口 13（2 输入 + 结果，带组件）
pub mod furnace;
pub mod login;
pub mod merchant; // P108：村民交易窗口 9（右键开窗 + select_trade 结算）
pub mod potion_drink;
pub mod smithing;
pub mod stone;
pub mod survival_sync;
pub mod tool_durability_sync; // P105：耐久扣减/单槽同步/START 时间戳
pub mod view_sync;
pub mod place_recipe;

pub use self::block_edit::{
    decide_bonemeal, decide_dig, decide_dig_with_tool, decide_place, decide_plant, decide_till,
    BlockChange, BlockEditOutcome, BonemealAction,
};
pub use self::login::{
    config_finish, enter_play, enter_play_with_events, enter_play_with_options, handle_login,
    handle_login_configured, handle_login_with_options, handle_login_with_threshold,
    notify_login_success, PlayOptions,
};

use self::block_edit::{apply_block_outcome, eye_of};
use self::drop_sync::{
    handle_throw_action, send_ack_only, send_experience, send_full_inventory, send_held_slot,
    spawn_drops, spawn_thrown_items_with_components, tick_drops,
};
use self::login::{emit_play_event, read_packet_any, send_chunk_batch, user_tag, write_packet_any};
use self::survival_sync::{apply_fall_and_sync, build_respawn_body, send_set_health};
use self::view_sync::{maybe_flush_view, queue_view_move, PendingViewMove};
use crate::broadcast::{QueuedPacket, ADMIN_KICK_PACKET_ID};
use crate::chunk_cache::ChunkCache;
use crate::chunk_view::ChunkView;
use crate::play_events::PlayEvent;
use mc_protocol::packets;
use mc_world::{MutableWorld, WorldGen};
use std::io;
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tracing::{debug, info, warn};

/// P53 A2：单次移动包的水平位移超过 0.25 格才记为疾跑（步行约 0.216/50ms，
/// 疾跑约 0.28/50ms）；协议本身无 sprint 位，这里只做保守推断，不猜新字节。
const SPRINT_MOVE_THRESHOLD_SQ: f64 = 0.25 * 0.25;

/// P21：排空本连接的广播队列（其它玩家投递的 BlockUpdate/Spawn/Data/Remove/TakeItem），
///
/// 在 tick 间隙写入自己的 socket；队列为空直接返回，写失败则断开并走统一清理路径。
async fn drain_outbox<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    outbox: &Option<crossbeam_channel::Receiver<QueuedPacket>>,
) -> io::Result<()> {
    // P54 A3：限流开启时先排合并队列（视距 flush 在调用方已先于此完成）；
    // 关闭时 `drain_throttled` 返回空，包流逐字节不变。Ack 走本人 socket 直写，
    // 从不进 hub/合并队列（P52 红线）。
    if let (Some(hub), true) = (&opts.hub, outbox.is_some()) {
        for pkt in hub.drain_throttled(opts.conn_id) {
            if pkt.id == ADMIN_KICK_PACKET_ID {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "kicked by admin",
                ));
            }
            write_packet_any(stream, pkt.id, &pkt.body, opts.threshold).await?;
        }
    }
    let Some(rx) = outbox else { return Ok(()) };
    while let Ok(pkt) = rx.try_recv() {
        // P25 踢人信号：不是真实包，直接把错误抛给 `play_loop` 走统一清理
        // （`unload`/`unregister`/`Disconnect`），客户端看到 TCP 关闭即回大厅。
        if pkt.id == ADMIN_KICK_PACKET_ID {
            debug!("play conn_id={} kicked by admin, closing", opts.conn_id);
            return Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "kicked by admin",
            ));
        }
        write_packet_any(stream, pkt.id, &pkt.body, opts.threshold).await?;
    }
    Ok(())
}

/// P55 B6：开启工作台 GUI（写死常开，基本功能）。按 `Open Screen 0x3c` → `Content 0x12`
/// 顺序写给自己连接；菜单恒为 12（`CRAFTING_MENU_TYPE_ID`，真机已校准）。
/// 仅在 use_item_on 判定路径调用，Join/ChunkData/Ack 契约完全不受影响。
async fn open_workbench_gui_for<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    ds: &crate::drop_state::DropState,
    x: i32,
    y: i32,
    z: i32,
) -> io::Result<bool> {
    let Some(packets_to_send) = craft9::open_workbench_gui(
        ds,
        opts.conn_id,
        x,
        y,
        z,
        mc_protocol::packets::CRAFTING_MENU_TYPE_ID,
    ) else {
        return Ok(false);
    };
    for pkt in packets_to_send {
        write_packet_any(stream, pkt.id, &pkt.body, opts.threshold).await?;
    }
    Ok(true)
}

/// P67：右键切石机方块 -> 打开窗口 2（menu=24），与工作台同序 0x3c + 0x12。
async fn open_stone_gui_for<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    ds: &crate::drop_state::DropState,
    x: i32,
    y: i32,
    z: i32,
) -> io::Result<bool> {
    let Some(packets_to_send) = stone::open_stone_gui(
        ds,
        opts.conn_id,
        x,
        y,
        z,
        mc_protocol::packets::STONECUTTER_MENU_TYPE_ID,
    ) else {
        return Ok(false);
    };
    for pkt in packets_to_send {
        write_packet_any(stream, pkt.id, &pkt.body, opts.threshold).await?;
    }
    Ok(true)
}

/// P68：右键炉子/高炉/烟熏炉 -> 打开窗口 3/4/5（menu=14/10/22），同序 0x3c + 0x12。
async fn open_furnace_gui_for<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    ds: &crate::drop_state::DropState,
    x: i32,
    y: i32,
    z: i32,
    kind: mc_world::furnace::FurnaceKind,
) -> io::Result<bool> {
    let Some(packets_to_send) = furnace::open_furnace_gui(ds, opts.conn_id, x, y, z, kind) else {
        return Ok(false);
    };
    for pkt in packets_to_send {
        write_packet_any(stream, pkt.id, &pkt.body, opts.threshold).await?;
    }
    Ok(true)
}

/// P96/P115：右键箱子（chest 家族） -> 打开窗口 6。P115 起按世界布局判定
/// 单/双格：普通箱成对时 menu=generic_9x6(5) 开 54 槽（陷阱/铜箱仍单格
/// menu=generic_9x3(2)）；包序 0x06（每半身一包）→ 0x3c → 0x12（见 chest 头注）。
/// 开关 `opts.chest_container` 关闭时完全不发（回退现状只 Ack）。
async fn open_chest_gui_for<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    ds: &crate::drop_state::DropState,
    world: &mc_world::MutableWorld,
    x: i32,
    y: i32,
    z: i32,
) -> io::Result<bool> {
    let block_id = world.get(x, y, z);
    let (layout, menu_id) = match mc_world::drops::chest_layout_at(
        |p| world.get(p.0, p.1, p.2),
        (x, y, z),
        block_id,
    ) {
        Some(l @ mc_world::drops::ChestLayout::Double { .. }) => {
            (l, mc_protocol::packets::GENERIC_9X6_MENU_TYPE_ID)
        }
        Some(l) => (l, mc_protocol::packets::GENERIC_9X3_MENU_TYPE_ID),
        // 陷阱/铜箱不在普通箱配对口径内：按单格开（is_chest_block 已保证是箱家族）。
        None => (
            mc_world::drops::ChestLayout::Single((x, y, z)),
            mc_protocol::packets::GENERIC_9X3_MENU_TYPE_ID,
        ),
    };
    // 0x06 的 BlockEntityType：陷阱箱为 2，普通/铜箱（及双格普通箱）为 1。
    let be_type_id = if block_id == mc_world::drops::TRAPPED_CHEST_BLOCK_ID {
        mc_protocol::packets::TRAPPED_CHEST_BLOCK_ENTITY_TYPE_ID
    } else {
        mc_protocol::packets::CHEST_BLOCK_ENTITY_TYPE_ID
    };
    let Some(packets_to_send) =
        chest::open_chest_gui(ds, opts.conn_id, layout, menu_id, be_type_id)
    else {
        return Ok(false);
    };
    for pkt in packets_to_send {
        write_packet_any(stream, pkt.id, &pkt.body, opts.threshold).await?;
    }
    Ok(true)
}

/// P126：右键末影箱 -> 打开窗口 6（menu=generic_9x3=2、标题 "Ender Chest"，
/// 内容 per-player）。包序 0x06（type=3）→ 0x3c → 0x12（63 槽）。禁止走
/// `open_chest_gui_for` 的双格布局判定：相邻末影箱永不合并。
async fn open_ender_chest_gui_for<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    ds: &crate::drop_state::DropState,
    x: i32,
    y: i32,
    z: i32,
) -> io::Result<bool> {
    let Some(packets_to_send) = chest::open_ender_chest_gui(ds, opts.conn_id, (x, y, z)) else {
        return Ok(false);
    };
    for pkt in packets_to_send {
        write_packet_any(stream, pkt.id, &pkt.body, opts.threshold).await?;
    }
    Ok(true)
}

/// P69：右键锻造台 -> 打开窗口 8（menu=21），同序 0x3c + 0x12。
async fn open_smithing_gui_for<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    ds: &crate::drop_state::DropState,
    x: i32,
    y: i32,
    z: i32,
) -> io::Result<bool> {
    let Some(packets_to_send) = smithing::open_smithing_gui(
        ds,
        opts.conn_id,
        x,
        y,
        z,
        mc_protocol::packets::SMITHING_MENU_TYPE_ID,
    ) else {
        return Ok(false);
    };
    for pkt in packets_to_send {
        write_packet_any(stream, pkt.id, &pkt.body, opts.threshold).await?;
    }
    Ok(true)
}

/// P106：右键附魔台方块 -> 打开窗口 13（menu=13），同序 0x3c + 0x12。
/// 开关 `opts.enchant_table` 关闭时完全不发（回退现状只 Ack）。
/// P113：`power` 由调用点按世界现算的书架 power 传入会话。
async fn open_enchant_gui_for<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    ds: &crate::drop_state::DropState,
    x: i32,
    y: i32,
    z: i32,
    power: i32,
) -> io::Result<bool> {
    let Some(packets_to_send) = enchanting::open_enchant_gui_with_power(
        ds,
        opts.conn_id,
        x,
        y,
        z,
        mc_protocol::packets::ENCHANTMENT_MENU_TYPE_ID,
        Some(power),
    ) else {
        return Ok(false);
    };
    for pkt in packets_to_send {
        write_packet_any(stream, pkt.id, &pkt.body, opts.threshold).await?;
    }
    Ok(true)
}

/// P127：右键铁砧方块 -> 打开窗口 10（menu=8），同序 0x3c + 0x12。
/// 开关 `opts.anvil_repair` 关闭时完全不发（回退现状只 Ack）。
async fn open_anvil_gui_for<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    ds: &crate::drop_state::DropState,
    x: i32,
    y: i32,
    z: i32,
) -> io::Result<bool> {
    let Some(packets_to_send) = anvil::open_anvil_gui(
        ds,
        opts.conn_id,
        x,
        y,
        z,
        mc_protocol::packets::ANVIL_MENU_TYPE_ID,
    ) else {
        return Ok(false);
    };
    for pkt in packets_to_send {
        write_packet_any(stream, pkt.id, &pkt.body, opts.threshold).await?;
    }
    Ok(true)
}

/// P118：发附魔窗 ContainerData 差分（0x13，只发变化属性；无会话/无变化零包）。
/// 调用点在内容全量（0x12）之后、经验同步（0x69）之前，与开窗全量同形态。
/// 开关 `opts.enchant_table` 关时调用方不进入附魔路径，零包不变。
async fn write_enchant_data_diff<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    ds: &crate::drop_state::DropState,
) -> io::Result<()> {
    for pkt in enchanting::build_enchant_data_packets(ds, opts.conn_id, false) {
        write_packet_any(stream, pkt.id, &pkt.body, opts.threshold).await?;
    }
    Ok(())
}

/// P69：右键酿造台 -> 打开窗口 7（menu=11），同序 0x3c + 0x12。
async fn open_brewing_gui_for<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    ds: &crate::drop_state::DropState,
    x: i32,
    y: i32,
    z: i32,
) -> io::Result<bool> {
    let Some(packets_to_send) = brewing::open_brewing_gui(
        ds,
        opts.conn_id,
        x,
        y,
        z,
        mc_protocol::packets::BREWING_STAND_MENU_TYPE_ID,
    ) else {
        return Ok(false);
    };
    for pkt in packets_to_send {
        write_packet_any(stream, pkt.id, &pkt.body, opts.threshold).await?;
    }
    Ok(true)
}
/// P70：营火状态脉冲——放/取成功后给视距内全体重发营火 BlockUpdate。
/// 营火无 GUI，这是其它观看者能收到的唯一可见脉冲（状态一致性靠共享格保证）。
fn broadcast_campfire_pulse(
    opts: &PlayOptions,
    world: &mc_world::MutableWorld,
    x: i32,
    y: i32,
    z: i32,
) {
    let Some(hub) = &opts.hub else { return };
    let mut body = Vec::new();
    packets::BlockUpdate {
        x,
        y,
        z,
        block_id: world.get(x, y, z) as i32,
    }
    .encode_body(&mut body);
    hub.broadcast(
        u64::MAX,
        mc_world::chunk_of_block(x, z),
        packets::PLAY_BLOCK_UPDATE_S2C_ID,
        &body,
    );
}

/// P68：右键营火 -> 放料/取餐（无 GUI）；成功后发窗口 0 全量（+ 取餐经验 0x69）。
async fn interact_campfire_for<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    ds: &crate::drop_state::DropState,
    x: i32,
    y: i32,
    z: i32,
    conn_user: &str,
) -> io::Result<bool> {
    // P70：脉冲需要世界读口径；调用方保证 world 存在（营火分支本就在 world 门内）。
    let pulse = |opts: &PlayOptions| {
        if let Some(world) = opts.mutable_world.as_deref() {
            broadcast_campfire_pulse(opts, world, x, y, z);
        }
    };
    match furnace::interact_campfire(ds, opts.conn_id, x, y, z) {
        furnace::CampAction::None => Ok(false),
        furnace::CampAction::Placed => {
            send_full_inventory(stream, opts, ds).await?;
            ds.save_inventory(opts.conn_id, conn_user);
            pulse(opts);
            Ok(true)
        }
        furnace::CampAction::Took { xp } => {
            send_full_inventory(stream, opts, ds).await?;
            if xp > 0 {
                send_experience(stream, opts, ds).await?;
            }
            ds.save_inventory(opts.conn_id, conn_user);
            pulse(opts);
            Ok(true)
        }
        // P70 空取：显式刷新（竞态失败者的回滚），消费本次交互不再落通用路径。
        furnace::CampAction::Empty => {
            send_full_inventory(stream, opts, ds).await?;
            Ok(true)
        }
    }
}

/// P47：把挖掘进度发给视距内其它连接（本人由客户端本地动画驱动，Ack 只回本人）。
/// 包 ID 与布局见 `mc_protocol::packets::BlockDestruction`（wiki 26.3 口径，查生成表）。
fn queue_destroy_stage(opts: &PlayOptions, x: i32, y: i32, z: i32, stage: u8) {
    // 默认关闭：旧 e2e 的包流逐字节不变；生产入口显式开启。
    if !opts.destroy_stage {
        return;
    }
    let Some(hub) = &opts.hub else { return };
    let entity_id = hub
        .player_state(opts.conn_id)
        .map(|s| s.entity_id)
        .unwrap_or(crate::drop_state::PLAYER_ENTITY_ID);
    let mut body = Vec::new();
    packets::BlockDestruction {
        entity_id,
        x,
        y,
        z,
        stage,
    }
    .encode_body(&mut body);
    hub.broadcast(
        opts.conn_id,
        mc_world::chunk_of_block(x, z),
        packets::PLAY_BLOCK_DESTRUCTION_S2C_ID,
        &body,
    );
}

/// P84：在视距内其它连接上点亮本连接的挖掘裂纹（stage 0，经进度映射
/// `destroy_stage_for_progress(0.0)`），并记住新目标；换目标时先给旧格
/// 发 255 取消（entity 相同，客户端只清自己的 overlay）。只在生存调用
/// （创造即时破坏不发动画）；开关关/无 hub 时无操作。
fn start_dig_overlay(opts: &PlayOptions, x: i32, y: i32, z: i32) {
    if !opts.destroy_stage {
        return;
    }
    let Some(hub) = &opts.hub else { return };
    if hub.dig_target(opts.conn_id) != Some((x, y, z)) {
        if let Some((ox, oy, oz)) = hub.take_dig_target(opts.conn_id) {
            queue_destroy_stage(opts, ox, oy, oz, packets::DESTROY_STAGE_CANCEL);
        }
        hub.set_dig_target(opts.conn_id, x, y, z);
    }
    queue_destroy_stage(opts, x, y, z, packets::destroy_stage_for_progress(0.0));
}

/// P84：ABORT 松开 / STOP 完成时的取消：先清记住的旧目标（不同格也发 255，
/// 换目标/乱序不留残影），再给本格发 255。entity 相同，只清自己的 overlay。
fn cancel_dig_overlay_at(opts: &PlayOptions, x: i32, y: i32, z: i32) {
    if !opts.destroy_stage {
        return;
    }
    let Some(hub) = &opts.hub else { return };
    if let Some((ox, oy, oz)) = hub.take_dig_target(opts.conn_id) {
        if (ox, oy, oz) != (x, y, z) {
            queue_destroy_stage(opts, ox, oy, oz, packets::DESTROY_STAGE_CANCEL);
        }
    }
    queue_destroy_stage(opts, x, y, z, packets::DESTROY_STAGE_CANCEL);
}

/// P84：清掉记住的目标并给它发 255（非法 START/换目标旧格用；无目标时无操作）。
fn cancel_dig_overlay(opts: &PlayOptions) {
    if !opts.destroy_stage {
        return;
    }
    let Some(hub) = &opts.hub else { return };
    if let Some((x, y, z)) = hub.take_dig_target(opts.conn_id) {
        queue_destroy_stage(opts, x, y, z, packets::DESTROY_STAGE_CANCEL);
    }
}

/// P84：CHANGE 只刷新已记住的同目标 overlay（stage 0 重发保活；无记忆目标
/// 时忽略，不制造残影）。本 socket 不 ack，包流逐字节不变。
fn refresh_dig_overlay(opts: &PlayOptions, x: i32, y: i32, z: i32) {
    if !opts.destroy_stage {
        return;
    }
    let Some(hub) = &opts.hub else { return };
    if hub.dig_target(opts.conn_id) == Some((x, y, z)) {
        queue_destroy_stage(opts, x, y, z, packets::destroy_stage_for_progress(0.0));
    }
}

/// P60 drag paint on player window 0 (phase + 4*mode, jar-verified;
/// landing goes through `PlayerInventory::apply_drag_end`).
fn handle_drag_w0(
    ds: &crate::drop_state::DropState,
    conn_id: u64,
    click: &packets::ContainerClick,
) {
    let header = click.button % 4; // 0 start / 1 add / 2 end
    let mode = click.button / 4; // 0 left / 1 right / 2 middle
    match header {
        0 => {
            if mode == 2 {
                return; // middle-drag is creative-only; survival ignores it.
            }
            let has_cursor = ds
                .with_inventory(conn_id, |inv| inv.cursor().is_some())
                .unwrap_or(false);
            if !has_cursor {
                return;
            }
            ds.drag_begin(conn_id, packets::PLAYER_INVENTORY_WINDOW_ID, mode == 0);
        }
        1 => {
            if mode == 2 || !ds.drag_add(conn_id, packets::PLAYER_INVENTORY_WINDOW_ID, click.slot) {
                ds.drag_clear(conn_id);
            }
        }
        2 => {
            let Some(state) = ds.drag_take(conn_id) else {
                return;
            };
            if state.window != packets::PLAYER_INVENTORY_WINDOW_ID {
                return;
            }
            // P77/P100：拖拽带组分（光标 holder+通用组件随落子保留，不同表槽跳过）。
            ds.with_inventory(conn_id, |inv| {
                let mut cursor = inv.cursor_with_components();
                if inv.apply_drag_end_with_components(&mut cursor, state.left, &state.slots) {
                    inv.set_cursor_with_components(cursor);
                }
            });
        }
        _ => {}
    }
}

async fn play_loop<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    addr: SocketAddr,
    profile: &mc_core::PlayerProfile,
    opts: &PlayOptions,
    mut seq: i64,
    mut view: ChunkView,
    world: &WorldGen,
    cache: Option<&ChunkCache>,
    mutable: Option<&MutableWorld>,
    outbox: Option<crossbeam_channel::Receiver<QueuedPacket>>,
) -> io::Result<()> {
    let threshold = opts.threshold;
    // net 线程的 last_seen 只认 KeepAlive 回显（移动包不刷新，避免客户端只发移动不回心跳）；
    // ECS 侧的 PlayerKeepAlive.last_seen 另由 movement_ingest_system 按移动包刷新，用于离线清理。
    let mut last_seen = Instant::now();
    // P17 方块判定用的玩家位置（C2S 移动包直接更新；初始为出生点）。
    // 与 ECS Position 同源（同一批移动包），net 线程先看到，判定距离用它足够。
    let spawn = world.spawn_pos();
    let mut last_pos = (spawn.0 as f64 + 0.5, spawn.1 as f64, spawn.2 as f64 + 0.5);
    // P28 朝向跟踪：C2S 旋转包（0x1F PosRot / 0x20 Rot）的 yaw/pitch。
    // Pos（0x1E）/ Flags（0x21）不带旋转，保持上次朝向；初始 (0, 0) = 平视 +Z。
    // 只服务本连接自己的 Q 扔（`spawn_thrown_items` 生成点/初速），多人广播不需要
    // 对端朝向，故 `BroadcastHub` 不加字段（LK/快照语义只覆盖 pos/radius）。
    let mut last_look: (f32, f32) = (0.0, 0.0);
    // P40 坠落判定：记录离地后的最高 y，落地 on_ground 时按 (peak - y - 3) 扣血。
    // 只用移动包自带的 flags，不新增协议包、不在连接侧推进任何 tick。
    let mut fall_peak_y: f64 = last_pos.1;
    let mut was_on_ground: bool = true;
    // 客户端在 Play 里每 tick 都发 0x0D，read_packet 不会超时；必须按时间主动发 KeepAlive，
    // 否则客户端 30s 收不到 0x2D 会 “连接超时” 断开（2026-11-23 真机实测）。
    let mut last_keepalive = Instant::now();
    let conn_user = user_tag(profile);
    // P18 掉落同步节拍：按墙钟每 50ms 跑一次连接侧拾取/视距同步（物理在全局 ticker）。
    // 注意不能只放在读超时分支——原版客户端每 tick 都发移动包（静止也有 StatusOnly），
    // 包流不断时 50ms 超时永不触发，tick 会被饿死：pickup_delay 减不下去，
    // 掉落物看得见但永远捡不起来（P18 回归：busy 连接拾取测试）。
    let mut last_drop_tick = Instant::now();
    // P97：本连接玩家聊天的上次成功广播时刻（per-conn 节流）与上次 warn 时刻
    //（畸形 chat 包的 warn 节流）；开关关/无 hub 时恒 None 无操作。
    let mut last_player_chat: Option<Instant> = None;
    let mut last_chat_warn: Option<Instant> = None;
    // P105：本次挖掘 START 的收包时刻/目标/最短时长（仅本连接，不推进游戏时间）。
    // 开关关闭时恒 None，挖掘包流逐字节不变。
    let mut dig_start: Option<tool_durability_sync::DigStart> = None;
    // 跨区块节流：移动包只更新目标中心，窗口到期/次数上限再合并发包（见 PendingViewMove）。
    let mut pending_view: Option<PendingViewMove> = None;
    loop {
        // P18 掉落 tick：50ms 读超时即跑一次物理/拾取（不改变 10s 半开超时语义）。
        let next = match tokio::time::timeout(
            Duration::from_millis(50),
            read_packet_any(stream, threshold),
        )
        .await
        {
            Err(_) => {
                // 读超时也是节流窗口的节拍：玩家停止移动后仍要 flush 最后一次跨区块更新。
                if let Err(e) = maybe_flush_view(
                    stream,
                    profile,
                    opts,
                    &mut view,
                    world,
                    cache,
                    mutable,
                    &mut pending_view,
                    false,
                )
                .await
                {
                    debug!(
                        "play uuid={} view flush failed ({e}), closing",
                        profile.uuid
                    );
                    break;
                }
                if let Some(ds) = &opts.drops {
                    if let Err(e) = tick_drops(stream, opts, ds, &conn_user, last_pos, &view).await
                    {
                        debug!("play uuid={} drop sync failed ({e}), closing", profile.uuid);
                        break;
                    }
                }
                // P43：视距进出补发/移除（每 50ms 节拍，位置已被 hub 更新）。
                if opts.player_visibility {
                    if let Some(hub) = &opts.hub {
                        crate::player_visibility::sync_viewer(hub, opts.conn_id);
                    }
                }
                if let Err(e) = drain_outbox(stream, opts, &outbox).await {
                    debug!(
                        "play uuid={} outbox drain failed ({e}), closing",
                        profile.uuid
                    );
                    break;
                }
                last_drop_tick = Instant::now();
                continue;
            }
            Ok(r) => r,
        };
        if last_keepalive.elapsed() >= Duration::from_secs(15) {
            seq += 1;
            let mut body = Vec::new();
            packets::KeepAliveS2C(seq).encode_body(&mut body);
            if let Err(e) =
                write_packet_any(stream, packets::PLAY_KEEPALIVE_S2C_ID, &body, threshold).await
            {
                debug!(
                    "play uuid={} keepalive send failed ({e}), closing",
                    profile.uuid
                );
                break;
            }
            last_keepalive = Instant::now();
            // P99：记本次发送时刻（序号语义不动），回显时测真 RTT 刷 Tab 延迟。
            if opts.player_info {
                if let Some(hub) = &opts.hub {
                    crate::player_info::note_keepalive_sent(hub, opts.conn_id, seq, last_keepalive);
                }
            }
            debug!("play keepalive send uuid={} seq={seq}", profile.uuid);
        }
        match next {
            Ok((id, payload)) if id == packets::PLAY_KEEPALIVE_C2S_ID => {
                match packets::decode_keepalive_c2s(&payload) {
                    Ok(echo) => {
                        last_seen = Instant::now();
                        info!(
                            "play keepalive echo uuid={} name={} id={echo}",
                            profile.uuid, profile.username
                        );
                        // ECS 用它刷新 PlayerKeepAlive.last_seen；在线数仍只在 ECS 删除点减。
                        emit_play_event(&opts.events, PlayEvent::KeepAlive { addr, conn_id: opts.conn_id });
                        // P81/P99：心跳刷新 Tab 延迟（真 RTT 平滑值；开关默认关）。
                        if opts.player_info {
                            if let Some(hub) = &opts.hub {
                                crate::player_info::refresh_latency(hub, opts.conn_id, profile.uuid, echo, Instant::now());
                            }
                        }
                    }
                    Err(e) => debug!("play uuid={} bad keepalive: {e}", profile.uuid),
                }
            }
            Ok((id, payload))
                if id == packets::PLAY_MOVE_POS_C2S_ID
                    || id == packets::PLAY_MOVE_POSROT_C2S_ID
                    || id == packets::PLAY_MOVE_ROT_C2S_ID
                    || id == packets::PLAY_MOVE_FLAGS_C2S_ID =>
            {
                match packets::decode_c2s_movement(id, &payload) {
                    Ok(m) => {
                        info!(
                            "play move uuid={} name={} id={:#04x} m={:?} forwarded_to_ecs={}",
                            profile.uuid,
                            profile.username,
                            id,
                            m,
                            opts.events.is_some()
                        );
                        // 跨区块只记目标中心，真正发包交给节流窗口（窗口到期或次数上限）。
                        // 这样连续跨区块会合并成一次 SetCenterChunk/Unload/ChunkBatch，
                        // 掉落 Spawn 不再排在几十个边界批次后面。
                        let mut fall_blocks: Option<f64> = None;
                        // P53 A2：从移动包推断疾跑/跳跃（协议 0x1E–0x21 无 sprint 位，
                        // 只用水平位移与离地时的向上速度；不猜新字节、不解析新包）。
                        let prev_pos = last_pos;
                        let mut sprinting = false;
                        let mut jumped = false;
                        let on_ground;
                        match m {
                            packets::C2SMovement::Pos(p) => {
                                let dx = p.x - prev_pos.0;
                                let dz = p.z - prev_pos.2;
                                sprinting = dx * dx + dz * dz > SPRINT_MOVE_THRESHOLD_SQ;
                                jumped = !p.on_ground && was_on_ground && p.y > prev_pos.1;
                                last_pos = (p.x, p.y, p.z);
                                on_ground = p.on_ground;
                                if p.on_ground {
                                    // 只有先离地、再落地才结算（避免脚本/传送把 y 直接改小误伤）。
                                    if !was_on_ground {
                                        fall_blocks = Some(fall_peak_y - p.y);
                                    }
                                    fall_peak_y = p.y;
                                } else if p.y > fall_peak_y {
                                    fall_peak_y = p.y;
                                }
                                queue_view_move(&mut pending_view, view.center(), p.x, p.z);
                            }
                            packets::C2SMovement::PosRot(p) => {
                                let dx = p.x - prev_pos.0;
                                let dz = p.z - prev_pos.2;
                                sprinting = dx * dx + dz * dz > SPRINT_MOVE_THRESHOLD_SQ;
                                jumped = !p.on_ground && was_on_ground && p.y > prev_pos.1;
                                last_pos = (p.x, p.y, p.z);
                                last_look = (p.yaw, p.pitch);
                                on_ground = p.on_ground;
                                if p.on_ground {
                                    if !was_on_ground {
                                        fall_blocks = Some(fall_peak_y - p.y);
                                    }
                                    fall_peak_y = p.y;
                                } else if p.y > fall_peak_y {
                                    fall_peak_y = p.y;
                                }
                                queue_view_move(&mut pending_view, view.center(), p.x, p.z);
                            }
                            packets::C2SMovement::Rot(p) => {
                                // 纯旋转：位置不动，只刷新朝向（P28 前这里被 `_` 吞掉）。
                                last_look = (p.yaw, p.pitch);
                                on_ground = p.on_ground;
                            }
                            packets::C2SMovement::Flags(f) => {
                                on_ground = f.on_ground;
                            }
                        }
                        // Status-only 落地包：位置不变，同样按峰值差结算坠落伤害。
                        if on_ground && !was_on_ground && fall_blocks.is_none() {
                            fall_blocks = Some(fall_peak_y - last_pos.1);
                            fall_peak_y = last_pos.1;
                        }
                        was_on_ground = on_ground;
                        // P46 v2 游泳：服务端不做每连接水中物理，只做水中判定、坠落豁免
                        // 与最小位置合法性（脚不得没入支撑方块）。原版游泳手感仍需真机复验。
                        let mut in_water = false;
                        if let Some(w) = mutable {
                            if w.generator_version() == mc_world::GeneratorVersion::V2 {
                                let swim = mc_world::swim_state(
                                    |x, y, z| w.get(x, y, z),
                                    last_pos.0,
                                    last_pos.1,
                                    last_pos.2,
                                );
                                if swim.in_water {
                                    in_water = true;
                                    if last_pos.1 < swim.min_feet_y {
                                        last_pos.1 = swim.min_feet_y;
                                        fall_peak_y = last_pos.1;
                                        // 修正只回操作者本人，绝不走广播 hub。
                                        let mut pkt = Vec::new();
                                        packets::encode_teleport_entity_packet(
                                            &packets::TeleportEntitySync {
                                                entity_id: 1,
                                                x: last_pos.0,
                                                y: last_pos.1,
                                                z: last_pos.2,
                                                yaw: last_look.0,
                                                pitch: last_look.1,
                                                on_ground,
                                            },
                                            &mut pkt,
                                        );
                                        write_packet_any(
                                            stream,
                                            packets::PLAY_ENTITY_POSITION_SYNC_S2C_ID,
                                            &pkt,
                                            threshold,
                                        )
                                        .await?;
                                    }
                                }
                            }
                        }
                        // P40：只在连接侧判定并同步，真正伤害按全局 ticker/权威状态推进。
                        // P46：水中不结算坠落伤害（浮力 MVP 口径）。
                        if in_water {
                            fall_blocks = None;
                        }
                        // P53 A2：连接侧只写活动标记，疲劳度由全服唯一 ticker 推进。
                        if opts.hunger_detail {
                            if let Some(ds) = &opts.drops {
                                ds.apply_activity(
                                    opts.conn_id,
                                    mc_world::survival::Activity {
                                        sprinting,
                                        jumped,
                                        swimming: in_water,
                                    },
                                );
                            }
                        }
                        if let Some(blocks) = fall_blocks {
                            if blocks > mc_world::survival::FALL_SAFE_BLOCKS {
                                if let Some(ds) = &opts.drops {
                                    if let Err(e) =
                                        apply_fall_and_sync(stream, opts, ds, blocks).await
                                    {
                                        debug!(
                                            "play uuid={} fall sync failed ({e}), closing",
                                            profile.uuid
                                        );
                                        break;
                                    }
                                }
                            }
                        }
                        // P21：广播集用接收方 last_pos，跨区块后自然跟随。
                        if let Some(hub) = &opts.hub {
                            hub.update_pos(opts.conn_id, last_pos);
                        }
                        // P107：若本连接正骑载具，按玩家坐标/朝向更新服务端载具，
                        // 并发 MoveVehicle(0x3A) 给本人 + 视距内已知该载具的连接。
                        if opts.with_vehicles {
                            if let Some(ds) = &opts.drops {
                                match crate::vehicle_sync::on_player_move(
                                    stream,
                                    opts,
                                    ds,
                                    opts.conn_id,
                                    last_pos,
                                    last_look.0,
                                    last_look.1,
                                )
                                .await
                                {
                                    Ok(_) => {}
                                    Err(e) => {
                                        debug!(
                                            "play uuid={} vehicle move sync failed ({e}), closing",
                                            profile.uuid
                                        );
                                        break;
                                    }
                                }
                            }
                        }
                        // P43：玩家实体位置/朝向只发给已 Spawn 过自己的视者；
                        // Ack 不在 hub 队列里，仍只回操作者本人。
                        if opts.player_visibility {
                            if let Some(hub) = &opts.hub {
                                crate::player_visibility::broadcast_movement(
                                    hub,
                                    opts.conn_id,
                                    m,
                                    on_ground,
                                );
                            }
                        }
                        emit_play_event(
                            &opts.events,
                            PlayEvent::Movement {
                                addr,
                                conn_id: opts.conn_id,
                                movement: m,
                            },
                        );
                    }
                    Err(e) => debug!("play uuid={} bad movement id={id:#04x}: {e}", profile.uuid),
                }
            }
            Ok((id, payload)) if id == packets::PLAY_PLAYER_ACTION_C2S_ID => {
                // 挖掘：服务端权威判定 + BlockUpdate/Ack 回包；仅 STOP(3) 真落子
                // （START(0) 只 ack，让客户端播放原版破坏进度动画；ABORT(2) 只 ack 不落子，
                // 之前把 1/2 当取消/完成，松开鼠标即破坏；CHANGE(1) 直接忽略）。
                // 成功掉落同步生成物品实体（Spawn+Data，含初速，客户端自行模拟弹跳）。
                // Q 扔物（P19）：DROP_ITEM(5) 扔 1 个手持，DROP_ALL_ITEMS(4) 扔整组；
                // 空手只回 Ack（无变化不断连）。
                // 判定前强制 flush：保证 view.center() 已跟上玩家（出视距误回滚），
                // 也保证区块包先于 BlockUpdate/Spawn 到达客户端。
                if let Err(e) = maybe_flush_view(
                    stream,
                    profile,
                    opts,
                    &mut view,
                    world,
                    cache,
                    mutable,
                    &mut pending_view,
                    true,
                )
                .await
                {
                    debug!(
                        "play uuid={} view flush before dig failed ({e}), closing",
                        profile.uuid
                    );
                    break;
                }
                match packets::PlayerAction::decode_body(&payload) {
                    Ok((act, _)) => {
                        // P117+P128：松开右键 RELEASE_USE_ITEM(6)。P128 玩家弓：
                        // 有拉弓进行态时先结算发射（方向取现行 last_look、不回 Ack，
                        // vanilla 释放本身不回 Ack）；P117 蓄饮随后照常取消不消耗、
                        // 零发包。两开关独立：drink_hold 关时若无拉弓进行态不拦截，
                        // 走既有挖掘判定（status>=4 忽略）逐字节不变。
                        if act.status == packets::PLAYER_ACTION_RELEASE_USE_ITEM {
                            // 与原口径一致：drink_hold 开时恒拦截（含 drops=None），
                            // 不落入挖掘判定。
                            let mut handled = opts.drink_hold;
                            if let Some(ds) = &opts.drops {
                                if ds.pending_bow(opts.conn_id).is_some() {
                                    match bow::release_bow_shot(
                                        stream, opts, ds, last_pos, last_look,
                                    )
                                    .await
                                    {
                                        Ok(outcome) => {
                                            debug!(
                                                "play uuid={} bow release settled: {outcome:?}",
                                                profile.uuid
                                            );
                                        }
                                        Err(e) => {
                                            debug!(
                                                "play uuid={} bow release sync failed ({e}), closing",
                                                profile.uuid
                                            );
                                            break;
                                        }
                                    }
                                    handled = true;
                                }
                                if opts.drink_hold {
                                    ds.cancel_pending_drink(opts.conn_id);
                                }
                            }
                            if handled {
                                continue;
                            }
                        }
                        // P47：创造模式即时破坏——客户端 START 视为已完成（原版口径），
                        // 且不带掉落；生存仍只在 STOP(3) 落子。
                        let creative = opts
                            .hub
                            .as_ref()
                            .map(|h| {
                                h.gamemode(opts.conn_id) == crate::broadcast::GameMode::Creative
                            })
                            .unwrap_or(false);
                        let mut act = act;
                        if creative && act.status == packets::PLAYER_ACTION_START_DIG {
                            act.status = packets::PLAYER_ACTION_FINISH_DIG;
                        }
                        // P105：耐久/速度门都要读手持物品；即使 tool_rules 关闭也需读
                        //（两条开关独立），但 rules_enabled 仍只跟 tool_rules 走，掉落口径不变。
                        let held = if opts.tool_rules || opts.tool_durability {
                            opts.drops
                                .as_ref()
                                .and_then(|ds| {
                                    ds.with_inventory(opts.conn_id, |inv| inv.held()).flatten()
                                })
                                .map(|(item_id, _)| item_id)
                        } else {
                            None
                        };
                        // P105 速度门：STOP 若没有同目标 START / 间隔低于该工具+方块的
                        // 最短时长，则只回 Ack、不落子（堵住快速点击绕过客户端进度）。
                        // 时长只用收包时刻的墙钟差，不推进游戏时间、不加 ticker。
                        let gate_blocked = opts.tool_durability
                            && !creative
                            && mutable.is_some()
                            && act.status == packets::PLAYER_ACTION_FINISH_DIG
                            && mc_world::tool_durability::dig_tool(held).is_some()
                            && !dig_start.map_or(false, |s| {
                                s.allows(Instant::now(), act.x, act.y, act.z)
                            });
                        if act.status == packets::PLAYER_ACTION_DROP_ITEM
                            || act.status == packets::PLAYER_ACTION_DROP_ALL_ITEMS
                        {
                            if let Err(e) = handle_throw_action(
                                stream, opts, &conn_user, mutable, last_pos, last_look, &act,
                            )
                            .await
                            {
                                debug!("play uuid={} throw failed ({e}), closing", profile.uuid);
                                break;
                            }
                        } else if let Some(mut outcome) = {
                            if gate_blocked {
                                // P105：只 ack，不破坏、不掉落、不扣耐久。
                                Some(BlockEditOutcome {
                                    sequence: act.sequence,
                                    changes: Vec::new(),
                                    drops: Vec::new(),
                                })
                            } else {
                                // P47/P106：手持镐档位 + 真附魔组件参与权威掉落判定；
                                // 真组件（fortune/silk_touch）优先，未带已实现附魔时才回退
                                // 连接级调试开关（`/api/tool-enchant`）；旧开关不再覆盖真组件。
                                let enchant = if opts.tool_rules {
                                    let from_item = opts.drops.as_ref().and_then(|ds| {
                                        ds.with_inventory(opts.conn_id, |inv| {
                                            inv.held_with_components().and_then(|stack| {
                                                mc_world::enchanting::tool_enchant_from_components(
                                                    &stack.components,
                                                )
                                            })
                                        })
                                    }).flatten();
                                    from_item.unwrap_or_else(|| {
                                        opts.drops
                                            .as_ref()
                                            .map(|ds| ds.tool_enchant(opts.conn_id))
                                            .unwrap_or_default()
                                    })
                                } else {
                                    mc_world::tools::ToolEnchant::None
                                };
                                mc_world::with_journal_actor(opts.conn_id, || {
                                    decide_dig_with_tool(
                                        mutable,
                                        eye_of(last_pos),
                                        view.center(),
                                        view.radius(),
                                        &act,
                                        held,
                                        enchant,
                                        opts.tool_rules,
                                    )
                                })
                            }
                        } {
                            // P84：生存挖掘动画扇出（创造即时破坏/Q 扔不发动画；
                            // Q 扔走上面的 `handle_throw_action`，到不了这里）：
                            // START 合法→记住目标+stage 0（换目标旧格先 255）；
                            // 非法 START（回滚）→清残留目标；ABORT 松开/STOP 完成→
                            // 本格 255（旧目标不同格时也一并 255，不留残影）。
                            // `Ack` 仍只回操作者本人（`apply_block_outcome` 内）。
                            if !creative {
                                match act.status {
                                    packets::PLAYER_ACTION_START_DIG => {
                                        if outcome.changes.is_empty() {
                                            start_dig_overlay(opts, act.x, act.y, act.z);
                                            // P105：仅合法 START 留痕；非工具/徒手清掉旧留痕，
                                            // 防止之后换工具继承旧的 START 时间戳绕过速度门。
                                            if opts.tool_durability {
                                                if let (Some(tool), Some(world)) =
                                                    (mc_world::tool_durability::dig_tool(held), mutable)
                                                {
                                                    let required_ms = mc_world::tool_durability::min_dig_ms(
                                                        world.get(act.x, act.y, act.z),
                                                        tool.tier,
                                                    );
                                                    dig_start = Some(
                                                        tool_durability_sync::DigStart::new(
                                                            Instant::now(),
                                                            act.x,
                                                            act.y,
                                                            act.z,
                                                            required_ms,
                                                        ),
                                                    );
                                                } else {
                                                    dig_start = None;
                                                }
                                            }
                                        } else {
                                            cancel_dig_overlay(opts);
                                            dig_start = None;
                                        }
                                    }
                                    packets::PLAYER_ACTION_CANCEL_DIG
                                    | packets::PLAYER_ACTION_FINISH_DIG => {
                                        cancel_dig_overlay_at(opts, act.x, act.y, act.z);
                                        dig_start = None;
                                    }
                                    _ => {}
                                }
                            }
                            if creative {
                                outcome.drops.clear();
                            }
                            if let Some(world) = mutable {
                                // P27/P33/P37：挖掘连带（土壤 pop 作物/树苗、新土壤 pop
                                // 新作物、竖著作物连根、原木登记树叶 decay）。必须在
                                // apply/spawn 之前改 outcome，广播与掉落才能一次下发。
                                if let Some(ds) = &opts.drops {
                                    mc_world::with_journal_actor(opts.conn_id, || {
                                        crops::apply_dig_effects(world, ds, &mut outcome)
                                    });
                                    // P96/P115：箱子被挖 -> 该半身 27 槽内容转物品实体
                                    // （复用同一条挖掘掉落 spawn 路径）；箱身仍走
                                    // drops_for_block 现规则，共享格/redb 快照清除。
                                    // 双格破坏一半：另一半内容保留（见 chest 头注）；
                                    // 全部含该 pos 的观看关系被清，并向被关窗者发
                                    // S2C container_close(17) 让客户端关界面。
                                    for c in &outcome.changes {
                                        if c.new_id == mc_world::AIR_BLOCK_ID
                                            && mc_world::drops::is_chest_block(c.old_id)
                                        {
                                            let (stacks, closed_viewers) =
                                                ds.take_chest_contents((c.x, c.y, c.z));
                                            for (item_id, count) in stacks {
                                                if count > 0 {
                                                    outcome
                                                        .drops
                                                        .push(mc_world::Drop { item_id, count });
                                                }
                                            }
                                            if let Some(hub) = &opts.hub {
                                                let mut close_body = Vec::new();
                                                mc_protocol::write_varint(
                                                    chest::WINDOW_ID,
                                                    &mut close_body,
                                                );
                                                for viewer in &closed_viewers {
                                                    hub.unicast(
                                                        *viewer,
                                                        packets::PLAY_CLOSE_CONTAINER_S2C_ID,
                                                        close_body.clone(),
                                                    );
                                                }
                                            }
                                        }
                                        // P126 破坏分流：末影箱被挖**不 spill、不删
                                        // 异空间**——不走 take_chest_contents，只摘
                                        // 从该坐标开窗的末影观看者并关其窗口；方块
                                        // 本体掉落仍走现行掉落表（outcome 已含）。
                                        if c.new_id == mc_world::AIR_BLOCK_ID
                                            && mc_world::drops::is_ender_chest_block(c.old_id)
                                        {
                                            let closed_viewers =
                                                ds.ender_chest_broken((c.x, c.y, c.z));
                                            if let Some(hub) = &opts.hub {
                                                let mut close_body = Vec::new();
                                                mc_protocol::write_varint(
                                                    chest::WINDOW_ID,
                                                    &mut close_body,
                                                );
                                                for viewer in &closed_viewers {
                                                    hub.unicast(
                                                        *viewer,
                                                        packets::PLAY_CLOSE_CONTAINER_S2C_ID,
                                                        close_body.clone(),
                                                    );
                                                }
                                            }
                                        }
                                    }
                                }
                                if let Err(e) = apply_block_outcome(
                                    stream, addr, profile, opts, cache, &outcome,
                                )
                                .await
                                {
                                    debug!(
                                        "play uuid={} block outcome failed ({e}), closing",
                                        profile.uuid
                                    );
                                    break;
                                }
                                // P105：成功破坏方块后扣手持工具 1 点耐久，单槽同步
                                //（SetContainerSlot，客户端耐久条可见）；耗尽则清槽。
                                // 创造模式、徒手/非工具、速度门拦截、回滚都不扣。
                                if opts.tool_durability
                                    && !creative
                                    && act.status == packets::PLAYER_ACTION_FINISH_DIG
                                    && !gate_blocked
                                    && outcome.changes.iter().any(|c| {
                                        c.old_id != c.new_id
                                            && c.new_id == mc_world::AIR_BLOCK_ID
                                    })
                                {
                                    if let Err(e) = tool_durability_sync::consume_and_sync(
                                        stream, opts, held,
                                    )
                                    .await
                                    {
                                        debug!(
                                            "play uuid={} tool durability sync failed ({e}), closing",
                                            profile.uuid
                                        );
                                        break;
                                    }
                                }
                                if let Some(ds) = &opts.drops {
                                    if let Err(e) =
                                        spawn_drops(stream, opts, ds, world, &outcome).await
                                    {
                                        debug!(
                                            "play uuid={} drop spawn failed ({e}), closing",
                                            profile.uuid
                                        );
                                        break;
                                    }
                                    // P22：挖掉小麦即摘除生长跟踪（ticker 懒摘除是兜底）。
                                    // P26：挖苗/挖土同理（所在土被挖则其上方树苗取消生长）。
                                    for c in &outcome.changes {
                                        if c.new_id == mc_world::AIR_BLOCK_ID
                                            && mc_world::crop_age_of(c.old_id).is_some()
                                        {
                                            ds.uproot_crop(c.x, c.y, c.z);
                                        }
                                        if c.new_id == mc_world::AIR_BLOCK_ID
                                            && c.old_id == mc_world::OAK_SAPLING_BLOCK_ID
                                        {
                                            ds.uproot_sapling(c.x, c.y, c.z);
                                        }
                                        // P27：土壤含耕地（`is_crop_soil`；P26 只查草/泥土）。
                                        if c.new_id == mc_world::AIR_BLOCK_ID
                                            && mc_world::is_crop_soil(c.old_id)
                                            && world.get(c.x, c.y + 1, c.z)
                                                == mc_world::OAK_SAPLING_BLOCK_ID
                                        {
                                            ds.uproot_sapling(c.x, c.y + 1, c.z);
                                        }
                                    }
                                }
                            }
                        }
                        // P84：CHANGE 只刷新已记住的同目标 overlay（stage 不变；
                        // 无计时模型不推进 1..9）。本 socket 包流不动（CHANGE 仍
                        // 不 ack，见 `decide_dig`），只 fan-out 给视距内其它连接。
                        if act.status == packets::PLAYER_ACTION_CHANGE_DIRECTION {
                            refresh_dig_overlay(opts, act.x, act.y, act.z);
                        }
                    }
                    Err(e) => debug!("play uuid={} bad player_action: {e}", profile.uuid),
                }
            }
            Ok((id, payload)) if id == packets::PLAY_USE_ITEM_ON_C2S_ID => {
                // P17 放置：目标 = 被点方块 + face 偏移；非法回滚重发。
                // P18：手持映射决定材料；空手/无方块映射（如圆石/煤）只 ack 不落子，成功后扣 1 + 单槽同步。
                // 种子/树苗走上面的种植专属路径，不经过这里。
                // 与挖掘同理：判定前强制 flush，避免节流中的旧中心导致合法放置被回滚。
                if let Err(e) = maybe_flush_view(
                    stream,
                    profile,
                    opts,
                    &mut view,
                    world,
                    cache,
                    mutable,
                    &mut pending_view,
                    true,
                )
                .await
                {
                    debug!(
                        "play uuid={} view flush before place failed ({e}), closing",
                        profile.uuid
                    );
                    break;
                }
                match packets::UseItemOn::decode_body(&payload) {
                    Ok((act, _)) => {
                        // P55 B6：右键已存在的工作台方块 → 打开 3×3 GUI（写死常开）。
                        // 不改世界、不额外 Ack（客户端对交互无预测），只依次发 0x3c + 0x12。
                        // 视距/距离检查沿用方块交互口径。
                        if let (Some(ds), Some(world)) = (&opts.drops, mutable) {
                            let in_reach = (mc_world::MIN_Y..=mc_world::WORLD_TOP_Y)
                                .contains(&act.y)
                                && block_edit::in_view(view.center(), view.radius(), act.x, act.z)
                                && block_edit::eye_block_dist(
                                    eye_of(last_pos),
                                    act.x,
                                    act.y,
                                    act.z,
                                ) <= mc_world::MAX_REACH;
                            if in_reach
                                && world.get(act.x, act.y, act.z)
                                    == mc_world::drops::CRAFTING_TABLE_BLOCK_ID
                            {
                                match open_workbench_gui_for(stream, opts, ds, act.x, act.y, act.z)
                                    .await
                                {
                                    Ok(true) => continue,
                                    Ok(false) => {}
                                    Err(e) => {
                                        debug!(
                                            "play uuid={} workbench gui open failed ({e}), closing",
                                            profile.uuid
                                        );
                                        break;
                                    }
                                }
                            }
                        }
                        // P67：右键已存在切石机方块 -> 打开窗口 2（menu=24）。
                        if let (Some(ds), Some(world)) = (&opts.drops, mutable) {
                            let sid = mc_world::drops::STONECUTTER_BLOCK_ID;
                            let in_reach_stone = (mc_world::MIN_Y..=mc_world::WORLD_TOP_Y)
                                .contains(&act.y)
                                && block_edit::in_view(view.center(), view.radius(), act.x, act.z)
                                && block_edit::eye_block_dist(
                                    eye_of(last_pos),
                                    act.x,
                                    act.y,
                                    act.z,
                                ) <= mc_world::MAX_REACH;
                            if in_reach_stone && world.get(act.x, act.y, act.z) == sid {
                                match open_stone_gui_for(stream, opts, ds, act.x, act.y, act.z)
                                    .await
                                {
                                    Ok(true) => continue,
                                    Ok(false) => {}
                                    Err(e) => {
                                        debug!(
                                            "play uuid={} stone gui open failed ({e}), closing",
                                            profile.uuid
                                        );
                                        break;
                                    }
                                }
                            }
                        }
                        // P68：右键炉子/高炉/烟熏炉 -> 打开窗口 3/4/5；右键营火 -> 放料/取餐。
                        if let (Some(ds), Some(world)) = (&opts.drops, mutable) {
                            let in_reach_f = (mc_world::MIN_Y..=mc_world::WORLD_TOP_Y)
                                .contains(&act.y)
                                && block_edit::in_view(view.center(), view.radius(), act.x, act.z)
                                && block_edit::eye_block_dist(
                                    eye_of(last_pos),
                                    act.x,
                                    act.y,
                                    act.z,
                                ) <= mc_world::MAX_REACH;
                            let bid = world.get(act.x, act.y, act.z);
                            let kind = if bid == mc_world::drops::FURNACE_BLOCK_ID {
                                Some(mc_world::furnace::FurnaceKind::Furnace)
                            } else if bid == mc_world::drops::BLAST_FURNACE_BLOCK_ID {
                                Some(mc_world::furnace::FurnaceKind::Blast)
                            } else if bid == mc_world::drops::SMOKER_BLOCK_ID {
                                Some(mc_world::furnace::FurnaceKind::Smoker)
                            } else {
                                None
                            };
                            if in_reach_f {
                                if let Some(kind) = kind {
                                    match open_furnace_gui_for(
                                        stream, opts, ds, act.x, act.y, act.z, kind,
                                    )
                                    .await
                                    {
                                        Ok(true) => continue,
                                        Ok(false) => {}
                                        Err(e) => {
                                            debug!("play uuid={} furnace gui open failed ({e}), closing", profile.uuid);
                                            break;
                                        }
                                    }
                                } else if bid == mc_world::drops::CAMPFIRE_BLOCK_ID {
                                    match interact_campfire_for(
                                        stream, opts, ds, act.x, act.y, act.z, &conn_user,
                                    )
                                    .await
                                    {
                                        Ok(true) => continue,
                                        Ok(false) => {}
                                        Err(e) => {
                                            debug!("play uuid={} campfire interact failed ({e}), closing", profile.uuid);
                                            break;
                                        }
                                    }
                                } else if bid == mc_world::drops::SMITHING_TABLE_BLOCK_ID {
                                    match open_smithing_gui_for(
                                        stream, opts, ds, act.x, act.y, act.z,
                                    )
                                    .await
                                    {
                                        Ok(true) => continue,
                                        Ok(false) => {}
                                        Err(e) => {
                                            debug!("play uuid={} smithing gui open failed ({e}), closing", profile.uuid);
                                            break;
                                        }
                                    }
                                } else if bid == mc_world::drops::BREWING_STAND_BLOCK_ID {
                                    match open_brewing_gui_for(
                                        stream, opts, ds, act.x, act.y, act.z,
                                    )
                                    .await
                                    {
                                        Ok(true) => continue,
                                        Ok(false) => {}
                                        Err(e) => {
                                            debug!("play uuid={} brewing gui open failed ({e}), closing", profile.uuid);
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                        // P106：右键已存在附魔台方块 -> 窗口 13（menu=13），同序 0x3c + 0x12。
                        // 开关关闭时什么都不做，落到下面的现状路径（空手只 Ack）。
                        if opts.enchant_table {
                            if let (Some(ds), Some(world)) = (&opts.drops, mutable) {
                                let in_reach_e = (mc_world::MIN_Y..=mc_world::WORLD_TOP_Y).contains(&act.y)
                                    && block_edit::in_view(view.center(), view.radius(), act.x, act.z)
                                    && block_edit::eye_block_dist(eye_of(last_pos), act.x, act.y, act.z)
                                        <= mc_world::MAX_REACH;
                                if in_reach_e
                                    && world.get(act.x, act.y, act.z)
                                        == mc_world::enchanting::ENCHANTING_TABLE_BLOCK_ID
                                {
                                    let power = mc_world::enchanting::bookshelf_power_at(
                                        world, act.x, act.y, act.z,
                                    );
                                    match open_enchant_gui_for(
                                        stream, opts, ds, act.x, act.y, act.z, power,
                                    )
                                    .await
                                    {
                                        Ok(true) => continue,
                                        Ok(false) => {}
                                        Err(e) => {
                                            debug!("play uuid={} enchant gui open failed ({e}), closing", profile.uuid);
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                        // P127：右键已存在铁砧方块 -> 窗口 10（menu=8），同序 0x3c + 0x12。
                        // 开关关闭时什么都不做，落到下面现状路径（只 Ack）。
                        if opts.anvil_repair {
                            if let (Some(ds), Some(world)) = (&opts.drops, mutable) {
                                let in_reach_a = (mc_world::MIN_Y..=mc_world::WORLD_TOP_Y)
                                    .contains(&act.y)
                                    && block_edit::in_view(view.center(), view.radius(), act.x, act.z)
                                    && block_edit::eye_block_dist(
                                        eye_of(last_pos),
                                        act.x,
                                        act.y,
                                        act.z,
                                    ) <= mc_world::MAX_REACH;
                                if in_reach_a
                                    && mc_world::anvil::is_anvil_block(world.get(act.x, act.y, act.z))
                                {
                                    match open_anvil_gui_for(
                                        stream, opts, ds, act.x, act.y, act.z,
                                    )
                                    .await
                                    {
                                        Ok(true) => continue,
                                        Ok(false) => {}
                                        Err(e) => {
                                            debug!("play uuid={} anvil gui open failed ({e}), closing", profile.uuid);
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                        // P101：右键已存在拉杆 → 翻转 powered（开关开时优先于放置/种植，
                        // 不扣手持；重算灯门在 apply_block_outcome 钩子里）。
                        if opts.redstone {
                            match block_edit::handle_lever_use(
                                stream, addr, profile, opts, cache, &act,
                                eye_of(last_pos), view.center(), view.radius(),
                            ).await {
                                Ok(true) => continue,
                                Ok(false) => {}
                                Err(e) => {
                                    debug!("play uuid={} lever use failed ({e}), closing", profile.uuid);
                                    break;
                                }
                            }
                        }
                        // P112：右键已存在按钮 → 按压发脉冲（石头 20/木头 30 tick，
                        // 到期归零由唯一 ticker 的红石推进完成）；优先于放置。
                        if opts.redstone {
                            match block_edit::handle_button_use(
                                stream, addr, profile, opts, cache, &act,
                                eye_of(last_pos), view.center(), view.radius(),
                            ).await {
                                Ok(true) => continue,
                                Ok(false) => {}
                                Err(e) => {
                                    debug!("play uuid={} button use failed ({e}), closing", profile.uuid);
                                    break;
                                }
                            }
                        }
                        // P96：右键箱子家族方块 -> 窗口 6（generic_9x3=2，27 槽）。
                        // 开关关闭时什么都不做，落到下面的现状路径（空手只 ack）；
                        // 打开时不改世界、不额外 Ack，只发 0x3c + 0x12（同 furnace/stone 范式）。
                        if opts.chest_container {
                            if let (Some(ds), Some(world)) = (&opts.drops, mutable) {
                                let in_reach_c = (mc_world::MIN_Y..=mc_world::WORLD_TOP_Y).contains(&act.y)
                                    && block_edit::in_view(view.center(), view.radius(), act.x, act.z)
                                    && block_edit::eye_block_dist(eye_of(last_pos), act.x, act.y, act.z)
                                        <= mc_world::MAX_REACH;
                                if in_reach_c
                                    && mc_world::drops::is_chest_block(world.get(act.x, act.y, act.z))
                                {
                                    match open_chest_gui_for(stream, opts, ds, world, act.x, act.y, act.z).await {
                                        Ok(true) => continue,
                                        Ok(false) => {}
                                        Err(e) => {
                                            debug!("play uuid={} chest gui open failed ({e}), closing", profile.uuid);
                                            break;
                                        }
                                    }
                                }
                                // P126：右键末影箱 -> 窗口 6（generic_9x3=2，per-player）。
                                // 与坐标箱同开关/同 reach 口径；判定用任一状态
                                // （放置恒 default，生成世界 facing 态亦认），
                                // 潜行禁开与否同普通箱残留口径（身份不分 sneak）。
                                if in_reach_c
                                    && mc_world::drops::is_ender_chest_block(world.get(act.x, act.y, act.z))
                                {
                                    match open_ender_chest_gui_for(stream, opts, ds, act.x, act.y, act.z).await {
                                        Ok(true) => continue,
                                        Ok(false) => {}
                                        Err(e) => {
                                            debug!("play uuid={} ender chest gui open failed ({e}), closing", profile.uuid);
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                        // P27：手持骨粉右键小麦/树苗本身 → 催熟（专属路径，不走种植/放置）。
                        // 小麦推进 1~2 阶段扣 1；树苗直接长成扣 1；成熟/非作物不扣。
                        let held_bonemeal: bool = opts
                            .drops
                            .as_ref()
                            .and_then(|ds| {
                                ds.with_inventory(opts.conn_id, |inv| inv.held()).flatten()
                            })
                            .map(|(item_id, _)| item_id == mc_world::drops::ITEM_BONE_MEAL)
                            .unwrap_or(false);
                        if held_bonemeal {
                            if let Some(action) = mc_world::with_journal_actor(opts.conn_id, || {
                                decide_bonemeal(
                                    mutable,
                                    eye_of(last_pos),
                                    view.center(),
                                    view.radius(),
                                    &act,
                                )
                            }) {
                                if mutable.is_some() {
                                    match action {
                                        BonemealAction::Wheat(outcome) => {
                                            let advanced = outcome.changes.iter().any(|c| {
                                                c.new_id != c.old_id
                                                    && (mc_world::any_age_crop_of(c.new_id)
                                                        .is_some()
                                                        || mc_world::plant_at(c.new_id).is_some())
                                            });
                                            if let Err(e) = apply_block_outcome(
                                                stream, addr, profile, opts, cache, &outcome,
                                            )
                                            .await
                                            {
                                                debug!("play uuid={} bonemeal outcome failed ({e}), closing", profile.uuid);
                                                break;
                                            }
                                            if advanced {
                                                if let Some(ds) = &opts.drops {
                                                    for c in &outcome.changes {
                                                        if c.new_id == c.old_id {
                                                            continue;
                                                        }
                                                        if let Some((crop, age)) =
                                                            mc_world::crop_age_of(c.new_id)
                                                        {
                                                            ds.apply_bonemeal_crop_spec(
                                                                crop, c.x, c.y, c.z, age,
                                                            );
                                                        } else {
                                                            ds.apply_bonemeal_plant(
                                                                mutable.unwrap(),
                                                                c.x,
                                                                c.y,
                                                                c.z,
                                                                c.new_id,
                                                            );
                                                        }
                                                    }
                                                    let consumed = ds
                                                        .with_inventory(opts.conn_id, |inv| {
                                                            inv.consume_held()
                                                        });
                                                    if consumed.flatten().is_some() {
                                                        if let Err(e) =
                                                            send_held_slot(stream, opts, ds).await
                                                        {
                                                            debug!("play uuid={} bonemeal held sync failed ({e}), closing", profile.uuid);
                                                            break;
                                                        }
                                                        ds.save_inventory(opts.conn_id, &conn_user);
                                                    }
                                                }
                                            }
                                        }
                                        BonemealAction::GrowTree { x, y, z, sequence } => {
                                            // 落多格 + 广播走 `grow_sapling_now`（与 ticker 同函数）；
                                            // hub 已广播全体（含本人 outbox），这里只回 Ack/重发。
                                            let grew = opts
                                                .drops
                                                .as_ref()
                                                .map(|ds| {
                                                    mc_world::with_journal_actor(
                                                        opts.conn_id,
                                                        || {
                                                            ds.grow_sapling_now(
                                                                mutable.unwrap(),
                                                                x,
                                                                y,
                                                                z,
                                                            )
                                                        },
                                                    )
                                                })
                                                .unwrap_or(false);
                                            if grew {
                                                if let Some(ds) = &opts.drops {
                                                    let consumed = ds
                                                        .with_inventory(opts.conn_id, |inv| {
                                                            inv.consume_held()
                                                        });
                                                    if consumed.flatten().is_some() {
                                                        if let Err(e) =
                                                            send_held_slot(stream, opts, ds).await
                                                        {
                                                            debug!("play uuid={} bonemeal held sync failed ({e}), closing", profile.uuid);
                                                            break;
                                                        }
                                                        ds.save_inventory(opts.conn_id, &conn_user);
                                                    }
                                                }
                                                if let Err(e) =
                                                    send_ack_only(stream, threshold, sequence).await
                                                {
                                                    debug!("play uuid={} bonemeal ack failed ({e}), closing", profile.uuid);
                                                    break;
                                                }
                                            } else if let Err(e) = apply_block_outcome(
                                                stream,
                                                addr,
                                                profile,
                                                opts,
                                                cache,
                                                &BlockEditOutcome {
                                                    sequence,
                                                    changes: vec![{
                                                        let cur = mutable.unwrap().get(x, y, z);
                                                        BlockChange {
                                                            x,
                                                            y,
                                                            z,
                                                            old_id: cur,
                                                            new_id: cur,
                                                        }
                                                    }],
                                                    drops: Vec::new(),
                                                },
                                            )
                                            .await
                                            {
                                                debug!("play uuid={} bonemeal noop failed ({e}), closing", profile.uuid);
                                                break;
                                            }
                                        }
                                        BonemealAction::GrowTreeKind {
                                            x,
                                            y,
                                            z,
                                            sequence,
                                            spec,
                                        } => {
                                            // P37：其它树种按各自 log/leaves 落多格树；
                                            // hub 广播由 grow_tree_kind_now 完成，这里只回 Ack。
                                            let grew = opts
                                                .drops
                                                .as_ref()
                                                .map(|ds| {
                                                    mc_world::with_journal_actor(
                                                        opts.conn_id,
                                                        || {
                                                            ds.grow_tree_kind_now(
                                                                mutable.unwrap(),
                                                                x,
                                                                y,
                                                                z,
                                                                spec,
                                                            )
                                                        },
                                                    )
                                                })
                                                .unwrap_or(false);
                                            if grew {
                                                if let Some(ds) = &opts.drops {
                                                    let consumed = ds
                                                        .with_inventory(opts.conn_id, |inv| {
                                                            inv.consume_held()
                                                        });
                                                    if consumed.flatten().is_some() {
                                                        if let Err(e) =
                                                            send_held_slot(stream, opts, ds).await
                                                        {
                                                            debug!("play uuid={} bonemeal held sync failed ({e}), closing", profile.uuid);
                                                            break;
                                                        }
                                                        ds.save_inventory(opts.conn_id, &conn_user);
                                                    }
                                                }
                                                if let Err(e) =
                                                    send_ack_only(stream, threshold, sequence).await
                                                {
                                                    debug!("play uuid={} bonemeal ack failed ({e}), closing", profile.uuid);
                                                    break;
                                                }
                                            } else if let Err(e) = apply_block_outcome(
                                                stream,
                                                addr,
                                                profile,
                                                opts,
                                                cache,
                                                &BlockEditOutcome {
                                                    sequence,
                                                    changes: vec![{
                                                        let cur = mutable.unwrap().get(x, y, z);
                                                        BlockChange {
                                                            x,
                                                            y,
                                                            z,
                                                            old_id: cur,
                                                            new_id: cur,
                                                        }
                                                    }],
                                                    drops: Vec::new(),
                                                },
                                            )
                                            .await
                                            {
                                                debug!("play uuid={} bonemeal noop failed ({e}), closing", profile.uuid);
                                                break;
                                            }
                                        }
                                        BonemealAction::Noop { sequence, resend } => {
                                            if let Err(e) = apply_block_outcome(
                                                stream,
                                                addr,
                                                profile,
                                                opts,
                                                cache,
                                                &BlockEditOutcome {
                                                    sequence,
                                                    changes: vec![resend],
                                                    drops: Vec::new(),
                                                },
                                            )
                                            .await
                                            {
                                                debug!("play uuid={} bonemeal noop failed ({e}), closing", profile.uuid);
                                                break;
                                            }
                                        }
                                    }
                                }
                            }
                            continue;
                        }
                        // P22/P23/P33/P37：手持种子/树苗/可可豆对土壤顶面（可可在
                        // jungle_log 侧面）右键 → 专属种植路径，不走方块放置映射。
                        // 路由/判定收敛在 `login_route::crops`，这里只做发包与扣手持。
                        let held_item = opts
                            .drops
                            .as_ref()
                            .and_then(|ds| {
                                ds.with_inventory(opts.conn_id, |inv| inv.held()).flatten()
                            })
                            .map(|(item_id, _)| item_id);
                        let routed = held_item
                            .map(crops::held_plant)
                            .unwrap_or(crops::HeldPlant::None);
                        let mut plant_outcome: Option<BlockEditOutcome> = None;
                        let mut legacy_id: Option<u16> = None;
                        let mut new_plant: Option<(mc_world::crops::PlantKind, u8)> = None;
                        // P54 A5：本段是同步判定 + 落子，全部标注 actor=conn_id；
                        // 跨越 await 的发包不在此闭包内（P52 线程模型不变）。
                        mc_world::with_journal_actor(opts.conn_id, || match routed {
                            crops::HeldPlant::Legacy(plant_id) => {
                                legacy_id = Some(plant_id);
                                plant_outcome = decide_plant(
                                    mutable,
                                    eye_of(last_pos),
                                    view.center(),
                                    view.radius(),
                                    &act,
                                    plant_id,
                                );
                            }
                            crops::HeldPlant::Age(spec) => {
                                plant_outcome = crops::decide_plant_top(
                                    mutable,
                                    eye_of(last_pos),
                                    view.center(),
                                    view.radius(),
                                    &act,
                                    spec.base_id,
                                    spec.soil,
                                );
                                if let Some(outcome) = &mut plant_outcome {
                                    let planted = outcome
                                        .changes
                                        .iter()
                                        .any(|c| c.new_id == spec.base_id && c.old_id != c.new_id);
                                    // 猪笼草上下两半：种下时同步补上半（空气才放）。
                                    if planted && spec.name == mc_world::crops::PITCHER_CROP.name {
                                        let c = outcome.changes[0];
                                        let (_, upper) = mc_world::crops::pitcher_states(0);
                                        if mutable.map(|w| w.get(c.x, c.y + 1, c.z))
                                            == Some(mc_world::AIR_BLOCK_ID)
                                        {
                                            if let Some(world) = mutable {
                                                let old = world.set(c.x, c.y + 1, c.z, upper);
                                                outcome.changes.push(BlockChange {
                                                    x: c.x,
                                                    y: c.y + 1,
                                                    z: c.z,
                                                    old_id: old,
                                                    new_id: upper,
                                                });
                                            }
                                        }
                                    }
                                }
                                new_plant = Some((mc_world::crops::PlantKind::Age(spec), 0));
                            }
                            crops::HeldPlant::Tree(spec) => {
                                plant_outcome = crops::decide_plant_top(
                                    mutable,
                                    eye_of(last_pos),
                                    view.center(),
                                    view.radius(),
                                    &act,
                                    spec.sapling_id,
                                    mc_world::crops::Soil::Crop,
                                );
                                new_plant = Some((mc_world::crops::PlantKind::Tree(spec), 0));
                            }
                            crops::HeldPlant::Vertical(spec) => {
                                plant_outcome = crops::decide_plant_top(
                                    mutable,
                                    eye_of(last_pos),
                                    view.center(),
                                    view.radius(),
                                    &act,
                                    spec.base_id,
                                    spec.soil,
                                );
                                new_plant = Some((mc_world::crops::PlantKind::Vertical(spec), 0));
                            }
                            crops::HeldPlant::Cocoa => {
                                plant_outcome = crops::decide_plant_side(
                                    mutable,
                                    eye_of(last_pos),
                                    view.center(),
                                    view.radius(),
                                    &act,
                                );
                                let facing =
                                    mc_world::crops::cocoa_facing_index(act.face).unwrap_or(0);
                                new_plant = Some((
                                    mc_world::crops::PlantKind::Side(&mc_world::crops::COCOA),
                                    facing,
                                ));
                            }
                            crops::HeldPlant::None => {}
                        });
                        if let Some(outcome) = plant_outcome {
                            if let Some(plant_id) = legacy_id {
                                if let Some(_world) = mutable {
                                    let planted = outcome
                                        .changes
                                        .iter()
                                        .any(|c| c.new_id == plant_id && c.old_id != c.new_id);
                                    if let Err(e) = apply_block_outcome(
                                        stream, addr, profile, opts, cache, &outcome,
                                    )
                                    .await
                                    {
                                        debug!(
                                            "play uuid={} plant outcome failed ({e}), closing",
                                            profile.uuid
                                        );
                                        break;
                                    }
                                    if planted {
                                        if let Some(ds) = &opts.drops {
                                            if plant_id == mc_world::OAK_SAPLING_BLOCK_ID {
                                                if let Some(c) = outcome.changes.first() {
                                                    ds.plant_sapling(c.x, c.y, c.z);
                                                }
                                            } else if let Some(c) = outcome.changes.first() {
                                                let crop = mc_world::crop_age_of(plant_id)
                                                    .map(|(crop, _)| crop)
                                                    .unwrap_or(&mc_world::crops::WHEAT);
                                                ds.plant_crop_spec(crop, c.x, c.y, c.z);
                                            }
                                            let consumed = ds.with_inventory(opts.conn_id, |inv| {
                                                inv.consume_held()
                                            });
                                            if consumed.flatten().is_some() {
                                                if let Err(e) =
                                                    send_held_slot(stream, opts, ds).await
                                                {
                                                    debug!("play uuid={} plant held sync failed ({e}), closing", profile.uuid);
                                                    break;
                                                }
                                                ds.save_inventory(opts.conn_id, &conn_user);
                                            }
                                        }
                                    }
                                }
                                continue;
                            }
                            if let Some((kind, facing)) = new_plant {
                                if let Some(c) = outcome.changes.first() {
                                    let planted = c.old_id != c.new_id;
                                    if planted {
                                        if let Err(e) = apply_block_outcome(
                                            stream, addr, profile, opts, cache, &outcome,
                                        )
                                        .await
                                        {
                                            debug!(
                                                "play uuid={} plant outcome failed ({e}), closing",
                                                profile.uuid
                                            );
                                            break;
                                        }
                                        if let Some(ds) = &opts.drops {
                                            ds.plant_kind(kind, c.x, c.y, c.z, facing);
                                            let consumed = ds.with_inventory(opts.conn_id, |inv| {
                                                inv.consume_held()
                                            });
                                            if consumed.flatten().is_some() {
                                                if let Err(e) =
                                                    send_held_slot(stream, opts, ds).await
                                                {
                                                    debug!("play uuid={} plant held sync failed ({e}), closing", profile.uuid);
                                                    break;
                                                }
                                                ds.save_inventory(opts.conn_id, &conn_user);
                                            }
                                        }
                                    } else if let Err(e) = apply_block_outcome(
                                        stream, addr, profile, opts, cache, &outcome,
                                    )
                                    .await
                                    {
                                        debug!(
                                            "play uuid={} plant rollback failed ({e}), closing",
                                            profile.uuid
                                        );
                                        break;
                                    }
                                }
                                continue;
                            }
                        }
                        if !matches!(routed, crops::HeldPlant::None) {
                            continue;
                        }
                        // P27：手持锄头对土壤顶面右键 → 耕地（专属路径，不消耗，不扣耐久）。
                        let held_hoe: bool = opts
                            .drops
                            .as_ref()
                            .and_then(|ds| {
                                ds.with_inventory(opts.conn_id, |inv| inv.held()).flatten()
                            })
                            .map(|(item_id, _)| mc_world::drops::is_hoe_item(item_id))
                            .unwrap_or(false);
                        if held_hoe {
                            if let Some(outcome) =
                                mc_world::with_journal_actor(opts.conn_id, || {
                                    decide_till(
                                        mutable,
                                        eye_of(last_pos),
                                        view.center(),
                                        view.radius(),
                                        &act,
                                    )
                                })
                            {
                                if mutable.is_some() {
                                    if let Err(e) = apply_block_outcome(
                                        stream, addr, profile, opts, cache, &outcome,
                                    )
                                    .await
                                    {
                                        debug!(
                                            "play uuid={} till outcome failed ({e}), closing",
                                            profile.uuid
                                        );
                                        break;
                                    }
                                }
                            }
                            continue;
                        }
                        // 手持映射决定材料；空手/无方块映射（如圆石/煤）原版不放任何方块，
                        // 只 ack 对齐客户端预测——之前回退放石头是 P17 兼容，已按反馈去掉。
                        let place_id: Option<u16> = opts
                            .drops
                            .as_ref()
                            .and_then(|ds| {
                                ds.with_inventory(opts.conn_id, |inv| inv.held()).flatten()
                            })
                            .and_then(|(item_id, _)| mc_world::block_for_item(item_id));
                        let Some(place_id) = place_id else {
                            // P40：手持食物对方块右键也按进食处理（原版右键食物会吃）。
                            if let Some(ds) = &opts.drops {
                                if let Err(e) = survival_sync::eat_held(stream, opts, ds).await {
                                    debug!(
                                        "play uuid={} eat-on-block failed ({e}), closing",
                                        profile.uuid
                                    );
                                    break;
                                }
                            }
                            let mut ack = Vec::new();
                            mc_protocol::write_varint(act.sequence, &mut ack);
                            if let Err(e) = write_packet_any(
                                stream,
                                packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID,
                                &ack,
                                threshold,
                            )
                            .await
                            {
                                debug!(
                                    "play uuid={} place noop ack failed ({e}), closing",
                                    profile.uuid
                                );
                                break;
                            }
                            continue;
                        };
                        if let Some(outcome) = mc_world::with_journal_actor(opts.conn_id, || {
                            decide_place(
                                mutable,
                                eye_of(last_pos),
                                view.center(),
                                view.radius(),
                                &act,
                                place_id,
                            )
                        }) {
                            if let Some(_world) = mutable {
                                let placed = outcome
                                    .changes
                                    .iter()
                                    .any(|c| c.new_id == place_id && c.old_id != c.new_id);
                                if let Err(e) = apply_block_outcome(
                                    stream, addr, profile, opts, cache, &outcome,
                                )
                                .await
                                {
                                    debug!(
                                        "play uuid={} block outcome failed ({e}), closing",
                                        profile.uuid
                                    );
                                    break;
                                }
                                if placed {
                                    // P47：手持工作台右键放置成功 → 为该连接开 3×3 会话
                                    // （同格重开保留原料）。P55 B6：GUI 开关开启时在该位置
                                    // 追加 0x3c + 0x12；此时 BlockUpdate→Ack 已相邻发完，
                                    // 追加包不会插在预测确认中间（P52 红线）。
                                    if place_id == mc_world::drops::CRAFTING_TABLE_BLOCK_ID {
                                        if let Some((dx, dy, dz)) = i8::try_from(act.face)
                                            .ok()
                                            .and_then(packets::face_offset)
                                        {
                                            let (px, py, pz) = (act.x + dx, act.y + dy, act.z + dz);
                                            if let Some(ds) = &opts.drops {
                                                // 工作台 GUI 写死常开：放置成功即开界面（无背包时回退只登记会话）。
                                                match open_workbench_gui_for(
                                                    stream, opts, ds, px, py, pz,
                                                )
                                                .await
                                                {
                                                    Err(e) => {
                                                        debug!("play uuid={} workbench gui after place failed ({e}), closing", profile.uuid);
                                                        break;
                                                    }
                                                    Ok(false) => {
                                                        ds.open_craft9(opts.conn_id, px, py, pz);
                                                    }
                                                    Ok(true) => {}
                                                }
                                            }
                                        }
                                    }
                                    // P47：生存扣 1；创造不消耗手持（无耐久/飞行简化，见 HANDOFF）。
                                    let creative = opts
                                        .hub
                                        .as_ref()
                                        .map(|h| {
                                            h.gamemode(opts.conn_id)
                                                == crate::broadcast::GameMode::Creative
                                        })
                                        .unwrap_or(false);
                                    if let Some(ds) = &opts.drops {
                                        if creative {
                                            let _ = send_held_slot(stream, opts, ds).await;
                                        }
                                        let consumed = if creative {
                                            None
                                        } else {
                                            ds.with_inventory(opts.conn_id, |inv| {
                                                inv.consume_held()
                                            })
                                        };
                                        if consumed.flatten().is_some() {
                                            if let Err(e) = send_held_slot(stream, opts, ds).await {
                                                debug!(
                                                    "play uuid={} held sync failed ({e}), closing",
                                                    profile.uuid
                                                );
                                                break;
                                            }
                                            ds.save_inventory(opts.conn_id, &conn_user);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Err(e) => debug!("play uuid={} bad use_item_on: {e}", profile.uuid),
                }
            }
            Ok((id, payload)) if id == packets::PLAY_USE_ITEM_C2S_ID => {
                // 空手使用：无世界影响，只 ack 序列号让客户端预测对齐。
                // P40：手持食物右键（对空使用）→ 权威扣 1 个 + 恢复饥饿/饱和 + SetHealth。
                // P94：先行药水分支（开关开 + 手持 potion 本体且 holder 有效果时
                // 扣 1 个 + 上效果/瞬时结算 + 单槽同步）；P117 蓄饮开时改为只登记
                // pending 等 ticker 到期结算（见下方 holding）；未命中再走进食路径逐字节不变。
                match packets::UseItem::decode_body(&payload) {
                    Ok((act, _)) => {
                        if let Some(ds) = &opts.drops {
                            // P114：喷溅瓶右键 = 按朝向投掷（既有 Q 扔抛物线），
                            // 落地由唯一 ticker 碎裂结算；命中不再走饮用/进食。
                            let splashed = if opts.potion_effects {
                                match mutable {
                                    Some(world) => match potion_drink::throw_splash_held(
                                        stream, opts, ds, world, act.hand, last_pos, (act.yaw, act.pitch),
                                    )
                                    .await
                                    {
                                        Ok(v) => v,
                                        Err(e) => {
                                            debug!("play uuid={} splash throw failed ({e}), closing", profile.uuid);
                                            break;
                                        }
                                    },
                                    None => false,
                                }
                            } else {
                                false
                            };
                            // P123：滞留瓶右键 = 同投掷路径（落地成区域效果云）；
                            // 命中不再走蓄饮/饮用/进食（滞留瓶本非可饮本体）。
                            let lingered = if !splashed && opts.potion_effects {
                                match mutable {
                                    Some(world) => match potion_drink::throw_lingering_held(
                                        stream, opts, ds, world, act.hand, last_pos, (act.yaw, act.pitch),
                                    )
                                    .await
                                    {
                                        Ok(v) => v,
                                        Err(e) => {
                                            debug!("play uuid={} lingering throw failed ({e}), closing", profile.uuid);
                                            break;
                                        }
                                    },
                                    None => false,
                                }
                            } else {
                                false
                            };
                            // P128：手持普通弓右键 = 开始拉弓（只登记蓄力起点，
                            // 松开 RELEASE 时结算发射）。与蓄饮/药水开关独立：
                            // 不读 drink_hold/potion_effects，开关全关时照常工作；
                            // 命中后不再走蓄饮/饮用/进食（弓非其物品，天然不命中）。
                            let bow_drawn = if !splashed && !lingered {
                                bow::begin_bow_draw(opts, ds, act.hand)
                            } else {
                                false
                            };
                            // P117：蓄饮开关开时命中可饮药水只登记 pending（不结算），
                            // 由唯一 ticker 满 32 ticks 到期结算；开关关时 holding 恒
                            // false，既有即时路径逐字节不变。喷溅瓶已在上分支投掷，不蓄饮。
                            let holding = if !splashed && !lingered && !bow_drawn && opts.potion_effects && opts.drink_hold {
                                potion_drink::begin_drink_hold(
                                    opts, ds, act.hand, last_pos, (act.yaw, act.pitch),
                                )
                            } else {
                                false
                            };
                            let drank = if !splashed && !lingered && !bow_drawn && !holding && opts.potion_effects {
                                match potion_drink::drink_held(
                                    stream, opts, ds, act.hand, mutable, last_pos, (act.yaw, act.pitch),
                                )
                                .await
                                {
                                    Ok(drank) => drank,
                                    Err(e) => {
                                        debug!("play uuid={} drink sync failed ({e}), closing", profile.uuid);
                                        break;
                                    }
                                }
                            } else {
                                false
                            };
                            if !splashed && !lingered && !bow_drawn && !holding && !drank {
                                if let Err(e) = survival_sync::eat_held(stream, opts, ds).await {
                                    debug!("play uuid={} eat sync failed ({e}), closing", profile.uuid);
                                    break;
                                }
                            }
                        }
                        let mut ack = Vec::new();
                        mc_protocol::write_varint(act.sequence, &mut ack);
                        if let Err(e) = write_packet_any(
                            stream,
                            packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID,
                            &ack,
                            threshold,
                        )
                        .await
                        {
                            debug!(
                                "play uuid={} use_item ack failed ({e}), closing",
                                profile.uuid
                            );
                            break;
                        }
                    }
                    Err(e) => debug!("play uuid={} bad use_item: {e}", profile.uuid),
                }
            }
            Ok((id, payload)) if id == packets::PLAY_SET_HELD_ITEM_C2S_ID => {
                // P18 切手持：Short BE 0..=8 → 背包 selected；越界/截断只忽略不断线。
                // P89：切主手后向视距内其它连接下发 SetEquipment(0x68, 主手单项)；
                // 开关默认关，旧包流不变；空手照发（清零）。
                match packets::decode_set_held_item_c2s(&payload) {
                    Ok((slot, _)) => {
                        if let Some(ds) = &opts.drops {
                            // P117：切主手槽（选中变化）取消主手蓄饮（副手蓄饮不受
                            // 主手切换影响）；同槽重发不取消。开关关时前两个读仅本地
                            // 状态查询、不发包，包流逐字节不变。
                            let prev_held = ds
                                .with_inventory(opts.conn_id, |inv| inv.selected_slot_index())
                                .unwrap_or(usize::MAX);
                            ds.with_inventory(opts.conn_id, |inv| inv.set_selected(slot));
                            let now_held = ds
                                .with_inventory(opts.conn_id, |inv| inv.selected_slot_index())
                                .unwrap_or(usize::MAX);
                            if opts.drink_hold && prev_held != now_held {
                                if ds
                                    .pending_drink(opts.conn_id)
                                    .is_some_and(|p| p.hand == 0)
                                {
                                    ds.cancel_pending_drink(opts.conn_id);
                                }
                            }
                            // P128：切主手槽（选中变化）取消主手拉弓（不消耗箭；
                            // 与蓄饮开关独立，此钩子不查 drink_hold）。同槽重发不取消。
                            if prev_held != now_held
                                && ds.pending_bow(opts.conn_id).is_some_and(|p| p.hand == 0)
                            {
                                ds.cancel_pending_bow(opts.conn_id);
                            }
                            debug!("play uuid={} held slot={slot}", profile.uuid);
                            if opts.equipment {
                                if let Some(hub) = &opts.hub {
                                    crate::equipment::broadcast_held_change(hub, ds, opts.conn_id);
                                }
                            }
                        }
                    }
                    Err(e) => debug!("play uuid={} bad set_held_item: {e}", profile.uuid),
                }
            }
            Ok((id, payload)) if id == packets::PLAY_ATTACK_C2S_ID => {
                // P102 左键攻击：双源布局见 play_mob（wiki §Attack + Pumpkin SAttack，
                // 仅 Entity ID VarInt）。开关关时安全忽略（零包流变化）；命中结算在
                // mob_sync（范围/伤害/死亡掉落），HurtAnimation/DamageEvent 归 p109。
                if opts.with_mobs {
                    match packets::decode_attack_c2s(&payload) {
                        Ok((target_id, _)) => {
                            if let (Some(ds), Some(world)) = (opts.drops.as_ref(), mutable) {
                                let eye = (last_pos.0, last_pos.1 + mc_world::EYE_HEIGHT, last_pos.2);
                                if let Err(e) = crate::mob_sync::handle_mob_attack(
                                    stream, opts, ds, world, eye, target_id,
                                )
                                .await
                                {
                                    debug!("play uuid={} mob attack failed ({e}), closing", profile.uuid);
                                    break;
                                }
                            }
                        }
                        Err(e) => debug!("play uuid={} bad attack packet: {e}", profile.uuid),
                    }
                }
            }
            Ok((id, payload)) if id == packets::PLAY_INTERACT_C2S_ID => {
                // P102 右键交互：双源布局见 play_mob（wiki §Interact + Pumpkin SInteract
                // 26.1+：entity+hand+LpVec3+sneak）。P108：交易开关开且目标是村民时
                // 走 merchant 开窗；P107：载具开关开时右键空车/下船；其它情况（含
                // 开关关）仍只安全忽略、不断线。
                if opts.with_trading || opts.with_mobs || opts.with_vehicles {
                    match packets::decode_interact_c2s(&payload) {
                        Ok((act, _)) => {
                            if let Some(ds) = &opts.drops {
                                if opts.with_trading {
                                    if let Err(e) = merchant::handle_villager_interact(
                                        stream, opts, ds, act.entity_id,
                                    ).await {
                                        debug!("play uuid={} trade open failed ({e}), closing", profile.uuid);
                                        break;
                                    }
                                }
                                if opts.with_mobs {
                                    let _ = crate::mob_sync::handle_mob_interact(opts, ds, act.entity_id);
                                }
                                if opts.with_vehicles {
                                    if let Err(e) = crate::vehicle_sync::handle_interact(
                                        stream, opts, ds, &act,
                                    ).await {
                                        debug!("play uuid={} vehicle interact failed ({e}), closing", profile.uuid);
                                        break;
                                    }
                                }
                            }
                        }
                        Err(e) => debug!("play uuid={} bad interact packet: {e}", profile.uuid),
                    }
                }
            }
            Ok((id, payload)) if id == packets::PLAY_SET_CREATIVE_SLOT_C2S_ID => {
                // P117：创造槽写入是背包操作冲突，取消蓄饮（开关关时零变化）。
                // P128：同冲突取消拉弓（不消耗箭，与蓄饮开关独立）。
                if let Some(ds) = &opts.drops {
                    ds.cancel_pending_bow(opts.conn_id);
                    if opts.drink_hold {
                        ds.cancel_pending_drink(opts.conn_id);
                    }
                }
                // P104：Short + delimited Slot 双源确认布局（见 play_creative_slot 头）。
                // 开关关时零解析零发包（安全忽略）；畸形包只丢包不断线；写后回读单槽同步。
                if let Err(e) = creative_slot::handle_creative_slot_c2s(
                    stream,
                    opts,
                    &profile.uuid,
                    &payload,
                )
                .await
                {
                    debug!("play uuid={} creative slot sync failed ({e}), closing", profile.uuid);
                    break;
                }
            }
            Ok((id, payload)) if id == packets::PLAY_SELECT_TRADE_C2S_ID => {
                // P108 C2S 选交易（0x34，仅序号 VarInt）；开关关时安全忽略。
                if opts.with_trading {
                    match packets::decode_select_trade_c2s(&payload) {
                        Ok((slot, _)) => {
                            if let Some(ds) = &opts.drops {
                                if let Err(e) = merchant::handle_select_trade(stream, opts, ds, slot).await {
                                    debug!("play uuid={} select trade failed ({e}), closing", profile.uuid);
                                    break;
                                }
                            }
                        }
                        Err(e) => debug!("play uuid={} bad select_trade packet: {e}", profile.uuid),
                    }
                }
            }
            Ok((id, _)) if id == packets::PLAY_PUNCH_C2S_ID => {
                // 挥拳动画：只忽略不断线（无状态变化）。
                debug!(
                    "play uuid={} c2s id={id:#04x} ignored (no state change)",
                    profile.uuid
                );
            }
            Ok((id, payload)) if id == packets::PLAY_MOVE_VEHICLE_C2S_ID
                || id == packets::PLAY_PADDLE_BOAT_C2S_ID =>
            {
                // P107 双源确认的 C2S 0x22/0x23：本阶段只严格校验布局后安全忽略
                // （不据其改位置、不断线）；载具坐标由玩家移动包驱动（见 on_player_move）。
                let parsed = if id == packets::PLAY_MOVE_VEHICLE_C2S_ID {
                    packets::MoveVehicleC2s::decode_body(&payload).map(|_| ())
                } else {
                    packets::PaddleBoatC2s::decode_body(&payload).map(|_| ())
                };
                if let Err(e) = parsed {
                    debug!("play uuid={} bad vehicle c2s id={id:#04x}: {e}", profile.uuid);
                }
            }
            Ok((id, _)) if id == packets::PLAY_PUNCH_C2S_ID
                || id == packets::PLAY_SET_CREATIVE_SLOT_C2S_ID =>
            {
                // 挥拳/创造背包点选：P18 只忽略不断线（Slot 的 data component 需注册表驱动解码，
                // 误解析会错位整条 TCP 流），只忽略不断线已由单测覆盖。
                debug!(
                    "play uuid={} c2s id={id:#04x} ignored (no state change)",
                    profile.uuid
                );
            }
            Ok((id, payload)) if id == packets::PLAY_CLICK_CONTAINER_C2S_ID => {
                // P18.1 集装箱点击：服务端权威应用（拿起/放下/交换/Shift 搬运/数字键交换），
                // 之后必发全量同步——客户端预测与服务端不一致时回滚，永远不分叉。
                // P19：THROW（背包打开时按 Q）从点击槽扔（button 0=1 个，1=整栈；
                // 光标非空时原版无操作，只全量同步回滚预测）。
                match packets::decode_container_click(&payload) {
                    Ok((click, _)) => {
                        // P117：窗口操作冲突取消蓄饮（任何容器点击先摘 pending，
                        // 物品不消耗；开关关时零变化）。
                        // P128：同冲突取消拉弓（不消耗箭，与蓄饮开关独立）。
                        if let Some(ds) = &opts.drops {
                            ds.cancel_pending_bow(opts.conn_id);
                            if opts.drink_hold {
                                ds.cancel_pending_drink(opts.conn_id);
                            }
                        }
                        // P89：窗口 0 装备快照（穿脱盔甲/副手/主手内容变更即扇出）；
                        // 开关默认关，旧包流不变；其它窗口不快照、不扇出。
                        let equip_before = if opts.equipment
                            && click.container_id == packets::PLAYER_INVENTORY_WINDOW_ID
                        {
                            opts.drops.as_ref().and_then(|ds| {
                                ds.with_inventory(opts.conn_id, |inv| {
                                    let held_idx = inv.selected_slot_index();
                                    let mut v = Vec::with_capacity(6);
                                    v.push((held_idx, inv.protocol_slot(held_idx)));
                                    for &idx in &[5usize, 6, 7, 8, 45] {
                                        v.push((idx, inv.protocol_slot(idx)));
                                    }
                                    v
                                })
                            })
                        } else {
                            None
                        };
                        // P60: non-drag clicks reset this conn's drag paint state
                        // (vanilla resets quick-craft on any other click; both windows share it).
                        if click.click_type != packets::CLICK_QUICK_CRAFT {
                            if let Some(ds) = &opts.drops {
                                ds.drag_clear(opts.conn_id);
                            }
                        }
                        // P60: window-outside click (slot -999) drops the cursor stack
                        // on the ground (vanilla PICKUP-outside; left = whole stack,
                        // right = one). Previously a no-op that bounced the item
                        // back to the cursor.
                        if click.slot == packets::SLOT_CLICKED_OUTSIDE
                            && click.click_type == packets::CLICK_PICKUP
                        {
                            if let (Some(ds), Some(world)) = (opts.drops.as_ref(), mutable) {
                                // P77：窗外扔光标（含组分；光标组分随掉落带出）。
                                let dropped = ds
                                    .with_inventory(opts.conn_id, |inv| {
                                        match inv.cursor_with_components() {
                                            Some(stack) if stack.count > 0 => {
                                                let n =
                                                    if click.button == 1 { 1 } else { stack.count };
                                                inv.set_cursor_with_components(
                                                    if stack.count > n {
                                                        Some(mc_world::StackWithComponents {
                                                            count: stack.count - n,
                                                            ..stack.clone()
                                                        })
                                                    } else {
                                                        None
                                                    },
                                                );
                                                Some(mc_world::StackWithComponents {
                                                    count: n,
                                                    ..stack
                                                })
                                            }
                                            _ => None,
                                        }
                                    })
                                    .flatten();
                                if let Some(stack) = dropped {
                                    if let Err(e) = spawn_thrown_items_with_components(
                                        stream,
                                        opts,
                                        ds,
                                        world,
                                        last_pos,
                                        last_look,
                                        stack.item_id,
                                        stack.count,
                                        stack.potion,
                                        &stack.components,
                                        &stack.removed,
                                    )
                                    .await
                                    {
                                        debug!(
                                            "play uuid={} outside-drop spawn failed ({e}), closing",
                                            profile.uuid
                                        );
                                        break;
                                    }
                                }
                                if click.container_id == mc_world::crafting::CRAFT9_WINDOW_ID {
                                    if let Some(body) =
                                        craft9::build_craft9_content_body(ds, opts.conn_id)
                                    {
                                        if let Err(e) = write_packet_any(
                                            stream,
                                            packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID,
                                            &body,
                                            threshold,
                                        )
                                        .await
                                        {
                                            debug!("play uuid={} outside-drop sync failed ({e}), closing", profile.uuid);
                                            break;
                                        }
                                    }
                                } else if let Err(e) = send_full_inventory(stream, opts, ds).await {
                                    debug!(
                                        "play uuid={} outside-drop sync failed ({e}), closing",
                                        profile.uuid
                                    );
                                    break;
                                }
                                ds.save_inventory(opts.conn_id, &conn_user);
                            }
                            continue;
                        }
                        // P47：工作台窗口 1 走独立会话，绝不改写玩家背包窗口 0 的 2×2 语义。
                        if click.container_id == mc_world::crafting::CRAFT9_WINDOW_ID {
                            if let Some(ds) = &opts.drops {
                                // 真机排障：工作台每次点击记格子快照 + 配方命中（RUST_LOG=debug 才可见）。
                                debug!(
                                    "play uuid={} craft9 click win={} slot={} button={} type={} state={}",
                                    profile.uuid,
                                    click.container_id,
                                    click.slot,
                                    click.button,
                                    click.click_type,
                                    click.state_id
                                );
                                // P60 工作台 Q 扔东西：合成格整格扔出，背包槽走背包扔，
                                // 结果槽不动；扔完发掉落实体 + 全量同步（之前是 no-op 弹回）。
                                if click.click_type == packets::CLICK_THROW {
                                    if let (Some(ds), Some(world)) = (opts.drops.as_ref(), mutable)
                                    {
                                        // P77：背包槽扔带组分（`throw_from_index_full`）。
                                        let thrown = ds
                                            .with_craft9(opts.conn_id, |session| {
                                                if (1..=9).contains(&click.slot) {
                                                    craft9::throw_grid(
                                                        ds,
                                                        opts.conn_id,
                                                        session,
                                                        click.slot,
                                                        click.button,
                                                    )
                                                    .map(|(id, c)| mc_world::StackWithComponents {
                                                        item_id: id,
                                                        count: c,
                                                        potion: None,
                                                        components: Vec::new(),
                                                        removed: Vec::new(),
                                                    })
                                                } else if let Some(inv_idx) =
                                                    craft9::inv_slot(click.slot)
                                                {
                                                    ds.with_inventory(opts.conn_id, |inv| {
                                                        inv.throw_from_index_with_components(
                                                            inv_idx as usize,
                                                            click.button,
                                                        )
                                                    })
                                                    .flatten()
                                                } else {
                                                    None
                                                }
                                            })
                                            .flatten();
                                        if let Some(stack) = thrown {
                                            if let Err(e) = spawn_thrown_items_with_components(
                                                stream,
                                                opts,
                                                ds,
                                                world,
                                                last_pos,
                                                last_look,
                                                stack.item_id,
                                                stack.count,
                                                stack.potion,
                                                &stack.components,
                                                &stack.removed,
                                            )
                                            .await
                                            {
                                                debug!("play uuid={} craft9 throw spawn failed ({e}), closing", profile.uuid);
                                                break;
                                            }
                                        }
                                        if let Some(body) =
                                            craft9::build_craft9_content_body(ds, opts.conn_id)
                                        {
                                            if let Err(e) = write_packet_any(
                                                stream,
                                                packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID,
                                                &body,
                                                threshold,
                                            )
                                            .await
                                            {
                                                debug!("play uuid={} craft9 throw sync failed ({e}), closing", profile.uuid);
                                                break;
                                            }
                                        }
                                        ds.save_inventory(opts.conn_id, &conn_user);
                                    }
                                    continue;
                                }
                                // P61 审计：点前格子+光标快照（与下面的 after 对账，抓"发旧包"现行）。
                                let audit_before =
                                    ds.with_inventory(opts.conn_id, |inv| inv.cursor());
                                let audit_grid = ds.craft9_session(opts.conn_id).map(|s| s.grid);
                                if craft9::apply_click(ds, opts.conn_id, &click) {
                                    // P60: 拖拽起拖/加槽（button % 4 == 0/1）只累积不发包——vanilla
                                    // mid-drag 静默；此处若回旧快照会擦掉客户端的实时拖拽预览
                                    //（放下时闪一下的真凶）。落子（==2）才走下面的权威同步。
                                    if click.click_type == packets::CLICK_QUICK_CRAFT
                                        && click.button % 4 != 2
                                    {
                                        continue;
                                    }
                                    if let Some(body) =
                                        craft9::build_craft9_content_body(ds, opts.conn_id)
                                    {
                                        if let Err(e) = write_packet_any(
                                            stream,
                                            packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID,
                                            &body,
                                            threshold,
                                        )
                                        .await
                                        {
                                            debug!(
                                                "play uuid={} craft9 sync failed ({e}), closing",
                                                profile.uuid
                                            );
                                            break;
                                        }
                                    }
                                    ds.save_inventory(opts.conn_id, &conn_user);
                                    // P103：合成后产物入包/光标→槽时评估 inventory_changed。
                                    if opts.advancements {
                                        crate::advancements::notify_inventory(&opts.hub, ds, opts.conn_id);
                                    }
                                    if let Some(session) = ds.craft9_session(opts.conn_id) {
                                        let matched =
                                            mc_world::crafting::match_recipe_9(session.grid)
                                                .map(|r| r.name)
                                                .unwrap_or("<none>");
                                        let cursor_after = ds
                                            .with_inventory(opts.conn_id, |inv| inv.cursor())
                                            .unwrap_or(None);
                                        debug!(
                                            "play uuid={} craft9 before grid={:?} cursor={:?} after grid={:?} cursor={:?} match={}",
                                            profile.uuid, audit_grid, audit_before, session.grid, cursor_after, matched
                                        );
                                    } else {
                                        debug!(
                                            "play uuid={} craft9 click with NO session (clicks swallowed)",
                                            profile.uuid
                                        );
                                    }
                                } else {
                                    debug!(
                                        "play uuid={} craft9 apply_click=false (no session?)",
                                        profile.uuid
                                    );
                                }
                            }
                            continue;
                        }
                        // P96/P115：箱子窗口 6 走按 pos 共享的单 27 / 双 54 槽；
                        // 被扔栈交回现有掉落路径；变更的箱格另行单槽广播给其他
                        // 观看者（SetContainerSlot，见 chest 头注「观看者实时同步」）。
                        if click.container_id == chest::WINDOW_ID {
                            if let Some(ds) = &opts.drops {
                                let (handled, thrown, viewer_sync) =
                                    chest::apply_click_and_sync(ds, opts.conn_id, &click);
                                if handled {
                                    if let Some((item_id, count, potion)) = thrown {
                                        if let Some(world) = mutable {
                                            if let Err(e) = spawn_thrown_items_with_components(
                                                stream, opts, ds, world, last_pos, last_look,
                                                item_id, count, potion, &[], &[],
                                            )
                                            .await
                                            {
                                                debug!("play uuid={} chest throw spawn failed ({e}), closing", profile.uuid);
                                                break;
                                            }
                                        }
                                    }
                                    if let Some(body) = chest::build_chest_content_body(ds, opts.conn_id) {
                                        if let Err(e) = write_packet_any(
                                            stream,
                                            packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID,
                                            &body,
                                            threshold,
                                        )
                                        .await
                                        {
                                            debug!("play uuid={} chest sync failed ({e}), closing", profile.uuid);
                                            break;
                                        }
                                    }
                                    // P115：其他观看者逐人单槽同步（hub 排队，无 hub
                                    // 的旧入口无其他连接可投递，直接跳过）。
                                    if let Some(hub) = &opts.hub {
                                        for (viewer, pkt) in viewer_sync {
                                            hub.unicast(viewer, pkt.id, pkt.body);
                                        }
                                    }
                                    ds.save_inventory(opts.conn_id, &conn_user);
                                }
                            }
                            continue;
                        }
                        // P68：炉子窗口 3/4/5 走独立会话（取餐经验经 0x69 发放）。
                        if matches!(
                            click.container_id,
                            mc_world::furnace::WINDOW_FURNACE
                                | mc_world::furnace::WINDOW_BLAST
                                | mc_world::furnace::WINDOW_SMOKER
                        ) {
                            if let Some(ds) = &opts.drops {
                                debug!(
                                    "play uuid={} furnace click win={} slot={} button={} type={} state={}",
                                    profile.uuid, click.container_id, click.slot, click.button, click.click_type, click.state_id
                                );
                                let (handled, xp) = furnace::apply_click(ds, opts.conn_id, &click);
                                if handled {
                                    if let Some(body) =
                                        furnace::build_furnace_content_body(ds, opts.conn_id)
                                    {
                                        if let Err(e) = write_packet_any(
                                            stream,
                                            packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID,
                                            &body,
                                            threshold,
                                        )
                                        .await
                                        {
                                            debug!(
                                                "play uuid={} furnace sync failed ({e}), closing",
                                                profile.uuid
                                            );
                                            break;
                                        }
                                    }
                                    if xp > 0 {
                                        if let Err(e) = send_experience(stream, opts, ds).await {
                                            debug!("play uuid={} furnace xp sync failed ({e}), closing", profile.uuid);
                                            break;
                                        }
                                    }
                                    ds.save_inventory(opts.conn_id, &conn_user);
                                    if opts.advancements {
                                        crate::advancements::notify_inventory(&opts.hub, ds, opts.conn_id);
                                    }
                                }
                            }
                            continue;
                        }
                        // P67：切石机窗口 2 走独立会话。
                        if click.container_id == mc_world::stonecutting::WINDOW_ID {
                            if let Some(ds) = &opts.drops {
                                debug!(
                                    "play uuid={} stone click win={} slot={} button={} type={} state={}",
                                    profile.uuid, click.container_id, click.slot, click.button, click.click_type, click.state_id
                                );
                                if stone::apply_click(ds, opts.conn_id, &click) {
                                    if let Some(body) =
                                        stone::build_stone_content_body(ds, opts.conn_id)
                                    {
                                        if let Err(e) = write_packet_any(
                                            stream,
                                            packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID,
                                            &body,
                                            threshold,
                                        )
                                        .await
                                        {
                                            debug!(
                                                "play uuid={} stone sync failed ({e}), closing",
                                                profile.uuid
                                            );
                                            break;
                                        }
                                    }
                                    ds.save_inventory(opts.conn_id, &conn_user);
                                    if opts.advancements {
                                        crate::advancements::notify_inventory(&opts.hub, ds, opts.conn_id);
                                    }
                                }
                            }
                            continue;
                        }
                        // P69：酿造台窗口 7 / 锻造台窗口 8 走独立会话。
                        if click.container_id == mc_world::brewing::WINDOW_ID {
                            if let Some(ds) = &opts.drops {
                                debug!(
                                    "play uuid={} brew click win={} slot={} button={} type={} state={}",
                                    profile.uuid, click.container_id, click.slot, click.button, click.click_type, click.state_id
                                );
                                if brewing::apply_click(ds, opts.conn_id, &click) {
                                    if let Some(body) =
                                        brewing::build_brewing_content_body(ds, opts.conn_id)
                                    {
                                        if let Err(e) = write_packet_any(
                                            stream,
                                            packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID,
                                            &body,
                                            threshold,
                                        )
                                        .await
                                        {
                                            debug!(
                                                "play uuid={} brew sync failed ({e}), closing",
                                                profile.uuid
                                            );
                                            break;
                                        }
                                    }
                                    ds.save_inventory(opts.conn_id, &conn_user);
                                    if opts.advancements {
                                        crate::advancements::notify_inventory(&opts.hub, ds, opts.conn_id);
                                    }
                                }
                            }
                            continue;
                        }
                        if click.container_id == mc_world::smithing::WINDOW_ID {
                            if let Some(ds) = &opts.drops {
                                debug!(
                                    "play uuid={} smith click win={} slot={} button={} type={} state={}",
                                    profile.uuid, click.container_id, click.slot, click.button, click.click_type, click.state_id
                                );
                                if smithing::apply_click(ds, opts.conn_id, &click) {
                                    if let Some(body) =
                                        smithing::build_smithing_content_body(ds, opts.conn_id)
                                    {
                                        if let Err(e) = write_packet_any(
                                            stream,
                                            packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID,
                                            &body,
                                            threshold,
                                        )
                                        .await
                                        {
                                            debug!(
                                                "play uuid={} smith sync failed ({e}), closing",
                                                profile.uuid
                                            );
                                            break;
                                        }
                                    }
                                    ds.save_inventory(opts.conn_id, &conn_user);
                                    if opts.advancements {
                                        crate::advancements::notify_inventory(&opts.hub, ds, opts.conn_id);
                                    }
                                }
                            }
                            continue;
                        }
                        // P106：附魔台窗口 13 走独立会话（取结果扣经验后补 0x69）。
                        // 开关关闭时不接管，落到下面「非玩家窗口忽略」原样路径。
                        if opts.enchant_table && click.container_id == mc_world::enchanting::WINDOW_ID {
                            if let Some(ds) = &opts.drops {
                                debug!(
                                    "play uuid={} enchant click win={} slot={} button={} type={} state={}",
                                    profile.uuid, click.container_id, click.slot, click.button,
                                    click.click_type, click.state_id
                                );
                                // P113：点击前按当前世界刷新书架 power（书架增删后
                                // 预览与取走同口径）；无世界时保留会话快照。
                                if let Some(world) = mutable {
                                    ds.refresh_enchant_power_from_world(opts.conn_id, world);
                                }
                                let (handled, xp) = enchanting::apply_click(ds, opts.conn_id, &click);
                                if handled {
                                    if let Some(body) =
                                        enchanting::build_enchant_content_body(ds, opts.conn_id)
                                    {
                                        if let Err(e) = write_packet_any(
                                            stream,
                                            packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID,
                                            &body,
                                            threshold,
                                        )
                                        .await
                                        {
                                            debug!("play uuid={} enchant sync failed ({e}), closing", profile.uuid);
                                            break;
                                        }
                                    }
                                    // P118：内容之后差分发变化的 ContainerData 属性
                                    // （输入/青金石/power/经验变化一并捕获，与预览同源重算）。
                                    if let Err(e) =
                                        write_enchant_data_diff(stream, opts, ds).await
                                    {
                                        debug!("play uuid={} enchant container-data sync failed ({e}), closing", profile.uuid);
                                        break;
                                    }
                                    if xp {
                                        if let Err(e) = send_experience(stream, opts, ds).await {
                                            debug!("play uuid={} enchant xp sync failed ({e}), closing", profile.uuid);
                                            break;
                                        }
                                    }
                                    ds.save_inventory(opts.conn_id, &conn_user);
                                }
                            }
                            continue;
                        }
                        // P127：铁砧窗口 10 走独立会话（取结果扣经验后补 0x69，
                        // 与附魔台同形态；无 0x13 差分，预览以全量 0x12 为权威）。
                        // 开关关闭时不接管，落到下面原样路径（非窗口 0 忽略）。
                        if opts.anvil_repair && click.container_id == mc_world::anvil::WINDOW_ID {
                            if let Some(ds) = &opts.drops {
                                debug!(
                                    "play uuid={} anvil click win={} slot={} button={} type={} state={}",
                                    profile.uuid, click.container_id, click.slot, click.button,
                                    click.click_type, click.state_id
                                );
                                let (handled, xp) = anvil::apply_click(ds, opts.conn_id, &click);
                                if handled {
                                    if let Some(body) =
                                        anvil::build_anvil_content_body(ds, opts.conn_id)
                                    {
                                        if let Err(e) = write_packet_any(
                                            stream,
                                            packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID,
                                            &body,
                                            threshold,
                                        )
                                        .await
                                        {
                                            debug!("play uuid={} anvil sync failed ({e}), closing", profile.uuid);
                                            break;
                                        }
                                    }
                                    if xp {
                                        if let Err(e) = send_experience(stream, opts, ds).await {
                                            debug!("play uuid={} anvil xp sync failed ({e}), closing", profile.uuid);
                                            break;
                                        }
                                    }
                                    ds.save_inventory(opts.conn_id, &conn_user);
                                }
                            }
                            continue;
                        }
                        let mut thrown = None;
                        if click.container_id != packets::PLAYER_INVENTORY_WINDOW_ID {
                            debug!(
                                "play uuid={} click non-player window {} ignored",
                                profile.uuid, click.container_id
                            );
                        } else if click.slot == mc_world::crafting::RESULT_SLOT as i16 {
                            // P56 / 26.3 jar `InventoryMenu.RESULT_SLOT=0`、`ResultSlot.mayPlace()==false`：
                            // 结果槽由服务端权威判定配方，只能 PICKUP / SHIFT / SWAP；其它点击
                            // （含 THROW / PICKUP_ALL）一律无操作，永远不能手放东西进槽 0。
                            if let Some(ds) = &opts.drops {
                                ds.with_inventory(opts.conn_id, |inv| match click.click_type {
                                    packets::CLICK_QUICK_MOVE => {
                                        // jar `AbstractContainerMenu.doClick` QUICK_MOVE 循环：
                                        // 结果入包后重算，直到原料耗尽/背包满。
                                        inv.craft_result_quick_move();
                                    }
                                    packets::CLICK_SWAP => {
                                        // jar SWAP 分支：button 0..=8 空快捷栏 / 40 副手。
                                        inv.craft_result_swap(click.button);
                                    }
                                    packets::CLICK_PICKUP => {
                                        inv.craft_result(click.button);
                                    }
                                    _ => {}
                                });
                            }
                        } else if click.click_type == packets::CLICK_QUICK_CRAFT {
                            // P60 drag paint on window 0 (three-step start/add/end).
                            // Mid-drag accumulates silently like vanilla; syncing here
                            // would wipe the client's live drag preview = flicker.
                            if let Some(ds) = &opts.drops {
                                handle_drag_w0(ds, opts.conn_id, &click);
                                if click.button % 4 != 2 {
                                    continue;
                                }
                            }
                        } else if click.click_type == packets::CLICK_PICKUP_ALL {
                            // P60 double-click collect on window 0.
                            if let Some(ds) = &opts.drops {
                                ds.with_inventory(opts.conn_id, |inv| {
                                    inv.collect_all(click.slot);
                                });
                            }
                        } else if click.click_type == packets::CLICK_CLONE {
                            // Survival has no clone action (creative only).
                        } else if click.click_type == packets::CLICK_QUICK_MOVE
                            && (1..=4).contains(&click.slot)
                        {
                            // P56 / 26.3 jar `InventoryMenu.quickMoveStack`：合成格 1..=4 的
                            // SHIFT 调 `moveItemStackTo(stack, 9, 45, false)` 搬进背包。
                            if let Some(ds) = &opts.drops {
                                ds.with_inventory(opts.conn_id, |inv| {
                                    inv.quick_move_grid_slot(click.slot);
                                });
                            }
                        } else if let Some(ds) = &opts.drops {
                            // P61 审计：点前光标+目标槽快照（与同步后对账）。
                            let audit_before = ds.with_inventory(opts.conn_id, |inv| {
                                (
                                    inv.cursor(),
                                    if (0..46).contains(&click.slot) {
                                        inv.get(click.slot as usize)
                                    } else {
                                        None
                                    },
                                )
                            });
                            if click.click_type == packets::CLICK_THROW {
                                thrown = ds
                                    .with_inventory(opts.conn_id, |inv| {
                                        inv.throw_from_slot_with_components(
                                            click.slot,
                                            click.button,
                                        )
                                    })
                                    .flatten();
                            } else {
                                ds.with_inventory(opts.conn_id, |inv| {
                                    inv.apply_click(click.slot, click.button, click.click_type)
                                });
                            }
                            let audit_after = ds.with_inventory(opts.conn_id, |inv| {
                                (
                                    inv.cursor(),
                                    if (0..46).contains(&click.slot) {
                                        inv.get(click.slot as usize)
                                    } else {
                                        None
                                    },
                                )
                            });
                            debug!(
                                "play uuid={} w0 click win={} slot={} button={} type={} state={} before={:?} after={:?}",
                                profile.uuid,
                                click.container_id,
                                click.slot,
                                click.button,
                                click.click_type,
                                click.state_id,
                                audit_before,
                                audit_after
                            );
                        }
                        if let Some(stack) = thrown {
                            if let (Some(ds), Some(world)) = (opts.drops.as_ref(), mutable) {
                                if let Err(e) = spawn_thrown_items_with_components(
                                    stream,
                                    opts,
                                    ds,
                                    world,
                                    last_pos,
                                    last_look,
                                    stack.item_id,
                                    stack.count,
                                    stack.potion,
                                    &stack.components,
                                    &stack.removed,
                                )
                                .await
                                {
                                    debug!(
                                        "play uuid={} throw spawn failed ({e}), closing",
                                        profile.uuid
                                    );
                                    break;
                                }
                            }
                        }
                        if let Some(ds) = &opts.drops {
                            if let Err(e) = send_full_inventory(stream, opts, ds).await {
                                debug!(
                                    "play uuid={} click sync failed ({e}), closing",
                                    profile.uuid
                                );
                                break;
                            }
                            // P89：窗口 0 穿脱盔甲/副手/主手内容变更即视距扇出
                            //（单槽单包，含空清零；开关默认关，旧包流不变）。
                            if let Some(before) = equip_before {
                                if let Some(hub) = &opts.hub {
                                    let after_opt = ds.with_inventory(opts.conn_id, |inv| {
                                        let held_idx = inv.selected_slot_index();
                                        let mut v = Vec::with_capacity(6);
                                        v.push((held_idx, inv.protocol_slot(held_idx)));
                                        for &idx in &[5usize, 6, 7, 8, 45] {
                                            v.push((idx, inv.protocol_slot(idx)));
                                        }
                                        v
                                    });
                                    if let Some(after) = after_opt {
                                        for ((idx_b, slot_b), (idx_a, slot_a)) in
                                            before.into_iter().zip(after.into_iter())
                                        {
                                            if idx_b != idx_a || slot_b != slot_a {
                                                crate::equipment::broadcast_inv_change(
                                                    hub,
                                                    ds,
                                                    opts.conn_id,
                                                    idx_a,
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                            ds.save_inventory(opts.conn_id, &conn_user);
                            // P103：窗口 0 点击入包后评估 inventory_changed（2×2 合成等）。
                            if opts.advancements {
                                crate::advancements::notify_inventory(&opts.hub, ds, opts.conn_id);
                            }
                        }
                    }
                    Err(e) => debug!("play uuid={} bad container click: {e}", profile.uuid),
                }
            }
            Ok((id, payload)) if id == packets::PLAY_PLACE_RECIPE_C2S_ID => {
                // P98 place_recipe（C2S 0x27）：点配方书条目 → 服务端权威真填
                // （窗口 0 的 2×2 / 窗口 1 工作台会话 3×3），料不足回幽灵包
                // 0x40 再同步；开关跟随 recipe_book（关时 Join 不发 Add，忽略）。
                match packets::PlaceRecipe::decode_body(&payload) {
                    Ok((packet, _used)) => {
                        if !opts.recipe_book {
                            debug!("play uuid={} place_recipe ignored (recipe_book off)", profile.uuid);
                        } else if let Some(ds) = &opts.drops {
                            let outcome =
                                place_recipe::apply_place_recipe(ds, opts.conn_id, &packet);
                            match outcome {
                                place_recipe::PlaceRecipeOutcome::Ignored => {
                                    debug!(
                                        "play uuid={} place_recipe ignored win={} recipe={} max={}",
                                        profile.uuid,
                                        packet.container_id,
                                        packet.recipe_display_id,
                                        packet.use_max_items
                                    );
                                }
                                place_recipe::PlaceRecipeOutcome::Filled
                                | place_recipe::PlaceRecipeOutcome::Ghost => {
                                    if outcome == place_recipe::PlaceRecipeOutcome::Ghost {
                                        if let Some(display) =
                                            crate::recipe_book::recipe_display_for_id(
                                                packet.recipe_display_id,
                                            )
                                        {
                                            let mut body = Vec::new();
                                            packets::PlaceGhostRecipe {
                                                container_id: packet.container_id,
                                                display,
                                            }
                                            .encode_body(&mut body);
                                            if let Err(e) = write_packet_any(
                                                stream,
                                                packets::PLAY_PLACE_GHOST_RECIPE_S2C_ID,
                                                &body,
                                                threshold,
                                            )
                                            .await
                                            {
                                                debug!("play uuid={} place ghost sync failed ({e}), closing", profile.uuid);
                                                break;
                                            }
                                        }
                                    }
                                    let sync = if packet.container_id
                                        == mc_world::crafting::CRAFT9_WINDOW_ID
                                    {
                                        match craft9::build_craft9_content_body(ds, opts.conn_id) {
                                            Some(body) => {
                                                if let Err(e) = write_packet_any(
                                                    stream,
                                                    packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID,
                                                    &body,
                                                    threshold,
                                                )
                                                .await
                                                {
                                                    debug!("play uuid={} place_recipe craft9 sync failed ({e}), closing", profile.uuid);
                                                    break;
                                                }
                                                true
                                            }
                                            None => false,
                                        }
                                    } else if let Err(e) =
                                        send_full_inventory(stream, opts, ds).await
                                    {
                                        debug!("play uuid={} place_recipe inventory sync failed ({e}), closing", profile.uuid);
                                        break;
                                    } else {
                                        true
                                    };
                                    if sync {
                                        ds.save_inventory(opts.conn_id, &conn_user);
                                    }
                                }
                            }
                        }
                    }
                    Err(e) => debug!("play uuid={} bad place_recipe: {e}", profile.uuid),
                }
            }
            Ok((id, payload)) if id == packets::PLAY_CONTAINER_BUTTON_CLICK_C2S_ID => {
                // P67 切石机选配方：button = 候选下标；之后发窗口 2 全量。
                // P113 附魔选行：同包型、button = 候选行号 0..=2（窗口 13，
                // 开关关时忽略）；刷新 power 后全量回窗 13（与切石机同序）。
                match packets::decode_container_button_click(&payload) {
                    Ok((btn, _)) => {
                        if opts.enchant_table
                            && btn.container_id == mc_world::enchanting::WINDOW_ID
                        {
                            if let Some(ds) = &opts.drops {
                                if let Some(world) = mutable {
                                    ds.refresh_enchant_power_from_world(opts.conn_id, world);
                                }
                                if enchanting::apply_button(ds, opts.conn_id, btn.button) {
                                    if let Some(body) =
                                        enchanting::build_enchant_content_body(ds, opts.conn_id)
                                    {
                                        if let Err(e) = write_packet_any(
                                            stream,
                                            packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID,
                                            &body,
                                            threshold,
                                        )
                                        .await
                                        {
                                            debug!("play uuid={} enchant button sync failed ({e}), closing", profile.uuid);
                                            break;
                                        }
                                    }
                                    // P118：选行后差分（选行本身不改变 10 属性；
                                    // power 刷新若改变候选则在此一并发出）。
                                    if let Err(e) =
                                        write_enchant_data_diff(stream, opts, ds).await
                                    {
                                        debug!("play uuid={} enchant button container-data sync failed ({e}), closing", profile.uuid);
                                        break;
                                    }
                                }
                            }
                        } else if btn.container_id == mc_world::stonecutting::WINDOW_ID {
                            if let Some(ds) = &opts.drops {
                                if stone::apply_button(ds, opts.conn_id, btn.button) {
                                    if let Some(body) =
                                        stone::build_stone_content_body(ds, opts.conn_id)
                                    {
                                        if let Err(e) = write_packet_any(
                                            stream,
                                            packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID,
                                            &body,
                                            threshold,
                                        )
                                        .await
                                        {
                                            debug!("play uuid={} stone button sync failed ({e}), closing", profile.uuid);
                                            break;
                                        }
                                    }
                                    ds.save_inventory(opts.conn_id, &conn_user);
                                }
                            }
                        }
                    }
                    Err(e) => debug!("play uuid={} bad button click: {e}", profile.uuid),
                }
            }
            Ok((id, payload)) if id == packets::PLAY_CLOSE_CONTAINER_C2S_ID => {
                // P96：C2S 关闭容器（19，包体仅 VarInt window_id）。只清观看关系，
                // 27 槽内容按坐标留存（重开仍见）；未知/截断包只忽略，不断线。
                // P127：窗口 10 关窗 = 两槽退回背包/光标（退不下则留回会话，
                // 见 anvil::close_anvil_gui 头注）；退料后刷背包全量让客户端
                // 立刻看见回包物品，随后落盘。开关关时什么都不做。
                if let Ok((window_id, _)) = packets::decode_close_container(&payload) {
                    if window_id == chest::WINDOW_ID {
                        if let Some(ds) = &opts.drops {
                            // P126：窗口 6 双 kind 共用——两种观看登记互斥，
                            // 各关各自的（对方无登记时 no-op），关窗即落盘
                            //（末影只清观看、不删异空间，见 ender_chest close）。
                            ds.close_chest(opts.conn_id);
                            ds.close_ender_chest(opts.conn_id);
                        }
                    } else if opts.anvil_repair
                        && window_id == mc_world::anvil::WINDOW_ID
                    {
                        if let Some(ds) = &opts.drops {
                            if anvil::close_anvil_gui(ds, opts.conn_id) {
                                if let Err(e) =
                                    send_full_inventory(stream, opts, ds).await
                                {
                                    debug!("play uuid={} anvil close sync failed ({e}), closing", profile.uuid);
                                    break;
                                }
                                ds.save_inventory(opts.conn_id, &conn_user);
                            }
                        }
                    }
                }
            }
            Ok((id, payload)) if id == packets::PLAY_CLIENT_COMMAND_C2S_ID => {
                // P62 死亡界面 Respawn 按钮：action 0 = perform_respawn。
                // 之前掉进未知包忽略分支 = 点了毫无反应、卡死在死亡界面。
                // P62.1：客户端收到 Respawn 后重建关卡并停在“加载地形中”，
                // 必须按 Join 同序重发视距区块（Center→GameEvent→Batch→Position），
                // 否则复活包到了也出不来。
                match packets::decode_client_command(&payload) {
                    Ok((action, _)) if action == packets::CLIENT_COMMAND_RESPAWN => {
                        if let (Some(ds), Some(mw)) = (opts.drops.as_ref(), mutable) {
                            if let Some(prep) = ds.respawn_prepare(opts.conn_id, mw) {
                                // P86：死亡一次下发 AwardStats（CUSTOM Deaths(32)+1，给本人；
                                // 开关默认关，旧包流不变；经 hub 队列，loop 尾与掉落一起排空）。
                                if opts.award_stats {
                                    if let Some(hub) = &opts.hub {
                                        hub.unicast(
                                            opts.conn_id,
                                            packets::PLAY_AWARD_STATS_S2C_ID,
                                            crate::broadcast::BroadcastHub::death_award_body(),
                                        );
                                    }
                                }
                                // P103：死亡评估 entity_killed_player（adventure/root
                                // killed_by_something；无凶手归因偏差见 advancements 模块头）。
                                if opts.advancements {
                                    crate::advancements::notify_death(&opts.hub, ds, opts.conn_id);
                                }
                                let spawn_f = (
                                    prep.spawn.0 as f64 + 0.5,
                                    prep.spawn.1 as f64,
                                    prep.spawn.2 as f64 + 0.5,
                                );
                                // 1. Respawn S2C：客户端退出死亡界面。
                                let mut body = build_respawn_body(prep.gamemode);
                                if let Err(e) = write_packet_any(
                                    stream,
                                    packets::PLAY_RESPAWN_S2C_ID,
                                    &body,
                                    threshold,
                                )
                                .await
                                {
                                    debug!(
                                        "play uuid={} respawn send failed ({e}), closing",
                                        profile.uuid
                                    );
                                    break;
                                }
                                // 2. 视距重置到出生点并全量重发（Join 同序）。
                                let center = ChunkView::chunk_of_block(spawn_f.0, spawn_f.2)
                                    .unwrap_or_else(|| view.center());
                                view = ChunkView::new(center, view.radius());
                                pending_view = None;
                                body.clear();
                                packets::SetCenterChunk {
                                    chunk_x: center.0,
                                    chunk_z: center.1,
                                }
                                .encode_body(&mut body);
                                if let Err(e) = write_packet_any(
                                    stream,
                                    packets::PLAY_SET_CENTER_CHUNK_ID,
                                    &body,
                                    threshold,
                                )
                                .await
                                {
                                    debug!(
                                        "play uuid={} respawn center failed ({e}), closing",
                                        profile.uuid
                                    );
                                    break;
                                }
                                let update = view.plan(center);
                                body.clear();
                                packets::encode_game_event_level_chunks_load_start(&mut body);
                                if let Err(e) = write_packet_any(
                                    stream,
                                    packets::PLAY_GAME_EVENT_ID,
                                    &body,
                                    threshold,
                                )
                                .await
                                {
                                    debug!(
                                        "play uuid={} respawn gameevent failed ({e}), closing",
                                        profile.uuid
                                    );
                                    break;
                                }
                                if let Err(e) = send_chunk_batch(
                                    stream,
                                    world,
                                    &update.add,
                                    threshold,
                                    cache,
                                    mutable,
                                )
                                .await
                                {
                                    debug!(
                                        "play uuid={} respawn chunks failed ({e}), closing",
                                        profile.uuid
                                    );
                                    break;
                                }
                                // 3. 回出生点 + 空包 + 满血（直写，保证在区块包之后）。
                                body.clear();
                                packets::PlayerPositionSync {
                                    teleport_id: prep.teleport_id,
                                    x: spawn_f.0,
                                    y: spawn_f.1,
                                    z: spawn_f.2,
                                    delta_x: 0.0,
                                    delta_y: 0.0,
                                    delta_z: 0.0,
                                    yaw: 0.0,
                                    pitch: 0.0,
                                    relatives: 0,
                                }
                                .encode_body(&mut body);
                                if let Err(e) = write_packet_any(
                                    stream,
                                    packets::PLAY_PLAYER_POSITION_SYNC_ID,
                                    &body,
                                    threshold,
                                )
                                .await
                                {
                                    debug!(
                                        "play uuid={} respawn pos failed ({e}), closing",
                                        profile.uuid
                                    );
                                    break;
                                }
                                if let Err(e) = send_full_inventory(stream, opts, ds).await {
                                    debug!(
                                        "play uuid={} respawn content failed ({e}), closing",
                                        profile.uuid
                                    );
                                    break;
                                }
                                if let Err(e) =
                                    send_set_health(stream, opts, ds, opts.conn_id).await
                                {
                                    debug!(
                                        "play uuid={} respawn health failed ({e}), closing",
                                        profile.uuid
                                    );
                                    break;
                                }
                                // P88：重生提示音（SoundEffect levelup 一次；开关默认关，
                                // 旧包流不变；直写本人，与 Join 同音；传送路径只有此处）。
                                if opts.sound_particles {
                                    let body = crate::sound_particles::respawn_sound_body(spawn_f);
                                    if let Err(e) = write_packet_any(
                                        stream,
                                        packets::PLAY_SOUND_EFFECT_S2C_ID,
                                        &body,
                                        threshold,
                                    )
                                    .await
                                    {
                                        debug!(
                                            "play uuid={} respawn sound failed ({e}), closing",
                                            profile.uuid
                                        );
                                        break;
                                    }
                                }
                                // 4. 掉落实体经 hub 广播（自己+视者；loop 尾 drain_outbox 排空，
                                // 天然排在区块/位置包之后）。
                                ds.respawn_spawn_drops(
                                    opts.conn_id,
                                    mw,
                                    prep.items,
                                    prep.death_pos,
                                );
                                last_pos = spawn_f;
                                fall_peak_y = spawn_f.1;
                                was_on_ground = true;
                                debug!("play uuid={} respawned (button)", profile.uuid);
                                ds.save_inventory(opts.conn_id, &conn_user);
                            }
                        }
                    }
                    Ok((action, _)) => {
                        debug!(
                            "play uuid={} client_command action={action} ignored",
                            profile.uuid
                        );
                    }
                    Err(e) => debug!("play uuid={} bad client_command: {e}", profile.uuid),
                }
            }
            Ok((id, payload)) if id == packets::PLAY_CHAT_COMMAND_C2S_ID => {
                // P95 命令真执行（logic 任务调用权威路径；开关关时仍安全忽略，不断线）。
                // 畸形整包拒绝：解码失败/尾巴字节只记日志，绝不 break 断线。
                if opts.command_execute {
                    match packets::ChatCommand::decode_body(&payload) {
                        Ok((cmd, used)) if used == payload.len() => {
                            if let Err(e) = command_exec::handle_chat_command(
                                stream, opts, &conn_user, &cmd.command,
                            )
                            .await
                            {
                                debug!("play uuid={} chat_command exec failed ({e}), closing", profile.uuid);
                                break;
                            }
                        }
                        Ok((_, used)) => {
                            debug!(
                                "play uuid={} bad chat_command trailing bytes used={used} len={}",
                                profile.uuid,
                                payload.len()
                            );
                        }
                        Err(e) => debug!("play uuid={} bad chat_command: {e}", profile.uuid),
                    }
                } else {
                    debug!("play uuid={} c2s chat_command ignored (command_execute off)", profile.uuid);
                }
            }
            Ok((id, payload)) if id == packets::PLAY_COMMAND_SUGGESTION_C2S_ID => {
                // P95 补全响应（同上：开关关忽略，畸形整包拒绝不断线）。
                if opts.command_execute {
                    match packets::CommandSuggestionRequest::decode_body(&payload) {
                        Ok((req, used)) if used == payload.len() => {
                            if let Err(e) =
                                command_exec::handle_suggestion_request(stream, opts, &req).await
                            {
                                debug!("play uuid={} command_suggestion failed ({e}), closing", profile.uuid);
                                break;
                            }
                        }
                        Ok((_, used)) => {
                            debug!(
                                "play uuid={} bad command_suggestion trailing bytes used={used} len={}",
                                profile.uuid,
                                payload.len()
                            );
                        }
                        Err(e) => debug!("play uuid={} bad command_suggestion: {e}", profile.uuid),
                    }
                } else {
                    debug!("play uuid={} c2s command_suggestion ignored (command_execute off)", profile.uuid);
                }
            }
            Ok((id, payload)) if id == packets::PLAY_CHAT_C2S_ID => {
                // P97 玩家聊天闭环（路径 B）：C2S `chat` 解析 → 校验 → 节流 →
                // SystemChat `"<名字> 文本"` 全服广播（见 play_player_chat.rs
                // 文件头方案结论）。畸形/非法文本整包拒绝、永不断线（沿用本
                // play_loop 的坏包只 debug/warn 口径）；开关关时与既有行为
                // 一样安全忽略。节流间隔取 hub 的 chat_min_interval（默认
                // 1000ms，同 /api/say 口径），作用域为本连接（per-conn），
                // 不与 admin say 互顶。签名/timestamp/salt 只解析不验签
                // （离线无 session 密钥，理由见 codec 文件头）。
                if !opts.player_chat {
                    debug!("play uuid={} chat ignored (player_chat off)", profile.uuid);
                } else {
                    match packets::ChatMessageC2S::decode_body(&payload) {
                        Ok((msg, _)) if crate::broadcast::player_chat_text_valid(&msg.message) => {
                            if let Some(hub) = &opts.hub {
                                let min_ms = hub.chat_min_interval_ms();
                                let throttled = min_ms > 0
                                    && last_player_chat
                                        .map(|t| t.elapsed() < Duration::from_millis(min_ms))
                                        .unwrap_or(false);
                                if throttled {
                                    debug!("play uuid={} chat throttled (<{min_ms}ms)", profile.uuid);
                                } else {
                                    last_player_chat = Some(Instant::now());
                                    crate::broadcast::broadcast_player_chat(hub, &profile.username, &msg.message);
                                    info!(
                                        "play chat uuid={} name={} chars={}",
                                        profile.uuid,
                                        profile.username,
                                        msg.message.chars().count()
                                    );
                                }
                            } else {
                                debug!("play uuid={} chat dropped (no hub)", profile.uuid);
                            }
                        }
                        Ok((msg, _)) => {
                            if last_chat_warn.map(|t| t.elapsed() >= Duration::from_secs(5)).unwrap_or(true) {
                                warn!(
                                    "play uuid={} bad chat text (len={} chars, slash={}) dropped",
                                    profile.uuid,
                                    msg.message.chars().count(),
                                    msg.message.starts_with('/')
                                );
                                last_chat_warn = Some(Instant::now());
                            }
                        }
                        Err(e) => {
                            if last_chat_warn.map(|t| t.elapsed() >= Duration::from_secs(5)).unwrap_or(true) {
                                warn!("play uuid={} bad chat packet len={} dropped: {e}", profile.uuid, payload.len());
                                last_chat_warn = Some(Instant::now());
                            }
                        }
                    }
                }
            }
            Ok((id, payload)) => {
                debug!(
                    "play uuid={} c2s id={id:#04x} len={} (ignored)",
                    profile.uuid,
                    payload.len()
                );
            }
            Err(e) if e.kind() == io::ErrorKind::TimedOut => {
                if last_seen.elapsed() > Duration::from_secs(15) {
                    warn!("play uuid={} keepalive timeout >15s without echo, kicking (disconnect event -> ECS)", profile.uuid);
                    // 退出循环后由 enter_play_with_options 统一发 Disconnect；
                    // ECS 的删除点会与 15s timeout 去重，online 只减一次。
                    break;
                }
                seq += 1;
                let mut body = Vec::new();
                packets::KeepAliveS2C(seq).encode_body(&mut body);
                if let Err(e) =
                    write_packet_any(stream, packets::PLAY_KEEPALIVE_S2C_ID, &body, threshold).await
                {
                    debug!(
                        "play uuid={} keepalive resend failed ({e}), closing",
                        profile.uuid
                    );
                    break;
                }
                last_keepalive = Instant::now();
                // P99：同首跳口径记重发时刻（15s 超时踢出路径不变）。
                if opts.player_info {
                    if let Some(hub) = &opts.hub {
                        crate::player_info::note_keepalive_sent(hub, opts.conn_id, seq, last_keepalive);
                    }
                }
            }
            Err(e) => {
                debug!("play uuid={} closed ({e})", profile.uuid);
                break;
            }
        }
        // 节流窗口由每个收到的包也检查一次（读超时分支是玩家停住不动时的兜底节拍）。
        // 放在掉落 tick 之前，保证区块包先于同 tick 的实体包到达。
        if let Err(e) = maybe_flush_view(
            stream,
            profile,
            opts,
            &mut view,
            world,
            cache,
            mutable,
            &mut pending_view,
            false,
        )
        .await
        {
            debug!(
                "play uuid={} view flush failed ({e}), closing",
                profile.uuid
            );
            break;
        }
        // 包流不断时也按 50ms 节拍跑连接侧同步（拾取/视距），防止读超时分支饿死。
        // 物理 tick 不在这里：全服唯一 ticker 独立运行，不随连接数翻倍。
        if last_drop_tick.elapsed() >= Duration::from_millis(50) {
            if let Some(ds) = &opts.drops {
                if let Err(e) = tick_drops(stream, opts, ds, &conn_user, last_pos, &view).await {
                    debug!("play uuid={} drop sync failed ({e}), closing", profile.uuid);
                    break;
                }
            }
            last_drop_tick = Instant::now();
        }
        // P43：包流不断时也按同节拍同步玩家实体视距（读超时分支是兜底）。
        if opts.player_visibility {
            if let Some(hub) = &opts.hub {
                crate::player_visibility::sync_viewer(hub, opts.conn_id);
            }
        }
        // P21：同节拍排空广播队列（其它玩家的编辑/掉落），再回读循环。
        if let Err(e) = drain_outbox(stream, opts, &outbox).await {
            debug!(
                "play uuid={} outbox drain failed ({e}), closing",
                profile.uuid
            );
            break;
        }
    }
    Ok(())
}
