# DeepSeek V4.1 Flash 1214 模型与 Provider 接入设计

2026-12-18 评审稿。依据 BuckyOS `acca8fc2f` 与 `aiops/aimeta-maintenance.md`。本轮只做设计和离线验证。

**本轮新增一个 1214 模型条目，更新 DeepSeek 原厂和 OpenRouter 两个 Provider。** 非美国地区继续以 DeepSeek 为主力，用途仍走 `llm.deepseek-flash`。不改全局默认逻辑树、区域授权和用户绑定。原厂与 OpenRouter 都可以独立使用。

基于 LiteLLM 的旧 `sn` Provider 计划废弃，本轮不升级也不删除。后续的 `sn-aicc-provider` 将连接另一台已配置 DeepSeek 原厂的 AICC。上游复用本轮的原厂接入，迁移边界见第 5 节。

## 1. 这次升级能带来什么

| 时间 | 官方变化 | 对 BuckyOS 的意义 |
| --- | --- | --- |
| [8 月 21 日](https://api-docs.deepseek.com/news/news260821/) 和 [9 月 10 日](https://api-docs.deepseek.com/zh-cn/updates/) | 先发布实验视觉 API，随后 V4.1 Flash 原生支持图文 | 主入口沿用 `llm.deepseek-flash`。不为这次升级新建 Vision 型号 |
| [11 月 13 日](https://api-docs.deepseek.com/zh-cn/updates/) | 开放文件解析、搜索、语音等应用和工具接口 | 按独立协议接入。看图能力不能直接用于声明原生 PDF、音视频输入、图像生成或联网 |
| [12 月 14 日](https://api-docs.deepseek.com/zh-cn/news/news261214/) | V4.1-Flash-1214 强化并行工具调用、长程任务和电脑操作。原厂 API 名称和价格不变 | 优先验证多图定位、截图回传和多工具协作。用任务完成时间、正确率和实收衡量收益 |

[原厂模型表](https://api-docs.deepseek.com/zh-cn/quick_start/pricing/)列出 `deepseek-flash` → V4.1-Flash-1214，支持图文输入、文本输出，1M 上下文、最大 384K 输出。`deepseek-v4-pro` 仍为 V4-Pro-0813，不支持看图。两条旧 Flash 名称由原厂转到新版本，仅保留兼容映射。保留 `llm.deepseek-vision` 的实验含义。

## 2. 订阅改动

[元数据规范](driver_metadata_schema.md)将原厂模型身份、渠道实际调用名和业务规格分开管理。以下三个订阅项应一起交付。现有发现器和 Responses 编码器已能处理基础图文请求，无须为 1214 新写一套协议。第 4 节列出需要单独验证的客户端行为。

| 订阅项 | 变更 |
| --- | --- |
| [`model_driver/deepseek`](../../src/frame/aicc/driver_metadata/models/deepseek.model.json) | 在现有 Driver 中追加 `deepseek-v4.1-flash-20261214` 和配套的 `relative_pricing` 行。保留旧家族、Economy、Pro 及实验型号 |
| [`provider_rules/deepseek`](../../src/frame/aicc/driver_metadata/providers/deepseek.provider.json) | 三个官方别名映射到新条目。将新 origin 加入 none、low、high、max 四档的 `match.origin_model_id` |
| [`provider_rules/openrouter`](../../src/frame/aicc/driver_metadata/providers/openrouter.provider.json) | 显式映射带厂商前缀的 1214 型号。将新 origin 加入 low、high、max 三档。保留其他版本已有规则 |

### 2.1 模型身份和能力

建议用完整发布日期作为内部后缀。外部 ID 始终按各渠道实际发现结果发送。这样做是为了隔离旧渠道的[自动匹配](../../src/frame/aicc/src/catalog/mod.rs)。离线对照中，如果新增的全局 ID 直接叫 `deepseek-v4.1-flash-1214`，百炼同名模型会从原来的日期后缀匹配改为精确匹配。百炼的四档规则都只认识原家族，结果四档都不可用。改用完整日期并仅在目标渠道显式映射，可保留百炼现有行为。

建议新增的 `models[]` 条目如下。

```json
{
  "id": "deepseek-v4.1-flash-20261214",
  "parameter_scale": "flash",
  "api_types": ["llm", "vision.ocr", "vision.caption"],
  "capabilities": {
    "streaming": true,
    "tool_call": true,
    "json_schema": true,
    "vision": true,
    "reasoning": true,
    "max_context_tokens": 1048576,
    "max_output_tokens": 393216
  },
  "llm": {
    "spec": "deepseek-flash",
    "effort": "high",
    "default_effort": "high",
    "supported_efforts": ["none", "low", "high", "max"],
    "stability": "stable",
    "weight": 41
  }
}
```

保留 V4.1 现有权重 41，自动生成独立家族 `llm.deepseek-v4-1-flash-20261214`。在多个渠道并存时，同权家族都可参与选择，日期不产生优先级。需要指定版本的评测应按实例固定精确模型，另查 `origin_model_id`。原有家族路径和用户配置要做迁移检查，尤其是原厂别名迁出旧家族后只绑定旧家族的用户。

### 2.2 两个 Provider 的调用约定

两边的 `model_driver_overrides` 均指向 `deepseek/deepseek-v4.1-flash-20261214`。下表中的调用名同时是各自的映射键。保留通配规则中的 `responses.create` 和参数处理，避免新增单型号规则覆盖已有行为。

| 渠道 | 实际请求的 `model` | 处理方式 |
| --- | --- | --- |
| [DeepSeek 原厂](https://api-docs.deepseek.com/zh-cn/quick_start/pricing/) | 主名称 `deepseek-flash`，兼容 `deepseek-v4-flash`、`deepseek-v4-flash-vision-exp` | 只使用实际发现的名称。沿用 `reasoning.effort`、无状态请求字段过滤和思考时采样限制。继续排除 `deepseek-chat`、`deepseek-reasoner`。浮动别名下次升级时复核并更新映射 |
| [OpenRouter](https://openrouter.ai/deepseek/deepseek-v4.1-flash-1214) | `deepseek/deepseek-v4.1-flash-1214` | 保留完整前缀和日期，`modalities` 仍为文本输出。[发现器](../../src/frame/aicc/src/provider/builtin/openrouter.rs)与[库存构建器](../../src/frame/aicc/src/provider/inventory.rs)按实际模态、能力、方法和上下文收窄。没有 none 渠道映射时报告 `missing_channel_mapping`，不把 high 当作 none。保持对 `:batch` 等非目标 ID 的过滤 |

### 2.3 价格和历史状态

原厂 1214 沿用现有 Flash 的 `token` 比例价，按新 ID 增加一行。输入、输出、缓存输入相对值依次为 `0.227272727273`、`0.909090909091`、`0.00454545454545`。原厂[美元价表](https://api-docs.deepseek.com/quick_start/pricing/)的闲时口径对应每百万 token 0.15、0.60、0.003 美元。现有[价格基准](provider_pricing_sources.md)未区分峰谷，高峰估算可能只有实际金额的一半。OpenRouter 单独核对发现价格和响应上报费用。两边都测纯文本、图文和图片加缓存，避免已计入输入总量的图片重复收费。

原厂请求名未变，内部 origin 变化会影响模型 UID 和[状态同源判断](../../src/frame/aicc/src/protocol/provider_state.rs)。切换前验证旧会话、工具回合与历史图片重放。保留已配对的调用和结果，不兼容的私有状态不可跨版本或跨渠道传递。

## 3. 用途覆盖和选型

用户问“截图里哪一步错了”，回答者和实际读图者可以是不同模型。[Jarvis](../../src/apps/jarvis_agent/agent/agent.toml) 默认走 `llm.chat`，附件默认按[引用](../../src/frame/lib_opendan/src/protocol/config.rs)进入对话。[看图工具](../../src/frame/agent_tool/src/llm_understand_media/flow.rs)会单独请求 `llm.vision`。验收时要分别查两次选型。

### 只有 DeepSeek 原厂 API Key 时

**只发现 `deepseek-flash` 就能直接覆盖 14/19 个必选用途（73.7%），占全部用途的 14/35（40%）。** 用户可用它做日常对话、规划、编程、工具调用和截图理解。新旧两版原厂规则的单 Key 覆盖数相同。

按 [AI Center 添加供应商时的覆盖预览](../../src/frame/aicc/src/service/inference/usecases.rs)统计，默认树共 36 行，剔除单列的 `llm.fallback`，保留 `decision`。离线实验只加入一个[原厂实例](../../src/frame/aicc/driver_metadata/known-providers/deepseek.known-provider.json)，模拟凭据可用、配额正常、无自定义路由。用 AICC 的库存构建器和[用途路由器](../../src/frame/aicc/src/routing/usecase.rs)逐项解析默认请求。覆盖数反映有模型可选，未用真实 Key 验证调用成功率。

| 发现结果 | 直接覆盖 | 默认选型 |
| --- | --- | --- |
| 原厂 Flash 和 Pro | 14 项 | `llm.plan`、`llm.research` 选 Pro，其余 12 项选 Flash。显式要求视觉时这两项也选 Flash |
| 原厂仅 Flash | 14 项 | 全部选 Flash。`llm.translate`、`llm.swift` 使用 none，其余使用 high |
| 原厂仅 Pro | 3 项 | `llm.plan`、`llm.code`、`llm.research`。启用兜底后部分文本请求可借用 Pro，显式要求视觉仍无候选 |
| 对照组，仅 OpenRouter 1214 | 12 项 | `llm.translate`、`llm.swift` 要求 none，开启兜底可借用 high，但两项仍不算直接覆盖 |

原厂有 Flash 时，开启兜底不会增加用途。14 项包括全部 12 个业务 `llm.*` 以及 `vision.ocr`、`vision.caption`。需要向用户区分两种情况。

- `llm.explore` 和 `llm.research` 能分析已有材料。[原厂直连规则](../../src/frame/aicc/driver_metadata/providers/deepseek.provider.json)移除了 `web_search`，显式要求模型内置联网时没有候选。后续若接入同一凭据的 [Search / Fetch](https://api-docs.deepseek.com/zh-cn/guides/search/)，可通过工具补足联网流程，覆盖行数不变。
- `llm.media` 能处理图文。PDF、音视频要看工作流能否先提供页面、关键帧或转写文本。截图理解也不等同于 `agent_runtime.computer_use`。输入与执行限制见第 4 节。

缺的五个必选用途是 `audio.asr`、`audio.tts`、`image.txt2img`、`image.img2img` 和 `video.generate`。搜索、文件和语音单独排期。后续可复用同一把 Key 接入[语音识别](https://api-docs.deepseek.com/zh-cn/guides/asr/)和[语音合成](https://api-docs.deepseek.com/zh-cn/guides/tts/)，分别适配音频上传和音频流返回。识别只接受整段音频。两项验收后预计覆盖 **16/19 个必选用途（84.2%），全部用途 16/35**。其余 16 个可选用途目前都缺，包括向量化、重排、目标检测、分割及专用决策接口。

## 4. 图像与工具链的验收边界

| 场景 | 应有行为和需要补的检查 |
| --- | --- |
| 截图问答与追问 | 保持附件引用默认值，先验证工具实际读图。另在试用上下文验证 `input.media=inline`，仅发送已获授权的图片。现有 [OpenDAN 降级](../../src/frame/lib_opendan/src/runner/live.rs)可能移除图片再试一次。用只出现在图内的随机短码判定是否读到，文本重试成功不能算看图成功 |
| 视觉硬要求 | [推理入口](../../src/frame/aicc/src/service/inference.rs)的部分路径依赖调用方提供要求。将实际入模的当前图、历史图、工具结果图与调用方的 `vision` 要求取并集，路由、精确选择和兜底全程保留。仅文本引用无需强制视觉。无可用视觉模型时明确提示或走可追踪的转换流程，禁止直接丢图 |
| 图片 OCR | [Responses 编码器](../../src/frame/aicc/src/protocol/openai_responses.rs)对 NamedObject 和无 MIME 提示的 URL 可能走 `input_file`。应按物化后的可信类型发送 `input_image`。私有图片用授权读取后的 data URL，不外发内网链接。原厂[文件解析](https://api-docs.deepseek.com/zh-cn/guides/document_parsing/)另需上传及 `file_id`，本轮不开。这里的 OCR 是 Flash 看图提取文字 |
| 输入上限 | 按[原厂视觉指南](https://api-docs.deepseek.com/zh-cn/guides/vision/)校验 JPEG、PNG、GIF、WebP。内联单图至多 32 MiB，完整请求体 48 MiB，不含文件引用时图片总量 64 MiB，最多 600 张。第 15 张起整个请求最长边上限从 8192 降为 4096。检查编码后体积和历史图片。OpenRouter、代理、客户端有更低限制时取最小值，避免把原厂上限写成所有渠道的共同承诺 |
| 工具返回截图 | [Responses API](https://api-docs.deepseek.com/zh-cn/guides/responses_api/)无状态。按 `call_id` 配对 `function_call` 和 `function_call_output`，把工具截图放在后者的 `output[]` 内。并行调用默认可发生，移除 `parallel_tool_calls` 无法禁用它。测两个只读工具乱序完成、流式增量、取消和重试。写操作沿用原授权与串行约束，禁止重复执行 |

上表中需要改路由、编码或执行器的部分随客户端发版。订阅只负责声明已经可用的能力。单图、多图、工具截图和 OCR 分别验证，失败时收窄对应入口。[电脑操作](https://api-docs.deepseek.com/zh-cn/guides/computer_use/)依赖本机执行器和权限。首批不注册 `agent.computer_use`，后续从用户主动授权的单窗口只读截图开始，执行动作另做确认、停止和审计。

## 5. 后续迁移到 sn-aicc-provider

目标调用链为 **用户 Zone 的 AICC → `sn-aicc-provider` → SN 上游 AICC → DeepSeek 原厂**。上游 AICC 管理原厂 Key，执行第 2 节的原厂别名和请求规则。下游只持有上游授予的访问凭据。OpenRouter 是独立接入渠道，不参与这条链。

本轮不改 `providers/sn.provider.json`、旧 SN 发现器、LiteLLM 配置和 Region 清单，不在旧 SN 上新增 1214 或撤下 1017。新接入的鉴权、部署、用户切换和旧服务退役另行安排。

当前仓库提供了 [`zone-aicc` 参考实现](frozen_provider_implementation.md)；`sn-aicc-provider` 就是一个地址指向 SN 的 `zone-aicc` 实例（同一文档 “SN 指派的 AICC”），复用现有协议。下一阶段按以下边界验收。

1. **发现和授权。** 上游通过 [`models.list` 的 Provider 视图](../../src/frame/aicc/src/provider/builtin/zone_aicc.rs)导出对当前身份可见且可计费或免费的模型。保留上游的 `model_driver_id`、`origin_model_id` 和开放档位。下游先更新到能识别 1214 的订阅，未知身份报未匹配，不按名称猜测或从旧 SN 清单补齐。
2. **选型和调用。** 下游使用上游实例名和实际调用名构造候选，能力取上游、协议与本地 Driver 的交集。测试精确模型、用户权限、未获授权的直接调用、上游费用与错误透传。沿用外部请求禁止再次转发的保护，避免串接多个上游。计价按上游 Credit 合同核对。
3. **图文和工具。** 当前 [`aicc-krpc`](../../src/frame/aicc/src/protocol/aicc_krpc.rs) 仅支持 Immediate，图片内联，整个请求体上限 32 MiB。测试两次转发后的图片大小、工具结果配对及取消行为。原厂支持流式不代表这条链已支持流式。
4. **切换和回退。** 新实例先在测试 Zone 独立验证发现、调用和扣费，再迁移依赖旧 SN 实例名的用途绑定。确认切换稳定后再退役旧实例。迁移期的回退操作是恢复旧绑定，无须向旧 Provider 增补 1214。

## 6. 验证和发布

### 已做的离线验证

在临时副本中实施第 2 节的三项改动，重新生成锁和未签名快照。在该副本中更新预期后，59 项定向测试全部通过。旧 SN 的库存及协议快照逐行比较无变化。未改仓库中的运行配置、锁或测试预期，未运行完整库测试或付费推理。

- 校验 [`feed.checker.json`](../../src/frame/aicc/driver_metadata/feed.checker.json) 固定的 SHA-256 后，用 0.7.0 基线检查器和 0.7.1 源码的 `check-feed` 检查同一候选。两者均接受 81 项，零错误、零警告。
- 通过 AICC 库存构建、路由和编码流程，检查原厂四档、两个兼容别名的 high 档、OpenRouter 三档的实际调用名、`input_image` 和推理参数。OpenRouter 发现结果采用合成的图文能力样例，未验证线上端点。
- 对照两种内部 ID，确认百炼裸名保留旧家族四档。检查三份 golden 的差异，并在临时副本更新别名断言和全型号模拟库存的候选列表。全型号场景下 1214 与原 V4.1 Flash、Economy 同权，原有两项候选列表会变为三项。该列表包含测试生成的型号，不代表真实账户必然可见。

### 实施时的交付与回退

1. 按[验收规范](../../test/aicc_test/acceptance/aicc_e2e_test_requirements.md)更新受影响的能力及协议用例、[原厂别名测试](../../src/frame/aicc/src/provider/builtin/upgrade_tests.rs)、[逻辑树候选断言](../../src/frame/aicc/src/service/logical_tree_tests.rs)，审阅库存、协议和逻辑树三份 golden。补测旧库存、双渠道并存、仅 Pro、图像硬要求、兜底、旧家族绑定和新旧状态切换。
2. 原厂与 OpenRouter 分别做在线验收。按照既有授权和费用范围，T2 覆盖图文、OCR、图片描述、用量和拒绝路径。T3 经 Jarvis 发送两张带不同短码的截图，追问第二张差异，再让只读工具返回截图。记录两个实际选型、耗时、工具轮数、降级和费用。日志不留原始截图与私有状态。
3. 按维护手册 §5 B 类及[订阅发布规程](../arch/config_feed.md)走 `aicc/stable` 兼容版本 1。在 `buckyos/src` 运行 `cargo run --locked -p config_feed --bin config-feed -- lock frame/aicc/driver_metadata` 和 `cargo test --locked -p aicc --lib`。确认相对公网的完整差异，源文件和锁一并提交、推送。取得 owner 对命名空间和提交的明确授权后，签名前运行 `python3 tools/feed_compat_gate.py --compat 1 --candidate "$stage" --live`。发布后公网回读验签，复查 Zone 的 generation、库存和 `routing.preview`，回填发布记录。
4. 订阅没有分组灰度。上线前在隔离环境验证，线上发现异常时暂停受影响的渠道或绑定，交付修正后的更高 `iat` 快照。旧 JWT 无法回退。原厂浮动别名跟随官方，即使恢复旧元数据也不能把原厂服务回切到 1017。
