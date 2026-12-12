#!/usr/bin/env python3
"""P127: 从仓库数据生成铁砧修理材料表（crates/mc-world/src/anvil.rs 的 GEN 标记块）。

数据源（同一 26.3/777 提取链，但两处独立文件互相校验）：
- data/777/full/items.json：每个物品的 `minecraft:repairable` 组件
  （75 件可修物品；值为单个物品 id 或 `#minecraft:...` 标签引用）。
- data/777/full/tags_item/*.json：标签成员表（本脚本递归展开嵌套标签，
  如 wooden 工具的 `#minecraft:planks`）。

用法：
  python3 scripts/gen_anvil.py           # 重写 anvil.rs 的 GEN-REPAIRABLE 块
  python3 scripts/gen_anvil.py --check   # 只校验块与数据一致（不一致退出码 1）
"""
import json
import os
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ITEMS = os.path.join(ROOT, "data/777/full/items.json")
TAGS = os.path.join(ROOT, "data/777/full/tags_item")
TARGET = os.path.join(ROOT, "crates/mc-world/src/anvil.rs")
START = "// === GEN-REPAIRABLE-START ==="
END = "// === GEN-REPAIRABLE-END ==="


def tag_members(tag: str, seen: frozenset = frozenset()) -> list:
    if tag in seen:
        raise SystemExit(f"tag cycle: {tag}")
    path = os.path.join(TAGS, tag + ".json")
    if not os.path.exists(path):
        raise SystemExit(f"missing tag file: {path}")
    vals = json.load(open(path))["values"]
    out = []
    for v in vals:
        s = v if isinstance(v, str) else v["id"]
        if s.startswith("#minecraft:"):
            out += tag_members(s[len("#minecraft:"):], seen | {tag})
        elif s.startswith("#"):
            out += tag_members(s[1:], seen | {tag})
        else:
            out.append(s if s.startswith("minecraft:") else f"minecraft:{s}")
    return out


def build() -> list:
    items = json.load(open(ITEMS))
    rows = []
    for name in sorted(items):
        rep = items[name].get("components", {}).get("minecraft:repairable")
        if not rep:
            continue
        field = rep["items"]
        mats = tag_members(field[len("#minecraft:"):]) if field.startswith("#") else [field]
        mats = [m if m.startswith("minecraft:") else f"minecraft:{m}" for m in mats]
        for m in mats:
            if m[len("minecraft:"):] not in items:
                raise SystemExit(f"material {m} for {name} not in items.json")
        lst = ", ".join(f'"{m}"' for m in mats)
        rows.append(f'    ("minecraft:{name}", &[{lst}]),')
    return rows


def render(rows):
    return "\n".join([START] + rows + [END])


def main():
    check = "--check" in sys.argv
    block = render(build())
    text = open(TARGET).read()
    if START not in text or END not in text:
        raise SystemExit(f"markers missing in {TARGET}")
    before, rest = text.split(START, 1)
    _, after = rest.split(END, 1)
    old = START + rest.split(END, 1)[0] + END
    if check:
        if old.strip() != block.strip():
            print("anvil repairable table STALE (run scripts/gen_anvil.py)", file=sys.stderr)
            return 1
        print(f"anvil repairable table OK ({len(build())} repairable entries)")
        return 0
    open(TARGET, "w").write(before + block + after)
    print(f"wrote {len(build())} repairable entries")
    return 0


if __name__ == "__main__":
    sys.exit(main())
