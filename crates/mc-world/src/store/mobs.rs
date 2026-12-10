//! store/mobs: P102 redb `entities` 表（活体生物持久化，只兼容 26.3/777）。
//!
//! 表语义：key = entity_id（i32 BE 语义由 redb i32 key 类型承载），
//! value = [`crate::mob::MobRecord`] 的 v1 编码（类型/坐标/锚点/hp/baby/名字/年龄）。
//! 整表替换写（save 时一个事务清表+全量插入）保证与内存池严格一致；
//! 旧库无此表时读取按空处理（与 `stats` 表同口径惰性建表），不递增
//! SCHEMA_VERSION（只增表不改旧表布局，旧存档逐字节仍可读）。

use super::{StoreError, WorldStore};
use crate::mob::MobRecord;
use redb::{ReadableTable, TableDefinition};

const ENTITIES: TableDefinition<i32, &[u8]> = TableDefinition::new("entities");

impl WorldStore {
    /// 全量替换活体生物表（一个写事务）。`records` 应为当前内存池快照。
    pub fn save_mobs(&self, records: &[MobRecord]) -> Result<usize, StoreError> {
        self.with_write(|tx, _seq| {
            {
                let mut t = tx.open_table(ENTITIES)?;
                // 清表：先收集旧 key 再删（避免迭代中修改）。
                let old_keys: Vec<i32> = t
                    .iter()?
                    .map(|e| e.map(|(k, _)| k.value()))
                    .collect::<Result<Vec<_>, _>>()?;
                for k in old_keys {
                    t.remove(k)?;
                }
                for rec in records {
                    let bytes = rec.encode();
                    t.insert(rec.id, bytes.as_slice())?;
                }
            }
            Ok(records.len())
        })
    }

    /// 读全部活体生物（按 entity_id 升序；旧库缺表视为空）。
    pub fn load_mobs(&self) -> Result<Vec<MobRecord>, StoreError> {
        let tx = self.db.begin_read()?;
        let t = match tx.open_table(ENTITIES) {
            Ok(t) => t,
            Err(_) => return Ok(Vec::new()),
        };
        let mut out = Vec::new();
        for item in t.iter()? {
            let (k, v) = item?;
            let _ = k.value();
            let rec = MobRecord::decode(v.value())
                .map_err(|e| StoreError::BadRecord(format!("entities decode: {e}")))?;
            out.push(rec);
        }
        out.sort_by_key(|r| r.id);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mob::spec_by_name;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn mobs_survive_reopen_and_replace_is_atomic() {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("mc-p102-store-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let pig = spec_by_name("pig").unwrap().entity_type_id;
        let cow = spec_by_name("cow").unwrap().entity_type_id;
        {
            let s = WorldStore::open(&dir, 102).unwrap();
            // 旧库无 entities 表：读为空，不报错。
            assert!(s.load_mobs().unwrap().is_empty());
            let recs = vec![
                MobRecord {
                    id: 1000,
                    entity_type_id: pig,
                    pos: (1.5, 66.0, 2.5),
                    anchor: (1.5, 66.0, 2.5),
                    yaw: 90.0,
                    pitch: 0.0,
                    hp: 7.0,
                    baby: false,
                    custom_name: None,
                    age_ticks: 123,
                },
                MobRecord {
                    id: 1007,
                    entity_type_id: cow,
                    pos: (-3.5, 65.0, 9.5),
                    anchor: (-3.5, 65.0, 9.5),
                    yaw: 0.0,
                    pitch: 0.0,
                    hp: 10.0,
                    baby: true,
                    custom_name: Some("Bessie".into()),
                    age_ticks: 0,
                },
            ];
            assert_eq!(s.save_mobs(&recs).unwrap(), 2);
            let back = s.load_mobs().unwrap();
            assert_eq!(back, recs);
            // 整表替换：只剩第二只（死亡/清除后不应复活）。
            assert_eq!(s.save_mobs(&recs[1..]).unwrap(), 1);
            assert_eq!(s.load_mobs().unwrap(), recs[1..]);
        }
        {
            let s = WorldStore::open(&dir, 102).unwrap();
            let back = s.load_mobs().unwrap();
            assert_eq!(back.len(), 1);
            assert_eq!(back[0].id, 1007);
            assert_eq!(back[0].custom_name.as_deref(), Some("Bessie"));
        }
        let _: PathBuf = dir.clone();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
