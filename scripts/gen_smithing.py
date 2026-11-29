#!/usr/bin/env python3
"""P69: 从 data/777/full/recipes 生成 crates/mc-world/src/smithing.rs 锻造表。

两类（jar 直提，按配方名去重计数断言）：
- smithing_transform 12：template(物品) + base(物品/tag) + addition(物品/tag)
  -> result(物品, count)。
- smithing_trim 18：template(物品) + base(#trimmable_armor) + addition(#trim_materials)
  + pattern(样式 id，非物品) -> result 缺省（= base 原样，饰纹无 NBT 口径）。

tag 输入不展开（与 gen_recipes.py 同一套 tags_item 口径，运行时按成员归属
匹配）；单个文件只收一种 template。用法: python scripts/gen_smithing.py [--check]
"""
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RECIPES_DIR = ROOT / "data/777/full/recipes"
TAGS_DIR = ROOT / "data/777/full/tags_item"
ITEMS_JSON = ROOT / "data/777/items.json"
OUT = ROOT / "crates/mc-world/src/smithing.rs"

WANT_TRANSFORM = 12
WANT_TRIM = 18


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


def ref_of(node):
    """配料引用 -> ("ITEM", mc) / ("TAG", mc) / None。"""
    if isinstance(node, str):
        node = node.strip()
        if node.startswith("#"):
            return ("TAG", to_mc(node[1:]))
        return ("ITEM", to_mc(node))
    if isinstance(node, dict):
        if "item" in node:
            return ("ITEM", to_mc(node["item"]))
        if "tag" in node:
            t = node["tag"]
            return ("TAG", to_mc(t[1:] if t.startswith("#") else t))
    return None


def collect(item_ids, known_tags):
    transform = []
    trim = []
    skipped = {}
    for path in sorted(RECIPES_DIR.rglob("*.json")):
        try:
            d = json.loads(path.read_text(encoding="utf-8"))
        except Exception:
            skipped["bad json"] = skipped.get("bad json", 0) + 1
            continue
        t = d.get("type")
        if t not in ("minecraft:smithing_transform", "minecraft:smithing_trim"):
            continue
        name = path.relative_to(RECIPES_DIR).with_suffix("").as_posix()
        tpl, base, add = ref_of(d.get("template")), ref_of(d.get("base")), ref_of(d.get("addition"))
        if tpl is None or tpl[0] != "ITEM" or tpl[1] not in item_ids:
            skipped["bad template"] = skipped.get("bad template", 0) + 1
            continue
        if base is None or add is None:
            skipped["bad base/add"] = skipped.get("bad base/add", 0) + 1
            continue
        for kind, mc in (base, add):
            if kind == "ITEM" and mc not in item_ids:
                skipped["unknown item"] = skipped.get("unknown item", 0) + 1
                base = add = None
                break
            if kind == "TAG" and not known_tags.get(mc):
                skipped["unknown tag"] = skipped.get("unknown tag", 0) + 1
                base = add = None
                break
        if base is None:
            continue
        if t == "minecraft:smithing_transform":
            res = d.get("result", {})
            if not isinstance(res, dict) or "id" not in res:
                skipped["bad result"] = skipped.get("bad result", 0) + 1
                continue
            out_mc = to_mc(res["id"])
            if out_mc not in item_ids:
                skipped["unknown result"] = skipped.get("unknown result", 0) + 1
                continue
            transform.append((tpl[1], base, add, out_mc, int(res.get("count", 1)), name))
        else:
            pattern = d.get("pattern", "")
            if not isinstance(pattern, str) or not pattern:
                skipped["bad pattern"] = skipped.get("bad pattern", 0) + 1
                continue
            trim.append((tpl[1], base, add, to_mc(pattern), name))
    transform.sort(key=lambda r: r[5])
    trim.sort(key=lambda r: r[4])
    # 按配方名去重（同名文件覆盖，jar 口径下无重复，仅防御）。
    transform = list({r[5]: r for r in transform}.values())
    trim = list({r[4]: r for r in trim}.values())
    return transform, trim, skipped


def render(transform, trim, item_ids, known_tags):
    need_items = set()
    need_tags = set()
    for tpl, base, add, *_ in transform:
        need_items.add(tpl)
        for kind, mc in (base, add):
            (need_items if kind == "ITEM" else need_tags).add(mc)
    for tpl, base, add, _pat, _name in trim:
        need_items.add(tpl)
        for kind, mc in (base, add):
            (need_items if kind == "ITEM" else need_tags).add(mc)
    # trim 输出 = base 原样：base 为物品时也需 const。
    for _tpl, base, _add, _pat, _name in trim:
        if base[0] == "ITEM":
            need_items.add(base[1])
    for row in transform:
        need_items.add(row[3])
    # tag 成员也要有 const（SMITH_TAGS 引用它们）。
    for mc in list(need_tags):
        need_items.update(m for m in known_tags.get(mc, ()) if m in item_ids)
    const_of = {}
    for mc in sorted(need_items):
        base = "ITEM_" + mc.split(":", 1)[1].upper().replace("-", "_")
        const_of[mc] = re.sub(r"[^A-Z0-9_]", "_", base)
    tag_of = {}
    for mc in sorted(need_tags):
        base = "TAG_" + mc.split(":", 1)[1].upper().replace("-", "_")
        tag_of[mc] = re.sub(r"[^A-Z0-9_]", "_", base)

    L = []
    L.append("//! smithing: P69 锻造配方表（scripts/gen_smithing.py 从 jar 直提数据生成；勿手改）。")
    L.append("//! smithing_transform 12（template + base + addition -> result）/ smithing_trim 18")
    L.append("//! （template + base + addition -> base 原样；饰纹无 NBT 口径，只校验三槽合法）。")
    L.append("//! tag 输入不展开，运行时按成员归属匹配（与 gen_recipes.py 同一套 tags_item 口径）。")
    L.append("")
    L.append("use crate::registry_id;")
    L.append("")
    L.append("// === GEN-CONSTS-START === (scripts/gen_smithing.py 生成；勿手改)")
    for mc in sorted(need_items):
        L.append(f'const {const_of[mc]}: i32 = registry_id(mc_registry::ITEMS, "{mc}") as i32; // {item_ids[mc]}')
    L.append("// === GEN-CONSTS-END ===")
    L.append("")
    L.append("// === GEN-TAGS-START === (scripts/gen_smithing.py 生成；勿手改)")
    L.append("/// 标签成员表（need id < 0 引用，`-(index+1)`）。")
    L.append("pub static SMITH_TAGS: &[&[i32]] = &[")
    tag_index = {}
    for i, mc in enumerate(sorted(need_tags)):
        tag_index[mc] = i
        mems = ", ".join(const_of[m] for m in known_tags[mc])
        L.append(f"    &[{mems}], // {mc}")
    L.append("];")
    for mc in sorted(need_tags):
        L.append(f"const {tag_of[mc]}: i32 = -{tag_index[mc] + 1};")
    L.append("// === GEN-TAGS-END ===")
    L.append("")

    def ref_expr(ref):
        kind, mc = ref
        return const_of[mc] if kind == "ITEM" else tag_of[mc]

    L.append("// === GEN-TRANSFORM-START === (scripts/gen_smithing.py 生成；勿手改)")
    L.append("/// 升级配方：template 物品 + base 料 + addition 料 -> (产物, 数量, 配方名)。")
    L.append("pub const TRANSFORM: &[(i32, i32, i32, i32, i32, &str)] = &[")
    for tpl, base, add, out, count, name in transform:
        L.append(f'    ({const_of[tpl]}, {ref_expr(base)}, {ref_expr(add)}, {const_of[out]}, {count}, "{name}"),')
    L.append("];")
    L.append("// === GEN-TRANSFORM-END ===")
    L.append("")
    L.append("// === GEN-TRIM-START === (scripts/gen_smithing.py 生成；勿手改)")
    L.append("/// 饰纹配方：template 物品 + base 料 + addition 料 -> base 原样（pattern 仅记录样式 id）。")
    L.append("pub const TRIM: &[(i32, i32, i32, &str, &str)] = &[")
    for tpl, base, add, pattern, name in trim:
        L.append(f'    ({const_of[tpl]}, {ref_expr(base)}, {ref_expr(add)}, "{pattern}", "{name}"),')
    L.append("];")
    L.append("// === GEN-TRIM-END ===")
    L.append("")

    L.append("/// P69 窗口/槽位（jar SmithingMenu 真值：TEMPLATE=0/BASE=1/ADDITION=2/RESULT=3）。")
    L.append("pub const WINDOW_ID: i32 = 8;")
    L.append("pub const TEMPLATE_SLOT: i16 = 0;")
    L.append("pub const BASE_SLOT: i16 = 1;")
    L.append("pub const ADDITION_SLOT: i16 = 2;")
    L.append("pub const RESULT_SLOT: i16 = 3;")
    L.append("/// 窗口内背包区 4..=39 -> 玩家槽 player=win+5（4->9 主包起 … 39->44 快捷栏末）。")
    L.append("pub const INV_BEGIN: i16 = 4;")
    L.append("pub const INV_END: i16 = 39;")
    L.append("")
    L.append("fn tag_members(tag_id: i32) -> &'static [i32] {")
    L.append("    if tag_id >= 0 { return &[]; }")
    L.append("    SMITH_TAGS.get((-tag_id - 1) as usize).copied().unwrap_or(&[])")
    L.append("}")
    L.append("")
    L.append("fn accepts(need: i32, have: i32) -> bool {")
    L.append("    if need >= 0 { need == have } else { tag_members(need).contains(&have) }")
    L.append("}")
    L.append("")
    L.append("/// 升级匹配：三槽 (template, base, addition) 全命中才有产物。")
    L.append("pub fn transform_result(template: i32, base: i32, addition: i32) -> Option<(i32, i32)> {")
    L.append("    TRANSFORM.iter().find(|(t, b, a, _, _, _)| {")
    L.append("        *t == template && accepts(*b, base) && accepts(*a, addition)")
    L.append("    }).map(|(_, _, _, o, c, _)| (*o, *c))")
    L.append("}")
    L.append("")
    L.append("/// 饰纹匹配：产物 = base 原样（仅校验三槽合法 + 模板对得上）。")
    L.append("pub fn trim_result(template: i32, base: i32, addition: i32) -> Option<(i32, i32)> {")
    L.append("    TRIM.iter().find(|(t, b, a, _, _)| {")
    L.append("        *t == template && accepts(*b, base) && accepts(*a, addition)")
    L.append("    }).map(|_| (base, 1))")
    L.append("}")
    L.append("")
    L.append("/// 任一锻造产物（升级优先，饰纹次之；两表 template 无交集，顺序无歧义）。")
    L.append("pub fn smithing_result(template: i32, base: i32, addition: i32) -> Option<(i32, i32)> {")
    L.append("    transform_result(template, base, addition).or_else(|| trim_result(template, base, addition))")
    L.append("}")
    L.append("")
    L.append("/// SHIFT 进料路由（粗口径：任一表接受即对应槽；调用方再按空槽落子）。")
    L.append("pub fn is_template(id: i32) -> bool {")
    L.append("    TRANSFORM.iter().any(|(t, _, _, _, _, _)| *t == id)")
    L.append("        || TRIM.iter().any(|(t, _, _, _, _)| *t == id)")
    L.append("}")
    L.append("pub fn accepts_base(id: i32) -> bool {")
    L.append("    TRANSFORM.iter().any(|(_, b, _, _, _, _)| accepts(*b, id))")
    L.append("        || TRIM.iter().any(|(_, b, _, _, _)| accepts(*b, id))")
    L.append("}")
    L.append("pub fn accepts_addition(id: i32) -> bool {")
    L.append("    TRANSFORM.iter().any(|(_, _, a, _, _, _)| accepts(*a, id))")
    L.append("        || TRIM.iter().any(|(_, _, a, _, _)| accepts(*a, id))")
    L.append("}")
    L.append("")
    L.append("#[cfg(test)]")
    L.append("mod tests {")
    L.append("    use super::*;")
    L.append("    fn names(rows: &[(&str,)]) -> usize { rows.len() }")
    L.append("    #[test]")
    L.append("    fn smithing_covers_jar_truth() {")
    L.append(f"        assert_eq!(TRANSFORM.len(), {WANT_TRANSFORM}, \"P69 jar 直提 transform 总数\");")
    L.append(f"        assert_eq!(TRIM.len(), {WANT_TRIM}, \"P69 jar 直提 trim 总数\");")
    L.append("        let _ = names(&[]);")
    L.append("        let tpl = mc_registry::item_id(\"minecraft:netherite_upgrade_smithing_template\").unwrap() as i32;")
    L.append("        let axe = mc_registry::item_id(\"minecraft:diamond_axe\").unwrap() as i32;")
    L.append("        let ingot = mc_registry::item_id(\"minecraft:netherite_ingot\").unwrap() as i32;")
    L.append("        let naxe = mc_registry::item_id(\"minecraft:netherite_axe\").unwrap() as i32;")
    L.append("        assert_eq!(transform_result(tpl, axe, ingot), Some((naxe, 1)), \"钻石斧+模板+锭=下界合金斧\");")
    L.append("        let stone = mc_registry::item_id(\"minecraft:stone\").unwrap() as i32;")
    L.append("        assert_eq!(transform_result(tpl, stone, ingot), None, \"石头不能升级\");")
    L.append("        let bolt = mc_registry::item_id(\"minecraft:bolt_armor_trim_smithing_template\").unwrap() as i32;")
    L.append("        let chest = mc_registry::item_id(\"minecraft:diamond_chestplate\").unwrap() as i32;")
    L.append("        let quartz = mc_registry::item_id(\"minecraft:quartz\").unwrap() as i32;")
    L.append("        assert_eq!(trim_result(bolt, chest, quartz), Some((chest, 1)), \"饰纹产物=盔甲原样\");")
    L.append("        assert_eq!(trim_result(bolt, stone, quartz), None, \"石头不能饰纹\");")
    L.append("        assert_eq!(smithing_result(tpl, axe, ingot), Some((naxe, 1)));")
    L.append("    }")
    L.append("}")
    L.append("")
    return "\n".join(L) + "\n"


def main():
    check = "--check" in sys.argv
    item_ids = load_items()
    known_tags = {t: tuple(sorted(m for m in ms if m in item_ids)) for t, ms in load_tags().items()}
    known_tags = {t: ms for t, ms in known_tags.items() if ms}
    transform, trim, skipped = collect(item_ids, known_tags)
    text = render(transform, trim, item_ids, known_tags)
    if check:
        cur = OUT.read_text(encoding="utf-8") if OUT.is_file() else ""
        if cur != text:
            print(f"gen_smithing: 不一致 (transform={len(transform)} trim={len(trim)} skipped={skipped})")
            sys.exit(1)
        print(f"gen_smithing: 一致 transform={len(transform)} trim={len(trim)}")
        return
    OUT.write_text(text, encoding="utf-8", newline="")
    print(f"smithing rows: transform={len(transform)} trim={len(trim)} skipped={skipped}")


if __name__ == "__main__":
    main()
