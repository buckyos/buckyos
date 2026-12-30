
# AI Compute Center（AICC）服务设计文档


## 1. 设计目标与定位

**AI Compute Center（AICC，服务名建议：`aicc`）**是 BuckyOS 内核体系中的 AI 调度与执行入口服务，核心职责是：

1. **统一多类 AI 能力入口**：LLM、T2I、T2V、T2Voice、I2T、V2T、Video2Text 等（能力集合可扩展）。
2. **在多 Provider / 多实例之间做“选择与启动”**：

   * 根据 capability + feature + 模型别名（alias）映射，找到可用实例
   * 在候选实例中按**配置权重、成本 + 租户策略**进行打分选择；速度、负载、错误率只用于展示与告警
   * 失败后默认不换模型或 Provider；只有用途在用途表里设置了“不可用时”策略（管理员或用户手工打开）时，Helper 才换一次（见 [aicc_router.md §9](aicc_router.md#9-fallback-与失败处理)）
3. **结果归一（Result Normalization）**：

   * 对不同 Provider 的输出做最小必要的结构归一（文本 / JSON / artifact 引用 / usage & cost 等）
   * 区分含隐私信息的 `INFO` 诊断日志和禁止记录隐私信息的 `WARN` 生产常驻日志（见 §9）

> 边界声明
>
> * AICC **不重新设计**系统已有的：RPC 框架（krpc）、任务生命周期管理（TaskMgr）、事件/日志队列（MsgQueue）。
> * AICC 只需要：在长任务场景下**生成/关联 task_id**，并将进度与输出写入系统既有的任务事件通道（具体格式/存储/订阅语义以系统组件为准）。

> **Beta 2.2 breaking-change 基线**：AICC 对外接口拆成控制面、typed inference 数据面和 Helper 三层，不保留 legacy all-in-one method、旧字段或兼容别名。Provider 渠道、线上协议和模型语义分别由 Provider Profile、Protocol Adapter 和 Model Driver 表达。最新协议以 `design/aicc/aicc_api设计.md`、`design/aicc/provider_profile_schema.md` 和 `design/aicc/driver_metadata_schema.md` 为准。

---

## 2. 总体架构与数据流

### 2.1 关键组件（AICC 关注点）

AICC 内部逻辑可以抽象为 8 个核心子系统（这里按职责描述，而非目录/模块拆分）：

1. **API 层（入口）**

   * 接收调用请求，抽取租户上下文（user/app/tenant）
   * 做轻量校验与规范化（字段存在性、资源引用大小限制等）

2. **Catalog（静态真相源）**

   * Model Driver catalog 定义模型固有技术语义
   * Provider Rules catalog 定义渠道模型映射、operation、请求规则和渠道价格
   * Known Provider catalog 为管理界面提供默认服务商信息

3. **Registry（实例池与能力声明）**

   * 保存当前可用 ProviderInstance（多 provider、多实例池化）
   * 暴露快照给 Router 使用，并维护必要的运行指标（in-flight、EWMA 延迟、错误率等）

4. **Model Resolver 与 Router（解析和选择策略）**

   * 将渠道原始 `provider_model_id` 唯一解析为 Model Driver 和 origin model
   * 硬过滤：结构化 capability、租户 allow/deny、逻辑目录是否可映射
   * 打分：配置权重与成本（权重可配置，支持租户 override）
   * 输出：选中的模型 + 完整模型和渠道身份（不含备选模型；用途的模型由用途表决定，见 [aicc_router.md §11](aicc_router.md#11-用途表与配置层次)）

5. **Provider Profile（渠道策略）**

   * 定义 discovery 行为入口，并通过每厂商独立 `.provider.json` 描述 origin mapping、operation、请求限制、渠道价格及可声明的 dialect 差异
   * 内置主流 Provider 使用专用行为实现，但常规渠道规则仍基于配置；小型兼容 Provider 可以完全使用受限配置

6. **Protocol Adapter（协议执行层）**

   * 只实现已注册 operation 的认证、endpoint、wire 编解码、stream 和异步状态机
   * 多个 Provider Profile 和 Model Driver 可以复用同一 Protocol Adapter
   * OpenAI、Claude、Gemini 是三个分别实现和测试的协议族；Responses、Chat Completions、Interactions、`generateContent` 等 API 形态使用不同的可执行 Adapter
   * 内置厂商可以声明为某个基础 Adapter 的语义子类：实现可使用继承、组合或委托，但依赖只能从派生 Adapter 指向基础 Adapter
   * 基础 Adapter 不得识别派生 Provider 的 ID、配置字段或认证流程；删除派生 Adapter 不应修改基础 Adapter
   * 官方 Profile 优先选择新接口；旧兼容接口由独立 Adapter 承担，不能在新接口 Adapter 内增加 legacy 分支或运行时 fallback
   * 派生 dialect 是声明式配置无法安全表达时的最后手段；模型/operation/参数/能力限制等常规差异必须优先进入 `.provider.json`

7. **Provider Call Resolver（调用解析）**

   * 合并模型语义、Provider rules、用户参数和价格，产生 `ResolvedProviderCall`
   * 执行层不得再根据模型名或 URL 猜测 operation

8. **Security & Observability（安全与可观测）**

   * 多租户隔离：路由、限流/预算（若启用）、资源权限、任务可见性
   * 按日志级别控制记录内容，指标和追踪不得包含隐私信息

---

### 2.2 数据流（短任务 / 长任务）

1. **短任务（Provider 判定为可直接完成）**

   * 调用方 → AICC → Router 选实例 → Provider 执行 → AICC 归一结果 → 立即返回 result

2. **长任务（Provider 判定为异步/耗时任务）**

   * 调用方 → AICC → 生成/关联 `task_id` → Router 选实例 → Provider 提交任务
   * AICC 立即返回 `task_id`（以及可选的事件引用 `event_ref`）
   * 后续进度/增量输出/最终结果：由 Provider/AICC 写入系统既有的任务事件通道（TaskMgr/MsgQueue），调用方按系统既定方式消费

> 关键约束：
> **AICC 不使用网络流式协议（SSE/WebSocket）作为核心机制**；长任务输出依赖系统既有任务事件通道。

---

## 3. 核心概念与数据模型

### 3.1 Capability 与 Feature

```rust
#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq, Hash)]
pub enum Capability {
    LlmRouter,
    Text2Image,
    Text2Video,
    Text2Voice,
    Image2Text,
    Voice2Text,
    Video2Text,
}

/// 高层特性声明（如 plan/json_schema/web_search/vision/asr 等）
pub type Feature = String;

pub mod features {
    pub const PLAN: &str = "plan";
    pub const TOOL_CALL: &str = "tool_call";
    pub const JSON_SCHEMA: &str = "json_schema";
    pub const WEB_SEARCH: &str = "web_search";
    pub const VISION: &str = "vision";
    pub const ASR: &str = "asr";
    pub const AUDIO_UNDERSTAND: &str = "audio_understand";
    pub const VIDEO_UNDERSTAND: &str = "video_understand";
}
```

LLM 输入类能力项（模型元数据的布尔能力，协议客户端在 LLM 绑定的 `supported_features` 里声明自己能编码哪几种，两者取交集）：

| 能力项 | 含义 | 声明它的协议客户端 |
| --- | --- | --- |
| `vision` | 收图片（`AiContent::Image`） | 各 LLM 客户端 |
| `document` | 收文档（`AiContent::Document`，PDF 等） | Gemini 两个、OpenAI Responses、Claude Messages |
| `audio_understand` | 直接听录音（MIME 为 `audio/*` 的 `Document`） | Gemini Interactions、Gemini generateContent、Qwen Responses（`input_audio`） |
| `video_understand` | 直接看视频，连同音轨（MIME 为 `video/*` 的 `Document`） | Gemini Interactions、Gemini generateContent、Qwen Responses（`input_video`） |

Chat Completions 的 LLM 绑定不收 `Document`；没有模型要靠它的 `input_audio` 听录音，所以它不声明 `audio_understand`。AICC-as-provider（`aicc-krpc`）把两项原样透传给上游 AICC 的 Provider 视图。

#### 音视频输入的约定

- 音视频没有单独的 `AiContent` 变体，一律用 `AiContent::Document` 承载（工具结果里的 `AiToolResultContent::Document` 同样），MIME 决定它是音频、视频还是文档。物化后的 MIME（`NamedObject` 由对象嗅探、`Base64` 用声明的 `mime`、`Url` 用 `mime_hint`）是判断依据，不看文件名。
- 协议客户端按 MIME 编码：Gemini 编成 `inlineData` / `fileData`（Interactions 为 `audio` / `video` 内容块）；Qwen Responses 把 `input_file` 改写成 `input_video`（`video_url`）或 `input_audio`（`format` 取 MIME 子类型，`data` 为 data URI 或 `audio_url`）。
- 本地拒绝：调用经路由选中的模型若没有 `audio_understand` / `video_understand`（协议客户端不会编码，或模型元数据没声明），收到对应 MIME 的 `Document` 时在物化之后、请求 Provider 之前以 `InvalidRequest` 失败，不会当作普通文档发出去（Claude Messages 以前会原样发成 `document` 块）。

#### 模型的输入上限

模型元数据在 `capabilities` 里写每类输入的上限（数值），`route.resolve` 在 `input_limits` / `input_mime_types` 里带出当前模型的这组值，调用方据此做机械判断（`buckyos_api::media_fit`）。键名是 `media_fit::limit_keys::ALL`：

| 键 | 含义 |
| --- | --- |
| `max_context_tokens`、`max_images` | 上下文窗口；一次请求的图片张数 |
| `request.max_input_bytes` | 一次请求所有输入文件的字节合计 |
| `image.max_input_bytes`、`image.max_long_edge`、`image.max_pixels` | 单张图片的字节、长边像素、总像素 |
| `audio.max_input_bytes`、`audio.max_input_duration_seconds` | 单个录音的字节、时长 |
| `video.max_input_bytes`、`video.max_input_duration_seconds` | 单个视频的字节、时长 |
| `document.max_input_bytes`、`document.max_input_pages` | 单个 PDF 的字节、页数 |
| `<kind>.mime_types`（`image` / `audio` / `video` / `document`） | 这一类接受的 MIME 列表；没写表示该类的任何 MIME |

填数规则：
- 字节数是文件本身的字节（base64 之前），填的是“经 AICC 的协议客户端实际送得进去”的大小。AICC 现在只内联，所以是各家内联请求的上限，不是 Provider 文件上传接口的上限。
- 文档写的是编码后大小的（如“base64 后 10 MB”），按 3/4 折算；写的是整个请求的，按 3/4 再留一成给其余内容（×0.675）；MB 按 10^6 字节。
- 只填文档写明的数，并在提交说明里给出处；没写的就不填。调用方对没写字节上限的那一类按整个请求的 `request.max_input_bytes` 判断（见下面的保护上限）。
- Provider 自己的上限（例如某个域名的请求体上限）写在 Provider Rules 的 `capability_limits`，取两者较小值。
- 协议客户端的上限：LLM 调用的 `request.max_input_bytes` 不超过所选 operation 的 `max_request_bytes` ×0.675，各类 `*.max_input_bytes` 不超过 `request.max_input_bytes`；`route.resolve` 带出的和执行时检查的是同一组值。LLM 路由的 `route.resolve` 总带 `request.max_input_bytes`，并且也不超过下面 AICC 自己的保护上限，即执行时一次调用实际收的合计。

执行时 AICC 按这组值检查资源（`ResourceLimits`）：单个资源按它那一类的 `*.max_input_bytes`，一次调用的合计按 `request.max_input_bytes`，图片张数按 `max_images`（不低于 16）。AICC 自己只留一个保护内存的上限：settings 的 `max_call_resource_bytes`（单个资源和一次调用的合计都不超过它）；没设时取已加载元数据里最大的 `*.max_input_bytes`（每个先按协议客户端一次 LLM 请求能送出的量封顶）的 10 倍，且不低于 640 MiB。没有写上限的那一类只受这个保护上限约束。调用方 inline 的 base64 资源仍限 4 MiB，kRPC 请求体仍限 32 MiB。

Router 使用结构化能力门限（逻辑模型定义的 `min_line`，见 `aicc_router.md` §6.7）做硬过滤。能力真相源是 Model Driver 静态能力、Protocol Adapter operation 能力和 Provider discovery 动态能力的交集。请求只使用结构化 `ModelRequirement` / `ModelDisable`；不保留 `Feature`、`must_features` 或 `ProviderInstance.features` 兼容判断。

unknown model 采用 conservative fallback，不默认声明 `tool_call` / `web_search` / `vision` / `json_schema`；这些能力只能由 driver metadata 显式声明。

---

### 3.2 ResourceRef（非文本资源引用）

AICC 只定义“引用形态”，实际的校验/读取/鉴权走系统既有资源机制。

```rust
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ResourceRef {
    /// 推荐：cyfs://...（权限/校验由系统资源机制负责）
    Url { url: String, mime_hint: Option<String> },

    /// 仅允许作为调用输入或 Adapter 解码后的瞬时中间态
    Base64 { mime: String, data_base64: String },

    /// 稳定资源引用，解析和读取必须携带租户上下文
    NamedObject { obj_id: ObjId },
}
```

AICC 侧的硬性原则：

* 输入 base64 必须强限制大小、mime 白名单
* 生产常驻日志、指标和追踪不得记录原始 Base64 或资源原文。`INFO` 诊断日志可能包含请求中已内联的资源，按 §9 处理
* Provider 响应中的内联二进制只允许存在于 Adapter 解码阶段；进入执行结果、Task Final event 或持久化 ProviderState 前必须物化为 `NamedObject`
* ProviderState 的保存目标是协议语义可逆，不是逐字节复制原始 JSON；其中的二进制字段必须改写为 `ResourceRef`，同协议回放时再从对象恢复 provider-native base64/bytes
* 物化后的公开结果优先使用 `NamedObject`；只有已登记来源、生命周期和访问策略且当前不需要下载内容的 Provider URL 才可保留，不得保留 `ResourceRef::Base64`、裸 base64 或 data URL
* singular/array 数量、URL、Base64、MIME 和 NamedObject 必须经过公共 ResourceRef 校验层
* TaskMgr 结果在计费和暂存前必须按实际 `runner_complete` 包装序列化并检查 kRPC body 上限；recovery 对历史暂存结果执行同一检查
* AICC 自己的 kRPC 请求体上限是 32 MiB（`AICC_MAX_RPC_BODY_SIZE`，不用共享的 1 MiB 缺省），长上下文或内联媒体不应先被 AICC 拒绝；结果仍受 TaskMgr 的 1 MiB 约束
* 对含 Base64 或 URL 资源的请求，以及显式指定 `task_options.omit_input: true` 的请求，AICC 在创建 TaskMgr 任务前就省略请求原文。`input.request.request_summary` 只含 `reason: "sensitive"`、字节数和请求指纹。应用可以通过 `route.resolve` 返回的 `supports_task_input_omission` 预检支持情况
* 其余请求沿用大小限制。序列化 ≤ 256 KiB 的普通请求原样写入 `input.request.request`，更大的只写统计摘要。个人音色的旁白继续单独隐藏
* 日志级别不控制 TaskMgr 的任务输入快照。切换到 `WARN` 不会改变上述存储规则

---

### 3.3 模型与渠道身份

- `logical_model`：只用于 `route.resolve` 的逻辑目录名。
- `ModelUID`：模型可执行身份；同一基础模型通过不同协议访问时允许使用不同 ModelUID。
- `model_driver_id` / `origin_model_id`：模型固有语义和原厂身份。
- `provider_instance_name` / `provider_profile_id`：用户实例和渠道规则身份。
- `protocol_adapter_id`：实际使用的线上协议适配器。
- `provider_model_id`：Provider discovery 返回的原始模型名，实际调用必须原样保留。

Provider mapping 可以确定 ModelUID，但不能修改实际调用使用的 `provider_model_id`。Model Driver 的 `defaults` 只在 Driver 已经唯一确定后应用，不能参与 Driver 所有权判定。

---

## 4. 对外接口语义（AICC 视角）

> 这里不讨论 krpc 的通用机制与 JSON 传输细节，只描述 **AICC 的方法语义与字段含义**。

AICC 对外最核心的方法是控制面 `route.resolve` 与数据面 typed inference（`chat.completions.create` / `images.generate`），外加 `helper.*` 组合层；详见 `design/aicc/aicc_api设计.md`。`cancel` 仍按下文语义工作。

公开调用必须使用以下入口之一：

* 普通 LLM / 图片调用：`helper.llm_chat` / `helper.text_to_image`
* 显式两阶段调用：`route.resolve` → `chat.completions.create` / `images.generate`
* 取消任务：`cancel`

### 4.1 请求/响应

请求与响应结构以 `design/aicc/aicc_api设计.md` 和 `design/aicc/maintenance/krpc_aicc_calling_guide.md` 为准。不要发送 `method: "complete"`；该名称只存在于内部执行链路和历史资料中。

**要点**：

* **是否长任务由 Provider 判定**（AICC 不用耗时阈值猜测）
* AICC 默认不换模型或 Provider；用途的“不可用时”策略也只在**启动阶段失败**时执行，一旦某实例成功启动（尤其返回 Started/Running）就不再换，避免重复提交产生多份费用/输出

---

### 4.2 cancel（语义）

```rust
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CancelRequest {
    pub task_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CancelResponse {
    pub task_id: String,
    /// best-effort：是否接受并触发取消流程
    pub accepted: bool,
}
```

---

## 5. Provider 抽象与执行边界

Protocol Adapter registry 中每个可执行 Adapter 使用独立 `protocol_adapter_id`，并声明 `protocol_family_id`。基础协议优先实现官方推荐的新接口；某个派生 Provider 首次产生真实需求时，才为对应历史 API 代际实现并注册一份协议族级共享 Adapter，例如 `openai-chat-completions`。按需约束的是首次引入时机，不是 Adapter 的归属范围；第二、第三个使用同一历史接口的 Provider 必须复用已经注册的共享 Adapter，不能各自复制 endpoint、wire schema、事件解析和错误映射。历史 Adapter 与新接口 Adapter 平级、互不 fallback，只复用 HTTP/SSE/JSON/normalized IR 等协议中立组件。

Known Provider 的 Profile/Rules 固定客户端集合（默认 `protocol_adapter_id` 加 `extra_protocol_adapters`）和 operation，模型规则可以用 `<protocol_adapter_id>/<operation_id>` 指向集合里的其它客户端。添加自定义 Provider 时，用户显式选择默认客户端，并提供 `base_url` 和凭据；接入验证只验证所选客户端，不探测、不自动识别，所选客户端保存为 Provider Instance 的 `protocol_adapter_id`，实例再带上同一协议族里其余对自定义开放的客户端。自定义 Provider 默认使用空 Rules `{}`：协议族只决定如何调用，discovery 返回的原始模型名则在全部 Model Driver catalog 中做唯一 exact/pattern 匹配，从而确定原厂 metadata 和默认行为；系统不自动删除渠道前后缀，也不借用 OpenRouter 等 Known Provider 的命名映射。零命中使用 conservative fallback，多重命中拒绝。

如果渠道没有协议差异，多个 Provider Instance/Profile 可以直接引用同一个历史 Adapter；只有认证、endpoint 规则或其它渠道行为确有差异时，才增加派生 Adapter，并通过 `base_adapter_id` 复用该共享历史 Adapter。该字段表达架构关系，不要求编程语言层面的继承。这属于创建/更新阶段的协议解析，不是推理运行时 fallback；AICC 不在调用时重新探测接口版本，也不因新接口调用失败而静默切换旧接口。

SN Provider 基于 LiteLLM，直接使用 OpenAI 族的标准客户端（默认 `openai-responses`），不设专用客户端。SN 的差异只在 Provider 行为：既可配置 API Key，也可在运行时登录获取动态 token（`dynamic_login_behavior_id`），再交给所选客户端完成请求和响应处理；模型发现用 `sn-models`。OpenAI 客户端不包含任何 SN 登录、token 缓存、SN endpoint 或 Provider 判断。

### 5.1 ProviderInstance 声明

```rust
#[derive(Clone, Debug)]
pub struct ProviderInstance {
    pub provider_instance_name: String,
    pub provider_type: ProviderType,
    pub provider_profile_id: String,
    pub protocol_adapter_id: String,
    pub base_url: String,
    pub credential_ref: CredentialRef,
}
```

Provider Instance 属于 system-config 管理的实例私有配置。AICC Runtime 只读 settings；前端通过 AICC 管理 API 修改，由 AICC 使用调用者 token 和 revision CAS 写 system-config。settings、管理 RPC 和 UI DataModel 统一使用 `base_url`，不接收或返回配置字段 `endpoint`。Catalog 更新不能修改实例名称、`base_url`、凭据、区域或协议选择。

### 5.2 Provider Trait（AICC 的“统一执行面”）

```rust
pub enum ProviderStartResult {
    /// 短任务：直接完成
    Immediate(AiResponse),

    /// 长任务：已开始/已提交（后续通过系统任务事件通道输出）
    Started,

    /// 请求已进入内部队列
    Queued { position: usize },
}

#[async_trait::async_trait]
pub trait Provider: Send + Sync {
    fn inventory(&self) -> ProviderInventory;

    /// 估算成本（供 Router 打分 / 预算/限额策略）
    fn estimate_cost(&self, input: &CostEstimateInput) -> CostEstimateOutput;

    /// 核心：执行已经解析好的 operation，不重新解释模型家族
    async fn start(
        &self,
        ctx: InvokeCtx,
        call: ResolvedProviderCall,
        sink: TaskEventSink, // 事件写入接口（对接系统既有任务事件通道）
    ) -> Result<ProviderStartResult, ProviderError>;

    /// 只有真实发起上游取消或成功中止本地执行时才能返回 accepted
    async fn cancel(&self, ctx: InvokeCtx, task_id: &str) -> Result<CancelDisposition, ProviderError>;
}
```

> 注意：`TaskEventSink` 在此仅作为“写事件的抽象接口”，不规定事件结构与队列/存储实现（由系统既有组件定义）。AICC 只关心：Started/Progress/Delta/Final/Error/Canceled 等语义是否可表达。

---

## 6. Registry 与 Router 设计（AICC 核心）

### 6.1 Registry：实例池快照与指标

Registry 需要满足：

* 支持动态 add/remove ProviderInstance（热更新）
* 路由时获取快照，避免路由过程被并发修改影响一致性
* 维护 Router 所需的最小指标集合（例如）：

  * `in_flight`
  * `ewma_latency_ms`
  * `ewma_error_rate`
  * （可选）历史成本均值 / 成功率分能力维度统计

接口形态示意：

```rust
pub struct Registry {
    // instances + provider handles + metrics
}

impl Registry {
    pub fn add_instance(&self, inst: ProviderInstance, provider: Box<dyn Provider>);
    pub fn remove_instance(&self, instance_id: &str);

    pub fn snapshot(&self, capability: Capability) -> RegistrySnapshot;
    pub fn get_provider(&self, instance_id: &str) -> Option<std::sync::Arc<dyn Provider>>;
}
```

---

### 6.2 Router：硬过滤 + 打分 + 显式 fallback

选择只看配置、静态库存与请求的硬约束，按租户隔离；速度、负载、错误率的自动统计只用于展示与告警（2026-11-23 修订，见 [aicc_router.md §9](aicc_router.md#9-fallback-与失败处理)）。“显式 fallback”现在指用途的“不可用时”策略（2026-11-27）。下面的结构为早期示意，以 `aicc_router.md` 为准。

#### 路由配置模型（示意）

```rust
pub struct RouteWeights {
    pub w_cost: f64,
    pub w_latency: f64,
    pub w_load: f64,
    pub w_error: f64,
}

pub struct TenantRouteConfig {
    pub allow_provider_types: Option<Vec<String>>,
    pub deny_provider_types: Option<Vec<String>>,
    pub weights: Option<RouteWeights>,
}

pub struct RouteConfig {
    pub global_weights: RouteWeights,
    pub tenant_overrides: std::collections::HashMap<String, TenantRouteConfig>,
}
```

#### Router 输出

```rust
pub struct RouteDecision {
    pub selected_model_uid: String,
    pub provider_instance_name: String,
    pub provider_profile_id: String,
    pub protocol_adapter_id: String,
    pub model_driver_id: String,
    pub origin_model_id: String,
    pub provider_model_id: String,
    pub operation: String,
}
```

#### 路由算法要点

1. **候选集**：从 RegistrySnapshot 中取支持 `capability` 的实例
2. **硬过滤**（必须满足才进入打分）：

   * 结构化 ModelRequirement 满足最终能力交集
   * tenant allow/deny provider_type
   * logical model 能映射到唯一的可执行 ModelUID
3. **打分**：

   * `cost_est` 由统一 Pricing Resolver 计算
   * `latency/load/error` 来自 Registry 指标，只用于展示与告警
   * 归一化后按权重线性组合
4. **选择**：

   * primary = 最低分
   * 其余候选只用于 trace 解释，不作为失败后的切换列表

> 关键执行约束：
>
> * 失败后只重试同一精确模型；用途没有设置“不可用时”策略时返回真实错误，鉴权失败任何时候都不换模型。
> * 一旦某个 provider 返回 `Started`，AICC 视为任务已提交，**不再换模型**，避免重复提交多个长任务。

---

## 7. 核心执行流程（AICC 视角）

公开 kRPC method 由 `AiccServerHandler::handle_rpc_call` 分发；能力请求进入 `AIComputeCenter::complete_with_method()` 内部执行链路。内部函数名不是公开 method 名，调用方不得据此构造 RPC 请求。

---

## 8. 多租户隔离与安全策略（AICC 必做）

AICC 的隔离点应覆盖：

1. **路由隔离**

   * tenant 级 allow/deny provider_type
   * tenant 级权重覆盖（成本优先/速度优先等）
   * tenant 级模型 alias 覆盖（强制用某 vendor 或某 region 实例）

2. **资源隔离**

   * 资源引用解析必须带租户上下文
   * 权限校验与审计由系统既有机制完成，但 AICC 需要正确传递 ctx

3. **任务可见性与取消**

   * cancel 必须校验 task 所属 tenant，防跨租户操作
   * Provider 不支持取消时返回 `accepted=false`
   * 支持取消时调用上游 API或中止本地 polling，并屏蔽竞态产生的 late Final event

4. **敏感信息最小暴露**

   * 生产常驻日志、指标、追踪和审计记录只保留必要的非隐私字段，如任务关联标识、错误码和耗时。
   * 密钥、访问令牌等认证凭据不得写入任何级别的日志。诊断日志中的用户内容按隐私数据处理。

---

## 9. 可观测性（建议的最小集）

* **指标（按 capability / provider_instance 维度）**

  * `start_success`, `start_fail`
  * `immediate_success`, `started_long_task`
  * `cancel_requests`
  * `route_no_candidate`, `route_alias_unmapped`
* **延迟**

  * 路由耗时、启动耗时、短任务总耗时
* **日志级别与隐私**

  * **`INFO` 用于诊断，含隐私信息。** 为了复查模型调用和核对 token 用量，`aicc.llm.input` 记录完整 LLM 请求及 `request_bytes`，`aicc.llm.output` 记录模型响应。这些日志可能包含提示词、可还原的内联图片和生成内容。仅在开发或排障时开启，限制原始日志的访问，分享前先脱敏。
  * **生产环境应常驻 `WARN`，严禁记录隐私信息。** 这个配置会同时记录 `WARN` 和 `ERROR`。两级都只允许记录必要的非隐私字段，如 `task_id`、`status`、`error_code` 和耗时。`aicc.llm.error` 的错误字段仅包含错误码和可重试标志，禁止直接记录可能回显用户内容的上游错误正文、请求参数或带凭据的 URL。同模型重试前记录 `aicc.attempt.retry`：任务只保留最后一次尝试的错误，被重试替换的那次只在这里留下尝试标识、错误类型、HTTP 状态和耗时，同样不含错误正文。

---

## 10. 错误码建议（AICC 输出层面）

* `bad_request`：字段缺失/格式错误/base64 超限
* `no_provider_available`：硬过滤后无候选
* `model_alias_not_mapped`：alias 无法映射到任何实例/模型
* `provider_start_failed`：启动阶段失败（可带 retryable）
* `resource_invalid`：资源引用无权限/不可用/校验失败
* `canceled`：任务被取消（终态）
* `internal_error`：未分类异常

---

## 11. AICC 实现避坑清单（仅保留与 AICC 强相关）

1. **长任务边界必须由 Provider 显式返回**：`Immediate` vs `Started`，AICC 不做耗时阈值猜测。
2. **不自动换模型或 Provider**：只执行用途手工设置的“不可用时”策略，每次请求最多一次，且只在启动失败时；一旦返回 `Started`，立刻停止，避免重复提交。
3. **alias 映射要可观测**：alias 未映射是高频运维问题，必须清晰报错与打点。
4. **Registry 快照化**：路由时用快照，避免实例热更新造成路由过程不一致。
5. **资源处理安全第一**：严格限制 Base64 输入，禁止将资源内容写入生产常驻日志。资源权限校验必须绑定租户 ctx。
6. **多租户配置覆盖要有优先级规则**：global → tenant →（可选）app/user，避免策略“叠加失控”。

---

如果你希望我继续做进一步“聚焦化”，我还能基于这版再帮你做两件事（都不涉及 TaskMgr/MsgQueue/krpc 的内部设计）：

1. 给出一份 **ModelCatalog + RouteConfig** 的示例配置（YAML/JSON），专门服务于 alias 映射与租户策略。
2. 把 `AiPayload / AiResponseSummary / Requirements` 进一步抽象成“能力无关的统一骨架 + capability 专用扩展”，让 AICC 更像“调度内核”，能力扩展成本更低。
