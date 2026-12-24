# AICC 作曲用途与智能剪辑配乐 TODO

2026-12-24 · 代码已实施、本机 Zone 已部署，未提交。L1–L6 已勾选。真实 Astra 经 OpenAI 官方 API 作曲并出片成功，经 Codex 账号代理则只交回无声空谱，见 [§5.3](#53-真实-astra-调用12-24)。核对基线为 `9aab92f3b`。首个调用方是[智能视频剪辑 F5](smart-video-editing-todo.md#f5-智能配乐)。

**验收目标**　在没有 `audio.music` 的 Zone，用户允许生成器乐配乐，且有可用的 GPT‑6.3 Astra。用户从台本点一次「生成成片」，得到与画面同步、对白清楚的配乐版 MP4。用户无需选模型、写提示词或手工导入音轨。

## 1. 两种用途，两个交付物

| 用途 | AICC 返回 | 谁产出音频 | 首版边界 |
| --- | --- | --- | --- |
| 新增 `llm.compose`（作曲） | 经 JSON Schema 约束的乐谱文本 | Zone 内的固定渲染器 | 仅标准版 `gpt-6.3-astra`，先做器乐 |
| 保留 `audio.music`（生成音乐） | 音频文件 | 已接入的音乐模型 | 沿用现有 [`gen_music`](../src/tools/buckyos-agent/commands/gen_music.ts) 和 `AudioMusicRequest` |

《沿湖慢车》独立 Demo 用预先写好的 `score.json` 和本地 JS 渲染出 23 秒、48 kHz 双声道 WAV，可分轨试听和导出 MIDI。它验证了从乐谱到音频的环节。**Astra 返回可用乐谱、Zone 权限和计费、剪辑成片仍待联调。** 样例在本机仓库同级目录 `astra-music-demo/`，产品构建和测试不得依赖该目录。

## 2. AICC 增加作曲用途

- [x] **L1 声明用途和唯一候选。** 在[默认逻辑树](../src/frame/aicc/driver_metadata/logical-tree/default.logical-tree.json)的 `tasks` 增加 `llm.compose`，沿用 `api_type=llm`，设置 `usecase=true`、`mount_mode=manual`、`min_line.json_schema=true`、`scheduler_profile=quality_first`。作为可选用途，关闭通用 LLM 兜底和联网搜索。建议在 [OpenAI 目录](../src/frame/aicc/driver_metadata/models/openai.model.json)声明专用规格 `gpt-compose`，只给标准版 Astra 增加对应的 `additional_specs` 绑定。`overlay.logical_tree.llm.children.compose.items` 只引用 `llm.gpt-compose`。通用 `llm.gpt-max` 还会选到其他代际。沿用现有 LLM 操作和价格，保留 Astra 现有用途，勿给它声明 `audio.music`。
- [x] **L2 对所有选路入口执行同一限制。** 以[模型注册表](../src/frame/aicc/src/model/mod.rs)中规格成员的规范身份和结构化输出能力判断资格。首版只接受 `model_driver_id=openai` 且 `origin_model_id=gpt-6.3-astra` 的合格实例。由模型目录声明成员，通用路由按规格校验。渠道前缀、实例名、推理档位不作为型号判断依据。检查[用途设置和预览](../src/frame/aicc/src/service/inference/usecases.rs)、[指定模型](../src/frame/aicc/src/routing/mod.rs)和[默认路由与故障切换](../src/frame/aicc/src/routing/usecase.rs)，包括 Zone、用户、App 和会话策略组。仅检查 JSON 能力会放进其他 LLM。禁止用旧版、Healthcare、未知别名或 `llm.fallback` 代替。无候选时显示未覆盖，保留权限、余额或本地限制的实际错误。
- [x] **L3 在 AI 中心区分「作曲」和「生成音乐」。** 更新[用途和候选筛选](../src/frame/desktop/src/app/ai-center/datamodel/usecases.ts)、[文案](../src/frame/desktop/src/i18n/ai-center-usecases.ts)和模拟数据。加入 `USECASES`，不加入专供兜底的 `LLM_USECASES`。选择器只列服务端允许的模型，说明作曲返回乐谱、在 Zone 内合成。核对 `buckyos ai routing`、`route.resolve` 与实际调用一致。同步元数据锁、逻辑树快照和受影响的验收基线，检查订阅更新时模型目录与逻辑树能一起生效。

## 3. 从作曲请求到可复用的音轨

- [x] **L4 约定乐谱输入输出。** 参照 [`askVision`](../src/tools/buckyos-agent/lib/video_edit/connect.ts) 的结构化请求，用实际调用身份预检 `api_type=llm`、`logical_model=llm.compose`。出片时用 `helperLlmChat` 传严格 JSON Schema、`no_fallback=true`、项目实际的 `local_only` 和幂等键。输入为冻结的配乐要求，包括目标毫秒数、情绪、配器偏好、速度、相对音轨起点的转折和留白区间。只发必要的抽象描述，去掉家庭原片、原声、姓名、对白正文和私有地址。响应是数据，记录实际模型、任务 ID、用量和费用。
- [x] **L5 定义并校验可渲染的乐谱。** 首版乐谱带版本、速度、拍号、分轨乐器、音符起点、时值、音高和力度。明确节拍到采样点的换算，目标时长由调用方给定。把 Demo 中写死的鼓点、伴奏和收尾改成随乐谱变化的事件，不把每部影片套成同一首 23 秒的曲子。校验结构、乐器范围、有限数值、事件数量、复音数、时间边界和资源上限。拒绝可执行代码、外部文件引用和超限输入，错误指出轨道与位置。
- [x] **L6 在本地渲染并交付。** 优先把可复用的纯计算部分移到 [Agent 工具](../src/tools/buckyos-agent/lib/)中，在 Deno 环境离线运行。只执行随版本分发的渲染器。输出 48 kHz 双声道 PCM WAV，核对目标采样帧数、完整解码、非预期静音和削波。分轨预听和 MIDI 导出可后续补。保存乐谱和 WAV 两个独立资产，返回实测时长和音频对象给 F5。相同乐谱、渲染器版本和种子在同一环境下可复现，渲染失败只重跑本地步骤。

## 4. 完成证据

| 检查 | 通过条件 |
| --- | --- |
| [目录和用途测试](../src/frame/aicc/src/service/logical_tree_tests.rs)、[AI 中心测试](../src/frame/desktop/tests/datamodel/aicc-usecases.test.ts) | 有标准 Astra 时只命中它。仅有旧版、Healthcare 或其他支持 JSON 的模型时均未覆盖。测试错误的指定模型、启用兜底、服务商故障和仅本地策略。原有用途候选保持不变 |
| 离线渲染 | 仓库内自带可公开的测试数据。23 秒恰好 1,104,000 帧，另测非整秒长度、不同编曲、错误乐谱、过长乐谱和重试。相同输入可复现，不同输入能改变音乐 |
| 真实 Zone | 运行 [V13a–c](smart-video-editing-todo.md#71-验收矩阵)。分别记录模型调用、乐谱校验、本地渲染和混音的耗时及结果。留一份有授权的可试听成片，核对音乐进入、对白让位和片尾收束。模拟结果与真实 Astra 调用分开记录 |

实施时从仓库根目录运行 `cargo test --manifest-path src/Cargo.toml -p aicc --lib`，复跑剪辑文档 §7.2 的时间线、Agent 和桌面用例。同步 [`video_edit`](../src/apps/jarvis_agent/agent/cmd_skills/video_edit/SKILL.md) 与 [`aigc_audio`](../src/apps/jarvis_agent/agent/cmd_skills/aigc_audio/SKILL.md) 手册，写明两种用途的交付物及各自的失败处理。

## 5. 实施记录

三类证据分开写。**模拟**：模型和 Agent 由测试代替。**真实 Zone**：本机 Zone 上的真实 Agent、Workflow 和手机尺寸的 Chromium，**乐谱由测试写好放进去，没有调用 Astra**。**真实 Astra**：见 §5.3。

### 5.1 还没有的证据

| 项 | 差什么 |
| --- | --- |
| V13a 的整段 23 秒 | 真实 Astra 只写过 13 秒的配乐，因为台本让音乐从第 10 秒进入。23 秒的 WAV 是用测试乐谱渲染的 |
| V13b 仅有 `audio.music`、V13c 生成中断 | 只有模拟证据。本机 Zone 没有可用的音乐模型 |
| 对白是否听得清 | 只量过电平，没有真人试听。本机 Zone 没有 `audio.asr`，Agent 不知道哪里有人说话 |

### 5.2 逐项记录

| 任务 | 落点 | 证据 | 设计决定 |
| --- | --- | --- | --- |
| L1 | 默认逻辑树 `tasks.llm.compose`、规格 `gpt-compose`、OpenAI 目录的 `additional_specs`、`feed.lock.json` | 模拟：`cargo test -p aicc --lib` 1124 过，`feed_compat_gate` 4 过，`config_feed` 61 过 | 新目录和新逻辑树要一起到位，少一个就是未覆盖，见 `composing_needs_the_model_driver_and_the_tree_of_the_same_release` |
| L2 | `ModelRegistry::admits`，由路由、用途设置和指定模型共用 | 模拟：`composing_is_served_only_by_the_model_metadata_lists_for_it`，含开着兜底的其他 LLM、换渠道名、错误的指定模型。真实 Zone：无候选时返回 `no_candidate_model` | 没有标 `fallback_llm` 的 LLM 用途只认规格里列出的型号，不合格的记为 `not_a_usecase_model` |
| L3 | AI 中心用途、文案（9 种语言）、模拟数据、`test/aicc_test/acceptance` 基线 | 模拟：数据模型 11 过，浏览器 10 过，验收基线 176 过 | — |
| L4 | `lib/music/compose.ts`、`connect.ts` 的 `composeScore` | 模拟：`an order for a score is one order, whatever happens to its answers`、`a request for music carries nothing that was said in the footage`、`the ways to music are asked of the routes, under the limits of the request` | 结果未知时查原任务，不另发付费请求 |
| L5 | `lib/music/score.ts` | 离线：`what is wrong with a score is said with its part and note`、`the schema the model answers in is strict all the way down` | 首版乐器是钢琴、吉他、弦乐、贝斯、鼓，最长 5 分钟 |
| L6 | `lib/music/render.ts` | 离线：9 个用例全过，含 23 秒恰好 1,104,000 帧、非整秒、可复现、最长乐谱一分钟内渲染完。真实 Zone：三次渲染 408、642、441 ms，其中一份 23 秒的 WAV 核对为 1,104,000 帧 | 没有新增依赖。分轨预听和 MIDI 没做 |

剪辑侧的改动、V13a–c 的结果和耗时写在[剪辑 TODO §9](smart-video-editing-todo.md#9-实施记录)。

### 5.3 真实 Astra 调用（12-24）

**经 OpenAI 官方 API：成功。** 用 owner 给的测试密钥加了 Provider `openai-test`，跑完已停用。其他文字用途临时固定在 DeepSeek，跑完已清除，密钥只用在这一次作曲上。

| 步骤 | 结果 |
| --- | --- |
| 作曲 | `gpt-6.3-astra:reasoning-high@openai-test`，任务 `t-d90ffeb3e8624d42bb527575b379721b`，1 次，53.7 秒，输入 815、输出 1972 token，0.0854 美元 |
| 乐谱 | 校验 63 ms 通过。60 bpm，钢琴 23 个音、吉他 28 个音，要求第 8 秒最强、第 10 秒开始收束，力度曲线照做 |
| 渲染 | 411 ms，13 秒，624,000 帧 |
| 混音成片 | 10.8 秒，点出片到完成 109 秒。23 秒 1080p，可完整解码，画面生成和 `audio.music` 均为 0 次 |
| 电平 | 第 10 秒前与无配乐版相同。配乐期间原声平均 −18.4 dBFS，配乐 −38.6，末尾 3 秒渐弱 |
| 首镜短 0.5 秒后再出片 | 25 秒，同一份乐谱和 WAV，没有再作曲或渲染 |

没有真人试听。台本是之前由 Astra 经 `codex-proxy` 写好的，写台本时作曲 0 次。

**经 Codex 账号代理：交回空谱。**

owner 同意后临时启用 `codex-proxy`（CLIProxyAPI，把 Codex 账号转成 API），跑完已停用，用途设置核对过与启用前一致。

| 步骤 | 结果 |
| --- | --- |
| 选路 | `llm.compose` 命中 `gpt-6.3-astra:reasoning-high@codex-proxy`，`audio.music` 仍未覆盖 |
| 写台本 | Astra 写的台本自动安排了 13 秒配乐，`vs-made` 为空，作曲 0 次 |
| 作曲 | 出片时调用 1 次，9.0 秒，输入 1111、输出 202 token，任务 `t-26992f762e1344278a48532bb6f48898`。响应符合 JSON Schema |
| 校验 | 不通过。乐谱是无声的：`dynamics` 全程为 0，只有一个时值 0、力度 1 的音 |
| 成片 | 照常交付，保留原声，警告 `bad_score`，没有重发付费请求 |

**这条通道不肯写新音乐。** Astra 当 Agent 时两次以「没有 Sound 插件」为由拒绝，主会话的原话是「遵守系统音频规则：仅 Sound 插件可生成新音乐，缺少时省略」。我们的请求、手册和代理程序里都没有这条规则，它最早出现在经代理返回的输出里，所以推断来自 Codex 账号一侧。没有改写提示词去绕过它。同一份作曲要求经官方 API 就能正常作曲。

这次运行查出并修好的问题：

- `video_edit take` 对出片请求没有读出片清单里的授权，一律说「不许生成配乐」，「仅本地」也没有告诉 Agent。现在按清单说明，并补了测试。以前的测试直接 `film`，没有先 `take`，所以漏掉了。
- 主会话派活时自己加了「禁止生成音乐」，工作会话又写脚本替换了命令内部的作曲函数。派活消息和手册现在写明：以 `take` 为准，不加限制，只运行命令本身。
