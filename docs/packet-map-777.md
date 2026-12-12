# Packet ID 对照表（26.3 / 协议 777）

> 只核对 ID，不改代码。P4a 第一步：先把包号对齐 777，再谈玩法。
> 版本锁定见 `VERSION.md`：MC 26.3 / PROTOCOL 777 / DATA 5023。
> 本表“现用常量”取自 `crates/mc-protocol/src/packets/*.rs`（分支 `feat/p4a-packet-verify` 现状）。

来源（取数时间 2026-11-23）：

- 主来源：[minecraft.wiki — Java Edition protocol/Packets](https://minecraft.wiki/w/Java_Edition_protocol/Packets)（页首声明 `currently 777 in Minecraft 26.3`，且 `Note: The packet IDs listed here are valid only for the protocol version documented on this page, currently 777`）
- 版本号：[minecraft.wiki — Protocol version numbers](https://minecraft.wiki/w/Minecraft_Wiki:Projects/wiki.vg_merge/Protocol_version_numbers)（777 = 26.3）
- 漂移参考（minecraft-data 尚未收录 26.2/26.3，master 只有到 26.1=775）：[`data/pc/26.1/protocol.json`](https://raw.githubusercontent.com/PrismarineJS/minecraft-data/master/data/pc/26.1/protocol.json) / [`data/pc/26.1/version.json`](https://raw.githubusercontent.com/PrismarineJS/minecraft-data/master/data/pc/26.1/version.json)（`{"version":775,"minecraftVersion":"26.1"}`，对照可见 Play 包整体 +1 漂移）
- 旧 wiki.vg 已下线（见 [sunset 说明](https://tkte.ch/articles/2024/11/11/sunsetting) / [ProtocolLib #3321](https://github.com/dmulloy2/ProtocolLib/issues/3321)），以 minecraft.wiki 为准。

图例：✅ 对（可直接用） / <span style="color:red">❌ 错（必须改，正确值见同行）</span> / ⬜ 未实现（代码无此常量，需新增）

## 1. Handshake / Status（全对）

| 现用常量（文件） | 现用值 | 真实 ID（777） | 对/错 | 来源链接 |
|---|---|---|---|---|
| `HANDSHAKE_PACKET_ID`（`packets/handshake.rs:6`）| `0x00` SB `intention` | `0x00` SB `intention` | ✅ 对 | [Handshake](https://minecraft.wiki/w/Java_Edition_protocol/Packets#Handshake) |
| `STATUS_REQUEST_PACKET_ID`（`packets/status.rs:6`）| `0x00` SB `status_request` | `0x00` SB `status_request` | ✅ 对 | [List of packets — Status](https://minecraft.wiki/w/Java_Edition_protocol/Packets#List_of_packets) |
| `STATUS_RESPONSE_PACKET_ID`（`packets/status.rs:8`）| `0x00` CB `status_response` | `0x00` CB `status_response` | ✅ 对 | 同上 |
| `PING_PACKET_ID`（`packets/status.rs:10`）| `0x01` SB `ping_request` | `0x01` SB `ping_request` | ✅ 对 | 同上 |
| `PONG_PACKET_ID`（`packets/status.rs:12`）| `0x01` CB `pong_response` | `0x01` CB `pong_response` | ✅ 对 | 同上 |

## 2. Login（全对）

| 现用常量（文件） | 现用值 | 真实 ID（777） | 对/错 | 来源链接 |
|---|---|---|---|---|
| `LOGIN_START_PACKET_ID`（`packets/login.rs:7`）| `0x00` SB `hello` | `0x00` SB `hello` (Login Start) | ✅ 对 | [List of packets — Login](https://minecraft.wiki/w/Java_Edition_protocol/Packets#List_of_packets) |
| `ENCRYPTION_REQUEST_PACKET_ID`（`packets/login.rs:11`）| `0x01` CB `hello` | `0x01` CB `hello` (Encryption Request) | ✅ 对 | 同上 |
| `ENCRYPTION_RESPONSE_PACKET_ID`（`packets/login.rs:12`）| `0x01` SB `key` | `0x01` SB `key` (Encryption Response) | ✅ 对 | 同上 |
| `LOGIN_SUCCESS_PACKET_ID`（`packets/login.rs:8`）| `0x02` CB `login_finished` | `0x02` CB `login_finished` (Login Success) | ✅ 对 | 同上 |
| `LOGIN_ACKNOWLEDGED_PACKET_ID`（`packets/login.rs:9`）| `0x03` SB `login_acknowledged` | `0x03` SB `login_acknowledged` | ✅ 对 | 同上 |
| `SET_COMPRESSION_PACKET_ID`（`packets/login.rs:10`）| `0x03` CB `login_compression` | `0x03` CB `login_compression` (Set Compression) | ✅ 对 | 同上 |

## 3. Configuration（代码缺失，需新增；真实 ID 如下）

| 现用常量（文件） | 现用值 | 真实 ID（777） | 对/错 | 来源链接 |
|---|---|---|---|---|
| （无常量，未实现 Finish Configuration CB） | — | `0x03` CB `finish_configuration` | ⬜ 未实现，正确值 `0x03` | [List of packets — Configuration](https://minecraft.wiki/w/Java_Edition_protocol/Packets#List_of_packets) |
| （无常量，未实现 Acknowledge Finish Configuration SB） | — | `0x03` SB `finish_configuration` | ⬜ 未实现，正确值 `0x03` | 同上 |
| （无常量，未实现 Registry Data CB） | — | `0x07` CB `registry_data` | ⬜ 未实现，正确值 `0x07` | 同上 |
| （无常量，未实现 Known Packs CB/SB） | — | CB `0x0F` `select_known_packs` / SB `0x07` `select_known_packs` | ⬜ 未实现，正确值 CB `0x0F` / SB `0x07` | 同上 |

注：26.1 的 `protocol.json` 里 Configuration CB `registry_data` 也是 `0x07`、`finish_configuration` 也是 `0x03`，此阶段未漂移；Known Packs 在 26.1 是 CB `0x0E`，777 变为 CB `0x0F`（中间插入了 `update_tags 0x0D` 顺延），SB 仍为 `0x07`。见 [`26.1/protocol.json`](https://raw.githubusercontent.com/PrismarineJS/minecraft-data/master/data/pc/26.1/protocol.json)。

## 4. Play（6 个全错，需改）

| 现用常量（文件） | 现用值 | 真实 ID（777） | 对/错 | 来源链接 |
|---|---|---|---|---|
| `PLAY_LOGIN_PLAY_ID`（`packets/play_login.rs:6`，JoinGame/Login Play CB） | `0x2B` | `0x32` CB `login` | <span style="color:red">❌ 错，正确值 `0x32`（十进制 50）</span> | [Play clientbound — Login (play)](https://minecraft.wiki/w/Java_Edition_protocol/Packets#Login_\(play\)) / [List](https://minecraft.wiki/w/Java_Edition_protocol/Packets#List_of_packets) |
| `PLAY_SET_CENTER_CHUNK_ID`（`packets/play_chunk.rs:6`，Set Center Chunk CB） | `0x4C` | `0x60` CB `set_chunk_cache_center` | <span style="color:red">❌ 错，正确值 `0x60`（十进制 96）</span> | [Play clientbound — Set Center Chunk](https://minecraft.wiki/w/Java_Edition_protocol/Packets#Set_Center_Chunk) / [List](https://minecraft.wiki/w/Java_Edition_protocol/Packets#List_of_packets) |
| `PLAY_CHUNK_DATA_ID`（`packets/play_chunk.rs:8`，Chunk Data and Update Light CB） | `0x27` | `0x2E` CB `level_chunk_with_light` | <span style="color:red">❌ 错，正确值 `0x2E`（十进制 46）</span> | [Play clientbound — Chunk Data and Update Light](https://minecraft.wiki/w/Java_Edition_protocol/Packets#Chunk_Data_and_Update_Light) / [List](https://minecraft.wiki/w/Java_Edition_protocol/Packets#List_of_packets) |
| `PLAY_PLAYER_POSITION_SYNC_ID`（`packets/play_sync.rs:6`，Synchronize Player Position CB，官方名 `player_position`） | `0x3E` | `0x49` CB `player_position` | <span style="color:red">❌ 错，正确值 `0x49`（十进制 73）</span> | [Play clientbound — Synchronize Player Position](https://minecraft.wiki/w/Java_Edition_protocol/Packets#Synchronize_Player_Position) / [List](https://minecraft.wiki/w/Java_Edition_protocol/Packets#List_of_packets) |
| `PLAY_KEEPALIVE_S2C_ID`（`packets/play_sync.rs:8`，Keep Alive CB） | `0x26` | `0x2D` CB `keep_alive` | <span style="color:red">❌ 错，正确值 `0x2D`（十进制 45）</span> | [List of packets — Play](https://minecraft.wiki/w/Java_Edition_protocol/Packets#List_of_packets)（CB `45 \| 0x2D \| Keep Alive (clientbound) \| keep_alive`） |
| `PLAY_KEEPALIVE_C2S_ID`（`packets/play_sync.rs:9`，Keep Alive SB） | `0x1A` | `0x1C` SB `keep_alive` | <span style="color:red">❌ 错，正确值 `0x1C`（十进制 28）</span> | [List](https://minecraft.wiki/w/Java_Edition_protocol/Packets#List_of_packets)（SB `28 \| 0x1C \| Keep Alive (serverbound) \| keep_alive`） |

### 4.1 错值在 777 里实际是什么（避免“错得悄无声息”）

| 错值 | 在 777 Play 里的真正含义 | 后果 |
|---|---|---|
| `0x2B` | CB `hurt_animation`（`0x2B Hurt Animation`） | 发 Join 会被客户端当作 Hurt Animation 解析 |
| `0x4C` | CB `recipe_book_remove`（`0x4C Recipe Book Remove`）| 发 SetCenter 会被当作配方书删除 |
| `0x27` | CB `game_event`（`0x27 Game Event`） | 发 ChunkData 会被当作 Game Event 解析，直接断线/崩包解析 |
| `0x3E` | CB `ping`（`0x3E Ping`） | 发 PositionSync 会被当作 Ping |
| `0x26` | CB `forget_level_chunk` 即 Unload Chunk（`0x26 Unload Chunk`）| 发 KeepAlive 会让客户端卸载区块 |
| `0x1A`（SB） | SB `interact`（`0x1A Interact`）| 把 KeepAlive 回包判成 Interact 会导致超时踢人 |

26.1 侧证（[`26.1/protocol.json`](https://raw.githubusercontent.com/PrismarineJS/minecraft-data/master/data/pc/26.1/protocol.json)）：`keep_alive CB 0x2C / map_chunk 0x2D / login 0x31 / position 0x48 / update_view_position(SetCenter) 0x5E / keep_alive SB 0x1C`。777 相对 26.1 整体 +1（SetCenter 因中间插入包变为 `0x60`），说明现用值连 26.1 也对不上，是更老版本残留。

> 勘误（P13）：`0x26 forget_level_chunk` 的包体在 26.3 是 **单个 packed i64 ChunkPos**
> （`x & 0xffffffff | ((z & 0xffffffff) << 32)` 的 big-endian Long），不是旧版
> `Chunk X Int + Chunk Z Int`。依据：26.3.jar
> `ClientboundForgetLevelChunkPacket` 调 `FriendlyByteBuf.writeChunkPos`，
> 后者写 `ChunkPos.pack()` 的 Long（`javap -c` 反编译确认）。P13 真机曾因 x/z
> 交换误卸玩家脚下方块导致掉穿世界，修正后走 250+ 格 `y=65` 稳定。

## 5. 结论（给 P4b 的改单，不在本文件改代码）

- 对（11 个）：Handshake `0x00`；Status 4 个（`0x00/0x00/0x01/0x01`）；Login 6 个（Start `0x00` / EncReq `0x01` / EncResp `0x01` / Success `0x02` / Ack `0x03` / SetCompression `0x03`）。不动。
- 错（6 个，全在 Play）：`PLAY_LOGIN_PLAY_ID 0x2B→0x32`、`PLAY_SET_CENTER_CHUNK_ID 0x4C→0x60`、`PLAY_CHUNK_DATA_ID 0x27→0x2E`、`PLAY_PLAYER_POSITION_SYNC_ID 0x3E→0x49`、`PLAY_KEEPALIVE_S2C_ID 0x26→0x2D`、`PLAY_KEEPALIVE_C2S_ID 0x1A→0x1C`。另 `mc-server/src/play.rs:44,68` 注释里的 `0x2B/0x26/0x1A` 同步改。
- 缺（4 组，Configuration）：Finish Configuration CB `0x03` / Ack SB `0x03` / Registry Data CB `0x07` / Known Packs CB `0x0F` + SB `0x07`。P4b 新增常量+最小握手（Known Packs 双向 + Registry Data + Finish）时引入。
- 本文件只做对照，不改任何 `.rs`；`cargo check/test` 未跑（按任务要求不跑，但未动代码故不破坏）。

> 勘误（P10）：Update Tags CB 在777是 **0x0E**（0x0D是feature_flags，26.1残留）。见config.rs常量注释三方证据。

## 6. Play 挖掘/放置（P17 新增，均已按 777 核对）

> 来源：本页 Play 包表（clientbound `block_update` 8/`block_changed_ack` 4/`section_blocks_update` 86；
> serverbound `player_action` 41/`use_item_on` 66/`use_item` 67/`punch` 46/`set_carried_item` 54/`set_creative_mode_slot` 57）。
> 三方证据：26.1 `protocol.json` 对应项（`block_update` CB 0x07、`player_action` SB 0x28、
> `use_item_on` SB 0x41、`use_item` SB 0x42）+1 漂移恰好对上 777，互相印证。

| 方向 | 包 | 777 ID | 线格式（本服实现） |
|---|---|---|---|
| C2S | Player Action（挖/取消/完成/扔） | `0x29` | Status VarInt + Position + Face Byte + Sequence VarInt；26.3 jar ordinal：0=开始/1=换朝向（忽略）/2=取消(ABORT)/3=完成(STOP)/**4=扔整组(DROP_ALL_ITEMS，P19)/5=扔1个(DROP_ITEM，P19，原版Q)**/6=释放/7=换手/8=穿刺（无世界影响）。旧文档曾误写 1=取消/2=完成，导致松开鼠标即破坏（P18.2 修） |
| C2S | Use Item On（放置） | `0x42` | Hand VarInt + Position + Face VarInt + 3×Float + 2×Bool + Sequence VarInt |
| C2S | Use Item（空手使用） | `0x43` | Hand VarInt + Sequence VarInt + Yaw/Pitch Float（只 ack） |
| C2S | Punch（挥拳） | `0x2E` | 空包体，只忽略 |
| S2C | Block Update（单方块） | `0x08` | Position + blockstate VarInt（全局 palette ID） |
| S2C | Acknowledge Block Change | `0x04` | Sequence VarInt（确认客户端预测；拒绝时先发 BlockUpdate 回滚） |
| S2C | Update Section Blocks | `0x56` | P80 起用：同 section 多格变更合批（长树落子 `broadcast_placed`：组内 ≥2 格发 1 个 0x56，单格组仍 0x08；wire = packed i64 section + VarInt count + VarLong `(state<<12)\|local`，无 suppress 字段，见 `play_block.rs`）。单块仍走 0x08，既有包流不变 |
| C2S | Set Held Item / Set Creative Mode Slot | `0x36` / `0x39` | P17 暂不解析；P18 起 `0x36` 按 Short 解析切手持（见 §7），`0x39` 仍忽略（Slot 的 data component 需注册表驱动解码，见 HANDOFF §5） |

## 7. Play 掉落物/背包（P18 新增，均已按 777 核对）

> 来源：本页 Play 包表（clientbound `add_entity` 1/`set_entity_data` 101/`remove_entities` 78/
> `entity_position_sync` 35/`move_entity_pos` 54/`take_item_entity` 127/
> `container_set_content` 18/`container_set_slot` 20；serverbound `set_carried_item` 54/
> `container_click` 18）。
> 注：`0x36` 在 S2C 是 `move_entity_pos`（Update Entity Position），在 C2S 是
> `set_carried_item`（Set Held Item）——方向不同，包体完全不同，不要混。
> C2S SetHeld 是 **Short BE**（0..=8），S2C 同名 `set_held_slot`（0x6B）是 VarInt。
> `0x12` 同理：S2C=`container_set_content`，C2S=`container_click`。

| 方向 | 包 | 777 ID | 线格式（本服实现） |
|---|---|---|---|
| S2C | Spawn Entity（掉落物，type=`minecraft:item`=72） | `0x01` | VarInt entity_id + UUID(16B) + VarInt type(72) + 3×Double + LpVec3 + 3×Angle + VarInt data(0) |
| S2C | Set Entity Data（物品栈元数据） | `0x65` | VarInt entity_id + [0x08 + VarInt 7 + Slot] + 0xFF |
| S2C | Remove Entities（despawn/拾取） | `0x4E` | Prefixed Array VarInt |
| S2C | Teleport Entity（`entity_position_sync`，线性路径） | `0x23` | VarInt id + VarInt path(0) + 3×Double + Float yaw + Float pitch + Bool on_ground |
| S2C | Update Entity Position（`move_entity_pos`，step=0） | `0x36` | VarInt id + VarInt props(bit0 on_ground，高位 step 数=0) + 3×Short（差量×4096） |
| S2C | Pickup Item（拾取动画） | `0x7F` | 3×VarInt（collected/collector=LoginPlay entity_id 1/count） |
| S2C | Set Container Content（背包全量，window 0=46 槽） | `0x12` | VarInt window(0) + VarInt state + Prefixed Array Slot + Slot carried(空) |
| S2C | Set Container Slot（背包单槽） | `0x14` | VarInt window(0) + VarInt state + Short slot + Slot |
| C2S | Set Held Item（切手持） | `0x36` | Short BE 0..=8（越界/截断忽略不断线） |
| C2S | Click Container / Set Creative Mode Slot | `0x12` / `0x39` | P18.1 起 `0x12` 解析头字段并服务端权威应用（PICKUP 拿起/放下/合并/交换、SHIFT 整搬、数字键交换；**P19 起 THROW=4 背包开屏按 Q：button 0 扔 1 个、1 扔整栈，要求光标为空否则无操作**；changed/carried 按 jar 线格式跳过不校验，点后必全量同步回滚分叉）；`0x39` 仍忽略 |

Slot 线格式（普通物品）：count VarInt（0=空，后无字段）；否则 item_id VarInt +
add数 VarInt(0) + remove数 VarInt(0)。带 component 的解码报错（避免错位整条流）。
LpVec3 见 Data types#LpVec3（零向量编 1 字节 0x00；wiki (1,0,-1) 等样本向量有单测断言）。
Entity metadata：index u8(8) + type VarInt(7=Slot) + Slot + 0xFF（Item 实体的物品栏）。
`minecraft:item` 在 EntityType 注册表 = **72**；物品 ID（26.3 客户端 jar
`BuiltInRegistries.ITEM` 实测，`C:\Users\qwe\AppData\Local\Temp\ItemIds.java`，未提交）：

| 物品 | item ID | 物品 | item ID |
|---|---|---|---|
| stone | 1 | dirt | 55 |
| cobblestone | 62 | oak_sapling | 77 |
| sand | 88 | oak_log | 163 |
| oak_leaves | 215 | coal | 1010 |
| stick | 1060 | raw_iron | 1017 |

entity：`minecraft:item`=72，`minecraft:experience_orb`=50，`minecraft:player`=159；
ITEM 注册表共 1658 项，ENTITY_TYPE 共 161 项。

## 8. Play 玩家实体互见（P43 新增，26.3/777）

> 包 ID / EntityType 均取自 `data/777/packets.json` / `entities.json`（经 `mc-registry`
> 生成表在编译期查得），包体字段顺序来自 minecraft.wiki 26.3/777 对应章节；
> `player_info_update` 的 bitmask 见 §11（P81 Pumpkin 源码确认，已实现四分支）。

| 方向 | 包 | 777 ID | 线格式（本服实现） |
|---|---|---|---|
| S2C | Spawn Player（`add_entity`，type=`minecraft:player`=159，data=0） | `0x01` | 与 §7 Spawn Entity 完全相同的字段顺序，只换 type；不可对本地玩家发（wiki 禁止），只发给视距内其它连接 |
| S2C | Update Entity Position（`move_entity_pos`） | `0x36` | 同 §7：VarInt id + VarInt props(bit0 on_ground，高位 step=0) + 3×Short 差量；差量超 i16 时回退 `entity_position_sync`(0x23) 绝对坐标 |
| S2C | Update Entity Position and Rotation（`move_entity_pos_rot`） | `0x37` | VarInt id + VarInt props(bit0 on_ground，step=0) + 3×Short 差量 + yaw/pitch 两个 Angle（新角度，不是差量） |
| S2C | Update Entity Rotation（`move_entity_rot`） | `0x39` | VarInt id + Boolean on_ground + yaw/pitch 两个 Angle |
| S2C | Remove Entities（玩家断线/出视距） | `0x4E` | Prefixed Array VarInt（同 §7） |

对外玩家 entity_id 用独立高位计数器（从 1_000_000_000 起，永不复用），客户端
自身仍是 LoginPlay 的 1；每个接收连接维护独立的玩家 known 集，与 item/orb 的
`DropState::known` 隔离。`Ack`(0x04) 仍只回操作者本人，绝不进 hub 队列。
Tab 列表（名字/延迟）见 §11（P81 `player_info_update` 0x47 已实现四分支）；
挖掘动画见 §14（P84 `block_destruction` 0x05 广播接线：START→0 / ABORT・STOP→255 /
换目标旧格 255 / 断线 255，entity=操作者对外 id，只扇给视距内其它连接）。

## 9. Play 聊天广播（P78 新增，26.3/777）

> 来源：本页 Play 包表（clientbound `system_chat` 124）+ 开源服 Pumpkin
> （master，V_26_3=777）`system_chat_message.rs` 的 `write_packet_data` 真源 +
> 本仓库 `data/777/packets.json`（`clientbound.play/system_chat` = 124）三方确认。
> 刻意不用 PlayerChatMessage（要签名/session 密钥，见 Pumpkin
> `player_chat_message.rs` 的 global_index/signature/salt/previous_messages，本任务不做）。

| 方向 | 包 | 777 ID | 线格式（本服实现） |
|---|---|---|---|
| S2C | System Chat（聊天框/announce） | `124` = `0x7C` | 无名 NBT component + overlay Bool（u8 0/1）；纯文本无样式时 component=StringTag（`0x08 + u16be len + utf8`，与 OpenScreen 标题同形，见 `play_entity.rs` 真机校准）；overlay=false 进聊天框、true 进 actionbar |
| — | Player Chat（S2C `player_chat`=66 / C2S 相关） | — | P78 不做（签名链无抓包真值，不猜字节；p32 原 blocked 路径保持不动） |

服务端（`chat_broadcast` 开关，库默认关、生产开，既有 e2e 包流不变）：
join 公告 `"<name> joined the game"`、quit 公告 `"<name> left the game"`（vanilla 口径，
`broadcast_all` 全服扇出、不按视距过滤、本人不收）；`/api/say` 与 `/api/broadcast`
同 handler（纯文本 ≤256 字符 + overlay 可选，默认 1000ms 节流、超频 429）。

## 10. Play 天气实包（P79 新增，26.3/777）

> 来源：本页 Play 包表（clientbound `game_event` 39）+ 开源服 Pumpkin
> （master，V_26_3=777）`game_event.rs` 的 `CGameEvent::write_packet_data`
> （`write_u8(event) + write_f32_be(value)`）+ 本仓库 `data/777/packets.json`
> （`clientbound.play/game_event` = 39）三方确认。
> reason 顺序即 Pumpkin `GameEvent` enum：0 NoRespawnBlockAvailable / 1 BeginRaining /
> 2 EndRaining / 3 ChangeGameMode / 4 WinGame / 5 DemoEvent / 6 ArrowHitPlayer /
> 7 RainLevelChange / 8 ThunderLevelChange / … / 13 StartWaitingChunks
> （=既有 Join 用的 `LEVEL_CHUNKS_LOAD_START` 同值）。

| 方向 | 包 | 777 ID | 线格式（本服实现） |
|---|---|---|---|
| S2C | Game Event（天气） | `39` = `0x27` | u8 reason + f32 BE value（共 5 字节）；1 开始下雨（value 0）/ 2 停雨（value 0）/ 7 雨量（0.0–1.0）/ 8 雷量（0.0–1.0）；本服 level 只取二值（晴 0.0 / 雨·雷 1.0），不做渐变 |

服务端（天气广播写死恒开，基本功能；晴天 Join 零包，既有 e2e 包流不变）：
状态→包固定 3 连发（`broadcast_weather`，全服扇出、不按视距过滤）——
Clear=`[EndRaining(2,0), RainLevel(7,0), ThunderLevel(8,0)]`、
Rain=`[BeginRaining(1,0), RainLevel(7,1), ThunderLevel(8,0)]`、
Thunder=`[BeginRaining(1,0), RainLevel(7,1), ThunderLevel(8,1)]`；
`/api/weather` 设置状态+落盘后真发包（400 口径与 P78 `/api/say` 同形；
与 `/api/time` 同口径不做 1000ms 节流——管理员幂等状态端点，重复下发同一终态；
返回 `delivered` 记成功排队的 conn）；天气到期回晴由 net 侧唯一 50ms ticker
广播；进服按当前天气给本连接直补（仅非晴，Join 序列尾部、P78 公告之后）。

## 11. Play 玩家列表 Tab（P81 新增，26.3/777）

> 来源：本页 Play 包表（clientbound `player_info_update` 71 / `player_info_remove` 70）
> + 开源服 Pumpkin（master，V_26_3=777）`player_info_update.rs` 全文
> （`u8 actions` bitmask + 玩家列表，先 VarInt 人数、每人先 16 字节 uuid 再按位写字段；
> Flags `0x01 ADD_PLAYER` / `0x02 INITIALIZE_CHAT` / `0x04 UPDATE_GAME_MODE` /
> `0x08 UPDATE_LISTED` / `0x10 UPDATE_LATENCY` / `0x20 UPDATE_DISPLAY_NAME` /
> `0x40 UPDATE_LIST_PRIORITY` / `0x80 UPDATE_HAT`）+ 本仓库 `data/777/packets.json`
> 三方确认。`player_remove` 按 Pumpkin 对照实现（VarInt 人数 + uuid 数组）。

| 方向 | 包 | 777 ID | 线格式（本服实现） |
|---|---|---|---|
| S2C | Player Info Update（Tab 条目） | `71` = `0x47` | u8 actions + VarInt 人数 + 每人 uuid(16B) + 按位字段：ADD=name String + properties 列表 `[name/value/bool+optional signature]`（本服只发空列表）/ MODE=VarInt（0 生存/1 创造）/ LISTED=bool / LATENCY=VarInt（ms）；`0x02/0x20/0x40/0x80` 位出现整包拒绝（字段形状未实现） |
| S2C | Player Info Remove（Tab 移除） | `70` = `0x46` | VarInt 人数 + 每人 uuid(16B) |

服务端（`player_info` 开关，库默认关、生产开，既有 e2e 包流不变；与 P43 实体互见独立）：
Join 序列完成后新人补旧人（旧人条目打成**一个** 0x47 只发新人）+ 新人条目 0x47
（actions=`0x1D`=ADD+MODE+LISTED+LATENCY）全服扇出（含新人自己，P78 公告之后、
天气直补之前，不插包序）；KeepAlive 回显刷新 LATENCY（只带 `0x10` 单分支，
固定值 50ms，真 RTT 后续接）；断线先发 0x46 再注销（逝者不收，与 0x4E 互不冲突）。

## 12. Play 能力同步（P82 新增，26.3/777）

> 来源：本页 Play 包表（clientbound `player_abilities` 65）+ 开源服 Pumpkin
> （master，V_26_3=777）`player_abilities.rs` 全文（`i8 flags` + `f32 BE flying_speed` +
> `f32 BE field_of_view`；flags `0x01` 无敌 / `0x02` 正在飞 / `0x04` 允许飞 /
> `0x08` 创造；默认 `flying_speed` 0.05、`fov` 0.1）+ 本仓库 `data/777/packets.json` 三方确认。

| 方向 | 包 | 777 ID | 线格式（本服实现） |
|---|---|---|---|
| S2C | Player Abilities（飞行/创造） | `65` = `0x41` | i8 flags + f32 BE + f32 BE，共 9B；创造 `0x0D`（无敌+允许飞+创造）、生存 `0x00`；flags 仅低 4 位有效，高位出现解码拒绝（P81 同口径） |

服务端（`player_abilities` 开关，库默认关、生产开，既有 e2e 包流不变）：
Join 序列尾部（P81 0x47 之后、天气直补之前）按当前模式给本连接直补一次；
`/api/gamemode` 切换后联动真发（创造 `0x0D` / 生存 `0x00`，飞行中切生存先清 `0x02`）；
服务端仍做权威校验（飞行位只影响客户端表现，移动/挖掘判定不动；C2S SB 40 上报忽略）。

## 13. Play 配方书（P83 新增，P93 真格式落地，26.3/777）

> 来源：26.3 反编译真值（mc-packet-reference 26.x verbatim + 本地 `26.3.jar` `javap -c`
> 交叉确认，Pumpkin 只读参照，未进仓库）+ 本仓库 `data/777/packets.json`
> （`recipe_book_add` 75 / `recipe_book_remove` 76 / `recipe_book_settings` 77）三方确认。
> - `ClientboundRecipeBookAddPacket.STREAM_CODEC`：`(entries: List<Entry>, replace: bool)`，
>   线序 **[entries...][replace]**（replace 殿后）；`Entry = (contents: RecipeDisplayEntry, flags: u8)`。
> - `RecipeDisplayEntry.STREAM_CODEC`：`id: RecipeDisplayId`（VAR_INT 顺序号）+
>   `display: RecipeDisplay`（注册表派发）+ `group: OPTIONAL_VAR_INT`（`0`=absent，否则 `index+1`）+
>   `category: registry(RECIPE_BOOK_CATEGORY)` + `craftingRequirements: optional(list(Ingredient))`
>   （bool + 有位时 `list`）。
> - `RecipeDisplay` 注册表顺序（`RecipeDisplays.bootstrap`）：`crafting_shapeless=0` /
>   `crafting_shaped=1` / `furnace=2` / `stonecutter=3` / `smithing=4`；
>   shaped 载荷 = `宽高 + 格数 + 逐格 + 产物 + 工作台站`，shapeless = `料数 + 逐料 + 产物 + 工作台站`。
> - `SlotDisplay` 注册表顺序（`SlotDisplays.bootstrap`）：`empty=0` / `any_fuel=1` /
>   `with_any_potion=2` / `only_with_component=3` / `item=4` / `item_stack=5` / `tag=6` /
>   `dyed=7` / `smithing_trim=8` / `with_remainder=9` / `composite=10`。
>   配料恒 `tag(6)`（直接 HolderSet 列表形 `N+1 + holders`），旧 `Item`/`Composite` 口径已废。
> - `RecipeManager.unpackRecipeInfo` 同口径：`id` 按表序 `0..1185`，`group` 空→absent
>   否则按首次出现分配，`requirements` 为 placement 非空料（本表恒 `Some`），`category` 为
>   `RECIPE_BOOK_CATEGORY` 注册表 id（crafting 四页 `0..3` 与真值一致）。
> - `RecipeBookRemove` 真形 = `list(RecipeDisplayId)`（旧名数组已修正；服务端不下发）。
> - 旧自定形（replace 先行 + name/category/display/flags）已删除，真机两次证伪见 HANDOFF §5.82/§5.83。

| 方向 | 包 | 777 ID | 线格式（本服实现） |
|---|---|---|---|
| S2C | Recipe Book Settings（配方书开关） | `77` = `0x4D` | 8 bool（crafting 开/过滤、furnace 开/过滤、blast 开/过滤、smoker 开/过滤）；本服 Join 发 crafting_open=true、其余关 |
| S2C | Recipe Book Add（配方书条目） | `75` = `0x4B` | VarInt 条目数 + 真形条目数组 + replace bool（**真序 entries 先行**）；Join 发全量 1185（`replace=true`，id 按表序，Tag 配料 + 工作台站 + group/requirements 真值） |
| S2C | Recipe Book Remove（配方书移除） | `76` = `0x4C` | VarInt 条数 + 逐个 VarInt display id（真形；服务端当前不下发，编解码对称保留） |

服务端（`recipe_book` 开关，库默认关、生产开，既有 e2e 包流不变）：
Join 序列尾部（P82 0x41 之后、天气直补之前）给本连接直写 UpdateRecipes 0x88 空真形
`[0x00,0x00]`（空 map + 空 set，原版精确消费；真内容后续接）+ 真格式 Add 0x4B 全量
1185 + Settings 0x4D。真机配方书目视回归（四页非空 + 绿书默认展开）待补跑。

## 14. Play 挖掘动画广播（P84 新增，26.3/777）

> 来源：Pumpkin（master，V_26_3=777）`block_destroy_stage.rs` 全文只读参照
> （未进仓库）+ 本仓库 `data/777/packets.json`（`clientbound.play/block_destruction`=5）
> + wiki 26.3 BlockPos pack 口径三方确认。

| 方向 | 包 | 777 ID | 线格式（本服实现） |
|---|---|---|---|
| S2C | Block Destruction（挖掘进度动画） | `5` = `0x05` | VarInt entity id + packed i64 BlockPos（与 0x08 同 helper）+ stage u8（0..=9 进度，255 取消；Pumpkin 侧 i8，-1 即 255） |

服务端（`destroy_stage` 开关，库默认关、生产开，既有 e2e 包流不变）：
C2S PlayerAction(0x29) 权威判定后即时 Ack（本人 socket）+ 动画扇出（视距内其它连接，
hub `broadcast`，与 0x08 同口径）：生存 START 合法→记住目标 + stage 0
（`destroy_stage_for_progress(0.0)`，换目标旧格先 255）；非法 START→清残留目标；
CHANGE→同目标 stage 0 刷新（本人不 ack，包流不动）；ABORT 松开/STOP 完成→本格 255
（旧目标不同格一并 255）；断线→注销前 255。创造即时破坏与 Q 扔不发动画
（创造 START 改写 FINISH 走 `!creative` 门，Q 扔走 `handle_throw_action`）。
无计时模型，不按方块硬度推进 1..=9（映射函数先行 pin 住供后续 tick 复用）。
真机双人挖掘目视回归（A 按住 B 见裂纹、松开裂纹消）待补跑。

## 15. Play Tab 头尾 + 玩家队伍（P85 新增，26.3/777）

> 来源：本页 Play 包表（clientbound `tab_list` 125 / `set_player_team` 111）
> + 开源服 Pumpkin（master，V_26_3=777）`tab_list.rs` 全文（header + footer 两个
> `write_component`）与 `set_player_team.rs` 全文（team_name String + method i8；
> Create(0)/Update(2) 带 params（26.3 分支：display + prefix + suffix 三 component +
> nametag VarInt + collision VarInt + 有无 color bool + 可选 color VarInt +
> friendlyFlags i8）；Create(0)/AddPlayers(3)/RemovePlayers(4) 带 VarInt 人数 +
> 每人 String(40)；Remove(1) 无附加字段）+ 本仓库 `data/777/packets.json`
> （`TAB_LIST` 125 / `SET_PLAYER_TEAM` 111 别名 `PLAYER_LIST_HEADER_AND_FOOTER`）
> 三方确认。26.3（>=V_26_2）的 params 线序与 Pumpkin 分支一致，
> 老版本布局（display 在后、color i8 等）不做。

| 方向 | 包 | 777 ID | 线格式（本服实现） |
|---|---|---|---|
| S2C | TabList（Tab 头尾） | `125` = `0x7D` | TextComponent header + TextComponent footer（纯文本无样式时各为无名 StringTag，与 SystemChat 同写器；compound 直接拒绝） |
| S2C | SetPlayerTeam（队伍） | `111` = `0x6F` | team_name String(≤16 字符) + method i8 + 方法体：Create/Update 带 params（display/prefix/suffix 各 StringTag + nametag VarInt + collision VarInt + bool + 可选 color VarInt + friendlyFlags i8）；Create/Add/Remove 带 VarInt 人数 + 每人 String(≤40 字符)；未知 method（非 0..=4）整包拒绝 |

nametag/collision 口径（Pumpkin 映射）：`always`=0 / `never`=1 /
`hideForOtherTeams`/`pushOtherTeams`=2 / `hideForOwnTeam`/`pushOwnTeam`=3，
其它值解码拒绝；color 口径（Pumpkin 26.2+ 分支 `color>=0 && !=21 → present`）：
vanilla ChatFormatting 0..=20（0-15 颜色 + 16-20 格式），21 = reset = 缺席；
`None`/越界编码为缺席，true+21/负数/越界解码拒绝。

服务端（`tab_list` / `player_team` 两个开关，库默认关、生产开，既有 e2e 包流不变）：
Join 序列尾部（P81 0x47 之后、P82 0x41 之前，不插既有包序）：Tab 全服广播一次
（header 模板原文 + footer `{online}` 占位替换为当前在线数，默认
`Rust MC 26.3 (777) self-made` / `在线 {online} 人`）；队伍先把既有队伍逐个 Create
unicast 补齐给新人（含全量成员），再把新人加入默认全体队 `all` 并全服广播
AddPlayers（含新人自己，与 P81 同形）。
后台：`GET|POST /api/tab`（改模板并全服重发，至少给一字段、各 ≤256 字符，
空串合法）/`GET /api/teams`（全表快照）/`POST /api/teams`（建队广播 Create，
重名/坏名/未知可见性/越界 color/坏队员 400）/`POST /api/teams/members`
（add/remove 广播 Add/RemovePlayers，幂等零包，400 口径同形）。
断线：先从所有队伍移除并向其它在线广播 RemovePlayers（注销前，逝者不收），
注销后再重发 Tab（`{online}` 已是最新）。真机 Tab 目视回归待补跑（§5.74）。

### §16 记分板 + 统计（P86，最小可用）

> Pumpkin 真源现拉（只读参照，未进仓库）：`update_objectives.rs`
> （`objective_name` String + `mode` u8 + 条件体：mode 0/2 才有 display component +
> render_type VarInt + 可选 number_format；`Mode::{Add,Remove,Update}`=0/1/2，
> `RenderType::{Integer,Hearts}`=0/1，`NumberFormat::{Blank,Styled,Fixed}`=0/1/2）
> + `update_score.rs`（`entity_name` + `objective_name` + `value` VarInt +
> 可选 display component + 可选 number_format，26.3 分支）+
> `display_objective.rs`（`position` VarInt + `score_name` String，空串清槽；
> `ScoreboardDisplaySlot` 按 `scoreboard_slot.rs` 生成表顺序 List=0/Sidebar=1/
> BelowName=2/Team* 3..=18）+ `award_stats.rs`
> （VarInt 人数 + 每人 `category_id` VarInt + `statistic_id` VarInt + `value`
> VarInt；`StatisticCategory` 0..=8，见 `statistic.rs` 生成表）+
> `packet.rs` 生成表（`SET_OBJECTIVE`=108/`SET_SCORE`=112/
> `SET_DISPLAY_OBJECTIVE`=100/`AWARD_STATS`=3，别名 `SCOREBOARD_OBJECTIVE`/
> `UPDATE_SCORE`/`DISPLAY_SCOREBOARD`/`STATISTICS`）+ 本仓库
> `data/777/packets.json`（同值）+ wiki 777 Play 表三方确认，不猜号。

| 方向 | 包 | 777 ID | 线格式（本服实现） |
|---|---|---|---|
| S2C | SetObjective（记分板榜） | `108` = `0x6C` | objective_name String + mode u8 + 条件 info（Add/Update 才有）：display StringTag + render_type VarInt（0 integer/1 hearts）+ 可选 number_format（bool + 内容：Blank=VarInt 0/Styled=VarInt 1/Fixed=VarInt 2+StringTag）；Remove(1) 无 info；未知 mode（非 0..=2）/未知 render/number_format kind 整包拒绝 |
| S2C | UpdateScore（记分板分） | `112` = `0x70` | entity_name String + objective_name String + value VarInt + 可选 display（bool + StringTag）+ 可选 number_format（bool + 内容，同上）；截断/坏 component 整包拒绝 |
| S2C | DisplayObjective（记分板上屏） | `100` = `0x64` | slot VarInt（0..=18，List=0/Sidebar=1/BelowName=2）+ objective String（空串清槽）；未知槽位整包拒绝 |
| S2C | AwardStats（统计同步） | `3` = `0x03` | VarInt 人数 + 条目数组（category VarInt + statistic VarInt + value VarInt）；未知 category（非 0..=8）/负人数整包拒绝 |

number_format 口径（Pumpkin 真值，偏差已标）：Blank 只 VarInt 0；Styled 只 VarInt 1
（Pumpkin 榜侧写 VarInt 1 + 空 NBT，协议 lib 侧 TODO 只写 VarInt 1；本服统一只写
VarInt 1，解码同样只消费 VarInt 1，对称可逆；真机只发 Blank/Fixed/None 不受影响）；
Fixed 为 VarInt 2 + component。component 口径沿 P78/P85（纯文本 StringTag，compound
拒绝）。名字长度：26.3 分支无界 String（只受 codec 32767 上限），校验只在后台层
（objective 1..=16 / entity 1..=40 / 文案 ≤256）。

服务端（`scoreboard` / `award_stats` 两个开关，库默认关、生产开，既有 e2e 包流不变）：
Join 序列尾部（P85 队伍之后、P82 能力之前，不插既有包序）：既有 objectives/scores/
displays 只 unicast 给新人（按名/(榜,人)/槽排序，空榜零包）；AwardStats 不补
（事件驱动）。后台：`GET /api/scoreboard`（快照）/`POST /api/scoreboard/objectives`
（建榜广播 Create，重名/坏名/文案超长/render 越界 400）/
`POST /api/scoreboard/objectives/remove`（删榜广播 Remove + 清槽，未知榜 400）/
`POST /api/scoreboard/display`（设槽广播 DisplayObjective，槽越界/未知榜 400，空串清槽）/
`POST /api/scoreboard/scores`（设分广播 UpdateScore，未知榜/坏人名/缺分 400）。
统计：挖掘真挖（FINISH_DIG 落子 air）给本人 unicast MINED + block id + 1；
死亡重生按钮给本人 unicast CUSTOM Deaths(32) + 1；放置暂不推（后续接）。
真机记分板目视回归待补跑（§5.75）。

### §17 命令声明与补全（P87，最小可用；2026-11-30 jar 真值校准 parser id）

> jar 真值（`26.3.jar`，`javap -c` 直读，未混淆）：`ClientboundCommandsPacket.Entry.write`
> = flags u8 + children VarInt 数组 +（`0x08` 时）redirect VarInt + stub；
> `ArgumentNodeStub.write` = name String + `serializeCap` +（`0x10` 时）suggestion Identifier；
> `serializeCap` = `COMMAND_ARGUMENT_TYPE` 注册表 VarInt id +
> `ArgumentTypeInfo.serializeToNetwork`（props）。
> 注册顺序（`ArgumentTypeInfos.bootstrap`，id 即注册下标）：`brigadier:bool`=0 /
> `brigadier:float`=1 / `brigadier:double`=2 / `brigadier:integer`=3 /
> `brigadier:long`=4 / `brigadier:string`=5 / `entity`=6 …。
> props 与旧实现一致（jar 实证：bool 无载荷；string `writeEnum` 序号；
> 数字系 flags u8 + BE 定长界值）。旧代码曾把 parser 名当 String 直写，
> 原版按 VarInt 读注册表 id 即错位——2026-11-30 已修正（见 `play_commands.rs` 头部）。
> 包号用本仓库 `data/777/packets.json`（`clientbound.play/commands` = 16 = `0x10`）+
> minecraft.wiki 777 Play 表同值交叉确认（不猜号）。
> 节点 = `flags u8`（`0x03` type 0 root/1 literal/2 argument；`0x04` 可执行；
> `0x08` 有 redirect；`0x10` 有 suggestions；保留位须 0）+
> `VarInt children 数 + VarInt 索引数组` +（有 redirect 时）`VarInt redirect` +
> （type 1/2 时）`name String` +（type 2 时）`parser VarInt 注册表 id + props` +
> （有 suggestions 时）`suggestions Identifier`。

| 方向 | 包 | 777 ID | 线格式（本服实现） |
|---|---|---|---|
| S2C | Commands（命令声明） | `16` = `0x10` | VarInt 节点数 + 节点数组 + VarInt root；节点见上；parser 为注册表 VarInt id（bool=0/float=1/double=2/integer=3/long=4/string=5）+ props：bool 无载荷 / string VarInt 序号（0 single/1 quotable/2 greedy）/ integer u8 flags（`0x01` min/`0x02` max）+ i32 BE（float f32/double f64/long i64 同形）；`minecraft:*` 系未知 id 整包拒绝；节点数 `1..=256`、children `0..=32`、索引越界/负数/保留位/类型错配整包拒绝 |

数字 bound 口径（jar `writeInt/writeFloat/writeDouble/writeLong` 固定 BE，单测锁定）。

服务端（`commands` 开关，库默认关、生产开，既有 e2e 包流不变）：
Join 序列尾部（配方书之后、天气直补之前，不插既有包序）：给本连接直写一次
15 节点树（root + 7 literal + 7 argument，gamerule 为 rule → value 两段链；
字串/整数/布尔全覆盖，字串带 `minecraft:ask_server` 起步）。
节点由 `mc-commands::BUILTIN_COMMAND_SPECS` 生成（gamemode/weather/time/say/help/op
+ gamerule；顺序固定，exact 数三 pin）。C2S `chat_command`（0x07）执行语义不动
（play_loop 仍忽略）。真机 `/` 补全目视回归待补跑（§5.76）。

### §18 音效粒子反馈（P88，最小可用）

> Pumpkin 真源现拉（只读参照，未进仓库）：`sound_effect.rs::CSoundEffect`
> （26.3 分支：`IdOr<SoundEvent>` + category VarInt + pos i32×3 BE（×8 定点，
> `new` 内一次缩放）+ volume/f32 + pitch/f32 + seed/i64）
> + `level_event.rs::CLevelEvent` / `worldevent.rs::CWorldEvent`（同布局：
> event i32 BE + BlockPos + data i32 BE + 距离无关 bool）
> + `particle.rs::CParticle`（26.3 分支：particle_id VarInt 在前 + data 按 type
> 变长（无长度前缀）+ important/force 双 bool + pos f64×3 + offset f32×3 +
> speed f32×3（单 `max_speed` 复制三份）+ count VarInt + randomization VarInt）
> + `pumpkin-data` 生成表 `packet.rs`（`SOUND`=119/`LEVEL_EVENT`=47/
> `LEVEL_PARTICLES`=48；别名 `SOUND_EFFECT`/`EFFECT`/`PARTICLE`）
> + 本仓库 `data/777/packets.json`（`clientbound.play/sound`=119/
> `level_event`=47/`level_particles`=48）+ minecraft.wiki 777 Play 表
> （`sound` 0x77/`level_event` 0x2F/`level_particles` 0x30）+
> wiki `World Event` 事件表（2001 方块破坏/1023 wither 生成）+
> wiki `Particles` 数据表（block 系 VarInt blockstate / dust Int+Float /
> dust_transition Int+Int+Float / 余下见下）三方确认，不猜号。

| 方向 | 包 | 777 ID | 线格式（本服实现） |
|---|---|---|---|
| S2C | SoundEffect（音效） | `119` = `0x77` | IdOr SoundEvent（VarInt：0 → 直接内联 `String name + bool has_range + 可选 f32 range`；否则 `id+1` = 注册表 id）+ category VarInt（`0..=10`，Pumpkin 顺序 Master=0..=Ui=10；越界整包拒绝）+ pos i32 BE ×3（×8 定点）+ volume f32 BE + pitch f32 BE + seed i64 BE |
| S2C | LevelEvent（世界事件） | `47` = `0x2F` | event i32 BE + BlockPos packed i64 BE（与 0x08 同 helper）+ data i32 BE + 距离无关 bool（非 0/1 拒绝） |
| S2C | LevelParticles（粒子） | `48` = `0x30` | particle_id VarInt + data 按 type 变长（下表）+ 双 bool（override/always）+ pos f64 BE ×3 + offset f32 BE ×3 + speed f32 BE ×3 + count VarInt（负数拒绝）+ randomization VarInt（0/1/2，越界拒绝） |

粒子 data 分支（wiki 26.2 版 `Particles` 页；无长度前缀，长度由 type 隐含）：

| 粒子 id | data（本服） |
|---|---|
| `1 block` / `2 block_marker` / `36 falling_dust` / `121 dust_pillar` / `125 block_crumble` | VarInt blockstate（全局 palette id；负数拒绝） |
| `21 dust` | Int color（0xRRGGBB）+ Float scale |
| `22 dust_color_transition` | Int from + Int to + Float scale |
| 其余 `0..=127` 非 data 型（如 `69 poof`） | 零字节，直通 |
| data 型但本服未实现（geyser `7..=10` / `15 dragon_breath` / `23 effect` / `28 entity_effect` / `46 tinted_leaves` / `48 sculk_charge` / `52 flash` / `56 instant_effect` / `57 item`（Slot）/ `58 vibration` / `59 trail` / `115 shriek`） | 整包拒绝（残留，需注册表/Slot/振动源等复杂载荷） |
| 越界（`<0` / `>127`，Pumpkin `from_id` 上界 `SulfurCubeGoo`=127） | 整包拒绝（无法定界 data） |

`SoundCategory` 口径（Pumpkin 声明顺序即值）：Master 0 / Music 1 / Records 2 /
Weather 3 / Blocks 4 / Hostile 5 / Neutral 6 / Players 7 / Ambient 8 / Voice 9 /
Ui 10（wiki 旧表单数 record/block/player 同值，Ui 为 26.x 新增）。

服务端（`sound_particles` 开关，库默认关、生产开，既有 e2e 包流不变）：
破坏/放置（`apply_block_outcome` 实际落子时，`old != new` 才发，回滚不带）→
LevelEvent 2001（data = 旧 blockstate（破坏）/ 新 blockstate（放置），global=false）
+ LevelParticles `block`（同 blockstate，方块中心，30 粒固定预设）——本人直写 +
视距扇出（与 0x08 同口径）；2001 客户端自带破坏粒子+破坏音，本组为强调。
爆炸（本服无爆炸系统-TNT 点燃/苦艾）：`broadcast_explosion`（LevelEvent 1023
wither 占位 + global=true，全服 `broadcast_all`，与天气同口径；真爆炸走
`Explode` 0x24，残留不做）。
进服/重生（传送路径只有 Join 首发与重生回城两处）：SoundEffect 一次
（`entity.player.levelup` 内联，Players 分类，音量/音高 1.0，seed 0，直写本人，
不进 hub）。
后台：`POST /api/effects/sound`（sound 名或数字 id + category 缺省 7 + 必选 x/y/z +
volume/pitch 缺省 1.0；坏名/坏分类/坏坐标/非有限 volume-pitch 400）/
`POST /api/effects/particles`（particle 数字 id + 必选 x/y/z + count 缺省 10 +
block 系须带 blockstate + dust 系 color/scale 缺省红/1.0；未知 id/未实现 data 型/
缺 state/count 越界 400；`sent` 记视距内接收者数，空服 200）。
真机音画目视回归待补跑（§5.77）。

### §19 可见玩家装备同步（P89，最小可用）

> Pumpkin 真源现拉（只读参照，未进仓库）：`set_equipment.rs::CSetEquipment`
> （26.3 分支，`V_1_16+` 口径：`entity VarInt` + `equipment` 数组，每项 `slot i8` +
> `ItemStack`；`slot` 低 7 位是槽位，高位 `0x80` 是延续位：非末项置位
> （`slot | -128`），末项清零；读侧 `value & 0x80 == 0` 即末项终止）
> + `pumpkin-data` 生成表 `packet.rs`（`SET_EQUIPMENT = 104`，别名
> `ENTITY_EQUIPMENT`）+ 本仓库 `data/777/packets.json`
> （`clientbound.play/set_equipment = 104`）+ vanilla
> `ClientboundSetEquipmentPacket`（26.3 `0x68`，`entity + List<Pair<EquipmentSlot,
> ItemStack>>`，`CONTINUE_MASK = -128`，`shouldContinue ? slot | -128 : slot`）+
> vanilla `EquipmentSlot` 声明顺序（MAINHAND=0/OFFHAND=1/FEET=2/LEGS=3/CHEST=4/
> HEAD=5/BODY=6/SADDLE=7，26.3 含鞍具共 8 个）+ wiki `Player Inventory`
> （5-8 = head/chest/legs/feet，45 = offhand）三方确认，不猜号。
> Slot 复用已有容器 Slot 写器（`play_entity::Slot`：count/item/组分数 +
> potion_contents 组分 53 真载荷，P77/P83 口径）。

| 方向 | 包 | 777 ID | 线格式（本服实现） |
|---|---|---|---|
| S2C | SetEquipment（可见装备） | `104` = `0x68` | entity VarInt + 至少 1 项 `(slot byte, Slot)`；`slot byte = slot \| (has_next ? 0x80 : 0x00)`（Pumpkin `slot \| -128` 同口径）；Slot 见背包/实体元数据；未知槽位（`>=8`）/空数组/截断/末项后多余字节一律整包拒绝 |

槽位（vanilla `EquipmentSlot` 声明顺序即值）：`0 MainHand`（选中快捷栏）/
`1 OffHand`（背包 45）/ `2 Boots`（背包 8）/ `3 Leggings`（背包 7）/
`4 Chestplate`（背包 6）/ `5 Helmet`（背包 5）/ `6 Body` / `7 Saddle`
（后两者无背包槽位，仅协议保留可解；本服玩家只用前 6 个）。

服务端（`equipment` 开关，库默认关、生产开，既有 e2e 包流不变）：
换主手（C2S `0x36` 切 `selected` 后）→ 主手单项包视距扇出（含空清零）；
穿脱盔甲/副手（窗口 0 点击改背包 5/6/7/8/45 或选中槽内容后）→ 变更槽单项包
视距扇出（含空清零；合成/主包等非装备槽不变零包）；Join 尾部（P86 记分板
之后、P82 能力之前）新老人互补：新人收视距内旧人当前装备（每人一个多项包，
只含非空槽，全空零包），旧人收新人当前装备（一个多项包视距扇出，全空零包）；
entity=对外 id（`player_visibility` 的 `next_player_entity_id`），item=真实 Slot
快照（含数量/组分）。`BODY`/`SADDLE` 无生产发送方。真机第三人称目视回归待补跑（§5.78）。

### §20 第一波缺口任务（P94–P103）包表增补（2026-12-10）

> 来源均为 Pumpkin 源码（只读参照）+ minecraft.wiki 26.3 + 本地
> `data/777/packets.json` 至少两方交叉；ID 一律走生成表 `packet_id()`，
> 下面只记已上线的包与口径细节。实现见 HANDOFF §5.86。

| 方向 | 包 | 777 ID | 本轮实现口径 |
|---|---|---|---|
| S2C | UpdateMobEffect（Entity Effect） | `135 = 0x87` | P94：entity VarInt + effect VarInt + amplifier VarInt + duration VarInt（-1 无限）+ flags i8（0x01 ambient / 0x02 粒子 / 0x04 图标 / 0x08 blend；本服恒 0x06）。26.3 无旧版尾随 bool。 |
| S2C | RemoveMobEffect | `79 = 0x4F` | P94：entity VarInt + effect VarInt；到期/死亡/断线发。 |
| C2S | chat_command | `7 = 0x07` | P95：单 String(32767) 无前导 `/`；执行 help/gamemode/time/weather/say/gamerule 子集，失败走 SystemChat 反馈。 |
| C2S | command_suggestion | `15 = 0x0F` | P95：VarInt 事务 id + String(32500)（含 `/` 到光标；本版本无独立光标字段）。 |
| S2C | command_suggestions | `15 = 0x0F` | P95：VarInt id + start/length + PrefixedArray{String + 可选 TextComponent tooltip}；按声明树字面量前缀补全。 |
| C2S | chat | `9 = 0x09` | P97：严格解析 String(256)+timestamp i64+salt i64+可选 256B 签名+ack 3B+checksum；离线模式选 SystemChat 回退广播 `<名字> 文本`，真 PlayerChat 签名链仍缺（p32 blocked）。 |
| S2C | player_chat / disguised_chat | `66 / 33` | P97：仅钉号备查，本服不下发（离线无 chat session 密钥，真包静默不显示风险不可控）。 |
| C2S | place_recipe | `39 = 0x27` | P98：Window VarInt + Recipe VarInt + MakeAll bool；vanilla 整单语义，清格退包后逐格取料，结果槽由权威合成结算。 |
| S2C | place_ghost_recipe | `64 = 0x40` | P98：Window VarInt + RecipeDisplay；缺料/放不下时先回幽灵预览。 |
| S2C | update_recipes | `136 = 0x88` | P98：从空真形换成真内容 = 9 个 itemSets + 351 条 stonecutter（按 RecipePropertySet 注册序），Join 包序 0x88→0x4B→0x4D 不变。 |
| S2C | player_info_update 扩展位 | `71 = 0x47` | P99：支持掩码从 `0x1D` 扩为 `0xFD`（ADD/UPDATE_GAME_MODE/LISTED/LATENCY/DISPLAY_NAME/PRIORITY/HAT）；Join 后补发 extras 0xE0 包（新人广播 + 旧人 unicast）。LATENCY 由 KeepAlive 回显 EMA 真 RTT（首包 0）；HAT 仅 Join 快照。INITIALIZE_CHAT(0x02) 与保留位仍整包拒绝。 |
| C2S | container_close | `19 = 0x13` | P96：VarInt window_id；箱子窗口 6 关窗清 watching、内容按坐标留存；截断/未知忽略不断线。S2C 同名包 17 仅钉号未发。 |
| S2C | update_advancements | `133 = 0x85` | P103：reset + added(PositionedAdvancement: holder + x/y f32) + removed + progress(map String→bool + Long BE epoch-ms) + show=true；Join 尾部全量 1866 条定义+已得进度，三类事件增量。frame task/challenge/goal=0/1/2，flags 0x01/0x02/0x04。wiki 仍把 X/Y 列在 display 内，26.3 反编译+Pumpkin 证实已移到 holder 后，按后者发。 |
| C2S | attack / interact | `1 / 26` | P102：Attack 仅 entity VarInt；Interact = entity + hand + LpVec3 + sneak（26.x 无 type 枚举）；命中扣血/掉落走 mob 池，Interact 现为 p107/p108 的骑乘/交易入口。 |
| S2C | add_entity / set_entity_data / remove_entities / entity_position_sync | `1 / 101 / 78 / 35` | P102：被动生物 Spawn/元数据/移除/位置同步，entity id 共用 `DropState::alloc_id()`。元数据 idx0 flags(Byte)、idx2 可选组件名、idx3/idx5 Boolean、idx9 Float hp、idx16 Boolean baby；无 size 字段（该字段是 Phantom 专属）。 |

其它本轮口径：P100 的通用 data component patch 走现有 Slot 线格式（可信路径无长度前缀，
未知/复杂类型整包拒绝；创造槽 C2S 用 delimited 带长度前缀逐条透传），组件注册表
122 条（potion_contents=53 与既有 pin 一致）；P101 红石只改 blockstate（线 power 属性
真实存在，可视衰减已做），无新包；P96 箱子菜单 `generic_9x3 = 2`（jar 注册序 +
Pumpkin WindowType 双源），`block_entity_data 0x06` 因箱子 BlockEntityType id 无双源未发。

### §21 第二波缺口任务（P104–P110）包表增补（2026-12-10）

> 来源同为 Pumpkin 源码 + wiki 26.3 + 本地 `data/777/packets.json` 至少两方交叉；
> ID 一律走生成表 `packet_id()`。实现见 HANDOFF §5.87。

| 方向 | 包 | 777 ID | 本轮实现口径 |
|---|---|---|---|
| C2S | set_creative_mode_slot | `57 = 0x39` | P104：slot 2 字节大端 Short（i16，不是 VarInt）+ Slot 用 untrusted/delimited 形状（每条组件 `type VarInt + byte_len VarInt + bytes`）；截断/残字节整包拒，未知组件按 P100 `Raw` 透传。 |
| S2C | set_passengers | `109 = 0x6D` | P107：载具 entity VarInt + 乘客 VarInt 前缀数组；上船/下船/断线清空都发。 |
| S2C | move_vehicle | `58 = 0x3A` | P107：3×Double 位置 + Yaw/Pitch Float，**无速度字段、无 entity id**（三源核实；任务书旧描述已勘误）。 |
| C2S | move_vehicle / paddle_boat | `34 / 35` = `0x22 / 0x23` | P107：3×Double + Yaw/Pitch Float + OnGround Boolean / 2×Boolean；严格校验后安全忽略，载具位置由玩家移动包驱动。 |
| S2C | merchant_offers | `53 = 0x35` | P108：窗口 id + offers（买 1/买 2/可交易/uses/max_uses/XP/special_price/demand/price_multiplier + Trade Item = id VarInt + count VarInt + 组件数组）；uses/max_uses/xp/special_price/demand 为 i32 BE、倍率 f32 BE。 |
| C2S | select_trade | `52 = 0x34` | P108：VarInt 选择序号；校验价格/次数后扣料给货，失败 SystemChat 反馈。 |
| S2C | hurt_animation | `43 = 0x2B` | P109：entity VarInt + Yaw Float（wiki 26.3 + Pumpkin `CHurtAnimation`）。 |
| S2C | damage_event | `25 = 0x19` | P109：entity + source type + cause + direct + Prefixed Optional(Double×3)；无死亡 bool（双源均无）；cause/direct 写 `id+1`，0=无。damage type id 28=mob_attack / 34=player_attack 取自 `registry_19.bin`。 |
| S2C | reset_score | `80 = 0x50` | P110：String + Prefixed Optional String（None=清该玩家全部分数）；全服广播 + admin 删分端点。 |
| S2C | explode | `36 = 0x24` | P110：f64×3 + f32 半径 + f32 knockback + IdOr 音 + 空粒子池 + play_sound；全服广播 + admin 触发；无破坏方块列表/逐玩家 knockback。 |
| S2C | update_advancements 等 | — | P109 未新增；天气渐变仅服务端 state（0x27 二值 snap 不变），复杂粒子 item/vibration/trail 因双源 ID 冲突未实现（§20 之后仍列残留）。 |

### §22 第三波残留任务（P111–P115）包表增补（2026-12-11）

> P112（红石时序）/P114（喷溅药水）未新增包型：按钮按压走既有方块编辑路径、
> 喷溅落地反馈复用 P88 粒子/音效工厂。实现见 HANDOFF §5.88。

| 方向 | 包 | 777 ID | 本轮实现口径 |
|---|---|---|---|
| S2C | block_entity_data | `6 = 0x06` | P115：Position + VarInt type + NBT。箱子 type=1、陷阱箱 type=2 双源同得（Pumpkin 提取表 `blocks.json` 的 `block_entity_types[1]="chest"` + vanilla `BlockEntityTypes` 静态注册序 FURNACE→CHEST）；载荷为无名空 TAG_Compound `[0x0A,0x00]`（vanilla ChestBlockEntity 无 update packet/tag，**不塞 Items**）；开窗时排在 OpenScreen 之前、每半身一包。 |
| S2C | container_close | `17 = 0x11` | P115：破坏箱子半身时向全部含该坐标的观看者发关窗包并清 watching。注意同数值异方向：C2S `container_button_click = 17`（P113 附魔选行，button=行号）。 |
| S2C | open_screen（menu） | — | P115 双格箱用 `generic_9x6 = 5`（9x3 的 2 同双源链：jar 菜单注册序 + Pumpkin WindowType 枚举序），标题 "Large Chest"，54 槽（FIRST 0..=26 / SECOND 27..=53 / 背包镜像 54..=89），存储仍按单箱 27 槽键兼容。 |

### §23 第四波残留任务（P116–P119）包表增补（2026-12-11）

> P116 是后台端点（`/api/advancements`、mob-spawn villager 类别），无包面变化，不入此表。

| 方向 | 包 / 字段 | 777 ID | 本轮口径 |
|---|---|---|---|
| C2S | player_action 状态 `RELEASE_USE_ITEM` | 包 `41 = 0x29` | P117：状态序号 **6**（26.3 在 1 插入 CHANGE_DESTROY_DIRECTION 后全体 +1）。4 源：Pumpkin 版本映射、vanilla 26.3 反编译枚举序、mineflayer javap 对照、PacketEvents 版本映射；wiki 协议表旧值 5 已判定过期不采信。蓄饮 32 tick（wiki Consumption + vanilla `DEFAULT_CONSUME_SECONDS=1.6`）。 |
| S2C | container_set_data（附魔菜单 13） | `19 = 0x13` | P118：共 10 属性（Short 序）：0–2 三行 `costs`、3 enchantment seed、4–6 三行 clue（777 holder id）、7–9 三行 level clue（无则 -1）。wiki 26.3 协议表 + jar `EnchantmentMenu` 双源；开窗全量、点击/选行差分。与 P68 炉子进度同包不同菜单语义。 |
| S2C | level_particles（选项型） | `48 = 0x30` | P119 新增 15 型：geyser 7、geyser_base 8、geyser_poof 9、geyser_plume 10、dragon_breath 15、effect 23、entity_effect 28、tinted_leaves 46、sculk_charge 48、flash 52、instant_effect 56、item 57（客户端 `ItemStackTemplate` 序，非空 patch 拒绝整包）、vibration 58（打包 Position/实体源二选一）、trail 59、shriek 115。ID 以 Pumpkin 生成表为准（26.3 新增 poplar leaves 使 wiki 26.2 计数自 42 后差 3）。Explode（0x24）粒子池仍为空，元素布局已核（ParticleOptions+Float scaling+Float speed）待调用方。 |

### §24 第五波残留任务（P120–P123）包表增补（2026-12-12）

> 本波**无新增包型与包号**，全部复用既有包；下列为复用关系与新增的元数据/状态口径。

| 方向 | 包 | 777 ID | 本轮复用口径 |
|---|---|---|---|
| S2C | explode | `36 = 0x24` | P120 苦力怕引爆改走此包广播（P110 工厂、包布局未动，radius=3.0、爆心脚点+0.85）；弹坑逐格走既有 BlockUpdate，包内破坏列表仍为空。 |
| S2C | set_entity_data（flags 代偿） | `101 = 0x65` | P120 苦力怕引信闪烁：真 swell 元数据 index 未双源确认，用既有 flags bit0 以 150ms 相位翻转触发差分补发，不发明新布局。 |
| S2C | set_time | `115 = 0x73` | P122 自动循环：Join 直补当前 tick（advance=true）；ticker 在 %1200==0 / 入夜 13000 / 跨日界时全服同步。关开关时 Join 零包回退 P54。 |
| S2C | game_event | `39 = 0x27` | P122 天气渐变包序：切换只发 Begin/End（reason 1/2），其后每 10 tick 发变化侧 Rain/ThunderLevel（7/8，10 步到终态、终态不重发）；关渐变回 P79 三包 snap。 |
| S2C | add_entity / set_entity_data / remove_entities | `1 / 101 / 78` | P123 area_effect_cloud（type=3）：metadata 只发 index 8 半径（Float，3.0 起每 tick -0.005、施效再 -0.5）与 9 等待（Bool）；index 10 粒子省略走客户端默认（无双源药水色表不猜）。四源对照见代码头注。 |

### §25 第六波残留任务（P124–P127）包表增补（2026-12-12）

> 本波亦无新增包型；P124 明确**不发** `game_rule_values` 包（待双源）。下列为 damage
> type 与菜单的复用/钉版口径：

| 项 | 数值 | 口径 |
|---|---|---|
| damage_type `arrow` | `0`（注册表序，非包号） | P125：解析 `registry_19.bin` 的 damage_type 序，首条目即 arrow；同序 mob_attack=28 / player_attack=34 与 P109 双针一致互证。箭命中玩家 DamageEvent 用 source_type=arrow、cause=射手+1、direct=箭实体+1。 |
| 菜单 `anvil` | `8` | P127：jar `MenuType` 注册序 + Pumpkin **钉版 0.2.2+26.3** `WindowType` 枚举序双源一致。注意 Pumpkin master 已插入 Jukebox 会把 anvil 顶到 9，与 26.3/777 不符，代码钉版不用 master。窗口 id 为服务端分配（取首空位 10），非协议常量。 |
| 菜单 `generic_9x3`（末影箱复用） | `2` | P126：末影箱与普通箱同菜单（jar 链 + Pumpkin 枚举 + wiki Inventory 页三证），标题 "Ender Chest"，BE type=3（双源）。实体包复用：add/set_data/remove 无新增。 |

### §26 第七波残留任务（P128–P132）包表增补（2026-12-12）

> 本波亦无新增包型。P129 的 `UpdateMobEffect 0x87` / `RemoveMobEffect 0x4F` 对 mob
> 实体 id 的复用（施加/到期/新视者补发全量）沿 §20 布局，不另立新行；P128 拉弓复用
> P125 的 add_entity/move 实体通道。

| 方向 | 包 / 字段 | 777 ID | 本轮口径 |
|---|---|---|---|
| S2C | set_entity_data（creeper metadata） | `101 = 0x65` | P132：index 16 `swell_dir`（VarInt，只取 -1/1，膨胀进度客户端本地累加至 DEFAULT_MAX_SWELL=30）、17 `powered`（Boolean，确认但不发送）、18 `ignited`（Boolean，仅手动火石点火，本服恒 false）。Pumpkin/wiki/Azalea(mc26.3)/jar 常量四源一致；排在 MobEntityData（index16 baby Boolean）之后发送、后发者为准。 |
| S2C | move_vehicle | `58 = 0x3A` | P131 船浮力 Y 修正经此包扇出（给骑乘者本人 + known 视者），线格式仍为位置+旋转、无 entity id（P107 既有口径不变）。 |
