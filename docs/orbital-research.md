# Orbital 项目研究：优点与 Agent 交接机制

- 研究对象：https://github.com/zqiren/Orbital（本地克隆：`/home/fwt/workspace/learn/Orbital`）
- 研究日期：2026-11-28
- 研究方法：README + 代码全量走读（重点 `agent_os/agent/`、`agent_os/daemon_v2/`、`agent_os/queue/`），所有结论均有文件路径与代码佐证
- 研究目的：为 session-trail（会话交接 + 技能统一管理）吸收设计

---

## 1. 项目定位

**"Every agent owns a session. Orbital owns the project."**——每个 agent 拥有自己的会话，Orbital 拥有项目。它把"上下文"从会话里拿出来放回本地项目文件夹，把工作单元从"会话"变成"项目"：任何一个 agent 产出或学到的，其他 agent 都能复用。核心卖点：Codex 额度用完，切 Claude Code 继续同一场对话，什么都不用重新解释。

技术形态：Python 3.11+ FastAPI 守护进程（本地 daemon）+ React 前端 + 桌面壳（pywebview + pystray）；GPL-3.0；Windows/macOS 安装包（PyInstaller，无 Python/Node 依赖）。

---

## 2. 核心优点

### 2.1 上下文管理：五类持久文件 + 严格的写入纪律

五类本应"随会话消失"的信息全部落为**项目文件夹里的普通文件**：

| 文件 | 内容 |
|---|---|
| `PROJECT_STATE.md` | 项目现在处于什么状态 |
| `DECISIONS.md` | 决定了什么、为什么 |
| `LESSONS.md` | 项目学到了什么教训 |
| `queue.json` | 任务队列（每项必须以 Completed 或 Blocked 终态收束） |
| `orbital/output/` | agent 产出物（截图/PDF/shell 输出自动落盘） |

**写入纪律**是精髓（`prompt_builder.py:592-661`、`loop.py:139-375`）：

- **运行中禁止写**——系统提示词明确告知"run 结束时 daemon 会来问你记什么"
- **record turn 机制**：每次 run 结束（及 compaction 前），daemon 注入一条 `[MEMORY]` 用户消息，把现有文件全文 + 修改过的文件清单塞给模型，让它按 `MEMORY_SHAPE_RULES`（一条 bullet + `supersedes:` 机制）决定增量
- **record turn 有硬预算**：最多 3 次 LLM 调用、6 次工具调用、只能用 read/edit/write——防止"记录"本身变成无底洞
- **预算治理**：每文件有 token 预算（如 decisions 7000/9000 soft/hard），超了走独立隐藏 editor 会话按 block id 归档到 `*_ARCHIVE.md`，归档条目可凭 id 找回

**对我们的启发**：session-trail 的交接文档目前是"交接时一次性生成"；Orbital 证明了"持续维护的项目记忆文件 + run 结束记录"是更优的形态——交接时源文件就是现成的、始终新鲜的。

### 2.2 提示词工程：三段式缓存 + 快照冻结

`prompt_builder.py` 把系统提示词分为 `cached_prefix`（身份/工具规则）/ `semi_stable`（12 个带 label 的 section）/ `truly_dynamic`（时间戳等）三段，专门为 provider 的**前缀缓存**优化——省真金白银的 token。

更精妙的是 Layer-1 记忆文件**不进 system prompt，而是作为 system row 注入对话**，且：
- `PROJECT_STATE.md` 故意排最后（它每轮被重写，放前面会打爆缓存前缀）
- 注入内容冻结为本次 run 的快照并配头 `[...snapshot taken when this run started]`；run 期间磁盘漂移只在**尾部**追加一行 `[MEMORY SNAPSHOT] ... changed on disk`（永不改前缀）

### 2.3 任务队列的 Completed/Blocked 强制闭环

这是 README 里对比表上唯一全绿的点（"任务不许悄悄漂走"）。`dispatcher.py` 三层：

1. **契约前置到 per-item header**（不在 system prompt——他们做过 12 次 LLM 对照实验，deepseek 的信号率从 0/3 提到 3/3）
2. 纯文本退出（无 verdict）→ 注入一次**纠正轮**（明确警告下次违规）
3. 再违规 → **强制 BLOCKED**（block_reason_code="contract_violation"）；另有 poison-pill 保护（interrupted ≥2 → BLOCKED）、超时（默认 1800s）、预算触发整队暂停

### 2.4 额度感知（picker 里"剩余 67%"的实现）

`quota_store.py` 的设计原则非常克制："额度只是显示数据，永不进入 transcript/session/上下文"。

- Claude Code：**push-only**——CLI 每轮自带 `rate_limit_event`，SDK 解析；"在花一轮去问之前什么都不知道"
- Codex：按需读（60s 节流单飞）+ 稀疏推送合并
- `limited + resets_at` 事实模型：只有"已知未来重置时间"才影响自动选择（`prefer_not_limited`）
- 前端诚实规则："每个数字都是剩余量（油表），没有快照 = 没有信息，绝不显示'没问题'"

### 2.5 其他工程亮点

- **多传输层驱动**：Claude 走官方 SDK、Codex 走 `app-server` JSON-RPC（协议版本钉死 + 全量 [OBSERVED] 注释）、ACP 走官方 Python SDK、通用 CLI 走 PTY 兜底——同一 `AgentTransport` 接口
- **预算（token 成本）**：append-only JSONL 台账 + "全库唯一判断点"的 guard，宁漏算不编汇率
- **凭据**：OS keychain 每卡一 item、Windows 分片存储、ChatGPT 登录走 OpenAI 官方 token-sharing 开源路线、绝不读其他工具的 saved tokens
- **自主档**：三档枚举 + 同 args hash 60s 免重复确认 + "hands-off 模式绝不挂在等人上"（180s 无响应自动拒绝）
- **spec 编号文化**：每个非显然决策都有编号（074/099/112/181/195…）与实验出处，注释即设计文档

---

## 3. Agent 之间如何交接（重点）

### 3.1 总模型：共享对话 + 各自原生线程

聊天是**一条共享对话**（管理层 + 所有 worker 共用一个 JSONL session）；每个 worker 另有自己的**原生线程**（Claude 的 SDK session、Codex 的 rollout 文件），由 `Session.sub_agent_threads` 记录 resume 身份。

**关键洞察**：worker 的原生线程里只有"对它说的话和它的回复"——聊天里其他内容（用户对别的 agent 说的话、别的 agent 的回复）它看不到。**交接的全部难题 = 把这些补给它。**

### 3.2 In-session switch（额度用完切人）的三层交接

切换本身只是一次 PATCH（改 `session.pinned_target`）。上下文交接靠三层：

**第一层：recap 块（主机制）**——`daemon_v2/recap.py`

- 范围 = 自该 worker 上一次 dispatch marker 之后的增量（resumed 线程跳过它原生已有的行）——**只传 gap，不重放全量**
- 只含用户可见消息（用户行、管理层文本、其他 worker 的完整回复）；工具行/lifecycle 行/记账行全部过滤
- **字节预算制**：`RECAP_CAP_BYTES = 60_000`，且会按接收线程**自己上报的 (context window, used)** 动态收缩（留出回复空间）；溢出时保留第一条用户消息 + "N 条省略，全文在 <聊天日志路径>" + 能放下的最新行，oldest-first 驱逐

**第二层：source-logs 路径块**——recap 之后附：

> "Previous session logs — read only when you need earlier details:"（列出各 agent 原生日志的真实路径）

"这里什么都不注入：接收者需要更早细节时自己去开文件。"——与 session-trail 的 `resource_link` 零拷贝思路完全一致，但多了一步：明确告诉接收方"什么时候去读"。

**第三层：项目记忆文件**——worker 系统提示列出五个文件的路径并声明 "They are authoritative: if they conflict with the user's immediate request, ask for clarification"。

### 3.3 Delegation（派发）的 briefing："rendered fresh on every dispatch"

`sub_agent_prompt.py` 的模块注释是设计宣言：

> "The rendered string is freshly produced per dispatch — callers MUST NOT cache it across dispatches; freshness on layer-1 file paths matters."

拼装发生在 prompt 真正出手的那一刻（队列排水时）：`recap 前言 + skills note + 首轮说明 + 任务本体`。worker 的私有记忆 `orbital/sub_agents/<slug>/MEMORY.md` 首次派发惰性创建（目标 <2KB）；非 pinned worker 禁止写 Layer-1 文件。

### 3.4 原生线程恢复的诚实性

`_determine_resume` 分派 resumed / fresh(first_spawn) / fresh(resume_failed) 三态；恢复前预检原生文件存在、用 psutil pid+create_time 防止 double-attach；Codex 撞上桌面 app 持锁时 fork 新线程。**规则 R4："fresh start 绝不能伪装成 resume"**——resume 失败必须显式告知编排者"需要重新 brief"。

### 3.5 额度感知的自动避让

`effective_pinned_target` 用 `prefer_not_limited`——自动选择时跳过"已知额度受限且直到 KNOWN 重置时间"的 agent。这把 README 的场景自动化了：额度用完不用手动切，管理层自动绕开。

---

## 4. 与 session-trail 的对照

| 维度 | Orbital | session-trail 现状 | 差距/启示 |
|---|---|---|---|
| 上下文载体 | 五类持续维护文件（run 结束 record turn 增量写入） | 交接时一次性机械拼接 | **最大差距**。应引入"项目记忆文件持续维护"形态：交接时素材永远是新鲜的 |
| 交接机制 | 共享对话 + recap 增量（字节预算 + 按接收者窗口收缩）+ source-logs 路径块 | 简报 + 全量导出附件（resource_link） | 思路同源（我们也是"路径引用零拷贝"）；可吸收：**recap 的增量 scope 与字节预算**、交接文档里附"源日志路径清单" |
| 多 agent 同会话 | 一条共享对话，pin 切换 | 一线程一 agent | 架构级差异；我们的"派生新线程"模型在 session-trail 的定位（轻量工作台）下更简单，但 picker 自动避让（prefer_not_limited）值得做 |
| 额度感知 | push/pull 双模式 + 诚实显示规则 + 自动避让 | 无 | 中期可做：先做显示（各家协议已探明），再做避让 |
| 任务闭环 | 契约前置 per-item header + 纠正轮 + 强制 BLOCKED | 无队列 | 若做任务队列，直接抄这套三层机制 |
| 传输层 | SDK/app-server/ACP/PTY 四通道统一接口 | ACP + one-shot 双通道 | 已同构；Orbital 的 PTY 兜底与协议版本钉死策略可参考 |
| 技能 | skills note 按 hash 缓存、变了才重发 | 技能矩阵 + symlink 安装 | 我们已覆盖；"按 hash 缓存增量下发"是优化项 |
| 提示词缓存 | 三段式 + 快照冻结 + 尾部漂移提示 | 无意识 | 做 ACP 长会话省 token 的关键优化，值得吸收 |
| 额度/预算/凭据 | 全都有 | 无 | 远期路线 |

## 5. 可直接落地的行动建议（按优先级）

1. **交接文档附"源日志路径清单"**（Orbital source-logs 块的等价物）：我们已有各 agent 原生记录路径（`source_locator`），在 handoff.md 末尾追加"更早细节请自行阅读"清单——半小时工作量，补齐"简报之外的完整保真"第二通道
2. **字节预算**：简报与全量导出加上限与"按目标 agent 上下文窗口收缩"（`RECAP_CAP_BYTES` + `handoff_budget_bytes` 的思路），超限时保首条+最新可放下的行
3. **项目记忆文件形态**（中期）：把"交接时生成"升级为"`session-trail/` 目录下持续维护的 PROJECT_STATE/DECISIONS/LESSONS"——record 时机可先用"交接与扫描时"，不必上 record turn 全套
4. **额度显示与自动避让**（中期）：ACP 会话里各家额度事件逐步可探（kimi/codex 先行）
5. **前缀缓存三段式**（长线）：ACP 长驻会话的 system prompt 结构化，为 provider 缓存优化

---

## 附：关键文件索引（Orbital 仓库内）

| 主题 | 文件 |
|---|---|
| 提示词三段拼装 | `agent_os/agent/prompt_builder.py` |
| Layer-1 注入/快照/压缩 | `agent_os/agent/context.py` |
| record turn | `agent_os/agent/loop.py`（139-375） |
| 记忆条目形状/预算/归档 | `agent_os/agent/memory_entries.py`、`state_blocks.py`、`memory_editor.py` |
| worker 系统提示 | `agent_os/agent/sub_agent_prompt.py` |
| **交接 recap + 源日志块** | `agent_os/daemon_v2/recap.py`、`sub_agent_manager.py`（2626-2930） |
| pin/切换路由 | `agent_os/api/routes/agents_v2.py`（patch_session）、`agent_manager.py`（wake_if_unread、prefer_not_limited） |
| 队列闭环 | `agent_os/queue/dispatcher.py` |
| 额度 | `agent_os/daemon_v2/quota_store.py`、`web/src/utils/quotaDisplay.ts` |
| 传输层 | `agent_os/agent/transports/{sdk,codex,acp_sdk,pty}_transport.py` |
