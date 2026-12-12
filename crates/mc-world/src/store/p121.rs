//! P121：per-村民交易状态 redb 扩展（独立 `trade_states` 表，拆分避预算）。
//!
//! 选独立小表而非扩 `entities` 表的理由：`entities` 的 `MobRecord` v1 是全体生物
//! 共用的定长布局，扩字段要动整池整表替换写（200-tick 节流）且污染非村民记录；
//! 交易状态按 entity_id 单键独立写（成功交易/补货当场一个写事务），与 P114
//! `mob_effects` 独立表先例一致，不改任何旧表布局、不递增 SCHEMA_VERSION。
//! 旧库缺表/缺键视为空（默认满库存，见 DropState 首次访问兜底）。
use super::*;
use crate::trading::{TradeUseState, VillagerTradeSnapshot};

/// 值编码版本（未来扩字段时递增，旧值按版本拒绝/迁移）。
const TRADE_STATE_VERSION: u8 = 1;
/// 头长：ver u8 | saved_tick u64 | has_last u8 | last_restock u64 | restocks i32 | count u32。
const HEADER_LEN: usize = 1 + 8 + 1 + 8 + 4 + 4;
/// 每条报价状态字节：uses/stock/special_price/demand 各 i32be。
const OFFER_LEN: usize = 16;

impl WorldStore {
    /// P121：保存某村民（entity_id）的交易快照（单键覆盖写）。
    pub fn save_trade_state(
        &self,
        entity_id: i32,
        snapshot: &VillagerTradeSnapshot,
    ) -> Result<(), StoreError> {
        let bytes = encode_trade_state(snapshot);
        self.with_write(|tx, _seq| {
            let mut t = tx.open_table(TRADE_STATES)?;
            t.insert(entity_id, bytes.as_slice())?;
            Ok(())
        })
    }

    /// P121：删除某村民的交易记录（实体被清除/死亡时调用，防孤儿状态复活）。
    pub fn delete_trade_state(&self, entity_id: i32) -> Result<(), StoreError> {
        self.with_write(|tx, _seq| {
            let mut t = tx.open_table(TRADE_STATES)?;
            t.remove(entity_id)?;
            Ok(())
        })
    }

    /// P121：按 entity_id 读交易快照；缺表/缺键返回 None（旧档兼容：
    /// 无记录 = 默认满库存）。损坏记录返回 Err（调用方回退默认态，不断服）。
    pub fn load_trade_state(
        &self,
        entity_id: i32,
    ) -> Result<Option<VillagerTradeSnapshot>, StoreError> {
        let tx = self.db.begin_read()?;
        let Ok(t) = tx.open_table(TRADE_STATES) else {
            return Ok(None);
        };
        match t.get(entity_id)? {
            Some(g) => Ok(Some(decode_trade_state(g.value())?)),
            None => Ok(None),
        }
    }

    /// P121：读全部交易快照（按 entity_id 升序；构造恢复用；旧库缺表视为空）。
    pub fn load_all_trade_states(
        &self,
    ) -> Result<Vec<(i32, VillagerTradeSnapshot)>, StoreError> {
        let tx = self.db.begin_read()?;
        let Ok(t) = tx.open_table(TRADE_STATES) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for item in t.iter()? {
            let (k, v) = item?;
            let snap = decode_trade_state(v.value())?;
            out.push((k.value(), snap));
        }
        out.sort_by_key(|(id, _)| *id);
        Ok(out)
    }
}

fn encode_trade_state(s: &VillagerTradeSnapshot) -> Vec<u8> {
    let offers = &s.offers;
    let mut b = Vec::with_capacity(HEADER_LEN + offers.len() * OFFER_LEN);
    b.push(TRADE_STATE_VERSION);
    b.extend_from_slice(&s.saved_tick.to_be_bytes());
    match s.last_restock_tick {
        Some(t) => {
            b.push(1);
            b.extend_from_slice(&t.to_be_bytes());
        }
        None => {
            b.push(0);
            b.extend_from_slice(&0u64.to_be_bytes());
        }
    }
    b.extend_from_slice(&s.restocks_today.to_be_bytes());
    b.extend_from_slice(&(offers.len() as u32).to_be_bytes());
    for o in offers {
        b.extend_from_slice(&o.uses.to_be_bytes());
        b.extend_from_slice(&o.stock.to_be_bytes());
        b.extend_from_slice(&o.special_price.to_be_bytes());
        b.extend_from_slice(&o.demand.to_be_bytes());
    }
    b
}

fn decode_trade_state(b: &[u8]) -> Result<VillagerTradeSnapshot, StoreError> {
    let bad = |msg: &str| StoreError::BadRecord(format!("trade_states: {msg}"));
    if b.len() < HEADER_LEN {
        return Err(bad("truncated header"));
    }
    if b[0] != TRADE_STATE_VERSION {
        return Err(bad(&format!("unsupported version {}", b[0])));
    }
    let saved_tick = u64::from_be_bytes(take::<8>(b, 1)?);
    let has_last = b[9];
    if has_last > 1 {
        return Err(bad(&format!("bad has_last flag {has_last}")));
    }
    let last_raw = u64::from_be_bytes(take::<8>(b, 10)?);
    let restocks_today = i32::from_be_bytes(take::<4>(b, 18)?);
    let count = u32::from_be_bytes(take::<4>(b, 22)?) as usize;
    // 与协议 MAX_OFFERS(32) 同界，超界即损坏记录。
    if count > 32 {
        return Err(bad(&format!("offer count {count} out of range")));
    }
    if !(0..=2).contains(&restocks_today) {
        return Err(bad(&format!("restocks_today {restocks_today} out of range")));
    }
    if b.len() != HEADER_LEN + count * OFFER_LEN {
        return Err(bad("length mismatch (truncated or trailing bytes)"));
    }
    let mut offers = Vec::with_capacity(count);
    let mut off = HEADER_LEN;
    for _ in 0..count {
        let uses = i32::from_be_bytes(take::<4>(b, off)?);
        let stock = i32::from_be_bytes(take::<4>(b, off + 4)?);
        let special_price = i32::from_be_bytes(take::<4>(b, off + 8)?);
        let demand = i32::from_be_bytes(take::<4>(b, off + 12)?);
        if uses < 0 || stock < 0 {
            return Err(bad("negative uses/stock"));
        }
        offers.push(TradeUseState { uses, stock, special_price, demand });
        off += OFFER_LEN;
    }
    Ok(VillagerTradeSnapshot {
        saved_tick,
        last_restock_tick: (has_last == 1).then_some(last_raw),
        restocks_today,
        offers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trading::villager_trade_specs;

    fn tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mc-p121-store-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn snap() -> VillagerTradeSnapshot {
        let offers = villager_trade_specs()
            .iter()
            .enumerate()
            .map(|(i, spec)| {
                let mut st = TradeUseState::new(spec);
                if i == 0 {
                    st.uses = 3;
                    st.stock = spec.stock - 3;
                    st.demand = -8;
                }
                st
            })
            .collect();
        VillagerTradeSnapshot {
            saved_tick: 4242,
            last_restock_tick: Some(4000),
            restocks_today: 1,
            offers,
        }
    }

    /// P121：旧库（无 trade_states）读空兼容 + roundtrip/重开存活 + 删除 +
    /// 截断/尾随/坏版本/负计数拒绝。
    #[test]
    fn trade_states_roundtrip_survives_reopen_and_missing_is_none() {
        let dir = tmp("trade");
        let seed = 121;
        let s = WorldStore::open(&dir, seed).unwrap();
        // 旧档兼容：从未写过交易状态的村民读回 None（默认满库存），全表为空。
        assert_eq!(s.load_trade_state(1000).unwrap(), None);
        assert!(s.load_all_trade_states().unwrap().is_empty());
        // entities/players 旧式存取不受新表影响。
        let mut inv = crate::PlayerInventory::new();
        inv.add_item(crate::drops::ITEM_STONE, 3);
        s.save_player("legacy-player", &inv).unwrap();
        assert_eq!(s.load_trade_state(1000).unwrap(), None);

        let sample = snap();
        s.save_trade_state(1000, &sample).unwrap();
        assert_eq!(s.load_trade_state(1000).unwrap(), Some(sample.clone()));
        assert_eq!(s.load_all_trade_states().unwrap(), vec![(1000, sample.clone())]);
        // 无补货记录（last=None）同样往返。
        let mut snap2 = snap();
        snap2.last_restock_tick = None;
        snap2.restocks_today = 0;
        s.save_trade_state(1001, &snap2).unwrap();
        assert_eq!(s.load_trade_state(1001).unwrap(), Some(snap2));
        drop(s);
        let reopened = WorldStore::open(&dir, seed).unwrap();
        assert_eq!(reopened.load_trade_state(1000).unwrap(), Some(sample));
        // 删除后缺键回 None（死亡清理口径）。
        reopened.delete_trade_state(1000).unwrap();
        assert_eq!(reopened.load_trade_state(1000).unwrap(), None);
        assert_eq!(reopened.load_all_trade_states().unwrap().len(), 1);

        let bytes = encode_trade_state(&snap());
        assert!(decode_trade_state(&bytes[..bytes.len() - 1]).is_err());
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(decode_trade_state(&trailing).is_err());
        let mut bad_ver = bytes.clone();
        bad_ver[0] = 99;
        assert!(decode_trade_state(&bad_ver).is_err());
        let mut neg = snap();
        neg.offers[0].uses = -1;
        assert!(decode_trade_state(&encode_trade_state(&neg)).is_err());
        let mut bad_count = snap();
        bad_count.restocks_today = 9;
        assert!(decode_trade_state(&encode_trade_state(&bad_count)).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
