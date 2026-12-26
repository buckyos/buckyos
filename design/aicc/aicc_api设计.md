# AICC API 设计

版本：`v0.4-beta2.2-target`
更新基线：`2026-11-27`（用途表路由、“不可用时”策略与兜底 LLM）
配套文档：


- `design/aicc/frozen_model_driver_and_logical_model_fs.md`
- `design/aicc/aicc 逻辑模型目录.md`
- `design/aicc/aicc_router.md`
- `design/aicc/driver_metadata_schema.md`
- `design/aicc/provider_profile_schema.md`
- `design/aicc/provider_architecture_durable_data_schema.md`
- `design/aicc/maintenance/krpc_aicc_calling_guide.md`
- `design/aicc/maintenance/update_aicc_settings_via_system_config.md`

本文定义 AICC 面向调用方、Provider Adapter、Router、Control Panel 和 Agent Runtime 的标准 API 设计。目标是覆盖 `aicc 逻辑模型目录.md` 中规划的所有已知 AI 调用方法。

> **Beta 2.2 协议基线**：AICC 对外提供控制面、typed inference 数据面和 Helper 三层 canonical API。typed method 使用独立 request/response schema；Provider Profile、Protocol Adapter、Model Driver、Provider Rules 和 Pricing 使用独立身份与 schema。

---

## 1. 设计原则

### 1.1 核心入口保持 BuckyOS kRPC

AICC 是 BuckyOS 系统服务，核心调用入口保持：

```text
POST /kapi/aicc
```

核心 kRPC 方法：

| method | 语义 |
|---|---|
| `route.resolve` | 控制面路由解析。输入逻辑模型名，输出一次确定的 exact model、Provider 信息和 trace。 |
| `chat.completions.create`、`embedding.*`、`decision.evaluate`、`rerank`、`images.generate`、`image.*`、`vision.*`、`audio.*`、`video.*` | typed inference 数据面。只接受 `exact_model`，不接受逻辑模型名，从不换模型。 |
| `helper.*` | helper 组合层。接收 `logical_model` 和对应 typed request，语义等价于 `route.resolve` + typed inference；用途配置了“不可用时”策略时，由 Helper 在 AICC 内部最多换一次模型（§2.3）。 |
| `inference.lookup` | 按推理方法和幂等键只读查询当前应用的任务状态与用量，包括仍在等待首个响应的即时请求。 |
| `cancel` | 按任务号尝试取消即时或异步推理。 |
| `service.reload_settings` | 从 `services/aicc/settings` 重新加载 Provider 配置；这是唯一有效的管理面 reload method。 |
| `quota.query` | 查询调用方在 capability / method 维度的剩余额度和预算状态。 |
| `routing.get` / `routing.update` | 管理员读取路由配置（settings 的 `routing`），或以 settings revision CAS 完整替换 Provider 权重与路由调整命令。 |
| `routing.usecases` / `routing.usecase.set` | 读取对调用者生效的用途表，修改管理员层、自己的用户层或自己的路由策略组（§2.12）。 |
| `routing.groups.*` / `routing.bindings.*` | 管理路由策略组及其应用和用户绑定（§2.12）。 |
| `provider.list` / `provider.health` | 查询 Provider inventory 和健康状态。 |

不为核心调用另建 `/v1/invoke`、`/v1/jobs`、`/v1/objects`。如果未来需要 OpenAI-compatible 或 REST-compatible API，应放在 Gateway Adapter / SDK Facade 层，把请求转换成 AICC kRPC。

### 1.2 `method` 决定 schema，`Capability` 只做粗分组

`method` 是 AICC 的请求 schema discriminator，例如 `chat.completions.create`、`images.generate`、`audio.asr`。`api_type` 是路由能力类型，例如 `llm`、`image.txt2img`、`audio.asr`；它不等于 RPC method，也不决定 Provider endpoint。

两者之间是显式合法关联，不是名称相等关系，也不要求 1:1 或双射。例如 `api_type=image.txt2img` 的 typed inference method 是 `images.generate`；同一个 api_type 还可以用于 `route.resolve` 和对应 Helper，而 `route.resolve` 又可以接受多个 api_type。规范和验收分别维护两个值域及其合法关联，不能通过字符串相等互相推导。

`chat.completions.create` 是 AICC 的 provider-neutral typed method 名，不表示底层必须调用 OpenAI Chat Completions。Provider Rules 可以把它映射到 `openai-responses`、`claude-messages`、`gemini-interactions` 或显式兼容 Adapter。Adapter ID 和 operation 才决定实际 wire API。

Provider 不能自定义方法名，只能声明自己支持标准集合中的哪些 method。`Capability` 只表达粗能力和权限边界，不决定 schema，也不随 method 数量膨胀。

每个数据面 method 定义独立 typed request/response。method 自有字段直接位于 `params`，不使用 `AiMethodRequest`、`payload.input_json`、`payload.resources` 或 `payload.options` 等通用容器。
路由规则：

1. Router 按 `api_type` 选择候选；Provider Call Resolver 按 kRPC `method` 和 `api_type` 解析 operation。
2. 不自动换模型；用途的“不可用时”策略换模型时不得改变 method 和 `api_type`（原则见 [aicc_router.md §9](aicc_router.md#9-fallback-与失败处理)）。
3. `logical_model` 只存在于 `route.resolve` 和 Helper；typed inference 只接受 `exact_model`。
4. `Capability` 可用于 RBAC 边界、UI tab 分组和粗粒度 quota 桶，但不能作为 schema discriminator。
5. RBAC / quota 支持直接挂在 method namespace 上，例如 `audio.*`、`image.*`、`chat.completions.*`。

标准 capability 粒度：

| capability | 覆盖 method namespace |
|---|---|
| `llm` | `chat.completions.*` |
| `embedding` | `embedding.*` |
| `decision` | `decision.evaluate` |
| `rerank` | `rerank` |
| `image` | `image.*` |
| `vision` | `vision.*` |
| `audio` | `audio.*` |
| `video` | `video.*` |
| `agent` | `agent.*` |

### 1.3 控制面 / 数据面 / Helper 分层

新调用方应按三层语义接入：

1. `route.resolve` 是控制面，只接受逻辑模型名。它返回 selected ModelUID/exact model、Provider Instance/Profile、Protocol Adapter、Model Driver、origin model、原始 provider model、operation 和 trace。用途（`llm.code`、`image.txt2img` 等）按调用者的用途表求值（[aicc_router.md §11](aicc_router.md#11-用途表与配置层次)）。
2. typed inference 是数据面。请求必须包含 `exact_model`，逻辑模型名会被拒绝；从不换模型，失败返回 Provider 的真实错误。调用阶段重新校验 catalog revision 和动态 availability，并生成内部 `ResolvedProviderCall`。
3. `helper.*` 接受 `logical_model`、结构化 requirements/policy 和对应 typed 业务字段，内部先 `route.resolve`，再调用 typed inference。Helper 不接受或构造 `AiMethodRequest`。

`route.resolve`、全部 typed inference request 以及三个 Helper request 都接受可选的 body 字段 `trace_id`。调用方提供时，Service 必须原样将其用于路由决策、TaskMgr task data/progress event、usage event 和 route trace 的关联；未提供时由 Service 生成非空 canonical trace id。该字段与 kRPC `sys` 中的传输 trace、`request_id` 及 Provider 返回的 `provider_trace_id` 相互独立，任一字段都不能替代 canonical `trace_id`。

`route.resolve` 只返回一个确定的 exact model，不返回候选列表或备选模型。换模型只来自用途的“不可用时”策略（[aicc_router.md §9.3](aicc_router.md#9-fallback-与失败处理)），而且只对 AICC 内部按用途路由的请求（`helper.*`）生效；调用方用 `route.resolve` 拿到 exact model 再调 typed inference 时，失败不会换模型，调用方也不应自行换模型重试。

`enabled_capabilities` / `disabled_capabilities` 表达本次路由后模型可用能力与请求禁用能力。能力判断使用结构化 `ModelRequirement` / `ModelDisable`，最终能力是 Model Driver、Protocol Adapter 与 Provider discovery 的交集。

### 1.4 数据面复用 BuckyOS ResourceRef / FileObject Meta

AICC 不引入私有 Object Store。非结构化数据通过当前 `ResourceRef` 传递：

```rust
pub enum ResourceRef {
    Url { url: String, mime_hint: Option<String> },
    Base64 { mime: String, data_base64: String },
    NamedObject { obj_id: ObjId },
}
```

`ResourceRef::NamedObject` 的 `obj_id` 可以直接指向 `FileObject`。文件类资源的 media type、大小、digest、宽高、时长、文件名、标签等通用信息应来自 `FileObject.meta`，不再在 AICC 协议中额外定义资源描述结构：

```rust
pub struct FileObjectMeta {
    pub media_type: Option<String>,
    pub size_bytes: Option<u64>,
    pub digest: Option<String>,
    pub attributes: Option<serde_json::Value>,
}
```

Router、policy、日志层只读取 `ObjId` 和 `FileObject.meta`，不读取 bytes。Provider Adapter 只能在最后执行阶段读取 `ResourceRef` 指向的内容。`Url` / `Base64` 只用于临时或小对象输入；需要稳定 metadata、权限和复用的资源应先写成 FileObject，再以 `NamedObject` 引用。

### 1.5 任务生命周期复用 task-manager

AICC 不定义私有 Job API。长任务使用 `task-manager`：

| AICC response | task-manager 是否创建 task | task-manager 状态 | `task_id` 来源 | `event_ref` 是否可订阅 |
|---|---|---|---|---|
| `status=succeeded` | 是 | `Completed` | AICC 外部 task id | 是，用于审计、最终结果和可观察数据。 |
| `status=running` | 是 | `Accepted` / `Running` | TaskMgr 2.0 `task_id` | 是，用于进度、取消和最终结果。调用方直接使用 `get_task({ task_id })`，不扫描任务列表。 |
| `status=failed` | best effort | `Failed` 或未创建 | AICC 诊断 id | 已创建 task 时可订阅；鉴权、反序列化、早期校验失败可直接返回 kRPC error。 |

视频生成、音乐生成、大批量 embedding、长文件转录等默认走异步任务。

---

## 2. 顶层协议

调用方按三层接入（见 §1.3）。本节定义控制面、数据面和 Helper 三类 canonical 请求。

### 2.1 `route.resolve`（控制面）

输入逻辑模型名和本次请求约束，输出一次确定的 exact model 选择与解释。`logical_model` 只接受逻辑模型名，传入 `<provider_model_id>@<provider_instance_name>` exact model 会被拒绝。

Request：

```json
{
  "method": "route.resolve",
  "params": {
    "api_type": "llm",
    "logical_model": "llm.plan",
    "requirements": { "tool_call": true, "json_schema": true, "min_context_tokens": 200000 },
    "disable": { "web_search": true },
    "policy": { "profile": "balanced" },
    "estimated_input_tokens": 1200,
    "estimated_output_tokens": 400,
    "route_group": "rg_7f3a2c"
  },
  "sys": [1001, "<session_token>", "trace-aicc-route-001"]
}
```

Response：

```json
{
  "selected_exact_model": "gpt-5.1:reasoning-high@openai_primary",
  "selected_model_uid": "openai:gpt-5.1:responses",
  "provider_instance_name": "openai_primary",
  "provider_profile_id": "openai",
      "protocol_adapter_id": "openai-responses",
  "model_driver_id": "openai",
  "origin_model_id": "gpt-5.1",
  "provider_model_id": "gpt-5.1",
  "operation": "responses.create",
  "enabled_capabilities": ["tool_calling", "json_output"],
  "disabled_capabilities": ["web_search"],
  "route_trace": { "...": "见 §3.7" },
  "inventory_revision": "inv-42"
}
```

说明：

1. `selected_exact_model` 是 AICC 语义下的确定物理模型名，形如 `provider_model_id[:variant]@provider_instance_name`。
2. `logical_model` 是用途时，模型由调用者的用途表决定：默认 < 管理员层 < 分配给该用户的策略组 < 用户层 < App 绑定的策略组 < 会话绑定的策略组（[aicc_router.md §11.2](aicc_router.md#11-用途表与配置层次)）。可选 `route_group` 是调用者（额度用户）自己的一个路由策略组 ID，通常由 lib_opendan 按会话绑定传入；不存在或不属于该用户的组被忽略，不报错，响应的 `route_trace` 标出 `route_group_ignored` 和实际选出模型的层（§3.7）。请求不能直接改用途的模型，也不能打开“不可用时”策略。
3. `provider_model_id` 是 Provider discovery 返回并用于 wire request 的原始模型名，不得替换为 `origin_model_id`。
4. `operation` 由 Provider Rules 和 adapter 注册表解析；调用方不能指定任意 operation 或 URL。
5. `enabled_capabilities` / `disabled_capabilities` 表达本次路由后实际启用 / 禁用的能力集合。
6. `policy` 只能收紧管理员层的路由策略：`no_fallback`（本次请求关闭不可用策略）、`local_only`、屏蔽 Provider、与管理员的允许列表取交集、更低的成本上限和延迟门槛；`profile`（`fast` / `balanced` / `quality`）只在管理员没有锁定时生效。已删除的 `allow_fallback`、`runtime_failover`、`session_overlay` 与 profile `cheap` 会被拒绝（[aicc_router.md §12.3](aicc_router.md#12-控制面设计)）。
7. `requirements.canonical_fields` 以 typed request 的 JSON Pointer 为 key。Model/Provider metadata 为每个 pointer 选择 AICC 内置的 Rust converter，并用统一 `fallback` 配置字段缺失或转换失败时的 `reject`、`omit` 或 canonical `default`；配置不内联映射表或脚本。默认值仍须通过同一 converter。`strict=true` 不执行 fallback，只接受 converter 产生的 exact，或在 `allow_fuzzy=true` 时接受 fuzzy。无法满足的严格要求会在路由阶段排除，不能作为无效 Provider 参数静默下发。
8. 视频生成的需求使用 `requirements.video`（`VideoGenerationRequirement`），从 `video.generate` 请求推导；`route.resolve`、`helper.video_generate` 与执行前复核共用同一判定，见 [video_generation.md](video_generation.md) §3。
9. 上下文窗口至少要满足用途和请求的 `min_context_tokens`。传入 `estimated_input_tokens` 时，窗口还要容纳估算的输入与输出之和，未传 `estimated_output_tokens` 时按 0 计算。恰好等于窗口上限可通过这项检查。若路由因窗口不足返回 `context_length_exceeded`，`details.required_context_tokens` 给出上述要求的最大值，`details.available_context_tokens` 给出满足其他条件的候选中最大的已知单请求窗口，窗口都未知时省略后者。用途请求仍带 `details.usecase`。

### 2.2 typed inference（数据面）

数据面只接受 `exact_model`，不接受逻辑模型名，从不换模型，也不应用用途的“不可用时”策略（exact model 来自 `route.resolve` 时同样如此）。`chat.completions.create` 示例：

```json
{
  "method": "chat.completions.create",
  "params": {
    "exact_model": "gpt-5.1:reasoning-high@openai_primary",
    "messages": [
      { "role": "developer", "content": [{ "type": "text", "text": "You are a coding assistant." }] },
      { "role": "user", "content": [{ "type": "text", "text": "实现快速排序" }] }
    ],
    "tools": [],
    "response_format": { "type": "json_schema", "json_schema": { "name": "answer", "schema": {} } },
    "idempotency_key": "client-req-001"
  },
  "sys": [1001, "<session_token>", "trace-aicc-chat-001"]
}
```

请求没有 `session_id`（2026-11-28 随会话历史软优先一起删除，router §10.4）；带它的请求按未知字段拒绝。会话绑定的策略组保存在 lib_opendan 的会话配置里，调用方沿 `parent_session` 链取最近一个设了组的会话，在 Helper 或 `route.resolve` 请求里以 `route_group` 传入；AICC 不保存会话与组的对应关系。持久表契约见 [aicc_runtime_durable_data_schema.md](aicc_runtime_durable_data_schema.md)。

`images.generate` 示例：

```json
{
  "method": "images.generate",
  "params": {
    "exact_model": "flux-1.1-pro@fal_primary",
    "prompt": "a red fox in snow, cinematic",
    "size": "1024x1024",
    "idempotency_key": "client-img-001"
  }
}
```

数据面字段直接挂在 `params` 上。调用方只能传 canonical 字段；Provider-specific defaults/set/remove 由 Provider Call Resolver 应用。逻辑模型名传入会返回 `invalid_model_name`；exact model 在推理时 quota exhausted / unavailable 时返回真实错误，不换模型。

### 2.3 `helper.*`（组合层）

Helper 使用与对应 typed inference 相同的业务字段，只把 `exact_model` 替换为 `logical_model`，并增加结构化 `requirements`、`disable`、`policy` 和可选 `route_group`（同 §2.1）。例如：

```json
{
  "method": "helper.llm_chat",
  "params": {
    "logical_model": "llm.plan",
    "requirements": {
      "tool_call": true,
      "json_schema": false
    },
    "disable": {
      "web_search": true
    },
    "policy": {
      "profile": "balanced"
    },
    "messages": [
      {
        "role": "user",
        "content": [
          { "type": "text", "text": "你好" }
        ]
      }
    ]
  }
}
```

其路由语义等价于 `route.resolve(api_type="llm", logical_model="llm.plan", ...)` 后调用 `chat.completions.create(exact_model=route.selected_exact_model, messages=...)`。唯一的区别：用途设置了“不可用时”策略、请求没有 `no_fallback`，且选中模型按 [aicc_router.md §9.2](aicc_router.md#9-fallback-与失败处理) 的触发条件失败（或其 Provider 被标记为故障）时，Helper 在 AICC 内部按策略换一个模型再执行一次，每次请求最多一次；结果的 `route_trace.fallback` 标出原模型、实际模型和策略。自己先 `route.resolve` 再调 typed inference 的调用方没有这一步。Helper 不接收 `model.alias`、`must_features`、`payload` 或 `provider_options`。`helper.video_generate` 在预选路由后先准备参考素材，再带素材事实复核路由，见 [video_generation.md](video_generation.md) §5。
### 2.4 typed inference 通用响应约束

每个 typed inference method 使用独立的请求和响应结构，不再通过通用 `AiMethodRequest`、`AiPayload` 或 `AiResponseSummary` 承载业务字段。所有响应共享以下 envelope 字段：

- `task_id`、`status`、`usage`、`cost`、`finish_reason`；
- `provider_task_ref`、`route_trace`、`event_ref`；
- method 自有的 typed 结果，例如 `message`、`artifacts`、`embeddings` 或 `segments`。

同步和异步结果必须使用相同的 typed result。Task Final event 中的业务结果必须精确保存；Base64、ProviderState 和 thinking signature 只能在日志、审计摘要和 provider I/O 观测副本中脱敏，不能改写业务结果。

Provider 原生扩展只允许放入带 Provider namespace 的 `ProviderState` 或明确定义的扩展字段。Provider adapter 必须保持 content block 顺序；无法归一但需要多轮恢复的原生 block 保存为 opaque ProviderState。

AICC 为 typed inference 生成并返回的 Named Object artifact 归当前认证 tenant 所有；AICC 在后续请求中解析这类 artifact 时必须校验 tenant 一致，跨 tenant 引用必须拒绝。这一约束不把调用方自有或全局内容寻址的 NDM 对象改成 AICC 私有对象；外部资源仍按 Resource 层的原有授权规则处理。

Provider 返回的 URL artifact 继续以 `ResourceRef::Url` 出现在 typed result 中，AICC 不在结果解码阶段提前下载。AICC 必须同时持久登记 URL、artifact id、ProviderInstance、Adapter、该 operation 的实际请求 base URL 和 tenant/user 来源。调用方需要内容时调用 `open_artifact_url_reader(url, artifact_id?)`；AICC 先按精确 URL 查询来源并校验 tenant/user，可选 `artifact_id` 只作为附加一致性校验，然后由登记的 ProviderInstance 通过其 Adapter 下载协议返回异步字节流。该 URL 后续作为模型输入时，`BytesOnly` 在首次调用前下载；`UrlOrBytes` 首次直传，遭 Provider 明确拒绝后下载为 bytes 重试一次；`UrlOnly` 首次直传，明确拒绝后仅在显式配置公网 Named Object 下载入口时下载、写入 Named Object 并用公网 NDN URL 重试一次，没有该配置则不重试。登记 URL 的下载先校验 tenant/user，同来源请求 origin 时使用原 ProviderInstance 鉴权，其他 origin 按普通 URL 下载。异步重提必须保持原 BuckyOS task id 并更新其远端 task id。未登记的普通 URL 不进入 artifact reader，fallback 下载使用匿名 HTTP；AICC 不按 host 猜测 Provider，也不推导公网 NDN 地址。

Provider 为图片、视频、音频等内容返回的原生对象 ID 由 Adapter 显式绑定到对应 artifact，并可同时声明绝对 `expires_at_ms`。AICC 以解码或下载后的原始内容字节直接计算 SHA-256，不拼接 MIME、文件名、tenant 或其他盐，并建立 `content_digest + provider_instance_name + origin_provider -> artifact_id + expires_at_ms` 映射。映射在所有用户间共享，但 ProviderInstance 与模型原厂必须同时一致；这既隔离不同账号，也防止聚合 ProviderInstance 内不同原厂模型互相传入 opaque ID。后续调用物化源资源时只查询当前目标实例和模型原厂，且只返回未过期 ID；到期记录在查询时删除，未命中时不构造或猜测 ID。`expires_at_ms = NULL` 表示 Provider 未声明期限，不代表永久有效。Base64 内容先解码再计算；Provider URL 结果先登记 ID、期限和空摘要，调用方完整读取内容至 EOF 后才对实际下载字节计算摘要并补全映射，下载失败或提前停止不登记。该映射是 AICC 内部状态，不改变公共 `ResourceRef`，也不把摘要、Provider ID 或期限暴露给调用方。

生命周期策略属于 Adapter：优先采用 Provider 响应明确给出的绝对过期时间。OpenAI Videos 的 `expires_at` 按 Unix 秒转换；字段缺失或为空时，根据 OpenAI `/v1/videos` 可下载资产保留 48 小时的规则，以响应 `created_at + 48h` 作为保守期限，响应也缺少 `created_at` 时才以本地接收时间为起点。该 48 小时兜底不得套用到其他 Provider。Provider 使用缓存 ID 返回明确的 HTTP 404 时，AICC 删除与本次内容摘要、ProviderInstance、`origin_provider` 和 ID 全部匹配的记录；当前调用仍返回原 Provider 错误，下一次调用回退为传内容本身。

跨进程读取使用流式 HTTP data endpoint：`POST /kapi/aicc/artifact/open`，请求 body 为 `{ "url": string, "artifact_id"?: string }`，身份来自 `X-Auth` 或 `Authorization: Bearer`，成功响应 body 是 artifact byte stream。该 endpoint 不把二进制包装进 kRPC JSON，也不改变 `ResourceRef` schema。
### 2.5 流式与进度观察

AICC 不为 streaming 引入独立协议层，也不在 method schema 中定义 Provider wire 字段 `stream: true`、token delta event、image step、video frame 等中间态字段。`route.resolve`、全部 typed inference request 和三个 Helper request 使用统一的 canonical `execution_mode`：

| `execution_mode` | 语义 |
|---|---|
| `immediate` | 默认值；要求 Adapter 使用立即返回模式。字段缺失时严格按此值处理。 |
| `stream` | 要求 Adapter 使用流式上游模式；增量仍通过 task-manager event/data 观察。 |

调用方不能请求内部 `native_task` 模式。`execution_mode` 只接受上述两个精确小写值，未知值或其它 JSON 类型必须在 request 反序列化阶段拒绝。路由或选定 Adapter/operation 不支持请求模式时返回稳定错误 `unsupported_execution_mode`，不得静默降级到另一模式。`route.resolve` 必须把该模式纳入候选能力判断，显式两阶段调用应将相同值继续传给 typed inference。

成功执行路径只有两类；失败仍使用 `status=failed` 错误态，不引入第三种 `streaming` 状态：

| response status | 语义 |
|---|---|
| `succeeded` | 同步完成，最终 result 直接返回，同时写入 task-manager。 |
| `running` | 异步运行，调用方通过 task-manager 观察进度和最终结果。 |

长任务进度统一由 task-manager 的 task event / task data 承载。task event schema 由 task-manager 定义；AICC method schema 只定义最终 request / result。

调用方需要边推理边展示时，Provider Adapter 可以在执行过程中向 task data 写入实现侧可观察字段，例如：

```json
{
  "aicc": {
    "progress": {
      "partial_text": "已生成的片段",
      "tokens_generated": 128,
      "frames_generated": 12
    }
  }
}
```

这些字段只属于实现侧 task data，不进入 AICC 协议规范。UI 通过订阅 task event 或轮询 task 状态获取。

### 2.6 `idempotency_key`

`idempotency_key` 用于调用方重试去重，避免网络重试或进程恢复导致重复扣费、重复生成或重复写入。

| 维度 | 语义 |
|---|---|
| 幂等窗口 | 默认 24h；实现可以通过配置延长，但不得短于 24h。 |
| 作用域 | `tenant_id + method + idempotency_key`。不同 method 使用相同 key 不互相命中。 |
| 命中运行中任务 | 返回原 `task_id`、原 `status=running` 和原 `event_ref`。 |
| 命中已完成任务 | 返回原 `task_id`、`status=succeeded` 和原 `result`。 |
| 命中已失败任务 | 返回原 `task_id` 和原错误 payload，不自动重试。 |
| 命中已取消任务 | 返回原 `task_id`、`status=failed` 和 `code=cancelled`；调用方要重试必须换新 key。 |

同一作用域内重复 key 但调用身份或 canonical request body 不一致时，返回 `idempotency_conflict`。每次独立调用都应使用唯一键，重试同一次调用才复用原键。Helper 和对应的精确方法共用幂等作用域。

### 2.7 通用 batch 策略

AICC v0 不引入通用 batch primitive。批量调用由调用方多次发送标准 method request，AICC 通过 quota、并发限制和 Provider health 控制保护下游 Provider。

单个 method 可以在自身 schema 内定义批量输入，例如 `embedding.text.items`，但这不等同于跨 method 的 batch job API。

### 2.8 `cancel`

Request：

```json
{
  "method": "cancel",
  "params": {
    "task_id": "aicc-002"
  },
  "sys": [1002, "<session_token>", "trace-aicc-cancel"]
}
```

Response：

```json
{
  "task_id": "aicc-002",
  "accepted": true
}
```

语义：

1. `accepted=true` 表示 AICC 已受理取消，保留 `cancelled` 终态。即时调用会停止本地等待，上游生成和计费仍可能继续。
2. 未找到任务、任务已结束、已暂存最终输出或重复取消时返回 `accepted=false`。已绑定上游任务号但不支持取消的原生任务返回 `unsupported_operation`，保留原任务。
3. 迟到的结果不能覆盖取消终态。已收到的用量按原事件号记一次。调用方可在取消后继续查询，包括取消 RPC 异常时核对实际状态。
4. 查询、回放和取消校验租户、用户与经过认证的调用身份。创建和控制 TaskMgr 任务使用完整实例身份，计费沿用业务 AppId。

### 2.9 查询类 method

查询类 method 仍走 `/kapi/aicc`，但不属于 AI 推理 method，不参与 fallback。

合同版本 2 增加 `inference.lookup`。请求只需要原推理方法和幂等键，既可传 Helper 方法也可传对应的精确方法。

```json
{
  "method": "inference.lookup",
  "params": { "method": "helper.llm_chat", "idempotency_key": "game-83-turn-7" },
  "sys": [1003, "<session_token>"]
}
```

| 响应字段 | 语义 |
|---|---|
| `state` | `not_found`、`submitted`、`queued`、`running`、`succeeded`、`failed` 或 `cancelled`。等待即时响应时可以是 `submitted`。 |
| `task_id` | 命中时返回。未受理、未命中和其他应用的任务均返回 `not_found`，不创建任务或发起推理。 |
| `upstream_cancel` | `available` 可请求上游取消，`unsupported` 当前没有上游取消接口，`stopped` 上游已确认停止，`ended` 已有最终结果，`unknown` 尚无法确认。 |
| `usage_status`、`usage` | `reported` 随附账本已收到的用量。未收到时为 `unknown`，省略 `usage`。后续可再查，始终未收到时不能推断为零。 |

查询不返回提示词或模型输出。应用自行决定停止等待的时机，提交本地结果后应忽略迟到的模型输出。

`quota.query`：

```json
{
  "method": "quota.query",
  "params": {
    "capability": "audio",
    "method": "audio.asr"
  }
}
```

Response：

```json
{
  "quota": {
    "state": "normal",
    "remaining_request_units": 1000,
    "remaining_cost": {
      "amount": 12.5,
      "currency": "USD"
    },
    "reset_at": "2026-04-26T00:00:00Z"
  }
}
```

`quota.state` 的值为 `normal`、`near_limit`、`exhausted` 或 `unknown`。未配置本地额度、Provider 不支持余额查询或额度查询失败时返回 `unknown`，不因此拒绝推理；只有明确的 `exhausted` 或明确超过已配置预算时才限制对应候选。`quota.query` 是只读查询，不为调用方分配额度。

`provider.list`：

```json
{
  "method": "provider.list",
  "params": {
    "method": "chat.completions.create"
  }
}
```

响应返回读取到的 settings revision，以及包含 disabled 实例在内的强类型 Provider Instance 列表。认证状态只暴露模式、credential kind 和是否已配置，不返回 secret 或 credential reference：

```json
{
  "providers": [{
    "provider_instance_name": "openai-main",
    "provider_type": "cloud_api",
    "provider_profile_id": "openai",
    "protocol_adapter_id": "openai-responses",
    "base_url": "https://api.openai.com/v1",
    "enabled": false,
    "auth": {
      "mode": "api_key",
      "credential_kind": "bearer",
      "configured": true
    },
    "inventory": {
      "state": "disabled",
      "model_count": 0
    },
    "health": {
      "state": "disabled"
    }
  }],
  "settings_revision": 12,
  "inventory_revision": "inventory-42"
}
```

管理员把 Provider 标记为故障后，该实例多一个 `"marked_faulty": true`（未标记时不输出）。标记用 `provider.update` 的 `marked_faulty: true | false` 设置，只改这一项时不重新校验 Provider 连接。被标记的 Provider 仍参与路由和用途表，但不再收到请求，语义见 [aicc_router.md §9.6](aicc_router.md#9-fallback-与失败处理)。

`provider.health`：

```json
{
  "method": "provider.health",
  "params": {
    "exact_model": "gpt-5.5@openai_primary"
  }
}
```

### 2.10 `routing.get` / `routing.update`

`routing.get` 的 request 是空对象，response 返回读取到的 settings revision 与完整 `AiccRouteOverlay`：

```json
{
  "settings_revision": 12,
  "routing": {
    "provider_weights": {
      "openai-main": 1.5
    }
  }
}
```

`routing.update` request 携带读取时的 revision 与新的完整 Provider 权重表：

```json
{
  "settings_revision": 12,
  "provider_weights": {
    "openai-main": 1.5
  }
}
```

`provider_weights` 是完整替换，不是 merge 或 patch；空对象表示清空。成功响应返回 `ok`、更新后的 revision 和完整 routing overlay。revision 冲突使用 `settings_revision_conflict`。

`routing` 就是 settings 文档 `services/aicc/settings` 的 `routing` 字段（原名 `session_config`），也是用途表的管理员层：`usecases` 由 `routing.usecase.set {target: "zone"}` 修改（§2.12），`provider_weights`、`routing_commands` 是管理员的高级调权手段，只影响默认展开。`routing.preview` 可传与 `routing.usecases` 相同的 `view`，默认使用 `self`。

### 2.11 `service.reload_settings`

`service.reload_settings` 用于从 `services/aicc/settings` 重新加载 Provider Instance 配置，也是唯一有效的管理面 reload method。`buckyos-api::aicc_client` 直接更新为调用该 method；删除 `reload_settings`、`reaload_settings`、`service.reaload_settings` 等旧名称、兼容别名和错误拼写。

语义：

1. 新配置先完整解析和校验，校验成功后再原子替换 Router / Provider registry 的可见快照。
2. 进行中的请求继续使用启动时已经选定的 Provider 和 route decision，不受本次 reload 影响。
3. reload 失败不得污染旧配置；返回失败原因并保持旧配置继续服务。
4. 新请求只能看到旧快照或新快照，不允许看到半更新状态。
5. Provider 连接池、health cache 等运行时状态可以延迟收敛，但不得改变已经启动的 task 归属。

### 2.12 用途表、路由策略组与实体绑定

用途（usecase）是逻辑目录里 kind 为 `task` 的 29 个入口（`decision`、`llm.chat` … `agent_runtime.computer_use`），另有一行兜底 LLM `llm.fallback`。每个用途路由到一个精确模型，每一格（模型、“不可用时”策略）由设了它的最高一层决定。设计见 [aicc_router.md §11](aicc_router.md#11-用途表与配置层次)、[§12](aicc_router.md#12-控制面设计)；共享类型在 `buckyos-api/src/aicc_routing.rs`。

这些方法对所有能使用 AI 的用户开放（AICC 信息的 `read` 权限）；用户管理自己的用户层、策略组和 App 绑定，也可以查看分配给自己的策略组。管理员可以列出全部用户分配并更改用户分配。写 Zone 层另需 settings 的 `write` 权限。

| method | 请求 | 响应 |
|---|---|---|
| `routing.usecases` | `{view?: "self" \| "zone" \| "group:<id>" \| "app:<app_id>", without_provider?}`；`view` 缺省为 `self`，`zone` 只有管理员能看；`without_provider`（管理员）表示假设删除或停用该 Provider 后的表 | `{view, revision, settings_revision, fallback_llm_enabled, can_edit, rows}` |
| `routing.usecase.set` | `{target: "zone" \| "user" \| "group:<id>", usecase, model?, on_unavailable?, enabled?, clear?: ["model" \| "on_unavailable"], revision}` | `{ok, revision}` |
| `routing.groups.list` | `{}` | `{groups: [{group_id, name, usecases, version, updated_at_ms, app_ids}]}` |
| `routing.groups.create` | `{name, usecases?}` | `{group}` |
| `routing.groups.update` | `{group_id, version, name?, usecases?}` | `{group}` |
| `routing.groups.delete` | `{group_id, version}`（同时删除它的 App 和用户绑定） | `{ok}` |
| `routing.bindings.list` | `{}` | `{bindings: [{app_id, group_id}], user_bindings: [{user_id, group_id, group_name}]}` |
| `routing.bindings.set` | `{app_id, group_id}` 或 `{user_id, group_id}`。管理员可把自己拥有的组分配给指定用户 | `{ok}` |
| `routing.bindings.remove` | `{app_id}` 或 `{user_id}` | `{ok}` |

`routing.usecases` 的 `rows` 是 29 个用途加 `llm.fallback` 一行，每行：

| 字段 | 说明 |
|---|---|
| `usecase`、`api_type` | 用途与它的 API 类型 |
| `model`、`model_source` | 这个视角下现在路由到的精确模型；来源 `default`、`zone`、`user`、`group:<id>` 或 `fallback_llm`（由兜底 LLM 提供） |
| `on_unavailable`、`on_unavailable_source` | `none`（默认）/ `same_model` / `not_pricier` / `next_model`，及其来源层 |
| `model_locked`、`on_unavailable_locked` | 管理员层锁定了这一格 |
| `layers[]` | 各层自己的值：`{layer, model?, model_locked, model_state?, on_unavailable?, on_unavailable_locked, enabled?}`；`model_state` 为 `available` / `missing` / `not_permitted` / `unsuitable`，后三种时路由跟随下一层 |
| `fallback_to`、`fallback_note` | 假设当前模型的 Provider 不可用时策略会换到的模型；没有时的原因 `no_known_cheaper_model` / `no_other_model` / 错误文本 |
| `coverage`、`coverage_reason` | `covered` / `fallback_llm` / `uncovered`；未覆盖的原因 `no_model_for_api_type` / `requirements_unmet` |
| `detail` | 路由错误原文，只给管理员 |
| `enabled` | 只在 `llm.fallback` 一行：兜底 LLM 是否打开 |

`routing.usecase.set` 的规则：

1. `revision` 是 `routing.usecases` 对应视角返回的 `revision`：`zone` 为 settings revision，`user` 为用户层版本（还没有时为 `0`），`group:<id>` 为该组版本。不一致返回 `settings_revision_conflict`。
2. `model` 必须是精确模型 `model@provider`：在库存里、API 类型与用途一致、满足用途的硬要求（`llm.fallback` 除外）、对调用者可见。
3. `model` / `on_unavailable` 可写成值或 `{value, locked}`；只有 `target = "zone"` 可以 `locked`。`enabled` 只用于 `llm.fallback`，只能写 `zone`。
4. `clear` 把这一格恢复为跟随下一层。

请求侧：`route.resolve` 与三个 Helper 的 `route_group` 选择会话绑定的组（§2.1）；App 绑定由 AICC 按 `(调用者用户, 调用者 app_id)` 自动查找。同时命中时会话绑定优先。

### 2.13 故障标记、覆盖预演、用量与事件

- **标记为故障**：`provider.update {provider_instance_name, settings_revision, marked_faulty}`；`ProviderInstanceView.marked_faulty`（§2.9）。被标记 Provider 上的模型不会被调用：用途配置了“不可用时”策略时直接改用备选，否则立即返回 `no_provider_available`，`details` 为 `{reason: "marked_faulty", provider_instance_name, exact_model}`。
- **添加 Provider 时的用途覆盖**：`provider.validate` 的响应用 `usecase_coverage` 取代原来的 `routing_candidates`，列出整个 Zone 29 个用途在加上这个 Provider 前后的变化：`[{usecase, before?, before_coverage, after?, after_coverage}]`，覆盖状态为 `covered` / `fallback_llm` / `uncovered`。删除或停用前的预演用 `routing.usecases {without_provider}`。
- **用量**：`AiccUsageEvent.fallback_from` 是被“不可用时”策略替换掉的精确模型；用量只记在实际执行的模型上。`usage.query` 的过滤条件 `fallback_only: true` 只返回这类用量。
- **事件**（`events.list` 的 kind）：`unavailable_fallback`（一次策略切换：`from`、`to`、`policy`、`reason`、`usecase`、`task_id`）、`provider_marked_faulty`、`provider_fault_cleared`、`usecase_model_missing` / `usecase_model_recovered`（管理员层为用途选的模型离开 / 回到库存，配置保留）、`usecase_updated`（管理员层的用途被修改）。

---

## 3. 通用数据结构

### 3.1 ResourceRef

```json
{
  "kind": "named_object",
  "obj_id": "chunk:..."
}
```

Rust enum 到 JSON 的正式映射必须使用：

```rust
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ResourceRef {
    Url { url: String, mime_hint: Option<String> },
    Base64 { mime: String, data_base64: String },
    NamedObject { obj_id: ObjId },
}
```

因此 JSON tag 必须是 `url`、`base64`、`named_object`，不得使用 Rust variant 名 `Url`、`Base64`、`NamedObject`。

`base64` 是输入和 Adapter 解码中间态，不是最终输出形态。Adapter 解析 provider 响应后，AICC 必须在结果持久化边界把所有内联二进制写入对象存储，并把 typed output、`artifacts`、`provider_state` / `provider_states` 中的对应字段替换为 `named_object`。最终结果优先使用 `named_object`；只有已登记来源、有效期和访问策略且当前不需要下载内容的 Provider URL 可以保留为 `url`。TaskMgr result 的任何位置不得出现 `ResourceRef::Base64`、裸 base64 或 data URL。

物化即保留：每个写入对象存储的结果在同一次写入里绑定进调用用户的 AICC 桶，绑定失败即写入失败。桶由 `services/aicc/spec` 声明（`buckyos_api::aicc_bucket_decls`），归属是请求的归属用户（`AuthorizedCaller.tenant_id`：用户本人、Agent 的 owner、`on_behalf_of` 的用户；无委托的系统服务调用归属其设备主体）：

| 桶 | 档位 | 内容 |
|---|---|---|
| `user/aicc/<user>/outputs` | `data` / `temp`，7 天 | 调用的结果（图片、音频、视频、embedding JSON） |
| `user/aicc/<user>/inputs` | `data` / `temp`，1 天 | 为调用上传或由输入派生的文件：Desktop AI Center 上传（浏览器 finalize 时 `auto_bind`）、为只收 URL 的 Provider 发布的 inline 输入、视频素材变换 |

key 为 `<app>/<对象 id 前 16 位>/<name>`，`<app>` 是调用的业务 App（直接调用为 AppId / AgentId，系统 UI 或系统服务为 `system:<service>`）。业务 App 不是 `system:*` 时，AICC 首次为它写入时给该用户桶授 `{grantee: app, prefix: "<app>/", actions: [read]}`：App 会话（含 Agent 运行时）只能读到自己的前缀，用 `bucket.copy` 把要长期保留的结果复制进自己的桶（不传输字节）；同一用户的其它 App 读不到。结果里的引用：`AiArtifact.metadata.bucket_ref` 与 `extra.materialized_artifacts[] = {obj_id, name, mime, bucket_ref}`，`bucket_ref` 为 `obj://bucket/user/aicc/<user>/<bucket>/<key>`（`bucket_ref` 是保留 metadata key，Provider attributes 不得写入）。输入 Lease `aicc:input:*`（24h 续租）照旧保护请求期间读取的输入对象。

物化后执行两道公共门禁：第一道验证本次被物化的 payload 没有以其它字符串副本残留；第二道按 `runner_complete` 的实际 `{ result: { output } }` 包装计算 JSON 大小，必须低于 kRPC 1 MiB 上限并保留 64 KiB envelope 余量。大小门禁位于 usage/billing 和 staging 之前，并在 staged result recovery/commit 时重复执行。超限属于明确的任务失败，不能让任务停留在 Accepted/running；错误 `details` 带 `serialized_bytes`、`max_bytes`、`finish_reason`、`output_tokens`。新得到的 LLM 结果超限标 `retriable`：它只是一次采样（例如失控的重复生成），调用方重发通常就能得到正常结果；其它能力的结果和 recovery 时的暂存结果再做一次也一样大，不可重试。

这里的 1 MiB 是 **TaskMgr** 的 kRPC 上限。AICC 服务自己接收请求的上限是 32 MiB（`AICC_MAX_RPC_BODY_SIZE`），超过仍返回 `413 Payload Too Large`。

AICC 在创建 TaskMgr 任务前，按以下顺序决定输入快照的内容。

1. typed inference 和 Helper 都接受可选布尔值 `task_options.omit_input`。设为 `true`，或规范请求中包含 `ResourceRef::Base64`、`ResourceRef::Url` 时，无论大小都省略 `input.request.request`。`input.request.request_summary` 仅包含 `reason: "sensitive"`、`bytes` 和 `fingerprint`。显式传 `false` 不能取消资源保护。任务仍保留租户和 `trace_id` 等关联信息，调用方不应把隐私内容放在标识中。
2. 使用个人音色时，摘要隐去旁白。
3. 其余规范请求序列化后 ≤ 256 KiB 时原样写入 `input.request.request`。超过该值时只写统计摘要，包含 `bytes`、`fingerprint`、`messages.count/by_role`、工具名、标量 `params` 和 `provider_state_bytes`。

要求省略输入的应用应先发不含用户内容的 `route.resolve`，仅在响应中 `supports_task_input_omission` 为 `true` 时发送带 `task_options.omit_input: true` 的推理请求。缺失或为 `false` 时停止提交。AICC 仍以原始规范请求计算幂等指纹。同一请求的快照确定，改变省略选项后应使用新幂等键。

第 1 类任务向 TaskMgr 报告失败时只传错误码和可重试标志。进度保留状态，流式增量只投影已识别的文本与索引，不转发原始事件、工具参数或中间媒体。应用仍能获取完整的最终业务结果和用量。该约定不清理历史任务，也不控制 `INFO` 诊断日志、AICC 自身的执行与恢复记录或第三方 Provider 的数据留存。

跨 Zone 使用另一个 AICC 作为 Provider 时，合同版本 3 开始支持转发 `task_options.omit_input: true`。预检会检查选定上游的合同版本，编码实际请求时再次检查。版本未知或过旧时，不向该上游发送显式要求省略输入的请求。父任务 ID 只在本地使用。

当 `obj_id` 指向 FileObject 时，AICC 从 FileObject meta 获取资源属性：

| meta 字段 | 说明 |
|---|---|
| `media_type` | MIME 类型，如 `image/png`、`audio/mpeg`、`application/pdf`。 |
| `size_bytes` | 对象字节数。 |
| `digest` | 内容 digest。 |
| `attributes` | 宽高、时长、页数、文件名、标签等扩展 metadata。 |

AICC 不再定义 `modality` 字段。需要区分图片、音频、视频、文档、tensor 等类型时，优先由 method schema 和 `media_type` 推导。

### 3.2 `AiMessage`（content-block 模型）

LLM 消息统一使用 content-block 形态的 `AiMessage`，对齐 Anthropic content block，并能 round-trip OpenAI Responses item 与 Gemini part：

```rust
pub struct AiMessage {
    pub role: AiRole,           // system | user | assistant | tool | developer
    pub content: Vec<AiContent>,
}

#[serde(tag = "type", rename_all = "snake_case")]
pub enum AiContent {
    Text { text: String },
    Image { source: ResourceRef },
    Document { source: ResourceRef, title: Option<String> },
    ToolUse { call_id: String, name: String, args: HashMap<String, Value> },
    ToolResult { call_id: String, content: Vec<AiToolResultContent>, is_error: bool },
    Thinking { source: ProviderStateCoordinate, summary: Option<String>, text: Option<String>, provider_metadata: Option<Value> },
    ProviderState { source: ProviderStateCoordinate, provider: String, value: Value },
}
```

`ProviderState.source` 是状态来源坐标，固定为
`<provider_profile_id, adapter_type, origin_provider, origin_model>`。它不包含
Provider Instance、Base URL 或 API Key：多个实例只要 Provider Profile、Adapter、原厂和原始模型均相同，
就处于同一状态坐标；同一 Profile 暴露多个兼容协议时由 `adapter_type` 区分。Profile ID
会随 ProviderState 持久化，因此原 Provider Instance 删除后仍可判断跨 Provider 转换。
`provider` 仅标识 opaque payload 的 wire 格式 namespace，原生 item 类型继续由
`value` 自描述。

JSON 形态（注意图片块是 `type:image` + `source`，不再是 `type:resource` + `resource`）：

```json
{
  "role": "user",
  "content": [
    { "type": "text", "text": "请解释这张图。" },
    { "type": "image", "source": { "kind": "named_object", "obj_id": "chunk:image" } }
  ]
}
```

落地约束：

1. `messages[].content` 是 `Vec<AiContent>` content-block 数组。最常见的纯文本消息用单个 `text` block 表达（`AiMessage::text(role, "...")`）。
2. `role` 是 `AiRole` 枚举（snake_case 序列化）。`tool` 是 IR 内部承载 tool result 的角色，`developer` 是 OpenAI Responses 原生角色；Provider Adapter 在 lowering 时改写为各 provider 原生形态。
3. `tool_use` / `tool_result` 用 `call_id` 关联；`tool_result.content` 只允许 `text` / `image` / `document` 三类子块。
4. `thinking` 承载扩展思考；`provider_state` 承载无法跨协议抽象、但需要 round-trip 的原生项。这里的“原样”指协议语义和字段顺序可逆，不允许复制内联二进制：已知媒体字段在 decode 时替换为 `ResourceRef`，物化后保存 `named_object`，同坐标 lowering 时按该字段的官方 wire 形态恢复 bytes/base64。lowering 仅在 `source` 四元组与目标四元组完全一致时还原；不一致时必须转换为目标可接受结构。当前通用转换只提取公开文本、摘要、拒绝说明或规范化内容，无法安全转换的 opaque 块跳过。不得读取加密状态或伪造目标私有状态。`thinking` 同样带 `source` 四元组，AICC 在每次响应（Immediate / Stream / Native Task）上与 `provider_state` 一起绑定；调用方原样回传即可，缺省为 unbound。编码请求前统一过滤：`source` 与目标四元组完全一致的 `thinking` 原样回放，其它来源或 unbound 的 `thinking` 静默丢弃（不报错、不降级为文本或 `reasoning_content`），只剩 thinking 的消息整条去掉。与 `thinking` 对应的原生推理项（OpenAI Responses 的 `reasoning`、Gemini Interactions 的 `thought`）按同样规则过滤。四元组包含 provider 实例，同一模型换 provider 实例（如官方 Anthropic 与 OpenRouter）也视为不同来源。过滤只取决于坐标，因此“不可用时”策略换到备选模型或之后回到原模型时，发给同一目标的前缀在多次请求之间保持稳定。
5. 多模态内容直接进入 `content` 数组，不引入 `messages_v2` 等并行通道。
6. Provider 响应中的一个原生历史单元可以同时产生 provider-neutral block 和紧邻的 `ProviderState`。两者不是两份待发送内容：同四元组回放时原生状态是权威表示并替代对应 canonical block；跨实例、原厂或模型时由源坐标到目标坐标执行转换，不能仅凭 namespace 直传。
7. tool result 的 canonical `call_id` 必须能关联此前的 `tool_use`。若目标协议还要求函数名，Adapter 必须从同一历史中的 `tool_use` 恢复并校验名称，不能把内部生成的占位 ID 或缺失名称发送给 Provider。
8. 每条 canonical `tool` 消息只包含一个 `tool_result`；同一 assistant 消息的多个工具结果通过连续多条 `tool` 消息回传。Claude Adapter 将这些消息合并为一条原生 `user` 消息，按输入顺序保留全部结果，并检查结果与前一轮工具调用一一对应；缺失、重复、未知 ID 或结果之间插入其他角色消息仍属非法。参见 [Claude 并行工具协议](https://platform.claude.com/docs/en/agents-and-tools/tool-use/parallel-tool-use)。

### 3.3 Generation Parameters

```json
{
  "temperature": 0.7,
  "top_p": 1.0,
  "max_output_tokens": 2048,
  "seed": 12345,
  "stop": ["</final>"],
  "output": {
    "media_type": "application/json"
  }
}
```

输出格式相关字段统一放在 `output` 子结构：

```json
{
  "output": {
    "media_type": "image/png",
    "size": "1024x1024",
    "sample_rate": 44100,
    "fps": 24
  }
}
```

其中 `media_type` 通用于文本、图片、音频和视频；`size` 仅用于图片（文生图的尺寸写在顶层 `size`，见 §8.0）；`sample_rate` 仅用于音频；`fps` 仅用于视频。

### 3.4 Usage

```json
{
  "input_tokens": 1024,
  "output_tokens": 512,
  "total_tokens": 1536,
  "cache_read_input_tokens": 300,
  "cache_write_input_tokens": 0,
  "reasoning_tokens": 128,
  "image_units": 1,
  "audio_seconds": 12.4,
  "video_seconds": 8,
  "request_units": 1,
  "reported_cost": 0.0123,
  "cost": {
    "amount": 0.0123,
    "currency": "USD"
  }
}
```

这些字段都是可选字段，但成功结果必须至少包含一种用量。完整字段以 `buckyos_api::AiUsage`
为准：token 各维度（缓存读写、推理、音频 / 图片 / 视频输入输出 token），`image_units`、
`audio_seconds`、`video_seconds`、`reference_images`、`request_units`、`characters`，
算力秒 `compute_seconds`、百万像素 `megapixels`，以及 `reported_cost`、`cost`。

厂商在响应里报出的费用，协议客户端只写进 `reported_cost`（一个数，不带币种）；币种和语义来自
Provider Rules 的 Provider 级 `reported_cost {currency, semantics}` 声明，没有声明的 Provider 报的数不计入。
`cost` 由执行层在完成时写入：有声明时取 `reported_cost`，否则用固定在任务上的定价快照按用量计算；
Credit 再按价目表条目（优先）或 `credit_rates` 折算，见 [aicc_user_policy.md](aicc_user_policy.md) §3。
视频 token 包含在输入 / 输出 token 里，按普通 token 价计（`Pricing` 没有视频 token 单独的费率）。
缓存读取 token 按 `cache_input_token` 结算，没有缓存价时回退普通输入价。媒体 provider 在响应可确认时
上报实际图片数或音视频秒数；语音识别的协议没给时长时，执行层用输入音频实测的时长补上
（字节不在本进程、按 URL 交给 Provider 时不补），其余情况仅保留 `request_units`，不猜测时长。

### 3.5 Bounding Box

```json
{
  "format": "xywh",
  "unit": "px",
  "x": 120,
  "y": 80,
  "width": 300,
  "height": 600
}
```

`unit` 可为 `px` 或 `relative`。`relative` 范围为 `[0, 1]`。

### 3.6 Mask

```json
{
  "format": "rle",
  "size": [1024, 1024],
  "counts": "..."
}
```

支持：

| format | 说明 |
|---|---|
| `rle` | COCO-style run length encoding。 |
| `polygon` | 多边形点集。 |
| `bitmap_resource` | 通过 `ResourceRef::NamedObject` 引用 bitmap mask，mask 属性来自 FileObject meta。 |

### 3.7 Route Trace

每个 typed inference 与 Helper 响应的 `route_trace`、`route.resolve` 响应的 `route_trace` 以及 task data 中的 route trace 使用同一结构（`buckyos-api` 的 `RouteTrace`），便于日志、debug 工具和 UI 解析：

```json
{
  "attempts": [],
  "final_model": "gpt-5.5-mini@sn",
  "fallback": {
    "kind": "unavailable",
    "from": "gpt-codex-5.2@openai",
    "to": "gpt-5.5-mini@sn",
    "policy": "next_model",
    "reason": "timeout"
  },
  "usecase_layer": "app_group",
  "route_group_ignored": true
}
```

- `final_model` 是实际执行的精确模型。
- `usecase_layer` 只在请求的是用途时出现，是选出模型的那一层的类型（[aicc_router.md §11.2](aicc_router.md#11-用途表与配置层次)），不带组 ID：`default`（没有层设可用的模型，按逻辑目录默认展开）、`zone`（管理员层）、`user_group`（分配给该用户的策略组）、`user`（用户自己的设置）、`app_group`（用户绑定到调用 App 的组）、`route_group`（请求 `route_group` 指定的组）。同一个组既是 App 的组又被请求指定时报 `route_group`。按“不可用时”策略换了模型时，仍报原来选模型的那一层，换模型看 `fallback`；由兜底 LLM 提供时报 `llm.fallback` 的那一层。
- `route_group_ignored` 只在为 `true` 时出现：请求的 `route_group` 不存在或不属于调用者，按没传处理。两种情况返回相同，不泄露别人的组。
- 请求带了有效的 `route_group` 时：`usecase_layer = "route_group"` 表示组生效；其他值表示组里没给这个用途设模型，或组里的模型对这次请求不可用（不在库存、被隐藏或不满足要求），由下层决定。调用方据此区分四种情况：没传组（调用方自己知道）、组生效、组有效但这个用途沿用其他层、组被忽略。
- 响应结构对未知字段宽容：`buckyos-api` 的 `RouteTrace`、`RouteTraceAttempt`、`RouteFallback` 解析时忽略不认识的字段，以后可以加字段；请求结构仍拒绝未知字段。0.7.0 的 `buckyos-api` 还会拒绝 `route_trace` 里的未知字段，用它解析新版 AICC 响应的 Rust 调用方需要升级；WebSDK 不受影响。
- `fallback` 只在回答不是来自用途自己的模型时出现：
  - `kind = "coverage"`：用途没有模型，由兜底 LLM 提供；`from` 是用途（如 `llm.plan`），`to` 是 `llm.fallback`。使用它的会话应显示警告。
  - `kind = "unavailable"`：原模型按“不可用时”策略被替换；`from` 是失败的精确模型，`to` 是实际使用的精确模型，`policy` 是策略，`reason` 是触发类别（如 `timeout`、`provider_unavailable`、`model_unavailable`、`upstream_quota_exhausted`、`quota_denied`、`marked_faulty`）。
- `attempts` 预留给逐次尝试记录（`step`、`exact_model`、`started_at`、`ended_at`、`outcome` = `succeeded` / `failed` / `skipped`、`error_code`、`fallback_reason`），当前实现返回空数组。

详细 trace（候选、过滤原因、用途来源层等）见 [aicc_router.md §13](aicc_router.md#13-可解释性与-trace)，由 `trace.query` 和 `routing.preview` 的 `explain` 返回。

---

## 4. Method 总览

本表只描述协议规范。当前实现进度不在规范正文维护，应迁出到实现 tracker 或 release note。

| typed method | api_type | 默认逻辑目录 | 默认任务模式 |
|---|---|---|---|
| `chat.completions.create` | `llm` | `llm.chat` / `llm.*` | sync 或 async |
| `embedding.text` | `embedding.text` | `embedding.text` | sync 或 async |
| `embedding.multimodal` | `embedding.multimodal` | `embedding.multimodal` | sync 或 async |
| `decision.evaluate` | `decision` | `decision` | immediate |
| `rerank` | `rerank` | `rerank` | sync |
| `images.generate` | `image.txt2img` | `image.txt2img` | sync 或 async |
| `image.img2img` | `image.img2img` | `image.img2img` | sync 或 async |
| `image.inpaint` | `image.inpaint` | `image.inpaint` | sync 或 async |
| `image.upscale` / `image.bg_remove` | `image.upscale` / `image.bg_remove` | 同 api_type | sync 或 async |
| `vision.ocr` / `vision.caption` / `vision.detect` / `vision.segment` | 同名 api_type | 对应 `vision.*` | sync 或 async |
| `audio.tts` | `audio.tts` | `audio.tts` | sync 或 async |
| `audio.asr` | `audio.asr` | `audio.asr` | sync 或 async |
| `audio.caption` | `audio.caption` | `audio.caption` | sync |
| `audio.music` / `audio.enhance` | `audio.music` / `audio.enhance` | 同 api_type | async 或 sync |
| `video.generate` / `video.edit` | 同名 api_type | 对应 `video.*` | async |
| `video.extend` / `video.upscale` | `video.extend` / `video.upscale` | 同 api_type | async |
| `agent.computer_use` | `agent.computer_use` | `agent_runtime.computer_use` | session async |

命名规范：`method`、`api_type` 和 logical path 是三个独立值域。`method` 只使用本表名称，`api_type` 只使用 `ApiType` 的序列化值，logical path 以冻结逻辑目录契约为准。三者即使文本相同也承担不同职责，调用端和测试不得互相替代，也不得通过字符串相等或前缀关系推导彼此。

---

## 5. LLM API

### 5.1 `chat.completions.create`

用途：通用对话、Agent plan/code/reason/summary、VQA、多模态聊天、工具调用。

数据面字段直接挂在 `params` 上：`exact_model`、`messages`、`tools`、`response_format`、generation parameters、idempotency 和 task options。Provider-specific 参数由 Provider Rules 生成，不属于调用协议。

```json
{
  "messages": [
    {
      "role": "developer",
      "content": [
        { "type": "text", "text": "You are a coding assistant." }
      ]
    },
    {
      "role": "user",
      "content": [
        { "type": "text", "text": "解释这张图。" },
        { "type": "image", "source": { "kind": "named_object", "obj_id": "chunk:image" } }
      ]
    }
  ],
  "tools": [
    {
      "type": "function",
      "name": "get_weather",
      "description": "Get weather by city.",
      "args_json_schema": {
        "type": "object",
        "properties": {
          "city": { "type": "string" }
        },
        "required": ["city"],
        "additionalProperties": false
      }
    }
  ],
  "response_format": {
    "type": "json_schema",
    "json_schema": {
      "name": "answer",
      "schema": {
        "type": "object",
        "properties": {
          "summary": { "type": "string" }
        },
        "required": ["summary"],
        "additionalProperties": false
      }
    }
  }
}
```

Response mapping：

`chat.completions.create` 返回 `LlmChatInvokeResponse`，assistant 输出使用 content-block `message: AiMessage`。`text`、`tool_use`、`thinking` 和 opaque `ProviderState` 必须保持原始顺序；存在匹配当前 adapter 的 ProviderState 时优先原样 replay，并替代其对应的 canonical 表示，不能重复发送；否则从 provider-neutral blocks lowering。foreign ProviderState 中，decode 时已拆出规范块的原生项（`message`、`reasoning`、`function_call`、`model_output`、`thought`，只按 `type` 判断）在编码入口丢弃，由规范块代表，不再降级为文本，否则正文会发两遍、推理会变成可见文字；只剩这些项的消息整条去掉。其余 foreign ProviderState 按三档策略处理：匹配目标 namespace 时还原，可安全抽取公开文本时降级为普通文本，无法降级时跳过。OpenAI/OpenRouter Responses 的 completed output item 和 Gemini Interactions 的 completed step 都属于必须无损回放的原生历史。

换模型（用途表语义，由 `route.resolve` / helper 承载，数据面 `chat.completions.create` 自身从不换模型）：

1. 所有用途默认 `on_unavailable = none`，不切换；用途设置了“不可用时”策略时，Helper 在 Provider 不可用时最多换一次，见 [aicc_router.md §9](aicc_router.md#9-fallback-与失败处理)。
2. 备选同样满足原用途的硬要求，例如 `llm.vision` 必须硬过滤 `vision=true`（在逻辑模型定义 `min_line` 中表达）。
3. 七个 LLM 用途没有任何模型时，兜底 LLM 打开后由 `llm.fallback` 提供；这时只带请求自身的硬要求，不带原用途的门槛，响应的 `route_trace.fallback.kind = "coverage"`。

AICC 不定义 `llm.completion`。纯文本 completion 由调用方构造单条 user message 后调用 `chat.completions.create`；服务端不保留旧 Completion schema、method alias 或自动转换入口。

---

## 6. Embedding API

### 6.1 `embedding.text`

用途：文本、代码、文档 chunk embedding。

Request：

```json
{
  "items": [
    { "type": "text", "text": "hello world", "id": "item-1" },
    {
      "type": "resource",
      "id": "doc-1",
      "resource": {
        "kind": "named_object",
        "obj_id": "chunk:doc"
      }
    }
  ],
  "chunking": {
    "strategy": "auto",
    "max_tokens": 800,
    "overlap_tokens": 80
  },
  "embedding_space_id": null,
  "dimensions": 1024,
  "normalize": true,
  "prefer_artifact": "auto"
}
```

`prefer_artifact` 可为 `true`、`false`、`auto`。`auto` 时，`items > 100` 或预估 response body 超过 1MB 必须走 artifact；小于阈值时可直接返回 inline response。

小批量 response：

```json
{
  "data": [
    {
      "index": 0,
      "id": "item-1",
      "embedding": [0.0123, -0.0456],
      "embedding_space_id": "bge-m3:1024:cosine:normalized:v1"
    }
  ]
}
```

大批量 response：

```json
{
  "data_resource": {
    "kind": "named_object",
    "obj_id": "chunk:embeddings"
  }
}
```

Response mapping：

1. 小批量数据放 `AiResponseSummary.extra.embedding`。
2. 大批量数据生成 `AiArtifact`，resource 使用 `NamedObject`。
3. `rows`、`dimensions`、`embedding_space_id` 必须进入结果 FileObject meta。

换模型：

1. 默认不切换；只有用途设置了“不可用时”策略才换。
2. 如果 request 指定 `embedding_space_id`，换后的模型必须产出相同 space。
3. 已存在向量索引查询时，禁止换到不同 space 的模型。

### 6.2 `embedding.multimodal`

用途：CLIP / SigLIP 类跨模态 embedding。

Request：

```json
{
  "items": [
    {
      "id": "pair-1",
      "text": "a red car",
      "image": {
        "kind": "named_object",
        "obj_id": "chunk:image"
      }
    }
  ],
  "dimensions": 1408,
  "normalize": true
}
```

Response 与 `embedding.text` 相同。换模型同样必须保证 embedding space 兼容。

---

## 7. Rerank API

### 7.1 `rerank`

用途：Cross-encoder / late interaction 文档重排序。

Request：

```json
{
  "query": "What is the refund policy?",
  "documents": [
    {
      "id": "doc-1",
      "text": "Refunds are available within 30 days.",
      "metadata": { "source": "policy.md" }
    },
    {
      "id": "doc-2",
      "resource": {
        "kind": "named_object",
        "obj_id": "chunk:doc-2"
      }
    }
  ],
  "n": 5,
  "return_documents": false
}
```

Response：

```json
{
  "results": [
    {
      "index": 0,
      "id": "doc-1",
      "score": 0.98
    }
  ]
}
```

Response mapping：结果直接放入 typed `RerankResponse.results`；每项保留输入 document 的 `id`、原始 `index`、`score` 及可选 `document`，不再经过通用 `AiResponseSummary.extra`。OpenRouter 使用官方 `POST /api/v1/rerank`，Provider 返回的 index 必须映射回原请求 document ID。

换模型：默认不切换。不同 reranker 分数不可直接比较，“不可用时”策略换模型后只允许在同一任务内重跑，不允许和旧分数混排。

---

## 8. Image API

### 8.0 参数位置、尺寸写法与各渠道的映射

| 参数 | 文生图（`images.generate`、`helper.text_to_image`） | 图生图（`image.img2img`） |
|---|---|---|
| 提示词 | `prompt` | `prompt` |
| 参考图 | 无 | `images` |
| 尺寸 | 顶层 `size` | `output.size` |
| 比例 | `aspect_ratio` | `aspect_ratio` |
| 负面提示词、质量、种子 | `negative_prompt`、`quality`、`seed` | 同左 |
| 张数、风格 | `n`、`style` | 无 |
| 变换强度 | 无 | `strength` |
| 输出格式 | `output.media_type` | 同左 |

**尺寸写法在契约入口统一规整一次**：服务端收到的请求都经 `AiccCall::from_method_and_params` 进入各类型的 `from_json`（`buckyos-api` 的 `aicc_client.rs`），在那里规整；SDK 发送前不重复校验，协议客户端只看到规范值，只负责转成自家的 wire 写法（例如百炼的 `W*H`）。

- `size`、`output.size`：`WxH`、`WXH`、`W*H`（正整数）统一成小写的 `WxH`；K 档位统一成大写（`2k` → `2K`，可带一位小数，如 `0.5K`）；`auto` 原样保留。其它写法（包括不带 K 的单个数字）报 `invalid_request`，`details.field` 是 `/size` 或 `/output/size`。文生图的 `output.size` 也照此规整，但协议客户端只读文生图的顶层 `size`。
- `aspect_ratio`：`W:H`，两边是 1–100 的整数，约分前后都接受（`16:9`、`32:18`），原样保留，不改写。其它写法报 `invalid_request`，`details.field` 是 `/aspect_ratio`。
- 同时给了像素尺寸和 `aspect_ratio` 时，两者比例的相对误差（|W/H − w/h| ÷ (w/h)）超过 5% 报 `invalid_request`：`details.field` 是尺寸所在的字段，`details.expected.aspect_ratio` 是要求的比例，`details.actual` 是规整后的尺寸。K 档位和 `auto` 不表示比例，不参与比较。

**可选调参项**（`quality`、`seed`、`negative_prompt`、`aspect_ratio`、`strength`、`style`、`n`）：渠道不支持就忽略并打 warn，不报错（[how_to_add_provider.md](maintenance/how_to_add_provider.md) 的可选参数规则）。参数不参与路由筛选，也不触发换模型。取值是否被某个模型接受由模型决定（例如质量档位），AICC 不枚举；上游拒绝时返回真实错误。`output.media_type` 是输出格式契约，不支持时仍然报错。

各内置渠道的映射（以协议客户端代码和 wire 快照为准；只列图片两个 API 类型）：

| 渠道 | 文生图 | 图生图 | 依据 |
|---|---|---|---|
| OpenAI Images API | `size`、`quality`、`style`、`n`、`output_format`；忽略 `aspect_ratio`、`seed`、`negative_prompt` | `images/edits`：`size`（来自 `output.size`）、`quality`、`output_format`；忽略 `aspect_ratio`、`seed`、`negative_prompt`、`strength` | [images/edit](https://developers.openai.com/api/reference/resources/images/methods/edit) |
| OpenAI Responses `image_generation` 工具 | 工具的 `size`、`quality`、`output_format`；忽略 `aspect_ratio`、`seed`、`negative_prompt`、`style`、`n` ≠ 1 | `action: edit`，同左；另忽略 `strength` | [responses/create](https://developers.openai.com/api/reference/resources/responses/methods/create) |
| OpenRouter Image API | `size`、`aspect_ratio`、`quality`、`seed`、`n`、`output_format`；`size` 是像素时不发 `aspect_ratio`（像素为准，比例不完全一致会被上游拒绝）；忽略 `negative_prompt`、`style` | `input_references` 加同左各项；忽略 `negative_prompt`、`strength` | [images](https://openrouter.ai/docs/api/api-reference/images/generate-an-image) |
| 豆包 Seedream | `size`（K 档位或 `WxH`，Seedream 自己的写法）；只给 `aspect_ratio` 时按客户端里的比例表换成像素，表里没有的比例忽略；忽略 `seed`、`quality`、`negative_prompt`、`style` | 同左，尺寸来自 `output.size`；忽略 `seed`、`quality`、`negative_prompt`、`strength` | [图片生成 API](https://docs.volcengine.com/docs/82379/1541523) |
| 百炼 Qwen-Image（`image-generation` 异步任务；图生图另有同步的 `multimodal-generation`） | `parameters` 的 `size`（`W*H`）、`n`、`seed`、`negative_prompt`；忽略 `aspect_ratio`、`quality`、`style` | `parameters` 的 `size`（来自 `output.size`）、`seed`、`negative_prompt`；忽略 `aspect_ratio`、`quality`、`strength` | [图像编辑](https://www.alibabacloud.com/help/en/model-studio/qwen-image-edit-api)、[生成与编辑](https://help.aliyun.com/en/model-studio/qwen-image-generation-and-editing-api-reference) |
| 百炼 `text2image/image-synthesis`（其余 qwen-image、万相文生图） | `input.negative_prompt`，`parameters` 的 `size`（`W*H`）、`n`、`seed` | 无 | — |
| MiniMax `image_generation` | `aspect_ratio`、`n`、`seed`；忽略 `size`、`negative_prompt`、`quality`、`style` | `subject_reference` 加 `aspect_ratio`、`seed`；忽略 `output.size`、`negative_prompt`、`quality`、`strength` | [i2i](https://platform.minimax.io/docs/api-reference/image-generation-i2i) |
| Gemini Interactions（`interactions.create`） | `response_format` 的 `image_size`（K 档位；`0.5K` 写成 Gemini 的 `512`）、`aspect_ratio`（约分后发）、`mime_type`（只有 `image/jpeg`），`generation_config.seed`；`auto` 不发；忽略像素尺寸 `WxH`（Gemini 只收档位）、`negative_prompt`、`quality`、`style`、`n` ≠ 1、文生图的 `output.size` | 同左，档位来自 `output.size`；忽略像素尺寸、`negative_prompt`、`quality`、`strength` | [create interaction](https://ai.google.dev/api/interactions-api)（`ImageResponseFormat`） |
| fal Queue | 透传：canonical 字段按原名放在顶层（`n` 改名 `num_images`），`output` 不发 | 透传，`images` 改名 `image_urls` | fal 没有写明对模型不认识的字段如何处理 |
| zone-aicc | 原样转发 canonical 请求 | 同左 | — |

**AIWorkspace 按比例机械裁剪**：很多模型生成不了任意比例，AIWS 尊重已经花了 Token 的结果，比例不符时不重新生成、也不判失败。宏的 `aiws.ai.image` 给了 `aspect`，或者 `size` 是隐含比例的像素尺寸，而生成结果的实际比例与要求的相对误差超过 5%（算法同上）时，Workspace 服务在导入这一步（`asset.import_object` 的可选 `aspect`）把图片居中裁剪到要求的比例：只裁剪、不缩放；宏拿到的 `width` / `height` 是裁剪后的尺寸，结果里同时记下原图的 object id，原图不丢。没给比例、尺寸是 K 档位或 `auto`、误差在 5% 以内，都原样使用。缓存命中时用缓存的结果，不重新生成。

### 8.1 `images.generate`

Request：

```json
{
  "prompt": "A precise product photo of a matte black desk lamp.",
  "negative_prompt": "blurry, low quality",
  "n": 1,
  "aspect_ratio": "1:1",
  "size": "1024x1024",
  "quality": "high",
  "seed": 12345,
  "output": {
    "media_type": "image/png"
  }
}
```

尺寸写在顶层 `size`（`helper.text_to_image` 相同）。参数位置、尺寸写法和各渠道的映射见 §8.0。

Response：

```json
{
  "images": [
    {
      "kind": "named_object",
      "obj_id": "chunk:generated-image"
    }
  ]
}
```

Response mapping：每张图片生成 `AiArtifact`，宽高、media type 等写入生成图片的 FileObject meta。

OpenAI 渠道的 operation 由最终解析后的 metadata/Provider Rules 决定：

- GPT Image / DALL·E 等图片模型使用 Image API operation；
- 声明 `capabilities.image_generation=true` 的 GPT-5 系列主线模型使用 Responses `image_generation` tool；
- 不得根据模型名、调用方是否传 feature 或 endpoint URL 在 adapter 中临时猜测路径。

Responses 返回的每个 completed `image_generation_call.result` 必须转换为通用图片 artifact，并同时保留对应 OpenAI `ProviderState` 以支持后续多轮编辑。ProviderState 中的 `result` 必须保存同一个 `ResourceRef`，物化后为 `named_object`，不得保留原始字符串；同坐标回放前以 `BytesOnly` 读取对象并恢复为官方要求的 base64 字符串。多个结果全部保留；MIME 根据实际输出格式确定。缺失结果、非法 Base64、tool failed/rejected 必须返回明确 Provider error。

### 8.2 `image.img2img`

Request：

```json
{
  "images": [
    {
      "kind": "named_object",
      "obj_id": "chunk:source-image"
    }
  ],
  "prompt": "Change the background to a sunny beach.",
  "negative_prompt": "text, watermark",
  "aspect_ratio": "16:9",
  "quality": "high",
  "seed": 12345,
  "strength": 0.6,
  "output": {
    "media_type": "image/png",
    "size": "2K"
  }
}
```

尺寸写在 `output.size`，顶层没有 `size`（按未知字段拒绝）。见 §8.0。

Response：同 `images.generate`。

当 Provider Rules 为已选模型解析出 Responses image-generation edit operation 时，输入图片降低为 `input_image`，tool action 使用 `edit`；否则使用图片模型的 Image API edit operation。`image.inpaint` 只有在 mask lowering 已被对应 operation 明确支持时才可声明。

### 8.3 `image.inpaint`

Request：

```json
{
  "image": {
    "kind": "named_object",
    "obj_id": "chunk:image"
  },
  "mask": {
    "kind": "named_object",
    "obj_id": "chunk:mask"
  },
  "prompt": "Add a vase of flowers on the table.",
  "mask_semantics": "white_area_is_edit_area",
  "output": {
    "media_type": "image/png"
  }
}
```

Response：同 `images.generate`。

`mask_semantics` 枚举：

| value | 说明 |
|---|---|
| `white_area_is_edit_area` | 白色区域表示编辑区域。 |
| `black_area_is_edit_area` | 黑色区域表示编辑区域。 |
| `alpha_zero_is_edit_area` | alpha 为 0 的透明区域表示编辑区域。 |

### 8.4 `image.upscale`

Request：

```json
{
  "image": {
    "kind": "named_object",
    "obj_id": "chunk:image"
  },
  "scale": 4,
  "target_width": 4096,
  "target_height": 4096,
  "preserve_faces": true,
  "output": {
    "media_type": "image/png"
  }
}
```

Response：

```json
{
  "image": {
    "kind": "named_object",
    "obj_id": "chunk:upscaled"
  }
}
```

### 8.5 `image.bg_remove`

Request：

```json
{
  "image": {
    "kind": "named_object",
    "obj_id": "chunk:image"
  },
  "mode": "rgba_image",
  "output": {
    "media_type": "image/png"
  }
}
```

Response：

```json
{
  "image": {
    "kind": "named_object",
    "obj_id": "chunk:rgba"
  }
}
```

Image 换模型（默认不切换；以下约束适用于用途的“不可用时”策略）：

1. `image.txt2img` 必须保持 `method=images.generate`。
2. `inpaint` 换模型后必须保持 mask 语义一致。
3. `upscale` 换模型后必须满足目标分辨率和人脸保护等硬约束。

---

## 9. Vision API

Vision API 用于结构化图像理解。自由文本 VQA 使用 `chat.completions.create`，并在 message content 中传 image resource。

### 9.1 `vision.ocr`

Request：

```json
{
  "document": {
    "kind": "named_object",
    "obj_id": "chunk:page"
  },
  "level": "word",
  "language_hints": ["zh", "en"],
  "return_layout": true,
  "return_artifacts": ["plain_text", "alto_json"]
}
```

Response：

```json
{
  "pages": [
    {
      "page_index": 0,
      "width": 2480,
      "height": 3508,
      "blocks": [
        {
          "type": "text",
          "bbox": {
            "format": "xywh",
            "unit": "px",
            "x": 100,
            "y": 200,
            "width": 500,
            "height": 120
          },
          "lines": [
            {
              "text": "Example text",
              "confidence": 0.98
            }
          ]
        }
      ]
    }
  ],
  "artifacts": {
    "plain_text": {
      "kind": "named_object",
      "obj_id": "chunk:ocr-text"
    }
  }
}
```

Response mapping：

1. 纯文本摘要写 `AiResponseSummary.text`。
2. 结构化 OCR 写 `AiResponseSummary.extra.ocr`。
3. OCR artifact 写 `AiResponseSummary.artifacts`。

### 9.2 `vision.caption`

Request：

```json
{
  "image": {
    "kind": "named_object",
    "obj_id": "chunk:image"
  },
  "style": "short",
  "language": "zh-CN",
  "n": 3
}
```

Response：

```json
{
  "captions": [
    {
      "text": "一盏黑色台灯放在木质桌面上。",
      "confidence": 0.93
    }
  ]
}
```

`captions[0].text` 可同步写入 `AiResponseSummary.text`。

### 9.3 `vision.detect`

Request：

```json
{
  "image": {
    "kind": "named_object",
    "obj_id": "chunk:image"
  },
  "classes": ["person", "car"],
  "score_threshold": 0.3,
  "bbox_spec": {
    "format": "xywh",
    "unit": "px"
  }
}
```

Response：

```json
{
  "detections": [
    {
      "label": "person",
      "class_id": "person",
      "score": 0.97,
      "bbox": {
        "format": "xywh",
        "unit": "px",
        "x": 120,
        "y": 80,
        "width": 300,
        "height": 600
      }
    }
  ]
}
```

Response mapping：写入 `AiResponseSummary.extra.detections`。

### 9.4 `vision.segment`

Request：

```json
{
  "image": {
    "kind": "named_object",
    "obj_id": "chunk:image"
  },
  "prompt": {
    "type": "box",
    "bbox": {
      "format": "xywh",
      "unit": "px",
      "x": 120,
      "y": 80,
      "width": 300,
      "height": 600
    }
  },
  "mask_format": "rle",
  "return_bitmap_mask": false
}
```

Response：

```json
{
  "masks": [
    {
      "id": "mask-1",
      "score": 0.95,
      "bbox": {
        "format": "xywh",
        "unit": "px",
        "x": 120,
        "y": 80,
        "width": 300,
        "height": 600
      },
      "mask": {
        "format": "rle",
        "size": [1024, 1024],
        "counts": "..."
      }
    }
  ]
}
```

Response mapping：结构化 mask 写 `extra.segment`; bitmap mask 写 `artifacts`。

---

## 10. Audio API

### 10.1 `audio.tts`

Request：

```json
{
  "text": "你好，欢迎使用 AICC。",
  "voice": {
    "language": "zh-CN",
    "gender": "female",
    "style": "warm",
    "instructions": "语速舒缓，语气亲切"
  },
  "speed": 1.0,
  "output": {
    "media_type": "audio/mpeg",
    "sample_rate": 44100
  }
}
```

`VoiceSpec` 只表达 Provider/Model 无关的语音要求，不接受 Provider 原生 voice ID。
字段要求的匹配策略属于路由 requirement，而不是 `VoiceSpec` 自身的一部分。
`gender` 是 `female`、`male`、`neutral` 枚举；`style` 是 AICC 定义的
`bright`、`upbeat`、`informative`、`firm`、`excitable`、`youthful`、
`breezy`、`easy_going`、`breathy`、`clear`、`smooth`、`gravelly`、`soft`、
`even`、`mature`、`forward`、`friendly`、`casual`、`gentle`、`lively`、
`knowledgeable`、`warm` 枚举。未知值在 typed request 解析阶段拒绝。

OpenAI converter 在 Rust 中维护预置 voice 的 AICC `gender/style` 语义画像，
按照 style 优先、gender 次之的规则选择得分最高的可用 voice；该画像不是 OpenAI
官方结构化属性，因此结果始终记为 fuzzy。`gpt-4o-mini-tts` 可使用全部预置 voice
并把 style/instructions 同步写入 `instructions`；`tts-1`、`tts-1-hd` 只在其较小
的 voice 值域内选择，且不下发 `instructions`。

Response：

```json
{
  "audio": {
    "kind": "named_object",
    "obj_id": "chunk:tts-audio"
  }
}
```

Fallback：

1. Helper/typed 调用会从 `voice` 自动构造非严格路由字段要求；`strict` 默认值为 `false`，`VoiceSpec` 当前不提供 strict 开关。
2. 单独调用 `route.resolve` 时，可在 `requirements.canonical_fields["/voice"]` 传入同一份 canonical value，并通过 requirement 的 `strict`、`allow_fuzzy` 指定匹配策略。
3. Provider 原生 voice ID 不属于公开接口。

个人音色：`voice.voice_ref` 是 `audio.voice.create`（§10.5）签发的不透明引用，形如 `vref_` 加 32 位小写十六进制。

```json
{
  "text": "ろうそくを吹き消すと、みんなが拍手しました。",
  "voice": {
    "voice_ref": "vref_0123456789abcdef0123456789abcdef",
    "language": "ja-JP"
  },
  "output": { "media_type": "audio/wav" }
}
```

1. 带 `voice_ref` 时说话人是硬条件：只由注册该音色的模型、在注册时的那台设备上合成，不换预置音色，不换别的模型或 Provider，“不可用时”策略和兜底 LLM 都不适用。语言、朗读风格按该模型的能力单独处理：Qwen3-TTS Base 支持中、英、日、韩、德、法、俄、葡、西、意，不接受 `style` 和 `instructions`。`gender` 与 `voice_ref` 同时出现时在解析阶段拒绝。
2. 逻辑用途选路（`route.resolve`、请求里的 `canonical_fields["/voice"]`）和直接指定 `exact_model` 走同一个检查：引用不存在、已删除或不属于调用者时返回 `resource_not_permitted`（`details.reason = "voice_ref_unavailable"`，三种情况同一个回答）；`exact_model` 与音色绑定的模型不同时返回 `invalid_request`（`voice_ref_model_mismatch`，`details.exact_model` 给出绑定的模型）；绑定的设备不能服务时返回 `no_provider_available`（`voice_device_unavailable`，`details.cause` 说明原因）。这些检查都在读取或发送私有内容之前，调用设备前还会再读一次绑定。
3. 同一个 `idempotency_key` 重放旧请求时也先检查引用：音色删除后，以前成功过的请求也不再返回结果。
4. 带 `voice_ref` 的请求在 TaskMgr 任务里只存摘要，旁白正文记为 `<N characters withheld>`。
5. API Token 和跨 Zone 调用者没有个人音色。

### 10.2 `audio.asr`

Request：

```json
{
  "audio": {
    "kind": "named_object",
    "obj_id": "chunk:meeting-audio"
  },
  "language": "zh-CN",
  "timestamps": "segment",
  "diarization": true,
  "output_formats": ["json", "vtt", "srt"]
}
```

Response：

```json
{
  "text": "大家好，欢迎来到今天的会议。",
  "segments": [
    {
      "id": "seg-1",
      "start_seconds": 0.0,
      "end_seconds": 2.4,
      "text": "大家好，欢迎来到今天的会议。",
      "speaker": "SPEAKER_0",
      "confidence": 0.94
    }
  ],
  "artifacts": {
    "vtt": {
      "kind": "named_object",
      "obj_id": "chunk:subtitle-vtt"
    },
    "srt": {
      "kind": "named_object",
      "obj_id": "chunk:subtitle-srt"
    },
    "json": {
      "kind": "named_object",
      "obj_id": "chunk:asr-json"
    }
  }
}
```

Response mapping：

1. transcript 写 `AiResponseSummary.text`。
2. segments 写 `AiResponseSummary.extra.asr.segments`。
3. subtitles 和结构化转录 artifact 写 `AiResponseSummary.artifacts`。

Provider 能够评估语音可靠性时，在 `AiResponseSummary.extra.asr` 中附加 `status`、`speech_detected`、`confidence` 和仅供诊断的 `candidate_text`。`status` 为 `uncertain` 或 `no_speech` 时，候选文字保留在诊断信息中，transcript 正文保持为空。

当 request 指定多个 `output_formats` 时，response `artifacts` 的 key 必须与 format 名一致，例如 `vtt`、`srt`、`json`。

### 10.3 `audio.music`

Request：

```json
{
  "prompt": "A 30-second cheerful acoustic folk song with guitar.",
  "duration_seconds": 30,
  "instrumental": false,
  "lyrics": null,
  "seed": 12345,
  "output": {
    "media_type": "audio/mpeg"
  }
}
```

Response：

```json
{
  "audio": {
    "kind": "named_object",
    "obj_id": "chunk:music"
  },
  "structure": {
    "lyrics": "...",
    "sections": [
      { "name": "intro", "start_seconds": 0, "end_seconds": 8 }
    ]
  }
}
```

默认异步。

### 10.4 `audio.enhance`

Request：

```json
{
  "audio": {
    "kind": "named_object",
    "obj_id": "chunk:noisy-audio"
  },
  "task": "denoise",
  "strength": 0.8,
  "return_stems": false
}
```

Response：

```json
{
  "audio": {
    "kind": "named_object",
    "obj_id": "chunk:enhanced-audio"
  },
  "stems": []
}
```

---

### 10.5 个人音色：`audio.voice.create` / `audio.voice.list` / `audio.voice.delete`

用户在自己选定的设备上朗读一次短文，注册一个可跨会话复用的音色；以后合成只需在 `audio.tts` 的 `voice.voice_ref` 里引用它。这三个方法不是推理方法：不建 TaskMgr 任务，不记用量。实施记录见 `notepads/aicc-audio-tts-personal-voice-todo.md`。

`audio.voice.create` Request：

```json
{
  "exact_model": "Qwen/Qwen3-TTS-12Hz-1.7B-Base@home-voice",
  "reference_audio": { "kind": "named_object", "obj_id": "cyfile:..." },
  "reference_text": "I recorded this short passage at home on a quiet afternoon. ...",
  "name": "My voice"
}
```

1. `exact_model` 指定设备：它必须是一个 `/voice` 能接受个人音色的 TTS 模型（目前是 Qwen3-TTS Base，canonical converter `qwen_tts_voice_ref_v1`），Provider 实例的类型必须是 `local_inference`，并且有 `legacy-openai-audio` 客户端。否则返回 `unsupported_operation`（`voice_target_unsupported`）。
2. `reference_audio` 用调用者自己的权限读取：Zone 里的对象（`named_object`）或请求里的内联字节（`base64`），不接受 URL；必须是音频，最大 10 MiB。`reference_text` 是录音的逐字稿，1–2000 个字符。
3. AICC 把录音和逐字稿上传到该设备，由设备提取并保存音色特征；AICC 不保存录音、逐字稿或特征，只保存绑定：所有者、精确模型、模型版本（Model Driver 与 origin model）和设备地址。设备确认后才发布引用；失败时清除设备上的残留，设备没有应答的由每小时的清理任务处理。

Response（`audio.voice.list` 的每一项相同）：

```json
{
  "voice_ref": "vref_0123456789abcdef0123456789abcdef",
  "exact_model": "Qwen/Qwen3-TTS-12Hz-1.7B-Base@home-voice",
  "name": "My voice",
  "created_at_ms": 1796091292379
}
```

`audio.voice.list` 不带参数，只列出调用者自己的可用音色。

`audio.voice.delete` Request 为 `{"voice_ref": "vref_..."}`，Response 为 `{"voice_ref", "deleted": true, "device_cleared"}`。引用立即失效且永不再签发；设备上的特征和注册时上传的录音副本随后删除，`device_cleared = false` 表示设备暂时连不上、AICC 会继续重试。用户自己保存的源文件不受影响。其他用户拿到引用也无法使用或删除，回答与“引用不存在”相同。

### 10.6 `audio.caption`

描述一首音乐或其中一段的听感，供素材库和剪辑时间轴使用：默认返回简短总述；剪辑器同时请求带起止时间的分段，用来找到“鼓点开始加密”“铜管进入，气势展开”这类变化。候选语义沿用 `vision.caption`，能力归入 `audio`。来源与验收见 `notepads/aicc-audio-caption-todo.md`。

Request：

```json
{
  "exact_model": "futga-7b@local",
  "audio": {"kind": "url", "url": "https://example.com/track.wav"},
  "time_range": {"start_seconds": 30, "end_seconds": 50},
  "style": "short",
  "language": "zh-CN",
  "return_segments": true
}
```

| 字段 | 约定 |
|---|---|
| `audio` | 必填，与 `audio.asr` 相同的 `ResourceRef`。 |
| `time_range` | 省略时分析整份输入。指定时只分析源音频上的半开区间 `[start_seconds, end_seconds)`：两端有限，`0 ≤ start < end ≤ 源时长`。AICC 读得出时长的格式（WAV、MP3）才能指定；结束点超出源时长 0.1 秒以内视为到结尾，再多按请求错误处理。 |
| `style` | `short`（默认，一两句写最显著的听感）或 `dense`（展开配器、音色、节奏、力度和段内变化）。两种都可请求分段。 |
| `language` | BCP 47 标签，如 `zh-CN`，适用于总述和所有段落，纯器乐也一样。省略时用后端默认语言。 |
| `n` | 正整数，默认 1。同一范围的候选数；每个候选各带总述和所请求的段落。 |
| `return_segments` | 默认 `false`，成功响应省略 `segments`。`true` 时每个候选至少一段。 |

调用方不写 prompt：AICC 给后端固定的描述任务（最显著的听感及造成它的声音，优先写能听出的乐器与音色、节奏与力度、前后变化；分段时按明显的音乐变化划分，每段一句可独立阅读的描述）。逐拍时间、精确 BPM 和剪辑建议不属于返回字段。

Response：

```json
{
  "task_id": "task-001",
  "status": "succeeded",
  "captions": [
    {
      "text": "低音弦乐反复铺底，鼓点逐渐加密，随后铜管和重鼓齐入，气氛从紧张转为恢宏。",
      "segments": [
        {"start_seconds": 30, "end_seconds": 42, "text": "低音弦乐反复，鼓点由疏到密。"},
        {"start_seconds": 42, "end_seconds": 50, "text": "铜管和重鼓齐入，声音更厚，气势展开。"}
      ]
    }
  ]
}
```

- `captions[i].text` 总是描述整个请求范围；纯文本消费端读 `captions[0].text`。
- 段界以输入资源开头为零点（不是 `time_range` 的开头），按时间排序，连续覆盖请求范围，每段长度为正。模型判断全段听感稳定时返回一段。段界是音乐变化的大致位置，剪辑器用它选段，再对齐实际鼓点。
- 请求分段而模型只给总述、段界倒序、越界或单位不明（例如看起来是百分比）时，返回 `provider_error`，不从总述补造一段：补造的一段会让剪辑器误以为整段听感稳定。

实现（Chat Completions 客户端，`protocol/audio_caption.rs`）：

1. 音频物化后，AICC 读出源时长，把省略的 `time_range` 补成整份音频，并检查范围；之后所有协议客户端看到的都是显式范围。
2. 范围不是整份音频时，AICC 自己从 WAV（按采样）或 MP3（按帧，起点最多早一帧）切出这一段再发送，模型只听到这一段，时间轴由 AICC 掌握。
3. 音频放在 `input_audio` 消息块，固定任务放在文本块；`style`、`language` 和分段要求写成提示词里的 `Length:`、`Language:`、`Segments:` 行。分段时带 `response_format`（json_schema，名为 `audio_caption`），要求 `{"text", "segments": [{"start_seconds", "end_seconds", "text"}]}`，时间是相对于所发音频开头的秒数；`n > 1` 时带 `n`，每个 choice 是一个候选。
4. 解码时校验顺序、范围、覆盖和非空描述：两端和相邻段界在容差（所发音频时长的 2%，0.5–2 秒）内对齐到端点和前一段的结尾，超出容差报错；最后只叠加一次源偏移。

能执行它的模型在 Model Driver 的 `api_types` 里写 `audio.caption`，Provider 规则把它绑定到 `chat.completions.create`（`openai-chat-completions` 客户端）。当前预装目录里没有这样的模型；本地后端通过本机目录覆盖（`etc/aicc/driver_metadata/local/`）添加。

## 11. Video API

视频生成和编辑默认异步，AI method response 返回 task id，最终结果写 task data / event。

### 11.1 `video.generate`

文本、首尾帧和参考图/视频/音频统一为一个请求。条件、prompt 引用、输出规格、能力合同与执行顺序见 [video_generation.md](video_generation.md)。

Request：

```json
{
  "prompt": "@{hero} runs through the rain toward @{door}; the camera follows.",
  "conditions": [
    {
      "type": "reference_image",
      "id": "hero",
      "resource": { "kind": "named_object", "obj_id": "chunk:hero" }
    },
    {
      "type": "reference_image",
      "id": "door",
      "resource": { "kind": "named_object", "obj_id": "chunk:door" }
    }
  ],
  "output": {
    "duration_seconds": 6,
    "aspect_ratio": "16:9",
    "size": { "short_edge": 1080 },
    "fps": 24,
    "audio": "auto",
    "media_type": "video/mp4"
  },
  "seed": 12345
}
```

1. `conditions[]` 的类型为 `keyframe`（`position: start | end`）、`reference_image`、`reference_video`（`time_range?`、`include_audio?`）、`reference_audio`（`time_range?`）；prompt 用 `@{id}` 引用条件，`@@` 表示字面量 `@`。
2. 省略的 `output` 字段采用部署默认值；所选模型不支持的条件、输出规格、`negative_prompt` 或 `seed` 返回 `unsupported_operation`，不改写、不丢弃。
3. `helper.video_generate` 使用相同业务字段，把 `exact_model` 换成 `logical_model`（默认逻辑路径 `video.generate`）。

Final result：

```json
{
  "videos": [
    {
      "resource": {
        "kind": "named_object",
        "obj_id": "chunk:generated-video"
      },
      "media_type": "video/mp4",
      "provider_metadata": { "duration_seconds": 6, "width": null, "height": null, "fps": null, "has_audio": null },
      "measured_metadata": { "duration_seconds": 6.04, "width": 1920, "height": 1080, "fps": 24, "has_audio": true },
      "last_frame": null,
      "deviations": []
    }
  ]
}
```

`provider_metadata` 只来自 Provider 响应；`measured_metadata` 只在 AICC 读到产物字节时实测，否则为 `null`。与显式请求不一致的结果写入 `deviations`。Provider 返回多于一个视频时报错，不截断。

### 11.2 `video.edit`

只路由到具备真实源视频编辑合同的模型。以参考片段生成新视频使用 `video.generate` 的 `reference_video`。

Request：

```json
{
  "video": {
    "kind": "named_object",
    "obj_id": "chunk:source-video"
  },
  "prompt": "Shift the color palette to teal and warm backlight.",
  "output": {
    "media_type": "video/mp4"
  }
}
```

Response：同 `video.generate`。

### 11.3 `video.extend`

Request：

```json
{
  "video": {
    "kind": "named_object",
    "obj_id": "chunk:previous-video"
  },
  "prompt": "Continue the shot as the camera rises over the rooftops.",
  "continuation_handle": "runway-gen-abc123",
  "duration_seconds": 7,
  "resolution": "720p"
}
```

Response：同 `video.generate`。

### 11.4 `video.upscale`

Request：

```json
{
  "video": {
    "kind": "named_object",
    "obj_id": "chunk:source-video"
  },
  "target_resolution": "4k",
  "denoise": true,
  "sharpen": 0.3,
  "output": {
    "media_type": "video/mp4",
    "fps": 24
  }
}
```

Response：同 `video.generate`。

Video 换模型（默认不切换；以下约束适用于用途的“不可用时”策略）：

1. 只能在同 `method` 内换模型。
2. Provider 一旦返回 Started / Queued（已取得 remote task ID），AICC 不再换模型或跨 Provider 重试。
3. `extend` 必须保持源视频和 provider operation 的状态一致，不换模型；如果 Provider 需要上一轮生成状态，必须通过 `continuation_handle` 显式传入。

---

## 12. Agent Runtime API

### 12.1 `agent.computer_use`

`agent.computer_use` 已作为 typed inference method 开放，当前只对 metadata 明确声明该能力且 Adapter 已有合同测试的模型可路由。首个实现是 GPT-5.6 系列通过 OpenAI Responses `computer` tool 调用。AICC 只负责模型请求、动作解析、`allowed_actions` 校验和 task 生命周期；外部环境、安全沙箱、动作执行与下一帧 observation 仍由 Agent Runtime / OpenDAN 管理：

```text
Agent Runtime / OpenDAN
  -> 管理 environment/session/sandbox
  -> 调用 AICC method agent.computer_use
  -> 执行动作并回传下一帧 observation
```

Request：

```json
{
  "exact_model": "gpt-5.6@openai_primary",
  "task": "Click the login button and enter the username.",
  "environment": {
    "environment_id": "sandbox-123",
    "session_id": "agent-session-001",
    "screenshot": {
      "kind": "named_object",
      "obj_id": "chunk:screenshot"
    },
    "viewport": {
      "width": 1280,
      "height": 720
    }
  },
  "allowed_actions": [
    "screenshot",
    "left_click",
    "right_click",
    "type",
    "key",
    "scroll",
    "wait"
  ]
}
```

`environment.session_id` 是调用方管理的 computer environment 会话标识。每次响应只能返回 `allowed_actions` 允许的动作；需要继续操作时 `requires_next_observation=true`，调用方执行动作、更新 screenshot 后发起下一次请求。

Response：

```json
{
  "actions": [
    {
      "type": "left_click",
      "x": 640,
      "y": 520
    },
    {
      "type": "type",
      "text": "alice@example.com"
    }
  ],
  "requires_next_observation": true
}
```

换模型：

1. 默认不切换。
2. 不允许静默更换 `environment_id`。
3. 是否可以换模型由 Agent Runtime 的 session 策略决定，AICC Router 不单独判断 sandbox 可迁移性。

---

## 13. Provider Inventory 要求

每个 Provider instance 必须声明自己支持的 method：

```json
{
  "provider_instance_name": "openai_primary",
  "provider_type": "cloud_api",
  "provider_profile_id": "openai",
  "protocol_adapter_id": "openai-responses",
  "metadata_applied_seq": 42,
  "models": [
    {
      "model_uid": "openai:gpt-5.5:responses",
      "provider_model_id": "gpt-5.5",
      "model_driver_id": "openai",
      "origin_model_id": "gpt-5.5",
      "exact_model": "gpt-5.5@openai_primary",
      "api_types": ["llm"],
      "operations": { "chat.completions.create": "responses.create" },
      "logical_mounts": ["llm.gpt5", "llm.plan", "llm.code", "llm.vision"],
      "capabilities": {
        "tool_call": true,
        "json_schema": true,
        "web_search": true,
        "vision": true,
        "max_context_tokens": 400000
      },
      "attributes": {
        "provider_type": "cloud_api",
        "privacy": "public_cloud",
        "quality_score": 0.95,
        "estimated_latency_ms": 3000
      },
      "pricing": {},
      "health": {
        "status": "available",
        "quota_state": "normal"
      }
    }
  ]
}
```

约束：

1. `exact_model` 必须是 `<provider_model_id>@<provider_instance_name>`，其中 `provider_model_id` 可携带 `:variant` 后缀（见 §14.3）。
2. `api_types` 和 Model Driver/adapter/discovery 的能力交集是 Router 硬过滤条件。
3. `logical_mounts` 只负责候选展开，不决定 schema。
4. `provider_type` 的可信来源应是 system-config 或 admin override，不能只信 Provider 自声明。
5. `provider_model_id` 不得包含 `@`（可含 `:variant`）；需要表达 HuggingFace revision 等信息时应放入独立字段或 attributes，避免与 `exact_model` 分隔符冲突。
6. `attributes.privacy` 必须使用枚举值：`local`、`private_cloud`、`public_cloud`、`public_cloud_no_log`。

---

## 14. 逻辑目录映射

### 14.1 一级目录

| 一级目录 | canonical api_type / builtin 逻辑入口 | 无模型时 |
|---|---|---|
| `llm` | `llm` / `llm.chat`、`llm.plan`、`llm.code` 等 | namespace-only；各用途返回无候选，兜底 LLM 打开时由 `llm.fallback` 提供 |
| `embedding` | `embedding.text` / `embedding.text`、`embedding.multimodal` | 无候选 |
| `decision` | `decision` / `decision` | 无候选 |
| `rerank` | `rerank` / `rerank` | 无候选 |
| `image` | `image.*` / 对应 `image.*` | 无候选 |
| `vision` | `vision.*` / 对应 `vision.*` | 无候选 |
| `audio` | `audio.*` / 对应 `audio.*` | 无候选，或按 voice contract |
| `video` | `video.*` / 对应 `video.*` | 无候选 |
| `agent_runtime` | `agent.computer_use` / `agent_runtime.computer_use` | 无候选 |

目录之间没有 fallback：一个目录没有模型时不扩大到父目录或其它目录。Provider 故障时是否换模型由用途的“不可用时”策略决定，见 [aicc_router.md §9](aicc_router.md#9-fallback-与失败处理)。

### 14.2 调用方选择模型

普通调用方通过 Helper 使用逻辑路径：

```json
{
  "method": "helper.vision_ocr",
  "params": {
    "logical_model": "vision.ocr",
    "image": { "kind": "named_object", "obj_id": "chunk:image" }
  }
}
```

显式两阶段调用先执行 `route.resolve`，再把返回的 exact model 交给 typed inference：

```json
{
  "method": "chat.completions.create",
  "params": {
    "exact_model": "claude-sonnet-4.6@anthropic",
    "messages": []
  }
}
```

解析规则：

1. `route.resolve.logical_model` 必须是不含 `@` 的逻辑路径。
2. typed inference 的 `exact_model` 按 `<provider_model_id>[:variant]@<provider_instance_name>` 解析。
3. exact model 不换模型；Provider 启动失败直接返回真实错误。
4. 用途的“不可用时”策略只在同一 `api_type` 内换模型，只对 Helper 生效。
### 14.3 Exact model variant 与 Provider Rules lowering

对用户来说，同一 base model 的不同语义档位表现为不同 AICC exact model：

```text
<provider_model_id>[:<variant>]@<provider_instance_name>
```

例如 `gpt-5.1:reasoning-high@openai_primary`。Model Driver variant 定义语义身份及原厂默认 `provider_options`；Provider Rules 对具体模型命中 variant 时完整覆盖该模型的 variant 集合和 lowering，完全未命中时才使用 Model Driver 默认值。

1. `route.resolve` 输出含 variant 的 `selected_exact_model` 和不带 variant 的原始 `provider_model_id`。
2. typed inference 根据 exact model、Provider Rules 和 method 生成内部 `ResolvedProviderCall`；调用方不传 `provider_options`。
3. request rules 的顺序是 Provider defaults、用户 canonical 参数、条件 `set/remove`；用户不能恢复 Provider 明确删除的字段。
4. usage、trace 和 audit 以含 variant 的 exact model 聚合，并记录 Provider Profile、adapter、operation、规则来源和 revision。

---

## 15. 错误模型

标准错误分层：

| 层级 | 表达方式 |
|---|---|
| kRPC transport / auth / parse | `RPCErrors` |
| AICC 启动失败 | `AiMethodResponse.status=failed` + task event |
| Provider 执行失败 | task-manager `Failed` + task event |
| “不可用时”策略切换 | route trace `fallback` + task event + `unavailable_fallback` 事件 |

AICC 错误 payload schema：

```json
{
  "code": "provider_error",
  "message": "provider returned rate limit",
  "provider_code": "openai/rate_limit",
  "retriable": true,
  "details": {}
}
```

写入位置：

1. task data 固定写入 `task.data.aicc.error`。
2. task event 的 error data 必须包含同一 payload，便于订阅方即时展示。
3. `AiMethodResponse.status=failed` 且已创建 task 时，调用方应通过 `event_ref` 或 task data 获取该 payload。
4. 早期 kRPC error 不创建 AICC task，以 kRPC 的详细错误表达：wire 上 `code` 是错误码，`data` 是同一 payload（整个 `AiccError`）。所有 AICC 错误都这样发出，调用方按 `code` 分支，不解析文本。

建议错误码：

| code | 说明 |
|---|---|
| `invalid_request` | 请求格式或字段非法。 |
| `invalid_method` | 未知或不支持的 method。 |
| `schema_validation_failed` | request 未通过 method schema 校验。 |
| `resource_invalid` | 资源不存在、无权限、格式不支持或过大。 |
| `no_provider_available` | 无 Provider 支持指定 method / capability；或选中模型的 Provider 被管理员标记为故障且用途没有“不可用时”策略（`details.reason = "marked_faulty"`）。 |
| `no_candidate_model` | 没有接入满足请求的模型；请求的是用途时 `details.usecase` 给出用途名。不用于表示 Provider 故障，故障应返回 `provider_error` 等真实错误。 |
| `context_length_exceeded` | 请求放不进模型的上下文窗口：Provider 以结构化码拒绝，或有候选仅因上下文长度不足被过滤。不可原样重试，缩小输入后再发。 |
| `provider_balance_exhausted` | Provider 自己的账户余额耗尽（`details.provider_instance_name`），充值前一直失败，不可重试；Zone owner 会收到带余额页链接的系统通知。不是调用方的 AI Credit（`credit_insufficient`）。 |
| `fallback_not_allowed` | 保留的错误码，当前路由不再产生；请求用 `policy.no_fallback` 关闭策略不算错误。 |
| `provider_start_failed` | Provider 启动或提交失败。 |
| `provider_error` | Provider 原生错误。 |
| `unsupported_operation` | 所选模型不支持请求的操作或参数。修改参数，或者显式换一个模型；AICC 不自动换模型。 |
| `unsupported_execution_mode` | 路由或选定 Adapter/operation 不支持请求的 canonical execution mode；不得静默切换模式。 |
| `timeout` | 超时。 |
| `budget_exceeded` | 成本或配额限制。 |
| `policy_denied` | 被 system/user/session policy 拒绝。 |
| `idempotency_conflict` | 同一幂等作用域内重复 key 对应的 canonical request body 不一致。 |
| `settings_revision_conflict` | Provider settings CAS revision 冲突；`details` 固定包含 `expected_revision` 和 `actual_revision`。 |
| `cancelled` | 请求或任务已取消。 |
| `internal_error` | 内部错误。 |

---

## 16. 落地顺序

### M0：稳定 kRPC method 入口

1. `/kapi/aicc` 作为稳定入口。
2. AI 调用使用标准 method 名作为 kRPC method。
3. `cancel`、`service.reload_settings` 保持为控制类 method；管理面只保留 `service.reload_settings`，并同步更新 `buckyos-api` 和全部调用方，不保留任何旧名称、兼容别名或错误拼写。

### M1：移除独立分类字段

1. 删除 request params 中独立的分类字段。
2. Router 从 kRPC `method` 读取 schema discriminator。
3. Provider Adapter 使用 kRPC `method` 选择 provider-native endpoint。
4. `Capability` 收敛为 namespace 级粗分组，仅用于 RBAC、UI 和 quota。
5. `ProviderInventory.models[].methods` 作为硬过滤。
6. `image.txt2image` / `image.img2image` 等内部旧命名迁移到标准 method 名。

### M2：ResourceRef + FileObject meta

1. 每个 method 的业务字段直接位于 `params`，不使用通用 `payload` 容器。
2. 各 method schema 中的资源字段统一使用 `ResourceRef`。
3. 文件类资源用 `ResourceRef::NamedObject { obj_id }` 指向 `FileObject`。
4. Router 只读取 `ObjId` 和 `FileObject.meta`。
5. Provider Adapter 只在最后一跳读取资源 bytes。

### M3：逐类实现 schema

优先级建议：

1. `chat.completions.create` 多模态和 tool schema。
2. `images.generate` / `image.img2img`。
3. `audio.asr` / `audio.tts`。
4. `embedding.text` / `rerank`。
5. `vision.ocr` / `vision.caption`。
6. `video.*` 异步任务。
7. `agent.computer_use` 由 Agent Runtime 牵头接入。

每新增一个 method，必须同步：

1. API schema 文档。
2. 标准 method 集合。
3. Provider inventory 声明。
4. Router 用途表与 policy 规则。
5. Provider Adapter 映射。
6. task-manager 状态和事件。
7. 单元测试或 DV test。

## Decision API（2026-09-25）

新增 API Type/Capability `decision`、typed method `decision.evaluate`。共享 state 与稳定问题 ID 的 choice/score/boolean 批量求值，公共强类型答案保留概率和可选 confidence；Score 为等级索引期望值。通过 `route.resolve` 取得 exact model 后调用，首版 immediate。完整契约、示例及核验来源见 [Decision API](decision_api.md)。
