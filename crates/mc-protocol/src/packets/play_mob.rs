//! play_mob: P102 生物实体同步包 + C2S 攻击/交互，只兼容 26.3/777。
//!
//! 双源依据（本任务硬要求，无双源不碰）：
//! - 包 ID 全部由 `data/777` 生成表编译期派生（attack=1、interact=26、
//!   add_entity=1、set_entity_data=0x65、remove_entities=0x4E、
//!   entity_position_sync=0x23 均与 wiki 777 表一致，见 `docs/packet-map-777.md`
//!   §7 与生成表断言测试）。
//! - C2S `attack`（wiki §Attack：仅 Entity ID VarInt；Pumpkin
//!   `SAttack { entity_id: VarInt }` 同形）。
//! - C2S `interact`（wiki §Interact 777 字段表：Entity ID VarInt + Hand
//!   VarInt Enum + Target offset LpVec3 + Sneak Boolean；Pumpkin 26.1+
//!   `SInteract` 分支同序同类型、无额外 type 枚举字段）。
//!   注：wiki 表格 Hand 行备注仍写旧 “Only if Type…” 字样，但字段表本身
//!   已无 Type 行，与 Pumpkin 26.1+ 实现一致，按字段表实现。
//! - S2C `add_entity` 复用已验证的物品/玩家同款包体（type 由实体决定，
//!   猪/牛/羊/鸡 type id 查 registry ENTITIES 生成表，见 `entity_id`）。
//! - S2C `set_entity_data` 生物字段（wiki Entity metadata 26.3 + Pumpkin
//!   tracked_data 双源）：index 0 Byte(0) flags、index 2 Optional Text
//!   Component(6) custom name、index 3 Boolean(8) name visible、
//!   index 5 Boolean(8) no-gravity（注意是独立布尔字段，非 flags 位）、
//!   index 9 Float(3) health（LivingEntity）、index 16 Boolean(8) baby
//!   （AgeableMob，本阶段四种动物均属 Animal→AgeableMob 链）。
//!   类型特定变体/声音字段（猪 18/19/20 等）取默认值不发。
//! - P123 区域效果云 metadata（四源一致才发包，见 `AreaEffectCloudEntityData`）：
//!   index 8 Float(3) Radius（默认 3.0）、index 9 Boolean(8) Waiting（默认 false）、
//!   index 10 Particle(16)（26.3 默认 `ENTITY_EFFECT` 色 -1）。本服只发 8/9，
//!   省略 10 用客户端 `defineSynchedData` 默认粒子（药水色无双源色表，不猜）。
//! - P132 苦力怕 metadata（双源一致才发包，见 `CreeperEntityData`）：
//!   index 16 VarInt(1) swell_dir（默认 -1；点火中 1——不是 0..1 进度，
//!   客户端本地按 ±1/tick 累加膨胀量）、index 17 Boolean(8) powered（默认
//!   false，本服无充电苦力怕机制、不发）、index 18 Boolean(8) ignited
//!   （默认 false；仅手动火石点火为真，邻近点火不置位）。
//!
//! 本阶段不发 HurtAnimation/DamageEvent（归 p109），攻击只走本文件解析。

use crate::packets::codec::{
    encode_packet, read_bool, read_f32_be, read_f64_be, write_bool, write_f32_be, write_f64_be,
};
use crate::{read_varint, write_varint, ProtocolError};

/// C2S Attack（serverbound.play `attack`，生成表真值 1）。
pub const PLAY_ATTACK_C2S_ID: i32 = super::packet_id("serverbound.play", "attack");
/// C2S Interact（serverbound.play `interact`，生成表真值 26）。
pub const PLAY_INTERACT_C2S_ID: i32 = super::packet_id("serverbound.play", "interact");

// ---------------------------------------------------------------------------
// Spawn Entity（add_entity 0x01）：与物品/经验球/玩家同款包体，仅 type 不同。
// ---------------------------------------------------------------------------

/// 通用生物生成（type 为 registry ENTITIES id，如猪 101）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpawnMobEntity {
    pub entity_id: i32,
    pub uuid: u128,
    pub entity_type_id: i32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub vel: super::play_entity::LpVec3,
    pub pitch: u8,
    pub yaw: u8,
    pub head_yaw: u8,
}

impl SpawnMobEntity {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        out.extend_from_slice(&self.uuid.to_be_bytes());
        write_varint(self.entity_type_id, out);
        write_f64_be(self.x, out);
        write_f64_be(self.y, out);
        write_f64_be(self.z, out);
        self.vel.encode_body(out);
        out.push(self.pitch);
        out.push(self.yaw);
        out.push(self.head_yaw);
        write_varint(0, out); // Object data：四种被动生物均为 0
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (entity_id, n) = read_varint(&buf[off..])?;
        off += n;
        if buf.len() < off + 16 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let uuid = u128::from_be_bytes(buf[off..off + 16].try_into().unwrap());
        off += 16;
        let (entity_type_id, n) = read_varint(&buf[off..])?;
        off += n;
        let (x, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (y, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (z, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (vel, n) = super::play_entity::LpVec3::decode_body(&buf[off..])?;
        off += n;
        if buf.len() < off + 3 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (pitch, yaw, head_yaw) = (buf[off], buf[off + 1], buf[off + 2]);
        off += 3;
        let (data, n) = read_varint(&buf[off..])?;
        off += n;
        if data != 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        Ok((
            Self {
                entity_id,
                uuid,
                entity_type_id,
                x,
                y,
                z,
                vel,
                pitch,
                yaw,
                head_yaw,
            },
            off,
        ))
    }
}

pub fn encode_spawn_mob_packet(v: &SpawnMobEntity, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(super::play_entity::PLAY_SPAWN_ENTITY_S2C_ID, &body, out);
}

// ---------------------------------------------------------------------------
// Set Entity Data（0x65）：生物元数据（见文件头双源字段表）。
// ---------------------------------------------------------------------------

/// 元数据 type id（wiki Entity metadata 类型表 26.3 真值）。
pub const META_TYPE_BYTE: i32 = 0;
/// P132：VarInt 元数据 type id（wiki 类型表 VarInt(1)；Pumpkin
/// `generated/meta_data_type.rs` INT=1 双源）。苦力怕 swell_dir 用此类型。
pub const META_TYPE_VARINT: i32 = 1;
pub const META_TYPE_FLOAT: i32 = 3;
pub const META_TYPE_OPTIONAL_COMPONENT: i32 = 6;
pub const META_TYPE_BOOLEAN: i32 = 8;
/// P123：Particle 元数据 type id（26.3 注册序第 16 位；Pumpkin
/// `meta_data_type.rs` PARTICLE=16 + wiki 类型表 Particle(16) 双源）。
/// 本服区域效果云不发 index 10（见 `AreaEffectCloudEntityData`），此常量
/// 只作双源对照与防误用旧版 17 的锚点。
pub const META_TYPE_PARTICLE: i32 = 16;

/// P123：区域效果云（`minecraft:area_effect_cloud`，实体 type id=3 查
/// `data/777/entities.json` 生成表 + Pumpkin `entity_type.rs` AREA_EFFECT_CLOUD
/// id=3 双源）元数据索引（四源一致：Pumpkin `tracked_data::area_effect_cloud`
/// DATA_RADIUS id8/FLOAT · DATA_WAITING id9/BOOLEAN · DATA_PARTICLE id10/PARTICLE；
/// wiki Entity Metadata 同表；26.3 反编译 `AreaEffectCloud.defineSynchedData`
/// 依次定义 RADIUS(3.0F)/WAITING(false)/PARTICLE 且基类 Entity 占 0..=7；
/// Azalea 生成 `metadata.rs` 8 Radius f32 默认 3.0 / 9 Waiting / 10 Particle）。
pub const AREA_CLOUD_RADIUS_INDEX: u8 = 8;
/// Waiting 字段索引（等候期 true 时客户端只显示单点小粒子、服务端不施效）。
pub const AREA_CLOUD_WAITING_INDEX: u8 = 9;
/// Particle 字段索引（本服不发，见模块头）。
pub const AREA_CLOUD_PARTICLE_INDEX: u8 = 10;

/// P132：苦力怕（`minecraft:creeper`，实体 type id=32 查 `data/777/entities.json`
/// 生成表）元数据索引（双源一致见 `CreeperEntityData`）：16 swell_dir、
/// 17 powered、18 ignited。
pub const CREEPER_SWELL_DIR_INDEX: u8 = 16;
/// Charged/power 字段索引（本服无充电机制不发；索引/类型/默认值已由
/// 同一双源表顺带确认，见 `CreeperEntityData` 注，省略即客户端默认 false）。
pub const CREEPER_POWERED_INDEX: u8 = 17;
/// 手动点火字段索引（火石点燃为真；邻近点火保持 false，见结构体注）。
pub const CREEPER_IGNITED_INDEX: u8 = 18;

fn encode_component(text: &str, out: &mut Vec<u8>) {
    // 纯文本 Text Component：无名 StringTag（与 SystemChat/OpenScreen 同写器）。
    out.push(crate::packets::nbt::TAG_STRING);
    crate::packets::nbt::NbtTag::String(text.to_string()).write_payload(out);
}

fn decode_component(buf: &[u8]) -> Result<(String, usize), ProtocolError> {
    if buf.first() != Some(&crate::packets::nbt::TAG_STRING) {
        return Err(ProtocolError::UnexpectedEof);
    }
    match crate::packets::nbt::read_nbt_payload(crate::packets::nbt::TAG_STRING, &buf[1..]) {
        Ok((crate::packets::nbt::NbtTag::String(text), n)) => Ok((text, 1 + n)),
        _ => Err(ProtocolError::UnexpectedEof),
    }
}

/// 生物元数据：flags(0) / custom name(2,3) / no-gravity(5) / health(9) / baby(16)。
#[derive(Debug, Clone, PartialEq)]
pub struct MobEntityData {
    pub entity_id: i32,
    /// Entity index 0 flags 位掩码（bit0 on-fire 等；本阶段恒 0 或调用方给定位）。
    pub flags: u8,
    pub custom_name: Option<String>,
    pub no_gravity: bool,
    pub health: f32,
    pub baby: bool,
}

impl MobEntityData {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        // index 0：Byte flags
        out.push(0);
        write_varint(META_TYPE_BYTE, out);
        out.push(self.flags);
        // index 2：Optional Text Component（bool 在位 + 组件），index 3：可见性
        out.push(2);
        write_varint(META_TYPE_OPTIONAL_COMPONENT, out);
        match &self.custom_name {
            Some(name) => {
                write_bool(true, out);
                encode_component(name, out);
            }
            None => write_bool(false, out),
        }
        out.push(3);
        write_varint(META_TYPE_BOOLEAN, out);
        write_bool(self.custom_name.is_some(), out);
        // index 5：Boolean no-gravity（独立字段，不是 flags 位）
        out.push(5);
        write_varint(META_TYPE_BOOLEAN, out);
        write_bool(self.no_gravity, out);
        // index 9：Float health（LivingEntity）
        out.push(9);
        write_varint(META_TYPE_FLOAT, out);
        write_f32_be(self.health, out);
        // index 16：Boolean baby（AgeableMob）
        out.push(16);
        write_varint(META_TYPE_BOOLEAN, out);
        write_bool(self.baby, out);
        out.push(0xFF);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (entity_id, n) = read_varint(&buf[off..])?;
        off += n;
        let mut flags = 0u8;
        let mut custom_name = None;
        let mut name_visible = false;
        let mut no_gravity = false;
        let mut health = 0.0f32;
        let mut baby = false;
        loop {
            if buf.len() <= off {
                return Err(ProtocolError::UnexpectedEof);
            }
            let index = buf[off];
            off += 1;
            if index == 0xFF {
                break;
            }
            let (typ, n) = read_varint(&buf[off..])?;
            off += n;
            match index {
                0 if typ == META_TYPE_BYTE => {
                    if buf.len() <= off {
                        return Err(ProtocolError::UnexpectedEof);
                    }
                    flags = buf[off];
                    off += 1;
                }
                2 if typ == META_TYPE_OPTIONAL_COMPONENT => {
                    let (present, n) = read_bool(&buf[off..])?;
                    off += n;
                    if present {
                        let (text, n) = decode_component(&buf[off..])?;
                        off += n;
                        custom_name = Some(text);
                    }
                }
                3 if typ == META_TYPE_BOOLEAN => {
                    let (v, n) = read_bool(&buf[off..])?;
                    off += n;
                    name_visible = v;
                }
                5 if typ == META_TYPE_BOOLEAN => {
                    let (v, n) = read_bool(&buf[off..])?;
                    off += n;
                    no_gravity = v;
                }
                9 if typ == META_TYPE_FLOAT => {
                    let (v, n) = read_f32_be(&buf[off..])?;
                    off += n;
                    health = v;
                }
                16 if typ == META_TYPE_BOOLEAN => {
                    let (v, n) = read_bool(&buf[off..])?;
                    off += n;
                    baby = v;
                }
                _ => return Err(ProtocolError::UnexpectedEof),
            }
        }
        let _ = name_visible;
        Ok((
            Self {
                entity_id,
                flags,
                custom_name,
                no_gravity,
                health,
                baby,
            },
            off,
        ))
    }
}

/// P123：区域效果云元数据（S2C `set_entity_data` 0x65）。
///
/// 双源对照（26.3 线上线索，索引/类型/默认逐项一致后才发包）：
/// | index | 类型(type id) | 含义 | 客户端默认 |
/// |---|---|---|---|
/// | 8 | Float(3) | 半径 Radius | 3.0 |
/// | 9 | Boolean(8) | Waiting（等候期单点粒子） | false |
/// | 10 | Particle(16) | 粒子（`ENTITY_EFFECT`，色随药水） | 色 -1 |
///
/// 来源：① Pumpkin master `generated/tracked_data.rs::area_effect_cloud`
/// （8/FLOAT、9/BOOLEAN、10/PARTICLE）+ `generated/meta_data_type.rs`
/// （FLOAT=3、BOOLEAN=8、PARTICLE=16）；② wiki Entity Metadata（现行表
/// 同布局：8 Float 默认 3.0、9 Boolean、10 Particle(16)）；③ 26.3 反编译
/// `AreaEffectCloud.defineSynchedData`（RADIUS=3.0F、WAITING=false、
/// PARTICLE=`ENTITY_EFFECT` 色 -1）+ `EntityDataSerializers` 注册序
/// （FLOAT 第 3 位、BOOLEAN 第 8 位、PARTICLE 第 16 位）；④ Azalea 生成
/// `metadata.rs`（8 Radius 默认 3.0、9 Waiting、10 Particle）。
/// 持续时长/药水内容不是同步元数据（26.3 服务端字段 `duration`/
/// `potionContents` 只在服务端，客户端只看半径/等待/粒子），故无此类索引。
/// 本服省略 index 10：协议不要求发全字段，省略即客户端默认粒子
/// （`ENTITY_EFFECT` 白色向）；按 holder 猜药水色无双源色表，不做（残留）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AreaEffectCloudEntityData {
    pub entity_id: i32,
    /// index 8 Float：当前半径（格，客户端按 2×Radius 定包围盒/粒子分布）。
    pub radius: f32,
    /// index 9 Boolean：等候期标记（true 时客户端只在中心出少量粒子）。
    pub waiting: bool,
}

impl AreaEffectCloudEntityData {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        // index 8：Float 半径
        out.push(AREA_CLOUD_RADIUS_INDEX);
        write_varint(META_TYPE_FLOAT, out);
        write_f32_be(self.radius, out);
        // index 9：Boolean 等候期
        out.push(AREA_CLOUD_WAITING_INDEX);
        write_varint(META_TYPE_BOOLEAN, out);
        write_bool(self.waiting, out);
        out.push(0xFF);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (entity_id, n) = read_varint(&buf[off..])?;
        off += n;
        let mut radius = 3.0f32;
        let mut waiting = false;
        loop {
            if buf.len() <= off {
                return Err(ProtocolError::UnexpectedEof);
            }
            let index = buf[off];
            off += 1;
            if index == 0xFF {
                break;
            }
            let (typ, n) = read_varint(&buf[off..])?;
            off += n;
            match index {
                8 if typ == META_TYPE_FLOAT => {
                    let (v, n) = read_f32_be(&buf[off..])?;
                    off += n;
                    radius = v;
                }
                9 if typ == META_TYPE_BOOLEAN => {
                    let (v, n) = read_bool(&buf[off..])?;
                    off += n;
                    waiting = v;
                }
                _ => return Err(ProtocolError::UnexpectedEof),
            }
        }
        Ok((
            Self {
                entity_id,
                radius,
                waiting,
            },
            off,
        ))
    }
}

/// P132：苦力怕元数据（S2C `set_entity_data` 0x65）。
///
/// 双源对照（26.3 线上线索，索引/类型/默认逐项一致后才发包）：
/// | index | 类型(type id) | 含义 | 客户端默认 |
/// |---|---|---|---|
/// | 16 | VarInt(1) | `DATA_SWELL_DIR`/`FUSE_SPEED`：-1 未点火、1 点火中 | -1 |
/// | 17 | Boolean(8) | `DATA_IS_POWERED`/`CHARGED`：充电苦力怕 | false |
/// | 18 | Boolean(8) | `DATA_IS_IGNITED`/`IGNITED`：手动（火石）点火 | false |
///
/// 来源：① Pumpkin master `generated/tracked_data.rs::creeper`
/// （16/INT、17/BOOLEAN、18/BOOLEAN）+ `generated/meta_data_type.rs`
/// （INT=1、BOOLEAN=8）；② wiki Entity Metadata（现行表同布局：
/// 16 VarInt(1) State -1/1 默认 -1、17 Boolean Is charged 默认 false、
/// 18 Boolean Is ignited 默认 false）；③ 26.3 反编译类 `Creeper`
/// （`DATA_SWELL_DIR<Integer>`/`DATA_IS_POWERED<Boolean>`/
/// `DATA_IS_IGNITED<Boolean>` 依次定义 + `DEFAULT_MAX_SWELL=30`/
/// `DEFAULT_IGNITED=false`/`DEFAULT_POWERED=false` 常量与基类占
/// 0..=15 一致）；④ Azalea 26.3（`0.16.0+mc26.3`）生成
/// `metadata.rs`（父类 0..=15 后 16 SwellDir i32 默认 -1、17 IsPowered
/// 默认 false、18 IsIgnited 默认 false）。
///
/// 取值口径纠正（P120 代偿时的误解，本轮实测四源后更正）：index 16
/// 不是 0..1 进度、也不是剩余 tick——它是膨胀方向 `swell_dir`，只取
/// -1/1；服务端 swell 本地计数与闪烁由客户端收到方向后逐 tick
/// 累加（`swell += swell_dir`，钳 0..maxSwell=30）自行呈现，本服
/// 只在方向翻转（点火/泄压）时发一次差分。index 18 `ignited` 只在
/// 火石手动点火时为真（Pumpkin `mob_interact` 火石分支置位、
/// `mob_tick` 见 ignited 强制 fuse_speed=1），玩家靠近的邻近点火
/// 只改 swell_dir——若随邻近点火置 ignited，客户端会把泄压后的
/// -1 重新顶回 1。本服未实现火石点火，故恒发 false。
/// 本服省略 index 17：与 P123 省略粒子同口径——无充电机制、省略
/// 即客户端默认 false，不为恒 false 的字段多发字节。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CreeperEntityData {
    pub entity_id: i32,
    /// index 16 VarInt：膨胀方向（-1 未点火/泄压中，1 点火中）。客户端
    /// 按此方向本地累加膨胀进度并在末段闪烁（见结构体注）。
    pub swell_dir: i32,
    /// index 18 Boolean：手动点火标记（本服恒 false，见结构体注）。
    pub ignited: bool,
}

impl CreeperEntityData {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.entity_id, out);
        // index 16：VarInt swell_dir（-1/1）
        out.push(CREEPER_SWELL_DIR_INDEX);
        write_varint(META_TYPE_VARINT, out);
        write_varint(self.swell_dir, out);
        // index 18：Boolean ignited（index 17 powered 省略，见结构体注）
        out.push(CREEPER_IGNITED_INDEX);
        write_varint(META_TYPE_BOOLEAN, out);
        write_bool(self.ignited, out);
        out.push(0xFF);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let mut off = 0;
        let (entity_id, n) = read_varint(&buf[off..])?;
        off += n;
        let mut swell_dir = -1i32;
        let mut ignited = false;
        loop {
            if buf.len() <= off {
                return Err(ProtocolError::UnexpectedEof);
            }
            let index = buf[off];
            off += 1;
            if index == 0xFF {
                break;
            }
            let (typ, n) = read_varint(&buf[off..])?;
            off += n;
            match index {
                16 if typ == META_TYPE_VARINT => {
                    let (v, n) = read_varint(&buf[off..])?;
                    off += n;
                    swell_dir = v;
                }
                18 if typ == META_TYPE_BOOLEAN => {
                    let (v, n) = read_bool(&buf[off..])?;
                    off += n;
                    ignited = v;
                }
                _ => return Err(ProtocolError::UnexpectedEof),
            }
        }
        Ok((
            Self {
                entity_id,
                swell_dir,
                ignited,
            },
            off,
        ))
    }
}

pub fn encode_mob_data_packet(v: &MobEntityData, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(super::play_entity::PLAY_SET_ENTITY_DATA_S2C_ID, &body, out);
}

// ---------------------------------------------------------------------------
// C2S Attack（0x01）：仅 Entity ID VarInt（双源见文件头）。
// ---------------------------------------------------------------------------

/// 解析 C2S Attack 包体，返回被攻击实体 id 与消费字节数。
pub fn decode_attack_c2s(buf: &[u8]) -> Result<(i32, usize), ProtocolError> {
    read_varint(buf)
}

pub fn encode_attack_c2s(entity_id: i32, out: &mut Vec<u8>) {
    write_varint(entity_id, out);
}

// ---------------------------------------------------------------------------
// C2S Interact（0x1A）：Entity VarInt + Hand VarInt + Target LpVec3 + Sneak Bool。
// ---------------------------------------------------------------------------

/// 解析结果（右键交互；本阶段只安全解析、不产生玩法效果，p108 扩展）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MobInteract {
    pub entity_id: i32,
    pub hand: i32,
    pub target: super::play_entity::LpVec3,
    pub sneaking: bool,
}

pub fn decode_interact_c2s(buf: &[u8]) -> Result<(MobInteract, usize), ProtocolError> {
    let mut off = 0;
    let (entity_id, n) = read_varint(&buf[off..])?;
    off += n;
    let (hand, n) = read_varint(&buf[off..])?;
    off += n;
    if !(0..=1).contains(&hand) {
        return Err(ProtocolError::UnexpectedEof);
    }
    let (target, n) = super::play_entity::LpVec3::decode_body(&buf[off..])?;
    off += n;
    let (sneaking, n) = read_bool(&buf[off..])?;
    off += n;
    Ok((
        MobInteract {
            entity_id,
            hand,
            target,
            sneaking,
        },
        off,
    ))
}

pub fn encode_interact_c2s(v: &MobInteract, out: &mut Vec<u8>) {
    write_varint(v.entity_id, out);
    write_varint(v.hand, out);
    v.target.encode_body(out);
    write_bool(v.sneaking, out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::play_entity::LpVec3;

    #[test]
    fn packet_ids_match_generated_table_and_wiki_777() {
        assert_eq!(PLAY_ATTACK_C2S_ID, 1);
        assert_eq!(PLAY_INTERACT_C2S_ID, 26);
        assert_eq!(
            mc_registry::packet_id_in("serverbound.play", "attack"),
            Some(1)
        );
        assert_eq!(
            mc_registry::packet_id_in("serverbound.play", "interact"),
            Some(26)
        );
        assert_eq!(super::super::play_entity::PLAY_SPAWN_ENTITY_S2C_ID, 0x01);
        assert_eq!(super::super::play_entity::PLAY_SET_ENTITY_DATA_S2C_ID, 0x65);
    }

    #[test]
    fn spawn_mob_roundtrip_preserves_type_id() {
        let pig = mc_registry::entity_id("minecraft:pig").unwrap() as i32;
        let v = SpawnMobEntity {
            entity_id: 1000,
            uuid: 0x1234_5678_9abc_def0,
            entity_type_id: pig,
            x: 1.5,
            y: 65.0,
            z: -2.5,
            vel: LpVec3::zero(),
            pitch: 0,
            yaw: 128,
            head_yaw: 128,
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (back, used) = SpawnMobEntity::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(back, v);
        assert_eq!(back.entity_type_id, 101, "pig type id from generated table");
    }

    #[test]
    fn mob_data_roundtrip_covers_baby_health_name_and_no_gravity() {
        for data in [
            MobEntityData {
                entity_id: 1000,
                flags: 0,
                custom_name: None,
                no_gravity: false,
                health: 10.0,
                baby: false,
            },
            MobEntityData {
                entity_id: 1001,
                flags: 0,
                custom_name: Some("Babe".into()),
                no_gravity: true,
                health: 4.0,
                baby: true,
            },
            MobEntityData {
                entity_id: 1002,
                flags: 1,
                custom_name: Some("小猪".into()),
                no_gravity: false,
                health: 8.5,
                baby: false,
            },
        ] {
            let mut body = Vec::new();
            data.encode_body(&mut body);
            assert_eq!(*body.last().unwrap(), 0xFF);
            let (back, used) = MobEntityData::decode_body(&body).unwrap();
            assert_eq!(used, body.len());
            assert_eq!(back, data);
        }
        // 索引布局抽查：第一个条目必须是 index 0 / type Byte(0)。
        let mut body = Vec::new();
        MobEntityData {
            entity_id: 7,
            flags: 0,
            custom_name: None,
            no_gravity: false,
            health: 10.0,
            baby: false,
        }
        .encode_body(&mut body);
        assert_eq!(
            &body[..5],
            &[7, 0, 0, 0, 2],
            "entity varint + index0 + type0 + flags0 + next index2"
        );
    }

    #[test]
    fn area_cloud_data_roundtrip_uses_dual_source_indices_8_and_9() {
        // 双源：Pumpkin tracked_data/meta_data_type + wiki/26.3 反编译（见结构体注）。
        assert_eq!(AREA_CLOUD_RADIUS_INDEX, 8);
        assert_eq!(AREA_CLOUD_WAITING_INDEX, 9);
        assert_eq!(AREA_CLOUD_PARTICLE_INDEX, 10);
        assert_eq!(META_TYPE_FLOAT, 3);
        assert_eq!(META_TYPE_BOOLEAN, 8);
        assert_eq!(META_TYPE_PARTICLE, 16);
        // 实体 type id 查生成表（data/777/entities.json area_effect_cloud=3）。
        assert_eq!(mc_registry::entity_id("minecraft:area_effect_cloud"), Some(3));
        assert_eq!(mc_registry::entity_id("area_effect_cloud"), Some(3));
        for data in [
            AreaEffectCloudEntityData { entity_id: 7001, radius: 3.0, waiting: true },
            AreaEffectCloudEntityData { entity_id: 7002, radius: 2.495, waiting: false },
            AreaEffectCloudEntityData { entity_id: 7003, radius: 0.5, waiting: false },
        ] {
            let mut body = Vec::new();
            data.encode_body(&mut body);
            assert_eq!(*body.last().unwrap(), 0xFF);
            let (back, used) = AreaEffectCloudEntityData::decode_body(&body).unwrap();
            assert_eq!(used, body.len());
            assert_eq!(back, data);
        }
        // 索引布局抽查：entity varint 后紧跟 index8/type Float(3)，其后 index9/type Bool(8；
        // index 10 粒子本服不发（客户端默认 ENTITY_EFFECT，见结构体注）。
        let mut body = Vec::new();
        AreaEffectCloudEntityData { entity_id: 7, radius: 3.0, waiting: true }.encode_body(&mut body);
        assert_eq!(&body[..4], &[7, 8, 3, 0x40], "entity + index8 + type3 + radius 首字节");
        assert!(body.windows(2).any(|w| w == [9, 8]), "must carry index9/Boolean(8)");
        assert!(!body.contains(&AREA_CLOUD_PARTICLE_INDEX),
            "index10 particle must be omitted (client default)");
    }

    #[test]
    fn creeper_data_roundtrip_uses_dual_source_indices_16_and_18() {
        // 双源：Pumpkin tracked_data/meta_data_type + wiki/Azalea 26.3
        // （见结构体注）：16 VarInt(1) 默认 -1、17 Boolean(8) powered
        // 默认 false（顺带确认、本服不发）、18 Boolean(8) 默认 false。
        assert_eq!(CREEPER_SWELL_DIR_INDEX, 16);
        assert_eq!(CREEPER_POWERED_INDEX, 17);
        assert_eq!(CREEPER_IGNITED_INDEX, 18);
        assert_eq!(META_TYPE_VARINT, 1);
        assert_eq!(META_TYPE_BOOLEAN, 8);
        // 实体 type id 查生成表（data/777/entities.json creeper=32）。
        assert_eq!(mc_registry::entity_id("minecraft:creeper"), Some(32));
        for data in [
            CreeperEntityData { entity_id: 9001, swell_dir: -1, ignited: false },
            CreeperEntityData { entity_id: 9002, swell_dir: 1, ignited: false },
            CreeperEntityData { entity_id: 9003, swell_dir: 1, ignited: true },
        ] {
            let mut body = Vec::new();
            data.encode_body(&mut body);
            assert_eq!(*body.last().unwrap(), 0xFF);
            let (back, used) = CreeperEntityData::decode_body(&body).unwrap();
            assert_eq!(used, body.len());
            assert_eq!(back, data);
            // index 17 powered 本服不发（省略即客户端默认 false）。
            assert!(
                !body.windows(2).any(|w| w == [CREEPER_POWERED_INDEX, META_TYPE_BOOLEAN as u8]),
                "index17 powered must be omitted (no charged-creeper mechanic)"
            );
        }
        // 金标准布局：entity 7 + [16, VarInt type 1, VarInt -1 =
        // FF FF FF FF 0F（32 位 VarInt 末字节，非 VarLong 的 01）]
        // + [18, type 8, false] + FF。
        let mut body = Vec::new();
        CreeperEntityData { entity_id: 7, swell_dir: -1, ignited: false }.encode_body(&mut body);
        assert_eq!(
            body,
            vec![7, 16, 1, 0xFF, 0xFF, 0xFF, 0xFF, 0x0F, 18, 8, 0, 0xFF],
            "entity + index16/VarInt/-1 + index18/Boolean/false + terminator"
        );
        // 缺省解码：只剩终止符时取客户端双源默认值 -1/false。
        let (data, used) = CreeperEntityData::decode_body(&[7, 0xFF]).unwrap();
        assert_eq!(used, 2);
        assert_eq!(data, CreeperEntityData { entity_id: 7, swell_dir: -1, ignited: false });
        // 点火中方向 1 的 VarInt 为单字节 0x01。
        let mut body = Vec::new();
        CreeperEntityData { entity_id: 7, swell_dir: 1, ignited: false }.encode_body(&mut body);
        assert_eq!(&body[..4], &[7, 16, 1, 0x01], "swell_dir=1 single-byte VarInt");
    }

    #[test]
    fn attack_and_interact_layouts_roundtrip() {
        // Attack：仅 VarInt（1000 = 0xE8 0x07，LEB128 有符号 VarInt 的正数编码）。
        let mut body = Vec::new();
        encode_attack_c2s(1000, &mut body);
        assert_eq!(body, vec![0xE8, 0x07]);
        assert_eq!(decode_attack_c2s(&body).unwrap(), (1000, 2));
        assert!(decode_attack_c2s(&[]).is_err());

        // Interact：entity + hand + LpVec3(0) + sneak=false。
        let v = MobInteract {
            entity_id: 1000,
            hand: 0,
            target: LpVec3::zero(),
            sneaking: false,
        };
        let mut body = Vec::new();
        encode_interact_c2s(&v, &mut body);
        assert_eq!(body, vec![0xE8, 0x07, 0x00, 0x00, 0x00]);
        assert_eq!(decode_interact_c2s(&body).unwrap().0, v);
        // 非法 hand 拒绝（不猜其它布局）。
        let mut bad = Vec::new();
        crate::write_varint(1000, &mut bad);
        crate::write_varint(9, &mut bad);
        bad.push(0);
        bad.push(0);
        assert!(decode_interact_c2s(&bad).is_err());
    }
}
