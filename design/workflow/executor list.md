# BuckyOS Workflow Executor List

> 配套文档：[wokflow engine.md](./wokflow%20engine.md)（v0.4.0-draft）
>
> 本文档站在 **Executor 开发者 / 系统集成方** 的视角，说明 Workflow DSL 中的
> `executor` 应该如何分类、由哪层 adapter 实现、第一期哪些能力应先落地。

Workflow 引擎本身只认 Expr Tree（`Apply` / `Match` / `Par` / `Map` / `Await`）。
本文说的 "Executor 分类" 不是引擎内部多态，也不是调度器的长期原语，而是：

- DSL 作者在 `executor` 字段里能写什么。
- Executor 开发者应该实现哪类 adapter。
- 编排器遇到这类 `executor` 时应如何调用。
- 哪些能力属于第一期主路径，哪些只是后续扩展。

## 0. 一期范围

第一期目标是先把常见 Agent-Human-Loop workflow 跑起来，晚一点引入 Thunk 调度闭环。

> 我们认识到，定义标准的FunctionObject 不是一个容易的事情

因此一期的执行模型是：

1. `autonomous` Step 编译为 `Apply`。
2. 编排器根据 `executor` 前缀选择内置 adapter。
3. adapter 直接调用标准服务、AppService/HTTP 端点、Agent/Skill/Tool 包装服务。
4. 返回值直接回填到 `node_outputs`，再激活下游节点。
5. `human_confirm` / `human_required` 编译为 `Await`，由编排器等待人类输入。

FunctionObject / ThunkObject 通道已在 2026-11-05 以系统内置媒体管线首次真实落地（§7）：`/tool/media.*@1` 在编译期绑定真实 FunctionObject，由 workflow 进程内的 `LocalThunkRunner` 执行 `FunctionType::Native`。Scheduler + Node Daemon Runner 的分布式执行仍是后续阶段。

术语上要区分两层：

- **定义层**：`FunctionObject` 描述一个 executor 能力，包括代码/包/脚本、参数约束、资源需求、结果类型等。
- **执行层**：`FunctionObject + params = ThunkObject`（计算身份，不含 run 元信息）。编排器投递的是 `ThunkExecution`（`execution_id` 等一次执行的事实）+ `ThunkObject`；P0 的接收方是 workflow 进程内的 `LocalThunkRunner`，后续才是 Scheduler / Node Daemon Runner。

## 1. 分类总表

| 类别 | DSL `executor` 形式 | Expr 类型 | 是否需要调度器 | 实际执行位置 | 幂等性默认 | 一期优先级 |
|------|--------------------|-----------|---------------|-------------|----------|------------|
| 标准服务 | `service::<name>.<method>` | `Apply` | 否 | Workflow 编排器进程 | 强幂等 | P0 |
| AppService / HTTP | `http::<endpoint-id>` / `appservice::<id>.<method>` | `Apply` | 否 | Workflow 编排器进程 | 默认非幂等 | P0 |
| Agent / Skill / Tool 语义链接 | `/agent/<name>` / `/skill/<name>` / `/tool/<name>` | `Apply` | 看最终目标 | 先展开为实际 executor 定义，再由对应 adapter 执行 | 由展开后的 executor 决定 | P0 |
| 人工输入 | `type: human_confirm` / `human_required` | `Await` | 否 | 编排器 + Msg Center | - | P0 |
| 内置算子 | `operator::<name>` | `Apply` | 否 | 编排器内置函数 | 通常幂等 | P1 |
| FunctionObject | `func::<objid>` / `/tool/<name>@<version>`（registry 绑定） | `Apply` | 是 | P0：workflow 进程内 `LocalThunkRunner`（Native）；后续：Scheduler + Node Daemon Runner | `step.idempotent && function.is_pure` 才缓存 | 已落地（本地 Native 子集） |
| OPTask | `optask::<pkg>@<device>` | `Apply` | 是 | 指定 Node Daemon | 窄幂等 | 后续 / break-glass |

### 实际定义与语义链接

`executor` 字段里有两种不同语义：

- **实际 executor 定义**：用 `namespace::name` 表达，例如 `service::aicc.helper.llm_chat`、`http::file-classifier.classify`。这类名字已经能直接定位到一个 adapter 和调用协议。
- **语义链接**：用路径表达，例如 `/agent/mia`、`/skill/fs-scanner`、`/tool/image-normalizer`。它们不是最终 executor 定义，而是一个可解析的语义入口。

语义链接必须先通过 executor registry 展开为实际 executor 定义，例如：

```text
/skill/fs-scanner
  -> service::fs_index.scan
  -> http::fs-scanner.scan
  -> func::<function_object_id>
```

这让系统可以在不改大流程结构的情况下，调整某几个步骤的实现。Workflow 仍然说“这里需要扫描文件”，而 registry 可以把它切到标准服务、AppService endpoint、临时工具包或后续的 FunctionObject。

### 分类原则

- `service::`、`http::`、`appservice::` 是第一期最重要的实际 executor 定义。它们不需要 Thunk，也足以覆盖系统服务调用、用户通知、AI 能力、AppService 接入、轻量外部 API 调用。
- `/agent/`、`/skill/`、`/tool/` 在一期是语义链接，不直接等价于 FunctionObject。它们应先通过 registry 展开到一个实际 executor 定义。
- `human_confirm` / `human_required` 不是真正的 executor，但它是 Workflow 执行语义的一等能力，所以保留在本文档中。
- `func::<objid>` 是后续 FunctionObject 定义层的底层入口。运行时会结合参数生成 ThunkObject 后再投递。第一期可以先不暴露给普通 DSL 作者。
- `optask::` 不应成为长期常规 executor。它只适合低频运维、修复、测试等 break-glass 场景。

## 2. 标准服务 Executor @ workflow

### 语义

BuckyOS 的标准服务指系统内置、有稳定 RPC schema、整个 Zone 内访问语义一致的服务。命名为 `服务名.方法名`。典型例子：

- `aicc.llm.chat`
- `msg_center.notify_user`
- `system_config.get` / `system_config.set`
- `task_manager.create_task`
- `kb.put` / `kb.search`

### 一期执行方式

- DSL：`executor: "service::aicc.helper.llm_chat"`
- Expr：`Apply`
- 编排器：识别 `service::` 前缀，直接通过 buckyos-api RPC client 调用对应服务。
- 输出：RPC response 作为该 Step 的输出回填。
- Cache：若 Step 声明 `idempotent: true`，编排器可用 `executor + input hash` 做结果缓存。
- `service::aicc.*`：输入是 buckyos-api 的 typed request。`vision.*`、`image.*` 等要 `exact_model`，只有 `helper.*` 接受 `logical_model`，需要逻辑模型时可以先走一步 `route.resolve`。provider 异步的方法返回 `running` 时，adapter 等 AICC 任务结束（最长 30 分钟），步骤输出是任务的最终结果，失败或超时都是步骤失败。调用不在 tick 里做：tick 只把它记进 Run 的 `pending_calls`、步骤标为 running，driver 放开 Run 的锁之后才调 adapter，结果像 Thunk 回执一样拿锁回填（失败照常走重试 / Human fallback）。所以调用期间对这个 Run 的读和 `cancel_run` 不等它；取消后调用自己跑完，结果作废。
- for_each 的 body 是这类直执行 executor 时，分片也在编排器里直接调用（同样是记进 `pending_calls`、锁外调用；最多 `concurrency` 个同时在途，每回来一个补发下一个，结果按下标排列）。item 是对象时合并进 body 的输入（同名字段以 item 为准），不加 `_item` / `_index`；不是对象时照旧带这两个字段。body 是 `idempotent: true` 时每个分片先查 adapter 步骤缓存（键是 executor 加完整输入），命中不调用，`step.progress` 事件的 `source` 是 `cache`。一个分片失败，for_each 节点以 `executor_error` 失败（adapter 报的是结构化错误时用它的 code），`details.shard` 是下标，其余在途分片的结果作废。`media.understand` 的逐段转写就是这样调 `service::aicc.audio.asr` 的（[media understand entry.md](media%20understand%20entry.md) §6）。

标准服务原则上应具备幂等能力。若服务内部不是天然幂等，服务实现者应通过 `task_id`、request id 或业务唯一键保证重复请求得到一致结果。

### 当前代码位置

- 服务 RPC client：`src/kernel/buckyos-api/src/`
- AI 类服务：`src/frame/aicc/`
- Msg 类服务：`src/frame/msg_center/`
- 编排器 Apply 调度入口：`src/kernel/workflow/src/orchestrator.rs::schedule_apply`

### 实现状态

🟢 **直执行通道已就位**。`WorkflowOrchestrator::with_executor_registry` 接入
`ExecutorRegistry`，命中的 `service::` executor 由编排器在 Run 的锁外调用 adapter
（`pending_calls`，见上），跳过 Thunk 投递；缓存与重试 / Human fallback 路径与原有 Thunk 路径行为一致。
具体 service adapter（buckyos-api RPC 桥接、`aicc.llm.chat` 等）仍待按服务接入。

## 3. AppService / HTTP Executor @ workflow

### 语义

这一类用于把已有 HTTP endpoint 或 Zone 内 AppService 接入 workflow。它是第一期最实用的扩展机制：很多能力不需要先包装成 Thunk，也不需要调度到特定 Node，只要有稳定 endpoint 和 schema 就能被 workflow 调用。

推荐 DSL 形式：

```json
{
  "id": "classify_file",
  "type": "autonomous",
  "executor": "http::file-classifier.classify",
  "input": {
    "file": "${scan.output.file_obj_id}"
  },
  "idempotent": true
}
```

或 Zone 内 AppService：

```json
{
  "id": "extract_metadata",
  "type": "autonomous",
  "executor": "appservice::media-tools.extract_metadata",
  "input": {
    "file": "${scan.output.file_obj_id}"
  }
}
```

### 一期执行方式

- `http::<endpoint-id>` 由 endpoint registry 解析为 URL、method、auth、request schema、response schema。
- `appservice::<id>.<method>` 由 AppService registry 或 system_config 解析为 Zone 内访问地址。
- 编排器直接发起 HTTP/kRPC 调用。
- 默认非幂等；只有显式 `idempotent: true` 时才允许自动 cache 和安全重试。

### 与标准服务的区别

| 维度 | 标准服务 | AppService / HTTP |
|------|---------|-------------------|
| 注册方 | 系统内置 | App / workflow / 用户声明 |
| Schema 稳定性 | 平台承诺 | endpoint 自己承诺 |
| 幂等性默认 | 强幂等 | 默认非幂等 |
| 调用位置 | 编排器 | 编排器 |
| 一期是否需要 Thunk | 不需要 | 不需要 |

### 实现状态

🟡 **直执行通道已就位，endpoint registry 待补**。编排器侧 `ExecutorRegistry`
对 `http::` / `appservice::` 与 `service::` 共享同一条直执行路径（命中 adapter
则在 Run 的锁外调用、不走调度器）。仍欠：endpoint / AppService registry（URL、auth、
schema 解析）以及具体的 HTTP/kRPC adapter 实现。

## 4. Agent / Skill / Tool Semantic Links @ workflow

### 语义

`/agent/`、`/skill/`、`/tool/` 是面向 DSL 作者的人类友好语义路径。它们描述“这一步需要什么能力”，而不是直接描述“这一步由哪个 executor 实现”。

| DSL `executor` | 含义 | 一期解析目标 |
|---------------|------|--------------|
| `/agent/<name>` | 一个 Agent 角色或能力（如 Mia / Jarvis / 自定义 Agent） | 实际 executor 定义，如 `service::...` / `http::...` / `func::...` |
| `/skill/<name>` | 被注册的技能语义 | 实际 executor 定义，如 `service::...` / `http::...` / 包入口 |
| `/tool/<name>` | 被注册的工具语义 | 实际 executor 定义，如 `service::...` / `http::...` / 包入口 |

第一期不要要求它们必须解析为 FunctionObject。对 executor 开发者来说，关键是实现 registry 展开：

1. 根据语义路径查到实际 executor 定义。
2. 校验 input/output schema。
3. 把调用交给实际 executor 对应的 adapter。
4. 把结果按 workflow 输出协议返回。

### 一期执行方式

`/agent/`、`/skill/`、`/tool/` 可以优先展开到三种后端之一：

- 标准服务：例如 `/agent/mia` 展开到 OpenDAN service 任务入口。
- AppService/HTTP：例如某个 skill 由 AppService 暴露 endpoint。
- 本地包入口：仅限开发/单机场景，由编排器 adapter 直接启动受控进程。

只要展开后的实际 executor 对外返回确定的 Step result，workflow 引擎不关心内部实现。这样大流程可以稳定引用 `/skill/fs-scanner`，而系统可以把它从 `http::...` 切换到 `service::...` 或后续 `func::...`。

### 实现状态

🟡 **`/tool/` 已接 FunctionRegistry，`/agent/` / `/skill/` 仍缺 registry**。`compile_workflow_with(definition, registry)`（`src/kernel/workflow/src/compiler.rs`）把 `/tool/<name>@<version>` 解析为已注册 FunctionObject 的 `func::<obj_id>` 并写入 `fun_id`；未注册即 `unresolved_function` 编译错误，不再对 executor 字符串做 hash。`/agent/`、`/skill/` 仍保持 `SemanticPath`，运行时报 `unresolved_semantic_executor`。

## 5. 人工输入 Executor @ workflow

### 语义

DSL 中表达为 `type: human_confirm` 或 `type: human_required` 的 Step。它不是真正的 executor，而是 `Await` 节点，由编排器原生处理。

| Step Type | 决策权 | 引擎行为 |
|-----------|-------|---------|
| `human_confirm` | 人类守门 | 展示 `subject_ref` 指向的对象，等待 approve / reject / modify |
| `human_required` | 人类执行 | 展示 prompt，等待人类按 `output_schema` 提交输出 |

### 与 Msg Center 的关系

人工输入可以理解为 `msg_center.notify_user` 的高级包装：

- 编排器生成等待事件。
- Msg Center adapter 把 prompt、schema、subject 推给用户。
- 用户响应后，编排器校验输出并继续执行。

### 当前代码位置

| 组件 | 文件 |
|------|------|
| Expr `Await` 节点处理 | `src/kernel/workflow/src/orchestrator.rs::enter_human_wait / handle_human_action` |
| 人类操作枚举 | `src/kernel/workflow/src/runtime.rs::HumanActionKind` |
| 静态校验 | `src/kernel/workflow/src/analysis.rs` |
| 通知通道 | `src/frame/msg_center/` |

### 实现状态

🟢 **核心闭环已实现**。`enter_human_wait` 和 `handle_human_action` 已覆盖 approve / modify / reject / retry / skip / abort / rollback。

🟡 **缺适配**。`step.waiting_human` 事件目前只进入内存事件流；还需要桥接 Msg Center，把 subject + prompt 推给用户。

## 6. 内置算子 Executor @ workflow

### 语义

内置算子是编排器进程内的小函数，用来做轻量、确定、无外部副作用的转换。例如：

- JSON 字段提取 / 合并
- schema normalize
- 小型路由判定
- 固定格式转换

推荐 DSL：

```json
{
  "id": "pick_files",
  "type": "autonomous",
  "executor": "operator::json.pick",
  "input": {
    "source": "${scan.output}",
    "path": "files"
  },
  "idempotent": true
}
```

内置算子的核心价值不是提供一门表达式语言，而是避免把轻量数据整理塞进
Reference 语法或外部 service。主 DSL 中 Reference 保持“只读不算”，当流程需要
字段提取、列表排序、TopK、计数、ID 生成这类确定性转换时，用一个显式
`operator::` Step 表达。这样执行图仍然可静态分析，每次转换也有独立的输入、
输出、事件和审计记录。

典型例子：

```json
{
  "id": "select",
  "type": "autonomous",
  "executor": "operator::rank.topk",
  "input": {
    "items": "${vlm_score.output}",
    "score_field": "composite_score",
    "k": 20,
    "diversity": {
      "by": "taken_at",
      "min_gap_minutes": 30
    }
  },
  "output_schema": {
    "type": "array",
    "items": { "type": "object" }
  },
  "idempotent": true
}
```

```json
{
  "id": "album_id",
  "type": "autonomous",
  "executor": "operator::gen.ulid",
  "input": {},
  "output_schema": {
    "type": "object",
    "properties": {
      "value": { "type": "string" }
    },
    "required": ["value"]
  },
  "idempotent": false
}
```

`gen.ulid` / `time.now` 这类算子虽然没有外部副作用，但每次执行会产生新值，默认
应视为非幂等；如果业务需要可重放的确定性 ID，应使用 `operator::hash.stable_id`
这类由输入决定输出的算子。

### 命名与调用约定

- 命名采用 `operator::<domain>.<name>`，如 `operator::list.sort`、
  `operator::json.pick`、`operator::rank.topk`。
- operator 的输入必须是 JSON object，输出必须是 JSON value，并由 `output_schema`
  约束。
- operator 不直接读取 workflow 上下文，只通过 `input` 接收参数。需要 run_id、
  node_id、actor 等上下文时，应由编排器显式注入受控字段，不能让 operator 访问
  全局状态。
- operator 失败应返回结构化错误，由编排器按普通 Apply 的 retry / human fallback
  处理。
- operator table 是平台内置能力，版本应随 workflow 引擎发布；未来如允许用户自定义
  operator，应先包装为 `/tool/`、`appservice::` 或 `func::`，不要直接污染内置命名空间。

### 建议的最小标准库

| 分类 | 算子 | 说明 |
|------|------|------|
| JSON / Object | `json.pick` | 从 object 中按 path 取字段，返回 `{ "value": ... }` |
| JSON / Object | `json.merge` | 合并多个 object；冲突策略需显式声明 |
| JSON / Object | `json.set` | 在 object 的指定 path 写入 value，返回新 object |
| List | `list.sort` | 按字段或多字段排序，支持 asc / desc |
| List | `list.slice` | 截取列表区间 |
| List | `list.pluck` | 提取列表中每个元素的指定字段 |
| List | `list.len` | 返回列表长度，形如 `{ "value": 123 }` |
| Rank | `rank.topk` | 按 score 字段取 TopK，可选 diversity 约束 |
| Scalar | `scalar.coalesce` | 返回第一个非 null 值 |
| Scalar | `scalar.compare` | 比较两个标量，返回 enum 结果，供 branch 使用 |
| Generate | `gen.ulid` | 生成 ULID，非幂等 |
| Generate | `hash.stable_id` | 基于输入 JSON 生成稳定 ID，幂等 |
| Time | `time.now` | 返回当前时间，非幂等 |
| Schema | `schema.validate` | 校验 value 是否符合给定 schema |
| Schema | `schema.normalize` | 做确定性字段补齐 / 默认值归一化 |

第一期不必一次实现完整标准库，但 `json.pick`、`list.sort`、`list.pluck`、
`list.len`、`rank.topk`、`gen.ulid` 足以覆盖大量 Agent 生成 workflow 中常见的
胶水逻辑。

### 一期执行方式

- 编排器识别 `operator::` 前缀。
- 从内置 operator table 查找函数。
- 同步或异步执行，直接回填结果。
- operator 与 `service::` / `http::` / `appservice::` 共用编排器侧
  `ExecutorRegistry` 直执行路径；正式实现中可以单独提供 `OperatorAdapter`。
- 幂等 operator 可以使用普通 Apply cache；非幂等 operator 必须显式
  `idempotent: false`，避免恢复或重试时静默生成不同结果。

### 边界

内置算子不应该承载重计算、长期运行、外部网络请求或有副作用的操作。这类需求应使用 `service::`、`appservice::`、`http::`，或通过 `/agent/`、`/skill/`、`/tool/` 语义链接展开。

更具体地说，operator 不应做：

- 调 LLM / VLM / Embedding 模型。
- 访问数据库、文件系统、网络或 system_config。
- 修改外部状态，例如创建相册、发消息、写 KB。
- 长时间 CPU / GPU 计算，或需要调度到特定 Node 的任务。
- 依赖隐藏全局状态做不透明决策。

这些约束的目的，是让 operator 始终保持“编排器内、短耗时、可审计、可重试”的
纯转换能力。只要需求越过这个边界，就应升级为 service、AppService、HTTP endpoint
或 FunctionObject。

### 实现状态

⚪ **未实现**。从架构上仍可放在 P1，但实际 Agent workflow 会频繁需要轻量数据转换。
建议先实现最小 operator table 和 `OperatorAdapter`，否则大量 `pluck` / `len` /
`sort` / `topk` 逻辑会被迫包装成低价值 service。

## 7. FunctionObject Executor @ workflow (Native) / scheduler

### 语义

FunctionObject 是 executor 的定义对象；ThunkObject 是一次具体计算。关系仍是：

```text
FunctionObject + params = ThunkObject
```

2026-11-05 起（[notepads/llm-media-pipeline-workflow-todo.md](../../notepads/llm-media-pipeline-workflow-todo.md) P5 / P9），对象 hash 只覆盖决定结果的字段，描述与调度信息拆到不进 hash 的注册记录：

| 对象 | 字段 | 身份 |
|------|------|------|
| `FunctionObject`（Named Object `func:<hex>`） | `func_type`（`exec_pkg` / `script` / `op_task` / `operator` / `native`）、`content`（Native 为 `<name>/impl-<n>`）、`is_pure`、`params_type`、`params_schema`、`result_type`、`result_schema` | JCS 规范化后 sha256（`FunctionObject::calc_obj_id`） |
| `FunctionRegistration`（不是 Named Object） | `name`、`version`、`fun_id`、`description`、`timeout`（秒）、`requirements`、`best_run_weight`、`affinity_type` | 只是查找入口与准入条件；修改不改变 `fun_id` 和已有缓存 |
| `ThunkObject`（`thunk:<hex>`） | `fun_id`、`params` | 相同函数 + 规范化参数跨 Run、跨重试同一 ID；不再含 `metadata` |
| `ThunkExecution`（run meta） | `execution_id = <run_id>/<node_id>/<attempt>`、`run_id`、`node_id`、`attempt`、`execution_epoch`、`source_obj_id`、`requested_by`、`deadline_at`、`registration` 快照、`fingerprint`、`cache_key` | 一次执行的事实，回执按 `execution_id` 关联 |

类型在 [src/kernel/buckyos-api/src/thunk_object.rs](../../src/kernel/buckyos-api/src/thunk_object.rs)。`params_schema` 是参数结构的权威（注册时拒绝 `description` / `title` / `examples` / `default`），`params_type` 只补充 `ObjId` / `CheckByRunner("file_content")` 这类对象引用语义。

DSL 入口：

```json
{
  "id": "render_pdf_pages",
  "type": "autonomous",
  "executor": "/tool/media.render_pdf_pages@1",
  "input": { "content_id": "${trigger.output.content_id}", "dpi": "${trigger.output.dpi}", "max_long_edge": 2048, "page_range": [], "max_pages": 50 },
  "idempotent": true,
  "guards": { "retry": { "max_attempts": 1, "fallback": "abort" } }
}
```

编译后 `executor` 变为 `func::<obj_id>`、`fun_id = "func:<hex>"`；`func::<obj_id>` 也可直接写，但必须已注册。

### 意图化函数

FunctionObject 必须表达业务意图（“把 PDF 页渲染成页图”），不能是命令行包装（“运行 pdftoppm 参数 …”）；命令及参数拼接只在 Native 实现内。12 个 `media.*` 函数见 [src/kernel/workflow/src/functions/media/mod.rs](../../src/kernel/workflow/src/functions/media/mod.rs)：capabilities、probe、fit_image、extract_pdf_text、render_pdf_pages、ocr_pages、extract_frames、extract_audio、to_pdf、build_catalog、page_to_pdf、page_snapshot。外部工具只出现在 `requirements`（`cmd/<tool>`）与诊断里。

### 执行方式（P0：workflow 进程内）

1. 编排器解析 Reference，构造 `ThunkObject`，计算 `thunk_obj_id` 并把规范化 JSON 写入 Named Store。
2. 取函数指纹（该函数依赖的工具版本），`cacheable = step.idempotent && function.is_pure`，`step_cache_key = hash(thunk_obj_id, fingerprint)`；命中且结果对象、产物都可用则 `step.completed{source: cache}`，不投递。
3. 构造 `ThunkExecution`，记录 pending（按 `execution_id`）、创建 `workflow/thunk` Task，调用 `ThunkDispatcher::schedule_thunk(execution, thunk)`。
4. `LocalThunkRunner`（[src/kernel/workflow/src/local_thunk_runner.rs](../../src/kernel/workflow/src/local_thunk_runner.rs)）只做有界入队即返回；执行任务取 lane 槽（Light / Image / Pdf / Video / Office / Browser），校验环境指纹、工具存在、参数 schema、内容可读，执行 Native，结果通过 `result_schema` 后写结果对象，发 `ThunkExecutionResult` 回执（含 `fingerprint`、`artifact_refs`、`cacheable`、结构化 `error`）。Native 实现调外部工具有两种方式：`run_tool` 继承服务的环境；`run_tool_isolated` 给渲染第三方内容的工具用（目前只有 Browser lane 的 `page-render`），清空环境、单独进程组、Linux 上从 root 降到 `nobody`、断网，见 [media tool baseline.md §3.1](media%20tool%20baseline.md)。
5. `RunDriver` 消费回执：重复、迟到、终态后的回执被拒绝；成功且 `cacheable` 的写缓存索引；失败按 Step 的 retry / fallback 处理，错误 `{code, message, details, retryable}` 落到 Run `node_errors`、Step / Thunk Task 与 RPC。

错误码：`tools_missing`、`timeout`、`cancelled`、`interrupted`、`permission_denied`、`resource_limit`、`environment_changed`、`invalid_params`、`invalid_result`、`input_unavailable`、`tool_failed`、`function_not_found`、`queue_full`、`internal`（`buckyos_api::error_codes`）。

### 当前代码位置

| 组件 | 文件 |
|------|------|
| FunctionObject / FunctionRegistration / ThunkObject / ThunkExecution / ThunkExecutionResult | `src/kernel/buckyos-api/src/thunk_object.rs` |
| FunctionRegistry（进程内，发布到 Named Store，解析 `/tool/` 与 `func::`） | `src/kernel/workflow/src/function_registry.rs` |
| Native 契约（NativeFunction / NativeContext / ToolEnvironment / ExecutionLimits） | `src/kernel/workflow/src/native.rs` |
| LocalThunkRunner | `src/kernel/workflow/src/local_thunk_runner.rs` |
| Apply → Thunk 构造、缓存门禁、回执处理 | `src/kernel/workflow/src/orchestrator.rs` |
| 缓存索引 / epoch / 执行账本（SQLite） | `src/kernel/workflow/src/cache_index.rs`、`persistence.rs` |
| 内置函数 | `src/kernel/workflow/src/functions/` |
| Scheduler thunk runner（读 `FunctionRegistration` 的 requirements / weight / affinity，`ThunkObject::calc_obj_id`） | `src/kernel/scheduler/src/thunk_runner.rs` |

### 实现状态

🟢 **本地 Native 子集已落地**：registry、编译期绑定、真实 ID、LocalThunkRunner、缓存、结构化错误、任务树接通。

未完成（后置）：

- Scheduler / Node Daemon Runner 执行 `ExecPkg` / `Script` / `OPTask`：节点指纹、数据访问、身份交接与取消，不能据本地子集宣称已解决（[node_exector.md §6](../arch/node_exector.md)）。
- Zone 级 registry、Agent / pikg 发布 FunctionObject。
- `/agent/`、`/skill/` 的 registry 展开。
- 跨主体 single-flight（同一 thunk 在多个 Run 同时执行允许重复计算）。

## 8. OPTask Executor @ node_daemon

### 语义

OPTask 是设备视角的低频运维任务，典型用途包括修配置文件、安装依赖、重启服务、临时修 bug。

它不应作为普通 workflow 的长期一等 executor。更推荐的方向是把可变状态版本化，把运维动作表达成普通 Function Instance：

```text
exec(hash("deploy.sh"), node_state("node3", 3701))
```

这样调度器看到的仍是函数求值，而不是一条命令式运维指令。

### 使用边界

`optask::` 只建议用于：

- break-glass 修复。
- 测试环境运维。
- 迁移期临时工具。
- 尚无法表达为 service/function 的底层操作。

### 当前代码位置

| 组件 | 文件 |
|------|------|
| FunctionType `OPTask` | `src/kernel/buckyos-api/src/thunk_object.rs` |
| runner hint | `src/kernel/scheduler/src/thunk_runner.rs::build_scheduling_hint` |
| Node 端执行计划 | `src/kernel/node_daemon/src/node_Executor.rs::build_execution_plan` |

### 实现状态

🟡 **基础执行分支存在，但完整语义未实现**。

缺口：

- `optask::` DSL 前缀解析。
- 目标 device 绑定。
- Device State Version 注入和拒绝重复执行。
- 脚本白名单 / FileObjectID 审计。

## 9. 一期实现优先级

| 优先级 | 类别 | 下一步动作 |
|-------|------|------------|
| P0 | `service::` | 编排器 `schedule_apply` 加 service adapter，直接 RPC 调用 |
| P0 | `http::` / `appservice::` | 定义 endpoint registry，编排器直接调用 |
| P0 | `/agent/` / `/skill/` / `/tool/` | 定义 executor registry，先展开到实际 executor 定义 |
| P0 | `human_confirm` / `human_required` | 桥接 Msg Center 推送与响应 |
| P1 | `operator::` | 增加编排器内置 operator table |
| 已落地 | `/tool/<name>@<version>` / `func::<objid>` | FunctionRegistry 编译期绑定；Native 由 workflow 进程内 LocalThunkRunner 执行；Scheduler / Node Daemon Runner 后续 |
| 后续 | `optask::` | 仅按 break-glass 能力推进，避免成为常规 workflow executor |

## 10. 选择建议

给 DSL 作者和 executor 开发者的粗略指引：

```text
要调用 BuckyOS 内置能力？
└── service::<name>.<method>

要接入已存在的 AppService 或 HTTP API？
└── appservice::<id>.<method> 或 http::<endpoint-id>

要调用 Agent / Skill / Tool？
└── /agent/<name> / /skill/<name> / /tool/<name>
    └── 一期通过 executor registry 展开到实际 executor 定义

要等待人类确认或输入？
└── type: human_confirm / human_required

只是做轻量数据转换？
└── operator::<name>

需要确定性、可缓存的转换 / 计算（如媒体转换）？
└── 注册 FunctionObject，DSL 写 /tool/<name>@<version>（或 func::<objid>）
    └── P0 在 workflow 进程内以 Native 执行；调度到其它节点后续

需要低频运维修复？
└── 后续 optask::<pkg>@<device>，并标记为 break-glass
```
