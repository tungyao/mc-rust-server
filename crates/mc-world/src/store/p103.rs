//! P103：per-player 成就进度 redb 扩展（独立 `advancements` 表，拆分避预算）。
//! 不改 `players` 记录 v1–v4 布局；旧库缺表视为空，不递增 SCHEMA_VERSION
//! （与 P53 `stats` / P54 `block_entities` 同先例）。
use super::*;

impl WorldStore {
    /// P103：整份保存某身份的成就进度（旧库缺表由 `open_table` 惰性建表）。
    /// `entries` 期望已按 (adv, crit) 排序去重；空条目写空记录（计数 0）。
    pub fn save_advancements(
        &self,
        identity: &str,
        entries: &[(String, String, i64)],
    ) -> Result<(), StoreError> {
        if identity.is_empty() {
            return Ok(());
        }
        let bytes = encode_advancements(entries);
        self.with_write(|tx, _seq| {
            let mut t = tx.open_table(ADVANCEMENTS)?;
            t.insert(identity, bytes.as_slice())?;
            Ok(())
        })
    }

    /// P116：该身份在 `advancements` 表内是否有行（管理端区分"有过进度落盘"
    /// 与"从未有记录"）；缺表/缺键/读失败都返回 false（不报错，与读口径一致）。
    pub fn has_advancements(&self, identity: &str) -> bool {
        if identity.is_empty() {
            return false;
        }
        let Ok(tx) = self.db.begin_read() else { return false };
        let Ok(t) = tx.open_table(ADVANCEMENTS) else { return false };
        matches!(t.get(identity), Ok(Some(_)))
    }

    /// P103：按身份读成就进度；缺表/缺键都视为空（旧档兼容）。
    pub fn load_advancements(
        &self,
        identity: &str,
    ) -> Result<Vec<(String, String, i64)>, StoreError> {
        if identity.is_empty() {
            return Ok(Vec::new());
        }
        let tx = self.db.begin_read()?;
        let Ok(t) = tx.open_table(ADVANCEMENTS) else {
            return Ok(Vec::new());
        };
        match t.get(identity)? {
            Some(g) => decode_advancements(g.value()),
            None => Ok(Vec::new()),
        }
    }
}

/// P103 成就进度值编码：`count u32be` + 每条
/// `adv_len u16be + adv utf8 + crit_len u16be + crit utf8 + date_ms i64be`。
/// 条目由调用方按 (adv, crit) 排序去重后传入；解码逐字段校验截断。
fn encode_advancements(entries: &[(String, String, i64)]) -> Vec<u8> {
    let mut b = Vec::with_capacity(4 + entries.len() * 24);
    b.extend_from_slice(&(entries.len() as u32).to_be_bytes());
    for (adv, crit, date_ms) in entries {
        b.extend_from_slice(&(adv.len() as u16).to_be_bytes());
        b.extend_from_slice(adv.as_bytes());
        b.extend_from_slice(&(crit.len() as u16).to_be_bytes());
        b.extend_from_slice(crit.as_bytes());
        b.extend_from_slice(&date_ms.to_be_bytes());
    }
    b
}

fn decode_advancements(b: &[u8]) -> Result<Vec<(String, String, i64)>, StoreError> {
    let bad = |msg: &str| StoreError::BadRecord(format!("advancements: {msg}"));
    if b.len() < 4 {
        return Err(bad("truncated count"));
    }
    let count = u32::from_be_bytes(take::<4>(b, 0)?) as usize;
    let mut off = 4usize;
    let read_str = |off: &mut usize| -> Result<String, StoreError> {
        if b.len() < *off + 2 {
            return Err(bad("truncated len"));
        }
        let len = u16::from_be_bytes([b[*off], b[*off + 1]]) as usize;
        *off += 2;
        if b.len() < *off + len {
            return Err(bad("truncated string"));
        }
        let s = std::str::from_utf8(&b[*off..*off + len])
            .map_err(|_| bad("invalid utf8"))?
            .to_owned();
        *off += len;
        Ok(s)
    };
    let mut out = Vec::with_capacity(count.min(4096));
    for _ in 0..count {
        let adv = read_str(&mut off)?;
        let crit = read_str(&mut off)?;
        if b.len() < off + 8 {
            return Err(bad("truncated date"));
        }
        let date_ms = i64::from_be_bytes(take::<8>(b, off)?);
        off += 8;
        out.push((adv, crit, date_ms));
    }
    if off != b.len() {
        return Err(bad("trailing bytes"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mc-p103-store-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// P103：advancements 表 roundtrip + 重开存活 + 缺键为空 + 截断拒绝。
    #[test]
    fn advancements_roundtrip_survives_reopen_and_missing_is_empty() {
        let dir = tmp("p103-advancements");
        let seed = 913;
        let s = WorldStore::open(&dir, seed).unwrap();
        assert!(s.load_advancements("nobody").unwrap().is_empty(), "missing key must be empty");
        assert!(!s.has_advancements("uuid-a"), "missing table/key must not report a row");
        assert!(!s.has_advancements(""), "empty identity never has a row");
        let entries = vec![
            ("minecraft:adventure/root".to_string(), "killed_by_something".to_string(), 1_700_000_000_000i64),
            ("minecraft:story/mine_stone".to_string(), "get_stone".to_string(), 1_700_000_100_000i64),
        ];
        s.save_advancements("uuid-a", &entries).unwrap();
        assert!(s.has_advancements("uuid-a"), "saved identity must report a row");
        assert_eq!(s.load_advancements("uuid-a").unwrap(), entries);
        s.save_advancements("uuid-a", &[]).unwrap();
        assert!(s.has_advancements("uuid-a"), "empty save still writes a (count=0) row");
        assert!(s.load_advancements("uuid-a").unwrap().is_empty(), "empty save must clear");
        s.save_advancements("uuid-a", &entries).unwrap();
        drop(s);
        let reopened = WorldStore::open(&dir, seed).unwrap();
        assert_eq!(reopened.load_advancements("uuid-a").unwrap(), entries);
        let bytes = encode_advancements(&entries);
        assert_eq!(decode_advancements(&bytes).unwrap(), entries);
        assert!(decode_advancements(&bytes[..bytes.len() - 1]).is_err());
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(decode_advancements(&trailing).is_err());
        assert!(decode_advancements(&[]).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
