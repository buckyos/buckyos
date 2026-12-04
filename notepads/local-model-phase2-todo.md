# 本地模型第二期 TODO：TTS、MLX、部署时选引擎，以及第一期留下的事

日期：2026-12-03 立项，代码基线 `b487ea26c`。状态：未实施，所有问题已答复（§6，三轮）。要点：TTS 用 llama.cpp 和自己转的 GGUF（V1），个人音色由 AICC 保存参考录音（V2）；AICC 不分引擎（V12）；不用 Python，MLX 用原生的 mlx-serve（V13、V14）；“我的声音”放在个人资料页的“AI 素材”（V2、V11）。

本单接着[本地模型基础设施 TODO](local-model-runtime-todo.md)（下称“第一期”），是本地模型的第二期。内容有三块：

1. **本地 TTS。** Qwen3-TTS 和第一期的对话模型一样做成模型 App：在模型页部署，按需加载，空闲退出，AICC 经 `local` 实例使用。个人音色（`audio.voice.*`）跑在它上面。`feature/qwen3-tts-server` 分支上那个手工起的 Python 服务不再需要。
2. **MLX 和部署时选引擎。** Apple Silicon 上多一个引擎 MLX。用户在模型页部署模型时可以选用哪个引擎，系统按这台设备的情况推荐一个。
3. **第一期规划给第二期的事和实施后留下的问题。** 第一期 §4.13 列了九项第二期的方向，§10.5 记了没做、没验的和已知问题。§4.12 逐项对照现在的代码，给出放不放进本期的建议。

相关文档：[本地模型](../doc/aicc/local_models.md)（第一期的实现文档，§11 是“怎样加一个引擎”）；[个人音色 TODO](aicc-audio-tts-personal-voice-todo.md)；[PIKG 格式](../doc/pikg/format.md) 的在线项；[许可](../doc/licensing.md) 对在线项和再分发的口径；[协议客户端清单](../doc/aicc/protocol_clients.md)；[路径规则](../doc/path_usage.md)。

> 代码的位置和行号来自 2026-12-03 的 `b487ea26c`，路径在 `src/` 下。上游的事实来自同日的调研（§3.4，来源是 GitHub、PyPI、Hugging Face 的接口和页面）。上游变得快，动手前在 W0 里再核对一遍。

## 0. owner 的想法

2026-12-03 原话：

> 1）添加qwen的本地tts模型（我记得是要独立的推理引擎？）最好是能用现在的推理引擎+权重模型的结构
>
> 2）为Apple M芯片添加MLX 的引擎支持，并允许用户在添加本地模型的时候，选择使用那个推理引擎（我们会根据设备的环境进行推荐）

同日第二段：

> 我记得第一期的需求文档里，对第二期还有一些规划。（当时是大概的考虑），要Review一下现有实现，看看是不是都可以放到第二期来一起做，我好整体Review TODO文档

第一期里和本单有关的裁决（原话在第一期 §6）：

- Q2：本地推理引擎这个领域在高速演进，要允许用户在我们支持的引擎里更换推理引擎。一个本地推理模型由权重和推理引擎两部分组成。推理引擎除了决定速度，一般还决定用什么协议访问。
- Q11：TTS 尽量用“推理引擎 + 权重模型”的模式。
- N3：重打包就是构造 cyfile / cydir，得到 objectid（第一期据此把“自己量化、转换权重格式”列为不做）。
- M5：量化会影响效果，不同量化档用不同的 appid。
- P6：同一个目录模型的几个档，底层可以，先在界面上拦着。
- Q12：真机验证用开发机的 RTX 3060，测试时停用 `win11gamer`。
- Q6：idle 和资源池的宽松度有关，绝对宽松时 idle 可以是无限大（内存换首次响应速度）。
- Q7：不能让空闲但没到 idle 时间的模型提前退出，必须等，否则很容易反复切换。
- M3：冷启动多等最多约 10 秒可以接受；idle 本来就是典型的调度控制的资源切换。

Agent 浏览器 TODO 里的 D31、D32：在线项是扩展包的通用机制，用时下载；下载地址写上游官方的，不配镜像。

## 1. 结论

**TTS**

1. **不需要独立的引擎了。** 11-30 做个人音色时确实要：当时用的是 Qwen 官方的 Python 包 `qwen-tts`，自己包了一层服务。之后 llama.cpp 陆续合入了 Qwen3-TTS：8 月支持模型，10 月加 `POST /tts`，11-09 加 OpenAI 风格的 `POST /v1/audio/speech`，11-17 加用参考录音和逐字稿克隆声音（§3.4）。我们 11-26 起已经在发的 b12774 全都带着。所以 TTS 就是 **llama.cpp + 一个新的 GGUF 模型 App**（模式 `tts`），用的正是现在的“推理引擎 + 权重模型”结构：引擎不变，扩展包不变，调度不变，AICC 仍然只看到 `local`，也不需要 Python。
2. **有三处缺口：**
   - **只支持 Base**（声音克隆），不支持带预置说话人的 CustomVoice 和按描述造声音的 VoiceDesign。所以本单只做个人音色；不带 `voice_ref` 的普通 `audio.tts` 仍然落不到本地。
   - **llama-server 不保存音色。** 每次合成都要带上参考录音（最长 30 秒）和它的逐字稿。现在的 AICC 是“先在设备上注册音色，以后按名字用”。改成由 AICC 保存参考录音，每次合成带给引擎（V2，owner 同意）。这改了个人音色当时“录音解码后丢弃”的做法。
   - **权重要我们自己转换。** ggml-org 官方的 GGUF 是 8 月的，只有 1.7B，它的 mmproj 多半不带参考录音克隆要用的编码器；0.6B 没有官方 GGUF。要用 llama.cpp 自带的转换脚本从 Qwen 官方仓库转出来。第一期把“转换权重格式”列为不做，owner 12-03 同意转（V1：“我们本来就是自己的源，有这个处理条件”）。
3. **速度没人量过。** 上游没有 llama.cpp 跑 Qwen3-TTS 的速度数据（11-30 用 Python 包在 CPU 上实测，实时率约 6）。W0-1 在 CPU 和 RTX 3060 上量。如果 llama.cpp 慢得多或者声音明显差，退路是把 Python 的 `qwen-tts` 做成第二个 TTS 引擎（§4.10），那时才需要“独立的推理引擎”。

**MLX**

4. **官方的 MLX 只有 Python 形态，而且同等量化下不一定更快。** 官方的 `mlx-lm` 只是 PyPI 上的包。原生的 MLX 程序是第三方的：Ollama（自带模型仓库，用不进我们“引擎 + 权重目录”的结构）、mlx-serve、SwiftLM（§3.4）。独立测评里，同样的 8bit 量化，llama.cpp（Metal）和 MLX 的生成速度差不多，有的模型 llama.cpp 更快；说 MLX 快一倍的数字来自不同量化的比较。`mlx-lm` 的服务还缺几样：不支持 JSON Schema（`response_format`），不支持图片（Qwen3.5 会丢掉视觉部分），不做向量，没有 API key。上游自己写着“不建议用于生产”。
5. **做，目的是验证内核切换引擎的能力**（owner 12-03，V3）。Apple Silicon 上默认推荐 llama.cpp，除非 W0-3 在真机上量出 MLX 确实更快。
6. **参考 LM Studio：引擎的差别不让上层看到**（§3.5，V12 owner 同意）。LM Studio 对外只有它自己的一套 API，llama.cpp 和 MLX 都在后面。我们对应的是：AICC 不分引擎，`local` 背后换成哪个引擎都用同一组协议客户端；换引擎后只剩能力上的差别（如果有），由入口按模型报；一套引擎一致性测试对每个引擎跑同样的请求来证明。
7. **不用 Python，MLX 用原生的 mlx-serve**（owner 12-03：“尽量减少对python的依赖，越原生越好”；V14 owner 同意）。第一轮的 Python 方案（`mlx-lm` 加我们写的适配服务、Python 环境在线项）全部不做。mlx-serve 是 Zig 写的单个程序，MIT，直接调 MLX，同时内置 llama.cpp，读 MLX 目录和 GGUF，原生就有 OpenAI 兼容的对话、工具调用、JSON Schema、图片和思考，支持的架构很多，正合 owner 说的“选一个能支持更多模型的推理引擎”。它和 llama.cpp 一样是上游 GitHub Release 的一个归档，节点自己下载，在线项不用加新形式。代价：要 **macOS 26.2 以上**（14、15 的 Mac 只能用 llama.cpp Metal），主要是一个人维护，接口面很大（我们只放行对话那一小块）。和 llama-server 在地址上的差别（路径带 `/v1`、可能要特定的模型名）由引擎表写明、入口照着转；字段上的差别 W0-3 逐项核对（§4.6）。
8. **MLX 读另一种权重。** MLX 引擎读 MLX 格式的 safetensors 目录。所以“选 MLX”就是装这个模型的 MLX 档，它是另一个模型 App（M5）。引擎启动器第一次需要拿到整个权重目录，而不是一个文件。

**部署时选引擎**

9. 模型详情的“本地部署”区先列出这台设备上能用的引擎，推荐的那个默认选中、写明理由；下面列这个引擎读得了的档。选择在打开安装对话框之前记进 `local-models` 的设置，模型装好、填 `model` 段时用它。应用安装流水线不改。
10. 推荐由一个纯函数算，放在 buckyos-api，和第一期的放置算术放在一起。顺序是：这台设备能不能跑，能不能整个放进 GPU，引擎对这个平台的偏好（只在实测更快时才写），最后是功能更全的引擎优先。

**验证**

11. 要两台设备：RTX 3060（TTS 的 CUDA，顺带补上第一期没做的 llama.cpp CUDA），和 owner 给的 Apple Silicon Mac（`buckyos@192.168.1.183`：M4、16 GB、macOS 27.2.1，V7）。第一期在 macOS 上一次都没跑过（第一期 §10.5），Mac 的 DV 同时补 llama.cpp Metal。16 GB 只够 4B，所以 MLX 首批只做 4B（V5）正合适。

**第一期留下的**（§4.12）

12. 第一期 §4.13 的九项里，本期做两项：TTS（就是第一块），和回收策略随资源池变（改成“到 idle 时间后，没有别的模型在等同一块内存就不退”，只改入口，V9）。安装前的能力检查对模型来说已经有了。多节点、通用发布路径、放开多个档、按硬件选子包、引擎直接读 named store、立即调度，建议这期都不做（V8）：要么是对所有 App 的通用改动、又没有环境验证（多节点），要么现在没有需求或引擎不支持。
13. 第一期 §10.5 的已知问题里，三个是本地模型自己的，都做：`model.set` 改回 `ctx_size` 后套用旧实测值、安装对话框的磁盘提示和后端不一致、没有 mmproj 的模型被路由到图片请求。最后一个的修法（入口按模型报不支持的特性，AICC 的发现读它）正是 MLX 也要的，所以 W2-4 从“看情况”变成一定做。另一个（kernel service 的 Disable 不停进程）是 node_daemon 的通用问题，转出去。安装对话框对模型的文案一起改。
14. 平台补齐：第一期只验了 Linux 无 GPU。本期 RTX 3060 补 CUDA 和 Vulkan，Mac 补 Metal，Windows 在 113 上编译并在 CPU 上跑。向量、重排模型的真实引擎测试，和真实引擎测试进 CI，是可选的（V10）。
15. 第一期没写、本期要补：**个人音色的注册入口**。现在只能写代码注册，没有界面和命令。个人资料页（头像卡片 → 管理账户）加一组“AI 素材”，第一项是“我的声音”（读一段给定的文字录音，或从 Zone 选文件），这是 owner 说的“profile 入口里的 AI 素材管理”的简单版本（V2、V11）；命令行加 `voice` 子命令。没有它，T1 的用户无从下手。

本单不新增服务，不新增 App 类型，不新增 AICC 实例，调度器不改。新增的机制有两样：AICC 保存参考录音（V2），和“AICC 不分引擎，引擎之间的差别只能是地址上的（引擎表写明）或能力上的（入口按模型报）”这条约定（V12）。不用 Python，在线项不加新形式。回收策略是改现有规则，不加设置项。

## 2. 场景与不做

场景：

- **T1 个人音色。** 管理员在模型页部署 Qwen3-TTS 1.7B Base。用户在个人资料页的“AI 素材 → 我的声音”里照着给出的一段文字录音（或从 Zone 选一个音频文件），注册成音色，以后剪辑工作流用 `voice_ref` 让它读旁白。录音、逐字稿和旁白稿都不出 Zone。
- **T2 没有 GPU 的小主机。** 部署 0.6B Base，慢，但能用。
- **M1 Apple Silicon Mac，单节点 Zone。** 部署 `qwen3.5-4b` 时看到两个引擎：llama.cpp（Metal）和 MLX，推荐其中一个并写明理由，用户可以改。用了一阵 GGUF 档后换成 MLX 档：调用方、AICC 的精确模型名、用途表里的选择都不变（V3 要验证的就是这个）；mlx-serve 也能看图、做 JSON Schema，多半连能力都不丢（W0-3 核实）。
- **M2 其它平台。** 部署区同样显示引擎这一项。对话模型和 TTS 现在都只有 llama.cpp 一个选项，也写明为什么用它。
- **R1 内存宽松的主机。** 64 GB 的主机只部署了一个 4B。用户上午问过一次，下午再问不用等加载：没有别的模型要这块内存，它就一直留着。
- **R2 内存紧张的主机。** 4B 空闲超过 `idle_exit_secs` 后，有人要用 TTS，池里放不下两个：4B 让出，TTS 加载。4B 没到时间时 TTS 照旧等。

不做：

- **预置音色的普通 TTS**（CustomVoice）和 **按描述造声音**（VoiceDesign）。llama.cpp 不支持；mlx-serve（只在 Mac 上）、vLLM-Omni 和 Python 的 `qwen-tts` 支持，等有需要时再议。
- **流式 TTS。** AICC 统一不流式。
- **ASR 和别的模态。**
- **Python 形态的引擎**（`mlx-lm`、`mlx-engine`、`qwen-tts`）和 **Python 环境在线项**（owner 12-03：越原生越好，§4.5）。
- **mlx-serve 的向量、重排、TTS、ASR、生图等。** 本期只用它的对话；Mac 上的向量、重排、TTS 照旧用 llama.cpp，三个平台一致。
- **vLLM、vLLM-Omni 当引擎。** 只有 Linux + GPU，没有 CPU 和 macOS。用户自己起的 vLLM-Omni 照旧走自定义 Provider，`vllm-omni` 这个 Known Provider 留着。
- **Ollama 当 MLX 引擎**（自带模型仓库，§3.4）。
- **同一个目录模型同时装 GGUF 档和 MLX 档。** 界面照 P6 拦着，底层不拦。
- **自己量化权重。** V1 问的只是“换格式”。
- **自己编译引擎。**
- **引擎和 BuckyOS 分开升级**（LM Studio 那样，§3.5）。引擎版本照旧钉在代码的引擎表里。
- **引擎的沙箱。** 和第一期一样，引擎以 node_daemon 的身份运行，Linux 上是 root（第一期 Q14）。
- **第一期 §4.13 里的多节点、通用的 App 发布路径、界面放开多个档、按硬件选子包、引擎直接读 named store、立即调度**（§4.12.1，V8）。
- **已有 Zone 的升级路径**（AGENTS.md），**kernel service 的 Disable 不停进程**（另开 issue）。

## 3. 现状

### 3.1 第一期留下的、可以直接用的

| 事项 | 现状 | 位置 |
| --- | --- | --- |
| 引擎表 | 每个引擎一项：能读的格式、协议（AICC 客户端、API 类型、路径、模式）、从请求体哪个字段读模型名、钉的版本、各平台的构建和它们要的在线项。现在只有 `llama.cpp`（b12774）和只在测试里出现的 `test-engine` | `kernel/buckyos-api/src/local_models.rs:530-653` |
| 自动选后端 | `darwin-arm64` 排 `metal`，有 NVIDIA 排 `cuda`，有独显排 `vulkan`，最后 `cpu`。这是同一个引擎内的后端顺序，引擎之间没有顺序 | `local_models.rs:660-676` |
| llama.cpp 的启动 | 已经会传 `--mmproj`（文件角色 `mmproj`）；按模式加 `--embeddings`、`--rerank` | `kernel/node_daemon/src/model_runtime/engine.rs:107-143` |
| 引擎启动器 | trait `EngineLauncher`：程序位置、列设备、拼命令和环境变量、判就绪（默认 `GET /health`）、停止的宽限。`LaunchSpec.model` 是一个文件 | `engine.rs:20-72` |
| 找权重 | 只按 `files` 里 `model`、`mmproj` 两个角色给出文件路径 | `model_runtime/weights.rs:16-37` |
| 下载 `cydir` | 可续传的下载支持嵌套目录 | cyfs-ndn `ndn-toolkit/src/cyfs_ndn_dir_pull.rs:112-117` |
| 模式 | `ModelMode` 只有 `chat`、`embedding`、`rerank` | `local_models.rs:80-87` |
| PackageMeta 的 `model` 段 | 校验要求至少一个 `model` 角色的文件，文件名不能带 `/` | `local_models.rs:170-200` |
| 入口分发 | 按请求体的 `model` 字段找模型；路径要在模型当前引擎的协议里、协议的模式和模型的模式一致，否则 404。转发时路径和请求体不动 | `frame/local_models/src/entry.rs:71、158-177` |
| 默认引擎 | 模型装好、填 `model` 段时取“读得了这个格式的第一个引擎” | `frame/local_models/src/service.rs:880、931` |
| 换引擎 | `model.set` 带 `engine`；新引擎读不了已装的权重时什么都不改，返回需要的格式 | `local_models.rs:1214-1239` |
| 每个模型的设置 | `services/local-models/settings` 的 `models.<AppId>` 现在只有 `idle_exit_secs`、`load_policy` | `local_models.rs:964-970` |
| AICC 的 `local` | Known Provider `buckyos-local`：默认客户端 `legacy-openai-chat-completions`，另挂 `openai-embeddings`、`rerank`；Provider Rules 只有 Qwen 的两个思考档位变体 | `frame/aicc/driver_metadata/known-providers/buckyos-local.known-provider.json`；`providers/buckyos-local.provider.json` |
| ext-core 里的 Python | 五个平台都带 python-build-standalone 的 Python 3.12 和 uv | `publish/exttool/ext-core/ext-manifest.json:36-37`；`build.sh:435-441` |
| 在线项 | 每个平台一个 `https://` 的上游官方地址，`zip` 或 `tar.gz`，钉 SHA256 和字节数。`ext-manifest.json` 不在 PIKG 12-01 冻结的范围里，“只增不改” | `doc/pikg/format.md:14、262-276` |
| 再分发的口径 | 在线项不在我们的分发范围里。我们分发的二进制要带许可，并提供与之一致的源码包 | `doc/licensing.md:24、28` |
| 发布权重 | `models.json` 逐个列上游文件（地址、SHA256、大小），`build_model_apps.py` 下载、对象化、做 AppDoc 和 PackageMeta | `frame/local_models/model_apps/` |
| 部署界面 | “本地部署”区列出这个目录模型的各个档，每行有适配判断；另一个档已装时提示先删掉它（P6）。没有引擎这一项 | `frame/desktop/src/app/ai-center/components/models/LocalDeployment.tsx` |

### 3.2 个人音色现在怎么跑

AICC 一侧在 main 上，后端在分支 `feature/qwen3-tts-server`（`47da75344`）：

| 事项 | 现状 | 位置 |
| --- | --- | --- |
| 后端 | `src/tools/qwen3_tts_server/server.py`：在官方 `qwen-tts` 包上实现 vLLM-Omni 语音 API 的一个子集，只做 Base。`setup.sh` 建 venv、装 CPU 版 torch、从 Hugging Face 取权重，只支持 Linux x86_64。CPU 上 1.7B 实时率约 6，常驻 9.2 GB；0.6B 实时率约 4.5–5 | 分支上的 `README.md` |
| 音色存在哪 | 后端的 `--voices-dir`。录音在内存里解码后丢弃，只存派生的克隆提示 | 同上 |
| AICC 的协议客户端 | `legacy-openai-audio`（vLLM-Omni 口径）：注册是 `POST {base}/audio/voices`（multipart，没有 `model`），删除是 `DELETE {base}/audio/voices/{name}`，合成时 `voice` 是设备上的名字 | `frame/aicc/src/protocol/openai_audio_ecosystem.rs:184-250` |
| 音色绑在哪 | 实例名、精确模型、Model Driver 加 origin model、`base_url` 的 `scheme://host:port`。任一项变了都按“设备不可用”报错。路由钉死到绑定的模型，强制只走本地、不换备选 | `frame/aicc/src/service/inference/voice.rs`；个人音色 TODO “替 owner 定的取舍” 第 3 条 |
| 存储 | `storage/voice.{rs,sql}`，schema 8 | `frame/aicc/src/storage/` |
| 目录和规则 | Qwen 的目录里有 `qwen3-tts-12hz-1.7b-base`、`qwen3-tts-12hz-0.6b-base`；`vllm-omni` 的 Provider Rules 把上游名字映射过去，操作是 `audio.tts → audio.speech`；两个模型挂在 `audio.tts.voice_clone` 和 `audio.tts.{model}`，不挂 `audio.tts` | `driver_metadata/models/qwen.model.json:926、945`；`providers/vllm-omni.provider.json` |

### 3.3 缺的

| 事项 | 现状 |
| --- | --- |
| `tts` 模式 | 没有。TTS 模型的请求会被入口 404 |
| 按次带参考录音的音色 | AICC 只会“在设备上注册、按名字用” |
| 整个目录交给引擎 | 启动器只拿得到 `model`、`mmproj` 两个文件 |
| 部署时选引擎、推荐 | 没有。安装时不选引擎，装好后取第一个读得了格式的引擎 |
| 引擎之间的偏好 | 没有 |
| 按模型的协议差异 | 发现结果不能给单个模型指定协议客户端（第一期 §3.2、L0-1） |
| Apple Silicon 真机 | 没有。第一期的 macOS 和 Metal 一次没跑过 |

### 3.4 上游（2026-12-03 调研）

**Qwen3-TTS**

| 事项 | 结论 | 来源 |
| --- | --- | --- |
| llama.cpp 的支持 | 模型 PR #26254（08-04，约 b10270，目标是 1.7B Base）；0.6B 的修正 #28231（09-02，旧的 mmproj 要重转）；`POST /tts` #26603（10-20）；`POST /v1/audio/speech` #31763（11-09，转给 `/tts`）；参考录音加逐字稿的克隆 #32438（11-17）。都在 b12774 里 | `ggml-org/llama.cpp` 的 PR，compare 接口逐个核对 |
| `/tts` 的请求 | `input`、`lang`、`speaker_ref_b64`（或 multipart 的 `speaker_ref` 文件）、`speaker_ref_text`、`stream`、`response_format`（`wav`、`pcm`、`pcm16`）、`seed`。`/v1/audio/speech` 只出 wav 和 pcm，不认 OpenAI 的音色名，忽略 `instructions` | b12774 的 `tools/server/README.md` |
| 克隆的限制 | 参考录音最长 30 秒；mmproj 要带着语音分词器的编码器转出来，否则退回只用说话人特征的克隆（效果差） | b12774 的 `docs/multimodal/tts.md` |
| 缺的 | 只做 Base，没有 CustomVoice、VoiceDesign 的运行路径；不保存音色（`--tts-speaker-dir` 在 #26603 里列为下一个 PR，b12774 没有）；没有公开的速度数据 | 同上 |
| 官方 GGUF | `ggml-org/Qwen3-TTS-12Hz-1.7B-Base-GGUF`，08-03 后没更新：Q4_K_M 1.04 GB、Q8_0 1.85 GB、bf16 3.47 GB，mmproj Q8_0 446 MB、bf16 669 MB。没有 0.6B。按日期推断它的 mmproj 不带编码器 | Hugging Face |
| Qwen 官方权重 | 1.7B 的 Base、CustomVoice、VoiceDesign，0.6B 的 Base、CustomVoice，另有分词器仓库，01-21 发布，都是 Apache-2.0。说话模型的 safetensors 加 `speech_tokenizer/model.safetensors`（682 MB）。1.7B Base 共 4.54 GB，0.6B Base 共 2.52 GB | Hugging Face |
| vLLM-Omni v0.34.0（11-22） | 三种变体都支持，能保存音色（`/v1/audio/voices`，按名字存 safetensors）。只有 Linux 加 GPU（CUDA 13、torch 2.14 等），没有 CPU、没有 macOS。只有 Python 包和 Docker 镜像 | 仓库的 `docs/serving/speech_api.md` |
| `qwen-tts` 0.1.1（02-06） | Python 3.9 以上，钉 `transformers==4.57.3`，依赖 torch、onnxruntime、gradio 等。文档只写 CUDA，没有 HTTP 接口 | PyPI |
| `mlx-audio` v0.6.9（11-30） | 只有 Apple Silicon，五种变体都支持。它的服务里参考录音必须是服务器上的文件路径，没有 API key，不保存克隆的音色 | 仓库 |
| 其它 | `qwen3-tts.cpp` 只能自己编译、没有服务；sherpa-onnx、Ollama、LM Studio 都不支持 Qwen3-TTS | 各仓库和文档 |
| 速度 | vLLM-Omni 在 H20 上实时率 0.15；Apple M5 Pro 上 MLX 实时率约 0.8（第三方，无日期）；llama.cpp 和 CPU 没有公开数据 | vLLM-Omni `benchmarks/tts/README.md`；soniqo.audio |

**MLX**

| 事项 | 结论 | 来源 |
| --- | --- | --- |
| `mlx-lm` v0.32.2（10-16） | Python 3.11 以上，不依赖 torch。服务有 `/v1/chat/completions`、`/v1/completions`、`/v1/models`、`GET /health`，流式、工具调用、思考内容字段，`--host` 默认 `127.0.0.1`，`--allowed-origins` 默认 `*`。没有 `response_format`、向量、API key。一次一个模型，请求里的 `model` 会让它换模型。文档和运行时都提示“不建议用于生产” | `ml-explore/mlx-lm` 的 `mlx_lm/server.py`、`SERVER.md` |
| Qwen3.5、3.6 | `mlx-lm` 里是纯文本，丢掉视觉部分；35B-A3B 和 Qwen3.5 的 MoE 是同一种结构。图片要 `mlx-vlm` v0.8.2 | 同上；`mlx-vlm` |
| 现成的程序 | Apple 没有（mlx-swift 系列没有服务，也没有发行的程序）。LM Studio 的 `mlx-engine` 跑在 LM Studio 自带的 Python 上。只有 Ollama：v0.40.0（09-25）起在 Apple Silicon 上默认用 MLX，发行包里带着；它把 safetensors 导入自己的模型仓库 | 各仓库 |
| 速度 | Ollama 博客：35B-A3B 的 MLX NVFP4 每秒 112 个 token，旧的 llama.cpp Q4_K_M 58 个，量化不同。独立测评（M5 Max，8bit）：35B-A3B llama.cpp 93、MLX 85；27B 18 对 17。M1 Max（Q8）：34 对 26。**同等量化下 MLX 不一定更快** | ollama.com 博客；`stared/benching-local-llms-on-apple-silicon`；dev.to |
| 打包 | `mlx` 0.32.5 是二进制的 wheel，只有 arm64、macOS 14 以上；`mlx-metal` 45.8 MB（macOS 14/15）或 80.3 MB（macOS 26/27）。`mlx-lm` 连同依赖 40 个包约 320 MB。uv 要设 `MACOSX_DEPLOYMENT_TARGET=14.0` 才找得到 `mlx` 的 wheel | PyPI；调研时用 uv 实装 |
| GGUF | `mlx-lm` 不能加载 GGUF；MLX 本身只读 Q4_0、Q4_1、Q8_0，读不了 K 系列量化 | `mlx/io/gguf.cpp` |
| 权重 | `mlx-community`：Qwen3.5-4B 4bit 3.06 GB（03-02，**这个仓库没有模型卡和许可元数据**）、27B 4bit 16.08 GB、Qwen3.6-35B-A3B 4bit 20.43 GB。都是用 `mlx-vlm` 转的，带着视觉权重 | Hugging Face |
| 向量 | `mlx-embeddings` 是 GPL-3.0，没有服务 | 仓库 |

**原生的 MLX 程序（12-03 第二次调研，owner 要“越原生越好”之后）**

| 程序 | 情况 | 能不能用 |
| --- | --- | --- |
| `ddalcu/mlx-serve` v26.11.4（11-27） | Zig 写，调 `mlx-c`，内置 llama.cpp；不需要 Python。MIT，约 2.7k 星，2026-02 创建，大约每周发版，主要是一个人维护。GitHub Release 有 `mlx-serve-bin-macos-arm64.tar.gz`（98 MB，SHA256 `2079e864…0832`），另有 Linux CUDA 和 Windows 的构建。`--model` 接 MLX 目录或 `.gguf`；OpenAI、Anthropic、Ollama 三种 API，带工具调用、JSON Schema、图片、思考、向量；还有 TTS、ASR、生图等。默认监听 `0.0.0.0`，`--api-key` 默认不管本机请求。程序最低 macOS 26.2 | **用它**（V14，owner 同意） |
| `ollama/ollama` v0.40.20（11-28） | Go，MIT，最成熟。Apple Silicon 上 safetensors 走 MLX、GGUF 走 llama.cpp（3 月的 v0.19 起）。`ollama-darwin.tgz` 191 MB | 不用：自带模型仓库，权重要导入进去再占一份磁盘，它自己管加载和卸载，和“引擎 + 权重目录、由我们起停”对不上（原 V4 的 C） |
| `SharpAI/SwiftLM` b942（12-04） | Swift，基于 `mlx-swift-lm`，MIT，约 800 星，2026-03 创建；Release 有 62 MB 的 macOS 归档；`--model`、`--port`，OpenAI 兼容 | 备选。README 以宣传为主，鉴权、监听地址、思考字段没有核实 |
| `tijs/mei` v0.22.0（12-04） | Swift，MIT，9 星，macOS 15 以上 | 太小，不考虑 |
| 自己用 `ml-explore/mlx-swift-lm`（苹果官方，MIT，3.33.0）写服务 | 最可控 | 不做：每个模型家族的模板、工具调用、思考格式都要自己跟，正是 owner 说的兼容成本；还要在 macOS CI 上编译、由我们分发 |
| `mistral.rs` v0.9.5（10-19） | Rust，MIT，读 GGUF 和 safetensors，Metal 走 candle，不是 MLX | 不是 MLX，不在本单范围 |

来源：各仓库的 GitHub 接口（许可、星数、最近提交、Release 文件）和 README；mlx-serve 的 `docs/cli.md`、`docs/api.md`，以及下载的 v26.11.4 归档（文件清单、`NOTICE`、Mach-O 头里的最低系统版本）。

**两个引擎的速度（12-04 实测，M4 16 GB，macOS 27）**

两边都用 `qwen3.5-4b`，命令行和 node_daemon 起引擎时的一样。llama.cpp 是 b12774 Metal 构建，权重 Q4_K_M + mmproj；mlx-serve 是 v26.11.4，权重 4bit。每项跑三次取中位数，不思考。

| | llama.cpp Metal | mlx-serve |
|---|---|---|
| 读提示（约 2470 token，每次开头都不同） | 400 token/秒 | 433 token/秒 |
| 生成（256 token） | 28.8 token/秒 | 40.0 token/秒 |
| 实测内存 | 约 4.5–5.0 GB | 约 3.0 GB |
| `engine_check.py` 跑完 14 项 | 62 秒 | 36 秒 |

MLX 生成快约 1.4 倍，内存省三分之一，推荐它（`faster_here`）成立。测的时候要注意：两个引擎都会复用相同的提示前缀，提示只在末尾不同时，mlx-serve 读提示能测出 1.6 万 token/秒。

### 3.5 LM Studio 怎么管引擎（2026-12-03 调研，V3）

| 事项 | LM Studio | 我们（第一期加本单） |
| --- | --- | --- |
| 引擎是什么 | “运行时扩展包”：llama.cpp 按后端分几个包（CPU、CUDA、Vulkan、Metal 等），Apple Silicon 另有 MLX 包。0.3.0 起引擎可以单独下载、更换，不用升级 App；很久没用的旧包会自动删掉（0.3.16 起，可以关） | `ext-llm` 的在线项，每个后端一个。引擎版本钉在代码的引擎表里（`local_models.rs:635`，`b12774`），升级引擎要同时改代码、发 `ext-llm` |
| 按什么选引擎 | 按模型格式：GGUF 用选定的那个 llama.cpp 包，MLX 用 MLX 包；设置里的“默认选择”给每种格式指定一个包。下载模型时选 GGUF 版还是 MLX 版 | 本单：部署时先选引擎（有推荐），再选这个引擎读得了的档。效果一样 |
| 对外的 API | 只有它自己的一个服务（默认端口 1234），文档里从不出现引擎自己的服务。同一个服务提供 OpenAI 兼容（chat completions、responses、embeddings、completions、models）、Anthropic 兼容（`/v1/messages`，0.4.1 起）和它自己的 REST（`/api/v1`，0.4.0 起）。结构化输出用同一种请求格式，GGUF 由 llama.cpp 的 grammar 实现，MLX 由 Outlines 实现 | AICC 是对外的统一 API。`local-models` 的入口把请求原样转给引擎自己的 HTTP 服务，AICC 按引擎的协议选客户端 |
| MLX 引擎 | `lmstudio-ai/mlx-engine`，MIT，11-25 还有提交。它是 Python 库，不是服务（仓库里只有 `demo.py`）。文本用 `mlx-lm`，图片用 `mlx-vlm` 的视觉部分，结构化输出用 Outlines。`requirements.txt` 只为 LM Studio 自带的 Python 3.11 编译，钉了 `mlx-lm`、`mlx-vlm`（Neywa-Labs 的分支）、`outlines` 三个 git 提交，另有 torchvision、transformers 5.24；macOS 14 以上 | 原方案直接用 `mlx_lm.server` |
| Python 环境怎么来 | `venvstacks`（LM Studio 出资，MIT）：Python 运行时、框架（例如 MLX）、应用分成三层，各自打包发布，依赖一起锁；底下用 python-build-standalone 和 uv，要在目标平台上构建。环境由 LM Studio 自己构建、自己分发 | V4：A 节点按锁文件从 PyPI 装；B 我们打包分发 |

来源：LM Studio 文档（`lmstudio.ai/docs/developer/` 下的 server、openai-compat、structured-output、anthropic-compat、rest 各页）、更新日志、博客 `lmstudio.ai/blog/unified-mlx-engine`（2025-05-30）；GitHub `lmstudio-ai/mlx-engine`（README、`requirements.txt`、提交记录）、`lmstudio-ai/venvstacks`（README）。LM Studio 的服务本身不开源，“引擎都在它自己的服务后面”是从文档推断的。

能借鉴的：

1. **上层只看见一套 API，引擎的差别在下面抹平。** 这就是 owner 说的“处理了 API 格式的问题”。我们对应的是 V12 的一（owner 同意）：AICC 不分引擎。不写适配服务以后（§4.5），做法是挑原生就讲 OpenAI 兼容协议的引擎，地址上的差别（路径前缀、模型名）由引擎表写明，字段上的差别 W0-3 核对（§4.6）。
2. **按格式选引擎，下载时选档。** 本单已经是这样。
3. **引擎和 App 分开升级。** 我们的引擎版本跟着代码走。本期不改（§2 不做），记下来：将来要做，就是把引擎表里的版本和构建挪到 `ext-llm` 的清单里。
4. **Python 引擎的环境由它自己构建、分发。** 我们不走这条：owner 要尽量不依赖 Python（§4.5）。
5. **MLX 上的结构化输出和图片。** LM Studio 靠 Outlines 和 `mlx-vlm`；我们选的 mlx-serve 原生就有（§4.6）。

### 3.6 W0 核对结果（2026-12-03 实测）

**W0-1 llama.cpp 跑 Qwen3-TTS（b12774，本机 24 核 CPU，llama-server 8 线程）**

- 启动参数和对话模型完全一样：`--model`、`--mmproj`、`--ctx-size 4096`、`--parallel 1`、`--device none`、`--load-mode dio`，不需要 TTS 专用的开关（`--tts-lang`、`--tts-voice` 是可选的默认值）。
- `/v1/audio/speech` 和 `/audio/speech` 是同一个处理（转给 `/tts`）。收 `input`、`lang`（`zh`、`en`、`de`、`it`、`pt`、`es`、`ja`、`ko`、`fr`、`ru`）、`seed`、`speaker_ref_b64`、`speaker_ref_text`，`response_format` 只有 `wav`、`pcm`。参考录音由 miniaudio 解码，只认 WAV、MP3、FLAC。输出 24 kHz 单声道 WAV。`voice` 和 `speaker_ref` 不能同时给。
- 并发：`--parallel 1` 时第二个请求在引擎里排队；定为 1。
- 默认日志里没有 `input`、逐字稿和录音（两个模型的日志里查过参考文字和 base64 的开头）。
- 实测（带参考录音和逐字稿的克隆，英文、日文各一句约 6 秒）：

| 模型 | 就绪 | 实时率（英 / 日） | 常驻内存 | 11-30 Python 版 |
| --- | --- | --- | --- | --- |
| 0.6B Base | 约 5 秒 | 2.19 / 2.15 | 4.1 GiB | 实时率 4.5–5 |
| 1.7B Base | 约 3 秒 | 2.76 / 2.86 | 6.9 GiB | 实时率约 6，9.2 GB |

  llama.cpp 比 Python 版快一倍多、占得少，§4.10 的退路用不上。`mem_mb` 按 ctx 4096 取 0.6B 4400、1.7B 7100。**没人听过**：克隆效果要 owner 听，样本在开发机 `/home/lzc/projects/local_models/tts-test/icl_{en,ja}.wav`（0.6B）、`icl17_{en,ja}.wav`（1.7B）。RTX 3060 上的数据在 §8 的 GPU DV 里量。

**W0-2 转换**

- b12774 的 `convert_hf_to_gguf.py`：`<目录> --outtype bf16 --outfile <名字>.gguf`，再 `<目录> --mmproj --outtype bf16 --outfile mmproj-<名字>.gguf`。依赖：`torch==2.11.0`（CPU 版）、`transformers==4.57.6`、`numpy~=2.2.6`、`sentencepiece`、`protobuf<5`、`safetensors`，`gguf` 用仓库里的 `gguf-py`。会打出 “Transformers does not recognize qwen3_tts” 的警告，不影响。
- 两遍转换逐字节相同（0.6B、1.7B 各转两遍，`cmp` 一致）。
- 大小：0.6B 说话模型 1,210,844,480 字节、mmproj 760,588,192 字节，共约 1.97 GB；1.7B 3,472,593,984 和 840,288,032，共约 4.31 GB。
- 上游钉的提交：`Qwen/Qwen3-TTS-12Hz-0.6B-Base@5d83992436eae1d760afd27aff78a71d676296fc`、`Qwen/Qwen3-TTS-12Hz-1.7B-Base@fd4b254389122332181a7c3db7f27e918eec64e3`。

**W0-3、W0-4 mlx-serve（Mac M4 16 GB，macOS 27.2.1，v26.11.4，`mlx-community/Qwen3.5-4B-MLX-4bit@32f3e8ec`；对照 llama-server b12774 Metal、Q4_K_M + mmproj Q8_0，都是 ctx 16384）**

| 项 | llama-server | mlx-serve | 结论 |
| --- | --- | --- | --- |
| 路径 | `/chat/completions`、`/v1/...` 都有；**`/embeddings` 是它自己的列表格式**，`/v1/embeddings` 才是 OpenAI 格式 | 只有 `/v1/...` | 两个引擎都在引擎表里写路径前缀 `/v1`（llama.cpp 的向量顺带修好） |
| 请求里的 `model` | 不管 | 不管，原样回显 | **不需要“发给引擎的模型名”** |
| 思考开关 | 默认思考；`reasoning_effort: none` 和 `chat_template_kwargs.enable_thinking: false` 关；顶层 `enable_thinking` 不认 | **默认不思考**；`reasoning_effort: none`、顶层 `enable_thinking: false` 关；`enable_thinking: true`、`reasoning_effort: low/medium/high` 开 | 唯一的差别。`buckyos-local` 的 `reasoning-thinking` 变体现在什么都不发，改成显式发 `enable_thinking: true`（两边都对）；Provider Rules 的改动，不按引擎分支 |
| 思考内容 | `reasoning_content`（流式在 `delta.reasoning_content`） | 同 | 一样 |
| 工具调用、工具结果的下一轮 | 标准 `tool_calls`，`finish_reason: tool_calls` | 同 | 一样 |
| JSON Schema、`json_object` | 能用 | 能用 | 一样 |
| 图片（Qwen3.5 4B） | 能用（要 mmproj） | 能用（MLX 目录里带视觉权重） | 一样 |
| `usage` | `prompt_tokens_details.cached_tokens` | 同 | 一样 |
| 流式结尾 | `finish_reason` 一块、`choices: []` 带 `usage` 一块、`[DONE]` | 同；中间每块带 `"usage": null`（AICC 已经当没有） | 一样 |
| 超出上下文 | 400，`type: exceed_context_size_error` | 400，`invalid_request_error` | AICC 只认 `code: context_length_exceeded`，两个都落到普通的 400，一样 |
| 错误的 key、没有 key | 401 | 401（`--api-key-strict` 时本机也要 key） | 一样；V6 的风险没有了 |
| 不给 `max_tokens` | 不限 | **默认只生成 100 个**（`--max-tokens`） | 启动器传 `--max-tokens <ctx_size>` |
| 就绪 | `GET /health` | `GET /health`（不要 key） | 一样 |
| 加载 | 8 秒 | 4 秒 | |
| 速度（1867 个 token 的提示，生成约 350 个） | 提示 390 tok/s，生成 27.5 tok/s | 提示 419 tok/s，生成 38 tok/s | **MLX 生成快约 38%**，提示差不多。量化相近（Q4_K_M 对 MLX 4bit 分组 64），按 V3 在 `darwin-arm64` 上写 `preferred_on` |
| 内存 | footprint 4.3 GB，RSS 4.0 GB | footprint 2.7 GB，RSS 1.2 GB，它自己报 `bytes_resident` 3.03 GB | macOS 上 RSS 不含 Metal 的内存，node_daemon 的实测对 mlx-serve 偏小，要改用 `phys_footprint` |
| 加载前检查 | 无 | 按 GPU 可用内存（16 GB 机器上 `wired limit` 12.1 GB，默认给系统留 1/8）检查，放不下拒绝加载 | 留着它的检查，和我们的账各管各 |
| 其它接口 | — | 只给 `--model` 时仍有 `/v1/embeddings`、`/v1/messages`、`/v1/responses`、`/api/tags`、`/api/chat`、首页；`/v1/load-model`、`/api/pull` 按名字找不到时 404；生图、语音回 400（没有对应模型） | 入口只放行引擎表里的路径 |
| 日志 | 不记正文 | **默认 `info` 级别把用户消息写进日志**；`--log-level warn` 时日志为空 | 启动器传 `--log-level warn` |
| 对外连接 | — | 启动、加载、推理、空闲期间只有回环上的监听（`lsof`、`nettop` 字节数 0）；`HOME` 指向空目录时什么都不写 | 照 §4.6 设 `HF_ENDPOINT`，`--no-plugins` |
| SIGTERM | 0.3 秒 | 1.5–2.1 秒（`--shutdown-persist-secs 0`，SSD 缓存默认就是关的） | 宽限照旧 |

另外：mlx-serve 没有 `--api-key-file`，key 用 `--api-key-env <变量名>` 从环境变量读（不进命令行）；`--max-concurrent` 对应我们的 `parallel`；推理期间它阻止 Mac 空闲睡眠。

**W0-5 AICC**

- `aicc.llm.input` 只记 `ApiType::Llm`，`audio.tts` 不记。TTS 是即时调用，解析后的参数（录音放在这里）不进执行记录（只有原生异步任务的恢复描述会存参数）。
- 录音格式：引擎只认 WAV、MP3、FLAC；AICC 的 `media::probe` 认 WAV、MP3 并量时长。注册时收 WAV 或 MP3、时长不超过 30 秒、原样保存；Desktop 录音在浏览器里转成 24 kHz 单声道 WAV；命令行遇到别的格式用 ffmpeg 转。
- 存储 8 → 9：`aicc_voice` 加保存方（`device` / `aicc`），新表按 `voice_ref` 存录音和逐字稿。升级路径照现有的写法从 8 接上，不迁旧数据。
- 合成时 AICC 保存的音色把录音（base64）和逐字稿放进解析后的参数，`llama-server-tts` 客户端写进 `speaker_ref_b64`、`speaker_ref_text`；语言照旧由 `QwenTtsVoiceRefV1` 解析成 Qwen 的名字（`English`），客户端换回代码（`en`）。
- 能力的名字：图片输入是 `vision`，JSON Schema 是 `json_schema`（目录里模型 `capabilities` 的键，库存按 `unsupported_features` 删的就是它们）。

**W0-6 第一期的两个已知问题**

- **实测值。** node_daemon 的上报把上一次运行的 `measured_mb` 一直带着（`measured.or(旧值)`），新的一次启动时也不清。从新的分配到它第一次就绪之间，`local-models` 看到的是“新分配的设置 + 上一次运行的实测值”，两者对得上就写进 `need_mb`。例：ctx 4096 跑过（实测 A），改成 32768 跑过（实测 B），再改回 4096：新的分配是 4096，上报里还是 B，于是 4096 的 `need_mb` 变成 B，分配随之失效、重新放置。修法在 node_daemon：启动时清掉实测值，就绪时只报这一次的。
- **磁盘。** 对话框“下载”一行显示整份权重的大小，磁盘不够的判断还看通用的 `size.exceeded`（也按整份算）；后端只比还没下载的字节数。修法：后端在模型信息里给出还要下载的字节数，对话框只用它和后端的 `(disk_full)`。

**W0-7 向量、重排**

- 向量：`Qwen/Qwen3-Embedding-0.6B-GGUF@370f27d7`，官方，Apache-2.0，`Qwen3-Embedding-0.6B-Q8_0.gguf` 639,150,592 字节。`/v1/embeddings` 返回 OpenAI 格式，1024 维。
- 重排：Qwen 没有官方 GGUF；`ggml-org/Qwen3-Reranker-0.6B-Q8_0-GGUF@a02f48bb`（llama.cpp 官方组织，Apache-2.0，`qwen3-reranker-0.6b-q8_0.gguf` 639,153,184 字节）。`/rerank`、`/v1/rerank` 只返回 `index` 和 `relevance_score`，**没有 `document`**，`return_documents: true` 也没有。AICC 的 `rerank` 客户端现在缺 `document` 就报错，改成 `document` 可有可无（Cohere 不要 `return_documents` 时也不返回），调用方按 `index` 对回去。

## 4. 方案

### 4.1 总体

```text
引擎表（buckyos-api，代码里）
  llama.cpp   gguf   chat / embedding / rerank / tts（新）   归档在线项（不变）
  mlx（新）   mlx    chat                                    归档在线项（mlx-serve，原生，macOS 26.2+）

AICC 不分引擎（V12）：引擎之间只允许地址上的差别（引擎表写明，入口照着转）和能力上的差别（入口按模型报）

模型 App（不变）：AppDoc + 权重子包的 PackageMeta（format、mode、files）+ cydir
部署（新）：选引擎（有推荐）→ deploy.prepare 记下选择 → 系统安装对话框（不变）
运行（不变）：入口申请 → 调度器查账 → node_daemon 起引擎 → 入口转发、数 idle
个人音色（改）：AICC 保存参考录音，合成时带给引擎
```

改动集中在六处：引擎表和 llama.cpp 启动器加 `tts`；AICC 的音色、一个新的协议客户端、发现读每个模型不支持的特性；MLX 引擎（mlx-serve 的在线项、启动器、引擎表的地址字段）和引擎一致性测试；`local-models` 的部署选项、推荐和回收策略；界面（部署区、“我的声音”）；第一期留下的几个小问题（§4.12）。

### 4.2 TTS 跑在 llama.cpp 上

- **引擎不变。** llama.cpp 在引擎表里多一个协议：API 类型 `audio.tts`，路径 `/audio/speech`，模式 `tts`，AICC 客户端是新的 `llama-server-tts`（§4.4，名字实施时定）。`ext-llm` 不用发新版本。
- **启动。** TTS 模型 App 的 `files` 有 `model`（说话模型）和 `mmproj`（语音分词器，带编码器）两个角色，现有的启动参数已经会传 `--mmproj`。还要哪些参数（有没有 TTS 专用的开关、`--ctx-size` 和 `--parallel` 怎么取、DirectIO 加载对它是否适用）在 W0-1 对着 b12774 的文档和实测定。
- **就绪、停止、日志** 都和对话模型一样。默认日志里不能出现旁白、逐字稿和录音（验收项，W0-1 先看 llama-server 的 TTS 路径会不会打出 `input`）。
- **内存。** 没有公开数据。PackageMeta 先按第一期的公式估（文件大小 × 1.2 + 1 GB），第一次就绪后由实测值修正（第一期已有）。W0-1 量出 CPU 和 CUDA 上的真实占用后写进 `mem_mb`。
- **并发。** W0-1 看 llama-server 同时处理几个 TTS 请求；不确定就把 `parallel` 定为 1，入口排队。

### 4.3 TTS 的模型 App

- **首批**：Qwen3-TTS-12Hz-1.7B-Base、0.6B-Base，格式 `gguf`，模式 `tts`，许可 Apache-2.0。目录 id 用 AICC 目录里已有的 `qwen3-tts-12hz-1.7b-base`、`qwen3-tts-12hz-0.6b-base`，入口上的名字就是它们。
- **权重怎么来**（V1）。建议用 b12774 自带的转换脚本（`convert_hf_to_gguf.py`）从 Qwen 官方仓库转：说话模型转成 bf16（只换格式，不量化），mmproj 按 #32438 的要求带上编码器。`models.json` 的 `upstream` 照旧记官方仓库每个文件的地址和 SHA256；`origin` 写明转换脚本的版本、完整命令和各输入文件的摘要，任何人拿同样的输入和脚本都能转出同样的字节（W0-2 转两遍核对）。发布流程的对象化、AppDoc、订阅条目都不变，`build_model_apps.py` 多一步“转换”，在发布机上跑，不在节点上跑。
- **大小。** 1.7B 约 4.1 GB（说话模型 bf16 3.47 GB 加 mmproj），0.6B 约 2 GB（W0-2 核对）。aimeta 的磁盘放得下这两个（第一期 §10.6：76 GB，目前只放了 4B）。

### 4.4 个人音色改由 AICC 保存参考录音（V2）

llama-server 每次合成都要参考录音和逐字稿，不保存音色。建议 AICC 来保存：

- **注册**（`audio.voice.create`）：AICC 读取录音（现在就是这样读的），校验长度不超过 30 秒，转成引擎收的格式（W0-5 定，可能是 24 kHz 单声道 WAV），连同逐字稿存进自己的库，返回 `voice_ref`。不再调用设备。绑定照旧：`local`、`qwen3-tts-12hz-1.7b-base@local`、模型版本、`http://127.0.0.1:3180`。
- **合成**（`audio.tts` 带 `voice_ref`）：路由照旧钉死到绑定的模型、只走本地、不换备选。新客户端 `llama-server-tts` 把录音（base64）和逐字稿放进 `speaker_ref_b64`、`speaker_ref_text`，语言转成 `lang`。30 秒的 WAV 约 1.4 MB，base64 后约 1.9 MB，在入口 64 MiB 的上限内。
- **删除**：删掉库里的录音和逐字稿，引用作废，墓碑照旧。
- **两种音色并存。** 音色记录加一个“设备保存 / AICC 保存”的标记，由绑定的模型用的协议客户端决定：`legacy-openai-audio`（用户自己的 vLLM-Omni）还是在设备上注册；`llama-server-tts` 是 AICC 保存。录音只发给本 Zone 的 `local_inference` 实例，这条由现有的路由钉死保证。
- **存储。** `storage/voice.sql` 升一版（8 → 9），录音按条存，每条约 1.5 MB 以内。按 AGENTS.md，开发阶段不做旧数据的迁移。
- **和原来的差别**（owner 12-03 同意，V2）：原来录音解码后就丢，只留派生的特征；现在要一直保留 30 秒以内的录音，直到用户删除音色。好处是音色不再绑在某个后端的特征格式上：以后换引擎、换模型版本，只要新引擎也能按录音克隆，就不用重录。

另一个做法是让入口替 llama-server 存音色，并把 vLLM-Omni 口径的请求翻成 llama-server 的。它违反第一期“入口不翻译协议”，而且音色数据会落在 `local-models` 里。还有一个是等上游的 `--tts-speaker-dir`，但不知道什么时候合入，接口也未必是 vLLM-Omni 口径。都不建议。

### 4.5 不用 Python（owner 12-03）

owner 对 V12、V13 的答复是“尽量减少对 python 的依赖，越原生越好”，对 V12 的理由是“选一个能支持更多模型的推理引擎，可以降低我们的兼容成本”。所以：

- 第一轮的 Python 方案都不做：`mlx_lm.server`、我们写的 Python 适配服务、LM Studio 的 `mlx-engine`，以及给它们用的“Python 环境”在线项（原 V4 的 A、B）。W3 整块删掉。
- MLX 换成原生的 mlx-serve（§4.6，V14 owner 同意）。它的在线项和 llama.cpp 是同一种：上游 GitHub Release 的一个归档，钉 SHA256 和字节数，节点自己下载，我们不分发（D31、D32 不变，`doc/licensing.md` 的口径不变）。在线项不用加新形式。
- §4.10 的 TTS 退路原来也是 Python（`qwen-tts`），一起改掉。
- 不自己写引擎和适配服务。owner 的意思是挑一个本来就支持很多模型的引擎，而不是我们去跟每个模型家族的模板、工具调用格式。

### 4.6 MLX 引擎：mlx-serve（V14，owner 同意）

12-03 第二次调研（§3.4 末尾的表）找到几个原生的 MLX 服务程序，owner 同意用 `ddalcu/mlx-serve`（V14）：

- **是什么。** Zig 写的服务，直接调 MLX 的 C 接口（`mlx-c`），同时内置 llama.cpp。不需要 Python。MIT；带的第三方代码是 Apache-2.0、BSD、MIT，GPL 的只是参考过、没有收进来（看过 v26.11.4 归档里的 `NOTICE`）。
- **读什么。** `--model` 接一个 MLX 权重目录或一个 `.gguf` 文件。它说支持的架构很多（`docs/models.md`），Qwen3.5 在列。这正合 owner 说的“支持更多模型”。
- **对外的协议。** OpenAI 兼容的 `/v1/chat/completions`（`tools`、`response_format`、思考、图片、流式）、`/v1/completions`、`/v1/embeddings`、`/v1/models`、`/v1/responses`，另有 Anthropic 的 `/v1/messages` 和 Ollama 的 `/api/*`。和 `mlx_lm.server` 不同，JSON Schema 和图片都有，所以换到 MLX 后，模型大概率不会丢能力（W0-3 核实）。
- **在线项。** 引擎 id `mlx`，构建只有 `darwin-arm64`，后端 `metal`。归档是 `mlx-serve-bin-macos-arm64.tar.gz`（v26.11.4 是 98 MB，解开约 300 MB：主程序 41 MB、`libmlx` 22 MB、`mlx.metallib` 223 MB、`libllama` 13 MB，另有 `LICENSE`、`NOTICE`）。和 llama.cpp 一样钉版本，升级时改引擎表、发 `ext-llm`。
- **系统要求。** 程序和 `libmlx` 的最低系统是 **macOS 26.2**（从 Mach-O 头里读的；内置的 `libllama` 是 13.3）。所以 macOS 14、15 的 Apple Silicon 用不了它，部署区把 MLX 显示为灰的，原因写“需要 macOS 26.2 以上”，这些机器仍用 llama.cpp Metal。测试机是 27.2.1。
- **启动。** `mlx-serve --model <权重目录> --host 127.0.0.1 --port <端口> --api-key-file <文件> --ctx-size <ctx> --log-file <我们的日志目录>`。它默认监听 `0.0.0.0`、默认日志写 `~/.mlx-serve/logs/`，这两项必须显式给。`--api-key` 默认只对非本机的请求要 key；文档里还提到 `--api-key-strict`，W0-3 核对能不能让本机请求也要 key（不能的话就是 V6 接受过的那条风险）。不开 `--lan-share`、`--lan-discover`、`--cache-transfer`。环境变量 `HF_ENDPOINT` 指向一个不可达的本机地址，防止它自己从 Hugging Face 下载。
- **只用它的对话这一小块。** 它的接口面很大：生图、视频、音乐、3D、局域网共享、按绝对路径加载别的模型（`/v1/load-model`）、从 Hugging Face 拉模型（`/api/pull`）。入口按引擎表只放行对话（以后可能加向量）的路径，别的路径一律 404；本机别的进程直连它的端口，靠 key 挡（见上）。
- **协议和 llama-server 的差别**（V12 的一：AICC 不分引擎）。没有适配服务了，差别分两种处理：
  - **寻址上的**：它的路径带 `/v1`，请求里的 `model` 可能要和它认的名字一致。这两样由引擎表写明（“引擎上的路径前缀”“发给引擎的模型名”），入口照着转。这只是地址，不动请求的字段，不算翻译协议。
  - **字段上的**：思考内容的字段名、思考开关、`usage` 里缓存命中的 token、流式的结尾、错误格式。W0-3 逐项对照 AICC `legacy-openai-chat-completions` 客户端对 llama-server 用到的那些。一样就不用管；不一样的，先看 AICC 的客户端能不能两种都认（例如思考内容同时认 `reasoning_content` 和 `reasoning`），这是客户端的通用宽容，不是为某个引擎开的特例；还不行的报给 owner，再定是换引擎还是别的办法。
- **就绪。** W0-3 核对它有没有 `/health`；没有就用 `GET /v1/models`。
- **探测。** 一级：`darwin-arm64`、macOS 26.2 以上。二级：`mlx-serve --version` 能跑。
- **内存。** Apple Silicon 只有系统内存池（第一期 §4.7），和 llama.cpp 在同一本账上。它自己也按“GPU 能用的内存”做加载前检查，放不下会拒绝加载，W0-3 看这和我们的账怎么对上（必要时 `--skip-mem-preflight`）。测试机 16 GB，只够 4B。
- **权重。** 格式 `mlx`，一个目录。首批 `qwen3.5-4b` 的 4bit 档（`mlx-community`，钉提交；V5）。这个仓库没有模型卡和许可元数据，许可按上游 Qwen3.5-4B 的 Apache-2.0 记，`origin` 写明是谁转的；不放心就改用带许可元数据的档。仓库里带着视觉权重，mlx-serve 用得上。
- **一致性测试**（照旧）。同一组请求（普通对话、流式、工具调用、思考开和关、JSON Schema、图片、超出上下文、坏的 key、`usage` 的字段）对 llama-server 和 mlx-serve 各跑一遍，比返回的结构和错误码。这是“验证引擎切换”（V3）的验收标准，也是以后加引擎的门槛；升级任何一个引擎时重跑。
- **以后可能用上的。** 它也读 GGUF，也做 Qwen3-TTS（CustomVoice、VoiceDesign 都有，但 Base 的克隆只用说话人特征，不按逐字稿），也做语音识别和向量。本期都不用：GGUF 和 TTS 在 Mac 上照旧用 llama.cpp，三个平台一致。

其它原生选项和为什么不选它们，见 §3.4 末尾的表。

### 4.7 引擎表和启动器要多表达的东西

| 新增 | 为什么 | 用在 |
| --- | --- | --- |
| 模式 `tts` | 入口按模式检查路径 | llama.cpp 的 TTS 协议 |
| 格式是文件还是目录 | 决定启动器拿到一个文件还是整个权重目录 | `gguf` 是文件，`mlx` 是目录 |
| 引擎上的路径前缀 | 入口路径到引擎路径，只是地址 | `mlx`：`/v1` |
| 发给引擎的模型名 | 引擎要求请求里的 `model` 是它认的名字时，入口把 JSON 体的 `model` 换成它（只换这一个字段，W0-3 确认要不要） | `mlx`（待定） |
| 引擎不支持的特性 | 入口 `/models` 按模型带上（再加上模型自己缺的，例如没有 `mmproj` 就没有图片），AICC 的发现读它，不会把做不了的请求路由过来 | `mlx`：W0-3 定 |
| 平台偏好 | 推荐用（§4.8），只在实测更快时写 | `mlx`：`darwin-arm64`（V3） |
| 构建的最低系统版本 | 探测和推荐用：版本不够时显示原因 | `mlx`：macOS 26.2 |

另外：选引擎的条件从“读得了格式”改成“读得了格式，并且有这个模式的协议”；PackageMeta 的 `model` 段按格式校验，目录格式不要求 `model` 角色的文件；`weights::locate` 对目录格式核对 `cydir` 里每个文件（含子目录）都以 Local Link 指向同一个根目录下同名的相对路径，返回这个根目录。

### 4.8 部署时选引擎和推荐

**部署选项**是一个纯函数（`local_models.rs`，和放置算术放在一起）。输入：一个目录模型的全部模型 App（`catalog.list` 的条目）、每个节点的 `model_runtime/status` 和设置、引擎表。输出每个“引擎 × 档 × 节点”一项：

| 字段 | 含义 |
| --- | --- |
| `engine`、`app_did`、`variant`、`node` | 哪个引擎用哪一档，在哪个节点上 |
| `backend` | 这个引擎在这个节点上会用的后端 |
| `fit` | 第一期的三档适配判断 |
| `engine_download_bytes` | 这个节点上还没有这个引擎时要下载多少，已有是 0 |
| `available`、`unavailable_reason` | 不能用的也列出来，写明原因，例如“需要 Apple 芯片”“需要 macOS 14 以上” |
| `recommended`、`reason` | 每个目录模型只推荐一项；理由是代码，界面翻译 |

**推荐的规则**，按顺序比：

1. 能用：引擎在这个节点的平台上有构建，一级探测说能用，读得了这一档的格式，有这个模式的协议。
2. 放得下的程度：整个进 GPU，好于部分在 CPU，好于纯 CPU，好于放不下。Apple Silicon 和核显只有一个池，几个引擎在这条上打平。
3. 平台偏好（引擎表的 `preferred_on`）。V3 定 MLX 写不写。
4. 不支持的特性少的引擎优先。打平时 llama.cpp 胜出，因为它有图片、JSON Schema 和 key。
5. 同一个引擎的几档里，取放得下的最大一档（第一期 §4.12 已经这么排）。

多个节点时按第一期 `choose_node` 的结果取节点。beta 2.2 只有一个节点。

**选择怎么带到安装后。** 新的 kRPC `deploy.prepare {app_did, engine}`（管理员）：检查这个引擎读得了这一档，写进设置的 `models.<AppId>.engine`，返回系统安装对话框要的标识。安装流水线不改。`local-models` 给新装的模型填 `model` 段时，引擎按这个顺序取：设置里记的；没记（从应用管理、命令行装的）取推荐的；都没有取第一个读得了的。装好以后改引擎还是 `model.set`。

另加 `deploy.options {catalog}`，界面打开模型详情时按目录模型取一次。

### 4.9 界面（AI Center → 模型 → 模型详情 →“本地部署”）

- **引擎一行。** 列出这个目录模型在这台设备上的引擎：推荐的那个默认选中，标“推荐”，下面一句理由（例如“这台设备有 NVIDIA 显卡，用 CUDA”“两者速度相近，llama.cpp 支持图片和结构化输出”）。不能用的引擎显示为灰的，点开看原因。只有一个引擎时这一行也显示，只是没得选。
- **档的列表** 只列选中的引擎读得了的档。每行和第一期一样有大小、适配判断、许可，另加“第一次使用还要下载引擎（约 X）”。
- **部署** 先调 `deploy.prepare`，再打开系统安装对话框。对话框只在 `model` 类型的内容里多一行“推理引擎”。
- **已装一档时**（P6）：别的档、别的引擎的部署按钮都换成“先删掉已装的那一档”。从 GGUF 换到 MLX，就是删掉 GGUF 档再装 MLX 档；新装的这一档成了这个目录模型唯一的一档，入口上的名字还是目录 id，AICC 里的精确模型名和用途表里的选择不变（第一期 §4.11）。
- **本地模型列表** 每行多显示引擎。
- **TTS 模型** 的详情里写明“用于个人音色，录音最长 30 秒”；本地模型列表里不显示上下文长度。
- **硬件与引擎面板** 列出 `mlx` 引擎（mlx-serve）的下载状态、版本；macOS 低于 26.2 时写明用不了的原因。
- 文案进全部 9 种语言，按手机宽度验收。

### 4.10 退路：llama.cpp 上的 TTS 不能用时

W0-1 如果发现 llama.cpp 上的 Qwen3-TTS 慢得不能用（例如 CPU 上明显慢于 11-30 实测的实时率约 6）或者声音明显差：

- 原来的退路是 Python 的 `qwen-tts`，按 owner 12-03“尽量减少对 python 的依赖”不再考虑。
- 先看 llama.cpp 上游：这块 11 月才合入，修得快，钉一个更新的版本可能就好了。
- Mac 上可以用 mlx-serve 的 Qwen3-TTS（§4.6），它只用说话人特征克隆、不按逐字稿，效果要听过才知道；Linux 和 Windows 上没有原生的替代。
- 到时把实测结果报给 owner 再定，本单不预留。

### 4.11 安全、隐私、许可

- 引擎都只监听 `127.0.0.1`（mlx-serve 默认是 `0.0.0.0`，启动时必须给 `--host 127.0.0.1`）。mlx-serve 要 key（本机请求是否也要，W0-3），`HF_ENDPOINT` 指向不可达的地址，不开局域网共享和缓存传输；入口只放行对话路径。DV 用 `strace`（Linux）和 `lsof`、`nettop`（macOS）确认推理期间没有非回环连接。
- 日志、错误消息、状态键里没有旁白、逐字稿、录音。AICC 自己的 `aicc.llm.input` 日志会记请求正文（第一期 §10.4 第 10 条），W0-5 看它对 `audio.tts` 记了什么，录音和逐字稿不能进日志。
- 参考录音是用户的生物特征数据，存在 AICC 的库里，只发给本 Zone 的 `local_inference` 实例（V2）。
- 权重许可：Qwen3-TTS 和 Qwen3.5 都是 Apache-2.0。转换出来的 GGUF 是我们分发的衍生品，带上游的许可和出处（V1）。
- mlx-serve 和 llama.cpp 一样由节点从上游 GitHub Release 下载，我们不分发。在线项的 `license` 写明 MIT 和归档里的 `NOTICE`。

### 4.12 第一期规划的第二期和留下的事：逐项核对

第一期写 §4.13 时只是方向，原话是“动手前各自另出设计”。下面对照 `b487ea26c` 的代码逐项看现在是什么样、放不放进本期。

#### 4.12.1 第一期 §4.13 的九项

| 项 | 现在的代码 | 建议 |
| --- | --- | --- |
| **多节点**（S4：AICC 所在的节点没有 GPU，模型在别的节点上跑） | 调度已经按节点做（M6）。但第一期列的四件都没有：节点只从本机的 named store 找权重（`kernel/node_daemon/src/model_runtime/weights.rs`）；入口只转给 `127.0.0.1:{port}`（`frame/local_models/src/entry.rs:194`）；模型只放到 OOD 和 Server 类型的节点（`kernel/scheduler/src/scheduler.rs:1123`），带独显的桌面机多半是 Desktop 类型；界面不分节点。我们也没有多节点的测试环境（PVE 上的 300–303 是三个各自独立的 Zone） | **不做**（V8）。四件里“节点之间取权重”“Desktop 节点参与放置”是对所有 App 的通用改动，工作量大，又没有环境验证。本期做完后有一处减负：TTS 的音色改由 AICC 保存（V2），引擎不再有设备侧状态，第一期“带设备侧状态的引擎固定在一个节点”的约束没有了 |
| **通用的 App 发布路径**（M1） | 对所有 App 都缺。官方权重走订阅，不需要它（P1） | **不做**。不是本地模型的事，要支持别人发布的权重时再议 |
| **界面放开同一个模型的多个档**（P6） | 底层不拦，部署区拦着（`frame/desktop/src/app/ai-center/components/models/LocalDeployment.tsx`）。本期部署区加了引擎一行，GGUF 档和 MLX 档之间同样拦着（§4.9） | **不做**（V8）。到时要定的是模型页、用途表里两个“同一个模型”怎么呈现，本期没有这个需求 |
| **按硬件选子包**（M5） | 子包的选择条件只有 OS 和架构。现在没有“只为适配硬件”的权重变体：MLX 档是另一种格式，按 M5 是另一个 App；TTS 不分硬件 | **不做**。没有用得上的变体 |
| **引擎直接从 named store 读权重**（N8 后半句） | llama.cpp 按路径加载（第一期改成了 DirectIO，`--load-mode dio`），`mlx-lm` 也按目录读，都要本机有完整文件 | **不做**。引擎不支持 |
| **第二个引擎：TTS**（Q11） | 本单 §4.2–4.4。第一期说到时一起定的四件：选哪个引擎（llama.cpp，不需要第二个引擎）；Python 引擎怎么打包（不用了：owner 要原生，§4.5）；音色放哪（AICC 的库，V2）；模型名对应协议客户端要不要落到发现结果里（不要：V12 选了 AICC 不分引擎） | **做**，就是本单的第一块 |
| **回收策略随资源池变**（Q6） | 入口每秒扫一遍，`OnDemand` 的模型没有请求、没人等、过了 `idle_exit_secs` 就停（`frame/local_models/src/service.rs:713-722`），不看池的松紧。入口知道每个模型有几个请求在等（`waiters`、`requesting`），也就知道有没有别的模型在等同一个池 | **做**（V9），改动小，只在入口。见 §4.12.3 |
| **立即调度**（M3） | 调度器每 5 秒一轮，没有唤醒的入口（`kernel/scheduler/src/system_config_agent.rs:3486`）。第一期 DV 5 实测从申请到引擎进程启动 5.6–8.6 秒，在 M3 说的“最多约 10 秒”以内 | **不做**（V8）。W0-1 量 TTS 的冷启动；如果第一次合成要等得太久，再单独做 |
| **安装前的能力检查用对的数**（P4） | 对模型 App 已经有了：Control Panel 检查安装时按节点的内存池算适配，放不下给 `model_no_fit` 警告（`frame/control_panel/src/model_apps.rs:305-334`），第一期 DV 12 验过。剩下的“把 AppDoc 的 `req_capbilities` 接到节点内存池”只对非模型 App 有意义 | **不用做**，对模型来说已经完成 |

#### 4.12.2 第一期 §10.5 留下的

| 项 | 现在的代码 | 建议 |
| --- | --- | --- |
| 线上的 `local-models` 订阅没签发 | aimeta 对这个命名空间回 404，客户端用预装的 | 本期发布前置第 3 条（§7），要 owner |
| 已有 Zone 的升级路径 | 启动配置只在第一次启动时写，已有的 Zone 没有 `services/local-models/spec` | **不做**。AGENTS.md：开发阶段不做旧版本兼容 |
| **平台**：Windows 没编译，macOS 没跑，没有 GPU | 第一期 §8 的平台表只做了 Linux 无 GPU | **做**。RTX 3060 补 CUDA、Vulkan；Apple Silicon 补 Metal（V7）；Windows 在 113 上编译并在 CPU 上跑一遍（113 有 Rust 构建环境）。见 §8 |
| **真实引擎的向量和重排没测** | 首批四个模型 App 都是对话模型，没有向量、重排模型。AICC 的 `rerank` 客户端要 `results[].document` 和 `relevance_score`，llama-server 的返回里有没有 `document` 没核对 | **可选**（V10）。加一个小的向量模型 App 和一个重排模型 App（例如 Qwen3-Embedding-0.6B、Qwen3-Reranker-0.6B，W0-7 核对有没有官方 GGUF），真实引擎经 AICC 各跑一次。Agent Memory 以后会用到本地向量 |
| 真实引擎的测试没进 CI | node_daemon 的真实 llama-server 测试是 `#[ignore]`，只在本机跑过 | **可选**（V10）。放进 `ext-llm.yml`：它已经按清单下载核对每个在线项、在 Linux CPU 版上跑 `--version`，再加一步用最小的模型跑这个测试。只在发布 ext-llm 和手动时跑，不进每次的 dev-tests。升级 llama.cpp 时最需要它 |
| 用测试引擎跑整套场景 | 已经改用真实 CPU 引擎（第一期 §10.5） | **不做**，已被替代 |
| **已知问题：`model.set` 改了 `ctx_size` 又改回来，会重新套用旧的实测值** | 实测值由 `apply_measured` 写进 `need_mb`，条件是“这次运行的引擎、`ctx_size`、`parallel`、内容和现在的设置一致”（`service.rs:951-989`）；改回原值后，停着的实例留下的分配和旧的上报又对上了 | **做**，小。W0-6 先复现，确认旧值在什么情况下是错的再改 |
| **已知问题：安装对话框的磁盘提示用整份权重的大小，后端只比还要下的部分** | 下了一半再装时，界面说放不下、后端放行，或者反过来 | **做**，小。对话框用检查结果里后端算的那个数 |
| **已知问题：没有 mmproj 的模型也会被路由到图片请求** | 入口的 `/models` 对每个模型都只写 `"unsupported_features": ["web_search"]`（`entry.rs:268`）。AICC 的发现只从 `/models` 读上下文长度（`provider/builtin/openai_responses_compatible.rs:463-465`），每个模型的不支持特性固定是空的（同文件 `:292`）；而库存本来就会按 `unsupported_features` 去掉能力（`provider/inventory.rs:1264-1266`），只是没人填 | **做**。入口按模型算：没有 `mmproj` 的加图片输入；`mlx-lm` 的模型加图片和 JSON Schema（§4.6）。AICC 的发现读入口给的这个字段。这正是 MLX 也要的那一半，所以原来“看 W0-3 再说”的 W2-4 拆成两步：读不支持的特性（一定做，W2-4），按模型指定协议客户端（看 W0-3，W2-5） |
| 已知问题：kernel service 的 Disable 不停进程（第一期 DV 6） | node_daemon 的通用问题，不是 `local-models` 的 | **不放进本单**（V8）。另开一个 issue 给 node_daemon |
| 界面上看到没改的：模型 App 的安装对话框写“内容：在你的设备上运行的代码”“来源：一个链接” | 安装器不分 App 类型用同一套文案（`frame/desktop/src/i18n/app-installer.ts:285` 的 `appInstaller.content.node_code` 等） | **做**，小。`model` 类型用自己的文案：内容是“模型权重，不含可执行代码，由系统的推理引擎运行”，来源写订阅和下载地址的主机名；W6-1 本来就要在这个对话框里加“推理引擎”一行，一起做，9 种语言 |
| 第一期 §6.5、§10.2 替 owner 定的取舍 | 已经实施 | 不在本单重复，owner 过目时看第一期原文 |

另外第一期没写、本期要补的一件：**个人音色没有注册的入口。** 现在注册音色只能写代码调 websdk 的 `aicc_client.ts`，Desktop 没有界面，`buckyos-agent` 只有用音色的 `text_to_speech --voice-ref`，没有注册、列出、删除的命令。场景 T1 的用户无从下手。见 §4.12.4。

#### 4.12.3 回收策略：到时间后没人要就不退（V9）

Q6 说池宽松时 idle 可以无限大，Q7 说没到 idle 时间的不能提前停。“池宽松”最直接的判断是：有没有别的模型在等这块内存。所以：

- `OnDemand` 的模型过了 `idle_exit_secs` 以后，只有同一个池上有别的模型在等（请求在等分配，或者 `model.load`、`keep_loaded` 在申请）时才退出；没人等就继续留着，下一个请求不用冷启动。
- `idle_exit_secs` 的意思从“空闲这么久就退”变成“空闲至少这么久才让出”。Q7 不受影响：没到时间的照旧不让。
- 别的模型在等时，它要多等这个模型停止的时间（宽限期内），M3 说的 10 秒以内。
- 判断只在入口里做（它是唯一知道所有模型请求和等待的地方），调度器、node_daemon 不改。不加设置项（“机制越少越好”）；还想到时间就退的模型，管理员把池上限调小，或者手工 `model.unload`。

代价：池是给模型划的预算（总内存减去给系统留的），模型一直占着时，这部分内存别的 App 和容器用不到；现在模型空闲退出后它们是能用的。对策是池的上限（`limit_mb`），管理员已经能设。记为风险（§9）。

#### 4.12.4 个人音色的注册入口

- **位置：个人资料页的“AI 素材”**（V2、V11）。点头像卡片上的“管理账户”，打开“用户与 Agent”里自己的那一页（`frame/desktop/src/app/users-agents/components/detail/SelfDetailPage.tsx`），在资料、DID、安全、社交账号之外加一组“AI 素材”，现在只有一项“我的声音”。这是 owner 说的“profile 入口里的 AI 素材管理”的简单版本：只有这一种素材；数据仍由 AICC 保存，页面只调 `audio.voice.*`；不新建素材服务，也不把录音放进用户的文件夹。以后有别的素材再加项，那时再看要不要统一的存放。（owner 写的是“设置 → 个人”，设置 App 里没有这一页，这是我的理解，§6.1。）
- **我的声音**：新建时给出一段要读的文字（这段文字就是逐字稿，用户不用自己打字，9 种语言各一段），录音（最长 30 秒，浏览器录音，到 30 秒自动停），或从 Zone 里选一个音频文件（系统文件选择器，选文件时再填逐字稿）；试听；勾选同意（`consent`，现在的接口就有）；列表、改名、删除。手机宽度验收，BuckyOS APP 里也要能录。
- **命令行**：`buckyos-agent` 加 `voice create|list|delete`，从文件注册，给 Agent 和脚本用；`text_to_speech --voice-ref` 不变。
- 只有部署了本地 TTS 模型时才能新建；没有时写明“请管理员在 AI Center 的模型页部署 Qwen3-TTS”，是管理员时给链接。

## 5. 与其它 TODO 的关系

- [第一期](local-model-runtime-todo.md)：本单实现它 §4.13 的“第二个引擎（TTS）”，结果是 TTS 不需要第二个引擎；另外新增 MLX 和部署时选引擎。第一期的结构（模型 App、调度、入口、`local`）不变。
- [个人音色](aicc-audio-tts-personal-voice-todo.md)：它“没做 / 待 owner”里的“打包、谁来启动、API Key 怎么分发”由本单解决：后端就是 llama.cpp，由系统装、系统起停，key 由 `local-models` 管。它的取舍第 1 条（选 vLLM-Omni 口径）对本地模型不再适用，对用户自己的 vLLM-Omni 仍然适用。V2 定了以后，分支 `feature/qwen3-tts-server` 删除（§4.10 的退路要用时从这个分支取回 `server.py`）。
- [扩展包](opendan-exttools-cross-platform-todo.md)：`ext-llm` 多一个在线项（mlx-serve），形式不变。
- [协议客户端清单](../doc/aicc/protocol_clients.md)：新增 `llama-server-tts`；可能新增“发现结果按模型指定协议客户端”。
- [用途路由](aicc-user-centric-routing-todo.md)：AICC 不自动换模型。本地 TTS 加载不了时返回真实错误。
- 第一期 §4.13 的其余几项（多节点等）留在第一期文档里，本单 §4.12.1 写了现状和不做的理由；以后做时各自另出设计。
- node_daemon：kernel service 的 Disable 不停进程（第一期 DV 6），另开 issue，不在本单。
- [系统文件选择器换用](sysdlg-select-adoption-todo.md)：“我的声音”从 Zone 选音频文件用它。
- “用户与 Agent”的个人资料页（`SelfDetailPage`）：加“AI 素材”一组；以后 profile 里的 AI 素材管理从这里长出来。

## 6. 裁决

### 6.1 第一轮（2026-12-03）

“owner 答复”一列是原话。

| # | 问题（简） | owner 答复 | 落到哪里 |
| --- | --- | --- | --- |
| V1 | TTS 的权重由我们从 Qwen 官方仓库转成 GGUF | 可以转，我们本来就是自己的源，有这个处理条件。 | 照原方案：§4.3、W0-2、W1-4 |
| V2 | 个人音色改由 AICC 保存参考录音，每次合成带给引擎 | 可以。产品长期规划上，用户的profile入口里会有自己的各种AI素材管理。如果觉得用这个体系管理更简单可以先做个简单版本 | 录音照原方案存在 AICC。个人资料页加一组“AI 素材”，第一项是“我的声音”，作为这个体系的简单版本：现在只有这一种素材（§4.12.4） |
| V3 | MLX 还做吗，Apple Silicon 上默认推荐谁 | 做，这个主要是验证一下我们的内核对本地推理引擎切换的能力。我看LM Studio在管理本地推理引擎上很流程，是不是可以参考一下？（似乎LM Studio处理了API格式的问题） | 做。目的定为“验证引擎切换”，默认推荐照原建议。LM Studio 的调研见 §3.5，据此改了 MLX 的方案（§4.6），新问题 V12、V13 |
| V4 | MLX 怎么装到节点上（A、B、C） | 没有答复 | 和 V13 连在一起，§6.2 再问；第二轮的结论是不用 Python，A、B 都不做，在线项不加新形式 |
| V5 | MLX 首批只做 4B 的 4bit 档 | 按推荐 | §4.6 |
| V6 | `mlx_lm.server` 没有 API key | 接受 | 换成 mlx-serve 后：它有 key，但默认只管非本机的请求；`--api-key-strict` 能不能管本机，W0-4 核对 |
| V7 | Apple Silicon 的测试设备 | buckyos@192.168.1.183,可以免密登录 | 12-03 登录核对：Apple M4、10 核、16 GB、macOS 27.2.1，磁盘剩 171 GB；没有 Homebrew 和 uv。见 §8 |
| V8 | 第一期规划里本期不做的几项 | 同意 | §4.12.1 |
| V9 | 回收策略：过了 idle 没人等就不退 | 好，按你的建议 | §4.12.3、W7-1 |
| V10 | 三件可选的事 | 按你的建议 | 做 (a) 向量、重排模型 App 和 (b) 真实引擎测试进 CI，不做 (c) 归档续传 |
| V11 | “我的声音”放在哪，要不要命令行 | 设置->个人，V2我也弹了这个问题。 | 放在个人资料页（见下）；命令行没有答复，按建议做 |

**V11 的位置是我的理解，请确认。** 设置 App 里现在没有“个人”页（页面是通用、存储、外观、通知、Zone、集群、Agent 运行环境、隐私等）。点头像卡片上的“管理账户”打开的是“用户与 Agent”里自己的那一页（`frame/desktop/src/app/users-agents/components/detail/SelfDetailPage.tsx`：资料、DID、安全、社交账号），这就是 V2 说的“profile 入口”。所以我把“AI 素材”放在这一页。如果你指的是在设置 App 里新开一页“个人”，告诉我，只改界面的位置。

V11 的位置：owner 第二轮没有改，按上面的理解做。

### 6.2 第二轮（2026-12-03）

| # | 问题（简） | owner 答复 | 落到哪里 |
| --- | --- | --- | --- |
| V12 | 引擎之间的协议差别在哪一层抹平：一是每个引擎对 BuckyOS 讲同一套协议，二是各讲各的、入口和 AICC 按引擎加特例 | 所以选一个能支持更多模型的推理引擎，可以降低我们的兼容成本。按你的建议处理吧 | 选一：AICC 不分引擎。另外记下 owner 的原则：选本来就支持很多模型的引擎，不要我们去跟每个模型的兼容 |
| V13 | MLX 引擎由什么组成：a `mlx_lm.server`；b Python 适配服务加 `mlx-lm`；c Python 适配服务加 `mlx-engine`（连带 V4） | V12，V13 我不太了解，尽量减少对python的依赖，越原生越好 | 三个都是 Python，都不选。V4 的 A、B 也不做（Python 环境在线项删掉）。重新调研了原生的 MLX 程序（§3.4 末尾），建议 mlx-serve，见 V14 |

当时问 V13 用的 a、b、c 对比表已经删掉：三种都要 Python，都不用了。

### 6.3 第三轮（2026-12-03）

| # | 问题（简） | owner 答复 | 落到哪里 |
| --- | --- | --- | --- |
| V14 | MLX 引擎用 mlx-serve（`ddalcu/mlx-serve`，Zig 写的原生程序，MIT，不需要 Python）。好处：单个程序，从它的 GitHub Release 下载，我们不分发；读 MLX 目录和 GGUF，支持的架构多；原生就有工具调用、JSON Schema、图片和思考。代价：要 macOS 26.2 以上；主要是一个人维护；接口面很大，只放行对话的路径。别的选项：Ollama（自带模型仓库）、SwiftLM（没核实）、自己用 `mlx-swift-lm` 写（兼容成本高） | 同意用 mlx-serve，更新文档吧 | §4.6、W4。一个人维护的风险按 §9 处理：钉版本，升级前跑一致性测试；项目停了换别的原生程序，只动引擎表的一项 |

所有问题都已答复，本单没有待裁决的事。

没有列成问题、我定的取舍（owner 可以随时改）：

| 取舍 | 我定的 | 在哪里 |
| --- | --- | --- |
| 引擎选择怎么带到安装后 | 安装前用 `deploy.prepare` 记进 `local-models` 的设置，不改安装流水线 | §4.8 |
| 部署区的样子 | 先选引擎（默认选中推荐的），再选档；只有一个引擎时也显示这一行 | §4.9 |
| 推荐打平时 | 不支持的特性少的引擎优先，所以 Apple Silicon 上打平时是 llama.cpp | §4.8 |
| TTS 首批 | 1.7B Base 和 0.6B Base，不做 CustomVoice、VoiceDesign（llama.cpp 不支持） | §4.3 |
| 模型 App 安装对话框的文案 | 内容写“模型权重，不含可执行代码，由系统的推理引擎运行”，来源写订阅和下载地址的主机名 | §4.12.2 |
| 没有 mmproj 的模型 | 入口把图片输入报成不支持，AICC 的发现读它；不在 AICC 的目录里按本地档另写一份能力 | §4.12.2 |
| “我的声音”的逐字稿 | 给出一段固定的文字让用户照着读，不让用户自己打逐字稿；从文件注册时才要填 | §4.12.4 |
| “AI 素材”的简单版本 | 个人资料页里一组“AI 素材”，现在只有“我的声音”；数据仍由 AICC 保存，页面只调 `audio.voice.*`，不新建素材服务、不把录音放进用户的文件夹 | §4.12.4 |
| V11 的命令行 | owner 没有答复，按建议做 `buckyos-agent voice` | W8-2 |

## 7. 任务

改动落在 buckyos（引擎表、node_daemon、`ext-llm` 的清单、`local-models`、AICC、界面、`buckyos-agent`）。在线项不加新形式，buckyos-websdk 和 cyfs-ndn 预计不用改。

建议的顺序：W0 → W7 → W1、W2（TTS）→ W8（我的声音）→ W4（MLX）→ W5、W6（部署时选引擎）→ W9。W0-3、W0-4 在 Mac 上先看 mlx-serve，结论决定 W4-1、W4-3 里“发给引擎的模型名”和 W2-5 要不要做。

**发布前置**（要 owner 或运维）：

1. 把转换好的 TTS 权重、MLX 4B 和（V10 选 a 时）向量、重排模型放上 aimeta 的下载服务。
2. 发布带 mlx-serve 在线项的 `ext-llm` 新版本（按第一期 §10.6 的流程）。
3. 官方订阅源签发 `local-models` 命名空间（第一期还没签发，现在靠预装）。

### W0 核对（先做，结论写回 §3）

- [x] **W0-1** llama.cpp 跑 Qwen3-TTS（b12774）：启动参数；`/v1/audio/speech` 是否收 `speaker_ref_b64`、`speaker_ref_text`，`lang` 收什么值，收哪些录音格式；同时处理几个请求；默认日志里有没有 `input`。在本机 CPU 和 RTX 3060 上量 1.7B、0.6B 的加载时间、实时率、内存和显存，和 11-30 的 Python 版对比；英文、日文各听一遍克隆效果。
- [x] **W0-2** 转换：用 b12774 的 `convert_hf_to_gguf.py` 把两个 Base 转成 bf16 GGUF 和带编码器的 mmproj，转两遍逐字节比；记下转换要的 Python 依赖；大小。
- [x] **W0-3** mlx-serve 的协议（在 `192.168.1.183` 上，v26.11.4，`qwen3.5-4b` 的 MLX 4bit）：先列出 AICC 的 `legacy-openai-chat-completions` 客户端对 llama-server 实际发和读哪些字段（思考开关、思考内容、工具调用、输出上限、`usage` 里的缓存 token、流式的结尾、错误格式），再逐项看 mlx-serve 怎么回；`--model` 下请求里的 `model` 怎么处理、`/v1/models` 的 id 是什么（决定要不要“发给引擎的模型名”）；JSON Schema 和图片在 Qwen3.5 4B 上是不是真能用；GPU 可用内存的上限、它自己的加载前检查和实测占用；和 llama.cpp Metal 在同一模型、同等量化下的首字延迟和生成速度（V3 的推荐）。
- [x] **W0-4** mlx-serve 的边界（同一台 Mac）：`--api-key-strict` 能不能让本机请求也要 key；有没有 `/health`；只给 `--model` 时，`/v1/load-model`、`/api/pull`、生图这些接口还在不在、能不能关；不开局域网共享时，启动、加载、推理、空闲 10 分钟里有没有对外连接（`lsof`、`nettop`），设了 `HF_ENDPOINT` 后会不会去下载；`--log-file` 指定后日志里有没有请求正文；收到 SIGTERM 多久退出（它默认最多等 45 秒写 SSD 缓存，`--shutdown-persist-secs`）。
- [x] **W0-5** AICC：`local` 下对话模型和 TTS 模型各自选到对的客户端；音色记录加“AICC 保存”要改的地方（`voice.rs`、存储、DV 脚本）；录音转格式用什么（AICC 现有的音频处理）；`aicc.llm.input` 日志对 `audio.tts` 记什么；图片输入、JSON Schema 在 AICC 的能力表里叫什么名字（入口要报的就是它）。
- [x] **W0-6** 复现第一期的已知问题：`model.set` 改 `ctx_size` 再改回后 `need_mb` 变成什么、为什么错；安装对话框的磁盘提示和后端检查各用哪个数。
- [x] **W0-7**（V10 选 a 时）向量、重排模型：Qwen3-Embedding-0.6B、Qwen3-Reranker-0.6B 有没有官方 GGUF 和许可；llama-server `/rerank` 的返回里有没有 AICC 的 `rerank` 客户端要的 `results[].document`。

### W1 TTS（llama.cpp）

- [x] **W1-1** buckyos-api：`ModelMode::Tts`；llama.cpp 的 TTS 协议；选引擎的条件加“有这个模式的协议”。
- [x] **W1-2** node_daemon：llama.cpp 启动器按 W0-1 加 TTS 的参数；真实引擎的 `#[ignore]` 测试（CPU 上 0.6B 带参考录音合成一句；无 key 401；日志里没有正文）。
- [x] **W1-3** 入口：`tts` 模式的路径检查；`/models` 带 TTS 模型。
- [x] **W1-4** 权重：`build_model_apps.py` 加转换这一步；`models.json` 加两个 Base；订阅源、预装、`feed.lock.json`。——12-03 已上传 aimeta、生成模型 App、锁定 `feed.lock.json`（§10.7）。

### W2 AICC

- [x] **W2-1** 协议客户端 `llama-server-tts`：合成请求、参考录音和逐字稿、语言；测试和快照。
- [x] **W2-2** 音色由 AICC 保存（V2）：注册、合成、删除；存储 8 → 9；两种音色并存。
- [x] **W2-3** `buckyos-local` 挂 `llama-server-tts`；Provider Rules 加两个 TTS 模型（`audio.tts → audio.speech`）；快照、生成文档、`config-feed lock`。
- [x] **W2-4** 每个模型不支持的特性：入口的 `/models` 按模型算（引擎表里引擎不支持的，加上模型自己缺的，例如没有 `mmproj` 就没有图片输入）；AICC 的 `standard-models` 发现读 `buckyos.unsupported_features`（`openai_responses_compatible.rs:292`），库存按它去掉能力。修掉第一期“没有 mmproj 也被路由到图片”。测试：没有 mmproj 的模型不进图片用途，有的照旧进；快照只变 `buckyos-local` 的条目。
- [x] ~~**W2-5**（只在 W0-3 发现字段有差别时）AICC 的 `legacy-openai-chat-completions` 客户端对这些差别做通用的宽容（例如思考内容两种字段名都认），不按引擎分支；快照、测试。~~ 不需要：W0-3 没有发现字段上的差别（§3.6）。

### W3（删除）

原来是 Python 环境在线项。owner 12-03 要尽量不依赖 Python，MLX 改用原生的 mlx-serve（§4.5），在线项不加新形式。

### W4 MLX 引擎

- [x] **W4-1** buckyos-api：目录格式、引擎上的路径前缀、发给引擎的模型名（W0-3 说要才加）、不支持的特性、`preferred_on`（V3）、构建的最低系统版本；PackageMeta 按格式校验；`mlx` 进引擎表，只列对话的路径。
- [x] **W4-2** node_daemon：`weights::locate` 的目录形式；`LaunchSpec` 加权重目录；mlx-serve 的启动器（`--host 127.0.0.1`、key 文件、`--ctx-size`、`--log-file`、`HF_ENDPOINT`，按 W0-4 关掉能关的）、探测（macOS 版本、`--version`）、停止的宽限（按 W0-4 的结果）。
- [x] **W4-3** 入口：路径前缀、发给引擎的模型名（只换 JSON 体的 `model` 这一个字段；别的引擎请求体逐字节不变）；引擎表里没有的路径 404。
- [x] **W4-4** 引擎一致性测试（`ext-llm`）：同一组请求对 llama-server 和 mlx-serve 各跑一遍，比结构和错误码；`ext-llm.yml` 在 Linux 上只跑 llama-server 那一半（mlx-serve 只能在 Mac 上跑），Mac 上手工跑全部。
- [x] **W4-5** `ext-llm`：mlx-serve 的在线项（`darwin-arm64`，GitHub Release 的归档，钉 SHA256 和字节数，`license` 写 MIT 和归档里的 `NOTICE`）；`ext-llm.yml` 发布前下载核对。
- [x] **W4-6** 权重：`qwen3.5-4b` 的 MLX 档（V5），`models.json`、订阅源。——12-03 已上传 aimeta，进了预装订阅源（§10.7）。

### W5 部署选项和推荐（`local-models`）

- [x] **W5-1** 纯函数和单测（§8 的每条规则）。
- [x] **W5-2** `deploy.options`、`deploy.prepare`；`catalog.list` 带选项；填 `model` 段时按“记下的、推荐的、第一个”取引擎；`model.list` 带引擎。

### W6 界面

- [x] **W6-1** 部署区：引擎一行和推荐、按引擎过滤的档、引擎下载量；`deploy.prepare` 后开安装对话框；对话框里的“推理引擎”。
- [x] **W6-2** 本地模型列表的引擎；TTS 模型的说明；硬件与引擎面板的 `mlx` 引擎。
- [x] **W6-3** datamodel、mock、9 种语言、e2e（手机宽度）。

### W7 第一期留下的（§4.12）

- [x] **W7-1** 回收策略（V9）：`service.rs:713-722` 过了 `idle_exit_secs` 后，只在同一个池上有别的模型在等时才停；单测覆盖“没人等就留着”“有人等就让出”“没到时间有人等也不让”（Q7）；`doc/aicc/local_models.md` 里 idle 的说法跟着改。
- [x] **W7-2** `model.set` 改回 `ctx_size` 后套用旧实测值（按 W0-6 的结论改 `apply_measured`），先写一个修复前失败的测试。
- [x] **W7-3** 安装对话框的磁盘提示用后端检查的那个数。
- [x] **W7-4** 安装对话框对 `model` 类型的文案（内容、来源），9 种语言；和 W6-1 的“推理引擎”一行同一处。
- [x] **W7-5** Windows：在 113 上编译 `node_daemon`、`local_models`，CPU 上部署 4B 对话一次（§8）。——见 §10.3。
- [x] **W7-6**（V10 a）向量、重排模型 App：`models.json`、订阅源；真实引擎经 AICC 各跑一次，AICC 的 `rerank` 客户端按 W0-7 的结论对上返回格式。——真实引擎经 AICC 已跑；正式订阅源待 owner（§10.6）。
- [x] **W7-7**（V10 b）`ext-llm.yml` 加一步：用 Linux CPU 版和最小的模型跑 node_daemon 的真实引擎测试。
- [ ] **W7-8** node_daemon 的 kernel service Disable 不停进程：开 issue，写清第一期 DV 6 的复现步骤（V8）。——复现了，根因在调度器而不在 node_daemon；issue 草稿在 §10.5，开 issue 待 owner。

### W8 我的声音（个人音色的入口，§4.12.4）

- [x] **W8-1** Desktop：个人资料页（`SelfDetailPage`）加“AI 素材”一组，第一项“我的声音”（V2、V11，§4.12.4）。照读的文字（9 种语言各一段，就是逐字稿）、浏览器录音（最长 30 秒，超出自动停）、从 Zone 选音频文件（系统文件选择器）、试听、同意、列表、改名、删除；没有部署本地 TTS 时的提示和链接。datamodel、mock、9 种语言、e2e（手机宽度），BuckyOS APP 里录一次。——BuckyOS APP 里还没录过（§10.3）。
- [x] **W8-2**（V11）`src/tools/buckyos-agent` 加 `voice create|list|delete`，用 websdk `aicc_client.ts` 已有的接口；`deno test`；`aigc_audio` 手册写进 `commands`。

### W9 文档和手册

- [x] **W9-1** `doc/aicc/local_models.md`：§11 引擎表（llama.cpp 的 TTS、`mlx`），“AICC 不分引擎”的约定（引擎之间只允许地址和能力上的差别）和一致性测试（“怎样加一个引擎”按它改写，写明只接原生的引擎），`mlx` 格式，转换权重的发布步骤，部署选项和推荐，新的 kRPC，回收策略，每个模型不支持的特性。
- [x] **W9-2** `doc/aicc/protocol_clients.md`（`llama-server-tts`，W2-5 时客户端的宽容）；个人音色的设计文档和 TODO（音色由 AICC 保存，录音保留到删除）。
- [x] **W9-3** 手册：`aigc_audio`（本地个人音色由系统部署，录音最长 30 秒，`voice` 命令）；`buckyos_admin/references/providers.md`（`local` 下的 TTS、MLX、向量和重排，回收策略）。
- [x] **W9-4** 第一期文档 §4.13 每项后面注一句“第二期见 local-model-phase2-todo §4.12.1”；实施记录写在本文末尾。

## 8. 测试与 DV

**纯函数（单元测试）：**

- Apple Silicon、一个 `mem` 池，4B 有 GGUF 和 MLX 两档：两个引擎都可用，在“放得下的程度”上打平；不写 `preferred_on` 时按“不支持的特性少”推荐 llama.cpp；写了时推荐 MLX。
- NVIDIA、显存放得下：推荐 llama.cpp 的 CUDA 后端；MLX 列为不可用，原因是“需要 Apple 芯片”。
- macOS 13 的 Apple Silicon：MLX 不可用，原因是“需要 macOS 14 以上”。
- 引擎还没下载：`engine_download_bytes` 是在线项的大小；已有时是 0。
- 记下的引擎读不了这一档：`deploy.prepare` 拒绝。
- 填 `model` 段：有记下的用记下的，没有用推荐的。
- `gguf` 的 TTS 模型只分给有 `tts` 协议的引擎；`mlx` 的对话模型不会分给 llama.cpp。

**入口（假的控制面）：** TTS 模型的 `/audio/speech` 转给引擎，别的路径 404；llama.cpp 的请求体逐字节不变；`mlx` 的路径加上 `/v1`，（W0-3 说要时）只换 JSON 体的 `model` 字段、别的字节不变；引擎表里没有的路径（例如 mlx-serve 的 `/v1/load-model`、`/api/pull`）404。`/models` 里没有 `mmproj` 的模型报图片不支持，有的不报。回收：过了 idle 没人等时不停；同一个池有别的模型在等时停；没到 idle 时有人等也不停；别的池上有人等不影响这一个。

**AICC：** 音色注册超过 30 秒被拒绝；合成请求里带上录音和逐字稿；钉死到绑定的模型、不换备选；删除后录音没了、引用作废；用户自己的 vLLM-Omni 实例照旧在设备上注册。发现读到不支持图片的本地模型不进图片用途。

**本机 Zone DV（Linux，CPU，经 AICC）：**

1. 模型页部署 0.6B Base：部署区引擎一行显示 llama.cpp（推荐）；安装对话框里有“推理引擎”。
2. `audio.voice.create` 注册音色；`audio.tts` 带 `voice_ref` 合成英文和日文各一句，第一次触发加载。
3. idle 退出后再合成，音色照常能用；卸载再装回同一个模型，音色照常能用（绑定的四项都没变）。
4. 和一个对话模型争同一个内存池：先到的先用，不提前停。
5. `audio.voice.delete` 后库里没有这条录音，引用作废。
6. `strace` 下合成期间引擎没有非回环连接；llama-server、`local-models`、AICC 的日志和状态键里没有旁白、逐字稿、录音。
7. `test/aicc_test/personal_voice_dv.ts` 改成对着 `local` 跑一遍。
8. “我的声音”：普通用户在手机宽度下照读录音注册，从 Zone 选一个文件注册，试听，删除；没部署 TTS 时看到提示。`buckyos-agent voice create` 从文件注册，`text_to_speech --voice-ref` 用它。
9. 回收：池上限只放得下一个，4B 过了 idle 没人用时一直留着（看 10 分钟）；这时请求 TTS，4B 让出、TTS 加载；TTS 过了 idle 后再请求 4B，TTS 让出。
10. 一个没有 `mmproj` 的对话模型（本机 DV 的 0.8B 去掉 mmproj）：带图片的请求不会路由到它；有 `mmproj` 的 4B 照旧能看图。
11. 安装对话框：模型的内容、来源文案；下到一半取消再装时，磁盘提示和后端检查一致。
12. （V10 a）向量、重排模型经 AICC 各跑一次。

**RTX 3060（照第一期 Q12，`win11gamer` 正常关机后把显卡直通给测试 VM）：** 1.7B Base 的克隆、实时率和显存；顺带做第一期 §8 平台表里的“Linux + NVIDIA：`cuda`，再切到 `vulkan`”。

**Apple Silicon Mac（V7：`buckyos@192.168.1.183`，M4、16 GB、macOS 27.2.1，免密 SSH；上面没有 Homebrew 和 uv，开发环境要先装）：** 先补第一期的 llama.cpp Metal（部署 4B GGUF、对话、空闲退出）和 TTS；然后 MLX：`ext-llm` 下载 mlx-serve（中途断一次网，重试后能装上）、部署 4B MLX 档、对话、思考开关、工具调用、JSON Schema、图片；`lsof`、`nettop` 确认它没有对外连接；引擎一致性测试两个引擎都过；两个引擎的速度对比写进 §3.4。**切换验证（V3 的目的）**：同一个调用方脚本经 AICC 用 `qwen3.5-4b@local` 跑对话、流式、工具调用、思考，先在 GGUF 档上，删掉装 MLX 档再跑一遍，脚本和 AICC 配置都不改、结果都对；MLX 档做不到的（如果 W0-3 发现有）不会路由过来；再换回 GGUF 档。在 macOS 低于 26.2 的机器上（如果能借到）MLX 显示为灰的、写明原因。推荐按 V3 的结论显示。

**Windows（113）：** 第一期没编译过 Windows，先在 113 上编译；部署 4B 对话一次、空闲退出；llama.cpp 的 TTS 在 CPU 上能合成。

## 9. 风险

- **llama.cpp 的 Qwen3-TTS 很新**（11-17 才有参考录音克隆），没有公开的速度数据，可能有 bug。W0-1 先量；不行就走 §4.10 的退路。升级 llama.cpp 时 TTS 也要重跑。
- **转换出来的权重是我们的产物。** 转换脚本的版本变了，输出可能变；我们要对它的正确性负责。对策是钉脚本版本、转两遍比字节、`origin` 写明命令。
- **录音的保留**（V2）。原来解码后就丢，现在要一直存到用户删除音色。它只在 AICC 的库里、只发给本 Zone 的本地实例，但备份、导出时会带着它。
- **参考录音最长 30 秒**，原来是 60 秒。已经习惯录长一点的用户会被拒绝；界面和手册写明。
- **CPU 上的 TTS 慢**（11-30 的 Python 版实时率约 6）。`local` 的 900 秒超时只够约 2.5 分钟的音频，长旁白要调用方分段。这在个人音色 TODO 里就存在，本单不解决，写进 `aigc_audio` 手册。
- **mlx-serve 主要是一个人维护**（V14 owner 已知并同意），2026-02 才创建，发版很勤。对策：钉版本，升级前跑一致性测试，不过就不升；项目停了就换别的原生程序（SwiftLM 等），只动引擎表的一项，AICC 和调用方不受影响。
- **mlx-serve 的接口面很大**（生图、视频、局域网共享、按路径加载模型、从 Hugging Face 下载）。我们只放行对话的路径，只监听回环，关掉能关的，`HF_ENDPOINT` 指向不可达的地址；本机进程直连它的端口，要看 `--api-key-strict` 管不管本机（W0-4）。
- **mlx-serve 要 macOS 26.2 以上。** 14、15 的 Apple Silicon 没有 MLX，只能用 llama.cpp Metal；对它们来说“部署时选引擎”只有一个选项。
- **协议字段上的差别**（W0-3）。如果 mlx-serve 的思考字段、`usage` 等和 llama-server 不一样，要在 AICC 的客户端里做通用的宽容（W2-5）；差别大到宽容不了，就要回到 owner 再定。
- **MLX 的协议差异。** 如果 W0-3 发现思考开关不同，就要做“发现结果按模型指定协议客户端”，这是 AICC 的通用改动，回归面不小。
- **Apple Silicon 的统一内存。** MLX 和 llama.cpp 记在同一个池里，但 macOS 对 GPU 可用内存另有上限，账上够、实际可能不够。对策是 `mem` 池的余量按实测定。
- **推荐可能过时。** 引擎之间的快慢随版本变，偏好写在代码里，跟引擎版本一起改；推荐只是默认选中，用户可以改。
- **测试设备。** Mac 只有 16 GB（V7），只能验证 4B；更大的 MLX 档、内存争用的场景要更大内存的 Mac。macOS 是 27，14、15 上的 `mlx-metal` wheel 没有设备验证。
- **aimeta 磁盘小。** 两个 TTS 档加 MLX 4B 约 9 GB，放得下；再加大模型的 MLX 档就要扩盘或换下载服务。
- **回收策略让模型常驻**（V9）。没人等时模型一直占着池里的内存，别的 App 和容器用不到；以前空闲退出后它们能用。池是按“总内存减给系统留的”算的，管理员没设上限时，一个 35B 可能一直占着二十多 GB。对策是池的上限，界面和手册写明“模型会留在内存里，直到别的模型要用”。
- **“我的声音”要录音权限。** 浏览器录音要 HTTPS 或 localhost，Zone 经网关访问时是 HTTPS；BuckyOS APP 的 WebView 要单独给麦克风权限（Android、iOS），W8-1 在 APP 里也验一遍。
- **多节点继续推迟**（V8）。S4（AICC 所在的节点没有 GPU）这期仍然不支持，带独显的 Desktop 类型节点还是不能放模型。

## 10. 实施记录（2026-12-03）

### 10.1 落点

| 部分 | 改了什么 |
|---|---|
| buckyos-api `local_models.rs` | `ModelMode::Tts`；`gguf`、`mlx` 两种格式；引擎表加 `MLX_BUILDS`（`darwin-arm64-metal`，在线项 `mlx-serve`，最低 macOS 26.2）、路径前缀 `/v1`、`preferred_on`、每个引擎缺的特性；`deploy_options` 纯函数和 §8 的单测；`LmDeployOption`（不可用原因 `platform`/`os_version`/`node_disabled`/`not_detected`/`engine_unusable`，推荐原因 `only_choice`/`better_fit`/`faster_here`/`more_features`/`default`）；`EXT_TOOLS_RESERVED_COMMANDS` 加 `voice` |
| node_daemon `model_runtime` | TTS 的启动参数；`mlx` 的目录权重（整个 `cydir`）；`mlx.rs` 启动器（§11 的命令行、`HF_ENDPOINT` 不可达、key 走环境变量）；探测 macOS 版本和 `mlx-serve --version`；macOS 量 `phys_footprint`；新一次运行清掉上一次的实测值（W7-2）；一次运行留最大的读数（§10.4） |
| `local-models` | 入口按引擎加路径前缀、TTS 的路径检查、`/models` 按模型报不支持的特性；`deploy.options`、`deploy.prepare`；填 `model` 段时取“记下的、推荐的、第一个能用的”引擎；回收按 V9；实测值降低预留要等这次运行服务过请求（§10.4） |
| AICC | 协议客户端 `llama-server-tts`；音色由 AICC 保存（存储 8 → 9，录音存到删除）；`rerank` 客户端接受没有 `document` 的结果；发现读 `buckyos.unsupported_features`；`buckyos-local` 的 Provider Rules：两个 TTS 模型、`qwen3.*` 的 `enable_thinking`（§10.2 第 1 条） |
| Control Panel | 安装对话框的模型信息带还要下的字节数和选中的引擎（W7-3） |
| websdk | `pikg` 校验器接受 `tts` 模式和 `mlx` 目录格式；`ext_tools.ts` 的保留命令加 `voice`（要推送，§10.6） |
| 模型 App | `models.json` 加五项（两个 TTS Base、向量、重排、4B 的 MLX 档）；`build_model_apps.py` 加转换这一步（钉 b12774 的转换脚本，转两遍逐字节比） |
| `ext-llm` 1.1.0 | 在线项 `mlx-serve`（v26.11.4，只有 `darwin-arm64`，`auto: false`）；`test_ext_llm.py` 逐项核对上游 Release，检查脚本的命令行和 node_daemon 的启动器一致；`engine_check.py`（14 项一致性检查）；`ext-llm.yml` 加 `real-engine` 任务，发布要等它过 |
| buckyos-agent | `voice create|list|delete`；`text_to_speech --voice-ref` 的说明；opendan 把 `voice` 列为标准工具，主机上有 `ffmpeg` 时放行它（转不是 WAV、MP3 的录音） |
| Desktop（子 agent 做的） | AI Center 部署区的引擎一行和推荐、按引擎过滤的档、引擎下载量、`deploy.prepare` 后开安装对话框；安装对话框的“推理引擎”、剩余下载量、模型的内容和来源文案；硬件面板的 MLX；个人资料页“AI 素材 → 我的声音”；mock 加 `mac`、`mac-old` 场景；9 种语言；e2e 含 390px |
| 文档和手册 | `doc/aicc/local_models.md`（§2.3、§5、§7–§11）；个人音色 TODO 的第二期说明；第一期 §4.13 九项注明去向；`aigc_audio`、`buckyos_admin/references/providers.md`、buckyos-agent readme |

提交情况：owner 12-03 提交了 `bd47a86d2`、`4be1f9ad6`，下面这些已在其中；§10.7 的改动在 `f62efe3fa`、`cc7f698ce`、`8950929e2`。12-04 都已推送。owner 提交前没提交的有：`ext-llm.yml`、`engine_check.py`、`test_ext_llm.py`、`buckyos-local.provider.json`、AICC 的 `feed.lock.json` 和两份快照、`local_models.md`、三份 notepads、`providers.md`、Desktop 的录音截断改动（§10.2 第 8 条）、§10.4 的两处修复、`personal_voice_dv.ts` 的 `VOICE_DV_ROUND`。

### 10.2 我替 owner 做的决定（请过目）

1. **裸模型名默认思考。** llama-server 对 Qwen3.5 默认开思考，mlx-serve 默认关，同一个 `qwen3.5-4b@local` 换引擎后行为会变。按“AICC 不分引擎”，在 `buckyos-local` 里明说：`qwen3.*`（只匹配带点的对话模型 id，TTS、向量、重排的 id 是 `qwen3-…`）带 `enable_thinking: true`，`reasoning-none` 加 `enable_thinking: false`。快照只多了 `buckyos-local` 里本地 Qwen 对话模型的这一个字段。真实 Zone：裸名 336 个输出 token 带思考，`:reasoning-none` 4 个 token。
2. **`ext-llm` 升到 1.1.0**，加了在线项，没有改已有的项。
3. **`voice create` 不指定模型时**，两个本地 TTS 都装了就用 1.7B（克隆效果好），只装一个就用那个，没有就报 `no_local_voice_model`。
4. **新模型的内存估算**（`mem_mb`）：TTS 0.6B 3950 + 110/1k，1.7B 6650 + 110/1k（默认上下文 4096）；向量、重排各 750 + 110/1k（默认 8192）；4B MLX 3100 + 32/1k。都是按实测定的。
5. **MLX 档的 `files` 留空**，内容就是整个目录；`upstream` 列上游的每个文件，包括 README（它是上游的许可说明所在）。
6. **我的声音：录到 30 秒自动停的那段不让保存**（子 agent 原来是截到 30 秒照存）。逐字稿必须和录音一字不差，到点被截断的录音多半没读完，存下来就是 §10.4 那种乱说或说到 41 秒。现在提示“重新录，读快一点，读完按停止”；照读提示也从“录到 30 秒自动停止”改成“读完按停止，最长 30 秒”，9 种语言；从文件选的超过 30 秒照旧拒绝。
7. **子 agent 的几处取舍**：没有改名（没有接口）；“同意”只在界面上（`audio.voice.create` 没有这个字段，TODO 里说“现有接口已经有”不对）；阿拉伯语界面照样给阿拉伯语的照读文字，但 Qwen3-TTS 不支持阿拉伯语；Metal 在 CPU 档位时写“在 Apple 芯片的 GPU 上运行（共享内存）”；TTS 的说明放在模型详情里，不放在部署区；引擎按推荐、可用、不可用排。
8. **W7-8 的根因在调度器。** 见 §10.5。
9. **实测内存留最大值**（§10.4），是对已有机制的修正，没有加新机制。

### 10.3 测试与 DV

**单元测试**：AICC 1004 全过；`local-models` 26；node_daemon `model_runtime` 25（另有 4 个要真实引擎的 `#[ignore]`）；`ext-llm` 5，别的 ext-tools 测试 22 + 14；buckyos-agent `voice` 2；Desktop：`pnpm check`、我的声音 e2e 5/5、AI Center 本地模型 16/16、安装器 12/12。`load_timeout_fails_the_start_and_backs_off` 在整套跑时失败过一次（它靠 30 毫秒的 sleep），单跑和再跑三遍都过，和本单无关。

**本机 Zone（test.buckyos.io，CPU）**，编号对 §8：

| # | 结果 |
|---|---|
| 1 | `deploy.options` 列出 llama.cpp（推荐）和不可用的 MLX（原因 `platform`），`deploy.prepare` 记下引擎；`apps.inspect` 带引擎、`download_bytes`、空闲磁盘。界面对着真实 Zone：4B 的部署区是“llama.cpp 推荐，唯一能跑”和灰的“MLX，需要 Apple 芯片的 Mac”，档位带下载量、内存和适配；TTS 1.7B 只有 llama.cpp 一行；本地模型列表的 TTS 写“语音，用于个人音色”。用安装对话框部署没在真实 Zone 上点（安装走的是 kRPC） |
| 2 | 0.6B Base 注册音色（AICC 保存）；英文 3.12–3.36 秒、日文 3.52–3.92 秒，CPU 上各约 9 秒；拒绝别的 Provider 的同名模型、拒绝风格指令、拒绝不支持的语言 |
| 3 | 卸载后第一次合成触发加载（含加载 15.9 秒），音色照常可用；Zone 重启后照常可用；卸载（`delete`）再装回同一个模型 App 后照常可用 |
| 5 | 删除后列表里没有、引用作废 |
| 6 | llama-server、`local-models`、AICC 的日志里没有旁白、逐字稿、录音、输入文本。`strace` 看对外连接没做（W0-4 在 Mac 上对 mlx-serve 用 `lsof`、`nettop` 看过） |
| 7 | `personal_voice_dv.ts` 对着 `local` 跑完 register、speak、peer、delete |
| 8 | `buckyos-agent voice create` 从 `.ogg` 注册，`text_to_speech --voice-ref` 出 3.12 秒、24 kHz 的 WAV。界面对着真实 Zone、390px：照读录音（Chromium 的假麦克风）、试听、同意、保存，列表里出现，再从界面删除；从 Zone 选文件注册和“没部署 TTS”的提示只在 mock 上验过 |
| 12 | 向量 1024 维，相近的两句 0.78、无关的 0.27；重排经 AICC 排序正确 |

没做的：#4、#9（回收在单测里覆盖，真实池上没跑）、#10（没有做一个去掉 `mmproj` 的模型 App，靠单测和快照）、#11、BuckyOS APP 里录音。

**引擎一致性**（`engine_check.py`，14 项）：本机 llama.cpp CPU（4B 带 `mmproj`，含图片）14/14；Mac 上 llama.cpp Metal 14/14、mlx-serve 14/14，`compare` 两边结构一致；CI 用的 0.8B 也过。`real-engine` 任务的步骤在本机照跑：放好 CPU 构建，真实引擎测试 1.3 秒就绪、718 MiB。

**Mac 全套（经 Zone 部署 MLX 档、切换验证）、RTX 3060 没做。** RTX 3060 要先关掉 `win11gamer` 再直通，需要 owner 同意。

**Windows（113）**：`0f35aaf3c` 上 `cargo build -p node_daemon -p local_models` 通过；单测 buckyos-api `local_models` 21、`local-models` 25、node_daemon `model_runtime` 22（4 个 ignored）全过。真实引擎：llama.cpp b12774 的 Windows CPU 构建（从 GitHub Release 下载、核对 SHA256）经 node_daemon 的启动器跑 4B Q4_K_M（`real_llama_server_runs_through_the_launcher`）：4.0 秒就绪，对话答 "yes"，常驻 3513 MiB，停止干净。没有在 113 上装整个 Zone 走 AICC，启动器以上的部分和平台无关。

### 10.4 DV 里发现的问题

1. **逐字稿错了，TTS 就坏。** 第一次英文合成出了 41 秒（日文正常），直接对引擎重放也是 0.4 秒、41 秒、0.6 秒乱跳。排除了 WAV 里的 `LIST` 块、参考录音长度、模型大小，最后发现是给 `reference_en.wav` 配错了逐字稿（真的在 `reference_en.txt`）。换对以后稳定。这就是 §10.2 第 6 条的原因；手册和 `voice` 命令都写了“一字不差”。
2. **实测内存取的是空闲时的值。** node_daemon 只在就绪那一刻量一次。Qwen3-TTS 0.6B 就绪时 2416 MiB，第一次合成后 4198 MiB；`local-models` 把 `need_mb` 改成 2416，下一次加载只预留 2416，少了 1.8 GB。图片编码器同理。改成：就绪后每次观察都再量（CUDA 最多一分钟一次），这次运行留最大的读数（大出 5%、至少 64 MiB 才换）；`local-models` 遇到更大的读数马上改，更小的要等这次运行服务过请求、手上没有请求时才改。两边各加了一个先失败的测试（桩引擎加了 `request_mb`）。真实 Zone 上：重启后空闲读数 2416 没有压低 4198；说过一句后升到 4459；卸载重装后预留 4459、实测 4458。
3. **W7-8**：§10.5。
4. websdk 的浏览器包（`dist/browser.mjs`）没有具名导出 `getAiccClient`，`index.d.ts` 却声明了，`tsc` 不报错，一导入 Desktop 整个白屏。子 agent 改用 `buckyos.getAiccClient()` 绕开；websdk 那边该修。
5. `personal_voice_dv.ts` 的 `speak` 用固定的幂等键，重跑时 AICC 直接回放旧结果（44 毫秒、同一个 task），验不了“卸载后还能用”。加了 `VOICE_DV_ROUND`。
6. `local_models_dv.ts chat` 打印的 `text` 把思考内容接在答案后面，那是脚本的显示，AICC 返回的是分开的 `text`、`thinking` 两段。
7. 卸载请求返回任务号后的几秒里，模型还在列表上；这时再装，`apps.submit` 回 `version_decision: satisfied`、没有任务，什么也不做，几秒后卸载完成，模型就没了。再过几秒重试，才回 `APP_MUTATION_IN_PROGRESS`。不是本单的代码，记给 Control Panel：卸载进行中时安装应该一开始就回“正在变更”。

### 10.5 W7-8 issue 草稿

**标题**：kernel service 的 spec 改成 `stopped` 后进程不停（调度器跳过非 App 类型的 Disable）

**复现**（本机 Zone，12-03，`0f35aaf3c`）：
1. 读 `services/local-models/spec`，把 `state` 从 `running` 改成 `stopped` 写回。
2. 调度器日志：`local-models:ServiceSpec { … spec_type: Kernel, state: Disable, … }`，但这一轮没有“will stop instance”。
3. 98 秒后 `local_models` 进程（同一个 pid）还在；node_daemon 日志里除了 `op=status` 的探测，没有 `local-models is running,stop it!`。
4. 写回 `running` 恢复。

**原因**：`src/kernel/scheduler/src/scheduler.rs` 的 `ServiceSpecState::Disable` 分支第一句是 `if !spec_snapshot.spec_type.is_app_like() { continue; }`，而 `is_app_like()` 只认 `App`。kernel service 和 service 的 Disable 从来不会把实例置为挂起，node config 里的 `target_state` 一直是 `Started`，node_daemon 也就不会走 `run_item.rs` 里 `RunItemTargetState::Stopped` 的停止分支（那一段本身没问题）。这个判断在 `668394cfb` 之前就是 `spec_type != App`。

**要定的**：kernel service 能不能被 Disable。能的话，去掉这个判断（或者对 Kernel 也置挂起），同时想清楚停掉 system-config、调度器自己这类服务的后果；不能的话，写 spec 时就拒绝 `stopped`，免得配置看起来生效了。

### 10.6 等 owner 的

（12-03 owner 放行了 1、2、5，结果见 §10.7。）

1. 〔已做〕五个模型的权重上传 aimeta（§5.1.1），然后 `build_model_apps.py --prefix https://aimeta.buckyos.org/ndn --install`（TTS 要 `--sources-root`、`--llama-cpp`、`--convert-python`），再 `config-feed lock frame/local_models/model_apps`。
2. 〔已做〕打 `ext-llm-v1.1.0` 的 tag，发布 1.1.0（发行构建钉它之前要先有）。
3. 推送 websdk（`pikg` 校验器、`ext_tools.ts` 的 `voice`）。
4. 按 §10.5 开 issue，并定 kernel service 能不能 Disable。
5. 〔已做〕RTX 3060 的 DV（要关 `win11gamer`）。
6. 过目 §10.2。

### 10.7 owner 放行后的收尾（12-03 晚）

**aimeta。** 五个模型（向量、重排、TTS 0.6B、TTS 1.7B、4B 的 MLX 档）的权重已上传，`https://aimeta.buckyos.org/ndn/<id>?resp=raw` 都回 200。`build_model_apps.py --prefix https://aimeta.buckyos.org/ndn --install` 生成了五个 `apps/*.model_app.json`，`config-feed lock` 更新了 `feed.lock.json`（都未提交）。线上 `local-models` 命名空间照旧没签发，靠预装。

**ext-llm 1.1.0。** tag `ext-llm-v1.1.0` 指向 `4be1f9ad6`。本地 main 没推送，推 tag 时这两个提交跟着上去了。run 47281130239 里，检查、真实引擎、打包、R2 镜像、“build-all 钉的就是它”都过了，只有最后的 `gh release create` 回了 `HTTP 403: Resource not accessible by integration`。仓库默认 token 是 write，作业也声明了 `contents: write`，原因没查清。第一期是在 main 上 dispatch 发布的；这次是推 tag，提交不在任何分支上，可能和这个有关。

我用同一次运行的产物手工建了 Release，共 7 个文件；`manifest.json` 和 R2 上的逐字节相同。发布说明里的 “each llama.cpp build” 改成了也包括 mlx-serve，`ext-llm.yml` 里同一句也改了（未提交）。GitHub 把它标成了 Latest（建的时候给了 `--latest=false`）；发行构建按版本钉，不读 Latest。

**RTX 3060。** `win11gamer` 已关机。从 331 全量克隆出 VM 340 `gpu-3060-test`（Ubuntu 24.04），把 `01:00` 直通给它。

- 直通：SeaBIOS + i440fx 和 q35 都卡在引导之前（磁盘零读），加 `rombar=0` 才启动。克隆后网卡 MAC 变了，而 netplan 按旧 MAC 匹配，所以补了一份按新 MAC 的配置。
- 驱动：用 Ubuntu 的 `linux-modules-nvidia-580-server`（预编译，不用 DKMS）。当前内核 6.8.0-149 的预编译模块是 580.178，用户态却只有 580.196，版本对不上；换到 6.8.0-151 内核和对应模块后，580.196.07 正常。
- 构建：b12774 的 `ubuntu-cuda-13.5`（加 `cudart`）和 `ubuntu-vulkan`，从 GitHub 下载，按清单核对 SHA256。真实引擎测试加了 `MODEL_RUNTIME_DEVICE` 和 `MODEL_RUNTIME_LIB_DIRS`，像 node_daemon 那样给 `--device CUDA0`/`Vulkan0`；`engine_check.py` 也加了 `--device`。

经 node_daemon 启动器的结果：

| | CUDA0 | Vulkan0 |
|---|---|---|
| 4B Q4_K_M 对话 | 3.9 秒就绪，答 “yes”，显存峰值 3211 MiB | 6.0 秒就绪，答 “yes”，显存峰值 3116 MiB |
| TTS 1.7B Base 克隆 | 4.0 秒就绪；5.60 秒音频用 3.09 秒（实时率 0.55）；显存峰值 5679 MiB | 5.8 秒就绪；6.08 秒音频用 12.5 秒（实时率 2.06）；显存峰值 5683 MiB |
| TTS 0.6B Base 克隆 | 实时率 0.39；显存峰值 3745 MiB | 没跑 |
| `engine_check.py`（4B 带 mmproj，含图片） | 14/14 | 14/14；`compare` 和 CUDA 答得一致 |

结论：TTS 1.7B 在 3060 的 CUDA 上快于实时，Vulkan 慢 3.7 倍左右。NVIDIA 卡推荐 CUDA 的判断成立。经整个 Zone 的切换（检测、下载 `cudart`、设备设置）没在这台上跑：这台 VM 的 BuckyOS 是旧发行版，没有 `local-models`。

接 §10.4，DV 里新发现的：

8. **最小安装的 Ubuntu 上，llama.cpp 的哪个构建都起不来。** b12774 的 Linux 构建（CPU、CUDA、Vulkan 都一样）需要 `libgomp.so.1`。Ubuntu 24.04 云镜像里没有它，`libgomp1` 是随 gcc 装进来的。node_daemon 依次试 CUDA → Vulkan → CPU，三个都报 “error while loading shared libraries: libgomp.so.1”，本地模型完全不能用。我没改，要 owner 在三种做法里选：
   - 安装器依赖 `libgomp1`；
   - `ext-llm` 自带 `libgomp.so.1`（GCC 运行库例外，可以再分发）；
   - node_daemon 认出这个错误，提示装 `libgomp1`。

   **已改（owner 选第二种，`ext-llm` 1.1.1）**：
   - **包里带什么。** Linux 的 payload 带 `store/ext-llm/lib/libgomp.so.1`，以及 `LICENSES/libgomp/` 里的 GPL-3.0 和 GCC 运行库例外原文。
     - 这个库是 Ubuntu 20.04 的 `libgomp1 10.5.0-1ubuntu1~20.04`，原样放进来，`build.py` 按 SHA256 钉住。
     - 选它的原因：要求 glibc 2.17，b12774 用到的符号（GOMP_4.5、OMP_1.0）它都有；deb 用 xz 压缩，标准库就能解开。
   - **对应源码。** 是 Ubuntu 的 gcc-10 源码包（`.dsc`、`orig.tar.gz`、`debian.tar.xz`），也钉了 SHA256。
     - `build.py release` 把源码放进 dist，release 的 manifest 多一个 `sources` 列表。
     - CI 把源码和 payload 一起传到 R2 的 `ext-tools/ext-llm/<版本>/source/`，也挂到 GitHub Release 上。
     - NOTICE 写明这两个地址和 Ubuntu 的原址。
   - **node_daemon 怎么用。** Linux 构建的库路径最后加上 `<tools>/store/ext-llm/lib`（`detect.rs` 的 `build_lib_dirs`）。
     - 探测结果现在按“在线项版本 + `ext-llm` 版本”记（`build_versions`），失败的探测也一样。
     - 所以缺库失败过的节点，升级 `ext-llm` 以后会重新探测，不用等下一轮检测。
     - 节点状态里的探测结果也按版本对，不再显示旧的失败。
   - **CI。** real-engine 作业多一步：在没有 libgomp 的 `ubuntu:24.04` 容器里，只挂 payload 的 `lib/`，跑 CPU 构建并答一个请求，再确认进程加载的正是这个 `libgomp.so.1`。
     - 容器里要是本来就有 libgomp，这一步会报错，免得它什么都没测。
     - 本机按同样的命令跑过：0.8B 答出了内容，`/proc/1/maps` 里是 `/ext-llm-lib/libgomp.so.1`。
   - **种子。** 开发机的种子（`prepare_ext_tools.py`）在 Linux 上第一次会从 Ubuntu 的源下载这个 100 KB 的 deb，缓存在 `publish/exttool/ext-llm/.cache/`。
     - 下载失败时保留原来的种子，脚本返回 1。这和 ext-core 下不到时的处理一样。
   - `engine_check.py` 加了 `--lib-dir`，可以照 node_daemon 的方式带上这个目录。
   - 测试：ext-llm 7 个、`prepare_ext_tools` 7 个、model_runtime 30 个、`.github/scripts` 50 个，全过。
   - **发版（12-04 已做）。** 先发版再推 main，因为 build-all 按 `ext-manifest.json` 的版本取 release，没发版就会失败。
     - tag `ext-llm-v1.1.1` 指向 `8950929e2`。run 47304046274 里，检查、真实引擎（含没有 libgomp 的容器那一步）、打包、R2 镜像、build-all 的 resolve 都过了。
     - 最后的 `gh release create` 又回了 `HTTP 403`，和 1.1.0 一样，原因还没查清。Release 是我用这次运行的产物手工建的，共 10 个文件；`manifest.json` 和 R2 上的逐字节相同。
     - 之后推了 main（`c673d695e`），Build All（run 47305932000）全过。
9. **Vulkan 跑在 NVIDIA 卡上时，实测内存漏掉了显存。** 原来 node_daemon 只对 CUDA 构建查 `nvidia-smi`。Vulkan 跑 4B 只量到 794 MiB 常驻，3.1 GB 显存没算进去；这次运行服务过一个请求后，`local-models` 就会把预留降到 794 MiB。其实 `nvidia-smi --query-compute-apps` 也会列出 Vulkan 进程（类型 `C+G`）。
   - 已改：GPU 构建都查 `nvidia-smi`，同样最多一分钟一次。查不到这个进程时（ROCm、别家显卡上的 Vulkan、没有 `nvidia-smi`）不报读数，预留保持估算，不再用常驻内存把它压低。
   - 改后 Vulkan 量到 3884 MiB。
   - 加了测试 `a_gpu_run_nothing_reads_is_not_measured`；`parse_compute_apps` 查不到这个进程时回 None。model_runtime 26 个全过（本机和 VM 上都过）。
10. NVIDIA 的 Vulkan 需要 `libEGL.so.1`（`libegl1`）。只是因为我用 `--no-install-recommends` 装驱动才缺的，正常装驱动会带上，这里记一笔。

VM 340 用完已停，显卡还给 `win11gamer`。

**Mac（Apple Silicon，MLX）。** 测试 Mac 是 M4、16 GB、macOS 27。原来的 `/opt/buckyos` Zone 先停掉，在 `~/buckyos-dev` 另装了一个开发 Zone（`start.py --all`，cyfs-gateway 单独构建）。测完原 Zone 已恢复：重新注册 LaunchAgent 并启动。开发 Zone 留在 `~/buckyos-dev`（8.5 GB），没删。

- 权重从 aimeta 下载：GGUF 3.2 GB，两次分别 125 秒和 117 秒；MLX 2.9 GB，109 秒。
- 引擎是 ext-llm 1.1.0 的在线项：`llama-metal` b12774 和 `mlx-serve` v26.11.4（约 10 秒下完）。
- `deploy.options`：MLX 可用且被推荐（`faster_here`），llama.cpp 也可用。

切换验证用新加的 `test/aicc_test/local_switch_dv.ts`，调用方式固定为 `qwen3.5-4b@local`，不指定引擎，各轮之间 AICC 配置不动。一轮 6 项：不思考、思考、stream、工具调用、JSON Schema、图片。

| 轮次 | 档 / 引擎 | 结果 | 第一个请求（含加载） | 思考题 | 实测内存 |
|---|---|---|---|---|---|
| 1 | GGUF / llama.cpp Metal | 6/6 | 9.6 秒 | 13.1 秒 | 4954 MiB |
| 2 | MLX / mlx-serve | 6/6 | 6.4 秒 | 7.0 秒 | 3016 MiB（估算 3625） |
| 3 | 删掉后重装 GGUF | 6/6 | **137.5 秒** | — | 4525 → 5040 MiB |
| 4 | 再删再装 GGUF（第 11 条改后） | 6/6 | 4.3 秒 | 13.0 秒 | 4526 MiB |

第 2 轮时，`mlx-serve` 只有一个监听 127.0.0.1 的套接字，`nettop` 显示收发都是 0 字节。

**Metal 上的 TTS 0.6B Base。** 用 `personal_voice_dv.ts` 的 `register`、`speak` 两步，`VOICE_DV_EXACT_MODEL=qwen3-tts-12hz-0.6b-base@local`，全部 PASS，包括三项拒绝检查。

- 英文：3.2 秒音频用 13.6 秒，含加载。
- 日文：3.84 秒音频用 4.5 秒。
- 两段时长和 CPU 上的参考输出一致（3.28 / 4.32 秒）。
- 实测 3576 MiB（估算 4401）。4B 和 TTS 同时放得进 16 GB，没触发回收。
- Mac 上没有 ffprobe，DV 用 `afinfo` 做了个替身。

接着记新发现的问题：

11. **删掉模型再装回来，第一个请求要等两分多钟（已改）。** 有两个原因叠在一起：
    - **卸载后的模型实例还在被部署。** 卸载后，实例在节点配置里的条目一直留着：目标状态是停止，并带着 `removal`。没有代码删这个条目，调度器里也写着“现在没有删除中的状态”。普通 App 停着就停着，不费事；模型 App 的“停止”却是“部署好、不运行”。所以 node_daemon 每轮都去部署一个权重已被删掉的实例，失败后进入退避，还重新发布一份 Failed 报告。Mac 上删掉的 MLX 档每隔一两分钟就失败一次，一直到我改完。
      - 改法：条目带 `removal` 的模型实例不再部署。重装会写一个全新的条目，不带 `removal`。
      - 测试：`an_uninstalled_instance_is_not_deployed`。
    - **权重下完了，部署还在等退避。** 安装时，实例在权重下完之前就到了节点上，部署因“权重不完整”失败，退避从 30 秒加到 60 秒、120 秒；权重下完以后，还得等退避到期才部署。
      - 改法：因权重不完整而失败的部署，在退避期间每轮查一次命名存储，权重一齐就部署。
      - 测试：`weights_that_arrive_end_the_backoff`。
    - 改后重做（表里第 4 轮）：安装任务结束前 2 秒就已部署好，第一个请求 4.3 秒。部署到 Mac 后，删掉的 MLX 档不再被部署。model_runtime 测试本机 28 个、Mac 26 个，全过。
12. **在 Mac 上，`stop.py` 不停模型引擎（已改）。** 引擎和 node_daemon 的关系因系统而异：Linux 上引擎随 node_daemon 退出（`PR_SET_PDEATHSIG`），Windows 上随作业对象退出，macOS 上则比 node_daemon 活得久，按设计由下一个 node_daemon 去停。结果 `stop.py` 停了开发 Zone，两个 `llama-server` 还占着约 7 GB。
    - 改法：开发用和 rootfs 里的两份 `stop.py`，都按 `local/model_runtime/engines/*.engine.json` 里的记录停引擎，做法和原来停原生 App 一样。
    - 第二步 SIGKILL 改成尽力而为：macOS 上，进程组里只剩等着被回收的进程时，`killpg` 回 EPERM，原来会误报“没停”。
    - 加了用例 `test_a_recorded_model_engine_is_stopped_and_other_pids_are_not`，本机和 Mac 都过。Mac 上 `test_stop` 另有 5 个 wslc/容器用例失败，HEAD 的脚本也一样，跟这次改动无关。
13. **新装的 Zone 里，装好的本地模型谁也用不了（要 owner 定）。** 我用的是 `start.py --all` 装的开发 Zone：没有任何策略，装好的本地模型也没有价格（`price.get` 把它列在 `unpriced_models` 里），连管理员调用都回 `resource_not_permitted`。DV 里的做法是：
    - 用 `price.update` 把 `exact:qwen3.5-4b@local` 和 `exact:qwen3-tts-12hz-0.6b-base@local` 定成 0；
    - 用 `policy.upsert` 让 devtest 能看到 `local` 下的全部模型。

    这符合“免费也要显式配 0”的裁决，但用户装了本地模型却用不上。要不要在装本地模型时顺手给它定 0 价、并让 owner 可见？正式激活的 Zone 默认有没有策略，我没查。

**两个引擎的一致性检查（ext-llm.yml 说 mlx-serve 这一半要在 Mac 上手工跑）。** 用 `engine_check.py`，两个引擎都带图片（`--vision`）：llama.cpp Metal 14/14，mlx-serve 14/14，`compare` 结果是 “answer alike”。速度对比写在 §3.4 末尾。

Mac 上没测的：mlx-serve 下载中断后续传；macOS 低于 26.2 时 MLX 置灰（手头没有这样的机器）。

