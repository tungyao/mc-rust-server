#!/usr/bin/env python3
"""P67: 从 data/777/full/recipes 生成 crates/mc-world/src/stonecutting.rs 切石表。
jar直提真值，单物品输入->(产物,count)，351条，零tag。
用法: python scripts/gen_stonecutting.py [--check]
"""
import json, re, sys
from pathlib import Path
ROOT = Path(__file__).resolve().parent.parent
RECIPES_DIR = ROOT / "data/777/full/recipes"
ITEMS_JSON = ROOT / "data/777/items.json"
OUT = ROOT / "crates/mc-world/src/stonecutting.rs"

def to_mc(name):
    return name if ":" in name else "minecraft:" + name

def load_items():
    raw = json.loads(ITEMS_JSON.read_text(encoding="utf-8"))
    return {("minecraft:"+k if ":" not in k else k): v["id"] for k,v in raw.items()}

def collect(item_ids):
    rows = []
    skipped = {}
    def skip(k):
        skipped[k] = skipped.get(k, 0) + 1
    for path in sorted(RECIPES_DIR.rglob("*.json")):
        try:
            d = json.loads(path.read_text(encoding="utf-8"))
        except Exception:
            skip("bad json"); continue
        if d.get("type") != "minecraft:stonecutting":
            continue
        name = path.relative_to(RECIPES_DIR).with_suffix("").as_posix()
        ing = d.get("ingredient")
        res = d.get("result")
        # ingredient: str item | {item} (tag => skip, 实测0个)
        if isinstance(ing, str):
            in_mc = to_mc(ing)
        elif isinstance(ing, dict) and "item" in ing:
            in_mc = to_mc(ing["item"])
        else:
            skip("non-item ingredient"); continue
        if not isinstance(res, dict) or "id" not in res:
            skip("bad result"); continue
        out_mc = to_mc(res["id"])
        count = res.get("count", 1)
        if in_mc not in item_ids or out_mc not in item_ids:
            skip("unknown item"); continue
        if not isinstance(count, int) or count <= 0:
            skip("bad count"); continue
        rows.append((in_mc, out_mc, count, name))
    # 去重(输入,输出,count)全同
    uniq = {}
    for r in rows:
        uniq.setdefault((r[0], r[1], r[2]), r[3])
    ordered = sorted(((v, k[0], k[1], k[2]) for k, v in uniq.items()))
    return ordered, skipped

def render(ordered, item_ids):
    need = sorted({x for _, a, b, _ in ordered for x in (a, b)})
    lines = []
    lines.append("//! stonecutting: P67 切石机配方表（scripts/gen_stonecutting.py 从 jar 直提数据生成；勿手改）。")
    lines.append("//! 输入均为单物品（26.3 实测 351 条零 tag），`input` -> `(output, count)`。")
    lines.append("")
    lines.append("use crate::registry_id;")
    lines.append("")
    lines.append("// === GEN-CONSTS-START === (scripts/gen_stonecutting.py 生成；勿手改)")
    for mc in need:
        base = "ITEM_" + mc.split(":", 1)[1].upper().replace("-", "_")
        base = re.sub(r"[^A-Z0-9_]", "_", base)
        lines.append(f'const {base}: i32 = registry_id(mc_registry::ITEMS, "{mc}") as i32; // {item_ids[mc]}')
    lines.append("// === GEN-CONSTS-END ===")
    lines.append("")
    lines.append("// === GEN-TABLE-START === (scripts/gen_stonecutting.py 生成；勿手改)")
    lines.append("/// 切石配方：(输入物品, 输出物品, 输出数量, 配方名)。同输入多输出，按表序（配方名排序，确定性）。")
    lines.append("pub const STONECUTTING: &[(i32, i32, i32, &str)] = &[")
    const_of = {}
    for mc in need:
        base = "ITEM_" + mc.split(":", 1)[1].upper().replace("-", "_")
        const_of[mc] = re.sub(r"[^A-Z0-9_]", "_", base)
    for name, a, b, c in ordered:
        lines.append(f'    ({const_of[a]}, {const_of[b]}, {c}, "{name}"),')
    lines.append("];")
    lines.append("// === GEN-TABLE-END ===")
    lines.append("")
    lines.append("/// P67 窗口/槽位（jar StonecutterMenu 真值：INPUT=0/RESULT=1，之后接标准背包36槽）。")
    lines.append("pub const WINDOW_ID: i32 = 2;")
    lines.append("pub const INPUT_SLOT: i16 = 0;")
    lines.append("pub const RESULT_SLOT: i16 = 1;")
    lines.append("/// 窗口内背包区 2..=37 -> 玩家槽 player=win+7（2->9主包起 … 37->44快捷栏末）。")
    lines.append("pub const INV_BEGIN: i16 = 2;")
    lines.append("pub const INV_END: i16 = 37;")
    lines.append("")
    lines.append("/// 输入物品的全部切石产物（表序）。")
    lines.append("pub fn results_for(input: i32) -> Vec<(i32, i32)> {")
    lines.append("    STONECUTTING.iter().filter(|(i, _, _, _)| *i == input).map(|(_, o, c, _)| (*o, *c)).collect()")
    lines.append("}")
    lines.append("")
    lines.append("#[cfg(test)]")
    lines.append("mod tests {")
    lines.append("    use super::*;")
    lines.append("    #[test]")
    lines.append("    fn stonecutting_covers_jar_truth() {")
    lines.append('        assert_eq!(STONECUTTING.len(), 351, "P67 jar直提切石配方总数");')
    lines.append("        let stone = mc_registry::item_id(\"minecraft:stone\").unwrap() as i32;")
    lines.append("        let slab = mc_registry::item_id(\"minecraft:stone_slab\").unwrap() as i32;")
    lines.append("        assert!(results_for(stone).contains(&(slab, 2)), \"stone->stone_slabx2\");")
    lines.append("        let andesite = mc_registry::item_id(\"minecraft:andesite\").unwrap() as i32;")
    lines.append("        assert!(results_for(andesite).len() >= 3, \"andesite一进多出\");")
    lines.append("        let cob = mc_registry::item_id(\"minecraft:cobblestone\").unwrap() as i32;")
    lines.append("        assert!(!results_for(cob).is_empty(), \"cobblestone有切石产物\");")
    lines.append("    }")
    lines.append("}")
    lines.append("")
    return "\n".join(lines) + "\n"

def main():
    check = "--check" in sys.argv
    item_ids = load_items()
    ordered, skipped = collect(item_ids)
    text = render(ordered, item_ids)
    if check:
        cur = OUT.read_text(encoding="utf-8") if OUT.is_file() else ""
        if cur != text:
            print(f"gen_stonecutting: 不一致 (rows={len(ordered)} skipped={skipped})")
            sys.exit(1)
        print(f"gen_stonecutting: 一致 rows={len(ordered)}")
        return
    OUT.write_text(text, encoding="utf-8", newline="")
    print(f"stonecutting rows: {len(ordered)} skipped: {skipped}")

if __name__ == "__main__":
    main()
