#!/usr/bin/env python3
"""P103: 从 data/777/full/advancements.json 生成 mc-network 成就定义表。

用法: python scripts/gen_advancements.py [--check]
  重写 crates/mc-network/src/advancements_data.rs（整文件生成）；
  --check 只校验一致性（不一致 exit 1），并跑全部结构校验。

口径：
- 源 JSON 共 1866 条（可见树 126 条带 display + recipes/* 隐藏 1740 条），
  由 Pumpkin 生成表 `crates/pumpkin-data/src/generated/advancement.rs`
  （master 只读参照）逐条提取：id/parent/send_telemetry/display
  (title/description 翻译键、icon 物品+计数、frame、background、
  show_toast/hidden/announce_to_chat、x/y)/requirements/criteria
  (name+trigger+条件摘要)/reward(经验, 配方恒空)。
  条件只保留 kind + 关键参数（inventory_changed 的全部谓词
  items/tag/count/durability/enchantments、placed_block 的 block/item、
  recipe 类的 arg）；其余条件只记 variant 名（服务端不评估）。
- inventory_changed 谓词带 count/durability/enchantments 约束的，
  生成时跳过该谓词（并计数报告）；tag 谓词按 data/777/full/tags_item
  递归解析成员，成员物品必须在 items.json 中。
- 结构校验（任一失败 exit 1）：id 唯一、parent 自洽（在表内或 None）、
  icon 物品存在且 count>=1、frame ∈ {task,challenge,goal}、
  requirements 名 ⊆ criteria 名、explicit 物品存在。
"""
import json
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ADV_JSON = ROOT / "data/777/full/advancements.json"
ITEMS_JSON = ROOT / "data/777/items.json"
BLOCKS_JSON = ROOT / "data/777/blocks.json"
TAGS_DIR = ROOT / "data/777/full/tags_item"
OUT_RS = ROOT / "crates/mc-network/src/advancements_data.rs"

FRAME_ID = {"task": 0, "challenge": 1, "goal": 2}


def to_mc(name):
    return name if ":" in name else "minecraft:" + name


def load_items():
    raw = json.loads(ITEMS_JSON.read_text(encoding="utf-8"))
    return {("minecraft:" + k if ":" not in k else k) for k in raw}


def load_block_names():
    try:
        raw = json.loads(BLOCKS_JSON.read_text(encoding="utf-8"))
    except Exception:
        return set()
    names = set()
    blocks = raw.get("blocks", raw) if isinstance(raw, dict) else raw
    if isinstance(blocks, dict):
        blocks = list(blocks.values())
    for b in blocks:
        if isinstance(b, dict) and "name" in b:
            names.add(to_mc(b["name"]))
    return names


def load_tags(item_names):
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
    return {t: tuple(m for m in ms if m in item_names) for t, ms in resolved.items()}


def rust_str(s):
    out = ['"']
    for c in s:
        if c == '"':
            out.append('\\"')
        elif c == '\\':
            out.append('\\\\')
        elif c == '\n':
            out.append('\\n')
        elif c == '\r':
            out.append('\\r')
        elif c == '\t':
            out.append('\\t')
        elif ord(c) < 0x20:
            out.append('\\u{%x}' % ord(c))
        else:
            out.append(c)
    out.append('"')
    return ''.join(out)


def rust_f32(v):
    r = repr(float(v))
    if 'e' in r or 'E' in r:
        # 小数走科学计数时 Rust 同样可读（1e2f32 合法字面量需带 f32 后缀处理由调用方加）
        return r
    if '.' not in r:
        r += '.0'
    return r


def criterion_rust(crit, known_tags, item_names, stats):
    cond = crit.get("condition", {})
    kind = cond.get("kind", "other")
    items = []
    tag = ""
    block = ""
    item = ""
    arg = ""
    if kind == "inventory_changed":
        for pred in cond.get("predicates", []):
            if (pred.get("count_min") or pred.get("count_max") or pred.get("durability_min")
                    or pred.get("durability_max") or pred.get("enchantments")):
                stats["skipped_predicates"] += 1
                continue
            for it in pred.get("items", []):
                it = to_mc(it)
                assert it in item_names, f"unknown inventory item {it}"
                if it not in items:
                    items.append(it)
            t = pred.get("tag")
            if t:
                t = to_mc(t)
                if not tag:
                    tag = t
                for m in known_tags.get(t, ()):
                    if m not in items:
                        items.append(m)
                if t not in known_tags:
                    stats["unknown_tags"] += 1
    elif kind == "placed_block":
        block = to_mc(cond["block"]) if cond.get("block") else ""
        item = to_mc(cond["item"]) if cond.get("item") else ""
    elif kind in ("recipe_crafted", "recipe_unlocked", "player_generates_container_loot", "crafter_recipe_crafted"):
        arg = cond.get("arg", "")
    items_rust = "&[" + ",".join(rust_str(i) for i in items) + "]"
    return (
        f'AdvancementCriterionDef{{name:{rust_str(crit["name"])},trigger:{rust_str(crit["trigger"])},'
        f'items:{items_rust},tag:{rust_str(tag)},block:{rust_str(block)},item:{rust_str(item)},arg:{rust_str(arg)}}}'
    )


def main():
    check_only = "--check" in sys.argv
    entries = json.loads(ADV_JSON.read_text(encoding="utf-8"))
    item_names = load_items()
    block_names = load_block_names()
    known_tags = load_tags(item_names)
    stats = Counter()
    # 结构校验：唯一 id / parent 自洽。
    ids = [e["id"] for e in entries]
    assert len(ids) == len(set(ids)), "duplicate advancement ids"
    idset = set(ids)
    for e in entries:
        if e.get("parent") is not None:
            assert e["parent"] in idset, f"parent not in table: {e['id']} -> {e['parent']}"
        crit_names = {c["name"] for c in e["criteria"]}
        for group in e["requirements"]:
            for n in group:
                assert n in crit_names, f"requirement {n} not a criterion of {e['id']}"
        d = e.get("display")
        if d:
            assert d["icon_item"] in item_names, f"unknown icon item {d['icon_item']} ({e['id']})"
            assert int(d["icon_count"]) >= 1, f"bad icon count {e['id']}"
            assert d["frame"] in FRAME_ID, f"unknown frame {d['frame']} ({e['id']})"
    lines = [
        "// @generated by scripts/gen_advancements.py — DO NOT EDIT.",
        f"// Source: data/777/full/advancements.json ({len(entries)} entries; Pumpkin generated table derived, see gen script header).",
        "// P103: trigger/condition 摘要见脚本口径；lines=re-exports via crate::advancements types.",
        "",
        "use crate::advancements::{AdvancementCriterionDef, AdvancementDef, AdvancementDisplayDef};",
        "use mc_protocol::packets::AdvancementFrame;",
        "",
        "/// 全量成就定义表（可见树 + recipes/* 隐藏条目；排序按 id）。",
        "pub static ADVANCEMENT_DEFS: &[AdvancementDef] = &[",
    ]
    for e in sorted(entries, key=lambda x: x["id"]):
        d = e.get("display")
        if d:
            bg = f'Some({rust_str(d["background"])})' if d.get("background") else "None"
            frame = {0: "AdvancementFrame::Task", 1: "AdvancementFrame::Challenge", 2: "AdvancementFrame::Goal"}[FRAME_ID[d["frame"]]]
            disp = (
                f'Some(AdvancementDisplayDef{{title_key:{rust_str(d["title_key"])},'
                f'description_key:{rust_str(d["description_key"])},icon_item:{rust_str(d["icon_item"])},'
                f'icon_count:{int(d["icon_count"])},frame:{frame},background:{bg},'
                f'show_toast:{str(bool(d["show_toast"])).lower()},hidden:{str(bool(d["hidden"])).lower()},'
                f'announce_to_chat:{str(bool(d["announce_to_chat"])).lower()},x:{rust_f32(d["x"])},y:{rust_f32(d["y"])}}})'
            )
        else:
            disp = "None"
        parent = f'Some({rust_str(e["parent"])})' if e.get("parent") else "None"
        reqs = "&[" + ",".join("&[" + ",".join(rust_str(n) for n in g) + "]" for g in e["requirements"]) + "]"
        crits = "&[" + ",".join(criterion_rust(c, known_tags, item_names, stats) for c in e["criteria"]) + "]"
        recipes = "&[" + ",".join(rust_str(r) for r in e.get("reward_recipes", [])) + "]"
        lines.append(
            f'AdvancementDef{{id:{rust_str(e["id"])},parent:{parent},send_telemetry:{str(bool(e["send_telemetry"])).lower()},'
            f'display:{disp},reward_experience:{int(e.get("reward_experience", 0))},reward_recipes:{recipes},'
            f'requirements:{reqs},criteria:{crits}}},'
        )
    lines.append("];")
    lines.append("")
    lines.append(f"/// 定义条数 exact pin（漂移即失败）。")
    lines.append(f"pub const ADVANCEMENT_DEF_COUNT: usize = {len(entries)};")
    text = "\n".join(lines) + "\n"
    if check_only:
        current = OUT_RS.read_text(encoding="utf-8") if OUT_RS.exists() else ""
        if current != text:
            print("gen_advancements: advancements_data.rs 与生成结果不一致")
            sys.exit(1)
        print(f"gen_advancements: 一致 (entries={len(entries)}, skipped_predicates={stats['skipped_predicates']}, unknown_tags={stats['unknown_tags']})")
        return
    OUT_RS.write_text(text, encoding="utf-8")
    by_prefix = Counter(e["id"].split(":")[1].split("/")[0] for e in entries)
    print(f"total: {len(entries)} by_prefix={dict(by_prefix)}")
    print(f"display: {sum(1 for e in entries if e.get('display'))}, criteria: {sum(len(e['criteria']) for e in entries)}")
    print(f"skipped_predicates={stats['skipped_predicates']} unknown_tags={stats['unknown_tags']}")


if __name__ == "__main__":
    main()
