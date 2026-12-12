import { computed, onBeforeUnmount, onMounted, ref } from 'vue';
import { useMessage } from 'naive-ui';
import { ITEM_CAP, jget, jpost, matchQ } from './api.js';

const dashboardTemplate = `
  <div class="wrap">
    <div class="head">
      <h1>MC Admin 面板</h1>
      <n-tag type="warning" size="small" :bordered="false">只听本机 · 无鉴权 · 禁止暴露公网</n-tag>
      <span class="muted">26.3 / 777 · Vue 3 + Naive UI</span>
    </div>

    <n-card size="small" title="世界状态（5s 轮询）">
      <template #header-extra>
        <n-button size="tiny" :loading="saving" @click="saveNow">立即存档</n-button>
      </template>
      <pre class="kv">{{ worldText }}</pre>
      <div class="row">
        <span class="label">时间滑块</span>
        <n-slider v-model:value="timeTick" :min="0" :max="23999" :step="100" style="width: 220px" />
        <n-button size="tiny" @click="setCustomTime">应用时间</n-button>
        <span class="label">天气（P79 实包）</span>
        <n-select v-model:value="weatherPreset" :options="weatherOptions" size="tiny" style="width: 110px" />
        <n-button size="tiny" @click="setWeatherNow">应用天气</n-button>
      </div>
      <div class="row">
        <span class="label">广播队列</span><code>{{ world?.broadcast_queue ?? 0 }}</code>
        <span class="label">丢弃</span><code>{{ world?.broadcast_dropped ?? 0 }}</code>
        <span class="label">合并方块</span><code>{{ world?.merged_blocks ?? 0 }}</code>
        <span class="muted">A3 限流默认关：{{ world?.broadcast_throttle ? '开' : '关' }}</span>
      </div>
      <div v-if="saveMsg" class="muted">{{ saveMsg }}</div>
    </n-card>

    <n-card size="small" title="时间 / 天气（P54 A6 / P79 实包）">
      <n-alert type="info" :show-icon="false">
        set_time 0x73（Long + Bool）已验证；天气 game_event 0x27 真包
        （u8 reason + f32 BE：1 开始下雨 / 2 停雨 / 7 雨量 / 8 雷量，Pumpkin 源码确认），
        后台设置后全服广播，进服按当前天气直补。真机雨效目视回归待补跑。
      </n-alert>
      <div class="row">
        <span class="label">时刻 tick</span>
        <n-input-number v-model:value="timeTick" :min="0" :max="23999" size="small" style="width: 140px" />
        <n-button size="small" @click="setTimePreset('day')">设为白天</n-button>
        <n-button size="small" @click="setTimePreset('night')">设为夜晚</n-button>
        <n-button type="primary" size="small" @click="setCustomTime">自定义 tick</n-button>
        <span class="muted">{{ timeMsg }}</span>
      </div>
      <div class="row">
        <span class="label">天气</span>
        <n-select v-model:value="weatherPreset" :options="weatherOptions" size="small" style="width: 130px" />
        <span class="label">持续 tick</span>
        <n-input-number v-model:value="weatherDuration" :min="1" :max="23999" size="small" style="width: 140px" />
        <n-button size="small" @click="setWeatherNow">设置天气</n-button>
        <span class="muted">{{ weatherMsg }}</span>
      </div>
      <div class="row">
        <span class="muted">P110 渐变等级（仅服务端 state 展示，0x27 仍二值 snap）：</span>
        <code>{{ weatherLevelsText }}</code>
      </div>
      <div class="row">
        <span class="label">GET 状态</span>
        <n-button size="tiny" @click="refreshTimeWeatherGet">刷新 /api/time + /api/weather</n-button>
        <span class="muted">{{ timeWeatherGetMsg }}</span>
      </div>
      <pre class="kv">{{ timeWeatherGetText }}</pre>
    </n-card>

    <n-card size="small" title="存档运维（P54 A5）">
      <div class="row">
        <span class="label">journal seq</span><code>{{ world?.journal_seq ?? 0 }}</code>
        <span class="label">保留条数</span><code>{{ world?.journal_kept ?? 0 }}</code>
        <span class="label">最老 seq</span><code>{{ world?.oldest_kept ?? 0 }}</code>
        <span class="label">字节</span><code>{{ world?.journal_bytes ?? 0 }}</code>
      </div>
      <div class="row">
        <span class="label">保留窗口</span>
        <n-input-number v-model:value="journalKeep" :min="1" size="small" style="width: 140px" />
        <n-button size="small" :loading="trimming" @click="trimNow">裁剪 journal</n-button>
        <span class="muted">{{ journalMsg }}</span>
      </div>
      <div class="row">
        <span class="label">A3 限流</span>
        <n-select v-model:value="throttleEnabled" :options="boolOptions" size="small" style="width: 90px" />
        <span class="label">队列上限</span>
        <n-input-number v-model:value="throttleMax" :min="1" :max="65536" size="small" style="width: 130px" />
        <n-button size="small" @click="applyThrottle">应用（改包序需真机确认）</n-button>
        <span class="muted">{{ throttleMsg }}</span>
      </div>
    </n-card>

    <n-card size="small" title="在线玩家（2s 轮询）">
      <n-table :bordered="true" :single-line="false" size="small">
        <thead>
          <tr><th>conn</th><th>用户名</th><th>UUID</th><th>地址</th><th>位置</th><th>在线(s)</th><th>经验</th><th>生命/饥饿/饱和</th><th>模式</th><th>操作</th></tr>
        </thead>
        <tbody>
          <tr v-for="p in online" :key="p.conn_id">
            <td>{{ p.conn_id }}</td>
            <td>{{ p.username }}</td>
            <td :title="p.uuid || '—'"><code>{{ shortUuid(p) }}</code></td>
            <td>{{ p.addr }}</td>
            <td>{{ fmtPos(p.pos) }}</td>
            <td>{{ p.online_secs }}</td>
            <td>{{ p.xp ?? 0 }}</td>
            <td>{{ fmtSurvival(p) }}</td>
            <td>
              <n-select :value="p.gamemode || 'survival'" :options="gamemodeOptions" size="tiny"
                        style="width: 100px" :loading="modeBusy === p.conn_id"
                        @update:value="v => setMode(p, v)" />
            </td>
            <td><n-button size="tiny" type="error" secondary @click="kick(p)">踢人</n-button></td>
          </tr>
          <tr v-if="!online.length"><td colspan="10" class="muted">当前无在线玩家</td></tr>
        </tbody>
      </n-table>
      <template #footer>
        <span class="muted">在线 {{ online.length }} 人；模式和附魔改后即落盘，重连后仍生效。下方发放/查看背包的玩家列表取自这里。</span>
      </template>
    </n-card>

    <n-card size="small" title="经验发放（P53）">
      <div class="row">
        <span class="label">玩家</span>
        <n-select v-model:value="xpUser" :options="userOptions" filterable clearable
                  placeholder="选择在线玩家" size="small" style="width: 220px" />
        <span class="label">经验值</span>
        <n-input-number v-model:value="xpAmount" :min="1" :max="2147483647" size="small" style="width: 160px" />
        <n-button type="primary" size="small" :disabled="!xpUser" @click="grantXp">发放经验</n-button>
        <span class="muted">{{ xpMsg }}</span>
      </div>
    </n-card>

    <n-card size="small" title="生存状态（P53，只读 + 调试）">
      <n-table :bordered="true" :single-line="false" size="small">
        <thead><tr><th>玩家</th><th>生命</th><th>饥饿</th><th>饱和</th><th>疲劳</th></tr></thead>
        <tbody>
          <tr v-for="p in online" :key="'surv-' + p.conn_id">
            <td>{{ p.username }}</td>
            <td>{{ p.health ?? 20 }}</td><td>{{ p.food ?? 20 }}</td>
            <td>{{ p.saturation ?? 5 }}</td><td>{{ fmtNum(p.exhaustion) }}</td>
          </tr>
          <tr v-if="!online.length"><td colspan="5" class="muted">当前无在线玩家</td></tr>
        </tbody>
      </n-table>
      <div class="row">
        <span class="label">调试</span>
        <n-select v-model:value="foodUser" :options="userOptions" filterable clearable
                  placeholder="选择在线玩家" size="small" style="width: 200px" />
        <span class="label">饥饿</span>
        <n-input-number v-model:value="foodValue" :min="0" :max="20" size="small" style="width: 120px" />
        <span class="label">饱和</span>
        <n-input-number v-model:value="satValue" :min="0" :max="5" :step="0.5" size="small" style="width: 120px" />
        <n-button size="small" :disabled="!foodUser" @click="setFood">设置</n-button>
        <span class="muted">{{ foodMsg }}</span>
      </div>
    </n-card>

    <n-card size="small" title="统计（P53，仅服务端本地累积）">
      <div class="row">
        <span class="label">玩家</span>
        <n-select v-model:value="statUser" :options="userOptions" filterable clearable
                  placeholder="选择在线玩家" size="small" style="width: 220px" />
        <span class="label">起</span><n-input v-model:value="statFrom" placeholder="YYYY-MM-DD" size="small" style="width: 140px" />
        <span class="label">止</span><n-input v-model:value="statTo" placeholder="YYYY-MM-DD" size="small" style="width: 140px" />
        <n-button size="small" :disabled="!statUser" @click="loadStats">查询</n-button>
        <span class="muted">{{ statMsg }}</span>
      </div>
      <n-table :bordered="true" :single-line="false" size="small">
        <thead><tr><th>统计项</th><th>stat_id</th><th>日期(天)</th><th>次数</th></tr></thead>
        <tbody>
          <tr v-for="r in statRows" :key="r.stat_id + '-' + r.day">
            <td>{{ r.stat }}</td><td>{{ r.stat_id }}</td><td>{{ r.day }}</td><td>{{ r.count }}</td>
          </tr>
          <tr v-if="!statRows.length"><td colspan="4" class="muted">尚无统计记录（不推送客户端）</td></tr>
        </tbody>
      </n-table>
    </n-card>

    <n-card size="small" title="成就进度（P103 只读 / P116）">
      <n-alert type="info" :show-icon="false">
        只读查询，真相源为 redb <code>advancements</code> 表 / 进程内存镜像（同 Join 下发的那份）；
        离线玩家只要有落盘记录也可查。定义总数恒为 P103 静态表；
        legacy 无 redb 时进度只在内存、重启即丢（见响应 storage_mode）。未知玩家 400 not found。
      </n-alert>
      <div class="row">
        <span class="label">玩家文本</span>
        <n-input v-model:value="advText" placeholder="username 或 uuid（离线也可填）" clearable size="small" style="width: 240px" @keyup.enter="loadAdvancements" />
        <span class="label">或在线玩家</span>
        <n-select v-model:value="advUser" :options="userOptions" filterable clearable
                  placeholder="选择在线玩家" size="small" style="width: 200px" />
        <n-button size="small" :disabled="!advText && !advUser" @click="loadAdvancements">查询</n-button>
        <n-button size="tiny" @click="loadAdvancementSummary">只看定义总数</n-button>
        <span class="muted">{{ advMsg }}</span>
      </div>
      <div class="row">
        <span class="label">定义总数</span><code>{{ advData?.definition_count ?? '—' }}</code>
        <span class="label">可见树</span><code>{{ advData?.visible_count ?? '—' }}</code>
        <span class="label">有进度</span><code>{{ advData?.progressed_count ?? '—' }}</code>
        <span class="label">已解锁(done)</span><code>{{ advData?.unlocked_count ?? '—' }}</code>
        <span class="label">已授 criterion</span><code>{{ advData?.criteria_granted ?? '—' }}</code>
        <span class="label">存储</span><code>{{ advData?.storage_mode || '—' }}</code>
        <span class="label">在线</span><code>{{ advData ? (advData.online ? '是' : '否') : '—' }}</code>
      </div>
      <n-table :bordered="true" :single-line="false" size="small">
        <thead><tr><th>成就 id</th><th>父级</th><th>类型</th><th>完成</th><th>criterion 进度</th><th>明细（name@date_ms）</th></tr></thead>
        <tbody>
          <tr v-for="a in advRows" :key="a.id">
            <td>{{ a.id }}</td>
            <td>{{ a.parent || '—' }}</td>
            <td>{{ a.visible ? (a.frame || '可见') : '隐藏' }}</td>
            <td>{{ a.done ? '是' : '否' }}</td>
            <td>{{ a.criteria_done }} / {{ a.criteria_total }}</td>
            <td>{{ fmtAdvCriteria(a) }}</td>
          </tr>
          <tr v-if="!advRows.length"><td colspan="6" class="muted">尚无已查询的成就进度（在上方选玩家后点查询；无参数查询只看定义总数）</td></tr>
        </tbody>
      </n-table>
      <template #footer><span class="muted">GET /api/advancements（只读）：无参 = 定义总数；?uuid= / ?username= / ?identity= 查单个玩家；未知 400 not found。redb 旧库无 advancements 表按零进度处理。</span></template>
    </n-card>

    <n-card size="small" title="发放物品">
      <div class="row">
        <span class="label">玩家</span>
        <n-select v-model:value="giveUser" :options="userOptions" filterable clearable
                  placeholder="选择在线玩家" size="small" style="width: 220px" />
        <span class="label">数量(1-640)</span>
        <n-input-number v-model:value="giveCount" :min="1" :max="640" size="small" style="width: 140px" />
      </div>
      <div class="row">
        <span class="label">分类</span>
        <n-select v-model:value="giveCat" :options="categoryOptions" size="small" style="width: 170px" />
        <span class="label">搜索</span>
        <n-input v-model:value="giveQuery" placeholder="中文名/注册名/id" clearable size="small" style="width: 240px" />
        <span class="muted">{{ giveHint }}</span>
      </div>
      <div class="item-grid">
        <div v-for="it in visibleItems" :key="it.id" class="item-cell"
             :class="{ selected: it.name === selectedItem }" @click="selectedItem = it.name">
          <div>{{ it.name_zh }}</div>
          <small>{{ it.name }} #{{ it.id }}</small>
        </div>
      </div>
      <div class="row">
        <span class="label">已选</span><code>{{ selectedItem }}</code>
        <n-button type="primary" size="small" :disabled="!giveUser" @click="giveItem">发放</n-button>
        <span class="muted">{{ giveMsg }}</span>
      </div>
    </n-card>

    <n-card size="small" title="查看背包">
      <div class="row">
        <span class="label">玩家</span>
        <n-select v-model:value="invUser" :options="userOptions" filterable clearable
                  placeholder="选择在线玩家" size="small" style="width: 220px" />
        <span class="label">分类</span>
        <n-select v-model:value="invCat" :options="categoryOptions" size="small" style="width: 170px" />
        <span class="label">关键词</span>
        <n-input v-model:value="invQuery" placeholder="中文名/注册名" clearable size="small" style="width: 200px" />
        <n-button size="small" :disabled="!invUser" @click="showInv">查询</n-button>
      </div>
      <div class="item-grid">
        <div v-for="s in invSlots" :key="'s' + s.slot" class="item-cell">
          <div>{{ s.name_zh }} ×{{ s.count }}</div>
          <small>[{{ s.slot }}] {{ s.name }}</small>
        </div>
        <div v-for="n in invEmptySlots" :key="'e' + n" class="item-cell empty">[{{ n }}] 空</div>
      </div>
      <template #footer><span class="muted">{{ invHint }}</span></template>
    </n-card>

    <n-card size="small" title="工具等级 / 精准采集 / 时运（P47）">
      <n-alert type="info" :show-icon="false">
        挖掘按手持镐档位判定（木/石/铜/铁/钻石/下界合金），档位不足仍破坏但零掉落；
        时运给矿石确定性额外掉落，精准采集掉方块自身物品（无对应物品则回退原掉落）。
        MVP：无耐久/挖掘速度；附魔为连接级服务端开关，不解析 Slot data component。
      </n-alert>
      <div class="row">
        <span class="label">档位</span>
        <n-select v-model:value="toolTier" :options="tierOptions" size="small" style="width: 130px" />
        <span class="label">镐子</span>
        <n-select v-model:value="selectedTool" :options="toolOptions" filterable size="small" style="width: 240px" />
        <span class="label">玩家</span>
        <n-select v-model:value="toolUser" :options="userOptions" filterable clearable
                  placeholder="选择在线玩家" size="small" style="width: 200px" />
        <span class="label">附魔</span>
        <n-select v-model:value="toolEnchant" :options="enchantOptions" size="small" style="width: 130px" />
        <n-button type="primary" size="small" :disabled="!toolUser || !selectedTool" @click="giveTool">发放</n-button>
        <n-button size="small" :disabled="!toolUser" @click="applyToolEnchant">设置附魔</n-button>
        <span class="muted">{{ toolMsg }}</span>
      </div>
      <n-alert type="info" :show-icon="false" style="margin-top:8px">
        P106 真附魔：右键附魔台开窗 13，放工具 + 青金石取回带 enchantments 组件的工具；
        此处直接给背包槽写组件。优先级：物品真组件 &gt; 连接级调试开关（仅回退）。
        保护/耐久仅展示无玩法；书架加成未实现。
      </n-alert>
      <div class="row">
        <span class="label">玩家</span>
        <n-select v-model:value="realEnchantUser" :options="userOptions" filterable clearable
                  placeholder="选择在线玩家" size="small" style="width: 200px" />
        <span class="label">背包槽</span>
        <n-input-number v-model:value="realEnchantSlot" :min="0" :max="45" size="small" style="width: 100px" />
        <span class="label">附魔</span>
        <n-select v-model:value="realEnchantKind" :options="realEnchantOptions" size="small" style="width: 160px" />
        <span class="label">等级</span>
        <n-input-number v-model:value="realEnchantLevel" :min="1" :max="4" size="small" style="width: 90px" />
        <n-button size="small" :disabled="!realEnchantUser" @click="applyRealEnchant">写入组件</n-button>
        <span class="muted">{{ realEnchantMsg }}</span>
      </div>
      <n-table :bordered="true" :single-line="false" size="small">
        <thead><tr><th>方块</th><th>block_id</th><th>所需档位</th><th>掉落物品</th><th>时运</th></tr></thead>
        <tbody>
          <tr v-for="b in toolBlocks" :key="b.block_id">
            <td>{{ b.block }}</td><td>{{ b.block_id }}</td><td>{{ b.tier_name }}</td>
            <td>{{ b.item }} #{{ b.item_id }}</td><td>{{ b.fortune ? '是' : '否' }}</td>
          </tr>
        </tbody>
      </n-table>
    </n-card>

    <n-card size="small" title="工具耐久 / 修理（P105）">
      <n-alert type="info" :show-icon="false">
        每次成功挖掘扣 1 点耐久（工具上限取自 26.3 客户端全量表），耗尽即消失；
        挖速门槛以客户端方块硬度 + 项目档位速度系数估算，徒手/非工具仍走现行规则。
      </n-alert>
      <div class="row">
        <span class="label">玩家</span>
        <n-select v-model:value="toolUser" :options="userOptions" filterable clearable
                  placeholder="选择在线玩家" size="small" style="width: 200px" />
        <span class="label">背包槽</span>
        <n-input-number v-model:value="repairSlot" :min="0" :max="45" size="small" style="width: 100px" />
        <n-button type="primary" size="small" :disabled="!toolUser" @click="repairTool">修满耐久</n-button>
        <span class="muted">{{ repairMsg }}</span>
      </div>
      <n-table :bordered="true" :single-line="false" size="small">
        <thead><tr><th>玩家</th><th>槽</th><th>物品</th><th>当前耐久</th><th>最大耐久</th></tr></thead>
        <tbody>
          <tr v-for="d in durabilityRows" :key="d.conn_id">
            <td>{{ d.username }}</td><td>{{ d.slot }}</td>
            <td>{{ d.item }} #{{ d.item_id }}</td>
            <td>{{ d.damage }}</td><td>{{ d.max_damage }}</td>
          </tr>
          <tr v-if="!durabilityRows.length"><td colspan="5" class="muted">当前无手持可损耗工具的在线玩家</td></tr>
        </tbody>
      </n-table>
      <template #footer><span class="muted">读 /api/tools.durability；修满走 POST /api/repair（落盘 + 全量背包单播），槽号为背包索引 0..45（快捷栏 36..45）。</span></template>
    </n-card>

    <n-card size="small" title="配方浏览（P47，2×2 / 3×3 共用 283 条）">
      <div class="row">
        <span class="label">分类</span>
        <n-select v-model:value="recipeCat" :options="recipeCatOptions" size="small" style="width: 160px" />
        <span class="label">搜索</span>
        <n-input v-model:value="recipeQuery" placeholder="配方名/物品名/id" clearable size="small" style="width: 240px" />
        <span class="muted">{{ recipeHint }}</span>
      </div>
      <div class="item-grid">
        <div v-for="r in visibleRecipes" :key="r.name" class="item-cell" @click="selectedRecipe = r.name"
             :class="{ selected: r.name === selectedRecipe }">
          <div>{{ r.result.name }} ×{{ r.result.count }}</div>
          <small>{{ r.name }} · {{ r.category }}</small>
        </div>
      </div>
      <template #footer><span class="muted">{{ selectedRecipeDetail }}</span></template>
    </n-card>

    <n-card size="small" title="工作台会话（落盘恒开 / GUI 常开）">
      <div class="row">
        <span class="label">落盘</span>
        <n-tag :type="craft9?.persist_enabled ? 'success' : 'default'" size="small" :bordered="false">
          {{ craft9?.persist_enabled ? '已启用' : '未启用' }}
        </n-tag>
        <span class="label">GUI</span>
        <n-tag type="success" size="small" :bordered="false">常开（右键工作台即开）</n-tag>
      </div>
      <div class="row">
        <span class="label">清空会话</span>
        <n-select v-model:value="craftClearUser" :options="userOptions" filterable clearable
                  placeholder="选择会话 owner" size="small" style="width: 220px" />
        <n-button size="tiny" type="error" secondary :disabled="!craftClearUser" @click="clearCraft9">清空</n-button>
        <span class="muted">{{ craftMsg }}</span>
      </div>
      <pre class="kv">{{ craft9Text }}</pre>
      <template #footer><span class="muted">断线写 redb block_entities 表，重进 Join 恢复；不发 0x06，不改包流。快照含 persisted/owner/last_saved/screen_open。</span></template>
    </n-card>

    <n-card size="small" title="生物（P102 被动 / P109 敌对 / P116 村民）">
      <div class="row">
        <span class="label">类型</span>
        <n-select v-model:value="mobType" :options="mobTypeOptions" size="small" style="width: 150px" />
        <span class="label">类别</span>
        <n-select v-model:value="mobCategory" :options="mobCategoryOptions" size="small" style="width: 120px" />
        <span class="label">靠近玩家</span>
        <n-select v-model:value="mobNear" :options="userOptions" filterable clearable
                  placeholder="缺省=出生点" size="small" style="width: 200px" />
        <n-button size="small" type="primary" :loading="mobBusy" @click="spawnMob">生成</n-button>
        <n-button size="tiny" @click="killAllMobs">清空生物</n-button>
        <span class="muted">{{ mobMsg }}</span>
      </div>
      <pre class="kv">{{ mobText }}</pre>
      <template #footer><span class="muted">敌对需 category=hostile、村民需 category=villager（P116，与被动同形状，POST /api/mob-spawn {type,category="villager"}）；村民生成入池后出现在下方交易卡，可开交易窗。AI/攻击受 NetConfig 开关控制，库默认关、生产开。</span></template>
    </n-card>

    <n-card size="small" title="载具（P107）">
      <div class="row">
        <span class="label">开关</span>
        <n-tag :type="vehicles?.enabled ? 'success' : 'default'" size="small" :bordered="false">
          {{ vehicles?.enabled ? '已启用' : '未启用' }}
        </n-tag>
        <span class="label">计数</span><code>{{ vehicles?.count ?? 0 }}</code>
        <span class="label">待落子</span><code>{{ vehicles?.pending ?? 0 }}</code>
        <n-button size="tiny" @click="refreshVehicles">刷新</n-button>
        <span class="muted">{{ vehicleMsg }}</span>
      </div>
      <div class="row">
        <span class="label">类型</span>
        <n-select v-model:value="vehicleType" :options="vehicleTypeOptions" size="small" style="width: 150px" />
        <span class="label">指定坐标</span>
        <n-select v-model:value="vehicleUsePos" :options="boolOptions" size="small" style="width: 90px" />
        <span class="label">x/y/z</span>
        <n-input-number v-model:value="vehicleX" size="small" style="width: 90px" />
        <n-input-number v-model:value="vehicleY" size="small" style="width: 90px" />
        <n-input-number v-model:value="vehicleZ" size="small" style="width: 90px" />
        <n-button type="primary" size="small" :loading="vehicleBusy" @click="spawnVehicle">生成载具</n-button>
      </div>
      <n-table :bordered="true" :single-line="false" size="small">
        <thead><tr><th>id</th><th>类型</th><th>entity_type_id</th><th>位置</th><th>yaw</th><th>pitch</th><th>乘客 conn</th></tr></thead>
        <tbody>
          <tr v-for="v in vehicleRows" :key="v.id">
            <td>{{ v.id }}</td><td>{{ v.type }}</td><td>{{ v.entity_type_id }}</td>
            <td>{{ fmtPos(v.pos) }}</td><td>{{ fmtNum(v.yaw) }}</td><td>{{ fmtNum(v.pitch) }}</td>
            <td>{{ v.passenger ?? '—' }}</td>
          </tr>
          <tr v-if="!vehicleRows.length"><td colspan="7" class="muted">当前无载具（生成只入队，ticker 落子后出现在这里）</td></tr>
        </tbody>
      </n-table>
      <template #footer><span class="muted">GET /api/vehicles（5s 轮询）+ POST /api/vehicle-spawn {type, pos?}；boat 映射 oak_boat，缺省出生点旁；开关关时生成 400、列表 enabled=false。</span></template>
    </n-card>

    <n-card size="small" title="交易（P108 村民）">
      <div class="row">
        <span class="label">开关</span>
        <n-tag :type="trades?.enabled ? 'success' : 'default'" size="small" :bordered="false">
          {{ trades?.enabled ? '已启用' : '未启用' }}
        </n-tag>
        <span class="label">window</span><code>{{ trades?.window_id ?? '—' }}</code>
        <span class="label">menu_type</span><code>{{ trades?.menu_type ?? '—' }}</code>
        <n-button size="tiny" @click="refreshTrades">刷新</n-button>
        <span class="muted">{{ tradeMsg }}</span>
      </div>
      <div class="row">
        <span class="label">玩家（username）</span>
        <n-select v-model:value="tradeUser" :options="usernameOptions" filterable clearable
                  placeholder="选择在线玩家" size="small" style="width: 200px" />
        <span class="label">村民</span>
        <n-select v-model:value="tradeVillager" :options="villagerOptions" filterable clearable
                  placeholder="选择村民 entity_id" size="small" style="width: 220px" />
        <n-button type="primary" size="small" :disabled="!tradeUser || tradeVillager === null" @click="openTrade">开交易窗</n-button>
      </div>
      <n-table :bordered="true" :single-line="false" size="small">
        <thead><tr><th>村民 id</th><th>自定义名</th><th>报价 #</th><th>成本 A</th><th>成本 B</th><th>产出</th><th>uses/max</th><th>库存</th><th>缺货</th><th>villager_xp</th></tr></thead>
        <tbody>
          <tr v-for="r in tradeRows" :key="r.villager_id + '-' + r.index">
            <td>{{ r.villager_id }}</td><td>{{ r.custom_name || '—' }}</td><td>{{ r.index }}</td>
            <td>{{ fmtItemRef(r.cost_a) }}</td>
            <td>{{ r.cost_b ? fmtItemRef(r.cost_b) : '—' }}</td>
            <td>{{ fmtItemRef(r.output) }}</td>
            <td>{{ r.uses }} / {{ r.max_uses }}</td><td>{{ r.stock }}</td>
            <td>{{ r.out_of_stock ? '是' : '否' }}</td><td>{{ r.xp }}</td>
          </tr>
          <tr v-if="!tradeRows.length"><td colspan="10" class="muted">当前无村民（池内无 villager 实体时报价为空）</td></tr>
        </tbody>
      </n-table>
      <template #footer><span class="muted">GET /api/trades（5s 轮询；无 ok 字段，enabled 在顶层）+ POST /api/trade-open {username, entity_id}（只入队开窗；需要在线 username，不是 UUID）。若下拉为空，用上方生物卡以 category=villager 生成村民（P116）。</span></template>
    </n-card>

    <n-card size="small" title="红石（P101，只读）">
      <div class="row">
        <span class="label">通电格</span><code>{{ redstone?.powered_count ?? 0 }}</code>
        <span class="label">样本上限</span><code>{{ redstone?.sample_limit ?? 0 }}</code>
        <n-button size="tiny" @click="refreshRedstone">刷新</n-button>
        <span class="muted">{{ redstoneMsg }}</span>
      </div>
      <n-table :bordered="true" :single-line="false" size="small">
        <thead><tr><th>位置 pos</th><th>signal</th><th>block_id</th></tr></thead>
        <tbody>
          <tr v-for="(s, i) in redstoneRows" :key="i">
            <td>{{ fmtPos(s.pos) }}</td><td>{{ s.signal }}</td><td>{{ s.block_id }}</td>
          </tr>
          <tr v-if="!redstoneRows.length"><td colspan="3" class="muted">当前无通电红石格样本</td></tr>
        </tbody>
      </n-table>
      <template #footer><span class="muted">GET /api/redstone（5s 轮询，只读，无 POST）：powered_count + 按坐标序前 N 个样本。</span></template>
    </n-card>

    <n-card size="small" title="药水效果（P94）">
      <div class="row">
        <span class="label">玩家</span>
        <n-select v-model:value="effectUser" :options="userOptions" filterable clearable
                  placeholder="选择在线玩家" size="small" style="width: 200px" />
        <span class="label">效果</span>
        <n-input v-model:value="effectName" placeholder="minecraft:speed / speed / 数字 id" size="small" style="width: 200px" />
        <span class="label">时长 tick</span>
        <n-input-number v-model:value="effectDuration" :min="-1" :max="72000" size="small" style="width: 120px" />
        <span class="label">等级 amplifier</span>
        <n-input-number v-model:value="effectAmplifier" :min="0" :max="255" size="small" style="width: 110px" />
        <n-button type="primary" size="small" :disabled="!effectUser" @click="applyEffect">施加</n-button>
      </div>
      <div class="row">
        <span class="label">清除（留空清全部）</span>
        <n-input v-model:value="effectClearName" placeholder="留空=全部" size="small" style="width: 200px" />
        <n-button size="small" type="error" secondary :disabled="!effectUser" @click="clearEffect">清除效果</n-button>
        <span class="muted">{{ effectMsg }}</span>
      </div>
      <n-table :bordered="true" :single-line="false" size="small">
        <thead><tr><th>玩家</th><th>效果</th><th>effect_id</th><th>amplifier</th><th>duration</th><th>剩余</th><th>flags</th></tr></thead>
        <tbody>
          <tr v-for="r in effectRows" :key="r.conn_id + '-' + r.effect_id">
            <td>{{ r.username }}</td><td>{{ r.effect }}</td><td>{{ r.effect_id }}</td>
            <td>{{ r.amplifier }}</td><td>{{ r.duration_ticks }}</td><td>{{ r.remaining_ticks }}</td><td>{{ r.flags }}</td>
          </tr>
          <tr v-if="!effectRows.length"><td colspan="7" class="muted">在线玩家当前无活跃药水效果</td></tr>
        </tbody>
      </n-table>
      <template #footer><span class="muted">GET /api/effects（5s 轮询）+ POST /api/effect {uuid, effect, duration_ticks?, amplifier?} + POST /api/effect-clear {uuid, effect?}；时长缺省 3600、-1 为无限。</span></template>
    </n-card>

    <n-card size="small" title="广播 / 聊天日志（P78 / P97）">
      <n-alert type="info" :show-icon="false">
        SystemChat 全服广播：纯文本 ≤256 字符，overlay=true 为快捷栏；服务端默认 1000ms 节流，过快返回 429。
        /api/say 与 /api/broadcast 共用同一 handler（别名）。
      </n-alert>
      <div class="row">
        <span class="label">文本</span>
        <n-input v-model:value="sayText" placeholder="广播文本（≤256 字符）" clearable size="small" style="width: 320px" />
        <span class="label">overlay</span>
        <n-select v-model:value="sayOverlay" :options="boolOptions" size="small" style="width: 90px" />
        <n-button type="primary" size="small" :disabled="!sayText" @click="sendSay('/api/say')">发送 /api/say</n-button>
        <n-button size="small" :disabled="!sayText" @click="sendSay('/api/broadcast')">发送 /api/broadcast</n-button>
        <span class="muted">{{ sayMsg }}</span>
      </div>
      <div class="row">
        <span class="label">聊天日志</span>
        <n-button size="tiny" @click="refreshChatlog">刷新</n-button>
        <span class="muted">{{ chatlogMsg }}</span>
      </div>
      <n-table :bordered="true" :single-line="false" size="small">
        <thead><tr><th>ts_ms</th><th>发送者</th><th>来源</th><th>文本</th></tr></thead>
        <tbody>
          <tr v-for="(m, i) in chatlogRows" :key="i">
            <td>{{ m.ts_ms }}</td><td>{{ m.sender }}</td><td>{{ m.source }}</td><td>{{ m.text }}</td>
          </tr>
          <tr v-if="!chatlogRows.length"><td colspan="4" class="muted">聊天日志为空</td></tr>
        </tbody>
      </n-table>
      <template #footer><span class="muted">GET /api/chatlog（5s 轮询，老→新）；/api/say 成功后以 sender=server、source=say 入日志。</span></template>
    </n-card>

    <n-card size="small" title="Tab / 队伍（P85）">
      <div class="row">
        <span class="label">在线</span><code>{{ tabInfo?.online ?? online.length }}</code>
        <n-button size="tiny" @click="loadTab">读取 /api/tab</n-button>
        <span class="muted">{{ tabMsg }}</span>
      </div>
      <div class="row">
        <span class="label">header</span>
        <n-input v-model:value="tabHeader" placeholder="{online} 将替换为在线数" size="small" style="width: 280px" />
        <span class="label">footer</span>
        <n-input v-model:value="tabFooter" placeholder="{online} 将替换为在线数" size="small" style="width: 280px" />
        <n-button type="primary" size="small" @click="saveTab">保存并重发</n-button>
      </div>
      <n-table :bordered="true" :single-line="false" size="small">
        <thead><tr><th>队伍</th><th>显示名</th><th>前缀</th><th>后缀</th><th>不可见名牌</th><th>碰撞</th><th>颜色</th><th>flags</th><th>成员</th></tr></thead>
        <tbody>
          <tr v-for="t in teamRows" :key="t.name">
            <td>{{ t.name }}</td><td>{{ t.display_name }}</td><td>{{ t.prefix || '—' }}</td><td>{{ t.suffix || '—' }}</td>
            <td>{{ t.nametag_visibility }}</td><td>{{ t.collision_rule }}</td><td>{{ t.color ?? '—' }}</td>
            <td>{{ t.friendly_flags }}</td><td>{{ (t.members || []).join(', ') || '—' }}</td>
          </tr>
          <tr v-if="!teamRows.length"><td colspan="9" class="muted">暂无队伍快照</td></tr>
        </tbody>
      </n-table>
      <div class="row">
        <span class="label">新队伍</span>
        <n-input v-model:value="teamName" placeholder="name（1..16）" size="small" style="width: 130px" />
        <n-input v-model:value="teamDisplay" placeholder="display_name（留空用队名）" size="small" style="width: 170px" />
        <n-input v-model:value="teamPrefix" placeholder="prefix" size="small" style="width: 110px" />
        <n-input v-model:value="teamSuffix" placeholder="suffix" size="small" style="width: 110px" />
        <n-input v-model:value="teamMembersText" placeholder="初始成员逗号分隔（可空）" size="small" style="width: 200px" />
        <n-button size="small" type="primary" :disabled="!teamName" @click="createTeam">建队</n-button>
        <n-button size="tiny" @click="refreshTeams">刷新队伍</n-button>
      </div>
      <div class="row">
        <span class="label">成员增减</span>
        <n-select v-model:value="teamMemberTeam" :options="teamOptions" filterable clearable placeholder="选择队伍" size="small" style="width: 160px" />
        <n-input v-model:value="teamMemberPlayer" placeholder="玩家名" size="small" style="width: 150px" />
        <n-select v-model:value="teamMemberAction" :options="teamActionOptions" size="small" style="width: 110px" />
        <n-button size="small" :disabled="!teamMemberTeam || !teamMemberPlayer" @click="changeTeamMember">应用</n-button>
        <span class="muted">{{ teamMsg }}</span>
      </div>
      <template #footer><span class="muted">GET|POST /api/tab、GET|POST /api/teams（可见性/碰撞缺省 always、color 缺省省略）、POST /api/teams/members {team, player, action=add|remove}。</span></template>
    </n-card>

    <n-card size="small" title="记分板（P86）">
      <div class="row">
        <span class="label">榜数</span><code>{{ scoreboard?.count ?? 0 }}</code>
        <n-button size="tiny" @click="refreshScoreboard">刷新</n-button>
        <span class="muted">{{ scoreboardMsg }}</span>
      </div>
      <n-table :bordered="true" :single-line="false" size="small">
        <thead><tr><th>榜 name</th><th>显示名</th><th>render_type</th><th>分数 player=value</th></tr></thead>
        <tbody>
          <tr v-for="o in objectiveRows" :key="o.name">
            <td>{{ o.name }}</td><td>{{ o.display_name }}</td><td>{{ o.render_type }}</td>
            <td>{{ fmtScores(o.scores) }}</td>
          </tr>
          <tr v-if="!objectiveRows.length"><td colspan="4" class="muted">暂无记分板榜</td></tr>
        </tbody>
      </n-table>
      <div class="row">
        <span class="label">槽位 displays</span>
        <code v-for="d in displayRows" :key="d.slot" style="margin-right:8px">{{ d.slot }}: {{ d.objective || '（空）' }}</code>
        <span v-if="!displayRows.length" class="muted">无</span>
      </div>
      <div class="row">
        <span class="label">新榜</span>
        <n-input v-model:value="sbName" placeholder="name（1..16）" size="small" style="width: 130px" />
        <n-input v-model:value="sbDisplay" placeholder="display_name（留空用 name）" size="small" style="width: 180px" />
        <n-select v-model:value="sbRender" :options="renderOptions" size="small" style="width: 120px" />
        <n-button size="small" type="primary" :disabled="!sbName" @click="createObjective">建榜</n-button>
        <span class="label">删榜</span>
        <n-input v-model:value="sbRemoveName" placeholder="name" size="small" style="width: 130px" />
        <n-button size="small" type="error" secondary :disabled="!sbRemoveName" @click="removeObjective">删榜</n-button>
      </div>
      <div class="row">
        <span class="label">设槽</span>
        <n-input-number v-model:value="sbSlot" :min="0" :max="18" size="small" style="width: 90px" />
        <n-input v-model:value="sbDisplayObjective" placeholder="objective（留空清槽）" size="small" style="width: 180px" />
        <n-button size="small" @click="setDisplay">设槽</n-button>
        <span class="label">分数</span>
        <n-input v-model:value="sbScoreObjective" placeholder="objective" size="small" style="width: 130px" />
        <n-input v-model:value="sbScorePlayer" placeholder="player" size="small" style="width: 130px" />
        <n-input-number v-model:value="sbScoreValue" size="small" style="width: 110px" />
        <n-button size="small" type="primary" @click="setScore">设分</n-button>
      </div>
      <template #footer><span class="muted">GET /api/scoreboard + POST /api/scoreboard/objectives、/api/scoreboard/objectives/remove、/api/scoreboard/display、/api/scoreboard/scores；删分见下方 P110 卡（/api/scoreboard/scores/reset）。</span></template>
    </n-card>

    <n-card size="small" title="音效 / 粒子（P88）">
      <div class="row">
        <span class="label">音效名</span>
        <n-input v-model:value="soundName" placeholder="minecraft:entity.player.levelup 或数字 id" size="small" style="width: 280px" />
        <span class="label">category</span>
        <n-input-number v-model:value="soundCategory" :min="0" :max="10" size="small" style="width: 90px" />
        <span class="label">volume</span>
        <n-input-number v-model:value="soundVolume" :min="0" :step="0.1" size="small" style="width: 90px" />
        <span class="label">pitch</span>
        <n-input-number v-model:value="soundPitch" :min="0" :step="0.1" size="small" style="width: 90px" />
      </div>
      <div class="row">
        <span class="label">音效坐标 x/y/z</span>
        <n-input-number v-model:value="soundX" size="small" style="width: 90px" />
        <n-input-number v-model:value="soundY" size="small" style="width: 90px" />
        <n-input-number v-model:value="soundZ" size="small" style="width: 90px" />
        <n-button size="small" type="primary" :disabled="!soundName" @click="playSound">播放音效</n-button>
        <span class="muted">{{ soundMsg }}</span>
      </div>
      <div class="row">
        <span class="label">粒子 id</span>
        <n-input-number v-model:value="particleId" :min="0" size="small" style="width: 110px" />
        <span class="label">坐标 x/y/z</span>
        <n-input-number v-model:value="particleX" size="small" style="width: 90px" />
        <n-input-number v-model:value="particleY" size="small" style="width: 90px" />
        <n-input-number v-model:value="particleZ" size="small" style="width: 90px" />
        <span class="label">count</span>
        <n-input-number v-model:value="particleCount" :min="1" :max="1000" size="small" style="width: 90px" />
      </div>
      <div class="row">
        <span class="label">可选 blockstate/color/scale</span>
        <n-input-number v-model:value="particleBlockstate" :min="0" clearable placeholder="blockstate" size="small" style="width: 120px" />
        <n-input-number v-model:value="particleColor" clearable placeholder="color" size="small" style="width: 130px" />
        <n-input-number v-model:value="particleScale" :step="0.1" clearable placeholder="scale" size="small" style="width: 110px" />
        <n-button size="small" type="primary" @click="playParticles">发粒子</n-button>
        <span class="muted">{{ particleMsg }}</span>
      </div>
      <template #footer><span class="muted">POST /api/effects/sound {sound, category?, x, y, z, volume?, pitch?} 与 POST /api/effects/particles {particle, x, y, z, count?, blockstate?, color?, scale?}，按方块视距扇出；爆炸在下方 P110 卡。</span></template>
    </n-card>

    <n-card size="small" title="P110 包级残留（删分 / 爆炸）">
      <n-alert type="info" :show-icon="false">
        ResetScore 0x50（双源确认：Pumpkin + wiki 26.3）删分；Explode 0x24 全服广播，
        最小实现只带位置/强度/粒子/音，不做破坏方块列表与击退。天气渐变仅为服务端
        state + 此面板展示，0x27 包序不变。
      </n-alert>
      <div class="row">
        <span class="label">删分榜</span>
        <n-input v-model:value="resetObjective" size="small" placeholder="留空=全部" style="width: 120px" />
        <span class="label">玩家</span>
        <n-input v-model:value="resetPlayer" size="small" style="width: 120px" />
        <n-button size="small" type="error" secondary @click="resetScoreNow">删分 0x50</n-button>
        <span class="muted">{{ resetMsg }}</span>
      </div>
      <div class="row">
        <span class="label">爆炸 x/y/z</span>
        <n-input-number v-model:value="explodeX" size="small" style="width: 90px" />
        <n-input-number v-model:value="explodeY" size="small" style="width: 90px" />
        <n-input-number v-model:value="explodeZ" size="small" style="width: 90px" />
        <span class="label">半径</span>
        <n-input-number v-model:value="explodeRadius" :min="0" size="small" style="width: 90px" />
        <n-button size="small" type="warning" secondary @click="explodeNow">触发 0x24</n-button>
        <span class="muted">{{ explodeMsg }}</span>
      </div>
    </n-card>
  </div>
`;

export const Dashboard = {
  template: dashboardTemplate,
  setup() {
    const message = useMessage();
    const world = ref(null);
    const worldText = computed(() => world.value === null
      ? 'loading…'
      : JSON.stringify(world.value, null, 2));
    const online = ref([]);
    const saving = ref(false);
    const saveMsg = ref('');

    const catalog = ref([]);
    const selectedItem = ref('minecraft:cobblestone');
    const giveUser = ref(null);
    const giveCount = ref(64);
    const giveCat = ref('');
    const giveQuery = ref('');
    const giveMsg = ref('');

    const invUser = ref(null);
    const invCat = ref('');
    const invQuery = ref('');
    const invData = ref(null);
    const invError = ref('');

    // P51：身份以稳定 UUID 为准；旧服条目没有 uuid 时回退用户名（兼容旧 API）。
    const playerId = p => (p && p.uuid) || (p && p.username) || '';
    const shortUuid = p => {
      const id = playerId(p);
      return id ? id.slice(0, 8) : '—';
    };
    const userOptions = computed(() =>
      online.value.map(p => ({
        label: p.uuid ? `${p.username} · ${shortUuid(p)}` : p.username,
        value: playerId(p),
      })));
    // P108 trade-open 只收 username（不是 uuid），单独一份用户名选项。
    const usernameOptions = computed(() =>
      online.value.map(p => ({ label: p.username, value: p.username })));
    const categoryOptions = computed(() => {
      const cats = [...new Set(catalog.value.map(i => i.category))].sort();
      return [{ label: '全部', value: '' }, ...cats.map(c => ({ label: c, value: c }))];
    });

    const filteredItems = computed(() => catalog.value.filter(it =>
      (!giveCat.value || it.category === giveCat.value) && matchQ(it, giveQuery.value)));
    const visibleItems = computed(() => filteredItems.value.slice(0, ITEM_CAP));
    const giveHint = computed(() => {
      const n = filteredItems.value.length;
      return '共 ' + n + ' 项' + (n > ITEM_CAP ? '（只显示前' + ITEM_CAP + '，请加过滤条件）' : '');
    });

    const filteringInv = computed(() => !!(invCat.value || (invQuery.value || '').trim()));
    const invSlots = computed(() => {
      const d = invData.value;
      if (!d || !d.ok) return [];
      return (d.slots_detail || []).filter(s =>
        (!invCat.value || s.category === invCat.value) && matchQ(s, invQuery.value));
    });
    const invEmptySlots = computed(() => {
      const d = invData.value;
      if (!d || !d.ok || filteringInv.value) return [];
      const used = new Set((d.slots_detail || []).map(s => s.slot));
      const out = [];
      for (let i = 0; i < 46; i++) if (!used.has(i)) out.push(i);
      return out;
    });
    const invHint = computed(() => {
      if (invError.value) return invError.value;
      const d = invData.value;
      if (!d) return '尚未查询';
      if (!d.ok) return '查询失败：' + JSON.stringify(d);
      const total = (d.slots_detail || []).length;
      return '非空 ' + total + ' 格' + (filteringInv.value ? '（显示 ' + invSlots.value.length + '）' : '');
    });

    // P47：工具等级 / 附魔 / 配方浏览 / 工作台会话 / 游戏模式。
    const gamemodeOptions = [
      { label: '生存', value: 'survival' },
      { label: '创造', value: 'creative' },
    ];
    const enchantOptions = [
      { label: '无', value: 'none' },
      { label: '时运', value: 'fortune' },
      { label: '精准采集', value: 'silk_touch' },
    ];
    const modeBusy = ref(null);
    const toolCatalog = ref(null);
    const toolTier = ref(null);
    const selectedTool = ref('minecraft:wooden_pickaxe');
    const toolUser = ref(null);
    const toolEnchant = ref('none');
    const toolMsg = ref('');
    // P105（从内嵌旧包移植）：/api/tools.durability 快照 + POST /api/repair 修满。
    const durabilityRows = ref([]);
    const repairSlot = ref(36);
    const repairMsg = ref('');
    // P106：真附魔组件（/api/enchant）——与连接级调试开关分开。
    const realEnchantOptions = [
      { label: '时运', value: 'fortune' },
      { label: '精准采集', value: 'silk_touch' },
      { label: '保护（仅展示）', value: 'protection' },
      { label: '耐久（仅展示）', value: 'unbreaking' },
    ];
    const realEnchantUser = ref(null);
    const realEnchantSlot = ref(36);
    const realEnchantKind = ref('fortune');
    const realEnchantLevel = ref(1);
    const realEnchantMsg = ref('');
    const recipes = ref([]);
    const recipeCat = ref('');
    const recipeQuery = ref('');
    const selectedRecipe = ref('');
    const craft9 = ref(null);

    // P54：时间/天气、存档运维、广播限流、工作台会话清空。
    const timeTick = ref(1000);
    const timeMsg = ref('');
    const weatherPreset = ref('clear');
    const weatherDuration = ref(120);
    const weatherMsg = ref('');
    const weatherOptions = [
      { label: '晴', value: 'clear' },
      { label: '雨', value: 'rain' },
      { label: '雷暴', value: 'thunder' },
    ];
    // P110：渐变等级只做后台展示（服务端 state 推进，0x27 发包二值不变）。
    const weatherLevelsText = computed(() => {
      const r = Number(world.value?.rain_level ?? 0);
      const t = Number(world.value?.thunder_level ?? 0);
      return `雨 ${r.toFixed(2)} / 雷 ${t.toFixed(2)}`;
    });
    const boolOptions = [
      { label: '关', value: false },
      { label: '开', value: true },
    ];
    // P110：删分 / 爆炸后台联动（端点见 admin_scoreboard.rs / admin_effects.rs）。
    const resetObjective = ref('');
    const resetPlayer = ref('');
    const resetMsg = ref('');
    const explodeX = ref(0);
    const explodeY = ref(64);
    const explodeZ = ref(0);
    const explodeRadius = ref(4);
    const explodeMsg = ref('');
    const journalKeep = ref(10000);
    const journalMsg = ref('');
    const trimming = ref(false);
    const throttleEnabled = ref(false);
    const throttleMax = ref(256);
    const throttleMsg = ref('');
    const craftClearUser = ref(null);
    const craftMsg = ref('');
    const worldSynced = ref(false);

    // P53：经验发放 / 生存调试 / 本地统计（在线玩家身份仍以稳定 UUID 为准）。
    const xpUser = ref(null);
    const xpAmount = ref(1);
    const xpMsg = ref('');
    const foodUser = ref(null);
    const foodValue = ref(20);
    const satValue = ref(5);
    const foodMsg = ref('');
    const statUser = ref(null);
    const statFrom = ref('');
    const statTo = ref('');
    const statRows = ref([]);
    const statMsg = ref('');

    // P116 成就进度（只读）：GET /api/advancements（无参汇总 / ?identity= 单玩家）。
    const advData = ref(null);
    const advUser = ref(null);
    const advText = ref('');
    const advMsg = ref('');
    const advRows = computed(() => advData.value?.advancements || []);
    function fmtAdvCriteria(a) {
      return (a.criteria || []).map(c => `${c.name}@${c.date_ms}`).join(', ') || '—';
    }
    async function loadAdvancementSummary() {
      try {
        advData.value = await jget('/api/advancements');
        advMsg.value = advData.value?.ok ? `定义总数 ${advData.value.definition_count}` : JSON.stringify(advData.value);
      } catch (e) { advMsg.value = 'advancements failed: ' + e; }
    }
    async function loadAdvancements() {
      const identity = (advText.value || '').trim() || advUser.value;
      if (!identity) { message.warning('请输入 username/uuid 或选择在线玩家'); return; }
      try {
        const r = await jget('/api/advancements?identity=' + encodeURIComponent(identity));
        if (r.ok) {
          advData.value = r;
          advMsg.value = `共 ${r.progressed_count} 条有进度（已解锁 ${r.unlocked_count}）`;
        } else {
          advData.value = null;
          advMsg.value = r.error || JSON.stringify(r);
          message.error(advMsg.value);
        }
      } catch (e) { advMsg.value = 'advancements failed: ' + e; message.error(advMsg.value); }
    }

    const tierOptions = computed(() => (toolCatalog.value?.tiers || []).map(t =>
      ({ label: `${t.tier} · ${t.name}`, value: t.tier })));
    const toolOptions = computed(() => (toolCatalog.value?.tools || [])
      .filter(t => toolTier.value === null || t.tier === toolTier.value)
      .map(t => ({
        label: `${t.name} (tier ${t.tier}, #${t.item_id}, max_damage ${t.max_damage ?? '—'})`,
        value: t.item,
      })));
    const toolBlocks = computed(() => toolCatalog.value?.blocks || []);
    const recipeCatOptions = computed(() => {
      const cats = [...new Set(recipes.value.map(r => r.category))].sort();
      return [{ label: '全部', value: '' }, ...cats.map(c => ({ label: c, value: c }))];
    });
    const filteredRecipes = computed(() => recipes.value.filter(r => {
      if (recipeCat.value && r.category !== recipeCat.value) return false;
      const q = (recipeQuery.value || '').trim().toLowerCase();
      if (!q) return true;
      return r.name.toLowerCase().includes(q)
        || (r.result.name || '').toLowerCase().includes(q)
        || String(r.result.item_id) === q
        || (r.needs || []).some(n => (n.name || '').toLowerCase().includes(q));
    }));
    const visibleRecipes = computed(() => filteredRecipes.value.slice(0, 120));
    const recipeHint = computed(() => {
      const n = filteredRecipes.value.length;
      return `共 ${n} 条` + (n > 120 ? '（只显示前 120）' : '');
    });
    const selectedRecipeDetail = computed(() => {
      const r = recipes.value.find(x => x.name === selectedRecipe.value);
      if (!r) return '点击卡片查看输入/输出明细';
      const inputs = (r.needs || []).map(n => `${n.name} ×${n.count} (#${n.item_id})`).join(' + ');
      return `${r.name}：${inputs} → ${r.result.name} ×${r.result.count} (#${r.result.item_id})；槽 2×2/3×3`;
    });
    const craft9Text = computed(() => {
      const s = craft9.value;
      if (!s || !s.ok) return 'loading…';
      return JSON.stringify(s.sessions || [], null, 2);
    });

    function fmtPos(pos) {
      return (pos || []).map(v => Number(v).toFixed(1)).join(',');
    }
    function fmtNum(v) {
      return Number(v ?? 0).toFixed(2);
    }
    function fmtSurvival(p) {
      return `${p.health ?? 20} / ${p.food ?? 20} / ${fmtNum(p.saturation)}`;
    }

    async function setMode(p, mode) {
      modeBusy.value = p.conn_id;
      try {
        const r = await jpost('/api/gamemode', { uuid: playerId(p), gamemode: mode });
        if (r.status !== 200 || !r.body.ok) message.error('切换失败：' + JSON.stringify(r.body));
        else message.success(`${p.username} → ${mode}`);
      } catch (e) {
        message.error('gamemode failed: ' + e);
      } finally {
        modeBusy.value = null;
        await refreshOnline();
      }
    }
    async function loadTools() {
      try {
        toolCatalog.value = await jget('/api/tools');
        durabilityRows.value = toolCatalog.value?.durability || [];
        if (toolCatalog.value?.ok && !selectedTool.value) {
          selectedTool.value = toolCatalog.value.tools[0]?.item || null;
        }
      } catch (e) {
        toolMsg.value = 'tools load failed: ' + e;
      }
    }
    async function repairTool() {
      if (!toolUser.value) { message.warning('请选择在线玩家'); return; }
      try {
        const r = await jpost('/api/repair', { uuid: toolUser.value, slot: Number(repairSlot.value) });
        repairMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('耐久已修满');
        else message.error('修理失败：' + JSON.stringify(r.body));
      } catch (e) {
        repairMsg.value = 'repair failed: ' + e;
        message.error(repairMsg.value);
      }
      await loadTools();
    }
    async function loadRecipes() {
      try {
        recipes.value = (await jget('/api/recipes')).recipes || [];
      } catch (e) {
        recipeQuery.value = 'recipes load failed: ' + e;
      }
    }
    async function loadCraft9() {
      try {
        craft9.value = await jget('/api/craft9');
      } catch (e) { /* 下次轮询重试 */ }
    }
    async function setTimePreset(preset) {
      try {
        const r = await jpost('/api/time', { preset });
        timeMsg.value = r.body.ok ? `tick=${r.body.tick}` : 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('时间已设置');
        else message.error(timeMsg.value);
      } catch (e) { timeMsg.value = 'time failed: ' + e; message.error(timeMsg.value); }
      await refreshWorld();
    }
    async function setCustomTime() {
      try {
        const r = await jpost('/api/time', { tick: Number(timeTick.value) });
        timeMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) timeTick.value = r.body.tick;
        else message.error(timeMsg.value);
      } catch (e) { timeMsg.value = 'time failed: ' + e; message.error(timeMsg.value); }
      await refreshWorld();
    }
    async function setWeatherNow() {
      try {
        const r = await jpost('/api/weather', {
          weather: weatherPreset.value, duration_ticks: Number(weatherDuration.value),
        });
        weatherMsg.value = r.body.ok ? `已设 ${r.body.weather}（0x27 已发 ${(r.body.delivered || []).length} 个连接）` : JSON.stringify(r.body);
        if (!r.body.ok) message.error(weatherMsg.value);
      } catch (e) { weatherMsg.value = 'weather failed: ' + e; message.error(weatherMsg.value); }
      await refreshWorld();
    }
    async function resetScoreNow() {
      try {
        const body = { player: resetPlayer.value };
        if (resetObjective.value.trim()) body.objective = resetObjective.value.trim();
        const r = await jpost('/api/scoreboard/scores/reset', body);
        resetMsg.value = r.body.ok
          ? `0x50 已发 ${r.body.sent} 个连接` : JSON.stringify(r.body);
        if (!r.body.ok) message.error(resetMsg.value);
      } catch (e) { resetMsg.value = 'reset failed: ' + e; message.error(resetMsg.value); }
    }
    async function explodeNow() {
      try {
        const r = await jpost('/api/effects/explode', {
          x: Number(explodeX.value), y: Number(explodeY.value), z: Number(explodeZ.value),
          radius: Number(explodeRadius.value),
        });
        explodeMsg.value = r.body.ok
          ? `0x24 已发 ${r.body.sent} 个连接` : JSON.stringify(r.body);
        if (!r.body.ok) message.error(explodeMsg.value);
      } catch (e) { explodeMsg.value = 'explode failed: ' + e; message.error(explodeMsg.value); }
    }
    async function trimNow() {
      trimming.value = true;
      try {
        const r = await jpost('/api/journal-trim', { keep: Number(journalKeep.value) });
        journalMsg.value = r.body.ok ? `已裁剪 ${r.body.removed} 条` : JSON.stringify(r.body);
        if (!r.body.ok) message.error(journalMsg.value);
      } catch (e) { journalMsg.value = 'trim failed: ' + e; message.error(journalMsg.value); }
      finally { trimming.value = false; await refreshWorld(); }
    }
    async function applyThrottle() {
      try {
        const r = await jpost('/api/broadcast-throttle', {
          enabled: !!throttleEnabled.value, max_queue: Number(throttleMax.value),
        });
        throttleMsg.value = r.body.ok ? `限流 ${r.body.enabled ? '开' : '关'}` : JSON.stringify(r.body);
        if (!r.body.ok) message.error(throttleMsg.value);
      } catch (e) { throttleMsg.value = 'throttle failed: ' + e; message.error(throttleMsg.value); }
      await refreshWorld();
    }
    async function clearCraft9() {
      if (!craftClearUser.value) { message.warning('请选择会话 owner'); return; }
      try {
        const r = await jpost('/api/craft9-clear', { uuid: craftClearUser.value });
        craftMsg.value = r.body.ok ? `已清空 ${r.body.owner}` : JSON.stringify(r.body);
        if (!r.body.ok) message.error(craftMsg.value);
      } catch (e) { craftMsg.value = 'clear failed: ' + e; message.error(craftMsg.value); }
      await Promise.all([loadCraft9(), refreshWorld()]);
    }
    async function giveTool() {
      if (!toolUser.value || !selectedTool.value) {
        message.warning('请选择玩家与镐子');
        return;
      }
      try {
        const r = await jpost('/api/give', { uuid: toolUser.value, item: selectedTool.value, count: 1 });
        toolMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('已发放 ' + selectedTool.value);
        else message.error('发放失败：' + JSON.stringify(r.body));
      } catch (e) {
        toolMsg.value = 'give tool failed: ' + e;
        message.error(toolMsg.value);
      }
    }
    async function applyToolEnchant() {
      if (!toolUser.value) {
        message.warning('请选择在线玩家');
        return;
      }
      try {
        const r = await jpost('/api/tool-enchant', {
          uuid: toolUser.value,
          enchant: toolEnchant.value,
        });
        toolMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('附魔已设置');
        else message.error('设置失败：' + JSON.stringify(r.body));
      } catch (e) {
        toolMsg.value = 'tool-enchant failed: ' + e;
        message.error(toolMsg.value);
      }
    }

    async function applyRealEnchant() {
      if (!realEnchantUser.value) { message.warning('请选择在线玩家'); return; }
      try {
        const r = await jpost('/api/enchant', {
          uuid: realEnchantUser.value,
          slot: Number(realEnchantSlot.value),
          enchant: realEnchantKind.value,
          level: Number(realEnchantLevel.value),
        });
        realEnchantMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('组件已写入，背包已同步');
        else message.error('写入失败：' + JSON.stringify(r.body));
      } catch (e) {
        realEnchantMsg.value = 'enchant failed: ' + e;
        message.error(realEnchantMsg.value);
      }
    }

    async function grantXp() {
      if (!xpUser.value) { message.warning('请选择在线玩家'); return; }
      try {
        const r = await jpost('/api/xp', { uuid: xpUser.value, amount: Number(xpAmount.value) });
        xpMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('经验已发放，总经验 ' + r.body.total_xp);
        else message.error('发放失败：' + JSON.stringify(r.body));
      } catch (e) { xpMsg.value = 'xp failed: ' + e; message.error(xpMsg.value); }
      await refreshOnline();
    }
    async function setFood() {
      if (!foodUser.value) { message.warning('请选择在线玩家'); return; }
      try {
        const r = await jpost('/api/set-food', {
          uuid: foodUser.value, food: Number(foodValue.value), saturation: Number(satValue.value),
        });
        foodMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('生存状态已设置');
        else message.error('设置失败：' + JSON.stringify(r.body));
      } catch (e) { foodMsg.value = 'set-food failed: ' + e; message.error(foodMsg.value); }
      await refreshOnline();
    }
    async function loadStats() {
      if (!statUser.value) { message.warning('请选择玩家'); return; }
      let q = '/api/stats?uuid=' + encodeURIComponent(statUser.value);
      if (statFrom.value) q += '&from=' + encodeURIComponent(statFrom.value);
      if (statTo.value) q += '&to=' + encodeURIComponent(statTo.value);
      try {
        const r = await jget(q);
        statRows.value = r.ok ? (r.stats || []) : [];
        statMsg.value = r.ok ? `共 ${statRows.value.length} 项` : JSON.stringify(r);
      } catch (e) { statMsg.value = 'stats failed: ' + e; }
    }

    async function refreshWorld() {
      try {
        world.value = await jget('/api/world');
      } catch (e) {
        world.value = { ok: false, error: String(e) };
      }
      const w = world.value;
      if (w && w.ok && !worldSynced.value) {
        timeTick.value = w.world_time ?? 1000;
        weatherPreset.value = w.weather || 'clear';
        journalKeep.value = w.journal_keep || 10000;
        throttleEnabled.value = !!w.broadcast_throttle;
        throttleMax.value = w.broadcast_max_queue || 256;
        worldSynced.value = true;
      }
    }
    async function refreshOnline() {
      try {
        online.value = (await jget('/api/online')).online || [];
      } catch (e) { /* 下次轮询重试 */ }
    }
    async function loadItems() {
      try {
        catalog.value = (await jget('/api/items')).items || [];
      } catch (e) {
        giveMsg.value = 'items load failed: ' + e;
      }
    }
    async function saveNow() {
      saving.value = true;
      try {
        const r = await jpost('/api/save', {});
        saveMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('存档请求完成');
        else message.error('存档失败：' + JSON.stringify(r.body));
      } catch (e) {
        saveMsg.value = 'save failed: ' + e;
        message.error(saveMsg.value);
      } finally {
        saving.value = false;
        await refreshWorld();
      }
    }
    async function giveItem() {
      if (!giveUser.value) {
        message.warning('请先选择在线玩家');
        return;
      }
      try {
        const r = await jpost('/api/give', {
          uuid: giveUser.value,
          item: selectedItem.value,
          count: Number(giveCount.value),
        });
        giveMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('已发放 ' + selectedItem.value);
        else message.error('发放失败：' + JSON.stringify(r.body));
      } catch (e) {
        giveMsg.value = 'give failed: ' + e;
        message.error(giveMsg.value);
      }
    }
    async function kick(p) {
      if (!window.confirm('踢掉 ' + p.username + '？')) return;
      try {
        const r = await jpost('/api/kick', { uuid: playerId(p) });
        message.info('HTTP ' + r.status + ' ' + JSON.stringify(r.body));
        await refreshOnline();
      } catch (e) {
        message.error('kick failed: ' + e);
      }
    }
    async function showInv() {
      if (!invUser.value) {
        message.warning('请先选择在线玩家');
        return;
      }
      invError.value = '';
      invData.value = null;
      try {
        invData.value = await jget('/api/inventory?uuid=' + encodeURIComponent(invUser.value));
      } catch (e) {
        invError.value = 'fetch failed: ' + e;
      }
    }

    // P109 生物卡片：GET /api/mobs 轮询 + POST /api/mob-spawn（带 category）
    const mobs = ref(null);
    const mobText = computed(() => mobs.value === null
      ? 'loading…'
      : JSON.stringify(mobs.value, null, 2));
    const mobType = ref('pig');
    const mobCategory = ref('passive');
    const mobNear = ref(null);
    const mobMsg = ref('');
    const mobBusy = ref(false);
    const mobTypeOptions = [
      { label: '猪 passive', value: 'pig' },
      { label: '牛 passive', value: 'cow' },
      { label: '羊 passive', value: 'sheep' },
      { label: '鸡 passive', value: 'chicken' },
      { label: '僵尸 hostile', value: 'zombie' },
      { label: '骷髅 hostile', value: 'skeleton' },
      { label: '蜘蛛 hostile', value: 'spider' },
      { label: '苦力怕 hostile', value: 'creeper' },
      { label: '村民 villager', value: 'villager' },
    ];
    const mobCategoryOptions = [
      { label: '被动', value: 'passive' },
      { label: '敌对', value: 'hostile' },
      { label: '村民', value: 'villager' },
    ];
    async function refreshMobs() {
      try {
        mobs.value = await jget('/api/mobs');
      } catch (e) {
        mobMsg.value = 'fetch failed: ' + e;
      }
    }
    async function spawnMob() {
      mobBusy.value = true;
      try {
        const body = { type: mobType.value, category: mobCategory.value };
        if (mobNear.value) body.near = mobNear.value;
        const r = await jpost('/api/mob-spawn', body);
        mobMsg.value = r.status === 200 ? '已入队，等待 ticker 落子' : `HTTP ${r.status}`;
        await refreshMobs();
      } catch (e) {
        mobMsg.value = 'fetch failed: ' + e;
      } finally {
        mobBusy.value = false;
      }
    }
    async function killAllMobs() {
      try {
        const r = await jpost('/api/mob-kill', { all: true });
        mobMsg.value = r.status === 200 ? '已入队清空' : `HTTP ${r.status}`;
        await refreshMobs();
      } catch (e) {
        mobMsg.value = 'fetch failed: ' + e;
      }
    }

    // ---- P111 后台收口：以下卡片字段均逐个对 handler 的 JSON 返回结构（不编造） ----

    // GET /api/time + GET /api/weather（只读展示；POST 已在上方时间/天气卡）
    const timeGet = ref(null);
    const weatherGet = ref(null);
    const timeWeatherGetMsg = ref('');
    const timeWeatherGetText = computed(() => JSON.stringify(
      { time: timeGet.value, weather: weatherGet.value }, null, 2));
    async function refreshTimeWeatherGet() {
      try {
        timeGet.value = await jget('/api/time');
        weatherGet.value = await jget('/api/weather');
        timeWeatherGetMsg.value = '';
      } catch (e) {
        timeWeatherGetMsg.value = 'fetch failed: ' + e;
      }
    }

    // P107 载具：GET /api/vehicles {ok,enabled,count,pending,vehicles[{id,type,entity_type_id,pos,yaw,pitch,passenger}]}
    // POST /api/vehicle-spawn {type,pos?} -> {ok,queued,type,entity_type_id,anchor}
    const vehicles = ref(null);
    const vehicleRows = computed(() => vehicles.value?.vehicles || []);
    const vehicleType = ref('boat');
    const vehicleTypeOptions = [
      { label: 'boat（oak_boat）', value: 'boat' },
      { label: 'oak_boat', value: 'oak_boat' },
      { label: 'minecart 矿车', value: 'minecart' },
    ];
    const vehicleUsePos = ref(false);
    const vehicleX = ref(0);
    const vehicleY = ref(64);
    const vehicleZ = ref(0);
    const vehicleMsg = ref('');
    const vehicleBusy = ref(false);
    async function refreshVehicles() {
      try {
        vehicles.value = await jget('/api/vehicles');
      } catch (e) {
        vehicleMsg.value = 'fetch failed: ' + e;
      }
    }
    async function spawnVehicle() {
      vehicleBusy.value = true;
      try {
        const body = { type: vehicleType.value };
        if (vehicleUsePos.value) {
          body.pos = [Number(vehicleX.value), Number(vehicleY.value), Number(vehicleZ.value)];
        }
        const r = await jpost('/api/vehicle-spawn', body);
        vehicleMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('载具已入队，等待 ticker 落子');
        else message.error('生成失败：' + JSON.stringify(r.body));
      } catch (e) {
        vehicleMsg.value = 'fetch failed: ' + e;
        message.error(vehicleMsg.value);
      } finally {
        vehicleBusy.value = false;
        await refreshVehicles();
      }
    }

    // P108 交易：GET /api/trades {enabled,window_id,menu_type,villagers[{id,entity_type_id,pos,custom_name,offers[...]}]}（无 ok）
    // POST /api/trade-open {username,entity_id} -> {ok,queued,username,entity_id,conn_id}
    const trades = ref(null);
    const tradeMsg = ref('');
    const tradeUser = ref(null);
    const tradeVillager = ref(null);
    const villagerOptions = computed(() => (trades.value?.villagers || []).map(v => ({
      label: `${v.custom_name || 'villager'} #${v.id}`,
      value: v.id,
    })));
    const tradeRows = computed(() => (trades.value?.villagers || []).flatMap(v =>
      (v.offers || []).map(o => ({ ...o, villager_id: v.id, custom_name: v.custom_name }))));
    function fmtItemRef(refObj) {
      if (!refObj) return '—';
      const hit = catalog.value.find(it => String(it.id) === String(refObj.item_id));
      const name = hit ? hit.name : `#${refObj.item_id}`;
      return `${name} ×${refObj.count}`;
    }
    async function refreshTrades() {
      try {
        trades.value = await jget('/api/trades');
      } catch (e) {
        tradeMsg.value = 'fetch failed: ' + e;
      }
    }
    async function openTrade() {
      if (!tradeUser.value || tradeVillager.value === null) {
        message.warning('请选择在线玩家与村民');
        return;
      }
      try {
        const r = await jpost('/api/trade-open', {
          username: tradeUser.value, entity_id: Number(tradeVillager.value),
        });
        tradeMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('交易窗已入队');
        else message.error('开窗失败：' + JSON.stringify(r.body));
      } catch (e) {
        tradeMsg.value = 'fetch failed: ' + e;
        message.error(tradeMsg.value);
      }
      await refreshTrades();
    }

    // P101 红石：GET /api/redstone {ok,powered_count,sample_limit,samples[{pos,signal,block_id}]}（只读）
    const redstone = ref(null);
    const redstoneRows = computed(() => redstone.value?.samples || []);
    const redstoneMsg = ref('');
    async function refreshRedstone() {
      try {
        redstone.value = await jget('/api/redstone');
      } catch (e) {
        redstoneMsg.value = 'fetch failed: ' + e;
      }
    }

    // P94 药水效果：GET /api/effects {ok,online[{conn_id,username,uuid,effects[{effect_id,effect,amplifier,duration_ticks,remaining_ticks,flags}]}],count}
    // POST /api/effect {uuid,effect,duration_ticks?,amplifier?} / POST /api/effect-clear {uuid,effect?}
    const effectsData = ref(null);
    const effectRows = computed(() => (effectsData.value?.online || []).flatMap(p =>
      (p.effects || []).map(e => ({ ...e, conn_id: p.conn_id, username: p.username }))));
    const effectUser = ref(null);
    const effectName = ref('minecraft:speed');
    const effectDuration = ref(3600);
    const effectAmplifier = ref(0);
    const effectClearName = ref('');
    const effectMsg = ref('');
    async function refreshEffects() {
      try {
        effectsData.value = await jget('/api/effects');
      } catch (e) {
        effectMsg.value = 'fetch failed: ' + e;
      }
    }
    async function applyEffect() {
      if (!effectUser.value) { message.warning('请选择在线玩家'); return; }
      try {
        const r = await jpost('/api/effect', {
          uuid: effectUser.value,
          effect: effectName.value,
          duration_ticks: Number(effectDuration.value),
          amplifier: Number(effectAmplifier.value),
        });
        effectMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('效果已施加');
        else message.error('施加失败：' + JSON.stringify(r.body));
      } catch (e) {
        effectMsg.value = 'fetch failed: ' + e;
        message.error(effectMsg.value);
      }
      await refreshEffects();
    }
    async function clearEffect() {
      if (!effectUser.value) { message.warning('请选择在线玩家'); return; }
      try {
        const body = { uuid: effectUser.value };
        if (effectClearName.value.trim()) body.effect = effectClearName.value.trim();
        const r = await jpost('/api/effect-clear', body);
        effectMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('效果已清除');
        else message.error('清除失败：' + JSON.stringify(r.body));
      } catch (e) {
        effectMsg.value = 'fetch failed: ' + e;
        message.error(effectMsg.value);
      }
      await refreshEffects();
    }

    // P78 广播 + P97 聊天日志：POST /api/say 与 /api/broadcast（同 handler）{text,overlay?} -> {ok,sent,text,overlay}
    // GET /api/chatlog {ok,messages[{ts_ms,sender,text,source}]}
    const sayText = ref('');
    const sayOverlay = ref(false);
    const sayMsg = ref('');
    const chatlog = ref(null);
    const chatlogRows = computed(() => chatlog.value?.messages || []);
    const chatlogMsg = ref('');
    async function refreshChatlog() {
      try {
        chatlog.value = await jget('/api/chatlog');
      } catch (e) {
        chatlogMsg.value = 'fetch failed: ' + e;
      }
    }
    async function sendSay(path) {
      if (!sayText.value.trim()) { message.warning('请输入广播文本'); return; }
      try {
        const r = await jpost(path, { text: sayText.value, overlay: !!sayOverlay.value });
        sayMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('广播已发送');
        else message.error('发送失败：' + JSON.stringify(r.body));
      } catch (e) {
        sayMsg.value = 'fetch failed: ' + e;
        message.error(sayMsg.value);
      }
      await refreshChatlog();
    }

    // P85 Tab/队伍：GET /api/tab {ok,header,footer,online}、POST /api/tab {header?,footer?}
    // GET /api/teams {ok,count,teams[{name,display_name,prefix,suffix,nametag_visibility,collision_rule,color,friendly_flags,members}]}
    // POST /api/teams {name,display_name?,prefix?,suffix?,nametag_visibility?,collision_rule?,color?,friendly_flags?,members?}
    // POST /api/teams/members {team,player,action} -> {ok,team,player,action,added|removed,sent}
    const tabInfo = ref(null);
    const tabHeader = ref('');
    const tabFooter = ref('');
    const tabMsg = ref('');
    const teamsData = ref(null);
    const teamRows = computed(() => teamsData.value?.teams || []);
    const teamOptions = computed(() => teamRows.value.map(t => ({ label: t.name, value: t.name })));
    const teamName = ref('');
    const teamDisplay = ref('');
    const teamPrefix = ref('');
    const teamSuffix = ref('');
    const teamMembersText = ref('');
    const teamMemberTeam = ref(null);
    const teamMemberPlayer = ref('');
    const teamMemberAction = ref('add');
    const teamActionOptions = [
      { label: '加入 add', value: 'add' },
      { label: '移出 remove', value: 'remove' },
    ];
    const teamMsg = ref('');
    async function loadTab() {
      try {
        tabInfo.value = await jget('/api/tab');
        if (tabInfo.value && tabInfo.value.ok) {
          tabHeader.value = tabInfo.value.header || '';
          tabFooter.value = tabInfo.value.footer || '';
        }
      } catch (e) {
        tabMsg.value = 'fetch failed: ' + e;
      }
    }
    async function saveTab() {
      try {
        const r = await jpost('/api/tab', { header: tabHeader.value, footer: tabFooter.value });
        tabMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('Tab 文案已保存并重发');
        else message.error('保存失败：' + JSON.stringify(r.body));
      } catch (e) {
        tabMsg.value = 'fetch failed: ' + e;
        message.error(tabMsg.value);
      }
      await loadTab();
    }
    async function refreshTeams() {
      try {
        teamsData.value = await jget('/api/teams');
      } catch (e) {
        teamMsg.value = 'fetch failed: ' + e;
      }
    }
    async function createTeam() {
      if (!teamName.value.trim()) { message.warning('请填写队伍名'); return; }
      try {
        const body = { name: teamName.value.trim() };
        if (teamDisplay.value.trim()) body.display_name = teamDisplay.value.trim();
        if (teamPrefix.value) body.prefix = teamPrefix.value;
        if (teamSuffix.value) body.suffix = teamSuffix.value;
        const members = teamMembersText.value.split(',').map(s => s.trim()).filter(Boolean);
        if (members.length) body.members = members;
        const r = await jpost('/api/teams', body);
        teamMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('队伍已创建');
        else message.error('建队失败：' + JSON.stringify(r.body));
      } catch (e) {
        teamMsg.value = 'fetch failed: ' + e;
        message.error(teamMsg.value);
      }
      await refreshTeams();
    }
    async function changeTeamMember() {
      if (!teamMemberTeam.value || !teamMemberPlayer.value.trim()) {
        message.warning('请选择队伍并填写玩家名');
        return;
      }
      try {
        const r = await jpost('/api/teams/members', {
          team: teamMemberTeam.value,
          player: teamMemberPlayer.value.trim(),
          action: teamMemberAction.value,
        });
        teamMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('队伍成员已更新');
        else message.error('更新失败：' + JSON.stringify(r.body));
      } catch (e) {
        teamMsg.value = 'fetch failed: ' + e;
        message.error(teamMsg.value);
      }
      await refreshTeams();
    }

    // P86 记分板：GET /api/scoreboard {ok,count,objectives[{name,display_name,render_type,scores[{player,value}]}],displays[{slot,objective}]}
    // POST objectives/objectives-remove/display/scores（reset 已在 P110 卡）
    const scoreboard = ref(null);
    const objectiveRows = computed(() => scoreboard.value?.objectives || []);
    const displayRows = computed(() => scoreboard.value?.displays || []);
    const sbName = ref('');
    const sbDisplay = ref('');
    const sbRender = ref(0);
    const renderOptions = [
      { label: '整数 0', value: 0 },
      { label: '红心 1', value: 1 },
    ];
    const sbRemoveName = ref('');
    const sbSlot = ref(1);
    const sbDisplayObjective = ref('');
    const sbScoreObjective = ref('');
    const sbScorePlayer = ref('');
    const sbScoreValue = ref(0);
    const scoreboardMsg = ref('');
    function fmtScores(scores) {
      const list = scores || [];
      return list.length ? list.map(s => `${s.player}=${s.value}`).join(', ') : '—';
    }
    async function refreshScoreboard() {
      try {
        scoreboard.value = await jget('/api/scoreboard');
      } catch (e) {
        scoreboardMsg.value = 'fetch failed: ' + e;
      }
    }
    async function createObjective() {
      if (!sbName.value.trim()) { message.warning('请填写榜名'); return; }
      try {
        const body = { name: sbName.value.trim(), render_type: Number(sbRender.value) };
        if (sbDisplay.value.trim()) body.display_name = sbDisplay.value.trim();
        const r = await jpost('/api/scoreboard/objectives', body);
        scoreboardMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('记分板已创建');
        else message.error('建榜失败：' + JSON.stringify(r.body));
      } catch (e) {
        scoreboardMsg.value = 'fetch failed: ' + e;
        message.error(scoreboardMsg.value);
      }
      await refreshScoreboard();
    }
    async function removeObjective() {
      if (!sbRemoveName.value.trim()) { message.warning('请填写要删除的榜名'); return; }
      try {
        const r = await jpost('/api/scoreboard/objectives/remove', { name: sbRemoveName.value.trim() });
        scoreboardMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('记分板已删除');
        else message.error('删榜失败：' + JSON.stringify(r.body));
      } catch (e) {
        scoreboardMsg.value = 'fetch failed: ' + e;
        message.error(scoreboardMsg.value);
      }
      await refreshScoreboard();
    }
    async function setDisplay() {
      try {
        const r = await jpost('/api/scoreboard/display', {
          slot: Number(sbSlot.value), objective: sbDisplayObjective.value,
        });
        scoreboardMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('槽位已设置');
        else message.error('设槽失败：' + JSON.stringify(r.body));
      } catch (e) {
        scoreboardMsg.value = 'fetch failed: ' + e;
        message.error(scoreboardMsg.value);
      }
      await refreshScoreboard();
    }
    async function setScore() {
      if (!sbScoreObjective.value.trim() || !sbScorePlayer.value.trim()) {
        message.warning('请填写榜名与玩家名');
        return;
      }
      try {
        const r = await jpost('/api/scoreboard/scores', {
          objective: sbScoreObjective.value.trim(),
          player: sbScorePlayer.value.trim(),
          value: Number(sbScoreValue.value),
        });
        scoreboardMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('分数已设置');
        else message.error('设分失败：' + JSON.stringify(r.body));
      } catch (e) {
        scoreboardMsg.value = 'fetch failed: ' + e;
        message.error(scoreboardMsg.value);
      }
      await refreshScoreboard();
    }

    // P88 音效/粒子：POST /api/effects/sound {sound,category?,x,y,z,volume?,pitch?} -> {ok,sent}
    // POST /api/effects/particles {particle,x,y,z,count?,blockstate?,color?,scale?} -> {ok,sent}
    const soundName = ref('minecraft:entity.player.levelup');
    const soundCategory = ref(7);
    const soundVolume = ref(1);
    const soundPitch = ref(1);
    const soundX = ref(0);
    const soundY = ref(64);
    const soundZ = ref(0);
    const soundMsg = ref('');
    const particleId = ref(21);
    const particleX = ref(0);
    const particleY = ref(64);
    const particleZ = ref(0);
    const particleCount = ref(10);
    const particleBlockstate = ref(null);
    const particleColor = ref(null);
    const particleScale = ref(null);
    const particleMsg = ref('');
    async function playSound() {
      if (!soundName.value.trim()) { message.warning('请填写音效名'); return; }
      try {
        const r = await jpost('/api/effects/sound', {
          sound: soundName.value.trim(),
          category: Number(soundCategory.value),
          x: Number(soundX.value), y: Number(soundY.value), z: Number(soundZ.value),
          volume: Number(soundVolume.value), pitch: Number(soundPitch.value),
        });
        soundMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('音效已发送');
        else message.error('发送失败：' + JSON.stringify(r.body));
      } catch (e) {
        soundMsg.value = 'fetch failed: ' + e;
        message.error(soundMsg.value);
      }
    }
    async function playParticles() {
      try {
        const body = {
          particle: Number(particleId.value),
          x: Number(particleX.value), y: Number(particleY.value), z: Number(particleZ.value),
          count: Number(particleCount.value),
        };
        if (particleBlockstate.value !== null && particleBlockstate.value !== undefined) {
          body.blockstate = Number(particleBlockstate.value);
        }
        if (particleColor.value !== null && particleColor.value !== undefined) {
          body.color = Number(particleColor.value);
        }
        if (particleScale.value !== null && particleScale.value !== undefined) {
          body.scale = Number(particleScale.value);
        }
        const r = await jpost('/api/effects/particles', body);
        particleMsg.value = 'HTTP ' + r.status + ' ' + JSON.stringify(r.body);
        if (r.status === 200 && r.body.ok) message.success('粒子已发送');
        else message.error('发送失败：' + JSON.stringify(r.body));
      } catch (e) {
        particleMsg.value = 'fetch failed: ' + e;
        message.error(particleMsg.value);
      }
    }

    const timers = [];
    onMounted(async () => {
      await Promise.all([
        loadItems(), refreshWorld(), refreshOnline(),
        loadTools(), loadRecipes(), loadCraft9(), refreshMobs(),
        refreshVehicles(), refreshTrades(), refreshRedstone(), refreshEffects(),
        refreshChatlog(), loadTab(), refreshTeams(), refreshScoreboard(),
        refreshTimeWeatherGet(), loadAdvancementSummary(),
      ]);
      timers.push(setInterval(refreshWorld, 5000));
      timers.push(setInterval(refreshOnline, 2000));
      timers.push(setInterval(loadCraft9, 2000));
      timers.push(setInterval(refreshMobs, 2000));
      timers.push(setInterval(refreshVehicles, 5000));
      timers.push(setInterval(refreshTrades, 5000));
      timers.push(setInterval(refreshRedstone, 5000));
      timers.push(setInterval(refreshEffects, 5000));
      timers.push(setInterval(refreshChatlog, 5000));
    });
    onBeforeUnmount(() => timers.forEach(clearInterval));

    return {
      world, worldText, online, saving, saveMsg, fmtPos, fmtNum, fmtSurvival, shortUuid, kick, saveNow,
      userOptions, usernameOptions, giveUser, giveCount, giveCat, giveQuery, categoryOptions,
      selectedItem, filteredItems, visibleItems, giveHint, giveMsg, giveItem,
      invUser, invCat, invQuery, invSlots, invEmptySlots, invHint, showInv,
      gamemodeOptions, modeBusy, setMode,
      toolTier, tierOptions, selectedTool, toolOptions, toolUser, toolEnchant,
      enchantOptions, toolMsg, toolBlocks, giveTool, applyToolEnchant,
      durabilityRows, repairSlot, repairMsg, repairTool,
      realEnchantOptions, realEnchantUser, realEnchantSlot, realEnchantKind,
      realEnchantLevel, realEnchantMsg, applyRealEnchant,
      recipeCat, recipeCatOptions, recipeQuery, recipes, filteredRecipes,
      visibleRecipes, recipeHint, selectedRecipe, selectedRecipeDetail, craft9Text,
      timeTick, timeMsg, setTimePreset, setCustomTime,
      weatherPreset, weatherOptions, weatherDuration, weatherMsg, weatherLevelsText, setWeatherNow,
      resetObjective, resetPlayer, resetMsg, resetScoreNow,
      explodeX, explodeY, explodeZ, explodeRadius, explodeMsg, explodeNow,
      journalKeep, journalMsg, trimming, trimNow,
      throttleEnabled, throttleMax, boolOptions, throttleMsg, applyThrottle,
      craftClearUser, craftMsg, clearCraft9,
      xpUser, xpAmount, xpMsg, grantXp,
      foodUser, foodValue, satValue, foodMsg, setFood,
      statUser, statFrom, statTo, statRows, statMsg, loadStats,
      advData, advUser, advText, advMsg, advRows, fmtAdvCriteria, loadAdvancements, loadAdvancementSummary,
      mobs, mobText, mobType, mobTypeOptions, mobCategory, mobCategoryOptions,
      mobNear, mobMsg, mobBusy, spawnMob, killAllMobs,
      timeGet, weatherGet, timeWeatherGetMsg, timeWeatherGetText, refreshTimeWeatherGet,
      vehicles, vehicleRows, vehicleType, vehicleTypeOptions, vehicleUsePos,
      vehicleX, vehicleY, vehicleZ, vehicleMsg, vehicleBusy, refreshVehicles, spawnVehicle,
      trades, tradeMsg, tradeUser, tradeVillager, villagerOptions, tradeRows, fmtItemRef,
      refreshTrades, openTrade,
      redstone, redstoneRows, redstoneMsg, refreshRedstone,
      effectsData, effectRows, effectUser, effectName, effectDuration, effectAmplifier,
      effectClearName, effectMsg, refreshEffects, applyEffect, clearEffect,
      sayText, sayOverlay, sayMsg, sendSay,
      chatlog, chatlogRows, chatlogMsg, refreshChatlog,
      tabInfo, tabHeader, tabFooter, tabMsg, loadTab, saveTab,
      teamsData, teamRows, teamOptions, teamName, teamDisplay, teamPrefix, teamSuffix,
      teamMembersText, teamMemberTeam, teamMemberPlayer, teamMemberAction, teamActionOptions,
      teamMsg, refreshTeams, createTeam, changeTeamMember,
      scoreboard, objectiveRows, displayRows, sbName, sbDisplay, sbRender, renderOptions,
      sbRemoveName, sbSlot, sbDisplayObjective, sbScoreObjective, sbScorePlayer, sbScoreValue,
      scoreboardMsg, fmtScores, refreshScoreboard, createObjective, removeObjective, setDisplay, setScore,
      soundName, soundCategory, soundVolume, soundPitch, soundX, soundY, soundZ, soundMsg, playSound,
      particleId, particleX, particleY, particleZ, particleCount,
      particleBlockstate, particleColor, particleScale, particleMsg, playParticles,
    };
  },
};
