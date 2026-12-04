# AICC `audio.tts` 本地个人音色接口升级 TODO

2026-11-30 · 已实施，未提交（实施记录见文末）

> **第二期（2026-12-03，`local-model-phase2-todo.md` §4.4、§4.12.4）**：本地个人音色改成跑在 llama.cpp 上的 Qwen3-TTS 模型 App（`qwen3-tts-12hz-{0.6b,1.7b}-base@local`，协议客户端 `llama-server-tts`），由系统部署，不再要下文的 Python 后端。这条路径上**音色由 AICC 保存**：`audio.voice.create` 收 WAV 或 MP3（不超过 30 秒）和逐字稿，原样保存到删除为止，不在设备上注册；每次合成把录音（base64）和逐字稿作为 `speaker_ref_b64`、`speaker_ref_text` 发给本地模型，删除时只删 AICC 的记录。路由钉死到注册时的模型、只走本地、不换备选，这些不变。用户自己添加的 vLLM-Omni 设备照旧走下文的设备侧注册。入口：Desktop 个人资料页“AI 素材 → 我的声音”，`buckyos-agent voice list|create|delete`。下文“没做 / 待 owner”的打包一项因此不再需要；价格一项仍待定。

用户在自己的设备上朗读一次指定短文。以后每次剪生活视频，剪辑工作流只需提交新旁白稿、目标语言和个人音色引用。首版覆盖英语和日语，录音、可复刻声音的特征和提交给 TTS 的旁白稿均在用户选定的设备上处理。

## 接口草案

| 操作 | 建议契约 |
| --- | --- |
| 注册个人音色（拟名 `audio.voice.create`） | 接收 `reference_audio: ResourceRef` 和 `reference_text: string`。后者是参考录音的逐字稿，可直接采用用户朗读的短文。首版读取指定设备上调用者有权使用的音频对象。成功后返回可跨会话复用的 `voice_ref`。 |
| 合成旁白（扩展 `audio.tts`） | 给现有 `VoiceSpec` 增加可选字段 `voice_ref`，值为 AICC 签发的不透明引用。顶层 `text` 是新旁白。未指定引用时沿用已有音色选择，输出继续使用现有的音频 `ResourceRef`。 |
| 删除个人音色（拟名 `audio.voice.delete`） | 所有者按 `voice_ref` 删除音色。撤销引用，清除注册产生的特征和录音副本，保留用户自行持有的源文件。 |

以下是拟议的合成请求示例，省略现有模型选择字段。

```json
{
  "text": "ろうそくを吹き消すと、みんなが拍手しました。",
  "voice": {
    "voice_ref": "vref_example",
    "language": "ja-JP"
  },
  "output": { "media_type": "audio/wav" }
}
```

首版优先实现可复用音色。用户可以用刚注册的音色合成一句来试听。待产品需要“仅凭本次参考录音合成”时，再扩展按次传入参考音频和逐字稿的形式。两种形式已有同一 API 并存的先例。[Fish Audio 官方接口对照](https://docs.fish.audio/developer-guide/sdk-guide/cookbook/oneshot-vs-persistent-cloning)

## 实施任务

- [x] **对齐公开协议和调用入口。** 以 Rust `VoiceSpec` 为准更新请求类型、契约样例和 Web SDK。当前同级 `buckyos-websdk/src/aicc_client.ts` 声明了服务端拒绝的 `voice_id`，还声明了 `speaker_similarity_required`，并缺少 Rust 已有的 `instructions`。一并对齐，继续拒绝供应商原生 ID。为 `text_to_speech` 增加 `--voice-ref`，同步 API 文档、CLI 帮助和 `aigc_audio` 手册。[Rust 接口](../src/kernel/buckyos-api/src/aicc_client.rs) · [音频 API 设计](../doc/aicc/aicc_api设计.md) · [CLI](../src/tools/buckyos-agent/commands/text_to_speech.ts) · [音频手册](../src/apps/jarvis_agent/agent/cmd_skills/aigc_audio/SKILL.md)
- [x] **实现音色注册、复用和删除。** 由服务端将引用绑定到所有者、获准执行的设备和模型版本。先校验调用身份和源音频读取权限，再在该设备提取特征。注册成功后才发布引用，失败时清理临时副本。重启后可按引用恢复音色，删除后缓存与引用同时失效。
- [x] **让路由精确匹配说话人。** 现有 `/voice` 允许近似匹配。用户指定 `voice_ref` 后，把说话人身份作为硬条件，语言及朗读风格单独按后端能力处理。服务端从音色记录派生 `local_only` 和设备约束。逻辑用途选路、备选路径和直接指定 `exact_model` 的调用都要在读取或发送私有内容前校验，执行前复查引用。没有合格实例时返回可诊断错误，不换预置音色或云服务。[推理入口](../src/frame/aicc/src/service/inference.rs) · [路由策略](../doc/aicc/aicc_router.md)
- [x] **接入一个可离线运行的后端。** 首选 `Qwen3-TTS-12Hz-1.7B-Base`，预置依赖和权重，从本地路径加载。注册时用 `create_voice_clone_prompt` 提取可复用特征，合成时把新稿、目标语言和该特征交给 `generate_voice_clone`。录音、逐字稿、音色特征和旁白正文均不写入共享日志或 trace。低配设备可单独评估 0.6B Base。[Qwen 官方模型卡](https://huggingface.co/Qwen/Qwen3-TTS-12Hz-1.7B-Base) · [本地克隆示例](https://github.com/QwenLM/Qwen3-TTS#voice-clone)

## 验收

- [x] **兼容性。** 现有预置音色请求和 CLI 用例通过。新字段可从 CLI、Web SDK 和 Rust typed API 传到后端。传入原生 `voice_id` 仍被拒绝。
- [ ] **正常路径。**（机器侧已过；相似度、自然度要人听，见 DV） 在目标设备上用本人录音注册一次，重启服务后使用同一 `voice_ref` 分别生成英语和日语 WAV，均可播放。由本人试听相似度，由英、日语使用者试听自然度，记录设备配置、样稿时长和合成耗时。
- [x] **隐私边界。**（断网改为 strace 证明，见 DV） 权重预置后断开外网，完成注册和两次合成。在云端和同 Zone 另一台设备都可作备选时，停掉指定的本地实例，验证逻辑用途与直接指定模型的请求均失败，两个备选端收到的请求数均为零。检查日志、trace 和错误响应没有录音、特征或两份文稿的内容。
- [x] **访问与撤销。** 其他用户拿到引用后无法使用或删除。所有者删除后，从 CLI 和 typed API 重放旧请求均失败，也不会重新创建音色。

## 实施记录（2026-11-30）

四项实施任务都已实现，未提交。验收结果见下面“DV”一节。

### 落点

- **公开协议**（`src/kernel/buckyos-api/src/aicc_client.rs`）：`VoiceSpec.voice_ref`，`validate_voice_ref`（`vref_` + 32 位小写十六进制）；`voice_ref` 与 `gender` 同用在解析阶段拒绝。新方法 `audio.voice.create` / `audio.voice.list` / `audio.voice.delete`（不是推理方法：不建任务、不记用量），对应 `AiccHandler`、kRPC 分发和 `AiccClient::audio_voice_*`。
- **Web SDK**（`buckyos-websdk/src/aicc_client.ts`，`dist/` 已重建）：`VoiceSpec` 以 Rust 为准，去掉 `voice_id`、`speaker_similarity_required`，补 `instructions`、`voice_ref`、`gender` / `style` 枚举；`audioVoiceCreate` / `audioVoiceList` / `audioVoiceDelete`；发送前拒绝未知 voice 字段、不合格的引用和 `gender + voice_ref`。
- **CLI**：`text_to_speech --voice-ref`，此时把整个 `voice` 作为 `requirements.canonical_fields["/voice"]` 交给 `route.resolve`。
- **存储**：`aicc_voice` 表（`storage/voice.sql`、`storage/voice.rs`），schema 7 → 8（升级只建这张表）。状态 `pending → active → revoked → deleted`；删除后的行留作墓碑，引用和设备侧名字都不再签发。
- **音色服务**：`service/inference/voice.rs`。注册：以调用者权限读录音（`named_object` 或内联字节，不收 URL，≤10 MiB，必须是音频）→ 先记 `pending` → 上传到设备 → 设备确认后才 `active`；设备有应答的失败立即清残留，没应答的交给每小时的清理任务（也清删除时设备没连上的音色）。
- **路由钉死**：`route()` 开头 `pin_voice_route`：逻辑路径换成绑定的精确模型，强制 `local_only` + `no_fallback`；`exact_model` 不同报 `voice_ref_model_mismatch`；设备核对（实例仍在、启用、未被标记故障、`local_inference`、有 `legacy-openai-audio`、模型版本和设备地址未变）。`invoke` 在幂等重放之前先查引用；调用设备前 `recheck_voice` 再读一次；设备侧名字只在降级后注入 `resolved_parameters.voice`，引用本身不出 AICC。
- **转换器**：`qwen_tts_voice_ref_v1`（只接受带 `voice_ref` 的请求，BCP 47 → Qwen 语言名，不接受 style / instructions）。所有预置音色转换器遇到 `voice_ref` 一律不匹配，不走 fallback 默认值；没有 `/voice` 映射的模型也不接受个人音色。`aicc-krpc` 编码时拒绝带 `voice_ref` 的请求（个人音色不发往别的 AICC）。
- **协议客户端** `legacy-openai-audio`（`protocol/openai_audio_ecosystem.rs`，A 生态口径，基础客户端 `openai-audio`）：vLLM-Omni speech API 子集，合成 + `POST/DELETE /audio/voices`。不对自定义 Provider 开放（否则 OpenAI 族自定义实例会在两个 `audio.speech` 之间并列）。
- **metadata**：Known Provider `vllm-omni`（`base_url` 用户填，默认 `http://127.0.0.1:8091/v1`，`standard-models` 发现，bearer），规则把 `Qwen/Qwen3-TTS-12Hz-{1.7B,0.6B}-Base` 映射到 Model Driver `qwen` 的 `qwen3-tts-12hz-{1.7b,0.6b}-base`；两个模型挂在 `audio.tts.voice_clone` 和 `audio.tts.{model}`，不挂 `audio.tts`（没有预置音色，挂上会让普通 TTS 选到它再失败）。
- **隐私**：带 `voice_ref` 的请求在 TaskMgr 任务里只存摘要，正文记为 `<N characters withheld>`；AICC 日志只记引用、模型、设备和耗时。
- **本地后端** `src/tools/qwen3_tts_server/`：官方 `qwen-tts` 包上的 vLLM-Omni 兼容子集，CPU 可跑；只保存音色特征（safetensors），上传的录音解码后丢弃；`setup.sh` 预置依赖和权重，启动后离线加载。有 GPU 的设备可以直接跑 vLLM-Omni，AICC 侧配置相同。
- **文档**：`doc/aicc/aicc_api设计.md` §10.1、§10.5，`aicc_router.md` §8.3 第 11 条，`protocol_clients.md`（生成表 + 生态口径说明），`provider_operation_bindings.md`（生成），`aicc_agent_cli_tools.md` §5.1，`aigc_audio` 手册及 `references/audio.md`。
- **测试**：buckyos-api 2 个、存储 3 个（含 7 → 8 升级）、转换器 1 个、协议客户端 2 个、TaskMgr 摘要 1 个；三组快照、两份生成文档、注册表数量已按新 Provider 更新（新增差异只来自 `vllm-omni` 和新模型；OpenRouter / 百炼的两条是快照测试把每个 Model Driver 的模型喂给每个 Provider 的结果，都不可用）。DV 脚本 `test/aicc_test/personal_voice_dv.ts`，Rust typed API 的 ignored 用例 `src/kernel/buckyos-api/tests/aicc_voice_dv.rs`。

### 替 owner 定的取舍

1. 本地后端的协议选 vLLM-Omni 口径（`legacy-openai-audio`），不选 OpenAI 官方自定义音色：后者要录制的授权对象、不收逐字稿，且只对受邀客户开放；vLLM-Omni 已有 `/v1/audio/voices` 上传（带 `ref_text`）、按名删除，GPU 设备可直接用。
2. 加了 `audio.voice.list`（TODO 只列了 create / delete）：没有它，丢了引用的用户无法删除自己的音色。
3. “设备”= `local_inference` 类型的 Provider 实例；绑定记录实例名、精确模型、Model Driver + origin model（模型版本）和 base URL 的 `scheme://host:port`。实例改指向别的设备、换了模型版本都按“设备不可用”报错，不自动迁移。
4. 注册只收 Zone 对象和内联字节，不收 URL。
5. 带 `voice_ref` 时 `gender` 在解析阶段拒绝；`style` / `instructions` 由模型的转换器决定，Qwen Base 不接受（报错，不忽略）。
6. 本人删除是幂等的：再删一次返回同一个墓碑，不会重新激活。
7. 注册是同步调用（CPU 上数秒到数十秒）；没做异步任务。

### 没做 / 待 owner

- **价格**：本地模型没有价格项，受限用户（有 Credit 策略的）会被“未定价”拒绝；owner 和不受限用户不受影响。本地推理是否默认按 0 计、怎么配，待定。
- **打包**：后端现在是一个 Python 服务加 `setup.sh`，还没有做成扩展包或随系统分发；设备上谁来启动它、API Key 怎么分发，待定。Desktop 里也还没有添加 `vllm-omni` 实例和录音注册的界面。
- **断网验收的做法**：这台机器不能断外网（会话本身要联网），改为在 `strace` 下运行后端，确认注册和两次合成期间没有任何非回环连接；AICC 侧只连本机后端和本机 NDM。
- 服务层没有写端到端的 Rust 测试（要搭整套运行时），由 DV 脚本覆盖。

### DV（2026-11-30，本机 Zone test.buckyos.io）

部署：`buckyos-build.py -s aicc` + `start.py`，存储从 schema 7 升到 8。两个后端在本机：设备 A `127.0.0.1:8091`（在 `strace -f -e connect,sendto,sendmsg` 下运行）、设备 B `127.0.0.1:8092`，都加为 `vllm-omni` 的 `local_inference` 实例。云端备选是 `gemini-default` 的 TTS。“本人录音”用 DV Zone 的 `gemini-2.5-flash-preview-tts` 生成一段 16.9 秒英文短文代替（24 kHz WAV，811 KB）。脚本 `test/aicc_test/personal_voice_dv.ts`，各阶段全部 PASS：

- **设备配置**：i7-13700KF（8P+8E，无 GPU、无 AVX-512），125 GB 内存，与几台 VM 共用（负载 4–12）；Qwen3-TTS-12Hz-1.7B-Base，float32，16 线程，常驻约 9.2 GB。
- **兼容性**：Gemini 预置音色的 typed 请求和 CLI 请求照常成功；服务端拒绝 `voice: {voice_id: "alloy"}`（解析阶段未知字段）、未签发的 `voice_ref`（`invalid_request`）、格式正确但不存在的引用（`voice_ref_unavailable`）。
- **正常路径**：录音经 NDM 上传为 Zone 对象（`cyfile:f4de7e…`），以 `named_object` 注册，AICC 侧 686 ms（设备上提取 0.6 秒，ICL 模式）。随后重启整个 Zone 和设备 A，再用同一 `voice_ref` 合成：英语 3.28 秒音频用时 19.2 秒，日语 4.32 秒用时 22.8 秒（实时率约 5–6）。两份 WAV 都是 24 kHz 单声道 16 位，均值约 −15 dB。`route.resolve(audio.tts)` 带 `/voice` 要求时选中绑定的精确模型；Web SDK、CLI（`text_to_speech --voice-ref`，用途路径 `audio.tts`）和 Rust typed API（`aicc_voice_dv.rs`）三条入口都由设备 A 合成成功。精确模型写成 Gemini 时报 `voice_ref_model_mismatch`；带 `style` 或 `th-TH` 报 `voice_option_unsupported` 并说明原因。**相似度和英、日语自然度还要人听**：`/home/lzc/projects/local_models/voice_dv_samples/` 下的 `narration_en.wav`、`narration_ja.wav`，参考录音 `reference_en.wav`。
- **隐私边界**：停掉设备 A 后，用途路径和精确模型的请求都失败（`provider_error`，路由轨迹显示选中 `voice-device-a`、未触发 fallback，AICC 日志没有 `unavailable_fallback`）；设备 B 收到的 speech / voices 请求为 0，`gemini-default` 的 `audio.tts` 用量前后都是 3。设备 A 在注册、合成、删除三段运行里 `connect()` 调用为 0（后端子 agent 另做了同样检查，并发现 `onnxruntime` 导入后会向微软发遥测，已在后端屏蔽并卸掉该包）。最近两小时的 88 个 Zone 日志文件、两台设备的日志、6 条相关路由轨迹、执行记录里都找不到参考逐字稿、两句旁白和 CLI / Rust 用的句子；TaskMgr 任务里正文是 `<N characters withheld>`。错误响应只含引用和模型名。
- **访问与撤销**：新建本地用户 `voicedvpeer`（留在 DV Zone 里），它拿到引用后用不了、删不掉（与“引用不存在”同一回答），列表里也没有。所有者删除后设备上的特征目录清空（设备日志一次 `DELETE`），列表为空；Web SDK 用原幂等键重放、用途路径、CLI 用原幂等键重放、Rust typed API 都返回 `voice_ref_unavailable`；设备上没有新的上传，即没有重新创建。再删一次返回同一个墓碑。

DV 中发现并已修：带 `style` 的请求原来只得到泛泛的 `no_candidate_model`，加了 `check_voice_options` 给出具体原因（已重新部署验证）。

DV 中发现、未改（不属于本单，记给 owner）：

1. AICC 启动时某个实例的发现失败（设备没开），它的库存退回空目录，之后不会自动重新发现，要手工 `provider.refresh_models`（这次等了约 1 分钟仍为空）。对本地设备来说“AICC 先起、设备后开”很常见。
2. 设备在线但请求失败时，错误是通用的 `provider_error: HTTP request failed`，不带实例名；轨迹里有。
3. Rust kRPC 客户端默认超时 15 秒，CPU 上一句话要 20 秒左右：Rust 调用方要用 `kRPC::new_with_timeout_secs`。Web SDK 和 CLI 没有这个问题。
4. CLI 以 `control-panel` 身份运行时最后一步交付到 Agent 的 `artifacts` 桶会失败（桶不存在），AICC 任务本身成功；这是 DV 用法的限制，Agent 身份运行不受影响。

DV 留下的状态：两个 `vllm-omni` 实例已删除，两台后端已停；用户 `voicedvpeer` 和已删除音色的墓碑行留在 DV Zone。
