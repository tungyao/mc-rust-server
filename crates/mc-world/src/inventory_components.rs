//! inventory_components: P100 通用组件保真扩展（与 `inventory.rs`/`inventory_potion.rs` 同体）。
//! 只做存储/搬运/合并口径，不实现耐久/附魔玩法（P105/P106 用本文件的读写 API）。
//! 不变量：`slot_components`/`slot_removed` 只对非空槽有意义（空槽读出恒空）；
//! 朴素 potion(53) 仍走 `slot_potions`，`components` 中出现 53 仅限非朴素 Raw（delimited 入口）。

use mc_protocol::packets::{ComponentEntry, Slot};
use std::io::Read;

use super::inventory::{
    PlayerInventory, HOTBAR_END, HOTBAR_START, MAIN_END, MAIN_START, SLOT_COUNT,
};
use crate::items::MAX_STACK;

/// 一栈全量（id + count + potion + 其余组件 + removed）。网络/掉落/存档新路径用此型传递。
#[derive(Debug, Clone, PartialEq)]
pub struct StackWithComponents {
    pub item_id: i32,
    pub count: i32,
    pub potion: Option<u32>,
    pub components: Vec<ComponentEntry>,
    pub removed: Vec<i32>,
}

impl StackWithComponents {
    /// damage 当前值（经协议 Slot 口径，含 Raw 解析）。
    pub fn damage(&self) -> Option<i32> {
        self.to_protocol_slot().damage()
    }
    /// max_damage 当前值（客户端原型自带时优先于工具类型表）。
    pub fn max_damage(&self) -> Option<i32> {
        self.to_protocol_slot().max_damage()
    }
    /// P105：写 damage 组件（None=删除该条），其余组件/removed 保序。
    pub fn set_damage(&mut self, damage: Option<i32>) {
        let mut slot = self.to_protocol_slot();
        slot.set_damage(damage);
        self.components = slot.components;
        self.removed = slot.removed;
    }
    /// enchantments 当前表（经协议 Slot 口径）。
    pub fn enchantments(&self) -> Option<Vec<(i32, i32)>> {
        self.to_protocol_slot().enchantments()
    }
    pub fn to_protocol_slot(&self) -> Slot {
        Slot {
            components: self.components.clone(),
            removed: self.removed.clone(),
            count: self.count,
            item_id: self.item_id,
            potion: self.potion,
        }
    }
}

/// 消毒组件表：负 type_id 丢弃；potion 已在位（Some）时丢弃 added 中的 53 条目
/// （避免与朴素字段双发同一类型）；removed 负号丢弃。顺序保持原样。
pub fn sanitize_stack_components(
    potion: Option<u32>,
    added: Vec<ComponentEntry>,
    removed: Vec<i32>,
) -> (Vec<ComponentEntry>, Vec<i32>) {
    let added = added
        .into_iter()
        .filter(|e| e.type_id >= 0 && !(potion.is_some() && e.type_id == 53))
        .collect();
    let removed = removed.into_iter().filter(|r| *r >= 0).collect();
    (added, removed)
}

/// 存档组件块编码（legacy .dat v6 条目尾与 redb players v5 条目共用同一字节形）：
/// added 条数 u16 BE + 每条 [type_id i32 BE + 载荷长 u32 BE + 载荷字节] +
/// removed 条数 u16 BE + 每项 i32 BE。载荷字节 = 协议规范编码（`ComponentValue`）。
pub fn encode_components_block(out: &mut Vec<u8>, added: &[ComponentEntry], removed: &[i32]) {
    out.extend_from_slice(&(added.len() as u16).to_be_bytes());
    for e in added {
        out.extend_from_slice(&e.type_id.to_be_bytes());
        let payload = e.value.encode_payload_to_vec();
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(&payload);
    }
    out.extend_from_slice(&(removed.len() as u16).to_be_bytes());
    for r in removed {
        out.extend_from_slice(&r.to_be_bytes());
    }
}

fn entry_from_stored(type_id: i32, payload: &[u8]) -> ComponentEntry {
    // 存储里就是规范载荷：能结构化解出则结构化（读回与 protocol 栈相等），否则 Raw 原样。
    ComponentEntry::from_payload_bytes(type_id, payload)
}

/// 从字节切片读组件块（redb 记录用，`off` 前进；越界/截断 Err 字符串由调用方包成存档错误）。
pub fn decode_components_block(
    buf: &[u8],
    off: &mut usize,
) -> Result<(Vec<ComponentEntry>, Vec<i32>), String> {
    let take = |off: &mut usize, n: usize| -> Result<Vec<u8>, String> {
        if buf.len() < *off + n {
            return Err("components block truncated".into());
        }
        let v = buf[*off..*off + n].to_vec();
        *off += n;
        Ok(v)
    };
    let ac = u16::from_be_bytes(take(off, 2)?.try_into().unwrap()) as usize;
    if ac > 256 {
        return Err(format!("too many stored components {ac}"));
    }
    let mut added = Vec::with_capacity(ac);
    for _ in 0..ac {
        let ty = i32::from_be_bytes(take(off, 4)?.try_into().unwrap());
        let len = u32::from_be_bytes(take(off, 4)?.try_into().unwrap()) as usize;
        let payload = take(off, len)?;
        if ty < 0 {
            return Err(format!("negative stored component type {ty}"));
        }
        added.push(entry_from_stored(ty, &payload));
    }
    let rc = u16::from_be_bytes(take(off, 2)?.try_into().unwrap()) as usize;
    if rc > 256 {
        return Err(format!("too many stored removed components {rc}"));
    }
    let mut removed = Vec::with_capacity(rc);
    for _ in 0..rc {
        let r = i32::from_be_bytes(take(off, 4)?.try_into().unwrap());
        if r < 0 {
            return Err(format!("negative stored removed component {r}"));
        }
        removed.push(r);
    }
    Ok((added, removed))
}

/// 从流读组件块（legacy .dat 用）。
pub fn read_components_block<R: Read>(
    r: &mut R,
) -> std::io::Result<(Vec<ComponentEntry>, Vec<i32>)> {
    let mut h = [0u8; 2];
    r.read_exact(&mut h)?;
    let ac = u16::from_be_bytes(h) as usize;
    if ac > 256 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("组件条数 {ac} 过大"),
        ));
    }
    let mut added = Vec::with_capacity(ac);
    for _ in 0..ac {
        let mut t4 = [0u8; 4];
        r.read_exact(&mut t4)?;
        let ty = i32::from_be_bytes(t4);
        r.read_exact(&mut t4)?;
        let len = u32::from_be_bytes(t4) as usize;
        if len > 1_048_576 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("组件载荷长 {len} 过大"),
            ));
        }
        let mut payload = vec![0u8; len];
        r.read_exact(&mut payload)?;
        if ty < 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("负组件类型 {ty}"),
            ));
        }
        added.push(entry_from_stored(ty, &payload));
    }
    r.read_exact(&mut h)?;
    let rc = u16::from_be_bytes(h) as usize;
    if rc > 256 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("移除组件条数 {rc} 过大"),
        ));
    }
    let mut removed = Vec::with_capacity(rc);
    for _ in 0..rc {
        let mut t4 = [0u8; 4];
        r.read_exact(&mut t4)?;
        removed.push(i32::from_be_bytes(t4));
    }
    Ok((added, removed))
}

impl PlayerInventory {
    /// 组件消毒（与 `sanitized_potion` 同口径的 associated 入口；potion 先消毒）。
    pub fn sanitized_stack_components(
        item_id: i32,
        potion: Option<u32>,
        added: Vec<ComponentEntry>,
        removed: Vec<i32>,
    ) -> (Vec<ComponentEntry>, Vec<i32>) {
        let pot = Self::sanitized_potion(item_id, potion);
        sanitize_stack_components(pot, added, removed)
    }

    /// 内部：某槽组件表（空槽恒空；不克隆调用方另见 `components_at`）。
    pub(crate) fn slot_patch(&self, idx: usize) -> (Vec<ComponentEntry>, Vec<i32>) {
        if self.slots.get(idx).copied().flatten().is_none() {
            return (Vec::new(), Vec::new());
        }
        (
            self.slot_components[idx].clone(),
            self.slot_removed[idx].clone(),
        )
    }

    /// 清某槽组件（与 `slot_potions[idx]=None` 配对用；空槽化/覆盖时调用）。
    pub(crate) fn clear_slot_components(&mut self, idx: usize) {
        if idx < SLOT_COUNT {
            self.slot_components[idx].clear();
            self.slot_removed[idx].clear();
        }
    }

    /// 某槽组件克隆（空槽/越界 = 空表）。
    pub fn components_at(&self, idx: usize) -> (Vec<ComponentEntry>, Vec<i32>) {
        self.slot_patch(idx)
    }

    /// 光标其余组件（光标为空时恒空）。
    pub fn cursor_patch(&self) -> (Vec<ComponentEntry>, Vec<i32>) {
        if self.cursor.is_none() {
            return (Vec::new(), Vec::new());
        }
        (self.cursor_components.clone(), self.cursor_removed.clone())
    }

    /// 带组件读整栈（None = 空槽）。
    pub fn get_with_components(&self, idx: usize) -> Option<StackWithComponents> {
        let (id, c) = self.get(idx)?;
        let (components, removed) = self.slot_patch(idx);
        Some(StackWithComponents {
            item_id: id,
            count: c,
            potion: self.potion_at(idx),
            components,
            removed,
        })
    }

    /// 带组件直接写入（读盘/测试/掉落收回用；消毒后存）。
    pub fn set_slot_with_components(
        &mut self,
        idx: usize,
        stack: Option<StackWithComponents>,
    ) -> bool {
        if idx >= SLOT_COUNT {
            return false;
        }
        match stack {
            None => {
                self.slots[idx] = None;
                self.slot_potions[idx] = None;
                self.slot_components[idx].clear();
                self.slot_removed[idx].clear();
            }
            Some(s) => {
                let pot = Self::sanitized_potion(s.item_id, s.potion);
                let (added, removed) = sanitize_stack_components(pot, s.components, s.removed);
                self.slots[idx] = Some((s.item_id, s.count));
                self.slot_potions[idx] = pot;
                self.slot_components[idx] = added;
                self.slot_removed[idx] = removed;
            }
        }
        true
    }

    /// 手持整栈（含组件）。
    pub fn held_with_components(&self) -> Option<StackWithComponents> {
        self.get_with_components(self.selected_slot_index())
    }

    /// 光标整栈（None = 空光标）。
    pub fn cursor_with_components(&self) -> Option<StackWithComponents> {
        let (id, c) = self.cursor?;
        let (components, removed) = self.cursor_patch();
        Some(StackWithComponents {
            item_id: id,
            count: c,
            potion: self.cursor_potion(),
            components,
            removed,
        })
    }

    /// 直接设置光标整栈（消毒后存；None 清空）。
    pub fn set_cursor_with_components(&mut self, stack: Option<StackWithComponents>) {
        match stack {
            None => {
                self.cursor = None;
                self.cursor_potion = None;
                self.cursor_components.clear();
                self.cursor_removed.clear();
            }
            Some(s) => {
                let pot = Self::sanitized_potion(s.item_id, s.potion);
                let (added, removed) = sanitize_stack_components(pot, s.components, s.removed);
                self.cursor = Some((s.item_id, s.count));
                self.cursor_potion = pot;
                self.cursor_components = added;
                self.cursor_removed = removed;
            }
        }
    }

    /// 带组件容量预估（仅同 id + 同 potion + 同组件表可合并）。
    pub fn free_slots_for_with_components(
        &self,
        item_id: i32,
        potion: Option<u32>,
        components: &[ComponentEntry],
        removed: &[i32],
        limit: i32,
    ) -> i32 {
        let want_pot = Self::sanitized_potion(item_id, potion);
        let (want_add, want_rm) =
            sanitize_stack_components(want_pot, components.to_vec(), removed.to_vec());
        let mut room = 0;
        for idx in (MAIN_START..=MAIN_END).chain(HOTBAR_START..=HOTBAR_END) {
            match self.slots[idx] {
                Some((id, _))
                    if id == item_id
                        && self.slot_potions[idx] == want_pot
                        && self.slot_components[idx] == want_add
                        && self.slot_removed[idx] == want_rm =>
                {
                    room += MAX_STACK - self.slots[idx].unwrap().1;
                }
                None => room += MAX_STACK,
                _ => {}
            }
            if room >= limit {
                return room;
            }
        }
        if self.slots[45].is_none() {
            room += MAX_STACK;
        }
        room
    }

    /// 带组件拾取入库（同 id + 同 potion + 同组件表才合并；与 potion 版同槽序）。
    pub fn add_item_with_components(
        &mut self,
        item_id: i32,
        mut count: i32,
        potion: Option<u32>,
        components: &[ComponentEntry],
        removed: &[i32],
    ) -> i32 {
        let want_pot = Self::sanitized_potion(item_id, potion);
        let (want_add, want_rm) =
            sanitize_stack_components(want_pot, components.to_vec(), removed.to_vec());
        for idx in (MAIN_START..=MAIN_END).chain(HOTBAR_START..=HOTBAR_END) {
            if count <= 0 {
                break;
            }
            if let Some((id, c)) = self.slots[idx] {
                if id == item_id
                    && c < MAX_STACK
                    && self.slot_potions[idx] == want_pot
                    && self.slot_components[idx] == want_add
                    && self.slot_removed[idx] == want_rm
                {
                    let take = (MAX_STACK - c).min(count);
                    self.slots[idx] = Some((id, c + take));
                    count -= take;
                }
            }
        }
        for idx in (HOTBAR_START..=HOTBAR_END)
            .chain(MAIN_START..=MAIN_END)
            .chain([45].into_iter())
        {
            if count <= 0 {
                break;
            }
            if self.slots[idx].is_none() {
                let take = MAX_STACK.min(count);
                self.slots[idx] = Some((item_id, take));
                self.slot_potions[idx] = want_pot;
                self.slot_components[idx] = want_add.clone();
                self.slot_removed[idx] = want_rm.clone();
                count -= take;
            }
        }
        count
    }

    /// 带组件扔手持（返回整栈快照）。
    pub fn throw_held_with_components(&mut self, all: bool) -> Option<StackWithComponents> {
        let idx = self.selected_slot_index();
        let (id, c) = self.slots[idx]?;
        let snap = self.get_with_components(idx)?;
        if all || c <= 1 {
            self.set_slot_with_components(idx, None);
            Some(snap)
        } else {
            self.slots[idx] = Some((id, c - 1));
            Some(StackWithComponents { count: 1, ..snap })
        }
    }

    /// 带组件背包 Q 扔（窗口 0 槽号口径，与 potion 版一致）。
    pub fn throw_from_slot_with_components(
        &mut self,
        slot: i16,
        button: i8,
    ) -> Option<StackWithComponents> {
        let idx = if (5..=8).contains(&slot) || (9..=45).contains(&slot) {
            slot as usize
        } else {
            return None;
        };
        self.throw_from_index_with_components(idx, button)
    }

    /// 带组件按下标扔（与 potion 版同口径：光标须空）。
    pub fn throw_from_index_with_components(
        &mut self,
        idx: usize,
        button: i8,
    ) -> Option<StackWithComponents> {
        if self.cursor.is_some() || idx >= SLOT_COUNT {
            return None;
        }
        let (id, c) = self.slots[idx]?;
        let snap = self.get_with_components(idx)?;
        match button {
            0 => {
                if c <= 1 {
                    self.set_slot_with_components(idx, None);
                    Some(snap)
                } else {
                    self.slots[idx] = Some((id, c - 1));
                    Some(StackWithComponents { count: 1, ..snap })
                }
            }
            1 => {
                self.set_slot_with_components(idx, None);
                Some(snap)
            }
            _ => None,
        }
    }

    /// 带组件拖拽分配纯函数（与 potion 版同口径，资格比较加组件表）。
    pub fn drag_split_with_components(
        want: &StackWithComponents,
        left: bool,
        cur: &[Option<StackWithComponents>],
    ) -> Option<(Vec<i32>, i32)> {
        let StackWithComponents {
            item_id: id,
            count: total,
            potion,
            components,
            removed,
        } = want;
        if *total <= 0 || cur.is_empty() {
            return None;
        }
        let want_pot = Self::sanitized_potion(*id, *potion);
        let (want_add, want_rm) =
            sanitize_stack_components(want_pot, components.clone(), removed.clone());
        let elig: Vec<bool> = cur
            .iter()
            .map(|s| match s {
                None => true,
                Some(b)
                    if b.item_id == *id
                        && b.count < MAX_STACK
                        && Self::sanitized_potion(b.item_id, b.potion) == want_pot
                        && sanitize_stack_components(
                            want_pot,
                            b.components.clone(),
                            b.removed.clone(),
                        ) == (want_add.clone(), want_rm.clone()) =>
                {
                    true
                }
                _ => false,
            })
            .collect();
        if !elig.iter().any(|&e| e) {
            return None;
        }
        let mut takes = vec![0; cur.len()];
        let mut rest = *total;
        if left {
            let per = *total / elig.iter().filter(|&&e| e).count() as i32;
            if per <= 0 {
                return None;
            }
            for (i, s) in cur.iter().enumerate() {
                if !elig[i] || rest <= 0 {
                    continue;
                }
                let room = match s {
                    None => MAX_STACK,
                    Some(b) => MAX_STACK - b.count,
                };
                let take = per.min(room).min(rest);
                takes[i] = take;
                rest -= take;
            }
        } else {
            for (i, _) in cur.iter().enumerate() {
                if !elig[i] || rest <= 0 {
                    continue;
                }
                takes[i] = 1;
                rest -= 1;
            }
        }
        Some((takes, rest))
    }

    /// 带组件拖拽落子（窗口 0 口径 1..=4|9..=45，与 potion 版一致）。
    pub fn apply_drag_end_with_components(
        &mut self,
        cursor: &mut Option<StackWithComponents>,
        left: bool,
        slots: &[i16],
    ) -> bool {
        let Some(want) = cursor.clone() else {
            return false;
        };
        let mut idxs: Vec<usize> = Vec::with_capacity(slots.len());
        for s in slots {
            let idx = match *s {
                1..=4 | 9..=45 => *s as usize,
                _ => return false,
            };
            if !idxs.contains(&idx) {
                idxs.push(idx);
            }
        }
        let cur: Vec<Option<StackWithComponents>> =
            idxs.iter().map(|&i| self.get_with_components(i)).collect();
        let Some((takes, rest)) = Self::drag_split_with_components(&want, left, &cur) else {
            return false;
        };
        let pot = Self::sanitized_potion(want.item_id, want.potion);
        let (added, removed) =
            sanitize_stack_components(pot, want.components.clone(), want.removed.clone());
        for (k, &i) in idxs.iter().enumerate() {
            let take = takes[k];
            if take <= 0 {
                continue;
            }
            match self.slots[i] {
                Some((_, c)) => {
                    self.slots[i] = Some((want.item_id, c + take));
                }
                None => {
                    self.slots[i] = Some((want.item_id, take));
                    self.slot_potions[i] = pot;
                    self.slot_components[i] = added.clone();
                    self.slot_removed[i] = removed.clone();
                }
            }
        }
        *cursor = if rest > 0 {
            Some(StackWithComponents {
                count: rest,
                ..want
            })
        } else {
            None
        };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::PlayerInventory;
    use mc_protocol::packets::ComponentEntry;

    fn sword_with_damage(dmg: i32) -> StackWithComponents {
        StackWithComponents {
            item_id: 55,
            count: 1,
            potion: None,
            components: vec![ComponentEntry::damage(dmg)],
            removed: Vec::new(),
        }
    }

    #[test]
    fn p100_dat_v6_roundtrip_components_and_v5_compat() {
        let dir = std::env::temp_dir().join(format!("mc-p100-inv-{}-rt", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut inv = PlayerInventory::new();
        let mut s = sword_with_damage(37);
        s.count = 1;
        s.components
            .push(ComponentEntry::enchantments(vec![(3, 2)]));
        assert!(inv.set_slot_with_components(36, Some(s.clone())));
        inv.set_slot_with_components(
            9,
            Some(StackWithComponents {
                item_id: crate::drops::ITEM_POTION,
                count: 2,
                potion: Some(3),
                components: Vec::new(),
                removed: Vec::new(),
            }),
        );
        inv.save_to_dir(&dir, "p100", 77).unwrap();
        // 文件头版本 byte = 6。
        let raw = std::fs::read(PlayerInventory::save_path(&dir, "p100", 77)).unwrap();
        assert_eq!(raw[4], 6, "legacy .dat must encode v6");
        let (back, is_new) = PlayerInventory::load_from_dir(&dir, "p100", 77).unwrap();
        assert!(!is_new);
        assert_eq!(
            back.get_with_components(36),
            Some(s),
            "damage+enchantments must survive v6"
        );
        assert_eq!(back.potion_at(9), Some(3));
        assert_eq!(back.components_at(36).0.len(), 2);
        // 发包：槽 36 带 damage/enchantments。
        let slot = back.protocol_slot(36);
        assert_eq!(slot.damage(), Some(37));
        assert_eq!(slot.enchantments(), Some(vec![(3, 2)]));
        // v5 旧档手写（条目带 potion 标志、无组件块 + v4 尾）仍可读，通用组件为空。
        let mut v5 = b"P18I".to_vec();
        v5.push(5);
        v5.push(0);
        v5.extend_from_slice(&1i32.to_be_bytes());
        v5.extend_from_slice(&1u16.to_be_bytes());
        v5.push(9);
        v5.extend_from_slice(&crate::drops::ITEM_POTION.to_be_bytes());
        v5.extend_from_slice(&1i32.to_be_bytes());
        v5.push(1);
        v5.extend_from_slice(&3u32.to_be_bytes());
        v5.extend_from_slice(&0i32.to_be_bytes()); // xp
        v5.extend_from_slice(&20.0f32.to_be_bytes());
        v5.extend_from_slice(&20i32.to_be_bytes());
        v5.extend_from_slice(&5.0f32.to_be_bytes());
        v5.extend_from_slice(&0.0f32.to_be_bytes());
        v5.push(0);
        v5.push(0);
        std::fs::write(PlayerInventory::save_path(&dir, "old5", 77), &v5).unwrap();
        let (old, _) = PlayerInventory::load_from_dir(&dir, "old5", 77).unwrap();
        assert_eq!(old.potion_at(9), Some(3), "v5 potion preserved");
        assert_eq!(
            old.components_at(9),
            (Vec::new(), Vec::new()),
            "v5 has no generic components"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn p100_click_swap_merge_respect_components() {
        let mut inv = PlayerInventory::new();
        // 槽 36 damage=37 剑，左键拿光标；放空格保留；异 damage 光标与槽交换各带各表。
        inv.set_slot_with_components(36, Some(sword_with_damage(37)));
        assert!(inv.apply_click(36, 0, 0));
        assert_eq!(
            inv.cursor_with_components().unwrap().components,
            vec![ComponentEntry::damage(37)]
        );
        assert!(inv.apply_click(37, 0, 0));
        assert_eq!(
            inv.get_with_components(37).unwrap().components,
            vec![ComponentEntry::damage(37)]
        );
        inv.set_cursor_with_components(Some(sword_with_damage(10)));
        assert!(
            inv.apply_click(37, 0, 0),
            "different damage swaps, never merges"
        );
        assert_eq!(inv.get_with_components(37).unwrap().damage(), Some(10));
        assert_eq!(inv.cursor_with_components().unwrap().damage(), Some(37));
        // 同组件合并：槽 38 damage=10 x60 + 光标 damage=10 x10 → 64/6。
        let mut a = sword_with_damage(10);
        a.count = 60;
        inv.set_slot_with_components(38, Some(a));
        inv.set_cursor_with_components(Some({
            let mut b = sword_with_damage(10);
            b.count = 10;
            b
        }));
        assert!(inv.apply_click(38, 0, 0));
        assert_eq!(inv.get(38), Some((55, 64)));
        assert_eq!(inv.cursor(), Some((55, 6)));
        // 异组件不合并走交换（damage 不同）已由上覆盖；数字键交换保组件。
        inv.set_cursor_with_components(None);
        inv.clear_all();
        inv.set_slot_with_components(9, Some(sword_with_damage(5)));
        inv.set_slot_with_components(36, Some(sword_with_damage(9)));
        assert!(inv.apply_click(9, 0, 2));
        assert_eq!(inv.get_with_components(9).unwrap().damage(), Some(9));
        assert_eq!(inv.get_with_components(36).unwrap().damage(), Some(5));
    }

    #[test]
    fn p100_throw_and_pickup_add_respect_components() {
        let mut inv = PlayerInventory::new();
        inv.set_slot_with_components(36, Some(sword_with_damage(37)));
        inv.set_selected(0);
        let thrown = inv.throw_held_with_components(true).unwrap();
        assert_eq!(thrown.components, vec![ComponentEntry::damage(37)]);
        assert_eq!(inv.get(36), None);
        // 拾取入库：同组件合并、异组件另起槽。
        assert_eq!(
            inv.add_item_with_components(55, 1, None, &thrown.components, &thrown.removed),
            0
        );
        assert_eq!(
            inv.add_item_with_components(55, 1, None, &[ComponentEntry::damage(1)], &[]),
            0
        );
        assert_eq!(inv.filled_count(), 2, "different damage must not merge");
    }
}
