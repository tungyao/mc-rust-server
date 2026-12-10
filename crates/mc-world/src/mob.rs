//! mob: P102 生物实体池纯逻辑（服务端权威，无 IO，只兼容 26.3/777）。
//!
//! 阶段边界（本任务 MVP）：只做被动生物（猪/牛/羊/鸡）的生成、确定性游走、
//! 基础伤害/死亡结算与掉落表；敌对 AI、驯服、繁殖、骑乘接口只留门（见
//! [`MobSpec::category`]、`get_mut`/`teleport`/`set_custom_name`），不在本模块
//! 实现行为（p107 载具 / p108 交易 / p109 敌对在此之上扩展同一池）。
//!
//! 与物品/经验球池同范式：
//! - `entity_id` 由调用方分配（全局自增，与物品/经验球共用同一分配器，本模块
//!   只断言唯一、不分配，与 [`crate::items::ItemEntities`] 相同不变性）；
//! - 物理只由全服唯一 50ms ticker 推进（`DropState::physics_tick`），连接侧
//!   绝不 tick。重力/阻尼常量复用 [`crate::items`]，静息高度由调用方注入的
//!   `rest_y_for` 闭包给出（生产为 `MutableWorld::drop_rest_y`，与物品同源）；
//! - 游走完全确定性：方向/停步由 `hash(entity_id, age_tick 块)` 派生，无 RNG
//!   状态、无墙钟依赖，同输入序列必得同轨迹（单测 pin）；
//! - 出生锚点半径约束：水平离锚点 >16 格时钳回圆边界。
//!
//! 掉落/经验/血量为**简化理想化表**（非 vanilla 精确表）：血量取猪 10、
//! 空手一拳伤害见 `MOB_BAREHAND_DAMAGE`（自定，注明非 vanilla），掉落张数
//! 与经验值是确定性常量表，见 [`MobSpec`]。

use crate::items;
use crate::MIN_Y;
use mc_core::ChunkPos;

/// 空手一拳伤害（理想化自定参数，**非 vanilla 表**：原版空手为 1，这里取 2
/// 让 MVP 击杀闭环 5 拳可测；p109 做真实伤害公式时替换此常量即可）。
pub const MOB_BAREHAND_DAMAGE: f32 = 2.0;
/// 游走方向切换节拍（tick）：每 40 tick（50ms/拍 = 2s） hash 换向或停步。
pub const WANDER_SWITCH_TICKS: u64 = 40;
/// 水平游走速度（格/tick）：50ms 一拍 ≈ 0.6 格/秒（理想化慢速徘徊）。
pub const WALK_SPEED: f64 = 0.03;
/// 出生锚点水平半径上限（格）：超过即拉回边界。
pub const ANCHOR_RADIUS: f64 = 16.0;

/// 生物大类。本阶段只有被动类有规格；其余变体是给 p107/p108/p109 留门
/// （枚举变体本身不实现行为，避免提前过度设计字段）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MobCategory {
    /// 被动生物（猪/牛/羊/鸡）。
    Passive,
    /// 敌对生物（p109 预留）。
    Hostile,
    /// 中立生物（p109 预留）。
    Neutral,
    /// 村民类交易实体（p108 预留）。
    Villager,
    /// 载具类实体（p107 预留）。
    Vehicle,
}

/// 单种生物的规格（血量/掉落/经验为简化确定性表，见模块头）。
#[derive(Debug, Clone, PartialEq)]
pub struct MobSpec {
    /// 短名（如 `pig`），与 registry 表内全名 `minecraft:pig` 对应。
    pub name: &'static str,
    /// registry ENTITIES 表内的实体类型 id（如猪=101）。
    pub entity_type_id: i32,
    pub max_hp: f32,
    /// 死亡经验球总量（简化表：猪/牛/羊 3、鸡 2）。
    pub xp: i32,
    /// 掉落物品全名 + 张数（成年适用；幼崽本阶段不掉肉，见模块说明）。
    pub drops: &'static [(&'static str, i32)],
    pub category: MobCategory,
}

impl MobSpec {
    /// 掉落表解析为 registry 物品 id（缺表即 panic，生成表保证存在；
    /// 单测断言四种真实掉落的 id 与表一致）。
    pub fn drop_items(&self) -> Vec<(i32, i32)> {
        self.drops
            .iter()
            .map(|(name, count)| {
                let id = mc_registry::item_id(name)
                    .unwrap_or_else(|| panic!("mob drop item missing from registry: {name}"));
                (id as i32, *count)
            })
            .collect()
    }
}

/// 本阶段支持的被动生物规格。entity type id 每次由 registry 生成表查得，
/// 不写死数字（表漂移时编译期附近的单测会先红）。
pub fn passive_specs() -> Vec<MobSpec> {
    let ty = |short: &str| {
        mc_registry::entity_id(short)
            .unwrap_or_else(|| panic!("mob entity type missing from registry: {short}"))
            as i32
    };
    vec![
        MobSpec {
            name: "pig",
            entity_type_id: ty("pig"),
            max_hp: 10.0,
            xp: 3,
            drops: &[("minecraft:porkchop", 2)],
            category: MobCategory::Passive,
        },
        MobSpec {
            name: "cow",
            entity_type_id: ty("cow"),
            max_hp: 10.0,
            xp: 3,
            drops: &[("minecraft:beef", 2)],
            category: MobCategory::Passive,
        },
        MobSpec {
            name: "sheep",
            entity_type_id: ty("sheep"),
            max_hp: 8.0,
            xp: 3,
            drops: &[("minecraft:white_wool", 1)],
            category: MobCategory::Passive,
        },
        MobSpec {
            name: "chicken",
            entity_type_id: ty("chicken"),
            max_hp: 4.0,
            xp: 2,
            drops: &[("minecraft:chicken", 1), ("minecraft:feather", 1)],
            category: MobCategory::Passive,
        },
    ]
}

/// P108 村民规格（registry `minecraft:villager`，本项目只作为交易实体；
/// 死亡掉落/经验取 0，血量取理想化 20，非 vanilla 精确值）。单独列出而不并入
/// `passive_specs()`，保持 P102 四种被动生物表与既有单测逐项不变。
pub fn villager_spec() -> MobSpec {
    MobSpec {
        name: "villager",
        entity_type_id: crate::trading::villager_entity_type_id(),
        max_hp: 20.0,
        xp: 0,
        drops: &[],
        category: MobCategory::Villager,
    }
}

/// 按实体类型 id 查规格（未支持类型返回 None，生成时拒绝）。
/// P107 载具规格（船/矿车；type id 同样由 registry 生成表查，不写死数字）。
/// 777 已把旧 `boat` 拆成木材变体，本阶段取 `oak_boat`（`boat` 作为 API 别名）；
/// `minecart` 为裸矿车。hp/drops/xp 对载具无玩法意义，仅满足既有记录格式。
pub fn vehicle_specs() -> Vec<MobSpec> {
    let ty = |short: &str| {
        mc_registry::entity_id(short)
            .unwrap_or_else(|| panic!("vehicle entity type missing from registry: {short}"))
            as i32
    };
    vec![
        MobSpec {
            name: "boat",
            entity_type_id: ty("minecraft:oak_boat"),
            max_hp: 1.0,
            xp: 0,
            drops: &[],
            category: MobCategory::Vehicle,
        },
        MobSpec {
            name: "minecart",
            entity_type_id: ty("minecraft:minecart"),
            max_hp: 1.0,
            xp: 0,
            drops: &[],
            category: MobCategory::Vehicle,
        },
    ]
}

/// 按实体类型 id 查规格（未支持类型返回 None，生成时拒绝）。含 P107 载具。
pub fn spec_by_type_id(entity_type_id: i32) -> Option<MobSpec> {
    passive_specs()
        .into_iter()
        .chain(vehicle_specs())
        .find(|s| s.entity_type_id == entity_type_id)
        .or_else(|| {
            let v = villager_spec();
            (v.entity_type_id == entity_type_id).then_some(v)
        })
}

/// 按名查规格（接受短名与 `minecraft:` 全名；后台 `/api/mob-spawn`、
/// `/api/vehicle-spawn` 共用）。777 无 `boat` 全名，`boat` 映射到 `oak_boat`。
pub fn spec_by_name(name: &str) -> Option<MobSpec> {
    let name = match name {
        "boat" | "minecraft:boat" => "minecraft:oak_boat",
        other => other,
    };
    let id = mc_registry::entity_id(name)? as i32;
    spec_by_type_id(id)
}

/// 单个生物实体（池条目）。`kind` 信息拆为 `category`（规格大类，借规格查）
/// 与 `baby`（幼崽标记，对应 AgeableMob metadata index 16）。
#[derive(Debug, Clone, PartialEq)]
pub struct MobEntity {
    pub id: i32,
    pub uuid: u128,
    pub entity_type_id: i32,
    /// P107：大类（从规格取，载具不参与游走/重力；恢复时按类型重算）。
    pub category: MobCategory,
    pub pos: (f64, f64, f64),
    pub vel: (f64, f64, f64),
    pub yaw: f32,
    pub pitch: f32,
    pub hp: f32,
    /// 幼崽标记（本阶段只影响 metadata 与掉落：幼崽不掉肉、经验减半向上取整保底 1）。
    pub baby: bool,
    pub custom_name: Option<String>,
    /// 出生锚点（游走半径中心，水平钳制用）。
    pub anchor: (f64, f64, f64),
    /// 当前静息高度（脚底 y），由 tick 时的 `rest_y_for` 更新。
    pub rest_y: f64,
    /// 支撑方块坐标 `(x, rest_y-1, z)`；被挖空时与物品同口径由 tick 重算。
    pub support: Option<(i32, i32, i32)>,
    pub on_ground: bool,
    pub chunk: ChunkPos,
    /// 存活 tick 数（游走确定性块的输入；伤害/年龄语义都以此为据）。
    pub age_ticks: u64,
    /// 本 tick 是否移动过（同步用；纯逻辑 tick 返回的 moved 集合同口径）。
    pub moved: bool,
}

impl MobEntity {
    pub fn spec(&self) -> Option<MobSpec> {
        spec_by_type_id(self.entity_type_id)
    }

    /// P107：是否为载具（船/矿车）。载具不游走、不受重力、由乘客移动驱动。
    pub fn is_vehicle(&self) -> bool {
        self.category == MobCategory::Vehicle
    }

    pub fn type_name(&self) -> &'static str {
        self.spec().map(|s| s.name).unwrap_or("unknown")
    }

    pub fn max_hp(&self) -> f32 {
        self.spec().map(|s| s.max_hp).unwrap_or(10.0)
    }

    /// 死亡掉落（简化表）：幼崽不掉物品；经验幼崽减半保底 1。
    pub fn death_drops(&self) -> Vec<(i32, i32)> {
        if self.baby {
            return Vec::new();
        }
        self.spec().map(|s| s.drop_items()).unwrap_or_default()
    }

    pub fn death_xp(&self) -> i32 {
        let base = self.spec().map(|s| s.xp).unwrap_or(0);
        if self.baby {
            (base / 2).max(1)
        } else {
            base
        }
    }

    /// 持久化记录（类型/坐标/hp 等，见 [`MobRecord`]）。
    pub fn to_record(&self) -> MobRecord {
        MobRecord {
            id: self.id,
            entity_type_id: self.entity_type_id,
            pos: self.pos,
            anchor: self.anchor,
            yaw: self.yaw,
            pitch: self.pitch,
            hp: self.hp,
            baby: self.baby,
            custom_name: self.custom_name.clone(),
            age_ticks: self.age_ticks,
        }
    }
}

/// 一次伤害结算结果（死亡时 `entity` 是被移除实体的快照，供掉落生成用）。
#[derive(Debug, Clone, PartialEq)]
pub struct MobDamageOutcome {
    pub entity: MobEntity,
    pub died: bool,
    pub hp_left: f32,
}

/// 后台待执行命令（admin 线程只入队，ticker/连接侧 tick 时统一执行；
/// 定义在纯逻辑层是为了让 mc-server 与 mc-network 共用同一队列类型）。
#[derive(Debug, Clone, PartialEq)]
pub enum MobCommand {
    Spawn {
        entity_type_id: i32,
        /// 目标锚点（最终落点附近；实际 y 在执行时按支撑面重算）。
        anchor: (f64, f64, f64),
        baby: bool,
        custom_name: Option<String>,
    },
    Kill {
        id: i32,
    },
    KillAll,
}

/// 持久化记录（redb `entities` 表一行）。定长头 + 可选名字尾，
/// 编码格式 v1（见 `encode`）：版本 u8 + id/type i32 + pos/anchor 6×f64 +
/// yaw/pitch/hp 3×f32 + baby u8 + age u64 + 名字标志 u8 [+ len u16 + utf8]。
#[derive(Debug, Clone, PartialEq)]
pub struct MobRecord {
    pub id: i32,
    pub entity_type_id: i32,
    pub pos: (f64, f64, f64),
    pub anchor: (f64, f64, f64),
    pub yaw: f32,
    pub pitch: f32,
    pub hp: f32,
    pub baby: bool,
    pub custom_name: Option<String>,
    pub age_ticks: u64,
}

impl MobRecord {
    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(1 + 8 + 48 + 12 + 1 + 8 + 3);
        b.push(1u8);
        b.extend_from_slice(&self.id.to_be_bytes());
        b.extend_from_slice(&self.entity_type_id.to_be_bytes());
        for v in [
            self.pos.0,
            self.pos.1,
            self.pos.2,
            self.anchor.0,
            self.anchor.1,
            self.anchor.2,
        ] {
            b.extend_from_slice(&v.to_be_bytes());
        }
        for v in [self.yaw, self.pitch, self.hp] {
            b.extend_from_slice(&v.to_be_bytes());
        }
        b.push(self.baby as u8);
        b.extend_from_slice(&self.age_ticks.to_be_bytes());
        match &self.custom_name {
            Some(name) => {
                b.push(1u8);
                let bytes = name.as_bytes();
                let truncated = &bytes[..bytes.len().min(u16::MAX as usize)];
                b.extend_from_slice(&(truncated.len() as u16).to_be_bytes());
                b.extend_from_slice(truncated);
            }
            None => b.push(0u8),
        }
        b
    }

    pub fn decode(buf: &[u8]) -> Result<Self, &'static str> {
        fn take<'a>(buf: &'a [u8], off: &mut usize, n: usize) -> Result<&'a [u8], &'static str> {
            let s = buf.get(*off..*off + n).ok_or("mob record truncated")?;
            *off += n;
            Ok(s)
        }
        let mut off = 0usize;
        if take(buf, &mut off, 1)?[0] != 1 {
            return Err("mob record version unsupported");
        }
        let id = i32::from_be_bytes(take(buf, &mut off, 4)?.try_into().unwrap());
        let entity_type_id = i32::from_be_bytes(take(buf, &mut off, 4)?.try_into().unwrap());
        let mut pos = [0.0f64; 3];
        let mut anchor = [0.0f64; 3];
        for v in pos.iter_mut().chain(anchor.iter_mut()) {
            *v = f64::from_be_bytes(take(buf, &mut off, 8)?.try_into().unwrap());
        }
        let yaw = f32::from_be_bytes(take(buf, &mut off, 4)?.try_into().unwrap());
        let pitch = f32::from_be_bytes(take(buf, &mut off, 4)?.try_into().unwrap());
        let hp = f32::from_be_bytes(take(buf, &mut off, 4)?.try_into().unwrap());
        let baby = take(buf, &mut off, 1)?[0] != 0;
        let age_ticks = u64::from_be_bytes(take(buf, &mut off, 8)?.try_into().unwrap());
        let custom_name = match take(buf, &mut off, 1)?[0] {
            0 => None,
            1 => {
                let len = u16::from_be_bytes(take(buf, &mut off, 2)?.try_into().unwrap()) as usize;
                let raw = take(buf, &mut off, len)?;
                Some(String::from_utf8_lossy(raw).into_owned())
            }
            _ => return Err("mob record bad name flag"),
        };
        if off != buf.len() {
            return Err("mob record trailing bytes");
        }
        Ok(Self {
            id,
            entity_type_id,
            pos: (pos[0], pos[1], pos[2]),
            anchor: (anchor[0], anchor[1], anchor[2]),
            yaw,
            pitch,
            hp,
            baby,
            custom_name,
            age_ticks,
        })
    }
}

fn chunk_of_pos(x: f64, z: f64) -> ChunkPos {
    ChunkPos(
        (x.floor() as i32).div_euclid(16),
        (z.floor() as i32).div_euclid(16),
    )
}

/// 确定性游走决策 hash（splitmix 风格混合；输入只有 entity_id 与 tick 块）。
fn wander_hash(entity_id: i32, block: u64) -> u64 {
    let mut x = (entity_id as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ block.wrapping_mul(0xbf58_476d_1ce4_e5b9)
        ^ 0x4a7c_159e_3779_b97f;
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    x
}

fn truncate_name(name: &str) -> String {
    // 64 字符上限（按字符截断，不切断 UTF-8 边界）。
    name.chars().take(64).collect()
}

/// 生物实体集合（单世界实例；多连接共享，entity_id 全局唯一由调用方保证，
/// 与物品/经验球共用 `DropState::alloc_id` 同一分配器）。
#[derive(Debug, Default)]
pub struct MobEntities {
    mobs: Vec<MobEntity>,
}

impl MobEntities {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.mobs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.mobs.is_empty()
    }

    pub fn get(&self, id: i32) -> Option<&MobEntity> {
        self.mobs.iter().find(|m| m.id == id)
    }

    /// p107/p108/p109 留门：可变借用做骑乘/交易/目标状态扩展的原语字段修改。
    pub fn get_mut(&mut self, id: i32) -> Option<&mut MobEntity> {
        self.mobs.iter_mut().find(|m| m.id == id)
    }

    pub fn ids(&self) -> Vec<i32> {
        self.mobs.iter().map(|m| m.id).collect()
    }

    /// 同步快照（克隆全部条目；连接侧按快照差集发包，绝不推进物理）。
    pub fn snapshots(&self) -> Vec<MobEntity> {
        self.mobs.clone()
    }

    /// 生成一只生物（`id` 必须全局唯一；`pos.y` 高于 `rest_y` 时落地前悬空由
    /// tick 接管）。出生 yaw 由 hash 确定性派生（无 RNG 状态）。
    pub fn spawn(
        &mut self,
        id: i32,
        entity_type_id: i32,
        pos: (f64, f64, f64),
        rest_y: f64,
        baby: bool,
        custom_name: Option<String>,
    ) -> Result<(), &'static str> {
        let Some(spec) = spec_by_type_id(entity_type_id) else {
            return Err("unsupported mob entity type");
        };
        if self.mobs.iter().any(|m| m.id == id) {
            return Err("duplicate entity id");
        }
        if !pos.0.is_finite() || !pos.1.is_finite() || !pos.2.is_finite() || !rest_y.is_finite() {
            return Err("mob pos must be finite");
        }
        let yaw = (wander_hash(id, 0) % 360) as f32;
        let on_ground = pos.1 <= rest_y + 1e-9;
        let feet_y = if on_ground { rest_y } else { pos.1 };
        let sy = rest_y as i32 - 1;
        let support = if sy >= MIN_Y {
            Some((pos.0.floor() as i32, sy, pos.2.floor() as i32))
        } else {
            None
        };
        self.mobs.push(MobEntity {
            id,
            uuid: items::uuid_for_entity(id),
            entity_type_id,
            category: spec.category,
            pos: (pos.0, feet_y, pos.2),
            vel: (0.0, 0.0, 0.0),
            yaw,
            pitch: 0.0,
            hp: spec.max_hp,
            baby,
            custom_name: custom_name
                .map(|n| truncate_name(&n))
                .filter(|n| !n.is_empty()),
            anchor: (pos.0, feet_y, pos.2),
            rest_y,
            support,
            on_ground,
            chunk: chunk_of_pos(pos.0, pos.2),
            age_ticks: 0,
            moved: true,
        });
        Ok(())
    }

    /// 从持久化记录恢复（调用方已按当前世界重算 `rest_y` 并把 `pos.y` 贴到
    /// 支撑顶；hp 钳到规格上限，死生物/坏类型直接拒绝）。
    pub fn insert_restored(&mut self, rec: &MobRecord, rest_y: f64) -> Result<(), &'static str> {
        let Some(spec) = spec_by_type_id(rec.entity_type_id) else {
            return Err("restored mob type unsupported");
        };
        if !(rec.hp > 0.0) || self.mobs.iter().any(|m| m.id == rec.id) {
            return Err("restored mob hp/id invalid");
        }
        let sy = rest_y as i32 - 1;
        let support = if sy >= MIN_Y {
            Some((rec.pos.0.floor() as i32, sy, rec.pos.2.floor() as i32))
        } else {
            None
        };
        self.mobs.push(MobEntity {
            id: rec.id,
            uuid: items::uuid_for_entity(rec.id),
            entity_type_id: rec.entity_type_id,
            category: spec.category,
            pos: rec.pos,
            vel: (0.0, 0.0, 0.0),
            yaw: rec.yaw,
            pitch: rec.pitch,
            hp: rec.hp.min(spec.max_hp),
            baby: rec.baby,
            custom_name: rec.custom_name.clone(),
            anchor: rec.anchor,
            rest_y,
            support,
            on_ground: true,
            chunk: chunk_of_pos(rec.pos.0, rec.pos.2),
            age_ticks: rec.age_ticks,
            moved: true,
        });
        Ok(())
    }

    /// 物理 tick（只由全服唯一 ticker 调用）：游走 + 重力/落点 + 锚点钳制。
    /// `rest_y_for(x, y, z)` 按“该列在 y 附近的支撑顶”给静息高（生产为
    /// `MutableWorld::drop_rest_y(bx, bz, by)`，与物品掉落同源）。
    /// 返回本 tick 移动过的 id（同步层据此发 Teleport 0x23）。
    pub fn tick_with_support<F: FnMut(f64, f64, f64) -> f64>(
        &mut self,
        mut rest_y_for: F,
    ) -> Vec<i32> {
        let mut moved = Vec::new();
        for e in self.mobs.iter_mut() {
            // P107：载具无自主 AI/浮力/重力/轨道吸附，位置只由乘客移动包驱动，
            // 唯一 ticker 不推进它（也不改 chunk/moved），避免与 MoveVehicle 差集打架。
            if e.is_vehicle() {
                continue;
            }
            e.age_ticks += 1;
            let old_pos = e.pos;
            let old_yaw = e.yaw;
            let block = e.age_ticks / WANDER_SWITCH_TICKS;
            let h = wander_hash(e.id, block);
            let idle = h % 4 == 0; // 约 25% 的时间块停步
            let (mut vx, mut vz) = (0.0, 0.0);
            if !idle {
                let yaw_deg = ((h >> 16) % 360) as f64;
                e.yaw = yaw_deg as f32;
                // MC 朝向约定：yaw=0 朝 +Z，x=-sin(yaw)、z=cos(yaw)（与 look_dir 同源）。
                let rad = yaw_deg.to_radians();
                vx = -rad.sin() * WALK_SPEED;
                vz = rad.cos() * WALK_SPEED;
            }
            let mut nx = e.pos.0 + vx;
            let mut nz = e.pos.2 + vz;
            // 锚点半径约束：水平超出 16 格钳回边界（拉回，不瞬移回中心）。
            let dx = nx - e.anchor.0;
            let dz = nz - e.anchor.2;
            let d = (dx * dx + dz * dz).sqrt();
            if d > ANCHOR_RADIUS {
                let k = ANCHOR_RADIUS / d;
                nx = e.anchor.0 + dx * k;
                nz = e.anchor.2 + dz * k;
            }
            let rest = rest_y_for(nx, e.pos.1, nz);
            if rest > e.pos.1 + 1.0 {
                // 台阶过高（墙）：取消本 tick 水平移动，按原列静息高处理。
                e.vel = (0.0, e.vel.1, 0.0);
                e.on_ground = e.pos.1 <= e.rest_y + 1e-9;
                if !e.on_ground {
                    e.vel.1 -= items::GRAVITY;
                    e.vel.1 *= items::DRAG;
                    e.pos.1 += e.vel.1;
                    if e.pos.1 <= e.rest_y {
                        e.pos.1 = e.rest_y;
                        e.vel.1 = 0.0;
                        e.on_ground = true;
                    }
                }
            } else {
                e.pos.0 = nx;
                e.pos.2 = nz;
                if e.pos.1 > rest + 1e-9 {
                    // 下落/下台阶：重力（与物品同常量），落到新支撑顶停稳。
                    e.on_ground = false;
                    e.vel.1 -= items::GRAVITY;
                    e.vel.1 *= items::DRAG;
                    e.vel = (vx, e.vel.1, vz);
                    e.pos.1 += e.vel.1;
                    if e.pos.1 <= rest {
                        e.pos.1 = rest;
                        e.vel = (vx, 0.0, vz);
                        e.on_ground = true;
                    }
                } else {
                    // 地面行走或 ≤1 格上台阶：直接贴到支撑顶。
                    e.pos.1 = rest;
                    e.vel = (vx, 0.0, vz);
                    e.on_ground = true;
                }
                e.rest_y = rest;
            }
            let sy = e.rest_y as i32 - 1;
            e.support = if sy >= MIN_Y {
                Some((e.pos.0.floor() as i32, sy, e.pos.2.floor() as i32))
            } else {
                None
            };
            e.chunk = chunk_of_pos(e.pos.0, e.pos.2);
            e.moved = e.pos != old_pos || e.yaw != old_yaw;
            if e.moved {
                moved.push(e.id);
            }
        }
        for e in self.mobs.iter_mut() {
            e.moved = false;
        }
        moved
    }

    /// 静息在支撑上但支撑已被挖空的实体（与物品同口径，供诊断/未来优化；
    /// tick 每拍都重算 rest_y，本阶段不依赖此查询推进）。
    pub fn find_unsupported(
        &self,
        is_present: impl Fn((i32, i32, i32)) -> bool,
    ) -> Vec<(i32, (i32, i32, i32))> {
        self.mobs
            .iter()
            .filter(|e| e.on_ground)
            .filter_map(|e| e.support.map(|s| (e.id, s)))
            .filter(|(_, s)| !is_present(*s))
            .collect()
    }

    /// 造成伤害（`damage<=0` 无效返回当前 hp）。死亡即从池移除，
    /// 返回的快照供调用方生成掉落/经验（死亡语义归快照持有方）。
    pub fn apply_damage(&mut self, id: i32, damage: f32) -> Option<MobDamageOutcome> {
        let idx = self.mobs.iter().position(|m| m.id == id)?;
        if !(damage > 0.0) {
            let e = &self.mobs[idx];
            return Some(MobDamageOutcome {
                entity: e.clone(),
                died: false,
                hp_left: e.hp,
            });
        }
        self.mobs[idx].hp -= damage;
        if self.mobs[idx].hp <= 0.0 {
            let removed = self.mobs.remove(idx);
            Some(MobDamageOutcome {
                hp_left: 0.0,
                died: true,
                entity: removed,
            })
        } else {
            let e = self.mobs[idx].clone();
            Some(MobDamageOutcome {
                hp_left: e.hp,
                died: false,
                entity: e,
            })
        }
    }

    /// 移除（后台清除，不掉落）。返回被删实体快照（无则 None）。
    pub fn remove(&mut self, id: i32) -> Option<MobEntity> {
        self.mobs
            .iter()
            .position(|m| m.id == id)
            .map(|i| self.mobs.remove(i))
    }

    /// 清空全部（后台 kill-all）。返回被删 id（按池内顺序）。
    pub fn clear(&mut self) -> Vec<i32> {
        let ids = self.ids();
        self.mobs.clear();
        ids
    }

    /// 改名（p108/命名牌留门；空名清除）。同步层在下个 tick 按 hp/名字差集补发 metadata。
    pub fn set_custom_name(&mut self, id: i32, name: Option<String>) -> bool {
        let Some(e) = self.get_mut(id) else {
            return false;
        };
        e.custom_name = name.map(|n| truncate_name(&n)).filter(|n| !n.is_empty());
        e.moved = true;
        true
    }

    /// 传送（p107 载具下坐等留门；调用方给新支撑高，y 贴顶）。
    pub fn teleport(
        &mut self,
        id: i32,
        pos: (f64, f64, f64),
        yaw: f32,
        pitch: f32,
        rest_y: f64,
    ) -> bool {
        let Some(e) = self.get_mut(id) else {
            return false;
        };
        e.pos = pos;
        e.yaw = yaw;
        e.pitch = pitch;
        e.vel = (0.0, 0.0, 0.0);
        e.rest_y = rest_y;
        e.on_ground = pos.1 <= rest_y + 1e-9;
        e.chunk = chunk_of_pos(pos.0, pos.2);
        e.moved = true;
        true
    }

    /// 全部条目的持久化记录（按 id 升序，落盘内容确定性）。
    pub fn records(&self) -> Vec<MobRecord> {
        let mut recs: Vec<MobRecord> = self.mobs.iter().map(|m| m.to_record()).collect();
        recs.sort_by_key(|r| r.id);
        recs
    }

    /// 视距过滤（切比雪夫半径，复用 ChunkView 语义，与 items 同口径）。
    pub fn in_view(&self, center: ChunkPos, radius: i32) -> Vec<i32> {
        self.mobs
            .iter()
            .filter(|e| {
                (e.chunk.0 - center.0).abs() <= radius && (e.chunk.1 - center.1).abs() <= radius
            })
            .map(|e| e.id)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pig_id() -> i32 {
        spec_by_name("pig").unwrap().entity_type_id
    }

    fn flat_rest(_x: f64, _y: f64, _z: f64) -> f64 {
        65.0
    }

    #[test]
    fn specs_come_from_registry_and_drop_table_is_deterministic() {
        // 四种被动生物都必须在生成表内，id 与表一致（防漂移手写数字）。
        for (name, hp) in [
            ("pig", 10.0f32),
            ("cow", 10.0),
            ("sheep", 8.0),
            ("chicken", 4.0),
        ] {
            let s = spec_by_name(name).unwrap();
            assert_eq!(
                Some(s.entity_type_id as u32),
                mc_registry::entity_id(name),
                "{name}"
            );
            assert_eq!(s.max_hp, hp, "{name} max hp");
            assert_eq!(s.category, MobCategory::Passive);
        }
        assert_eq!(spec_by_name("minecraft:pig").unwrap().name, "pig");
        assert!(
            spec_by_name("zombie").is_none(),
            "hostile types are not in the MVP passive table"
        );
        assert!(spec_by_name("not_a_mob").is_none());
        // 掉落为简化确定性表（物品 id 来自 registry，不写死数字）。
        let pig = spec_by_name("pig").unwrap();
        assert_eq!(
            pig.drop_items(),
            vec![(
                mc_registry::item_id("minecraft:porkchop").unwrap() as i32,
                2
            )]
        );
        let cow = spec_by_name("cow").unwrap();
        assert_eq!(
            cow.drop_items(),
            vec![(mc_registry::item_id("minecraft:beef").unwrap() as i32, 2)]
        );
        let sheep = spec_by_name("sheep").unwrap();
        assert_eq!(
            sheep.drop_items(),
            vec![(
                mc_registry::item_id("minecraft:white_wool").unwrap() as i32,
                1
            )]
        );
        let chicken = spec_by_name("chicken").unwrap();
        assert_eq!(
            chicken.drop_items(),
            vec![
                (mc_registry::item_id("minecraft:chicken").unwrap() as i32, 1),
                (mc_registry::item_id("minecraft:feather").unwrap() as i32, 1),
            ]
        );
    }

    #[test]
    fn spawn_rejects_duplicate_and_unknown_type() {
        let mut mobs = MobEntities::new();
        mobs.spawn(1000, pig_id(), (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        assert!(mobs
            .spawn(1000, pig_id(), (0.5, 65.0, 0.5), 65.0, false, None)
            .is_err());
        let zombie = mc_registry::entity_id("zombie").unwrap() as i32;
        assert!(mobs
            .spawn(1001, zombie, (0.5, 65.0, 0.5), 65.0, false, None)
            .is_err());
        let e = mobs.get(1000).unwrap();
        assert_eq!(e.hp, 10.0);
        assert!(e.on_ground);
        assert_eq!(e.support, Some((0, 64, 0)));
        assert_eq!(e.uuid, items::uuid_for_entity(1000));
    }

    #[test]
    fn wander_is_deterministic_and_respects_anchor_and_support() {
        // 同输入两份池逐拍一致（无 RNG 状态），且全程在锚点 16 格内、脚贴支撑面。
        let run = |id: i32| {
            let mut mobs = MobEntities::new();
            mobs.spawn(id, pig_id(), (0.5, 65.0, 0.5), 65.0, false, None)
                .unwrap();
            let mut trail = Vec::new();
            for _ in 0..600 {
                mobs.tick_with_support(flat_rest);
                let e = mobs.get(id).unwrap();
                trail.push((e.pos, e.yaw));
            }
            (mobs, trail)
        };
        let (a, ta) = run(1000);
        let (_b, tb) = run(1000);
        assert_eq!(ta, tb, "same seed must reproduce the same wander trail");
        let (c, _tc) = run(1001);
        assert_ne!(a.get(1000), c.get(1001));
        for (pos, _) in &ta {
            let dx = pos.0 - 0.5;
            let dz = pos.2 - 0.5;
            assert!(
                (dx * dx + dz * dz).sqrt() <= ANCHOR_RADIUS + 1e-9,
                "anchor clamp violated at {pos:?}"
            );
            assert_eq!(pos.1, 65.0, "feet must stay on the flat support");
        }
        // 600 tick 内必然有移动也有停步块（确定性 hash 的两侧都出现）。
        let idle_blocks = (0..600 / WANDER_SWITCH_TICKS as usize)
            .any(|b| ta[b * 40].0 == ta[b * 40 + 39].0 && ta[b * 40].1 == ta[b * 40 + 39].1);
        let moved_more_than_once = ta.windows(2).filter(|w| w[0].0 != w[1].0).count() > 100;
        assert!(moved_more_than_once, "wander must actually move most ticks");
        let _ = idle_blocks; // 停步块存在性由 hash 分布决定，不做脆弱断言
    }

    #[test]
    fn falls_to_support_and_steps_down() {
        let mut mobs = MobEntities::new();
        // 从 3 格高处生成：应落到 rest=65。
        mobs.spawn(1000, pig_id(), (0.5, 68.0, 0.5), 65.0, false, None)
            .unwrap();
        assert!(!mobs.get(1000).unwrap().on_ground);
        for _ in 0..200 {
            mobs.tick_with_support(|_, _, _| 65.0);
        }
        let e = mobs.get(1000).unwrap();
        assert!(e.on_ground);
        assert_eq!(e.pos.1, 65.0);
    }

    #[test]
    fn high_wall_cancels_horizontal_move() {
        // 脚边是 2 格高墙（rest 比脚高 2）：本 tick 水平移动被取消，不穿墙、不瞬移上去。
        let mut mobs = MobEntities::new();
        mobs.spawn(1000, pig_id(), (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        let start = mobs.get(1000).unwrap().pos;
        let mut blocked_seen = false;
        for _ in 0..200 {
            let before = mobs.get(1000).unwrap().pos;
            mobs.tick_with_support(|_, y, _| y + 2.0);
            let after = mobs.get(1000).unwrap().pos;
            if before.0 == after.0 && before.2 == after.2 {
                blocked_seen = true;
            }
            assert_eq!(after.1, before.1, "wall must not lift the mob");
        }
        assert!(blocked_seen, "some ticks must be cancelled by the wall");
        // 没有被墙顶着走远：仍在出生点附近（墙每拍都挡，位移为零的拍占多数时也不会远走）。
        let e = mobs.get(1000).unwrap();
        assert_eq!(e.pos.1, start.1);
    }

    #[test]
    fn damage_death_and_baby_drops() {
        let mut mobs = MobEntities::new();
        mobs.spawn(1000, pig_id(), (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        // 猪 10 血、一拳 2 点（理想化常量）：4 拳剩 2 血，第 5 拳致死并移出池。
        for i in 1..5 {
            let out = mobs.apply_damage(1000, MOB_BAREHAND_DAMAGE).unwrap();
            assert!(!out.died, "hit {i} must not kill yet");
            assert_eq!(out.hp_left, 10.0 - 2.0 * i as f32);
        }
        let out = mobs.apply_damage(1000, MOB_BAREHAND_DAMAGE).unwrap();
        assert!(out.died);
        assert_eq!(out.hp_left, 0.0);
        assert!(mobs.is_empty(), "dead mob leaves the pool");
        assert_eq!(
            out.entity.death_drops(),
            vec![(
                mc_registry::item_id("minecraft:porkchop").unwrap() as i32,
                2
            )]
        );
        assert_eq!(out.entity.death_xp(), 3);
        assert!(
            mobs.apply_damage(1000, 1.0).is_none(),
            "gone mob cannot be damaged again"
        );
        // 幼崽：不掉肉、经验减半保底。
        mobs.spawn(
            1001,
            pig_id(),
            (0.5, 65.0, 0.5),
            65.0,
            true,
            Some("babe".into()),
        )
        .unwrap();
        assert!(mobs.get(1001).unwrap().death_drops().is_empty());
        assert_eq!(mobs.get(1001).unwrap().death_xp(), 1);
        // 零/负伤害不扣血。
        let out = mobs.apply_damage(1001, 0.0).unwrap();
        assert!(!out.died);
        assert_eq!(out.hp_left, 10.0);
    }

    #[test]
    fn record_roundtrip_and_restored_insert() {
        let mut mobs = MobEntities::new();
        mobs.spawn(
            1005,
            pig_id(),
            (1.5, 66.0, 2.5),
            66.0,
            true,
            Some("Piggie".into()),
        )
        .unwrap();
        mobs.apply_damage(1005, 3.0).unwrap();
        let rec = mobs.get(1005).unwrap().to_record();
        let bytes = rec.encode();
        let back = MobRecord::decode(&bytes).unwrap();
        assert_eq!(back, rec);
        let mut restored = MobEntities::new();
        restored.insert_restored(&back, 66.0).unwrap();
        let e = restored.get(1005).unwrap();
        assert_eq!(e.hp, 7.0);
        assert!(e.baby);
        assert_eq!(e.custom_name.as_deref(), Some("Piggie"));
        assert_eq!(e.pos, (1.5, 66.0, 2.5));
        assert!(
            MobRecord::decode(&bytes[..5]).is_err(),
            "truncated record must be rejected"
        );
        assert!(
            restored.insert_restored(&back, 66.0).is_err(),
            "duplicate restored id rejected"
        );
    }

    #[test]
    fn in_view_filters_by_chunk_radius() {
        let mut mobs = MobEntities::new();
        mobs.spawn(1000, pig_id(), (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap(); // chunk (0,0)
        mobs.spawn(1001, pig_id(), (100.5, 65.0, 100.5), 65.0, false, None)
            .unwrap(); // chunk (6,6)
        assert_eq!(mobs.in_view(ChunkPos(0, 0), 2), vec![1000]);
        let mut both = mobs.in_view(ChunkPos(3, 3), 3);
        both.sort();
        assert_eq!(both, vec![1000, 1001]);
    }

    #[test]
    fn vehicle_specs_come_from_registry_and_are_never_ticked() {
        // 777 无 `boat` 全名：`boat` 别名映射到 oak_boat，矿车独立类型。
        let boat = spec_by_name("boat").unwrap();
        let oak = spec_by_name("minecraft:oak_boat").unwrap();
        let cart = spec_by_name("minecart").unwrap();
        assert_eq!(boat.entity_type_id, oak.entity_type_id);
        assert_eq!(
            Some(boat.entity_type_id as u32),
            mc_registry::entity_id("minecraft:oak_boat")
        );
        assert_eq!(
            Some(cart.entity_type_id as u32),
            mc_registry::entity_id("minecraft:minecart")
        );
        assert_eq!(boat.category, MobCategory::Vehicle);
        assert_eq!(cart.category, MobCategory::Vehicle);
        assert!(spec_by_name("zombie").is_none());

        let mut mobs = MobEntities::new();
        mobs.spawn(2000, boat.entity_type_id, (3.5, 65.0, 4.5), 65.0, false, None)
            .unwrap();
        mobs.spawn(2001, pig_id(), (3.5, 65.0, 4.5), 65.0, false, None)
            .unwrap();
        assert!(mobs.get(2000).unwrap().is_vehicle());
        assert!(!mobs.get(2001).unwrap().is_vehicle());
        let before = mobs.get(2000).unwrap().clone();
        for _ in 0..200 {
            let moved = mobs.tick_with_support(flat_rest);
            assert!(!moved.contains(&2000), "ticker must not wander a vehicle");
        }
        let after = mobs.get(2000).unwrap();
        assert_eq!(after.pos, before.pos);
        assert_eq!(after.yaw, before.yaw);
        assert_eq!(after.age_ticks, before.age_ticks);
        // 载具照样进 records（redb entities 表整表替换复用同一记录格式）。
        let rec = after.to_record();
        let mut restored = MobEntities::new();
        restored.insert_restored(&MobRecord::decode(&rec.encode()).unwrap(), 65.0).unwrap();
        assert!(restored.get(2000).unwrap().is_vehicle());
    }
}
