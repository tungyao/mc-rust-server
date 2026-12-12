//! bow: P128 玩家持普通弓拉弓/松开射箭（C2S Use Item 0x43 开始蓄力 +
//! C2S PlayerAction RELEASE_USE_ITEM(6) 松开发射，只兼容 26.3/777）。
//!
//! 客户端行为真值（双源，沿用本仓已确认结论）：
//! - 右键持弓进入使用状态：既有 Use Item(0x43) 路径即「开始使用手持物品」
//!   （与既有喝药/进食/投掷瓶同入口）；vanilla `BowItem.use` 在右键时调
//!   `startUsingItem` 进入拉弓使用态（yarn 26.x BowItem 文档：`use` 在开始
//!   使用时被调、`onStoppedUsing` 在停止使用时被调，`getPullProgress` 按
//!   使用 tick 算拉力）。本服据此在 Use Item 命中普通弓时登记 pending。
//! - 松开右键发 RELEASE_USE_ITEM=6：三源见
//!   `packets::PLAYER_ACTION_RELEASE_USE_ITEM` 常量注（Pumpkin 26.3 移位
//!   映射 + vanilla 26.3 反编译枚举序 + mineflayer javap 对照；wiki 旧表 5
//!   已判定过期不采信）。松开包位置恒 0/0/0、无准星信息，发射方向取连接侧
//!   现行 `last_look`（移动包维护的最近 yaw/pitch），与 vanilla 服务端在
//!   停止使用时用实装当前旋转同构。
//! - 蓄力以 tick 计：拉力曲线/满弓 20 tick/最小拉力 0.1 的口径与出处见
//!   `mc_world::projectile` 的 P128 常量注（wiki Ranged attack charge time
//!   表 + vanilla 拉力曲线形，本轮简化等级 L1 写明在常量处）。
//!
//! 结算口径：
//! - 蓄力 tick 只取唯一全局 ticker 的 `DropState::tick_count`：开始时记
//!   快照，松开时作差；连接侧不读墙钟、不自排计时器。
//! - 松开复核顺序（先验核后扣箭）：pending 存在 → 未死亡 → 手持槽仍为
//!   登记时的普通弓 → 拉力达标 → （生存）背包内有箭可扣。任一失败不射、
//!   不消耗（pending 已摘除）。
//! - 消耗：生存扣背包内第一支 `minecraft:arrow`（槽序扫描、整栈计数减 1，
//!   扣后单槽同步 + 刷盘，与喝药单槽同步同口径）；创造不消耗。创造判定
//!   复用现行口径：`hub.gamemode(conn) == GameMode::Creative`（与 mod.rs
//!   创造挖掘/放置不消耗手持同一判定源）；无 hub 时按生存处理。
//! - 发射：眼位 = 脚点 + `EYE_HEIGHT`，方向 = `look_dir(last_look)`，经
//!   `mc_world::player_bow_shot` 解算后以 `ProjectileOwner::Player(conn)`
//!   入 P125 箭池（只入池不推进物理，命中结算/同步全复用 P125）。拉弓
//!   动画不做（无已验持弓姿态通道，同 P125 骷髅口径，见 drop_state 头）。
//! - 与蓄饮独立：本模块不读 `drink_hold`/`potion_effects` 任一开关
//!   （判断依据见 `drop_state::bow_hold` 模块头）。
//!
//! 范围外沿用旧口径：十字弓不登记（右键仍走既有路径：非食物/非药水即
//! 纯 Ack）；对着方块右键的 UseItemOn 路径不登记拉弓（客户端瞄准方块时
//! 发哪条使用包未在本仓双源确认，残留见回报，不猜包）；附魔弓（力量/
//! 火焰/冲击/∞）组件不解析，伤害/箭消耗按普通弓简化。

use super::drop_sync::look_dir;
use super::login::{write_packet_any, PlayOptions};
use crate::drop_state::{DropState, PendingBow};
use mc_protocol::packets;
use mc_world::projectile::ArrowEntity;
use std::io;
use tokio::io::{AsyncRead, AsyncWrite};

/// `minecraft:bow` 物品 id（mc-world 编译期查生成表；十字弓为不同物品，不在本轮）。
const ITEM_BOW: i32 = mc_world::drops::ITEM_BOW;
/// `minecraft:arrow` 物品 id（编译期查生成表；普通箭弹药，谱箭/药水箭不算）。
const ITEM_ARROW: i32 = mc_world::drops::ITEM_ARROW;

/// 一次松开结算的结果（状态通道无关部分）：由 `settle_bow_release` 产出，
/// 连接侧随后按 `Fired` 做单槽同步 + 刷盘，其余结果零发包、零消耗。
#[derive(Debug, PartialEq)]
pub(crate) enum BowRelease {
    /// 无进行态拉弓（松开与拉弓无关）：调用方按既有释放口径处理。
    NoPending,
    /// 玩家已死亡：取消，不射不消耗。
    Dead,
    /// 手持槽已不是登记时的普通弓：取消，不射不消耗。
    Disarmed,
    /// 蓄力太短（拉力 < 最小门槛）：不射、不消耗。
    TooShort { charge_ticks: u64, pull: f64 },
    /// 生存且背包内无箭：不射、不消耗。
    NoAmmo,
    /// 已发射入池。`consumed_slot` 为生存扣箭的槽下标（创造为 None）。
    Fired {
        arrow: ArrowEntity,
        charge_ticks: u64,
        pull: f64,
        consumed_slot: Option<usize>,
    },
    /// 入池失败（构造上不可达的兜底，弹药尚未扣）：不消耗、不发射。
    SpawnFailed,
}

/// 手持槽解析（hand：0=主手选中槽、1=副手 45；其余越界 → None）。
/// 与 `potion_drink::held_slot_idx` 同口径（该函数为模块私有，此处同形复刻，
/// 不改动喝药模块）。
fn held_slot_idx(drops: &DropState, conn_id: u64, hand: i32) -> Option<usize> {
    let idx = match hand {
        0 => drops
            .with_inventory(conn_id, |inv| inv.selected_slot_index())
            .unwrap_or(usize::MAX),
        1 => 45usize,
        _ => return None,
    };
    if idx == usize::MAX || idx >= mc_world::inventory::SLOT_COUNT {
        return None;
    }
    Some(idx)
}

/// 拉弓开始（Use Item 命中普通弓时）：手持普通弓才登记 pending
/// （开始 tick 取全局 ticker 的 `tick_count` 快照），不扣箭、不发包
/// （调用方仍回 Ack，客户端按 vanilla 本地预测进入拉弓姿态，本服不做
/// 拉弓动画同步）。已有 pending 时保留首个登记（蓄力起点不重置）。
/// 返回 true = 已确认进入拉弓（调用方跳过进食等后续路径）。
/// 不读 `drink_hold`/`potion_effects`：与蓄饮开关独立（见模块头）。
pub(crate) fn begin_bow_draw(opts: &PlayOptions, drops: &DropState, hand: i32) -> bool {
    let Some(idx) = held_slot_idx(drops, opts.conn_id, hand) else {
        return false;
    };
    let held = drops
        .with_inventory(opts.conn_id, |inv| inv.get(idx))
        .flatten();
    let Some((item_id, count)) = held else {
        return false;
    };
    if item_id != ITEM_BOW || count <= 0 {
        return false;
    }
    if drops.pending_bow(opts.conn_id).is_some() {
        return true; // 已在拉弓：保留首个开始 tick，不重置蓄力
    }
    drops.begin_pending_bow(
        opts.conn_id,
        PendingBow {
            slot_idx: idx,
            hand,
            item_id,
            start_tick: drops.tick_count(),
        },
    );
    true
}

/// 松开结算主体（无 socket）：摘 pending → 复核（死亡/手持/拉力/弹药）→
/// 生存扣 1 支箭 → 经 `mc_world::player_bow_shot` 解算并入 P125 箭池。
/// `now_tick` 由连接侧传入 `DropState::tick_count` 现值（唯一全局 ticker
/// 的计数，本函数不读墙钟、不推进时间）；`creative` 由连接侧按 hub
/// gamemode 现行判定传入。弹药先只读复核、解算落子成功后才扣箭
/// （落子失败在构造上不可达：解算已验有限且 alloc_id 为新鲜唯一 id；
/// 兜底 SpawnFailed 在扣箭前返回，绝不静默吞箭）。
pub(crate) fn settle_bow_release(
    drops: &DropState,
    conn_id: u64,
    now_tick: u64,
    feet: (f64, f64, f64),
    look: (f32, f32),
    creative: bool,
) -> BowRelease {
    let Some(pending) = drops.take_pending_bow(conn_id) else {
        return BowRelease::NoPending;
    };
    if drops.survival_state(conn_id).is_some_and(|s| s.is_dead()) {
        return BowRelease::Dead;
    }
    // 复核手持槽仍是登记时的普通弓（绕过取消钩子的背包改动在此兜底）。
    let held = drops
        .with_inventory(conn_id, |inv| inv.get(pending.slot_idx))
        .flatten();
    let Some((item_id, count)) = held else {
        return BowRelease::Disarmed;
    };
    if item_id != pending.item_id || item_id != ITEM_BOW || count <= 0 {
        return BowRelease::Disarmed;
    }
    let charge_ticks = now_tick.saturating_sub(pending.start_tick);
    let pull = mc_world::player_bow_pull(charge_ticks);
    if pull < mc_world::PLAYER_BOW_MIN_PULL {
        return BowRelease::TooShort { charge_ticks, pull };
    }
    let dir = look_dir(look.0, look.1);
    let eye = (feet.0, feet.1 + mc_world::EYE_HEIGHT, feet.2);
    let Some(shot) = mc_world::player_bow_shot(conn_id, eye, dir, charge_ticks) else {
        // 拉力已达标后只剩方向/眼位非有限可能：不射不消耗（异常输入兜底）。
        return BowRelease::Disarmed;
    };
    // 弹药复核（只读）：创造不消耗（现行创造不消耗口径）；生存背包内须有箭。
    if !creative {
        let has_ammo = drops
            .with_inventory(conn_id, |inv| {
                (0..mc_world::inventory::SLOT_COUNT).any(|idx| {
                    inv.get(idx)
                        .is_some_and(|(id, c)| id == ITEM_ARROW && c > 0)
                })
            })
            .unwrap_or(false);
        if !has_ammo {
            return BowRelease::NoAmmo;
        }
    }
    let Some(arrow) = drops.spawn_player_arrow(&shot) else {
        return BowRelease::SpawnFailed;
    };
    // 落子成功后扣箭（同连接处理串行，复核与扣除间无其它扣箭源；扣除
    // 复扫首支普通箭栈减 1。复扫落空只可能来自并发背包操作竞态，此时
    // 本箭按未扣成功结算（consumed_slot=None），残留见回报）。
    let consumed_slot: Option<usize> = if creative {
        None
    } else {
        drops
            .with_inventory(conn_id, |inv| {
                let mut hit: Option<usize> = None;
                for idx in 0..mc_world::inventory::SLOT_COUNT {
                    if let Some((id, c)) = inv.get(idx) {
                        if id == ITEM_ARROW && c > 0 {
                            if c > 1 {
                                inv.set_slot(idx, Some((id, c - 1)));
                            } else {
                                inv.set_slot(idx, None);
                            }
                            hit = Some(idx);
                            break;
                        }
                    }
                }
                hit
            })
            .flatten()
    };
    BowRelease::Fired {
        arrow,
        charge_ticks,
        pull,
        consumed_slot,
    }
}

/// 松开开火（连接侧 RELEASE_USE_ITEM 分支调用）：结算后仅当生存扣箭时
/// 单槽同步扣箭槽 + 刷盘（与喝药即时路同发包通道/包序，位于 Ack——释放
/// 本身不回 Ack，见 mod.rs 分支）；其余结果零发包。方向用连接侧现行
/// `last_look`，位置用现行 `last_pos`。返回结算结果供调用方记日志。
pub(crate) async fn release_bow_shot<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    drops: &DropState,
    feet: (f64, f64, f64),
    look: (f32, f32),
) -> io::Result<BowRelease> {
    // 现行创造判定复用：hub gamemode（与 mod.rs 创造挖掘/放置同源）。
    let creative = opts
        .hub
        .as_ref()
        .map(|h| h.gamemode(opts.conn_id) == crate::broadcast::GameMode::Creative)
        .unwrap_or(false);
    let outcome = settle_bow_release(
        drops,
        opts.conn_id,
        drops.tick_count(),
        feet,
        look,
        creative,
    );
    if let BowRelease::Fired {
        consumed_slot: Some(idx),
        ..
    } = &outcome
    {
        let (slot, state) = drops
            .with_inventory(opts.conn_id, |inv| {
                (inv.protocol_slot(*idx), inv.next_state())
            })
            .expect("inventory was present above");
        let mut body = Vec::new();
        packets::SetContainerSlot {
            window_id: packets::PLAYER_INVENTORY_WINDOW_ID,
            state_id: state,
            slot: *idx as i16,
            data: slot,
        }
        .encode_body(&mut body);
        write_packet_any(
            stream,
            packets::PLAY_SET_CONTAINER_SLOT_S2C_ID,
            &body,
            opts.threshold,
        )
        .await?;
        if let Some(tag) = drops.player_tag(opts.conn_id) {
            drops.save_inventory(opts.conn_id, &tag);
        }
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(tag: &str, ammo: i32) -> DropState {
        let dir = std::env::temp_dir().join(format!("mc-p128-bow-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ds = DropState::new(dir, 1);
        ds.load_inventory(1, "Archer");
        ds.with_inventory(1, |inv| {
            inv.set_slot(36, Some((ITEM_BOW, 1)));
            if ammo > 0 {
                inv.set_slot(37, Some((ITEM_ARROW, ammo)));
            }
        });
        ds
    }

    fn opts() -> PlayOptions {
        // 注意：不设 drink_hold/potion_effects——拉弓须与蓄饮开关独立工作。
        PlayOptions::new(-1, 1, 2).with_conn_id(1)
    }

    fn arrow_count(ds: &DropState) -> Option<(i32, i32)> {
        ds.with_inventory(1, |inv| inv.get(37)).flatten()
    }

    fn begin(ds: &DropState) -> bool {
        begin_bow_draw(&opts(), ds, 0)
    }

    #[test]
    fn full_draw_fires_at_full_power_and_consumes_one() {
        let ds = setup("full", 8);
        assert!(begin(&ds));
        assert!(ds.pending_bow(1).is_some(), "登记拉弓（与蓄饮表隔离）");
        assert!(ds.pending_drink(1).is_none(), "拉弓不进蓄饮表");
        match settle_bow_release(&ds, 1, 20, (0.5, 64.0, 0.5), (0.0, 0.0), false) {
            BowRelease::Fired {
                arrow,
                charge_ticks,
                pull,
                consumed_slot,
            } => {
                assert_eq!(charge_ticks, 20);
                assert!((pull - 1.0).abs() < 1e-12, "满弓拉力 {pull}");
                assert_eq!(consumed_slot, Some(37));
                assert_eq!(arrow.entity_type_id, 6, "arrow type id from registry");
                assert_eq!(
                    arrow.owner,
                    Some(mc_world::ProjectileOwner::Player(1)),
                    "owner = 玩家"
                );
                let speed =
                    (arrow.vel.0.powi(2) + arrow.vel.1.powi(2) + arrow.vel.2.powi(2)).sqrt();
                assert!((speed - 30.0).abs() < 1e-9, "满弓速度金例 {speed}");
                assert!(
                    (arrow.damage - 4.0).abs() < 1e-6,
                    "满弓伤害金例 {}",
                    arrow.damage
                );
            }
            other => panic!("expected Fired, got {other:?}"),
        }
        assert_eq!(arrow_count(&ds), Some((ITEM_ARROW, 7)), "生存扣 1 支箭");
        assert!(ds.pending_bow(1).is_none(), "发射后 pending 摘除");
        let pool = ds.arrow_snapshots();
        assert_eq!(pool.len(), 1, "箭已入 P125 池待 ticker 推进");
        assert_eq!(pool[0].damage, 4.0);
    }

    #[test]
    fn half_draw_fires_weaker() {
        let ds = setup("half", 8);
        assert!(begin(&ds));
        match settle_bow_release(&ds, 1, 10, (0.5, 64.0, 0.5), (-90.0, 0.0), false) {
            BowRelease::Fired { arrow, pull, .. } => {
                assert!((pull - 5.0 / 12.0).abs() < 1e-12, "半弓拉力 {pull}");
                let speed =
                    (arrow.vel.0.powi(2) + arrow.vel.1.powi(2) + arrow.vel.2.powi(2)).sqrt();
                assert!((speed - 12.5).abs() < 1e-9, "半弓速度金例 {speed}");
                assert!(
                    (arrow.damage - 4.0 * 5.0 / 12.0).abs() < 1e-6,
                    "半弓伤害金例 {}",
                    arrow.damage
                );
                assert!(arrow.vel.0 > 12.0, "yaw -90 朝 +X: vx {}", arrow.vel.0);
            }
            other => panic!("expected Fired, got {other:?}"),
        }
        assert_eq!(arrow_count(&ds), Some((ITEM_ARROW, 7)));
    }

    #[test]
    fn too_short_never_fires_or_consumes() {
        let ds = setup("short", 8);
        assert!(begin(&ds));
        match settle_bow_release(&ds, 1, 2, (0.5, 64.0, 0.5), (0.0, 0.0), false) {
            BowRelease::TooShort { charge_ticks, pull } => {
                assert_eq!(charge_ticks, 2);
                assert!(pull < mc_world::PLAYER_BOW_MIN_PULL);
            }
            other => panic!("expected TooShort, got {other:?}"),
        }
        assert_eq!(arrow_count(&ds), Some((ITEM_ARROW, 8)), "太短不消耗");
        assert!(ds.arrow_snapshots().is_empty(), "太短不射");
        assert!(ds.pending_bow(1).is_none(), "松开后 pending 已摘除");
        assert_eq!(
            settle_bow_release(&ds, 1, 100, (0.5, 64.0, 0.5), (0.0, 0.0), false),
            BowRelease::NoPending,
            "再次松开无进行态"
        );
    }

    #[test]
    fn no_ammo_survival_never_fires() {
        let ds = setup("noammo", 0);
        assert!(begin(&ds), "无箭时仍可登记（发射时复核弹药）");
        assert_eq!(
            settle_bow_release(&ds, 1, 20, (0.5, 64.0, 0.5), (0.0, 0.0), false),
            BowRelease::NoAmmo
        );
        assert!(ds.arrow_snapshots().is_empty(), "没箭不射");
    }

    #[test]
    fn creative_fires_without_consuming() {
        let ds = setup("creative", 8);
        assert!(begin(&ds));
        match settle_bow_release(&ds, 1, 20, (0.5, 64.0, 0.5), (0.0, 0.0), true) {
            BowRelease::Fired { consumed_slot, .. } => {
                assert_eq!(consumed_slot, None, "创造不消耗");
            }
            other => panic!("expected Fired, got {other:?}"),
        }
        assert_eq!(arrow_count(&ds), Some((ITEM_ARROW, 8)), "创造箭数不变");
        assert_eq!(ds.arrow_snapshots().len(), 1, "创造照常发射");
        // 创造且背包没箭同样可射（无限箭口径）。
        let ds2 = setup("creative-noammo", 0);
        assert!(begin(&ds2));
        assert!(matches!(
            settle_bow_release(&ds2, 1, 20, (0.5, 64.0, 0.5), (0.0, 0.0), true),
            BowRelease::Fired { .. }
        ));
    }

    #[test]
    fn held_changed_before_release_never_fires() {
        let ds = setup("disarmed", 8);
        assert!(begin(&ds));
        ds.with_inventory(1, |inv| {
            inv.set_slot(36, Some((mc_world::drops::ITEM_STONE, 1)));
        });
        assert_eq!(
            settle_bow_release(&ds, 1, 20, (0.5, 64.0, 0.5), (0.0, 0.0), false),
            BowRelease::Disarmed
        );
        assert_eq!(
            arrow_count(&ds),
            Some((ITEM_ARROW, 8)),
            "换手持后松开不消耗"
        );
        assert!(ds.arrow_snapshots().is_empty());
    }

    #[test]
    fn slot_switch_cancel_hook_leaves_nothing_to_fire() {
        // 切槽取消钩子（mod.rs Set Held Item 分支）与此处共用 cancel 入口：
        // 摘除后松开结算为 NoPending，箭不消耗、不发射。
        let ds = setup("switch", 8);
        assert!(begin(&ds));
        assert!(ds.cancel_pending_bow(1));
        assert_eq!(
            settle_bow_release(&ds, 1, 20, (0.5, 64.0, 0.5), (0.0, 0.0), false),
            BowRelease::NoPending
        );
        assert_eq!(arrow_count(&ds), Some((ITEM_ARROW, 8)));
        assert!(ds.arrow_snapshots().is_empty());
    }

    #[test]
    fn dead_cannot_fire_and_non_bow_cannot_begin() {
        let ds = setup("dead", 8);
        assert!(ds.apply_survival(1, |s| s.health = 0.0).is_some());
        assert!(begin(&ds));
        assert_eq!(
            settle_bow_release(&ds, 1, 20, (0.5, 64.0, 0.5), (0.0, 0.0), false),
            BowRelease::Dead
        );
        assert_eq!(arrow_count(&ds), Some((ITEM_ARROW, 8)));
        assert!(ds.arrow_snapshots().is_empty());
        // 非弓手持不登记。
        let ds2 = DropState::new(
            std::env::temp_dir().join(format!("mc-p128-bow-nobow-{}", std::process::id())),
            1,
        );
        ds2.load_inventory(1, "NoBow");
        assert!(!begin(&ds2), "非弓不进入拉弓");
        assert!(ds2.pending_bow(1).is_none());
    }
}
