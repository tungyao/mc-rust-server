//! drop_state: 掉落物实体 + 背包的 net 线程共享状态，只兼容 26.3/777。
//!
//! 设计（P17 模式的延续）：socket 仍在 net 线程，ECS 没有写通道，因此掉落物的
//! 生成/同步/拾取判定与背包同步都在 net 线程完成（权威逻辑见
//! `mc_world::{ItemEntities, PlayerInventory}` 纯逻辑模块，本文件只做
//! 并发容器 + 存档 + 发包所需的派生状态）。
//!
//! - `items`：全服唯一的 `ItemEntities`（entity_id 全局自增，`next_id` 从 1000 起，
//!   与 LoginPlay entity_id=1 不冲突，永不复用，重启后从 1000 重新开始）。
//! - `orbs`（P31）：独立的 `XpOrbEntities` 经验球池，共用上面的全局 id 分配；
//!   物理与 items 同在全服唯一 ticker 推进，拾取/视距同步在连接侧做。
//! - `inventories`：conn_id → 背包；Join 时按用户名读盘（缺文件=新背包+石头开局），
//!   拾取/放置/断线时刷盘（`player-<user>-<seed>.dat`，seed 隔离；键用用户名而非 uuid，
//!   因离线模式 uuid 每次随机，见 `mc_world::inventory` 文档）。
//! - `known`：conn_id → 该连接已见实体（视距过滤：离开视距发 Remove，进入补发）。
//!
//! 本文件为目录模块门面（P91 纯拆分，零行为变更）：类型见 `sessions`，
//! struct 定义与构造见 `state`，ticker 见 `tick`，生长见 `growth`，
//! 背包/身份见 `inventory`，计时认领见 `timer_io`，生存见 `survival`，
//! 玩法开关见 `gameplay`，会话落盘见 `session_persist`。

mod advancements;
mod bow_hold; // P128：玩家拉弓 pending 表（登记/摘除/取消；发射结算在 login_route::bow）
pub mod creative; // P104：创造快捷栏 9 格 per-conn 状态
mod drink_hold; // P117：蓄饮 pending 表（登记/取消/到期摘取；结算在 potion_drink）
mod ender_chest; // P126：末影箱 per-player 异空间会话/落盘（与坐标箱分表隔离）
mod gameplay;
mod mob_effects;
mod growth;
mod mob; // P102：生物池接入（开关/队列/known/已同步位置/落盘恢复，sync 发包在 crate::mob_sync）
mod projectile; // P125：箭池接入（落子/命中结算/独立 known，sync 发包在 crate::projectile_sync；不落盘）
mod hostile; // P109：敌对 AI tick（唯一 ticker 内）+ 玩家受伤结算/反馈包
mod inventory;
mod lingering; // P123：区域效果云池（滞留药水落地生成/唯一 ticker 推进/独立 known，sync 发包在 crate::lingering_sync）
mod session_persist;
mod sessions;
mod state;
mod survival;
#[cfg(test)]
mod tests;
mod tick;
mod timer_io;
mod trading; // P108：交易会话 + 使用次数/库存（admin 只入队/写状态，不直写 socket）
mod vehicle; // P107：载具开关/单乘客登记/断线清理（本体复用生物池）

pub use drink_hold::DRINK_HOLD_TICKS;
pub use gameplay::{enchant_code, gamemode_code, stat_name};
pub use mob_effects::AppliedEffect;
pub use lingering::{
    CloudSyncedState, LingeringCloud, CLOUD_APPLICATION_INTERVAL_TICKS, CLOUD_DURATION_TICKS,
    CLOUD_INSTANT_FACTOR, CLOUD_MIN_RADIUS, CLOUD_RADIUS_ON_USE, CLOUD_RADIUS_PER_TICK,
    CLOUD_REAPPLICATION_DELAY_TICKS, CLOUD_WAIT_TICKS, lingering_cloud_entity_type_id,
    LINGERING_INITIAL_RADIUS,
};
pub use mob::MobSyncedState;
pub use projectile::ArrowSyncedState;
pub use sessions::{
    AnvilSession, BrewSession, CampfireSession, ChestSession, ChestWatch, Craft9Session, DragState,
    EnchantSession, EnderChestSession, EnderChestWatch, FurnaceSession, PendingBow, PendingDrink,
    SmithSession, StoneSession,
};
pub use state::{
    DropState, DEFAULT_HUNGER_TICKS, DEFAULT_STARVATION_TICKS, DROP_TICK_MS, FIRST_DROP_ENTITY_ID,
    PLAYER_ENTITY_ID, STARTER_STONE_COUNT,
};
