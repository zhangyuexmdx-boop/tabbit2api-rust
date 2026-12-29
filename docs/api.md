# API 参考

## 概览

Tabbit2API 对外暴露的是本地兼容层，不是 Tabbit 官方 API。默认监听地址：

```text
http://127.0.0.1:50124
```

默认本地占位 API 密钥：

```text
sk-tabbit-local
```

统一模型名：

```text
tabbit/priority
```

## 认证

- OpenAI 风格客户端使用 `Authorization: Bearer <key>`
- Anthropic 风格客户端使用 `x-api-key: <key>`
- 可通过环境变量 `TABBIT_API_KEY` 覆盖默认值

## 路由总览

| 路由 | 用途 |
| --- | --- |
| `GET /health` | 本地健康检查 |
| `GET /v1/models` | OpenAI / Anthropic 模型列表 |
| `GET /v1/models/{model_id}` | 单模型详情 |
| `GET /v1/quotas` | 当前 Tabbit 订阅周期用量（需 API key） |
| `POST /v1/responses` | OpenAI Responses |
| `POST /v1/chat/completions` | OpenAI Chat Completions |
| `POST /v1/assistants` | OpenAI Assistants |
| `POST /v1/threads` | OpenAI Threads |
| `POST /v1/threads/{thread_id}/runs` | OpenAI Runs |
| `GET /v1/realtime` | OpenAI Realtime text WebSocket |
| `POST /v1/messages` | Anthropic Messages |
| `POST /v1/messages/count_tokens` | Anthropic token count |

## `GET /health`

`/health` 不会主动发起 Tabbit 消息请求，适合做启动后自检。

运行态初始化后，响应还会包含当前页面 URL、`isLoginPage`、登录桥接状态和最近一次桥接错误等诊断字段。`isLoginPage=true` 表示运行态已经进入登录页，即使缓存状态仍显示存在 token，也需要重新执行 `tabbit2api-rust login --refresh`。

典型返回：

```json
{
  "status": "ok",
  "mode": "tabbit-web-bridge",
  "runtimeInitialized": false,
  "modelCache": {
    "cached": false,
    "modelCount": 0,
    "expiresAt": null,
    "ttlMs": 0
  },
  "queue": {
    "active": 0,
    "busy": false
  },
  "runtimeProfile": {
    "labProfileDir": ".../tabbit2api/tabbit-user-data",
    "defaultProfileDir": "",
    "syncWarnings": []
  },
  "lastBridgeError": null
}
```

`syncWarnings` 只包含相对路径和错误码，用于提示登录态相关文件是否因 Tabbit 正在运行、文件锁或权限问题没有复制成功。若这里出现 `Default/Network/Cookies`、`Local State` 等条目，请关闭所有 Tabbit 窗口后运行：

```powershell
tabbit2api-rust login --refresh
```

## `GET /v1/models`

- 默认返回 OpenAI `models` 列表结构
- 当请求头包含 `anthropic-version` 或 `x-api-key` 时，返回 Anthropic 风格模型列表
- `tabbit/priority` 是虚拟模型别名，会按内置优先级路由到实际模型
- 目录中的具体模型（`tabbit/Default`、`tabbit/GLM-5.3-Flash` 等）也可直接使用
- Anthropic 风格列表会同时列出 `tabbit/priority` 与当前可用目录模型

## `GET /v1/models/{model_id}`

- `tabbit/priority`、目录中的 `tabbit/<model>` 以及 Claude 风格模型名（如 `claude-sonnet-4-5`）都可解析
- 路径中的 `/` 需要 URL 编码，例如：

```text
GET /v1/models/tabbit%2Fpriority
```

## `GET /v1/quotas`

读取当前已登录 Tabbit 账号的订阅周期用量，供 Fmodel 等本地额度管理工具使用：

```powershell
curl.exe -H "Authorization: Bearer sk-tabbit-local" http://127.0.0.1:50124/v1/quotas
```

返回中的 `usage_percentage` 是 Tabbit 网页显示的**已用百分比**，不是 token 数、货币余额或剩余积分。响应同时提供计划名称、状态、周期与重置时间，并主动移除 `user_id` 等账号标识。该接口读取 Tabbit 网页内部接口，不是官方公开 API；上游改版时可能暂时不可用，网关会返回错误而不会猜测额度。

## `POST /v1/responses`

兼容 OpenAI Responses API，支持文本输入、历史消息、工具调用和附件归一化。

重点行为：

- 默认从 `input` 中抽取文本内容
- 支持 Responses 的 `function_call` / `function_call_output`（及 `custom_tool_call*`）历史项
- 工具定义同时接受 Responses 扁平格式（`{type:"function", name, parameters}`）与嵌套 `function` 格式
- 非流式返回 `message` 与 `function_call` 输出项；流式返回 `response.function_call_arguments.delta/done` 等完整事件，并回填真实 `usage`
- 失败时以标准 `response.failed` 事件结束流
- 支持常见图片、PDF、HTML 和远程 URL 附件
- 当模型不可用时会按优先级进行有限回退

## `POST /v1/chat/completions`

兼容 OpenAI Chat Completions API。

重点行为：

- 接收 `messages`
- 支持 `stream`，流式工具调用增量携带 `index`，非流式最终 `message.tool_calls` 不携带 `index`
- 支持 `stream_options.include_usage`（结束时追加 `choices: []` 的 usage 块）
- 支持工具调用的结构化来回传递；`tool_choice: "none"` 会真正隐藏工具
- 未知工具名会作为错误工具结果回喂模型重试，而不是直接让整轮失败
- 仍使用 `tabbit/priority` 作为统一模型入口，也可直接指定目录模型

## Assistants / Threads / Runs 兼容层

提供本地文本版 Assistants 工作流兼容层，状态默认保存在用户级 runtime 目录：

```text
Windows: %LOCALAPPDATA%\tabbit2api\openai-assistants-state.json
macOS: ~/Library/Application Support/tabbit2api/openai-assistants-state.json
Linux: ~/.local/share/tabbit2api/openai-assistants-state.json
```

常见用途：

- 本地 assistant / thread / run 状态持久化
- 文本型 tool call 循环
- 流式 assistant 事件输出

## `GET /v1/realtime`

- 提供 OpenAI Realtime 风格的文本 WebSocket 兼容层
- 当前不支持音频
- 适合需要事件流的本地客户端接入

## `POST /v1/messages`

Anthropic Messages 兼容层，适合 Claude Code、OpenClaw 等客户端。

重点行为：

- 接受 Anthropic 风格消息结构
- 模型名接受 `tabbit/priority`、`tabbit/<model>`，以及 `claude-*` / `anthropic/*`（映射到 `TABBIT_ANTHROPIC_DEFAULT_MODEL`，默认 `tabbit/priority`）
- 支持流式事件与 `tool_use` / `tool_result` 多轮工具循环
- 支持附件透传到 Tabbit 侧能力

## `POST /v1/messages/count_tokens`

- 提供近似 token 计数
- 主要用于 Anthropic 风格客户端的前置检查

## 模型路由

`tabbit/priority` 会优先尝试内置主路由模型，若遇到可重试的上游不可用错误，再落到备选模型。

这层路由只影响本地兼容层对 Tabbit 的选择，不改变客户端看到的统一模型名。

如果 Tabbit 返回 `[492] 欢迎使用 Tabbit 浏览器...`，网关会将其视为运行时 profile 未通过 Tabbit 浏览器登录态校验，而不是普通模型繁忙错误。请先关闭所有 Tabbit 窗口并刷新登录态；如果 `tabbit2api-rust login --refresh` 后仍失败，先用最小 `POST /v1/responses` 请求验证网关是否能发送普通文本。

如果最小请求正常，但 Codex / Claude Code 等客户端仍失败，请查看错误中的 `Prompt diagnostics`。这些客户端可能携带隐藏系统提示和历史上下文，实际 prompt 会明显长于可见消息。Tabbit2API 会在超过 19000 字符时自动压缩 system、developer 和旧历史上下文，并把发送长度控制在 Tabbit 实测约 20500 字符的上限以内；最新用户消息不会被截断。若安全压缩后仍然超限，接口会返回 `invalid_request`，此时需要减少当前用户输入、附件元数据、工具 schema 或最近上下文。

## 调用示例

健康检查：

```powershell
curl.exe http://127.0.0.1:50124/health
```

获取模型列表：

```powershell
curl.exe -H "Authorization: Bearer sk-tabbit-local" http://127.0.0.1:50124/v1/models
```

Responses 请求：

```powershell
curl.exe -X POST ^
  -H "Authorization: Bearer sk-tabbit-local" ^
  -H "Content-Type: application/json" ^
  -d "{\"model\":\"tabbit/priority\",\"input\":\"hello\"}" ^
  http://127.0.0.1:50124/v1/responses
```

更完整的客户端接入说明见 [集成文档](integrations.md)。
