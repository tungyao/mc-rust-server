//! play_block: 挖掘/放置 C2S + 方块更新 S2C，只兼容 26.3/777。
//!
//! ID 来源：minecraft.wiki Play 包表（777，见 `docs/packet-map-777.md` §6）：
//! - SB `player_action` 0x29：Status VarInt + Position + Face Byte + Sequence VarInt
//! - SB `use_item_on` 0x42：Hand VarInt + Position + Face VarInt + 3×Float + 2×Bool + Sequence VarInt
//! - SB `use_item` 0x43：Hand VarInt + Sequence VarInt + Yaw/Pitch Float
//! - SB `punch` 0x2E：空包体（手臂挥动动画，无状态变化）
//! - CB `block_update` 0x08：Position + blockstate VarInt（全局 palette ID）
//! - CB `block_changed_ack` 0x04：Sequence VarInt（确认客户端预测，拒绝时先发 BlockUpdate 回滚）
//!
//! P17 只用以上包：创造风格即时破坏/放置；`Set Held Item`(0x36) 按 Short 解析切手持；
//! `Set Creative Mode Slot`(0x39) 在 P104 起由 `play_creative_slot` 按
//! **Short + delimited Slot** 双源确认布局解析（仍受 NetConfig 开关控制，关时安全忽略），
//! 早期“暂不解析”口径仅指 P18–P103；误解析会错位整条 TCP 流，故不猜字节。
//! 放置统一用服务端默认材料。
use crate::packets::codec::{
    encode_packet, read_bool, read_f32_be, read_i64_be, write_bool, write_f32_be, write_i64_be,
};
use crate::{read_varint, read_varlong, write_varint, write_varlong, ProtocolError};

// 以下包 ID 全部编译期从 `mc-registry` 由 data/777/packets.json 生成的 PACKETS 表派生。

/// C2S Player Action（挖方块/取消/完成/丢弃等）包 ID（777 SB `0x29`）。
pub const PLAY_PLAYER_ACTION_C2S_ID: i32 = super::packet_id("serverbound.play", "player_action");
/// C2S Use Item On（对方块使用/放置）包 ID（777 SB `0x42`）。
pub const PLAY_USE_ITEM_ON_C2S_ID: i32 = super::packet_id("serverbound.play", "use_item_on");
/// C2S Use Item（空手使用）包 ID（777 SB `0x43`）。
pub const PLAY_USE_ITEM_C2S_ID: i32 = super::packet_id("serverbound.play", "use_item");
/// C2S Punch（挥拳动画）包 ID（777 SB `0x2E`）：空包体，只忽略。
pub const PLAY_PUNCH_C2S_ID: i32 = super::packet_id("serverbound.play", "punch");
/// C2S Client Command（死亡界面 Respawn 按钮 / 统计信息请求）包 ID（777 SB `0x0C`）。
/// 包体：Action VarInt（0 = perform_respawn，1 = request_stats）。
/// P62：之前被当未知包忽略 → 死亡界面点重生毫无反应、卡死。
pub const PLAY_CLIENT_COMMAND_C2S_ID: i32 = super::packet_id("serverbound.play", "client_command");
/// Client Command Action：死亡重生（26.3 `ServerboundClientCommandPacket$Action.PERFORM_RESPAWN`）。
pub const CLIENT_COMMAND_RESPAWN: i32 = 0;
/// Client Command Action：请求统计（26.3 `REQUEST_STATS`；本服 journal/stats 走 HTTP，不处理）。
pub const CLIENT_COMMAND_REQUEST_STATS: i32 = 1;
/// C2S Click Container：`container_click`（Hashed Slot 复杂，本轮只忽略不断线，见模块文档）。
pub const PLAY_CLICK_CONTAINER_C2S_ID: i32 = super::packet_id("serverbound.play", "container_click");
/// C2S Set Held Item（切换手持槽位）包 ID（777 SB `0x36`）：P17 暂不解析，只忽略。
pub const PLAY_SET_HELD_ITEM_C2S_ID: i32 = super::packet_id("serverbound.play", "set_carried_item");
/// C2S Set Creative Mode Slot（创造模式点物品）包 ID（777 SB `0x39`）：
/// P104 起由 `play_creative_slot` 解析（Short + delimited Slot，双源见该模块头）。
pub const PLAY_SET_CREATIVE_SLOT_C2S_ID: i32 = super::packet_id("serverbound.play", "set_creative_mode_slot");
/// S2C Block Update（单方块变更）包 ID（777 CB `0x08`）。
pub const PLAY_BLOCK_UPDATE_S2C_ID: i32 = super::packet_id("clientbound.play", "block_update");
/// S2C Acknowledge Block Change（确认方块变更序列号）包 ID（777 CB `0x04`）。
pub const PLAY_BLOCK_CHANGED_ACK_S2C_ID: i32 = super::packet_id("clientbound.play", "block_changed_ack");

/// Player Action Status：开始挖掘（26.3 jar `ServerboundPlayerActionPacket$Action` ordinal 0；
/// 创造模式下客户端只发这个，视为已完成）。
pub const PLAYER_ACTION_START_DIG: i32 = 0;
/// Player Action Status：换挖掘朝向（26.3 新增 `CHANGE_DESTROY_DIRECTION` ordinal 1；
/// 只 ack，不改世界——之前误标为取消，见 P18.2 修）。
pub const PLAYER_ACTION_CHANGE_DIRECTION: i32 = 1;
/// Player Action Status：取消挖掘（26.3 `ABORT_DESTROY_BLOCK` ordinal 2；
/// 之前误标为完成，导致松开鼠标即破坏，见 P18.2 修）。
pub const PLAYER_ACTION_CANCEL_DIG: i32 = 2;
/// Player Action Status：完成挖掘（26.3 `STOP_DESTROY_BLOCK` ordinal 3；
/// 生存模式按住挖完、客户端进度满后才发；之前误标为 2，把 ABORT 当完成处理）。
pub const PLAYER_ACTION_FINISH_DIG: i32 = 3;
/// Player Action Status：扔整组手持（26.3 `DROP_ALL_ITEMS` ordinal 4；
/// 原版 Q（Ctrl+Q）发这个；不碰方块，只从手持槽拿走整栈并在脚下生成掉落实体）。
pub const PLAYER_ACTION_DROP_ALL_ITEMS: i32 = 4;
/// Player Action Status：扔 1 个手持（26.3 `DROP_ITEM` ordinal 5；
/// 原版 Q 发这个；空手时只 ack，不落子不断线）。
pub const PLAYER_ACTION_DROP_ITEM: i32 = 5;
/// Player Action Status：松开右键/释放使用中物品（26.3 `RELEASE_USE_ITEM`
/// ordinal **6**；P117 双源确认：Pumpkin `player_action.rs` 明示「26.3 在
/// action 1 插入 CHANGE_DESTROY_DIRECTION、其后全部 +1，内部旧编号
/// ReleaseItemInUse=5 经 `status_from_version` 映射为 26.3 线上 6」，
/// 与 vanilla 26.3 反编译枚举声明序（START/CHANGE/ABORT/STOP/DROP_ALL/
/// DROP_ITEM/**RELEASE_USE_ITEM**/SWAP/STAB，`readEnum` 按 ordinal 编码）
/// 及 mineflayer pc26.3「javap 26.3 server jar」对照表（release ≤26.2=5、
/// 26.3=6）三方一致。minecraft.wiki 协议表仍标 5 是未纳入 CHANGE 的旧表
/// （其 1..=4 亦与本仓 jar 口径不符），不作 26.3 真值。松开右键时客户端
/// 发此包（位置 0/0/0、face -Y、sequence 恒 0），vanilla 服务端不回 Ack。
pub const PLAYER_ACTION_RELEASE_USE_ITEM: i32 = 6;

/// 方块坐标 pack：26 位 x + 26 位 z + 12 位 y（见 wiki Data types/Position）。
/// `((x & 0x3FFFFFF) << 38) | ((z & 0x3FFFFFF) << 12) | (y & 0xFFF)`。
pub fn pack_block_pos(x: i32, y: i32, z: i32) -> u64 {
    ((x as u64 & 0x3FF_FFFF) << 38) | ((z as u64 & 0x3FF_FFFF) << 12) | (y as u64 & 0xFFF)
}

/// 方块坐标 unpack：i64 算术右移保留符号（负坐标正确）。
pub fn unpack_block_pos(v: u64) -> (i32, i32, i32) {
    let s = v as i64;
    ((s >> 38) as i32, ((s << 52) >> 52) as i32, ((s << 26) >> 38) as i32)
}

fn read_block_pos(buf: &[u8]) -> Result<((i32, i32, i32), usize), ProtocolError> {
    let (v, n) = read_i64_be(buf)?;
    Ok((unpack_block_pos(v as u64), n))
}

fn write_block_pos(x: i32, y: i32, z: i32, out: &mut Vec<u8>) {
    write_i64_be(pack_block_pos(x, y, z) as i64, out);
}

/// Face → 被点击方块的邻居偏移（wiki Player Action 表：0:-Y 1:+Y 2:-Z 3:+Z 4:-X 5:+X）。
/// 非法 face 返回 None（调用方只 ack，不改世界）。
pub fn face_offset(face: i8) -> Option<(i32, i32, i32)> {
    match face {
        0 => Some((0, -1, 0)),
        1 => Some((0, 1, 0)),
        2 => Some((0, 0, -1)),
        3 => Some((0, 0, 1)),
        4 => Some((-1, 0, 0)),
        5 => Some((1, 0, 0)),
        _ => None,
    }
}

/// C2S Player Action（0x29）：Status + 方块坐标 + Face(i8) + Sequence。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerAction {
    pub status: i32,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub face: i8,
    pub sequence: i32,
}

impl PlayerAction {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.status, out);
        write_block_pos(self.x, self.y, self.z, out);
        out.push(self.face as u8);
        write_varint(self.sequence, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (status, n) = read_varint(&buf[off..])?;
        off += n;
        let ((x, y, z), n) = read_block_pos(&buf[off..])?;
        off += n;
        if buf.len() <= off {
            return Err(ProtocolError::UnexpectedEof);
        }
        let face = buf[off] as i8;
        off += 1;
        let (sequence, n) = read_varint(&buf[off..])?;
        off += n;
        Ok((Self { status, x, y, z, face, sequence }, off))
    }
}

/// C2S Client Command（0x0C）：单 VarInt Action。
/// P62：死亡界面 Respawn 按钮发 action 0；解码失败不断线，调用方忽略即可。
pub fn decode_client_command(buf: &[u8]) -> Result<(i32, usize), ProtocolError> {
    read_varint(buf)
}

/// C2S Use Item On（0x42）：Hand + 方块坐标 + Face(VarInt) + 3×Float + 2×Bool + Sequence。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UseItemOn {
    pub hand: i32,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub face: i32,
    pub cursor_x: f32,
    pub cursor_y: f32,
    pub cursor_z: f32,
    pub inside_block: bool,
    pub world_border_hit: bool,
    pub sequence: i32,
}

impl UseItemOn {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.hand, out);
        write_block_pos(self.x, self.y, self.z, out);
        write_varint(self.face, out);
        write_f32_be(self.cursor_x, out);
        write_f32_be(self.cursor_y, out);
        write_f32_be(self.cursor_z, out);
        write_bool(self.inside_block, out);
        write_bool(self.world_border_hit, out);
        write_varint(self.sequence, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (hand, n) = read_varint(&buf[off..])?;
        off += n;
        let ((x, y, z), n) = read_block_pos(&buf[off..])?;
        off += n;
        let (face, n) = read_varint(&buf[off..])?;
        off += n;
        let (cursor_x, n) = read_f32_be(&buf[off..])?;
        off += n;
        let (cursor_y, n) = read_f32_be(&buf[off..])?;
        off += n;
        let (cursor_z, n) = read_f32_be(&buf[off..])?;
        off += n;
        let (inside_block, n) = read_bool(&buf[off..])?;
        off += n;
        let (world_border_hit, n) = read_bool(&buf[off..])?;
        off += n;
        let (sequence, n) = read_varint(&buf[off..])?;
        off += n;
        Ok((
            Self {
                hand,
                x,
                y,
                z,
                face,
                cursor_x,
                cursor_y,
                cursor_z,
                inside_block,
                world_border_hit,
                sequence,
            },
            off,
        ))
    }
}

/// C2S Use Item（0x43）：Hand + Sequence + Yaw + Pitch（无方块目标，只 ack）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UseItem {
    pub hand: i32,
    pub sequence: i32,
    pub yaw: f32,
    pub pitch: f32,
}

impl UseItem {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.hand, out);
        write_varint(self.sequence, out);
        write_f32_be(self.yaw, out);
        write_f32_be(self.pitch, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (hand, n) = read_varint(&buf[off..])?;
        off += n;
        let (sequence, n) = read_varint(&buf[off..])?;
        off += n;
        let (yaw, n) = read_f32_be(&buf[off..])?;
        off += n;
        let (pitch, n) = read_f32_be(&buf[off..])?;
        off += n;
        Ok((Self { hand, sequence, yaw, pitch }, off))
    }
}

/// S2C Block Update（0x08）包体：方块坐标 + 新 blockstate ID（全局 palette）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockUpdate {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub block_id: i32,
}

impl BlockUpdate {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_block_pos(self.x, self.y, self.z, out);
        write_varint(self.block_id, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let ((x, y, z), n) = read_block_pos(buf)?;
        let (block_id, m) = read_varint(&buf[n..])?;
        Ok((Self { x, y, z, block_id }, n + m))
    }
}

// ---------------------------------------------------------------------------
// P47 S2C Block Destruction（原 wiki 名 Set Block Destroy Stage）0x05：
// 包 ID 查 `data/777/packets.json` 的 `clientbound.play.block_destruction`=5；
// 包体按 wiki 26.3 已验证口径：Entity ID VarInt + BlockPos(packed i64 BE，
// 与 block_update/player_action 同一个 helper) + Destroy Stage u8（0..=9 进度，
// 255 取消破坏动画）。不猜字节、不复用 Ack 布局。
// ---------------------------------------------------------------------------

/// S2C Update Section Blocks 包 ID（777 CB `0x56`，data/777/packets.json `section_blocks_update`=86）。
pub const PLAY_SECTION_BLOCKS_UPDATE_S2C_ID: i32 =
    super::packet_id("clientbound.play", "section_blocks_update");
/// 一个 section 内最多 16×16×16 = 4096 格；count 超过此数必是坏包，直接拒绝。
pub const SECTION_BLOCKS_UPDATE_MAX_ENTRIES: i32 = 4096;

// ---------------------------------------------------------------------------
// P80 S2C Update Section Blocks（0x56）：同一 section 内多格批量更新。
//
// 口径（Pumpkin 只读参照，未进仓库；Pumpkin 为准已由用户确认）：
// - `pumpkin-protocol/.../play/multi_block_update.rs::CMultiBlockUpdate`
//   26.3 分支：`packed i64 BE section pos + VarInt count + VarLong 数组`
//   （1.16..=1.19.4 才有的 `suppress_light_updates bool` 26.3 无此字段，不要加）；
// - section 打包：`pumpkin-util/.../vector3.rs::packed_chunk_pos`
//   `((x & 0x3FFFFF) << 42) | ((z & 0x3FFFFF) << 20) | (y & 0xFFFFF)`
//   （x/z 22 bit、y 20 bit 有符号）；解包 `unpacked_chunk_pos` 为算术右移；
// - 条目位拼：`(u64 state_id << 12) | (local & 0xFFF)`，local 由
//   `pack_local_chunk_section` 得：`((x&15) << 8) | ((z&15) << 4) | (y&15)`；
// - section 归属：`chunk_section_from_pos` 即 `(x >> 4, y >> 4, z >> 4)`（算术右移）。
//
// count=0 按 Pumpkin 空构造口径接受（`new(&[])` 写出 count 0，读回空数组；
// 单测锁定），count<0 或 >4096 拒绝。
// ---------------------------------------------------------------------------

/// 方块坐标所属的 section 坐标（Pumpkin `chunk_section_from_pos` 同口径）。
pub fn section_of_block(x: i32, y: i32, z: i32) -> (i32, i32, i32) {
    (x >> 4, y >> 4, z >> 4)
}

/// Section 坐标 pack（Pumpkin `packed_chunk_pos` 同口径）。
pub fn pack_section_pos(sx: i32, sy: i32, sz: i32) -> i64 {
    (((sx as i64) & 0x3F_FFFF) << 42) | (((sz as i64) & 0x3F_FFFF) << 20) | ((sy as i64) & 0xF_FFFF)
}

/// Section 坐标 unpack（Pumpkin `unpacked_chunk_pos` 同口径，算术右移保符号）。
pub fn unpack_section_pos(v: i64) -> (i32, i32, i32) {
    ((v >> 42) as i32, ((v << 44) >> 44) as i32, ((v << 22) >> 42) as i32)
}

/// Section 内局部坐标 pack（Pumpkin `pack_local_chunk_section` 同口径）。
pub fn pack_section_local(x: i32, y: i32, z: i32) -> u16 {
    ((((x & 15) << 8) | ((z & 15) << 4) | (y & 15)) & 0xFFF) as u16
}

/// 单条目 pack：`(state_id << 12) | local`（Pumpkin 写路径同口径）。
pub fn pack_section_entry(state_id: u16, x: i32, y: i32, z: i32) -> u64 {
    ((state_id as u64) << 12) | (pack_section_local(x, y, z) as u64)
}

/// 单条目 unpack：低 12 位为 local，高位为 state_id（Pumpkin 读路径同口径）。
/// 返回 `(rel_x, rel_z, rel_y, state_id)`，调用方按
/// `(sx << 4) + rel_x` 还原全局坐标（Pumpkin 读路径同口径）。
pub fn unpack_section_entry(v: u64) -> (i32, i32, i32, u16) {
    let local = (v & 0xFFF) as i32;
    (((local >> 8) & 0xF), ((local >> 4) & 0xF), (local & 0xF), (v >> 12) as u16)
}

/// S2C Update Section Blocks（0x56）包体：section 坐标 + 同 section 条目数组。
/// `block_id` 为全局 blockstate ID（与 [`BlockUpdate`] 同口径，u16 足够覆盖全表）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionBlocksUpdate {
    pub section: (i32, i32, i32),
    pub entries: Vec<SectionBlockEntry>,
}

/// 0x56 单条目：全局方块坐标 + 新 blockstate ID。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectionBlockEntry {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub block_id: u16,
}

impl SectionBlocksUpdate {
    /// 按全局坐标构造（调用方保证同 section；跨 section 条目解回坐标仍正确，
    /// 只是客户端按包头 section 相对寻址——生产路径只传同 section，见 `DropState`）。
    pub fn new(section: (i32, i32, i32), entries: Vec<SectionBlockEntry>) -> Self {
        Self { section, entries }
    }

    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_i64_be(pack_section_pos(self.section.0, self.section.1, self.section.2), out);
        write_varint(self.entries.len() as i32, out);
        for e in &self.entries {
            write_varlong(pack_section_entry(e.block_id, e.x, e.y, e.z) as i64, out);
        }
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (packed, mut off) = read_i64_be(buf)?;
        let (sx, sy, sz) = unpack_section_pos(packed);
        let (count, n) = read_varint(&buf[off..])?;
        off += n;
        if !(0..=SECTION_BLOCKS_UPDATE_MAX_ENTRIES).contains(&count) {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut entries = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let (v, n) = read_varlong(&buf[off..])?;
            off += n;
            let (rel_x, rel_z, rel_y, state_id) = unpack_section_entry(v as u64);
            entries.push(SectionBlockEntry {
                x: (sx << 4) + rel_x,
                y: (sy << 4) + rel_y,
                z: (sz << 4) + rel_z,
                block_id: state_id,
            });
        }
        Ok((Self { section: (sx, sy, sz), entries }, off))
    }
}

/// SectionBlocksUpdate 打成完整线包。
pub fn encode_section_blocks_update_packet(v: &SectionBlocksUpdate, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_SECTION_BLOCKS_UPDATE_S2C_ID, &body, out);
}

/// S2C Block Destruction 包 ID（777 CB `0x05`）。
pub const PLAY_BLOCK_DESTRUCTION_S2C_ID: i32 =
    super::packet_id("clientbound.play", "block_destruction");
/// 破坏进度取消（客户端把 stage=255 解释为清除进度）。
pub const DESTROY_STAGE_CANCEL: u8 = 255;
/// 最大破坏进度（0..=9，共 10 段）。
pub const DESTROY_STAGE_MAX: u8 = 9;

/// P84：挖掘进度（0.0..=1.0 fraction）→ 0x05 stage（0..=9）映射。
/// 原版 overlay 共 10 段（Pumpkin `block_destroy_stage.rs` 真源：
/// `destroy_stage: i8` 0..=9，-1/255 清除）；越界钳制，非有限按 0
/// （只做展示，永不断线）。生产落点目前只发起点（START→0.0→0，
/// 无计时模型不推进，见 `login_route`），映射表先行 pin 住供后续 tick 复用。
pub fn destroy_stage_for_progress(progress: f32) -> u8 {
    if !progress.is_finite() || progress <= 0.0 {
        return 0;
    }
    if progress >= 1.0 {
        return DESTROY_STAGE_MAX;
    }
    (progress * 10.0).floor() as u8
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockDestruction {
    pub entity_id: i32,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub stage: u8,
}

impl BlockDestruction {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        write_block_pos(self.x, self.y, self.z, out);
        out.push(self.stage);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (entity_id, n) = read_varint(buf)?;
        let ((x, y, z), m) = read_block_pos(&buf[n..])?;
        if buf.len() < n + m + 1 {
            return Err(ProtocolError::UnexpectedEof);
        }
        Ok((Self { entity_id, x, y, z, stage: buf[n + m] }, n + m + 1))
    }
}

/// Block Update 打成完整线包。
pub fn encode_block_update_packet(v: &BlockUpdate, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_BLOCK_UPDATE_S2C_ID, &body, out);
}

/// P84：Block Destruction 打成完整线包（0x05；视距扇出用裸包体，见 hub）。
pub fn encode_block_destruction_packet(v: &BlockDestruction, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_BLOCK_DESTRUCTION_S2C_ID, &body, out);
}

/// Acknowledge Block Change（0x04）打成完整线包：只有 Sequence VarInt。
pub fn encode_block_changed_ack_packet(sequence: i32, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    write_varint(sequence, &mut body);
    encode_packet(PLAY_BLOCK_CHANGED_ACK_S2C_ID, &body, out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::codec::decode_packet_id;
    use crate::read_varint;

    #[test]
    fn block_interaction_packet_ids_match_777() {
        assert_eq!(PLAY_PLAYER_ACTION_C2S_ID, 0x29);
        assert_eq!(PLAY_USE_ITEM_ON_C2S_ID, 0x42);
        assert_eq!(PLAY_USE_ITEM_C2S_ID, 0x43);
        assert_eq!(PLAY_PUNCH_C2S_ID, 0x2E);
        assert_eq!(PLAY_CLIENT_COMMAND_C2S_ID, 0x0C);
        assert_eq!(PLAY_BLOCK_UPDATE_S2C_ID, 0x08);
        assert_eq!(PLAY_BLOCK_CHANGED_ACK_S2C_ID, 0x04);
    }

    #[test]
    fn block_pos_pack_unpack_roundtrip_with_negatives() {
        for (x, y, z) in [
            (0, 0, 0),
            (369, 73, 381),
            (-1, -64, -1),
            (-30000000, 320, 30000000),
            (30000000, -2048, -30000000),
            (33_554_431, 2047, -33_554_432),
        ] {
            assert_eq!(unpack_block_pos(pack_block_pos(x, y, z)), (x, y, z), "pos=({x},{y},{z})");
        }
        // 已知向量：(1,64,-1) 的高低位布局
        let v = pack_block_pos(1, 64, -1);
        assert_eq!(v, (1u64 << 38) | (0x3FF_FFFFu64 << 12) | 64);
    }

    #[test]
    fn face_offsets_cover_six_sides() {
        assert_eq!(face_offset(0), Some((0, -1, 0)));
        assert_eq!(face_offset(1), Some((0, 1, 0)));
        assert_eq!(face_offset(2), Some((0, 0, -1)));
        assert_eq!(face_offset(3), Some((0, 0, 1)));
        assert_eq!(face_offset(4), Some((-1, 0, 0)));
        assert_eq!(face_offset(5), Some((1, 0, 0)));
        assert_eq!(face_offset(6), None);
        assert_eq!(face_offset(-1), None);
    }

    #[test]
    fn player_action_roundtrip() {
        let v = PlayerAction { status: 2, x: 369, y: 72, z: 381, face: 1, sequence: 7 };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = PlayerAction::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // 截断必须报错（Face/Sequence 缺失）
        assert!(PlayerAction::decode_body(&body[..body.len() - 2]).is_err());
        assert!(PlayerAction::decode_body(&[]).is_err());
    }

    #[test]
    fn use_item_on_roundtrip() {
        let v = UseItemOn {
            hand: 0,
            x: 369,
            y: 72,
            z: 381,
            face: 1,
            cursor_x: 0.5,
            cursor_y: 1.0,
            cursor_z: 0.25,
            inside_block: false,
            world_border_hit: false,
            sequence: 9,
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = UseItemOn::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        assert!(UseItemOn::decode_body(&body[..5]).is_err());
    }

    #[test]
    fn use_item_roundtrip() {
        let v = UseItem { hand: 1, sequence: 3, yaw: 90.0, pitch: -10.0 };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = UseItem::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        assert!(UseItem::decode_body(&[0x00]).is_err());
    }

    #[test]
    fn block_update_and_ack_wire_packets() {
        let u = BlockUpdate { x: 369, y: 72, z: 381, block_id: 0 };
        let mut pkt = Vec::new();
        encode_block_update_packet(&u, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_BLOCK_UPDATE_S2C_ID);
        assert_eq!(BlockUpdate::decode_body(&pkt[n + m..]).unwrap().0, u);

        let mut ack = Vec::new();
        encode_block_changed_ack_packet(7, &mut ack);
        let (_, n) = read_varint(&ack).unwrap();
        let (id, m) = decode_packet_id(&ack[n..]).unwrap();
        assert_eq!(id, PLAY_BLOCK_CHANGED_ACK_S2C_ID);
        assert_eq!(read_varint(&ack[n + m..]).unwrap().0, 7);
    }

    #[test]
    fn section_blocks_update_packet_id_is_0x56() {
        // data/777/packets.json `clientbound.play.section_blocks_update` = 86。
        assert_eq!(PLAY_SECTION_BLOCKS_UPDATE_S2C_ID, 0x56);
        assert_eq!(PLAY_SECTION_BLOCKS_UPDATE_S2C_ID, 86);
        assert_eq!(
            mc_registry::packet_id_in("clientbound.play", "section_blocks_update"),
            Some(86)
        );
    }

    #[test]
    fn section_pos_pack_unpack_with_negatives() {
        // section 归属：算术右移（Pumpkin `chunk_section_from_pos` 同口径）。
        assert_eq!(section_of_block(369, 72, 381), (23, 4, 23));
        assert_eq!(section_of_block(-1, -64, -1), (-1, -4, -1));
        assert_eq!(section_of_block(-16, -65, 16), (-1, -5, 1));
        // pack/unpack 往返（含负 section；Pumpkin packed/unpacked_chunk_pos 同口径）。
        for s in [(0, 0, 0), (23, 4, 23), (-1, -4, -1), (-1, -5, 1), (1874999, 20, -1874999)] {
            assert_eq!(unpack_section_pos(pack_section_pos(s.0, s.1, s.2)), s, "section={s:?}");
        }
        // 已知向量：section (23,4,23) = (23<<42)|(23<<20)|4。
        assert_eq!(
            pack_section_pos(23, 4, 23),
            ((23i64) << 42) | ((23i64) << 20) | 4
        );
        // section y 只占低 20 位有符号（与 x/z 22 位不同，不要混成 block pos 布局）。
        let (sx, sy, sz) = unpack_section_pos(pack_section_pos(0, -4, 0));
        assert_eq!((sx, sy, sz), (0, -4, 0));
    }

    #[test]
    fn section_local_and_entry_bit_pack() {
        // local：((x&15)<<8)|((z&15)<<4)|(y&15)，与 block pos 的 26/26/12 完全不同。
        assert_eq!(pack_section_local(369, 72, 381), ((1 << 8) | (13 << 4) | 8));
        assert_eq!(pack_section_local(369, 72, 381), 472);
        assert_eq!(pack_section_local(-1, -64, -1), ((15 << 8) | (15 << 4) | 0));
        // 条目位拼：(state<<12)|local（Pumpkin 写路径同口径）。
        assert_eq!(pack_section_entry(9, 369, 72, 381), (9u64 << 12) | 472);
        assert_eq!(pack_section_entry(140, 369, 72, 381), 573912);
        // unpack 还原 local 分量与 state（Pumpkin 读路径同口径）。
        assert_eq!(unpack_section_entry((140u64 << 12) | 472), (1, 13, 8, 140));
        assert_eq!(unpack_section_entry(0), (0, 0, 0, 0));
        assert_eq!(unpack_section_entry(0xFFFFF000), (0, 0, 0, 0xFFFF));
    }

    #[test]
    fn section_blocks_update_body_byte_exact() {
        // section (23,4,23) + 1 条目 (369,72,381,state=140)：
        // i64 BE(23<<42|23<<20|4) + VarInt count(1) + VarLong((140<<12)|472)。
        // 573912 = 0x8C1D8 → VarLong bytes [0xD8, 0x83, 0x23]（手算，见注释）。
        let v = SectionBlocksUpdate {
            section: (23, 4, 23),
            entries: vec![SectionBlockEntry { x: 369, y: 72, z: 381, block_id: 140 }],
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let mut want = Vec::new();
        want.extend_from_slice(&(((23i64) << 42) | ((23i64) << 20) | 4).to_be_bytes());
        want.push(0x01);
        want.extend_from_slice(&[0xD8, 0x83, 0x23]);
        assert_eq!(body, want, "0x56 body must be byte-exact");
        // 解回：包头 section (23,4,23)，条目坐标还原全局。
        let (got, used) = SectionBlocksUpdate::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got.section, (23, 4, 23));
        assert_eq!(
            got.entries,
            vec![SectionBlockEntry { x: 369, y: 72, z: 381, block_id: 140 }]
        );
        // 26.3 无 suppress_light_updates 字段：包体在 count 后直接跟条目，
        // 多 1 字节 bool 会错位（此处第 9 字节就是 count=1，不是 bool）。
        assert_eq!(body[8], 0x01);
    }

    #[test]
    fn section_blocks_update_empty_truncation_and_count_reject() {
        // count=0 按 Pumpkin 空构造口径接受（new(&[]) 读回空数组，单测锁定）。
        let v = SectionBlocksUpdate { section: (0, -4, 0), entries: Vec::new() };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body.len(), 8 + 1, "empty 0x56 is section i64 + count 0");
        assert_eq!(body[8], 0x00);
        let (got, used) = SectionBlocksUpdate::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got.section, (0, -4, 0));
        assert!(got.entries.is_empty());
        // 截断：空输入/半个 section/只有 section/count 缺条目/条目 VarLong 截断。
        assert!(SectionBlocksUpdate::decode_body(&[]).is_err());
        assert!(SectionBlocksUpdate::decode_body(&body[..7]).is_err());
        let mut one = Vec::new();
        SectionBlocksUpdate {
            section: (0, 0, 0),
            entries: vec![SectionBlockEntry { x: 1, y: 2, z: 3, block_id: 140 }],
        }
        .encode_body(&mut one);
        assert!(SectionBlocksUpdate::decode_body(&one[..one.len() - 1]).is_err(), "cut VarLong must fail");
        assert!(SectionBlocksUpdate::decode_body(&one[..9]).is_err(), "missing entry must fail");
        // count 非法：负数（0xFF..）与 >4096（单 section 至多 4096 格）都拒绝。
        let mut neg = pack_section_pos(0, 0, 0).to_be_bytes().to_vec();
        crate::write_varint(-1, &mut neg);
        assert!(SectionBlocksUpdate::decode_body(&neg).is_err(), "negative count must fail");
        let mut over = pack_section_pos(0, 0, 0).to_be_bytes().to_vec();
        crate::write_varint(4097, &mut over);
        assert!(SectionBlocksUpdate::decode_body(&over).is_err(), "count>4096 must fail");
    }

    #[test]
    fn section_blocks_update_roundtrip_and_framed_packet() {
        // 多条目往返（含负坐标 section；state 取 oak log 140 / leaves 294 / air 0）。
        let entries = vec![
            SectionBlockEntry { x: -1, y: -64, z: -1, block_id: 140 },
            SectionBlockEntry { x: -16, y: -49, z: -16, block_id: 294 },
            SectionBlockEntry { x: -2, y: -64, z: -3, block_id: 0 },
        ];
        let v = SectionBlocksUpdate { section: (-1, -4, -1), entries: entries.clone() };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = SectionBlocksUpdate::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got.section, (-1, -4, -1));
        assert_eq!(got.entries, entries);
        // 组帧：包号 0x56，length 前缀后可解回同一包体。
        let mut pkt = Vec::new();
        encode_section_blocks_update_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_SECTION_BLOCKS_UPDATE_S2C_ID);
        assert_eq!(id, 0x56);
        assert_eq!(SectionBlocksUpdate::decode_body(&pkt[n + m..]).unwrap().0, v);
    }

    #[test]
    fn dig_status_matches_jar_enum_order() {
        // 26.3 jar `ServerboundPlayerActionPacket$Action` 声明顺序：
        // START=0, CHANGE_DESTROY_DIRECTION=1, ABORT=2, STOP=3（`readEnum` 按 ordinal 编解码）。
        assert_eq!(PLAY_BLOCK_DESTRUCTION_S2C_ID, 5);
        assert_eq!(mc_registry::packet_id_in("clientbound.play", "block_destruction"), Some(5));
        let p = BlockDestruction { entity_id: 1_000_000_000, x: 369, y: 72, z: 381, stage: 7 };
        let mut body = Vec::new();
        p.encode_body(&mut body);
        assert_eq!(body.len(), 5 + 8 + 1, "VarInt entity id + packed i64 pos + u8 stage");
        assert_eq!(BlockDestruction::decode_body(&body).unwrap().0, p);
        let cancel = BlockDestruction { stage: DESTROY_STAGE_CANCEL, ..p };
        let mut body = Vec::new();
        cancel.encode_body(&mut body);
        assert_eq!(BlockDestruction::decode_body(&body).unwrap().0.stage, 255);
        assert_eq!(PLAYER_ACTION_START_DIG, 0);
        assert_eq!(PLAYER_ACTION_CHANGE_DIRECTION, 1);
        assert_eq!(PLAYER_ACTION_CANCEL_DIG, 2);
        assert_eq!(PLAYER_ACTION_FINISH_DIG, 3);
        // Q 扔物同包：DROP_ALL_ITEMS=4（Ctrl+Q 整组）、DROP_ITEM=5（Q 单个），见 P19。
        assert_eq!(PLAYER_ACTION_DROP_ALL_ITEMS, 4);
        assert_eq!(PLAYER_ACTION_DROP_ITEM, 5);
        // P117：RELEASE_USE_ITEM=6（Pumpkin 26.3 移位映射 + vanilla 枚举序双源，见常量注）。
        assert_eq!(PLAYER_ACTION_RELEASE_USE_ITEM, 6);
    }

    #[test]
    fn destroy_stage_progress_map_pins_0_to_9() {
        // P84 映射表：fraction×10 下取整；起点 0.0→0（生产落点 START 用此值），
        // 终点 1.0→9；Pumpkin 真源 0..=9 进度 / -1（即 u8 255）清除。
        assert_eq!(PLAY_BLOCK_DESTRUCTION_S2C_ID, 5);
        assert_eq!(DESTROY_STAGE_MAX, 9);
        assert_eq!(DESTROY_STAGE_CANCEL, 255);
        let table: [(f32, u8); 11] = [
            (0.0, 0),
            (0.05, 0),
            (0.1, 1),
            (0.2, 2),
            (0.3, 3),
            (0.4, 4),
            (0.5, 5),
            (0.6, 6),
            (0.7, 7),
            (0.8, 8),
            (0.9, 9),
        ];
        for (progress, want) in table {
            assert_eq!(destroy_stage_for_progress(progress), want, "progress={progress}");
        }
        assert_eq!(destroy_stage_for_progress(0.99), 9);
        assert_eq!(destroy_stage_for_progress(1.0), 9);
        // 越界钳制 + 非有限按 0（只做展示，永不断线）。
        assert_eq!(destroy_stage_for_progress(-1.0), 0);
        assert_eq!(destroy_stage_for_progress(0.0), 0);
        assert_eq!(destroy_stage_for_progress(2.0), 9);
        assert_eq!(destroy_stage_for_progress(f32::NAN), 0);
        assert_eq!(destroy_stage_for_progress(f32::INFINITY), 0);
        assert_eq!(destroy_stage_for_progress(f32::NEG_INFINITY), 0);
        // framed 打包：包号 0x05，包体解回一致。
        let v = BlockDestruction { entity_id: 1_000_000_007, x: 369, y: 72, z: 381, stage: 0 };
        let mut pkt = Vec::new();
        encode_block_destruction_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_BLOCK_DESTRUCTION_S2C_ID);
        assert_eq!(id, 0x05);
        assert_eq!(BlockDestruction::decode_body(&pkt[n + m..]).unwrap().0, v);
    }
}
