//! potion_effects: P94 药水 holder -> 状态效果映射 + 活跃效果纯状态（只兼容 26.3/777）。
//!
//! 真值来源（双源确认，不猜字节/不猜数值）：
//! - `holder -> (效果, duration ticks, amplifier)`：Pumpkin（master，只读参照、未进仓库）
//!   生成表 `crates/pumpkin-data/src/generated/potion.rs`（46 种 potion，
//!   含 holder id / effect / duration / amplifier / ambient/show_particles/show_icon/blend
//!   六字段）+ minecraft.wiki `Potion` 页时长表（全部为 m:ss，×20 tick/s 换算后与
//!   Pumpkin duration 逐条一致：swiftness 3:00=3600/long 8:00=9600/strong 1:30=1800+amp1、
//!   strong_slowness IV 0:20=400+amp3、turtle_master 0:20=400+slowness amp3/resistance amp2、
//!   strong_poison 0:21.6=432+amp1、luck 5:00=6000 等）；flags 六字段在 46 种药水里恒为
//!   ambient=false/show_particles=true/show_icon=true/blend=false，故线包 flags 恒 0x06。
//! - 效果注册表 id（`minecraft:mob_effect` 顺序号 0..=39）：Pumpkin 生成表
//!   `.../generated/effect.rs`（每效果显式 `id: u8`，如 speed=0/strength=4/slow_falling=27/
//!   breath_of_the_nautilus=39）+ PrismarineJS `minecraft-data` 26.1 `effects.json`
//!   （同为 0 起注册表序、逐条一致，26.1->26.3 仅 breath_of_the_nautilus 居末尾）双源确认；
//!   本仓库 `data/777` 无 mob_effect 注册表文件，故不由 codegen 派生（仿 `play_effects`
//!   粒子 id 直写口径，单测锁住全表防漂移）。
//! - 周期：Regeneration 每 `50 >> amp` ticks 回 1 HP、Poison 每 `25 >> amp` ticks 扣 1 HP
//!   且不低于 1 HP（wiki `Regeneration`/`Poison` 页逐级表双源）；Instant Health 每级 4 HP、
//!   Instant Damage 每级 6 HP（wiki `Potion` 页 Healing/Harming 行）。
//!
//! 偏差清单（与 vanilla 的已知差异，见模块尾）：
//! - 瞬时效果（instant_health/instant_damage）不存为活跃效果：喝下时立即回/扣血
//!   （由网络层在饮用路径处理，见 `instant_health_amount`/`instant_damage_amount`），
//!   不发 UpdateMobEffect（vanilla 对瞬时效果同样不挂持续图标）；管理员手动施加的
//!   同名效果则按定时效果存活（HUD 可见，无周期结算），见 mc-network 说明。
//! - 同效果叠加只实现简化规则（高 amplifier 覆盖、同级取更长时长、低级忽略），
//!   vanilla「强效果隐藏弱效果、弱效果在强效果到期后复活」不实现。
//! - 24w45a 后 vanilla 对 amp>=32 有模 32 口径；本服 amplifier 上限 255 线包可发但
//!   周期间隔钳到最小 1 tick，不做模运算（药水表 amplifier 皆 0..=5，不受影响）。

/// `minecraft:speed`（Swiftness 药水）。
pub const EFFECT_SPEED: i32 = 0;
/// `minecraft:slowness`。
pub const EFFECT_SLOWNESS: i32 = 1;
/// `minecraft:haste`。
pub const EFFECT_HASTE: i32 = 2;
/// `minecraft:mining_fatigue`。
pub const EFFECT_MINING_FATIGUE: i32 = 3;
/// `minecraft:strength`。
pub const EFFECT_STRENGTH: i32 = 4;
/// `minecraft:instant_health`（瞬时）。
pub const EFFECT_INSTANT_HEALTH: i32 = 5;
/// `minecraft:instant_damage`（瞬时）。
pub const EFFECT_INSTANT_DAMAGE: i32 = 6;
/// `minecraft:jump_boost`（Leaping 药水）。
pub const EFFECT_JUMP_BOOST: i32 = 7;
/// `minecraft:nausea`。
pub const EFFECT_NAUSEA: i32 = 8;
/// `minecraft:regeneration`。
pub const EFFECT_REGENERATION: i32 = 9;
/// `minecraft:resistance`。
pub const EFFECT_RESISTANCE: i32 = 10;
/// `minecraft:fire_resistance`。
pub const EFFECT_FIRE_RESISTANCE: i32 = 11;
/// `minecraft:water_breathing`。
pub const EFFECT_WATER_BREATHING: i32 = 12;
/// `minecraft:invisibility`。
pub const EFFECT_INVISIBILITY: i32 = 13;
/// `minecraft:blindness`。
pub const EFFECT_BLINDNESS: i32 = 14;
/// `minecraft:night_vision`。
pub const EFFECT_NIGHT_VISION: i32 = 15;
/// `minecraft:hunger`。
pub const EFFECT_HUNGER: i32 = 16;
/// `minecraft:weakness`。
pub const EFFECT_WEAKNESS: i32 = 17;
/// `minecraft:poison`。
pub const EFFECT_POISON: i32 = 18;
/// `minecraft:wither`。
pub const EFFECT_WITHER: i32 = 19;
/// `minecraft:health_boost`。
pub const EFFECT_HEALTH_BOOST: i32 = 20;
/// `minecraft:absorption`。
pub const EFFECT_ABSORPTION: i32 = 21;
/// `minecraft:saturation`（瞬时；药水表无此项，仅管理员可施加）。
pub const EFFECT_SATURATION: i32 = 22;
/// `minecraft:glowing`。
pub const EFFECT_GLOWING: i32 = 23;
/// `minecraft:levitation`。
pub const EFFECT_LEVITATION: i32 = 24;
/// `minecraft:luck`。
pub const EFFECT_LUCK: i32 = 25;
/// `minecraft:unluck`。
pub const EFFECT_UNLUCK: i32 = 26;
/// `minecraft:slow_falling`。
pub const EFFECT_SLOW_FALLING: i32 = 27;
/// `minecraft:conduit_power`。
pub const EFFECT_CONDUIT_POWER: i32 = 28;
/// `minecraft:dolphins_grace`。
pub const EFFECT_DOLPHINS_GRACE: i32 = 29;
/// `minecraft:bad_omen`。
pub const EFFECT_BAD_OMEN: i32 = 30;
/// `minecraft:hero_of_the_village`。
pub const EFFECT_HERO_OF_THE_VILLAGE: i32 = 31;
/// `minecraft:darkness`。
pub const EFFECT_DARKNESS: i32 = 32;
/// `minecraft:trial_omen`。
pub const EFFECT_TRIAL_OMEN: i32 = 33;
/// `minecraft:raid_omen`。
pub const EFFECT_RAID_OMEN: i32 = 34;
/// `minecraft:wind_charged`。
pub const EFFECT_WIND_CHARGED: i32 = 35;
/// `minecraft:weaving`。
pub const EFFECT_WEAVING: i32 = 36;
/// `minecraft:oozing`。
pub const EFFECT_OOZING: i32 = 37;
/// `minecraft:infested`。
pub const EFFECT_INFESTED: i32 = 38;
/// `minecraft:breath_of_the_nautilus`（26.3 新增，居注册表末尾）。
pub const EFFECT_BREATH_OF_THE_NAUTILUS: i32 = 39;

/// 效果注册表 id -> 全名（下标即 id，0..=39 共 40 种；Pumpkin `effect.rs` + minecraft-data 双源）。
pub const MOB_EFFECT_NAMES: &[&str] = &[
    "minecraft:speed",
    "minecraft:slowness",
    "minecraft:haste",
    "minecraft:mining_fatigue",
    "minecraft:strength",
    "minecraft:instant_health",
    "minecraft:instant_damage",
    "minecraft:jump_boost",
    "minecraft:nausea",
    "minecraft:regeneration",
    "minecraft:resistance",
    "minecraft:fire_resistance",
    "minecraft:water_breathing",
    "minecraft:invisibility",
    "minecraft:blindness",
    "minecraft:night_vision",
    "minecraft:hunger",
    "minecraft:weakness",
    "minecraft:poison",
    "minecraft:wither",
    "minecraft:health_boost",
    "minecraft:absorption",
    "minecraft:saturation",
    "minecraft:glowing",
    "minecraft:levitation",
    "minecraft:luck",
    "minecraft:unluck",
    "minecraft:slow_falling",
    "minecraft:conduit_power",
    "minecraft:dolphins_grace",
    "minecraft:bad_omen",
    "minecraft:hero_of_the_village",
    "minecraft:darkness",
    "minecraft:trial_omen",
    "minecraft:raid_omen",
    "minecraft:wind_charged",
    "minecraft:weaving",
    "minecraft:oozing",
    "minecraft:infested",
    "minecraft:breath_of_the_nautilus",
];

/// 效果全名/短名 -> 注册表 id（同时接受 `speed` 与 `minecraft:speed`，仿 `item_id` 口径）。
pub fn mob_effect_id(name: &str) -> Option<i32> {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    MOB_EFFECT_NAMES
        .iter()
        .position(|n| *n == name || n.strip_prefix("minecraft:") == Some(short))
        .map(|i| i as i32)
}

/// 注册表 id -> 全名（越界返回 None）。
pub fn mob_effect_name(id: i32) -> Option<&'static str> {
    usize::try_from(id).ok().and_then(|i| MOB_EFFECT_NAMES.get(i).copied())
}

/// 瞬时效果判定（Pumpkin `effect.rs` 的 `instantaneous` 字段：instant_health/
/// instant_damage/saturation 为 true；药水表只含前两者）。
pub fn is_instant_effect(effect_id: i32) -> bool {
    matches!(effect_id, EFFECT_INSTANT_HEALTH | EFFECT_INSTANT_DAMAGE | EFFECT_SATURATION)
}

/// 药水默认线包 flags（Byte 位图：0x01 ambient / 0x02 show_particles /
/// 0x04 show_icon / 0x08 blend；Pumpkin 药水表 46 种恒为
/// `ambient=false, show_particles=true, show_icon=true, blend=false` -> 0x06）。
pub const EFFECT_FLAGS_POTION: i8 = 0x06;
/// 无限时长哨兵（wiki `Entity Effect`：Duration VarInt，-1 为无限）。
pub const EFFECT_DURATION_INFINITE: i32 = -1;

/// Regeneration 每级回 1 HP 的间隔 tick（wiki 逐级表：50/25/12/6/3/1…，amp>=5 钳 1）。
pub fn regeneration_interval(amplifier: i32) -> i32 {
    match amplifier {
        i32::MIN..=0 => 50,
        1 => 25,
        2 => 12,
        3 => 6,
        4 => 3,
        _ => 1,
    }
}

/// Poison 每级扣 1 HP 的间隔 tick（wiki 逐级表：25/12/6/3/1…，amp>=4 钳 1）。
pub fn poison_interval(amplifier: i32) -> i32 {
    match amplifier {
        i32::MIN..=0 => 25,
        1 => 12,
        2 => 6,
        3 => 3,
        _ => 1,
    }
}

/// Instant Health 立即回复量（HP）：I=4、II=8，公式 `4 << amp`（wiki Potion 页）；
/// amp 钳到 0..=7 防移位溢出（药水表 amp 仅 0/1）。
pub fn instant_health_amount(amplifier: i32) -> f32 {
    (4i32 << amplifier.clamp(0, 7)) as f32
}

/// P129：移动速度因子（纯函数；Speed 每级 +20%、Slowness 每级 -15%，两类乘积、
/// 非负钳制；简化理想化口径，wiki `Speed`/`Slowness` 页逐级量级，非完整属性
/// 修饰符系统）。须置于 `ActiveMobEffect` 定义之后调用方无碍（Rust 模块内顺序无关）；
/// 无对应效果恒 1.0（既有移动路径逐字节不变）。定义在此仅为与周期常量同处。
pub fn movement_speed_factor(effects: &[ActiveMobEffect]) -> f64 {
    let amp_of = |id: i32| effects.iter().find(|e| e.effect_id == id).map(|e| e.amplifier);
    let mut factor = 1.0f64;
    if let Some(amp) = amp_of(EFFECT_SPEED) {
        factor *= 1.0 + 0.20 * (amp.max(0) as f64 + 1.0);
    }
    if let Some(amp) = amp_of(EFFECT_SLOWNESS) {
        factor *= (1.0 - 0.15 * (amp.max(0) as f64 + 1.0)).max(0.0);
    }
    factor.max(0.0)
}

/// P129：敌对近战基础伤害经 Strength（每级 +3）/ Weakness（每级 -4）修正后的
/// 结果（纯函数；wiki `Strength`/`Weakness` 页逐级量级，钳到非负）。
/// 先加 Strength 再减 Weakness（两者同存时净额结算，简化口径）。
pub fn hostile_melee_damage(effects: &[ActiveMobEffect], base: f32) -> f32 {
    let amp_of = |id: i32| effects.iter().find(|e| e.effect_id == id).map(|e| e.amplifier);
    let mut damage = base.max(0.0);
    if let Some(amp) = amp_of(EFFECT_STRENGTH) {
        damage += 3.0 * (amp.max(0) as f32 + 1.0);
    }
    if let Some(amp) = amp_of(EFFECT_WEAKNESS) {
        damage -= 4.0 * (amp.max(0) as f32 + 1.0);
    }
    damage.max(0.0)
}

/// Instant Damage 立即伤害量（HP）：I=6、II=12，公式 `6 << amp`（wiki Potion 页）；
/// amp 钳到 0..=7。
pub fn instant_damage_amount(amplifier: i32) -> f32 {
    (6i32 << amplifier.clamp(0, 7)) as f32
}

/// holder -> `(holder id, potion 短名, [(效果 id, duration ticks, amplifier)])`。
/// 顺序按 holder id 升序（0..=45 共 46 种，与 `brewing::POTIONS` 的 holder 映射同口径；
/// luck=39 不在酿造配方表内但可经组分出现，一并收录）。数值来源见模块头。
pub const POTION_EFFECT_TABLE: &[(u32, &str, &[(i32, i32, i32)])] = &[
    (0, "water", &[]),
    (1, "mundane", &[]),
    (2, "thick", &[]),
    (3, "awkward", &[]),
    (4, "night_vision", &[(EFFECT_NIGHT_VISION, 3600, 0)]),
    (5, "long_night_vision", &[(EFFECT_NIGHT_VISION, 9600, 0)]),
    (6, "invisibility", &[(EFFECT_INVISIBILITY, 3600, 0)]),
    (7, "long_invisibility", &[(EFFECT_INVISIBILITY, 9600, 0)]),
    (8, "leaping", &[(EFFECT_JUMP_BOOST, 3600, 0)]),
    (9, "long_leaping", &[(EFFECT_JUMP_BOOST, 9600, 0)]),
    (10, "strong_leaping", &[(EFFECT_JUMP_BOOST, 1800, 1)]),
    (11, "fire_resistance", &[(EFFECT_FIRE_RESISTANCE, 3600, 0)]),
    (12, "long_fire_resistance", &[(EFFECT_FIRE_RESISTANCE, 9600, 0)]),
    (13, "swiftness", &[(EFFECT_SPEED, 3600, 0)]),
    (14, "long_swiftness", &[(EFFECT_SPEED, 9600, 0)]),
    (15, "strong_swiftness", &[(EFFECT_SPEED, 1800, 1)]),
    (16, "slowness", &[(EFFECT_SLOWNESS, 1800, 0)]),
    (17, "long_slowness", &[(EFFECT_SLOWNESS, 4800, 0)]),
    (18, "strong_slowness", &[(EFFECT_SLOWNESS, 400, 3)]),
    (
        19,
        "turtle_master",
        &[(EFFECT_SLOWNESS, 400, 3), (EFFECT_RESISTANCE, 400, 2)],
    ),
    (
        20,
        "long_turtle_master",
        &[(EFFECT_SLOWNESS, 800, 3), (EFFECT_RESISTANCE, 800, 2)],
    ),
    (
        21,
        "strong_turtle_master",
        &[(EFFECT_SLOWNESS, 400, 5), (EFFECT_RESISTANCE, 400, 3)],
    ),
    (22, "water_breathing", &[(EFFECT_WATER_BREATHING, 3600, 0)]),
    (23, "long_water_breathing", &[(EFFECT_WATER_BREATHING, 9600, 0)]),
    (24, "healing", &[(EFFECT_INSTANT_HEALTH, 1, 0)]),
    (25, "strong_healing", &[(EFFECT_INSTANT_HEALTH, 1, 1)]),
    (26, "harming", &[(EFFECT_INSTANT_DAMAGE, 1, 0)]),
    (27, "strong_harming", &[(EFFECT_INSTANT_DAMAGE, 1, 1)]),
    (28, "poison", &[(EFFECT_POISON, 900, 0)]),
    (29, "long_poison", &[(EFFECT_POISON, 1800, 0)]),
    (30, "strong_poison", &[(EFFECT_POISON, 432, 1)]),
    (31, "regeneration", &[(EFFECT_REGENERATION, 900, 0)]),
    (32, "long_regeneration", &[(EFFECT_REGENERATION, 1800, 0)]),
    (33, "strong_regeneration", &[(EFFECT_REGENERATION, 450, 1)]),
    (34, "strength", &[(EFFECT_STRENGTH, 3600, 0)]),
    (35, "long_strength", &[(EFFECT_STRENGTH, 9600, 0)]),
    (36, "strong_strength", &[(EFFECT_STRENGTH, 1800, 1)]),
    (37, "weakness", &[(EFFECT_WEAKNESS, 1800, 0)]),
    (38, "long_weakness", &[(EFFECT_WEAKNESS, 4800, 0)]),
    (39, "luck", &[(EFFECT_LUCK, 6000, 0)]),
    (40, "slow_falling", &[(EFFECT_SLOW_FALLING, 1800, 0)]),
    (41, "long_slow_falling", &[(EFFECT_SLOW_FALLING, 4800, 0)]),
    (42, "wind_charged", &[(EFFECT_WIND_CHARGED, 3600, 0)]),
    (43, "weaving", &[(EFFECT_WEAVING, 3600, 0)]),
    (44, "oozing", &[(EFFECT_OOZING, 3600, 0)]),
    (45, "infested", &[(EFFECT_INFESTED, 3600, 0)]),
];

/// holder id -> `[(效果 id, duration ticks, amplifier)]`（未知 holder 返回空片，不断会话）。
pub fn effects_for_holder(holder: u32) -> &'static [(i32, i32, i32)] {
    POTION_EFFECT_TABLE
        .iter()
        .find(|(h, _, _)| *h == holder)
        .map(|(_, _, e)| *e)
        .unwrap_or(&[])
}

/// potion 全名/短名 -> 效果片（与 [`effects_for_holder`] 同表双查口径；未知返回空片）。
pub fn effects_for_potion(name: &str) -> &'static [(i32, i32, i32)] {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    POTION_EFFECT_TABLE
        .iter()
        .find(|(_, n, _)| *n == short)
        .map(|(_, _, e)| *e)
        .unwrap_or(&[])
}

/// 单条活跃效果（纯状态；倒计时只由网络层唯一 ticker 推进，见 mc-network）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveMobEffect {
    pub effect_id: i32,
    pub amplifier: i32,
    /// 施加时的总时长（ticks；-1 为无限）。
    pub duration: i32,
    /// 剩余 ticks（-1 为无限，随 tick 不递减）。
    pub remaining: i32,
    /// 施加以来已推进的 tick 数（周期结算用；覆盖施加时归零）。
    pub elapsed: i32,
    /// 线包 flags Byte（低 4 位有效，见 `EFFECT_FLAGS_POTION`）。
    pub flags: i8,
}

/// P114 喷溅药水作用半径（方块，3D 欧氏距离到目标脚下）：vanilla
/// `ThrownPotion` 落地以 4.0 格为半径、按距离线性衰减时长（中心全效、
/// 边缘归零）。本服沿用同一半径/线性口径（见同节 `splash_factor`）。
pub const SPLASH_RADIUS_BLOCKS: f64 = 4.0;

/// P114：离线期间的剩余时长恢复（纯函数）：按存盘 tick 与当前全局 tick 之差
/// 扣减剩余 ticks（与既有 `timers` 的 `planted_tick + tick_offset` 续算同口径：
/// 服务端停服期间全局 tick 冻结，效果同步暂停；玩家断线但服务端在线时全局
/// tick 继续推进，离线时长照样扣减）。`now_tick < saved_tick`（如 legacy 档
/// 重启 tick 归零）按已过 0 tick 处理，到期（剩余 <=0）不恢复，无限恒保留。
pub fn restored_effects(
    saved_tick: u64,
    effects: Vec<ActiveMobEffect>,
    now_tick: u64,
) -> Vec<ActiveMobEffect> {
    let elapsed_ticks = now_tick.saturating_sub(saved_tick);
    let mut out = Vec::with_capacity(effects.len());
    for mut e in effects {
        if e.is_infinite() {
            out.push(e);
            continue;
        }
        let remaining = e.remaining as i64 - elapsed_ticks.min(i32::MAX as u64) as i64;
        if remaining <= 0 {
            continue;
        }
        e.remaining = remaining.min(i32::MAX as i64) as i32;
        e.elapsed = e
            .elapsed
            .saturating_add(elapsed_ticks.min(i32::MAX as u64) as i32);
        out.push(e);
    }
    out
}

/// P114 喷溅衰减因子：距落点 `dist` 格处为 `1 - dist/4`（达到/超过
/// [`SPLASH_RADIUS_BLOCKS`] 归零）。非有限距离按归零处理（防御脏位置）。
pub fn splash_factor(dist: f64) -> f64 {
    if !dist.is_finite() || dist >= SPLASH_RADIUS_BLOCKS {
        0.0
    } else {
        (1.0 - dist / SPLASH_RADIUS_BLOCKS).clamp(0.0, 1.0)
    }
}

/// P114：喷溅后某效果在 `dist` 格处的实际时长（ticks）：基础时长 × 衰减因子
/// 向下取整；不足 1 tick（边缘或半径外）返回 0 = 不施加。
pub fn splash_scaled_duration(base_duration: i32, dist: f64) -> i32 {
    if base_duration <= 0 {
        return 0;
    }
    (base_duration as f64 * splash_factor(dist)) as i32
}

impl ActiveMobEffect {
    /// 新建活跃效果（`duration` 为总时长；非 -1 时须 >0，调用方已校验）。
    pub fn new(effect_id: i32, amplifier: i32, duration: i32, flags: i8) -> Self {
        Self {
            effect_id,
            amplifier,
            duration,
            remaining: duration,
            elapsed: 0,
            flags,
        }
    }

    pub fn is_infinite(&self) -> bool {
        self.duration == EFFECT_DURATION_INFINITE || self.remaining == EFFECT_DURATION_INFINITE
    }

    /// 推进 1 tick；返回是否已到期（remaining 归零，无限时长恒 false）。
    /// 调用方须在返回 true 后从活跃表摘除并下发 RemoveMobEffect。
    pub fn tick_one(&mut self) -> bool {
        self.elapsed += 1;
        if self.is_infinite() {
            return false;
        }
        self.remaining -= 1;
        self.remaining <= 0
    }

    /// 本 tick 是否命中周期结算（Regeneration/Poison 按各自间隔；其余效果恒 false）。
    /// 须在 `tick_one` 之后调用（elapsed 已含本 tick）。
    pub fn periodic_due(&self) -> bool {
        if self.elapsed <= 0 {
            return false;
        }
        match self.effect_id {
            EFFECT_REGENERATION => self.elapsed % regeneration_interval(self.amplifier) == 0,
            EFFECT_POISON => self.elapsed % poison_interval(self.amplifier) == 0,
            _ => false,
        }
    }

    /// 简化 vanilla 同效果合并：高 amplifier 覆盖（时长/flags 一并换）、同级取更长时长
    /// （含无限压过有限）、低级忽略。返回是否发生变化（变化时调用方须重发 UpdateMobEffect）。
    pub fn merge_incoming(&mut self, amplifier: i32, duration: i32, flags: i8) -> bool {
        if amplifier > self.amplifier {
            self.amplifier = amplifier;
            self.duration = duration;
            self.remaining = duration;
            self.elapsed = 0;
            self.flags = flags;
            true
        } else if amplifier == self.amplifier {
            let incoming_wins = duration == EFFECT_DURATION_INFINITE
                || (self.remaining != EFFECT_DURATION_INFINITE && duration > self.remaining);
            if incoming_wins {
                self.duration = duration;
                self.remaining = duration;
                self.elapsed = 0;
                self.flags = flags;
                true
            } else {
                false
            }
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mob_effect_registry_ids_match_pumpkin_and_minecraft_data() {
        // Pumpkin generated/effect.rs 显式 id + minecraft-data 26.1 effects.json 双源。
        assert_eq!(MOB_EFFECT_NAMES.len(), 40);
        for (id, name) in [
            (0, "minecraft:speed"),
            (1, "minecraft:slowness"),
            (4, "minecraft:strength"),
            (5, "minecraft:instant_health"),
            (6, "minecraft:instant_damage"),
            (9, "minecraft:regeneration"),
            (11, "minecraft:fire_resistance"),
            (13, "minecraft:invisibility"),
            (15, "minecraft:night_vision"),
            (17, "minecraft:weakness"),
            (18, "minecraft:poison"),
            (22, "minecraft:saturation"),
            (25, "minecraft:luck"),
            (26, "minecraft:unluck"),
            (27, "minecraft:slow_falling"),
            (30, "minecraft:bad_omen"),
            (35, "minecraft:wind_charged"),
            (36, "minecraft:weaving"),
            (38, "minecraft:infested"),
            (39, "minecraft:breath_of_the_nautilus"),
        ] {
            assert_eq!(mob_effect_name(id), Some(name), "id {id}");
            assert_eq!(mob_effect_id(name), Some(id), "name {name}");
            assert_eq!(mob_effect_id(name.strip_prefix("minecraft:").unwrap()), Some(id));
        }
        assert_eq!(mob_effect_name(40), None);
        assert_eq!(mob_effect_name(-1), None);
        assert_eq!(mob_effect_id("minecraft:nope"), None);
        assert_eq!(mob_effect_id(""), None);
        // 常量与表下标一致（防漂移）。
        assert_eq!(EFFECT_SPEED, 0);
        assert_eq!(EFFECT_STRENGTH, 4);
        assert_eq!(EFFECT_SLOW_FALLING, 27);
        assert_eq!(EFFECT_BREATH_OF_THE_NAUTILUS, 39);
        for (i, n) in MOB_EFFECT_NAMES.iter().enumerate() {
            assert_eq!(mob_effect_name(i as i32), Some(*n));
            assert_eq!(mob_effect_id(n), Some(i as i32));
        }
    }

    #[test]
    fn potion_holder_table_covers_pumpkin_46_and_wiki_durations() {
        // 46 种 holder（0..=45）各出现一次，与 Pumpkin potion.rs 的 id 集合一致。
        assert_eq!(POTION_EFFECT_TABLE.len(), 46);
        for (expect, (holder, _name, _e)) in POTION_EFFECT_TABLE.iter().enumerate() {
            assert_eq!(*holder, expect as u32, "holder table must be dense 0..=45 in order");
        }
        // 普通/强效/延时三档抽查（wiki 时长表 ×20 与 Pumpkin duration 双源，见模块头）。
        assert_eq!(effects_for_holder(34), &[(EFFECT_STRENGTH, 3600, 0)], "strength");
        assert_eq!(effects_for_holder(36), &[(EFFECT_STRENGTH, 1800, 1)], "strong_strength");
        assert_eq!(effects_for_holder(35), &[(EFFECT_STRENGTH, 9600, 0)], "long_strength");
        assert_eq!(effects_for_holder(13), &[(EFFECT_SPEED, 3600, 0)]);
        assert_eq!(effects_for_holder(14), &[(EFFECT_SPEED, 9600, 0)]);
        assert_eq!(effects_for_holder(15), &[(EFFECT_SPEED, 1800, 1)]);
        assert_eq!(effects_for_holder(18), &[(EFFECT_SLOWNESS, 400, 3)], "strong_slowness IV");
        assert_eq!(effects_for_holder(30), &[(EFFECT_POISON, 432, 1)], "strong_poison 0:21.6");
        assert_eq!(effects_for_holder(33), &[(EFFECT_REGENERATION, 450, 1)]);
        assert_eq!(effects_for_holder(39), &[(EFFECT_LUCK, 6000, 0)]);
        // Turtle Master 双效果。
        assert_eq!(
            effects_for_holder(19),
            &[(EFFECT_SLOWNESS, 400, 3), (EFFECT_RESISTANCE, 400, 2)]
        );
        assert_eq!(
            effects_for_holder(21),
            &[(EFFECT_SLOWNESS, 400, 5), (EFFECT_RESISTANCE, 400, 3)]
        );
        // 基底四瓶无效果；瞬时两瓶 duration=1 占位（网络层按瞬时结算，不挂图标）。
        for h in [0u32, 1, 2, 3] {
            assert!(effects_for_holder(h).is_empty(), "holder {h} must be effectless");
        }
        assert_eq!(effects_for_holder(24), &[(EFFECT_INSTANT_HEALTH, 1, 0)]);
        assert_eq!(effects_for_holder(27), &[(EFFECT_INSTANT_DAMAGE, 1, 1)]);
        // 名字双查与 holder 查一致；未知安全回退空片。
        assert_eq!(effects_for_potion("minecraft:strength"), effects_for_holder(34));
        assert_eq!(effects_for_potion("swiftness"), effects_for_holder(13));
        assert!(effects_for_holder(999).is_empty());
        assert!(effects_for_potion("minecraft:nope").is_empty());
        // 与酿造表 holder 口径交叉：brewing 的 45 种名字（不含 luck）holder 全部命中同表。
        for (idx, name) in crate::brewing::POTIONS.iter().enumerate() {
            let holder = crate::brewing::potion_holder_id(idx);
            let short = name.strip_prefix("minecraft:").unwrap();
            assert_eq!(
                effects_for_potion(name),
                effects_for_holder(holder),
                "brewing {name} holder {holder} must agree with effect table"
            );
            assert_eq!(
                POTION_EFFECT_TABLE[holder as usize].1, short,
                "holder {holder} name must match brewing table"
            );
        }
        // 药水表每个效果 id 都在注册表内。
        for (_, _, effects) in POTION_EFFECT_TABLE {
            for &(eid, dur, amp) in *effects {
                assert!(mob_effect_name(eid).is_some(), "effect {eid} must be registered");
                assert!(dur > 0, "potion duration must be positive");
                assert!((0..=5).contains(&amp), "potion amplifier {amp} out of vanilla range");
            }
        }
    }

    #[test]
    fn periodic_intervals_and_instant_amounts_match_wiki() {
        // wiki Regeneration 逐级表（Level I..VI -> 50/25/12/6/3/1）。
        assert_eq!(regeneration_interval(0), 50);
        assert_eq!(regeneration_interval(1), 25);
        assert_eq!(regeneration_interval(2), 12);
        assert_eq!(regeneration_interval(3), 6);
        assert_eq!(regeneration_interval(4), 3);
        assert_eq!(regeneration_interval(5), 1);
        assert_eq!(regeneration_interval(99), 1);
        // wiki Poison 逐级表（Level I..V -> 25/12/6/3/1）。
        assert_eq!(poison_interval(0), 25);
        assert_eq!(poison_interval(1), 12);
        assert_eq!(poison_interval(2), 6);
        assert_eq!(poison_interval(3), 3);
        assert_eq!(poison_interval(4), 1);
        assert_eq!(poison_interval(99), 1);
        // Instant 每级翻倍（I/II 两档由 wiki Potion 页钉住）。
        assert_eq!(instant_health_amount(0), 4.0);
        assert_eq!(instant_health_amount(1), 8.0);
        assert_eq!(instant_damage_amount(0), 6.0);
        assert_eq!(instant_damage_amount(1), 12.0);
        assert!(is_instant_effect(EFFECT_INSTANT_HEALTH));
        assert!(is_instant_effect(EFFECT_INSTANT_DAMAGE));
        assert!(is_instant_effect(EFFECT_SATURATION));
        assert!(!is_instant_effect(EFFECT_STRENGTH));
        assert_eq!(EFFECT_FLAGS_POTION, 0x06, "show_particles|show_icon，无 ambient/blend");
    }

    #[test]
    fn p114_restored_effects_subtract_offline_ticks_and_drop_expired() {
        let saved = vec![
            ActiveMobEffect::new(EFFECT_SPEED, 0, 3600, EFFECT_FLAGS_POTION),
            ActiveMobEffect::new(EFFECT_STRENGTH, 1, -1, EFFECT_FLAGS_POTION),
        ];
        // 离线 600 ticks（服务端在线、玩家断线推进的全局 tick）：speed 剩 3000。
        let back = restored_effects(100, saved.clone(), 700);
        assert_eq!(back.len(), 2);
        let speed = back.iter().find(|e| e.effect_id == EFFECT_SPEED).unwrap();
        assert_eq!((speed.remaining, speed.elapsed), (3000, 600));
        assert!(back.iter().find(|e| e.effect_id == EFFECT_STRENGTH).unwrap().is_infinite());
        // 离线超过剩余时长：speed 过期不恢复，无限保留。
        let expired = restored_effects(100, saved.clone(), 100 + 3600);
        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0].effect_id, EFFECT_STRENGTH);
        // legacy 重启 tick 归零（now < saved）：按已过 0 tick 全额恢复。
        let rewound = restored_effects(5000, saved.clone(), 10);
        assert_eq!(rewound[0].remaining, 3600);
        // 同 tick 保存/恢复：原样。
        assert_eq!(restored_effects(42, saved.clone(), 42), saved);
    }

    #[test]
    fn p114_splash_factor_and_scaled_duration_decay_to_zero_at_radius() {
        assert_eq!(SPLASH_RADIUS_BLOCKS, 4.0);
        assert_eq!(splash_factor(0.0), 1.0);
        assert_eq!(splash_factor(2.0), 0.5);
        assert_eq!(splash_factor(4.0), 0.0);
        assert_eq!(splash_factor(9.0), 0.0);
        assert_eq!(splash_factor(f64::NAN), 0.0);
        assert_eq!(splash_scaled_duration(3600, 0.0), 3600);
        assert_eq!(splash_scaled_duration(3600, 2.0), 1800);
        assert_eq!(splash_scaled_duration(3600, 3.0), 900);
        assert_eq!(splash_scaled_duration(3600, 3.999), 0, "sub-tick remainder drops the effect");
        assert_eq!(splash_scaled_duration(3600, 4.0), 0);
    }

    #[test]
    fn active_effect_tick_expires_and_periodic_fires_on_interval() {
        // Regeneration I：900 ticks，每 50 tick 结算一次。
        let mut e = ActiveMobEffect::new(EFFECT_REGENERATION, 0, 900, EFFECT_FLAGS_POTION);
        let mut dues = 0;
        for _ in 0..900 {
            let expired = e.tick_one();
            if e.periodic_due() {
                dues += 1;
            }
            assert!(!expired || e.remaining == 0);
            if expired {
                break;
            }
        }
        assert_eq!(dues, 18, "900/50 = 18 次回血（wiki 0:45 总量表）");
        assert_eq!(e.remaining, 0);
        // 短时到期：3 ticks 后归零。
        let mut s = ActiveMobEffect::new(EFFECT_SPEED, 0, 3, EFFECT_FLAGS_POTION);
        assert!(!s.tick_one());
        assert!(!s.tick_one());
        assert!(s.tick_one(), "third tick must expire");
        // 无限时长永不到期、remaining 保持 -1。
        let mut inf = ActiveMobEffect::new(EFFECT_STRENGTH, 0, EFFECT_DURATION_INFINITE, EFFECT_FLAGS_POTION);
        for _ in 0..100 {
            assert!(!inf.tick_one());
        }
        assert_eq!(inf.remaining, EFFECT_DURATION_INFINITE);
        // 非周期效果永不 due。
        let mut str_e = ActiveMobEffect::new(EFFECT_STRENGTH, 0, 100, EFFECT_FLAGS_POTION);
        for _ in 0..100 {
            str_e.tick_one();
            assert!(!str_e.periodic_due());
        }
    }

    #[test]
    fn active_effect_merge_simplified_vanilla_rules() {
        let mut e = ActiveMobEffect::new(EFFECT_STRENGTH, 0, 3600, EFFECT_FLAGS_POTION);
        for _ in 0..100 {
            e.tick_one();
        }
        assert_eq!(e.remaining, 3500);
        // 同级更短：忽略（不回退时长、不发更新）。
        assert!(!e.merge_incoming(0, 1800, EFFECT_FLAGS_POTION));
        assert_eq!(e.remaining, 3500);
        // 同级更长（long_strength 9600）：覆盖时长。
        assert!(e.merge_incoming(0, 9600, EFFECT_FLAGS_POTION));
        assert_eq!((e.duration, e.remaining, e.elapsed), (9600, 9600, 0));
        // 高级覆盖：换级换时长（strong_strength II）。
        assert!(e.merge_incoming(1, 1800, EFFECT_FLAGS_POTION));
        assert_eq!((e.amplifier, e.remaining), (1, 1800));
        // 低级忽略（简化口径：不做 vanilla 隐藏弱效果复活，见模块头偏差清单）。
        assert!(!e.merge_incoming(0, 9600, EFFECT_FLAGS_POTION));
        assert_eq!((e.amplifier, e.remaining), (1, 1800));
        // 无限压过有限（同级）。
        let mut f = ActiveMobEffect::new(EFFECT_SPEED, 0, 100, EFFECT_FLAGS_POTION);
        assert!(f.merge_incoming(0, EFFECT_DURATION_INFINITE, EFFECT_FLAGS_POTION));
        assert!(f.is_infinite());
        // 有限不能压过无限（同级）。
        assert!(!f.merge_incoming(0, 9999, EFFECT_FLAGS_POTION));
        assert!(f.is_infinite());
    }

    #[test]
    fn p129_movement_and_melee_factors_are_pure_and_clamped() {
        let eff = |id: i32, amp: i32| ActiveMobEffect::new(id, amp, 100, EFFECT_FLAGS_POTION);
        assert_eq!(movement_speed_factor(&[]), 1.0, "no effect: identity");
        assert_eq!(movement_speed_factor(&[eff(EFFECT_SPEED, 0)]), 1.2);
        assert_eq!(movement_speed_factor(&[eff(EFFECT_SPEED, 1)]), 1.4);
        assert_eq!(movement_speed_factor(&[eff(EFFECT_SLOWNESS, 0)]), 0.85);
        assert_eq!(movement_speed_factor(&[eff(EFFECT_SLOWNESS, 3)]), 0.4, "strong slowness IV");
        let both = movement_speed_factor(&[eff(EFFECT_SPEED, 0), eff(EFFECT_SLOWNESS, 3)]);
        assert!((both - 0.48).abs() < 1e-12, "factors multiply: {both}");
        assert_eq!(movement_speed_factor(&[eff(EFFECT_SLOWNESS, 20)]), 0.0, "clamped at zero");
        // 近战：base 2（本服敌对 constants）+Strength I(+3)=5；Weakness I(-4) 钳 0；
        // 两者同存净额 1；无修正逐字节原值。
        assert_eq!(hostile_melee_damage(&[], 2.0), 2.0);
        assert_eq!(hostile_melee_damage(&[eff(EFFECT_STRENGTH, 0)], 2.0), 5.0);
        assert_eq!(hostile_melee_damage(&[eff(EFFECT_STRENGTH, 1)], 2.0), 8.0);
        assert_eq!(hostile_melee_damage(&[eff(EFFECT_WEAKNESS, 0)], 2.0), 0.0);
        assert_eq!(
            hostile_melee_damage(&[eff(EFFECT_STRENGTH, 0), eff(EFFECT_WEAKNESS, 0)], 2.0),
            1.0
        );
    }
}
