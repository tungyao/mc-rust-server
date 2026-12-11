//! drop_state/advancements: P103 per-player 成就进度存取（只兼容 26.3/777）。
//!
//! 存储二选一结论：**redb 独立 `advancements` 表**（mc-world `WorldStore`），
//! 不改 `players` 记录 v1–v4 布局——旧库缺表视为空、旧 `.dat` 兼容面零变化
//! （与 P53 `stats` 表先例一致）。legacy 模式（无 redb）退化为进程内
//! 身份键内存表（`advancement_mem`），同一进程重连可恢复、重启丢失，
//! 与 legacy 背包 `.dat` 的取舍不同，此处明示：生产走 redb。
//!
//! 身份口径与 stats 同：稳定 UUID 主键 + 用户名镜像键双写，
//! 读取时两键合并（同 criterion 取最早日期），防改名/旧镜像分叉。

use super::state::DropState;
use crate::advancements::AdvancementSnapshot;
use std::collections::BTreeMap;

impl DropState {
    fn advancement_identities(&self, conn_id: u64) -> Vec<String> {
        let uuid = self.lock_uuids().get(&conn_id).cloned();
        let user = self.player_tag(conn_id);
        let mut out: Vec<String> = Vec::new();
        for identity in uuid.into_iter().chain(user) {
            if !identity.is_empty() && !out.contains(&identity) {
                out.push(identity);
            }
        }
        out
    }

    fn flatten(snapshot: &AdvancementSnapshot) -> Vec<(String, String, i64)> {
        let mut out = Vec::new();
        for (adv, crits) in snapshot {
            for (crit, date) in crits {
                out.push((adv.clone(), crit.clone(), *date));
            }
        }
        out
    }

    fn unflatten(entries: Vec<(String, String, i64)>) -> AdvancementSnapshot {
        let mut out: AdvancementSnapshot = BTreeMap::new();
        for (adv, crit, date) in entries {
            let slot = out.entry(adv).or_default();
            let prev = slot.entry(crit).or_insert(date);
            if date < *prev {
                *prev = date;
            }
        }
        out
    }

    /// 合并读：内存镜像优先，缺失时从 redb 两键合并加载并回填内存。
    pub fn advancement_snapshot(&self, conn_id: u64) -> AdvancementSnapshot {
        let identities = self.advancement_identities(conn_id);
        if identities.is_empty() {
            return BTreeMap::new();
        }
        {
            let mem = self.advancement_mem.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(snap) = identities.iter().find_map(|id| mem.get(id)) {
                return snap.clone();
            }
        }
        let mut merged: AdvancementSnapshot = BTreeMap::new();
        if let Some(store) = &self.store {
            for identity in &identities {
                if let Ok(entries) = store.load_advancements(identity) {
                    for (adv, crit, date) in entries {
                        let slot = merged.entry(adv).or_default();
                        let prev = slot.entry(crit).or_insert(date);
                        if date < *prev {
                            *prev = date;
                        }
                    }
                }
            }
        }
        let mut mem = self.advancement_mem.lock().unwrap_or_else(|p| p.into_inner());
        for identity in &identities {
            mem.insert(identity.clone(), merged.clone());
        }
        merged
    }

    /// 管理/诊断读（按任意身份：UUID 或用户名；内存或 redb）。
    pub fn advancements_for(&self, identity: &str) -> AdvancementSnapshot {
        if identity.is_empty() {
            return BTreeMap::new();
        }
        {
            let mem = self.advancement_mem.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(snap) = mem.get(identity) {
                return snap.clone();
            }
        }
        if let Some(store) = &self.store {
            if let Ok(entries) = store.load_advancements(identity) {
                let snap = Self::unflatten(entries);
                self.advancement_mem
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .insert(identity.to_string(), snap.clone());
                return snap;
            }
        }
        BTreeMap::new()
    }

    /// P116：是否走 redb 持久化（`false` = legacy 内存模式，重启即丢）。
    pub fn has_store(&self) -> bool {
        self.store.is_some()
    }

    /// P116 管理端查询：先判"此人是否已知"，已知才返回进度（可为空），
    /// 未知返回 `None`。未知判据（任一命中即已知）：
    /// 内存镜像有该身份键 / 当前连接表登记了该身份（在线或已加载背包）/
    /// redb `advancements` 表有该身份的行 / 玩家存档存在（redb `players`
    /// 或 legacy `.dat`，覆盖"旧库缺 advancements 表"的零进度玩家）。
    /// 未知时绝不调用 [`Self::advancements_for`]——它会向内存写空镜像，
    /// 那会把"未知"污染成"已知"。旧库缺表时 `load_advancements` 本就
    /// 返回空（P103 口径），故已知玩家零进度与未知可在此区分。
    pub fn advancements_query_for(&self, identity: &str) -> Option<AdvancementSnapshot> {
        if identity.is_empty() {
            return None;
        }
        {
            let mem = self.advancement_mem.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(snap) = mem.get(identity) {
                return Some(snap.clone());
            }
        }
        let loaded = self.lock_tags().values().any(|t| t == identity)
            || self.lock_uuids().values().any(|u| u == identity);
        if loaded {
            return Some(self.advancements_for(identity));
        }
        if let Some(store) = &self.store {
            if store.has_advancements(identity) {
                return Some(self.advancements_for(identity));
            }
        }
        if self.read_stored_player(identity).is_some() {
            return Some(self.advancements_for(identity));
        }
        None
    }

    /// 授予一个 criterion（已得则 no-op 返回 false）；写内存 + redb 双键镜像。
    /// 无身份登记（未 `load_inventory`）时返回 false，不落盘。
    pub fn grant_advancement(
        &self,
        conn_id: u64,
        advancement_id: &str,
        criterion: &str,
        date_ms: i64,
    ) -> bool {
        let identities = self.advancement_identities(conn_id);
        if identities.is_empty() || advancement_id.is_empty() || criterion.is_empty() {
            return false;
        }
        let mut snapshot = self.advancement_snapshot(conn_id);
        {
            let crits = snapshot.entry(advancement_id.to_string()).or_default();
            if crits.contains_key(criterion) {
                return false;
            }
            crits.insert(criterion.to_string(), date_ms);
        }
        {
            let mut mem = self.advancement_mem.lock().unwrap_or_else(|p| p.into_inner());
            for identity in &identities {
                mem.insert(identity.clone(), snapshot.clone());
            }
        }
        if let Some(store) = &self.store {
            let flat = Self::flatten(&snapshot);
            for identity in &identities {
                if let Err(e) = store.save_advancements(identity, &flat) {
                    tracing::warn!("redb advancements write failed identity={identity} ({e})");
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grant_persists_in_memory_across_connections_by_uuid() {
        let dir = std::env::temp_dir().join(format!("mc-p103-advstate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ds = DropState::new(dir.clone(), 7);
        let uuid = "11111111-1111-4111-8111-111111111111";
        ds.load_inventory_with_uuid(1, "AdvP103", uuid);
        assert!(ds.grant_advancement(1, "minecraft:story/root", "crafting_table", 100));
        assert!(!ds.grant_advancement(1, "minecraft:story/root", "crafting_table", 200), "dup must no-op");
        // 新连接同 UUID 读回（legacy 内存模式）。
        ds.load_inventory_with_uuid(2, "AdvP103", uuid);
        let snap = ds.advancement_snapshot(2);
        assert_eq!(snap["minecraft:story/root"]["crafting_table"], 100);
        assert_eq!(ds.advancements_for(uuid), snap);
        assert_eq!(ds.advancements_for("AdvP103"), snap, "username mirror must agree");
        assert!(ds.advancements_for("nobody").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
