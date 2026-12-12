//! merchant: P108 窗口 9 的村民交易发包与 C2S 结算（只兼容 26.3/777）。
//!
//! 包 ID / 字段序见 `mc_protocol::packets::play_merchant` 文件头三源核对；
//! 窗口 9 是已用 0/1/2/3-5/6/7/8 之后的第一个空号（菜单 merchant=19）。
//! 会话与次数/库存真相源在 `DropState`；admin 线程只经 `queue_trade_open`
//! 写会话 + `BroadcastHub::unicast` 入队，绝不直写 socket。

use super::drop_sync::send_full_inventory;
use super::login::{write_packet_any, PlayOptions};
use crate::broadcast::BroadcastHub;
use crate::drop_state::DropState;
use mc_protocol::packets;
use mc_world::{is_villager, villager_trade_specs, TradeError};
use std::io;
use tokio::io::{AsyncRead, AsyncWrite};

/// 交易界面标题（纯文本，OpenScreen 无名 StringTag 口径与其它窗口一致）。
pub const MERCHANT_GUI_TITLE: &str = "Villager";

/// Open Screen 0x3c 包体（window=9 / menu=merchant=19 / 无名 StringTag 标题）。
pub fn build_open_screen_body() -> Vec<u8> {
    let mut body = Vec::new();
    packets::OpenScreen {
        window_id: packets::MERCHANT_WINDOW_ID,
        menu_type: packets::MERCHANT_MENU_TYPE_ID,
        title: MERCHANT_GUI_TITLE.into(),
    }
    .encode_body(&mut body);
    body
}

/// 从固定价目表 + DropState 可变状态重建某村民的**全量** offers 包体。
/// 村民不存在时返回 None（调用方安全忽略，不发半包）。
/// P130：无玩家上下文入口（声望 0）——仅供全局视图/旧测试路径；正式逐人
/// 发包（开窗/结算后刷新/补货刷新）一律走 [`build_merchant_offers_body_for_conn`]。
pub fn build_merchant_offers_body(ds: &DropState, villager_id: i32) -> Option<Vec<u8>> {
    build_merchant_offers_body_with_reputation(ds, villager_id, 0)
}

/// P130：按连接玩家对该村民的当前声望重建全量 offers 包体（逐人报价：
/// 买 1 数量与上线 `special_price` 均含该玩家声望项，与结算同源同公式）。
pub fn build_merchant_offers_body_for_conn(
    ds: &DropState,
    villager_id: i32,
    conn_id: u64,
) -> Option<Vec<u8>> {
    let reputation = ds.trade_reputation_for_conn(conn_id, villager_id);
    build_merchant_offers_body_with_reputation(ds, villager_id, reputation)
}

fn build_merchant_offers_body_with_reputation(
    ds: &DropState,
    villager_id: i32,
    reputation: i32,
) -> Option<Vec<u8>> {
    let mob = ds.mob_get(villager_id)?;
    if !is_villager(mob.entity_type_id) {
        return None;
    }
    let specs = villager_trade_specs();
    let mut offers = Vec::with_capacity(specs.len());
    let mut xp = 0;
    for (i, spec) in specs.iter().enumerate() {
        let state = ds.trade_use_state(villager_id, i, spec);
        xp += state.uses * spec.villager_xp;
        offers.push(mc_world::offer_for_with_reputation(spec, &state, reputation));
    }
    let mut body = Vec::new();
    packets::MerchantOffers {
        window_id: packets::MERCHANT_WINDOW_ID,
        offers,
        villager_level: 1,
        experience: xp,
        is_regular_villager: true,
        // P121：线字段维持 P108 口径恒 true（协议语义=村民可补货类，本服无职业）；
        // 实际补货资格（工作时段/次数/冷却）以状态为准、见 /api/trades 的 restock_* 字段。
        can_restock: true,
    }
    .encode_body(&mut body);
    Some(body)
}

/// 给执行者本人发一条 SystemChat（失败反馈，不广播、不断线）。
async fn feedback<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    text: &str,
) -> io::Result<()> {
    let mut body = Vec::new();
    packets::SystemChat::chat(text.to_string()).encode_body(&mut body);
    write_packet_any(stream, packets::PLAY_SYSTEM_CHAT_S2C_ID, &body, opts.threshold).await
}

/// C2S Interact（右键）入口：只有目标是在池中的村民才开窗；其它实体保持现状
/// （P102 的安全忽略）。开窗包序：OpenScreen(0x3c) → MerchantOffers(0x35)。
pub(crate) async fn handle_villager_interact<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    ds: &DropState,
    entity_id: i32,
) -> io::Result<bool> {
    if !opts.with_trading {
        return Ok(false);
    }
    // 先确认是村民再登记会话，避免非村民占用窗口。
    // P130：开窗报价按本连接声望逐人折价（同村民对不同玩家价不同）。
    let body = match ds.mob_get(entity_id) {
        Some(mob) if is_villager(mob.entity_type_id) => {
            build_merchant_offers_body_for_conn(ds, entity_id, opts.conn_id)
        }
        _ => None,
    };
    let Some(body) = body else {
        return Ok(false);
    };
    ds.trade_session_set(opts.conn_id, entity_id);
    write_packet_any(stream, packets::PLAY_OPEN_SCREEN_S2C_ID, &build_open_screen_body(), opts.threshold).await?;
    write_packet_any(stream, packets::PLAY_MERCHANT_OFFERS_S2C_ID, &body, opts.threshold).await?;
    Ok(true)
}

/// C2S Select Trade（0x34）结算：校验会话/序号/次数/库存/背包后扣成本给产物；
/// 成功后刷背包 + 全量 offers + SystemChat；失败只发 SystemChat 反馈，不断线。
pub(crate) async fn handle_select_trade<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    ds: &DropState,
    index: i32,
) -> io::Result<()> {
    if !opts.with_trading {
        return Ok(());
    }
    let result: Result<Vec<u8>, TradeError> = (|| {
        let villager = ds.trade_session(opts.conn_id).ok_or(TradeError::NoSession)?;
        let mob = ds.mob_get(villager).ok_or(TradeError::NoSession)?;
        if !is_villager(mob.entity_type_id) {
            return Err(TradeError::NoSession);
        }
        let specs = villager_trade_specs();
        let idx = usize::try_from(index).map_err(|_| TradeError::BadIndex)?;
        let spec = specs.get(idx).ok_or(TradeError::BadIndex)?;
        let state = ds.trade_use_state(villager, idx, spec);
        if state.uses >= spec.max_uses {
            return Err(TradeError::Exhausted);
        }
        if state.stock <= 0 {
            return Err(TradeError::OutOfStock);
        }
        // P121+P130：按与 offers 上线同源的最终价（demand 修正 + 本连接声望项、
        // 钳制 1..=64）扣买 1。客户端只发序号、发价无门：恒以服务端当前声望
        // 重算，旧预览价无法绕过；成功后计数/声望同点推进并即时落盘
        // （见 drop_state::trading 落盘纪律），再逐人刷新 offers。
        let reputation = ds.trade_reputation_for_conn(opts.conn_id, villager);
        let price = mc_world::effective_cost_a_count_with_reputation(spec, &state, reputation);
        ds.with_inventory(opts.conn_id, |inv| mc_world::apply_trade_with_price(inv, spec, price))
            .ok_or(TradeError::NoSession)??;
        ds.trade_record_success_for_conn(villager, idx, spec, opts.conn_id);
        let offers = build_merchant_offers_body_for_conn(ds, villager, opts.conn_id)
            .ok_or(TradeError::NoSession)?;
        Ok(offers)
    })();
    match result {
        Ok(offers) => {
            let tag = ds.player_tag(opts.conn_id).unwrap_or_default();
            ds.save_inventory(opts.conn_id, &tag);
            send_full_inventory(stream, opts, ds).await?;
            write_packet_any(stream, packets::PLAY_MERCHANT_OFFERS_S2C_ID, &offers, opts.threshold).await?;
            feedback(stream, opts, "交易完成").await
        }
        Err(e) => {
            feedback(stream, opts, e.message()).await?;
            // 失败也回一份 offers（如次数耗尽后客户端红 X 立即刷新）。
            if let Some(villager) = ds.trade_session(opts.conn_id) {
                if let Some(offers) = build_merchant_offers_body_for_conn(ds, villager, opts.conn_id) {
                    write_packet_any(stream, packets::PLAY_MERCHANT_OFFERS_S2C_ID, &offers, opts.threshold).await?;
                }
            }
            Ok(())
        }
    }
}

/// 后台 `POST /api/trade-open` 的唯一入口：只查身份/会话并写 DropState + hub 队列，
/// 不持有也不触碰玩家 socket。返回被开窗的 conn_id。
pub fn queue_trade_open(
    hub: &BroadcastHub,
    ds: &DropState,
    username: &str,
    entity_id: i32,
) -> Result<u64, String> {
    if !ds.trading_enabled() {
        return Err("trading disabled (with_trading=false)".into());
    }
    let mob = ds.mob_get(entity_id).ok_or_else(|| format!("unknown entity: {entity_id}"))?;
    if !is_villager(mob.entity_type_id) {
        return Err(format!("entity {entity_id} is not a villager"));
    }
    let conn = hub
        .find_conn_by_name(username)
        .ok_or_else(|| format!("offline: {username}"))?;
    // P130：后台开窗同样按目标连接的声望逐人报价（conn 已由 hub 按名查到）。
    let offers = build_merchant_offers_body_for_conn(ds, entity_id, conn)
        .ok_or_else(|| format!("villager {entity_id} unavailable"))?;
    ds.trade_session_set(conn, entity_id);
    let delivered = hub.unicast(conn, packets::PLAY_OPEN_SCREEN_S2C_ID, build_open_screen_body())
        && hub.unicast(conn, packets::PLAY_MERCHANT_OFFERS_S2C_ID, offers);
    if !delivered {
        return Err(format!("player {username} outbox full"));
    }
    Ok(conn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_screen_uses_free_window_9_merchant_menu_19() {
        let body = build_open_screen_body();
        let (screen, used) = packets::OpenScreen::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(screen.window_id, 9);
        assert_eq!(screen.menu_type, 19);
        assert_eq!(screen.title, "Villager");
        assert_ne!(screen.window_id, 6, "window 6 belongs to the chest (P96)");
    }

    #[test]
    fn offers_body_marks_exhausted_offer_and_tracks_xp() {
        let dir = std::env::temp_dir().join(format!("mc-p108-offers-{}", std::process::id()));
        let ds = DropState::new(dir.clone(), 7);
        ds.enqueue_mob_command(mc_world::MobCommand::Spawn {
            entity_type_id: mc_world::villager_entity_type_id(),
            anchor: (0.5, 70.0, 0.5),
            baby: false,
            custom_name: None,
        });
        let world = mc_world::MutableWorld::new(7);
        let (spawned, _) = ds.drain_mob_commands(&world);
        let id = spawned[0];
        let specs = villager_trade_specs();
        let body = build_merchant_offers_body(&ds, id).unwrap();
        let (packet, used) = packets::MerchantOffers::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(packet.window_id, packets::MERCHANT_WINDOW_ID);
        assert_eq!(packet.offers.len(), specs.len());
        assert!(!packet.offers[0].out_of_stock);
        ds.trade_record_success(id, 0, &specs[0]);
        let (packet, _) = packets::MerchantOffers::decode_body(&build_merchant_offers_body(&ds, id).unwrap()).unwrap();
        assert_eq!(packet.offers[0].uses, 1);
        assert_eq!(packet.experience, 1, "villager XP accumulates from successful trades");
        let _ = std::fs::remove_dir_all(dir);
    }

    fn decode_first_offer(body: &[u8]) -> packets::MerchantOffer {
        let (packet, used) = packets::MerchantOffers::decode_body(body).unwrap();
        assert_eq!(used, body.len());
        packet.offers[0].clone()
    }

    /// P130：同一村民逐人报价不同（Alice rep=10 → special −2、买1价 2；
    /// Bob rep=0 → special 0、价 4），且无连接身份入口维持声望 0 口径。
    #[test]
    fn p130_offers_are_priced_per_player_for_same_villager() {
        let dir = std::env::temp_dir().join(format!("mc-p130-offers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ds = DropState::new(dir.clone(), 7);
        ds.enqueue_mob_command(mc_world::MobCommand::Spawn {
            entity_type_id: mc_world::villager_entity_type_id(),
            anchor: (0.5, 70.0, 0.5),
            baby: false,
            custom_name: None,
        });
        let world = mc_world::MutableWorld::new(7);
        let id = ds.drain_mob_commands(&world).0[0];
        ds.load_inventory_with_uuid(41, "Alice", "uuid-alice");
        ds.load_inventory_with_uuid(42, "Bob", "uuid-bob");
        ds.trade_reputation_adjust_for_conn(41, id, 10);

        let alice = decode_first_offer(&build_merchant_offers_body_for_conn(&ds, id, 41).unwrap());
        assert_eq!((alice.special_price, alice.cost_a.count), (-2, 2));
        let bob = decode_first_offer(&build_merchant_offers_body_for_conn(&ds, id, 42).unwrap());
        assert_eq!((bob.special_price, bob.cost_a.count), (0, 4));
        let global = decode_first_offer(&build_merchant_offers_body(&ds, id).unwrap());
        assert_eq!((global.special_price, global.cost_a.count), (0, 4), "no-context view keeps reputation 0");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// P130 金例（发包级）：Alice 连成 3 笔交易后声望 6，下一份 offers
    /// 买 1 价由 4 变 3、special_price 上线 −1（与结算同公式的预览值）。
    #[test]
    fn p130_offers_get_cheaper_after_successful_trades() {
        let dir = std::env::temp_dir().join(format!("mc-p130-offers2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ds = DropState::new(dir.clone(), 7);
        ds.enqueue_mob_command(mc_world::MobCommand::Spawn {
            entity_type_id: mc_world::villager_entity_type_id(),
            anchor: (0.5, 70.0, 0.5),
            baby: false,
            custom_name: None,
        });
        let world = mc_world::MutableWorld::new(7);
        let id = ds.drain_mob_commands(&world).0[0];
        ds.load_inventory_with_uuid(41, "Alice", "uuid-alice");
        let specs = villager_trade_specs();

        let before = decode_first_offer(&build_merchant_offers_body_for_conn(&ds, id, 41).unwrap());
        assert_eq!((before.special_price, before.cost_a.count), (0, 4));
        for _ in 0..3 {
            ds.trade_record_success_for_conn(id, 0, &specs[0], 41);
        }
        let after = decode_first_offer(&build_merchant_offers_body_for_conn(&ds, id, 41).unwrap());
        assert_eq!((after.special_price, after.cost_a.count), (-1, 3), "rep 6 -> special -1 -> price 3");
        assert_eq!(after.uses, 3);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
