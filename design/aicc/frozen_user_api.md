# AICC 用户接口冻结文档

状态：**Frozen / Beta 2.2**

冻结日期：2026-09-14

目标读者：应用开发者、Agent、AICC 管理 UI 与运维工具作者。

本文说明如何使用当前 AICC。字段级唯一真相源是
`src/kernel/buckyos-api/src/aicc_client.rs`；本文冻结调用方式、方法集合和跨方法语义。

## 1. 入口与鉴权

AICC 服务名为 `aicc`，服务端口为 `4040`，统一通过 NodeGateway 的
`POST /kapi/aicc` 调用。推荐 Rust 调用方使用 `buckyos_api::AiccClient`；其它语言按 kRPC 信封调用：

```json
{
  "method": "route.resolve",
  "params": {},
  "sys": [1001, "<session_token>", "trace-aicc-001"]
}
```

`sys[0]` 是请求序号，`sys[1]` 是 session token，`sys[2]` 是可选 trace id。身份以 token/RPC context 为准，不能在 `params` 中指定 tenant 或冒充其它用户。

## 2. 选择调用模式

### 2.1 Helper：通常首选

Helper 接受逻辑模型，一次完成路由与推理。目前冻结三个 Helper：

- `helper.llm_chat`
- `helper.text_to_image`
- `helper.video_generate`

适合按用途表选择模型的应用：模型由调用者的用途表决定（默认 < 管理员层 < 分配给该用户的策略组 < 用户层 < App 绑定的策略组 < 会话绑定的策略组，见 [aicc_router.md §11](aicc_router.md#11-用途表与配置层次)），健康状态不参与选择。用途设置了“不可用时”策略时，只有 Helper 会在 Provider 不可用时换一次模型。

```json
{
  "method": "helper.llm_chat",
  "params": {
    "logical_model": "llm.plan",
    "requirements": { "tool_call": true, "json_schema": true },
    "messages": [
      { "role": "user", "content": [{ "type": "text", "text": "给出发布计划" }] }
    ],
    "idempotency_key": "release-plan-42"
  },
  "sys": [1001, "<session_token>", "trace-helper-42"]
}
```

### 2.2 Route + typed inference：需要可观察/固定路由时使用

先调用 `route.resolve`：

```json
{
  "method": "route.resolve",
  "params": {
    "api_type": "llm",
    "logical_model": "llm.plan",
    "requirements": { "tool_call": true, "json_schema": true },
    "policy": { "profile": "quality" }
  },
  "sys": [1002, "<session_token>", "trace-route-42"]
}
```

响应给出 `selected_exact_model`、`selected_model_uid`、Provider/adapter/driver/model identity、operation、能力和 inventory revision。随后把 `selected_exact_model` 传给 typed method：

```json
{
  "method": "chat.completions.create",
  "params": {
    "exact_model": "gpt-5.1:reasoning-high@openai-primary",
    "messages": [
      { "role": "user", "content": [{ "type": "text", "text": "给出发布计划" }] }
    ],
    "idempotency_key": "release-plan-42"
  },
  "sys": [1003, "<session_token>", "trace-call-42"]
}
```

`logical_model` 是不含 `@` 的用途路径。`exact_model` 必须是
`<provider_model_id>[:<variant>]@<provider_instance_name>`。typed inference 不接受逻辑模型，也不接受用户传入 `provider_options`。`route.resolve` 只返回一个 exact model；用它调用 typed inference 时从不换模型，用途的“不可用时”策略不生效。

## 3. 推理 Method

| 能力 | kRPC method | Request -> Response |
| --- | --- | --- |
| LLM | `chat.completions.create` | `LlmChatInvokeRequest` -> `LlmChatInvokeResponse` |
| 文生图 | `images.generate` | `TextToImageInvokeRequest` -> `TextToImageInvokeResponse` |
| 文本 embedding | `embedding.text` | `EmbeddingTextRequest` -> `EmbeddingTextResponse` |
| 多模态 embedding | `embedding.multimodal` | `EmbeddingMultimodalRequest` -> `EmbeddingMultimodalResponse` |
| decision | `decision.evaluate` | `DecisionEvaluateRequest` -> `DecisionEvaluateResponse` |
| rerank | `rerank` | `RerankRequest` -> `RerankResponse` |
| 图生图 | `image.img2img` | `ImageToImageRequest` -> `ImageToImageResponse` |
| 局部重绘 | `image.inpaint` | `ImageInpaintRequest` -> `ImageInpaintResponse` |
| 图像放大 | `image.upscale` | `ImageUpscaleRequest` -> `ImageUpscaleResponse` |
| 去背景 | `image.bg_remove` | `ImageBackgroundRemoveRequest` -> `ImageBackgroundRemoveResponse` |
| OCR | `vision.ocr` | `VisionOcrRequest` -> `VisionOcrResponse` |
| 图像描述 | `vision.caption` | `VisionCaptionRequest` -> `VisionCaptionResponse` |
| 目标检测 | `vision.detect` | `VisionDetectRequest` -> `VisionDetectResponse` |
| 图像分割 | `vision.segment` | `VisionSegmentRequest` -> `VisionSegmentResponse` |
| TTS | `audio.tts` | `AudioTextToSpeechRequest` -> `AudioTextToSpeechResponse` |
| ASR | `audio.asr` | `AudioSpeechRecognitionRequest` -> `AudioSpeechRecognitionResponse` |
| 音乐描述 | `audio.caption` | `AudioCaptionRequest` -> `AudioCaptionResponse` |
| 音乐生成 | `audio.music` | `AudioMusicRequest` -> `AudioMusicResponse` |
| 音频增强 | `audio.enhance` | `AudioEnhanceRequest` -> `AudioEnhanceResponse` |
| 视频生成 | `video.generate` | `VideoGenerateRequest` -> `VideoGenerateResponse` |
| 视频编辑 | `video.edit` | `VideoEditRequest` -> `VideoEditResponse` |
| 视频续写 | `video.extend` | `VideoExtendRequest` -> `VideoExtendResponse` |
| 视频放大 | `video.upscale` | `VideoUpscaleRequest` -> `VideoUpscaleResponse` |
| Computer Use | `agent.computer_use` | `ComputerUseRequest` -> `ComputerUseResponse` |

method 已存在不表示任意模型都支持该能力。最终可用集合以 `models.list`、Provider inventory 和 route 结果为准。

## 4. 通用请求语义

typed request 共同字段：

| 字段 | 规则 |
| --- | --- |
| `exact_model` | 必填；固定一次物理模型与 Provider Instance |
| `trace_id` | 可选业务 trace；kRPC `sys[2]` 仍是传输 trace |
| `execution_mode` | `immediate`（默认）或 `stream`；以所选 operation 支持为准 |
| `idempotency_key` | 建议对有副作用/计费的请求设置；相同 key 必须对应相同请求体 |
| `task_options.parent_id` | 可选父任务 |
| `task_options.omit_input` | 可选布尔值。设为 `true` 时，Task Manager 的请求快照只保留省略原因、字节数与指纹。含 Base64 或 URL 资源时自动生效 |

若应用必须省略任务输入，应先在不带敏感内容的 `route.resolve` 响应中确认 `supports_task_input_omission` 为 `true`，再在实际请求中指定该选项。该选项不影响业务结果或 `INFO` 诊断日志。

Helper 与 `route.resolve` 另接受 `logical_model`、`requirements`、`disable`、`policy` 和可选
`route_group`（调用者自己的一个路由策略组 ID，通常由 lib_opendan 按会话绑定传入）。不存在或不属于调用者的组当作没传，不报错，响应的 `route_trace.route_group_ignored = true`，两种情况不作区分；组是否生效看 `route_trace.usecase_layer` 是否为 `route_group`，组里没给这个用途设模型时由下层决定（[aicc_api设计.md §3.7](aicc_api设计.md#37-route-trace)）。需要组必须生效的调用方，先用 `route.resolve`（不推理、不计费）检查这两个字段再调用。请求字段默认拒绝未知字段，调用方应尽早发现拼写错误；已删除的 `session_overlay`、`allow_fallback`、`runtime_failover` 会被拒绝。响应相反：`route_trace` 会增加字段，解析时忽略不认识的字段。

## 5. 消息与资源

LLM 消息使用 `AiMessage { role, content[] }` 的 content-block 模型，不把多模态内容拼进纯文本。支持的内容形态以 `AiContent` 枚举为准，包括 text、resource、tool call/result、thinking 和受控 Provider state。

非文本输入统一使用：

```json
{ "kind": "url", "url": "https://example/image.png", "mime_hint": "image/png" }
```

```json
{ "kind": "base64", "mime": "image/png", "data_base64": "..." }
```

```json
{ "kind": "named_object", "obj_id": "<BuckyOS ObjId>" }
```

输入 URL 会经过服务端策略、大小与 MIME 校验；Named Object 会做租户鉴权。Provider 协议为 `BytesOnly` 时 URL 在首次调用前下载；`UrlOrBytes` 先直传并仅在明确的 URL 拒绝后转 bytes 重试；`UrlOnly` 先直传，仅在配置了公网 Named Object 下载入口时才可在明确拒绝后落入 NDN、换用公网 URL 重试，否则不重试。异步重提保持 BuckyOS task id，替换其远端 task id。较大输出应返回 `ResourceRef`/artifact，而不是把二进制放入诊断或错误字段。

Provider 输出的 `ResourceRef::Url` 不保证可匿名下载。AICC 在返回结果时登记其来源，调用方通过 `open_artifact_url_reader(url, artifact_id?)` 按需读取；`artifact_id` 可省略，不使用 `task_id`。跨进程入口固定为 `POST /kapi/aicc/artifact/open`，成功响应是原始字节流。AICC 只打开已登记且属于当前 tenant/user 的 Provider URL；未登记普通 URL 不处理，跨 tenant、跨 user 或 artifact id 不匹配必须拒绝。

## 6. 响应与任务

typed response 共同字段为：`task_id`、`status`、业务结果、`usage?`、`cost?`、
`finish_reason?`、`provider_task_ref?`、`route_trace?`、`event_ref?`、`error?`。

`status` 值为 `succeeded | running | failed`：

- `succeeded`：业务结果已经可读；
- `running`：通过 `event_ref`/TaskMgr 观察后续状态，不能重复创建任务；
- `failed`：读取结构化 `error`，不能只按空结果判断。

合同版本 2 增加 `inference.lookup`。传入原 `method` 和 `idempotency_key` 即可在等待期间只读查询自己的任务，无需重发提示词。查不到时返回 `state=not_found`，不产生任务。Web SDK 的 `helperLlmChatWithHandle` 和 `chatCompletionsCreateWithHandle` 创建一次推理，句柄提供原 Promise `result`、`idempotencyKey`、`getStatus()` 和 `cancel()`。已有 Promise 方法不变。

拿到 `task_id` 后可以尝试取消。

```json
{
  "method": "cancel",
  "params": { "task_id": "aicc-task-id" },
  "sys": [1004, "<session_token>", "trace-cancel-42"]
}
```

响应 `CancelResponse { task_id, accepted }`。`accepted=true` 表示 AICC 已受理取消。应用停止等待、AICC 受理取消、上游停止生成是三个独立事件。取消后原推理可返回 `status=failed`、`error.code=cancelled`。通过 `inference.lookup` 的 `upstream_cancel` 核对上游状态，通过 `usage_status` 和 `usage` 核对最终用量。未报告用量时保持 `unknown`。字段与示例见 [AICC API 设计 §2.8–2.9](aicc_api设计.md#28-cancel)。

## 7. 路由控制

`ModelRequirement` 用于硬需求，例如 `tool_call`、`json_schema`、`web_search`、
`vision`、`image_generation`、`min_context_tokens`、视频生成需求 `video` 和 canonical field 要求。`ModelDisable` 用于显式禁用能力。

逻辑路由中只有默认逻辑树里标了 `web_search` 的 LLM 用途可以启用云端联网搜索（预装版本是 `llm.chat`、`llm.research`、`llm.explore`、`llm.vision`；随逻辑树订阅更新）；这些入口不把联网搜索作为硬性选模条件。本次路由的模型、Adapter 和 Provider discovery 均支持 `web_search` 且未被目录或请求禁用时，AICC 默认向云端开放搜索，由模型决定是否调用。其他逻辑入口（含 `llm.plan`、`llm.code`、规格、家族和自定义路径）会强制禁用 `web_search`，并在 route trace 中记录；入口限制在“不可用时”策略换模型后仍生效；由兜底 LLM 提供时按 `llm.fallback` 入口处理，不开放联网搜索。OpenAI Responses（含 SN）追加 `web_search`，Gemini Interactions 追加 `google_search`，OpenRouter Responses 转换为 `openrouter:web_search`，Claude Messages 追加 `{ "type": "web_search_20250305", "name": "web_search" }`；这些服务端工具与调用方的函数工具共存。不支持搜索的模型仍可使用 Agent 提供的工具；`disable.web_search = true` 关闭云端搜索。

`response_format` 只有 `text` 和 `json_schema`，不提供 JSON mode（`json_object`）：它和 OpenAI Responses 的搜索互斥，Claude Messages 也不接受。`json_schema` 和搜索可以共存，OpenAI Responses 与 Gemini Interactions 已实测；Claude 未实测，它的搜索始终带 citations，而 citations 与 `output_config.format` 同用时返回 400。

仅使用 Responses 格式的其他 Adapter 不会因此继承搜索能力。

`chat.completions.create` 精确模型请求接受可选布尔字段 `web_search`，默认 `false`。显式设置 `true`（Playground 的“启用联网搜索”复选框）要求目标模型、Adapter 和 Provider 支持搜索，不支持时路由报错；启用只开放搜索能力，是否实际搜索由模型决定。该开关不改变上述逻辑入口限制。Claude 返回的 `server_tool_use` 和 `web_search_tool_result` 通过 `provider_state` 保存在响应及任务记录中，可用于核实是否实际发起搜索。MiniMax 等兼容 Messages 格式的 Adapter 不继承 Claude 搜索能力。

协议依据：[Claude Web search](https://platform.claude.com/docs/en/agents-and-tools/tool-use/web-search-tool)、[OpenAI Web search](https://developers.openai.com/api/docs/guides/tools-web-search)、[Gemini Google Search](https://ai.google.dev/gemini-api/docs/google-search)、[OpenRouter Web Search](https://openrouter.ai/docs/guides/features/server-tools/web-search)。

`RoutePolicy` 支持：`fast | balanced | quality` profile、`local_only`、`no_fallback`（本次请求关闭用途的“不可用时”策略）、explain、Provider allow/block、最大成本（`max_cost`）和最大延迟（`max_latency_ms`）。请求策略只能收紧管理员层：屏蔽列表追加，允许列表与管理员的列表同时生效，成本上限和延迟门槛只能更低；profile 只在管理员没有锁定时生效。它不能选用途的模型、不能打开“不可用时”策略，也不能赋予模型/adapter 不存在的能力。

**调用失败默认不换模型或 Provider。** 返回的是 Provider 的真实错误（Provider 实例名、精确模型、上游原因），应据此修 Provider 配置。换模型只来自用途的“不可用时”策略：`none`（默认，不切换）、`same_model`（同一个模型换 Provider）、`not_pricier`（换下一个不更贵的模型）、`next_model`（换下一个模型），由管理员或用户在用途表里手工打开。它只对 Helper 生效，每次请求最多换一次，只在重试后仍超时 / 5xx / 连接失败、模型已下线、上游配额耗尽、用户额度规则拒绝该模型或 Provider 被标记为故障时触发；400、401、403、409、取消、已产生用量的失败不触发。发生切换时响应的 `route_trace.fallback` 标出原模型、实际模型和策略，备选也失败时错误同时给出两边原因。请求只能用 `no_fallback: true` 关闭，不能打开或指定目标。原则见 [aicc_router.md §9](aicc_router.md#9-fallback-与失败处理)。

七个 LLM 用途没有任何模型、且管理员打开了兜底 LLM（`llm.fallback`）时，请求由兜底 LLM 提供，响应 `route_trace.fallback.kind = "coverage"`；调用方应在会话里显示警告。

请求不能绕过管理员层锁定的策略和用途格子。显式 exact model 不换模型。

## 8. 管理接口

| 目标 | method |
| --- | --- |
| 获取/更新路由配置（管理员：Provider 权重与路由调整命令） | `routing.get`, `routing.update`, `routing.preview` |
| 用途表（所有能用 AI 的用户；管理员层要求管理员） | `routing.usecases`, `routing.usecase.set` |
| 路由策略组与应用、用户绑定 | `routing.groups.list`, `routing.groups.create`, `routing.groups.update`, `routing.groups.delete`, `routing.bindings.list`, `routing.bindings.set`, `routing.bindings.remove` |
| 原子重载 settings | `service.reload_settings` |
| 列出模型 | `models.list` |
| Provider/adapter catalog | `provider.catalog`, `protocol_adapter.list` |
| 校验/新增 Provider | `provider.validate`, `provider.add` |
| 列表/健康/更新/删除 | `provider.list`, `provider.health`, `provider.update`, `provider.delete` |
| 立即刷新库存 | `provider.refresh_models` |
| 事件 | `events.list` |
| 用量/route trace | `usage.query`, `trace.query`；用户策略、价目表与 Credit（`policy.*` / `price.*` / `credit.*`）见 [aicc_user_policy.md](aicc_user_policy.md) |
| 配置订阅（metadata）状态、立即检查（管理员）、生效配置项的来源 | `metadata_feed.status`, `metadata_feed.check_now`, `metadata_items.list` |

配置写入使用 `expected_settings_revision` 做 CAS。收到 `settings_revision_conflict` 后必须重新读取、重放用户意图，不能盲目覆盖。`provider.validate` 不写配置；`provider.add/update/delete` 才改变 system-config 并发布新 runtime。

路由相关的字段与语义（字段级以 `buckyos-api/src/aicc_routing.rs` 为准，说明见 [aicc_api设计.md §2.12–§2.13](aicc_api设计.md)）：

- `routing.usecases {view?, without_provider?}` 返回 29 个用途加兜底 LLM 一行的用途表：当前模型及来源层、各层的值与锁、`on_unavailable` 及其来源、“不可用时会换到谁”（`fallback_to`）和覆盖状态（`covered` / `fallback_llm` / `uncovered`）。`view` 为 `self`（默认）、`zone`（管理员）、`group:<id>` 或 `app:<app_id>`；`without_provider`（管理员）预演删除或停用某个 Provider 后的表。
- `routing.usecases` 的 `default_tree {kind: preinstalled | publisher | local, publisher?, layer?, iat}` 说明默认层（逻辑树）来自预装、哪个发布者还是本地覆盖，以及发布时间。
- `routing.usecase.set {target: zone | user | group:<id>, usecase, model?, on_unavailable?, enabled?, clear?, revision}`。`model` 必须是对调用者可见、满足用途要求的精确模型 `model@provider`；`locked` 只能写在 `zone`；`enabled` 只用于 `llm.fallback`、只能写在 `zone`。`revision` 取 `routing.usecases` 对应视角的 `revision`，不一致返回 `settings_revision_conflict`。
- 用户管理自己的策略组和 App 绑定。管理员可通过 `routing.bindings.set {user_id, group_id}` 将自己的组分配给指定用户作为默认路由。删除组同时清除应用和用户绑定。
- `provider.update` 的 `marked_faulty: true | false` 手工标记故障，`provider.list` 的实例带 `marked_faulty`。被标记的 Provider 仍参与路由，但不再收到请求：有“不可用时”策略的用途直接改用备选，其余立即返回 `no_provider_available`（`details.reason = "marked_faulty"`）。
- `provider.validate` 的 `usecase_coverage` 列出整个 Zone 每个用途在加上这个 Provider 前后的模型与覆盖状态（取代 `routing_candidates`）。
- `usage.query` 的用量事件带 `fallback_from`（被策略替换掉的精确模型），过滤条件 `fallback_only` 只看这类用量。
- `usage.query` 默认包含从其他 Zone 迁入的历史用量。`filters.local_only` 为 `true` 时，只统计本 Zone 产生的用量，过滤在聚合、计数和分页之前生效。
- `usage.query` 的事件页按时间排序：`sort_order` 为 `desc`（默认）或 `asc`，时间相同按 `event_id`，同一方向；`total_count` 与顺序无关，游标不能跨顺序使用。翻页示例见 [aicc_usage_log_db_requirements.md §7](aicc_usage_log_db_requirements.md#7-query-requirements)。迁入的用量事件带 `origin_zone`。
- metadata 经[配置订阅](../arch/config_feed.md)（命名空间 `aicc`）更新：`metadata_feed.status` 返回生效配置的 `generation`、组件状态 `feed`（各订阅地址、各发布者、冲突与错误）和各 Provider 的 `metadata_applied_seq` / `routable` / `last_error`；`metadata_feed.check_now`（写 settings 权限）立即拉取并合成，返回 `report` 与新的状态；`metadata_items.list` 列出每个 `(kind, id)` 的来源（`preinstalled` / `publisher` / `local`）、信用、`iat` 和被遮住的候选。信用表与订阅地址是系统配置，由 control_panel 的 `config_feed.publishers.*` / `config_feed.sources.*` 读写，不在 AICC 里改；修改在下一次拉取或 `check_now` 时生效。字段见 [aicc-mgr.md §4.8](aicc-mgr.md#48-metadata_feedstatus--metadata_feedcheck_now--metadata_itemslist)。
- `events.list` 的路由事件：`unavailable_fallback`、`provider_marked_faulty`、`provider_fault_cleared`、`usecase_model_missing`、`usecase_model_recovered`、`usecase_updated`。

管理权限与普通推理权限分离。所有管理响应必须脱敏。

## 9. Rust 调用示例

```rust
use buckyos_api::{AiMessage, AiRole, AiccClient, LlmChatHelperRequest};

let messages = vec![AiMessage::text(AiRole::User, "你好".to_owned())];
let mut request = LlmChatHelperRequest::new("llm.chat", messages);
request.idempotency_key = Some("chat-42".to_owned());
let response = client.helper_llm_chat(request).await?;
```

也可以先使用 `RouteResolveRequest::new(ApiType::Llm, "llm.chat")`，再用响应中的
`selected_exact_model` 构造 `LlmChatInvokeRequest`。`AiccClient::invoke(AiccCall)` 只覆盖核心路由与推理调用；管理面使用对应 typed client method。

## 10. 错误处理与重试

所有 AICC 错误都以 kRPC 的详细错误发出：wire 上除了 `error` 文本，还有 `code`（稳定错误码）和 `data`（整个 `AiccError`）。Rust 用 `AiccError::from_krpc_error` 解码，TypeScript 用 `aiccErrorOf` 或直接读 `RPCError` 的 `code` / `data`。稳定 code 见
[Trait 与 Protocol 冻结设计](frozen_trait_protocol.md) §6。

重试规则：

- `no_candidate_model`：没有能服务这个请求的模型（逻辑入口下没有接入的模型，或者没有模型满足请求要求的能力）。检查 Provider 的模型清单和请求要求的能力。`unsupported_operation`：模型不支持所请求的操作或参数，修改参数，或者显式换一个模型。两者原样重试都不会成功，即使标了 `retriable`。AICC 不会自动换模型或 Provider（[aicc_router.md §9](aicc_router.md#9-fallback-与失败处理)）。
- Provider 拒绝动态登录的凭证（SN、另一个 AICC 的跨 Zone 登录）且错误里没有用量时，AICC 重新登录，用新凭证对同一 Provider、同一模型再调用一次；Provider 和模型都不变。静态 API Key 不重试。重新登录失败或再次被拒时返回 Provider 的错误。
- `invalid_*`、schema、permission、policy、budget、idempotency conflict 不自动重试；
- 仅当 `retriable=true` 且请求具有可靠 `idempotency_key` 时重试计费操作；
- 尊重 Provider 的 retry-after；
- Provider 接受任务后的超时不等于任务不存在，应通过 TaskMgr/event 观察；
- 不按 `message`、HTTP 状态或 Provider 私有错误正文做业务分支。

## 11. 冻结后的变更规则

method 名、request/response 字段、enum wire 值、逻辑/exact model 格式、资源 tag、任务状态和错误 code 均是用户合同。任何修改必须同步 Rust SDK、TypeScript 声明、dispatcher、本文、`aicc_api设计.md` 和 DV/contract tests。Beta 2.2 直接切换，不保留旧字段 alias。

例外：从 0.7.0（Beta 2.2）发布起，推理方法、Provider 视图、`artifact/open`、以后的任务观察接口和协议服务端向下兼容（另一个 AICC 把这个 AICC 当成 Provider，高低版本可以互相添加），合同版本 `AICC_CONTRACT_VERSION` 从 1 开始，规则见 [Trait 与 Protocol 冻结设计](frozen_trait_protocol.md) §1 第 7 条与 §7。管理方法不在承诺内。

## Decision 批量求值（2026-09-25）

`decision` 是独立 API Type 与 Capability，method 为 `decision.evaluate`，逻辑入口为 `decision`。请求用共享 `state` 与带稳定 ID 的 `choice | score | boolean` 问题列表；答案保留完整概率分布或为真概率，`confidence` 可缺失且不等于答案概率。Score 为零起点等级索引的期望值。完整字段、校验和示例见 [Decision API](decision_api.md)。

`route.resolve` 的 `requirements.decision` 由实际输入推导；Rust `DecisionEvaluateRequest::requirements()` 与 WebSDK `decisionRequirements()` 提供相同推导。`routing.preview` 接受可选 `requirements`，复用相同资格判断。typed exact 调用重新校验输入能力与大小；首版只支持 immediate，不隐式拆题、不生成解释或执行动作。

## 统一视频生成（2026-10-22）

视频生成统一为 `video.generate`（精确模型）和业务字段相同的 `helper.video_generate`（逻辑模型，默认逻辑路径 `video.generate`）。文本、首尾帧（`keyframe`）、参考图/视频/音频都是同一请求的 `conditions[]`，prompt 用 `@{id}` 引用条件；输出规格放在 `output`。改写已有视频用 `video.edit`，只有具备真实编辑合同的模型可路由。`video.generate/edit/extend/upscale` 的结果统一为 `videos: GeneratedVideo[]`，带 Provider 声明值、AICC 实测值与偏差。`requirements.video` 由请求推导，Rust `VideoGenerateRequest::requirement()` 与 WebSDK `videoGenerationRequirement()` 提供相同推导。显式但模型不支持的条件或规格返回 `unsupported_operation`，不改写、不丢弃。完整字段、能力合同、执行顺序与 Provider 支持矩阵见 [统一视频生成协议](video_generation.md)。
