# AICC Provider 实现冻结设计

状态：**Frozen / Beta 2.2**

冻结日期：2026-09-14

本文冻结 Provider 的实现分解、装配路径和扩展规则。当前完整执行绑定由
[provider_operation_bindings.md](../../src/frame/aicc/provider_operation_bindings.md) 生成并由 golden test 校验，不在本文手抄第二份易漂移矩阵。

## 1. 冻结模型

一个可运行 Provider Instance 由四部分组合：

```text
Known Provider / Provider Profile
  + Provider Rules
  + Protocol Adapter + operation codecs
  + Discovery behavior
  + Provider Instance settings/credential
  = Runtime Provider Instance + Inventory
```

各部分职责：

| 部分 | 拥有的事实 | 不拥有的事实 |
| --- | --- | --- |
| Provider Profile / Known Provider | 展示、客户端集合（默认 adapter 与 `extra_protocol_adapters`）、各客户端的凭据呈现、provider state 命名空间、连接字段、凭据 contract、discovery behavior | 模型固有能力、wire codec |
| Provider Rules | 渠道 model -> origin model、模型到客户端与 operation 的绑定、request lowering、渠道限制/价格 | 原厂模型固有能力、凭据明文 |
| Protocol Adapter | 一种 API 类型的官方 wire、认证形态、错误、stream/native task 状态机、URL artifact 下载协议；只注册自己实现的 operation | Provider Instance 配置、逻辑模型目录、其它客户端的 operation |
| Model Driver | 原厂模型 API type、能力、variant、逻辑挂点、版本语义 | 渠道 endpoint/operation |
| Discovery | 某实例当前实际模型、可用性、动态能力/价格 | 静态语义真相 |
| Provider Instance | base URL、credential refs、region/workspace/account、enabled、实例规则 | 共享 adapter/driver 定义 |

禁止按 Provider 品牌复制整套协议，也禁止在 runtime 中按模型名前缀猜测能力或 operation。

Provider URL artifact 的下载同样遵守组合边界：AICC 登记 URL 来源；`ProviderInstance::open_artifact_url_reader` 只负责解析实例 credential 和选择实例 adapter；Adapter 提供可复用的默认下载协议。只有真正不兼容的 adapter 才覆写 `ArtifactDownloadProtocol`，Provider builtin 模块不得复制通用 GET/stream 实现。

## 2. Runtime 装配

1. metadata source manager 解析四层来源并构建完整 `CatalogSnapshot`。
2. `BuiltinProviderRegistry` 从 catalog 的 Known Provider 构造 Profile、连接 contract 与 discovery behavior。
3. `CodecRegistry` 通过 `src/protocol/plugins/*.rs` 自动发现并注册 adapter plugin；派生 adapter 的 `base_adapter_id` 必须已注册且同属一个协议族。registry 装配时校验 Known Provider 声明的客户端都已注册、规则引用的客户端在该 Provider 的集合内、限定绑定存在。
4. settings 中每个 `ProviderSettings` 选择 profile、认证和实例参数；只有 `custom` 读取并要求显式的 `protocol_adapter_id`，Known Provider 的客户端集合只来自 catalog。
5. registry 校验自定义实例所选客户端对自定义开放、credential contract 是否一致、连接字段是否合法。
6. discovery 首选机器接口；失败时按配置使用 catalog-only/static inventory fallback。
7. `InventoryBuilder` 将 discovery、Provider Rules、Model Driver 和 codec bindings 求交，产出可路由 inventory。
8. inventory 与 `metadata_applied_seq` 原子提交 LKGS；runtime 捕获不可变 Provider/Model snapshot 后再发布。

推理请求只能使用已发布 snapshot。refresh、reload 或 metadata converge 不能原地修改正在执行的调用。

Beta 2.2 不声明通用 Provider quota API：各厂商尚无统一且已验证的额度查询协议，因此运行时
明确返回 `unsupported`，额度真相只来自 system-config 的本地预算与持久化 usage。代码中不保留
未接入生产装配的 quota observer 注入点；将来只有在某个 Provider 有官方协议、codec 和验收用例时
再按 Provider 增加实现。

后续接入按以下边界实施，而不是恢复测试专用的任意 observer：

1. Known Provider 通过稳定 behavior ID 选择专用 quota reader；reader 与 discovery 一样属于
   Provider 行为注册表，不进入通用协议 codec，也不按 profile 名写运行时分支。
2. reader 返回统一 observation：`state`、剩余 request units、带币种的剩余金额、reset time、
   observed time 和 source。余额查询失败或过期映射为 `unknown/query_failed` 并 fail-open；只有明确
   `exhausted` 才过滤该 Provider 候选。
3. observation 按 Provider instance 缓存并 single-flight 刷新，路由热路径只读取快照，不在每次
   inference 中同步访问厂商余额接口。本地预算与 Provider quota 分开保存；只有币种相同时才比较金额。
4. 第一个候选实现是 OpenRouter 的官方 `GET /api/v1/key`，它能用当前 API key 返回 USD
   `limit_remaining` 与免费模型请求限制；`/credits` 需要 management key，不复用推理凭据。完成
   buffered/timeout/rate-limit/过期缓存合同测试前，生产状态继续明确为 `unsupported`。

参考：[OpenRouter current API key](https://openrouter.ai/docs/api/api-reference/api-keys/get-current-api-key)、
[OpenRouter limits](https://openrouter.ai/docs/api-reference/limits)。

## 3. 内置范围

Beta 2.2 内置 Provider Profile 基线：

| Profile | 默认 adapter | Discovery |
| --- | --- | --- |
| `openai` | `openai-responses` | `standard-models` |
| `claude` | `claude-messages` | `standard-models` |
| `gemini` | `gemini-interactions` | `standard-models` |
| `fal` | `fal-queue` | `catalog-only` |
| `openrouter` | `openrouter-responses` | `openrouter-models` |
| `minimax` | `legacy-claude-messages` | `standard-models` |
| `kimi` | `legacy-openai-chat-completions` | `standard-models` |
| `glm` | `legacy-openai-chat-completions` | `standard-models` |
| `deepseek` | `openai-responses` | `standard-models` |
| `doubao` | `openai-responses` | `volcengine-ark-models` |
| `bailian` | `bailian-responses` | `standard-models` |
| `sn` | `openai-responses` | `sn-models`；支持 API key 与动态登录 |
| `typesafe` | `typesafe-systemone` | `catalog-only`；别名由 Provider Rules `model_driver_overrides` 映射 |
| `zone-aicc` | `aicc-krpc` | `aicc-models`（上游的 Provider 视图）；支持 API Token 与跨 Zone 动态登录（`login_profile: zone-aicc`） |
| `custom` | 用户显式选择的、对自定义开放的客户端 | `standard-models` 或 configured/static fallback |

默认 adapter 之外的客户端由各 Known Provider 的 `extra_protocol_adapters` 声明，完整客户端清单见 [protocol_clients.md](../../src/frame/aicc/protocol_clients.md)，各 Provider 的绑定见 [provider_operation_bindings.md](../../src/frame/aicc/provider_operation_bindings.md)。`standard-models` 按默认客户端的协议族选择 OpenAI、Claude 或 Gemini 的模型列表。

“内置”表示行为实现和验收基线，不表示把 Provider Rules 硬编码进 Rust。每个渠道 vendor 必须有独立 `.provider.json`；每个原厂模型 vendor 必须有独立 `.model.json`。

## 4. Protocol 复用

基础协议族当前包括 OpenAI（Responses、Chat Completions、embeddings、images、audio、videos）、Claude Messages、Gemini（Interactions、`models.*`）、rerank、fal Queue 与 TypeSafe System One；OpenAI Chat Completions 和 Claude Messages 另有生态口径客户端。派生 adapter 只保留真实差异，且必须与基础 adapter 同属一个协议族：

- descriptor 完全一致时继承基础 codec；
- 普通 endpoint、模型映射、参数默认值、字段删除/改名优先写 Provider Rules；
- 特殊 body、header、SSE、原生 task、错误 envelope 才写 codec/dialect；
- artifact 下载默认复用同 origin + Provider credential + GET 的 Adapter 实现，只有真实 wire 差异才注册覆写；
- 基础 adapter 不得出现派生 Provider 品牌分支；
- 新历史接口只有在真实 Provider operation 需要时才加入。

operation 是否可执行必须同时满足：typed `ApiType` 存在、codec 已注册、Model Driver 声明能力、Provider Rules 绑定 operation、实例 discovery 确认可用、合同测试通过。

OpenRouter 的 `decisions.create` 属于 `openrouter-native` 客户端，首版仅 Immediate。
以 `/api/v1` 为 base 的实例通过 operation 专属路径访问同 origin 的
`/api/alpha/decisions`；代理前缀保留。其它 v1 operation 不改变。
题型转换和严格答案形态复用已核验的 TypeSafe 部分，顶层响应 envelope 独立解析。
仅已核验的 dated build 可规范化为 origin model，原始 model/id/provider 保存到
任务结果 `provider_metadata`；不通过全局放宽 decoder 接纳渠道差异。

## 5. Discovery 与 Inventory

`ProviderDiscovery::discover` 接收 `DiscoveryContext`，输出 `ProviderDiscoverySnapshot`。动态事实优先级为：

```text
Provider 实时 discovery
  > Provider Instance override / configured inventory
  > Provider Rules 渠道静态事实
  > Model Driver 已声明技术能力（不提供价格）
```

机器 discovery 失败不能让已经存在的 LKGS 消失。refresh 失败保留旧 inventory 和 applied seq，并更新 health；不完整结果不能部分提交。未被有限 Model Driver 规则解析的模型不进入可执行库存；不推断 API/operation，也不猜版本。

对 `llama-cpp` Profile，`standard-models` 优先读取 `GET {base}/models` 中每个模型的 `data[].meta.n_ctx`。这是每槽可用的 token 数，直接使用，不再除以并发数。`meta.n_ctx_train` 仅表示训练窗口。若 `meta.n_ctx` 缺失或不是正整数，依次查找该模型顶层的 `context_length`、`max_model_len`、`max_context_length`，取第一个正整数。

发现的窗口和 Provider 规则显式设置的 `capability_limits.max_context_tokens` 取较小值，用它收窄目录里的上下文和输出上限。仅有一项时使用该项。两者均无有效值时，实例的 `capabilities` 省略 `max_context_tokens`，目录保留理论上限。刷新后有效窗口变化会更新 `inventory_revision`，即使模型名和 ETag 都没变。

聚合 Provider discovery 返回未收录的原厂时，该模型保留未匹配的 discovery 身份用于诊断，不能通过 `unclassified` 获得可执行库存，也不搜索其他原厂同名模型或加载其 variants；其他有效库存仍可构建。映射冲突等配置错误仍然拒绝构建。

Provider 停止、禁用、删除、reload 替换或服务退出时，必须先阻止新刷新，再停止并等待后台循环；旧 generation 不得在退出后提交 inventory 或 health。

## 6. 凭据与安全

- settings 持久化 typed credential source；`inline_secret` 是敏感值，`secret_ref` 和 `runtime_ref` 是引用，三者都不得输出到日志。
- `CredentialResolver` 在调用边界解析；`ResolvedCredential` 只传入 codec context。
- adapter descriptor 冻结 Bearer、Named Header 等 contract；profile 可声明受控 credential variants。
- `base_url` 必须是无 userinfo/query/fragment 的绝对 HTTP(S) URL。
- Debug、管理 API、golden request、trace、task data 与错误正文必须脱敏。
- 协议 probe 的认证、限流、服务端错误不能误判为“不支持 adapter”并触发代际 fallback。
- URL artifact 只允许通过已登记来源回到原 ProviderInstance；ProviderInstance 和 Adapter 都不得接受 service 未校验的任意 URL。

## 7. Provider 新增/修改流程

### 7.1 仅 metadata 接入

适用于 wire、认证和 discovery 都可复用的 Provider：

1. 添加/修改 `driver_metadata/known-providers/<id>.known-provider.json`；
2. 添加 `driver_metadata/providers/<id>.provider.json`；
3. 仅在引入新原厂模型语义时修改对应 `models/<vendor>.model.json`；
4. 复用已注册 adapter 与标准 discovery behavior；要多用一个已注册的客户端，在 Known Provider 的 `extra_protocol_adapters` 里加上它，规则写 `<客户端>/<operation>`；
5. 更新 binding golden、catalog validation 和 Provider 装配测试。

这一类变更只改 metadata，可以在线下发，不需要发版本；只有 API 类型升级和协议客户端升级需要发版本（[provider_profile_schema.md](provider_profile_schema.md) §2.1）。

不得为了注册一个品牌创建空 Rust provider 模块。

### 7.2 需要新 wire 行为

1. 在 `protocol/` 增加最小 codec/dialect；
2. 在 `protocol/plugins/` 增加 `ProtocolAdapterPlugin`，由 build script 自动注册；
3. 为每个 `(operation, api_type)` 精确声明 execution modes 和 limits；
4. 如需机器 discovery，实现独立 `ProviderDiscovery` 并在行为 registry 注册稳定 behavior id；
5. Provider builtin 模块只负责无法由 catalog 表达的连接或登录行为；
6. 增加 request/response/error/SSE/native task golden tests 和装配测试；
7. 同步更新由测试校验的客户端清单 [protocol_clients.md](../../src/frame/aicc/protocol_clients.md)，方言写明残余差异。

### 7.3 修改已有 Provider

先判断变更属于 Model Driver、Provider Rules、Protocol Adapter、Discovery 还是 Instance。跨两层以上的修改必须逐层提供合同测试；不得把临时修复塞到 service/routing 层。

更详细操作步骤见 [How to add a Provider](maintenance/how_to_add_provider.md)。

## 8. Custom Provider

`custom` 的客户端集合是添加时确认的显式列表 `protocol_adapters`（第一项是默认客户端，每项必须是客户端描述里对自定义开放的客户端，可以跨协议族），默认使用内置 `custom` Provider Rules 接入兼容 endpoint。列表来自 `provider.probe` 的探测结果或用户手填；探测只在添加时发生，`provider.validate` 和运行时不探测、不回退。其边界冻结为：

- 原始模型名直接参与所有 Model Driver 匹配；
- AICC 不自动去除厂商前缀、生成别名或猜 origin；
- 用户不能上传任意可执行 codec；
- 动态登录目前只属于明确注册的 SN 行为；
- “OpenAI-compatible”不等于所有 operation/stream/error 都兼容，必须以接入验证与 contract 为准。

## 9. 验收门槛

每个内置 Provider 至少覆盖：profile、连接字段与 credential 校验；主 operation 非流式调用；官方支持时的 stream；discovery 或 catalog-only fallback；rules/driver/codec 能力交集；错误归一化；health 与 inventory LKGS；metadata seq；生命周期停止；脱敏；合同及装配测试。

原生异步 operation 还必须覆盖 submit/status/result/cancel、retry-after、终态、超时、恢复和 TaskMgr bridge。

建议验证：

```bash
cd src
cargo test -p aicc protocol::
cargo test -p aicc provider::
cargo test -p aicc catalog::
cargo test -p aicc
```

## 10. 冻结后的变更规则

Profile/adapter/operation/behavior ID、credential contract、来源优先级、inventory 原子提交和 lifecycle 语义均为冻结边界。修改它们必须同步：本文、metadata schema、operation bindings、用户管理 API、UI/backend mapping、合同 fixtures 与验收矩阵。Beta 2.2 不增加旧 ID alias。

## TypeSafe System One（2026-09-25）

Model Driver 只注册 `jev-1.13.0`；`typesafe.provider.json` 的 `model_driver_overrides` 把已核验的 `jev-latest` / `jev-preview` 映射到该原厂身份（discovery 为 `catalog-only`），别名仍须显式配置库存，响应版本漂移失败。默认静态库存只有精确版本。Provider Rules 绑定 `systemone.evaluate` 并声明渠道输入费率及已核验零输出费率；保留真实 output_tokens。Adapter 使用 Bearer、`POST /v1/systemone`，转换 choice/score/noul，错误不回显上游正文。`typesafe-systemone` 不对自定义 Provider 开放；profile/driver ID 无品牌白名单。限制、来源和价格见 [Decision API](decision_api.md)。

## BuckyOS AICC（`zone-aicc`，2026-11-27）

另一个 BuckyOS AICC 作为 Provider（[TODO](../../notepads/aicc-zone-aicc-provider-todo.md) §4.6）。`aicc-krpc` 每个 operation 就是上游的一个 typed 推理方法（`video.*` 留第二期），只有 Immediate，不声明流式：请求是规范请求本身，`exact_model` 还原成上游的精确模型，token 在 kRPC `sys[1]`，保留参数 `aicc_contract_version` 带下游的合同版本，`idempotency_key` 只用执行层给的 `<task_id>:<路由位置>`（调用方自己的 key 不上送）。父任务 `task_options.parent_id` 不上送。显式的 `task_options.omit_input: true` 必须转发，上游合同版本低于 3 或未知时在本地拒绝该请求。所有资源输入先物化再内联成 base64，超过上游 32 MiB 请求体在本地失败。版本表（`CONTRACT_ADDITIONS`）记录版本 1 之后才有的字段与枚举值，上游版本表达不了的请求在本地以 `unsupported_operation` 失败。`aicc-models` 读上游的 `models.list {view: "provider"}`：下游 `provider_model_id` 是 `<上游实例>/<上游 provider_model_id>`，原厂身份取上游给的 `model_driver_id`/`origin_model_id`（`DiscoveredModel.identity`，按目录核验、不按名字猜，目录里没有的只进 `unmatched_models`），variant 只取上游列出的（Provider Rules `discovered_variants: true`），API 类型只保留执行模式含 `immediate` 的；调用者的 Credit 价按两个系数换成每 token 费率，币种 `credit:<上游主机>`，`reported_cost` 用 `credit:{host}` 按实例的 base URL 得出。上游的 provider_state / thinking 包在下游块的 `aicc_upstream` 里，回放给同一客户端时还原；上游产物（Named Object 或上游登记的 URL）变成上游 `artifact/open?obj_id=…|url=…` 的 URL artifact，读取时由该客户端的 `ArtifactDownloadProtocol` POST JSON 并带 Bearer。错误按 TODO §4.14 归一：上游的额度、余额、授权拒绝都是这个 Provider 的 `provider_error`（`provider_code` 为 `upstream_*`，上游 details 在 `details.upstream`），`invalid_request` 一类记为 `upstream_contract_mismatch` 并带两边版本。合同样例在 `src/frame/aicc/src/protocol/testdata/aicc_contract/v1/`。

## SN 指派的 AICC（`sn-aicc-provider`，2026-12-28）

有 SN 账号的 Zone 不做配置就能用 AI（[TODO](../../notepads/sn-aicc-provider-todo.md)，#920）。`sn-aicc-provider` 是一个普通的 `zone-aicc` 实例，只是配置的地址是 SN：`base_url = https://<sn>/kapi/aicc`，`auth = {mode: dynamic_login, login_profile: zone-aicc, login_endpoint: https://<sn>}`，不带 `account`。SN 不提供模型，只回答哪台 AICC 为这个 Zone 服务。没有新的 Profile、协议客户端和登录方式。

**一个地址，两种用途。** 配置的 `base_url` 永远是 SN 的地址，用来算成本币种 `credit:<sn 域名>`、取价格系数、判断对方是不是本 Zone 的 SN；所以换服务器前后币种和用户设的汇率不变。实际地址来自 SN 的回答，用来登录、拉模型、推理、下载产物、记上游合同版本。实际地址存在库存快照的 `upstream`（`UpstreamBinding {asked, base_url, recharge_url, manage_url}`）里，和模型清单一起提交、一起存盘（LKGS），所以地址和模型同时生效；`asked` 是当时询问的配置地址，配置地址改了以后存盘的实际地址作废。`ProviderInventorySnapshot::base_url(instance)` 给出调用地址，`service/inference.rs` 用它装配调用，凭据解析（`CredentialResolver::resolve_at`）在同一个地址登录，`ZoneAiccLoginResolver` 在实例换了域名时忘掉旧域名的会话。

**每次刷新先查 `provider.profile`**（`AiccModelsDiscovery::upstream_profile`，`provider/builtin/zone_aicc.rs`；SN 一侧见 cyfs-gateway `doc/SN/SN-API.md` §11）：

| 配置地址的回答 | 处理 |
| --- | --- |
| `state: ready` 和 https 的 `base_url` | 在这个地址登录、拉模型 |
| `Unknown method`，对方不是本 Zone 的 SN | 普通 AICC：按配置地址调用，和以前一样 |
| `Unknown method`，对方是本 Zone 的 SN | SN 太旧：本次刷新失败，不把 SN 当 AICC 登录 |
| `pending`、`switching`、`blocked`、`ineligible` | 记下状态，本次刷新失败，按原有退避重试；已有的模型清单和地址保留 |
| 连不上、`[SN:1033:…]`、其他错误、读不懂 | 用上次的实际地址（内存里的，重启后取存盘的）继续刷新；从没有过就失败。重启后 `upstream` 显示存盘的那次回答（`ready` 和三个地址），界面上的充值和管理入口还在 |

登录发给地址所在的 Zone：地址的主机是 `sys.<Zone 主机名>`（Zone 的桌面入口）时，跨 Zone 登录发给 `<Zone 主机名>`，断言的 `aud` 也是它；verify-hub 只接受指向 Zone 自己主机名的断言（对 `sys.` 主机的回 `assertion is for another Zone`）。取模型和调用仍然用给出的地址。用户自己填的 `zone-aicc` 地址同样处理。线上 SN 给的就是 `https://sys.buckyos.ai/kapi/aicc`（Zone `did:web:buckyos.ai`）。

只解析一层：SN 给的地址不再被询问。`base_url`、`recharge_url`、`manage_url` 不是 https 的丢弃。`provider.validate`（`validate_draft`）走同样的查询。

**设备 token 只发给自己的 SN。** 询问带 `params.did = ZoneDocument.owner`。只有配置地址是 https 且域名和端口与 `ZoneDocument.sn` 一致时，才在 `sys[1]` 带设备 token（`buckyos_api::generate_sn_device_credentials`，`aud = sn-device`，和 node_daemon 向 SN 上报用的是同一个函数）；其他地址只带 DID。身份在启动时装入（`install_zone_upstream_identity`），没有装入时不询问。

**余额不足先重查。** `zone-aicc` 实例的调用得到上游的 `upstream_credit_insufficient`，或重新登录一次后仍被拒绝时，执行层在记失败之前先问一次 SN（`RuntimeProviderExecutionPort::upstream_moved` → `ProviderRuntime::recheck_upstream`）。同一个实例 60 秒最多问一次，并发的调用等同一个回答。

- 地址变了：刷新实例（新地址和它的模型一起生效），清掉这个 Provider 的余额不足状态，本次调用以可重试的 `provider_error`（`provider_code: upstream_moved`）失败，不向新地址重放，不发充值通知。
- `switching`、`pending`：以可重试的 `upstream_not_ready` 失败，不发通知。
- 地址没变、`blocked`、`ineligible`、SN 没回答：按原来的欠费流程走。通知里 Provider 写 “BuckyOS SN”，本 Zone 的 SN 链接到 `/app/my-sn-account`，由主人点击按钮后取得网页登录链接。其他 SN 仍使用它提供的 `recharge_url`（`service/balance_notice.rs`）。

SN 连不上时，已经登录的实例照常调用。重启 AICC 要在实际地址重新登录，对方要解析本 Zone 的 DID：SN 和 DID 解析一起停的环境里（`ssotest` 的 SN、DNS、BNS 是同一个进程）这一步会失败，对方报 `zone_unavailable`，本机的调用报 `no_candidate_model`，解析恢复后下一次刷新自己恢复。

`provider.list` 的每个实例多一个可选字段 `upstream`（SN 最近一次的回答：`state`、`base_url`、`recharge_url`、`manage_url`、`message`），实例没有模型时也返回；普通 AICC 没有这个字段。AICC 不查询、不显示上游余额。

旧的 `sn` Profile（SN 自己的 OpenAI 族协议加设备 token 登录，`provider/builtin/sn.rs`）保留，调度器不再写入。在这之前激活的 Zone 里的 `sn-ai-provider-default` 不自动替换（2026-12-29 owner：老 SN 账号先不处理）：调度器不动它，owner 可以在添加 Provider 时一键加上 `sn-aicc-provider`。
