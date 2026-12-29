# AICC Provider Profile 与 Provider Rules Schema

状态：Beta 2.2 目标规范
范围：定义 Provider Profile、Protocol Adapter、Provider Rules、Model Driver 与 Pricing 的稳定边界。AICC 重构必须以本文为准；新 settings 不保留旧 `provider_driver` 的身份语义，已导出的公共 RPC/报告兼容字段不在此范围内删除。

## 1. Provider 分为两类

AICC 不应把所有 Provider 都实现成同一种声明式配置，但 Provider Profile ID 和 Model Driver ID 必须保持开放，不能成为客户端代码白名单。

### 1.1 内置专用 Provider

以下 Provider 应定制实现：

- OpenAI、Google Gemini、Anthropic 等原厂官方 Provider；
- OpenRouter 等影响力大、协议和模型规则具有明显特异性的聚合 Provider；
- 其他需要长期稳定支持、必须进入发布验收矩阵的 Provider。

专用 Provider 在程序中固定实现的是不可声明的执行逻辑：

- 认证算法和 API wire protocol codec；
- discovery 的网络交互、分页、限流和状态机；
- 同步、流式、异步任务及无法声明化的错误处理；
- Provider inventory 的通用合并算法；
- discovery 失败后的 LKGS 行为。

这些逻辑不作为外部 Provider 参数配置暴露。Provider API 升级且确实改变上述执行逻辑时，由专用实现和测试一起升级。

专用 Provider 仍然必须使用本厂商独立的 `.provider.json`，并复用 Model Driver metadata。Provider variant 转换、operation、请求参数差异和能力收窄写入 `.provider.json`；`.provider.json` 不带价格，官方直连 Provider 的比例价基准写在单独的价格项 `pricing/<provider_profile_id>.pricing.json`（§5.5）。已确认的 moving alias 和聚合渠道的 vendor 前缀写进 `.provider.json` 的 `model_driver_overrides`、`model_driver_vendor_prefixes`；配置表达不了的身份特例才由可选 `match_model_driver` 实现，不再配置 origin 变换 DSL。只有统一配置 schema 无法安全表达的个性逻辑才允许留在代码中。

### 1.2 配置型 Provider

复用客户端现有 Protocol Adapter、且不需要专用 discovery、签名认证、动态登录或任务状态机的渠道，应作为配置型 Provider 接入。配置型 Provider 可以是云 catalog 正式发布的独立 Provider Profile，也可以是用户自行添加的 `custom` Provider。典型情况是兼容现有协议的厂商、小型 Provider 或用户自建代理。

自建推理服务和网关（LiteLLM、CLIProxyAPI、LM Studio、Ollama、llama.cpp、vLLM、SGLang、LocalAI、Xinference）作为网关 Profile 发布：Known Provider 的 `ui_hints.category` 是 `gateway`（向导据此分组），默认地址是本机端口，凭据可以不填（`credential.required: false`，§3.0），可以声明 `software_signature` 让添加时的探测认出它（§4）。它们的 Provider Rules 打开 `auto_server_defaults`，认识的模型不写规则就进入用途（[provider_server_defaults.md](provider_server_defaults.md)）。

配置型 Provider 适合处理：

- OpenAI-compatible 等已有协议的兼容服务；
- 模型名增加固定前后缀的代理服务；
- 只支持少量 Model Driver 的小型聚合平台；
- 少量模型需要指定不同 operation；
- Provider 无法查询实时价格时没有价格（unknown）：Provider Rules 不能声明价格，只有官方通过订阅维护的价格项能给出比例价（§5.5）。

正式发布的配置型 Provider 由有效 Known Provider 和 Provider Rules 装配。静态库存仅来自 `static_inventory_models` 或实例明确配置的 discovery snapshot；`models[]` 技术规则和 Model Driver 全量定义均不是上线清单。默认库存随当前有效 catalog 刷新。发现失败的显式 fallback 标为 Degraded，认证和整份响应格式错误必须报告。

`custom` 无厂商特例，统一在全部 Model Driver 精确 ID 集合中匹配。`gpt-5.6-sol` 完全匹配；带命名空间或日期的 ID 可受限包含匹配。未命中或歧义只隔离该模型并列入 unmatched，不生成猜测能力。

## 2. 配置文件原则

Provider 参数配置是官方支持 Provider 的渠道声明层，不是可执行 Provider manifest。每个被系统官方收录的 Provider 厂商都必须有自己的 `.provider.json`。`{}` 专门表示未被官方收录的 `custom` Provider 使用标准协议和标准模型名，不表示官方 Provider 可以省略其配置。

官方 `.provider.json` 打包成 NDN Provider Rules catalog 时，发布工具必须根据文件归属和 manifest 补齐 `format`、`schema_version`、`schema_revision`、`revision_seq`、`provider_profile_id` 等 catalog envelope；AICC 运行时消费的是带完整 envelope 的发布对象。`custom` Provider 的 `{}` 是运行时生成的标准空规则体，不需要伪造一个已经被官方发布的厂商 catalog。

模型参数和 Provider 参数必须按厂商拆分并分目录保存：

- 同一原厂商的全部模型参数集中在一个独立文件中，文件名为 `<原厂商名（小写）>.model.json`，存放在 `models/` 目录，例如 `models/openai.model.json`、`models/anthropic.model.json`；
- Provider 厂商包括原厂和聚合中间商。每个 Provider 厂商的参数集中在一个独立文件中，文件名为 `<厂商名（小写）>.provider.json`，存放在 `providers/` 目录，例如 `providers/openai.provider.json`、`providers/openrouter.provider.json`；
- 厂商名使用稳定的小写 slug。同一厂商不得按模型、API 代际或 Provider Instance 拆成多个同类参数文件；`models/` 与 `providers/` 必须分目录，不能仅依赖 `.model.json` / `.provider.json` 后缀避免命名冲突；
- 以上名称是 AICC 加载后的规范配置文件名。NDN 发布制品可以按发布协议在对象路径或父目录中携带 revision，但不能改变文件内部的厂商归属，也不能把多个厂商合并为一个配置文件。

同一 catalog 身份可能同时存在于 `builtin`、`cloud`、`local`、`system-config` 四个来源。加载器按 `system-config > local > cloud > builtin` 选择最高优先级来源中的整个 JSON 文件，不在来源之间合并任何字段、map、数组、规则或默认值。某个高优先级来源没有该身份时，低优先级文件继续有效；例如 cloud 只提供 OpenAI 文件时，builtin MiniMax 不受影响。最终 catalog snapshot 是这些逐身份获胜文件的并集。

- 纯协议且不随 Provider 渠道变化的固定语义不写入配置；
- 所有字段均可省略；
- `custom` Provider 的空对象 `{}` 必须合法，表示使用已解析 Adapter 的标准协议行为，并按原始模型名搜索全部 Model Driver；
- 实际调用始终使用 Provider discovery 返回的原始 `provider_model_id`；
- 尽量复用当前 Driver metadata 已有字段和规则结构；
- schema 只表达数据差异，不试图声明式实现完整 Provider Adapter。
- Provider 的特殊 dialect 也必须首先尝试用 `.provider.json` 中有界、可校验的规则表达；现有 schema 不足时，优先评审并扩展统一 schema，不能直接把常规差异写入厂商代码。

以下内容由程序固定，不进入配置：

- protocol adapter 的具体实现；
- refresh interval；
- 无匹配时记录 unmatched，不进入库存；
- 多个 Model Driver 同时匹配时拒绝解析；
- discovery 失败策略；
- 配置加载、schema 解析，以及由 NDN `metadata_target_seq` 和 Provider `metadata_applied_seq` 驱动的全局库存收敛机制。

Provider Instance 的名称、凭据、区域和用户自定义 `base_url` 属于实例私有配置，也不进入可云更新的 Provider 参数文件。

### 2.1 协议客户端

AICC 内部是一组协议客户端（代码里叫 Protocol Adapter，ID 是 `protocol_adapter_id`）。一个客户端实现一种 API 类型：一组 endpoint 路径、请求和响应结构、凭据放在哪个头。客户端只注册自己实现的 operation 和 codec，不把其它客户端的 operation 拷进自己名下；组合 Adapter 和 `component_adapter_ids` 已删除。全部客户端的层、协议族、基础客户端、是否对自定义开放、operation 列表和方言的残余差异见 [`protocol_clients.md`](../../src/frame/aicc/protocol_clients.md)，该清单由测试与注册表逐项校验。

**只有两类调整需要发版本：API 类型升级、协议客户端升级**（新增或修改客户端，包括方言；同时修改客户端清单）。其余调整都必须能靠更新配置文件完成，包括内置 Provider 的能力升级：给某家加模型、让它多用一个已有的客户端、改它的模型规则、把协议里的模型名映射到 AICC 标准模型名，都只改 `driver_metadata/*.json`，可以在线下发。模型目录可以在线更新；目录不认识的模型名就是不识别。能用配置表达的差异不得写进客户端代码。

OpenAI、Claude、Google Gemini 必须各自拥有专门实现、独立注册和独立验收的协议族。协议族不是可执行客户端，而是一组可以共用同一个 endpoint 和凭据的客户端；同一厂商的新旧 API 形态使用不同的内部 `protocol_adapter_id`，不能在一个 Adapter 内按 endpoint 能力或 Provider ID 切换。基础协议首先实现并维护官方推荐的新接口；历史接口不要求预先完整实现，只有首个真实 Provider 需要某个历史 API 代际时才增加对应 Adapter。这个 Adapter 属于协议族并可被所有兼容 Provider 复用，不属于首个触发需求的派生 Provider，也不能在后续 Provider 中重复实现。

标准客户端分两种口径，分开实现：官方口径按 API 所属平台的官方文档严格实现；生态口径按兼容厂商和本地推理的通行约定实现，ID 以 `legacy-` 开头（`legacy-openai-chat-completions`、`legacy-claude-messages`），`base_adapter_id` 指向官方口径的客户端，只覆盖差异。各家在生态约定之内的差别（带哪些扩展参数、去掉哪个字段）用 Provider Rules 的 `provider_options`、`request_rules`、`variants` 表达，不进客户端代码。

生态口径客户端和方言客户端都是派生客户端。方言是声明式配置和生态口径都无法表达时的最后手段，不是承载厂商参数表的默认位置，残余差异必须写进客户端清单：

```text
derived protocol_adapter_id
  -> base_adapter_id
  -> override/extend auth, endpoint, discovery or selected operations
  -> delegate unchanged wire behavior to the base adapter
```

“子类”只约束语义和依赖方向，实现可以采用继承、组合、委托或共享无状态协议组件。必须满足：

- 派生 Adapter 使用独立 `protocol_adapter_id`，不能冒充基础 Adapter；
- 派生 Adapter 与基础 Adapter 属于同一个 `protocol_family_id`，注册表拒绝跨协议族派生；
- 依赖从派生 Adapter 指向基础 Adapter，基础 Adapter 不引用派生 Adapter；
- 基础 Adapter 不读取派生 Provider 的配置字段，不按 Provider ID 分支；
- 派生 Adapter 只覆盖差异点，未覆盖行为保持基础协议语义；
- 删除派生 Adapter、Profile、Rules 和测试后，基础 Adapter 的代码、schema 和行为不变。

当前注册的客户端及其 `protocol_family_id`、`base_adapter_id` 以 [`protocol_clients.md`](../../src/frame/aicc/protocol_clients.md) 为准，本文不另抄一份。

新接口 Adapter 与兼容 Adapter 是平级实现。兼容 Adapter 不继承新接口 Adapter，也不通过调用新接口失败后回退旧接口。两者只允许复用低层、无状态且协议中立的组件，例如 HTTP transport、SSE framing、通用 JSON/错误工具和 AICC normalized IR；endpoint path、request schema、response event、错误映射和能力声明保持各自内聚。

同一个历史 API 代际只实现一份共享 Adapter。Provider 没有额外差异时，Known Provider 或自定义实例直接引用这个 Adapter ID。确有渠道差异时，先用 `.provider.json` 的 operation、provider options、request rules、能力收窄及其它受限声明表达；只有不同 wire envelope、流事件状态机、签名/动态认证算法、任务生命周期或无法声明化的错误语义，才建立独立派生 Adapter，并用 `base_adapter_id` 指向共享历史 Adapter。多个派生 Adapter 可以引用同一个历史 Adapter，各自只实现剩余的最小逻辑差异，不复制历史 wire protocol，也不在代码中保存可由 Provider Rules 表达的参数表。

每个 Provider 实例有一个客户端集合，第一个是默认客户端：

- **Known Provider**：`protocol_adapter_id` 是默认客户端；可选的有序列表 `extra_protocol_adapters` 声明这家还用到的客户端，每项是 `{id, base_url?, credential?}`（凭据见 §3.0）。`base_url` 是这个客户端的 base 模板：`{base}` 是实例的 base，`{origin}` 是它的协议加主机，写绝对地址表示另一台主机；默认客户端的模板写在 `protocol_adapter_base_url`。没写模板时用客户端描述自己的 `default_base_url`（Claude 两个客户端是 `{base}`，并保留“base 以 `/v1` 结尾时不再补”的行为）。实例的客户端集合只从 catalog 来，settings 里的 `protocol_adapter_id` 对 Known Provider 不读取，管理接口也不要求提交。让一家 Provider 多用一个已有的客户端，只改 Known Provider 和它的 Provider Rules。
- **自定义实例**：settings 里的 `protocol_adapters` 是有序的 `[{id, base_url?, credential?}]`，第一项是默认客户端，客户端集合就是这份列表，不按协议族补齐。列表非空、不重复，每项必须是对自定义开放的客户端（客户端描述的 `custom_provider_selectable`，见 `protocol_clients.md`），可以跨协议族。`base_url` 模板同上；`credential` 是这一项发送密钥的方式（`bearer` 或带 `header_name` 的 `named_header`），没写时用客户端自己声明的凭据。列表在添加时由用户确认（§4），之后不能改，要换客户端就删除实例再添加；`provider.update` 不接受客户端字段。
- Known Provider 的 Provider Rules 引用的客户端必须在它的集合内，每个限定绑定必须在注册表里存在，否则 catalog 装配失败。自定义实例的规则指向集合外的客户端时，只滤除该能力项（`unregistered_binding`）。

Provider Profile/Rules 必须在路由前得到一个确定的客户端和 operation。内置 Provider 的选择由 Known Provider catalog 和 `.provider.json` 固定；`custom` 实例的客户端列表由用户在添加时确认。OpenAI Responses、官方口径和生态口径的 Chat Completions 是独立的客户端。探测只在添加时由 `provider.probe` 做（§4），`provider.validate` 和运行时都不探测；运行时只使用已固化的客户端集合，不在一次调用中切换新旧 Adapter，也不回退。

实例没有 Provider Rules 时，inventory 先按 discovery 的 `remote_methods` 和 binding 的 `default_priority` 在实例的客户端集合里选择 operation（§5.2）。若仍有多个候选，且实例的默认客户端与该协议族 Known Provider 的默认客户端完全一致，则按 `origin_model_id` 查询其 Provider Rules，用 `operations` 中属于当前候选集的映射消除歧义。例如 OpenAI 协议下 GPT 的图像能力使用 `responses.create`，独立图像模型使用 `images.generate` / `images.edit`；没有有效映射时仍报告歧义。

相同条件下，LLM 的思考强度预设也使用该默认 Provider Rules 中明确匹配模型的 variant 映射。inventory 只注册模型声明支持、且未被 discovery 禁用的预设；请求转换复用同一映射，将 `reasoning-medium` 等内部 variant 转为协议参数，远端 `model` 仍使用原始 `provider_model_id`。显式 Provider Rules 优先，缺少映射的预设仍不可用，不静默改换强度。默认映射不继承官方价格、普通参数改写、非 LLM variant、能力限制或准入规则。

一个 Provider 用到多种 wire 协议时，在 Known Provider 里声明多个客户端，再由模型规则逐模型、逐 API 类型指向客户端（§5.2），不再注册把别的客户端 operation 拷进来的组合 Adapter。例如 MiniMax 的默认客户端是 `legacy-claude-messages`，图片、语音、音乐和视频走 extra 客户端 `minimax-media`；OpenRouter 同一个模型的 LLM 走默认的 `openrouter-responses`，图片走 `openrouter-native/images.generate`，向量走 `openai-embeddings/embeddings.create`。库存和模型注册表里的 `operations` 一律存 `<protocol_adapter_id>/<operation_id>` 限定形式，选路结果和 lowering 的 `protocol_adapter_id` 是本次请求实际选中的客户端。一次路由仍在调用前得到唯一的 `客户端 + operation + codec`，不会运行时试探或静默切换。

### 2.1.1 可执行绑定表的事实源

完整的 `provider × 客户端 × api_type × operation` 关系见
[`provider_operation_bindings.md`](../../src/frame/aicc/provider_operation_bindings.md)，客户端一列是实际选中的客户端。
运行时通过 `protocol_adapter.list` 返回当前注册的 Adapter、operation、API type 和执行模式；
Provider Rules 再给出每个模型的 operation 选择。`call::tests::every_builtin_provider_operation_has_a_golden_lowering_binding`
从这两份事实源生成、去重并校验全部内置绑定及文档（当前 132 条）。因此新增或删除绑定必须修改
metadata/Adapter，并同步更新由测试强制校验的绑定文档。

### 2.2 SN Provider 的认证

SN 基于 LiteLLM，用 OpenAI 族的标准客户端接入，没有专用协议客户端：默认客户端是 `openai-responses`，extra 是 `openai-chat-completions`、`openai-embeddings`、`openai-images`、`openai-audio`、`openai-videos`。SN 特有的动态登录和模型发现是 Provider 行为，分别由 Known Provider 的 `dynamic_login_behavior_id: "sn"` 和 `discovery_behavior_id: "sn-models"` 选择，不属于协议客户端。

SN Provider 支持两种显式且互斥的认证模式：

```json
{
  "auth": {
    "mode": "api_key",
    "credential_ref": "system-config://secrets/aicc/sn-main"
  }
}
```

```json
{
  "auth": {
    "mode": "dynamic_login",
    "login_profile": "device_jwt",
    "login_endpoint": "https://sn.example/api/user/login_by_device_token"
  }
}
```

- `api_key` 模式与 OpenAI Bearer API Key 方式一致。
- `dynamic_login` 模式由 SN 动态登录行为在运行时登录、缓存并按过期时间刷新 token，再把已解析的 Bearer credential 交给 OpenAI 客户端。
- 动态 token 不进入 Provider catalog、inventory、trace、日志或持久 metadata；并发刷新需要合并，认证失败只按 SN 认证错误返回。
- OpenAI 基础 Adapter 只消费已解析的认证材料，不知道 token 来自静态 API Key 还是 SN 登录。
- 不允许把动态登录作为 OpenAI Adapter 的可选分支；这保证 SN 将来采用独立协议时可以干净拆除。

GLM JWT 使用同一个 `api_key` 模式并显式选择 typed credential variant：

```json
{
  "auth": {
    "mode": "api_key",
    "credential_ref": "system-config://secrets/aicc/glm-main",
    "credential_kind": "glm_jwt"
  }
}
```

其他内置厂商需要不可声明的认证或发现时，同样以 behavior ID 声明 Provider 行为；确需派生客户端时，必须有独立 ID、明确差异面和基础/派生两层验收（§2.1）。

## 3. Model Driver 与 Provider 配置边界

### 3.0 Known Provider typed configuration

Known Provider catalog schema v1 是 Provider Profile 默认静态配置的唯一 metadata 来源。每项必须直接包含 typed `credential`、`connection` 与 `discovery_behavior_id`，可按需声明 `dynamic_login_behavior_id`、`connection_behavior_id`，不得从 `ui_hints` 推断。`CatalogSnapshot::resolve_provider_configuration()` 同时解析 Known Provider 和其 `provider_rules_id`，校验 Rules 存在且 identity 一致后，返回默认配置与稳定 behavior IDs。

`schema_revision: 2` 起，Known Provider 还可以声明客户端集合与命名空间（§2.1）：

- `protocol_adapter_id` 是默认客户端；`extra_protocol_adapters` 是有序的 `[{id, credential?}]`，ID 必须已注册、不重复、不等于默认客户端。
- 实例只有一份密钥，按本次请求选中的客户端决定怎么放进请求：实例显式选了 `credential_kind` 时，所有客户端都按它（取自 `credential` / `credential_variants`）；否则默认客户端用 `credential`，extra 客户端用该项的 `credential`，没写时用客户端自己声明的凭据（`AdapterDescriptor.credential`）。自定义实例的每个客户端用列表项的 `credential`，没写时用客户端自己声明的凭据。
- Provider 自己的 `credential` 可以写 `required: false`（只有它可以，variants 和 extra 不行）：实例可以不带凭据，这时不发送鉴权头，用于不设密钥的本机推理服务。自定义实例的凭据总是可选。
- 可选 `state_namespace` 是这家 Provider 的 provider state 命名空间：客户端按所属协议族的命名空间写 provider state，执行层把它改写成声明的值；不声明时保持客户端自己的命名空间。它取代了原来各方言客户端各自改写命名空间的代码。

行为 registry 以稳定 behavior ID 注册 discovery、动态登录或其它不可声明执行行为，不是 Provider Profile 白名单。Known Provider 必须在 metadata 中选择已注册 discovery behavior。通用发现是 `standard-models`，按实例默认客户端的协议族选择：OpenAI 族 `{base}/models`，Claude 族 `/v1/models`（官方口径发 `anthropic-version`，生态口径不发），Gemini 族 `models`；任意新 Profile 都可复用。另外只有 `catalog-only`（不联网，库存来自规则）、`volcengine-ark-models`（标准列表加方舟的 `status`）、`openrouter-models`（OpenRouter 目录协议）、`sn-models`（SN 的信封）、`aicc-models`（另一个 Zone 的 AICC），以及网关用的 `litellm-model-info`、`lmstudio-models`、`ollama-tags`（各自读什么见 `protocol_clients.md`）。发现不从模型列表读取模型事实，模型事实只从 Model Driver 读；方舟的 `status` 是渠道当前的可用状态，保留。refresh 时从当前 Provider Rules 的 `static_inventory_models` 重建显式 default inventory。任何未知或冲突 behavior 均拒绝装配，不允许读取 `ui_hints`、按 Provider ID 猜测或静默 first-match。

可选 credential 由 typed `credential_variants[]` 声明，实例在 `auth.mode=api_key` 时用 `credential_kind` 显式选择；省略则使用 `credential` 默认值。区域入口由 typed `connection.region_base_urls` 声明，只有实例未显式提供 `base_url` 时才按解析后的 region 选择；管理 UI 选择某个接入点时应直接把该映射 URL 写入实例 `base_url`，从而使 Review、验证和实际调用看到同一个地址。`region` 表示 API 接入点及其渠道计价维度，`instance_rules.policy_region` 表示居住地/账号地区及模型访问政策，两者不得混用。GLM 的 `glm_jwt` 和 GLM/MiniMax 的区域入口均通过这两个 typed 字段进入 production registry。SN 的 `device_jwt` 是 SN 登录实现支持的稳定行为 ID，由显式 `auth.login_profile` 选择和校验，不从可选的 `ui_hints` 推断。

`ui_hints.category` 决定向导里的分组：`gateway` 归入“自建与网关”，不写归入“云服务商”；`ui_hints.description` 是卡片上的一句说明。`software_signature` 是 `{url, json_pointer}`：对 `url`（客户端 base 模板）发一个 GET，JSON 应答在 `json_pointer` 处有值，就认为端点是这个软件；只有 `provider.probe` 读它。

本 Zone 的 SN（包括旧的 `sn` 配置）统一链接到桌面的 `/app/my-sn-account`。其他服务商的 `ui_hints.balance_url` 是这个服务商查看余额（通常也是充值入口）的页面，只用于展示：AICC 发现某个实例的账户余额耗尽时，把它作为系统通知的链接发给 Zone owner。值是 URL 模板（`{origin}` 是实例 base URL 的 scheme 加 host，`{base}` 是实例 base URL），或按实例 `region` 取值的对象（`default` 给其它区域）；展开后不是 http(s) URL 的不用。不写就没有链接，通知让用户去服务商网站查看。

`ui_hints.setup_group` 可以把同一服务商的多个 Provider Profile 合并成一个向导入口。每个成员声明相同的 `id`/`display_name`，以及自身的 `account_type`、`account_type_label` 和唯一默认项 `default=true`。该字段仅影响展示；运行时 identity、discovery、库存、连接配置和 Provider Rules 始终来自用户最终选择的 profile。

### 3.1 Model Driver metadata 管理

Model Driver v2 声明精确模型 ID、API/能力、LLM 规格和 supported_efforts。版本由官方 ID 的数值元组独立排序；无价格、参数模板或可用性。有限 pattern 在编译时展开为精确 ID，通配模型成员关系被拒绝。

### 3.2 Provider Rules 管理

| 字段 | 职责 |
| --- | --- |
| `static_inventory_models` | 明确的渠道库存，不从技术/价格规则推导 |
| `model_driver_overrides` | 聚合渠道稳定物理 ID 到精确 `<model_driver_id>/<model_id>` 的映射；不改写实际调用 ID。渠道发布的浮动别名（如 TypeSafe 的 `jev-latest`）也写在这里 |
| `model_driver_vendor_prefixes` | `schema_revision: 2`。声明后，`<vendor>/<model>` 形式的 ID 在该 vendor 对应的 Model Driver 里匹配（未列出的 vendor 用同名 Driver），例如 OpenRouter 的 `anthropic` 对 `claude` |
| `supplemental_inventory_api_types` | 动态查询未覆盖、允许静态补充的 API 集合 |
| `models` / `patterns` | 客户端与 operation、参数、排除、能力收窄 |
| `variants` | 渠道可准确执行的参数映射，与 Model Driver supported_efforts 求交 |
| `reported_cost` | 自报实际费用的 currency 和 `total_request_cost` 语义；它不是价格，只声明 Provider 报来的费用是什么币种 |
| `auto_server_defaults` | `schema_revision: 3`。认识的、有 LLM 规格且没有渠道预设的基础模型以端点默认自动进入用途，见 [provider_server_defaults.md](provider_server_defaults.md) |

Provider Rules 没有任何价格字段：`model_pricing` 已删除，写了会因 `deny_unknown_fields` 被拒（内置文件、本机覆盖和实例规则体都一样）。价格来源见 [provider_pricing_sources.md](provider_pricing_sources.md)。

native 使用 base；其他预设为 `reasoning-{effort}`，包括 minimal 和 thinking。模型侧不再重复定义 variants。非法 exact/cached 预设被拒绝；无映射的合法 effort 进入 unavailable_presets。调用参数不能覆盖已选定预设。

模型支持哪些思考强度由 Model Driver 的 `supported_efforts` 决定；相同协议参数映射不应在 Provider Rules 中重复维护模型支持名单。SN 的 OpenAI、GLM、Kimi、Qwen 模型使用 Responses 参数映射，再与模型声明的强度及 discovery 限制求交：档位预设使用同名 `reasoning.effort`，GLM/Qwen 的 `thinking` 使用 `reasoning.enabled=true`，不能将 `thinking` 作为 effort 字符串。新模型只需更新 Model Driver 并被 SN 发现即可关联已有强度映射；API Token 与设备登录使用相同规则，不影响思考强度。

SN 的 GLM/Kimi/Qwen 转发配置见 [sn-business release 配置](https://github.com/buckyos/sn-business/blob/main/CD/cluster_config/release/apps.ts)，其 reasoning 参数契约见 [OpenRouter Responses OpenAPI](https://openrouter.ai/openapi.json) 的 `ReasoningConfig`。

LLM 通过 `规格 -> 家族预设 -> exact model` 动态挂载，原始 `logical_mounts` 为空不代表缺少 driver。排查任务无候选时先检查 Provider inventory 的 `unmatched_models` 与 `unavailable_presets`，再核对 `models.list` 的 `catalog`、`directory` 和 `routing.preview`。模型已匹配但预设报告 `missing_channel_mapping` 时，应补渠道协议映射，不能手工把 base model 塞进 `llm.chat` / `llm.code` / `llm.plan` 绕过规格。

### 3.3 fal 的临时模型归属

当前 `fal-ai/esrgan`、`fal-ai/imageutils/rembg`、`fal-ai/deepfilternet3` 和 `fal-ai/video-upscaler` 尚无对应原厂 Provider 接入，暂时统一归属 `fal` Model Driver。其它配置随 fal 官方事实调整。

### 3.4 无模型发现接口的渠道与库存白名单

部分渠道只提供推理端点，没有 `/models` 之类的发现接口（例如火山引擎豆包语音的 `openspeech.bytedance.com`）。这类 Profile 必须用 `discovery_behavior_id: catalog-only` 声明，并把渠道确实支持的模型显式写进 `static_inventory_models`，同时用 `supplemental_inventory_api_types` 声明允许静态补充的 API 集合（如 `audio.tts`、`audio.asr`）。库存因此完全来自元数据，不从 Model Driver 全量定义推导。

该模式下无法探测账号实际开通了哪些模型，所以 Known Provider 用 `ui_hints.selectable_inventory_models` 把候选清单交给 UI —— 有序的 `[{"id","label"}]` 数组。管理 UI 据此让用户勾选，默认全选；用户的选择按实例持久化为 `instance_rules.enabled_inventory_models`。二者关系是：**Provider Rules 声明"渠道能提供什么"，实例规则声明"这个账号开通了什么"**。

同一实例凭据是单数的，所以不同的鉴权体系（如 ARK API key 与豆包语音控制台签发的 key）必须拆成不同 Profile 而不是同一 Profile 的不同模型。豆包因此有 `doubao`（标准 ARK）、`doubao-speech`（语音，`audio.tts`/`audio.asr`）、`doubao-agent-plan` 三个 Profile，共用同一个 setup group；`doubao` 与 `doubao-agent-plan` 的默认客户端是 `openai-responses`（extra 为 `doubao-media`、`doubao-speech`），`doubao-speech` 的默认客户端是 `doubao-speech`。

### 3.5 格式变更与兼容版本

Model Driver、Provider Rules、价格项、Known Provider 和逻辑树随配置订阅发布，同一条流要同时被几个版本的 AICC 读。改这些文件的格式或改它们的校验代码时，按 [config_feed.md §8.7、§13](../arch/config_feed.md#87-发布前的兼容检查) 守住两个方向：

- **旧客户端能接受新配置。** 发布的每份候选要通过该兼容版本的基线检查器（`driver_metadata/feed.checker.json` 钉住的 `aicc` 二进制）。提高 `schema_revision`、加基线不认识的字段、换已有 kind 的 `schema_version`，基线都会拒收或丢项，不能发到这个兼容版本的流上。
- **新客户端能接受已发布配置。** 当前 AICC 必须继续接受它所订阅的兼容版本已经发布的配置。收紧校验规则（把原来允许的写法变成错误）即使没改任何 metadata 文件也会被拦住。

两条都由 `src/tools/feed_compat_gate.py` 检查，`dev-tests.yml` 在 `cargo test` 之后运行它；本机在 `src/` 下运行 `python3 tools/feed_compat_gate.py`。

新二进制可以先认识新字段（放宽校验、提高 `*_SUPPORTED_SCHEMA_REVISION`），但官方配置在这个兼容版本内不能用上它们。一个改动无法同时通过两个方向时，要么改成兼容的做法（新增 kind、可选且旧客户端已接受的位置，例如 `ui_hints` 里的键），要么提高兼容版本：把 `driver_metadata/feed.layout.json` 的 `compat_version` 加 1，旧版本的内容冻结到 `driver_metadata_compat/v<N>/` 继续维护一段时间，步骤和维护期见 config_feed.md §13.3、§13.4。提高兼容版本意味着多维护一条发布流，只有现有版本确实容纳不了所需的变化时才做。

## 4. Custom Provider 的最小规则

省略厂商规则时仍可使用通用身份匹配。人工修正使用实例：

```json
{"instance_rules":{"model_driver_overrides":{"stable/gpt-5-6":"openai/gpt-5.6"},"exclude_models":[]}}
```

目标必须是存在的精确 `driver/model_id`。无效 override 是终止失败，不继续通用匹配。实例和 Provider 主动排除不算 unmatched。

`enabled_inventory_models` 是同一实例规则里的静态库存白名单：省略表示发布 Provider 声明的全部 `static_inventory_models`（默认，向后兼容），显式给出集合时只发布该子集，空集合表示暂不发布任何静态模型。它只作用于 `static_inventory_models`；discovery 实际返回的模型永不被它过滤，也不会被它复活。典型用法见 §3.4：

```json
{"instance_rules":{"policy_region":"cn","exclude_models":[],"enabled_inventory_models":["doubao-seed-tts-2.0"]}}
```

自定义实例的客户端列表（§2.1）在添加时确认，有两种得到方式，结果相同：

- **探测**（默认）：`provider.probe` 拿用户填的 base 和可选密钥，只发不产生费用的请求。base 路径为空时再试 `{origin}/v1`；按网关 Profile 的 `software_signature` 识别软件，认出来时提示改用该 Profile；按协议族列模型（OpenAI 族 `{base}/models` 发 Bearer，Claude 族 `{origin}/v1/models` 发 `x-api-key`，Gemini 族 `{origin}/v1beta/models` 发 `x-goog-api-key`）；再对每个声明了 `probe` 的客户端 POST 空 JSON：404/405 记为不存在，400/415/422 记为存在，401/403 记为凭据被拒，超时和 5xx 记为未知。非 Bearer 的凭据被拒时用 Bearer 再试一次，接受的写法记进该项的 `credential`。存在的客户端按 `protocol_clients.md` 的偏好顺序预选，派生客户端存在时不再选它的官方客户端；未知和被拒的标为“需要确认”。每个请求 5 秒、整次 30 秒封顶，超时报错并提示改用高级模式。探测结果不保存，实例创建后不再探测，刷新模型也不重跑。
- **高级模式**：用户直接列出客户端，每项可写 base 模板和凭据形式；端点没有模型列表时可以手填模型名，作为实例的 `discovery` 快照保存。

客户端列表之外的规则照常：没有渠道规则时用内置 `custom` 规则（`auto_server_defaults` 打开，`remove_features: ["web_search"]`），可以在实例规则或渠道预设里覆盖。

## 5. 模型规则

`models` 和 `patterns` 使用 [match_rule.md](match_rule.md) 定义的统一 `MatchRule`。简单规则只写字符串 wildcard；只有同时约束多个维度时才使用对象。exact `models` 优先；未命中 exact 时，`patterns` 按数组顺序使用第一条匹配规则。

专用 Provider 与配置型 Provider 都复用现有模型规则和 resolver，也都从各自独立的 `.provider.json` 加载 Provider model rules。两者的区别只在于专用 Provider 可以注册配置无法表达的执行逻辑，而不是拥有代码内的第二份规则真相源。调用前可以产生临时的 resolved provider call，但它不是新的配置或真相源。

完整的可选配置项如下：

| 配置项 | 默认值 | 用途 | 来源 |
| --- | --- | --- | --- |
| `id` | 无 | `models` 中精确匹配模型；内部归一化为单维 `MatchRule` | 复用现有字段 |
| `match` | 无 | `patterns` 中的 `MatchRule`；通常直接写 wildcard 字符串 | 统一字段 |
| `exclude` | `false` | 从当前 Provider inventory 排除模型 | 从 Model Driver metadata 移入 |
| `protocol_adapter_id` | 实例默认客户端 | 本模型裸写的 `operations` 和未映射 API 类型优先使用的客户端，必须在 Provider 的客户端集合内；`schema_revision: 2` | 新增 |
| `operations` | `{}` | method/api_type 到 operation 的映射；值可裸写 `<operation_id>`，或写成 `<protocol_adapter_id>/<operation_id>` 指定客户端（限定写法需要 `schema_revision: 2`） | 新增 |
| `provider_options` | `{}` | 调用该模型时附加的 Provider 参数 | 从 Model Driver metadata 移入 |
| `canonical_fields` | `{}` | 以 Rust converter 和失败策略覆盖 Model Driver 的 canonical 字段映射 | 新增 |
| `request_rules` | `[]` | 请求默认值、条件改写和不兼容参数删除 | 新增 |
| `remove_api_types` | `[]` | 删除当前 Provider 无法提供的 API type | 新增 |
| `remove_features` | `[]` | 删除当前 Provider 无法提供的 feature | 新增 |
| `capability_limits` | `{}` | 对已有数值容量取 min；不新增能力 | 新增 |
| `video_generation` | 无 | 渠道 + adapter 真实支持的视频生成合同，替换 Model Driver 的 `capabilities.video_generation`，见 [video_generation.md](video_generation.md) §4 | 新增 |
| `estimated_latency_ms` | 无 | 渠道默认延迟估计 | 从 Model Driver metadata 移入 |
| `latency_class` | 无 | 渠道延迟分类 | 从 Model Driver metadata 移入 |
| `cost_class` | 无 | 渠道成本分类 | 从 Model Driver metadata 移入 |

未配置的字段不覆盖 adapter 默认值。示例：

```json
{
  "match": "vendor/veo-3.1-*",
  "operations": {
    "video.generate": "videos.create"
  },
  "request_rules": [
    {
      "defaults": {
        "quality": "standard"
      }
    }
  ],
  "remove_api_types": [],
  "remove_features": [],
  "provider_options": {}
}
```

### 5.1 匹配对象

Provider model rule 的字符串 `match` 默认匹配 `provider_model_id`。需要改用原厂模型身份或联合其它维度时才展开为对象，例如：

```json
{
  "match": {
    "origin_model_id": "gpt-5-*",
    "api_type": "llm"
  }
}
```

允许的模型身份维度包括：

- `provider_model_id`：默认值，用于渠道命名、排除和 operation 规则；
- `origin_model_id`：用于模型被 Provider 重命名后仍需应用的模型级 wire 参数。

使用 `origin_model_id` 时，Model Driver 必须已经唯一匹配成功。配置规则不能修改实际调用使用的 `provider_model_id`。

### 5.2 Operation

`operations` 的 key 可以是 AICC method 或 api_type，值是一个绑定（客户端 + operation）。解析优先级固定为：

```text
method exact key > api_type key > 实例客户端集合里的默认 operation
```

值写成 `<protocol_adapter_id>/<operation_id>` 时使用它指定的客户端；裸写时属于规则级 `protocol_adapter_id`，规则没写时属于实例的默认客户端。`/` 不在两种 ID 的合法字符里。下文把规则级客户端（没有时是实例默认客户端）称为该模型的主客户端。建库存和 lowering 用同一个解析函数，选路直接使用库存里已解析的限定绑定；lowering 按规则重新解析的结果与选路不一致时报 `RouteOperationMismatch`。

「默认 operation」不是该 api_type 的唯一绑定：一个 Provider 常用多个 operation 支持同一个 api_type
（例如 Gemini 的 `interactions.create` 与 `gemini-generate-content` 的 `models.predictLongRunning` 都能产出视频）。
没有任何映射命中时，在实例客户端集合的全部绑定里按各自声明的默认优先级 `default_priority` 收窄候选：

- 有 discovery 的 `remote_methods` 时，先只保留其中列出的 operation。
- 取最高的正分，跨客户端比较；最高分并列时，规则没指定客户端的模型先保留与模型原厂协议族（Model Driver 的 `protocol_family_id`，目前只有 `openai`、`claude`、`gemini` 三家填写）相同的客户端，再只保留主客户端的绑定。例如同时有 `openai-chat-completions` 和 `claude-messages` 的自定义实例，Claude 模型的 `llm` 落到 `claude-messages`，其它模型落到默认客户端。例如自定义 OpenAI 实例的默认客户端是
  `openai-responses` 时，`image.txt2img` 选 `openai-images/images.generate`（100），不选 `responses.create`（1）；
  `llm` 在 `responses.create` 与两个 Chat Completions 客户端之间同为 1 分，选主客户端的 `responses.create`。
- `0` 表示该绑定一般只能被显式选中：只有所有候选都是 0 分时，主客户端上唯一的 0 分绑定才会被选中，
  其它客户端的 0 分绑定从不作为默认。例如 `openai-chat-completions` 的 `audio.asr` 是 0 分，SN 规则
  显式写 `openai-chat-completions/chat.completions.create` 才会用它做 ASR。
- 仍然并列时，实例没有 Provider Rules 而使用协议族默认 Rules（§2.1）的，用其中的映射消除歧义；否则库存只滤除这一项能力
  （`filtered_capabilities` 的 `reason: "ambiguous_binding"`，带上候选），实例不因此失败；要用它就在规则里显式写 operation，不做猜测。
- 内置 Gemini 的取值是 `interactions.background`（30）> `models.predictLongRunning`（20）>
  `interactions.create`（10），前两者分属 `gemini-interactions` 与 `gemini-generate-content`。因此 Gemini
  官方 Provider 的视频在规则没写映射时落到 `gemini-generate-content/models.predictLongRunning`。

指定客户端的写法，例如 OpenRouter 同一个模型的 LLM 走默认客户端，图片和向量走另外两个客户端：

```json
{
  "operations": {
    "llm": "responses.create",
    "image.txt2img": "openrouter-native/images.generate",
    "embedding.text": "openai-embeddings/embeddings.create"
  }
}
```

例如 video 下不同 method 分别选择接口：

```json
{
  "operations": {
    "video.generate": "videos.create",
    "video.edit": "interactions.create"
  }
}
```

`model_driver` 不属于 Provider 模型规则。它是 Model Driver 唯一匹配后的解析结果；Provider 不限定 driver 白名单；可选 matcher 返回 Matched / NotHandled / Failed，成功目标仍须精确校验。

operation 是现有 adapter 已实现的符号名称，不是任意 URL。adapter 自己知道 operation 使用的 endpoint、请求结构和异步流程。

### 5.3 Canonical field mapping

`canonical_fields` 的 key 是 typed request 中的非空 JSON Pointer，value 是映射策略。
`converter` 是 AICC 代码中固定实现的转换函数名；`fallback` 统一控制 canonical 字段
不存在，或字段存在但 converter 无法转换时的行为：

```json
{
  "canonical_fields": {
    "/voice": {
      "converter": "gemini_tts_voice_v1",
      "fallback": { "action": "default", "value": {} }
    }
  }
}
```

`fallback.action` 可为 `reject`、`omit` 或 `default`；`default`
必须提供 canonical `value`，catalog 加载时会用同一个 converter 验证该值。converter
是纯 Rust 函数，只负责值域转换及 exact/fuzzy 质量，不内置缺失、默认或失败策略。
metadata 不携带映射表、脚本或任意表达式。函数名是受 serde 校验的协议枚举，未知名称、
无法转换的默认值都会使 catalog 加载失败。`strict=true` 的显式要求失败时总是
reject，不执行 fallback；是否允许 fuzzy 由同一个 requirement 的 `allow_fuzzy`
决定。`strict` 默认值为 `false`。Typed TTS 当前自动构造非严格 requirement；
`VoiceSpec` 本身不携带匹配策略。

converter 按厂商对字段语义的演进命名，不包含首次采用该规则的模型名；模型规则只负责选择
对应版本。例如 OpenAI TTS voice v1 表示预置 voice ID，v2 在此基础上增加 instructions
语义。当前 converter 名称为：`passthrough`、`prompt`、`openai_tts_voice_v1`、
`openai_tts_voice_v2`、`gemini_tts_voice_v1`、
`minimax_tts_voice_v1`。Provider 对同一 pointer 的整个策略对象完整覆盖 Model Driver
默认策略。转换及策略结果的匹配质量仍按 exact → fuzzy → default → prompt 排序；严格
要求不能落到 default、omit 或 prompt。完成 canonical 映射后才执行 `request_rules`。

### 5.4 Request rules

`request_rules` 是有序列表。每条规则只有四个字段：

- `when`：可选条件；省略表示无条件执行；
- `defaults`：只填充尚未出现的字段；
- `set`：覆盖已有字段；
- `remove`：删除不兼容字段，使用 JSON Pointer。

`when` 使用统一 `MatchRule` 的多维对象形式，维度名是 normalized option 的 JSON Pointer；多个字段固定为 AND，数组值为 OR。简单等值条件直接写 `{ "/quality": "high" }`，不再使用 `path/op/value` 谓词对象，也不支持脚本、任意表达式或自定义函数。

以下规则可以替代 GPT nano 默认参数和 GPT/Codex sampling 参数特判：

```json
{
  "match": {
    "origin_model_id": "gpt-5-nano*"
  },
  "request_rules": [
    {
      "defaults": {
        "reasoning": {
          "effort": "minimal"
        },
        "text": {
          "verbosity": "low"
        }
      }
    },
    {
      "when": {
        "/reasoning/effort": {
          "not": "none"
        }
      },
      "remove": [
        "/temperature",
        "/top_p",
        "/logprobs",
        "/top_logprobs"
      ]
    }
  ]
}
```

条件基于 AICC 已归一化、准备交给 adapter 的 options，而不是直接查询任意原始 JSON。规则执行顺序固定为：Provider defaults、用户显式参数、条件 `set/remove`；因此用户参数通常覆盖默认值，但不能恢复 Provider 明确禁止的字段。

### 5.5 价格

Provider Rules 不带价格。Provider 的价格只来自 discovery 的实时价，或者“Model Driver 相对价格 × 这个 Provider 价格项里的基准值”算出的比例价（[provider_pricing_sources.md](provider_pricing_sources.md)）。

**价格项**是单独的一种 catalog（kind `provider_pricing`，文件 `pricing/<provider_profile_id>.pricing.json`，format `buckyos.aicc.provider-pricing-catalog`），只通过配置订阅到达，从不预装：

```json
{
  "format": "buckyos.aicc.provider-pricing-catalog",
  "schema_version": 1,
  "provider_profile_id": "minimax",
  "pricing_basis": [
    {"model_driver": "minimax", "group": "token", "base_urls": ["https://api.minimax.io/anthropic"],
     "values": {"USD": 0.15},
     "source_url": "https://platform.minimax.io/docs/guides/pricing-paygo", "verified_at": "2026-11-16"},
    {"model_driver": "minimax", "group": "token", "base_urls": ["https://api.minimax.cn/anthropic"],
     "values": {"CNY": 1.0},
     "source_url": "https://platform.minimaxi.com/docs/guides/pricing-paygo", "verified_at": "2026-11-16"}
  ]
}
```

| 字段 | 约束 |
| --- | --- |
| `provider_profile_id` | 价格项的 id，对应 Known Provider 的 Provider Profile；custom Provider 没有价格项 |
| `pricing_basis[].model_driver` / `group` | 必须是已有 Model Driver 和它的价格组（[driver_metadata_schema.md](driver_metadata_schema.md#价格组与相对价格2026-11-29)） |
| `pricing_basis[].base_urls` | 必填、非空。**价格属于 Provider 的 URL，不属于 Provider**：同一个 Provider，不同的 URL（另一个地区、代理、`/plan/` 套餐端点）价格就可能不同，所以每条基准都写明它是哪些官方 URL 的价格。实例的每一个端点（Base URL 和各 operation 的 Base URL）都必须在列表里，基准才适用；指向代理或其它地址的同一 Provider 实例没有价格。比较时协议、主机（不分大小写）、端口、路径都要相同，末尾的 `/` 不计；只有主机的第一段可以写 `*`，对应 Known Provider 里 `{workspace}` 这样的主机名（例如 `https://*.eu-central-1.maas.aliyuncs.com/compatible-mode/v1`）。只能写 https，不带凭据、查询串和片段。URL 必须是这个 Provider 的 Known Provider 声明过的地址（`cargo test` 检查） |
| `pricing_basis[].values` | 这个组的 1.0 在各币种下值多少钱；三位大写货币代码，有限非负。不要求符合汇率。不允许 `CREDIT`（那是 Zone 自己的单位，管理员定价走 Credit 价目表） |
| `pricing_basis[].source_url` / `verified_at` | 必填：官方价格表的 https 地址和核对日期 |

选价：对一个实例上的一个模型，取它在 Model Driver 里的相对价格所在的组，找出 `model_driver`、`group` 相同、并且 `base_urls` 覆盖实例全部端点的条目，每个币种取第一条给出它的条目。只有一个币种时用它；有多个币种时用实例 `instance_rules.settlement_currency` 指定的那个，没有设置、或者设置的币种不在其中，价格就是 unknown，不自动换算。

`Pricing`（实时价与比例价算出的结果共用）支持：

- token 计量：`input_token`、`output_token`、`cache_input_token`、`cache_write_input_token`、`cache_write_1h_input_token`、`audio_input_token` / `audio_output_token`、`image_input_token` / `image_output_token`、`video_input_token` / `video_output_token`，都是**每 token** 单价；
- 非 token 计量：`unit` + `amount`，`unit` 取值 `request`、`image`、`audio_second`、`video_second`、`character`、`reference_image`、`second`（算力秒）、`megapixel`（百万像素）；同一份价格内 token 字段与 `unit` 互斥；
- `addons: [{unit, amount}]`：在 token 计费或主单位之外叠加按其它单位计的费用（例如 OpenRouter 的按次费是 `request` 附加费，视频按秒加每张参考图）；非零附加费的用量未知时整笔费用未知，不按 0 算；
- `estimated_cost`：Provider 实时价只给出单次估值时使用（fal），只作展示与路由参考；
- `tiers`：按实际用量选档，结算时确定；`rules`：按请求参数选价，在请求前确定；`time_windows`：按挂钟时间分时取价（只出现在实时价里，相对价格不允许）。

结算时 image 单价乘以生成数量，audio/video second 与 character 单价乘以时长或字符数，`second` 乘以 `compute_seconds`，`megapixel` 乘以 `megapixels`；缺对应计数器时 `completion_cost` 返回 unknown 而不是 0。按次计费的 `tiers` 不参与选档。

### 5.6 能力收窄

`remove_api_types` / `remove_features` 只能从 Model Driver 结果中删除能力。
例如 `document`（模型直接读取 PDF 等文档部件）要同时满足 Model Driver 的 `capabilities.document` 和客户端
binding 的支持；渠道没有核对过直接发文档时，规则用 `remove_features: ["document"]` 关掉（OpenRouter、SN 即如此）。
`capability_limits` 接受正整数上限：`max_context_tokens`、`max_images` 与 `decision.max_questions`、
`decision.max_options`、`decision.max_levels`、`decision.max_input_bytes`、
`decision.max_state_question_bytes`。仅对 Model Driver 已存在的整数容量取 min；
不添加缺失的模型事实，不提升原厂上限。byte 防护不代表 token 数量。
最终可执行能力固定取交集：

```text
Model Driver 静态能力
∩ Provider Adapter 已实现能力
∩ Provider 配置和 discovery 的可用能力
```

## 6. 匹配流程

实例 `model_driver_overrides` → Provider Rules `model_driver_overrides` → Provider matcher → Provider Rules `model_driver_vendor_prefixes`（仅在声明时，且 ID 为 `<vendor>/<model>`；先精确、再唯一的忽略大小写匹配，未命中为 unresolved_alias，多个为歧义，都不再继续通用匹配）→ 完全匹配 → 忽略大小写的最长受限包含 → unmatched。实例映射用于用户自己的 endpoint ID 等本地事实；Provider Rules 映射用于官方聚合渠道稳定发布、但不与原厂 ID 恒等的物理模型名。两者的目标都必须是已存在的精确 `<model_driver_id>/<model_id>`，且只确定 AICC 身份，实际调用仍保留 discovery 返回的 `provider_model_id`。匹配段前须为字符串开头或非字母数字，末尾只允许空或日期形状后缀；同长候选为歧义。Provider Failed 和无效 Matched 均不得继续通用匹配。已知浮动别名未确认版本或缺 metadata 时使用 unresolved_alias。

匹配成功后求交模型事实、Adapter 支持和真实渠道限制，再应用参数映射、取价格并生成合法预设。warning 对未变化的 `(instance, model, reason)` 去重。`list_providers.inventory` 暴露 `unmatched_models`、`unavailable_presets`、`unpriced_models`，刷新响应增加 `unmatched_count`。

## 7. 价格优先级

目标价格优先级由程序固定：

```text
Provider 实时 discovery 价格（source: discovery）
> 价格项基准 × Model Driver 相对价格（source: provider_basis）
> unknown
```

实时价总是优先，包括 fal 这种同时有比例价的 Provider。没有价格时保持 unknown，不填 0、不视为免费、不从型号或其他渠道推测。还没拉取过订阅的系统没有任何比例价。

结算时 Provider 响应中的实际费用优先；没有实际费用且缺少完整适用的价格与用量时，费用仍为
unknown，不得标记为财务完整。估值与实际费用必须区分。

2026-09-25 已实现：统一 cache/模态 usage，缺失费率与超档返回 unknown，自报费用必须声明币种。价格含 source_url/verified_at，缓存读取/写入的异常价格比例需要 ratio_exception；输出/输入 token 单价比例不设上限，动态价格和 catalog 使用相同校验。详见 [Provider 升级记录](provider_upgrade_implementation.md)。

## 8. OpenAI 官方 Provider 示例

OpenAI 是官方内置专用 Provider。程序固定实现 discovery 和调用协议，同时必须提供独立 `openai.provider.json`，明确限定原厂 metadata 和 operation，例如：

```json
{
  "patterns": [
    {
      "match": "*",
      "operations": {
        "llm": "responses.create"
      }
    }
  ]
}
```

示例只展示边界，不取代完整 operation 表。OpenAI 官方 Provider 不使用 `{}` 的 custom 语义，operation 使用有效配置中的明确映射。

## 9. OpenRouter 示例

OpenRouter 是内置专用 Provider，而不是配置型 Provider。

以下渠道规则应由 `openrouter.provider.json` 声明并纳入发布测试：

- 解析 `vendor/model` 命名并映射到候选 Model Driver；
- 用 `model_driver_vendor_prefixes` 维护 OpenRouter vendor slug 与 Model Driver 的别名关系；
- 未经核验的 moving alias、Provider variant alias 和虚拟模型不可执行；有限 Jev alias 按下述身份链验证；
- 保留原始 `provider_model_id` 完成实际调用；
- 按模型和 AICC `api_type` 选择客户端与 operation：LLM 走默认的 `openrouter-responses`，向量、转写走 `openai-embeddings`、`openai-audio`，rerank 走 `rerank`，语音、图片、音乐、视频和 `decisions.create` 走 `openrouter-native`；
- 价格只来自 OpenRouter discovery（OpenRouter 没有价格项）；按次费在 token 价之外记成 `request` 附加费；
- 对可声明差异随 metadata catalog 进行版本发布。

OpenRouter 仍从 OpenAI、Claude、Gemini 等 Model Driver metadata 获取模型固有能力，候选范围、命名解析、排除规则和 operation 均以 `openrouter.provider.json` 为真相源。只有 Models API 交互、无法声明化的响应/事件解析等执行逻辑留在专用实现中。

## 10. 特殊命名和浮动别名

OpenRouter 的 vendor/model 按 `openrouter.provider.json` 的 `model_driver_vendor_prefixes` 解析：anthropic → claude、google → gemini、moonshotai → kimi、z-ai → glm，其余 vendor 对同名 Model Driver，然后校验模型 ID。OpenRouter matcher 只剩 Jev 渠道 ID 的身份确认。无法绑定的浮动/变体调用名保留在 discovery 并产生 unresolved_alias，不静默过滤。

DeepSeek 官方旧 V4 Flash 调用名已重定向，V4.1 metadata 尚未接入时隔离为 unresolved_alias；其它 Provider 的固定 V4 Flash 身份不受影响。自定义网关需要点号/连字符归一化时，实现局部 matcher 或配置精确 instance override；不更改全局匹配语义。

## 11. 文件选择与规则解析语义

来源选择先于规则解析。同一 `provider_profile_id` 在多个来源出现时，只读取 `system-config > local > cloud > builtin` 中最高优先级的完整文件；下层同名文件不参与解析，也不提供缺失字段的默认值。下面的覆盖规则只用于“已选文件内部的规则”和程序定义的 schema/Adapter 默认值，不是跨来源 merge：

- map 按 key 覆盖；
- `models` 按 `id` 覆盖同名 exact rule；
- `patterns` 出现时整体替换默认有序列表；每项的 `match` 使用统一 `MatchRule`，通常是字符串 wildcard；
- matcher 返回的失败不允许后续通用匹配；
- v1 的 `variants` 不按静态身份键与 Model Driver 去重：具体模型命中 Provider Rules 时完全采用 Provider 集合，否则使用 Model Driver `variants`。LLM v2 目标改为由 `supported_efforts` 派生语义身份，匹配的 Provider 集合只能收窄它；没有 Provider variant 匹配时使用 Adapter 标准转换，不再回退到 Model Driver 参数模板（见 §3.1）；
- 字段缺失继续使用默认值；
- `{}` 仅用于 `custom` Provider：使用 Adapter 标准协议行为、保留原始模型名并搜索全部 Model Driver，不启用任何厂商映射。

配置不能把多个 API 代际合并为一个运行时探测或降级 Adapter。Cloud manifest 是完整的 cloud 来源版本，不是最终有效配置全集；它缺少的 Provider 身份可以继续由 builtin 提供。

内置专用 Provider 的常规渠道规则由 NDN 交付的 `.provider.json` 更新；Provider Instance 或调用方不得用任意 JSON 绕过该 catalog。代码中的核心执行逻辑不接受配置替换，但必须消费配置解析后的结果，不能另外硬编码同一份规则。

## 12. 已确定的实现约束

1. 首版 11 家内置 Provider 包括 OpenAI、Claude、Google Gemini、fal、OpenRouter、MiniMax、Kimi、GLM、DeepSeek、豆包和 Qwen；SN 作为独立扩展 Provider 保留。它们都必须在集成测试阶段进入对应的 T1/T1.5 和 T2 验收矩阵。
2. 配置型 Provider 只能使用运行时已经注册的 Protocol Adapter；自定义 Provider 由用户显式选择默认客户端（`protocol_adapter_id`）并提供连接信息，后端不探测、不自动识别协议，实例的客户端集合按 §2.1 从协议族推出。AICC 不开放第三方 Provider 插件或任意协议 ID。
3. Provider Rules、Model Driver、Pricing 和 Known Provider 保持独立对象和 revision；文件发现、下载、校验、替换及目标 seq 由 NDN 保证。AICC 在推理前或 Provider 定时库存刷新时统一收敛所有 applied seq 落后的 Provider；列表未变化且 seq 相同时只探测。
4. Provider variant 优先定义当前渠道中具体模型的 variant 集合及 adapter 参数 lowering；Provider 对该模型无任何 variant 命中时，才使用 Model Driver variant 及其默认 `provider_options`。Provider 可以增加、减少或替换 Model Driver 声明的 variant，不要求按 `model_driver + variant` 完整覆盖。
5. 旧 settings 中 `provider_driver` 承担的职责拆为实例级 `provider_profile_id`、`protocol_adapter_id` 和模型级 `model_driver_id`；新 settings 不兼容读取 `provider_driver`，但不因此删除 `buckyos-api` 和验收报告中已经导出的同名兼容字段。
6. OpenAI、Claude、Google Gemini 分别实现专用协议族；优先实现官方新接口。历史 API 代际由首个真实 Provider 需求触发实现，注册为协议族级共享 Adapter，后续 Provider 直接引用或通过 `base_adapter_id` 复用，不重复实现。
7. SN 使用 OpenAI 族的标准客户端，不设专用客户端；动态登录是 Provider 行为，支持 `api_key` 与 `dynamic_login` 两种认证模式。
8. 基础 Adapter 不依赖派生 Adapter。派生 Provider 的删除测试必须证明不需要修改基础 Adapter。
9. 官方 Profile 默认新接口；自定义 Provider 的默认客户端由用户显式选择，接入验证只验证所选客户端，不发探测请求，也不在新旧接口之间试选。新旧 Adapter 不互相 fallback，只复用协议中立的底层组件。
10. Provider Rules、request/pricing rules 和发布 track 复用 `MatchRule`；Model Driver 成员关系只允许有限精确 ID，不用通配符引入未知模型。
11. 每个官方支持的 Provider（包括内置专用 Provider）必须提供独立 `.provider.json`；每个模型原厂必须提供独立 `.model.json`。Rust builtin 模块不得构造生产用 `ProviderRulesCatalog`、`KnownProviderCatalog` 或模型 metadata 作为第二真相源。
12. 未被官方支持的小型或自建代理可注册为 `custom` Provider，并用 `{}` 表示无渠道规则。其协议族只决定调用协议；模型归属必须通过统一匹配链搜索全部 Model Driver，零命中和多重命中均记录 unmatched，只隔离该模型。
13. 特殊 dialect 必须先尝试由 `.provider.json` 的有界声明表达；schema 不足时先评审统一 schema 扩展。只有无法安全声明化的 wire、认证、流式/任务状态机或错误语义才进入代码，并保持最小差异面。
14. 只有 API 类型升级和协议客户端升级需要发版本；其余调整（包括内置 Provider 的能力升级）都通过可在线更新的 metadata 完成，见 §2.1。

## TypeSafe Provider（2026-09-25）

新增 Known Provider `typesafe`，默认 adapter `typesafe-systemone`，Bearer，base URL `https://api.typesafe.ai/v1`，discovery `catalog-only`。Rules 将 decision 绑定到 `systemone.evaluate`，静态库存只列 `jev-1.13.0`；`jev-latest`、`jev-preview` 由 Rules 的 `model_driver_overrides` 指向 `typesafe/jev-1.13.0`，不通配未来版本。`typesafe-systemone` 不对自定义 Provider 开放。输入单价 USD 4.2e-8/token，输出单价明确为 0，真实 output_tokens 保留；其他渠道无可靠费率时仍为 unknown。完整契约、示例及核验来源见 [Decision API](decision_api.md)。

### 9.1 Jev alpha Decisions（2026-09-25 核验）

`typesafe/jev-1.13` / `~typesafe/jev-latest` 明确映射到 `typesafe/jev-1.13.0`；
发现时检查 canonical slug `typesafe/jev-1.13-20260917`，alias 还要求同一目录中的
目标版本已核验且 `alias_target.slug=typesafe/jev-1.13`。响应只接受该 dated build。
未知版本、漂移或冲突 modality 保留 discovery/日志诊断，不成为 decision 候选；
`typesafe/jev-router` 不属于 decision。完整目录始终请求 `output_modalities=all`。

两个有限 ID 的 Provider Rules 只绑定 decision，并收窄 context 到 32000 tokens、
本地 JSON input/state+question 到 32000 bytes。目录 context 改变需重新核验。
渠道价格只取 OpenRouter discovery，缺失为 unknown；零输出价保留为零。
不配置静态 Jev 库存、不新增 `include_alpha`、实例或 TypeSafe key。

### 实例目录与逐模型思考档位覆盖

Custom Provider 的 instance_rules.catalog 保存完整的本格式目录，按实例隔离编译，不能修改内置 Provider 的共享预制规则。思考档位统一使用既有 variants 数组，逐模型规则通过 match.provider_model_id 限定；编辑时用既有 not 条件从共享规则中排除目标模型，并添加该模型启用的档位。全部关闭则只排除、不添加，不能生成另一份 model_variants 文件字段。详情页预览及导入导出直接使用本 `*.provider.json` 格式，不增加外层包装。可选 `server_default_routes` 按端点模型 ID 指定非空的具体 LLM 任务数组；实例显式用途设置优先，模型启停使用 `models[].exclude`。详细流程见 [管理面](aicc-mgr.md#custom-provider-实例规则编辑)。


自定义 Provider 的思考档位只来自显式绑定规则或实例 variants，不再从协议族对应的内置规则自动补齐。supported_efforts 是可配置范围，不表示渠道已经支持；provider_options 显式为空对象时仍算已配置。未配置 effort 不发布、不允许直接调用。基础模型 native 行为不创建 reasoning 变体。
