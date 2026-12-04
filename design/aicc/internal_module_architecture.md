# AICC 内部模块划分

状态：Beta 2.2 目标规范
范围：第一版内置 Provider

本文定义 AICC 重构后的模块边界。它描述目标方案，不记录当前实现，也不要求兼容旧模块、旧 settings 或旧 metadata。

第一版必须实现以下内置 Provider：

```text
OpenAI / Claude / Gemini / fal / OpenRouter / MiniMax
Kimi / GLM / DeepSeek / 豆包（火山方舟）/ 阿里云百炼
```

SN 作为扩展 Provider 保留，但不计入本次 11 个首版内置 Provider；它直接使用 OpenAI 族的标准客户端，动态登录只属于 SN 的 Provider 行为（credential runtime），不能进入 OpenAI 基础模块。

相关设计以以下文档为准：

- [aicc_api设计.md](aicc_api设计.md)：控制面、typed inference 与 Helper API；
- [provider_profile_schema.md](provider_profile_schema.md)：Provider Profile、Protocol Adapter、Provider Rules 和价格边界；
- [match_rule.md](match_rule.md)：全局统一匹配规则；
- [aicc_router.md](aicc_router.md)：模型目录、路由、调度和快照；
- [driver_metadata_update_protocol.md](driver_metadata_update_protocol.md)：metadata 更新与 inventory 收敛时序；
- [config_feed.md](../arch/config_feed.md)：metadata 的签名订阅、信用表与合成规则。

## 1. 官方接口调研结论

首版接口选择遵循“官方当前推荐接口优先”。“兼容 OpenAI/Anthropic”只说明可以复用对应 wire codec，不代表认证、模型发现、扩展字段、错误、限制和异步任务完全相同。

| Provider | 首版主接口 | 可复用协议模块 | 必须隔离的厂商差异 |
| --- | --- | --- | --- |
| OpenAI | Responses | `openai/responses` | 官方 endpoint、Bearer key、模型发现；专用 image/audio/video API 与 Responses computer tool 独立 operation |
| Claude | Messages | `claude/messages` | `x-api-key`、`anthropic-version`、content block 与 SSE event |
| Gemini | Interactions | `gemini/interactions` | `x-goog-api-key`、interaction/event 结构、Files/Gen Media/Live 等独立接口 |
| fal | Queue API | `fal/queue` | `Authorization: Key`、endpoint 即模型、submit/status/result/cancel/webhook、模型特定输入输出 |
| OpenRouter | Responses | `openai/responses` | 路由参数、ProviderState namespace、富模型目录与实时价格 |
| MiniMax | Anthropic-compatible Messages | `claude/messages` | `/anthropic` 基址、兼容差异、`base_resp`；speech/image/video/music 为原生接口 |
| Kimi | Chat Completions | `openai/chat_completions` | `partial`、思考内容、缓存 key、图片/视频 content 扩展 |
| GLM | Chat Completions | `openai/chat_completions` | `thinking`、`reasoning_content`、JWT 可选鉴权和原生异步 API |
| DeepSeek | Responses | `openai/responses` | thinking/reasoning 约束及兼容差异；官方另有 Chat Completions 和 Anthropic 接口，但首版不因此重复实现 |
| 豆包 | Responses | `openai/responses` | 方舟 `/api/v3` 基址、内置工具，以及方舟实际发现且可唯一解析的聚合模型/接入点语义；Seedream 图片和 Seedance 原生媒体任务 |
| Qwen | Responses | `openai/responses` | region/workspace 基址、参数支持子集、session cache header；DashScope 原生图片和视频异步任务 |

依据：

- OpenAI 官方示例以 [Responses API](https://platform.openai.com/docs/quickstart/make-your-first-api-request) 为主，并提供独立的 [Models API](https://platform.openai.com/docs/api-reference/models/object)；
- Claude 原生协议是 [Messages API](https://platform.claude.com/docs/en/api/messages)，认证还要求 API key 和 API version header；
- Gemini 已将 [Interactions API](https://ai.google.dev/gemini-api/docs/interactions-overview) 作为新项目默认接口，`generateContent` 保持支持但已属于历史接口；
- fal 官方推荐持久化 [Queue API](https://fal.ai/docs/documentation/model-apis/inference/queue)，完整生命周期包含提交、状态、结果、取消和 webhook；
- OpenRouter 官方提供 [Responses](https://openrouter.ai/docs/api/api-reference/responses/create-responses) 入口，其 [Models API](https://openrouter.ai/docs/guides/overview/models) 还返回架构、渠道和价格信息；
- MiniMax 文档推荐 [Anthropic-compatible Messages](https://platform.minimax.io/docs/api-reference/text-chat-anthropic)，媒体能力具有自己的异步接口；
- Kimi 当前主要提供 [Chat Completions](https://platform.kimi.com/docs/api/chat)；
- GLM 的主文本接口是 [Chat Completions](https://docs.bigmodel.cn/api-reference/%E6%A8%A1%E5%9E%8B-api/%E5%AF%B9%E8%AF%9D%E8%A1%A5%E5%85%A8)，并另外提供原生异步调用；
- DeepSeek 官方同时提供 OpenAI/Anthropic 兼容入口，并已声明 [Responses API 能力](https://api-docs.deepseek.com/quick_start/pricing/)；
- 豆包的方舟新能力以 [Responses API](https://www.volcengine.com/docs/82379/1958524) 暴露；
- Qwen 已提供 [OpenAI-compatible Responses API](https://help.aliyun.com/zh/model-studio/qwen-api-via-openai-responses)，但明确列出与 OpenAI 的参数和行为差异。

官方接口会继续演进。上表决定首版实现入口，不把模型版本、支持参数和价格硬编码进代码；这些易变事实由 catalog、Provider Rules 和 discovery 管理。

## 2. 划分原则

### 2.1 复用真实协议，不复用厂商品牌

```text
HTTP/SSE/JSON/异步轮询基础设施
  -> 明确 API 代际的 operation codec
    -> 可选的厂商 dialect
      -> Provider Profile 装配
        -> Provider Instance 运行态
```

禁止建立一个按 Provider ID、URL 或模型名分支的“万能 OpenAI-compatible Adapter”。基础 codec 不知道哪些厂商在复用它。

这一约束适用于整个实现，不只适用于基础 codec：不得把模型名、模型名前缀或 Provider 厂商名作为特征硬编码到条件分支、路由表或默认参数选择逻辑中。模型和厂商差异应优先由 Model Driver metadata、Provider Profile 和 Provider Rules 配置表达；运行时只根据解析后的能力、规则、`protocol_adapter_id` 和 operation 执行。只有配置 schema 无法表达的真实协议差异才允许进入独立 Adapter 或 dialect 代码，其注册和选择也必须基于显式配置身份，不能重新通过模型名或厂商名猜测。

未被官方 catalog 收录的 `custom` Provider 使用空 Provider Rules `{}`。用户显式选择的默认客户端只确定协议，实例同时带上同族对自定义开放的其余客户端；模型归属使用 discovery 返回的原始模型名，在全部 Model Driver 的 exact/pattern 规则中要求唯一命中。只有命中后才使用该 Driver defaults；不做渠道前后缀、alias 或其它隐式改名。Known Provider 的 origin mapping 不得泄漏给 `custom` Provider。

Metadata 是[配置订阅 `config_feed`](../arch/config_feed.md) 的命名空间 `aicc`：`src/frame/aicc/driver_metadata/` 的文件加锁文件是预装版本，订阅到的发布者快照按信用和 `iat` 合成在其上，local 目录（信用 900）和 system-config（1000）是两个本地层，永远在最上面。选择单位仍是 `(catalog_kind, catalog_id)` 整文件，同一身份不做字段或规则 merge；某个来源未提供的其它身份仍从其它来源进入有效 snapshot。合成结果（组件的 `MergedSet`）构建成 `CatalogSnapshot`，它的 `generation` 就是 Provider 收敛的目标序号。

来源的组装是 metadata source manager（`settings/metadata_feed.rs`）的私有实现边界：它构造预装版本和两个本地层、实现组件的 `FeedConsumer`（单项校验与 `ModelRegistry` 试建），并发布不可变 snapshot；拉取、验签、合成、本地保存都在 `config_feed` 里。预装源文件统一保存在 `src/frame/aicc/driver_metadata/`，只由该管理模块集中编译嵌入；各 Provider builtin 模块不得分别 `include_*` metadata，也不得导出 catalog 文件集合。订阅内容只经组件写入它自己的数据目录，管理面通过 `metadata_feed.status` / `metadata_feed.check_now` / `metadata_items.list` 观察和触发；所有普通消费者只接收已发布的当前有效 `Arc<CatalogSnapshot>`。

Service 启动模块是进程组合根，但不是 metadata 来源组合器。它只向 metadata source manager 提供平台能力和管理端口，并装配后者返回的生产 `RuntimeInputs`/`RuntimeSnapshot`；不得传入预装、订阅、local 或 system-config 文件集合。Provider runtime 枚举有效 snapshot 中的全部 Known Provider，并为普通 Profile 按其 Adapter 协议族装配标准模型发现行为；机器发现失败时才使用配置/catalog 静态 inventory。行为注册表只覆盖必须由代码实现的 credential/discovery 差异和 codec/dialect，不得作为 Provider ID 白名单。

### 2.2 operation 是最小协议复用单位

一个 Adapter 由若干 operation 组合，而不是一个文件包揽厂商全部 API。例如 OpenAI Provider 可以同时绑定：

```text
openai.responses.create
openai.embeddings.create
openai.images.generate / edit
openai.audio.transcribe / speech
openai.videos.create / status / content / cancel
openai.responses.computer
```

只有 request、response、stream 和错误语义相同的 operation 才共享 codec。仅仅都使用 HTTP、JSON 或异步任务，不足以合并成同一个协议实现。

### 2.3 历史接口按真实需求加入一次

首版已经存在真实需求：Kimi 和 GLM 的官方主入口为 Chat Completions，因此实现一份协议族级 `openai-chat-completions`。兼容厂商和本地推理的通行写法与 OpenAI 官方不同，单独实现为生态口径客户端 `legacy-openai-chat-completions`（Kimi、GLM、Qwen 聚合模型使用）和 `legacy-claude-messages`（MiniMax 使用），官方口径客户端保持按官方文档严格实现。OpenRouter 改为复用 `openai-responses` codec，仅实现渠道差异。

其它历史接口不能为了“兼容完整”预先加入。第一个实际 Provider/operation 确认需要时，新增一份共享历史 Adapter；后续使用同一接口的 Provider 复用它。Gemini `models.*` 方法族即按此加入为 `gemini-generate-content`：兼容网关实现的是它，Gemini 官方 Provider 的向量和长任务也走它。新旧 Adapter 平级且互不 fallback，只共享更低层基础设施和 canonical IR。

### 2.4 厂商差异优先声明，必要时才写代码

差异分三类：

1. Profile 数据：base URL、固定 header、credential 类型、默认 Adapter；
2. Provider Rules：模型映射、operation、参数映射/删除、能力收窄和价格规则；
3. dialect 差异：首先由 `.provider.json` 的有界规则声明；只有基础 schema 无法安全表达的请求/响应 wire 变换、流事件、认证算法、错误或任务状态机差异才进入代码。

只存在前两类差异时直接引用基础 Adapter，不创建空壳子类。遇到第三类差异时也必须先判断能否扩展统一且受限的 Provider Rules schema；确认不适合声明化后，才使用独立 `protocol_adapter_id` 和 `base_adapter_id`，语义上是基础 Adapter 的子类，实现可采用组合或委托。Dialect 代码不得保存模型清单、operation 映射、请求默认值、参数删除表、能力收窄或静态价格等常规数据。

### 2.5 不用通用扩展 map 掩盖协议差异

Canonical API 不开放任意厂商 JSON。公共字段进入 typed IR；经过评审的少量厂商字段由 Provider Rules 或明确的 dialect 类型承载。不能用 `extra_body: Value` 把协议适配责任推给调用方。

## 3. 顶层模块

```text
aicc
├── service          进程启动、依赖装配、kRPC、优雅退出
├── api              API schema、鉴权、参数校验和 use case
├── error            稳定错误分类及边界转换
├── runtime          不可变 RuntimeSnapshot 与原子发布
├── settings         system-config、CAS revision、候选配置
├── catalog          NDN catalog 解析、索引和 target seq
├── matching         MatchRule schema、编译和唯一执行器
├── model            ModelUID、能力、variant、ModelRegistry
├── provider         Profile、Rules、内置装配、discovery、inventory、生命周期
├── protocol         transport、canonical IR、基础 codec、dialect、原生协议
├── routing          候选、过滤、调度、用途表（usecase.rs）与“不可用时”备选、trace
├── call             RouteDecision 到 ResolvedProviderCall 的唯一 lowering
├── execution        immediate/stream/task、取消、幂等、失败分类与一次切换、TaskMgr bridge
├── resource         ResourceRef 鉴权、限制和最后一跳物化
├── storage          inventory LKGS、usage/audit/task、session exact-model 历史、用途表用户层/策略组/App 绑定与 AICC artifact 租户归属
└── observability    metrics、trace、审计、诊断和脱敏
```

首轮不新增 workspace crate。先在 AICC service crate 内使用 Rust module 和 `pub(crate)` 控制依赖；只有独立发布或被多个 crate 稳定复用时再评估拆 crate。

## 4. `protocol` 模块

### 4.1 目录

```text
protocol/
├── adapter          ProtocolAdapter、OperationDescriptor、registry
├── transport
│   ├── http         client、timeout、proxy、retry-after、request id
│   ├── sse          framing、断线、终止标记；不解释业务 event
│   ├── json         有界反序列化和未知字段策略
│   ├── multipart    上传与流式读取
│   └── websocket    仅在选中的 realtime operation 需要时实现
├── auth
│   ├── bearer_key
│   ├── named_header_key
│   ├── fal_key
│   └── glm_jwt      可选；从 GLM API key 生成短期 JWT
├── ir               typed request/response/event/error
├── task             polling、deadline、backoff、cancel、webhook 接口
├── openai
│   ├── responses
│   ├── chat_completions
│   ├── legacy_chat_completions  生态口径
│   ├── embeddings
│   ├── images
│   ├── audio
│   └── videos
├── claude
│   ├── messages
│   └── legacy_messages          生态口径
├── gemini
│   ├── interactions
│   ├── generate_content         models.* 方法族
│   ├── files
│   └── gen_media
├── rerank
├── fal
│   └── queue
├── native
│   ├── minimax_media
│   ├── glm_video
│   ├── doubao_media
│   ├── doubao_speech
│   ├── qwen_media
│   └── openrouter_native
└── dialect
    ├── openrouter_responses
    ├── qwen_responses
    ├── deepseek_responses       待 endpoint 推算后删除
    ├── glm_chat                 残余待定
    └── minimax_messages         残余待定
```

目录表示职责，不要求每个叶子都立即拆成文件。首版只实现已经映射到 AICC ApiType 且通过合同测试的 operation。每个叶子是一个独立注册的协议客户端，只注册自己实现的 operation；当前清单以 [`protocol_clients.md`](../../src/frame/aicc/protocol_clients.md) 为准。

### 4.2 基础 codec 与 dialect

基础 codec 独占 endpoint path、基础 schema、SSE 业务 event、usage/tool/finish reason、协议错误映射和 operation 能力声明。它不管理 credential，不做 discovery，不读 Provider Rules，不按模型名猜操作。

Dialect 是窄委托层：

```text
ResolvedProviderCall
  -> dialect request validation/transform
  -> base operation codec
  -> dialect response/event/error normalization
```

| Dialect | Base | 只负责 |
| --- | --- | --- |
| `legacy-openai-chat-completions` | `openai-chat-completions` | 生态口径：发 `max_tokens`，`reasoning_content` 的解析与回放，响应缺 `object` 不报错，`thinking`、`enable_thinking`、`preserve_thinking`、`prompt_cache_key` 的类型校验；哪家带哪些参数由规则决定 |
| `legacy-claude-messages` | `claude-messages` | 生态口径：`max_tokens` 可省，temperature 上限 2 |
| `openrouter-responses` | `openai-responses` | OpenRouter routing 参数、`web_search` 工具改名，以及 `usage.cost` 的 USD 合同 |
| `bailian-responses` | `openai-responses` | session cache 头、视频输入差异；输出媒体归一化与回放沿用基础 codec |

ProviderState 命名空间不再由 dialect 改写，统一由 Known Provider 的 `state_namespace` 给出。Kimi、GLM、MiniMax、豆包、DeepSeek 不再有 dialect：Kimi、GLM 直接用 `legacy-openai-chat-completions`，MiniMax 直接用 `legacy-claude-messages`，豆包、DeepSeek 直接用 `openai-responses`，各家差异写在 Provider Rules 里。

每个 dialect 必须声明 `base_adapter_id`、覆盖点和不支持能力，且不能复制基础 request schema、SSE parser 和 contract tests。实现前必须先用 `.provider.json` 表达参数、header、operation、能力限制等可声明差异；统一 schema 能表达时应删除 dialect 并直接绑定 base。现有 schema 不足不自动构成写代码的理由，应先评审是否值得增加一个有界、可复用、可校验的声明字段。

派生 Responses adapter 同样受结果资源契约约束。基础 codec 将响应内联媒体转换为 `ResourceRef`，派生层只能改写 ProviderState 的来源坐标，不得把 provider 原始 base64 恢复到公开 output。公共结果物化后，artifact 和 ProviderState 中的资源都必须是 `named_object`；仅在同坐标请求回放的编码阶段，才允许基础 codec 从已物化资源恢复 provider wire 要求的 bytes/base64。Qwen Responses 必须通过专属 T1.5 fixture 覆盖这条委托链路；DashScope 图片和视频协议的官方结果为 URL，保留 URL artifact，不强制下载为 NamedObject。

### 4.3 原生异步协议

`protocol::task` 只提供生命周期算法，不假设字段名。每个原生 operation 显式映射厂商状态到 `Submitted | Queued | Running | Succeeded | Failed | Cancelled`。

fal Queue、MiniMax video、GLM video、豆包媒体和 Qwen/DashScope 媒体共享该生命周期机制，各自保留 submit/status/result wire codec；仅在厂商 operation 明确声明时才开放 cancel。任务开始后绑定原 Provider runtime 和 Adapter，不跨 Provider 重试。

## 5. `provider` 模块

### 5.1 目录与职责

```text
provider/
├── mod.rs           Profile、运行 registry 与 lifecycle
├── inventory.rs     typed connection/discovery、库存 build 与 Model Driver 匹配
└── builtin
    ├── openai       ├── claude      ├── gemini
    ├── fal          ├── openrouter  ├── minimax
    ├── kimi         ├── glm         ├── deepseek
    ├── doubao       └── qwen
```

`builtin/<provider>` 是专用行为实现，不是协议实现、配置真相源或完整 Provider 清单。Known Provider metadata 用 `discovery_behavior_id` 及可选 dynamic-login/connection behavior ID 选择 registry 实现；registry 不按 Provider ID 分派。通用行为也使用稳定 ID，新增复用者无需改 Rust。显示信息、默认 `base_url`、区域/workspace schema、credential 的声明信息、模型映射、operation/Adapter 选择、请求规则、能力收窄和静态价格等常规内容来自该 Provider 独立的 `.provider.json` 或 Known Provider catalog，不得在 Rust 中重复构造生产用 catalog。

`service/` 的组合根只保留启动装配、service 状态和共享小工具；`management.rs`、`ports.rs`、`inference.rs`、`provider_execution.rs`、`quota.rs`、`settings_runtime.rs` 与 `model_defaults.rs` 分别拥有管理 RPC、系统端口适配、推理入口、Provider wire 执行、额度聚合、settings/runtime 装配和逻辑模型工厂。`provider/mod.rs` 保存 Provider 契约，`provider/runtime.rs` 保存刷新状态机和生命周期管理器，`provider/inventory.rs` 保存库存构建。`catalog/schema.rs` 保存 typed catalog 文档，`catalog/mod.rs` 负责 snapshot/索引/解析，`catalog/validation.rs` 负责 schema 与引用校验，`catalog/logical_tree.rs` 负责默认逻辑树配置项的校验和到注册表输入的转换。上述子模块均使用显式 re-export，禁止星号 re-export 扩大 crate 内可见面。

Protocol Adapter 通过 `ProtocolAdapterPlugin` 注册。构建脚本自动扫描 `protocol/plugins/*.rs` 并生成确定顺序的插件表，因此新增 wire protocol 的代码注册点就是新增插件文件；Provider registry 不再维护 Adapter 厂商列表。

### 5.2 首版装配矩阵

| Provider | 客户端（默认 + extra） | Discovery/价格策略 |
| --- | --- | --- |
| OpenAI | `openai-responses` + `openai-embeddings`、`openai-images`、`openai-audio`、`openai-videos` | `standard-models`（`/v1/models`）；价格由 Provider Rules，动态事实优先 |
| Claude | `claude-messages` | `standard-models`（Claude Models API）；价格由 Provider Rules |
| Gemini | `gemini-interactions` + `gemini-generate-content`（向量、长任务） | `standard-models`（Gemini Models API）；价格由 Provider Rules |
| fal | `fal-queue` | `catalog-only`；四个暂未接入原厂 Provider 的 endpoint 临时归属 fal；其它配置随 fal 官方事实调整 |
| OpenRouter | `openrouter-responses` + `openai-chat-completions`、`openai-embeddings`、`openai-audio`、`rerank`、`openrouter-native` | `openrouter-models`；使用动态模型、能力和实时价格 |
| MiniMax | `legacy-claude-messages` + `minimax-media` | `standard-models`（Anthropic-compatible Models API，不发版本头）；媒体由 catalog/rules 补充 |
| Kimi | `legacy-openai-chat-completions` | `standard-models`；价格由 Provider Rules |
| GLM | `legacy-openai-chat-completions` + `openai-embeddings`、`openai-images`、`openai-audio`、`glm-video` | 有官方机器接口时 discovery，否则 catalog；不得爬取文档页 |
| DeepSeek | `openai-responses` | 有官方机器接口时 discovery，否则 catalog；动态价格优先、静态规则 fallback |
| 豆包 | `openai-responses` + `doubao-media`、`doubao-speech` | `volcengine-ark-models`；可调用模型/接入点由方舟官方 API 或实例配置获得；不限定 `doubao` Model Driver，但只接纳方舟实际返回且在已安装 Model Driver 中可唯一解析的模型；`ep-*` 仍须实例显式给出原厂模型映射 |
| 阿里云百炼（`bailian`） | `bailian-responses` + `legacy-openai-chat-completions`（聚合模型）、`bailian-media` | region/workspace 参与 endpoint；DashScope 图片和视频任务使用原生 `/api/v1`；其余事实由官方 API 或 catalog/rules 给出 |

客户端集合由 Known Provider 的 `protocol_adapter_id` 和 `extra_protocol_adapters` 声明，属于可在线更新的 metadata；只有新增或修改客户端本身需要发版本。

Discovery 只采信官方机器接口，不能抓网页或读取 SDK 内置列表构造库存。动态 discovery 返回 availability、remote methods、deprecated、health 和实时价格；Model Driver 仍是稳定语义真相源。

### 5.3 鉴权组合

| 认证原语 | 使用者 |
| --- | --- |
| Bearer API key | OpenAI、OpenRouter、Kimi、GLM、DeepSeek、豆包、Qwen |
| named header API key | Claude、Gemini、MiniMax Anthropic-compatible |
| `Authorization: Key` | fal |
| derived short-lived token | GLM JWT，可选；由 credential provider 生成 |

固定 API version、session cache、归因等 header 不是 credential，应优先由基础 Adapter 的协议常量或 `.provider.json` 的受限声明负责；只有需要运行时计算、签名或状态关联时才由 dialect 代码生成。日志和 trace 只能记录 credential 类型与匿名引用。

## 6. 核心边界

### 6.1 `matching`、`model` 与 `catalog`

全局只存在一份 `MatchRule -> CompiledMatchRule -> match(context)`。普通配置保持 wildcard 字符串，多维条件才用对象。

`model` 只拥有 ModelUID、exact model、capability、variant 和最终模型索引，不知道 endpoint、credential 和 wire schema。`catalog` 拥有 Model Driver、Provider Rules、Known Provider 的 DTO、revision 和解析索引。最终能力为：

```text
Model Driver 静态能力
∩ Adapter operation 能力
∩ Provider discovery/instance 动态能力
```

### 6.2 `call`

`call` 是进入协议层的唯一 lowering：

```text
RouteDecision + canonical request
+ Model Driver variant + Provider Rules
+ selected Adapter operation
= ResolvedProviderCall
```

所有参数优先级、删除规则和资源需求在此确定。Adapter 不再按 Provider/model 猜测 operation。

### 6.3 `runtime`、inventory 与竞争保护

Provider add/reload/metadata refresh 在不可见候选区完成校验、credential、discovery、inventory 和 Router 索引构建，成功后一次性替换完整 `Arc<RuntimeSnapshot>`。请求只捕获一次快照，因此只会看到旧代或新代，不会看到半加入 Provider。

metadata target seq 推进后，推理前或任一 Provider 定时刷新时统一刷新所有 applied seq 落后的库存。实例只有在新 inventory 真正提交后才推进 applied seq；失败时继续使用旧 inventory。

禁用、删除、替换 Provider 或服务退出时，向该实例刷新循环发送幂等 Stop 并等待退出；停止后的迟到写由 generation token 拒绝。

### 6.4 `execution` 与 `resource`

`execution` 统一 immediate、stream 和 task-backed 外部语义，Adapter 只实现原生 wire 生命周期。`resource` 在选定 Provider 后进行最后一跳读取、MIME/大小校验和上传，Router 只能读取资源元数据。

## 7. 关键接口与依赖

接口名为设计示意：

```rust
trait OperationCodec: Send + Sync {
    fn descriptor(&self) -> &OperationDescriptor;
    fn encode(&self, call: &ResolvedProviderCall) -> Result<HttpRequest, AiccError>;
    async fn decode(&self, response: HttpResponse) -> Result<AdapterExecution, AiccError>;
}

trait ProtocolDialect: Send + Sync {
    fn descriptor(&self) -> &DialectDescriptor;
    fn transform_request(&self, call: &mut ResolvedProviderCall) -> Result<(), AiccError>;
    fn normalize_event(&self, event: ProtocolEvent) -> Result<ProtocolEvent, AiccError>;
}

trait ProviderDiscovery: Send + Sync {
    async fn discover(&self, ctx: &DiscoveryContext)
        -> Result<ProviderDiscoverySnapshot, AiccError>;
}
```

约束：codec 不读 inventory/settings；dialect 不重新路由或改变 Adapter 代际；discovery 不编码推理请求；credential provider 不解释业务请求；Provider Rules 不访问网络；handler 不直接调用厂商模块。

```text
api/service -> use cases/runtime
routing     -> model + provider read-only views
call        -> model + provider rules + protocol descriptors/IR
execution   -> protocol + resource + storage
provider    -> catalog + model + matching + storage
dialect     -> declared base codec + protocol primitives
base codec  -> transport + resolved credential + IR
```

禁止 `protocol -> routing`、`model -> provider`、基础 codec 引用 dialect、按 Provider ID 选择分支，或通过全局 `AIComputeCenter` 绕过边界。

不建立独立顶层 `admission` 模块。模型能力门限、逻辑目录 admission 和 auto-mount 由 Model Registry 负责；quota、budget、privacy、trust 等请求级硬约束在 routing 内部策略层集中判定，Router 只消费判定结果和可解释原因，不直接读取 quota 或安全配置。

## 8. 测试划分

```text
tests/
├── protocol_contract      每个 API 代际/operation 一套 golden + stream contract
├── dialect_contract       基础合同复用 + 仅厂商差异断言
├── provider_builtin       11 家装配、credential、base_url、discovery fixture
├── provider_inventory     LKGS、seq、refresh、Stop、迟到写
├── routing                exact/logical、能力过滤、用途表、“不可用时”策略、trace
├── runtime_snapshot       add/reload/refresh 与并发请求
├── execution              immediate/stream/task/cancel/idempotency
└── resource_security      鉴权、限制、上传和脱敏
```

Kimi/GLM 共同运行 Chat Completions 基础合同；OpenRouter/DeepSeek/豆包/Qwen 共同运行 Responses 基础合同；MiniMax 运行 Claude Messages 基础合同。每个 dialect 只增加官方差异断言。在线 smoke test 使用独立 credential，不进入默认 `cargo test`。

以上是编码期间必须完成的模块单元测试。模块编码和单元测试完成后才进入集成测试：先补齐并完成 T1/T1.5，再补齐并完成 T2/T3。历史维护材料中的 L1-L4 只表示旧测试拆分，不作为 Beta 2.2 发布门禁名称。

## 9. 实施顺序

1. canonical IR、error、HTTP/SSE、credential 和 task polling；
2. `openai-responses`、`claude-messages`、`gemini-interactions`；
3. 因 Kimi/GLM 的真实需求实现一份 `openai-chat-completions`，OpenRouter 复用 `openai-responses`；
4. 11 个轻量 builtin Provider 装配和 discovery；
5. 用合同测试判断七个候选 dialect，能用数据表达的差异不写代码；
6. fal Queue 和首版实际 ApiType 所需的专用/原生 operation；
7. catalog、inventory、RuntimeSnapshot、routing 和 call lowering；
8. execution/resource/storage/observability 与管理 API；
9. metadata seq、定时刷新、Stop 和并发测试；
10. 删除旧 Provider 单体实现和临时兼容入口。

## 10. Review Checklist

- [ ] 复用的是同一 wire operation，还是仅名称相似？
- [ ] 历史 API 是否已有首个真实 Provider 需求？
- [ ] 第二个 Provider 是否复用同一基础 codec 和合同测试？
- [ ] 厂商差异能否由 Profile/Rules 表达，避免空 dialect？
- [ ] dialect 是否声明 base 且只覆盖差异？
- [ ] 基础 codec 是否完全不知道派生 Provider？
- [ ] 是否把任意厂商 JSON 暴露到公共 API？
- [ ] discovery 是否来自官方机器接口而非网页抓取？
- [ ] 异步任务是否显式映射终态、取消和重试？
- [ ] Provider add/reload 是否原子发布一个组合快照？
- [ ] refresh/stop 是否防止迟到写？
- [ ] 是否引入新 crate 或第三方依赖？如有，必须先确认。
