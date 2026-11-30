"""mc-live 实机测试 MCP（stdio，FastMCP）。

工具全部面向正在跑的 live mc-server.exe（127.0.0.1:25565/25566）：
- live_status：进程/端口/配方数/日志尾
- live_audit_clicks：抓 debug 日志里最近的 click 审计行
- live_drag_sequence：提取最近的拖拽三连包序列
- run_suite：跑 socket 回归套件（不碰 mc-server 二进制，避免文件锁）
- live_recipes：/api/recipes 计数抽查

跑法：python tools/mc-live-mcp/server.py（stdio 由 OpenCode 接管）
自测：python tools/mc-live-mcp/server.py --selftest
"""
from __future__ import annotations

import json
import re
import socket
import subprocess
import urllib.error
import urllib.request
from pathlib import Path

from mcp.server.fastmcp import FastMCP

REPO = Path(r"H:\code\rust\paper")
LOG = REPO / "logs" / "debug-p61.log"
LIVE_MC = ("127.0.0.1", 25565)
LIVE_HTTP = "http://127.0.0.1:25566"

mcp = FastMCP("mc-live")


def _read_log_text() -> str:
    if not LOG.exists():
        return ""
    raw = LOG.read_bytes()
    for enc in ("utf-8", "utf-16"):
        try:
            return raw.decode(enc)
        except Exception:
            continue
    return raw.decode("utf-8", errors="replace")


ANSI = re.compile(r"\x1b\[[0-9;]*m")


def _strip(s: str) -> str:
    return ANSI.sub("", s)


def _tcp_open(host: str, port: int, timeout: float = 2.0) -> bool:
    try:
        with socket.create_connection((host, port), timeout=timeout):
            return True
    except OSError:
        return False


def _proc_running(name: str = "mc-server.exe") -> bool:
    try:
        out = subprocess.run(
            ["tasklist", "/FI", f"IMAGENAME eq {name}", "/FO", "CSV"],
            capture_output=True, text=True, timeout=10,
        ).stdout
        return name.lower() in out.lower()
    except Exception:
        return False


@mcp.tool()
def live_status() -> str:
    """Live 服务状态：进程/端口/配方数/日志规模。"""
    mc_open = _tcp_open(*LIVE_MC)
    recipes = None
    recipes_err = ""
    try:
        with urllib.request.urlopen(f"{LIVE_HTTP}/api/recipes", timeout=5) as r:
            d = json.loads(r.read().decode("utf-8"))
            recipes = d.get("count")
    except Exception as e:  # noqa: BLE001
        recipes_err = f"{type(e).__name__}: {e}"
    log_bytes = LOG.stat().st_size if LOG.exists() else 0
    tail = ""
    if LOG.exists():
        lines = _read_log_text().splitlines()
        tail = _strip(lines[-1])[:200] if lines else ""
    return json.dumps({
        "mc_process": _proc_running(),
        "port_25565_open": mc_open,
        "recipes_count": recipes,
        "recipes_err": recipes_err,
        "log_bytes": log_bytes,
        "log_tail": tail,
    }, ensure_ascii=False)


@mcp.tool()
def live_audit_clicks(n: int = 40) -> str:
    """最近 n 行 click 审计（craft9/w0 before+after），顺带按 type 计数。"""
    n = max(1, min(int(n), 200))
    t = _read_log_text()
    out: list[str] = []
    types: dict[str, int] = {}
    for line in t.splitlines():
        s = _strip(line)
        if "click win=" in s or "before grid=" in s or "before cursor" in s:
            m = re.search(r"type=(\d+)", s)
            if m and "click win=" in s:
                k = m.group(1)
                types[k] = types.get(k, 0) + 1
            if len(out) < n * 2:
                out.append(s[:320])
    return json.dumps({"lines": out[-n:], "click_types": types}, ensure_ascii=False)


@mcp.tool()
def live_drag_sequence() -> str:
    """提取最近的拖拽三连（type=5）序列，判断键值是否为 phase+4*mode 真值。"""
    t = _read_log_text()
    seq: list[str] = []
    for line in t.splitlines():
        s = _strip(line)
        if "click win=" in s and "type=5" in s:
            m = re.search(r"slot=(-?\d+) button=(-?\d+) type=(\d+)", s)
            if m:
                seq.append(f"slot={m.group(1)} button={m.group(2)} type={m.group(3)}")
    tail = seq[-12:]
    ok = True
    # 真值：起拖 button%4==0，加槽 ==1，落子 ==2
    for i in range(0, len(tail) - 2, 3):
        try:
            b0 = int(tail[i].split("button=")[1].split()[0])
            b1 = int(tail[i + 1].split("button=")[1].split()[0])
            b2 = int(tail[i + 2].split("button=")[1].split()[0])
            if not (b0 % 4 == 0 and b1 % 4 == 1 and b2 % 4 == 2):
                ok = False
        except Exception:  # noqa: BLE001
            ok = False
    return json.dumps({"last12": tail, "phase_packing_ok": ok}, ensure_ascii=False)


SUITES = {
    "craft9": ["cargo", "test", "-p", "mc-network", "--lib", "login_route::craft9"],
    "workbench_drag": ["cargo", "test", "-p", "mc-network", "--test", "workbench_gui_e2e"],
    "click_consistency": ["cargo", "test", "-p", "mc-network", "--test", "click_consistency"],
    "recipes": ["cargo", "test", "-p", "mc-world", "--lib", "crafting"],
    "respawn": ["cargo", "test", "-p", "mc-network", "--test", "play_survival", "fall_death"],
}


@mcp.tool()
def run_suite(name: str = "workbench_drag") -> str:
    """跑回归套件（不构建 mc-server 二进制，live 服务可保持运行）。"""
    if name not in SUITES:
        return json.dumps({"ok": False, "error": f"unknown suite, choose from {sorted(SUITES)}"}, ensure_ascii=False)
    try:
        p = subprocess.run(
            SUITES[name], cwd=str(REPO), capture_output=True, text=True, timeout=600,
        )
        tail = (p.stdout + p.stderr)[-3000:]
        ok = ("FAILED" not in tail.upper() or "0 failed" in tail) and p.returncode in (0, 1)
        # cargo 在 Windows 下 exit code 不可靠，以 test result 行为准
        passed = "0 failed" in tail
        return json.dumps({"ok": passed, "suite": name, "tail": tail[-2000:]}, ensure_ascii=False)
    except Exception as e:  # noqa: BLE001
        return json.dumps({"ok": False, "error": f"{type(e).__name__}: {e}"}, ensure_ascii=False)


@mcp.tool()
def live_recipes() -> str:
    """抽查 /api/recipes：总数 + 前 3 个配方名。"""
    with urllib.request.urlopen(f"{LIVE_HTTP}/api/recipes", timeout=5) as r:
        d = json.loads(r.read().decode("utf-8"))
    recs = d.get("recipes", [])[:3]
    names = [x.get("name") for x in recs]
    return json.dumps({"ok": d.get("ok"), "count": d.get("count"), "sample": names}, ensure_ascii=False)


BOT = REPO / "target" / "debug" / "live_bot.exe"

SCENARIOS = ("smoke", "drag", "fall", "stone", "furnace", "smithing", "brewing", "special",
             "session_persist", "campfire", "campfire_race")


def _online_has_user(name: str) -> bool:
    """P76：online 轮询精确匹配用户名（原子 JSON 解析，替代子串匹配）。

    子串匹配会把 McpSelfRace 误判进 McpSelfRaceB 等前后缀名；
    解析失败/连接失败一律返回 False，由调用方继续轮询。
    """
    try:
        with urllib.request.urlopen(f"{LIVE_HTTP}/api/online", timeout=3) as r:
            d = json.loads(r.read().decode("utf-8"))
        for e in d.get("online", []):
            if isinstance(e, dict) and e.get("username") == name:
                return True
        return False
    except Exception:  # noqa: BLE001
        return False


def _post_give(body: bytes, timeout: float = 10.0, retries: int = 15, interval: float = 2.0) -> str:
    """P76：单组 give 带重试投递。

    hub 注册间隙 `find_conn_by_name` 400 offline（P74 排查实录③/⑤）会重试；
    连接类错误同样重试。未知物品等非 offline 400 直接返回不重试。
    成功返回响应体前 150 字符；耗尽返回最后一次失败描述（bot 靠 wait 循环+restore 继续）。
    """
    import time as _t2

    last = "give failed: retries exhausted"
    for _ in range(retries):
        try:
            req = urllib.request.Request(
                f"{LIVE_HTTP}/api/give", data=body,
                headers={"Content-Type": "application/json"}, method="POST")
            with urllib.request.urlopen(req, timeout=timeout) as r:
                return r.read().decode("utf-8")[:150]
        except urllib.error.HTTPError as e:
            try:
                body_txt = e.read().decode("utf-8", errors="replace")
            except Exception:  # noqa: BLE001
                body_txt = ""
            last = f"give failed: HTTPError {e.code}: {body_txt[:120]}"
            if e.code == 400 and "offline" not in body_txt.lower():
                return last
        except Exception as e:  # noqa: BLE001
            last = f"give failed: {type(e).__name__}: {e}"
        _t2.sleep(interval)
    return last


@mcp.tool()
def live_play(scenario: str = "smoke", name: str = "McpBot", give: str = "") -> str:
    """真进服实玩：跑 live_bot 场景（smoke=放/扣/挖，drag=拖拽均分，fall=摔死重生，stone=切石机全链，furnace=炉子烧炼，smithing=锻造三槽，brewing=酿造两轮，session_persist=两窗断线保留，campfire=营火断线保留，campfire_race=双人同火竞取）。

    give: 可选投喂，格式 "item,count"，多组用 ";" 分隔（stone 默认自动投喂切石机+石头）；
    drag/stone 场景自动先经 /api/give 发给 bot
    （bot 进服慢 ~20s，投喂自带等待；give 失败也继续跑，bot 会报缺料）。
    返回 bot 全程输出（PASS/FAIL 行）即结论。
    """
    return _live_play_impl(scenario, name, give)


def _live_play_impl(scenario: str = "smoke", name: str = "McpBot", give: str = "") -> str:
    if scenario not in SCENARIOS:
        return json.dumps({"ok": False, "error": f"unknown scenario, choose from {SCENARIOS}"}, ensure_ascii=False)
    if not BOT.exists():
        return json.dumps({"ok": False, "error": "live_bot.exe missing, build it first"}, ensure_ascii=False)
    if scenario == "drag" and not give:
        give = "minecraft:oak_planks,8"
    if scenario == "stone" and not give:
        give = "minecraft:stonecutter,1;minecraft:stone,4"
    if scenario == "furnace" and not give:
        give = "minecraft:furnace,1;minecraft:coal,2;minecraft:raw_iron,4"
    if scenario == "smithing" and not give:
        give = "minecraft:smithing_table,1;minecraft:netherite_upgrade_smithing_template,1;minecraft:diamond_axe,1;minecraft:netherite_ingot,1"
    if scenario == "brewing" and not give:
        give = "minecraft:brewing_stand,1;minecraft:blaze_powder,2;minecraft:nether_wart,4;minecraft:potion,3"
    if scenario == "special" and not give:
        give = "minecraft:iron_sword,2"
    if scenario == "session_persist" and not give:
        give = "minecraft:stonecutter,1;minecraft:stone,4;minecraft:furnace,1;minecraft:coal,2;minecraft:raw_iron,4"
    if scenario == "campfire" and not give:
        give = "minecraft:campfire,1;minecraft:beef,2"
    if scenario == "campfire_race" and not give:
        give = "minecraft:campfire,1;minecraft:beef,1"
    gave = None
    try:
        import time as _t
        proc = subprocess.Popen(
            [str(BOT), scenario, "--name", name], cwd=str(REPO),
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            text=True,
        )
        try:
            if give:
                gave_parts = []
                # bot 进服要 ~20s（等血条包），等它上线再投喂（精确用户名匹配）。
                for _ in range(60):
                    if _online_has_user(name):
                        break
                    _t.sleep(2)
                # P76：逐组投喂带 hub 注册间隙 400 offline 重试；
                # 失败也继续跑，bot 靠 wait 循环 + restore 继续（P74 排查实录③⑤）。
                for spec in give.split(";"):
                    body = json.dumps({
                        "username": name,
                        "item": spec.partition(",")[0].strip() or "minecraft:oak_planks",
                        "count": int(spec.partition(",")[2] or 8),
                    }).encode()
                    gave_parts.append(_post_give(body))
                gave = ";".join(gave_parts)[:300]
            out, _ = proc.communicate(timeout=240)
        except subprocess.TimeoutExpired:
            proc.kill()
            out, _ = proc.communicate()
            out += "\n[TIMEOUT bot killed after 240s]"
        out = out[-4000:]
        return json.dumps({
            "ok": "PASS" in out,
            "scenario": scenario, "gave": gave,
            "tail": out[-2000:],
        }, ensure_ascii=False)
    except Exception as e:  # noqa: BLE001
        return json.dumps({"ok": False, "error": f"{type(e).__name__}: {e}", "gave": gave}, ensure_ascii=False)


def _selftest() -> None:
    print(live_status())
    print(live_drag_sequence()[:500])
    print(live_recipes()[:300])


def _selftest_play(scenario: str, give: str = "") -> None:
    # campfire 与 campfire_race 前缀相同，bot 名必须区分，否则前者残留会污染后者背包断言。
    suffix = {"campfire_race": "Race"}.get(scenario, scenario[:4].title())
    print(_live_play_impl(scenario, f"McpSelf{suffix}", give))


if __name__ == "__main__":
    import sys
    if "--selftest-play" in sys.argv:
        i = sys.argv.index("--selftest-play")
        scenario = sys.argv[i + 1]
        give = sys.argv[sys.argv.index("--give") + 1] if "--give" in sys.argv else ""
        _selftest_play(scenario, give)
    elif "--selftest" in sys.argv:
        _selftest()
    else:
        mcp.run()
