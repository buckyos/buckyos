# AICC 协议客户端清单

一个协议客户端（代码里叫 Adapter，ID 是 `protocol_adapter_id`）对应一种 API 类型：一组 endpoint 路径、请求和响应结构、凭据放在哪个头。这份清单是我们对世界上主流 AI API 类型的理解，也是“改它需要发版本”的全部内容：

- 给某家 Provider 加模型、让它多用一个已有的客户端、改它的规则，只改 `driver_metadata/*.json`，可以在线下发。
- 新增或修改客户端（包括方言）要改代码、发版本，同时改这份清单。

清单由 `src/frame/aicc/src/protocol/client_catalog_tests.rs` 校验：注册表里的客户端必须与表格一一对应，表格由测试生成，每个方言必须在下面有残余差异一节。客户端变化后运行：

```bash
AICC_UPDATE_CLIENT_CATALOG_DOC=1 cargo test -p aicc protocol_client_catalog_document_matches_the_registry
```

层的含义：

- **A 标准，官方口径**：按 API 所属平台的官方文档实现。同一协议族的客户端共用 endpoint 和凭据。
- **A 标准，生态口径**：兼容这种 API 的第三方服务普遍采用的写法（ID 以 `legacy-` 开头）。它基于官方口径的客户端，只覆盖差异。
- **B 官方独有**：只有该平台自己提供的 API，不对自定义 Provider 开放。
- **方言**：某一家对标准客户端的偏离，配置表达不了的部分才留在这里。目标是逐步并入标准客户端或配置。
- **C 原生**：平台自己的媒体或任务协议。

实例的客户端集合：Known Provider 在 `known-providers/*.json` 里声明默认客户端 `protocol_adapter_id` 和有序的 `extra_protocol_adapters`；自定义实例的集合就是它 settings 里的 `protocol_adapters` 列表，第一项是默认客户端，可以跨协议族，每项只能是“对自定义开放”的客户端。每个客户端有自己的 base：列表项或 extra 项写的模板（`{base}` 是实例 base，`{origin}` 是协议加主机，或者绝对地址），没写时用客户端描述的 `default_base_url`，目前全部是 `{base}`。凭据同理：列表项写了就用写的，没写用客户端自己声明的头。模型规则里的 operation 写成 `<客户端>/<operation>` 时指定客户端，裸写时属于规则级 `protocol_adapter_id`，再没有就属于实例的默认客户端。

模型发现按默认客户端的协议族选，地址从默认客户端解析出的 base 算：OpenAI 族 `{base}/models`，Claude 族 `/v1/models`（官方口径发 `anthropic-version`，生态口径不发），Gemini 族 `models`。自定义实例同样用 `standard-models`，协议族取列表第一项的族。另有实现的见 `discovery_behavior_id`：`standard-models`、`catalog-only`、`volcengine-ark-models`（方舟的 `status`）、`openrouter-models`（OpenRouter 目录协议）、`sn-models`（SN 的信封）、`aicc-models`（另一个 Zone 的 AICC），以及网关的三个：

- `litellm-model-info`：`GET {origin}/model/info`。`model_name` 是调用用的 ID，`litellm_params.model` 去掉厂商前缀后用于匹配目录，`model_info.mode` 决定 API 类型；管理员配置的每 token 价格带进库存，LiteLLM 内置价格表的数不取。
- `lmstudio-models`：`GET {origin}/api/v1/models`。`type` 决定 API 类型，上下文窗口取 `max_context_length` 或 `context_length`；未加载的模型照样列出（LM Studio 按需加载）。
- `ollama-tags`：`GET {origin}/api/tags`，再逐个 `POST {origin}/api/show`（限并发）。`capabilities` 决定 API 类型，上下文窗口取 `model_info.<arch>.context_length`；用于匹配的 ID 把 `:` 换成 `-` 并去掉 `:latest`，调用时仍发原始 ID。

“对自定义开放”和“探测”两列由客户端描述声明（`custom_provider_selectable`、`probe`），不在 Provider Rules 里。探测只在添加自定义实例时由 `provider.probe` 用：对每个声明了探测的客户端发一个空 JSON 的 POST，404/405 是不存在，400/415/422 是存在，401/403 是凭据被拒，超时和 5xx 是未知；没有探测声明的客户端（`gemini-generate-content`）取 Gemini 族模型列表 `{origin}/v1beta/models` 的结果。存在的客户端按偏好顺序 `legacy-openai-chat-completions`、`openai-chat-completions`、`openai-responses`、`legacy-claude-messages`、`claude-messages`、`gemini-generate-content`、其余按表格顺序预选，生态口径客户端存在时不再预选它的基础客户端。运行时不探测。

回放历史工具调用时，`openai-chat-completions`、`legacy-openai-chat-completions` 和 `openai-responses` 从结构化参数生成 `arguments` 字符串前，按键名排序，保持相同历史的请求前缀稳定。Responses 能直接回放同一来源的原生调用时，保留原始 `arguments` 字符串，包括键序和空白。

<!-- BEGIN GENERATED CLIENTS -->
| 客户端 | 层 | 平台 | 协议族 | 基础客户端 | 对自定义开放 | 探测 | operation |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `openai-responses` | A 标准，官方口径 | OpenAI | `openai` | — | 是 | `POST {base}/responses` | `responses.background`<br>`responses.create` |
| `openai-chat-completions` | A 标准，官方口径 | OpenAI | `openai` | — | 是 | `POST {base}/chat/completions` | `chat.completions.create` |
| `openai-embeddings` | A 标准，官方口径 | OpenAI | `openai` | — | 是 | `POST {base}/embeddings` | `embeddings.create` |
| `openai-images` | A 标准，官方口径 | OpenAI | `openai` | — | 是 | `POST {base}/images/generations` | `images.edit`<br>`images.generate` |
| `openai-audio` | A 标准，官方口径 | OpenAI | `openai` | — | 是 | `POST {base}/audio/speech` | `audio.speech`<br>`audio.transcriptions` |
| `openai-videos` | A 标准，官方口径 | OpenAI | `openai` | — | 是 | `POST {base}/videos` | `videos.create` |
| `claude-messages` | A 标准，官方口径 | Anthropic | `claude` | — | 是 | `POST {origin}/v1/messages` | `messages.create` |
| `gemini-generate-content` | A 标准，官方口径 | Google | `gemini` | — | 是 | — | `models.embedContent`<br>`models.generateContent`<br>`models.predictLongRunning` |
| `rerank` | A 标准，官方口径 | Cohere / Jina 口径 | `rerank` | — | 否 | — | `rerank.create` |
| `legacy-openai-chat-completions` | A 标准，生态口径 | OpenAI 兼容生态 | `openai` | `openai-chat-completions` | 是 | `POST {base}/chat/completions` | `chat.completions.create` |
| `legacy-claude-messages` | A 标准，生态口径 | Anthropic 兼容生态 | `claude` | `claude-messages` | 是 | `POST {origin}/v1/messages` | `messages.create` |
| `legacy-openai-audio` | A 标准，生态口径 | vLLM-Omni 语音口径 | `openai` | `openai-audio` | 否 | — | `audio.speech` |
| `llama-server-tts` | A 标准，生态口径 | llama.cpp 语音口径 | `openai` | `openai-audio` | 否 | — | `audio.speech` |
| `gemini-interactions` | B 官方独有 | Google | `gemini` | — | 否 | — | `interactions.background`<br>`interactions.create` |
| `aicc-krpc` | B 官方独有 | BuckyOS | `aicc` | — | 否 | — | `agent.computer_use`<br>`audio.asr`<br>`audio.caption`<br>`audio.enhance`<br>`audio.music`<br>`audio.tts`<br>`chat.completions.create`<br>`decision.evaluate`<br>`embedding.multimodal`<br>`embedding.text`<br>`image.bg_remove`<br>`image.img2img`<br>`image.inpaint`<br>`image.upscale`<br>`images.generate`<br>`rerank`<br>`vision.caption`<br>`vision.detect`<br>`vision.ocr`<br>`vision.segment` |
| `bailian-responses` | 方言 | 阿里云百炼 | `openai` | `openai-responses` | 否 | — | `responses.create` |
| `openrouter-responses` | 方言 | OpenRouter | `openai` | `openai-responses` | 否 | — | `responses.create` |
| `fal-queue` | C 原生 | fal | `fal` | — | 否 | — | `queue.submit` |
| `minimax-media` | C 原生 | MiniMax | `minimax` | — | 否 | — | `image_generation.create`<br>`music_generation.create`<br>`speech_to_text.create`<br>`t2a.create`<br>`video_generation.create`<br>`video_generation.v2.create` |
| `doubao-media` | C 原生 | 火山方舟 | `doubao` | — | 否 | — | `ark.contents.generate`<br>`ark.embeddings.multimodal`<br>`ark.images.generate` |
| `doubao-speech` | C 原生 | 豆包语音 | `doubao` | — | 否 | — | `asr.recognize.flash`<br>`asr.recognize.idle.submit`<br>`asr.recognize.submit`<br>`tts.unidirectional` |
| `bailian-media` | C 原生 | 阿里云百炼 | `bailian` | — | 否 | — | `dashscope.image_edit`<br>`dashscope.image_generation`<br>`dashscope.image_synthesis`<br>`dashscope.video_synthesis` |
| `glm-video` | C 原生 | 智谱 | `glm` | — | 否 | — | `videos.generate` |
| `openrouter-native` | C 原生 | OpenRouter | `openrouter` | — | 否 | — | `audio.speech`<br>`chat.completions.create`<br>`decisions.create`<br>`images.generate`<br>`videos.create` |
| `typesafe-systemone` | C 原生 | TypeSafe | `typesafe-systemone` | — | 否 | — | `systemone.evaluate` |
<!-- END GENERATED CLIENTS -->

## 方言的残余差异

### `bailian-responses`

百炼 Responses 兼容接口的差异（2026-11-27 按官方文档核对，都仍受支持）：`session_cache` 参数改成 `x-dashscope-session-cache` 请求头；视频输入改写成 `input_video`（官方只支持公网 URL，且只有 `qwen3.8-omni-flash`）。思考开关用标准的 `reasoning.effort`，官方已标为将废弃的 `enable_thinking` 不再支持。`web_search` 不在客户端里处理：官方列出的 Qwen4-Max、Qwen3.8、Qwen3.7、Qwen3.5 系列在 Model Driver 里声明了这项能力。

### `openrouter-responses`

OpenRouter Responses 的差异（2026-11-27 按官方文档核对，都仍受支持）：OpenRouter 自己的请求参数（`provider`、`plugins`、`models`、`cache_control` 等；`route` 已标为废弃）透传进请求体；`web_search` 工具类型改写成官方推荐的 `openrouter:web_search`；用量里的 `cost` 按 USD 读。直接发文档（`input_file`）官方写明对所有模型可用，不再关掉，是否发出由 Model Driver 的 `document` 能力决定。

## 生态口径客户端说明

### `legacy-openai-audio`

自建语音服务实现的 OpenAI 语音接口，以 vLLM-Omni 的 speech API 为准（`src/tools/qwen3_tts_server` 实现同一子集），用于本地个人音色（`aicc_api设计.md` §10.5）。与 `openai-audio` 的差别：`audio/speech` 带 `language`（`English`、`Japanese` 这样的语言名）并可用 `voice` 指名服务端已上传的音色；`POST {base}/audio/voices` 以 multipart `audio_sample`、`name`、`consent`、`ref_text` 上传音色，`DELETE {base}/audio/voices/{name}` 删除。OpenAI 官方的自定义音色需要录制的授权对象、不收逐字稿，没有并入这个客户端。音色上传和删除不是推理 operation，由 AICC 的个人音色服务直接调用，所以不出现在上表的 operation 列里。它不对自定义 Provider 开放（否则 OpenAI 族的自定义实例会在两个 `audio.speech` 之间并列），通过 Known Provider `vllm-omni` 添加。

## 协议服务端

AICC 也挑了几种标准 AI 协议实现服务端（`notepads/aicc-zone-aicc-provider-todo.md` §4.5；图片、音频、视频和 Anthropic 族见 #783），让支持这些协议的软件，以及没有 `aicc-krpc` 的旧版本 AICC，用 API Token 使用本 Zone 的 AI 资源。服务端清单和客户端清单一样，代表我们对主流 AI API 类型的理解，改它需要发版本。下面的表由 `src/frame/aicc/src/protocol_server/catalog_tests.rs` 生成并校验；入口、参数规则、`finish_reason` 或错误映射变化后运行：

```bash
AICC_UPDATE_SERVER_CATALOG_DOC=1 cargo test -p aicc protocol_server_catalog_document_matches_the_registry
```

共同规则：

- **入口：** 都在 `/kapi/aicc/` 下，不改网关。OpenAI 族的 base URL 是 `https://<zone>/kapi/aicc/openai/v1`，Anthropic 族的 base URL 是 `https://<zone>/kapi/aicc/anthropic`（SDK 自己加 `/v1/messages`）。两个前缀下的其它路径（包括 Realtime、Responses、`count_tokens`）返回 404，不交给 kRPC。
- **鉴权：** 只认 API Token：`Authorization: Bearer bkai_…`，组 token 和子账号 token 都可以；不接受会话 token 和 cookie。Anthropic 族也接受 `x-api-key: bkai_…`（Anthropic SDK 的做法，两个都有时用它）；`anthropic-version`、`anthropic-beta` 头接受并忽略，SDK 的 beta 客户端加的 `?beta=true` 也接受。调用者是外部调用者，[用户策略](../../../design/aicc/aicc_user_policy.md)里外部调用者的共同规则全部适用：只执行请求里的精确模型，不走路由和“不可用时”策略。
- **`model`：** 只接受精确模型名 `<provider_model_id>[:<variant>]@<provider_instance_name>`。其它值（包括 `llm.chat` 这样的用途名）、不存在的模型和无权使用的模型得到同一个 404：“The model `…` does not exist or you do not have access to it.”，不透露模型是否存在。
- **不支持流式：** AICC 内部是任务状态更新，没有流。`stream: true`（表单里的 `stream=true` 也一样）返回 400，不做伪流式，也没有 SSE。所以只会用流式调用的软件（例如 Claude Code）不能用这里推理。
- **不静默丢弃：** 每一层对象只接受下面写明的字段，其余字段返回 400 并在 `param` 里写明路径（例如 `messages[0].content[1].image_url.detail`）。表单字段和查询参数也一样。不能映射的参数只在取默认值、等于没写时接受。`null` 等于没写。
- **幂等：** `POST` 可以带 `Idempotency-Key` 头（1–256 个可见 ASCII 字符），作为这次调用的 `idempotency_key`：同一个 key、同一个请求重发，不会再扣一次费。
- **请求体上限：** 32 MiB，与 kRPC 相同；鉴权在读完请求体之后（已知风险，见 `notepads/aicc-zone-aicc-provider-todo.md` §4.15）。
- **上传：** `multipart/form-data` 里的文件按 Base64 内联交给 AICC，所以每个文件受 `ResourceLimits::max_inline_bytes`（4 MiB）限制，超过的返回错误。没有 Files API，`file_id` 一律拒绝。
- **结果：** 图片、音频、视频结果由服务端以调用者身份读回（`NamedObject` 走 artifact 对象，URL 走 artifact URL 读取，Base64 直接解码），交给调用者的是字节，不暴露 AICC 内部的对象 ID 或签名 URL。图片和音频每个结果最多 32 MiB，视频内容按流转发。
- **错误体：** 按协议族：OpenAI 是 `{"error": {...}}`，Anthropic 是 `{"type": "error", "error": {...}}`，见“错误”。

Chat Completions 的 `messages`：

- `system`、`developer`：`content` 是字符串或 `text` 片段数组。
- `user`：`content` 是字符串或片段数组。`text`；`image_url`：data URL 直接内联（MIME 必须是 `image/*`），http(s) URL 按现有资源规则抓取，受 `ResourceLimits` 约束；`detail` 只接受 `auto`；也接受 `image_url` 直接写成 URL 字符串。`file`：`file_data` 必须是 data URL，映射成文档，`filename` 是标题；`file_id` 拒绝（没有 Files API）。`input_audio` 拒绝。
- `assistant`：`content`（字符串、`text` 或 `refusal` 片段、`null`）、`refusal`、`tool_calls`（只接受 `function`，`arguments` 必须是 JSON 对象的字符串，空串等于 `{}`）；`audio`、`function_call` 拒绝；`content` 和 `tool_calls` 至少有一个。`refusal` 按 Chat Completions 客户端的做法存成 `chat_completion_refusal` 的 Provider 状态块，回放给别的协议时降级成文本。
- `tool`：`tool_call_id` 加字符串或 `text` 片段数组。
- 任何角色的 `name` 都拒绝（AICC 的消息没有参与者名）；`function` 角色拒绝。
- `tools[].function`：`name` 必填；`description` 缺省为空；`parameters` 缺省为无参数的对象 schema；`strict: true` 拒绝。
- `response_format`：`text`；`json_schema` 的 `name`、`schema` 必填，`strict` 照传，`description` 拒绝；`json_object` 拒绝（AICC 不支持 JSON 模式）。

Chat Completions 的响应：`id` 是 AICC 的 `task_id`，`model` 是请求里的精确模型，只有一个 choice。文本块拼成 `content`（只有工具调用或拒答时为 `null`），工具调用的 `arguments` 是 JSON 字符串，拒答块写进 `refusal`。thinking 和其它 Provider 状态没有对应字段，不返回（OpenAI 自己也不返回推理内容）。Gemini 模型的多轮工具调用照样能用：调用者自己的历史里没有思考签名，Gemini 适配器在每个模型轮次的第一个函数调用前补上 Gemini 文档规定的占位签名（GenerateContent 和 Interactions 都这样做）。其它要求回放自己 thinking 的模型做多轮工具调用时要用 `aicc-krpc`。模型输出图片或文档时返回 502：第一批不返回媒体。`usage` 来自 AICC 的用量：`prompt_tokens`（含缓存命中）、`completion_tokens`、`total_tokens`，有值时加 `prompt_tokens_details.cached_tokens`、`completion_tokens_details.reasoning_tokens`。

Embeddings 的响应：`data` 按 `index` 排序；`base64` 是小端 `f32` 字节；`usage` 只有 `prompt_tokens`、`total_tokens`。

Images：

- `images/generations` 是 `images.generate`。`response_format` 只接受 `b64_json`：URL 形式要服务端替 AICC 托管图片，不做。`size` 原样交给 AICC 规范化（`1024*1024` 也接受）；`output_format` 换成输出 MIME。
- `images/edits` 只接受 `multipart/form-data`。没有 `mask` 是 `image.img2img`，`image`（或 `image[]`）的每张图都交给它；有 `mask` 是 `image.inpaint`：只接受一张图，`quality` 只接受 `auto`，蒙版按 OpenAI 的语义（透明处是要改的区域，`alpha_zero_is_edit_area`）。`n` 只接受 1。
- 响应是 `{"created", "data": [{"b64_json"}], "output_format", "usage"}`；结果的格式都相同时才写 `output_format`，有 token 用量时才写 `usage`（有图片输入 token 时加 `input_tokens_details`）。

Audio：

- `audio/speech` 是 `audio.tts`，响应体是音频字节（`Content-Type` 是结果的 MIME），`response_format` 缺省为 `mp3`，与 OpenAI 相同。`voice` 是预置音色名时，按 AICC 的 OpenAI 音色画像换成 `gender` + `style`，由 AICC 给目标模型选音色，所以别的 Provider 的模型也能用 OpenAI 的音色名；画像相同的两个名字（`ash` 与 `verse`、`coral` 与 `nova`）在 OpenAI 模型上得到后者。`vref_…`（字符串或 `{"id": "vref_…"}`）是个人音色；AICC 现在不给 API Token 和跨 Zone 登录用个人音色，所以它返回 400 `voice_unavailable`，留着是为了以后放开时不改协议。`instructions` 是 `voice.instructions`。
- `audio/transcriptions` 是 `audio.asr`，只接受 `multipart/form-data`。`response_format`：`json`、`text`（纯文本）、`verbose_json`（要分段时间）、`srt`、`vtt`、`diarized_json`（要说话人）。`verbose_json` 的分段只有 `id`、`start`、`end`、`text`；`timestamp_granularities` 只接受 `segment` 且只在 `verbose_json` 下。模型没给分段时间而格式需要时返回 502 `unsupported_output`。`usage` 是 token 用量，没有时是音频时长。

Videos：

- 视频是 AICC 任务，视频 id 就是 `task_id`。`POST /videos`、`/videos/edits`、`/videos/extensions` 接受 JSON 或 `multipart/form-data`，调用后立即返回视频对象：任务在跑是 `in_progress`，模型立即完成的是 `completed`；调用本身失败（额度、参数、模型）是 HTTP 错误，不是 `failed` 的视频。
- `input_reference`（文件，或 JSON 里的 `{"image_url"}`）是起始关键帧 `Keyframe { position: start }`。
- `size`（`WxH`）是 `output.size: {width, height}`。AICC 把尺寸当偏好（`design/aicc/video_generation.md` §2.3）：列出了这个尺寸的模型照它出；别的模型用最近的档位或尺寸，比例取最近的（Gemini 的 `640x360` 是 360p 16:9），不拒绝。视频按模型出的样子返回，不裁剪不缩放；完成后 `size` 是视频的实际尺寸，差异在 AICC 结果的 `deviations` 里。`seconds` 是 `output.duration_seconds`。
- `/videos/edits`、`/videos/extensions` 的 `video` 是上传的文件，或 `{"id"}`：调用者自己已完成的视频，取它的第一个结果。用 `{"id"}` 时 `model` 缺省为原视频的模型；上传时 `model` 必填。`model` 是 AICC 的扩展参数：OpenAI 的这两个端点不带 `model`。OpenAI Python SDK（3.65 实测）的 `videos.edit` / `videos.extend` 传 `video={"id": …}` 会在客户端报错（它把 `video` 当文件取），要写成 `video=NOT_GIVEN, extra_body={"video": {"id": …}}`（SDK 把它摊平成表单字段 `video[id]`），或用 `client.post` 发 JSON。
- `GET /videos/{video_id}` 只查调用者自己的视频任务（同一租户、同一用户、视频方法）；别人的、不存在的、不是视频的任务一样 404 `video_not_found`。`progress` 只有 0 和 100；任务记录不保存请求，所以 `prompt` 是 `null`，`seconds`、`size` 只在完成后从结果元数据取；`completed_at`、`expires_at`、`remixed_from_video_id` 是 `null`。失败的任务 `status` 是 `failed`，`error` 是 AICC 错误的 `code`、`message`。
- `GET /videos/{video_id}/content` 按流返回第一个视频；`variant` 只接受 `video`（AICC 没有缩略图和 spritesheet）。没完成的视频取内容、拿去编辑或延长，返回 400 `video_not_ready`。
- 列出、删除视频和 `remix` 不实现。

Anthropic Messages：

- `system` 是字符串或 `text` 块数组。`messages` 只有 `user` 和 `assistant`，`content` 是字符串或块数组。
- `user` 的块：`text`；`image`、`document`（`source` 是 `base64` 或 `url`；`document` 还接受 `text` 来源，`title` 是标题）；`tool_result`（`content` 是字符串或 `text`、`image`、`document` 块，`is_error` 照传）。`tool_result` 要放在消息开头，它们变成 AICC 的 `tool` 消息，放在这条消息其余内容之前。`file` 来源、`search_result` 拒绝。
- `assistant` 的块：`text`、`tool_use`、`thinking`、`redacted_thinking`。调用者传回的 thinking 不知道来自哪个 Provider 实例，按 AICC 的 Provider 状态规则不交给模型。Gemini 模型因此收到占位签名（见上文 Chat Completions），多轮工具调用照常；其它要求回放 thinking 的模型做多轮工具调用时要用 `aicc-krpc`。
- 任何块上的 `cache_control` 和请求级的 `cache_control` 都拒绝（AICC 不暴露缓存控制）；启用的 `citations` 拒绝。`tools` 只接受自定义工具（`type` 缺省或 `custom`），服务器工具拒绝。`output_config.format` 的 `json_schema` 是 `response_format`；`effort` 拒绝。`thinking`、`top_k` 拒绝。
- 响应：`id` 是 `task_id`，`content` 依次是 thinking（有签名时）、`redacted_thinking`、文本和 `tool_use` 块。`usage.input_tokens` 按 Anthropic 的口径不含缓存读写，缓存读写分别写进 `cache_read_input_tokens`、`cache_creation_input_tokens`。

`/models`：Provider 视图里能用这个协议族某个端点执行的精确模型：API 类型属于该族某个端点，且有那个端点用的执行模式（视频端点是 native_task 或 immediate，其它是 immediate）。所以 OpenAI 族列出对话、embedding、图片、语音、转写和视频模型，Anthropic 族只列对话模型；两族都不限 Provider 的厂商。`GET /models/{model}` 只认列表里有的模型，其余 404，与调用时相同。

- OpenAI：`id` 是精确模型，`owned_by` 是 Provider 实例名，`created` 为 0。
- Anthropic：`{"type": "model", "id", "display_name", "created_at"}`，`display_name` 是精确模型，`created_at` 是 `1970-01-01T00:00:00Z`；按 `limit`（1–1000，缺省 20）、`after_id`、`before_id` 分页，返回 `has_more`、`first_id`、`last_id`。

暂时不可用的模型照样列出，调用时返回 503。

<!-- BEGIN GENERATED SERVERS -->
### 入口

| 协议族 | 方法 | 路径 | AICC 方法 | API 类型 |
| --- | --- | --- | --- | --- |
| `openai` | `POST` | `/kapi/aicc/openai/v1/chat/completions` | `chat.completions.create` | `llm` |
| `openai` | `GET` | `/kapi/aicc/openai/v1/models` | `models.list`（`view: provider`） | — |
| `openai` | `GET` | `/kapi/aicc/openai/v1/models/{model}` | `models.list`（`view: provider`） | — |
| `openai` | `POST` | `/kapi/aicc/openai/v1/embeddings` | `embedding.text` | `embedding.text` |
| `openai` | `POST` | `/kapi/aicc/openai/v1/images/generations` | `images.generate` | `image.txt2img` |
| `openai` | `POST` | `/kapi/aicc/openai/v1/images/edits` | `image.img2img`、`image.inpaint` | `image.img2img`、`image.inpaint` |
| `openai` | `POST` | `/kapi/aicc/openai/v1/audio/speech` | `audio.tts` | `audio.tts` |
| `openai` | `POST` | `/kapi/aicc/openai/v1/audio/transcriptions` | `audio.asr` | `audio.asr` |
| `openai` | `POST` | `/kapi/aicc/openai/v1/videos` | `video.generate` | `video.generate` |
| `openai` | `POST` | `/kapi/aicc/openai/v1/videos/edits` | `video.edit` | `video.edit` |
| `openai` | `POST` | `/kapi/aicc/openai/v1/videos/extensions` | `video.extend` | `video.extend` |
| `openai` | `GET` | `/kapi/aicc/openai/v1/videos/{video_id}` | 调用方自己的视频任务 | `video.generate`、`video.edit`、`video.extend` |
| `openai` | `GET` | `/kapi/aicc/openai/v1/videos/{video_id}/content` | 调用方自己的视频任务 | `video.generate`、`video.edit`、`video.extend` |
| `anthropic` | `POST` | `/kapi/aicc/anthropic/v1/messages` | `chat.completions.create` | `llm` |
| `anthropic` | `GET` | `/kapi/aicc/anthropic/v1/models` | `models.list`（`view: provider`） | — |
| `anthropic` | `GET` | `/kapi/aicc/anthropic/v1/models/{model_id}` | `models.list`（`view: provider`） | — |

### OpenAI Chat Completions 参数

| 参数 | 处理 | 说明 |
| --- | --- | --- |
| `model` | 映射 | `exact_model`：只接受精确模型名，其它值 404 |
| `messages` | 映射 | `messages`，见下文 |
| `tools` | 映射 | `tools`：只接受 `function` 工具 |
| `response_format` | 映射 | `response_format`：`text`、`json_schema`；`json_object` 拒绝 |
| `temperature` | 映射 | `temperature`（0–2） |
| `top_p` | 映射 | `top_p`（0–1） |
| `max_completion_tokens` | 映射 | `max_output_tokens` |
| `max_tokens` | 映射 | `max_output_tokens`；与 `max_completion_tokens` 同时出现时必须相等 |
| `stop` | 映射 | `stop`：字符串或字符串数组，不能有空串 |
| `seed` | 映射 | `seed`：只接受非负整数 |
| `web_search_options` | 映射 | `web_search = true`；子字段只接受 `search_context_size = medium` |
| `stream` | 只接受默认值 | `false`：AICC 不支持流式 |
| `tool_choice` | 只接受默认值 | `auto`；没有 `tools` 时也接受 `none` |
| `parallel_tool_calls` | 只接受默认值 | `true` |
| `n` | 只接受默认值 | `1` |
| `presence_penalty` | 只接受默认值 | `0` |
| `frequency_penalty` | 只接受默认值 | `0` |
| `logit_bias` | 只接受默认值 | `{}` |
| `logprobs` | 只接受默认值 | `false` |
| `modalities` | 只接受默认值 | `["text"]` |
| `service_tier` | 只接受默认值 | `auto` |
| `store` | 只接受默认值 | `false` |
| `metadata` | 只接受默认值 | `{}`：只用于 `store` |
| `user` | 接受，不使用 | 最终用户标识，不传给 Provider |
| `safety_identifier` | 接受，不使用 | 最终用户标识，不传给 Provider |
| `stream_options` | 拒绝（只接受不写或 `null`） | 只用于流式 |
| `top_logprobs` | 拒绝（只接受不写或 `null`） | AICC 不返回 logprobs |
| `reasoning_effort` | 拒绝（只接受不写或 `null`） | 推理档位由精确模型的 variant 表达，例如 `gpt-5.1:reasoning-high@<实例>` |
| `verbosity` | 拒绝（只接受不写或 `null`） | AICC 没有这个字段 |
| `audio` | 拒绝（只接受不写或 `null`） | 不支持音频输出 |
| `prediction` | 拒绝（只接受不写或 `null`） | AICC 没有这个字段 |
| `prompt_cache_key` | 拒绝（只接受不写或 `null`） | 缓存由 Provider 自己决定 |
| `prompt_cache_options` | 拒绝（只接受不写或 `null`） | 缓存由 Provider 自己决定 |
| `prompt_cache_retention` | 拒绝（只接受不写或 `null`） | 缓存由 Provider 自己决定 |
| `moderation` | 拒绝（只接受不写或 `null`） | AICC 没有这个字段 |
| `functions` | 拒绝（只接受不写或 `null`） | 已废弃，用 `tools` |
| `function_call` | 拒绝（只接受不写或 `null`） | 已废弃，用 `tool_choice` |

### OpenAI Embeddings 参数

| 参数 | 处理 | 说明 |
| --- | --- | --- |
| `model` | 映射 | `exact_model`：只接受精确模型名，其它值 404 |
| `input` | 映射 | `items`：字符串或字符串数组，不能有空串；token 数组拒绝 |
| `dimensions` | 映射 | `dimensions` |
| `encoding_format` | 映射 | `float`（缺省）或 `base64`（小端 `f32`）；结果总是内联返回（`prefer_artifact = false`） |
| `user` | 接受，不使用 | 最终用户标识，不传给 Provider |

### OpenAI Images generations 参数

| 参数 | 处理 | 说明 |
| --- | --- | --- |
| `model` | 映射 | `exact_model`：只接受精确模型名，其它值 404 |
| `prompt` | 映射 | `prompt` |
| `n` | 映射 | `n`（1–10） |
| `size` | 映射 | `size`：`WxH` 或 `auto`，AICC 统一写法后按模型检查 |
| `quality` | 映射 | `quality`，原值交给模型 |
| `style` | 映射 | `style`，原值交给模型 |
| `output_format` | 映射 | `output.media_type`：`png`、`jpeg`、`webp` |
| `response_format` | 只接受默认值 | `b64_json`：结果只以 base64 返回 |
| `background` | 只接受默认值 | `auto` |
| `moderation` | 只接受默认值 | `auto` |
| `output_compression` | 只接受默认值 | `100` |
| `partial_images` | 只接受默认值 | `0`：只用于流式 |
| `stream` | 只接受默认值 | `false`：AICC 不支持流式 |
| `user` | 接受，不使用 | 最终用户标识，不传给 Provider |
| `safety_identifier` | 接受，不使用 | 最终用户标识，不传给 Provider |
| `complexity` | 拒绝（只接受不写或 `null`） | AICC 没有这个字段 |
| `frame_count` | 拒绝（只接受不写或 `null`） | AICC 不生成动图 |
| `frame_duration_ms` | 拒绝（只接受不写或 `null`） | AICC 不生成动图 |
| `svg` | 拒绝（只接受不写或 `null`） | AICC 不生成矢量图 |

### OpenAI Images edits 参数（`multipart/form-data`）

| 参数 | 处理 | 说明 |
| --- | --- | --- |
| `model` | 映射 | `exact_model`：只接受精确模型名，其它值 404 |
| `prompt` | 映射 | `prompt` |
| `image` | 映射 | `image.img2img` 的 `images`（多张用 `image[]`）；带 `mask` 时只能一张，走 `image.inpaint` |
| `mask` | 映射 | `image.inpaint` 的 `mask`，透明处是要改的区域（`alpha_zero_is_edit_area`） |
| `size` | 映射 | `output.size` |
| `quality` | 映射 | `quality`；带 `mask` 时只接受 `auto` |
| `output_format` | 映射 | `output.media_type`：`png`、`jpeg`、`webp` |
| `n` | 只接受默认值 | `1` |
| `input_fidelity` | 只接受默认值 | `low` |
| `response_format` | 只接受默认值 | `b64_json`：结果只以 base64 返回 |
| `background` | 只接受默认值 | `auto` |
| `output_compression` | 只接受默认值 | `100` |
| `partial_images` | 只接受默认值 | `0`：只用于流式 |
| `stream` | 只接受默认值 | `false`：AICC 不支持流式 |
| `user` | 接受，不使用 | 最终用户标识，不传给 Provider |
| `safety_identifier` | 接受，不使用 | 最终用户标识，不传给 Provider |
| `complexity` | 拒绝（只接受不写或 `null`） | AICC 没有这个字段 |
| `frame_count` | 拒绝（只接受不写或 `null`） | AICC 不生成动图 |
| `frame_duration_ms` | 拒绝（只接受不写或 `null`） | AICC 不生成动图 |
| `markup` | 拒绝（只接受不写或 `null`） | AICC 没有这个字段 |
| `svg` | 拒绝（只接受不写或 `null`） | AICC 不生成矢量图 |

### OpenAI Audio speech 参数

| 参数 | 处理 | 说明 |
| --- | --- | --- |
| `model` | 映射 | `exact_model`：只接受精确模型名，其它值 404 |
| `input` | 映射 | `text` |
| `voice` | 映射 | `voice`：预置音色名按 AICC 的 OpenAI 音色画像换成 `gender` + `style`（画像相同的 `ash` 与 `verse`、`coral` 与 `nova` 分别得到后者）；`vref_…` 或 `{"id": "vref_…"}` 是个人音色 `voice_ref` |
| `instructions` | 映射 | `voice.instructions` |
| `response_format` | 映射 | `output.media_type`：`mp3`（默认）、`opus`、`aac`、`flac`、`wav`、`pcm` |
| `speed` | 映射 | `speed`（0.25–4） |
| `stream_format` | 只接受默认值 | `audio` |

### OpenAI Audio transcriptions 参数（`multipart/form-data`）

| 参数 | 处理 | 说明 |
| --- | --- | --- |
| `model` | 映射 | `exact_model`：只接受精确模型名，其它值 404 |
| `file` | 映射 | `audio`，以内联资源交给 AICC |
| `language` | 映射 | `language` |
| `response_format` | 映射 | `json`（默认）、`text`、`verbose_json`、`srt`、`vtt`：后三种要分段时间（`timestamps = segment`）；`diarized_json` 是 `diarization = true` |
| `timestamp_granularities` | 只接受默认值 | `["segment"]`，只和 `verbose_json` 一起 |
| `temperature` | 只接受默认值 | `0` |
| `chunking_strategy` | 只接受默认值 | `auto` |
| `stream` | 只接受默认值 | `false`：AICC 不支持流式 |
| `prompt` | 拒绝（只接受不写或 `null`） | AICC 的语音识别不带提示文本 |
| `include` | 拒绝（只接受不写或 `null`） | AICC 不返回 logprobs |
| `known_speaker_names` | 拒绝（只接受不写或 `null`） | AICC 没有已知说话人 |
| `known_speaker_references` | 拒绝（只接受不写或 `null`） | AICC 没有已知说话人 |
| `keywords` | 拒绝（只接受不写或 `null`） | AICC 没有这个字段 |
| `languages` | 拒绝（只接受不写或 `null`） | 用 `language` |

### OpenAI Videos 参数（JSON 或 `multipart/form-data`）

| 参数 | 处理 | 说明 |
| --- | --- | --- |
| `model` | 映射 | `exact_model`：只接受精确模型名，其它值 404 |
| `prompt` | 映射 | `prompt` |
| `seconds` | 映射 | `output.duration_seconds`：正整数秒（如 `"8"`） |
| `size` | 映射 | `output.size`：`WxH`；模型给不出时用它最近的尺寸，不拒绝 |
| `input_reference` | 映射 | 第一帧：`keyframe`（`position: start`）。上传的图片，或 `{"image_url": "data:…" | "https://…"}`；`file_id` 拒绝 |

### OpenAI Videos edits 参数

| 参数 | 处理 | 说明 |
| --- | --- | --- |
| `model` | 映射 | AICC 扩展：`exact_model`。`video` 是上传的文件时必填；是 `{"id"}` 时默认用那个视频的模型 |
| `prompt` | 映射 | `prompt` |
| `video` | 映射 | `video`：上传的视频（内联资源），或 `{"id": "<视频 id>"}`：调用方自己已完成的视频 |

### OpenAI Videos extensions 参数

| 参数 | 处理 | 说明 |
| --- | --- | --- |
| `model` | 映射 | AICC 扩展：`exact_model`。`video` 是上传的文件时必填；是 `{"id"}` 时默认用那个视频的模型 |
| `prompt` | 映射 | `prompt` |
| `seconds` | 映射 | `duration_seconds`：延长的正整数秒 |
| `video` | 映射 | `video`：上传的视频（内联资源），或 `{"id": "<视频 id>"}`：调用方自己已完成的视频 |

### OpenAI Video content 查询参数

| 参数 | 处理 | 说明 |
| --- | --- | --- |
| `variant` | 只接受默认值 | `video`：AICC 只保存视频本身 |

### Anthropic Messages 参数

| 参数 | 处理 | 说明 |
| --- | --- | --- |
| `model` | 映射 | `exact_model`：只接受精确模型名，其它值 404 |
| `max_tokens` | 映射 | `max_output_tokens` |
| `messages` | 映射 | `messages`：`user`、`assistant`，内容块见下文 |
| `system` | 映射 | 开头的 `system` 消息：字符串或 `text` 块 |
| `stop_sequences` | 映射 | `stop` |
| `temperature` | 映射 | `temperature`（0–1） |
| `top_p` | 映射 | `top_p`（0–1） |
| `tools` | 映射 | `tools`：只接受自定义工具（`input_schema`）；服务端工具拒绝 |
| `output_config` | 映射 | `format`（`json_schema`）是 `response_format`；`effort` 拒绝 |
| `tool_choice` | 只接受默认值 | `{"type": "auto"}`；没有 `tools` 时也接受 `none` |
| `service_tier` | 只接受默认值 | `auto` |
| `stream` | 只接受默认值 | `false`：AICC 不支持流式 |
| `metadata` | 接受，不使用 | 只接受 `user_id`：最终用户标识，不传给 Provider |
| `thinking` | 拒绝（只接受不写或 `null`） | 推理档位由精确模型（及其 variant）决定 |
| `top_k` | 拒绝（只接受不写或 `null`） | AICC 没有这个字段 |
| `cache_control` | 拒绝（只接受不写或 `null`） | 缓存由 Provider 自己决定；内容块里的 `cache_control` 同样拒绝 |
| `container` | 拒绝（只接受不写或 `null`） | AICC 没有这个字段 |
| `mcp_servers` | 拒绝（只接受不写或 `null`） | AICC 没有这个字段 |
| `context_management` | 拒绝（只接受不写或 `null`） | AICC 没有这个字段 |
| `diagnostics` | 拒绝（只接受不写或 `null`） | AICC 没有这个字段 |
| `inference_geo` | 拒绝（只接受不写或 `null`） | AICC 没有这个字段 |
| `speed` | 拒绝（只接受不写或 `null`） | AICC 没有这个字段 |
| `user_profile_id` | 拒绝（只接受不写或 `null`） | AICC 没有这个字段 |
| `workspace_id` | 拒绝（只接受不写或 `null`） | AICC 没有这个字段 |

### Anthropic Models 查询参数

| 参数 | 处理 | 说明 |
| --- | --- | --- |
| `limit` | 映射 | 每页个数，1–1000，默认 20 |
| `after_id` | 映射 | 从这个模型之后开始 |
| `before_id` | 映射 | 到这个模型之前为止 |
| `beta` | 接受，不使用 | SDK 的 beta 命名空间带的 `true`，不使用 |

### `finish_reason`

AICC 的 `finish_reason` 是 Provider 的原值，按下表不分大小写换成 OpenAI 的值；表外的值是 `stop`。有工具调用时 `stop` 写成 `tool_calls`，没有时 `tool_calls` 写成 `stop`。

| AICC | OpenAI |
| --- | --- |
| `stop` | `stop` |
| `end_turn` | `stop` |
| `stop_sequence` | `stop` |
| `completed` | `stop` |
| `length` | `length` |
| `max_tokens` | `length` |
| `max_output_tokens` | `length` |
| `model_context_window_exceeded` | `length` |
| `tool_calls` | `tool_calls` |
| `tool_use` | `tool_calls` |
| `function_call` | `tool_calls` |
| `content_filter` | `content_filter` |
| `refusal` | `content_filter` |
| `safety` | `content_filter` |
| `recitation` | `content_filter` |
| `blocklist` | `content_filter` |
| `prohibited_content` | `content_filter` |
| `spii` | `content_filter` |
| `image_safety` | `content_filter` |

### `stop_reason`（Anthropic）

AICC 的 `finish_reason` 按下表不分大小写换成 Anthropic 的值；表外的值是 `end_turn`。有工具调用时 `end_turn` 写成 `tool_use`，没有时 `tool_use` 写成 `end_turn`。`stop_sequence` 总是 `null`。

| AICC | Anthropic |
| --- | --- |
| `end_turn` | `end_turn` |
| `stop` | `end_turn` |
| `max_tokens` | `max_tokens` |
| `length` | `max_tokens` |
| `stop_sequence` | `stop_sequence` |
| `tool_use` | `tool_use` |
| `tool_calls` | `tool_use` |
| `function_call` | `tool_use` |
| `pause_turn` | `pause_turn` |
| `refusal` | `refusal` |
| `content_filter` | `refusal` |

### 错误

OpenAI 族的错误体是 `{"error": {"message", "type", "param", "code"}}`，下面两张表的 `type`、`code` 指它。Anthropic 族的 HTTP 状态相同，错误体是 `{"type": "error", "error": {"type", "message"}}`，`type` 按状态取（见最后一张表）。服务端自己的错误：

| 情况 | HTTP | `type` | `code` |
| --- | --- | --- | --- |
| 没有 `Authorization: Bearer`（Anthropic 族也可以用 `x-api-key`） | 401 | `authentication_error` | `missing_api_key` |
| 不是 `bkai_` API Token；token 无效、已撤销或已过期 | 401 | `authentication_error` | `invalid_api_key` |
| 路径不存在 | 404 | `invalid_request_error` | `unknown_url` |
| 方法不对（带 `Allow`） | 405 | `invalid_request_error` | `method_not_allowed` |
| 请求体超过 32 MiB | 413 | `invalid_request_error` | `request_too_large` |
| 请求体不是 JSON 对象，或不是端点要的 `multipart/form-data` | 400 | `invalid_request_error` | `invalid_json` |
| 缺少必填参数 | 400 | `invalid_request_error` | `missing_required_parameter` |
| 参数类型不对 | 400 | `invalid_request_error` | `invalid_type` |
| 参数取值不合法 | 400 | `invalid_request_error` | `invalid_value` |
| 不认识的参数（任何一层） | 400 | `invalid_request_error` | `unknown_parameter` |
| 拒绝的参数 | 400 | `invalid_request_error` | `unsupported_parameter` |
| 只接受默认值的参数取了别的值 | 400 | `invalid_request_error` | `unsupported_value` |
| `stream: true` | 400 | `invalid_request_error` | `stream_not_supported` |
| `model` 不是精确模型名（含用途名） | 404 | `invalid_request_error` | `model_not_found` |
| 结果无法用这个协议表达（媒体输出、产物形式的 embedding、没有分段时间的转写） | 502 | `server_error` | `unsupported_output` |
| 要立即返回的调用得到 `running` | 502 | `server_error` | `unexpected_running` |
| 结果（图片、音频、视频）读不回来 | 502 | `server_error` | `output_unavailable` |
| `voice` 是调用者不能用的个人音色（API Token 和跨 Zone 登录现在都没有个人音色） | 400 | `invalid_request_error` | `voice_unavailable` |
| 视频 id 不存在、不是调用方的或不是视频任务 | 404 | `invalid_request_error` | `video_not_found` |
| 视频还没完成就取内容或拿来编辑、延长 | 400 | `invalid_request_error` | `video_not_ready` |

AICC 错误码：

| AICC 错误码 | HTTP | `type` | `code` | 说明 |
| --- | --- | --- | --- | --- |
| `invalid_request` | 400 | `invalid_request_error` | `invalid_request` |  |
| `invalid_method` | 400 | `invalid_request_error` | `invalid_method` |  |
| `schema_validation_failed` | 400 | `invalid_request_error` | `schema_validation_failed` |  |
| `invalid_model_name` | 404 | `invalid_request_error` | `model_not_found` | 与不存在的模型同一说法 |
| `resource_invalid` | 400 | `invalid_request_error` | `resource_invalid` | 输入资源（图片、文件）读不到或不合法 |
| `no_provider_available` | 503 | `server_error` | `no_provider_available` | 精确模型的 Provider 停用、被标记故障或暂时不可用 |
| `no_candidate_model` | 503 | `server_error` | `no_candidate_model` | 精确模型此刻不能执行这个请求 |
| `provider_start_failed` | 502 | `server_error` | `provider_start_failed` |  |
| `provider_error` | 502 | `server_error` | `provider_error` |  |
| `unsupported_operation` | 400 | `invalid_request_error` | `unsupported_operation` |  |
| `unsupported_execution_mode` | 400 | `invalid_request_error` | `unsupported_execution_mode` |  |
| `timeout` | 504 | `server_error` | `timeout` |  |
| `budget_exceeded` | 400 | `invalid_request_error` | `budget_exceeded` |  |
| `policy_denied` | 403 | `permission_error` | `policy_denied` | 例如 token 所属的用户组已删除、父账号已停用 |
| `idempotency_conflict` | 422 | `invalid_request_error` | `idempotency_conflict` | 同一 `Idempotency-Key` 用于不同的请求 |
| `settings_revision_conflict` | 409 | `invalid_request_error` | `settings_revision_conflict` | 只出现在管理方法 |
| `cancelled` | 499 | `invalid_request_error` | `cancelled` | 任务被 `cancel` 取消；499 是 gRPC CANCELLED 的 HTTP 映射 |
| `internal_error` | 500 | `server_error` | `internal_error` |  |
| `quota_exhausted` | 429 | `rate_limit_error` | `quota_exhausted` | `Retry-After` 取 `details.reset_at_ms` |
| `credit_insufficient` | 402 | `insufficient_quota` | `credit_insufficient` | 402 不在 OpenAI SDK 的重试范围内 |
| `quota_unavailable` | 503 | `server_error` | `quota_unavailable` |  |
| `resource_not_permitted` | 404 | `invalid_request_error` | `model_not_found` | 与不存在的模型同一说法（含 `unpriced`）；`details.reason = provider_access_disabled` 和 `/models` 返回 403 `permission_error` |
| `attribution_unavailable` | 403 | `permission_error` | `attribution_unavailable` |  |
| `context_length_exceeded` | 400 | `invalid_request_error` | `context_length_exceeded` | `param` 为 `messages`（Embeddings 为 `input`） |
| `provider_balance_exhausted` | 503 | `server_error` | `provider_balance_exhausted` | 这个 AICC 的 Provider 账户余额用完，不是调用方的 Credit；充值前一直失败 |

Anthropic 族的错误 `type`：

| HTTP | `type` |
| --- | --- |
| 400 | `invalid_request_error` |
| 401 | `authentication_error` |
| 402 | `billing_error` |
| 403 | `permission_error` |
| 404 | `not_found_error` |
| 413 | `request_too_large` |
| 429 | `rate_limit_error` |
| 500 | `api_error` |
| 502 | `api_error` |
| 503 | `api_error` |
| 504 | `timeout_error` |

其它 4xx 是 `invalid_request_error`，其它 5xx 是 `api_error`。
<!-- END GENERATED SERVERS -->
