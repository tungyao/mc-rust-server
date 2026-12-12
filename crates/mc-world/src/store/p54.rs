//! P54 批次 1 基础设施的 redb 扩展（A5 journal 运维 / A6 时间天气 / A8 工作台会话）。
//! 只增表/增 meta 键：SCHEMA_VERSION 不变，P53 `stats` 表与 v4 存档布局逐字节不变。
use super::*;

/// P122：自动昼夜循环位置（meta 六键组，与 `world_time`/`weather` 同落盘点）。
/// 各 tick 数字段均非负（写入时钳 0）；`weather_until=0` 表示无显式到期。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorldTimeCycleRecord {
    /// 已流逝自动 tick 数（手动让位期冻结）。
    pub elapsed: i64,
    /// 当前种子天气段索引（第 0 段恒晴，见 `world_time` 派生文档）。
    pub segment_index: u64,
    /// 当前段天气码（`Weather::code`；手动让位到期恢复的目标天气）。
    pub segment_weather: u8,
    /// 当前段剩余 tick（手动让位期冻结）。
    pub segment_remaining: i64,
    /// 手动让位剩余 tick（0 = 自动段正在计时）。
    pub manual_remaining: i64,
    /// 显式 duration 的到期昼夜 tick（展示/旧口径字段，0 = 无）。
    pub weather_until: i64,
}

/// P54 A8：一个逻辑容器的 10 槽快照（服务端纯落盘，不发 `0x06`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CraftSnapshot {
    /// 稳定 UUID（存档主键口径，与 players/stats 一致）。
    pub owner: String,
    pub pos: (i32, i32, i32),
    /// Unix 秒；后台 `last_saved` 展示用。
    pub last_saved: u64,
    /// 槽 0 结果 + 1..=9 合成格（背包部分仍在 players 表）。
    pub grid: [Option<(i32, i32)>; 10],
}

/// 逻辑容器键：与 `MutableWorld` 坐标无关，按稳定 UUID + 容器坐标定位。
pub fn craft_container_key(owner: &str, pos: (i32, i32, i32)) -> String {
    format!("craft9|{owner}|{},{},{}", pos.0, pos.1, pos.2)
}

/// P70：其它会话/共享状态的键。切石机/炉子/锻造/酿造按稳定 UUID + 方块坐标
/// （与 craft9 同口径，避免串料）；营火全服唯一，按方块坐标（无 owner）。
pub fn stone_session_key(owner: &str, pos: (i32, i32, i32)) -> String {
    format!("stone|{owner}|{},{},{}", pos.0, pos.1, pos.2)
}

/// P70：炉子快照键（含 kind，见值编码）。
pub fn furnace_session_key(owner: &str, pos: (i32, i32, i32)) -> String {
    format!("furnace|{owner}|{},{},{}", pos.0, pos.1, pos.2)
}

/// P70：锻造台快照键。
pub fn smith_session_key(owner: &str, pos: (i32, i32, i32)) -> String {
    format!("smith|{owner}|{},{},{}", pos.0, pos.1, pos.2)
}

/// P113：附魔台会话快照键（与 stone/furnace/smith/brew 同口径：
/// 同表 `block_entities`、`<kind>|<owner>|pos` 前缀；值编码见
/// mc-network `session_persist::encode_enchant`）。
pub fn enchant_session_key(owner: &str, pos: (i32, i32, i32)) -> String {
    format!("enchant|{owner}|{},{},{}", pos.0, pos.1, pos.2)
}

/// P127：铁砧会话快照键（与 enchant 同口径：`<kind>|<owner>|pos`；
/// 值编码见 mc-network `session_persist::encode_anvil`，双槽带组件）。
pub fn anvil_session_key(owner: &str, pos: (i32, i32, i32)) -> String {
    format!("anvil|{owner}|{},{},{}", pos.0, pos.1, pos.2)
}

/// P70：酿造台快照键。
pub fn brew_session_key(owner: &str, pos: (i32, i32, i32)) -> String {
    format!("brew|{owner}|{},{},{}", pos.0, pos.1, pos.2)
}

/// P70：营火共享状态键（全服唯一，不分 owner）。
pub fn campfire_state_key(pos: (i32, i32, i32)) -> String {
    format!("campfire|{},{},{}", pos.0, pos.1, pos.2)
}

/// P96：箱子内容键（全服唯一、不分 owner）。理由：箱子内容是方块坐标的
/// 物理属性，任何玩家打开同一坐标必须看到同一份 27 槽（抄营火共享口径，
/// 不抄炉子/切石机的 `<kind>|<owner>|pos` 按玩家分键——那会让两名玩家
/// 打开同一箱子各看各的一份、落盘互相覆盖）。
pub fn chest_state_key(pos: (i32, i32, i32)) -> String {
    format!("chest|{},{},{}", pos.0, pos.1, pos.2)
}

/// P126：末影箱异空间键（按玩家，不按坐标）。与 `chest|...` 共用同一张
/// `block_entities` 表、只换前缀的理由：沿用 P70/P96 在同表加前缀的先例
/// （`save/load_raw_block_entity` 现成、旧库缺键默认空箱、扫描互不串扰），
/// 不另立表、不升 SCHEMA_VERSION。键形为 `ender|<identity>`，其中 identity
/// 是双键镜像的一把身份（稳定 UUID 主键 / 用户名镜像，见 mc-network
/// `drop_state::ender_chest` 的落盘口径，与背包/成就 P59/P103 一致）；
/// 单玩家恰好一把异空间 27 槽，与被打开的方块坐标无关。
pub fn ender_chest_key(identity: &str) -> String {
    format!("ender|{identity}")
}

fn encode_craft_snapshot(s: &CraftSnapshot) -> Vec<u8> {
    let mut out = Vec::new();
    let owner = s.owner.as_bytes();
    out.extend_from_slice(&(owner.len() as u16).to_be_bytes());
    out.extend_from_slice(owner);
    for v in [s.pos.0, s.pos.1, s.pos.2] {
        out.extend_from_slice(&v.to_be_bytes());
    }
    out.extend_from_slice(&s.last_saved.to_be_bytes());
    for stack in s.grid {
        match stack {
            Some((id, count)) => {
                out.push(1);
                out.extend_from_slice(&id.to_be_bytes());
                out.extend_from_slice(&count.to_be_bytes());
            }
            None => out.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0]),
        }
    }
    out
}

fn decode_craft_snapshot(bytes: &[u8]) -> Result<CraftSnapshot, StoreError> {
    let mut off = 0usize;
    let mut take = |n: usize| -> Result<&[u8], StoreError> {
        let end = off.checked_add(n).ok_or_else(|| StoreError::BadRecord("craft offset overflow".into()))?;
        let slice = bytes.get(off..end).ok_or_else(|| StoreError::BadRecord("craft snapshot truncated".into()))?;
        off = end;
        Ok(slice)
    };
    let owner_len = u16::from_be_bytes(take(2)?.try_into().unwrap()) as usize;
    let owner = String::from_utf8(take(owner_len)?.to_vec())
        .map_err(|_| StoreError::BadRecord("craft owner not utf8".into()))?;
    let mut pos = [0i32; 3];
    for p in &mut pos {
        *p = i32::from_be_bytes(take(4)?.try_into().unwrap());
    }
    let last_saved = u64::from_be_bytes(take(8)?.try_into().unwrap());
    let mut grid = [None; 10];
    for slot in &mut grid {
        let flag = take(1)?[0];
        let id = i32::from_be_bytes(take(4)?.try_into().unwrap());
        let count = i32::from_be_bytes(take(4)?.try_into().unwrap());
        if flag == 1 {
            *slot = Some((id, count));
        }
    }
    Ok(CraftSnapshot { owner, pos: (pos[0], pos[1], pos[2]), last_saved, grid })
}

impl WorldStore {
    // --- P54 A5：journal 运维（裁剪窗口 + 可观测统计） ---

    /// 只读统计：`(当前 seq, 保留条数, 最老 seq, 近似字节数)`。
    pub fn journal_stats(&self) -> Result<(u64, u64, u64, u64), StoreError> {
        let seq = self.journal_len()?;
        let tx = self.db.begin_read()?;
        let Ok(t) = tx.open_table(JOURNAL) else { return Ok((seq, 0, seq, 0)) };
        let mut count = 0u64;
        let mut oldest = seq;
        let mut bytes = 0u64;
        for item in t.iter()? {
            let (k, v) = item?;
            if count == 0 {
                oldest = k.value();
            }
            count += 1;
            bytes += 8 + v.value().len() as u64;
        }
        Ok((seq, count, oldest, bytes))
    }

    /// 按 seq 保留最近 `keep` 条（旧记录删除）。
    ///
    /// `blocks_flushed` 必须是调用方确认 `blocks` 已落盘的凭据（dirty=0）；
    /// 否则拒绝裁剪，避免日志是唯一尚未物化的编辑时丢数据。只在后台触发，
    /// 绝不占唯一 50ms ticker 的关键路径。
    pub fn trim_journal(&self, keep: u64, blocks_flushed: bool) -> Result<u64, StoreError> {
        if !blocks_flushed {
            return Err(StoreError::BadRecord("journal trim requires flushed blocks".into()));
        }
        let tx = self.db.begin_write()?;
        let seq = meta_u64(&tx, META_SEQ)?.unwrap_or(0);
        let cutoff = seq.saturating_sub(keep);
        let mut t = tx.open_table(JOURNAL)?;
        let mut removed = 0u64;
        let keys: Vec<u64> = t.iter()?
            .filter_map(|item| item.ok())
            .filter(|(k, _)| k.value() < cutoff)
            .map(|(k, _)| k.value())
            .collect();
        for k in keys {
            t.remove(k)?;
            removed += 1;
        }
        drop(t);
        tx.commit()?;
        Ok(removed)
    }

    // --- P54 A6：时间/天气持久化（meta 缺省值由 WorldTimeState 兜底） ---

    pub fn world_time(&self) -> Result<Option<i64>, StoreError> {
        Ok(meta_u64_read(&self.db, META_WORLD_TIME)?.map(|v| v as i64))
    }

    pub fn set_world_time(&self, tick: i64) -> Result<(), StoreError> {
        self.with_write(|tx, _| {
            let b = (tick.max(0) as u64).to_be_bytes();
            meta_put(tx, META_WORLD_TIME, b.as_slice())
        })
    }

    pub fn weather(&self) -> Result<Option<u8>, StoreError> {
        Ok(meta_u64_read(&self.db, META_WEATHER)?.map(|v| v as u8))
    }

    pub fn set_weather(&self, code: u8) -> Result<(), StoreError> {
        self.with_write(|tx, _| {
            let b = (code as u64).to_be_bytes();
            meta_put(tx, META_WEATHER, b.as_slice())
        })
    }

    /// P122：读自动循环位置组（任一键缺失 → None，旧档兼容恢复路径）。
    pub fn world_cycle(&self) -> Result<Option<WorldTimeCycleRecord>, StoreError> {
        let elapsed = meta_u64_read(&self.db, META_WORLD_ELAPSED)?;
        let segment_index = meta_u64_read(&self.db, META_WEATHER_SEGMENT)?;
        let segment_weather = meta_u64_read(&self.db, META_WEATHER_SEGMENT_WEATHER)?;
        let segment_remaining = meta_u64_read(&self.db, META_WEATHER_SEGMENT_LEFT)?;
        let manual_remaining = meta_u64_read(&self.db, META_WEATHER_MANUAL_LEFT)?;
        let weather_until = meta_u64_read(&self.db, META_WEATHER_UNTIL)?;
        match (elapsed, segment_index, segment_weather, segment_remaining, manual_remaining, weather_until) {
            (Some(elapsed), Some(segment_index), Some(segment_weather), Some(segment_remaining), Some(manual_remaining), Some(weather_until)) => {
                Ok(Some(WorldTimeCycleRecord {
                    elapsed: elapsed as i64,
                    segment_index,
                    segment_weather: segment_weather as u8,
                    segment_remaining: segment_remaining as i64,
                    manual_remaining: manual_remaining as i64,
                    weather_until: weather_until as i64,
                }))
            }
            _ => Ok(None),
        }
    }

    /// P122：写自动循环位置组（单事务六键，与 tick/weather 同一落盘点调用）。
    pub fn set_world_cycle(&self, cycle: &WorldTimeCycleRecord) -> Result<(), StoreError> {
        let entries: [(&str, u64); 6] = [
            (META_WORLD_ELAPSED, cycle.elapsed.max(0) as u64),
            (META_WEATHER_SEGMENT, cycle.segment_index),
            (META_WEATHER_SEGMENT_WEATHER, cycle.segment_weather as u64),
            (META_WEATHER_SEGMENT_LEFT, cycle.segment_remaining.max(0) as u64),
            (META_WEATHER_MANUAL_LEFT, cycle.manual_remaining.max(0) as u64),
            (META_WEATHER_UNTIL, cycle.weather_until.max(0) as u64),
        ];
        self.with_write(|tx, _| {
            for (key, value) in entries {
                meta_put(tx, key, value.to_be_bytes().as_slice())?;
            }
            Ok(())
        })
    }

    // --- P54 A8：工作台会话快照（不发 0x06，不碰背包/合成语义） ---

    pub fn save_craft_snapshot(&self, snapshot: &CraftSnapshot) -> Result<(), StoreError> {
        let key = craft_container_key(&snapshot.owner, snapshot.pos);
        let value = encode_craft_snapshot(snapshot);
        self.with_write(|tx, _| {
            let mut t = tx.open_table(BLOCK_ENTITIES)?;
            t.insert(key.as_str(), value.as_slice())?;
            Ok(())
        })
    }

    pub fn load_craft_snapshot(&self, key: &str) -> Result<Option<CraftSnapshot>, StoreError> {
        let tx = self.db.begin_read()?;
        let Ok(t) = tx.open_table(BLOCK_ENTITIES) else { return Ok(None) };
        match t.get(key)? {
            Some(v) => Ok(Some(decode_craft_snapshot(v.value())?)),
            None => Ok(None),
        }
    }

    pub fn delete_craft_snapshot(&self, key: &str) -> Result<bool, StoreError> {
        self.with_write(|tx, _| {
            let mut t = tx.open_table(BLOCK_ENTITIES)?;
            let exists = t.get(key)?.is_some();
            if exists {
                t.remove(key)?;
            }
            Ok(exists)
        })
    }

    /// 全部快照（后台列表/清空用）。
    /// P70：只收 `craft9|` 前缀；其它会话（stone/furnace/smith/brew/campfire）
    /// 同表不同前缀，由各自带前缀的扫描读取（见 `scan_block_entities`）。
    pub fn craft_snapshots(&self) -> Result<Vec<CraftSnapshot>, StoreError> {
        let tx = self.db.begin_read()?;
        let Ok(t) = tx.open_table(BLOCK_ENTITIES) else { return Ok(Vec::new()) };
        let mut out = Vec::new();
        for item in t.iter()? {
            let (k, v) = item?;
            if !k.value().starts_with("craft9|") {
                continue;
            }
            out.push(decode_craft_snapshot(v.value())?);
        }
        Ok(out)
    }

    // --- P70：会话快照通用 kv（stone/furnace/smith/brew/campfire 值编码见调用方） ---

    /// 存一条原始快照（调用方负责值编码；同键覆盖）。
    pub fn save_raw_block_entity(&self, key: &str, value: &[u8]) -> Result<(), StoreError> {
        self.with_write(|tx, _| {
            let mut t = tx.open_table(BLOCK_ENTITIES)?;
            t.insert(key, value)?;
            Ok(())
        })
    }

    /// 读一条原始快照（缺键返回 None；值原样返回，解码是调用方的事）。
    pub fn load_raw_block_entity(&self, key: &str) -> Result<Option<Vec<u8>>, StoreError> {
        let tx = self.db.begin_read()?;
        let Ok(t) = tx.open_table(BLOCK_ENTITIES) else { return Ok(None) };
        match t.get(key)? {
            Some(v) => Ok(Some(v.value().to_vec())),
            None => Ok(None),
        }
    }

    /// 删一条原始快照（返回是否删掉过）。
    pub fn delete_raw_block_entity(&self, key: &str) -> Result<bool, StoreError> {
        self.with_write(|tx, _| {
            let mut t = tx.open_table(BLOCK_ENTITIES)?;
            let exists = t.get(key)?.is_some();
            if exists {
                t.remove(key)?;
            }
            Ok(exists)
        })
    }

    /// 按前缀扫全部 `(key, value)`（P70 各会话恢复用；损坏条目由调用方跳过）。
    pub fn scan_block_entities(&self, prefix: &str) -> Result<Vec<(String, Vec<u8>)>, StoreError> {
        let tx = self.db.begin_read()?;
        let Ok(t) = tx.open_table(BLOCK_ENTITIES) else { return Ok(Vec::new()) };
        let mut out = Vec::new();
        for item in t.iter()? {
            let (k, v) = item?;
            let key = k.value();
            if key.starts_with(prefix) {
                out.push((key.to_string(), v.value().to_vec()));
            }
        }
        Ok(out)
    }
}
