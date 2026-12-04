# AICC Model Driver Metadata Schema

Implemented contract: Model Driver **2.1**, 2026-09-27. Revision 1 adds explicit
additional specification bindings to the Model Driver v2 contract.
Provider Rules and Known Provider accept `schema_revision: 2` for the protocol
client fields ([below](#protocol-client-fields2026-11-27)); the
system-config envelope keeps its version. Implementation, offline coverage and
remaining Provider integration are recorded in
[the implementation report](model_driver_v2_implementation.md).

## LLM target contract: vendor specifications and model families

The implemented tree is `task -> vendor specification -> family:effort -> instance`.
Model Driver metadata describes official identities and capabilities. It neither
registers Providers nor promises that a channel can execute every supported effort.

### Document and model fields

```json
{
  "format": "buckyos.aicc.model-driver-catalog",
  "schema_version": 2,
  "schema_revision": 1,
  "model_driver_id": "openai",
  "revision_seq": 6,
  "required_features": [],
  "specs": [
    { "id": "gpt-pro", "direct_only": true },
    { "id": "gpt-standard", "direct_only": true },
    { "id": "gpt-codex", "direct_only": true }
  ],
  "models": [{
    "id": "gpt-6-sol",
    "api_types": ["llm"],
    "capabilities": { "tool_call": true, "max_context_tokens": 1050000 },
    "llm": {
      "spec": "gpt-pro",
      "effort": "high",
      "additional_specs": [
        { "spec": "gpt-standard", "effort": "medium", "weight": 60 },
        { "spec": "gpt-codex", "effort": "xhigh", "weight": 60 }
      ],
      "default_effort": "medium",
      "supported_efforts": ["none", "low", "medium", "high", "xhigh", "max"],
      "stability": "stable",
      "weight": 60
    }
  }],
  "patterns": [],
  "defaults": {}
}
```

This abbreviated example illustrates fields, not the complete capability table.
The reviewed [OpenAI builtin](../../src/frame/aicc/driver_metadata/models/openai.model.json)
is the complete repository fixture. Every origin vendor has one document; the
filename does not change the stable `model_driver_id` (Anthropic uses `claude`).

| Field | Contract |
| --- | --- |
| `specs[].id` | Unique normalized path segment; declares `llm.{id}` independently of inventory. |
| `specs[].direct_only` | Defaults to false. A specification must have a task reference or explicitly set this flag. Task/fallback references cannot bypass it. |
| `models[].id` | Official origin identity, preserved for matching. Provider channel IDs remain separate. |
| `llm.spec` | Required primary specification declared by the same Model Driver. |
| `llm.additional_specs` | Optional array of additional `{spec, effort, weight}` bindings; nonempty arrays require `schema_revision: 1`. All specs must be declared by the same driver and unique across primary and additional bindings. |
| `llm.family_id` | Optional normalized segment used only to resolve family naming conflicts. |
| `llm.effort` | Fixed effort of the primary specification's family reference. Each additional binding declares its own fixed effort. |
| `llm.default_effort` | Effort used when selecting the family without a suffix. |
| `llm.supported_efforts` | Nonempty, unique list containing the default effort and every specification binding's effort. |
| `llm.stability` | Required `stable` or `experimental`. Admission only: experimental families need explicit permission; stability adds no ranking. |
| `llm.weight` | Required finite, non-negative default weight of the primary specification-to-family item. Each additional binding requires its own weight under the same rules. Compared only against other families of the same specification. |

Bindings share one official model identity and one family node. Each specification
references that family once, with its declared effort and weight. Adding a binding
does not change `default_effort` or create a Provider model. Missing channel efforts
yield no candidate for that binding; lower-weight families may still be selected.
If any binding is `direct_only`, fallback directly to the family or its physical
instances remains forbidden. Explicit task references to other, non-direct specs
remain valid.

GPT-6 builtin routing uses the following project policy; OpenAI documents supported
efforts and capabilities, not these BuckyOS specification assignments:

| Specification | Official model | Fixed effort | Weight |
| --- | --- | --- | ---: |
| `gpt-nano` | `gpt-6-luna` | `none` | 60 |
| `gpt-mini` | `gpt-6-luna` | `low` | 60 |
| `gpt-standard` | `gpt-6-sol` | `medium` | 60 |
| `gpt-pro` | `gpt-6-sol` | `high` | 60 |
| `gpt-max` | `gpt-6-astra` | `high` | 60 |
| `gpt-codex` | `gpt-6-sol` | `xhigh` | 60 |

Luna provides the low-cost tiers, Sol covers general work and stronger reasoning,
and Astra supplies the highest-capability tier. Codex uses Sol with a larger
reasoning budget for complex coding. These are initial routing choices, not
benchmark-derived equivalences. Sources: [Luna](https://developers.openai.com/api/docs/models/gpt-6-luna),
[Sol](https://developers.openai.com/api/docs/models/gpt-6-sol),
[Astra](https://developers.openai.com/api/docs/models/gpt-6-astra).

Efforts are `native`, `none`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`,
and `thinking`. Each non-native effort derives the semantic variant identity
`reasoning-{effort}`. `native` selects the base model without inventing a variant
or parameter. `thinking` describes a thinking toggle, not a numeric medium tier.
Supported effort facts are not Provider parameter templates.

Family paths normalize `.`, `/`, `_`, and `-` separators to lowercase hyphenated
segments. `gpt-5.6-sol` becomes `llm.gpt-5-6-sol`; the official ID stays unchanged.
Families, specifications and task names must not collide, even with no inventory.

### Matching and validation

Model Driver membership is a finite exact ID set. Literal patterns and finite
`origin_model_id` arrays expand into exact entries during compilation; explicit
`models[]` entries win. All wildcard model membership is rejected, including
non-LLM membership. Defaults only supply missing semantics to an existing exact
entry. `resolve_model(driver, model)` rejects unknown IDs.

Inventory identity is resolved across all loaded drivers: instance
`model_driver_overrides` → Provider Rules `model_driver_overrides` → optional Provider matcher →
Provider Rules `model_driver_vendor_prefixes` (only when declared and the ID is `<vendor>/<model>`;
a miss is terminal) → exact ID → longest bounded
case-insensitive containment. A containment match must begin at a non-alphanumeric
boundary and end at the string end or a date-shaped suffix (`-YYYY-MM-DD`,
`-YYYYMMDD`, `-YYMMDD`, `-MMDD`). Equal longest candidates are ambiguous.
Provider failure and invalid overrides are terminal for that model. Unknown and
ambiguous IDs produce diagnostics and never enter the routable inventory.

Every effective, non-excluded LLM rule requires `llm`; non-LLM rules cannot carry
it. LLM ownership cannot redirect to a different driver. Duplicate specifications or bindings,
invalid efforts, undeclared membership, invalid normalized names and name collisions
fail catalog construction without Providers. Task references, `direct_only` and
graph cycles are validated when assembling the tree.

LLM rules cannot declare nonempty `logical_mounts`. Their admission belongs to
task-to-specification references. Independent non-LLM models retain mounts,
capabilities and canonical mappings. Non-LLM tasks served by an LLM explicitly
reference a specification in the default logical tree (`logical_tree/default`,
see [逻辑模型目录](aicc%20逻辑模型目录.md#默认逻辑树配置项2026-11-29)); the leaf must support the
requested API. An LLM is never automatically admitted solely for its capabilities.

The parser rejects schema v1 and removed fields: Model Driver `variants`,
`version_rules`, `version_order`, `model_pricing` and inline `pricing`. No alias,
upgrade path, old-directory redirect or default-price slot remains. A Model
Driver holds no absolute price or currency; its only price data is the relative
pricing of [价格组与相对价格](#价格组与相对价格2026-11-29), which produces no
price by itself. Missing channel price remains unknown, never zero or an origin
price estimate.

### Family weights and selection

Model Driver metadata declares version preference directly as `llm.weight` or
`llm.additional_specs[].weight` for each binding. The
Registry writes the declared value, unchanged, into the default
specification-to-family item. Routing does not parse versions from model names
or compare version tuples, so a model whose name has no recognizable version
still routes by its declared weight. The builtin drivers use `major * 10 + minor`
of the official release (`gpt-5.6 = 56`, `claude-opus-4-8 = 48`), but any
non-negative number is valid. A weight only needs to order families within its
specification; different specifications or vendors may reuse the same value
(`gpt-5.5` and `claude-opus-5-5` are both `55`) without conflict.

System, user and session overlays may override the weight through
`item_overrides` on the specification node (`llm.gpt-pro` item `llm.gpt-5-5`),
and the instance weight on the family node. An override only changes the
weight: membership and targets stay inventory facts. Raising `gpt-5.5` to `60`
selects it, setting it equal to `gpt-5.6` expands both, and `0` disables it.
Removing the override restores the metadata value. An override for a family or
instance that is currently absent is ignored until it returns.

Selection is uniform across API types. At each node, only the highest-weight
group of available items expands; ties expand together. A lower group is tried
only when no item in a higher group yields a candidate that passes admission and
hard filters. The expanded instances form one pool, and the scheduler profile
selects within it; exact ties keep the default order (families by path,
instances by exact model name). Additional instances do not duplicate the
specification reference or its weight. Experimental families require the
internal `RoutingRequest.allow_experimental` policy (false by default); once
allowed, they are not ranked behind stable families. No public RPC field was
added in this change.

### Static and dynamic trees

`ModelRegistry::build` creates definitions and all declared specifications before
registering inventory. A model-only `CatalogDocuments` with empty Provider Rules
and Known Providers is valid. With inventory `[]`, all task/specification views
are queryable, references and weights remain visible, and exact candidates are
empty. No families or executable models are invented.

A family is materialized from the intersection of catalog identity and inventory.
Its candidates additionally intersect supported efforts with inventory variants.
A missing effort has no candidate; it does not substitute another effort or base
model. Removing the final instance removes its family and incoming dynamic edge,
while preserving tasks, specifications and task weights. Other channels retain
the same family when the original channel disappears.

`:high` is a virtual family selector, not a `.high` directory. A family without a
suffix uses `default_effort`; a specification fixes `effort`. Tree expansion and
request routing retain that selected exact variant. Final wire parameter locking
is separate Provider/Adapter work.

LLM directories require Manual admission. The `llm` root is a namespace.
Tasks, specifications and families never fall back to a parent or another directory:
without a static candidate they return no candidate. The one built-in exception is the
fallback LLM `llm.fallback` (its small-model specifications stay in the catalog): it is off
by default; when an administrator turns it on in the usecase table, the seven LLM
usecases that have no static candidate are served by it with only the request's own hard
requirements. A failing Provider never routes to it; a model switch on failure comes only
from a usecase's manually set "when unavailable" policy. See
[aicc_router.md section 9](aicc_router.md#9-fallback-与失败处理). The single-model coverage
test may still require new non-`direct_only` specifications to be listed under
`llm.fallback`. Legacy `llm.{driver}.{model}` names are not aliases.

The registry has two overlay layers, `factory -> system` (the administrator's
`routing` settings); user layers and routing groups only choose a usecase's exact model
and never change the tree. Item graphs are checked for cycles. Rebuilds are deterministic;
RuntimeState publishes only complete valid snapshots and preserves the previous
snapshot on catalog or tree validation failure. Directory RPC shapes are unchanged.

## Source priority

Metadata has four independent sources. From highest to lowest priority they are:

1. system-config key `services/aicc/driver_metadata`
2. `$BUCKYOS_ROOT/etc/aicc/driver_metadata/local/`
3. the current cloud source delivered and replaced by NDN
4. builtin metadata compiled into AICC by the metadata source manager

Selection is performed independently for each `(catalog_kind, catalog_id)`.
When the same identity exists in more than one source, the resolver selects the
highest-priority complete JSON document. It never merges fields, rules, arrays,
or defaults across source documents. A higher-priority source only shadows the
identities that it actually contains; it does not replace the effective catalog
set as a whole. For example, if cloud contains `openai.provider.json` but not
`minimax.provider.json`, cloud OpenAI and builtin MiniMax are both effective.

The effective catalog set is the union of these per-identity winners. Only after
this source-selection step does AICC validate references and build the immutable
catalog snapshot. `models/`, `providers/`, and `known-providers/` use the same
selection rule. A Known Provider file is atomic by `catalog_id`; independently
overridable providers therefore need independently stable catalog IDs/files.

## Production source loading

The builtin source has no production runtime path. Its source files are kept in
exactly these three development directories and are compiled into AICC once by
the metadata source manager using `include_bytes!` or `include_str!`:

```text
src/frame/aicc/driver_metadata/models/
src/frame/aicc/driver_metadata/providers/
src/frame/aicc/driver_metadata/known-providers/
```

The metadata source manager owns the complete embedded file list, parses every document as
`MetadataSource::Builtin`, and rejects the complete builtin set when a document
is malformed or a catalog identity is duplicated. Provider-specific modules
must not embed, enumerate or expose their own copies of these files.

The local source enumerates direct `*.json` files from exactly three directories:

```text
$BUCKYOS_ROOT/etc/aicc/driver_metadata/local/models/
$BUCKYOS_ROOT/etc/aicc/driver_metadata/local/providers/
$BUCKYOS_ROOT/etc/aicc/driver_metadata/local/known-providers/
```

The directory name determines the catalog kind. Nested directories, symlinks and
non-JSON entries are rejected. A reload reads the complete tree twice and accepts
it only when both reads are identical. Its opaque revision is the SHA-256 digest
of the sorted relative paths and file contents.

The system-config source is one atomic value at key
`services/aicc/driver_metadata`:

```json
{
  "schema_version": 1,
  "model_drivers": [],
  "provider_rules": [],
  "known_providers": []
}
```

Each array contains complete catalog documents of the corresponding kind. The
system-config key revision is the source revision; using one key prevents a
reload from observing a mixture of independently updated documents. A missing
key means an empty system-config source at revision `0`.

`service.reload_settings` captures a fresh local content revision and a fresh
system-config key revision while preparing its invisible runtime candidate. Any
I/O error, malformed document, unsupported envelope version or source change
rejects the candidate and preserves the currently published RuntimeSnapshot.
Cloud `metadata_target_seq` remains independent of these two revisions.

All model parameters belonging to one origin vendor must be collected in that
vendor's single standalone file. The lowercase vendor slug is stable and must
not be split by model, API generation, or Provider Instance. Provider-vendor
parameters, including both origin vendors and aggregators, use one
`<provider-vendor-lowercase>.provider.json` file per vendor under a separate
`providers/` directory as specified by `provider_profile_schema.md`. Runtime
code must not compensate for missing metadata by branching on model names,
model-name prefixes, or Provider-vendor names.

For one origin model, the compiled exact entry overlays Model Driver defaults.
Rules from shadowed source documents do not participate.

## Provider integration boundary

The Provider upgrade is implemented separately from the v2 model kernel.
`static_inventory_models` is explicit channel inventory; neither Model Driver
membership nor Provider technical/pricing rules imply availability. Dynamic
success may only be supplemented for explicitly declared uncovered APIs via
`supplemental_inventory_api_types`. `catalog-only` profiles can further narrow
`static_inventory_models` per instance through `instance_rules.
enabled_inventory_models`, because a declarative channel may still only be
provisioned for a subset of them; discovery results are never filtered by it.
All inputs use the same identity resolver.

Executable presets are the intersection of `supported_efforts`, compiled Provider
mappings and observed channel restrictions. Inventory and lowering use the same
mapping lookup. `native` uses base; all other efforts use `reasoning-{effort}`,
including `reasoning-minimal` and `reasoning-thinking`. Invalid exact/cached
variants are rejected. A selected preset owns its thinking parameters after
canonical and request-rule rewrites.

Inventory schema 3 exposes `identity_source`, `inventory_source`,
`unmatched_models` and `unavailable_presets`; each model also records its default
`protocol_adapter_id`, and its `operations` hold qualified
`<protocol_adapter_id>/<operation_id>` bindings. `list_providers` includes identity,
preset and unpriced diagnostics; refresh replies include `unmatched_count`.
Old inventory caches and removed Provider fields are rejected.

A Provider price comes from discovery or from a ratio price (Model Driver
relative pricing × the Provider's `provider_pricing` basis); Provider Rules carry
no price ([provider_pricing_sources.md](provider_pricing_sources.md)). `Pricing`
supports `source_url`, `verified_at`, `ratio_exception`, cache reads/writes
(including one-hour writes), audio/image/video token rates, tiers, time windows
and add-ons on top of token or unit billing. Discovery, ratio prices and the
Credit price list share validation. Output/input token price ratios have no upper limit and do not
require `ratio_exception`. Cache read prices above input prices and cache write
prices above 10 times input prices require a non-empty `ratio_exception`.
Missing active rates or uncovered tiers return unknown. `AiUsage`
input/output totals include cache/reasoning tokens; modality/cache counts are
subsets. Undeclared provider `reported_cost` is never assumed USD.

Known Provider catalogs carry no exchange rates (`exchange_rates` is rejected);
prices are never converted between currencies. Routing estimates a request cost
in the Provider's currency from a 1,000 input / 1,000 output reference (request
estimates override it) with the same tier/time-window resolver as settlement.
Within the expanded pool, the scheduler profile
(default `balanced`; `cost_first` was removed) weighs this cost with quality and
preference; latency and error observations never rank candidates. Unknown quotes are last and fail a hard cost
budget. Specification and family weights only decide which branches expand.

See [Provider upgrade implementation](provider_upgrade_implementation.md) for
verified sources, regional scope, remaining channel gaps and validation.

## Decision capability keys（2026-09-25）

有限模型 `typesafe/jev-1.13.0` 的 `api_types` 为 `["decision"]`，沿用非 LLM logical_mounts。布尔 capabilities：`decision.choice`、`decision.score`、`decision.boolean`、`decision.probabilities`、`decision.structured_state`、`decision.structured_rules`；数值上限：`decision.max_questions`、`decision.max_options`、`decision.max_levels`、`decision.max_input_bytes`、`decision.max_state_question_bytes`。请求实际要求超限或缺失上限时拒绝。Jev 字节限制是本地保守限制，不能据此估算 token。完整契约、示例及核验来源见 [Decision API](decision_api.md)。

OpenRouter Jev 渠道通过 Provider Rules `capability_limits` 将上述模型事实收窄到
32000 context tokens 和 32000 input/state+question bytes；只对已有整数上限取 min，
不添加模型能力。字段完整契约见 [Provider schema](provider_profile_schema.md#56-能力收窄)。

## 价格组与相对价格（2026-11-29）

Model Driver 可以给精确模型写相对价格，作为各 Provider 比例价的参考；它本身不产生价格，只有某个 Provider 的价格项（`pricing/<provider_profile_id>.pricing.json`）给出这个价格组的基准值，该 Provider 上才有价格（[provider_pricing_sources.md](provider_pricing_sources.md) §2）。

```json
{
  "price_groups": [
    {"id": "token", "base": {"model": "gpt-6.1-terra", "dimension": "input_token"}},
    {"id": "video_second", "base": {"model": "sora-2", "dimension": "amount"}}
  ],
  "relative_pricing": [
    {"id": "gpt-6.1-terra", "group": "token", "input_token": 1.0, "output_token": 5.0, "cache_input_token": 0.05},
    {"id": "gpt-6.1-sol", "group": "token", "input_token": 2.0, "output_token": 10.0, "cache_input_token": 0.1},
    {"id": "sora-2-pro", "group": "video_second", "unit": "video_second", "amount": 3.0}
  ]
}
```

| 字段 | 约束 |
| --- | --- |
| `price_groups[].id` | 小写字母、数字、`-`、`_`，不重复。内置文件按计费单位分组：`token` 一组，按单位计价的按单位名各一组（`image`、`character`、`audio_second`、`video_second`、`request`、`second`、`megapixel`） |
| `price_groups[].base` | `model` 是本组的基准模型，`dimension` 是 `Pricing` 的一个 token 维度或 `amount`。基准模型必须在本组有相对价格，且这个维度正好是 1.0 |
| `relative_pricing[].id` | 精确模型 ID，`patterns` 展开之后必须存在；不重复。不能写通配，也不在 `patterns` 上写，免得一条通配规则给一批模型配上价格 |
| `relative_pricing[].group` | 必须是本文件的价格组 |
| 其余字段 | 与 `Pricing` 同构（各 token 维度含 `video_input_token` / `video_output_token`、`unit` + `amount`、`tiers`、`rules`、`addons`、`ratio_exception`），但没有 `currency`、`source_url`、`verified_at`、`estimated_cost`，也不允许 `time_windows`（峰谷是渠道行为）。数值是相对 1.0 的倍数：token 维度按每百万 token，单位维度按每单位。按 1.0 换成 `Pricing` 后必须通过价格校验 |

相对价格放在 `models` 之外的独立列表里：`models` 里出现的精确条目会遮住 `patterns` 展开出的同名模型，只为带一个价格就新增精确条目会改变模型的语义。

同一价格组里，模型之间的比例对每个 Provider、每个币种都一样；某个模型单独打折、某个币种比例不同，都接受误差，不写例外。

## Video generation contract（2026-10-22）

`video.generate` 模型必须在 `capabilities.video_generation` 声明厂商官方云 API 的合同（条件种类与
数量、关键帧位置、时长/比例/档位/尺寸/fps、音轨、组合规则）；Provider Rules 的同名字段声明渠道的真实
子集并整体替换它，OpenRouter discovery 再用 `/api/v1/videos/models` 的事实覆盖输出字段。三处使用同一
校验，未知字段拒绝；没有合同的模型不进入 `video.generate` 路由。合同字段、执行顺序与 Provider 支持矩阵
见 [统一视频生成协议](video_generation.md)。

## Protocol client fields（2026-11-27）

Provider Rules 与 Known Provider 支持到 `schema_revision: 2`。下表字段都要求 revision 2，revision 更低的文档带这些字段时
catalog 构建失败。字段语义、客户端集合与绑定解析顺序见 [Provider schema](provider_profile_schema.md#21-协议客户端)
§2.1 与 §5.2，客户端清单见 [protocol_clients.md](../../src/frame/aicc/protocol_clients.md)。

| 文档 | 字段 | 约束 |
| --- | --- | --- |
| Known Provider | `providers[].extra_protocol_adapters` | 有序 `[{id, credential?}]`；`id` 非空、不重复、不等于默认客户端 `protocol_adapter_id`；`credential` 与默认凭据同结构 |
| Known Provider | `providers[].state_namespace` | 非空；这家 Provider 的 provider state 命名空间 |
| Provider Rules | `models[]` / `patterns[]` 的 `protocol_adapter_id` | 规则级客户端；非空且不含 `/` |
| Provider Rules | `operations` 的限定值 | `<protocol_adapter_id>/<operation_id>`，两段都非空，只有一个 `/`；裸写 operation 不需要 revision 2 |
| Provider Rules | `model_driver_vendor_prefixes` | `vendor` 到 Model Driver ID 的映射；`vendor` 非空、小写、不含 `/`，目标 Model Driver 必须存在 |

Known Provider 的 `protocol_adapter_id` 语义改为默认客户端。与注册表的交叉校验在 Provider registry 装配时执行：
Known Provider 声明的客户端必须已注册，规则引用的客户端必须在该 Provider 的客户端集合内，限定绑定的 operation
必须在该客户端里注册。`discovery_behavior_id` 只剩 `standard-models`、`catalog-only`、`volcengine-ark-models`、
`openrouter-models`、`sn-models`；发现不再从模型列表读取模型事实（Kimi 的 `supports_*`、方舟的 `task_type`），
方舟的 `status` 保留。

Model Driver 新增布尔能力 `capabilities.document`：模型能直接读取请求里的文档部件（PDF 等）。它同时是 binding
feature `document`，与其它 feature 一样取 Model Driver、客户端 binding 和渠道的交集，Provider Rules 可以用
`remove_features` 删掉；`llm_understand_media` 按 `route.resolve` 的 `enabled_capabilities` 是否含 `document`
决定是否直接发文档。Model Driver 的 `schema_revision` 不变。

## Reviewed parameter descriptions

`capabilities.image_generation_parameters` records vendor image parameter enums,
defaults and numeric bounds. `capabilities.sampling_parameters` records fixed or
bounded sampling values; `effective_max` distinguishes the sampling ceiling from
the accepted API range. `active_parameters` is the activated parameter count;
`thinking_required` describes a model that cannot disable reasoning. These are
model metadata descriptions exposed with the existing capability map, not new
request validators or provider options. Image dimensions and every quality tier
are not automatically exercised by a default success cell.

Wire normalization continues to use Provider Rules `request_rules`. In particular,
Kimi K3.1 Pro's fixed sampling fields are omitted on native Kimi, SN and OpenRouter;
this follows the vendor recommendation to omit them and rely on fixed defaults.
The strict mock accepts the documented fixed values if supplied and rejects other
values, so omission does not become an invented vendor prohibition. Source review
and remaining validation scope: [2026-11-02 review](driver_metadata_review_20261102.md).

### Image count capacity

`capabilities.max_images` declares the vendor maximum image count per
`images.generate` request. Lowering rejects an explicit `n` above the effective
model/channel limit before canonical field mappings can remove or transform it.
Provider `capability_limits.max_images` can narrow this integer like other
numeric capacities. Omitted limits leave existing model behavior unchanged.
A single-image model declares `max_images: 1`; it must not erase a multi-image
request with an `omit` canonical mapping. Protocol-specific wire fields remain
the responsibility of the corresponding image codec.
