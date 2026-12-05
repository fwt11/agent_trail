# 项目决定

<!-- append-only：新决定追加在末尾，旧决定不删除 -->

- 2026-11-30 23:30 UTC 项目记忆初始化（来源：zcode sess_595ee22 交接）
- 2026-12-01 “换 Agent 继续”仅在已有对话线程内显示，起始页只用于选择初始 Agent。
- 2026-12-01 版本号策略：v0.9.1 已在 PyPI 发布，标签之后新增的 6 个提交
  （滚动条/附件查看/弹层菜单/起始页修复）统一归入新版本 0.9.2，不移动旧标签。
- 2026-12-01 拖拽附件走路径引用而非内容上传：拖入的本机文件按 `kind=path` 零拷贝加入
  （与 ＋附件 一致、无 6MB 限制）；只有拿不到路径的 File（Chrome/WebView2、粘贴）才走内容上传。
- 2026-12-01 Linux 托盘窗口由 `tray/app.py` 的 `_bind_file_drop` 负责：GTK→JS 桥交付真实路径，
  并用 decide-policy 把窗口钉在 127.0.0.1（拖拽落点竞争时 WebKitGTK 会直接导航到 file://）。
  依据是实测：WebKitGTK 2.54 的 drop 事件 `files` 为空、`text/uri-list` 被清空，只有 `text/html`
  的链接文本还带 file:// 地址（页面侧仅作无桥兜底）；目标刚变化的那次更新不派发 dragover。
- 2026-12-01 文件夹暂不支持作为附件：托盘侧拦下并提示，服务端 `/api/chat/send` 对 `kind=path`
  校验必须是存在的文件（否则 409 `attachment not found`）。
- 2026-12-01 聊天流式状态改为按线程路由（此前是全局单例，切线程即"停"）：`chatState.streams`
  以 threadId 存进行中回合（taskId/SSE abort/累计思考与正文），事件只在"正在查看该线程"时写
  DOM，切走照常累计、切回由 `selectThread` 用缓冲恢复；发送/停止按钮跟随所看线程
  （`syncComposerState`），停止只取消所看线程的任务。后端本就每线程独立 ACP 会话，支持并发，
  无后端改动。实测确认：旧代码里回合并不会被杀，是 UI 渲染泄漏 + 视图重建让它"看起来停了"。
- 2026-12-01 审批轮询（request_permission）同样按线程独立轮询，卡片只在查看对应线程时渲染。
- 2026-12-02 托盘 dbusmenu 按 spec 补齐刷新语义：AboutToShow 用 dirty-flag 答复（revision !=
  上次被面板 GetLayout 的 revision），set_menu 发 LayoutUpdated(revision, 0)，ItemsPropertiesUpdated
  签名修正为规范的 a(ia{sv})as（原先多带 revision 且从未发 LayoutUpdated）。起因：dde 面板只在
  注册时 GetLayout 一次，此后全信 AboutToShow=False 用缓存，菜单状态行永远停在注册瞬间的
  "启动中"（服务实际早就在跑）。
- 2026-12-02 工作目录历史条（起始页交接）改为来源多选模型：胶囊勾选（一个/多个/全选）+ CTA；
  单来源保持简报/视图两种模式，多来源仅"带历史视图"且显式传 layers（广度优先：每来源先取
  最近会话保证代表，再轮转补至 ≤8 层，不依赖 auto_layers 兜底以免无视用户选择）；auto_layers
  本身也从纯时间截断改为按来源轮转。多来源合并简报暂不做（简报构建器是单会话的）。
- 2026-12-02 自升级（`update.py` + `tray/app.py`）以“包实际安装环境”为唯一目标，绝不向系统 Python
  写入或提示 `pip install`：修正 PEP 668 标记路径为 `stdlib / "EXTERNALLY-MANAGED"`（同时 venv 不受
  基环境标记阻拦），托盘 `_reexec_with_system_python` 透传 `SESSION_TRAIL_ORIGIN_PYTHON` /
  `SESSION_TRAIL_ORIGIN_BIN`，升级计划按 原解释器/原启动器 → `site-packages` 所属环境 → `PATH` 启动器
  → 当前可写非重执行环境 解析，且任一候选目标均校验可写与非 PEP 668 受管；无法定位安全环境时返回
  `None`，`manual_hint()` 提示在虚拟环境/pipx 中升级，不再拼出 `/usr/bin/python3 -m pip ...`。
- 2026-12-02 对话视图与顶栏整理：修 5 处错位/泄漏 Bug 并统一视觉降噪——`setChatMode("thread")`
  显式隐藏 `#workdir-history`（CI 第 13 节加回归断言）；顶栏按 `body[data-view]` 只在时间线显示
  扫描元数据、刷新改为 32px 图标按钮并收紧顶栏至 56px；侧栏 `.thread-list` 补 `minmax(0, 1fr)`
  恢复省略号并将「新建对话」降噪为白底卡片按钮；`.chat-header` 去冗余 eyebrow 改为居中 820px
  内层左对齐、移除 `.chat-context` 的 `max-width: 55%` 修复 `CodeBu…` 误截断；对话区铺纯色底
  遮蔽网格并将页眉/消息流/单框输入卡收束到同一 820px 中轴；工具栏统一轻量 chip 风格、将切换区
  改为「当前 Agent」+ 当前选中 Agent（图标+名称+下拉切换），流式期间「停止」原位替代「发送」；
  起始页移除「试试这些指令」示例区块，仅保留问候、Agent 选择、输入框与工作目录/交接区。
- 2026-12-02 ACP 稳定续接与回收保护：`acp.py` 的 `load_session` 以入参 `acp_session_id` 作为
  `_adopt_session` 兜底（解决 CodeBuddy/Kimi 等遵循 ACP 规范不在 `session/load` 响应里回传
  `sessionId` 导致 `client.session_id=None` 进而误触发 `session/new` 失忆的问题）；`chat.py`
  的 `_reap_idle_clients` 跳过仍有活跃回合的线程并在流式更新/审批事件中刷新 `_touch_acp()`，
  防止 10 分钟空闲回收误杀长任务；若底层会话真失效重建，自动将已有 `chat_messages` 物化为
  `thread-history.md` 注入新会话，避免失忆退回最初交接起点。
- 2026-12-02 回合过程持久化与按时间交错渲染：`chat_messages` 新增 `blocks_json` 列，
  `_TurnBase._record_block` 按真实顺序记录 `thought` / `tool`（按 `toolCallId` 原地更新最终
  状态）/ `text`；前端流式（`stream.blocks`）与历史（`blocks_json`，旧消息自动从 `thinking`
  + `text` 合成）共用同一渲染管线，将相邻思考与工具调用折叠为紧凑可展开的 `.chat-process`
  过程块，与正文结论按时间穿插展示，切线程和聊完刷新不再丢失工具历史。
- 2026-12-02 项目记忆目录改为隐藏目录 `.session-trail/`：`project_memory.py` 新建统一写
  `<workdir>/.session-trail/`，通过 `resolve_memory_dir` 平滑兼容读取/沿用已有旧项目中的
  `session-trail/` 目录，避免同一项目并存两套目录；本仓库已同步迁移至 `.session-trail/` 并更新
  `AGENTS.md`/`CLAUDE.md`/`KIMI.md`。
- 2026-12-02 ACP 续接与多线程审核加固：`_ensure_acp_client` 在 `start()` / `load_session()`
  期间使用空 `on_update`/`on_permission` 回调，完成后再经 `_bind_client` 挂载真实回调（屏蔽
  CodeBuddy 等在 `session/load` 返回前全量回放历史通知污染新一轮）；仅 `not thread.acp_session_id`
  的新线程复用 `_pending_sessions`（防空白预建会话劫持旧线程）；`load_session` 失败回退
  `new_session` 时置 `client.resumed_fallback = True` 一次性标记，解决 `thread_config()` 提前
  落盘新 ID 导致漏注 `thread-history.md`；重试前清空半截缓冲、审批 `finally` 补 `_touch_acp`；
  前端 `app.js` `done` 事件补 `if (displayed)` 守卫防止后台线程覆写当前查看线程的直播气泡。
- 2026-12-03 P0/P1/P2 深度审核 7 项加固：
  1. `delete_messages_from` 不额外追加伪消息，而是记 `_needs_history_recovery` 并在新会话首轮
     结合 `_has_prior_conversation` 自动物化注入 `thread-history.md`（重启亦生效），前端
     `regenerateFrom` 删后先 `selectThread` 清除旧气泡；
  2. 拆分 `SYSTEM_SEED_NAMES` 与用户附件：`chat_messages` 只存用户本轮附件，彻底消除附件滚雪球
     与满 8 个锁死线程，系统种子仅在无活跃会话引用（首轮）随 prompt 注入；
  3. `_ensure_acp_client` 按 `thread_id` 加细粒度初始化锁防并发双起进程；`acp.py` 将
     `session/request_permission` 派发到后台线程避免阻塞 `_read_loop`，取消回合时通过
     `_cancel_thread_approvals` 立即唤醒挂起审批；
  4. `start_turn` 原子占位补齐同线程防重入、`MAX_CONCURRENT_TASKS=4` 并发限流与 `_prune_locked()`；
  5. `[compaction-point]` 改为自上次 marker 起每满 200 条非系统消息落一次，前端渲染跳过内部 marker；
  6. `/api/chat/file` 改用 `Path.is_relative_to()` 封堵同前缀兄弟目录与符号链接绕过；
  7. 前端 `consumeTaskStream` 校验 `response.ok`、`stopChat` 等待自然收束（4s 兜底 abort）、
     流式改尾块增量更新保留前序 DOM 节点与文本选中。
- 2026-12-03 换 Agent 交接失忆修复（外部用户实测：新 agent 回“这是对话的开始，没有之前的上下文”
  后到处找记忆文件）：两个叠加缺口——①交接提示语（“你刚接手本线程…请先阅读附件 thread-history.md…”）
  只落库不发模型，agent 实际只收到用户下一句话（如“继续”）；②附件路径只在 `resource_link` 块里，
  最小实现的 ACP agent 会静默丢弃非文本块，模型无从得知文件在哪。修复：`_content_blocks` 有附件时
  追加纯文本 `[附件文件]` 绝对路径块（对齐 one-shot 通道既有惯例；支持 resource_link 的 agent 只多
  读一次，无碍）；`start_turn` 种子并入时按 `HANDOFF_NOTE_MARK`（“请先阅读附件”）识别全部系统交接
  提示并入本回合 prompt（覆盖换 Agent / 起始页 handoff / 会话视图三处，同时不再受“只取首尾种子”漏
  掉中间提示语的限制）。落库仍是用户原话，仅发往 agent 的 prompt 增补。假 ACP agent 端到端验证：
  修复后提示语+路径+resource_link 三样齐达；反向对照撤掉修复后同场景复现“agent 只看到‘继续’”。
- 2026-12-03 CI workbench 步骤长期红（11-29 起全部失败、发布不受影响因此未被发现）根因：Actions
  runner 无真实 agent CLI，blocks_json / 回滚删除段的 `create_thread("codex")` 只需可执行文件存在
  （不跑 agent），但 `resolve_executable` 找不到即抛 executable not found；本机有 mise 装的 codex
  才一直本地全绿。修复：workbench 脚本开头建进程级持久 stub 目录，为所有 CHAT_BACKENDS 可执行名
  放 no-op 桩并前置 PATH；行为敏感段落（5/7/9/10）各自更聪明的 stub PATH 更靠前按序遮蔽。诊断手段：
  docker python:3.10-slim / 3.13-slim 精确复现 runner 失败与修复（GitHub 注解行号是“步骤尾行-88”
  的固定锚点，不携带失败行；匿名拿不到 Actions 日志正文）。补发 stub 后 runner 仍红，给 workbench
  脚本加 `sys.excepthook` 把 traceback 以 `::error::` 工作流命令发成注解才拿到真失败：全局 stub 让
  `which("codex")` 为真而 runner 自带 npx，codex builder 转投 `npx -y @agentclientprotocol/codex-acp`
  桥，第 5 段（one-shot 桩回包测试）在 session/new 收到 codex 未登录的 Authentication required——
  该段显式 `acp_command_builder=None` 钉死 one-shot（假 npx 注入容器模拟验证）。教训：stub 桩会改变
  `shutil.which` 的可用性判定，给“存在性检查”放桩时必须排查所有以 `which` 该名字为开关的分支。
- 2026-12-03 诊断通道沉淀：workbench 失败时 `sys.excepthook` 把 traceback 写入仓库目录
  `_ci_failure.log`，failure 门控步骤推到 `ci-debug-log` 分支（需 `permissions: contents: write`），
  纯 git 协议读取、不占 API 配额（共享出口 IP 的匿名 API 配额长期耗尽）；Windows 侧补齐可移植性：
  section-8 断言用 tempfile 路径 + `Path.as_uri()` 对齐、handoff 段回合测试挪进 posix 守卫、持有
  SQLite 的 with 块加 `ignore_cleanup_errors=True`（Windows 删打开中的文件会掩盖真实错误）。全矩阵
  （ubuntu 3.10/3.13 + windows 3.13 + macos 3.13）首次全绿于 019fc05。
- 2026-12-04 PyApp 单文件启动器作为 Python 版独立分发渠道（与 Rust/Tauri 桌面版 M3 的 deb/AppImage +
  tauri-plugin-updater 并存：前者面向 Python 版 CLI/托盘用户，后者面向 Rust 桌面版）。机制要点：
  本项目启动器以 PYAPP_PASS_LOCATION=true 构建，使运行时注入的 PYAPP 变量携带启动器可执行文件路径
  （默认只注入 1），session_trail.update 的 `_pyapp_launcher()` 据此生成 `<启动器> self update`
  升级命令（PYAPP=1 无路径时不许 pip 直改 PyApp 托管的 venv，诚实降级）；构建时 PYAPP_PROJECT_VERSION
  只管首次安装，self update 从 PyPI 取最新，启动器二进制与版本无关，版本更新仍走既有 tag→PyPI 流水线；
  publish.yml launchers job（linux x64/arm64、macos x64/arm64、windows x64）needs publish（首次引导
  从 PyPI 装包必须等发布成功）+ release-assets 挂 GitHub Release。升级 pyapp 本体时把 workflow 的
  PYAPP_SOURCE_URL 换成钉住的版本号，避免 latest 漂移。
- 2026-12-03 Rust + Tauri v2 桌面版架构决策（M1）：
  1. 代码放本仓库 `desktop/src-tauri/` 子目录，与 Python 版共存；`build.rs` 每次构建从
     `src/session_trail/static/` 同步前端到 `ui/`（单一事实源，前端零改动复用）；
  2. 后端内嵌 axum 回环 HTTP 服务（`127.0.0.1` 随机端口 + 32 字节随机 key + Host/key/POST Origin
     三层校验），Tauri 窗口加载 `http://127.0.0.1:{port}/?key=...&lang=...` 并配 `on_navigation`
     回环守卫；`chat_enabled: false` 驱动前端自动隐藏聊天入口（M1 不含聊天，M2 承接 ACP/chat/handoff）；
  3. 数据层复用 `~/.session-trail/index.sqlite` 与 Python 版完全同构的 SQLite schema（含 FTS5 +
     墓碑 + 幂等迁移），两版可互换查看历史（不同时运行）；
  4. Linux 托盘不用 Tauri 内置 libappindicator（Deepin 23 不渲染），改用 `zbus` 自写
     `StatusNotifierItem` + `com.canonical.dbusmenu`（`tray_sni.rs`，保总线名注册、`AboutToShow`
     dirty-flag、`LayoutUpdated` + `ItemsPropertiesUpdated` 双通道）；单实例走
     `tauri-plugin-single-instance`，开机自启走 `tauri-plugin-autostart`。
- 2026-12-05 桌面版更新检查不走 PyPI/tauri-plugin-updater：deb 单二进制无安全自升级通道，改为查本仓库 GitHub Releases 且只认 `desktop-v` 前缀 tag（Python 版裸 vX.Y.Z 不受影响）；`SESSION_TRAIL_UPDATE_URL` 可覆盖端点，`SESSION_TRAIL_NO_UPDATE_CHECK` 关启动后台刷新，永不静默自动更新——`update` 命令只打印手动 dpkg -i 提示
- 2026-12-05 桌面版 `--no-content-index` 不再连坐关闭 chat（对齐 Python 语义：正文索引关闭时chat still works）；项目记忆由 `--no-memory`/`SESSION_TRAIL_NO_MEMORY` 单独开关
- 2026-12-05 会话改名/隐藏/分组是 Rust 版专属功能（用户拍板不做 Python 版）：会话行由扫描器全列覆盖 upsert，用户改动放独立 session_overlays/session_groups 覆盖层免疫重扫；删除=隐藏（源文件不动，agent 不受影响）；前端经 /api/status 的 session_actions 能力开关优雅降级，双版本共用前端互不破坏
- 2026-12-05 应用内聊天持久化纪律（教训）：流式内容只存内存等于没存——收束必落库 + 回合内 5s checkpoint 原地更新（对齐各 agent CLI 逐事件落盘的习惯）；应用共享 SQLite，Python 版升级时不应引入依赖 Rust 专属列/表的行为
- 2026-12-05 **Python 版停止维护，主线切换到桌面版**（用户拍板）：rust 分支合入 main（a796d16，21 提交，记忆冲突取并集）；ci.yml 删 Python 测试矩阵只留 desktop job、删 publish.yml（PyPI/PyApp 管线退役）、README 中英双语声明存档（a564616）。Python 代码保留在 src/ 不删——src/session_trail/static/ 是桌面版共享前端的单一事实源（build.rs 同步依赖），其余 Python 模块仅作历史参考。此后开发直接在 main 进行，桌面版发版打 desktop-vX.Y.Z tag；rust 分支留作历史指针
