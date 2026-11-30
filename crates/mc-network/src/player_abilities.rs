//! player_abilities: P82 能力同步 0x41 联动（只兼容 26.3/777）。
//!
//! 口径（Pumpkin `player_abilities.rs` 全文真值，只读参照、未提交进仓库）：
//! S2C `PlayerAbilities`（0x41）= i8 flags + f32 BE + f32 BE；flags `0x01` 无敌 /
//! `0x02` 正在飞 / `0x04` 允许飞 / `0x08` 创造；创造下发 `0x0D`、生存下发 `0x00`
//! （飞行中切生存先清 `0x02` 即落到 `0x00`）；速度恒默认（0.05 / 0.1）。
//!
//! 服务端权威：`0x02` 飞行位只影响客户端表现（双击空格起飞/疾速挖掘手感），
//! 移动合法性与挖掘掉落判定一律不动（仍走既有 `hub.gamemode` 口径）；
//! C2S `player_abilities`（SB 40）上报直接忽略，不断线。
//!
//! 发送点（两处）：Join 序列尾部按当前模式给本连接直补一次（`login.rs`，
//! P81 0x47 之后、天气直补之前，不插既有包序）；后台 `/api/gamemode` 切换后
//! 经 [`apply_gamemode`] 给该连接真发包（模式内存 + 0x41 原子联动，离线 false）。

use crate::broadcast::{BroadcastHub, GameMode};
use mc_protocol::packets;

/// `GameMode` → 本次下发的 `PlayerAbilities`（创造 `0x0D` / 生存 `0x00`）。
pub fn abilities_for_mode(mode: GameMode) -> packets::PlayerAbilities {
    packets::PlayerAbilities::for_creative(mode == GameMode::Creative)
}

/// `GameMode` → 0x41 包体（9 字节，直写/`unicast`两用）。
pub fn abilities_body(mode: GameMode) -> Vec<u8> {
    let mut body = Vec::new();
    abilities_for_mode(mode).encode_body(&mut body);
    body
}

/// P82 模式切换联动：先写 hub 模式内存，再给该连接真发 0x41（创造 `0x0D` /
///
/// 生存 `0x00`，飞行中切生存飞行位同步清零）。离线返回 `false`
/// （调用方按既有 400 口径处理）；`unicast` 排队失败只影响即时显示，
/// 模式内存已先生效（与 `/api/give` 永不丢物品同形：状态先生效，投递只影响显示）。
pub fn apply_gamemode(hub: &BroadcastHub, conn_id: u64, mode: GameMode) -> bool {
    if !hub.set_gamemode(conn_id, mode) {
        return false;
    }
    hub.unicast(conn_id, packets::PLAY_PLAYER_ABILITIES_S2C_ID, abilities_body(mode));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hub_pair() -> (BroadcastHub, crossbeam_channel::Receiver<crate::QueuedPacket>, crossbeam_channel::Receiver<crate::QueuedPacket>) {
        let hub = BroadcastHub::new();
        let (atx, arx) = crossbeam_channel::unbounded();
        let (btx, brx) = crossbeam_channel::unbounded();
        hub.register_with_name(1, atx, 2, (0.0, 64.0, 0.0), "A".into(), "x".into());
        hub.register_with_name(2, btx, 2, (1.0, 64.0, 0.0), "B".into(), "y".into());
        (hub, arx, brx)
    }

    fn read_abilities(rx: &crossbeam_channel::Receiver<crate::QueuedPacket>) -> packets::PlayerAbilities {
        let pkt = rx.try_recv().expect("must receive PlayerAbilities");
        assert_eq!(pkt.id, packets::PLAY_PLAYER_ABILITIES_S2C_ID);
        assert_eq!(pkt.id, 0x41);
        let (v, used) = packets::PlayerAbilities::decode_body(&pkt.body).unwrap();
        assert_eq!(used, pkt.body.len());
        assert_eq!(pkt.body.len(), 9);
        v
    }

    #[test]
    fn mode_maps_to_flags_byte_exact() {
        // 创造：0x0D（无敌+允许飞+创造）；生存：0x00；速度恒默认。
        let creative = abilities_body(GameMode::Creative);
        assert_eq!(
            creative,
            vec![0x0D, 0x3D, 0x4C, 0xCC, 0xCD, 0x3D, 0xCC, 0xCC, 0xCD]
        );
        let survival = abilities_body(GameMode::Survival);
        assert_eq!(survival[0], 0x00);
        assert_eq!(&survival[1..], &creative[1..], "speeds stay default in both modes");
        assert_eq!(abilities_for_mode(GameMode::Creative).flags & 0x0C, 0x0C);
        assert_eq!(abilities_for_mode(GameMode::Survival).flags, 0x00);
    }

    #[test]
    fn apply_gamemode_sets_memory_and_delivers_0x41() {
        let (hub, arx, brx) = hub_pair();
        assert!(apply_gamemode(&hub, 1, GameMode::Creative));
        assert_eq!(hub.gamemode(1), GameMode::Creative);
        assert_eq!(hub.gamemode(2), GameMode::Survival, "per-conn isolation");
        let v = read_abilities(&arx);
        assert_eq!(v.flags, 0x0D);
        assert_eq!(v.flags & 0x04, 0x04, "allow flying must be set");
        assert_eq!(v.flags & 0x08, 0x08, "creative must be set");
        assert!(brx.try_recv().is_err(), "other connections must not be disturbed");
        // 切回生存：flags 0x00（飞行位同步清零），只有目标连接收到。
        assert!(apply_gamemode(&hub, 1, GameMode::Survival));
        assert_eq!(hub.gamemode(1), GameMode::Survival);
        let v = read_abilities(&arx);
        assert_eq!(v.flags, 0x00);
        assert_eq!(v.flags & packets::PLAYER_ABILITIES_FLYING, 0, "survival clears the flying bit");
        assert!(brx.try_recv().is_err());
    }

    #[test]
    fn apply_gamemode_offline_is_noop_false() {
        let (hub, arx, _brx) = hub_pair();
        assert!(!apply_gamemode(&hub, 999, GameMode::Creative));
        assert!(arx.try_recv().is_err(), "offline switch must not disturb anyone");
    }
}
