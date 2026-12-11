//! potion_drink: P94 右键饮用药水 + P114 玻璃瓶返还/喷溅投掷（C2S Use Item
//! 0x43 的药水分支，只兼容 26.3/777）。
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
//!   模块头）。Turtle Master 双效果逐条处理。
//! - P114 玻璃瓶返还（与扣 1 同一库存锁内完成）：原栈只剩 1 个时该槽直接
//!   变玻璃瓶 ×1（vanilla 手持替换口径，单槽同步即可见）；原栈 >1 时用
//!   `add_item` 入包（可与已有玻璃瓶堆叠，否则进首个空槽，全量同步）；
//!   背包全满时以既有 Q 扔路径（朝向抛物线）在脚下生成玻璃瓶掉落实体供拾取
//!   （无世界上下文的旧入口则丢弃该瓶，生产入口 mutable+hub 齐备）。
//!   光标不参与返还（Use Item 非容器点击，无光标语义）。
//! - 不实现 vanilla 的 32 tick 蓄饮用时长：收到 Use Item 即结算（偏差原因与
//!   建议接线点见本模块尾注）；创造模式同样消耗（沿用本仓 `eat_held` 口径）。
//! - 开关 `potion_effects` 关时调用方根本不进此路径（旧包流不变）；即使误入，
//!   本函数先行返回 false 零副作用。
//!
//! 喷溅口径（`throw_splash_held`，P114）：手持 `minecraft:splash_potion`
//! 右键使用即按既有 Q 扔路径（`spawn_thrown_items_with_components`，朝向
//! 抛物线不变）投出 1 个；落地由唯一 ticker 的喷溅结算处理（见
//! `crate::potion_effects::handle_splash_landings`），本函数只负责消耗 +
//! 落子 + 单槽同步 + 刷盘。无 holder/无效果的喷溅瓶同样投出并在落地时碎裂
//! （仅粒子/音效，无效果结算），与 vanilla 一致。
//!
//! 蓄饮缺口（P114 不做，原因见任务报告）：现行 Use Item 状态机只有「收到包
//! 即结算」一条路——无 per-conn 使用中会话（`DropState` 无 pending-drink
//! 表）、`PlayerAction` 状态表（`play_block.rs` 0..=5）亦未定义松开右键的
//! RELEASE_USE_ITEM 序号（仓库内无双源真值，猜序号会错位包流）。建议接线：
//! 先双源确认 release 序号并补常量/解码测，再在 DropState 加 pending 表由
//! 唯一 ticker 到期结算、SetHeldItem/release/断线/重生取消。

use tokio::io::{AsyncRead, AsyncWrite};
use super::drop_sync::{send_full_inventory, spawn_thrown_items_with_components};
use super::login::{write_packet_any, PlayOptions};
use super::survival_sync::send_set_health;
use crate::drop_state::{DropState, PLAYER_ENTITY_ID};
use crate::potion_effects::update_body;
use mc_protocol::packets;
use mc_world::MutableWorld;
use mc_world::potion_effects::{
    effects_for_holder, instant_damage_amount, instant_health_amount, is_instant_effect,
    EFFECT_FLAGS_POTION, EFFECT_INSTANT_DAMAGE, EFFECT_INSTANT_HEALTH,
};
use std::io;

/// `minecraft:potion` 本体物品 id（mc-world 编译期查生成表；splash/lingering 为不同物品）。
const ITEM_POTION: i32 = mc_world::drops::ITEM_POTION;
/// P114：喷溅药水物品 id（投掷路径与普通物品的区分点，编译期查生成表）。
const ITEM_SPLASH_POTION: i32 = mc_world::drops::ITEM_SPLASH_POTION;
/// P114：玻璃瓶返还物品 id。
const ITEM_GLASS_BOTTLE: i32 = mc_world::drops::ITEM_GLASS_BOTTLE;

/// 手持药水饮用：成功饮下返回 `Ok(true)`（调用方随后仍回 Ack 序列号）；
/// 非药水/无效果/开关关返回 `Ok(false)`（零副作用，调用方照常走进食/纯 ack）。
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
    // hand: 0=主手（选中快捷栏）、1=副手（背包 45）；其余越界忽略。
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
    // 权威扣 1 + 玻璃瓶返还（同一次库存锁内复核仍是同一瓶，防读后被别处改动）：
    // 原栈只剩 1 个 -> 该槽直接变玻璃瓶；原栈 >1 -> `add_item` 入包（满包时
    // 记 leftover，稍后经 Q 扔路径在脚下生成掉落实体）。
    let mut bottle_elsewhere = false;
    let mut bottle_left = false;
    let consumed = drops
        .with_inventory(opts.conn_id, |inv| {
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
        return Ok(false);
    }
    let mut need_health_sync = false;
    for &(effect_id, duration, amplifier) in effects {
        if is_instant_effect(effect_id) {
            // 瞬时结算：治疗/伤害立即入账（Instant Damage 可致死，与 vanilla 一致；
            // Saturation 不出现在药水表，此处按无操作兜底防御）。
            let changed = drops
                .apply_survival(opts.conn_id, |s| match effect_id {
                    EFFECT_INSTANT_HEALTH => s.heal(instant_health_amount(amplifier)),
                    EFFECT_INSTANT_DAMAGE => s.hurt(instant_damage_amount(amplifier)),
                    _ => false,
                })
                .map(|(_, changed)| changed)
                .unwrap_or(false);
            need_health_sync |= changed;
            continue;
        }
        // 定时效果：登记状态后直发本人（entity=1）+ 扇出视者（对外 id）。
        // 合并无变化（同级更短/低级被忽略）时客户端已有图标，免重发（与后台同口径）。
        let applied = drops.apply_mob_effect(
            opts.conn_id,
            effect_id,
            amplifier,
            duration,
            EFFECT_FLAGS_POTION,
        );
        if let Some(applied) = applied {
            if applied.changed {
                write_packet_any(
                    stream,
                    packets::PLAY_UPDATE_MOB_EFFECT_S2C_ID,
                    &update_body(PLAYER_ENTITY_ID, &applied.snapshot),
                    opts.threshold,
                )
                .await?;
                if let Some(hub) = &opts.hub {
                    crate::potion_effects::send_update_to_viewers(
                        hub,
                        opts.conn_id,
                        &applied.snapshot,
                    );
                }
            }
        }
    }
    if need_health_sync {
        send_set_health(stream, opts, drops, opts.conn_id).await?;
    }
    // P114：背包满时玻璃瓶改脚下掉落（既有 Q 扔路径：朝向抛物线 + 40 tick
    // 拾取延迟）；无世界上下文（旧入口）直接丢弃，见模块头口径。
    if bottle_left {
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
    if bottle_elsewhere && !bottle_left {
        send_full_inventory(stream, opts, drops).await?;
    } else {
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
    }
    if let Some(tag) = drops.player_tag(opts.conn_id) {
        drops.save_inventory(opts.conn_id, &tag);
    }
    Ok(true)
}

/// P114：手持喷溅药水右键投掷（Use Item 分支）。手持槽由 hand 决定
/// （0=主手、1=副手 45）；命中 `minecraft:splash_potion` 时权威扣 1 并按
/// 既有 Q 扔路径朝向抛物线落子，落地后果由唯一 ticker 统一结算（碎裂 +
/// 半径效果，见 `crate::potion_effects::handle_splash_landings`）。
/// 非喷溅瓶/空手/开关关返回 `Ok(false)` 零副作用（调用方走饮用/进食路径）。
pub(crate) async fn throw_splash_held<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    drops: &DropState,
    world: &MutableWorld,
    hand: i32,
    feet: (f64, f64, f64),
    look: (f32, f32),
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
    // 读手持整栈（holder + 通用组件随投掷保真）；复核仍是喷溅瓶后同锁扣 1。
    let held = drops
        .with_inventory(opts.conn_id, |inv| inv.get_with_components(idx))
        .flatten();
    let Some(stack) = held else {
        return Ok(false);
    };
    if stack.item_id != ITEM_SPLASH_POTION || stack.count <= 0 {
        return Ok(false);
    }
    let consumed = drops
        .with_inventory(opts.conn_id, |inv| {
            let Some(cur) = inv.get_with_components(idx) else {
                return false;
            };
            if cur.item_id != ITEM_SPLASH_POTION || cur.count <= 0 {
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
        ITEM_SPLASH_POTION,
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
