# AICC Manager 后端接口设计

状态：Beta 2.2 目标规范

## 1. 目标与边界

AI Center 前端只调用 AICC kRPC，不直接读写 system-config。AICC 管理 API 负责 Provider Instance 的创建、修改、删除、验证、模型 discovery、catalog 查询和 usage 查询。

Provider Instance、Provider Profile 和 Protocol Adapter 是不同身份：

- Instance 是用户配置的具体账号/服务入口，持久化在 `services/aicc/settings`；管理 RPC、UI DataModel 和 settings 统一使用 `base_url`；
- Profile 是渠道 discovery、origin mapping、operation 和价格规则；
- Adapter 是程序已注册的 wire protocol 实现；
- Catalog 只能提供默认 Profile/`base_url`/adapter，不能修改实例私有配置。

所有写操作通过 `SystemConfigClient::exec_tx` 做 CAS；完整校验成功后再原子 reload。Beta 2.2 不读取旧 Provider family section、`provider_driver`、section 级 token 或字段别名。

## 2. Beta 2.2 目标配置

### 2.1 AICC 管理方法

- `models.list`
- `provider.catalog`
- `protocol_adapter.list`
- `provider.probe`
- `provider.validate`
- `provider.add` / `provider.update` / `provider.delete`
- `provider.refresh_models`
- `provider.list` / `provider.health`
- `usage.query` / `trace.query`
- `routing.get` / `routing.update` / `routing.preview`
- `routing.usecases` / `routing.usecase.set`（用途表）
- `routing.groups.list` / `.create` / `.update` / `.delete`、`routing.bindings.list` / `.set` / `.remove`（路由策略组与 App 绑定）
- `policy.catalog.list`、`policy.definition.upsert/delete`、`policy.assignment.upsert/delete`（配额策略列表、实体绑定与引用）
- `policy.effective`、`api_token.create/list/revoke`（预览用户配额、选择配额策略签发 Token）。字段及权限见[配额策略说明](aicc_user_policy.md#7-krpc-方法)。
- `events.list`
- `metadata_feed.status` / `metadata_feed.check_now`、`metadata_items.list`（配置订阅状态、立即检查、生效配置项的来源）
- `service.reload_settings`

`provider.list` 返回带 `settings_revision` 的强类型 `ProviderInstanceView` 列表，包括 disabled 或尚未加载 runtime 的配置实例。view 中的 auth 只允许包含 `mode`、`credential_kind` 和 `configured` 状态，不得返回 secret 或 credential reference。Provider settings CAS 冲突统一返回 `settings_revision_conflict`，其 `details` 固定为 `expected_revision` 与 `actual_revision`。

地址是 SN 的 `zone-aicc` 实例（`sn-aicc-provider`）在 view 里多一个可选字段 `upstream`，是 SN 最近一次对 `provider.profile` 的回答：

| 字段 | 含义 |
| --- | --- |
| `state` | `ready`、`pending`（正在开通）、`switching`（正在换服务器）、`blocked`（需要人工处理）、`ineligible`（这个 SN 不为该账号提供 AI） |
| `base_url` | 实际提供服务的 AICC，只在 `ready` 时有 |
| `recharge_url`、`manage_url` | 充值页、账号管理页，https，SN 没给就没有 |
| `message` | 未就绪时 SN 给用户看的说明 |

实例没有加载到模型时也返回；地址是普通 AICC 的实例没有这个字段。类型是 `buckyos-api` 的 `SnProviderProfileResp`。机制见 [frozen_provider_implementation.md](frozen_provider_implementation.md) “SN 指派的 AICC”。

管理面只保留 `service.reload_settings`；`buckyos-api::aicc_client` 和全部调用方同步更新，不保留 `reload_settings` 旧接口、`service.*` 双入口、错误拼写或其它旧名称兼容别名。

Provider Instance 的库存刷新定时任务是实例级运行时资源。`provider.update` 把实例从 enabled 改为 disabled、更新导致实例重建、`provider.delete`、reload 移除或替换实例，以及 AICC 服务停止时，管理层必须先把实例标记为 stopping，向其定时任务循环发送幂等 `Stop` 事件并等待循环优雅退出，再完成 registry 切换或资源清理。停止后不得接受新的定时刷新，也不得提交迟到的 inventory/health 结果。

### 2.2 settings key

当前 AICC 真实运行配置主 key：

```text
services/aicc/settings
```

现有 control_panel 还维护过一组 UI 辅助配置：

```text
services/control_panel/ai_models/policies
services/control_panel/ai_models/provider_overrides
services/control_panel/ai_models/model_catalog
services/control_panel/ai_models/provider_secrets
```

本设计不继续扩大 control_panel 的 AICC 配置面。新的 AI Center 后端接口应以 `services/aicc/settings` 为主真相源。

Provider credential 只存在于统一 Provider Instance 的 typed credential source 中。Beta 2.2 不迁移或读取旧 provider family section、section 级 token 或 `{locked: ...}` 包装。

### 2.3 Provider Instance 配置

`services/aicc/settings` 使用统一 Provider Instance 数组，不按 Provider 名称建立不同 section：

```json
{
  "schema": "buckyos.aicc.settings.v1",
  "providers": [
    {
      "provider_instance_name": "openai-main",
      "provider_type": "cloud_api",
      "provider_profile_id": "openai",
      "base_url": "https://api.openai.com/v1",
      "credentials": {
        "api_token": { "inline_secret": "..." }
      },
      "region": null,
      "provider_rules_id": "openai"
    }
  ],
  "routing": {},
  "public_named_object_base_url": "https://zone.example/ndn"
}
```

字段约束：

- `provider_instance_name` 是 Zone 内稳定唯一主键。
- `provider_type` 只表达部署类型，不表达厂商或协议。
- `provider_profile_id` 必须来自 Known Provider catalog 或 `custom`。
- `routing`（旧名 `session_config`）是管理员的路由配置 `AiccRouteOverlay`：用途表的管理员层 `usecases`、`provider_weights`、`routing_commands`、`logical_tree`、`policy` 等，见 [aicc_router.md §11](aicc_router.md#11-用途表与配置层次)。
- Provider 条目的 `marked_faulty: true` 表示管理员手工标记为故障，见 §4.4。
- `public_named_object_base_url` 可选；仅在 Zone 已部署第三方 Provider 可访问、且无需用户鉴权的 HTTPS Named Object 下载入口时配置。它也是 `UrlOnly` 原始 URL 被 Provider 明确拒绝后的重试能力开关：AICC 下载内容、写入带 tenant/user owner 记录的 Named Object，再用该公网入口生成的新 URL 重试。省略时 `UrlOnly` 保留原失败且不重试。`UrlOrBytes` 的 fallback 使用 bytes，不依赖此配置。直接输入的 tenant/user 私有 Named Object 不因此公开：字节兼容协议由 AICC 鉴权读取后传输，URL-only 协议明确失败。
- `custom` Provider 提交有序的 `protocol_adapters`（`[{id, base_url?, credential?}]`，第一项是默认客户端），每项必须是对自定义开放的客户端，可以跨协议族。settings 没有 `protocol_family_id`、`protocol_adapter_id` 字段。
- Known Provider 的客户端集合只来自 catalog（默认客户端 `protocol_adapter_id` 加 `extra_protocol_adapters`）；`custom` 的列表在添加时由探测结果或手填确认后固化到 settings，`provider.update` 不能改。
- `provider.validate` 不探测或切换协议，配置错误由列表里的客户端验证返回。探测只由添加前的 `provider.probe` 做（要求 settings 写权限），结果不保存。
- `credentials` 是 `map<string, ProviderCredential>`；`ProviderCredential` 是 `inline_secret|secret_ref|runtime_ref` 枚举，分别表达内嵌敏感值、外部 Secret Store 引用和运行时凭据引用。
- `inline_secret` 当前由 system-config 持久化，必须按敏感值处理；`runtime_ref` 只保存运行时来源，`secret_ref` 在配置 Secret Resolver 前明确拒绝解析。凭据不进入 catalog、inventory、trace 或日志。
- Catalog 更新不得修改实例名称、`base_url`、凭据、区域、账号或协议选择。
- 不读取 `instance_id`、`provider_driver`、`endpoint`、`api_key`、`apiKey` 等旧字段或别名；管理 RPC 和 UI DataModel 同样拒绝配置字段 `endpoint`，`base_url` 是各层统一使用的正式字段。

## 3. 设计原则

1. AICC 服务提供管理 API，前端只调 AICC kRPC，不直接调 system_config。
2. 写操作必须使用 `SystemConfigClient::exec_tx`，并用 `services/aicc/settings` 的 revision 作为 `main_key` 做 CAS。
3. 写成功后默认触发内存 reload，保证 `models.list` 立即反映变更。
4. 返回值优先使用现有 `models.list` 的 raw inventory 模型，UI 继续在 `aicc_mgr.ts` 内做 Raw -> StoreSnapshot 转换。
5. 不引入新的存储后端。settings 继续使用 system-config；usage、execution 恢复、route/audit、session exact-model 历史、用途表的用户层 / 路由策略组 / App 绑定和 artifact 租户归属共用 AICC 现有平台 RDB instance。

## 4. kRPC 接口

### 4.0 `provider.catalog` / `protocol_adapter.list`

`provider.catalog` 返回当前 active Known Provider catalog，至少包含 `provider_profile_id`、显示名、默认 `base_url`、默认客户端 `protocol_adapter_id`、有序的 `extra_protocol_adapters`、可选 `state_namespace` 和 UI hints。客户端集合由后端按 catalog 装配，不要求 UI 暴露 API 版本选择。Catalog 只提供表单默认值，不能覆盖 Provider Instance 私有配置。

`protocol_adapter.list` 返回当前实际注册的 `protocol_family_id`、adapter ID、接口代际/状态、探测元数据、可选 `base_adapter_id`、支持的 operation 和协议能力。自定义 Provider 的客户端只能从 `custom_provider_selectable=true` 的 Adapter 里选，列表由 `provider.probe` 预选或在高级模式手填。`provider.catalog` 的每个条目还返回所选 `provider_rules_id` 的 `model_driver_overrides` 和完整 `rules_catalog`。自定义 Provider 向导的高级设置仅选择 Channel preset rules，不展开别名、用途等规则细节；详情规则页复用同一预设列表导入完整目录。

Provider Wizard 每次打开只读取一次完整 catalog；catalog 不可用时仍允许进入手工模式。手工模式让用户列出对自定义开放的客户端，第一项是默认客户端。保存前由后端对这份列表执行 `base_url`、认证和 discovery 验证；返回的 `resolved_protocol_adapter_id` 是列表第一项，后端不替换。

### 4.1 `models.list`

Request 为 `{}`。服务从同一个 runtime snapshot 返回当前库存、Model Driver 完整目录和逻辑树：

```json
{
  "models": [],
  "catalog": {
    "revision": 2,
    "vendors": [{
      "id": "qwen",
      "revision": 2,
      "models": [{
        "id": "qwen3.5-27b",
        "metadata": {"local_deployable": true, "api_types": ["llm"]},
        "providers": []
      }],
      "specs": [{
        "id": "qwen-dense-27b",
        "path": "llm.qwen-dense-27b",
        "direct_only": false,
        "members": [{
          "model_id": "qwen3.5-27b",
          "target": "llm.qwen3-5-27b:thinking",
          "weight": 1.0,
          "active": false
        }]
      }]
    }]
  },
  "directory": {},
  "logical_definitions": [],
  "generation": 1
}
```

示例仅展示部分元数据字段。`models[]` 仍是已物化的 exact model 库存；`catalog.vendors[].models[]` 来自已生效的 Model Driver 文档，包含 defaults 合并后的完整语义，排除 `exclude: true` 的条目，零 Provider 时仍可浏览。有限 pattern 已在 catalog 编译阶段展开。

`providers[]` 按 `(model_driver_id, origin_model_id)` 关联当前库存，以 provider instance 去重；每项为 `{id, local, exact_models}`。仅启用且实际有库存的 Provider 被计入，`local` 严格来自 `provider_type=local_inference`，不根据模型名称、URL 或 profile 推测。这里的可用表示至少有一个 Provider，不表示健康检查、额度或路由约束均通过。没有凭据字段。

规格来自 Driver 的 `specs`，其成员由 LLM metadata 生成；空规格保留。`target` 包含规格选定的 effort。已物化的成员显示逻辑树当前权重（`active: true`），未物化的成员显示建树默认权重 `1.0`（`active: false`）。此权重是规格到模型家族的权重，不是功能目录到规格的权重，也不承诺路由一定可执行。

Model Driver v2 的 exact rule、有限 pattern 和 defaults 新增可选布尔值 `local_deployable`，exact/pattern 值覆盖 defaults，缺省表示尚未声明本地部署能力。目前 Qwen 的八个权重型号标了 `true`；不按厂商或名称在前端推断。此字段只表示“有公开权重、可以本地跑”，不代表已经发布了模型 App、更不代表已经安装，也不创建 Provider。

WebUI 的 `fetchModelCatalog()` 只读取此方法的 `catalog`，独立于 usage 查询。能装哪些本地模型、装了没有、状态如何不在这里：它们来自 `local-models` 服务的 `catalog.list` / `model.list`（[本地模型](local_models.md) §9），“部署”打开系统安装对话框，走 Control Panel 的 `apps.inspect` / `apps.submit`，AICC 不提供部署 RPC。装好的模型经 Provider 实例 `local` 进入本方法的 `models[]`。

### 4.1.1 `provider.probe`

用途：对应 `AICCMgr.probeProvider(baseUrl, apiKey)`，添加“其他兼容端点”前探测它支持哪些协议客户端。要求 settings 写权限，不写 settings，结果不保存。

Request 是 `{ "base_url": "http://192.168.1.5:11434", "credentials": { "api_token": { "inline_secret": "..." } } }`，`credentials` 可省略。Response 的 `base_url` 是胜出的 base 候选（用户的 base，路径为空时还有 `{origin}/v1`），`recognized` 是按网关 Profile 的 `software_signature` 认出的软件，`families` 是各协议族模型列表的状态、证据和模型 ID，`clients` 是每个对自定义开放的客户端的 `status`（`present`、`unauthorized`、`absent`、`unknown`）、`evidence`（方法、URL、HTTP 状态或错误）、`selected`、`needs_confirmation` 以及与客户端默认不同的 `base_url`、`credential`；`protocol_adapters` 是预选的列表，可直接用于 `provider.validate` / `provider.add`。流程和判定见 [Provider schema §4](provider_profile_schema.md#4-custom-provider-的最小规则)；每个请求 5 秒、整次 30 秒封顶，超时返回错误。

### 4.2 `provider.validate`

用途：对应 `AICCMgr.validateConnection(draft)`。

Request：

```json
{
  "provider_instance_name": "openai-work",
  "provider_type": "cloud_api",
  "provider_profile_id": "openai",
  "base_url": "https://api.openai.com/v1",
  "credentials": {
    "api_token": { "inline_secret": "sk-..." }
  },
  "auto_sync_models": true
}
```

Response：

```json
{
  "base_url_reachable": true,
  "auth_valid": true,
  "models_discovered": ["gpt-4.1-mini", "text-embedding-3-large"],
  "balance_available": false,
  "errors": [],
  "error_details": [
    {
      "kind": "models",
      "message": "model discovery returned no models"
    }
  ]
}
```

实现要求：

- 不写 system_config。
- Device JWT 等非 API Key Profile 按 Profile 的认证 schema 校验。
- Profile、Adapter 和 `base_url` 必须同时通过校验。
- `provider_instance_name` 可选；传入时只用于校验命名合法性，不要求已存在。
- 第一版可以只做参数校验和轻量 HTTP 探测；若能复用已有 provider adapter 的 inventory refresh 逻辑，则返回真实 `models_discovered`。
- 返回错误不应泄露 token、Authorization header 或完整 URL query。
- 能拿到草案的库存时，response 的 `usecase_coverage` 列出整个 Zone 29 个用途在加上这个 Provider 前后的模型与覆盖状态（`{usecase, before?, before_coverage, after?, after_coverage}`，覆盖状态为 `covered` / `fallback_llm` / `uncovered`），供添加向导的“用途覆盖”一步使用；算不出时只在 `warnings` 里说明，不让校验失败。它取代原来只算 LLM 用途的 `routing_candidates`。

### 4.3 `provider.add`

用途：对应 `AICCMgr.addProvider(draft)`。

Request：

```json
{
  "provider_instance_name": "openai-work",
  "provider_type": "cloud_api",
  "provider_profile_id": "openai",
  "base_url": "https://api.openai.com/v1",
  "credentials": {
    "api_token": { "inline_secret": "sk-..." }
  },
  "auto_sync_models": true
}
```

Response：

```json
{
  "ok": true,
  "provider_instance_name": "openai-work",
  "settings_revision": 13,
  "reload": {
    "ok": true,
    "providers_registered": 2
  }
}
```

事务写入：

1. 读取 `services/aicc/settings`，拿到 `version`。
2. 校验 Profile、Adapter、`base_url`、认证 schema 和 Provider Rules 引用。
3. 校验 request 中的 `provider_instance_name` 非空且全局唯一。
4. 写回 `services/aicc/settings`。
5. 使用 `exec_tx(tx, Some(("services/aicc/settings", version)))`。
6. 调用内部 `handle_reload_settings()`。

`provider_instance_name` 由 UI 生成并传入。下面是 UI 可使用的默认命名基准：

| Provider Profile | 默认 instance name |
| --- | --- |
| `zone-aicc`，地址是本 Zone 的 SN | `sn-aicc-provider`（向导的 “SN Router” 一键添加，不能改名） |
| `openai` | `openai-main` |
| `claude` | `claude-main` |
| `gemini` | `google-gemini-main` |
| `openrouter` | `openrouter-main` |
| `custom` | `custom-<slug(name)>` |

如果默认名已经存在，UI 应追加短随机/递增后缀，例如 `openai-main-2`。后端只做唯一性校验，避免同名 instance 覆盖。

如果 `provider_instance_name` 缺失或同名已存在：

- 缺失时返回 `ReasonError("provider_instance_name is required")`。
- `provider.add` 应返回 `ReasonError("provider already exists")`。
- 编辑已有 Provider 必须使用 `provider.update`，不要让 add 混合 upsert 语义。

写入示例：

```json
{
  "providers": [{
    "provider_instance_name": "openai-work",
    "provider_type": "cloud_api",
    "provider_profile_id": "openai",
    "base_url": "https://api.openai.com/v1",
    "credentials": {
      "api_token": {
        "inline_secret": "..."
      }
    },
    "timeout_ms": 60000,
    "enabled": true
  }]
}
```

Known Provider 的客户端集合由 catalog 决定；小型 `custom` Provider 由用户显式选择默认客户端，后端不探测、不自动识别：

- `provider_profile_id` 标识渠道规则。OpenAI 使用 `openai`，OpenRouter 使用 `openrouter`，自定义 OpenAI-compatible Provider 使用 `custom` 或已注册的 Profile ID。
- `protocol_adapter_id` 必须来自 AICC 运行时注册表。Known Provider 可以省略，提交了也不读取，客户端集合来自 catalog；`custom` Provider 必须提交，缺失时拒绝，且只能是对自定义开放的客户端（否则报 reserved for a built-in provider）。
- `provider_type` 只表示部署类型（例如 `cloud_api`），不能代替 `provider_profile_id`。新配置不读取旧 `provider_driver` 字段。
- 派生 Adapter 必须有独立 ID 和可选 `base_adapter_id`，并与基础 Adapter 同属一个协议族；基础 Adapter 不读取派生 Provider 配置。
- 官方 Profile 默认选择新接口；自定义 Provider 保存时只验证所选客户端，保存后运行时不在新旧接口之间静默切换。

Zone 的 SN 提供的 AI 由调度器写入实例 `sn-aicc-provider`（Profile `zone-aicc`，地址是 SN 的 `/kapi/aicc`，见 [frozen_provider_implementation.md](frozen_provider_implementation.md) “SN 指派的 AICC”）；在这之前激活的 Zone 是 `sn-ai-provider-default`，调度器不动它，要用新实例由 owner 在添加 Provider 时加上。下面这个旧的 `sn` Profile 保留，调度器不再写入。

`sn-ai-provider` 使用独立 Profile，客户端都是 OpenAI 族的标准客户端（默认 `openai-responses`，extra 为 `openai-chat-completions`、`openai-embeddings`、`openai-images`、`openai-audio`、`openai-videos`），没有专用客户端。`auth.mode=api_key` 时使用静态 Bearer API Key；`auth.mode=dynamic_login` 时由 SN 动态登录行为（`dynamic_login_behavior_id: "sn"`）使用登录凭据换取并刷新短期 token，再交给所选客户端。OpenAI 客户端不包含 SN 登录或 Provider 分支。模型能力仍由 Model Driver catalog 声明，SN discovery 只能收窄可用集合；实际价格优先来自 discovery，无法发现时使用 Provider Rules 中的静态价格。

### 4.4 `provider.update`

用途：更新已有 Provider Instance。现有 enable/disable 功能以及实例连接配置更新统一通过本接口完成，不允许 `provider.add` 使用 upsert 语义。

Request 使用 `provider_instance_name` 定位实例，其余字段为需要替换的可选字段：

```json
{
  "provider_instance_name": "openai-work",
  "enabled": false,
  "base_url": "https://api.openai.com/v1",
  "credentials": {
    "api_token": { "inline_secret": "sk-..." }
  }
}
```

接口可以更新 `enabled`、`base_url`、credential、Profile、Adapter、discovery、实例规则和 `marked_faulty`。`marked_faulty: true` 是手工标记故障：Provider 仍参与路由和用途表，但请求不再发给它，配置了“不可用时”策略的用途直接改用备选，其余立即返回 `no_provider_available`（`details.reason = "marked_faulty"`）；`false` 清除标记。只改这一项时不重新验证 Provider（故障中的 Provider 会验证失败），标记和清除分别记 `provider_marked_faulty`、`provider_fault_cleared` 事件，`ProviderInstanceView.marked_faulty` 回显。长期故障应停用 Provider（[aicc_router.md §9](aicc_router.md#9-fallback-与失败处理)）。修改 Provider 的其它配置会清掉它已观测的健康状态。更新流程必须：

1. 读取当前 settings 和 revision，确认目标实例存在。
2. 合并 patch 后完整校验 Profile、Adapter、`base_url`、认证 schema 和 Provider Rules 引用；未知字段拒绝。
3. 使用当前 RPC 调用者 token 执行 `exec_tx` revision CAS。
4. 禁用实例或连接、Profile、Adapter、认证发生变化时，先把旧实例标记为 stopping，停止并等待其定时刷新任务退出，再发布禁用状态或替换后的实例。
5. 构建并原子发布完整 RuntimeSnapshot；迟到的旧 inventory/health 结果不得写入新 generation。

Response 与 `provider.add` 一样返回 `ok`、`provider_instance_name`、写后重新读取的 `settings_revision` 和 reload 结果。前端已有 enable/disable、修改凭据等操作可以保留自己的调用封装，内部统一调用 `provider.update`。

### 4.5 `provider.delete`

用途：对应 `AICCMgr.deleteProvider(id)`。

Request：

```json
{
  "provider_instance_name": "openai-main"
}
```

Response：

```json
{
  "ok": true,
  "provider_instance_name": "openai-main",
  "settings_revision": 13,
  "reload": {
    "ok": true,
    "providers_registered": 1
  }
}
```

事务写入：

1. 读取 `services/aicc/settings`。
2. 遍历统一 `providers[]`。
3. 校验删除目标及 policy 引用，`exec_tx` CAS 写回不再包含该实例的新 settings。
4. reload 应先把旧实例标记为 stopping，向其库存刷新定时任务循环发送 `Stop` 事件，并等待循环优雅退出。
5. 循环退出后从 registry 删除实例，并同步删除或解除其 credential reference；动态 token 只存在内存，无需持久化清理。
6. 原子发布新 registry；停止过程失败时不得留下仍可路由但 settings 已删除的半状态，必须返回可诊断错误。

删除或停用前，界面用 `routing.usecases {"view": "zone", "without_provider": "<name>"}` 取得“没有这个 Provider 时”的用途表，与当前用途表对比，在确认框里列出受影响的用途、由谁接替、哪些会变成未覆盖。

禁用实例以及因 `base_url`、Profile、Adapter、认证等变化而重建实例时使用相同停止协议：先停止旧实例的定时任务，再发布禁用状态或新实例。AICC 服务停止时应向全部 Provider 定时任务循环广播 `Stop` 并等待退出。

未找到时返回：

```json
{
  "ok": false,
  "reason": "provider_not_found"
}
```

### 4.6 `provider.refresh_models`

用途：对应 `AICCMgr.refreshProviderModels(id)`。

Request：

```json
{
  "provider_instance_name": "openai-main"
}
```

Response：

```json
{
  "ok": true,
  "provider_instance_name": "openai-main",
  "inventory_revision": "provider-inventory-3-..."
}
```

第一版实现策略：

- 对齐各 adapter 已有的 `refresh_inventory_once` 语义，执行指定 provider 的真实 inventory refresh。
- 需要把 refresh 能力提升到公共接口，例如在 `Provider` trait 增加 `async fn refresh_inventory(&self) -> Result<ProviderInventory, ProviderError>`，并由 OpenAI / Claude / Gemini / MiniMax / Fal / SN provider 实现。
- refresh 成功后将返回的 inventory 写入 `ModelRegistry`，再触发 route 目录刷新。
- 前端随后会 `refresh()`，因此第一版不必在响应里返回完整 inventory。
- 找不到 provider 时返回 `provider_not_found`。
- 只改了能力（例如发现到的上下文长度）的手动刷新也重建路由。
- 本地模型的实例 `local` 由 `local-models` 服务登记和刷新（[本地模型](local_models.md) §10）：它开始服务后调一次，模型装上、卸掉、换引擎以后再调。

**启动时发现失败的实例。** 开了 `auto_sync_models`、没有上一次成功的库存、启动时的发现失败是 Discovery 或 Credential 类错误（对方没起来、key 不对）时，实例照样登记、没有模型，5 秒后重试，逐次加倍到 5 分钟；第一次成功就重建路由。配置错误、没开自动同步时仍在启动时报错。这样的实例显示为“已登记、没有模型、带最近一次错误”，不是 `provider_configuration_error`。Provider Rules 里没有 `static_inventory_models` 的 Provider（`buckyos-local`、`zone-aicc`、`vllm-omni` 等）没有可退回的静态库存：发现失败就是失败，不会变成“成功、没有模型”，所以启动时的重试和调用方的 `provider.refresh_models` 都能看到它。

### 4.7 `usage.query`

用途：补齐 `getUsageSummary()` / `getUsageTrend()` 的真实数据来源。

Request 直接复用 `buckyos_api::QueryUsageRequest`：

```json
{
  "time_range": { "kind": "last30d" },
  "filters": {},
  "group_by": ["provider_model"],
  "time_bucket": "day",
  "output_mode": "summary"
}
```

Response 直接复用 `buckyos_api::QueryUsageResponse`：

```json
{
  "total": {
    "total_requests": 10,
    "input_tokens": 1000,
    "output_tokens": 500,
    "total_tokens": 1500,
    "consumed_request_units": 10,
    "finance_totals": [
      { "amount": 0.0123, "currency": "USD" }
    ],
    "finance_complete": true
  },
  "grouped": [],
  "buckets": [],
  "events": []
}
```

实现要求：

- 从 `AIComputeCenter::usage_log_db()` 获取 DB。
- DB 未初始化时返回空 aggregate，不报错，避免首页不可用。
- UI 的 `UsageSummary` 应优先使用 `usage.query` 的 summary / grouped / bucketed 结果；时间范围由前端按浏览器时区换算成 `explicit` 的 `start_time_ms` / `end_time_ms` 传给后端，避免依赖服务端本地时区。
- `Usage Detail` 原始事件用 `output_mode=page` + `limit` + `cursor` 分页加载：只查当前页和匹配条数（`total_count`），不算总计；不应为了前端分页或统计一次性加载全部事件。
- 分组用 `output_mode=groups` + `group_by` + `group_limit` / `group_offset` 分页，只返回这一页分组（按总 Token、请求数从大到小，再按分组值），还有下一页时带 `next_group_offset`。`summary` 里的分组同样分页，默认和上限都是 1000 组。
- `page` 和 `groups` 不返回 `total`；需要总计时单独发一次不带 `group_by` 的 `summary`。
- 聚合里的 `dimensions` 按 `AiUsage` 字段名累加各计量维度（缓存 / 推理 / 各模态 Token、图片张数、参考图、字符、音视频秒数、计算秒数、百万像素），只含有事件上报过的维度。
- 事件响应的 `execution_states` 按本页的 `event_id` 给出关联任务的当前执行状态。缺少关联执行记录时，该事件的状态显示为未知。
- `Usage Detail` 的 Provider / Model / App 筛选应通过 `provider_instance_names`、`provider_instance_query`、`provider_models`、`provider_model_query`、`caller_app_ids`、`caller_app_query` 下推到后端；数组字段表示多选精确匹配，`*_query` 表示前端输入框的模糊匹配文本。
- `time_bucket` 支持 `five_minutes`、`hour`、`day`，按 Unix 时间对齐分桶；`explicit` 查询区间为 `[start_time_ms, end_time_ms)`，边缘桶只统计区间内事件。`buckets` 仅返回有事件的桶，前端按需补零。
- `filters.fallback_only = true` 只返回由用途的“不可用时”策略切换而来的用量；这类事件带 `fallback_from`（被替换的精确模型），用量记在实际执行的模型上。
- 聚合的 `total_tokens` 逐事件优先使用已上报总量（包括显式的 `0`）；事件未上报总量时累加其输入与输出 Token，缺失的单项按 `0` 计算。该规则统一适用于 `total`、`grouped` 和 `buckets`，原始事件保留上报值。

建议前端调用（首页各部分各自加载、各自重试）：

- 总计与趋势：`time_range.kind=explicit`, `time_bucket=day`, `output_mode=summary`；今天、本月各一次不带分组的 `summary`。
- 分类：每个维度一次 `output_mode=groups`，模型 / Provider 首批 `group_limit=20`，按需用 `next_group_offset` 加载更多。
- 明细：`output_mode=page`；筛选后的合计另发一次带同样 `filters` 的 `summary`。
- Desktop 系统状态：Token 柱状图使用 `time_bucket=five_minutes`，读取各桶的 `aggregate.input_tokens` / `aggregate.output_tokens`；最近 1、5、24 小时总量分别用对应 `explicit` 区间的 `total`。管理员可指定 `zone_wide=true` 查看整个 Zone，默认仅统计当前租户。

### 4.8 `metadata_feed.status` / `metadata_feed.check_now` / `metadata_items.list`

AICC 的 Model Driver metadata、官方 Provider Rules、价格项、Known Provider 与默认逻辑树由通用组件[配置订阅 `config_feed`](../arch/config_feed.md)（命名空间 `aicc`）获取、验签与合成；AICC 只把组件的状态和生效配置原样暴露出来，不另做一套更新状态机。三个方法都没有参数（`{}`，未知字段按请求解析错误拒绝）：

| 方法 | 权限 | 返回 |
| --- | --- | --- |
| `metadata_feed.status` | 读 `obj://config/services/aicc/info` | `MetadataFeedStatus` |
| `metadata_feed.check_now` | 写 `obj://config/services/aicc/settings`（管理员） | `MetadataFeedCheckNowResponse` |
| `metadata_items.list` | 读 `obj://config/services/aicc/info` | `MetadataItemsListResponse` |

`metadata_feed.status` Response：

```json
{
  "generation": 42,
  "feed": {
    "namespace": "aicc",
    "compat_version": 1,
    "generation": 42,
    "sources": [
      { "url": "https://buckyos.org/config_feed", "origin": "default", "enabled": true,
        "channel": "stable", "interval_secs": 21600,
        "last_success_at": 1796000000, "last_failure_at": null, "last_error": null,
        "consecutive_failures": 0, "next_check_at": 1796021600, "last_result": "unchanged" }
    ],
    "publishers": [
      { "did": "did:web:buckyos.org", "origin": "default", "trust": 100, "trust_in_effect": 100,
        "key_ids": ["did:web:buckyos.org#feed-1"],
        "snapshot": { "iat": 1795990000, "exp": 1798582000, "obj_id": "cfgfeed:…", "items": 41 },
        "expired": false, "last_rejection": null }
    ],
    "conflicts": [], "unselected": [], "last_compose_error": null, "settings_error": null,
    "startup": "saved_state"
  },
  "providers": [
    { "provider_instance_name": "openai-main", "metadata_applied_seq": 41, "routable": true,
      "last_error": "inventory refresh failed: …" }
  ]
}
```

- `generation` 是当前生效配置的代数，只在合成结果的内容摘要变化时加 1；Provider 收敛只看它，`metadata_applied_seq` 小于它的 Provider 就是还没跟上（`last_error` 是最近一次收敛失败的原因）。没跟上的 Provider 保留旧库存，继续可路由。
- `feed` 是 `config_feed::FeedStatus` 的 JSON，字段见组件文档 §7：`compat_version` 是这个 AICC 所订阅的兼容版本，取自编进二进制的布局文件（[config_feed.md §13](../arch/config_feed.md#13-兼容版本)；1 是不带版本的原地址，N ≥ 2 取 `/aicc/v<N>/<channel>/snapshot.jwt`，Desktop 的订阅卡在不小于 2 时显示它）；每个订阅地址的来源（`default` / `system` / `local_test`）、最近成功和失败时间与原因、下次检查时间；每个发布者的信用（`trust` 按最近读到的信用表，`trust_in_effect` 是生效配置合成时用的）、已接受快照的 `iat` / `exp`、是否过期、最近一次拒收；冲突、合成失败、信用表读取错误和启动方式。

`metadata_feed.check_now` 立即拉取所有启用的地址并合成一次，也用来让信用表或订阅地址的修改立刻生效（否则等下一次定时拉取）。Response：`{ "report": <config_feed::CheckReport>, "status": <MetadataFeedStatus> }`，`report` 给出逐个地址的结果（`not_published` / `unchanged` / `accepted` / `rejected` / `merge_rejected` / `fetch_failed` / `store_failed`）、前后 `generation` 和 `compose_error`。

`metadata_items.list` 列出生效配置的每一项。Response：

```json
{
  "generation": 42,
  "items": [
    { "kind": "model_driver", "id": "openai", "obj_id": "cfgitem:…", "iat": 1795990000,
      "schema_version": 1, "origin": { "type": "local", "layer_id": "system_config" }, "trust": 1000,
      "shadowed": [
        { "origin": { "type": "publisher", "did": "did:web:buckyos.org", "snapshot_iat": 1795990000 },
          "trust": 100, "iat": 1796300000, "obj_id": "cfgitem:…", "schema_version": 1,
          "reason": { "reason": "local_override" } }
      ] }
  ]
}
```

`kind` 是 `model_driver`、`provider_rules`、`provider_pricing`（只来自订阅，不预装）、`known_provider`、`logical_tree`；`origin.type` 是 `preinstalled`、`publisher`（`did`、`snapshot_iat`）或 `local`（`layer_id`：`local` 为节点目录 `etc/aicc/driver_metadata/local`，信用 900；`system_config` 为 key `services/aicc/driver_metadata`，信用 1000）；`shadowed` 是被它遮住的候选及原因。Desktop 用它提示“本地覆盖遮住了更新的官方版本”。

信用表（`system/publisher_trust`）和订阅地址列表（`system/config_feed/sources`）是所有使用 `config_feed` 的服务共用的系统配置，不在 AICC 里改：管理员通过 control_panel 的 `config_feed.publishers.get/set`、`config_feed.sources.get/set`（Desktop 设置 › 配置订阅）读写，见[组件文档 §12](../arch/config_feed.md#12-管理)。

Rust 契约统一定义在 `buckyos-api::aicc_client` 的 `MetadataFeedReq`、`MetadataFeedStatus`、`MetadataProviderStatus`、`MetadataFeedCheckNowResponse`、`MetadataItemsListResponse` 和 `AiccClient` / `AiccHandler` 中；`feed`、`report` 和 `items[]` 是 `config_feed` 类型的 JSON，客户端按组件文档解析。

### 4.9 `service.reload_settings`

`service.reload_settings` 是唯一的 settings reload 入口。`buckyos-api::aicc_client` 直接更新为调用该 method；删除 `reload_settings` 旧接口以及 `reaload_settings`、`service.reaload_settings` 等错误拼写。

状态：保留。

管理写接口默认在写成功后内部调用 reload。仍保留显式 reload，用于调试和外部工具修改 `services/aicc/settings` 后手动刷新。

AICC 之外也有人写这个 key：调度器每轮校正托管的 SN Provider。AICC 每 30 秒读一次 `services/aicc/settings`，版本和正在用的不一样就走同一套加载流程（`AiccService::load_stored_settings`、`follow_stored_settings`），不用重启；读不懂的配置保持原来的运行状态并在日志里报一次。

## 5. Routing 配置管理

### 5.1 `routing.get` / `routing.update`

`routing.get` 返回当前 settings revision、完整 `AiccRouteOverlay`，以及当前 Registry 对每条路由调整命令的应用结果 `command_status`（`command`、`matched_items`、可选 `stale_reason`）。`routing.update` 使用调用方读取到的 revision 做 CAS，只替换请求中出现的字段：`provider_weights` 和/或 `routing_commands`，其它系统级 routing 字段（含用途表的管理员层 `usecases`）保持不变；两者都缺省时返回 `invalid_request`。改用途用 `routing.usecase.set`（§5.4）。

`routing.update` request：

```json
{
  "settings_revision": 12,
  "provider_weights": {
    "openai-main": 1.5
  },
  "routing_commands": [
    {"kind": "vendor_factor", "vendor": "claude", "factor": 1.5},
    {"kind": "spec_factor", "spec": "llm.gpt-pro", "factor": 0.8},
    {"kind": "model_factor", "vendor": "openai", "model": "gpt-5.6-sol", "factor": 2.0},
    {"kind": "item_weight", "path": "llm.chat", "item": "gpt-pro", "weight": 3.0}
  ]
}
```

`provider_weights` 与 `routing_commands` 都采用完整替换语义，不是 patch；空 map/空数组表示清空。revision 不匹配时返回 `settings_revision_conflict`，并在 `details.expected_revision`、`details.actual_revision` 中返回冲突双方版本。

#### 路由调整命令

逻辑目录树会随 metadata、inventory 刷新自动重建，因此 UI 的路由调整不直接改写目录，而是保存为 `AiccRouteOverlay.routing_commands`。Registry 每次构建（所有 overlay 层合并之后、校验之前）都会重新应用这些命令：

- `vendor_factor` / `spec_factor` / `model_factor`：权重系数，默认 1.0，与匹配 item 的权重相乘；多条系数可叠乘。item 的目标是规格目录（由规格所属 model driver 判定厂商）、或其可达 exact model 全部属于该厂商/模型时匹配。只有同一父目录下的相对权重有意义，因此对同一厂商的全部兄弟项一起乘以系数不会改变它们之间的选择。
- `item_weight`：手工模式，直接把 `path` 目录下名为 `item` 的子项权重设为 `weight`，在全部系数之后应用，因此覆盖系数结果。
- 命令引用的对象（厂商、规格、模型、目录或子项）在当前目录树中不存在时，命令不生效也不导致构建失败，`command_status.stale_reason` 给出原因，并产生 `routing_command_stale` 事件；对象恢复后自动重新生效并产生 `routing_command_recovered` 事件。
- 被命令修改的 item 的 `weight_source` 为 `routing_command`，`default_weight` 保持原默认值。

### 5.2 `routing.preview`

对逻辑目录执行与真实请求相同的两阶段路由（不调用 Provider、不记录 session 历史），用于 UI 观察和测试当前路由配置；用途路径与 `routing.usecases` 共用 `view` 视角及权限，支持 `self`（默认）、`zone`、`group:<id>` 和 `app:<app_id>`。request：`{"view": "self", "paths": [...], "explain": false}`，`paths` 为空时预览全部逻辑目录。response 为 `settings_revision` 和 `entries`，每项包含 `path`、`api_type`、`kind`（`task` 用途目录 / `spec` 规格 / `family` 模型家族 / `directory` 其它目录）、`available`、`selected_exact_model`、`error`；`explain=true` 时额外返回完整路由 trace（`logical_expansion`、`ranked_candidates`、`filtered_candidates`、`usecase`、`fallback`、`scheduler_profile` 等）。`models.list` 的 `logical_definitions` 同样带 `kind`。

### 5.3 `events.list`

返回 AICC 值得关注的系统事件，供 AI Center 首页展示。request：`{"limit": 50}`（上限 200）。response：`events`（最新在前的事件历史，内存环形缓冲，最多 200 条，服务重启后清空）和 `active_warnings`（当前仍未解决的告警，例如失效的路由调整命令）。事件字段：`event_id`、`created_at_ms`、`level`（`info`/`warning`/`error`）、`kind`、`message`（英文兜底文案，UI 按 `kind` 本地化）、`details`。当前 `kind`：`routing_command_stale`、`routing_command_recovered`、`routing_commands_updated`、`registry_build_failed`、`registry_recovered`、`usecase_updated`、`usecase_model_missing`、`usecase_model_recovered`、`unavailable_fallback`、`provider_marked_faulty`、`provider_fault_cleared`。

### 5.4 用途表、路由策略组与 App 绑定

所有能使用 AI 的用户都能调用，每个用户只能看、改自己的用户层、策略组和绑定；写管理员层（`target: "zone"`）、看 `view: "zone"` 和 `without_provider` 需要管理员。字段与语义见 [aicc_router.md §12](aicc_router.md#12-控制面设计)：

- `routing.usecases {view?, without_provider?}`：对某个视角生效的用途表（29 个用途加 `llm.fallback` 一行），每行给出当前模型、来源层、各层的值与锁、`on_unavailable` 及其来源、“不可用时会换到谁”、覆盖状态与原因；`revision` 是改这个视角那一层时要带的版本。`default_tree {kind, publisher?, layer?, iat}` 说明“默认”这一层（生效配置里的 `logical_tree`）来自哪里：`kind` 为 `preinstalled`、`publisher`（带发布者 DID）或 `local`（带本地层 `local` / `system_config`，`iat` 为 0），`iat` 是发布时间（秒）；用途卡片的“来源”是“默认”时据此标出预装、哪个发布者或本地覆盖及发布日期。
- `routing.usecase.set {target, usecase, model?, on_unavailable?, enabled?, clear?, revision}`：改一格。`target: "zone"` 写 settings 的 `routing.usecases`（与 Provider 写接口相同的 CAS 与 reload，记 `usecase_updated` 事件），`user` / `group:<id>` 写 AICC RDB；版本不符返回 `settings_revision_conflict`。
- `routing.groups.*`、`routing.bindings.*`：策略组的增删改与 App 绑定；删除策略组同时删除它的 App 绑定。

## 6. system_config 事务模型

所有 settings 写接口使用同一套流程：

```text
load settings with revision
  -> validate request
  -> build next settings json
  -> exec_tx update services/aicc/settings with main_key revision
  -> reload settings
  -> return result
```

伪代码：

```rust
let config_client = runtime.get_system_config_client().await?;
config_client.set_context(RPCContext {
    token: req.token.clone(),
    ..Default::default()
}).await?;
let current = config_client.get("services/aicc/settings").await;
let (mut settings, version) = match current {
    Ok(value) => {
        let StoredAiccSettings::V1(settings) = serde_json::from_str(&value.value)?;
        (settings, value.version)
    }
    Err(KeyNotFound(_)) => (json!({"providers": []}), 0),
    Err(err) => return Err(...),
};

mutate_settings(&mut settings)?;
let document = serde_json::to_string_pretty(&StoredAiccSettings::V1(settings))?;

let mut tx = HashMap::new();
tx.insert(
    "services/aicc/settings".to_string(),
    if version == 0 {
        KVAction::Create(document)
    } else {
        KVAction::Update(document)
    },
);

let main_key = if version == 0 {
    None
} else {
    Some(("services/aicc/settings".to_string(), version))
};
config_client.exec_tx(tx, main_key).await?;
let next = config_client.get("services/aicc/settings").await?;
```

注意：写接口必须使用当前 RPC request 的 token 设置 `SystemConfigClient` context，不能使用 AICC 服务自己的 service token 代写。否则会绕过 system_config 对 `services/aicc/settings` 的 RBAC。

并发冲突：

- 若 `exec_tx` 返回 revision mismatch，AICC 管理接口返回 `settings_revision_conflict`：和所有 AICC 错误一样是 kRPC 详细错误，`data.details` 带 `expected_revision` / `actual_revision`，前端按 `code` 判断，不解析文本。
- 前端应提示用户刷新后重试。
- `settings_revision` 来自写后重新读取 `services/aicc/settings` 的 `version`，不能使用 `exec_tx` 返回值；当前 `SystemConfigClient::exec_tx` 不返回新 revision。

## 7. 前端映射建议

`BuckyOSAiccProvider` 写接口替换为：

| 前端方法 | 后端 method |
| --- | --- |
| `fetchSnapshot()` | `models.list` |
| `addProvider(draft)` | `provider.add`，成功后 `refresh()` |
| `deleteProvider(id)` | `provider.delete`，成功后 `refresh()` |
| `refreshProviderModels(id)` | `provider.refresh_models`，成功后 `refresh()` |
| `probeProvider(baseUrl, apiKey)` | `provider.probe` |
| `validateConnection(draft)` | `provider.validate` |
| `previewProviderRules(provider, catalog, modelIds)` | `provider.preview_rules` |
| `getUsageSummary()` | 基于缓存的 `usage.query` 结果 |
| `getUsageTrend()` | 基于缓存的 `usage.query` 结果 |

`provider.add` 不需要直接返回 `ProviderView`。前端可以按现有模式在写成功后调用 `models.list`，再由 `toStoreSnapshot()` 生成最终 UI 状态。

## 8. 权限与安全

1. Provider 写接口要求调用者有 `services/aicc/settings` 写权限。
2. Provider 写接口必须使用 request token 调 system_config；AICC 服务身份只用于 reload 自身 settings，不用于替调用者写配置。
3. `provider.probe`、`provider.validate` 不落盘，但会使用用户传入 token 访问外部 endpoint，应限制日志脱敏。
4. 所有日志必须复用 `redact_settings_for_log()` 的规则，至少脱敏 `api_token`、`api_key`、`authorization`。
5. `models.list` 不返回明文 API Key。
6. 静态 API Key 使用 Provider Instance 的 `inline_secret`；外部 Secret Store 使用 `secret_ref`；动态登录使用 `runtime_ref`，换取的动态 token 只保存在 SN 动态登录行为的运行时凭据缓存，不写回 system-config。
7. SN 动态登录、刷新与认证错误必须在 SN 动态登录行为中处理，不能进入 OpenAI 客户端。

## 9. 实现入口建议

主要改动文件：

- `src/frame/aicc/src/main.rs`
  - 增加 method const。
  - 在 `AiccHttpServer::handle_rpc_call()` 中优先 dispatch 管理接口。
  - 新增 provider settings 读写 helper。
- `src/frame/aicc/src/aicc.rs`
  - 在 `Provider` trait 暴露 `refresh_inventory`，并在 registry / model_registry 中提供按 `provider_instance_name` 刷新并 apply inventory 的方法。
  - 暴露 usage query helper，如不方便可先放在 `main.rs` 调用 `usage_log_db()`。
- `src/frame/aicc/src/openai.rs`、`src/frame/aicc/src/claude.rs`、`src/frame/aicc/src/gemini.rs`、`src/frame/aicc/src/minimax.rs`、`src/frame/aicc/src/fal.rs`、`src/frame/aicc/src/sn_ai_provider.rs`
  - OpenAI、Claude、Gemini 按 API 代际分别提供专门实现和测试；官方 Profile 只默认新接口。
  - 旧接口 Adapter 与新接口 Adapter 平级，只共享协议中立底层组件，不共享 endpoint 分支或 fallback 状态机；每个历史 API 代际只实现一份共享 Adapter。
  - SN 直接使用 OpenAI 族的标准客户端，静态 API Key/动态登录认证只在 SN 动态登录行为中实现。
  - 其他内置兼容渠道可以与 SN 一样建立差异层，但多个派生 Adapter 应复用同一个基础/历史 Adapter，不在基础 Adapter 中增加 Provider 分支，也不复制 wire protocol。
  - 实现 `Provider::refresh_inventory`，复用现有 `refresh_inventory_once` 逻辑。
- `src/kernel/buckyos-api/src/aicc_client.rs`
  - 可选：补齐 typed client method。若只供 desktop web 直接用 raw kRPC，第一版可以不改。
- `src/frame/desktop/src/api/aicc_mgr.ts`
  - 接入新增 method。
  - `WizardDraft` 或提交 payload 需要带唯一 `provider_instance_name`。
  - usage 需要异步刷新缓存，不能继续用同步空值长期占位。

## 10. 验证计划

最小验证：

```bash
cd src
cargo test -p aicc
uv run buckyos-build.py --skip-web
```

接口级验证：

1. 启动 DV 环境。
2. 调 `models.list`，确认 existing providers 正常返回。
3. 调 `provider.validate`，确认不写 `services/aicc/settings`。
4. 调 `provider.add`，确认 `services/aicc/settings` 发生一次事务更新，随后 `models.list.providers` 出现新 provider。
5. 连续添加多个同 Profile Provider Instance，确认凭据和 inventory 不互相覆盖。
6. 调 `provider.refresh_models`，确认执行指定 provider 的 inventory refresh，不只是全量 reload。
7. 分别禁用、删除、替换 Provider 以及停止 AICC 服务，确认都向对应库存刷新定时任务循环发送 `Stop`、等待优雅退出，且退出后没有孤儿定时器或迟到的 inventory/health 写入；删除时再确认实例及其 credential reference 被清理。
8. 调 `usage.query`，确认没有 usage db 时返回空 aggregate，有 usage db 时能返回 summary / bucket。
9. 使用无 `services/aicc/settings` 写权限的普通 token 调 `provider.add/delete`，确认被 system_config 拒绝。

风险：

- 本版本改动 Provider settings schema，是明确的 breaking change；实现时必须同步更新所有 parser、默认配置和测试数据。
- 派生 Adapter 若把厂商分支下沉到基础 Adapter，会重新形成不可拆除的历史负担；代码评审和删除性测试必须阻止该情况。
- 动态 token 刷新需要处理并发合并、过期和认证失败，但这些状态不能污染持久 catalog 或 inventory。
- `provider.refresh_models` 需要把现有私有 `refresh_inventory_once` 抽成 trait 能力，涉及所有 Provider Adapter。

## Custom Provider 实例规则编辑

PC 的自定义 Provider 详情新增“模型规则”页；手机不展示或挂载编辑器。页面以 provider.list 的 discovered_model_ids 展示去重的发现模型，包括被 exclude_models 禁用、未识别或能力被滤除的条目，按启用优先、模型名升序排列，支持名称包含检索和每页 10/20/50/100 条。分页、检索使用同一次快照，不逐模型请求 RPC。

ProviderInstanceRules.catalog 保存完整的 Provider Rules catalog，仅允许用于 custom。格式复用 [Provider Profile schema](provider_profile_schema.md)：协议映射为 models / patterns 的 operations；目录不带价格（`model_pricing` 已删除，导入或保存带它的目录都会被拒绝）。思考档位沿用现有 variants 数组；逐模型修改通过 match.provider_model_id 指定端点模型，不导出 model_variants。修改某模型时，将其从共享规则的匹配范围排除，再加入该模型启用的档位规则；全部关闭时不加入新规则，其他模型的匹配和参数保持原样。别名使用 model_driver_overrides；用途仍为 server_default_routes，表示基础模型使用上游默认思考参数参与明确的 LLM task。

编译时为每个实例生成独立规则索引，复用现有 schema、条件编译和引用校验，不修改共享预制 rules。实例的价格只来自发现接口的实时价（custom 实例没有价格项，不会有比例价）。管理面额外返回不含凭据的 rules_catalog 和逐模型 resolved_model_rules。rules_catalog 仅返回该实例保存的目录，或实例显式绑定的 provider_rules_id 对应目录；未绑定规则时为空，不能根据协议族补入内置目录。resolved_model_rules 从实例模型 inventory 读取实际操作和价格，思考档位仅返回该实例已发布的档位映射；未配置且未发现的价格为空。页面使用这些实例值展示有效结果，接口默认值标注为默认，不写成显式覆盖；导出/保存仅包含实例的配置规则，不导入无关模型、默认映射或内置参考价。首次保存后，该快照成为实例的显式目录，后续预制目录更新不会覆盖它。

进入编辑时冻结本地草稿；“结束编辑并生效”通过已有 provider.update 提交完整 instance_rules，携带 settings revision 做 CAS。成功完成校验、重新加载和回读后退出编辑；失败保留草稿和错误。取消不提交。切换详情页内其他标签保留编辑器草稿。

预览、复制和导入/导出统一使用现有 `*.provider.json` 目录格式，不增加外层格式。导出文件名为 `<provider_instance_name>.provider.json`，示例：

    {
      "format": "buckyos.aicc.provider-rules-catalog",
      "schema_version": 1,
      "schema_revision": 1,
      "revision_seq": 1,
      "provider_profile_id": "custom",
      "model_driver_overrides": {},
      "server_default_routes": {},
      "models": [],
      "patterns": [],
      "variants": []
    }

规则里用到规则级 `protocol_adapter_id` 或 `<客户端>/<operation>` 限定写法时，保存会把 `schema_revision` 提到 2。

用途列表写入目录的 `server_default_routes`，按端点模型 ID 映射到明确的 LLM 任务数组；Rust 库存构建和调用降级均读取该配置。实例显式用途配置优先于目录。模型启停沿用 `models[].exclude`，实例别名合并到 `model_driver_overrides`。除 JSON 文件外，也可在编辑模式选择与向导相同的 Channel preset rules 并点击“导入内置规则”，以替换当前草稿；导入期间不切换实例的连接参数或 adapter。可直接导入现有内置 `*.provider.json`，没有声明的可选数组按空值处理；条件规则、请求规则等未编辑字段完整保留。

文件仅包含 Provider 规则，不含实例身份、URL、凭据、API Key 或实例地域策略。导入保留当前实例的连接和地域设置，上限 5 MB，只更新草稿；正式生效前仍执行相同服务端校验。顶部“模型列表 / 完整配置 JSON”切换展示模型摘要或整份规则目录，不再提供逐列预览。编辑中 JSON 展示完整草稿，包含无效字段时显示错误，不展示过期结果。

本地 inventory 缓存同时保存实例规则指纹；修改实例规则后发生发现失败时，不允许回退到旧规则构造的模型目录。规则未变的既有缓存回退仍可使用。

Provider 实例被停用或未加载时，管理快照可从该实例最近一次 inventory 缓存读取已发现 ID，供规则页继续编辑；不会用缓存中的旧操作、档位或价格替代当前配置，也不会自动启动 Provider 或调用上游。


### 结构化模型参数编辑

列表的用途、协议映射和思考档位以最多两项的紧凑列表展示，更多项从右侧固定的“配置参数”按钮进入单模型侧栏查看。宽面板使用表格，桌面窗口内可用宽度不足时按容器宽度改为模型摘要卡片，确保用途、协议、档位和价格均可见，不要求横向滚动才能看到参数。侧栏修改保留在页面草稿，返回列表不触发生效；页面级“结束编辑并生效”仍统一保存，取消丢弃整轮草稿。手机继续不挂载此模块。

编辑选项复用 models.list 的内置模型 metadata 与 logical_definitions，以及 protocol_adapter.list 的导出接口和 default_operations，按需批量查询两次，不逐模型查询。用途仅允许 kind=task 且 api_type=llm 的定义；direct-only 模型不允许绕过规格准入。内置模型按 alias 或实例解析出的 model_driver/origin_model_id 匹配，读取 api_types 与 llm.supported_efforts；无法识别时先修正别名。查询 metadata 仅获取能力范围，不导入厂商价格或 provider_options 模板。

ProtocolAdapterView.default_operations 按运行时相同的操作解析器返回每个 api-type 的默认接口；缺少可确定默认值时省略该项，由服务端解析或要求显式配置。每个模型可以选规则级客户端（`protocol_adapter_id`，不选时是实例默认客户端），接口下拉只列实例客户端集合中支持所选 api-type 的绑定，属于其它客户端的绑定写成 `<客户端>/<operation>`。未设置覆盖时使用默认接口，清除覆盖不禁用能力；能力禁用写入 remove_api_types。高级 request_rules 按 api_type 维护 defaults/set/remove/when，编辑其中一个作用域时保留全局及其他 api_type 的规则；模型整体规则也可通过高级 JSON 编辑。

自定义 Provider 不再按协议族自动补思考档位。只有显式绑定的规则或实例目录中存在对应 effort 的 provider_options 映射，才发布该思考变体；直接调用未配置的变体同样失败。侧栏按 supported_efforts 列出开关，显式空对象也是已配置；取消后在标准 variants 中移除该模型对应档位，并用 match 排除共享规则对该模型的继承。native 继续表示基础模型原生行为，不产生 reasoning 变体。


导入规则草稿后，页面调用 `provider.preview_rules`，提交当前实例名、完整 rules_catalog 和发现模型 ID 集合。该管理 RPC 要求 settings 写权限，使用现有 Rust 目录编译器与运行时相同的模型身份、精确/通配规则、思考档位和价格解析器，批量返回 resolved_model_rules；不修改配置、缓存或运行时，不调用上游。JSON 文件和内置预设导入共用此流程，预览解析失败时保留原草稿。原始 JSON 仍保留通配规则，不展开写成每模型覆盖。未知原厂模型仍能展示匹配的协议规则，但不伪造身份、思考档位、用途或价格。


Provider 文件字段保持原 schema 的名称、值类型及嵌套结构：operations 留在 models/patterns，request_rules 保留 when/defaults/set/remove/canonical_fields，能力移除使用 remove_api_types/remove_features，思考映射使用 variants。编辑器里的价格只读，显示该实例 inventory 的实际价格（实时价，或第一次拉取订阅后的官方比例价），按 Provider 的币种、每 token 单价原样显示，不换算。导入时只作结构检查，最终由同一 Rust schema 编译校验；revision_seq 超出 JavaScript 安全整数范围时拒绝导入，避免静默改值。

管理快照返回保存的原始实例规则目录，未保存时返回显式绑定的预设；保留 provider_profile_id 和 schema/revision 字段，不把文件标识重写成 custom。实例的 provider_profile_id 和自定义实例的客户端列表 protocol_adapters 继续由实例连接设置管理。实例编译器内部隔离规则 ID，不影响文件回读。没有显式用途配置时，不自动补写 server_default_routes 空对象；该字段是本次新增的可选目录字段，并非 operations 的另一种名称。回归对 15 份内置 *.provider.json 的全部原有字段逐项检查导入导出后的 JSON 值与结构。
