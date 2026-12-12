//! login: PlayOptions + login handshake / config / join sequence (moved from login_route.rs, no logic change).
//! Shared small helpers (compression-aware IO, event emit, user_tag, chunk batches) reused by sibling modules.
use tokio::io::{AsyncRead, AsyncWrite};
use super::drop_sync::{send_experience, send_full_inventory};
use super::play_loop;
use crate::broadcast::{BroadcastHub, QueuedPacket};
use crate::chunk_cache::{encode_chunk_data_body, encode_chunk_data_body_mutable, ChunkCache};
use crate::chunk_view::{clamp_view_radius, view_chunk_count, ChunkView, PLAY_VIEW_RADIUS};
use crate::drop_state::DropState;
use crate::fluid_sync::FluidState;
use crate::framing::{read_packet, read_packet_framed, to_io_invalid, write_packet, write_packet_framed};
use crate::play_events::PlayEvent;
use crossbeam_channel::Sender;
use mc_protocol::packets;
use mc_world::{MutableWorld, WorldGen, DEFAULT_SEED};
use std::net::SocketAddr;
use std::sync::Arc;
use tracing::{debug, info, warn};
use std::io;
use crate::NewConnection;
use std::time::Instant;

/// Play 期一次性参数：压缩阈值、seed、有效视距、连接身份、事件通道、区块缓存。
/// 旧入口（`handle_login` / `handle_login_configured` / `enter_play`）保留并默认
/// radius=[`PLAY_VIEW_RADIUS`]、无缓存，委托到带 options 的新实现。
#[derive(Debug, Clone)]
pub struct PlayOptions {
    /// 压缩阈值：-1 禁用；>=0 启用。
    pub threshold: i32,
    /// 世界 seed（WorldGen / LoginPlay seed）。
    pub seed: i64,
    /// 有效视距半径（构造时 clamp 到 2..=10）。
    pub view_radius: i32,
    /// accept 时分配的单连接身份，用于 ECS 实体键与 Disconnect 去重。
    pub conn_id: u64,
    /// Play 事件通道（移动/KeepAlive/Disconnect）；None 时不投递。
    pub events: Option<Sender<PlayEvent>>,
    /// 共享区块包体缓存；seed 不匹配时会被忽略并 warn。
    pub chunk_cache: Option<Arc<ChunkCache>>,
    /// 服务端权威可变世界（P17 挖掘/放置）；None 时方块交互包只忽略不断线。
    pub mutable_world: Option<Arc<MutableWorld>>,
    /// 掉落物实体 + 背包共享状态（P18）；None 时挖/放不掉落不同步（旧行为）。
    pub drops: Option<Arc<DropState>>,
    /// 多人广播 hub（P21）；None 时只回包给操作者本人（旧行为）。
    pub hub: Option<Arc<BroadcastHub>>,
    /// P46 流体状态（V2 生效）；方块编辑后由 hub 排队广播/缓存失效交给全服 ticker。
    pub fluid: Option<Arc<FluidState>>,
    /// P43 玩家实体互见开关：仅生产入口/显式 e2e 打开；默认关闭保持旧包流。
    pub player_visibility: bool,
    /// P47 挖掘动画 0x05 广播开关（默认关闭，旧 e2e 包流不变）。
    pub destroy_stage: bool,
    /// P78 聊天广播（SystemChat join/quit 公告）开关：默认关闭保持既有 e2e 包流，
    /// 生产 server.toml 入口显式打开；`/api/say` 走 hub 直发，不受此开关影响。
    pub chat_broadcast: bool,
    /// P97 玩家聊天闭环（C2S `chat` → SystemChat 全服广播）开关：默认关闭，
    /// 生产入口显式打开；关闭时 C2S chat 安全忽略（旧行为）。
    pub player_chat: bool,
    /// P81 玩家列表 Tab（0x47 全服 + 0x46 移除）开关：默认关闭保持既有 e2e 包流，
    /// 生产入口显式打开；与 P43 实体互见独立（只用 hub 快照，不依赖对外实体 id）。
    pub player_info: bool,
    /// P85 Tab 头尾文案（0x7D 全服广播，Join/后台改文案/退服）开关；默认关闭，
    /// 生产入口显式打开；文案模板存 hub，`{online}` 发送时替换。
    pub tab_list: bool,
    /// P85 玩家队伍（0x6F；Join 补齐 Create + 默认队吸纳 AddPlayers，退服 RemovePlayers；
    /// 后台建队/加减员广播）开关；默认关闭，生产入口显式打开。
    pub player_team: bool,
    /// P86 记分板（0x6C/0x70/0x64；Join 补齐 objectives/scores/displays；后台建榜设分）开关；
    /// 默认关闭保持既有 e2e 包流，生产入口显式打开。
    pub scoreboard: bool,
    /// P86 统计同步（0x03 AwardStats；挖掘/死亡等计数器变化时给本人 unicast）开关；
    /// 默认关闭保持既有 e2e 包流，生产入口显式打开。
    pub award_stats: bool,
    /// P82 能力同步 0x41（Join 按当前模式直补 + `/api/gamemode` 联动真发）开关：
    /// 默认关闭保持既有 e2e 包流，生产入口显式打开。
    pub player_abilities: bool,
    /// P83 配方书（Join 直补 Settings 全关 + Add 全量 1185；内容静态不走 hub）开关：
    /// 默认关闭保持既有 e2e 包流，生产入口显式打开。
    pub recipe_book: bool,
    /// P103 成就同步（0x85；Join 全量定义+进度、事件增量进度）开关：
    /// 默认关闭保持既有 e2e 包流，生产入口显式打开。
    pub advancements: bool,
    /// P87 命令声明（Join 直补 Commands 0x10，15 节点；C2S 执行语义不动）开关：
    /// 默认关闭保持既有 e2e 包流，生产入口显式打开。
    pub commands: bool,
    /// P95 命令真执行（C2S `chat_command` 0x07 执行 + 补全 0x0F 响应；默认关闭，
    /// 关闭时命令包仍被安全忽略不断线，生产入口显式打开）。
    pub command_execute: bool,
    /// P95 全局时间/天气状态（与 `NetConfig.world_time` 同一 Arc 透传；
    /// `/time`、`/weather` 命令的权威状态，admin 与唯一 ticker 共用同一份）。
    pub world_time: Arc<mc_world::world_time::WorldTimeState>,
    /// P88 音效/粒子反馈（破坏 LevelEvent 2001 + block 粒子视距扇出；
    /// 进服/重生 SoundEffect 一次；后台手动触发）开关：
    /// 默认关闭保持既有 e2e 包流，生产入口显式打开。
    pub sound_particles: bool,
    /// P89 可见玩家装备同步（换主手/穿脱盔甲视距扇出 + Join 新老人互补）开关：
    /// 默认关闭保持既有 e2e 包流，生产入口显式打开。
    pub equipment: bool,
    /// P94 药水效果（喝药 UpdateMobEffect + 到期 RemoveMobEffect）开关：
    /// 默认关闭保持既有 e2e 包流，生产入口显式打开。
    pub potion_effects: bool,
    /// P117 蓄饮开关：默认关闭（既有即时喝药包流逐字节不变），生产入口显式打开。
    /// 需同时开 `potion_effects`。
    pub drink_hold: bool,
    /// P102 生物同步开关（默认关闭，旧包流不变；关闭时攻击/交互包安全忽略）。
    pub with_mobs: bool,
    /// P108 村民交易开关（默认关闭；关闭时 Interact/select_trade 安全忽略）。
    pub with_trading: bool,
    /// P107 载具开关（默认关闭；关闭时 Interact 只安全确认存在、无载具包）。
    pub with_vehicles: bool,
    /// P109 敌对 AI/战斗反馈开关（默认关闭；关时生物仍按 P102 被动游走）。
    pub with_hostile_combat: bool,
    /// P47 工具等级/时运/精准采集开关（默认关闭，旧掉落测试口径不变）。
    pub tool_rules: bool,
    /// P105 工具耐久 + 挖掘速度门槛开关（默认关闭，旧挖掘包流不变）。
    pub tool_durability: bool,
    /// P101 红石信号 MVP 开关（默认关闭；开时编辑后同步重算、拉杆可右键翻转）。
    pub redstone: bool,
    /// P53 A1/A2/A4/A7：四项独立开关（库默认关，生产 server.toml 默认开）。
    pub xp_merge: bool,
    pub hunger_detail: bool,
    pub settings_persist: bool,
    pub stats: bool,
    /// P54 A8：工作台会话断开写盘/重连恢复（恒开；仅 redb 模式生效）。
    pub craft_session_persist: bool,
    /// P96 箱子容器（窗口 6/generic_9x3）开关：默认关闭，生产入口显式打开。
    pub chest_container: bool,
    /// P104 创造槽 C2S 0x39（Short + delimited Slot）开关：库默认关，
    /// 关时 0x39 仍安全忽略、包流不变；生产入口显式打开。
    pub with_creative_slot: bool,
    /// P106 附魔台（窗口 13/menu=13）开关：默认关闭，生产入口显式打开。
    pub enchant_table: bool,
    /// P127 铁砧（窗口 10/menu=8）开关：默认关闭，生产入口显式打开。
    pub anvil_repair: bool,
    // P55 B6：工作台 GUI 写死常开（基本功能）。菜单恒为 12
    //（`CRAFTING_MENU_TYPE_ID`，真机已校准标题为无名 tag）。
}

impl PlayOptions {
    pub fn new(threshold: i32, seed: i64, view_radius: i32) -> Self {
        Self {
            threshold,
            seed,
            view_radius: clamp_view_radius(view_radius),
            conn_id: crate::next_conn_id(),
            events: None,
            chunk_cache: None,
            mutable_world: None,
            drops: None,
            hub: None,
            fluid: None,
            player_visibility: false,
            destroy_stage: false,
            chat_broadcast: false,
            player_chat: false,
            tool_rules: false,
            tool_durability: false,
            xp_merge: false,
            hunger_detail: false,
            settings_persist: false,
            stats: false,
            craft_session_persist: true,
            chest_container: false,
            with_creative_slot: false,
            enchant_table: false,
            anvil_repair: false,
            player_info: false,
            tab_list: false,
            player_team: false,
            scoreboard: false,
            award_stats: false,
            player_abilities: false,
            recipe_book: false,
            advancements: false,
            commands: false,
            command_execute: false,
            world_time: Arc::new(mc_world::world_time::WorldTimeState::default()),
            sound_particles: false,
            equipment: false,
            potion_effects: false,
            drink_hold: false,
            redstone: false,
            with_mobs: false,
            with_trading: false,
            with_vehicles: false,
            with_hostile_combat: false,
        }
    }

    pub fn with_conn_id(mut self, conn_id: u64) -> Self {
        self.conn_id = conn_id;
        self
    }

    pub fn with_events(mut self, tx: Sender<PlayEvent>) -> Self {
        self.events = Some(tx);
        self
    }

    pub fn with_optional_events(mut self, events: Option<Sender<PlayEvent>>) -> Self {
        self.events = events;
        self
    }

    pub fn with_chunk_cache(mut self, cache: Arc<ChunkCache>) -> Self {
        self.chunk_cache = Some(cache);
        self
    }

    pub fn with_mutable_world(mut self, world: Arc<MutableWorld>) -> Self {
        self.mutable_world = Some(world);
        self
    }

    pub fn with_drops(mut self, drops: Arc<DropState>) -> Self {
        self.drops = Some(drops);
        self
    }

    pub fn with_hub(mut self, hub: Arc<BroadcastHub>) -> Self {
        self.hub = Some(hub);
        self
    }

    /// P46：注入流体状态（方块编辑时排队传播任务）。
    pub fn with_fluid(mut self, fluid: Arc<FluidState>) -> Self {
        self.fluid = Some(fluid);
        self
    }

    /// P43：打开玩家实体互见（需同时带 `hub` 才真正发包）。
    pub fn with_player_visibility(mut self, enabled: bool) -> Self {
        self.player_visibility = enabled;
        self
    }

    /// P47：打开挖掘进度广播（需同时带 `hub`）。
    pub fn with_destroy_stage(mut self, enabled: bool) -> Self {
        self.destroy_stage = enabled;
        self
    }

    /// P78：打开聊天广播（join/quit SystemChat 公告，需同时带 `hub`）；默认关闭。
    pub fn with_chat_broadcast(mut self, enabled: bool) -> Self {
        self.chat_broadcast = enabled;
        self
    }

    /// P97：打开玩家聊天闭环（C2S `chat` → SystemChat 全服广播，需带 `hub`）；默认关闭。
    pub fn with_player_chat(mut self, enabled: bool) -> Self {
        self.player_chat = enabled;
        self
    }

    /// P81：打开玩家列表 Tab（0x47/0x46，需同时带 `hub`）；默认关闭。
    pub fn with_player_info(mut self, enabled: bool) -> Self {
        self.player_info = enabled;
        self
    }

    /// P85：打开 Tab 头尾文案（0x7D，需同时带 `hub`）；默认关闭。
    pub fn with_tab_list(mut self, enabled: bool) -> Self {
        self.tab_list = enabled;
        self
    }

    /// P85：打开玩家队伍（0x6F，需同时带 `hub`）；默认关闭。
    pub fn with_player_team(mut self, enabled: bool) -> Self {
        self.player_team = enabled;
        self
    }

    /// P86：打开记分板（0x6C/0x70/0x64，需同时带 `hub`）；默认关闭。
    pub fn with_scoreboard(mut self, enabled: bool) -> Self {
        self.scoreboard = enabled;
        self
    }

    /// P86：打开统计同步（0x03 AwardStats，需同时带 `hub`）；默认关闭。
    pub fn with_award_stats(mut self, enabled: bool) -> Self {
        self.award_stats = enabled;
        self
    }

    /// P82：打开能力同步 0x41（Join 直补 + gamemode 联动，需同时带 `hub`）；默认关闭。
    pub fn with_player_abilities(mut self, enabled: bool) -> Self {
        self.player_abilities = enabled;
        self
    }

    /// P83：打开配方书（Join 直补 Settings + Add 全量；默认关闭）。
    pub fn with_recipe_book(mut self, enabled: bool) -> Self {
        self.recipe_book = enabled;
        self
    }

    /// P103：打开成就同步（0x85 Join 全量 + 增量进度；默认关闭）。
    pub fn with_advancements(mut self, enabled: bool) -> Self {
        self.advancements = enabled;
        self
    }

    /// P87：打开命令声明 0x10（Join 直补 15 节点；默认关闭）。
    pub fn with_commands(mut self, enabled: bool) -> Self {
        self.commands = enabled;
        self
    }

    /// P95：打开命令真执行（`chat_command` 0x07 + 补全 0x0F；默认关闭）。
    pub fn with_command_execute(mut self, enabled: bool) -> Self {
        self.command_execute = enabled;
        self
    }

    /// P95：注入全局时间/天气状态（与 admin/ticker 共用同一 Arc）。
    pub fn with_world_time(mut self, time: Arc<mc_world::world_time::WorldTimeState>) -> Self {
        self.world_time = time;
        self
    }

    /// P88：打开音效/粒子反馈（破坏 2001 + 粒子扇出；进服/重生提示音；默认关闭）。
    pub fn with_sound_particles(mut self, enabled: bool) -> Self {
        self.sound_particles = enabled;
        self
    }

    /// P89：打开可见玩家装备同步（换主手/穿脱盔甲视距扇出 + Join 互补；默认关闭）。
    pub fn with_equipment(mut self, enabled: bool) -> Self {
        self.equipment = enabled;
        self
    }

    /// P94：打开药水效果（喝药上效果 + 到期移除；默认关闭，旧包流不变）。
    pub fn with_potion_effects(mut self, enabled: bool) -> Self {
        self.potion_effects = enabled;
        self
    }

    /// P117：打开蓄饮（满 32 ticks 由唯一 ticker 结算；默认关闭，旧包流不变）。
    pub fn with_drink_hold(mut self, enabled: bool) -> Self {
        self.drink_hold = enabled;
        self
    }

    /// P102：打开生物同步与攻击结算（需同时带 drops/mutable_world/hub；默认关闭）。
    pub fn with_mobs(mut self, enabled: bool) -> Self {
        self.with_mobs = enabled;
        self
    }

    /// P108：打开村民交易窗口与 C2S 结算；默认关闭保持旧包流。
    pub fn with_trading(mut self, enabled: bool) -> Self {
        self.with_trading = enabled;
        self
    }

    /// P107：打开载具同步与骑乘（需同时带 drops/mutable_world/drops 开关）；默认关闭。
    pub fn with_vehicles(mut self, enabled: bool) -> Self {
        self.with_vehicles = enabled;
        self
    }

    /// P109：打开敌对战斗反馈（手持档位伤害、击退、生物受伤包；默认关闭）。
    pub fn with_hostile_combat(mut self, enabled: bool) -> Self {
        self.with_hostile_combat = enabled;
        self
    }

    /// P47：打开工具等级/时运/精准采集判定。
    pub fn with_tool_rules(mut self, enabled: bool) -> Self {
        self.tool_rules = enabled;
        self
    }

    /// P105：打开工具耐久扣减 + 挖掘速度门槛判定（默认关闭）。
    pub fn with_tool_durability(mut self, enabled: bool) -> Self {
        self.tool_durability = enabled;
        self
    }

    /// P101：打开红石信号 MVP（默认关闭，保持旧包流）。
    pub fn with_redstone(mut self, enabled: bool) -> Self {
        self.redstone = enabled;
        self
    }

    /// P54 A8：透传工作台会话落盘开关（生产恒开）。
    pub fn with_craft_session_persist(mut self, enabled: bool) -> Self {
        self.craft_session_persist = enabled;
        self
    }

    /// P96：打开箱子容器（右键箱子开窗 6 + C2S 点击/关窗走共享格）；默认关闭。
    pub fn with_chest_container(mut self, enabled: bool) -> Self {
        self.chest_container = enabled;
        self
    }

    /// P104：打开创造槽 0x39 解析（Short + delimited Slot → 9 格状态 + 单槽回同步）；默认关闭。
    pub fn with_creative_slot(mut self, enabled: bool) -> Self {
        self.with_creative_slot = enabled;
        self
    }

    /// P106：打开附魔台（右键开窗 13 + C2S 点击组件会话）；默认关闭。
    pub fn with_enchant_table(mut self, enabled: bool) -> Self {
        self.enchant_table = enabled;
        self
    }

    /// P53：把 NetConfig 的四项玩法开关透传到 Play 连接侧（生产恒开）。
    pub fn with_p53_features(
        mut self,
        xp_merge: bool,
        hunger_detail: bool,
        settings_persist: bool,
        stats: bool,
    ) -> Self {
        self.xp_merge = xp_merge;
        self.hunger_detail = hunger_detail;
        self.settings_persist = settings_persist;
        self.stats = stats;
        self
    }
}

/// 默认压缩禁用（阈值 -1，原行为）。
pub async fn handle_login<S: AsyncRead + AsyncWrite + Unpin>(stream: S, addr: SocketAddr, tx: &Sender<NewConnection>) -> io::Result<()> {
    handle_login_configured(
        stream,
        addr,
        tx,
        packets::COMPRESSION_DISABLED_THRESHOLD,
        DEFAULT_SEED,
        None,
    )
    .await
}

/// 阈值可配：threshold>=0 时 Success 前先发 SetCompression，其后走压缩帧。
pub async fn handle_login_with_threshold<S: AsyncRead + AsyncWrite + Unpin>(stream: S, addr: SocketAddr, tx: &Sender<NewConnection>, threshold: i32) -> io::Result<()> {
    handle_login_configured(stream, addr, tx, threshold, DEFAULT_SEED, None).await
}

/// 旧登录入口（无缓存/默认 radius=4）：保留给旧测试与调用点，委托到 options 实现。
pub async fn handle_login_configured<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    addr: SocketAddr,
    tx: &Sender<NewConnection>,
    threshold: i32,
    seed: i64,
    events: Option<Sender<PlayEvent>>,
) -> io::Result<()> {
    let opts = PlayOptions::new(threshold, seed, PLAY_VIEW_RADIUS).with_optional_events(events);
    handle_login_with_options(stream, addr, tx, opts).await
}

/// 完整登录入口（Serve 从 NetConfig 透传 PlayOptions：压缩阈值 + seed + 有效视距 +
/// conn_id + Play 事件通道 + 共享区块缓存）。
pub async fn handle_login_with_options<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    addr: SocketAddr,
    tx: &Sender<NewConnection>,
    opts: PlayOptions,
) -> io::Result<()> {
    let (id, payload) = read_packet(&mut stream).await?;
    if id != packets::LOGIN_START_PACKET_ID {
        warn!("{addr} login: expected start 0x00, got {id:#04x}, disconnect");
        return Ok(());
    }
    let (start, _) = packets::LoginStart::decode_body(&payload).map_err(to_io_invalid)?;
    if start.name.is_empty() || start.name.chars().count() > 16 {
        warn!("{addr} login: bad username {:?}, disconnect", start.name);
        return Ok(());
    }
    let threshold = opts.threshold;
    let compressed = packets::compression_enabled(threshold);
    if compressed {
        debug!("{addr} login: enable compression threshold={threshold}");
        let mut sc = Vec::new();
        packets::encode_set_compression_packet(threshold, &mut sc);
        use tokio::io::AsyncWriteExt;
        stream.write_all(&sc).await?;
    }
    // P51：离线身份改为用户名确定性 UUID（原版 OfflinePlayer:name 口径），
    // 不再使用每次随机 v4；客户端 LoginStart 携带的 uuid 依旧忽略。
    let uuid = packets::stable_offline_uuid(&start.name);
    let profile = mc_core::PlayerProfile { uuid, username: start.name.clone() };
    let mut body = Vec::new();
    packets::LoginSuccess::offline(uuid, profile.username.clone()).encode_body(&mut body);
    if compressed {
        write_packet_framed(&mut stream, packets::LOGIN_SUCCESS_PACKET_ID, &body, threshold).await?;
    } else {
        write_packet(&mut stream, packets::LOGIN_SUCCESS_PACKET_ID, &body).await?;
    }
    let ack = if compressed { read_packet_framed(&mut stream, threshold).await } else { read_packet(&mut stream).await };
    match ack {
        Ok((packets::LOGIN_ACKNOWLEDGED_PACKET_ID, p)) => {
            packets::decode_login_acknowledged(&p).map_err(to_io_invalid)?;
        }
        Ok((other, _)) => {
            warn!("{addr} login: expected ack 0x03, got {other:#04x}, disconnect");
            return Ok(());
        }
        Err(e) => {
            debug!("{addr} login: no ack ({e}), disconnect");
            return Ok(());
        }
    }
    info!("login ok uuid={} name={} conn_id={}", uuid, profile.username, opts.conn_id);
    if let Err(e) = config_finish(&mut stream, threshold).await {
        warn!("{addr} config: finish failed ({e}), disconnect");
        return Ok(());
    }
    notify_login_success(tx, addr, opts.conn_id, &profile);
    // `enter_play_with_options` 在所有退出路径（含 Join 序列失败）恰好投递一次
    // Disconnect；因此这里不能在 Err 分支再发一次，否则 ECS 会双减 online。
    enter_play_with_options(stream, addr, profile, opts).await
}

/// Configuration阶段最小可用：按序 KnownPacks S2C→KnownPacks C2S→Registry Data(4包)→Update Tags→Finish S2C→等 Finish Ack C2S。
/// 包 ID 已按P4A对照表核对777（CB 0x0F/0x07/0x0E/0x03，SB 0x07/0x03）；字段见 packets::config（来源 minecraft.wiki 777）。
/// Update Tags（CB 0x0E，见 config.rs 勘误注释，旧文档 0x0D 是 26.1 值）在 Finish 前发送：
/// tag 永不走 known packs，timeline 4 tag 缺失则 dimension 引用的 `#minecraft:in_overworld` 悬空，真机拒收 Finish。
/// 容忍度：真机在 Configuration 会穿插 ClientInformation(0x00)/PluginMessage/Pong/KeepAlive 等，
/// 这些与进服无关，先 debug 忽略，只认 KnownPacks 回包与 Finish Ack；规定步数内收不齐才 Err。
/// threshold 透传（压缩开启后 Configuration 包同样走压缩帧）。
pub async fn config_finish<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut S, threshold: i32) -> io::Result<()> {
    use tokio::time::{timeout, Duration};
    let compressed = packets::compression_enabled(threshold);
    // 1. Known Packs S2C（单vanilla包）。
    let known = packets::ConfigKnownPacks::vanilla();
    let mut body = Vec::new();
    known.encode_body(&mut body);
    debug!("config known packs send id={:#04x} n={}", packets::CONFIG_KNOWN_PACKS_S2C_ID, known.packs.len());
    if compressed {
        write_packet_framed(stream, packets::CONFIG_KNOWN_PACKS_S2C_ID, &body, threshold).await?;
    } else {
        write_packet(stream, packets::CONFIG_KNOWN_PACKS_S2C_ID, &body).await?;
    }
    // 2. 等 Known Packs C2S：中间穿插包全部忽略，最多等 32 个包/整体 15s。
    let mut got_known = false;
    for _ in 0..32 {
        let next = timeout(Duration::from_secs(15), async {
            if compressed { read_packet_framed(stream, threshold).await } else { read_packet(stream).await }
        })
        .await
        .map_err(|_| to_io_invalid("config known packs wait timed out"))??;
        let (id, payload) = next;
        if id == packets::CONFIG_KNOWN_PACKS_C2S_ID {
            let reply = packets::decode_config_known_packs_c2s(&payload).map_err(to_io_invalid)?.0;
            debug!("config known packs ack n={}", reply.packs.len());
            got_known = true;
            break;
        }
        debug!("config: ignore interleaved id={id:#04x} len={} while waiting known packs", payload.len());
    }
    if !got_known {
        return Err(to_io_invalid("config known packs response missing"));
    }
    // 3. Registry Data：原版 26.3 全量 32 个同步注册表包体（空 KnownPacks 抓包，条目ID与 Update Tags 自洽）。
    for (name, body) in packets::vanilla_config_777::VANILLA_CONFIG_REGISTRY_BODIES_777 {
        debug!("config registry send {} bytes={}", name, body.len());
        if compressed {
            write_packet_framed(stream, packets::CONFIG_REGISTRY_DATA_S2C_ID, body, threshold).await?;
        } else {
            write_packet(stream, packets::CONFIG_REGISTRY_DATA_S2C_ID, body).await?;
        }
    }
    // 4. Update Tags：同一次抓包的全量 15 个注册表包体（19662 项），
    //    含 block 的 300 个 tag（`#minecraft:infiniburn_overworld` 等）。
    {
        let body = packets::vanilla_config_777::VANILLA_CONFIG_UPDATE_TAGS_BODY_777;
        debug!("config update tags send bytes={}", body.len());
        if compressed {
            write_packet_framed(stream, packets::CONFIG_UPDATE_TAGS_S2C_ID, body, threshold).await?;
        } else {
            write_packet(stream, packets::CONFIG_UPDATE_TAGS_S2C_ID, body).await?;
        }
    }
    // 5. Finish S2C → 等 Finish Ack C2S，中间穿插包同样忽略。
    debug!("config finish send id={:#04x}", packets::CONFIG_FINISH_S2C_ID);
    if compressed {
        write_packet_framed(stream, packets::CONFIG_FINISH_S2C_ID, &[], threshold).await?;
    } else {
        write_packet(stream, packets::CONFIG_FINISH_S2C_ID, &[]).await?;
    }
    for _ in 0..32 {
        let next = timeout(Duration::from_secs(15), async {
            if compressed { read_packet_framed(stream, threshold).await } else { read_packet(stream).await }
        })
        .await
        .map_err(|_| to_io_invalid("config finish ack wait timed out"))??;
        let (id, payload) = next;
        if id == packets::CONFIG_FINISH_ACK_C2S_ID {
            packets::decode_config_finish_ack(&payload).map_err(to_io_invalid)?;
            debug!("config finish ack ok");
            return Ok(());
        }
        debug!("config: ignore interleaved id={id:#04x} len={} while waiting finish ack", payload.len());
    }
    Err(to_io_invalid("config finish ack missing"))
}

/// Login 成功后的唯一真实连接上报点（在线数只认这里）。
pub fn notify_login_success(
    tx: &Sender<NewConnection>,
    addr: SocketAddr,
    conn_id: u64,
    profile: &mc_core::PlayerProfile,
) {
    if let Err(e) = tx.try_send(NewConnection { addr, conn_id }) {
        debug!("login success notify dropped for {addr} conn_id={conn_id} ({e}): {profile:?}");
    }
}

/// 进入 Play：拿住 socket，按序真下发后进循环。threshold透传，压缩开启后Play包走压缩帧。
/// 旧签名保留（无 ECS 事件通道/默认 seed/视距 radius=4）；Serve 走 [`enter_play_with_options`]。
pub async fn enter_play<S: AsyncRead + AsyncWrite + Unpin>(stream: S, addr: SocketAddr, profile: mc_core::PlayerProfile, threshold: i32) -> io::Result<()> {
    enter_play_with_options(stream, addr, profile, PlayOptions::new(threshold, DEFAULT_SEED, PLAY_VIEW_RADIUS)).await
}

/// 旧入口（带 seed + Play 事件通道，默认 radius=4、无缓存）。
pub async fn enter_play_with_events<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    addr: SocketAddr,
    profile: mc_core::PlayerProfile,
    threshold: i32,
    seed: i64,
    events: Option<Sender<PlayEvent>>,
) -> io::Result<()> {
    enter_play_with_options(
        stream,
        addr,
        profile,
        PlayOptions::new(threshold, seed, PLAY_VIEW_RADIUS).with_optional_events(events),
    )
    .await
}

/// 进入 Play（完整 options）：Join 序列 + Play 循环；退出时恰好投递一次 Disconnect。
pub async fn enter_play_with_options<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    addr: SocketAddr,
    profile: mc_core::PlayerProfile,
    opts: PlayOptions,
) -> io::Result<()> {
    let conn_id = opts.conn_id;
    let events = opts.events.clone();
    let result = enter_play_inner(&mut stream, addr, &profile, &opts).await;
    // P18 背包刷盘：断线时落盘 + 释放连接状态（seed 隔离，缺文件下次按新背包开局）。
    if let Some(drops) = &opts.drops {
        drops.unload_inventory(conn_id, &user_tag(&profile));
    }
    // P21 广播通道与 Disconnect 同点清理：覆盖所有退出路径，不留幽灵通道。
    if let Some(hub) = &opts.hub {
        // P78：退服公告先于注销（逝者不收、其它在线全收；开关默认关，旧包流不变）。
        if opts.chat_broadcast {
            crate::broadcast::announce_quit(hub, conn_id, &profile.username);
        }
        // P43：先把本玩家从视者视野移除（RemoveEntities + unmark），再注销通道；
        // 顺序反了会拿不到对外实体 id、留下幽灵玩家实体。
        if opts.player_visibility {
            crate::player_visibility::broadcast_leave(hub, conn_id);
        }
        // P81：Tab 移除（0x46）在注销前（之后快照里找不到 uuid）；与 0x4E 互不冲突。
        if opts.player_info {
            crate::player_info::announce_leave_info(hub, conn_id);
        }
        // P85：队伍退场在注销前（逝者不收，其它在线收 RemovePlayers；开关默认关）。
        if opts.player_team {
            hub.announce_leave_teams(conn_id, &profile.username);
        }
        // P84：断线前清掉视者屏上的挖掘裂纹（stage 255；无进行中目标时无操作，
        // 本人不收）。必须在 `unregister` 之前（之后拿不到对外 entity id）。
        if opts.destroy_stage {
            hub.cancel_dig_overlay(conn_id);
        }
        hub.unregister(conn_id);
        // P85：Tab 头尾退服重发在注销后（`{online}` 已是最新；逝者不收；开关默认关）。
        // 必须在 `unregister` 之后，否则在线数多算已走的自己。
        if opts.tab_list {
            hub.announce_leave_tab_list(conn_id);
        }
    }
    // 正常 EOF / 读错误 / 写失败 / KeepAlive 超时 / Join 序列失败全部走这里，
    // 只发一次 Disconnect。ECS 按 conn_id 立即 despawn，与 15s timeout 去重。
    emit_play_event(&events, PlayEvent::Disconnect { addr, conn_id });
    result
}

async fn enter_play_inner<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    addr: SocketAddr,
    profile: &mc_core::PlayerProfile,
    opts: &PlayOptions,
) -> io::Result<()> {
    let world = WorldGen::new(opts.seed);
    let radius = clamp_view_radius(opts.view_radius);
    let cache = match opts.chunk_cache.as_deref() {
        Some(c) if c.seed() == opts.seed => Some(c),
        Some(c) => {
            warn!(
                "chunk cache seed {} != server seed {}, falling back to direct WorldGen",
                c.seed(), opts.seed
            );
            None
        }
        None => None,
    };
    let spawn = world.spawn_pos();
    info!(
        "enter_play uuid={} name={} conn_id={} threshold={} seed={} view_radius={} view_chunks={} cache={} spawn=({},{},{})",
        profile.uuid,
        profile.username,
        opts.conn_id,
        opts.threshold,
        opts.seed,
        radius,
        view_chunk_count(radius),
        cache.map(|c| c.capacity()).unwrap_or(0),
        spawn.0,
        spawn.1,
        spawn.2
    );
    // 出生点与中心区块由 WorldGen 按 seed 计算（x/z 固定 369/381 → chunk 23,23）。
    let center = world.spawn_chunk();
    let mut view = ChunkView::new(center, radius);
    let mutable = opts.mutable_world.as_deref();
    let (keepalive_id, keepalive_sent_at) =
        send_join_sequence(stream, profile, opts, &mut view, &world, cache, mutable).await?;
    info!(
        "play join sent uuid={} name={} conn_id={} keepalive={} view_sent={} view_radius={} seed={} spawn=({},{},{})",
        profile.uuid,
        profile.username,
        opts.conn_id,
        keepalive_id,
        view.sent_count(),
        radius,
        opts.seed,
        spawn.0,
        spawn.1,
        spawn.2
    );
    // P18 背包 Join 同步（读盘/开局 + 全量 Content），失败不阻断进服。
    send_join_inventory(stream, profile, opts).await;
    // P21 广播队列：Join 序列完成后注册，保证接收方已持有完整视距区块，
    // 广播包不会排在区块包前面；初始位置取出生点，移动包随后更新。
    // P25/P51：带上用户名/地址与稳定 UUID，管理面板 `/api/online` 直接读快照。
    let outbox = opts.hub.as_ref().map(|hub| {
        let (tx, rx) = crossbeam_channel::unbounded::<QueuedPacket>();
        hub.register_with_uuid(
            opts.conn_id,
            tx,
            radius,
            (spawn.0 as f64 + 0.5, spawn.1 as f64, spawn.2 as f64 + 0.5),
            profile.username.clone(),
            addr.to_string(),
            profile.uuid.to_string(),
        );
        // P53 A4：以落盘的 gamemode/tool_enchant 作为本次会话的权威内存初值；
        // 只在 hub 注册完成后改内存，不插任何包、不改 Join 八段包序。
        if let Some(drops) = &opts.drops {
            drops.apply_persisted_settings(opts.conn_id);
        }
        if opts.player_visibility {
            // P43：对外实体 id 与客户端自身 id=1 严格分离；自己永远不 Spawn。
            let state = crate::PlayerEntityState {
                entity_id: crate::player_visibility::next_player_entity_id(),
                uuid: profile.uuid.as_u128(),
                pos: (spawn.0 as f64 + 0.5, spawn.1 as f64, spawn.2 as f64 + 0.5),
                yaw: 0.0,
                pitch: 0.0,
            };
            hub.enable_player(opts.conn_id, state);
            // 刚进服：给视距内旧连接发自己的 Spawn，并让自己看到视距内旧玩家；
            // per-viewer known 集保证双方都只发一次（cycle 兜底见 play_loop 节拍）。
            crate::player_visibility::spawn_to_viewers(hub, opts.conn_id, &state);
            crate::player_visibility::sync_viewer(hub, opts.conn_id);
        }
        rx
    });
    // P78：进服公告发给其它在线连接（本人不收；Join 序列已完成，不插包序）。
    // 开关默认关（旧 e2e 包流不变），生产入口显式打开。
    if opts.chat_broadcast {
        if let Some(hub) = &opts.hub {
            crate::broadcast::announce_join(hub, opts.conn_id, &profile.username);
        }
    }
    // P81/P99：Tab 全网状同步（新人补旧人 + 全服发新人；开关默认关，旧包流不变）。
    // Join 序列的 KeepAlive 在 hub 注册之前已发出，这里以其真实发送时刻补记首跳，
    // 供首次回显测 RTT；HAT 只在此时按背包头槽（5）快照一次写入 hub。
    if opts.player_info {
        if let Some(hub) = &opts.hub {
            crate::player_info::note_keepalive_sent(hub, opts.conn_id, keepalive_id, keepalive_sent_at);
            if let Some(drops) = &opts.drops {
                let hat = drops
                    .with_inventory(opts.conn_id, |inv| !inv.protocol_slot(5).is_empty())
                    .unwrap_or(false);
                hub.set_hat(opts.conn_id, hat);
            }
            crate::player_info::send_join_player_info(
                hub,
                opts.conn_id,
                &profile.username,
                profile.uuid,
                hub.gamemode(opts.conn_id),
            );
        }
    }
    // P85：Tab 头尾 + 队伍（Join 序列尾部，不插既有包序；开关默认关，旧包流不变）。
    // Tab 全服广播一次（`{online}` 已含新人）；队伍先 unicast 补齐既有、再吸纳新人广播。
    if opts.tab_list {
        if let Some(hub) = &opts.hub {
            hub.broadcast_tab_list();
        }
    }
    if opts.player_team {
        if let Some(hub) = &opts.hub {
            hub.send_join_teams(opts.conn_id, &profile.username);
        }
    }
    // P86：记分板 Join 补齐（P85 队伍之后、P82 能力之前，不插既有包序；开关默认关）：
    // 既有 objectives/scores/displays 只 unicast 给新人（按名/(榜,人)/槽排序），
    // 空记分板零包。AwardStats 不补（事件驱动）。
    if opts.scoreboard {
        if let Some(hub) = &opts.hub {
            hub.send_join_scoreboard(opts.conn_id);
        }
    }
    // P89：可见装备 Join 互补（P86 记分板之后、P82 能力之前，不插既有包序；开关默认关）：
    // 新人收视距内旧人当前装备（每人一个多项包，只含非空槽），旧人收新人当前装备
    // （一个多项包视距扇出）；全空零包。entity=对外 id，item=真实 Slot 快照。
    if opts.equipment {
        if let (Some(hub), Some(drops)) = (&opts.hub, &opts.drops) {
            crate::equipment::send_join_equipment(hub, drops, opts.conn_id);
        }
    }
    // P82：能力同步 0x41（Join 序列尾部，P81 0x47 之后、天气直补之前）：
    // 按当前 hub 模式给**本连接**直写一次（创造 0x0D / 生存 0x00 + 默认速度；
    // 落盘恢复的模式已在 hub 注册后生效，见上 `apply_persisted_settings`）。
    if opts.player_abilities {
        send_join_abilities(stream, opts).await?;
    }
    // P83：配方书（P98 起 UpdateRecipes 0x88 真内容 → Add 0x4B replace 全量 1185 →
    // Settings 0x4D crafting_open=true；开关默认关，旧包流不变）。
    if opts.recipe_book {
        send_join_recipe_book(stream, opts).await?;
    }
    // P87：命令声明 0x10（Join 序列尾部，配方书之后、天气直补之前，不插既有包序；
    // 开关默认关，旧包流不变；C2S 执行归 P95 command_execute 开关）。
    if opts.commands {
        send_join_commands(stream, opts).await?;
    }
    // P88：进服提示音（SoundEffect levelup 一次；命令声明之后、天气直补之前，
    // 不插既有包序；开关默认关，旧包流不变；只直写本人，不进 hub）。
    if opts.sound_particles {
        send_join_sound(stream, opts, spawn).await?;
    }
    // P122：进服时间直补（Join 序列尾部、天气补发之前，同一全局状态同步对）：
    // 时间同步开时给**本连接**直写 set_time（当前 tick + 客户端继续推进），
    // 不进 hub；关时零包（既有包流逐字节不变）。
    send_join_time(stream, opts).await?;
    // P79：进服天气补发（Join 序列尾部，P78 公告之后，不插既有包序）：
    // 只在当前非晴（或渐变等级未落零）时给**本连接**直写 GameEvent
    // （Begin + 双 level），晴天且等级落零时零包（客户端默认即晴）。
    send_join_weather(stream, opts).await?;
    // P103：成就同步 0x85（Join 序列绝对尾部，既有尾部全部之后；开关默认关，
    // 旧包流不变）。顺序依据：配方书 0x88→0x4B→0x4D 与命令 0x10 的相邻序
    // 不动，天气补发仍为其后的既有最后一包；成就定义/进度是独立的客户端
    // 树状态，无区块/背包先行依赖，放尾部与原版登录后 flushDirty 同位。
    if opts.advancements {
        send_join_advancements(stream, opts).await?;
    }
    play_loop(stream, addr, profile, opts, keepalive_id, view, &world, cache, mutable, outbox).await
}

/// P88 Join 提示音直补：SoundEffect（levelup 内联，Players 分类）一次，
/// 给本连接直写（不进 hub 合并队列）。开关默认关（旧包流逐字节不变）。
async fn send_join_sound<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    spawn: mc_core::BlockPos,
) -> io::Result<()> {
    let body = crate::sound_particles::join_sound_body((
        spawn.0 as f64 + 0.5,
        spawn.1 as f64,
        spawn.2 as f64 + 0.5,
    ));
    write_packet_any(stream, packets::PLAY_SOUND_EFFECT_S2C_ID, &body, opts.threshold).await?;
    debug!("play join sound sync conn_id={}", opts.conn_id);
    Ok(())
}
/// P83 Join 配方书直补：Settings（全关）+ Add（replace=true 全量 1185），
/// P87 Join 命令声明直补：15 节点 Commands（0x10），内容静态，所有人相同。
async fn send_join_commands<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
) -> io::Result<()> {
    let body = crate::commands::commands_body();
    write_packet_any(stream, packets::PLAY_COMMANDS_S2C_ID, &body, opts.threshold).await?;
    debug!("play join commands sync conn_id={} nodes={}", opts.conn_id, crate::commands::COMMANDS_NODE_COUNT);
    Ok(())
}
/// P83 Join 配方书直补 + P93 真格式 + P98 真内容：UpdateRecipes（0x88：
/// 9 属性集 + 351 切石机真内容）→ Add（0x4B 真格式全量 1185，`replace=true`）
/// → Settings（0x4D crafting_open=true，其余关），
/// 包序 pin（见 `join_recipe_book_packet_order`），不插既有包序。
///
/// 给本连接直写三次（内容静态，所有人相同；不进 hub 合并队列）。
/// 开关默认关（旧包流逐字节不变）。
async fn send_join_recipe_book<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
) -> io::Result<()> {
    // P98：先发 0x88 真内容（9 集 + 351 切石机），再发 0x4B 真格式全量解锁。
    debug_assert_eq!(
        crate::recipe_book::join_recipe_book_packet_order(),
        [
            packets::PLAY_UPDATE_RECIPES_S2C_ID,
            packets::PLAY_RECIPE_BOOK_ADD_S2C_ID,
            packets::PLAY_RECIPE_BOOK_SETTINGS_S2C_ID,
        ]
    );
    let update = crate::recipe_book::update_recipes_body();
    write_packet_any(stream, packets::PLAY_UPDATE_RECIPES_S2C_ID, &update, opts.threshold).await?;
    let add = crate::recipe_book::recipe_book_add_body();
    write_packet_any(stream, packets::PLAY_RECIPE_BOOK_ADD_S2C_ID, &add, opts.threshold).await?;
    let settings = crate::recipe_book::recipe_book_settings_body();
    write_packet_any(stream, packets::PLAY_RECIPE_BOOK_SETTINGS_S2C_ID, &settings, opts.threshold).await?;
    debug!("play join recipe book sync conn_id={} add_entries={}", opts.conn_id, crate::recipe_book::RECIPE_BOOK_ENTRY_COUNT);
    Ok(())
}
/// 给本连接直写一个 0x41（创造 `0x0D` / 生存 `0x00` + 默认速度）。
/// 开关默认关（旧包流逐字节不变）；只直写自己，不进 hub 合并队列。
async fn send_join_abilities<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
) -> io::Result<()> {
    let mode = opts.hub.as_ref().map(|h| h.gamemode(opts.conn_id)).unwrap_or_default();
    let body = crate::player_abilities::abilities_body(mode);
    write_packet_any(stream, packets::PLAY_PLAYER_ABILITIES_S2C_ID, &body, opts.threshold).await?;
    debug!("play join abilities sync conn_id={} mode={:?}", opts.conn_id, mode);
    Ok(())
}

/// P122 Join 时间直补：`PlayOptions.world_time` 是与 admin/命令/ticker
/// 共用的同一 Arc（生产由 `serve` 注入；`drops.world_time` 在生产为同一份）。
/// 时间同步开时给本连接直写 `set_time(tick, advance=true)`——客户端收到后
/// 以服务端 tick 为准并本地继续推进；关时零包（旧包流逐字节不变）。
async fn send_join_time<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
) -> io::Result<()> {
    if !opts.world_time.time_sync_enabled() {
        return Ok(());
    }
    let tick = opts.world_time.tick();
    let mut body = Vec::new();
    packets::encode_set_time_body(tick, true, &mut body);
    write_packet_any(stream, packets::PLAY_SET_TIME_ID, &body, opts.threshold).await?;
    debug!("play join time sync conn_id={} tick={tick}", opts.conn_id);
    Ok(())
}

/// P79 Join 天气补发：读共享 `WorldTimeState` 的当前天气与等级。
/// 非晴（Rain/Thunder）给本连接直写 3 个 GameEvent；晴天且渐变等级已落零
/// 不写（客户端默认即晴）。P122：渐变开时等级用当前中途值（不跳终态），
/// 后续步进由 ticker 沿同一序列继续；渐变关时仍按 P79 二值终态。
async fn send_join_weather<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
) -> io::Result<()> {
    let state = &opts.world_time;
    let weather = state.weather();
    let (rain_level, thunder_level) = state.weather_levels();
    if weather == mc_world::world_time::Weather::Clear && rain_level == 0.0 && thunder_level == 0.0 {
        return Ok(());
    }
    let bodies = if state.weather_ramp_enabled() {
        crate::broadcast::weather_bodies_at(weather, rain_level, thunder_level)
    } else {
        crate::broadcast::weather_bodies(weather)
    };
    for body in bodies {
        write_packet_any(stream, packets::PLAY_GAME_EVENT_ID, &body, opts.threshold).await?;
    }
    debug!("play join weather sync conn_id={} weather={weather:?} rain={rain_level} thunder={thunder_level}", opts.conn_id);
    Ok(())
}

/// P103 Join 成就直补：reset=true 全量定义（1866 条）+ 已得进度一次，
/// 给本连接直写（内容全服静态、进度 per-player 快照；不进 hub 合并队列）。
/// 开关默认关（旧包流逐字节不变）。
async fn send_join_advancements<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
) -> io::Result<()> {
    let snapshot = opts
        .drops
        .as_ref()
        .map(|ds| ds.advancement_snapshot(opts.conn_id))
        .unwrap_or_default();
    let pkt = crate::advancements::join_update(&snapshot);
    let mut body = Vec::new();
    pkt.encode_body(&mut body);
    write_packet_any(stream, packets::PLAY_UPDATE_ADVANCEMENTS_S2C_ID, &body, opts.threshold).await?;
    debug!(
        "play join advancements sync conn_id={} added={} progress={}",
        opts.conn_id,
        pkt.added.len(),
        pkt.progress.len()
    );
    Ok(())
}

/// P18 Join 背包同步：读盘（缺文件=新背包+石头开局）→ 全量 Content。
/// 失败只记 debug，不阻断 Join（背包下次拾取/重进再同步）。
async fn send_join_inventory<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    profile: &mc_core::PlayerProfile,
    opts: &PlayOptions,
) {
    let Some(drops) = &opts.drops else { return };
    // P51：稳定 UUID 为存档主键，用户名仅作兼容镜像键；随机 v4 不再影响读盘。
    drops.load_inventory_with_uuid(opts.conn_id, &user_tag(profile), &profile.uuid.to_string());
    if let Err(e) = send_full_inventory(stream, opts, drops).await {
        debug!("play uuid={} join inventory send failed ({e})", profile.uuid);
    }
    // P31 Join 经验同步：XP>0 才发（新玩家 XP=0 与客户端默认一致，保持既有包序不变）。
    let has_xp = drops.with_inventory(opts.conn_id, |inv| inv.total_xp() > 0).unwrap_or(false);
    if has_xp {
        if let Err(e) = send_experience(stream, opts, drops).await {
            debug!("play uuid={} join experience send failed ({e})", profile.uuid);
        }
    }
    // P28.3 Join 选中同步：读盘恢复的 selected 经 S2C 0x6B 发给客户端。
    // 客户端重进默认选中 0 格，不发会造成"你看着选了 A，服务端按 B 出手"
    //（Q 扔错格/放错材料），且之后不再有纠正机会。
    // 只在非零时发送：新背包 selected=0 与客户端默认一致，无需多一个包
    //（所有既有 e2e 都是新背包，零包序影响）；切过槽又重进的才需要纠正。
    let selected = drops.with_inventory(opts.conn_id, |inv| inv.selected());
    if let Some(sel) = selected.filter(|s| *s != 0) {
        let body = packets::encode_set_held_slot_s2c(sel);
        if let Err(e) =
            write_packet_any(stream, packets::PLAY_SET_HELD_SLOT_S2C_ID, &body, opts.threshold)
                .await
        {
            debug!("play uuid={} join held sync failed ({e})", profile.uuid);
        }
    }
    // P40 Join 生存同步：新玩家默认满血/满饥饿/饱和=5 与客户端默认完全一致，
    // 发一个相同的 SetHealth 只会改变既有包序（403 个既有 e2e 一字不改必须全绿），
    // 故只在读盘得到的生存状态非满值时发送；非满值的重进/进食/受伤必发。
    let needs_health = drops
        .survival_state(opts.conn_id)
        .map(|s| s != mc_world::SurvivalState::full())
        .unwrap_or(false);
    if needs_health {
        if let Err(e) = super::survival_sync::send_set_health(stream, opts, drops, opts.conn_id).await {
            debug!("play uuid={} join health sync failed ({e})", profile.uuid);
        }
    }
    // P114 Join 效果恢复同步：`load_inventory` 已按存盘剩余恢复运行时表；
    // 开关开时逐条直写 UpdateMobEffect（entity=1，与饮用路径同口径）。
    // 无效果零包，既有包流不变；视者轨道在此时玩家实体未登记（enable_player
    // 在本函数之后），故只补本人（残留见 potion_effects 模块头）。
    if opts.potion_effects {
        for e in drops.active_effects(opts.conn_id) {
            let body = crate::potion_effects::update_body(crate::drop_state::PLAYER_ENTITY_ID, &e);
            if let Err(err) = write_packet_any(
                stream,
                packets::PLAY_UPDATE_MOB_EFFECT_S2C_ID,
                &body,
                opts.threshold,
            )
            .await
            {
                debug!("play uuid={} join effect sync failed ({err})", profile.uuid);
                break;
            }
        }
    }
}

/// 压缩感知写包：threshold>=0 走压缩帧，否则普通帧。
pub(crate) async fn write_packet_any<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut S, packet_id: i32, payload: &[u8], threshold: i32) -> io::Result<()> {
    if packets::compression_enabled(threshold) {
        write_packet_framed(stream, packet_id, payload, threshold).await
    } else {
        write_packet(stream, packet_id, payload).await
    }
}

/// 单块 ChunkData 包体：优先共享缓存（已编码 Vec<u8>），无缓存时直接生成+编码。
/// 缓存未绑定 MutableWorld 但 PlayOptions 带了可变世界时，走 override 路径单块生成。
fn play_chunk_body(
    world: &WorldGen,
    pos: mc_core::ChunkPos,
    cache: Option<&ChunkCache>,
    mutable: Option<&MutableWorld>,
) -> Arc<Vec<u8>> {
    match cache {
        Some(cache) => cache.body(pos),
        None => match mutable {
            Some(m) => Arc::new(encode_chunk_data_body_mutable(m, pos)),
            None => Arc::new(encode_chunk_data_body(world, pos)),
        },
    }
}

/// 发一批 ChunkData：ChunkBatchStart → N×ChunkData → ChunkBatchFinished(batch_size=N)。
/// 空批次不发（客户端 ChunkBatchSizeCalculator 只接受正 batch_size）。
/// 命中共享缓存时用 `ChunkCache::bodies` 并行生成缺失区块（初始 441 块的主要开销），
/// 无缓存旧入口仍逐个生成。
pub(crate) async fn send_chunk_batch<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    world: &WorldGen,
    add: &[mc_core::ChunkPos],
    threshold: i32,
    cache: Option<&ChunkCache>,
    mutable: Option<&MutableWorld>,
) -> io::Result<()> {
    if add.is_empty() {
        return Ok(());
    }
    let bodies: Vec<Arc<Vec<u8>>> = match cache {
        Some(cache) => cache.bodies(add),
        None => add.iter().map(|&pos| play_chunk_body(world, pos, None, mutable)).collect(),
    };
    write_packet_any(stream, packets::PLAY_CHUNK_BATCH_START_ID, &[], threshold).await?;
    for body in &bodies {
        write_packet_any(stream, packets::PLAY_CHUNK_DATA_ID, body.as_slice(), threshold).await?;
    }
    let mut body = Vec::new();
    mc_protocol::write_varint(add.len() as i32, &mut body);
    write_packet_any(stream, packets::PLAY_CHUNK_BATCH_FINISHED_ID, &body, threshold).await
}

/// 逐个发 UnloadChunk（0x26 forget_level_chunk）。
pub(crate) async fn send_unload_chunks<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut S, remove: &[mc_core::ChunkPos], threshold: i32) -> io::Result<()> {
    for pos in remove {
        let mut body = Vec::new();
        packets::UnloadChunk { chunk_x: pos.0, chunk_z: pos.1 }.encode_body(&mut body);
        write_packet_any(stream, packets::PLAY_UNLOAD_CHUNK_ID, &body, threshold).await?;
    }
    Ok(())
}

async fn send_join_sequence<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    profile: &mc_core::PlayerProfile,
    opts: &PlayOptions,
    view: &mut ChunkView,
    world: &WorldGen,
    cache: Option<&ChunkCache>,
    mutable: Option<&MutableWorld>,
) -> io::Result<(i64, Instant)> {
    let threshold = opts.threshold;
    let radius = view.radius();
    // LoginPlay 的 view_distance/simulation_distance 必须等于实际有效半径（不再是固定 10）。
    let mut body = Vec::new();
    packets::LoginPlay {
        view_distance: radius,
        simulation_distance: radius,
        seed: world.seed,
        ..Default::default()
    }
    .encode_body(&mut body);
    write_packet_any(stream, packets::PLAY_LOGIN_PLAY_ID, &body, threshold).await?;
    debug!("play {} login play sent view_distance={radius}", profile.username);
    let spawn = world.spawn_pos();
    let center = world.spawn_chunk();
    body.clear();
    packets::SetCenterChunk { chunk_x: center.0, chunk_z: center.1 }.encode_body(&mut body);
    write_packet_any(stream, packets::PLAY_SET_CENTER_CHUNK_ID, &body, threshold).await?;
    // 26.3 客户端要 Game Event LEVEL_CHUNKS_LOAD_START(type=13) 才离开 WaitingForServer。
    body.clear();
    packets::encode_game_event_level_chunks_load_start(&mut body);
    write_packet_any(stream, packets::PLAY_GAME_EVENT_ID, &body, threshold).await?;
    // 26.3 必须把区块包夹在 chunk_batch_start(0x0C) / chunk_batch_finished(0x0B) 之间，
    // 否则客户端一直停在“加载地形中…”。关键：SectionUpdateTracker.hasAllNeighbors 要求
    // 中心 section 的 4 正+4 斜邻居区块都存在，只发 1 块时 player section 永远不会编译，
    // 30s 后客户端超时放行。因此初始一批发送全部 `(2r+1)^2` 块（r=4 → 81，r=10 → 441），
    // 与 mc-server 视距队列 / ChunkView 一致。
    let update = view.plan(center);
    debug_assert_eq!(update.add.len(), view_chunk_count(radius));
    let started = Instant::now();
    send_chunk_batch(stream, world, &update.add, threshold, cache, mutable).await?;
    info!(
        "play join chunks sent uuid={} name={} conn_id={} count={} view_radius={} elapsed_ms={}",
        profile.uuid,
        profile.username,
        opts.conn_id,
        update.add.len(),
        radius,
        started.elapsed().as_millis()
    );
    body.clear();
    packets::PlayerPositionSync {
        teleport_id: 1,
        x: spawn.0 as f64 + 0.5, y: spawn.1 as f64, z: spawn.2 as f64 + 0.5,
        delta_x: 0.0, delta_y: 0.0, delta_z: 0.0,
        yaw: 0.0, pitch: 0.0, relatives: 0,
    }.encode_body(&mut body);
    write_packet_any(stream, packets::PLAY_PLAYER_POSITION_SYNC_ID, &body, threshold).await?;
    let keepalive_id = 1i64;
    body.clear();
    packets::KeepAliveS2C(keepalive_id).encode_body(&mut body);
    write_packet_any(stream, packets::PLAY_KEEPALIVE_S2C_ID, &body, threshold).await?;
    // P99：首跳 KeepAlive 的发送时刻随 id 一并返回（hub 注册后补记测 RTT）。
    Ok((keepalive_id, Instant::now()))
}

/// 压缩感知读包：threshold>=0 按压缩帧解析，否则普通帧。
pub(crate) async fn read_packet_any<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut S, threshold: i32) -> io::Result<(i32, Vec<u8>)> {
    if packets::compression_enabled(threshold) {
        read_packet_framed(stream, threshold).await
    } else {
        read_packet(stream).await
    }
}

/// 向 ECS 投递 Play 事件：不阻塞 net 线程；通道满/关闭只 debug（主循环用无界通道）。
pub(crate) fn emit_play_event(events: &Option<Sender<PlayEvent>>, ev: PlayEvent) {
    if let Some(tx) = events {
        if let Err(e) = tx.try_send(ev) {
            debug!("play event dropped ({e})");
        }
    }
}

pub(crate) fn user_tag(profile: &mc_core::PlayerProfile) -> String {
    profile.username.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn config_finish_sends_known_registry_tags_finish_in_order() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            config_finish(&mut s, packets::COMPRESSION_DISABLED_THRESHOLD).await.unwrap();
        });
        let mut c = tokio::net::TcpStream::connect(addr).await.unwrap();
        // 1. KnownPacks S2C（CB 0x0F，单vanilla包）。
        let (id, payload) = crate::framing::read_packet(&mut c).await.unwrap();
        assert_eq!(id, packets::CONFIG_KNOWN_PACKS_S2C_ID);
        let packs = packets::decode_config_known_packs_s2c(&payload).unwrap().0;
        assert_eq!(packs.packs.len(), 1);
        assert_eq!(packs.packs[0].namespace, "minecraft");
        // 2. 回 KnownPacks C2S（SB 0x07）。
        let mut kp = Vec::new();
        packets::encode_config_known_packs_c2s_packet(&packets::ConfigKnownPacks::vanilla(), &mut kp);
        use tokio::io::AsyncWriteExt;
        c.write_all(&kp).await.unwrap();
        // 3. Registry Data 32包（CB 0x07：原版全量同步注册表，包体与抓包逐字节一致）。
        for (_name, want) in packets::vanilla_config_777::VANILLA_CONFIG_REGISTRY_BODIES_777 {
            let (id, payload) = crate::framing::read_packet(&mut c).await.unwrap();
            assert_eq!(id, packets::CONFIG_REGISTRY_DATA_S2C_ID);
            assert_eq!(&payload, want);
        }
        // 4. Update Tags 1包（CB 0x0E：原版全量 15 个注册表）。
        let (id, payload) = crate::framing::read_packet(&mut c).await.unwrap();
        assert_eq!(id, packets::CONFIG_UPDATE_TAGS_S2C_ID);
        assert_eq!(payload, packets::vanilla_config_777::VANILLA_CONFIG_UPDATE_TAGS_BODY_777);
        // 5. Finish S2C → 回 Finish Ack。
        let (id, payload) = crate::framing::read_packet(&mut c).await.unwrap();
        assert_eq!(id, packets::CONFIG_FINISH_S2C_ID);
        packets::decode_config_finish_s2c(&payload).unwrap();
        let mut ack = Vec::new();
        packets::encode_config_finish_ack_packet(&mut ack);
        c.write_all(&ack).await.unwrap();
        server.await.unwrap();
    }

    #[tokio::test]
    async fn config_finish_rejects_wrong_known_packs_id() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            assert!(config_finish(&mut s, packets::COMPRESSION_DISABLED_THRESHOLD).await.is_err());
        });
        let mut c = tokio::net::TcpStream::connect(addr).await.unwrap();
        let _ = crate::framing::read_packet(&mut c).await.unwrap();
        crate::framing::write_packet(&mut c, 0x7F, &[]).await.unwrap();
        server.await.unwrap();
    }

    #[tokio::test]
    async fn config_finish_rejects_wrong_ack_id() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            assert!(config_finish(&mut s, packets::COMPRESSION_DISABLED_THRESHOLD).await.is_err());
        });
        let mut c = tokio::net::TcpStream::connect(addr).await.unwrap();
        // 先走完 KnownPacks 往返 + 读掉 4 个 Registry + 1 个 Update Tags，再在 Finish 处错包。
        let _ = crate::framing::read_packet(&mut c).await.unwrap();
        let mut kp = Vec::new();
        packets::encode_config_known_packs_c2s_packet(&packets::ConfigKnownPacks::vanilla(), &mut kp);
        use tokio::io::AsyncWriteExt;
        c.write_all(&kp).await.unwrap();
        for _ in 0..5 {
            let _ = crate::framing::read_packet(&mut c).await.unwrap();
        }
        crate::framing::write_packet(&mut c, 0x7F, &[]).await.unwrap();
        server.await.unwrap();
    }

    #[tokio::test]
    async fn enter_play_sends_join_then_reads_keepalive_echo() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let profile = mc_core::PlayerProfile { uuid: packets::offline_uuid("Steve"), username: "Steve".into() };
        let server = tokio::spawn(async move {
            let (s, peer) = listener.accept().await.unwrap();
            enter_play(s, peer, profile, packets::COMPRESSION_DISABLED_THRESHOLD).await.unwrap();
        });
        let mut c = tokio::net::TcpStream::connect(addr).await.unwrap();
        // 读完整 Join 序列：4 包头 + 81 块 ChunkData + BatchFinished/Pos/KeepAlive。
        for _ in 0..88 {
            let _ = crate::framing::read_packet(&mut c).await.unwrap();
        }
        // 回一个 keepalive echo，服务端只log不断开；随后客户端断开，服务端正常退出
        let mut b = Vec::new();
        packets::KeepAliveC2S(1).encode_body(&mut b);
        crate::framing::write_packet(&mut c, packets::PLAY_KEEPALIVE_C2S_ID, &b).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        drop(c);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn enter_play_accepts_movement_packets_without_disconnect() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let profile = mc_core::PlayerProfile { uuid: packets::offline_uuid("Alex"), username: "Alex".into() };
        let server = tokio::spawn(async move {
            let (s, peer) = listener.accept().await.unwrap();
            enter_play(s, peer, profile, packets::COMPRESSION_DISABLED_THRESHOLD).await.unwrap();
        });
        let mut c = tokio::net::TcpStream::connect(addr).await.unwrap();
        // 读完整 Join 序列（4 + 81 + 3 包），否则服务端写满 socket 缓冲会阻塞。
        for _ in 0..88 {
            let _ = crate::framing::read_packet(&mut c).await.unwrap();
        }
        // 依次发 0x1E/0x1F/0x20/0x21，服务端转发 ECS（本测试无通道，只log）且不断开；
        // 坐标保持在出生区块，避免触发跨区块动态补发。
        let spawn = WorldGen::new(DEFAULT_SEED).spawn_pos();
        let x = spawn.0 as f64 + 0.5;
        let z = spawn.2 as f64 + 0.5;
        let mut body = Vec::new();
        packets::MovePlayerPos { x, y: 80.0, z, on_ground: true, horizontal_collision: false }
            .encode_body(&mut body);
        crate::framing::write_packet(&mut c, packets::PLAY_MOVE_POS_C2S_ID, &body).await.unwrap();
        body.clear();
        packets::MovePlayerPosRot { x, y: 80.0, z, yaw: 90.0, pitch: 0.0, on_ground: true, horizontal_collision: false }
            .encode_body(&mut body);
        crate::framing::write_packet(&mut c, packets::PLAY_MOVE_POSROT_C2S_ID, &body).await.unwrap();
        body.clear();
        packets::MovePlayerRot { yaw: 180.0, pitch: 0.0, on_ground: false, horizontal_collision: false }
            .encode_body(&mut body);
        crate::framing::write_packet(&mut c, packets::PLAY_MOVE_ROT_C2S_ID, &body).await.unwrap();
        body.clear();
        packets::MovePlayerFlags { on_ground: true, horizontal_collision: false }.encode_body(&mut body);
        crate::framing::write_packet(&mut c, packets::PLAY_MOVE_FLAGS_C2S_ID, &body).await.unwrap();
        // 300ms内不应EOF（连接仍开着）
        match tokio::time::timeout(std::time::Duration::from_millis(300), crate::framing::read_packet(&mut c)).await {
            Err(_) => {} // 超时=服务端没发新包但连接仍开着，符合预期
            Ok(Ok(_)) => {} // 若收到keepalive重发也算连接正常
            Ok(Err(e)) => panic!("server closed play after movement packets: {e:?}"),
        }
        drop(c);
        server.await.unwrap();
    }

    /// P122：以给定共享时间状态进服，收集 Join 全程 `total` 帧后断开。
    async fn join_frames_with_world_time(
        state: Arc<mc_world::world_time::WorldTimeState>,
        total: usize,
    ) -> Vec<(i32, Vec<u8>)> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let profile = mc_core::PlayerProfile { uuid: packets::offline_uuid("TimeSync"), username: "TimeSync".into() };
        let server = tokio::spawn(async move {
            let (s, peer) = listener.accept().await.unwrap();
            let opts = PlayOptions::new(packets::COMPRESSION_DISABLED_THRESHOLD, DEFAULT_SEED, 2)
                .with_conn_id(991)
                .with_world_time(state);
            enter_play_with_options(s, peer, profile, opts).await.unwrap();
        });
        let mut c = tokio::net::TcpStream::connect(addr).await.unwrap();
        let mut frames = Vec::new();
        for _ in 0..total {
            frames.push(crate::framing::read_packet(&mut c).await.unwrap());
        }
        drop(c);
        server.await.unwrap();
        frames
    }

    /// P122：开启时间同步 + 渐变时 Join 直补当前 tick（夜晚相位）与中途等级；
    /// 关闭（库缺省）时 Join 零时间/天气包，既有包序逐字节不变。
    #[tokio::test]
    async fn join_syncs_current_time_and_mid_ramp_weather_only_when_enabled() {
        let state = Arc::new(mc_world::world_time::WorldTimeState::default());
        state.set_time_sync(true);
        state.set_weather_ramp(true);
        state.set_tick(mc_world::world_time::DEFAULT_NIGHT_TICK);
        state.set_weather(mc_world::world_time::Weather::Rain, None);
        for _ in 0..50 {
            state.advance_tick_report();
        }
        assert_eq!(state.weather_levels(), (0.5, 0.0));
        let expected_tick = state.tick();
        // 基准 32 帧（LoginPlay + 31）+ set_time 1 + 天气 3 = 36。
        let frames = join_frames_with_world_time(Arc::clone(&state), 36).await;
        let time_positions: Vec<usize> = frames.iter().enumerate()
            .filter(|(_, (id, _))| *id == packets::PLAY_SET_TIME_ID).map(|(i, _)| i).collect();
        assert_eq!(time_positions.len(), 1, "exactly one join set_time: {:?}", frames.iter().map(|f| f.0).collect::<Vec<_>>());
        let time_body = &frames[time_positions[0]].1;
        assert_eq!(time_body.len(), 9, "set_time body is i64 + bool");
        assert_eq!(i64::from_be_bytes(time_body[..8].try_into().unwrap()), expected_tick);
        assert_eq!(time_body[8], 1, "join set_time must let client keep advancing");
        let weather: Vec<(usize, mc_protocol::packets::GameEvent)> = frames.iter().enumerate()
            .filter(|(_, (id, _))| *id == packets::PLAY_GAME_EVENT_ID)
            .filter_map(|(i, (_, body))| {
                let ev = packets::GameEvent::decode_body(body).unwrap().0;
                (ev.reason != packets::GAME_EVENT_LEVEL_CHUNKS_LOAD_START).then_some((i, ev))
            }).collect();
        assert_eq!(weather.len(), 3, "join weather is exactly 3 packets while ramping");
        assert!(time_positions[0] < weather[0].0, "set_time must precede join weather");
        assert_eq!(weather.iter().map(|(_, e)| e.reason).collect::<Vec<_>>(), vec![1, 7, 8]);
        assert_eq!(weather[1].1.value, 0.5, "mid-ramp join must carry current rain level, not final");
        assert_eq!(weather[2].1.value, 0.0);

        // 库缺省（同步/渐关闭、晴）：32 帧基准序里无 set_time、无天气三包。
        let plain = Arc::new(mc_world::world_time::WorldTimeState::default());
        let frames = join_frames_with_world_time(plain, 32).await;
        assert!(frames.iter().all(|(id, _)| *id != packets::PLAY_SET_TIME_ID), "disabled sync must send no set_time");
        let weather_reasons: Vec<u8> = frames.iter()
            .filter(|(id, _)| *id == packets::PLAY_GAME_EVENT_ID)
            .map(|(_, body)| packets::GameEvent::decode_body(body).unwrap().0.reason)
            .filter(|r| *r != packets::GAME_EVENT_LEVEL_CHUNKS_LOAD_START)
            .collect();
        assert!(weather_reasons.is_empty(), "clear+disabled join must send no weather packets: {weather_reasons:?}");
    }

    #[tokio::test]
    async fn join_sequence_uses_options_view_radius_and_disconnect_event() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = crossbeam_channel::unbounded::<PlayEvent>();
        let profile = mc_core::PlayerProfile { uuid: packets::offline_uuid("Radius"), username: "Radius".into() };
        let server = tokio::spawn(async move {
            let (s, peer) = listener.accept().await.unwrap();
            let opts = PlayOptions::new(packets::COMPRESSION_DISABLED_THRESHOLD, DEFAULT_SEED, 2)
                .with_conn_id(77)
                .with_events(tx);
            enter_play_with_options(s, peer, profile, opts).await.unwrap();
        });
        let mut c = tokio::net::TcpStream::connect(addr).await.unwrap();
        // LoginPlay + SetCenter + GameEvent + BatchStart + 25 ChunkData + Finished/Pos/KeepAlive.
        let (id, payload) = crate::framing::read_packet(&mut c).await.unwrap();
        assert_eq!(id, packets::PLAY_LOGIN_PLAY_ID);
        let (login, _) = packets::LoginPlay::decode_body(&payload).unwrap();
        assert_eq!(login.view_distance, 2, "LoginPlay view_distance must match effective radius");
        assert_eq!(login.simulation_distance, 2);
        let mut chunks = 0;
        let mut finished = None;
        for _ in 0..(3 + 25 + 3) {
            let (id, payload) = crate::framing::read_packet(&mut c).await.unwrap();
            match id {
                packets::PLAY_CHUNK_DATA_ID => chunks += 1,
                packets::PLAY_CHUNK_BATCH_FINISHED_ID => finished = Some(payload),
                _ => {}
            }
        }
        assert_eq!(chunks, 25);
        let (batch_size, _) = mc_protocol::read_varint(finished.as_ref().unwrap()).unwrap();
        assert_eq!(batch_size, 25);
        let peer = c.local_addr().unwrap();
        drop(c);
        // 连接结束后恰好一个 Disconnect（带 conn_id；addr 是客户端 peer 地址）。
        let ev = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(ev) = rx.try_recv() {
                    return ev;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("disconnect event");
        match ev {
            PlayEvent::Disconnect { addr: ev_addr, conn_id } => {
                assert_eq!(conn_id, 77);
                assert_eq!(ev_addr, peer, "Disconnect must carry the accepted peer addr");
            }
            other => panic!("expected Disconnect, got {other:?}"),
        }
        server.await.unwrap();
    }
}
