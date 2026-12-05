# 待办

<!-- 语法：- [ ] 待办 / - [x] 已完成 / - [!] 受阻: 原因 -->

- [x] 阅读交接简报与全量记录，确认任务现状
- [!] 源会话遗留的 4 条待办：所附 handoff.md 是 ZCode 启动日志，未包含简报或待办明细
- [x] 起始页隐藏“换 Agent 继续”，保留线程内切换功能（2026-12-01）
- [x] 升版本号到 0.9.2 并打 v0.9.2 标签（本地，wheel 已验证含本次修复）
- [x] 拖拽文件加入附件：整块聊天区为投放区，按路径引用加入；Linux 托盘补 GTK→JS 桥与导航守卫（2026-12-01，随 v0.9.3 发布）
- [x] 会话切换中断问题：流式状态按线程路由，多线程可并发跑，切换/停止不再串线（2026-12-01，随 v0.9.3 发布）
- [x] 托盘菜单状态行一直显示"启动中"：dbusmenu AboutToShow/信号修复（2026-12-02，随 v0.9.4 发布）
- [x] 工作目录历史条支持多选交接（一个/多个/全部来源）：胶囊改勾选 + 全选 + CTA；
  多来源走带历史视图（显式 layers，广度优先每来源都有代表），auto_layers 改按来源轮转（2026-12-02，随 v0.9.4 发布）
- [x] 自升级环境识别与 PEP 668 修复：托盘重执行透传原 venv 解释器/启动器，绝不向 `/usr/bin/python*` 执行或提示 `pip install`（2026-12-02，随 v0.9.5 发布）
- [x] 对话界面错位修复与整体视觉降噪：修底部交接栏泄漏、`CodeBu…` 误截断、侧栏无省略号、顶栏溢出与工具栏断层，顶栏按视图精简，阅读流与单框输入卡统一 820px 居中对齐（2026-12-02，随 v0.9.6 发布）
- [x] ACP 会话断线与失忆修复 + 工具调用持久化与时间线交错渲染 + 项目记忆目录改 `.session-trail/`（2026-12-02，随 v0.9.6 发布）
- [x] 审核问题 5 项全修：屏蔽 `session/load` 历史回放污染、禁止预建空白会话劫持旧线程、`resumed_fallback` 跨 `thread_config()` 兜底、`app.js` `done` 补 `if (displayed)` 守卫、重试清半截缓冲与审批后 `_touch_acp`（2026-12-02，随 v0.9.7 发布）
- [x] P0/P1/P2 深度审核 7 项全修：回滚删除重建上下文与去重气泡、系统种子与用户附件分离消除滚雪球、ACP 同线程建连锁+异步审批+取消唤醒审批、并发限流与重入保护、`[compaction-point]` 去重与隐藏、`/api/chat/file` `is_relative_to` 校验、前端流式 `response.ok`/优雅停止/尾块增量 DOM 更新（2026-12-03，随 v0.9.8 发布）
- [x] 修复 `session_trail.__version__` 硬编码 `0.1.0`：与 `update.current_version()` 统一从 `pyproject.toml` / `importlib.metadata` 解析（2026-12-03，随 v0.9.9 发布）
- [x] 换 Agent 后新 agent 失忆（外部用户截图报告）：交接提示语只落库不发模型 + 附件路径只在 resource_link 被 minimal ACP agent 丢弃——`_content_blocks` 补 `[附件文件]` 路径文本块、`start_turn` 并入全部交接提示语（2026-12-03，随 v0.9.10 发布）
- [x] CI workbench 长期红修复（11-29 起 runner 上全败、无人察觉）：断言随 v0.9.10 块布局更新 + 换 Agent 交接回归段 + 全局 CLI stub + codex 段钉死 one-shot（runner 的 npx 让 codex builder 走真 ACP 桥）+ Windows 可移植性（section-8 路径、handoff 回合守卫、temp 清理容错）+ 失败日志推送通道；2026-12-03 全矩阵（ubuntu 3.10/3.13、windows、macos）首次全绿（019fc05）
- [x] PyApp 单文件启动器独立分发：升级链识别 PYAPP 注入（启动器以 PYAPP_PASS_LOCATION 构建携带自身路径）
  走 `<启动器> self update`，PYAPP=1 无路径诚实降级不许 pip 直改 PyApp venv；publish.yml launchers job
  （linux x64/arm64、macos x64/arm64、windows x64）+ release-assets 挂 Release + README 安装章节（2026-12-04，随 v0.9.12 发布）
- [x] Rust + Tauri v2 桌面版 M1（`desktop/src-tauri/`）：内嵌 axum 后端 + 同构 SQLite/FTS5 + 9 个适配器 + notify watcher + skills/launcher/fs_list + zbus SNI 托盘 + 单实例/自启 + parity 脚本 + CI desktop job（2026-12-03，35 单测全绿，真机 743 会话全量对照通过）
- [x] Rust + Tauri v2 桌面版 M2：chat/ACP 客户端（多线程流式/审批/SSE 重放）、handoff/overlay、附件双通道与 Tauri 原生拖拽桥、quota 采集、版本更新检查（2026-12-05，M2-8 ACP e2e 6 测试）
- [x] 桌面版与 Python 版最后三处功能缺口补齐（rust 分支 ea99fd9..0386262）：① `--no-memory`/SESSION_TRAIL_NO_MEMORY 开关 + `--no-content-index` 不再连坐 chat；② `scan`/`list` CLI 子命令（list 与 Python 全字段对照一致）+ 修 SessionFilter::default limit=0 潜在 bug；③ 真实更新检查（GitHub Releases 只认 `desktop-v` tag，/api/update/status 缓存态 + check 强制查 + serve 启动后台刷新）
- [x] Rust + Tauri v2 桌面版 M3（部分）：deb 打包 package.sh + release 验证（2026-12-04，d70fc41）；AppImage（需 appimagetool）、tauri-plugin-updater 签名、Windows/macOS 验证仍待做
- [x] 0.2.0 会话管理四功能：改名/隐藏删除/单分组/标题检索（Rust 后端专属，前端 session_actions 能力开关；1121ab5..85ea409 + 8f8676f 版本号，54 测试全绿；SessionFilter::default limit=0 潜在 bug 顺手修掉）
- [x] 聊天回合内容丢失修复（线上回归：minimax 长回合输出一停就消失）：根因是 ACP 回合只在成功路径落库、中途退出内容仅存内存；da37d05 对齐 Python 收束必落库 + 9d075e8 回合内 5s 增量 checkpoint（原地更新单行，超 Python 版）；换 Agent 取消在飞回合防旧 agent 重发；丢失数据从 minimax 本地库人工捞回 3 回合（库已备份 .bak-recover-20261205）
- [x] Python 版卸载（pyapp 0.9.12）→ 桌面版 deb 0.2.0 上岗（2026-12-05）
- [x] 0.2.4-0.2.6 三连修：① 对话归并排序按字符串比较时区混排的 ISO 串，恢复导入的 +08:00 消息被排到线程末尾伪装成「重启后对话丢失」（数据完整；排序改 Date.parse + 库内归一化 UTC，555ad7b）；② 技能详情（/api/skills/detail + SKILL.md 正文，2fbb6ba）；③ 技能页布局老 bug——.shell 基类 270px 侧栏列把技能矩阵压成窄条 + 详情改右栏面板（7067374）；教训：UI 改动必须起无头实例浏览器截图验收，dpkg -i 失败别过滤输出（lastore 自动更新占锁、sudo 按终端缓存凭据都会静默失败）
- [x] 0.2.7 时间线/对话切换跳变修复：对话页对齐时间线居中骨架（同宽同缩进、270px 侧栏、同款间隙、chat-area 浮动白卡、topbar 标签常显、常驻滚动条通道消 7px 横移、断点 900→1000 对齐）；浏览器实测两视图几何差值全部为 0（d11bb32）


- [x] 0.2.3 对话侧栏线程软隐藏（⋯ 隐藏对话 + 已隐藏对话恢复面板，chat_threads.hidden 列，33157e7）+ 聊天消息时间戳（用户=发送时间；助手=结束时间+耗时，chat_messages.duration_ms 列、回合收束覆盖 created_at 修正 checkpoint 首写的中途时间，a540de2/8a68135；58 测试全绿）

- [x] 0.2.1 ACP 静默恢复失败修复（同线程同 agent 新回合无上下文）：session/load 报成功不代表真恢复、sessionId 入参兜底又让 session_changed 判不出——AcpClient 记 completed_turn，新客户端首回合有历史即注入 thread-history（宁冗余勿裸奔，ce0be5d）；
- [x] 0.2.1 对话侧栏：线程搜索（纯前端过滤）+ 条目 ⋯ 重命名/删除（/api/chat/threads/rename|delete，thread_actions 开关；线程物理删除区别于时间线会话的隐藏，6fe7d5d）
- [ ] 发布首个桌面 Release：打 `desktop-v0.2.1` tag + 上传 deb（此后应用内更新检查开始工作）；主线已切 main，PyPI 不再发版

- [ ] 处理源会话遗留的 6 条待办（详见交接简报）（来自 zcode 交接）
