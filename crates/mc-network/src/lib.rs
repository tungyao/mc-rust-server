//! mc-network: tokio 监听 + 包收发，只兼容26.3/777
//! 模块上限200行：config/framing/handshake_route/status_route/login_route
pub mod advancements;
pub mod advancements_data;
pub mod broadcast;
pub mod chunk_cache;
pub mod chunk_view;
pub mod commands;
pub mod config;
pub mod drop_state;
pub mod equipment;
pub mod explode; // P110：Explode 0x24 最小触发（后台入口）
pub mod fluid_sync;
pub mod framing;
pub mod handshake_route;
pub mod lingering_sync; // P123：区域效果云连接侧差集同步（池在 drop_state::lingering）
pub mod login_route;
pub mod mob_sync; // P102：生物连接侧差集同步 + 攻击结算（池在 mc-world::mob / drop_state::mob）
pub mod projectile_sync; // P125：箭连接侧差集同步（池在 drop_state::projectile，不落盘）
pub mod play_events;
pub mod player_abilities;
pub mod player_info;
pub mod player_visibility;
pub mod potion_effects;
pub mod recipe_book;
pub mod scoreboard;
pub mod socket_ecs;
pub mod sound_particles;
pub mod vehicle_sync; // P107：载具连接侧同步（SetPassengers/MoveVehicle，池复用生物池）
pub mod status_route;
pub mod tab_team;
mod timer_spec;

pub use broadcast::{ChatLogEntry, GameMode, OnlineEntry, PlayerEntityState, ADMIN_KICK_PACKET_ID, BroadcastHub, QueuedPacket, DEFAULT_CHAT_LOG_CAPACITY, DEFAULT_CHAT_MIN_INTERVAL_MS, announce_join, announce_quit, broadcast_player_chat, broadcast_weather, broadcast_weather_levels, broadcast_weather_transition, weather_bodies, weather_bodies_at, weather_level_bodies, weather_transition_bodies};
pub use chunk_cache::{
    encode_chunk_data_body, encode_chunk_data_body_mutable, ChunkCache, ChunkCacheStats,
    DEFAULT_CHUNK_CACHE_CAPACITY,
};
pub use chunk_view::{
    clamp_view_radius, view_chunk_count, ChunkView, ChunkViewUpdate, MAX_VIEW_RADIUS,
    MIN_VIEW_RADIUS, PLAY_VIEW_CHUNK_COUNT, PLAY_VIEW_RADIUS,
};
pub use commands::{commands_body, commands_tree, COMMANDS_LITERAL_NAMES, COMMANDS_NODE_COUNT};
pub use config::{DEFAULT_JOURNAL_KEEP, NetConfig, STATUS_MAX_PLAYERS, STATUS_MOTD};
pub use mc_world::world_time::{WorldTimeState, Weather as WorldWeather, TICKS_PER_DAY};
pub use drop_state::{
    enchant_code, gamemode_code, stat_name, DropState, MobSyncedState, FIRST_DROP_ENTITY_ID,
    PLAYER_ENTITY_ID, STARTER_STONE_COUNT,
};
pub use fluid_sync::{FluidState, FLUID_TICK_MS, MAX_TASKS_PER_TICK, MAX_WRITES_PER_TICK};
pub use framing::{MAX_PACKET_LEN, READ_TIMEOUT};
pub use login_route::{
    enter_play, enter_play_with_events, enter_play_with_options, handle_login_with_options,
    notify_login_success, PlayOptions,
};
pub use login_route::creative_slot::{encode_creative_slot_sync, give_creative};
pub use login_route::merchant::{
    build_merchant_offers_body, build_merchant_offers_body_for_conn, build_open_screen_body,
    queue_trade_open, MERCHANT_GUI_TITLE,
};
pub use play_events::PlayEvent;
pub use player_abilities::{abilities_body, abilities_for_mode, apply_gamemode};
pub use player_info::{announce_leave_info, gamemode_id, note_keepalive_sent, refresh_latency, send_join_player_info};
pub use equipment::{broadcast_held_change, broadcast_inv_change, broadcast_single, send_join_equipment};
pub use potion_effects::{
    apply_and_notify, apply_to_mob_and_notify, clear_and_notify, clear_mob_and_notify,
    AppliedMobEffect, MobEffectOpError, MOB_EFFECT_AMPLIFIER_MAX, MOB_EFFECT_DURATION_MAX,
};
pub use recipe_book::{join_recipe_book_packet_order, named_tag_for_need, recipe_book_add_body, recipe_book_add_entries, recipe_book_settings_body, recipe_display_for_id, update_recipes_body, update_recipes_entries, RECIPE_BOOK_ENTRY_COUNT, UPDATE_RECIPES_CATEGORY_DISTRIBUTION, UPDATE_RECIPES_ENTRY_COUNT, UPDATE_RECIPES_ITEM_SET_COUNT, UPDATE_RECIPES_STONECUTTER_COUNT};
pub use player_visibility::{next_player_entity_id, FIRST_PLAYER_ENTITY_ID};
pub use socket_ecs::{handoff_to_ecs, AcceptedSocket, EcsSocket, SocketEcsRuntime, SocketMode};
pub use tab_team::{
    TeamEntry, TeamOpError, TeamView, TabTeamState, DEFAULT_TAB_FOOTER, DEFAULT_TAB_HEADER,
    DEFAULT_TEAM_DISPLAY, DEFAULT_TEAM_NAME, ONLINE_PLACEHOLDER, TAB_TEXT_MAX_CHARS,
    render_tab_text,
};
pub use scoreboard::{
    DisplayView, ObjectiveView, ScoreEntry, ScoreView, ScoreboardOpError, ScoreboardState,
};
pub use sound_particles::{
    EffectOpError, ManualParticleOptions, ANNOUNCE_PITCH, ANNOUNCE_SEED, ANNOUNCE_SOUND_CATEGORY,
    ANNOUNCE_VOLUME, BREAK_PARTICLE_COUNT, BREAK_PARTICLE_SPREAD, BREAK_PARTICLE_SPEED,
    EFFECT_PARTICLE_COUNT_MAX, EFFECT_PARTICLE_COUNT_MIN, EFFECT_POS_LIMIT,
    EFFECT_SOUND_NAME_LIMIT, JOIN_SOUND_NAME, RESPAWN_SOUND_NAME,
};

use crossbeam_channel::Sender;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::net::TcpListener;
use tracing::{debug, info, warn};

/// accept 时分配的单连接身份：ECS 实体键，避免仅用 addr 时旧断线误删重连新实体。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewConnection {
    pub addr: std::net::SocketAddr,
    pub conn_id: u64,
}

static NEXT_CONN_ID: AtomicU64 = AtomicU64::new(1);

/// 全局单调连接 id（serve / 旧登录入口共用；0 保留为“未知”）。
pub fn next_conn_id() -> u64 {
    NEXT_CONN_ID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Debug, thiserror::Error)]
pub enum NetError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("socket_ecs handoff: {0}")]
    EcsHandoff(String),
}

/// 监听入口：全服唯一掉落物理 ticker 在此启动一次（启动逻辑保持不变）。
/// `DropState::stop_global_tick` 是给测试/生命周期管理用的显式停止句柄，生产入口不调用它。
/// 相关回归均为服务端状态级验证；真机手感 T1–T13 仍需人工确认。
pub async fn serve(listener: TcpListener, tx: Sender<NewConnection>, config: NetConfig) -> Result<(), NetError> {
    info!("listening on {:?}", listener.local_addr()?);
    // P54 A3：启动期锁定广播限流开关（默认关，改包序风险待真机确认）。
    if let Some(hub) = &config.hub {
        hub.set_throttle(config.broadcast_throttle);
    }
    // P108：交易开关与会话/次数状态在 admin 与 net 线程间共享，启动期一次性注入。
    if let Some(drops) = &config.drops {
        drops.set_trading_enabled(config.with_trading);
    }
    // P110/P122：天气渐变推进并下发等级步；默认关闭，生产入口显式打开。
    config.world_time.set_weather_ramp(config.weather_ramp);
    // P122：自动昼夜循环（种子分段天气 + 手动让位）与 Join/周期 set_time 同步
    // 同一总开关注入；默认关闭保持既有包流逐字节不变，生产入口显式打开。
    config.world_time.set_auto_cycle(config.world_time_cycle);
    config.world_time.set_time_sync(config.world_time_cycle);
    // P54 A6：唯一物理 ticker 同时推进全局时间/天气；天气切换走 0x27 真包
    //（P79 broadcast_weather 全服广播，hub 未注入时只记日志）。
    // P18 掉落物理：全服唯一 ticker 在这里启动一次（50ms）。各连接的 play_loop
    // 只做拾取/视距同步，绝不调用 ItemEntities::tick()，否则 N 连接 = N 倍速物理。
    // 独立 std::thread，不依赖 tokio runtime；DropState::new 在单测里依然无副作用。
    if let (Some(drops), Some(world)) = (&config.drops, &config.mutable_world) {
        // P53：四项开关在启动唯一的 ticker 之前注入（连接侧由 PlayOptions 独立透传）。
        drops.set_p53_features(
            config.xp_merge,
            config.hunger_detail,
            config.settings_persist,
            config.stats,
        );
        // P54 A8：会话落盘开关（默认开；legacy 无 store 时为空操作）。
        drops.set_craft_session_persist(config.craft_session_persist);
        // P94：药水效果开关注入唯一 ticker（库默认关；关时 ticker 不推进、饮用不生效）。
        drops.set_potion_effects(config.potion_effects);
        // P117：蓄饮开关注入唯一 ticker（库默认关；关时不登记/不结算 pending，
        // 连接侧走既有即时喝药路径逐字节不变）。
        drops.set_drink_hold(config.drink_hold);
        // P112：红石时序开关在启动 ticker 前注入（库默认关，旧包流不变）。
        drops.set_redstone_enabled(config.redstone);
        // P22 生长广播/缓存失效：hub 与 cache 齐备时注入 DropState，生长变更才能
        // fan-out 到视距内连接并使 chunk 缓存失效；缺谁都不影响落子本身。
        if let Some(hub) = &config.hub {
            drops.set_hub(Arc::clone(hub));
        }
        if let Some(cache) = &config.chunk_cache {
            drops.set_cache(Arc::clone(cache));
        }
        // P54 A6：时间/天气挂同一个 50ms ticker，绝不随连接数倍增。
        drops.set_world_time(Arc::clone(&config.world_time));
        // P102/P107：生物/载具开关在启动 ticker 前注入，并按当前世界恢复存量
        // 活体生物与载具（同一 redb entities 表；构造时已抬分配器）。
        drops.set_mobs_enabled(config.with_mobs);
        drops.set_vehicles_enabled(config.with_vehicles);
        if config.with_mobs || config.with_vehicles {
        // P109：敌对 AI 开关必须在唯一 ticker 启动前注入；关时 ticker 只跑 P102 被动游走。
        drops.set_hostile_combat_enabled(config.with_hostile_combat && config.with_mobs);
        let adopted = drops.adopt_persisted_mobs(world);
            if adopted > 0 {
                info!("restored {adopted} persisted mobs/vehicles (redb entities table)");
            }
        }
        // P22：重启后把存量小麦重新纳入生长（内存跟踪丢失，override 还在）。
        drops.adopt_existing_crops(world);
        // P26：存量树苗同口径重计时认领。
        drops.adopt_existing_saplings(world);
        // P37：存量新植物（新作物/新树苗/竖向/可可）同口径重计时认领。
        drops.adopt_existing_plants(world);
        if drops.start_global_tick(Arc::clone(world)) {
            info!("global drop physics ticker started ({}ms)", drop_state::DROP_TICK_MS);
        } else {
            debug!("global drop physics ticker already running");
        }
    }
    // P101 红石：派生状态不落盘，启动期按持久化原始 override 全量重算一次（编辑路径
    // 后续同步增量重算，不走 ticker）。开关关时跳过（灯门保持原始态、无响应）。
    if config.redstone {
        if let Some(world) = &config.mutable_world {
            let effects = world.recompute_redstone_all();
            debug!("redstone derived state recomputed on startup: {} visible changes", effects.len());
        }
    }
    // P46 流体：全服唯一 50ms ticker，仅 V2 世界启动（V1 逐字节冻结）。
    // 与掉落 ticker 一样只启动一次，不随连接数增加；缺 fluid/hub 时仍不启动。
    if let (Some(fluid), Some(world)) = (&config.fluid, &config.mutable_world) {
        if fluid.start_global_tick(
            Arc::clone(world),
            config.chunk_cache.clone(),
            config.hub.clone(),
        ) {
            info!("global fluid ticker started ({}ms, v2 only)", fluid_sync::FLUID_TICK_MS);
        }
    }
    loop {
        let (socket, addr) = listener.accept().await?;
        let conn_id = next_conn_id();
        info!("accept {addr} conn_id={conn_id}");
        if config.socket_mode == SocketMode::Ecs {
            // 方案 B：serve 只 accept + 分配身份；连接任务/队列/写权归 ECS 运行时。
            // 缺失 handoff 通道时 fail-fast 关连接，绝不静默退回 net 路径（双生产者风险）。
            match &config.socket_accept {
                Some(acceptor) => {
                    let accepted = AcceptedSocket { addr, conn_id, stream: socket };
                    if let Err(e) = handoff_to_ecs(acceptor, accepted) {
                        warn!("socket_ecs handoff failed conn_id={conn_id}: {e}");
                    }
                }
                None => warn!("socket_mode=ecs without socket_accept channel, dropping conn_id={conn_id}"),
            }
            continue;
        }
        let tx = tx.clone();
        let config = config.clone();
        tokio::spawn(async move {
            if let Err(e) = handshake_route::handle_connection(socket, addr, conn_id, tx, config).await {
                debug!("connection {addr} conn_id={conn_id} closed: {e}");
            }
        });
    }
}
