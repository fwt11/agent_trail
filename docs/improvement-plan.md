# 差距提升计划：对标 Orbital（0.7 → 1.0）

- 日期：2026-11-29
- 依据：[Orbital 研究文档](orbital-research.md)
- 原则：保持 session-trail 的定位（**轻量本地工作台 + 零依赖**），不做 Orbital 的全量复刻——吸收与定位相符的设计，放弃与管理层编排器定位冲突的部分

## 现状小结

已对齐：ACP 六通道、真流式/思考流/工具步骤、配置切换、附件零拷贝、技能矩阵、会话交接（分层交付）、托盘 PATH 修复。
主要差距（按影响排序）：上下文载体（一次性拼接 vs 持续记忆）、额度感知、交接增量与预算、提示词缓存、任务闭环。

---

## 第一期（0.7.x）：交接体验补强 —— 小工作量高回报

### 1.1 交接文档追加「源日志路径清单」⏱ 半天

Orbital 的 source-logs 块（spec 128）：列各 agent 原生日志真实路径，"需要更早细节自行阅读，这里什么都不注入"。

- `handoff.py`：`build_handoff`/`build_handoff_from_thread` 末尾追加 `## 源记录路径` 清单
  - 源会话：`source_locator`（已有）+ 各家原生线程目录（kimi wire.jsonl、codex rollout、claude transcript、zcode/opencode 的 message 库文件）
  - 线程交接：聊天库路径 + 上一级 `parent_ref` 链
- 简报措辞与 Orbital 对齐："需要更早细节时自行阅读，此处不注入内容"
- 验收：交接文档含路径清单；目标 agent 可凭路径找到原生日志

### 1.2 交接与全量导出的字节预算 ⏱ 1 天

Orbital 的 `RECAP_CAP_BYTES`（60KB）+ `handoff_budget_bytes`（按接收线程窗口收缩，保首条+最新）。

- `handoff.py` 常量化预算：简报默认 60KB；`transcript.md` 200KB 上限
- 溢出策略对齐 Orbital：**保第一条用户消息 + 能放下的最新消息 + "N 条省略，全文见源记录路径"**（oldest-first 驱逐）
- 目标窗口收缩暂用静态映射（claude 200K / kimi 256K / minimax 待探 / one-shot 8K），ACP `session/new` 后如返回窗口信息则用之
- 验收：构造 500 条消息的超大会话，导出受控、首条保留、省略说明存在

### 1.3 交接的"源 agent 润色"开关 ⏱ 1 天

- 详情/线程交接模态加勾选项「让源 agent 先写交接摘要（可用时）」
- 实现：源 agent 可用（`resolve_executable` 命中且支持 one-shot `-p`）时，先向源会话发"为本次交接写一份状态简报"的提示词，捕获输出替换机械简报的"最近对话"段；失败/超时（60s）自动回退机械简报并如实提示
- 验收：kimi（真机）与不可用 agent 两路径

---

## 第二期（0.8）：项目记忆文件 —— 上下文载体升级 ⏱ 2 周

对标 Orbital 五类文件，收敛为 **session-trail 版三件套**（放项目根 `session-trail/` 目录，用户可 `--no-memory` 关闭）：

| 文件 | 内容 | 对应 Orbital |
|---|---|---|
| `session-trail/PROJECT.md` | 项目状态：现在处于什么状态、下一步 | PROJECT_STATE.md |
| `session-trail/DECISIONS.md` | 决定与理由（append-only bullet，`supersedes:` 机制） | DECISIONS.md |
| `session-trail/TASKS.md` | 待办与状态（含 Completed/Blocked 终态语义） | queue.json 的轻量文件版 |

### 2.1 读取与展示
- 扫描时读取（不进正文索引，独立解析）；控制台项目详情/交接简报展示
- 交接简报的"记忆与计划文件清单"自动纳入三件套

### 2.2 写入（第一版：交接驱动）
- 交接创建新线程时：若三件套不存在则从源会话素材**初始化**（状态/待办填充）
- 交接收束时：把目标线程的对话增量**追加**进 TASKS.md（由用户确认后写入，第一期不做 record turn）

### 2.3 写入（第二版：回合结束记录）
- ACP 回合结束（done 事件）后，向 agent 发一条系统级"记录"提示（Orbital record turn 的简化版：带当前文件全文 + 条目规则 + 硬预算 2 次调用）
- 需 ACP 会话存活；one-shot 通道不支持（如实降级）

### 2.4 诚实边界
- 各 agent 原生记忆（CLAUDE.md/AGENTS.md）**不迁移不改写**——三件套是 session-trail 层的项目记忆，与原生约定共存（简报里两者都列）

---

## 第三期（0.9）：额度感知 + picker 避让 ⏱ 2 周

对标 Orbital quota_store（"额度只是显示数据，永不进入上下文"）。

### 3.1 事实模型
- `quota.py`：`{source: {limited: bool, resets_at: str|None, windows: [{kind, used_pct, resets_at}], observed_at}}`
- 采集路径按 agent 探明度分阶段：
  - claude-code：one-shot 回合的 stream-json `rate_limit_event`（Orbital 证实 push-only，零额外调用）
  - codex：ACP 适配器的 `account/rateLimits/read`（60s 节流）
  - kimi/minimax：ACP 会话事件里探测额度信号（协议未证实则诚实标"未知"）
- 持久化 `quota-state.json`；`observed_at` 过期即失效（诚实：无快照 = 无信息）

### 3.2 UI
- Agent 胶囊/选择器显示剩余量（油表规则：显示 LEFT 而非 used；无快照显示"未知"，绝不显示"正常"）
- 交接/新建对话框：`prefer_not_limited` 默认选中未受限 agent

### 3.3 隔离原则（同 Orbital 的设计思路，独立实现）
额度数据不进消息、不进索引、不进交接文档——纯显示与选择。

---

## 第四期（1.0）：提示词缓存 + 长会话治理 ⏱ 2 周

### 4.1 ACP 会话提示词三段化
- 启动 agent 的系统/首段提示按 `cached_prefix / semi_stable / dynamic` 组织（内容少时收益有限，先做结构预留）
- 交接上下文只追加在**尾部**（Orbital：漂移提示永不改前缀）

### 4.2 会话治理
- 回合结束的记忆记录提示（若二期 2.3 未做则并入）
- 长会话 compaction 预留：对话历史超阈值时的摘要策略（先记录触发点，策略后定）

### 4.3 任务队列（可选，独立决策点）
- 若引入队列，直接采用 Orbital 三层闭环：per-item 契约 header → 纠正轮 → 强制 BLOCKED；`TASKS.md` 作为队列的文件形态

---

## 明确不做（与定位冲突）

- 管理层编排器（manager loop + sub-agent 派发树）：session-trail 是轻量工作台，不接管 agent 循环
- 静默自动升级 / 全自主模式
- 云 relay 远程监督、WSS 隧道（本地优先原则）
- PTY 屏幕抓取兜底（无协议的 agent 保持"跳回终端"诚实降级）
- token 台账与预算 enforcement（各家 CLI 已有成本显示；引入即维护负担）

---

## 里程碑与验收

| 期 | 版本 | 验收标准 |
|---|---|---|
| 一 | 0.7.x | 交接文档含源记录路径清单与预算控制；润色开关两路径可用；CI 全绿 |
| 二 | 0.8 | 真实项目目录出现三件套；交接自动填充；`--no-memory` 关闭生效 |
| 三 | 0.9 | 胶囊显示剩余量（有数据的 agent）；交接默认避让受限者；额度数据不进任何上下文 |
| 四 | 1.0 | 长会话不因提示词结构劣化缓存；若做队列，BLOCKED 闭环可用 |

每期独立可发布；第一期完成后即可发 0.7.1。
