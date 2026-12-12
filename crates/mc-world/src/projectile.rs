//! projectile: P125 投射物一期纯逻辑（只做箭，服务端权威，无 IO，只兼容 26.3/777）。
//!
//! 阶段边界（P128 更新）：箭由骷髅（P125）与玩家持弓（P128，见
//! `player_bow_shot`）共用本池；箭拾取回收不做（命中/落地即回收）。池范式与
//! 生物/物品同源：
//! - `entity_id` 由调用方（网络层共享分配器）分配，本模块只断言唯一、不分配；
//! - 物理只由全服唯一 50ms ticker 推进（网络层 `tick_hostile_combat` 内），
//!   连接侧绝不 tick；
//! - entity type id 查生成表：`data/777/entities.json` 与
//!   `data/777/full/entities.json` 均记 `arrow` id=6（full 表另记 dimension
//!   [0.5, 0.5]），经 `mc_registry::entity_id` 查得，不写死数字（单测 pin=6）；
//! - **不落盘**：箭只是短命飞行实体，重启即消失（与掉落物不同，这是本轮口径，
//!   与区域效果云同类），网络层从不写箭记录。
//!
//! 玩家射箭接线（P128 已接）：连接侧 UseItem（手持弓拉弓）登记 pending、
//! PlayerAction RELEASE_USE_ITEM(6) 松开时用 `player_bow_shot` 解出发射
//! （蓄力 tick 只取全局 ticker 的 `tick_count` 差）后以
//! `ProjectileOwner::Player(conn_id)` 调本池 `spawn_with_damage` 落子，
//! 物理仍只由唯一 ticker 的 tick 推进（连接侧只入池、不推进物理），命中
//! 结算同池共用（受伤路径对玩家 owner 的 cause 口径即 P125 预留写法）。
//!
//! 物理口径（全部具名常量，**简化口径待校准**，非 vanilla 精确值）：
//! - 速度以方块/秒存储；每 tick（50ms）位移 = 速度 × `PROJECTILE_TICK_SECONDS`；
//! - 位移后逐 tick 施加重力：`vy -= ARROW_GRAVITY × dt`，再整体乘
//!   `ARROW_DRAG_PER_TICK` 阻尼（20 格/秒² 等价老口径每 tick 速度递减 0.05
//!   格/tick，仅作量级对照）；
//! - 存活满 `ARROW_MAX_LIFE_TICKS` 回收（expired）。
//!
//! 碰撞口径：
//! - 方块：把本 tick 位移切成 ≤0.5 格子步，每子步以终点（箭尖端）体素为准，
//!   `mc_registry::block_opacity == 15`（与 P120 LOS 同一完全不透明口径）才挡；
//!   命中即直删回收（**不做钉住滞留**，本轮明确不做，见 outcomes.blocked）；
//! - 实体：子步线段到目标中心的最近距离 ≤ `ARROW_HIT_RADIUS`（线段判定防
//!   高速穿透漏检，仍是距离阈值口径）；目标中心 = 脚点 + 0.9 格（简化半高）；
//!   一箭只命中最近的一名实体，命中后即回收，不穿多实体；
//! - owner 豁免：发射后 `ARROW_OWNER_GRACE_TICKS` 内不命中 owner 本人
//!   （骷髅眼位偏移只解决出生点重叠，豁免解决回弹/近距误判，双保险）。

use crate::items;
use crate::mob::LOS_OPAQUE_OPACITY;
use mc_core::ChunkPos;

/// 箭实体类型全名（`data/777/entities.json` / `full/entities.json` 键名）。
pub const ARROW_ENTITY_TYPE_NAME: &str = "minecraft:arrow";

/// 箭在 registry ENTITIES 表中的 type id（查表，不写死；两份 json 均记 6）。
pub fn arrow_entity_type_id() -> i32 {
    mc_registry::entity_id(ARROW_ENTITY_TYPE_NAME)
        .unwrap_or_else(|| panic!("arrow entity type missing from registry ENTITIES")) as i32
}

/// 唯一 ticker 节拍（秒）：50ms/拍，与全服 `DROP_TICK_MS` 同节拍。
pub const PROJECTILE_TICK_SECONDS: f64 = 0.05;
/// 箭初速（方块/秒，简化口径待校准）：30.0 × 0.05 = 每 tick 位移 1.5 格。
pub const ARROW_SPEED_BLOCKS_PER_SECOND: f64 = 30.0;
/// 重力加速度（方块/秒²，简化口径待校准）：每 tick `vy -= 该值 × dt`。
pub const ARROW_GRAVITY_BLOCKS_PER_SECOND2: f64 = 20.0;
/// 每 tick 阻尼系数（简化口径）：位移后速度整体 ×0.99。
pub const ARROW_DRAG_PER_TICK: f64 = 0.99;
/// 箭最大存活 tick：120 拍 = 6s（50ms/拍），到期回收（expired）。
pub const ARROW_MAX_LIFE_TICKS: u64 = 120;
/// 箭伤害（HP，简化常量待校准）：命中玩家经 protection 减伤、命中生物直扣。
pub const ARROW_DAMAGE: f32 = 4.0;
/// 实体命中半径（格）：箭尖子步线段到目标中心的距离阈值。
pub const ARROW_HIT_RADIUS: f64 = 0.9;
/// 目标中心相对脚点高度（格）：玩家/生物统一简化半高 0.9。
pub const ARROW_TARGET_CENTER_HEIGHT: f64 = 0.9;
/// owner 豁免 tick 数：发射后前 5 tick（系数自 spawn 起算）不命中 owner。
pub const ARROW_OWNER_GRACE_TICKS: u64 = 5;
/// 出生点前移（格）：箭从 owner 眼位沿方向前移 0.5 格生成，避开本体包围盒。
pub const ARROW_SPAWN_OFFSET_BLOCKS: f64 = 0.5;
/// 方块碰撞子步长（格）：位移切成不超过此长的子步逐个查尖端体素。
pub const ARROW_SUBSTEP_MAX_BLOCKS: f64 = 0.5;

/// 骷髅射箭冷却（tick，50ms/拍 → 40 拍 = 2s）：简化口径待校准（vanilla 骷髅
/// 射击间隔随难度变化，本轮不建模难度，固定 2s）。
pub const SKELETON_SHOOT_COOLDOWN_TICKS: u16 = 40;
/// 骷髅开火最小水平距离（格，脚点到脚点）：小于此值太近不开火（改走既有近战追击）。
pub const SKELETON_MIN_FIRE_RANGE: f64 = 2.0;
/// 骷髅开火最大水平距离（格，脚点到脚点）：与 P120/P109 仇恨半径 16 同口径，
/// 超距不射（错开仇恨/脱战口径）。
pub const SKELETON_MAX_FIRE_RANGE: f64 = 16.0;
/// 散布 yaw 上限（度，简化口径）：确定性 hash 派生 ±该值均匀偏移。
pub const SKELETON_SCATTER_YAW_DEG: f64 = 1.5;
/// 散布 pitch 上限（度，简化口径）：确定性 hash 派生 ±该值均匀偏移。
pub const SKELETON_SCATTER_PITCH_DEG: f64 = 1.0;

/// P128 玩家满弓蓄力 tick 数（50ms/拍 → 20 拍 = 1.0s）：vanilla 口径为拉弓
/// 进度以 20 ticks/秒归一（wiki Ranged attack「Bow charge time: 0.9s full /
/// 1s critical」；满弓曲线在 20 tick 处饱和至 1.0）。**简化等级 L1**：只取
/// 饱和点，不建模 18 tick（0.9s）与 20 tick 间的临界暴击区间。
pub const PLAYER_BOW_FULL_CHARGE_TICKS: u64 = 20;
/// P128 玩家拉弓最小发射拉力（vanilla `BowItem.onStoppedUsing` 的
/// `f < 0.1F` 不射门槛同值，wiki 同表「0.1s no charge」档）：拉力低于此值
/// 松开不射、不消耗。对应蓄力约 3 ticks（见 `player_bow_pull`）。
pub const PLAYER_BOW_MIN_PULL: f64 = 0.1;
/// P128 玩家满弓伤害（HP）：复用 P125 的 [`ARROW_DAMAGE`] 作满拉力锚点，
/// 实际伤害 = 该值 × 拉力曲线（见 `player_bow_shot`）。**简化等级 L1**：
/// vanilla 满弓伤害另有箭速/暴击随机项（wiki 表未附魔满弓约 6 HP、临界
/// 6–11 HP)，本轮不复刻，按拉力线性缩放复用既有锚点，待真机校准。
pub const PLAYER_BOW_FULL_DAMAGE: f32 = ARROW_DAMAGE;

/// P128 玩家拉弓拉力曲线（纯函数）：`t = min(charge,20)/20`，
/// `pull = (t² + 2t) / 3`（vanilla `BowItem.getPullProgress` 同形曲线；
/// 20 tick 处饱和为 1.0，10 tick 处 = 5/12 ≈ 0.4167）。蓄力 tick 由连接侧
/// 以唯一全局 ticker 的 `tick_count` 差传入，本函数不读墙钟。
pub fn player_bow_pull(charge_ticks: u64) -> f64 {
    let t = (charge_ticks.min(PLAYER_BOW_FULL_CHARGE_TICKS) as f64)
        / (PLAYER_BOW_FULL_CHARGE_TICKS as f64);
    (t * t + 2.0 * t) / 3.0
}

/// 一次玩家开火意图（`player_bow_shot` 纯逻辑产物；网络层分配 id 落子）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerBowShot {
    /// 玩家 conn_id（owner 键）。
    pub owner_conn: u64,
    /// 本次拉力（0.1..=1.0；低于下限返回 None 不构造本结构）。
    pub pull: f64,
    /// 出生点：owner 眼位沿发射方向前移 [`ARROW_SPAWN_OFFSET_BLOCKS`]。
    pub origin: (f64, f64, f64),
    /// 初速（方块/秒）：拉力 × [`ARROW_SPEED_BLOCKS_PER_SECOND`] 沿方向。
    pub velocity: (f64, f64, f64),
    /// 本箭伤害（HP）：拉力 × [`PLAYER_BOW_FULL_DAMAGE`]。
    pub damage: f32,
}

/// 玩家一箭的发射解（纯函数）：从眼位沿方向、按蓄力 tick 出速度/伤害。
///
/// 公式口径（简化等级 L1，见各常量注）：方向由调用方传入并在本函数归一
/// （非有限/零向量返回 None）；拉力低于 [`PLAYER_BOW_MIN_PULL`] 不射；
/// 初速 = 拉力 × P125 的 `ARROW_SPEED_BLOCKS_PER_SECOND`（满弓即骷髅箭速，
/// 不新增物理常量；vanilla 满弓箭速 3 格/tick 的精确值本轮不取，沿用本仓
/// 已校准量级），伤害 = 拉力 × [`PLAYER_BOW_FULL_DAMAGE`]。无散布（玩家
/// 瞄准即所指，与骷髅散布口径分开）。
pub fn player_bow_shot(
    owner_conn: u64,
    eye: (f64, f64, f64),
    dir: (f64, f64, f64),
    charge_ticks: u64,
) -> Option<PlayerBowShot> {
    for v in [eye.0, eye.1, eye.2, dir.0, dir.1, dir.2] {
        if !v.is_finite() {
            return None;
        }
    }
    let pull = player_bow_pull(charge_ticks);
    if pull < PLAYER_BOW_MIN_PULL {
        return None;
    }
    let len = (dir.0 * dir.0 + dir.1 * dir.1 + dir.2 * dir.2).sqrt();
    if !(len > 1e-12) {
        return None;
    }
    let unit = (dir.0 / len, dir.1 / len, dir.2 / len);
    let speed = pull * ARROW_SPEED_BLOCKS_PER_SECOND;
    Some(PlayerBowShot {
        owner_conn,
        pull,
        origin: (
            eye.0 + unit.0 * ARROW_SPAWN_OFFSET_BLOCKS,
            eye.1 + unit.1 * ARROW_SPAWN_OFFSET_BLOCKS,
            eye.2 + unit.2 * ARROW_SPAWN_OFFSET_BLOCKS,
        ),
        velocity: (unit.0 * speed, unit.1 * speed, unit.2 * speed),
        damage: PLAYER_BOW_FULL_DAMAGE * pull as f32,
    })
}

/// 投射物归属（owner）：骷髅（Mob，P125）与玩家持弓（Player，P128）实际发射。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectileOwner {
    /// 生物实体 id（骷髅）。
    Mob(i32),
    /// 玩家 conn_id（P128 玩家射箭；豁免/cause 口径沿 P125 预留写法）。
    Player(u64),
}

/// 单支箭（池条目）。`vel` 单位方块/秒；`yaw/pitch` 为由速度导出的 MC 朝向
/// （yaw=0 朝 +Z、pitch 正向下），同步层直接用。
#[derive(Debug, Clone, PartialEq)]
pub struct ArrowEntity {
    pub id: i32,
    pub uuid: u128,
    pub entity_type_id: i32,
    pub pos: (f64, f64, f64),
    /// 速度（方块/秒）。
    pub vel: (f64, f64, f64),
    pub yaw: f32,
    pub pitch: f32,
    /// 发射者（None = 无主投射物，cause 发包时为空）。
    pub owner: Option<ProjectileOwner>,
    /// 本箭伤害（HP）：骷髅/旧入口恒 [`ARROW_DAMAGE`]，玩家箭按拉力缩放
    /// （P128 `spawn_with_damage` 落子）；tick 命中结算用本字段而非常量。
    pub damage: f32,
    /// 存活 tick 数（TTL 与 owner 豁免都以此为据）。
    pub age_ticks: u64,
    pub chunk: ChunkPos,
    /// 本 tick 是否动过（纯逻辑产物，同步层以快照差集为准）。
    pub moved: bool,
}

/// 一次箭命中玩家（纯逻辑产物）：网络层据此走既有玩家受伤路径。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArrowPlayerHit {
    pub arrow_id: i32,
    pub owner: Option<ProjectileOwner>,
    /// 玩家 conn_id（目标键）。
    pub target_key: u64,
    pub target_pos: (f64, f64, f64),
    pub damage: f32,
    /// 命中瞬间箭尖位置（DamageEvent 来源坐标）。
    pub pos: (f64, f64, f64),
    /// 命中瞬间箭速度（方块/秒，yaw/击退用）。
    pub vel: (f64, f64, f64),
}

/// 一次箭命中生物（纯逻辑产物）：网络层据此走既有扣血/掉落路径。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArrowMobHit {
    pub arrow_id: i32,
    pub owner: Option<ProjectileOwner>,
    pub mob_id: i32,
    pub damage: f32,
    /// 命中瞬间箭尖位置（DamageEvent 来源坐标）。
    pub pos: (f64, f64, f64),
    pub vel: (f64, f64, f64),
}

/// 一次投射物 tick 的纯逻辑产物（移动集 + 命中 + 回收原因分列）。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProjectileTickOutcome {
    /// 本 tick 移动且仍存活的箭 id（同步层据快照差集发 0x23，移除箭靠快照消失）。
    pub moved: Vec<i32>,
    pub player_hits: Vec<ArrowPlayerHit>,
    pub mob_hits: Vec<ArrowMobHit>,
    /// 命中方块回收入池的箭 id（直删，不做钉住滞留）。
    pub blocked: Vec<i32>,
    /// TTL 到期回收的箭 id。
    pub expired: Vec<i32>,
}

/// 一次骷髅开火意图（`mc_world::mob` tick 纯逻辑产物；网络层分配 id 落子）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkeletonShot {
    pub owner_id: i32,
    /// 目标玩家 conn_id（不透明键，纯逻辑层不理解网络身份）。
    pub target_key: u64,
    /// 出生点：owner 眼位沿发射方向前移 [`ARROW_SPAWN_OFFSET_BLOCKS`]。
    pub origin: (f64, f64, f64),
    /// 初速（方块/秒，模长恒 [`ARROW_SPEED_BLOCKS_PER_SECOND`]）。
    pub velocity: (f64, f64, f64),
    pub damage: f32,
}

fn chunk_of_pos(x: f64, z: f64) -> ChunkPos {
    ChunkPos(
        (x.floor() as i32).div_euclid(16),
        (z.floor() as i32).div_euclid(16),
    )
}

/// 由速度导出 MC 朝向（yaw 度 = atan2(-vx, vz)；pitch 度 = -atan2(vy, 水平速)，
/// 正值向下，与 `mob::yaw_toward` 同一约定）。零速度沿用传入的旧朝向。
pub fn yaw_pitch_from_velocity(vel: (f64, f64, f64), prev: (f32, f32)) -> (f32, f32) {
    let horiz = (vel.0 * vel.0 + vel.2 * vel.2).sqrt();
    if horiz <= 1e-12 && vel.1.abs() <= 1e-12 {
        return prev;
    }
    let yaw = (-vel.0).atan2(vel.2).to_degrees() as f32;
    let pitch = (-vel.1).atan2(horiz).to_degrees() as f32;
    (yaw, pitch)
}

/// 点到线段的最短距离平方（实体命中阈值用；线段退化成点时回落点距）。
fn segment_point_dist2(a: (f64, f64, f64), b: (f64, f64, f64), p: (f64, f64, f64)) -> f64 {
    let ab = (b.0 - a.0, b.1 - a.1, b.2 - a.2);
    let ap = (p.0 - a.0, p.1 - a.1, p.2 - a.2);
    let len2 = ab.0 * ab.0 + ab.1 * ab.1 + ab.2 * ab.2;
    let t = if len2 > 0.0 {
        ((ap.0 * ab.0 + ap.1 * ab.1 + ap.2 * ab.2) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = ap.0 - ab.0 * t;
    let dy = ap.1 - ab.1 * t;
    let dz = ap.2 - ab.2 * t;
    dx * dx + dy * dy + dz * dz
}

/// 确定性散布 hash（splitmix 风格；输入只有 owner/开火 tick/目标键，无 RNG 状态，
/// 同输入必得同散布，单测 pin；与 `mob::wander_hash` 同族不同盐）。
fn scatter_hash(owner_id: i32, seed_tick: u64, target_key: u64) -> u64 {
    let mut x = (owner_id as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ seed_tick.wrapping_mul(0xbf58_476d_1ce4_e5b9)
        ^ target_key.wrapping_mul(0x94d0_49bb_1331_11eb)
        ^ 0x6172_726f_7731_3235; // "arrow125" 盐，与游走 hash 分开
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    x
}

/// 骷髅一箭的发射解（纯函数）：从 owner 眼位射向目标眼位。
///
/// 算法（写明）：1) 初始方向 = 眼位连线；2) **重力预补偿**——按
/// `t = 距离/初速` 抬高瞄点 `0.5*g*t²`（忽略阻尼的二阶小量），抵消飞行期
/// 的自然下坠（这是弹道预判，不是玩家速度预判：hub 快照无速度字段，玩家
/// 移动预判本轮不做，残留见回报）；3) **确定性散布**——`scatter_hash`
/// 派生 yaw/pitch 各 ±上限均匀偏移后重组方向；4) 出生点沿最终方向前移
/// `ARROW_SPAWN_OFFSET_BLOCKS`，初速模长恒 `ARROW_SPEED_BLOCKS_PER_SECOND`。
/// 非有限输入或零距离返回 None（调用方不发射）。
pub fn skeleton_shot(
    owner_id: i32,
    owner_eye: (f64, f64, f64),
    target_eye: (f64, f64, f64),
    target_key: u64,
    seed_tick: u64,
) -> Option<SkeletonShot> {
    for v in [
        owner_eye.0,
        owner_eye.1,
        owner_eye.2,
        target_eye.0,
        target_eye.1,
        target_eye.2,
    ] {
        if !v.is_finite() {
            return None;
        }
    }
    let d = (
        target_eye.0 - owner_eye.0,
        target_eye.1 - owner_eye.1,
        target_eye.2 - owner_eye.2,
    );
    let dist = (d.0 * d.0 + d.1 * d.1 + d.2 * d.2).sqrt();
    if !(dist > 1e-9) {
        return None;
    }
    // 重力预补偿：目标抬高 0.5*g*t²（t 为直线飞行时间）。
    let flight = dist / ARROW_SPEED_BLOCKS_PER_SECOND;
    let aim_y = target_eye.1 + 0.5 * ARROW_GRAVITY_BLOCKS_PER_SECOND2 * flight * flight;
    let dir = (d.0, aim_y - owner_eye.1, d.2);
    let len = (dir.0 * dir.0 + dir.1 * dir.1 + dir.2 * dir.2).sqrt();
    let dir = (dir.0 / len, dir.1 / len, dir.2 / len);
    // 确定性散布：hash → [0,1) → [-上限, +上限] 度，叠到 yaw/pitch 上。
    let h = scatter_hash(owner_id, seed_tick, target_key);
    let frac = |bits: u64| -> f64 { ((bits >> 11) as f64) / ((1u64 << 53) as f64) * 2.0 - 1.0 };
    let yaw_off = frac(h) * SKELETON_SCATTER_YAW_DEG;
    let pitch_off = frac(h.rotate_left(21)) * SKELETON_SCATTER_PITCH_DEG;
    let yaw = (-dir.0).atan2(dir.2).to_degrees() + yaw_off;
    let pitch = (-dir.1).asin().to_degrees() + pitch_off;
    let (yaw_r, pitch_r) = (yaw.to_radians(), pitch.to_radians());
    let unit = (
        -yaw_r.sin() * pitch_r.cos(),
        -pitch_r.sin(),
        yaw_r.cos() * pitch_r.cos(),
    );
    let origin = (
        owner_eye.0 + unit.0 * ARROW_SPAWN_OFFSET_BLOCKS,
        owner_eye.1 + unit.1 * ARROW_SPAWN_OFFSET_BLOCKS,
        owner_eye.2 + unit.2 * ARROW_SPAWN_OFFSET_BLOCKS,
    );
    Some(SkeletonShot {
        owner_id,
        target_key,
        origin,
        velocity: (
            unit.0 * ARROW_SPEED_BLOCKS_PER_SECOND,
            unit.1 * ARROW_SPEED_BLOCKS_PER_SECOND,
            unit.2 * ARROW_SPEED_BLOCKS_PER_SECOND,
        ),
        damage: ARROW_DAMAGE,
    })
}

/// 投射物（箭）集合（单世界实例；entity_id 与物品/生物共用同一分配器）。
#[derive(Debug, Default)]
pub struct ProjectileEntities {
    arrows: Vec<ArrowEntity>,
}

impl ProjectileEntities {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.arrows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.arrows.is_empty()
    }

    pub fn get(&self, id: i32) -> Option<&ArrowEntity> {
        self.arrows.iter().find(|a| a.id == id)
    }

    pub fn ids(&self) -> Vec<i32> {
        self.arrows.iter().map(|a| a.id).collect()
    }

    /// 同步快照（克隆全部条目；连接侧按快照差集发包，绝不推进物理）。
    pub fn snapshots(&self) -> Vec<ArrowEntity> {
        self.arrows.clone()
    }

    /// 生成一支箭（`id` 必须全局唯一；`vel` 单位方块/秒；伤害恒
    /// [`ARROW_DAMAGE`]，与 P125 骷髅口径逐字节一致）。
    /// 朝向由速度导出；出生即视为刚刚发射（age=0，owner 豁免保护前数 tick）。
    pub fn spawn(
        &mut self,
        id: i32,
        pos: (f64, f64, f64),
        vel: (f64, f64, f64),
        owner: Option<ProjectileOwner>,
    ) -> Result<(), &'static str> {
        self.spawn_with_damage(id, pos, vel, owner, ARROW_DAMAGE)
    }

    /// 生成一支箭并指定本箭伤害（P128 玩家箭按拉力缩放；伤害须为有限正数）。
    /// 其余校验/朝向/出生语义与 `spawn` 相同。
    pub fn spawn_with_damage(
        &mut self,
        id: i32,
        pos: (f64, f64, f64),
        vel: (f64, f64, f64),
        owner: Option<ProjectileOwner>,
        damage: f32,
    ) -> Result<(), &'static str> {
        if self.arrows.iter().any(|a| a.id == id) {
            return Err("duplicate entity id");
        }
        if !pos.0.is_finite()
            || !pos.1.is_finite()
            || !pos.2.is_finite()
            || !vel.0.is_finite()
            || !vel.1.is_finite()
            || !vel.2.is_finite()
            || !damage.is_finite()
            || damage <= 0.0
        {
            return Err("arrow pos/vel/damage must be finite and damage positive");
        }
        let (yaw, pitch) = yaw_pitch_from_velocity(vel, (0.0, 0.0));
        self.arrows.push(ArrowEntity {
            id,
            uuid: items::uuid_for_entity(id),
            entity_type_id: arrow_entity_type_id(),
            pos,
            vel,
            yaw,
            pitch,
            owner,
            damage,
            age_ticks: 0,
            chunk: chunk_of_pos(pos.0, pos.2),
            moved: true,
        });
        Ok(())
    }

    /// 物理 tick（只由全服唯一 ticker 调用）：位移→子步碰撞→重力/阻尼→TTL。
    ///
    /// `block_at(x,y,z)` 返回 blockstate id，含义与 P120 LOS 同源
    /// （生产为 `MutableWorld::get`）；`players` 为 (conn_id, 脚点) 列表
    /// （死亡玩家由调用方过滤），`mobs` 为 (entity_id, 脚点) 列表。
    /// 命中/阻挡/到期都不留实体：本函数内直接移出池，调用方按 outcome
    /// 分别结算伤害与同步移除（连接侧靠快照消失补发 RemoveEntities）。
    pub fn tick<B>(
        &mut self,
        block_at: B,
        players: &[(u64, (f64, f64, f64))],
        mobs: &[(i32, (f64, f64, f64))],
    ) -> ProjectileTickOutcome
    where
        B: Fn(i32, i32, i32) -> u16,
    {
        let mut out = ProjectileTickOutcome::default();
        let hit_r2 = ARROW_HIT_RADIUS * ARROW_HIT_RADIUS;
        let mut i = 0;
        while i < self.arrows.len() {
            // 先取本箭快照推进，结尾再写回/移除（避免借用跨越池修改）。
            let (id, pos, vel, owner, yaw0, pitch0, age0, arrow_damage) = {
                let a = &self.arrows[i];
                (
                    a.id,
                    a.pos,
                    a.vel,
                    a.owner,
                    a.yaw,
                    a.pitch,
                    a.age_ticks,
                    a.damage,
                )
            };
            let age = age0 + 1;
            let dt = PROJECTILE_TICK_SECONDS;
            let next = (pos.0 + vel.0 * dt, pos.1 + vel.1 * dt, pos.2 + vel.2 * dt);
            let total =
                ((next.0 - pos.0).powi(2) + (next.1 - pos.1).powi(2) + (next.2 - pos.2).powi(2))
                    .sqrt();
            let steps = ((total / ARROW_SUBSTEP_MAX_BLOCKS).ceil() as usize).max(1);
            let in_grace = age <= ARROW_OWNER_GRACE_TICKS;

            let mut prev = pos;
            let mut hit_pos = next;
            let mut blocked = false;
            let mut hit_player: Option<(u64, (f64, f64, f64), f64)> = None;
            let mut hit_mob: Option<(i32, f64)> = None;
            for s in 1..=steps {
                let t = s as f64 / steps as f64;
                let tip = (
                    pos.0 + (next.0 - pos.0) * t,
                    pos.1 + (next.1 - pos.1) * t,
                    pos.2 + (next.2 - pos.2) * t,
                );
                // 方块：箭尖将至体素，完全不透明（P120 opacity==15）才挡。
                let vox = (
                    tip.0.floor() as i32,
                    tip.1.floor() as i32,
                    tip.2.floor() as i32,
                );
                if mc_registry::block_opacity(u32::from(block_at(vox.0, vox.1, vox.2)))
                    == Some(LOS_OPAQUE_OPACITY)
                {
                    blocked = true;
                    hit_pos = tip;
                    break;
                }
                // 实体：子步线段到目标中心的最近距离，取最近者（不穿多实体）。
                let mut best_d2 = f64::INFINITY;
                for &(key, feet) in players {
                    if in_grace && matches!(owner, Some(ProjectileOwner::Player(k)) if k == key) {
                        continue;
                    }
                    let centre = (feet.0, feet.1 + ARROW_TARGET_CENTER_HEIGHT, feet.2);
                    let d2 = segment_point_dist2(prev, tip, centre);
                    if d2 <= hit_r2 && d2 < best_d2 {
                        best_d2 = d2;
                        hit_player = Some((key, feet, d2));
                        hit_mob = None;
                    }
                }
                for &(mid, feet) in mobs {
                    if in_grace && matches!(owner, Some(ProjectileOwner::Mob(m)) if m == mid) {
                        continue;
                    }
                    let centre = (feet.0, feet.1 + ARROW_TARGET_CENTER_HEIGHT, feet.2);
                    let d2 = segment_point_dist2(prev, tip, centre);
                    if d2 <= hit_r2 && d2 < best_d2 {
                        best_d2 = d2;
                        hit_mob = Some((mid, d2));
                        hit_player = None;
                    }
                }
                if hit_player.is_some() || hit_mob.is_some() {
                    hit_pos = tip;
                    break;
                }
                prev = tip;
            }

            if blocked {
                // 直删回收（不做钉住滞留，本轮口径写明）。
                out.blocked.push(id);
                self.arrows.remove(i);
                continue;
            }
            if let Some((key, feet, _)) = hit_player {
                out.player_hits.push(ArrowPlayerHit {
                    arrow_id: id,
                    owner,
                    target_key: key,
                    target_pos: feet,
                    damage: arrow_damage,
                    pos: hit_pos,
                    vel,
                });
                self.arrows.remove(i);
                continue;
            }
            if let Some((mid, _)) = hit_mob {
                out.mob_hits.push(ArrowMobHit {
                    arrow_id: id,
                    owner,
                    mob_id: mid,
                    damage: arrow_damage,
                    pos: hit_pos,
                    vel,
                });
                self.arrows.remove(i);
                continue;
            }
            if age >= ARROW_MAX_LIFE_TICKS {
                out.expired.push(id);
                self.arrows.remove(i);
                continue;
            }
            // 存活：落位 + 重力/阻尼（逐 tick 衰减），朝向随新速度更新。
            let mut nvel = (
                vel.0 * ARROW_DRAG_PER_TICK,
                (vel.1 - ARROW_GRAVITY_BLOCKS_PER_SECOND2 * dt) * ARROW_DRAG_PER_TICK,
                vel.2 * ARROW_DRAG_PER_TICK,
            );
            if !nvel.0.is_finite() || !nvel.1.is_finite() || !nvel.2.is_finite() {
                nvel = (0.0, 0.0, 0.0);
            }
            let (yaw, pitch) = yaw_pitch_from_velocity(nvel, (yaw0, pitch0));
            let a = &mut self.arrows[i];
            a.pos = next;
            a.vel = nvel;
            a.yaw = yaw;
            a.pitch = pitch;
            a.age_ticks = age;
            a.chunk = chunk_of_pos(next.0, next.2);
            a.moved = total > 1e-12;
            if a.moved {
                out.moved.push(id);
            }
            i += 1;
        }
        out
    }

    /// 移除（同步兜底/测试用，不掉落、不结算）。返回被删快照（无则 None）。
    pub fn remove(&mut self, id: i32) -> Option<ArrowEntity> {
        self.arrows
            .iter()
            .position(|a| a.id == id)
            .map(|idx| self.arrows.remove(idx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn air(_x: i32, _y: i32, _z: i32) -> u16 {
        crate::AIR_BLOCK_ID
    }

    #[test]
    fn arrow_type_id_comes_from_both_registry_tables() {
        // 出处：data/777/entities.json 与 data/777/full/entities.json 均记
        // arrow id=6；full 表另记 dimension [0.5, 0.5]（见模块头）。
        assert_eq!(arrow_entity_type_id(), 6);
        assert_eq!(
            Some(arrow_entity_type_id() as u32),
            mc_registry::entity_id("minecraft:arrow")
        );
        assert_eq!(
            Some(arrow_entity_type_id() as u32),
            mc_registry::entity_id("arrow")
        );
        assert_eq!(ARROW_ENTITY_TYPE_NAME, "minecraft:arrow");
    }

    #[test]
    fn skeleton_shot_is_deterministic_with_bounded_scatter_and_speed() {
        let eye = (0.5, 66.74, 0.5);
        let target = (6.5, 66.62, 0.5);
        let a = skeleton_shot(7000, eye, target, 42, 10).unwrap();
        let b = skeleton_shot(7000, eye, target, 42, 10).unwrap();
        assert_eq!(a, b, "fixed seed must reproduce the same shot");
        let speed = (a.velocity.0.powi(2) + a.velocity.1.powi(2) + a.velocity.2.powi(2)).sqrt();
        assert!(
            (speed - ARROW_SPEED_BLOCKS_PER_SECOND).abs() < 1e-9,
            "speed magnitude pinned: {speed}"
        );
        // 出生点沿方向前移了一个 spawn offset（距眼位恰 0.5）。
        let off = ((a.origin.0 - eye.0).powi(2)
            + (a.origin.1 - eye.1).powi(2)
            + (a.origin.2 - eye.2).powi(2))
        .sqrt();
        assert!(
            (off - ARROW_SPAWN_OFFSET_BLOCKS).abs() < 1e-9,
            "offset {off}"
        );
        // 散布有界：方向与「重力补偿后、无散布」方向夹角 < 2.5 度
        // （yaw 1.5 + pitch 1.0 上界合成；补偿本身抬高瞄点约 0.4 格不在此列）。
        let no_scatter = {
            let d = (target.0 - eye.0, target.1 - eye.1, target.2 - eye.2);
            let l = (d.0 * d.0 + d.1 * d.1 + d.2 * d.2).sqrt();
            let flight = l / ARROW_SPEED_BLOCKS_PER_SECOND;
            let aim_y = target.1 + 0.5 * ARROW_GRAVITY_BLOCKS_PER_SECOND2 * flight * flight;
            let c = (d.0, aim_y - eye.1, d.2);
            let cl = (c.0 * c.0 + c.1 * c.1 + c.2 * c.2).sqrt();
            (c.0 / cl, c.1 / cl, c.2 / cl)
        };
        let u = (
            a.velocity.0 / ARROW_SPEED_BLOCKS_PER_SECOND,
            a.velocity.1 / ARROW_SPEED_BLOCKS_PER_SECOND,
            a.velocity.2 / ARROW_SPEED_BLOCKS_PER_SECOND,
        );
        let dot = u.0 * no_scatter.0 + u.1 * no_scatter.1 + u.2 * no_scatter.2;
        let ang = dot.clamp(-1.0, 1.0).acos().to_degrees();
        assert!(ang < 2.5, "scatter must stay bounded, got {ang} deg");
        // 非法输入不发射。
        assert!(skeleton_shot(1, eye, (f64::NAN, 0.0, 0.0), 42, 1).is_none());
        assert!(skeleton_shot(1, eye, eye, 42, 1).is_none());
    }

    #[test]
    fn tick_moves_by_velocity_dt_then_applies_gravity_and_drag() {
        let mut pool = ProjectileEntities::new();
        pool.spawn(1000, (0.5, 65.5, 0.5), (30.0, 10.0, 0.0), None)
            .unwrap();
        let out = pool.tick(air, &[], &[]);
        assert_eq!(out.moved, vec![1000]);
        let a = pool.get(1000).unwrap();
        // 位移 = 速度 × 0.05（先位移后施加当 tick 重力）。
        assert!((a.pos.0 - 2.0).abs() < 1e-9, "x {} = 0.5+30*0.05", a.pos.0);
        assert!(
            (a.pos.1 - 66.0).abs() < 1e-9,
            "y {} = 65.5+10*0.05",
            a.pos.1
        );
        // vy = (10 - 20*0.05) * 0.99 = 8.91；vx = 30*0.99。
        assert!((a.vel.1 - 8.91).abs() < 1e-9, "vy {}", a.vel.1);
        assert!((a.vel.0 - 29.7).abs() < 1e-9, "vx {}", a.vel.0);
        assert_eq!(a.age_ticks, 1);
    }

    #[test]
    fn arrow_hits_opaque_block_tip_voxel_and_is_recycled() {
        // 石墙在 x=3 整列；箭尖子步进入该体素（opacity 15，与 P120 LOS 同口径）即直删。
        let stone = crate::STONE_BLOCK_ID;
        let mut pool = ProjectileEntities::new();
        pool.spawn(1000, (0.5, 65.9, 0.5), (30.0, 0.0, 0.0), None)
            .unwrap();
        let wall = |x: i32, _y: i32, _z: i32| {
            if x == 3 {
                stone
            } else {
                crate::AIR_BLOCK_ID
            }
        };
        let mut blocked_at = None;
        for t in 1..=10 {
            let out = pool.tick(wall, &[], &[]);
            if out.blocked.contains(&1000) {
                blocked_at = Some(t);
                assert!(pool.is_empty(), "blocked arrow leaves the pool immediately");
                break;
            }
        }
        assert_eq!(
            blocked_at,
            Some(2),
            "1.5 blocks/tick: tick2 tip reaches x=3 wall"
        );
        // 玻璃（opacity 0）不挡：同轨迹穿墙体素存活（与 LOS 口径一致）。
        let glass = mc_registry::block_id("minecraft:glass").unwrap() as u16;
        let mut pool2 = ProjectileEntities::new();
        pool2
            .spawn(1000, (0.5, 65.9, 0.5), (30.0, 0.0, 0.0), None)
            .unwrap();
        for _ in 0..3 {
            let out = pool2.tick(
                |x, _y, _z| if x == 3 { glass } else { crate::AIR_BLOCK_ID },
                &[],
                &[],
            );
            assert!(out.blocked.is_empty(), "glass must not block arrows");
        }
        assert!(pool2.get(1000).is_some());
    }

    #[test]
    fn arrow_expires_by_ttl_and_leaves_pool() {
        let mut pool = ProjectileEntities::new();
        pool.spawn(1000, (0.5, 65.5, 0.5), (0.0, 0.0, 0.0), None)
            .unwrap();
        let mut expired_at = None;
        for t in 1..=ARROW_MAX_LIFE_TICKS + 1 {
            let out = pool.tick(air, &[], &[]);
            if out.expired.contains(&1000) {
                expired_at = Some(t);
                break;
            }
            assert!(pool.get(1000).is_some(), "alive before TTL at tick {t}");
        }
        assert_eq!(expired_at, Some(ARROW_MAX_LIFE_TICKS), "TTL recycle tick");
        assert!(pool.is_empty());
    }

    #[test]
    fn owner_is_not_hit_during_grace_ticks_of_first_tick() {
        // 箭出生在 owner 中心（最坏几何），首 tick 也不许自伤；豁免过后才可命中。
        let owner_mob = 7000;
        let mut pool = ProjectileEntities::new();
        pool.spawn(
            1000,
            (0.5, 65.9, 0.5),
            (0.0, 0.0, 0.0),
            Some(ProjectileOwner::Mob(owner_mob)),
        )
        .unwrap();
        let mobs = [(owner_mob, (0.5, 65.0, 0.5))];
        let out = pool.tick(air, &[], &mobs);
        assert!(
            out.mob_hits.is_empty(),
            "first tick must not self-hit owner"
        );
        assert!(pool.get(1000).is_some(), "arrow survives grace tick");
        // 把年龄推过豁免窗（同模块测试直改池内年龄）：下一 tick 命中同一 owner。
        pool.arrows[0].age_ticks = ARROW_OWNER_GRACE_TICKS;
        pool.arrows[0].pos = (0.5, 65.9, 0.5);
        pool.arrows[0].vel = (0.0, 0.0, 0.0);
        let out = pool.tick(air, &[], &mobs);
        assert_eq!(out.mob_hits.len(), 1, "grace expired: owner can be hit");
        assert_eq!(out.mob_hits[0].mob_id, owner_mob);
        assert!(pool.is_empty());
    }

    #[test]
    fn arrow_hits_player_and_mob_by_segment_radius_and_never_pierces() {
        // 玩家：6 格外正对轨迹，1.5 格/tick 高速下靠线段距离检出（不靠采样点运气）。
        let mut pool = ProjectileEntities::new();
        pool.spawn(
            1000,
            (0.5, 65.9, 0.5),
            (30.0, 0.0, 0.0),
            Some(ProjectileOwner::Mob(7000)),
        )
        .unwrap();
        let players = [(42u64, (6.5, 65.0, 0.5))];
        let mut hits = Vec::new();
        for _ in 0..10 {
            hits.extend(pool.tick(air, &players, &[]).player_hits);
            if !hits.is_empty() {
                break;
            }
        }
        assert_eq!(hits.len(), 1, "exactly one player hit");
        assert_eq!(hits[0].target_key, 42);
        assert_eq!(hits[0].damage, ARROW_DAMAGE);
        assert!(pool.is_empty(), "hit arrow is recycled, never pierces");

        // 生物：猪在半路先中箭（最近者胜），玩家在同线后方不被穿透波及。
        let mut pool2 = ProjectileEntities::new();
        pool2
            .spawn(1001, (0.5, 65.9, 0.5), (30.0, 0.0, 0.0), None)
            .unwrap();
        let mobs = [(3001, (3.5, 65.0, 0.5))];
        let mut mob_hits = Vec::new();
        for _ in 0..10 {
            let out = pool2.tick(air, &players, &mobs);
            assert!(out.player_hits.is_empty(), "mob in path shields the player");
            mob_hits.extend(out.mob_hits);
            if !mob_hits.is_empty() {
                break;
            }
        }
        assert_eq!(mob_hits.len(), 1);
        assert_eq!(mob_hits[0].mob_id, 3001);
        assert!(pool2.is_empty());
    }

    #[test]
    fn spawn_rejects_duplicate_and_nonfinite() {
        let mut pool = ProjectileEntities::new();
        pool.spawn(1000, (0.5, 65.0, 0.5), (1.0, 0.0, 0.0), None)
            .unwrap();
        assert!(pool
            .spawn(1000, (0.5, 65.0, 0.5), (1.0, 0.0, 0.0), None)
            .is_err());
        assert!(pool
            .spawn(1001, (f64::NAN, 65.0, 0.5), (1.0, 0.0, 0.0), None)
            .is_err());
        assert_eq!(pool.get(1000).unwrap().entity_type_id, 6);
        assert_eq!(pool.get(1000).unwrap().uuid, items::uuid_for_entity(1000));
    }

    #[test]
    fn player_bow_pull_curve_goldens() {
        // vanilla 形曲线 (t²+2t)/3：0 tick=0、10 tick=5/12、20 tick 饱和 1、
        // 超满钳制仍 1。低于最小拉力（0.1，约<3 tick）的蓄力不射。
        assert_eq!(player_bow_pull(0), 0.0);
        assert!((player_bow_pull(10) - 5.0 / 12.0).abs() < 1e-12);
        assert!((player_bow_pull(20) - 1.0).abs() < 1e-12);
        assert!(
            (player_bow_pull(999) - 1.0).abs() < 1e-12,
            "over-full clamps"
        );
        assert!(player_bow_pull(2) < PLAYER_BOW_MIN_PULL, "2 ticks too weak");
        assert!(player_bow_pull(3) >= PLAYER_BOW_MIN_PULL, "3 ticks clears");
        assert_eq!(PLAYER_BOW_FULL_CHARGE_TICKS, 20);
        assert_eq!(PLAYER_BOW_FULL_DAMAGE, ARROW_DAMAGE);
    }

    #[test]
    fn player_bow_full_and_half_shot_goldens() {
        let eye = (0.5, 66.62, 0.5);
        // 满弓 20 tick：拉力 1 → 速度 30（P125 箭速锚点）、伤害 4.0，沿 +X。
        let full = player_bow_shot(42, eye, (1.0, 0.0, 0.0), 20).unwrap();
        assert!((full.pull - 1.0).abs() < 1e-12);
        assert!(
            (full.velocity.0 - 30.0).abs() < 1e-9,
            "full vx {}",
            full.velocity.0
        );
        assert_eq!(full.velocity.1, 0.0);
        assert_eq!(full.velocity.2, 0.0);
        assert!((full.damage - 4.0).abs() < 1e-6, "full dmg {}", full.damage);
        // 出生点沿方向前移 spawn offset（0.5）。
        assert!((full.origin.0 - (eye.0 + 0.5)).abs() < 1e-9);
        assert!((full.origin.1 - eye.1).abs() < 1e-9);
        // 半弓 10 tick：拉力 5/12 → 速度 12.5、伤害 5/12*4。
        let half = player_bow_shot(42, eye, (2.0, 0.0, 0.0), 10).unwrap();
        assert!((half.pull - 5.0 / 12.0).abs() < 1e-12);
        assert!(
            (half.velocity.0 - 12.5).abs() < 1e-9,
            "half vx {}",
            half.velocity.0
        );
        assert!(
            (half.damage - 4.0 * 5.0 / 12.0).abs() < 1e-6,
            "half dmg {}",
            half.damage
        );
        assert!(half.velocity.0 < full.velocity.0 && half.damage < full.damage);
        // 非单位方向归一：模长与单位输入一致。
        let diag = player_bow_shot(42, eye, (0.0, 3.0, 4.0), 20).unwrap();
        let sp =
            (diag.velocity.0.powi(2) + diag.velocity.1.powi(2) + diag.velocity.2.powi(2)).sqrt();
        assert!((sp - 30.0).abs() < 1e-9, "normalized speed {sp}");
    }

    #[test]
    fn player_bow_too_short_or_bad_input_never_shoots() {
        let eye = (0.5, 66.62, 0.5);
        assert!(player_bow_shot(42, eye, (1.0, 0.0, 0.0), 0).is_none());
        assert!(player_bow_shot(42, eye, (1.0, 0.0, 0.0), 2).is_none());
        assert!(
            player_bow_shot(42, eye, (0.0, 0.0, 0.0), 20).is_none(),
            "zero dir"
        );
        assert!(
            player_bow_shot(42, eye, (f64::NAN, 0.0, 0.0), 20).is_none(),
            "nonfinite dir"
        );
        assert!(
            player_bow_shot(42, (f64::INFINITY, 0.0, 0.0), (1.0, 0.0, 0.0), 20).is_none(),
            "nonfinite eye"
        );
    }

    #[test]
    fn per_arrow_damage_is_used_in_tick_settlement() {
        // 玩家半弓箭（伤害 5/12*4）命中生物应按本箭伤害结算，非恒定常量；
        // 旧 spawn 入口的箭仍恒 ARROW_DAMAGE（骷髅口径不变）。
        let mut pool = ProjectileEntities::new();
        let weak = PLAYER_BOW_FULL_DAMAGE * player_bow_pull(10) as f32;
        pool.spawn_with_damage(
            2000,
            (0.5, 65.9, 0.5),
            (30.0, 0.0, 0.0),
            Some(ProjectileOwner::Player(42)),
            weak,
        )
        .unwrap();
        assert_eq!(pool.get(2000).unwrap().damage, weak);
        assert!(
            pool.spawn_with_damage(2001, (0.5, 65.9, 0.5), (1.0, 0.0, 0.0), None, 0.0)
                .is_err(),
            "zero damage rejected"
        );
        assert!(
            pool.spawn_with_damage(2002, (0.5, 65.9, 0.5), (1.0, 0.0, 0.0), None, f32::NAN)
                .is_err(),
            "nonfinite damage rejected"
        );
        let mobs = [(3001, (3.5, 65.0, 0.5))];
        let mut hits = Vec::new();
        for _ in 0..10 {
            hits.extend(pool.tick(air, &[], &mobs).mob_hits);
            if !hits.is_empty() {
                break;
            }
        }
        assert_eq!(hits.len(), 1);
        assert!(
            (hits[0].damage - weak).abs() < 1e-6,
            "settled dmg {}",
            hits[0].damage
        );
        assert_eq!(hits[0].owner, Some(ProjectileOwner::Player(42)));
        // 旧入口恒常量（骷髅箭路径）。
        let mut pool2 = ProjectileEntities::new();
        pool2
            .spawn(2003, (0.5, 65.9, 0.5), (30.0, 0.0, 0.0), None)
            .unwrap();
        assert_eq!(pool2.get(2003).unwrap().damage, ARROW_DAMAGE);
    }
}
