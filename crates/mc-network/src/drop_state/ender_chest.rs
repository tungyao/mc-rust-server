//! drop_state/ender_chest: P126 末影箱 per-player 异空间会话与落盘
//! （与 `session_persist` 的按坐标箱子分表、分键、分观看关系）。
//!
//! 语义（vanilla）：内容按**玩家**唯一（27 槽），与开窗方块坐标无关；
//! 同一玩家在任意末影箱看到同一份，不同玩家互不可见；方块被破坏不
//! spill、不删异空间（重开任一只末影箱仍在）；相邻两只末影箱不合并
//! （根本不走双格布局判定）。
//!
//! 存储：与普通箱同在 redb `block_entities` 表、键 `ender|<identity>`
//! （见 `mc_world::store::ender_chest_key` 的选表理由），值 = 本文件
//! codec（版本 + last_saved + 27 槽，无坐标）。身份走双键镜像
//!（稳定 UUID 主键在前、用户名兜底，P59/P103 习惯）：内存表只按主身份
//! 一份，落盘写**每一把**身份键、读取按身份序取第一份命中；旧库无键
//! 默认空箱。落盘时机与普通箱同口径：每次点击后直写、关窗、断线
//!（`unload_inventory`）。全空时删键（与普通箱同口径防僵尸恢复）；
//! 非空时关窗/断线**不删**内存与快照——内容是玩家财产，不是窗口临时态。
//!
//! 隔离：本表只被末影路径读写，`chest`/`chest_watch`（按坐标）从不
//! 触碰它；观看同步（`login_route::chest`）对末影会话恒不广播。破坏
//! 路径只摘 `ender_watch` 里开窗坐标 == 被破坏坐标的观看者（发关窗包），
//! 不碰内存异空间也不碰 redb 键，更不碰同坐标的坐标箱观看关系。
//!
//! 锁序：`ender_watch` 只短暂取 owner 后立刻放锁，再锁 `ender_chests`；
//! 闭包内可再锁背包（ender_chests → inventories，与 chest → inventories
//! 同序，互不嵌套）。

use super::{DropState, EnderChestSession, EnderChestWatch};
use mc_world::store as S;
use tracing::{debug, warn};

const VER: u8 = 1;

fn encode_ender(s: &EnderChestSession, last_saved: u64) -> Vec<u8> {
    let mut out = vec![VER];
    out.extend_from_slice(&last_saved.to_be_bytes());
    for slot in s.slots {
        match slot {
            Some((id, count)) => {
                out.push(1);
                out.extend_from_slice(&id.to_be_bytes());
                out.extend_from_slice(&count.to_be_bytes());
            }
            None => out.extend_from_slice(&[0u8; 9]),
        }
    }
    out
}

fn decode_ender(b: &[u8]) -> Option<EnderChestSession> {
    let mut off = 0usize;
    let take = |off: &mut usize, n: usize| -> Option<&[u8]> {
        let end = off.checked_add(n)?;
        let s = b.get(*off..end)?;
        *off = end;
        Some(s)
    };
    if take(&mut off, 1)?[0] != VER {
        return None;
    }
    let _saved = take(&mut off, 8)?;
    let mut slots = [None; 27];
    for slot in slots.iter_mut() {
        let flag = take(&mut off, 1)?[0];
        let id = i32::from_be_bytes(take(&mut off, 4)?.try_into().unwrap());
        let count = i32::from_be_bytes(take(&mut off, 4)?.try_into().unwrap());
        if flag == 1 {
            if count <= 0 || count > 64 {
                return None;
            }
            *slot = Some((id, count));
        }
    }
    Some(EnderChestSession { slots })
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl DropState {
    /// P126 双键镜像身份序：稳定 UUID 主键在前、用户名兜底（与背包
    /// `persist_inventory` / 成就 `grant_advancement` 同口径）。
    fn ender_identities(&self, conn_id: u64) -> Vec<String> {
        let uuid = self
            .player_uuids
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&conn_id)
            .cloned();
        let tag = self
            .player_tags
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&conn_id)
            .cloned();
        let mut out = Vec::new();
        for id in uuid.into_iter().chain(tag) {
            if !id.is_empty() && !out.contains(&id) {
                out.push(id);
            }
        }
        out
    }

    /// 与 `session_persist::store_or_skip` 同口径的落盘门禁（legacy 无
    /// redb 时纯内存；会话落盘关时跳过 IO）。
    fn ender_store_enabled(&self) -> bool {
        if !self.craft_session_persist() || self.store.is_none() {
            return false;
        }
        true
    }

    /// 右键末影箱：登记观看（owner = 主身份，坐标只记来源），内存缺失
    /// 时按双键镜像序从 redb 认领异空间。无身份（未 Join/未 load）返回
    /// false 不开窗。与坐标箱互斥：先关掉本连接的坐标箱观看关系（落盘）。
    pub fn open_ender_chest(
        &self,
        conn_id: u64,
        pos: (i32, i32, i32),
    ) -> bool {
        let identities = self.ender_identities(conn_id);
        let Some(owner) = identities.first().cloned() else {
            return false;
        };
        // 互斥：同连接同时只看一种窗口 6（坐标箱先落盘关窗）。
        self.close_chest(conn_id);
        self.ender_watch
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(conn_id, EnderChestWatch { owner: owner.clone(), pos });
        if self
            .ender_chests
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains_key(&owner)
        {
            return true;
        }
        // 内存缺失才认领（锁外 IO）：双键镜像按序取第一份可解码快照。
        let mut loaded: Option<EnderChestSession> = None;
        if self.craft_session_persist() {
            if let Some(store) = &self.store {
                for identity in &identities {
                    let key = S::ender_chest_key(identity);
                    let raw = store.load_raw_block_entity(&key).unwrap_or_default();
                    if let Some(raw) = raw {
                        loaded = decode_ender(&raw);
                        if loaded.is_some() {
                            break;
                        }
                        warn!("ender snapshot undecodable identity={identity}, trying next key");
                    }
                }
            }
        }
        let mut map = self.ender_chests.lock().unwrap_or_else(|p| p.into_inner());
        match map.get(&owner) {
            // 并发开窗已填非空：不覆盖（与普通箱 load 口径一致）。
            Some(cur) if cur.slots.iter().any(|sl| sl.is_some()) => {}
            _ => {
                map.insert(owner, loaded.unwrap_or(EnderChestSession { slots: [None; 27] }));
            }
        }
        true
    }

    /// 本连接末影观看登记快照（未观看返回 None）。
    pub fn ender_watch(&self, conn_id: u64) -> Option<EnderChestWatch> {
        self.ender_watch.lock().unwrap_or_else(|p| p.into_inner()).get(&conn_id).cloned()
    }

    /// 本连接异空间快照（按 owner 定位；未观看返回 None）。
    pub fn ender_session(&self, conn_id: u64) -> Option<EnderChestSession> {
        let watch = self.ender_watch(conn_id)?;
        self.ender_chests
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&watch.owner)
            .cloned()
    }

    /// 在异空间锁内执行闭包（锁序：ender_chests → inventories；调用方
    /// 不得在此闭包内再取 chest 锁）。
    pub fn with_ender_chest<R>(
        &self,
        conn_id: u64,
        f: impl FnOnce(&mut EnderChestSession) -> R,
    ) -> Option<R> {
        let owner = self.ender_watch(conn_id)?.owner;
        self.ender_chests
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_mut(&owner)
            .map(f)
    }

    /// 按 owner + 身份序直写（点击/关窗/断线调；锁外 IO）。非空写每一把
    /// 镜像键，全空删每一把镜像键（旧键不留僵尸）。
    fn persist_ender_owner(&self, owner: &str, identities: &[String]) {
        if !self.ender_store_enabled() {
            return;
        }
        let Some(store) = &self.store else { return };
        let session = self
            .ender_chests
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(owner)
            .cloned();
        let keys: Vec<String> = if identities.is_empty() {
            vec![S::ender_chest_key(owner)]
        } else {
            identities.iter().map(|i| S::ender_chest_key(i)).collect()
        };
        match session {
            Some(s) if s.slots.iter().any(|sl| sl.is_some()) => {
                let val = encode_ender(&s, now_unix());
                for key in &keys {
                    if let Err(e) = store.save_raw_block_entity(key, &val) {
                        warn!("ender persist failed key={key} ({e})");
                    }
                }
                debug!("ender session saved owner={owner}");
            }
            _ => {
                for key in &keys {
                    if let Err(e) = store.delete_raw_block_entity(key) {
                        warn!("ender persist delete failed key={key} ({e})");
                    }
                }
            }
        }
    }

    /// 点击后落盘（与普通箱 `persist_chest_pos` 同一时机口径）。
    pub fn persist_ender_chest(&self, conn_id: u64) {
        let Some(watch) = self.ender_watch(conn_id) else { return };
        let identities = self.ender_identities(conn_id);
        self.persist_ender_owner(&watch.owner, &identities);
    }

    /// 关窗/断线：只清观看关系并落盘；**不删**内存异空间（玩家财产，
    /// 重开任一只末影箱仍见）。全空时落盘层删 redb 键（见上）。
    pub fn close_ender_chest(&self, conn_id: u64) {
        let watched = self
            .ender_watch
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&conn_id);
        if let Some(watch) = watched {
            let identities = self.ender_identities(conn_id);
            self.persist_ender_owner(&watch.owner, &identities);
        }
    }

    /// 末影箱方块被挖：只摘除「从这个坐标开窗」的末影观看关系并返回被
    /// 关窗的 conn（调用方发 S2C container_close）；**不 spill、不删
    /// 内存异空间、不删 redb 快照**，同坐标的普通箱观看/内容分毫不动。
    /// 调用方必须先按方块种类分流（`is_ender_chest_block`），禁止对
    /// 普通箱调用本函数（普通箱走 `take_chest_contents`）。
    pub fn ender_chest_broken(&self, pos: (i32, i32, i32)) -> Vec<u64> {
        let mut closed = Vec::new();
        self.ender_watch.lock().unwrap_or_else(|p| p.into_inner()).retain(|conn, w| {
            if w.pos == pos {
                closed.push(*conn);
                false
            } else {
                true
            }
        });
        closed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::Arc;

    fn mem() -> DropState {
        DropState::new(
            PathBuf::from(std::env::temp_dir().join(format!("mc-p126-ut-{}", std::process::id()))),
            777,
        )
    }

    fn redb() -> (DropState, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "mc-p126-redb-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Arc::new(mc_world::store::WorldStore::open(&dir, 777).unwrap());
        (DropState::with_store(dir.clone(), 777, Some(store)), dir)
    }

    #[test]
    fn ender_codec_roundtrip_and_rejects_bad_count() {
        let mut slots = [None; 27];
        slots[0] = Some((513, 1));
        slots[26] = Some((55, 64));
        let s = EnderChestSession { slots };
        let v = encode_ender(&s, 42);
        assert_eq!(decode_ender(&v).unwrap().slots, slots);
        let mut bad = v.clone();
        let n = bad.len();
        bad[n - 1] = 65;
        assert!(decode_ender(&bad).is_none(), "bad count must be rejected");
        assert!(decode_ender(&v[..8]).is_none(), "truncated must be rejected");
        let mut bad_ver = v;
        bad_ver[0] = 0x7F;
        assert!(decode_ender(&bad_ver).is_none());
    }

    #[test]
    fn ender_persists_by_player_across_restart_and_mirror_keys() {
        let (ds, dir) = redb();
        let uuid_a = "550e8400-e29b-41d4-a716-4466554400a1";
        let uuid_b = "550e8400-e29b-41d4-a716-4466554400b1";
        let pos = (0, 64, 0);
        ds.load_inventory_with_uuid(1, "EnderA", uuid_a);
        assert!(ds.open_ender_chest(1, pos));
        ds.with_ender_chest(1, |s| s.slots[3] = Some((55, 5)));
        ds.close_ender_chest(1);
        assert!(ds.ender_watch(1).is_none() && ds.ender_session(1).is_none());
        // 模拟重启：内存清空，同 UUID 在**不同坐标**重开仍见同一份异空间。
        ds.ender_chests.lock().unwrap().clear();
        ds.load_inventory_with_uuid(2, "EnderA", uuid_a);
        assert!(ds.open_ender_chest(2, (100, 64, 100)));
        assert_eq!(ds.ender_session(2).unwrap().slots[3], Some((55, 5)));
        // 另一玩家同坐标开末影箱：默认空箱（旧库无键口径），互不可见。
        ds.load_inventory_with_uuid(3, "EnderB", uuid_b);
        assert!(ds.open_ender_chest(3, pos));
        assert!(ds.ender_session(3).unwrap().slots.iter().all(|s| s.is_none()));
        ds.close_ender_chest(3);
        // 双键镜像：新 UUID + 同用户名重进，经用户名镜像键兜底读回。
        ds.ender_chests.lock().unwrap().clear();
        ds.load_inventory_with_uuid(4, "EnderA", "550e8400-e29b-41d4-a716-4466554400a2");
        assert!(ds.open_ender_chest(4, pos));
        assert_eq!(
            ds.ender_session(4).unwrap().slots[3],
            Some((55, 5)),
            "username mirror key must recover contents for a changed UUID"
        );
        // 全清空后关窗删键：原 UUID 玩家清空（删 uuid+tag 两把镜像键）后，
        // 再清空内存重进是空箱，不复活。换 UUID 的旧主键键会成孤儿（镜像
        // 系统固有取舍，与背包同口径），本用例不对其作承诺。
        ds.close_ender_chest(4);
        ds.ender_chests.lock().unwrap().clear();
        ds.load_inventory_with_uuid(6, "EnderA", uuid_a);
        assert!(ds.open_ender_chest(6, pos));
        assert_eq!(ds.ender_session(6).unwrap().slots[3], Some((55, 5)));
        ds.with_ender_chest(6, |s| s.slots = [None; 27]);
        ds.close_ender_chest(6);
        ds.ender_chests.lock().unwrap().clear();
        ds.load_inventory_with_uuid(7, "EnderA", uuid_a);
        assert!(ds.open_ender_chest(7, pos));
        assert!(ds.ender_session(7).unwrap().slots.iter().all(|s| s.is_none()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ender_break_keeps_contents_and_never_touches_chest_at_same_pos() {
        let ds = mem();
        let pos = (5, 64, 5);
        ds.load_inventory(1, "BreakEnderA");
        ds.load_inventory(2, "BreakChestB");
        // A 看末影、B 看同坐标普通箱（会话层模拟同坐标双窗，反例隔离）。
        assert!(ds.open_ender_chest(1, pos));
        ds.with_ender_chest(1, |s| s.slots[0] = Some((50, 5)));
        ds.open_chest(2, pos.0, pos.1, pos.2);
        ds.with_chest(2, |s| s.slots[0] = Some((51, 7)));
        // 末影方块被挖：只关 A 的末影窗，不 spill、不删异空间。
        let closed = ds.ender_chest_broken(pos);
        assert_eq!(closed, vec![1]);
        assert!(ds.ender_watch(1).is_none());
        // B 的坐标箱观看与内容分毫不动。
        assert!(ds.chest_layout(2).is_some());
        assert_eq!(ds.chest_session(2).unwrap().slots[0], Some((51, 7)));
        // A 在另一坐标重开末影箱，内容完好。
        assert!(ds.open_ender_chest(1, (9, 64, 9)));
        assert_eq!(ds.ender_session(1).unwrap().slots[0], Some((50, 5)));
        // 普通箱破坏路径（take_chest_contents）只取 B 的坐标箱内容，
        // 不影响 A 的末影异空间（挖掘分流的会话层证据）。
        let (stacks, closed_chest) = ds.take_chest_contents(pos);
        assert_eq!(stacks, vec![(51, 7)]);
        assert_eq!(closed_chest, vec![2]);
        assert!(ds.open_ender_chest(1, pos));
        assert_eq!(ds.ender_session(1).unwrap().slots[0], Some((50, 5)));
        // 无身份不开窗。
        assert!(!ds.open_ender_chest(99, pos));
    }

    #[test]
    fn ender_survives_unload_and_reconnect() {
        let (ds, dir) = redb();
        let uuid = "550e8400-e29b-41d4-a716-4466554400c1";
        ds.load_inventory_with_uuid(7, "EnderUnload", uuid);
        assert!(ds.open_ender_chest(7, (1, 64, 1)));
        ds.with_ender_chest(7, |s| s.slots[26] = Some((62, 3)));
        ds.unload_inventory(7, "EnderUnload");
        assert!(ds.ender_watch(7).is_none(), "disconnect must clear watching");
        ds.ender_chests.lock().unwrap().clear();
        ds.load_inventory_with_uuid(8, "EnderUnload", uuid);
        assert!(ds.open_ender_chest(8, (2, 64, 2)));
        assert_eq!(ds.ender_session(8).unwrap().slots[26], Some((62, 3)));
        // legacy 内存模式：同进程重连靠内存表恢复（与普通箱同口径）。
        let ds2 = mem();
        ds2.load_inventory(1, "EnderMem");
        assert!(ds2.open_ender_chest(1, (0, 64, 0)));
        ds2.with_ender_chest(1, |s| s.slots[1] = Some((55, 2)));
        ds2.unload_inventory(1, "EnderMem");
        ds2.load_inventory(2, "EnderMem");
        assert!(ds2.open_ender_chest(2, (3, 64, 3)));
        assert_eq!(ds2.ender_session(2).unwrap().slots[1], Some((55, 2)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
