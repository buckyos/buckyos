# AICC Trait 与 Protocol 冻结设计

状态：**Frozen / Beta 2.2**

冻结日期：2026-09-14

适用范围：`buckyos-api` 公共 kRPC 契约与 `frame/aicc` 内部端口、Protocol Adapter 契约。

本文冻结当前实现的边界，不复制所有 Rust 字段。公共 DTO、method 常量和 dispatcher 的唯一代码真相源是
`src/kernel/buckyos-api/src/aicc_client.rs`；内部 trait 的真相源是各自所属模块。本文与代码不一致时，必须把差异视为协议变更并同时修正文档、代码和合同测试，不能仅解释为实现细节。

## 1. 冻结结论

1. AICC 控制与推理接口使用 BuckyOS kRPC；Provider URL artifact 另有受鉴权的流式 data endpoint，但不暴露 Provider 厂商 HTTP 协议。
2. `AiccClient`、`AiccHandler`、`AiccServerHandler` 和公共 DTO 属于 SDK 契约；`frame/aicc` 内所有 `pub(crate) trait` 只属于内部替换点。
3. 公共 method 决定请求 schema；`ApiType` 决定模型能力与 Provider operation 绑定；`Capability` 仅为粗粒度分组。三者不能互换。
4. Protocol Adapter 的复用单位是 `(protocol_adapter_id, operation_id, api_type)`，不是 Provider 品牌。
5. Provider Rules 选择 operation 并做声明式 lowering；codec 只负责无法声明化的 wire、认证、流、任务生命周期和错误差异。
6. Beta 2.2 不保留旧 method、旧字段别名或兼容 dispatcher。
7. **向下兼容的例外**（owner 2026-11-27，[AICC 作为 Provider TODO](../../notepads/aicc-zone-aicc-provider-todo.md) §4.8）：从 0.7.0（Beta 2.2）发布起，推理方法、Provider 视图（`models.list { view: "provider" }`）、`artifact/open`、以后的任务观察接口和协议服务端只增不改，因为另一个 AICC 会把这个 AICC 当成 Provider。合同版本 `AICC_CONTRACT_VERSION` 在 0.7.0 发布时为 1，发布前的调整都算在版本 1 里，发布后每改一次加 1。管理方法（`provider.*`、`policy.*` 等）不在承诺内。

## 2. 公共 kRPC 契约

### 2.1 服务与信封

| 项 | 冻结值 |
| --- | --- |
| service unique id | `aicc` |
| service name | `aicc` |
| service port | `4040` |
| NodeGateway 入口 | `POST /kapi/aicc` |
| artifact data endpoint | `POST /kapi/aicc/artifact/open` |
| 请求 | `RPCRequest { method, params, sys }` |
| 响应 | 与请求相同 `seq`、`trace_id` 的 `RPCResponse` |

`params` 必须反序列化为 method 对应的强类型 request。未知字段由带
`deny_unknown_fields` 的 DTO 拒绝；未知 method 返回 `RPCErrors::UnknownMethod`。

### 2.2 双模式客户端与服务端

```text
AiccClient::InProcess(Box<dyn AiccHandler>)
  └─ 直接调用 handler，使用默认 RPCContext

AiccClient::KRPC(Box<kRPC>)
  └─ request -> JSON -> client.call(method, params) -> typed response

AiccServerHandler<T: AiccHandler>
  └─ RPCRequest -> from_json -> handle_* -> RPCResult::Success
```

网络客户端的上下文由 `AiccClient::set_context` 设置。服务端必须用
`RPCContext::from_request` 构造鉴权上下文，不得相信业务 `params` 中自报的用户或租户身份。

### 2.3 Method 分组

| 分组 | method |
| --- | --- |
| 路由/Helper | `route.resolve`, `helper.llm_chat`, `helper.text_to_image`, `helper.video_generate` |
| typed inference | `chat.completions.create`, `images.generate`, `embedding.text`, `embedding.multimodal`, `decision.evaluate`, `rerank`, `image.img2img`, `image.inpaint`, `image.upscale`, `image.bg_remove`, `vision.ocr`, `vision.caption`, `vision.detect`, `vision.segment`, `audio.tts`, `audio.asr`, `audio.music`, `audio.enhance`, `video.generate`, `video.edit`, `video.extend`, `video.upscale`, `agent.computer_use` |
| 任务 | `inference.lookup`（合同版本 2 起）、`cancel` |
| 路由/运行管理 | `service.reload_settings`, `routing.get`, `routing.update`, `routing.preview`, `events.list`, `models.list` |
| Provider 管理 | `provider.catalog`, `protocol_adapter.list`, `provider.validate`, `provider.add`, `provider.list`, `provider.health`, `provider.update`, `provider.delete`, `provider.refresh_models` |
| 用量/诊断 | `usage.query`, `trace.query`；用户策略与 Credit 见 [aicc_user_policy.md](aicc_user_policy.md) §7 |
| Metadata 配置订阅 | `metadata_feed.status`, `metadata_feed.check_now`, `metadata_items.list`（[config_feed](../arch/config_feed.md) 的状态、立即检查与生效配置项来源；信用表与订阅地址由 control_panel `config_feed.*` 管理） |

完整 request/response 类型映射由 `AiccHandler` 签名冻结。新增 method 必须同时增加常量、DTO、client、handler、dispatcher 和协议测试。

## 3. 内部 Trait 边界

内部 trait 默认 `Send + Sync`，异步边界使用 `async_trait`。它们不是跨 crate 稳定 ABI。

| 层 | 冻结端口 | 职责 |
| --- | --- | --- |
| service | `ServiceAuthorizer` | 从 `RPCContext` 鉴权并生成可信 caller |
| service | `SettingsStore` | 从 system-config 读取及 CAS 写入 AICC settings |
| service | `PreparedSettingsRuntime`, `ServiceRuntime` | prepare/publish/discard runtime，保证配置发布原子性 |
| service | `InferencePort` | 路由和 canonical call 的服务入口 |
| service | `ProviderValidator`, `QuotaQueryPort`, `UsageQueryPort`, `DriverMetadataPort` | 管理面端口 |
| runtime | `RuntimeBackend`, `RuntimeFactory`, `ModelRegistryAssembler` | 组装 Provider、catalog、模型注册表并发布不可变 snapshot |
| provider | `ProviderDiscovery` | 获取一个 Provider Instance 的动态库存 |
| provider | `CredentialResolver`, `DynamicLoginCredentialResolver` | 将受保护凭据解析到最小使用范围 |
| provider | `ProviderInventoryStore` | 原子保存/读取实例 inventory LKGS |
| protocol | `OperationCodec` | immediate/stream 请求编码和响应解码 |
| protocol | `NativeTaskCodec` | submit/status/result/cancel 原生任务协议 |
| protocol | `ProtocolAdapterPlugin` | 向 `CodecRegistry` 原子注册 descriptor 与 codec |
| protocol | `ArtifactDownloadProtocol` | URL artifact 下载请求/响应协议；目前所有 adapter 共用默认实现 |
| execution | `ExecutionStore`, `TaskManagerPort`, `ProviderExecutionPort`, `UsageCompletionPort` | 幂等执行、TaskMgr 桥接、Provider 执行和一次性用量入账 |
| resource | `ResourceAuthorizer`, `ResourceStore`, `UrlResourceFetcher` | `ResourceRef` 鉴权、物化和 artifact 写入 |

未登记为 tenant/user 私有的 Named Object，只有在 `services/aicc/settings.public_named_object_base_url` 显式配置无需用户鉴权的公网 HTTPS 下载入口时才能转成 Provider URL。AICC 登记的私有 Named Object 必须校验 tenant/user 并读取为字节。AICC 登记的 Provider 结果 URL 必须先校验 tenant/user。三种协议输入形态分别处理：`BytesOnly` 在首次 Provider 调用前立即下载 URL；`UrlOrBytes` 首次直传原 URL，被 Provider 明确拒绝后允许恰好一次字节重试；`UrlOnly` 首次直传原 URL，明确拒绝后仅在已配置公网 Named Object 下载入口时下载内容、写入有 owner 记录的 Named Object，并用公网 NDN URL 重试，否则保留原失败且不重试。任何 native task 重提得到的新远端 task id 都必须替换同一 BuckyOS task 的绑定。`UrlOnly` 遇到 Base64 或必须转成私有字节的 Named Object 时仍明确失败，不得根据 Zone hostname 推导一个未经部署确认的 `/ndn/` URL。

禁止创建同时承担路由、发现、wire 编解码和生命周期的“大 Provider trait”。跨层调用必须经过上表端口或不可变数据对象。

## 4. Protocol Adapter 契约

### 4.1 Descriptor

`AdapterDescriptor` 冻结字段为：

- `protocol_family_id`：协议族，例如 OpenAI/Claude/Gemini 语义族；
- `protocol_adapter_id`：具体代际或 dialect 的稳定 ID；
- `interface_generation`：接口代际；
- `base_adapter_id`：可选基础 adapter，只有 descriptor 完全兼容的 operation 才能继承 codec；
- `status`；
- `custom_provider_selectable`、`default_base_url`、`probe`：能否列进自定义实例、没写模板时的 base、`provider.probe` 发的空请求；
- `credential`；
- `operations: BTreeMap<String, OperationDescriptor>`。

`OperationDescriptor` 必须声明稳定的 `operation_id`、一个或多个 `OperationBinding`、请求/响应大小上限，以及 cancel/webhook 能力。每个 binding 固定一个 `ApiType`、由它推导的 `Capability`、支持 feature 与执行模式集合。

注册时必须满足：

- descriptor 的 operation key 与 `operation_id` 相同；
- 同一 operation 内 `ApiType` 不重复；
- codec 声明的执行模式与 descriptor 完全一致；
- `NativeTaskCodec` 完整实现 submit/status/result，声明可取消时还必须实现 cancel；
- 派生 adapter 只能继承 descriptor 与 binding 完全相等的 codec；
- `(adapter, operation, api_type)` 不得重复注册。

### 4.2 调用链

```text
public DTO / AiccCall
  -> route.resolve 选择 exact model 与 operation
  -> ResolvedProviderCall（固定 runtime generation）
  -> Provider Rules + canonical field lowering
  -> CodecRegistry 查找 (adapter, operation, api_type)
  -> OperationCodec 或 NativeTaskCodec
  -> HttpTransport
  -> ProtocolExecution / ProtocolOutput / ProtocolStream
  -> typed public response
```

编码器接收 canonical request、已解析参数、已物化资源、endpoint、credential 和 limits。凭据不得进入 Debug、route trace、task data 或用户响应。

`OperationCodec::continuation_request` 可依据官方协议从响应生成一次必要的无副作用续轮请求和该轮 usage；默认不续轮。执行端保留原任务、凭据、资源与取消边界，限制为一次续轮并合并 usage。当前仅用于 OpenAI computer-use 的 screenshot 握手，不执行调用方环境中的动作，也不将 Provider 异步协议降级为同步。

### 4.3 URL artifact 下载

`open_artifact_url_reader(url, artifact_id?)` 的职责链冻结为：service 按精确 URL 查询持久来源并校验 tenant/user/可选 artifact id，找到原 ProviderInstance，ProviderInstance 解析自己的 credential，再按 `protocol_adapter_id` 调用 `CodecRegistry` 的 artifact 下载协议。默认 `ArtifactDownloadProtocol` 对与 Provider 当前 base URL 同 origin 的 HTTP(S) URL 使用 Provider credential；对允许的跨域公网 HTTPS URL 不附带 Provider credential，并返回有大小上限的异步 byte stream。

内部资源初次物化和 URL fallback 下载已登记的 Provider URL 时复用该 reader，与对调用方提供的下载接口使用同一来源查询、授权及 Adapter 下载协议，不根据单独存储的 endpoint 快照另选下载分支。只有未登记的普通输入 URL 才使用通用 URL fetcher。输入透传判断保留同 ProviderInstance 优先及跨域公开 URL 优先规则，来源配置通过已存的 `provider_instance_name` 读取；`BytesOnly` 对所有已登记 Provider URL 都先下载字节。此处仅收敛 AICC 内部实现，不改变公共 DTO、CLI 或 Agent 调用方式。

Adapter 默认复用该实现。只有认证 header、URL 变换、请求 method 或响应 envelope 确实不同的协议，才注册自定义 `ArtifactDownloadProtocol`；不得为每个 Provider 品牌复制下载函数。未登记 URL 不进入 Adapter，AICC 不按 host 猜测 Provider。

## 5. 执行与任务语义

- `Immediate`、`Stream` 是用户可请求的执行模式；所选 binding 不支持时返回 `unsupported_execution_mode`。
- Provider 原生异步协议是内部 `NativeTask` 模式。AICC 负责将它桥接为统一 task 状态，用户不能通过公共 DTO 直接选择 `NativeTask`。
- `NativeTaskCodec` 声明累计在线轮询期限，默认 30 分钟；每次运行只累计进程实际驱动该任务的时间，并将已用额度随恢复描述持久化，AICC 退出或系统停机期间不计时。Gemini background Interaction 的声明期限为 24 小时。
- 幂等 key 的作用域为租户、method 与 key；同 key 不同请求体返回 `idempotency_conflict`。
- 长任务必须固定 Provider Instance、adapter、operation、模型身份和恢复描述，不能在恢复时按当前 catalog 重新路由。
- 只有 Provider 确认取消才返回 `accepted=true`；终态不可被迟到结果覆盖。

## 6. 错误协议

业务稳定错误使用 `AiccError { code, message, provider_code?, retriable, details? }`。冻结错误码为：

```text
invalid_request, invalid_method, schema_validation_failed, invalid_model_name,
resource_invalid, no_provider_available, no_candidate_model,
fallback_not_allowed, provider_start_failed, provider_error,
unsupported_operation, unsupported_execution_mode, timeout, budget_exceeded,
policy_denied, idempotency_conflict, settings_revision_conflict, cancelled,
internal_error, context_length_exceeded, provider_balance_exhausted
```

`context_length_exceeded`：请求放不进模型的上下文窗口，来自 Provider 的结构化码（OpenAI 兼容接口的 `error.code = context_length_exceeded`，adapter 归为 `ProtocolErrorKind::ContextLengthExceeded`）或路由层（有候选仅因 `context_length_insufficient` 被过滤）。`retriable = false`，补救是缩小输入；调用方按码分支（xllm 归为 `ProviderFailure::ContextLimit`）。用户策略的拒绝码见 [AICC 用户策略](aicc_user_policy.md) §6。

`provider_balance_exhausted`：Provider 自己的账户没有余额了（HTTP 402、OpenAI `insufficient_quota`、GLM `1113`、SN `type: insufficient_balance`、另一个 AICC 的 `credit_insufficient`，以及只会表示余额不足的文本，见 `ProtocolError::is_balance_exhausted`），充值前经它的调用一直失败。`details.provider_instance_name` 指明是哪个 Provider；`retriable = false`，不论 Provider 用的是哪个 HTTP 状态（SN 是 429，Anthropic 是 400）。不是调用方的 AI Credit（`credit_insufficient`），也不是时间窗口的配额（`quota exceeded` 一类不算）。AICC 发现某个 Provider 余额耗尽时给 Zone owner 发一条系统通知（`todo`、`timely`，本 Zone 的 SN 链接到“我的 SN 账号”，其他 Known Provider 使用 `ui_hints.balance_url`），直到这个 Provider 有一次调用成功前不再发；xllm 归为 `Refused { provider_balance_exhausted }`。上游 AICC 回的 `provider_balance_exhausted` 是上游自己的 Provider 没钱了，对下游只是 `provider_error`（`provider_code = upstream_provider_balance_exhausted`）。

所有 `AiccError` 都以 kRPC 的详细错误发出（`AiccError::to_krpc_error` 返回 `RPCErrors::Detailed { code, message, data }`）：wire 上 `error` 是文本，`code` 是错误码，`data` 是序列化后的整个 `AiccError`。调用方用 `AiccError::from_krpc_error`（Rust，只认详细错误）或 `code` / `data`（TypeScript `aiccErrorOf`）解码，不能按 message 文本分支。较早的 AICC 只给用户策略的拒绝码带 `code` / `data`，其它错误的 JSON 在文本里；`aicc-krpc` 调用这样的上游时仍从文本读出（§1 第 7 条的向下兼容）。

Protocol 内部错误还保留 request id、retry-after 与是否可重试等信息（用于同模型重试和判断能否触发用途的“不可用时”策略）；对外必须先归一化，不泄露响应正文、header 或凭据。

## 7. 冻结后的变更规则

以下改动均属于合同变更：公共 method/DTO/枚举/error code，adapter/operation ID，trait 职责迁移，执行模式语义，exact model 格式。变更必须：

1. 先修改本文及用户接口文档；
2. 同步 `buckyos-api`、AICC dispatcher 和 TypeScript 产物；
3. 同步 Provider operation bindings、前后端映射和验收矩阵；
4. 增加 request/response round-trip、未知字段、dispatcher、错误映射与 protocol golden tests；
5. Beta 2.2 直接切换，不加兼容 alias；§1 第 7 条覆盖的接口在 0.7.0 发布后只能加方法、加可选请求字段（缺省保持旧行为）、加响应字段、加枚举值：请求 DTO 保留 `deny_unknown_fields`；每次添加让 `AICC_CONTRACT_VERSION` 加 1，并在 `frame/aicc/src/service/contract.rs`（上游按调用方版本去掉之后才有的响应字段）与 `aicc-krpc` 的版本表（下游不发上游不认识的字段）各登记一行，合同快照测试同步加一组样例。

合同版本 3 为推理请求增加可选的 `task_options.omit_input`，为 `route.resolve` 响应增加 `supports_task_input_omission`。调用旧上游时，显式指定的输入保护不能被静默移除。版本样例见 `src/frame/aicc/src/protocol/testdata/aicc_contract/v3/`。

## 8. 关联文档

- [AICC 用户接口冻结文档](frozen_user_api.md)
- [Model Driver 与逻辑模型 FS 冻结设计](frozen_model_driver_and_logical_model_fs.md)
- [Provider 实现冻结设计](frozen_provider_implementation.md)
- [内部模块架构](internal_module_architecture.md)
- [Provider operation 绑定](../../src/frame/aicc/provider_operation_bindings.md)

## Decision typed 扩展（2026-09-25）

`ApiType::Decision` / `Capability::Decision` 均序列化为 `decision`。`AiccCall::DecisionEvaluate`、Rust client、handler/dispatcher 与 SDK 使用同一带标签的问题/答案契约；两条请求入口均校验。`ProtocolOutput` 在公开成功响应和入账前按原请求校验题目覆盖、类型、概率分布、等级与评分，非法结果进入现有错误状态机。state/规则中的任意 JSON 不解释为媒体 ResourceRef。

`typesafe-systemone / systemone.evaluate / decision` 只声明 immediate。公共鉴权、租户、snapshot、幂等、取消、重试、trace 和 usage 链路继续承担生命周期；不新建旁路。见 [Decision API](decision_api.md)。
