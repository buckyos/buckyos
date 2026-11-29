# AICC 旧 PR 回收 TODO：#757 #758 #762 与 websdk #12 #13 #14

日期：2026-11-28。状态：未实施。

基线：buckyos `7f065cbfc`、buckyos-websdk `8ebd3af`。下文行号按这两个提交，动手前先复核。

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

## 2. 第一批：错误码、凭证重登、图片契约缺陷

这一批修的都是 main 上真实存在的失败。buckyos 和 websdk 同时改。

- [ ] **B1-1 所有 AICC 错误都以“详细”格式发出。**
  - 现状：`AiccError::to_krpc_error`（`kernel/buckyos-api/src/aicc_client.rs:1589`）只把策略拒绝做成 `RPCErrors::Detailed`，其余都是 `ReasonError(JSON 文本)`。kRPC 只有 Detailed 会在 wire 上带 `code`（`buckyos-base/src/kRPC/src/protocol.rs` 的测试 `failed_response_carries_error_detail_beside_the_text`）。
  - 后果：TS 端拿不到 `no_candidate_model`、`unsupported_operation`、`settings_revision_conflict` 等错误码，xllm TS 只能当 unknown 处理。Desktop 的策略页靠从错误文本里抠 JSON 来绕开（`frame/desktop/src/api/aicc_policy.ts:46-55`）。
  - 做法：`to_krpc_error` 对所有错误码都返回 `Detailed { code, message, data: AiccError }`。#758 和 #762 各自只给一个码加了 Detailed，不要照抄。
  - 要逐处核对的使用方：
    - `frame/agent_tool/src/xllm.rs` 的 `provider_error_from_rpc`（约 5676 行）：`PolicyDenied` 现在经 `NoPermission` 被归成 credentials，提示“重新登录”，本来就不对。改完后它会落到 `Detailed(_) => Unknown`。在 `aicc_refusal` 里把它归为 refused，code 写 `policy_denied`，TS 同步改。这一条是本文替 owner 定的，要在实施记录里报告。
    - `frame/aicc/src/protocol_server/mod.rs:686` 的 `rpc_error` 会先 `from_krpc_error`，不受影响，跑它的测试确认。
    - Desktop 从错误文本里抠 JSON 的地方（`grep -rn "JSON.parse(message.slice" src/frame/desktop/src`）改为直接读 `code` / `data`。
    - `aicc_client.rs:820` 断言了 `ReasonError`，这个测试要改。
  - 行为变化：TS xllm 会开始把带 `retriable: true` 的 AICC 错误当作 transient，和 Rust 一致。用共享向量 `frame/llm_context/tests/vectors/provider_errors.json` 锁住这个行为。

- [ ] **B1-2 xllm 拒绝分类。** Rust 和 TS 同步改。
  - Rust：`aicc_refusal`（`xllm.rs:5640`）增加 `NoCandidateModel`、`UnsupportedOperation`、`PolicyDenied` → `Refused`；`classify_error` 给每个码写恢复提示。参考 #758 和 #762 的 `xllm.rs`、`xllm_vectors.rs`。
  - TS：websdk `src/xllm/providers/aicc.ts:35` 的 `REFUSAL_CODES` 和 `src/xllm/core/run.ts` 的 `classifyError` 同步改；`src/aicc_client.ts:142` 的 `AiccErrorCode` 补上 Rust 已有的 `unsupported_operation`。
  - 恢复提示：
    - `no_candidate_model`：检查 Provider 模型清单和请求要求的能力；
    - `unsupported_operation`：修改参数，或者显式换一个模型；
    - 都不能写成“自动换候选”。
  - 向量：`provider_errors.json` 加对应用例，`ts: true`。

- [ ] **B1-3 AIWS / CLI / Desktop 的运行错误码。**
  - 新增 `AI_NO_CANDIDATE_MODEL`、`AI_UNSUPPORTED_OPERATION`（必要时加 `AI_POLICY_DENIED`）。要改的地方：
    - `frame/aiworkspace/schemas/error-codes.json`：顺带修掉过时项，现在还列着已删除的 `AI_QUOTA_BUDGET_EXCEEDED`，缺 `AI_CREDIT_INSUFFICIENT`；
    - `aiworkspace/core/src/freshness.rs:416` 的 `CANNOT_RUN_CODES`：这几个都归 cannot_run / fix；
    - `aiworkspace/server/src/wish/stages.rs:651` 和 `ai_code`（684 行）；
    - websdk `cli/modules/aiws.ts:795-805` 的 `REFUSALS`；
    - Desktop `app/aiworkspace/executor/infer.ts:18-37`。
  - 不认识的拒绝码要默认成 `AI_UNAVAILABLE`。现在三处（cli `aiws.ts:805`、`infer.ts:37`、`stages.rs:690`）都默认 `AI_QUOTA_EXHAUSTED`，会误报额度耗尽。
  - 文案：Desktop `app/aiworkspace/api/session.ts:887` 的 `aiRefusalText` 加分支。文案写 9 种语言：`i18n/aiworkspace/wish.ts`（en、zh）以及 `i18n/aiworkspace/locales/{ar,de,es,fr,ja,ko,ru,zh-TW}.ts`。#758 和 #762 只写了中英。
  - `aiws/host.js:452` 靠正则匹配 `no_candidate_model` 文本，改为按 code 判断；媒体调用失败时把 code 带给调用方（约 397、406 行）。
  - 改了 aiworkspace-core 要重建 Desktop 用的 WASM：`src/frame/aiworkspace/wasm/build.sh`，需要 wasm-bindgen，版本与 Cargo.lock 一致（目前是 0.2.130）。

- [ ] **B1-4 SN 动态登录凭证被拒后重登一次。**
  - 现状：`02ebab541` 已经有“认证失败 → 作废凭证 → 重新解析 → 重试一次”，但只对 `AICC_KRPC_ADAPTER_ID` 生效（`frame/aicc/src/service/provider_execution.rs:1774`）。SN 的作废逻辑已经接好（`provider/builtin/sn.rs:495`、`611`）。
  - 做法：
    - 条件放宽为“任意适配器 + 认证失败 + 错误里没有 usage”；
    - 静态 API Key 不重试，让 `CredentialResolver` 能说明“这是动态登录、已作废”，参考 #758 的 `refresh_dynamic` 返回 `Option`；
    - 只换凭证，Provider 和模型都不变；
    - 保留 zone-aicc 现有行为。
  - 测试：参考 #758 `sn.rs` 里的三个用例（重登成功、登录失败不缓存、API Key 不重登），另加一个执行层用例：带 usage 的认证失败不重试。

- [ ] **B1-5 图生图请求类型补参数。**
  - 现状：`ImageToImageRequest` 只有 `images / prompt / strength / output`（`aicc_client.rs:3669`），类型拒绝未知字段。AIWS 带参考图时会把 `aspect_ratio`、`size`、`seed`、`negative_prompt`、`quality` 发给 `image.img2img`（`aiws/host.js:159-173`、`387-393`），请求直接解析失败。
  - 做法：
    - Rust 类型补 `aspect_ratio`、`negative_prompt`、`quality`、`seed`，名字和类型与 `TextToImageInvokeRequest` 一致；
    - `canonical_option_keys`（`frame/aicc/src/call/mod.rs:968`）同步；
    - websdk `aicc_client.ts:323` 的接口和 `:705` 的字段表同步；
    - Desktop playground `ai-center/datamodel/playground.ts:69` 同步；
    - AIWS host 带参考图时把 `size` 放进 `output.size`，这是 main 的约定：文生图用顶层 `size`，图生图用 `output.size`。
  - 这一步各图生图客户端遇到新字段**只需忽略并打 warn**（`ignore_unsupported_options`），不能静默丢弃。真正的映射在 B2-1 做。

- [ ] **B1-6 Gemini 文生图读顶层 `size`。**
  - 现状：`protocol/gemini.rs:1085` 只把 `request.output` 传给 `image_response_format`，顶层 `size` 被丢掉。
  - 做法：改读 `request.size`。不保留读 `output.size` 的旧路径。

- [ ] **B1-7 零散小修。**
  - `src/tools/buckyos-agent/commands/gen_image.ts:71-72` 去掉写死的 `ASPECT` / `QUALITY` 集合：现在会拒绝 2K、21:9、xhigh，取值由模型决定。保留对 `n`、`seed` 必须是正整数 / 整数的检查。参考 #762。
  - `aiworkspace/store/src/wish/results.rs:176` 的 `sniff_file` 支持读出 WebP 的尺寸。
  - 可选，与 AICC 无关，可单独提：Desktop 根路由的 `errorElement` 加本地化的错误页和重试入口。参考 #757 的 `App.tsx`，文案写 9 种语言。

- [ ] **B1-8 文档与手册。**
  - `doc/aicc/frozen_user_api.md` 的重试规则：参考 #758 的两段，删掉“不自动换模型”以外的推测性描述。
  - 图片参数位置写进 `doc/aicc/aicc_api设计.md`。#762 的 `image_parameters.md` 按“忽略并打 warn”的口径重写，或者并进前者。
  - 手册：
    - `cmd_skills/xllm/SKILL.md` 与 `references/runs.md`；
    - `cmd_skills/buckyos_admin/SKILL.md`；
    - `cmd_skills/aiworkspace_run/SKILL.md` 与 `references/stages.md`；
    - `cmd_skills/aigc_image/SKILL.md` 与 `references/editing.md`。
  - websdk 的 `doc/` 如果已有 AICC 错误说明就改那份，不新开文件。

## 3. 第二批：协议客户端的图生图映射与用量计量

与价格无关，只让 usage 记全、参数发对。改动会影响 wire / inventory 快照：先 dump 两份对比，确认差异全在预期内，再 `_UPDATE=1`，不要手写摘要。方法见 `notepads/aicc-provider-protocol-client-todo.md` §9。

- [ ] **B2-1 图生图在各客户端的映射。**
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

- [ ] **B2-2 `AiUsage` 补计量维度。**
  - 新增字段：`video_input_tokens`、`video_output_tokens`、`compute_seconds`、`megapixels`（`aicc_client.rs:2691`）。
  - 同步改的地方：`unit_count` 支持秒和百万像素；`frame/llm_context` 的 usage 合并（#757 的 `context_loop.rs`）。
  - websdk `src/aicc_client.ts:137` 的 `AiUsage` 现在只有 7 个字段，按 Rust 一次补齐，包括 Rust 已有的缓存、推理、各模态 token、`image_units`、`characters`、`cost`。

- [ ] **B2-3 OpenAI 客户端。**
  - embedding 的 `output_tokens` 记 0：现在是 None（`protocol/openai_responses.rs` 约 2288 行），按 token 计价的 embedding 永远算不出费用。
  - 转写的 `duration` 记为 `audio_seconds`：约 2827 行，现在只认 `usage.type == "duration"`。
  - Responses 的图片张数：约 1398 行。

- [ ] **B2-4 Gemini 客户端。**
  - 文档块按 MIME 发：audio、video、image 发成对应类型，只有真正的文档才用 `document` 并带 `display_name`。现在 `protocol/gemini.rs:702`、`777`、`863` 一律发 `document`；NamedObject 物化后的 MIME 也要用上（约 1543 行）。这是功能缺陷。
  - embedding 的各模态 token：约 1798 行。Interactions 的 video 模态：约 2454 行。生成的图片张数。
  - 同样的问题是否也出现在 `gemini_generate_content.rs`，逐项核对。

- [ ] **B2-5 fal_queue。**
  - 现状：`result_usage` 为空（`protocol/fal_queue.rs:383`）；只认复数的 `images`（458 行）。
  - 补上：`inference_time` → `compute_seconds`、音视频时长、`megapixels`、单数 `image`。
  - 返回字段的真实路径要对着 fal 文档或真实响应核对，查不到的不写。

- [ ] **B2-6 结果与续写合并。**
  - `merge_continuation_usage`（`service/provider_execution.rs` 约 2135 行）漏了 `reference_images`。
  - `merge_native_result_usage`（约 2113 行）只补了 3 个字段，改成按全部字段补。

- [ ] **B2-7 ASR 时长。** 协议没给时长时，用 `media/mod.rs` 的 probe 从输入补上；协议给的值优先。参考 #757 的 `service/inference.rs`。

- [ ] **B2-8 协议返回的带币种费用优先于本地算价。**
  - 现状：`execution/mod.rs:262` 的 `completion_cost` 只认 `reported_cost` 加规则里声明的币种；`openrouter_media.rs` 约 179 行写进 `usage.cost` 的值，在完成时被覆盖。
  - 做法：协议返回了有效币种和金额时直接用。
  - 核对 Credit 的扣费路径（`policy/` 下，用 Provider 成本 × `credit_rates`）在这种情况下仍然正确，加用例。

**交给配置订阅 TODO 的 A7，本文不做：**
- #757 给 `Pricing` 加 `video_input_token` / `video_output_token`，以及允许 token 计价带附加费（`catalog/schema.rs:336`、`catalog/validation.rs` 约 663 行）；
- OpenRouter 实时价里的按次费记为 Request 附加费（`provider/builtin/openrouter.rs:488-505`）。

实施 A7 的人参考 #757 的这几处。

## 4. 第三批：Usage 服务端分页与首页渐进加载

- [ ] **B3-1 服务端。**
  - 现状：`storage/mod.rs:1218` 的 `query_usage` 每次都重算总计和全部分组，分组没有上限。
  - 做法：
    - `QueryUsageRequest`（`kernel/buckyos-api/src/aicc_usage_log.rs`）加事件分页模式（只查当前页和匹配条数）、分组分页（`group_limit` / `group_offset`），总计单独查询；
    - 在 main 现有的 `zone_wide` 和 Credit 列上做；
    - 需要的维度直接加列，不用 `json_extract`；
    - 计量维度跟 B2-2 走。
  - 参考 #757 `storage/mod.rs` 的查询结构；它的核账表、租约、`BEGIN IMMEDIATE` 都不要。

- [ ] **B3-2 Desktop。**
  - 现状：`api/aicc_mgr.ts:1271` 的 `queryUsageOverview` 一次 `Promise.all` 发 8 个查询，首页要等全部返回才显示近期记录。
  - 做法：
    - 列表、筛选总计、各分类各自加载、各自显示、各自重试；
    - 模型 / Provider 首批 20 组，按需加载更多；
    - 迟到的响应不能覆盖新的身份范围；
    - 费用未知显示 `--`；
    - 各币种分开显示，不换汇。
  - 和 `components/home/UsageDashboard.tsx` 里已有的 Credit 展示合并，不要做两套。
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
| SDK 发送前重复校验尺寸和比例（`validateImage*`） | #13 | 和服务端重复，两种语言要同步维护 |
| 404 重排、`@reroute`、错误文案匹配 | #751 | 违反不自动换模型 |

## 6. 待 owner 定（答复前不实施）

- **Q1 通用尺寸写法和 5% 比例容差**（#762）：写法包括 `x` / `X` / `*` 分隔、K 档位、`auto`。如果要做，建议在契约入口统一规整一次，不在 7 个客户端各做一遍。
- **Q2 AIWS 按生成结果的实际尺寸校验比例，不符就在预算内重新生成**（#762 的 `host.js`、`results.rs`）：按“忽略不支持参数”的规则，OpenAI 本来就会忽略 aspect，这样做会把现在的成功变成失败，还多花预算。倾向不做。
- **Q3 `cost_source` / `cost_unknown_reason` 诊断字段**（#757）：和 Credit 的 `unpriced` / `unknown_usage` 部分重叠。
- **Q4 SN 对 kimi、voxtral 声明 `reported_cost`，以及为此新增的 `reported_cost.model_ids`**（#757）：先确认 SN 是否真的返回 `usage.cost`。
- **Q5 Gemini metadata 更新**（#757）：新增 gemini-4-neon、gemini-omni-1.2-flash，修正 omni-1.1 的能力。要对着官方文档核对；model.json 的修订号和 main 撞了，要重排。
- **Q6 裸 PCM 的 `sample_rate` / `channels` 跨 NamedObject 保留**（#757）：字段名要对着官方文档核对，工作量中等。
- **Q7 acceptance 测试**（#757、#758、#762）：Gemini Hydrogen 的 thinking 档位按模型区分（`thinking_level_values_by_model`）、judge 输出结构化、图片 T1.5 探针。`test/aicc_test/acceptance` 从协议客户端重构起一直没同步，建议随它的整体整理一起做，不在本文做。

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
- 在本机 Zone 上真实验证（例如 AIWS 带参考图加 aspect 的许愿格）需要部署 AICC 并以 root 重启，先问 owner。

## 8. 实施记录

（实施者填写：落点、与本文不同的取舍、测试结果、待 owner 的事项。）
