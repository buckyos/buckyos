# GPT-6.3 目录和价格核对记录

2026-12-13（America/Adak），基于 `bf0aa7d4c`。本轮核对 OpenAI 的 GPT-6 系列和 OpenRouter 的 GPT-6.3 渠道。其他厂商、SN 库存与默认逻辑树文件保持原样。

## 型号与渠道

- [GPT-6.3 Astra](https://developers.openai.com/api/docs/models/gpt-6.3-astra) 的通用 ID 为 `gpt-6.3-astra`。上下文 1,050,000，输入上限 922,000，输出上限 128,000。沿用 AICC 的上下文和输出两个字段。OpenAI 直连走 Responses，支持文本、图像、PDF、函数调用、结构化输出、搜索、图像生成和计算机操作。固定推理档为 low、medium、high、xhigh、max。当前 Responses 编码器没有原生音频输入、video_read 和持续推理的请求映射，本轮不声明这些能力。
- [OpenRouter 模型](https://openrouter.ai/openai/gpt-6.3-astra) 在[公开清单](https://openrouter.ai/api/v1/models)中使用 `openai/gpt-6.3-astra`。该渠道输出文本，开放 LLM、OCR 和图像描述，价格取自发现结果。带 `:batch` 后缀的渠道由现有发现逻辑过滤。两个渠道均移除温度、top_p、logprobs 和 top_logprobs。
- [Healthcare 配置](https://help.openai.com/en/articles/20001656-healthcare-model-configurations-in-the-openai-api) 的 ID 见 [12 月 11 日 API 变更记录](https://developers.openai.com/api/docs/changelog)。仅当 OpenAI 账户返回 `gpt-6.3-astra-healthcare` 时才有官方库存。独立规格 `llm.gpt-healthcare` 标记为 `direct_only`，只配置文本 LLM 和搜索，推理档用 native。未查到这个专用 ID 的独立上下文和输出上限，`max_context_tokens`、`max_output_tokens` 留空。有明确长度门槛的请求可能被过滤。OpenRouter 清单没有该型号。

## 六个 GPT 目录

[OpenAI 的发布评测](https://openai.com/index/introducing-gpt-6-3-astra/)覆盖日常工作的 medium 档。[分档评测](https://folkbench.com/en/blog/gpt-6-3-astra-reasoning-effort-benchmarks)显示，推理强度对任务耗时和成本的影响因任务而异。降低档位能减少推理开销，单个 token 的单价保持不变。相同输入输出用量下，Astra 的短上下文标准价为 Luna 的 80 倍、Terra 的 8 倍、6.2 Sol 的 4 倍。

| 目录 | 6.3 Astra 推理档 | 用途覆盖 |
| --- | --- | --- |
| `llm.gpt-nano` | low | 兜底 LLM。Astra 不支持 none |
| `llm.gpt-mini` | low | 快速回答、查找、摘要、翻译、视觉。探索指定 medium，写作指定 high |
| `llm.gpt-standard` | medium | 聊天。家族 `llm.gpt-6-3-astra` 直选也用 medium |
| `llm.gpt-pro` | high | 代码。研究指定 xhigh |
| `llm.gpt-codex` | xhigh | 编程备选 |
| `llm.gpt-max` | max | 直接选择规格时使用 max。计划指定 xhigh |

六个绑定的权重均为 1。完整库存下默认选择不变。同一规格的原有候选都不可用时，6.3 可以先于低优先级的其他规格被选中。例如启用兜底且缺少原 nano 模型时，6.3 的 low 档可能先于 mini 层入选，费用按 Astra 计算。执行失败后的重试策略不变。只有 6.3 的库存和全量库存分别由 `astra_6_3_binds_each_gpt_spec_and_keeps_healthcare_direct_only` 和 `the_default_tree_follows_the_essential_model_table` 验证。

## 价格与验证

沿用 OpenAI 全球直连 `https://api.openai.com/v1` 的 token 基准。[标准价表](https://developers.openai.com/api/docs/pricing)按每百万文本 token 计美元，表中依次是输入、输出、缓存命中、30 分钟缓存写入。超过 272,000 输入 token 的整笔请求按长档计费。

| 模型 | 短档 | 长档 |
| --- | --- | --- |
| [6.3 Astra](https://developers.openai.com/api/docs/models/gpt-6.3-astra)、[6.2 Astra](https://developers.openai.com/api/docs/models/gpt-6.2-astra) | 8 / 40 / 0.40 / 10 | 16 / 60 / 0.80 / 20 |
| [6.2 Sol](https://developers.openai.com/api/docs/models/gpt-6.2-sol) | 2 / 10 / 0.10 / 2.50 | 4 / 15 / 0.20 / 5 |
| [6.3 Astra Healthcare](https://developers.openai.com/api/docs/pricing#specialized-models) | 8 / 40 / 0.40 / 10 | 专项表未单列长档，保留单档。促销价至少到 2026-12-31，届时复核 |

12 小时缓存写入、Fast、Batch、区域附加费和工具调用费不在这组比例价内。未改 Provider 价格基准或其复核日。价格样例从 1,597 条增至 1,602 条，新增 OpenAI 两条和 OpenRouter 三个地区各一条。原有条目仅 6.2 Astra 和 Sol 从未知变为基准计价。无缓存且输出 1,000 token 时，6.3 Astra 输入 272,000 与 272,001 token 的测试金额分别为 2.216 与 4.412016 美元。

变更沿用兼容版本 1。测试使用合成库存和编码后的请求，未使用真实账户做付费推理。需要撤销时，在最新源配置上恢复本轮涉及的模型、比例价和渠道规则，重新生成锁文件、验收并签发更高时间戳的快照。
