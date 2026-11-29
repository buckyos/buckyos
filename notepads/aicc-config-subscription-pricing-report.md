# AICC 配置订阅 A6–A8：比例价差异报告

2026-11-29。对应 [配置订阅 TODO](aicc-config-subscription-todo.md) §7.5 的验收：删除 334 条静态价格、改写成 Model Driver 相对价格 + `pricing/*.pricing.json` 价格项之后，逐模型比较价格。

## 怎么比的

- **迁移前**：HEAD 的行为（静态 `model_pricing`），在改代码之前导出。
- **迁移后**：把 `driver_metadata/pricing/*.pricing.json` 当作已拉取的订阅内容加载（`catalog::pulled_catalog()`）。
- 范围：每个内置 Provider 的样例模型（与 inventory 快照相同的样例），并且对有地区的 Provider 逐个地区（`AICC_INVENTORY_PRICING_DUMP`，`provider/builtin/inventory_snapshot_tests.rs`）；共 1527 行（Provider × 地区 × 模型），其中迁移前或迁移后有价格的 466 行。
- 只比价格字段：数值字段的相对误差，`source_url`、`verified_at`、`ratio_exception` 不比；`time_windows` 单独标出。“不变”指所有数值字段相对误差 ≤ 1e-9（比例写成 12 位有效数字，回算误差在 1e-12 量级）。
- 比例价的推导：每个 Model Driver 按计费单位分组（`token` 一组，按单位计价的按单位名各一组）；每组挑一个基准模型，基准维度为 1.0；其余模型 = 静态价 ÷ 基准值。有多个地区或币种时，以模型多的那个为主推出比例，其余地区的基准值取基准模型在该地区的静态价。推导脚本不进仓库，结果就是现在的 JSON。

> **11-29 owner 决定**：百炼新加坡站的基准条目先删除（[TODO](aicc-config-subscription-todo.md) §16.3）。下表里百炼新加坡站的 27 行（“不变”的 3 行 + “有误差”的 24 行）现在都是 unknown；9 个新有价的模型保留。另外价格已按 Provider URL 绑定（TODO P12），本报告的样例实例都用官方地址，结论不受影响。

## 总览

| 结果 | 行数 | 说明 |
| --- | --- | --- |
| 不变 | 311 | openai 31、claude 15、gemini 33、glm(china) 46、kimi(china) 6、fal 4、typesafe 1、doubao-speech 3、doubao 20、minimax 14、bailian 中国站及其它地区 135、新加坡 3 |
| 有误差 | 32 | 百炼新加坡 24、DeepSeek 6（峰谷价丢弃）、MiniMax 国际站 2 |
| 有价 → unknown | 110 | 全部是第三方渠道：百炼上的 DeepSeek / GLM / Kimi / MiniMax（17 个 × 6 个地区）、方舟上的 DeepSeek / GLM（8 个） |
| unknown → 有价 | 13 | 9 个模型（百炼的别名按 6 个地区计），比例价机制带来的新价格，见下文，**请 owner 过目** |

预装（还没拉取过订阅）时，上面迁移前有静态价的 453 行全部变成 unknown（迁移前没有任何 discovery 价出现在样例里），见末节。

## 有误差的模型

| Provider / 地区 | 模型 | 最大字段误差 | 典型用量误差¹ | 原因 |
| --- | --- | --- | --- | --- |
| deepseek | deepseek-v4-pro、deepseek-v4.1-flash、deepseek-v4.1-flash-economy（及别名 deepseek-flash、deepseek-v4-flash、deepseek-v4-flash-vision-exp） | 0 | 0 | 峰谷价丢弃：只保留非高峰价，高峰时段（工作日 01–04、06–10 UTC，或 09–12、14–18 UTC+8）原价是 2 倍，按比例价少算一半 |
| minimax / global | MiniMax-M3 | 5.0% | +5.0% | 国际站 USD 与国内站 CNY 的比值不同（M3.1-Flash 6.67 倍，M3 7.0 倍），比例取国内站 |
| minimax / global | speech-2.8-turbo | 4.8% | −4.8% | 同上（hd 3.5 倍，turbo 3.33 倍） |
| bailian / ap-southeast-1 | qwen3.5-122b-a10b、qwen3.5-27b、qwen3.5-35b-a3b、qwen3.5-397b-a17b、qwen3.5-flash | 结构不同 | −51% ～ −73% | 新加坡站原价不分档，中国站分档；比例价沿用中国站的阶梯 |
| bailian / ap-southeast-1 | qwen3.5-plus | 66.0% | −66.0% | 新加坡站两档、中国站三档 |
| bailian / ap-southeast-1 | qwen3.6-plus、qwen3.7-flash、qwen3.7-plus | 11% ～ 33% | −29% ～ +24% | 档位一致，比值不同；新加坡站原价没有缓存读价，比例价多出缓存读价 |
| bailian / ap-southeast-1 | qwen3.7-max（含 3 个日期快照） | 24.9% | +24.9% | 两站比值不同 |
| bailian / ap-southeast-1 | qwen3.6-35b-a3b、qwen3.6-flash | 20.0% | −20.0% | 同上 |
| bailian / ap-southeast-1 | qwen4-max | 14.2% | +14.2% | 同上 |
| bailian / ap-southeast-1 | qwen3.8-27b、qwen3.8-flash、qwen3.8-omni-flash、qwen3.8-2.4t-a95b | 0% ～ 31.5% | −5.9% ～ +7.7% | 同上；新加坡站原价部分没有缓存读价 |
| bailian / ap-southeast-1 | wan3.0-video | 22.3% | +22.3% | 新加坡站基准取 wan2.6-t2v，wan3.0 在两站的比值不同 |
| bailian / ap-southeast-1 | qwen-image-3.0-pro | 16.6% | −16.6% | 新加坡站基准取 wanx2.1-t2i-turbo（该模型原来在新加坡也是中国站价） |

¹ 典型用量：1 万输入 + 1 千输出 + 1 万缓存读 token 按第一档算，或一个计费单位。

**百炼新加坡站的误差是这次最大的问题。** 原因有两个：新加坡站的静态价是中文文档里按汇率折成人民币的国际站价，结构（是否分档、有没有缓存价）和中国站不一样；比例价每个模型只有一份，只能沿用中国站的结构。按 P8 我照原样写了新加坡的基准条目（`match: {"region": "ap-southeast-1"}`）。另一个做法是不写新加坡的基准，新加坡站的 27 个 Qwen 模型变成 unknown。请 owner 定。

## 有价 → unknown

全部是第三方渠道，按 §7.5 不写比例价：

| Provider | 地区 | 模型（provider model id） |
| --- | --- | --- |
| bailian | 全部 6 个地区 | `vanchin/deepseek-v4-pro`、`vanchin/deepseek-v4-pro-0813`、`vanchin/deepseek-v4.1-flash`；`ZHIPU/GLM-5`、`ZHIPU/GLM-5.1`、`ZHIPU/GLM-5.2`、`ZHIPU/GLM-5.3`、`ZHIPU/GLM-5.3-Flash`；`kimi/kimi-k2.6`、`kimi/kimi-k2.7-code`、`kimi/kimi-k2.7-code-highspeed`、`kimi/kimi-k2.8-preview`、`kimi/kimi-k3`；`MiniMax/MiniMax-M2.1`、`MiniMax/MiniMax-M2.5`、`MiniMax/MiniMax-M2.7`、`MiniMax/MiniMax-M3` |
| doubao | cn-beijing | `deepseek-v4-1-flash-260910`、`deepseek-v4-1-flash-261017`、`deepseek-v4-1-flash-economy-261017`、`deepseek-v4-flash-ga-260731`、`deepseek-v4-pro-260425`、`deepseek-v4-pro-ga-260813`、`glm-5-2-260617`、`glm-5-3-flash-260828` |

没有出现“没有官方价格表”而丢价的官方直连模型：12 家官方直连 Provider 都写了价格项。原来就没有静态价的仍然没有：豆包 Agent Plan（套餐抵扣）、GLM / Kimi 国际站（只有国内 CNY 价）、MiniMax 国际站的视频和语音识别（只有国内价）。

## unknown → 有价（请 owner 过目）

比例价按原始模型（Model Driver 的模型）给价，不再按 Provider 的模型 ID；同一组的比例对所有地区、币种都一样。因此下面这些原来没有价格，现在有了：

| Provider / 地区 | 模型 | 来源 |
| --- | --- | --- |
| doubao / cn-beijing | `doubao-seed-2.1-pro`、`doubao-seed-2.1-lite`、`doubao-seed-2.0-mini`、`doubao-seedream-4.0` | 不带日期的 ID，和带日期的快照是同一个原始模型；原来静态价只写了带日期的 ID |
| bailian / 6 个地区 | `cmaas-qwen3.8-flash` | 映射到 `qwen3.8-flash` 的别名 |
| minimax / china | `speech-2.6-hd`、`speech-2.6-turbo` | 原来只有国际站 USD 价；比例取自国际站，国内基准值取 speech-2.8-hd 的 CNY 价（推出 0.00035 / 0.00021 CNY 每字符） |
| minimax / global | `image-01-live` | 原来只有国内 CNY 价；比例取自国内站（与 image-01 相同），国际基准值取 image-01 的 USD 价 |

前两类是同一模型的别名，我认为合理。后两类是用另一地区的比例推出的价格，属于 §1.3 “不从相近模型或别的渠道推一个出来”的边界：如果 owner 认为不该出价，做法是把这几个模型放进只在一个地区有基准的价格组（例如 MiniMax 的 `speech-2.6` 单独一组、只写国际站基准）。

## 预装（第一次拉取之前）没有价格的模型

价格项不预装，所以第一次拉取订阅之前，下面这些原来靠静态价的模型全部是 unknown（`ratio_prices_need_the_pulled_price_items` 测试验证了预装状态下没有任何比例价）。按 Provider 成本计费、系数不为 0 的用户，这段时间用不了它们（`resource_not_permitted` / `unpriced`），设成免费的 Provider 不受影响：

| Provider | 地区 | 原来有静态价的样例模型数 |
| --- | --- | --- |
| openai | — | 31 |
| claude | — | 15 |
| gemini | — | 33 |
| deepseek | — | 6 |
| glm | china | 46 |
| kimi | china | 6 |
| minimax | china / global | 9 / 7 |
| bailian | 每个地区 | 44（其中 17 个第三方渠道拉取之后也没有） |
| doubao | cn-beijing | 28（其中 8 个第三方渠道拉取之后也没有） |
| doubao-speech | — | 3 |
| fal | — | 4（fal 的实时价接口可用时有实时价） |
| typesafe | — | 1 |

合计 453 行（百炼按 6 个地区重复计）。OpenRouter、SN、上游 AICC 本来就只用 Provider 自己给的价格，不受影响。

## inventory 快照 golden 的变化

`provider/builtin/inventory_snapshots.golden` 的快照现在在“已拉取”状态下生成。745 个条目里 178 个变化，变化的字段**只有 `pricing`**（逐条比较 dump 确认，其它字段零变化）：

| Provider | 有价 → 比例价 | 有价 → 无 | 无 → 比例价 |
| --- | --- | --- | --- |
| openai | 31 | | |
| claude | 15 | | |
| gemini | 33 | | |
| deepseek | 6 | | |
| doubao | 20 | 8 | 4 |
| doubao-speech | 3 | | |
| fal | 4 | | |
| typesafe | 1 | | |
| minimax（global） | 7 | | 1 |
| bailian（cn-beijing） | 27 | 17 | 1 |

“有价 → 比例价”的条目里，`pricing.source` 由 `provider_rules` 变为 `provider_basis`，新增 `pricing.basis`，`pricing.value` 的 `source_url` / `verified_at` 换成基准条目的，数值与上表一致（DeepSeek 去掉了 `time_windows`，MiniMax 国际站两个模型有误差）。配置订阅 A5 带来的 `model_catalog_revision`、`provider_rules_revision` 和 catalog-only 发现修订号的变化不在快照条目里，这次 golden 没有因 A5 改动。
