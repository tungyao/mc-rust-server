#!/usr/bin/env python3
"""P69: 从 data/777/full/recipes/brewing 生成 crates/mc-world/src/brewing.rs 酿造表。

279 个 brewing 文件（jar 直提，按配方名去重计数断言）：
input {item, potion_contents.potions} + reagent {item}
-> output {id, components.minecraft:potion_contents.potion}。

药水类型（water/awkward/strength…）是 potion_contents 组分；本服 Slot 无
component codec（见 mc-protocol Slot 注释），故类型由服务端 BrewSession 按槽
跟踪（默认 water，与原版水瓶一致），显示口径见 HANDOFF §5.58（MVP 偏差）。
gen 只管配方真值：瓶子物品 + 输入 potion 名 + 试剂 -> 瓶子物品 + 输出 potion 名。

用法: python scripts/gen_brewing.py [--check]
"""
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BREW_DIR = ROOT / "data/777/full/recipes/brewing"
ITEMS_JSON = ROOT / "data/777/items.json"
OUT = ROOT / "crates/mc-world/src/brewing.rs"

WANT_FILES = 279

# jar 真值（B返工）：`minecraft:potion` 注册表顺序 = `PotionIds` 类 clinit
# ResourceKey 声明顺序（javap 26.3 客户端 jar，sha256 4508d006…9a68c9a2d，
# 见 HANDOFF §5.62）。网络 holder id 即该顺序下标（water=0 … infested=45）。
# 注意：与配方表 POTIONS（字母序）不同，holder 映射必须经此表换算。
VANILLA_POTION_ORDER = [
    "minecraft:water", "minecraft:mundane", "minecraft:thick", "minecraft:awkward",
    "minecraft:night_vision", "minecraft:long_night_vision",
    "minecraft:invisibility", "minecraft:long_invisibility",
    "minecraft:leaping", "minecraft:long_leaping", "minecraft:strong_leaping",
    "minecraft:fire_resistance", "minecraft:long_fire_resistance",
    "minecraft:swiftness", "minecraft:long_swiftness", "minecraft:strong_swiftness",
    "minecraft:slowness", "minecraft:long_slowness", "minecraft:strong_slowness",
    "minecraft:turtle_master", "minecraft:long_turtle_master",
    "minecraft:strong_turtle_master",
    "minecraft:water_breathing", "minecraft:long_water_breathing",
    "minecraft:healing", "minecraft:strong_healing",
    "minecraft:harming", "minecraft:strong_harming",
    "minecraft:poison", "minecraft:long_poison", "minecraft:strong_poison",
    "minecraft:regeneration", "minecraft:long_regeneration",
    "minecraft:strong_regeneration",
    "minecraft:strength", "minecraft:long_strength", "minecraft:strong_strength",
    "minecraft:weakness", "minecraft:long_weakness",
    "minecraft:luck",
    "minecraft:slow_falling", "minecraft:long_slow_falling",
    "minecraft:wind_charged", "minecraft:weaving", "minecraft:oozing",
    "minecraft:infested",
]


def to_mc(name):
    return name if ":" in name else "minecraft:" + name


def load_items():
    raw = json.loads(ITEMS_JSON.read_text(encoding="utf-8"))
    return {("minecraft:" + k if ":" not in k else k): v["id"] for k, v in raw.items()}


def potion_of(node):
    """{potion_contents: {potions: ...}} / {components: {minecraft:potion_contents: {potion: ...}}} -> mc 名。"""
    if not isinstance(node, dict):
        return None
    pc = node.get("potion_contents")
    if isinstance(pc, dict) and isinstance(pc.get("potions"), str):
        return to_mc(pc["potions"])
    comp = node.get("components", {})
    if isinstance(comp, dict):
        inner = comp.get("minecraft:potion_contents", comp.get("potion_contents", None))
        if isinstance(inner, dict) and isinstance(inner.get("potion"), str):
            return to_mc(inner["potion"])
    return None


def collect(item_ids):
    rows = []
    skipped = {}
    for path in sorted(BREW_DIR.glob("*.json")):
        try:
            d = json.loads(path.read_text(encoding="utf-8"))
        except Exception:
            skipped["bad json"] = skipped.get("bad json", 0) + 1
            continue
        if d.get("type") != "minecraft:brewing":
            skipped["bad type"] = skipped.get("bad type", 0) + 1
            continue
        # P65 口径：配方名 = 相对路径展平（brewing/potion_x -> brewing_potion_x）。
        name = "brewing_" + path.with_suffix("").name
        inp, reag, out = d.get("input"), d.get("reagent"), d.get("output")
        if not isinstance(inp, dict) or not isinstance(reag, dict) or not isinstance(out, dict):
            skipped["bad shape"] = skipped.get("bad shape", 0) + 1
            continue
        in_item = to_mc(inp["item"]) if isinstance(inp.get("item"), str) else None
        reag_item = to_mc(reag["item"]) if isinstance(reag.get("item"), str) else None
        out_item = to_mc(out["id"]) if isinstance(out.get("id"), str) else None
        in_pot, out_pot = potion_of(inp), potion_of(out)
        if in_item not in item_ids or reag_item not in item_ids or out_item not in item_ids:
            skipped["unknown item"] = skipped.get("unknown item", 0) + 1
            continue
        if in_pot is None or out_pot is None:
            skipped["no potion"] = skipped.get("no potion", 0) + 1
            continue
        rows.append((in_item, in_pot, reag_item, out_item, out_pot, name))
    uniq = {}
    for r in rows:
        uniq.setdefault((r[0], r[1], r[2], r[3], r[4], r[5]), None)
    ordered = sorted(uniq.keys(), key=lambda r: (r[5], r[0], r[1], r[2]))
    return ordered, skipped


def render(ordered, item_ids):
    potions = sorted({r[1] for r in ordered} | {r[4] for r in ordered})
    pidx = {p: i for i, p in enumerate(potions)}
    need_items = sorted({r[0] for r in ordered} | {r[2] for r in ordered} | {r[3] for r in ordered})
    # 瓶槽判定用的四种瓶子（玻璃瓶无配方引用，显式收录）。
    for extra in ("minecraft:glass_bottle",):
        if extra in item_ids and extra not in need_items:
            need_items.append(extra)
    need_items.sort()
    const_of = {}
    for mc in need_items:
        base = "ITEM_" + mc.split(":", 1)[1].upper().replace("-", "_")
        const_of[mc] = re.sub(r"[^A-Z0-9_]", "_", base)

    L = []
    L.append("//! brewing: P69 酿造配方表（scripts/gen_brewing.py 从 jar 直提数据生成；勿手改）。")
    L.append("//! input（瓶子物品 + potion_contents 类型）+ reagent（试剂物品）")
    L.append("//! -> output（瓶子物品 + potion_contents 类型）。类型是组分，B返工起随包发送")
    L.append("//! （Slot potion 字段 = vanilla holder id，见 HANDOFF §5.62），服务端仍按槽跟踪。")
    L.append("")
    L.append("use crate::registry_id;")
    L.append("")
    L.append("// === GEN-CONSTS-START === (scripts/gen_brewing.py 生成；勿手改)")
    for mc in need_items:
        L.append(f'const {const_of[mc]}: i32 = registry_id(mc_registry::ITEMS, "{mc}") as i32; // {item_ids[mc]}')
    L.append("// === GEN-CONSTS-END ===")
    L.append("")
    L.append("// === GEN-POTIONS-START === (scripts/gen_brewing.py 生成；勿手改)")
    L.append("/// 药水类型表（potion_contents 真值，排序确定性；会话里只存下标）。")
    L.append("pub const POTIONS: &[&str] = &[")
    for p in potions:
        L.append(f'    "{p}",')
    L.append("];")
    L.append("// === GEN-POTIONS-END ===")
    L.append("")
    L.append("// === GEN-HOLDERS-START === (scripts/gen_brewing.py 生成；勿手改)")
    L.append("/// POTIONS 下标 -> vanilla `minecraft:potion` holder id（`PotionIds` 顺序真值）。")
    L.append("/// POTIONS 为字母序（含配方 45 种，无 luck）；holder 为注册表序（含 luck=39）。")
    L.append("pub const POTION_HOLDER_IDS: &[u32] = &[")
    for p in potions:
        L.append(f"    {VANILLA_POTION_ORDER.index(p)}, // {p}")
    L.append("];")
    L.append("// === GEN-HOLDERS-END ===")
    L.append("")
    L.append("/// POTIONS 下标 -> holder id（越界返回 `u32::MAX` 哨兵，不 panic）。")
    L.append("pub fn potion_holder_id(idx: usize) -> u32 {")
    L.append("    POTION_HOLDER_IDS.get(idx).copied().unwrap_or(u32::MAX)")
    L.append("}")
    L.append("")
    L.append("/// holder id -> POTIONS 下标（luck 等配方未覆盖类型返回 None）。")
    L.append("pub fn potion_index_from_holder(holder: u32) -> Option<usize> {")
    L.append("    POTION_HOLDER_IDS.iter().position(|h| *h == holder)")
    L.append("}")
    L.append("")
    L.append("/// 药水类型名 -> 下标（未知返回 None）。")
    L.append("pub fn potion_index(name: &str) -> Option<usize> {")
    L.append("    POTIONS.iter().position(|p| *p == name)")
    L.append("}")
    L.append("")
    L.append("// === GEN-TABLE-START === (scripts/gen_brewing.py 生成；勿手改)")
    L.append("/// 酿造配方：(瓶子, 输入类型下标, 试剂, 产物瓶子, 输出类型下标, 配方名)。")
    L.append("pub const BREWING: &[(i32, usize, i32, i32, usize, &str)] = &[")
    for in_item, in_pot, reag, out_item, out_pot, name in ordered:
        L.append(f'    ({const_of[in_item]}, {pidx[in_pot]}, {const_of[reag]}, {const_of[out_item]}, {pidx[out_pot]}, "{name}"),')
    L.append("];")
    L.append("// === GEN-TABLE-END ===")
    L.append("")
    L.append("/// 默认药水类型（/api/give 的无组分瓶子与原版水瓶一致，均为 water）。")
    L.append('pub const DEFAULT_POTION: &str = "minecraft:water";')
    L.append("")
    L.append("/// 酿造匹配（瓶子 + 类型 + 试剂全命中）。")
    L.append("pub fn brew_result(bottle: i32, potion: usize, reagent: i32) -> Option<(i32, usize)> {")
    L.append("    BREWING.iter().find(|(b, p, r, _, _, _)| *b == bottle && *p == potion && *r == reagent)")
    L.append("        .map(|(_, _, _, ob, op, _)| (*ob, *op))")
    L.append("}")
    L.append("")
    L.append("/// 酿造窗口/槽位/数据（jar BrewingStandMenu/BrewingStandBlockEntity 真值）。")
    L.append("/// 槽 0/1/2 药水瓶、3 试剂、4 燃料；之后接标准背包 36 槽（窗口 5..=40）。")
    L.append("pub const WINDOW_ID: i32 = 7;")
    L.append("pub const BOTTLE_BEGIN: i16 = 0;")
    L.append("pub const BOTTLE_END: i16 = 2;")
    L.append("pub const REAGENT_SLOT: i16 = 3;")
    L.append("pub const FUEL_SLOT: i16 = 4;")
    L.append("/// 窗口内背包区 5..=40 -> 玩家槽 player=win（5->9 … 40->44，其中 5..=31 主包 9..=35）。")
    L.append("pub const INV_BEGIN: i16 = 5;")
    L.append("pub const INV_END: i16 = 40;")
    L.append("/// ContainerData 下标（jar 真值）：0=brewTime/1=fuel/2=totalBrew/3=totalFuel。")
    L.append("pub const DATA_BREW_TIME: usize = 0;")
    L.append("pub const DATA_FUEL: usize = 1;")
    L.append("pub const DATA_TOTAL_BREW: usize = 2;")
    L.append("pub const DATA_TOTAL_FUEL: usize = 3;")
    L.append("/// 酿造耗时（jar BREWING_TIME_SECONDS=20，即 400 ticks）与燃料")
    L.append("/// （jar DEFAULT_FUEL_USES=20：1 烈焰粉 = 20 次酿造，每次耗 1 格）。")
    L.append("pub const BREW_TICKS: i32 = 400;")
    L.append("pub const FUEL_USES_PER_POWDER: i32 = 20;")
    L.append("")
    L.append("/// 药水瓶物品判定（瓶槽只收这四种；烈焰粉走燃料槽，见服务端）。")
    L.append("pub fn is_bottle_item(id: i32) -> bool {")
    L.append("    id == ITEM_POTION || id == ITEM_SPLASH_POTION")
    L.append("        || id == ITEM_LINGERING_POTION || id == ITEM_GLASS_BOTTLE")
    L.append("}")
    L.append("")
    L.append("/// 瓶槽堆叠上限（jar `BrewingStandMenu$PotionSlot.getMaxStackSize` 真值 iconst_1）。")
    L.append("/// 三种药水原版物品上限本就是 1（`items.json` 的 `max_stack_size`）；玻璃瓶")
    L.append("/// 物品上限虽为 64，但瓶槽内同样只放 1（与原版槽口径一致）。")
    L.append("pub const BOTTLE_SLOT_MAX: i32 = 1;")
    L.append("")
    L.append("/// 线上 potion_contents 组分携带判定：三种药水瓶带组分发包，玻璃瓶永远无组分")
    L.append("/// （jar 真值：玻璃瓶无 `potion_contents` 默认值，见 `data/777/full/items.json`；")
    L.append("/// 药水三瓶 + 箭有默认值，箭不在酿造口径内）。")
    L.append("pub fn carries_potion_contents(id: i32) -> bool {")
    L.append("    id == ITEM_POTION || id == ITEM_SPLASH_POTION || id == ITEM_LINGERING_POTION")
    L.append("}")
    L.append("")
    L.append("/// 默认药水类型下标（水瓶，见 DEFAULT_POTION）。")
    L.append("pub fn default_potion() -> usize {")
    L.append('    potion_index(DEFAULT_POTION).expect("POTIONS must contain water")')
    L.append("}")
    L.append("")
    L.append("#[cfg(test)]")
    L.append("mod tests {")
    L.append("    use super::*;")
    L.append("    fn pi(name: &str) -> usize { potion_index(name).unwrap() }")
    L.append("    #[test]")
    L.append("    fn brewing_covers_jar_truth() {")
    L.append(f"        assert_eq!(BREWING.len(), {WANT_FILES}, \"P69 jar 直提 brewing 总数\");")
    L.append("        let potion = mc_registry::item_id(\"minecraft:potion\").unwrap() as i32;")
    L.append("        let splash = mc_registry::item_id(\"minecraft:splash_potion\").unwrap() as i32;")
    L.append("        let lingering = mc_registry::item_id(\"minecraft:lingering_potion\").unwrap() as i32;")
    L.append("        let wart = mc_registry::item_id(\"minecraft:nether_wart\").unwrap() as i32;")
    L.append("        let powder = mc_registry::item_id(\"minecraft:gunpowder\").unwrap() as i32;")
    L.append("        let blaze = mc_registry::item_id(\"minecraft:blaze_powder\").unwrap() as i32;")
    L.append("        assert_eq!(brew_result(potion, pi(\"minecraft:water\"), wart), Some((potion, pi(\"minecraft:awkward\"))), \"水瓶+地狱疣=粗制\");")
    L.append("        assert_eq!(brew_result(potion, pi(\"minecraft:awkward\"), blaze), Some((potion, pi(\"minecraft:strength\"))), \"粗制+烈焰粉=力量\");")
    L.append("        assert_eq!(brew_result(potion, pi(\"minecraft:awkward\"), powder), Some((splash, pi(\"minecraft:awkward\"))), \"火药变喷溅瓶\");")
    L.append("        assert_eq!(brew_result(lingering, pi(\"minecraft:awkward\"), powder), None, \"滞留瓶加火药无配方\");")
    L.append("    }")
    L.append("    #[test]")
    L.append("    fn potion_holder_ids_match_jar_registry_order() {")
    L.append("        // jar `PotionIds` 顺序真值（B返工，见 HANDOFF §5.62）：water=0 … infested=45。")
    L.append("        assert_eq!(POTIONS.len(), 45);")
    L.append("        assert_eq!(POTION_HOLDER_IDS.len(), 45);")
    L.append("        assert_eq!(potion_holder_id(pi(\"minecraft:water\")), 0);")
    L.append("        assert_eq!(potion_holder_id(pi(\"minecraft:mundane\")), 1);")
    L.append("        assert_eq!(potion_holder_id(pi(\"minecraft:thick\")), 2);")
    L.append("        assert_eq!(potion_holder_id(pi(\"minecraft:awkward\")), 3);")
    L.append("        assert_eq!(potion_holder_id(pi(\"minecraft:strength\")), 34);")
    L.append("        assert_eq!(potion_holder_id(pi(\"minecraft:infested\")), 45);")
    L.append("        assert_eq!(potion_index_from_holder(0), Some(pi(\"minecraft:water\")));")
    L.append("        assert_eq!(potion_index_from_holder(34), Some(pi(\"minecraft:strength\")));")
    L.append("        assert_eq!(potion_index_from_holder(39), None, \"luck 无配方覆盖\");")
    L.append("        assert_eq!(potion_index_from_holder(999), None);")
    L.append("    }")
    L.append("}")
    L.append("")
    return "\n".join(L) + "\n"


def main():
    check = "--check" in sys.argv
    item_ids = load_items()
    ordered, skipped = collect(item_ids)
    text = render(ordered, item_ids)
    if check:
        cur = OUT.read_text(encoding="utf-8") if OUT.is_file() else ""
        if cur != text:
            print(f"gen_brewing: 不一致 (rows={len(ordered)} skipped={skipped})")
            sys.exit(1)
        print(f"gen_brewing: 一致 rows={len(ordered)}")
        return
    OUT.write_text(text, encoding="utf-8", newline="")
    print(f"brewing rows: {len(ordered)} skipped: {skipped}")


if __name__ == "__main__":
    main()
