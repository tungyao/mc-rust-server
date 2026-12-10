//! potion_drink: P94 右键饮用药水（C2S Use Item 0x43 的药水分支，只兼容 26.3/777）。
//!
//! 口径（MVP）：
//! - 只认 `minecraft:potion` 本体（非 splash/lingering——投掷不在本任务，见残留）；
//!   手持槽由 Use Item 的 hand 决定（0=主手选中槽、1=副手 45），hand 越界即忽略
//!   （调用方照常只 ack，不断线）。holder 取背包组分（无组分按 water 兜底、无效果）。
//! - holder 无效果（water/mundane/thick/awkward）时不消耗、不处理（交还给既有
//!   eat 路径/纯 ack）——残留：空瓶无效果药水的消耗 + 玻璃瓶返还未实现（返还需
//!   背包回填/掉落口径，见任务偏差声明）。
//! - 有效果：权威扣 1 个并同步该槽（SetContainerSlot，与 `eat_held` 同口径）；
//!   定时效果登记到 DropState 并直发 UpdateMobEffect 给本人（entity=1，前于 Ack，
//!   保序与进食路径一致）+ 视者经 hub 扇出对外 id 版；瞬时效果立即结算到生存
//!   状态（Instant Health 回 `4<<amp` HP、Instant Damage 扣 `6<<amp` HP，含致死）
//!   并直发 SetHealth，不挂持续图标（vanilla 同口径，数值来源见
//!   `mc_world::potion_effects` 模块头）。Turtle Master 双效果逐条处理。
//! - 不实现 vanilla 的 32 tick 蓄饮用时长：收到 Use Item 即结算（偏差，见报告）；
//!   创造模式同样消耗（沿用本仓 `eat_held` 既有口径，不查 gamemode）。
//! - 开关 `potion_effects` 关时调用方根本不进此路径（旧包流不变）；即使误入，
//!   本函数先行返回 false 零副作用。
//!
//! 残留：蓄力饮用动画时长（32 ticks）、空瓶无效果消耗+玻璃瓶返还、Use Item On
//! （对着方块右键）饮用、喷溅/滞留投掷（另立任务）。

use tokio::io::{AsyncRead, AsyncWrite};
use super::login::{write_packet_any, PlayOptions};
use super::survival_sync::send_set_health;
use crate::drop_state::{DropState, PLAYER_ENTITY_ID};
use crate::potion_effects::update_body;
use mc_protocol::packets;
use mc_world::potion_effects::{
    effects_for_holder, instant_damage_amount, instant_health_amount, is_instant_effect,
    EFFECT_FLAGS_POTION, EFFECT_INSTANT_DAMAGE, EFFECT_INSTANT_HEALTH,
};
use std::io;

/// `minecraft:potion` 本体物品 id（mc-world 编译期查生成表；splash/lingering 为不同物品，不在本路径）。
const ITEM_POTION: i32 = mc_world::drops::ITEM_POTION;

/// 手持药水饮用：成功饮下返回 `Ok(true)`（调用方随后仍回 Ack 序列号）；
/// 非药水/无效果/开关关返回 `Ok(false)`（零副作用，调用方照常走进食/纯 ack）。
pub(crate) async fn drink_held<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    drops: &DropState,
    hand: i32,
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
    // 权威扣 1（同一次库存锁内复核物品仍在，防读后被别处改动）。
    let consumed = drops
        .with_inventory(opts.conn_id, |inv| {
            let Some((id, c, pot)) = inv.get_with_potion(idx) else {
                return false;
            };
            if id != ITEM_POTION || c <= 0 {
                return false;
            }
            inv.set_slot_with_potion(
                idx,
                if c > 1 { Some((id, c - 1, pot)) } else { None },
            );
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
    // 单槽同步（与 eat_held 同口径：SetContainerSlot 0x14）。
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
