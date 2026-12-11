//! play_effects: P88 SoundEffect + LevelEvent + LevelParticles S2C（只兼容 26.3/777）。
//!
//! 口径（Pumpkin 真源现拉，只读参照、未进仓库；包号三方确认，不猜字节）：
//! - `sound_effect.rs::CSoundEffect`（26.3 分支，V_1_19_3+ 口径）：
//!   `IdOr<SoundEvent>`（VarInt：0 → 直接内联 `String sound_name` +
//!   `bool has_fixed_range` + 可选 `f32 range`；否则 `id+1` = sound_event 注册表 id）+
//!   `sound_category` VarInt + pos `i32 BE ×3`（×8 定点，`new` 内 `(pos*8) as i32`）+
//!   `volume f32 BE` + `pitch f32 BE` + `seed i64 BE`。
//! - `level_event.rs::CLevelEvent` / `worldevent.rs::CWorldEvent`（同布局，
//!   同一包号两个名字，包体逐字节一致）：`event i32 BE` + `BlockPos packed i64 BE` +
//!   `data i32 BE` + `disable_relative_volume bool`（1B，Pom 0/1 之外拒绝）。
//! - `particle.rs::CParticle`（26.3 分支，`V_26_3` 口径）：`particle_id VarInt` +
//!   `data`（按 type 变长，见下）+ `important bool` + `force_spawn bool` +
//!   `pos f64 BE ×3` + `offset f32 BE ×3` + `speed f32 BE ×3`（Pumpkin 单 `max_speed`
//!   复制三份，本服直接存三轴）+ `count VarInt` + `randomization VarInt`。
//! - 包号：pumpkin-data 生成表 `packet.rs`（`SOUND`=119 / `LEVEL_EVENT`=47 /
//!   `LEVEL_PARTICLES`=48）+ 本仓库 `data/777/packets.json`
//!  （`clientbound.play/sound`=119 / `level_event`=47 / `level_particles`=48）+
//!   minecraft.wiki 777 Play 表（`sound` 0x77 / `level_event` 0x2F /
//!   `level_particles` 0x30）三方确认。ID 由 `mc-registry` 生成表编译期派生。
//! - wiki 26.3 `Particles` 页（26.2 版，当前最新）：data 分支按 type 定长，
//!   无长度前缀（长度由 type 隐含决定——未知 type 无法定界，必须整包拒绝，
//!   见 `ParticleData::decode_data`）。
//! - wiki `World Event` 表：`2001` = 方块破坏（`data` = blockstate 全局 palette id，
//!   客户端自带破坏粒子+破坏音）；爆炸无专用 LevelEvent（爆炸走 `Explode` 0x24，
//!   含 knockback/粒子池，超出三包范围，本任务不做），爆炸落点用 `1023`
//!  （wither 生成：大爆炸音画 + 支持距离无关位）+ `disable_relative_volume=true`。
//!
//! P110 起真爆炸走 `Explode` 0x24（见 `play_explode.rs`）；1023 占位保留兼容旧
//! 调用方，不再作为新爆炸入口。
//!
//! 残留：`SoundCategory` 显示名沿 Pumpkin 复数形
//!（blocks/players/records），wiki 单数形（block/player/record）同值；
//! SoundEvent registry id 直发（Registry 分支）写端只验范围（服务端恒用
//! Direct 内联，见 `mc-network::sound_particles`）；`Ui`(10) 为 Pumpkin 26.x
//! 新增，wiki 旧表止于 voice(9)，同值兼容。
//!
//! P119 复杂粒子双源对照（P110 残留清账；id 口径先行说明）：
//! 来源A = Pumpkin master 生成表（`assets/particles.json` 顺序枚举 id，
//! `crates/pumpkin-data/src/generated/particle.rs`）+ 26.3 游戏文件提取表
//!（RosegoldMC minecraft-data 26.3 `particles.json`，含 codec 名与
//! position_sources）；来源B = wiki `Java Edition protocol/Particles` 页
//!（页首自述 accurate as of 26.2）+ vanilla 26.3 反编译 streamCodec
//!（`ItemParticleOption/GeyserParticleOptions` 等逐类核对，字段序以此为准）。
//! 唯一系统性分歧：26.3 新增 `red/orange/yellow_poplar_leaves` 三粒子
//!（minecraft.net 26.3 changelog + wiki 26.3 页均有记录），Pumpkin/提取表
//! 将其插入 pale_oak_leaves 之后（id 43/44/45），使 tinted_leaves 起
//! 后续全部 id 比 wiki 26.2 顺序计数大 3；wiki 页落后一版、未收录三新粒子，
//! 故 wiki 侧 id 计数仅适用于 <=42 段。26.3 客户端注册表（提取表 128 项，
//! id 0..=127）与 Pumpkin 全表一致，采用 Pumpkin id（既有
//! block=1/dust=21/explosion_emitter=29/falling_dust=36/dust_pillar=121/
//! block_crumble=125 与提取表逐项吻合，可交叉验证）。
//! 逐型结论（A id / B wiki-implied id / 字段序）：
//! - geyser 7=7、geyser_base 8=8、geyser_poof 9=9、geyser_plume 10=10：
//!   Int water_blocks（base/poof 再加 Float burst_impulse_base）——一致。
//! - dragon_breath 15=15：Float power——一致。
//! - effect 23=23、instant_effect 56=53：Int color + Float power——一致（id 差 3）。
//! - entity_effect 28=28、tinted_leaves 46=43、flash 52=49：Int ARGB color——一致（id 差由 poplar 插入造成）。
//! - sculk_charge 48=45：Float roll——一致。
//! - item 57=54：wiki 标 Slot（库存序 count,item,patch），但 vanilla 26.3
//!   `ItemParticleOption.streamCodec` = `ItemStackTemplate.STREAM_CODEC`
//!   （item VarInt, count VarInt, DataComponentPatch）——客户端按模板序读，
//!   wiki 标签义与客户端分歧；按客户端真值实现（见 `ParticleData::Item` 注），
//!   patch 仅支持空（added=removed=0），非空整包拒绝。
//! - vibration 58=55：VarInt source_type（0=block: Position 打包 i64；
//!   1=entity: VarInt id + Float eye_height）+ VarInt ticks——一致。
//! - trail 59=56：Double×3 target + Int color + VarInt duration——一致。
//! - shriek 115=112：VarInt delay——一致。
//! 结论：15 型全部实现（含 item，序分歧已注明且以反编译真值为准）；
//! 后续若 wiki 更新补收 poplar，本表与 wiki 计数在 tinted_leaves 之后差 3 的段落自动对齐。

use crate::packets::codec::{
    decode_string, encode_packet, encode_string, read_bool, read_f32_be, read_f64_be, read_i32_be,
    read_i64_be, write_bool, write_f32_be, write_f64_be, write_i32_be, write_i64_be,
};
use crate::{read_varint, write_varint, ProtocolError};

use super::play_block::{pack_block_pos, unpack_block_pos};

/// S2C SoundEffect：`sound`（777 clientbound play = 119 = 0x77）。
pub const PLAY_SOUND_EFFECT_S2C_ID: i32 = super::packet_id("clientbound.play", "sound");
/// S2C LevelEvent：`level_event`（777 clientbound play = 47 = 0x2F）。
pub const PLAY_LEVEL_EVENT_S2C_ID: i32 = super::packet_id("clientbound.play", "level_event");
/// S2C LevelParticles：`level_particles`（777 clientbound play = 48 = 0x30）。
pub const PLAY_LEVEL_PARTICLES_S2C_ID: i32 = super::packet_id("clientbound.play", "level_particles");

/// LevelEvent：方块破坏（`data` = 被破坏方块的 blockstate 全局 id；客户端自带
/// 破坏粒子 + 破坏音，本服另补一组 LevelParticles 强调，见 sound_particles）。
pub const LEVEL_EVENT_BLOCK_BREAK: i32 = 2001;
/// LevelEvent：爆炸占位（wither 生成，大爆炸音画；vanilla 无专用爆炸 LevelEvent，
/// 真爆炸走 `Explode` 0x24，本任务不做；`data` 忽略填 0）。
pub const LEVEL_EVENT_EXPLOSION_STANDIN: i32 = 1023;

/// 声音分类（Pumpkin `SoundCategory` 声明顺序即 wire 值：Master=0 ..= Ui=10；
/// wiki 旧名 record/block/player 与 records/blocks/players 同值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoundCategory {
    Master = 0,
    Music = 1,
    Records = 2,
    Weather = 3,
    Blocks = 4,
    Hostile = 5,
    Neutral = 6,
    Players = 7,
    Ambient = 8,
    Voice = 9,
    Ui = 10,
}

impl SoundCategory {
    /// wire VarInt → 分类（Pumpkin 顺序 0..=10；越界整包拒绝）。
    pub fn decode(v: i32) -> Result<Self, ProtocolError> {
        match v {
            0 => Ok(Self::Master),
            1 => Ok(Self::Music),
            2 => Ok(Self::Records),
            3 => Ok(Self::Weather),
            4 => Ok(Self::Blocks),
            5 => Ok(Self::Hostile),
            6 => Ok(Self::Neutral),
            7 => Ok(Self::Players),
            8 => Ok(Self::Ambient),
            9 => Ok(Self::Voice),
            10 => Ok(Self::Ui),
            _ => Err(ProtocolError::UnexpectedEof),
        }
    }
}

/// 声音事件引用（Pumpkin `IdOr<SoundEvent>` 同口径）：
/// wire `VarInt 0` → 直接内联定义；否则 `wire-1` = `sound_event` 注册表 id。
#[derive(Debug, Clone, PartialEq)]
pub enum SoundEventRef {
    /// 注册表 id（wire = id+1；Pumpkin `IdOr::Id(u16)` 同口径，u16 足够覆盖全表）。
    Registry(u16),
    /// 内联定义（wire = VarInt 0 + `String name` + `bool has_range` + 可选 `f32`）。
    Direct { name: String, fixed_range: Option<f32> },
}

impl SoundEventRef {
    /// P110 `Explode` 复用同一 `IdOr<SoundEvent>` 布局（pub(crate) 供兄弟模块）。
    pub(crate) fn encode_body(&self, out: &mut Vec<u8>) {
        match self {
            Self::Registry(id) => write_varint(*id as i32 + 1, out),
            Self::Direct { name, fixed_range } => {
                write_varint(0, out);
                encode_string(name, out);
                match fixed_range {
                    Some(r) => {
                        write_bool(true, out);
                        write_f32_be(*r, out);
                    }
                    None => write_bool(false, out),
                }
            }
        }
    }

    pub(crate) fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (v, mut off) = read_varint(buf)?;
        if v == 0 {
            let (name, n) = decode_string(&buf[off..])?;
            off += n;
            let (has_range, n) = read_bool(&buf[off..])?;
            off += n;
            let fixed_range = if has_range {
                let (r, n) = read_f32_be(&buf[off..])?;
                off += n;
                Some(r)
            } else {
                None
            };
            Ok((Self::Direct { name, fixed_range }, off))
        } else if v >= 1 {
            let id = v - 1;
            let id = u16::try_from(id).map_err(|_| ProtocolError::UnexpectedEof)?;
            Ok((Self::Registry(id), off))
        } else {
            Err(ProtocolError::UnexpectedEof)
        }
    }
}

/// S2C SoundEffect（0x77）：位置为 ×8 定点 i32（`(pos*8) as i32`，Pumpkin
/// `CSoundEffect::new` 同口径，只做一次缩放）。
#[derive(Debug, Clone, PartialEq)]
pub struct SoundEffect {
    pub sound: SoundEventRef,
    pub category: SoundCategory,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub volume: f32,
    pub pitch: f32,
    pub seed: i64,
}

impl SoundEffect {
    /// 直接内联声音（服务端唯一构造路径：registry id 不查表，不猜号）。
    /// 位置按 Pumpkin 同口径一次缩放 `(pos*8) as i32`（饱和转换，不 panic）。
    pub fn direct(
        name: &str,
        category: SoundCategory,
        pos: (f64, f64, f64),
        volume: f32,
        pitch: f32,
        seed: i64,
    ) -> Self {
        Self {
            sound: SoundEventRef::Direct { name: name.to_string(), fixed_range: None },
            category,
            x: (pos.0 * 8.0) as i32,
            y: (pos.1 * 8.0) as i32,
            z: (pos.2 * 8.0) as i32,
            volume,
            pitch,
            seed,
        }
    }

    pub fn encode_body(&self, out: &mut Vec<u8>) {
        self.sound.encode_body(out);
        write_varint(self.category as i32, out);
        write_i32_be(self.x, out);
        write_i32_be(self.y, out);
        write_i32_be(self.z, out);
        write_f32_be(self.volume, out);
        write_f32_be(self.pitch, out);
        write_i64_be(self.seed, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (sound, mut off) = SoundEventRef::decode_body(buf)?;
        let (category, n) = read_varint(&buf[off..])?;
        off += n;
        let category = SoundCategory::decode(category)?;
        let (x, n) = read_i32_be(&buf[off..])?;
        off += n;
        let (y, n) = read_i32_be(&buf[off..])?;
        off += n;
        let (z, n) = read_i32_be(&buf[off..])?;
        off += n;
        let (volume, n) = read_f32_be(&buf[off..])?;
        off += n;
        let (pitch, n) = read_f32_be(&buf[off..])?;
        off += n;
        let (seed, n) = read_i64_be(&buf[off..])?;
        off += n;
        Ok((Self { sound, category, x, y, z, volume, pitch, seed }, off))
    }
}

/// SoundEffect 打成完整线包（供服务端/测试模拟服务端）。
pub fn encode_sound_effect_packet(v: &SoundEffect, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_SOUND_EFFECT_S2C_ID, &body, out);
}

/// S2C LevelEvent（0x2F）：`event i32 BE` + `BlockPos packed i64 BE`（与 0x08
/// 同 helper）+ `data i32 BE` + `global bool`（距离无关；1023/1028/1038 外忽略）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LevelEvent {
    pub event: i32,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub data: i32,
    pub disable_relative_volume: bool,
}

impl LevelEvent {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_i32_be(self.event, out);
        write_i64_be(pack_block_pos(self.x, self.y, self.z) as i64, out);
        write_i32_be(self.data, out);
        write_bool(self.disable_relative_volume, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (event, mut off) = read_i32_be(buf)?;
        let (packed, n) = read_i64_be(&buf[off..])?;
        off += n;
        let (x, y, z) = unpack_block_pos(packed as u64);
        let (data, n) = read_i32_be(&buf[off..])?;
        off += n;
        let (disable_relative_volume, n) = read_bool(&buf[off..])?;
        off += n;
        Ok((Self { event, x, y, z, data, disable_relative_volume }, off))
    }
}

/// LevelEvent 打成完整线包。
pub fn encode_level_event_packet(v: &LevelEvent, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_LEVEL_EVENT_S2C_ID, &body, out);
}

// ---------------------------------------------------------------------------
// LevelParticles（0x30）：particle_id VarInt + 按 type 变长 data + 双 bool +
// pos/offset/speed + count VarInt + randomization VarInt（26.3 口径，wiki +
// Pumpkin `particle.rs` V_26_3 分支双确认：data 紧跟 id、无长度前缀）。
// ---------------------------------------------------------------------------

/// 粒子注册表 id（Pumpkin `particle.rs::from_id` 顺序 = vanilla 注册表顺序；
/// 本服实现 data 的子集 + 其余 None 型直通，见 `ParticleData`）。
pub const PARTICLE_BLOCK: i32 = 1;
pub const PARTICLE_BLOCK_MARKER: i32 = 2;
pub const PARTICLE_DUST: i32 = 21;
pub const PARTICLE_DUST_COLOR_TRANSITION: i32 = 22;
pub const PARTICLE_FALLING_DUST: i32 = 36;
pub const PARTICLE_GEYSER: i32 = 7;
pub const PARTICLE_GEYSER_BASE: i32 = 8;
pub const PARTICLE_GEYSER_POOF: i32 = 9;
pub const PARTICLE_GEYSER_PLUME: i32 = 10;
pub const PARTICLE_DRAGON_BREATH: i32 = 15;
pub const PARTICLE_EFFECT: i32 = 23;
pub const PARTICLE_ENTITY_EFFECT: i32 = 28;
pub const PARTICLE_TINTED_LEAVES: i32 = 46;
pub const PARTICLE_SCULK_CHARGE: i32 = 48;
pub const PARTICLE_FLASH: i32 = 52;
pub const PARTICLE_INSTANT_EFFECT: i32 = 56;
pub const PARTICLE_ITEM: i32 = 57;
pub const PARTICLE_VIBRATION: i32 = 58;
pub const PARTICLE_TRAIL: i32 = 59;
pub const PARTICLE_SHRIEK: i32 = 115;
pub const PARTICLE_DUST_PILLAR: i32 = 121;
pub const PARTICLE_BLOCK_CRUMBLE: i32 = 125;
/// 已知最大粒子 id（Pumpkin `from_id` 上界 `SulfurCubeGoo`=127；超出即未知整包拒绝）。
pub const PARTICLE_MAX_KNOWN_ID: i32 = 127;
/// 本服实现 data 的 block 系粒子（VarInt blockstate 全局 palette id）。
const BLOCK_STATE_PARTICLES: [i32; 5] =
    [PARTICLE_BLOCK, PARTICLE_BLOCK_MARKER, PARTICLE_FALLING_DUST, PARTICLE_DUST_PILLAR, PARTICLE_BLOCK_CRUMBLE];

/// 粒子 data（wiki `Particles` 页 26.2 版；变长、无长度前缀，长度由 type 隐含）。
#[derive(Debug, Clone, PartialEq)]
pub enum ParticleData {
    /// 无参数粒子（poof/flame/smoke 等绝大多数；零字节）。
    None,
    /// block 系（block/block_marker/falling_dust/dust_pillar/block_crumble）：
    /// `VarInt blockstate`（全局 palette id）。
    BlockState { state: i32 },
    /// dust：`Int color`（0xRRGGBB，高位忽略）+ `Float scale`（0.01..=4，客户端钳制）。
    Dust { color: i32, scale: f32 },
    /// dust_color_transition：`Int from` + `Int to` + `Float scale`。
    DustTransition { from_color: i32, to_color: i32, scale: f32 },
    /// geyser(7)/geyser_plume(10)：`Int water_blocks`（vanilla GeyserParticleOptions）。
    Geyser { water_blocks: i32 },
    /// geyser_base(8)/geyser_poof(9)：`Int water_blocks` + `Float burst_impulse_base`
    /// （vanilla GeyserBaseParticleOptions，26.3 反编译核对）。
    GeyserBase { water_blocks: i32, burst_impulse_base: f32 },
    /// dragon_breath(15)：`Float power`（vanilla PowerParticleOption）。
    Power { power: f32 },
    /// effect(23)/instant_effect(56)：`Int color`（RGB）+ `Float power`
    /// （vanilla SpellParticleOption）。
    Spell { color: i32, power: f32 },
    /// entity_effect(28)/tinted_leaves(46)/flash(52)：`Int color`（ARGB）
    /// （vanilla ColorParticleOption）。
    Color { color: i32 },
    /// sculk_charge(48)：`Float roll`（vanilla SculkChargeParticleOptions）。
    SculkCharge { roll: f32 },
    /// shriek(115)：`VarInt delay`（vanilla ShriekParticleOption）。
    Shriek { delay: i32 },
    /// item(57)：vanilla 26.3 `ItemParticleOption` =
    /// `ItemStackTemplate.STREAM_CODEC`：`VarInt item_id` + `VarInt count` +
    /// `DataComponentPatch`（added VarInt 数 + removed VarInt 数）。
    /// 注意与库存 Slot（count 在前）序不同；解码仅接受空 patch
    ///（added=removed=0），非空整包拒绝（无长度前缀不可跳，沿 Slot 口径）。
    Item { item_id: i32, count: i32 },
    /// vibration(58)：位置源 + `VarInt ticks`（vanilla VibrationParticleOption）。
    Vibration { source: VibrationSource, ticks: i32 },
    /// trail(59)：`Double×3 target` + `Int color` + `VarInt duration`
    /// （vanilla TrailParticleOption：Vec3 + INT + VAR_INT）。
    Trail { target: (f64, f64, f64), color: i32, duration: i32 },
}

/// vibration 位置源（`minecraft:position_source_type` 注册表序：
/// 0=block 打包 Position，1=entity）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VibrationSource {
    /// block 源：方块坐标（线格式为打包 Position i64 BE，
    /// 与 `play_block::pack_block_pos` 同口径）。
    Block { x: i32, y: i32, z: i32 },
    /// entity 源：`VarInt entity_id` + `Float eye_height`（脚底到眼相对高度）。
    Entity { entity_id: i32, eye_height: f32 },
}

impl ParticleData {
    fn encode_data(&self, out: &mut Vec<u8>) {
        match self {
            Self::None => {}
            Self::BlockState { state } => write_varint(*state, out),
            Self::Dust { color, scale } => {
                write_i32_be(*color, out);
                write_f32_be(*scale, out);
            }
            Self::DustTransition { from_color, to_color, scale } => {
                write_i32_be(*from_color, out);
                write_i32_be(*to_color, out);
                write_f32_be(*scale, out);
            }
            Self::Geyser { water_blocks } => write_i32_be(*water_blocks, out),
            Self::GeyserBase { water_blocks, burst_impulse_base } => {
                write_i32_be(*water_blocks, out);
                write_f32_be(*burst_impulse_base, out);
            }
            Self::Power { power } => write_f32_be(*power, out),
            Self::Spell { color, power } => {
                write_i32_be(*color, out);
                write_f32_be(*power, out);
            }
            Self::Color { color } => write_i32_be(*color, out),
            Self::SculkCharge { roll } => write_f32_be(*roll, out),
            Self::Shriek { delay } => write_varint(*delay, out),
            Self::Item { item_id, count } => {
                // ItemStackTemplate 序：item, count, 空 patch（added=0, removed=0）。
                write_varint(*item_id, out);
                write_varint(*count, out);
                write_varint(0, out);
                write_varint(0, out);
            }
            Self::Vibration { source, ticks } => {
                match source {
                    VibrationSource::Block { x, y, z } => {
                        write_varint(0, out);
                        write_i64_be(pack_block_pos(*x, *y, *z) as i64, out);
                    }
                    VibrationSource::Entity { entity_id, eye_height } => {
                        write_varint(1, out);
                        write_varint(*entity_id, out);
                        write_f32_be(*eye_height, out);
                    }
                }
                write_varint(*ticks, out);
            }
            Self::Trail { target, color, duration } => {
                write_f64_be(target.0, out);
                write_f64_be(target.1, out);
                write_f64_be(target.2, out);
                write_i32_be(*color, out);
                write_varint(*duration, out);
            }
        }
    }

    /// 按 particle_id 定界解 data（26.3 无长度前缀，未知 type 无法定界→整包拒绝）：
    /// - 实现分支（block 系/dust/transition + P119 十五型：geyser 系/
    ///   dragon_breath/effect/entity_effect/tinted_leaves/sculk_charge/flash/
    ///   instant_effect/item/vibration/trail/shriek）按形状解，
    ///   负 blockstate/delay/duration/ticks/entity、item 非空 patch、
    ///   未知 vibration 源型、short 一律整包拒绝；
    /// - 无参数型（其余 0..=127 中非 data 型）零字节；
    /// - id 越界（<0 / >127）整包拒绝。
    fn decode_data(particle_id: i32, buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        if !(0..=PARTICLE_MAX_KNOWN_ID).contains(&particle_id) {
            return Err(ProtocolError::UnexpectedEof);
        }
        if BLOCK_STATE_PARTICLES.contains(&particle_id) {
            let (state, n) = read_varint(buf)?;
            if state < 0 {
                return Err(ProtocolError::UnexpectedEof);
            }
            return Ok((Self::BlockState { state }, n));
        }
        match particle_id {
            PARTICLE_DUST => {
                let (color, mut off) = read_i32_be(buf)?;
                let (scale, n) = read_f32_be(&buf[off..])?;
                off += n;
                Ok((Self::Dust { color, scale }, off))
            }
            PARTICLE_DUST_COLOR_TRANSITION => {
                let (from_color, mut off) = read_i32_be(buf)?;
                let (to_color, n) = read_i32_be(&buf[off..])?;
                off += n;
                let (scale, n) = read_f32_be(&buf[off..])?;
                off += n;
                Ok((Self::DustTransition { from_color, to_color, scale }, off))
            }
            // P119：geyser(7)/geyser_plume(10) = Int water_blocks。
            PARTICLE_GEYSER | PARTICLE_GEYSER_PLUME => {
                let (water_blocks, n) = read_i32_be(buf)?;
                Ok((Self::Geyser { water_blocks }, n))
            }
            // P119：geyser_base(8)/geyser_poof(9) = Int + Float。
            PARTICLE_GEYSER_BASE | PARTICLE_GEYSER_POOF => {
                let (water_blocks, mut off) = read_i32_be(buf)?;
                let (burst_impulse_base, n) = read_f32_be(&buf[off..])?;
                off += n;
                Ok((Self::GeyserBase { water_blocks, burst_impulse_base }, off))
            }
            // P119：dragon_breath(15) = Float power。
            PARTICLE_DRAGON_BREATH => {
                let (power, n) = read_f32_be(buf)?;
                Ok((Self::Power { power }, n))
            }
            // P119：effect(23)/instant_effect(56) = Int color + Float power。
            PARTICLE_EFFECT | PARTICLE_INSTANT_EFFECT => {
                let (color, mut off) = read_i32_be(buf)?;
                let (power, n) = read_f32_be(&buf[off..])?;
                off += n;
                Ok((Self::Spell { color, power }, off))
            }
            // P119：entity_effect(28)/tinted_leaves(46)/flash(52) = Int ARGB。
            PARTICLE_ENTITY_EFFECT | PARTICLE_TINTED_LEAVES | PARTICLE_FLASH => {
                let (color, n) = read_i32_be(buf)?;
                Ok((Self::Color { color }, n))
            }
            // P119：sculk_charge(48) = Float roll。
            PARTICLE_SCULK_CHARGE => {
                let (roll, n) = read_f32_be(buf)?;
                Ok((Self::SculkCharge { roll }, n))
            }
            // P119：shriek(115) = VarInt delay（负拒绝，与 count 同口径）。
            PARTICLE_SHRIEK => {
                let (delay, n) = read_varint(buf)?;
                if delay < 0 {
                    return Err(ProtocolError::UnexpectedEof);
                }
                Ok((Self::Shriek { delay }, n))
            }
            // P119：item(57) = ItemStackTemplate（item, count, 空 patch）；
            // item<0/count<=0/非空 patch 拒绝（模板构造器同约束：非空物品）。
            PARTICLE_ITEM => {
                let (item_id, mut off) = read_varint(buf)?;
                let (count, n) = read_varint(&buf[off..])?;
                off += n;
                let (added, n) = read_varint(&buf[off..])?;
                off += n;
                let (removed, n) = read_varint(&buf[off..])?;
                off += n;
                if item_id < 0 || count <= 0 || added != 0 || removed != 0 {
                    return Err(ProtocolError::UnexpectedEof);
                }
                Ok((Self::Item { item_id, count }, off))
            }
            // P119：vibration(58) = PositionSource + VarInt ticks；
            // 源型仅 0(block 打包 Position)/1(entity VarInt+Float)，余拒绝。
            PARTICLE_VIBRATION => {
                let (source_type, mut off) = read_varint(buf)?;
                let source = match source_type {
                    0 => {
                        let (packed, n) = read_i64_be(&buf[off..])?;
                        off += n;
                        let (x, y, z) = unpack_block_pos(packed as u64);
                        VibrationSource::Block { x, y, z }
                    }
                    1 => {
                        let (entity_id, n) = read_varint(&buf[off..])?;
                        off += n;
                        let (eye_height, n) = read_f32_be(&buf[off..])?;
                        off += n;
                        if entity_id < 0 {
                            return Err(ProtocolError::UnexpectedEof);
                        }
                        VibrationSource::Entity { entity_id, eye_height }
                    }
                    _ => return Err(ProtocolError::UnexpectedEof),
                };
                let (ticks, n) = read_varint(&buf[off..])?;
                off += n;
                if ticks < 0 {
                    return Err(ProtocolError::UnexpectedEof);
                }
                Ok((Self::Vibration { source, ticks }, off))
            }
            // P119：trail(59) = Double×3 + Int color + VarInt duration（负拒绝）。
            PARTICLE_TRAIL => {
                let (tx, mut off) = read_f64_be(buf)?;
                let (ty, n) = read_f64_be(&buf[off..])?;
                off += n;
                let (tz, n) = read_f64_be(&buf[off..])?;
                off += n;
                let (color, n) = read_i32_be(&buf[off..])?;
                off += n;
                let (duration, n) = read_varint(&buf[off..])?;
                off += n;
                if duration < 0 {
                    return Err(ProtocolError::UnexpectedEof);
                }
                Ok((Self::Trail { target: (tx, ty, tz), color, duration }, off))
            }
            _ => Ok((Self::None, 0)),
        }
    }
}

/// S2C LevelParticles（0x30）：速度按三轴存（Pumpkin 单 `max_speed` 复制三份，
/// 见 `uniform`；26.3 线序 id → data → 双 bool → pos → offset → speed×3 →
/// count VarInt → randomization VarInt）。
#[derive(Debug, Clone, PartialEq)]
pub struct LevelParticles {
    pub particle_id: i32,
    pub data: ParticleData,
    pub override_limiter: bool,
    pub always_visible: bool,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub dx: f32,
    pub dy: f32,
    pub dz: f32,
    pub sx: f32,
    pub sy: f32,
    pub sz: f32,
    pub count: i32,
    pub randomization: i32,
}

impl LevelParticles {
    /// 三轴同速构造（Pumpkin `max_speed` 复制三份同口径）。
    #[allow(clippy::too_many_arguments)]
    pub fn uniform(
        particle_id: i32,
        data: ParticleData,
        pos: (f64, f64, f64),
        offset: (f32, f32, f32),
        speed: f32,
        count: i32,
    ) -> Self {
        Self {
            particle_id,
            data,
            override_limiter: false,
            always_visible: false,
            x: pos.0,
            y: pos.1,
            z: pos.2,
            dx: offset.0,
            dy: offset.1,
            dz: offset.2,
            sx: speed,
            sy: speed,
            sz: speed,
            count,
            randomization: 0,
        }
    }

    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.particle_id, out);
        self.data.encode_data(out);
        write_bool(self.override_limiter, out);
        write_bool(self.always_visible, out);
        write_f64_be(self.x, out);
        write_f64_be(self.y, out);
        write_f64_be(self.z, out);
        write_f32_be(self.dx, out);
        write_f32_be(self.dy, out);
        write_f32_be(self.dz, out);
        write_f32_be(self.sx, out);
        write_f32_be(self.sy, out);
        write_f32_be(self.sz, out);
        write_varint(self.count, out);
        write_varint(self.randomization, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (particle_id, mut off) = read_varint(buf)?;
        let (data, n) = ParticleData::decode_data(particle_id, &buf[off..])?;
        off += n;
        let (override_limiter, n) = read_bool(&buf[off..])?;
        off += n;
        let (always_visible, n) = read_bool(&buf[off..])?;
        off += n;
        let (x, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (y, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (z, n) = read_f64_be(&buf[off..])?;
        off += n;
        let (dx, n) = read_f32_be(&buf[off..])?;
        off += n;
        let (dy, n) = read_f32_be(&buf[off..])?;
        off += n;
        let (dz, n) = read_f32_be(&buf[off..])?;
        off += n;
        let (sx, n) = read_f32_be(&buf[off..])?;
        off += n;
        let (sy, n) = read_f32_be(&buf[off..])?;
        off += n;
        let (sz, n) = read_f32_be(&buf[off..])?;
        off += n;
        let (count, n) = read_varint(&buf[off..])?;
        off += n;
        if count < 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let (randomization, n) = read_varint(&buf[off..])?;
        off += n;
        if !(0..=2).contains(&randomization) {
            return Err(ProtocolError::UnexpectedEof);
        }
        Ok((
            Self {
                particle_id,
                data,
                override_limiter,
                always_visible,
                x,
                y,
                z,
                dx,
                dy,
                dz,
                sx,
                sy,
                sz,
                count,
                randomization,
            },
            off,
        ))
    }
}

/// LevelParticles 打成完整线包。
pub fn encode_level_particles_packet(v: &LevelParticles, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_LEVEL_PARTICLES_S2C_ID, &body, out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::codec::decode_packet_id;
    use crate::read_varint;

    #[test]
    fn effect_packet_ids_match_777_and_generated_table() {
        // data/777/packets.json：sound=119 / level_event=47 / level_particles=48。
        assert_eq!(PLAY_SOUND_EFFECT_S2C_ID, 119);
        assert_eq!(PLAY_SOUND_EFFECT_S2C_ID, 0x77);
        assert_eq!(PLAY_LEVEL_EVENT_S2C_ID, 47);
        assert_eq!(PLAY_LEVEL_EVENT_S2C_ID, 0x2F);
        assert_eq!(PLAY_LEVEL_PARTICLES_S2C_ID, 48);
        assert_eq!(PLAY_LEVEL_PARTICLES_S2C_ID, 0x30);
        assert_eq!(mc_registry::packet_id_in("clientbound.play", "sound"), Some(119));
        assert_eq!(mc_registry::packet_id_in("clientbound.play", "level_event"), Some(47));
        assert_eq!(
            mc_registry::packet_id_in("clientbound.play", "level_particles"),
            Some(48)
        );
        // 事件/粒子 id 常量（wiki World Event 表 + Pumpkin from_id 顺序）。
        assert_eq!(LEVEL_EVENT_BLOCK_BREAK, 2001);
        assert_eq!(LEVEL_EVENT_EXPLOSION_STANDIN, 1023);
        assert_eq!(PARTICLE_BLOCK, 1);
        assert_eq!(PARTICLE_DUST, 21);
        assert_eq!(PARTICLE_ITEM, 57);
        assert_eq!(PARTICLE_BLOCK_CRUMBLE, 125);
        assert_eq!(PARTICLE_MAX_KNOWN_ID, 127);
    }

    #[test]
    fn level_event_body_is_byte_exact() {
        // event=2001 + pos(1,64,-1) packed + data=9 + global=false，共 17B。
        // packed(1,64,-1) = (1<<38)|(0x3FFFFFF<<12)|64 = 0x7FFFFFFF040
        //（与 play_block 已知向量同式）。
        let v = LevelEvent {
            event: LEVEL_EVENT_BLOCK_BREAK,
            x: 1,
            y: 64,
            z: -1,
            data: 9,
            disable_relative_volume: false,
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(
            body,
            vec![
                0x00, 0x00, 0x07, 0xD1, // event 2001
                0x00, 0x00, 0x00, 0x7F, 0xFF, 0xFF, 0xF0, 0x40, // packed pos
                0x00, 0x00, 0x00, 0x09, // data grass blockstate
                0x00, // global=false
            ]
        );
        assert_eq!(body.len(), 17, "i32 + i64 + i32 + bool");
        let (got, used) = LevelEvent::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // 组帧：包号 0x2F。
        let mut pkt = Vec::new();
        encode_level_event_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_LEVEL_EVENT_S2C_ID);
        assert_eq!(LevelEvent::decode_body(&pkt[n + m..]).unwrap().0, v);
        // 爆炸占位：1023 + global=true（5 字节尾 `00 00 00 00 01`？data=0 + true）。
        let boom = LevelEvent {
            event: LEVEL_EVENT_EXPLOSION_STANDIN,
            x: 0,
            y: 64,
            z: 0,
            data: 0,
            disable_relative_volume: true,
        };
        let mut bb = Vec::new();
        boom.encode_body(&mut bb);
        assert_eq!(&bb[0..4], &[0x00, 0x00, 0x03, 0xFF]);
        assert_eq!(bb[bb.len() - 5..], [0x00, 0x00, 0x00, 0x00, 0x01]);
        assert_eq!(LevelEvent::decode_body(&bb).unwrap().0, boom);
    }

    #[test]
    fn level_event_rejects_truncation_and_bad_bool() {
        let v = LevelEvent {
            event: 2001,
            x: 369,
            y: 72,
            z: 381,
            data: 1,
            disable_relative_volume: false,
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(body.len(), 17);
        for cut in 1..body.len() {
            assert!(LevelEvent::decode_body(&body[..cut]).is_err(), "cut {cut}");
        }
        assert!(LevelEvent::decode_body(&[]).is_err());
        // 非 0/1 的 global 字节拒绝（read_bool 同口径）。
        let mut bad = body.clone();
        *bad.last_mut().unwrap() = 0x02;
        assert!(LevelEvent::decode_body(&bad).is_err());
        // 负坐标往返（算术右移保符号，play_block 同口径）。
        let neg = LevelEvent { x: -30000000, y: -2048, z: 30000000, ..v };
        let mut nb = Vec::new();
        neg.encode_body(&mut nb);
        assert_eq!(LevelEvent::decode_body(&nb).unwrap().0, neg);
    }

    #[test]
    fn sound_effect_direct_body_is_byte_exact() {
        // Direct "minecraft:entity.player.levelup"(31B) + cat Players(7) +
        // pos(369.5,73,381.5)×8=(2956,584,3052) + vol/pitch 1.0 + seed 42，共 63B。
        let v = SoundEffect::direct(
            "minecraft:entity.player.levelup",
            SoundCategory::Players,
            (369.5, 73.0, 381.5),
            1.0,
            1.0,
            42,
        );
        assert_eq!((v.x, v.y, v.z), (2956, 584, 3052), "×8 定点只缩放一次");
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let mut want = vec![0x00, 0x1F]; // direct + len 31
        want.extend_from_slice(b"minecraft:entity.player.levelup");
        want.extend_from_slice(&[
            0x00, // no fixed range
            0x07, // category Players
            0x00, 0x00, 0x0B, 0x8C, // 2956
            0x00, 0x00, 0x02, 0x48, // 584
            0x00, 0x00, 0x0B, 0xEC, // 3052
            0x3F, 0x80, 0x00, 0x00, // volume 1.0
            0x3F, 0x80, 0x00, 0x00, // pitch 1.0
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x2A, // seed 42
        ]);
        assert_eq!(body, want);
        assert_eq!(body.len(), 63);
        let (got, used) = SoundEffect::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // 组帧：包号 0x77。
        let mut pkt = Vec::new();
        encode_sound_effect_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_SOUND_EFFECT_S2C_ID);
        assert_eq!(SoundEffect::decode_body(&pkt[n + m..]).unwrap().0, v);
    }

    #[test]
    fn sound_effect_registry_and_range_roundtrip() {
        // Registry(5) → wire VarInt 6（Pumpkin id+1 同口径）；cat Blocks(4)。
        let v = SoundEffect {
            sound: SoundEventRef::Registry(5),
            category: SoundCategory::Blocks,
            x: 0,
            y: 0,
            z: 0,
            volume: 0.5,
            pitch: 1.5,
            seed: -1,
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(
            body,
            vec![
                0x06, 0x04, // id+1=6, category 4
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                0x00, // pos 0,0,0
                0x3F, 0x00, 0x00, 0x00, // 0.5
                0x3F, 0xC0, 0x00, 0x00, // 1.5
                0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, // seed -1
            ]
        );
        assert_eq!(SoundEffect::decode_body(&body).unwrap().0, v);
        // Direct 带 fixed_range（Pumpkin write_option 同口径：bool + f32）。
        let r = SoundEffect::direct("minecraft:test.sound", SoundCategory::Master, (0.0, 0.0, 0.0), 1.0, 1.0, 0);
        let r = SoundEffect {
            sound: SoundEventRef::Direct { name: "minecraft:test.sound".into(), fixed_range: Some(16.0) },
            ..r
        };
        let mut rb = Vec::new();
        r.encode_body(&mut rb);
        let (got, used) = SoundEffect::decode_body(&rb).unwrap();
        assert_eq!(used, rb.len());
        assert_eq!(got, r);
        assert_eq!(got.sound, SoundEventRef::Direct {
            name: "minecraft:test.sound".into(),
            fixed_range: Some(16.0)
        });
    }

    #[test]
    fn sound_effect_rejects_bad_category_truncation_and_id() {
        let v = SoundEffect::direct("minecraft:test.sound", SoundCategory::Players, (1.0, 2.0, 3.0), 1.0, 1.0, 7);
        let mut body = Vec::new();
        v.encode_body(&mut body);
        for cut in 1..body.len() {
            assert!(SoundEffect::decode_body(&body[..cut]).is_err(), "cut {cut}");
        }
        assert!(SoundEffect::decode_body(&[]).is_err());
        // category=11（Ui 之外）拒绝；负数拒绝。
        let mut bad_cat = body.clone();
        // category 在 name(1+1+19)+bool(1) 之后：第 22 字节。
        let cat_off = 1 + 1 + b"minecraft:test.sound".len() + 1;
        assert_eq!(body[cat_off], 0x07);
        bad_cat[cat_off] = 11;
        assert!(SoundEffect::decode_body(&bad_cat).is_err());
        // 负数 category 拒绝（重拼多字节 VarInt -1）。
        let mut neg_cat = body[..cat_off].to_vec();
        crate::write_varint(-1, &mut neg_cat);
        neg_cat.extend_from_slice(&body[cat_off + 1..]);
        assert!(SoundEffect::decode_body(&neg_cat).is_err());
        // Registry wire 0 不可能（0=direct）；负 VarInt id 拒绝。
        let mut neg_id = Vec::new();
        crate::write_varint(-3, &mut neg_id);
        assert!(SoundEventRef::decode_body(&neg_id).is_err());
        // 超 u16 的 registry id 拒绝（防错位整条流）。
        let mut huge = Vec::new();
        crate::write_varint(u16::MAX as i32 + 2, &mut huge);
        assert!(SoundEventRef::decode_body(&huge).is_err());
    }

    #[test]
    fn sound_category_wire_values_match_pumpkin_order() {
        // Pumpkin enum 声明顺序即值：Master=0 ..= Ui=10。
        for (cat, want) in [
            (SoundCategory::Master, 0),
            (SoundCategory::Music, 1),
            (SoundCategory::Records, 2),
            (SoundCategory::Weather, 3),
            (SoundCategory::Blocks, 4),
            (SoundCategory::Hostile, 5),
            (SoundCategory::Neutral, 6),
            (SoundCategory::Players, 7),
            (SoundCategory::Ambient, 8),
            (SoundCategory::Voice, 9),
            (SoundCategory::Ui, 10),
        ] {
            assert_eq!(SoundCategory::decode(want).unwrap(), cat);
            let mut b = Vec::new();
            crate::write_varint(want, &mut b);
            assert_eq!(b, vec![want as u8]);
        }
        assert!(SoundCategory::decode(11).is_err());
        assert!(SoundCategory::decode(-1).is_err());
    }

    #[test]
    fn level_particles_block_body_is_byte_exact() {
        // particle=1 + VarInt(9) + 双 false + pos(1.5,65,-2.5) +
        // offset(0.5×3) + speed(0.3×3) + count 30 + rand 0，共 54B。
        let v = LevelParticles::uniform(
            PARTICLE_BLOCK,
            ParticleData::BlockState { state: 9 },
            (1.5, 65.0, -2.5),
            (0.5, 0.5, 0.5),
            0.3,
            30,
        );
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let mut want = vec![0x01, 0x09, 0x00, 0x00]; // id + state + 双 bool
        want.extend_from_slice(&1.5f64.to_be_bytes());
        want.extend_from_slice(&65.0f64.to_be_bytes());
        want.extend_from_slice(&(-2.5f64).to_be_bytes());
        want.extend_from_slice(&0.5f32.to_be_bytes());
        want.extend_from_slice(&0.5f32.to_be_bytes());
        want.extend_from_slice(&0.5f32.to_be_bytes());
        want.extend_from_slice(&0.3f32.to_be_bytes());
        want.extend_from_slice(&0.3f32.to_be_bytes());
        want.extend_from_slice(&0.3f32.to_be_bytes());
        want.extend_from_slice(&[0x1E, 0x00]); // count 30 + rand 0
        assert_eq!(body, want);
        assert_eq!(body.len(), 54);
        assert_eq!(
            body,
            vec![
                0x01, 0x09, 0x00, 0x00, 0x3F, 0xF8, 0x00, 0x00, 0x00, 0x00, 0x00,
                0x00, 0x40, 0x50, 0x40, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x04,
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x3F, 0x00, 0x00, 0x00, 0x3F,
                0x00, 0x00, 0x00, 0x3F, 0x00, 0x00, 0x00, 0x3E, 0x99, 0x99, 0x9A,
                0x3E, 0x99, 0x99, 0x9A, 0x3E, 0x99, 0x99, 0x9A, 0x1E, 0x00,
            ]
        );
        let (got, used) = LevelParticles::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // 组帧：包号 0x30。
        let mut pkt = Vec::new();
        encode_level_particles_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_LEVEL_PARTICLES_S2C_ID);
        assert_eq!(LevelParticles::decode_body(&pkt[n + m..]).unwrap().0, v);
    }

    #[test]
    fn level_particles_dust_and_none_roundtrip() {
        // dust(21)：Int 红 + Float 1.0；count 10；双 bool true/false。
        let mut v = LevelParticles::uniform(
            PARTICLE_DUST,
            ParticleData::Dust { color: 0xFF0000, scale: 1.0 },
            (0.0, 64.0, 0.0),
            (0.0, 0.0, 0.0),
            0.0,
            10,
        );
        v.override_limiter = true;
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(
            body,
            vec![
                0x15, // particle 21
                0x00, 0xFF, 0x00, 0x00, // color
                0x3F, 0x80, 0x00, 0x00, // scale 1.0
                0x01, 0x00, // override=true, always=false
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // x 0.0
                0x40, 0x50, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // y 64.0
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // z 0.0
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                0x00, // offset×3 + speed×3 全 0
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                0x00, // (接上，共 24B)
                0x0A, 0x00, // count 10 + rand 0
            ]
        );
        assert_eq!(body.len(), 61);
        let (got, used) = LevelParticles::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // transition(22) + 无参数型 poof(69) roundtrip。
        let t = LevelParticles::uniform(
            PARTICLE_DUST_COLOR_TRANSITION,
            ParticleData::DustTransition { from_color: 0xFF0000, to_color: 0x00FF00, scale: 2.0 },
            (0.0, 0.0, 0.0),
            (1.0, 1.0, 1.0),
            0.1,
            5,
        );
        let mut tb = Vec::new();
        t.encode_body(&mut tb);
        assert_eq!(LevelParticles::decode_body(&tb).unwrap().0, t);
        let n = LevelParticles::uniform(69, ParticleData::None, (0.0, 0.0, 0.0), (0.0, 0.0, 0.0), 0.0, 1);
        let mut nb = Vec::new();
        n.encode_body(&mut nb);
        // None 型 data 零字节：id 后直接跟双 bool。
        assert_eq!(&nb[0..3], &[69, 0x00, 0x00]);
        assert_eq!(LevelParticles::decode_body(&nb).unwrap().0, n);
    }

    #[test]
    fn level_particles_rejects_unknown_unimplemented_and_truncation() {
        let good = LevelParticles::uniform(
            PARTICLE_BLOCK,
            ParticleData::BlockState { state: 9 },
            (1.5, 65.0, -2.5),
            (0.5, 0.5, 0.5),
            0.3,
            30,
        );
        let mut body = Vec::new();
        good.encode_body(&mut body);
        for cut in 1..body.len() {
            assert!(LevelParticles::decode_body(&body[..cut]).is_err(), "cut {cut}");
        }
        assert!(LevelParticles::decode_body(&[]).is_err());
        // 未知 id（128 / 负数）整包拒绝（无法定界 data）。
        for bad_id in [128, 1000, -1] {
            let mut b = Vec::new();
            crate::write_varint(bad_id, &mut b);
            assert!(LevelParticles::decode_body(&b).is_err(), "particle {bad_id}");
        }
        // P119 十五型已实现：仅 id 本身（data 全截断）必拒绝；
        // 完整往返/金标准见 level_particles_complex_* 测试。
        for implemented in [7, 8, 9, 10, 15, 23, 28, 46, 48, 52, 56, 57, 58, 59, 115] {
            let mut b = Vec::new();
            crate::write_varint(implemented, &mut b);
            assert!(
                LevelParticles::decode_body(&b).is_err(),
                "particle {implemented} truncated data must be rejected"
            );
        }
        // block 系负 blockstate 拒绝；dust 截断拒绝。
        let mut neg_state = vec![PARTICLE_BLOCK as u8];
        crate::write_varint(-5, &mut neg_state);
        assert!(LevelParticles::decode_body(&neg_state).is_err());
        let mut cut_dust = vec![PARTICLE_DUST as u8];
        cut_dust.extend_from_slice(&[0x00, 0xFF]);
        assert!(LevelParticles::decode_body(&cut_dust).is_err());
        // 负 count / 越界 randomization(3) 拒绝（包尾两 VarInt）。
        // count=-1 的 VarInt 编码是 FF FF FF FF 0F（5B），随后 rand=0。
        let mut bad_count = body[..body.len() - 2].to_vec();
        bad_count.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF, 0x0F, 0x00]);
        assert!(LevelParticles::decode_body(&bad_count).is_err(), "negative count");
        let mut bad_rand = body.clone();
        *bad_rand.last_mut().unwrap() = 0x03;
        assert!(LevelParticles::decode_body(&bad_rand).is_err(), "randomization 3");
        // 非 0/1 bool 拒绝。
        let mut bad_bool = body.clone();
        bad_bool[2] = 0x02;
        assert!(LevelParticles::decode_body(&bad_bool).is_err());
    }

    #[test]
    fn level_particles_complex_ids_match_pumpkin_26_3_registry() {
        // Pumpkin 生成表（assets/particles.json 枚举序）= 26.3 提取表 id；
        // wiki 26.2 计数在 tinted_leaves(46) 起落后 3（见模块头对照表）。
        assert_eq!(
            [
                PARTICLE_GEYSER,
                PARTICLE_GEYSER_BASE,
                PARTICLE_GEYSER_POOF,
                PARTICLE_GEYSER_PLUME,
                PARTICLE_DRAGON_BREATH,
                PARTICLE_EFFECT,
                PARTICLE_ENTITY_EFFECT,
                PARTICLE_TINTED_LEAVES,
                PARTICLE_SCULK_CHARGE,
                PARTICLE_FLASH,
                PARTICLE_INSTANT_EFFECT,
                PARTICLE_ITEM,
                PARTICLE_VIBRATION,
                PARTICLE_TRAIL,
                PARTICLE_SHRIEK,
            ],
            [7, 8, 9, 10, 15, 23, 28, 46, 48, 52, 56, 57, 58, 59, 115]
        );
    }

    #[test]
    fn level_particles_trail_body_is_byte_exact() {
        // trail(59)：target(1,2,3) Double×3 + color 0x112233 Int + duration 20 VarInt。
        let v = LevelParticles::uniform(
            PARTICLE_TRAIL,
            ParticleData::Trail { target: (1.0, 2.0, 3.0), color: 0x112233, duration: 20 },
            (0.0, 64.0, 0.0),
            (0.0, 0.0, 0.0),
            0.0,
            1,
        );
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let mut want = vec![59u8];
        for d in [1.0f64, 2.0, 3.0] {
            want.extend_from_slice(&d.to_be_bytes());
        }
        want.extend_from_slice(&0x112233i32.to_be_bytes());
        want.push(20);
        want.extend_from_slice(&[0x00, 0x00]); // 双 bool
        want.extend_from_slice(&0.0f64.to_be_bytes());
        want.extend_from_slice(&64.0f64.to_be_bytes());
        want.extend_from_slice(&0.0f64.to_be_bytes());
        want.extend_from_slice(&[0x00; 24]); // offset×3 + speed×3
        want.extend_from_slice(&[0x01, 0x00]); // count + rand
        assert_eq!(body, want);
        let (got, used) = LevelParticles::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
    }

    #[test]
    fn level_particles_vibration_block_and_entity_byte_exact() {
        // block 源：VarInt 0 + packed Position(1,64,-1) + ticks 7。
        // packed 与 LevelEvent 测试同向量：0x0000007F_FFF0_40。
        let v = LevelParticles::uniform(
            PARTICLE_VIBRATION,
            ParticleData::Vibration {
                source: VibrationSource::Block { x: 1, y: 64, z: -1 },
                ticks: 7,
            },
            (0.0, 0.0, 0.0),
            (0.0, 0.0, 0.0),
            0.0,
            1,
        );
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(
            &body[0..11],
            &[58, 0x00, 0x00, 0x00, 0x00, 0x7F, 0xFF, 0xFF, 0xF0, 0x40, 0x07]
        );
        assert_eq!(LevelParticles::decode_body(&body).unwrap().0, v);
        // entity 源：VarInt 1 + VarInt entity 42 + Float 1.62 + ticks 0。
        let e = LevelParticles::uniform(
            PARTICLE_VIBRATION,
            ParticleData::Vibration {
                source: VibrationSource::Entity { entity_id: 42, eye_height: 1.62 },
                ticks: 0,
            },
            (0.0, 0.0, 0.0),
            (0.0, 0.0, 0.0),
            0.0,
            3,
        );
        let mut eb = Vec::new();
        e.encode_body(&mut eb);
        assert_eq!(&eb[0..3], &[58, 0x01, 0x2A]);
        assert_eq!(&eb[3..7], &1.62f32.to_be_bytes());
        assert_eq!(eb[7], 0x00);
        assert_eq!(LevelParticles::decode_body(&eb).unwrap().0, e);
    }

    #[test]
    fn level_particles_item_template_order_byte_exact() {
        // item(57)：ItemStackTemplate 序 item VarInt(55=dirt) + count VarInt(1)
        // + added 0 + removed 0。此序与库存 Slot（count 在前）不同，
        // 以 vanilla 26.3 ItemParticleOption 真值为准（见模块头分歧注）。
        let v = LevelParticles::uniform(
            PARTICLE_ITEM,
            ParticleData::Item { item_id: 55, count: 1 },
            (0.0, 0.0, 0.0),
            (0.0, 0.0, 0.0),
            0.0,
            2,
        );
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(&body[0..5], &[57, 55, 0x01, 0x00, 0x00]);
        assert_eq!(LevelParticles::decode_body(&body).unwrap().0, v);
    }

    #[test]
    fn level_particles_complex_roundtrip_all_types() {
        let cases: Vec<(i32, ParticleData)> = vec![
            (PARTICLE_GEYSER, ParticleData::Geyser { water_blocks: 3 }),
            (PARTICLE_GEYSER_PLUME, ParticleData::Geyser { water_blocks: 1 }),
            (
                PARTICLE_GEYSER_BASE,
                ParticleData::GeyserBase { water_blocks: 2, burst_impulse_base: 0.5 },
            ),
            (
                PARTICLE_GEYSER_POOF,
                ParticleData::GeyserBase { water_blocks: 4, burst_impulse_base: 1.25 },
            ),
            (PARTICLE_DRAGON_BREATH, ParticleData::Power { power: 1.5 }),
            (PARTICLE_EFFECT, ParticleData::Spell { color: 0xFF0000, power: 2.0 }),
            (PARTICLE_INSTANT_EFFECT, ParticleData::Spell { color: -1, power: 0.5 }),
            (PARTICLE_ENTITY_EFFECT, ParticleData::Color { color: -65536 }),
            (PARTICLE_TINTED_LEAVES, ParticleData::Color { color: 0x7F00FF00_u32 as i32 }),
            (PARTICLE_FLASH, ParticleData::Color { color: 0xFFFFFF }),
            (PARTICLE_SCULK_CHARGE, ParticleData::SculkCharge { roll: 0.75 }),
            (PARTICLE_SHRIEK, ParticleData::Shriek { delay: 30 }),
            (PARTICLE_ITEM, ParticleData::Item { item_id: 1, count: 99 }),
            (
                PARTICLE_TRAIL,
                ParticleData::Trail { target: (-1.5, 65.0, 2.5), color: 0xABCDEF, duration: 100 },
            ),
        ];
        for (id, data) in cases {
            let v =
                LevelParticles::uniform(id, data, (1.0, 64.0, -2.0), (0.1, 0.2, 0.3), 0.05, 4);
            let mut body = Vec::new();
            v.encode_body(&mut body);
            let (got, used) = LevelParticles::decode_body(&body).unwrap();
            assert_eq!(used, body.len(), "particle {id}");
            assert_eq!(got, v, "particle {id}");
        }
    }

    #[test]
    fn level_particles_complex_rejects_bad_values() {
        // trail 负 duration / vibration 负 ticks 与未知源型 / item count=0、
        // item 非空 patch / shriek 负 delay 一律拒绝（手工拼 data 段 + 合法尾巴）。
        let tail = |data: &[u8], id: i32| -> Vec<u8> {
            let mut b = Vec::new();
            crate::write_varint(id, &mut b);
            b.extend_from_slice(data);
            // 双 bool + pos×3 + offset/speed×6 全 0 + count 1 + rand 0。
            b.extend_from_slice(&[0x00; 2 + 24 + 24]);
            b.extend_from_slice(&[0x01, 0x00]);
            b
        };
        let mut d = Vec::new();
        for f in [0.0f64; 3] {
            d.extend_from_slice(&f.to_be_bytes());
        }
        d.extend_from_slice(&0i32.to_be_bytes());
        crate::write_varint(-1, &mut d);
        assert!(LevelParticles::decode_body(&tail(&d, PARTICLE_TRAIL)).is_err(), "trail neg duration");
        // vibration 未知源型 2。
        assert!(LevelParticles::decode_body(&tail(&[0x02], PARTICLE_VIBRATION)).is_err(), "bad source");
        // vibration block 源负 ticks。
        let mut vb = vec![0x00];
        vb.extend_from_slice(&0i64.to_be_bytes());
        crate::write_varint(-3, &mut vb);
        assert!(LevelParticles::decode_body(&tail(&vb, PARTICLE_VIBRATION)).is_err(), "neg ticks");
        // item count=0。
        assert!(
            LevelParticles::decode_body(&tail(&[1, 0, 0, 0], PARTICLE_ITEM)).is_err(),
            "item count 0"
        );
        // item 非空 patch（added=1）。
        assert!(
            LevelParticles::decode_body(&tail(&[1, 1, 1, 0], PARTICLE_ITEM)).is_err(),
            "item non-empty patch"
        );
        // shriek 负 delay。
        let mut sd = Vec::new();
        crate::write_varint(-1, &mut sd);
        assert!(LevelParticles::decode_body(&tail(&sd, PARTICLE_SHRIEK)).is_err(), "neg delay");
    }
}
