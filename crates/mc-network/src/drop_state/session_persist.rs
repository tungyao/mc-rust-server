//! P70 会话断线保留 + 营火多人共享。
//!
//! - stone（窗2）/furnace（窗3/4/5）/smithing（窗8）/brewing（窗7）/enchant（窗13，
//!   P113）：断线前把会话内物品写 redb `block_entities`，重进恢复（复用 P54 A8
//!   `craft9` 的落盘口径：同表不同键前缀，见 `mc_world::store` 的 `*_session_key`）。
//!   键 = `<kind>|<稳定UUID>|<x>,<y>,<z>`（玩家稳定身份 + 窗口/方块位置，
//!   避免串料）；legacy（`store=None`）模式仍是纯内存 MVP（与 craft9 一致）。
//!   附魔与它们不同的是输入槽带通用组件，故快照值里额外走
//!   `inventory_components::encode_components_block` 保组件（同 P100 存档块）。
//! - 营火：同一方块位置的 4 格改为全服唯一（`campfire` 表项按方块 pos 键，
//!   无 owner）。`campfire` 内存表从 `conn_id → 会话` 改为 `pos → 共享格`，
//!   另有 `campfire_watch: conn_id → pos` 记录谁在看哪堆火；取食在同一把锁内
//!   原子完成（两人同时空手取同一格只有一个成功，另一个拿到 `Empty` 刷新）。
//!
//! 锁序沿用 P68/P69：会话锁 → inventory → hub 克隆；redb IO 永远在放掉全部
//! 内存锁之后做（P38 锁纪律）。ticker 只推进内存态，完成/变更时直写 redb。

use super::{
    AnvilSession, BrewSession, CampfireSession, ChestSession, ChestWatch, Craft9Session, DragState,
    DropState, EnchantSession, FurnaceSession, SmithSession, StoneSession,
};
use mc_world::store::{self as S, CraftSnapshot, craft_container_key};
use tracing::{debug, warn};

// ---------------------------------------------------------------------------
// 二进制小 codec（big-endian；首字节版本 + u64 last_saved，之后按 kind 排槽）
// ---------------------------------------------------------------------------

const VER: u8 = 1;

fn w_u8(out: &mut Vec<u8>, v: u8) {
    out.push(v);
}

fn w_i32(out: &mut Vec<u8>, v: i32) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn w_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn w_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn w_f32(out: &mut Vec<u8>, v: f32) {
    out.extend_from_slice(&v.to_bits().to_be_bytes());
}

/// 槽位：flag(0 空 / 1 有) + id + count。
fn w_slot(out: &mut Vec<u8>, s: Option<(i32, i32)>) {
    match s {
        Some((id, count)) => {
            out.push(1);
            w_i32(out, id);
            w_i32(out, count);
        }
        None => out.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0]),
    }
}

struct Reader<'a> {
    b: &'a [u8],
    off: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.off.checked_add(n)?;
        let s = self.b.get(self.off..end)?;
        self.off = end;
        Some(s)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|s| s[0])
    }

    fn i32(&mut self) -> Option<i32> {
        self.take(4).map(|s| i32::from_be_bytes(s.try_into().unwrap()))
    }

    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|s| u32::from_be_bytes(s.try_into().unwrap()))
    }

    fn u64(&mut self) -> Option<u64> {
        self.take(8).map(|s| u64::from_be_bytes(s.try_into().unwrap()))
    }

    fn f32(&mut self) -> Option<f32> {
        self.take(4).map(|s| f32::from_bits(u32::from_be_bytes(s.try_into().unwrap())))
    }

    fn slot(&mut self) -> Option<Option<(i32, i32)>> {
        let flag = self.u8()?;
        let id = self.i32()?;
        let count = self.i32()?;
        if flag == 1 {
            // 基础卫生：非法 id/数量直接视为损坏（调用方整条跳过）。
            if count <= 0 || count > 64 {
                return None;
            }
            Some(Some((id, count)))
        } else {
            Some(None)
        }
    }
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn furnace_kind_code(k: mc_world::furnace::FurnaceKind) -> u8 {
    use mc_world::furnace::FurnaceKind as K;
    match k {
        K::Furnace => 0,
        K::Blast => 1,
        K::Smoker => 2,
    }
}

fn furnace_kind_of(code: u8) -> Option<mc_world::furnace::FurnaceKind> {
    use mc_world::furnace::FurnaceKind as K;
    match code {
        0 => Some(K::Furnace),
        1 => Some(K::Blast),
        2 => Some(K::Smoker),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// 各会话快照的值编码（版本 + last_saved + 槽/进度；last_data 不同步）
// ---------------------------------------------------------------------------

fn encode_stone(s: &StoneSession, last_saved: u64) -> Vec<u8> {
    let mut out = vec![VER];
    w_u64(&mut out, last_saved);
    w_i32(&mut out, s.x);
    w_i32(&mut out, s.y);
    w_i32(&mut out, s.z);
    w_u32(&mut out, s.selected as u32);
    w_slot(&mut out, s.input);
    out
}

fn decode_stone(b: &[u8]) -> Option<StoneSession> {
    let mut r = Reader { b, off: 0 };
    if r.u8()? != VER {
        return None;
    }
    let _saved = r.u64()?;
    let (x, y, z) = (r.i32()?, r.i32()?, r.i32()?);
    let selected = r.u32()? as usize;
    let input = r.slot()?;
    Some(StoneSession { x, y, z, input, selected })
}

fn encode_furnace(s: &FurnaceSession, last_saved: u64) -> Vec<u8> {
    let mut out = vec![VER];
    w_u64(&mut out, last_saved);
    w_i32(&mut out, s.x);
    w_i32(&mut out, s.y);
    w_i32(&mut out, s.z);
    w_u8(&mut out, furnace_kind_code(s.kind));
    w_slot(&mut out, s.input);
    w_slot(&mut out, s.fuel);
    w_slot(&mut out, s.result);
    w_i32(&mut out, s.progress);
    w_i32(&mut out, s.total);
    w_i32(&mut out, s.lit_left);
    w_i32(&mut out, s.lit_total);
    w_f32(&mut out, s.xp_due);
    out
}

fn decode_furnace(b: &[u8]) -> Option<FurnaceSession> {
    let mut r = Reader { b, off: 0 };
    if r.u8()? != VER {
        return None;
    }
    let _saved = r.u64()?;
    let (x, y, z) = (r.i32()?, r.i32()?, r.i32()?);
    let kind = furnace_kind_of(r.u8()?)?;
    let (input, fuel, result) = (r.slot()?, r.slot()?, r.slot()?);
    let (progress, total, lit_left, lit_total) = (r.i32()?, r.i32()?, r.i32()?, r.i32()?);
    let xp_due = r.f32()?;
    if !(0.0..1e9).contains(&xp_due) {
        return None;
    }
    let s = FurnaceSession {
        x,
        y,
        z,
        kind,
        input,
        fuel,
        result,
        progress: progress.max(0),
        total: total.max(1),
        lit_left: lit_left.max(0),
        lit_total: lit_total.max(0),
        xp_due,
        last_data: [lit_left.max(0), lit_total.max(0), progress.max(0), total.max(1)],
    };
    Some(s)
}

fn encode_smith(s: &SmithSession, last_saved: u64) -> Vec<u8> {
    let mut out = vec![VER];
    w_u64(&mut out, last_saved);
    w_i32(&mut out, s.x);
    w_i32(&mut out, s.y);
    w_i32(&mut out, s.z);
    w_slot(&mut out, s.template);
    w_slot(&mut out, s.base);
    w_slot(&mut out, s.addition);
    out
}

fn decode_smith(b: &[u8]) -> Option<SmithSession> {
    let mut r = Reader { b, off: 0 };
    if r.u8()? != VER {
        return None;
    }
    let _saved = r.u64()?;
    let (x, y, z) = (r.i32()?, r.i32()?, r.i32()?);
    let (template, base, addition) = (r.slot()?, r.slot()?, r.slot()?);
    Some(SmithSession { x, y, z, template, base, addition })
}

fn encode_brew(s: &BrewSession, last_saved: u64) -> Vec<u8> {
    let mut out = vec![VER];
    w_u64(&mut out, last_saved);
    w_i32(&mut out, s.x);
    w_i32(&mut out, s.y);
    w_i32(&mut out, s.z);
    for b in s.bottles {
        match b {
            Some((id, count, pot)) => {
                out.push(1);
                w_i32(&mut out, id);
                w_i32(&mut out, count);
                w_u32(&mut out, pot as u32);
            }
            None => out.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        }
    }
    w_slot(&mut out, s.reagent);
    w_slot(&mut out, s.fuel);
    w_i32(&mut out, s.remaining);
    w_i32(&mut out, s.total);
    w_i32(&mut out, s.fuel_uses);
    w_i32(&mut out, s.fuel_total);
    out
}

fn decode_brew(b: &[u8]) -> Option<BrewSession> {
    let mut r = Reader { b, off: 0 };
    if r.u8()? != VER {
        return None;
    }
    let _saved = r.u64()?;
    let (x, y, z) = (r.i32()?, r.i32()?, r.i32()?);
    let mut bottles = [None; 3];
    for slot in bottles.iter_mut() {
        let flag = r.u8()?;
        let id = r.i32()?;
        let count = r.i32()?;
        let pot = r.u32()? as usize;
        if flag == 1 {
            if count <= 0 || count > 64 {
                return None;
            }
            // 类型下标越界（jar 更新导致表变长/变短）回退 water，不整条丢弃。
            let pot = if pot < mc_world::brewing::POTIONS.len() {
                pot
            } else {
                mc_world::brewing::default_potion()
            };
            // 瓶槽上限 1；旧档（MVP 可堆叠）读到多瓶时钳为 1，不断会话。
            *slot = Some((id, count.min(mc_world::brewing::BOTTLE_SLOT_MAX), pot));
        }
    }
    let (reagent, fuel) = (r.slot()?, r.slot()?);
    let (remaining, total, fuel_uses, fuel_total) = (r.i32()?, r.i32()?, r.i32()?, r.i32()?);
    let s = BrewSession {
        x,
        y,
        z,
        bottles,
        reagent,
        fuel,
        // 光标 sidecar 不落盘（光标断线即收回背包）：恢复后无残留。
        cursor_potion: None,
        remaining: remaining.max(0),
        total: total.max(1),
        fuel_uses: fuel_uses.max(0),
        fuel_total: fuel_total.max(0),
        last_data: [
            remaining.max(0),
            fuel_uses.max(0),
            total.max(1),
            fuel_total.max(0),
        ],
    };
    Some(s)
}

fn encode_campfire(s: &CampfireSession, last_saved: u64) -> Vec<u8> {
    let mut out = vec![VER];
    w_u64(&mut out, last_saved);
    w_i32(&mut out, s.x);
    w_i32(&mut out, s.y);
    w_i32(&mut out, s.z);
    for slot in s.slots {
        match slot {
            Some((id, count, prog)) => {
                out.push(1);
                w_i32(&mut out, id);
                w_i32(&mut out, count);
                w_i32(&mut out, prog);
            }
            None => out.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        }
    }
    w_f32(&mut out, s.xp_due);
    out
}

fn decode_campfire(b: &[u8]) -> Option<CampfireSession> {
    let mut r = Reader { b, off: 0 };
    if r.u8()? != VER {
        return None;
    }
    let _saved = r.u64()?;
    let (x, y, z) = (r.i32()?, r.i32()?, r.i32()?);
    let mut slots = [None; 4];
    for slot in slots.iter_mut() {
        let flag = r.u8()?;
        let id = r.i32()?;
        let count = r.i32()?;
        let prog = r.i32()?;
        if flag == 1 {
            if count <= 0 || count > 64 {
                return None;
            }
            *slot = Some((id, count, prog));
        }
    }
    let xp_due = r.f32()?;
    if !(0.0..1e9).contains(&xp_due) {
        return None;
    }
    Some(CampfireSession { x, y, z, slots, xp_due })
}

/// P96：箱格快照 = 版本 + last_saved + pos + 27 槽（每槽仅 id/count，组分不在本任务范围）。
fn encode_chest(s: &ChestSession, last_saved: u64) -> Vec<u8> {
    let mut out = vec![VER];
    w_u64(&mut out, last_saved);
    w_i32(&mut out, s.x);
    w_i32(&mut out, s.y);
    w_i32(&mut out, s.z);
    for slot in s.slots {
        w_slot(&mut out, slot);
    }
    out
}

fn decode_chest(b: &[u8]) -> Option<ChestSession> {
    let mut r = Reader { b, off: 0 };
    if r.u8()? != VER {
        return None;
    }
    let _saved = r.u64()?;
    let (x, y, z) = (r.i32()?, r.i32()?, r.i32()?);
    let mut slots = [None; 27];
    for slot in slots.iter_mut() {
        *slot = r.slot()?;
    }
    Some(ChestSession { x, y, z, slots })
}

/// P113：附魔台快照 = 版本 + last_saved + pos + 输入栈（id/count/potion +
/// 通用组件块，与 players 存档同一 `encode_components_block` 口径）+
/// 青金石槽 + power + 选行码（0=未选，1..=3 => slot 0..=2）。结果槽是
/// 服务端按 (种子,输入,经验,青金石,power,选行) 纯函数重算的，不落盘。
fn encode_enchant(s: &EnchantSession, last_saved: u64) -> Vec<u8> {
    let mut out = vec![VER];
    w_u64(&mut out, last_saved);
    w_i32(&mut out, s.x);
    w_i32(&mut out, s.y);
    w_i32(&mut out, s.z);
    match &s.input {
        Some(st) => {
            out.push(1);
            w_i32(&mut out, st.item_id);
            w_i32(&mut out, st.count);
            match st.potion {
                Some(p) => {
                    out.push(1);
                    w_u32(&mut out, p);
                }
                None => out.extend_from_slice(&[0, 0, 0, 0, 0]),
            }
            mc_world::inventory_components::encode_components_block(
                &mut out,
                &st.components,
                &st.removed,
            );
        }
        None => out.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0]),
    }
    w_slot(&mut out, s.lapis);
    w_i32(&mut out, s.power.clamp(0, mc_world::enchanting::MAX_BOOKSHELF_POWER));
    w_u8(
        &mut out,
        s.selected
            .map(|slot| slot.min(mc_world::enchanting::CANDIDATE_SLOTS - 1) as u8 + 1)
            .unwrap_or(0),
    );
    out
}

fn decode_enchant(b: &[u8]) -> Option<EnchantSession> {
    let mut r = Reader { b, off: 0 };
    if r.u8()? != VER {
        return None;
    }
    let _saved = r.u64()?;
    let (x, y, z) = (r.i32()?, r.i32()?, r.i32()?);
    let input_flag = r.u8()?;
    let input = if input_flag == 1 {
        let item_id = r.i32()?;
        let count = r.i32()?;
        if count <= 0 || count > 64 {
            return None;
        }
        let potion_flag = r.u8()?;
        let potion = if potion_flag == 1 {
            Some(r.u32()?)
        } else {
            let _ = r.u32()?;
            None
        };
        let mut off = r.off;
        let (components, removed) =
            mc_world::inventory_components::decode_components_block(b, &mut off).ok()?;
        r.off = off;
        Some(mc_world::inventory_components::StackWithComponents {
            item_id,
            count,
            potion,
            components,
            removed,
        })
    } else {
        // 空输入占位共 9 字节（flag 已读，余下 8 字节 = 两 i32 宽，与
        // encode 的 `[0; 9]` 占位对齐；Some 分支的 potion 两段不出现在此）。
        let _ = r.i32()?;
        let _ = r.i32()?;
        None
    };
    let lapis = r.slot()?;
    let power = r.i32()?.clamp(0, mc_world::enchanting::MAX_BOOKSHELF_POWER);
    let sel_code = r.u8()?;
    if sel_code > 3 {
        return None;
    }
    let selected = if sel_code == 0 {
        None
    } else {
        Some((sel_code - 1) as usize)
    };
    // last_data 不落盘：恢复后为 None，开窗全量重发（P118）。
    Some(EnchantSession { x, y, z, input, lapis, power, selected, last_data: None })
}

/// P127 附魔同口径的组件栈槽编码（flag + id + count + potion + 组件块；
/// 空槽 9 字节占位，与 `encode_enchant` 输入槽字节形一致）。
fn w_comp_stack(out: &mut Vec<u8>, s: &Option<mc_world::inventory_components::StackWithComponents>) {
    match s {
        Some(st) => {
            out.push(1);
            w_i32(out, st.item_id);
            w_i32(out, st.count);
            match st.potion {
                Some(p) => {
                    out.push(1);
                    w_u32(out, p);
                }
                None => out.extend_from_slice(&[0, 0, 0, 0, 0]),
            }
            mc_world::inventory_components::encode_components_block(
                out,
                &st.components,
                &st.removed,
            );
        }
        None => out.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0]),
    }
}

fn r_comp_stack(
    r: &mut Reader,
    b: &[u8],
) -> Option<Option<mc_world::inventory_components::StackWithComponents>> {
    let flag = r.u8()?;
    if flag == 1 {
        let item_id = r.i32()?;
        let count = r.i32()?;
        if count <= 0 || count > 64 {
            return None;
        }
        let potion_flag = r.u8()?;
        let potion = if potion_flag == 1 {
            Some(r.u32()?)
        } else {
            let _ = r.u32()?;
            None
        };
        let mut off = r.off;
        let (components, removed) =
            mc_world::inventory_components::decode_components_block(b, &mut off).ok()?;
        r.off = off;
        Some(Some(mc_world::inventory_components::StackWithComponents {
            item_id,
            count,
            potion,
            components,
            removed,
        }))
    } else {
        let _ = r.i32()?;
        let _ = r.i32()?;
        Some(None)
    }
}

/// P127：铁砧快照 = 版本 + last_saved + pos + 输入栈 + 附加栈（两栈皆
/// 组件块口径同附魔）。结果槽是 `(输入,附加,玩家等级)` 纯函数重算，
/// 不落盘（断线重开右键即得同一预览）。
fn encode_anvil(s: &AnvilSession, last_saved: u64) -> Vec<u8> {
    let mut out = vec![VER];
    w_u64(&mut out, last_saved);
    w_i32(&mut out, s.x);
    w_i32(&mut out, s.y);
    w_i32(&mut out, s.z);
    w_comp_stack(&mut out, &s.input);
    w_comp_stack(&mut out, &s.additional);
    out
}

fn decode_anvil(b: &[u8]) -> Option<AnvilSession> {
    let mut r = Reader { b, off: 0 };
    if r.u8()? != VER {
        return None;
    }
    let _saved = r.u64()?;
    let (x, y, z) = (r.i32()?, r.i32()?, r.i32()?);
    let input = r_comp_stack(&mut r, b)?;
    let additional = r_comp_stack(&mut r, b)?;
    Some(AnvilSession { x, y, z, input, additional })
}

// ---------------------------------------------------------------------------
// DropState 方法：落盘 / 恢复 / 营火共享
// ---------------------------------------------------------------------------

/// 快照值里的 last_saved（恢复时选最大；损坏返回 None 跳过）。
fn snapshot_saved(b: &[u8]) -> Option<u64> {
    let mut r = Reader { b, off: 0 };
    if r.u8()? != VER {
        return None;
    }
    r.u64()
}

impl DropState {
    /// 本连接的稳定身份（uuid 优先，旧入口退化成 tag）。
    pub(crate) fn session_owner(&self, conn_id: u64) -> Option<String> {
        if let Some(u) = self.player_uuids.lock().unwrap_or_else(|p| p.into_inner()).get(&conn_id) {
            return Some(u.clone());
        }
        self.player_tags.lock().unwrap_or_else(|p| p.into_inner()).get(&conn_id).cloned()
    }

    /// 从扫描结果里按 owner 选最新（last_saved 最大）的一条并解码。
    fn pick_latest<T>(rows: Vec<(String, Vec<u8>)>, owner: &str, decode: impl Fn(&[u8]) -> Option<T>) -> Option<T> {
        let mut best: Option<(u64, T)> = None;
        for (key, val) in rows {
            // 键形如 `<kind>|<owner>|x,y,z`；owner 段必须精确相等（UUID 无 `|`）。
            let mut parts = key.splitn(3, '|');
            let (_kind, o) = (parts.next()?, parts.next()?);
            if o != owner {
                continue;
            }
            let saved = snapshot_saved(&val).unwrap_or(0);
            if best.as_ref().map(|(s, _)| *s > saved).unwrap_or(false) {
                continue;
            }
            if let Some(v) = decode(&val) {
                best = Some((saved, v));
            }
        }
        best.map(|(_, v)| v)
    }

    fn store_or_skip(&self, what: &str) -> bool {
        if !self.craft_session_persist() {
            return false;
        }
        if self.store.is_none() {
            debug!("p70 {what}: legacy store, skip persist (memory only)");
            return false;
        }
        true
    }

    // --- stone ---

    /// 断线/换窗时落石机会话（空会话删快照，避免僵尸空恢复）。
    pub fn persist_stone_session(&self, conn_id: u64, owner: &str) {
        if !self.store_or_skip("stone") || owner.is_empty() {
            return;
        }
        let Some(session) = self.stone_session(conn_id) else { return };
        let Some(store) = &self.store else { return };
        let key = S::stone_session_key(owner, (session.x, session.y, session.z));
        if session.input.is_none() {
            if let Err(e) = store.delete_raw_block_entity(&key) {
                warn!("stone persist delete failed ({e})");
            }
            return;
        }
        let val = encode_stone(&session, now_unix());
        if let Err(e) = store.save_raw_block_entity(&key, &val) {
            warn!("stone persist failed ({e})");
        } else {
            // A批：换窗/断线落旧盘可追踪（旧坐标有物，回旧坐标重开即见，见 HANDOFF §5.60）。
            debug!("stone session saved conn={conn_id} owner={owner} pos=({},{},{})", session.x, session.y, session.z);
        }
    }

    // --- furnace ---

    /// 炉子会话是否值得落盘（有料/有产物/在烧/有经验）。
    fn furnace_live(s: &FurnaceSession) -> bool {
        s.input.is_some() || s.fuel.is_some() || s.result.is_some() || s.progress > 0 || s.xp_due > 0.0
    }

    pub fn persist_furnace_session(&self, conn_id: u64, owner: &str) {
        if !self.store_or_skip("furnace") || owner.is_empty() {
            return;
        }
        let Some(session) = self.furnace_session(conn_id) else { return };
        let Some(store) = &self.store else { return };
        let key = S::furnace_session_key(owner, (session.x, session.y, session.z));
        if !Self::furnace_live(&session) {
            if let Err(e) = store.delete_raw_block_entity(&key) {
                warn!("furnace persist delete failed ({e})");
            }
            return;
        }
        let val = encode_furnace(&session, now_unix());
        if let Err(e) = store.save_raw_block_entity(&key, &val) {
            warn!("furnace persist failed ({e})");
        } else {
            // A批：换窗/断线落旧盘可追踪（旧坐标有物，回旧坐标重开即见，见 HANDOFF §5.60）。
            debug!("furnace session saved conn={conn_id} owner={owner} pos=({},{},{})", session.x, session.y, session.z);
        }
    }

    // --- smith ---

    pub fn persist_smith_session(&self, conn_id: u64, owner: &str) {
        if !self.store_or_skip("smith") || owner.is_empty() {
            return;
        }
        let Some(session) = self.smith_session(conn_id) else { return };
        let Some(store) = &self.store else { return };
        let key = S::smith_session_key(owner, (session.x, session.y, session.z));
        if session.template.is_none() && session.base.is_none() && session.addition.is_none() {
            if let Err(e) = store.delete_raw_block_entity(&key) {
                warn!("smith persist delete failed ({e})");
            }
            return;
        }
        let val = encode_smith(&session, now_unix());
        if let Err(e) = store.save_raw_block_entity(&key, &val) {
            warn!("smith persist failed ({e})");
        }
    }

    // --- brew ---

    fn brew_live(s: &BrewSession) -> bool {
        s.bottles.iter().any(|b| b.is_some())
            || s.reagent.is_some()
            || s.fuel.is_some()
            || s.remaining > 0
    }

    pub fn persist_brew_session(&self, conn_id: u64, owner: &str) {
        if !self.store_or_skip("brew") || owner.is_empty() {
            return;
        }
        let Some(session) = self.brew_session(conn_id) else { return };
        let Some(store) = &self.store else { return };
        let key = S::brew_session_key(owner, (session.x, session.y, session.z));
        if !Self::brew_live(&session) {
            if let Err(e) = store.delete_raw_block_entity(&key) {
                warn!("brew persist delete failed ({e})");
            }
            return;
        }
        let val = encode_brew(&session, now_unix());
        if let Err(e) = store.save_raw_block_entity(&key, &val) {
            warn!("brew persist failed ({e})");
        }
    }

    // --- P113 enchant（与 stone 同口径：有料才存，空会话删快照防僵尸恢复） ---

    fn enchant_live(s: &EnchantSession) -> bool {
        s.input.is_some() || s.lapis.is_some()
    }

    pub fn persist_enchant_session(&self, conn_id: u64, owner: &str) {
        if !self.store_or_skip("enchant") || owner.is_empty() {
            return;
        }
        let Some(session) = self.enchant_session(conn_id) else { return };
        let Some(store) = &self.store else { return };
        let key = S::enchant_session_key(owner, (session.x, session.y, session.z));
        if !Self::enchant_live(&session) {
            if let Err(e) = store.delete_raw_block_entity(&key) {
                warn!("enchant persist delete failed ({e})");
            }
            return;
        }
        let val = encode_enchant(&session, now_unix());
        if let Err(e) = store.save_raw_block_entity(&key, &val) {
            warn!("enchant persist failed ({e})");
        }
    }

    // --- P127 anvil（与 enchant 同口径：有料才存，空会话删快照防僵尸恢复） ---

    fn anvil_live(s: &AnvilSession) -> bool {
        s.input.is_some() || s.additional.is_some()
    }

    pub fn persist_anvil_session(&self, conn_id: u64, owner: &str) {
        if !self.store_or_skip("anvil") || owner.is_empty() {
            return;
        }
        let Some(session) = self.anvil_session(conn_id) else { return };
        let Some(store) = &self.store else { return };
        let key = S::anvil_session_key(owner, (session.x, session.y, session.z));
        if !Self::anvil_live(&session) {
            if let Err(e) = store.delete_raw_block_entity(&key) {
                warn!("anvil persist delete failed ({e})");
            }
            return;
        }
        let val = encode_anvil(&session, now_unix());
        if let Err(e) = store.save_raw_block_entity(&key, &val) {
            warn!("anvil persist failed ({e})");
        }
    }

    /// Join 时恢复六种窗口会话（只填内存，不补发任何包；GUI 重开同坐标即见）。
    pub fn restore_window_sessions(&self, conn_id: u64, owner: &str) {
        if !self.craft_session_persist() || owner.is_empty() {
            return;
        }
        let Some(store) = &self.store else { return };
        let get = |prefix: &str| store.scan_block_entities(prefix).unwrap_or_default();
        if let Some(s) = Self::pick_latest(get("stone|"), owner, decode_stone) {
            self.stone.lock().unwrap_or_else(|p| p.into_inner()).insert(conn_id, s.clone());
            debug!("stone session restored conn_id={conn_id} owner={owner}");
        }
        if let Some(s) = Self::pick_latest(get("furnace|"), owner, decode_furnace) {
            self.furnace.lock().unwrap_or_else(|p| p.into_inner()).insert(conn_id, s.clone());
            debug!("furnace session restored conn_id={conn_id} owner={owner}");
        }
        if let Some(s) = Self::pick_latest(get("smith|"), owner, decode_smith) {
            self.smith.lock().unwrap_or_else(|p| p.into_inner()).insert(conn_id, s.clone());
            debug!("smith session restored conn_id={conn_id} owner={owner}");
        }
        if let Some(s) = Self::pick_latest(get("brew|"), owner, decode_brew) {
            self.brew.lock().unwrap_or_else(|p| p.into_inner()).insert(conn_id, s.clone());
            debug!("brew session restored conn_id={conn_id} owner={owner}");
        }
        if let Some(s) = Self::pick_latest(get("enchant|"), owner, decode_enchant) {
            self.enchant.lock().unwrap_or_else(|p| p.into_inner()).insert(conn_id, s.clone());
            debug!("enchant session restored conn_id={conn_id} owner={owner}");
        }
        if let Some(s) = Self::pick_latest(get("anvil|"), owner, decode_anvil) {
            self.anvil.lock().unwrap_or_else(|p| p.into_inner()).insert(conn_id, s.clone());
            debug!("anvil session restored conn_id={conn_id} owner={owner}");
        }
    }

    /// 断线时落六种窗口会话（调用点在 `unload_inventory`，uuid 还在 map 里）。
    pub fn persist_window_sessions(&self, conn_id: u64, user_tag: &str) {
        let owner = self
            .player_uuids
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&conn_id)
            .cloned()
            .unwrap_or_else(|| user_tag.to_string());
        self.persist_stone_session(conn_id, &owner);
        self.persist_furnace_session(conn_id, &owner);
        self.persist_smith_session(conn_id, &owner);
        self.persist_brew_session(conn_id, &owner);
        self.persist_enchant_session(conn_id, &owner);
        self.persist_anvil_session(conn_id, &owner);
    }

    // --- campfire 共享 ---

    /// 共享格直写（放料/取餐/断线/ticker 完成时调；锁外 IO）。
    pub fn persist_campfire_pos(&self, pos: (i32, i32, i32)) {
        if !self.store_or_skip("campfire") {
            return;
        }
        let shared = self.campfire.lock().unwrap_or_else(|p| p.into_inner()).get(&pos).cloned();
        let Some(store) = &self.store else { return };
        let key = S::campfire_state_key(pos);
        match shared {
            Some(s) if s.slots.iter().any(|sl| sl.is_some()) || s.xp_due > 0.0 => {
                let val = encode_campfire(&s, now_unix());
                if let Err(e) = store.save_raw_block_entity(&key, &val) {
                    warn!("campfire persist failed ({e})");
                }
            }
            _ => {
                if let Err(e) = store.delete_raw_block_entity(&key) {
                    warn!("campfire persist delete failed ({e})");
                }
            }
        }
    }

    /// 内存缺失时从 redb 认领共享格（open/checkout 时调；已有条目不覆盖）。
    pub fn load_campfire_pos(&self, pos: (i32, i32, i32)) {
        if !self.craft_session_persist() {
            return;
        }
        let Some(store) = &self.store else { return };
        if self.campfire.lock().unwrap_or_else(|p| p.into_inner()).contains_key(&pos) {
            return;
        }
        let key = S::campfire_state_key(pos);
        let raw: Option<Vec<u8>> = store.load_raw_block_entity(&key).unwrap_or_default();
        let Some(raw) = raw else { return };
        let Some(shared) = decode_campfire(&raw) else {
            warn!("campfire snapshot undecodable pos={pos:?}, ignoring");
            return;
        };
        // 两个并发 open 都 miss 时后到的不覆盖先到的非空条目。
        let mut map = self.campfire.lock().unwrap_or_else(|p| p.into_inner());
        match map.get(&pos) {
            Some(cur) if cur.slots.iter().any(|sl| sl.is_some()) => {}
            _ => {
                map.insert(pos, shared);
            }
        }
    }

    /// 营火方块被挖：把共享格里的食物塞给挖掘者背包；
    /// 背包塞不下的余量保留在共享格（不断线丢失口径），快照同步更新。
    pub fn campfire_broken(&self, pos: (i32, i32, i32), spiller: u64) {
        let shared = self.campfire.lock().unwrap_or_else(|p| p.into_inner()).remove(&pos);
        let Some(mut s) = shared else { return };
        // 观看者指向已不存在的火：清掉，避免下次 interact 误判。
        self.campfire_watch.lock().unwrap_or_else(|p| p.into_inner()).retain(|_, p| *p != pos);
        let mut leftovers = Vec::new();
        for slot in s.slots.iter_mut() {
            if let Some((id, count, _)) = slot.take() {
                let left = self
                    .with_inventory(spiller, |inv| inv.add_item(id, count))
                    .unwrap_or(count);
                if left > 0 {
                    leftovers.push((id, left));
                }
            }
        }
        // 有余量：重建共享格保留（进度清零，按新放入口径）。
        if !leftovers.is_empty() {
            let mut slots = [None; 4];
            for (i, (id, count)) in leftovers.into_iter().enumerate().take(4) {
                slots[i] = Some((id, count, 0));
            }
            s.slots = slots;
            self.campfire.lock().unwrap_or_else(|p| p.into_inner()).insert(pos, s);
        }
        self.persist_campfire_pos(pos);
    }

    /// ticker 营火完成一批后直写（`tick_furnaces` 在放锁后调）。
    pub fn persist_campfire_list(&self, poses: &[(i32, i32, i32)]) {
        if poses.is_empty() {
            return;
        }
        for pos in poses {
            self.persist_campfire_pos(*pos);
        }
    }

    // --- P96 箱子共享格（全服唯一，按 pos；观看关系在 unload/close 时清） ---

    /// 共享格直写（点击/关窗/断线/破坏时调；锁外 IO）。空箱删快照避免僵尸恢复。
    pub fn persist_chest_pos(&self, pos: (i32, i32, i32)) {
        if !self.store_or_skip("chest") {
            return;
        }
        let shared = self.chest.lock().unwrap_or_else(|p| p.into_inner()).get(&pos).cloned();
        let Some(store) = &self.store else { return };
        let key = S::chest_state_key(pos);
        match shared {
            Some(s) if s.slots.iter().any(|sl| sl.is_some()) => {
                let val = encode_chest(&s, now_unix());
                if let Err(e) = store.save_raw_block_entity(&key, &val) {
                    warn!("chest persist failed ({e})");
                }
            }
            _ => {
                if let Err(e) = store.delete_raw_block_entity(&key) {
                    warn!("chest persist delete failed ({e})");
                }
            }
        }
    }

    /// 内存缺失时从 redb 认领共享格（open 时调；已有非空条目不覆盖）。
    fn load_chest_pos(&self, pos: (i32, i32, i32)) {
        if !self.craft_session_persist() {
            return;
        }
        let Some(store) = &self.store else { return };
        let key = S::chest_state_key(pos);
        let raw: Option<Vec<u8>> = store.load_raw_block_entity(&key).unwrap_or_default();
        let Some(raw) = raw else { return };
        let Some(shared) = decode_chest(&raw) else {
            warn!("chest snapshot undecodable pos={pos:?}, ignoring");
            return;
        };
        let mut map = self.chest.lock().unwrap_or_else(|p| p.into_inner());
        match map.get(&pos) {
            Some(cur) if cur.slots.iter().any(|sl| sl.is_some()) => {}
            _ => {
                map.insert(pos, shared);
            }
        }
    }

    /// 确保该 pos 有共享格条目（新建返回 true，调用方随后从 redb 认领）。
    fn ensure_chest_pos(&self, pos: (i32, i32, i32)) -> bool {
        let mut shared = self.chest.lock().unwrap_or_else(|p| p.into_inner());
        if shared.contains_key(&pos) {
            return false;
        }
        shared.insert(pos, ChestSession { x: pos.0, y: pos.1, z: pos.2, slots: [None; 27] });
        true
    }

    /// 右键箱子：登记观看关系，共享格按 pos 全服唯一（无 owner）。
    /// 新建条目才从 redb 认领（重启/重进恢复）；同格重复开保留 27 槽。
    pub fn open_chest(&self, conn_id: u64, x: i32, y: i32, z: i32) {
        self.open_chest_pair(conn_id, (x, y, z), None);
    }

    /// P115：按布局登记观看（first 必填、second 仅双格）。两半各自按 pos
    /// 建条目/认领 redb，存储键仍是单箱 `chest|x,y,z`（P96 旧档直读）。
    pub fn open_chest_pair(
        &self,
        conn_id: u64,
        first: (i32, i32, i32),
        second: Option<(i32, i32, i32)>,
    ) {
        // P126 互斥：同连接同时只看一种窗口 6——开坐标箱先关末影观看
        // （`open_ender_chest` 对称地先关坐标箱），防一窗双会话串同步。
        self.close_ender_chest(conn_id);
        self.chest_watch
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(conn_id, ChestWatch { first, second });
        if self.ensure_chest_pos(first) {
            self.load_chest_pos(first);
        }
        if let Some(pos) = second {
            if self.ensure_chest_pos(pos) {
                self.load_chest_pos(pos);
            }
        }
    }

    /// 本连接观看布局快照（未登记返回 None）。
    pub fn chest_layout(&self, conn_id: u64) -> Option<ChestWatch> {
        self.chest_watch.lock().unwrap_or_else(|p| p.into_inner()).get(&conn_id).copied()
    }

    /// 布局含该 pos 的全部观看者 conn（同步广播/破坏关窗的收件人判定）。
    pub fn chest_viewers_of(&self, pos: (i32, i32, i32)) -> Vec<u64> {
        self.chest_watch
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|(_, w)| w.contains(pos))
            .map(|(c, _)| *c)
            .collect()
    }

    /// 箱子共享格快照（按观看关系定位；未登记返回 None）。
    pub fn chest_session(&self, conn_id: u64) -> Option<ChestSession> {
        let watch = self.chest_layout(conn_id)?;
        self.chest.lock().unwrap_or_else(|p| p.into_inner()).get(&watch.first).cloned()
    }

    /// 按坐标取共享格快照（双格任一半/同步差分用；无条目返回 None）。
    pub fn chest_session_at(&self, pos: (i32, i32, i32)) -> Option<ChestSession> {
        self.chest.lock().unwrap_or_else(|p| p.into_inner()).get(&pos).cloned()
    }

    /// 在箱子共享格锁内执行闭包（锁顺序：先 chest_watch、再 chest，最后 inventory）。
    /// 同一格同时只能被一个闭包改动（多人同开是同一份，不串料）。
    pub fn with_chest<R>(&self, conn_id: u64, f: impl FnOnce(&mut ChestSession) -> R) -> Option<R> {
        let watch = self.chest_layout(conn_id)?;
        self.chest.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&watch.first).map(f)
    }

    /// 在指定坐标共享格锁内执行闭包（双格按半身落子；锁顺序 chest → inventory，
    /// 与 `with_chest` 同序，不持 watch 锁）。
    pub fn with_chest_at<R>(
        &self,
        pos: (i32, i32, i32),
        f: impl FnOnce(&mut ChestSession) -> R,
    ) -> Option<R> {
        self.chest.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&pos).map(f)
    }

    /// 关窗/断线：只清观看关系；内容按 pos 留在共享格与 redb 里（下次重开仍见）。
    /// 双格两半逐一落盘（各自仍是独立 `chest|x,y,z` 键）。
    pub fn close_chest(&self, conn_id: u64) {
        let watched = self.chest_watch.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        if let Some(watch) = watched {
            for pos in watch.positions() {
                self.persist_chest_pos(pos);
            }
        }
    }

    /// 箱子方块被挖：取出该 pos 共享格里所有非空 `(id, count)` 交给挖掘者生成
    /// 物品实体，清除该 pos 快照与**全部含该 pos 的观看关系**（单格观看者与
    /// 双格的两个半身观看者都关窗，返回值第二项即被关窗的 conn 列表，调用方
    /// 发 S2C container_close）；另一半（双格伙伴）条目与内容原样保留。
    /// 箱身掉落仍走普通掉落表。
    pub fn take_chest_contents(&self, pos: (i32, i32, i32)) -> (Vec<(i32, i32)>, Vec<u64>) {
        let taken = self.chest.lock().unwrap_or_else(|p| p.into_inner()).remove(&pos);
        let mut closed = Vec::new();
        self.chest_watch.lock().unwrap_or_else(|p| p.into_inner()).retain(|conn, w| {
            if w.contains(pos) {
                closed.push(*conn);
                false
            } else {
                true
            }
        });
        // 空壳已移除：persist_chest_pos 找不到条目会删快照（不再恢复已破坏的箱）。
        self.persist_chest_pos(pos);
        let stacks = taken
            .map(|s| s.slots.iter().flatten().copied().collect())
            .unwrap_or_default();
        (stacks, closed)
    }

    // --- A批：从 drop_state.rs 纯搬过来的会话 open/with + P54 craft 落盘（行为不变） ---

    /// P47：放置工作台后开一个 3×3 会话（同格重复开保留已放原料；跨格重开清空）。
    pub fn open_craft9(&self, conn_id: u64, x: i32, y: i32, z: i32) {
        let mut sessions = self.craft9.lock().unwrap_or_else(|p| p.into_inner());
        let same = sessions.get(&conn_id).map(|s| (s.x, s.y, s.z) == (x, y, z)).unwrap_or(false);
        if !same {
            sessions.insert(
                conn_id,
                Craft9Session { x, y, z, grid: [None; mc_world::crafting::GRID9_SIZE] },
            );
        }
    }

    /// P67：放置/右键切石机后开会话（同格重复开保留输入与选择；跨格重开先落旧盘）。
    pub fn open_stone(&self, conn_id: u64, x: i32, y: i32, z: i32) {
        let same = self
            .stone
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&conn_id)
            .map(|s| (s.x, s.y, s.z) == (x, y, z))
            .unwrap_or(false);
        if same {
            return;
        }
        // P70 换窗：旧会话先落盘（不断线丢失口径），再建新会话。
        if let Some(owner) = self.session_owner(conn_id) {
            self.persist_stone_session(conn_id, &owner);
        }
        self.stone.lock().unwrap_or_else(|p| p.into_inner()).insert(
            conn_id,
            StoneSession { x, y, z, input: None, selected: 0 },
        );
    }

    /// P67：关闭切石机会话（输入格内物品由调用方先退回背包；此处只删会话）。
    pub fn close_stone(&self, conn_id: u64) {
        self.stone.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
    }

    /// P67：切石机会话快照。
    pub fn stone_session(&self, conn_id: u64) -> Option<StoneSession> {
        self.stone.lock().unwrap_or_else(|p| p.into_inner()).get(&conn_id).cloned()
    }

    /// P67：在会话锁内执行闭包（锁顺序：先 stone、再 inventory）。
    pub fn with_stone<R>(&self, conn_id: u64, f: impl FnOnce(&mut StoneSession) -> R) -> Option<R> {
        self.stone.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&conn_id).map(f)
    }

    /// P106/P113：右键附魔台后开会话（同格重复开保留输入/青金石/选行/power；
    /// 跨格重开先把旧会话落盘再建新会话，与 stone 同口径）。
    pub fn open_enchant(&self, conn_id: u64, x: i32, y: i32, z: i32) {
        self.open_enchant_with_power(conn_id, x, y, z, None);
    }

    /// 带书架 power 开会话：同格时刷新 power；无会话时以该 power 建新会话。
    /// `power=None` 时同格保留既有 power、新会话 power=0（旧入口口径）。
    pub fn open_enchant_with_power(
        &self,
        conn_id: u64,
        x: i32,
        y: i32,
        z: i32,
        power: Option<i32>,
    ) {
        let same = self
            .enchant
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&conn_id)
            .map(|s| (s.x, s.y, s.z) == (x, y, z))
            .unwrap_or(false);
        if same {
            if let Some(p) = power {
                self.refresh_enchant_power(conn_id, p);
            }
            return;
        }
        // P113 换窗：旧会话先落盘（输入/青金石留在旧坐标快照里，不断线丢失）。
        if let Some(owner) = self.session_owner(conn_id) {
            self.persist_enchant_session(conn_id, &owner);
        }
        self.enchant.lock().unwrap_or_else(|p| p.into_inner()).insert(
            conn_id,
            EnchantSession {
                x,
                y,
                z,
                input: None,
                lapis: None,
                power: power
                    .unwrap_or(0)
                    .clamp(0, mc_world::enchanting::MAX_BOOKSHELF_POWER),
                selected: None,
                last_data: None,
            },
        );
    }

    /// P113：刷新本连接附魔会话的书架 power（连接层在每次附魔窗点击前
    /// 按当前世界调用，使预览与取走用同一个 power）。无会话返回 false。
    pub fn refresh_enchant_power(&self, conn_id: u64, power: i32) -> bool {
        let p = power.clamp(0, mc_world::enchanting::MAX_BOOKSHELF_POWER);
        self.with_enchant(conn_id, |s| s.power = p).is_some()
    }

    /// 按世界重算并刷新 power（会话坐标取自会话本身；锁外只读世界）。
    pub fn refresh_enchant_power_from_world(
        &self,
        conn_id: u64,
        world: &mc_world::MutableWorld,
    ) -> bool {
        let Some(s) = self.enchant_session(conn_id) else { return false };
        let p = mc_world::enchanting::bookshelf_power_at(world, s.x, s.y, s.z);
        self.refresh_enchant_power(conn_id, p)
    }

    /// P106：关闭附魔台会话（输入/青金石由调用方先退回背包，此处删会话并删
    /// 落盘快照——物品已回背包时删快照防重进复活出第二份）。
    pub fn close_enchant(&self, conn_id: u64) {
        let old = self
            .enchant
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&conn_id);
        if let (Some(s), Some(store)) = (old, &self.store) {
            if let Some(owner) = self.session_owner(conn_id) {
                let key = S::enchant_session_key(&owner, (s.x, s.y, s.z));
                if let Err(e) = store.delete_raw_block_entity(&key) {
                    warn!("enchant close delete snapshot failed ({e})");
                }
            }
        }
    }

    /// P106：附魔台会话快照。
    pub fn enchant_session(&self, conn_id: u64) -> Option<EnchantSession> {
        self.enchant.lock().unwrap_or_else(|p| p.into_inner()).get(&conn_id).cloned()
    }

    /// P106：在附魔台会话锁内执行闭包（锁顺序：先 enchant、再 inventory）。
    pub fn with_enchant<R>(&self, conn_id: u64, f: impl FnOnce(&mut EnchantSession) -> R) -> Option<R> {
        self.enchant.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&conn_id).map(f)
    }

    /// P127：右键铁砧后开会话（同格重复开保留两槽；跨格重开先把旧会话
    /// 落盘再建新会话，与 enchant 同口径）。
    pub fn open_anvil(&self, conn_id: u64, x: i32, y: i32, z: i32) {
        let same = self
            .anvil
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&conn_id)
            .map(|s| (s.x, s.y, s.z) == (x, y, z))
            .unwrap_or(false);
        if same {
            return;
        }
        if let Some(owner) = self.session_owner(conn_id) {
            self.persist_anvil_session(conn_id, &owner);
        }
        self.anvil.lock().unwrap_or_else(|p| p.into_inner()).insert(
            conn_id,
            AnvilSession { x, y, z, input: None, additional: None },
        );
    }

    /// P127：关窗时摘除会话并删落盘快照，返回 `(pos, input, additional)`；
    /// 调用方（GUI 层）负责把两槽退回背包/光标（退不下的余量必须放回
    /// 会话并重落盘，不许吞物）。无会话返回 None。
    pub fn close_anvil(
        &self,
        conn_id: u64,
    ) -> Option<((i32, i32, i32), Option<mc_world::inventory_components::StackWithComponents>, Option<mc_world::inventory_components::StackWithComponents>)> {
        let old = self
            .anvil
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&conn_id)?;
        if let Some(store) = &self.store {
            if let Some(owner) = self.session_owner(conn_id) {
                let key = S::anvil_session_key(&owner, (old.x, old.y, old.z));
                if let Err(e) = store.delete_raw_block_entity(&key) {
                    warn!("anvil close delete snapshot failed ({e})");
                }
            }
        }
        Some(((old.x, old.y, old.z), old.input, old.additional))
    }

    /// P127：铁砧会话快照。
    pub fn anvil_session(&self, conn_id: u64) -> Option<AnvilSession> {
        self.anvil.lock().unwrap_or_else(|p| p.into_inner()).get(&conn_id).cloned()
    }

    /// P127：在铁砧会话锁内执行闭包（锁顺序：先 anvil、再 inventory）。
    pub fn with_anvil<R>(&self, conn_id: u64, f: impl FnOnce(&mut AnvilSession) -> R) -> Option<R> {
        self.anvil.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&conn_id).map(f)
    }

    /// P68：右键炉子/高炉/烟熏炉后开会话（同格重复开保留进度；换格/换种先落旧盘）。
    pub fn open_furnace(&self, conn_id: u64, x: i32, y: i32, z: i32, kind: mc_world::furnace::FurnaceKind) {
        let same = self
            .furnace
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&conn_id)
            .map(|s| (s.x, s.y, s.z, s.kind) == (x, y, z, kind))
            .unwrap_or(false);
        if same {
            return;
        }
        // P70 换窗：旧会话先落盘（不断线丢失口径），再建新会话。
        if let Some(owner) = self.session_owner(conn_id) {
            self.persist_furnace_session(conn_id, &owner);
        }
        self.furnace.lock().unwrap_or_else(|p| p.into_inner()).insert(
                conn_id,
                FurnaceSession {
                    x,
                    y,
                    z,
                    kind,
                    input: None,
                    fuel: None,
                    result: None,
                    progress: 0,
                    total: mc_world::furnace::effective_time(kind, 200),
                    lit_left: 0,
                    lit_total: 0,
                    xp_due: 0.0,
                    last_data: [0, 0, 0, 0],
                },
            );
    }

    /// P68：炉子会话快照。
    pub fn furnace_session(&self, conn_id: u64) -> Option<FurnaceSession> {
        self.furnace.lock().unwrap_or_else(|p| p.into_inner()).get(&conn_id).cloned()
    }

    /// P68：在会话锁内执行闭包（锁顺序：先 furnace、再 inventory，绝不反序）。
    pub fn with_furnace<R>(&self, conn_id: u64, f: impl FnOnce(&mut FurnaceSession) -> R) -> Option<R> {
        self.furnace.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&conn_id).map(f)
    }

    /// P70：右键营火后登记观看关系；共享格按 pos 全服唯一（无 owner）。
    /// 内存缺失时从 redb 认领（重启/重进恢复）；同格重复开保留 4 格。
    pub fn open_campfire(&self, conn_id: u64, x: i32, y: i32, z: i32) {
        let pos = (x, y, z);
        let created = {
            let mut watch = self.campfire_watch.lock().unwrap_or_else(|p| p.into_inner());
            watch.insert(conn_id, pos);
            let mut shared = self.campfire.lock().unwrap_or_else(|p| p.into_inner());
            if shared.contains_key(&pos) {
                false
            } else {
                shared.insert(pos, CampfireSession { x, y, z, slots: [None, None, None, None], xp_due: 0.0 });
                true
            }
        };
        // 新建条目才需要认领（锁外 IO；已有非空条目不覆盖，见 load 内口径）。
        if created {
            self.load_campfire_pos(pos);
        }
    }

    /// P70：营火共享格快照（按观看关系定位；未登记返回 None）。
    pub fn campfire_session(&self, conn_id: u64) -> Option<CampfireSession> {
        let pos = self.campfire_watch.lock().unwrap_or_else(|p| p.into_inner()).get(&conn_id).copied()?;
        self.campfire.lock().unwrap_or_else(|p| p.into_inner()).get(&pos).cloned()
    }

    /// P70：在营火共享格锁内执行闭包（锁顺序：先 campfire、再 inventory）。
    /// 取食竞态在此原子完成：同一格同时只能被一个闭包拿走。
    pub fn with_campfire<R>(&self, conn_id: u64, f: impl FnOnce(&mut CampfireSession) -> R) -> Option<R> {
        let pos = self.campfire_watch.lock().unwrap_or_else(|p| p.into_inner()).get(&conn_id).copied()?;
        self.campfire.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&pos).map(f)
    }

    /// P69：右键锻造台后开会话（同格重复开保留三槽；跨格重开先落旧盘）。
    pub fn open_smith(&self, conn_id: u64, x: i32, y: i32, z: i32) {
        let same = self
            .smith
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&conn_id)
            .map(|s| (s.x, s.y, s.z) == (x, y, z))
            .unwrap_or(false);
        if same {
            return;
        }
        // P70 换窗：旧会话先落盘（不断线丢失口径），再建新会话。
        if let Some(owner) = self.session_owner(conn_id) {
            self.persist_smith_session(conn_id, &owner);
        }
        self.smith.lock().unwrap_or_else(|p| p.into_inner()).insert(
            conn_id,
            SmithSession { x, y, z, template: None, base: None, addition: None },
        );
    }

    /// P69：锻造会话快照。
    pub fn smith_session(&self, conn_id: u64) -> Option<SmithSession> {
        self.smith.lock().unwrap_or_else(|p| p.into_inner()).get(&conn_id).cloned()
    }

    /// P69：在锻造会话锁内执行闭包（锁顺序：先 smith、再 inventory，绝不反序）。
    pub fn with_smith<R>(&self, conn_id: u64, f: impl FnOnce(&mut SmithSession) -> R) -> Option<R> {
        self.smith.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&conn_id).map(f)
    }

    /// P69：右键酿造台后开会话（同格重复开保留 3 瓶 + 试剂 + 燃料 + 进度；换格先落旧盘）。
    pub fn open_brew(&self, conn_id: u64, x: i32, y: i32, z: i32) {
        let same = self
            .brew
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&conn_id)
            .map(|s| (s.x, s.y, s.z) == (x, y, z))
            .unwrap_or(false);
        if same {
            return;
        }
        // P70 换窗：旧会话先落盘（不断线丢失口径），再建新会话。
        if let Some(owner) = self.session_owner(conn_id) {
            self.persist_brew_session(conn_id, &owner);
        }
        self.brew.lock().unwrap_or_else(|p| p.into_inner()).insert(
                conn_id,
                BrewSession {
                    x,
                    y,
                    z,
                    bottles: [None, None, None],
                    reagent: None,
                    fuel: None,
                    cursor_potion: None,
                    remaining: 0,
                    total: mc_world::brewing::BREW_TICKS,
                    fuel_uses: 0,
                    fuel_total: mc_world::brewing::FUEL_USES_PER_POWDER,
                    last_data: [0, 0, 0, 0],
                },
            );
    }

    /// P69：酿造会话快照。
    pub fn brew_session(&self, conn_id: u64) -> Option<BrewSession> {
        self.brew.lock().unwrap_or_else(|p| p.into_inner()).get(&conn_id).cloned()
    }

    /// P69：在酿造会话锁内执行闭包（锁顺序：先 brew、再 inventory，绝不反序）。
    pub fn with_brew<R>(&self, conn_id: u64, f: impl FnOnce(&mut BrewSession) -> R) -> Option<R> {
        self.brew.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&conn_id).map(f)
    }

    /// P47：离开/关闭会话（背包原样保留，光标由 `stow_cursor` 在断线时收回）。
    pub fn close_craft9(&self, conn_id: u64) {
        self.craft9.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
    }

    /// P47：会话快照（后台/测试可见）。
    pub fn craft9_session(&self, conn_id: u64) -> Option<Craft9Session> {
        self.craft9.lock().unwrap_or_else(|p| p.into_inner()).get(&conn_id).cloned()
    }

    /// P47：在会话锁内执行闭包（调用方负责背包锁顺序：先 craft9、再 inventory，绝不反序）。
    pub fn with_craft9<R>(
        &self,
        conn_id: u64,
        f: impl FnOnce(&mut Craft9Session) -> R,
    ) -> Option<R> {
        self.craft9
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_mut(&conn_id)
            .map(f)
    }

    /// P60 拖拽起拖：记录窗口 + 左右键，清空已划过槽（同一连接重起即覆盖）。
    pub fn drag_begin(&self, conn_id: u64, window: i32, left: bool) {
        self.drag.lock().unwrap_or_else(|p| p.into_inner()).insert(
            conn_id,
            DragState { window, left, slots: Vec::new() },
        );
    }

    /// P60 拖拽加槽：窗口须与起拖一致；重复划过同一格只记一次。无进行态返回 false。
    pub fn drag_add(&self, conn_id: u64, window: i32, slot: i16) -> bool {
        match self.drag.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&conn_id) {
            Some(d) if d.window == window => {
                if !d.slots.contains(&slot) {
                    d.slots.push(slot);
                }
                true
            }
            _ => false,
        }
    }

    /// P60 拖拽落子：取出并清除进行态（无则返回 None，调用方 no-op）。
    pub fn drag_take(&self, conn_id: u64) -> Option<DragState> {
        self.drag.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id)
    }

    /// P60：任何非拖拽点击/断线清掉进行态（vanilla 重置口径）。
    pub fn drag_clear(&self, conn_id: u64) {
        self.drag.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
    }

    /// P47：全部工作台会话（后台诊断）。
    pub fn craft9_sessions(&self) -> Vec<Craft9Session> {
        self.craft9.lock().unwrap_or_else(|p| p.into_inner()).values().cloned().collect()
    }

    // --- P54 A8：工作台会话纯服务端落盘（不发 0x06、不改包流） ---

    fn craft_owner(&self, conn_id: u64, user_tag: &str) -> String {
        self.lock_uuids().get(&conn_id).cloned().unwrap_or_else(|| user_tag.to_string())
    }

    /// Join 时按稳定 UUID 恢复上次断开的会话（仅内存，不补发任何包，Join 八段逐字节不变）。
    pub fn restore_craft9(&self, conn_id: u64) {
        if !self.craft_session_persist() {
            return;
        }
        let Some(store) = &self.store else { return };
        let owner = self.craft_owner(conn_id, "");
        if owner.is_empty() {
            return;
        }
        for snap in store.craft_snapshots().unwrap_or_default() {
            if snap.owner == owner {
                let mut grid = [None; mc_world::crafting::GRID9_SIZE];
                grid.copy_from_slice(&snap.grid[1..=mc_world::crafting::GRID9_SIZE]);
                self.craft9.lock().unwrap_or_else(|p| p.into_inner()).insert(
                    conn_id,
                    Craft9Session { x: snap.pos.0, y: snap.pos.1, z: snap.pos.2, grid },
                );
                debug!("craft9 session restored conn_id={conn_id} owner={owner}");
                return;
            }
        }
    }

    /// 断开时写盘（调用点在 `unload_inventory`，uuid/背包锁已释放后再碰 redb）。
    pub(crate) fn persist_craft9(&self, conn_id: u64, user_tag: &str) {
        if !self.craft_session_persist() {
            return;
        }
        let Some(store) = &self.store else { return };
        let Some(session) = self.craft9_session(conn_id) else { return };
        let owner = self.craft_owner(conn_id, user_tag);
        if owner.is_empty() {
            return;
        }
        let last_saved = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        // window 槽 0 是结果槽（服务端只按配方计算、不落盘），1..=9 才是合成格。
        let mut grid = [None; 10];
        grid[1..=mc_world::crafting::GRID9_SIZE].copy_from_slice(&session.grid);
        let snap = CraftSnapshot {
            owner,
            pos: (session.x, session.y, session.z),
            last_saved,
            grid,
        };
        if let Err(e) = store.save_craft_snapshot(&snap) {
            warn!("craft9 persist failed conn_id={conn_id} ({e})");
        }
    }

    /// 后台 `/api/craft9`：`(是否已落盘, owner, last_saved_unix)`。
    pub fn craft9_persisted_info(&self, owner: &str) -> (bool, String, u64) {
        let Some(store) = &self.store else { return (false, owner.to_string(), 0) };
        for snap in store.craft_snapshots().unwrap_or_default() {
            if snap.owner == owner {
                return (true, snap.owner, snap.last_saved);
            }
        }
        (false, owner.to_string(), 0)
    }

    /// 后台「清空会话」：同时清内存与落盘快照。
    pub fn clear_craft9(&self, conn_id: u64, owner: &str) -> bool {
        self.craft9.lock().unwrap_or_else(|p| p.into_inner()).remove(&conn_id);
        let Some(store) = &self.store else { return false };
        let mut removed = false;
        match store.craft_snapshots() {
            Ok(snaps) => {
                for snap in snaps {
                    if snap.owner == owner {
                        let key = craft_container_key(&snap.owner, snap.pos);
                        match store.delete_craft_snapshot(&key) {
                            Ok(true) => removed = true,
                            Ok(false) => {}
                            Err(e) => warn!("craft9 delete failed ({e})"),
                        }
                    }
                }
            }
            Err(e) => warn!("craft9 list failed ({e})"),
        }
        removed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::Ordering;

    fn mem() -> DropState {
        DropState::new(PathBuf::from(std::env::temp_dir().join(format!("mc-p70-ut-{}", std::process::id()))), 777)
    }

    fn redb() -> (DropState, PathBuf) {
        let dir = std::env::temp_dir().join(format!("mc-p70-redb-{}-{}", std::process::id(), rand_suffix()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Arc::new(mc_world::store::WorldStore::open(&dir, 777).unwrap());
        (DropState::with_store(dir.clone(), 777, Some(store)), dir)
    }

    fn rand_suffix() -> u64 {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let mut h = DefaultHasher::new();
        std::thread::current().id().hash(&mut h);
        h.finish()
    }

    #[test]
    fn slot_codec_roundtrip_and_rejects_bad_count() {
        let s = StoneSession { x: 1, y: 2, z: 3, input: Some((5, 9)), selected: 3 };
        let v = encode_stone(&s, 42);
        let d = decode_stone(&v).unwrap();
        assert_eq!((d.x, d.y, d.z, d.input, d.selected), (1, 2, 3, Some((5, 9)), 3));
        // count 越界整条拒绝。
        let mut bad = v.clone();
        let n = bad.len();
        bad[n - 1] = 65;
        assert!(decode_stone(&bad).is_none());
        // 版本不对拒绝。
        let mut v2 = v.clone();
        v2[0] = 0x7F;
        assert!(decode_stone(&v2).is_none());
    }

    #[test]
    fn furnace_codec_roundtrip_and_last_data_reset() {
        let s = FurnaceSession {
            x: 4, y: 5, z: 6,
            kind: mc_world::furnace::FurnaceKind::Blast,
            input: Some((10, 3)), fuel: Some((11, 2)), result: Some((12, 1)),
            progress: 40, total: 100, lit_left: 900, lit_total: 1600,
            xp_due: 1.25, last_data: [9, 9, 9, 9],
        };
        let d = decode_furnace(&encode_furnace(&s, 7)).unwrap();
        assert_eq!((d.x, d.y, d.z, d.kind, d.input, d.fuel, d.result), (4, 5, 6, s.kind, s.input, s.fuel, s.result));
        assert_eq!((d.progress, d.total, d.lit_left, d.lit_total), (40, 100, 900, 1600));
        assert!((d.xp_due - 1.25).abs() < 1e-6);
        assert_eq!(d.last_data, [900, 1600, 40, 100]);
        assert!(decode_furnace(&encode_furnace(&s, 7)[..10]).is_none());
    }

    #[test]
    fn brew_codec_roundtrip_and_bad_potion_falls_back() {
        let water = mc_world::brewing::default_potion();
        let s = BrewSession {
            x: 1, y: 2, z: 3,
            bottles: [Some((100, 1, water)), None, Some((101, 1, water))],
            reagent: Some((200, 3)), fuel: Some((201, 1)),
            remaining: 399, total: 400, fuel_uses: 19, fuel_total: 20,
            last_data: [0, 0, 0, 0],
            cursor_potion: None,
        };
        let d = decode_brew(&encode_brew(&s, 9)).unwrap();
        assert_eq!(d.bottles, s.bottles);
        assert_eq!((d.remaining, d.total, d.fuel_uses, d.fuel_total), (399, 400, 19, 20));
        // potion 下标越界回退 water（瓶0 pot 字段在 30..34）。
        let mut v = encode_brew(&s, 9);
        v[30] = 0xFF;
        v[31] = 0xFF;
        v[32] = 0xFF;
        v[33] = 0xFF;
        let d2 = decode_brew(&v).unwrap();
        assert_eq!(d2.bottles[0], Some((100, 1, water)));
        // 旧档多瓶（MVP 可堆叠）读回钳为 1，不断会话。
        let mut old = s.clone();
        old.bottles[0] = Some((100, 5, water));
        let d3 = decode_brew(&encode_brew(&old, 9)).unwrap();
        assert_eq!(d3.bottles[0], Some((100, 1, water)));
    }

    #[test]
    fn campfire_codec_roundtrip() {
        let s = CampfireSession { x: 7, y: 8, z: 9, slots: [Some((1, 2, 300)), None, Some((3, 1, -1)), None], xp_due: 0.7 };
        let d = decode_campfire(&encode_campfire(&s, 3)).unwrap();
        assert_eq!((d.x, d.y, d.z), (7, 8, 9));
        assert_eq!(d.slots, s.slots);
        assert!((d.xp_due - 0.7).abs() < 1e-6);
    }

    #[test]
    fn four_windows_survive_disconnect_and_reconnect() {
        let (ds, dir) = redb();
        let uuid = "550e8400-e29b-41d4-a716-446655440001";
        ds.load_inventory_with_uuid(7, "PersistP70", uuid);
        ds.open_stone(7, 1, 64, 1);
        ds.with_stone(7, |s| {
            s.input = Some((5, 9));
            s.selected = 2;
        });
        ds.open_furnace(7, 2, 64, 2, mc_world::furnace::FurnaceKind::Furnace);
        ds.with_furnace(7, |s| {
            s.input = Some((10, 3));
            s.fuel = Some((11, 2));
        });
        ds.open_smith(7, 3, 64, 3);
        ds.with_smith(7, |s| {
            s.template = Some((20, 1));
        });
        ds.open_brew(7, 4, 64, 4);
        ds.with_brew(7, |s| {
            s.reagent = Some((30, 2));
            s.fuel_uses = 7;
        });
        ds.unload_inventory(7, "PersistP70");
        assert!(ds.stone_session(7).is_none());
        assert!(ds.furnace_session(7).is_none());
        assert!(ds.smith_session(7).is_none());
        assert!(ds.brew_session(7).is_none());
        // 新连接重进恢复四种会话。
        ds.load_inventory_with_uuid(8, "PersistP70", uuid);
        assert_eq!(ds.stone_session(8).unwrap().input, Some((5, 9)));
        assert_eq!(ds.stone_session(8).unwrap().selected, 2);
        assert_eq!(ds.furnace_session(8).unwrap().input, Some((10, 3)));
        assert_eq!(ds.furnace_session(8).unwrap().fuel, Some((11, 2)));
        assert_eq!(ds.smith_session(8).unwrap().template, Some((20, 1)));
        assert_eq!(ds.brew_session(8).unwrap().reagent, Some((30, 2)));
        assert_eq!(ds.brew_session(8).unwrap().fuel_uses, 7);
        // 同坐标重开保留（GUI 重开即见）。
        ds.open_stone(8, 1, 64, 1);
        assert_eq!(ds.stone_session(8).unwrap().input, Some((5, 9)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_sessions_delete_snapshots() {
        let (ds, dir) = redb();
        let uuid = "550e8400-e29b-41d4-a716-446655440002";
        ds.load_inventory_with_uuid(7, "EmptyP70", uuid);
        ds.open_stone(7, 9, 64, 9);
        ds.open_furnace(7, 9, 64, 9, mc_world::furnace::FurnaceKind::Furnace);
        ds.unload_inventory(7, "EmptyP70");
        ds.load_inventory_with_uuid(8, "EmptyP70", uuid);
        assert!(ds.stone_session(8).is_none());
        assert!(ds.furnace_session(8).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sessions_are_keyed_per_owner_and_pos() {
        let (ds, dir) = redb();
        let (a, b) = ("550e8400-e29b-41d4-a716-44665544000a", "550e8400-e29b-41d4-a716-44665544000b");
        ds.load_inventory_with_uuid(1, "OwnerA", a);
        ds.load_inventory_with_uuid(2, "OwnerB", b);
        ds.open_stone(1, 1, 64, 1);
        ds.with_stone(1, |s| s.input = Some((5, 1)));
        ds.open_stone(2, 1, 64, 1);
        ds.with_stone(2, |s| s.input = Some((6, 2)));
        ds.unload_inventory(1, "OwnerA");
        ds.unload_inventory(2, "OwnerB");
        ds.load_inventory_with_uuid(3, "OwnerA", a);
        ds.load_inventory_with_uuid(4, "OwnerB", b);
        assert_eq!(ds.stone_session(3).unwrap().input, Some((5, 1)));
        assert_eq!(ds.stone_session(4).unwrap().input, Some((6, 2)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn campfire_shared_across_viewers_and_persists() {
        let (ds, dir) = redb();
        let (a, b) = ("550e8400-e29b-41d4-a716-4466554400aa", "550e8400-e29b-41d4-a716-4466554400ab");
        ds.load_inventory_with_uuid(1, "FireA", a);
        ds.load_inventory_with_uuid(2, "FireB", b);
        ds.open_campfire(1, 0, 64, 0);
        ds.open_campfire(2, 0, 64, 0);
        ds.with_campfire(1, |s| {
            s.slots[0] = Some((50, 1, 10));
        });
        // B 看到同一格（全服唯一）。
        assert_eq!(ds.campfire_session(2).unwrap().slots[0], Some((50, 1, 10)));
        // B 取走后 A 再看是空的。
        ds.with_campfire(2, |s| {
            s.slots[0] = None;
        });
        assert_eq!(ds.campfire_session(1).unwrap().slots[0], None);
        // 断线不丢（共享态按 pos 落盘，无 owner）。
        ds.persist_campfire_pos((0, 64, 0));
        ds.with_campfire(1, |s| {
            s.slots[1] = Some((51, 1, 0));
        });
        ds.persist_campfire_pos((0, 64, 0));
        // 内存清空后重认领。
        ds.campfire.lock().unwrap_or_else(|p| p.into_inner()).clear();
        ds.load_campfire_pos((0, 64, 0));
        assert_eq!(ds.campfire.lock().unwrap_or_else(|p| p.into_inner()).get(&(0, 64, 0)).unwrap().slots[1], Some((51, 1, 0)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn chest_shared_by_pos_survives_close_and_redb_reload() {
        let (ds, dir) = redb();
        let pos = (3, 64, 9);
        ds.open_chest(1, pos.0, pos.1, pos.2);
        ds.open_chest(2, pos.0, pos.1, pos.2);
        ds.with_chest(1, |s| s.slots[0] = Some((50, 5)));
        assert_eq!(ds.chest_session(2).unwrap().slots[0], Some((50, 5)));
        ds.persist_chest_pos(pos);
        // 关窗只清观看关系；内容按 pos 留存，另一观看者不受影响。
        ds.close_chest(1);
        assert!(ds.chest_session(1).is_none());
        assert_eq!(ds.chest_session(2).unwrap().slots[0], Some((50, 5)));
        // 模拟重启：内存清空后按 pos 重开，从 redb 认领。
        ds.chest.lock().unwrap_or_else(|p| p.into_inner()).clear();
        ds.open_chest(3, pos.0, pos.1, pos.2);
        assert_eq!(ds.chest_session(3).unwrap().slots[0], Some((50, 5)));
        // 破坏取出内容后快照删除：再开是空箱。
        let (stacks, mut closed) = ds.take_chest_contents(pos);
        assert_eq!(stacks, vec![(50, 5)]);
        closed.sort_unstable();
        assert_eq!(closed, vec![2, 3], "both still-watching conns closed");
        ds.chest.lock().unwrap_or_else(|p| p.into_inner()).clear();
        ds.open_chest(4, pos.0, pos.1, pos.2);
        assert_eq!(ds.chest_session(4).unwrap().slots[0], None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn chest_pair_break_half_keeps_survivor_and_closes_viewers() {
        // P115：双格观看登记 + 破坏一半关窗口径 + 另一半内容/redb 保留。
        let (ds, dir) = redb();
        let first = (10, 64, 10);
        let second = (11, 64, 10);
        // 观看者 1 从 first 半身以双格布局打开，2 从 second 半身以同布局打开。
        ds.open_chest_pair(1, first, Some(second));
        ds.open_chest_pair(2, first, Some(second));
        ds.with_chest_at(first, |s| s.slots[0] = Some((50, 5)));
        ds.with_chest_at(second, |s| s.slots[26] = Some((51, 7)));
        ds.persist_chest_pos(first);
        ds.persist_chest_pos(second);
        assert_eq!(ds.chest_layout(2), Some(ChestWatch { first, second: Some(second) }));
        assert_eq!(ds.chest_viewers_of(second).len(), 2);
        // 破坏 second 半身：其内容被取出、两名观看者都被关窗（观看关系清除）。
        let (stacks, closed) = ds.take_chest_contents(second);
        assert_eq!(stacks, vec![(51, 7)]);
        let mut closed_sorted = closed.clone();
        closed_sorted.sort_unstable();
        assert_eq!(closed_sorted, vec![1, 2]);
        assert!(ds.chest_layout(1).is_none() && ds.chest_layout(2).is_none());
        // 另一半 first 内容保留（内存 + 重开认领 redb 都是同一份）。
        assert_eq!(ds.chest_session_at(first).unwrap().slots[0], Some((50, 5)));
        ds.chest.lock().unwrap_or_else(|p| p.into_inner()).clear();
        ds.open_chest(3, first.0, first.1, first.2);
        assert_eq!(ds.chest_session(3).unwrap().slots[0], Some((50, 5)), "survivor reloads from its own key");
        // 被破坏半身快照已删：重开为空箱（不会复活已破坏箱的内容）。
        ds.open_chest(4, second.0, second.1, second.2);
        assert_eq!(ds.chest_session(4).unwrap().slots[26], None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn campfire_take_race_only_one_wins() {
        let ds = mem();
        ds.load_inventory(1, "RaceA");
        ds.load_inventory(2, "RaceB");
        ds.load_inventory(3, "RaceC");
        ds.open_campfire(1, 5, 64, 5);
        ds.open_campfire(2, 5, 64, 5);
        ds.open_campfire(3, 5, 64, 5);
        ds.with_campfire(1, |s| {
            s.slots[0] = Some((60, 1, -1));
        });
        // 三连接同时取同一格：原子 take，恰好一个成功。
        let wins = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        std::thread::scope(|scope| {
            for conn in [1u64, 2, 3] {
                let ds_ref = &ds;
                let wins = wins.clone();
                scope.spawn(move || {
                    let took = ds_ref.with_campfire(conn, |s| s.slots[0].take().is_some()).unwrap_or(false);
                    if took {
                        wins.fetch_add(1, Ordering::SeqCst);
                    }
                });
            }
        });
        assert_eq!(wins.load(Ordering::SeqCst), 1, "exactly one take must win");
        assert_eq!(ds.campfire_session(1).unwrap().slots[0], None);
    }

    #[test]
    fn mem_mode_stays_memory_only() {
        let ds = mem();
        ds.load_inventory(1, "MemP70");
        ds.open_stone(1, 1, 64, 1);
        ds.with_stone(1, |s| s.input = Some((5, 1)));
        ds.unload_inventory(1, "MemP70");
        ds.load_inventory(2, "MemP70");
        assert!(ds.stone_session(2).is_none(), "legacy store keeps memory-only MVP");
    }

    /// P77：断线 sidecar 收回背包保留类型（光标瓶 + sidecar 同物 -> 进包带 holder）。
    #[test]
    fn p77_sidecar_stow_preserves_holder_on_unload() {
        let (ds, dir) = redb();
        let uuid = "550e8400-e29b-41d4-a716-4466554400p7";
        ds.load_inventory_with_uuid(7, "SidecarP77", uuid);
        ds.open_brew(7, 0, 64, 0);
        let potion = mc_world::drops::ITEM_POTION;
        let awkward = mc_world::brewing::potion_index("minecraft:awkward").unwrap();
        let holder = mc_world::brewing::potion_holder_id(awkward);
        // 光标 awkward x1 + sidecar 同物（取瓶后状态）。
        ds.with_inventory(7, |inv| { inv.set_cursor(Some((potion, 1))); });
        ds.with_brew(7, |s| { s.cursor_potion = Some((potion, awkward)); });
        ds.unload_inventory(7, "SidecarP77");
        // 重进读盘：背包有 awkward 瓶（holder 保留），不断会话。
        ds.load_inventory_with_uuid(8, "SidecarP77", uuid);
        let found = (9..=45).filter_map(|i| ds.with_inventory(8, |inv| inv.get_with_potion(i)).flatten())
            .any(|(id, c, pot)| id == potion && c == 1 && pot == Some(holder));
        assert!(found, "sidecar holder must survive unload into backpack");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// P113：附魔快照 codec 往返（输入组件保真、空输入占位对齐、坏 count 拒绝）。
    #[test]
    fn enchant_codec_roundtrip_preserves_components_power_selected() {
        use mc_protocol::packets::ComponentEntry;
        let mut input = mc_world::inventory_components::StackWithComponents {
            item_id: mc_world::tools::PICKAXES[3].item_id,
            count: 2,
            potion: None,
            components: vec![
                ComponentEntry::enchantments(vec![(mc_world::enchanting::FORTUNE_HOLDER, 2)]),
                ComponentEntry::damage(7),
            ],
            removed: Vec::new(),
        };
        assert!(mc_world::enchanting::write_enchantment(
            &mut input,
            mc_world::enchanting::UNBREAKING_HOLDER,
            3
        ));
        let s = EnchantSession {
            x: 1,
            y: 64,
            z: -2,
            input: Some(input.clone()),
            lapis: Some((mc_world::enchanting::LAPIS_ITEM_ID, 5)),
            power: 12,
            selected: Some(2),
            last_data: Some([1, 2, 3, 777, 13, 34, 13, 2, 1, 3]),
        };
        let d = decode_enchant(&encode_enchant(&s, 42)).expect("roundtrip");
        assert_eq!((d.x, d.y, d.z), (1, 64, -2));
        assert_eq!(d.input, Some(input), "input stack incl. components must survive");
        assert_eq!(d.lapis, s.lapis);
        assert_eq!((d.power, d.selected), (12, Some(2)));
        assert_eq!(d.last_data, None, "P118: synced container data must not persist");
        // 空输入 + 无选行往返。
        let empty = EnchantSession { x: 0, y: 64, z: 0, input: None, lapis: Some((1014, 1)), power: 0, selected: None, last_data: None };
        let d2 = decode_enchant(&encode_enchant(&empty, 1)).expect("empty roundtrip");
        assert_eq!((d2.input, d2.selected), (None, None));
        // 截断拒绝。
        assert!(decode_enchant(&encode_enchant(&s, 42)[..8]).is_none());
    }

    /// P113：附魔会话断线落 `enchant|` 快照、重进恢复；空会话不留僵尸快照。
    #[test]
    fn enchant_session_survives_disconnect_and_reconnect() {
        let (ds, dir) = redb();
        let uuid = "550e8400-e29b-41d4-a716-4466554400e1";
        ds.load_inventory_with_uuid(7, "EnchantPersist", uuid);
        ds.open_enchant_with_power(7, 3, 64, 3, Some(9));
        let pick = mc_world::tools::PICKAXES[3].item_id;
        let mut stack = mc_world::inventory_components::StackWithComponents {
            item_id: pick,
            count: 1,
            potion: None,
            components: vec![mc_protocol::packets::ComponentEntry::damage(11)],
            removed: Vec::new(),
        };
        mc_world::enchanting::write_enchantment(&mut stack, mc_world::enchanting::FORTUNE_HOLDER, 2);
        ds.with_enchant(7, |s| {
            s.input = Some(stack.clone());
            s.lapis = Some((mc_world::enchanting::LAPIS_ITEM_ID, 4));
            s.selected = Some(1);
        });
        ds.unload_inventory(7, "EnchantPersist");
        assert!(ds.enchant_session(7).is_none(), "memory session must be released on unload");
        // 新连接同 UUID 重进恢复；同坐标重开保留。
        ds.load_inventory_with_uuid(8, "EnchantPersist", uuid);
        let restored = ds.enchant_session(8).expect("enchant session must restore");
        assert_eq!(restored.input, Some(stack.clone()));
        assert_eq!(restored.lapis, Some((mc_world::enchanting::LAPIS_ITEM_ID, 4)));
        assert_eq!((restored.power, restored.selected), (9, Some(1)));
        ds.open_enchant(8, 3, 64, 3);
        assert_eq!(ds.enchant_session(8).unwrap().input, Some(stack.clone()));
        // 跨格开新台：旧坐标快照仍在（换窗先落旧盘），新会话为空。
        ds.open_enchant(8, 9, 64, 9);
        let cur = ds.enchant_session(8).unwrap();
        assert!(cur.input.is_none() && cur.lapis.is_none() && cur.selected.is_none());
        ds.unload_inventory(8, "EnchantPersist");
        // 空新会话断线不覆盖旧坐标快照：原 UUID 在旧坐标仍可恢复最近一条。
        ds.load_inventory_with_uuid(9, "EnchantPersist", uuid);
        let again = ds.enchant_session(9).expect("old pos snapshot must remain latest non-empty");
        assert_eq!(again.input, Some(stack));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// P127：铁砧快照 codec 往返（双槽组件保真、空槽占位对齐、坏 count 拒绝）。
    #[test]
    fn anvil_codec_roundtrip_preserves_both_stacks() {
        use mc_protocol::packets::ComponentEntry;
        let mut left = mc_world::inventory_components::StackWithComponents {
            item_id: mc_world::tools::PICKAXES[3].item_id,
            count: 1,
            potion: None,
            components: vec![ComponentEntry::damage(50)],
            removed: Vec::new(),
        };
        mc_world::enchanting::write_enchantment(
            &mut left,
            mc_world::enchanting::FORTUNE_HOLDER,
            2,
        );
        let right = mc_world::inventory_components::StackWithComponents {
            item_id: mc_world::tools::PICKAXES[3].item_id,
            count: 1,
            potion: None,
            components: vec![ComponentEntry::damage(90)],
            removed: vec![14],
        };
        let s = AnvilSession { x: 5, y: 64, z: -3, input: Some(left.clone()), additional: Some(right.clone()) };
        let d = decode_anvil(&encode_anvil(&s, 42)).expect("roundtrip");
        assert_eq!((d.x, d.y, d.z), (5, 64, -3));
        assert_eq!(d.input, Some(left), "left stack incl. components must survive");
        assert_eq!(d.additional, Some(right.clone()), "right stack incl. removed must survive");
        // 空槽往返（9 字节占位对齐）。
        let e = AnvilSession { x: 0, y: 64, z: 0, input: None, additional: Some(right.clone()) };
        let d2 = decode_anvil(&encode_anvil(&e, 1)).expect("empty-left roundtrip");
        assert_eq!((d2.input, d2.additional), (None, Some(right)));
        // 截断（在首槽中段）拒绝。
        assert!(decode_anvil(&encode_anvil(&s, 42)[..12]).is_none());
        // 版本不对拒绝。
        let mut bad = encode_anvil(&s, 42);
        bad[0] = 0x7F;
        assert!(decode_anvil(&bad).is_none());
    }

    /// P127：铁砧会话断线落 `anvil|` 快照、重进恢复；同坐标右键保留；
    /// 跨格开新砧不覆盖旧坐标快照（与 enchant 同口径）。
    #[test]
    fn anvil_session_survives_disconnect_and_reconnect() {
        let (ds, dir) = redb();
        let uuid = "550e8400-e29b-41d4-a716-4466554400a1";
        ds.load_inventory_with_uuid(7, "AnvilPersist", uuid);
        ds.open_anvil(7, 4, 64, 4);
        let pick = mc_world::tools::PICKAXES[3].item_id;
        let mk = |dmg: i32| mc_world::inventory_components::StackWithComponents {
            item_id: pick,
            count: 1,
            potion: None,
            components: vec![mc_protocol::packets::ComponentEntry::damage(dmg)],
            removed: Vec::new(),
        };
        ds.with_anvil(7, |s| {
            s.input = Some(mk(50));
            s.additional = Some(mk(90));
        });
        ds.unload_inventory(7, "AnvilPersist");
        assert!(ds.anvil_session(7).is_none(), "memory session must be released on unload");
        ds.load_inventory_with_uuid(8, "AnvilPersist", uuid);
        let restored = ds.anvil_session(8).expect("anvil session must restore");
        assert_eq!(restored.input, Some(mk(50)));
        assert_eq!(restored.additional, Some(mk(90)));
        ds.open_anvil(8, 4, 64, 4);
        assert_eq!(ds.anvil_session(8).unwrap().input, Some(mk(50)), "same pos reopen keeps slots");
        ds.open_anvil(8, 9, 64, 9);
        let cur = ds.anvil_session(8).unwrap();
        assert!(cur.input.is_none() && cur.additional.is_none(), "cross-pos open starts empty");
        ds.unload_inventory(8, "AnvilPersist");
        ds.load_inventory_with_uuid(9, "AnvilPersist", uuid);
        let again = ds.anvil_session(9).expect("old pos snapshot must remain latest non-empty");
        assert_eq!(again.input, Some(mk(50)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// P113：legacy 内存模式下附魔会话断线即丢（与 stone 同口径，不落盘）。
    #[test]
    fn enchant_mem_mode_stays_memory_only() {
        let ds = mem();
        ds.load_inventory(1, "EnchantMem");
        ds.open_enchant(1, 1, 64, 1);
        ds.with_enchant(1, |s| s.lapis = Some((mc_world::enchanting::LAPIS_ITEM_ID, 2)));
        ds.unload_inventory(1, "EnchantMem");
        ds.load_inventory(2, "EnchantMem");
        assert!(ds.enchant_session(2).is_none(), "legacy store keeps memory-only MVP");
    }
}
