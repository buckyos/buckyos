# BuckyOS Workflow Service 技术需求文档

> 配套文档：
> - [wokflow engine.md](./wokflow%20engine.md)（v0.4.0-draft，引擎语义层需求）
> - [executor list.md](./executor%20list.md)（executor 分类与一期实现优先级）
>
> 本文从**实体服务**的视角描述 Workflow Service：它在 BuckyOS Zone 内是一个长期运行的标准服务，对外提供 workflow 定义管理、workflow-task（运行实例）管理与执行驱动；对内承接编排器主循环，并通过 adapter / dispatcher 与其它服务协同。

## 0. 服务定位与一句话职责

**Workflow Service = 编排器。**

它管两类东西：

1. **Workflow 定义**（Definition）：DSL 形式的工作流模板，编译产物（Expr Tree / 静态分析报告）也由它持有。
2. **Workflow Task**（运行中的实例，对应 [wokflow engine.md](./wokflow%20engine.md) 中的 Run）：Run 状态机、节点输出、事件流、人类介入记录、ThunkObject 投递关系。

它**不**实现：

- 具体的 executor 能力（`service::aicc.*`、`service::msg_center.*` 等都是各自的服务，由 adapter 桥接）。
- Thunk 在其它节点上的执行（Scheduler + Node Daemon Runner，后续）；P0 的 `FunctionType::Native` 由本服务进程内的 `LocalThunkRunner` 执行。
- 用户通知通道与 IM/邮件投递（由 Msg Center 完成）。
- 全局任务总账（由 Task Manager 完成；workflow service 把每个 Run 同步成 task_manager 的一条 task）。

简言之，workflow service 只对外承诺：**“给我一个合法的 Workflow 定义和外部输入，我返回一个可观测、可干预、可恢复的 Run。”**

从操作系统视角看，一个 Workflow Run 的核心就是这样一个循环：

> **检查依赖 task 的状态 → 创建并执行下一个 task → 直到全部终止。**

这意味着 workflow service **不需要为长任务管理另造一套 UI**：进度查看、状态钻取、暂停/恢复、错误展示、待办列表、用户审批、通知 —— 都由已有的 TaskMgr UI + 通知中枢承担。workflow service 在运行时实际只做四件 task_manager 做不了的事：把 DSL 编译成任务 DAG、解析 Reference 把上游输出穿到下游、解释人工动作、把对应 Apply 调度到 executor adapter 或 scheduler。除此之外的"用户怎么看到、怎么操作"完全融入 OS 的统一任务面。

从产品视角看也是同一结论。在一个企业级部署里，预期受众分布大致是：

- **10% 管理员 / 流程设计者**：他们才会打开 workflow 的 DSL / DAG 视图——这个视图认知门槛高，对普通人冲击力很强，本就不该作为日常入口暴露出去。
- **90% 普通用户**：他们应该**自始至终只看到 TaskMgr UI**——已经熟悉的待办列表、审批按钮、进度条；既不知道也不需要知道背后是不是有一个 workflow 在跑。

让 workflow runtime 完全不出现在普通用户面前，正是这条架构选择在产品层面的目的：复杂度留在系统内，呈现给绝大多数用户的仍然是统一、低门槛的任务体验。

## 0.1 设计原则：能用 task_manager 就用 task_manager

Workflow service 自身**不再造一套并行的状态总账**。Run / Step / Thunk / Map shard 这类“可被外部观测、可能跨进程协作”的执行单元，都建模为 task_manager 的任务，按父子关系挂在同一棵任务树下：

```
task_manager task tree
└── Run task            (root, type=workflow/run)
    ├── Step task       (child, type=workflow/step)
    │   ├── Thunk task  (grandchild, type=workflow/thunk，func::* / optask::* 才有)
    │   └── ...
    ├── Map shard task  (child, type=workflow/map_shard)
    └── ...
```

由此带来的几条具体约束：

1. **状态查询走 task_manager**。任何“某个 Step / Thunk 现在跑成什么样了”的问题，外部一律通过 `task_manager.get_task` / 子任务列举得到答案；workflow service 不再额外暴露平行的状态查询。
2. **执行结果由 task_manager 反映，不需要专用回执 RPC**。例如 Scheduler 执行一个 Thunk，只要它把对应 task 的 status / payload / progress 更新到 task_manager，workflow service 通过订阅或轮询 task_manager 即可推进主循环。**不**为此单独定义 `workflow.notify_thunk_result` 之类的回灌接口。
3. **生命周期控制尽量复用 task_manager 的能力**。pause / resume / cancel / 进度上报 / 错误信息 / 树状导航这些通用能力直接借 task_manager；workflow 只在 task_manager 不能表达的语义上加自己的字段（例如 `node_id`、`attempt`、`shard_index`、`HumanActionKind`）。
4. **workflow service 私有的状态只保留两类**：
   - **编译态产物 / DSL 语义**：Definition、Expr Tree、Reference 解析、`node_outputs` 之间的有向图、Amendment 版本链 —— 这些是 task_manager 不理解的 workflow 语义，必须自己存。
   - **跨 task 的语义关联**：例如哪个 Run task 对应哪个 Definition、Step task 与 Expr 节点的映射、Thunk task 与 ThunkObject 的映射、副作用回执的指针。
5. **不重复，但允许镜像**。Run 的 high-level 状态（Running / WaitingHuman / Completed …）由 workflow 计算，但要写回到 Run task 的 status，使得只看 task_manager 的人也能知道 Run 在什么阶段；Step 和 Thunk 同理。
6. **用户动作走 workflow RPC**。最终用户对 Step / Run 的 approve / modify / reject / retry / skip / abort / rollback 都调用 `workflow.submit_human_action`（§3.3）。UI 按 task type / TaskData 渲染按钮，点击时调这个 RPC。workflow 校验调用者和节点状态，通过则推进状态机并把结果镜像到任务，不通过就在响应里返回错误。任务数据是 workflow 写给别人看的镜像，不是下达动作的通道。
7. **通知 = TaskMgr UI URL**。当 Run 进入 `WaitingHuman` 时，workflow 把对应 Step / Run task 标记为"需用户处理"；OS 的统一通知通道把该 task 的 TaskMgr UI URL 推给用户，用户在那里完成动作，不需要任何 workflow 专属客户端。

下文所有“状态 / 回执 / 查询 / 用户操作”相关的设计都遵循这几条原则。

> **小结**：从 OS 视角看 workflow service 就是一个"DAG 驱动器"——它把 DSL 编译成 task_manager 任务树，循环做"等依赖 task 完成 → 创建下一批 task"。整个长任务管理界面（进度、待办、审批、回滚、通知）都由 TaskMgr UI 和 OS 通知中枢统一承担。workflow 私有的 UI 只剩下"Definition 编辑/可视化"这种与 *运行* 无关的部分。

## 1. 服务边界

### 1.1 服务对外暴露

| 维度 | 内容 |
|------|------|
| 服务名 | `workflow`（standard service，可被其它服务以 `service::workflow.<method>` 调用） |
| 协议 | buckyos-api kRPC + REST（与 task_manager / aicc 一致），事件流走 kevent/kmsgqueue |
| 资源域 | Workflow 定义、Workflow Run、Run 事件、Run 上的人类介入记录 |
| 治理 | Zone owner / per-app namespace；写操作均走 ACL 校验 |

### 1.2 服务依赖

| 依赖 | 用途 | 失败影响 |
|------|------|----------|
| Named Object Store / named_store | 持久化 ThunkObject、idempotent cache、Stream checkpoint、副作用回执 | 无法投递新 Thunk，但不影响纯编排器侧 adapter 的 `service::` / `http::` / `appservice::` / `operator::` Apply 执行 |
| system_config | 读取 endpoint registry、AppService 注册、executor registry | 影响新 Run 启动；已运行 Run 仍可继续 |
| Task Manager (`task_manager.*`) | Run / Step / Thunk / Map shard 的状态总账（见 §0.1 与 §6.3） | task_manager 不可用时，workflow 只能依赖本地编译态状态推进，对外查询和 Thunk 进度感知严重降级；不阻塞已在编排器侧 adapter 中执行的 Apply |
| Msg Center | 经 task_manager 间接使用：task_manager 检测到 Step / Run task 进入 `WaitingForApproval` 后，统一构造 TaskMgr UI URL 并经 Msg Center 推送给 stakeholder（见 §6.4）。workflow 自身不再直连 Msg Center | 通知不达，但 Step task 仍然是 `WaitingForApproval`，用户在 TaskMgr UI 中仍可主动看到并处理 |
| Scheduler + Node Daemon Runner | 执行解析为 FunctionObject 的 `Apply`（一期非主路径） | 阻塞 `func::*` / `optask::*` 类节点，不影响一期 P0 主流程 |
| 其它标准服务 / AppService / HTTP endpoint | 编排器侧 adapter 直接调用 | 对应 Step 失败；按 retry / human fallback 处理 |

### 1.3 服务**不**承担

- **不**承担 DSL 设计层的扩展（DSL 演进与版本升级在 [wokflow engine.md](./wokflow%20engine.md) 中由引擎团队推进，此服务只承诺解析当前 schema_version 范围内的 DSL）。
- **不**承担 executor 的注册与发现实现细节（registry 由 system_config / 包管理协同，本服务只消费 registry 视图）。
- **不**承担 budget 计费的真实账本（service 只负责 budget 检查与扣减事件，账本由计费服务/AICC usage log 沉淀）。

## 2. 资源模型

服务对外只暴露两类一等资源，加两类附属流。

### 2.1 Workflow Definition

```
{
  "id": "wf-<ulid>",                     // 服务侧主键
  "schema_version": "0.4",
  "name": "kb_import_pipeline",
  "owner": { "user_id": "...", "app_id": "..." },
  "source": "system" | "user_imported" | "app_registered" | "agent_generated",
  "read_only": true,                     // source == system
  "revision": "<hex>",                   // hash(canonical(definition + resolved fun_ids))，无时间戳
  "resolved_functions": { "<node_id>": "func:<hex>" },
  "definition": { ...DSL JSON... },      // 原始 DSL
  "compiled": { ...CompiledWorkflow... },// 编译产物（Expr Tree + 节点表）
  "analysis": { ...AnalysisReport... },  // 静态分析报告
  "status": "draft" | "active" | "archived",
  "created_at": ts,
  "updated_at": ts,
  "tags": [...]
}
```

约束：

- DSL 入库前必须通过 `compile_workflow` + `analyze_workflow`，分析报告中存在 `Error` 级别 issue 时拒绝写入。
- 同名 Definition 的多次更新形成只增不减的 version 链；运行中的 Run 永远绑定到创建时的 version。
- Definition 的修改不会影响已存在的 Run（与 Amendment 区分：Amendment 修改的是 Run 内嵌的计划，不修改 Definition）。
- `source` 由服务端分配：客户端 `submit_definition` 不得自报 `system`；`id` / `name` 以 `media.` / `sys.` 开头的提交被拒。
- **系统内置 Definition**（`source: system`）：随服务发布的 JSON（`src/kernel/workflow/defs/media.*.json`：`media.understand`、`media.page`、`media.shots`、`media.speech`、`media.piece`、`media.montage`）在启动时播种，`id` 固定为 DSL id（如 `media.understand`），owner 为内建标记 `system/workflow`（不是可登录用户），只读（`archive_definition` 拒绝），播种前检查本批约束（显式 `idempotent`、`max_attempts = 1`、`fallback = abort`、executor 只能是 `/tool/media.*` 或 `service::aicc.*`、`trigger.input_schema` 不含 `content_id`），编译或分析失败则服务启动失败。
- `media.understand` 是 `llm_understand_media` 的入口：按输入和目标模型的媒体画像分流，返回一个模型能收的文件或一个文件夹；输入输出约定、路径和节点见 [media understand entry.md](media%20understand%20entry.md)。它取代了原来的 `media.image`、`media.pdf`、`media.video`、`media.document`。
- `media.page`（系统渲染）把一份 HTML 对象（或带 `index.html` 的 zip）输出成 PDF 或 PNG：`capabilities` 之后按输入的 `output`（`pdf` / `png`，默认 `pdf`）走 `page_to_pdf` 或 `page_snapshot` 其中一条分支，另一条保持 `pending`。输入只接受 `obj_id`，读权限按调用者自己的令牌检查；网址不是它的输入（不带 `obj_id` 的输入没有鉴权，令牌也不能进函数参数）。页面在没有网络、不带服务凭据的隔离进程里渲染，见 [media tool baseline.md §3.1](media%20tool%20baseline.md)。
- 视频剪辑用四个定义（[智能视频剪辑 TODO](../../notepads/smart-video-editing-todo.md)），调用方是 `video_edit` 命令和 `llm_understand_media --detail`：
  - `media.shots` 在 `photo` 模式下读一张 JPEG、PNG 或 WebP（最多 67,108,864 像素），只在零点生成一张 JPEG 预览。返回的 3000 毫秒是默认展示时长，故事可以另定。视频按时间取截图。`survey` 覆盖全长并在画面、声音变化处加密，`windows` 在给定的时间段里密集取；每张带请求时间、实际时间和原因，张数不够覆盖的部分列在 `gaps`。
  - `media.speech`：把整段或给定时间段的声音切段送 AICC `audio.asr`，返回落在原片时间线上的句子，`precision` 说明时间有多准。
  - `media.piece`：量时长，或切出要交给外部服务的那一段（首帧、尾帧、片段），不带元数据，默认不带声音。
  - `media.montage` 按编辑清单（`sources`、`shots`、`tracks`、`output`）剪成 H.264 / AAC 的 MP4。`sources` 的每个 `obj_id` 都按调用者自己的令牌检查读权限；清单里没有路径、网址和滤镜参数，ffmpeg 的参数全部由服务构造。音轨可带 `quiet`（成片时间里的区间和降低的分贝，0 到 -60）：配乐在区间前 0.4 秒内减弱，区间后 0.8 秒内恢复，给原片里的对白和现场声让位；独立的旁白轨仍自动压低配乐。成片交出前整段解码一遍，并核对帧数。
    - 照片镜头设 `photo: true`、`in_ms: 0`，用 `out_ms` 指定展示时长，原声静音。照片和视频都能用 `motion` 在原画面内推拉或向四个方向平移。
    - 后一镜头的 `join` 决定如何进入。叠化、左右擦除、左右滑动让两镜头重叠一次，直接切换和经黑场或白场过渡不缩短成片。
    - `captions` 中每条的 `start_ms` 和 `end_ms` 相对本镜头起点，合成后各条时间不能重叠，每条至少显示一帧。每个镜头最多 16 条，每条 `text` 最多 120 个字符。服务把文本转义，单独写入 ASS 文件，在转场合成后把字幕烧录到画面下方。
- `revision` 是不可变的定义身份：Run 固定绑定创建时的 `revision`（`WorkflowRun.definition_revision`）和 compiled 快照；`plan_version` 只是 Run 内 amendment 版本。
- `trigger.input_schema` 声明 `create_run` 输入及默认值，`trigger.output_schema`（缺省同 input）是步骤可引用的 `${trigger.output.*}`。

### 2.2 Workflow Run（Workflow-Task）

对应 `WorkflowRun`（[runtime.rs](src/kernel/workflow/src/runtime.rs)）。对外可见的关键字段：

| 字段 | 说明 |
|------|------|
| `run_id` | 主键，也是 Run 根任务的 `task_id`：建 Run 时先建根任务，取其 id；Step / Thunk 任务挂在它下面 |
| `workflow_id` / `workflow_name` / `definition_revision` / `plan_version` | 绑定到具体 Definition 修订；`plan_version` 仅 Run 内 amendment 计数 |
| `requested_by` | 已验证的调用 principal `user_id/app_id`；Task creator 如实记 workflow，请求者随 TaskData 展示审计 |
| `output` | 终端节点 id → 结果，Run `Completed` 时填充 |
| `node_errors` / `node_sources` | 每节点结构化错误 `{code, message, details, retryable}`；每节点来源 `cache` / `executed` / `direct` / `submitted` |
| `execution_epoch` / `deadline_at` | 本服务进程 epoch；Run 级 deadline（`guards.max_duration`） |
| `metrics.run_error` | Run 级结构化错误。步骤调度不了（如未解析的语义链接）或 tick 出错时 Run 结束为 `Failed`，不会停在 `Running` |
| `status` | `RunStatus` 枚举（`Created` / `Running` / `WaitingHuman` / `Completed` / `Failed` / `Paused` / `Aborted` / `BudgetExhausted`） |
| `node_states` | 每个节点的 `NodeRunState` |
| `node_outputs` | 节点输出，供下游 Reference 解析 |
| `pending_thunks` | 按 `execution_id` 键控的待回执执行（`thunk_obj_id`、attempt、shard、cache_key） |
| `pending_calls` | 待回执的直执行调用（`service::` / `http::` / `appservice::`），按 `<run>/<node>/<attempt>` 键控（executor、input、attempt、shard、是否已发出）。driver 在 Run 的锁外调用，结果拿锁回填；Run 只在内存里，不需要重启恢复 |
| `human_waiting_nodes` | 当前需要人类介入的节点集合 |
| `map_states` / `par_states` | for_each 与 parallel 的运行时分片状态 |
| `metrics` | budget / token 用量等度量 |
| `seq` | 单调递增的事件序列号，外部断点续拉用 |

Run 是**服务的唯一执行单元**。Run 的生命周期与 task_manager 中对应 task 的生命周期一对一同步（见 §6.3）。

### 2.3 附属流

- **Event Stream**：`EventEnvelope`（同 runtime.rs），按 `seq` 严格递增，可断点续拉；外部仅可读取与订阅，不可写入。
- **Human Action**：`HumanAction`（approve / modify / reject / retry / skip / abort / rollback），是从外部世界写入 Run 的唯一通道（除了 Amendment）。
- **Amendment**：运行时计划修改请求，遵循 [wokflow engine.md §3.8] 的协议，必须经过审批后才生效。

## 3. 对外 API

API 命名沿用 buckyos-api 风格，并与 [wokflow engine.md §4.10] 对齐。一个 method 同时具备 RPC 与 REST 两种入口。

### 3.1 Workflow Definition 管理

| 方法 | 说明 | 幂等 |
|------|------|------|
| `workflow.submit_definition` | 提交 / 升级一个 Workflow 定义。服务编译并做静态分析，返回 `workflow_id` + `revision` + `analysis`；`owner` 须等于已验证调用者；`source` 可为 user_imported / app_registered / agent_generated | 以 (`owner`, `name`, hash(definition)) 为键幂等 |
| `workflow.get_definition` | 按 id 拉取定义、编译产物、分析报告；系统定义对所有已验证调用者可读 | 是 |
| `workflow.list_definitions` | 列表 + 过滤（owner / tag / status / `source`），只返回调用者可见的 | 是 |
| `workflow.archive_definition` | 软删除，不允许新建 Run，对已有 Run 无影响；系统定义返回 `system_definition_read_only` | 是 |
| `workflow.dry_run` | 仅做编译 + 静态分析，不建 Run；返回 `revision` 与 `resolved_functions` | 是 |
| `workflow.list_functions` / `workflow.get_function` | 列出 / 读取已注册 FunctionObject（`fun_id`、`registration`、`object`、`published`） | 是 |
| `workflow.get_capabilities` | 本服务的执行 epoch 与工具环境（revision、各工具版本、缺失项） | 是 |

### 3.2 Workflow Run 生命周期

| 方法 | 说明 |
|------|------|
| `workflow.create_run` | 用某个 Definition（记录 id 或系统逻辑名如 `media.understand`）+ 触发输入创建 Run。服务端按 `trigger.input_schema` 补默认值并校验，用调用者身份检查输入 `obj_id` 的读取权，解析 FileObject.content 为 `content_id`（调用者不能直接指定）。`ensure: true` 时按 `hash(principal, revision, 规范化输入, environment_revision)` 合并活动 Run（返回 `reused: true`），终态不复用。`auto_start: true` 时后台驱动并最多等 `wait_ms`（默认 200，上限 5000）。返回 `run_id`、`status`、`revision`、`reused`、`output`、`events` |
| `workflow.start_run` | 入表后后台 tick，立即返回 `accepted`；可选 `wait_ms` |
| `workflow.tick_run` | 同 `start_run`，运维入口 |
| `workflow.cancel_run` | 取消待回执执行并将 Run 置 `Aborted`（节点错误 `cancelled`）；终态返回 `run_terminal` |
| `workflow.get_run_graph` | 当前展开后的 Graph、`node_states` / `node_outputs` / `node_errors` / `node_sources` / `node_attempts` / `pending_thunks` / `pending_calls` / `output` / `revision` / `requested_by`，给 UI 可视化。 |
| `workflow.get_run_output` | 终端节点输出 + `node_errors` / `run_error` + `delivery`。`delivery.artifacts`：output 里出现的 obj_id。`delivery.held` / `hold_error`：系统定义的 Run 到终态后，为通过 Run 访问校验的调用者登记 NDM 持有记录（`bucket.grant_holdings`），范围是 output 里的对象和 manifest 引用的产物，请求者之后经 NDM 读取；用户定义不登记，output 里出现 obj_id 不等于有读权限。系统定义也不能作为定时任务的目标：定时触发没有调用者可以校验输入授权。 |
| `workflow.list_runs` | 按 owner / definition / status 筛选，只返回调用者可见的；其它 Run 状态查询请走 `task_manager.get_task` |

> `create_run` 与 `start_run` 拆开，是为了给 Agent 留“提交计划但等人类启动”的工作流。一期默认实现中，`create_run` 后立刻调一次 `start_run` 也是合法路径。
>
> 状态读取走 task_manager 的 Run task；取消走 `workflow.cancel_run`。Run 级 pause / resume 目前没有实现。

#### 3.2.1 身份与授权

每个方法都先验证 session token 得到 `WorkflowCaller { owner: (user_id, app_id), is_admin }`（`user_type` 为 Admin / Root 或 token `sudo`）。`params.owner` 只作一致性声明，不等于已验证调用者则 `NoPermission`。Definition / Run 的读写都按 owner 校验，管理员可见全部。

#### 3.2.2 错误契约

RPC 级失败 `{ok: false, error: <code>, message, detail?}`；执行级错误统一为 `{code, message, details, retryable}`（`buckyos_api::ThunkExecutionError`），从 Native 实现经 `ThunkExecutionResult.error` 原样到 Run `node_errors`、Step Task `last_error`（`code` / `detail`）、Thunk Task 终态与 `get_run_graph` / `get_run_output`。code 清单见 [executor list.md §7](executor%20list.md)；RPC 级新增 `unresolved_function`、`system_definition_read_only`、`invalid_system_definition`、`invalid_input`、`not_authorized`、`run_terminal`、`stale_thunk_result`、`persistence_error`。

### 3.3 用户操作 = `workflow.submit_human_action`

按 §0.1 第 6 条，最终用户的动作只有这一个入口：

| 参数 | 说明 |
|------|------|
| `run_id` / `node_id` | 目标节点 |
| `kind` | `approve` / `modify` / `reject` / `retry` / `skip` / `abort` / `rollback` |
| `payload` | `modify`：`{modified_subject}`，必填。`reject`：`{feedback}`，可选 |

返回 `status`、`events`、`from_seq`、`to_seq`；非法动作返回 `{ok: false, error}`，节点和 Run 不变（`invalid_human_action`、`node_not_skippable`、`rollback_blocked`、`run_terminal`）。

要点：

- 事件里的 `actor` 是已验证的调用者 `user_id/app_id`，调用方不能指定。
- 授权目前按 Run：owner 和管理员。DSL 的 `stakeholders` 还没有接入。
- 系统定义的 Run 不接受人工动作（`system_definition_read_only`）：系统管线没有人工步骤，它的输出决定交付时授予的读权限。
- 已结束的 Run 不接受动作（`run_terminal`），`retry` 不能复活它。
- 任务树只是镜像。TaskMgr UI 看到 `workflow/step` 等待人工时，按任务数据渲染按钮、表单、subject 预览，点击时调这个 RPC。TaskMgr 2.0 也没有让用户写任务数据的方法。

### 3.4 Agent / 外部系统集成入口

Agent 与外部回调走的是程序对程序的接口，由 workflow 提供专门的 RPC：

| 方法 | 说明 |
|------|------|
| `workflow.submit_step_output` | Agent / 外部 callback 直接写入步骤输出，可选 `actor`（缺省 `agent`）。系统定义的 Run 不接受，返回 `system_definition_read_only`：其输出决定交付时授予的读权限。 |
| `workflow.report_step_progress` | Agent 报告进度，仅落事件 |
| `workflow.request_human` | Agent 主动把当前 Step 切到 `WaitingHuman`，等待 `submit_human_action` 或 `submit_step_output` |

### 3.4 Amendment

| 方法 | 说明 |
|------|------|
| `workflow.submit_amendment` | 提交对当前 Run 的计划修改 |
| `workflow.approve_amendment` | 通过审批，修改进入 `plan_version + 1` |
| `workflow.reject_amendment` | 拒绝 |

### 3.5 事件订阅

| 方法 | 说明 |
|------|------|
| `workflow.get_history` | 拉取 `seq >= since_seq` 的事件，分页 |
| `workflow.subscribe_events` | 经 kevent / kmsgqueue 投递事件流，订阅方按 `seq` 做断点续拉与对齐 |

### 3.6 Schedule / 计划任务

Workflow schedule 是 trigger 真相源，不是业务 executor。它只负责管理 `cron` / `once` / `run_every`、`next_fire_at`、misfire、fire record、pause/resume/archive，并在每次 fire 时按 schema 创建 TaskMgr subtask。

强约束：

- `create_scheduled_task` 必须从已验证的 session token 取得调用者 `(user_id, app_id)`，请求中的 `owner` 只能作为一致性声明，不能覆盖调用者身份。
- `get/list/update/pause/resume/archive/run-now/history` 必须验证同一 session 身份：单资源操作只允许 schedule owner，list 强制限定为当前 owner，不能通过 `owner` filter 越权读取其它租户。
- schedule root task 的 `creator` 必须等于该调用者；每次 fire 创建的 subtask，以及 `workflow.run` 展开的 Run / Step / Map shard / Thunk 任务，都必须继承这组 creator。Workflow 只作为受信创建控制面；executor 身份按 task type 单独绑定，不能因为经过 Workflow 中转而改变任务 creator。
- 一个 schedule 必须对应一个 TaskMgr root task，类型为 `workflow/schedule`。root task 创建失败时，enabled schedule 不应静默成功；fire 时 root task 不可用应返回明确错误或把 schedule 置为 `error`。
- 每次 fire 必须创建一个 fire subtask，且固定 `parent_id = schedule.task_mirror.root_task_id`、`root_id = schedule.task_mirror.root_id`。模板不能覆盖这两个绑定。
- schedule 内核不 hardcode `remind` / `agent_task` / RPC 业务逻辑。subtask 创建后由拥有该 `task_type` 的 Service 接管执行（beta2.2 起没有 TaskMgr runner 路由），例如 `agent.delegate` 由 OpenDAN AgentTaskExecutor 按 task_type + data 内目标 agent 处理，`workflow.run` 进入 workflow run 机制。
- fire record 只记录调度事实与 subtask 关联：`fire_id`、`fire_time`、`manual`、`status`、`task_id`、可选 `run_id`、`error`。业务结果写在 subtask 的 status / data / message 中。

`WorkflowSchedule.target` 是 fire subtask template：

```json
{
  "task_type": "agent.delegate",
  "name_template": "scan photos",
  "data_template": {
    "agent_delegate": {
      "version": 1,
      "title": "scan photos",
      "purpose": "scan new photos",
      "workspace_hints": [{ "workspace_id": "ws-photos" }],
      "trigger": {
        "schedule_id": "${schedule.schedule_id}",
        "fire_id": "${fire.fire_id}",
        "fire_time": "${fire.fire_time}",
        "manual": "${fire.manual}"
      }
    }
  }
}
```

字段边界：

| 字段 | 职责 |
|------|------|
| `task_type` | 定义 fire subtask 的执行语义与 TaskMgr 类型，如 `workflow.run`、`agent.delegate`、`workflow.send_message` |
| `name_template` | 创建 subtask 时渲染为任务名称 |
| `data_template` | 创建 subtask 时渲染为 TaskData，支持 `${schedule.*}` / `${fire.*}` 上下文 |

当前 `dcrontab remind` 映射为 `workflow.send_message` subtask。该 task type 的 executor 归属 Workflow service：它负责调用 Message Center，并把发送结果或错误写回 subtask；schedule manager 本身不直接发消息。

### 3.7 Thunk / Step 状态获取（不新增专用回执 RPC）

按 §0.1 的原则，workflow service **不**为 Scheduler 单独提供回灌结果的 RPC。Scheduler 只需把它执行的 Thunk task 的状态、payload、progress、error 写回到对应的 task_manager 任务，workflow service 通过：

- 订阅 task_manager（首选）或对未结束子任务做轻量轮询；
- 命中状态变化后驱动一次 `tick`；

完成 Thunk 结果回灌。这样：

- Scheduler 不需要知道 workflow service 的存在，只需要懂 task_manager。
- 任何能查 task_manager 的工具（CLI / Dashboard / 其它服务）天然就能看到 Thunk 进度，不必经过 workflow。
- 外部如果想知道某 Step 的执行细节，直接查对应的 Step task / Thunk task，不需要额外问 workflow。

只有 task_manager 无法表达的纯 workflow 语义（如 `node_id`、`attempt`、`shard_index`、`HumanAction`）才会出现在前述 workflow.* API 中。

## 4. 内部模块组成

服务进程内的模块结构与现有 `src/kernel/workflow/` 一一对应：

| 模块 | 文件 | 职责 |
|------|------|------|
| DSL & Schema | [dsl.rs](src/kernel/workflow/src/dsl.rs)、[schema.rs](src/kernel/workflow/src/schema.rs) | DSL 类型、JSON Schema 定义 |
| Compiler | [compiler.rs](src/kernel/workflow/src/compiler.rs) | DSL → Expr Tree / CompiledWorkflow / WorkflowGraph |
| Static Analysis | [analysis.rs](src/kernel/workflow/src/analysis.rs) | 引用闭合、死节点、idempotent 一致性等检查，输出 `AnalysisReport` |
| Runtime State | [runtime.rs](src/kernel/workflow/src/runtime.rs) | `WorkflowRun`、`EventEnvelope`、`HumanAction` 等 |
| Orchestrator | [orchestrator.rs](src/kernel/workflow/src/orchestrator.rs) | `tick`、`schedule_apply`、`handle_thunk_result`、`enter_human_wait` 等主循环逻辑 |
| Executor Registry & Adapter | [executor_adapter.rs](src/kernel/workflow/src/executor_adapter.rs)、[adapters/](src/kernel/workflow/src/adapters/) | 编排器侧 Apply 直执行（`service::` / `http::` / `appservice::` / `operator::`） |
| Thunk Dispatcher | [dispatcher.rs](src/kernel/workflow/src/dispatcher.rs) | 把 ThunkObject 投递给 Scheduler，承接回执 |
| Object Store | [object_store.rs](src/kernel/workflow/src/object_store.rs) | ThunkObject / 大对象持久化（基于 Named Object Store） |
| Task Tracker | [task_tracker.rs](src/kernel/workflow/src/task_tracker.rs) | Run 状态向 Task Manager 同步 |
| RPC Frontend | 待实现：`src/frame/workflow_service/` | 把上述能力暴露成 buckyos-api method + REST handler |

“服务化”相对当前代码增加的部分主要在最后一行：把 `src/kernel/workflow` 这个库 crate 包成一个 `src/frame/workflow_service` 的二进制服务，处理 RPC 路由、ACL、并发与持久化加载。

## 5. 状态与持久化

### 5.1 持久化项

参考 [wokflow engine.md §4.5]，本服务必须持久化的最小集合：

| 数据 | 存储 | 原因 |
|------|------|------|
| Workflow Definition + 编译产物 + 分析报告 | service-local（SQLite/sled，与现有 frame service 一致） | 提交后可被多个 Run 引用，也参与审计 |
| Run 编译态视图 + 节点输出 + Reference 解析 + Amendment 版本链 | service-local | task_manager 不理解 workflow 语义，必须自己存（不重复 task_manager 已有的 status / progress / error 等通用字段） |
| Run / Step / Thunk / Map shard 的执行状态、progress、error_message、payload | task_manager（任务树形式，见 §6.3） | 单一总账，避免与本地状态出现分歧 |
| Run 事件流（`EventEnvelope`） | service-local，按 `run_id` 分段，按 `seq` 索引 | 支撑 history、subscribe、断点重放 |
| FunctionObject、ThunkObject（规范化 JSON）、结果对象、manifest、Apply 输入输出大对象 | Named Object Store（`runtime.get_local_named_store()`） | 内容寻址、读回按 ID 验证、与调度器共享 |
| Step cache 索引 `cache_key → result_obj_id / artifact_refs / fingerprint / expires_at`、服务 epoch、活动执行账本 | service-local SQLite `$BUCKYOS_ROOT/data/srv/workflow/workflow.db` | 索引不是内容寻址对象，不能以输入 hash 冒充结果 ID；重启后新 Run 继续命中；旧 epoch 的本地执行被置 `interrupted` 并清理临时目录 |
| 产物文件（页图、文本、帧、音轨） | workflow zone 桶 `artifacts`（temp，30 天），key `media/<step_cache_key>/<name>` 或 `exec/<execution_id>/<name>`；FileObject 时间字段为 0、名称稳定 | 相同转换产物 ID 相同；命中前检查产物可用性 |
| 副作用回执 (`side_effect_receipt`) | service-local + Named Object Store | rollback 决策依据 |
| 人类介入记录 (`HumanAction`) | service-local | 审计与回放 |

### 5.2 写入语义

- **单 Run 串行**：单个 Run 的 tick / 外部 action 必须串行执行（per-run lock + 顺序事件 seq）。多 Run 之间天然并发。
- **事件先持久化再可见**：emit 事件时先落盘 + bump seq，再回 RPC / 推送订阅者；保证订阅者看到的事件流可重放。
- **恢复**：服务进程启动时，从持久化加载所有非终止态 Run，按 task_manager 中对应任务树的现状对齐本地状态后，再依次 `tick` 直到无新进展。`idempotent: false` 的步骤恢复时**不**自动重跑，强制进入 `WaitingHuman`（与 [wokflow engine.md §4.5] 一致）。

### 5.3 Run 主循环线程模型

- 单服务进程内多 Run 用 `tokio` 异步并发执行。
- 每个 Run 有一个独占的 in-memory state 与一把 `Mutex`，避免对外 RPC 与 task_manager 状态变更并发改写。
- 主循环触发源：
  1. `start_run` / `tick_run` 显式调用。
  2. Agent 调用 `submit_step_output` / `report_step_progress` / `request_human` 等 RPC 后立即 tick。
  3. `workflow.submit_human_action` 后立即 tick。
  4. 定时器：人类等待节点超时、retry backoff 到期，由专用 timer wheel 触发 tick。

## 6. 与其他服务的协作协议

### 6.1 与 Executor 适配（`service::` / `http::` / `appservice::` / `operator::`）

- 通过 `ExecutorRegistry` 注册具名 adapter；每个 adapter 提供 `supports(executor)` + `invoke(executor, input) -> Value`。
- 主路径：`schedule_apply` 检测到 registry 命中 → 同步 `invoke` → 把结果回填 `node_outputs` → emit `step.completed` → 推进下游。
- 失败语义：adapter 返回 `WorkflowError` 即按节点的 retry / human fallback 处理；不直接抛崩 Run。
- registry 加载来源：服务启动时从 system_config + 内置编译期注册的 adapter 合并；语义链接 (`/agent/`、`/skill/`、`/tool/`) 在 P0 阶段直接由 registry 展开为实际 executor 定义。

### 6.2 与 Scheduler（Thunk 路径）

- 仅 `Apply` 解析为 FunctionObject（`/tool/<name>@<version>` 或 `func::<obj_id>`，编译期经 FunctionRegistry 绑定）时使用。
- 投递时：workflow 在 task_manager 创建 `workflow/thunk` 任务（挂在对应 Step 任务下，`request.execution_id` / `thunk_obj_id` / `requested_by`），把规范化 ThunkObject 写入 Named Store，再调用 `ThunkDispatcher::schedule_thunk(execution, thunk)`。
- P0 dispatcher 是进程内 `LocalThunkRunner`：执行 `FunctionType::Native`，领取并更新 Thunk 任务（queued → running → 终态），结果经结果队列回灌给 `RunDriver`（`handle_thunk_result` + `tick`），不经 task_manager 轮询。
- 回执按 `execution_id = <run_id>/<node_id>/<attempt>` 关联；同一 thunk 可在多个 Run 同时执行；重复 / 迟到 / 终态后的回执被拒绝（`stale_thunk_result`），不写缓存。
- 错误为结构化 `{code, message, details, retryable}`，由 runner 写入 Thunk 任务与回执；workflow 按 Step 的 retry / fallback 处理。
- 远端执行（Scheduler + Node Daemon Runner）后续通过同一 `ThunkDispatcher` 接缝接入，届时还需处理执行节点指纹、数据访问、身份交接与取消。

### 6.3 与 Task Manager（状态总账）

按 §0.1 的原则展开。Workflow service 把执行单元映射为 task_manager 中的一棵任务树：

| 层级 | task type | 何时创建 | 状态映射 | 备注 |
|------|-----------|----------|---------|------|
| Run | `workflow/run` | `create_run` 时一次 | `RunStatus` → `TaskStatus`（沿用 `task_tracker.rs::map_run_status`） | 现有实现 |
| Step | `workflow/step` | 节点首次进入 `Ready` 时创建 | `NodeRunState` → `TaskStatus` | 新增；TaskData 含 `node_id`、`attempt`、`executor`、`subject_obj_id`、`prompt`、`output_schema`、`stakeholders` |
| Map shard | `workflow/map_shard` | 进入 `enter_map` 后按需创建 | 同 Step | 新增；TaskData 含 `shard_index` |
| Thunk | `workflow/thunk` | 投递 Thunk 前创建 | scheduler 直接写 | 新增；TaskData 含 `thunk_obj_id` |

写入分工：

- **workflow 写**：建立任务树、写 task type、写描述性 TaskData（哪个节点、第几 attempt、subject 引用、prompt、output_schema、stakeholders）、写自己负责的状态镜像（Run / Step status）。
- **scheduler 写**：Thunk 任务的 status / progress / error / 结果 payload。workflow 只读，不抢写。
- **用户不写任务数据**：动作走 `workflow.submit_human_action`（§3.3），结果由 workflow 镜像。

要点：

- **任务树是镜像**：Native thunk 的回执走进程内结果队列，人工动作走 RPC，都不通过订阅 task_manager 推动状态机。
- **结构性 metadata 写在 TaskData 里**，让 task_manager 的 viewer 不依赖 workflow 也能给出有意义的信息；TaskMgr UI 据此渲染按钮 / 表单 / subject 预览。
- **失败降级**：task_manager 短暂不可用时，workflow 缓存 pending 的状态变更，恢复后批量补发；Thunk / 用户动作的感知会延迟，但不会丢失（scheduler 与用户都仍写到 task_manager）。
- **避免重复**：进度 / 错误 / payload 等 task_manager 已有的字段不再在 workflow 内复制；workflow 只持有 task_manager 不能表达的语义（节点拓扑、Reference 解析、Amendment 版本链、HumanAction 校验规则）。

### 6.4 与 Msg Center / TaskMgr UI（推送 + 主动发现 双通道）

整条链路：

1. **授权**：动作由 `submit_human_action` 按 Run 校验（§3.3）；请求者在 Run 任务树上有只读 grant，用于在 TaskMgr 里看到待办。
2. **进入等待态**：workflow 把 task 的 status 切到 `WaitingForApproval`，TaskData 中带上 `subject_obj_id` / `prompt` / `output_schema` / `waiting_human_since`。workflow 自己**不**调 Msg Center。
3. **推送通道**：task_manager（或 OS 通知中枢）检测到关键 status 变更后，构造 TaskMgr UI 的深链（如 `https://.../taskmgr/<task_id>`），经 Msg Center 推一条形如"有任务需要您确认 \<url\>"的消息给有权限的用户。
4. **主动发现通道**：即便用户错过推送，他打开 TaskMgr UI 时，按"我有写权限的待处理 task"过滤就能看到这条；TaskMgr UI 按 task type / TaskData 渲染合适按钮。
5. **回到 workflow**：用户点击按钮 = 调 `workflow.submit_human_action`，校验失败的原因在响应里返回。

要点：

- **ACL 在创建时一次性落定**，所有后续推送、列表、写入都基于 task_manager 的权限模型；workflow 不再做二次校验。
- **推送是通知，不是协议**。即使 Msg Center 不可用，task 仍处于 `WaitingForApproval`，主动发现通道照常工作；这也是 §1.2 把 Msg Center 列为软依赖的原因。
- **workflow 与 Msg Center 之间没有直接依赖**：通知链路完全由 task_manager / 通知中枢统一处置，workflow 退出这一面。

### 6.5 外部系统集成

- `POST /agent/task` 形态的入口（[wokflow engine.md §4.10.3]）作为 workflow service 的便捷封装：内部相当于 `submit_definition` + `create_run` + 注册 callback。
- `callback_url` 在 Run 终止时由 service 主动 POST。

## 7. 安全与多租户

| 维度 | 要求 |
|------|------|
| 身份 | 复用 buckyos-api 的 zone-internal kRPC 身份；外部入口经过 cyfs gateway 鉴权 |
| Owner | 每个 Definition / Run 带 `(user_id, app_id)`；每个 RPC 先验证 session token，`params.owner` 必须与之一致；list / get / mutate 一律按 owner 过滤，管理员可见全部。系统定义 owner 是内建标记，对所有调用者可读、不可改。媒体 Run 的 Task creator 如实记 workflow（实际执行主体），`requested_by` 记已验证调用者。计划任务及其派生任务的 TaskMgr `creator` 始终是创建 schedule 的已认证调用者 |
| 输入授权 | `create_run` 以调用者的 Bearer 经 NDM proxy 检查输入 `obj_id` 可读（`NdmInputAuthorizer`）；知道 obj_id 不等于有读权。缓存命中不跳过授权；请求者凭据不进缓存 / manifest / trace |
| ACL | 人工动作在 `workflow.submit_human_action` 校验 Run owner / 管理员；任务树对请求者只读。DSL 的 `stakeholders` 尚未接入 |
| 调度器身份 | scheduler 不直接调 workflow 的 RPC，但写 task_manager 中归属于本 Run 任务树的 Thunk task；ACL 由 task_manager 校验“写者必须是 owner 该子任务的服务身份” |
| Secrets | DSL 中不能出现明文 secret；`http::` adapter 的认证信息必须存放在 endpoint registry，按 endpoint id 引用 |
| 审计 | 所有 mutate API 写入事件流；事件流不可篡改（追加日志） |

## 8. 可观测性

- **任务树是首选可观测面**：进度、状态、子任务展开、错误信息、payload 都通过 task_manager 暴露，TaskMgr UI 直接复用，workflow 不再单独提供运行期 UI。
- **事件流补充任务树看不到的语义层迁移**：节点状态机内部转换、retry 内部决策、Amendment 审批轨迹等仍走 workflow 自己的事件流，由审计与回放消费。
- **指标**：每 Run 上报 token 用量、wall-clock、Step 失败率；服务级别上报 RPC QPS、registry 命中率、Thunk 投递延迟。
- **日志**：与现有 frame service 统一走 slog，结构化字段必须包含 `run_id` / `node_id` / `attempt`。
- **追踪**：Run-level trace span 在 `start_run` 创建，向下传递给 adapter / dispatcher，便于跨服务串链。

## 9. 一期范围（与 executor list 对齐）

| 项 | 一期目标 |
|----|---------|
| Definition CRUD + 静态分析 | 全量交付 |
| Run 生命周期 + Step 级 human action | 全量交付 |
| Executor Registry 接入 `service::` adapter | 全量交付（首批包括 `aicc.llm.chat`、`msg_center.notify_user`、`system_config.*`、`task_manager.create_task`、`kb.*`） |
| `http::` / `appservice::` adapter | 框架就位 + 至少一个示例 endpoint 接入 |
| `/agent/` / `/skill/` / `/tool/` | 通过 executor registry 展开到 P0 实际 executor，不要求展开到 FunctionObject |
| `human_confirm` / `human_required` | 全量交付：任务数据镜像待办，由 TaskMgr UI 渲染交互、Msg Center 经 task_manager 推 URL；动作走 `workflow.submit_human_action` |
| `operator::` | 提供 `OperatorAdapter` 与最小 operator 表（`json.pick` / `list.sort` / `list.pluck` / `list.len` / `rank.topk` / `gen.ulid`），P1 |
| `func::*`（Native） | 已落地：FunctionRegistry + LocalThunkRunner + 持久 Step cache，承载系统内置 `media.*` 管线 |
| `optask::*` / 远端 Thunk | 仅保留通道 |
| Amendment | 接口与状态机就位；UI 协作可在 v0.2 完善 |
| 持久化与恢复 | 必须支持进程重启后从持久化恢复非终止态 Run |

后续版本（参考 [wokflow engine.md §7]）的演进重点：FunctionObject registry 接入、Stream output_mode 全功能、跨 zone Run、企业 IM 集成。

## 10. 验收标准

服务可视为达到一期可用，当且仅当下列条件全部满足：

1. 在测试 zone 内可以提交 KB 素材库导入示例（[wokflow engine.md §5]），全程不需要手工补 RPC，仅依靠服务自有 adapter。
2. 服务进程被强行 kill 后重启，所有 `Running` 状态 Run 能从最近一次落盘点继续，`idempotent: false` 步骤被冻结到 `WaitingHuman`。
3. 同一 Run 的 RPC mutate 调用与 task_manager 推送的 Step / Thunk 状态变更并发到达时，事件 seq 严格单调递增，外部订阅者可基于 `since_seq` 完整重放。
4. 用户通过 `workflow.submit_human_action` 完成 approve / modify / reject / retry / skip / abort / rollback（WF-DV-003）；非法动作在响应里返回错误，状态不变。
5. Workflow Definition 通过 `dry_run` 给出的 `AnalysisReport` 与正式 `submit_definition` 一致，避免 Agent 端用一个语义、服务端用另一个语义。
6. Task Manager / Msg Center 任一不可用时，Run 进入降级模式，但仍可继续推进其它能继续的节点；task_manager 恢复后能补齐期间缺失的状态写入。
7. 外部只用 `task_manager.get_task` 沿任务树向下钻取，能完整看到一个 Run 的所有 Step / Thunk / Map shard 的当前状态与终态，无需调用 workflow 的私有查询接口。
