# AICC 旧 PR 回收 TODO：#757 #758 #762 与 websdk #12 #13 #14

日期：2026-11-28。状态：11-28 晚至 11-29 已实施，未提交、未部署，G7 的 T1.5 实跑等部署；实施记录、取舍和待 owner 的事项见 §8。owner 已于 11-28 答复 §6 的 Q1–Q7，正文已按答复改：新增 B1-9、B1-10、§3.1，改写 B2-8，§5 增加三行。

基线：buckyos `40e63ce11`、buckyos-websdk `c23c86d`。下文行号按这两个提交，动手前先复核。

初稿按 `7f065cbfc` / `8ebd3af` 写成。同日晚上又合入了几个提交：buckyos `4a823aa86`、`277b963de`、`40e63ce11`，websdk `4426ade`、`c23c86d`。已按这些提交重新对齐，变化见 §0.1。

## 0. 背景与做法

这六个 PR 都由同一位外部贡献者提交（拆自 #751），都写在 AICC 大重构之前，现在全部和 main 冲突。这期间 main 合入了协议客户端重构（`cbd8bbc4f`）、用户策略与 Credit（`413814fe1`）、用户视角路由（`82fc3952a`）、AICC 作为 Provider（`02ebab541`）。

2026-11-28 已逐项对照 main 评估过，本文只列评估后仍有价值的部分。

- **不要 rebase，也不要 cherry-pick 旧 PR。** 在 main 上按本文重做，PR 代码只作参考。
- **不要在 GitHub 上评论或关闭这些 PR**，由 owner 处理。
- 完成后不提交、不推送，在 §8 写实施记录。owner 提交时 websdk 先于 buckyos。

取参考代码：

```bash
cd buckyos && for n in 757 758 762; do git fetch -q origin pull/$n/head:pr-$n; done
cd buckyos-websdk && for n in 12 13 14; do git fetch -q origin pull/$n/head:pr-$n; done
# 看某个文件在 PR 里的改动：
git diff $(git merge-base main pr-762) pr-762 -- <path>
```

### 0.1 11-28 晚的新提交与本文的关系

这几个提交和本文有交集的只有下面几处。其余是 AI Center 的界面、MessageHub、HomeStation、AIWS 表格，不涉及本文。

- **策略拆成“定义”和“分配”**：`policy.catalog.list`、`policy.definition.*`、`policy.assignment.*`。存储 schema 从 5 升到 6，3/4/5 在 `init_schema_on` 里升级；不再预置默认策略。node_updater 同步认 schema 6。Credit 结算路径没有变（Provider 成本来自 `policy/mod.rs` 的 `provider_cost`），B2-8 不受影响。
- **路由新增“分配给用户的策略组”层**：`routing.bindings.set {user_id, group_id}`，`routing.preview` 增加 `view`。与本文的错误码无关；不改 B1-2 里 `no_candidate_model` 的提示口径。
- **Usage 查询**：事件页多返回 `execution_states`（按 event_id 给出执行状态，见 `storage/mod.rs` 的 `query_usage`）。但总计和分组仍然每翻一页都重算，B3-1 仍然成立。
- **Usage 列表的展示**：每行用状态圆点显示成功 / 失败 / 执行中 / 已取消；金额显示为 Credit，有 USD 快照时附在括号里（`UsageDashboard.tsx` 的 `usageCharge`）；没有 Credit 时显示 `—`。#757 想在列表上做的这几件事已经由 main 用自己的方式做了，见 B3-2。
- **行号变化**：`aicc_client.rs` 的 `to_krpc_error`、`ImageToImageRequest`、`AiUsage`，websdk 的 `ImageToImageRequest`，Desktop 的 `queryUsageOverview`，下文已更新。
- **问题仍在**：B1 和 B2 列的问题在新提交里都还在，逐项复核过。`error-codes.json` 也还是旧的，仍列着 `AI_QUOTA_BUDGET_EXCEEDED`、缺 `AI_CREDIT_INSUFFICIENT`。

## 1. 必须遵守的原则

动手前读这几份：

- **不自动换模型 / Provider**（`doc/aicc/aicc_router.md` §9）。失败时返回真实错误，并引导用户修配置。
- **协议客户端模型**（`notepads/aicc-provider-protocol-client-todo.md` §7）：
  - Provider 和模型的事实写进 driver metadata，不写进 Rust；
  - 不为单独一家写方言客户端；
  - 内置 Provider 发给上游的请求，以 wire 快照为准。
- **可选调参项不支持时忽略并打 warn，不报错**：`doc/aicc/maintenance/how_to_add_provider.md:122-127`，走 `CodecContext::ignore_unsupported_options`。#762 把图片参数一律改成拒绝，这部分**不移植**。
- **价格**：静态价格整体删除，由 `notepads/aicc-config-subscription-todo.md` 负责，本文不碰价格数据。Credit 在调用完成时结算（`execution/mod.rs` 约 2584 行）。
- **默认允许 breaking change，不做旧格式兼容**（`AGENTS.md`）。机制越少越好，能用已有部件表达的就不加新机制。
- **同一变更内更新手册**：见 `AGENTS.md` 的“cmd_skills 联动维护”。

## 2. 第一批：错误码、凭证重登、图片契约与比例

这一批修的是 main 上真实存在的失败，外加 owner 定的图片尺寸写法和 AIWS 裁剪（B1-9、B1-10）。buckyos 和 websdk 同时改。

- [x] **B1-1 所有 AICC 错误都以“详细”格式发出。**
  - 现状：`AiccError::to_krpc_error`（`kernel/buckyos-api/src/aicc_client.rs:1596`）只把策略拒绝做成 `RPCErrors::Detailed`，其余都是 `ReasonError(JSON 文本)`。kRPC 只有 Detailed 会在 wire 上带 `code`（`buckyos-base/src/kRPC/src/protocol.rs` 的测试 `failed_response_carries_error_detail_beside_the_text`）。
  - 后果：TS 端拿不到 `no_candidate_model`、`unsupported_operation`、`settings_revision_conflict` 等错误码，xllm TS 只能当 unknown 处理。Desktop 有两处靠从错误文本里抠 JSON 来绕开：`frame/desktop/src/api/aicc_policy.ts:47-55`，以及 `api/aicc_mgr.ts:3061` 的 `parseSettingsConflict`。
  - 做法：`to_krpc_error` 对所有错误码都返回 `Detailed { code, message, data: AiccError }`。#758 和 #762 各自只给一个码加了 Detailed，不要照抄。
  - 要逐处核对的使用方：
    - `frame/agent_tool/src/xllm.rs` 的 `provider_error_from_rpc`（约 5676 行）：`PolicyDenied` 现在经 `NoPermission` 被归成 credentials，提示“重新登录”，本来就不对。改完后它会落到 `Detailed(_) => Unknown`。在 `aicc_refusal` 里把它归为 refused，code 写 `policy_denied`，TS 同步改。这一条是本文替 owner 定的，要在实施记录里报告。
    - `frame/aicc/src/protocol_server/mod.rs:686` 的 `rpc_error` 会先 `from_krpc_error`，不受影响，跑它的测试确认。
    - 上面 Desktop 的两处改为直接读 `code` / `data`。`app/agent-browser/` 下也有两处同样写法（`site/manage.ts:134`、`api/types.ts:148`），解析的是 Agent 浏览器服务的错误，不在本文范围，不要动。
    - `aicc_client.rs:827` 断言了 `ReasonError`，这个测试要改。
  - 行为变化：TS xllm 会开始把带 `retriable: true` 的 AICC 错误当作 transient，和 Rust 一致。用共享向量 `frame/llm_context/tests/vectors/provider_errors.json` 锁住这个行为。

- [x] **B1-2 xllm 拒绝分类。** Rust 和 TS 同步改。
  - Rust：`aicc_refusal`（`xllm.rs:5640`）增加 `NoCandidateModel`、`UnsupportedOperation`、`PolicyDenied` → `Refused`；`classify_error` 给每个码写恢复提示。参考 #758 和 #762 的 `xllm.rs`、`xllm_vectors.rs`。
  - TS：websdk `src/xllm/providers/aicc.ts:35` 的 `REFUSAL_CODES` 和 `src/xllm/core/run.ts` 的 `classifyError` 同步改；`src/aicc_client.ts:142` 的 `AiccErrorCode` 补上 Rust 已有的 `unsupported_operation`。
  - 恢复提示：
    - `no_candidate_model`：检查 Provider 模型清单和请求要求的能力；
    - `unsupported_operation`：修改参数，或者显式换一个模型；
    - 都不能写成“自动换候选”。
  - 向量：`provider_errors.json` 加对应用例，`ts: true`。

- [x] **B1-3 AIWS / CLI / Desktop 的运行错误码。**
  - 新增 `AI_NO_CANDIDATE_MODEL`、`AI_UNSUPPORTED_OPERATION`（必要时加 `AI_POLICY_DENIED`）。要改的地方：
    - `frame/aiworkspace/schemas/error-codes.json`：顺带修掉过时项，现在还列着已删除的 `AI_QUOTA_BUDGET_EXCEEDED`，缺 `AI_CREDIT_INSUFFICIENT`；
    - `aiworkspace/core/src/freshness.rs:416` 的 `CANNOT_RUN_CODES`：这几个都归 cannot_run / fix；
    - `aiworkspace/server/src/wish/stages.rs:651` 和 `ai_code`（684 行）；
    - websdk `cli/modules/aiws.ts:794-805` 的 `REFUSALS`；
    - Desktop `app/aiworkspace/executor/infer.ts:18-37`。
  - 不认识的拒绝码要默认成 `AI_UNAVAILABLE`。现在三处（cli `aiws.ts:805`、`infer.ts:37`、`stages.rs:690`）都默认 `AI_QUOTA_EXHAUSTED`，会误报额度耗尽。
  - 文案：Desktop `app/aiworkspace/api/session.ts:887` 的 `aiRefusalText` 加分支。文案写 9 种语言：`i18n/aiworkspace/wish.ts`（en、zh）以及 `i18n/aiworkspace/locales/{ar,de,es,fr,ja,ko,ru,zh-TW}.ts`。#758 和 #762 只写了中英。文案里提到 AI Center 的页面时，用现在的导航名（例如额度相关的已改叫“配额策略”，见同文件的 `quotaOwn`）。
  - `aiws/host.js:452` 靠正则匹配 `no_candidate_model` 文本，改为按 code 判断；媒体调用失败时把 code 带给调用方（约 397、406 行）。
  - 改了 aiworkspace-core 要重建 Desktop 用的 WASM：`src/frame/aiworkspace/wasm/build.sh`，需要 wasm-bindgen，版本与 Cargo.lock 一致（目前是 0.2.130）。

- [x] **B1-4 SN 动态登录凭证被拒后重登一次。**
  - 现状：`02ebab541` 已经有“认证失败 → 作废凭证 → 重新解析 → 重试一次”，但只对 `AICC_KRPC_ADAPTER_ID` 生效（`frame/aicc/src/service/provider_execution.rs:1774`）。SN 的作废逻辑已经接好（`provider/builtin/sn.rs:495`、`611`）。
  - 做法：
    - 条件放宽为“任意适配器 + 认证失败 + 错误里没有 usage”；
    - 静态 API Key 不重试，让 `CredentialResolver` 能说明“这是动态登录、已作废”，参考 #758 的 `refresh_dynamic` 返回 `Option`；
    - 只换凭证，Provider 和模型都不变；
    - 保留 zone-aicc 现有行为。
  - 测试：参考 #758 `sn.rs` 里的三个用例（重登成功、登录失败不缓存、API Key 不重登），另加一个执行层用例：带 usage 的认证失败不重试。

- [x] **B1-5 图生图请求类型补参数。**
  - 现状：`ImageToImageRequest` 只有 `images / prompt / strength / output`（`aicc_client.rs:3676`），类型拒绝未知字段。AIWS 带参考图时会把 `aspect_ratio`、`size`、`seed`、`negative_prompt`、`quality` 发给 `image.img2img`（`aiws/host.js:159-173`、`387-393`），请求直接解析失败。
  - 做法：
    - Rust 类型补 `aspect_ratio`、`negative_prompt`、`quality`、`seed`，名字和类型与 `TextToImageInvokeRequest` 一致；
    - `canonical_option_keys`（`frame/aicc/src/call/mod.rs:968`）同步；
    - websdk `aicc_client.ts:324` 的接口和 `:706` 的字段表同步；
    - Desktop playground `ai-center/datamodel/playground.ts:69` 同步；
    - AIWS host 带参考图时把 `size` 放进 `output.size`，这是 main 的约定：文生图用顶层 `size`，图生图用 `output.size`。
  - 这一步各图生图客户端遇到新字段**只需忽略并打 warn**（`ignore_unsupported_options`），不能静默丢弃。真正的映射在 B2-1 做。

- [x] **B1-6 Gemini 文生图读顶层 `size`。**
  - 现状：`protocol/gemini.rs:1085` 只把 `request.output` 传给 `image_response_format`，顶层 `size` 被丢掉。
  - 做法：改读 `request.size`。不保留读 `output.size` 的旧路径。

- [x] **B1-7 零散小修。**
  - `src/tools/buckyos-agent/commands/gen_image.ts:71-72` 去掉写死的 `ASPECT` / `QUALITY` 集合：现在会拒绝 2K、21:9、xhigh，取值由模型决定。保留对 `n`、`seed` 必须是正整数 / 整数的检查。参考 #762。
  - `aiworkspace/store/src/wish/results.rs:176` 的 `sniff_file` 支持读出 WebP 的尺寸。
  - 可选，与 AICC 无关，可单独提：Desktop 根路由的 `errorElement` 加本地化的错误页和重试入口。参考 #757 的 `App.tsx`，文案写 9 种语言。

- [x] **B1-8 文档与手册。**
  - `doc/aicc/frozen_user_api.md` 的重试规则：参考 #758 的两段，删掉“不自动换模型”以外的推测性描述。
  - 图片参数位置写进 `doc/aicc/aicc_api设计.md`。#762 的 `image_parameters.md` 按“忽略并打 warn”的口径重写，或者并进前者。
  - 手册：
    - `cmd_skills/xllm/SKILL.md` 与 `references/runs.md`；
    - `cmd_skills/buckyos_admin/SKILL.md`；
    - `cmd_skills/aiworkspace_run/SKILL.md` 与 `references/stages.md`；
    - `cmd_skills/aigc_image/SKILL.md` 与 `references/editing.md`。
  - websdk 的 `doc/` 如果已有 AICC 错误说明就改那份，不新开文件。
  - B1-9 的尺寸写法、B1-10 的裁剪规则也写进 `aicc_api设计.md` 和 `aigc_image`、`aiworkspace_run` 手册。

- [x] **B1-9 图片尺寸写法在契约入口统一规整（Q1）。**
  - 位置：buckyos-api 的图片请求类型解析。服务端收到请求都经 `AiccCall::from_method_and_params`（`aicc_client.rs:5083`）进入各类型的 `from_json`，涉及 `TextToImageInvokeRequest`（3268 行）和 `ImageToImageRequest`（3676 行）。只在这里做一次；TS SDK 不重复（见 §5），各客户端只负责把规范值转成自家的 wire 格式。
  - 规整规则：
    - `size`：接受 `WxH`、`WXH`、`W*H`（正整数），统一成小写 `WxH`；K 档位统一成大写（`2k` → `2K`）；`auto` 原样保留。
    - `aspect_ratio`：`W:H` 正整数，约分前后都接受，不改写成别的比例。
    - 同时给了 `size` 和 `aspect_ratio` 时，两者的比例相对误差超过 5% 就报 `invalid_request`，并指明字段。
    - 其它写法报 `invalid_request`。
  - 参考 #762 里的尺寸解析与 5% 判断，但不要它在各客户端里的 normalize。
  - wire 快照的样例都是规范写法，应该不变。

- [x] **B1-10 AIWS 按要求的比例机械裁剪（Q2）。**
  - owner 原则：很多 AIGC 生成不了任意比例的图片，要尽量尊重“花了 Token 得到的结果”。所以比例不符时**不重新生成，也不判失败**，在最后一步做机械裁剪。
  - 规则：
    - 宏的 `aiws.ai.image` 给了 `aspect`，或者 `size` 隐含了比例，且生成结果的实际比例与要求的相对误差超过 5%（同 B1-9），就居中裁剪到要求的比例；
    - 只裁剪，不缩放；
    - 没给比例，或误差在 5% 以内，原样使用。
  - 位置：两种执行器（浏览器 Worker、托管 CLI 的 Deno 子进程）都经 `importAsset` 调 Workspace 服务的 `asset.import_object`，入口是 `server/src/lib.rs:1061` 的 `import_asset_object`。所以裁剪放在服务端导入这一步，一处实现，两边一致：
    - `asset.import_object` 增加可选的 `aspect` 参数；
    - `aiws/host.js` 的 `media()` 把要求的比例传过去；
    - Desktop `executor/localExecutor.ts:221` 和 websdk `cli/modules/aiws.ts:883` 透传这个参数。
  - 结果：宏拿到的是裁剪后的图，`width` / `height` 是裁剪后的尺寸；结果里同时记下原图的 object id，原图不丢。缓存命中时直接用缓存的结果，不重新生成。
  - 依赖：服务端解码和编码图片用 `image` crate。owner 11-28 已同意给 aiworkspace 加这个依赖。版本和 feature 与 workspace 里已有的保持一致：`frame/control_panel`、`kernel/workflow` 用的是 0.25.5、`default-features = false`，按需开 jpeg / png / webp。
  - 这一条的落点 owner 11-28 已确认：居中裁剪、服务端导入时裁剪、结果里记原图 id。

## 3. 第二批：协议客户端的图生图映射与用量计量

与价格无关，只让 usage 记全、参数发对。改动会影响 wire / inventory 快照：先 dump 两份对比，确认差异全在预期内，再 `_UPDATE=1`，不要手写摘要。方法见 `notepads/aicc-provider-protocol-client-todo.md` §9。

- [x] **B2-1 图生图在各客户端的映射。**
  - 要改的客户端：
    - Doubao 图生图丢掉了 `output.size`（`protocol/doubao_media.rs:279` 起）；
    - OpenRouter 图生图没有 aspect / quality / seed（`protocol/openrouter_media.rs:230`）；
    - 百炼的 seed / negative_prompt 写在 `protocol/bailian_media.rs:173` 附近，`qwen_media.rs` 已删；
    - MiniMax 的 aspect；
    - OpenAI 的 images.edit 与 Responses 编辑。
  - 参考 #762 各客户端的改动，但：
    - 协议不支持的字段走忽略加 warn，不报错；
    - 不把 OpenAI 和百炼的尺寸规则写进 Rust，#762 里有 `starts_with("gpt-image-2")`、16 的倍数、3840 这类判断；需要时读 Model Driver metadata 的 `image_generation_parameters`；
    - 不加 `OperationBinding.image_parameters`。
  - 各家上游是否真的接受这些字段，先查官方文档，查不到的不发，记进实施记录。
  - wire 快照：现在的样例请求只有 prompt 或 images+prompt（`provider/builtin/wire_snapshot_tests.rs:201-204`）。补一组带参数的图生图样例，并确认原有快照不变。

- [x] **B2-2 `AiUsage` 补计量维度。**
  - 新增字段：`video_input_tokens`、`video_output_tokens`、`compute_seconds`、`megapixels`（`aicc_client.rs:2698`）。
  - 同步改的地方：`unit_count` 支持秒和百万像素；`frame/llm_context` 的 usage 合并（#757 的 `context_loop.rs`）。
  - websdk `src/aicc_client.ts:137` 的 `AiUsage` 现在只有 7 个字段，按 Rust 一次补齐，包括 Rust 已有的缓存、推理、各模态 token、`image_units`、`characters`、`cost`。

- [x] **B2-3 OpenAI 客户端。**
  - embedding 的 `output_tokens` 记 0：现在是 None（`protocol/openai_responses.rs` 约 2288 行），按 token 计价的 embedding 永远算不出费用。
  - 转写的 `duration` 记为 `audio_seconds`：约 2827 行，现在只认 `usage.type == "duration"`。
  - Responses 的图片张数：约 1398 行。

- [x] **B2-4 Gemini 客户端。** 按 owner 答复并入 §3.1，在那里一起做。

- [x] **B2-5 fal_queue。**
  - 现状：`result_usage` 为空（`protocol/fal_queue.rs:383`）；只认复数的 `images`（458 行）。
  - 补上：`inference_time` → `compute_seconds`、音视频时长、`megapixels`、单数 `image`。
  - 返回字段的真实路径要对着 fal 文档或真实响应核对，查不到的不写。

- [x] **B2-6 结果与续写合并。**
  - `merge_continuation_usage`（`service/provider_execution.rs` 约 2135 行）漏了 `reference_images`。
  - `merge_native_result_usage`（约 2113 行）只补了 3 个字段，改成按全部字段补。

- [x] **B2-7 ASR 时长。** 协议没给时长时，用 `media/mod.rs` 的 probe 从输入补上；协议给的值优先。参考 #757 的 `service/inference.rs`。

- [x] **B2-8 Provider 在返回里报的费用折算成 Credit（Q4）。**
  - owner 原则：Provider 在返回里给出的费用统计，要 Credit 化，而不是货币化；不支持的 Provider 返回 token 就好。
  - 现有机制：
    - Provider metadata 的 `reported_cost {currency, semantics}`（Provider 级声明）：openrouter 声明 USD，zone-aicc 声明 `credit:{host}`；
    - `execution/mod.rs:262` 的 `completion_cost` 只在声明了币种时才用 `usage.reported_cost`；
    - Credit 结算（`policy/pricing.rs:371` 的 `charge`）：有价目表条目就按 token 算；没有就走 Provider 成本 × `credit_rates`。
  - 缺陷：`openrouter_media.rs` 约 179 行直接写进 `usage.cost` 的值，在完成时会被覆盖，没有进入 Credit。
  - 做法：
    - 协议客户端统一把 Provider 报的费用写到 `usage.reported_cost`，走上面的 Provider 级声明，由 `charge` 按 `credit_rates` 折算成 Credit；不另起一条“直接用货币金额”的路径；
    - 管理员配了价目表条目时，条目仍然优先（现有顺序不变）；
    - 不新增按模型声明（`reported_cost.model_ids`，见 §5），也不新增货币金额的展示或存储字段；
    - 不报费用的 Provider 不用做任何事，只记 token。
  - SN：先确认 SN 在返回里是否带费用（LiteLLM 网关）。这需要一次真实 SN 调用，**先问 owner**。带的话在 `sn.provider.json` 加 Provider 级 `reported_cost`，写法同 openrouter；不带就不加。
  - 测试：openrouter 媒体接口报了费用 → Credit 等于费用 × 汇率；同一模型配了价目表条目 → 按条目；没报费用 → 按 token。

**交给配置订阅 TODO 的 A7，本文不做：**
- #757 给 `Pricing` 加 `video_input_token` / `video_output_token`，以及允许 token 计价带附加费（`catalog/schema.rs:336`、`catalog/validation.rs` 约 663 行）；
- OpenRouter 实时价里的按次费记为 Request 附加费（`provider/builtin/openrouter.rs:488-505`）。

实施 A7 的人参考 #757 的这几处。

### 3.1 Gemini 支持（Q5、Q7 答复：这个 TODO 一起把 Gemini 的支持做好）

Gemini 有两个协议客户端：`gemini-interactions`（官方独有，`protocol/gemini.rs`）和 `gemini-generate-content`（`protocol/gemini_generate_content.rs`），共 17 个绑定，清单见 `doc/aicc/provider_operation_bindings.md` 第 57–73 行。owner 之前提过 Gemini 最近发了新版本，动这两个客户端前要先对着最新文档 review。

- [x] **G1 对照官方最新文档 review 两个客户端。**
  - 范围：上面 17 个绑定的请求字段、响应解析、usage、错误形态。
  - 产出：差异清单写进实施记录，并按下面三类处理：
    - 属于协议客户端的修正，在本节做；
    - 模型事实（能力、上下文、档位等），改 metadata，见 G6；
    - 需要新 API 类型或新客户端的，只报告，不做（只有 API 类型和协议客户端升级需要发版本，不为单家新开客户端）。
  - 不改变现有 wire 快照，除非是为了修正与官方文档不符的地方，并逐条说明。
- [x] **G2 输入按 MIME 编码。** 文档块按 MIME 发成 audio、video、image 对应的类型，只有真正的文档才用 `document` 并带 `display_name`。现在 `gemini.rs:703`、`777`、`863` 一律发 `document`；NamedObject 物化后的 MIME 也要用上（约 1543 行）。这是功能缺陷。参考 #757。
- [x] **G3 计量。** embedding 的各模态 token（`decode_embedding_usage`，1798 行）、Interactions 的 video 模态（约 2454 行）、生成的图片张数。参考 #757。
- [x] **G4 图片。** 文生图读顶层 `size` 见 B1-6。图生图的 aspect / seed 等参数映射同 B2-1 的口径（不支持就忽略并打 warn），参考 #762 的 `gemini.rs`。
- [x] **G5 裸 PCM 的 `sample_rate` / `channels` 跨 NamedObject 保留（Q6）。** 产物落盘和资源桥接只保存、透传明确给出的采样率和声道，不推测、不转码。字段名对着官方文档核对。参考 #757 的 `resource/mod.rs`、`provider_execution.rs`。
- [x] **G6 Gemini 模型 metadata 更新（Q5）。**
  - 内容：新增 gemini-4-neon、gemini-omni-1.2-flash，修正 gemini-omni-1.1-flash 的能力，再加上 G1 review 出来的模型事实。
  - 每一项都要对着官方文档核对，查不到的不写。
  - 只改 `driver_metadata/models/gemini.model.json` 与对应的 Provider rules。按现有规则递增 `revision_seq`（现在是 8）；#757 用过的修订号作废，不要照抄。
  - 改完跑 inventory 快照，差异逐条解释。
  - 参考 #757 的 `gemini.model.json`、`gemini.provider.json`，其中的价格部分不要。
- [ ] **G7 acceptance 里 Gemini 的部分能跑通。**
  - 让 `test/aicc_test/acceptance` 的 Gemini 合同对当前 main 跑通（T1.5 Gemini 范围，Mock，0 次真实调用）。
  - 包括 #758 的 `thinking_level_values_by_model`：gemini-4-hydrogen 允许 low / medium / high / xhigh，不允许 minimal。
  - 包括 G1–G6 带来的合同变化。
  - 其它 Provider 的 acceptance 同步不在本文。

“只把 acceptance 里 Gemini 的部分带进本文”是我对 Q7 答复的理解，要在实施记录里请 owner 确认。

## 4. 第三批：Usage 服务端分页与首页渐进加载

- [x] **B3-1 服务端。**
  - 现状：`storage/mod.rs:1218` 的 `query_usage` 每次都重算总计和全部分组，分组没有上限。事件页已经带 `execution_states`（11-28 新增），分页时保留它。
  - 做法：
    - `QueryUsageRequest`（`kernel/buckyos-api/src/aicc_usage_log.rs`）加事件分页模式（只查当前页和匹配条数）、分组分页（`group_limit` / `group_offset`），总计单独查询；
    - 在 main 现有的 `zone_wide` 和 Credit 列上做；
    - 需要的维度直接加列，不用 `json_extract`；
    - 计量维度跟 B2-2 走。
  - 加列就要升存储 schema。现在是 6（`storage/mod.rs` 的 `STORAGE_SCHEMA_VERSION`）。照 `init_schema_on` 里 3/4/5 的写法加一步升级，并同步 node_updater：`kernel/node_updater/readers.toml` 的 AICC `schema`，`src/readers/sql.rs` 的 `verify_schema` 版本和 `AICC_SELF_UPGRADED_SCHEMAS`，以及 `src/readers/tests.rs`。新库和升级后的库布局要一致，现有测试 `schema_3_is_upgraded_once_keeping_usage_history` 会检查这一点。
  - 参考 #757 `storage/mod.rs` 的查询结构；它的核账表、租约、`BEGIN IMMEDIATE` 都不要。

- [x] **B3-2 Desktop。**
  - 现状：真实后端的 `queryUsageOverview`（`api/aicc_mgr.ts:1284`；948 行那个是 Mock）一次 `Promise.all` 发 8 个查询，首页要等全部返回才显示近期记录。
  - 做法：
    - 列表、筛选总计、各分类各自加载、各自显示、各自重试；
    - 模型 / Provider 首批 20 组，按需加载更多；
    - 迟到的响应不能覆盖新的身份范围。
  - 金额和状态的展示以 main 现在的做法为准，不按 #757 重做：
    - 金额是 Credit，有 USD 快照时附在括号里（`components/home/UsageDashboard.tsx` 的 `usageCharge`），没有 Credit 时显示 `—`；
    - 状态用 `usageStatuses` 圆点，数据来自 `execution_states`；
    - #757 的分币种卡片和币种明细都不做。如果觉得需要显示非 USD 币种，记进实施记录问 owner。
  - 界面按手机宽度评估。改完截图，界面取舍列进实施记录给 owner 看。
  - websdk 的类型同步，参考 #14。

## 5. 不做（评估结论，别再加回来）

| 内容 | 来源 | 理由 |
|---|---|---|
| SN 1128 行 OpenRouter 报价、`sn_openrouter_prices.json`、fal 与 Gemini 价格 | #757 | 静态价格整体删除（配置订阅 TODO §7.5） |
| fal Billing Events 延迟核账（核账表、租约、12 次 / 24 小时、ffprobe 下载测像素） | #757 | 只给 fal 一家用，还按 `profile_id == "fal"` 写死在 Rust 里；真实接口返回 403，从未验证；事后改费用会和完成时的 Credit 结算对不上 |
| `src/tools/repair_aicc_usage_cost.py` | #757 | 这个版本要求统一重装，不修旧数据 |
| Voxtral 按模型名硬编码音频秒附加费 | #757 | Provider 事实写进了 Rust |
| 图片调用写 `reference_images`、chat 的 `request_units` 默认 1 | #757 | SQL 聚合已把 NULL 当 1，这样做还会覆盖协议返回的值 |
| 图片参数一律报错 | #762 | 推翻“可选调参项忽略并打 warn”的规则；fal 是透传参数，会误伤支持这些参数的模型 |
| `OperationBinding.image_parameters` 写进库存能力表、再注入 code 阶段 prompt | #762 | 新机制，还改动 inventory 快照 |
| OpenAI / 百炼尺寸规则写死在 Rust | #762 | 模型事实在 Model Driver metadata |
| SDK 发送前重复校验尺寸和比例（`validateImage*`） | #13 | 和服务端重复，两种语言要同步维护；规整只在契约入口做一次（B1-9） |
| AIWS 比例不符时重新生成，或判为 `AI_INVALID_ANSWER` | #762 | owner 定：尊重花了 Token 得到的结果，改为机械裁剪（B1-10） |
| `cost_source` / `cost_unknown_reason` 诊断字段 | #757 | owner 定去掉；费用未知的原因用 Credit 已有的 `unpriced` / `unknown_usage` |
| `reported_cost.model_ids` 按模型声明 Provider 报费用 | #757 | owner 定：Provider 报的费用走 Provider 级声明并折算成 Credit，不支持的 Provider 只返回 token（B2-8） |
| 404 重排、`@reroute`、错误文案匹配 | #751 | 违反不自动换模型 |

## 6. owner 裁决（2026-11-28）

问题和 owner 的答复（引用块）原样保留，“落实”一行写正文对应的位置。

- **Q1 通用尺寸写法和 5% 比例容差**（#762）：写法包括 `x` / `X` / `*` 分隔、K 档位、`auto`。如果要做，建议在契约入口统一规整一次，不在 7 个客户端各做一遍。
> 好，按你的建议在契约入口统一规整一次

  落实：B1-9。
- **Q2 AIWS 按生成结果的实际尺寸校验比例，不符就在预算内重新生成**（#762 的 `host.js`、`results.rs`）：按“忽略不支持参数”的规则，OpenAI 本来就会忽略 aspect，这样做会把现在的成功变成失败，还多花预算。倾向不做。
> AIWS应该在最后通过机械裁剪来实现。原理上，很多AIGC是没法生成任意比例的图片的。因此应该尽量尊重“花了Token得到的结果”

  落实：B1-10。居中裁剪、放在服务端导入这一步、保留原图 id，owner 已确认；`image` 依赖也已同意加。
- **Q3 `cost_source` / `cost_unknown_reason` 诊断字段**（#757）：和 Credit 的 `unpriced` / `unknown_usage` 部分重叠。
> 去掉cost_source` / `cost_unknown_reason

  落实：§5 不做。main 上本来就没有这两个字段，无需删除代码。
- **Q4 SN 对 kimi、voxtral 声明 `reported_cost`，以及为此新增的 `reported_cost.model_ids`**（#757）：先确认 SN 是否真的返回 `usage.cost`。
> 这个是provider在返回里的统计，也要credit化而不是货币化。不支持的provider返回Token就好了

  落实：B2-8 改写为“Provider 报的费用走 Provider 级 `reported_cost` 声明，由 `charge` 按 `credit_rates` 折算成 Credit”。`model_ids` 进 §5 不做。SN 是否声明，要看真实调用的结果。
- **Q5 Gemini metadata 更新**（#757）：新增 gemini-4-neon、gemini-omni-1.2-flash，修正 omni-1.1 的能力。要对着官方文档核对；model.json 的修订号和 main 撞了，要重排。
> 好，更新

  落实：§3.1 G6。
- **Q6 裸 PCM 的 `sample_rate` / `channels` 跨 NamedObject 保留**（#757）：字段名要对着官方文档核对，工作量中等。
> 好，按你的建议做

  落实：§3.1 G5。
- **Q7 acceptance 测试**（#757、#758、#762）：Gemini Hydrogen 的 thinking 档位按模型区分（`thinking_level_values_by_model`）、judge 输出结构化、图片 T1.5 探针。`test/aicc_test/acceptance` 从协议客户端重构起一直没同步，建议随它的整体整理一起做，不在本文做。
> Q5 也涉及到对gemini的支持的更新,这个TODO一起把Gemini的支持做好。

  落实：新增 §3.1（G1–G7），原 B2-4 并入。我的理解是 acceptance 里只把 Gemini 的部分带进本文（G7）；judge 结构化输出、图片 T1.5 探针、其它 Provider 的同步，仍随 acceptance 的整体整理去做。待确认。

## 7. 验收

```bash
cd src
cargo test -p aicc --lib -- --test-threads=1
cargo test -p buckyos-api -p aiworkspace-core --lib -- --test-threads=1
PATH=<含 rg 的目录>:$PATH cargo test -p agent_tool --lib -- --test-threads=1
cargo test -p aiworkspace --test wish -- --test-threads=1
cd frame/aiworkspace/aiws && deno test --allow-read --allow-write --allow-run --allow-env aiws_test.js
# websdk
npx jest tests/aicc_client.test.ts tests/xllm && <cli 测试>   # 完整 build 见 package.json
# Desktop
pnpm check && 相关 playwright 用例（AICC 页面用 playwright.aicc.config.ts）
```

- 每个 B 项都要有覆盖它的测试。B1-1 和 B1-2 用共享向量 `provider_errors.json` 同时约束 Rust 和 TS。
- wire / inventory 快照：B1 不应改变任何快照；B2 的差异逐条解释。
- 已知基线失败，与本文无关，记录即可，不要去修：
  - agent_tool 的 `grep_tool` 3 条：PATH 里没有 `rg`；
  - aiworkspace-core 的 `apply_log` 回放哈希；
  - websdk `file_meta` 的真实 PDF 样例；
  - aiworkspace-store `session` 的 schema 0 迁移。
- B1-9：各种写法规整成什么、`size` 与 `aspect_ratio` 冲突时报哪个字段，都要有单测。B1-10：比例超差时裁剪、5% 以内不裁、没给比例不裁、缓存命中时不重新生成，在 aiws 和 server 的测试里覆盖。
- G7：acceptance 的 Gemini T1.5 范围在 Mock 下全过，真实调用 0 次。
- 在本机 Zone 上真实验证需要部署 AICC 并以 root 重启，先问 owner。例如：AIWS 带参考图并给 aspect 的许愿格，以及比例被裁剪的情况。
- 真实 Provider 调用要 owner 同意后再跑。一是 B2-8 里核实 SN 是否返回费用；二是 G1 的抽查，本机 Zone 有 `gemini-default` 实例。

## 8. 实施记录

2026-11-28 晚至 11-29 实施，基线 buckyos `40e63ce11`、websdk `c23c86d`。**未提交、未推送、未部署**，没有调用任何真实 Provider。除 G7 的 T1.5 实跑外，全部条目已实施。

### 8.1 做法

- 先由集成者做共享前置：`AiUsage` 加 `video_input_tokens`、`video_output_tokens`、`compute_seconds`、`megapixels`；`ImageToImageRequest` 加 `negative_prompt`、`aspect_ratio`、`quality`、`seed`；`canonical_option_keys` 与 `llm_context` 的 `merge_usage` 同步。这一步不改变任何快照。
- 然后六个包在同一工作树并行：ERR（B1-1、B1-2、B1-4）、AIWS（B1-3、B1-5 的 host 部分、B1-7 的 WebP、B1-10）、IMG（B1-5、B1-7 的 gen_image、B1-9、B2-1）、USAGE（B2-2、B2-3、B2-5～B2-8）、GEM（B1-6、G1～G7）、PAGE（B3-1、B3-2）。B1-8 的文档和手册由各包随条目更新。
- 最后由集成者统一完成：核对快照差异并更新 golden，重建 websdk `dist/`，跑全量验收。

### 8.2 落点

**B1-1 / B1-2 错误码**
- `aicc_client.rs` `to_krpc_error`：所有码都发 `Detailed { code, message, data: AiccError }`。`from_krpc_error` 只认 Detailed：从文本里抠 JSON 的退路经过 wire 后本来就解析不出来（文本带 `rpc call error:` 前缀），所以删掉。
- 例外：`protocol/aicc_krpc.rs`（zone-aicc 客户端）保留从文本读错误的退路，因为 0.7.0 起高低版本要互通，老的上游 AICC 仍把错误放在文本里。
- 随之改的使用方：
  - Desktop `aicc_policy.ts`、`aicc_mgr.ts` 的 `parseSettingsConflict` / `isSettingsRevisionConflict` 改读 `code` / `data`。顺带修了一个原有缺陷：真实 RPC 错误的 revision 一直读成 undefined。
  - websdk `cli/core/errors.ts`：原来靠文本 “No permission” 把 `policy_denied` 映射成权限错误（退出码 4），改为按 code。
  - `lib_opendan/runner/outcome.rs`：原来任何拒绝码都让 OpenDAN 对 owner 说“额度受限”，现在只有 4 个用户策略码这样说。
- xllm：
  - Rust：`aicc_refusal` 把 `no_candidate_model`、`unsupported_operation`、`policy_denied` 归为 refused；`classify_error` 给出恢复提示，都不写“自动换模型”。
  - TS：`REFUSAL_CODES` / `classifyError` 同步；`AiccErrorCode` 补 `unsupported_operation`；新增 `aiccErrorOf`。
  - 共享向量 `provider_errors.json` 新增 9 条，都是 `ts: true`，其中包括 retriable 的 `provider_start_failed` / `internal_error`。拒绝类用例另加 `record {kind, recoverable, condition}`，让恢复提示的文字在两种语言里也受同一份向量约束。

**B1-3 AIWS 错误码**
- `error-codes.json` 删 `AI_QUOTA_BUDGET_EXCEEDED`，加 `AI_CREDIT_INSUFFICIENT`、`AI_NO_CANDIDATE_MODEL`、`AI_UNSUPPORTED_OPERATION`、`AI_POLICY_DENIED`。
- `freshness.rs` 的 `CANNOT_RUN_CODES` 加上这几个码；`stages.rs` 改用一张 `AI_REFUSALS` 表。
- 三处不认识的拒绝码都改为默认 `AI_UNAVAILABLE`：cli `aiws.ts`、Desktop `infer.ts`、`stages.rs` 的 `ai_code`。
- `aiRefusalText` 加三条文案，9 种语言都写了。
- `host.js` 改为按 code 判断；媒体调用失败时，把 AICC 的 code 一并带出。

**B1-4 凭证重登**
- 让已有的 `CredentialResolver::invalidate` 返回 bool，没有照 #758 另加 `refresh_dynamic`。`SnCredentialBroker` 只对动态登录的实例返回 true。
- `provider_execution.rs` 的重试条件放宽为“任意适配器 + 认证失败 + 错误里没有 usage”，只换凭证。
- 测试：`sn.rs` 三条（重登成功、登录失败不缓存、API Key 不重登），执行层一条（带 usage 的认证失败不重试）。

**B1-5 / B1-9 图片契约**
- `typed_request!` 加了 `normalize` 钩子。`TextToImageInvokeRequest`、`TextToImageHelperRequest`、`ImageToImageRequest` 在 `from_json` 里规整 `size` 和 `output.size`。规则按 B1-9；K 档位允许一位小数，如 `0.5K`。
- 公开 `canonical_image_size` 和 `image_size_matches_aspect_ratio`（用整数算 5% 误差）。冲突时 `details.field` 是 `/size` 或 `/output/size`。
- 同步改：websdk 的图片接口与字段表、Desktop playground。
- AIWS `host.js` 带参考图时，`size` 进 `output.size`；去掉了本地的 `^\d+x\d+$` 检查（它会拒绝 `2K`、`auto`）。

**B1-6 / G4 Gemini 图片**
- 文生图读顶层 `size`，图生图读 `output.size`。
- 尺寸只认档位：`0.5K` 发成官方的 `512`；像素 `WxH` 忽略并打 warn（官方 `image_size` 只有 512 / 1K / 2K / 4K）。
- 比例约分后发；`seed` 进 `generation_config`；其余参数忽略并打 warn。

**B1-7**
- `gen_image.ts` 去掉 `ASPECT` / `QUALITY` 集合和 `--size` 正则，保留 `--n`、`--seed` 的整数检查。测试放在 `lib/gen_image_test.ts`：放进 `commands/` 会被 libopendan 的 `STANDARD_TOOLS` 一致性用例当成一条命令。
- `results.rs` 的 `webp_dims` 支持 VP8 / VP8L / VP8X 三种头。

**B1-10 裁剪**
- 依赖：`server/Cargo.toml` 加 `image 0.25.5`（`default-features = false`，开 jpeg / png / webp），Cargo.lock 解析到已有的 0.25.10。
- 新文件 `server/src/crop.rs`。
- 服务端 `asset.import_object` 加可选的 `aspect`：先 stage 原图；比例超差时再 stage 居中裁剪件，返回裁剪件，并附 `original {object_id, media_type, size, image}`。
- `host.js` 的 `askedAspect` 取 `aspect_ratio`，或由 `WxH` 尺寸推出比例。新生成和缓存命中都带 `aspect` 导入；结果的 `width` / `height` 是裁剪后的尺寸，并带 `original_object_id`。
- 透传 `aspect`：Desktop `localExecutor.ts`、离线副本、websdk cli `aiws.ts` 和 `aiworkspace_client.ts` 的 `assetImportObject`（后者由集成者补）。
- 顺带修了一个原有缺陷：AICC 报的原图尺寸会覆盖 Workspace 读到的尺寸。
- WASM 已重建（wasm-bindgen 0.2.130）。

**B2-1 各客户端的图生图映射**（各家官方文档链接写在 `aicc_api设计.md` §8.0）

| 客户端 | 发出 | 忽略并打 warn |
|---|---|---|
| OpenAI images.edit | `quality`、`size` | 比例、`seed`、`negative_prompt` |
| OpenAI Responses 编辑 | `quality` 放进 `image_generation` 工具（原来固定传 None） | 同上 |
| OpenRouter | `aspect_ratio`、`quality`、`seed`、`size` | — |
| 豆包 | `output.size` | 其余参数 |
| 百炼 | `seed`、`negative_prompt` 放进 `parameters` | — |
| MiniMax | `aspect_ratio`、`seed` | — |

- OpenRouter：`size` 是像素时不再发 `aspect_ratio`。官方说明两者对不上会返回 400，而入口允许 5% 误差。
- fal 是透传，不改；zone-aicc 原样转发。
- 每个改过的客户端各加 1 条测试；wire 快照加一组独立的 `request:img2img_params` case。

**B2-2 / B2-3 / B2-5 / B2-6 / B2-7 计量**
- 执行层：
  - `unit_count` 支持 `Second`（`compute_seconds`）和 `Megapixel`（`megapixels`）。
  - 空 usage 的判断改为与 `AiUsage::default()` 比较。原来只看 7 个字段，只带 `characters` / `compute_seconds` / 缓存 token 的 usage 会被当成空的丢掉。
- OpenAI：
  - embedding 的 `output_tokens` 记 0。
  - 转写：verbose 的 `duration` 记为 `audio_seconds`，usage 里报的秒数优先；另修了 `input_token_details.audio_tokens` 的字段名（官方没有 s，原代码读错了）。
  - Responses 记生成的图片张数。
- fal：`metrics.inference_time` 记为 `compute_seconds`；音视频的 `duration`；单数的 `image`。`megapixels` 查不到官方字段，没写。
- 两个 merge 函数都按全部字段处理，并对 `AiUsage` 做穷尽解构：以后新增字段会编译失败，而不是被悄悄漏掉。
- ASR 时长：放在执行层 `finish_success` 统一补，值记在 `PinnedProviderTask.input_audio_seconds`。只测本进程里已有字节的输入，作为 URL 交给 Provider 的输入不测。
- websdk `AiUsage` 补齐 Rust 的 23 个字段。

**B2-8 Provider 报的费用折算成 Credit**
- 协议客户端只写 `usage.reported_cost`，删掉了几处直接写 `usage.cost` 的地方：`openrouter_media.rs` 两处写死的 USD，`openai_chat_completions` / `openai_responses` 从响应里取币种的 `decode_reported_cost`，以及 Rust 里写死“OpenRouter = USD”的 `reported_cost_currency` 参数链。
- 币种只来自 Provider Rules 的 `reported_cost` 声明，由 `charge` 按 `credit_rates` 折算。
- 内置报费用的只有 openrouter 和 zone-aicc，两者都已经有声明，所以不需要新增。
- 测试：报了 0.04 USD、汇率 100 → 4 Credit；配了价目表条目 → 按条目；没报费用、也没有价格 → `unpriced`；没报费用、有 token 价 → 按 token 算。

**G1～G6 Gemini**
- G1 修了四处与官方不符的地方：
  1. Interactions 的 `DocumentContent` 没有 `display_name` 字段，官方会拒绝未知字段，所以不再发。
  2. 命中 reasoning 档位时，规则里的 `generation_config` 会整个覆盖请求自己的，请求里的 `max_output_tokens` / `seed` 被丢掉；改为合并，请求里的值优先。
  3. Interactions 的错误体是 `{error:{code, message}}`，原来只读 `status`，错误码丢失。
  4. `incomplete` / `requires_continuation` 状态原来报 Transport 错误，丢掉已计费的输出；现在返回已有输出。
- G2：按 MIME 发 image / audio / video / document；generateContent 上的真文档带 `displayName`。
- G3：video 模态 token、`image_units`、embedding 各模态 token。
- G5：`sample_rate` / `channels` 从产物 metadata 进 Named Object 属性，物化时取出再发给上游。因此 `protocol/adapter.rs` 的 `MaterializedResource` 加了两个字段，`service/inference.rs` 两处物化点各加一行。
- G6：
  - 新增 gemini-4-neon、gemini-omni-1.2-flash，修正 omni-1.1 的上下文、输出、时长、分辨率。
  - 两个 json 的 `revision_seq` 8 → 9，`BUILTIN_CATALOG_REVISION_SEQ` 26 → 27。
  - 每项事实的官方出处：[gemini-4-neon](https://aistudio.google.com/docs/models/gemini-4-neon)、[Neon 发布说明](https://aistudio.google.com/docs/whats-new-gemini-4-neon)、[thinking 档位表](https://aistudio.google.com/docs/thinking)、[omni-flash 1.1 / 1.2](https://aistudio.google.com/docs/models/gemini-omni-flash)、[omni 指南](https://aistudio.google.com/docs/omni)；协议依据 [create-interaction](https://aistudio.google.com/api-reference/interactions-api/create-interaction)、[api-errors](https://aistudio.google.com/docs/api-errors)、[embed-content](https://aistudio.google.com/api-reference/embeddings/embed-content)、[speech-generation](https://aistudio.google.com/docs/speech-generation)（均于 2026-11-28 查阅）。

**G7 acceptance**
- 合同：加 `thinking_level_values_by_model`（gemini-4-hydrogen 是 low / medium / high / xhigh），加 neon / omni-1.2，embed 合同改用 `gemini-generate-content`，加 Interactions 的错误 fixture 和自定义客户端。
- Mock 按 Interactions 的 `Content` 联合类型校验媒体块。
- 用例数从 1366 降到 1352：减少的 14 条是自定义 Provider 的 Interactions 用例，main 上已不对自定义 Provider 开放 Interactions。

**B3-1 Usage 服务端**
- `QueryUsageRequest`：
  - 新增 `page` 模式：只返回当前页和 `total_count`；
  - 新增 `groups` 模式，带 `group_limit` / `group_offset` / `next_group_offset`；
  - `total` 改为可选，聚合加 `dimensions`。
- 存储：
  - `aicc_usage_event` 加 17 个维度列，由 `usage_dimensions()` 对 `AiUsage` 穷尽解构得到。
  - schema 6 → 7：`upgrade()` 让版本 3～6 走同一入口，最后统一加列。
- node_updater 同步：`readers.toml` 的 schema 改为 7，自行升级的版本列表为 `[3, 4, 5, 6]`。

**B3-2 Desktop 首页**
- `queryUsageOverview` 换成 `queryUsageTotals`、`queryUsageBreakdown`、`queryUsageFilteredTotal`、`queryUsageEvents` 四个方法。
- 新文件 `usage-sections.ts`：各部分各自加载、各自重试；新请求发出后，旧请求的结果丢弃。
- 按身份范围重新挂载组件，迟到的响应不会覆盖新范围。
- 模型、Provider、App 首批 20 组，可以加载更多。
- 手机上只查当前显示的那个分类。
- `fetchSnapshot` 原来每次刷新带 6 个用量查询，精简到 1 个。

**文档与手册**
- 文档：
  - `aicc_api设计.md`：§3.4、§4 错误码；§8.0 是新增的，包括参数位置、入口规整、各渠道映射、AIWS 裁剪。#762 的 `image_parameters.md` 并进 §8.0。
  - `frozen_user_api.md` §10、`frozen_trait_protocol.md` §6、`aicc_user_policy.md`、`aicc-mgr.md`。
  - `aicc_usage_log_db_requirements.md`、`aicc_runtime_durable_data_schema.md`、`provider_pricing_sources.md`、`provider_profile_schema.md`。
  - `maintenance/how_to_add_provider.md`、`aicc_agent_cli_tools.md`、Desktop `UI_DATAMODEL.md`、acceptance `README.md`。
- 手册：`xllm`（含 `references/runs.md`）、`buckyos_admin`（含 `references/providers.md`）、`aiworkspace_run`（含 `references/stages.md`）、`aigc_image`（含 `references/editing.md`）。
- 没改的手册：`aigc_audio` / `aigc_video` 不提 usage 字段；CLI 参数和语义没变。

### 8.3 与本文不同的取舍，以及替 owner 做的决定（请过目）

1. **B1-1 `policy_denied` 改为不可恢复的拒绝**（本文替 owner 定的）。xllm 原来把它当凭证问题、暂停等待；现在直接失败，提示检查权限或 API Token。
2. **B1-4 zone-aicc 用静态 `bkai_` Token 被拒后不再重试**。原来对 `aicc-krpc` 不分动态还是静态，会用同一把 key 再试一次，必然失败。
3. **G2 Interactions 不发 `display_name`**，与本文写的“带 `display_name`”相反，理由见 §8.2 G1 第 1 条。generateContent 上照带 `displayName`。
4. **B1-9 K 档位允许一位小数**（`0.5K`），因为 Gemini 有 512 档。不带 K 的 `512` 在入口仍报 `invalid_request`。
5. **入口不约分比例**，例如 `32:18` 原样传给客户端：Gemini 和 Seedream 查表时自己约分，MiniMax 只认枚举值，会收到真实错误。
6. **Gemini 的像素尺寸直接忽略**，不按比例自动换算：Gemini 的比例是固定枚举，算出来不在枚举里会变成报错。比例不符由 AIWS 的裁剪兜底。
7. **IMG 顺手修了文生图的同类缺陷**，现有快照不受影响：
   - 豆包文生图不再发 `seed`：官方只有 3.0 文生图有 `seed`，目录里的模型都没有；
   - OpenRouter 文生图也用“像素时不发比例”；
   - 百炼 qwen-image-3 补发 `negative_prompt`；
   - MiniMax 补发 `seed`。
8. **B1-10 裁剪件的处理**：
   - 原图是普通的 staged asset，没有 Commit 引用的话 24 小时后过期；宏要保留原图，可以把 `original_object_id` 写进结果。
   - WebP 只能无损重编码，文件会变大；裁剪件超过 32 MiB 时退回原图。
   - JPEG 不保留 EXIF / ICC；动画 WebP 只留第一帧；GIF / BMP / TIFF / SVG 不裁。
9. **B2-7 ASR 时长放在执行层补**，不放 `inference.rs`：一处覆盖立即、流式和原生任务三种路径，native task 重启后值也还在。#757 里为 Voxtral 设计的“无音频的 chat 记 0 秒”没有移植（§5 不做）。
10. **B2-8 响应里自带的币种不再识别**（`cost_currency` 字段，或 `{amount, currency}` 形式的 cost）。目前没有已知 Provider 这样发；按 Q4，币种只来自 Provider 级声明。
11. **B3-1 分组排序与上限**：
    - 所有模式的分组都按用量从大到小排序，默认和上限都是 1000 组。
    - 由此 CLI `ai usage --group-by` 的输出顺序变了，超过 1000 组会截断，CLI 和手册没改。
    - `caller_app_id` 的 NULL、空串和 `system` 合成一组 `system`，以前会出现两个 `system`。
    - 升级不回填旧事件的维度列。
12. **B3-2 界面取舍**（截图在 `/tmp/claude-1000/-home-lzc-projects/693058a4-ec4b-40e9-a78d-a1eaf94dae59/scratchpad/page-shots/`，Mock 后端、375 宽，中英各一套，临时目录，可能被清理）：
    - 新增一条“筛选结果合计”（请求数 / Token / AI Credit），不需要的话可以整块删掉；
    - 用户组表改为按用量降序；
    - App 分类也做成首批 20 组加载更多；
    - “按 API 类型”只列有用量的命名空间；
    - Provider 分类的键改用 `provider_instance_name` 列；
    - 非 USD 币种维持现状，不加币种明细。
13. **G7 只做了 acceptance 里 Gemini 的部分**（按 Q7 的理解）。自定义 Gemini 只覆盖向量，generateContent 的 LLM 合同和 Mock 流式协议留给 acceptance 的整体整理。

### 8.4 测试

以下 Rust 测试都带 `--test-threads=1`。

| 命令 | 结果 |
|---|---|
| `cargo build --workspace --all-targets` | 通过 |
| `cargo test -p aicc --lib` | 941 过（基线 910） |
| `cargo test -p buckyos-api` | lib 440 过，集成测试全过 |
| `cargo test -p aiworkspace-core` | 只有已知基线的 `apply_log` 回放哈希 1 条失败，其余全过 |
| `cargo test -p aiworkspace-store --lib` | 14 过 |
| `cargo test -p aiworkspace` | 全过（含 wish 13、wish_media 2）。`activity.rs` 有 2 条在机器负载很高（load average 100+）时报“server did not start”，等待上限 5 秒；负载降下来后单独连跑 3 次都通过，`--no-fail-fast` 全量也通过 |
| `cargo test -p agent_tool --lib`（PATH 加 rg） | 374 过 |
| `cargo test -p llm_context` | 109 过 |
| `cargo test -p libopendan --lib` | 104 过 |
| `cargo test -p opendan` | 全过 |
| `cargo test -p node_updater` | 29 + 3 过 |
| websdk `npx jest tests/aicc_client.test.ts tests/xllm` | 324 过，11 跳过（`ts: false` 的向量） |
| websdk `deno test … cli/tests/` | 185 过 |
| `aiws_test.js` | 12 过 |
| buckyos-agent `deno test -A lib/` | 138 过 |
| Desktop `npx tsc -p tsconfig.app.json --noEmit` | 通过 |
| Desktop datamodel（`deno test -A --no-check --sloppy-imports`） | aicc-rpc-auth 8、aicc-usage-scope 3、aicc-policy 15、aicc-routing 3、aicc-usecases 6、aicc-finance-totals 2、aiworkspace-media 8、aiworkspace-i18n-runtime 5，全过 |
| acceptance `acceptance:preflight` | 通过 |
| acceptance `acceptance:self-test` | 170 / 170 |
| Desktop eslint（本次改动的 ts / tsx） | 通过 |
| Desktop Playwright：`playwright.aicc.config.ts` 的 6 个 spec（换了端口） | 39 过 |
| Desktop Playwright：`playwright.aiworkspace.config.ts` 的 `wish.spec.ts` + `program-sandbox.spec.ts` | 22 过 |

- 上面是集成后统一跑的结果。并行期间各包另外还跑过：PAGE 的 usage `--repeat-each=3` 30 过；IMG 的 playground canonical API coverage 1 过。
- 与本文无关的失败：
  - Desktop `custom-provider-rules.test.ts` 的 “existing builtin provider JSON files …”：`zone-aicc.provider.json` 的 `discovered_variants` 不在 Desktop 解析器的字段白名单里。这个文件本次没改，是基线就有的问题。
  - Desktop `aiworkspace-i18n.test.ts` 的 3 条（29 个未知动态键、99 个未用键、后端 34 处中文）：出现在本次没改的文件里，是基线就有的问题。

### 8.5 快照

逐条核对过，差异只来自 B2-1、G1、G2、G6，之后统一用 `_UPDATE=1` 更新。

- **wire：新增 135 条，变化 59 条，删除 0 条。**
  - 新增：
    - `image.img2img|request:img2img_params` 89 条，覆盖 openai、sn、openrouter、豆包、百炼、MiniMax、Gemini、zone-aicc；
    - Gemini 的 `request:media_documents` 19 条、`request:txt2img_options` 5 条；
    - gemini-4-neon、gemini-omni-1.2-flash 在 Gemini 上 15 条，在 OpenRouter 上 7 条。
  - 变化的 59 条全是 `gemini|*|llm|variant:reasoning-*`，只多了 `"max_output_tokens": 256`，即 G1 第 2 条的修正。
- **inventory：新增 4 条，变化 21 条。**
  - 新增：neon 和 omni-1.2，分别在 Gemini 和 OpenRouter 上。
  - 变化：
    - Gemini 各 LLM 的档位映射列表里多了 neon；
    - omni-1.1 两处的能力修正；
    - OpenRouter 的 `filtered` 多了 neon / omni-1.2 不支持的 API；
    - OpenRouter 的 `unavailable_presets` 多了 neon 四档的 `missing_channel_mapping`。
- `provider_operation_bindings.md` / `protocol_clients.md` 不需要重新生成，对应的 golden 测试通过。

### 8.6 待 owner

1. **请过目 §8.3 的取舍**，尤其是 1、3、8、11、12。
2. **真实验证**，都需要 owner 同意：
   - 部署新 AICC、以 root 重启，然后跑 T1.5 Gemini：
     ```bash
     cd test/aicc_test && pnpm install && AICC_T15_ALLOW_CONFIG_MUTATION=true pnpm run acceptance:t1.5 -- --gateway-url https://test.buckyos.io --start-local-mock --public-named-object-base-url https://test.buckyos.io/ndn --provider google-gemini --allow-config-mutation
     ```
   - AIWS 带参考图并给 aspect 的许愿格，包括比例被裁剪的情况；
   - 一次真实 SN 调用，看 LiteLLM 网关是否返回 `usage.cost`。返回的话，在 `sn.provider.json` 加 Provider 级的 `"reported_cost": {"currency": "<实测币种>", "semantics": "total_request_cost"}`，写法同 openrouter；不返回就不加；
   - 用 `gemini-default` 抽查四件事：带标题的 PDF（已不发 `display_name`）、带 `sample_rate` 的音频块、`image_size: 512`、`incomplete` 时的输出；
   - 抽查图生图的新参数：qwen-image-edit 的 `negative_prompt` / `seed`、MiniMax 的 `seed`、OpenRouter 只带像素尺寸时的效果、fal 遇到未知字段时的行为。
3. **待定的问题**：
   - 文生图的 `output.size` 入口会规整，但没有客户端读它，是否直接拒绝？
   - fal 按百万像素计价的模型（video-upscaler）一直显示“费用未知”，要不要按输出分辨率 × 帧数估算？
   - OpenRouter 规则要不要给 `google/gemini-4-neon` 加档位映射？
   - Carbon / Argon 的 `capability_limits` 写的是 65536，但非流式单次只给 32K，要不要按模式区分？
   - gemini-2.5-flash 的 `reasoning-medium` 现在映射成 `high`（`0949bc4e7` 按实测有意这样做），但官方和合同都写 medium，真跑 T1.5 时这一格会报不一致。
   - 管理接口（`service/management.rs`、`inference/usecases.rs`）还有一批直接构造 `RPCErrors::NoPermission` / `ReasonError` 的错误，不带 code。要不要改用 `aicc_rpc_error`？
4. **G1 只报告、没改的**：Live API、Genie 4、`gemini-decision-1`、Imagen、Tool retrieval、long decode 续写，都需要新 API 类型或新客户端；Interactions 不接受 `text/*` 文档。
5. **提交与发布顺序**：
   - websdk 先提交（`src`、`cli`、`tests`、`dist/` 已重建），然后才是 buckyos。
   - `rootfs/libexec/buckyos-tool` 里打包的 SDK 要随构建重新准备，否则 buckyos-agent 脚本带上新的图片字段时，会被旧的字段表拒绝。
   - Zone 上 AICC 首次打开时，存储会自动从 schema 6 升到 7。
6. **已知风险**：
   - Postgres 后端没有验证；
   - G5 只有 resource 层的往返测试，没有经过 `provider_execution` 的端到端用例；
   - B1-4 没有驱动完整 `start()` 的端到端用例。
