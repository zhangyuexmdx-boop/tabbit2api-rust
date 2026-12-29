# Tabbit2API Rust

[English](README.en.md) | 简体中文

Tabbit2API Rust 是一个本地网关，它会把你电脑上已安装的 Tabbit 客户端封装成兼容 OpenAI Responses、Chat Completions、Assistants、Realtime 文本接口，以及 Anthropic Messages 的本地端点，供 Codex、Claude Code、OpenClaw、Hermes Agent 等工具使用。

它运行在你自己的机器上，依赖本机 Tabbit 的登录状态，定位是本地单用户自动化桥接，而不是公网部署服务。

网关由 Rust 前门驱动：`rust/app` 监听 `127.0.0.1:50124`，直接接管鉴权、附件校验、非流式请求成型以及 `/v1/models`；尚未移植的 Tabbit 会话、登录、附件上传和流式通道，由同仓库的 Node 网关在回环端口上提供。`start.cmd` 启动的就是这个组合。

## 架构

| 层 | 负责 | 说明 |
| --- | --- | --- |
| Rust 前门 `rust/app` | 监听 50124、鉴权、附件校验、`/v1/models`、非流式成型 | 启动时在回环随机端口拉起 Node 原版；只监听回环地址 |
| Node 网关 `src/` | Tabbit 会话、登录、附件上传、流式写出 | 鉴权/路径/头解析走 Rust（请求以 `{url, headers}` 快照跨界）；流式帧由 Rust `buildChatSseFrames` 生成，Node 只执行 `writeHead/write/end` |
| 录制回归 `rust/app-cases` | 151 个 HTTP 用例 | 当前 151/151 通过，6.0% 的用例由 Node 原版应答 |

Node 侧的 `http-utils` 与 `openai-chat` 是**手工接线**的：`http-utils` 在调用 Rust 前把 live `IncomingMessage` 快照成普通对象，`openai-chat` 把 SSE 帧构造成本移入 Rust、`res` 留在 JS。不要对这两个 crate 运行 `rust-anything enable`，它会用裸原生赋值覆盖适配层并让循环引用的请求对象再次触发栈溢出（已写入 `rust/RULES.md`）。旧行为可用 `RUST_ANYTHING_MODE=old` 或对应 `RUST_ANYTHING_UNIT_*` 环境变量回退。

前门把 Node 子进程的 stdin 保持为管道：前门退出或被强杀时管道关闭，Node 随父进程退出，不会留下后台浏览器或记录进程。Rust 与 Node 之间的回环请求走连接池，不经过 TLS。

非流式请求的附件在 Rust 侧先行校验：超过 5 个、单文件超过 20 MiB 或数据无效时直接返回 400，不再落到会话层被误报成 502。

release 构建使用 `opt-level=3`、fat LTO、`codegen-units=1`、符号剥离和 mimalloc；本机 Windows 前门二进制从改名前 6.25 MiB 降到 5.85 MiB，冷启动到 `/health` 返回 200 约 1.4 秒。

这些数字放在一起，迁移的进展是具体的：151 个录制 HTTP 用例 151/151 通过，只有 6.0% 仍由 Node 原版应答，其余由 Rust 前门应答；前门二进制比改名前小约 0.4 MiB，冷启动约 1.4 秒即可对外服务。直连通道的文本请求延迟约 4–7 秒（低于网页自动化），并支持增量流式输出；房间复用绕开单条消息约 20500 字符的上限，实测房间累计约 266k–281k 字符后才开始不可靠。

## 快速开始

首次安装依赖：

```powershell
.\install.cmd
```

后台启动（Rust 前门，无窗口）：

```powershell
.\start.cmd
```

停止网关并清理运行时浏览器：

```powershell
.\stop.cmd
```

前台运行原 Node 网关（回滚或调试用）：

```powershell
.\start-bg.node.ps1
```

如果当前还没有可用的运行时 profile，网关会先打开 Tabbit 登录窗口，并在登录完成后再启动网关。

## 首次登录和刷新 profile

Tabbit2API Rust 使用独立的本地运行时 profile，不会直接接管正在运行的 Tabbit 窗口。推荐流程：

1. 先打开官方 Tabbit 客户端并确认网页聊天可用
2. 关闭所有 Tabbit 窗口
3. 运行 `node src\cli.js login --refresh`
4. 在弹出的 Tabbit2API 登录窗口中完成登录
5. 再运行 `start.cmd`

如果运行态已经跳到 Tabbit 登录页，或接口明确提示登录态不可用，请关闭 Tabbit 后重新执行 `node src\cli.js login --refresh`。已登录状态下某个模型返回 `[492]` 时，`tabbit/priority` 会继续尝试当前目录中的其他可用模型，并最终使用 `tabbit/Default` 兜底。

## 验证环境

检查本地路径和网关健康状态：

```powershell
node src\cli.js doctor
```

后台启动网关（Rust 前门）：

```powershell
.\start.cmd
```

健康检查：

```powershell
curl.exe http://127.0.0.1:50124/health
```

使用本地占位 API 密钥列出模型：

```powershell
curl.exe -H "Authorization: Bearer sk-tabbit-local" http://127.0.0.1:50124/v1/models
```

查看当前 Tabbit 账号的订阅周期用量：

```powershell
curl.exe -H "Authorization: Bearer sk-tabbit-local" http://127.0.0.1:50124/v1/quotas
```

`usage_percentage` 是已用百分比，不会伪装成 token 或余额；响应已剔除用户标识。此接口读取 Tabbit 网页内部接口，不是官方公开 API。

### 接入 DSH Future Fmodel 与 Qoder

本机已经安装 DSH Future 的 Fmodel（`127.0.0.1:3425`）和 Qoder 时，可运行：

```powershell
node scripts\register-fmodel.mjs
```

脚本会先备份运行配置，再幂等追加以下显式模型：

- `tabbit/Default`：`free_unlimited`，适合做连通性检查。
- `tabbit/GLM-5.3-Flash`：`free_metered`，会使用订阅计量额度。
- `tabbit/MiniMax-M4`：`premium_only`，高级模型，须由用户明确选择。
- `tabbit/DeepSeek-V4.1-Flash-1214`：`free_metered`，1214 版新模型，思考档位 low/high/max。

它们都是独立模型，不会进入 `auto-free`、`deepseek-flash` 或 `subq` 等自动池，也不会跨模型重试。Fmodel 通过 `/v1/quotas?vendor=1` 展示 Tabbit 的订阅已用百分比、计划与重置时间；由于 Tabbit 没有公开模型倍率或逐请求积分，这个数不会被伪装成可扣减的 token 预算。配置变更后需重启 Fmodel 才由新进程读取；Qoder 需要重启或重新加载设置才能显示新增模型。

## 支持的平台

- Windows：官方支持
- macOS：官方支持
- Linux：仅支持通过 `TABBIT_EXECUTABLE` 和 `TABBIT_USER_DATA_DIR` 手动覆盖

默认路径：

```text
Windows 可执行文件: %LOCALAPPDATA%\Tabbit Browser\Application\Tabbit Browser.exe，兼容旧版 %LOCALAPPDATA%\Tabbit\Application\Tabbit.exe
Windows 用户数据目录: %LOCALAPPDATA%\Tabbit Browser\User Data，兼容旧版 %LOCALAPPDATA%\Tabbit\User Data
macOS 可执行文件: /Applications/Tabbit.app/Contents/MacOS/Tabbit
macOS 用户数据目录: ~/Library/Application Support/Tabbit/User Data
```

Windows 会优先使用 `TABBIT_EXECUTABLE`；如果该变量指向已改名的 `Tabbit.exe` 或 `Tabbit Browser.exe`，会自动尝试同目录的另一个名称。未设置变量时还会读取 Windows `App Paths` 注册信息，因此 D 盘等自定义安装通常无需手动配置。仍无法识别时，可显式设置：

```powershell
$env:TABBIT_EXECUTABLE = "D:\Program Files\Tabbit\Application\Tabbit Browser.exe"
$env:TABBIT_USER_DATA_DIR = "$env:LOCALAPPDATA\Tabbit\User Data"
node src\cli.js doctor
```

运行时状态目录默认值：

```text
Windows 运行态目录: %LOCALAPPDATA%\tabbit2api
macOS 运行态目录: ~/Library/Application Support/tabbit2api
Linux 运行态目录: ~/.local/share/tabbit2api
```

## 常用命令

```powershell
.\start.cmd
.\stop.cmd
node src\cli.js login --refresh
node src\cli.js probe
node src\cli.js doctor
```

## Windows 后台无窗口运行

仓库根目录提供几个快捷脚本：

- `start.cmd`：以隐藏窗口启动 Rust 前门，浏览器以无头模式运行，日志写入 `gateway.log` / `gateway.err.log`。
- `stop.cmd`：停止监听 50124 的前门，并清理 `tabbit2api` 运行时浏览器和遗留 Node 子进程。
- `start-bg.node.ps1`：不带 Rust 前门，直接前台运行原 Node 网关（回滚用）。

相关环境变量：

```text
TABBIT_ALLOWED_MODELS=Default,GLM-5.3-Flash,MiniMax-M4,DeepSeek-V4.1-Flash-1214,Kimi-K3.2-Flash  模型白名单（设为 * 关闭限制）
TABBIT_HEADLESS=1            浏览器无头运行（默认；设为 0 强制显示窗口，窗口会移到屏幕外）
TABBIT_PROMPT_TARGET_CHARS=20000 提示词压缩目标
TABBIT_PROMPT_MAX_CHARS=20000    单次发送给 Tabbit 的提示词硬上限（Tabbit 单条消息实测上限约 20500 字符）
TABBIT_CONTEXT_SECTION_CHARS=6000 系统/开发者上下文预算
TABBIT_TOOL_RESULT_CHARS=0       单条工具输出预算（0 表示不预先截断）
TABBIT_TOOL_DESCRIPTION_CHARS=200
TABBIT_TOOL_SCHEMA_DESCRIPTION_CHARS=120
TABBIT_ROOM_REUSE=1          同一对话复用 Tabbit 房间，历史由服务端累积，绕过单条消息 20500 字符限制
TABBIT_ROOM_MAX_CHARS=180000  单个复用房间累计字符上限，超过后自动换新房间（Tabbit 房间实测约 266k-281k 后开始不可靠）
# 工具回合不覆盖模型：每个请求只使用客户端所选模型，网关不自动切换
TABBIT_ROOM_SESSIONS=24      内存中保留的会话房间数量上限
TABBIT_EMPTY_RETRIES=2       直连返回空文本时自动重试次数（每次换新的 run id，第二次换新房间）
TABBIT_RUN_ID_RETRIES=2      Tabbit 报 client_run_id 冲突（409）时立即换 id 重试的次数，不触发整条直连通道冷却
TABBIT_SEND_TIMEOUT_MS=600000 单次 Tabbit 请求超时
TABBIT_ADAPTIVE_PACING=1          自适应节流：按 429 自动降速、成功后逐步提速
TABBIT_RPM_START=6                 令牌桶初始速率（每分钟请求数）
TABBIT_RPM_MIN=1                  令牌桶最低速率
TABBIT_RPM_MAX=20                 令牌桶最高速率
TABBIT_RPM_BURST=2                令牌桶突发容量
TABBIT_UI_FALLBACK=0              直连失败时是否回退网页通道（默认关闭）
TABBIT_CANARY_MS=1800000          上游模型目录金丝雀探测间隔（0 关闭）
TABBIT_RATE_LIMIT_RETRIES=3       429 的同模型重试次数
TABBIT_ROUTE_FALLBACK=0      关闭模型兜底链：失败时不切换到其他模型
TABBIT_DIRECT_API=1          直接调用 Tabbit 内部 HTTP/SSE 接口（设为 0 回退网页 UI 自动化）
TABBIT_STRICT_MODELS=0       白名单外模型默认重映射到允许链（设为 1 则直接返回 400）
TABBIT_COOKIE_TTL_MS=600000  直连 Cookie 缓存时长，过期或 401 时自动从运行态浏览器刷新
TABBIT_ANTHROPIC_DEFAULT_MODEL=tabbit/priority  Claude 风格模型名（claude-*）在 /v1/messages 上映射到的 Tabbit 模型
```

### 直连通道（推荐）

文本请求优先走直连：浏览器只负责提供登录 Cookie，实际请求由 Node 直接调用
`/api/v3/chat/rooms`、`/rooms/{id}/runs` 与 `/rooms/{id}/join` SSE 流，不再加载网页、操作 DOM。
对比网页自动化：延迟更低（约 4–7 秒）、支持增量流式输出、不受 Tabbit 前端改版影响；失败时自动回退 UI 通道。

图片/文件附件走 UI 通道：打开“添加引用内容”菜单后通过隐藏的 `input[type=file]` 注入文件，等待 `complete-upload` 完成后发送。不要合成 `ClipboardEvent` 粘贴——Tabbit Browser 会在脚本构造的粘贴携带 File 时关闭整个标签页/上下文。

### 长上下文（房间复用）

Tabbit 单条消息存在约 20500 字符的硬上限（超出会返回 492）。开启 `TABBIT_ROOM_REUSE=1` 后，同一会话的后续请求只把新增消息追加到同一个 Tabbit 房间，历史由 Tabbit 服务端保存并回填给模型，因此不再受单条消息上限约束。网关按“模型 + 首条用户消息”识别会话；当客户端历史被编辑、压缩或回退导致前缀不一致时，会自动新建房间并回退到整段提示词压缩模式。带附件的请求仍走独立通道。

### 稳定性与可观测性

- **流式**：`/v1/chat/completions`、`/v1/responses`、`/v1/messages` 在等待上游时立即返回 SSE 首字节并每 10 秒心跳；客户端断开即取消上游请求。
- **错误语义**：429 → 429 + `Retry-After`，超长 → 413，鉴权 → 401，上游 5xx → 502；不再把所有失败混成一种错误。
- **限流**：令牌桶 + AIMD（`TABBIT_RPM_*`），429 时同模型指数退避（`TABBIT_RATE_LIMIT_RETRIES`），不切换模型。
- **重试语义**：每次真正发送都生成新的 `client_run_id`；同一逻辑回合的重试绝不复用旧 id，避免 Tabbit 返回 409「client_run_id already belongs to room」。并发相同请求仍由网关内存合并。
- **空响应恢复**：直连跑完却没有可见文本时在原房间自动重试（`TABBIT_EMPTY_RETRIES`），避免增量提示词换房间丢历史；仍失败再按可用性回退网页通道。409 run id 冲突单独换 id 立即重试（`TABBIT_RUN_ID_RETRIES`），不会触发整条直连通道冷却。
- **去重与并发**：相同并发请求合并；同一会话串行执行；房间映射持久化到 `%LOCALAPPDATA%\tabbit2api\room-sessions.json`，网关重启后可恢复。复用房间累计超过 `TABBIT_ROOM_MAX_CHARS` 时自动换新房间。
- **大输出分片**：工具结果超过单条预算时自动分片灌入同一房间，再发最终指令，避免截断导致重复读取。
- **任务锚定**：所有压缩/增量提示词固定注入"最新用户任务 + 工作区提示"，长任务在丢历史时也不会忘记目标。
- **观测**：`GET /stats`（需 API key）、`GET /debug`（脱敏诊断）、`GET /dashboard`（可视化面板）；`/health` 含当前 rpm 与令牌数。
- **网页通道**：直连失败默认不回退网页自动化（`TABBIT_UI_FALLBACK=0`），仅附件与思考模式使用 UI。网页通道读取答案时会把渲染后的代码块还原为 Markdown 围栏，长代码不再丢失 ``` 标记。
- **高思考长任务**：前门到 Node 的内部读超时 10 分钟（与 `TABBIT_SEND_TIMEOUT_MS` 一致）；Tabbit UI 弹出“任务模式/直接回答”时自动选择“直接回答”，外部 agent harness 的工具循环不会被截断。
- **金丝雀**：`TABBIT_CANARY_MS` 定时拉取模型目录并记录日志，用于发现上游契约变化。

### 文件输出保护

部分模型会把 HTML/代码当作 Tabbit 网页的“预览/画布”而不是调用客户端工具，导致客户端拿不到文件。网关会自动兜底：

1. 从模型正文中的代码块/完整 HTML 提取文件内容，合成对应的 `write_file`/`Write` 工具调用；
2. 模型只回复“已生成/在预览中”或一句话时，自动追问一次，要求直接输出完整代码块；
3. 优先选择写入类工具（Write/create），不会把编辑型工具误当整文件写入。

因此即使模型拒绝 JSON 协议或声称“已预览”，Qoder 等客户端仍能收到真实的文件写入工具调用。

### 接入 Qoder

Qoder 自定义 provider（baseUrl 指向 `http://127.0.0.1:50124/v1`）可配置以下模型：

```text
tabbit/GLM-5.3-Flash        免费计量（0.1 倍率），声明 256k（实测 266k 可回忆最早内容）
tabbit/MiniMax-M4           高级额度，声明 256k，备选
tabbit/Default              免费默认（free_unlimited，不消耗模型用量）
```

Qoder 中这些模型的 `contextWindow` 声明为 262144（256k）。每个请求只使用客户端所选模型，网关不会自动切换模型；GLM-5.3-Flash 在工具回合会先清洗与协议冲突的系统安全条款，可直接调用 `read_file`/`write_file`。

修改 `~/.qoder/settings.json` 后需要重启 Qoder 或重新加载 provider 才会生效。


## 文档

- [API 参考](docs/api.md)
- [客户端集成](docs/integrations.md)
- [示例配置](examples/README.md)
- [贡献说明](CONTRIBUTING.md)
- [AI/维护者说明](AGENTS.md)

## 使用限制

- 这不是 Tabbit 官方 API。
- 它依赖本地 Tabbit 桌面端安装和登录状态。
- 它面向本地使用，不应直接暴露到公网。

## 许可证

GPL-3.0-only。详见 [LICENSE](LICENSE)。
