# AICC Provider 价格从哪里来

本文说明 **Provider 成本价**（模型经某个 Provider 调用时上游实际收多少钱）的来源、算法和维护责任。面向 Zone 内用户扣费的 Credit 价目表是另一套，见文末。

原则只有一条：**宁可没有价格，也不估算**。仓库和预装版本里不再有任何静态价格表；价格只来自 Provider 自己（实时价、实际费用），或官方通过订阅可信地维护的比例价。没有显式集成、或者官方没有机制维护的地方，价格就是 unknown。

## 1. 三个来源

库存构建时，每个模型按下面的顺序取第一个可用的价格（`provider/inventory.rs`），记在库存模型的 `pricing.source` 上：

| 顺序 | 来源 | `source` | 说明 |
| --- | --- | --- | --- |
| 1 | Provider 的实时价 | `discovery` | Provider 在模型列表或价格接口里给的价，例如 OpenRouter 的 `/models`、fal 的 `/v1/models/pricing`、上游 AICC 经 discovery 给的 Credit 价（币种 `credit:<上游主机>`）。实时价总是优先 |
| 2 | 官方比例价 | `provider_basis` | Model Driver 的相对价格 × 这个 Provider 价格项里的基准值（§2）。库存同时记下用到的基准条目 `pricing.basis`（`model_driver`、`group`、`currency`、`value`、`source_url`、`verified_at`） |
| 3 | 没有 | — | `pricing` 为空，`list_providers` 的 `unpriced_models` 列出它们 |

结算另有一条，优先于库存价格：Provider Rules 声明了 Provider 级 `reported_cost {currency, semantics}` 的 Provider（openrouter 为 USD，zone-aicc 为 `credit:{host}`），以它在返回里报的实际费用为准（`execution/mod.rs` 的 `completion_cost`）。`reported_cost` 不是价格，只声明报来的费用是什么币种，照常随 Provider Rules 预装。

价格来源也写进记录里，让人看得出用的是比例价：

- 库存：`pricing.source` 与 `pricing.basis`。
- 用量日志：`finance_snapshot_json` 在 `amount`、`currency` 之外带 `pricing_source`，比例价还带 `pricing_basis`；费用来自 Provider 自报时不带。
- Credit 扣费记录：按“Provider 成本 × `credit_rates`”扣费时，`pricing_json` 的 `provider_pricing` 带同样的来源和基准条目。

路由 trace 里只有预估成本（Provider 的原币种），不带来源。

## 2. 比例价怎么算

比例价由两份配置相乘得到，两份都通过配置订阅更新（[配置订阅 TODO](../../notepads/aicc-config-subscription-todo.md) §7）：

1. **Model Driver 的相对价格**（`models/*.model.json`）：`price_groups` 定义价格组，每组的 1.0 等于基准模型在基准维度上的价格；`relative_pricing` 给精确模型 ID 写相对 1.0 的倍数。只是参考值，单独不产生价格。字段见 [driver_metadata_schema.md](driver_metadata_schema.md#价格组与相对价格2026-11-29)。
2. **Provider 的价格项**（`pricing/<provider_profile_id>.pricing.json`，kind `provider_pricing`）：`pricing_basis` 声明某个 Model Driver 的某个价格组的 1.0 在**哪些官方 URL 上**、各币种下值多少钱。字段见 [provider_profile_schema.md](provider_profile_schema.md#55-价格)。

**价格和 Provider 的 URL 绑定**：同一个 Provider，不同的 URL 价格可能不同（地区站点、套餐端点），代理或自建转发更不能沿用官方价。所以每条基准都写明它适用的官方 URL（`base_urls`），实例的全部端点都在其中才有比例价；同一个 Provider Profile 指向别的地址的实例一律 unknown。发布价格配置时也按 URL 维护：Known Provider 新增或更换了官方地址，要同时在价格项里写上新地址的价格，否则那个地址上没有价格。

算法：渠道价 = 相对倍数 × 基准值；token 维度的相对倍数按每百万 token 计，再除以 1e6 得到 `Pricing` 的每 token 单价；`tiers`、`rules`、`addons` 里的数值按同一倍数缩放，`up_to` 和条件不变。纯函数是 `catalog::pricing_from_relative(relative, value, currency)`，Credit 价目表以后可以用币种 `CREDIT` 调同一个函数（“某价格组的 1.0 = N Credit”）。

只有两边都在才有价格：这个 Provider 的价格项里有条目命中了 `(model_driver, group)` 和实例的 URL，并且该模型在 Model Driver 里有相对价格。例如 OpenRouter 上的 `openai/gpt-6.1-terra`：openai 的 Model Driver 有它的相对价格，但 OpenRouter 没有价格项，所以只用 OpenRouter 的实时价，没有就是 unknown。

一个实例匹配到多个币种（同一条目写了多个币种，或者几条条目各给一个）时，实例必须在 `instance_rules.settlement_currency` 设置结算币种，否则 unknown；设了而基准里没有这个币种，同样 unknown。同一币种由第一条命中的条目决定。

比例价可以和渠道真实价格有出入：某个模型单独打折、峰谷价、同一组内各币种比例不一致，都按这条原则接受误差，不写例外。

## 3. 预装版本没有价格

价格项整类不预装：`build.rs` 只嵌入 `models/`、`providers/`、`known-providers/`，不嵌入 `pricing/`。新装或刚升级、还没拉取过订阅的系统，所有比例价都是 unknown，只有 Provider 自己给的实时价和实际费用；第一次拉取之后才出现比例价。这样装了旧版本也不会立刻用上旧版本里过时的价格。

这会影响按 Provider 成本计费的用户：策略系数不为 0、配了 `credit_rates` 的用户，在第一次拉取之前，靠比例价的模型是“未定价”，逻辑路由不选，直接调用返回 `resource_not_permitted`（`reason: "unpriced"`）。设成免费（系数 0）的 Provider 不受影响。

仓库里的 `driver_metadata/pricing/` 是发布订阅用的源文件；测试用 `catalog::pulled_pricing_files()` 把它们当作已拉取的订阅内容加载。

## 4. 不做汇率转换

Provider 用什么货币，价格和费用就是什么货币，不同币种分开汇总，不互相换算、不互相比较：

- `not_pricier`（“不可用时”换一个不更贵的模型）只比较同一币种；币种不同算“不能证明不更贵”。
- 请求的 `max_estimated_cost` 只和同币种的预估成本比较，币种不同按 `cost_currency_mismatch` 拒绝。
- Known Provider catalog 不再有 `exchange_rates`，写了会被拒绝。

Credit 的 `credit_rates` 是管理员定的结算比例，不是汇率转换，不受影响。

## 5. 维护比例价

写了比例价就要维护。当前有价格项的官方直连 Provider：openai、claude、gemini、deepseek、glm、kimi、minimax、bailian、doubao、doubao-speech、fal、typesafe；它们的比例价由 11-29 删除的静态价格推出，每个基准条目的 `source_url`、`verified_at` 指向当时核对的官方价格表。

| Provider | 官方价格表 |
| --- | --- |
| OpenAI | [API pricing](https://developers.openai.com/api/docs/pricing)、各模型页 |
| Claude | [Models and pricing](https://platform.claude.com/docs/en/about-claude/models/overview) |
| Gemini | [Gemini API pricing](https://ai.google.dev/gemini-api/docs/pricing) |
| DeepSeek | [Models and pricing](https://api-docs.deepseek.com/quick_start/pricing/)（峰谷价不表达，按非高峰价） |
| GLM | [Official pricing](https://docs.bigmodel.cn/cn/guide/start/pricing)（只有中国站 URL 的 CNY 价） |
| Kimi | [Chat pricing](https://platform.kimi.com/docs/pricing/chat)（只有中国站 URL 的 CNY 价） |
| MiniMax | [国内按量价格](https://platform.minimaxi.com/docs/guides/pricing-paygo)（CNY）、[国际按量价格](https://platform.minimax.io/docs/guides/pricing-paygo)（USD） |
| 百炼 | [Model Studio pricing](https://help.aliyun.com/zh/model-studio/model-pricing)（基准只写中国大陆、美国、欧洲、日本、香港 5 个地区的地址；新加坡站 `dashscope-intl` 的价格结构和中国站不成比例，owner 11-29 定暂不出价） |
| 豆包（方舟标准账号） | [Model pricing](https://docs.volcengine.com/docs/ark/model-pricing?lang=zh)；基准条目只写 `https://ark.cn-beijing.volces.com/api/v3`，`/plan/` 端点不在其中所以没有价格 |
| 豆包语音 | [豆包语音计费](https://www.volcengine.com/docs/6561/1359370?lang=zh) |
| fal | 各模型页；fal 的实时价优先 |
| TypeSafe | [Models](https://docs.typesafe.ai/models) |

维护规则：

1. 官方调价时，改价格项里的基准值；同一组内模型之间的比例变了，改 Model Driver 的相对价格。然后发布订阅。
2. 新模型上线：在 Model Driver 写它的相对价格（精确 ID），不需要每个 Provider 各写一遍；没有对应价格项的 Provider 不会因此有价格。
3. 维护不了的 Provider，删掉它的价格项。
4. 第三方渠道（例如豆包上聚合的 DeepSeek、GLM，百炼上的 Kimi、MiniMax）不写比例价，除非维护者核实了它和官方价成比例；永远不自动推断。
5. 只有套餐、按账号议价、或者价格和渠道端点绑定的（豆包 Agent Plan 的抵扣系数）不写。

## 6. Pricing 能表达的口径

`Pricing`（以及去掉币种和来源字段的 `relative_pricing`）能表达：

| 口径 | 字段 |
| --- | --- |
| 按 token | `input_token`、`output_token`、`cache_input_token`、`cache_write_input_token`、`cache_write_1h_input_token`、`audio_*_token`、`image_*_token`、`video_*_token` |
| 按次、张、音视频秒、字符、算力秒、百万像素、参考图 | `unit` + `amount` |
| 在 token 或单位计价之上的附加费 | `addons`（例如 OpenRouter 的按次费是 `request` 附加费） |
| 按用量分档 | `tiers` |
| 按请求参数 | `rules` |
| 峰谷时段 | `time_windows`（只出现在 Provider 实时价里，相对价格不允许） |

缺少某个维度的用量、或用量超出档位时，费用是 unknown，不按 0 算；免费显式写 0。

## 7. Provider 成本价与 Credit 价目表

本文的价格是 Provider 成本，写在 usage 的 `finance_*`，路由的 `max_estimated_cost` 和 `not_pricier` 只看它。面向用户扣费的是 Credit 价目表（[aicc_user_policy.md](aicc_user_policy.md) §3）：管理员按 `model:<model_driver_id>:<origin_model_id>` 或 `exact:<model>@<provider>` 配 Credit 单价，形状与 `Pricing` 相同（币种 `CREDIT`）。两者的联系是管理员可选的 `credit_rates`：价目表里没有条目的模型，按“Provider 成本 × 该币种的 Credit 比例”扣 Credit，比例价的误差也会这样进入用户账单，所以扣费记录钉住了价格来源。Credit 价目表不走订阅，也不写回 Provider 价格。
