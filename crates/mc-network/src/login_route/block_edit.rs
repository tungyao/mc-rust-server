//! block_edit: server-authoritative dig/place decide + apply (moved from login_route.rs P17 section, no logic change).
use tokio::io::{AsyncRead, AsyncWrite};
use super::login::{emit_play_event, write_packet_any, PlayOptions};
use crate::chunk_cache::ChunkCache;
use crate::play_events::PlayEvent;
use mc_protocol::packets;
use mc_world::MutableWorld;
use std::net::SocketAddr;
use tracing::info;
use std::io;

// ---------------------------------------------------------------------------
// P17 方块编辑（服务端权威，net 线程即时判定 + 回包）。
//
// 约束：socket 所有权在 net 线程，ECS 没有写通道，因此权威判定必须和 socket
// 写在同一线程完成（判定规则仍是服务端规则：距离/越界/可挖/可放，客户端预测
// 只做参考，非法一律回滚重发）。ECS 通过 `MutableWorld` 共享看到同一份世界，
// 并负责定时/断线/退出刷盘（见 mc-server persist）。
// ---------------------------------------------------------------------------

/// 单方块变更：`new_id == old_id` 表示回滚重发（未落子）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockChange {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub old_id: u16,
    pub new_id: u16,
}

/// 权威判定结果：ack 序列号 + 要下发的 BlockUpdate 列表（空 = 只 ack）+
/// P18 掉落（仅挖掘成功时非空，调用方负责生成物品实体）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockEditOutcome {
    pub sequence: i32,
    pub changes: Vec<BlockChange>,
    pub drops: Vec<mc_world::Drop>,
}

pub(crate) fn eye_of(pos: (f64, f64, f64)) -> (f64, f64, f64) {
    (pos.0, pos.1 + mc_world::EYE_HEIGHT, pos.2)
}

pub(crate) fn eye_block_dist(eye: (f64, f64, f64), x: i32, y: i32, z: i32) -> f64 {
    let dx = eye.0 - (x as f64 + 0.5);
    let dy = eye.1 - (y as f64 + 0.5);
    let dz = eye.2 - (z as f64 + 0.5);
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// 目标 chunk 是否在玩家视距内（切比雪夫）。
pub(crate) fn in_view(center: mc_core::ChunkPos, radius: i32, x: i32, z: i32) -> bool {
    let c = mc_world::chunk_of_block(x, z);
    (c.0 - center.0).abs() <= radius && (c.1 - center.1).abs() <= radius
}

pub(crate) fn rollback(world: &MutableWorld, x: i32, y: i32, z: i32) -> BlockChange {
    let cur = world.get(x, y, z);
    BlockChange { x, y, z, old_id: cur, new_id: cur }
}

/// 挖掘权威判定（Player Action 0x29；status 按 26.3 jar `Action` ordinal）。
/// - status 0（START 开始挖掘）：只校验并 ack，**不破坏方块**。原版生存模式下客户端会播放
///   破坏进度动画，进度满后才发 status 3；在这里即时破坏会导致“点一下就没”（与原版不一致）。
/// - status 3（STOP 完成挖掘）：校验通过后破坏方块并按掉落表带出 drops。
/// - status 2（ABORT 取消）：只 ack。status 1（CHANGE 朝向）：直接忽略（客户端不走预测）。
///   status 4+（丢弃/吃食/换手）：无世界影响，直接忽略。
/// - 非法（越界/超距/出视距/空气/水）：回滚重发现状；`world` 为 None 时忽略不断线。
/// - 完成挖掘用 `MutableWorld::set_if` 原子 CAS：两连接同时挖同一格只有一方成功并
///   生成掉落，另一方拿到回滚（现状）且 `drops` 为空。
/// 判定内已落子（`set_if`），调用方负责：缓存失效 + 发 BlockUpdate/Ack + 投递事件。
pub fn decide_dig(
    world: Option<&MutableWorld>,
    eye: (f64, f64, f64),
    center: mc_core::ChunkPos,
    radius: i32,
    act: &packets::PlayerAction,
) -> Option<BlockEditOutcome> {
    // 旧入口逐字节保持旧行为：不启用工具规则，徒手 + 无附魔。
    decide_dig_with_tool(
        world,
        eye,
        center,
        radius,
        act,
        None,
        mc_world::tools::ToolEnchant::None,
        false,
    )
}

/// P47：带手持物品与附魔开关的挖掘判定。档位不够仍破坏方块但零掉落（与原版一致），
/// 时运/精准采集由 `mc_world::tools::drops_for_block_with_tool` 统一判定；
/// 不引入耐久/挖掘速度（无计时模型，见 HANDOFF）。
pub fn decide_dig_with_tool(
    world: Option<&MutableWorld>,
    eye: (f64, f64, f64),
    center: mc_core::ChunkPos,
    radius: i32,
    act: &packets::PlayerAction,
    held_item: Option<i32>,
    enchant: mc_world::tools::ToolEnchant,
    rules_enabled: bool,
) -> Option<BlockEditOutcome> {
    let world = world?;
    match act.status {
        packets::PLAYER_ACTION_START_DIG | packets::PLAYER_ACTION_FINISH_DIG => {
            let (x, y, z) = (act.x, act.y, act.z);
            let bad_range = !(mc_world::MIN_Y..=mc_world::WORLD_TOP_Y).contains(&y);
            if bad_range
                || !in_view(center, radius, x, z)
                || eye_block_dist(eye, x, y, z) > mc_world::MAX_REACH
            {
                return Some(BlockEditOutcome {
                    sequence: act.sequence,
                    changes: vec![rollback(world, x, y, z)],
                    drops: Vec::new(),
                });
            }
            let cur = world.get(x, y, z);
            if cur == mc_world::AIR_BLOCK_ID || cur == mc_world::WATER_BLOCK_ID {
                return Some(BlockEditOutcome {
                    sequence: act.sequence,
                    changes: vec![BlockChange { x, y, z, old_id: cur, new_id: cur }],
                    drops: Vec::new(),
                });
            }
            // 开始挖掘：目标合法，只 ack；让客户端自己播放破坏进度动画。
            if act.status == packets::PLAYER_ACTION_START_DIG {
                return Some(BlockEditOutcome {
                    sequence: act.sequence,
                    changes: Vec::new(),
                    drops: Vec::new(),
                });
            }
            // 完成挖掘：原子条件写。另一个连接已挖掉/改掉此格时 CAS 失败，
            // 只回现状（不生成第二份掉落），避免 N 连接并发挖一格刷出 N 份物品。
            match world.set_if(x, y, z, cur, mc_world::AIR_BLOCK_ID) {
                Some(old) => {
                    let drops = if rules_enabled {
                        mc_world::tools::drops_for_block_with_tool(
                            old, x, y, z, world.seed(), held_item, enchant,
                        )
                    } else {
                        mc_world::drops_for_block(old, x, y, z, world.seed())
                    };
                    Some(BlockEditOutcome {
                        sequence: act.sequence,
                        changes: vec![BlockChange {
                            x,
                            y,
                            z,
                            old_id: old,
                            new_id: mc_world::AIR_BLOCK_ID,
                        }],
                        drops,
                    })
                }
                None => Some(BlockEditOutcome {
                    sequence: act.sequence,
                    changes: vec![rollback(world, x, y, z)],
                    drops: Vec::new(),
                }),
            }
        }
        packets::PLAYER_ACTION_CANCEL_DIG => {
            Some(BlockEditOutcome { sequence: act.sequence, changes: Vec::new(), drops: Vec::new() })
        }
        _ => None,
    }
}

/// 放置权威判定（Use Item On 0x42）：目标 = 被点方块 + face 偏移。
/// 要求：被点方块是实心（非空气/水）、目标可替换（空气/水）、y/视距/距离合法；
/// 否则回滚重发目标现状。`place_id` 由服务端选择（P17 固定默认材料）。
pub fn decide_place(
    world: Option<&MutableWorld>,
    eye: (f64, f64, f64),
    center: mc_core::ChunkPos,
    radius: i32,
    act: &packets::UseItemOn,
    place_id: u16,
) -> Option<BlockEditOutcome> {
    let world = world?;
    let face = i8::try_from(act.face).ok().and_then(packets::face_offset);
    let Some((dx, dy, dz)) = face else {
        return Some(BlockEditOutcome { sequence: act.sequence, changes: Vec::new(), drops: Vec::new() });
    };
    let (tx, ty, tz) = (act.x + dx, act.y + dy, act.z + dz);
    if !(mc_world::MIN_Y..=mc_world::WORLD_TOP_Y).contains(&act.y)
        || !(mc_world::MIN_Y..=mc_world::WORLD_TOP_Y).contains(&ty)
        || !in_view(center, radius, tx, tz)
        || eye_block_dist(eye, act.x, act.y, act.z) > mc_world::MAX_REACH
        || !mc_world::is_placeable(place_id)
    {
        return Some(BlockEditOutcome {
            sequence: act.sequence,
            changes: vec![rollback(world, tx, ty, tz)],
            drops: Vec::new(),
        });
    }
    let clicked = world.get(act.x, act.y, act.z);
    if clicked == mc_world::AIR_BLOCK_ID || clicked == mc_world::WATER_BLOCK_ID {
        return Some(BlockEditOutcome {
            sequence: act.sequence,
            changes: vec![rollback(world, tx, ty, tz)],
            drops: Vec::new(),
        });
    }
    let cur = world.get(tx, ty, tz);
    if !mc_world::is_replaceable(cur) {
        return Some(BlockEditOutcome {
            sequence: act.sequence,
            changes: vec![BlockChange { x: tx, y: ty, z: tz, old_id: cur, new_id: cur }],
            drops: Vec::new(),
        });
    }
    let old = world.set(tx, ty, tz, place_id);
    Some(BlockEditOutcome {
        sequence: act.sequence,
        changes: vec![BlockChange { x: tx, y: ty, z: tz, old_id: old, new_id: place_id }],
        drops: Vec::new(),
    })
}

/// P22/P33 种植判定（手持小麦种子/胡萝卜/马铃薯/甜菜种子对土壤**顶面**右键）；
/// P23 起树苗（`oak_sapling`）复用同一路径（`plant_id` 区分）；
/// P27 起土壤含耕地（种在耕地上加速生长，见 `DropState::tick_crops`）：
/// 要求：face=顶面(+Y)，被点是土壤（草/泥土/耕地），目标（被点上方 1 格）是空气、
/// y/视距/距离合法；否则回滚重发目标现状（非法 face 只 ack）。
/// 成功时目标落 `plant_id`（小麦/新作物传各自 `CropSpec::base_id`，树苗传
/// `OAK_SAPLING_BLOCK_ID`）。判定内已落子，调用方负责：缓存失效 + 发 BlockUpdate/Ack + 生长登记（作物，树苗另走单次长树）+
/// 扣手持 + 投递事件（复用 `apply_block_outcome`，走 P21 广播）。
pub fn decide_plant(
    world: Option<&MutableWorld>,
    eye: (f64, f64, f64),
    center: mc_core::ChunkPos,
    radius: i32,
    act: &packets::UseItemOn,
    plant_id: u16,
) -> Option<BlockEditOutcome> {
    super::crops::decide_plant_top(
        world,
        eye,
        center,
        radius,
        act,
        plant_id,
        mc_world::crops::Soil::Crop,
    )
}

/// P27 耕地判定（手持任意锄头对草方块/泥土**顶面**右键）：
/// 要求与 `decide_plant` 同口径（face=顶面，被点是草/泥土，y/视距/距离合法）；
/// 成功时**被点格本身**变耕地（`FARMLAND_BLOCK_ID`，原版同：hoe 把土变成 farmland，
/// 不是在上方放新方块）。上方有作物也不拦（耕后作物自动加速，见 `tick_crops`）。
/// 已耕/石头等非土壤 → 回滚重发被点现状（无变化）；非法 face 只 ack。
/// 不扣锄头（无耐久系统，见 HANDOFF §5）；调用方只做三步（缓存失效 + 发包 + 广播）。
pub fn decide_till(
    world: Option<&MutableWorld>,
    eye: (f64, f64, f64),
    center: mc_core::ChunkPos,
    radius: i32,
    act: &packets::UseItemOn,
) -> Option<BlockEditOutcome> {
    let world = world?;
    if act.face != 1 {
        return Some(BlockEditOutcome { sequence: act.sequence, changes: Vec::new(), drops: Vec::new() });
    }
    let (x, y, z) = (act.x, act.y, act.z);
    if !(mc_world::MIN_Y..=mc_world::WORLD_TOP_Y).contains(&y)
        || !in_view(center, radius, x, z)
        || eye_block_dist(eye, x, y, z) > mc_world::MAX_REACH
    {
        return Some(BlockEditOutcome {
            sequence: act.sequence,
            changes: vec![rollback(world, x, y, z)],
            drops: Vec::new(),
        });
    }
    let clicked = world.get(x, y, z);
    if clicked != mc_world::GRASS_BLOCK_ID && clicked != mc_world::DIRT_BLOCK_ID {
        return Some(BlockEditOutcome {
            sequence: act.sequence,
            changes: vec![rollback(world, x, y, z)],
            drops: Vec::new(),
        });
    }
    let old = world.set(x, y, z, mc_world::FARMLAND_BLOCK_ID);
    Some(BlockEditOutcome {
        sequence: act.sequence,
        changes: vec![BlockChange { x, y, z, old_id: old, new_id: mc_world::FARMLAND_BLOCK_ID }],
        drops: Vec::new(),
    })
}

/// P101 拉杆右键翻转判定（**被点格本身** powered 位翻转，原版 `LeverBlock.pull` 口径）：
/// 要求被点是拉杆、y/视距/距离合法；成功时原地翻转 `mc_world::redstone::lever_toggled`
/// （状态其余属性 face/facing 保位）。非法 → 回滚重发被点现状；无世界 → None。
/// 调用方负责发包/广播；红石重算在 `apply_block_outcome` 的开关钩子里统一做。
pub fn decide_lever_toggle(
    world: Option<&MutableWorld>,
    eye: (f64, f64, f64),
    center: mc_core::ChunkPos,
    radius: i32,
    act: &packets::UseItemOn,
) -> Option<BlockEditOutcome> {
    let world = world?;
    let (x, y, z) = (act.x, act.y, act.z);
    if !(mc_world::MIN_Y..=mc_world::WORLD_TOP_Y).contains(&y)
        || !in_view(center, radius, x, z)
        || eye_block_dist(eye, x, y, z) > mc_world::MAX_REACH
    {
        return Some(BlockEditOutcome {
            sequence: act.sequence,
            changes: vec![rollback(world, x, y, z)],
            drops: Vec::new(),
        });
    }
    let cur = world.get(x, y, z);
    if !mc_world::redstone::is_lever(cur) {
        return Some(BlockEditOutcome {
            sequence: act.sequence,
            changes: vec![BlockChange { x, y, z, old_id: cur, new_id: cur }],
            drops: Vec::new(),
        });
    }
    let new_id = mc_world::redstone::lever_toggled(cur);
    let old = world.set(x, y, z, new_id);
    Some(BlockEditOutcome {
        sequence: act.sequence,
        changes: vec![BlockChange { x, y, z, old_id: old, new_id }],
        drops: Vec::new(),
    })
}

/// P27/P33 骨粉作用目标（`decide_bonemeal` 的判定结果）：
/// - `Wheat`：**任意作物**（含小麦）已推进 1~2 阶段（世界内已落子，调用方同步
///   生长跟踪 + 扣 1 骨粉）；变体名保留 `Wheat` 以兼容 P27 旧测试/调用方；
/// - `GrowTree`：树苗立即长成小橡树（调用方走 `DropState::grow_sapling_now` 落多格 +
///   扣 1 骨粉；土壤不行则该函数返回 false，调用方按 `Noop` 处理）；
/// - `Noop`：成熟作物/非作物（resend 供回滚重发，不扣骨粉）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BonemealAction {
    Wheat(BlockEditOutcome),
    GrowTree { x: i32, y: i32, z: i32, sequence: i32 },
    /// P37：其它树种/红树繁殖体立刻长树（材质按各自真实 ID）。
    GrowTreeKind {
        x: i32,
        y: i32,
        z: i32,
        sequence: i32,
        spec: &'static mc_world::crops::TreeSpec,
    },
    Noop { sequence: i32, resend: BlockChange },
}

/// P27/P33 骨粉判定（手持骨粉右键**作物/树苗本身**，任意 face）：
/// 作物未熟（含小麦/胡萝卜/马铃薯/甜菜）→ 按 `bonemeal_advance`（确定性 1~2）
/// 推进并钳制到该作物的 `max_age`，世界内落子；已熟 → `Noop`（原版不消耗）；
/// 树苗 → `GrowTree`（土壤检查在生长函数里做）；点其它方块 → `Noop`；
/// y/视距/距离非法 → `None`（调用方只 ack，不断线）。
pub fn decide_bonemeal(
    world: Option<&MutableWorld>,
    eye: (f64, f64, f64),
    center: mc_core::ChunkPos,
    radius: i32,
    act: &packets::UseItemOn,
) -> Option<BonemealAction> {
    let world = world?;
    let (x, y, z) = (act.x, act.y, act.z);
    if !(mc_world::MIN_Y..=mc_world::WORLD_TOP_Y).contains(&y)
        || !in_view(center, radius, x, z)
        || eye_block_dist(eye, x, y, z) > mc_world::MAX_REACH
    {
        return None;
    }
    match super::crops::decide_bonemeal_crop(world, (x, y, z), act.sequence)? {
        super::crops::BonemealDecision::Advance(outcome) => Some(BonemealAction::Wheat(outcome)),
        super::crops::BonemealDecision::GrowOak => {
            Some(BonemealAction::GrowTree { x, y, z, sequence: act.sequence })
        }
        super::crops::BonemealDecision::GrowSpecies(spec) => {
            Some(BonemealAction::GrowTreeKind { x, y, z, sequence: act.sequence, spec })
        }
        super::crops::BonemealDecision::Noop => {
            let cur = world.get(x, y, z);
            Some(BonemealAction::Noop {
                sequence: act.sequence,
                resend: BlockChange { x, y, z, old_id: cur, new_id: cur },
            })
        }
    }
}

/// P101：右键已存在的拉杆 → 翻转 powered（不放方块、不扣手持），红石重算由
/// `apply_block_outcome` 的开关钩子统一完成。返回 true = 已处理（调用方 continue，
/// 不得再走通用放置）；范围外拉杆由判定回滚重发并回 Ack，同样算已处理（与原版
/// 交互优先、不穿透放置一致）。开关关或被点非拉杆 → false（旧行为不变）。
#[allow(clippy::too_many_arguments)]
pub(crate) async fn handle_lever_use<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    addr: SocketAddr,
    profile: &mc_core::PlayerProfile,
    opts: &PlayOptions,
    cache: Option<&ChunkCache>,
    act: &packets::UseItemOn,
    eye: (f64, f64, f64),
    center: mc_core::ChunkPos,
    radius: i32,
) -> io::Result<bool> {
    if !opts.redstone {
        return Ok(false);
    }
    let Some(world) = &opts.mutable_world else {
        return Ok(false);
    };
    if !mc_world::redstone::is_lever(world.get(act.x, act.y, act.z)) {
        return Ok(false);
    }
    let outcome = mc_world::with_journal_actor(opts.conn_id, || {
        decide_lever_toggle(Some(world.as_ref()), eye, center, radius, act)
    });
    let Some(outcome) = outcome else {
        return Ok(false);
    };
    apply_block_outcome(stream, addr, profile, opts, cache, &outcome).await?;
    Ok(true)
}

/// P112 按钮右键按压判定（**被点格本身** powered 位落 true + 时序脉冲武装，
/// 原版 `ButtonBlock.onPressed` 口径；松开归零由唯一 ticker 到期重算完成）：
/// 要求被点是按钮、y/视距/距离合法；成功时 `world.set` powered=true 并
/// `arm_button_pulse`（石头 20 tick / 木头 30 tick，已通电时再按刷新到期）。
/// 非法 → 回滚重发被点现状；无世界 → None。红石重算由 `apply_block_outcome`
/// 的开关钩子统一做（已通电再按时 old==new 不触发重算，但武装已刷新）。
pub fn decide_button_press(
    world: Option<&MutableWorld>,
    eye: (f64, f64, f64),
    center: mc_core::ChunkPos,
    radius: i32,
    act: &packets::UseItemOn,
) -> Option<BlockEditOutcome> {
    let world = world?;
    let (x, y, z) = (act.x, act.y, act.z);
    if !(mc_world::MIN_Y..=mc_world::WORLD_TOP_Y).contains(&y)
        || !in_view(center, radius, x, z)
        || eye_block_dist(eye, x, y, z) > mc_world::MAX_REACH
    {
        return Some(BlockEditOutcome {
            sequence: act.sequence,
            changes: vec![rollback(world, x, y, z)],
            drops: Vec::new(),
        });
    }
    let cur = world.get(x, y, z);
    if !mc_world::redstone::is_button(cur) {
        return Some(BlockEditOutcome {
            sequence: act.sequence,
            changes: vec![BlockChange { x, y, z, old_id: cur, new_id: cur }],
            drops: Vec::new(),
        });
    }
    let new_id = mc_world::redstone::button_with_powered(cur, true);
    let old = world.set(x, y, z, new_id);
    world.arm_button_pulse((x, y, z));
    Some(BlockEditOutcome {
        sequence: act.sequence,
        changes: vec![BlockChange { x, y, z, old_id: old, new_id }],
        drops: Vec::new(),
    })
}

/// P112：右键已存在的按钮 → 按压发脉冲（不放方块、不扣手持），红石重算由
/// `apply_block_outcome` 的开关钩子统一完成。返回 true = 已处理（调用方 continue，
/// 不得再走通用放置）；开关关或被点非按钮 → false（旧行为不变）。
#[allow(clippy::too_many_arguments)]
pub(crate) async fn handle_button_use<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    addr: SocketAddr,
    profile: &mc_core::PlayerProfile,
    opts: &PlayOptions,
    cache: Option<&ChunkCache>,
    act: &packets::UseItemOn,
    eye: (f64, f64, f64),
    center: mc_core::ChunkPos,
    radius: i32,
) -> io::Result<bool> {
    if !opts.redstone {
        return Ok(false);
    }
    let Some(world) = &opts.mutable_world else {
        return Ok(false);
    };
    if !mc_world::redstone::is_button(world.get(act.x, act.y, act.z)) {
        return Ok(false);
    }
    let outcome = mc_world::with_journal_actor(opts.conn_id, || {
        decide_button_press(Some(world.as_ref()), eye, center, radius, act)
    });
    let Some(outcome) = outcome else {
        return Ok(false);
    };
    apply_block_outcome(stream, addr, profile, opts, cache, &outcome).await?;
    Ok(true)
}

/// 落子后动作：缓存失效 → 发 BlockUpdate → 发 Ack → 投递 BlockEdit 事件。
/// P21：每个 BlockUpdate 同步广播给视距内其它连接（`Ack` 仍只回操作者本人，
/// 客户端序列预测是 per-connection 的）；无 hub 时行为与旧版逐字节一致。
pub(crate) async fn apply_block_outcome<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    addr: SocketAddr,
    profile: &mc_core::PlayerProfile,
    opts: &PlayOptions,
    cache: Option<&ChunkCache>,
    outcome: &BlockEditOutcome,
) -> io::Result<()> {
    // P101：编辑已落子后同步重算红石受影响区（非 ticker 轮询；开关关时跳过）。
    // 派生变化（灯/门/线功率…）与活塞搬运的真实编辑追加到同一次广播尾部，
    // 仍在本次 Ack 之前（客户端预测确认不被插队）。统计/破坏音效只认原始变化（见下）。
    let primary_len = outcome.changes.len();
    let mut all_changes: Vec<BlockChange> = outcome.changes.clone();
    if opts.redstone {
        if let Some(world) = &opts.mutable_world {
            let seeds: Vec<mc_world::redstone::Pos> = outcome
                .changes
                .iter()
                .filter(|c| c.old_id != c.new_id)
                .map(|c| (c.x, c.y, c.z))
                .collect();
            if !seeds.is_empty() {
                for e in world.recompute_redstone_around(&seeds) {
                    all_changes.push(BlockChange {
                        x: e.pos.0,
                        y: e.pos.1,
                        z: e.pos.2,
                        old_id: e.old_id,
                        new_id: e.new_id,
                    });
                }
            }
        }
    }
    for (change_idx, c) in all_changes.iter().enumerate() {
        let is_primary = change_idx < primary_len;
        if let Some(cache) = cache {
            cache.invalidate(mc_world::chunk_of_block(c.x, c.z));
        }
        // P46：挖/放改变水体邻接关系时，给全服唯一流体 ticker 排队（V2 才真正传播）。
        // Ack 仍只回本连接，流体广播走 ticker 的 hub.broadcast（except=0）。
        if let Some(fluid) = &opts.fluid {
            fluid.on_block_change(c.x, c.y, c.z, c.old_id, c.new_id);
        }
        if c.new_id != c.old_id {
            info!(
                "play block edit uuid={} name={} conn_id={} pos=({},{},{}) {}->{} seq={}",
                profile.uuid, profile.username, opts.conn_id, c.x, c.y, c.z, c.old_id, c.new_id,
                outcome.sequence
            );
        }
        let mut body = Vec::new();
        packets::BlockUpdate { x: c.x, y: c.y, z: c.z, block_id: c.new_id as i32 }
            .encode_body(&mut body);
        if let Some(hub) = &opts.hub {
            hub.broadcast(
                opts.conn_id,
                mc_world::chunk_of_block(c.x, c.z),
                packets::PLAY_BLOCK_UPDATE_S2C_ID,
                &body,
            );
        }
        write_packet_any(stream, packets::PLAY_BLOCK_UPDATE_S2C_ID, &body, opts.threshold).await?;
        emit_play_event(
            &opts.events,
            PlayEvent::BlockEdit {
                addr,
                conn_id: opts.conn_id,
                x: c.x,
                y: c.y,
                z: c.z,
                old_id: c.old_id,
                new_id: c.new_id,
            },
        );
        // P70：营火方块被挖：共享格食物塞给挖掘者背包（塞不下保留共享格），快照同步。
        // P101：派生/活塞搬运变化不是玩家挖掘，不触发营火/统计/破坏反馈（is_primary 门）。
        if is_primary && c.old_id == mc_world::drops::CAMPFIRE_BLOCK_ID && c.new_id == mc_world::AIR_BLOCK_ID {
            if let Some(ds) = &opts.drops {
                ds.campfire_broken((c.x, c.y, c.z), opts.conn_id);
            }
        }
        // P53 A7：在既有 PlayEvent::BlockEdit 路径累加本地统计（不发包、不新增 ticker）。
        if opts.stats && is_primary && c.old_id != c.new_id {
            if let Some(ds) = &opts.drops {
                let stat = if c.new_id == mc_world::AIR_BLOCK_ID {
                    mc_world::store::stat_id::MINED
                } else if c.old_id == mc_world::AIR_BLOCK_ID {
                    mc_world::store::stat_id::PLACED
                } else {
                    0
                };
                if stat != 0 {
                    ds.record_stat(opts.conn_id, stat);
                }
            }
        }
        // P86：挖掘一次下发 AwardStats（MINED + 被挖 block id + 1，给本人 unicast；
        // 开关默认关，旧包流不变；放置暂不推，后续接）。
        if opts.award_stats && is_primary && c.new_id == mc_world::AIR_BLOCK_ID && c.old_id != c.new_id {
            if let Some(hub) = &opts.hub {
                hub.unicast(
                    opts.conn_id,
                    packets::PLAY_AWARD_STATS_S2C_ID,
                    crate::broadcast::BroadcastHub::mined_award_body(c.old_id),
                );
            }
        }
        // P103：真放置（旧格可替换→新非空气方块）评估 placed_block 白名单
        // （开关默认关，旧包流不变；种植同走本路径，耕地/骨粉为非替换旧格不计）。
        if opts.advancements
            && c.new_id != mc_world::AIR_BLOCK_ID
            && c.old_id != c.new_id
            && mc_world::is_replaceable(c.old_id)
        {
            if let (Some(ds), Some(name)) = (
                &opts.drops,
                mc_registry::block_name(u32::from(c.new_id)),
            ) {
                crate::advancements::notify_placed(&opts.hub, ds, opts.conn_id, name);
            }
        }
        // P88（2026-12-01 修正）：破坏音效粒子只跟真破坏走（new air），只发
        // 原版那一套 LevelEvent 2001（客户端收到自带破坏粒子+破坏音）。
        // 放置不发 2001（原版放置无碎裂特效，否则放置原木也会播“砍伐动画”）；
        // 不再另发 LevelParticles（与 2001 重复，视觉上“播两次”）。
        // 本人直写 + 视距扇出，与 BlockUpdate 同口径；回滚不带效果。
        if opts.sound_particles && is_primary && c.new_id == mc_world::AIR_BLOCK_ID && c.old_id != c.new_id {
            let lv = crate::sound_particles::break_level_event_body(c.x, c.y, c.z, c.old_id as i32);
            if let Some(hub) = &opts.hub {
                let chunk = mc_world::chunk_of_block(c.x, c.z);
                hub.broadcast(opts.conn_id, chunk, packets::PLAY_LEVEL_EVENT_S2C_ID, &lv);
            }
            write_packet_any(stream, packets::PLAY_LEVEL_EVENT_S2C_ID, &lv, opts.threshold).await?;
        }
    }
    let mut ack = Vec::new();
    mc_protocol::write_varint(outcome.sequence, &mut ack);
    write_packet_any(stream, packets::PLAY_BLOCK_CHANGED_ACK_S2C_ID, &ack, opts.threshold).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_world::{WorldGen, DEFAULT_SEED};
    use std::sync::Arc;

    /// P17 判定单测共用夹具：默认 seed 出生点 (369,h,381)，脚站在地表草上方。
    fn dig_fixture() -> (MutableWorld, (f64, f64, f64), mc_core::ChunkPos) {
        let world = MutableWorld::new(DEFAULT_SEED);
        let s = WorldGen::new(DEFAULT_SEED).spawn_pos();
        let feet = (s.0 as f64 + 0.5, s.1 as f64, s.2 as f64 + 0.5);
        (world, feet, mc_core::ChunkPos(s.0.div_euclid(16), s.2.div_euclid(16)))
    }

    fn grass_top() -> (i32, i32, i32) {
        let s = WorldGen::new(DEFAULT_SEED).spawn_pos();
        (s.0, s.1 - 1, s.2)
    }

    /// P101：拉杆右键翻转 powered 位（保 face/facing），再点翻回；非拉杆/超距只回滚。
    #[test]
    fn p101_lever_toggle_flips_powered_and_back() {
        let (world, feet, center) = dig_fixture();
        let (x, y, z) = grass_top();
        let eye = eye_of(feet);
        world.set(x, y + 1, z, mc_world::redstone::LEVER_DEFAULT_ID);
        let act = packets::UseItemOn {
            hand: 0, x, y: y + 1, z, face: 1,
            cursor_x: 0.5, cursor_y: 1.0, cursor_z: 0.5,
            inside_block: false, world_border_hit: false, sequence: 101,
        };
        let out = decide_lever_toggle(Some(&world), eye, center, 2, &act).unwrap();
        let on = mc_world::redstone::lever_toggled(mc_world::redstone::LEVER_DEFAULT_ID);
        assert!(mc_world::redstone::lever_is_powered(on));
        assert_eq!(out.changes, vec![BlockChange {
            x, y: y + 1, z,
            old_id: mc_world::redstone::LEVER_DEFAULT_ID, new_id: on,
        }]);
        assert_eq!(world.get(x, y + 1, z), on);
        // 再点翻回。
        let out2 = decide_lever_toggle(Some(&world), eye, center, 2, &act).unwrap();
        assert_eq!(out2.changes[0].new_id, mc_world::redstone::LEVER_DEFAULT_ID);
        // 点非拉杆：回滚重发，不落子。
        let before = world.override_count();
        world.set(x, y + 1, z, mc_world::STONE_BLOCK_ID);
        let out3 = decide_lever_toggle(Some(&world), eye, center, 2, &act).unwrap();
        assert_eq!(out3.changes[0].old_id, out3.changes[0].new_id);
        assert_eq!(world.get(x, y + 1, z), mc_world::STONE_BLOCK_ID);
        assert_eq!(world.override_count(), before);
        // 超距：回滚；无世界：忽略。
        let far_eye = (eye.0 + 100.0, eye.1, eye.2);
        let out4 = decide_lever_toggle(Some(&world), far_eye, center, 2, &act).unwrap();
        assert_eq!(out4.changes[0].old_id, out4.changes[0].new_id);
        assert!(decide_lever_toggle(None, eye, center, 2, &act).is_none());
    }

    /// P112：石头按钮右键按压落 powered=true 并武装 20 tick 脉冲（到期归零）；
    /// 非按钮只回滚、无世界忽略。
    #[test]
    fn p112_button_press_arms_pulse_and_expires() {
        let (world, feet, center) = dig_fixture();
        let (x, y, z) = grass_top();
        let eye = eye_of(feet);
        // stone_button 区间起点 8565、默认态 8574（data/777/full/blocks.json 实测）。
        let stone_def = mc_registry::block_id("minecraft:stone_button").unwrap() as u16;
        assert_eq!(stone_def, 8574);
        let stone_pressed = mc_world::redstone::button_with_powered(stone_def, true);
        assert_eq!(stone_pressed, 8573);
        world.set(x, y + 1, z, stone_def);
        world.set(x + 1, y + 1, z, mc_world::redstone::REDSTONE_WIRE_DEFAULT_ID);
        let act = packets::UseItemOn {
            hand: 0, x, y: y + 1, z, face: 1,
            cursor_x: 0.5, cursor_y: 1.0, cursor_z: 0.5,
            inside_block: false, world_border_hit: false, sequence: 112,
        };
        let out = decide_button_press(Some(&world), eye, center, 2, &act).unwrap();
        assert_eq!(
            out.changes,
            vec![BlockChange { x, y: y + 1, z, old_id: stone_def, new_id: stone_pressed }]
        );
        assert!(mc_world::redstone::button_is_powered(world.get(x, y + 1, z)));
        world.recompute_redstone_around(&[(x, y + 1, z)]);
        assert_eq!(
            mc_world::redstone::wire_power(world.visible_block(x + 1, y + 1, z)),
            15,
            "按压后邻线通电"
        );
        world.advance_redstone_ticks(20);
        assert!(
            !mc_world::redstone::button_is_powered(world.visible_block(x, y + 1, z)),
            "石头按钮 20 tick 后派生态归零"
        );
        assert_eq!(
            mc_world::redstone::wire_power(world.visible_block(x + 1, y + 1, z)),
            0
        );
        // 点非按钮：回滚重发，不落子。
        world.set(x, y + 1, z, mc_world::STONE_BLOCK_ID);
        let out2 = decide_button_press(Some(&world), eye, center, 2, &act).unwrap();
        assert_eq!(out2.changes[0].old_id, out2.changes[0].new_id);
        assert!(decide_button_press(None, eye, center, 2, &act).is_none());
    }

    #[test]
    fn dig_start_only_acks_and_finish_breaks_grass() {
        let (world, feet, center) = dig_fixture();
        let (x, y, z) = grass_top();
        let eye = eye_of(feet);

        // 开始挖掘：目标合法，只 ack，不破坏、不掉落（让客户端播放破坏进度动画）。
        let start = packets::PlayerAction {
            status: packets::PLAYER_ACTION_START_DIG, x, y, z, face: 1, sequence: 5,
        };
        let out = decide_dig(Some(&world), eye, center, 2, &start).unwrap();
        assert_eq!(out.sequence, 5);
        assert!(out.changes.is_empty(), "START_DIG must not break the block");
        assert!(out.drops.is_empty(), "START_DIG must not drop items");
        assert_eq!(world.get(x, y, z), mc_world::GRASS_BLOCK_ID);
        assert_eq!(world.dirty_len(), 0);

        // 完成挖掘：真正破坏并带出 dirt 掉落（item 55×1）。
        let finish = packets::PlayerAction {
            status: packets::PLAYER_ACTION_FINISH_DIG, x, y, z, face: 1, sequence: 6,
        };
        let out = decide_dig(Some(&world), eye, center, 2, &finish).unwrap();
        assert_eq!(out.sequence, 6);
        assert_eq!(
            out.changes,
            vec![BlockChange { x, y, z, old_id: mc_world::GRASS_BLOCK_ID, new_id: 0 }]
        );
        assert_eq!(world.get(x, y, z), 0, "decide must apply the edit");
        assert_eq!(world.dirty_len(), 1);
        assert_eq!(
            out.drops,
            vec![mc_world::Drop { item_id: mc_world::drops::ITEM_DIRT, count: 1 }]
        );
    }

    #[test]
    fn concurrent_finish_dig_on_one_block_drops_once() {
        // R1：两连接同时挖同一格，set_if 的 CAS 只允许一方成功，不能刷出双份掉落。
        let world = Arc::new(MutableWorld::new(DEFAULT_SEED));
        let s = WorldGen::new(DEFAULT_SEED).spawn_pos();
        let (x, y, z) = (s.0, s.1 - 1, s.2);
        let feet = (s.0 as f64 + 0.5, s.1 as f64, s.2 as f64 + 0.5);
        let center = mc_world::chunk_of_block(x, z);
        let act = packets::PlayerAction {
            status: packets::PLAYER_ACTION_FINISH_DIG, x, y, z, face: 1, sequence: 7,
        };
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let handles: Vec<_> = (0..2)
            .map(|_| {
                let world = Arc::clone(&world);
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    barrier.wait();
                    decide_dig(Some(&world), eye_of(feet), center, 2, &act).unwrap()
                })
            })
            .collect();
        let outcomes: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert_eq!(
            outcomes.iter().filter(|o| !o.drops.is_empty()).count(),
            1,
            "two concurrent FINISH_DIG must not produce two drops: {outcomes:?}"
        );
        assert_eq!(world.get(x, y, z), mc_world::AIR_BLOCK_ID, "block must be dug exactly once");
    }

    #[test]
    fn dig_drops_follow_block_and_rollback_has_none() {
        let (world, feet, center) = dig_fixture();
        let eye = eye_of(feet);
        // 回滚（挖空气）无掉落。
        let (x, y, z) = grass_top();
        world.set(x, y, z, 0);
        let air_out = decide_dig(
            Some(&world),
            eye,
            center,
            2,
            &packets::PlayerAction {
                status: packets::PLAYER_ACTION_FINISH_DIG, x, y, z, face: 1, sequence: 1,
            },
        )
        .unwrap();
        assert!(air_out.drops.is_empty(), "rollback must not drop");
        // cancel(ABORT=2) 只 ack，无掉落。
        let cancel = decide_dig(
            Some(&world),
            eye,
            center,
            2,
            &packets::PlayerAction {
                status: packets::PLAYER_ACTION_CANCEL_DIG, x, y, z, face: 0, sequence: 8,
            },
        )
        .unwrap();
        assert!(cancel.drops.is_empty());
    }

    #[test]
    fn abort_and_direction_change_never_break() {
        // P18.2 回归：ABORT(2) 是松开鼠标，不是完成——绝不能落子；
        // CHANGE(1) 直接忽略（客户端不走预测，不用 ack）。
        let (world, feet, center) = dig_fixture();
        let (x, y, z) = grass_top();
        let eye = eye_of(feet);
        let abort = packets::PlayerAction {
            status: packets::PLAYER_ACTION_CANCEL_DIG, x, y, z, face: 1, sequence: 9,
        };
        let out = decide_dig(Some(&world), eye, center, 2, &abort).unwrap();
        assert!(out.changes.is_empty(), "ABORT must not break the block");
        assert!(out.drops.is_empty());
        assert_eq!(world.get(x, y, z), mc_world::GRASS_BLOCK_ID);
        let change = packets::PlayerAction {
            status: packets::PLAYER_ACTION_CHANGE_DIRECTION, x, y, z, face: 1, sequence: 10,
        };
        assert!(
            decide_dig(Some(&world), eye, center, 2, &change).is_none(),
            "CHANGE direction must be ignored without ack"
        );
        assert_eq!(world.get(x, y, z), mc_world::GRASS_BLOCK_ID);
    }

    #[test]
    fn dig_rejects_air_water_far_out_of_view_and_bad_y() {
        let (world, feet, center) = dig_fixture();
        let (x, y, z) = grass_top();
        let eye = eye_of(feet);
        // 挖空气：回滚重发空气，不落子。
        world.set(x, y, z, 0);
        let air_out = decide_dig(
            Some(&world),
            eye,
            center,
            2,
            &packets::PlayerAction {
                    status: packets::PLAYER_ACTION_FINISH_DIG, x, y, z, face: 1, sequence: 1,
                },
        )
        .unwrap();
        assert_eq!(air_out.changes.len(), 1);
        assert_eq!(air_out.changes[0].new_id, 0);
        assert_eq!(world.override_count(), 1, "rollback must not add entries");
        // 超距（出生点 100 格外）：回滚，世界不变。
        let far = decide_dig(
            Some(&world),
            eye,
            center,
            2,
            &packets::PlayerAction {
                status: packets::PLAYER_ACTION_FINISH_DIG, x: x + 100, y, z, face: 1, sequence: 2,
            },
        )
        .unwrap();
        assert_eq!(far.changes[0].old_id, far.changes[0].new_id);
        assert_eq!(world.override_count(), 1);
        // 出视距（视距 2，目标 chunk 差 10）：回滚。
        let oov = decide_dig(
            Some(&world),
            eye,
            center,
            2,
            &packets::PlayerAction { status: 0, x: x + 160, y, z, face: 1, sequence: 3 },
        )
        .unwrap();
        assert_eq!(oov.changes[0].old_id, oov.changes[0].new_id);
        // y 越界：回滚为空气。
        let bad_y = decide_dig(
            Some(&world),
            eye,
            center,
            2,
            &packets::PlayerAction { status: 0, x, y: 400, z, face: 1, sequence: 4 },
        )
        .unwrap();
        assert_eq!(bad_y.changes[0].new_id, 0);
    }

    #[test]
    fn dig_cancel_acks_drop_statuses_and_missing_world_ignored() {
        let (world, feet, center) = dig_fixture();
        let (x, y, z) = grass_top();
        let eye = eye_of(feet);
        let cancel = decide_dig(
            Some(&world),
            eye,
            center,
            2,
            &packets::PlayerAction {
                status: packets::PLAYER_ACTION_CANCEL_DIG, x, y, z, face: 0, sequence: 8,
            },
        )
        .unwrap();
        assert!(cancel.changes.is_empty(), "cancel must only ack");
        assert_eq!(cancel.sequence, 8);
        // 丢弃/吃食/换手：无世界影响，直接忽略（不 ack，避免误确认旧序列）。
        for status in [4, 5, 6, 7, 8, 99] {
            assert!(
                decide_dig(
                    Some(&world),
                    eye,
                    center,
                    2,
                    &packets::PlayerAction { status, x, y, z, face: 0, sequence: 0 },
                )
                .is_none(),
                "status={status} must be ignored"
            );
        }
        // 无世界（旧入口）：不断线，只忽略。
        assert!(
            decide_dig(
                None,
                eye,
                center,
                2,
                &packets::PlayerAction {
                    status: packets::PLAYER_ACTION_FINISH_DIG, x, y, z, face: 1, sequence: 1,
                },
            )
            .is_none()
        );
    }

    #[test]
    fn place_on_dirt_top_succeeds_and_occupied_rolls_back() {
        let (world, feet, center) = dig_fixture();
        let (x, y, z) = grass_top();
        let eye = eye_of(feet);
        // 先挖掉草，露出泥土。
        world.set(x, y, z, 0);
        // 点泥土顶面放石头。
        let act = packets::UseItemOn {
            hand: 0,
            x,
            y: y - 1,
            z,
            face: 1,
            cursor_x: 0.5,
            cursor_y: 1.0,
            cursor_z: 0.5,
            inside_block: false,
            world_border_hit: false,
            sequence: 12,
        };
        let out = decide_place(Some(&world), eye, center, 2, &act, mc_world::STONE_BLOCK_ID).unwrap();
        assert_eq!(out.sequence, 12);
        assert_eq!(
            out.changes,
            vec![BlockChange { x, y, z, old_id: 0, new_id: mc_world::STONE_BLOCK_ID }]
        );
        assert_eq!(world.get(x, y, z), mc_world::STONE_BLOCK_ID);
        // 同一位置再放：目标已被占据 → 回滚重发石头，不新增条目。
        let before = world.override_count();
        let again =
            decide_place(Some(&world), eye, center, 2, &act, mc_world::STONE_BLOCK_ID).unwrap();
        assert_eq!(again.changes[0].old_id, mc_world::STONE_BLOCK_ID);
        assert_eq!(again.changes[0].new_id, mc_world::STONE_BLOCK_ID);
        assert_eq!(world.override_count(), before);
    }

    #[test]
    fn place_rejects_air_click_bad_face_and_out_of_reach() {
        let (world, feet, center) = dig_fixture();
        let (x, y, z) = grass_top();
        let eye = eye_of(feet);
        let base = |face| packets::UseItemOn {
            hand: 0,
            x,
            y,
            z,
            face,
            cursor_x: 0.5,
            cursor_y: 0.5,
            cursor_z: 0.5,
            inside_block: false,
            world_border_hit: false,
            sequence: 20,
        };
        // 点空气放：回滚（目标现状重发）。先把被点方块挖空。
        world.set(x, y, z, 0);
        let against_air = decide_place(
            Some(&world),
            eye,
            center,
            2,
            &packets::UseItemOn { y: y + 5, sequence: 21, ..base(1) },
            mc_world::STONE_BLOCK_ID,
        )
        .unwrap();
        assert_eq!(against_air.changes[0].old_id, against_air.changes[0].new_id);
        let _ = against_air;
        // 非法 face：只 ack。
        let bad_face =
            decide_place(Some(&world), eye, center, 2, &base(9), mc_world::STONE_BLOCK_ID).unwrap();
        assert!(bad_face.changes.is_empty());
        // 超距眼睛 100 格：回滚。
        let far_eye = (eye.0 + 100.0, eye.1, eye.2);
        let far = decide_place(Some(&world), far_eye, center, 2, &base(1), mc_world::STONE_BLOCK_ID)
            .unwrap();
        assert_eq!(far.changes[0].old_id, far.changes[0].new_id);
        // 无世界：忽略。
        assert!(decide_place(None, eye, center, 2, &base(1), mc_world::STONE_BLOCK_ID).is_none());
    }

    #[test]
    fn plant_seeds_on_grass_top_grows_stage_zero() {
        let (world, feet, center) = dig_fixture();
        let (x, y, z) = grass_top();
        let eye = eye_of(feet);
        // 点草方块顶面：上方空气落 0 阶段小麦。
        let act = packets::UseItemOn {
            hand: 0,
            x,
            y,
            z,
            face: 1,
            cursor_x: 0.5,
            cursor_y: 1.0,
            cursor_z: 0.5,
            inside_block: false,
            world_border_hit: false,
            sequence: 31,
        };
        let out = decide_plant(Some(&world), eye, center, 2, &act, mc_world::WHEAT_CROP_BASE_ID).unwrap();
        assert_eq!(out.sequence, 31);
        assert_eq!(
            out.changes,
            vec![BlockChange { x, y: y + 1, z, old_id: 0, new_id: mc_world::WHEAT_CROP_BASE_ID }]
        );
        assert!(out.drops.is_empty());
        assert_eq!(world.get(x, y + 1, z), mc_world::WHEAT_CROP_BASE_ID);
        // 小麦是非地形弱方块：terrain 高度不变，motion 顶随之 +1（与水/树叶同口径）。
        let col = (z.rem_euclid(16) * 16 + x.rem_euclid(16)) as usize;
        let gen = world.generate_chunk(mc_world::chunk_of_block(x, z));
        assert_eq!(gen.heights[col], y, "wheat must not move the terrain height");
        assert_eq!(gen.motion_heights[col], y + 2 - mc_world::MIN_Y, "motion follows the wheat top");
    }

    #[test]
    fn plant_sapling_on_grass_top_lands_oak_sapling() {
        let (world, feet, center) = dig_fixture();
        let (x, y, z) = grass_top();
        let eye = eye_of(feet);
        // 树苗复用种植路径：点草方块顶面，上方空气落树苗方块（30）。
        let act = packets::UseItemOn {
            hand: 0,
            x,
            y,
            z,
            face: 1,
            cursor_x: 0.5,
            cursor_y: 1.0,
            cursor_z: 0.5,
            inside_block: false,
            world_border_hit: false,
            sequence: 32,
        };
        let out =
            decide_plant(Some(&world), eye, center, 2, &act, mc_world::OAK_SAPLING_BLOCK_ID).unwrap();
        assert_eq!(out.sequence, 32);
        assert_eq!(
            out.changes,
            vec![BlockChange { x, y: y + 1, z, old_id: 0, new_id: mc_world::OAK_SAPLING_BLOCK_ID }]
        );
        assert_eq!(world.get(x, y + 1, z), mc_world::OAK_SAPLING_BLOCK_ID);
        // 挖掉种下的树苗：原样返还树苗物品（可再种，不断链）。
        let drops =
            mc_world::drops_for_block(mc_world::OAK_SAPLING_BLOCK_ID, x, y + 1, z, world.seed());
        assert_eq!(
            drops,
            vec![mc_world::Drop { item_id: mc_world::drops::ITEM_OAK_SAPLING, count: 1 }]
        );
    }

    #[test]
    fn plant_rejects_non_top_face_non_soil_occupied_and_bad_range() {
        let (world, feet, center) = dig_fixture();
        let (x, y, z) = grass_top();
        let eye = eye_of(feet);
        let base = |face| packets::UseItemOn {
            hand: 0,
            x,
            y,
            z,
            face,
            cursor_x: 0.5,
            cursor_y: 0.5,
            cursor_z: 0.5,
            inside_block: false,
            world_border_hit: false,
            sequence: 40,
        };
        // 侧面/底面：只 ack，不落子。
        for face in [0, 2, 3, 4, 5, 9] {
            let out = decide_plant(Some(&world), eye, center, 2, &base(face), mc_world::WHEAT_CROP_BASE_ID).unwrap();
            assert!(out.changes.is_empty(), "face={face} must only ack");
            assert_eq!(world.get(x, y + 1, z), mc_world::AIR_BLOCK_ID);
        }
        // 被点是石头：回滚目标现状。
        world.set(x, y, z, mc_world::STONE_BLOCK_ID);
        let out = decide_plant(Some(&world), eye, center, 2, &base(1), mc_world::WHEAT_CROP_BASE_ID).unwrap();
        assert_eq!(out.changes[0].old_id, out.changes[0].new_id);
        assert_eq!(world.get(x, y + 1, z), mc_world::AIR_BLOCK_ID);
        world.set(x, y, z, mc_world::GRASS_BLOCK_ID);
        // 目标被占：回滚重发。
        world.set(x, y + 1, z, mc_world::STONE_BLOCK_ID);
        let before = world.override_count();
        let out = decide_plant(Some(&world), eye, center, 2, &base(1), mc_world::WHEAT_CROP_BASE_ID).unwrap();
        assert_eq!(out.changes[0].new_id, mc_world::STONE_BLOCK_ID);
        assert_eq!(world.override_count(), before);
        world.set(x, y + 1, z, mc_world::AIR_BLOCK_ID);
        // 泥土同样可种。
        world.set(x, y, z, mc_world::DIRT_BLOCK_ID);
        let out = decide_plant(Some(&world), eye, center, 2, &base(1), mc_world::WHEAT_CROP_BASE_ID).unwrap();
        assert_eq!(out.changes[0].new_id, mc_world::WHEAT_CROP_BASE_ID);
        // 超距/出视距/无世界。
        let far_eye = (eye.0 + 100.0, eye.1, eye.2);
        let out = decide_plant(Some(&world), far_eye, center, 2, &base(1), mc_world::WHEAT_CROP_BASE_ID).unwrap();
        assert_eq!(out.changes[0].old_id, out.changes[0].new_id);
        assert!(
            decide_plant(None, eye, center, 2, &base(1), mc_world::WHEAT_CROP_BASE_ID).is_none(),
            "missing world must be ignored"
        );
    }

    #[test]
    fn p33_plant_new_crops_reuses_wheat_soil_top_path() {
        use mc_world::crops::{BEETROOT, CARROT, POTATO};
        let (world, feet, center) = dig_fixture();
        let (x, y, z) = grass_top();
        let eye = eye_of(feet);
        for crop in [&CARROT, &POTATO, &BEETROOT] {
            world.set(x, y + 1, z, mc_world::AIR_BLOCK_ID);
            let act = packets::UseItemOn {
                hand: 0,
                x,
                y,
                z,
                face: 1,
                cursor_x: 0.5,
                cursor_y: 1.0,
                cursor_z: 0.5,
                inside_block: false,
                world_border_hit: false,
                sequence: 70,
            };
            let out = decide_plant(Some(&world), eye, center, 2, &act, crop.base_id).unwrap();
            assert_eq!(
                out.changes,
                vec![BlockChange { x, y: y + 1, z, old_id: 0, new_id: crop.base_id }],
                "{} must plant through the same top-face path as wheat",
                crop.name
            );
            assert_eq!(world.get(x, y + 1, z), crop.base_id);
        }
        // 非顶面/非土壤拒绝口径与小麦完全相同。
        let side = packets::UseItemOn {
            hand: 0,
            x,
            y,
            z,
            face: 0,
            cursor_x: 0.5,
            cursor_y: 0.5,
            cursor_z: 0.5,
            inside_block: false,
            world_border_hit: false,
            sequence: 71,
        };
        world.set(x, y + 1, z, mc_world::AIR_BLOCK_ID);
        assert!(decide_plant(Some(&world), eye, center, 2, &side, CARROT.base_id)
            .unwrap()
            .changes
            .is_empty());
    }

    #[test]
    fn p33_bonemeal_advances_new_crops_and_clamps_to_own_max_age() {
        use mc_world::crops::{crop_stage_id, BEETROOT, CARROT};
        let (world, feet, center) = dig_fixture();
        let (x, y, z) = grass_top();
        let eye = eye_of(feet);
        let act = packets::UseItemOn {
            hand: 0,
            x,
            y: y + 1,
            z,
            face: 1,
            cursor_x: 0.5,
            cursor_y: 0.5,
            cursor_z: 0.5,
            inside_block: false,
            world_border_hit: false,
            sequence: 72,
        };
        // 胡萝卜 age=5：按与小麦相同的 1~2 推进。
        world.set(x, y + 1, z, crop_stage_id(&CARROT, 5));
        let want = (5 + mc_world::drops::bonemeal_advance(world.seed(), x, y + 1, z)).min(7);
        match decide_bonemeal(Some(&world), eye, center, 2, &act).unwrap() {
            BonemealAction::Wheat(out) => {
                assert_eq!(out.changes[0].old_id, crop_stage_id(&CARROT, 5));
                assert_eq!(out.changes[0].new_id, crop_stage_id(&CARROT, want));
            }
            other => panic!("unripe carrot must advance, got {other:?}"),
        }
        // 甜菜 age=2：钳制到自己 max_age=3（不是小麦的 7）。
        world.set(x, y + 1, z, crop_stage_id(&BEETROOT, 2));
        match decide_bonemeal(Some(&world), eye, center, 2, &act).unwrap() {
            BonemealAction::Wheat(out) => {
                assert_eq!(out.changes[0].new_id, crop_stage_id(&BEETROOT, 3));
            }
            other => panic!("beetroot must clamp at 3, got {other:?}"),
        }
        // 已熟甜菜：Noop，不扣骨粉。
        world.set(x, y + 1, z, crop_stage_id(&BEETROOT, 3));
        match decide_bonemeal(Some(&world), eye, center, 2, &act).unwrap() {
            BonemealAction::Noop { resend, .. } => {
                assert_eq!(resend.new_id, crop_stage_id(&BEETROOT, 3));
            }
            other => panic!("mature beetroot must noop, got {other:?}"),
        }
    }

    #[test]
    fn p27_till_grass_and_dirt_become_farmland() {
        let (world, feet, center) = dig_fixture();
        let (x, y, z) = grass_top();
        let eye = eye_of(feet);
        let act = packets::UseItemOn {
            hand: 0,
            x,
            y,
            z,
            face: 1,
            cursor_x: 0.5,
            cursor_y: 1.0,
            cursor_z: 0.5,
            inside_block: false,
            world_border_hit: false,
            sequence: 51,
        };
        // 草方块顶面耕一下：被点格本身变耕地（6875），上方不落子。
        let out = decide_till(Some(&world), eye, center, 2, &act).unwrap();
        assert_eq!(out.sequence, 51);
        assert_eq!(
            out.changes,
            vec![BlockChange { x, y, z, old_id: mc_world::GRASS_BLOCK_ID, new_id: 6875 }]
        );
        assert_eq!(world.get(x, y, z), mc_world::FARMLAND_BLOCK_ID);
        assert_eq!(world.get(x, y + 1, z), mc_world::AIR_BLOCK_ID, "till plants nothing above");
        // 泥土同样可耕。
        world.set(x, y, z, mc_world::DIRT_BLOCK_ID);
        let out = decide_till(Some(&world), eye, center, 2, &act).unwrap();
        assert_eq!(out.changes[0].new_id, mc_world::FARMLAND_BLOCK_ID);
        // 已耕再耕：回滚重发（old==new），不新增条目。
        let before = world.override_count();
        let out = decide_till(Some(&world), eye, center, 2, &act).unwrap();
        assert_eq!(out.changes[0].old_id, out.changes[0].new_id);
        assert_eq!(out.changes[0].new_id, mc_world::FARMLAND_BLOCK_ID);
        assert_eq!(world.override_count(), before);
        // 耕地上方有小麦也不拦（耕后自动加速）。
        world.set(x, y + 1, z, mc_world::WHEAT_CROP_BASE_ID);
        world.set(x, y, z, mc_world::GRASS_BLOCK_ID);
        let out = decide_till(Some(&world), eye, center, 2, &act).unwrap();
        assert_eq!(out.changes[0].new_id, mc_world::FARMLAND_BLOCK_ID);
        assert_eq!(world.get(x, y + 1, z), mc_world::WHEAT_CROP_BASE_ID, "crop above survives");
    }

    #[test]
    fn p27_till_rejects_non_soil_bad_face_and_bad_range() {
        let (world, feet, center) = dig_fixture();
        let (x, y, z) = grass_top();
        let eye = eye_of(feet);
        let base = |face| packets::UseItemOn {
            hand: 0,
            x,
            y,
            z,
            face,
            cursor_x: 0.5,
            cursor_y: 0.5,
            cursor_z: 0.5,
            inside_block: false,
            world_border_hit: false,
            sequence: 52,
        };
        // 侧面/底面：只 ack，不耕。
        for face in [0, 2, 3, 4, 5, 9] {
            let out = decide_till(Some(&world), eye, center, 2, &base(face)).unwrap();
            assert!(out.changes.is_empty(), "face={face} must only ack");
            assert_eq!(world.get(x, y, z), mc_world::GRASS_BLOCK_ID);
        }
        // 石头：回滚重发被点现状。
        world.set(x, y, z, mc_world::STONE_BLOCK_ID);
        let out = decide_till(Some(&world), eye, center, 2, &base(1)).unwrap();
        assert_eq!(out.changes[0].old_id, out.changes[0].new_id);
        assert_eq!(out.changes[0].new_id, mc_world::STONE_BLOCK_ID);
        world.set(x, y, z, mc_world::GRASS_BLOCK_ID);
        // 超距/出视距/无世界。
        let far_eye = (eye.0 + 100.0, eye.1, eye.2);
        let out = decide_till(Some(&world), far_eye, center, 2, &base(1)).unwrap();
        assert_eq!(out.changes[0].old_id, out.changes[0].new_id);
        assert_eq!(world.get(x, y, z), mc_world::GRASS_BLOCK_ID);
        assert!(decide_till(None, eye, center, 2, &base(1)).is_none());
    }

    #[test]
    fn p27_bonemeal_wheat_advances_one_or_two_and_mature_noops() {
        let (world, feet, center) = dig_fixture();
        let (x, y, z) = grass_top();
        let eye = eye_of(feet);
        let act = packets::UseItemOn {
            hand: 0,
            x,
            y: y + 1,
            z,
            face: 1,
            cursor_x: 0.5,
            cursor_y: 0.5,
            cursor_z: 0.5,
            inside_block: false,
            world_border_hit: false,
            sequence: 53,
        };
        // 未熟小麦：推进 bonemeal_advance（1~2），世界内落子。
        world.set(x, y + 1, z, mc_world::wheat_stage_id(3));
        let want = 3 + mc_world::drops::bonemeal_advance(world.seed(), x, y + 1, z);
        let want = want.min(mc_world::WHEAT_MAX_AGE);
        match decide_bonemeal(Some(&world), eye, center, 2, &act).unwrap() {
            BonemealAction::Wheat(out) => {
                assert_eq!(out.sequence, 53);
                assert_eq!(out.changes.len(), 1);
                assert_eq!(out.changes[0].old_id, mc_world::wheat_stage_id(3));
                assert_eq!(out.changes[0].new_id, mc_world::wheat_stage_id(want));
            }
            other => panic!("unripe wheat must advance, got {other:?}"),
        }
        assert_eq!(world.get(x, y + 1, z), mc_world::wheat_stage_id(want));
        // 近成熟钳制到 7，不溢出。
        world.set(x, y + 1, z, mc_world::wheat_stage_id(6));
        match decide_bonemeal(Some(&world), eye, center, 2, &act).unwrap() {
            BonemealAction::Wheat(out) => {
                assert_eq!(out.changes[0].new_id, mc_world::wheat_stage_id(7));
            }
            _ => panic!("age 6 must still advance (clamped to 7)"),
        }
        // 已熟：Noop（调用方不扣骨粉）。
        world.set(x, y + 1, z, mc_world::wheat_stage_id(7));
        match decide_bonemeal(Some(&world), eye, center, 2, &act).unwrap() {
            BonemealAction::Noop { sequence, resend } => {
                assert_eq!(sequence, 53);
                assert_eq!(resend.old_id, resend.new_id);
                assert_eq!(resend.new_id, mc_world::wheat_stage_id(7));
            }
            _ => panic!("mature wheat must noop"),
        }
        // 点泥土：Noop。
        let soil = packets::UseItemOn { y, ..act };
        match decide_bonemeal(Some(&world), eye, center, 2, &soil).unwrap() {
            BonemealAction::Noop { resend, .. } => {
                assert_eq!(resend.new_id, mc_world::GRASS_BLOCK_ID);
            }
            _ => panic!("soil must noop"),
        }
        // 超距 → None（调用方只 ack）。
        let far_eye = (eye.0 + 100.0, eye.1, eye.2);
        assert!(decide_bonemeal(Some(&world), far_eye, center, 2, &act).is_none());
        assert!(decide_bonemeal(None, eye, center, 2, &act).is_none());
    }

    #[test]
    fn p27_bonemeal_sapling_requests_tree_growth() {
        let (world, feet, center) = dig_fixture();
        let (x, y, z) = grass_top();
        let eye = eye_of(feet);
        world.set(x, y + 1, z, mc_world::OAK_SAPLING_BLOCK_ID);
        let act = packets::UseItemOn {
            hand: 0,
            x,
            y: y + 1,
            z,
            face: 0,
            cursor_x: 0.5,
            cursor_y: 0.0,
            cursor_z: 0.5,
            inside_block: false,
            world_border_hit: false,
            sequence: 54,
        };
        // 任意 face 点树苗都请求长树（土壤检查在生长函数里做）。
        match decide_bonemeal(Some(&world), eye, center, 2, &act).unwrap() {
            BonemealAction::GrowTree { x: gx, y: gy, z: gz, sequence } => {
                assert_eq!((gx, gy, gz), (x, y + 1, z));
                assert_eq!(sequence, 54);
            }
            _ => panic!("sapling must request tree growth"),
        }
        // 树苗格本身不动（生长函数落多格，判定只做路由）。
        assert_eq!(world.get(x, y + 1, z), mc_world::OAK_SAPLING_BLOCK_ID);
    }
}
