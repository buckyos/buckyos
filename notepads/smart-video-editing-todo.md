# BuckyOS 智能视频剪辑实施 TODO

2026-12-23 · 更新 [F5 智能配乐](#f5-智能配乐)。首版剪辑已在 `652aeec17` 提交，24 项已勾选。A1、B3、E2、E3、F4 还缺部分验收证据。F5 已有直接生成音频的流程，新增的 [LLM 作曲与本地渲染](aicc-llm-compose-todo.md)代码已实施、本机 Zone 已部署，真实 Astra 已作曲出片。首版核对基线为 BuckyOS 0.7.1 `main` 的 `f11d619d3`，本次补充核对到 `9aab92f3b`。依据[工作需求](buckyos_智能视频剪辑工作需求.md)和[实现评审](buckyos_智能视频剪辑工作需求_review.md)。§8 保留 Q1–Q8 的原答复，§9 分开记录已完成和未验证的部分。

## 0. 接手先读

**先让用户用手机剪出一段自己拍的家庭视频。** 选一批素材，主题可以留空。点「生成」看到一个可直接采用的故事，想改时可以说话或手改。点「生成成片」才开始制作。用户可以保存旧成片，继续改台本，再回头选旧版。全过程不要求逐镜确认、手写提示词或操作专业时间线。

**每份台本都要安排声音。** 大多数短片需要配乐，用户不用特意说“帮我配一首”。写故事时主动决定哪里起音乐、哪里让对白或现场声出来、哪里留白。先让用户看到安排，点「生成成片」后才为已授权的段落制作音乐。全实拍画面也可以有原创配乐。

**第一个 Agent 从 A1、A2 开始。** 先用固定台本和两段测试视频打通“工作区取材 → 按区间剪接 → 成片回到工作区”。A1 的测试素材就绪后，B1、B2 可与 A2 并行。A3 再让 Agent 的工作会话（work session）接手制作，验证关页后能找到同一份成片。

| 里程碑 | 任务 | 可演示的结果 |
| --- | --- | --- |
| M0 技术验证 | A1–A3 | 固定台本可离线验算。两段授权原片能剪成 MP4，未授权的第二段被拒绝。Agent 接单后关页能找回结果 |
| M1 全实拍首版 | B1–B4、C1–C5、D1–D5、E1–E3、H1–H2 | 手机选材、两种故事、局部修订、分别出片、比较选用、独立保存和普通分享 |
| M2 参考与生成 | F1–F5 | 按授权学习风格、生成缺镜或过渡。配乐可沿用素材、作曲后本地渲染或直接生成音频，复用 M1 合成 |
| M3 交互交付 | G1–G3 | 家人打开链接播放，暂停后看到自己有权访问的相关事件 |

里程碑是建议实施顺序，完整需求覆盖 M1–M3。M1 就要记录事件锚点和画面来源，G 可以在 D 的时间表稳定后和 F 并行。Three.js 运镜示意按需求 §4.2 保持可选。

**本轮范围。** AIWS 保存工程、提交和结果。Agent 通过 work session 组织分析、写台本和出片，Workflow 执行媒体步骤。许愿格入口和剪辑侧的生成预算控制后移。沿用 AICC 账户策略和现有分享方式。

任务分工建议按 **B 媒体分析、C 工程和 Agent、D 渲染与任务、E 手机交互** 并行。A1 确定共同样例和约定。每项勾选时附上改动入口、测试命令与结果、未验证项。实际方案与本文不同时更新对应条目，避免后续 Agent 继续按旧假设实现。

## 1. 现有实现与分工

| 复用入口 | 已有能力 | 本次要补 |
| --- | --- | --- |
| [AIWS 批量导入](../src/frame/desktop/src/app/aiworkspace/api/session.ts#L918)、[对象登记](../src/frame/aiworkspace/server/src/lib.rs#L1159)、[媒体播放](../src/frame/aiworkspace/server/src/stream.rs#L40) | NDM 文件对象、暂存、授权播放 | 选材批次、稳定素材引用、分析和成片的长期保留 |
| [媒体理解入口](../src/frame/agent_tool/src/llm_understand_media/flow.rs#L739)、[媒体清单](../src/kernel/buckyos-api/src/media_manifest.rs#L16)、[工作流](../src/kernel/workflow/defs/media.understand.json#L62) | 模型直读，或抽帧和语音转写 | 按精细度采样、镜头索引、短动作发现和剪点复核 |
| [AIWS 发单](../src/frame/desktop/src/app/aiworkspace/ui/jarvis/session.ts#L50)、[Jarvis 创建工作会话](../src/apps/jarvis_agent/agent/behaviors/analyze_intent.toml#L108)、[工作会话控制](../src/frame/desktop/src/components/conversation/worksessions/WorkControls.tsx#L17) | 消息去重、创建工作会话、暂停和恢复 | 认领剪辑请求，关联工作会话、下游任务与工作区交付记录 |
| [流式画布](../src/frame/desktop/src/app/aiworkspace/ui/canvas/FlowSurface.tsx)、[表格卡片](../src/frame/desktop/src/app/aiworkspace/ui/table/CardContent.tsx#L37)、[场景请求](../src/frame/desktop/src/app/aiworkspace/ui/shell/sceneWizard.tsx#L91) | 图文阅读、记录编辑、向 Agent 发送任务 | 有序分镜、请求范围、局部修改和版本固定 |
| [打印导出](../src/frame/desktop/src/app/aiworkspace/ui/print/generate.ts#L125)、[Workflow 媒体函数](../src/kernel/workflow/src/functions/media/mod.rs#L38)、[Jarvis 合成示例](../src/apps/jarvis_agent/agent/cmd_skills/aigc_video/references/assembly.md#L9) | 交付对象、运行工作流、FFmpeg/ffprobe 用法 | 多原片授权、确定性剪接混音、长任务恢复、备选成片 |
| [AI 短片模板](../src/frame/desktop/src/i18n/aiworkspace/demos.ts#L200)、[AIWS 视频桥接](../src/frame/aiworkspace/aiws/host.js#L211)、[AICC 视频条件](../src/kernel/buckyos-api/src/aicc_video.rs#L38) | 故事板与生成预览、参考图、按模型支持的参考视频等 | 按分镜授权生成并校验，和实拍一起合成 |
| [剪辑生成入口](../src/tools/buckyos-agent/lib/video_edit/connect.ts#L103)、[音乐用途](../src/frame/aicc/driver_metadata/logical-tree/default.logical-tree.json#L63) | `video_edit film` 通过 SDK 直接请求 `audio.music`，独立命令 `gen_music` 也使用该用途 | 增加 `llm.compose` 作曲和本地渲染。两条路径交付同样的音频对象给剪辑器 |
| [文件分享](../src/frame/nfs_server/src/share/serving.rs#L338)、[工作区站点](../src/frame/aiworkspace/server/src/pages.rs)、[分享范围](../src/frame/desktop/src/app/aiworkspace/ui/shell/shareScope.ts#L54) | 文件播放与下载、页面入口、权限管理 | 隔离创作数据的观众页面和逐事件鉴权 |

[AIWS 默认设置](../src/kernel/buckyos-api/src/aiworkspace_client.rs#L201)中单个音视频上限为 2 GiB。首版通过对象引用传递原片和成片。许愿格的 64 MiB 快照下载限制、[32 MiB 本地结果限制](../src/frame/aiworkspace/store/src/wish/results.rs#L17)仅在后续接入许愿格时适用。保留大文件回归样例。

## 2. A · 最先验证的三个问题

- [ ] **A1 建立可重复的验收样例和数据约定。** 对照 §3 做一份最小工程夹具和输入输出校验，用脚本生成带源编号、时间标记、声音标记的测试素材。另准备经授权的真人短动作样本做语义走查。覆盖一段无声竖屏、一段有声横屏、同名不同对象、同一原片重复取材。测试日志和仓库只保留可公开的夹具或生成脚本。A2、A3 只需其中两段素材。另交付一条离线命令，用三段原片对应的五个分镜算出 §3.2 的两版硬切和一版叠化时间表。
- [x] **A2 验证多原片可读且读对。** 依赖 A1。参考 [AIWS 打印授权](../src/frame/aiworkspace/server/src/print.rs)和 [Workflow 源对象解析](../src/kernel/workflow/src/server.rs#L629)，以真实调用身份读两段原片，对每个去重后的输入验证其工作区访问和导出权限、执行身份的 NDM 读取权。服务端解析内容 ID。现有 `resolve_trigger` 只处理顶层 `obj_id`，验证清单本身不能替代逐项检查。[输入租约](../src/kernel/workflow/src/io.rs#L466)目前共用 `inputs/{execution_id}`，验证同时打开两路时各读各的对象，逐输入区分租约或分步执行。撤掉第二段权限、伪造引用时，拒绝合成且不泄露画面，成功、失败和取消都释放临时授权。
- [x] **A3 经 Agent 的 work session 跑通交付。** 依赖 A2。AIWS 固定简版清单并记录请求，按 §3.3 交给 Agent。拿到工作会话回执后关页。让原会话按固定区间调用 Workflow 硬切，输出超过 32 MiB 的 MP4。核对[终态输出](../src/kernel/workflow/src/server.rs#L951)、`delivery.hold_error` 和实际可读性，再用 `asset.import_object` 登记对象并提交成片记录。重开 AIWS 查到原任务和唯一结果。模拟提交超时，查询登记结果后只补缺失步骤。记录每步的用户、App、Agent、对象持有方及回收时机。M0 交付真实成片、探测结果、失败用例和复跑说明。

## 3. 工程数据与时间线约定

### 3.1 最小语义

下表是建议的逻辑字段。优先映射到现有实体和对象，表名、RPC 名、磁盘格式由 A1–A3 的结果决定。原片、截图、生成片和成片需要[真实资产引用](../src/frame/aiworkspace/store/src/docdb.rs#L466)，单在 JSON 写一个对象 ID 无法保证长期保留。

| 数据 | 至少要能表达 | 谁可以改 |
| --- | --- | --- |
| 素材批次 | 工作区、批次 ID、按用户选定顺序列出素材实体及不可变文件对象、用途（原片 / 风格参考 / 配乐等）、逐项状态 | 用户增删选材形成新批次或新版本，旧任务保留原集合 |
| 单片分析 | 原片对象、分析版本、精细度、采样参数与证据范围、时长、音视频轨、方向、已覆盖和失败区间、候选片段、描述、证据帧与实测位置、对白与时间精度 | 分析任务按版本写入，方案只引用 |
| 方案 | 工作区、Canvas、修订标识、主题、受众、风格、画面来源限制、配乐来源与生成授权、输出画幅、分镜顺序、声音和事件锚点 | 人和 Agent 基于同一修订有条件地修改 |
| 分镜 | 稳定的 `shot_id`、顺序、类型、素材引用、原片入出点或待生成要求、代表帧、用户可读描述和理由、衔接、声音安排 | 局部修改保留未改分镜的 ID 与决定，融合版持有自己的可编辑记录 |
| 出片清单（轻量快照） | 提交时的方案修订、有序分镜、已选资产版本、创作限制、音轨、转场、输出参数及渲染规则版本 | 一次提交后不可变。需生成时另记逐镜、逐音轨结果和最终执行清单 |
| 制作任务与成片 | AIWS 请求 ID、提交人、清单 ID、Agent DID、工作会话 ID、尝试、下游运行和任务 ID、状态、错误、成片 ID、文件对象、实测时长和时间表 | work session 跟踪并回写，成片追加。用户单独选用成片 ID |

**时间约定。** 用整数毫秒和左闭右开区间 `[in_ms, out_ms)` 表示原片取材。首版按原速播放，成片起止由顺序、取材长度和转场计算。首镜从 0 开始，后镜起点为前镜终点减去两镜重叠时长。插入的生成过渡单列为有时长的片段，避免再次扣减。禁止负值、越界、空区间、重叠吞掉相邻镜头、未知引用。媒体解码按原始时间戳和时间基换算，输出按帧率统一取整，避免逐镜累积漂移。

原声可绑定原片区间。配乐、旁白和相关事件记录分镜 ID 与镜内偏移，片尾淡出可相对结尾定位。明确固定在全片某个时间的声音才用绝对时间。锚点越界或镜头删除时给出待处理项，禁止无提示挪到另一镜。观众页使用对应成片的最终时间表。

### 3.2 回归样例

取自[手机台本](buckyos_智能视频剪辑工作需求.md#L120)和[局部调整](buckyos_智能视频剪辑工作需求.md#L174)。下表为原速硬切，单位为秒。测试代码使用毫秒。

| 分镜 | 原片 | 初版取材 → 成片 | 修改后取材 → 成片 | 必须保住 |
| --- | --- | --- | --- | --- |
| 车窗 | 车上 | 6–10 → 0–4 | 6–10 → 0–4 | “到了没有”，不提前揭示全景 |
| 回头 | 到达 | 8–13 → 4–9 | 8–15 → 4–11 | “快看”，确认额外两秒仍为表情 |
| 全景 | 到达 | 16–23 → 9–16 | 16–23 → 11–18 | 音乐及全景事件跟随镜头从 9 秒移至 11 秒 |
| 游客 | 到达 | 31–36 → 16–21 | 31–36 → 18–23 | 人与石阶同框 |
| 背影 | 返程 | 12–21 → 21–30 | 14–21 → 23–30 | 保留最后脚步声，音乐渐弱 |

两版都应为 30 秒。第三个样例在初版的回头和全景间加入 1 秒叠化，取材长度不变，成片应为 29 秒，全景从第 8 秒开始混入。单独测试首个全景时刻有创作限制时，须在提交前调整或拒绝提前揭示的转场。

### 3.3 从手机请求到工作会话

1. **AIWS 先记请求。** 参考[现有场景发单](../src/frame/desktop/src/app/aiworkspace/ui/shell/sceneWizard.tsx#L91)和 [Team Trip 的 Agent 读单方式](../src/apps/jarvis_agent/agent/cmd_skills/aiworkspace_template_dev/references/content.md#L155)。区分「生成」的写故事请求和「生成成片」的制作请求，后者引用不可变出片清单。M0 用 A1 的固定样例，M1 由 C5 从真实方案生成。面板消息送达仅表示已发送。
2. **Agent 认领并回执。** 通过工作区、提交者、操作和请求 ID 有条件地认领。由 Agent 用稳定的 `--key` [创建工作会话](../src/frame/lib_opendan/src/xagent_cli.rs#L1479)，回写 Agent DID 和 `session_id`。认领时先保存父会话 ID 和创建键，回执丢失时从原父会话找回工作会话。[子会话键包含父会话 ID](../src/frame/lib_opendan/src/api.rs#L959)，跨会话重发要先查 AIWS 记录。工作区 ID 放在请求里，与 Agent 运行目录的 `--workspace` 分开。
3. **工作会话负责交付。** 按请求范围核对权限，组织工具、Workflow 和 AICC 调用，跟踪结果并写回 AIWS。只有可读的台本或成片登记成功，才把对应请求标为完成。面板会话、[Agent 工作卡片](../src/frame/lib_opendan/src/work_card.rs#L393)、Workflow Run、AICC Task 分别记录关联，重连时从原请求定位。
4. **异常按阶段恢复。** 手机关页后原会话继续。若 [Agent 宿主重启将运行中的会话标为中断](../src/frame/lib_opendan/src/runner/drive.rs#L1465)，提供恢复原会话的操作。Workflow 重启则核对下游任务及已落地对象。AIWS 登记超时用原提交身份和 `workspace_id + epoch + idempotency_key` 查 [doc.get_submission](../src/frame/aiworkspace/server/src/lib.rs#L805)，已成功的提交直接复用。

## 4. M1 实施清单

### B · 从原片建立可复用的镜头索引

依赖 A1。B2、B3 可并行。交给 C 的是可核对、可查询的候选片段，叙事排序由 C 决定。

- [x] **B1 建立选材批次与分析身份。** 导入设备文件或引用已有 Workspace 素材。对路径或挂载目录先确认内容版本，必要时经用户授权固定为工作区文件对象。区分同名异物、同一文件的重复选择和主动重复使用。按工作区权限、不可变原片、分析规则、精细度、采样范围和模型配置版本查索引，主题不参与复用键。合并正在进行的相同请求。同一精细度的重叠请求复用已覆盖结果，只补缺少的区间。粗筛结果不能直接满足精查。新增或替换一段只处理受影响项。验证删除、撤权、同名覆盖和缓存清理后不会读错旧数据。
- [x] **B2 给 `llm_understand_media` 增加分级采样。** 保留默认行为，剪辑先对全批做低清粗筛，结合固定时间覆盖、变化检测和声音线索发现短动作。对用户点名、Agent 拟采用的片段及其剪点按需回原片深采样，允许精查整条重点素材。复用 [ExtractFrames](../src/kernel/workflow/src/functions/media/video.rs#L204) 和[清单生成](../src/kernel/workflow/src/functions/media/catalog.rs#L264)，按毫秒窗口或指定位置解码，区分请求位置和实际时间戳。超限则分窗，合并边界并标出缺口。

  - 精细度和范围需贯通[工具参数](../src/frame/agent_tool/src/llm_understand_media.rs#L129)、[命令行](../src/frame/agent_tool/src/llm_understand_media.rs#L2098)、[工作流输入](../src/frame/agent_tool/src/llm_understand_media/flow.rs#L330)和[复用键](../src/frame/agent_tool/src/llm_understand_media/pipeline.rs#L727)。已有目录的 [time 筛选](../src/frame/agent_tool/src/llm_understand_media/flow.rs#L560)只筛已有帧。模型直读也要补齐入选区间的证据。
  - [目录帧名](../src/frame/agent_tool/src/llm_understand_media/catalog.rs#L204)和[图像映射](../src/frame/agent_tool/src/llm_understand_media/flow.rs#L597)会截到整秒。深采样按帧序号和实测毫秒关联对象，验证 8.1、8.6 秒两张不同画面都能正确送达模型。
- [ ] **B3 独立处理声音。** 复用 [音频分段和转写](../src/kernel/workflow/src/functions/media/audio.rs#L393)。保留毫秒级语句边界和时间精度，区分无音轨、有音轨无语音、转写不可用、只有整段文本。现有[有声分支先转写后抽帧](../src/kernel/workflow/defs/media.understand.json#L2039)，需给剪辑的画面任务独立完成机会。对指定保留的对白和脚步声按需听原音或提供试听，无法确认时写清不确定性。ASR 失败仍可出画面方案，恢复后只补声音。
- [x] **B4 生成、校验并持久化镜头清单。** 模型直读与目录路径都输出 §3.1 的同一逻辑结构。模型只引用本批次提供的片段和证据编号，执行端校验来源、边界、截图、可听内容和缺口。截图来自各自区间，避免复用[文件封面](../src/frame/nfs_server/src/preview/convert.rs#L429)。区分已观察、推断、待核实。允许按原片、时间、片段 ID 分页读取摘要与证据。长批次先读精简文本再按需取图，不将几十段原片塞入模型上下文。清理 [Agent 本机目录缓存](../src/frame/agent_tool/src/llm_understand_media/catalog.rs#L664)后能继续写第二个故事。

**B 的通过条件**是两个静音 60 秒样本都能找到第 8 秒的回头动作。其中一条第 13 秒切走，另一条持续到第 15 秒。只有后一条可按原要求延长。再用带语音样本验证“快看”未被截断。模型不可用时保留已做的媒体处理和明确的可重试状态。

### C · 让台本同时可读、可改、可执行

C1 可按 A1 夹具开工。C2 接 B4，C3–C5 与 D 共用同一套校验和时间计算用例。

- [x] **C1 建立一个 Workspace 下的多方案模型。** 参考 [surface 创建](../src/frame/desktop/src/app/aiworkspace/api/demos.ts#L32)。每个方案一个 `flow` Surface 和自己的内容目录，概述用富文本，分镜存表、按流式卡片展示。建议用表的 `record_id` 作为 `shot_id`，显式顺序字段作为播放顺序。每个方案有自己的分镜记录，截图引用有权限的本工作区图片实体。表格卡片和流式控件只负责展现。同一组分镜换序要提交顺序变更，不能依赖[个人视图行序](../src/frame/desktop/src/app/aiworkspace/ui/table/rowOrder.ts)或[无序子节点集合](../src/frame/aiworkspace/core/src/plan.rs#L599)。验收重新登录、切换设备和个人排序后播放顺序不漂移。
- [x] **C2 接入 Agent 写故事。** 对照 [Agent 工作区内容手册](../src/apps/jarvis_agent/agent/cmd_skills/aiworkspace_template_dev/references/content.md)核对 CLI 和 SDK，补一个可复跑的读索引、写方案示例。输入选材批次、可选主题、受众、限制和索引摘要。无主题也给一份推荐方案，不强制回答问题或先选模板。让 Agent 引用真实镜头，给出开头、推进、揭示、收尾的理由和声音安排。对重点素材和拟用区间调用 B2 补足证据，校验后一次提交可阅读的完整方案，失败保留旧稿和具体问题。第二套故事需在取材或揭示顺序上有实质差异。到这一步不得启动成片合成、补画面或生成配乐。
- [x] **C3 统一手改、文字和语音修改。** 请求包含工作区、批次、目标方案和基准修订、相关 `shot_id`、用户指令与请求 ID。让 Agent 返回有范围的修改，逐项校验，在同一提交里更新执行字段和可读台本。纯改标题或理由不改变剪点。延长原片先按 B2 精查新增范围。调整时长、顺序、配乐需通过结构化操作重算，文字有歧义则指出待确认的那一处。基准过期时比较受影响项，冲突时保留双方修改供决定。支持撤销、重做并展示改动前后。用 §3.2 验证只变两段取材，缺素材时提出替代剪法。
- [x] **C4 支持另写、融合和保留旧版。** 另写时产生新 Canvas。融合时显式指定来源方案、修订与分镜范围，复制可编辑决定，重建镜头 ID 映射和音轨锚点。检查 [tree.clone 的共享绑定](../src/frame/aiworkspace/core/src/plan.rs#L1391)。修改融合版不会改原方案或已出成片。全实拍目标拒绝沿用其他方案的生成片段和过渡。
- [x] **C5 固定出片输入。** 在一致读视图中取到用户确实看过的修订，校验有序分镜、媒体可用性、权限、时长、音轨和限制。若存在尚未同步的编辑，先完成同步或告知冲突。保存 §3.1 的轻量出片清单、必要依赖的有效资产引用和提交标识。避免为每次出片保留整个 Workspace。[固定版本](../src/frame/aiworkspace/store/src/reads.rs#L348)依赖保留的快照，仅记序号无法保证恢复。任务执行中不重新阅读实时台本，不重新向模型猜剪法。验收只交换两个等长镜头也能识别新版，后台旧任务仍读旧顺序。

### D · 确定性合成、任务恢复与结果交付

D1 从 A2 开始，D2 只依赖 A1 的台本夹具，D3–D5 联调 A3 和 C5。Agent 的 work session 跟踪整次制作，Workflow 原生媒体步骤用已安装的 ext-core FFmpeg 执行合成。按需关联 Task Manager。

- [x] **D1 实现授权的渲染入口。** 将 A2 的验证扩展到全部原片、音乐、配音和生成片。若新增系统工作流，同步 [定义注册及静态检查](../src/kernel/workflow/src/system_defs.rs#L21)、[原生函数注册](../src/kernel/workflow/src/functions/media/mod.rs#L118)、输入校验、能力发现和系统定义数量断言。仅接受受限的剪辑字段，执行端组装参数，拒绝来自台本的任意路径、URL、命令或滤镜表达式。系统工作流的[终态输出会用于授予读取权](../src/kernel/workflow/src/server.rs#L974)，只返回本次实际生成且可交付的对象，验证台本中夹带的无关对象 ID 不会获得授权。沿用 [NativeContext](../src/kernel/workflow/src/native.rs#L391) 的取消、时限和敏感信息清理。工具、编码器、空间或权限不足时，在耗时工作开始前指出具体问题。
- [x] **D2 做可独立测试的时间线与音画合成。** 输入固定清单，探测时长、旋转、变帧率、分辨率、音轨和色彩。按原片时间精确解码裁切，统一画幅、帧率与采样率。横竖混拍默认保留完整画面，等比适配并按需留边，检查人物未被裁掉。实现硬切、淡入淡出、叠化、原声保留或静音、音乐定位和渐弱、旁白与原声的音量关系。无音轨片段补对应长度静音。优先使用用户提供或可用的配乐，缺失时保留原声并说明。生成配乐见 F5。输出优先使用手机可播放的 H.264/AAC MP4，记录实际编码参数。用 ffprobe 加完整解码、画面和音频标记校验 §3.2，建议固定帧率测试中视频误差不超过一帧，声音标记偏差不超过 50 毫秒。对真实手机样本另记结果。
- [x] **D3 串起 Agent 工作会话和任务恢复。** 按 §3.3 持久化请求、认领和交付记录。区分待发送、待认领、执行中、暂停或等待用户、登记中、成功、失败和已取消，展示阶段、进度和重试原因。相同请求 ID 配不同清单应报冲突。每次尝试关联原会话和下游运行 ID。不同提交即使复用结果也分别保留来源。[RunStore](../src/kernel/workflow/src/state.rs#L422) 在内存，`ensure` 只合并活跃运行。恢复时先查任务与产物，仅补未完成步骤。执行身份失效时保留进度和已授权产物，重新认证后继续。停止时尽力取消下游任务，迟到结果不能覆盖已取消状态。
- [x] **D4 保留备选并允许独立选用。** 核验文件可读、音画时长和最终时间表，再登记工作区资产并按请求去重追加成片。A 先提交，B 先完成并被选用，A 晚到只增加备选。重开可播放两份并改选 A，无需重做。手机用 [canSendCopy](../src/frame/desktop/src/components/delivery.ts#L224) 判断能否发送副本，不支持时允许下载。用户选择文件链接分享时，先保存到 [NFS 可分享的 Zone 文件](../src/frame/nfs_server/src/share/snapshot.rs#L167)，沿用[现有快照语义](../src/frame/nfs_server/tests/share.rs#L449)。验收独立下载的 MP4 脱离工作区仍能完整播放。
- [x] **D5 限制资源，验证回收。** 原片按需读取，按节点能力限制并发、临时盘和输出大小。[put_artifact_file](../src/kernel/workflow/src/io.rs#L536)当前整文件读入内存，大成片评估复用[分块写入](../src/kernel/buckyos-api/src/bucket_client.rs#L210)，保留确定性元数据与桶绑定。任务结束后释放过程文件、租约和无主暂存。删除一个方案不能清掉其他方案共享的素材和分析。删除源文件或失去读权时，受影响镜头标记失效并提供重新关联，禁止按同名文件自动替换。已独立保存且仍有权读取的成片可继续播放。

### E · 手机上的两个创作决定

E1、E2 可先用 A1 夹具开发，E3 接 B、C、D 真实链路。优先复用 [AI Workspace 手机壳与控件](../src/frame/desktop/src/app/aiworkspace/README.md)，首屏不暴露宏的分析、编码、运行步骤。

- [x] **E1 选材与提交。** 从手机文件多选进入，已有工作区相册可多选视频发起剪辑，复用 [MobileAlbum](../src/frame/desktop/src/app/aiworkspace/ui/directory/MobileAlbum.tsx) 和现有上传进度。给出已选项、总量、主题输入、素材范围、外发说明和现有账户提示。主题允许留空。上传前识别超限、无权、重复和明显不支持的文件，保留其余选择。区分“尚在手机上传”、“AIWS 已接收”和“Agent 已接单”三个状态。浏览器失去本地文件句柄时允许重选并复用上传成功项。
- [ ] **E2 让文字和语音都指向正确的工程。** [默认上下文](../src/frame/desktop/src/app/aiworkspace/ui/jarvis/context.ts#L16)最多列 12 个选中对象，[语音消息跳过上下文拼接](../src/frame/desktop/src/app/aiworkspace/ui/jarvis/JarvisPanel.tsx#L86)，同一 Agent 的[面板会话](../src/frame/desktop/src/app/aiworkspace/ui/jarvis/session.ts)还可跨工作区复用。先提交完整请求与选材清单，再用 `sendToPanelSession` 发送有请求 ID 的指令。复用[录音输入](../src/frame/desktop/src/components/conversation/input/VoiceRecorder.tsx#L223)，转写后走 C3，或将语音文件与同一请求明确绑定。按 §3.3 跟踪工作会话回执。无可用 Agent 时保留选材和请求，明确提示如何恢复。验收选择 20 段以上、切换工作区、语音融合 A 的开头与 B 的中段、断线重发、麦克风被拒后改用文字。
- [ ] **E3 完成台本到成片的连续体验。** 首先显示推荐故事、主题和时长，下方按播放顺序展示真实截图、场景和理由、成片时间、原片区间、声音安排和来源。点分镜可回看对应原片区间。底部提供「生成成片」，可选另写、比较、微调、查看修订差异。上传、分析、写故事、制作和保存可分辨，部分失败列出受影响素材并允许重试。备选可切换、选用、保存或分享。重开恢复当前工程和原任务，按权限提供工作会话的暂停、恢复和停止。真机检查长列表、屏幕旋转、键盘遮挡、返回、后台恢复、视频起播与拖动。

### M1 全程约束与完成条件

- [x] **H1 从第一次分析起核对权限和调用范围。** 与 B1、C2、E1 一起实现。分别记录全实拍、仅本地、允许外发的素材与用途、配乐来源和生成授权。手改、Agent 操作、合并、缓存命中和重试都经服务端校验。沿用 [AICC 路由和重放](../src/frame/aicc/src/service/inference.rs#L1253)及[账户检查](../src/frame/aicc/src/service/inference.rs#L1423)。模型不可用、余额不足或策略拒绝时说明原因，保留可恢复进度。付费调用前记录请求 ID 和输入版本，受理后记录任务 ID。结果未知先查原请求。按 Q7 延后剪辑侧的生成估价、项目预算和超支拦截。
- [x] **H2 度量和回归。** 随 B–E 记录首次上传、素材分析、首份可读方案、已有索引写第二份、局部修改和最终成片的分段耗时。按素材记录分析覆盖、复用、精查范围与模型用量，按任务记录 Token、语音秒数、视频秒数、请求数、AICC 已返回的用量与费用（如有）、峰值内存、临时盘和输出大小。用同一批素材对比默认策略和新策略，记录漏掉的短动作、对白、时间误差和换故事重复调用量。只记录必要的匿名指标，日志不写家庭录像、转写正文、私有地址或令牌。先出基线再定性能目标。

M1 完成时，A–E 和 H 全部有验证记录，§7 的 V1–V8 通过。一个从未用过该功能的人能只用手机走到选用并保存成片。不要用写死的台本、静态卡片或模型生成预览代替这次验收。

## 5. M2 · 参考风格、生成补镜与声音

- [x] **F1 分开风格参考与取材。** 依赖 B4、C2。用户指定的风格视频单独分析开场、镜头时长分布、运镜、音乐进入时机和叙事节奏。将可借鉴之处写进台本。仅作风格参考时，其画面、音频和文件对象不能进入剪辑素材集合、生成条件或发布包。支持用户删除参考后继续编辑已写好的故事。
- [x] **F2 生成前核对用途、授权和模型能力。** 依赖 C5、H1。台本列出缺镜或生成过渡的位置、用途、时长、参考范围、画面描述、运动意图和实拍替代方案。依照 [AICC 条件校验](../src/frame/aicc/src/video/mod.rs#L1010)核对模型是否接受首尾帧、参考视频、时长、分辨率、画幅和音频。5–15 秒只作示例。全实拍时计划和执行都禁止生成画面及生成过渡。配乐按独立授权处理，无需设置剪辑项目预算。
- [x] **F3 只交付授权的参考素材。** 依赖 F2。[AIWS 现有桥接](../src/frame/aiworkspace/aiws/host.js#L211)会组装首尾帧和参考图片，[AICC 当前测试](../src/frame/aicc/src/video/tests.rs#L149)要求参考视频时间范围覆盖整条输入。需要局部参考时，按需生成仅含授权区间的独立短片或边界帧，检查实际起止、音轨和文件元数据。未同意原声外发时移除音轨。不得用整段家庭录像替代局部参考。预处理阶段无需预切所有片段。
- [ ] **F4 生成、恢复并合成。** 依赖 D3、F2、F3。按分镜保存请求标识、AICC 任务 ID、实际模型与结果。[恢复任务](../src/tools/buckyos-agent/commands/resume_aicc_task.ts)优先于重发。实测生成片的音画轨道及时长，按已声明规则裁短，长度不足或改变故事时让用户查看修订。切换模型和外发范围均须符合原授权。未改镜头沿用已选产物，重新生成是独立决定。确认配乐来源及使用范围，旁白可用已有音频或经允许生成配音。最终走 D2–D4，实拍与生成标识保留到成片详情。

可选运镜示意先用静态图或首尾帧对比测试。只有用户仍无法理解且演示能改善判断时，再单独评估 Three.js 的体积、手机性能和维护成本。

### F5 智能配乐

- [ ] **把配乐纳入写故事和出片的常规流程。** 依赖 C2、C5、D2–D4、H1，可与 F1–F4 并行。B3 有结果时用它定位对白，转写不可用时仍可按镜头和手工标记安排声音。按[作曲 TODO 的 L1–L6](aicc-llm-compose-todo.md)接入。先跑通「没有 `audio.music`，只有可用的 `llm.compose`」的 23 秒器乐场景。

**写台本时决定哪里需要音乐。** 更新 [`video_edit take`](../src/tools/buckyos-agent/commands/video_edit.ts#L81)、[写故事手册](../src/apps/jarvis_agent/agent/cmd_skills/video_edit/references/story.md)和[手机台本](../src/frame/desktop/src/app/aiworkspace/ui/video/StoryBlock.tsx)。结合原声分析、镜头节奏和故事转折，标明配乐来源、起止镜头、情绪变化、应听清的原声和淡出位置。以 §3.2 为例，车窗和回头先让观众听清“到了没有”和“快看”，全景出现才起乐，末镜渐弱露出脚步声。用户选择不要音乐或现场演奏本身就是重点时，直接保留原声。写台本和改台本时只预检配乐能力，作曲、生成音频和渲染的调用次数均为零。

| 条件 | 如何执行 |
| --- | --- |
| 用户明确不要配乐，或决定只保留现场声 | 保留原声或留白，不自动选曲或生成音乐 |
| 用户选定配乐或已有合适且获准使用的音乐 | 复用音频文件，检查读取权、使用范围和实测时长。仅供风格参考的音频不能入片 |
| 需新配乐且用户允许生成 | 默认器乐，优先预检 `llm.compose` 和本地渲染能力。按实际用户、Agent、策略组和本地限制检查。即便 `audio.music` 未覆盖，也可经 Astra 作曲 |
| 作曲预检无候选、本地渲染器缺失或用户选择直接生成音频 | 允许生成时预检 `audio.music`，可用时走现有路径。遵守用户指定的模型、外发限制和账户策略。标明实际来源，模型调用已受理或结果未知时不另发付费请求 |
| 禁止生成、两种途径都不可用或明确失败 | 采用获准的已有素材或按台本保留原声与留白。说明具体限制和缺口，不能只凭 `audio.music` 缺失就宣告无法配乐。用户明确要求必须有配乐时保留进度，允许换曲或恢复 |

[项目设置](../src/frame/desktop/src/app/aiworkspace/ui/video/BoardBlock.tsx#L113)保留独立的 `music_generation` 授权。主动规划不改变[默认授权](../src/frame/aiworkspace/video-edit/model.ts#L101)。未授权时可提示「允许生成配乐」，不得写入待生成音轨或调用生成模型。`footage_only` 只限制画面。`local_only` 在预检与执行时都生效，本地渲染不能作为把作曲请求发往云端的理由。

**点「生成成片」后的执行顺序**

1. **冻结输入。** 复用 [Track](../src/frame/aiworkspace/video-edit/model.ts#L64) 的 `from/to`、`in_ms`、增益、淡入淡出和 `generate`。把配乐要求和相对转折点固定到[出片清单](../src/frame/aiworkspace/video-edit/manifest.ts)，勿从后来改过的台本补读。按[最终时间表](../src/frame/aiworkspace/video-edit/timeline.ts#L45)计算 `end_ms − start_ms`，已扣除叠化。新曲默认从文件起点用，非零入点要额外覆盖 `in_ms`。改已发布格式时按 §7.2 处理版本与迁移。
2. **制作音轨。** [`makeMissing`](../src/tools/buckyos-agent/lib/video_edit/film.ts#L117) 在核验权限、查既有文件和任务后，按轨调用 [`connect.ts`](../src/tools/buckyos-agent/lib/video_edit/connect.ts)。器乐作曲采用 `llm.compose → 校验乐谱 → Zone 内渲染 WAV`。直接生成仍走 `audio.music`。无论哪条路径，都要先验证音频、登记 AIWS 资产，取得真实 `FileRef`、实测时长和来源，再交给 `montageInput`。
3. **对齐原声。** 复用 [`media.montage`](../src/kernel/workflow/src/functions/media/montage.rs#L609) 对齐采样、裁短、调增益、渐入渐出和混音。当前自动压低背景声只由独立旁白轨触发。原片中的对白、倒数和脚步声需按台本分段让音乐减弱或停下。音乐短于使用区间时标出 `track_short` 和缺口，不自动循环或覆盖原声。验收时听最终 MP4。
4. **改剪点优先复用。** 统一 [`story.ts`](../src/tools/buckyos-agent/lib/video_edit/story.ts#L177) 和 [`film.ts`](../src/tools/buckyos-agent/lib/video_edit/film.ts#L128) 的复用判断。已采用的乐谱和音频随音轨保留。调整入点、音量或淡出只重混，改渲染音色可复用乐谱，明确要求换曲才另起作曲任务。§3.2 从第 9 秒起乐改到第 11 秒时，同一音乐对象由 21 秒裁至 19 秒，末尾仍能听见脚步声。
5. **恢复和记录。** 在 `vs-jobs` 按请求、音轨和步骤保存幂等键、任务 ID 与产物。乐谱和 WAV 分开命名，在 `vs-made` 取缓存时核对文件类型，避免同名前缀的 JSON 被当成音频。任务仍运行或结果未知时查原任务，不能把 `still_generating` 吞成 `no_music` 提前交付。渲染或混音中断只补缺失步骤。按实际 `cut.tracks` 和来源填写成片记录，未混入的计划音轨只记警告。

## 6. M3 · 交互页面与家庭分享

- [x] **G1 绑定最终时间表。** 依赖 C5、D2、D4。先支持用户从已有工作区事件选取关联对象，Agent 可提出关联建议。编辑时绑定分镜 ID 和镜内偏移，交付时解析为对应成片的实际区间。定义叠化时两个场景都命中的展示顺序、时间边界、删除和无事件状态。每次播放都读取同一版本的成片和事件时间表。更新共享页面时一同切换，避免旧视频配上新时间表。
- [x] **G2 沿用 AIWS 的页面分享。** 对照 [页面地址](../src/frame/aiworkspace/server/src/pages.rs#L41)和[分享范围](../src/frame/desktop/src/app/aiworkspace/ui/shell/shareScope.ts#L59)，创建只含观众内容的独立页面。用现有权限和链接入口分享。保持独立版本时分别分享 A、B 页面。需要跟随更新时由创作者把同一已分享页面更新到 B，重开原地址读取 B。编辑草稿、后台完成或改选备选均不自动更新已分享内容。沿用[工作区引用规则](../src/frame/aiworkspace/store/src/reads.rs#L315)，不新增链接协议。连续播放不打断，暂停才展示事件，返回后继续播放。保留 [NFS 对 HTML 的下载限制](../src/frame/nfs_server/tests/share.rs#L943)。[现有播放地址](../src/frame/aiworkspace/server/src/stream.rs#L19)默认 6 小时有效，访问时按观众身份换取。
- [x] **G3 分开验证页面、视频和事件权限。** 投放前预览实际可见内容和范围，用户明确选择分享对象后才发布。用有事件权限的家人、仅能看成片的家人、无权访问者分别验证。服务端剔除未授权事件的标题、缩略图、位置、地址及关联 ID。不开放创作 Canvas、源片、分析结果、提示词和备选。分别验收文件链接过期或撤销、[关闭邀请和移除成员](../src/frame/aiworkspace/store/src/entries.rs#L230)、独立授予的权限、事件后续撤权及播放地址续期。失去读权后[新媒体请求](../src/frame/aiworkspace/server/src/stream.rs#L198)必须被拒绝。已下载的副本无法收回。

## 7. 后续 Agent 怎样证明完成

### 7.1 验收矩阵

V1–V8 覆盖首版。V9、V10、V13a–c 覆盖风格、画面和配乐生成。V11–V12 覆盖交互交付。按[需求 §8](buckyos_智能视频剪辑工作需求.md#L244)逐条验收，保留实际操作和结果。以下编号也用于记录失败和回归。

| 编号 | 操作 | 可观察、可复查的通过条件 |
| --- | --- | --- |
| V1 | 手机选生日素材，不填主题，依次点「生成」和「生成成片」 | 自动推荐一套，先看到台本，再得到可保存的独立视频。未强制问答或逐镜确认 |
| V2 | 对金字塔素材只写两份故事 | 两份 Canvas 同在，开头或揭示顺序有区别，读者能复述理由。索引复用，未启动合成、生成画面、生成音乐或发布 |
| V3 | 全批粗筛，再点名一条静音素材精查，另测语音识别失败和清缓存后换主题 | 只补重点及拟用区间。同一秒内两帧的实际位置和图像均正确。B 的两个样本判断正确，截图在各自区间内，未知声音不写成确切对白。换主题无全量重析 |
| V4 | 口述融合两方案，再手改一个剪点，切换工作区后重试 | 新方案有指定开头和中段，原方案不变。使用完整选材范围，无跨工程写入和重复请求 |
| V5 | 执行 §3.2 三组样例，关闭画面生成，另测没有足够原片的延长 | 输出 30、30、29 秒，剪点与音乐跟随画面，原声可辨，画面生成调用为零。让未读台本的人指出首次看到全景的时刻，核实前镜没有提前露出全景。无法延长时说明原因并给实拍替代 |
| V6 | 调换等长镜头，连续提交 A、B，在不同设备打开并调整个人排序，让 B 先完成，选 B 再选 A | 各自按提交清单的顺序渲染，视图排序、后续编辑和清理无关历史快照不影响出片。回选旧片不触发重做，不改变最新台本 |
| V7 | 混入超限、损坏、无权文件。另测合法 100 MiB 原片，横竖混剪输出大于 32 MiB 的 MP4 | 明示问题文件并保留其余选择。人物未被裁掉，双原片可读。可播放、独立保存和普通分享，设备不支持发送副本时可下载 |
| V8 | 上传中断、面板已发送但回执丢失、接单后关页、登记超时。另测 Agent 宿主和 Workflow 分别重启、停止、余额不足和撤权 | 可区分重选、重查、恢复原工作会话和补登记。跨面板重发只认领一次，关页后可继续完成。无重复付费或重复备选，撤权后无法再读受限对象 |
| V9 | 选好家庭原片，另加一条仅供风格参考的视频，选择全实拍 | 台本指出借鉴点。逐镜来源和音轨均不混入参考视频，未调用画面生成模型 |
| V10 | 分别生成缺镜和过渡，模拟模型不支持、账户拒绝及生成中断 | 无需设置项目预算。能核对实际授权范围、任务 ID、产物和最终落点。支持回退实拍，恢复或改其他镜头不重做已选生成段 |
| V11 | 分享 A 的文件快照和观众页，制作并选用 B，再明确更新同一观众页。另测独立分享两版 | 文件快照始终为 A。只选用 B 时页面仍为 A。更新页面后重开，画面和事件一起从 A 的 9 秒切到 B 的 11 秒。独立分享的两页各自保持对应版本。连续播放不打断，暂停、跳转时边界正确 |
| V12 | 用三种身份访问。分别测试文件链接过期、关闭加入入口、撤回成员授权和单独撤销事件权限 | 新加入、既有成员及独立授权按各自权限生效。核对页面、媒体与事件的实际响应，失权后不能再次读取。未授权的原片、台本、备选和事件信息不可见 |
| V13a | 全实拍、允许配乐，未特别要求作曲。仅接入合格 Astra，关闭 `audio.music`，让音乐覆盖整段 23 秒短片 | 台本主动安排音乐，写台本时作曲调用为零。出片时一次作曲，记录实际型号、任务 ID、乐谱与 23 秒 WAV，画面和 `audio.music` 生成调用均为零。成片可解码且能听清重点原声 |
| V13b | 分别测试已有曲目、仅有 `audio.music`、禁用生成、明确无配乐、仅本地、两路均缺失和余额不足 | 各自遵守选择、授权与策略。无授权时两种生成调用均为零。来源、提示和成片实听一致，不把账户错误写成缺模型 |
| V13c | 生成中断、乐谱无效、渲染中断、音轨过短、§3.2 改剪点后再出片 | 可查原任务并恢复，不重复计费。无效乐谱不执行，缺口有提示。第 9→11 秒改点只重混，沿用原音轨且片尾脚步声可辨 |

### 7.2 仓库验证入口

以下是后续实施时的验证入口，从 `buckyos/` 根目录执行。按改动选包，先跑关联用例，再跑受影响的构建和回归。现有用例覆盖基础设施，实施时需新增剪辑专用测试。

```bash
cargo test --manifest-path src/Cargo.toml -p workflow -p agent_tool -- --test-threads=1
cargo test --manifest-path src/Cargo.toml -p workflow ffmpeg_splits_transcodes_plans_and_samples_by_segment -- --ignored --nocapture
cargo test --manifest-path src/Cargo.toml -p aiworkspace-core -p aiworkspace-store -p aiworkspace -- --test-threads=1
cargo test --manifest-path src/Cargo.toml -p libopendan --test plan_wait a_waiting_plan_is_interrupted_by_a_restart_and_waits_on_after_a_resume
cargo test --manifest-path src/Cargo.toml -p buckyos-api -p aicc -p nfs_server -- --test-threads=1
deno test --allow-read --allow-write --allow-run --allow-env src/frame/aiworkspace/aiws/aiws_test.js
pnpm --dir src/frame/desktop run check
pnpm --dir src/frame/desktop exec playwright test --config=playwright.aiworkspace.config.ts flow.spec.ts media.spec.ts album-upload.spec.ts jarvis.spec.ts team-trip-agent.spec.ts
```

- [Workflow 媒体真实工具用例](../src/kernel/workflow/src/functions/media/tests.rs#L1660)可能因缺工具而提前返回，检查日志和实际产物。新增系统定义时同步 [system_defs](../src/kernel/workflow/src/system_defs.rs#L178)、[服务测试](../src/kernel/workflow/src/server/tests.rs#L306)、[DV 定义列表](../test/workflow_test/workflow_dv.ts#L156)与[用例说明](../test/workflow_test/testcases.md)。复用 [runMediaVideoNdnCase](../test/workflow_test/workflow_dv.ts#L1281) 的临时授权和缓存检查。
- A3、D3 对照 [Agent 重启与恢复测试](../src/frame/lib_opendan/tests/plan_wait.rs#L225)，补验剪辑请求的认领、恢复和唯一交付。F5 扩展 [Agent 的配乐测试](../src/tools/buckyos-agent/lib/video_edit/video_edit_test.ts#L323)和[真实 Zone 用例](../src/frame/desktop/tests/dv/aiworkspace.video.spec.ts)。按 [V13](#71-验收矩阵) 分别记录真实调用和模拟结果。先构建 `aiworkspace` 与 `nfs_server`，检查用例没有被跳过。

  ```bash
  cargo build --manifest-path src/Cargo.toml -p aiworkspace -p nfs_server
  deno test --no-config --allow-read src/frame/aiworkspace/video-edit
  (cd src/tools/buckyos-agent && deno test -A lib/video_edit)
  pnpm --dir src/frame/desktop exec playwright test --config=playwright.aiworkspace.config.ts smart-video-editing.spec.ts
  ```

- AIWS 固定版本回归可扩展 [format1.rs](../src/frame/aiworkspace/store/tests/format1.rs#L93)。改动共享内核且影响浏览器时运行 `bash src/frame/aiworkspace/wasm/build.sh`。扩展[剪辑面板测试](../src/frame/desktop/tests/aiworkspace/smart-video-editing.spec.ts)和上传到成片的真实链路，单列浏览器模拟、真实 Zone、真机三类证据。
- 真实 Zone 先执行 `uv run src/check.py` 确认运行状态，再用 `uv run test/run.py --list` 核对模块。按[工作流测试前提](../test/workflow_test/testcases.md)运行 `uv run test/run.py -p workflow_test`。真实模型测试使用获准样本和账户，无权限或模型时继续本地验证并明确记录未测项。
- 按 [AGENTS.md](../AGENTS.md#L154) 和 [触发规则](../harness/trigger_rules.md) 核对变更影响。沿用既有实体能表达时优先复用。涉及新的持久格式或桶时说明保留方与清理策略，核对 [Node Updater](../src/kernel/node_updater/readers.toml)。修改已发布格式时同步版本、迁移与测试。新增 RPC 联查共享协议、SDK、前后端、权限和兼容性。按实际变更联动中文文档和 [Agent 手册](../AGENTS.md#L209)，特别是 `ui_core`、`aiworkspace_template_dev`、`aigc_video` 和 `aigc_audio`，同步核对 `llm_understand_media` 帮助及工作会话指令。引入新依赖或通用组件前遵守仓库的确认要求。

## 8. 设计决策与原答复

引用块保留原答复。每项下方列出对应任务、验收编号及实施解释。后续实验若发现限制，请在 §9 记录证据和需要调整的部分。

### Q1 谁执行合成，工作区如何授权

> 按建议，用aiws

**A2、D1–D2、V7**　AIWS 管工程、授权和提交，Agent 组织任务，Workflow 原生媒体步骤调用 FFmpeg。若一次执行无法隔离多源，先逐镜处理，再对中间产物逐项鉴权拼接。记录重复编码损失、临时盘和耗时。

### Q2 谁负责关页后的任务

> 原理上，开始生成是一个典型的Agent任务或许愿格任务（这个可以先不做），因为是一个典型的Agent生成任务，所以生成的时候走的是Agent控制的work session

**A3、D3、E2、V8**　按 §3.3 走 Agent 控制的 work session，从认领到登记可追踪。首版不做许愿格接入。重点验证关页、工作会话暂停和回执丢失三种情况。

### Q3 如何平衡镜头召回与成本

> 按建议，建议对用户感兴趣的，用到的素材，可以做深度的采样分析（相当于llm-understand-meida有不同的分析精细的度）

**B1–B4、C2–C3、V3**　给 `llm_understand_media` 增加分析精细度。全批先粗筛，重点和入选素材按需精查。用短动作召回率、剪点误差、调用量和耗时确定采样参数。

### Q4 用表格还是逐镜 Block

> 按建议

**C1、C3、E3、V6**　用分镜表保存有序记录，在流式 Canvas 展示卡片。复杂表现可扩展控件，播放顺序只认分镜表。

### Q5 保留整份 Workspace 快照还是专用剪辑清单

> 按建议

**C5、D4–D5、V6**　出片固定轻量清单和有效资产引用。验证重排、历史版本清理和依赖保留。若无法一致读取，再对比 [doc.checkpoint](../src/frame/aiworkspace/store/src/export.rs#L190) 的成本。

### Q6 音画裁剪与默认输出

> 按建议，我记得GPT6.3的音乐生成能力也非常强了，可以补一下现在的aicc 的usecase

**D2、F5、V7、V13**　优先保留完整画面，必要时留边。每份台本都规划配乐与留白。授权新增器乐时，GPT‑6.3 Astra 通过独立用途 `llm.compose` 交付乐谱，由 Zone 内的渲染器产出音频。直接返回音频的音乐模型保留 `audio.music` 路径。详见 [F5](#f5-智能配乐)。

### Q7 生成费用和自动化程度

> 先暂时不做生成阶段的成本控制（用户本身也有余额），这个留到下一个阶段

**H1–H2、F2、F4–F5、V8、V10**　本期沿用账户余额、权限和幂等机制。下一阶段再评估剪辑侧的生成费用预估、项目限额及超支处理。本期不以估价或预算配置作为生成前提。素材外发和生成授权仍分别检查。

### Q8 分享链接是否跟随改版

> 先按现有的分享模式，从目前的实际使用来看，两种方式都有用户基础。

**D4、G1–G3、V11–V12**　文件快照保留指定版本，共享观众页可随创作者明确发布的内容更新。分别沿用 NFS 和 AIWS 的分享入口和权限规则。

## 9. 实施记录

以下保留首版实施记录，新增作曲流程单独验收。三类证据分开写：**模拟**是单元测试和浏览器自动化，Agent 与模型由脚本代替；**真实 Zone** 是本机 Zone 上的真实 Agent、模型、Workflow 和手机尺寸的 Chromium；**真机**一项都还没有做。

### 9.1 还没有勾选的

| 任务 | 已经有的 | 还差什么 |
| --- | --- | --- |
| A1 | 工程夹具、素材生成脚本、离线时间表命令，三组样例算出 30、30、29 秒 | 授权的真人短动作样本。现在的样本是脚本画的人物 |
| B3 | 有声、无声、转写不可用、恢复后只补声音，均为模拟通过 | 本机 Zone 没有 `audio.asr` 路由，没有用真实转写验证“快看”不被截断 |
| E2 | 20 段以上、切换工作区、断线重发、录音随请求保存、麦克风被拒改用文字，均为模拟通过。文字融合 A 开头和 B 中段已在真实 Zone 通过 | 同上，语音要转写后才能执行，真实语音融合未验 |
| E3 | 台本、出片、比较、选用、保存、分享已在手机尺寸的 Chromium 里走通 | iPhone / Android 真机的键盘遮挡、旋转、后台恢复、视频拖动 |
| F4 | 只发授权片段、任务恢复、合成、不重复生成，均为模拟通过 | 本机 Zone 没有 `video.generate` 路由，没有真实生成过画面 |
| F5 | `llm.compose`、本地渲染和剪辑调用已实施。V13a–c 模拟通过。真实 Zone 走通了：台本安排配乐、无模型时说明原因、用测试写好的乐谱渲染并混音、改剪点只重混 | 真实 Astra 已经官方 API 作曲出片，配乐 13 秒，见[作曲 TODO §5.3](aicc-llm-compose-todo.md#53-真实-astra-调用12-24)。还差整段 23 秒的真实作曲、专业音乐模型出片、真实转写下的对白让位，以及真人试听 |

M1 的完成条件里，“一个从未用过的人只用手机走到保存成片”还没有做，需要真人参加。V5 里请未读台本的人看片、V2 里请读者复述理由也是这样。

### 9.2 逐项记录

| 日期 | 任务 / 验收编号 | 改动或提交 | 运行命令、结果和证据位置 | 遗留问题或设计决定 |
| --- | --- | --- | --- | --- |
| 12-21 | A1，V5 | `src/frame/aiworkspace/video-edit/`：`timeline.ts`、`fixtures/`、`tools/samples.ts`、`tools/timeline.ts` | 模拟：`deno test -A`（该目录）17 过；Rust 端共用同一份样例，`the_three_samples_come_to_their_times` 过 | 缺真人样本 |
| 12-21 | A2、D1，V7、V8 | `asset.grant_use` / `asset.release_use`（aiworkspace）、`bucket.grant_holdings` / `revoke_holdings`（nfs_server）、`media.montage` | 模拟：`originals_are_lent_all_or_none_and_taken_back`、`a_film_is_cut_only_from_originals_the_caller_may_read_each_on_its_own` 过。真实 Zone：`aiworkspace.video.spec.ts` 的 “only from originals its maker may take out” 过 | 每个原片同时要有工作区的读取和导出权，一个不满足就全部不借出。各输入用各自的租约 |
| 12-21 | A3、D3，V8 | 命令 `video_edit`、手册 `cmd_skills/video_edit`、任务表 `vs-jobs`；`jarvis/session.ts` 让被中断的面板会话继续 | 模拟：命令测试 14 过，含回执丢失、停止、篡改。真实 Zone：关页后完成；在 `taken` 和 `cutting` 时重启 Agent 宿主，各只得到一份成片；`cutting` 时重启整个 Zone，点重试后只有一份成片 | Workflow 重启不会自动续做，由用户点重试。余额不足只有手册里的处理说明，没有测过 |
| 12-21 | B1、B2、B4，V2、V3 | `media.shots`、`llm_understand_media` 的精细度和区间、`analysis.ts` 的索引 | 模拟：`two_frames_of_one_second_keep_their_own_object_and_time`、`ffmpeg_finds_a_short_action_in_a_silent_minute` 过。真实 Zone：两条静音样本都找到第 8 秒的回头，甲到 13.0 秒、乙到 15.0 秒；甲再延长 2 秒被拒绝，并给出替代剪法 | 索引只看抽帧，没有用模型直读视频 |
| 12-21 | B3，V3 | `media.speech` | 模拟：`without speech recognition there is still a story, and later only the speech is had` 过 | 缺真实转写 |
| 12-21 | C1–C5，V2、V4–V6 | 每个故事一个 Canvas（`vs-<故事>`）、`StoryBlock`、`edits.ts`、`manifest.ts` | 模拟：浏览器用例 8 过，含手改、撤销和重做、别处改动冲突。真实 Zone：第二个故事 282 秒，没有重看原片；融合 42 秒，两个原故事不变；局部修改只动被点名的镜头 | 用原生 React Block，没有另做 HTML 控件或模板。手机没有画布工具栏，撤销按钮放在台本页上 |
| 12-21 | D2，V5、V7 | `functions/media/montage.rs` | 模拟：真实 ffmpeg 用例 13 过，三组样例逐帧核对。真实 Zone：横竖混拍，34.9 秒，1920×1080 H.264/AAC，85 MB，点出片到完成 40 秒 | 每段画面单独跑一条命令再拼接，否则内存随镜头长度和数量增长，见 9.3 |
| 12-22 | D4、E1，V1、V6、V7 | `BoardBlock`、`FilmBlock`、相册和新建入口 | 模拟：两份成片切换选用、重复和不支持的文件、三种状态分开显示均过。真实 Zone：含 126 MB 原片的 4 段素材，不填主题，697 秒得到台本 | 上传、写故事的耗时主要在模型 |
| 12-22 | D5 | `data.ts` 的 `useAstray` / `relink` / `bringBack`，`StoryBlock` 的失效提示 | 模拟：“an original that is gone is said at its shots…” 过：同名的别的文件被拒绝，改了名的同一文件能接回，移到别的相册可一键改用。真实 Zone：出片后临时目录为空 | 按对象识别，不看文件名。失效提示只有模拟证据 |
| 12-22 | E2 | `Say`（文字和语音）、`Request.voice` | 模拟：“more than twenty videos…” 过。期间修掉一个缺陷：录音条盖住了发送按钮 | 录音文件写进请求，由 `video_edit take` 转写，没有改面板的语音消息 |
| 12-21 | H1 | 限制写在项目和出片清单里，命令、`media.montage`、授权三处各自检查 | 模拟：`nothing is generated where only footage is allowed` 过。真实 Zone：权限用例过 | — |
| 12-21 | H2 | 任务行记录各步耗时和用量 | 见 9.3 的基线 | 性能目标待定 |
| 12-21 | F1，V9 | 素材用途 `style` | 真实 Zone：520 秒，台本写明借鉴了“结尾回到开场画面”，镜头和音轨都没有用到参考视频 | — |
| 12-21 | F2–F4，V10 | `media.piece`、生成镜头的字段和检查 | 模拟：`a missing shot is made from the allowed piece alone, once`、`ffmpeg_passes_on_the_allowed_piece_and_nothing_else` 过 | 缺真实生成 |
| 12-21 | F5，V13 | 配乐授权、按镜头定位和裁短 | 模拟：`music is composed only when allowed, kept, and cut to a new length instead of composed again` 过 | 缺真实生成 |
| 12-23 | F5，V13a | `lib/music/`（乐谱、渲染、作曲请求）、`film.ts`、`connect.ts`、`story.ts`、写故事手册的 Music 一节 | 模拟：`without a music model a score is written once, played here, and cut to a new length instead of written again` 过，写台本时作曲 0 次、出片 1 次。真实 Zone：`aiworkspace.video.spec.ts` 的 “music is written into the story…” 过，台本自动安排配乐，`vs-made` 在出片前为空 | 真实 Zone 里的乐谱由测试写好，**没有调用 Astra** |
| 12-23 | F5，V13b | `take` 预检两条路径，成片警告 `no_music` 带原因 `no_way_to_music` / `account` / `bad_score`，台本页可直接允许配乐 | 模拟：`music comes by the way the person allows and the Zone has`、`a score that cannot be played is neither played nor ordered again, and an account that is empty is said to be empty` 过，浏览器 9 过。真实 Zone：两路均缺失时照样出片，页面写明原因 | 仅有 `audio.music`、仅本地、余额不足只有模拟证据 |
| 12-23 | F5，V13c | `vs-jobs` 按音轨和步骤记录任务与产物，`media.montage` 增加 `quiet` | 模拟：`music that is on its way is waited for; what was paid for is never ordered again`、`ffmpeg_lowers_the_music_where_something_has_to_be_heard` 过。真实 Zone：首镜短 0.5 秒后再出片，乐谱和 WAV 是同一对象，没有再渲染 | 9→11 秒改点和片尾脚步声只有模拟证据。生成中断没有在真实 Zone 测 |
| 12-24 | F5，V13a、V13c | `requests.ts` 按出片清单读授权，`message.ts` 和 `video_edit` 手册写明以 `take` 为准 | 模拟：配乐用例补上先 `take` 再 `film`，29 过，浏览器 9 过。真实 Astra 经 `codex-proxy`：乐谱无声，校验拦下，成片保留原声并标出 `bad_score`，没有重发。真实 Astra 经官方 API：作曲 1 次 53.7 秒、0.0854 美元，成片带配乐，改剪点后只重混 | V13a 只差音乐覆盖整段 23 秒。Codex 账号这条通道不能用来作曲 |
| 12-21 | G1–G3，V11、V12 | `media.moments`、观众页 `vs-watch-*` | 模拟：创作者、能看事件的家人、访客三种身份，以及把新成片放上原页面，均过。真实 Zone：家人只看到有权看的事件，撤权后事件、页面和已发出的播放地址都失效 | 链接过期、关闭加入入口沿用现有实现，这次没有重测 |

真实 Zone 的复跑方法在 `src/frame/desktop/tests/dv/aiworkspace.video.spec.ts` 的文件头。工作区 `ws_2612ljui` 留着没删，里面有 3 个故事和多份成片。

### 9.3 实测基线和核验结论

- **耗时**：首份台本 697 秒，看素材用掉 74,223 token；第二份台本 282 秒，看素材 0 token；融合 42 秒；出片 15–40 秒。
- **内存**：合成时 ffmpeg 峰值 896 MB（两个 1 分钟的 1080p 镜头加叠化，22 线程）。改成逐段处理之前，40 个镜头用到 8.6 GB，单个 1 分钟镜头用到 6.3 GB。workflow 服务自身 29–95 MB，临时盘约 200 MB。
- **召回**：默认采样每分钟 4 帧，会漏掉第 8 秒的回头。新的粗筛加精查能找到。
- **12-22 核验直接音频输出。** [Astra 模型说明](https://developers.openai.com/api/docs/models/gpt-6.3-astra)列出文本输出，未将它挂到 `audio.music`。首版测试 Zone 当时没有可用的直接音乐路由。该结果仅覆盖直接音频输出。
- **12-23 作曲验证。** 《沿湖慢车》用固定乐谱在本地渲染出五条分轨和 23 秒立体声 WAV，验证了从乐谱到文件的步骤。未通过 AICC 调用 Astra，也未走视频工作区出片。后续按 [作曲 TODO](aicc-llm-compose-todo.md) 和 V13a–c 补证。
- **12-23 配乐出片（真实 Zone，乐谱由测试写好）**：点出片到完成 21–76 秒（11 次），其中渲染 14–23 秒的音乐用 0.4–0.6 秒，剪接混音 10.8 秒。首份台本 237–307 秒（3 次），看素材 4.4–4.7 万 token。真实 Astra 作曲 53.7 秒，校验 63 ms。
- **12-23 配乐音量**：第一次跑出来的配乐几乎听不见（−45 至 −54 dBFS）。Agent 听不出哪里有人说话，就把两个镜头整段又压了 15 dB。手册改成只在需要听清的几秒让位，定位不到人声时整条用 −15 dB，重跑后台本照此安排。−12 dB 时，测试素材里较轻的人声只比配乐高 8.8 dB，这是改用 −15 的依据。以上是电平测量，没有真人试听。
- **本来就不过的用例**，和这次改动无关：`album-upload.spec.ts:310`、`media.spec.ts` 的 MD-04、buckyos-api 的 `download_notify_revision_is_the_latest_and_marked`、AIWS 文案检查里地图和表格的缺译。
