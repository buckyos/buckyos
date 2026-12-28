# AICC 新增 Provider 开发指南

> 状态：Beta 2.2 目标规范。本文描述重构后的扩展方式，不沿用 `provider_driver` 或每厂商一套 settings section 的实现模式。

## 1. 先判断需要增加什么

新增渠道或模型时，依次判断：

1. 已有 Provider Profile、Protocol Adapter 和 Model Driver 均适用：只新增 Provider Instance。
2. 渠道的认证声明、默认 `base_url`、模型别名、operation 选择或其它常规差异不同：新增该厂商独立的 `.provider.json` / Provider Rules。官方直连 Provider 有明确公开价格表、且有人维护时，另写价格项 `pricing/<provider_profile_id>.pricing.json`（不预装，随订阅发布）。
3. 上游 HTTP、SSE、异步任务或错误协议不同：先判断能否增加统一、受限的 `.provider.json` 声明；仍无法安全表达时才实现并注册 Protocol Adapter。
4. 模型语义、variants、能力或参数约束不同：新增或更新 Model Driver catalog。
5. 新增 AICC 业务能力：先扩展 typed API 和 operation registry，再实现 Driver、Adapter 与验收用例。

渠道身份、传输协议和模型语义必须分别建模，不能重新合并成一个 Provider driver。

## 2. 目标组件

### Provider Profile

定义渠道级事实：显示信息、默认 `base_url`、认证方式、默认 Adapter、discovery 与 UI hints。首版内置 Profile 包括 OpenAI、Claude、Gemini、fal、OpenRouter、MiniMax、Kimi、GLM、DeepSeek、豆包和 Qwen，SN 作为扩展 Profile 保留；配置型 Profile 只能引用程序已经注册的 Adapter。

### Provider Rules

负责 `ModelUID + variant + api_type` 到 `provider_model_id + operation + resolved options` 的渠道映射。Rules 不带价格（`model_pricing` 已删除）；Rules 生成的参数只进入内部 `ResolvedProviderCall`，不能暴露为公开 `provider_options`。

### Protocol Adapter

只处理协议：请求编码、认证、传输、流式/异步任务、响应解析、错误和取消。Adapter 不负责逻辑模型路由，也不根据模型名猜测能力。

OpenAI、Claude、Gemini 必须分别实现协议族，并按 API 代际注册独立 Adapter。基础协议优先实现 Responses、Messages、Interactions 等官方新接口；Chat Completions、旧 Completions 或 `generateContent` 等历史实现只在首个真实 Provider 需求出现时增加，不为完整覆盖历史而预先实现。新增后它是协议族级共享 Adapter，后续使用同一历史接口的 Provider 直接复用，不能各自实现一遍。

新旧接口 Adapter 平级且互不 fallback，只共享协议中立的 transport、SSE、JSON、错误工具和 normalized IR。Provider 没有渠道差异时直接使用已有 Adapter；渠道差异优先写入独立 `.provider.json`。只有不同 wire envelope、认证算法、流事件、任务状态机或无法声明化的错误语义仍需代码时，内置厂商才注册独立派生 Adapter并声明 `base_adapter_id`。多个派生 Adapter 可以复用同一个基础或历史 Adapter，实现可以继承、组合或委托。基础 Adapter 不允许识别派生 Provider。

SN 的标准示例是 `sn-openai -> openai-responses`：SN 层实现 `api_key` 或 `dynamic_login` 认证，Responses 层只执行基础协议。新增类似内置厂商时必须保持相同的单向依赖和可拆除性。

### Model Driver

定义模型的稳定语义：ModelUID、origin model、variants、结构化能力、上下文限制、参数约束和支持的 AICC api types。Driver 不包含渠道凭据、`base_url` 或厂商请求模板。

## 3. Provider Instance 配置

所有实例使用统一数组：

```json
{
  "providers": [
    {
      "provider_instance_name": "openai-work",
      "provider_type": "cloud_api",
      "provider_profile_id": "openai",
      "protocol_adapter_id": "openai-responses",
      "base_url": "https://api.openai.com/v1",
      "credentials": {
        "api_token": { "inline_secret": "..." }
      },
      "region": "global",
      "enabled": true
    }
  ]
}
```

不使用 Provider family section、`instances[]` 包装、`provider_driver`、settings 中的 `endpoint`、section 级 token、`features` 或字段别名。`base_url` 是 Provider Instance settings 的正式字段；Profile 默认值只用于创建表单，不能覆盖实例显式配置。

用户通过管理 RPC 添加自定义 Provider 时提交有序的客户端列表 `protocol_adapters`、`base_url` 和可选的凭据。列表里只能是客户端描述声明 `custom_provider_selectable=true` 的客户端，可以跨协议族；每项可以写 base 模板和凭据形式。列表通常来自 `provider.probe`（添加页的“探测”），也可以手填。例如：

```json
{
  "provider_instance_name": "compat-router",
  "provider_profile_id": "custom",
  "protocol_adapters": [
    { "id": "openai-chat-completions" },
    { "id": "claude-messages", "base_url": "{origin}", "credential": { "kind": "bearer" } }
  ],
  "base_url": "https://compat.example/v1"
}
```

这种 `custom` Provider 默认使用内置 `custom` Provider Rules（认识的模型自动进入用途，去掉 `web_search`），也可通过 `provider_rules_id` 继承渠道预设。客户端列表只决定调用协议；discovery 返回的每个 `provider_model_id` 保持原样，并在系统当前安装的全部 Model Driver 中唯一匹配原厂 metadata。非标准命名可通过 `instance_rules.model_driver_overrides` 指定端点模型到原厂/模型的映射。Connection 页面的高级设置仅保留 Channel preset rules 选择，不展开别名或用途参数；模型别名、默认用途等细节在创建后的 Provider rules 页编辑。规则页同时支持导入 JSON 文件和选择同一列表中的内置预设，两者均替换草稿，结束编辑后生效。

`provider.validate` / `provider.add` 通过 registry 校验列表（非空、不重复、已注册、对自定义开放、模板合法）并原样保存。探测由单独的 `provider.probe` 在添加前完成，只发不产生费用的请求，不保存结果；实例创建后客户端列表不能改，运行时不得再次猜测或 fallback。

## 4. 接入步骤

1. 将渠道加入官方支持范围时，为它创建独立 `.provider.json`，在 Known Provider catalog 定义认证声明、默认 `base_url`、Adapter、`discovery_behavior_id` 和 UI schema；仅在需要时声明 `dynamic_login_behavior_id` / `connection_behavior_id`。用户自行添加的 `custom` Provider 不创建伪官方 catalog，使用标准空规则 `{}`。
2. 如 Provider 需要尚未实现的新协议或历史接口，在 Adapter registry 按需注册固定 `protocol_adapter_id` 和支持的 operations；不要为了覆盖厂商历史而预先实现未被使用的 Adapter。
   若只是兼容旧 API，则新增一份协议族级共享历史 Adapter，不修改官方新接口 Adapter，也不增加运行时协议 fallback；同时把它加入该协议族的接入测试候选顺序。
   若共享 Adapter 已存在且渠道没有差异，直接引用它；有认证、endpoint、参数或能力差异时先写入 `.provider.json`。只有无法安全声明化的执行差异才增加派生 Adapter，声明 `base_adapter_id`，并只实现剩余的最小逻辑差异层。
   如现有 discovery 行为可复用，直接引用已注册的稳定 behavior ID；只有出现新的机器发现 wire 行为时才实现并注册新 behavior。不得在中心代码增加 `provider_profile_id == ...` 或按厂商 ID 的 `match`。
   Adapter 插件在 `src/protocol/plugins/*.rs` 实现 `ProtocolAdapterPlugin`；`build.rs` 按文件名排序自动生成注册表。新增插件文件后不需要再修改 `provider/builtin/registry.rs` 或中心 Adapter 列表。
3. 在 Model Driver catalog 声明 ModelUID、origin model、variants、能力与限制。
4. 在 Provider Rules 中声明 provider model 映射、operation 选择和参数 lowering。价格只来自 discovery 实时价，或者 Model Driver 相对价格 × 价格项基准值；第三方渠道不写价格项。
   对拟新增的 dialect 先完成声明化评审；schema 不足时优先扩展统一 schema，禁止在 dialect 代码中直接维护常规模型/参数/operation 表。
5. 让 discovery 只收窄 catalog 声明，不能自行抬高模型能力。
6. 通过 `provider.validate` 校验实例草案，再写入 system-config。返回的 `usecase_coverage` 列出整个 Zone 29 个用途加上这个 Provider 前后的模型和覆盖状态（`covered` / `fallback_llm` / `uncovered`），确认新覆盖了哪些用途、哪些用途的默认模型会变；不想变的，把旧模型写进管理员层（`routing.usecase.set`，`target: "zone"`）。
7. 调用 `service.reload_settings`，用 `models.list` 和 `route.resolve` 验证完整身份链；用 `routing.usecases`（或 `buckyos ai routing --view zone`）回读用途表，确认覆盖与预期一致（[aicc_router.md §11.4](../aicc_router.md#11-用途表与配置层次)）。

内置 metadata 文件放入 `driver_metadata/models`、`driver_metadata/providers`、
`driver_metadata/known-providers` 或 `driver_metadata/logical-tree` 后由 build script 自动嵌入成预装版本；
价格项 `driver_metadata/pricing` 不预装，只随配置订阅发布。不再维护 Rust `include_bytes!` 清单。
catalog 文件里不写 `revision_seq`；改完任何 metadata 文件都要在 `src/` 下运行
`cargo run -p config_feed --bin config-feed -- lock frame/aicc/driver_metadata` 更新锁文件
（[`../driver_metadata_update_protocol.md`](../driver_metadata_update_protocol.md) §4），否则 `cargo test -p aicc`
失败、AICC 拒绝启动。上线到已部署的 Zone 靠官方配置订阅发布，不需要发新版本。聚合 Provider 的 discovery/Rules 必须至少确定
`origin_model_id`；没有直接给出 Model Driver 时，库存构建器在全部 Model Driver metadata
中做唯一匹配并补全 `origin_provider`，多重命中拒绝发布库存。

实例字段 `timeout_ms` 直接控制 HTTP 请求超时；`auto_sync_models=false` 只关闭周期同步，
不跳过启动时的首次发现；`instance_rules` 是强类型对象，目前支持
`exclude_models`、`model_driver_overrides` 与 `enabled_inventory_models`，未知字段会被拒绝。

模型名转换的事实源按以下顺序处理：

- OpenRouter 这类稳定的聚合渠道命名规则写入可更新的 Provider Rules `origin_mappings`；
- 豆包方舟 `ep-*` 是用户实例自己的 endpoint ID，必须在该实例的
  `instance_rules.model_driver_overrides` 中映射到 `<model_driver_id>/<model_id>`，不能写成全局映射；
- 豆包方舟 `/models` 返回的稳定基础模型物理 ID 若与原厂 Model Driver 精确 ID 不恒等，写入该渠道 Provider Rules 的 `model_driver_overrides`；只映射官方确认等价的 ID，不得把历史模型强行归到较新的模型；
- SN 的 `provider_actual_model_id` 来自网关动态 discovery，继续以动态响应为事实源；
- 恒等命名的 provider 不配置映射。

Provider 不提供价格、也没有官方维护的价格项，或者价格无法由现有 schema 精确表达时，价格保持未知。禁止为了让
`finance_complete` 变为 true 而填写估算常量，也不写静态价格。动态目录价格必须携带币种，不做汇率换算。响应里报出的费用由协议客户端
写进 `usage.reported_cost`（只是一个数），币种只来自该 Provider Rules 的 Provider 级
`reported_cost {currency, semantics}` 声明，再按 `credit_rates` 折算成 Credit；没有声明时只记 token 等用量，
回退到本地定价。客户端不写 `usage.cost`（那是执行层结算后的 Provider 成本），也不按模型声明币种。
价格从哪几处来、比例价的写法和维护责任见
[`../provider_pricing_sources.md`](../provider_pricing_sources.md)。

canonical 请求里的可选参数按以下规则处理，不能让调用方为了适配某个 Provider 而必须填写或删掉参数：

- **调用方没给、协议却要求必填**：AICC 补默认值。取值顺序是调用方显式值 > Provider Rules
  `request_rules[].defaults` > 协议默认值。例如 Claude Messages 的 `max_tokens`：在 operation binding
  上声明 `default_max_output_tokens`（32000），lowering 时再按模型 `capabilities.max_output_tokens` 截断。
  不要求上限的协议不补。
- **调用方给了、协议不支持的调参项**（temperature、top_p、seed、stop、n、speed、strength、style、
  negative_prompt、aspect_ratio、generate_audio、preserve_motion、`normalize=false` 等）：忽略，并通过
  `CodecContext::ignore_unsupported_options` 打 warn 日志，不报错。
- **仍然报错**：输出格式契约（`output` 下的媒体类型、采样率、fps，转写输出格式与时间戳，结构化输出）、
  输入要求（缺图、条目数不符）、编辑范围（`time_range`）、向量空间与 chunking。
- canonical_fields 的 `fallback` 优先用 `default`；只有映射失败会改变结果语义时才用 `reject`。
- 图片尺寸写法已在契约入口规整（`WxH`、大写 K 档位、`auto`，见 [`aicc_api设计.md`](../aicc_api设计.md) §8.0），客户端只把规范值转成自家写法，不再各自解析 `X`、`*`、小写 `k`；模型对尺寸、档位的限制写在 Model Driver metadata，不写进客户端。

原生任务只有在 adapter 明确声明 `cancel_supported` 时才发送远端取消。Gemini/MiniMax
视频当前不支持取消：`task.cancel` 返回 `unsupported_operation`，已有轮询不终止，任务仍会
继续收敛到供应商最终状态。

## 5. 必须验证的行为

- Profile、Adapter、Driver 或 Rules ID 不存在时拒绝加载。
- `route.resolve` 返回 Provider Instance、Profile、Adapter、Driver、ModelUID、origin/provider model 和 operation。
- typed inference 只接受 exact model，从不切换模型或 Provider。
- Model Driver variants 在 Provider Rules lowering 后得到正确 operation 和参数。
- 能力结果是 Driver、Adapter 和 discovery 的交集；未知能力不靠模型名猜测。
- 同步、SSE、异步轮询、取消、usage、错误分类和敏感信息脱敏均符合协议。
- OpenRouter 等聚合渠道至少覆盖跨 Model Driver 的映射测试。
- `custom + {}` 必须覆盖标准模型名跨全部 Model Driver 唯一匹配、带厂商前缀不自动改名、未知模型 conservative fallback 和多重命中拒绝。
- 每个实际注册的 API 代际只维护一套共享 Adapter contract test；多个 Provider/派生 Adapter 复用同一历史 Adapter 时不得复制整套 wire protocol 测试。
- 每个派生 Adapter 只测试自身差异和 `base_adapter_id` 委托关系；SN 必须覆盖静态 API Key、动态登录、token 刷新以及删除 SN 不影响 OpenAI 的回归测试。历史 Adapter 删除或失败不能改变官方新接口 Adapter 的行为。自定义 Provider 另需测试新接口优先、历史接口按序匹配、非协议错误停止探测以及 resolved Adapter 持久化。
- GPT-5 `image_generation` 按 metadata 选择 Responses tool；GPT Image/DALL-E 仍走 Image API。

## 6. 文档联动

新增 Profile、Adapter、Driver、Rules、operation 或字段时，同步更新：

- [`../provider_profile_schema.md`](../provider_profile_schema.md)
- [`../driver_metadata_schema.md`](../driver_metadata_schema.md)
- [`../provider_architecture_durable_data_schema.md`](../provider_architecture_durable_data_schema.md)
- [`../aicc_api设计.md`](../aicc_api设计.md)
- [`../aicc-mgr.md`](../aicc-mgr.md)
- acceptance matrix 与对应 Provider 协议用例
