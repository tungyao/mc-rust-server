#!/usr/bin/env python3
"""P68: 从 data/777/full/recipes 生成 crates/mc-world/src/furnace.rs 炉子全家表。

四类：smelting(73) / blasting(25) / smoking(9) / campfire_cooking(9)，数字=配方文件数。
input -> (output, count, time, xp)；tag 输入（logs_that_burn/leaves/smelts_to_glass）
展开成成员行（与 scripts/gen_recipes.py 同一套 tag 口径）；工具列表配料
（blasting 的 iron/gold/copper 三套）逐件展开。单测断言文件数 73/25/9/9
（按配方名去重计数）+ 关键链路 spot check。
用法: python scripts/gen_furnace.py [--check]
"""
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RECIPES_DIR = ROOT / "data/777/full/recipes"
TAGS_DIR = ROOT / "data/777/full/tags_item"
ITEMS_JSON = ROOT / "data/777/items.json"
OUT = ROOT / "crates/mc-world/src/furnace.rs"

TYPES = {
    "minecraft:smelting": ("SMELTING", 73),
    "minecraft:blasting": ("BLASTING", 25),
    "minecraft:smoking": ("SMOKING", 9),
    "minecraft:campfire_cooking": ("CAMPFIRE", 9),
}


def to_mc(name):
    return name if ":" in name else "minecraft:" + name


def load_items():
    raw = json.loads(ITEMS_JSON.read_text(encoding="utf-8"))
    return {("minecraft:" + k if ":" not in k else k): v["id"] for k, v in raw.items()}


def load_tags():
    tags = {}
    for f in TAGS_DIR.rglob("*.json"):
        rel = f.relative_to(TAGS_DIR).with_suffix("").as_posix()
        tags["minecraft:" + rel] = json.loads(f.read_text(encoding="utf-8")).get("values", [])
    resolved = {}

    def resolve(tag, seen):
        if tag in resolved:
            return resolved[tag]
        if tag in seen:
            raise ValueError(f"tag cycle: {tag}")
        out = []
        for v in tags.get(tag, []):
            if isinstance(v, dict):
                v = v.get("id", v.get("value", ""))
            if not isinstance(v, str):
                continue
            if v.startswith("#"):
                out.extend(resolve(to_mc(v[1:]), seen | {tag}))
            else:
                out.append(to_mc(v))
        resolved[tag] = sorted(set(out))
        return resolved[tag]

    for tag in list(tags):
        resolve(tag, set())
    return resolved


def members_of(ref, known_tags):
    """配料引用 -> 成员 mc 名列表（单物品 1 个；tag 展开；列表逐件）。"""
    refs = ref if isinstance(ref, list) else [ref]
    out = []
    for r in refs:
        if isinstance(r, str):
            if r.startswith("#"):
                out.extend(known_tags.get(to_mc(r[1:]), ()))
            else:
                out.append(to_mc(r))
        elif isinstance(r, dict):
            if "item" in r:
                out.append(to_mc(r["item"]))
            elif "tag" in r:
                t = r["tag"]
                out.extend(known_tags.get(to_mc(t[1:] if t.startswith("#") else t), ()))
    return sorted(set(out))


def collect(item_ids, known_tags):
    tables = {t: [] for t in TYPES}
    skipped = {}
    for path in sorted(RECIPES_DIR.rglob("*.json")):
        try:
            d = json.loads(path.read_text(encoding="utf-8"))
        except Exception:
            skipped["bad json"] = skipped.get("bad json", 0) + 1
            continue
        t = d.get("type")
        if t not in TYPES:
            continue
        name = path.relative_to(RECIPES_DIR).with_suffix("").as_posix()
        ins = members_of(d.get("ingredient"), known_tags)
        res = d.get("result")
        if not ins or not isinstance(res, dict) or "id" not in res:
            skipped["bad ing/res"] = skipped.get("bad ing/res", 0) + 1
            continue
        out_mc = to_mc(res["id"])
        count = res.get("count", 1)
        time = d.get("cookingtime", 200)
        xp = d.get("experience", 0.0)
        if out_mc not in item_ids or not isinstance(count, int) or count <= 0:
            skipped["unknown result"] = skipped.get("unknown result", 0) + 1
            continue
        if not isinstance(time, int) or time <= 0 or not isinstance(xp, (int, float)):
            skipped["bad time/xp"] = skipped.get("bad time/xp", 0) + 1
            continue
        for mc in ins:
            if mc not in item_ids:
                skipped["unknown input"] = skipped.get("unknown input", 0) + 1
                continue
            tables[t].append((mc, out_mc, count, time, float(xp), name))
    # 去重全同行；按（配方名，输入）排序保证确定性
    for t in tables:
        uniq = {}
        for r in tables[t]:
            uniq.setdefault((r[0], r[1], r[2], r[3], r[4], r[5]), None)
        tables[t] = sorted(uniq.keys(), key=lambda r: (r[5], r[0]))
    return tables, skipped


def render(tables, item_ids):
    need = sorted({x for rows in tables.values() for r in rows for x in (r[0], r[1])})
    const_of = {}
    for mc in need:
        base = "ITEM_" + mc.split(":", 1)[1].upper().replace("-", "_")
        const_of[mc] = re.sub(r"[^A-Z0-9_]", "_", base)
    L = []
    L.append("//! furnace: P68 炉子全家配方表（scripts/gen_furnace.py 从 jar 直提数据生成；勿手改）。")
    L.append("//! 四类：smelting / blasting / smoking / campfire_cooking（文件数 73/25/9/9，")
    L.append("//! tag 输入展开成成员行，工具列表配料逐件展开；`input` -> `(output, count, time, xp)`）。")
    L.append("//! 窗口/槽位/燃料见本文件手写区（jar AbstractFurnaceMenu 真值：槽 0 输入/1 燃料/2 结果）。")
    L.append("")
    L.append("use crate::registry_id;")
    L.append("use mc_protocol::packets;")
    L.append("")
    L.append("// === GEN-CONSTS-START === (scripts/gen_furnace.py 生成；勿手改)")
    for mc in need:
        L.append(f'const {const_of[mc]}: i32 = registry_id(mc_registry::ITEMS, "{mc}") as i32; // {item_ids[mc]}')
    L.append("// === GEN-CONSTS-END ===")
    L.append("")
    L.append("/// 炉子配方行：输入物品 -> 产物/数量/烧制 ticks/经验。")
    L.append("#[derive(Debug, Clone, Copy, PartialEq)]")
    L.append("pub struct CookRecipe {")
    L.append("    pub input: i32,")
    L.append("    pub output: i32,")
    L.append("    pub count: i32,")
    L.append("    pub time: i32,")
    L.append("    pub xp: f32,")
    L.append("    pub name: &'static str,")
    L.append("}")
    L.append("")
    for t, (const_name, _want) in TYPES.items():
        L.append("// === GEN-TABLE-%s-START === (scripts/gen_furnace.py 生成；勿手改)" % const_name)
        L.append("pub const %s: &[CookRecipe] = &[" % const_name)
        for (a, b, c, time, xp, name) in tables[t]:
            L.append(f'    CookRecipe {{ input: {const_of[a]}, output: {const_of[b]}, count: {c}, time: {time}, xp: {xp!r}, name: "{name}" }},')
        L.append("];")
        L.append("// === GEN-TABLE-%s-END ===" % const_name)
        L.append("")
    L.append("/// 炉子种类（窗口与菜单见手写区 KIND_*）。")
    L.append("#[derive(Debug, Clone, Copy, PartialEq, Eq)]")
    L.append("pub enum FurnaceKind { Furnace, Blast, Smoker }")
    L.append("")
    L.append("/// 该输入在该炉子里的配方（同输入多行取首行；tag 展开后同输入不会多产物）。")
    L.append("pub fn recipe_for(kind: FurnaceKind, input: i32) -> Option<&'static CookRecipe> {")
    L.append("    let table = match kind {")
    L.append("        FurnaceKind::Furnace => SMELTING,")
    L.append("        FurnaceKind::Blast => BLASTING,")
    L.append("        FurnaceKind::Smoker => SMOKING,")
    L.append("    };")
    L.append("    table.iter().find(|r| r.input == input)")
    L.append("}")
    L.append("")
    L.append("/// 营火输入的配方（免燃料，单格 600 tick；4 格并行由会话层做 4 份进度）。")
    L.append("pub fn campfire_recipe_for(input: i32) -> Option<&'static CookRecipe> {")
    L.append("    CAMPFIRE.iter().find(|r| r.input == input)")
    L.append("}")
    L.append("")
    L.append("#[cfg(test)]")
    L.append("mod tests {")
    L.append("    use super::*;")
    L.append("    fn names(table: &[CookRecipe]) -> std::collections::HashSet<&str> {")
    L.append("        table.iter().map(|r| r.name).collect()")
    L.append("    }")
    L.append("    #[test]")
    L.append("    fn furnace_covers_jar_truth() {")
    for t, (const_name, want) in TYPES.items():
        L.append(f'        assert_eq!(names({const_name}).len(), {want}, "P68 {t} 配方文件数");')
    L.append("        let iron = mc_registry::item_id(\"minecraft:raw_iron\").unwrap() as i32;")
    L.append("        let ingot = mc_registry::item_id(\"minecraft:iron_ingot\").unwrap() as i32;")
    L.append("        let r = recipe_for(FurnaceKind::Furnace, iron).expect(\"raw_iron 可烧\");")
    L.append("        assert_eq!((r.output, r.time), (ingot, 200));")
    L.append("        let rb = recipe_for(FurnaceKind::Blast, iron).expect(\"高炉可烧 raw_iron\");")
    L.append("        assert_eq!(rb.output, ingot);")
    L.append("        assert!(recipe_for(FurnaceKind::Smoker, iron).is_none(), \"烟熏炉不收矿\");")
    L.append("        let potato = mc_registry::item_id(\"minecraft:potato\").unwrap() as i32;")
    L.append("        let baked = mc_registry::item_id(\"minecraft:baked_potato\").unwrap() as i32;")
    L.append("        assert_eq!(recipe_for(FurnaceKind::Smoker, potato).unwrap().output, baked);")
    L.append("        assert_eq!(campfire_recipe_for(potato).unwrap().time, 600);")
    L.append("        let log = mc_registry::item_id(\"minecraft:oak_log\").unwrap() as i32;")
    L.append("        let charcoal = mc_registry::item_id(\"minecraft:charcoal\").unwrap() as i32;")
    L.append("        assert_eq!(recipe_for(FurnaceKind::Furnace, log).unwrap().output, charcoal, \"logs_that_burn tag 展开\");")
    L.append("        let sand = mc_registry::item_id(\"minecraft:sand\").unwrap() as i32;")
    L.append("        let glass = mc_registry::item_id(\"minecraft:glass\").unwrap() as i32;")
    L.append("        assert_eq!(recipe_for(FurnaceKind::Furnace, sand).unwrap().output, glass, \"smelts_to_glass tag 展开\");")
    L.append("        let pick = mc_registry::item_id(\"minecraft:iron_pickaxe\").unwrap() as i32;")
    L.append("        let nugget = mc_registry::item_id(\"minecraft:iron_nugget\").unwrap() as i32;")
    L.append("        assert_eq!(recipe_for(FurnaceKind::Blast, pick).unwrap().output, nugget, \"工具列表配料展开\");")
    L.append("    }")
    L.append("    #[test]")
    L.append("    fn fuel_covers_basics() {")
    L.append("        let coal = mc_registry::item_id(\"minecraft:coal\").unwrap() as i32;")
    L.append("        assert_eq!(fuel_ticks(coal), Some(1600));")
    L.append("        let stick = mc_registry::item_id(\"minecraft:stick\").unwrap() as i32;")
    L.append("        assert_eq!(fuel_ticks(stick), Some(100));")
    L.append("        let stone = mc_registry::item_id(\"minecraft:stone\").unwrap() as i32;")
    L.append("        assert_eq!(fuel_ticks(stone), None);")
    L.append("    }")
    L.append("}")
    L.append("")
    return "\n".join(L) + "\n"


HAND = '''\
/// P68 手写区（非生成）：窗口/槽位/燃料/菜单映射。
///
/// jar 真值（26.3 反编译 `AbstractFurnaceMenu`）：`INGREDIENT_SLOT=0`、
/// `FUEL_SLOT=1`、`RESULT_SLOT=2`，之后接标准背包 36 槽；
/// `AbstractFurnaceBlockEntity$1` ContainerData 下标：0=litTimeRemaining、
/// 1=litTotalTime、2=cookingTimer、3=cookingTotalTime（S2C 0x13 container_set_data）。
/// MenuType 真值（`MenuType.<clinit>` ldc 序，见 P67）：furnace=14、blast_furnace=10、
/// smoker=22；营火原版无 GUI，本服 MVP 用窗口 6（菜单借 furnace=14，见 HANDOFF §5.57…
/// 注：营火 MVP 无窗口，右键放/取；窗口 6 保留未用）。
pub const WINDOW_FURNACE: i32 = 3;
pub const WINDOW_BLAST: i32 = 4;
pub const WINDOW_SMOKER: i32 = 5;
/// 营火无 GUI（原版即如此）：右键放料/取餐，不开窗；该窗口号保留不断言占用。
pub const WINDOW_CAMPFIRE: i32 = 6;
pub const INPUT_SLOT: i16 = 0;
pub const FUEL_SLOT: i16 = 1;
pub const RESULT_SLOT: i16 = 2;
/// 窗口内背包区 3..=38 -> 玩家槽 player=win+6（3->9 主包起 … 38->44 快捷栏末）。
pub const INV_BEGIN: i16 = 3;
pub const INV_END: i16 = 38;
/// 高炉/烟熏炉 2 倍速（jar `BlastFurnaceBlockEntity`/`SmokerBlockEntity` 的
/// `getBurnDuration` 口径简化：同 cookingtime 下每 tick 进 2）。
pub const SPEED_FAST: i32 = 2;

/// 炉子种类 ->（窗口号，菜单 id）。
pub fn window_menu(kind: FurnaceKind) -> (i32, i32) {
    match kind {
        FurnaceKind::Furnace => (WINDOW_FURNACE, packets::FURNACE_MENU_TYPE_ID),
        FurnaceKind::Blast => (WINDOW_BLAST, packets::BLAST_FURNACE_MENU_TYPE_ID),
        FurnaceKind::Smoker => (WINDOW_SMOKER, packets::SMOKER_MENU_TYPE_ID),
    }
}

/// 燃料表：物品 -> 可烧 ticks（1 物品 = time/200 个产物… fuel_ticks/time 件）。
/// 口径：原版 wiki 真值（lava 20000 / coal_block 16000 / kelp_block 4000 / blaze_rod 2400 /
/// coal&charcoal 1600 / log&planks 300 / stick 100 / bamboo 50）。
/// jar 侧燃料是 `DataComponents.COOKING_FUEL` 组件（`AbstractFurnaceBlockEntity.getBurnDuration`
/// 读组件），无写死 int 常量可提，故用 wiki 真值并在此注明；只收录常用子集。
pub fn fuel_ticks(item: i32) -> Option<i32> {
    Some(match item {
        x if x == registry_id(mc_registry::ITEMS, "minecraft:lava_bucket") as i32 => 20000,
        x if x == registry_id(mc_registry::ITEMS, "minecraft:coal_block") as i32 => 16000,
        x if x == registry_id(mc_registry::ITEMS, "minecraft:dried_kelp_block") as i32 => 4000,
        x if x == registry_id(mc_registry::ITEMS, "minecraft:blaze_rod") as i32 => 2400,
        x if x == registry_id(mc_registry::ITEMS, "minecraft:coal") as i32 => 1600,
        x if x == registry_id(mc_registry::ITEMS, "minecraft:charcoal") as i32 => 1600,
        x if x == registry_id(mc_registry::ITEMS, "minecraft:oak_log") as i32 => 300,
        x if x == registry_id(mc_registry::ITEMS, "minecraft:oak_planks") as i32 => 300,
        x if x == registry_id(mc_registry::ITEMS, "minecraft:bamboo") as i32 => 50,
        x if x == registry_id(mc_registry::ITEMS, "minecraft:stick") as i32 => 100,
        _ => return None,
    })
}

/// 高炉/烟熏炉有效烧制时间（半速 100 tick 口径：配方 time 按 SPEED_FAST 折算）。
pub fn effective_time(kind: FurnaceKind, time: i32) -> i32 {
    match kind {
        FurnaceKind::Furnace => time,
        FurnaceKind::Blast | FurnaceKind::Smoker => (time / SPEED_FAST).max(1),
    }
}
'''


def main():
    check = "--check" in sys.argv
    item_ids = load_items()
    known_tags = {t: tuple(sorted(m for m in ms if m in item_ids)) for t, ms in load_tags().items()}
    known_tags = {t: ms for t, ms in known_tags.items() if ms}
    tables, skipped = collect(item_ids, known_tags)
    text = render(tables, item_ids)
    # 手写区追加在生成区之后（--check 比对整体）。
    text = text.replace(
        "#[cfg(test)]",
        HAND + "\n#[cfg(test)]",
        1,
    )
    if check:
        cur = OUT.read_text(encoding="utf-8") if OUT.is_file() else ""
        if cur != text:
            print(f"gen_furnace: 不一致 skipped={skipped}")
            sys.exit(1)
        print(f"gen_furnace: 一致 rows=" + str({k: len(v) for k, v in tables.items()}))
        return
    OUT.write_text(text, encoding="utf-8", newline="")
    print("furnace rows:", {k: len(v) for k, v in tables.items()}, "skipped:", skipped)


if __name__ == "__main__":
    main()
