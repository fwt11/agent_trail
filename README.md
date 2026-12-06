# Agent 足迹（session-trail）

> **⚠️ 项目主线已切换到桌面版（Rust + Tauri v2）**：源码在 [`desktop/`](desktop/src-tauri/)，
> Linux 安装：`cd desktop/src-tauri && sh package.sh && sudo dpkg -i target-v2/session-trail-desktop_*.deb`。
> 功能对齐并超越 Python 版（应用内聊天、会话改名/分组/隐藏、全文检索、托盘），无任何 Python 环境依赖。
>
> **Python 版（本 README 描述的 PyPI 包）已停止维护、进入存档**：代码保留在 `src/`（其中
> `src/session_trail/static/` 仍是桌面版共享前端的单一事实源，勿删），但不再发版、不再修 bug、
> 不再接受 Python 侧的 CI/发布（publish.yml 已移除）。


中文 | [English](README.en.md)

## 桌面版安装（当前主线）

要求：Linux x86_64；Windows 提供 NSIS 安装器（随 Release 发布，真机验证进行中）；macOS 无计划。

### deb 包（Debian / Ubuntu / Deepin 等）

从 [GitHub Releases](https://github.com/fwt11/session-trail/releases) 下载
`session-trail-desktop_<版本>_amd64.deb`（跟随 `desktop-v*` 标签发布），然后：

```bash
sudo dpkg -i session-trail-desktop_*_amd64.deb
```

装好后从应用菜单搜「Agent 足迹」启动，或直接运行 `session-trail-desktop`。
应用内更新检查只提示不自动安装：顶栏出现新版角标后，按上面的方式重新下载安装即可。

### 从源码构建

```bash
git clone https://github.com/fwt11/session-trail.git
cd session-trail/desktop/src-tauri
sh package.sh                                  # release 构建 + 打 deb
sudo dpkg -i target-v2/session-trail-desktop_*_amd64.deb
```

构建依赖 Rust stable 与 WebKitGTK 开发库（清单见 `.github/workflows/ci.yml`）。

本地 Agent 工作台：一边是跨 Agent 的会话时间线——自动发现你机器上各种编码 Agent 留下的会话记录，汇成一条按日期分组的统一视图；一边是应用内对话——直接和已安装的 Agent CLI 流式聊天，全程数据不出本机。

![时间线截图](docs/screenshot.png)

如果你在多个编码 Agent（Kimi Code、CodeBuddy、ZCode、OpenCode……）之间来回切换，大概也经历过这种时刻：只记得"昨天做过某个东西"，却想不起用了哪个工具、在哪个目录。这个工具做的就是缩短"模糊回忆 → 找到工作现场 → 继续工作"的路径。

## 特性

- **自动发现**：只读扫描各 Agent 已保存的本机会话（JSONL / JSON / SQLite），不改变任何现有使用习惯
- **统一时间线**：按本地日期分组、按最后活动时间倒序；支持今天/昨天/最近 7 天、Agent、项目目录和标题/目录文本筛选
- **会话正文查看**：在详情弹窗里直接查看会话消息（支持 Markdown 渲染），按需惰性读取，只落本机
- **全文检索**：对会话正文建本地 FTS5 索引，顶栏搜索框即输即搜，命中片段高亮并可跳转会话（FTS5 不可用时自动降级 LIKE）
- **应用内对话**：新建对话线程，与 Kimi Code（`kimi -p`，真机验证）、Claude Code（`claude -p`）、Codex（`codex exec`）、OpenCode（`opencode run`）流式对话；线程历史持久化、可续聊、可随时停止
- **对话附件**：图片与文件可作为附件发送——同机零拷贝（服务端文件浏览器选文件，只传路径，agent 直读原文件），拖拽/粘贴/上传自动落盘 `chat_uploads/`；走 ACP `resource_link` 原语
- **实时更新**：Linux 下用 inotify 监控源文件变化，秒级反映新会话（不可用时自动回退到定时轮询）
- **工作段折叠**：同一 Agent、同一目录、相邻间隔 ≤45 分钟的会话可折叠为一段，展开仍能定位每个原会话
- **回到原会话**：对真实验证过恢复路径的工具，在原工作目录起一个新终端执行对应恢复命令
- **隐私优先**：正文只在本机索引（可用 `--no-content-index` 整体关闭），从不外传；HTTP 服务只绑定 127.0.0.1，每次启动生成高熵访问令牌
- **诚实降级**：没有原生标题就显示"未命名会话"，恢复路径没验证过就不显示恢复按钮，CLI 不在 PATH 就如实提示，绝不伪造
- **版本更新**：应用内每日静默检查 GitHub Releases（仅 `desktop-v*` 版本元数据，`SESSION_TRAIL_NO_UPDATE_CHECK` 可关闭），有新版时顶栏角标提示；只提示不自动安装，升级 = 重新下载 deb（Python 版曾走 PyPI，随其退役）

## 平台支持

| 能力 | Linux | Windows | macOS |
| --- | --- | --- | --- |
| scan / list / serve 网页控制台 | ✅ | ✅ | ✅ |
| 实时变更监控 | inotify 秒级 | 轮询 ≈5s | 轮询 ≈5s |
| 系统托盘 + 内嵌窗口 | ✅（原生 SNI + WebKit2GTK） | 规划中 | 规划中 |
| 回到原会话（已验证工具） | ✅ | 取决于该 Agent 的 CLI 是否存在 | 同左 |

数据目录路径：开源工具的 Windows/macOS 路径已按其源码/官方文档确认——Codex（`dirs::home_dir()/.codex`，全平台同布局）、Claude Code（`%USERPROFILE%/.claude`）、OpenCode（Windows = `%LOCALAPPDATA%/opencode`，macOS 同 Linux）、Pi（`~/.pi/agent` 全平台一致）；三者并尊重各自的官方覆盖变量（`CODEX_HOME` / `CLAUDE_CONFIG_DIR` / `OPENCODE_DATA`）。闭源五家已在真机 Windows 上用快照对比实测：Kimi Code、ZCode、MiniMax Code 的目录与 Linux 完全一致（适配器直接可用）；DeepSeek 在 Windows 是 desktop 版，仅 `.dsh/storages` 子集可用；CodeBuddy 的 Windows 产品（CodeBuddy CN）改用 `%LOCALAPPDATA%/CodeBuddyExtension/Data` 存储，暂不支持。

## 支持的 Agent

| Agent | 时间线 | 正文查看 | 应用内对话 | 回到原会话 | 说明 |
| --- | :-: | :-: | :-: | :-: | --- |
| Kimi Code | ✅ | ✅ | ✅ | ✅ | **ACP 主通道**（`kimi acp`，真机全能力实证：流式/思考流/工具步骤/模型与思考强度与模式切换/多轮上下文/会话恢复）；恢复 `kimi --session <id>` |
| ZCode | ✅ | ✅ | ✅ | ➖ | **ACP 主通道**（社区适配器 `zcode-acp-server` 驱动官方无头 `zcode app-server --stdio`，自动定位桌面 App 内置 zcode.cjs；真机验证：流式/会话恢复/审批继承官方 harness）；正文读 CLI 库 message/part 表 |
| MiniMax Code | ✅ | ✅ | ✅ | ✅ | **ACP 主通道**（`mcode acp`，官方文档确认 + 客户端链路已验证；本机未装 CLI，真机待验）；正文读 `local_runtime_message_rows`；恢复 `mcode --session <id>` |
| CodeBuddy | ✅ | ✅ | ✅ | ✅ | **ACP 主通道**（`codebuddy --acp`，官方 ACP registry 确认，已在 Zed 实测可用；本机未装 CLI，真机待验）；正文读项目 JSONL；`ai-title` 作原生标题；恢复 `codebuddy --resume <id>` |
| OpenCode | ✅ | ✅ | ✅ | ✅ | **ACP 主通道**（`opencode acp`，v2.4.2 原生支持）；恢复 `opencode --session <id>`，真机验证 |
| Codex | ✅ | ✅ | ✅ | ➖ | **ACP 主通道**经官方适配器 `@agentclientprotocol/codex-acp`（需 Node）；one-shot `codex exec` 回退；恢复需目录信任决策 |
| Claude Code | ⚠️ | ✅ | ✅ | ➖ | **ACP 主通道**经官方适配器 `claude-agent-acp`（Anthropic/Zed/JetBrains，二进制分发，需安装）；one-shot `claude -p`（partial 真流式）回退 |
| Pi | ✅ | ✅ | ➖ | ➖ | 正文读会话 JSONL；恢复未验证 |
| DeepSeek Harness | ✅ | ➖ | ➖ | ➖ | 会话正文是 zstd 压缩格式，零依赖原则下不解析；恢复未验证 |

## 安装（Python 版，已存档）

Python 版已停止维护、不再发版：曾提供 PyPI（`pip install session-trail`）与 PyApp 单文件启动器两种渠道，随桌面版上线一并退役，代码保留在 `src/` 仅供历史参考。桌面版安装见顶部「桌面版安装（当前主线）」章节。

## 使用

```bash
session-trail scan      # 扫描一次，输出各来源状态与记录数
session-trail list      # 以 JSON Lines 输出全部会话元数据
session-trail serve     # 启动本地控制台（默认自动打开浏览器）
session-trail tray      # 系统托盘形态（Linux，见下）
session-trail update    # 检查并升级到 PyPI 最新版（--check 仅检查）
session-trail version   # 打印已安装与最新版本
```

`serve` 常用选项：

```bash
session-trail serve --port 8731        # 固定端口（默认随机）
session-trail serve --no-browser       # 不自动打开浏览器
session-trail serve --no-watch         # 禁用 inotify，只用定时轮询
session-trail serve --interval 30      # 轮询间隔（watch 健康时自动降为 5 分钟安全网）
session-trail serve --no-content-index # 关闭正文索引（隐私优先模式：全文搜索与消息查看停用，对话仍可用）
```

启动后控制台 URL 带一次性高熵访问令牌（如 `http://127.0.0.1:8731/?key=…`）；令牌保存在浏览器 sessionStorage，后续请求通过请求头携带，所有 API 都会校验。手动刷新按钮立即触发一次扫描。

### 工作台：正文 / 搜索 / 对话

- **正文与搜索**：扫描后后台增量索引支持查看的来源；顶栏搜索框全文检索正文，点击命中直接打开会话并定位正文。索引只写本机 `~/.session-trail/index.sqlite`，每会话封顶 2000 条消息、单条 20KB。
- **对话**：切换到「对话」视图 → 选 Agent 与工作目录 → 新建对话。线程自动以首条消息命名，Agent 回复流式渲染（Markdown 代码块等），回合结束自动保存历史；对支持续聊的 CLI（claude/codex/opencode）自动记住会话引用，同一线程可继续追问。「停止」按钮会终止整个进程组（Agent 派生的子工具进程一并停止）。
- 对话不依赖任何服务器：所有流量走本机回环 + 令牌，Agent 子进程在你指定的工作目录里运行。

## 桌面托盘（Linux）

`serve` 之外还有系统托盘形态，已整合为子命令：内嵌窗口展示控制台，托盘菜单提供打开控制台、立即刷新、启动/停止服务、开机自启和退出。

```bash
session-trail tray             # 启动托盘（自动拉起 session-trail serve）
session-trail tray --show      # 启动同时打开控制台窗口
session-trail tray --install   # 手动写入应用菜单入口；--uninstall 反向清理
```

pip 安装后首次运行 `session-trail tray` 会自动把"Agent 足迹"注册进系统应用菜单（应用启动器可直接搜索到）。Deepin 的自启动加载器会劫持指向 Python 脚本的 Exec 强制用系统解释器执行，故自启条目以 `/bin/sh -c exec` 包装规避"Agent 足迹"注册进系统应用菜单（应用启动器可直接搜索到），之后升级换路径也会自动刷新；无桌面会话（SSH/服务器）不写入。

托盘分两个后端：

- **Linux**：原生 SNI + WebKit2GTK（系统 Python 的 GI 绑定，无 pip 依赖）。当前解释器缺 GI 时自动重执行到系统 Python；缺绑定时 `sudo apt install python3-gi gir1.2-webkit2-4.1`
- **Windows/macOS**：pystray + pywebview 实现，装可选依赖即可：

```bash
pip install "session-trail[tray]"
session-trail tray          # 自动后台运行（Windows 经 pythonw 脱离终端）
```

Windows 自启动写注册表 HKCU Run 键；后台运行经 pythonw 脱离终端。注意 Windows 上 CodeBuddy（CN 桌面版）的会话存储格式不同，暂不支持该来源。

`session-trail tray` 默认脱离终端后台运行：命令立即返回，日志追加在 `~/.session-trail/tray.log`，关闭终端不影响托盘；`--foreground` 可前台运行调试。托盘以子进程方式管理 `session-trail serve`——**启动托盘即自动拉起服务**（菜单里可停止/启动，异常退出自动重启）。窗口直接关闭只是隐藏，退出走托盘菜单，或 `kill $(cat ~/.session-trail/tray.lock)`；flock 单实例锁防止重复启动（重复执行会提示"已在运行"）。

托盘图标走原生 StatusNotifierItem/DBusMenu 协议（`session_trail/tray/sni.py`，Gio 实现——libayatana 在 Deepin 23 的托盘守护上不工作，详见源码注释）。内嵌 WebView 默认使用软件合成（`WEBKIT_DISABLE_DMABUF_RENDERER` / `WEBKIT_DISABLE_COMPOSITING_MODE`，可用同名环境变量覆盖），避免在无 DRM 权限的会话里出现空白窗口。`serve` 的所有命令行形态保持不变，无托盘环境（SSH/无桌面）不受影响。

## 工作原理

```
各 Agent 本地数据                本工具                        呈现
─────────────────      ─────────────────────────      ─────────────────
JSONL / JSON / SQLite ─▶ 适配器（9 种，只读） ─▶ 元数据索引    ─▶ 本地网页时间线
  ~/.kimi-code/…          规范化为统一模型      (SQLite)      127.0.0.1 + 令牌
  ~/.zcode/…              指纹增量去重                        筛选 / 详情 / 恢复
  ~/.codex/…              inotify 事件触发重扫                正文查看 / 全文检索
                                                             应用内对话（SSE 流式）
claude / codex / opencode ─▶ ChatManager（argv 白名单）─▶ 子进程 stdout 事件 ─▶ 对话线程持久化
```

- **适配器契约**：每个 Agent 一个适配器，实现发现（discover）、扫描（scan）、状态（status）、恢复计划（resume_plan）四个边界，另有可选的正文读取（read_messages）与聊天能力（chat_support）；数据源格式变化时报告不兼容而不是猜测
- **增量扫描**：以源路径、大小、mtime 和适配器版本计算指纹，未变化的来源毫秒级跳过
- **实时监控**：`watcher.py` 用 ctypes 直接调 libc inotify（保持零依赖），目录级 watch 覆盖原子替换与 WAL sidecar 变化；去抖 + 最小间隔合并高频写入
- **恢复安全**：恢复命令来自适配器白名单参数数组，不经过 shell；API 只接受会话标识，服务端重新查库生成计划，调用者无法注入命令或目录
- **对话安全**：聊天子进程用 argv 数组 + 双重白名单启动，prompt 经 stdin 或单个 argv 元素传入；POSIX 独立进程组启动、整组终止；并发与超时双封顶
- **源数据只读**：SQLite 源以 `mode=ro` 打开，禁止任何写事务；源记录删除后保留最后元数据并标记"源已缺失"、禁用恢复

## 隐私与安全

- 明确不读取各工具的 credentials、auth、token、密钥类文件
- 消息正文仅在本机索引与展示，绝不上传；`--no-content-index` 可整体关闭正文能力
- HTTP 仅绑定回环地址；刷新、恢复、对话全部校验令牌与 Origin，防止外部网页诱导本机服务执行动作
- 网页不加载任何第三方脚本、字体或统计

## 已知限制

- 应用内对话走 ACP 通道：Kimi Code（真机验证）与 MiniMax Code（官方文档确认）原生支持；ZCode 经社区适配器 zcode-acp-server（真机验证，ZCODE_BIN 自动发现）；Claude Code / Codex 经 npm 适配器接入（需 Node）；CodeBuddy 官方称兼容 ACP 但入口未验证
- 对话/恢复对 CLI 的探测会自动补全常见安装目录（`~/.kimi-code/bin`、`~/.local/bin`、`~/.opencode/bin` 等）——从桌面图标启动（PATH 不含 shell 配置）也能找到 Agent
- 交互审批（允许/拒绝卡片）按 ACP `session/request_permission` 协议实现并经合成链路验证；实测 kimi 当前在 default 模式不发起权限请求，触发待上游支持
- 正文查看支持 Kimi Code、ZCode、MiniMax Code、CodeBuddy、OpenCode、Codex、Claude Code、Pi；DeepSeek Harness 的正文是 zstd 压缩格式，零依赖原则下不解析
- 部分会话只有"未命名会话"，以目录和时间辅助识别
- 适配器基于当前各工具的本机数据格式，工具升级后可能需要更新
- "回到工作现场"指原 Agent 会话与目录，不保证恢复未保存的文件或桌面布局

## 开发文档

- [设计文档](docs/design.md)
- [实施计划](docs/implementation-plan.md)

## 许可证

[MIT](LICENSE)
