#!/usr/bin/env python3
"""P69: 从 data/777/full/recipes 生成 crates/mc-world/src/special.rs 特殊合成表。

覆盖 jar 内全部非 shaped/shapeless 合成类型（按文件数断言）：
- crafting_transmute 33（bundle/shulker 染色 32 + map_cloning 1）
- crafting_dye 6（皮革甲染色）、crafting_imbue 1（箭 + 滞留瓶 = 8 毒箭）
- crafting_special_bannerduplicate 16（同色旗复制，1 条参数规则）
- crafting_decorated_pot 1、firework_rocket 1 / firework_star 1 / star_fade 1
- crafting_special_mapextending 1、repairitem 1、shielddecoration 1
- crafting_special_bookcloning 1（任务外附带，原版文件一并覆盖）

tag 输入不展开，运行时按成员归属匹配（与 gen_recipes.py 同口径）。
匹配全部走多重集（位置无关 MVP，饰纹菱形/毒箭环形等形状要求放宽，见 HANDOFF §5.58）；
输出/消耗走 SpecialHit.takes（逐格扣数），imbue 等需扣 8 的单独处理。

用法: python scripts/gen_special.py [--check]
"""
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RECIPES_DIR = ROOT / "data/777/full/recipes"
TAGS_DIR = ROOT / "data/777/full/tags_item"
ITEMS_JSON = ROOT / "data/777/items.json"
OUT = ROOT / "crates/mc-world/src/special.rs"

WANT = {
    "minecraft:crafting_transmute": 33,
    "minecraft:crafting_dye": 6,
    "minecraft:crafting_imbue": 1,
    "minecraft:crafting_special_bannerduplicate": 16,
    "minecraft:crafting_decorated_pot": 1,
    "minecraft:crafting_special_firework_rocket": 1,
    "minecraft:crafting_special_firework_star": 1,
    "minecraft:crafting_special_firework_star_fade": 1,
    "minecraft:crafting_special_mapextending": 1,
    "minecraft:crafting_special_repairitem": 1,
    "minecraft:crafting_special_shielddecoration": 1,
    "minecraft:crafting_special_bookcloning": 1,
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


def ref_of(node):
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
    tables = {t: [] for t in WANT}
    skipped = {}
    for path in sorted(RECIPES_DIR.rglob("*.json")):
        try:
            d = json.loads(path.read_text(encoding="utf-8"))
        except Exception:
            continue
        t = d.get("type")
        if t not in WANT:
            continue
        name = path.relative_to(RECIPES_DIR).with_suffix("").as_posix()
        tables[t].append((name, d))
    # 校验文件数（按类型断言，见 WANT）。
    for t, want in WANT.items():
        got = len(tables[t])
        if got != want:
            skipped[f"count {t}: want {want} got {got}"] = 1
    if skipped:
        return None, skipped
    return tables, skipped


def render(tables, item_ids, known_tags):
    need_items = set()
    need_tags = set()

    def need_ref(r):
        if r is None:
            return
        kind, mc = r
        (need_items if kind == "ITEM" else need_tags).add(mc)

    transmute = []  # (in_ref, mat_ref, out_item, out_count, name)
    map_clone = None  # (in_tag, empty_item, min, max)
    dyes = []  # (target, result, name)
    imbue = None
    banners = []  # per-color banner items
    decorated = []  # 4 refs
    rocket = None
    star = None
    fade = None
    mapext = None
    shield = None
    book = None

    for name, d in tables["minecraft:crafting_transmute"]:
        if name == "map_cloning":
            in_r, mat_r = ref_of(d.get("input")), ref_of(d.get("material"))
            mc = d.get("material_count", {})
            map_clone = (in_r, mat_r, int(mc.get("min", 1)), int(mc.get("max", 8)))
            need_ref(in_r)
            need_ref(mat_r)
            need_items.add("minecraft:map")
            continue
        in_r, mat_r = ref_of(d.get("input")), ref_of(d.get("material"))
        res = d.get("result", {})
        out_mc = to_mc(res["id"]) if isinstance(res, dict) and "id" in res else None
        if in_r is None or mat_r is None or out_mc not in item_ids:
            raise ValueError(f"bad transmute file: {name}")
        need_ref(in_r)
        need_ref(mat_r)
        need_items.add(out_mc)
        transmute.append((in_r, mat_r, out_mc, int(res.get("count", 1)), name))
    transmute.sort(key=lambda r: r[4])
    for name, d in tables["minecraft:crafting_dye"]:
        tgt, res = ref_of(d.get("target")), d.get("result", {})
        out_mc = to_mc(res["id"]) if isinstance(res, dict) and "id" in res else None
        dye_r = ref_of(d.get("dye"))
        if tgt is None or tgt[0] != "ITEM" or out_mc not in item_ids or dye_r is None:
            raise ValueError(f"bad dye file: {name}")
        need_items.add(tgt[1])
        need_items.add(out_mc)
        need_ref(dye_r)
        dyes.append((tgt[1], out_mc, name, dye_r))
    dyes.sort(key=lambda r: r[2])
    dye_tag = dyes[0][3] if dyes else ("TAG", "minecraft:dyes")
    for name, d in tables["minecraft:crafting_imbue"]:
        mat_r, src_r = ref_of(d.get("material")), ref_of(d.get("source"))
        res = d.get("result", {})
        out_mc = to_mc(res["id"]) if isinstance(res, dict) and "id" in res else None
        imbue = (mat_r, src_r, out_mc, int(res.get("count", 1)))
        need_ref(mat_r)
        need_ref(src_r)
        need_items.add(out_mc)
    for name, d in tables["minecraft:crafting_special_bannerduplicate"]:
        b = to_mc(d["banner"]) if isinstance(d.get("banner"), str) else None
        if b not in item_ids:
            raise ValueError(f"bad banner file: {name}")
        need_items.add(b)
        banners.append(b)
    banners.sort()
    for name, d in tables["minecraft:crafting_decorated_pot"]:
        refs = [ref_of(d.get(k)) for k in ("back", "front", "left", "right")]
        if any(r is None for r in refs):
            raise ValueError(f"bad decorated file: {name}")
        for r in refs:
            need_ref(r)
        need_items.add("minecraft:decorated_pot")
        decorated = refs
    for name, d in tables["minecraft:crafting_special_firework_rocket"]:
        rocket = (ref_of(d.get("fuel")), ref_of(d.get("shell")), ref_of(d.get("star")),
                  to_mc(d["result"]["id"]), int(d["result"].get("count", 1)))
        for r in rocket[:3]:
            need_ref(r)
        need_items.add(rocket[3])
    for name, d in tables["minecraft:crafting_special_firework_star"]:
        shapes = d.get("shapes", {})
        shape_refs = []
        for k in ("burst", "creeper", "large_ball", "star"):
            if k in shapes:
                shape_refs.append(ref_of(shapes[k]))
        star = (ref_of(d.get("dye")), ref_of(d.get("fuel")), shape_refs,
                ref_of(d.get("trail")), ref_of(d.get("twinkle")), to_mc(d["result"]["id"]))
        need_ref(star[0])
        need_ref(star[1])
        for r in shape_refs:
            need_ref(r)
        need_ref(star[3])
        need_ref(star[4])
        need_items.add(star[5])
    for name, d in tables["minecraft:crafting_special_firework_star_fade"]:
        fade = (ref_of(d.get("target")), ref_of(d.get("dye")), to_mc(d["result"]["id"]))
        need_ref(fade[0])
        need_ref(fade[1])
        need_items.add(fade[2])
    for name, d in tables["minecraft:crafting_special_mapextending"]:
        mapext = (ref_of(d.get("map")), ref_of(d.get("material")))
        need_ref(mapext[0])
        need_ref(mapext[1])
        need_items.add("minecraft:map")
    for name, d in tables["minecraft:crafting_special_shielddecoration"]:
        shield = (ref_of(d.get("target")), ref_of(d.get("banner")), to_mc(d["result"]["id"]))
        need_ref(shield[0])
        need_ref(shield[1])
        need_items.add(shield[2])
    for name, d in tables["minecraft:crafting_special_bookcloning"]:
        book = (ref_of(d.get("source")), ref_of(d.get("material")), to_mc(d["result"]["id"]))
        need_ref(book[0])
        need_ref(book[1])
        need_items.add(book[2])
    # tag 成员也要有 const（SPECIAL_TAGS 引用它们）。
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
    L.append("//! special: P69 特殊合成表（scripts/gen_special.py 从 jar 直提数据生成；勿手改）。")
    L.append("//! 覆盖全部非 shaped/shapeless 类型：transmute33（含 map_cloning）/dye6/imbue1/")
    L.append("//! bannerduplicate16（1 条参数规则）/decorated1/rocket1/star1/fade1/mapext1/repair1/")
    L.append("//! shield1/bookcloning1。tag 不展开，运行时按成员归属匹配。")
    L.append("//! MVP（见 HANDOFF §5.58）：多重集匹配（位置无关）；无 NBT/耐久/药水颜色/地图缩放跟踪。")
    L.append("")
    L.append("use crate::registry_id;")
    L.append("")
    L.append("// === GEN-CONSTS-START === (scripts/gen_special.py 生成；勿手改)")
    for mc in sorted(need_items):
        L.append(f'const {const_of[mc]}: i32 = registry_id(mc_registry::ITEMS, "{mc}") as i32; // {item_ids[mc]}')
    L.append("// === GEN-CONSTS-END ===")
    L.append("")
    L.append("// === GEN-TAGS-START === (scripts/gen_special.py 生成；勿手改)")
    L.append("/// 标签成员表（负数 id 引用，`-(index+1)`）。")
    L.append("pub static SPECIAL_TAGS: &[&[i32]] = &[")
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

    L.append("// === GEN-TABLES-START === (scripts/gen_special.py 生成；勿手改)")
    L.append("/// 转化配方：(输入料, 材料, 产物, 数量, 配方名)。map_cloning 另见 MAP_CLONE。")
    L.append("pub const TRANSMUTE: &[(i32, i32, i32, i32, &str)] = &[")
    for in_r, mat_r, out_mc, count, name in transmute:
        L.append(f'    ({ref_expr(in_r)}, {ref_expr(mat_r)}, {const_of[out_mc]}, {count}, "{name}"),')
    L.append("];")
    in_r, mat_r, mn, mx = map_clone
    L.append("/// 地图复制：(可复制图 tag, 空图, 最少, 最多)；产物=同图，数量=1+空图数。")
    L.append(f"pub const MAP_CLONE: (i32, i32, i32, i32) = ({ref_expr(in_r)}, {ref_expr(mat_r)}, {mn}, {mx});")
    L.append("/// 染色配方：(目标, 产物, 配方名)；染料统一走 DYE_TAG。")
    L.append("pub const DYE_TARGETS: &[(i32, i32, &str)] = &[")
    for tgt, out_mc, name, _d in dyes:
        L.append(f'    ({const_of[tgt]}, {const_of[out_mc]}, "{name}"),')
    L.append("];")
    L.append(f"pub const DYE_TAG: i32 = {ref_expr(dye_tag)};")
    mat_r, src_r, out_mc, count = imbue
    L.append("/// 毒箭：(箭, 滞留瓶, 产物, 数量)。")
    L.append(f"pub const IMBUE: (i32, i32, i32, i32) = ({ref_expr(mat_r)}, {ref_expr(src_r)}, {const_of[out_mc]}, {count});")
    L.append("/// 旗复制：同色旗颜色表（16 色，参数规则：2 面同色旗 -> 2 面同色旗）。")
    L.append("pub const BANNER_COLORS: &[i32] = &[")
    L.append("    " + ", ".join(const_of[b] for b in banners) + ",")
    L.append("];")
    L.append("/// 饰纹陶罐四槽料（back/front/left/right，均为同 tag）。")
    L.append(f"pub const DECORATED: [i32; 4] = [{', '.join(ref_expr(r) for r in decorated)}];")
    f_r, s_r, st_r, out_mc, count = rocket
    L.append("/// 烟花火箭：(火药, 纸, 星，纸为必备，星可选）-> 火箭×3。")
    L.append(f"pub const ROCKET: (i32, i32, i32, i32, i32) = ({ref_expr(f_r)}, {ref_expr(s_r)}, {ref_expr(st_r)}, {const_of[out_mc]}, {count});")
    d_r, f2_r, shapes, tr_r, tw_r, out2 = star
    L.append("/// 烟花之星：(染料, 火药, [形状料…], 光尘/钻石, 荧石, 产物）。")
    L.append(f"pub const STAR_DYE: i32 = {ref_expr(d_r)};")
    L.append(f"pub const STAR_FUEL: i32 = {ref_expr(f2_r)};")
    L.append(f"pub const STAR_SHAPES: &[i32] = &[{', '.join(ref_expr(r) for r in shapes)}];")
    L.append(f"pub const STAR_TRAIL: i32 = {ref_expr(tr_r)};")
    L.append(f"pub const STAR_TWINKLE: i32 = {ref_expr(tw_r)};")
    L.append(f"pub const STAR_OUT: i32 = {const_of[out2]};")
    t_r, d3_r, out3 = fade
    L.append("/// 星渐变：(星, 染料, 产物）。")
    L.append(f"pub const FADE: (i32, i32, i32) = ({ref_expr(t_r)}, {ref_expr(d3_r)}, {const_of[out3]});")
    m_r, p_r = mapext
    L.append("/// 地图扩展：(可扩展图 tag, 纸）-> 同图×1（缩放等级无 NBT 口径，按原样返图）。")
    L.append(f"pub const MAPEXT: (i32, i32) = ({ref_expr(m_r)}, {ref_expr(p_r)});")
    s_t, s_b, s_o = shield
    L.append("/// 盾徽：(盾, 旗 tag, 产物盾）。")
    L.append(f"pub const SHIELD: (i32, i32, i32) = ({ref_expr(s_t)}, {ref_expr(s_b)}, {const_of[s_o]});")
    b_s, b_m, b_o = book
    L.append("/// 书复制：(成书, 可书写书 tag, 产物成书）；源书不消耗（原版抄写口径）。")
    L.append(f"pub const BOOK: (i32, i32, i32) = ({ref_expr(b_s)}, {ref_expr(b_m)}, {const_of[b_o]});")
    L.append("// === GEN-TABLES-END ===")
    L.append("")
    return "\n".join(L) + "\n"


HAND = r'''
/// P73 手写区（非生成）：特殊匹配器 + 消耗口径。
///
/// 口径（26.3 jar 反编译，见 HANDOFF §5.61）：
/// - 定形（shaped-like，需 3x3 精确位置，2x2 背包格永远不命中）：
///   imbue（中央滞留瓶 + 环箭 8，`ImbueRecipe.matches` 要求 width=height=3 且
///   中央为 source）、decorated（菱形 back=(1,0)/left=(0,1)/right=(2,1)/
///   front=(1,2)，`DecoratedPotRecipe.matches` 按 `(x,y)` 取格）、mapext
///   （纸 `###/#x#/`###，中央成图，`MapExtendingRecipe.pattern`）。
/// - 无序（shapeless-like，多重集，2x2/3x3 通用，线性 `getItem(I)` 遍历）：
///   transmute（含 map_cloning）/dye/banner/rocket/star/fade/shield/book/repair。
/// - 格计数（jar 按非空格计数，不按件数）：rocket 纸槽恰 1/火药槽 1..3/星槽任意；
///   star 火药槽恰 1/染料槽≥1/形状·径迹·闪烁槽各≤1；book 成书槽恰 1 + 空书槽≥1
///   （产物数=空书槽数，源书不消耗）；repair 两槽同物且每槽恰 1 件。
/// 命中返回产物 + 逐格扣数（每槽扣 1 件，原版逐槽 shrink 口径；map_cloning 例外，
/// 整叠扣、产物=1+空图件数）；无命中返回 None（调用方回落 vanilla，绝不吞料）。
/// MVP 残留（Slot 无 component codec，见 §5.58/§5.61）：耐久/附魔合并、旗图案/
/// 旗图案/盾徽转移、地图缩放等级、药水/烟火 NBT、成书代数范围均不跟踪，只做合二为一/
/// 原样返图；repair 不校验可修理组件（同物双 1 件即合，2 泥土亦合，文档化放宽）；
/// banner 不校验空白/图案面（同色双旗即复制）；dye 不校验 DYE 组件。

/// 特殊命中：产物 + 逐格扣数（(格下标, 扣数)）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecialHit {
    pub output: (i32, i32),
    pub takes: Vec<(usize, i32)>,
    pub name: &'static str,
}

fn tag_members(tag_id: i32) -> &'static [i32] {
    if tag_id >= 0 {
        return &[];
    }
    SPECIAL_TAGS.get((-tag_id - 1) as usize).copied().unwrap_or(&[])
}

fn accepts(need: i32, have: i32) -> bool {
    if need >= 0 {
        need == have
    } else {
        tag_members(need).contains(&have)
    }
}

fn occupied(grid: &[Option<(i32, i32)>]) -> Vec<(usize, i32, i32)> {
    grid.iter().enumerate().filter_map(|(i, s)| s.map(|(id, c)| (i, id, c))).collect()
}

/// 逐格扣数（takes 为 (下标, 扣数)；扣完为 0 则清空）。扣数不足返回 false（不改格）。
pub fn consume_special(grid: &mut [Option<(i32, i32)>], hit: &SpecialHit) -> bool {
    for (idx, take) in &hit.takes {
        match grid[*idx] {
            Some((_, c)) if c >= *take => {}
            _ => return false,
        }
    }
    for (idx, take) in &hit.takes {
        match grid[*idx] {
            Some((id, c)) if c > *take => grid[*idx] = Some((id, c - take)),
            _ => grid[*idx] = None,
        }
    }
    true
}

fn match_transmute(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    if occ.len() != 2 {
        return None;
    }
    // 地图复制优先（输入为 clonable + 空图 1..8 张 -> 同图 1+n 张）。
    let (in_need, mat_item, mn, mx) = MAP_CLONE;
    let mut empties = 0;
    let mut filled = None;
    for (idx, id, c) in occ {
        if accepts(in_need, *id) && filled.is_none() {
            filled = Some((*idx, *id, *c));
        } else if *id == mat_item {
            empties += *c;
        } else {
            empties = -999;
        }
    }
    if let Some((fidx, fid, _)) = filled {
        if empties >= mn && empties <= mx {
            let takes: Vec<(usize, i32)> = occ.iter().map(|(i, _, c)| (*i, *c)).collect();
            let _ = fidx;
            return Some(SpecialHit {
                output: (fid, 1 + empties),
                takes,
                name: "map_cloning",
            });
        }
    }
    // 普通转化：输入×1 + 材料×1 -> 产物×count。
    for (t_in, t_mat, out, count, name) in TRANSMUTE {
        let mut take_in = None;
        let mut take_mat = None;
        for (idx, id, c) in occ {
            if take_in.is_none() && accepts(*t_in, *id) && *c >= 1 {
                take_in = Some((*idx, *id));
            } else if take_mat.is_none() && accepts(*t_mat, *id) && *c >= 1 {
                take_mat = Some((*idx, *id));
            } else {
                take_in = None;
                take_mat = None;
                break;
            }
        }
        match (take_in, take_mat) {
            (Some((ii, _)), Some((mi, _))) if ii != mi => {
                return Some(SpecialHit { output: (*out, *count), takes: vec![(ii, 1), (mi, 1)], name })
            }
            _ => {}
        }
    }
    None
}

fn match_dye(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    if occ.len() < 2 {
        return None;
    }
    for (tgt, out, name) in DYE_TARGETS {
        let mut take_tgt = None;
        let mut dye_takes = Vec::new();
        let mut ok = true;
        for (idx, id, c) in occ {
            if take_tgt.is_none() && *id == *tgt && *c >= 1 {
                take_tgt = Some(*idx);
            } else if accepts(DYE_TAG, *id) && *c >= 1 {
                dye_takes.push((*idx, 1));
            } else {
                ok = false;
                break;
            }
        }
        if ok {
            if let Some(ti) = take_tgt {
                if !dye_takes.is_empty() {
                    let mut takes = vec![(ti, 1)];
                    takes.extend(dye_takes);
                    return Some(SpecialHit { output: (*out, 1), takes, name });
                }
            }
        }
    }
    None
}

fn match_imbue(grid: &[Option<(i32, i32)>]) -> Option<SpecialHit> {
    // jar ImbueRecipe.matches（定形 3x3）：width=height=3、9 格全非空，
    // 中央 (1,1)=idx4 为 source（滞留瓶），其余 8 格为 material（箭）。
    if grid.len() != 9 {
        return None;
    }
    let (mat, src, out, count) = IMBUE;
    let mut takes = Vec::with_capacity(9);
    for (idx, slot) in grid.iter().enumerate() {
        let Some((id, c)) = slot else { return None };
        if *c < 1 {
            return None;
        }
        if idx == 4 {
            if *id != src {
                return None;
            }
        } else if *id != mat {
            return None;
        }
        takes.push((idx, 1));
    }
    Some(SpecialHit { output: (out, count), takes, name: "tipped_arrow" })
}

fn match_banner(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    if occ.len() != 2 {
        return None;
    }
    let (a, b) = (occ[0], occ[1]);
    if a.1 == b.1 && BANNER_COLORS.contains(&a.1) && a.2 >= 1 && b.2 >= 1 {
        return Some(SpecialHit {
            output: (a.1, 2),
            takes: vec![(a.0, 1), (b.0, 1)],
            name: "banner_duplicate",
        });
    }
    None
}

fn match_decorated(grid: &[Option<(i32, i32)>]) -> Option<SpecialHit> {
    // jar DecoratedPotRecipe.matches（定形 3x3 菱形）：width=height=3 且恰 4 料，
    // back=(1,0)=idx1、left=(0,1)=idx3、right=(2,1)=idx5、front=(1,2)=idx7。
    if grid.len() != 9 {
        return None;
    }
    const NEED_IDX: [usize; 4] = [1, 3, 5, 7];
    let mut takes = Vec::with_capacity(4);
    for (idx, slot) in grid.iter().enumerate() {
        match slot {
            Some((id, c)) => {
                if !NEED_IDX.contains(&idx) {
                    return None;
                }
                if *c < 1 || !DECORATED.iter().any(|need| accepts(*need, *id)) {
                    return None;
                }
                takes.push((idx, 1));
            }
            None => {
                if NEED_IDX.contains(&idx) {
                    return None;
                }
            }
        }
    }
    let decorated_pot = ITEM_DECORATED_POT;
    Some(SpecialHit {
        output: (decorated_pot, 1),
        takes,
        name: "decorated_pot",
    })
}

fn match_rocket(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    // jar FireworkRocketRecipe.matches（无序）：纸槽恰 1、火药槽 1..3（按槽计数，
    // 非件数），其余槽须为星；每槽扣 1（原版逐槽 shrink 口径）。
    let (fuel, shell, star_item, out, count) = ROCKET;
    let mut shells = 0;
    let mut powders = 0;
    for (_, id, _) in occ {
        if *id == shell {
            shells += 1;
        } else if *id == fuel {
            powders += 1;
        } else if *id != star_item {
            return None;
        }
    }
    if shells != 1 || powders < 1 || powders > 3 {
        return None;
    }
    let takes: Vec<(usize, i32)> = occ.iter().map(|(i, _, _)| (*i, 1)).collect();
    Some(SpecialHit { output: (out, count), takes, name: "firework_rocket" })
}

fn match_star(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    // jar FireworkStarRecipe.matches（无序，按槽计数）：火药槽恰 1、染料槽≥1、
    // 形状/径迹/闪烁槽各≤1；其余一律不命中。每槽扣 1。
    let mut fuels = 0;
    let mut dyes = 0;
    let mut shapes = 0;
    let mut trails = 0;
    let mut twinkles = 0;
    for (_, id, _) in occ {
        if *id == STAR_FUEL {
            fuels += 1;
        } else if accepts(STAR_DYE, *id) {
            dyes += 1;
        } else if STAR_SHAPES.iter().any(|need| accepts(*need, *id)) {
            shapes += 1;
        } else if *id == STAR_TRAIL {
            trails += 1;
        } else if *id == STAR_TWINKLE {
            twinkles += 1;
        } else {
            return None;
        }
    }
    if fuels != 1 || dyes < 1 || shapes > 1 || trails > 1 || twinkles > 1 {
        return None;
    }
    let takes: Vec<(usize, i32)> = occ.iter().map(|(i, _, _)| (*i, 1)).collect();
    Some(SpecialHit { output: (STAR_OUT, 1), takes, name: "firework_star" })
}

fn match_fade(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    if occ.len() != 2 {
        return None;
    }
    let (tgt, dye, out) = FADE;
    let mut take_t = None;
    let mut take_d = None;
    for (idx, id, c) in occ {
        if take_t.is_none() && *id == tgt && *c >= 1 {
            take_t = Some(*idx);
        } else if take_d.is_none() && accepts(dye, *id) && *c >= 1 {
            take_d = Some(*idx);
        } else {
            return None;
        }
    }
    match (take_t, take_d) {
        (Some(ti), Some(di)) if ti != di => {
            Some(SpecialHit { output: (out, 1), takes: vec![(ti, 1), (di, 1)], name: "firework_star_fade" })
        }
        _ => None,
    }
}

fn match_mapext(grid: &[Option<(i32, i32)>]) -> Option<SpecialHit> {
    // jar MapExtendingRecipe（定形 3x3）：pattern `###/#x#/`###，中央成图、
    // 其余 8 格纸，9 格全非空。原版产物=同图缩放+1（MAP_POST_PROCESSING.SCALE，
    // 无 NBT 跟踪，按原样返图，残留见 §5.61）。
    if grid.len() != 9 {
        return None;
    }
    let (map_need, paper) = MAPEXT;
    let mut center = None;
    let mut takes = Vec::with_capacity(9);
    for (idx, slot) in grid.iter().enumerate() {
        let Some((id, _)) = slot else { return None };
        if idx == 4 {
            if !accepts(map_need, *id) {
                return None;
            }
            center = Some(*id);
        } else if *id != paper {
            return None;
        }
        takes.push((idx, 1));
    }
    let fid = center?;
    Some(SpecialHit { output: (fid, 1), takes, name: "map_extending" })
}

fn match_repair(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    if occ.len() != 2 {
        return None;
    }
    let (a, b) = (occ[0], occ[1]);
    // jar RepairItemRecipe.canCombine（无序）：同物、每槽恰 1 件，且双方须带
    // MAX_DAMAGE + DAMAGE 组件。Slot 无 component 解码，组件项无法校验
    // （残留 §5.61，宁可放宽不错杀）；只收紧件数口径（原版 count==1）。
    // 耐久/附魔合并算法同样无 NBT 口径，合二为一（残留）。
    if a.1 == b.1 && a.2 == 1 && b.2 == 1 {
        // 排除 banner（走复制规则）与 transmute/dye 已命中形状：调用方顺序保证。
        return Some(SpecialHit {
            output: (a.1, 1),
            takes: vec![(a.0, 1), (b.0, 1)],
            name: "repair_item",
        });
    }
    None
}

fn match_shield(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    if occ.len() != 2 {
        return None;
    }
    let (tgt, banner_need, out) = SHIELD;
    let mut take_s = None;
    let mut take_b = None;
    for (idx, id, c) in occ {
        if take_s.is_none() && *id == tgt && *c >= 1 {
            take_s = Some(*idx);
        } else if take_b.is_none() && accepts(banner_need, *id) && *c >= 1 {
            take_b = Some(*idx);
        } else {
            return None;
        }
    }
    match (take_s, take_b) {
        (Some(si), Some(bi)) if si != bi => {
            Some(SpecialHit { output: (out, 1), takes: vec![(si, 1), (bi, 1)], name: "shield_decoration" })
        }
        _ => None,
    }
}

fn match_book(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    // jar BookCloningRecipe.matches（无序）：成书槽恰 1（须带 WRITTEN_BOOK_CONTENT
    // 且代数在允许范围，无 NBT 跟踪，残留）+ 空书槽≥1；其余不允许。
    // jar assemble：产物数=空书槽数（`createWithOriginalComponents(result, book,
    // 空书槽数-1)` 即 result.count + 槽数 - 1 = 槽数）；源书不消耗（原版抄写口径）。
    let (src, mat_need, out) = BOOK;
    let mut written = 0;
    let mut blanks = 0;
    for (_, id, _) in occ {
        if *id == src {
            written += 1;
        } else if accepts(mat_need, *id) {
            blanks += 1;
        } else {
            return None;
        }
    }
    if written != 1 || blanks < 1 {
        return None;
    }
    let takes: Vec<(usize, i32)> = occ
        .iter()
        .filter(|(_, id, _)| accepts(mat_need, *id))
        .map(|(i, _, _)| (*i, 1))
        .collect();
    Some(SpecialHit { output: (out, blanks), takes, name: "book_cloning" })
}

/// 特殊合成总入口（vanilla 未命中时的回落分支；定形类要求 3x3 切片，
/// 无序类 2x2/3x3 通用，见本文件 P73 口径说明）。
/// 顺序： imbue/decorated/rocket/star/fade/mapext/map_clone/transmute/dye/
/// banner/shield/book/repair（repair 最末，避免吞掉同物双件的其它规则）。
pub fn match_special(grid: &[Option<(i32, i32)>]) -> Option<SpecialHit> {
    let occ = occupied(grid);
    if occ.is_empty() {
        return None;
    }
    match_imbue(grid)
        .or_else(|| match_decorated(grid))
        .or_else(|| match_rocket(&occ))
        .or_else(|| match_star(&occ))
        .or_else(|| match_fade(&occ))
        .or_else(|| match_mapext(grid))
        .or_else(|| match_transmute(&occ))
        .or_else(|| match_dye(&occ))
        .or_else(|| match_banner(&occ))
        .or_else(|| match_shield(&occ))
        .or_else(|| match_book(&occ))
        .or_else(|| match_repair(&occ))
}

/// P73：特殊 SHIFT 补料谓词。锁定命中（`name` + 产物 `out_id`）后，空格按位接受：
/// 定形类按槽位角色接受（imbue 中央滞留瓶/环箭；decorated 仅菱形四槽；
/// mapext 中央成图/环纸）；无序类接受该类任意料（重匹配兜底结构校验）。
/// book 只补空书（源书不消耗，不补第二本成书）。
pub fn special_refill_accept(name: &str, out_id: i32, idx: usize, id: i32) -> bool {
    match name {
        "tipped_arrow" => {
            if idx == 4 {
                id == IMBUE.1
            } else {
                id == IMBUE.0
            }
        }
        "decorated_pot" => {
            matches!(idx, 1 | 3 | 5 | 7) && DECORATED.iter().any(|need| accepts(*need, id))
        }
        "map_extending" => {
            if idx == 4 {
                id == out_id
            } else {
                id == MAPEXT.1
            }
        }
        "map_cloning" => accepts(MAP_CLONE.0, id) || id == MAP_CLONE.1,
        "banner_duplicate" => id == out_id,
        "repair_item" => id == out_id,
        "firework_rocket" => {
            let (fuel, shell, star_item, _, _) = ROCKET;
            id == fuel || id == shell || id == star_item
        }
        "firework_star" => {
            id == STAR_FUEL
                || accepts(STAR_DYE, id)
                || STAR_SHAPES.iter().any(|need| accepts(*need, id))
                || id == STAR_TRAIL
                || id == STAR_TWINKLE
        }
        "firework_star_fade" => id == FADE.0 || accepts(FADE.1, id),
        "shield_decoration" => id == SHIELD.0 || accepts(SHIELD.1, id),
        "book_cloning" => accepts(BOOK.1, id),
        _ => {
            // transmute32/dye6：按配方名回查生成行。
            if let Some((t_in, t_mat, _, _, _)) = TRANSMUTE.iter().find(|r| r.4 == name) {
                accepts(*t_in, id) || accepts(*t_mat, id)
            } else if let Some((tgt, _, _)) = DYE_TARGETS.iter().find(|r| r.2 == name) {
                id == *tgt || accepts(DYE_TAG, id)
            } else {
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn id(name: &str) -> i32 {
        mc_registry::item_id(name).unwrap() as i32
    }
    fn grid4(cells: &[Option<(i32, i32)>]) -> Vec<Option<(i32, i32)>> {
        let mut g = vec![None; 4];
        for (i, c) in cells.iter().enumerate() {
            g[i] = *c;
        }
        g
    }
    fn grid9(cells: &[(usize, Option<(i32, i32)>)]) -> Vec<Option<(i32, i32)>> {
        let mut g = vec![None; 9];
        for (i, c) in cells {
            g[*i] = *c;
        }
        g
    }
    #[test]
    fn special_covers_jar_truth() {
        assert_eq!(TRANSMUTE.len(), 32, "P69 transmute（除 map_cloning）行数");
        assert_eq!(DYE_TARGETS.len(), 6, "P69 dye 目标数");
        assert_eq!(BANNER_COLORS.len(), 16, "P69 banner 颜色数");
        assert_eq!(MAP_CLONE.2, 1);
        assert_eq!(MAP_CLONE.3, 8);
        // bundle 染色：黑 bundle + 黑染料 -> 黑 bundle（无序，换位仍命中）。
        let g = grid4(&[Some((id("minecraft:black_dye"), 1)), Some((id("minecraft:black_bundle"), 1))]);
        let hit = match_special(&g).expect("black bundle transmute");
        assert_eq!(hit.output, (id("minecraft:black_bundle"), 1));
        // 皮革靴 + 红染料 -> 皮革靴。
        let g = grid4(&[Some((id("minecraft:leather_boots"), 1)), Some((id("minecraft:red_dye"), 1))]);
        let hit = match_special(&g).expect("leather dye");
        assert_eq!(hit.output, (id("minecraft:leather_boots"), 1));
        // 盾 + 白旗 -> 盾（无序，换位仍命中）。
        let g = grid4(&[Some((id("minecraft:white_banner"), 1)), Some((id("minecraft:shield"), 1))]);
        let hit = match_special(&g).expect("shield deco");
        assert_eq!(hit.output, (id("minecraft:shield"), 1));
        // 两把同剑（每把 1 件）-> 修一件。
        let g = grid4(&[Some((id("minecraft:iron_sword"), 1)), Some((id("minecraft:iron_sword"), 1))]);
        let hit = match_special(&g).expect("repair");
        assert_eq!(hit.output, (id("minecraft:iron_sword"), 1));
        // 同色双旗 -> 双旗（复制，无序）。
        let g = grid4(&[Some((id("minecraft:red_banner"), 1)), Some((id("minecraft:red_banner"), 1))]);
        let hit = match_special(&g).expect("banner dup");
        assert_eq!(hit.output, (id("minecraft:red_banner"), 2));
        // 火箭：纸 + 火药 -> 火箭×3（无序）。
        let g = grid4(&[Some((id("minecraft:gunpowder"), 1)), Some((id("minecraft:paper"), 1))]);
        let hit = match_special(&g).expect("rocket");
        assert_eq!(hit.output, (id("minecraft:firework_rocket"), 3));
        // vanilla 形状不受影响：单木板无特殊命中。
        let g = grid4(&[Some((id("minecraft:oak_planks"), 1))]);
        assert!(match_special(&g).is_none());
        // 空格无命中。
        let g: Vec<Option<(i32, i32)>> = vec![None; 9];
        assert!(match_special(&g).is_none());
    }
    #[test]
    fn special_imbue_is_shaped() {
        let arrow = id("minecraft:arrow");
        let pot = id("minecraft:lingering_potion");
        // 定形：中央滞留瓶 + 环箭 8 -> 毒箭 8。
        let mut cells = vec![];
        for i in 0..9 {
            cells.push((i, Some((if i == 4 { pot } else { arrow }, 1))));
        }
        let g = grid9(&cells);
        let hit = match_special(&g).expect("imbue shaped");
        assert_eq!(hit.output, (id("minecraft:tipped_arrow"), 8));
        assert_eq!(hit.takes.len(), 9);
        // 错序反例：滞留瓶放角落 -> 无命中。
        let mut cells = vec![];
        for i in 0..9 {
            cells.push((i, Some((if i == 0 { pot } else { arrow }, 1))));
        }
        assert!(match_special(&grid9(&cells)).is_none(), "potion must be center");
        // 2x2 背包格永远不命中（原版要工作台）。
        let g = grid4(&[
            Some((arrow, 4)),
            Some((arrow, 4)),
            Some((pot, 1)),
            None,
        ]);
        assert!(match_special(&g).is_none(), "imbue needs 3x3");
    }
    #[test]
    fn special_decorated_is_shaped_diamond() {
        let brick = id("minecraft:brick");
        // 定形菱形 back=1/left=3/right=5/front=7。
        let g = grid9(&[
            (1, Some((brick, 1))),
            (3, Some((brick, 1))),
            (5, Some((brick, 1))),
            (7, Some((brick, 1))),
        ]);
        let hit = match_special(&g).expect("decorated diamond");
        assert_eq!(hit.output, (id("minecraft:decorated_pot"), 1));
        // 错序反例：四角放料 -> 无命中。
        let g = grid9(&[
            (0, Some((brick, 1))),
            (2, Some((brick, 1))),
            (6, Some((brick, 1))),
            (8, Some((brick, 1))),
        ]);
        assert!(match_special(&g).is_none(), "sherds must be diamond");
        // 2x2 四料 -> 无命中。
        let g = grid4(&[
            Some((brick, 1)),
            Some((brick, 1)),
            Some((brick, 1)),
            Some((brick, 1)),
        ]);
        assert!(match_special(&g).is_none(), "decorated needs 3x3");
    }
    #[test]
    fn special_mapext_is_shaped_and_returns_same_map() {
        let filled = id("minecraft:filled_map");
        let paper = id("minecraft:paper");
        let mut cells = vec![];
        for i in 0..9 {
            cells.push((i, Some((if i == 4 { filled } else { paper }, 1))));
        }
        let g = grid9(&cells);
        let hit = match_special(&g).expect("map extending shaped");
        // 原样返图（缩放等级无 NBT 口径，残留）。
        assert_eq!(hit.output, (filled, 1));
        assert_eq!(hit.takes.len(), 9);
        // 错序反例：中央放纸 -> 无命中。
        let mut cells = vec![];
        for i in 0..9 {
            cells.push((i, Some((if i == 4 { paper } else { filled }, 1))));
        }
        assert!(match_special(&grid9(&cells)).is_none(), "map must be center");
        // 2x2 成图 + 纸 -> 无命中（原版要工作台）。
        let g = grid4(&[Some((filled, 1)), Some((paper, 1))]);
        assert!(match_special(&g).is_none(), "mapext needs 3x3");
    }
    #[test]
    fn special_rocket_counts_slots() {
        let paper = id("minecraft:paper");
        let powder = id("minecraft:gunpowder");
        let star = id("minecraft:firework_star");
        // 纸 + 2 火药槽 + 星 -> 命中。
        let g = grid4(&[Some((paper, 1)), Some((powder, 2)), Some((powder, 1))]);
        let hit = match_special(&g).expect("rocket 2 powder slots");
        assert_eq!(hit.output, (id("minecraft:firework_rocket"), 3));
        // 双纸槽 -> 无命中（jar 纸恰 1 槽）。
        let g = grid4(&[Some((paper, 1)), Some((paper, 1)), Some((powder, 1))]);
        assert!(match_special(&g).is_none(), "exactly one paper slot");
        // 4 火药槽 -> 无命中（jar 火药槽 ≤3）。
        let g = grid9(&[
            (0, Some((paper, 1))),
            (1, Some((powder, 1))),
            (2, Some((powder, 1))),
            (3, Some((powder, 1))),
            (4, Some((powder, 1))),
        ]);
        assert!(match_special(&g).is_none(), "at most 3 powder slots");
        // 星可选：纸 + 火药 + 星 -> 命中。
        let g = grid4(&[Some((paper, 1)), Some((powder, 1)), Some((star, 1))]);
        assert!(match_special(&g).is_some(), "star is optional extra");
    }
    #[test]
    fn special_star_counts_slots() {
        let fuel = id("minecraft:gunpowder");
        let dye = id("minecraft:red_dye");
        let feather = id("minecraft:feather");
        // 火药 + 染料 + 羽毛 -> 命中。
        let g = grid4(&[Some((fuel, 1)), Some((dye, 1)), Some((feather, 1))]);
        let hit = match_special(&g).expect("star");
        assert_eq!(hit.output, (id("minecraft:firework_star"), 1));
        // 形状走 tag（骷髅头 skulls tag）-> 命中。
        let skull = id("minecraft:skeleton_skull");
        let g = grid4(&[Some((fuel, 1)), Some((dye, 1)), Some((skull, 1))]);
        assert!(match_special(&g).is_some(), "skull shape via tag");
        // 双火药槽 -> 无命中。
        let g = grid4(&[Some((fuel, 1)), Some((fuel, 1)), Some((dye, 1))]);
        assert!(match_special(&g).is_none(), "exactly one fuel slot");
        // 无染料 -> 无命中。
        let g = grid4(&[Some((fuel, 1)), Some((feather, 1))]);
        assert!(match_special(&g).is_none(), "dye required");
        // 双形状 -> 无命中。
        let g = grid9(&[
            (0, Some((fuel, 1))),
            (1, Some((dye, 1))),
            (2, Some((feather, 1))),
            (3, Some((id("minecraft:fire_charge"), 1))),
        ]);
        assert!(match_special(&g).is_none(), "at most one shape");
    }
    #[test]
    fn special_fade_book_repair_transfer() {
        // 渐变：星 + 染料（无序）。
        let g = grid4(&[
            Some((id("minecraft:green_dye"), 1)),
            Some((id("minecraft:firework_star"), 1)),
        ]);
        let hit = match_special(&g).expect("fade");
        assert_eq!(hit.output, (id("minecraft:firework_star"), 1));
        // 双染料 -> 无命中。
        let g = grid4(&[
            Some((id("minecraft:green_dye"), 1)),
            Some((id("minecraft:red_dye"), 1)),
        ]);
        assert!(match_special(&g).is_none());
        // 书：1 成书 + 2 空书 -> 2 成书，只扣空书。
        let g = grid4(&[
            Some((id("minecraft:written_book"), 1)),
            Some((id("minecraft:writable_book"), 1)),
            Some((id("minecraft:writable_book"), 3)),
        ]);
        let hit = match_special(&g).expect("book cloning x2");
        assert_eq!(hit.output, (id("minecraft:written_book"), 2));
        assert_eq!(hit.takes.len(), 2);
        // 双成书 -> repair 命中（合二为一；原版书无耐久不命中，此处为 Slot 无组件
        // 口径下的文档化放宽，见文件头残留说明）。
        let g = grid4(&[
            Some((id("minecraft:written_book"), 1)),
            Some((id("minecraft:written_book"), 1)),
        ]);
        let hit = match_special(&g).expect("double written falls to repair");
        assert_eq!(hit.name, "repair_item");
        // 修理：2 件叠 + 1 件 -> 无命中（jar 每槽恰 1 件）。
        let g = grid4(&[
            Some((id("minecraft:iron_sword"), 2)),
            Some((id("minecraft:iron_sword"), 1)),
        ]);
        assert!(match_special(&g).is_none(), "repair needs count==1 each");
        // 地图复制：1 成图 + 3 空图（整叠）-> 4 成图。
        let g = grid4(&[
            Some((id("minecraft:filled_map"), 1)),
            Some((id("minecraft:map"), 3)),
        ]);
        let hit = match_special(&g).expect("map cloning");
        assert_eq!(hit.output, (id("minecraft:filled_map"), 4));
    }
}
'''


def main():
    check = "--check" in sys.argv
    item_ids = load_items()
    known_tags = {t: tuple(sorted(m for m in ms if m in item_ids)) for t, ms in load_tags().items()}
    known_tags = {t: ms for t, ms in known_tags.items() if ms}
    tables, skipped = collect(item_ids, known_tags)
    if tables is None:
        print(f"gen_special: 文件数与口径不符 {skipped}")
        sys.exit(1)
    text = render(tables, item_ids, known_tags)
    text = text + HAND
    if check:
        cur = OUT.read_text(encoding="utf-8") if OUT.is_file() else ""
        if cur != text:
            print("gen_special: 不一致")
            sys.exit(1)
        print("gen_special: 一致")
        return
    OUT.write_text(text, encoding="utf-8", newline="")
    print("special tables:",
          {t: len(v) for t, v in tables.items()})


if __name__ == "__main__":
    main()
