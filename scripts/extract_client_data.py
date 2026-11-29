#!/usr/bin/env python3
"""P65: 从真实 26.3 客户端 jar 直接提取配方 + 物品标签（逆向数据源）。

用法:
  python scripts/extract_client_data.py [--jar PATH] [--check]

默认 jar: %APPDATA%/.minecraft/versions/26.3/26.3.jar（可由 --jar 或
环境变量 MC_CLIENT_JAR 覆盖）。提取：
  data/minecraft/recipe/**/*.json -> data/777/full/recipes/**/*.json
  data/minecraft/tags/item/**/*.json -> data/777/full/tags_item/**/*.json
均为客户端原始相对路径（brewing/potion_x、enchantable/armor 等子目录如实保留），
内容逐字节原样写出；jar 里没有的旧文件会被删除（保证数据源 == 客户端）。
--check 只比对不一致（exit 1），不写盘。

提取后跑: python scripts/gen_recipes.py && python scripts/check_recipes.py
"""
import hashlib
import json
import os
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RECIPES_DIR = ROOT / "data/777/full/recipes"
TAGS_DIR = ROOT / "data/777/full/tags_item"

DEFAULT_JAR = os.path.join(
    os.environ.get("APPDATA", ""), ".minecraft", "versions", "26.3", "26.3.jar")


def find_jar(argv):
    if "--jar" in argv:
        return argv[argv.index("--jar") + 1]
    env = os.environ.get("MC_CLIENT_JAR")
    if env:
        return env
    return DEFAULT_JAR


def main():
    check_only = "--check" in sys.argv
    jar_path = find_jar(sys.argv)
    if not os.path.isfile(jar_path):
        print(f"client jar not found: {jar_path}")
        print("hint: --jar PATH 或 MC_CLIENT_JAR 环境变量指定 26.3 客户端 jar")
        sys.exit(2)
    with open(jar_path, "rb") as f:
        digest = hashlib.sha256(f.read()).hexdigest()
    z = zipfile.ZipFile(jar_path)
    wanted = {}
    for n in z.namelist():
        if n.startswith("data/minecraft/recipe/") and n.endswith(".json"):
            wanted[RECIPES_DIR / n[len("data/minecraft/recipe/"):]] = n
        elif n.startswith("data/minecraft/tags/item/") and n.endswith(".json"):
            wanted[TAGS_DIR / n[len("data/minecraft/tags/item/"):]] = n
    if not wanted:
        print("no recipes/tags found in jar (wrong version?)")
        sys.exit(2)
    if check_only:
        bad = []
        for local, arc in sorted(wanted.items()):
            raw = z.read(arc)
            if not local.is_file() or local.read_bytes() != raw:
                bad.append(str(local.relative_to(ROOT)))
        stale = [str(p.relative_to(ROOT)) for p in
                 list(RECIPES_DIR.rglob("*.json")) + list(TAGS_DIR.rglob("*.json"))
                 if p not in wanted]
        if bad or stale:
            print(f"mismatch: {len(bad)} changed/missing, {len(stale)} stale")
            for s in (bad + stale)[:10]:
                print("  ", s)
            sys.exit(1)
        print(f"extract_client_data: 一致 (jar sha256 {digest[:12]}, "
              f"{len(wanted)} files)")
        return
    for d in (RECIPES_DIR, TAGS_DIR):
        d.mkdir(parents=True, exist_ok=True)
    n_write, n_del = 0, 0
    for local, arc in sorted(wanted.items()):
        local.parent.mkdir(parents=True, exist_ok=True)
        raw = z.read(arc)
        if not local.is_file() or local.read_bytes() != raw:
            local.write_bytes(raw)  # jar 原始字节原样写出，不做任何重排
            n_write += 1
    for p in list(RECIPES_DIR.rglob("*.json")) + list(TAGS_DIR.rglob("*.json")):
        if p not in wanted:
            p.unlink()
            n_del += 1
    print(f"extract_client_data: jar sha256 {digest[:12]}, wrote {n_write}, deleted {n_del}, "
          f"total {len(wanted)}")


if __name__ == "__main__":
    main()
