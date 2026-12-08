# 项目状态

- 初始化：2026-11-30 23:30 UTC（由 zcode sess_595ee22 的交接创建）
- 来源会话简报见交接线程附件

> 2026-12-02：记忆目录从 `session-trail/` 更名为隐藏目录 `.session-trail/`（本仓库自身已迁移）；
> 新建项目统一用 `.session-trail/`，旧项目保留 `session-trail/` 时由 `resolve_memory_dir` 兼容读取。

## 当前状态

- 起始页不再显示“换 Agent 继续”入口；已有对话线程内仍保留切换 Agent 功能。
- 已加入 CI 回归断言，并通过构建、引擎/工作台检查、隔离 wheel 冒烟及 Chrome 端到端交互验证。
- Chrome 端到端验证含反向对照：撤掉修复后同一脚本在“线程 → 新建对话”步骤复现控件残留，修复后隐藏。
- 拖拽加入附件已实现（2026-12-01）：整块聊天区为投放区，拖入的本机文件按路径引用加入；
  Linux 托盘补了 GTK→JS 路径桥与导航守卫。在 Xvfb 下用真实 WebKitGTK 2.54 + GTK 拖源做了
  端到端验证（有桥/无桥两种模式：输入框内、输入框外、文件夹、文本、发送 payload、服务端校验）。
- 会话切换“停会话”问题已修（2026-12-01）：根因是前端流式状态全局单例（渲染不按线程路由、
  selectThread 重建视图丢直播内容、发送键被旧全局守卫吞掉、停止键误伤其他线程任务）；
  已改为 `chatState.streams` 按线程路由。用假 ACP agent（慢速流式）+ 真实 UI 端到端验证：
  切走视图不泄漏、切回恢复累计内容、B 可在 A 运行时并发发送、停止只取消所看线程、
  后端回合全程不受切换影响。CI 引擎/工作台单测本地通过，wheel 可构建。
- 以上两项已随 v0.9.3 发布（2026-12-01：提交 6fcd0d7 + bump ddc923a，标签 v0.9.3 推送触发
  PyPI 发布）。未覆盖：Windows/macOS 的 pywebview 后端（依赖页面侧 `dataTransfer.files`
  路径，未在真机验证）。

## 下一步

- 2026-12-02：v0.9.4 发布（托盘菜单"一直显示启动中"修复 + 工作目录历史条来源多选交接）。
- 2026-12-02：v0.9.5 发布（自升级定位原安装环境 + PEP 668 检测修正，托盘重执行透传原 venv 解释器/启动器，绝不向系统 Python 执行或提示 pip install）。
- 2026-12-02：v0.9.6 发布（对话界面整理与 5 处错位修复 + ACP 10 分钟断线/续接失忆修复 + 工具调用持久化与时间交错渲染 + 项目记忆目录迁至隐藏 `.session-trail/`）。
- 2026-12-03：v0.9.7 发布（ACP 审核 5 项加固：屏蔽 `session/load` 历史回放污染、禁止预建空白会话劫持旧线程、`resumed_fallback` 跨 `thread_config()` 兜底、`app.js` `done` 补 `if (displayed)` 守卫、重试清半截缓冲与审批后 `_touch_acp`）。
- 2026-12-03：v0.9.8 发布（深度审核 7 项加固：回滚删除上下文重建与去重气泡、系统种子与用户附件分离消除滚雪球、ACP 同线程建连锁+异步审批+取消唤醒、并发限流与重入防护、`[compaction-point]` 去重隐藏、`/api/chat/file` `is_relative_to`、前端流式 `response.ok`/优雅停止/尾块增量更新）。
- 2026-12-03：v0.9.9 发布（`session_trail.__version__` 与 `update.current_version()` 统一改为以 `pyproject.toml` / 包元数据为单一真相源，消除硬编码 `0.1.0` 滞后）。
- 2026-12-03：v0.9.10 发布（换 Agent 交接失忆修复：交接提示语并入发往 agent 的 prompt、附件路径以纯文本 `[附件文件]` 块随 resource_link 双通道下发，外部用户实测复现的失忆问题）。
- 2026-12-03：CI 全矩阵首次全绿（11-29 起 20+ 次全败→修复：CLI stub + codex one-shot 钉死 + Windows 可移植性 + 失败日志分支通道），Linux 的 workbench 段新增换 Agent 交接回归断言。
- 2026-12-03：v0.9.11 发布（CI 加固全部随版：回归断言、stub、可移植性、失败诊断通道；产品代码与 v0.9.10 一致）。
- 2026-12-04：v0.9.12 发布（PyApp 单文件启动器独立分发：升级链识别 PyApp 走 `<启动器> self update`，
  publish.yml tag 触发 5 平台启动器构建挂 GitHub Release，README 安装章节）。
- 2026-12-03：Rust + Tauri v2 桌面版 M1 在 `desktop/src-tauri/` 完成并随 `rust` 分支提交（58e4556；含 9 适配器、同构 SQLite/FTS5、notify watcher、zbus SNI 托盘、单实例/自启、parity 对照脚本、CI desktop job；35 单测 0 警告全绿，真机 743 会话与 Python 版 100% 数量/字段对齐）。
- 2026-12-03：M2 进行中（WIP，`rust` 分支）：`chat/acp.rs`（tokio JSON-RPC over stdio 客户端，权限回写不阻塞读循环）、`chat/parsers.rs`（7 家 one-shot argv/行解析 + user_path_dirs 登录 shell 求值）、store 聊天 CRUD、ChatThread/ChatMessage 模型已就位，cargo check 0 错误；待写 `chat/manager.rs`（回合状态机/SSE 重放/审批/限流/回收）、/api/chat/* 端点、handoff/quota/拖拽桥。
- 等待新的产品反馈。
- 2026-12-06：全面提升计划（架构/UI·UX/用户三视角评审 → 分阶段执行）启动并完成**阶段 0（0.2.8）**：P0 四个前端 bug 修复（技能表局部刷新崩溃、i18n 字典污染、IME 回车误发、tauri.conf 版本漂移）+ 交接「润色」开关完整移植到 Rust（try_polish + async create_handoff_thread + 4 个 e2e）+ 发布工程（真仓库确认 fwt11/agent_trail、release.yml、双语 README 重写、bump 0.2.8）；cargo test 62/62 全绿 + 无头实例浏览器验收通过。**待用户确认后打 desktop-v0.2.8 tag 发布首个桌面 Release**（激活应用内更新检查）。
- 2026-12-06：**阶段 1（P1 接线）完成并装机**：额度油表点亮 / underlay 接线（M2-7）/ 审批可见性 / 时间线指纹跳过+展开态回放 / 聊天滚动尊重 / 错误码化 / desktop.log——七项全部 API+浏览器实测通过。另按用户截图反馈完成两处布局平衡修复（时间线左缩进收窄、技能表列宽封顶收紧），对话页骨架未动。0.2.8 deb 已装机上岗（含全部阶段 0+1 成果）。package.sh 静默过期 bug（--target-dir 缺失致旧二进制入包）已修。环境教训见 TASKS.md。阶段 2（暗色模式、设置后端、导出/备份、确认框统一、托盘对齐、handoff 测试+parity 扩展、快捷键）待启动；desktop-v0.2.8 tag 发布仍待用户点头。
- 2026-12-06：**首个桌面 Release 发布成功**：desktop-v0.2.8（tag → 5ec3f49，release.yml 自动构建 deb 5.6MB 挂 GitHub Release，CI 同提交绿）。发布过程中修掉 CI 自 12-05 全线红的根因（e2e 隐式依赖真机 CLI）+ build.rs rust-embed 重编问题。用户桌面 0.2.8 已装机。应用内更新检查自此有真实数据源。阶段 2（暗色模式、设置后端+设置页、导出 Markdown、备份/清理、确认框统一+弹层 a11y、托盘对齐、handoff 测试+parity 扩展、快捷键）待用户确认启动。
- 2026-12-08：**0.2.11 审批/断流三连修 + 归档功能入版**（事故复盘驱动）：①审批 300s 超时从 `cancelled` 杀整回合改为自动 reject_once + 对话流系统提示（14:50 "agent 自己停了"实为超时误杀，chat_approvals 表实锤）；②content_tick/update_tick 拆分 + 15s 停滞巡检 + 回合级日志埋点还账（codebuddy 攒 session/update 等权限才冲刷致断流 7 分钟零告警，agent 侧根因我方不可修但已可观测）；③notify.rs 桌面通知（Linux zbus，win/mac 待真机）+ selectThread 打开线程即轮询审批（原只在发消息时启动）；④审批卡挪进 composer 输入框上方（用户反馈）+ 暗色 notice 令牌；⑤前一 codebuddy 会话完成的归档功能（右键菜单 + 已归档分组找回）随版入库并浏览器实测通过。66/66 测试绿（+1 超时续回合 e2e）。tag desktop-v0.2.11 触发发布。
