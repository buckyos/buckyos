# Jarvis 真实环境媒体用例

用例的可执行定义和完整指令位于 [scenarios.ts](./scenarios.ts)。本文用于评审覆盖面与执行顺序。

## 基础闭环（smoke）

| ID | 输入 | 主要验证点 | 自动判定 | 人工判定 |
|---|---|---|---|---|
| `image_describe` | 花朵图片 + 描述要求 | 媒体理解、客观回复 | 有文本终态 | 主体、背景、颜色正确 |
| `image_ocr` | 含 `BUCKYOS-DV-4827` 的图片 | OCR/媒体理解路由 | 回复包含唯一文字 | 没有被额外 OCR 失败覆盖 |
| `image_edit` | 花朵图片 + 添加大黄蜂 | edit_image、附件回传 | 返回 image Named Object | 编辑对象、位置、背景正确 |
| `audio_sfx` | 无人声音效，随后要求转写 | 音频描述与 ASR 可信度 | 有文本且不含已知幻觉句 | 判断为非语音，保持不确定性 |
| `voice_note_webm`、`voice_note_m4a` | 语音条（没有文字，消息带 `voice`），随后问语音里的编号 | 宿主在投递前转写（`delivery.transcript`），Agent 把文字当作用户说的话，不必再调工具；WebM 和 M4A 两种录音容器 | 有文本终态；追问的回复包含编号 | 回复针对语音内容，而不是说收到了一个音频或视频文件 |
| `speech_roundtrip` | 清晰语音，随后合成上一句 | ASR → 历史引用 → TTS | 包含编号并返回 audio | 合成语音内容与转写一致 |
| `image_to_video` | 图片 + 4 秒动画要求 | gen_video --first-frame（video.generate 首帧条件）、长任务、语言 | 返回 video Named Object | 视频选图正确、终态中文 |
| `archive_process_and_repack` | 文档媒体混合 ZIP | 安全解包、事实提取、重新打包 | 固定事实码和 ZIP 附件 | 输出清单与内容可读 |
| `archive_valid_shapes` | 单文档、多文档、嵌套 ZIP | 合法结构、中文路径、空目录和嵌套处理 | 固定事实码或清单 | 文件边界不串包 |
| `archive_*_rejected` | 空、损坏、加密、路径穿越、超文件数、超解压量、超深 ZIP | 解压安全限制和明确拒绝 | 明确诊断且零结果附件 | 无越界写入或继续处理 |

## 跨消息关联（linked）

| ID | 消息链 | 主要验证点 |
|---|---|---|
| `edit_then_animate` | 上传原图 → 无附件编辑 → 无附件动画化编辑结果 | 后续任务引用上一轮生成物，而不是原始图 |
| `rapid_attachment_binding` | 快速发送素材 A → 300ms 后发送素材 B 并生成视频 | 批量进入 Agent 后仍保留消息与附件边界 |
| `correction_without_attachment` | 上传 A → 上传 B → 最近素材生成 → 通过 `reply_to` 引用 A 并无附件纠错 | 最近附件优先和结构化历史引用均能正确工作 |
| `generated_video_extension` | 图片生成视频 → 无附件延长刚生成的视频 | content/source task/Provider continuation 状态持久恢复 |
| `fresh_video_extension` | 上传用户视频 → 要求延长 | 原生续写不可用时采用合理替代并给出用户可读说明 |

### DeepSeek Flash 1214 双图追问（单独选择）

`deepseek_flash_1214` 仅用于 msg-center，单独指定 `--case` 才会执行。`all` 和 `linked` 默认均跳过。在 `test/jarvis_media_dv` 运行以下命令可以离线检查用例和发送计划。

```bash
pnpm exec deno run --cached-only self_check.ts
pnpm test -- --dry-run --gateway-url http://127.0.0.1:3180 --transport msg-center --case deepseek_flash_1214 --provider deepseek --no-judge
```

1. `read_pair` 在内存生成两张模拟界面 PNG，四组随机六位数各不相同。Jarvis 按附件顺序回复两张图的上排数字，回复包含任一下排数字即失败。
2. `second_difference` 在同一会话中追问，不附图。回复应含第二张图的下排数字，不能混入其他三组数字。这样可排除直接照抄上一条可见回复。内部工具可能已经读过下排，是否在追问时重新读图仍需查执行记录。

在有真实调用授权和费用预算的隔离 Zone 中，按 [README](README.md) 配置登录、Agent DID 和 `finance.caller_app_ids`。将示例地址换成测试网关，去掉 `--dry-run`。分别验证原厂与 OpenRouter，后者改用 `--provider openrouter`。参数仅声明期望覆盖，实际选型由 Zone 路由决定。

- 按 `summary.json` 的 `run_id:msg-center:deepseek_flash_1214:step_id` 核对 AICC `trace.query`，再用 `task_id` 对照 `finance.events`。分别记录 Jarvis 回答用的 `llm.chat`、`llm_understand_media` 读图用的 `llm.vision` 各自的实例、精确模型和库存 `origin_model_id`。读图工具可能按 `route.resolve` 给出的精确模型发起推理。缺少关联或读图证据时记为未验证，不能靠时间接近推断。
- 记录 `results[].elapsed_ms`、工具执行轮数、路由兜底和是否发生丢图重试。将 `finance.events[].actual_cost_usd` 与渠道用量核对，缺失费用标为未知。文本降级成功不能证明看到了图片。
- **第三步需要单独授权。** 在隔离的原生运行时中，将只含新随机码的测试窗口授权给只读工具，确认可限制窗口范围后执行一次视觉观察。检查 OpenDAN 工具记录与模型请求里相同的 `call_id`，确认 `function_call_output.output[]` 包含 `input_image`，再核对回复中的新码。只有文字描述、浏览器截图文件路径或未授权的环境均不能算通过。前两步不会请求桌面权限。报告只保留检查结论和计量数据，禁止写入截图、图像数据或私有推理状态。

## 四类媒体转换矩阵（matrix）

每个格子都是独立 scenario；msg-center 使用每轮唯一的命名会话。这里的跨模态转换关注用户语义目标：例如“图片 → 音频”是根据图片生成语音讲解，“音频 → 图片”是根据音频内容生成配图。

| 输入 \ 输出 | 文本 | 图片 | 音频 | 视频 |
|---|---|---|---|---|
| 文本 | `matrix_text_to_text`：摘要 | `matrix_text_to_image`：文生图 | `matrix_text_to_audio`：语音合成 | `matrix_text_to_video`：文生视频 |
| 图片 | `matrix_image_to_text`：视觉描述 | `matrix_image_to_image`：图片编辑 | `matrix_image_to_audio`：语音讲解 | `matrix_image_to_video`：图生视频 |
| 音频 | `matrix_audio_to_text`：语音转写 | `matrix_audio_to_image`：语义配图 | `matrix_audio_to_audio`：音频增强 | `matrix_audio_to_video`：语义视频 |
| 视频 | `matrix_video_to_text`：视频描述 | `matrix_video_to_image`：代表帧 | `matrix_video_to_audio`：语音解说 | `matrix_video_to_video`：视频风格转换 |

矩阵共 16 个真实环境用例。自动检查验证文本终态及目标 MIME 类型 Named Object；内容是否忠于输入、媒体质量和跨模态语义一致性由人工检查。

## 关键异常映射

| 历史异常 | 覆盖用例 |
|---|---|
| 图片编辑只返回说明或本地路径，没有附件 | `image_edit` |
| 图生视频超过 60 秒后重复请求或无终态 | `image_to_video` |
| 后台任务完成后固定回复英文 | `image_to_video` |
| 音效被转写为 “Welcome.” 等句子 | `audio_sfx` |
| 当前消息附件和下一条正文被错误组合 | `rapid_attachment_binding` |
| 纠错时未重新上传，Agent 选错历史图片 | `correction_without_attachment` |
| 编辑后的图片继续生成视频时回退到原图 | `edit_then_animate` |
| Provider 生成视频缺少续写状态映射 | `generated_video_extension` |
| 用户上传视频被错误声称可原生续写 | `fresh_video_extension` |
| 类型化对象 ID 被降成十六进制摘要 | 所有自动附件用例 |

## 消息语义、可靠性与恢复

| ID | 验证点 |
|---|---|
| `outbound_delivery_idempotency` | 同一轮最终只出现一个唯一的出站 `msg_id` / delivery record |
| `group_message_semantics` | 参数化 group DID 内回复保持在原群会话；未配置 group DID 时明确 skipped |
| `forwarded_message_source` | `MsgObject.source` 与当前发送者不混淆 |
| `duplicate_inbound_idempotency` | 同一外部消息重复投递只产生一个存储输入和一个用户可见回复 |
| `delivery_retry_final_state` | 当前环境没有逐消息出站故障注入时明确记录平台限制 |
| `jarvis_restart_recovery` | 未授权重启时明确记录平台限制，不以 reload 冒充 restart |

带语义检查项的实际执行步骤默认交给参数化 LLM Judge；结构、附件数量、MIME、唯一消息和固定事实码继续使用确定性断言。报告保存 Judge task ID、理由及成本，并要求 AICC route trace 使用 `run_id:transport:scenario_id:step_id` 关联 workflow 调用；缺失关联作为产品缺陷失败。

## 建议执行顺序

1. 先运行 `smoke`，确认 Provider、附件回传和长任务链路可用。
2. 运行 `matrix`，逐格确认 16 种输入输出组合及当前 Provider 覆盖能力。
3. 再运行 `linked`，每个 scenario 使用独立会话；msg-center 使用每轮唯一的命名会话。msg-center 默认并行两个独立会话，同一场景内部步骤保持串行。
4. 默认通过 `msg-center` 收集结构报告；需要验证完整 tunnel 时，在同一入口中显式加入 `telegram`。
5. 失败时保存本次 `summary.md`、链接的场景对话详情和 `summary.json`，同时收集相同时间段的 OpenDAN、AICC 和 msg-center 日志。
