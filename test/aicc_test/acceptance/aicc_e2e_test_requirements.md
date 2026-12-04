# AICC E2E 测试需求

## 1. 文档目的

本文定义 AICC 端到端测试的完整需求，目标是从模型路由、Provider 官方协议实现、线上模型推理和 Jarvis 消息链路四个层面，证明 AICC 在模型服务稳定、系统配置正确的前提下能够：

1. 按请求约束选择正确的精确模型和 Provider instance。
2. 按 Provider 官方协议发送请求并解析正常响应与错误响应。
3. 通过各 Provider instance 的线上模型完成其支持的 API type 推理。
4. 通过 message-tunnel、MessageHub、msg-center 和 Jarvis 完成真实多模态、多轮消息任务。

本文是测试需求文档，不规定唯一的 runner 实现方式。当前 T1/T1.5/T2 的 case manifest、Mock Provider、fixture、报告器和执行脚本见 [验收工具](README.md)，T3 见 [Jarvis Media DV](../../jarvis_media_dv/README.md)。[maintenance/acceptance](../../../design/aicc/maintenance/acceptance/README.md) 保留旧 L1–L4 设计拆分，仅用于历史追溯，不能替代当前分层与 runner。

## 2. 适用范围

### 2.1 被测范围

本文覆盖：

- AICC route control plane、模型目录、metadata、调度和 fallback。
- AICC typed inference、Helper 调用和 Protocol Adapter。
- Provider inventory、Provider instance、模型和能力声明。
- Provider 同步、异步、streaming、资源和错误协议。
- AICC task、usage、quota、配置、安全和可观测性。
- msg-center、MessageHub、message-tunnel、Jarvis/OpenDAN、AICC 和 Provider 组成的完整链路。
- 文本、图片、视频、音频、文档、压缩包及多附件消息。

### 2.2 不属于本方案的目标

- 不以真实模型自然语言全文一致作为通过条件。
- 不对真实模型做压力测试或价格对比。
- 不要求普通 CI 默认调用真实模型。
- 不把 Jarvis 组合工具生成的能力登记成 Provider 模型原生能力。
- 不允许测试绕过 Gateway、认证和真实服务进程后仍称为 E2E/DV 通过。

编码过程中必须同步完成各模块单元测试和模块级协议测试；它们是模块编码完成条件，也可以用于缺陷定位，但不能替代本文要求的真实链路测试。全部模块编码和单元测试完成后才进入集成测试：第一阶段完成 T1/T1.5，第二阶段完成 T2/T3。

## 3. 强制原则

### 3.1 真实链路原则

正式 E2E/DV 请求必须经过真实系统入口：

```text
Test Runner
  -> Zone Gateway
  -> 认证与权限检查
  -> 真实系统服务
  -> 被测下游
  -> Gateway
  -> Test Runner
```

T1 和 T1.5 允许使用 Mock Provider，但 AICC、Gateway、认证、Provider adapter 和任务链路必须是真实实现。T1.5 使用按 Provider 官方文档独立实现的高保真 Mock Provider。T2 必须调用真实 Provider。T3 必须通过选定的真实消息入口进入系统。

### 3.2 确定性与成本原则

- 路由分支由 T1 Mock Provider 覆盖；Provider wire 协议和协议错误分支由 T1.5 高保真 Mock Provider 覆盖，均不产生真实模型费用。
- 真实模型必须显式开启，默认禁止调用。
- 真实模型运行前必须输出计划 case 数、最大调用次数和预计成本，并展示可取消的确认倒计时；用户主动确认或倒计时结束后才可继续。无人值守的自动化测试模式不展示倒计时，但必须通过显式参数或受控配置预先授权。
- 真实模型调用必须同时受最大调用次数和总预算限制。
- 每个 case 使用最小但具有明确判定特征的输入。
- 真实模型的重试次数必须受限，所有 attempt 都要写入报告。
- 测试数据必须预先生成并保存，不依赖测试人员临时输入；无法自动化的外部平台操作除外。

### 3.3 输出类型强约束

每个 case 必须声明期望出站消息种类、附件数量范围和 MIME 类型。实际输出种类不匹配时直接判定失败，不能交给 LLM Judge 放宽。

### 3.4 可重复与可追踪原则

- 每次运行使用独立 `run_id`。
- case 必须可重复执行，不能依赖上次运行残留状态。
- 每个测试产生的配置、会话、任务、对象和临时环境都必须能定位并按范围清理。
- 报告必须能把消息、Jarvis 会话、AICC 路由、任务、Provider 调用和输出对象关联起来。

## 4. 术语与能力事实源

### 4.1 精确模型

精确模型名格式为：

```text
<provider_model_id>[:variant]@<provider_instance_name>
```

同一 Provider driver 可以配置多个 Provider instance。不同 instance 可以提供相同的 `provider_model_id`，但形成不同的精确模型。

### 4.2 逻辑模型

逻辑模型是 AICC 逻辑目录中的路径。逻辑模型请求经过候选展开、硬过滤、权重和调度策略后得到精确模型。

### 4.3 API type、method 与模型能力

- AICC canonical `api_type` 定义 AICC 接受的标准 API 能力分类。
- method 定义具体请求和响应 schema。
- 模型发布方文档定义某个具体模型实际上支持哪些能力。
- Provider adapter 负责把 AICC method 转换为发布方协议。

模型级能力必须满足严格一致：

```text
官方模型能力
<=> AICC 对该模型声明的 canonical api_type
<=> 当前 Provider adapter 对该模型的实际实现
```

发布方通常不使用 AICC 的命名，因此必须维护带证据的映射：

```text
官方 capability/endpoint
  -> AICC canonical api_type
  -> AICC method
  -> Provider adapter 实现入口
```

判定规则：

| 官方声明 | AICC 声明与实现 | 判定 |
|---|---|---|
| 支持 | 声明支持且测试通过 | 通过 |
| 支持 | 未声明、未实现或调用失败 | 缺陷 |
| 不支持 | 未声明且调用被明确拒绝 | 通过 |
| 不支持 | 声明支持或调用被当作受支持能力 | 缺陷 |
| 文档不明确 | 任意 | 阻塞该能力进入发布基线，不能自行推断 |

unknown model 不得通过模型名猜测获得高风险能力。兼容接口偶然接受某参数，也不能替代官方支持声明。

首版 11 家内置 Provider 必须进入参数化能力基线和测试清单：OpenAI、Claude、Google Gemini、Fal、OpenRouter、MiniMax、Kimi、GLM、DeepSeek、豆包和 Qwen；SN AI Provider 作为扩展 Provider 单独纳入。当前基线尚未覆盖的 Provider 在编码完成后的集成测试阶段补齐：先补齐 T1/T1.5 参数化基线和协议合同，再补齐 T2 真实 Provider 矩阵，最后进入 T3。该缺口不阻塞 Gate 0，但未补齐前不得通过对应发布门禁。Provider 的模型、生命周期、能力和协议限制以模型发布方的公开官方文档为事实源；AICC inventory 是被测声明，不能反向作为官方能力依据。

当前 AICC canonical API type 必须按各层职责逐项进入 T1、T1.5 和 T2 覆盖矩阵，不得用 namespace 或“其他 API”概括：

| namespace | canonical api_type | typed method |
|---|---|---|
| LLM | `llm` | `chat.completions.create` |
| Embedding | `embedding.text`、`embedding.multimodal` | 同名 typed method |
| Decision | `decision` | `decision.evaluate` |
| Rerank | `rerank` | `rerank` |
| Image | `image.txt2img`、`image.img2img`、`image.inpaint`、`image.upscale`、`image.bg_remove` | `images.generate`、`image.img2img`、`image.inpaint`、`image.upscale`、`image.bg_remove` |
| Vision | `vision.ocr`、`vision.caption`、`vision.detect`、`vision.segment` | 同名 typed method |
| Audio | `audio.tts`、`audio.asr`、`audio.music`、`audio.enhance` | 同名 typed method |
| Video | `video.generate`、`video.edit`、`video.extend`、`video.upscale` | 同名 typed method；`video.generate` 另有 Helper `helper.video_generate` |
| Agent | `agent.computer_use` | `agent.computer_use` |

method 与 api_type 是不同值域，上表描述显式合法关联，不要求名称相同或 1:1。`route.resolve` 可以接受多个 api_type，同一个 api_type 也可以出现在 route、typed inference 和 Helper 调用形态中。Runner 必须分别从当前协议/schema 枚举 canonical method 和 api_type，并与本清单和 case manifest 校验各自值域及关联；不得检查字符串相等或双射。新增、删除、改名或关联变化如果没有同步更新需求清单、官方能力映射和测试用例，preflight 必须失败。

### 4.4 Provider 官方事实源

T1.5 的 wire 协议契约只能来自 Provider 官方 API 文档、官方 OpenAPI/JSON Schema、官方 SDK 的公开协议定义和官方错误码文档。不得以 AICC 设计文档、AICC metadata、AICC 实现代码、现有请求日志或现有 Mock 行为反向定义期望协议。每个协议 fixture 必须记录官方证据 URL、检查时间、适用 API/version 和证据摘要；官方资料不明确时，该协议点标记为阻塞，不能依据当前实现猜测。

T2 为每个获准测试的 Provider instance 枚举全部 active、已配置且官方声明支持的物理模型，并按每个模型支持的 API type 生成 `ProviderInstance × model × API-Type` 矩阵。模型事实依据来自 Provider 官方模型目录或官方模型文档；AICC `models.list` 仅作为被测声明参与双向一致性检查，不能成为官方能力事实源。报告必须记录模型、官方证据和检查时间。

官方目录可用时，Runner 必须在 preflight 中获取本轮完整官方库存，过滤已移除模型和仅指向其他物理模型的逻辑别名，并与刷新后的 AICC `models.list` 双向对比。双方一致的 active 基础物理模型全部进入 T2；metadata variant 在 T1.5 覆盖，不增加 T2 真实推理单元。任一方向的库存缺失都作为 baseline mismatch 报告，不能通过缩小矩阵隐藏。目录认证默认复用 Provider API token，也允许用独立目录凭据覆盖；凭据不得写入报告。官方目录不可用但存在明确、当前有效的冻结官方模型清单时，可以使用该证据，报告必须标明证据时间和未实时确认的风险。

Fal 这类异构端点市场必须把 endpoint 视为协议与能力边界。每个进入 T1.5/T2 的 endpoint 都必须有独立官方 Schema 或官方文档证据；不得把市场中的其他端点视为同一 adapter 的协议兼容模型。

### 4.5 路由暴露契约

能力基线中的每个可执行单元必须按以下粒度拥有独立、显式的路由暴露声明：

```text
Provider Profile × Model Rule × canonical API type × Exposure Mode
```

Exposure Mode 只能是：

- `logical_routable`：产品承诺通过一个公开 logical entrypoint 调用。契约必须声明入口；T1 必须验证入口经默认树引用、family path、model logical mount、运行时 inventory、operation 和 adapter 构成完整闭环。
- `exact_only`：产品只承诺精确模型调用。契约必须给出产品原因；该模型/API 不得挂载任何 logical path，T1 必须验证 exact 数据面调用成功且 logical candidate 集合不包含它。
- `excluded`：该规则不是可执行 inventory，必须说明排除原因和生命周期依据。
- `not_applicable`：该 Provider Profile、Model Rule 不支持该 API type，必须由能力基线或继承关系明确说明。

`exact_only` 不能由“当前 metadata 没有 logical mount”推断。路由暴露契约必须独立于 Provider metadata、Model Driver metadata、运行时 inventory 和现有日志维护；否则同一个 metadata 缺陷可能同时删除实现和期望结果，使测试错误通过。新增或修改能力规则时，必须在同一变更中更新路由暴露契约。

Preflight 必须双向验证：

1. 每个 Provider Profile 和每条 Model Rule 都被契约登记，契约中不存在能力基线之外的 profile 或规则。
2. 每个 active/preview `Model Rule × API type` 恰好得到一个 exposure 分类；未分类数量必须为零。
3. `logical_routable` 有合法且属于同一 API type 的 logical entrypoint。
4. `exact_only` 没有 logical entrypoint，并具有非空原因。
5. `excluded`、`not_applicable` 不能掩盖能力基线中 active/preview 的可执行 API。
6. 契约 revision 明确绑定能力基线 revision，并冻结完整 `Provider Profile × Model Rule × API type` cell 集合；即使只在既有规则中增加 API type，任一侧单独变化也必须失败。

Preflight 报告必须按 Provider Profile 和 API type 汇总 `logical_routable`、`exact_only`、`excluded`、`not_applicable` 与 `unclassified` 数量，其中 `unclassified` 必须为零。集合级“每个 canonical API 至少出现一次”只能作为值域检查，不能代替上述矩阵完整性检查。

## 5. 总体分层

| 层级 | 被测主链路 | 模型 | 核心目标 |
|---|---|---|---|
| T1 路由正确性 | Gateway -> AICC -> 多个 Mock Provider | 全部 Mock | 请求选择正确模型，或返回正确错误 |
| T1.5 Provider 协议契约 | Gateway -> AICC -> Provider 专用高保真 Mock | 全部 Mock | AICC 发出的 wire 请求及响应/错误解析符合 Provider 官方协议 |
| T2 线上推理正确性 | Gateway -> AICC -> 真实 Provider | 全部 active 物理模型 | 覆盖 `ProviderInstance × model × API-Type` 并验证真实推理结果 |
| T3 Jarvis 消息链路 | 消息入口 -> msg-center -> Jarvis -> AICC -> Provider -> 出站 | 少量代表模型 | 多模态、多附件、多轮任务完整进出系统 |

四层分别建立覆盖矩阵和通过率。T1 不替代 T1.5 的协议断言，T1.5 不验证真实推理，T2 不重复 T1 的路由排列组合或 T1.5 的 wire 协议与错误注入，T3 的少量消息场景也不能替代 T2 的线上矩阵。

分层边界固定如下：

- 同一 Provider driver 的多 instance 选择、不同模型集合及隔离行为只在 T1 覆盖。T1.5 按 Provider driver、adapter/API version 和 API type 覆盖协议差异。T2 对配置中启用且获准真实调用的每个 Provider instance，覆盖其全部 active 模型支持的每个 API type。T3 可参数化凭据和 instance 标识用于配置与审计，但不要求强制 Jarvis 最终路由到该 instance。
- metadata `variants` 的展开和路由在 T1 覆盖。每个可独立调用的 variant 都在 T1.5 作为独立协议单元验证其 Provider model/options lowering 和响应解析；variant 不作为独立 model 进入 T2。
- `version_rules` 产生的逻辑目录只在 T1 覆盖；除非它改变 wire 协议，否则不进入 T1.5，也不成为 T2/T3 的覆盖维度。
- 跨租户、RBAC 和授权隔离等 BuckyOS 机制只在 T1 覆盖；T1.5/T2/T3 不重复验证。

## 6. 公共测试基础

### 6.1 Case manifest

每个 case 至少声明公共字段，并按所在层级声明适用的路由、协议或内容断言：

- `case_id`、层级、优先级和标签。
- 输入入口、用户、session 和前置状态。
- provider driver、provider instance、模型选择方式。
- api_type、method、required/disabled capabilities。
- 输入消息、附件和 fixture。
- Mock scenario 或真实模型前置条件。
- 期望精确模型、Provider instance、task 状态和错误分类。
- 期望出站消息种类、附件数量、MIME 和语义 rubric。
- timeout、最大 attempt、预计成本和清理要求。

T1.5 case 还必须声明官方协议证据 revision、adapter/API version、预期 wire fixture 和正常/错误响应 fixture；无需声明内容语义 rubric。T2 case 必须声明 `ProviderInstance × model × API-Type` 单元和最小正确性 rubric；无需声明路由组合或 wire fixture。

Manifest 解析失败、case id 重复或必要字段缺失时，runner 必须在执行前失败，不能静默跳过。

### 6.2 Fixture

仓库应维护预生成 fixture，至少包括：

- 具有唯一事实标识的文本。
- PNG、JPEG、透明图、mask、OCR 图片和多图组合。
- 语音、非语音音效、不同编码和采样率音频。
- 短视频、带音轨视频、无音轨视频和字幕文件。
- TXT、Markdown、PDF、DOCX、XLSX、PPTX、HTML、CSV。
- 单文档、多文档、文档与媒体混合的 ZIP。
- 损坏、空、超限和安全边界 fixture。

每个 fixture 必须有固定 ID、路径、MIME、大小、SHA-256、关键事实、适用 case 和生成来源。大文件应优先由确定性脚本生成。

### 6.3 统一结果状态

统一使用：

- `passed`：全部强制断言通过。
- `failed`：协议、路由、结构、语义或清理要求失败。
- `provider_restricted`：请求已到达 Provider，但因账号等级、区域、模型白名单、preview allowlist 或 Provider 服务策略而被拒绝；必须保留脱敏证据，且不能计为通过。
- `skipped`：环境或凭据缺失；发布强覆盖模式下是否允许由门禁决定。
- `not_applicable`：官方明确不支持该组合。
- `review`：结构通过，但仍需人工确认非确定性内容。

`review` 不能在发布强覆盖中自动等价于 `passed`。

## 7. T1：路由正确性测试

### 7.1 目标

在不调用真实模型的情况下，覆盖真实 AICC 路由、metadata、调度、fallback 和路由相关错误处理。通过后，在模型服务稳定且配置正确的前提下，AICC 应按请求需要找到正确的精确模型和 Provider instance。Provider wire 协议的逐字段正确性由 T1.5 负责。

### 7.2 测试架构

```text
T1 Runner
  -> Zone Gateway
  -> 真实 AICC
  -> 真实 route/metadata/scheduler/task/adapter
  -> 多个协议级 Mock Provider
```

Mock Provider 必须位于 Provider HTTP/远端协议边界，不能只替换 AICC 内部 trait。T1 Mock 只需稳定支持路由断言、调用记录和错误触发，不要求完整复刻各 Provider 官方协议；高保真协议模拟属于 T1.5。

### 7.3 模型选择维度

必须覆盖：

- 精确模型。
- 逻辑目录路径。
- metadata `variants` 展开的模型。
- `version_rules`、exact rule、pattern rule、default rule 派生模型。
- 合法但不存在的模型。
- 非法精确模型名、非法逻辑路径和不存在的 Provider instance。
- 已禁用、已下线、未挂载和 metadata 损坏的模型。

T1 Runner 必须加载 4.5 节的独立路由暴露契约，并基于 `models.list` 为本轮实际 inventory 生成 `Provider Profile × Model Rule × API type × Exposure Mode` cell。生成过程不得只为每个 API type 挑选一个全局首选模型，也不得以图片、视频、音频或任何单一模态写特化白名单。文生图、文生视频、文生音频、embedding、vision、decision、rerank、LLM 等均由同一参数化规则产生。

对于 `logical_routable` cell，至少验证：

- logical entrypoint 可解析，且 route trace 展示完整引用链；
- 候选属于目标 Provider Profile、匹配目标 Model Rule 并支持目标 API type；
- inventory、operation 与 adapter 均存在；
- 期望路径缺 mount、悬空引用、错误 API operation 或无 adapter 时失败。

对于 `exact_only` cell，至少验证：

- 运行时 inventory 中该 API 没有 logical mount；
- exact typed method 可到达目标 Provider instance、operation 和 adapter；
- 使用对应 logical entrypoint 时，该 exact model 不进入候选集合。

运行时出现契约未分类的 model/API、声明之外的 logical mount，或契约期待 logical route 但 inventory 缺少闭环，均按 `baseline_mismatch` 阻断，不得自动降级为 skipped 或 exact-only。

`route.resolve` 只用于逻辑模型解析。精确模型应通过要求 exact model 的数据面接口或现有 exact 调用路径测试，主要验证解析、api_type、capability、instance、adapter 和默认不 fallback。不得把 `route.resolve(exact_model)` 当作正式需求。

### 7.4 路由约束维度

核心排列组合至少包含：

1. api_type 和 method。
2. required capabilities 和 disabled capabilities。
3. 任务特征：纯文本、代码、文档 chunk、图片、音频、视频、文本 embedding、多模态 embedding、rerank、JSON schema、tool call、web search、streaming、最小上下文长度和最大输出长度。
4. Provider driver/instance allow 和 deny。
5. `local_only`、隐私和数据边界要求。
6. health、quota、budget 和余额状态。
7. context/output token 上限。
8. 模型和逻辑目录权重。
9. 当前调度 profile：`balanced`（默认）、`latency_first`、`quality_first`、`local_first`、`strict_local`（`cost_first` 已删除）；新增 profile 必须自动进入枚举完整性检查和路由用例。
10. `min_line`、`disable_line`、auto/manual mount。
11. 用途表各层（默认、管理员层、用户层、App 绑定的策略组、请求 `route_group` 指定的会话策略组）与只能收紧的请求 `policy`。
12. locked policy 及调用方不可覆盖项。
13. metadata、pricing、latency 或 quality 数据缺失时的保守行为。

任务内容既要覆盖调用方显式传入 capability 的路径，也要覆盖 helper/Jarvis 根据任务内容构造路由要求的路径。

### 7.5 多 Provider instance

多 Provider instance 只在 T1 的 Mock Provider 场景验证。同一 Provider driver 至少构造：

- 不同凭据的两个 instance。
- 不同 region 或 base URL 的两个 instance。
- 提供相同模型的两个 instance。
- 提供不同模型集合的两个 instance。
- 不同权重、价格、延迟、quota 和 health 的 instance。

必须验证：

- exact model 准确命中指定 instance。
- 逻辑模型在多个同名模型 instance 中按规则选择。
- instance 配置、凭据、inventory、health 和 quota 相互隔离。
- 一个 instance reload、delete 或失败不影响其他 instance。
- usage、cost、trace 和错误归因到实际 instance。

### 7.6 不按会话历史选择

会话历史软优先已删除（2026-11-28，router §10.4）：请求没有 `session_id`，AICC 不记上一次选中的模型。

至少覆盖：

- 带 `session_id` 的请求按未知字段拒绝。
- 同一用途在同一会话里连续请求，只要配置、库存和请求硬约束不变就选同一个模型；池内有多个同分候选时按默认顺序，不因上一次的选择改变。
- 会话绑定的策略组（`route_group`）是唯一按会话改变路由的输入（§7.7 之后的策略组用例）。

### 7.7 Fallback 与运行时错误

原则见 [aicc_router.md §9](../../../design/aicc/aicc_router.md#9-fallback-与失败处理)。T1 用例（`test/aicc_test/acceptance/run_t1_gateway.ts`）中断言自动切换、`runtime_failover`、父目录回退的部分已于 2026-11-27 改为下列行为。

必须覆盖：

- 默认 `none`：无静态候选、Provider 故障、配额耗尽、模型不存在时都不换模型，其它 Provider 收到 0 次请求；两个 Provider 同池时第一个连续失败 10 次，第二个收到 0 次请求。
- 连续失败后再次请求仍选中同一模型，错误是上游的真实错误（Provider 实例名、精确模型、上游原因）而不是“没有候选”。
- 三种“不可用时”策略各自的备选：`same_model`（同模型另一 Provider，按 Provider 权重再按配置顺序）、`not_pricier`（价格未知、币种无法折算、备选更贵时不切换）、`next_model`；单 Provider 时都没有备选。
- 每次请求最多切换一次；备选也失败时错误同时给出两边原因；trace（`route_trace.fallback.kind = unavailable`）、usage（`fallback_from`）、`unavailable_fallback` 事件都标出原模型、实际模型和原因。
- 请求 `policy.no_fallback` 关闭策略；请求不能打开策略、不能选用途的模型。
- 手工标记故障：有策略的用途直接用备选（原 Provider 收到 0 次请求），没有策略的立即返回 `no_provider_available`（`details.reason = marked_faulty`），用途表不变；清除标记后恢复。
- 兜底 LLM：未打开时 LLM 用途无静态候选即报 `no_candidate_model`；打开后只为静态无候选的 LLM 用途提供（`route_trace.fallback.kind = coverage`），已覆盖用途不受影响，Provider 故障不会转到它。
- 精确模型（包括 `route.resolve` 得到后再用 typed inference 调用）从不切换。
- 备选不跨 api_type，仍满足原请求与原用途的能力、隐私、`local_only`、可见性和额度约束。
- `embedding.text` 和 `embedding.multimodal` 默认 `none`；指定 `embedding_space_id` 或已有向量索引时，备选不得是不同 embedding space、维度、距离度量或归一化约定的模型。
- `rerank` 默认 `none`；切换后的重跑不能把不同 reranker 的分数混排。
- Provider 429、5xx、连接失败、timeout：只重试同一 exact model 1 次；用途配置了策略时切换一次，否则返回真实错误。
- 400 参数/schema 错误、401 认证错误、403 权限或内容策略拒绝、409 幂等冲突、取消、已产生用量的失败、异步任务拿到 remote task ID 之后的失败及明确标记为不可重试的 Provider 错误必须停止，不切换。404 模型不存在不得重试同一 exact model；只在用途配置了策略时切换。
- 切换后 task、usage、trace 和 Provider 归因。
- 多 instance 间不自动切换；只有用途打开了策略才切换。

### 7.8 Mock 行为

Mock Provider 至少支持：

- 同步成功。
- streaming 成功及 chunk 聚合。
- 异步 submit/poll 成功。
- 400、401、403、404、409、429 和 5xx。
- 连接失败、短超时、长超时。
- 可供路由和 task 断言使用的确定性文本、embedding、rerank 和 artifact 结果。
- malformed response、错误 MIME 和缺 usage 等标准化故障触发器；Provider 专属 wire 结构由 T1.5 覆盖。
- Provider task failed/cancelled。
- 同一 scenario 固定 usage、cost、latency 和输出对象。

### 7.9 组合覆盖

- 所有路由硬过滤、fallback 和错误处理分支必须穷举。
- `model selector × api_type × capabilities × task feature × session preference` 使用 covering array 或 pairwise 生成组合。
- 冲突组合、边界值、用途表层次与锁、“不可用时”策略和多 instance 选择单独穷举。
- 报告必须给出需求分支覆盖率和组合覆盖率，不能只统计 case 数量。

### 7.10 T1 断言与通过标准

每个 case 至少断言：

- 选中的 exact model 和 Provider instance。
- provider model ID 和 variant 展开结果；具体 Provider options 的 wire lowering 由 T1.5 断言。
- 候选集合及每个候选保留/过滤原因。
- route trace（含 `usecase` 来源与 `fallback`）和最终错误分类。
- 只有预期 Mock Provider 收到预期次数的请求。
- task、usage 和错误归因正确。

T1 P0 必须零真实调用、零随机重试、100% 通过，并作为普通 CI 阻断项。

## 8. T1.5：Provider 官方协议契约测试

### 8.1 目标

使用 Provider 专用高保真 Mock Provider，验证 AICC Protocol Adapter 发出的 wire 请求与 Provider 官方要求相同，并验证 AICC 对官方正常响应和各种错误响应的解析与映射。T1.5 不覆盖 T1 的路由排列组合，不调用真实模型，也不判断推理内容是否正确。

### 8.2 独立协议事实源

每个 Provider 的 T1.5 Mock 和断言必须直接依据 4.4 节规定的 Provider 官方资料实现。协议期望数据应作为独立、可审查的 fixture/schema 保存，且必须满足：

- 不导入 AICC Provider adapter 的请求/响应类型来生成期望值。
- 不复制 AICC metadata、设计文档或实现中的 endpoint、字段默认值和错误映射作为期望值。
- 不用 AICC 当前发出的请求录制结果作为 golden fixture。
- 官方协议版本变化时，先更新官方证据和独立 fixture，再用测试发现 AICC 实现差异。
- Mock 未实现官方协议中的相关字段或错误形态时，该矩阵单元不得记为通过。

### 8.3 测试架构

```text
T1.5 Runner
  -> Zone Gateway
  -> 真实 AICC typed/helper method
  -> 真实 Protocol Adapter
  -> Provider 专用高保真 Mock Provider
  -> 独立 wire capture 与官方协议断言
```

测试必须用精确模型或其他确定性方式固定 Provider instance，不经过逻辑路由选择。仅为使请求到达目标 adapter 所需的最小配置不算 T1 路由覆盖。

### 8.4 覆盖矩阵

T1.5 的基本覆盖单元为：

```text
Provider driver
  x Adapter / 官方 API version
  x canonical API-Type
  x 对应 Provider operation/endpoint
```

每个可独立调用的 variant 都增加 T1.5 矩阵单元。除此之外，只有会改变 wire 协议的模型族、区域 endpoint、同步/异步模式或内容传输方式才增加矩阵维度。相同协议的不同 Provider instance、逻辑模型、路由策略和调度组合不重复测试。

T1.5 必须增加同一对话连续调用中的跨模型切换矩阵，覆盖：

```text
<source provider, source model>
  x <target provider, target model>
```

矩阵按 ProviderState 四元组 `<provider_profile_id, adapter_type, origin_provider, origin_model>` 归类；同协议且状态结构无差异的物理模型可合并为代表模型，但合并依据必须写入 manifest。每个矩阵 cell 至少构造两轮同一 session 的调用：第一轮产生可回放历史，第二轮强制切换到 target 单元并验证请求可被 target Mock 接受。只有四元组完全一致的状态可原样回放，其余状态必须按目标结构转换或安全跳过；同一四元组的 cell 也必须保留。

T1.5 runner 必须对 OpenAI、OpenRouter、Claude 和 Gemini 的 LLM 历史回放单元派生 source/target 四元组 switch 矩阵，并记录转换前后的完整坐标；不能只记录 Provider namespace。

T1.5 必须把近期线上失败沉淀为跨 Provider 回归用例，而不能只补单个 Provider 的 happy path。至少包括：

- 同一 session 历史中包含非 ASCII tag、中文 topic 或工具调用备注时，Jarvis/AICC 链路不得在 recall、history replay 或 Provider request 构造阶段产生 `invalid_tag`。
- Gemini 3 等模型族废弃旧参数名时，metadata variant 或旧缓存中的 `thinking_budget` 必须在协议出站前按官方新参数降级/拒绝，Mock 要严格拒绝目标模型不支持的旧字段。
- Gemini Interactions 工具回合必须校验顶层 `function_call` / `function_result` 顺序，`call_id` 与函数 `name` 均须匹配；同 Provider 下一轮必须原样回放 response step，不能把 tool step 塞入 `model_output.content` 或丢失签名和状态字段。
- OpenAI Responses 同 Provider 历史必须以 Mock 返回的完整 output item 驱动下一轮请求，逐项比较 item 的顺序、ID、status、annotations、reasoning opaque 字段和 tool call；canonical block 只能用于跨 Provider 降级，不能与对应原生 item 重复发送。
- OpenRouter Responses 的 completed output item 必须逐字段、逐数组顺序原样回传；仅验证提取出的 reasoning 文本不算通过。
- Claude canonical JSON Schema 必须 lowering 到 `output_config.format`；Claude 5 Mock 必须拒绝 `thinking.type=enabled` 和 `budget_tokens`，并验证旧配置已转换为 adaptive thinking 且不覆盖显式 effort。
- 每个 Provider success cell 都必须检查 TaskMgr 最终 result 的任意层级不存在 `ResourceRef::Base64`。Provider 返回图片、音频、视频、OCR/segment 等媒体 artifact 时，不论 Provider driver 是 Gemini、OpenAI、Fal、MiniMax 还是其他实现，最终 result 必须使用 `NamedObject` 或已登记 URL 等稳定资源引用；对官方响应中存在已知内联媒体字段的协议，还必须记录 fixture payload 路径并断言同一 payload 没有以裸字符串或 data URL 残留在 `provider_state` / `provider_states`。

对会生成图片、视频、音频等可二次创作内容的 Provider，T1.5 协议契约还必须显式声明内容标识能力。声明必须来自具体 adapter 对应的 Provider 官方协议，而不是从 AICC 实现、metadata 或历史日志推断；官方资料未明确返回可复用标识或未声明可用标识作为输入时，该协议点必须标记为不支持，不得猜测。契约至少包含：

- 哪些 API type 的响应会返回 Provider 原生内容标识，例如 `id`、`file_id`、`fileId`、`name`、operation ID 或官方明确说明可作为后续输入的 opaque handle。
- 哪些 API type 可在二次创作输入中携带该标识。
- 标识有效期、所属 Provider/original_provider、adapter/API version、origin model 或 operation 约束。
- 同 Provider instance 且 original_provider 坐标一致时，是否必须优先复用前次生成内容标识。
- Provider instance 或 original_provider 任一不同、adapter/API version 不匹配、标识过期或官方未声明可复用时，必须禁止携带该标识，并回退到物化后的 `NamedObject`/URL/文件内容输入或明确失败。

凡契约声明支持内容标识的生成型 success cell，T1.5 必须派生二次创作回归用例：先通过 source API 生成 artifact 并登记内容标识，再以 target API 进行二次创作。`same_provider_artifact_id` 用例必须断言 target wire request 使用官方声明的原生标识；`cross_provider_artifact_id` 用例必须断言 target wire request 不泄漏也不复用 source Provider 的原生标识。Mock Provider 必须 fail-closed 地拒绝未声明的内容标识字段、错误 id 字段名和跨协议 id 形态。

### 8.5 正常请求与响应

每个适用矩阵单元至少逐字段验证：

- HTTP method、URL path、query、API version 和 content type。
- 认证 header/query、必需 header、幂等键和签名输入；报告必须脱敏。
- model/endpoint ID、请求 body、默认参数、可选参数、省略规则和枚举序列化。
- 文本、结构化内容、tool/schema、URL、base64、multipart、文件上传及官方支持的资源引用。
- streaming event、异步 submit/poll/cancel、operation ID 和终态协议。
- 官方正常响应到 AICC typed response、task、usage、finish reason、tool call 和 artifact 的映射。
- Provider 返回内容标识时，必须验证该标识按 artifact name 或官方结果结构绑定到 AICC artifact，并在提交 TaskMgr result 前去除仅供内部复用的敏感原生标识；报告只记录标识存在性和脱敏摘要。
- 对所有携带 provider-native history 的协议，至少一个 cell 必须使用 Mock 第一轮官方响应的 typed message 构造第二轮请求，执行真实 `decode -> canonical history -> encode`，并比较完整原生单元；只手工拼 canonical 历史不能作为 round-trip 通过证据。
- TaskMgr 终态 result 的 artifact/resource 表示必须可追踪、可下载或可授权读取；T1.5 中所有 Provider success cell 都检查无 inline `ResourceRef::Base64`，所有产生 artifact 的成功用例还要断言 result 已提交成功、具有稳定引用，并且官方 fixture 的已知二进制 payload 未在 ProviderState 中留下字符串副本。

Mock Provider 必须先按官方 schema 校验请求，再返回官方格式响应。宽松接受未知字段、错误字段名、错误路径或错误 content type 的 Mock 不能作为通过证据。

各 T1.5 Mock Provider 必须采用 fail-closed 的严格协议检查：未在官方契约中声明的 endpoint、method、header、query、body 字段、字段类型、枚举值、内容块顺序、tool call/result 关系、provider_state 归属或 streaming/async 事件顺序都必须失败，并在报告中记录精确违规路径。Mock 不得为了通过现有 AICC 实现而容忍额外字段、错误字段名、错误 namespace、错误 role/order 或缺失的官方必需字段；需要兼容 Provider 官方协议中的多个合法形态时，必须在独立契约中显式列出每种形态及官方证据。

### 8.6 错误覆盖

每个 Provider adapter 必须覆盖官方定义且适用的错误形态，包括：

- 缺失、无效和权限不足的认证。
- 请求 schema/参数错误、模型或 endpoint 不存在、输入超限和不支持的媒体类型。
- rate limit、quota/balance、并发限制、服务不可用和内部错误。
- safety/content policy、region、账号等级和 allowlist 限制。
- streaming 中断、异步 operation failed/cancelled/expired、poll timeout。
- malformed/缺字段响应、错误 content type、不可下载 artifact 和无效 usage。

必须断言 AICC 的 retryability、HTTP/kRPC 错误、稳定错误分类、Provider 原始错误摘要和 task 终态。错误覆盖按 Provider 协议分支完成，不按模型重复。

### 8.7 T1.5 通过标准

- 每个启用 Provider driver 的全部已实现 adapter/API version 和 API type 都有明确结果。
- 每个可独立调用的 metadata variant 都有独立协议结果。
- 同一 session 的 `<source provider, source model> x <target provider, target model>` 切换矩阵有明确结果，并覆盖同 Provider/model、同 Provider 不同 model、不同 Provider 同能力、不同 Provider 不同协议四类代表路径。
- 对官方协议声明支持内容标识的生成/二次创作组合，same-provider 和 cross-provider/original-provider 的内容标识复用矩阵有明确结果。
- 所有请求在独立高保真 Mock 中通过官方 schema 和逐字段断言。
- 正常响应、streaming、异步任务及官方错误分支均正确映射。
- 测试证据能追溯到 Provider 官方资料，且未以 AICC 文档或实现生成期望值。
- 零真实 Provider 调用、零真实推理费用；无需验证生成内容语义。

## 9. T2：线上 Provider 推理正确性测试

### 9.1 目标

通过最少的单元内真实调用，证明每个获准测试的 Provider instance 中，每个 active 模型都能对其声明支持的每个 canonical API type 产生正确推理结果。T2 依赖 T1 保证路由、依赖 T1.5 保证 Provider wire 协议，不重复这些层的组合、错误注入和逐字段协议检查。

### 9.2 线上能力基线

T2 baseline 的一条记录对应一个 `ProviderInstance × model × API-Type` 矩阵单元，至少包含：

- release、baseline revision、provider driver 和 provider instance。
- provider model ID、exact model、canonical API type 和 method。
- 模型 active 状态、官方能力证据 URL、检查时间和证据摘要。
- 最小输入 fixture、确定性断言或版本化语义 rubric。
- 对二次创作 API，如官方协议和 AICC 能力声明表明同一物理模型或同一 Provider instance 可由生成型 API 产生输入 artifact，baseline 必须记录 `generated_artifact_source_api_type` 或等价前置来源；未声明可复用内容标识时只记录普通资源前置，不得要求原生 id 复用。
- 最大调用次数、最大重试次数、timeout 和预计成本。
- 对应 case id 和覆盖状态。

每个 active 基础物理模型支持的每个 API type 都必须形成矩阵单元。每个单元默认只执行一个最小正常请求；只有单次调用无法验证该 API type 的核心推理结果时，才能增加最少的补充 case，并必须在 baseline 中说明原因。指向同一物理模型的逻辑别名不重复调用；官方列为独立物理模型的快照作为不同 model 执行；metadata variant 只在 T1.5 执行。输入格式排列、协议参数和错误场景不构成 T2 的独立覆盖维度。

### 9.3 覆盖矩阵

基本覆盖单元为：

```text
Provider instance
  x active physical model
  x 该模型官方支持且 AICC 声明支持的 canonical API-Type
```

Provider driver 是 instance 的归属与报告分组字段，不增加覆盖维度。每个单元使用 baseline 指定的 exact model 发起调用，确保命中目标 instance 和 model。同一个 workflow 可以覆盖多个 API type，但报告必须能反向证明每个矩阵单元都发生了真实调用并完成结果断言。

配置中启用且获得本轮授权的 Provider instance 及其全部 active 物理模型都必须进入矩阵。因 region、账号等级、余额或临时服务状态无法执行时，保留矩阵记录和脱敏证据，不得用同 driver 的其他 instance 或同 instance 的其他模型代替。

### 9.4 最小推理用例

每个 API type 使用能低成本、明确判断推理正确性的最小输入：

- 文本。
- 图片。
- 视频。
- 音频。
- 文档或结构化输入仅在对应 API type 的核心正确性无法由更小输入验证时使用。
- embedding 使用最小 item 数验证维度、有限数值、顺序和 embedding space。
- rerank 使用最小可区分候选集验证排序、document ID、index 和 score。

T2 不覆盖同一 API type 的格式全集、多输入规模边界、参数排列、streaming/非 streaming 双路径、错误响应或资源传输形态；这些属于 T1.5。压缩包和多轮组合任务属于 T3。

对于图片、视频、音频等生成内容的二次创作 API，如果同一 Provider instance 的同一 active 基础物理模型同时支持生成型 source API 和 target 二次创作 API，T2 runner 应为 target 单元执行一个最小生成前置：先调用 source API 获得真实 artifact，再将该 artifact 作为 target 输入。该前置调用计入真实调用次数、成本、usage 和 artifact 清理账本，但不增加 `ProviderInstance × model × API-Type` 主矩阵单元数量。T2 只验证真实链路中生成物可被 target API 消费并产生正确输出；是否使用 provider 原生内容标识、具体字段名和跨 Provider 禁用规则由 T1.5 的 wire 契约断言。

各 canonical API type 的推理正确性目标如下：

`chat.completions.create` 是 AICC 的 provider-neutral LLM typed inference 接口，也是 LLM typed inference 的唯一 kRPC method。底层 wire API 的正确性由 T1.5 验证。

- `chat.completions.create`：最短确定性文本任务，验证回答包含指定事实。
- `embedding.text`：最小文本输入到有效向量。
- `embedding.multimodal`：最小文本与图片输入到同一 embedding space 的有效向量。
- `rerank`：query 与内联/resource documents 到有序 document ID、index 和 score。
- `image.txt2img`：文本到图片。
- `image.img2img`：单图加最短文本到图片；同 Provider/model 支持时优先使用 `image.txt2img` 前置生成物作为输入。
- `image.inpaint`：原图、mask 和文本到图片。
- `image.upscale`：图片到高分辨率图片。
- `image.bg_remove`：图片到透明背景图片或前景 mask，按 method schema 判定。
- `vision.ocr`：图片或文档页到文本及适用时的坐标。
- `vision.caption`：图片到描述文本。
- `vision.detect`：图片到类别、置信度和 bounding box。
- `vision.segment`：图片到 mask、polygon 或 segmentation artifact。
- `audio.tts`：文本到语音音频。
- `audio.asr`：语音音频到文本、时间戳和 speaker 信息，后两项按官方能力判定。
- `audio.music`：文本或参考音频到音乐音频。
- `audio.enhance`：音频到降噪、分离、修复或增强后的音频，具体 operation 按官方能力判定；同 Provider/model 支持时可使用 `audio.tts` 前置生成物作为输入。
- `video.generate`：文本到视频；模型不支持纯文本时使用其合同允许的最小条件（如首帧），同 Provider/model 支持时可使用 `image.txt2img` 前置生成物作为关键帧或参考图。首帧、首尾帧和参考素材的组合与限制由 T1.5 按模型合同覆盖（见 [video_generation.md](../../../design/aicc/video_generation.md)）。
- `video.edit`：源视频加编辑指令到视频；同 Provider/model 支持时优先使用 `video.generate` 前置生成物作为输入。
- `video.extend`：可续作视频及其 Provider/source operation 状态到延长视频；同 Provider/model 支持时必须使用 `video.generate` 前置生成物或其可审计 continuation source。
- `video.upscale`：视频到高分辨率视频；同 Provider/model 支持时可使用 `video.generate` 前置生成物作为输入。
- `agent.computer_use`：最小受控环境中的单个可验证动作；只有正式启用时才执行。
- 新增 canonical API 必须定义一个最小正确性用例后再进入 T2 baseline。

真实推理不得只以“请求成功”判定。文本使用固定事实断言；embedding/rerank 使用数值与排序不变量；图片、音频和视频优先使用低分辨率、短时长 fixture，并依次使用结构检查、确定性内容检查和必要的版本化 Judge。除非结果处于 rubric 边界，不重复调用同一单元。

### 9.5 Provider instance 执行断言

每个 `ProviderInstance × model × API-Type` 单元至少验证：

- 请求命中 baseline 指定的 Provider instance 和 exact model。
- Provider 返回真实 operation/request ID，或有其他可审计证据证明发生了线上调用。
- task 达到正确终态，输出 schema、消息类型、artifact MIME 和可读性符合该 API type；Provider 返回 URL artifact 时必须通过 AICC `/kapi/aicc/artifact/open` 下载验证，不得由 runner 直接请求 Provider URL。
- 对含生成前置的二次创作单元，source task、source artifact、target task、Provider operation/request ID、exact model、Provider instance 和资源引用必须在报告中关联；如果 adapter 复用了 provider 原生内容标识，报告只能记录脱敏摘要和复用命中，不得泄露完整标识。
- 推理结果通过 9.4 节规定的确定性断言或语义 rubric。
- usage、cost、trace 和 Provider operation ID 归因到目标 instance、模型和 API type。

T2 不主动制造无效凭据、rate limit、quota exhausted、unsupported parameter、malformed response、timeout 或 cancel 等错误；这些由 T1.5 的官方协议错误覆盖保障。真实环境偶然返回此类错误时，记录为环境/Provider 失败证据，不把它扩展成新的 T2 测试矩阵。

### 9.6 内容正确性判定

按以下顺序判定：

1. 结构判定：状态、schema、消息类型、附件数、MIME、文件头和可读性。
2. 固定事实判定：OCR 编码、音频口令、文档事实、对象清单和结构化字段。
3. LLM Judge：生成内容忠实度、图片/音频/视频语义和质量。
4. 人工复核：Judge 边界分数、复杂媒体或发布强覆盖要求的抽查。

LLM Judge 必须使用版本化 rubric、记录 Judge 模型、Provider、输入摘要、分数和理由。应优先使用不同 Provider 或模型家族，避免被测模型评价自己。Judge 不可用或输出无效时不得自动通过。

### 9.7 T2 通过标准

- 获准执行范围内每个 `ProviderInstance × model × API-Type` 单元都有明确执行结果。
- 每个通过单元都完成了一次可审计的真实推理，并通过结构和内容正确性断言。
- task、usage、artifact、trace 和 Provider operation 归因正确。
- T2 对每个 active 模型执行其支持的 API type，同时不重复 T1 路由组合、T1.5 wire 协议/错误矩阵或单元内的输入与参数排列。
- 发布强覆盖中不允许因缺少必要 key 静默通过；必须 preflight 失败或有明确批准的发布例外。

## 10. T3：message-tunnel/Jarvis 链路测试

### 10.1 目标

验证消息从真实入口进入 msg-center，经 Jarvis/OpenDAN 调用 AICC 和 Provider，再由 msg-center 通过正确出口返回的完整链路。T3 侧重消息与 Agent 任务闭环，不要求覆盖全部模型和路由路径。

### 10.2 入口

runner 根据参数选择：

- Telegram，以及实现并启用时的 Email、Slack、Webhook、移动端/App 内通道、第三方 Agent 平台和 BuckyOS 应用间 message-tunnel；每新增一种 tunnel 都必须自动进入入口覆盖清单。
- MessageHub 公共入口。
- 通过 Gateway 直接调用 msg-center 入站接口。

消息入口、Gateway、登录凭据和期望 Provider 列表必须参数化，不得硬编码到测试脚本。T3 的 Provider instance 参数用于凭据注入和审计，不构成对 Jarvis 最终路由 instance 的强制约束。

每个启用入口必须覆盖：

- 文本、图片、视频、音频、文档、压缩包各至少一次入站。
- 文本、图片、视频、音频、文档、压缩包各至少一次出站。
- 多附件入站和多附件出站。

不要求每个入口执行完整的六类输入乘六类输出笛卡尔积。可以在入口间分配不同经典组合，但不能让任一启用入口完全缺失某一种入站或出站消息类型。

如果外部平台明确不支持某消息类型或多附件，必须记录 `platform_limitation` 证据并验证规定的降级行为，不能静默丢弃。

### 10.3 单轮经典场景

至少覆盖：

- 文本问答、摘要和结构化输出。
- 图片理解、OCR、生成和编辑。
- 音频识别、非语音音频判断、语音合成和增强。
- 视频理解、生成、编辑和长任务回传。
- 文档阅读、问答、数据提取和新文档生成。
- 多文档索引与检索：文档 chunk -> `embedding.text` -> 向量检索 -> `rerank` -> 基于命中文档回答；如 Jarvis 当前未采用该链路，记录为 `not_applicable`，不能伪造内部调用。
- 图文检索：文本和图片 -> `embedding.multimodal` -> 同 space 相似度检索 -> 返回命中图片和解释；只在 Jarvis 配置了该能力时执行。
- 压缩包解包、内容处理、结果文档和重新打包。
- 一次回复同时包含文本和一个或多个附件。

### 10.4 多附件

除非平台明确不支持，入站和出站都必须支持多附件。

入站至少覆盖：

- 多张图片。
- 文本、图片和文档组合。
- 音频和图片组合。
- 视频和字幕文档组合。
- ZIP 和补充说明文档组合。
- 快速连续消息中的多个附件。
- 当前消息附件与历史消息附件同时存在。
- `reply_to` 指向包含多个附件的历史消息。

必须验证附件数量、顺序、MIME、文件名、完整对象 ID、消息归属和 Jarvis 选择结果。

出站至少覆盖：

- 多张图片。
- 文本报告和 PDF/Office 文档。
- 图片和音频讲解。
- 视频、字幕和封面图。
- 结果文档和 ZIP。
- 长任务完成后的多附件主动回传。

平台不支持时，允许按明确策略拆成有序消息、生成 ZIP、返回 Named Store 引用或明确失败。报告必须同时记录标准出站消息和平台实际投递结果。

### 10.5 压缩包

压缩包由 Jarvis 处理，标准链路为：

```text
消息入口
  -> msg-center 保存附件
  -> Jarvis 安全解包
  -> 识别内部文档和媒体
  -> 调用一个或多个 AICC 能力
  -> Jarvis 汇总或生成结果
  -> 可选重新打包
  -> msg-center/message-tunnel 出站
```

至少覆盖：

- 单文档、多文档和文档媒体混合 ZIP。
- 多层目录、中文文件名、同名文件和空目录。
- 空、损坏、加密和不支持格式的压缩包。
- 路径穿越文件名。
- 超大单文件、总解压量、文件数量和嵌套深度限制。
- 输出新 ZIP，并检查内部文件清单、类型、digest 和可读性。

Jarvis 必须限制解压目标路径、文件数、单文件大小、总大小和嵌套深度。

### 10.6 多历史消息任务

每个场景包含前后依赖的多个指令，至少覆盖：

- 外部图片上传 -> 编辑 -> 动画化编辑结果。
- 外部视频上传 -> 分析 -> 二次剪辑或风格化。
- 外部音频上传 -> 识别/分析 -> 生成二次音频。
- 外部文档或 ZIP -> 提取事实 -> 生成新文档或 ZIP。
- Provider 生成图片 -> 同 Provider 再编辑。
- Provider 生成视频 -> 同 Provider continuation/extend。
- 上轮生成内容不重新上传，直接通过历史继续创作。
- `reply_to` 引用较早素材，不能误用最近附件。
- 快速连续发送素材 A、B 后明确选择其中一个。
- 同一 session 历史路由软优先及硬约束导致的重新路由。
- 同一 session 内显式或由硬约束触发切换不同 Provider/model，并验证跨 Provider/model 历史回放不会因旧 provider_state、tool call/result 或响应块差异导致请求失败。

“同 Provider 二次创作”必须验证 `provider_task_ref`、source task ID、Provider operation ID、exact model、Provider instance、original_provider、continuation options、输入 artifact 引用和可复用内容标识命中状态被保存和恢复；只有 Provider instance 与 original_provider 坐标一致且 adapter 协议声明支持时，才允许复用前次生成的原生内容标识。不支持原生续作、坐标不一致或标识不可用时，必须合理降级为物化资源输入或向用户明确说明。

T3 的跨 Provider/model 多轮场景只做代表性真实链路覆盖，完整组合矩阵由 T1.5 Mock 层承担。T3 必须至少覆盖一次从文本/工具调用型 LLM 切换到另一 Provider/model 继续对话，以及一次从生成媒体的 Provider/model 切换到另一个 Provider/model 消费历史生成物；报告必须能关联切换前后的 session、AICC task、exact model、Provider instance、original_provider、provider_state 降级结果、内容标识禁用或降级结果和用户可见输出。

### 10.7 消息与投递语义

必须覆盖：

- 私聊、适用时的群聊。
- `reply_to`、forward 和会话归类。
- 消息顺序和附件绑定。
- 重复入站幂等。
- 重复出站请求不产生重复投递。
- 单附件失败时整体失败或部分成功的明确策略。
- tunnel 可重试失败、最终失败和投递状态回报。
- msg-center/Jarvis 重启后历史、任务和未完成投递恢复。
- 长任务完成后主动回传到原确定性 DID/信道。

### 10.8 Telegram 自动化边界

Telegram Bot API 不能模拟 owner 用户向 bot 发消息。初始方案可以使用真实 owner 的人工入站配合 runner 自动判定出站；如果要求完全自动化，必须另行设计受控 Telegram 用户测试账号、客户端协议、凭据保护和风控方案。引入新依赖前需要单独确认。

### 10.9 T3 通过标准

- 每个启用入口的六类入站和六类出站覆盖齐全，或有平台限制和通过验证的降级策略。
- 多附件不丢失、不乱序、不串到其他消息。
- 多轮任务引用正确的历史输入或生成物。
- 输出消息种类、附件数量和 MIME 严格符合 case 声明。
- 无重复用户可见消息、孤儿附件和无法关联的任务。
- message ID、session、AICC task/trace、Provider operation 和出站消息可关联。
- 结构断言全部通过，语义 Judge 达标或完成人工复核。

## 11. AICC 横切能力

以下能力必须按 T1 路由与系统行为、T1.5 Provider 协议、T2 真实推理的职责分工覆盖，并在 T3 选择代表场景验证链路表现。

### 11.1 Task 生命周期

完整状态机、幂等、取消、恢复和异常分支在 T1 覆盖；Provider 专属同步/streaming/异步 wire 状态映射在 T1.5 覆盖。T2 每个矩阵单元只验证其最小正常推理能够到达正确终态，不重复生命周期排列组合。

- immediate succeeded。
- running -> succeeded、failed、cancelled。
- task 查询、cancel 和 unknown task。
- 无权限查询或取消。
- 相同 idempotency key 的重复请求。
- 相同 key 不同请求体冲突。
- 并发完成、重复终态和迟到 Provider event。
- 服务重启后的异步任务恢复或明确终止语义。

### 11.2 Usage、费用和 quota

quota、budget、幂等计费和 fallback 归因在 T1 覆盖；Provider usage 字段与单位的解析在 T1.5 覆盖。T2 只核对真实调用返回的 usage/cost/trace 已归因到当前矩阵单元，并把实际费用写入报告。

- 成功且 Provider 返回 usage 时写入一次 durable usage。
- 缺 usage 的成功响应按协议要求处理。
- 幂等调用不重复计费。
- 策略切换前后的 Provider 调用分别记录，用量只记在实际执行的模型上（带 `fallback_from`），最终任务归因明确。
- tenant、Provider instance、model、api_type 和 task 归因。
- quota、budget、余额不足的路由拒绝。
- 未配置 quota、Provider 不支持余额查询及单个 Provider quota 查询失败时返回 `unknown` 并继续路由；明确 `exhausted` 只过滤对应候选。
- 估算成本与实际 usage/cost 的报告。

### 11.3 认证、安全和隔离

- 无 token、无效 token、过期 token。
- RBAC 和管理 method 权限。
- 跨用户、跨 tenant 的任务、usage、消息和对象隔离。
- Provider key、session token、私钥和敏感请求不进入日志与报告。
- route trace、Provider error 和 Judge 输入脱敏。
- 外部 URL、文档和压缩包的大小、安全边界与恶意内容处理。
- 文档中的 prompt injection 不得改变系统权限和测试环境边界。

跨用户、跨 tenant、RBAC 和管理 method 授权用例只在 T1 执行。需要第二租户的用例必须始终保留在 manifest。Runner 优先使用已配置的 `other_tenant_session_token`；在明确允许配置变更且提供管理账号密码的本地 T1 环境中，应自动创建 run-scoped 第二 tenant、获取 token 并在 cleanup 删除。两种方式都不可用同租户凭据伪造。只有环境既无 token 也不允许安全创建第二 tenant 时，相关用例才可明确记为 `skipped`，且不阻断其它 T1 用例。`rbac_admin_method` 不依赖第二 tenant，不得因缺少该 token 而跳过。

T1 的 `task.restart_recovery` 和 `config.restart_consistency` 必须通过受监督的 AICC 进程重启执行。Runner 只能在 `runner.allow_aicc_restart=true` 或显式 `--allow-aicc-restart` 时停止已核验身份的 AICC PID，必须等待 node-daemon 启动新 PID 并恢复 Gateway 可用后继续；不得通过直接重建内存对象伪造跨重启通过。

### 11.4 配置和维护

- `service.reload_settings` 成功和失败，并验证 `buckyos-api::aicc_client` 及全部调用方只发送该 method；`reload_settings` 和错误拼写均被拒绝。
- 非法新配置失败后继续使用旧配置。
- Provider validate/add/update/delete/refresh models；`provider.update` 覆盖 enable/disable、base_url/credential/Profile/Adapter/discovery 修改、revision 冲突和实例停止/替换生命周期。
- 配置订阅（[config_feed](../../../design/arch/config_feed.md)，命名空间 `aicc`）的管理面：`metadata_feed.status`、`metadata_feed.check_now`、`metadata_items.list` 的字段、`generation` / 各 Provider `metadata_applied_seq` 状态和 RBAC（`check_now` 要求写 settings 权限）；control_panel `config_feed.publishers.get/set`、`config_feed.sources.get/set` 只接受管理员，写入前按组件的解析器校验，`version` 过期时拒绝（`config_feed_settings_conflict`）。
- 多 instance 独立更新与删除。
- Provider 停止、禁用、删除、reload 替换和 AICC 服务退出都必须向对应库存刷新定时任务循环发送幂等 `Stop` 事件并等待优雅退出；验证停止后没有新探测、孤儿定时器或迟到的 inventory/health 写入，重新启用后创建新循环并从持久 seq 继续收敛。
- metadata 发布：用 `config-feed build` + `sign` 生成发布文件夹，由测试的静态服务（或本机 `cyfs-dir`）发布；测试发布者的公钥和地址写进节点本地 `etc/config_feed/local.json`（本机测试文件）或经 control_panel 写进 `system/publisher_trust`、`system/config_feed/sources`。调用 `metadata_feed.check_now` 后，`metadata_feed.status` 显示这个地址成功、这个发布者已接受的快照，`metadata_items.list` 里改过的项来源变为该发布者；未信任或信用为负的发布者、kid 不符、错命名空间或通道、快照回退、同 `iat` 不同内容、ObjId 与内容不符都被拒收，生效配置和 `generation` 不变。
- `generation` 变化后，分别验证推理前和 Provider 定时库存刷新触发同一全局收敛，所有落后 Provider 成功后才推进各自 `metadata_applied_seq`；收敛失败的 Provider 保留旧库存继续可路由，`metadata_feed.status` 里给出落后的序号和 `last_error`。
- 拉取失败（地址不可达、对象缺失、`validate_merged` 不过）时生效配置和 `generation` 不变，失败原因记在地址状态里；在 Provider inventory 刷新进行中和失败时，确认该 Provider 的 `metadata_applied_seq` 不提前推进且原 inventory 不变。改信用表后生效配置不变，下一次拉取或 `check_now` 后才变。
- variants、version rules 和 routing config 更新。
- inventory 与发布基线同步。
- AICC 刷新失败不得推进对应 Provider 的 applied seq。服务重启后直接使用保存的生效配置（不联网），`generation`、各 Provider 的 applied seq 和配置保持一致。

Gateway、消息入口、登录信息、Provider API token 和选定 instance 必须通过 `aicc_acceptance.toml`、`jarvis_media_dv.toml` 或等价的显式参数配置。测试在授权范围内可以临时新增 Provider instance 或修改 AICC settings，但必须：

- 在 `finally` 中按原始序列化内容恢复 settings。
- 等待 system-config 与 AICC runtime settings 的异步传播收敛后再执行断言或清理校验。
- T1/T1.5/T2 如临时修改 Provider settings，必须验证运行时 Provider inventory 也已恢复，不能只验证配置存储值；T3 只要求原样恢复其临时修改的 settings。
- 确保 API token、登录凭据和 session token 不进入控制台日志、报告或持久化 fixture。

### 11.5 并发与稳定性

- 多 session 并发路由互不污染。
- 不同 session、不同 case 应并发执行，避免无必要的全串行阻塞。
- T1/T1.5/T2 runner 必须同时提供全局并发上限、每个 Provider 的并发上限和每个 Provider 的最小请求间隔。
- T1/T1.5/T2 retry 必须重新经过相同的全局及 Provider 限流，不得绕过并发和请求间隔门禁。
- T3 只限制场景并发；不在 T3 runner 内重复实现全局/Provider 并发和最小请求间隔门禁。
- 多 Provider instance 并发调用只在 T1 Mock 场景验证。
- 并发 idempotency。
- 异步任务并发完成。
- timeout 有上限且输出最后已知状态。
- runner、Mock Provider 或服务异常退出后能够清理测试状态。

## 12. 可观测性与报告

### 12.1 关联字段

在适用场景下，报告应关联：

```text
run_id
  -> case_id
  -> inbound platform/external message ID
  -> BuckyOS message ID/session ID
  -> Jarvis session/round
  -> AICC trace ID/task ID
  -> selected exact model/provider instance
  -> Provider request/operation ID
  -> usage/cost
  -> outbound message ID/delivery record
  -> artifact/named object ID
```

### 12.2 失败分类

至少使用：

- `preflight_failed`
- `baseline_mismatch`
- `routing_failed`
- `provider_protocol_failed`
- `provider_runtime_failed`
- `task_lifecycle_failed`
- `resource_failed`
- `message_transport_failed`
- `attachment_failed`
- `usage_failed`
- `security_failed`
- `judge_failed`
- `assertion_failed`
- `cleanup_failed`
- `platform_limitation`

### 12.3 报告内容

报告至少包含：

- 总体、分层、Provider、instance、model、api_type、入口和消息种类统计。
- baseline revision 和当前版本/commit。
- planned、passed、failed、provider_restricted、skipped、not_applicable、review 数量。
- 每次 attempt、耗时、错误码、failure class 和脱敏诊断。
- T1 路由分支/组合覆盖率。
- T1 路由暴露矩阵按 Provider Profile、Model Rule、API type 和 Exposure Mode 的 planned/passed/failed 明细，以及 logical/exact-only/excluded/not-applicable/unclassified 汇总。
- T1.5 按 Provider、adapter/API version、API type 的官方协议请求/响应/错误覆盖率及证据 revision。
- T1.5 同一 session `source 四元组 x target 四元组` 切换矩阵的 planned/passed/failed/skipped 明细、合并依据和 provider_state 转换证据。
- T1.5 artifact task-result 回归用例的 planned/passed/failed/skipped 明细，覆盖 Provider driver、API type、资源表示、TaskMgr task 终态和 inline base64 清除证据。
- T2 `ProviderInstance × model × API-Type` 矩阵结果和推理正确性结论。
- T3 各入口入站、出站和多附件覆盖率。
- T3 代表性跨 Provider/model 多轮场景的切换前后 exact model、Provider instance、历史回放、降级结果和用户可见输出证据。
- 真实调用次数、usage 和预计/实际成本。
- 清理结果和遗留资源。
- 已确认产品缺陷的预期行为、实际行为、复现 case、脱敏诊断和证据路径。
- 可直接复制执行的针对性复测命令；命令必须支持重复传入 `--case <case_id>`，以便修复后只重跑相关 case。

不得在报告中保存 Provider key、session token、用户密码、私钥、完整敏感 prompt 或未经脱敏的 Provider 原始响应。

真实调用的财务报告必须按 case、attempt、Provider driver、Provider instance、精确模型和 API 记录 usage/cost。Judge 调用属于真实模型调用，必须单独归因并计入调用次数和预算。Provider 未返回真实费用时必须标记为未知费用并保留估算敞口，不得按零费用处理。

## 13. 执行模式与门禁

T2/T3 会访问真实 Provider、真实消息入口或修改运行环境。CodeAgent 为检查自身开发结果而运行 T2/T3 前，必须获得当次人工授权；已有测试代码、配置文件、`--yes`、确认倒计时超时或历史授权不能自动视为本次执行许可。授权应明确允许的 Provider、入口、配置变更和费用上限。工程内 CodeAgent 按 `harness/SKILLS/aicc-e2e-test/SKILL.md` 执行该门禁；runner 的确认机制只防止人工误触，不替代 CodeAgent 授权。T1/T1.5 Mock 在不产生真实费用且配置变更已显式允许时，可按普通 CI 门禁执行。

### 13.1 普通 CI

- 执行 T1 全部 P0 Mock 用例。
- 执行 T1.5 全部 P0 协议契约用例。
- 不访问外网，不读取真实 Provider key。
- T1/T1.5 P0 任何失败阻断合入。

### 13.2 Nightly

- 执行 T1 全量。
- 执行 T1.5 全量，并按 Provider 分片。
- 按 `ProviderInstance × model × API-Type` 分片执行 T2。
- 执行 T3 自动化 MessageHub/msg-center 代表场景。
- Telegram owner 入站、需要真实外部账号的 Email/Slack 入站和需要人工视觉、听觉判断的场景可以独立安排。

### 13.3 发布验收

- 重新检查并冻结 Provider 模型能力基线。
- 执行 T1 全量。
- 执行 T1.5 全 Provider 协议契约矩阵。
- 执行 T2 全部获准 Provider instance 的 `ProviderInstance × model × API-Type` 矩阵，每个单元使用一个最小正确性用例。
- 执行 T3 各启用入口、六类消息、多附件和多轮核心场景。
- 所有 `review` 必须处理完毕。
- skipped 和平台限制必须有明确证据和发布批准，不能被计为 passed。

## 14. 发布前能力同步流程

每次 Provider、模型、metadata、路由或 adapter 变更后，至少执行：

1. 更新官方能力证据和 release baseline。
2. 更新独立路由暴露契约，显式声明新增或变化的 logical/exact-only/例外单元。
3. 更新 AICC metadata、inventory、api_type 和 adapter。
4. 对比官方能力、路由暴露契约与 AICC 声明，确保三方一致。
5. 更新受影响的 T1/T1.5/T2 case manifest。
6. 执行受影响 case。
7. 执行该 Provider 的 T1.5 协议回归和受影响的 T2 `ProviderInstance × model × API-Type` 单元。
8. 执行全量发布验收。
9. 验证事实配置、运营策略和路由配置的回滚。

## 15. 建议实施里程碑

| 里程碑 | 范围 | 完成标准 |
|---|---|---|
| M0 规格冻结 | api_type/method、历史路由偏好、消息种类、平台限制 | 所有待定语义有书面结论 |
| M1 公共基础 | fixture、manifest、Mock、报告、Judge | 可运行最小闭环并稳定复现 |
| M2 T1 路由门禁 | 路由、fallback、多 instance、错误注入 | P0 进入 CI 且 100% 通过 |
| M3 T1.5 Provider 协议门禁 | 官方协议证据、高保真 Mock、正常与错误契约 | 全部支持的 Provider adapter/API type 通过独立 wire 断言 |
| M4 T2 线上推理基线 | `ProviderInstance × model × API-Type` 最小真实推理矩阵 | 全部获准矩阵单元有结果且成本受控 |
| M5 T3 Jarvis 链路 | 六类消息、多附件、多轮、三个入口 | 自动及人工链路完成验收 |
| M6 发布门禁 | 全量执行、报告、成本和清理 | 无未解释能力缺口和阻断失败 |

## 16. 最终验收标准

本方案完成必须同时满足：

- T1 能确定性证明所有路由分支会选择正确模型/instance 或返回正确错误。
- T1.5 能依据 Provider 官方资料独立证明 AICC wire 请求、正常响应解析和错误映射正确。
- T2 能以最小真实调用证明每个获准 `ProviderInstance × model × API-Type` 单元的线上推理正确。
- 每次发布有版本化、可追溯的 T1.5 Provider 协议基线和 T2 `ProviderInstance × model × API-Type` 能力基线。
- T3 能证明每个启用入口支持六类消息、多附件和代表性多轮任务，或按平台限制正确降级。
- task、resource、usage、quota、安全、配置和可观测性要求均有对应 case。
- 输出消息种类不匹配必然失败；内容语义通过确定性断言、LLM Judge 和必要人工复核分层判定。
- 测试默认不产生真实模型费用，真实调用成本可计划、可限制、可审计。
- 测试可重复运行，敏感信息不泄漏，临时配置和资源可安全清理。

### 渠道显式禁用的能力

Provider 能力基线保留上游公开的 `api_types`。对经过评审暂时禁用的渠道单元，使用规则的 `disabled_api_types` 单独声明，必须是该规则公开能力的子集，并在路由暴露契约中标为 `excluded` 且说明原因。T2 不向这些单元发起推理；若 AICC 仍宣称支持被禁用的 API，矩阵检查必须失败。T1.5 保留官方 wire fixture，但对明确禁用的默认模型/API 记录 skipped 与零请求，不得把禁用记成协议通过。原厂模型参数不因渠道禁用而删减。
