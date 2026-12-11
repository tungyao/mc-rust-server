//! P114：per-player 活跃药水效果 redb 扩展（独立 `mob_effects` 表，拆分避预算）。
//! 不改 `players` 记录 v1–v5 布局；旧库缺表/缺键视为空（默认无效果），
//! 不递增 SCHEMA_VERSION（与 P53 `stats` / P54 `block_entities` / P103
//! `advancements` 同先例）。旧 `.dat` v1–v6 布局一字不改。
use super::*;
use crate::potion_effects::ActiveMobEffect;

impl WorldStore {
    /// P114：整份保存某身份的活跃效果快照（空表写计数 0 记录，覆盖旧快照）。
    /// `saved_tick` 为保存时刻的全服全局 tick（恢复时按差值扣剩余，见
    /// `mc_world::potion_effects::restored_effects`）。
    pub fn save_mob_effects(
        &self,
        identity: &str,
        saved_tick: u64,
        effects: &[ActiveMobEffect],
    ) -> Result<(), StoreError> {
        if identity.is_empty() {
            return Ok(());
        }
        let bytes = encode_mob_effects(saved_tick, effects);
        self.with_write(|tx, _seq| {
            let mut t = tx.open_table(MOB_EFFECTS)?;
            t.insert(identity, bytes.as_slice())?;
            Ok(())
        })
    }

    /// P114：按身份读活跃效果快照；缺表/缺键都返回 None（旧档兼容：
    /// 无记录 = 无效果）。损坏记录返回 Err（调用方回退无效果，不断会话）。
    pub fn load_mob_effects(
        &self,
        identity: &str,
    ) -> Result<Option<(u64, Vec<ActiveMobEffect>)>, StoreError> {
        if identity.is_empty() {
            return Ok(None);
        }
        let tx = self.db.begin_read()?;
        let Ok(t) = tx.open_table(MOB_EFFECTS) else {
            return Ok(None);
        };
        match t.get(identity)? {
            Some(g) => Ok(Some(decode_mob_effects(g.value())?)),
            None => Ok(None),
        }
    }
}

/// P114 效果快照值编码：`saved_tick u64be | count u32be | 每条 21B`
/// （`effect_id i32be | amplifier i32be | duration i32be | remaining i32be |
/// elapsed i32be | flags i8`）。条目内按 effect_id 升序去重（同 id 留首见，
/// 调用方快照已按单 id 一条，防御重复写入）。
fn encode_mob_effects(saved_tick: u64, effects: &[ActiveMobEffect]) -> Vec<u8> {
    let mut sorted: Vec<&ActiveMobEffect> = effects.iter().collect();
    sorted.sort_by_key(|e| e.effect_id);
    sorted.dedup_by_key(|e| e.effect_id);
    let mut b = Vec::with_capacity(12 + sorted.len() * 21);
    b.extend_from_slice(&saved_tick.to_be_bytes());
    b.extend_from_slice(&(sorted.len() as u32).to_be_bytes());
    for e in sorted {
        b.extend_from_slice(&e.effect_id.to_be_bytes());
        b.extend_from_slice(&e.amplifier.to_be_bytes());
        b.extend_from_slice(&e.duration.to_be_bytes());
        b.extend_from_slice(&e.remaining.to_be_bytes());
        b.extend_from_slice(&e.elapsed.to_be_bytes());
        b.push(e.flags as u8);
    }
    b
}

fn decode_mob_effects(b: &[u8]) -> Result<(u64, Vec<ActiveMobEffect>), StoreError> {
    let bad = |msg: &str| StoreError::BadRecord(format!("mob_effects: {msg}"));
    if b.len() < 12 {
        return Err(bad("truncated header"));
    }
    let saved_tick = u64::from_be_bytes(take::<8>(b, 0)?);
    let count = u32::from_be_bytes(take::<4>(b, 8)?) as usize;
    // 效果注册表上限 40 种（0..=39），超界即损坏记录。
    if count > 40 {
        return Err(bad(&format!("count {count} out of range")));
    }
    let mut off = 12usize;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        if b.len() < off + 21 {
            return Err(bad("truncated effect entry"));
        }
        let effect_id = i32::from_be_bytes(take::<4>(b, off)?);
        let amplifier = i32::from_be_bytes(take::<4>(b, off + 4)?);
        let duration = i32::from_be_bytes(take::<4>(b, off + 8)?);
        let remaining = i32::from_be_bytes(take::<4>(b, off + 12)?);
        let elapsed = i32::from_be_bytes(take::<4>(b, off + 16)?);
        let flags = b[off + 20] as i8;
        off += 21;
        if crate::potion_effects::mob_effect_name(effect_id).is_none() {
            return Err(bad(&format!("unknown effect id {effect_id}")));
        }
        if !(0..=255).contains(&amplifier) {
            return Err(bad(&format!("amplifier {amplifier} out of range")));
        }
        if duration == 0 || duration < -1 || remaining == 0 || remaining < -1 {
            return Err(bad(&format!(
                "bad duration/remaining {duration}/{remaining}"
            )));
        }
        if elapsed < 0 {
            return Err(bad(&format!("negative elapsed {elapsed}")));
        }
        if flags & !0x0f != 0 {
            return Err(bad(&format!("flags {flags:#x} has bits above low nibble")));
        }
        out.push(ActiveMobEffect {
            effect_id,
            amplifier,
            duration,
            remaining,
            elapsed,
            flags,
        });
    }
    if off != b.len() {
        return Err(bad("trailing bytes"));
    }
    Ok((saved_tick, out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::potion_effects::{
        ActiveMobEffect, EFFECT_FLAGS_POTION, EFFECT_SPEED, EFFECT_STRENGTH,
    };

    fn tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mc-p114-store-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// P114：旧库（无 mob_effects 记录）读为空——兼容口径的入口断言；
    /// roundtrip + 重开存活 + 空表覆盖 + 截断/非法拒绝。
    #[test]
    fn mob_effects_roundtrip_survives_reopen_and_missing_is_none() {
        let dir = tmp("effects");
        let seed = 114;
        let s = WorldStore::open(&dir, seed).unwrap();
        // 旧档兼容：从未写过效果的身份读回 None（默认无效果），不报错。
        assert_eq!(s.load_mob_effects("nobody").unwrap(), None);
        // players 记录不受新表影响：旧式存取仍逐字节可用。
        let mut inv = crate::PlayerInventory::new();
        inv.add_item(crate::drops::ITEM_STONE, 3);
        s.save_player("legacy-player", &inv).unwrap();
        assert_eq!(
            s.load_player("legacy-player").unwrap().unwrap().get(36),
            Some((crate::drops::ITEM_STONE, 3))
        );
        assert_eq!(s.load_mob_effects("legacy-player").unwrap(), None);

        let effects = vec![
            ActiveMobEffect {
                effect_id: EFFECT_STRENGTH,
                amplifier: 1,
                duration: 1800,
                remaining: 1700,
                elapsed: 100,
                flags: EFFECT_FLAGS_POTION,
            },
            ActiveMobEffect {
                effect_id: EFFECT_SPEED,
                amplifier: 0,
                duration: -1,
                remaining: -1,
                elapsed: 55,
                flags: EFFECT_FLAGS_POTION,
            },
        ];
        s.save_mob_effects("uuid-a", 1000, &effects).unwrap();
        let (tick, back) = s.load_mob_effects("uuid-a").unwrap().unwrap();
        assert_eq!(tick, 1000);
        // 编码内按 effect_id 升序（speed=0 在 strength=4 前）。
        assert_eq!(back, vec![effects[1], effects[0]]);
        // 空快照覆盖：旧效果清除。
        s.save_mob_effects("uuid-a", 2000, &[]).unwrap();
        assert_eq!(
            s.load_mob_effects("uuid-a").unwrap(),
            Some((2000, Vec::new()))
        );
        s.save_mob_effects("uuid-a", 3000, &effects).unwrap();
        drop(s);
        let reopened = WorldStore::open(&dir, seed).unwrap();
        let (tick, back) = reopened.load_mob_effects("uuid-a").unwrap().unwrap();
        assert_eq!(tick, 3000);
        assert_eq!(back, vec![effects[1], effects[0]]);

        let bytes = encode_mob_effects(7, &effects);
        assert!(decode_mob_effects(&bytes[..bytes.len() - 1]).is_err());
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(decode_mob_effects(&trailing).is_err());
        assert!(decode_mob_effects(&[]).is_err());
        let bad_effect = vec![ActiveMobEffect {
            effect_id: 999,
            ..effects[0]
        }];
        assert!(decode_mob_effects(&encode_mob_effects(0, &bad_effect)).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
