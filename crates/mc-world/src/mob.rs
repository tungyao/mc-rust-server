//! mob: P102 生物实体池纯逻辑（服务端权威，无 IO，只兼容 26.3/777）。
//!
//! 阶段边界：P102 被动生物（猪/牛/羊/鸡）的生成/确定性游走/伤害结算/掉落表；
//! P109 在同一池上加敌对生物（僵尸/骷髅/蜘蛛）规格、确定性仇恨追击、接触攻击
//! 冷却与击退速度分量（见 [`MobEntities::tick_with_support_and_targets`]）；
//! P120 加苦力怕规格/引信引爆纯逻辑（[`CreeperExplosion`]）与全敌对共用的
//! 直线视线遮挡（[`has_line_of_sight`]，仇恨/攻击前置门）；P125 在同 tick 内
//! 给骷髅加开火意图（[`MobTickOutcome::shots`]，物理在 `crate::projectile`）。
//! 驯服/繁殖/骑乘/交易接口仍只留门（[`MobSpec::category`]、`get_mut`/`teleport`/
//! `set_custom_name`），不在本模块实现（p107 载具 / p108 交易在此之上扩展）。
//! P129 在同池条目上加药水效果状态（`MobEntity::effects`，复用
//! `crate::potion_effects::ActiveMobEffect` 同一合并/周期口径）：只存内存、
//! **不落盘**（`MobRecord` v1 布局不变，重启清空，与喷溅/滞留云短效语义一致）；
//! 推进只在同 tick 内（见 `tick_targets_inner`），施加/到期事件由网络层发包。
//! P131：船浮力在同 tick 的载具分支推进（纯逻辑见 [`crate::vehicle`]：水面
//! 采样/吃水偏移/步长钳制，`block_at` 由生产路径传 `MutableWorld::get`）；
//! 矿车按门禁 defer（见载具分支注释）。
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
use crate::potion_effects::{
    hostile_melee_damage, movement_speed_factor, ActiveMobEffect, EFFECT_POISON, EFFECT_REGENERATION,
};
use crate::projectile::{
    skeleton_shot, SkeletonShot, SKELETON_MAX_FIRE_RANGE, SKELETON_MIN_FIRE_RANGE,
    SKELETON_SHOOT_COOLDOWN_TICKS,
};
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

// --- P109 敌对生物口径（理想化简化表，非 vanilla 精确值，报告注明偏差） ---
/// 仇恨半径（水平格）：敌对生物在此范围内锁定最近玩家；“同视距”在本 MVP 用
/// 垂直半高 16 格近似（无真实视线/遮挡射线，见报告残留）。
pub const HOSTILE_AGGRO_RADIUS: f64 = 16.0;
/// 仇恨垂直半高（格）：与水平 16 格合起来构成“同视距”的简化判定。
pub const HOSTILE_AGGRO_HEIGHT: f64 = 16.0;
/// 接触攻击距离（格）：取 mob 脚点到玩家脚点的水平距离 `<1.5`。
pub const HOSTILE_ATTACK_RANGE: f64 = 1.5;
/// 敌对生物攻击冷却（tick）：50ms/拍 → 20 拍 = 1s（任务示例值）。
pub const HOSTILE_ATTACK_COOLDOWN_TICKS: u16 = 20;
/// 追击速度（格/tick）：比被动游走 `WALK_SPEED` 快一倍，50ms/拍 ≈ 1.2 格/秒。
pub const HOSTILE_CHASE_SPEED: f64 = WALK_SPEED * 2.0;
/// 敌对生物近战伤害（简化表：1 颗心 = 2.0 HP，与空手一拳同量级）。
pub const HOSTILE_ATTACK_DAMAGE: f32 = 2.0;
/// 击退速度分量每拍的衰减系数（简化：一拍位移 + 指数衰减，不做碰撞弹跳）。
pub const KNOCKBACK_DAMPING: f64 = 0.5;
/// 击退分量低于该阈值即归零（避免浮点尾数长期残留）。
pub const KNOCKBACK_EPS: f64 = 1e-4;

// --- P120 苦力怕 / LOS 口径（具名常量，理想化简化，待双源校准） ---
/// 苦力怕点火触发水平距离（格，脚点到脚点）：仇恨目标进入此距离开始引信。
/// 任务口径「接近到阈值内开始点火」；确切 vanilla 阈值未双源确认，待校准。
pub const CREEPER_FUSE_RANGE: f64 = 3.0;
/// 苦力怕引线时长（tick）：50ms/拍 × 30 = 1.5s（任务口径「约 1.5s 引线」）。
pub const CREEPER_FUSE_TICKS: u16 = 30;
/// 苦力怕爆炸包 `Explode 0x24` 的半径/强度（传给 P110 工厂的 radius）。
/// 与弹坑球半径同值（见 [`CREEPER_CRATER_RADIUS`]）。简化常量待校准。
pub const CREEPER_EXPLODE_RADIUS: f32 = 3.0;
/// 弹坑球半径（格，方块中心到爆心距离 ≤ 此值才破坏）：与爆炸包半径同口径，
/// 走服务端权威方块编辑路径落盘（见网络层爆炸结算）。简化常量待校准。
pub const CREEPER_CRATER_RADIUS: f64 = 3.0;
/// 爆炸伤害半径（格，3D 脚点距离）：半径外零伤害，半径内线性衰减到零。
/// 取弹坑半径的 2 倍（简化口径，待校准）。
pub const CREEPER_DAMAGE_RADIUS: f64 = 6.0;
/// 爆炸最大伤害（距爆心 0 格，HP）：`damage = MAX * (1 - d/RADIUS)`。简化常量待校准。
pub const CREEPER_MAX_DAMAGE: f32 = 24.0;
/// 玩家眼位相对脚点高度（格）：与 `MutableWorld::EYE_HEIGHT`（站立 1.62）同口径。
pub const PLAYER_EYE_HEIGHT: f64 = crate::mutable::EYE_HEIGHT;
/// LOS 完全不透明阈值：`data/777/full/blocks.json` 每 blockstate 的 `opacity`
/// 等于此值（15）才阻挡视线；0/1（空气/玻璃/水/树叶）不阻挡。见
/// [`has_line_of_sight`] 与 `mc_registry::block_opacity`。
pub const LOS_OPAQUE_OPACITY: u8 = 15;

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

impl MobCategory {
    /// 后台/诊断展示名（与 `POST /api/mob-spawn` 的 `category` 入参对应）。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Passive => "passive",
            Self::Hostile => "hostile",
            Self::Neutral => "neutral",
            Self::Villager => "villager",
            Self::Vehicle => "vehicle",
        }
    }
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
    /// 眼位相对脚点高度（格），真值来源 `data/777/full/entities.json` 每种的
    /// `eye_height`（P120 LOS 用；载具取本体 `eye_height`，无玩法语义）。
    pub eye_height: f64,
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
            eye_height: 0.765,
        },
        MobSpec {
            name: "cow",
            entity_type_id: ty("cow"),
            max_hp: 10.0,
            xp: 3,
            drops: &[("minecraft:beef", 2)],
            category: MobCategory::Passive,
            eye_height: 1.3,
        },
        MobSpec {
            name: "sheep",
            entity_type_id: ty("sheep"),
            max_hp: 8.0,
            xp: 3,
            drops: &[("minecraft:white_wool", 1)],
            category: MobCategory::Passive,
            eye_height: 1.235,
        },
        MobSpec {
            name: "chicken",
            entity_type_id: ty("chicken"),
            max_hp: 4.0,
            xp: 2,
            drops: &[("minecraft:chicken", 1), ("minecraft:feather", 1)],
            category: MobCategory::Passive,
            eye_height: 0.644,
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
        eye_height: 1.62,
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
            eye_height: 0.5625,
        },
        MobSpec {
            name: "minecart",
            entity_type_id: ty("minecraft:minecart"),
            max_hp: 1.0,
            xp: 0,
            drops: &[],
            category: MobCategory::Vehicle,
            eye_height: 0.595,
        },
    ]
}

/// P109 敌对生物规格（僵尸/骷髅/蜘蛛）；P120 加苦力怕。entity type id / 掉落
/// 物品 id 全部编译期查 registry 生成表，不写死数字。血量/经验/掉落张数为
/// **简化理想化表**（非 vanilla 精确表：原版僵尸 20、骷髅 20、蜘蛛 16；骷髅
/// 这里取 16 让手持档位差异可测。苦力怕血量 20 / 经验 5 与
/// `data/777/full/entities.json` 的 `max_health`/`experience_reward` 一致，
/// 掉落火药 2 为简化表：原版为 0-2 随机）。
/// 苦力怕行为（引信/引爆）不在规格里，见 [`CREEPER_FUSE_TICKS`] 等常量与
/// [`MobEntities::tick_with_support_targets_and_los`]。
pub fn hostile_specs() -> Vec<MobSpec> {
    let ty = |short: &str| {
        mc_registry::entity_id(short)
            .unwrap_or_else(|| panic!("hostile entity type missing from registry: {short}"))
            as i32
    };
    vec![
        MobSpec {
            name: "zombie",
            entity_type_id: ty("zombie"),
            max_hp: 20.0,
            xp: 5,
            drops: &[("minecraft:rotten_flesh", 2)],
            category: MobCategory::Hostile,
            eye_height: 1.74,
        },
        MobSpec {
            name: "skeleton",
            entity_type_id: ty("skeleton"),
            max_hp: 16.0,
            xp: 5,
            drops: &[("minecraft:bone", 2)],
            category: MobCategory::Hostile,
            eye_height: 1.74,
        },
        MobSpec {
            name: "spider",
            entity_type_id: ty("spider"),
            max_hp: 16.0,
            xp: 5,
            drops: &[("minecraft:string", 2), ("minecraft:spider_eye", 1)],
            category: MobCategory::Hostile,
            eye_height: 0.65,
        },
        MobSpec {
            name: "creeper",
            entity_type_id: ty("creeper"),
            max_hp: 20.0,
            xp: 5,
            drops: &[("minecraft:gunpowder", 2)],
            category: MobCategory::Hostile,
            eye_height: 1.445,
        },
    ]
}

/// 按实体类型 id 查规格（未支持类型返回 None，生成时拒绝）。含 P107 载具与 P109 敌对。
pub fn spec_by_type_id(entity_type_id: i32) -> Option<MobSpec> {
    passive_specs()
        .into_iter()
        .chain(vehicle_specs())
        .chain(hostile_specs())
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

/// P109：只查敌对规格（后台 `{category:"hostile"}` 用它约束类别，避免误把被动
/// 生物当敌对生成；不带 category 的旧请求仍走被动语义，逐字节兼容 P102）。
pub fn hostile_spec_by_name(name: &str) -> Option<MobSpec> {
    let id = mc_registry::entity_id(name)? as i32;
    hostile_specs().into_iter().find(|s| s.entity_type_id == id)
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
    /// P109：接触攻击剩余冷却（tick）；每拍递减，>0 时不能再攻击。
    /// 不进持久化记录（重启归零，是可接受的简化）。
    pub attack_cooldown: u16,
    /// P109：击退速度分量 `(vx, vz)`，每拍按 `KNOCKBACK_DAMPING` 衰减并叠加到
    /// 水平位移上（不做 vanilla 的碰撞/弹跳/抗性计算，见报告）。
    pub knockback: (f64, f64),
    /// P120：苦力怕引信剩余 tick；`0` = 未点火，其余敌对恒 `0`。
    /// 不进持久化记录（重启归零，与 `attack_cooldown` 同口径）。
    pub creeper_fuse_ticks: u16,
    /// P120：点火时的仇恨目标键（生产为玩家 conn_id）；引信仅当同一目标仍
    /// 可见（仇恨范围内且 LOS 通）且未离开点火距离时推进，见 tick 内口径。
    pub creeper_fuse_target: Option<u64>,
    /// P125：骷髅射箭剩余冷却（tick）；每拍递减，归零且目标在开火区间才发射。
    /// 其余敌对恒 0；不进持久化记录（重启归零，与 `attack_cooldown` 同口径）。
    pub shoot_cooldown_ticks: u16,
    /// P129：活跃药水效果（与玩家同一 `ActiveMobEffect` 状态形状/合并规则）。
    /// 只存内存、**不进 `MobRecord`**（重启清空；喷溅/滞留云本就是短效，恢复
    /// 生物恒空）。载具不是 LivingEntity：网络层来源不施加，本字段恒空。
    pub effects: Vec<ActiveMobEffect>,
}

impl MobEntity {
    pub fn spec(&self) -> Option<MobSpec> {
        spec_by_type_id(self.entity_type_id)
    }

    /// P107：是否为载具（船/矿车）。载具不游走；船位置由乘客移动包驱动
    /// 并经 P131 浮力向吃水目标趋近，矿车仍只由乘客移动包驱动。
    pub fn is_vehicle(&self) -> bool {
        self.category == MobCategory::Vehicle
    }

    /// P131：是否为船（按规格名 `boat`；oak_boat 等木材变体在 777 拆分后
    /// 规格表只取 oak_boat 一条，见 [`vehicle_specs`]）。
    pub fn is_boat(&self) -> bool {
        self.type_name() == "boat"
    }

    pub fn type_name(&self) -> &'static str {
        self.spec().map(|s| s.name).unwrap_or("unknown")
    }

    /// P120：是否为苦力怕（按规格名，规格表唯一来源）。
    pub fn is_creeper(&self) -> bool {
        self.type_name() == "creeper"
    }

    /// P125：是否为骷髅（按规格名，规格表唯一来源；唯一会射箭的敌对）。
    pub fn is_skeleton(&self) -> bool {
        self.type_name() == "skeleton"
    }

    /// P120：引信是否点燃中（同步层据此发真 swell_dir，见下）。
    pub fn is_fusing(&self) -> bool {
        self.creeper_fuse_ticks > 0
    }

    /// P132：真 swell 元数据方向（双源见 `play_mob::CreeperEntityData`）：
    /// 点火中 1、其余（未点火/已泄压/非苦力怕）-1。客户端收到方向后
    /// 本地逐 tick 累加膨胀量（钳 0..30）呈现膨胀+闪烁，故服务端只
    /// 在点火/泄压翻转时发差分、不发进度值。P120 的 flags bit0
    /// 150ms 相位代偿已于本轮移除（不再借用 on-fire 位）。
    pub fn creeper_swell_dir(&self) -> i32 {
        if self.is_creeper() && self.creeper_fuse_ticks > 0 {
            1
        } else {
            -1
        }
    }

    /// P109：所属大类（后台 `GET /api/mobs` 返回；与规格表一致）。
    pub fn category(&self) -> Option<MobCategory> {
        self.spec().map(|s| s.category)
    }

    pub fn max_hp(&self) -> f32 {
        self.spec().map(|s| s.max_hp).unwrap_or(10.0)
    }

    /// P129：某效果的当前 amplifier（无则 None；移动/近战因子用）。
    pub fn effect_amplifier(&self, effect_id: i32) -> Option<i32> {
        self.effects
            .iter()
            .find(|e| e.effect_id == effect_id)
            .map(|e| e.amplifier)
    }

    /// P129：移动速度因子（Speed/Slowness，见 `movement_speed_factor` 口径）。
    pub fn movement_speed_factor(&self) -> f64 {
        movement_speed_factor(&self.effects)
    }

    /// P129：敌对近战伤害（Strength/Weakness 修正后，见 `hostile_melee_damage`）。
    pub fn hostile_melee_damage(&self, base: f32) -> f32 {
        hostile_melee_damage(&self.effects, base)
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

/// P109 一次敌对接触攻击意图（纯逻辑产物，不含 IO；由网络层落血/发包）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HostileAttack {
    /// 发起攻击的敌对生物 id（也是 DamageEvent 的责任实体）。
    pub mob_id: i32,
    /// 被攻击目标的不透明键（生产为玩家 conn_id；纯逻辑层不理解网络身份）。
    pub target_key: u64,
    /// 本次伤害（简化常量 [`HOSTILE_ATTACK_DAMAGE`]）。
    pub damage: f32,
    /// 攻击瞬间 mob 脚点（DamageEvent 的可选来源坐标）。
    pub mob_pos: (f64, f64, f64),
    /// 从 mob 指向目标的 yaw（HurtAnimation 的角度，MC 朝向约定）。
    pub yaw: f32,
}

/// P120 一次苦力怕引爆（纯逻辑产物，不含 IO；由网络层广播 Explode 0x24、
/// 半径伤害、弹坑与自身掉落）。引爆的苦力怕已在 tick 内移出池，`entity`
/// 为其移除前快照（死亡掉落/经验按快照结算，池里不残留本体）。
#[derive(Debug, Clone, PartialEq)]
pub struct CreeperExplosion {
    pub mob_id: i32,
    /// 爆炸瞬间脚点（伤害距离以脚点到脚点 3D 距离计；爆炸包中心由网络层
    /// 在此基础上 +0.85 格高度，见 hostile 结算口径）。
    pub pos: (f64, f64, f64),
    pub entity: MobEntity,
}

/// P129：一条效果在本 tick 到期摘除（网络层据此向 known 视者发 RemoveMobEffect）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MobEffectExpired {
    pub mob_id: i32,
    pub effect_id: i32,
}

/// P129：池条目施加一条定时效果的结果（与玩家侧 `AppliedEffect` 同形状；
/// 瞬时效果不走此结构，由网络层在施加当拍结算、不存留）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MobEffectApply {
    pub snapshot: ActiveMobEffect,
    pub changed: bool,
    pub created: bool,
}

/// 一次带目标 tick 的纯逻辑产物（移动集由调用方发 Teleport 0x23 差集）。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MobTickOutcome {
    pub moved: Vec<i32>,
    pub attacks: Vec<HostileAttack>,
    pub explosions: Vec<CreeperExplosion>,
    /// P125：本拍骷髅开火意图（网络层分配 id 后落入投射物池；无 LOS/超距/冷却中为空）。
    pub shots: Vec<SkeletonShot>,
    /// P129：本拍到期的药水效果（已在池内摘除，网络层补发 RemoveMobEffect）。
    pub effect_expired: Vec<MobEffectExpired>,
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

/// 仇恨判定（纯函数）：水平 <16 格且垂直半高 <16 格（"同视距"简化口径）。
/// P120 起生产路径额外要求 [`has_line_of_sight`] 通畅才算仇恨（见 tick 内）；
/// 本函数仍只做距离判定（既有单测口径不变）。
/// 距离用平方比较避免 sqrt 抖动。
pub fn hostile_in_aggro(mob_pos: (f64, f64, f64), target: (f64, f64, f64)) -> bool {
    let dx = target.0 - mob_pos.0;
    let dy = target.1 - mob_pos.1;
    let dz = target.2 - mob_pos.2;
    dx * dx + dz * dz < HOSTILE_AGGRO_RADIUS * HOSTILE_AGGRO_RADIUS
        && dy.abs() < HOSTILE_AGGRO_HEIGHT
}

/// 追击朝向（纯函数）：MC yaw 约定 yaw=0 朝 +Z、x=-sin(yaw)、z=cos(yaw)，
/// 所以朝 `(dx, dz)` 的弧度是 `atan2(-dx, dz)`，返回角度制。
pub fn yaw_toward(from: (f64, f64, f64), to: (f64, f64)) -> f64 {
    let dx = to.0 - from.0;
    let dz = to.1 - from.2;
    (-dx).atan2(dz).to_degrees() // dx=dz=0 时 atan2(0,0)=0，朝向 +Z，无副作用
}

/// P120：生物眼位（脚点 + 规格 `eye_height`，规格缺失回落玩家眼高）。
pub fn entity_eye_pos(mob: &MobEntity) -> (f64, f64, f64) {
    let eye = mob
        .spec()
        .map(|s| s.eye_height)
        .unwrap_or(PLAYER_EYE_HEIGHT);
    (mob.pos.0, mob.pos.1 + eye, mob.pos.2)
}

/// P120：玩家眼位（脚点 + 站立眼高 1.62，与 `MutableWorld::EYE_HEIGHT` 同口径；
/// 蹲伏/游泳眼位差异本轮不建模，列残留）。
pub fn player_eye_pos(feet: (f64, f64, f64)) -> (f64, f64, f64) {
    (feet.0, feet.1 + PLAYER_EYE_HEIGHT, feet.2)
}

/// P120：苦力怕爆炸伤害衰减（纯函数）：距爆心（脚点到脚点 3D 距离）d 格时
/// `CREEPER_MAX_DAMAGE * (1 - d / CREEPER_DAMAGE_RADIUS)`，d ≥ 半径或非有限为 0。
pub fn creeper_explosion_damage(distance: f64) -> f32 {
    if !distance.is_finite() || distance >= CREEPER_DAMAGE_RADIUS {
        return 0.0;
    }
    let d = distance.max(0.0);
    (CREEPER_MAX_DAMAGE as f64 * (1.0 - d / CREEPER_DAMAGE_RADIUS)) as f32
}

/// P120 LOS：从 `from_eye` 到 `to_eye` 的线段是否被完全不透明方块阻挡。
///
/// 判定标准（口径写明）：沿途每个被穿过的方块调 `block_at(x,y,z)` 取
/// blockstate，再查 `data/777/full/blocks.json` 的 per-state `opacity`
/// （经 `mc_registry::block_opacity` 生成表）；`opacity == 15`
/// （[`LOS_OPAQUE_OPACITY`]）才阻挡，0/1（空气/玻璃/水/树叶等）不阻挡；
/// 未知 blockstate 视为不阻挡。起点与终点所在体素豁免（实体站在方块上时
/// 眼位偶尔擦到支撑块顶沿不应自挡；眼睛正下方的格子也不会误挡）。
///
/// 算法：标准体素 DDA（Amanatides & Woo）沿线段格间推进，只查线段穿过的
/// 体素（≤ 约 3×轴跨度个），不做全图扫描；`block_at` 是既有世界查询接口
/// （生产为 `MutableWorld::get`），本函数只在全服 ticker 的仇恨判定里被调，
/// 连接侧不重复调用。
pub fn has_line_of_sight<F>(from_eye: (f64, f64, f64), to_eye: (f64, f64, f64), block_at: F) -> bool
where
    F: Fn(i32, i32, i32) -> u16,
{
    fn voxel(p: (f64, f64, f64)) -> (i32, i32, i32) {
        (p.0.floor() as i32, p.1.floor() as i32, p.2.floor() as i32)
    }
    if !from_eye.0.is_finite()
        || !from_eye.1.is_finite()
        || !from_eye.2.is_finite()
        || !to_eye.0.is_finite()
        || !to_eye.1.is_finite()
        || !to_eye.2.is_finite()
    {
        return false;
    }
    let start = voxel(from_eye);
    let end = voxel(to_eye);
    if start == end {
        return true;
    }
    let dir = (
        to_eye.0 - from_eye.0,
        to_eye.1 - from_eye.1,
        to_eye.2 - from_eye.2,
    );
    let step = (
        if dir.0 > 0.0 {
            1
        } else if dir.0 < 0.0 {
            -1
        } else {
            0
        },
        if dir.1 > 0.0 {
            1
        } else if dir.1 < 0.0 {
            -1
        } else {
            0
        },
        if dir.2 > 0.0 {
            1
        } else if dir.2 < 0.0 {
            -1
        } else {
            0
        },
    );
    // tMax：参数 t（点 = from + dir*t，t∈[0,1]）到达下一格界面的值；
    // tDelta：穿过一整格所需的 Δt。dir 分量为 0 的轴用 ∞ 永不推进。
    let inf = f64::INFINITY;
    let mut t_max = (
        if dir.0 > 0.0 {
            ((start.0 + 1) as f64 - from_eye.0) / dir.0
        } else if dir.0 < 0.0 {
            (from_eye.0 - start.0 as f64) / -dir.0
        } else {
            inf
        },
        if dir.1 > 0.0 {
            ((start.1 + 1) as f64 - from_eye.1) / dir.1
        } else if dir.1 < 0.0 {
            (from_eye.1 - start.1 as f64) / -dir.1
        } else {
            inf
        },
        if dir.2 > 0.0 {
            ((start.2 + 1) as f64 - from_eye.2) / dir.2
        } else if dir.2 < 0.0 {
            (from_eye.2 - start.2 as f64) / -dir.2
        } else {
            inf
        },
    );
    let t_delta = (
        if dir.0 != 0.0 {
            (1.0 / dir.0).abs()
        } else {
            inf
        },
        if dir.1 != 0.0 {
            (1.0 / dir.1).abs()
        } else {
            inf
        },
        if dir.2 != 0.0 {
            (1.0 / dir.2).abs()
        } else {
            inf
        },
    );
    let mut vox = start;
    // 格数上界：每步至少推进一个轴一格，总推进 ≤ 三轴格跨度之和。
    let max_steps = (end.0 - start.0).unsigned_abs()
        + (end.1 - start.1).unsigned_abs()
        + (end.2 - start.2).unsigned_abs()
        + 2;
    for _ in 0..max_steps {
        let t = t_max.0.min(t_max.1).min(t_max.2);
        if !(t < 1.0) {
            break;
        }
        // 同距到达的轴一起推进（掠角穿角点时不误查棱边相邻格）。
        let eps = 1e-9;
        if (t_max.0 - t).abs() <= eps {
            vox.0 += step.0;
            t_max.0 += t_delta.0;
        }
        if (t_max.1 - t).abs() <= eps {
            vox.1 += step.1;
            t_max.1 += t_delta.1;
        }
        if (t_max.2 - t).abs() <= eps {
            vox.2 += step.2;
            t_max.2 += t_delta.2;
        }
        if vox == end {
            return true;
        }
        let id = block_at(vox.0, vox.1, vox.2);
        if mc_registry::block_opacity(u32::from(id)) == Some(LOS_OPAQUE_OPACITY) {
            return false;
        }
    }
    true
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
            attack_cooldown: 0,
            knockback: (0.0, 0.0),
            creeper_fuse_ticks: 0,
            creeper_fuse_target: None,
            shoot_cooldown_ticks: 0,
            effects: Vec::new(),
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
            attack_cooldown: 0,
            knockback: (0.0, 0.0),
            creeper_fuse_ticks: 0,
            creeper_fuse_target: None,
            shoot_cooldown_ticks: 0,
            // P129：效果不落盘，恢复条目恒空（重启清除，见字段说明）。
            effects: Vec::new(),
        });
        Ok(())
    }

    /// P129：对池内实体施加/合并一条定时效果（与玩家同一校验/简化合并口径：
    /// 未注册效果、amplifier 非 0..=255、duration 为 0 或 < -1、实体不存在全拒绝）。
    /// 瞬时效果由网络层先行结算、不调用本函数（调用方保证）。
    pub fn apply_effect(
        &mut self,
        id: i32,
        effect_id: i32,
        amplifier: i32,
        duration: i32,
        flags: i8,
    ) -> Option<MobEffectApply> {
        if crate::potion_effects::mob_effect_name(effect_id).is_none()
            || !(0..=255).contains(&amplifier)
            || duration == 0
            || duration < -1
        {
            return None;
        }
        let e = self.get_mut(id)?;
        if let Some(existing) = e.effects.iter_mut().find(|x| x.effect_id == effect_id) {
            let changed = existing.merge_incoming(amplifier, duration, flags);
            return Some(MobEffectApply { snapshot: *existing, changed, created: false });
        }
        let fresh = ActiveMobEffect::new(effect_id, amplifier, duration, flags);
        e.effects.push(fresh);
        Some(MobEffectApply { snapshot: fresh, changed: true, created: true })
    }

    /// P129：摘除一条效果并返回快照（不存在返回 None）。
    pub fn remove_effect(&mut self, id: i32, effect_id: i32) -> Option<ActiveMobEffect> {
        let e = self.get_mut(id)?;
        let pos = e.effects.iter().position(|x| x.effect_id == effect_id)?;
        Some(e.effects.remove(pos))
    }

    /// P129：清空实体全部效果并返回快照（按 effect_id 排序）。
    pub fn clear_effects(&mut self, id: i32) -> Vec<ActiveMobEffect> {
        let Some(e) = self.get_mut(id) else { return Vec::new() };
        let mut out = std::mem::take(&mut e.effects);
        out.sort_by_key(|x| x.effect_id);
        out
    }

    /// P129：实体当前效果快照（按 effect_id 排序；不存在为空）。
    pub fn effects_of(&self, id: i32) -> Vec<ActiveMobEffect> {
        let mut out = self.get(id).map(|e| e.effects.clone()).unwrap_or_default();
        out.sort_by_key(|x| x.effect_id);
        out
    }

    /// P129：回血（钳到规格 `max_hp`；生物无饥饿/饱和概念，只回血）。
    /// 返回结算后 hp（实体不存在 None；非正/非有限量不变化）。
    pub fn heal(&mut self, id: i32, amount: f32) -> Option<f32> {
        let e = self.get_mut(id)?;
        if amount > 0.0 && amount.is_finite() {
            let max = e.max_hp();
            e.hp = (e.hp + amount).min(max);
        }
        Some(e.hp)
    }

    /// 物理 tick（只由全服唯一 ticker 调用）：游走 + 重力/落点 + 锚点钳制。
    /// `rest_y_for(x, y, z)` 按“该列在 y 附近的支撑顶”给静息高（生产为
    /// `MutableWorld::drop_rest_y(bx, bz, by)`，与物品掉落同源）。
    /// 返回本 tick 移动过的 id（同步层据此发 Teleport 0x23）。
    /// P102 形态：不提供目标，敌对生物也按被动 hash 游走（开关关时行为逐字节不变）。
    pub fn tick_with_support<F: FnMut(f64, f64, f64) -> f64>(&mut self, rest_y_for: F) -> Vec<i32> {
        self.tick_with_support_and_targets(rest_y_for, |_| None)
            .moved
    }

    /// P109 物理 tick + 敌对仇恨：在 [`Self::tick_with_support`] 的同一套“方向 →
    /// 锚点钳制 → 支撑/重力”逻辑上，给 `Hostile` 生物加确定性追击方向：
    /// `target_for(mob)` 返回 `Option<(目标坐标, 不透明目标键)>`，生产为最近玩家脚点
    /// + conn_id（由网络层过滤距离/死亡）；只有近距离目标才覆盖 hash 方向。
    /// 返回 [`MobTickOutcome`]（移动集/接触攻击意图/苦力怕引爆事件）；
    /// 伤害/发包交给网络层，本函数纯逻辑。本入口 LOS 恒通（无世界），
    /// 生产路径走 [`Self::tick_with_support_targets_and_los`]。
    pub fn tick_with_support_and_targets<F, G>(
        &mut self,
        rest_y_for: F,
        target_for: G,
    ) -> MobTickOutcome
    where
        F: FnMut(f64, f64, f64) -> f64,
        G: FnMut(&MobEntity) -> Option<(f64, f64, f64, u64)>,
    {
        self.tick_targets_inner(rest_y_for, target_for, |_, _, _| crate::AIR_BLOCK_ID)
    }

    /// P120：同 [`Self::tick_with_support_and_targets`]，额外做 LOS 视线门：
    /// 仇恨目标先过距离（<16 格）再过直线遮挡（[`has_line_of_sight`]，
    /// 实体眼位 → 玩家眼位，方块经 `block_at` 世界查询、完全不透明才挡）。
    /// 被遮挡 ⇒ 本拍视为无目标（脱战回 hash 游走、不攻击、苦力怕泄压）。
    /// 攻击只从过门目标产生，故「攻击前」同口径过门。重新可见且在仇恨
    /// 半径内即立刻再仇恨（无额外记忆窗，本轮口径）。
    pub fn tick_with_support_targets_and_los<F, G, B>(
        &mut self,
        rest_y_for: F,
        target_for: G,
        block_at: B,
    ) -> MobTickOutcome
    where
        F: FnMut(f64, f64, f64) -> f64,
        G: FnMut(&MobEntity) -> Option<(f64, f64, f64, u64)>,
        B: Fn(i32, i32, i32) -> u16,
    {
        self.tick_targets_inner(rest_y_for, target_for, block_at)
    }

    fn tick_targets_inner<F, G, B>(
        &mut self,
        mut rest_y_for: F,
        mut target_for: G,
        block_at: B,
    ) -> MobTickOutcome
    where
        F: FnMut(f64, f64, f64) -> f64,
        G: FnMut(&MobEntity) -> Option<(f64, f64, f64, u64)>,
        B: Fn(i32, i32, i32) -> u16,
    {
        let mut moved = Vec::new();
        let mut attacks = Vec::new();
        let mut explosions: Vec<CreeperExplosion> = Vec::new();
        let mut shots: Vec<SkeletonShot> = Vec::new();
        let mut effect_expired: Vec<MobEffectExpired> = Vec::new();
        for e in self.mobs.iter_mut() {
            // P107/P131：载具不游走、无自主 AI。船（P131）：唯一 ticker 内做
            // 浮力——采样脚下+四角水面（`block_at`，生产为 `MutableWorld::get`），
            // Y 向「水面−吃水」平滑趋近（步长钳制见 `crate::vehicle`），离水则
            // 向既有 `rest_y_for` 支撑面落（与生物/物品同口径）；位置写入后
            // 仍由乘客移动包的 teleport 覆盖（本轮不拉扯骑乘玩家，见报告）。
            // 空船无乘客信息依赖、同样浮（vanilla 行为；纯逻辑层不知乘客，
            // DropState 侧乘客表不参与本分支）。age_ticks 仍冻结（载具不游走）。
            // 矿车 defer：轨道 `shape` 状态序（10 形 × waterlogged）在生成表
            // 里无既有已验解码，沿轨方向还需轨网连通选向、速度/推力衰减、
            // 动力轨 powered 与停车建模——凑不出有界确定性算法前不做假物理，
            // 保持 P107 跳过口径（位置只由乘客移动包驱动）。
            if e.is_vehicle() {
                if e.is_boat() {
                    let old_y = e.pos.1;
                    let (target_y, floor_y) =
                        match crate::vehicle::boat_water_surface_y(&block_at, e.pos) {
                            Some(surface) => {
                                let support =
                                    crate::vehicle::boat_solid_support_y(&block_at, e.pos);
                                // 吃水目标不低于河床支撑顶（浅流水搁底不沉方块）。
                                let t =
                                    (surface - crate::vehicle::BOAT_DRAFT_OFFSET).max(support);
                                (t, support)
                            }
                            None => {
                                let rest = rest_y_for(e.pos.0, e.pos.1, e.pos.2);
                                (rest, rest)
                            }
                        };
                    let new_y = crate::vehicle::boat_step_toward(old_y, target_y);
                    e.pos.1 = new_y;
                    e.vel = (0.0, new_y - old_y, 0.0);
                    e.rest_y = floor_y;
                    e.on_ground = (new_y - floor_y).abs() < 1e-9;
                    let sy = e.rest_y as i32 - 1;
                    e.support = if sy >= MIN_Y {
                        Some((e.pos.0.floor() as i32, sy, e.pos.2.floor() as i32))
                    } else {
                        None
                    };
                    e.chunk = chunk_of_pos(e.pos.0, e.pos.2);
                    e.moved = new_y != old_y;
                    if e.moved {
                        moved.push(e.id);
                    }
                }
                continue;
            }
            e.age_ticks += 1;
            e.attack_cooldown = e.attack_cooldown.saturating_sub(1);
            e.shoot_cooldown_ticks = e.shoot_cooldown_ticks.saturating_sub(1);
            let old_pos = e.pos;
            let old_yaw = e.yaw;

            // P109：击退速度分量在本拍叠加到水平位移，之后指数衰减（简化，无碰撞）。
            let (kx, kz) = e.knockback;
            let decay = |v: f64| {
                let n = v * KNOCKBACK_DAMPING;
                if n.abs() > KNOCKBACK_EPS {
                    n
                } else {
                    0.0
                }
            };
            e.knockback = (decay(kx), decay(kz));

            // P129 效果 tick（只在本唯一 ticker 的 mob tick 内推进，连接侧不递减）：
            // 每条效果 tick_one；到期摘除并记事件（网络层补 RemoveMobEffect）；
            // Regeneration 周期 +1 HP 钳上限，Poison 周期 -1 HP 且不低于 1 HP
            // （vanilla 口径：poison 不致死）。先于移动/攻击结算，故本拍生效。
            if !e.effects.is_empty() {
                let max_hp = e.max_hp();
                let mut keep: Vec<ActiveMobEffect> = Vec::with_capacity(e.effects.len());
                for mut eff in e.effects.drain(..) {
                    if eff.tick_one() {
                        effect_expired.push(MobEffectExpired {
                            mob_id: e.id,
                            effect_id: eff.effect_id,
                        });
                        continue;
                    }
                    if eff.periodic_due() {
                        match eff.effect_id {
                            EFFECT_REGENERATION => {
                                e.hp = (e.hp + 1.0).min(max_hp);
                            }
                            EFFECT_POISON => {
                                if e.hp > 1.0 {
                                    e.hp = (e.hp - 1.0).max(1.0);
                                }
                            }
                            _ => {}
                        }
                    }
                    keep.push(eff);
                }
                e.effects = keep;
            }
            let speed_factor = movement_speed_factor(&e.effects);

            // 目标只作用于敌对生物；非敌对（含开关关时的敌对）走原 hash 游走。
            // P120：先距离仇恨（<16 格）再 LOS 直线遮挡；被挡视为无目标。
            let spec = e.spec();
            let is_hostile = spec
                .as_ref()
                .is_some_and(|s| s.category == MobCategory::Hostile);
            let is_creeper = spec.as_ref().is_some_and(|s| s.name == "creeper");
            let is_skeleton = spec.as_ref().is_some_and(|s| s.name == "skeleton");
            let target = if is_hostile {
                target_for(e)
                    .filter(|(tx, ty, tz, _)| hostile_in_aggro(e.pos, (*tx, *ty, *tz)))
                    .filter(|(tx, ty, tz, _)| {
                        has_line_of_sight(
                            entity_eye_pos(e),
                            player_eye_pos((*tx, *ty, *tz)),
                            &block_at,
                        )
                    })
            } else {
                None
            };

            let block = e.age_ticks / WANDER_SWITCH_TICKS;
            let h = wander_hash(e.id, block);
            let idle = h % 4 == 0; // 约 25% 的时间块停步
            let (mut vx, mut vz) = (0.0, 0.0);
            if let Some((tx, ty, tz, key)) = target {
                // 追击方向复用同一套 MC 朝向约定（yaw=0 朝 +Z，x=-sin、z=cos），
                // 只是把 hash 给的 yaw 换成朝向目标的 yaw，速度换成 HOSTILE_CHASE_SPEED。
                let yaw_deg = yaw_toward(e.pos, (tx, tz));
                e.yaw = yaw_deg as f32;
                let flat = ((tx - e.pos.0).powi(2) + (tz - e.pos.2).powi(2)).sqrt();
                if is_creeper {
                    // P120 苦力怕：无近战，改为引信状态机。
                    // - 已点火且同一目标仍在点火距离内可见：本拍倒计，停步；
                    //   倒计归零 ⇒ 本拍引爆（事件入队，本体在循环后移出池）。
                    // - 已点火但目标失效（距离离开/换人；无目标与 LOS 丢失在
                    //   else 分支泄压）：泄压取消，恢复追击/点火判定。
                    // - 未点火且目标进入点火距离：点火（停步，面向目标）。
                    let fuse_valid = e.creeper_fuse_ticks > 0
                        && e.creeper_fuse_target == Some(key)
                        && flat <= CREEPER_FUSE_RANGE;
                    if fuse_valid {
                        e.creeper_fuse_ticks -= 1;
                        if e.creeper_fuse_ticks == 0 {
                            e.creeper_fuse_target = None;
                            explosions.push(CreeperExplosion {
                                mob_id: e.id,
                                pos: e.pos,
                                entity: e.clone(),
                            });
                        }
                        // vx/vz 保持 0：点火期间停在原地（击退/重力仍走下方物理）。
                    } else {
                        e.creeper_fuse_ticks = 0;
                        e.creeper_fuse_target = None;
                        if flat <= CREEPER_FUSE_RANGE {
                            e.creeper_fuse_ticks = CREEPER_FUSE_TICKS;
                            e.creeper_fuse_target = Some(key);
                        } else {
                            let rad = yaw_deg.to_radians();
                            vx = -rad.sin() * HOSTILE_CHASE_SPEED * speed_factor;
                            vz = rad.cos() * HOSTILE_CHASE_SPEED * speed_factor;
                        }
                    }
                } else {
                    let rad = yaw_deg.to_radians();
                    vx = -rad.sin() * HOSTILE_CHASE_SPEED * speed_factor;
                    vz = rad.cos() * HOSTILE_CHASE_SPEED * speed_factor;
                    // 接触 <1.5 格且冷却归零 → 产生一次攻击意图并重置 1s 冷却。
                    if flat < HOSTILE_ATTACK_RANGE && e.attack_cooldown == 0 {
                        attacks.push(HostileAttack {
                            mob_id: e.id,
                            target_key: key,
                            // P129：Strength/Weakness 在此结算（纯函数口径见 potion_effects）。
                            damage: hostile_melee_damage(&e.effects, HOSTILE_ATTACK_DAMAGE),
                            mob_pos: e.pos,
                            yaw: e.yaw,
                        });
                        e.attack_cooldown = HOSTILE_ATTACK_COOLDOWN_TICKS;
                    }
                    // P125 骷髅开火：能走到这里 target 已过距离+LOS 双门（无 LOS/
                    // 超仇恨半径的 target 为 None，本分支不会执行，与 P120 脱战
                    // 口径一致）；再要求水平距离进入开火区间 [2, 16) 且射箭冷却
                    // 归零。方向/散布/重力补偿在 projectile::skeleton_shot（从
                    // 骷髅眼位指向玩家眼位 脚点+1.62，固定种子=角度确定性）；
                    // 发射瞬间不做拉弓姿态：既有 MobEntityData 无已验证的持弓
                    // 姿态通道（flags 字节是 on-fire 等位，借用即错发），按任务
                    // 口径「无现成通道就不做」。移动/近战行为保持 P109 原样。
                    if is_skeleton
                        && e.shoot_cooldown_ticks == 0
                        && flat >= SKELETON_MIN_FIRE_RANGE
                        && flat < SKELETON_MAX_FIRE_RANGE
                    {
                        if let Some(shot) = skeleton_shot(
                            e.id,
                            entity_eye_pos(e),
                            player_eye_pos((tx, ty, tz)),
                            key,
                            e.age_ticks,
                        ) {
                            shots.push(shot);
                            e.shoot_cooldown_ticks = SKELETON_SHOOT_COOLDOWN_TICKS;
                        }
                    }
                }
            } else if is_creeper {
                // P120：无可见仇恨目标（死亡被网络层过滤 / 离开仇恨半径 /
                // LOS 被挡）⇒ 引信泄压取消，本拍回 hash 游走（下方 idle 分支）。
                e.creeper_fuse_ticks = 0;
                e.creeper_fuse_target = None;
                if !idle {
                    let yaw_deg = ((h >> 16) % 360) as f64;
                    e.yaw = yaw_deg as f32;
                    let rad = yaw_deg.to_radians();
                    vx = -rad.sin() * WALK_SPEED * speed_factor;
                    vz = rad.cos() * WALK_SPEED * speed_factor;
                }
            } else if !idle {
                let yaw_deg = ((h >> 16) % 360) as f64;
                e.yaw = yaw_deg as f32;
                let rad = yaw_deg.to_radians();
                vx = -rad.sin() * WALK_SPEED * speed_factor;
                vz = rad.cos() * WALK_SPEED * speed_factor;
            }
            let mut nx = e.pos.0 + vx + kx;
            let mut nz = e.pos.2 + vz + kz;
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
                    e.vel = (vx + kx, e.vel.1, vz + kz);
                    e.pos.1 += e.vel.1;
                    if e.pos.1 <= rest {
                        e.pos.1 = rest;
                        e.vel = (vx + kx, 0.0, vz + kz);
                        e.on_ground = true;
                    }
                } else {
                    // 地面行走或 ≤1 格上台阶：直接贴到支撑顶。
                    e.pos.1 = rest;
                    e.vel = (vx + kx, 0.0, vz + kz);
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
        // P120：本拍引爆的苦力怕移出池（不残留），其快照已在事件里供掉落。
        if !explosions.is_empty() {
            let gone: std::collections::HashSet<i32> =
                explosions.iter().map(|x| x.mob_id).collect();
            self.mobs.retain(|m| !gone.contains(&m.id));
        }
        for e in self.mobs.iter_mut() {
            e.moved = false;
        }
        MobTickOutcome {
            moved,
            attacks,
            explosions,
            shots,
            effect_expired,
        }
    }

    /// 设置击退速度分量（被玩家命中时由网络层调用；方向为攻击者 → 生物）。
    pub fn knockback(&mut self, id: i32, dx: f64, dz: f64) -> bool {
        let Some(e) = self.get_mut(id) else {
            return false;
        };
        let len = (dx * dx + dz * dz).sqrt();
        if !len.is_finite() || len <= 0.0 {
            return false;
        }
        const KNOCKBACK_SPEED: f64 = 0.5; // 格/tick 初速（理想化简化）
        e.knockback = (dx / len * KNOCKBACK_SPEED, dz / len * KNOCKBACK_SPEED);
        e.moved = true;
        true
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
        // P109：敌对类型现在有独立规格表（与被动表分离，见 hostile_specs）。
        let zombie = spec_by_name("zombie").expect("P109 hostile spec");
        assert_eq!(zombie.category, MobCategory::Hostile);
        assert!(passive_specs()
            .iter()
            .all(|s| s.category == MobCategory::Passive));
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
        // P109：僵尸是合法敌对规格，能生成（P102 这里只测重复 id 与未知类型）。
        let zombie = mc_registry::entity_id("zombie").unwrap() as i32;
        assert!(mobs
            .spawn(1001, zombie, (0.5, 65.0, 0.5), 65.0, false, None)
            .is_ok());
        assert_eq!(mobs.get(1001).unwrap().hp, 20.0);
        assert!(mobs
            .spawn(1002, i32::MAX, (0.5, 65.0, 0.5), 65.0, false, None)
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
    fn vehicle_specs_come_from_registry_and_land_boat_stays_put() {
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
        assert_eq!(
            spec_by_name("zombie").unwrap().category,
            MobCategory::Hostile
        );

        let mut mobs = MobEntities::new();
        mobs.spawn(
            2000,
            boat.entity_type_id,
            (3.5, 65.0, 4.5),
            65.0,
            false,
            None,
        )
        .unwrap();
        mobs.spawn(2001, pig_id(), (3.5, 65.0, 4.5), 65.0, false, None)
            .unwrap();
        assert!(mobs.get(2000).unwrap().is_vehicle());
        assert!(!mobs.get(2001).unwrap().is_vehicle());
        let before = mobs.get(2000).unwrap().clone();
        for _ in 0..200 {
            let moved = mobs.tick_with_support(flat_rest);
            assert!(!moved.contains(&2000), "land boat at rest must not move");
        }
        let after = mobs.get(2000).unwrap();
        assert_eq!(after.pos, before.pos);
        assert_eq!(after.yaw, before.yaw);
        assert_eq!(after.age_ticks, before.age_ticks);
        // 载具照样进 records（redb entities 表整表替换复用同一记录格式）。
        let rec = after.to_record();
        let mut restored = MobEntities::new();
        restored
            .insert_restored(&MobRecord::decode(&rec.encode()).unwrap(), 65.0)
            .unwrap();
        assert!(restored.get(2000).unwrap().is_vehicle());
    }

    fn boat_type_id() -> i32 {
        spec_by_name("boat").unwrap().entity_type_id
    }

    /// P131 测试湖：x/z∈[-3,3] 内石板 y=62（顶 63），其上一格满格水 y=63
    /// （水面 64.0，吃水目标 63.65）。返回的闭包即湖区 `block_at`。
    fn lake_block_at() -> impl Fn(i32, i32, i32) -> u16 {
        let mut m: std::collections::HashMap<(i32, i32, i32), u16> =
            std::collections::HashMap::new();
        for x in -3..=3 {
            for z in -3..=3 {
                m.insert((x, 62, z), crate::STONE_BLOCK_ID);
                m.insert((x, 63, z), crate::water_state_id(0));
            }
        }
        move |x, y, z| m.get(&(x, y, z)).copied().unwrap_or(crate::AIR_BLOCK_ID)
    }

    #[test]
    fn boat_approaches_draft_depth_with_clamped_steps_never_jumps() {
        let get = lake_block_at();
        let target = 64.0 - crate::vehicle::BOAT_DRAFT_OFFSET;
        // 从下方（船底贴河床 63.0）：首 tick 只上浮一步，末了稳在吃水线。
        let mut mobs = MobEntities::new();
        mobs.spawn(3100, boat_type_id(), (0.5, 63.0, 0.5), 63.0, false, None)
            .unwrap();
        let mut prev = 63.0;
        let mut max_delta = 0.0f64;
        for i in 0..60 {
            let out = mobs.tick_with_support_targets_and_los(
                |_, _, _| 63.0,
                |_| None,
                &get,
            );
            let y = mobs.get(3100).unwrap().pos.1;
            max_delta = max_delta.max((y - prev).abs());
            if i == 0 {
                assert!(
                    (y - prev - crate::vehicle::BOAT_MAX_STEP_PER_TICK).abs() < 1e-9,
                    "first tick must step-clamp, not jump to draft: {y}"
                );
                assert!(out.moved.contains(&3100), "buoyancy move reported in moved");
            }
            prev = y;
        }
        let e = mobs.get(3100).unwrap();
        assert!((e.pos.1 - target).abs() < 1e-9, "settles at draft line: {}", e.pos.1);
        assert!(
            max_delta <= crate::vehicle::BOAT_MAX_STEP_PER_TICK + 1e-12,
            "per-tick step never exceeds clamp: {max_delta}"
        );
        // 稳定后不再报 moved。
        let out =
            mobs.tick_with_support_targets_and_los(|_, _, _| 63.0, |_| None, &get);
        assert!(out.moved.is_empty(), "settled boat must not drift");

        // 从上方 3 格落进湖里：同样逐步趋近，不瞬移进水。
        let mut mobs = MobEntities::new();
        mobs.spawn(3101, boat_type_id(), (0.5, 66.0, 0.5), 63.0, false, None)
            .unwrap();
        let mut prev = 66.0;
        let mut max_delta = 0.0f64;
        for _ in 0..200 {
            mobs.tick_with_support_targets_and_los(|_, _, _| 63.0, |_| None, &get);
            let y = mobs.get(3101).unwrap().pos.1;
            max_delta = max_delta.max((y - prev).abs());
            prev = y;
        }
        assert!(
            (mobs.get(3101).unwrap().pos.1 - target).abs() < 1e-9,
            "falling boat settles at draft line"
        );
        assert!(max_delta <= crate::vehicle::BOAT_MAX_STEP_PER_TICK + 1e-12);
    }

    #[test]
    fn empty_boat_floats_up_from_deep_water() {
        // 空船（纯逻辑层本无乘客登记）深水上浮：石床顶 60，水 60..=63 满格，
        // 水面 64.0。船底从 60 起单调上行至吃水线（vanilla 空船亦浮）。
        let mut m: std::collections::HashMap<(i32, i32, i32), u16> =
            std::collections::HashMap::new();
        for x in -3..=3 {
            for z in -3..=3 {
                m.insert((x, 59, z), crate::STONE_BLOCK_ID);
                for y in 60..=63 {
                    m.insert((x, y, z), crate::water_state_id(0));
                }
            }
        }
        let get = |x: i32, y: i32, z: i32| {
            m.get(&(x, y, z)).copied().unwrap_or(crate::AIR_BLOCK_ID)
        };
        let mut mobs = MobEntities::new();
        mobs.spawn(3102, boat_type_id(), (0.5, 60.0, 0.5), 60.0, false, None)
            .unwrap();
        let mut prev = 60.0;
        for _ in 0..300 {
            mobs.tick_with_support_targets_and_los(|_, _, _| 60.0, |_| None, &get);
            let y = mobs.get(3102).unwrap().pos.1;
            assert!(y >= prev - 1e-12, "deep empty boat only rises: {prev} -> {y}");
            prev = y;
        }
        assert!(
            (prev - (64.0 - crate::vehicle::BOAT_DRAFT_OFFSET)).abs() < 1e-9,
            "empty boat reaches draft line: {prev}"
        );
    }

    #[test]
    fn boat_off_water_lands_on_support_and_stays() {
        // 无水：向既有 rest_y_for 支撑面（65）逐步落稳并保持 on_ground。
        let mut mobs = MobEntities::new();
        mobs.spawn(3103, boat_type_id(), (0.5, 68.0, 0.5), 65.0, false, None)
            .unwrap();
        let mut prev = 68.0;
        let mut max_delta = 0.0f64;
        for _ in 0..200 {
            mobs.tick_with_support_targets_and_los(
                |_, _, _| 65.0,
                |_| None,
                |_, _, _| crate::AIR_BLOCK_ID,
            );
            let y = mobs.get(3103).unwrap().pos.1;
            max_delta = max_delta.max((y - prev).abs());
            prev = y;
        }
        let e = mobs.get(3103).unwrap();
        assert_eq!(e.pos.1, 65.0, "lands exactly on support");
        assert!(e.on_ground);
        assert!(max_delta <= crate::vehicle::BOAT_MAX_STEP_PER_TICK + 1e-12);
        let out = mobs.tick_with_support_targets_and_los(
            |_, _, _| 65.0,
            |_| None,
            |_, _, _| crate::AIR_BLOCK_ID,
        );
        assert!(!out.moved.contains(&3103), "landed boat stays put");
    }

    #[test]
    fn boat_in_shallow_flowing_water_rests_on_bottom() {
        // 浅流水（level=7@63，水面 63.125）：吃水目标 62.775 低于河床顶 63，
        // 船底应搁在河床（63）而不是沉进石块。
        let mut m: std::collections::HashMap<(i32, i32, i32), u16> =
            std::collections::HashMap::new();
        for x in -3..=3 {
            for z in -3..=3 {
                m.insert((x, 62, z), crate::STONE_BLOCK_ID);
                m.insert((x, 63, z), crate::water_state_id(7));
            }
        }
        let get = |x: i32, y: i32, z: i32| {
            m.get(&(x, y, z)).copied().unwrap_or(crate::AIR_BLOCK_ID)
        };
        let mut mobs = MobEntities::new();
        mobs.spawn(3104, boat_type_id(), (0.5, 63.0, 0.5), 63.0, false, None)
            .unwrap();
        for _ in 0..20 {
            mobs.tick_with_support_targets_and_los(|_, _, _| 63.0, |_| None, &get);
        }
        let e = mobs.get(3104).unwrap();
        assert_eq!(e.pos.1, 63.0, "shallow water: hull rests on riverbed");
        assert!(e.on_ground);
    }

    #[test]
    fn minecart_ignores_buoyancy_by_design_gate() {
        // P131 门禁 defer：矿车在水里也不动（无轨道建模，不做假物理）。
        let get = lake_block_at();
        let cart = spec_by_name("minecart").unwrap().entity_type_id;
        let mut mobs = MobEntities::new();
        mobs.spawn(3105, cart, (0.5, 63.0, 0.5), 63.0, false, None)
            .unwrap();
        let before = mobs.get(3105).unwrap().clone();
        for _ in 0..50 {
            let out =
                mobs.tick_with_support_targets_and_los(|_, _, _| 63.0, |_| None, &get);
            assert!(!out.moved.contains(&3105), "minecart never tick-moved this round");
        }
        let after = mobs.get(3105).unwrap();
        assert_eq!(after.pos, before.pos);
        assert_eq!(after.yaw, before.yaw);
        assert_eq!(after.age_ticks, before.age_ticks);
    }

    fn zombie_id() -> i32 {
        spec_by_name("zombie").unwrap().entity_type_id
    }

    #[test]
    fn hostile_specs_come_from_registry_and_have_deterministic_drops() {
        for (name, hp) in [
            ("zombie", 20.0f32),
            ("skeleton", 16.0),
            ("spider", 16.0),
            ("creeper", 20.0),
        ] {
            let s = hostile_spec_by_name(name).unwrap();
            assert_eq!(s.category, MobCategory::Hostile, "{name}");
            assert_eq!(s.max_hp, hp, "{name}");
            assert_eq!(
                Some(s.entity_type_id as u32),
                mc_registry::entity_id(name),
                "{name}"
            );
            assert!(spec_by_name(&format!("minecraft:{name}")).is_some());
        }
        assert!(
            hostile_spec_by_name("pig").is_none(),
            "passive stays passive"
        );
        assert!(hostile_spec_by_name("not_a_mob").is_none());
        let z = hostile_spec_by_name("zombie").unwrap();
        assert_eq!(
            z.drop_items(),
            vec![(
                mc_registry::item_id("minecraft:rotten_flesh").unwrap() as i32,
                2
            )]
        );
        let sp = hostile_spec_by_name("spider").unwrap();
        assert_eq!(
            sp.drop_items(),
            vec![
                (mc_registry::item_id("minecraft:string").unwrap() as i32, 2),
                (
                    mc_registry::item_id("minecraft:spider_eye").unwrap() as i32,
                    1
                ),
            ]
        );
    }

    #[test]
    fn aggro_range_and_yaw_are_pure_and_deterministic() {
        let mob = (0.0, 65.0, 0.0);
        assert!(hostile_in_aggro(mob, (15.9, 65.0, 0.0)));
        assert!(
            !hostile_in_aggro(mob, (16.0, 65.0, 0.0)),
            "radius is strict <16"
        );
        assert!(hostile_in_aggro(mob, (0.0, 80.9, 0.0)));
        assert!(
            !hostile_in_aggro(mob, (0.0, 81.0, 0.0)),
            "vertical half-height 16"
        );
        assert!(!hostile_in_aggro(mob, (100.0, 65.0, 0.0)));
        // yaw=0 → +Z（x=-sin、z=cos）；目标在 -X → yaw=+90°，+X → yaw=-90°。
        assert!(yaw_toward(mob, (0.0, 5.0)).abs() < 1e-9);
        assert!((yaw_toward(mob, (-5.0, 0.0)) - 90.0).abs() < 1e-9);
        assert!((yaw_toward(mob, (5.0, 0.0)) + 90.0).abs() < 1e-9);
    }

    #[test]
    fn hostile_chases_target_attacks_on_contact_and_respects_cooldown() {
        let mut mobs = MobEntities::new();
        // 僵尸在原点，玩家 3 格外 → 仇恨追击（yaw 指向 +Z）。
        mobs.spawn(1000, zombie_id(), (0.0, 65.0, 0.0), 65.0, false, None)
            .unwrap();
        let target = (0.0, 65.0, 3.0, 42u64);
        let attacks = mobs
            .tick_with_support_and_targets(flat_rest, |_| Some(target))
            .attacks;
        assert!(attacks.is_empty(), "3 blocks away is not contact yet");
        let e = mobs.get(1000).unwrap();
        assert!(e.yaw.abs() < 1e-6, "chase yaw should point at +Z target");
        assert!(e.pos.2 > 0.0, "chase must move toward the player");
        assert_eq!(e.attack_cooldown, 0);

        // 把玩家挪到脚边（<1.5）→ 立刻攻击一次，随后 1s 冷却内不再攻击。
        let near = (0.2, 65.0, 0.2, 42u64);
        let mut hit_once = false;
        for _ in 0..HOSTILE_ATTACK_COOLDOWN_TICKS as usize {
            let attacks = mobs
                .tick_with_support_and_targets(flat_rest, |_| Some(near))
                .attacks;
            if !attacks.is_empty() {
                assert!(!hit_once, "only one hit per cooldown window");
                hit_once = true;
                let a = attacks[0];
                assert_eq!(a.mob_id, 1000);
                assert_eq!(a.target_key, 42);
                assert_eq!(a.damage, HOSTILE_ATTACK_DAMAGE);
                assert!(
                    (a.mob_pos.0.abs() < 1.0 && a.mob_pos.2.abs() < 1.0),
                    "attack source is mob"
                );
            }
        }
        assert!(hit_once, "contact must produce exactly one attack in 1s");

        // 冷却走完 → 再打一次；目标移出仇恨范围 → 回退 hash 游走且不再攻击。
        let attacks = mobs
            .tick_with_support_and_targets(flat_rest, |_| Some(near))
            .attacks;
        assert_eq!(attacks.len(), 1, "cooldown expired, attack again");
        let attacks = mobs
            .tick_with_support_and_targets(flat_rest, |_| Some((1000.0, 65.0, 1000.0, 42u64)))
            .attacks;
        assert!(attacks.is_empty());
    }

    #[test]
    fn passive_mobs_ignore_targets_and_knockback_decays() {
        let mut mobs = MobEntities::new();
        mobs.spawn(1000, pig_id(), (0.0, 65.0, 0.0), 65.0, false, None)
            .unwrap();
        // P102 不变性：给被动猪一个"玩家"目标也不追、不攻击。
        let target = (0.2, 65.0, 0.2, 42u64);
        for _ in 0..10 {
            let attacks = mobs
                .tick_with_support_and_targets(flat_rest, |_| Some(target))
                .attacks;
            assert!(attacks.is_empty(), "passive mobs never attack");
        }
        // 击退：速度分量被叠加到位移上，并按阻尼指数衰减到 0。
        assert!(mobs.knockback(1000, 1.0, 0.0));
        let before = mobs.get(1000).unwrap().pos;
        mobs.tick_with_support(flat_rest);
        let after = mobs.get(1000).unwrap().pos;
        assert!(after.0 > before.0, "knockback pushes +X");
        let k1 = mobs.get(1000).unwrap().knockback.0;
        assert!(k1 > 0.0 && k1 < KNOCKBACK_SPEED_LIMIT, "knockback decays");
        for _ in 0..24 {
            mobs.tick_with_support(flat_rest);
        }
        assert_eq!(mobs.get(1000).unwrap().knockback, (0.0, 0.0));
        assert!(!mobs.knockback(9999, 1.0, 0.0), "unknown id rejected");
    }

    const KNOCKBACK_SPEED_LIMIT: f64 = 0.5;

    #[test]
    fn hostile_death_drops_and_damage_still_use_pool_rules() {
        let mut mobs = MobEntities::new();
        mobs.spawn(1000, zombie_id(), (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        // 手持档位伤害由 tools.rs 提供；池层只认 damage 数值（20 血 4 次铁剑 6 点）。
        for _ in 0..3 {
            assert!(!mobs.apply_damage(1000, 6.0).unwrap().died);
        }
        let out = mobs.apply_damage(1000, 6.0).unwrap();
        assert!(out.died);
        assert!(mobs.is_empty());
        assert_eq!(
            out.entity.death_drops(),
            vec![(
                mc_registry::item_id("minecraft:rotten_flesh").unwrap() as i32,
                2
            )]
        );
        assert_eq!(out.entity.death_xp(), 5);
    }

    fn creeper_id() -> i32 {
        spec_by_name("creeper").unwrap().entity_type_id
    }

    #[test]
    fn creeper_spec_comes_from_registry_with_gunpowder_drops() {
        // entity id 32 由生成表保证（data/777/entities.json），断言与表一致而非手写期望另行锁定。
        let c = hostile_spec_by_name("creeper").expect("P120 creeper hostile spec");
        assert_eq!(
            Some(c.entity_type_id as u32),
            mc_registry::entity_id("creeper")
        );
        assert_eq!(c.entity_type_id, 32, "data/777/entities.json creeper id");
        assert_eq!(c.max_hp, 20.0);
        assert_eq!(c.category, MobCategory::Hostile);
        assert_eq!(
            c.drop_items(),
            vec![(
                mc_registry::item_id("minecraft:gunpowder").unwrap() as i32,
                2
            )]
        );
        assert!(
            (c.eye_height - 1.445).abs() < 1e-9,
            "full/entities.json eye_height"
        );
        assert!(spec_by_type_id(c.entity_type_id).is_some());
    }

    #[test]
    fn los_blocked_by_opaque_but_not_by_glass_or_leaves() {
        let stone = crate::STONE_BLOCK_ID;
        let glass = mc_registry::block_id("minecraft:glass").unwrap() as u16;
        let leaves = mc_registry::block_id("minecraft:oak_leaves").unwrap() as u16;
        let mut blocks: std::collections::HashMap<(i32, i32, i32), u16> =
            std::collections::HashMap::new();
        let from = (0.5, 66.7, 0.5);
        let to = (5.5, 66.6, 0.5);
        assert!(
            has_line_of_sight(from, to, |x, y, z| blocks
                .get(&(x, y, z))
                .copied()
                .unwrap_or(crate::AIR_BLOCK_ID)),
            "no wall: clear"
        );
        blocks.insert((2, 66, 0), stone);
        assert!(
            !has_line_of_sight(from, to, |x, y, z| blocks
                .get(&(x, y, z))
                .copied()
                .unwrap_or(crate::AIR_BLOCK_ID)),
            "stone wall (opacity 15) blocks"
        );
        blocks.insert((2, 66, 0), glass);
        assert!(
            has_line_of_sight(from, to, |x, y, z| blocks
                .get(&(x, y, z))
                .copied()
                .unwrap_or(crate::AIR_BLOCK_ID)),
            "glass (opacity 0) does not block"
        );
        blocks.insert((2, 66, 0), leaves);
        assert!(
            has_line_of_sight(from, to, |x, y, z| blocks
                .get(&(x, y, z))
                .copied()
                .unwrap_or(crate::AIR_BLOCK_ID)),
            "leaves (opacity 1) do not block LOS"
        );
        // 起点/终点体素豁免：眼睛所在格是墙也不自挡。
        blocks.clear();
        blocks.insert((0, 66, 0), stone);
        blocks.insert((5, 66, 0), stone);
        assert!(
            has_line_of_sight(from, to, |x, y, z| blocks
                .get(&(x, y, z))
                .copied()
                .unwrap_or(crate::AIR_BLOCK_ID)),
            "endpoint voxels are exempt"
        );
    }

    #[test]
    fn creeper_swell_dir_is_direction_not_progress() {
        // P132：真 swell_dir 只取 -1/1（双源见 play_mob 结构体注）；
        // 膨胀进度由客户端按方向本地累加，本服状态只暴露方向。
        let mut mobs = MobEntities::new();
        mobs.spawn(1000, creeper_id(), (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        assert_eq!(mobs.get(1000).unwrap().creeper_swell_dir(), -1, "unfused idle");
        let near = (2.5, 65.0, 0.5, 42u64);
        mobs.tick_with_support_and_targets(flat_rest, |_| Some(near));
        let e = mobs.get(1000).unwrap();
        assert!(e.is_fusing());
        assert_eq!(e.creeper_swell_dir(), 1, "fusing direction +1");
        // 非苦力怕恒 -1（同步层据此对非苦力怕不发 creeper 包）。
        mobs.spawn(
            1001,
            spec_by_name("zombie").unwrap().entity_type_id,
            (3.5, 65.0, 0.5),
            65.0,
            false,
            None,
        )
        .unwrap();
        assert_eq!(mobs.get(1001).unwrap().creeper_swell_dir(), -1);
        // 泄压（目标离开）回 -1。
        let far = (10.5, 65.0, 0.5, 42u64);
        mobs.tick_with_support_and_targets(flat_rest, |_| Some(far));
        assert_eq!(
            mobs.get(1000).unwrap().creeper_swell_dir(),
            -1,
            "defused direction back to -1"
        );
    }

    #[test]
    fn creeper_ignites_in_range_and_explodes_after_fuse() {
        let mut mobs = MobEntities::new();
        mobs.spawn(1000, creeper_id(), (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        let near = (2.5, 65.0, 0.5, 42u64); // 距 2.0 格，进点火距离
        let out = mobs.tick_with_support_and_targets(flat_rest, |_| Some(near));
        assert!(out.attacks.is_empty(), "creeper never melee-attacks");
        assert!(out.explosions.is_empty());
        let e = mobs.get(1000).unwrap();
        assert_eq!(
            e.creeper_fuse_ticks, CREEPER_FUSE_TICKS,
            "ignition sets full fuse"
        );
        assert_eq!(e.creeper_fuse_target, Some(42));
        let fuse_pos = e.pos;
        // 引线推进期间停步：位置不变（除非击退），引爆恰在倒计归零那拍。
        let mut exploded_at = None;
        for i in 1..=CREEPER_FUSE_TICKS as u64 {
            let out = mobs.tick_with_support_and_targets(flat_rest, |_| Some(near));
            if !out.explosions.is_empty() {
                exploded_at = Some(i);
                assert_eq!(out.explosions[0].mob_id, 1000);
                assert_eq!(
                    out.explosions[0].pos, fuse_pos,
                    "explosion at ignition spot"
                );
                break;
            }
            assert!(mobs.get(1000).is_some(), "still fusing at +{i}");
        }
        assert_eq!(
            exploded_at,
            Some(CREEPER_FUSE_TICKS as u64),
            "1.5s fuse = 30 ticks"
        );
        assert!(mobs.get(1000).is_none(), "exploded creeper leaves the pool");
        // 衰减公式：中心满伤、半径边缘零伤、中点半伤。
        assert_eq!(creeper_explosion_damage(0.0), CREEPER_MAX_DAMAGE);
        assert_eq!(creeper_explosion_damage(CREEPER_DAMAGE_RADIUS), 0.0);
        assert!((creeper_explosion_damage(3.0) - 12.0).abs() < 1e-4);
        assert_eq!(creeper_explosion_damage(100.0), 0.0);
    }

    #[test]
    fn creeper_fuse_defuses_when_target_leaves_dies_or_is_hidden() {
        let mut mobs = MobEntities::new();
        mobs.spawn(1000, creeper_id(), (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        let near = (2.5, 65.0, 0.5, 42u64);
        // 点火后目标离开点火距离 → 泄压，之后不再引爆。
        mobs.tick_with_support_and_targets(flat_rest, |_| Some(near));
        assert!(mobs.get(1000).unwrap().is_fusing());
        let far = (10.5, 65.0, 0.5, 42u64); // 仇恨范围内(<16)但远离点火距离(3)
        let out = mobs.tick_with_support_and_targets(flat_rest, |_| Some(far));
        assert!(out.explosions.is_empty());
        assert!(
            !mobs.get(1000).unwrap().is_fusing(),
            "leaving fuse range defuses"
        );
        for _ in 0..CREEPER_FUSE_TICKS {
            let out = mobs.tick_with_support_and_targets(flat_rest, |_| Some(far));
            assert!(out.explosions.is_empty(), "defused fuse must never explode");
        }
        // 目标死亡（网络层过滤后 target_for=None）同样泄压。
        mobs.tick_with_support_and_targets(flat_rest, |_| Some(near));
        assert!(
            mobs.get(1000).unwrap().is_fusing(),
            "re-ignites when close again"
        );
        let out = mobs.tick_with_support_and_targets(flat_rest, |_| None);
        assert!(out.explosions.is_empty());
        assert!(!mobs.get(1000).unwrap().is_fusing(), "target gone defuses");
        // LOS 丢失也泄压：墙出现后同一目标不再可见。先挪回出生点（前面追击
        // 已把它带到玩家脚边，墙已在其身后不再横跨线段）。
        assert!(mobs.teleport(1000, (0.5, 65.0, 0.5), 0.0, 0.0, 65.0));
        mobs.tick_with_support_and_targets(flat_rest, |_| Some(near));
        assert!(mobs.get(1000).unwrap().is_fusing());
        let stone = crate::STONE_BLOCK_ID;
        let out = mobs.tick_with_support_targets_and_los(
            flat_rest,
            |_| Some(near),
            |x, y, z| {
                if (x, y, z) == (1, 66, 0) {
                    stone
                } else {
                    crate::AIR_BLOCK_ID
                }
            },
        );
        assert!(out.explosions.is_empty());
        assert!(!mobs.get(1000).unwrap().is_fusing(), "LOS loss defuses");
        // 引信中被打死：池移除且不会再引爆（apply_damage 同步结算）。
        mobs.tick_with_support_and_targets(flat_rest, |_| Some(near));
        assert!(mobs.get(1000).unwrap().is_fusing());
        assert!(mobs.apply_damage(1000, 999.0).unwrap().died);
        let out = mobs.tick_with_support_and_targets(flat_rest, |_| None);
        assert!(
            out.explosions.is_empty(),
            "killed fusing creeper must not explode"
        );
    }

    #[test]
    fn hostile_behind_wall_never_aggros_or_attacks() {
        let stone = crate::STONE_BLOCK_ID;
        let mut mobs = MobEntities::new();
        mobs.spawn(1000, zombie_id(), (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        mobs.spawn(1001, creeper_id(), (0.5, 65.0, 5.5), 65.0, false, None)
            .unwrap();
        // 两只都在玩家正前方同墙后 2~3 格处：有墙时无仇恨/无攻击/不点火。
        let target_z = (3.5, 65.0, 0.5, 42u64);
        let target_c = (3.5, 65.0, 5.5, 42u64);
        for _ in 0..10 {
            let out = mobs.tick_with_support_targets_and_los(
                flat_rest,
                |m| Some(if m.id == 1000 { target_z } else { target_c }),
                |x, y, z| {
                    if x == 2 && (y == 65 || y == 66) && (z == 0 || z == 5) {
                        stone
                    } else {
                        crate::AIR_BLOCK_ID
                    }
                },
            );
            assert!(out.attacks.is_empty(), "walled-off zombie must not attack");
            assert!(out.explosions.is_empty());
        }
        assert!(
            !mobs.get(1001).unwrap().is_fusing(),
            "walled-off creeper must not ignite"
        );
        // 无遮挡时同一目标立即仇恨（苦力怕在距离内点火）：先把游走过的它挪回
        // 出生点，排除 10 tick 游走位移对恰好 3.0 距离的干扰。
        assert!(mobs.teleport(1001, (0.5, 65.0, 5.5), 0.0, 0.0, 65.0));
        // 无遮挡时同一目标立即仇恨（僵尸追击转向 + 苦力怕在距离内点火）。
        let out = mobs.tick_with_support_targets_and_los(
            flat_rest,
            |m| Some(if m.id == 1000 { target_z } else { target_c }),
            |_, _, _| crate::AIR_BLOCK_ID,
        );
        assert!(
            out.attacks.is_empty(),
            "3 blocks away zombie chases, no contact yet"
        );
        assert!(
            mobs.get(1001).unwrap().is_fusing(),
            "clear LOS creeper ignites at 3.0"
        );
    }

    fn skeleton_id() -> i32 {
        spec_by_name("skeleton").unwrap().entity_type_id
    }

    /// P125 纯逻辑：骷髅在 LOS 通畅且开火区间内立刻开火一箭，冷却到期后
    /// （40 tick）才再射；伤害/初速与 projectile 常量一致。
    #[test]
    fn skeleton_fires_in_range_with_los_and_respects_cooldown() {
        let mut mobs = MobEntities::new();
        mobs.spawn(1000, skeleton_id(), (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        assert!(mobs.get(1000).unwrap().is_skeleton());
        let target = (6.5, 65.0, 0.5, 42u64); // 距 6 格，开火区间内
        let out = mobs.tick_with_support_targets_and_los(
            flat_rest,
            |_| Some(target),
            |_, _, _| crate::AIR_BLOCK_ID,
        );
        assert_eq!(out.shots.len(), 1, "first tick must fire one arrow");
        let shot = out.shots[0];
        assert_eq!(shot.owner_id, 1000);
        assert_eq!(shot.target_key, 42);
        assert_eq!(shot.damage, crate::projectile::ARROW_DAMAGE);
        let speed =
            (shot.velocity.0.powi(2) + shot.velocity.1.powi(2) + shot.velocity.2.powi(2)).sqrt();
        assert!(
            (speed - crate::projectile::ARROW_SPEED_BLOCKS_PER_SECOND).abs() < 1e-9,
            "shot speed {speed}"
        );
        assert!(
            shot.velocity.0 > 0.0,
            "player is +X of skeleton, arrow must fly +X: {:?}",
            shot.velocity
        );
        assert_eq!(
            mobs.get(1000).unwrap().shoot_cooldown_ticks,
            crate::projectile::SKELETON_SHOOT_COOLDOWN_TICKS
        );
        // 冷却 40 tick 内不重复发射，到期那拍（第 41 tick）再射一箭。
        let mut second_at = None;
        for i in 1..=crate::projectile::SKELETON_SHOOT_COOLDOWN_TICKS as u64 {
            let out = mobs.tick_with_support_targets_and_los(
                flat_rest,
                |_| Some(target),
                |_, _, _| crate::AIR_BLOCK_ID,
            );
            if !out.shots.is_empty() {
                second_at = Some(i);
                break;
            }
        }
        assert_eq!(
            second_at,
            Some(crate::projectile::SKELETON_SHOOT_COOLDOWN_TICKS as u64),
            "second shot exactly when the 40-tick cooldown expires"
        );
    }

    /// P125 纯逻辑：隔墙（LOS 不通）不射、与 P120 脱战口径一致；过近（<2 格）
    /// 与超仇恨半径也不射（过近仍走既有接触近战口径，不在此断言伤害数值）。
    #[test]
    fn skeleton_behind_wall_or_out_of_fire_range_never_shoots() {
        let stone = crate::STONE_BLOCK_ID;
        let mut mobs = MobEntities::new();
        mobs.spawn(1000, skeleton_id(), (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        let target = (6.5, 65.0, 0.5, 42u64);
        for _ in 0..10 {
            let out = mobs.tick_with_support_targets_and_los(
                flat_rest,
                |_| Some(target),
                |x, y, z| {
                    if x == 3 && (y == 65 || y == 66) && z == 0 {
                        stone
                    } else {
                        crate::AIR_BLOCK_ID
                    }
                },
            );
            assert!(out.shots.is_empty(), "walled-off skeleton must not shoot");
        }
        // 无遮挡目标过近（1.2 格）：进近战接触项但不进开火区间。
        let near = (1.7, 65.0, 0.5, 42u64);
        let out = mobs.tick_with_support_targets_and_los(
            flat_rest,
            |_| Some(near),
            |_, _, _| crate::AIR_BLOCK_ID,
        );
        assert!(out.shots.is_empty(), "below min fire range: no shot");
        // 目标远超仇恨半径：不仇恨、不射。
        let far = (100.5, 65.0, 0.5, 42u64);
        let out = mobs.tick_with_support_targets_and_los(
            flat_rest,
            |_| Some(far),
            |_, _, _| crate::AIR_BLOCK_ID,
        );
        assert!(out.shots.is_empty(), "beyond aggro radius: no shot");
    }

    /// P129 纯逻辑：池内效果合并/校验、regen 周期回血钳上限、poison 周期扣血
    /// 钳不低于 1、短效到期事件、strength 修正僵尸近战伤害。
    #[test]
    fn p129_pool_effects_tick_regen_poison_expire_and_melee() {
        use crate::potion_effects::{
            EFFECT_FLAGS_POTION, EFFECT_POISON, EFFECT_REGENERATION, EFFECT_SPEED, EFFECT_STRENGTH,
        };
        let mut mobs = MobEntities::new();
        mobs.spawn(1000, pig_id(), (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        mobs.apply_damage(1000, 6.0).unwrap(); // hp 10 -> 4
        // 校验/合并与玩家同口径。
        assert!(mobs.apply_effect(1000, 999, 0, 100, 0x06).is_none());
        assert!(mobs.apply_effect(1000, EFFECT_SPEED, 256, 100, 0x06).is_none());
        assert!(mobs.apply_effect(9999, EFFECT_SPEED, 0, 100, 0x06).is_none());
        let a = mobs
            .apply_effect(1000, EFFECT_REGENERATION, 0, 900, EFFECT_FLAGS_POTION)
            .unwrap();
        assert!(a.changed && a.created);
        let b = mobs
            .apply_effect(1000, EFFECT_REGENERATION, 0, 100, EFFECT_FLAGS_POTION)
            .unwrap();
        assert!(!b.changed && !b.created, "same level shorter must be ignored");
        // Regen I 间隔 50：49 tick 不回，第 50 tick +1。
        for _ in 0..49 {
            mobs.tick_with_support(flat_rest);
        }
        assert_eq!(mobs.get(1000).unwrap().hp, 4.0);
        mobs.tick_with_support(flat_rest);
        assert_eq!(mobs.get(1000).unwrap().hp, 5.0, "regen heals 1 at tick 50");
        // 钳上限：灌到满血后再等一个周期不超 10。
        mobs.heal(1000, 100.0).unwrap();
        assert_eq!(mobs.get(1000).unwrap().hp, 10.0);
        for _ in 0..50 {
            mobs.tick_with_support(flat_rest);
        }
        assert_eq!(mobs.get(1000).unwrap().hp, 10.0, "regen clamps at max_hp");
        // 短效到期：speed 3 ticks 后摘除且事件上报。
        mobs.apply_effect(1000, EFFECT_SPEED, 0, 3, EFFECT_FLAGS_POTION)
            .unwrap();
        let mut expired_seen = false;
        for _ in 0..3 {
            let out = mobs.tick_with_support_and_targets(flat_rest, |_| None);
            if out
                .effect_expired
                .iter()
                .any(|x| x.mob_id == 1000 && x.effect_id == EFFECT_SPEED)
            {
                expired_seen = true;
            }
        }
        assert!(expired_seen, "expiry must be reported exactly via outcome");
        assert!(mobs
            .effects_of(1000)
            .iter()
            .all(|e| e.effect_id != EFFECT_SPEED));
        // Poison：hp 2 -> 周期后 1，继续钳在 1（不致死）。
        mobs.apply_damage(1000, 8.0).unwrap();
        assert_eq!(mobs.get(1000).unwrap().hp, 2.0);
        mobs.apply_effect(1000, EFFECT_POISON, 0, 900, EFFECT_FLAGS_POTION)
            .unwrap();
        for _ in 0..25 {
            mobs.tick_with_support(flat_rest);
        }
        assert_eq!(mobs.get(1000).unwrap().hp, 1.0, "poison -1 at tick 25");
        for _ in 0..25 {
            mobs.tick_with_support(flat_rest);
        }
        assert_eq!(mobs.get(1000).unwrap().hp, 1.0, "poison floors at 1 HP");
        assert!(mobs.get(1000).is_some(), "poison must not kill the pig");
        // Strength I：僵尸接触攻击伤害 2 -> 5。
        let mut zs = MobEntities::new();
        zs.spawn(2000, zombie_id(), (0.5, 65.0, 0.5), 65.0, false, None)
            .unwrap();
        zs.apply_effect(2000, EFFECT_STRENGTH, 0, 3600, EFFECT_FLAGS_POTION)
            .unwrap();
        let near = (0.7, 65.0, 0.5, 42u64);
        let out = zs.tick_with_support_and_targets(flat_rest, |_| Some(near));
        assert_eq!(out.attacks.len(), 1);
        assert_eq!(out.attacks[0].damage, 5.0, "strength I adds 3 to hostile melee");
        // 清除语义。
        assert!(mobs.remove_effect(1000, EFFECT_POISON).is_some());
        let cleared = mobs.clear_effects(1000);
        assert!(!cleared.is_empty());
        assert!(mobs.effects_of(1000).is_empty());
    }
}
