# AgentRuntime 设计

> 核对日期：2026-11-01。本文按当前工作区实现整理，代码基线为 `2bbabf6aa` 之上的工作区。
> 本文描述 `agent_tool::runtime::AgentRuntime` 及其与 xllm、llm_context、libopendan 的接口。已实现能力与后续规划分开列出；历史 TODO 中的接口和实施顺序不作为当前契约。

## 1. 定位与依赖边界

AgentRuntime 是 Agent 工具执行环境的统一入口：根据配置选择执行体，打开工具集，提供执行环境信息，并在恢复时解释未得到持久结果的调用。它让 shell 和内置文件工具使用一致的目标、工作目录与身份，使 xllm 可以脱离 AgentSession 独立使用这些能力。

“Runtime 下移到 llm_context 层”指执行能力下移到可独立运行 LLM Context 的公共基础设施层。**Rust 依赖方向仍是 `agent_tool → llm_context`**：

| 组件 | 职责 |
| --- | --- |
| `llm_context` | 推理循环、工具调用协议、Observation、快照与 checkpoint 时机；定义 `ToolManager`、`CheckpointHook` 等小接口，不认识 task，循环里不等待，不依赖具体 Runtime、SSH 或 Session |
| `agent_tool::runtime` | Runtime 配置（含调用内等待预算）、构造、目标识别、shell/文件后端、环境信息与中断结果查询 |
| `agent_tool::xllm` | 配置合并、工具集装配与派发（调用内等 task、按 call_id 恢复）、提示词、Run 持久化、Runtime 与 LLMContext 的连接 |
| `libopendan` | Session 的输入、Turn、状态提交、Runtime requirement/binding、helper/PATH、租约和工具调用纪律；在循环外跟进 task 与子 Session，把结束作为输入带回 |
| `opendan` | 常驻 Agent Loader，装配服务依赖并托管 Session |

```mermaid
flowchart TD
    H["宿主：xllm CLI / libopendan"] --> X["xllm：配置、Run、工具装配"]
    X --> R["AgentRuntime.open"]
    R --> S["XllmToolManager：Sandbox + ToolManager"]
    H --> L["LLMContext"]
    L -->|call_tool| S
    S --> B["BashRunner / 文件后端"]
    B --> N["native / remote_ssh / remote_node"]
    S --> M["MCP 服务"]
    S --> T["宿主进程内工具"]
```

统一的是工具注册与派发入口。MCP 工具仍在对应服务执行，宿主工具仍在宿主进程执行；选择远端 Runtime 不会搬迁这些工具、LLM Provider、Session 状态或控制侧文件。

本文中的 `Sandbox` 是执行接口，不承诺 OS 隔离。它也不等于旧 OpenDAN 设计里进程级的同名 `AgentRuntime`。Session 生命周期、Node Executor 服务、AgentRootFS 各有自己的边界。

源码入口：[runtime/mod.rs](../../src/frame/agent_tool/src/runtime/mod.rs)、[llm_context/deps.rs](../../src/frame/llm_context/src/deps.rs)。

## 2. 核心抽象

### 2.1 AgentRuntime 与 Sandbox

以下签名对应当前实现，省略 import；`XllmResult<T>` 在此表示 `Result<T, XllmError>`：

```rust
#[async_trait]
pub trait AgentRuntime: Send + Sync {
    fn descriptor(&self) -> &RuntimeDescriptor;
    fn config(&self) -> RuntimeConfig;
    async fn info(&self) -> XllmResult<RuntimeInfo>;
    async fn open(
        &self,
        ctx: &RuntimeOpenCtx,
        tools: &ToolsConfig,
        deps: &XllmDeps,
    ) -> XllmResult<(EffectiveTools, XllmToolManager)>;
    async fn describe_interrupted(&self, run: &RunBinding, call: &AiToolCall) -> String;
}

#[async_trait]
pub trait Sandbox: ToolManager {
    fn workdir(&self) -> &str;
    fn env_check(&self) -> serde_json::Value;
    async fn exec(
        &self,
        request: BashRunRequest,
        ctx: &SessionRuntimeContext,
    ) -> Result<BashRunOutput, AgentToolError>;
}
```

`open` 接收未展开的 `ToolsConfig`，复用 xllm 的工具选择与装配逻辑，返回有效工具描述和派发器。当前返回的具体类型是 `XllmToolManager`，它实现 `ToolManager` 和 `Sandbox`，不是旧稿中的 `Arc<dyn Sandbox>` 返回值。

`Sandbox::exec` 是直接执行命令的内部接口；LLM 的 `shell` 调用则经过工具参数解析、task 策略、结果归一化等完整路径。两者使用同一个执行后端，但不应把直接调用 `exec` 当作自动具备全部 Run 持久化与工具调用上下文。

### 2.2 配置、身份与环境信息

| 类型 | 内容与用途 |
| --- | --- |
| `RuntimeConfig` | 用户声明的执行机制与连接配置，以及调用内等待预算 `task_wait_ms`；打开后可得到归一化配置 |
| `RuntimeDescriptor` | `runtime_id / kind / host / target / workdir / capabilities`；用于记录实际执行目标和恢复核验 |
| `RuntimeInfo` | `id / kind / os / arch / hostname / shell / cwd / tools / current_time / timezone / target / platform / shell_kind`；供提示词与状态展示使用（后两项见 §6.2） |
| `RuntimeOpenCtx` | 控制侧 `workdir`、`run_id`、`loop_model`、工具 `sources`、宿主 `env`、`path_prefix`、共享 `run` 绑定槽 |
| `RunBinding` | Run 的 ID 和可选控制侧目录；命令执行目录、Node 操作 locator 由此定位 |

`RuntimeOpenCtx` 不引用 SessionDir、Binding 或租约类型，也没有旧稿中的 ExecutionRegistrar。`RuntimeDescriptor` 在实际打开、探测目标后才可作为绑定依据；仅构造对象时的 provisional descriptor 不代表已经验证过目标。

`id` 是 Runtime 的身份标签，不是 profile 查找键，也不能替代目标核验。native/SSH 默认由 kind 与目标摘要派生 ID；Node 默认由 node DID、profile 和配置工作目录派生。恢复仍核对完整 descriptor。

native 目标包含本机身份与 uid；`AGENT_TOOL_HOST_ID` 可提供稳定宿主标识，未设置时使用 hostname/machine-id。SSH 保存实际连接与远端探测信息。Node 保存 node DID、profile、uid/gid、实际工作目录、持久 `store_id` 和协议版本，防止旧操作被解释为另一目标或另一份执行账本上的操作。

`capabilities` 目前包含 `tools / network / os`，用于描述能力，不是授权规则。尤其 native/SSH 的 `network=true` 不能解释为已实现网络隔离或网络访问控制。

## 3. 执行体与接入范围

| kind | shell 与文件执行位置 | 已实现的接入范围 | 主要边界 |
| --- | --- | --- | --- |
| `native` | Runner 所在 OS/容器，当前用户 | xllm、libopendan Session；默认执行体 | 不创建容器、不提供额外 OS 隔离；Unix 与 Windows 使用各自本机 shell 实现 |
| `remote_ssh` | 目标机器上的 shell 和文件系统 | 独立 xllm，或具备所需依赖的 SDK 宿主 | 系统 OpenSSH、远端 Linux/bash/SFTP；完整 Session helper 尚未部署 |
| `remote_node` | Node Executor Command Stream 对应的节点、profile 与 OS 身份 | xllm CLI、注入 connector 的 SDK 宿主、libopendan Session（冻结到 `host` / 其它节点 runtime 的 Session） | 需要实际节点授权与连接器；模板 `__EXEC__` 尚未支持；命令只来自节点自身 PATH，不按命令名回到控制侧执行（见 §6.2） |
| `site` | 网站页面：工具是页面给的 JS 函数，没有 shell 与文件系统 | 网站用 TS 运行时自己构建（[xllm TS 运行时](./xllm_ts_runtime.md)）；Rust 侧报 `Capability` | 能力只来自页面代码，配置只能收窄 |

native 的 Windows 实现使用 PowerShell；不能将公共 Runtime 契约限定为“所有目标都运行 Linux Bash”。`BashRunner` 是现有代码中的抽象名称，命令语法仍取决于实际执行体。

`RuntimeRegistry::from_config` 构造 native/SSH；`from_config_with(config, deps)` 另支持 `remote_node`，要求 `XllmDeps.node_executor`。缺少依赖时报 `Capability`，不回退到 native。xllm CLI 的新建和恢复路径已注入 `BuckyosNodeConnector`，按需取得 BuckyOS runtime、连接和 session token。

`container / container_host / http_proxy_runtime` 仍是规划名称，选择时返回 `Capability`；`site` 只由 TS 运行时实现，Rust 侧选择它同样返回 `Capability`。未识别的 kind 返回 `Config`。

### 与 executor 工具组的区别

`group:executor` 已提供 `executor_list / executor_call`，用于选择在线 Agent Daemon 的具体目标并执行一次操作，或一次投递最多 8 条互相独立的命令。目标是 `executor_id / profile_id / store_id`，当前连接（generation）由客户端向 control-panel 查得，再取流路由连接；这不是第四种 Runtime kind，也不会改变当前 Session 的 Runtime binding。它与 `remote_node` 复用部分 Node 客户端和持久操作定位机制，断线时用同一个 `op_id` 重发的规则也相同，区别在连接、目标和记录位置。

源码入口：[runtime/node.rs](../../src/frame/agent_tool/src/runtime/node.rs)、[runtime/executor.rs](../../src/frame/agent_tool/src/runtime/executor.rs)、[run_local_llm.rs](../../src/frame/agent_tool/src/run_local_llm.rs)。节点服务设计另见 [Node Executor 设计](../arch/node_exector.md)。

## 4. 配置与合并

### 4.1 配置结构

`.llm_context` 的顶层 `runtime` 使用严格字段校验：

| 字段 | 含义 |
| --- | --- |
| `kind` | 缺省 `native` |
| `id` | 可选非空身份标签 |
| `workdir` | 执行侧工作目录；native 缺省使用宿主传入目录，远端必须显式提供目标绝对路径 |
| `env` | 执行环境覆盖，按键合并；不是控制侧凭据存储 |
| `remote_ssh` | `host` 必填；可选 `user / port / identity_file`，其余遵循本机 OpenSSH 配置 |
| `remote_node` | `node_did / profile_id` 必填；端点与 session token 来自宿主 connector |
| `baseline` | 旧字段，可选 `standard / extended`：早先版本的 Run 把它写进保存的配置，恢复时还要读得了。照旧接受，读入后忽略，不再写出，也不进 RuntimeInfo 和提示词（2026-12-10 起没有环境基线，见 [OpenDAN Agent-Session-Runtime](<../opendan/OpenDAN Agent-Session-Runtime.md>) §5.3） |
| `task_wait_ms` | 一次工具调用在调用内等它交出的 task 的预算，缺省 25 秒（25 秒内结束即同步结果），超过 30 分钟按 30 分钟计，0 被拒绝（§7）。是策略，不是身份：不参与 `runtime_id` 派生，也不进 descriptor |

不存在 runtime 级的 `policy / fs_view / path_layers / limits` 字段；未知字段和与最终 kind 不匹配的连接块被拒绝。宿主内部使用的 `runtime_path_prefix` 不是公开的 RuntimeConfig 字段。

以下为三份独立配置示例：

```yaml
runtime:
  kind: native
  workdir: ./workspace
  env:
    LANG: en_US.UTF-8
```

```yaml
runtime:
  kind: remote_ssh
  workdir: /home/dev/workspace
  remote_ssh:
    host: dev-box
    user: dev
    identity_file: ~/.ssh/id_ed25519
```

```yaml
runtime:
  kind: remote_node
  workdir: /srv/agent-work
  remote_node:
    node_did: did:dev:example-node
    profile_id: dev
```

示例中的目录、SSH 目标和 Node DID/profile 均需替换为实际可用值。Node 的绝对路径判定也接受 Windows 盘符路径，具体可执行能力仍由目标平台和 profile 决定。

### 4.2 配置来源与路径语义

独立 xllm 从控制侧工作目录向父目录一直查找到根目录，按祖先到子目录合并 `.llm_context`，再应用任务覆盖。hosted xllm 的 `prepare_hosted` 使用宿主传入的 JSON 配置，不做这次目录发现。

同 kind 逐字段覆盖，`env` 按键覆盖；显式切换 kind 时先重置整个 runtime，再应用当前层。CLI `--runtime` 只覆盖 kind，连接字段仍需配置提供；该参数只用于新任务，不能在 resume/status/result 时换执行体。

本地路径按声明该字段的配置文件目录解析：native 的 `workdir`、SSH 的 `identity_file` 都属于这类。SSH workdir 必须是远端 `/...` 绝对路径；Node workdir 按节点路径规则校验。远端 workdir 不在控制侧 canonicalize，也不拼接控制侧目录。

配置解析阶段处理路径来源；native 打开时还会 canonicalize 并确认目录存在。恢复沿用 Run 中保存的有效配置，不重新发现 `.llm_context`。

实现：[RuntimeConfig](../../src/frame/agent_tool/src/runtime/mod.rs)、[xllm 配置合并与 prepare](../../src/frame/agent_tool/src/xllm.rs)。

## 5. 构造与打开流程

一次新 Run 的关键顺序是：

1. 合并并校验有效配置，确定控制侧工作目录。
2. 构造 `RuntimeOpenCtx`，装入宿主环境、PATH 前缀和 Run 绑定槽。独立 xllm 的 prepare 阶段使用 `pending` 占位 run_id。
3. `open_runtime` 使用宿主注入的 `XllmDeps.runtime`，或经 registry 构造；注入对象也必须与有效配置一致，不一致报 `RuntimeMismatch`。
4. `AgentRuntime.open` 初始化或连接执行体，确认实际工作目录、身份与所需能力，再装配 shell、文件、task、MCP 和宿主工具。
5. 取得实际 descriptor 与 RuntimeInfo；start 阶段分配真实 Run ID、绑定 Run 目录，保存恢复所需事实，再推进 LLMContext。

native/SSH 的目标初始化由 `OnceCell` 保存。SSH 连接失败、Node 登录/能力不足等在打开阶段返回，不等到模型发出首个 shell 命令才静默改用另一目标。

`XllmDeps` 的相关扩展点包括 `runtime / node_executor / host_tools / runtime_env / runtime_path_prefix`，以及 task 解析器和 shell task manager。Runtime 复用 `build_runtime_toolset`，避免为每种执行体复制工具选择、结果协议和任务处理逻辑。

### 控制侧与执行侧

| 内容 | 所在位置 |
| --- | --- |
| `.llm_context`、提示词素材、`__INCLUDE__` 文件 | 控制侧 |
| `run.json`、快照、日志、Run 锁 | 控制侧 |
| shell 的 cwd、内置文件工具访问的文件 | 执行侧 `runtime.workdir` |
| native 的命令执行目录 | 控制侧 Run 的 `exec/<call_id>/`，与执行侧同机 |
| SSH 命令执行目录 | 远端 `/tmp/llm-runtime-<uid>/<run_id>/<call_id>/` |
| Node 操作 locator | 控制侧 Run 的 `runtime_operations/<call-key>.json`；实际状态、结果和输出由目标 Executor 保管 |

native 保留本机工作目录锁；远端工作目录不取控制侧本地 flock。宿主设置 `skip_workdir_lock` 时自行协调共享 workspace，不能据此宣称获得跨 Runner 的远端目录互斥。

上表的 native 持久执行目录以已绑定 Run 目录及 call_id 为前提；模板或直接 SDK 执行缺少该绑定时可使用临时目录，不能按持久 Run 的恢复保证理解。

## 6. 工具、环境与提示词

### 6.1 shell 与文件操作

内置 shell 与 read/write/edit 使用同一执行体。native 使用本地文件后端；SSH 用远端路径解析和 SFTP；Node 以目标侧操作完成读取、整文件写入和编辑，避免把一次远端 edit 拆成无调用身份的本地读改写。

`tools.filesystem_policy` 的 `workspace / unrestricted` 继续有效。路径约束在实际目标文件系统上实施；不能拿控制侧的路径检查代替远端检查。这种文件工具约束不隔离任意 shell 子进程，shell 的访问权限仍由实际 OS 身份和目标服务能力决定。

本地/SSH shell 的执行目录保存输出和退出码。输出返回上限不等于磁盘占用上限；不能将现有输出截断描述为完整资源配额。

实现：[llm_bash.rs](../../src/frame/agent_tool/src/llm_bash.rs)、[runtime/files.rs](../../src/frame/agent_tool/src/runtime/files.rs)、[runtime/ssh.rs](../../src/frame/agent_tool/src/runtime/ssh.rs)、[file_tools.rs](../../src/frame/agent_tool/src/file_tools.rs)。

#### 跨 runtime 复制的流式原语

`runtime/files.rs` 的 `RuntimeFiles` 是控制侧按 runtime 操作文件的流式原语，供宿主编排 runtime 之间的复制（编排、角色解析、持久记录与恢复在 libopendan，见 [Session Runtime TODO](../../notepads/opendan-primary-runtime-tools-todo.md) §4）。路径是该 runtime 自己的绝对路径字符串，Windows 节点按 Windows 规则。

| 方法 | 语义 |
| --- | --- |
| `limits()` | `max_chunk_bytes`：`read_range` 长度与 `write_chunk` 数据的上限。native 为 4 MiB；Node 为该 profile 的 `max_file_bytes`（默认 1 MiB） |
| `stat(path, hash)` | `path_type / size / 规范路径`；`hash` 为真时对文件做一次整文件 `sha256:` 摘要 |
| `read_range(path, offset, length)` | 读一段并返回读取时的文件大小；Node 逐段核对内容摘要 |
| `write_chunk(path, {mode, expected_size, expected_hash, data})` | `create_new` / `replace` 以该块为全部内容（原子替换）；`append` 原地追加，不读入已有内容，所以整文件可以超过 `max_file_bytes`。`expected_size` 要求当前大小等于该值（按序追加的保护，代价只有一次 stat）；`expected_hash` 要求当前内容摘要一致（需要读一遍已有内容），给出时结果带追加后的整文件摘要。缺失文件不满足任何 `expected_*`。缺失的父目录会被创建 |
| `rename(from, to, replace)` | 只移动普通文件（符号链接、目录被拒绝）；`replace=false` 时已有 `to` 原子地失败（hard link + unlink，文件系统不支持 hard link 时退为检查后 rename） |
| `remove(path)` | 只删除普通文件；已不存在返回 `false` |

错误使用 Node Executor 的错误码（`buckyos_api::ExecutorError`），调用方按枚举判断：已存在或 `expected_*` 不满足为 `Conflict`，`NotFound`，越出节点 roots 为 `Forbidden`，超过 chunk 上限或类型不符为 `InvalidArgument`，结果未知带 `effect_unknown`。实现：native 为 `LocalFileBackend`（不加 roots 限制，控制侧本机），`remote_node` 为 `RemoteNodeTarget`（每个原语是一个带 locator 的远端操作）。经 Executor 中转的数据会留在节点账本中（读内容、上传块），受 `max_transfer_bytes` 与保留期约束。记录元数据和命令输出受独立的 `max_store_bytes` 约束。

### 6.2 环境与 RuntimeInfo

一般的执行环境合并顺序是 `runtime.env → 宿主 RuntimeOpenCtx.env → 单次命令 env`，后者覆盖前者。宿主 PATH 前缀接在显式 PATH 或目标探测得到的 PATH 前。SSH 与 Node 都不接受非空 `path_prefix`（那是 Runner 所在机器的目录），命令只来自目标自身的 PATH。同一条 shell 命令的脚本、管道和子进程始终在选定的执行体上，Runtime 不按命令名、工具是否存在或执行结果换端。Session helper 在远端 runtime 上的安装、以及它们经 kRPC 访问控制面，由宿主负责（[Session Runtime TODO](../../notepads/opendan-primary-runtime-tools-todo.md) §6.1）。

`RemoteNodeTarget`（`runtime/node.rs`）把节点当作目标目录给非工具调用的控制侧使用：login+describe、`canonical_dir`（describe workdir）、`stat`/`mkdir`/`read`/`write_new`/`write`，以及 §6.1 的 `RuntimeFiles` 原语，每个操作一个 locator（`<ops_dir>/runtime_operations/`）；libopendan 的 Workspace 放置与 Session 默认目录创建走它。

Node 还过滤控制侧身份变量，包括 `BUCKYOS_ / OPENDAN_ / XLLM_` 前缀以及 `SESSION_TOKEN / APP_TOKEN`，不把控制侧凭据环境直接传给目标命令。

RuntimeInfo 提供的是执行环境事实。`platform` 把探测到的 `os` 归一为 `linux / macos / windows`（本机探测的 `darwin` 记为 `macos`）；`shell_kind` 是 shell 程序名（`bash / sh / zsh / pwsh / powershell` 等），命令示例按它的语法写。RuntimeInfo 不说明执行端有哪些命令，xllm 的运行环境段也没有环境基线一行。native/SSH 的 `info()` 刷新时间和时区，SSH 同时核验远端身份；其它稳定字段来自打开时的探测。**Node 当前的时间字段是例外**：打开时读取 describe 信息，时区使用 UTC，后续 `info()` 用控制侧 UTC 时间刷新 `current_time`，尚非持续探测远端时钟。`tools` 是有界能力摘要，不是完整权限白名单。

xllm 用 RuntimeInfo 构造 `{{runtime.*}}`。hosted prepare 会移除初始环境中的 `current_time / timezone`；Session 将新鲜时间等动态信息放在输入批次，不应写成永不更新的稳定 system 内容。

### 6.3 模板执行的明确边界

`agent_tool::prompt_engine` 定义 `PromptExec`，`agent_tool::runtime` 提供 `SandboxPromptExec` 适配器，由同一 Sandbox 执行模板 `__EXEC__`。`RuntimeValueLoader` 可为 `__ENV($runtime.*)__` 提供同一份 RuntimeInfo。

这两者是**宿主可显式注入的能力**。当前生产 xllm/Session 装配没有自动给 PromptRenderEngine 接通这些适配器；模板引擎默认 `allow_exec=false`，启用却未提供 executor 时失败。现有 Runtime 测试覆盖了显式注入的路径，不能据此描述成默认 Session 模板已经开启命令执行。

Node 后端要求持久 Run 与真实 tool call ID，当前 PromptExec 请求没有该调用身份，因此 `remote_node` 不支持模板 `__EXEC__`。`__INCLUDE__` 始终读取控制侧素材，不随 runtime.workdir 迁移。

实现：[prompt_engine.rs](../../src/frame/agent_tool/src/prompt_engine.rs)、[SandboxPromptExec / RuntimeValueLoader](../../src/frame/agent_tool/src/runtime/mod.rs)、[Session assembler](../../src/frame/lib_opendan/src/runner/assembler.rs)。

### 6.4 libopendan Session 的 session-runtime 与 workspace

agent-runtime 是本层的概念；“session-runtime / workspace”是 libopendan 在它之上的角色（[primary-runtime TODO](../../notepads/opendan-primary-runtime-tools-todo.md) S1–S6）。本层的 runtime 不认识 Session、Workspace 与 cmd_skills。

- **选择**：Session 创建时在 `api::freeze_runtime` 一处解析 session-runtime：显式 `--runtime` > 子 Session 继承父 Session 冻结的 runtime > Agent 登记中 `default` 的 runtime（owner 的 `default_runtime_id`）。Workspace 不参与：它自带 runtime 与目录，与 session-runtime 相同或不同都合法。结果写入 `session_config.runtime.frozen = {runtime_id, kind, exec, revision, selected_by: explicit | inherited | default, computer, platform}`；`runtime_for_session` 只按冻结的 `exec` 构造 `remote_node`。登记不可用或模板声明的 kind 与之矛盾在创建时拒绝，不静默回退 container；同一 Session 不换 runtime。
- **工作目录**：默认 cwd 固定为 Session 工作目录——container 是 Session 目录，节点是首次驱动时在 roots[0] 下创建的 `.opendan/<agent>/sessions/<sid>`。选了 Workspace 不改变默认位置；Workspace 的 `runtime_id / directory / same_runtime` 写进 runtime 状态（提示词），本机 runtime 另有 `OPENDAN_WORKSPACE_ID / _RUNTIME / _DIR` 环境变量。`binding.json` 为 `opendan.binding/5`：`workdir` 是 Session 工作目录，`workspace` 另记。
- **命令**：本层和 libopendan 都不声明、不预先探测执行端有哪些命令，冻结手册时只看平台；命令在不在，用的时候才知道（2026-12-10 起去掉环境基线，见 [OpenDAN Agent-Session-Runtime](<../opendan/OpenDAN Agent-Session-Runtime.md>) §1）。libopendan 不再设 `RuntimeConfig.baseline`。核心层命令清单是 libopendan `baseline.rs` 的 `STANDARD_TOOLS`。
- **Session 进程**：节点 Executor 不传 `OPENDAN_* / BUCKYOS_* / XLLM_*` 环境；libopendan 在每次绑定时经本层 `RuntimeFiles` 把 `.opendan/session.json` 与 Session 范围 token 写进节点上的 Session 工作目录，helper 据此经 kRPC 找 AgentService。Executor 为每个 exec 设 `EXECUTOR_CALL_ID / EXECUTOR_RUN_ID`（操作自身的身份），`agent-session` 等 helper 以此对应自己的调用（本机 runtime 上是 `shell` 注入的 `XLLM_CALL_ID`）。
- **探测命令**：诊断用的 `runtime check <id> --commands …`（只返回结果，不写记录）经 `Sandbox::exec` 执行，节点要求真实调用身份与持久 run 目录：libopendan 的 `run_probe` 给每次探测一个 `probe-<uuid>` 调用 ID 并绑定 `runtime_ops` 目录。
- **跨 runtime 复制**：由 libopendan 在控制侧组合两端 `RuntimeFiles`（§6.1）完成，见 [primary-runtime TODO §4](../../notepads/opendan-primary-runtime-tools-todo.md)。

## 7. 长命令、task 与取消

shell 通过 `BashRunner::start` 获得 `CommandHandle`，统一提供 `wait / progress / kill / detach`。这使等待一次调用结束、把命令转交 task，以及显式取消能够共用同一个执行对象。

llm_context 不认识 task，循环里也不等待：任何等待都是 task。一次调用在调用内最多等 `RuntimeConfig.task_wait_ms`（默认 25 秒，上限 30 分钟），还没结束就作为普通结果返回“仍在运行”和 task id，task 继续执行。shell 的两种行为都由这个预算和 `tools.shell` 的超时推出，不是一个可选的模式：

| 条件 | 当前行为 |
| --- | --- |
| 有 task manager，且预算小于 `timeout_ms` | 先等 `wait_ms`（调用参数，缺省为预算，上限 30 分钟；Session 宿主不暴露该参数，只用预算）；超出后将命令登记为进程内 task（`local:shell:<call_id>`），返回 task ID 和已有输出，命令继续执行 |
| 没有 task manager，或预算不小于 `timeout_ms` | 等到完成或 timeout；默认 timeout 30 分钟、默认上限 60 分钟，超时请求终止命令 |

`max_timeout_ms` 可配置，0 表示不设该上限；Node 仍受目标服务的最大执行时间约束。转出的 shell 命令一律留在进程共享的 `InProcessTaskManager`（不交给 Zone TaskMgr；只有本身是 krpc、服务端返回任务 id 的工具产生 `t-` task，宿主用 `ZoneTaskResolver` 只读解析）。task 可以长于创建它的 Run；宿主退出前 `release_running` 把命令交给 OS，重启后 `local:shell:<call_id>` 由执行目录回答（有 `exit` 为结束，否则 unknown）。

标准工具（`read` / `read_file` / `write_file` / `edit_file` / `shell`）带可选 `intent` 参数（`agent_tool::intent::IntentPolicy::Optional`）：派发器取出并记录，不传给工具；宿主可对全部工具改为必填（`Required`）。

其它工具也按同一规则：工具返回 `pending` + `task_id` 时，派发器 `XllmToolManager` 经 resolver 在这次调用里等到 task 结束、工具给的 `check_after` 或预算到期，然后把 task 当时的状态作为结果交给模型；打断只停止等待，task 继续。`CompositeTaskResolver` 组合进程内任务、运行时恢复读取，以及可选 BuckyOS task 服务。

“仍在运行”之后由谁跟进是宿主的事（`task_model::TaskFollowup`），提示文本随之不同：

- xllm：模型自己用 `wait_task / get_task_state / cancel_task` 跟进，或由宿主提供对应 task CLI（`bash_core` + `XllmDeps.task_cli`）。
- libopendan Session（`HostProtocolFlavor::Session`）：Session 在循环外跟进本 run 的 task，task 结束后以 `<<task_result>>` 输入带回同一个 run，提示里说明不必等待。

取消必须区分触发来源：

- Run 被打断时，native、SSH、Node 尝试通过当前 handle 取消；不可取消的 handle 只停止等待并分离，结果需明确表达命令仍在运行。
- SSH 的 kill 针对记录的 bash PID，不保证清理已经脱离的后台子进程。
- Node 的取消结果取决于目标确认；断线或未确认结束不能包装为“已停止”。

恢复旧 Run 不属于上述实时取消路径，不能从磁盘读到一个 PID 就继续 kill。

实现：[llm_bash.rs](../../src/frame/agent_tool/src/llm_bash.rs)、[task_model.rs](../../src/frame/agent_tool/src/task_model.rs)、[tasks.rs](../../src/frame/agent_tool/src/tasks.rs)。

## 8. 持久化与恢复

### 8.1 两类恢复核验

恢复首先验证**执行环境是否仍是原来的环境**：使用保存配置重新打开 Runtime，比较 descriptor、工作目录、宿主环境以及必要 helper/工具。身份不匹配、格式不支持、宿主工具缺失等必须拒绝接管。显式 id 相同不能绕过 SSH 目标变更或 Node store 改变的检查。

随后处理**可能已经派发、却没有持久结果的调用**。waist 在每次工具调用前经 `CheckpointHook::before_tool_call` 提交快照，同一批调用（或同一 Step 的 action）逐个派发，所以快照能确定哪一个调用可能在执行：`exec_tracking::in_flight_call(snapshot)` 给出第一个没有结果的调用。恢复时（xllm 与 libopendan 相同）用 `AgentRuntime::describe_interrupted(run, call)` 生成说明，经 `XllmToolManager::set_recovering(call_id, reason)` 交给派发器；waist 从快照续跑时以同一个 call_id 再次派发它，派发器按 call_id 先找再做：

1. `shell`：查 task `local:shell:<call_id>`，命令已结束（执行目录有退出码）就用它的结果作为这次调用的结果。
2. 工具声明 `AgentTool::idempotent()`（`read` / `read_file` / `glob` / `grep` / `wait_task` / `get_task_state` 等）时重新执行。
3. 其它情况返回 `Observation::Unresolved { effect_unknown: true, reason }`，`reason` 就是上面的说明。

恢复不核验或停止旧进程，也不等待证明旧进程已经消失；非幂等工具不会被再次执行。

| 执行体 | 中断说明的依据 |
| --- | --- |
| native | 读取本地执行目录；有退出码就给出结果事实，否则说明可能部分执行、仍可能存活或留下后台进程 |
| SSH | 只读远端执行目录；不可达或无结果时说明未知，不能推断失败或未执行 |
| Node | 读取持久 locator 并查询原操作、结果和输出；无 locator 时按发送前退出说明，store 变化或不可达时分别表达账本变化或结果未知 |

说明只描述执行事实，是否重做由 LLM 判断。

### 8.2 Node 的操作身份

Node 客户端在提交前把操作身份、目标约束与请求摘要写入当前 Run 的 `runtime_operations`。恢复根据这份 locator 查询原操作，不通过猜测 call ID 在任意节点重新提交；缺少持久 Run 目录或真实调用 ID 时拒绝执行。

当前 `NodeRecovery` 的 `read_locator` 将文件缺失、读取失败和解析失败都视为无 locator，并给出“发送前退出、未在节点运行”的说明。这依赖 locator 完整保留的前提，不是对损坏或丢失记录的强校验保证；`executor_call` 路线另使用严格读取检查，不能混为同一恢复契约。

正常派发期间，Node Command Stream 断线后的有限重试使用相同操作 ID，由节点持久去重；这与恢复时“按 call_id 先找、不重做非幂等调用”是不同阶段。`executor_call` 用同一套重试：同一个 `op_id` 在约 60 秒内重发，仍不确定才返回投递结果未知，由 Agent 查询；它的 locator 写在 Agent Session 目录，跨 Run 可查。两条路线均不承诺外部副作用 exactly-once。

task 恢复同样优先读当时状态或执行事实。没有可达 resolver 的外部 task 不能假装恢复成功，进程内 task 丢失也不能自动创建一个同名任务重跑。

失去活动 handle 的 local task 不能通过 `cancel_task` 取消。Node 的恢复 reader 可查询真实运行状态，但恢复出的 Running 标记为 `cancellable=false`。SSH 的中断说明可读远端目录，目前并未注册同等的 local-task 恢复 reader；不能据此承诺 SSH 的 `local:shell:*` task 在进程重启后仍可完整查询和取消。

### 8.3 宿主 Run 的接管条件

Runtime 可重建只是接管的一个条件。xllm 还检查 Run 格式版本、快照、`host_commit_pending`、`handover`、宿主工具与环境。停在 Session 交接点或依赖 `call_behavior` 等宿主能力的 Run，需由原 Session Runner 推进，不能仅凭 runtime.kind 相同交给独立 xllm。

Session 的 `env_check` 包含非凭据环境、凭据变量名、PATH 和 bin manifest；接管时检查 helper 内容哈希与可执行位，凭据值重新从环境读取。接管并完成 LLMContext Run 也不替代 Session 对 state/worklog 的提交。

实现：[exec_tracking.rs](../../src/frame/agent_tool/src/exec_tracking.rs)、[xllm resume](../../src/frame/agent_tool/src/xllm.rs)、[NodeRecovery](../../src/frame/agent_tool/src/runtime/node.rs)。Run 格式以代码中的版本常量与读写校验为准。

## 9. 与 AgentSession 的关系

Session 的 `prompt.llm_context.runtime` 是构造配置，`session_config.runtime.requirement` 是绑定要求，`binding.json` 保存实际执行体和工作目录。这三者职责不同，不能用一个 runtime ID 代替全部约束。

requirement 包含 `runtime_id / tools / app_tools`，分别约束执行体身份、PATH 命令和宿主进程工具；binding 保存 `runtime_id / kind / target / workdir / workspace`。这些要求在推理前核验。

libopendan 负责把 Agent/Session helper、命令和环境装入本机运行视图；`SessionToolManager` 在共享工具管理器外维护租约、提交门槛和 touching 纪律，并登记本 run 结果引用的 task 与子 context 调用。AgentRuntime 不接管 Session 状态机，也不负责结束 Turn。

当前完整 Session 运行支持 native，以及创建时冻结到节点 runtime 的 `remote_node`（§6.4）。节点 Session 不再把控制侧的 Session bin、cmd_skill 命令目录放进 PATH，`agent-session` 等 helper 只有在节点上已安装时才可用；helper 的安装与经 kRPC 访问控制面属于 TODO §6.1 / T3。未冻结到节点 runtime 的 Session 由 behavior 声明 `remote_node` 会被拒绝；SSH 在绑定阶段被拒绝（远端 Session helper 未部署），需要 SSH 远端单次操作时，可以使用独立 xllm 或已装配的 executor 工具组。

`create_sub_session` 会复制父 Session 的 `prompt.llm_context` 与 runtime 配置，但子 Session 拥有自己的 binding；显式 runtime 选择重新确定 `requirement.runtime_id`。这种配置继承不等于共用父 Session 的绑定身份。远端 Session 的 helper 分发、workspace/control 目录拆分和凭据约束仍需一并完成。

Agent State 的 runtime 登记名与构造 kind 也应区分：内建 `container` 登记使用 `native` executor（Agent Service 原生运行在宿主上时没有容器，`container` 登记不可用，不把宿主当 native 执行体），`host` 登记当前没有 executor；它们不表示 `RuntimeConfig.kind=container` 或 `kind=host` 已可构造。

实现：[libopendan runtime](../../src/frame/lib_opendan/src/runtime/mod.rs)、[子 Session 创建](../../src/frame/lib_opendan/src/api.rs)、[runtime 登记协议](../../src/frame/lib_opendan/src/protocol/runtime.rs)、[bin_overlay](../../src/frame/lib_opendan/src/runtime/bin_overlay.rs)、[libopendan README](../../src/frame/lib_opendan/README.md)。

## 10. 错误与能力边界

| 分类 | 典型情况 | 调用方处理 |
| --- | --- | --- |
| `Config` | 未知字段/kind、连接块冲突、缺少必要参数、非法路径/环境项 | 修正配置后创建或重新打开 |
| `Capability` | 规划中的 kind、缺 connector、目标能力不足、远端 helper/PromptExec 不支持 | 补齐所需能力或显式选择支持的执行体；不静默降级 |
| `RuntimeMismatch` | 注入对象不符、实际目标/descriptor 与保存值不符 | 停止接管并核查绑定，不在旧 Run 内悄悄换目标 |
| `Observation::Error` | 工具业务失败、参数错误、命令失败等 | 将结果交给 LLM 决定下一步 |
| `ToolDispatchError` | 派发基础设施失败 | LLMContext 停止当前批次余下派发、保留已得结果，按错误处理；副作用未知时不可自动重试 |

Node 服务还会按实际登录主体、profile、节点授权和 OS 权限限制执行。这些是目标服务的能力，不是通用 `RuntimeConfig.policy` 已经存在。native、SSH、Node 的隔离与取消保证不同，统一 trait 不抹平这些差异。

后续工作包括通用 runtime policy/grant/approval、更多执行体、远端 Session helper，以及具有持久调用身份的 Node 模板执行。本文不为这些规划提前冻结配置字段或承诺支持。

## 11. 验证入口与维护

现有测试可用于核对以下契约；测试文件存在不等于本次整理已执行这些测试：

| 测试入口 | 主要覆盖 |
| --- | --- |
| [runtime/tests.rs](../../src/frame/agent_tool/src/runtime/tests.rs) | 配置合并/路径/拒绝项、native shell/文件/显式模板注入、native `RuntimeFiles`、RuntimeInfo 的 platform/shell_kind（旧配置里的 baseline 照旧读得了、不再写出、不进模板值）、SSH 真实传输用例 |
| [remote_node_runtime.rs](../../src/kernel/node_executor/tests/remote_node_runtime.rs) | Node shell/文件在目标身份执行、持久 locator、按查询恢复、store/身份约束；native 与 Node 之间按 `RuntimeFiles` 双向分块复制 |
| [runtime/node.rs 内测试](../../src/frame/agent_tool/src/runtime/node.rs) | Node 与在线 Executor 目标的未知结果重试差异 |
| [runtime_ssh/run.sh](../../test/runtime_ssh/run.sh) | 启动真实 SSH 测试环境并执行被 ignore 的 SSH 用例 |

按改动范围选择验证。以下 Cargo 命令在 `buckyos/src/` 下执行：

```bash
cargo test -p agent_tool --lib runtime::
cargo test -p node_executor --test remote_node_runtime
```

Node 集成测试有平台与 root 条件；SSH 用例需专用 runner。运行时应核对实际执行/跳过情况。真实 SSH 入口在仓库根目录执行 `bash test/runtime_ssh/run.sh`。

纯文档维护核对源码、相对链接、命令入口和差异即可；涉及接口、配置、恢复或 CLI 实现变化时，还应同步 SDK、协议 schema/fixtures 及对应 cmd_skills，运行相应测试。

## 12. 相关文档

- [LLM Context 设计](<LLM Context 设计.md>)：推理层抽象、ToolManager、Outcome 与快照。
- [xllm Rust SDK 参考](xllm_rust_sdk.md)：SDK、CLI、Run 与宿主装配入口。
- [本地任务、Run 目录与命令行协议](local_llm_context_protocol.md)：控制侧持久化与配置协议。
- [AgentTool 开发指南](<agent_tool/OpenDAN AgentTool 开发指南.md>)：工具注册、派发与结果协议。
- [Node Executor 设计](../arch/node_exector.md)：远端服务、Command Stream 与节点授权。
- [AgentRuntime 下移 TODO](../../notepads/done/llm-context-agent-runtime-todo.md)、[长命令 TODO](../../notepads/done/llm-context-long-tool-todo.md)、[llm_context 简化与冻结 TODO](../../notepads/done/llm-context-freeze-todo.md)：决策来源；其中的 registrar、恢复时检查/停止进程、挂起回填、remote_node 尚未实现等描述不作为当前契约。
