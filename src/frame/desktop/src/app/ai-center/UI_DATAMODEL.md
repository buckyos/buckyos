# AI Center UI DataModel

## Overview

AI Center management and inference use `/kapi/aicc`. Playground local files use the WebSDK NDM import API before an inference request. Provider setup is driven by `provider.catalog` and `protocol_adapter.list`; Provider instances, models, routing, usage, and traces use their corresponding AICC management methods. AI Center does not read or write system-config or control-panel AICC helpers.

## Provider setup

```ts
interface ProviderSetupCatalog {
  generation: number // the metadata generation the catalog was built from
  providers: KnownProviderProfile[]
  protocol_clients: ProtocolClientOption[] // custom-selectable clients with their default_base_url
}

interface WizardDraft {
  provider_instance_name?: string
  provider_profile_id: string | null
  display_name: string
  base_url: string
  operation_base_urls: Record<string, string>
  protocol_adapters: { id: string; base_url?: string; credential?: { kind: 'bearer' | 'named_header'; header_name?: string } }[]
  custom_mode?: 'probe' | 'advanced'
  probe?: ProviderProbeResult // the last provider.probe of base_url + api_key
  probe_confirmed?: boolean
  manual_models?: string[]
  region?: string
  workspace?: string
  account?: string
  policy_region?: string
  auth_mode: 'api_key' | 'dynamic_login'
  api_key: string
  credential_optional?: boolean
  auto_sync_models: boolean
  discovery_behavior_id?: string
  selectable_inventory_models?: string[]
  selected_inventory_models?: string[]
}
```

`provider_profile_id`, `protocol_adapters`, `base_url`, and `operation_base_urls` are contract fields. `protocol_adapters` is written only for custom providers; a Known Provider's protocol clients come from its catalog entry: the default `protocol_adapter_id` followed by the ordered `extra_protocol_adapters` (`KnownProviderProfile.extra_protocol_adapters`). `operation_base_urls` maps an operation such as `tts.unidirectional` to the endpoint used instead of the provider's default `base_url`. `ui_hints` is extensible. `display_name` is UI-only. For built-in profiles the protocol clients, default URLs, and optional/required region, workspace, and account fields are selected by the catalog. The UI presents `base_url` as an editable combobox backed by catalog `region_base_urls`: its independent dropdown always shows every configured endpoint regardless of the current text; selecting one updates both `base_url` and `region`, while a custom URL sets `region` to `unknown`. Each `operation_base_urls` value uses the same editable-combobox behavior and at minimum lists its configured default so it can be restored after manual editing. Optional workspace/account fields are shown and become required only when the selected base or operation URL contains the corresponding placeholder. The catalog region `default_value` is the broadest applicable endpoint and is selected initially; even a single configured endpoint remains available as a reset choice. `policy_region` is the separate residence/account-policy dimension and never changes a URL. The Add Provider page groups the catalog by `ui_hints.category` (cloud providers, self-hosted and gateways) and ends with the custom “other compatible endpoint” card. A custom provider has an editable, required `base_url`, an optional key, and an explicit ordered client list, the first being the default; the instance uses exactly those clients. Probe mode (the default) calls `provider.probe` with the Base URL and key and shows each client's status (`present`, `unauthorized`, `absent`, `unknown`) with its HTTP evidence; present clients are preselected, unknown or refused ones are marked “Needs confirmation” and must be acknowledged before the draft is valid, and a recognized gateway offers to switch to its Profile, keeping the Base URL and key. Editing the Base URL or key discards the probe. Advanced mode lists the clients by hand from `protocol_clients`, each with an optional base template (`{base}`, `{origin}`) and credential form, plus model names for an endpoint without a model list, sent as the `discovery` snapshot. Both modes produce the same `protocol_adapters`. A custom instance's client list is read-only afterwards: changing it means deleting and adding the Provider again. The optional advanced section is the final Connection field and only selects Channel preset rules. Detailed alias/task/protocol/effort/price edits belong to the PC-only Provider rules tab; the wizard leaves hidden overrides unset so the selected catalog supplies them.

Profiles may declare `ui_hints.selectable_inventory_models` — an ordered `[{ id, label }]` list — when account entitlement cannot be inferred reliably. The Wizard inserts a **Models** step between *Connection* and *Validation* and lists every entry pre-selected, with select-all/clear shortcuts. For `catalog-only` profiles the reviewed subset is written to `instance_rules.enabled_inventory_models`, so only selected static models join the inventory. For profiles with live discovery, unselected entries are written to `instance_rules.exclude_models`; `enabled_inventory_models` is omitted so first-party and other discovered models outside the selectable list remain published. Profiles without `ui_hints.selectable_inventory_models` skip the step entirely.

`provider_profile_id` is an open catalog identity. The UI preserves IDs introduced after the desktop build and does not maintain a Provider allowlist. Only Protocol Adapter implementations remain client-version capabilities.

Catalog loading has distinct loading, error/retry, empty, and success states. One Wizard open issues one catalog request and one adapter-registry request; it does not perform per-profile reads.

The first Wizard step offers **SN Router** as a one-click entry, above the catalog groups, when the Zone has an SN (`zone.devices.list` → `sn`, the same read the BuckyOS AICC connection step uses for the owner DID) and `provider.list` has no instance named `sn-aicc-provider`. There is nothing to fill in. The UI builds the draft itself — `provider_profile_id: 'zone-aicc'`, `provider_instance_name: 'sn-aicc-provider'`, `auth_mode: 'dynamic_login'`, `base_url: https://<sn>/kapi/aicc`; the write payload derives the login endpoint `https://<sn>` from the base URL as for any `zone-aicc` dynamic login — runs `provider.validate` so a refusal carries the SN's own reason, and then follows the review step's path: `provider.add`, default access, and the created panel. A failure is shown inside the entry. The `sn` profile (the SN's own protocol) is not offered in the Wizard; instances of it are still listed.

## Provider instances and conflicts

`provider.list` supplies every enabled and disabled instance plus `settings_revision`. Provider updates and routing updates use this revision for CAS. `settings_revision_conflict` causes the store to reload the latest snapshot before the UI asks the user to retry. Credentials are write-only and represented in the UI only by `credential_configured` and `auth_mode`.

```ts
interface ProviderView {
  config: ProviderConfig
  inventory: ProviderInventory
  status: ProviderStatus
  account: ProviderAccountStatus
  upstream?: ProviderUpstream
}

interface ProviderUpstream {
  state: string // 'ready' | 'pending' | 'switching' | 'blocked' | 'ineligible'; a newer SN may send another
  base_url?: string // the AICC that really serves this Zone; only with 'ready'
  recharge_url?: string
  manage_url?: string
  message?: string // the SN's own text for a state that is not ready
}
```

`upstream` is what the SN last said about this Zone's AI access. `provider.list` sets it only on a `zone-aicc` instance whose configured address is an SN that answered, also while that instance has no model. The UI keeps `recharge_url` and `manage_url` only when they are `https://`.

The managed SN Provider is recognised by its instance name `sn-aicc-provider` (`isManagedSnProvider`); the instance of a Zone activated before it — `provider_profile_id: 'sn'` with `auth_mode: 'dynamic_login'` (`isLegacySnProvider`) — counts as well. Both are named **SN Router** and marked system managed: there is no key to update. Users can disable or delete `sn-aicc-provider` and add it again from **Add Provider**. The legacy instance and `local` have no Delete.

In **My SN**, Control Panel returns `provider: { state, settings_revision }` in `sn.account.status` from the same AICC `provider.list` management view used to look up `upstream`. The state describes `sn-aicc-provider` independently of upstream availability. If the list cannot be read, `provider` is `null` and the owner can refresh.

| State | Action in My SN |
| --- | --- |
| `missing` | **Restore and enable** builds the Wizard’s `zone-aicc` draft from `account.sn` with `dynamic_login`, runs `provider.validate`, then calls `provider.add` on success. Existing access policies are left intact. |
| `disabled` | **Enable** calls `provider.update` with the instance name, `settings_revision` and `enabled: true`. Existing configuration and access policies are preserved. |
| `enabled` | The owner sees **Enabled**. |
| `conflict` | The instance name matches but the profile, login mode or SN endpoint differs. My SN directs the owner to AI Center and leaves the instance unchanged. |

The detail page reads everything about the SN from `upstream`, on whichever instance carries it. The Overview notice explains `state` in the owner's terms (`pending` and `switching` need no action, `blocked` points to the SN account, `ineligible` to adding another Provider); a state this build does not know is named as such. `message`, when present, follows as the SN's own words. **Top up** and **Manage** appear only with `recharge_url` / `manage_url`. For the managed SN Provider, only the Zone owner with an SN sees these actions. A click calls Control Panel `sn.account.open` with `target` set to `recharge` or `manage`. The returned URL goes straight to the newly opened browser tab or the client's `buckyos.openExternalUrl`. Other Providers keep their own external links. With `ready`, an **AI server** row shows the host of `upstream.base_url`.

Mock: the populated scenario seeds `sn-aicc-provider` at `sn.buckyos.ai`, the SN the mock control panel reports. `?aiccSnState=<state>` makes the mock SN answer that state (default `ready`); `provider.validate` of that address then fails with the SN's reason unless the state is `ready`.

## Routing management and assignments

Routing management opens with usecase cards. The profile selector determines the view for both cards and the advanced directory preview. Creating a routing group selects its profile for editing. App profiles show the effective route for that App. The Zone profile also exposes administrator weight adjustments.

Routing assignments lists explicit App and user bindings. Users can assign their own groups to their Apps or Agents. Administrators can also assign a group they own as a user’s default. The usecase resolver applies this default before personal, App and session choices. Zone locks and model visibility still apply. Removing an assignment leaves the group available for reuse.

## Configuration subscription

AICC's metadata (Model Drivers, Provider rules, price items, Known Providers, the default usecase tree) comes from the configuration subscription (`design/arch/config_feed.md`): a preinstalled set, publishers' signed releases chosen by trust and `iat`, and two local override layers (`local` directory, `system_config`). The Providers page shows a status card (`components/home/ConfigFeedStatusCard.tsx`) under the Provider list:

- state dot and label: `ok`, `attention` (a failing address, a settings / compose / local-layer error, an expired publisher snapshot, or a Provider behind `generation`), `waiting` (no check yet), `none` (no enabled address, preinstalled only);
- summary: `generation` (shown as "config revision") and the latest successful check;
- a notice for each item whose `origin` is `local` and whose `shadowed` lists a `publisher` candidate ("The local override of openai Model Driver hides the official version released 2026-12-03"; "official" for `did:web:buckyos.org` / `did:bns:buckyos`);
- details (expandable in place, so it works in the narrow list column and on phones): each address with its last success or failure and error, publishers with a snapshot, rejection or pending trust change, compose errors and conflicts, and Providers whose `metadata_applied_seq` is below `generation` or that are not routable;
- administrators: "Check now" (`metadata_feed.check_now`; a changed `generation` refreshes the store) and a link to Settings › Configuration subscription.

The publisher trust table and the addresses are system settings, edited in Settings (`app/settings/pages/ConfigFeedPage.tsx`, Control Panel `config_feed.publishers.*` / `config_feed.sources.*`), not through AICC. A trust change applies at the next pull or "Check now".

Usecase cards: when a row's source is the default layer, the source line also says where the default usecase tree came from (`routing.usecases.default_tree`: preinstalled, a publisher DID or official, or a local override, with the release date from `iat`).

Essential usecases (`essential`, set by the default tree): AI Center warns only while one of them has no model of its own. The home row counts essential usecases without a model and names optional ones only as a neutral detail; cards are tagged Essential or Optional with essential ones first, an optional card without a model uses the muted tone and stays out of "Needs attention"; the Add Provider coverage step and review count essential usecases still without a model and list optional ones apart; the Provider impact list shows "no model" in the error colour only for an essential usecase.

## Usage finance

```ts
interface Money {
  amount: number
  currency: string
}

interface UsageSummary {
  total_tokens: number
  total_requests: number
  finance_totals: Money[]
  finance_complete: boolean
}
```

Currencies are never converted or summed together. Codes are normalized to uppercase, duplicate currency rows are merged, and totals are ordered by descending numeric amount. A single currency is shown directly. Multiple currencies initially show the largest amount and expose a click target that expands or collapses the full list. Incomplete finance aggregation is preserved and labeled as partial.

The transform is O(n + c log c), where `n` is the returned row count and `c` is the number of currencies; memory is O(c). It has no additional RPC reads. Raw usage events retain their own finance snapshot currency.

Usage Detail reads each event's status from `execution_states[event_id]` and shows an unknown status when the execution record is unavailable. The token column shows input and output separately. The AI Credit column includes the recorded Provider cost in its own currency when available (never converted). Route trace candidates show their pre-call estimate in the Provider's currency as well. Selecting the task ID opens its detail in Task Center.

Home and Usage expose an explicit usage scope. Administrators default to the entire system and can select their own usage or a user; ordinary users see only their own usage. `queryUsageTotals(scope)`, `queryUsageBreakdown(scope, dimension, page)`, `queryUsageFilteredTotal` and `queryUsageEvents` apply the same scope to the totals and trend, each breakdown (Provider, model, App, API type, user, user group), the filtered total and the paginated events. Each is its own request (`summary`, `groups`, `summary` with filters, `page`), and the dashboard loads, shows and retries each part on its own; model and Provider breakdowns load 20 rows first and more on demand, a phone queries only the breakdown on screen, and the Usage page loads its filter options when the filters first open. The dashboard part of a scope is remounted on a scope switch, so a late answer for the previous scope is dropped. System and selected-user queries send `zone_wide: true`; selected-user queries additionally send `filters.user_ids`. The backend remains responsible for enforcing administrator access. An unscoped query, including one from an administrator, defaults to the caller's tenant.

The Home overview, breakdowns, and user table cover the last 30 local calendar days; today and current-month counters use their respective local boundaries. Recent events and Usage details retain their own time filter. The user table groups by `user_id` and shows requests, tokens, separate currency totals, and incomplete-finance status. Agent usage belongs to its owner; autonomous system calls belong to the system account. Usage events retain both `user_id` and `tenant_id`. Scope switches discard the previous detail cursor and records; a failed part shows an error with retry in its own card rather than zero totals.

The Home **SN Credit** card carries no balance: AI Center does not read one from the SN. It uses the same `sn.account.open` action as **Top up**. It appears only for an owner with access to My SN when the managed SN Provider has an `upstream.recharge_url`.

AI Credit (the Zone's unit for AI use, `policy.*` / `price.*` / `credit.*`) is shown apart from Provider account balances and SN Credit: summaries, user rows and events carry `credit_total` / `credit` with `credit_complete` / `credit_status`, and the system scope adds a table grouped by `user_group` (`type:*` / `group:*` at the time of each call; administrators only). Route trace queries remain restricted to the current user's tenant, so cross-user usage rows show task identifiers without trace links. User-table rows only select the usage scope. Breakdown shortcuts open the quota assignment for the selected user or their App. An ordinary user can select one of their own Apps.

## Quota policies and API Tokens

The Policy list stores named definitions independently of their entities. The editor saves the name, enabled state and policy body. Rule changes stay in the draft until the policy is saved. Each definition lists the entities referencing it within the viewer’s scope.

The Entity list reads explicit assignments from `policy.catalog.list`. A new Zone starts with an empty list. Applying a policy selects the entity first and then a compatible definition. Editing an assignment selects another policy for that entity. Removing it leaves the definition available for reuse. Preview effects reads `policy.effective` for a user and optional App, including inherited grants, prices, limits and remaining balance.

API Token creation sends the selected `policy_id` and billing `kind` to `api_token.create`. Independent tokens have their own credit account. Sub-account tokens charge their owner and operate within the owner’s permissions. The token and its assignment are created together. API Tokens, the Entity list and each definition’s references read that assignment.

## KRPC mapping

| UI field | Method | Backend field |
| --- | --- | --- |
| Known provider profiles | `provider.catalog` | `providers[]` |
| Custom protocol clients | `protocol_adapter.list` | `adapters[custom_provider_selectable=true]`, identified by `protocol_adapter_id`, with `default_base_url` |
| Custom endpoint probe | `provider.probe` | `base_url`, `credentials` → `recognized`, `families`, `clients`, `protocol_adapters`, `needs_confirmation`; nothing is stored |
| Provider protocol clients | `provider.list` + `provider.catalog` / `protocol_adapter.list` | instance `protocol_adapter_id` (effective default) followed by the Known Provider's `extra_protocol_adapters`, or a custom instance's `protocol_adapters` in order |
| Provider instances | `provider.list` | `providers[]` |
| SN state, Top up, Manage, Home SN Credit card | `provider.list`, Control Panel `sn.account.open` on click | `providers[].upstream` (`state`, `base_url`, `recharge_url`, `manage_url`, `message`) |
| One-click SN Router | control-panel `zone.devices.list`, then `provider.validate` / `provider.add` | `sn` → `base_url`, with `provider_instance_name: sn-aicc-provider`, `provider_profile_id: zone-aicc`, `auth.mode: dynamic_login` |
| Provider revision | `provider.list` | `settings_revision` |
| Provider credential/status update | `provider.update` | typed update request |
| Routing weights | `routing.get` / `routing.update` | `provider_weights` |
| Inventory | `models.list` | `models[]` |
| Model catalog | `models.list` | `catalog.vendors[]` |
| Usage totals | `usage.query` | `total.finance_totals[]` |
| Route traces | `trace.query` | `traces[]` |
| Configuration subscription status | `metadata_feed.status` | `generation`, `feed` (`config_feed::FeedStatus`: `sources[]`, `publishers[]`, errors), `providers[]` (`metadata_applied_seq`, `routable`, `last_error`) |
| Check now (admin) | `metadata_feed.check_now` | `report` (`config_feed::CheckReport`), `status` |
| Effective metadata items | `metadata_items.list` | `items[]` (`kind`, `id`, `iat`, `origin`, `trust`, `shadowed[]`) |
| Default usecase tree origin | `routing.usecases` | `default_tree` (`kind`, `publisher`, `layer`, `iat`) |
| Essential usecases | `routing.usecases` / `provider.validate` | `rows[].essential` / `usecase_coverage[].essential` |

## Model catalog

模型页以 `datamodel/model-catalog.ts` 的 `ModelCatalog` 为读取契约，`ModelCardView` 为派生视图，替代旧 LocalModel 占位页。厂商身份为 Model Driver ID，模型身份为 `(vendorId, id)`，不使用渠道模型名或 exact model 字符串解析身份。已知厂商展示友好名称，新增厂商回退展示 ID。

- `CatalogModel.metadata`：defaults 合并后的全部 Model Driver 语义，详情完整保留；`local_deployable` 只是 AICC 的元数据，卡片的 `deployable/local` 不读它（见下节）。
- `CatalogModel.providers`：当前启用 Provider 的库存关联，按 instance 去重，保留本地标记及所有 exact model/variant。`available` 为非空，不等同于健康或额度判断。
- `CatalogSpec.members`：已知模型名、规格 effort selector、家族成员权重和 `active`。未物化成员展示默认权重，空规格默认保留。规格以厂商 header 中的紧凑卡片展示，尽量同行排列，窄屏自动换行；点击后在下方展开成员，同一厂商一次展开一个规格，再次点击收起。成员名称可打开同一详情。
- `ModelFilters`：由 `modelFiltersSchema`（Zod）定义；`query` 默认空字符串，无长度限制，仅做本地匹配；`available/deployable/local` 默认 false，通过 react-hook-form 管理。关键词忽略大小写和首尾空格，匹配厂商、模型 ID、规格 ID、API 类型；三个状态条件取交集。

目录为有界元数据集合，一次 `models.list` 获取，详情/筛选/规格展开无额外 RPC，无分页。模型 ID 以 numeric locale 排序，统计数字基于完整目录，结果数字基于筛选。SWR 缓存查询结果，30 秒轮询、窗口聚焦、Provider 更新后的 snapshot version 变化和手动刷新均可更新状态；单次目录读取不依赖首页的 usage 或 trace 成功。

状态：首次读取显示 loading；首次失败显示 error/retry；后续刷新失败保留旧目录并显示错误；成功但零元数据显示空目录；筛选无结果有独立提示和清除入口。详情用 MUI Dialog 处理焦点、Esc、遮罩关闭和窄屏布局。本地部署见下节。

字段稳定性：身份、providers 关联和规格成员结构是前后端共同契约；metadata 字段可扩展；`llm.additional_specs` 声明额外规格及对应 effort/weight，搜索和模型详情覆盖全部绑定，规格成员来自服务端目录；搜索状态和派生计数属于 UI 实现。新增 `local_deployable` 与 `models.list.catalog` 是本次用户授权的 breaking-change 数据定义更新，无旧结构回退，无新增依赖。

Mock 契约：`mock/model-catalog.ts` 提供三个厂商、七个模型、一个空规格；populated 场景含云端、本地、未接入与可部署但未安装模型，empty 场景仍提供全部目录但所有模型无 Provider。Playwright 额外注入 loading、error/retry、空目录响应。

验证命令：

```sh
pnpm run build
pnpm exec playwright test --config playwright.aicc.config.ts
deno test --node-modules-dir=manual --unstable-sloppy-imports tests/datamodel/model-catalog.test.ts
```

厂商名旁的按钮控制整个厂商内容的展开/收起，默认展开，收起时仅保留厂商名、模型数量与按钮。模型卡片仅在 `deployable` 为 true 时显示一个本地部署图标：未部署为下载图标，`local` 为 true 时为点亮的本地图标，不再重复显示底部部署标记。

## Local models

本地模型（`notepads/local-model-runtime-todo.md` §4.12，第二期 `notepads/local-model-phase2-todo.md` §4.8/§4.9/§4.12）读 `local-models` 服务（kRPC `/kapi/local-models`），类型在 `datamodel/local-models.ts`，与 `buckyos-api/src/local_models.rs` 一一对应（snake_case，无旧结构回退）。

- 读取：`hooks/use-local-models.ts`。`model.list` 每 5 秒；`catalog.list` 每 30 秒、安装任务（task manager 的 `app.install/v1`，只取 `app_type: model`）每 2 秒有下载时 / 15 秒无下载时，这两项只有管理员读。`hardware.get` / `engine.list` 只在“硬件与引擎”面板打开时读。页面不在屏幕上（文档 hidden，或 AI Center 窗口最小化）时以上都不轮询，回到屏幕立即读一次。服务不可达（transport、HTTP 404/502/503/504）记为 `unavailable`：不显示任何“可部署/已部署”，部署按钮禁用并说明原因。
- 卡片：`deployable` = `catalog.list` 里有这个 `(driver, id)`，`local` = `model.list` 里有；下载中的模型卡片显示百分比。
- 对话模型在本地部署、系统安装器、已安装列表和设置里共用 `LocalContext`。安装前读 `catalog.list` 的 `defaults` 和所选引擎的 `unsupported_features`，系统安装器读 `apps.inspect` 的 `status.model.defaults` 与 `engine.unsupported_features`。已安装后以 `model.list` 的 `settings` 和 `unsupported_features` 为准。单次窗口取总上下文整除并发数，再与模型目录上限取小。预览用同一次 AICC `models.list` 返回的目录和 `logical_definitions`，按已有用途选择器的能力及模型限制检查语言模型用途。无法核对时明确提示，仍允许按原流程安装。预览不执行推理，不修改路由、权限或回退策略。
- 管理员可编辑 `ctx_size` 和 `parallel`。总上下文改变时按 `mem_mb` 估算内存。只有看图理解单纯缺少上下文且能达到门槛时，才提供按当前并发数填入所需总量的按钮。输入及预设只更新草稿，保存时一次调用 `model.set`，然后刷新本地列表。安装确认页按需读取一次 AICC 模型目录，调整输入时无需请求后端。
- 详情“本地部署”：先是引擎一行（`deploy.options`，管理员打开详情时读一次；读到前用 `catalog.list` 每个 App 带的 `options`），只有一个引擎也显示。推荐的排第一并默认选中，标“推荐”和原因（`reason`）；用不了的置灰写原因（`platform` 只要 darwin-arm64 时写“需要 Apple 芯片的 Mac”，`os_version` 写需要的 macOS 版本，`node_disabled` / `not_detected` / `engine_unusable`；引擎包的问题 `engine_outdated` 写要 ext-model-loader 哪个版本，`not_in_package` 写包里没有它，都指向“设置 › 扩展工具”）。已装一个量化时默认选它的引擎（`settings.engine`）。下面是所选引擎能读的量化，每个量化一行，按能运行的优先、同类大的优先，再未检查、再哪里都放不下；每行写每个节点的适配结论（§4.6 文案，适配取这个引擎的 `fit`，`unified` 写“在 GPU 上运行（共享内存）”）、大小、许可，引擎还没下载时写“第一次使用时还要下载引擎（约 X）”。部署先 `deploy.prepare {app_did, engine}` 记下引擎（失败就地显示），再打开 `/sysdlg/app_installer?identifier=<App DID>`；同一模型已装另一个量化（`sibling_installed`）时，换哪个引擎都不能部署，提示先删除。语音克隆模型（`audio.tts` + `audio.tts.voice_clone`）的详情写“用于个人声音，录音最长 30 秒”。
- 已装列表：状态（下载中来自安装任务）、等待谁及预计时间、失败原因、部署状态（`deploy`：`deploying` 写“准备中（下载引擎 x%）”带进度条，`failed` 写“部署失败：原因”，管理员有“重试”，即对该节点和模型的引擎调 `engine.select {detect: true}`）、引擎（`settings.engine` · 后端，如 “llama.cpp · CUDA”）、设备/节点；TTS 模型不写上下文长度，写“语音 · 用于个人声音”、占用内存、最近使用；设置里换引擎（`needs_format` 时说明要换哪种格式的模型）、空闲退出分钟（整数，至少 1）、常驻、立即加载/卸载、删除（确认里写释放的磁盘，走 `apps.uninstall`；之后在设置区跟踪卸载任务（TaskMgr），进行中写“正在删除…”，失败或取消写原因，模型留在列表里）。安装失败的模型 App（control panel 的 `apps.install.model_failures`，管理员读）单独一行：原因、已下载多少（重试时接着下载）、“重试”（`apps.install.retry`，要 sudo）和“放弃”（`apps.install.abandon`，释放已下载的权重）。已填好 AICC 名字（`exact_model` 非空且没被遮蔽）的模型有“用在哪些用途”（所有用户）：转到路由管理的用途卡片，只列这个模型能用的用途（API 类型和用途要求，同模型选择器），打开一个时模型已填好，用户按“保存”；不改 `local_first` / `strict_local`。
- 硬件与引擎面板：模型 App 只在 local-models 所在的节点上运行（`hardware.get` 的 `model_node`），它排第一、可改；其他节点只读，写明本地模型只在哪个节点上运行。每节点开关、设备（macOS 节点写版本）、各内存池给本地模型的上限（GB，空为不限）、引擎后端探测结果和没下载时的下载大小（后端带 `unavailable` 时写引擎包的问题，代替不可用原因）、重新探测、手选后端。macOS 低于引擎要求（MLX 要 26.2）时写“需要 macOS 26.2 或更高，这台是 X”，不显示原始原因。
- 安装对话框（`sysdlg/app_installer/ModelFlow.tsx`）：还要下载的大小（`model.download_bytes`，比 `size_bytes` 小时写“共 X，其余已在 Zone 上”）、剩余磁盘、推理引擎（`model.engine`：名称 · 后端，没在模型页选过的标“推荐”）、需要的内存、各节点适配、许可；无配置项。磁盘不够只看后端的 `(disk_full)`（它比较的是 `download_bytes`），不看整个包的 `size.exceeded`；`model_no_fit` 只警告，要再确认一次。没有引擎能跑（`(no_engine)`）和已装同一模型的另一个量化（`(model_variant_installed)`）都阻止安装：结尾的代码只用来认出这条问题、不显示原文，写出的内容来自 `model.no_engine`（每个引擎 × 节点一行，原因同模型页的不可用原因）和 `model.variant_installed`；没有这些字段时原文照常显示。信任面板对模型 App 不用通用的 `content_class` / `source` 文案：内容写“模型权重，不含可执行代码，由系统的推理引擎运行”，来源（`config_feed` 时）写“模型订阅”，AppDoc 的 `pkg_list.model.source_url` 有主机名时加“权重从 <host> 下载”。信任来源 `config_feed` 写出签名者，`preinstalled` 写“随这个 BuckyOS 版本内置”。
- Provider：`buckyos-local` 的实例 `local` 由 `local-models` 注册，添加 Provider 向导不列它；Provider 页标为系统管理，不能改密钥或删除，链到模型页。
- 应用管理：模型 App 不进启动器，类型为“模型”，没有打开/启停/回滚/重新配置，状态在 AI Center 看；卸载照常。

Mock：`mock/local-models.ts`，`?lmScenario=gpu`（默认：12 GB GPU，部分放入、等待中带预计时间、常驻、失败带原因、装着 Qwen3-TTS 1.7B；MLX 因平台不可用）、`cpu`（无 GPU，后端不可用的原因，没有 TTS 模型）、`igpu`（Windows、Radeon 890M 共享 32 GB 内存，一个模型用 Vulkan 跑在它上面）、`mac`（Apple 芯片、macOS 26.3，MLX 推荐且还没下载）、`mac-old`（macOS 15.6，MLX 因系统版本不可用）、`deploy`（`mac` 那台 Mac 装着旧的 ext-model-loader 1.0.0：MLX `not_in_package`，测试引擎 `engine_outdated` 要 1.1.0；一个模型在下载 llama.cpp Metal 引擎 40%，另一个部署失败，重试后重新开始）、`unavailable`。引擎选择与 Rust 相同：能用 → 适配 → `preferred_on` 平台 → 不支持的特性少 → 引擎表顺序 → 大的优先。Mock 安装器不认识模型 App，e2e 用 `window.__mockLocalModels.startInstall(did)` 开始下载，`window.__mockLocalModels.prepared()` 读 `deploy.prepare` 记下的引擎，`window.__mockLocalModels.reads()` 读各方法被读的次数（测轮询），`failInstall(did, message)` 让下载失败，`failUninstall(appId, message)` 让下一次卸载失败。`cpu` 场景另有一个只读的 `node2`（Apple M2）。

“我的声音”（Users & Agents 个人页的“AI 素材”，`users-agents/components/sections/AiMaterialsSection.tsx`）读 `model.list` 里 `mode: tts` 的模型（`localTtsModels`，大的在前），声音用 WebSDK 的 `audio.voice.list/create/delete`；见 `users-agents/datamodel/voice.ts`。

```sh
deno test --node-modules-dir=manual --unstable-sloppy-imports tests/datamodel/local-models.test.ts tests/datamodel/my-voice.test.ts
pnpm exec playwright test --config playwright.aicc.config.ts aicc-local-models.spec.ts
pnpm exec playwright test tests/e2e/pages/app-installer-real.spec.ts -g "model App"
pnpm exec playwright test tests/e2e/pages/self-my-voice.spec.ts
```

## Playground

入口为 AI Center 的桌面侧栏和移动端导航。`PlaygroundPage.tsx` 管理表单与单次调用状态，`datamodel/playground.ts` 定义全部 24 种 `ApiType` 的字段、默认值、校验、请求导入和任务结果转换；`api/aicc_playground.ts` 复用 Web SDK 的认证与 RPC 客户端，无新增依赖或后端协议变更。

### 请求与模型

- `PlaygroundModel` 包含 `exact_model`、`provider`、`api_types`、`health`。真实模式独立调用一次 `models.list`，按 API Type 和 Provider 在本地筛选，无逐模型查询或分页。手动刷新、Provider snapshot 更新后可重新读取；加载、空列表和错误/重试分别展示，加载失败时禁止使用旧模型发起调用。
- 请求直接保存为 canonical JSON 对象，字段编辑只替换对应字段，保留已导入的附加字段。`PlaygroundField` 定义文本、数值、下拉框、复选框、嵌套对象、数组、联合类型、JSON 和资源字段。可选字段默认省略，默认 `execution_mode=immediate`，数值范围、必填、资源格式与决策题约束由 `validateRequest` 校验，错误携带字段路径。
- `llm` → `chat.completions.create`，`image.txt2img` → `images.generate`，`decision` → `decision.evaluate`；其他 API Type 与调用方法同名。只允许映射中的推理方法，不能通过导入 JSON 调用管理接口。
- ResourceRef 支持 HTTP(S) URL、Base64（含粘贴 data URL 的解析）、文件和 `named_object`。本地文件通过 WebSDK `importFiles` / `ensureUploaded` 导入，等待对象 ready 后提交 `{kind: "named_object", obj_id}`；不在浏览器转 Base64。单文件限制仍为非空且 ≤20 MiB；提供真实传输进度、取消和失败重试。取消、切换模式/API 或重新选择后旧任务不得覆盖新输入；导入未完成时禁止提交。Base64 和 URL 仍为用户明确选择的输入方式。
- AICC 对上传对象以请求原始用户 token 向 NDM `get_object` 重新验权；不能凭 ObjId 获得服务身份读权限。SDK FileObject 不添加 MIME 元数据，AICC 在授权后读取少量内容头识别常见图片/音频/视频/PDF/ZIP，对 `.txt` 验证 UTF-8。无法满足所选 API MIME 约束时拒绝请求。
- AICC 使用任务自有的 Recursive pin（24 小时 TTL，运行中每 5 分钟续租）保护 FileObject 及内容依赖。同步调用结束/失败释放；native provider task 将 pin 描述随任务恢复信息持久化，完成/确认取消后释放。提交是否已被 provider 接受不明确时停止续租并保留有界 TTL，不删除其他业务的引用。
- 高级模式接受 `{method, params}`、完整 TaskMgr task、`input.request.request`、request 包装和裸 canonical 参数。包装内的方法决定 API Type；裸参数使用当前选择的 API Type。导入不自动执行，找不到模型时需重新选择。导入会保留业务参数，移除旧 `idempotency_key`、`trace_id` 和 `task_options.parent_id` 等旧任务参数。若显式指定 `task_options.omit_input: true`，导入和提交均保留此选项，要求 Task Manager 不保存原始输入。该选项不控制诊断日志和任务结果。
- Task Center 从 AICC 任务的不可变 `input.request.request` 提取 `Task.aiccRequest`，方法来自 `AICC <method>` 任务名。任务完成后仍可单独查看并复制原始请求。
- 只有摘要时，Task Center 将 `input.request.request_summary` 映射为 `Task.aiccRequestSummary`，不提供“复制到 Playground”。`reason: "sensitive"` 优先于请求原文和大小判断，任务详情只展示方法、字节数、指纹及隐私提示，不展示原始输入或引导用户查找原文。超过 256 KiB 的普通请求沿用原有摘要，展示消息统计、工具名、标量参数和 `trace_id`。

### 调用与结果

`PlaygroundRun` 保存提交参数快照、开始时间、耗时、原始响应、完整 task、提交/轮询状态及错误。提交期间和任务运行期间禁止重复提交。切换 AI Center 内部页面保留表单和当前调用；关闭应用后清理轮询，后端任务仍由 TaskMgr 管理。

| 操作 | 接口 / 字段 | UI 行为 |
| --- | --- | --- |
| 发起调用 | 当前 API 的 canonical method | 展示 succeeded / failed；running 时记录 task_id |
| 查询任务 | TaskMgr `get_task(task_id)` | 前一次返回后间隔 1.5 秒继续查询；Terminal 后停止 |
| 查询中断 | 查询错误或持续 10 分钟 | 暂停自动轮询，提供继续查询与 Task Center 链接；不判定 Provider 调用失败 |
| 完成结果 | `task.result.result.output.value` | 合并 output 的 usage、cost、artifacts；保留原始 task |
| 失败 / 取消 | `task.outcome`、`task.error` | 展示失败/取消状态及结构化错误 |
| 取消 | AICC `cancel({task_id})` | accepted 只表示已申请取消，继续查询实际终态 |

结果包含文本/思考内容、可预览的图片/音频/视频、资源链接或对象 ID、向量维数与前六项、决策/重排/检测/分割/语音分段/工具调用等结构化结果，以及结束原因、task ID、Provider task reference、用量、币种费用、路由轨迹与进度事件。原始请求、响应和任务 JSON 可复制/下载；超过 64,000 字符仅截断屏幕预览，完整数据仍可导出。浏览器预览失败与 Provider 失败分别处理，不使用未上报的费用或用量推断为零。

Mock 模式使用当前模拟 Provider 库存，响应由 `mock/playground.ts` 生成，页面明确标示模拟结果。浏览器测试使用可控服务夹具覆盖全部 API、TaskMgr 请求保留、资源输入、异步终态、取消、查询中断、异常响应、空模型/读取重试、中英文和 375px 窄屏。此验证不代替真实 Provider 联网验收。

```sh
pnpm run build
pnpm exec playwright test tests/e2e/aicc-playground.spec.ts
```


ValidationResult 和 ProviderInventory 通过 `filtered_capabilities` 展示按模型、API 类型过滤的能力项。字段包含 `provider_model_id`、`protocol_adapter_id`（该绑定实际使用的协议客户端）、`api_type`、可空 `operation_id`（该客户端的操作，不带客户端前缀）和 `reason`，展示为 `client · operation`。缺少协议绑定或适配器不支持的能力从可路由清单移除，不使整个 Provider 校验失败；Validation 与 Inventory 页可展开查看完整明细，不增加 RPC。

### Custom Provider rules detail (PC)

ProviderConfig.discovered_model_ids is the unfiltered discovered ID set; rules_catalog contains only the saved instance catalog or an explicitly bound preset; it never falls back to a catalog selected by protocol family. resolved_model_rules supplies the instance inventory’s actual operations/pricing and published variant mappings. The list marks effective adapter operations as defaults and exports only configured overrides. Merely previewing an instance never creates protocol, effort or discovered-price overrides; unbound built-in models/prices are excluded. The PC-only ProviderRulesPanel keeps a local edit session and uses the existing updateProviderRules with WizardDraft.rules_config_json. Preview, copy and import/export use the existing *.provider.json format (buckyos.aicc.provider-rules-catalog), with aliases in model_driver_overrides, tasks in server_default_routes and disabled models in models[].exclude; instance connection/policy settings remain outside the file (see design/aicc/aicc-mgr.md); the top-level JSON view previews the entire provider rules catalog or draft, not individual categories.

Operation mappings name a client operation as `<client>/<operation>`, or as a bare operation of the model's primary client: the rule-level `protocol_adapter_id`, else the instance default. Inventory and resolved_model_rules operations always use the qualified form. The editor reads and preserves both forms and the rule-level `protocol_adapter_id`, offers a per-model Protocol Adapter choice over the instance client set, lists each API type's operations across all clients (bare for the primary client, qualified for the others) and displays qualified values as `client · operation`. The default label is the resolved inventory binding while the draft keeps the saved client, else the first client default with the primary client first. Saving or exporting a file whose rules name a client raises `schema_revision` to 2.

One provider.list snapshot supplies all rows. Search and paging run locally over a deduplicated enabled-first/name-sorted ID list; only the current page mounts controls. Finish editing submits one CAS update followed by one normal store refresh. Invalid drafts and save failures keep edit mode active. Cancel performs no mutation. Non-custom providers and viewports below 768 px never mount this module.


ProviderRulesPanel lazily loads ProviderRuleOptions when its tab is first opened alongside the existing ProviderSetupCatalog. The provider.catalog response includes each preset’s full rules_catalog, so the edit-mode preset selector reuses the wizard choices and imports through the same parser as JSON files. Imports replace the local draft and require Finish editing to apply. ModelRuleEditor uses the existing MUI Drawer/Autocomplete controls for one model at a time. Task choices are finite LLM task definitions; protocol rows intersect model api_types with the bindings of the instance's protocol clients and distinguish an explicit override from default operation selection and capability removal. Thinking rows come from supported_efforts; unchecked efforts are not configured. Scoped request-rule and provider-options JSON drafts preserve invalid text without issuing a write. Whole-model request-rule edits replace scoped drafts; per-API edits preserve unrelated rules. Alias changes revalidate task admission, protocol bindings and efforts before CAS save. An explicitly enabled empty provider_options object differs from an absent mapping.

The custom Add Provider Connection step exposes only Channel preset rules in its advanced section; aliases, task routes and detailed rule editing belong to the Provider rules tab. Selecting a preset clears hidden wizard overrides and leaves alias inheritance to the selected catalog.

Imported JSON and builtin presets obtain per-model resolved rules through provider.preview_rules before replacing the draft. This management RPC uses the Rust catalog resolver against the supplied catalog and current instance context; it does not discover models or persist state. The panel retains these preview results for inherited operations, global efforts, pattern prices and resolved metadata while keeping the raw catalog in JSON/export. An import failure leaves the previous draft intact. Unknown models may still show applicable wildcard operations without gaining invented identity or efforts.

Provider files use the existing variants array exclusively. Model-specific effort changes are held only in local draft state, then serialized to variants with match.provider_model_id; the edited endpoint is excluded from inherited shared rules using existing match conditions. Preview/export/save never emit model_variants, and file import rejects it. Imported built-in variants are preserved unchanged until a model’s efforts are edited. Complex provider-model glob conditions that cannot be narrowed losslessly require editing the match in JSON instead of silently changing other models.

The file audit round-trips every original top-level field of every builtin provider catalog with unchanged JSON values and nested structure. Runtime management returns the saved source catalog (or explicitly bound preset) without rewriting provider_profile_id. Absent task mappings do not insert an empty server_default_routes field; this field is an explicit optional schema extension, not an operation mapping. Prices retain per-token units and raw numeric values. Catalogs carry no `revision_seq` (the item's `iat` in the configuration subscription replaced it); the importer rejects a file that still has one, as AICC does.
