# mc-live 实机测试 MCP

本地 stdio MCP，给 OpenCode 用的 live 测试工具。全部只读或跑测试套件，
不改世界存档；`run_suite` 只构建 `mc-network`/`mc-world` 测试目标，
不会重链 `target/debug/mc-server.exe`（live 服务可保持运行）。

## 依赖

- Python 3.10+，`pip install "mcp<2"`（本服务用 FastMCP v1 API）

## 注册（项目级）

项目根已有 `opencode.jsonc`：

```jsonc
{
  "mcp": {
    "servers": {
      "mc-live": {
        "type": "local",
        "command": ["python", "tools/mc-live-mcp/server.py"],
        "cwd": "."
      }
    }
  }
}
```

保存后 OpenCode 自动连接，无需重启（可 `/mcps` 确认 `mc-live connected`）。

## 工具

| 工具 | 干嘛 |
|---|---|
| `live_status` | 进程/25565端口/配方数/日志尾 |
| `live_audit_clicks(n)` | 最近 click 审计行 + type 计数 |
| `live_drag_sequence` | 最近拖拽三连 + phase+4*mode 校验 |
| `run_suite(name)` | 回归套件：`craft9`/`workbench_drag`/`click_consistency`/`recipes` |
| `live_recipes` | `/api/recipes` 总数抽查（期望 1185） |
| `live_play(scenario, name, give)` | 真进服实玩：起 `live_bot` 跑完一幕，返回 PASS/FAIL 全程输出（smoke/drag/fall/stone/furnace/smithing/brewing/special） |

## 实玩流程 live_play（新功能必跑）

改完玩法（放置/挖掘/点击/拖拽/死亡重生/背包同步）后，别只跑 socket
单测——起真服，用 bot 实玩一遍：

```sh
# 单幕直调（MCP 传输出问题时用这个，不经过 MCP 传输层）
python tools/mc-live-mcp/server.py --selftest-play smoke   # 放/扣1/挖
python tools/mc-live-mcp/server.py --selftest-play drag    # 自动投喂8木板，4/4均分
python tools/mc-live-mcp/server.py --selftest-play fall    # 摔死→重生→满血→能动
python tools/mc-live-mcp/server.py --selftest-play stone   # 放切石机→开窗→放料→选配方→取货扣1
python tools/mc-live-mcp/server.py --selftest-play furnace # 放炉→开窗→铁矿+煤→等烧好→取货扣1+经验涨
python tools/mc-live-mcp/server.py --selftest-play smithing # 放锻造台→开窗8→三槽进料→取下界斧各扣1
python tools/mc-live-mcp/server.py --selftest-play brewing # 放台→开窗7→3瓶各1/疣/粉→中断料暂停→两轮试剂各-1+组分可见
python tools/mc-live-mcp/server.py --selftest-play special # 2铁剑分放格1/格2→修1把→格空
# 特殊类追加例（自定义给料，默认2铁剑口径不变）：盾+白旗→盾徽
python tools/mc-live-mcp/server.py --selftest-play special --give "minecraft:iron_sword,2;minecraft:shield,1;minecraft:white_banner,1"
```

| scenario | 断言 | 正常耗时 |
|---|---|---|
| `smoke` | 脚下放石头 BlockUpdate + 槽36 64→63 + 挖回空气 | ~40s |
| `drag` | 8 木板 4/4 进包槽、光标清空（自动经 `/api/give` 投喂） | ~60s |
| `fall` | 35格摔死 Health 0 → Respawn+区块+满血 → 能移动 | ~60s |
| `stone` | 放切石机→右键开窗2(menu24)→石头进料→选第2配方结果切换→取货输入-1 | ~90s |
| `furnace` | 放炉→右键开窗3(menu14)→铁矿进0煤进1→烧好取货输入-1→经验两连涨 | ~120s |
| `smithing` | 放锻造台→右键开窗8(menu21)→模板/斧/锭进0/1/2→取下界斧三槽各-1 | ~90s |
| `brewing` | 放台→右键开窗7(menu11)→3瓶各1(上限1)疣进3粉进4→中断料暂停不归零→两轮400tick试剂各-1→瓶组分water/awkward/strength包层面可见 | ~150s |
| `special` | 2 铁剑右键分放格1/格2→结果槽修1把→取走格空（自定义给料可加测盾+白旗→盾徽，默认给料不变） | ~60s |

实现：`crates/mc-network/src/bin/live_bot.rs`（真握手/登录/进服，
心跳自动回；所有等待按**时限**不按包数，超时直接 FAIL）。
MCP 侧 `live_play` 用 Popen 起 bot → 轮询 `/api/online` 等上线 →
`POST /api/give` 投喂 → `communicate(timeout=240)` 收输出。

已知实机特性（不是 bug，别修）：
- join 后 `SetHealth` 要 ~10–20s 才来（survival ticker 周期）——读包超时 30s。
- 放方块顶着已有方块会被**回滚重发**（无背包扣除）——smoke 先清脚再放。
- 拖拽目标含槽 0（合成结果槽）整单 no-op——只选 9..=45 背包槽。
- 旧 bot 残留（脚下石头/地上掉落）不影响新跑，smoke 自带清脚。
- `cargo build -p mc-network --bin live_bot` 不重链 `mc-server.exe`，
  live 服务可保持运行；跑 `cargo test --workspace` 前必须先停服。

## 自测（不经过 MCP 传输，直接调函数）

```sh
python tools/mc-live-mcp/server.py --selftest
```

期望：status 里 `port_25565_open=true, recipes_count=1185`。
