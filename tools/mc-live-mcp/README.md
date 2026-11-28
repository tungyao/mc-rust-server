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

## 自测（不经过 MCP 传输，直接调函数）

```sh
python tools/mc-live-mcp/server.py --selftest
```

期望：status 里 `port_25565_open=true, recipes_count=1185`。
