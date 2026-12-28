# Agent-Human-Loop Workflow 引擎需求文档

> **版本**: 0.4.0-draft
> **状态**: RFC / 社区讨论稿
> **变更**: v0.4 引入双层架构（Workflow 编排器 + Thunk 调度器），定义 Expr Tree（DSL 编译后的内部表示）和 Thunk Object（调度器原语），新增编排器主循环（`run_workflow_expr`）伪代码规范。明确编排器与调度器的职责边界、接口协议和 Named Object / Cache 交互。此前变更：Output Mode、Node Graph、human_confirm subject_ref、事件 Envelope 等。
> **上下文**: 本文档基于 OpenDAN × BuckyOS × cyfs:// 北极星方向文档，定义 Agent-Human-Loop Workflow 引擎的需求与 DSL 规范。

---

## 1. 引擎要解决的问题

Agent 引入了根本性的不确定性——LLM 的输出不可完全预测，工具调用可能失败，很多决策需要人类判断。传统工作流引擎（n8n / Airflow / Temporal）假设流程在设计时已知且确定，无法处理"Agent 执行到一半要换策略"或"人类临时改主意回退三步"的场景。

同时，纯对话模式的 Agent 缺乏结构化的可观测性——人类无法一眼看到全局进度、无法在明确的锚点上审查和干预、无法事后审计执行轨迹。

本引擎要解决的核心问题是：

**让 Agent 动态生成结构化的执行计划，由引擎驱动执行，人类通过结构化视图观察、审查与干预——同时保证计划在运行前可被静态分析和理解。**

### 1.1 不解决的问题（明确排除）

- **不是通用 BPM / BPMN 引擎**：不追求企业级流程建模的完备性。
- **不管模型选择**：用什么 LLM、怎么 fallback 是 Agent/Skill 内部的事。
- **不管 UI 渲染**：引擎输出结构化状态数据，UI 层自行渲染（Web 看板、飞书卡片、移动端通知均可）。
- **不做跨 Owner 权限**：第一版只处理单 Owner 下的 Agent 协作。

### 1.2 第一个用户：KB 构建

引擎的第一个使用场景不是外部企业，而是 OpenDAN 自身的 Knowledge Base 子系统。Mia（知识库管理员 Agent）根据用户私有数据的规模、类型和质量，动态生成数据治理 Workflow，通过本引擎驱动执行。用户通过结构化视图观察 10TB 级数据如何被分批、清洗、标注、Embedding 并编入 KB。

这个场景天然覆盖了引擎的核心需求：长时间运行、批量进度追踪、人类异步抽检、质量不达标时局部回退与重做、资源消耗可见。先用这个场景把引擎做出来，再推广到外部业务场景。

---

## 2. 核心设计决策

### 2.1 DSL 管结构，Agent 管智能

这是整个设计最关键的 trade-off。

因为停机问题，图灵完备的脚本无法被静态分析——你无法在不执行它的情况下确定它会走哪些步骤、调用哪些工具、在哪里停下来等人。而"人类通过结构化视图审查计划"的前提恰恰是：**在运行之前，就能把执行结构展开成一个确定的有限步骤图。**

因此引擎采用受限 DSL 而非脚本语言来描述执行计划：

- **DSL（外层）**：描述步骤的编排与流转。确定性的、可静态分析的、可渲染为可视化视图的。
- **Agent/Skill（内层）**：在每个步骤内部执行。不确定的、可任意复杂的、但对引擎来说是黑盒。

引擎不需要图灵完备的编排语言，因为图灵完备的部分由 LLM 提供——Agent 在步骤内部可以调 LLM、做多轮推理、试错、换策略，但引擎只关心这个步骤最终输出了什么、花了多少资源、成功还是失败。

### 2.2 配置可被 Agent 生成，也可被人类阅读

DSL 有三个读者：Agent（生成者）、引擎（执行者）、人类（审查者）。语义模型以 JSON Schema 为规范，呈现可以有多个视图：Agent 生成 JSON，引擎校验 schema，人类看到渲染后的看板或流程图。如需人类手写配置，可提供 YAML 前端做转换，但规范以 JSON Schema 为准。

### 2.3 Pipeline 是 Workflow 的退化特例

传统 KB 领域的 Pipeline（线性、确定性、无人类介入）是本引擎的一个特例：当所有步骤都是 `autonomous` 类型、无条件分支、无 plan amendment 时，运行时行为与 Pipeline 完全相同。不需要两套机制。

### 2.4 双层架构：编排器管语义，调度器管执行

系统在运行时由两个独立组件协作：

**Workflow 编排器（Expr Tree Evaluator）**：持有整棵 Expr Tree，负责编排语义——哪些节点可以并行、branch 走哪条路、for_each 怎么展开、什么时候等人类确认。当某个节点的前置依赖都满足时，编排器先解析 executor 引用：`service::` / `http::` / `appservice::` / `operator::` 可由编排器侧 adapter 直接执行；解析为 FunctionObject 的节点则构造 ThunkObject 投递给调度器。结果返回后，编排器更新 Expr Tree 的状态，决定下一步推进什么。

**Thunk 调度器（Thunk Dispatcher）**：只做一件事——收到一个 ThunkObject，检查参数是否就绪（`check_param_is_ready`），就绪则找一个物理节点执行，执行完把结果写入 Named Object。调度器不知道 ThunkObject 来自哪棵 Expr Tree、不知道 ThunkObject 之间的依赖关系、不知道这个 Run 属于谁的什么业务。

两者之间的接口极其简单：

```
编排器 → 调度器：schedule_thunk(thunk_obj_id)
调度器 → 编排器：thunk.completed(thunk_obj_id, result) | thunk.failed(thunk_obj_id, error)
```

**分工边界**：

| 职责 | 归属 | 不管什么 |
|------|------|---------|
| 依赖关系管理、投递时机决策 | 编排器 | 不管在哪个节点执行 |
| 并行/串行/分支 策略 | 编排器 | 不管物理资源分配 |
| 人类交互（暂停、审核、回退） | 编排器 | 不管 ThunkObject 执行细节 |
| 参数就绪检查、节点选择、执行 | 调度器 | 不管 ThunkObject 之间的关系 |
| 结果写入 Named Object | 调度器 | 不管谁消费结果 |
| 全局 Memoization（cache） | Named Object 层 | 编排器投递前查，调度器无感 |

**关键性质**：两个团队可以完全独立迭代。调度器只认 ThunkObject 这一种类型，不管 Workflow DSL 怎么演进。编排器负责解析 executor 引用、调用编排器侧 adapter，或在 FunctionObject 路径上投递 ThunkObject 并接收结果，不管调度器是单机还是分布式。

### 2.5 DSL → Expr Tree → executor 定义 / ThunkObject：编译而非解析

DSL 的输入是 JSON（已结构化），不需要词法分析和语法解析。从 JSON 到 Expr Tree 是一个**编译器中端**的工作：

```
JSON DSL → serde 反序列化 → schema 校验 → 引用解析 → 依赖图构建 → 静态分析 → Expr Tree
```

Expr Tree 是引擎内部唯一的执行表示。`Apply` 节点中的 executor 引用可能是实际 executor 定义，也可能是 `/agent/`、`/skill/`、`/tool/` 语义链接。编排器运行前通过 registry 将语义链接展开为实际 executor 定义；其中只有 FunctionObject 路径会进一步实例化为 ThunkObject 并交给调度器。调度器只认 ThunkObject。

未来如果支持人类手写脚本语言、UI 拖拽流程图、或其他输入源，只需要为每种输入源写一个"→ Expr Tree"的编译后端。调度器和编排器的代码永远不需要改。

---

## 3. DSL 语义模型

### 3.1 Workflow Graph：统一的节点-边模型

Workflow 的执行结构是一个**有向图（Workflow Graph）**，图中有两类节点：

- **TaskNode**：对应一个 Step，是实际执行工作的节点。拥有 executor、input、output。
- **ControlNode**：对应一个流转控制结构（branch / parallel / for_each），不执行业务逻辑，只负责路由、展开或汇合。

两类节点共享同一个 ID 命名空间。在 DSL 配置中，TaskNode 定义在 `steps` 数组中，ControlNode 定义在 `nodes` 数组中。`edges` 定义节点之间的有向连接。

**所有节点（无论 Task 还是 Control）都可以作为 edge 的 source 或 target。** 这是本 DSL 与上一版的关键区别——不再有"flow block 既是描述又是节点"的歧义。

```json
{
  "schema_version": "0.2.0",
  "id": "kb-ingest-media-library",
  "name": "媒体素材库 KB 导入",
  "description": "扫描 NAS 素材库，分类处理并编入知识库",

  "trigger": { ... },
  "steps": [ ... ],
  "nodes": [ ... ],
  "edges": [ ... ],
  "guards": { ... }
}
```

**顶层字段说明**：

| 字段 | 必需 | 说明 |
|------|------|------|
| `schema_version` | 是 | DSL 版本号，用于兼容性校验 |
| `id` | 是 | 全局唯一标识 |
| `name` | 是 | 人类可读名称 |
| `description` | 否 | 人类可读描述 |
| `trigger` | 是 | 触发方式 |
| `steps` | 是 | TaskNode 列表（所有步骤定义） |
| `nodes` | 否 | ControlNode 列表（branch / parallel / for_each）。纯顺序 Workflow 可以没有 ControlNode |
| `edges` | 是 | 有向边列表，定义节点间的流转关系 |
| `guards` | 否 | 全局约束（预算、权限、超时） |
| `defs` | 否 | 可复用的 schema 片段（类似 JSON Schema `$defs`），用于避免重复定义 |

**Workflow Graph 的终止条件**：当一个 Run 中不存在任何处于 `running` 或 `waiting_human` 状态的节点、且不存在任何状态为 `ready` 的节点时，Run 进入终止状态（`completed` 或 `failed`，取决于是否有 `failed` 节点）。

### 3.2 Step / TaskNode（执行节点——唯一的业务执行单元）

每个 Step 是引擎调度的原子单位。引擎不关心 Step 内部发生了什么，只关心输入、输出、状态。

```json
{
  "id": "scan_source",
  "name": "扫描数据源",
  "executor": "/skill/fs-scanner",
  "type": "autonomous",
  "input": {
    "path": "/mnt/nas/media"
  },
  "input_schema": {
    "type": "object",
    "properties": {
      "path": { "type": "string" }
    },
    "required": ["path"]
  },
  "output_schema": {
    "type": "object",
    "properties": {
      "total_files": { "type": "integer" },
      "by_type": {
        "type": "object",
        "additionalProperties": { "type": "integer" }
      },
      "total_size_bytes": { "type": "integer" }
    },
    "required": ["total_files", "by_type", "total_size_bytes"]
  },
  "idempotent": true,
  "skippable": false,
  "guards": {
    "timeout": "30m",
    "max_cost_usdb": 0.01
  }
}
```

**字段说明**：

| 字段 | 必需 | 说明 |
|------|------|------|
| `id` | 是 | 节点唯一标识（与 ControlNode 共享命名空间，全局唯一） |
| `name` | 是 | 人类可读名称 |
| `executor` | 条件 | 执行者引用。实际 executor 定义使用 `namespace::name`（如 `service::aicc.helper.llm_chat` / `http::file-classifier.classify`）；语义链接使用路径形式（如 `/agent/mia` / `/skill/fs-scanner` / `/tool/image-normalizer`），运行前需通过 registry 展开到实际 executor 定义。`type` 为 `human_required` 时不需要 |
| `type` | 是 | 执行类型（见 3.3） |
| `input` | 否 | 输入数据，可包含 Reference（见 3.6） |
| `input_schema` | 否 | 输入的 JSON Schema 约束。当提供时，引擎在静态分析阶段校验上游 output_schema 与本 step input_schema 的类型兼容性 |
| `output_schema` | 是 | 输出的 JSON Schema 约束。引擎用于运行时校验，人类用于理解产出 |
| `subject_ref` | 条件 | 仅 `human_confirm` 类型使用。指向本次审查的对象（见 3.3.1） |
| `prompt` | 否 | 当 `type` 为 `human_confirm` 或 `human_required` 时，展示给人类的提示信息 |
| `idempotent` | 否 | 默认 `true`。声明此步骤是否幂等。影响恢复和回退策略（见 4.4, 4.6） |
| `skippable` | 否 | 默认 `true`。声明人类是否被允许跳过此步骤。不可跳过的步骤人类无法执行 skip 操作 |
| `output_mode` | 否 | 输出模式（见 3.2.1）。默认 `single`。声明此步骤的输出是单值还是集合/流 |
| `guards` | 否 | 步骤级约束，覆盖全局约束 |

**executor 引用语义**：

- `service::`、`http::`、`appservice::`、`operator::`、`func::` 这类 `namespace::name` 表达的是一个实际 executor 定义，已经能定位到 adapter 或 FunctionObject。
- `/agent/`、`/skill/`、`/tool/` 表达的是语义链接，描述“这一步需要什么能力”，不是最终执行定义。
- 编排器运行前应通过 executor registry 把语义链接展开为实际 executor 定义。这样大流程可以稳定引用 `/skill/fs-scanner`，而系统可以把它切换到 `service::...`、`http::...` 或后续 `func::...`。

#### 3.2.1 Output Mode（输出模式——一级 DSL 概念）

Step 的输出不总是单一 value。当一个 Step 产出一个集合（如扫描目录返回文件列表、生成计划返回 batch 列表），该集合的**寻址能力**直接决定了下游 for_each 能不能并行、能不能随机重试某个分片。这个信息不能藏在 executor 的私有实现里，必须作为 Step 的显式契约暴露给引擎。

三种输出模式：

| 模式 | 语义 | 调度含义 |
|------|------|----------|
| `single` | 一次求值得到一个完整结果 | 普通步骤，无特殊调度 |
| `finite_seekable` | 输出是有限集合，可按 index/range 随机访问任意元素 | 下游 for_each 可并行、可随机重试某个分片 |
| `finite_sequential` | 输出是有限集合，但只能顺序消费（第 n 个元素依赖第 n-1 个的状态） | 下游 for_each 只能串行、只能从 checkpoint 恢复 |

**DSL 声明**：

```json
{
  "id": "plan",
  "name": "生成处理计划",
  "executor": "/agent/mia",
  "type": "autonomous",
  "output_mode": "single",
  "output_schema": { "$ref": "#/defs/PlanOutput" }
}
```

```json
{
  "id": "scan_files",
  "name": "扫描文件列表",
  "executor": "/skill/fs-scanner",
  "type": "autonomous",
  "output_mode": "finite_seekable",
  "output_schema": {
    "type": "object",
    "properties": {
      "element_schema": {
        "type": "object",
        "properties": {
          "path": { "type": "string" },
          "size": { "type": "integer" },
          "type": { "type": "string" }
        }
      },
      "total_count": { "type": "integer" }
    }
  }
}
```

**设计理由**：

`output_mode` 和 `output_schema` 一起构成 Step 的输出契约。`output_schema` 描述"输出长什么样"，`output_mode` 描述"输出怎么消费"。前者用于类型校验，后者用于调度决策。

不引入 `open_stream`（无界流）。无界流会把终止性、预算、UI、静态分析全搞复杂，它更像"actor / service / subscription"，不属于 Workflow step 的语义。

**progress 与 output 的分离**：

对于 `single` 模式，progress 和 output 没有区别——步骤完成时一次性产出结果。

对于 `finite_seekable` 和 `finite_sequential` 模式，两者必须分开：

- **progress**：给 UI 看。"已扫描 12 万个文件中的 3 万个"。通过 `step.progress` 事件推送。
- **output**：给下游 Step 消费。"一个包含 12 万条文件记录的集合对象"。在步骤完成后，通过引擎的标准输出通道传递给下游。

引擎不会把 progress 事件当成 output 的一部分传递给下游。

**运行时状态**（由引擎追踪，不在 DSL 中声明）：

对于 stream 模式的步骤，引擎在运行时额外维护：

```json
{
  "produced_count": 12000,
  "total_count": 47000,
  "materialized_ranges": [[0, 11999]],
  "last_checkpoint": "ckpt-013",
  "resume_position": 12000
}
```

这些运行时状态作为 Run 持久化数据的一部分保存（见 4.5），用于崩溃恢复和 UI 展示。

### 3.3 Step Type（步骤类型——仅三种，仅关于决策权归属）

Step type 只描述"谁有权决定这一步的结果"，不涉及流转控制（流转控制由 ControlNode 负责）。

| 类型 | 决策权 | 引擎行为 |
|------|--------|----------|
| `autonomous` | Agent 决定 | 调用 executor，完成后自动流转。人类可随时中断 |
| `human_confirm` | 人类守门 | 向人类展示审查对象（subject），等待人类 approve / reject / modify |
| `human_required` | 人类执行 | 引擎发出通知，暂停等待人类完成输入 |

#### 3.3.1 `human_confirm` 的审查对象（subject）语义

`human_confirm` 步骤必须通过 `subject_ref` 明确指定人类审查的对象。`subject_ref` 是一个 Reference（见 3.6），指向某个前置步骤的输出。

人类操作的语义：

- **approve**：`subject_ref` 指向的对象原样通过，写入本步骤的 `output.final_subject`
- **modify**：人类修改后的版本写入 `output.final_subject`
- **reject**：`output.final_subject` 为空，`output.decision` 为 `"rejected"`

本步骤的 `output_schema` 必须包含 `final_subject` 字段（类型与 `subject_ref` 指向的 schema 一致）和 `decision` 字段。后续步骤应始终引用 `${review_step.output.final_subject}` 而非直接引用被审查步骤的输出，以确保数据流中使用的永远是"人类确认后的版本"。

```json
{
  "id": "review_plan",
  "name": "审核处理计划",
  "type": "human_confirm",
  "subject_ref": "${plan.output}",
  "prompt": "请审核 Mia 生成的素材库处理计划。",
  "output_schema": {
    "type": "object",
    "properties": {
      "decision": {
        "type": "string",
        "enum": ["approved", "rejected", "need_revision"]
      },
      "final_subject": { "$ref": "#/defs/PlanOutput" },
      "feedback": { "type": "string" }
    },
    "required": ["decision", "final_subject"]
  }
}
```

### 3.4 ControlNode（控制节点——三种，仅关于流转路由）

ControlNode 不执行业务逻辑，只负责路由、展开或汇合。每个 ControlNode 有唯一 `id`，与 TaskNode 共享命名空间，可以作为 edge 的 source 或 target。

#### 3.4.1 branch（分支——必须枚举）

```json
{
  "id": "plan_review_branch",
  "type": "branch",
  "on": "${review_plan.output.decision}",
  "paths": {
    "approved": "parallel_process",
    "rejected": "revise_plan",
    "need_revision": "revise_plan"
  },
  "max_iterations": 3
}
```

**关键约束**：

- **分支必须穷举**：`paths` 中必须覆盖 `on` 引用的 output_schema 中该字段的所有 `enum` 值。引擎在加载配置时校验。
- **不允许 fallthrough**：没有 `default` 或 `else`。如果运行时出现未覆盖的值，引擎报错并暂停等待人类处理。
- **`max_iterations`**：当分支形成回路时（如 rejected → revise → review → 再次 branch），此字段限制最大回路次数。达到上限后引擎暂停，交人类决定。

branch 节点的输入来自 edge（上游节点的完成触发它），它本身不持有输出——它只读取 `on` 引用的值并路由到对应的 target 节点。

#### 3.4.2 parallel（并行）

```json
{
  "id": "parallel_process",
  "type": "parallel",
  "branches": ["process_videos", "process_images", "process_docs"],
  "join": "all"
}
```

| `join` 值 | 语义 |
|-----------|------|
| `all` | 所有分支完成后继续 |
| `any` | 任一分支完成后继续，其余取消 |
| `n_of_m` | N 个分支完成后继续（需额外指定 `n`） |

每个并行分支独立执行、独立失败。

**输出合并规则**：parallel 节点汇合后产生的输出是一个 object，**以分支 TaskNode 的 id 为 key**：

```json
{
  "process_videos": { "processed": 5000, "failed": 3, "quality_score": 0.92 },
  "process_images": { "processed": 12000, "failed": 15, "quality_score": 0.87 },
  "process_docs": { "processed": 800, "failed": 0, "quality_score": 0.95 }
}
```

后续步骤引用：`${parallel_process.output.process_videos.processed}`。严禁扁平合并（字段名冲突会导致不可审计的数据覆盖）。

#### 3.4.3 for_each（有界迭代——由上游 output_mode 决定调度策略）

for_each 对上游步骤产出的集合中的每个元素执行一组步骤。它的调度策略**不由自身决定，而由上游输出的 `output_mode` 决定**。

```json
{
  "id": "batch_ingest",
  "type": "for_each",
  "items": "${scan_files.output}",
  "steps": ["ingest_batch", "validate_batch"],
  "max_items": 1000,
  "concurrency": 5
}
```

**与 output_mode 的关系**：

| 上游 output_mode | for_each 行为 | concurrency 是否生效 | 重试粒度 |
|-----------------|--------------|---------------------|---------|
| `single` | **静态分析报错**：不能对单值做 for_each | — | — |
| `finite_seekable` | 可并行、可随机分片 | 是，按声明的 concurrency 并行 | 可以只重试第 n 个元素 |
| `finite_sequential` | 只能串行顺序推进 | **忽略**，强制 concurrency=1 | 只能从最后一个 checkpoint 恢复 |

如果 for_each 声明了 `concurrency > 1` 但上游输出是 `finite_sequential`，**引擎在静态分析阶段发出警告**并自动降级 concurrency 为 1。不报错、不阻断，但在计划视图中明确标注"已降级为串行"。

**关键约束**：

- **`items` 必须引用前置步骤的输出**：在该步骤完成前，for_each 无法展开；完成后，items 数量确定，引擎可以展开并渲染完整视图。
- **`max_items`**：硬上限。如果 items 数量超过此值，引擎报错暂停。防止 Agent 生成的计划意外产生海量迭代。
- **`concurrency`**：期望的最大并行度。默认为 1。实际并行度受上游 output_mode 约束。

**当前实现**：`steps` 只能有一个步骤（body 是一个 Apply）。body 绑定 Native 函数时每个分片是一个 Thunk，参数是 body 的输入加 `_item`、`_index`；body 是 `service::` 等直执行 executor 时分片在编排器里、Run 的锁外直接调用（`pending_calls`），对象 item 合并进输入、不加 `_item` / `_index`，幂等的 body 先查 adapter 步骤缓存（见 [executor list.md](executor%20list.md) §`service::`）。

**实例化 ID 规则**：for_each 内部步骤在运行时实例化为 `{step_id}[{index}]`，例如 `ingest_batch[0]`、`ingest_batch[1]`。index 从 0 开始，对应 items 集合的下标。

**输出形状**：for_each 节点的整体输出是一个数组，按 items 顺序排列，每个元素是该轮迭代中最后一个步骤的输出：

```json
[
  { "status": "ok", "records_ingested": 1200 },
  { "status": "ok", "records_ingested": 980 },
  ...
]
```

**引用约束**：DSL 的 Reference 不支持按索引引用单个迭代的输出（因为索引在运行前未知）。如果后续步骤需要聚合 for_each 的结果（如统计总数、筛选失败项），**必须在 for_each 之后接一个聚合 Step**，由 Skill 完成聚合逻辑。后续步骤引用聚合 Step 的输出，而非直接引用 for_each。

**Checkpoint 语义**（仅 finite_sequential 场景）：

当 for_each 消费 finite_sequential 输出时，引擎在每个元素完成后持久化一个 checkpoint（当前 index + 该元素的输出）。崩溃恢复时，引擎从最后一个 checkpoint 的下一个元素开始继续，不重新执行已完成的元素。

当 for_each 消费 finite_seekable 输出时，不需要 checkpoint——每个元素独立，失败的元素直接重试，不影响其他元素。

### 3.5 Edges（有向边——节点间的连接）

边是 Workflow Graph 中节点之间的显式连接。

```json
{
  "edges": [
    { "from": "scan", "to": "plan" },
    { "from": "plan", "to": "review_plan" },
    { "from": "review_plan", "to": "plan_review_branch" },
    { "from": "revise_plan", "to": "review_plan" },
    { "from": "parallel_process", "to": "quality_report" },
    { "from": "quality_report", "to": "human_qa" },
    { "from": "human_qa", "to": "qa_branch" },
    { "from": "build_index", "to": null }
  ]
}
```

- `from` 和 `to` 必须是合法的 TaskNode 或 ControlNode 的 id。
- `to: null` 表示终止边（该节点完成后 Workflow 可能结束）。
- branch 节点的 `paths` 值隐式定义了从 branch 到各 target 的条件边，**不需要**在 edges 中重复声明。
- parallel 节点的 `branches` 隐式定义了从 parallel 到各分支 TaskNode 的边，**不需要**在 edges 中重复声明。汇合边（分支 → parallel 节点的"完成"）由引擎根据 `join` 策略自动管理。

**设计理由**：将 edges 从嵌套的 flow block 中解耦为独立的顶层列表，使得 Workflow Graph 的拓扑结构一目了然，静态分析（可达性、终止性、循环检测）直接在 edge list 上做图算法即可。

### 3.6 Reference（数据引用——只读不算）

步骤之间传递数据的唯一方式。

**表面语法**（用于 JSON 配置中的字符串值）：

```
${node_id.output}                  -- 引用整个输出对象
${node_id.output.field}            -- 引用输出的一级字段
${node_id.output.field.sub_field}  -- 引用输出的嵌套字段
```

**正规文法**：

```
Reference     = "${" NodeRef "}"
NodeRef       = node_id "." "output" FieldPath?
FieldPath     = ("." field_name)+
node_id       = [a-z][a-z0-9_]*
field_name    = [a-zA-Z][a-zA-Z0-9_]*
```

**引擎内部表示**（解析后的结构体，用于静态分析）：

```json
{ "$ref": { "node": "scan", "io": "output", "path": "" } }
{ "$ref": { "node": "scan", "io": "output", "path": "total_files" } }
{ "$ref": { "node": "scan", "io": "output", "path": "by_type.video" } }
```

**强制约束**：

- **不允许表达式求值**：没有 `${a.output.count + 1}` 或 `${a.output.name.toUpperCase()}`。
- **不允许函数调用**：没有 `${format(a.output.date)}`。
- **不允许字符串拼接**：没有 `${"prefix_" + a.output.id}`。
- Reference 就是一个指针，指向某个节点输出的某个字段，引擎做字段级的取值传递。

如果需要数据转换（格式化、筛选、聚合、拼接），那是一个独立的 Step，由 Skill 执行。

**设计理由**：数据引用只读不算，保证引擎可以在运行前分析出完整的数据依赖图——谁依赖谁的输出、哪些步骤可以并行、类型是否兼容。

### 3.7 Guard（约束与门控）

附加在 Step 或 Workflow 上的约束条件。让人类在审查计划时就能看到风险边界，不需要读懂每一步的逻辑就能做风险判断。

```json
{
  "guards": {
    "budget": {
      "max_tokens": 100000,
      "max_cost_usdb": 0.5,
      "max_duration": "2h"
    },
    "permissions": ["fs.read", "fs.write", "network.feishu", "kb.write"],
    "retry": {
      "max_attempts": 3,
      "backoff": "exponential",
      "fallback": "human"
    }
  }
}
```

| 约束类型 | 说明 |
|----------|------|
| `budget.max_tokens` | Token 消耗上限 |
| `budget.max_cost_usdb` | 费用上限（USDB） |
| `budget.max_duration` | 时间上限 |
| `permissions` | 该步骤/Workflow 需要的权限声明 |
| `retry.max_attempts` | 失败重试次数 |
| `retry.backoff` | 重试策略（`fixed` / `exponential`） |
| `retry.fallback` | 重试耗尽后的行为（`human` = 暂停交人处理 / `abort` = 终止） |

**预算耗尽语义**：当某一步或全局预算耗尽时，引擎暂停整个 Workflow，通知人类。人类可以追加预算并继续，或终止。**绝不允许超预算静默继续执行。**

### 3.8 Amendment（计划修改——运行时协议）

Amendment 不是 DSL 语法的一部分，而是引擎提供的运行时协议。Agent 在执行某一步时，可以向引擎提交 plan amendment。

```json
{
  "type": "amendment",
  "submitted_by": "agent/mia",
  "submitted_at_step": "generate_plan",
  "operations": [
    {
      "op": "insert_after",
      "after_node": "validate_batch",
      "new_steps": [
        {
          "id": "dedup_check",
          "name": "重复数据检测",
          "executor": "/skill/dedup-detector",
          "type": "autonomous",
          "output_schema": {
            "type": "object",
            "properties": {
              "duplicates_found": { "type": "integer" },
              "duplicates_removed": { "type": "integer" }
            }
          }
        }
      ],
      "new_edges": [
        { "from": "dedup_check", "to": "next_step_id" }
      ]
    }
  ],
  "reason": "扫描发现数据源中重复率超过 30%，建议在验证后增加去重步骤",
  "approval_required": true
}
```

**Amendment 操作类型**：

| 操作 | 说明 |
|------|------|
| `insert_after` | 在指定节点后插入新节点和边 |
| `insert_before` | 在指定节点前插入新节点和边 |
| `replace` | 替换指定节点（仅限未执行的节点） |
| `remove` | 删除指定节点（仅限未执行的节点） |

**关键约束**：

- Amendment 中新增的节点和边必须符合 DSL schema（引擎校验），且修改后的 Workflow Graph 必须通过完整的静态分析（见第 6 节）。
- 不能修改已完成的节点（历史不可篡改）。
- 每次 Amendment 生成一个新的 plan version，引擎保留完整版本历史。
- `approval_required`：是否需要人类审批。Workflow 可在全局 guards 中设置默认策略（如 `amendment_auto_approve: false`）。

### 3.9 可复用定义（defs）

Workflow 配置中可包含 `defs` 字段，用于定义可复用的 schema 片段，避免重复定义。语义与 JSON Schema 的 `$defs` 一致。

```json
{
  "defs": {
    "PlanOutput": {
      "type": "object",
      "properties": {
        "strategy_summary": { "type": "string" },
        "video_batches": { "type": "array" },
        "image_batches": { "type": "array" },
        "doc_batches": { "type": "array" },
        "estimated_tokens": { "type": "integer" },
        "estimated_duration": { "type": "string" }
      },
      "required": ["strategy_summary", "video_batches", "image_batches", "doc_batches"]
    }
  }
}
```

步骤的 `output_schema` 或 `input_schema` 中可使用 `{ "$ref": "#/defs/PlanOutput" }` 引用。

### 3.10 Expr Tree（DSL 编译后的内部表示）

Expr Tree 是 DSL JSON 经过静态分析后生成的内部执行表示。它是编排器唯一认识的数据结构，也是整个系统中"所有上游输入源"和"所有下游执行基础设施"之间的唯一契约。

**核心约束：不图灵完备，可在不执行的情况下静态展开为有限图。**

```rust
/// FunctionObject 的内容寻址标识；只有走 Thunk 调度路径时才需要
pub struct FunId(pub [u8; 32]);

/// DSL 中的 executor 引用。
/// Actual 指向实际 executor 定义，如 service::aicc.helper.llm_chat / http::x.y / func::<objid>。
/// SemanticPath 是可展开的语义链接，如 /agent/mia / /skill/fs-scanner。
pub enum ExecutorRef {
    Actual(String),
    SemanticPath(String),
}

/// 对另一个节点输出的只读引用
pub struct Ref {
    pub node_id: String,
    pub field_path: Vec<String>,  // e.g. ["final_subject", "video_batches"]
}

/// 表达式树节点
pub enum Expr {
    /// 字面值（常量输入）
    Literal(serde_json::Value),

    /// 引用另一个节点的输出（只读，不可计算）
    Reference(Ref),

    /// executor(params) → result
    /// 对应 DSL 的 autonomous Step
    Apply {
        executor: ExecutorRef,
        /// 当 executor 被解析为 FunctionObject 时填写；
        /// 一期直接 service/http/appservice 调用时可以为空。
        fun_id: Option<FunId>,
        params: HashMap<String, Expr>,
        output_mode: OutputMode,
        idempotent: bool,
        guards: Guards,
    },

    /// 枚举分支：match expr.field { cases }
    /// 对应 DSL 的 branch ControlNode
    Match {
        on: Box<Expr>,
        field: String,
        cases: HashMap<String, Box<Expr>>,
        max_iterations: u32,
    },

    /// 并行求值
    /// 对应 DSL 的 parallel ControlNode
    Par {
        branches: HashMap<String, Box<Expr>>,
        join: JoinStrategy,
    },

    /// 映射：对集合每个元素应用函数
    /// 对应 DSL 的 for_each ControlNode
    Map {
        collection: Box<Expr>,
        body: Box<Expr>,
        max_items: u32,
        concurrency: u32,
    },

    /// 等待人类输入
    /// 对应 DSL 的 human_confirm / human_required Step
    Await {
        subject: Box<Expr>,
        prompt: String,
        output_schema: serde_json::Value,
    },
}

pub enum OutputMode { Single, FiniteSeekable, FiniteSequential }
pub enum JoinStrategy { All, Any, NOfM(u32) }
```

**DSL 到 Expr Tree 的映射关系**：

| DSL 概念 | Expr Tree 节点 | 说明 |
|----------|---------------|------|
| `autonomous` Step | `Apply` | 保留 executor 引用；若是 `/agent/`、`/skill/`、`/tool/` 语义链接，则先通过 registry 展开为实际 executor 定义；params 从 input 中的 Reference 解析 |
| `human_confirm` Step | `Await` | subject 从 subject_ref 解析 |
| branch ControlNode | `Match` | on 引用上游输出，cases 穷举分支 |
| parallel ControlNode | `Par` | branches 是并行子表达式 |
| for_each ControlNode | `Map` | collection 引用上游集合输出，body 是每个元素的子表达式 |
| Reference `${a.output.x}` | `Reference(Ref)` | 只读指针，在编排器 resolve 时替换为实际值 |
| 常量输入 | `Literal` | 不依赖任何节点的固定值 |

**Expr Tree 不包含的内容**：node 名称、人类可读描述、UI 渲染信息——这些留在 DSL 层，编排器在生成事件时从 DSL 原始配置中查找。

### 3.11 FunctionObject 与 ThunkObject（调度器原语）

FunctionObject 是 executor 的定义对象；ThunkObject 是一次具体执行对象。两者关系是：

```text
FunctionObject + params = ThunkObject
```

定义层使用 FunctionObject，回答“这个 executor 是什么、怎么运行、需要什么资源、参数和结果是什么”。执行层使用 ThunkObject，回答“这一次用这组参数执行哪个 FunctionObject”。

Thunk Object 是编排器投递给调度器的最小执行单元。它是 Expr Tree 的一个 `Apply` 节点在投递时的**具体化形式**——executor 已解析到 FunctionObject，所有 Reference 已被解析为实际值，所有编排语义（依赖、分支、并行）已被编排器处理完毕。

**调度器只认识 Thunk Object，不认识 Expr Tree、DSL、Workflow、Run。**

2026-11-05 起对象 hash 只覆盖决定结果的字段（[notepads/llm-media-pipeline-workflow-todo.md](../../notepads/llm-media-pipeline-workflow-todo.md) P9，类型在 `src/kernel/buckyos-api/src/thunk_object.rs`）：

```json
{
  "fun_id": "func:<hex>",
  "params": {
    "content_id": "<chunk 或 chunklist ID>",
    "dpi": 144,
    "max_long_edge": 2048,
    "page_range": [1, 2, 3]
  }
}
```

`thunk_obj_id = thunk:<sha256(JCS(ThunkObject))>` 由 `ThunkObject::calc_obj_id` 生成；相同函数 + 规范化参数跨 Run、跨重试得到同一 ID。run_id / node_id / attempt 不再放进 ThunkObject，而是一次执行的 run meta：

```json
{
  "execution_id": "<run_id>/<node_id>/<attempt>",
  "thunk_obj_id": "thunk:<hex>",
  "run_id": "run-abc-123",
  "node_id": "process_videos[37]",
  "attempt": 1,
  "execution_epoch": 3,
  "source_obj_id": "cyfile:<hex>",
  "requested_by": "<user_id/app_id>",
  "deadline_at": 1762300000,
  "registration": { "name": "media.render_pdf_pages", "version": "1", "fun_id": "func:<hex>", "timeout": 600, "requirements": { "cmd/pdftoppm": 0 } },
  "fingerprint": { "cmd/pdftoppm": "24.02.0" },
  "cache_key": "<hex>"
}
```

**字段说明**：

| 字段 | 说明 |
|------|------|
| `fun_id` | 要执行的 FunctionObject 的内容寻址标识（`func:<hex>`，由 `func_type` / `content` / `is_pure` / `params_type` / `params_schema` / `result_type` / `result_schema` 决定） |
| `params` | 已内联的规范化参数；对象引用以 ID 字符串出现，`FunctionObject.params_type` 标出哪些是 `ObjId` / `CheckByRunner` 引用 |
| `execution_id` | 回执、pending 表、Thunk Task、取消的关联键；for_each 分片的 `node_id` 已含下标 |
| `registration` | `FunctionRegistration` 快照：`name@version`、`timeout`（秒）、`requirements`、`best_run_weight`、`affinity_type`。不进 hash，决定能否 / 在哪运行，不决定结果 |
| `fingerprint` / `cache_key` | 该函数依赖的工具版本；`step_cache_key = hash(thunk_obj_id, fingerprint)`，只有 `step.idempotent && function.is_pure` 时才有 |

幂等与纯度分开：`idempotent` 是 Step 的重试安全声明，`is_pure` 是 FunctionObject 的结果可复用声明；缓存读写要求两者都成立（`capabilities` 幂等但非 pure，永不缓存）。

**参数类型与 check_param_is_ready**：

`FunctionObject.params_type` 按参数名声明 `Fixed` / `ObjId` / `CheckByRunner`。调度器 / runner 收到 ThunkObject 后只做防御性校验：`params_schema` 校验，`ObjId` / `CheckByRunner` 引用的内容必须可读（LocalThunkRunner 按 `content_id` 查 Named Store；scheduler 的 `check_param_is_ready` 查 Named Object 存在性）。

| type | 语义 | 典型场景 |
|------|------|---------|
| `CheckByRunner(kind)` | 对象引用，由 runner 在执行时按 `kind`（如 `file_content`）检查并读取 | 媒体函数的 `content_id` |
| `Fixed(type)` | 已内联的普通值 | 编排器已完成 Reference 解析 |
| `ObjId(type)` | Named Object 引用，投递前检查存在 | 大型中间结果通过引用传递 |

**设计理由**：调度器的 check 是纯同步的（或最多一次 Named Store 存在性查询）。不阻塞、不等待、不回调。编排器在投递前已确认依赖满足，调度器的检查只是防御性校验。

**Thunk 的执行结果**：

调度器执行完成后，将结果写入 Named Object：

```json
{
  "execution_id": "run-abc-123/render_pdf_pages/1",
  "thunk_obj_id": "thunk:<hex>",
  "status": "success | failed | cancelled",
  "result_obj_id": "wfresult:<hex>",
  "result": { "pages": [ … ] },
  "error": { "code": "tools_missing", "message": "…", "details": { "tools_missing": ["pdftoppm"] }, "retryable": false },
  "metrics": { "duration_ms": 3400, "queued_ms": 12, "lane": "pdf" },
  "fingerprint": { "cmd/pdftoppm": "24.02.0" },
  "artifact_refs": ["cyfile:<hex>"],
  "cacheable": true
}
```

编排器通过 `execution_id` 关联回 Run 中的 pending 执行；不在 pending 表里的（重复、迟到、终态后）回执被拒绝。`metrics` 只写 run meta，不进结果对象和缓存；`cacheable: false`（被预算截断、含可重试条目错误的 partial）的结果可交付但不写缓存。

**调度器的核心循环**：

```python
def schedule_thunk(thunk_obj_id, shard_range=None):
    thunk = get_from_named_store(thunk_obj_id)

    if not check_param_is_ready(thunk):
        reject(thunk_obj_id, reason="params_not_ready")
        return

    # cache 由编排器在投递前查（step.idempotent && function.is_pure）；
    # 调度器 / runner 不再自行查 cache

    # 选择执行节点并分发
    executor_node = find_best_node(thunk.resource_requirements)
    dispatch_to_node(executor_node, thunk_obj_id)
```

---

## 4. 引擎运行时

### 4.1 Run（一次具体执行）

一个 Workflow 配置的一次具体执行称为一个 Run。

```
Run 状态机：

created → running → waiting_human → running → ... → completed
                 ↘ failed → (retry | human_intervene | abort)
                 ↘ paused → (resume | abort)
                 ↘ budget_exhausted → (top_up | abort)
```

Run 在生命周期中可以在 `running` 和 `waiting_human` 之间反复切换。这就是 "Loop" 的体现。

**终止条件**：当 Workflow Graph 中不存在任何处于 `running`、`waiting_human` 或 `ready` 状态的节点时，Run 进入终止状态。若所有"可达终止边"上的节点均为 `completed`，则 Run 状态为 `completed`；否则为 `failed`。

### 4.2 Step 执行状态

每个 TaskNode 在一个 Run 中有独立的状态：

```
pending → ready → running → completed
                         ↘ failed → (retrying → running | waiting_human | aborted)
                         ↘ waiting_human → (completed | running)
                         ↘ skipped
```

| 状态 | 说明 |
|------|------|
| `pending` | 前置依赖未满足，尚不可执行 |
| `ready` | 前置依赖已满足，等待引擎调度 |
| `running` | 正在执行 |
| `completed` | 执行完成，输出已通过 output_schema 校验 |
| `failed` | 执行失败 |
| `retrying` | 失败后重试中 |
| `waiting_human` | 等待人类输入/确认 |
| `skipped` | 被人类跳过（仅限 `skippable: true` 的步骤） |
| `aborted` | 被人类或引擎终止 |

### 4.3 Skip 的输出语义

当人类跳过一个步骤时：

- 步骤状态变为 `skipped`。
- 步骤输出为 `null`。
- **`skippable` 约束**：只有声明了 `skippable: true`（默认）的步骤允许被跳过。关键步骤应设为 `skippable: false`。
- **下游兼容性要求**：如果一个步骤可能被跳过（`skippable: true`），任何引用该步骤输出的下游步骤的 `input_schema`（如果提供了）必须能接受 `null` 值。引擎在静态分析阶段检查此兼容性。如果没有提供 `input_schema`，引擎发出警告但不阻断。

### 4.4 人类介入机制

人类介入不是"一个特殊节点"，而是贯穿整个执行过程的能力。

#### 4.4.1 三种介入时机

| 时机 | 触发方 | 说明 |
|------|--------|------|
| 预设介入点 | Workflow 配置 | 步骤 type 为 `human_confirm` 或 `human_required` |
| Agent 请求介入 | Agent | Agent 执行中发现自己不确定/超出能力，通过引擎 API 请求暂停 |
| 人类主动介入 | 人类 | 人类在观察视图中随时可以暂停任何正在执行的步骤 |

#### 4.4.2 人类操作及其对状态的影响

| 操作 | 适用状态 | 对当前步骤的影响 | 对数据的影响 | 对后续步骤的影响 |
|------|----------|-----------------|-------------|-----------------|
| `approve` | `waiting_human` | → `completed` | `output.final_subject` = subject 原值 | 后续步骤变为 `ready` |
| `reject` | `waiting_human` | → `completed` | `output.decision` = `"rejected"`，`output.final_subject` = `null` | 触发 branch 的 rejected 路径 |
| `modify` | `waiting_human` | → `completed` | `output.final_subject` = 人类修改后的版本 | 后续步骤变为 `ready` |
| `retry` | `waiting_human` / `failed` | → `running`（attempt +1） | 清除当前输出，重新执行 | 后续步骤保持 `pending` |
| `skip` | `waiting_human` / `ready` | → `skipped` | output = `null` | 后续步骤变为 `ready`（需处理 null 输入） |
| `rollback` | 任意 | 目标步骤及之后所有步骤 → `pending`，输出清除 | 见 4.6 回退规则 | 全部重置为 `pending` |
| `take_over` | `running` / `waiting_human` | type 临时变为 `human_required` | 人类提供输出 | 正常流转 |
| `abort` | 任意 | 当前步骤 → `aborted` | 保留已有输出（用于审计） | 全部 → `aborted` |
| `amend_plan` | 任意 | 不影响当前步骤 | 不影响 | 后续未执行步骤按 Amendment 修改 |
| `top_up_budget` | `budget_exhausted` | 恢复 → 之前状态 | 不影响 | 不影响 |

#### 4.4.3 通知与交互通道

引擎本身不实现 UI 或消息推送。引擎通过事件系统（见 4.8）输出结构化的"人类行动请求"，由外部适配层路由到具体通道：

- OpenDAN 对话界面
- 飞书/钉钉/微信机器人
- Web 看板
- 邮件
- 移动端推送

### 4.5 持久化要求

每个 Run 必须持久化的最小状态集：

| 数据 | 说明 |
|------|------|
| Workflow 配置快照 | 含所有 Amendment 版本历史 |
| 每个 Node 的当前状态 | 上表中的状态枚举值 |
| 每个 Step 的输入和输出 | 用于回退重做和审计 |
| 人类介入记录 | 谁、什么时候、做了什么操作、附带什么理由 |
| 资源消耗记录 | 每个 Step 的 token 用量、耗时、费用 |
| 副作用回执 | 副作用型步骤返回的 `side_effect_receipt`（见 4.7） |
| Stream 运行时状态 | 对 `output_mode` 为 stream 的步骤：produced_count、total_count、materialized_ranges、last_checkpoint、resume_position |
| 事件日志 | 所有状态变迁的完整时序记录 |

**恢复语义**：引擎进程重启后，必须能从持久化状态恢复所有 Running 状态的 Run，从最后一个已知状态点继续执行。对于 `idempotent: false` 的步骤，恢复时引擎不自动重新执行，而是标记为 `waiting_human`，由人类决定是否重做。

### 4.6 回退（Rollback）规则

回退是高风险操作，尤其涉及已产生副作用的步骤时。引擎采用以下规则：

**规则 1：回退范围**。rollback 指定一个 target_step_id，该步骤及其在 Workflow Graph 中所有可达的后续步骤的状态重置为 `pending`，输出清除。

**规则 2：副作用保护**。如果回退范围内存在 `idempotent: false` 且状态为 `completed` 的步骤，引擎**不允许自动回退穿越该步骤**。引擎暂停回退操作，进入 `waiting_human`，向人类展示：哪些副作用步骤会被重做、它们的 `side_effect_receipt` 是什么（如消息 ID、文件 hash、交易号），由人类明确确认后才继续回退。

**规则 3：回退不删除历史**。回退操作本身作为一个事件记录在事件日志中，包含：回退发起人、目标步骤、被重置的步骤列表、被重置步骤的原始输出快照。历史不可篡改，只是"从某个点重新开始"。

### 4.7 编排器与调度器的交互协议

编排器（Workflow Engine）只有在某个 `Apply` 的实际 executor 定义解析为 `func::...` / FunctionObject 时，才通过 ThunkObject（见 3.11）与调度器交互。`service::`、`http::`、`appservice::`、`operator::` 这类编排器侧 adapter 可以直接执行并回填结果，不进入 Thunk 调度路径。

#### 4.7.1 投递流程（编排器 → 调度器）

当编排器判断某个 `Apply` 节点的所有依赖已满足，且该节点的 executor 已解析到 FunctionObject 时：

1. **解析 Reference**：将 Expr Tree 节点的 `params` 中所有 `Reference` 替换为实际值（从 `node_outputs` 中取，`${trigger.output.*}` 来自服务端解析的运行输入）。
2. **解析 FunctionObject**：编译期已把 `/tool/<name>@<version>` / `func::<obj_id>` 绑定为 `fun_id`；运行时从 FunctionRegistry 取 FunctionObject 与 FunctionRegistration。
3. **构造 Thunk Object**：`ThunkObject { fun_id, params }`，`thunk_obj_id = calc_obj_id()`；规范化 JSON 写入 Named Store。
4. **查 Cache**（仅 `step.idempotent && function.is_pure`）：`step_cache_key = hash(thunk_obj_id, 函数当前指纹)` 查缓存索引；命中且结果对象按 ID 验证、全部 `artifact_refs` 可用且未过期，则 `step.completed{source: cache}`，不投递；否则删索引重算。
5. **构造 ThunkExecution**：`execution_id`、epoch、请求者、deadline（Run / Step / Function 最早者）、registration 快照、fingerprint、cache_key；写 pending 表、创建 Thunk Task。
6. **投递**：`schedule_thunk(execution, thunk)` 只做有界入队，不在 Run 锁内等待槽或执行；投递失败即该 attempt 失败。

#### 4.7.2 结果接收（调度器 → 编排器）

runner 执行完成后发回 `ThunkExecutionResult`。编排器通过 `execution_id` 关联 pending 执行，更新状态；成功且 `cacheable` 时写缓存索引；失败按 Step retry / fallback 处理，结构化错误落 `node_errors` 与 Task。

错误 `{code, message, details, retryable}` 的 code（`buckyos_api::error_codes`）：

| code | 含义 | 编排器的处理 |
|------|------|-------------|
| `tools_missing` | 基线工具缺失（details 列出缺项与搜索路径） | 部署缺陷；不重试 |
| `timeout` / `cancelled` / `interrupted` | 期限到、被取消、服务重启中断 | cancelled 不重试；media 定义 `max_attempts=1` 直接 Failed |
| `environment_changed` | 排队期间工具环境改变（retryable） | 新请求以新环境 revision 重建 |
| `resource_limit` / `input_unavailable` / `invalid_params` / `invalid_result` | 超限、输入不可读、参数 / 结果 schema 不符 | 按 retry 策略；结果未通过 schema 不进入成功结果或缓存 |
| `tool_failed` / `function_not_found` / `queue_full` / `internal` | 外部命令失败（`tool` / `exit_code` / `stderr_tail`）、函数未注册、队列满（retryable）、内部错误 | 按 retry 策略 |

#### 4.7.3 取消协议

编排器可以向调度器发送 `cancel_thunk(execution_id)` 请求（parallel join:any 某分支已完成、人类 abort、`cancel_run`、Run deadline、agent `submit_step_output`）。runner 尽力取消（LocalThunkRunner 置取消标志、kill 并 wait 外部进程、清理临时目录），但不保证。编排器已把该 execution 从 pending 表移除，迟到的成功结果按 `stale_thunk_result` 忽略，不复活 Run、不写缓存。

### 4.8 编排器主循环（run_workflow_expr）

编排器的核心是一个事件驱动的主循环：扫描可推进节点 → 按 Expr 节点类型分发 → 等待外部事件 → 更新状态 → 持久化 → 下一轮。

**只有解析到 FunctionObject 的 `Apply` 节点会产生 ThunkObject 并投递给调度器。** `service::` / `http::` / `appservice::` / `operator::` 这类 `Apply` 可以由编排器侧 adapter 直接执行。`Match`、`Par`、`Map` 是纯编排逻辑，在编排器内部就地处理。`Await` 是人类交互，编排器自己管理暂停和恢复。

```python
def run_workflow_expr(expr_tree, run_id):
    # ======== 初始化 ========
    nodes = extract_nodes(expr_tree)
    edges = extract_edges(expr_tree)
    node_states = {n.id: "pending" for n in nodes}
    node_outputs = {}

    persist_run_state(run_id, node_states, node_outputs)
    emit_event("run.started", run_id)

    # ======== 主循环 ========
    while True:

        # ---- 阶段 1：发现可推进节点 ----
        actionable = []
        for node in nodes:
            if node_states[node.id] != "pending":
                continue
            upstream_ids = get_upstream_ids(node.id, edges)
            if all(node_states[dep] == "completed" for dep in upstream_ids):
                actionable.append(node)

        # ---- 阶段 2：终止判断 ----
        running = count_by_state(node_states, "running")
        waiting = count_by_state(node_states, "waiting_human")
        if not actionable and running == 0 and waiting == 0:
            if all(s == "completed" for s in node_states.values()):
                emit_event("run.completed", run_id)
            else:
                emit_event("run.failed", run_id)
            break

        # ---- 阶段 3：按节点类型分发 ----
        for node in actionable:
            resolved_input = resolve_references(node.input, node_outputs)

            match node:

                case Apply(executor, fun_id, params, output_mode, idempotent, guards):
                    actual_executor = resolve_executor_ref(executor)

                    # service:: / http:: / appservice:: / operator:: 直接由编排器侧 adapter 执行
                    if is_orchestrator_side_executor(actual_executor):
                        result = call_executor_adapter(actual_executor, resolved_input)
                        node_states[node.id] = "completed"
                        node_outputs[node.id] = result
                        emit_event("step.completed", node.id, source="adapter")
                        continue

                    # 只有 FunctionObject 路径会继续构造 ThunkObject（run_id / node_id / attempt 进 ThunkExecution，不进 ThunkObject）
                    function_object = resolve_function_object(actual_executor)
                    fun_id = function_object.fun_id

                    # 幂等节点先查 cache
                    if idempotent:
                        cached = lookup_named_object(fun_id, hash(resolved_input))
                        if cached is not None:
                            node_states[node.id] = "completed"
                            node_outputs[node.id] = cached
                            emit_event("step.completed", node.id, source="cache")
                            continue

                    # FunctionObject + params = ThunkObject，然后投递
                    thunk = ThunkObject(fun_id=fun_id, params=resolved_input)
                    thunk_obj_id = put_named_object(thunk)        # thunk:<hex>, 跨 Run 相同
                    execution = ThunkExecution(
                        execution_id = f"{run_id}/{node.id}/{get_attempt(run_id, node.id)}",
                        thunk_obj_id = thunk_obj_id,
                        fingerprint  = function.fingerprint(env),
                        cache_key    = step_cache_key(thunk_obj_id, fingerprint) if cacheable else None,
                    )
                    pending[execution.execution_id] = execution
                    node_states[node.id] = "running"
                    emit_event("step.started", node.id)
                    schedule_thunk(execution, thunk)             # 只入队，不等待

                case Match(on_expr, field, cases, max_iterations):
                    # 纯编排逻辑，不投递 ThunkObject
                    value = resolve_references(on_expr, node_outputs)
                    branch_key = value[field]

                    if branch_key not in cases:
                        node_states[node.id] = "waiting_human"
                        emit_event("step.waiting_human", node.id,
                                   reason="unexpected branch: " + branch_key)
                        continue

                    if get_iteration_count(run_id, node.id) >= max_iterations:
                        node_states[node.id] = "waiting_human"
                        emit_event("step.waiting_human", node.id,
                                   reason="max_iterations reached")
                        continue

                    increment_iteration_count(run_id, node.id)
                    target_id = cases[branch_key]
                    node_states[target_id] = "pending"
                    node_states[node.id] = "completed"
                    node_outputs[node.id] = {"branch": branch_key}

                case Par(branches, join):
                    # 纯编排逻辑：把所有分支标记为 pending
                    for branch_id in branches:
                        node_states[branch_id] = "pending"
                    node_states[node.id] = "running"

                case Map(collection_expr, body, max_items, concurrency):
                    collection = resolve_references(collection_expr, node_outputs)
                    items = collection["items"]

                    if len(items) > max_items:
                        node_states[node.id] = "failed"
                        emit_event("step.failed", node.id,
                                   reason="items exceeds max_items")
                        continue

                    # 按上游 output_mode 决定实际并行度
                    seekable = get_output_mode(collection_expr) == "finite_seekable"
                    actual_concurrency = concurrency if seekable else 1

                    # 为每个 item 构造子 ThunkObject（仅当 body 解析到 FunctionObject）
                    for i, item in enumerate(items):
                        shard_thunk = ThunkObject(fun_id=body.fun_id, params=inject_item(body, item, index=i))
                        put_named_object(shard_thunk)
                        # 投递时的 execution_id = f"{run_id}/{node.id}[{i}]/1"

                    node_states[node.id] = "running"
                    emit_event("step.started", node.id, total=len(items))
                    dispatch_shards(node.id, items, actual_concurrency)

                case Await(subject_expr, prompt, output_schema):
                    # 不投递 ThunkObject，直接等人
                    subject = resolve_references(subject_expr, node_outputs)
                    node_states[node.id] = "waiting_human"
                    emit_event("step.waiting_human", node.id,
                               subject=subject, prompt=prompt)
                    send_human_notification(run_id, node.id, subject, prompt)

        # ---- 阶段 4：等待外部事件 ----
        event = wait_for_event([
            "thunk.completed", "thunk.failed",
            "human.action", "budget.exhausted"
        ])

        match event:

            case ThunkCompleted(node_id, result):
                node_states[node_id] = "completed"
                node_outputs[node_id] = result
                emit_event("step.completed", node_id)
                # 检查 Par 汇合 / Map 进度
                check_par_join_if_applicable(node_id, nodes, node_states, node_outputs)
                check_map_progress_if_applicable(node_id, nodes, node_states, node_outputs)

            case ThunkFailed(node_id, error):
                retry_cfg = get_retry_config(node_id, nodes)
                attempt = get_attempt(run_id, node_id)
                if attempt < retry_cfg.max_attempts:
                    increment_attempt(run_id, node_id)
                    node_states[node_id] = "pending"  # 下轮重新投递
                    emit_event("step.retrying", node_id, attempt=attempt+1)
                elif retry_cfg.fallback == "human":
                    node_states[node_id] = "waiting_human"
                    emit_event("step.waiting_human", node_id,
                               reason="retries exhausted", error=error)
                else:
                    node_states[node_id] = "failed"
                    emit_event("step.failed", node_id, error=error)

            case HumanAction(node_id, action, payload):
                match action:
                    case "approve":
                        subject = get_subject(node_id, node_outputs)
                        node_outputs[node_id] = {
                            "decision": "approved",
                            "final_subject": subject }
                        node_states[node_id] = "completed"
                    case "modify":
                        node_outputs[node_id] = {
                            "decision": "approved",
                            "final_subject": payload["modified_subject"] }
                        node_states[node_id] = "completed"
                    case "reject":
                        node_outputs[node_id] = {
                            "decision": "rejected",
                            "final_subject": None,
                            "feedback": payload.get("feedback", "") }
                        node_states[node_id] = "completed"
                    case "skip":
                        if not is_skippable(node_id, nodes):
                            continue
                        node_outputs[node_id] = None
                        node_states[node_id] = "skipped"
                    case "abort":
                        for nid in node_states:
                            if node_states[nid] in ("pending","running","waiting_human"):
                                node_states[nid] = "aborted"
                        emit_event("run.aborted", run_id)
                        break
                    case "rollback":
                        target = payload["target_node_id"]
                        downstream = get_downstream_nodes(target, edges)
                        # 副作用保护：遇到 non-idempotent completed 停下等人确认
                        barrier = any(
                            not is_idempotent(n, nodes)
                            and node_states[n] == "completed"
                            for n in downstream)
                        if barrier:
                            emit_event("step.waiting_human", node_id,
                                       reason="rollback blocked by side-effects")
                            continue
                        for nid in [target] + downstream:
                            node_states[nid] = "pending"
                            node_outputs.pop(nid, None)
                            emit_event("step.rollback", nid)

                emit_event("human.action", node_id, action=action)

            case BudgetExhausted():
                emit_event("budget.exhausted", run_id)
                # 等人类 top_up 或 abort

        # ---- 阶段 5：持久化 ----
        persist_run_state(run_id, node_states, node_outputs)
```

**关键设计点**：

1. **只有解析到 FunctionObject 的 Apply 才产生 ThunkObject。** `service::` / `http::` / `appservice::` / `operator::` 可由编排器侧 adapter 直接执行。Match / Par / Map / Await 全部在编排器内部处理，调度器看不到也不需要看到。
2. **每轮循环结束必须持久化。** 崩溃恢复时从持久化状态重建 `node_states` 和 `node_outputs`，重新进入主循环即可继续。已 `completed` 的节点不会重新投递。
3. **Cache 短路在编排器侧。** 幂等节点投递前先查 Named Object，命中则跳过调度器。调度器的世界里没有 cache 概念。
4. **人类确认完全不经过调度器。** `Await` 节点的状态管理（暂停、通知、接收操作、写回结果）全部在编排器内部闭环。

### 4.9 事件系统

引擎通过事件系统与外部世界通信。所有事件都是结构化的 JSON。

**统一事件 Envelope**：

所有事件必须包含以下标准字段，以保证消费端可稳定实现幂等消费、断点续拉和审计重建：

```json
{
  "event_id": "evt-uuid-xxx",
  "type": "step.completed",
  "ts": "2026-03-01T14:30:00Z",
  "run_id": "run-abc-123",
  "plan_version": 1,
  "seq": 42,
  "actor": "engine",
  "node_id": "scan",
  "attempt": 1,
  "payload": { ... }
}
```

| 字段 | 必需 | 说明 |
|------|------|------|
| `event_id` | 是 | 事件唯一标识（UUID） |
| `type` | 是 | 事件类型 |
| `ts` | 是 | 事件时间（RFC 3339） |
| `run_id` | 是 | 所属 Run |
| `plan_version` | 是 | 事件发生时的计划版本号 |
| `seq` | 是 | 单 Run 内严格递增的序号，用于排序、重放与去重 |
| `actor` | 是 | 事件发起者（`engine` / `agent/<name>` / `human/<id>`） |
| `node_id` | 否 | 相关的节点 ID（Run 级事件可无） |
| `attempt` | 否 | 相关的尝试次数 |
| `payload` | 否 | 事件类型特定的附加数据 |

**核心事件类型**：

| 事件 | 触发时机 |
|------|----------|
| `run.created` | Run 创建 |
| `run.started` | Run 开始执行 |
| `run.completed` | Run 正常完成 |
| `run.failed` | Run 失败终止 |
| `run.paused` | Run 被暂停 |
| `run.aborted` | Run 被终止 |
| `step.started` | Step 开始执行 |
| `step.completed` | Step 完成 |
| `step.failed` | Step 失败 |
| `step.skipped` | Step 被跳过 |
| `step.waiting_human` | Step 等待人类介入 |
| `step.progress` | Step 执行进度更新（仅给 UI，不传递给下游步骤） |
| `step.stream_checkpoint` | Stream 类型步骤的 checkpoint 持久化（含 position 和 checkpoint token） |
| `step.rollback` | Step 被回退（含原始输出快照） |
| `amendment.proposed` | Agent 提交 plan amendment |
| `amendment.approved` | Amendment 被批准 |
| `amendment.rejected` | Amendment 被拒绝 |
| `budget.warning` | 预算消耗达到阈值（如 80%） |
| `budget.exhausted` | 预算耗尽 |
| `human.action` | 人类执行了操作（含操作类型和理由） |

### 4.10 对外 API

引擎对外暴露的核心 API。分两类消费者：Agent（提交和修改计划）和人类/UI（观测和干预）。

#### 4.10.1 Agent 侧 API

| 接口 | 说明 |
|------|------|
| `POST /workflow/submit` | 提交一个 Workflow 配置，创建 Run |
| `POST /run/{id}/amendment` | 提交 plan amendment |
| `POST /run/{id}/step/{step_id}/request_human` | Agent 主动请求人类介入 |
| `POST /run/{id}/step/{step_id}/output` | Agent 提交步骤执行结果 |
| `POST /run/{id}/step/{step_id}/progress` | Agent 报告步骤进度 |

#### 4.10.2 人类 / UI 侧 API

| 接口 | 说明 |
|------|------|
| `GET /run/{id}` | 获取 Run 完整状态（含所有节点状态、当前进度） |
| `GET /run/{id}/graph` | 获取当前 Workflow Graph 的可视化结构（静态展开的节点图） |
| `GET /run/{id}/history` | 获取完整事件历史（支持 `since_seq` 参数做断点续拉） |
| `POST /run/{id}/step/{step_id}/approve` | 批准步骤输出 |
| `POST /run/{id}/step/{step_id}/reject` | 拒绝步骤输出 |
| `POST /run/{id}/step/{step_id}/modify` | 修改步骤输出后继续 |
| `POST /run/{id}/step/{step_id}/skip` | 跳过步骤 |
| `POST /run/{id}/step/{step_id}/retry` | 重试步骤 |
| `POST /run/{id}/step/{step_id}/take_over` | 接管步骤 |
| `POST /run/{id}/rollback/{target_node_id}` | 回退到指定节点 |
| `POST /run/{id}/pause` | 暂停 Run |
| `POST /run/{id}/resume` | 恢复 Run |
| `POST /run/{id}/abort` | 终止 Run |
| `POST /run/{id}/amendment/{amid}/approve` | 批准 Amendment |
| `POST /run/{id}/amendment/{amid}/reject` | 拒绝 Amendment |
| `POST /run/{id}/budget/top_up` | 追加预算 |

#### 4.10.3 外部系统集成 API

引擎也可作为被调用方接入企业已有系统（如通过 n8n 的 HTTP Request 节点触发）：

```
POST /agent/task
{
  "agent": "jarvis",
  "task": "根据客户需求选择素材组合",
  "context": { ... },
  "callback_url": "https://n8n.company.com/webhook/xxx",
  "budget": { "max_tokens": 50000, "max_cost_usdb": 0.2 }
}

→ 返回 task_id
→ 执行过程中如需人类确认，通过 Msg Center 发到企业 IM
→ 完成后 POST callback_url 返回结果
```

---

## 5. 完整示例：KB 素材库导入

以下示例展示 Mia 为一个 MCN 企业的 10TB 素材库导入任务生成的 Workflow 配置。

```json
{
  "schema_version": "0.2.0",
  "id": "kb-ingest-mcn-media-20260301",
  "name": "MCN 素材库导入",
  "description": "扫描 NAS 素材库，分类处理视频/图片/文档并编入知识库",

  "trigger": { "type": "manual" },

  "guards": {
    "budget": {
      "max_tokens": 5000000,
      "max_cost_usdb": 50.0,
      "max_duration": "72h"
    },
    "permissions": [
      "fs.read:/mnt/nas/media",
      "kb.write",
      "network.feishu"
    ],
    "amendment_auto_approve": false
  },

  "defs": {
    "PlanOutput": {
      "type": "object",
      "properties": {
        "strategy_summary": { "type": "string" },
        "video_batches": { "type": "array" },
        "image_batches": { "type": "array" },
        "doc_batches": { "type": "array" },
        "estimated_tokens": { "type": "integer" },
        "estimated_duration": { "type": "string" }
      },
      "required": ["strategy_summary", "video_batches", "image_batches", "doc_batches"]
    }
  },

  "steps": [
    {
      "id": "scan",
      "name": "扫描数据源",
      "executor": "/skill/fs-scanner",
      "type": "autonomous",
      "input": { "path": "/mnt/nas/media" },
      "output_schema": {
        "type": "object",
        "properties": {
          "total_files": { "type": "integer" },
          "by_type": { "type": "object" },
          "total_size_bytes": { "type": "integer" },
          "sample_paths": { "type": "object" }
        },
        "required": ["total_files", "by_type", "total_size_bytes"]
      },
      "skippable": false,
      "guards": { "timeout": "30m" }
    },
    {
      "id": "plan",
      "name": "生成处理计划",
      "executor": "/agent/mia",
      "type": "autonomous",
      "input": {
        "data_profile": "${scan.output}"
      },
      "output_schema": { "$ref": "#/defs/PlanOutput" },
      "skippable": false
    },
    {
      "id": "review_plan",
      "name": "审核处理计划",
      "type": "human_confirm",
      "subject_ref": "${plan.output}",
      "prompt": "请审核 Mia 生成的素材库处理计划。包含视频、图片、文档三类数据的分批处理策略和资源预估。",
      "output_schema": {
        "type": "object",
        "properties": {
          "decision": {
            "type": "string",
            "enum": ["approved", "rejected", "need_revision"]
          },
          "final_subject": { "$ref": "#/defs/PlanOutput" },
          "feedback": { "type": "string" }
        },
        "required": ["decision", "final_subject"]
      },
      "skippable": false
    },
    {
      "id": "revise_plan",
      "name": "修订处理计划",
      "executor": "/agent/mia",
      "type": "autonomous",
      "input": {
        "original_plan": "${review_plan.output.final_subject}",
        "feedback": "${review_plan.output.feedback}"
      },
      "output_schema": { "$ref": "#/defs/PlanOutput" }
    },
    {
      "id": "process_videos",
      "name": "处理视频素材",
      "executor": "/skill/video-kb-ingest",
      "type": "autonomous",
      "input": {
        "batches": "${review_plan.output.final_subject.video_batches}"
      },
      "output_schema": {
        "type": "object",
        "properties": {
          "processed": { "type": "integer" },
          "failed": { "type": "integer" },
          "quality_score": { "type": "number" }
        }
      },
      "idempotent": false,
      "guards": {
        "max_cost_usdb": 20.0,
        "retry": { "max_attempts": 2, "fallback": "human" }
      }
    },
    {
      "id": "process_images",
      "name": "处理图片素材",
      "executor": "/skill/image-kb-ingest",
      "type": "autonomous",
      "input": {
        "batches": "${review_plan.output.final_subject.image_batches}"
      },
      "output_schema": {
        "type": "object",
        "properties": {
          "processed": { "type": "integer" },
          "failed": { "type": "integer" },
          "duplicates_removed": { "type": "integer" },
          "quality_score": { "type": "number" }
        }
      },
      "idempotent": false,
      "guards": { "max_cost_usdb": 15.0 }
    },
    {
      "id": "process_docs",
      "name": "处理文档素材",
      "executor": "/skill/doc-kb-ingest",
      "type": "autonomous",
      "input": {
        "batches": "${review_plan.output.final_subject.doc_batches}"
      },
      "output_schema": {
        "type": "object",
        "properties": {
          "processed": { "type": "integer" },
          "failed": { "type": "integer" },
          "quality_score": { "type": "number" }
        }
      },
      "idempotent": false,
      "guards": { "max_cost_usdb": 10.0 }
    },
    {
      "id": "quality_report",
      "name": "生成质量报告",
      "executor": "/agent/mia",
      "type": "autonomous",
      "input": {
        "video_result": "${parallel_process.output.process_videos}",
        "image_result": "${parallel_process.output.process_images}",
        "doc_result": "${parallel_process.output.process_docs}"
      },
      "output_schema": {
        "type": "object",
        "properties": {
          "summary": { "type": "string" },
          "overall_quality": { "type": "number" },
          "sample_entries": { "type": "array" },
          "issues": { "type": "array" }
        }
      }
    },
    {
      "id": "human_qa",
      "name": "人工质量抽检",
      "type": "human_confirm",
      "subject_ref": "${quality_report.output}",
      "prompt": "请抽检 KB 导入结果。Mia 已生成质量报告和抽样数据，请确认质量是否达标。",
      "output_schema": {
        "type": "object",
        "properties": {
          "decision": {
            "type": "string",
            "enum": ["accepted", "partial_redo", "full_redo"]
          },
          "final_subject": {
            "type": "object",
            "properties": {
              "summary": { "type": "string" },
              "overall_quality": { "type": "number" },
              "sample_entries": { "type": "array" },
              "issues": { "type": "array" }
            }
          },
          "feedback": { "type": "string" }
        },
        "required": ["decision", "final_subject"]
      },
      "skippable": false
    },
    {
      "id": "build_index",
      "name": "构建知识库索引",
      "executor": "/skill/kb-index-builder",
      "type": "autonomous",
      "input": { "scope": "full" },
      "output_schema": {
        "type": "object",
        "properties": {
          "index_size": { "type": "integer" },
          "entry_count": { "type": "integer" }
        }
      },
      "skippable": false
    }
  ],

  "nodes": [
    {
      "id": "plan_review_branch",
      "type": "branch",
      "on": "${review_plan.output.decision}",
      "paths": {
        "approved": "parallel_process",
        "rejected": "revise_plan",
        "need_revision": "revise_plan"
      },
      "max_iterations": 3
    },
    {
      "id": "parallel_process",
      "type": "parallel",
      "branches": ["process_videos", "process_images", "process_docs"],
      "join": "all"
    },
    {
      "id": "qa_branch",
      "type": "branch",
      "on": "${human_qa.output.decision}",
      "paths": {
        "accepted": "build_index",
        "partial_redo": "parallel_process",
        "full_redo": "plan"
      },
      "max_iterations": 2
    }
  ],

  "edges": [
    { "from": "scan", "to": "plan" },
    { "from": "plan", "to": "review_plan" },
    { "from": "review_plan", "to": "plan_review_branch" },
    { "from": "revise_plan", "to": "review_plan" },
    { "from": "parallel_process", "to": "quality_report" },
    { "from": "quality_report", "to": "human_qa" },
    { "from": "human_qa", "to": "qa_branch" },
    { "from": "build_index", "to": null }
  ]
}
```

---

## 6. 静态分析要求

引擎在接收 Workflow 配置时（无论来自 Agent 还是人类），必须在执行前完成以下静态分析。任何校验失败都必须拒绝执行并返回明确错误信息。

| 校验项 | 说明 |
|--------|------|
| Schema 合法性 | 所有字段符合 DSL JSON Schema |
| Node ID 唯一性 | steps 和 nodes 中无重复 ID |
| 引用完整性 | 所有 Reference 中的 node_id 存在，且在 Workflow Graph 中位于当前节点的上游 |
| 类型兼容性 | 引用的字段路径在被引用节点的 output_schema 中存在且类型兼容。如果当前步骤提供了 input_schema，校验上游 output 与本步骤 input 的类型匹配 |
| 分支穷举性 | branch 的 paths 覆盖 `on` 引用字段的所有 enum 值 |
| 无无界循环 | 所有回路路径都有 `max_iterations` 约束 |
| Skip 兼容性 | 对于 `skippable: true` 的步骤，引用其输出的下游步骤能接受 null（如果提供了 input_schema 则强制校验，否则发出警告） |
| 权限声明完整 | 所有 executor 需要的权限在 guards.permissions 中声明 |
| 预算一致性 | 步骤级预算之和不超过全局预算（警告级，非阻断） |
| 可达性 | 所有节点都可从起始节点到达（无孤立节点） |
| 终止性 | 存在至少一条从起始节点到终止边（`to: null`）的路径 |
| subject_ref 合法性 | `human_confirm` 步骤的 `subject_ref` 引用的节点位于上游，且输出 schema 与 `final_subject` 的 schema 一致 |
| for_each 输入兼容性 | for_each 的 `items` 引用的上游步骤的 `output_mode` 不能是 `single`。如果上游是 `finite_sequential` 且 for_each 声明了 `concurrency > 1`，发出警告并标注自动降级 |
| output_mode 一致性 | 如果步骤声明了 `output_mode: finite_seekable` 或 `finite_sequential`，其 `output_schema` 必须包含 `element_schema` 和 `total_count`（或 total_count 可选由运行时确定） |

---

## 7. 实现路径建议

### 7.1 最小可用版本（v0.1）

分步交付：

**Step 1：DSL 实现 + Expr Tree 编译器**

- DSL JSON Schema 定义完整（serde 类型）
- 解析器：JSON → DSL 结构体 → 静态分析 → Expr Tree
- 静态分析 pass：引用完整性、类型兼容、分支穷举、循环上界、可达性
- 交付物：`compile(workflow_json) -> Result<ExprTree, Vec<AnalysisError>>`

**Step 2：NamedObject 定义（与 Step 1 并行）**

- FunctionObject schema（定义层：func_type、content、参数约束、资源需求、结果类型）
- ThunkObject schema（见 3.11）
- ResultObject schema
- Named Store 存储接口 + cache 查询接口

**Step 3：实际 executor 定义 + node-executor（依赖 Step 2）**

- KB 场景需要的语义链接：`/skill/fs-scanner`、`/agent/mia`、`/skill/kb-ingest`、`/skill/kb-index-builder`
- 语义链接到实际 executor 定义的 registry：如 `/skill/fs-scanner -> service::...` / `http::...` / 后续 `func::...`
- 本地 node-executor 实现

**Step 4a：单机 Thunk 调度器 + 编排器主循环（依赖 Step 1-3）**

- `schedule_thunk` + `check_param_is_ready` 实现
- `run_workflow_expr` 主循环实现（仅 `Apply` + `Match` + `Await`）
- 单机求值，无分布式

**Step 5：人类确认组件 + Msg Center（依赖 Step 4a）**

- `Await` 节点的完整处理：subject 推送、approve/modify/reject 回写
- 自动通知（凡进入 waiting_human 就发）
- **★ 此时可端到端 demo：Mia 生成计划 → 人类审核 → 执行 → 人类确认质量 → 完成**

**Step 6a：UI - 静态计划视图（可从 Step 1 完成后开始）**

- React Flow 渲染 Expr Tree / Workflow Graph
- 不需要运行时状态

**Step 6b：UI - 运行时监控视图（依赖 Step 4a + 5）**

- 节点状态实时更新、人类操作按钮

### 7.2 第二版（v0.2）

- 加入 `Map`（for_each），含 output_mode 联动（finite_seekable 可并行，finite_sequential 强制串行）
- 加入 `step.progress` 事件（与 output 分离，仅给 UI）
- 加入 Amendment 机制
- 持久化升级为嵌入式数据库（如 SQLite）
- **Step 4b：分布式 Thunk 调度**（多节点执行、远程结果回传、节点故障处理）

### 7.3 第三版（v0.3）

- 加入 `Par`（parallel，含 keyed 输出合并和 cancel 协议）
- 加入预算实时追踪与耗尽处理
- 对外 API 稳定化，支持外部系统集成（callback 模式）
- 加入 Workflow 模板的发布与安装（通过 cyfs://）

---

## 8. 成功标准

1. Agent（Mia/Jarvis）能在**一次 LLM 调用**内生成符合 DSL schema 的合法 Workflow 配置。
2. DSL 编译器能将 JSON 配置**编译为 Expr Tree**，并在编译阶段完成全部静态分析，给出明确的通过/失败报告。
3. 编排器能按 Expr Tree 的依赖关系**正确地解析 executor 引用**：编排器侧 executor 直接执行并回填结果，FunctionObject executor 正确构造并投递 ThunkObject，幂等节点命中 Named Object cache 时跳过执行。
4. 调度器的 `check_param_is_ready` **三条规则覆盖所有场景**，正常路径下总是通过。
5. 人类能通过 `GET /run/{id}/graph` **随时获取可渲染的结构化节点图**，无需阅读 JSON 配置原文。
6. `human_confirm` 步骤中，人类**清楚知道自己在审查什么**（subject_ref），approve/modify/reject 的语义无歧义。**Await 完全不经过调度器。**
7. 任何 Run 在任意时刻被中断（进程崩溃、设备重启），编排器从持久化状态恢复后能从**最后一个已持久化的状态点**继续主循环，且 `idempotent: false` 的步骤不会被自动重执行。
8. 一个 Run 完成后，从事件历史中能**完整重建执行轨迹**：每步做了什么、花了多少、人类在哪里介入了什么。事件序列可通过 `seq` 字段可靠重放。
9. 预算约束**真的生效**：超出额度时流程暂停而不是继续消耗。
10. 回退操作在遇到 `idempotent: false` 的已完成步骤时，**必须停下来等人类确认**，不会静默重复副作用。
11. **编排器和调度器可以完全独立迭代**：DSL 新增语法、新增人类交互模式时，调度器代码零修改；调度器从单机升级到分布式时，编排器代码零修改。
12. 同一个 Workflow 配置可以被**另一个 OpenDAN 实例安装并运行**，不依赖原作者的环境（executor 可用的前提下）。

---

## 9. 术语表

| 术语 | 定义 |
|------|------|
| **Workflow** | 一个完整的执行计划配置，由 DSL 描述 |
| **Workflow Graph** | Workflow 的执行结构，由 TaskNode、ControlNode 和 Edge 构成的有向图 |
| **Expr Tree** | DSL 编译后的内部执行表示。非图灵完备，可静态展开。编排器唯一认识的数据结构 |
| **FunctionObject** | executor 的定义对象，描述代码/包/脚本、参数约束、资源需求、结果类型等。定义层使用 |
| **Thunk Object** | FunctionObject 加上本次参数后形成的执行对象。`FunctionObject + params = ThunkObject`。执行层使用，编排器将其投递给调度器 |
| **Run** | Workflow 的一次具体执行实例 |
| **TaskNode / Step** | 执行业务逻辑的节点，引擎调度的原子执行单位 |
| **ControlNode** | 负责流转路由的节点（branch / parallel / for_each），不执行业务逻辑 |
| **Edge** | 节点之间的有向连接，定义执行流转方向 |
| **Reference** | 节点间数据传递的只读指针（`${node_id.output.field}`） |
| **Guard** | 附加在 Node 或 Workflow 上的约束条件 |
| **Amendment** | Agent 在运行时提交的计划修改请求 |
| **Executor 定义** | DSL 中 `namespace::name` 形式的实际执行定义，如 `service::aicc.helper.llm_chat`、`http::x.y`、`func::<objid>` |
| **Executor 语义链接** | DSL 中路径形式的能力引用，如 `/agent/mia`、`/skill/fs-scanner`、`/tool/image-normalizer`，运行前需通过 registry 展开为实际 executor 定义 |
| **Executor Runtime** | 物理节点上实际执行 ThunkObject 的运行时。接收 ThunkObject，返回 result |
| **FunId** | FunctionObject 的内容寻址标识。相同 FunctionObject 永远产生相同 FunId |
| **Named Object** | 全局内容寻址存储。`funid(hash(params)) → result` 的全局 memoization |
| **编排器（Orchestrator）** | 持有 Expr Tree，管理编排语义（依赖、分支、并行、人类交互），在正确时机调用编排器侧 adapter 或投递 ThunkObject |
| **调度器（Thunk Dispatcher）** | 收到 ThunkObject，检查参数就绪，选择节点，执行，返回结果。不理解 Workflow 语义 |
| **subject_ref** | `human_confirm` 步骤中，指向人类审查对象的 Reference |
| **side_effect_receipt** | 副作用型步骤返回的标识信息，用于审计和去重 |
| **Pipeline** | Workflow 的退化特例：所有步骤 autonomous、无分支、无 amendment |
| **Output Mode** | Step 输出的集合语义：`single`（单值）、`finite_seekable`（可随机访问的有限集合）、`finite_sequential`（只能顺序消费的有限集合） |
| **Seekability** | 集合输出的寻址能力。决定 for_each 能否并行、能否随机重试分片 |
| **Checkpoint** | finite_sequential 流在每个元素完成后持久化的恢复点，用于崩溃恢复时从断点继续 |
| **Agent-Human-Loop** | 以人类确认/协作作为约束的 Agent 工作流闭环 |
| **DSL** | 受限的领域特定语言，保证可静态分析，不图灵完备 |
