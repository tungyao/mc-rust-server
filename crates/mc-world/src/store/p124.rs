//! P124：全服 gamerule 四条真系统的 redb 落盘（meta 四键组，仿 P122 六键组）。
//!
//! 存储形态理由：gamerule 是世界级单例元数据（全服一份、共 4 个 bool），与
//! `world_time`/`weather`/P122 自动循环键组同类——放既有 `meta` 表按规则名
//! 一键一组、值 u64 BE（0/1，与既有 meta 编码一致），单条规则一个写事务、
//! 整体四条一个写事务；旧库缺键直接回原版缺省（见 [`crate::gamerules`]），
//! 只增键不改表布局，不递增 `SCHEMA_VERSION`（P53 `stats`/P121
//! `trade_states` 同先例：新键/新表缺失视为空、旧库可读）。不另建独立表是
//! 因为没有按实体单键即时写的诉求（与 P121 交易按 entity_id 独立成表不同），
//! meta 组与同为单例的世界时间状态同点恢复最省事。
use super::*;
use crate::gamerules::{
    GameRuleValues, RULE_DO_DAYLIGHT_CYCLE, RULE_DO_WEATHER_CYCLE, RULE_KEEP_INVENTORY,
    RULE_MOB_GRIEFING,
};

/// 规则名 → meta 键（未知规则 `None`）。
fn gamerule_meta_key(rule: &str) -> Option<&'static str> {
    match rule {
        RULE_DO_DAYLIGHT_CYCLE => Some(META_GAMERULE_DO_DAYLIGHT_CYCLE),
        RULE_DO_WEATHER_CYCLE => Some(META_GAMERULE_DO_WEATHER_CYCLE),
        RULE_MOB_GRIEFING => Some(META_GAMERULE_MOB_GRIEFING),
        RULE_KEEP_INVENTORY => Some(META_GAMERULE_KEEP_INVENTORY),
        _ => None,
    }
}

impl WorldStore {
    /// 读单条 gamerule：缺键返回 `None`（调用方按原版缺省），未知规则名
    /// 同样返回 `None`（不报错，与执行层“未知规则”口径一致）。
    pub fn gamerule(&self, rule: &str) -> Result<Option<bool>, StoreError> {
        let Some(key) = gamerule_meta_key(rule) else {
            return Ok(None);
        };
        Ok(meta_u64_read(&self.db, key)?.map(|v| v != 0))
    }

    /// 写单条 gamerule（一个写事务）；未知规则名返回 `Ok(None)` 且不写盘。
    pub fn set_gamerule(&self, rule: &str, value: bool) -> Result<Option<bool>, StoreError> {
        let Some(key) = gamerule_meta_key(rule) else {
            return Ok(None);
        };
        let byte = u64::from(value).to_be_bytes();
        self.with_write(|tx, _| meta_put(tx, key, byte.as_slice()))?;
        Ok(Some(value))
    }

    /// 读全量四条（启动恢复用）：任一键缺失按该条原版缺省，旧库（四键皆缺）
    /// 整组回缺省——兼容读，不写盘补键（下次显式 set 才落键）。
    pub fn gamerules(&self) -> Result<GameRuleValues, StoreError> {
        let defaults = GameRuleValues::default();
        let read_one = |key: &str, default: bool| -> Result<bool, StoreError> {
            Ok(meta_u64_read(&self.db, key)?.map(|v| v != 0).unwrap_or(default))
        };
        Ok(GameRuleValues {
            do_daylight_cycle: read_one(META_GAMERULE_DO_DAYLIGHT_CYCLE, defaults.do_daylight_cycle)?,
            do_weather_cycle: read_one(META_GAMERULE_DO_WEATHER_CYCLE, defaults.do_weather_cycle)?,
            mob_griefing: read_one(META_GAMERULE_MOB_GRIEFING, defaults.mob_griefing)?,
            keep_inventory: read_one(META_GAMERULE_KEEP_INVENTORY, defaults.keep_inventory)?,
        })
    }

    /// 写全量四条（单个写事务四键，与逐条 `set_gamerule` 同编码）。
    pub fn set_gamerules(&self, values: &GameRuleValues) -> Result<(), StoreError> {
        let entries: [(&str, u64); 4] = [
            (META_GAMERULE_DO_DAYLIGHT_CYCLE, u64::from(values.do_daylight_cycle)),
            (META_GAMERULE_DO_WEATHER_CYCLE, u64::from(values.do_weather_cycle)),
            (META_GAMERULE_MOB_GRIEFING, u64::from(values.mob_griefing)),
            (META_GAMERULE_KEEP_INVENTORY, u64::from(values.keep_inventory)),
        ];
        self.with_write(|tx, _| {
            for (key, value) in entries {
                meta_put(tx, key, value.to_be_bytes().as_slice())?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mc-p124-store-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// P124：缺键默认 + 逐条写读 + 全量写 + 重开存活 + 未知规则不写盘 +
    /// 旧库部分键（只写一条）兼容（其余仍回原版缺省）。
    #[test]
    fn gamerules_roundtrip_survives_reopen_and_missing_keys_default() {
        let dir = tmp("rules");
        let seed = 124;
        let modified = GameRuleValues {
            do_daylight_cycle: false,
            do_weather_cycle: true,
            mob_griefing: false,
            keep_inventory: true,
        };
        {
            let store = WorldStore::open(&dir, seed).unwrap();
            // 旧库：四键皆缺 → 整组原版缺省，逐条读回 None（缺键语义）。
            assert_eq!(store.gamerules().unwrap(), GameRuleValues::default());
            assert_eq!(store.gamerule(RULE_KEEP_INVENTORY).unwrap(), None);
            assert_eq!(store.gamerule(RULE_DO_DAYLIGHT_CYCLE).unwrap(), None);
            // 逐条写：返回新值，读回一致；未写的仍缺键回缺省。
            assert_eq!(store.set_gamerule(RULE_KEEP_INVENTORY, true).unwrap(), Some(true));
            assert_eq!(store.gamerule(RULE_KEEP_INVENTORY).unwrap(), Some(true));
            let partial = store.gamerules().unwrap();
            assert!(partial.keep_inventory);
            assert!(partial.do_daylight_cycle && partial.do_weather_cycle && partial.mob_griefing);
            // 全量写覆盖四条。
            store.set_gamerules(&modified).unwrap();
            assert_eq!(store.gamerules().unwrap(), modified);
            assert_eq!(store.gamerule(RULE_DO_DAYLIGHT_CYCLE).unwrap(), Some(false));
            assert_eq!(store.gamerule(RULE_DO_WEATHER_CYCLE).unwrap(), Some(true));
            assert_eq!(store.gamerule(RULE_MOB_GRIEFING).unwrap(), Some(false));
            // 未知规则：读 None、写 Ok(None) 且不改动既有键组。
            assert_eq!(store.gamerule("doFireTick").unwrap(), None);
            assert_eq!(store.set_gamerule("doFireTick", false).unwrap(), None);
            assert_eq!(store.set_gamerule("noSuchRule_xyz", true).unwrap(), None);
            assert_eq!(store.gamerules().unwrap(), modified);
        }
        // 重开：四条按落盘值恢复（重启连续口径）。
        let reopened = WorldStore::open(&dir, seed).unwrap();
        assert_eq!(reopened.gamerules().unwrap(), modified);
        // 写回原版缺省同样落盘（恢复默认 = 显式键值，而非删键回缺省）。
        reopened.set_gamerules(&GameRuleValues::default()).unwrap();
        assert_eq!(reopened.gamerule(RULE_KEEP_INVENTORY).unwrap(), Some(false));
        assert_eq!(reopened.gamerule(RULE_DO_DAYLIGHT_CYCLE).unwrap(), Some(true));
        drop(reopened);

        // 旧档兼容：只存在单键的库，其余三条回缺省（部分键组不整组失效）。
        let dir2 = tmp("partial");
        {
            let legacy = WorldStore::open(&dir2, seed).unwrap();
            legacy.set_gamerule(RULE_MOB_GRIEFING, false).unwrap();
        }
        let legacy = WorldStore::open(&dir2, seed).unwrap();
        assert_eq!(
            legacy.gamerules().unwrap(),
            GameRuleValues { mob_griefing: false, ..GameRuleValues::default() }
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir2);
    }
}
