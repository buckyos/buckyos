# Builtin Agent Tools 设计整理

本文整理 `src/frame/agent_tool` 中 builtin agent tool 的设计约定，重点关注三件事：

1. 执行函数如何收敛到统一契约
2. 输入参数 schema 如何接入 function call
3. 输出格式怎么稳定落到 `AgentToolResult`

本文只覆盖当前工程内已经实现并对外暴露的 builtin tools，不覆盖外部 bash 命令，也不覆盖 MCP tool。工具在一次 run 中如何被装配、执行环境（Runtime）、取消与长任务的实现规则见 [OpenDAN AgentTool 开发指南](<OpenDAN AgentTool 开发指南.md>)。

## 1. 统一执行模型

builtin agent tool 的核心契约是：

```rust
execute(arguments: AgentArguments) -> AgentToolResult
```

其中：

- `arguments` 是实体化后的工具参数对象，不是 prompt 文本，也不是历史记录片段
- `AgentToolResult` 是唯一标准返回体
- 这是所有 Agent Tool 都应满足的基础 trait 语义

设计约定：

- 每个工具先定义自己的 typed `AgentArguments`，再实现“typed arguments -> AgentToolResult”的执行函数
- bash / action / llm_tool_call 都只是适配入口，负责把外部调用解析成同一个 arguments
- 同一个工具可以支持多种入口，但入口之间不应各自实现一套业务逻辑
- `ToolSpec.args_schema` 必须和 arguments 保持一致，能直接接到 function call
- 所有输入参数都属于 arguments，不属于 `AgentToolResult.detail`
- `cmd_args` 是这次 arguments 的 bash 风格文本表达，用于 Full 展示和调试；它不是结构化参数容器

### 1.1 入口适配

builtin agent tool 目前常见三种入口：

- `bash`：以命令别名形式调用，例如 `agent_tool read uri=demo.txt`
- `action`：以结构化 JSON 参数调用，主要用于写操作
- `llm_tool_call`：以 `ToolSpec.args_schema` 声明的 JSON 调用

每个工具通过 `AgentTool::calling()` 返回的 `CallingConventions` bitflag 声明自己支持哪些入口：

- `CallingConventions::BASH`
- `CallingConventions::ACTION`
- `CallingConventions::LLM`
- `CallingConventions::ALL`

设计约定：

- bash 模式优先面向“像命令行工具一样使用”
- action 模式优先面向“结构化写操作”
- llm_tool_call 模式优先面向“function calling”
- 入口层只做解析、校验和调用转发，最终都应收敛到统一 arguments

### 1.2 实现边界

Agent Tool 的实现不能反向依赖 Agent 相关基础设施。

也就是说，工具主体应当看起来像一个普通功能函数，在一个普通文件系统和普通网络环境里工作：

- 不依赖 Agent Loop、prompt renderer、WorkLog、memory、todo 调度等上层编排语义
- 不从 Agent 上下文里偷取隐式输入；需要的输入必须出现在 arguments 或明确的执行环境里
- 需要操作状态时，直接操作文件、数据库文件或发起网络请求
- 需要路径、URL、token、session id、workspace id 等上下文时，应作为 arguments 或显式 runtime env 输入进入工具
- 工具返回 `AgentToolResult`，但不应该知道这个结果之后会被哪个 Agent 或哪种 prompt 压缩策略消费
- 即使工具处理的是 session、todo、worklog 这类 Agent 领域对象，实现上也应把它们当作普通文件、数据库记录或网络资源来操作
- 内置组里的工具在本 run 的 runtime 中执行：文件工具经 `runtime::files::FileBackend` 读写，命令经 runtime 的 `BashRunner`，因此同一份实现可以跑在 native、remote_ssh 或 remote_node 上
- 调用期间的取消与时限来自 `ToolCallCtx`，工具不自己维护取消监听或 deadline；会在调用返回后继续运行的工作交给 task 管理器并返回 `task_id`（或返回 `pending` + `task_id`，由派发器在 runtime 的等待预算内等），工具自己不在调用里长时间等待

## 2. Function Call Schema

每个支持 `llm_tool_call` 的 builtin tool 都必须提供合适的 `ToolSpec.args_schema`。

设计约定：

- schema 描述的就是 typed arguments
- schema 必须覆盖执行函数需要的全部输入
- schema 中的字段名、类型、枚举值、必填项必须和执行函数实际接收的 arguments 一致
- schema 只描述输入，不描述 `detail` 返回结构
- 对可枚举操作使用 `enum`，例如 `mode: "replace|after|before"`
- 对复杂操作优先定义明确的 object，而不是把 JSON 字符串塞进 string 字段
- 不能为了方便 prompt 展示，把输入字段复制到 `detail`

## 3. 统一输出模型

builtin tool 的标准输出协议是 `AgentToolResult`，详细字段见：

- [agent_tool_result_protocol.md](agent_tool_result_protocol.md)

当前约定可以简化成：

```json
{
  "agent_tool_protocol": "1",
  "status": "success|error|pending",
  "cmd_name": "tool_name",
  "cmd_args": "bash style argument text",
  "title": "one line compressed view",
  "summary": "multi-line compressed view",
  "detail": {}
}
```

其中：

- `agent_tool_protocol` 标识这是 AgentToolResult 协议结果，当前版本是 `"1"`
- `cmd_name` 是工具名或命令名
- `cmd_args` 是 arguments 的 bash 风格参数文本
- `title` / `summary` 是压缩展示字段，不承载机器可读业务语义
- `detail` 或 `output` 承载主返回体；默认只填其中一个
- CLI 对接层应根据 `status` 自动映射退出码：
  - `success` -> `0`
  - `error` -> 非 `0`
  - `pending` -> 非 `0` 或约定中的“未完成”退出码

补充字段按需出现：

- `task_id`：调用返回后仍在运行的工作（task）的 id，`pending` 时必填，`success` 也可以带
- `pending_reason`（自由字符串）/ `check_after`：只在 `pending` 时有意义
- `return_code`：仅当需要保留 shell 退出码语义时使用
- `output`：仅当工具明确要暴露 bash 主文本输出时使用，builtin tool 默认不依赖它


设计原则：

- builtin tool 默认至少返回 `agent_tool_protocol / status / cmd_name / cmd_args / title / summary`
- 结构化业务结果放 object / array `detail`
- 文本型主结果可以放字符串 `detail`，也可以放 `output`
- `summary` 给人读，不要求机读，但要稳定
- `detail` 只放执行结果，不放 arguments 的重复拷贝；旧实现若仍在 `detail` 回显输入参数，应按本约定逐步修正
- 不要把 `detail` 当纯文本 stdout 容器，除非该工具的主结果本身就是文本
- `output` 不是 builtin tool 的默认字段，普通 bash 命令才以 `output` 为主

### 3.1 `detail` 和 arguments 的分工

`detail` 不是输入回显区。它只描述执行后的结果。

例如：

- `read` 的 `content` 是读取结果，可以放在 `detail`
- `write_file` 的 `content` 是输入参数，不应放在 `detail`
- `edit_file` 的 `old_string` / `new_string` 是输入参数，不应放在 `detail`
- `todo` / `worklog_manage` 的 `action` 是输入参数，不应只为了回显而放在 `detail`
- `path`、`mode`、`range` 等输入参数默认不应复制到 `detail`，需要追踪调用时读取 arguments 或 `cmd_args`

如果某个结果字段和输入参数同名，必须确认它表达的是执行后事实，而不是简单回显。

### 3.2 `read_file` 的 CLI 纯文本例外

`read_file` 在 `agent_tool` CLI 下存在一个特例：

- 当“没有 agent 环境”且“stdout 不是 TTY”时
- 自动切换到纯文本模式
- 直接输出读取到的文件内容

这个模式用于管道、流式消费、脚本场景，行为接近 `cat`。

## 4. 当前 builtin tools 一览

### 4.1 内置 `bash` 组

xllm 与 libopendan 的 run 在 `.llm_context` 启用工具但未配置列表时使用内置 `bash` 组。这些工具由 `AgentRuntime::open` 装配，在本 run 的 runtime 中执行。

| Tool | 主要用途 | 代码位置 |
|---|---|---|
| `shell` | 在 runtime 中执行 bash 命令 | `src/llm_bash.rs` |
| `read_file` | 读文件 | `src/file_tools.rs` |
| `write_file` | 覆盖 / 追加写文件 | `src/file_tools.rs` |
| `edit_file` | 基于唯一 old_string 替换文件 | `src/file_tools.rs` |
| `wait_task` / `get_task_state` / `cancel_task` | 跟进 task；仅 `shell` 会把长命令转成 task 时加入（runtime 的等待预算小于 `tools.shell.timeout_ms`） | `src/tasks.rs` |

### 4.2 其它工具

由宿主按需注册（`XllmDeps::with_host_tool`，在 `.llm_context` 的 `tools.tools` 中以 `- name: <tool>` 引用），或作为 CLI 命令在 `shell` 中调用。

| Tool | 入口 | 主要用途 | 代码位置 |
|---|---|---|---|
| `read` | action / llm_tool_call | 按 uri/path 读取内容；无 `://` 时默认文件路径 | `src/read_tool.rs` |
| `get_session` | bash | 读取 session 状态 | `src/lib.rs` |
| `load_memory` | bash / llm_tool_call | 加载记忆摘要 | `src/lib.rs` |
| `todo` | bash | 工作项 PDCA 管理 | `src/todo_tools.rs` |
| `create_workspace` | bash | 创建并绑定 workspace | `src/lib.rs` |
| `bind_workspace` | bash | 切换当前 workspace | `src/lib.rs` |
| `bind_external_workspace` | call | 注册外部 workspace | `src/workspace.rs` |
| `list_external_workspaces` | call | 列出外部 workspace | `src/workspace.rs` |
| `worklog_manage` | bash / call | worklog 结构化管理 | `src/lib.rs` |

### 4.3 CLI task 伪工具

| Tool | 主要用途 | 代码位置 |
|---|---|---|
| `check_task` | 查询 buckyos task | `src/frame/agent_tool_cli_dev/src/lib.rs` |
| `cancel_task` | 取消 buckyos task | `src/frame/agent_tool_cli_dev/src/lib.rs` |
| `finish_task` | 把 buckyos task 结束为完成 / 失败 | `src/frame/agent_tool_cli_dev/src/lib.rs` |

说明：

- 代码位置除 4.3 外都相对 `src/frame/agent_tool/`
- `bind_external_workspace` / `list_external_workspaces` 当前主要走结构化调用
- 4.3 的三个命令只存在于 `agent_tool` CLI，不走 `AgentTool` trait 的注册路径，在 `shell` 里调用；它们与同名的 LLM 工具 `cancel_task` 的分工见第 6 节
- `list_session` 常量已预留，但当前文档不把它当作已完成 builtin tool

## 5. 各工具输入 / 输出约定

### 5.1 `read`

用途：

- 读取文件
- 支持 `file://` 显式文件 URI
- 支持无协议头路径，默认按文件路径处理
- 读取结构化数据并返回 LLM 可处理的文本
- 支持 line offset / limit 分页
- token limit 是 session 属性，默认 20K，不是本函数参数

输入：

```json
{
  "uri": "string",
  "offset": "number|string",
  "limit": "number|string"
}
```

action 形式：

```xml
<read uri="src/foo.rs" offset="0" limit="200"/>
```

detail 关键字段：


- `content`
- `offset`
- `limit`
- `lines_read`
- `total_lines`
- `eof`
- `token_limit`
- `token_truncated`

结果带 `dedup`（[协议](agent_tool_result_protocol.md) `dedup`）：键由规范名（文件是解析后的绝对路径，对象是 canonical object）、窗口和内容摘要组成。当前上下文里已经完整显示过同一窗口、同一内容时，派发器只回一句 `` `<uri>` is unchanged; same as the result of call <call_id> above. ``；工具自己不保存读取状态。


输出约定：

- 顶层固定字段至少包含 `agent_tool_protocol / status / cmd_name / cmd_args / title / summary`
- `cmd_name` 应为 `read`
- `cmd_args` 应渲染成 bash 风格参数文本，例如 `src/foo.rs offset=0 limit=200`
- 读取结果放 `detail.content`
- `summary` 提供读取字节数、offset、total 和 EOF 状态

### 5.2 `write_file`

用途：

- 创建、覆盖或追加文件

输入：

```json
{
  "path": "string",
  "content": "string",
  "mode": "new|append|write"
}
```

detail 关键字段：

- `created`
- `bytes_written`
- `line_count`

输出约定：

- 顶层固定字段至少包含 `agent_tool_protocol / status / cmd_name / cmd_args / title / summary`
- `cmd_name` 应为 `write_file`
- `cmd_args` 表达 path / mode / content 等输入参数
- `summary` 描述本次写入结果，不要把完整写入内容塞进 `summary`
- 主结果放 `detail`
- `detail` 不应包含输入参数 `content`
- 不设置 `output`

### 5.3 `edit_file`

用途：

- 基于唯一 `old_string` 对文件做替换

输入：

```json
{
  "path": "string",
  "old_string": "string",
  "new_string": "string"
}
```

`new_string` 必须不同于 `old_string`。`old_string` 必须在文件中只出现一次；没有命中或命中多处都会失败。


detail 关键字段：


- `matched`
- `changed`
- `line`
- `diff`

输出约定：

- 顶层固定字段至少包含 `agent_tool_protocol / status / cmd_name / cmd_args / title / summary`
- `cmd_name` 应为 `edit_file`
- `cmd_args` 表达 path / old_string / new_string 等输入参数
- `summary` 表达是否产生修改
- 主结果放 `detail`
- `detail` 不应包含输入参数 `old_string` 或 `new_string`

### 5.4 `get_session`

用途：

- 读取当前 session 的快照

输入：

```json
{
  "session_id": "string"
}
```

bash 形式：

```bash
get_session [session_id]
```

detail 关键字段：

- `ok`
- `session`

输出约定：

- 顶层固定字段至少包含 `agent_tool_protocol / status / cmd_name / cmd_args / title / summary`
- `cmd_name` 应为 `get_session`
- `cmd_args` 表达可选的 `session_id`
- `summary` 固定为 `ok`
- 完整 session 数据放 `detail.session`

### 5.5 `load_memory`

用途：

- 按默认检索策略返回 memory 摘要

输入：

```json
{
  "token_limit": "number",
  "tags": ["string"],
  "current_time": "string"
}
```

输出约定：

- 顶层固定字段至少包含 `agent_tool_protocol / status / cmd_name / cmd_args / title / summary`
- `cmd_name` 应为 `load_memory`
- `cmd_args` 表达 token_limit / tags / current_time 等输入参数
- 当前实现把 memory 预览文本直接放在 `detail`
- `summary` 用于表达装载了多少 memory items

备注：

- 这是少数 `detail` 不是 object、而是 string 的工具
- 后续如果要统一，也可以升级成 `{ "text": "...", "item_count": N }`

### 5.6 `todo`

用途：

- workspace 级 todo / note / result / error / PDCA 流转管理

顶层输入：

```json
{
  "action": "list|get|apply_delta|query_pending|render_for_prompt|render_current_details|get_next_ready_todo",
  "workspace_id": "string",
  "todo_ref": "string",
  "agent_id": "string",
  "filters": {},
  "limit": 10,
  "offset": 0,
  "states": ["WAIT"],
  "token_budget": 800,
  "session_id": "string",
  "delta": {
    "op_id": "string",
    "ops": [{}]
  },
  "actor_ctx": {
    "kind": "root_agent|sub_agent|user|system",
    "did": "string",
    "session_id": "string",
    "trace_id": "string"
  }
}
```

bash 形式是一套独立 CLI 子命令体系，例如：

```bash
todo add "title"
todo start T001
todo done T001 "reason"
todo ls --all
todo next
```

detail 常见字段：

- `ok`
- `items`
- `item`
- `notes`
- `deps`
- `version`
- `new_version`
- `before_version`
- `op_id`
- `errors`
- `counts_by_status`
- `has_pending`
- `text`

输出约定：

- 顶层固定字段至少包含 `agent_tool_protocol / status / cmd_name / cmd_args / title / summary`
- `cmd_name` 应为 `todo`
- `cmd_args` 表达 action 和对应输入参数
- `summary` 通常使用 action 名或紧凑操作结果
- 具体业务结果放 `detail`
- `todo` 的详细命令子协议建议未来单独出文档

### 5.7 `create_workspace`

用途：

- 创建本地 workspace
- 写入 `SUMMARY.md`
- 绑定到当前 session

输入：

```json
{
  "name": "string",
  "summary": "string"
}
```

bash 形式：

```bash
create_workspace <name> <summary>
```

detail 关键字段：

- `ok`
- `workspace`
- `binding`
- `summary_path`
- `session_updated`

输出约定：

- 顶层固定字段至少包含 `agent_tool_protocol / status / cmd_name / cmd_args / title / summary`
- `cmd_name` 应为 `create_workspace`
- `cmd_args` 表达 name / summary 等输入参数
- `summary` 当前通常为 `ok`

### 5.8 `bind_workspace`

用途：

- 将当前 session 绑定到指定 workspace

输入：

```json
{
  "workspace": "string"
}
```

bash 形式：

```bash
bind_workspace <workspace_id|workspace_path>
```

detail 关键字段：

- `ok`
- `binding`
- `session_updated`

输出约定：

- 顶层固定字段至少包含 `agent_tool_protocol / status / cmd_name / cmd_args / title / summary`
- `cmd_name` 应为 `bind_workspace`
- `cmd_args` 表达 workspace 输入参数
- `summary` 当前通常为 `ok`

### 5.9 `bind_external_workspace`

用途：

- 将用户提供目录注册为当前 agent 可见的 external workspace

输入：

```json
{
  "name": "string",
  "workspace_path": "string",
  "agent_did": "string"
}
```

detail 关键字段：

- `ok`
- `binding`

输出约定：

- 顶层固定字段至少包含 `agent_tool_protocol / status / cmd_name / cmd_args / title / summary`
- `cmd_name` 应为 `bind_external_workspace`
- `cmd_args` 表达 name / workspace_path / agent_did 等输入参数
- `summary` 当前通常为 `ok`

### 5.10 `list_external_workspaces`

用途：

- 列出 agent 当前可见的 external workspace

输入：

```json
{
  "agent_did": "string"
}
```

detail 关键字段：

- `ok`
- `workspaces`

输出约定：

- 顶层固定字段至少包含 `agent_tool_protocol / status / cmd_name / cmd_args / title / summary`
- `cmd_name` 应为 `list_external_workspaces`
- `cmd_args` 表达 agent_did 输入参数
- `summary` 当前通常为 `ok`

### 5.11 `worklog_manage`

用途：

- Append-only 审计日志的写入与查询。Worklog 不再进入 Prompt，仅供调试 / 事后分析。

输入顶层字段：

```json
{
  "action": "append_worklog|list_worklog|get_worklog",
  "record": {},
  "id": "string",
  "step_id": "string",
  "owner_session_id": "string",
  "workspace_id": "string",
  "type": "string (open enum, e.g. GetMessage / ReplyMessage / agent.file.write)",
  "status": "string",
  "keyword": "string",
  "limit": 20,
  "offset": 0
}
```

detail 常见字段：

- `ok`
- `record`
- `records`
- `total`

输出约定：

- 顶层固定字段至少包含 `agent_tool_protocol / status / cmd_name / cmd_args / title / summary`
- `cmd_name` 应为 `worklog_manage`
- `cmd_args` 表达 action 和对应输入参数
- `summary` 默认使用 action 名或紧凑操作结果

> 历史接口 `append_step_summary / mark_step_committed / list_step / build_prompt_worklog / render_for_prompt`
> 已在 beta2.2 简化中移除，调用会返回 `unsupported action` 错误。详见 `notepads/worklog简化.md`。

### 5.12 `shell`

用途：

- 在本 run 的 runtime（native / remote_ssh / remote_node）中以 bash 语法执行命令
- 执行方式由配置决定，不由模型选择

调用内等多久是 runtime 的预算 `runtime.task_wait_ms`（默认 25000，上限 30 分钟，见 [AgentRuntime 设计](<../AgentRuntime 设计.md>) §7）：25 秒内结束就是同步结果，否则转为 task 返回。`.llm_context` 的 `tools.shell`（详见 [xllm Rust SDK §3](<../xllm_rust_sdk.md>)）只配超时：

| 键 | 默认 | 说明 |
|---|---|---|
| `timeout_ms` | 1800000 | 等到命令结束时的默认超时 |
| `max_timeout_ms` | 3600000 | `timeout_ms` 的上限，0 = 不限 |

有 task 管理器且预算小于 `timeout_ms` 时，命令等满 `wait_ms` 仍未结束就转为 task 返回；否则等到结束或 `timeout_ms`，超时结束命令。

输入（按上面两种情况二选一出现 `wait_ms` 或 `timeout_ms`；Session 宿主（`HostProtocolFlavor::Session`）不出现 `wait_ms`：等多久只是 runtime 的预算，模型给的 `wait_ms` 被忽略，说明改为“结束会作为输入带回”）：

```json
{
  "command": "string",
  "cwd": "string",
  "wait_ms": "number (转 task 时；缺省为预算，上限 30 分钟；Session 宿主无此参数)",
  "timeout_ms": "number (等到结束时)",
  "intent": "string (可选：为什么现在调用、期望得到什么；不传给命令)"
}
```

`read` / `read_file` / `write_file` / `edit_file` / `shell` 这组标准工具都带可选 `intent`（`IntentPolicy::Optional`）：`XllmToolManager` 取出并记录（`intent_of(call_id)`），不传给工具；宿主 behavior 声明 `call_intent` 时由宿主对全部工具改为必填（`IntentPolicy::Required`）。

`cwd` 在 `filesystem_policy = workspace`（默认）时限制在工作目录内。

结果：

- 命令结束：退出码 0 且未超时为 `success`，否则 `error`；`return_code` 是退出码，`output` 是 stdout + stderr 混合文本（过长时保留头 1/4、尾 3/4）
- detail 关键字段：`command`、`cwd`、`exit_code`、`stdout`、`stderr`、`output`、`output_truncated`、`timed_out`、`duration_ms`、`engine`、`runtime`
- 等满 `wait_ms` 仍在运行：`success` + `task_id`（一律进程内 `local:shell:<call_id>`）+ `partial_output`，`output` 写明已运行时长、已有输出；跟进方式（xllm 为 `wait_task` / `get_task_state` / `cancel_task`，Session 宿主为“结束会作为输入带回”加 state / cancel）作为 `hints[{once: "shell.task_followup"}]` 每个 session 只说一次；detail 为 `command`、`task_id`、`elapsed_ms`、`runtime`、`still_running`、`cancellable`
- task 结束后的结果与同步结束时逐字相同：`ShellTask` 用同一个 `shell_finished_result` 生成信封，`TaskResult::from_tool_result` 取它的 `observation_text` 与视图（取消时为 `shell_cancelled_result`，detail 带 `cancelled: true`）
- 等到结束时超时：`error`，`timed_out = true`，命令已结束，`summary` 给出加大 `timeout_ms` 或改用 nohup / setsid 的提示
- 命令是简单命令且 stdout 是合法 AgentToolResult 时转发该结果，规则见 [agent_tool_result_protocol.md](agent_tool_result_protocol.md#shell-约定)

打断、平滑结束、run deadline（`ToolCallCtx`）：

- native、remote_ssh、remote_node：结束命令（native 整个进程组 SIGKILL，remote_ssh 按记录的 pid kill，remote_node 请求目标 Executor 取消并等待确认），返回 `AgentToolError::Cancelled`，说明可能已有部分副作用；remote_node 未确认停止时返回 `Transport`（`effect_unknown`）
- 命令留下的后台进程（`&`、nohup、setsid、守护进程）在任何情况下都不被追杀

执行目录：每条命令写 `command` / `stdout` / `stderr` / `exit` 到执行目录（native：`runs/<run_id>/exec/<call_id>/`；remote_ssh：`/tmp/llm-runtime-<uid>/<run_id>/<call_id>/`）。执行器崩溃后，恢复时按 call_id 从这里读回已结束命令的结果（task `local:shell:<call_id>`）；命令没有结束时据此说明“结果未知”，`shell` 不会被重做。task 也可从这里读回结果。

命令环境里有 `XLLM_CALL_ID` / `XLLM_RUN_ID`（本次调用与 run 的 id，可作命令所建对象的幂等键）；run 提供 task CLI 桥时还有 `XLLM_TASK_ENDPOINT`。

## 6. task 工具

调用返回后仍在运行的工作称为 task，id 前缀表示归属：`local:<kind>:<n>` 属于执行器进程内的 `InProcessTaskManager`（`shell` 为 `local:shell:<call_id>`）；其它 id 属于 buckyos task-mgr。

`shell` 到期转出的命令一律留在执行器进程内的 task-mgr（`XllmDeps.local_tasks`，每进程一份，task 可跨 run 查询），不交给 Zone TaskMgr（简单 Work Session TODO Q1）：

- 只有命令本身的实现就是 krpc、服务端返回任务 id 的工具（`ask_user` 的 `human.input/v1`、AICC 等）才产生进程外 task（`t-<hex>`），宿主用 `tasks_zone::ZoneTaskResolver`（`XllmDeps.buckyos_tasks`）只读地解析它们：状态、等待、请求取消。
- 宿主退出前调用 `InProcessTaskManager::release_running`（OpenDAN Loader 的 shutdown、xllm 暂停时）：命令交给 OS 继续跑，执行目录记下它的结局。
- 进程重启后 `local:shell:<call_id>` 由执行目录回答：有 `exit` → 结束（从 stdout / stderr 尾部组装结果）；目录在但没有 `exit` → unknown（“the executor restarted … the command may still be running, check <exec_dir>”），由模型决定。

### 6.1 LLM 工具：`wait_task` / `get_task_state` / `cancel_task`

三个工具共用宿主的 `RunningTaskResolver`（`tasks::CompositeTaskResolver`）：`local:` id 由进程内 task 管理器回答，进程已不在时 `shell` task 从执行目录读回结果；其它 id 交给宿主注入的 resolver（`XllmDeps.buckyos_tasks`，Zone 下为 `ZoneTaskResolver`），没有注入时状态为 unknown。Zone 解析器的结果规则：结果是 AgentToolResult 信封时用这个信封，否则把结果 JSON 作为正文（如 `human.input/v1` 的回答）；别的 runner 建的 `tool.shell/v1` task 按 shell 的形状读。`result_seen` 标记模型已读过的结果（`state` / `wait` / `cancel` 返回结束态时记为已读），run 结束后不再作为事件重复投递；宿主自己的查看（后台输出、回复时是否仍有 task、最终 report 的门槛）用 `peek`，不算已读，否则 task 在模型继续工作时结束，它的结果会被吞掉；`active()` 列本 context 跟进的 task（xllm 据此判断回复时是否仍有 task 在运行）。

Session 宿主（Agent Session）自己跟进 task、把结局作为输入带回，并在每次推理前给出新输出，所以 `bash` 组只注册 `cancel_task`（不注册 `wait_task` / `get_task_state`：2026-11-02 真实模型 DV 中模型拿 `get_task_state` 连续轮询 19 次，抵消了“订阅代替等待”）；`agent-session task` 只有 `state | cancel`（UI 会话没有推理前的任务背景，保留 `state` 看一次输出），task 桥对 Session 宿主的 `wait` 返回拒绝（`refused`）。

| Tool | 输入 | 行为 |
|---|---|---|
| `wait_task` | `task_id`，`wait_ms`（默认 25000） | 等到 task 结束或 `wait_ms`，返回当时状态。工具内等待最长 30 分钟，更长的 `wait_ms` 按 30 分钟截断。打断只停止等待，task 继续 |
| `get_task_state` | `task_id` | 立即返回当前状态 |
| `cancel_task` | `task_id` | 停止可取消的 task；不可取消时返回 `error`，task 继续运行 |

`wait_task` / `get_task_state` 声明为幂等（恢复时可以重做）。结果文本由 `agent_tool::task_model::task_state_observation` 生成，与派发器调用内等待的结果、Session 带回的 `<<task_result>>` 一致：

- 仍在运行：`success`，说明已运行时长、输出尾部和下一步用法
- 已结束：按 task 成功与否返回 `success` / `error`，内容是最终输出
- 状态未知（进程已退出且没有记录、task-mgr 不可达）：`error`，提示先核实实际状态再决定是否重做

### 6.2 CLI 伪工具：`check_task` / `cancel_task` / `finish_task`

在 `shell` 里通过 `TaskManagerClient` 直接操作 buckyos task-mgr。

```bash
check_task <task_id>
cancel_task <task_id> [--recursive]
finish_task <task_id> [failed] [--message <text>]
```

输出约定：

- 结果仍优先满足 `agent_tool_protocol / status / cmd_name / cmd_args / title / summary`
- `check_task`：task 状态映射成 `success|error|pending`，可能带 `task_id` / `pending_reason` / `check_after` / `return_code`；detail 是规范化后的 task（`task`）
- `cancel_task`：可选递归取消；detail 常见字段 `task`、`interrupt_error`
- `finish_task`：默认调用 TaskManager `update_task` 写入 `Completed` 和 `progress=100.0`；`failed` / `--failed` 调用 `update_task_error` 写入 `Failed` 和错误消息；detail 常见字段 `task`、`finish_outcome`

### 6.3 分工

- 模型先用 LLM 工具：`local:` task 由 runtime 自己处理，宿主注入了 buckyos resolver 时 buckyos task 也走这条路
- 遇到 buckyos task 而宿主没有注入 buckyos resolver（LLM 工具返回状态未知 / 不支持取消）时，在 `shell` 里调用 CLI 伪工具
- LLM 工具 `cancel_task` 与 CLI `cancel_task` 同名：前者是 function call，后者是 `shell` 命令，二者不会冲突

## 7. 后续文档拆分建议

为了避免这份文档继续膨胀，建议后续按主题拆成几个子文档：

1. `file_tools_protocol.md`
   统一整理 `read_file / write_file / edit_file`
2. `todo_tool_protocol.md`
   详细整理 `todo` 子命令和 `apply_delta` 操作集
3. `workspace_tools_protocol.md`
   统一整理 workspace 相关工具
4. `task_tools_protocol.md`
   统一整理第 6 节的 task 工具与 task 状态模型

## 8. 文档维护原则

- 以当前代码为准，不追求历史兼容描述
- 参数名必须与 `ToolSpec.args_schema` 或 CLI 实现保持一致
- builtin tool 的顶层固定字段说明必须与 `agent_tool_protocol / status / cmd_name / cmd_args / title / summary / detail|output` 约定一致
- 输出字段必须与 `detail` 实际返回结构一致
- `detail` 只记录执行结果，不重复 arguments
- 输入参数必须能从 arguments schema 和 `cmd_args` 找到
- 如果工具存在“JSON 模式”和“纯文本模式”双轨行为，必须明确写清楚切换条件
