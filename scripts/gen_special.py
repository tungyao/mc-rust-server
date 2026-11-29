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
/// P69 手写区（非生成）：特殊匹配器 + 消耗口径。
///
/// 全部多重集匹配（位置无关 MVP）：`grid` 为任意行序网格（2x2/3x3 通用，
/// 调用方传切片，`None` 为空格）。命中返回产物 + 逐格扣数；无命中返回 None
/// （调用方回落 vanilla，绝不吞料）。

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

fn match_imbue(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    let (mat, src, out, count) = IMBUE;
    let mut arrows = 0;
    let mut pot = None;
    for (idx, id, c) in occ {
        if *id == mat {
            arrows += *c;
        } else if pot.is_none() && *id == src && *c >= 1 {
            pot = Some(*idx);
        } else {
            return None;
        }
    }
    let pi = pot?;
    if arrows < 8 {
        return None;
    }
    // 箭扣 8（按格序），瓶扣 1。
    let mut left = 8;
    let mut takes = vec![(pi, 1)];
    for (idx, id, c) in occ {
        if *id != mat || left <= 0 {
            continue;
        }
        let take = (*c).min(left);
        takes.push((*idx, take));
        left -= take;
    }
    if left > 0 {
        return None;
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

fn match_decorated(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    if occ.len() != 4 {
        return None;
    }
    for (idx, id, c) in occ {
        let _ = idx;
        if *c < 1 || !DECORATED.iter().any(|need| accepts(*need, *id)) {
            return None;
        }
    }
    let decorated_pot = ITEM_DECORATED_POT;
    Some(SpecialHit {
        output: (decorated_pot, 1),
        takes: occ.iter().map(|(i, _, _)| (*i, 1)).collect(),
        name: "decorated_pot",
    })
}

fn match_rocket(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    let (fuel, shell, star_item, out, count) = ROCKET;
    let mut papers = 0;
    let mut powders = 0;
    let mut stars = 0;
    for (_, id, c) in occ {
        if *id == shell {
            papers += *c;
        } else if *id == fuel {
            powders += *c;
        } else if *id == star_item {
            stars += *c;
        } else {
            return None;
        }
    }
    if papers < 1 || powders < 1 || powders > 3 {
        return None;
    }
    let _ = stars;
    let takes: Vec<(usize, i32)> = occ.iter().map(|(i, _, _)| (*i, 1)).collect();
    Some(SpecialHit { output: (out, count), takes, name: "firework_rocket" })
}

fn match_star(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    let mut powders = 0;
    let mut dyes = 0;
    let mut ok = true;
    for (_, id, c) in occ {
        if *id == STAR_FUEL {
            powders += *c;
        } else if accepts(STAR_DYE, *id) {
            dyes += *c;
        } else if STAR_SHAPES.contains(id) || *id == STAR_TRAIL || *id == STAR_TWINKLE {
            if *c < 1 {
                ok = false;
            }
        } else {
            ok = false;
        }
    }
    if !ok || powders != 1 || dyes < 1 {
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

fn match_mapext(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    if occ.len() != 2 {
        return None;
    }
    let (map_need, paper) = MAPEXT;
    let map_item = ITEM_MAP;
    let mut take_m = None;
    let mut take_p = None;
    for (idx, id, c) in occ {
        if take_m.is_none() && accepts(map_need, *id) && *c >= 1 {
            take_m = Some(*idx);
        } else if take_p.is_none() && *id == paper && *c >= 1 {
            take_p = Some(*idx);
        } else {
            return None;
        }
    }
    match (take_m, take_p) {
        (Some(mi), Some(pi)) if mi != pi => {
            Some(SpecialHit { output: (map_item, 1), takes: vec![(mi, 1), (pi, 1)], name: "map_extending" })
        }
        _ => None,
    }
}

fn match_repair(occ: &[(usize, i32, i32)]) -> Option<SpecialHit> {
    if occ.len() != 2 {
        return None;
    }
    let (a, b) = (occ[0], occ[1]);
    // 两件同物（各 ≥1）：MVP 无耐久附魔口径，合二为一（见 HANDOFF §5.58）。
    if a.1 == b.1 && a.2 >= 1 && b.2 >= 1 {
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
    if occ.len() != 2 {
        return None;
    }
    let (src, mat_need, out) = BOOK;
    let mut take_w = None;
    let mut take_s = None;
    for (idx, id, c) in occ {
        if take_w.is_none() && accepts(mat_need, *id) && *c >= 1 {
            take_w = Some(*idx);
        } else if take_s.is_none() && *id == src && *c >= 1 {
            take_s = Some(*idx);
        } else {
            return None;
        }
    }
    // 源书不消耗（原版抄写口径），只扣空书。
    match (take_w, take_s) {
        (Some(wi), Some(_)) => {
            Some(SpecialHit { output: (out, 1), takes: vec![(wi, 1)], name: "book_cloning" })
        }
        _ => None,
    }
}

/// 特殊合成总入口（vanilla 未命中时的回落分支；2x2/3x3 通用多重集口径）。
/// 顺序： imbue/decorated/rocket/star/fade/mapext/map_clone/transmute/dye/
/// banner/shield/book/repair（repair 最末，避免吞掉同物双件的其它规则）。
pub fn match_special(grid: &[Option<(i32, i32)>]) -> Option<SpecialHit> {
    let occ = occupied(grid);
    if occ.is_empty() {
        return None;
    }
    match_imbue(&occ)
        .or_else(|| match_decorated(&occ))
        .or_else(|| match_rocket(&occ))
        .or_else(|| match_star(&occ))
        .or_else(|| match_fade(&occ))
        .or_else(|| match_mapext(&occ))
        .or_else(|| match_transmute(&occ))
        .or_else(|| match_dye(&occ))
        .or_else(|| match_banner(&occ))
        .or_else(|| match_shield(&occ))
        .or_else(|| match_book(&occ))
        .or_else(|| match_repair(&occ))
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
    #[test]
    fn special_covers_jar_truth() {
        assert_eq!(TRANSMUTE.len(), 32, "P69 transmute（除 map_cloning）行数");
        assert_eq!(DYE_TARGETS.len(), 6, "P69 dye 目标数");
        assert_eq!(BANNER_COLORS.len(), 16, "P69 banner 颜色数");
        assert_eq!(MAP_CLONE.2, 1);
        assert_eq!(MAP_CLONE.3, 8);
        // bundle 染色：黑 bundle + 黑染料 -> 黑 bundle。
        let g = grid4(&[Some((id("minecraft:black_bundle"), 1)), Some((id("minecraft:black_dye"), 1))]);
        let hit = match_special(&g).expect("black bundle transmute");
        assert_eq!(hit.output, (id("minecraft:black_bundle"), 1));
        // 皮革靴 + 红染料 -> 皮革靴。
        let g = grid4(&[Some((id("minecraft:leather_boots"), 1)), Some((id("minecraft:red_dye"), 1))]);
        let hit = match_special(&g).expect("leather dye");
        assert_eq!(hit.output, (id("minecraft:leather_boots"), 1));
        // 箭 8 + 滞留瓶 -> 毒箭 8。
        let g = vec![
            Some((id("minecraft:arrow"), 4)),
            Some((id("minecraft:arrow"), 4)),
            Some((id("minecraft:lingering_potion"), 1)),
            None, None, None, None, None, None,
        ];
        let hit = match_special(&g).expect("imbue");
        assert_eq!(hit.output, (id("minecraft:tipped_arrow"), 8));
        // 盾 + 白旗 -> 盾。
        let g = grid4(&[Some((id("minecraft:shield"), 1)), Some((id("minecraft:white_banner"), 1))]);
        let hit = match_special(&g).expect("shield deco");
        assert_eq!(hit.output, (id("minecraft:shield"), 1));
        // 两把同剑 -> 修一件。
        let g = grid4(&[Some((id("minecraft:iron_sword"), 1)), Some((id("minecraft:iron_sword"), 1))]);
        let hit = match_special(&g).expect("repair");
        assert_eq!(hit.output, (id("minecraft:iron_sword"), 1));
        // 同色双旗 -> 双旗（复制）。
        let g = grid4(&[Some((id("minecraft:red_banner"), 1)), Some((id("minecraft:red_banner"), 1))]);
        let hit = match_special(&g).expect("banner dup");
        assert_eq!(hit.output, (id("minecraft:red_banner"), 2));
        // 火箭：纸 + 火药 -> 火箭×3。
        let g = grid4(&[Some((id("minecraft:paper"), 1)), Some((id("minecraft:gunpowder"), 1))]);
        let hit = match_special(&g).expect("rocket");
        assert_eq!(hit.output, (id("minecraft:firework_rocket"), 3));
        // 地图扩展：成图 + 纸 -> 图。
        let g = grid4(&[Some((id("minecraft:filled_map"), 1)), Some((id("minecraft:paper"), 1))]);
        let hit = match_special(&g).expect("map extend");
        assert_eq!(hit.output, (id("minecraft:map"), 1));
        // vanilla 形状不受影响：单木板无特殊命中。
        let g = grid4(&[Some((id("minecraft:oak_planks"), 1))]);
        assert!(match_special(&g).is_none());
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
