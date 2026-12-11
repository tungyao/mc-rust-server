//! tool_durability_sync: P105 连接侧耐久扣减 + 单槽同步 + START 时间戳。
//!
//! 时间纪律（R1 教训）：本模块**不推进任何游戏时间**，只在收到 C2S 包的那一刻
//! 用 `Instant::now()` 取墙钟时刻，STOP 时与 START 时刻相减得到 elapsed；
//! 不新增 per-conn ticker、不碰 `WorldTimeState`。全服唯一 50ms ticker 仍只在
//! drop_state，与本模块无关。

use tokio::io::{AsyncRead, AsyncWrite};

use super::login::{write_packet_any, PlayOptions};
use mc_protocol::packets;
use mc_world::tool_durability::{self, DurabilityAction};
use std::io;
use std::time::Instant;

/// P113：unbreaking 逐次种子基底算子（世界 seed ⊕ 连接 ⊕ tick 的混合常数，
/// 与已损耐久/物品在锁内再混合；见 `consume_and_sync`）。
const UNBREAKING_SEED_MIX: i64 = 0x554e_4253;

/// 一次合法 START 的留痕。只有同一目标 + 时长达标才放行 STOP 的破坏；
/// 缺 START / 换目标 / 快速点击一律只 ack 不破坏（堵住客户端预测绕过）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct DigStart {
    pub(crate) at: Instant,
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) z: i32,
    /// 该工具 + 该方块的最短时长，START 时按档位算出（见 mc_world::tool_durability）。
    pub(crate) required_ms: u64,
}

impl DigStart {
    pub(crate) fn new(at: Instant, x: i32, y: i32, z: i32, required_ms: u64) -> Self {
        Self { at, x, y, z, required_ms }
    }

    pub(crate) fn allows(&self, now: Instant, x: i32, y: i32, z: i32) -> bool {
        self.x == x
            && self.y == y
            && self.z == z
            && tool_durability::speed_gate_pass(
                self.required_ms,
                now.saturating_duration_since(self.at).as_millis() as u64,
            )
    }
}

/// 成功挖掉方块后扣 1 点耐久并单槽同步（SetContainerSlot 0x14）。
/// 返回 `Ok(true)` = 确实改了背包并发包；非工具/开关关/无背包 = `Ok(false)` 零副作用。
/// 耐久耗尽时清槽（工具消失），同步包里该槽为空栈。
/// P113：`unbreaking` 组件使本次消耗按种子判定省下（`Spared`，零发包零改栈）；
/// 种子 = 世界 seed ⊕ 连接 ⊕ 全局 tick ⊕ 已损耐久 ⊕ 物品（逐次变化，
/// 纯函数判定见 `mc_world::enchanting::unbreaking_spares_damage`，单测固定种子）。
pub(crate) async fn consume_and_sync<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    opts: &PlayOptions,
    held_item: Option<i32>,
) -> io::Result<bool> {
    if !opts.tool_durability {
        return Ok(false);
    }
    let Some(tool) = tool_durability::dig_tool(held_item) else {
        return Ok(false);
    };
    let Some(ds) = &opts.drops else {
        return Ok(false);
    };
    let idx = ds
        .with_inventory(opts.conn_id, |inv| inv.selected_slot_index())
        .unwrap_or(usize::MAX);
    if idx >= mc_world::inventory::SLOT_COUNT {
        return Ok(false);
    }
    // 权威扣 1：锁内复核手持物品未变，防 START/STOP 之间换手误伤。
    // unbreaking 种子基底在锁外取（世界 seed/连接/tick），已损耐久在锁内混入。
    let seed_base = ds.seed()
        ^ UNBREAKING_SEED_MIX
        ^ (opts.conn_id as i64).wrapping_mul(0x9e37)
        ^ ds.tick_count() as i64;
    let action = ds
        .with_inventory(opts.conn_id, |inv| {
            let Some(mut stack) = inv.get_with_components(idx) else {
                return DurabilityAction::NoTool;
            };
            if stack.item_id != tool.item_id || stack.count <= 0 {
                return DurabilityAction::NoTool;
            }
            let seed = seed_base
                ^ stack.item_id as i64
                ^ (stack.damage().unwrap_or(0) as i64).wrapping_mul(0x85eb);
            let action = tool_durability::apply_consume_with_seed(&mut stack, seed);
            match action {
                DurabilityAction::Broken => {
                    inv.set_slot_with_components(idx, None);
                }
                DurabilityAction::Damage(_) => {
                    inv.set_slot_with_components(idx, Some(stack));
                }
                DurabilityAction::NoTool | DurabilityAction::Spared => {}
            }
            action
        })
        .unwrap_or(DurabilityAction::NoTool);
    if action == DurabilityAction::NoTool || action == DurabilityAction::Spared {
        return Ok(false);
    }
    let (slot, state) = ds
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
    if let Some(tag) = ds.player_tag(opts.conn_id) {
        ds.save_inventory(opts.conn_id, &tag);
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dig_start_gate_checks_target_and_elapsed() {
        let now = Instant::now();
        let start = DigStart::new(now, 1, 2, 3, 500);
        assert!(!start.allows(now, 1, 2, 3), "zero elapsed must be blocked");
        assert!(!start.allows(now + std::time::Duration::from_millis(499), 1, 2, 3));
        assert!(start.allows(now + std::time::Duration::from_millis(500), 1, 2, 3));
        assert!(
            !start.allows(now + std::time::Duration::from_secs(10), 4, 2, 3),
            "different target must not inherit the START timestamp"
        );
    }
}
