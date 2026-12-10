//! advancements: P103 成就定义转换 + 触发评估 + Join/增量包构建（只兼容 26.3/777）。
//!
//! 口径（真值见 `mc_protocol::packets::play_advancements` 模块头）：
//! - 定义表全量 1866 条来自 `data/777/full/advancements.json`（Pumpkin 生成表
//!   逐条提取，`scripts/gen_advancements.py` 生成 `advancements_data.rs`），
//!   其中带 display 的可见树 126 条（story/adventure/husbandry/nether/end）
//!   与 `recipes/*` 隐藏条目 1740 条（无 display）。
//! - Join 发全量定义（reset=true）+ 已得进度；触发时只发增量进度包
//!   （reset=false、added 空）。线格式不含 criteria 定义/rewards/
//!   announce_to_chat（原版解码固定为空/false），那些只存于本表。
//! - 触发只挂已有事件点，且 criterion 的 trigger 名对上才标记：
//!   * `minecraft:inventory_changed`：拾取/合成/容器取物等背包变化后扫描
//!     **可见树** criterion（物品名在主背包槽 9..46 中，tag 谓词已在生成期
//!     解析为成员物品）。`recipes/*` 的 has_X 不评估（配方解锁路径被
//!     配方书全量解锁旁路，见残留）。例：挖石→掉落圆石→拾取入包→
//!     `story/mine_stone:get_stone`（tag stone_tool_materials 成员圆石）。
//!   * `minecraft:placed_block`：方块放置（旧格空气/水→新方块）后，
//!     仅纯 block 条件且条目在白名单（husbandry/plant_seed、
//!     husbandry/plant_any_sniffer_seed）才标记；heart_transplanter /
//!     read_power / place_dried_ghast 的原版条件含 location/state
//!     约束，Pumpkin 摘要已丢失这些约束，不硬标。
//!   * `minecraft:entity_killed_player`：死亡重生路径标记
//!     `adventure/root:killed_by_something`。偏差明示：本服无凶手归因
//!     （无实体伤害系统），凡经重生按钮的死亡都计入，与 AwardStats
//!     死亡口径同源；原版按击杀实体归因，精确归因见残留。
//!   * 其余 trigger（recipe_crafted/recipe_unlocked/location/consume/
//!     player_killed_entity 等）本期不挂事件点，不标记。
//! - 奖励（reward_experience）与 announce_to_chat 公告：表内保留，
//!   本期不发放经验、不发聊天公告（残留）；配方奖励恒空且配方书
//!   Join 已全量解锁，无实际缺口。
//!
//! 残留：recipe_crafted（trim/装饰陶罐）与 recipe_unlocked
//! （recipes/* has_the_recipe）触发、entity_killed_player 精确归因、
//! rewards 经验发放与成就公告、SeenAdvancements(0x33)/选页签不做；
//! 管理面板成就可见性（`DropState::advancements_for` 已备）未接页面。

use crate::advancements_data::{ADVANCEMENT_DEF_COUNT, ADVANCEMENT_DEFS};
use crate::drop_state::DropState;
use mc_protocol::packets::{
    AdvancementCriterionProgress, AdvancementDefinition, AdvancementDisplay, AdvancementFrame,
    AdvancementIcon, AdvancementProgressEntry, AdvancementText, UpdateAdvancements,
};
use std::collections::{BTreeMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

pub use crate::advancements_data::ADVANCEMENT_DEFS as DEFS;

/// criterion 定义（服务端评估用；不上线，见模块头）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdvancementCriterionDef {
    pub name: &'static str,
    pub trigger: &'static str,
    /// `inventory_changed` 已解析物品名列表（explicit ∪ tag 成员）；其余为空。
    pub items: &'static [&'static str],
    /// 原始 tag（如 `minecraft:stone_tool_materials`），无则空串。
    pub tag: &'static str,
    /// `placed_block` block 参数，无则空串。
    pub block: &'static str,
    /// `placed_block` item 参数，无则空串。
    pub item: &'static str,
    /// recipe_crafted/recipe_unlocked 等的参数（配方 id 等），无则空串。
    pub arg: &'static str,
}

/// display 定义（announce_to_chat 只存服务端，不上线）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdvancementDisplayDef {
    pub title_key: &'static str,
    pub description_key: &'static str,
    pub icon_item: &'static str,
    pub icon_count: i32,
    pub frame: AdvancementFrame,
    pub background: Option<&'static str>,
    pub show_toast: bool,
    pub hidden: bool,
    pub announce_to_chat: bool,
    pub x: f32,
    pub y: f32,
}

/// 单条成就定义（生成表行形态）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdvancementDef {
    pub id: &'static str,
    pub parent: Option<&'static str>,
    pub send_telemetry: bool,
    pub display: Option<AdvancementDisplayDef>,
    pub reward_experience: i32,
    pub reward_recipes: &'static [&'static str],
    pub requirements: &'static [&'static [&'static str]],
    pub criteria: &'static [AdvancementCriterionDef],
}

/// per-player 进度快照：adv_id → criterion → 达成毫秒时间戳。
pub type AdvancementSnapshot = BTreeMap<String, BTreeMap<String, i64>>;

/// Join 下发的定义总数（exact pin，见 `advancements_data`）。
pub const ADVANCEMENT_COUNT: usize = ADVANCEMENT_DEF_COUNT;

/// 定义表（生成表直通）。
pub fn definitions() -> &'static [AdvancementDef] {
    ADVANCEMENT_DEFS
}

/// 按 id 查定义。
pub fn definition(id: &str) -> Option<&'static AdvancementDef> {
    ADVANCEMENT_DEFS.iter().find(|d| d.id == id)
}

fn icon_item_id(name: &str) -> i32 {
    mc_registry::item_id(name)
        .unwrap_or_else(|| panic!("advancements icon item missing from items table: {name}")) as i32
}

/// 定义 → 线上结构（icon 名经注册表解析为物品 id；title/desc 为 translate 组件）。
pub fn definition_to_protocol(def: &AdvancementDef) -> AdvancementDefinition {
    AdvancementDefinition {
        id: def.id.to_string(),
        parent: def.parent.map(str::to_string),
        display: def.display.map(|d| AdvancementDisplay {
            title: AdvancementText::translate(d.title_key),
            description: AdvancementText::translate(d.description_key),
            icon: AdvancementIcon { item_id: icon_item_id(d.icon_item), count: d.icon_count },
            frame: d.frame,
            background: d.background.map(str::to_string),
            show_toast: d.show_toast,
            hidden: d.hidden,
        }),
        requirements: def
            .requirements
            .iter()
            .map(|g| g.iter().map(|s| s.to_string()).collect())
            .collect(),
        send_telemetry: def.send_telemetry,
        x: def.display.map(|d| d.x).unwrap_or(0.0),
        y: def.display.map(|d| d.y).unwrap_or(0.0),
    }
}

/// 全量定义转线上（Join 用）。
pub fn all_definitions_protocol() -> Vec<AdvancementDefinition> {
    ADVANCEMENT_DEFS.iter().map(definition_to_protocol).collect()
}

/// 某成就的线上进度条目：全 criterion 展开（未得日期为 None，与原版
/// `AdvancementProgress` map 初始化全 criterion 同形）。
pub fn progress_entry(
    def: &AdvancementDef,
    done: Option<&BTreeMap<String, i64>>,
) -> AdvancementProgressEntry {
    AdvancementProgressEntry {
        id: def.id.to_string(),
        criteria: def
            .criteria
            .iter()
            .map(|c| AdvancementCriterionProgress {
                name: c.name.to_string(),
                date_ms: done.and_then(|m| m.get(c.name)).copied(),
            })
            .collect(),
    }
}

/// Join 包：reset + 全量定义 + 快照中已有进度（未知 id 忽略，向前兼容旧档）。
pub fn join_update(snapshot: &AdvancementSnapshot) -> UpdateAdvancements {
    let progress: Vec<AdvancementProgressEntry> = snapshot
        .iter()
        .filter_map(|(id, crits)| definition(id).map(|def| progress_entry(def, Some(crits))))
        .collect();
    UpdateAdvancements::join(all_definitions_protocol(), progress)
}

/// 增量包：只含给定成就 id 的最新进度（按 id 排序输出，干净可测）。
pub fn progress_update(
    changed_ids: &[&str],
    snapshot: &AdvancementSnapshot,
) -> UpdateAdvancements {
    let mut ids: Vec<&str> = changed_ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    let progress: Vec<AdvancementProgressEntry> = ids
        .iter()
        .filter_map(|id| definition(id).map(|def| progress_entry(def, snapshot.get(*id))))
        .collect();
    UpdateAdvancements::progress_only(progress)
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn finish_grants(
    ds: &DropState,
    conn_id: u64,
    changed: Vec<&'static str>,
) -> Option<UpdateAdvancements> {
    if changed.is_empty() {
        return None;
    }
    let snapshot = ds.advancement_snapshot(conn_id);
    Some(progress_update(&changed, &snapshot))
}

/// 背包变化后评估 `inventory_changed`（主背包槽 9..46，不含合成格/结果槽/
/// 光标——与 Pumpkin 遍历 main_inventory 的快照口径一致；合成产物落盘
/// 入包或下一次点击入槽时才计）。仅可见树（带 display）条目评估。
pub fn evaluate_inventory(ds: &DropState, conn_id: u64) -> Option<UpdateAdvancements> {
    let present: HashSet<&'static str> = ds
        .with_inventory(conn_id, |inv| {
            let mut names = HashSet::new();
            for idx in 9..mc_world::inventory::SLOT_COUNT {
                if let Some((item_id, _count)) = inv.get(idx) {
                    if let Some(name) = mc_registry::item_name(item_id as u32) {
                        names.insert(name);
                    }
                }
            }
            names
        })
        .unwrap_or_default();
    if present.is_empty() {
        return None;
    }
    let date = now_ms();
    let mut changed: Vec<&'static str> = Vec::new();
    for def in ADVANCEMENT_DEFS {
        if def.display.is_none() {
            continue; // recipes/* 的 has_X 本期不评估（见模块头）。
        }
        for crit in def.criteria {
            if crit.trigger != "minecraft:inventory_changed" || crit.items.is_empty() {
                continue;
            }
            if crit.items.iter().any(|item| present.contains(item)) {
                if ds.grant_advancement(conn_id, def.id, crit.name, date)
                    && !changed.contains(&def.id)
                {
                    changed.push(def.id);
                }
            }
        }
    }
    finish_grants(ds, conn_id, changed)
}

/// 放置方块后评估纯 `placed_block` 白名单条目（见模块头）。
pub fn evaluate_placed(
    ds: &DropState,
    conn_id: u64,
    placed_block_name: &str,
) -> Option<UpdateAdvancements> {
    const WHITELIST: &[&str] = &[
        "minecraft:husbandry/plant_seed",
        "minecraft:husbandry/plant_any_sniffer_seed",
    ];
    let date = now_ms();
    let mut changed: Vec<&'static str> = Vec::new();
    for def in ADVANCEMENT_DEFS {
        if !WHITELIST.contains(&def.id) {
            continue;
        }
        for crit in def.criteria {
            if crit.trigger == "minecraft:placed_block"
                && !crit.block.is_empty()
                && crit.block == placed_block_name
                && crit.item.is_empty()
                && ds.grant_advancement(conn_id, def.id, crit.name, date)
                && !changed.contains(&def.id)
            {
                changed.push(def.id);
            }
        }
    }
    finish_grants(ds, conn_id, changed)
}

/// 死亡时评估 `entity_killed_player`（偏差见模块头：无凶手归因）。
pub fn evaluate_death(ds: &DropState, conn_id: u64) -> Option<UpdateAdvancements> {
    let def = definition("minecraft:adventure/root")?;
    let crit = def
        .criteria
        .iter()
        .find(|c| c.trigger == "minecraft:entity_killed_player")?;
    if ds.grant_advancement(conn_id, def.id, crit.name, now_ms()) {
        Some(progress_update(&[def.id], &ds.advancement_snapshot(conn_id)))
    } else {
        None
    }
}

fn unicast(hub: &Option<std::sync::Arc<crate::BroadcastHub>>, conn_id: u64, upd: &UpdateAdvancements) {
    if let Some(hub) = hub {
        let mut body = Vec::new();
        upd.encode_body(&mut body);
        hub.unicast(
            conn_id,
            mc_protocol::packets::PLAY_UPDATE_ADVANCEMENTS_S2C_ID,
            body,
        );
    }
}

/// 背包变化后评估并 unicast 增量进度（需 hub；与 AwardStats 同口径）。
pub fn notify_inventory(
    hub: &Option<std::sync::Arc<crate::BroadcastHub>>,
    ds: &DropState,
    conn_id: u64,
) {
    if let Some(upd) = evaluate_inventory(ds, conn_id) {
        unicast(hub, conn_id, &upd);
    }
}

/// 方块放置后评估并 unicast 增量进度。
pub fn notify_placed(
    hub: &Option<std::sync::Arc<crate::BroadcastHub>>,
    ds: &DropState,
    conn_id: u64,
    placed_block_name: &str,
) {
    if let Some(upd) = evaluate_placed(ds, conn_id, placed_block_name) {
        unicast(hub, conn_id, &upd);
    }
}

/// 死亡后评估并 unicast 增量进度。
pub fn notify_death(
    hub: &Option<std::sync::Arc<crate::BroadcastHub>>,
    ds: &DropState,
    conn_id: u64,
) {
    if let Some(upd) = evaluate_death(ds, conn_id) {
        unicast(hub, conn_id, &upd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_protocol::packets::UpdateAdvancements as WireUpdate;
    use std::collections::HashSet;

    #[test]
    fn definition_table_is_full_and_self_consistent() {
        assert_eq!(ADVANCEMENT_COUNT, 1866);
        assert_eq!(definitions().len(), 1866);
        let ids: HashSet<&str> = definitions().iter().map(|d| d.id).collect();
        assert_eq!(ids.len(), 1866, "ids must be unique");
        let visible = definitions().iter().filter(|d| d.display.is_some()).count();
        assert_eq!(visible, 126, "visible tree entries (story/adventure/husbandry/nether/end)");
        for def in definitions() {
            if let Some(parent) = def.parent {
                assert!(ids.contains(parent), "parent of {} must be in table: {parent}", def.id);
            }
            let crit_names: HashSet<&str> = def.criteria.iter().map(|c| c.name).collect();
            for group in def.requirements {
                assert!(!group.is_empty(), "empty requirement group in {}", def.id);
                for name in *group {
                    assert!(crit_names.contains(name), "requirement {name} of {} not a criterion", def.id);
                }
            }
            for crit in def.criteria {
                assert!(!crit.trigger.is_empty(), "empty trigger in {}", def.id);
            }
            if let Some(d) = def.display {
                assert!(mc_registry::item_id(d.icon_item).is_some(), "icon {} must resolve", d.icon_item);
                assert!(d.icon_count >= 1);
                assert!(matches!(
                    d.frame,
                    AdvancementFrame::Task | AdvancementFrame::Challenge | AdvancementFrame::Goal
                ));
            }
        }
        // 锚点条目（原版真值抽查）。
        let root = definition("minecraft:story/root").unwrap();
        assert_eq!(root.parent, None);
        assert_eq!(root.criteria[0].trigger, "minecraft:inventory_changed");
        assert_eq!(root.criteria[0].items, &["minecraft:crafting_table"]);
        let mine = definition("minecraft:story/mine_stone").unwrap();
        assert_eq!(mine.criteria[0].tag, "minecraft:stone_tool_materials");
        assert!(mine.criteria[0].items.contains(&"minecraft:cobblestone"), "tag must resolve to cobblestone: {:?}", mine.criteria[0].items);
    }

    #[test]
    fn join_update_decodes_with_all_defs_and_progress() {
        let mut snap: AdvancementSnapshot = BTreeMap::new();
        snap.entry("minecraft:story/mine_stone".into()).or_default().insert("get_stone".into(), 12345);
        snap.entry("minecraft:unknown/future".into()).or_default().insert("x".into(), 1);
        let pkt = join_update(&snap);
        assert!(pkt.reset);
        assert_eq!(pkt.added.len(), 1866);
        assert!(pkt.removed.is_empty());
        assert_eq!(pkt.progress.len(), 1, "unknown ids in snapshot must be ignored");
        assert_eq!(pkt.progress[0].id, "minecraft:story/mine_stone");
        assert_eq!(pkt.progress[0].criteria[0].date_ms, Some(12345));
        // 线上自洽：id/parent 全在 added 内；requirements⊆criteria（对定义表核）。
        let added_ids: HashSet<&str> = pkt.added.iter().map(|d| d.id.as_str()).collect();
        for def in &pkt.added {
            if let Some(p) = &def.parent {
                assert!(added_ids.contains(p.as_str()), "wire parent missing {}", def.id);
            }
        }
        // 全量线编码自解（1866 条）精确消费。
        let mut body = Vec::new();
        pkt.encode_body(&mut body);
        let (got, used) = WireUpdate::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got.added.len(), 1866);
        assert_eq!(got.progress, pkt.progress);
    }

    fn test_ds(name: &str) -> (DropState, u64) {
        let dir = std::env::temp_dir().join(format!("mc-p103-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ds = DropState::new(dir, 7);
        let uuid = format!("p103-{name}");
        ds.load_inventory_with_uuid(1, name, &uuid);
        (ds, 1)
    }

    #[test]
    fn inventory_evaluation_grants_by_item_and_tag() {
        let (ds, conn) = test_ds("InvEval");
        let cobble = mc_registry::item_id("minecraft:cobblestone").unwrap() as i32;
        let table = mc_registry::item_id("minecraft:crafting_table").unwrap() as i32;
        ds.with_inventory(conn, |inv| {
            inv.add_item(cobble, 1);
            inv.add_item(table, 1);
        });
        let upd = evaluate_inventory(&ds, conn).expect("cobble+table must grant");
        assert!(!upd.reset && upd.added.is_empty(), "incremental form only");
        let ids: Vec<&str> = upd.progress.iter().map(|p| p.id.as_str()).collect();
        assert!(ids.contains(&"minecraft:story/root"), "crafting_table grant: {ids:?}");
        assert!(ids.contains(&"minecraft:story/mine_stone"), "cobble via tag grant: {ids:?}");
        for entry in &upd.progress {
            if entry.id == "minecraft:story/mine_stone" {
                assert_eq!(entry.criteria.len(), 1);
                assert!(entry.criteria[0].date_ms.is_some());
            }
        }
        assert!(evaluate_inventory(&ds, conn).is_none(), "second scan must be idempotent");
    }

    #[test]
    fn placed_evaluation_only_whitelisted_pure_block() {
        let (ds, conn) = test_ds("PlacedEval");
        assert!(evaluate_placed(&ds, conn, "minecraft:stone").is_none());
        assert!(evaluate_placed(&ds, conn, "minecraft:creaking_heart").is_none(), "heart_transplanter excluded (location condition)");
        let upd = evaluate_placed(&ds, conn, "minecraft:wheat").expect("wheat placement must grant plant_seed");
        assert_eq!(upd.progress.len(), 1);
        assert_eq!(upd.progress[0].id, "minecraft:husbandry/plant_seed");
        let wheat = upd.progress[0].criteria.iter().find(|c| c.name == "wheat").unwrap();
        assert!(wheat.date_ms.is_some());
        assert!(evaluate_placed(&ds, conn, "minecraft:wheat").is_none(), "dup placement no-op");
    }

    #[test]
    fn death_evaluation_grants_adventure_root() {
        let (ds, conn) = test_ds("DeathEval");
        let upd = evaluate_death(&ds, conn).expect("death must grant killed_by_something");
        assert_eq!(upd.progress.len(), 1);
        assert_eq!(upd.progress[0].id, "minecraft:adventure/root");
        let crit = upd.progress[0].criteria.iter().find(|c| c.name == "killed_by_something").unwrap();
        assert!(crit.date_ms.is_some());
        // 同成就另一 criterion（player_killed_entity）未触发应为 None。
        let other = upd.progress[0].criteria.iter().find(|c| c.name == "killed_something").unwrap();
        assert_eq!(other.date_ms, None);
        assert!(evaluate_death(&ds, conn).is_none(), "second death must not re-grant");
    }
}
