# 交接文档：Rust 自研 MC 服务器（只兼容 Java 26.3 / protocol 777 / data 5023）

> 更新日期：2026-12-10；分支 `main` @ `2ef5a9a`（P93 配方书真格式；`cargo test --workspace --exclude mc-server` **709 passed / 0 failed** + `cargo test -p mc-server` **101 passed / 0 failed**；6 个 `gen --check` 全一致；并行跑偶发 p27 timing flake，单跑即过）。
> **P57–P75 已合入**：P57 写死（工作台常开/玩法全开/后台控制面删除，`open_screen` 无名 tag 真值修）、P58 子集语义、
> P59 1185 全量配方、P60 形状+拖拽三段式、P61 点击一致性、P62 重生闭环+P62.1 区块重发、P63 木板、P64 通用方块物品、
> P65 jar 直提、P66 真进服 bot、P67 切石机 351、P68 炉子全家、P69 锻造/酿造/特殊、P70 会话保留+营火共享、
> P71 A批收尾、P73 C批特殊原版化、P74 B返工（potion_contents 组分 53+真载荷+真 holder）、P75 燃料 wiki 全量。
> **交接快照见 §1.1（当前能力 / 开关 / 真机优先级 / 未完成项），真机清单见 `docs/real-machine-checklist.md`。**
> `tasks/` + `tasks/events.jsonl` 是任务真相源（见 `tasks/README.md`），本文件保留能力/验证记录。
> `p30–p93` 全部 done，**仅 `p32-broadcast-chat` 保持 blocked**（残留的 PlayerChat 签名链；SystemChat 路径已由 P78 解掉；
> `p68-furnace-family` 空占位已关闭，被 `p68-furnace` 替代）。P76–P93（harness 稳定、背包组分、聊天/天气/批量方块/玩家列表/飞行/配方书/挖掘动画/Tab/记分板/命令声明/音效粒子/装备同步、broadcast 与 drop_state 拆分、配方书空书两轮修复 + 砍树 620ms 卡顿根治 + P93 真格式全量 1185）均已合入，见 §5.64–§5.85。
> P19–P28（Q 扔/拆目录/广播/种植/面板/种树/种田/Q 视角飞+三补丁）均已合入；P28 之后除 P18 早期真机外的新增玩法，
> 已由 P66 真进服 bot + P67–P75 live 回归逐批实测（stone/furnace/smithing/brewing/special/session_persist/campfire 全 PASS live），
> 不再是“未做真机复验”，见 §5 各条。
> 新世界存储（`p36/p38/p39`，redb，明确不做 Anvil 兼容，**默认 `world_storage = "redb"`**，见 §5.27）；
> 生存+配方（`p40` 合成+生存基础、`p41` 283 配方→P59 1185 全量，见 §5.28/§5.43）；
> `p43` 玩家互见（见 §5.30）；地图三阶段 `p44–p46`（v1 冻结/v2 多 biome·洞穴·流动水·游泳·遗迹，见 §5.29）；
> `p47` 工具/工作台/模式/挖掘动画 + 后台联动（见 §5.31）；
> `p50` 调研 + `p51` UUID 稳定化 + `p52` socket 全量切 ECS（`socket_mode` 默认 ecs，见 §5.34/§5.35），**真机对比待用户执行**；
> 批次 1（P53/P54 八项，见 §5.36/§5.37）全部完成；
> P55/P56 工作台 3×3 真 GUI + 完整 2×2/3×3 合成（官方 26.3 jar 校准，P57 起写死常开，见 §5.38–§5.40）；
> 后台面板 Vue 3 + Naive UI 完全离线化（`p34/p35`，见 §5.25）。

## 1. 一句话现状

**当前 main = 生存可玩基线（详见 §5.16–23、§5.40–§5.63）：2×2 背包 + 3×3 工作台 jar 真值合成（1185 配方，形状/子集/SHIFT 补料全对齐），
切石机 351、炉子全家（smelting73/blasting25/smoking9/campfire9，燃料 wiki JE 全量）、锻造 transform12/trim18、
酿造 279（potion_contents 组分 53 + 真 holder + 暂停续跑）、特殊全类（定形收紧+转移语义+SHIFT 补料），
会话断线保留（stone/furnace/smith/brew）+ 营火全服共享，Q 扔/多人广播/种植/种田/管理面板/经验球/作物/存储/玩家互见均在。**
以下为 P18 基线（仍有效）：挖方块按掉落表生成物品实体（AddEntity+SetEntityData，Spawn 带真实初速），
重力下落停在支撑面（客户端预测 + 全服唯一 50ms tick；已移除每连接每 tick 的 TeleportEntitySync 覆盖），
靠近 <1.5 格（挖掘掉落 delay 10 ticks / 手扔 40 ticks 后）拾取（TakeItem 动画+Remove+入库+全量背包同步）；
C2S SetHeldItem 切手持，放置按手持映射扣 1（单槽同步，P63/P64 后木板/同名方块通用可放），
空手/不可放置物品只 Ack、不落子（P18.3，已无石头回退）。背包存档 `world/state-<seed>.redb`（P38 redb 默认；
P18 旧 `.dat`、P51 起稳定 UUID 主键 + 用户名镜像 + `.bak` 迁移，见 §5.35），断线/拾取/放置即刷；
重启重进物品与背包都在。原版 26.3 真机进服正常（Join 441 块缓存命中 Rendertime 无 DecoderException，
站稳 y=73 on_ground；P66 bot + P67–P75 live 回归逐批实测，见 §5 各条）。

P16.1 的能力保持：ECS 只做登录/视距诊断（`last_view_radius`/`last_view_chunks`），
Join 附近无 tick lag（每次登录 1 条 `ready to join`）。真机默认 seed：
无压缩 441 块缓存命中 **38ms**（首启约 442ms 量级，见 P16.1）、
`compression_threshold=256` 下 441 块 **1464ms**，均 0 条 `tick lag`。
客户端无 `Timed out while waiting for the client to load chunks`、无 `DecoderException`，
`on_ground=true`；断线同一 tick `online=0`。

P16 的能力保持：世界有水（water=89，海平面 63）、沙岸、oak 树、地下洞穴/煤铁、每 chunk 单一 biome（ocean/beach/forest/plains）；出生点半径 16 内平滑抬升到干燥草地（≥66），默认 seed 出生 y=73 不变；初始 441 块用 `ChunkCache::bodies` rayon 并行生成+编码，缓存命中重连 72ms。

P13 的能力保持：`compression_threshold` 配置化（默认 -1，256 已真机）、C2S 移动经 `PlayEvent` 进 ECS、跨区块动态补/卸区块、0x26 packed ChunkPos 修正。

上一阶段（P11/P12）的 Configuration 卡点也已解决：根因不是 dimension NBT，而是 `minecraft:block` 标签缺少 `minecraft:infiniburn_overworld`。现在 Configuration 直接回放原版 26.3 抓包的全量注册表与 Update Tags，保证条目 ID 与标签自洽。

### 1.1 交接快照（2026-11-30，给下一轮 Windows 真机/开发）

**仓库状态**：`main`（P94–P132 共 39 个缺口任务全合，P128–P132 本轮合入；push 同步状态见 §8）；
`cargo test --workspace --exclude mc-server` **1137 passed**（--no-fail-fast）+ `cargo test -p mc-server` **159 passed**（39 个任务全合后重跑；并行跑偶发 p27 flake，单跑即过）；
`cargo check --workspace --tests`、`scripts/check_budget.sh`（软 WARN：mod.rs/live_bot/crafting 基线 + redstone.rs/mob.rs/session_persist.rs 新增超线 + admin.rs/play_entity.rs 此前已超；恒 pass；7 个 `gen --check` 全一致）、
`node admin-ui/scripts/check-offline.mjs` 全绿；6 个 `gen --check` + checker 1185/0/0/0 全一致。
任务真相源 `tasks/*.json` + `events.jsonl`：`p30–p75` 全部 done，**仅 `p32-broadcast-chat` 保持 blocked**
（等真实 777 聊天包抓包，用户明确要求暂缓；`p68-furnace-family` 空占位已关闭，被 `p68-furnace` 替代）。

**本轮新增能力（P57–P75，按合入顺序）**：P57 写死（工作台常开/玩法全开/后台控制面删除）；
P58 子集语义（多的留下）；P59 1185 全量配方（tag 原生，283 旧表已替换）；P60 形状+拖拽三段式+shape-aware 补料；
P61 点击一致性（窗口外掉落/副手/盔甲/合成格交换/Q 扔）；P62 重生闭环+P62.1 区块重发；P63 木板；P64 通用方块物品（1129 对）；
P65 jar 直提（2042 配方+236 tag 真路径）；P66 真进服 bot（smoke/drag/fall）+ live_play MCP；
P67 切石机 351（窗口 2）；P68 炉子全家（73/25/9/9，窗口 3/4/5，tick+0x13+xp）；
P69 锻造 transform12/trim18 + 酿造 279 + 特殊全类（窗口 8/7）；P70 会话保留+营火共享（3 live 场景）；
P71 A批（燃料首批+瘦身+窗号定性）；P73 C批（特殊定形收紧+转移语义+SHIFT 补料）；P74 B返工（组分 53+真 holder+暂停续跑）；
P75 燃料 wiki JE 全量（1200/300/200/150/100/67/50 + 反例锁定）。
历史能力见上一版快照：P31 经验球；P33/P37 全作物；P34/P35 离线后台；P36/P38/P39 redb；P40 生存；
P43 玩家互见；P44–P46 worldgen；P47 工具/工作台/模式/动画；P50–P52 socket ECS；P51 UUID；P53/P54 批次 1；P55/P56 GUI+合成。

**关键开关（`server.toml`，P57 起仅 A3 可配，其余写死常开）**：`world_storage="redb"`（legacy 可回退）、
`generator_version=1`（v2 仅新 seed）、`socket_mode="ecs"`（net 紧急回退）、
`broadcast_throttle=false`（唯一可配项，改包序，真机双开确认前保持关）。
以下已写死常开、不再是配置：工作台 GUI（恒发 0x3c+0x12，菜单恒 12）、XP 吸引合并/饥饿疲劳/设置持久/统计、
journal（恒开/窗口 10000）、天气状态（只更新服务端+面板，不发 0x27 包）、工作台会话落盘。
后台已删除工作台控制面与玩法开关（`/api/workbench-gui`、`/api/screen-open` 404，面板显示“常开”）。
天气/时间 `GET|POST /api/time`、`/api/weather` 仍可用（状态级）。

**真机优先级（`docs/real-machine-checklist.md` + live_bot 回归）**：
1. **合成/GUI**：P57 后右键工作台不再断线（`10 bytes extra` 应消失）；整组原木/混搭木板/镐剑形/tag 工具/SHIFT 连做不再弹回。
2. **炉子全家/切石/锻造/酿造/特殊**：P67–P75 live 已全 PASS（`live_bot stone/furnace/smithing/brewing/special/session_persist/campfire`），
   真机抽查：酿造瓶类型可见不断线、断料暂停 6s 不归零、特殊盾徽/修理可见。
3. **§5 双开**：P52 ECS 包序/Ack 相邻、视距 flush；A3 默认关，确认后再决定是否开。
4. **§8/§9**：P51 UUID 重进背包/XP 保留、后台按 uuid 定位；P70 断线重进右键重开即见（不断线补包，需重右键）。
5. **慢连接**：P52 无限写队列无界增长风险，观察 RSS 与 tick lag=0。
6. **v2/计时**：v2 Join `elapsed_ms`（用户已接受较慢）与 biome/light 解码；redb 计时续算、journal 裁剪在落盘后。

**未完成 / 已知风险**：`p32` 聊天 blocked（等 777 聊天包抓包；SystemChat 路径 P78 已解，
PlayerChat 签名链仍缺）；配方书（recipe book）未做——缺 `RecipeDisplayId` /
`RecipeDisplayEntry` / `RecipeBookSettings` codec 与包 ID，硬做等于猜字节（§5.39）；
天气 level 无渐变、seed 派生昼夜循环未做；创造槽未做（需抓包）；飞行 0x41 已在 P82 落地
（Pumpkin 源码确认，§5.71）；Tab 皮肤签名链/
INITIALIZE_CHAT/DISPLAY_NAME/PRIORITY/HAT 未做（见 §5.70）；
`Respawn 0x54` 已在 P62 落地（死亡等按钮+区块重发），不再是未完成。
已知 flake：`p27_bonemeal` 与 `timer_persist leaf_decay` 并行负载偶发失败，隔离/单跑全过；
`campfire_race` 裸读 win0 timing flake 仍在（改 `refresh_bag` 点按可根治，未做）。
已知 MVP 简化：背包/掉落物/光标离窗无组分存储（进包丢类型）；光标瓶栈>1 交换拒绝；多人同开一方块炉子各玩各（仅营火共享）；
断线 GUI 需重右键；红石粉→线等别名只 ack；煤矿石可放仍掉矿（精准采集口径一致）。
逆向用的官方 26.3 jar 在 `%APPDATA%/.minecraft/versions/26.3/26.3.jar`（sha256 4508d006…，**未入库**）。

## 2. 怎么跑

### 服务端

```powershell
cd H:\code\rust\paper
cargo build -p mc-server
.\target\debug\mc-server.exe        # 监听 0.0.0.0:25565，离线模式
```

`server.toml` 可改 bind / motd / max_players / view_distance / **seed** / **compression_threshold** / **world_dir**：

```toml
seed = 123456789              # 默认；决定 WorldGen 地形与出生点 y（x/z 固定 369/381）
# seed = 42                   # 水景演示：出生 (369,75,381)，向南约 40 格有沙岸/池塘
# seed = -987654321           # 出生 (369,67,381)，东侧约 25 格有更大水域
compression_threshold = -1    # 默认：禁用压缩（原行为）
# compression_threshold = 256 # 启用：Login Success 前发 SetCompression(256)
world_dir = "world"           # P17/P36：存档目录；redb 模式为 state-<seed>.redb，旧 toml 缺键按此补齐
world_storage = "redb"        # P38：新格式（默认）；"legacy" 回退到 overrides/player .dat，旧 toml 缺键补 redb
generator_version = 1         # P44：1=v1 永久冻结（默认，老 seed 逐字节不变）；2=v2 仅新 seed/显式开启
socket_mode = "ecs"           # P52：默认全量 ECS 持有 socket；"net" 为紧急回退（启动期锁定，旧 toml 缺键补 ecs）
broadcast_throttle = false    # P54 A3：唯一可配玩法项。BlockUpdate 合并（改包序，真机双开确认前保持关）
# P57 起以下键已删除（残留被忽略，全部写死常开）：xp_merge/hunger_detail/settings_persist/stats、
# journal_trim/journal_keep（恒开/10000）、weather_broadcast（恒状态更新、不发包）、
# craft_session_persist（恒落盘）、workbench_gui/workbench_menu_id（恒发 0x3c+0x12，菜单恒 12）
```

P16 的 seed 示例：默认 seed 视野（radius 10）内只有树林/丘陵、没有水面（P14 高度分布下 h<63 的列约 0.2%，且不在出生视距内）；`seed=42` 出生点朝南约 40 格是沙岸+池塘，`seed=-987654321` 出生点东侧约 25 格水域更大，两者都有大量 oak 树，真机截图见 §4。

压缩阈值语义：`-1` 禁用；`>=0` 启用，原文长度（packet_id VarInt + payload）`>= threshold` 时 zlib，否则压缩帧内 `data_len=0` 明文直通。旧 `server.toml` 没有该键时按 `-1` 补齐。

视距语义（P15）：`view_distance` 是切比雪夫区块半径，**有效范围 2..=10**；越界由 `clamp_view_radius` clamp 并 `warn!`（1→2、11→10）。它同时决定 `LoginPlay.view_distance`/`simulation_distance`、初始批 `(2r+1)^2` 块、跨区块补发边界和 ECS `pending_chunks` 自检数量。默认 10（441 块）；旧文档里的“固定 radius=4/81 块”只作为旧入口默认值保留。

### 原版客户端（本机直连）

必须使用 Java 25（runtime `java-runtime-epsilon`）。**必须加 `-XX:StackShadowPages=32`**，否则 26.3 在资源加载/进世界时会偶发 `jvm.dll 0xc0000005` 原生崩溃（官方启动器同样加这个参数，与本服无关）。

本机可用的启动参数骨架：

```powershell
$java = 'C:\Users\qwe\AppData\Local\Packages\Microsoft.4297127D64EC6_8wekyb3d8bbwe\LocalCache\Local\runtime\java-runtime-epsilon\windows-x64\java-runtime-epsilon\bin\java.exe'
$cp   = Get-Content 'C:\Users\qwe\AppData\Local\Temp\mc263_cp.txt' -Raw   # 26.3.json libraries + 26.3.jar
$natives = 'C:\Users\qwe\AppData\Local\Temp\mc263natives'

& $java -Xmx2G -Xms512M -XX:StackShadowPages=32 `
  --enable-native-access=ALL-UNNAMED --add-exports java.base/jdk.internal.misc=ALL-UNNAMED `
  "-Djava.library.path=$natives\java" "-Djna.tmpdir=$natives\jna" `
  "-Dorg.lwjgl.system.SharedLibraryExtractPath=$natives\lwjgl" "-Dio.netty.native.workdir=$natives\netty" `
  -cp $cp net.minecraft.client.main.Main `
  --username ProbePlayer --version 26.3 --gameDir <游戏目录> `
  --assetsDir 'C:\Users\qwe\AppData\Roaming\.minecraft\assets' --assetIndex 34 `
  --uuid 3c65702a413a46d0a9053149979a9273 --accessToken 0 --userType legacy --versionType release `
  --quickPlayMultiplayer 127.0.0.1:25565 --width 1280 --height 720
```

客户端日志成功标志：`Connecting to 127.0.0.1, 25565` 后**没有** `Timed out while waiting for the client to load chunks`、没有 `DecoderException`，直接进入世界。服务端日志成功标志：`enter_play ... view_radius=10 view_chunks=441` → `play join chunks sent ... count=441 ... elapsed_ms=...` → `play join sent ... view_sent=441` → `play keepalive echo` → `play move ... forwarded_to_ecs=true` → 跨区块时 `play view move ... radius=10 add=21 remove=21 sent_total=441`；断开时同一 tick 内 `disconnect ... conn_id=N` → `despawn player conn_id=N` → `player removal complete removed=1 online=0`。

## 3. 当前实现（P17 之后）

### 视距（P15）

- 唯一有效视距计算：`mc_network::chunk_view::clamp_view_radius(i32) -> i32`，合法范围 **2..=10**，越界 clamp 并 `warn!`；`view_chunk_count(r)` 返回 `(2r+1)^2`。`ServerConfig::effective_view_distance()`、`NetConfig::effective_view_radius()` 都调用它。
- `ChunkView::new(center, radius)` + `radius()`；`plan` 用实例 radius 调 `mc_world::view_chunks`，不再用固定常量。`PLAY_VIEW_RADIUS=4` / `PLAY_VIEW_CHUNK_COUNT=81` 只保留为旧入口默认值。
- 透传：`ServerConfig.view_distance` → `NetConfig.with_view_distance` → `handshake_route` 构造 `PlayOptions { threshold, seed, view_radius, conn_id, events, chunk_cache }` → `handle_login_with_options` → `enter_play_with_options` → `ChunkView`。旧入口 `handle_login` / `handle_login_configured` / `enter_play` / `enter_play_with_events` 保留，默认 radius=4、无缓存，委托到新实现。
- `LoginPlay.view_distance` 与 `simulation_distance` 都等于实际有效半径，`seed` 同步为 `WorldGen.seed`；初始批 `debug_assert` 按 radius 计算，不再写死 81。
- ECS `mc-server/src/play.rs` 只做登录/视距诊断：`login_join_system` 用 `cfg.view_distance` 的 clamp 值写 `PlayScaffold.last_view_radius` / `last_view_chunks` / `view_center`，每个登录打 1 条 `ready to join`；P16.1 已删除 `pending_chunks`/`sent_chunks`/`CHUNKS_PER_TICK` 与每 tick 的 WorldGen+ChunkData 编码/逐块日志，真发送仍在 net 线程。

### ECS Play 脚手架（P16.1）

- `PlayScaffold` 只保留：`pending_login: Vec<NewConnection>`、`joined`、`keepalive_seq`、`view_center`，以及 P16.1 新增的 `last_view_radius` / `last_view_chunks`（最近一次登录的有效视距与 `(2r+1)^2` 块数；0 表示还没登录）。`spawn_center_chunk()` 保留为测试/诊断入口。
- `login_join_system`：只在新登录时 drain `pending_login`，用与 net 线程相同的 `mc_network::clamp_view_radius(cfg.view_distance)` + `view_chunk_count(radius)` 计算诊断，设置 `view_center = Some(world.spawn_chunk())`，每个登录打一条 `ready to join #N addr=... conn_id=... seed=... spawn=(...) center=(...) view_radius=R view_chunks=N (join 已由 net 线程 enter_play 真下发; TODO socket→ECS 时改用 per-player 写通道)`。
- 删除：`CHUNKS_PER_TICK`、`pending_chunks`、`sent_chunks`、每 tick `WorldGen::generate`/`network_bytes`/`heightmaps_bytes`/`light_bytes`/`encode_play_chunk_data_packet` 与逐块 `chunk data (...) sent=... pending=...` info。空队列/重复 tick 不再产生任何区块工作。
- `keepalive_system` 保持原样（只计数 + 编码自检 + log）。
- 测试：两个登录 drain、view_distance 2/4/10/11 → 25/81/441/441、空队列诊断全 0、连续 10 tick 不改变 joined/视距诊断、`scaffold_encode_does_not_panic` 单块编码。
- TODO(socket→ECS)：socket 仍在 net 线程。未来若交给 ECS，必须用 **per-player 写通道 + `ChunkView`** 真发 Join/Chunk/PositionSync；不要恢复 P16.1 删除的全量生成脚手架。

### 区块缓存（P15）

- `mc-network/src/chunk_cache.rs`：`ChunkCache::new(seed, capacity)`，共享 `Arc<ChunkCache>`，内部 `Mutex<HashMap<ChunkPos, Arc<Vec<u8>>>>` + FIFO `VecDeque<ChunkPos>`。
- 缓存的是**已编码 ChunkData 0x2E 包体**（P16 约 19KB sections + ~33KB 光照 ≈ 52KB/块），不是 `GeneratedChunk`（约 196KB/块）；默认容量 `DEFAULT_CHUNK_CACHE_CAPACITY=1024`，覆盖 radius=10 的 441 块并留移动余量。
- `body(pos)` 命中返回同一 `Arc`（不重新生成/编码），未命中在锁外生成后插入；容量满按 FIFO 淘汰；命中/未命中计数在 `ChunkCacheStats`，不逐块打 info。
- P16 新增 `bodies(&[ChunkPos]) -> Vec<Arc<Vec<u8>>>`：保持输入顺序，命中直接复用，未命中用 rayon（mc-network 新增 workspace 依赖）并行生成+编码；`send_chunk_batch` 走它，初始 441 块真机 **496–558ms**、同进程缓存命中重连 **72ms**。逐个 `body()` 语义未变，旧入口无缓存时仍顺序生成。
- `NetConfig.chunk_cache: Option<Arc<ChunkCache>>` + `.with_chunk_cache()`；`main.rs` 用 `cfg.seed` 建缓存注入。`enter_play` 在 cache seed 与 server seed 不一致时 `warn!` 并回退直接生成，绝不串地形。Join、跨区块补发都优先走 cache。
- P17：`ChunkCache::with_mutable(Arc<MutableWorld>)` 绑定可变世界后编码走基底 + override；`invalidate(pos)` 丢弃编辑 chunk，下次发送重编。单测：失效后重编与基底不同且含新方块、未绑定时与纯基底逐字节一致。
- 单测：命中字节与直接编码逐字节一致且复用 `Arc`、`bodies` 顺序/字节/重复命中、FIFO 淘汰最旧、不同区块/不同 seed 不串数据、容量 0 仍能生成。

### 方块交互（P17：C2S 挖掘/放置 + S2C BlockUpdate/Ack）

- 包 ID（777，已按 `docs/packet-map-777.md` §6 核对 + 26.1 protocol.json +1 漂移印证）：
  C2S Player Action `0x29` / Use Item On `0x42` / Use Item `0x43` / Punch `0x2E`（空包体忽略）；
  S2C Block Update `0x08`（Position + blockstate VarInt）/ Acknowledge Block Change `0x04`（Sequence VarInt）。
  `Set Held Item 0x36` 已按 Short 解析切手持（P18.3）；`Set Creative Mode Slot 0x39` 仍忽略不断线
  （Slot 的 data component 需注册表驱动解码，误解析会错位整条 TCP 流）。
- 判定在 **net 线程**（`login_route::decide_dig`/`decide_place`，`play_loop` 内即时执行）：
  socket 所有权在 net 线程、ECS 没有写通道，权威判定必须和 socket 写在同一线程完成；
  判定规则仍是服务端规则（非客户端 claims）。ECS 通过共享 `Arc<MutableWorld>` 看到同一世界，
  只负责刷盘（见下）。`PlayEvent::BlockEdit` 投递给 ECS 只做日志/未来多人钩子，
  脏标记已在 `MutableWorld::set` 内记录。
- 规则（生存风格，26.3 jar ordinal）：`Player Action` status 0(START) → 只 ack（客户端播破坏进度动画）；status 3(STOP，进度满后）→ 即时破坏（落 air）；status 2(ABORT，松开鼠标）→ 只 ack 不落子；status 1(CHANGE 朝向）→ 直接忽略；
  status 4/5 为 Q 扔整组/单个（P19；按视角飞见 §5.21），其余 status 无世界影响直接忽略。
  `Use Item On` 目标 = 被点方块 + face 偏移，
  被点须实心（非空气/水）、目标须可替换（空气/水）、y∈[-64,319]、目标 chunk 在视距内、
  眼到被点中心 ≤6.5（`MAX_REACH`，原版约 6 + 0.5 网络余量）→ 按手持物品映射落方块（P18.3）
  或走种植/耕地/骨粉专属路径（P22/P27）；空手/不可放置物品只 Ack 不落子，不回退石头；
  否则回滚（重发目标现状 + ack）。`Use Item 0x43` 只 ack。
- 落子后同 socket 即时发 `BlockUpdate`（变更/回滚都发，保证操作者视角立即一致）再发 `Ack(seq)`；
  失效对应 chunk 缓存。`play_loop` 跟踪 `last_pos`（移动包更新，初值出生点），`eye = feet + 1.62`。
- `world` 为 None（旧入口/单测无世界）时交互包只忽略不断线——旧行为与 Play 链路不受影响。
- 单测：挖草/完成都破坏、挖空气·超距·出视距·y越界回滚且不加条目、ABORT(2)/CHANGE(1) 不落子、4+/无世界忽略；
  点泥土顶放置成功、目标被占/点空气/非法face/超距回滚；socket 端到端（见 §4）。
- P18：`BlockEditOutcome` 新增 `drops: Vec<Drop>`（仅挖掘成功时非空，回滚/cancel 为空；
  `world.seed()` 内部取 seed 算树叶概率）。`decide_place` 签名不变，材料由调用方按手持选定。

### 掉落/实体/背包（P18：生存第一棒）

- 包 ID（777，已按 `docs/packet-map-777.md` §7 核对，来源 minecraft.wiki Play 包表 +
  26.3 客户端 jar 实测）：
  S2C SpawnEntity `0x01`（type=`minecraft:item`=72，data=0）/ SetEntityData `0x65`
  （index 8/type Slot(7)）/ RemoveEntities `0x4E` / TeleportEntity `0x23`（线性路径，
  掉落同步用它，不用差量基准）/ UpdateEntityPos `0x36`（step=0，实现+单测，运行时
  优先用 0x23）/ TakeItemEntity `0x7F`（collector=LoginPlay entity_id 1）/
  SetContainerContent `0x12`（window 0 全量 46 槽）/ SetContainerSlot `0x14` /
  S2C SetHeldSlot `0x6B`（VarInt；Join 时 selected≠0 同步，P28.3）；
  C2S SetHeldItem `0x36`（**Short** 0..=8，与 S2C `0x6B` VarInt 不同）/ ClickContainer `0x12`
  （P18.1 已解码并服务端权威处理 PICKUP/SWAP/QUICK_MOVE，P19 追加 THROW，点后全量同步）。
- 物品 ID（`BuiltInRegistries.ITEM` 实测，工具放 Temp 未提交）：
  stone 1 / dirt 55 / cobblestone 62 / oak_sapling 77 / sand 88 / oak_log 163 /
  coal 1010 / stick 1060 / raw_iron 1017；entity：item 72 / exp orb 50 / player 159。
- 掉落表（`mc-world/src/drops.rs`，确定性、无随机状态；工具等级/精准采集留 TODO，
  限制见 §5）：
  grass/dirt→dirt(55)，stone→cobblestone(62)，sand→sand(88)，oak_log→oak_log(163)，
  oak_leaves→1/8 sapling(77)另 1/8 stick(1060)（world+pos hash），coal_ore→coal(1010)，
  iron_ore→raw_iron(1017)，其余无掉落。
- 物品实体（`mc-world/src/items.rs` 纯逻辑 + `mc-network/src/drop_state.rs` 共享状态；
  net 线程权威，ECS 无写通道，沿用 P17 模式）：
  挖掘掉落 pickup_delay=10 ticks、手扔 40 ticks（P28.1）；挖掘掉落初速上抛 0.25+hash
  水平扰动，手扔为眼位前方 + 朝向×0.06 + 上抛 0.1（P28.2 轻掷保证可自捡）；
  重力 0.04/阻尼 0.98、落点 `support_top_y`（支撑被挖空则重算，P18.3）；
  同物品同 chunk 半径 1 格合并（上限 64，超出留新实体）；
  6000 ticks despawn；delay 到期 + 与脚位置 <1.5 拾取；
  entity_id 全局自增（1000 起，LoginPlay entity_id=1 不冲突，永不复用）。
- 同步：生成 Spawn+Data（视距内才发）；每 50ms tick（读超时即跑，不改变 10s 半开语义）
  移动发 Teleport(0x23)，despawn/出视距发 Remove；进视距补发；拾取发 TakeItem+Remove。
  跨区块按 ChunkView 半径判定。P21 起方块/掉落包经 `BroadcastHub` fan-out 给视距内其它连接
  （Ack 只回操作者本人），各连接按对端维护 known 集去重；玩家实体互见已由 §5.30 P43 补齐，挖掘动画 0x05 仍缺。
- 背包（`mc-world/src/inventory.rs`，46 槽：9–35 主/36–44 快捷栏/0–8 合成盔甲未用；
  selected 0..=8 ↔ 36+selected）：
  Join 读盘+全量 Content（selected≠0 另发 S2C 0x6B，P28.3）；拾取 add_item
  （同物合并→快捷栏优先→主包，上限 64，禁入合成/盔甲槽，P18.1）后全量同步；
  放置按手持映射（stone/dirt/sand/log/cobblestone 等）选材料、成功 consume_held 扣 1
  + 单槽同步；空手/不可放置物品只 Ack 不扣（P18.3）。
  C2S ClickContainer PICKUP/SWAP/QUICK_MOVE 服务端权威判定 + 点后全量同步（P18.1）；
  Q/背包 Q 扔走 `throw_held`/`throw_from_slot`（P19）+ 按视角飞（P28）。
  新背包开局送 64 石头（hotbar 槽 36，后续生存模式替换）。
  存档 `world/player-<user>-<seed>.dat`（P18I 魔数/版本/selected/state/条目，tmp+rename；
  **键用用户名**：离线 `offline_uuid` 每次随机 v4，uuid 键重连永远 miss，见 inventory 文档；
  在线模式落地后切回 uuid）。
  刷盘：拾取/放置/断线即刷（net 线程，ECS 不经手）；`unload_inventory` 断线保存+释状态。

### 可变世界与存档（P17：MutableWorld + 自有稀疏格式）

- `crates/mc-world/src/mutable.rs::MutableWorld { seed, base: WorldGen, RwLock<Inner> }`：
  `Inner { overrides: (x,y,z)→u16, dirty: HashSet<ChunkPos> }`，只存与基底不同的方块
  （设回基底值删条目，保持稀疏）；读 = override 优先；`set` 记 dirty。
- `generate_chunk(pos)` = 基底整 chunk + 逐条贴 override + 只重算被触碰列的
  `heights`（地形集合：石头/土/草/沙/矿）/`motion_heights`（最高非空气，含水/树叶/原木，
  与 P16 基底规则一致）；其余列沿用基底值。编码/高度图/光照走与纯基底同一路径，
  override 为空时与纯 WorldGen 逐字节一致（单测）。
- `ChunkCache` 绑定后 Join/跨区块补发自动含编辑；`save/load` 占位（旧 `Chunk` 格式）未动。
- 存档 `world/overrides-<seed>.dat`：魔数 `P17W` + 版本 1 + seed + 条数 + 条目
  （x/y/z i32be + id u16be，按坐标排序），tmp 写 + rename 原子替换。seed 在文件名隔离，
  换 seed 用新文件、旧文件保留并 warn；文件内 seed 不符报错；`world_dir` 默认 `world/`。
- 触发：`persist::autosave_system` 每 1200 tick（60s）且脏时刷 / `PendingPlayerRemoval` 非空
  （断线/超时登记）且脏时立即刷（**必须排在 `player_removal_system` 之前**，否则 pending
  已被 drain 而永远看不到断线）；`main` 退出时全量刷。启动 `load_from_dir`（缺文件=空世界），
  出生点若被 override 埋住则向上抬到空气（`MutableWorld::spawn_pos`，ECS 建实体用它）。
- 单测：读写/sparse 删除/dirty、挖顶 motion 下降+填回与基底一致、塔放 motion 上升且高度图含新值、
  y 越界 no-op、存盘 round-trip、seed 隔离、坏文件报错、出生点抬升、allowlist。
  与 Anvil 的差距见 §5.4。

### 连接生命周期（P15）

- `serve` accept 时用 `AtomicU64` 分配单调 `conn_id`；`NewConnection { addr, conn_id }` 同步到 ECS。`PlayerConnId(u64)` 是跨事件实体键，`PlayerAddr` 只用于日志。
- `PlayEvent::{Movement, KeepAlive, Disconnect}` 都带 `{ addr, conn_id }`；`enter_play_with_options` 在**所有退出路径**（正常 EOF、读错误、写失败、KeepAlive 超时、Join 序列失败）统一发一次 `Disconnect`，join 失败也不会在 ECS 留下永久实体。
- ECS `movement_ingest_system` 收到 Disconnect 只登记 `PendingPlayerRemoval`（conn_id 去重）；`keepalive_timeout_system` 也只登记。唯一删除点 `player_removal_system` 按 conn_id 找实体 → despawn → online 饱和减一次。未找到的 conn_id 保留约 1s 重试，覆盖 NewConnection/Disconnect 跨 channel 观察顺序的极窄竞态；conn_id 永不复用，旧连接的迟到 Disconnect 不会误删同 addr 的新实体。
- `handle_new_connections` 对重复 conn_id 幂等（已有实体 + 同 tick seen 集合），online 只在 spawn 时 `fetch_add` 一次。

### 地形生成（P14 噪声 + P16 水/沙/树/洞穴/矿/biome）

- `crates/mc-world/src/worldgen/{mod,noise,encode,tests}.rs`（对外 API 仍是 `mc_world::WorldGen` / `GeneratedChunk`，`worldgen.rs` 拆成子模块，`src` 每文件 ≤2000 行）。
- 高度：世界坐标 (x,z) 的 3 层平滑 value noise（scale 128/48/24，幅度 20/10/6），基高 58，地表 y 严格落在 58..94；相邻列最多差 3（单测覆盖）。`height_at` 直接用世界坐标，chunk 边界连续；负坐标/远坐标用 `div_euclid`/wrapping hash，不溢出。
- 出生点保护：x=369、z=381 固定；半径 16 内把低于 `SPAWN_DRY_SURFACE_Y=66` 的列按 smootherstep 抬到 66（半径 4.5 内平台），只抬不降，因此相邻列仍 ≤3。`spawn_pos().1 = height_at(369,381)+1`：默认 seed 73、987654321=83、42=75、-987654321=67，全部 > SEA_LEVEL+1，3×3 是草方块、干燥、无树/洞穴。
- 分层：`SEA_LEVEL=63`。h > 65 → 顶层 `grass_block(9)` + 3 层 `dirt(10)` + `stone(1)` 到 `MIN_Y(-64)`；h ≤ 65 → 顶层 4 格 `sand(121)` + stone；h < 63 → h+1..=63 填 `water(89)`。
- 洞穴：3D value noise（scale 24，按 4×4×4 格采样，同格 64 方块一起判断）在 `MIN_Y+9 ..= h-9` 只挖 `stone`；地表 8 格壳（h-7..=h）完整，洞穴不会与水体连通。
- 矿：剩余 stone 按确定性 hash 替换 `coal_ore(136)`（y 0..80，约 1%）/`iron_ore(134)`（y -40..56，约 0.8%）；只替换 stone，不用 copper_ore。
- 树：草方块、h>65、4 邻域高差 ≤1 的列，按 biome 密度生成 oak（forest 1/10、plains 1/40；beach/ocean 0）：trunk 4..6 格 `oak_log(140)`；树冠 top-2/top-1 两层 5×5 去角、top 层 3×3、top+1 十字 `oak_leaves(294)`；leaves 只覆盖 air/leaves，trunk 可覆盖 leaves。每 chunk 扫描 `base-2..=base+17` 候选树，只把落在本 chunk 的方块写入 → 跨 chunk 树干/树冠连续；出生点 7 格内不生成树原点（保证最近树叶在 4 格外），水下/沙滩/海底不长树。
- biome：每 chunk 单一值，所有 section（含 air/水）的 biome 容器都用 `GeneratedChunk.biome_id`。规则：chunk 内 4×4 采样，水样本 ≥7（>0.4）→ `ocean(36)`；沙样本 ≥7 → `beach(3)`；否则低频森林噪声（scale 96）>0.55 → `forest(22)`，其余 `plains(41)`；出生 chunk 若算成 ocean/beach 强制 forest/plains。不做 4×4×4 多 biome，chunk 边界颜色可能略硬。
- ID 表（来源：26.3 客户端 jar `SharedConstants.tryDetectVersion(); Bootstrap.bootStrap(); Block.getId(block.defaultBlockState())`，air/stone/grass/dirt 与 `reports/blocks.json` 一致；biome ID 由仓库 `crates/mc-protocol/src/packets/data/vanilla_config_777/registry_00.bin` 的 `minecraft:worldgen/biome` 67 项顺序解析确认）：

  | 方块 | ID | 用途 | | biome | 网络 ID |
  |---|---|---|---|---|---|
  | air | 0 | 空气 | | plains | 41 |
  | stone | 1 | 地下/洞穴壳 | | forest | 22 |
  | grass_block | 9 | 干燥地表 | | beach | 3 |
  | dirt | 10 | 草下 3 层 | | ocean | 36 |
  | water | 89 | 海平面 63 以下 | | river | 42（未用） |
  | sand | 121 | h≤65 顶层 4 格 | | birch_forest | 4（未用） |
  | oak_log | 140 | 树干（axis=y） | | snowy_plains | 47（未用） |
  | oak_leaves | 294 | 树冠 | | meadow | 33（未用） |
  | coal_ore | 136 | y 0..80 | | | |
  | iron_ore | 134 | y -40..56 | | | |

- 编码：`GeneratedChunk::network_bytes` 每节统计 `block_count`（非 air，含水）与 `fluid_count`（water 数）；均匀 air 用 `encode_empty_section_with_biome`；均匀水/石用 `encode_uniform_section_single(...)`（全水 4096/4096）；混合节用 `encode_block_section_with_fluid`，palette 自适应 BPE（>256 仍走 direct）。旧签名 `encode_empty_section_placeholder` / `encode_block_section` 保留（fluid=0/plains），其它代码不受影响。
- 高度图：`GeneratedChunk.motion_heights[256]` = 每列最高阻挡方块（水/树/草/沙/石）+1-MIN_Y，`heightmaps_bytes` 用它；`heights` 仍表示草/沙地形顶（spawn/测试/天空光起点）。
- `light_bytes`：取本 chunk 最低地表 `min_h`，从 `(min_h-MIN_Y)/16` section 向上发 15 级天空光；地下无数组（0）。水下 15 级可接受；已点亮 section 内的洞穴也会偏亮（已知简化）。
- seed 透传：`ServerConfig.seed` → `NetConfig.with_seed()` → `PlayOptions.seed` → `handle_login_with_options` → `enter_play_with_options` → `WorldGen`；旧入口 `handle_login_configured(... seed ...)` / `enter_play_with_events` 仍委托同一实现。ECS 侧 `handle_new_connections`/`Position::at_spawn(cfg.seed)`、`play::login_join_system` 也读同一个 `ServerConfig.seed` 资源。
- 旧 `Chunk/chunk_for/chunk_network_bytes/chunk_*_bytes` 保留为 save/load 占位与旧测试，Play 网络路径不再使用。

### 压缩路径（P13）

- `mc-server/config.rs`：`ServerConfig.compression_threshold`，默认 `DEFAULT_COMPRESSION_THRESHOLD = -1`；旧 toml 缺键按默认补齐（单测覆盖）。
- `mc-network/config.rs`：`NetConfig.compression_threshold` + `.with_compression_threshold()`；`NetConfig::new` 仍默认 `-1`。
- `handshake_route` 用 `PlayOptions` 透传 `config.compression_threshold` / `config.seed` / `config.effective_view_radius()` / `config.play_events` / `config.chunk_cache`；`handle_login` / `handle_login_with_threshold` / `handle_login_configured` 旧入口保留，委托到同一实现。
- `framing.rs`：压缩帧边界单测（`raw.len() >= threshold` 才压缩；等于阈值必须压缩；`threshold=0` 连空 payload 也压缩；截断/长度不符报错）。
- 真机 `threshold=256`：SetCompression 明文帧 → Login Success 起压缩帧 → Configuration 32 注册表/Update Tags → Play 全部视距区块均压缩，客户端正常进世界（P15 radius=10/441 块再次真机，见 §4）。

### Play 登录序列（`mc-network/src/login_route.rs`）

按顺序发送：

1. `LoginPlay`（0x32，777 布局；`view_distance=simulation_distance=有效半径`，`seed=WorldGen.seed`）
2. `SetCenterChunk`（0x60）中心 = `WorldGen::spawn_chunk()` = chunk (23,23)
3. `GameEvent`（0x27 / type 13 `LEVEL_CHUNKS_LOAD_START`）
4. `ChunkBatchStart`（0x0C）
5. **`(2r+1)^2` 个 `ChunkData`（0x2E）**，同一批（`ChunkView.plan` 初始返回中心优先的全部区块，内容由 WorldGen 生成或 ChunkCache 命中；r=10 → 441，r=4 → 81，r=2 → 25）
6. `ChunkBatchFinished`（0x0B，batch_size = 该批块数）
7. `PlayerPositionSync`（0x49，teleport id 在前，y = `WorldGen::spawn_pos().1`；必须在全部区块之后）
8. `KeepAlive`（0x2D）

之后 `play_loop` 每 15 秒主动发 KeepAlive，处理 C2S KeepAlive 回显、移动包 0x1E–0x21。

**初始批策略（P15 结论，P16 复测）**：仍允许同一批发送全部 `(2r+1)^2` 块，不拆 64 块/50ms。P16 起 `ChunkCache::bodies` 用 rayon 并行生成+编码初始批（`send_chunk_batch`），真机 debug 实测：r=10 无压缩 441 块 **496–558ms**，`threshold=256` 压缩 441 块 **1916ms**，重连缓存命中 **72ms**；r=4 81 块保持旧行为。均远低于 5s 且客户端无超时/Decode 错误，因此保留单批以避免额外的批次边界与 PositionSync 顺序复杂度。

**为什么至少 3×3**：客户端 `SectionUpdateTracker.hasAllNeighbors` 要求玩家所在 section 的 4 个正向 + 4 个斜向邻居区块都存在，否则玩家 section 永远不会编译，30 秒后客户端打印超时并强制放行。因此有效视距下限 clamp 到 2（正好 5×5）。

### C2S 移动包 → ECS（P13/P15）

- `mc-network/src/play_events.rs`：`PlayEvent::Movement { addr, conn_id, movement }` / `KeepAlive { addr, conn_id }` / `Disconnect { addr, conn_id }`，经 `NetConfig.play_events: Option<Sender<PlayEvent>>` 从 net 线程投递。
- `play_loop` 解码 0x1E–0x21 后：先处理跨区块（见下），再 `try_send` 事件；日志带 `forwarded_to_ecs=true`。
- `mc-server/systems.rs::handle_new_connections`：每登录成功 `spawn((PlayerAddr(addr), PlayerConnId(conn_id), Position::at_spawn(cfg.seed), PlayerKeepAlive::default()))`，在线数只在此 `fetch_add` 一次；重复 conn_id 幂等。`Position::default()` 也使用默认 seed 的 WorldGen 出生 y，不再写死 67。
- `mc-server/movement.rs::movement_ingest_system`：排空 `PlayEventReceiver`，按 conn_id 找实体 → `MovementQueue.push((entity, MovementUpdate))`；KeepAlive 回显与移动包都刷新 `last_seen`（26.3 客户端站立时也约 1s 发一次移动包，避免 15s 心跳周期与 15s 超时的临界竞态）；Disconnect 登记到 `PendingPlayerRemoval`。
- `movement_system` 排空队列并更新 `Position`；`keepalive_timeout_system` 与 Disconnect 都只登记删除；`player_removal_system` 是 online 唯一递减点（按 conn_id 去重，饱和减）。
- 测试：`mc-network/tests/play_stream.rs` 证明包真的进入 `PlayEvent` 通道；`movement.rs` 单测证明事件进入 MovementQueue、Position 更新、last_seen 刷新且 online 不变，以及 Disconnect→timeout / timeout→迟到 Disconnect 都只减一次、旧 conn_id 不误删新实体；`systems.rs` 单测证明一次 NewConnection 只 spawn 一个实体/只加一次 online、重复 conn_id 幂等。

### 动态区块加载/卸载（P13/P15）

- `mc-network/src/chunk_view.rs`：纯逻辑 `ChunkView` 维护 `center + radius + sent: HashSet<ChunkPos>`。
  - 初始 `plan(center)` 返回半径 r 的全部 `(2r+1)^2` 块（中心优先）；
  - 跨区块 `plan(new_center)` 返回 `add = 新视距 - 已发送`（`view_chunks` 中心优先顺序）和 `remove = 已发送 - 新视距`（按 x,z 排序）；内部集合同步更新，避免重复发送。
  - 单轴跨区块 add/remove = `2r+1`（r=4 → 9，r=10 → 21，r=2 → 5）；斜跨 = `4r+1`（r=4 → 17），单测覆盖 radius 2/4/10。
- `play_loop` 从移动包位置算区块（`floor + div_euclid(16)`，负坐标正确），中心变化时：
  1. `SetCenterChunk`（0x60，VarInt x/z）
  2. 逐个 `UnloadChunk`（0x26）越界区块
  3. `ChunkBatchStart` → N×`ChunkData`（优先 ChunkCache）→ `ChunkBatchFinished(batch_size=N)`；N=add.len，空批次不发。
  - P15 保留“跨区块一批立即发送”，未引入每 tick pending 队列/阻塞 sleep；r=10 单轴 21 块，斜跨最多 41 块。已发送集合语义由 `ChunkView` 单测覆盖（快速移动不重复/不漏块）。
- 0x26 线格式为 **packed i64 ChunkPos**：`x & 0xffffffff | ((z & 0xffffffff) << 32)` 的 big-endian Long（26.3 `ClientboundForgetLevelChunkPacket` 用 `FriendlyByteBuf.writeChunkPos`；已用 26.3.jar `javap` 反编译确认）。旧实现写 `Chunk X Int + Chunk Z Int`，真机会把 x/z 交换、误卸玩家脚下的区块（P13 真机复现并修复）。
- P13 真机（旧平原地形）：压缩模式从 (369,381) 走到约 (145,686)，服务端记录 17+ 次 `view move`（各 add=9/remove=9），玩家始终 `y=65.0, on_ground=true`；20s+ 空闲后 KeepAlive echo 持续、无 ECS timeout。

### 区块数据（`mc-world` + `play_chunk.rs`）

- 真实 blockstate ID（对齐 `reports/blocks.json` + 26.3 客户端 jar `Block.getId`）：`air=0`、`stone=1`、`grass_block=9`（snowy=false）、`dirt=10`、`water=89`、`sand=121`、`oak_log=140`、`oak_leaves=294`、`coal_ore=136`、`iron_ore=134`。
- P16 起 Play 区块由 `WorldGen::generate` 生成：草/沙顶层 + 3 层土/沙 + 石头到 MIN_Y，水/树/洞穴/矿，24 个 section（y=-64..319），每节 `block_count`（非 air，含水）与 `fluid_count`（water 数）。
- 均匀 section 用单值 palette（air 节带 chunk biome；全水节 4096/4096）；混合 section 用**间接 palette**（BPE=max(4,ceil(log2(palette)))；P16 palette 约 4–10 项；>256 仍走 direct BPE=15），4096 项 Data Array，1.16+ 不跨 long。
- `MOTION_BLOCKING` 高度图：`mc_protocol::packets::motion_blocking_heightmap(&motion_heights)` 打包每列最高阻挡方块（水/树/草/沙/石）+1-(-64)，BPE=9、每 long 7 项、37 longs；旧 `motion_blocking_heightmap_uniform` 保留兼容。
- 天空光：26.3 的 BitSet 线格式是 **`VarInt 字节数 + 小端 bit 字节`**（`FriendlyByteBuf.writeByteArray(BitSet.toByteArray())`），不是旧版 `long 数量 + long 数组`。P16 仍从本 chunk 最低地表 section 到 23 发 2048B 全 15 级 nibble，地下按 0；水/树不改变起点。
- 旧的“原版 (23,23) 区块抓包”调试脚手架已删除；旧 `chunk_for` 平面实现保留给 save/load 占位测试。

### 其它已修

- `LoginPlay` 和 `PlayerPositionSync` 按 777 真布局修正，并用原版抓包 fixture 做逐字节往返测试。
- KeepAlive 周期发送，真机连接可长期保持。
- GameEvent + Chunk Batch 是 26.3 离开“加载地形中…”的必要条件。

## 4. 验证结果（2026-11-23 真机 / 本地）

### Seed 真机（P14）

- 默认 seed `123456789`：服务端 `enter_play ... seed=123456789 spawn=(369,73,381)`、ECS `spawn_y=73.0`、`PositionSync y=73.0`；客户端无 `Timed out while waiting for the client to load chunks`、无 `DecoderException`，截图可见明显丘陵/台阶地形。
- seed `987654321`：服务端 `enter_play ... seed=987654321 spawn=(369,83,381)`、ECS `spawn_y=83.0`、客户端移动包 `y: 83.0, on_ground: true`；地形轮廓与默认 seed 不同，同样无超时/解码错误。
- 同一 seed 的确定性由单测覆盖：`same_seed_same_chunk_is_identical`（同 chunk 逐 section/高度相等）、`net_config_seed_drives_spawn_and_chunk_terrain`（同 seed 的 PositionSync/ChunkData 与 WorldGen 逐字节一致）。

### 压缩真机（threshold=256）

- P13（radius=4 固定时代）：服务端日志 `enter_play ... threshold=256`、`play join sent ... view_sent=81`；客户端无 `DecoderException`、无 `Timed out while waiting for the client to load chunks`、无连接超时；进入世界并渲染地形；KeepAlive 回显 id=1..12 连续。
- P15 复测：`threshold=256` + `view_distance=10`，441 块全部压缩，`play join chunks sent ... count=441 ... elapsed_ms=1359`，客户端无 `DecoderException`/超时，收到 keepalive echo 正常进 Play。

### 视距 / 缓存 / 断线真机（P15）

- **view_distance=10（默认）**：服务端 `enter_play ... view_radius=10 view_chunks=441 cache=1024`；`play join chunks sent ... count=441 ... elapsed_ms=764`；`play join sent ... view_sent=441`。客户端无 `Timed out while waiting for the client to load chunks`、无 `DecoderException`。按住 W 从 spawn (369.5,73,381.5) 向南走到 z≈407.4，服务端记录 `play view move ... center=(23,24) radius=10 add=21 remove=21 sent_total=441`、随后 `(23,25)` 同样 21/21；移动包 `y=73.0, on_ground=true`，地形连续。
- **view_distance=4**：服务端 `view_radius=4 view_chunks=81`；`play join chunks sent ... count=81 ... elapsed_ms=140`；跨 chunk 记录 `play view move ... radius=4 add=9 remove=9 sent_total=81`；客户端同样无超时/解码错误，证明配置真的生效（不再是固定 81/9）。
- **断线**：强制结束客户端后，同一 tick（日志时间差 <1ms）出现 `disconnect ... conn_id=1 -> queue ECS removal` → `despawn player conn_id=1` → `player removal complete removed=1 online=0`，不再等 15s。立即重连：`accept ... conn_id=2` → `new connection ... conn_id=2 (online=1) entity=Entity { index: 0, generation: 2 }` → `play join sent ... view_sent=441`，只有 1 个实体、online=1。
- 客户端日志只有离线模式预期的 authlib/Realms 401 错误，没有区块加载超时或 `DecoderException`。

### P16 地形真机（水/树/biome/压缩/重连）

- **默认 seed `123456789`**：`enter_play ... seed=123456789 spawn=(369,73,381)`；`play join chunks sent ... count=441 ... elapsed_ms=558`；客户端无 `Timed out while waiting for the client to load chunks`、无 `DecoderException`；玩家站在地表 `y=73.0, on_ground=true`。截图 `logs/p16-default-forest.png`：草地 + 大量 oak（树干站在草上、树冠连续），默认视距内没有水面（与 §2 说明一致）。
- **水景 seed `42`**：`enter_play ... seed=42 spawn=(369,75,381)`；441 块 **496ms**。按住 W 从 spawn 向南走到 `(371.9,64.0,422.1)`（y=64、`on_ground=true`），服务端记录 `view move center=(23,24)/(23,25)/(22,25)/(22,26)/(23,26)/(24,26) radius=10 add=21 remove=21 sent_total=441`。截图：
  - `logs/p16-water42-spawn.png`：出生点开阔草甸 + 树木，远处可见沙岸。
  - `logs/p16-water42-beach.png`：**水面为正常蓝色**（非黑块/空洞）、完整沙岸、周围森林；玩家站在沙上 `on_ground=true`。
  - `logs/p16-water42-view2.png` / `logs/p16-water42-crosschunk.png`：树冠下的池塘与跨 chunk 后的水面/沙岸连续，无断块。
- **缓存命中重连**：强制关闭客户端后服务端同一 tick `disconnect conn_id=1` → `despawn player conn_id=1` → `player removal complete removed=1 online=0`；重启客户端 `conn_id=2`，`play join chunks sent ... count=441 ... elapsed_ms=72`（共享缓存命中），只有 1 个实体。
- **压缩 `threshold=256` + radius 10**：seed 42，`play join chunks sent ... count=441 ... elapsed_ms=1916`；客户端正常进世界，移动包 `y=75.0, on_ground=true`，无 `DecoderException`、无区块加载超时。
- 客户端日志只有离线模式预期的 authlib/Realms 401；P16 时初始 Join 附近有 `tick lag: 73–79ms > 50ms` 的 warn（ECS 每 tick 编码自检 + 并行生成争 CPU），P16.1 已删除该自检（见下）。
- 真机确认水不是“黑块/空洞”：可见蓝色水面、水面高度统一为 63、沙岸贴合水面；树没有悬空/穿水，跨 chunk 树冠连续。

### P16.1 真机（删除 ECS 区块自检）

- **默认 seed `123456789`、view_distance=10、threshold=-1**：日志中 `ready to join` **1 条**、`chunk data (...)` 脚手架 **0 条**、`tick lag` **0 条**；`play join chunks sent ... count=441 ... elapsed_ms=442`、`play join sent ... view_sent=441`；移动包 `y=73.0, on_ground=true`；客户端无 `Timed out while waiting for the client to load chunks`、无 `DecoderException`。
- 跨区块：按住 W 从 spawn 向西走到 `x≈359.9`，`play view move ... center=(22,23) radius=10 add=21 remove=21 sent_total=441`，地形/树连续无超时；断线同一 tick `player removal complete removed=1 online=0`。
- **compression_threshold=256 + radius 10（默认 seed）**：`ready to join` 1 条、脚手架 0 条、`tick lag` 0 条；`play join chunks sent ... count=441 ... elapsed_ms=1709`；客户端正常进世界、`y=73.0, on_ground=true`，断线 `online=0`。
- 对比 P16：同样 441 块无压缩 496–558ms → 442ms，压缩 1916ms → 1709ms；tick lag 从 73–79ms（压缩曾 315ms）降为 0 条，日志从 441 行/登录降为 1 行/登录。


### P17 真机（单人挖/放 + 服务端权威 + 重启不丢；脚本客户端直连真服务端）

- **默认 seed `123456789`、view_distance=10、threshold=-1**（真实 `mc-server` 二进制，脚本客户端走完整握手/配置/Play）：
  Join 441 块 → 移动到出生点 → 挖脚下草方块（`Player Action 0x29 finish seq=11`）→ 服务端回 `BlockUpdate(air) + Ack(11)`；
  点下方泥土顶面放石头（`Use Item On 0x42 seq=12`）→ 回 `BlockUpdate(stone=1) + Ack(12)`。
  服务端日志 `play block edit ... pos=(369,72,381) 9->0 seq=11` / `0->1 seq=12`。
- **走远再走回**：向南 11 区块（spawn chunk 被卸载）再北返，每次跨区块 `add=21 remove=21`；
  回到视距后重发的 spawn chunk 解码得目标方块仍是石头（缓存失效 + override 重编路径正常）。
- **重启不丢**：断线当 tick `world saved ... (periodic=false on_disconnect=true)`，存档
  `world/overrides-123456789.dat` 31B（1 条目）；杀进程重启 → 启动日志
  `world loaded dir=world seed=123456789 overrides=1 dirty=0` → 只读重进解码出生 chunk，
  目标仍是石头(1)。
- **compression_threshold=256**：同样全流程通过；`play join chunks sent ... count=441 ... elapsed_ms=1464`；
  BlockUpdate/Ack/跨区块/断线刷盘均正常，无解码错误。
- 原版 26.3 客户端冒烟：**未完成**。本环境两次启动均停在 atlas 加载后、无连接尝试
  （服务端无 accept，客户端 stdout 只有离线 401/Realms 噪声前即停滞；与服务端无关——同期脚本客户端
  正常进服）。Join 路径与 P16.1 逐字节一致（只新增 C2S 分支与可选 mutable 编码路径，无交互时行为不变），
  且脚本客户端已对真服务端验证完整握手/配置/Play/压缩全流程。**P18 已补上**（见下）。

### P18 真机（掉落+拾取+背包；原版 26.3 客户端 + 脚本客户端真服务端）

- **脚本客户端真服务端**（`mc-server` 二进制，默认 seed，view_distance=10，threshold=-1）：
  Join **441 块 330ms**（P17 的 383ms 量级；P18 Join 多 1 个 Content 包，开销可忽略）；
  挖脚下草 → `BlockUpdate(air)+Ack` + `SpawnEntity(id=1000)+SetEntityData(dirt×1)`；
  0.5s 后（delay 10 ticks）`TakeItemEntity(collector=1)` + `RemoveEntities` +
  全量 `SetContainerContent`（dirt 进槽 9）；切手持 1→0；点泥土顶放石头 →
  `BlockUpdate(stone)+Ack` + `SetContainerSlot(36→63)`。
  断线当 tick 存盘（`world saved ... on_disconnect=true`），`player-Smoke18-*.dat` 30B；
  杀进程重启 → `world loaded ... overrides=1`，重进 Join Content 即 63 石头+1 泥土，
  世界石头仍在。压缩链路未变（P17 已覆盖），本轮 e2e 跑明文。
- **原版 26.3 客户端**（首次进服成功，P17 曾卡 atlas）：
  `enter_play ... view_chunks=441` → `play join chunks sent ... count=441 elapsed_ms=304`
  → `play join sent ... view_sent=441`；客户端渲染 chunk（Chunk Sections 扩容日志），
  无 `DecoderException`、无 `Timed out while waiting for the client to load chunks`；
  站稳 `y=73.0, on_ground=true`，移动包约 1s 一包、KeepAlive 正常；**P18 Join 新增的
  Content 包被原版接受**（进 Play 链路未破）。
  真人游玩约 3 分钟：挖 17 块（草/泥土 9/10→0）+ 放 12 块石头（0→1），服务端精确扣
  12 石头（64→52，`player-ProbePlayer-*.dat` 21B），不断线、无报错、无 tick lag。
  掉落物拾取的“可见动画”由脚本 e2e 覆盖（真人未做砍树/跟随拾取，留手动复验）。
- 客户端日志只有离线模式预期的 authlib/Realms 401，无区块加载超时/解码错误。

### 动态区块真机（P13）

- 出生后按住 W 约 8 秒（期间合成按键释放异常，实际持续移动更久），玩家从 (369.5,65,381.5) 走到约 (145.5,65,686.3)，跨 chunk 中心 17+ 次。
- 服务端每次 `view move` 均 `add=9 remove=9 sent_total=81`；无 `DecoderException`、无 30s 超时。
- 玩家全程 `y=65.0, on_ground=true`，未再出现 P13 首次真机时的“走远后掉穿世界”（该问题由 0x26 x/z 交换导致，已修复）。
- 菜单打开后空闲 20s+：KeepAlive echo 持续（id=10..12），无 ECS keepalive timeout。

### 本地检查

- `cargo test --workspace`：全部通过（2026-11-27 实跑 **588 passed / 0 failed**；
  P18 当时 215，之后 P18.1–P56 又追加单测与 play_stream / play_actions / play_crops /
  play_all_crops / timer_persist / play_survival / play_recipes / player_visibility /
  fluid / play_tools / socket_ecs_e2e / uuid_identity / gameplay_batch1_e2e /
  infra_batch1_e2e / infra_admin_e2e / workbench_gui_e2e / p56_crafting_e2e / admin_e2e 集成测试）。
  已知 flake：`p27_bonemeal_advances_wheat_and_grows_sapling` 在并行负载下偶发失败一次
  （ticker/骨粉跟踪竞态，测试未改、隔离与复跑全过），多轮全量中出现过 2–3 次，继续观察。
- redb 生产核心真机进程冒烟（2026-11-26）：临时 `server.toml` 设 `world_storage="redb"`、
  独立端口与 world_dir，启动后日志 `redb world opened seed=... / world loaded storage=Redb`
  → `listening` → ticker/keepalive 正常，目录下生成 `state-<seed>.redb` 与 `migration-<seed>.json`，
  无 panic/退出。
- `cargo check --workspace --tests`：0 error。
- `scripts/check_budget.sh`（Windows 用 `C:\Program Files\Git\bin\bash.exe`）：通过（src ≤2000 行软约束）。

## 5. 已知限制 / 下一步

1. ~~**socket 仍未进 ECS（P17 有意为之）**：Play 的 Join/Chunk/动态区块/方块回包实际仍由 net 线程发送；
   权威判定与 socket 写必须在同一线程完成，因为 ECS 没有写通道。~~ **已过时：P52 已按用户批准的方案 B
   全量切换**——`serve()` 只 accept + 交接，Bevy `Update` 非阻塞登记，每连接 reader/writer/logic 三任务由 ECS
   持有，writer 是唯一写者、logic 是唯一 Outbound 生产者；`socket_mode="ecs"` 默认、`net` 紧急回退；
   三条红线（Join 逐字节、`BlockUpdate→Ack` 相邻且 Ack 不广播、视距 flush 顺序）由 e2e 守住。详见 §5.34 与
   `docs/socket-ecs-p52.md`。**真机 ECS vs net 对比与慢连接 RSS 仍待用户执行**。不要恢复 P16.1 删除的全量生成脚手架。
2. **在线数/连接语义**：ECS 玩家实体已有 `PlayerConnId`，Disconnect 在下一 tick 清理，timeout 与 Disconnect 汇入唯一删除点；同 addr 快速重连由 conn_id 区分。P51 起 UUID 已稳定且后台可按 uuid 定位，但**仍未按 UUID 去重**（同 UUID 多开仍会有多个实体），也未有登录阶段踢掉旧连接的策略。
3. **初始 441 块仍是单批**：P17 真机 debug 下缓存命中 38ms（无压缩）、1464ms（threshold=256 新进程），未触发 5s 阈值，因此没有拆 64 块 + 50ms。若未来弱机器/更大视距（clamp 上限 10 已封顶）或高延迟网络出现客户端超时，再把 `send_join_sequence` 改为每批 64 块、批间 sleep（每批 BatchStart/Finished 成对，PositionSync 最后）。
4. **（历史记录，已过时）存档是自有稀疏格式，不是 Anvil**：P38 起默认 redb，`world_storage="legacy"`
   仍可用旧稀疏档；**用户已明确不做 Anvil 兼容**，以下的 Anvil 补齐方案不再是计划项。
   `world/overrides-<seed>.dat` 只存与基底不同的方块
   （魔数 `P17W`/版本/seed/条数/条目 x,y,z,id），无 Region 文件头、无 Chunk NBT（Sections blockstates/biomes、
   Heightmaps、block_entities）、无压缩、无旧扇区回收。换 seed 靠文件名隔离（旧文件保留）。
   下轮补真 Anvil 时：读 `r.<rx>.<rz>.mca`（Region 头 + zlib NBT），写 Sections 的 block_states/biomes
   palette + MOTION_BLOCKING 高度图 + 空 block_entities；自有格式文件届时做一次性迁移或废弃。
   `save/load.rs` 的旧 `Chunk` 占位格式未动，与本存档无关。
5. **放置按手持映射**：`Set Held Item 0x36` 已按 Short 解析切手持
   （`Set Creative Mode Slot 0x39` 仍忽略，data component 需注册表驱动解码）；
   放置材料 = 手持物品映射（stone/dirt/sand/oak_log/cobblestone→对应方块，
   树苗/小麦种子走种植专属路径）+ 成功扣 1，
   空手/无方块映射（如煤/铁/木棍/小麦）只 ack 不落子（P18.3 去掉了 P17 石头回退；
   圆石映射缺失曾导致客户端预测幽灵块，后已补齐，见 §5.22）。
   **已过时补充：P63 木板幽灵块修 + P64 通用同名口径（1129 对同名物品↔方块，一次全驱动；
   拒绝 air/wheat；红石粉→线等别名仍只 ack，煤矿石可放仍掉矿，见 §5.53–§5.54）。**
   新背包开局送 64 石头（后续生存模式/创造背包替换）。
   创造/生存都按即时破坏处理（生存按住挖会触发两次：start 已破坏，
   finish 命中空气回滚重发空气，无副作用）。
6. **跨区块仍是即时整批**：单轴 `2r+1` 块、斜跨最多 `4r+1` 块一次写完，没有每 tick pending 队列/发送限流；r=10 时单次最多 41 块，真机未出现写阻塞或超时。
6. **地形/水/树仍是最小实现**：
   - 水是静态 source 方块（water=89，level 0），没有流向/水位更新/游泳物理；`fluid_count` 只统计 water；默认 seed 视距内没有水面（P14 高度分布均值 ~76，只有约 0.2% 列 <63），水景需要 `seed=42` 或 `-987654321`。
   - 洞穴按 4×4×4 格采样（省 CPU），形状偏方块化；**P17 起玩家可挖到洞穴**，已点亮 section 内的洞穴仍会得到 15 级天空光（偏亮；挖掘后重算光照起点只看最低地形高度，未做泛光）。
   - 每 chunk 单一 biome，chunk 边界可能有草色/树叶色硬切；出生 chunk 强制 forest/plains。没有 4×4×4 多 biome、雪原/河流/结构。
   - 树是确定性 oak 小树（无 sapling/树叶 decay/随机高度分布），出生点 4 格内无树叶；树密度 forest ~1/10、plains ~1/40，beach/ocean 不长树。
   - 沙滩/水下顶层 4 格沙是硬编码（h≤65），陡坡会露出石头/沙层侧面；没有 gravel/sandstone 过渡。
   - 矿物只有 coal/iron，只在 stone 中替换；没有铜/金/红石/钻石，也没有矿洞光照。
   - **已过时补充：P44–P46 worldgen v1 冻结/v2 多 biome·洞穴·流动水·游泳·遗迹已合入（见 §5.29），本条“最小实现”描述仅保留 P44 前历史。**
7. **压缩只有阈值可配**：zlib level 固定 6；没有压缩统计/限流；`threshold=0` 会让所有包压缩（仅单测覆盖，未做真机）。
8. ~~`mc-registry` 的 216 项占位表仍是旧数据~~ **已过时，见第 14 条**：数据驱动 P0–P4
   已用 `data/777/*.json` 生成 1286 方块 / 1658 物品 / 161 实体 / 全量包 ID 表，
   真实 ID 单一数据源，假 ID 已全部替换。
9. ~~多人同步缺失~~ **方块/掉落同步已由第 17 条 P21 `BroadcastHub` 取代**：
   BlockUpdate / Spawn / Data / Remove / TakeItem 会 fan-out 给视距内其它连接（Ack 只回操作者）。
   **仍缺**：~~挖掘动画 `Set Block Destroy Stage 0x05`~~ **已由 §5.31 P47 补齐**（玩家实体互见已由 §5.30 P43 补齐）、
   大视距广播风暴限流（A3 默认关待真机双开确认）、两人同屏真机复验。
10. **P18 剩余（生存完整版）**：~~窗口点击整理（ClickContainer 只忽略，整理留后续）~~ **已过时：P18.1 已实现
    PICKUP/SWAP/QUICK_MOVE（仅整箱 SHIFT 整理未做）**；
   ~~工具等级/精准采集（掉落无视工具，TODO）~~ **已由 §5.31 P47 补齐（档位/矿门槛/时运/精准采集）**；经验球（entity 50，已由 §5.26 实现）；
   创造/生存模式切换（已由 §5.31 实现 per-conn 模式）；~~背包键为用户名（离线 uuid 随机，
   在线模式落地后切回 uuid，）~~ **已由 §5.35 P51 改为稳定 UUID 主键 + 用户名镜像**；~~实体 UUID 为 id 派生（非随机，
   客户端仅 warn）~~ **已由 §5.35 P51 改为玩家稳定 UUID**；掉落落地高度重算已实现（`ItemEntity.support` 记录支撑坐标，
   `tick_drops` 每 tick 检测悬空并重算 `rest_y`）。
11. **P18.2 掉落修复待真机测试**：本轮修了四处（见 §3 掉落/实体/背包）：
    - Spawn 带真实初速、删除每 50ms `TeleportEntitySync`(0x23) → 验证不再原地蹦跶、
      抛物线/落地与原版一致、拾取仍正常；
    - `spawn_drops` 删除 `drop_in_view` 门禁 + `drop_rest_y` 从被挖方块向下找支撑
      → 验证走远挖地表/树下/地下方块都稳定掉落且落在挖掘点附近；
    - `decide_dig` 的 START_DIG(0) 只 ack、仅 STOP(3) 破坏（旧代码把 ABORT(2) 当完成，松开即碎；已按 jar 枚举修正 1/2/3）
      → 验证原版破坏进度动画正常完成并触发 FINISH_DIG（脚本 e2e 已覆盖，真机未验）。
    脚本端到端已全部通过（含模拟原版逐步走远→START→FINISH 全流程）；**原版 26.3 真机复验待做（P66 真进服 bot smoke/drag/fall 已 PASS live，见 §5.55，可视为服务端侧复验；客户端手感仍待用户抽查）**。
    另：走远会瞬时补发大量区块（radius=10 跨 23 区块约 1035 包/~20MB），掉落 Spawn 排在
    后面，若真机感觉“走远后没掉落”需先确认是延迟还是丢失；必要时给跨区块批次加节流。
    **已实现跨区块批次节流（`login_route.rs`）**：移动包只把目标中心记进
    `PendingViewMove`（走回原中心直接作废），80ms 窗口到期或累计 6 次跨越才一次性发
    SetCenterChunk + UnloadChunk + ChunkBatch；`ChunkView::plan` 只在 flush 时调用，
    add/remove 是「旧完整视距 → 新完整视距」的净差，`sent` 与实际发包严格一致，
    客户端始终持有完整 `(2r+1)²` 视距（满足 3×3 邻居要求）。挖掘/放置前强制 flush，
    避免旧中心误判并保证 Spawn/BlockUpdate 排在区块包之后；50ms 读超时兜底保证玩家
    停住后仍会 flush。新增单测 + e2e（连续跨 3 区块合并为一批），`cargo test --workspace`
    与 `cargo check --workspace --tests` 全绿；真机感知延迟仍待复验。
12. **P18.3 落地高度重算**：`ItemEntity` 新增 `support: Option<(x,y,z)>`（支撑方块坐标），
    `ItemEntities::find_unsupported` / `resume_fall` 纯逻辑 + `tick_drops` 接入世界查询；
    支撑被挖空则重算 `rest_y` 并恢复下落。单测 + e2e 覆盖（挖掉掉落物脚下泥土验证重算）。
    TODO(真机)：挖掉掉落物下方方块时观察是否平滑落到新支撑面。
13. **R1 多连接重复 tick（已修）**：多连接共享 `Arc<DropState>` 曾导致每连接都调
    `items.tick()` → N 连接 = N 倍速物理。现由 `serve()` 启动**唯一**独立 `std::thread`
    ticker（50ms，`DropState::start_global_tick`），`physics_tick()` 在同一把 items 写锁内
    做支撑重算 + `items.tick()` + `tick_count++`；各连接 `tick_drops` 只做拾取/视距同步，
    绝不 tick。`MutableWorld::set_if` CAS 让 `decide_dig` 原子化，两连接同挖一格只一份掉落。
    测试：`drop_state` 单测（tick_count/支撑）、`set_if` CAS 单测、并发挖掘单测、
    `two_connections_share_one_global_drop_physics_tick` 双连接 e2e（700ms 内 tick 增量 ≈14
    而非 28，拾取延迟不被加速）。剩余：ticker 线程无显式停止句柄（进程生命周期），
    仅配置 drops 不配 mutable_world 不启动（main/测试均同时配置）。
    另附待真机测试清单 T1–T13（初速/弹跳/拾取/START-FINISH/走远/树下/换列/合并/双开/
    视距回返）见本轮审查报告；脚本 e2e 只验服务端状态，不能替代真机观察。
14. **数据驱动 P0/P1（已完成，见 `docs/data-driven-plan.md`）**：`data/manifest.json` +
    `data/777/{packets,blocks,items,entities,properties}.json`（精简表）+ `data/777/full/` 原资产
    （来源/SHA 见 `SOURCE.md`，共 ~9.4MB）；`mc-registry/build.rs` 从 JSON 生成 1286 方块 /
    1658 物品 / 161 实体 / 全量包 ID 表，**替换 216 项连续假 ID**；29 个真机实测 ID
    构建期断言 + 6 个集成校验测试。新增 `item_id`/`entity_id`/`packet_id` API，旧 API 不变。
    P2/P3 已完成：`mc-world` 的 10 方块 / 9 物品 ID、`mc-protocol` 的全部包 ID 与
    `ITEM_ENTITY_TYPE_ID` 均改为编译期从生成表查得（各自 const `registry_id` / `packet_id`
    线性查找，缺失即编译期 panic，不静默回退）；`0x23` 常量改名
    `PLAY_ENTITY_POSITION_SYNC_S2C_ID`（兼容别名已删、全仓库引用已更新）；36 个抓包 bin
    迁至 `data/777/{vanilla_config,login_play.bin,player_position_sync.bin,update_tags.bin}`，
    `include_bytes!` 改走 workspace 相对路径。抓包 fixture 逐字节测试全部通过。
    真实 ID 现在只有一份数据源（`data/777/*.json`）；新增方块/物品只需改 JSON 并重编译。
    **P4 已完成（2026-11-25）**：升级流程已文档化到 `docs/data-driven.md`（下载+SHA 校验 →
    精简表取 `default_state_id` → 更新 manifest → `cargo build` 重跑 codegen → 手改 `mc-protocol`
    包体布局 → fixture 回归：LoginPlay/PositionSync 逐字节、UpdateTags 抓包解码比对），
    版本 ↔ protocol ↔ data_version ↔ 数据目录映射见 `VERSION.md`，
    `ARCHITECTURE.md` §4 已改为「已实现」现状。**待真机 T1–T13 仍未做**（清单索引见本文件 §5 第 13 条，
    原始审查报告未入仓库；脚本 e2e 只验服务端状态，不能替代客户端观察）。
15. **架构加固（真机不可测期间完成）**：
    - `data/manifest.json` 新增 `vanilla_config` 有序索引（32 个 registry bin + update_tags），
      `mc-protocol/build.rs` 编译期据此生成两个公开符号（`VANILLA_CONFIG_REGISTRY_BODIES_777` /
      `VANILLA_CONFIG_UPDATE_TAGS_BODY_777`，名字/类型/顺序不变），源码不再写死文件名与数量；
      条目数≠32 / 重名 / 路径穿越 / 文件缺失均编译期失败。`vanilla_blocks()` 的 grass_block
      历史假值 2 修正为真实 9（无调用方）。
    - `DropState::stop_global_tick()`：每代独立 `Arc<AtomicBool>` 停止标志（start/stop 共用锁），
      stop 后 ticker 至多再等一个节拍即退出且不多跑一次 tick；restart 后 `tick_count` 不重置、
      从原计数继续。生产 `serve()` 不调用停止，仅供生命周期管理/测试。单测验证 start→stop→restart。
    - R4/R7 补服务端可验证回归护栏（**非真机验证**）：`items.rs` 单测证明水平漂移跨列后
      `resume_fall` 的 support x/z 保持原列；`play_stream.rs` e2e 证明掉落物出视距收到 Remove、
      回返后收到**同 entity_id 的 Spawn**（不是只发位置包）。三处均注明 T1–T13 仍需人工确认。
    - 真机不可测期间未改发包行为；上述断言全部是服务端状态级/包流级验证。
16. **P19 Q 扔物（已合入 main，未真机）**：`play_block.rs` 新增
    `PLAYER_ACTION_DROP_ALL_ITEMS=4`/`DROP_ITEM=5`（与 jar ordinal 一致，单测断言）；
    `play_entity.rs` 新增 `CLICK_THROW=4`；`inventory.rs` 新增 `throw_held`/`throw_from_slot`
   （含单测：单扔/整扔/清空、button 语义、光标非空无操作、越界拒绝）；
    `login_route/{mod.rs,drop_sync.rs}` 新增 `spawn_thrown_items`/`handle_throw_action` + 两处接线
    （PlayerAction 4/5 恒回 Ack；ContainerClick THROW 全量同步 + 刷盘）。
    `play_stream.rs` 新增 3 个 e2e（单扔→整扔、空手只 ack、容器 THROW 含光标无操作）。
    遗留 TODO：原版真机复验（Q/背包 Q 手感、扔出物抛物线/落地/拾取、空手 Q 不断连）；
    创造模式/副手/死亡掉落未做。扔出方向已按视角偏置见第 21 条 P28（本条当时的“落在脚下”已过时）。
17. **P21 多人同服可见（已合入 main，未真机）**：新增全服共享 `BroadcastHub`
    （`crates/mc-network/src/broadcast.rs`，`conn_id → 发送端 + 位置/视距快照`）；
    A 的权威判定线程把 `BlockUpdate` / 掉落 `Spawn`+`Data` / `Remove` / `TakeItem`
    按原始包体投递给视距内其它连接的无界队列，各连接 `play_loop` 在 tick 间隙
    （50ms 读超时分支 + 包处理节拍）排空自己队列写入自己 socket。
    - 范围：方块挖/放 `BlockUpdate` + `Ack`（`Ack` 只回操作者本人，客户端序列预测
      是 per-connection 的，广播 `Ack` 会错位对端预测）；掉落 `Spawn`/`Data`/
      `Remove`/`TakeItem`；拾取后即时向视距内其它连接补 `TakeItem` + `Remove`
      （despawn/出视距仍走各连接 `tick_drops` 差集兜底）。
      不同步：挖掘动画 `Set Block Destroy Stage 0x05`；玩家实体互相可见
      （已有 `PlayerConnId` 实体但无位置广播，保持不动）。
    - 并发：`decide_dig` 的 `set_if` CAS 语义不变；锁粒度最小——单把
      `RwLock<HashMap>` 只做注册/注销/位置更新与接收集快照，广播先在读锁内拷贝
      发送端、丢锁后再 `try_send`（无界队列，永不阻塞判定线程）；`update_pos`
      只改本连接条目。断开时 `enter_play_with_options` 退出路径与 `Disconnect`
      同点 `unregister`（注册在 Join 序列完成后，保证接收方已持有完整视距），不留幽灵通道。
      视距用接收方 `last_pos` + `radius`（切比雪夫，与 `ChunkView` 同口径），
      每个移动包后更新，跨区块移动后广播集自然跟随，无需等节流 flush。
    - 接收方 `known` 集按对端逐个维护（`Spawn` 前 mark、`Remove` 后 unmark），
      避免接收方 tick 重复补发/重复清理；与接收方自发包的竞态窗口内最多产生
      无害重复（客户端忽略未知实体 Remove），e2e 断言均容忍重复包、但对 `Ack`
      严格零容忍。`hub=None`（旧入口/旧单测）行为与旧版逐字节一致。
    - 测试：`broadcast.rs` 单测（视距过滤/位置更新移动广播集/注销清通道）+
      `play_stream.rs` 新增 3 个 e2e（A 挖/放 B 收 `BlockUpdate` 且无 `Ack`；
      A 扔 B 收同 entity `Spawn`、A 拾取 B 收 `TakeItem`+`Remove`；
      断开一端 hub 条目清除、另一端照常挖放）。旧 20 项一个字未动，全绿。
    - 遗留 TODO：玩家实体互见已由 §5.30 P43 补齐；挖掘动画 0x05 已由 §5.73 P84
      补齐（START→0 / ABORT・STOP→255 / 换目标旧格 255 / 断线 255，只扇视距内）；
      大视距（radius=10）广播风暴限流/合并（当前每变更即时广播，高频挖放 +
      多人同视距时包量线性增长）；真机两人同屏复验。
18. **P22 种子种植（已合入 main，未真机）**：手持 `wheat_seeds`（物品 1065，
    `data/777/items.json`）对草方块/泥土**顶面**（face=1）右键 → 上方空气格落
    0 阶段小麦（blockstate **6867**，`data/777/blocks.json` 的 `wheat.default_state_id`；
    age N = 6867+N，`data/777/full/blocks.json` 的 wheat `states` 数组按 age 升序
    `id: 6867..=6874`，实现只从 JSON 取 base，偏移即数据顺序本身；单测断言
    base=6867 与逐 age 映射防漂移）→ 扣 1 种子 + 单槽同步 + 刷盘 → `BlockUpdate`
    经 P21 hub fan-out（种植路径复用 `apply_block_outcome`）。
    生长走**全服唯一 50ms ticker**（`DropState::physics_tick` 内 `tick_crops`，
    与掉落物理同节拍；连接侧 `tick_drops` 绝不碰作物，P18.1 R1 不重犯）：
    阶段 = `(now - planted) / 1200`（**固定 60s/阶段**，满 7 阶段约 7 分钟成熟），
    到阶段即 `MutableWorld::set`（override+dirty+刷盘）+ 缓存失效 + hub 广播
    `BlockUpdate`（`except=u64::MAX`，视距内全体都收）；方块已不是预期旧阶段
    （被挖/被改）则静默摘除。挖小麦走通用挖掘 + 掉落表新增两臂：
    成熟（age=7）掉小麦（1066）×1 + 种子 1~2（hash 最低位决定），未熟只掉 1 种子；
    拾取/背包链路复用 P18。挖掉时挖掘路径显式 `uproot_crop`，ticker 懒摘除是兜底；
    `serve` 在 world+drops+hub/cache 齐备时注入 hub/cache 并 `adopt_existing_crops`
    把存量小麦重新纳入跟踪（**从重启时刻重计时**，与 Anvil 的差距见下）。
    - **与原版差异（有意 MVP，后续再补，均已记 TODO）**：无需耕地（直接种在草/泥土上，
      无 farmland 方块、无锄头）；无水源/光照加速；固定时长生长（原版随机 tick）；
      ~~重启后存量作物重计时（不持久化 planted）~~ **已由 §5.27 P39 修正（redb 模式续算，
      legacy 模式仍重计时）**；小麦是非地形弱方块——`heights`
      （地形顶）不变、天空光起点不变，但 `motion_heights` 随麦顶 +1（与水/树叶同口径，
      高度图含麦顶，客户端渲染/高度一致）；`drop_rest_y` 把小麦当支撑（掉落物可停在麦顶）。
    - 测试：`drops` 单测（成熟/未熟掉落、两分支覆盖、种子不可放置）+ `lib` 单测
      （base/逐 age/钳制）+ `block_edit` 单测（顶面种下/motion+1/6 种拒绝）+
      `drop_state` 单测（ticker 推进/摘除/重启认领）+ `play_stream.rs` 新增 1 个 e2e
      （种下→BlockUpdate 6867→扣种子；真实生长 6868..=6874；挖成熟→掉小麦+种子→
      拾取入库；阶段间隔经 `set_stage_ticks(10)` 调小，生产 1200 不变）。
      旧 23 项一个字未动，全绿。遗留 TODO：原版真机复验（种植手感/生长可见/收割拾取）；
      水源/光照加速、作物被水破坏、生长跨重启精确计时（持久化 planted）；
       耕地+锄头+骨粉与挖土连带已由第 20 条 P27 补齐（本条当时 TODO 已过时）。
19. **P26 树苗长成橡树（已合入 main，未真机）**：`mc-world::sapling_oak_blocks`
    （trunk 在前、leaves 在后，复刻 `worldgen::write_tree` 冠形：top-2/top-1 去角 5×5、
    top 3×3、top+1 十字；干高固定 4 = 世界生成 4~6 的缩小版下限，57 格）+
    `DropState::tick_saplings`（全服唯一 50ms ticker 内，连接侧绝不推进）+
    `plant_sapling`/`uproot_sapling`/`sapling_count`/`set_sapling_ticks`/
    `adopt_existing_saplings`（`serve` 在 `adopt_existing_crops` 后调用）。
    种下经 `decide_plant` 同路径（P23 已有），落子成功即 `plant_sapling` 登记；
    到期（生产 `SAPLING_GROW_TICKS=7200` ≈ 6min，5~10min 区间内）树苗格恒变原木、
    其余 56 格只在空气时放（被占跳过，不覆盖玩家建筑），多格变更逐格
    `MutableWorld::set` + 受影响 chunk 失效 + hub 广播（`except=u64::MAX`，全体视距内都收）。
    树苗被挖/所在土被挖即 `uproot_sapling`（挖掘路径显式摘除 + ticker 懒摘除兜底，
    土壤检查是与小麦不同的新增条件）；生长跨重启与小麦同口径（`adopt_existing_saplings`
    从重启动时刻重计时，不持久化 planted）。
    - **跟踪结构二选一**：另起 `saplings: (x,y,z)→planted_tick` 同构 map，不复用 `crops`。
      作物是多阶段 age 推进（`planted/stage` + `stage_ticks`），树苗是单次到期替换为多格树
      （`planted` + `sapling_ticks`）；计时、落子（单格 vs 57 格广播）、摘除条件
      （树苗多查土壤）语义完全不同，共用一表只会把两种间隔/阶段耦合在一起。
    - **与原版差异（有意 MVP）**：固定时长生长（原版随机 tick + 生长阶段）；
      无光照/空间校验（原版要亮度≥9 + 上方净空/横向空间，夜间不长、遮挡不长，
      本轮只要土壤是草/泥土、目标格空气就放，被占只跳过该格）；
      无树叶 decay/苹果掉落（树叶只走通用挖掘掉落表）；无骨粉催熟
       （均为 P26 当时状态；P27 已补骨粉与 decay，见第 20 条）；
      生长 planted 已由 §5.27 P39 持久化；大树/白桦/变种仍不做（P37 已补其它树种材质，
      但仍是 P26 小树形）。
    - 测试：`lib` 单测（形状确定性/57 格/去角/十字/平移）+ `drop_state` 单测
      （到期长树/被占跳过/挖苗取消/挖土取消/重启认领）+ `play_actions.rs` 新增 1 个 e2e
      （种树苗→BlockUpdate 30→扣苗；调小 `set_sapling_ticks(10)` 后出现 log 140 +
      leaves 294；挖树干→BlockUpdate 0 + Ack + Spawn/Data 掉 log 163）。
      旧 25 项（play_stream 17 + play_actions 8）一个字未动，全绿。
      遗留 TODO：原版真机复验（种植手感/生长可见/砍树拾取）；光照/净空校验；
      大树/多变种；树叶 decay/苹果；生长跨重启精确计时。
20. **P27 种田闭环（已合入 main，未真机）**：锄头耕地 + 耕地加速 + 骨粉催熟 + 树叶 decay。
    - **获得途径（P40 已有 2×2 玩家合成，但锄头/骨粉/苹果无配方，仍走管理面板 `/api/give` 领取；
      本条当时的“无合成系统”已过时，见 §5.28；
      `resolve_item` 本就接受短名/全名，无需改 admin 代码；
      e2e `admin_give_farming_kit_hoe_bonemeal_apple` 覆盖）**：
      锄头（7 系任一：wooden/stone/copper/golden/iron/diamond/netherite_hoe，
      `is_hoe_item`）→ 耕地；骨粉（bone_meal 1215）→ 催熟；
      苹果（apple 1007）→ 仅 decay 掉落，不可领取种植。种子仍是草方块 1/8 掉落。
    - **耕地**：手持任意锄头对草/泥土顶面右键 → 被点格变耕地（`FARMLAND_BLOCK_ID=6875`，
      `data/777/blocks.json` 的 `farmland.default_state_id`，只用干燥默认态），
      `decide_till`（face=1/土壤/y/视距/距离与种植同口径，上方有作物也不拦）；
      不扣锄头（无耐久系统）。种/挖走 P21 广播三步（`set` + 缓存失效 + hub）。
      耕地挖掉落泥土×1（`drops_for_block` 新增臂，旧表不动）；耕地计入地形高度
      （`is_terrain` += farmland，耕后高度图/天空光不变）。
    - **耕地加速**：`decide_plant` 土壤检查改为 `is_crop_soil`（草/泥土/耕地）；
      `tick_crops` 每拍现查脚下土壤——仍是耕地 interval 减半（`stage_ticks/2`），
      否则普通速度（只前进不回退；耕地被挖/被换后自动回落）。树苗土壤检查同步放宽。
    - **骨粉**：手持骨粉右键小麦本身（任意 face）→ `decide_bonemeal` 按
      `bonemeal_advance`（确定性 1~2，同位点恒定）推进并钳制到成熟，扣 1，
      `apply_bonemeal_crop` 同步跟踪（ticker 从此继续，不跳变）；
      已熟 → Noop 重发 + Ack（不扣）；右键树苗 → `grow_sapling_now` 立即长成
      （与 ticker 到期同函数：土壤须草/泥土/耕地，P26 形状复用，扣 1；
      土壤不行则重发 + Ack、不扣）；点其它方块 → Noop。
    - **树叶 decay**：原木被挖时 `schedule_leaf_decay_around` 登记周围 3³ 格内树叶
      （`or_insert` 不续命）；`tick_leaves` 随全局 ticker 推进（连接侧绝不碰）：
      已非树叶/3 格内有原木 → 取消观察；登记满 `LEAF_DECAY_TICKS=100`（约 5s）
      → 设空气 + `leaf_decay_drops`（徒手表 + 独立 hash 1/200 苹果）生成实体
      + 缓存失效 + hub 广播（掉落靠各连接 `tick_drops` 视距补发自动同步，
      ticker 内无 socket）。自然树天然有支撑，无需全世界扫描（与 Anvil 的差距外，
      这是本轮最大简化，见下）。
    - **挖掘连带（P27 顺手补的 P22/P26 悬空洞）**：土壤（草/泥土/耕地）被挖，
      其上方小麦/树苗一起 pop（BlockChange 追加 + 掉落 + 摘除跟踪，广播一次下发）；
      原木被挖登记 decay 观察。之前版本挖土只摘跟踪、作物块悬空。
    - **与原版差异（有意 MVP，均记 TODO）**：固定时长生长（原版随机 tick）；
      无水源/光照/水分加速（耕地只有干燥一态，无踩回、无水合）；
      锄头/骨粉无合成配方（P40 配方表未含）、无掉落来源（管理面板发）；骨粉对草地无长草/长花效果；
      decay 是到原木直接距离 ≤3（原版树叶 distance 属性逐格传播 7 格）且延迟固定 5s；
      decay 苹果率 1/200（原版橡树叶一致量级）但徒手挖树叶不掉苹果（旧单测锁定）；
      ~~无饥饿/进食~~ **已由 P40 实现（§5.28）**；~~生长 planted 与 decay scheduled 均不持久化~~
      **已由 §5.27 P39 修正（redb 模式跨重启续算）**；树苗可种在耕地上（原版不行，P27 简化）。
    - 测试：`drops` 单测（ID/hoe 表/耕地掉泥/骨粉 1~2 双分支/decay 苹果臂存在且前缀=徒手表）+
      `lib` 单测（farmland=6875/土壤集合/半径 3）+ `mutable` 单测（耕后高度图不动）+
      `block_edit` 单测（耕地/骨粉小麦推进钳制/成熟 noop/树苗路由/拒绝臂）+
      `drop_state` 单测（耕地双倍速+换土回落不回退/骨粉同步/decay 孤叶消失+有支撑保留+
      掉落成实体）+ `play_actions.rs` 追加 3 个 e2e（耕种加速对照/骨粉催熟+催树/
      砍树干后孤叶 decay 广播+掉落）+ `admin_e2e.rs` 追加 1 个（give 三件套）。
      旧 25 项（play_stream 17 + play_actions 8）与旧 admin e2e 一字未动，全绿。
      遗留 TODO：原版真机复验（耕地手感/催熟手感/decay 可见性/苹果拾取）；
      踩耕地还原、水合加速、骨粉长草、decay 跨重启持久化。
21. **P28 Q 扔按视角飞（已合入 main，未真机）**：
    - **旋转包结论**：777 旋转包一直存在且包体已知——C2S `move_player_pos_rot`(0x1F) 与
      `move_player_rot`(0x20)，ID 来自 `data/777/packets.json` 生成表（`packet_id("serverbound.play",
      "move_player_pos_rot"/"move_player_rot")`，编译期断言 `0x1F`/`0x20`，
      见 `play_sync.rs::c2s_movement_ids_are_0x1e_to_0x21_not_keepalive` 单测；与
      `docs/packet-map-777.md` §4 的 minecraft.wiki Play serverbound 表 4 行一致：
      0x1E Pos / 0x1F PosRot / 0x20 Rot / 0x21 StatusOnly）。之前不是包未知，
      而是 `play_loop` 把 `Rot` 归入 `_` 忽略、只用 `Pos`/`PosRot` 更新 `last_pos`，
      yaw/pitch 从未存过——所以 P19 扔出物只能掉在脚下。本轮把该分支接上，
      无需抓包，不走"按最后移动方向"降级。
    - **改动**：`play_loop` 新增 `last_look: (f32, f32)`（PosRot/Rot 更新，Pos/Flags 保持，
      初始 `(0,0)` 平视 +Z；断线即丢，随连接生命期，无需清理）；`spawn_thrown_items`/
      `handle_throw_action` 加 `look` 参（两处接线：PlayerAction Q 与 ContainerClick THROW）。
      生成点 = 眼高（feet + `EYE_HEIGHT` 1.62）+ 朝向×0.15 格（P28 初版 0.5 格是从脸前
      半空"弹"出来，真机反馈手感不对；原版就是从眼位扔出，P28.2 收回头上）；
      初速 = 朝向×0.06 + 纵向基线 0.1（初版 0.25 上扬太陡，同原因降到 0.1）。
      拾取/合并/广播/数量语义全不动（`spawn_with_velocity` 新实体才带定向初速，
      被合并吸收的不改既有速度；空手 Q/光标非空 THROW 仍只回包不落子）。
      手扔拾取延迟 40 ticks（P28.1，原版 q-drop 口径；挖掘掉落仍 10）。
    - **与原版差异（有意）**：原版 Q 扔初速约 0.3（眼位前方、飞数格），本服取 0.06 是因为
      半径 1.5——0.3 会飞出自捡半径，导致旧 e2e
      `broadcast_thrown_drop_spawns_for_viewer_and_pickup_removes`（A 原地不动等拾取）
      失败。轻掷落点在面前 ~1 格，站立 2s（手扔延迟）后可自捡；方向性由 0.15 格前置 + 非零初速体现。
      TODO：自扔暂不可捡（对齐原版手感）后，可把 `THROW_SPEED` 恢复到 0.3 量级；
      空手 Q、背包开屏 Q（button 0/1、光标非空无操作）数量语义未动；真机复验扔手感/抛物线/落点。
    - 测试：`drop_sync` 单测（四正向 + 垂直 + 45° 边界、`look_dir` 单位长；平扔初速口径；
      400 ticks 物理仿真落点仍在自捡半径内）+ `items` 单测（显式初速保留/合并语义；
      手扔 40 拍延迟回归）+
      `play_actions.rs` 只追加 1 个 e2e（PosRot yaw=-90 → Spawn x+0.15/眼高、vel≈(0.06,0.1,0)）。
      旧 26 项（play_stream 17 + play_actions 9）一个字未动，全绿。

22. **圆石放置映射补齐**：`block_for_item` 与 `PLACEABLE_BLOCK_IDS` 双双漏了圆石，
    手持圆石右键只 ack（延续 P18.3 规则），客户端却预测落块+扣数，
    随后被服务端纠正——看起来放下一瞬间消失、数还少了（管理页默认发放即圆石，必现）。
    补 `ITEM_COBBLESTONE→COBBLESTONE_BLOCK_ID(14)` + 白名单 + 挖返还；
    回归 e2e `placed_cobblestone_stays_and_dig_returns_cobble`。
    现存可获得方块映射已审计齐全（不可放的煤/铁/木棍/小麦保持只 ack，符合原版）。

23. **Join 选中槽同步（S2C `set_held_slot` 0x6B）**：服务端 `selected` 随存档恢复，
    但客户端重进默认选中 0 格、之前从不同步——造成你看着选了圆石（1 格），
    服务端却从钻石格（4 格）扔，Q 扔错格/放错材料。现 Join 时 selected≠0 则发
    S2C 0x6B（VarInt 0..=8；ID 见 `data/777/packets.json` 生成表，
    C2S Short vs S2C VarInt 区别见 jar 注释；新背包 selected=0 不发包，零包序影响）。
    回归 e2e `rejoin_syncs_selected_held_slot`（切 3 格→断线→重进收到 0x6B=3）。
    真机待验：重进后选中与下线前一致。

24. **P33 多作物种植（已完成并合入，`p33-multi-crop`）**：新增 `mc-world/src/crops.rs`
    通用作物表 `CropSpec`（种子 item / 方块 base / max_age / 每阶段 tick / 掉落口径），
    ID 全部编译期从 `data/777` 查表（单测断言防漂移）。新增三种作物：
    **胡萝卜**（carrot 1378，12402–12409，8 阶段，成熟 1~2 + 1/4 再 +1）、
    **马铃薯**（potato 1379，12410–12417，8 阶段，成熟 1~2 + 1/100 毒马铃薯 1381）、
    **甜菜**（beetroot_seeds 1439，16792–16795，4 阶段，成熟 beetroot 1438 + 种子 1~2）。
    全部复用原链路：`decide_plant` → BlockUpdate → 全服唯一 ticker 生长 → 骨粉钳制 →
    挖土连带 pop → 掉落/广播/拾取；耕地减半加速同样生效。
    小麦/树苗/骨粉/树叶 decay/Q 扔/后台/经验球行为不变：`wheat_stage_id`/`wheat_age`
    与旧签名改为委托通用表，`BonemealAction::Wheat` 保留兼容旧测试。
    地狱疣当时未做（需 soul_sand，扩公共土壤集合会影响小麦/树苗）——**已由 P37 用独立
    `Soil::SoulSand` 解决，见下**。
    测试：347 个旧测试一字未改，新增 8 单测 + 3 e2e（`play_crops.rs`），共
    **358 passed / 0 failed**；`p27_bonemeal_advances_wheat_and_grows_sapling`
    在并行负载下偶发竞态失败（未改测试，隔离 8/8 通过），继续观察。

    后续 **P37 全作物 + 模块拆分（`p37-all-crops` / `66ed05f`）** 在此之上补齐：
    - 作物：地狱疣（soul_sand 独立土壤）、西瓜/南瓜梗（成熟邻格落真实瓜/南瓜）、
      甜浆果丛、火把花、猪笼草（上下两格）、可可豆（jungle_log 侧面 face 映射）、
      甘蔗/竹子/仙人掌（新增 Vertical 竖向生长）、其它 7 种树苗（各自真实 log/leaves）。
      新增 `mc-registry` 生成表 `BLOCK_STATES` / `block_state_id(name,index)` 以解析多属性
      blockstate（如可可 age×facing、竹子 age×leaves×stage），ID 全部查表。
    - 模块拆分：`mc-world/src/crops/{mod,growth,drops}.rs`（规格/生长模型/掉落）+
      `mc-network/src/login_route/crops.rs`（路由/种植/骨粉/挖掘副作用）；旧公开 API
      保留为薄 shim，358 个 P33 之前旧测试一字未改。
    - 与原版差异（有意 MVP）：固定 1200 拍/阶段；瓜每株只结一次且邻格任意可替换；
      火把花/猪笼草成熟只掉花物品；甜浆果幼丛也掉 1 颗；树苗统一 P26 小树形只换材质；
      decay 仍为原木距离 ≤3 简化。新增 5 个 e2e（`play_all_crops.rs`），合计见 §4。
25. **后台管理面板 Vue + Naive UI 重写 + 完全离线化（已完成并合入：`p34-admin-vue` / `53f1016`，
    `p35-admin-offline` / `48e14bd`）**：`crates/mc-server/src/admin_page.html` 从 208 行原生 JS
    改为 1901 行**单文件自包含** Vue 3.5.13 + Naive UI 2.41.0 构建产物（JS/CSS 全内联，
    559,059 B，sha256 `b2047a5b…b552`），仍 `include_str!` + `GET /`，**运行时零外网请求**。
    - 源码在 `admin-ui/`（Vite 5.4.21 + vite-plugin-singlefile 2.3.4；
      `vue` 别名指向 `vue.esm-bundler.js` 以编译字符串模板并与 Naive UI 共用实例）；
      `package-lock.json` 已提交，`npm ci && npm run build` 可复现同一产物；
      `node_modules/`、`dist/` 已忽略。构建脚本 `postbuild.mjs` 做离线断言并复制产物。
      注：产物中 Vue/Naive UI 的 XML 命名空间等纯字符串 URL 被转义为 `\/`，运行时取值不变，
      因此文件里没有任何 `http(s)://` 字面量。
    - 后端 `admin.rs` 800 行 / `admin_items.rs` 215 行零改动，7 个 API 与 3 个 admin_e2e
      一字未动；broadcast 仍 501 stub，页面只显示说明不发包。世界状态/存档、在线表/踢人、
      1658 物品筛选发放、46 槽背包、5s/2s 轮询全部保留。
    - 验证：`node admin-ui/scripts/check-offline.mjs` 通过（无外链/importmap/动态 import），
      Playwright 无头 Chromium 实测外部请求 0、控制台错误 0、7 个 API 均被调用；
      合并后 `cargo test --workspace` **347 passed / 0 failed**，`check_budget.sh` 绿。

26. **P31 经验球（已合入 main，`2563ebe`）**：`mc-world/src/xp.rs` 新增独立 `XpOrbEntities`
    池（与物品池分离、共用全局 entity_id；物理口径沿用 P18：10 tick 延迟、1.5 格拾取、
    重力 0.04/阻尼 0.98、6000 tick despawn、支撑重算），等级曲线用原版公式。
    `drops.rs` 确定性矿物 XP：煤矿 hash 0~2、铁矿 1，其它方块无 XP（铁矿 XP 是本服口径，
    原版需熔炼才给，代码已注释）。包 ID/实体 ID 全部查 `data/777` 生成表
    （`set_experience=105`/0x69、experience_orb=50）；`data/777/packets.json` 没有
    `spawn_experience_orb` 条目，故复用已验证的 `add_entity 0x01`（type=50/data=0），
    元数据 `SetEntityData 0x65` index 8 / VarInt(1) / 经验值，拾取 `TakeItemEntity 0x7F`
    count=1 + Remove + `SetExperience`（Float 进度 + VarInt 等级 + VarInt 总经验）。
    物理只在全服唯一 50ms ticker 推进（连接侧绝不 tick，P18.1 R1 不重犯），
    广播走 BroadcastHub（Ack 仍只回操作者）。XP 存进 `player-<user>-<seed>.dat`
    v2（尾部 +4B），v1 旧文件兼容读取、XP 缺省 0；拾取/断线即刷，Join 时 XP>0 补发 0x69。
    测试：新增 `xp.rs` 单测、XP 掉落表、`play_entity` 包往返、存档 roundtrip/v1 兼容、
    `play_stream` e2e（挖铁矿→Spawn→拾取→SetExperience→重进 XP 仍在）；
    `cargo test --workspace` **347 passed / 0 failed**（重复多轮全绿；agent 首次并行跑曾
    偶发一次 `p27_bonemeal_advances_wheat_and_grows_sapling` 失败，疑既有骨粉/ticker 竞态，
    后续多轮未复现，需继续观察）。
    未做：经验球合并、原版 7.25 格吸引、击杀/熔炼 XP、真机复验（客户端渲染大小/拾取动画）。

27. **P36 新世界存储格式：方案 + 独立原型（已合入 `f24a0bb`，尚未接生产路径）**：
    用户明确指示**不做 Anvil 兼容/导出**，直接研究新格式。设计见 `docs/world-storage-plan.md`：
    选**纯 Rust `redb`**（MVCC/事务/零拷贝，单写多读），每 seed 一个
    `world/state-<seed>.redb` 作为磁盘真相源；保留 `MutableWorld` 稀疏内存热层，
    worldgen 确定性使地形不入盘，只存编辑差异。Schema v1：`meta`（schema/seed/
    journal_seq/tick_offset/generator）、`blocks`（12B 坐标→2B blockstate）、
    `journal`（u64 seq→33B 操作）、`players`（46 槽+selected+state_id+XP）、
    `timers`（作物/树苗/树叶增长计时，计划补 §5.18–20 的跨重启续算缺口）。
    同一 redb 事务写多表 → 崩溃安全；迁移一次性读 `P17W`/`P18I` 写入 redb，
    旧档改名 `.bak` 保留回退；分阶段：原型 → 生产替换（带 legacy/redb 开关）
    → 计时持久化 → journal 裁剪 → 热层优化。明确不做的：Anvil 读写/导出、
    LSM 列式等（文档有评分对比）。
    原型 `crates/mc-world/src/store.rs` **不接生产路径**（不改 main/persist/协议，
    旧存档格式不变），闭环覆盖开关库、方块编辑、玩家背包+XP、journal 重放、
    旧档迁移、schema/seed 守卫；7 个新单测，release 10k 编辑提交 73.6ms / 重放 1.37ms。
    依赖 `redb = "=2.6.4"`（仓库忽略 `Cargo.lock`，故锁确切版本防上游漂移）。
    当前 `cargo test --workspace` **365 passed / 0 failed**。
    **后续 P38 生产核心已合入**：`world_storage = "redb" | "legacy"`（**默认 redb**，
    `server.toml` 显式写入、旧 toml 缺键自动补；`ServerConfig` 结构体未加字段以免破坏
    穷举字面量的旧测试）；`main.rs` 启动按 seed 打开/迁移 `state-<seed>.redb`，
    `MutableWorld::with_store` 注入 blocks 热层，编辑在内存排队，
    `autosave_system`（60s/断线/退出）用**一个 redb 写事务**刷 `blocks` + `journal` 并清 dirty，
    失败保留重试；`DropState::with_store` 把背包/XP 读写与 `save_all_inventories` 切到
    `players` 表 + journal，旧构造函数 `new()` 仍是 legacy 以兼容全部旧测试。
    迁移仅在库不存在时执行：读 `P17W`/`P18I`（含 v1 XP=0）→ 事务写入 → 写
    `migration-<seed>.json` → 旧档改名 `.bak`；失败回滚，库已存在时旧档只告警不读。
    协议包与权威判定零变化。真机进程冒烟见 §4。
    **P39 增长计时持久化已合入**：redb 模式登记时把 `kind+pos+planted_tick+stage+spec`
    写入 `timers`，同一事务更新 `meta.tick_offset`；重启 `tick_count = tick_offset`，
    `now - planted_tick` 按原进度继续。P33 作物 / P37 全部生长模型（Age/Tree/Vertical/
    Side/Fruit）、树苗、树叶观察都恢复；阶段推进/骨粉/挖除/到期分别写或删 timer
    （新增 `delete_timer` + `TimerClear` journal，`set_timers` 批量写），IO 在释放内存锁后做。
    legacy（`store=None`）仍从 0 计时、行为逐字节不变。新增 `drop_state/timer_io.rs`
    与 `timer_spec.rs`（spec 字节 = 来源表 tag + 索引，bit7 记 Fruit 已落果）。
    `timer_persist.rs` 6 个真实 redb + ticker 集成测试，合计见 §4。
    **仍待**：journal 裁剪/运维、net 调用点逐连接 `actor` 标注（已有 `set_with_context`
    API，当前 actor=0）、每个 tick 都写 tick_offset（目前仅登记/推进/60s 刷新）。

28. **P40 2×2 合成 + 生存基础（已合入）**：`mc-world/src/crafting.rs` 无序精确匹配配方表，
    物品 ID 全部编译期查 `data/777/items.json` 生成表：原木→4 木板、2 木板→4 木棍、
    4 木板→工作台、3 木板+2 木棍→木镐、3 圆石+2 木棍→石镐、3 小麦→面包、
    煤+木棍→4 火把。**P41 已把配方扩充到 283 条（原 7 条逐字节保留 + 276 条），见 §5.30。**
    背包槽 1–4 为合成格、0 为结果槽（服务端权威判定 + 扣料 + 全量
    Content 同步），9–45 的 PICKUP/SWAP/QUICK_MOVE/THROW 语义不变；合成格随背包/redb
    持久化。`mc-world/src/survival.rs` + `drop_state/survival.rs`：per-conn
    health/food/saturation（初始 20/20/5.0），饱和优先衰减、饥饿归零周期扣血、
    落差 >3 格每格 1 点坠落伤害，**全部只在全服唯一 50ms ticker 推进**（连接侧只判定/发包）；
    死亡 = 背包全槽按现有掉落路径生成 ItemEntity 并广播 → 清空背包 → 满状态复活 →
    `PlayerPositionSync 0x49` + SetHealth + 全量 Content 回出生点。手持食物右键扣 1 补饥饿。
    协议：S2C `set_health` ID 查生成表为 106（0x6A），包体 Float+VarInt+Float 按 wiki
    已验证口径；Join 新玩家用客户端默认满值故不发包（保持旧包序），读盘非满值必发。
    存档：`.dat` v3 = v2 + 12B 生存字段；redb `players` v2 = v1 + 生存字段，v1/v2 旧档可读。
    **未做**：3×3 工作台/block entity；CB Respawn 0x54（包体需 dimension_type/hashed seed
    等十余字段且无抓包验证，不猜字节，死亡界面留后续）；锄头/骨粉/苹果无配方。
    新增 21 项测试（含 `play_survival.rs` 5 个 e2e），合计见 §4。

29. **P42 地图生成器调研（已完成，仅文档）**：`docs/worldgen-plan.md`（346 行）盘点现状
    （3 层 value noise 缓丘、4×4×4 方块洞穴、每 chunk 单 biome、oak 单树种、静态水、
    coal/iron 均匀矿、天空光从最低地表向上全 15 级），并给出改进方案与路线图。
    核心约束：**不能原地改变同一 seed 的基底**——`overrides` / `state-<seed>.redb`
    只存差异，基底一变旧编辑语义就漂移；建议生成器带版本号（`meta.generator` 已预留），
    v1 冻结、v2 仅新 seed 启用。ChunkData 0x2E 的多 biome 需新增 64 项 biome 容器编码器，
    非均匀光照需改 light helper；缓存的是已编码包体，基底变更必须全失效。
    路线：**P1 低风险视觉**（矿种/高度带、地表材质过渡、多树种与草花）→
    **P2 结构性地貌**（侵蚀/山脊/河流、细洞穴、4×4 多 biome、逐列天空光）→
    **P3 流体与结构**（流动水、block light、单 chunk 小遗迹）。
    性能红线：441 块无压缩 Join ≤700ms（基线 496–558ms）、包体 ≤60KB、
    默认 seed 出生 y=73 / 3×3 干燥回归全绿；洞穴禁止逐方块 3D noise（会放大约 30×）。
    待用户决策：v1 冻结 vs 原地升级、是否允许改 `mc-protocol` 编码 helper、
    静态水 vs 流动水、结构范围、出生圈外是否强制水景、性能红线 700/600ms、
    是否先抓 vanilla ChunkData 再进 P2。本轮未改任何 Rust 代码/协议，未跑 cargo。
    **用户决策（2026-11-26）**：v1 冻结 + v2 仅新 seed；允许改 `mc-protocol`
    增加 biome 容器/非均匀 light helper；水体做**流动水 + 游泳**；结构做**单 chunk 小遗迹**。
    其余（出生圈外是否强制水景、性能红线 700/600ms、是否先抓 vanilla ChunkData）
    按文档默认值执行。
    **P1 已实现并合入（`p44-worldgen-p1`）**：`GeneratorVersion::{V1,V2}` + 独立 toml 键
    `generator_version`（默认 1，老 seed/20 个旧 worldgen 测试逐字节不变、golden FNV 锁定 4 块）；
    v2 仅显式开启，redb `meta.generator` 追加 `|worldgen=<1|2>` 启动校验（不符直接退出），
    `ChunkCache::set_version` 全量失效。v2 内容：新矿高度带（copper/gold/redstone/diamond/
    emerald/lapis）、地表过渡（gravel/sandstone/clay/coarse_dirt/podzol/snow/ice）、
    多树种（oak/birch/spruce/dark_oak，复用 P37 真实 ID）、草花与水岸植被；
    拆 `worldgen/{ores,features}.rs`，`mutable` 白名单同步。高度场/biome 容器/光照/协议
    包体均零改动。新增 16 个测试（旧 440 个一字未改），合计见 §4。
    **P2 已实现并合入（`p45-worldgen-p2`，仅 v2）**：`worldgen/{terrain,caves,biome,light}.rs`
    - 地形：高频侵蚀（`ridge²` 山脊抬升 y>68）+ 河流下切至 `SEA_LEVEL-2`，出生半径 20 内
      权重为 0（覆盖出生 chunk，半径 16 河道权重 0），默认 seed 出生 y=73/3×3 干燥保持 v1。
    - 洞穴：4×4×4 格点（约 1000 次 3D noise/块）三线性插值到 2×2×2 子格 + 2D 噪声带隧道；
      逐方块无 3D noise；8 格壳/stone-only/MIN_Y+9 下限不变。
    - 矿脉/deepslate：8×8×8 粗格 hash 门控 + 矿脉高值区概率翻倍；`y<-16` 深板岩、
      `y<=-62` 深板岩矿（真实 ID 查表）。
    - 多 biome：每 section 一个 **64 项（4×4×4）biome 容器**，16 个水平子格按
      温度/湿度/高度/河流场取 river/birch/snowy/meadow/taiga/deep_dark 等，出生圈锁 forest/plains。
    - 逐列天空光：按列最高不透明块起点，树叶/水各 -2，仅非零 section 发 2048B nibble。
    - `mc-protocol` 新增 `encode_biome_paletted_container`（BPE 0 单值 / 1–3 间接 / 7 direct）
      与 `encode_nonuniform_sky_light_data` helper，线格式不变；布局按 minecraft.wiki 26.3
      已验证口径 + 逐字节回归测试，**本环境无原版客户端、未抓包，需真机复验**。
    - 隔离：v1 仍走原 `network_bytes()`/`light_bytes()` 逐字节不变，old golden FNV 与
      456 个旧测试一字未改；合并后 471 passed。
    - **性能风险**：本地 debug rayon 估算 441 块 v1 685ms / v2 **1060ms**（约 1.55×），
      包体 54KB/块；真机红线为无压缩 ≤700ms，v2 是否达标待真机复测（v1 仍是默认，不受影响）。
    **P3 已实现并合入（`p46-worldgen-p3`，仅 v2）**：
    - 流动水：`minecraft:water` 16 个 state（89..104）全部经 `state_index_id` 查表；
      level0=源、1..8=流水，只向 air 扩散每格 +1、最大 8 格，失 inflow 退 air；
      **全服唯一 50ms ticker**（`fluid_sync.rs`，`serve()` 启动一次，V1 不启动），
      每拍 ≤64 任务/≤48 落子，写 `MutableWorld` + cache 失效 + `BlockUpdate 0x08`
      经 hub 广播（Ack 仍只回操作者）。无压力均衡/双源造源/跨 chunk 水流。
    - 游泳：查脚/脚上/眼格判水中，豁免坠落伤害，脚陷入支撑时用
      `entity_position_sync 0x23` 只给本人做最小修正；水中位置经 P43 互见广播。
      无原版游泳动画/浮力手感/水下视野。
    - block light：torch/wall_torch=14、soul_torch=10、lantern/sea_lantern/glowstone/
      lava=15（真实 ID 与亮度查表），chunk 内 BFS 每格 -1；`mc-protocol` 新增
      `encode_light_data` 合并 sky/block mask+数组（wiki 26.3 布局 + 逐字节测试，
      **未抓包需真机复验**）。玩家编辑后不重算光照（沿用老缺口）。
    - 遗迹：每 chunk 6% hash，5×5 足迹全在单 chunk、25 列干燥落差≤1、避出生圈，
      石砖地基+环墙+柱+灯笼；无 jigsaw/loot/block entity，纯函数适配 rayon/缓存。
    - 隔离：全部仅 V2；V1 golden FNV 与 471 个旧测试一字未改；合并后 490 passed。
    - 真机待验：挖墙灌水/堵源退水、重连状态、双连接 BlockUpdate/Ack、block light
      接缝、游泳手感、441 块 Join ≤700ms（P2 本地 v2 估算 1060ms 已超红线，需实测）。

30. **P41 全配方 + P43 玩家实体互见（均已合入）**：
    - **P41 配方补齐**：`crafting.rs` 从 7 条扩到 **283 条**（原 7 条逐字节保留）；
      144 木材类（10 树种原木/剥离原木→木板、木板→木棍/工作台/箱子/台阶/楼梯/门/
      活板门/告示牌/栅栏/栅栏门/船/压力板/按钮、桶）、35 工具（7 系 × 镐斧铲锄剑）、
      16 盔甲、48 羊毛/床/地毯、40 杂项。ID 全部编译期查表。44 组输入多重集相同的
      冲突以**槽分布指纹**（按 (id,count) 排序的占用槽列表）确定性拆分，未命中时按
      表序回退，不用随机/哈希序。未覆盖：熔炼/锻造专属产物（锭、木炭、玻璃、
      下界合金盔甲）、需 >4 种输入或工作台专属 3×3 形状的配方。`play_recipes.rs`
      2 个 e2e（铁镐、箱子+床）。
    - **P43 玩家实体互见**：`player_visibility.rs` 独立全局 id 分配器（从
      1_000_000_000 起，自己仍用 LoginPlay 的 1，不与掉落 1000+ 冲突）；BroadcastHub
      存 `PlayerEntityState` 与**独立的 per-viewer 玩家 known 集**（不复用 item/orb known）。
      Join 双向 Spawn（`add_entity 0x01`，type=`minecraft:player`=159，data=0）；
      移动 C2S 0x1E/0x1F→`move_entity_pos(54)`/`move_entity_pos_rot(55)`、
      0x20/0x21→`move_entity_rot(57)`，超 i16 差量回退 `entity_position_sync(35)`；
      50ms 节拍视距进出补发/移除，断线先广播 `RemoveEntities 0x4E` 再 unregister。
      Ack 只回操作者本人。功能为 opt-in（`with_player_visibility(true)`，生产入口已开）。
      **未做**：`player_info_update 0x47` 名字/tab/皮肤（bitmask 无抓包不猜字节）、
      挖掘动画 `0x05`。ID/类型查生成表，布局按 wiki 26.3 已验证口径，记录于
      `docs/packet-map-777.md` §8。新增双连接 e2e（互见 Spawn / 移动 / Remove / 零 Ack）。
    合计见 §4。

31. **P47 剩余玩法 + 后台联动（已合入，`p47-gameplay-admin`）**：
    - **工具等级 / 时运 / 精准采集**：`mc-world/src/tools.rs` 6 档镐（木/石/铜/铁/钻石/
      下界合金）与矿/方块门槛表，ID 全部查生成表；时运 = seed+坐标 hash 额外 0~2 个，
      精准采集按 blockstate 注册名找同名物品（无则回退旧掉落）；档位不够仍破坏但零掉落。
      不做耐久/挖掘速度/附魔 NBT（用连接级服务端开关）。`decide_dig_with_tool` 由
      `NetConfig.tool_rules` opt-in（默认关保旧包流，生产入口开）。
    - **3×3 工作台 + 整箱整理**：`login_route/craft9.rs` 复用 283 条配方引擎，
      右键放置 crafting_table 开连接级会话（0 结果 / 1–9 格 / 10–45 背包），
      SHIFT 结果槽从背包补料连续合成；会话仅内存无 block entity 存档；
      `open_screen` 因 26.3 无 menu type 生成表、不猜字节而未发。
    - **游戏模式**：hub per-conn survival（默认）/creative；创造 START 即破坏零掉落、
      放置不扣手持。飞行未做（Player Abilities 0x41 包体未验证），
      `Set Creative Mode Slot 0x39` 仍不解析。
    - **挖掘动画 0x05**：ID 查生成表、包体按 wiki 26.3（VarInt 实体 id + packed i64
      BlockPos + u8 stage 0..9 / 255 取消）；START 发 0、STOP/创造破坏发 255 给视距内连接，
      操作者只收 Ack；由 `NetConfig.destroy_stage` opt-in（生产入口开）。
    - **后台联动**：新增 `GET /api/tools`（档位/可挖表）、`POST /api/tool-enchant`
      （none|fortune|silk_touch）、`GET /api/recipes`（283 条）、`GET /api/craft9`（会话快照）、
      `POST /api/gamemode`；`/api/online` 增 `gamemode`/`tool_enchant` 字段（旧字段保留）。
      Vue `admin-ui/src/Dashboard.js` 加工具等级/配方浏览/工作台会话卡片与在线模式下拉，
      `npm ci && npm run build` 重建离线单文件 `admin_page.html`，
      `check-offline.mjs` 零外链通过；旧 3 个 admin_e2e 未改，新增 1 个。
    - **附带修复**：`drop_state.rs` 2060 行触发 2000 行软告警，把测试模块拆到
      `drop_state/tests.rs`（旧测试一字未改），budget 恢复零 WARN。
    - 旧 490 个测试一字不改；合并后 **509 passed / 0 failed**，budget 与离线检查绿。
    - 未做：耐久/挖掘速度、飞行、创造槽包、真实 open_screen GUI、工作台存档、
      完整 Respawn 0x54、名字/皮肤 0x47、聊天广播（p32 blocked）、生物 AI/战斗/命令/声音。

32. **真机复验清单（2026-11-27）**：`docs/real-machine-checklist.md` 按 12 组列出人工验证步骤
    （通用准备 / 登录视距压缩 / v1 地形 / 方块交互 / 掉落背包 Q 扔 / 多人 /
    农业 / 经验球 / 后台 / 生存合成工具 / redb 存档 / v2 世界生成），每项含配置、操作、
    期望日志与包、截图点；末尾附失败定位速查表与记录表。**真机验证由用户在 Windows 客户端执行**，
    仓库内脚本 e2e 不能替代。重点风险：v2 441 块 Join 本地估算 1060ms 超 700ms 红线、
    v2 biome 容器/非均匀 light 无 vanilla 抓包对照、P47 `open_screen`/飞行/0x47/0x54 未做。

33. **P49 剩余玩法缺口调研（已完成，仅文档）**：`docs/gameplay-gaps-plan.md` 把剩余 28 项缺口
    分 A 类（无需抓包：经验球合并/吸引、饥饿细节、广播限流、后台设置持久化、journal 运维、
    时间/天气、统计计数、工作台会话落盘）、B 类（必须抓 777 包：聊天 `0x09`/`0x42`/`0x7c`、
    `player_info_update 0x47`、`Respawn 0x54`、飞行 `0x41`、创造槽 `0x39`、声音/粒子）、
    C 类（需 socket→ECS 大改：AI/红石/载具/命令）。每项含包 ID 来源、状态归属、
    tick 归属（必须全服唯一 ticker）、存档位置与**具体后台 API/面板联动点**。
    推荐：批次 0 = 真机复验门禁（不写代码）→ 批次 1 = A 类 8 项 → 批次 2 = 社交三件套
    → 批次 3 = 创造/容器/反馈 → 批次 4 = 大架构评估。明确不建议做与 12 个待决策点见文档 §5。
    **用户决策（2026-11-27）**：下一批先做**批次 4 socket→ECS 立项评估**（`p50-socket-ecs`，
    仅调研设计）；`p32` 聊天保持 blocked；v2 真机若超 700ms **接受较慢**、不强制回退 v1
    （v1 仍是默认、v2 仍 opt-in）；身份方案选 **UUID 稳定化 + 玩家存档/后台迁移**
    （`p51-uuid-identity`，排队待派发，会动 `player-<user>-<seed>.dat` 键与后台按用户名查找）。

34. **P50 socket→ECS 立项评估（已完成，仅文档）**：`docs/socket-ecs-plan.md`（449 行）推荐
    **方案 C（混合）**：net 线程只保留 accept + 帧编解码 + 真实 socket 写，ECS 拥有 play loop
    权威判定与「每个玩家有序写队列的唯一生产者」；把“判定必须与 socket 写同线程”精确化为
    “必须与 Ack 同序、且无第三方插队”，不把 441 块 Join 编码塞进 Bevy 50ms Update，
    且不恢复 P16.1 删除的全量区块生成脚手架（继续 `ChunkCache::bodies` + `ChunkView`）。
    灰度 `socket_mode=net|ecs`（默认 net、重启切换、按进程锁定），阶段：
    P0 只读观测（`/api/world.socket_mode`）→ P1 Outbound 通道抽取（纯重构）→ P2 移动/心跳
    ECS 化 → P3 方块判定 ECS 化 → P4 视距/掉落 ECS 化 → P5 全量切换与清理；
    每阶段独立提交/回退/验收（含 `play_stream.rs` 逐字节基线与真机清单 §1/§3/§5/§8）。
    **最大风险**：包序与 Ack 归属（`BlockUpdate → Ack(seq)` 必须同玩家流相邻、Ack 绝不进 hub；
    Join 八段包序 + 视距 flush 先于方块/掉落包），判定移到 ECS 最多多 1 个 50ms tick 的 Ack 延迟。
    待用户决策：批准 C1 立项、选 C 还是 B、灰度/背压策略、真机门禁、先做 P0+P1 还是直推 P5、
    C2/C3/C4/B15 排期与抓包归属。
    **用户决策（2026-11-27）**：**批准 C1 立项，选方案 B（socket I/O 全移 ECS）**，
    **直接 P5 全量切换**（不经过 P0–P4 中间阶段），背压采用**无限队列**；
    `p51-uuid-identity` 等 socket→ECS 完成后再派发（不并行）。实现任务见 `p52-socket-ecs-b`。
    已明确告知用户：跳过灰度阶段、全量切换与无限队列是本轮最高风险项，必须靠
    `play_stream.rs` 逐字节基线与真机清单兜底。
    **P52 实现已合入（`p52-socket-ecs-b` / `72436e0`）**：`mc-network/src/socket_ecs.rs`
    实现 `SocketEcsRuntime`；`serve()` 在 ecs 模式只 accept + 分配 conn_id 并交接，
    Bevy `Update` 的非阻塞 `socket_ecs_system` 只 `try_recv + register`；每连接三个
    ECS 持有的任务：reader（字节→Inbound）、writer（**唯一写者**，FIFO 排空 Outbound→socket）、
    logic（复用既有登录/配置/Play 权威路径，是本人 Outbound 的唯一生产者）。
    tokio runtime 由 `main.rs` 创建并交给 ECS 资源；`socket_mode` 启动期锁定，
    生产默认 `ecs`、`net` 为紧急回退；`/api/world` 只读暴露 `socket_mode`。
    三条红线：Join 八段与全部 ChunkData 逐字节不变（新 e2e 断言 ECS/net 两模式相等）、
    `BlockUpdate→Ack(seq)` 同玩家流相邻且 Ack 绝不入 hub、视距 flush 先于方块/掉落包；
    全服唯一 50ms 物理 ticker 仍在 `serve()` 启动一次，未恢复 P16.1 脚手架。
    按用户选择用**无限写队列**（不丢装饰包、不踢慢客户端），风险是慢客户端无界增长/OOM；
    监控点 `stats()`（accepted/registered/retired/queued_bytes_total）与 `active_connections()`，
    见 `docs/socket-ecs-p52.md`。旧 509 测试一字未改；合并后 516 passed / 0 failed。
    进程冒烟（临时端口 + `socket_mode` 缺键自动补 ecs）：日志 `socket_mode=ecs → redb world
    opened → listening → global drop physics ticker started → keepalive`，无 panic。
    **真机待验**：清单 §1/§3/§5/§8 的 ECS vs net 对比、慢连接 RSS、tick lag=0。

35. **P51 UUID 稳定化 + 存档/后台迁移（已合入，`p51-uuid-identity` / `826f5b3`）**：
    `packets::stable_offline_uuid(name)` = 原版 `OfflinePlayer:<name>` 裸字节 MD5 +
    version 3 / RFC4122 variant（自包含 MD5，不增 uuid crate 依赖），向量
    `Notch=b50ad385-829d-3141-a216-7e7d7539ba7f`、`Steve=5627dd98-e6be-3c21-b8a8-e92344183641`。
    LoginSuccess 与 P43 Spawn Player 实体 UUID 一律用稳定值（自己仍 entity_id=1、不给自己 Spawn）；
    客户端 LoginStart 自带的随机 v4 忽略。迁移模块 `uuid_migration.rs` 启动时一次：
    `player-<user>-<seed>.dat` 逐字节复制到 `player-<uuid>-<seed>.dat`、旧档 `.bak`（冲突 `.bak.N`），
    redb `players` username key 复制到 UUID key 并**保留旧键兜底**，报告 `uuid-migration-<seed>.json`；
    幂等、失败回滚，XP/背包/生存/合成格与 v1–v3 兼容不变。DropState 以 UUID 主键读写，
    同时维护 username 兼容镜像。后台：`/api/online` 增 `uuid`（旧字段不删）；
    give/inventory/kick/gamemode/tool-enchant 都接受 `uuid`（大小写/连字符归一），
    hub 增 `find_conn_by_uuid`；Vue 面板显示短 UUID 并用 UUID 请求，离线单文件已重建、
    `check-offline.mjs` 零外链。旧 516 测试一字未改；合并后 **528 passed / 0 failed**
    （本轮审查时 `p27_bonemeal_advances_wheat_and_grows_sapling` 偶发失败一次，隔离/复跑全绿）。
    未做：真实在线模式 UUID、`player_info_update 0x47` 名字/皮肤、挖掘动画 0x05（无抓包不猜字节）。

36. **批次 1A：经验球/饥饿/设置持久化/统计（已合入，`p53-batch1-gameplay` / `51ba63f2`）**：
    四项各自独立开关，`server.toml` 生产默认全开，`NetConfig::default()` 库默认全关以保住
    旧 e2e 逐字节包流；`serve()` 在启动唯一 ticker 前经 `set_p53_features` + `PlayOptions` 注入。
    - **A1** 经验球：`mc-world::xp` 全局池，7.25 格吸引 + 邻近合并（每组上限 16、距离 0.6），
      **总经验严格守恒**，溢出则整组放弃合并；只在 `physics_tick` 的唯一 50ms ticker 做，
      连接侧按快照差集只发已验证 `0x23/0x4E`（新实体走 `0x01/0x65`），无新包、无每连接 ticker。
    - **A2** 饥饿：C2S 移动包推断疾跑/跳跃/游泳标记（只写 per-conn），ticker 累加疲劳度，
      跨 4.0 消耗饱和/饥饿；为保住既有 `SurvivalState` 穷举字面量测试，exhaustion 实现为
      同存浮点伴随状态（`DropState.exhaustions` + `PlayerInventory.exhaustion`），语义等价。
    - **A4** 设置持久化：gamemode/tool_enchant 写入背包存档，登录时 `apply_persisted_settings`
      以落盘值为 hub/DropState 权威内存初值（**不插 Join 包**）；UUID 主键 + username 兼容镜像。
      未做客户端 `PlayerAbilities 0x6A` 补发（本仓无该包实现，与 P47 服务端权威口径一致）。
    - **A7** 统计：redb 新表 `stats`（`uuid|stat_id|day → u64` + username 镜像），
      在既有 `PlayEvent::BlockEdit` / 死亡路径累加挖掘/放置/死亡；**不发包、不新增 ticker**。
    - 存档：`.dat` v3→v4、redb `players` v2→v3（+6B：exhaustion f32 + gamemode u8 + enchant u8），
      v1–v3 兼容读（缺省 0/survival/none）；旧库缺 `stats` 表视为空。
      后台：`/api/online` 增 xp/health/food/saturation/exhaustion/persisted_*，
      `/api/world.p53_features`，新增 `POST /api/xp`、`POST /api/set-food`、`GET /api/stats`；
      Vue 增 3 卡与在线列，离线单文件重建、`check-offline.mjs` 零外链。
    旧 528 测试一字未改；合并后 **550 passed / 0 failed**。进程冒烟：启动日志
    `p53 features all=true → socket_mode=ecs → redb opened → global ticker → keepalive`，无 panic。
    **真机待验**：吸引手感、疲劳度平衡、重进模式/统计显示（清单 §4/§7/§9）。

37. **批次 1B：广播限流/journal/时间天气/工作台落盘（已合入，`p54-batch1-infra` / `93a8996`）**：
    - **A3**（`broadcast_throttle`，**默认关**）：`BroadcastHub` per-conn `VecDeque`，只把同 chunk/section/同格的
      `BlockUpdate 0x08` 按 last-write-wins 合并；`Ack 0x04` 仍直连操作者、绝不入 hub；
      `0x56` wire format 未确认故不用。`play_loop` 在 50ms 读超时分支先 `maybe_flush_view`
      再 `drain_outbox`，视距 flush 先于方块/掉落包。后台 `/api/world` 增
      `broadcast_queue/dropped/merged_blocks` + `POST /api/broadcast-throttle`。
    - **A5**（默认开）：journal 按 seq 保留窗口（`journal_keep=10000`），只在 60s autosave/admin
      `POST /api/journal-trim` 触发且**先 `flush_blocks` 后裁剪**，不占唯一 50ms ticker；
      net 同步判定区间用 `with_journal_actor(conn_id, …)` 把 actor 写进 journal
      （thread-local、不跨 `.await`，ticker 系统写仍 actor=0）。后台 `/api/world` 增 journal 指标。
    - **A6**（时间开/天气广播关）：`WorldTimeState` 挂在 `DropState` 唯一 ticker 推进、`meta` 落盘；
      `set_time 0x73` 的 ID 来自 `data/777/packets.json`（115=0x73）、包体按 wiki `Long + Bool`，
      **只在 admin 手动设置时发给在线连接，Join 不补包**。`game_event 0x27` 天气 type 未抓包确认，
      **即使开关打开也只更新服务端状态与面板、绝不发天气包**；本轮选手动切换 + 到期回晴，
      未做 seed 派生自动昼夜循环（§5.2 Q6 未决策，避免改存档/真机基线）。
      `GET|POST /api/time`、`GET|POST /api/weather` + 面板时间滑块/天气下拉（标注待真机确认）。
    - **A8**（默认开）：redb 新表 `block_entities`（key=owner+pos，value=10 槽快照/owner/last_saved），
      断线写盘、Join 按稳定 UUID 恢复内存会话（**不补发任何包，Join 八段逐字节不变**）；
      复用 `0x12/0x14`、不上 `0x06`、不改 window id。`/api/craft9` 增 `persisted/owner/last_saved`
      与 `POST /api/craft9-clear`，面板加落盘标识/清空按钮。
    - 存档：只增表与 `meta` 键，`SCHEMA_VERSION` 仍 1，P53 v4 档与 `stats` 表逐字节不变；
      旧库缺表/缺键按空或白天/晴回退。旧 550 测试一字未改，合并后 **565 passed / 0 failed**。
      进程冒烟：`p54 features broadcast_throttle=false journal_trim=true/10000
      weather_broadcast=false craft_persist=true`，无 panic。
    - **未做/真机待验**：天气包、0x56、seed 派生昼夜循环、客户端工作台 GUI 恢复后的
      `0x12` 补发（B6 骨架见 §5.38，恢复目前仍只到服务端内存）；清单 §2/§5/§11。

38. **B6 工作台 3×3 真 GUI（已合入 `p55-workbench-gui` / `90323e9`，jar 逆向校准）**：
    用户决策：做真客户端 GUI，允许从仓库资料推导，后续用实机抓包或逆向 jar 校准。
    骨架先合入（默认关），随后按用户要求**下载官方 26.3 release 客户端 jar 反编译校准**：
    manifest `latest.release=26.3`，jar 41,483,720 B，类名未混淆，CFR 0.152 反编译。
    - **包 ID `open_screen 0x3c`** 来自 `data/777/packets.json`（60）。
    - **menu type = 12（已确认）**：`MenuType` 静态注册顺序
      generic_9x1..9x6(0–5)、generic_3x3(6)、crafter_3x3(7)、anvil(8)、beacon(9)、
      blast_furnace(10)、brewing_stand(11)、**crafting(12)**；内建注册表从 0 递增。
      `ClientboundOpenScreenPacket.STREAM_CODEC` = `CONTAINER_ID`(VarInt) +
      `ByteBufCodecs.registry(Registries.MENU)`(VarInt) +
      `ComponentSerialization.TRUSTED_STREAM_CODEC`，**只有三项、无 menu 附加 NBT**。
    - **标题 = 完整 NBT tag（初版骨架写错，已修）**：`ComponentSerialization.CODEC`
      对纯文本经 `tryCollapseToString()` 折叠为 StringTag；
      `ByteBufCodecs.tagCodec` → `FriendlyByteBuf.writeNbt` → `NbtIo.writeAnyTag`，
      故字节为 `0x08`(TAG_String) + `0x00 0x00`(空根名) + `0x00 0x08`(长度) + "Crafting"，
      **不是裸 payload**。校准后 `open_screen` 单测按此逐字节断言。
    - 触发：右键已存在的工作台、或成功放置工作台时发 `0x3c + 0x12`；**放在
      `BlockUpdate→Ack` 之后**，不插在两者中间；交互开 GUI 不产生额外方块编辑/Ack。
      **Join 序列不插任何新包**（八段与 ChunkData 逐字节不变）。
    - 会话：复用 P47 craft9 + P54 `block_entities` 快照；window id=1，46 槽映射
      0=结果、1–9=3×3 格、10–36=主背包(9–35)、37–45=快捷栏(36–44)；打开发 `0x12` 全量，
      C2S `container_click 0x12` 继续走权威 craft9 处理并全量同步，玩家窗口 0 语义不变。
    - 运维：`workbench_gui` 在库/`PlayOptions`/`server.toml` 均默认 **false**（旧 565 测试字节流不变）；
      `POST /api/workbench-gui {"enabled":true|false}` 通过共享 `AtomicBool` **运行时切换、对所有在线连接生效**；
      `POST /api/screen-open` 给指定玩家发 GUI（关闭时拒绝/零包）；`/api/craft9` 的
      `menu_id_verified` 现按 menu id 是否等于 12 动态给出（覆盖则 false）。
      面板「工作台会话」卡加开关与"打开 GUI"按钮，离线单文件重建、`check-offline.mjs` 零外链。
    - 旧 565 测试一字未改，**575 passed / 0 failed**；`check_budget.sh` 绿。
      jar 未入库（41 MB，临时放 `/tmp/opencode/26.3-client.jar`）。
      **真机待验**：开启开关后右键工作台是否弹出真界面；若异常，抓包复核或调 `workbench_menu_id`。

39. **完整 2×2 + 3×3 合成（已合入，`p56-full-crafting` / `3fba492`，jar 对齐）**：
    用同一份官方 26.3 客户端 jar + CFR 反编译 `InventoryMenu`/`CraftingMenu`/
    `AbstractCraftingMenu`/`ResultSlot`/`AbstractContainerMenu.doClick`/
    `ClientboundContainerSet{Content,Slot}Packet`/`ContainerInput` 作为真值。
    - **2×2 背包窗口 0**：结果槽 0、格 1–4、盔甲 5–8、背包 9–35、快捷栏 36–44、副手 45；
      `ResultSlot.mayPlace()==false` 故结果槽永远不能手放。结果槽 PICKUP/SHIFT/SWAP 三种
      权威点击已实现：SHIFT 循环"合成→入包→重算"连续执行，SWAP 只接受空快捷栏/副手；
      格 1–4 的 SHIFT 按 `moveItemStackTo(9,45,false)` 搬进背包。
    - **3×3 工作台窗口 1**：结果槽 0、格 1–9、背包 10–36、快捷栏 37–45；背包格 SHIFT 先按
      `quickMoveStack` 同物合并/填空合成格，再做 main↔hotbar 兜底；结果槽由服务端按 9 格算出
      并写入 `0x12` 全量同步的槽 0。0x14 单槽包体已按 `SetContainerSlot` codec 实现并有单测，
      日常同步仍统一走 0x12（不改既有包流）；P47 的 craft9 会话 SHIFT 补料扩展保留。
    - 两窗口 `state_id` 按 `AbstractContainerMenu.incrementStateId()` 在 `0x7fff` 回绕；
      两网格共用 283 条配方表，未新增配方/物品 ID；`workbench_gui` 仍默认关、关闭零新包；
      P51/P52/P53/P54 与 socket/ECS 线程模型未动。
    - 旧 575 测试一字未改，合并后 **588 passed / 0 failed**；`check_budget.sh`、离线检查绿。
      **未做（如实记录）**：配方书 —— `ServerboundPlaceRecipePacket.recipe` 依赖
      `RecipeDisplayId.STREAM_CODEC`，`ClientboundRecipeBookAddPacket.Entry` 依赖
      `RecipeDisplayEntry.STREAM_CODEC`（含 `RecipeDisplay`/`Ingredient`/`RecipeBookCategory`
      注册表 codec），`RecipeBookSettings.STREAM_CODEC` 与 `GamePacketTypes` 分配的包 ID
      均未在本仓实现，硬做等于猜字节，按铁律放弃；如需实现需先单独建任务补这些 codec。
      另有既有简化保留：无序多重集配方匹配、`consume_grid` 按配方数量扣除（非 vanilla 逐格）；
      真机待验清单 §9 合成组。

## 6. 关键文件

```
crates/mc-protocol/src/packets/
  config.rs                  Configuration 包编解码/断言
  vanilla_config_777.rs      32 个原版注册表包体 + Update Tags 常量
  data/vanilla_config_777/   抓包二进制（33 个文件，约 216KB）
  block_tags_777.rs          300 个 block tag / 14825 项的回归数据
  play_chunk.rs              SetCenter/ChunkData/GameEvent/Batch/Unload（0x26 packed i64）
  play_block.rs              挖掘/放置 C2S（0x29/0x42/0x43/0x2E）+ BlockUpdate 0x08/Ack 0x04 + Position pack/unpack + P18 ClickContainer 0x12 常量 + P19 DROP_ALL/ITEM=4/5
  play_entity.rs             P18 掉落/背包包：Spawn 0x01/SetData 0x65/Remove 0x4E/Teleport 0x23/PosDelta 0x36/TakeItem 0x7F/Content 0x12/SlotPkt 0x14 + Slot/LpVec3/元数据编解码 + C2S SetHeld Short 解析 + P19 CLICK_THROW=4 + P28.3 S2C set_held_slot 0x6B
  play_login.rs              LoginPlay 777 布局 + 抓包往返测试
  play_sync.rs               PlayerPositionSync/KeepAlive/C2S 移动包
  data/*_777.bin             LoginPlay / PositionSync / UpdateTags 抓包
crates/mc-network/src/
  login_route/               Play 接线目录：login.rs（登录/Join序列）+ mod.rs（play_loop）+ block_edit.rs（decide_dig/decide_place + BlockUpdate/Ack）+ crops.rs（P37 作物路由）+ craft9.rs（P47 3×3 会话/P54 落盘/P55 GUI 组包）+ drop_sync.rs（掉落/50ms tick/拾取/背包同步 + P19 Q扔）+ view_sync.rs（视距节流/flush）
  socket_ecs.rs              P52 ECS socket 运行时（reader/writer/logic 三任务 + 无限 Outbound + stats）
  broadcast.rs               P21 per-player 写通道 hub（conn_id → 队列 + 位置/视距快照，BlockUpdate/Spawn/Data/Remove/TakeItem 视距广播）+ P43 玩家实体状态/known
  player_visibility.rs       P43 对外玩家 id 分配、Join/移动/视距/断线广播
  fluid_sync.rs              P46 v2 全服唯一流体 ticker + BlockUpdate 广播
  drop_state.rs / drop_state/{timer_io,survival}.rs / timer_spec.rs   DropState：ItemEntities + 背包 + 视距集 + 存档 + P39 timer IO + P40 生存 ticker
  drop_state/session_persist.rs  P70 四窗会话落盘/重进恢复 + P71 瘦身承接（open/with+craft 落盘已搬入）
  furnace.rs / stonecutting.rs / smithing.rs / brewing.rs / special.rs   P67–P75 工作台外全家：切石 351 / 炉 73+25+9+9+燃料 JE 全量 / 锻造 12+18 / 酿造 279+组分 53 / 特殊全类
  login_route/{stone,furnace,smithing,brewing}.rs + bin/live_bot.rs   P67–P70 窗口会话（2/3/4/5/8/7）+ 真进服 bot 五幕/三场景 live 回归
  login_route/survival_sync.rs SetHealth/位置同步/进食发包
  tests/timer_persist.rs      P39 真实 redb + ticker 跨重启续算集成测试
  tests/play_survival.rs      P40 合成/饥饿/死亡掉落/重生 e2e
  tests/play_recipes.rs       P41 新配方放料→结果→扣料→同步 e2e
  tests/player_visibility.rs  P43 双连接玩家互见 e2e
  tests/fluid.rs              P46 流体存档/广播/游泳互见 e2e
  tests/socket_ecs_e2e.rs     P52 ECS/net Join 逐字节、Ack 相邻无广播、断线清理 e2e
  tests/uuid_identity.rs      P51 稳定 UUID、迁移兜底、双用户与面板按 uuid e2e
  tests/gameplay_batch1_e2e.rs P53 XP/模式/食物/统计同名重进、ticker 吸引合并守恒 e2e
  tests/infra_batch1_e2e.rs   P54 A3 双连接合并默认关/开、Ack 不入 hub e2e
  tests/infra_admin_e2e.rs    P54 时间/天气 API、工作台会话落盘恢复 e2e
  tests/workbench_gui_e2e.rs  P55 GUI 开关/触发/槽映射/点击权威同步/Join 不变 e2e
  tests/p56_crafting_e2e.rs   P56 2×2 SHIFT/格SHIFT、3×3 背包补格与共享配方表 e2e
  chunk_view.rs              clamp_view_radius/view_chunk_count、per-connection 视距集合/去重/跨区块 add/remove 规划
  chunk_cache.rs             共享已编码 ChunkData 0x2E 包体缓存（Mutex+HashMap+FIFO，默认 1024；`bodies` rayon 并行批量；P17 `with_mutable` + `invalidate`）
  play_events.rs             net 线程 → ECS 的移动/KeepAlive/Disconnect/BlockEdit 事件（conn_id 实体键）
  config.rs                  NetConfig（视距/压缩阈值/seed/Play 事件通道/ChunkCache/MutableWorld/DropState）
  framing.rs                 VarInt 帧 + zlib 压缩帧 + 阈值边界
crates/mc-network/tests/play_stream.rs   移动事件/压缩配置/seed 透传/视距 2/4 初始块与跨区块批次/P17 挖放端到端/P18 挖→掉落→拾取→背包→放置扣减→存档端到端/P19 Q 扔（单扔/整扔/空手 ack/容器 THROW）集成测试
crates/mc-world/src/
  mutable.rs                 MutableWorld（基底 + 稀疏 override + dirty）+ 自有稀疏存档读/写 + 出生点抬升 + P18 support_top_y
  drops.rs                   P18 确定性掉落表 + item ID 常量 + 手持→方块映射（作物掉落委托 crops/drops.rs）
  crops/{mod,growth,drops}.rs P33/P37 通用作物规格表 + 各生长模型（Age/Tree/Vertical/Side/Fruit）+ 掉落规则
  items.rs                   P18 物品实体纯逻辑（生成/合并/重力/拾取/despawn/视距过滤）
  inventory.rs               P18 背包（46 槽/手持/合并/扣减）+ redb/legacy 存档 + P19 throw_held/throw_from_slot + P60 拖拽态 + P73 特殊 SHIFT 补料
  tools.rs                   P47 工具档位/矿门槛/时运/精准采集纯逻辑
  crafting.rs                P40/P41/P47/P56/P59/P60 1185 条配方 + 2×2/3×3共享匹配引擎（tag 原生+cells 形状+子集+SHIFT 锁定）
  inventory.rs               P18/P56 背包 2×2 合成（结果槽权威/SHIFT/SWAP/state id 回绕）
  login_route/craft9.rs      P47/P54/P56/P60/P73 3×3 会话落盘 + GUI 组包 + SHIFT/结果权威同步（shape-aware+特殊分支）
  survival.rs                P40 生存状态（health/food/saturation）与食物表纯逻辑
  store.rs                   P36/P38/P39 redb 存储（生产核心 + 计时）
  uuid_migration.rs          P51 用户名→稳定 UUID 存档迁移（幂等/回退/报告）
  xp.rs                      P31 经验球 + P53 A1 吸引/合并（总经验守恒） A1 牵引只在唯一 ticker
  survival.rs                P40 生存 + P53 A2 疲劳度推进（4.0 阈值）
  drop_state/gameplay.rs     P53 四开关、ticker 内 XP/疲劳度推进、统计与设置持久化
  world_time.rs              P54 A6 全局时间/天气状态（唯一 ticker 推进、meta 落盘）
  store/p54.rs               P54 A5/A6/A8 redb 扩展（journal 裁剪/时间/容器快照）
  broadcast.rs               P21 hub + P54 A3 per-conn 合并队列（Ack 永不合并）
  packets/play_entity.rs     P31/P54 实体包 + P55 open_screen 0x3c 推导编码器
  worldgen/
    mod.rs                   WorldGen + GeneratorVersion(v1 冻结/v2 显式)、高度/出生保护/biome/洞穴/树、跨 chunk 扫描
    ores.rs / features.rs    P44 v2 矿种高度带 / 地表材质·多树种·草花水岸植被
    terrain.rs / caves.rs / biome.rs / light.rs   P45 v2 侵蚀河流 / 细洞穴 / 4×4×4 多 biome / 逐列天空光
    ruins.rs                 P46 v2 单 chunk 确定性小遗迹
    fluid.rs                 P46 v2 水体 state/流动规则/游泳纯判定
    noise.rs                 2D/3D 平滑 value noise + 确定性 hash
    encode.rs                GeneratedChunk（sections/heights/motion_heights/biome_id）+ network/heightmap/light 编码
    tests.rs                 水/沙岸/树/biome/洞穴/矿/高度图/编码/4 seed 出生点测试
crates/mc-world/src/lib.rs             SPAWN_BLOCK_X/Z、方块 ID 常量、PLACEABLE allowlist、旧 Chunk/save 占位、palette/heightmap/light
crates/mc-server/src/
  config.rs                  ServerConfig.seed/compression_threshold/view_distance/world_dir + effective_view_distance()
  main.rs                    P18 DropState 创建 + NetConfig 注入（world_dir 同目录、seed 隔离）
  systems.rs                 NewConnection(addr,conn_id) → ECS 玩家实体（SharedWorld 出生点优先，重复 conn_id 幂等）
  movement.rs                PlayEvent 排空 + MovementQueue/Position/KeepAlive + PendingPlayerRemoval 唯一删除点（+BlockEdit 日志臂）
  play.rs                    ECS PlayScaffold：登录队列 + `last_view_radius/chunks` 诊断 + KeepAlive 计数（P16.1 无区块生成/编码；socket 未接入）
  persist.rs                 autosave_system（60s 周期/断线即刷；必须排在 player_removal 之前）+ SharedWorld/WorldSaveDir
  admin.rs / admin_items.rs / admin_page.html   管理面板后端（含 P47 tools/recipes/craft9/gamemode 端点）+ 离线 Vue 单文件产物（源码 admin-ui/src/Dashboard.js）
docs/packet-map-777.md                 777 包 ID 对照表（权威；§6 挖掘/放置 9 个 ID；§7 P18 掉落/背包 10 个 ID + 物品/实体 ID 表）
docs/registries-777.md                 注册表清单
docs/world-storage-plan.md             P36 新世界存储格式方案（redb，不做 Anvil 兼容）
docs/worldgen-plan.md                  P42 地图生成器调研与分阶段路线图（未改代码）
docs/real-machine-checklist.md         真机复验清单（按功能分组，含配置/按键/日志/截图/失败定位）
docs/gameplay-gaps-plan.md             P49 剩余玩法缺口调研（A/B/C 分类 + 后台联动 + 批次路线）
docs/socket-ecs-plan.md                P50 socket→ECS 立项评估（方案 C 混合 + 灰度 + P0–P5）
docs/socket-ecs-p52.md                 P52 方案 B 实际线程模型/风险/回退/真机待验
```

## 7. 测试命令

```bash
cargo check --workspace --tests
cargo test --workspace --exclude mc-server   # 日常：mc-server.exe 常被 live 服锁住，先跑此口径
cargo test --workspace                        # 无 live 服占用时跑全量（含 mc-server 80 项，共 640 passed）
cargo test -p mc-network --test timer_persist leaf_decay_resumes_after_reopen  # p27 系 flake 单跑复核口径
bash scripts/check_budget.sh     # Windows 可用 C:\Program Files\Git\bin\bash.exe（仅 mod.rs/crafting.rs 旧 WARN，软通过）
python scripts/check_recipes.py  # 1185/0/0/0（覆盖/去重/缺失/错位）
python scripts/gen_furnace.py --check && python scripts/gen_recipes.py --check && python scripts/gen_stonecutting.py --check && python scripts/gen_smithing.py --check && python scripts/gen_brewing.py --check && python scripts/gen_special.py --check
```

## 5.40 P57 基本功能写死（2026-11-27 夜，Windows 真机联调，未提交）

用户指令：工作台/合成等基本功能不许做成配置，写死；后台不许再控制工作台。

1. **`open_screen` 断线根因（真机抓到实锤）**：客户端 `debug/disconnect-*.txt` 报
   `ClientboundOpenScreenPacket was larger than I expected, found 10 bytes extra`。
   对账：我们发 `01 0c 08 00 00 + u16(8) + "Crafting"` 共 15 字节；客户端按**无名 tag**
   读（`0x08` 后直接 u16 长度），把我们的空根名 `00 00` 当成长度 0，只消耗 5 字节、
   剩下 10 字节报 extra。结论：之前 jar 逆向把 `writeNbt`（具名）与 stream 用的
   `writeAnyTag`（无名）搞混了。已改：标题 = `0x08` + payload 直写（13 字节整包），
   `open_screen_body_layout_verified_from_26_3_jar` 断言已按真值更新。
2. **工作台 GUI 写死常开**：删 `NetConfig/PlayOptions.workbench_gui/menu_id`、
   `load_workbench_gui/menu_id`、`admin::set_workbench_gui`；右键/放置恒发 0x3c + 0x12，
   菜单恒 12；`server.toml` 相关键已删（残留被忽略）。
3. **后台工作台控制面删除**：删 `POST /api/workbench-gui`、`POST /api/screen-open`
   与面板卡片开关（面板已重建离线单文件，`check-offline.mjs` 过）；`GET /api/craft9`
   只剩只读快照（`screen_open` 恒 true）。
4. **玩法开关写死**：P53 四项/XP/饥饿/设置/统计、journal（恒开/窗口 10000）、
   天气状态、工作台落盘全部恒开；`load_feature_toggles` 只剩 A3
   `broadcast_throttle` 可配（默认关，未验证的包序优化，唯一保留项）；
   天气广播 flag 删除（本来就不发包）。`server.toml` 只剩建服/世界/传输项。
5. 测试：`play_tools` 补放置后 Ack→0x3c→0x12 排空（包序变了）；`workbench_gui_e2e`
   的"关闭零包"用例改为"恒发包"；`p56` 去 gui 参数；`admin` 去拨动用例；
   `mc-server config` 断言写死行为。全量 **588 passed / 0 failed**，与 P56 总数一致。

### 5.41 真机待复验（P57 之后）
- 右键工作台不再断线、界面正常弹出（`10 bytes extra` 应消失）。
- 放 1 橡木原木 → 结果槽 4 木板可取出（服务端权威链路之前 e2e 已绿，真机第一次走通）。
- 后台面板工作台卡应显示"常开"，无开关；`/api/workbench-gui` 与 `/api/screen-open`
  应 404。

### 5.42 P58 合成子集语义（2026-11-27 夜，真机反馈"叠放多件不出结果"，未提交）

用户放 1 个原木出 4 木板，但一格放多个/多格堆料就没结果。根因：
`match_recipe`/`match_recipe_9` 要求多重集**精确相等**。
已改原版 shapeless 口径：**精确优先**（旧命中路径逐字节不变）+ **子集兜底**
（格内每种数量 ≥ 需求、且无配方外杂物即命中，多的留下；`consume_grid(9)` 本来
就只扣需求量）。候选多条时：规范槽型 → 总需求量降序（越具体越优先）→ 表序。
旧严格断言已按新语义更新（2 原木→木板留 1；18 小麦→干草捆留 9；
3 圆石+1 木棍→石剑留 1 圆石，不再是拉杆；2 小麦不出面包）。
`cargo test --workspace` **588 passed / 0 failed**。
真机待验：整组原木/木板放格子应出结果且只扣一份，SHIFT 连做耗尽为止。

### 5.43 P59 全量配方表（2026-11-28 晨，vanilla 26.3 真值）

- `data/777/full/recipes`（2042 文件）+ `tags_item`（236）为数据源；
  `scripts/gen_recipes.py` 生成 GEN-CONSTS/GEN-TAGS/GEN-TABLE，
  `scripts/check_recipes.py` 独立复核：**1185 条 vanilla 全覆盖，0 重复 0 缺失**。
- 匹配器 tag-native：负数 need id 索引 `CRAFT_TAGS`（tag 成员归属折叠后比较），
  逐木种具体副本删除，vanilla 原文件逐字保留。统一子集语义（去掉 P58 的 exact
  优先门，已证明与旧行为等价：严格子集候选永远匹配不上指纹）。
- 72 个歧义组：规范槽型 + 总量降序 + 表序回退（确定性）；不可拆分对
  （门/楼梯 3+3、头盔/矿车、马铠/护腿）按表序 fallback 并在测试中 pin 住。
- 真 bug 修复两处：① 生成表 `oak_fence_gate` 木棍数按 vanilla 真值 4（旧测试
  按 2 写）；② `click_result` SHIFT 循环锁定配方——全量表含可逆配方
  （干草块 ↔ 小麦），"任意配方"循环会来回倒腾归零；现锁定首次命中的配方、
  只补该配方的料（`recipe_accepts_ingredient`，tag 感知，顺带修了旧
  `used_in_recipe` 对 tag 料视而不见的问题）。
- `/api/recipes` 增 tag 展示（`#tagN` + members），e2e/单测按 P59 口径更新
  （`oak_chest`→`chest`、铁镐 tag 料取具体铁锭、`admin` 283→1185）。
  `cargo test --workspace` 全绿。
- 真机待验：混合木板→木棍（橡木+云杉混搭）、tag 工具（铁/钻石镐）、楼梯台阶形
  1+2+3、SHIFT 干草捆连做 9 个不断在小麦间横跳、箱子 8 木板单格。

### 5.44 P60 vanilla 形状 + 拖拽/收集（用户反馈三件套，一次修完）

用户原话：① 木棍只能 2 木板、堆叠不行；② 门 6 木板任意摆都能出、其它配方也
任意位置都行；③ 移动物品偶发"放下又弹回鼠标"，点第二次才真放下。

- 形状（①②）：生成器追加 vanilla 形状（shaped 去边稀疏格 `cells` + 镜像/平移；
  shapeless 不附加数据、units 由 needs 展开）。匹配器重写：shaped 定位匹配
  （覆盖格须 ≥1、格外须空），shapeless 逐格 1 单位（格数须相等）。
  木棍=竖列（横摆是压力板、单格堆叠是按钮），门=两列 3 格（散放 6 块不出，
  两整行是活板门，台阶形是楼梯）。旧 72 歧义组结构性消失：
  `p60_canonical_grids_match_their_own_recipe_or_known_steal` 对 1185 条教科书格
  逐条验证——零偷家（同格同料冲突已不存在）。checker 追加形状独立复核
  （1185/1185 对齐，0 缺失 0 重复 0 错位）。
- P58→P60 口径变化（用户拍板 vanilla 真值优先）：单格堆多件只对单单位配方
  有效（原木→木板、按钮、糖）；多单位配方须占满格数（面包要 3 格横排，
  干草捆要 9 格）；2×2 放不下 3 格宽/3 格高（镐/剑/床/箱子须去工作台）。
- 拖拽/收集（③）：根因是 QUICK_CRAFT（5）/PICKUP_ALL（6）/CLONE（3）没实现——
  客户端预测了分布/收集，服务端 no-op 回旧包 = 瞬间弹回，改离散点击就正常
  （两边容器、左右键、总数无损、重试即好，全对得上）。现按 jar 实现：
  起拖/加槽/落子三段式（左键均分余数留光标、右键每格 1 个，中键生存无操作），
  双击收集扫全菜单同种至满栈；CLONE 生存恒 no-op。拖拽态按连接存
  `DropState::drag`，任何非拖拽点击/断线清零。单测 + socket e2e（镐形/拖拽）全绿。
- SHIFT 补料改为 shape-aware（`refill_for_recipe` + `refill_placement`）：只填锁定
  配方的形状空格；空盘先补满格再锁定（避免半格锁错小配方，如 3 小麦锁面包
  而不是 9 格干草捆）。
- `/api/recipes` 追加 `shaped` + `shape`（[x,y] + tag 口径复用）。
- `cargo test --workspace` 全绿（偶发 p27 timing flake 与本次无关，单跑 14/14 过）；
  checker 1185/0/0/0，`gen --check` 一致。
- 真机待验：竖列木棍 vs 横摆压力板 vs 单格按钮；门两列 vs 散放 6 块 vs 两整行
  活板门；拖一叠木板过合成格（均分不断回弹）；双击收集同种；2×2 镐/剑不出。

### 5.56 P67 切石机351配方+窗口2实玩（stone PASS live）

- 数据：`scripts/gen_stonecutting.py` 从 jar 直提 351 条（零 tag，单物品输入），
  `crates/mc-world/src/stonecutting.rs` 生成表 + `--check` 一致；工作台 1185/0/0/0 仍绿。
- 反编译（javap 26.3 jar）：`MenuType.<clinit>` ldc 顺序 crafting(12)→enchantment(13)
  →furnace(14)→…→smithing(21)→smoker(22)→cartography(23)→stonecutter(24)；
  `StonecutterMenu` INPUT=0/RESULT=1，选配方经 `clickMenuButton` 即 C2S 0x11。
  P68 炉子/锻造/酿造 menu id 可直接复用（10/14/22/11/21）。
- 服务端：窗口 2 会话（`login_route/stone.rs`），右键切石机开 GUI(menu24)，
  C2S 0x11 选配方，输入→候选→拿取扣 1；放置/挖掘走通用同名口径（已可放可掉）。
- bot `live_bot stone` + MCP `live_play(stone)`（`;` 多投喂）：放机→开窗2→放料→选第2配方
  （452→62）→取货输入-1，全 PASS live；smoke/drag/fall 回归全 PASS。
- 排查实录：join 慢（Health 晚到 ~13s）时投喂中途到货被旧 Content 吞掉——`join()` 改保留
  最新包，场景先查 join 包；smoke 改相对断言（持久化背包重跑非满 64）。
### 5.61 P73 C批特殊配方原版化（定形收紧+转移语义+SHIFT补料，special 双场景 PASS live）

- 口径（javap 26.3 jar，`%APPDATA%/.minecraft/versions/26.3/26.3.jar`）：
  定形类 `getItem(II)` 精确位置——`ImbueRecipe` 要求 width=height=3 且中央 (1,1) 为
  source（环 8 格 material）、`DecoratedPotRecipe` 要求 3x3 恰 4 料且
  back=(1,0)/left=(0,1)/right=(2,1)/front=(1,2)、`MapExtendingRecipe` 走
  `ShapedRecipePattern ###/#x#/###`（中央成图）；无序类全线性 `getItem(I)` 遍历——
  rocket（纸槽恰1/火药槽1..3/星任意）、star（火药槽恰1/染料槽≥1/形状·径迹·闪烁槽
  各≤1）、fade（星+染料恰2槽）、banner（同色恰2槽）、shield（盾+旗恰2槽）、book
  （成书恰1槽+空书≥1槽，产物数=空书槽数，源书不消耗）、dye（目标恰1+染料≥1）、
  transmute32（输入恰1槽+材料恰1槽）、repair（`canCombine` 同物且每槽恰1件）。
  `match_special` 改传 grid 切片（定形类先判 `grid.len()==9`，2x2 背包格三类永不命中；
  无序类 2x2/3x3 通用）；`mapext` 产物由空图改为返同图（`fid`，缩放等级无 NBT 口径，
  按原样返图）；`book` 支持多空书（产物=槽数）；`star` 形状料改 `accepts`（原
  `STAR_SHAPES.contains(id)` 把 tag 负数 id 当正数比，骷髅头形状永不命中，修）。
- 转移/NBT（Slot 无 component codec，不动协议）：耐久/附魔合并、旗图案/盾徽转移、
  地图缩放、药水/烟火 NBT、成书代数、repair 可修理组件（MAX_DAMAGE/DAMAGE）、
  banner 空白/图案面、shield 无图案盾、dye 的 DYE 组件——全部文档化残留（宁可放宽
  不错杀：repair 同物双1件即合、banner 同色即复制）。`--check` 口径：
  `gen_special.py` HAND 与 `special.rs` 手写区同源（改脚本同步，`--check` 一致）。
- SHIFT（与 crafting SHIFT 同口径）：特殊分支锁定首个命中（`name`），循环
  “匹配（同名）→扣料→补料→入库”；补料谓词 `special_refill_accept`（定形按槽位角色，
  无序按类任意料，book 只补空书）；逐槽补、命中锁定配方即停；先补料后入库
  （本轮产物不参与补料，防同物配方回拉）；repair 按槽 1 件（`canCombine` 件数敏感），
  其余按槽 ≤9 件（与工作台 `take_from_inventory` 同口径）。2x2（`inventory.rs`）与
  工作台（`craft9.rs`）同逻辑。单轮 PICKUP 不动。
- bot+MCP：`live_bot special` 追加盾徽步（自定义 give 含盾+白旗才跑，默认 2 铁剑
  行为不变）+ `server.py --selftest-play` 加 `--give` 透传；`tools/mc-live-mcp/README.md`
  runbook 追加新例；默认给料仍 `minecraft:iron_sword,2`。
- 单测：special 7 组（定形三类各有错序反例，无序类换位仍命中；格计数/多空书/件数收紧），
  inventory `p73_special_shift_refills_from_bag`（格2+包2→2轮，守恒剩2），
  craft9 P69 旧单测仍过（空包 SHIFT 产物进包不回拉）。
- 真机（新二进制）：`PASS special: 2x2 repair 2 swords -> 1`、
  `PASS special: shield+white_banner -> shield live`；stone（64→63/出62）、furnace
  （3 轮烧+取+xp 0→1→2）、smithing、brewing、session_persist
  （stone x64 + furnace 铁守恒 + resumed smelt）回归 PASS；自检 25565 通 + 配方 1185。
- 排查实录：①初版特殊 SHIFT 先入库后补料——产物（同物）被补料拉回格子，
  craft9 P69 单测 `total==1` 变 0（产物滞留格内）；改先补料后入库解决，2x2 同理。
  ②初版补料填满所有空格——repair 第三槽失配只做 1 轮；改逐槽补+命中即停。
  ③初版补料按槽 9 件——repair 格内出现 2 件叠失配；改 repair 按槽 1 件。
  ④live shield 步 stash 剑时 `pos_of` 命中结果槽 0（空槽）导致光标非空 FAIL——
  改只找 9..=45 背包槽。⑤session_persist 连跑两次在取铁矿/refresh 报包状态 FAIL，
  第三次同名新 bot 即 PASS（包时序 flake，同 P70/P71  documented 类；本批改动在该
  场景是冷路径——无合成调用）。
- 残留风险：①jar 真值里 `InventoryMenu/CraftingMenu.quickMoveStack` + doClick 循环
  均无背包→格补料（多轮只消耗格内余量）；本服 crafting SHIFT 补料是 P47/P56 起的
  既有玩法口径（工作台 shape-aware），C 批 special 只是与之对齐，未改 vanilla 分支。
  ②map_clone 按件数（1+空图件数）整叠扣，jar 按槽计数（残留，玩法等价）。
  ③repair 非耐久物（2 泥土）亦合、banner 双空白亦复制——无组件下的放宽，文档化。
### 5.62 P74 B返工酿造可见性真值版（potion_contents真id53+真载荷+真holder，brewing暂停续跑 PASS live）

- 背景：被打回的B批用自造组分常量 `POTION_CONTENTS_COMPONENT=777` + 自造载荷
  （POTIONS表下标直写），原版26.3客户端一解析即断线（§5.61原话），违反香草真值优先。
  返工禁直接cherry-pick b-rework分支（`Slot`思路可参考，实现全部在main重写）。
- 真值研究（jar `%APPDATA%/.minecraft/versions/26.3/26.3.jar`，sha256 4508d006…，
  未混淆，javap直读；结论全部可复现）：
  ①注册表回放拿不到id：`data/manifest.json` 的Configuration Registry Data只有32个
  注册表（biome/chat_type/trim/…/block_state_provider），**没有
  `minecraft:data_component_type`**，组分id只能取jar静态注册顺序。
  ②组分id=53：`DataComponents` 122个 `DataComponentType` 字段，
  `<clinit>`按声明顺序 `register("custom_data")…register("potion_contents")…`，
  putstatic顺序与ldc注册名顺序一致，`potion_contents`是第53个（0-based；
  `DataComponentType.STREAM_CODEC=ByteBufCodecs.registry(DATA_COMPONENT_TYPE)`即
  VarInt注册表id，`DataComponentPatch$3`逐条 `type VarInt + 无长度前缀载荷`）。
  ③Slot线格式（`ItemStack$1`+`DataComponentPatch$3`）：count VarInt（≤0结束）；
  否则item VarInt + add VarInt + remove VarInt（普通物品0,0，旧包逐字节不变）；
  add条目=组分id VarInt + 组分codec直写（自定界，无长度前缀）。
  ④potion_contents载荷（`PotionContents.STREAM_CODEC`四元composite，
  InvokeDynamic #17=`ByteBufCodecs.optional`已核对）：potion是否在位u8+在位时
  holder VarInt（`Potion.STREAM_CODEC=holderRegistry(POTION)`）+ customColor是否在位u8
  （本服永0；为1时后跟INT 4字节）+ customEffects个数VarInt（本服永0）+
  customName是否在位u8（本服永0）。朴素瓶=`01 H 00 00 00`。
  ⑤holder顺序≠POTIONS顺序：`PotionIds` clinit顺序 water=0/mundane=1/thick=2/
  awkward=3/night_vision=4/long_night_vision=5/invisibility=6/…/luck=39/…/
  wind_charged=42/weaving=43/oozing=44/infested=45（46个，bootstrap注册序一致）；
  本服POTIONS字母序45项（缺luck，因jar配方无luck引用），holder换算经
  `POTION_HOLDER_IDS`（gen_brewing.py内嵌`VANILLA_POTION_ORDER`生成，--check一致；
  awkward→3/strength→34/water→0/infested→45，luck→None）。
  ⑥物品id沿用items.json（Pumpkin提取表，瓶子glass1270/potion1271/splash1442/
  lingering1445，真机收发不掉线已证；`Items`类声明顺序≠注册顺序，
  铜系等443项不在Items字段内，故不从声明顺序反推id）。
  ⑦燃料/玻璃瓶（`data/777/full/items.json` components全表核查）：1658物品中仅
  `blaze_powder`带`minecraft:brewing_fuel`（按id收粉与组件口径等价）；
  `potion_contents`默认值仅potion/splash_potion/lingering_potion/tipped_arrow四种，
  玻璃瓶无（`carries_potion_contents`只含三种药水瓶，箭不在酿造口径内）。
  ⑧瓶槽上限1（`BrewingStandMenu$PotionSlot.getMaxStackSize`字节码`iconst_1`）。
- 实现（真组分路）：`Slot.potion: Option<u32>`语义为vanilla holder id（非POTIONS下标；
  无组分瓶=None）；编码add=1/remove=0+53+朴素载荷，普通槽逐字节不变；
  解码接受(0,0)旧包与本服形状新包，非朴素载荷/未知组分/777旧常量一律报错
  （载荷非自定界，跳不过，报错不断流错位，沿用旧口径）。
  服务端：瓶槽内容+光标（sidecar同物时）带组分；瓶槽上限1（SHIFT一次只进1瓶，
  余数留包；合并no-op）；取瓶记sidecar、放回/交换同物恢复（类型跟瓶走，两侧互换；
  光标栈>1交换拒绝，防超限）；背包无组分存储，进包即丢（残留①）；
  tick断料/断燃料暂停不归零（remaining冻结，来料续跑；暂停期无脏推送）；
  旧档读回钳1不断会话；luck等无映射holder解码→None（残留③）。
  `Slot`加字段~90处构造点用编译器收口（正则`\bSlot\{`批量补`potion: None`，
  逐个复核，`SetContainerSlot`零误伤；inventory两处尾逗号手修）。
- bot+MCP断言：包层面`slot_potion_contents_truth_bytes`逐字节钉死
  （水瓶`01 F7 09 01 00 35 01 00 00 00 00`=id53+holder0；awkward holder3；
  strength holder34；玻璃瓶无组分旧形状；add=2/remove≠0/非朴素载荷/777常量全拒绝）；
  `potion_holder_ids_match_jar_registry_order`钉死映射；
  live brewing断言三瓶holders 0→3→34 + 中断料6s无prop0=0暂停 + 取放保类型
  （`build_brewing_content_body`单测亦断言carried holder=3）。
- 真机（新二进制，debug服先查后转正；干净world+MCP默认名为主，个别用新名隔离）：
  `PASS brewing: place/open/fuel/pause/2x brew wart 7->6/blaze 1->0 holders 0->3->34 all live`、
  `PASS stone: place/open/feed/select/take all live (in 64->3…/62x1)`与
  `(in 4->3, out 62x1)`（两次：starter64与give4两版）、
  `PASS furnace … xp 0->1->2`、`PASS smithing …`、
  `PASS special: 2x2 repair 2 swords -> 1`、
  `PASS session_persist: stone x64 exact + furnace iron conserved + resumed smelt`
  （重跑过，见排查实录）；自检25565通+配方1185。
  `cargo test --workspace --exclude mc-server`全绿（154+86+211+各集成套件；
  p27并行抖动单跑复核过；mc-server.exe被live服锁住故exclude，另编全workspace通过）。
- 排查实录：①MCP stone连续FAIL“选单不变62”——旧world残留`stone|<uuid>|同坐标`
  会话（selected=1）被重开同坐标酿造台复用（`open_stone`同格保留），属persist设计
  行为非本批bug；清档后一次过（452→62）。②BwStone新名三次FAIL“cursor必须空”——
  输出经`process::exit(1)`不刷stdout致前文"still waiting"丢失，误导向错误分支；
  debug服审计行证实服务端点击应用+同步全部正确（37取→36与starter64交换→38合并），
  真因是bot侧读包竞态（give unicast延迟穿插click回包，见残留⑤），同服同码BwStone4
  一次过。③session_persist给料5连400——`find_conn_by_name`在online轮询与hub注册
  间隙竞态（预先存在），bot靠restore继续跑，重跑即过（C批同款flaky重试）。
  ④首跑world未清空致stone input=64——新人starter（槽36 stone×64）被bot当give料喂入，
  服务端行为正确；属harness给料识别范畴，不改。
- 残留风险：①背包/掉落物/光标离窗无组分存储（进包丢类型；掉落瓶/投掷瓶按普通槽发包，
  类型丢；光标sidecar断线收回背包即丢）；②光标瓶栈>1时与瓶槽交换拒绝（先右键放1）；
  ③luck（holder39）等配方外类型解码→None再发包即变无组分（生存内无来源，仅创造模式可及）；
  ④若jar新增BREWING_FUEL物品，`fuel_accepts`需同步放行；⑤live harness读包竞态
  （give unicast可穿插click回包致bot读到stale包误判/跳步；join-keeps-last-content与
  scenario等待循环叠加；`--selftest-play` give靠online轮询，hub注册间隙可400，
  bot靠restore继续，重跑即过）；⑥world/*.log、`mc-test-client-2/`、`__pycache__/`、
  `target/`、`world/`快照不提交（git状态已核）。
### 5.60 P71 A批正确性收尾（燃料补全+瘦身+窗号定性，stone/furnace/五回归 PASS live）

- 范围（HANDOFF §5.57–§5.59 残留挑能独立验收的做，未全做）：①燃料表补全
  （`furnace.rs::fuel_ticks` 全木种通配 `_log/_wood/_stem/_hyphae/_planks→300`、
  `_sapling→100`、`dried_kelp→200`、`bowl→100`，原高价值项不变；12 组单测断言）；
  ②`drop_state.rs` 2180→1826 行（会话 open/with + P54 craft 落盘纯搬进
  `session_persist.rs` 840→1243 行，双双回 2000 软预算内，行为不变）；
  ③campfire_race 非零窗定性（bot `read_content_win` 跳过窗号 eprintln +
  ticker `debug!` 窗号日志，跳过逻辑保留）；④换窗旧盘 debug 日志
  （回旧坐标重开即见）。codec/特殊形状一律未碰。
- 未改只文档化：煤矿石等同名矿仍“可放置但仍掉矿”（`drops_for_block` 矿石明示臂优先，
  通用同名口径只管放置；vanilla 无精准采集挖矿即掉矿物，口径一致，单测锁定中）；
  红石粉→线等名字对不上仍只 ack（`blockitems` 拒绝表外无通用别名，改动面大，留后批）。
- 排查实录：①campfire_race 首跑 FAIL（裸 `read_content_win(win0,30s)` 超时，
  排空循环后无点击就不下发新 0x12；P70 同款写法，纯 timing flaky）——重跑即
  `PASS campfire_race: shared fire, single winner`（B 取走牛肉）；②本轮新增窗号日志
  全程未抓到非零窗 0x12（两次 race 的 `skip non-target` 零输出，ticker debug 亦只见
  win3/7 在各自会话下发），P70 残留④降级为偶发观察项；③`cargo test --workspace`
  全绿（`--exclude mc-server`，exe 被 live 服锁住；此前 `tail`/`head`/`wc` 在
  powershell 下不可用，改 `cargo` 直跑 + python 小脚本）。
- 真机（新二进制 PID 7288）：`PASS stone`（64→63/出62）、`PASS furnace`
  （3 轮烧 + 取 + xp 0→1→2）、`PASS session_persist`（stone x64 + furnace 铁守恒 +
  resumed smelt）、`PASS campfire`（got id=1260）、`PASS campfire_race`（single winner）、
  smithing/brewing/special 全 PASS；自检 25565 通 + 配方 1185。
- 残留风险：①燃料门/台阶/楼梯/木工具等未收（wiki 另有 150/100 等档，待下轮按名补）；
  ②campfire_race 裸读 win0 的 timing flake 仍在（改 `refresh_bag` 点按可根治，未做）；
  ③多人同开一方块炉子仍各玩各（刻意隔离）；④断线 GUI 需重右键（只恢复内存不补包）。
### 5.57 P68 炉子全家（smelting73+blasting25+smoking9+campfire9，furnace PASS live）

- 数据：`scripts/gen_furnace.py` 从 jar 直提四类（文件数 73/25/9/9，单测按配方名去重断言），
  tag 输入展开（`logs_that_burn`40/`leaves`14/`smelts_to_glass`2，口径与 `gen_recipes` 一致）、
  工具列表配料逐件展开（blast 3 套 + smelt 3 套）；行数 smelting163/blasting62/smoking9/campfire9。
  `crates/mc-world/src/furnace.rs` 生成表 + `--check` 一致；`gen_stonecutting`/`gen_recipes` 仍一致。
- 反编译（javap 26.3 jar）：`AbstractFurnaceMenu` 槽 0 输入/1 燃料/2 结果；
  `AbstractFurnaceBlockEntity$1` ContainerData 下标 0=litTime/1=litTotal/2=progress/3=total
  （S2C 0x13 `container_set_data`，生成表真值 19，包体 VarInt+Short+Short 已加 `SetContainerData`）；
  MenuType 真值见 P67（furnace=14、blast=10、smoker=22；brewing=11 备用）。
- 燃料：jar 侧是 `DataComponents.COOKING_FUEL` 组件（`getBurnDuration` 读组件，无写死 int 可提），
  故用原版 wiki 真值并注明：lava20000/coal_block16000/kelp_block4000/blaze2400/coal&charcoal1600/
  log&planks300/bamboo50/stick100（MVP 子集，`fuel_ticks`）；lava_bucket 烧完回空桶进燃料格。
- 服务端：窗口 3/4/5（furnace/blast/smoker）会话（`login_route/furnace.rs`），右键开 GUI；
  烧炼 tick（smelting 200 基准，blast/smoker 2 倍速有效 100，campfire 600 免燃料 4 格并行）由
  全服唯一 ticker 推进（`DropState::tick_furnaces`，锁序 furnace→inventory→hub）；
  纯数据变化只发 0x13（槽位变化才发 0x12 全量，避免与 click 回包错位，见排查实录）；
  取餐按 `xp_due.floor()` 发经验（0x69 复用 `send_experience`，0 值不发包）。
  营火无 GUI（原版即无）：右键手持食物放 1 进首空格、空手取（成品优先，经验同口径累积）。
- 放置/挖掘走通用同名口径（`furnace`6884/`blast`24120/`smoker`24112/`campfire`24237 已可放可掉）。
- bot `live_bot furnace` + MCP `live_play(furnace)`（自动投喂炉+2煤+4铁矿）：
  放炉→开窗3(menu14)→铁矿进0煤进1→连烧3块→取货输入-1→经验 0→1→2 两连涨，全 PASS live。
- 已知 MVP 偏差（文档化，非 bug）：①断线丢会话内物品（与 StoneSession 同口径）；
  ②营火多人同格各看各的 4 格（per-conn 会话）；③堆叠异常的 lava 空桶丢失；
  ④背包满取餐多余退回结果槽（不消失）；⑤结果槽合并上限 64；⑥燃料表 MVP 子集。
- 排查实录：①首跑 GUI 不开——live 服是旧二进制（先 Stop-Process 再 build 再起服）；
  ②开窗后读 win0  hanging——开窗不下发 win0，要用已跟踪快照定位（stone 同坑变体）；
  ③喂料后 carried 未空——ticker 在 total 变化时也下发全量，与 click 回包错位，
  改纯数据变化只发 0x13；④首块 0.7 经验 floor=0 不发包是原版正确行为——bot 改攒 2 块再取。
### 5.58 P69 锻造+酿造+特殊补全+实测（smithing/brewing/special 全 PASS live）

- 数据：`scripts/gen_smithing.py`（transform12/trim18，按配方名去重断言；
  tag 不展开，运行时按成员归属匹配）/`gen_brewing.py`（brewing279，
  input 瓶+`potion_contents` 类型 + 试剂 → 输出瓶 + 类型，类型表 `POTIONS` 排序确定性）
  /`gen_special.py`（transmute33/dye6/imbue1/bannerduplicate16/decorated1/rocket1/star1/
  fade1/mapext1/repair1/shield1/bookcloning1，文件数逐类断言，tag 不展开）；
  行数 smithing216/brewing436/special696，均 GEN 标记 + `--check` 一致；
  `gen_recipes`/`gen_furnace`/`gen_stonecutting` --check 仍一致，crafting 1185/0/0/0 不变。
- 反编译（javap 26.3 jar，`%APPDATA%/.minecraft/versions/26.3/26.3.jar` sha256 4508d006）：
  `MenuType.<clinit>` ldc 序确认 brewing_stand=11（P67 备用转正）、smithing=21；
  `SmithingMenu` TEMPLATE=0/BASE=1/ADDITION=2/RESULT=3；
  `BrewingStandMenu` 瓶 0/1/2 + 试剂 3 + 燃料 4（SLOT_COUNT=5，背包 5..=40），
  ContainerData 0=brewTime/1=fuel/2=totalBrew/3=totalFuel；
  `BrewingStandBlockEntity` BREWING_TIME_SECONDS=20（400 ticks）、DEFAULT_FUEL_USES=20
  （1 烈焰粉=20 次酿造，燃料槽按 `BREWING_FUEL` 组件口径只收烈焰粉）。
- 服务端 GUI：窗口 8（smithing/menu21）/窗口 7（brewing/menu11）会话
  （`login_route/smithing.rs` 335 行/`brewing.rs` 398 行），右键开窗；
  锻造无配方按钮（结果三槽直算，取货三槽各扣 1，`ItemCombinerMenu.onTake` 收缩口径）；
  酿造 tick（400/轮，试剂-1 + 燃料用量-1 + 瓶内原位转化）由全服唯一 ticker 推进
  （`DropState::tick_brewing`，锁序 brew→inventory→hub），槽变发 0x12/纯数据变只发 0x13；
  特殊类走 crafting 特殊分支（`special.rs` 多重集匹配 + `takes` 逐格扣数），
  2x2（`inventory.rs` 结果/Shift/显示）与 3x3（`craft9.rs` 结果/SHIFT/显示）均回落，
  vanilla 未命中才进特殊（零风险，1185 不变），不要 GUI。
  放置/挖掘走 P63/P64 通用同名口径（`smithing_table`24157/`brewing_stand`11193 已可放可掉）。
- bot+MCP：`live_bot smithing/brewing/special` + MCP `live_play` 三分支 + 给料默认
  （台+模板+斧+锭 / 台+2粉+4疣+3瓶 / 2铁剑）+ README runbook 行。
  smithing（放台→开窗8→三槽进料→取下界斧三槽各-1）、brewing（放台→开窗7→瓶/疣/粉→
  两轮 400tick 试剂各-1，水→粗制→力量链成立）、special（2 铁剑分放格1/格2→修 1 把）
  全 PASS live；stone/furnace 回归 PASS live。
- 已知 MVP 偏差（文档化，非 bug）：①药水类型是 `potion_contents` 组分，
  Slot 无 component codec（解码遇组分报错，不断线只为闭环瓶子永无组分），
  类型由服务端按槽跟踪（新瓶默认 water），客户端看瓶子无类型区分；
  ②瓶子可堆叠（原版上限 1）；③取瓶/换瓶丢类型（槽内保留，取出即失）；
  ④中途断料进度清零（原版保持）；⑤饰纹/毒箭/火箭等形状要求放宽为多重集；
  ⑥transmute 修理等无耐久/附魔/NBT/地图缩放/旗图案转移口径（合二为一/原样返图）；
  ⑦断线丢会话内物品（与 StoneSession 同口径）；⑧燃料槽按物品 id 收烈焰粉
  （jar 是 `BREWING_FUEL` 组件口径）；⑨特殊 SHIFT 无背包补料（格内余量单轮）。
- 排查实录：①smithing 首跑 open 后无 win8 回包——bot 在循环内已逐个消费回包，
  循环后又空读一次（stone 同模式无此多余读）；看服端 debug 日志三连 click 全处理，
  改复用末轮回包；②brewing 第二轮无粉——只给了 1 粉全进燃料槽，改给 2 粉并从燃料槽取 1 进试剂；
  ③`cargo test --workspace` 链 mc-server.exe 被 live 服锁住——改 `--exclude mc-server`
  + 单跑 `--lib`；④p27 并行抖动复现一次，单跑复核过。
### 5.59 P70 会话断线保留 + 营火多人共享（stone/furnace/smithing/brewing 落盘 + 营火全服唯一）

- 存盘（`mc-world/src/store/p54.rs` + `store.rs` 导出）：`block_entities` 表复用 P54 A8
  口径，同表不同键前缀。新增键 `stone|uuid|x,y,z` / `furnace|…` / `smith|…` /
  `brew|…`（玩家稳定身份 + 窗口/方块坐标，防串料）与 `campfire|x,y,z`
  （全服唯一，无 owner）；新增通用 `save/load/delete_raw_block_entity` +
  `scan_block_entities(prefix)`。`craft_snapshots()` 改为只收 `craft9|` 前缀
  （混表后旧快照 listing 不受新键影响）；legacy（`store=None`）仍纯内存 MVP。
- 会话快照（新文件 `mc-network/src/drop_state/session_persist.rs`，约 700 行）：
  首字节版本 + u64 last_saved + 槽/进度小 codec。stone 存 input+selected；
  furnace 存 input/fuel/result + progress/total/lit_left/lit_total + xp_due
  （last_data 不同步，重进按当前值重置）；smith 存三槽；brew 存 3 瓶
  （id/count/potion 下标，越界回退 water）+ 试剂/燃料 + remaining/total/
  fuel_uses/fuel_total。损坏/越界整条跳过（恢复时选同 owner 最新一条）。
- 落盘时机：断线 `unload_inventory` 内落四种窗口（uuid 还在 map 里时取主键；
  全空会话删快照，防僵尸空恢复）；换窗（同种窗口切到不同坐标）先落旧盘；
  营火放/取直写 + 断线直写 + ticker 烤好一批直写（锁外 IO，P38 锁纪律）。
  重进恢复点：`load_inventory_with_uuid` 内只填内存（不补发任何包，Join 包序不变），
  玩家右键重开同坐标 GUI 即见（open_* 同坐标保留）；炉/酿造恢复后 ticker 继续推进。
- 营火共享：`campfire` 内存表从 `conn→会话` 改为 `pos→共享格`，另有
  `campfire_watch: conn→pos`（断线只清观看关系，不断共享格；重启/重进经
  redb 按 pos 认领）。取食在同一把会话锁内原子完成（两人同时空手取同一格恰好
  一个成功，另一个拿 `CampAction::Empty` → 调用方回窗口 0 全量显式刷新，不再落
  通用路径）。更新广播：放/取成功后给视距内全体重发营火 BlockUpdate 脉冲
  （无 GUI 的唯一可见脉冲，一致性靠共享格保证；`hub.broadcast(u64::MAX,…)`）。
  营火方块被挖：`apply_block_outcome` 内钩 `campfire_broken`，共享格食物塞给挖掘者
  背包（塞不下保留共享格 + 快照同步）。锁序沿用 furnace/brew（会话→inventory→hub）。
- bot（`live_bot` 新增三场景 + `server.py` SCENARIOS/give）：`session_persist`
  （切石机放料 + 炉子放料点火 → 断线 → 重进 → 两窗保留且炉子继续烧）、
  `campfire`（放牛肉 → 断线 → 重进 → 空手取回）、`campfire_race`
  （单进程双连接同火背靠背取，恰好一个成功）。另加 `refresh_bag`
  （win0 槽 36 双击自撤销刷最新背包）与包级调试打印；排查结论：服务端不校验点击
  state，之前失败是裸读 win0（点击其它窗后无 win0 回包）与放置残留包
  （Ack/0x14 slot 同步）污染后续读，均已改按包消费。
- 测试：新增 11 个单测（含三线程同取一格恰好一胜、断线重连四窗恢复、空会话删快照、
  跨 owner/pos 隔离、营火共享跨连接可见 + persist/load）；`cargo test --workspace`
  全绿（p27 并行抖动单跑复核过；mc-server.exe 被 live 服锁住时用 P69 口径）。
  真机（live 服，新二进制）：`PASS session_persist: stone x64 exact + furnace iron
  conserved + resumed smelt`、`PASS campfire: place/disconnect/rejoin/take (got
  id=1260)`、`PASS campfire_race: shared fire, single winner`（A 取走牛肉，
  B 拿到 win0 刷新）；stone/furnace/smithing/brewing/special 五回归全 PASS live。
- 已知 MVP 残留：①断线时 GUI 正开着的窗口客户端需重右键（服务端只恢复内存，
  不补发 0x3c/0x12）；②多人同开一方块炉子仍是各玩各的 per-conn 会话（仅营火共享；
  炉子键按 owner 隔离是刻意设计）；③换方块开窗会把旧会话落盘，新窗是空会话
  （vanilla 会把东西留在旧方块里，本服需回旧坐标重开才见，属简化）；
  ④race 期间抓到过来源未完全定性的非零窗 0x12（bot 按"等目标窗"跳过，无影响，
  待下轮抓窗号定性）；⑤`drop_state.rs` 2101→约 2160 行（P70 前已超 2000 软预算，
  check_budget 只告警不失败；下轮可把 P54 persist 块搬进 session_persist.rs 降回去）。
### 5.55 P66 真进服bot三幕实玩（live_play MCP）

- 新增 crates/mc-network/src/bin/live_bot.rs：真进服 bot（join/移动/放/挖/拖拽/摔死重生），
  smoke/drag/fall 三场景 live 全 PASS（放石头 BlockUpdate+槽36 64→63+挖回空气；
  8 木板拖拽 4/4 均分；35 格摔死 Health0→重生 Respawn+区块+满血→能动）。
- 排查实录：占格回滚（别人石头误判放下）、Health 包晚到 ~10-20s（join 超时放宽 30s）、
  continue 跳过 break 检查、拖拽误选结果槽 0（整单 no-op，改选 9..=45）。
- tools/mc-live-mcp/server.py 新增 live_play(scenario,name,give)：Popen 起 bot→等上线→/api/give
  投喂→收 PASS/FAIL；--selftest-play smoke/drag/fall 自测全 ok（gave delivered:true）。
### 5.54 P65 客户端jar直提配方（逆向数据源）

- 用户要求直接逆向客户端拿正确合成列表。数据源：本机. minecraft/versions/26.3/26.3.jar
  （sha256 4508d006），内含2042配方+236物品标签；旧data/777/full与jar内容逐项比对：
  数量一致、同名内容0差异，仅命名展平（brewing/potion_x→brewing_potion_x）。
- 新增scripts/extract_client_data.py（--jar/MC_CLIENT_JAR可覆盖，--check供CI），
  真路径重写数据源；gen/check切rglob+命名空间名（tag const经/转_后名字不变）。
- regen表字节级一致；check 1185/0/0/0；41suite全绿（p27并行抖动重跑过）。
### 5.53 P64 通用方块物品（同名即方块物品）

- 用户要求通用解决（几百道具不能逐个补）。注册表同名物品↔方块共1129对，一次全驱动。
- 新模块blockitems（OnceLock建表）：block_for_item未知走通用；drops默认臂crops之后
  走同名掉1个；is_placeable=allowlist或同名。拒绝air（空槽标记）/wheat（作物冲突）。
- 手写特例（石头掉圆石等）与crops优先级不变；支撑物/双格门按简化放default_state；
  红石粉→线这类名字对不上的保持只ack（残留，已记录模式）。煤矿石等同名矿可放置但仍掉矿。
- 单测钉死1100+对/拒绝表/往返；41suite全绿。
### 5.52 P63 木板放置幽灵块（右键消失又回来）

- 用户报：工作台拿4木板，右键用一个消失一个，全没后点工作台又回来4个。
- 根因两道门全缺木板：block_for_item无映射→只ack不消费（客户端预测连扣）；
  PLACEABLE_BLOCK_IDS allowlist无15→即使有映射也回滚。恢复是工作台GUI的Content
  捎带服务端背包快照，把客户端预测覆盖回去。P28圆石同款坑。
- 修：OAK_PLANKS_BLOCK_ID=15（blocks.json default_state_id）、映射、挖掉返还木板、
  allowlist加到8个；socket e2e钉死放1个剩3个+挖掉变空气。41suite全绿。
### 5.51 P62.1 复活后“加载地形中”修（区块重发）

- 用户点重生后卡“加载地形中”：日志证实按钮已处理（respawned）、客户端退了死亡界面，
  但之后只发tick_end/心跳、无移动=在等区块。根因：Respawn后没重发视距区块，
  原版同维度复活必走Center/GameEvent/Batch/Position全套。
- 修：拆respawn为prepare（状态）+连接侧直写（Respawn→SetCenter→GameEvent→全量Batch→
  Position→Content→Health）+spawn_drops（hub掉落广播）；视距重置到出生点全量plan；
  last_pos/fall/pending_view复位。socket e2e加Center+BatchFinished断言。41suite全绿。
### 5.50 P62 重生闭环（死亡卡死修）

- 用户报“死了重生卡住”。根因：服务端死亡立刻满血+传送（不等按钮），而死亡界面
  Respawn按钮发的client_command(0x0C action0)掉进未知包忽略分支 → 点了毫无反应。
- 修：死亡只停Health 0等按钮；ticker尸体跳过（不衰减/不饿伤/不自动复活）；按钮触发
  respawn()：先发CB Respawn(0x54=84，wiki 26.3 CommonPlayerSpawnInfo口径，data_kept=0)
  退出死亡界面，再掉落/清包/满血/回出生点/Content。previousGameMode与Login同口径单字节0。
- 单测改ticker留尸+respawn()语义；socket e2e加600ms无自动复活静默窗+按钮+Respawn断言。
- workspace 41suite全绿（p27 bonemeal并行抖动复跑过，与本次无关）。MCP run_suite加respawn项。
### 5.49 P61收尾：用户实机复测通过

- 用户原话“这次感觉没问题”（快速拖拽放下不再闪，工作台到背包）。
- MCP客观证据：live_drag_sequence抓到连续4组拖拽三连（-999/0→槽/1→-999/2），
  phase_packing_ok=true；audit显示起拖/加槽静默、落子一次同步。
- p61点击一致性关闭：键值勘误（phase+4*mode）+mid-drag静默双修，单测/socket/实机一致。
### 5.48 P61续：mc-live实机测试MCP

- 新增本地MCP `mc-live`（tools/mc-live-mcp/server.py，FastMCP v1，pip install "mcp<2"），
  项目级opencode.jsonc注册，OpenCode自动连接。
- 工具：live_status / live_audit_clicks / live_drag_sequence / run_suite / live_recipes；
  run_suite只跑mc-network/mc-world目标，不重链mc-server.exe，live服务可保持运行。
- 实机验证（MCP直调）：live_status=进程在/25565通/recipes=1185；
  workbench_drag 6 passed / click_consistency 3 passed / craft9 9 passed 全绿。
- 待用户复测快速拖拽后，用live_drag_sequence抓三连键值做最终确认。
### 5.47 P61续：放下闪一下（mid-drag静默）

- 现象：拖拽主体已修（phase+4*mode），但“放下时闪一下，工作台到背包最明显”。
- 根因：起拖/加槽包后服务端回了“未变更”全量包，把客户端实时拖拽预览擦掉；
  落子才真正分布 = 一闪。原版mid-drag静默。
- 修：两窗起拖/加槽只累积不发包（continue跳过权威同步），落子才同步；
  socket e2e加“起拖必须静默300ms无包”断言。craft9单测+workbench e2e+click锤全绿；
  workspace全量仅剩worldgen性能预算抖动（并行wall，单跑0.9s过，与本次无关）。
### 5.46 P61续：拖拽键值勘误（真凶）

- 用户复现条件：“快了复现，慢了不弹” + 服务端debug日志抓到现行：真机拖拽包是
  slot=-999 button=0 / slot=31 button=1 / slot=-999 button=2（type=5）。
- 根因：QUICK_CRAFT button的真实口径是 phase + 4*mode（0/1/2=起拖/加槽/落子，
  mode 0/1/2=左/右/中），实现时写反成了 header=button>>2/mode=button&3
  （期望0/4/8）。于是每次拖拽在落子包被drag_clear，清掉无事发生，
  客户端预测了分布、服务端回旧包 = 弹回；慢速离散点击走PICKUP不受影响。
- 修：两窗handle_drag改%4//4；单测+socket e2e改用真值0/1/2（左）/4/5/6（右）；
  追加真机序列复刻用例（-999/31/-999落背包槽）。锤子/全量重跑全绿。
### 5.45 P61 点击一致性（问题 3 放下弹回继续查）

- 锤子测试（tests/click_consistency.rs）：300 次确定性 PICKUP + 100 次 SWAP，
  每次全量包逐字节对模型，全部通过；服务端对普通点击的同步是精确的。
- 锤子当场抓到真 bug：click_swap_hotbar 不支持 button 40（副手），客户端预测
  交换、服务端 no-op 回滚。已修（副手 45 参与交换），锤子变绿。
- 补齐剩余 no-op 弹回向量：窗口外点击掉落（slot -999，左键整栈/右键 1 个，
  两窗；之前回滚到光标）；盔甲槽 5..=8 按普通槽放/拿/换/扔/SHIFT
  （本服盔甲无属性加成，vanilla 装备限制不做）；合成格数字键交换、工作台
  Q 扔（格/背包；结果槽不动）。
- 旧口径测试顺手真值化：play_survival 木棍改竖列、play_tools 干草捆改
  9 组 SHIFT 连做、inventory 盔甲槽断言翻转。
- cargo test --workspace 41 suite 全绿（偶发 p27 并行 timing flake 与本次无关，
  单跑 14/14 过）；checker 1185/0/0/0；gen --check 一致。
- 真机待验：在窗口外点一下（应掉落光标物）、数字键交换、副手 F 交换、
  Q 扔合成格、穿脱盔甲不再弹。

### 5.63 P75 燃料表 wiki 全量补齐（JE 真值，单测反例锁定，gen 同步 --check 一致）

- 口径（`minecraft.wiki/w/Fuel`，JE 列）：20000 lava_bucket / 16000 coal_block /
  4000 dried_kelp_block / 2400 blaze_rod / 1600 coal&charcoal / 1200 船筏系
  （`_boat/_raft` 后缀即覆盖箱船/箱筏）/ 300（`_log/_wood/_stem/_hyphae/_planks` +
  工作台四件套/织布机/书架系/讲台/堆肥/箱/桶/探测器/点唱机/音符盒/梯子/红树根/
  钓竿/弓弩 JE /竹块系 + 木质 `_stairs/_fence/_fence_gate/_trapdoor/_pressure_plate` +
  `_banner/_shelf` 全收）/ 200（`_sign` 含悬挂 + 木质 `_door` + `wooden_*` 工具）/
  150 木质 `_slab`（JE 150 / BE 300 取 JE）/ 100（`_sapling` + 海带芽/杜鹃花系/
  枯灌/落叶/干草 + `_wool`/`_wool_stairs` + 木质 `_button`；bowl JE 100 取 JE）/
  67 羊毛毯（苔藓毯不烧）/ 50（bamboo/scaffolding + `_cushion` + `_wool_slab`）。
  木质判定 `is_wooden`：13 前缀（oak…warped，含 poplar/bamboo/crimson）+
  `stripped_` 去皮；石/铁/铜变体（stone_button/pressure/iron_door/copper_door/
  iron_trapdoor/petrified_oak_slab）与苔藓毯/粘性活塞/debug 棒/附魔台/泥泞红树根
  明确不烧，单测反例锁定。
- 同步 `scripts/gen_furnace.py`：HAND 手写区按当前 `furnace.rs` 全量替换 +
  `render()` 内 `fuel_covers_basics` 生成体同步为扩展版，
  `gen_furnace --check` 由失败恢复为一致（此前 A 批只改 rs 未同步脚本）；
  其余 gen（recipes/stone/smith/brew/special）--check 仍一致，checker 1185/0/0/0。
- 验证：`cargo test -p mc-world fuel_covers_basics` 过；
  `cargo test --workspace --exclude mc-server` 全绿（timer_persist
  `leaf_decay_resumes_after_reopen` 并行抖动复现一次，单跑即过，属已知 p27 flake）；
  `check_budget.sh` 软告警无新增（mod.rs/crafting.rs 旧 WARN）。
- 未动：配方表/tick/会话/GUI/协议 codec；营火 race flake 与多人隔离等残留不动。

## 5.64 下一步计划（2026-11-30 起，按优先级）

1. **P78 live 对比收尾（用户侧）**：P52 ECS vs net 真机对比 + 慢连接 RSS/tick lag 观察；A3 `broadcast_throttle`
   保持关，双开确认包序后再议是否开。输出：real-machine-checklist 打勾或新建 issue。
2. **P76 harness 稳定化（小）**：`campfire_race` 裸读 win0 flake 根治（`refresh_bag` 点按后读，替代裸等 30s）；
   give unicast 穿插 click 回包的读包竞态加固（bot 按包消费已做，harness 侧再收敛）。不碰玩法。
3. **P77 背包组分存储（中）**：Slot potion 进背包/掉落物/光标离窗持久化（inventory 存档 v5 + drops 包体 + sidecar 回收），
   解决 P74 残留①②（进包丢类型/栈>1 拒绝）。需动存档版本与发包，单测 + live brewing 回归。
4. **后排（需抓包才做，不猜字节）**：配方书 codec、天气 0x27 发包、0x56 合并、0x47 名字/皮肤、飞行/创造槽；
   红石粉→线别名、煤矿石精准采集（当前“可放仍掉矿”与 vanilla 无精准采集口径一致，暂文档化）。
   `p32` 聊天保持 blocked。

### 5.65 P76 harness 稳定化（campfire_race flake 根治 + give 读包竞态收敛，不碰玩法）

- 范围：只改 `crates/mc-network/src/bin/live_bot.rs` + `tools/mc-live-mcp/server.py`；
  未碰 `Slot` 编解码、brewing/furnace/special/crafting、存档版本（P77 背包组分留后批）。
- bot（`live_bot.rs`，1930 行，预算内无新增 WARN）：
  ①campfire/campfire_race 去掉排空循环后裸 `read_content_win(win0,30s)`，
  改 `refresh_bag`（win0 槽 36 双击自撤销，win0 每次点击必回全量）主动点按触发 0x12 后再读，
  根治 HANDOFF §5.60 首跑超时 flake（排空后无点击不下发新 0x12）；
  ②新增 `read_content_win_until(win,secs,what,pred)`：保留跳过非目标窗逻辑与窗号 `eprintln`，
  同窗不满足谓词的 stale 包（give unicast 穿插 click 回包，P74 排查实录②⑤）也跳过并打窗号/state/carried，
  stash/牛肉拿起改谓词读（`carried==0` / `carried==beef`），避免 stale 包误判/跳步；
  其余场景沿用 `read_content_win` 首包口径（bot 按包消费已做，见 stone 复用末轮回包模式）。
- MCP（`server.py`）：`_online_has_user` 精确用户名匹配（JSON 解析，替代子串误判
  McpSelfRace→McpSelfRaceB）；单组 give `_post_give` 带重试（hub 注册间隙 400 offline
  与连接类错误重试 15×2s，未知物品等非 offline 400 直接返回；耗尽返回末错，
  bot 靠 wait 循环 + restore 继续，重跑即过口径不变）。`--selftest-play` bot 名隔离沿用 P70（Race 后缀）。
- 验证：`cargo test --workspace --exclude mc-server` 全绿（0 failed，p27 并行 flake 本轮未现）；
  `gen_recipes/furnace/stonecutting/smithing/brewing/special --check` 全一致；
  `check_budget.sh` 无新增 WARN（旧 `mod.rs`/`crafting.rs` 两 WARN 不变；live_bot 1930<2000）。
  本环境无 live 服（Linux，无 mc-server.exe），`live_bot campfire_race` / session_persist
  回归待有服时补跑；`live_bot` bin 编译过（仅既有 `value assigned` 警告）。
- 残留：P77 背包组分（进包丢类型/栈>1 拒绝，P74 残留①②）不动；多人同窗隔离/断线 GUI 重右键等 MVP 口径不变。

### 5.66 P77 背包组分存储（Slot potion 进背包/掉落持久化，P74 残留①②收敛）

- 范围：`mc-world/src/inventory.rs`（v5）+ 新文件 `inventory_potion.rs`（组分 helpers，
  避 `check_budget` 2000 行软预算；`inventory.rs` 1808 + 新文件 335，无新增 WARN）+
  `mc-world/src/items.rs`（`ItemEntity.potion`，同 holder 才合并）+
  `mc-world/src/store.rs`（players v4，v1–v3 缺组分回退 None）+
  `mc-network/src/login_route/drop_sync.rs`（Spawn/Data 带组分，拾取 `add_item_with_potion`，
  Q/窗外/工作台扔带组分）+ `login_route/mod.rs`（窗外/craft9/w0 扔带组分，w0 拖拽带组分）+
  `login_route/craft9.rs`（w1 拖拽/收集背包侧保留 holder，合成格无组分）+
  `login_route/brewing.rs`（SHIFT 进瓶保留背包 holder，瓶槽 QUICK_MOVE 回包保留 holder；
  栈>1 交换保持拒绝）+ `drop_state.rs`（`unload_inventory` 先把 sidecar 同物同步进光标再 `stow`）+
  `drop_state/survival.rs`（死亡掉落 `Vec<(id,count,potion)>`，`spawn_with_potion`）。
  未碰配方表/tick 节奏/会话键/营火共享/harness（P76 刚稳定）。
- 口径（jar 真值延续 P74 §5.62）：`Slot.potion` = vanilla holder id；仅三种药水瓶带组分
  （`carries_potion_contents`，玻璃瓶消毒为 None）；普通槽逐字节不变。
  背包：同 id + 同 holder 才合并，不同 holder 另起槽；`to_protocol_slots`/`protocol_slot`/
  `cursor_slot` 载体+holder 才带 53。存档 v5（条目 +1B 标志 + 标志 1 时 4B holder）/
  redb v4（同），旧档缺字段回退 None，不断会话。掉落：`spawn_with_potion`/
  `spawn_with_velocity_and_potion` 仅同 holder 合并；Spawn/Data/broadcast/拾取/重生/扔全带组分。
  sidecar：断线 `unload` 时 sidecar 与光标同物才同步进光标组分，再 `stow_cursor`（同类型合并），
  重进读盘即见。瓶槽栈>1：左键交换拒绝（`cc <= BOTTLE_SLOT_MAX` 口径，vanilla 瓶槽上限 1，
  先右键放 1），文档化 + `p77_shift_and_quick_move…` 锁定；右键放 1 仍可用。
- 单测（8 新增，锁定口径）：`inventory_potion` 4（v5 roundtrip + v4 回退 + 点击/stow + 拖拽/收集 +
  玻璃瓶消毒 + 发包）；`items` 1（掉落合并 + 发包 + 玻璃瓶消毒）；`store` 1（v4 roundtrip +
  v3 回退）；`brewing` 1（SHIFT/QUICK_MOVE 保类型 + 栈>1 拒绝 + 包体 53）；`session_persist` 1
  （sidecar 收回）。`cargo test --workspace --exclude mc-server` 568 passed / 0 failed
  （`--exclude` 前 560 + 8；mc-world 217/lib 154+各集成；p27 并行抖动本轮未现，单跑复核口径不变）；
  6 个 `gen_*.py --check` 全一致；`check_budget.sh` 无新增 WARN（旧 `mod.rs`/`crafting.rs` 两 WARN 不变）。
  本环境无 live 服，`live_bot brewing`（holders 0->3->34 + 6s 暂停 + 取放保类型）回归待有服补跑，已在 task detail 注明。
- 残留：w1 合成格本身不存组分（配方无药水，落子按无组分；背包侧已保留）；luck（holder39）等配方外类型
  背包按 holder 原样存发（酿造会话解码仍回退 water，P74 残留③口径不变）；`fuel_accepts` 仍仅烈焰粉
 （jar 新增 BREWING_FUEL 待同步，P74 残留④）；harness 读包竞态（P74 ⑤）不动。

### 5.67 P78 聊天广播（SystemChat 实包，SystemChat 路径解 p32 blocked）

- 背景：p32 因“等 777 聊天包抓包”长期 blocked。本任务改走开源源码逆向：
  Pumpkin（Rust 开源服，master 支持 V_26_3=777，只读参照，未提交进仓库）
  `system_chat_message.rs` + 包号表 `pumpkin-data/.../packet.rs`（V_26_3 与本仓库
  jar 包号逐项一致）+ 本仓库 `data/777/packets.json` + wiki 777 Play 表三方确认。
- 口径：SystemChat = TextComponent（网络 NBT，无名 tag）+ overlay bool；
  26.3（>=1.20.3）component 走 NBT（Pumpkin `write_component` 真源：`encode_for_version`
  即 NbtTag 序列化字节）；纯文本无样式时是 StringTag（`0x08 + u16be len + utf8`，
  与 OpenScreen 标题同形，真机已校准无空根名）；包号 **124（0x7C）**；
  overlay=false 进聊天框、true 进 actionbar。刻意不用 PlayerChatMessage
  （要签名/session 密钥，见 Pumpkin `player_chat_message.rs`，本任务不做）。
  p32 原任务保持 blocked 不动，后续可关 p32（SystemChat 路径已解 blocked）。
- 实现：`mc-protocol/src/packets/play_chat.rs`（新，`PLAY_SYSTEM_CHAT_S2C_ID` 由
  `mc-registry` 生成表编译期派生 + `SystemChat{chat/actionbar/join/quit}` +
  `encode/decode_body` + `encode_system_chat_packet`；`packets/mod.rs` 注册 +
  `registry_id_tests` 表追加 `system_chat`）+ `mc-network/src/broadcast.rs`
  （`broadcast_all` 全服扇出不按视距过滤 + `chat_last_ms/chat_min_interval_ms`
  节流门默认 1000ms + `announce_join/announce_quit`）+ `login.rs`
  （`PlayOptions.chat_broadcast` 开关库默认关 + join 注册后公告 + 退出清理点注销前公告；
  `NetConfig.chat_broadcast` + `handshake_route` 透传 + 生产 `main.rs` 开）+
  `mc-server/src/admin.rs`（`/api/say` 与 `/api/broadcast` 同 handler 真发包：
  纯文本 ≤256 字符 + overlay 可选，400/429 口径；`reason()` 补 429；模块头 M3 注释更新）+
  `admin_page.html` 广播卡片去 501 文案 + `docs/packet-map-777.md` §9。
- 单测（7 新增）：`play_chat` 4（包号 124 + 纯文本逐字节 `08 00 02 68 69 00`/
  overlay 末字节 01 + 空串 + roundtrip/framed + join/quit 文案 + 非 String/截断/非法 bool 拒绝）；
  `broadcast` 2（`broadcast_all` 全服扇出/视距外可达/本人不收/注销不收；
  节流门默认 1000ms/首放行紧跟拒绝/0 不限）；`admin` 1（say 双端收到 124 可解 +
  400 三项 + 连续 429 + 别名同门 + 0 间隔放行 overlay=true 末字节 01）。
  e2e（`mc-network/tests/chat_broadcast.rs` 1）：双连接 socket（B 进服 A 收到 join 公告
  124 可解 + `broadcast_all` say 两端同收 + B 退服 A 收到 quit 公告 + Disconnect 恰好一次）。
  `admin_e2e` M3 断言由 501 升级为真收包（broadcast 200 + 客户端收到 SystemChat "hi"）。
- 验证：`cargo test --workspace --exclude mc-server` **575 passed / 0 failed**
  （568 + 7；mc-network 158 lib + chat_broadcast 等各集成；连续两轮全绿，并行 flake 本轮未现）；
  `cargo test -p mc-server` 全绿（lib 21 + 集成 52/5/3/1）；6 个 `gen_*.py --check` 全一致；
  `check_budget.sh` 无新增 WARN（旧 `mod.rs`/`crafting.rs` 两 WARN 不变；新文件均 <2000 行）。
  本环境无 live 服，真机聊天展示（客户端聊天框/actiobar 目视）回归待有服补跑。
- 残留：PlayerChat/C2S 聊天（签名链无抓包真值，不猜字节；客户端发聊天包服务端按未知包忽略，
  不断线）；p79–p83 各有任务，todo 不动；p32 保持 blocked（后续可关，见上）。

### 5.68 P79 天气实包（GameEvent 0x27，关闭“0x27 type 未确认”）

- 背景：天气此前只有服务端状态 + 后台显示（`0x27 type 未确认→不发包`，见 §5.37/§1.1）。
  本任务改走开源源码逆向：Pumpkin（Rust 开源服，master 支持 V_26_3=777，只读参照，
  未提交进仓库）`game_event.rs` 的 `CGameEvent::write_packet_data`
  （`write_u8(event) + write_f32_be(value)`）+ 本仓库 `data/777/packets.json`
  （`clientbound.play/game_event` = 39）+ wiki 777 Play 表三方确认。
- 口径：包号 **39（0x27）**（`PLAY_GAME_EVENT_ID` 由生成表编译期派生，不手写）；
  包体 u8 reason + f32 BE（共 5 字节）；reason 顺序即 Pumpkin `GameEvent` enum
  （0 NoRespawnBlockAvailable / 1 BeginRaining / 2 EndRaining / … /
  7 RainLevelChange / 8 ThunderLevelChange / … / 13 =既有 Join 用的
  `LEVEL_CHUNKS_LOAD_START` 同值）；天气语义 1 开始下雨（value 0）/ 2 停雨（value 0）/
  7 雨量（0.0–1.0）/ 8 雷量（0.0–1.0），本服 level 只取二值（晴 0.0 / 雨·雷 1.0），不做渐变。
- 实现：`mc-protocol/src/packets/play_chunk.rs`（`GameEvent{reason,value}` +
  reason 常量 0–12（13 沿用旧名）+ `encode/decode_body` + `encode_game_event_packet`）
  + `mc-network/src/broadcast.rs`（`weather_bodies` 状态→固定 3 包 +
  `broadcast_weather` 全服扇出不按视距过滤、返回排序后 delivered）+
  `login.rs`（Join 序列尾部、P78 公告之后给本连接直补，仅非晴；晴天零包，既有包流逐字节不变；
  经 `DropState.world_time` 读状态，旧无 drops 入口按 Clear 处理）+
  `drop_state.rs`（唯一 50ms ticker 天气到期回晴走 `broadcast_weather`，无 hub 时只记日志）+
  `mc-server/src/admin.rs`（`POST /api/weather` 设状态+落盘后真发包，400 口径与 P78
  `/api/say` 同形、返回 `delivered` 与 `/api/time` 同形；与 `/api/time` 同口径不做
  1000ms 节流——管理员幂等状态端点，重复下发同一终态，聊天才需防刷节流门；
  `GET` 翻为 `weather_broadcast:true` + 0x27 note）+
  `config.rs`（`weather_broadcast` 写死恒开，残留键忽略；旧 `!weather` 断言翻正）+
  `world_time.rs`/`config.rs`/`lib.rs` 旧“不发包”注释更新 +
  `admin_page.html` + `admin-ui/src/Dashboard.js` 天气卡片去“未发包”文案（P78 式手改 artifact，
  source 同步改，待下次 rebuild 收敛）+ `docs/packet-map-777.md` §10。
- 单测（5 新增）：`play_chunk` 2（reason 1/2/7/8 逐字节 + 越界钳制 + 全 reason roundtrip/
  framed 包号 0x27/39 + 截断拒绝）；`broadcast` 2（`weather_bodies` 三态逐字节 +
  `broadcast_weather` 视距外可达/注销不收/返回值排序/恰好 3 包 + Clear 首包 reason 2）；
  `admin` 1（weather 400 四项 + rain 200 delivered=[31,32] 双端各收 3 个 0x27 reason 序列 +
  GET 开关翻正 + 空服 delivered=[] 形状）。
  e2e（`mc-network/tests/weather_game_event.rs` 2）：改天气→双端各收 0x27×3
  （Begin + 雨量 1.0 逐字节 + 雷量 0.0；切晴收 End + 双 0.0）；Join 雨天直补一次
  （KeepAlive 后 Content 跳过收齐 3 包 + 500ms 内无第 4 包）+ 晴天 Join 零包。
  `infra_admin_e2e` A6 断言升级（POST delivered=[] 空服形状 + GET 开关 true + note 含 0x27）。
- 验证：`cargo test --workspace --exclude mc-server` **581 passed / 0 failed**
  （575 + 6；mc-network lib + weather_game_event 等各集成；连续两轮全绿，并行 flake 本轮未现；
  偶发 timing flake 按惯例单跑复核）；`cargo test -p mc-server` 全绿
  （lib 22 + 集成 53/5/3/1）；6 个 `gen_*.py --check` 全一致；
  `check_budget.sh` 无新增 WARN（旧 `mod.rs`/`crafting.rs` 两 WARN 不变；改动文件均 <2000 行）；
  `cargo check --workspace --tests` 无本任务新增 warning（余量全在未碰文件）。
  本环境无 live 服，真机雨效目视回归（客户端雨/雷渲染 + 等级体感）待有服补跑。
- 残留：level 无渐变 ramp（二值 snap；vanilla 渐变待真机对比后再议）；C2S 天气请求无（客户端不发）；
  p80–p83 各有任务，todo/untracked 不动。

### 5.69 P80 批量方块（SectionBlocksUpdate 0x56，关闭 packet-map“0x56 P17 未用”）

- 背景：多格变更此前逐格发 0x08（`docs/packet-map-777.md:103` 记“S2C Update Section Blocks
  0x56，P17 未用”）。本任务改走开源源码逆向：Pumpkin（Rust 开源服，master 支持 V_26_3=777，
  只读参照，未提交进仓库）`multi_block_update.rs::CMultiBlockUpdate` 26.3 分支
  （packed i64 BE section + VarInt count + VarLong `(state<<12)|local`，
  1.16..=1.19.4 才有的 `suppress_light_updates bool` 26.3 无此字段）+
  `vector3.rs::packed_chunk_pos/unpacked_chunk_pos`（x/z 22 bit、y 20 bit）+
  `position.rs::chunk_section_from_pos/pack_local_chunk_section`
  （section=`>>4`，local=`(x&15)<<8|(z&15)<<4|(y&15)`）+ 本仓库 `data/777/packets.json`
  （`section_blocks_update`=86）三方确认。
- 口径：包号 **86（0x56）**（`PLAY_SECTION_BLOCKS_UPDATE_S2C_ID` 由生成表编译期派生，不手写）；
  包体 i64 section + VarInt count + VarLong 数组（共 8+1+N 字节）；count=0 按 Pumpkin 空构造
  口径接受（读回空数组，单测锁定），count<0 或 >4096（单 section 至多 4096 格）拒绝。
- 实现：`mc-protocol/src/varint.rs`（新 `read_varlong/write_varlong`，64 位同算法、最多 10 字节，
  负数恒 10 字节）+ `play_block.rs`（`SectionBlocksUpdate/SectionBlockEntry` +
  `section_of_block/pack_section_pos/unpack_section_pos/pack_section_local` +
  `pack/unpack_section_entry` + `encode/decode_body` + `encode_section_blocks_update_packet`；
  `packets/mod.rs` 注册表测试追加 `section_blocks_update`）+
  `mc-network/src/drop_state.rs`（`broadcast_placed`：placed 按 section 分组保序，
  组内 ≥2 格发 1 个 0x56，单格组仍走 0x08；广播口径与 0x08 完全相同——全体扇出
  `except=u64::MAX` + 视距按该 section 所属 chunk 判定；`grow_sapling_now` 与
  `grow_tree_kind_now` 两处长树落子改走它，单格路径 `emit_block_update/commit_plant_block`/
  作物 tick/树叶 decay/流体 `publish` 不动）+ `broadcast.rs` 旧“0x56 未用”注释翻正 +
  `docs/packet-map-777.md` §6 的 0x56 行更新。
- 单测（8 新增）：`varint` 1（VarLong roundtrip/负数 10 字节/11 字节与截断拒绝）；
  `play_block` 6（包号 0x56 + 表一致 + section pack/unpack 含负坐标已知向量 +
  local/条目位拼 + 单条目逐字节 `8+1+3` + 空数组/count 非法/截断拒绝 + framed roundtrip）；
  `drop_state::tests` 1（`broadcast_placed`：同 section 3 格合批 1 个 0x56 保序 +
  单格组 0x08 + 视距外零包 + 空输入零包）。
  e2e（`mc-network/tests/section_blocks_update.rs` 1）：双连接（A 种树苗单格仍 0x08 →
  A 骨粉催树 → A/B 同收 0x56，条目坐标归属包头 section 且 blockstate 与服务端世界逐格一致，
  全集 == 服务端同口径过滤后的落子集；54 格 1 包，171 字节）。
  既有 `play_actions.rs` 两处长树断言兼容 0x56（p27 骨粉分支 + p26 ticker 分支 + 挖树干尾包跳过）。
- 验证：`cargo test --workspace --exclude mc-server` **590 passed / 0 failed**
  （581 + 9；mc-protocol 99 + mc-network lib 161 + 各集成；连续两轮全绿，并行 flake 本轮未现）；
  `cargo test -p mc-server` 全绿（lib 22 + 集成 53/5/3/1）；6 个 `gen_*.py --check` 全一致；
  `check_budget.sh` 无新增 WARN（旧 `mod.rs`/`crafting.rs` 两 WARN 不变；改动文件均 <2000 行）；
  `cargo check --workspace --tests` 无本任务新增 warning（余量全在未碰文件）。
  本环境无 live 服，真机多格目视回归（客户端树木一次性成形 + blockstate 一致体感）待有服补跑。
- 残留：爆炸/世界编辑等其它多格源仍逐格 0x08（只接了最易触发的长树两处；后续多格源复用
  `broadcast_placed` 即可）；C2S 方向无 0x56（客户端不发）；p81–p83 各有任务，todo 不动。

### 5.70 P81 玩家列表 Tab 实包（PlayerInfoUpdate 0x47 + PlayerRemove 0x46，关闭“0x47 不猜字节”）

- 背景：多人 tab 列表名字/延迟此前空白（`docs/packet-map-777.md:152` 记“bitmask 无抓包不猜字节”，
  见 §5.30/§1.1）。本任务改走开源源码逆向：Pumpkin（Rust 开源服，master 支持 V_26_3=777，
  只读参照，未提交进仓库）`player_info_update.rs` 全文（`u8 actions` bitmask + 玩家列表，
  每人先 uuid 再按位写字段；Flags `0x01 ADD_PLAYER`/`0x02 INITIALIZE_CHAT`/`0x04 UPDATE_GAME_MODE`/
  `0x08 UPDATE_LISTED`/`0x10 UPDATE_LATENCY`/`0x20 UPDATE_DISPLAY_NAME`/`0x40 UPDATE_LIST_PRIORITY`/
  `0x80 UPDATE_HAT`）+ 本仓库 `data/777/packets.json`（`player_info_update`=71/`player_info_remove`=70）
  + wiki 777 Play 表三方确认。
- 口径：包号 **71（0x47）/ 70（0x46）**（`PLAY_PLAYER_INFO_*_S2C_ID` 由生成表编译期派生，不手写）；
  0x47 包体 u8 actions + VarInt 人数 + 每人 uuid(16B) + 按位字段（ADD=name String +
  properties 列表只发空列表 / MODE=VarInt 0 生存 1 创造 / LISTED=bool / LATENCY=VarInt ms）；
  `0x02/0x20/0x40/0x80` 位出现整包拒绝（字段形状未实现，跳不过，报错不断流错位）；
  0x46 包体 VarInt 人数 + uuid 数组（Pumpkin `player_remove` 对照实现）。
  作用域限定四分支：INITIALIZE_CHAT（要 session 密钥体系）/ DISPLAY_NAME / PRIORITY / HAT
  均不做；皮肤 properties 签名链不做（编解码先行，值恒空）。
- 实现：`mc-protocol/src/packets/play_info.rs`（新，`PlayerProperty/PlayerInfoEntry/PlayerInfoUpdate/
  PlayerInfoRemove` + `encode/decode_body` + framed 打包；`packets/mod.rs` 注册 +
  注册表测试追加 `player_info_update/player_info_remove`）+ `mc-network/src/player_info.rs`（新，
  `send_join_player_info` 新人补旧人（旧人打成一个 0x47 只发新人）+ 新人 0x47 全服扇出
  （含新人自己，actions=`0x1D`）+ `refresh_latency`（`0x10` 单分支，固定值
  `PLAYER_INFO_LATENCY_MS=50`，真 RTT 后续接）+ `announce_leave_info`（0x46，注销前发，
  逝者不收）+ `gamemode_id` 存档码复用）+ `login.rs`（`PlayOptions.player_info` 开关库默认关 +
  Join 序列完成（P78 公告之后、天气直补之前）调全网状同步 + 退出路径注销前发移除 +
  KeepAlive 回显刷延迟；`NetConfig.player_info` + `handshake_route` 透传 + 生产 `main.rs` 开）+
  `login_route/mod.rs`（KeepAlive 回显分支调 `refresh_latency`）+ `docs/packet-map-777.md` §8 翻正 + §11。
- 单测（9 新增）：`play_info` 5（包号 71/70 + 表一致 + Join 体逐字节 `1D 01 +uuid+05 Steve+00 00 01 32`
  共 28B + listed 非法/trunc/负数/未知位拒绝 + 三分支 roundtrip/framed + 移除 roundtrip/33B/截断）；
  `broadcast` 4→`player_info` 4（mesh：旧人收新人完整条目/新人收旧人+自己顺序固定/首服只收自己/
  延迟单分支全服/移除逝者不收/未知 conn 零包 + gamemode 映射 0/1）；
  `config` 2 处断言（默认关 + builder 透传）。
  e2e（`mc-network/tests/player_info.rs` 1）：双连接（B 进服 A 收到 0x47 含 uuid/名字四分支 +
  B 收到旧人 A + 自己顺序固定 + A 回 KeepAlive 后双端同收 `0x10` 延迟刷新 +
  B 退服 A 收到 0x46 且 Disconnect 恰好一次）。
- 验证：`cargo test --workspace --exclude mc-server` **600 passed / 0 failed**
  （590 + 10；mc-protocol 104 + mc-network lib 165 + player_info e2e；连续两轮全绿，并行 flake 本轮未现）；
  `cargo test -p mc-server` 全绿（lib 22 + 集成 53/5/3/1）；6 个 `gen_*.py --check` 全一致；
  `check_budget.sh` 无新增 WARN（`login_route/mod.rs` 2092 行 WARN 系 P80 即有 2086，
  本任务 +6 行未新增文件；新文件均 <2000 行）；
  `cargo check --workspace --tests` 无本任务新增 warning（余量全在未碰文件）。
  本环境无 live 服，真机 Tab 目视回归（客户端 Tab 列表名字/延迟条）待补跑。
- 残留：LATENCY 固定值（真 RTT 后续接）；INITIALIZE_CHAT / DISPLAY_NAME / PRIORITY / HAT
  均不发；皮肤签名链不做（空 properties）；p82–p83 各有任务，todo/untracked 不动。

### 5.71 P82 能力同步实包（PlayerAbilities 0x41，关闭“飞行 0x41 未验证”）

- 背景：创造/飞行此前只有服务端内存模式（P47 `hub.gamemode`），客户端从未收到能力包
  （`broadcast.rs:42` 记“0x41 包体未抓包验证不猜字节”，见 §1.1/§5.30）。本任务改走开源源码逆向：
  Pumpkin（Rust 开源服，master 支持 V_26_3=777，只读参照、未提交进仓库）
  `player_abilities.rs` 全文（`i8 flags` + `f32 BE flying_speed` + `f32 BE field_of_view`；
  flags `0x01` 无敌 / `0x02` 正在飞 / `0x04` 允许飞 / `0x08` 创造；
  默认 `flying_speed` 0.05、`fov` 0.1）+ 本仓库 `data/777/packets.json`
  （`player_abilities`=65）+ wiki 777 Play 表三方确认。
- 口径：包号 **65（0x41）**（`PLAY_PLAYER_ABILITIES_S2C_ID` 由生成表编译期派生，不手写）；
  包体 9 字节（flags + f32 BE + f32 BE）；创造下发 `0x0D`（无敌+允许飞+创造，
  `0x02` 正在飞由客户端自己置位、服务端从不主动置位）、生存下发 `0x00`
  （飞行中切生存先清 `0x02` 即落到此值）；flags 仅低 4 位有效，
  高位出现解码拒绝（与 P81 未实现位整包拒绝同口径，二选一已锁定：拒绝）。
  服务端仍做权威校验（飞行位只影响客户端表现，移动/挖掘判定不动；
  C2S SB 40 上报忽略，不断线）。
- 实现：`mc-protocol/src/packets/play_abilities.rs`（新，`PlayerAbilities` + `encode/decode_body`
  + framed 打包；`packets/mod.rs` 注册 + 注册表测试追加 `player_abilities`）+
  `mc-network/src/player_abilities.rs`（新，`abilities_for_mode/abilities_body` +
  `apply_gamemode` 模式内存 + 0x41 原子联动，离线 false）+ `login.rs`
  （`PlayOptions.player_abilities` 开关库默认关 + Join 序列完成（P81 0x47 之后、天气直补之前）
  按当前模式给本连接直补一次 + 落盘恢复的模式已在 hub 注册后生效，同 P81 口径；
  `NetConfig.player_abilities` + `handshake_route` 透传 + 生产 `main.rs` 开）+
  `mc-server/src/admin.rs`（`/api/gamemode` 改走 `apply_gamemode`，响应形状不变）+
  `docs/packet-map-777.md` §12。
- 单测（13 新增）：`play_abilities` 协议 6（包号 65 + 表一致 + flags/默认值 + 创造体逐字节
  `0D 3D4CCCD 3DCCCCD` 共 9B + 生存体逐字节 `00 …` + roundtrip/framed + trunc/高位拒绝 +
  低 4 位全组合合法）；`player_abilities` 联动 3（模式→包体逐字节 + 切换内存+发包+隔离 +
  离线 false 零包）；`config` 2 处断言（默认关 + builder 透传）。
  e2e（`mc-network/tests/player_abilities.rs` 1 + `mc-server/tests/admin_e2e.rs` 扩展）：
  Join 直补生存 0x00 逐字节 + 切创造收 0x41（flags `0x0D` 含 `0x04`/`0x08`）+
  切回生存收 0x41（flags `0x00`）；后台联动（creative→`0x0D`→survival→`0x00`）走真实 HTTP。
- 验证：`cargo test --workspace --exclude mc-server` **610 passed / 0 failed**
  （600 + 10；mc-protocol 110 + mc-network lib 168 + player_abilities e2e；
  并行 flake 本轮未现）；
  `cargo test -p mc-server` 全绿（lib 22 + 集成 53/5/3/1；admin_e2e 含后台 gamemode→0x41 联动断言）；6 个 `gen_*.py --check` 全一致；
  `check_budget.sh` 无新增 WARN（新文件均 <2000 行，未碰 `login_route/mod.rs`）；
  `cargo check --workspace --tests` 无本任务新增 warning。
  本环境无 live 服，真机飞行/疾速挖掘目视回归（双击空格起飞、创造疾速挖掘手感）待补跑。
- 残留：LATENCY 仍固定值（P81）；C2S 飞行上报不做服务端校验（权威即忽略）；
  p83 配方书有任务，todo/untracked 不动。

### 5.72 P83 配方书实包（RecipeBookAdd 0x4B/Remove 0x46/Settings 0x4D，关闭“配方书硬做等于猜字节”）

- 背景：配方书此前完全不发（客户端配方书空白）。本任务改走开源源码逆向：
  Pumpkin（master，V_26_3=777，只读参照、未提交进仓库）
  `recipe_book_add.rs`（display type id 0 shapeless / 1 shaped / 2 furnace；slot
  type id 0 empty / 1 any_fuel / 4 item / 5 item_stack / 10 composite；entry flags
  `0x01` notification / `0x02` highlight；category id 0..12）+
  `recipe_book_settings.rs` 全文（8 bool：crafting 开/过滤、furnace 开/过滤、
  blast 开/过滤、smoker 开/过滤）+ `recipe_book_remove.rs` 全文 +
  本仓库 `data/777/packets.json`（`recipe_book_add`=75/`remove`=76/`settings`=77，
  `place_ghost_recipe`=64 未做）三方确认。
- 口径（最小可用，不是全特性；偏差已在 `play_recipe_book.rs` 模块头标出）：
  Add/Remove 包体是本服最小自定格式（Pumpkin 完整版要物品注册表 + NBT +
  HolderSet craftingRequirements，本服暂不实现）：Add = `replace` bool 先行 +
  条目数组（条目 = name String + category VarInt + display VarInt + flags u8 +
  按 type 的 displays）；注意 Pumpkin 线上是 `[count][entries...][replace]`
  （replace 殿后），本服按任务口径先行，真机联调以抓包为准。Remove =
  条目名数组（Pumpkin 侧是 display-id VarInt 数组，本服可读性用人名；服务端
  当前不下发，编解码先行）。Settings 8 bool 按 Pumpkin 顺序，Join 只发全关。
- 生成规则（`0311` 起草，二选一已锁定，不两种混用）：条目由 1185 表生成
  （`check_recipes.py` 复核 0 缺失 0 重复，去重后数 = 原数）；shaped→type 1
  （宽高取 cells 去边包络，行序逐格，空缺填 Empty），shapeless→type 0
  （needs 逐条目一格，count>1 不展开，展示用）；炉子系 type 2 生产包 0 条
  （编解码支持，合成条目覆盖）；tag 料走 Pumpkin 同款 composite 口径
  （多成员成 Composite，**不展开首成员**；单成员退化 Item；不可解析填 Empty）；
  category 统一填 3（表无 vanilla category 字段，细分后续接）；flags 全 0
  （replace 全量）；条目名 `Recipe.name` 原样。物品 id 与本服 Slot 同口径
  （`mc_registry::ITEMS` 生成表），与 Pumpkin `item.id` 未逐项核对。
- 实现：`mc-protocol/src/packets/play_recipe_book.rs`（新，Settings/Add/Remove +
  `encode/decode_body` + framed 打包；`packets/mod.rs` 注册 + 注册表测试追加
  3 包号）+ `mc-world/src/crafting.rs`（手写区追加 `tag_members_of` 只读视图，
  生成区不动）+ `mc-network/src/recipe_book.rs`（新，Settings 全关包体 +
  1185 条 Add 构造 + tag composite 口径；`lib.rs` 注册/重导出）+ `login.rs`
  （`PlayOptions.recipe_book` 开关库默认关 + Join 序列尾部（P82 0x41 之后、
  天气直补之前）给本连接直写 Settings + Add）+ `NetConfig.recipe_book` +
  `handshake_route` 透传 + 生产 `main.rs` 开 + `docs/packet-map-777.md` §13。
- 单测（13 新增）：`play_recipe_book` 协议 7（包号 75/76/77 + 表一致 + 类型 id
  表 + Settings 全关逐字节 `00×8` + 顺序位置敏感 + Add 最小体逐字节 14B +
  全 display/slot 形状 roundtrip + framed + 未知 display/slot·category 越界·
  flags 高位·截断/负数/零 count/空 composite/边长越界全部拒绝；
  Remove roundtrip + framed + 拒绝）；`recipe_book` 联动 5
  （1185 exact 三 pin + 首条表序 + flags 全 0/category 全 3/名非空 +
  shaped 分布 = 表 + acacia_door 2×3 包络 + acacia_planks composite 非首成员 +
  空/单/多成员口径 pin + 生产包体解回 exact）；`config` 3 处断言（两构造默认关 +
  builder 透传）。
  e2e（`mc-network/tests/recipe_book.rs` 1）：Join 后收到 0x4D（8×`0x00` 全关，
  精确消费）+ 0x4B（`replace=true` + 条目数 1185 三 pin + 首条表序 + 全条目
  flags 0/category 3 + shaped 分布与表一致）。
- 验证：`cargo test --workspace --exclude mc-server` **623 passed / 0 failed**
  （610 + 13；mc-network lib 173 含联动 5，e2e 单跑复核通过；并行 flake 本轮未现）；
  `cargo test -p mc-server` 全绿（lib 22 + 集成 53/5/3/1，与 P82 基线一致）；
  6 个 `gen_*.py --check` 全一致；`check_budget.sh` 无新增 WARN（两处 WARN 均为
  HEAD 历史遗留行数）；`cargo build` 无本任务新增 warning。
  本环境无 live 服，真机配方书目视回归（配方书面板条目渲染/过滤开关手感）待补跑。
- 残留：category 细分（全填 3，后续接 vanilla category 字段需扩展 codegen）；
  `place_ghost_recipe`（0x40）/`update_recipes`（0x88）不做；Add 的 replace 先行
  与 Pumpkin 顺序差异待真机抓包确认；Remove 服务端不下发；物品 id 与 Pumpkin
  `item.id` 未逐项核对。

### 5.73 P84 挖掘动画广播（block_destruction 0x05 接线，关闭 P21“HANDOFF §5.5 残留”）

- 背景：0x05 编解码 P47 已有（VarInt entity id + packed i64 BlockPos + stage u8，
  包号查生成表），但只接了 START→0 与破坏→255；ABORT 松开无扇出（B 屏裂纹残留）、
  换目标/断线无取消。本任务只做广播接线（p85–p89 各有任务不动）。
  Pumpkin 真源：`block_destroy_stage.rs` 全文（entity VarInt + BlockPos + `destroy_stage: i8`
  0..=9 / -1 清除，-1 即 u8 255；`curl` 现拉只读参照，未进仓库）+ `multi_block_update.rs`
  的 BlockPos pack 口径对照。
- 口径：`destroy_stage` 开关（库默认关、生产开，既有 e2e 包流不变）；
  C2S PlayerAction(0x29) 权威判定后即时 Ack（本人）+ 动画扇出（视距内其它连接，
  hub `broadcast` 与 0x08 同口径）：生存 START 合法→`set_dig_target` + stage 0
  （`destroy_stage_for_progress(0.0)`；换目标旧格先 255）；非法 START（回滚）→
  `take` 清残留；CHANGE→同目标 stage 0 刷新（本人不 ack，包流逐字节不变）；
  ABORT/STOP→本格 255（旧目标不同格一并 255）；断线→`enter_play_with_options`
  清理在 `unregister` 前 `cancel_dig_overlay`（entity 拿得到）。创造即时破坏与
  Q 扔不发动画（`!creative` 门 + Q 扔走 `handle_throw_action`）。
  无计时模型，不按硬度推进 1..=9（`destroy_stage_for_progress` 纯映射先行 pin 住）。
- 实现：`mc-protocol/.../play_block.rs`（`destroy_stage_for_progress` +
  `encode_block_destruction_packet`）+ `mc-network/src/broadcast.rs`
  （`dig_targets` + set/take/cancel + `unregister` 清状态 + 模块头 TODO 关闭）+
  `login_route/mod.rs`（`start/cancel/cancel_at/refresh_dig_overlay` + 主循环接线，
  创造门）+ `login_route/login.rs`（断线取消）+ `docs/packet-map-777.md` §14。
- 单测（8 新增）：`play_block` 协议 2（映射表 0.0→0…1.0→9 + 越界/NaN/±inf 钳制 +
  framed 包号 0x05；旧 `dig_status` 一字未动）+ `broadcast` 联动 3
  （set/take/换目标/注销清状态 + 取消 255 entity/pos/只到视者 + 本人/视距外零包 +
  无登记回退 entity 1）+ e2e（`destroy_stage.rs` 4：按住→B 收 0 → CHANGE 刷新 0 →
  松开→B 收 255 且服务端目标清；换目标旧 255→新 0 保序；STOP 破坏 Update+255 双到、
  本人无 0x05、视距外 C 零 0x05；断线→B 收 255）。
- 验证：`cargo test --workspace --exclude mc-server` **631 passed / 0 failed**
  （623 + 8；mc-network lib 176 含联动 3，e2e 单跑复核通过；并行 flake 本轮未现）；
  `cargo test -p mc-server` 全绿（lib 22 + 集成 53/5/3/1，与 P83 基线一致）；
  6 个 `gen_*.py --check` 全一致；`check_budget.sh` 无新增 WARN（两处 WARN 均为
  HEAD 历史遗留文件）；`cargo build --workspace` 无本任务新增 warning。
  本环境无 live 服，真机双人挖掘目视回归（A 按住挖 B 见裂纹、松开裂纹消）待补跑。
- 残留：1..9 按硬度/tick 推进不做（无计时模型，映射函数已 pin 供后续复用）；
  CHANGE 不同目标刷新不建新目标（须先 START）；创造/Q 扔刻意无动画。

### 5.74 P85 Tab 头尾 + 玩家队伍实包（TabList 0x7D + SetPlayerTeam 0x6F）

- 背景：P81 只做了 Tab 条目（0x47），头尾文案与队伍一直在 packet-map 标注
  “INITIALIZE_CHAT/DISPLAY_NAME/PRIORITY/HAT 未做”（§5.70 §1.1）。
  本任务只做头尾 + 队伍基础（p86–p89 各有任务不动）。
  Pumpkin 真源：`tab_list.rs` 全文（header/footer 两个 `write_component`）+
  `set_player_team.rs` 全文（TeamMethod 0..=4 + 26.3 分支 `version >= V_26_2`
  的 params 线序：display + prefix + suffix + nametag VarInt + collision VarInt +
  有无 color bool + 可选 color VarInt + friendlyFlags i8；Create/Add/Remove 带
  VarInt 人数 + 每人 String(40)；`nametag_visibility_to_id` /
  `collision_rule_to_id` 映射 + `color>=0 && !=21 → present`）+
  `packet.rs` 生成表（`TAB_LIST=125` / `SET_PLAYER_TEAM=111`，
  别名 `PLAYER_LIST_HEADER_AND_FOOTER`），`curl` 现拉只读参照，未进仓库。
  包号另与本仓库 `data/777/packets.json`（`tab_list` 125 / `set_player_team` 111）
  + wiki 777 Play 表交叉确认（§15），不猜号。
- 口径：26.3（>=1.20.3）component 走网络 NBT；纯文本无样式时是 StringTag，
  与 SystemChat 同写器（`encode_component`/`decode_component`），compound 直接拒绝
  （不错位整条流，沿 P78 口径）；team_name ≤16 字符（vanilla `String(16)`）、
  队员名每人 ≤40 字符（Pumpkin `write_string_bounded(player, 40)`），超限拒绝；
  未知 method（非 0..=4，含负数）整包拒绝；`color` 口径
  `Some(0..=20)` present（vanilla ChatFormatting），`None`/越界编码为缺席，
  true+21/负数/越界解码拒绝；未知 nametag/collision id 解码拒绝；
  编码侧未知可见性字符串按 `always`(0) 兜底（服务端只发 vanilla 可解值，单测锁定）。
  `tab_list` / `player_team` 两个开关（库默认关、生产开，既有 e2e 包流不变）。
- 实现：`mc-protocol/.../play_tab.rs`（`TabList` + `TeamMethod`/`TeamInfo`/
  `PlayerTeam` + framed helpers + `mod.rs` 生成表回归加 2 项）+
  `mc-network/src/tab_team.rs`（`TabTeamState` 存 hub：文案模板 + 队伍表
  `BTreeSet` 定序；`broadcast_tab_list` / `send_join_teams` /
  `announce_leave_tab_list` / `announce_leave_teams` / `create/add/remove_members` +
  `team_snapshot`；默认全体队 `all`；`{online}` 占位渲染）+
  `broadcast.rs`（只加 `tab_teams` 字段，逻辑全在 tab_team）+
  `config.rs`/`login.rs`（`tab_list`/`player_team` + Join 序列尾部
  Tab 全服广播 + 队伍补齐/吸纳 + 断线移除/注销后重发 Tab）+
  `handshake_route.rs`（透传）+ `main.rs`（生产开）+
  `mc-server/src/admin_tab.rs`（新模块，`GET|POST /api/tab` +
  `GET /api/teams` + `POST /api/teams|/api/teams/members`，从 `admin.rs` 拆出，
  文件预算 2000 行所迫；`AdminResponse::json/err` 提为 `pub(crate)`）+
  `docs/packet-map-777.md` §15。
- 服务端行为（单测锁定）：Join 先 unicast 补齐既有队伍（每队一个 Create 全量成员），
  再把新人加入默认队并全服广播 AddPlayers（含新人自己，与 P81 同形）；
  Tab 全服广播一次（header 原文 + footer `{online}` 换当前在线数，
  默认 `Rust MC 26.3 (777) self-made` / `在线 {online} 人`，可后台改）；
  退服先移出所有队伍并向其它在线广播 RemovePlayers（注销前），注销后再重发 Tab
  （在线数已是最新）；默认队被后台删掉后不再自动重建（只补齐不吸纳）。
  后台幂等：重复 add/remove 零包但 200（`added/removed=false`）。
- 单测（16 新增）：协议 7（包号 125/0x7D + 111/0x6F 三源一致；Tab 8B 逐字节；
  Create 逐字节 + color/可见性 roundtrip + 全 method framed roundtrip；
  未知 method/截断/超限/负人数/坏可见性/true+21 矛盾色/compound 拒绝）+
  net 行为 6（模板默认 + `{online}` 渲染；全服重发人人收；leave Tab 只到他人且
  计数已减；Join 补齐后吸纳、新人补齐含旧人、旧人只收吸纳；leave 移除通知他人、
  未入队零包；建队/加减员广播 + 校验拒绝零包 + 快照排序）+
  e2e（`tab_team.rs` 1：双连接，第二人进服→第一人收到 Tab 在线=2 与队伍 add，
  文案逐字段可解；后台改文案模拟重发两人全收；退服 RemovePlayers + Tab 在线=1）+
  admin 路由 2（`admin_tab.rs`：tab 默认/400/广播可解/单字段保持/空串清行；
  teams 建队广播可解/重名零包/加减员幂等/400 全形/GET 终态）+
  admin 真链路 1（`admin_e2e.rs`：join→`POST /api/tab` 收 0x7D→建队收 Create→
  加人收 AddPlayers→GET 复核）。
- 验证：`cargo test --workspace --exclude mc-server` **645 passed / 0 failed**
  （631 + 14 = 协议 7 + net 行为 6 + e2e 1；44 suites，e2e 单跑复核通过；
  并行 flake 本轮未现）；`cargo test -p mc-server` 全绿
  （lib 24 + main 55 + admin_e2e 6 + gameplay 3 + infra 1）；
  6 个 `gen_*.py --check` 全一致；`check_budget.sh` 无新增 WARN
  （admin.rs 1906 + admin_tab.rs 365，其余两处 WARN 均为 HEAD 历史遗留）；
  `cargo build --workspace` 无本任务新增 warning（play_chat/furnace 旧 warning 未动）。
  本环境无 live 服，真机 Tab 目视回归（进服头尾可见、队伍前缀可见、双开 Tab
  条目/颜色一致）待补跑。
- 残留：队伍删除端点不做（删队需求出现再加）；display/prefix/suffix 带样式
  component 不做（只纯文本）；`friendlyFlags` 位含义只透传不解释；
  `{online}` 只做字面替换，无其它模板语法；LATENCY 真 RTT 后续接（见 P81）。

### 5.75 P86 记分板 + 统计同步上屏（SetObjective 0x6C + UpdateScore 0x70 + DisplayObjective 0x64 + AwardStats 0x03）

- 背景：P85 只做了 Tab 头尾/队伍，记分板/统计一直在 backlog（p86–p89 各有任务，
  本任务只做记分板 + 统计基础，p87–p89 不动）。Pumpkin 真源现拉（只读参照，
  未进仓库）：`update_objectives.rs` 全文（objective + mode u8 + 条件体 display
  component + render_type VarInt + 可选 number_format；`Mode` 0/1/2，
  `RenderType` Integer=0/Hearts=1）+ `update_score.rs` 全文（entity + objective +
  value VarInt + 可选 display + 可选 number_format，26.3 分支）+
  `display_objective.rs` 全文（position VarInt + score_name String，空串清槽；
  `ScoreboardDisplaySlot` 顺序 List=0/Sidebar=1/BelowName=2/Team* 3..=18）+
  `award_stats.rs` 全文（VarInt 人数 + 每人 category VarInt + statistic VarInt +
  value VarInt；`StatisticCategory` 0..=8，Custom=8，Deaths=32）+
  `packet.rs` 生成表（`SET_OBJECTIVE`=108/`SET_SCORE`=112/
  `SET_DISPLAY_OBJECTIVE`=100/`AWARD_STATS`=3，别名 `SCOREBOARD_OBJECTIVE`/
  `UPDATE_SCORE`/`DISPLAY_SCOREBOARD`/`STATISTICS`）。`/tmp` 参照上轮已清空，
  本轮现拉；包号另与本仓库 `data/777/packets.json`（同值）+ wiki 777 Play 表
  交叉确认，不猜号。统计包确认是 category+stat+value 数组，按真值实现。
  C2S 侧 `seen_recipe.rs`（P83 已落 Remove/Settings，可参考落点）已确认落点形状。
- 口径：26.3 分支（`>=V_1_20_3` number_format + `>=V_1_20_2` VarInt slot +
  `>=V_1_18` 无界 String）；老版本分支（1.7/1.8/1.13 前 string/render_str/
  i8 slot/有界 16）不做，出现即按未知形状拒绝，不错位整条流。
  component 沿 P78/P85（纯文本 StringTag，compound 拒绝）；名字长度协议层无界
  （只受 codec 32767 上限），校验只在后台层（objective 1..=16 / entity 1..=40 /
  文案 ≤256）。未知 mode（非 0..=2）/未知 render（非 0..1）/未知 number_format
  kind（非 0..=2）/未知 slot（负数/>18）/未知 category（非 0..=8）/负人数一律
  整包拒绝（P81/P82 同口径）。`NumberFormat::Styled` 统一只写 VarInt 1
  （Pumpkin 榜侧写 VarInt 1 + 空 NBT、协议 lib 侧 TODO 只写 VarInt 1，本服统一后者，
  解码对称，偏差已在协议头标出；真机只发 Blank/Fixed/None 不受影响）。
  `scoreboard` / `award_stats` 两个开关（库默认关、生产开，既有 e2e 包流不变）。
- 实现：`mc-protocol/.../play_scoreboard.rs`（`SetObjective`/`UpdateScore`/
  `DisplayObjective`/`AwardStats` + `ObjectiveMode`/`RenderType`/`NumberFormat`/
  `ObjectiveInfo`/`StatisticEntry` + framed helpers + `mod.rs` 生成表回归加 4 项）+
  `mc-network/src/scoreboard.rs`（`ScoreboardState` 存 hub：objectives/scores/
  displays 三表 `BTreeMap` 定序；`create/remove_objective`/`set_display_slot`/
  `set_score` + `team_snapshot` 同形 `scoreboard_snapshot` + `send_join_scoreboard`/
  `unicast_award_stats`/`mined_award_body`/`death_award_body`；刪榜清分清槽广播空串）+
  `broadcast.rs`（只加 `scoreboards` 字段，逻辑全在 scoreboard）+
  `config.rs`/`login.rs`（`scoreboard`/`award_stats` + Join 序列尾部 P85 队伍之后、
  P82 能力之前 unicast 补齐既有，空榜零包；AwardStats 不补）+
  `handshake_route.rs`（透传）+ `main.rs`（生产开）+
  `login_route/block_edit.rs`（真挖 FINISH 落子 air → 本人 unicast MINED + block id + 1）+
  `login_route/mod.rs`（真重生按钮 → 本人 unicast CUSTOM Deaths + 1，经 hub 队列 loop 尾排空）+
  `mc-server/src/admin_scoreboard.rs`（新模块，从 `admin.rs` 拆出，文件预算所迫：
  `GET /api/scoreboard` + `POST /api/scoreboard/objectives|/objectives/remove|/display|/scores`，
  与 P78 同口径，空服 200）+ `docs/packet-map-777.md` §16。
- 服务端行为（单测锁定）：后台建榜（name/displayname，render 缺省 0）全服广播
  Create；设槽（0..=18，空串清槽，非空须已存在）全服广播 DisplayObjective；
  增减分（objective 须存在，entity 1..=40）全服广播 UpdateScore（value 全 VarInt，
  负分合法）；刪榜广播 Remove + 清掉其分 + 逐槽广播空串（顺序固定先清槽后刪榜）。
  Join 先 unicast 补齐既有（每榜一个 Create 全量参数，按名排序；每分一个
  UpdateScore，按 (榜,人) 排序；每槽一个 DisplayObjective，按槽排序）。
  统计 per-player unicast：挖掘 MINED(0) + block id + 1；死亡 CUSTOM(8) +
  Deaths(32) + 1（绝对值口径，后续接累计见残留）。后台幂等：重复建榜/未知榜等
  400 且零包（与队伍同形）。
- 单测（14 新增）：协议 7（包号 108/0x6C + 112/0x70 + 100/0x64 + 3/0x03 四源一致；
  Create 18B 逐字节；Hearts + Fixed + Update + Remove + Blank/Styled 对称；
  Score 13B 逐字节 + 负分；Display 5B 逐字节 + 空串清槽；Stats 4B 逐字节 + 空数组 +
  多条；未知 mode/render/kind/slot/category/负人数/截断/坏 component 全拒绝）+
  net 行为 6（建榜广播 + 校验零包 + 快照排序；设槽校验 + 清槽；设分校验；
  刪榜清分清槽 + 顺序；Join 补齐 Create/Score/Display 定序；AwardStats 包体逐字节 +
  unicast 隔离 + 离线 false）+ e2e（`scoreboard_stats.rs` 1：双连接，后台建榜设分→
  两端同收 Create + Display + Score 且 display 上屏可解；C 补齐定序；真挖一次→
  MINED 统计包到达；尸体真按重生按钮→ CUSTOM Deaths 到达）+
  admin 路由 3（`admin_scoreboard.rs`：空快照；建榜删榜广播可解/重名零包/400 全形；
  设槽设分广播可解/400 全形/清槽/GET 终态）+
  admin 真链路 1（`admin_e2e.rs`：join→建榜收 0x6C→设槽收 0x64→设分收 0x70→GET 复核）。
- 验证：`cargo test --workspace --exclude mc-server` **659 passed / 0 failed**
  （645 + 14 = 协议 7 + net 行为 6 + e2e 1；并行 flake 本轮未现）；
  `cargo test -p mc-server` 全绿（lib 27 + main 58 + admin_e2e 7 + gameplay 3 + infra 1
  = 96 = 89 + 7）；6 个 `gen --check` 全一致；`check_budget.sh` 无新增 WARN
  （`admin.rs` 1913 + `admin_scoreboard.rs` 371，其余 WARN 均为 HEAD 历史遗留）；
  `cargo build --workspace` 无本任务新增 warning。本环境无 live 服，真机记分板
  目视回归（进服侧栏可见、双开同步、杀/挖统计上屏）待补跑。
- 残留：`ResetScore`（0x50 删分）不做（增减分走 UpdateScore 覆盖）；Styled 完整
  style NBT 不做（只发 Blank/Fixed/None）；statistic_id 细分不做（只验 category）；
  记分板不落盘（内存态，重启清零，与队伍同形）；放置暂不推 AwardStats（后续接）；
  AwardStats value 恒 1（绝对值口径，累计后续接）；p87–p89 todo 未动。

### 5.76 P87 命令声明与补全（Commands 0x10，关闭“/ 补全无声明”）

- 背景：P86 只做了记分板/统计，`/ ` 补全一直无声明（客户端只显示裸 `/`，无参数
  提示；p87–p89 各有任务，本任务只做声明与补全基础，p88–p89 不动）。Pumpkin 真源
  本轮现拉失败（只读参照，未进仓库；本环境 DNS 不通，
  `curl raw.githubusercontent.com/.../commands.rs` 直接 `Could not resolve host`），
  残留：联网后重拉 `pumpkin-protocol/.../client/play/commands.rs` 全文
  （flags/children/redirect/name/parser/props/suggestionsType 分支）+
  `command.rs`/`brigadier.rs` parser codec（string/greedy/integer/range/entity 等
  常用 parser id）+ `packet.rs` 生成表 `COMMANDS` 三方复核。包号先用本仓库
  `data/777/packets.json`（`clientbound.play/commands` = 16 = `0x10`）+
  wiki 777 Play 表同值交叉确认（不猜号），已在 `play_commands.rs` 模块头标出离线兜底。
- 口径：wiki 26.3 `Commands` 页布局（Pumpkin 待复核，偏差已标）：
  `VarInt 节点数 + 节点数组 + VarInt root`；节点 =
  `flags u8`（`0x03` type 0 root/1 literal/2 argument；`0x04` executable；
  `0x08` has redirect；`0x10` 有 suggestions；保留位须 0）+
  `VarInt children 数 + VarInt 索引数组` +（has redirect）`VarInt redirect` +
  （type 1/2）`name String` +（type 2）`parser String + props` +
  （has suggestions）`suggestions String`（如 `minecraft:ask_server`）。
  parser 白名单（最小可用）：`brigadier:bool`（无载荷）/
  `brigadier:string`（VarInt 0 single/1 quotable/2 greedy，越界拒绝）/
  `brigadier:integer`（u8 flags `0x01` min/`0x02` max + 可选 i32 BE）/
  `brigadier:float`（f32 BE）/`brigadier:double`（f64 BE）/`brigadier:long`
  （i64 BE）；`minecraft:*` 系未知 parser 整包拒绝（本服声明树只用白名单）。
  数字 bound 用固定 BE（wiki 口径；若 Pumpkin 真值是 VarInt，真机联调以抓包为准）。
  防炸包上限：节点数 `1..=256`、children `0..=32`、索引/redirect/root 越界、
  负数/保留位/类型错配（root 带名、literal 带 parser、argument 缺 parser）一律整包拒绝。
- 实现：`mc-protocol/.../play_commands.rs`（新，`CommandNodeType`/`StringArgType`/
  `ArgParser`/`CommandNode`/`Commands` + `encode/decode_body` + framed 打包；
  `packets/mod.rs` 注册 + 生成表回归加 1 项）+
  `mc-commands/src/lib.rs`（真相源扩展：`CommandArg`/`CommandSpec`/
  `BUILTIN_COMMAND_SPECS` 7 literal 定序 + `BUILTIN_COMMAND_NODE_COUNT` 15 +
  `BUILTIN_COMMAND_NAMES` + `builtin_command_graph()`）+
  `mc-network/src/commands.rs`（新，`commands_tree()`/`commands_body()` 15 节点；
  root + 7 literal + 7 argument，gamerule 为 rule → value 两段链；string/integer/
  bool 全覆盖，字串带 `ask_server` 起步；`lib.rs` 注册/重导出 + `Cargo.toml` 加
  `mc-commands` 依赖）+ `config.rs`/`login.rs`（`commands` 开关 + Join 序列尾部
  配方书之后直写一次 + `handshake_route.rs` 透传 + 生产 `main.rs` 开 +
  `docs/packet-map-777.md` §17）。
- 服务端行为（单测锁定）：Join 完成后直写一次 15 节点树（顺序固定：gamemode/
  weather/time/say/help/op/gamerule；help 无参可裸跑，其余 literal 各连 1 段，
  gamerule 两段；time 整数 `0..=24000` 有界，say 贪婪无建议，gamerule rule 单词+
  建议 → value 布尔）。C2S `chat_command`（0x07）执行语义不动（play_loop 仍忽略）。
- 单测（8 新增）：协议 4（包号 16/0x10 + 生成表一致；root+help 12B 逐字节 +
  framed；string/greedy/bool/整数/浮点/长整 roundtrip + 建议起步；未知 type/
  保留位/未知 parser/坏 string 子类型/坏整数 flags/空树/负数/超限/children 超限/
  索引越界/root 越界/截断全拒绝）+ `mc-commands` 1（7 literal 定序 + 必含 6 命令 +
  四分支 + gamerule 两段 + 15 节点）+ net 联动 2（15 节点 exact + literal 名三 pin +
  可执行/链/建议分支；生产包体解回 exact）+ e2e（`commands.rs` 1：Join 后收到
  0x10 且根可解、15 节点、literal 名与命令表一致、整数/贪婪/布尔链可解）。
- 验证：`cargo test --workspace --exclude mc-server` **667 passed / 0 failed**
  （659 + 8 = 协议 4 + commands 真相源 1 + net 联动 2 + e2e 1；并行 flake 本轮未现，
  单跑复核通过）；`cargo test -p mc-server` 全绿（lib 27 + main 58 + admin_e2e 7 +
  gameplay 3 + infra 1 = 96，与 P86 基线一致）；6 个 `gen --check` 全一致；
  `check_budget.sh` 无新增 WARN（两处 WARN 均为 HEAD 历史遗留；
  `commands.rs` 未用导入已修）；`cargo check --workspace --tests` 无本任务新增
  warning。本环境无 live 服，真机 `/` 补全目视回归（进服 `/` 有 7 命令提示、
  参数贪婪/整数/布尔手感）待补跑。
- 残留：`minecraft:*` parser 全系；redirect 重定向树；`command_suggestions`
  （0x0F）按需补全包不做；Pumpkin 真值待联网复核（包号/props bound 编码）；
  p88–p89 todo 未动。

### 5.77 P88 音效粒子反馈实包（SoundEffect 0x77 + LevelEvent 0x2F + LevelParticles 0x30）

> Pumpkin 真源现拉（只读参照，未进仓库）：`sound_effect.rs::CSoundEffect`
> （26.3 分支：IdOr + category VarInt + pos i32×3 BE + volume/pitch f32 + seed i64）
> + `level_event.rs::CLevelEvent` / `worldevent.rs::CWorldEvent`（同布局：
> event i32 BE + BlockPos + data i32 BE + 距离无关 bool）
> + `particle.rs::CParticle`（26.3 分支：particle_id VarInt 在前 + data 变长 +
> 双 bool + pos/offset/speed + count VarInt + randomization VarInt）
> + `pumpkin-data` 生成表（`SOUND`=119/`LEVEL_EVENT`=47/`LEVEL_PARTICLES`=48）
> + 本仓库 `data/777/packets.json` 同值 + minecraft.wiki 777 Play 表
> （0x77/0x2F/0x30）+ wiki `World Event` 表（2001 破坏/1023 wither）+
> wiki `Particles` 表（block 系/blockstate·dust/transition）三方确认，不猜字节。
> 爆炸无专用 LevelEvent（真爆炸走 `Explode` 0x24，残留不做），爆炸落点用
> 1023（wither 占位）+ global=true，偏差已标。

- 协议（`play_effects.rs` 新文件 + `mod.rs` 注册/三包号漂移测试）：
  SoundEffect（Direct 内联 `String+bool+可选 f32` / Registry `id+1`，category
  0..=10，pos ×8 定点一次缩放）+ LevelEvent（event/pos/data/global，
  2001 破坏 + 1023 爆炸占位常量）+ LevelParticles（id + 按 type 变长 data +
  双 bool + pos/offset/三轴 speed（Pumpkin 单值复制）+ count VarInt +
  randomization 0..=2；block 系 5 种 VarInt state / dust Int+Float /
  transition Int+Int+Float / 其余 0..=127 非 data 型直通 / 未实现 data 型
  13 种 + 越界 id 整包拒绝）。
- 服务端（`sound_particles.rs` 新文件 + `config.rs`/`login.rs`/`handshake_route.rs`/
  `block_edit.rs`/`mod.rs` 落点 + `main.rs` 生产开；`sound_particles` 开关库默认关）：
  破坏/放置（实际落子且 `old != new`）→ LevelEvent 2001（data 取旧/新 state，
  global=false）+ block 粒子（同 state，方块中心，30 粒预设），本人直写 + 视距扇出
  （0x08 同口径，回滚不带）；爆炸 `broadcast_explosion`（1023 全服 broadcast_all，
  暂无生产调用方，供未来/TNT）；进服/重生（传送仅此两处）→ SoundEffect levelup
  一次（Players/1.0/1.0/seed 0，直写本人）；Join 序列尾部（命令声明之后、天气直补
  之前）；重生在回血成功后、掉落重生前。
  后台（`admin_effects.rs` 新文件 + `admin.rs` 路由 + `lib.rs`/`main.rs` 注册）：
  `POST /api/effects/sound`（名或数字 id + category 缺省 7 + 必选 xyz + volume/pitch
  缺省 1.0）/ `POST /api/effects/particles`（数字 id + 必选 xyz + count 缺省 10 +
  block 系须带 state + dust 缺省红/1.0），按方块视距扇出，`sent` 记接收者数，
  400 口径与 P85/P86 同形，空服 200；走 hub 直发，不受 net 开关影响。
- 单测（协议 10：三包号 119/47/48 + 生成表一致；LevelEvent 17B 逐字节 + framed
  0x2F + 爆炸占位尾 5B + 截断/坏 bool/负坐标往返；SoundEffect Direct 63B 逐字节
  + 定点一次缩放 + framed 0x77 + Registry 逐字节 + range + category 越界/负数/
  负 id/超 u16；category 0..=10 全值 + 11/负数拒绝；Particles block 54B 逐字节 +
  framed 0x30 + dust 61B 逐字节 + transition/None roundtrip + 截断全拒绝 +
  未知 id/未实现 12 种/负 state/截断 dust/负 count/坏 rand/坏 bool 全拒绝）
  + net 联动 6（进服/重生包体 shape + 定点；破坏/爆炸包体 shape + 中心；
  视距扇出近收远不收 + 本人不收 + 放置取新 + 无变化零包；爆炸全服扇出；
  sound/particles `make_*` 400 口径各 7/6 项）+ e2e 3（进服收 levelup 0x77
  可解；破坏一方草→本人 BlockUpdate+效果+Ack、视者收 2001（pos 一致、data=草）
  + block 粒子（同 state、方块中心）、远端 700ms 无 0x2F/0x30；放置→视者收
  2001（data=新石头）+ 同 state 粒子）+ admin handler 1（400×10 项 + 空服 200 +
  近收远不收 + sent=1 + 包体可解）+ 路由冒烟 1 + admin 真链路 1（真服真面板：
  手动音效→客户端收 0x77 可解 + 手动粒子→收 0x30 可解 + 未知粒子 400）。
- 验证：`cargo test --workspace --exclude mc-server` 全绿（686 passed / 0 failed；
  并行 flake 本轮未现）+ `cargo test -p mc-server` 全绿（101 = 96 + 5：
  handler×2 + 冒烟×2 + 真链路×1）+ 6 个 `gen --check` 全一致 +
  `check_budget.sh` 无新增 WARN（2 处均为 HEAD 历史遗留；`admin.rs` 冒烟测试已
  移入 `admin_effects.rs` 避免新 WARN）。本环境无 live 服，真机音画目视回归
  （破坏粒子+破坏音/进服提示音/后台手动音效粒子）待补跑。
- 残留：`Explode` 0x24（knockback/粒子池）；item/vibration/trail 等复杂粒子 data；
  SoundEvent registry 发送（服务端恒内联）；`SoundCategory::Ui` 显示名沿 Pumpkin
  复数形；爆炸生产调用方（无 TNT 点燃/苦艾系统）；p89 todo 未动。

### 5.78 P89 可见玩家装备同步实包（SetEquipment 0x68，关闭 P84–P89 队列收尾）

> Pumpkin 真源现拉（只读参照，未进仓库）：`set_equipment.rs::CSetEquipment`
> （26.3 分支，`V_1_16+` 口径：`entity VarInt` + `equipment` 数组，每项 `slot i8` +
> `ItemStack`；`slot` 低 7 位是槽位、高位 `0x80` 是延续位：非末项置位
> （`slot | -128`），末项清零；读侧 `value & 0x80 == 0` 即终止，空数组无终止字节
> 必截断）+ `pumpkin-data` 生成表 `packet.rs`（`SET_EQUIPMENT = 104`，别名
> `ENTITY_EQUIPMENT`）+ 本仓库 `data/777/packets.json`
> （`clientbound.play/set_equipment = 104`）+ vanilla
> `ClientboundSetEquipmentPacket`（26.3 `0x68`，`entity + List<Pair<EquipmentSlot,
> ItemStack>>`，`CONTINUE_MASK = -128`）+ vanilla `EquipmentSlot` 声明顺序
> （MAINHAND=0/OFFHAND=1/FEET=2/LEGS=3/CHEST=4/HEAD=5/BODY=6/SADDLE=7）+
> wiki `Player Inventory`（5-8 = head/chest/legs/feet，45 = offhand）三方确认，不猜号。
> Slot 复用已有容器 Slot 写器（`play_entity::Slot`：count/item/组分数 +
> potion_contents 组分 53 真载荷，P77/P83 口径）。

- 协议（`play_equipment.rs` 新文件 + `mod.rs` 注册/包号漂移测试）：
  `EquipmentSlot` 0..=7（`>=8` 整包拒绝）+ `SetEquipment{entity, entries}`（单槽/
  多项同编解码；首项起逐项 `slot | (has_next ? 0x80 : 0)`，Pumpkin `slot | -128`
  同口径）+ `encode_set_equipment_packet` 组帧；解码至少 1 项，未知槽位/空数组/
  截断/末项后多余字节（延续位提前清零的畸形）/超长延续（>8 项防 OOM）一律
  `UnexpectedEof` 整包拒绝。背包 5/6/7/8/45 → HEAD/CHEST/LEGS/FEET/OFFHAND
  映射按 wiki 双确认（`equipment.rs::inv_slot_to_equipment` 单测锁定）。
- 服务端（`equipment.rs` 新文件 + `config.rs`/`handshake_route.rs`/`login.rs`/
  `mod.rs` 落点 + `main.rs` 生产开；`equipment` 开关库默认关）：
  换主手（C2S `0x36` 切 `selected` 后主手单项包视距扇出，含空清零）；
  穿脱盔甲/副手（窗口 0 点击前后快照 6 槽，变更槽单槽单包视距扇出，含空清零；
  合成/主包等非装备槽不变零包；Q 扔/放置改主手内容暂不扇出，最小可用残留）；
  Join 尾部（P86 记分板之后、P82 能力之前）新老人互补：新人收视距内旧人当前装备
  （每人一个多项包，只含非空槽，全空零包），旧人收新人当前装备（一个多项包
  视距扇出，全空零包）；entity=对外 id，item=真实 Slot 快照（含数量/组分）。
- 单测（协议 6：包号 104/0x68 + 生成表一致；槽位 0..=7 全值 + 8/127 拒绝；
  主手单项 6B 逐字节 + 组帧 0x68；胸甲+护腿延续位（首 `0x84` 末 `0x03`）+ 空 Slot
  清零；药水瓶组分往返；截断全拒绝 + 空数组 + 未知槽位 8/127 + 提前终止多余字节 +
  末项置位无终止 + 超长 9 项全拒绝）+ net 联动 4（盔甲表映射；视距扇出近收远不收 +
  本人不收；Join 新人收旧人多项包 + 旧人收新人主手 + 空/视距外零包）+ e2e 2
  （Join 新人收旧人胸甲 + 旧人收新人主手石头；A 切主手 0→1→B 收主手泥土单项、
  A 本人不收，A 穿胸甲（9→光标→6，拿起不动、落子才扇）→B 收胸甲单项，
  slot/item 与服务端快照一致）。
- 验证：`cargo test --workspace --exclude mc-server` 全绿（698 passed / 0 failed =
  P88 基线 686 + 本轮 12：协议 6 + net 联动 4 + e2e 2；并行 flake 本轮未现）+
  `cargo test -p mc-server` 全绿（101）+ 6 个 `gen --check` 全一致 +
  `check_budget.sh` 无新增 WARN（`login_route/mod.rs` 2246 + `crafting.rs` 3462
  均为 HEAD 历史遗留，本轮新文件 286/290/216 行无 WARN）。本环境无 live 服，
  真机第三人称目视回归（换主手/穿脱盔甲它机可见、Join 新老人互见）待补跑。
- 残留：`BODY`/`SADDLE` 无生产发送方（仅解码保留）；Q 扔/放置/拾取改主手内容暂不扇出
  （仅 `0x36` 切换 + 窗口 0 点击两处触发，后续按需扩展）；其它窗口改背包的 held
  联动未做；创造槽/换目标/断线无需清装备（RemoveEntities 已清整实体）。
- P84–P89 队列收尾小结：P84 挖掘动画 0x05 + P85 Tab/队伍 + P86 记分板/统计 +
  P87 命令声明 + P88 音效粒子 + P89 装备同步共 6 包族全部落地，均为“协议包 +
  落点 + 单测/e2e + 文档”同口径、开关库默认关生产开、Join 尾部按 P85→P86→P89→
  P82→P83→P87→P88 顺序不插既有包序；`tasks/p84–p89` 可全关 done，真机目视回归
  （挖掘裂纹/Tab/记分板/命令补全/音画/第三人称装备）统一待补跑，见
  `docs/real-machine-checklist.md` 后续补项。

### 5.79 P90 broadcast.rs 按域拆目录模块（纯重构，零行为变更）

> `crates/mc-network/src/broadcast.rs`（1213 行）按域拆成目录模块，
> 原文件收敛为门面（模块声明 + `pub use` 重导出）。无逻辑/包号/并发语义变更，
> 外部 `crate::broadcast::{BroadcastHub, ...}` 与 `mc_network::broadcast::...`
> 路径全部可用，`lib.rs` 的 `pub mod broadcast;` / `pub use broadcast::{...}` 不动。

- 新模块划分（`crates/mc-network/src/broadcast/`，注释随各自函数搬迁）：
  `types.rs`（`QueuedPacket`/`GameMode`/`MergeKey`/`PendingOutbox`/`HubConn`/
  `OnlineEntry`/`PlayerEntityState` + `ADMIN_KICK`/`DEFAULT_*` 常量；`HubConn`/
  `PendingOutbox` 字段与 `MergeKey` 为 `pub(super)`，仅子树内可见）；
  `hub.rs`（`BroadcastHub` struct + `Debug` + `new` + 注册/快照/查找/注销/
  `conn_pos`/`conn_ids`/`update_pos`/`gamemode`/`len`/`contains`；
  `tab_teams`/`scoreboards` 字段保持 `pub(crate)`，其余字段 `pub(super)`）；
  `presence.rs`（P43 在场：`enable_player`/`player_state(s)`/`update_player_pose`/
  `is/mark/unmark/known_ids` + P84 挖掘目标 `set/take/cancel_dig_overlay`）；
  `fanout.rs`（`recipients_in_view`/`unicast`/`kick`/`broadcast`/`broadcast_all`/
  聊天节流门 `try/set/chat_min_interval` + P54 A3 `throttle/max_queue/stats`/
  `queue/drain_throttled`；`unix_millis` 经 `super::events` 引用）；
  `events.rs`（`unix_millis`（`pub(super)`）/`announce_join`/`announce_quit`/
  `weather_bodies`/`broadcast_weather` + `pub(crate)` 的
  `chunk_of_pos`/`chunk_in_view`，供 `equipment`/`player_visibility` 复用）；
  `tests.rs`（原 `mod tests` 整体搬迁，`use super::*` 指向门面不变，
  另加 `use mc_core::ChunkPos` 一行——原经父模块 `use` 由 glob 带入，
  门面不保留会导致非 test 构建 unused 警告）。
- 跨模块同 `impl BroadcastHub` 需字段可见性：已有 `scoreboard.rs` 跨模块
  `impl BroadcastHub`（`mined/death_award_body`）先例；门面重导出保证
  API 零变更（`DEFAULT_BROADCAST_MAX_QUEUE` 等常量路径不变，
  `BroadcastHub::DEFAULT_MAX_QUEUE` 关联常量仍在 `hub.rs`）。
- 验证：`cargo test --workspace --exclude mc-server` 全绿（698 passed / 0 failed，
  与 P89 基线逐数一致，无搬迁计数差异）+ `cargo test -p mc-server` 全绿
  （101 = 60+29+8+3+1）+ 6 个 `gen --check` 全一致 +
  `check_budget.sh` 无新增 WARN（仍为基线 2 处；broadcast.rs 1213 行门面化，
  新文件均远小于阈值）+ 全 workspace `cargo check` 警告 diff 为空（29 条，
  逐行与基线一致；`--tests` 的 `furnace.rs raw` 警告经 stash 确认为基线既有）。
  门面 `broadcast.rs` 自身 rustfmt-clean；子模块内搬迁代码与原文件逐字节一致
  （原文件本就有 54 处 rustfmt 偏离，属仓库既有风格，不碰）。
- 残留：无；p91（drop_state 拆分）保持 todo 未动。

### 5.80 P91 drop_state.rs 按域拆目录模块（纯重构，零行为变更）

> `crates/mc-network/src/drop_state.rs`（1911 行；已有子模块
> `gameplay`/`survival`/`timer_io`/`session_persist`/`tests`）按域拆成目录模块，
> 原文件收敛为门面（模块声明 + `pub use` 重导出）。无逻辑/tick 时序/锁顺序
> （items→orbs）/存档键变更，外部 `crate::drop_state::{DropState, ...Session}`
> 路径全部可用，`lib.rs` 无需改。

- 新模块划分（`crates/mc-network/src/drop_state/`，注释随各自函数/结构体搬迁）：
  `sessions.rs`（`Craft9/Stone/Furnace/Campfire/Smith/BrewSession` + `DragState`
  保持 `pub`；`CropEntry`/`PlantEntry` 及字段为 `pub(super)`，仅子树内可见）；
  `state.rs`（6 个 `DROP_/FIRST_/PLAYER_/STARTER_/DEFAULT_*` 常量 + `DropState`
  struct 定义 + `new`/`with_store`/`seed`/`save_dir`/`tick_count`；
  `items`/`orbs` 保持 `pub`（`drop_sync` 连接侧直接锁），其余字段 `pub(super)`）；
  `tick.rs`（`start/stop_global_tick` + `physics_tick`（`pub(super)`，供 tests
  同级调用）+ `tick_furnaces`/`tick_brewing`（保持 `pub(crate)`，`furnace`/`brewing`
  登录路由单测直调））；`growth.rs`（作物/新植物/树苗/树叶的登记/摘除/骨粉同步/
  测试钩子/`grow_*_now`/`schedule_leaf_decay_around` + 四个 `tick_*` 本体
  （`pub(super)`，由 `physics_tick` 调用；`broadcast_placed` 同为 `pub(super)`，
  供 tests 调用；其余小 helper 保持文件内私有）二选一落在此文件（另建
  `growth.rs`，`tick.rs` 只留调用链——跨文件 `pub` 最少）；
  `inventory.rs`（`alloc_id`/身份/读盘/刷盘/`player_tag`/附魔/`with_inventory`/
  `known` + `set_hub`/`set_cache`/`set_world_time`/`world_time`/
  `set_craft_session_persist`/`craft_session_persist`；
  `lock_invs`/`lock_uuids`/`read_stored_player` 提为 `pub(super)`
 （`survival`/`gameplay`/`session_persist` 同级复用），其余小锁 helper 保持私有）。
- 门面只留模块声明 + `pub use`（`DropState`/6 会话类型/6 常量/`enchant/gamemode/stat`
  三函数；`mod` 按 rustfmt 字母序，门面自身 rustfmt-clean；搬迁代码字节一致，
  不碰原文件既有 rustfmt 偏离）。
- 既有子模块仅换导入：`timer_io` 的 `use super::*` 换显式导入（`sessions` 类型 +
  `DropState` + `timer_spec` + `PlantKind`/`TimerKind`/`TimerRecord`/`MutableWorld` +
  `Ordering` + `warn`）；`tests` 加 4 行显式导入（`PlayerInventory`/`SurvivalState`/
  `Arc`/`Duration`+`Instant`/`MutableWorld`/`WorldStore`，原经父模块 glob 带入）；
  `survival`/`gameplay`/`session_persist` 零改动（`lock_invs` 等经 `pub(super)` 可见）。
- 验证：`cargo test --workspace --exclude mc-server` 全绿（698 passed / 0 failed，
  与 P90 基线逐数一致）+ `cargo test -p mc-server` 全绿（101）+ 6 个 `gen --check`
  全一致 + `check_budget.sh` 无新增 WARN（仍为基线 2 处）+ 全 workspace
  `cargo check` 警告 diff 为空（29 条，逐行与基线一致）。
- 残留：无。

### 5.81 P92 配方书空书修复（UpdateRecipes 0x88 全量 + 真实分类 + crafting_open）

> 用户真机回报：右键工作台 3x3 界面能开，但配方书（绿书）为空。
> 根因（P83 残留，见 `play_recipe_book.rs:29`）：P83 只发了 RecipeBookAdd
> （解锁态 0x4B）+ Settings（0x4D），没发 UpdateRecipes（0x88=136，
> `data/777/packets.json` 实测值）全量配方注册表同步——原版客户端没有明细
> 渲染不出条目。另 P83 把 1185 条 category 全填 3（misc），crafting 台
> building/redstone/equipment 页会全空。
> 背景（Pumpkin 为准；`/tmp` 参照现拉只读、不进仓库）：现拉
> `pumpkin-protocol/.../play/update_recipes.rs`（raw_data 透传）+
> 同仓 `codec/recipe.rs`（DynamicRecipe 编码）全文 +
> `recipe_book_add.rs`（display/slot/category/flags 真值 + station/group/
> requirements 完整形）+ pumpkin-data `generated/packet.rs` 的 UPDATE_RECIPES
> 与我们 `packets.json`（update_recipes=136）交叉确认；26.3 wiki 的
> `update_recipes` 另有 Property Sets / Stonecutter 新结构，本服按任务口径先发
> “1185 条 DynamicRecipe”最小可用（见下残留）。

- 协议（`play_update_recipes.rs` 新文件 + `mod.rs` 注册/包号漂移测试）：
  `PLAY_UPDATE_RECIPES_S2C_ID`=136=0x88（生成表派生）；`UpdateRecipe`
  0 shapeless / 1 shaped（宽高 + w*h 格，1..=3 越界拒绝）/ 2 furnace
  （配料 + 产物最小形；生产 1185 无炉子条目，合成测试覆盖）；
  每条 = `type VarInt` + `group String` + `category VarInt`（0..12 越界拒绝，
  与 Add 同界）+ 按 type 载荷 + `result SlotDisplay`（复用 Add 槽位 0/1/4/5/10，
  未知 slot 整包拒绝）；`UpdateRecipes` = VarInt 条数 + 逐条；
  未知 type/负条数/负人数/截断一律 `UnexpectedEof` 整包拒绝（P81/P82 同口径）。
  单测 4：包号 0x88 + 生成表一致 + type 锚点；最小 shapeless 12B 逐字节 +
  framed 0x88；三形 roundtrip + 空全量；未知 type/category/slot + 负数 +
  定形越界 + 逐字节截断全拒绝。
- 服务端（1185 表真实分类/组 + Join 三包序 + Settings 开盖）：
  `gen_recipes.py` 从 `data/777/full/recipes/*.json` 补读 `category`/`group`
  真值（二选一已锁定，不另起数据源；缺 category 默 3 misc，缺 group 默 ""；
  building 0 / redstone 1 / equipment 2 / misc 3，food→3/blocks→0 按 Pumpkin
  crafting 口径；分布 493/120/108/464 exact pin，四页非全零）；
  `Recipe` 新增 `category: i32` + `group: &'static str`，`ENTRY_RE` 兼容旧 6 组
  （迁移默认 3/""），vanilla 对齐时用真值刷新旧全 3；
  `recipe_book.rs` 的 Add/UpdateRecipes 共用 `slot_for_need/cell`（composite 口径
  不变）+ 真实 category/group，`update_recipes_entries/body` 全量 1185，
  `join_recipe_book_packet_order` = [0x88,0x4B,0x4D] 单测 pin；
  `RecipeBookSettings::default_crafting_open`（[1,0,0,0,0,0,0,0]，filtering 全关）
  供 Join，`default_closed` 保留（旧单测仍过）；
  `login.rs` 的 `send_join_recipe_book` 改三连发（先 0x88 再 0x4B 再 0x4D，
  `debug_assert` 钉包序，不插 P82 0x41/天气包序，开关默认关旧包流不变）。
- 单测/e2e：协议 4 + net 联动 7（Add 全表 exact + category 四页 exact +
  shaped 827 + acacia_door/button/planks 真值；UpdateRecipes 全表 exact +
  distribution + 首条表序 + 解回 1185；包序 [0x88,0x4B,0x4D] pin；
  Settings 开盖 [1,0...] pin）+ e2e 1
  （Join 收 0x88 1185 + 0x4B 1185 + 0x4D 开盖，Add/Update category/group 与表一致，
  四页 493/120/108/464 exact pin，shaped 827）。
- 验证：`cargo test --workspace --exclude mc-server` 全绿（705 passed / 0 failed =
  P91 基线 698 + 本轮 7；e2e 含 recipe_book 新三包序一次过）+
  `cargo test -p mc-server` 全绿（101）+ 6 个 `gen --check` 全一致 +
  `check_recipes.py` 1185/0/0/0 + shapes 1185 一致 +
  `check_budget.sh` 无新增 WARN（仍基线 2 处：`login_route/mod.rs` 2246 +
  `crafting.rs` 3467，行数漂移无新文件 WARN）。本环境无 live 服，
  修复后请用户真机复验（配方书四页非空 + 绿书默认展开），任务 detail 注明待用户确认关闭。
- 残留（其它不动）：`place_ghost_recipe` 0x40 未做；26.3 wiki 新 `update_recipes`
  （Property Sets + Stonecutter）与本服最小可用 DynamicRecipe 差异未对齐——若真机
  仍空书/断线，按抓包对齐；Add 真完整形（display_id/station/group OptionalVarInt/
  requirements holderset/replace 殿后）与本服最小自定形（replace 先行/名 key）
  差异见 `play_recipe_book.rs` 头部，真机联调以抓包为准；furnace 系 UpdateRecipes
  最小形（无 cookingtime/experience）生产无条目，仅合成覆盖。

### 5.82 recipe_book_add 真机断线回退（空 Add 保底，P93 真格式待做）

> 用户原版 26.3 进服即断线：`debug/disconnect-2026-11-30_22.57.32-client.txt`，
> `DecoderException: Failed to decode packet 'clientbound/minecraft:recipe_book_add'`，
> `Caused by: IllegalArgumentException: No value with id 11`
> （`IdMap.byIdOrThrow`，客户端把本服某字节当注册表 id 读）。
> 根因（P83/P92 残留）：本服 Add 是自定格式（replace 先行 + name/category/display/
> flags 条目），与原版完全错位——客户端按真序读 `count=1`（本服 replace 字节），
> 随即把 `acacia_boat` 的名长 11 当注册表 id 读而崩溃。
> jar 真值（`26.3.jar`，`javap -c` 直读，未混淆，未入库）：
> `ClientboundRecipeBookAddPacket = (entries: List<Entry>, replace: bool)`，
> 线序 **[entries...][replace]**；`Entry = (RecipeDisplayEntry, flags u8)`；
> `RecipeDisplayEntry = (RecipeDisplayId VarInt, display 类型派发,
> group OptionalVarInt, category 注册表id, craftingRequirements optional(list))`；
> display/slot 均为类型注册表派发（各带 craftingStation 等完整字段）。
> `RecipeBookSettings` 经 jar 实证为 4×TypeSettings = 8 bool（crafting/furnace/
> blast/smoker 各开+过滤），与 Pumpkin 全文一致，0x4D 保持不动。

- 协议（`play_recipe_book.rs`）：`RecipeBookAdd` 编解码翻为真序
  [entries][replace]（旧 replace 先行已修正）；模块头记录 jar 真值 + 证伪过程；
  旧自定形 type id 表降为"P93 参考，不再上路"；最小体逐字节向量与 splice 索引、
  `neg`/shaped_bad 向量同步跟随新序；空 Add 体 `[0x00, 0x01]` 单测 pin。
- 服务端（`recipe_book.rs` + `login.rs`）：Join 只发空 Add（replace=true + 0 条目），
  配方书回到 P83 前空白行为，先保证能进服；1185 构建器保留给 P93 直接复用，
  其表映射单测（1185/category 四页/shaped 827/composite 口径）一字不动；
  `RECIPE_BOOK_ENTRY_COUNT` 仍为表规模，Join 日志改为打印实际发送数 0。
- e2e（`tests/recipe_book.rs`）：Add 断言改为 replace=true + 0 条目；
  Add 内容/分类/分布断言删除（以 UpdateRecipes 为准保留），包序 pin 不变。
- 验证：`mc-protocol` 8 + `mc-network` lib 7 + e2e 1 全绿；新二进制重启 live 服，
  `live_play smoke` PASS（Join 通路回归）；`Add` 体 `[0x00, 0x01]` 按真序精确消费。
  **待用户用原版客户端重进服确认**（不再断线为通过标准）。
- 残留（P93）：按 jar 真值重写 Add codecs（display/slot 类型注册表 id + 各完整形 +
  category 注册表 id + Ingredient codec + group/requirements），恢复 1185 下发；
  `place_ghost_recipe` 0x40 仍未做；`docs/packet-map-777.md` §13 已同步更新。

### 5.83 update_recipes 真形 + commands parser 注册表 id（真机连环断线续修，未提交）

> 背景：§5.82 空 Add 修复后用户重进，客户端改报
> `DecoderException: Failed to decode packet 'clientbound/minecraft:update_recipes'`，
> `Caused by: IdentifierException: Non [a-z0-9/._-] character in path of location:
> minecraft:\u0004`（`debug/disconnect-2026-11-30_23.15.08-client.txt`）。
> 本服 0x88 是 1185 条 DynamicRecipe 自定格式，原版 26.3 的真 `update_recipes`
> 根本不是条目表——jar 真值（`26.3.jar`，`javap -c` 直读）：
> `ClientboundUpdateRecipesPacket = (itemSets: Map<ResourceKey<RecipePropertySet>,
> RecipePropertySet>, stonecutterRecipes: SingleInputSet)`，
> 线序 [map][set]，全空即 `[0x00, 0x00]`（map `ByteBufCodecs.map` 空计数 +
> `SingleInputSet.noRecipeCodec` 的 list 空计数，各 1 个 VarInt 0）。
> 旧 1185 格式把 `count=1185` 当 map 条目数喂给客户端，首个 key 的 Identifier
> 解析读到槽位 type 字节 `0x04` 即崩溃。22:57 首报只崩 0x4B 而 0x88 幸免，
> 系旧二进制 Join 尚未含 0x88（以字节对齐反推，真机以抓包为准），不是解码器宽容。

- 协议（`play_update_recipes.rs`）：新增 `empty_update_recipes_body()`（`[0x00, 0x00]`
  单测 pin）；1185 构建器/自洽单测保留给 P93（display/slot 映射是真格式配料载荷基础）。
- 服务端（`recipe_book.rs` + e2e）：Join 0x88 改发空真形；e2e 改断言 2 字节精确相等，
  表映射断言改走构建器（不上路线）；`login.rs` 注释同步。
- commands 顺手校准（同次真机窗口的下一嫌疑，P87 自标离线兜底；jar 同源实证）：
  parser 不是 String 而是 `COMMAND_ARGUMENT_TYPE` 注册表 VarInt id
  （`ArgumentTypeInfos.bootstrap` 注册顺序：bool=0/float=1/double=2/integer=3/long=4/string=5）；
  props 与旧实现一致（bool 无载荷、string `writeEnum` 序号、数字系 flags+BE 界值），
  旧代码把 parser 名直写即错位。`play_commands.rs` 编解码翻为 VarInt id +
  名↔id 全 pin 单测 + reject 向量同步；net 联动/e2e 全绿；`packet-map §17` 翻正。
- 验证：`mc-protocol`（update_recipes 5 + commands 5）+ `mc-network` lib（recipe_book 7 +
  commands 2）+ e2e（recipe_book + commands）全绿；新二进制重启 live 服，
  `live_play smoke` PASS。**待用户用原版客户端重进服确认**（0x88→0x4B→0x4D→0x10→0x77
  逐个过包；若再断线，按新报告包名继续按 jar 真值对齐）。
- 残留（P93）：itemSets/stonecutterRecipes 真内容（切石机 UI 配方展示、配方书解锁态）、
  Add 真格式，均需 display/slot/category/Ingredient 全套注册表实现；`minecraft:*`
  parser 全系仍拒绝；`docs/packet-map-777.md` §13/§17 已同步。

### 5.84 砍树“播两次”真根因：STOP 后树叶扫描卡 620ms + 基底 chunk 缓存（已提交）

> 背景：P88 双特效修掉放置问题后，用户坚持砍伐依旧两次，且贴身复测与距离无关；
> 关键细节：“第一次裂纹走完时方块消失，然后又播一次碎裂动画才掉落”。
> 临时 `TEMP-DIG-TRACE-4`（已删）抓到两次真机挖掘都是教科书单循环
> （`(357,72,390)` START seq=1 → 3.0s → STOP seq=2 → `140->0` + drops=1；
> `(361,72,391)` 放置 seq=3 → START seq=4 → STOP seq=5 同样单循环），零回滚；
> 但 STOP→落包之间各卡 623ms / 622ms——裂纹播完方块还冻着，0.6 秒后才消失+
> 迸发+掉落，体感受正是“播完又播一次”。
> 同值计时实锤：`schedule_leaf_decay_around` 半径 3 的 343 次 `world.get`
> 在 debug 下花 633ms（单次 1.7ms），与线上 622ms 对上；石头/草不扫树叶，
> bot 只挖石头，故此前全部排查都没复现。

- 根因：`WorldGen::generate` 无缓存，每次 `MutableWorld::get` 都整块重算
  （24 section + 高度 + 树）；`has_log_nearby` 等同路径 hot loop 亦受害
  （常年 `tick lag` 的嫌疑之一）。
- 修复（`crates/mc-world/src/mutable.rs`）：基底 chunk 只由 (seed, version)
  决定、实例内不可变，加 64 块 `Mutex<HashMap<ChunkPos, Arc<GeneratedChunk>>>`
  小缓存（上限外整体清空；`try_lock` 失败回落直算，锁序永不反向，不死锁；
  `get`/`base_value`/`generate_chunk` 三处走缓存；`GeneratedChunk` 补 `Debug`
  以满足 `MutableWorld` 的 derive）。343 次同值扫描 633ms → 1.9ms。
- 验证：新单测 `base_chunk_cache_returns_identical_values_and_fills`
  （同值/命中不增长/override 优先）；mc-world 218、mc-network lib 202、
  sound_particles e2e 3/3、play_actions 15/15、destroy_stage、admin_e2e 全绿
  （两次并行抖动单跑/重跑即过：bonemeal、admin_uuid，均与本次无关）；
  干净服 `live_play smoke` + `live_bot dig_hold` PASS；真机贴身复测通过，
  Issue 1 从 `docs/open-issues.md` 删节。提交 `d5d24b3`（代码+文档），
  闭环提交 `7c9761c`。
- 残留：大 override 存档下 `generate_chunk` 仍逐次全量扫 overrides 叠加
  （与缓存无关的另一条慢路径，join/编码侧若变慢再看）；release 下 chunk
  生成快一个量级，本缓存主要保 debug/低端机手感。

### 5.85 P93 配方书真格式落地（Add 全量 1185 真下发，关闭 Issue 2）

> 背景：§5.82 空 Add 保底 + §5.83 空 0x88 回退后，配方书回到空白行为（界面能开、
> 书是空的），`docs/open-issues.md#Issue 2` 待 P93 真格式重写。本任务按用户指令
> “从已知的源码/逆向得来”补上：26.3 反编译真值（mc-packet-reference 26.x verbatim，
> MIT 可引）+ 本地 `26.3.jar` `javap -c` 交叉确认，Pumpkin 只读参照未进仓库。
> 关键真值：`RecipeDisplayEntry = (id VAR_INT, display 注册表派发, group OPTIONAL_VAR_INT,
> category 注册表, requirements optional(list(Ingredient)))`（`RecipeDisplayEntry.java:19-31`）；
> display 注册表序 `shapeless=0/shaped=1/furnace=2/stonecutter=3/smithing=4`
> （`RecipeDisplays.bootstrap`）；slot 注册表序
> `empty=0/any_fuel=1/with_any_potion=2/only_with_component=3/item=4/item_stack=5/tag=6/
> dyed=7/smithing_trim=8/with_remainder=9/composite=10`（`SlotDisplays.bootstrap`）；
> group/requirements/id 分配按 `RecipeManager.unpackRecipeInfo`（组串空→absent 否则表序首现序号；
> special→None 否则 placement 非空料；id 按表序 `0..1185`）；`Tag` 只编直接列表形
> （`N+1 + holders`，具名形需标签名表，本服只有成员表，见模块头偏差）。

- 协议（`play_recipe_book.rs` 重写，1158 行）：`SlotDisplay` 11 型全量 +
  `Ingredient` 裸 HolderSet + `OPTIONAL_VAR_INT`（0=absent）+
  `RecipeDisplay` 5 型（含 station/duration/experience/stonecutter/smithing 对称）+
  `RecipeBookEntry` 真形（id/display/group/category/requirements/flags）+
  `RecipeBookAdd` 真序 [entries][replace] + `RecipeBookRemove` 真形（display-id 数组，
  旧名数组已修正，服务端不下发）。旧 `Item`/`Composite` 配料口径已删（真值恒 Tag）。
- 服务端（`recipe_book.rs` 重写，502 行）：1185 构建器按真口径重建（Tag 配料/工作台站/
  group 表/requirements 行序/id 表序/flags 0），Join 改发真格式全量 Add
  （`replace=true`，体约数百 KB、单包 <2MB 上限，自编码解回 pin）；
  `UpdateRecipes` 仍空真形 `[0x00,0x00]`（真内容是切石机/属性同步口径，与书渲染无关，后续接）。
- 单测/e2e：协议 8（包号/注册表序/真条目逐字节/全形状 roundtrip/reject/Remove 真形）+
  net 联动 8（1185 exact/category 四页 493/120/108/464/shaped 827/Tag 恒定/group 表序/
  全量自解回体量 pin）+ e2e 1（Join 收 0x88 空形 + 0x4B 全量 1185 id 表序/四页分布 +
  0x4D 开盖）。`cargo test --workspace --exclude mc-server` **709 passed / 0 failed**
  （P91 基线 698 + 本轮 11），`cargo test -p mc-server` 101 全绿；
  6 个 `gen --check` 全一致，`check_recipes.py` 1185/0/0/0，
  `check_budget.sh` 无新增 WARN（仍基线 3 处）。
- 文档：`docs/packet-map-777.md §13` 翻为 P93 真值；`docs/open-issues.md Issue 2` 删节
  （剩余真机目视回归见 real-machine-checklist）；`tasks/p93` 待 done。
- 残留：`UpdateRecipes` 真内容（itemSets 9 键 + stonecutter 真集）、`place_ghost_recipe`
  0x40、具名 Tag（需标签名表）、`ItemStack` 非空补丁均不做；真机四页非空 + 绿书默认展开
  + 进服不断线待用户补跑（通过即关闭）。

## 5.86 第一波缺口任务 P94–P103 合入（2026-12-10，10 个任务全绿）

> 派发模型：每任务独立 worktree + 分支（`tasks/p94–p103`），agent 禁改 tasks/HANDOFF/MEMORY/packet-map；
> 主线逐个 `git merge --no-ff` 并解决 shared 文件冲突（`login_route/mod.rs`、`config.rs`、
> `packets/mod.rs`、`handshake_route.rs`、`drop_state/*`、`mc-server/main.rs`、`mc-world/lib.rs/store.rs`）。
> 合并后 `cargo test --workspace --exclude mc-server` 与 `cargo test -p mc-server` **全绿**
> （P100 与 P98 的 Slot 新字段兼容在合入时补齐：place_recipe、recipe_book e2e、chest e2e）。

| 任务 | 提交 | 能力 / 口径 | 关键残留 |
|---|---|---|---|
| P94 药水效果 | `7659ec3` | `UpdateMobEffect 0x87` / `RemoveMobEffect 0x4F` 三方真值；46 种 holder→效果/时长映射；regen/poison 周期、坠落减伤、瞬时回血；唯一 ticker；`GET /api/effects` + `POST /api/effect(-clear)` | 效果不落盘（内存）；喷溅/滞留/蓄饮/玻璃瓶返还未做；admin-ui 卡片未重建 |
| P95 命令执行 | `6a0ef18` | C2S `chat_command 0x07` 执行 help/gamemode/time/weather/say/gamerule 子集 + `command_suggestion/s 0x0F` 字面量补全；SystemChat 反馈；logic 侧复用 hub/world_time 权威 | give/op 不在声明树；gamerule 不落盘且无玩法效果；非字面量补全空 |
| P96 箱子容器 | `6d2ae8d9` | 普通/陷阱/铜箱家族右键开窗口 6（menu `generic_9x3=2`，27 槽），按坐标全服共享（营火口径），redb `chest|x,y,z` 直写；关窗/断线清 watching；破坏 spill 全部内容 | 双格箱不合并 54；末影箱不做；`block_entity_data 0x06` 无双源未发；观看者不实时同步 |
| P97 玩家聊天 | `5faec62` | C2S `chat 0x09` 严格解析→校验/per-conn 1000ms 节流→SystemChat `<名字> 文本` 全服广播（离线路径 B）；200 条环形聊天日志 + `GET /api/chatlog` | 真 PlayerChat 签名链/INITIALIZE_CHAT/密钥交换仍缺（p32 保持 blocked）；DisguisedChat RAW chat_type 未验 |
| P98 配方书残留 | `b7017d7` | `UpdateRecipes 0x88` 真内容（9 itemSets + 351 stonecutter）；C2S `place_recipe 0x27`/S2C `place_ghost_recipe 0x40` 整单语义；28 组具名 Tag；1185 分布 exact pin 不变 | 炉子/切石/锻造菜单无 display id；多标签重叠极端分配差异；真机目视待补 |
| P99 Tab 残留 | `e62158c` | PlayerInfoUpdate 掩码 `0x1D`→`0xFD`；真 LATENCY（KeepAlive 回显 EMA，首包 0）、DISPLAY_NAME、PRIORITY、HAT（Join 快照）；join extras 0xE0 包 | HAT 穿脱不更新；皮肤/INITIALIZE_CHAT 不做；全仓 fmt 未统一 |
| P100 组件地基 | `91afb61` | 122 组件注册表双源；结构化 41 单值 + enchantments/damage 等、可信 NBT 验边界、delimited 未知透传；legacy .dat v6 / redb v5，potion 金标准逐字节不变 | 容器会话内部栈仍 `(id,count[,potion])`；damage/enchantments 仅 codec+存储，无玩法（交 P105/P106） |
| P101 红石 MVP | `d52921d` | 线 power blockstate 可视衰减（15…1,0）、红石块/火把/拉杆源、灯/门/活塞响应、固体一跳弱供电；派生 overlay 不落盘、编辑时增量重算、重启等价；`GET /api/redstone` | 中继器/比较器/观察者/按钮脉冲/火把 burnout/bfs>4096 残留 |
| P102 生物地基 | `6442ec1` | 被动生物池 + 确定性游走/锚点、AddEntity/Data/Remove/PositionSync、Attack 击杀掉落+XP、redb `entities` 表、`GET/POST /api/mobs`；entity id 共用分配器 | HurtAnimation/DamageEvent/击退归 P109；喂食/繁殖/交易入口归 P108；骑乘归 P107 |
| P103 成就同步 | `3e6e8d8` | `UpdateAdvancements 0x85` Join 全量 1866 条（Pumpkin 提取 + `gen_advancements.py --check`）+ 背包/放置/死亡三类增量；redb 独立 `advancements` 表 | recipe_crafted/unlocked 未挂；死亡无凶手归因；公告/奖励未发；面板未接 |

**第二波（2026-12-10 派发，todo→doing）**：p104 创造槽、p105 工具耐久、p106 附魔台
（依赖 p100 已合）；p107 载具、p108 村民交易、p109 敌对战斗（依赖 p102 已合）；
p110 包级残留收尾。完成后同样逐个合并并跑全量回归。

## 5.87 第二波缺口任务 P104–P110 合入（2026-12-10，7 个任务全绿）

> 同样每任务独立 worktree + 分支，主线逐个 `git merge --no-ff` 解决 additive 冲突
> （`config.rs`/`login.rs` 的函数块截断、`login_route/mod.rs` 多分支合并、
> `mc-world/lib.rs` 导出去重、`mob.rs` 规格表与测试重建）。合入后
> `cargo test --workspace --exclude mc-server` **922 passed** + `cargo test -p mc-server` **140 passed**，
> 全绿；`check_budget.sh` 仍为基线 3 个 WARN，无新增。

| 任务 | 提交 | 能力 / 口径 | 关键残留 |
|---|---|---|---|
| P104 创造槽 | `0ad323a` | C2S `0x39` = BE Short + delimited Slot（三方真值）；9 格 per-conn 状态、写后 0x14 单槽回同步、`/api/give?target=creative` | 纯内存断线清；S2C 过滤未知组件；仅 9 格快捷栏 |
| P105 工具耐久 | `406cac0` | `max_damage` 从 26.3 `items.json` 生成（84 项），damage 组件扣减/单槽同步/耗尽清槽；START→STOP 时长速度门；`/api/tools` 增耐久 + `/api/repair` | 固定每挖扣 1、无破损音效；速度门槛为项目常量非 vanilla 精确 |
| P106 附魔台 | `c7eb4929` | 菜单 13 + 附魔注册表 `registry_21.bin` 43 条（fortune13/protection28/silk34/unbreaking40）；2 槽 GUI、青金石+经验消耗、真附魔组件写入；真组件优先于旧连接级开关；`/api/enchant` | 无书架 power/3 槽候选；protection/unbreaking 仅展示；会话不落盘 |
| P107 载具 | `3c5a4e1` | 船/矿车复用 mob 池（category=Vehicle），`SetPassengers 0x6D` + S2C `MoveVehicle 0x3A` + C2S `0x22/0x23` 双源；骑乘/下船/断线清/redb `entities`；`/api/vehicles` + `/api/vehicle-spawn` | 单乘客、无物理/浮力/轨道；S2C MoveVehicle 无 entity id，视者视觉缺口 |
| P108 村民交易 | `de1503e` | `merchant_offers 0x35` / `select_trade 0x34` 三源；窗口 9/menu merchant=19；5 条简化报价 + 次数/库存 + SystemChat 失败反馈；`/api/trades` + `/api/trade-open` | 无 AI/职业/声望/补货/村民库存落盘；完整 NBT 组件载荷未验 |
| P109 敌对战斗 | `b7b50f8` | `HurtAnimation 0x2B` / `DamageEvent 0x19` 双源；僵尸/骷髅/蜘蛛仇恨 AI（<16 格、1s 冷却）、玩家受伤 `SetHealth`、手持档位伤害、击退；`/api/mob-spawn?category=hostile` | 无视线遮挡/护甲抗性；AI 受 16 格锚点钳制；面板源码未重建 |
| P110 包级残留 | `f5273af` | `ResetScore 0x50` + `Explode 0x24` 真包 + 天气渐变服务端展示（0x27 包序不变）；`/api/scoreboard/scores/reset` + `/api/effects/explode` | 复杂粒子 item/vibration/trail 双源 ID 冲突未做；Explode 无破坏列表；面板源码未重建 |

**任务库最终状态**：80 done / 0 todo / 0 doing / **1 blocked**（`p32-broadcast-chat`，
PlayerChat 签名链 + INITIALIZE_CHAT 密钥交换仍缺，P78 SystemChat 路径已解）。
`docs/packet-map-777.md` §20/§21 记录全部新包真值；`HANDOFF.md` §5.86/§5.87 记录实现与残留。


## 5.88 第三波残留任务 P111–P115 合入（2026-12-11，5 个任务全绿）

> 派发同前：独立 worktree/分支，主线逐个 `git merge --no-ff`；仅 P114 在
> `drop_state/state.rs` 有一处 additive 冲突（P112 `redstone_enabled` 与 P114
> `mob_effect_mem` 两字段并存），其余自动合并。全量
> `cargo test --workspace --exclude mc-server --no-fail-fast` **972 passed**（61 suite）
> + `cargo test -p mc-server` **140 passed**；`check_budget.sh` 软 WARN 新增
> `redstone.rs` 一条（3393 行，恒 pass），无失败。任务库：85 done / 1 blocked。

| 任务 | 提交 | 能力 / 口径 | 关键残留 |
|---|---|---|---|
| P111 后台面板 | `aad6c39` | 补载具/交易/红石/效果/聊天日志/Tab/队伍/记分板/音效粒子卡片；P105 修理卡从旧内嵌包移植回源码；内嵌 `admin_page.html` 重建（端点 24→49，丢失 0），离线检查过 | `/api/advancements` 后端不存在（仅记录）；面板生成不了村民（mob-spawn 缺 `category=villager`）；浏览器目视待验 |
| P112 红石组件 | `6154f54` | 中继器（延迟 1–4/锁定）、比较器（比较/减法/容器满载信号≤1 tick）、观察者 2 tick 脉冲、按钮 20/30 tick、火把 burnout（60 tick 内 >8 次翻转熄 160 tick）；状态全查 `blocks.json`+`properties.json` 顺序；唯一 ticker 推进、时序不落盘 | 观察者只认原始态变化、派生态不触发；比较器容器按 64 堆叠低读、双箱半分开读；熔炉/漏斗等读 0；重启时序从零重注册 |
| P113 附魔补全 | `6ccec6c` | 书架 power（2 格圈 2 层、上限 15、间隙须空，皆具名常量）；3 槽候选（本服简化公式，power 驱动）；protection 减伤（EPF≤20，上限 -80%）接敌对/坠落；unbreaking 种子判定接 P105 耐久；会话落 `block_entities` 的 `enchant|` 键 | 书架几何/间隙/异种书架是否计 power 未真机校准；非 vanilla 候选公式与 lapis 口径（=等级）；GUI 缺 ContainerData 灰显与 0x11 选行真机确认；盔甲无耐久消耗路径故其 unbreaking 仅展示 |
| P114 药水补全 | `b6edfcb` | 效果落新表 `mob_effects`（旧档兼容、不升 SCHEMA_VERSION）登录按 tick 差恢复；喝药返玻璃瓶（满包脚下掉落实体）；喷溅药水 4 格线性衰减施加（复用 P88 粒子/音效） | 蓄饮未做（缺 `RELEASE_USE_ITEM` 双源真值，状态机是收包即结算单路）；滞留效果云无实体模型；生物池不吃喷溅效果；旁观者效果轨道 Join 只补本人 |
| P115 箱子残留 | `376bded` | 普通箱双格合并 54 槽（menu `generic_9x6=5`，存储仍单箱 27 槽兼容）；观看者差分单槽同步；破坏一半 spill+关窗清除观看关系；`block_entity_data 0x06` 双源同得箱子 type=1（Pumpkin 提取表 + vanilla 注册序）、空 NBT 载荷、开窗前每半身一包 | 末影箱仍不做；陷阱箱/铜箱不合并（有意偏离 vanilla）；被关窗者 Client 收到 close 包无专门 socket 断言；拖拽分堆等 P96 旧残留不动 |

**p32 仍是唯一 blocked**；本波之后的主要欠账转为：真机目视回归（清单 111 项仍未勾选，
含书架几何/附魔选行/0x06/双格箱/红石时序/喷溅药水的客户端表现）、`/api/advancements`
端点与 `category=villager`、蓄饮双源确认。详见 §5.86/§5.87 与下表口径。

## 5.89 第四波残留任务 P116–P119 合入 + 存储清理（2026-12-11，4 个任务全绿）

> 先行清理：删除构建缓存 `target/`（23G）与 `scripts/__pycache__`、空 worktree 父目录，
> 磁盘空闲 140G→163G；无 world/logs 数据目录，存档未动。本波 4 任务独立 worktree
> 派发、逐个 `merge --no-ff` 且**零冲突自动合并**。全量
> `cargo test --workspace --exclude mc-server --no-fail-fast` **999 passed** +
> `cargo test -p mc-server` **150 passed**。任务库：89 done / 1 blocked（仍仅 p32）。

| 任务 | 提交 | 能力 / 口径 | 关键残留 |
|---|---|---|---|
| P116 后台端点 | `a70949a` | `GET /api/advancements`（读 P103 落盘真相源，1866 定义/在线离线双键合并/未知 400）+ mob-spawn `category=villager`（可列入 mobs、可开交易）；成就卡 + 内嵌包重建（48→49 零丢失） | 面板浏览器目视待验；单键历史行极端情形可能 not found（现行双写不触发）；admin.rs 2051 行软线（新逻辑已拆文件） |
| P117 蓄饮 | `6114eec` | `RELEASE_USE_ITEM` 线上序号 **6** multi-source 确认（Pumpkin 版本映射 + vanilla 反编译枚举序 + mineflayer javap 对照，wiki 旧表 5 已判定过期不采信）；32 tick 双源（wiki Consumption + vanilla DEFAULT_CONSUME_SECONDS=1.6）；pending per-conn 表 + 唯一 ticker 到期结算，松开/切槽/断线/重生/冲突/关开关取消不消耗；`drink_hold` 库默认关、生产开 | 真机手感/32 tick 相位 ±1 待验；UseItemOn 等路径无取消钩靠到期复核；滞留效果云仍无实体模型 |
| P118 附魔 ContainerData | `c7d829b` | 菜单 13 共 **10 属性**（3 行 costs / 种子 / 3 行 clue holder id / 3 行 level clue）wiki + jar 反编译双源；开窗全量 10 包、点击/选行差分；与预览兜底并存（服务端权威） | 客户端灰显阈值待真机（本服 lapis=等级口径与 vanilla i+1 不一致）；hover 的 legacy 数值 id 与 777 holder id 分歧待真机看名；被动外部变化等下次交互才同步 |
| P119 复杂粒子 | `2022686` | 15 型选项粒子全实现（item/vibration/trail 等）：Pumpkin id + wiki/vanilla codec 双源（26.3 新增 3 种 leaves 使 wiki 计数自 id42 后差 3，以 Pumpkin 为准）；item 按客户端 `ItemStackTemplate` 序、非空 patch 拒绝；`/api/effects/particles` 新增可选参数向后兼容；Explode 空粒子池保持（已核元素布局，待调用方） | item 非空 patch 不支持；面板未加复杂参数控件（API 可用）；真机渲染待验 |

**仍欠账**：真机目视回归（清单 111 项未勾，含本波：蓄饮手感、附魔灰显/hover 名、
复杂粒子渲染、村民生成与交易开窗、成就卡）、p32 签名链、滞留药水效果云、
敌对生物扩种（苦力怕等）/交易补货/载具物理/A6 自动昼夜与天气渐变（前几波残留，未派）。

## 5.90 第五波残留任务 P120–P123 合入（2026-12-12，4 个任务全绿）

> 独立 worktree 派发、逐个 `merge --no-ff`；只有 P123 在 `drop_state/tick.rs`
> 一处 additive 冲突（P121 补货块与 P123 云推进块并存），手工合并保留两块。
> P120 的苦力怕下拉只改了内嵌包，主线已移植回 `Dashboard.js` 源码并重建
> `admin_page.html`（`affccc1`）。全量
> `cargo test --workspace --exclude mc-server --no-fail-fast` **1035 passed** +
> `cargo test -p mc-server` **152 passed**；任务库 **93 done / 1 blocked**。
> `check_budget.sh` 软 WARN 新增 `mob.rs`（2055 行，P120 已报告），恒 pass。

| 任务 | 提交 | 能力 / 口径 | 关键残留 |
|---|---|---|---|
| P120 苦力怕+LOS | `a42dfc7` | creeper（type 32 查表/HP20/XP5/火药×2）追击<16、3 格点火 30 tick（flags bit0 闪烁代偿，真 swell index 未双源不用）、泄压取消；引爆 Explode 0x24（半径 3）+伤害半径 6 线性衰减（上限 24）+弹坑半径 3 走 journal 落盘（有重开测试）；LOS 全 hostile（opacity15 阻挡、新 `BLOCK_OPACITY` 生成表 + DDA） | 无真 swell/膨胀动画；爆炸伤害类型仍复用 mob_attack；弹坑不分抗爆性、无 TNT 连锁；蹲伏眼高未建模、端点体素豁免；骷髅射箭无投射物系统 |
| P121 交易补全 | `d3c34aa` | 库存独立表 `trade_states` 落盘（单键即时写、旧库默认满）重启恢复；补货（工作时段 [2000,9000)、每日 2 次、12000 tick 重置——wiki 双源；第二冷却 2400 tick/工作站 1.73 格为单源具名常量待校准）；demand 价格动态 `clamp(...,1,64)`，声望项恒 0 | 无村民 AI/职业/声望；补货不查工作站抵达；`special_price` 恒 0；组件报价维持 plain 简化形状 |
| P122 时间天气 | `91dd0ad` | 查清 tick 本已推进但从不主动同步：补 seed 派生自动昼夜（起始 tick/天气段序列 splitmix 确定性）+ Join 补 `set_time` + 到点同步；天气 10 步×100 tick 渐变（切换只发 Begin/End、步进发 level、终态不重发）；手动天气让位 12000 tick 冻结序列；meta 六键组落盘相位连续；库默认关、生产开 | 权重/时长为具名常量待真机校准（晴上限相对原版截短）；`doDaylightCycle` gamerule 未接；无运行期开关端点；渐变等级不跨重启续算 |
| P123 滞留药水 | `4a9b498` | area_effect_cloud type=3 通用实体通道；metadata 8 半径 Float/9 等待 Bool 四源一致（10 粒子省略用客户端默认，不猜药水色）；600 tick、半径 3 每 tick -0.005/施效 -0.5、20 tick 再效、瞬时 ×0.5、全效时长无衰减，仅玩家、纯内存 | 云为客户端默认色（无双源色表）；生物池不受云效；垂直判定简化 |dy|≤1；开关中途关闭存量云冻结（实际不可达）；真机视觉待验 |

**仍欠账**：真机目视回归（清单 111 项未勾，本波：苦力怕引线/爆炸、LOS 脱战、补货价格、
昼夜/天气渐变、滞留云）；p32 签名链；P121 的职业/声望、P120 的骷髅射箭与真 swell、
P122 的 `doDaylightCycle`、载具物理（P107 残留）。

## 5.91 第六波残留任务 P124–P127 合入（2026-12-12，4 个任务全绿）

> 独立 worktree 派发、逐个 `merge --no-ff`；冲突共 3 处全 additive 并手工解决：
> P124 在 `mc-world/lib.rs` 导出与 `hostile.rs` 测试追加区与 P125 叠加（保留双方导出与
> 全部测试）、P127 在 `drop_state.rs`/`state.rs`/`store.rs` 三处导入表与 P126 的
> Ender 项叠加（取并集）。全量
> `cargo test --workspace --exclude mc-server --no-fail-fast` **1090 passed** +
> `cargo test -p mc-server` **155 passed**，7 个 `gen_* --check` 全一致；
> 任务库 **97 done / 1 blocked**。`check_budget.sh` 软 WARN 新增 `session_persist.rs`（2105 行）。

| 任务 | 提交 | 能力 / 口径 | 关键残留 |
|---|---|---|---|
| P124 gamerule | `611f731` | 四条规则 meta 四键组落盘（旧库缺省原版值、不升 schema），统一入口先落盘后改内存；`/gamerule` 命令（声明收窄至 4 条，其余 8 条回 Unknown）与 `POST /api/gamerule` 共用写入，`/api/world` 暴露值。`doDaylightCycle` 冻相位停周期同步、`doWeatherCycle` 冻天气段（手动=永久手动）、`mobGriefing` 关只伤实体不毁方块、`keepInventory` 保留全背包 | 未发 `game_rule_values` 包（客户端规则显示不更新，待双源）；其余 8 条旧声明规则未生效；经验死亡口径未改 |
| P125 投射物 | `8312310` | 箭池新模块（type=6 查表 pin；初速 30 格/s、重力 20、阻尼 0.99、TTL 120 tick 全为简化具名常量）；方块 opacity15 命中回收（不钉住）、实体线段半径 0.9 命中，owner 5 tick 豁免；damage arrow=0（registry_19 解析，与 28/34 针对照），protection 减伤适用；骷髅 LOS 内 2–16 格、40 tick 冷却、重力补偿+splitmix 确定性散布开火 | 玩家持弓射箭未接（接线点已留头注）、箭不可拾取；无拉弓姿态（无现成已验通道）；物理常量待真机校准；无移动预判 |
| P126 末影箱 | `a3e0be5` | 菜单 generic_9x3=2 双源（jar 链 + Pumpkin 枚举 + wiki 互证），标题 "Ender Chest"，BE type=3；按玩家存 `ender|<identity>` 双键镜像于同表；相邻不合并、破坏不 spill 不删异空间、本体掉落按现行表；观看者与坐标箱分表隔离互不同步（双向反例测试） | 非精准采集“掉 8 黑曜石”偏差不做；潜行禁开/上方压实/猫同普通箱残留；组分不同步；同玩家第二连接无实时同步 |
| P127 铁砧 | `fda22f7` | 菜单 anvil=**8** 双源并钉 Pumpkin 26.3 版（master 插入 Jukebox 会变 9，明确不用 master 口径），窗口取首空位 10；同种合并耐久=sum+12%max（金例：钻石剑 500+500→0、铁镐 200+200→120），附魔冲突拒绝合并（偏离 vanilla 合并升级，有意登记）；XP 合并 2 级/材料 1 级每单位（简化价，去 prior-work 税）；材料表 75 件由 repairable 组件+tag 递归双源、生成器可校验；取走才扣料、关窗退料不吞物、会话落盘 | 改名/附魔书应用二期；不发 ContainerData 价格灰显（显示层可能与服务端不一致）；铁砧本体 12% 磨损未做；本窗拖拽/THROW 不出料 |

**仍欠账**：真机目视回归（清单仍 111 项未勾，本波重点：四条 gamerule 的实际效果、
骷髅箭命中手感、末影箱开关窗、铁砧 GUI 价显）；p32 签名链；村民职业/声望/工作站、
载具物理、玩家持弓、生物池效果状态（喷溅/云对生物生效）、真 swell 元数据。

## 5.92 第七波残留任务 P128–P132 合入（2026-12-12，5 个任务全绿）

> 独立 worktree 派发、逐个 `merge --no-ff`；冲突三处 additive 手工解决：
> P129 在 `mob_sync.rs` known 补发点与 P132 的 swell 补发并存；P131 在
> `tick.rs` 非敌对分支、`hostile.rs` 敌对分支与 P129 的到期转发叠加（两条
> ticker 路径都取完整 outcome 同时转发到期效果与浮力移动），`mob.rs` 头注并存。
> 全量 `cargo test --workspace --exclude mc-server --no-fail-fast` **1137 passed** +
> `cargo test -p mc-server` **159 passed**；任务库 **102 done / 1 blocked**。

| 任务 | 提交 | 能力 / 口径 | 关键残留 |
|---|---|---|---|
| P128 玩家持弓 | `04a6323` | 右键拉弓分表蓄力（与喝药分开）、松开以全局 tick 差计拉力，pull=(t²+2t)/3、20 tick 满弓简化曲线（L1，不建模 0.9s/1.0s 暴击区间），最低拉力 0.1 不射；速度/伤害按拉力缩放复用 P125 箭池（每箭独立伤害），生存扣一支箭、创造不扣；切槽/容器/断线取消。与 drink_hold 开关独立 | 十字弓/附魔弓/药水箭/弓耐久未做；UseItemOn 瞄方块拉弓路径未接；无拉弓姿态动画；真机手感待验 |
| P129 生物效果 | `a313e18` | 池内实体加 `effects` 状态（内存不落盘，MobRecord v1 不变）：喷溅（4 格衰减同玩家式）、滞留云（全效/瞬时×0.5/20 tick 再效）、后台 `entity_id` 分支（与玩家定位互斥 400）三来源全通；regen 回满钳上限、poison 钳不低于 1 HP 在 mob tick 推进；到期/施加向 known 视者发 0x87/0x4F，新视者补发全量；移速因子（Speed+20%/级、Slowness−15%/级）与近战力量因子（Strength+3/Weakness−4 每级）纯函数接入 | 效果不落盘重启清空（设计）；`GET /api/effects` 仍只列玩家；瞬时致死无来源侧 DamageEvent 反馈；因子为简化量级非完整属性系统 |
| P130 村民声望 | `fa6a0c3` | 独立表 `trade_reputations` 键 `rep|<entity>|<identity>` 定长 5B（旧 trade_states v1 不动可共存读）；交易 +2、近战亲手击杀 −20（归因仅玩家近战一条，箭/爆炸不伪造，杀后删行故 −20 无持续价格效果、只到调整层可测）；`special = clamp(−floor(rep/5), −10, +10)` 只作用买 1，预览与结算同源；`/api/trades` 全局视图不冒充逐人价 | 职业/等级、hero 过期、gossip 衰减与多村民传播未做；|rep|≥50 special 饱和；箭杀村民不归因 |
| P131 船浮力 | `890a8e6` | 五列窗口采样最高水面（level 满格 y+1、1–7 按 (8−l)/8、falling 钳 1/8，自定简化折算），吃水 −0.35（自定简化、量级互证船高）、每 tick 钳 0.05 趋近，离水落既有支撑面，空船亦浮；两条 ticker 路径经 `broadcast_boat_moves` 扇出 MoveVehicle | 矿车轨道门禁 defer（shape↔state 无既验解码+缺速度/连通建模，有位置不变 pin）；吃水/折算未双源校准；骑乘者位置仍客户端驱动（橡皮筋感待真机）；旁观者 MoveVehicle 无 entity id 锚点（P107 既有） |
| P132 真 swell | `c390c78` | 四源一致（Pumpkin/wiki/Azalea mc26.3/jar 常量）：16 swell_dir（VarInt，只取 −1/1 方向，客户端本地累加膨胀至 30）/ 17 powered（Boolean，确认但不发）/ 18 ignited（Boolean，手动火石才为真，本服恒 false）；mob_sync 三处差分发包（生成/补齐/方向翻转），包量从约 10/引信降到至多 2；纠正任务书“swell 为 0..1 进度”的预置理解 | 火石点火、雷击充电 powered、跌落增膨胀未做；MobEntityData 仍发 index16 baby Boolean 靠后发纠正（既有共存清理待单开） |

**仍欠账**：真机目视回归（清单 111 项未勾，本波重点：满/半弓手感、生物受效与补发、
声望折价、船浮吃水线、苦力怕膨胀动画）；p32 签名链；矿车轨道、玩家十字弓、
村民职业/工作站、生物效果落盘与列表端点。

## 8. Git 状态 / 提交注意

- **P75 起均已 push**：P94–P132 缺口任务全部合入 main；最新同步状态以 `git status` 为准（ahead 0 = 已同步）；
  下轮 push 前先确认 live 服无新 world 脏数据。不提交：
  `world/`、`server_smoke*.log`、`mc-test-client-2/`、散文件、`__pycache__/`、`logs/`、`target/`。
- 当前分支 `main`（P94–P132 共 39 任务全合；1137+159 测试全绿）；P19–P132 均已合入，历史提交见
  `git log` / `tasks/events.jsonl`；任务真相源是 `tasks/*.json` + `events.jsonl`（见 `tasks/README.md`）。
  近期关键提交：P84 `7ea6259`、P85 `f9b8b51`、P86 `2ebfa2c`、P87 `46c01f9`、P88 `6d71dd0`、P89 `dd457f8`、
  P90 `e496ab7`、P91 `a372e78`、P92 `be68ab1`、P93 `2ef5a9a`；更早 P70 `3c26889`、P75 `92b9e26`。
- 2026-12-10 新派发：p94–p103 第一波 10 个任务（药水效果/命令执行/箱子/聊天/配方书残留/Tab 残留/组件 codec/红石/生物地基/成就），
  每任务独立 worktree+分支；p104–p110 排队待地基（p100/p102）合入后再派。合并 shared 文件冲突由主会话统一解决。
- 历史：P18 代码 `cf821df`（协议）/`9109cd9`（掉落表+实体+背包）/`34af0cd`（net 接线+e2e）、文档 `f693d73`（基线 `7a0dca7`）；P17 代码 `c5c57af`/`db8f666`/`1fc0a45`/`4de7bbe`、文档 `3744455`/`7a0dca7`（基线 `97c241b`）；P16.1 代码 `561cc7e`、文档 `fc91291`；P16 代码 `2d8c89d`、文档 `4b4cb08`/`b83a096`（基线 `ceec052`）；P15 代码 `7f44b20`、文档 `0df9b40`（基线 `12bdaa4`）；P14 `1e47e69`/`12bdaa4`（基线 `c3bd992`）；P13 `02d31ee`/`0aaf8ed`。
- P18 注意：`DropState` 进 `NetConfig`/`PlayOptions`（`handshake_route` 透传）；`decide_*` 仍在 net 线程（ECS 无写通道，实体/背包同步同理，见 §5.1）；50ms tick 是读超时驱动，不改变 10s 半开语义；背包键 P51 起是**稳定 UUID 主键 + username 兼容镜像**（旧档 `.bak` 迁移，见 §5.35；§5.10 的原描述已过时）；临时 Java 实测工具/冒烟 ps1/测试世界只放 Temp、不提交；冒烟服 `C:\Users\qwe\AppData\Local\Temp\p18smoke` 不在仓库。
- P17 注意：`autosave_system` 必须排在 `player_removal_system` 之前（断线登记靠 `PendingPlayerRemoval` 非空触发，唯一删除点会 drain 它）；`decide_*` 在 net 线程做判定是刻意设计（ECS 无写通道），见 §5.1；脚本客户端 `live_edit.py` 只放 Temp、不提交。
- P16.1 注意：ECS `PlayScaffold` 已不再生成/编码区块；`ready to join` 每次登录 1 条，`chunk data (...)` 脚手架日志和 `tick lag` 已消失。未来 socket→ECS 时用 per-player 写通道 + `ChunkView`，不要恢复全量生成脚手架。
- P16 注意：`crates/mc-world/src/worldgen.rs` 已拆成 `worldgen/{mod,noise,encode,tests}.rs`；新增 `rayon` 到 `mc-network`（workspace 依赖，`Cargo.lock` 无版本变化）；临时 seed 搜索程序/截图均在 `logs/`/Temp，未提交。
- 不要提交：`scripts/check_budget.sh` 的纯行尾/文件 mode 变化、`Cargo.lock`（如无依赖变更）、`logs/`、`target/`、临时日志。
- `HANDOFF.md`、`MEMORY.md` 按仓库习惯更新。
- 旧的 `.gitignore` / `desk_log/conn.log` 删除是历史工作区噪声，已从 HEAD 恢复，不要误提交。

