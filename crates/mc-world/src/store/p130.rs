//! P130：per (村民, 玩家身份) 声望 redb 扩展（独立 `trade_reputations` 表，拆分避预算）。
//!
//! 存储选型（与 P121 的取舍）：**新键前缀 + 独立小 codec**，不升 `trade_states`
//! 值版本。理由：声望按玩家分键、交易状态按村民单键，两者更新频率与删除范围
//! 不同；独立表可单键即时写（交易成功当场一笔）、可按 `rep|<entity>|` 前缀
//! 整村民删除，且 `trade_states` v1 布局与解码一字不动——旧 v1 数据继续可读，
//! 旧库缺本表视为空（声望默认 0），不递增 SCHEMA_VERSION（与 P114 `mob_effects`
//! / P121 `trade_states` 同先例）。身份键含 `|` 时解析只切首两段，余下全归身份。
use super::*;
use crate::trading::{clamp_reputation, REPUTATION_MAX, REPUTATION_MIN};

/// 值编码版本：`ver u8(1) | reputation i32be`（定长 5B，严格解码）。
const REPUTATION_VERSION: u8 = 1;
const REPUTATION_VALUE_LEN: usize = 5;

/// P130 声望键：`rep|<entity_id>|<identity>`（身份为稳定 UUID 主键或用户名镜像）。
pub fn villager_reputation_key(entity_id: i32, identity: &str) -> String {
    format!("rep|{entity_id}|{identity}")
}

impl WorldStore {
    /// P130：保存某 (村民, 玩家身份) 的声望（单键覆盖写；越界值先钳制再编码，
    /// 保证写出的记录恒可解码）。空身份 no-op（与 P114 同口径，不伪造归因）。
    pub fn save_villager_reputation(
        &self,
        entity_id: i32,
        identity: &str,
        reputation: i32,
    ) -> Result<(), StoreError> {
        if identity.is_empty() {
            return Ok(());
        }
        let key = villager_reputation_key(entity_id, identity);
        let bytes = encode_villager_reputation(clamp_reputation(reputation));
        self.with_write(|tx, _seq| {
            let mut t = tx.open_table(TRADE_REPUTATIONS)?;
            t.insert(key.as_str(), bytes.as_slice())?;
            Ok(())
        })
    }

    /// P130：按 (entity_id, identity) 读声望；缺表/缺键返回 None（旧档兼容：
    /// 无记录 = 声望 0）。损坏记录返回 Err（调用方回退 0，不断服）。
    pub fn load_villager_reputation(
        &self,
        entity_id: i32,
        identity: &str,
    ) -> Result<Option<i32>, StoreError> {
        if identity.is_empty() {
            return Ok(None);
        }
        let tx = self.db.begin_read()?;
        let Ok(t) = tx.open_table(TRADE_REPUTATIONS) else {
            return Ok(None);
        };
        let key = villager_reputation_key(entity_id, identity);
        match t.get(key.as_str())? {
            Some(g) => Ok(Some(decode_villager_reputation(g.value())?)),
            None => Ok(None),
        }
    }

    /// P130：读全部声望行（按 entity_id、identity 升序；构造恢复用；旧库缺表视为空）。
    pub fn load_all_villager_reputations(
        &self,
    ) -> Result<Vec<(i32, String, i32)>, StoreError> {
        let tx = self.db.begin_read()?;
        let Ok(t) = tx.open_table(TRADE_REPUTATIONS) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for item in t.iter()? {
            let (k, v) = item?;
            let (entity_id, identity) = parse_villager_reputation_key(k.value())?;
            out.push((entity_id, identity, decode_villager_reputation(v.value())?));
        }
        out.sort();
        Ok(out)
    }

    /// P130：删除某村民的**全部**声望行（村民被 Kill/死亡时调用，沿用 P121
    /// `forget_trade_state` 清理点；其它村民的行不动）。返回删除条数。
    pub fn delete_villager_reputations(&self, entity_id: i32) -> Result<usize, StoreError> {
        let prefix = format!("rep|{entity_id}|");
        self.with_write(|tx, _seq| {
            let mut t = tx.open_table(TRADE_REPUTATIONS)?;
            // 先收集键再删（迭代器借着表，不能边扫边删）。
            let mut keys = Vec::new();
            for item in t.iter()? {
                let (k, _) = item?;
                let key = k.value();
                if key.starts_with(&prefix) {
                    keys.push(key.to_string());
                }
            }
            let mut removed = 0;
            for key in &keys {
                if t.remove(key.as_str())?.is_some() {
                    removed += 1;
                }
            }
            Ok(removed)
        })
    }
}

fn parse_villager_reputation_key(key: &str) -> Result<(i32, String), StoreError> {
    let bad = |msg: String| StoreError::BadRecord(format!("trade_reputations: {msg}"));
    let rest = key
        .strip_prefix("rep|")
        .ok_or_else(|| bad(format!("key {key:?} missing rep| prefix")))?;
    let (entity, identity) = rest
        .split_once('|')
        .ok_or_else(|| bad(format!("key {key:?} missing identity separator")))?;
    let entity_id: i32 = entity
        .parse()
        .map_err(|_| bad(format!("key {key:?} has bad entity id")))?;
    if identity.is_empty() {
        return Err(bad(format!("key {key:?} has empty identity")));
    }
    Ok((entity_id, identity.to_string()))
}

fn encode_villager_reputation(reputation: i32) -> Vec<u8> {
    let mut b = Vec::with_capacity(REPUTATION_VALUE_LEN);
    b.push(REPUTATION_VERSION);
    b.extend_from_slice(&reputation.to_be_bytes());
    b
}

fn decode_villager_reputation(b: &[u8]) -> Result<i32, StoreError> {
    let bad = |msg: &str| StoreError::BadRecord(format!("trade_reputations: {msg}"));
    if b.len() != REPUTATION_VALUE_LEN {
        return Err(bad("length mismatch (truncated or trailing bytes)"));
    }
    if b[0] != REPUTATION_VERSION {
        return Err(bad(&format!("unsupported version {}", b[0])));
    }
    let reputation = i32::from_be_bytes(take::<4>(b, 1)?);
    if !(REPUTATION_MIN..=REPUTATION_MAX).contains(&reputation) {
        return Err(bad(&format!("reputation {reputation} out of range")));
    }
    Ok(reputation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trading::{TradeUseState, VillagerTradeSnapshot};

    fn tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mc-p130-store-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// P130：roundtrip/重开存活/按村民整删/旧 trade_states v1 共存可读/严格拒绝。
    #[test]
    fn reputations_roundtrip_survive_reopen_and_old_trade_v1_still_reads() {
        let dir = tmp("rep");
        let seed = 130;
        let s = WorldStore::open(&dir, seed).unwrap();
        // 旧库兼容：从未写过声望读回 None/空（默认声望 0），全表为空。
        assert_eq!(s.load_villager_reputation(1000, "alice").unwrap(), None);
        assert!(s.load_all_villager_reputations().unwrap().is_empty());
        assert_eq!(s.delete_villager_reputations(1000).unwrap(), 0);
        // 旧 P121 trade_states v1 记录与新表共存：v1 照常编解码/读出。
        let specs = crate::trading::villager_trade_specs();
        let snap = VillagerTradeSnapshot {
            saved_tick: 42,
            last_restock_tick: None,
            restocks_today: 0,
            offers: specs.iter().map(TradeUseState::new).collect(),
        };
        s.save_trade_state(1000, &snap).unwrap();

        assert_eq!(villager_reputation_key(1000, "alice"), "rep|1000|alice");
        s.save_villager_reputation(1000, "alice", 6).unwrap();
        s.save_villager_reputation(1000, "bob", -20).unwrap();
        s.save_villager_reputation(1001, "alice", 10).unwrap();
        assert_eq!(s.load_villager_reputation(1000, "alice").unwrap(), Some(6));
        assert_eq!(s.load_villager_reputation(1000, "bob").unwrap(), Some(-20));
        assert_eq!(
            s.load_all_villager_reputations().unwrap(),
            vec![
                (1000, "alice".to_string(), 6),
                (1000, "bob".to_string(), -20),
                (1001, "alice".to_string(), 10),
            ]
        );
        // 覆盖写单键。
        s.save_villager_reputation(1000, "alice", 8).unwrap();
        assert_eq!(s.load_villager_reputation(1000, "alice").unwrap(), Some(8));
        // 越界写钳制后落盘（恒可解码）。
        s.save_villager_reputation(1001, "alice", 999_999).unwrap();
        assert_eq!(s.load_villager_reputation(1001, "alice").unwrap(), Some(REPUTATION_MAX));
        drop(s);

        let reopened = WorldStore::open(&dir, seed).unwrap();
        assert_eq!(reopened.load_villager_reputation(1000, "bob").unwrap(), Some(-20));
        assert_eq!(
            reopened.load_trade_state(1000).unwrap(),
            Some(snap),
            "old trade_states v1 must remain readable next to the new table"
        );
        // 按村民整删：1000 的两行全删，1001 不动，trade_states v1 不受影响。
        assert_eq!(reopened.delete_villager_reputations(1000).unwrap(), 2);
        assert_eq!(reopened.load_villager_reputation(1000, "alice").unwrap(), None);
        assert_eq!(reopened.load_villager_reputation(1001, "alice").unwrap(), Some(REPUTATION_MAX));
        assert!(reopened.load_trade_state(1000).unwrap().is_some());

        // 严格解码：截断/尾随/坏版本/越界拒绝。
        let bytes = encode_villager_reputation(-20);
        assert!(decode_villager_reputation(&bytes[..bytes.len() - 1]).is_err());
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(decode_villager_reputation(&trailing).is_err());
        let mut bad_ver = bytes.clone();
        bad_ver[0] = 99;
        assert!(decode_villager_reputation(&bad_ver).is_err());
        let mut out_of_range = Vec::new();
        out_of_range.push(REPUTATION_VERSION);
        out_of_range.extend_from_slice(&(REPUTATION_MAX + 1).to_be_bytes());
        assert!(decode_villager_reputation(&out_of_range).is_err());
        // 键解析：身份含 | 只切首两段；坏键拒绝。
        assert_eq!(
            parse_villager_reputation_key("rep|1000|a|b").unwrap(),
            (1000, "a|b".to_string())
        );
        assert!(parse_villager_reputation_key("rep|1000").is_err());
        assert!(parse_villager_reputation_key("rep|x|alice").is_err());
        assert!(parse_villager_reputation_key("other|1000|alice").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
