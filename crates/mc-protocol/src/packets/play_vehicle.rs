//! play_vehicle: P107 载具同步包（只兼容 26.3/777）。
//!
//! 双源依据（三源交叉：Pumpkin 26.3 实现 + wiki 26.3 §Play 包表 + 本地
//! `data/777/packets.json` 生成表；无双源不碰）：
//! - 包 ID 全部走 `super::packet_id()` 编译期查表（表由 packets.json 生成）：
//!   S2C `set_passengers`=109(0x6D)、S2C `move_vehicle`=58(0x3A)、
//!   C2S `move_vehicle`=34(0x22)、C2S `paddle_boat`=35(0x23)；wiki 26.3
//!   §Play 包表四个 ID 逐一相同。
//! - S2C Set Passengers：Entity ID VarInt + Passengers Prefixed Array of VarInt。
//!   wiki 26.3 §Set Passengers；Pumpkin `CSetPassengers { entity_id: i32,
//!   passengers: Vec<i32> }`；ghast-protocol v26_3 `SetPassengers` 同形。
//! - S2C Move Vehicle：X/Y/Z Double + Yaw Float + Pitch Float（**无速度字段、
//!   无 entity id**，只作用于玩家当前骑乘的载具）。wiki 26.3 §Move Vehicle
//!   (clientbound)；Pumpkin `CMoveVehicle { x,y,z: f64, yaw,pitch: f32 }`；
//!   ghast-protocol v26_3 `VehicleMove`、MC 1.21.8 `ClientboundMoveVehiclePacket`
//!   (Vec3 + 2×float) 同形。
//! - C2S Move Vehicle：X/Y/Z Double + Yaw Float + Pitch Float + On Ground Boolean。
//!   wiki 26.3 §Move Vehicle (serverbound)；Pumpkin `SMoveVehicle
//!   { x,y,z,yaw,pitch,on_ground }`。
//! - C2S Paddle Boat：Left paddle Boolean + Right paddle Boolean。
//!   wiki 26.3 §Paddle Boat；Pumpkin `SPaddleBoat { left_paddle, right_paddle }`。
//!
//! 严格解码：截断、负数/超长数组、未知尾随字段一律整包拒绝（返回
//! `ProtocolError`），调用方只 log 忽略，**不断线**。本阶段 C2S 两包只做
//! codec 验证与安全忽略；载具坐标由玩家移动包驱动（见 net::vehicle_sync）。

use crate::packets::codec::{
    encode_packet, read_bool, read_f32_be, read_f64_be, write_bool, write_f32_be, write_f64_be,
};
use crate::{read_varint, write_varint, ProtocolError};

/// S2C Set Passengers（clientbound.play `set_passengers`，生成表真值 0x6D）。
pub const PLAY_SET_PASSENGERS_S2C_ID: i32 = super::packet_id("clientbound.play", "set_passengers");
/// S2C Move Vehicle（clientbound.play `move_vehicle`，生成表真值 0x3A）。
pub const PLAY_MOVE_VEHICLE_S2C_ID: i32 = super::packet_id("clientbound.play", "move_vehicle");
/// C2S Move Vehicle（serverbound.play `move_vehicle`，生成表真值 0x22）。
pub const PLAY_MOVE_VEHICLE_C2S_ID: i32 = super::packet_id("serverbound.play", "move_vehicle");
/// C2S Paddle Boat（serverbound.play `paddle_boat`，生成表真值 0x23）。
pub const PLAY_PADDLE_BOAT_C2S_ID: i32 = super::packet_id("serverbound.play", "paddle_boat");

/// 乘客数组上限（MVP 单乘客；设宽松上界防越界分配，不猜其它字段）。
pub const MAX_PASSENGERS: usize = 64;

// ---------------------------------------------------------------------------
// S2C Set Passengers（0x6D）：vehicle VarInt + VarInt 数组（count VarInt）。
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct SetPassengers {
    /// 载具 entity id。
    pub entity_id: i32,
    /// 完整乘客列表（空数组 = 下船清空）。
    pub passengers: Vec<i32>,
}

impl SetPassengers {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        write_varint(self.passengers.len() as i32, out);
        for id in &self.passengers {
            write_varint(*id, out);
        }
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (entity_id, mut off) = read_varint(buf)?;
        let (count, n) = read_varint(&buf[off..])?;
        off += n;
        if count < 0 || count as usize > MAX_PASSENGERS {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut passengers = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let (id, n) = read_varint(&buf[off..])?;
            off += n;
            passengers.push(id);
        }
        // 未知尾随字段整包拒绝，不按猜测继续解析。
        if off != buf.len() {
            return Err(ProtocolError::UnexpectedEof);
        }
        Ok((Self { entity_id, passengers }, off))
    }
}

pub fn encode_set_passengers_packet(v: &SetPassengers, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_SET_PASSENGERS_S2C_ID, &body, out);
}

// ---------------------------------------------------------------------------
// S2C Move Vehicle（0x3A）：3×Double + Yaw Float + Pitch Float。
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoveVehicle {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
}

impl MoveVehicle {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_f64_be(self.x, out);
        write_f64_be(self.y, out);
        write_f64_be(self.z, out);
        write_f32_be(self.yaw, out);
        write_f32_be(self.pitch, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (x, mut off) = read_f64_be(buf)?;
        let (y, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (z, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (yaw, n) = read_f32_be(&buf[off..])?;
        off += n;
        let (pitch, n) = read_f32_be(&buf[off..])?;
        off += n;
        if off != buf.len() {
            return Err(ProtocolError::UnexpectedEof);
        }
        Ok((Self { x, y, z, yaw, pitch }, off))
    }
}

pub fn encode_move_vehicle_packet(v: &MoveVehicle, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_MOVE_VEHICLE_S2C_ID, &body, out);
}

// ---------------------------------------------------------------------------
// C2S Move Vehicle（0x22）：3×Double + Yaw/Pitch Float + On Ground Boolean。
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoveVehicleC2s {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
}

impl MoveVehicleC2s {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_f64_be(self.x, out);
        write_f64_be(self.y, out);
        write_f64_be(self.z, out);
        write_f32_be(self.yaw, out);
        write_f32_be(self.pitch, out);
        write_bool(self.on_ground, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (x, mut off) = read_f64_be(buf)?;
        let (y, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (z, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (yaw, n) = read_f32_be(&buf[off..])?;
        off += n;
        let (pitch, n) = read_f32_be(&buf[off..])?;
        off += n;
        let (on_ground, n) = read_bool(&buf[off..])?;
        off += n;
        if off != buf.len() {
            return Err(ProtocolError::UnexpectedEof);
        }
        Ok((Self { x, y, z, yaw, pitch, on_ground }, off))
    }
}

// ---------------------------------------------------------------------------
// C2S Paddle Boat（0x23）：2×Boolean。
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaddleBoatC2s {
    pub left_paddle: bool,
    pub right_paddle: bool,
}

impl PaddleBoatC2s {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_bool(self.left_paddle, out);
        write_bool(self.right_paddle, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (left_paddle, mut off) = read_bool(buf)?;
        let (right_paddle, n) = read_bool(&buf[off..])?;
        off += n;
        if off != buf.len() {
            return Err(ProtocolError::UnexpectedEof);
        }
        Ok((Self { left_paddle, right_paddle }, off))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_ids_match_generated_table_and_wiki_777() {
        assert_eq!(PLAY_SET_PASSENGERS_S2C_ID, 0x6D);
        assert_eq!(PLAY_MOVE_VEHICLE_S2C_ID, 0x3A);
        assert_eq!(PLAY_MOVE_VEHICLE_C2S_ID, 0x22);
        assert_eq!(PLAY_PADDLE_BOAT_C2S_ID, 0x23);
        assert_eq!(
            mc_registry::packet_id_in("clientbound.play", "set_passengers"),
            Some(0x6D)
        );
        assert_eq!(
            mc_registry::packet_id_in("clientbound.play", "move_vehicle"),
            Some(0x3A)
        );
        assert_eq!(
            mc_registry::packet_id_in("serverbound.play", "move_vehicle"),
            Some(0x22)
        );
        assert_eq!(
            mc_registry::packet_id_in("serverbound.play", "paddle_boat"),
            Some(0x23)
        );
    }

    #[test]
    fn set_passengers_roundtrip_including_empty() {
        for v in [
            SetPassengers { entity_id: 1000, passengers: vec![] },
            SetPassengers { entity_id: 1001, passengers: vec![1] },
            SetPassengers { entity_id: 1002, passengers: vec![1, 7, 1000] },
        ] {
            let mut body = Vec::new();
            v.encode_body(&mut body);
            let (back, used) = SetPassengers::decode_body(&body).unwrap();
            assert_eq!(used, body.len());
            assert_eq!(back, v);
        }
        // 空数组首字节 = entity VarInt 1000 + count 0。
        let mut body = Vec::new();
        SetPassengers { entity_id: 1000, passengers: vec![] }.encode_body(&mut body);
        assert_eq!(body, vec![0xE8, 0x07, 0x00]);
    }

    #[test]
    fn move_vehicle_layout_is_three_doubles_two_floats() {
        let v = MoveVehicle { x: 1.5, y: 65.0, z: -2.25, yaw: 90.0, pitch: 0.0 };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body.len(), 3 * 8 + 2 * 4, "no velocity / entity id field");
        let (back, used) = MoveVehicle::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(back, v);
        let mut pkt = Vec::new();
        encode_move_vehicle_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, _) = crate::packets::codec::decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, 0x3A, "packet id after frame length");
    }

    #[test]
    fn c2s_move_vehicle_and_paddle_boat_layouts_roundtrip() {
        let v = MoveVehicleC2s {
            x: 1.0,
            y: 2.0,
            z: 3.0,
            yaw: 45.0,
            pitch: -10.0,
            on_ground: true,
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body.len(), 3 * 8 + 2 * 4 + 1);
        assert_eq!(MoveVehicleC2s::decode_body(&body).unwrap().0, v);

        let p = PaddleBoatC2s { left_paddle: true, right_paddle: false };
        let mut body = Vec::new();
        p.encode_body(&mut body);
        assert_eq!(body, vec![1, 0]);
        assert_eq!(PaddleBoatC2s::decode_body(&body).unwrap().0, p);
    }

    #[test]
    fn malformed_or_unknown_fields_are_rejected_not_guessed() {
        // 截断。
        assert!(SetPassengers::decode_body(&[0xE8, 0x07]).is_err());
        assert!(MoveVehicle::decode_body(&[0; 20]).is_err());
        assert!(MoveVehicleC2s::decode_body(&[0; 28]).is_err());
        assert!(PaddleBoatC2s::decode_body(&[1]).is_err());
        // 未知尾随字段整包拒绝。
        let mut body = Vec::new();
        PaddleBoatC2s { left_paddle: false, right_paddle: false }.encode_body(&mut body);
        body.push(0x7F);
        assert!(PaddleBoatC2s::decode_body(&body).is_err());
        body.clear();
        SetPassengers { entity_id: 1000, passengers: vec![1] }.encode_body(&mut body);
        body.push(0x7F);
        assert!(SetPassengers::decode_body(&body).is_err());
        // 负数/超长 count 拒绝（不按猜测分配）。
        let mut bad = Vec::new();
        crate::write_varint(1000, &mut bad);
        crate::write_varint(-1, &mut bad);
        assert!(SetPassengers::decode_body(&bad).is_err());
        let mut bad = Vec::new();
        crate::write_varint(1000, &mut bad);
        crate::write_varint((MAX_PASSENGERS + 1) as i32, &mut bad);
        assert!(SetPassengers::decode_body(&bad).is_err());
    }
}
