//! potion_drink: P94 右键饮用药水 + P114 玻璃瓶返还/喷溅投掷 + P117 蓄饮
//! （C2S Use Item 0x43 的药水分支，只兼容 26.3/777）。
//!
//! 饮用口径：
//! - 只认 `minecraft:potion` 本体；手持槽由 Use Item 的 hand 决定（0=主手选中
//!   槽、1=副手 45），hand 越界即忽略（调用方照常只 ack，不断线）。holder 取
//!   背包组分（无组分按 water 兜底、无效果）。
//! - holder 无效果（water/mundane/thick/awkward）时不消耗、不处理（交回既有
//!   eat 路径/纯 ack）——空瓶类药水不消耗是既有偏差，本任务不扩围。
//! - 有效果：权威扣 1 个并同步该槽（SetContainerSlot，与 `eat_held` 同口径；
//!   瓶子落他槽时改全量 Content）；定时效果登记到 DropState 并直发
//!   UpdateMobEffect 给本人（entity=1，前于 Ack，保序与进食路径一致）+ 视者经
//!   hub 扇出对外 id 版；瞬时效果立即结算到生存状态（Instant Health 回
//!   `4<<amp` HP、Instant Damage 扣 `6<<amp` HP，含致死）并直发 SetHealth，
//!   不挂持续图标（vanilla 同口径，数值来源见 `mc_world::potion_effects`
//!   模块头）。Turtle Master 双效果逐条处理。以上结算主体抽在
//!   `settle_drink_state`，即时路（直写 socket）与蓄饮到期路（hub unicast）
//!   只差发包通道，效果/扣瓶/返瓶逻辑一份。
//! - P114 玻璃瓶返还（与扣 1 同一库存锁内完成）：原栈只剩 1 个时该槽直接
//!   变玻璃瓶 ×1（vanilla 手持替换口径，单槽同步即可见）；原栈 >1 时用
//!   `add_item` 入包（可与已有玻璃瓶堆叠，否则进首个空槽，全量同步）；
//!   背包全满时经既有 Q 扔路径（朝向抛物线）在脚下生成玻璃瓶掉落实体供拾取
//!   （无世界上下文的旧入口则丢弃该瓶，生产入口 mutable+hub 齐备；蓄饮
//!   到期路无 socket，由 ticker 直接落子入池 + hub Spawn/Data，后续视距同步
//!   兜底）。光标不参与返还（Use Item 非容器点击，无光标语义）。
//! - 创造模式同样消耗（沿用本仓 `eat_held` 口径）。开关 `potion_effects`
//!   关时调用方根本不进此路径（旧包流不变）；即使误入，函数先行返回
//!   零副作用。
//!
//! 蓄饮口径（P117，开关 `drink_hold`，库默认关）：
//! - 开：Use Item 命中可饮药水（同上口径：potion 本体 + holder 有效果）时
//!   只登记 pending（物品/开始 tick/位置，见 `drop_state::drink_hold`），
//!   不扣瓶不上效果；重复 Use Item 保留首个登记。满 32 ticks 由唯一 ticker
//!   （`tick_pending_drinks`）到期结算（复用 `settle_drink_state`：扣 1、
//!   返瓶、效果、落盘；发包经 hub unicast，包序与即时路一致）。
//!   32 ticks 来源：wiki Potion 页「Consumption time 32 game ticks (1.6s)」
//!   + vanilla 26.3 `Consumable` 默认 1.6s × 20（见 DRINK_HOLD_TICKS 注）。
//! - 关（默认）：完全走既有即时路径，包流逐字节不变（旧 e2e 全绿为证）。
//!   生产入口 `mc-server/main.rs` 显式开启；回退只需关该开关。
//! - 取消（摘 pending，不消耗、零发包）：松开右键 PlayerAction
//!   RELEASE_USE_ITEM(6)（双源见 `PLAYER_ACTION_RELEASE_USE_ITEM` 常量注：
//!   Pumpkin 26.3 移位映射 + vanilla 26.3 枚举序/mineflayer javap 表）、
//!   切主手槽（Set Held Item 且选中槽变化）、断线（unload）、重生
//!   （respawn_prepare）、死亡（ticker 摘取时丢弃）、窗口操作冲突
//!   （Click Container / Set Creative Mode Slot）、开关关闭（ticker 整表清）、
//!   到期复核失败（槽内物品/holder 与登记不一致）。逐条接线见
//!   `drop_state::drink_hold` 模块头与 mod.rs 对应分支。
//! - 范围外沿用旧口径：喷溅药水右键即投掷不蓄饮；牛奶/食物走既有吃食
//!   路径；滞留药水右键即投掷（P123，与喷溅同投掷函数、`item_id` 分流），
//!   落地生成区域效果云（见 `drop_state::lingering`），不蓄饮、不饮用。
//!
//! 喷溅口径（`throw_splash_held`，P114）：手持 `minecraft:splash_potion`
//! 右键使用即按既有 Q 扔路径（`spawn_thrown_items_with_components`，朝向
//! 抛物线不变）投出 1 个；落地由唯一 ticker 的喷溅结算处理（见
//! `crate::potion_effects::handle_splash_landings`），本函数只负责消耗 +
//! 落子 + 单槽同步 + 刷盘。无 holder/无效果的喷溅瓶同样投出并在落地时碎裂
//! （仅粒子/音效，无效果结算），与 vanilla 一致。

use super::drop_sync::{
    build_full_inventory_body, look_dir, send_full_inventory, spawn_thrown_items_with_components,
    THROW_FORWARD_DIST, THROW_SPEED, THROW_UP_BIAS,
};
use super::login::{write_packet_any, PlayOptions};
use super::survival_sync::send_set_health;
use crate::broadcast::BroadcastHub;
use crate::drop_state::{DropState, PendingDrink, PLAYER_ENTITY_ID};
use crate::potion_effects::update_body;
use mc_protocol::packets;
use mc_world::potion_effects::{
    effects_for_holder, instant_damage_amount, instant_health_amount, is_instant_effect,
    ActiveMobEffect, EFFECT_FLAGS_POTION, EFFECT_INSTANT_DAMAGE, EFFECT_INSTANT_HEALTH,
};
use mc_world::MutableWorld;
use std::io;
use tokio::io::{AsyncRead, AsyncWrite};

/// `minecraft:potion` 本体物品 id（mc-world 编译期查生成表；splash/lingering 为不同物品）。
const ITEM_POTION: i32 = mc_world::drops::ITEM_POTION;
/// P114：喷溅药水物品 id（投掷路径与普通物品的区分点，编译期查生成表）。
const ITEM_SPLASH_POTION: i32 = mc_world::drops::ITEM_SPLASH_POTION;
/// P123：滞留药水物品 id（右键投掷复用喷溅投掷函数，落地分流成云）。
const ITEM_LINGERING_POTION: i32 = mc_world::drops::ITEM_LINGERING_POTION;
/// P114：玻璃瓶返还物品 id。
const ITEM_GLASS_BOTTLE: i32 = mc_world::drops::ITEM_GLASS_BOTTLE;

/// 一次饮用结算的状态结果（发包通道无关部分）：由 `settle_drink_state` 产出，
/// 即时路直写 socket、蓄饮到期路经 hub unicast，包序口径一致。
struct SettledDrink {
    /// 玻璃瓶落入其它槽（>1 原栈经 add_item 入包）。
    bottle_elsewhere: bool,
    /// 玻璃瓶无处安放需脚下掉落（背包全满）。
    bottle_left: bool,
    /// 本次新登记/刷新成功的定时效果快照（顺序与 holder 效果表一致）。
    updates: Vec<ActiveMobEffect>,
    /// 瞬时效果改动后的最终生存快照（有变化才有值）。
    health: Option<mc_world::SurvivalState>,
}

/// 饮用结算主体（即时路与蓄饮到期路共用，不另写一份效果逻辑）：
/// 同一库存锁内扣 1 + 玻璃瓶返还（复核仍是 potion 本体），随后逐条
/// 结算效果表（瞬时改生存状态、定时登记到 DropState）。
/// 返回 None = 槽内已不是可饮药水（零副作用，调用方按未命中处理）。
fn settle_drink_state(
    drops: &DropState,
    conn_id: u64,
    idx: usize,
    effects: &[(i32, i32, i32)],
) -> Option<SettledDrink> {
    // 权威扣 1 + 玻璃瓶返还（同一次库存锁内复核仍是同一瓶，防读后被别处改动）：
    // 原栈只剩 1 个 -> 该槽直接变玻璃瓶；原栈 >1 -> `add_item` 入包（满包时
    // 记 leftover，稍后经 Q 扔路径在脚下生成掉落实体）。
    let mut bottle_elsewhere = false;
    let mut bottle_left = false;
    let consumed = drops
        .with_inventory(conn_id, |inv| {
            let Some((id, c, pot)) = inv.get_with_potion(idx) else {
                return false;
            };
            if id != ITEM_POTION || c <= 0 {
                return false;
            }
            if c > 1 {
                inv.set_slot_with_potion(idx, Some((id, c - 1, pot)));
                let leftover = inv.add_item(ITEM_GLASS_BOTTLE, 1);
                bottle_elsewhere = true;
                bottle_left = leftover > 0;
            } else {
                inv.set_slot_with_potion(idx, Some((ITEM_GLASS_BOTTLE, 1, None)));
            }
            true
        })
        .unwrap_or(false);
    if !consumed {
        return None;
    }
    let mut updates = Vec::new();
    let mut health: Option<mc_world::SurvivalState> = None;
    for &(effect_id, duration, amplifier) in effects {
        if is_instant_effect(effect_id) {
            // 瞬时结算：治疗/伤害立即入账（Instant Damage 可致死，与 vanilla 一致；
            // Saturation 不出现在药水表，此处按无操作兜底防御）。
            let changed = drops
                .apply_survival(conn_id, |s| match effect_id {
                    EFFECT_INSTANT_HEALTH => s.heal(instant_health_amount(amplifier)),
                    EFFECT_INSTANT_DAMAGE => s.hurt(instant_damage_amount(amplifier)),
                    _ => false,
                })
                .map(|(snapshot, changed)| {
                    if changed {
                        health = Some(snapshot);
                    }
                    changed
                })
                .unwrap_or(false);
            let _ = changed;
            continue;
        }
        // 定时效果：登记状态；发包由调用方按通道完成（合并无变化时快照不进表，
        // 客户端已有图标免重发，与既有口径一致）。
        if let Some(applied) =
            drops.apply_mob_effect(conn_id, effect_id, amplifier, duration, EFFECT_FLAGS_POTION)
        {
            if applied.changed {
                updates.push(applied.snapshot);
            }
        }
    }
    Some(SettledDrink {
        bottle_elsewhere,
        bottle_left,
        updates,
        health,
    })
}

/// 手持槽解析（hand：0=主手选中槽、1=副手 45；其余越界 → None）。
/// `drink_held`/`begin_drink_hold`/`throw_splash_held` 共用。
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

/// 手持药水即时饮用（开关关/蓄饮关时的既有路径）：成功饮下返回 `Ok(true)`
/// （调用方随后仍回 Ack 序列号）；非药水/无效果/开关关返回 `Ok(false)`
/// （零副作用，调用方照常走进食/纯 ack）。
pub(crate) async fn drink_held<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    drops: &DropState,
    hand: i32,
    world: Option<&MutableWorld>,
    feet: (f64, f64, f64),
    look: (f32, f32),
) -> io::Result<bool> {
    if !opts.potion_effects {
        return Ok(false);
    }
    let Some(idx) = held_slot_idx(drops, opts.conn_id, hand) else {
        return Ok(false);
    };
    // 读手持全量并映射：必须 potion 本体 + holder 有至少一条效果。
    let held = drops
        .with_inventory(opts.conn_id, |inv| inv.get_with_potion(idx))
        .flatten();
    let Some((item_id, count, holder)) = held else {
        return Ok(false);
    };
    if item_id != ITEM_POTION || count <= 0 {
        return Ok(false);
    }
    let holder = holder.unwrap_or(0); // 无组分按 water(holder 0) —— 无效果自然过滤
    let effects = effects_for_holder(holder);
    if effects.is_empty() {
        return Ok(false);
    }
    let Some(settled) = settle_drink_state(drops, opts.conn_id, idx, effects) else {
        return Ok(false);
    };
    // 定时效果：直发本人（entity=1）+ 扇出视者（对外 id），顺序与效果表一致。
    for snapshot in &settled.updates {
        write_packet_any(
            stream,
            packets::PLAY_UPDATE_MOB_EFFECT_S2C_ID,
            &update_body(PLAYER_ENTITY_ID, snapshot),
            opts.threshold,
        )
        .await?;
        if let Some(hub) = &opts.hub {
            crate::potion_effects::send_update_to_viewers(hub, opts.conn_id, snapshot);
        }
    }
    if settled.health.is_some() {
        send_set_health(stream, opts, drops, opts.conn_id).await?;
    }
    // P114：背包满时玻璃瓶改脚下掉落（既有 Q 扔路径：朝向抛物线 + 40 tick
    // 拾取延迟）；无世界上下文（旧入口）直接丢弃，见模块头口径。
    if settled.bottle_left {
        if let Some(world) = world {
            spawn_thrown_items_with_components(
                stream,
                opts,
                drops,
                world,
                feet,
                look,
                ITEM_GLASS_BOTTLE,
                1,
                None,
                &[],
                &[],
            )
            .await?;
        }
    }
    // 同步：瓶落他槽时全量 Content（单槽只盖手持槽会丢瓶位更新），否则与
    // eat_held 同口径单槽同步（SetContainerSlot 0x14）。
    if settled.bottle_elsewhere && !settled.bottle_left {
        send_full_inventory(stream, opts, drops).await?;
    } else {
        let (slot, state) = drops
            .with_inventory(opts.conn_id, |inv| {
                (inv.protocol_slot(idx), inv.next_state())
            })
            .expect("inventory was present above");
        let mut body = Vec::new();
        packets::SetContainerSlot {
            window_id: packets::PLAYER_INVENTORY_WINDOW_ID,
            state_id: state,
            slot: idx as i16,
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
    }
    if let Some(tag) = drops.player_tag(opts.conn_id) {
        drops.save_inventory(opts.conn_id, &tag);
    }
    Ok(true)
}

/// P117 蓄饮开始（Use Item 命中可饮药水时）：判定口径与 `drink_held` 完全
/// 相同（potion 本体 + holder 有效果 + 两开关开），但只登记 pending、不扣瓶、
/// 不上效果、不发包（调用方仍回 Ack，客户端按 vanilla 本地预测举起手臂）。
/// 已有 pending 时保留首个登记计时（重复 Use Item 不重置）。
/// 返回 true = 已确认进入蓄饮（调用方跳过即时饮用/进食路径）。
pub(crate) fn begin_drink_hold(
    opts: &PlayOptions,
    drops: &DropState,
    hand: i32,
    feet: (f64, f64, f64),
    look: (f32, f32),
) -> bool {
    if !opts.potion_effects || !opts.drink_hold {
        return false;
    }
    let Some(idx) = held_slot_idx(drops, opts.conn_id, hand) else {
        return false;
    };
    let held = drops
        .with_inventory(opts.conn_id, |inv| inv.get_with_potion(idx))
        .flatten();
    let Some((item_id, count, holder)) = held else {
        return false;
    };
    if item_id != ITEM_POTION || count <= 0 {
        return false;
    }
    let holder = holder.unwrap_or(0);
    if effects_for_holder(holder).is_empty() {
        return false;
    }
    if drops.pending_drink(opts.conn_id).is_some() {
        return true; // 已在蓄饮：保留首个开始 tick，不重复登记
    }
    drops.begin_pending_drink(
        opts.conn_id,
        PendingDrink {
            slot_idx: idx,
            hand,
            item_id,
            holder,
            start_tick: drops.tick_count(),
            feet,
            look,
        },
    );
    true
}

/// P117：唯一 ticker 的蓄饮到期结算（`physics_tick` 每 tick 调用）。
/// 开关关时整表清空（取消全部 pending，零发包）；开关开时摘取满
/// `DRINK_HOLD_TICKS` 的 pending 逐个经 hub 结算（见 `settle_pending_drink_hub`）。
/// `now_tick` 由 ticker 传入其当前 tick 计数，本函数不读墙钟、不推进时间。
pub(crate) fn tick_pending_drinks(
    hub: Option<&BroadcastHub>,
    drops: &DropState,
    world: &MutableWorld,
    now_tick: u64,
) {
    if !drops.drink_hold_enabled() {
        drops.clear_pending_drinks();
        return;
    }
    for (conn_id, pending) in drops.take_due_pending_drinks(now_tick) {
        settle_pending_drink_hub(hub, drops, world, conn_id, &pending);
    }
}

/// 蓄饮到期结算（hub 通道）：先复核槽内仍是登记时的同一瓶
/// （物品 + holder 一致），不一致即取消（不消耗）；一致则复用
/// `settle_drink_state`，包序与即时路一致：UpdateMobEffect 本人+视者 →
/// SetHealth → 满包玻璃瓶脚下掉落 → 背包同步 → 落盘。
fn settle_pending_drink_hub(
    hub: Option<&BroadcastHub>,
    drops: &DropState,
    world: &MutableWorld,
    conn_id: u64,
    pending: &PendingDrink,
) {
    let held = drops
        .with_inventory(conn_id, |inv| inv.get_with_potion(pending.slot_idx))
        .flatten();
    let Some((item_id, count, holder)) = held else {
        return;
    };
    if item_id != pending.item_id || count <= 0 || holder.unwrap_or(0) != pending.holder {
        return; // 到期复核失败：取消，不消耗
    }
    let effects = effects_for_holder(pending.holder);
    if effects.is_empty() {
        return;
    }
    let Some(settled) = settle_drink_state(drops, conn_id, pending.slot_idx, effects) else {
        return;
    };
    if let Some(hub) = hub {
        for snapshot in &settled.updates {
            hub.unicast(
                conn_id,
                packets::PLAY_UPDATE_MOB_EFFECT_S2C_ID,
                update_body(PLAYER_ENTITY_ID, snapshot),
            );
            crate::potion_effects::send_update_to_viewers(hub, conn_id, snapshot);
        }
    }
    if let Some(state) = &settled.health {
        drops.unicast_health(conn_id, state);
    }
    if settled.bottle_left {
        spawn_bottle_drop_hub(hub, drops, world, conn_id, pending);
    }
    if let Some(hub) = hub {
        if settled.bottle_elsewhere && !settled.bottle_left {
            if let Some(body) = build_full_inventory_body(drops, conn_id) {
                hub.unicast(conn_id, packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID, body);
            }
        } else {
            let (slot, state) = drops
                .with_inventory(conn_id, |inv| {
                    (inv.protocol_slot(pending.slot_idx), inv.next_state())
                })
                .expect("inventory was present above");
            let mut body = Vec::new();
            packets::SetContainerSlot {
                window_id: packets::PLAYER_INVENTORY_WINDOW_ID,
                state_id: state,
                slot: pending.slot_idx as i16,
                data: slot,
            }
            .encode_body(&mut body);
            hub.unicast(conn_id, packets::PLAY_SET_CONTAINER_SLOT_S2C_ID, body);
        }
    }
    if let Some(tag) = drops.player_tag(conn_id) {
        drops.save_inventory(conn_id, &tag);
    }
}

/// 蓄饮到期且背包全满：玻璃瓶经朝向抛物线落子入物品池（与 Q 扔路径
/// `spawn_thrown_items_with_components` 同弹道参数），hub 在场时立即
/// Spawn/Data 给本人与视距内视者并登记 known；无 hub 时仅入池，
/// 后续连接侧视距同步补发（实体权威不丢）。
fn spawn_bottle_drop_hub(
    hub: Option<&BroadcastHub>,
    drops: &DropState,
    world: &MutableWorld,
    conn_id: u64,
    pending: &PendingDrink,
) {
    let id = drops.alloc_id();
    let dir = look_dir(pending.look.0, pending.look.1);
    let eye = (
        pending.feet.0,
        pending.feet.1 + mc_world::EYE_HEIGHT,
        pending.feet.2,
    );
    let sx = eye.0 + dir.0 * THROW_FORWARD_DIST;
    let sy = eye.1 + dir.1 * THROW_FORWARD_DIST;
    let sz = eye.2 + dir.2 * THROW_FORWARD_DIST;
    let vel = (
        dir.0 * THROW_SPEED,
        THROW_UP_BIAS + dir.1 * THROW_SPEED,
        dir.2 * THROW_SPEED,
    );
    let (bx, by, bz) = (sx.floor() as i32, sy.floor() as i32, sz.floor() as i32);
    let rest = world.drop_rest_y(bx, bz, by) as f64;
    let touched = {
        let mut items = drops.items.lock().unwrap_or_else(|p| p.into_inner());
        match items.spawn_with_velocity_and_components(
            id,
            ITEM_GLASS_BOTTLE,
            1,
            None,
            Vec::new(),
            Vec::new(),
            sx,
            sy,
            sz,
            rest,
            vel,
            mc_world::items::THROWN_PICKUP_DELAY_TICKS,
        ) {
            Ok(t) => t,
            Err(_) => return,
        }
    };
    let Some(hub) = hub else { return };
    let target = if touched.contains(&id) {
        id
    } else {
        touched[0]
    };
    let snap = {
        let items = drops.items.lock().unwrap_or_else(|p| p.into_inner());
        items
            .get(target)
            .map(|e| (e.id, e.uuid, e.pos, e.vel, e.count))
    };
    let Some((eid, uuid, (x, y, z), vel, count)) = snap else {
        return;
    };
    let mut sbody = Vec::new();
    packets::SpawnItemEntity {
        entity_id: eid,
        uuid,
        x,
        y,
        z,
        vel: packets::LpVec3 {
            x: vel.0,
            y: vel.1,
            z: vel.2,
        },
        pitch: 0,
        yaw: 0,
        head_yaw: 0,
    }
    .encode_body(&mut sbody);
    let mut dbody = Vec::new();
    packets::ItemEntityData {
        entity_id: eid,
        slot: packets::Slot {
            components: Vec::new(),
            removed: Vec::new(),
            count,
            item_id: ITEM_GLASS_BOTTLE,
            potion: None,
        },
    }
    .encode_body(&mut dbody);
    hub.unicast(conn_id, packets::PLAY_SPAWN_ENTITY_S2C_ID, sbody.clone());
    hub.unicast(conn_id, packets::PLAY_SET_ENTITY_DATA_S2C_ID, dbody.clone());
    drops.mark_known(conn_id, eid);
    for viewer in hub.recipients_in_view(conn_id, mc_world::chunk_of_block(bx, bz)) {
        hub.unicast(viewer, packets::PLAY_SPAWN_ENTITY_S2C_ID, sbody.clone());
        hub.unicast(viewer, packets::PLAY_SET_ENTITY_DATA_S2C_ID, dbody.clone());
        drops.mark_known(viewer, eid);
    }
}

/// P114/P123：手持可投掷药水瓶右键投掷（Use Item 分支）。手持槽由 hand 决定
/// （0=主手、1=副手 45）；命中目标瓶（喷溅/滞留）时权威扣 1 并按既有 Q 扔路径
/// 朝向抛物线落子，落地后果由唯一 ticker 按 item_id 分流结算（喷溅碎裂见
/// `handle_splash_landings`；滞留成云见 `handle_lingering_landings`，P123）。
/// 非目标瓶/空手/开关关返回 `Ok(false)` 零副作用（调用方走饮用/进食路径）。
/// 两支共用同一函数体（仅 `target_item_id` 不同），喷溅包流逐字节不变。
pub(crate) async fn throw_splash_held<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    drops: &DropState,
    world: &MutableWorld,
    hand: i32,
    feet: (f64, f64, f64),
    look: (f32, f32),
) -> io::Result<bool> {
    throw_potion_bottle_held(stream, opts, drops, world, hand, feet, look, ITEM_SPLASH_POTION).await
}

/// P123：手持滞留药水右键投掷（与喷溅同函数、不同目标物品；落地成云在 ticker）。
pub(crate) async fn throw_lingering_held<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    drops: &DropState,
    world: &MutableWorld,
    hand: i32,
    feet: (f64, f64, f64),
    look: (f32, f32),
) -> io::Result<bool> {
    throw_potion_bottle_held(stream, opts, drops, world, hand, feet, look, ITEM_LINGERING_POTION).await
}

async fn throw_potion_bottle_held<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    drops: &DropState,
    world: &MutableWorld,
    hand: i32,
    feet: (f64, f64, f64),
    look: (f32, f32),
    target_item_id: i32,
) -> io::Result<bool> {
    if !opts.potion_effects {
        return Ok(false);
    }
    let idx = match hand {
        0 => drops
            .with_inventory(opts.conn_id, |inv| inv.selected_slot_index())
            .unwrap_or(usize::MAX),
        1 => 45usize,
        _ => return Ok(false),
    };
    if idx == usize::MAX || idx >= mc_world::inventory::SLOT_COUNT {
        return Ok(false);
    }
    // 读手持整栈（holder + 通用组件随投掷保真）；复核仍是目标瓶后同锁扣 1。
    let held = drops
        .with_inventory(opts.conn_id, |inv| inv.get_with_components(idx))
        .flatten();
    let Some(stack) = held else {
        return Ok(false);
    };
    if stack.item_id != target_item_id || stack.count <= 0 {
        return Ok(false);
    }
    let consumed = drops
        .with_inventory(opts.conn_id, |inv| {
            let Some(cur) = inv.get_with_components(idx) else {
                return false;
            };
            if cur.item_id != target_item_id || cur.count <= 0 {
                return false;
            }
            if cur.count > 1 {
                let mut rest = cur;
                rest.count -= 1;
                inv.set_slot_with_components(idx, Some(rest));
            } else {
                inv.set_slot_with_components(idx, None);
            }
            true
        })
        .unwrap_or(false);
    if !consumed {
        return Ok(false);
    }
    spawn_thrown_items_with_components(
        stream,
        opts,
        drops,
        world,
        feet,
        look,
        target_item_id,
        1,
        stack.potion,
        &stack.components,
        &stack.removed,
    )
    .await?;
    // 单槽同步手持槽（与 eat_held/drink_held 同口径）。
    let (slot, state) = drops
        .with_inventory(opts.conn_id, |inv| (inv.protocol_slot(idx), inv.next_state()))
        .expect("inventory was present above");
    let mut body = Vec::new();
    packets::SetContainerSlot {
        window_id: packets::PLAYER_INVENTORY_WINDOW_ID,
        state_id: state,
        slot: idx as i16,
        data: slot,
    }
    .encode_body(&mut body);
    write_packet_any(stream, packets::PLAY_SET_CONTAINER_SLOT_S2C_ID, &body, opts.threshold).await?;
    if let Some(tag) = drops.player_tag(opts.conn_id) {
        drops.save_inventory(opts.conn_id, &tag);
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PlayerEntityState;
    use mc_world::potion_effects::EFFECT_STRENGTH;

    fn hub_pair() -> (
        BroadcastHub,
        crossbeam_channel::Receiver<crate::QueuedPacket>,
    ) {
        let hub = BroadcastHub::new();
        let (tx, rx) = crossbeam_channel::unbounded();
        hub.register(1, tx, 2, (0.0, 64.0, 0.0));
        hub.enable_player(
            1,
            PlayerEntityState {
                entity_id: 1_000_000_001,
                uuid: 1,
                pos: (0.0, 64.0, 0.0),
                yaw: 0.0,
                pitch: 0.0,
            },
        );
        (hub, rx)
    }

    fn setup(tag: &str) -> (DropState, MutableWorld) {
        let dir = std::env::temp_dir().join(format!("mc-p117-pd-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ds = DropState::new(dir, 1);
        ds.set_potion_effects(true);
        ds.set_drink_hold(true);
        ds.load_inventory(1, "Holder");
        ds.with_inventory(1, |inv| {
            inv.set_slot_with_potion(36, Some((ITEM_POTION, 1, Some(34))));
        });
        (ds, MutableWorld::new(1))
    }

    fn held(ds: &DropState) -> Option<(i32, i32, Option<u32>)> {
        ds.with_inventory(1, |inv| inv.get_with_potion(36))
            .flatten()
    }

    fn hold_opts() -> PlayOptions {
        PlayOptions::new(-1, 1, 2)
            .with_conn_id(1)
            .with_potion_effects(true)
            .with_drink_hold(true)
    }

    #[test]
    fn begin_then_due_tick_settles_bottle_and_effect() {
        let (ds, world) = setup("due");
        let (hub, rx) = hub_pair();
        assert!(begin_drink_hold(
            &hold_opts(),
            &ds,
            0,
            (0.5, 64.0, 0.5),
            (0.0, 0.0)
        ));
        assert_eq!(
            held(&ds),
            Some((ITEM_POTION, 1, Some(34))),
            "登记时不得消耗"
        );
        // 31 ticks：未到期，不结算、不发包。
        tick_pending_drinks(Some(&hub), &ds, &world, 31);
        assert_eq!(held(&ds), Some((ITEM_POTION, 1, Some(34))));
        assert!(ds.active_effects(1).is_empty());
        assert!(rx.try_recv().is_err(), "未到期零发包");
        // 32 ticks：到期结算——扣瓶返玻璃瓶 + strength 上效果 + 本人 UpdateMobEffect。
        tick_pending_drinks(Some(&hub), &ds, &world, 32);
        assert_eq!(
            held(&ds),
            Some((ITEM_GLASS_BOTTLE, 1, None)),
            "到期必须返还玻璃瓶至原槽"
        );
        let active = ds.active_effects(1);
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].effect_id, EFFECT_STRENGTH);
        assert!(ds.pending_drink(1).is_none(), "结算后 pending 摘除");
        let pkt = rx.try_recv().expect("本人必须收到 UpdateMobEffect");
        assert_eq!(pkt.id, packets::PLAY_UPDATE_MOB_EFFECT_S2C_ID);
        let (v, _) = packets::UpdateMobEffect::decode_body(&pkt.body).unwrap();
        assert_eq!(
            (v.entity_id, v.effect_id, v.duration),
            (PLAYER_ENTITY_ID, EFFECT_STRENGTH, 3600)
        );
    }

    #[test]
    fn cancel_before_due_never_consumes() {
        let (ds, world) = setup("cancel");
        let (hub, rx) = hub_pair();
        assert!(begin_drink_hold(
            &hold_opts(),
            &ds,
            0,
            (0.5, 64.0, 0.5),
            (0.0, 0.0)
        ));
        // 松开右键钩子（mod.rs status=6）与断线钩子共用此入口。
        assert!(ds.cancel_pending_drink(1));
        tick_pending_drinks(Some(&hub), &ds, &world, 10_000);
        assert_eq!(
            held(&ds),
            Some((ITEM_POTION, 1, Some(34))),
            "取消不得消耗物品"
        );
        assert!(ds.active_effects(1).is_empty());
        assert!(rx.try_recv().is_err(), "取消零发包");
    }

    #[test]
    fn holder_changed_before_due_cancels_without_consuming() {
        let (ds, world) = setup("holder");
        let (hub, rx) = hub_pair();
        assert!(begin_drink_hold(
            &hold_opts(),
            &ds,
            0,
            (0.5, 64.0, 0.5),
            (0.0, 0.0)
        ));
        // 期间槽内被换成 healing(holder 24)：到期复核不一致 → 取消不消耗。
        ds.with_inventory(1, |inv| {
            inv.set_slot_with_potion(36, Some((ITEM_POTION, 1, Some(24))));
        });
        tick_pending_drinks(Some(&hub), &ds, &world, 32);
        assert_eq!(
            held(&ds),
            Some((ITEM_POTION, 1, Some(24))),
            "复核失败不得消耗/换瓶"
        );
        assert!(ds.active_effects(1).is_empty());
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn switch_off_ticker_clears_pending_without_settling() {
        let (ds, world) = setup("off");
        let (hub, rx) = hub_pair();
        ds.begin_pending_drink(
            1,
            PendingDrink {
                slot_idx: 36,
                hand: 0,
                item_id: ITEM_POTION,
                holder: 34,
                start_tick: 0,
                feet: (0.5, 64.0, 0.5),
                look: (0.0, 0.0),
            },
        );
        ds.set_drink_hold(false);
        tick_pending_drinks(Some(&hub), &ds, &world, 10_000);
        assert!(ds.pending_drink(1).is_none(), "开关关整表清空");
        assert_eq!(held(&ds), Some((ITEM_POTION, 1, Some(34))));
        assert!(rx.try_recv().is_err());
    }
}
