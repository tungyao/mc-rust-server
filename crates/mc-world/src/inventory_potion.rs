//! inventory_potion: P77 背包组分存储的扩展方法（与 `inventory.rs` 同结构）。
//! 为满足 `scripts/check_budget.sh` 2000 行软预算，P77 新增的组分 helpers 集中于此；
//! `PlayerInventory` 的字段已放宽为 `pub(crate)`，两文件同属 `mc-world` 可互访。

use super::inventory::PlayerInventory;
use super::inventory::{MAIN_END, MAIN_START, SLOT_COUNT};
use crate::items::MAX_STACK;

impl PlayerInventory {
    /// P77：组分消毒（仅三种药水瓶保留 holder，其它一律 None）。
    pub fn sanitized_potion(item_id: i32, potion: Option<u32>) -> Option<u32> {
        if crate::brewing::carries_potion_contents(item_id) {
            potion
        } else {
            None
        }
    }

    /// P77：光标组分（仅光标为三种药水瓶且 sidecar 同物时有效）。
    pub fn cursor_potion(&self) -> Option<u32> {
        match self.cursor {
            Some((id, _)) if crate::brewing::carries_potion_contents(id) => self.cursor_potion,
            _ => None,
        }
    }

    /// P77：光标全量（含组分）。
    pub fn cursor_with_potion(&self) -> Option<(i32, i32, Option<u32>)> {
        self.cursor.map(|(id, c)| (id, c, self.cursor_potion()))
    }

    /// P77：直接设置光标全量（含组分；非载体一律存 None）。
    pub fn set_cursor_with_potion(&mut self, stack: Option<(i32, i32, Option<u32>)>) {
        match stack {
            None => {
                self.cursor = None;
                self.cursor_potion = None;
                self.cursor_components.clear();
                self.cursor_removed.clear();
            }
            Some((id, c, pot)) => {
                self.cursor = Some((id, c));
                self.cursor_potion = Self::sanitized_potion(id, pot);
                self.cursor_components.clear();
                self.cursor_removed.clear();
            }
        }
    }

    /// P77：带组分的读（`None` = 空槽；`Some((id,count,pot))` 中 pot 仅载体有效）。
    pub fn get_with_potion(&self, idx: usize) -> Option<(i32, i32, Option<u32>)> {
        let (id, c) = self.get(idx)?;
        Some((id, c, self.potion_at(idx)))
    }

    /// P77：指定槽的组分（空槽/非载体/无组分一律 None）。
    pub fn potion_at(&self, idx: usize) -> Option<u32> {
        let (id, _) = self.slots.get(idx).copied().flatten()?;
        if !crate::brewing::carries_potion_contents(id) {
            return None;
        }
        self.slot_potions.get(idx).copied().flatten()
    }

    /// P77：带组分的直接写入（读盘/测试用；非载体一律存 None）。
    pub fn set_slot_with_potion(
        &mut self,
        idx: usize,
        stack: Option<(i32, i32, Option<u32>)>,
    ) -> bool {
        if idx >= SLOT_COUNT {
            return false;
        }
        match stack {
            None => {
                self.slots[idx] = None;
                self.slot_potions[idx] = None;
                self.clear_slot_components(idx);
            }
            Some((id, c, pot)) => {
                self.slots[idx] = Some((id, c));
                self.slot_potions[idx] = Self::sanitized_potion(id, pot);
                self.clear_slot_components(idx);
            }
        }
        true
    }

    /// P77：手持全量（含组分）。
    pub fn held_with_potion(&self) -> Option<(i32, i32, Option<u32>)> {
        self.get_with_potion(self.selected_slot_index())
    }

    /// P77：带组分的容量预估（仅同类型可合并；非载体 pot 恒 None）。
    pub fn free_slots_for_with_potion(&self, item_id: i32, potion: Option<u32>, limit: i32) -> i32 {
        let want = Self::sanitized_potion(item_id, potion);
        let mut room = 0;
        for idx in (MAIN_START..=MAIN_END)
            .chain(super::inventory::HOTBAR_START..=super::inventory::HOTBAR_END)
        {
            match self.slots[idx] {
                Some((id, _)) if id == item_id && self.slot_potions[idx] == want => {
                    room += MAX_STACK - self.slots[idx].unwrap().1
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

    /// P77：带组分的拾取入库（仅同 id + 同 holder 可合并；不同类型另起槽）。
    pub fn add_item_with_potion(
        &mut self,
        item_id: i32,
        mut count: i32,
        potion: Option<u32>,
    ) -> i32 {
        let want = Self::sanitized_potion(item_id, potion);
        for idx in (MAIN_START..=MAIN_END)
            .chain(super::inventory::HOTBAR_START..=super::inventory::HOTBAR_END)
        {
            if count <= 0 {
                break;
            }
            if let Some((id, c)) = self.slots[idx] {
                if id == item_id && c < MAX_STACK && self.slot_potions[idx] == want {
                    let take = (MAX_STACK - c).min(count);
                    self.slots[idx] = Some((id, c + take));
                    count -= take;
                }
            }
        }
        for idx in (super::inventory::HOTBAR_START..=super::inventory::HOTBAR_END)
            .chain(MAIN_START..=MAIN_END)
            .chain([45].into_iter())
        {
            if count <= 0 {
                break;
            }
            if self.slots[idx].is_none() {
                let take = MAX_STACK.min(count);
                self.slots[idx] = Some((item_id, take));
                self.slot_potions[idx] = want;
                self.clear_slot_components(idx);
                count -= take;
            }
        }
        count
    }

    /// P77：带组分的扔手持（返回 holder；调用方发包带组分）。
    pub fn throw_held_full(&mut self, all: bool) -> Option<(i32, i32, Option<u32>)> {
        let idx = self.selected_slot_index();
        let (id, c) = self.slots[idx]?;
        let pot = self.potion_at(idx);
        if all || c <= 1 {
            self.slots[idx] = None;
            self.slot_potions[idx] = None;
            self.clear_slot_components(idx);
            Some((id, c, pot))
        } else {
            self.slots[idx] = Some((id, c - 1));
            Some((id, 1, pot))
        }
    }

    /// P77：带组分的背包 Q 扔。
    pub fn throw_from_slot_full(
        &mut self,
        slot: i16,
        button: i8,
    ) -> Option<(i32, i32, Option<u32>)> {
        // play_slot 私有：在此复刻 5..=8/9..=45 口径（与 inventory.rs 同）。
        let idx = if (5..=8).contains(&slot) || (9..=45).contains(&slot) {
            slot as usize
        } else {
            return None;
        };
        self.throw_from_index_full(idx, button)
    }

    /// P77：带组分的按下标扔。
    pub fn throw_from_index_full(
        &mut self,
        idx: usize,
        button: i8,
    ) -> Option<(i32, i32, Option<u32>)> {
        if self.cursor.is_some() || idx >= SLOT_COUNT {
            return None;
        }
        let (id, c) = self.slots[idx]?;
        let pot = self.potion_at(idx);
        match button {
            0 => {
                if c <= 1 {
                    self.slots[idx] = None;
                    self.slot_potions[idx] = None;
                    self.clear_slot_components(idx);
                    Some((id, 1, pot))
                } else {
                    self.slots[idx] = Some((id, c - 1));
                    Some((id, 1, pot))
                }
            }
            1 => {
                self.slots[idx] = None;
                self.slot_potions[idx] = None;
                self.clear_slot_components(idx);
                Some((id, c, pot))
            }
            _ => None,
        }
    }

    /// P77：带组分的拖拽分配（`potion` 为光标 holder；空槽恒可进，同物须同 holder）。
    pub fn drag_split_with_potion(
        id: i32,
        total: i32,
        potion: Option<u32>,
        left: bool,
        cur: &[Option<(i32, i32, Option<u32>)>],
    ) -> Option<(Vec<i32>, i32)> {
        if total <= 0 || cur.is_empty() {
            return None;
        }
        let want = Self::sanitized_potion(id, potion);
        let elig: Vec<bool> = cur
            .iter()
            .map(|s| match s {
                None => true,
                Some((cid, c, p)) if *cid == id && *c < MAX_STACK && *p == want => true,
                _ => false,
            })
            .collect();
        if !elig.iter().any(|&e| e) {
            return None;
        }
        let mut takes = vec![0; cur.len()];
        let mut rest = total;
        if left {
            let per = total / elig.iter().filter(|&&e| e).count() as i32;
            if per <= 0 {
                return None;
            }
            for (i, s) in cur.iter().enumerate() {
                if !elig[i] || rest <= 0 {
                    continue;
                }
                let room = match s {
                    None => MAX_STACK,
                    Some((_, c, _)) => MAX_STACK - c,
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

    /// P77：带组分的拖拽落子（调用方传入 `cursor` 全量，落子保留 holder）。
    pub fn apply_drag_end_with_potion(
        &mut self,
        cursor: &mut Option<(i32, i32, Option<u32>)>,
        left: bool,
        slots: &[i16],
    ) -> bool {
        let Some((id, total, pot)) = *cursor else {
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
        let cur: Vec<Option<(i32, i32, Option<u32>)>> = idxs
            .iter()
            .map(|&i| self.slots[i].map(|(a, b)| (a, b, self.slot_potions[i])))
            .collect();
        let Some((takes, rest)) = Self::drag_split_with_potion(id, total, pot, left, &cur) else {
            return false;
        };
        let want = Self::sanitized_potion(id, pot);
        for (k, &i) in idxs.iter().enumerate() {
            let take = takes[k];
            if take <= 0 {
                continue;
            }
            match self.slots[i] {
                Some((_, c)) => {
                    self.slots[i] = Some((id, c + take));
                }
                None => {
                    self.slots[i] = Some((id, take));
                    self.slot_potions[i] = want;
                    self.clear_slot_components(i);
                }
            }
        }
        *cursor = if rest > 0 {
            Some((id, rest, pot))
        } else {
            None
        };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::inventory::{PlayerInventory, SLOT_COUNT};
    use crate::brewing;

    fn potion_id() -> i32 {
        crate::drops::ITEM_POTION
    }
    fn awkward() -> usize {
        brewing::potion_index("minecraft:awkward").unwrap()
    }
    fn strength() -> usize {
        brewing::potion_index("minecraft:strength").unwrap()
    }
    fn holder(idx: usize) -> Option<u32> {
        Some(brewing::potion_holder_id(idx))
    }

    #[test]
    fn p77_backpack_potion_roundtrip_v5_and_legacy_v4_fallback() {
        let dir = std::env::temp_dir().join(format!("mc-p77-inv-{}-rt", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut inv = PlayerInventory::new();
        // awkward x2 与 strength x1 分槽（不同 holder 不合并）。
        assert_eq!(
            inv.add_item_with_potion(potion_id(), 2, holder(awkward())),
            0
        );
        assert_eq!(
            inv.add_item_with_potion(potion_id(), 1, holder(strength())),
            0
        );
        assert_eq!(inv.save_to_dir(&dir, "p77", 77).unwrap(), 2);
        let (back, is_new) = PlayerInventory::load_from_dir(&dir, "p77", 77).unwrap();
        assert!(!is_new);
        let mut saw_awkward = false;
        let mut saw_strength = false;
        for i in 0..SLOT_COUNT {
            if let Some((id, c, pot)) = back.get_with_potion(i) {
                if id == potion_id() && pot == holder(awkward()) {
                    assert_eq!(c, 2);
                    saw_awkward = true;
                }
                if id == potion_id() && pot == holder(strength()) {
                    assert_eq!(c, 1);
                    saw_strength = true;
                }
            }
        }
        assert!(
            saw_awkward && saw_strength,
            "both holders must survive v5 roundtrip"
        );
        // 同 holder 合并，不同 holder 另起槽。
        let mut m = PlayerInventory::new();
        assert_eq!(m.add_item_with_potion(potion_id(), 1, holder(awkward())), 0);
        assert_eq!(m.add_item_with_potion(potion_id(), 1, holder(awkward())), 0);
        assert_eq!(m.filled_count(), 1, "same holder must merge");
        assert_eq!(
            m.add_item_with_potion(potion_id(), 1, holder(strength())),
            0
        );
        assert_eq!(m.filled_count(), 2, "different holder must split");
        // 发包：载体带 53，普通槽逐字节不变。
        let slots = back.to_protocol_slots();
        assert_eq!(slots.len(), SLOT_COUNT);
        for s in slots
            .iter()
            .filter(|s| s.item_id == potion_id() && !s.is_empty())
        {
            assert!(s.potion.is_some(), "potion slots must carry component");
        }
        let stone_slots = {
            let mut s = PlayerInventory::new();
            s.add_item(crate::drops::ITEM_STONE, 3);
            s.to_protocol_slots()
        };
        for s in stone_slots.iter().filter(|s| !s.is_empty()) {
            assert_eq!(
                s.potion, None,
                "normal slots stay byte-identical (no component)"
            );
        }
        // v4 旧档（无组分）回退 None，不断会话。
        let mut v4 = b"P18I".to_vec();
        v4.push(4);
        v4.push(0);
        v4.extend_from_slice(&1i32.to_be_bytes());
        v4.extend_from_slice(&1u16.to_be_bytes());
        v4.push(9);
        v4.extend_from_slice(&potion_id().to_be_bytes());
        v4.extend_from_slice(&1i32.to_be_bytes());
        v4.extend_from_slice(&0i32.to_be_bytes());
        v4.extend_from_slice(&20.0f32.to_be_bytes());
        v4.extend_from_slice(&20i32.to_be_bytes());
        v4.extend_from_slice(&5.0f32.to_be_bytes());
        v4.extend_from_slice(&0.0f32.to_be_bytes());
        v4.push(0);
        v4.push(0);
        std::fs::write(PlayerInventory::save_path(&dir, "old4", 77), &v4).unwrap();
        let (old, _) = PlayerInventory::load_from_dir(&dir, "old4", 77).unwrap();
        assert_eq!(old.get(9), Some((potion_id(), 1)));
        assert_eq!(old.potion_at(9), None, "legacy v4 slot falls back to None");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn p77_click_pickup_and_stow_preserve_holder() {
        let mut inv = PlayerInventory::new();
        // 槽 9 awkward x5，光标 strength x1：左键异类型交换（不合并）。
        inv.set_slot_with_potion(9, Some((potion_id(), 5, holder(awkward()))));
        inv.set_cursor_with_potion(Some((potion_id(), 1, holder(strength()))));
        assert!(inv.apply_click(9, 0, 0));
        assert_eq!(
            inv.get_with_potion(9),
            Some((potion_id(), 1, holder(strength())))
        );
        assert_eq!(
            inv.cursor_with_potion(),
            Some((potion_id(), 5, holder(awkward())))
        );
        // 同类型合并：槽 10 awkward x60，光标 awkward x10 -> 槽 64，光标 6。
        inv.set_slot_with_potion(10, Some((potion_id(), 60, holder(awkward()))));
        inv.set_cursor_with_potion(Some((potion_id(), 10, holder(awkward()))));
        assert!(inv.apply_click(10, 0, 0));
        assert_eq!(
            inv.get_with_potion(10),
            Some((potion_id(), 64, holder(awkward())))
        );
        assert_eq!(
            inv.cursor_with_potion(),
            Some((potion_id(), 6, holder(awkward())))
        );
        // stow 收回光标保留类型。
        inv.stow_cursor();
        assert_eq!(inv.cursor_with_potion(), None);
        assert!(inv
            .to_protocol_slots()
            .iter()
            .any(|s| s.item_id == potion_id() && s.potion == holder(awkward())));
    }

    #[test]
    fn p77_drag_and_collect_respect_holder() {
        let mut inv = PlayerInventory::new();
        // 拖拽：光标 awkward x6 分到空槽 9/10/11（左键均分 2/2/2）。
        let mut cur = Some((potion_id(), 6, holder(awkward())));
        assert!(inv.apply_drag_end_with_potion(&mut cur, true, &[9, 10, 11]));
        assert_eq!(cur, None);
        for i in [9, 10, 11] {
            assert_eq!(
                inv.get_with_potion(i),
                Some((potion_id(), 2, holder(awkward())))
            );
        }
        // 异类型槽跳过：槽 12 strength x1，拖 awkward 不进该槽。
        inv.set_slot_with_potion(12, Some((potion_id(), 1, holder(strength()))));
        let mut cur2 = Some((potion_id(), 4, holder(awkward())));
        assert!(inv.apply_drag_end_with_potion(&mut cur2, false, &[12, 13]));
        // 右键：槽 12 跳过，槽 13 得 1。
        assert_eq!(
            inv.get_with_potion(12),
            Some((potion_id(), 1, holder(strength())))
        );
        assert_eq!(
            inv.get_with_potion(13),
            Some((potion_id(), 1, holder(awkward())))
        );
        // 收集：仅同 holder 进光标。
        inv.set_cursor_with_potion(Some((potion_id(), 1, holder(awkward()))));
        assert!(inv.collect_all(13));
        assert_eq!(inv.cursor_with_potion().unwrap().2, holder(awkward()));
        assert_eq!(
            inv.get_with_potion(12),
            Some((potion_id(), 1, holder(strength()))),
            "different holder untouched"
        );
    }

    #[test]
    fn p77_glass_bottle_never_carries_component() {
        let mut inv = PlayerInventory::new();
        let glass = mc_registry::item_id("minecraft:glass_bottle").unwrap() as i32;
        inv.set_slot_with_potion(9, Some((glass, 3, Some(0))));
        assert_eq!(inv.potion_at(9), None, "glass sanitized to None");
        assert_eq!(inv.protocol_slot(9).potion, None);
        inv.set_cursor_with_potion(Some((glass, 1, Some(3))));
        assert_eq!(inv.cursor_potion(), None);
        assert_eq!(inv.cursor_slot().potion, None);
    }
}
