# AICC 自定义 Provider v2 TODO：网关 Profile + 显式客户端集合 + 接入时探测

日期：2026-12-04。状态：owner 当天已答复 Q1–Q14 和由答复引出的 R1–R3，全部裁决见 §4，按裁决改了 §1、§3、§5、§6；没有待定项，可以开工。代码未实施。行号基于 `0299b3294`，动手前先复核。

本文替代 `notepads/done/aicc-custom-provider-auto-probe-todo.md`：那份的目标（§1）和待定问题（§5）在这里有了裁决（§4），第二步思路（`aicc-provider-protocol-client-todo.md` §6 的 S1–S6）并入这里的任务。review 通过后旧文件归档。

路径约定：AICC 路径相对 `src/frame/aicc/src/`，Desktop 路径相对 `src/frame/desktop/`，`buckyos-api` 指 `src/kernel/buckyos-api/src/aicc_client.rs`。

## 1. 目标

沿用 owner 已有的要求：

1. 用户添加自定义 Provider 时只填 endpoint 和 token，不选协议客户端（auto-probe TODO §1）。添加时另有高级模式，手填探测会得出的结果（Q6）。
2. 实例用哪些客户端、每种 API 类型走哪个客户端，不靠猜（同上）。
3. 运行时不探测、不回退。探测只在添加时跑一次，结果直接用来构造实例（Q2、Q4）。
4. 只有 API 类型升级和协议客户端升级需要发版本，其余都靠配置（协议客户端 TODO 目标第 7 条）。
5. “基本可用”（协议客户端 TODO 的 Q16）：对得上模型目录的模型不写任何规则就能进入用途、完成对话；对不上的留在 `unmatched`，界面给出“映射到已有模型”和“等目录更新”两条出路；费用未知就显示未知。

本文新增的判断：

6. **常见的第三方网关和本地推理软件按“软件”接入，不按“协议”接入。** LiteLLM、CLIProxyAPI、LM Studio、Ollama 讲的都是标准协议，难点不在 wire 格式，而在：同一端点有几个协议族、哪个模型该走哪个客户端、怎么发现模型、模型名怎么写、要不要鉴权（§2.3）。这些差异除“发现”外都能用现有配置表达。所以每种软件是一个 Known Provider（下称“网关 Profile”），可在线更新；只有发现行为要写代码。
7. 通用的“其他兼容端点”仍然保留，用接入时探测得出客户端集合；探测拿不准的项交给用户确认，不猜。

## 2. 现状

### 2.1 自定义实例现在的形状

- settings 只有一个默认客户端：`ProviderSettings.protocol_family_id` / `protocol_adapter_id`（`settings/mod.rs:59`、`:63`），管理请求同形（`buckyos-api` 的 `ProviderValidateRequest`:5217、`ProviderAddRequest`:5339、`ProviderUpdateRequest`:5667）。后端要求必须显式给出（`service/settings_runtime.rs:402`）。
- 客户端集合是“默认客户端 + 同协议族里全部对自定义开放的客户端”：`provider/builtin/registry.rs:465` 的 `custom_profile_for_adapter` 按 `protocol_family_id` 过滤。哪些客户端开放写在 `openai`、`claude`、`gemini` 三份 `.provider.json` 的 `custom_provider_adapters` 里（schema `catalog/schema.rs:655`，校验 `catalog/validation.rs:311`）。
- 凭据跟着默认客户端走：同一函数把 profile 的凭据换成默认客户端声明的头（`registry.rs:471`）。集合因此不能跨协议族，因为各族的凭据头不同（Bearer、`x-api-key`、`x-goog-api-key`）。
- custom 的发现固定是 `standard-models`，按默认客户端的协议族选列表接口（`registry.rs:383`）。

### 2.2 歧义仍会让整个实例失败

- `resolve_binding`（`protocol/binding.rs:145`）在最高分候选里有多个、且都不是默认客户端时返回 `Ambiguous`（`:250`）。
- 库存构建把这个错误当成实例错误直接返回（`provider/inventory.rs:1178` 起，`:1192` 的 `map_err` 加 `?`）。只要网关列表里有一个模型命中歧义，整个实例库存就建不起来。
- 这就是 11-27 关闭入口的直接原因（auto-probe TODO §2）。入口关了以后，只有已有的 custom 实例会碰到，但它没有修。

### 2.3 实际网关长什么样（2026-12-04 按官方文档核对，来源见文末）

| 软件 | 同一端点上的接口 | 发现 | 模型名 | 鉴权 |
| --- | --- | --- | --- | --- |
| LiteLLM proxy | `/v1/chat/completions`、`/v1/responses`、`/v1/messages`、embeddings、images、audio、rerank | `/model/info`：每项有 `model_name`（管理员起的别名）、`litellm_params.model`（真实模型，带厂商前缀）、`model_info.mode`、上下文和费用 | 别名可以随便起，例如 `my-claude`，只看 `/v1/models` 对不上目录 | Bearer（virtual key） |
| CLIProxyAPI | `/v1` 下 Chat 和 Responses，`/v1/messages`（Claude），`/v1beta/models/{m}:generateContent`（Gemini） | `/v1/models` | 上游官方名 | `config.yaml` 的 `api-keys`；不配 key 时不鉴权。v6 和 v7 的路由有差异 |
| LM Studio | `/v1/chat/completions`、`/v1/responses`（0.3.29 起）、`/v1/messages`（0.4.1 起）、`/v1/embeddings` | `/api/v1/models`：`type`（llm / embedding / decision）、`context_length`、`max_context_length`、`loaded_instances` | `publisher/model`，多量化时写法待核对 | 默认不鉴权，可开 Require Authentication |
| Ollama | `/v1/chat/completions`、`/v1/responses`、`/v1/embeddings`；`/v1/messages`（0.14 起，Anthropic 子集） | `/api/tags` 列表，`/api/show` 的 `capabilities`（completion / vision / tools / thinking / embedding）和 `model_info.<arch>.context_length` | `qwen3.8:27b`、`:latest` | 本地不鉴权 |

由此得出“单纯 OpenAI 兼容”搞不定的四点：

1. **一个端点有多个协议族。** custom 只能单族（§2.1）。
2. **跨协议翻译有损。** Claude 的 thinking 签名、Gemini 的 thought signature 经 Chat Completions 一转就丢，多轮工具调用会坏。Claude 模型应走 Messages，Gemini 模型应走 generateContent。LiteLLM 文档也写明，`/v1/messages` 打到非 Anthropic 模型时是内部转成 Responses 或 Chat 的。
3. **发现信息差别大。** LiteLLM 的别名只有通过 `/model/info` 才能对上目录；LM Studio、Ollama 的原生接口给出 API 类型和上下文，标准 `/models` 只有 ID。
4. **模型名和鉴权不统一。** 见下一节。

### 2.4 其它缺口

- **每个客户端的 base 没有落地。** 协议客户端 TODO 的 P1-11 未做。现在 Claude 客户端在 base 不以 `/v1` 结尾时自己补 `/v1/messages`（`protocol/claude_messages.rs:262`），OpenAI 平台客户端改成 `{base}/{path}` 后不再补 `/v1`（协议客户端 TODO §9.7）。同一主机上要组合三个协议族，路径必须逐客户端给出。
- **没有“无凭据”。** `CredentialKind` 只有 Bearer、NamedHeader、FalKey、GlmJwt（`protocol/auth.rs:10`）；向导要求填 API key（`src/app/ai-center/components/providers/wizard/connectionValidation.ts:39`）。LM Studio、Ollama 默认不鉴权，用户只能填一个假 key。
- **模型名匹配。** `match_model`（`catalog/mod.rs:726`）先精确匹配，再做带边界的包含匹配。`Qwen/Qwen3.8-27B`、`qwen/qwen3-8b` 能匹配；Ollama 的 `qwen3.8:27b` 匹配不上。`provider_model_id` 不允许带 `@`（`provider/mod.rs:676`，因为 `@` 是 AICC 精确模型名里实例的分隔符），LM Studio 多量化时如果出现 `model@q4_k_m` 这种写法会被拒绝，待核对。
- **自定义实例默认不进用途。** 没有思考档位（`provider/inventory.rs:1308` 对 `custom` 跳过默认规则的 variant 映射），基础模型只有写了 `server_default_routes` 才进 `llm.chat` 等用途（`model/mod.rs:985` 起）。S3（协议客户端 TODO 的 Q13 已同意）没做。
- **平台功能记在 Model Driver 里。** `web_search` 等在模型目录里声明，渠道只能用 `remove_features` 去掉。自定义实例没有渠道规则，会把本地部署根本没有的平台功能也算进去（auto-probe TODO §5.1）。
- **探测相关的残留。** 客户端描述里已经有 `probe_path`、`probe_priority`（`protocol/adapter.rs:168`），但从不发请求，只在“只给协议族、没给客户端”时挑第一个客户端（`protocol/adapter.rs:1160`、`:1214`），并通过 `protocol_adapter.list` 导出（`service/mod.rs:2322`）。
- **Desktop。** 卡片已从 `src/app/ai-center/components/providers/wizard/StepChooseType.tsx` 去掉；`StepConnection.tsx:504` 起的协议族下拉、`connectionValidation.ts:35`、`src/api/aicc_mgr.ts:1514`–`1561` 的请求构造、`ProviderDetailPanel.tsx:413`、`:428` 的 custom 分支都还在。e2e 里 4 个经向导新建 custom 的用例是 `test.skip`（`tests/e2e/pages/ai-center.spec.ts:56`、`:83`、`:122`、`:259`）。`buckyos_admin` 手册写着不能新建 custom（`src/apps/jarvis_agent/agent/cmd_skills/buckyos_admin/references/providers.md:15`）。

## 3. 方案

### 3.1 三个入口，一个实例形状

向导里分三类：

- **云服务商**：现有 Known Provider，不变。
- **自建与网关**：新增的网关 Profile（LiteLLM、CLIProxyAPI、LM Studio、Ollama），以及只讲一种协议的老牌推理软件的单协议 Profile（§3.2 末尾，Q5）。Known Provider 加一个展示分类即可，向导自动列出，不需要客户端改版本。
- **其他兼容端点**：重开的 custom。填 endpoint 和 token，点“探测”，得到客户端集合，用户确认后保存。探测识别出是某个网关软件时，提示改用对应的网关 Profile。添加页有高级模式：不探测，直接手填客户端列表（以及端点没有模型列表时的模型名），得到的东西和探测结果相同（Q6）。

三类最终都落到同一个实例形状：**显式、有序的客户端列表**，第一个是默认客户端，每项可以带自己的 base 模板和凭据形式：

```json
"protocol_adapters": [
  { "id": "openai-responses" },
  { "id": "legacy-openai-chat-completions" },
  { "id": "claude-messages", "base_url": "{origin}" },
  { "id": "gemini-generate-content", "base_url": "{origin}/v1beta", "credential": { "kind": "bearer" } }
]
```

Known Provider 的 `protocol_adapter_id` + `extra_protocol_adapters` 已经是这个形状（`{id, credential?}`），这里补上 `base_url`，custom 实例的 settings 改成直接存这份列表。custom 不再“默认客户端 + 整个协议族”，集合是谁就是谁，歧义的来源大大减少，也可以跨协议族。

### 3.2 网关 Profile 草案

都是 `driver_metadata/known-providers/*.known-provider.json` 加 `driver_metadata/providers/*.provider.json`，`base_url_template` 的写法参照现有的 `vllm-omni`。下面的端口、客户端、路径是起草用的，每家都要用真实实例核对后再定。

**`litellm`**
- base：`http://{host}:4000/v1`。
- 客户端：默认 `openai-responses`（与 SN 一致，SN 本身就是 LiteLLM），extra 是 `openai-chat-completions`、`claude-messages`（base `{origin}`）、`openai-embeddings`、`openai-images`、`openai-audio`。
- 规则：`{"match": {"model_driver_id": "claude"}, "protocol_adapter_id": "claude-messages"}`。按 `match_rule.md`，Provider model rule 支持 `model_driver_id` 维度，不用写代码。
- 发现：新增 `litellm-model-info`（§5 C7）。

**`cliproxyapi`**
- base：`http://{host}:8317/v1`（默认端口待核对）。
- 客户端：默认 `openai-responses`（Codex、GPT），extra 是 `legacy-openai-chat-completions`（Qwen 等其它上游）、`claude-messages`（base `{origin}`）、`gemini-generate-content`（base `{origin}/v1beta`）。
- 规则：`claude` 走 `claude-messages`，`gemini` 走 `gemini-generate-content`，其余默认。
- 发现：`standard-models`。费用未知（上游是订阅额度）。
- 待核对：各族客户端的凭据头它是否都认，不认的话在 extra 里写 `credential: bearer`；v7 推荐的 `/api/provider/{provider}/v1/messages` 路由要不要用。

**`lmstudio`**
- base：`http://{host}:1234/v1`。凭据可选（C4）。
- 客户端：默认 `legacy-openai-chat-completions`，extra 是 `openai-embeddings`。`openai-responses`、`legacy-claude-messages` 先不加：本地模型走 Chat 足够，加了反而要处理版本差异。
- 发现：新增 `lmstudio-models`。

**`ollama`**
- base：`http://{host}:11434/v1`。凭据可选。
- 客户端：默认 `legacy-openai-chat-completions`，extra 是 `openai-embeddings`。Anthropic 兼容是子集，不加。
- 发现：新增 `ollama-tags`，同时做模型名归一。

**单协议 Profile（Q5）**

owner：“还有一些经典的单协议支持也应做（一些老软件）”。这里理解为只实现一种协议（几乎都是 OpenAI Chat Completions，部分带 embeddings）的老牌推理软件。owner 确认按这个理解（R2），不为 Ollama 原生 `/api/chat` 这类非 OpenAI 协议新增客户端。

这类 Profile 只有配置，不写代码：默认客户端 `legacy-openai-chat-completions`，支持向量的加 `openai-embeddings`，发现用 `standard-models`，凭据可选（C4）。没有 `/models` 的走手填模型名（C10 的高级模式，S5）。下表的默认端口和“向量”一列按记忆起草，这次没有逐个查文档，C8 逐个核对。第一批是 `llama-cpp`、`vllm`、`sglang`、`localai`、`xinference`（R2），表里其余的有需求再加：

| Profile | 软件 | 默认 base | 向量 |
| --- | --- | --- | --- |
| `llama-cpp` | llama.cpp `llama-server` | `http://{host}:8080/v1` | 有 |
| `vllm` | vLLM | `http://{host}:8000/v1` | 有 |
| `sglang` | SGLang | `http://{host}:30000/v1` | 有 |
| `tgi` | Hugging Face TGI（Messages API） | `http://{host}:8080/v1`（容器常见映射，待核对） | 无 |
| `text-generation-webui` | oobabooga text-generation-webui | `http://{host}:5000/v1` | 有 |
| `localai` | LocalAI | `http://{host}:8080/v1` | 有 |
| `xinference` | Xinference | `http://{host}:9997/v1` | 有 |
| `koboldcpp` | KoboldCpp | `http://{host}:5001/v1` | 无 |
| `fastchat` | FastChat OpenAI API server | `http://{host}:8000/v1` | 有 |

这类软件常把文件名当模型 ID（例如 llama.cpp 给出 `Qwen3-8B-Q4_K_M.gguf`），通用匹配对不上时就进 `unmatched`，用实例规则的 `model_driver_overrides` 映射到已有模型（目标第 5 条的出路）。要不要为常见的 GGUF 写法在发现里做归一，看第一批的实测结果再定。

### 3.3 通用端点的探测

只在添加时跑（Q4）：`provider.probe`（新增）返回一份草稿，用户确认后经 `provider.validate` / `provider.add` 用它构造实例。探测报告不存，实例创建以后不再探测，刷新模型也不重跑。

1. **base 候选。** 用户填的 base；路径为空时再试 `{origin}/v1`。
2. **识别软件。** 只发免费的 GET。LiteLLM 看 `/model/info`，LM Studio 看 `/api/v1/models`，Ollama 看 `/api/version`（CLIProxyAPI 用什么特征待核对）。命中就返回建议的网关 Profile，界面提示切换，base 和 token 带过去。
3. **按协议族列模型。** OpenAI 族 `{base}/models` 发 Bearer，Claude 族 `{origin}/v1/models` 发 `x-api-key`，Gemini 族 `{origin}/v1beta/models` 发 `x-goog-api-key`。由此得出有哪些协议族、各族认哪种凭据头。
4. **按客户端测接口是否存在。** 对每个对自定义开放的客户端，按它声明的 `probe_path` 发一个空 JSON 体的 POST。404 或 405 表示没有这个接口；400、415、422 表示有；401、403 表示有但凭据不对；超时和 5xx 记为未知。空体不可能触发推理，不产生费用。
5. **组装草稿。** 给出每个客户端的状态和证据（状态码），按 Q9 的偏好预选，再用现有的库存构建预演每个模型、每种 API 类型最终走哪个客户端。未知项和有冲突的项标成“需要确认”。

探测声明属于客户端，跟客户端一起发版本：把现在的 `probe_path` 扩成真正的探测声明，删掉 `probe_priority` 和“只给协议族”的取法（§2.4）。探测流程本身不写厂商分支；第 2 步的软件特征写进对应网关 Profile 的 Known Provider（新增字段），也可以在线更新。

## 4. 裁决记录（owner 2026-12-04）

引号里是原话。

- **Q1 网关 Profile 怎么归类。** “按你的建议”。放进 Known Provider，加 `ui_hints.category: "gateway"`，向导分“云服务商 / 自建与网关 / 其他兼容端点”三组，不另立一类 catalog。
- **Q2 探测能发什么请求。** “按你的建议”。只发列表 GET 和空体 POST（§3.3），不发真实推理。协议客户端重构“不新增探测”的约束在接入时放开，运行时仍然不探测。
- **Q3 探测拿不准时怎么办。** “按你的建议”。不猜：按固定偏好预选，未知和冲突项必须用户确认才能保存。
- **Q4 结果存哪里、什么时候重跑。** “我理解是添加 provider 的时候才需要探测？探测的结果已经在构造 custom provider 的时候用了”。探测只在添加时跑，结果直接构造实例的客户端列表；不存探测报告，详情页不提供“重新探测”，刷新模型不重跑。实例建好以后客户端列表不能改，只能删掉重加（R1）。
- **Q5 先支持哪些软件。** “好，但还有一些经典的单协议支持也应做（一些老软件）”。第一批 LiteLLM、CLIProxyAPI、LM Studio、Ollama；另加单协议 Profile（§3.2 末尾，第一批见 R2）；new-api、one-api 等有需求再排。
- **Q6 保留手动指定吗。** “好，这个是在添加里的高级模式里的（不通过探测通过手填得到探测的结果）”。手动指定是“其他兼容端点”添加页的高级模式，产出与探测相同的客户端列表。M1 先上线高级模式，探测在 M3 补上。
- **Q7 已有的 custom 实例。** “breaking change”。不迁移、不展开。后果见 §5 末尾的“已知后果”。
- **Q8 歧义。** “按你的建议”。只滤除这个模型的这个 API 类型，原因记 `ambiguous_binding`（C1）。
- **Q9 同一能力有多个客户端时默认选谁。** “按你的建议”。同分时先选与模型原厂同协议族的客户端，再选默认客户端；原厂协议族写进 Model Driver（C5）。其余模型按协议客户端 TODO 的 Q12，OpenAI 族默认生态口径 Chat。网关 Profile 仍可在规则里写死。
- **Q10 平台功能。** “按你的建议”。通用 custom 实例默认去掉依赖平台的 feature（先是 `web_search`），名单写进 custom 的内置规则，可在线更新；网关 Profile 按实测声明（C6）。
- **Q11 模型名归一放哪里。** “按你的建议”。放在各自的发现行为里，发现结果新增“用于匹配的 ID”，调用仍用原始 `provider_model_id`；不在 Provider Rules 里加 ID 变换规则（C7）。
- **Q12 无凭据。** “按你的建议”。Known Provider 的凭据可以声明 `required: false`，实例不带凭据时不发鉴权头；custom 由探测结果或高级模式决定（C4）。
- **Q13 LiteLLM 的费用。** “如果管理员有配置，就当价格使用。不过这个是管理员看到的费用 cost，并不是对用户的 usage limit。本地 limit 要转换成 credit”。落法：
  - LiteLLM 管理员配置的每 token 价格，按 `provider_pricing_sources.md` 的来源 1（Provider 实时价，`discovery`）填进 `DiscoveredModel.pricing`，币种 USD。它是 Provider 成本价，进 usage 的 `finance_*`，路由的 `max_estimated_cost`、`not_pricier` 用它。
  - LiteLLM 自己的 key 预算、速率限制不映射成 AICC 的用户限额。用户侧照旧走 Credit：Credit 价目表，或“Provider 成本 × `credit_rates`”（`aicc_user_policy.md` §3，`provider_pricing_sources.md` §7）。不需要新机制。
  - 管理员没配、只来自 LiteLLM 内置价格表的数不算，仍是 unknown（“宁可没有价格，也不估算”）。两者在 `/model/info` 里怎么区分要核对，区分不了怎么办见 R3。
- **Q14 Ollama 的上下文。** “按你的建议”。第一版用 `/api/show` 给的模型上限，在 Profile 说明里写清服务端实际按 `num_ctx`；要不要读 `num_ctx` 另议。

R1–R3 是由上面的答复引出的问题：

- **R1 实例创建后怎么改客户端列表。** “只能删掉重加”。客户端列表只在添加时由探测或高级模式给出，`provider.update` 不接受它；详情页只读展示（C3、C10）。
- **R2 单协议 Profile 的范围。** “好，按你的建议来”。第一批 `llama-cpp`、`vllm`、`sglang`、`localai`、`xinference`（多数人在用、都带向量），§3.2 表里其余的有需求再加。“老软件”按 OpenAI 兼容的单协议软件理解，不新增客户端。
- **R3 LiteLLM 价格的来源区分。** “好，按你的建议来”。`/model/info` 里能区分就只取管理员配置的价格；区分不了就整份按 unknown，并报告 owner，不拿 LiteLLM 内置价格表凑数（C7）。

## 5. 任务

硬约束：

- **内置 Provider 对上游发出的请求不变。** 用现有的 golden lowering 测试（`call::tests::every_builtin_provider_operation_has_a_golden_lowering_binding`）把关，URL、头、请求体的变化都算缺陷。
- 运行时不探测、不回退。探测只在添加时调用的 `provider.probe`。
- 能用配置表达的不写代码。每种网关软件允许的代码只有发现行为；需要方言时按 `protocol_clients.md` 的规则单独报告 owner。
- 每个任务单独可合入。
- breaking change（Q7）：旧 custom 实例不迁移，settings 的旧字段不保留。后果见本节末尾。

### 里程碑

- **M1 重开入口（高级模式）**：C0–C5、C8 里不依赖新发现行为的 Profile（`cliproxyapi` 和单协议 Profile）、C10 的高级模式部分、C11、C12 的对应用例。
- **M2 网关 Profile 补全**：C6、C7、C8 其余 Profile。
- **M3 探测**：C9、C10 的探测部分、C12 剩余验收。

### C0 基线

- [ ] 在 `src/` 下跑 `cargo test -p aicc -- --test-threads=1`，记下基线失败的用例。
- [ ] 跑 Desktop e2e 的 `ai-center.spec.ts`，记下基线。

### C1 歧义只滤除这一项（Q8）

- [ ] `provider/inventory.rs:1178` 起：`BindingResolveError::Ambiguous` 不再变成实例错误，改为写一条 `FilteredProviderCapability`，`reason: "ambiguous_binding"`，`operation_id` 为空；候选列表写进日志。`UnknownAdapter`、`InvalidDefault` 等其它错误仍然失败。
- [ ] `buckyos-api` 的 `FilteredProviderCapability`（:5301）是否加 `candidates` 字段，随实现定；`reason` 的取值写进文档。
- [ ] lowering 里的 `AmbiguousDefaultOperation`（`call/mod.rs:842`）保留；库存已滤除，正常路径走不到。
- [ ] 单测：默认客户端是 `openai-images` 的 custom 实例，列表里有一个图片模型和一个 LLM 模型，图片可用，LLM 记 `ambiguous_binding`，实例健康。
- [ ] Desktop 的 Validation 页和模型清单页给这个原因配文案。

### C2 每个客户端的 base（P1-11 的必要部分）

- [ ] Known Provider 的默认客户端和 `extra_protocol_adapters` 每项都能带 `base_url` 模板，`{base}` 是实例 base，`{origin}` 是协议加主机；写绝对地址表示另一个主机。
- [ ] 客户端描述声明自己的默认模板，没写模板时用它。默认模板要让现有内置 Provider 的 URL 不变（例如 Claude 客户端保留“base 以 `/v1` 结尾时不再补”的现行为，`protocol/claude_messages.rs:262`）。
- [ ] 各族的模型列表（`provider/builtin/anthropic_models.rs:160` 等）用默认客户端解析出的 base。
- [ ] P1-11 里其它几项（`operation_base_urls` 的替换、MiniMax、百炼、豆包语音、rerank 的路径改写）不在本文范围，可以一并做，也可以留在 P1-11。
- [ ] 快照验收：内置 Provider 的 URL 不变。

### C3 显式客户端列表

- [ ] settings：`ProviderSettings` 的 `protocol_family_id`、`protocol_adapter_id`（`settings/mod.rs:59`、`:63`）换成 `protocol_adapters: [{id, base_url?, credential?}]`，只有 custom 读。`buckyos-api` 的 validate、add 请求同步，WebSDK 同步；`ProviderUpdateRequest`（:5667）不加这个字段，并删掉它现有的 `protocol_family_id`、`protocol_adapter_id`（:5683、:5685）以及 `provider.update` 里改 custom 客户端的分支（`service/mod.rs:1464`–`1470`）。它是 `deny_unknown_fields`，带上客户端字段的更新请求会被拒（R1）。
- [ ] 校验：非空；每项已注册、对自定义开放、不重复；可以跨协议族；`base_url` 模板合法。
- [ ] 运行时：`custom_profile_for_adapter`（`provider/builtin/registry.rs:465`）改成按列表构造客户端集合；每个客户端的凭据按它自己声明的头渲染，列表项里写了 `credential` 时用写的（复用 Known Provider extra 的凭据机制）。`provider/runtime.rs:455`、`:662` 两处同步。
- [ ] “对自定义开放”改由客户端自己声明（S1）：`AdapterDescriptor` 加字段，删掉三份规则里的 `custom_provider_adapters` 和对应的 schema、校验（`catalog/schema.rs:655`、`catalog/validation.rs:311`）。`protocol_adapter.list` 的 `custom_provider_selectable` 改从描述里读（`service/mod.rs` 一带）。`protocol_clients.md` 的“对自定义开放”列随之由测试生成。
- [ ] 发现：custom 仍用 `standard-models`，协议族取列表第一个客户端的族。
- [ ] 旧实例（Q7，breaking）：不展开、不迁移。`protocol_family_id`、`protocol_adapter_id` 两个字段直接删除；升级说明写清要先删掉旧 custom 实例、再去掉其它实例上的这两个字段（见“已知后果”）。
- [ ] 去掉 `probe_priority`、`probe_candidates` 和只给协议族时的取法（`protocol/adapter.rs:1160`、`:1214`）；`probe_path` 留给 C9。

### C4 无凭据（Q12）

- [ ] 先核对 `ProviderAuthConfig`（`provider/mod.rs:232`）现在能否不带凭据；不能的话加“无凭据”这一种。
- [ ] Known Provider 的凭据声明可以写 `required: false`；实例不带凭据时，transport 不发鉴权头。
- [ ] 向导：`required: false` 时 API key 不必填（`connectionValidation.ts:39`）。

### C5 默认绑定：原厂协议族优先（Q9）

- [ ] Model Driver 加原厂协议族字段，`anthropic`、`gemini`、`openai` 三份 `.model.json` 填上；其它厂商不填。
- [ ] `resolve_binding`（`protocol/binding.rs:145`）的同分规则：先选与模型原厂同协议族的客户端，再选默认客户端。`BindingQuery` 带上模型的原厂协议族。
- [ ] 验证这条规则对内置 Provider 的选择没有影响（golden lowering 测试和 `provider_operation_bindings.md` 不变）；有影响就逐条报告。
- [ ] 单测：同时有 `openai-chat-completions` 和 `claude-messages` 的实例，Claude 模型的 `llm` 落到 `claude-messages`，其它模型落到默认客户端。

### C6 认识的模型自动进入用途（S3，协议客户端 TODO 的 Q13 已同意）

- [ ] custom 和网关 Profile 的实例：对上了目录、有 LLM 规格的基础模型，按“端点默认”（`LogicalItemSource::ProviderDefault`，不发思考参数）自动进入它的规格本来挂载的 LLM 用途。改 `model/mod.rs:985` 起的默认模式：由“只认 `server_default_routes`”改成“默认推导，`server_default_routes` 可覆盖”。仅供直连的规格、实验模型的现有限制不变。
- [ ] 实例规则里可以关掉自动准入，或者逐模型覆盖。
- [ ] `design/aicc/provider_server_defaults.md` 里“不因为发现到 LLM 就自动准入”的约定改掉。
- [ ] 平台功能（Q10）：custom 的内置规则默认 `remove_features: ["web_search"]`，名单可更新。

### C7 发现行为

每个都在 `provider/builtin/registry.rs:31` 的 `discovery_behaviors()` 注册，写进 `protocol_clients.md` 的发现列表。结果只填 `DiscoveredModel`（`provider/inventory.rs:423`）已有的字段，加上 Q11 的“用于匹配的 ID”。

- [ ] `litellm-model-info`：GET `{origin}/model/info`。`model_name` 作为 `provider_model_id`；`litellm_params.model` 去掉厂商前缀后作为匹配 ID，厂商前缀按 `model_driver_vendor_prefixes` 对到 Model Driver；`model_info.mode` 映射成 `api_types`（chat、embedding、image_generation、audio_transcription、audio_speech、rerank……完整取值待核对）；上下文进上下文窗口。待核对：普通 virtual key 能否读 `/model/info`；读不到时退回标准 `/models`，并在验证结果里说明别名可能对不上。
- [ ] `litellm-model-info` 的价格（Q13）：管理员配置的每 token 价格填进 `DiscoveredModel.pricing`（币种 USD，来源记 `discovery`）；LiteLLM 内置价格表的数不取；先核对 `/model/info` 里两者怎么区分，区分不了就整份按 unknown，并报告 owner（R3）。不读 key 的预算和速率限制。单测覆盖“有配置价格”“只有内置价格”“没有价格”三种响应。
- [ ] `lmstudio-models`：GET `{origin}/api/v1/models`。`type` 映射成 `api_types`（`decision` 先不收）；`max_context_length` 或 `context_length` 进上下文窗口；未加载的模型照样可用（LM Studio 会按需加载）。
- [ ] `ollama-tags`：GET `{origin}/api/tags`，再逐个 `/api/show`（限并发，结果缓存到下次刷新）。`capabilities` 映射成 `api_types` 和 features；上下文取 `model_info.<arch>.context_length`（Q14）；匹配 ID 把 `:` 换成 `-`，去掉 `:latest`。
- [ ] 每个行为配一份真实响应样本做单测（放 `protocol/testdata/` 或 provider 测试目录，按现有惯例）。
- [ ] `provider/mod.rs:676` 不允许 `@`：核对 LM Studio、Ollama 是否会给出带 `@` 的 ID；会的话在发现行为里转写，调用时还原，或者报告 owner 定。

### C8 网关 Profile（配置）

- [ ] `cliproxyapi`（M1，只需 C2、C3 的凭据机制）。
- [ ] 单协议 Profile 第一批：`llama-cpp`、`vllm`、`sglang`、`localai`、`xinference`（M1，只需 C4；R2）。
- [ ] `litellm`、`lmstudio`、`ollama`（M2，需要 C7）。
- [ ] 内容按 §3.2；每家先拿真实实例核对端口、路径、凭据头。单协议 Profile 至少核对默认端口、`/v1/models` 是否存在、模型 ID 的写法。
- [ ] Known Provider 加 `ui_hints.category`（Q1），以及 C9 用的软件特征字段。
- [ ] 跑 `call::tests` 和 catalog 校验，新增绑定写进 `provider_operation_bindings.md`。

### C9 探测（M3）

- [ ] 新 RPC `provider.probe`：输入 base 和可选凭据，输出建议的 Profile（若识别出软件）、各协议族列表结果、每个客户端的状态和证据，以及预选的客户端列表。不写 settings。
- [ ] 客户端描述里的 `probe_path` 扩成探测声明，按 §3.3 第 4 步执行；探测流程按协议族组织，不写厂商分支。
- [ ] 软件识别读 Known Provider 里声明的特征（C8），不写在代码里。
- [ ] 每个请求设短超时，总耗时设上限；探测失败时用户可以转到高级模式手填（Q6）。
- [ ] 单测用 mock server 覆盖：只有 Chat、只有 Responses、OpenAI 加 Claude 双族、401、全部超时。

### C10 Desktop

- [ ] `StepChooseType.tsx`：按 `ui_hints.category` 分组；加回“其他兼容端点”卡片（图标、文案沿用旧的 `aiCenter.wizard.customProvider` 一族 key，文案改成“填地址和 key，探测接口”）。
- [ ] `StepConnection.tsx:504` 起：删掉协议族下拉。“其他兼容端点”的添加页默认是探测（M3），另有高级模式（M1 先做）：手填客户端列表，每项可填 base 模板和凭据形式，得到的东西和探测结果相同（Q6）。M3 的探测结果展示状态、证据和“需要确认”标记，识别出软件时给出切换提示；确认后直接用来构造实例（Q4）。
- [ ] 高级模式里，端点没有模型列表时可以手填模型名（S5），存进 settings 已有的 `discovery` 快照（`settings/mod.rs:81`）。后端已支持：实例配置的快照在发现失败时作为后备库存（`provider/builtin/registry.rs:402` 起）。填的名字同样要对上模型目录。
- [ ] `connectionValidation.ts:35`：改成至少选一个客户端；API key 按 C4 处理。
- [ ] `src/api/aicc_mgr.ts:1514`–`1561`：请求改发 `protocol_adapters`；`custom_provider_rules.ts` 里依赖单一默认客户端的地方同步。
- [ ] `ProviderDetailPanel.tsx:413`、`:428`：custom 详情只读显示客户端列表，旁边说明“要改协议客户端，删除后重新添加”（R1）；不提供“重新探测”（Q4）。
- [ ] mock 数据（`src/app/ai-center/mock/store.ts`）同步，`?data=mock` 预览能走通新向导。
- [ ] i18n。

### C11 文档与手册

- [ ] `design/aicc/provider_profile_schema.md`：§1.2、§2.1 的“自定义实例”一条、§4 改成显式客户端列表；加网关 Profile 的说明；删 `custom_provider_adapters`。
- [ ] `design/aicc/provider_ui_backend_mapping.md`：`protocol_family_id`、`protocol_adapter_id`、`custom_provider_selectable` 三行；“Loading and errors”的第 6 条；“自定义 Provider 的默认操作”一节和候选表（按 C3、C5 重写）；“不支持的能力项”加 `ambiguous_binding`。
- [ ] `src/frame/aicc/protocol_clients.md`：自定义开放的来源、探测声明、新发现行为。
- [ ] `design/aicc/provider_server_defaults.md`：C6。
- [ ] `buckyos_admin` 手册（`references/providers.md:14`、`:15`）：去掉“不能新建 custom”，写清三类入口和网关 Profile。
- [ ] 归档 `notepads/done/aicc-custom-provider-auto-probe-todo.md`。

### C12 测试与验收

- [ ] 恢复 `ai-center.spec.ts` 的 4 个 `test.skip`（:56、:83、:122、:259），按新向导改写；首个用例里“卡片不存在”的断言改回来。规则编辑的 2 个可以改成预置实例。
- [ ] 新增 e2e：网关 Profile 添加流程；“其他兼容端点”的高级模式（手填客户端列表、手填模型名）；M3 加探测流程（mock）。
- [ ] 真实验收，每种第一批软件一个真实实例：
  - 经向导添加，模型被识别，不写规则，在 `llm.chat` 上完成一次对话（没有别的 Provider 排在前面）。
  - LiteLLM 和 CLIProxyAPI 各用一个 Claude 模型，做一次带 thinking 的多轮工具调用，确认走的是 Messages 客户端、签名回放正常。
  - 各做一次 embedding。
  - 换一个目录里没有的模型名，确认它进 `unmatched` 并带两条出路。
  - LiteLLM 配一个管理员价格：库存带上该价格，对话后 usage 的 `finance_*` 有值；配了 `credit_rates` 的用户按 Credit 扣费（Q13）。
- [ ] 单协议 Profile：第一批每个至少一个真实实例跑通添加和一次对话；没有 `/models` 的用高级模式手填模型名跑通。
- [ ] M3：把每种软件当成“其他兼容端点”探测一次，确认识别和客户端状态正确；再用一个单协议软件（例如 vLLM）当未知端点跑通。
- [ ] `cargo test -p aicc` 不比基线差；golden lowering 和 `provider_operation_bindings.md` 不变（新增 Profile 的行除外）。

### 已知后果（Q7 breaking）

- `ProviderSettings` 是 `deny_unknown_fields`（`settings/mod.rs:53`），整份 settings 一次解析（`settings/mod.rs:146`）。C3 删掉 `protocol_family_id`、`protocol_adapter_id` 以后，旧 Zone 的 settings 里只要有任何一条 Provider 还带着这两个字段，整份 settings 都解析失败，AICC 读不到任何 Provider，不只是 custom 实例。
- 带这两个字段的不只是 custom：旧版本写入的 Known Provider 实例也可能带 `protocol_adapter_id`（托管 SN 已经不写，见协议客户端 TODO §9.1）。实施前先在 DV 环境看一眼现有 settings。
- 升级做法写进提交说明和 `buckyos_admin` 手册：升级前在 AI Center 删除旧 custom 实例；其它实例上的这两个字段由管理员删掉，或者删掉实例重新添加。不写迁移代码。

## 6. 不做

- 运行时探测、失败回退；实例创建后重新探测（Q4）。
- 价格：除 LiteLLM 管理员配置的价格（Q13）外，网关费用一律未知。LiteLLM 也在响应里报单次实际费用，接成 `reported_cost` 要让客户端读它的报法（据记忆是响应头 `x-litellm-response-cost`，待核对），另议。
- 把网关自己的预算、速率限制映射成 AICC 的用户限额（Q13：用户限额只用 Credit）。
- custom 的思考档位：要思考档位就用网关 Profile 的规则或实例规则声明（与协议客户端 TODO §6 的“不做”一致）。
- new-api、one-api、Azure 等其它网关，有需求再排。
- `gemini-interactions` 是否对自定义开放（Gemini review 提出的问题，另议）。
- SN 改用 `litellm-model-info`：可行，但 SN 的发现正在按 P1-13 处理，另立。
- 需要账号体系的形态：Ollama Cloud、LM Studio 的远程连接等。

## 7. 参考来源（2026-12-04 核对）

- LiteLLM：[Model Management](https://docs.litellm.ai/docs/proxy/model_management)、[config settings](https://docs.litellm.ai/docs/proxy/config_settings)、[/v1/messages](https://docs.litellm.ai/docs/anthropic_unified/)、[supported endpoints](https://docs.litellm.ai/docs/supported_endpoints)、[Responses API](https://docs.litellm.ai/docs/response_api)
- CLIProxyAPI：[API overview](https://mintlify.com/router-for-me/CLIProxyAPI/api/overview)、[authentication](https://mintlify.com/router-for-me/CLIProxyAPI/api/authentication)、[v7 package](https://pkg.go.dev/github.com/router-for-me/CLIProxyAPI/v7)
- LM Studio：[Anthropic compat](https://lmstudio.ai/docs/developer/anthropic-compat)、[REST list models](https://lmstudio.ai/docs/developer/rest/list)、[API changelog](https://lmstudio.ai/docs/developer/api-changelog)
- Ollama：[Anthropic compatibility](https://docs.ollama.com/api/anthropic-compatibility)、[show model details](https://docs.ollama.com/api-reference/show-model-details)、[blog: Claude Code](https://ollama.com/blog/claude)

## 8. 实施记录（2026-12-04）

C1–C11 已实现，C12 只做了自动化部分。

- 后端：C9 的 `provider.probe` 在 `provider/builtin/probe.rs`，管理入口要求 settings 写权限；探测声明、`default_base_url`、`custom_provider_selectable` 都在客户端描述里。§3.3 第 5 步的“预演每个模型走哪个客户端”没有放进探测结果：用户确认列表后由 `provider.validate` 预演（Validation、Review 页）。
- 共享类型和 SDK：`buckyos-api` 的 `ProviderProbe*` 类型和 `probe_provider`；WebSDK 的 `probeProvider` 和新类型。
- Desktop：添加页按 `ui_hints.category` 分三组；“其他兼容端点”默认探测，另有高级模式（`wizard/CustomEndpointClients.tsx`）；详情页只读显示客户端列表；mock 的 `store.probe` 按地址给出确定结果（`:11434` 是 Ollama，`gateway`、`responses`、`flaky`、`down`，key `wrong`）。
- 文档：`provider_profile_schema.md`、`provider_ui_backend_mapping.md`、`protocol_clients.md`、`aicc-mgr.md`、`frozen_provider_implementation.md`、`frozen_trait_protocol.md`、`provider_architecture_durable_data_schema.md`、`maintenance/how_to_add_provider.md`、`buckyos_admin/references/providers.md`、`doc/zh_CN/aios-overview.md`（译文待按 `doc_translations.py check` 重新生成）；旧 TODO 移到 `notepads/done/`。
- 验证：`cargo test -p aicc`、`cargo test -p buckyos-api`；Desktop `pnpm check`、datamodel 测试；`ai-center.spec.ts` 恢复 4 个 skip 并新增探测、高级模式、网关 Profile 3 个用例，全部通过。该文件第一个用例在豆包一步失败：mock 的豆包已经没有 `tts.unidirectional`，与本 TODO 无关。

未做、未核对：

- C12 的真实验收全部未做，需要在本机安装各网关软件。
- 网关 Profile 的端口、路径、凭据头、`software_signature` 没有对真实实例核对。只有 LiteLLM、LM Studio、Ollama、llama.cpp 声明了特征；CLIProxyAPI、vLLM、SGLang、LocalAI、Xinference 没有，探测认不出它们，只给出客户端状态。
- 网关规则里的 `remove_features: ["web_search"]` 没有实测；LiteLLM 的 `model_driver_vendor_prefixes` 没有声明。
- 探测时几个协议族的模型列表可能是同一个地址（例如都落到 `{origin}/v1/models`），这时几族都会显示“存在”；预选只看各客户端自己的探测结果，不受影响。
- 豆包三个 ASR 模型在库存 golden 里改记为 `ambiguous_binding`（C1 的预期行为）；Ollama 匹配 ID 把 `:` 换成 `-`，调用仍发原始 ID（`upstream_model_id`）。
