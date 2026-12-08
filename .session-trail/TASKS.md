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
- [x] 0.2.8 阶段 0（全面提升计划 P0，2026-12-06）：①技能表修复——loadSkills/renderSkillsTable 抽共享 buildSkillRow（修 `result` 越界崩溃，且局部刷新保留安装/移除按钮）；②i18n 修复——zh 字典 135-154 的 20 个英文值键复位中文、同批键补进 en 字典、privacy.note 双字典去重；③IME 防误发——Enter 补 isComposing + keyCode 229 兜底；④tauri.conf.json 版本同步 0.2.8。
- [x] 0.2.8 polish 完整移植（交接「润色」开关复活）：manager 新增 async try_polish（跳过 zcode/claude-stdin，60s 超时，<40 字回退，逐行容错解析 stream-json/纯文本，与 Python _try_polish 同语义）+ create_handoff_thread 改 async 加 polish 参数（成功整份替换 brief、失败注入降级标注、`__thread__` 源跳过）+ chat_handoff 解析 polish；前端零改动。4 个新 e2e（成功替换/过短回退+标注/线程源跳过/polish=false 回归）5/5 绿；顺带修掉 setup_env 假桩 PATH 少 `/bin` 段的潜伏 bug（真 kimi 曾混入测试，见 PROJECT 教训）。
- [x] 0.2.8 发布工程：git remote 确认真仓库 = `fwt11/agent_trail`（update.rs 本就正确；README 旧链接 session_trail 已改）；新增 .github/workflows/release.yml（desktop-v* tag 触发 → package.sh → deb 挂 Release）；双语 README 安装章节重写（桌面版 deb/源码构建为「桌面版安装」主段，pip/PyApp 缩为存档指引，版本更新 bullet 改 desktop-v 口径）；Cargo.toml bump 0.2.8。
- [x] 0.2.8 阶段验收：cargo test 全量 62/62 绿；无头 serve + 浏览器实测——v0.2.8 顶栏、时间线 558 卡片、技能表初始+局部刷新路径（无异常、按钮保留）、组合回车与 229 不触发发送（0 次 API）、zh/en 双语零裸键名（修复前 en 显示裸键名/zh 显示英文）。**待用户确认后打 desktop-v0.2.8 tag 触发发布。**
- [x] 0.2.8 阶段 1（全面提升计划 P1 接线，2026-12-06）：①额度油表点亮——capabilities 按 source 附 quota::snapshot（无快照=无字段，诚实缺省），注入假快照实测胶囊显示「28%」；②underlay 接线（M2-7）——/api/chat/thread 读 overlay_ref.layers → collect_underlay，实测 overlay 线程返回 187 条真实历史 + 「以下开始为当前对话」分隔线渲染；③审批可见性——store.pending_approval_counts 聚合 + threads 附 approvals_pending + 侧栏 meta 行锈红「N 条待审批」+ 决议后本地即时同步（sqlite 造数实测 1）；④时间线指纹跳过（30s 心跳不再全量重建）+ 工作段展开态 Set 回放；⑤聊天滚动 near-bottom 门控 5 处（自发送/初开线程仍强制滚底）；⑥错误码化——chat_error 集中映射 9 个稳定 code + api() 按码换译（errcode.* 双语，实测 409 带 code=session_not_found）；⑦desktop.log——零依赖文件日志（1MB 轮转、serve --verbose / SESSION_TRAIL_VERBOSE 镜像 stderr、GUI 失败落盘，实测写入）。62/62 测试绿 + 装机版浏览器验收全过。
- [x] 0.2.8 布局平衡两连修（用户截图反馈驱动）：①时间线收窄左缩进列（日期 112→88、时间轴 63→46、间隙收紧，time-rail 圆点/竖线按 12px 间隙重定位），卡片左缘前移 ~55px；②技能表收窄（agent 列 minmax(96px,1fr)→封顶 120px、名字列 1.8fr→360px 封顶、操作列 110→88、.skills-table 加 fit-content）——两处 CSS 均装机截图验证；对话页骨架（.shell）未动，0.2.7 两视图对齐不变量保持。
- [x] 0.2.8 装机：10:44 deb（含阶段 1 + 全部布局修复）dpkg -i 上岗，version 自报 0.2.8。
- 教训（2026-12-06）：①ZCode 沙箱改写进程 argv[0]，rustup 代理全废（报 unknown proxy name: 'ZCode'）——构建必须显式 `~/.rustup/toolchains/<ver>/bin/cargo` + `RUSTC=` 同工具链真身，且 target 缓存可能混有两把编译器的产物（E0514），必要时换干净 CARGO_TARGET_DIR；②`cargo xxx | tail` 的退出码是 tail 的——判断成败必须用 `${pipestatus[1]}`，本次曾把失败的 check 误判为通过；③e2e 假桩改动 PATH 时必须核查所有以 `shutil.which`/`resolve_executable` 该名字为开关的分支（setup_env 少 `/bin` 段导致真 kimi 从登录 shell 目录混入，与 2026-12-03 Python 版 CI stub 教训同源）。
- 教训（2026-12-06 补充）：①`pgrep -f 'xxx'` 等待循环会匹配到 watcher 自身命令行造成死锁——自匹配分支必须排除（同 CI stub 教训族）；本次两个死锁 watcher 靠 kill PID 清理；②后台命令 CWD 每次重置到会话根——`sh package.sh`、grep 相对路径连续两次因此空跑/误判「CSS 未入包」，必须显式 cd；③cargo 不会因 ui/（rust-embed 源）变化重编主 crate——build.rs rerun-if-changed 只保证同步 ui/，验证嵌入内容要 grep 二进制本体且在正确目录；④package.sh 曾未指定 --target-dir，默认写 target/ 而打包取 target-v2/，旧二进制静默入包（0.2.8 首打踩坑）——已修 + 加「二进制必须比 Cargo.toml 新」保险。

- [ ] 处理源会话遗留的 6 条待办（详见交接简报）（来自 zcode 交接）
- [x] 发布首个桌面 Release：**desktop-v0.2.8 已发布**（2026-12-06）——release.yml 首跑 4m30s 全绿走通（apt 依赖 → package.sh → deb 挂 Release）；期间发现并修复 **CI 自 12-05 起全线红的根因**：14 个聊天 e2e 隐式依赖真机 kimi（create_thread → resolve_executable），CI runner 无 CLI 即挂——本地「临时 HOME + 最小 PATH」忠实复现 14 连挂后，setup_env 收进 make_manager 全量 hermetic 化 + 两个未拿锁的测试补 E2E_MUTEX，同一条件 62/62 绿、真实 CI #83 绿；ci.yml 增加失败测试名 ::error:: 注解通道（下次再红不用盲猜）。用户拍板删旧 tag 重打：desktop-v0.2.8 现指向 5ec3f49（= 本地装机同款，含阶段 0+1、三处布局优化、技能详情面板加宽、CI 修复），Release 资产 session-trail-desktop_0.2.8_amd64.deb 5.6MB、CI 绿、标记 Latest。应用内更新检查自此有真实数据源（0.2.8 == latest 不显角标，0.2.9 起生效）。
- [x] 技能详情面板加宽（用户反馈第三轮布局迭代）：.skills-content 左栏 fit-content 贴合表格、右栏拿走全部剩余空间（~430px→~655px），表格再收一档（名字 280/agent 列 110/操作 72）；**build.rs 根治 rust-embed 不触发重编问题**（ui/ 内容哈希注入 rustc-env，前端改动必然重编主 crate）——装机实测详情面板 655px。此改动在重打的 desktop-v0.2.8 内。
- [x] 阶段 2 全量落地（2026-12-06，e9e21a8）：①暗色模式——30 处硬编码色收编语义令牌（拆 --accent-ink/--white 双职责），[data-theme=dark] 全调色板，顶栏三态切换（auto/light/dark，◐/☾/☀），首帧内联脚本预解析主题+语言治闪变；②导出 Markdown——会话详情「导出 .md」+ 线程 ⋯「导出对话」，按需拉取纯前端下载；③设置后端+设置页——settings.json 白名单保存（钳制 60-3600s）、/api/settings GET/PUT、扫描安全网间隔生效、设置页含索引统计/VACUUM/在线备份（VACUUM INTO）/打开数据|附件|备份目录（/api/open-path 枚举白名单）；④确认框统一——6 处 window.confirm 换自定义 dialog（修 returnValue 残留 bug：close() 不重置它），弹层 role=menu/aria-haspopup/aria-expanded + Esc 关闭；⑤快捷键——「/」聚焦搜索、结果 ↑↓ 导航默认高亮首条 Enter 打开；⑥托盘——菜单构建器去重 + 双语（SESSION_TRAIL_LANG 契约）+ 「检查更新」动作（真查，结果写状态行）；⑦handoff 3 单测（对话记录+transcript 内容、60KB 预算驱逐保最新、thread 层 underlay）+ ci.yml 冒烟断言新端点与 desktop.log。65/65 测试绿（+3），API/浏览器实测：暗色计算样式与跨重载持久、确认框真假两路（抓到 returnValue 残留真 bug 并修）、设置 PUT 持久化、备份落文件 696KB、非法 open-path 拒绝。
- [x] desktop-v0.2.9 发布（2026-12-06）：bump 0.2.9（Cargo.toml + tauri.conf.json 双处同步）→ tag 触发 release.yml；同提交 CI 绿。**更新链路首次端到端闭环验证**：0.2.8 旧二进制真实网络查 GitHub → has_update:true, latest:0.2.9（角标数据源），装 0.2.9 后 has_update:false 归零——正反两向均过。本地同源包已装机（14:33）。
- [x] 阶段 3 首批落地（6f4bb50，2026-12-06）：①跨平台构建（M3 核心）——zbus/image 拆为 Linux 专属 target 依赖（SNI 托盘+图标解码）、tray_sni 模块与 bootstrap 段 cfg 门控、win/mac 用 Tauri 原生托盘（tray-icon 特性，打开/刷新/退出）；ci.yml 增 Windows/macOS cargo-check 编译门（真机行为验证仍待用户）；release.yml 增 NSIS（Windows 安装器）+ DMG（macOS）打包任务挂同一 desktop-v* Release；②首启引导——0 会话+「全部」时间段时空态列出 9 个 Agent 的诚实检测状态（ok/unavailable/error/incompatible）+ 隐私说明；**顺带修两个真 bug**：renderedFingerprint 哨兵空串与空数组指纹碰撞导致 0 会话永跳首帧渲染（改 null 哨兵）、指纹早退吞空态可见性（早退时恢复 empty.hidden）。③app.js 拆分与列表虚拟化按计划条件未达，暂缓（PROJECT.md 记录）。
- [x] 阶段 3 Windows 编译门修复（8df8882）：交叉 check（mingw + 手工安装 windows std）定位三错——tokio 缺 process 特性（Linux 靠依赖统一掩盖）、models normalize_path windows 分支给不可变赋值、tauri-build 要求 icons/icon.ico（ImageMagick 生成多尺寸）——修复后交叉 check Finished 0 错，Linux 65/65 回归绿。
- [x] MiniMax「每轮注入 + 停止」双问题诊断（用户报告）：
  ①停止 = ACP prompt 静态超时误杀（四回合实测 ~309s 全是 300s 安全网+宽限，最后一块挂 pending 工具调用）→ 改进度看门狗（update_tick 计数，有流式/审批即续期，连续 300s 无进展才 cancel，总上限 4h）+ one-shot 600→1800；
  ②英文复述 = 换 Agent/断线恢复/交接/视图四处注入提示语的副作用 → 全部加「不要向用户复述本说明」抑制行；
  ③MiniMax 恢复语义地面真值（ACP 探针实测 atomcode 4.22.1）：`mcode acp` 存在且说 ACP，session/new 回 mvs_ id，agentCapabilities.loadSession=true，跨进程 session/load 可恢复并完成追问——「resume 不回传 id」的旧推断是错的，每轮注入属「宁冗余勿裸奔」设计（load 记忆保持探针结论不确定，维持冗余策略，复述已静音）。mcode 实为 npm 包 @minimax-ai/code（symlink → cli.js，需 node 在 PATH），位于 mise node bin。
- [ ] 待办：desktop-v0.2.10 发版决策（含阶段 3 全部：暗色/设置/导出/维护/确认框/托盘/看门狗/首启引导/Windows NSIS）——Windows 安装器建议标记 pre-release（真机验证待做）；回合级日志埋点（desktop.log 只有服务启动层，回合事件欠账）。
- [x] desktop-v0.2.10 发布流程（2026-12-07 收尾）：tag 已推（2d374b1，同提交 CI 三平台全绿 ✓）；本地 0.2.10 已装机（07:42 构建 + dpkg）。**GitHub 发布工作流双 job 卡死 8h+**（deb 的 cargo build 与 windows 的 cargo install tauri-cli 同时自 23:38 挂起，GitHub Actions 侧问题，代码无关）——待用户网页上 Cancel + Re-run。Release 发布后所有 0.2.9 用户将看到 ↑ 0.2.10 角标（更新链第二次闭环）。另：昨晚 23:45 定时关机未触发（用户 23:20 先自行关机，journal 证实 21:19/22:55/23:20 三次开停 + 今晨 07:16 开机）。
- [x] desktop-v0.2.10 发布成功（2026-12-07）：**双平台资产**——deb 5.6MB + **Windows NSIS x64-setup 4.9MB**（首次发布 Windows 安装器），标记 prerelease，CI 三平台绿（linux 全套 + windows 编译门）。NSIS 失败根因：tauri-cli 在 cargo 之前校验 frontendDist（ui/ 由 build.rs 编译期生成）——release.yml windows job 已改为先 cargo build --release（build.rs 同步 ui/）再 cargo tauri build。教训沉淀：①本地 Windows 交叉验证三件套已就绪：gcc-mingw-w64-x86-64 + 手工安装 rust-std tarball（解包路径多一层 rust-std-<target> 组件目录）+ cargo check --target x86_64-pc-windows-gnu；②MiniMax ACP 探针结论：mcode=atomcode 4.22.1（npm @minimax-ai/code，需 node 在 PATH），acp 子命令可用、loadSession=true、跨进程 load 可恢复（记忆保持探针不确定，维持冗余注入+静音策略）；③回合超时改进度看门狗后，长任务不再被静态超时误杀。待办：Windows 真机验证（托盘/WebView2/开机自启/会话扫描）；0.2.9 用户将看到 ↑ 0.2.10 角标（更新链第二次闭环）。
- [ ] 处理源会话遗留的 6 条待办（详见交接简报）（来自 zcode 交接）
- [x] 审批/断流三连修（2026-12-08 立项并完成，用户已拍板）：复盘 codebuddy 线程「调整对话菜单并添加归档」发现①审批 300s 超时回 `cancelled` 静默杀整回合（14:50:43 那次"停"，最后文字恰像主动收尾极具迷惑性；chat_approvals 表 4105ddc8 created 14:45:43→timeout 14:50:43 实锤）；②agent 侧断流 7 分钟（codebuddy 把 session/update 攒着权限一解决才冲刷：我们读循环活着——15:03:21 权限请求照常进来；更新延迟非丢失——批完 47→86 块一口气补齐），看门狗把权限请求也算"进展"故零告警；③审批入口只有侧栏锈红小徽标+线程内轮询卡，用户没看见。落地：①超时改自动回第一个 reject_once（只拒该调用回合继续）+对话流 system 提示（code 持久化进 blocks_json，前端 t() 翻译）+desktop.log；②content_tick/update_tick 拆分+15s 停滞巡检（60s warn/120s 对话流提示）+回合级日志还账（turn start/done/error、watchdog cancel 带 content_tick、无回合丢更新计数）；③notify.rs（Linux freedesktop Notifications 走 zbus，win/mac stub 待真机）+approval_notify 钩子 runtime 装配；④前端：审批卡挪进 composer 输入框上方（用户反馈顶部看不见；顺手用 notice 令牌治好暗色）、selectThread 打开线程即轮询审批（原只在发消息时启动，挂审批线程重开卡片永不出现——事故可见性洞）、system 事件三处渲染接齐（自引入两 bug 均验收抓出：buildGroupNode 漏 system 分支、appendStreamBlock 丢 n 字段）；⑤store.list_thread_approvals 审批历史查询。66/66 测试绿（+1 超时续回合 e2e）；无头浏览器实测：审批卡贴输入框+暗色正常、两类 system 提示渲染插值正常、决议后徽标即时清除。教训：rust-embed 前端改动必须 cargo build 重嵌才在 serve 生效；验收库直插 chat_approvals 行在 manager 内存里"未知"（决议走内存表），真实链路由 e2e 覆盖；断流根因在 agent 侧（codebuddy）我方无法修但已可观测。
