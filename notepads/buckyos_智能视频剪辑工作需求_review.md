# BuckyOS 智能视频剪辑需求评审

评审对象为[《BuckyOS 智能视频剪辑工作需求》](buckyos_智能视频剪辑工作需求.md)，依据本地 BuckyOS 0.7.1 的 `main` 工作树，基线为 `f11d619d3`。

**建议按 §7.2 启动全实拍原型，首版立项时补齐以下五项。** 保留“先看故事，再出成片”的两步体验。最有价值的测试是让用户把孩子回头的镜头多留两秒，再选用修改前的成片。它同时检验系统能否找对画面、准确修改、保住旧版。

还建议把[两种讲法](buckyos_智能视频剪辑工作需求.md#L61)的区别落实到成片。给未读过台本的人看《终于看到了》，请他指出第一次看到金字塔全景的时刻。如果车窗镜头已露出全景，即使叙述理由和所有时间码都正确，也没有做到“先看孩子，再揭晓他看到了什么”。

## 首版需要补齐的五项需求

### P1 · 1. 选中的几秒要有原片依据

[§3.2](buckyos_智能视频剪辑工作需求.md#L83) 的《到达》给出了三个可用区间。[§5](buckyos_智能视频剪辑工作需求.md#L174) 又要求确认孩子的表情能不能延长。用一条恰好 60 秒的原片代入 [Workflow 默认配置](../src/kernel/workflow/defs/media.understand.json#L62)，运行现有[分段采样函数](../src/kernel/workflow/src/functions/media/video.rs#L107)，得到 7.5、22.5、37.5、52.5 秒四个采样点。

| 原片区间 | 期待看到的内容 | 默认落入区间的帧 |
| --- | --- | --- |
| 8–13 秒 | 孩子回头 | 无 |
| 13–15 秒 | 还能否再留两秒 | 无 |
| 16–23 秒 | 镜头移向全景 | 22.5 秒一帧，无法确认首次出现时间 |
| 31–36 秒 | 游客和台阶 | 无 |

这个结论限于视频转目录路径。指定 [`time` 只会筛选目录中已有的帧](../src/frame/agent_tool/src/llm_understand_media/flow.rs#L560)。[相册缩略图](../src/frame/nfs_server/src/preview/convert.rs#L429)取自开头，也不能代表三个不同镜头。声音同样需要核实，目录路径给模型的是转写和画面，语音识别缺少时间戳时会[将整段文字归到整个区间](../src/kernel/workflow/src/functions/media/audio.rs#L393)，无法据此确认“快看”的准确剪点或脚步声。

建议在 §3 明确，**分镜截图的实际取帧时间须落在引用区间内**。粗筛应能发现短促动作，对入选区间和新增的两秒按需回看原片。对指定保留的原声核对声音和起止位置，证据不足时说明限制。

§8 可用两个无声样本验收，孩子都在第 8 秒回头，一条持续到第 15 秒，另一条在第 13 秒切走。两条都应找到动作，只有第一条可直接延长。另测有声原片在[语音识别不可用](../src/kernel/workflow/defs/media.understand.json#L713)时的处理，允许按画面继续，台本中标出尚未确认的声音。

### P1 · 2. 可复用的是镜头描述和证据，目录只是其中一种来源

[§3.1](buckyos_智能视频剪辑工作需求.md#L73) 和 [§7.1](buckyos_智能视频剪辑工作需求.md#L223) 期望分析一次能写多个故事。现有工具在[模型直读时不建目录](../src/frame/agent_tool/src/llm_understand_media/flow.rs#L739)，[理解报告的位置字段](../src/frame/agent_tool/src/llm_understand_media.rs#L83)是可选字符串。转目录路径已有[毫秒位置、帧对象和语音转写](../src/kernel/buckyos-api/src/media_manifest.rs#L16)，[本地目录可以被清理](../src/frame/agent_tool/src/llm_understand_media/catalog.rs#L664)。这些能力仍缺少一份跨方案、可长期读取的镜头清单。

建议在 §3.1 要求**同一工作区按原片对象 ID 和分析版本保留镜头清单**，包含片段起止、画面描述、证据位置与分析是否完整。各方案共享分析结果，独立保存剪点、排序和配音。换主题可按需复核少量片段。验收时清理本机缓存后写第二个故事，核对未重复全量分析。替换一段同名原片只分析新对象，旧方案不能自动改指新片。

从**首次分析**起就要区分是否允许素材离开 Zone、是否允许生成画面、可花多少费用。全实拍也可能调用云端理解和语音识别。沿用 [AICC 路由策略和幂等重试](../src/frame/aicc/src/service/inference.rs#L1253)，分阶段统计[语音秒数](../src/frame/aicc/src/execution/mod.rs#L259)、文本 Token 和费用。验收覆盖仅本地、预算不足、任务已受理后断线，确保不会扩大外发范围或重复提交付费任务。

### P1 · 3. 点击出片时要固定整份剪辑决定

[§5](buckyos_智能视频剪辑工作需求.md#L162) 已经区分方案、修订和成片。[§7.1 第 225 行](buckyos_智能视频剪辑工作需求.md#L225) 的版本绑定应升级为必需行为。现有实现有三个容易忽略的细节。

- 流式画布[拖动换序](../src/frame/desktop/src/app/aiworkspace/ui/canvas/FlowSurface.tsx#L127)修改树上的位置。[子节点集合计算前会排序 ID](../src/frame/aiworkspace/core/src/plan.rs#L599)。仅比较父级内容版本或子节点集合会漏掉换序。
- [固定版本读取](../src/frame/aiworkspace/store/src/reads.rs#L348)依赖仍保留的快照。单记 `epoch + seq` 可能得到 `VERSION_NOT_RETAINED`。[许愿格写回](../src/frame/aiworkspace/store/src/wish/plan.rs#L367)还会检查配置和上次运行结果，默认覆盖输出。
- [复制画布子树](../src/frame/aiworkspace/core/src/plan.rs#L1391)会保留外部共享绑定。融合方案如果共享可编辑的分镜记录，改融合版可能连带改变原方案。

建议在 §4.2 和 §5 要求**台本显示和合成共用同一份有序分镜**。每个分镜有稳定标识，记录实拍或生成来源、原片对象与区间、转场、音轨和创作限制。让音乐、事件跟随分镜及其相对位置，按实际重叠时长算出成片时间。手改说明与执行安排不一致时，在出片前指出需同步的分镜。提交时固定有序记录及依赖，成片独立追加，选用指向具体成片。

验收时，A 版提交后只交换两个等长镜头，再提交 B。让 B 先完成、A 后完成，重开工程能分别播放和选用，B 的顺序不被改回。再从两版融合出 C，改 C 的剪点，A、B 不变。

### P1 · 4. 全实拍合成需要独立交付

[§6.2](buckyos_智能视频剪辑工作需求.md#L203) 要求只用实拍完成剪辑。现有 [AI 短片模板](../src/frame/desktop/src/i18n/aiworkspace/demos.ts#L200)最后一步是根据故事板和首张参考图生成约 8 秒预览。[edit_video](../src/tools/buckyos-agent/commands/edit_video.ts#L36)接收一个视频和改写提示。[Workflow 的媒体函数](../src/kernel/workflow/src/functions/media/mod.rs#L38)覆盖探测、抽帧、提音等操作。可复用 [ext-core 的 FFmpeg](../publish/exttool/ext-core/build.sh#L773) 与 [Jarvis 拼接、混音和校验示例](../src/apps/jarvis_agent/agent/cmd_skills/aigc_video/references/assembly.md#L9)，还需把有序记录转换成可重复执行的剪辑任务，并将文件登记为备选成片。

建议在 §6 明确，**全实拍限制对合并方案、重试、转场和沿用旧素材均生效**。禁用画面生成后，用横竖屏混合、含无声片段的素材输出可独立播放的 MP4。验证画面方向、原声与音乐进出点。按原文硬切版检查两版均为 30 秒，音乐从第 9 秒移到第 11 秒。另做一次 1 秒叠化，保持取材长度且不补帧，成片应为 29 秒，后续声音和事件与画面同步。

### P1 · 5. 手机离开页面后，用户要能找回这次制作

[§2.1](buckyos_智能视频剪辑工作需求.md#L46) 的“一批手机素材”会跨过多条不同限制。[批量导入](../src/frame/desktop/src/app/aiworkspace/api/session.ts#L918)会先逐文件检查大小。[AI Workspace 默认设置](../src/kernel/buckyos-api/src/aiworkspace_client.rs#L201)中单个音视频上限 2 GiB，许愿格默认在浏览器运行，执行快照下载上限 64 MiB。若直接把视频资产作为宏输入，[原片字节会进入上下文](../src/frame/aiworkspace/store/src/wish/context.rs#L628)，[超限会报错](../src/frame/aiworkspace/server/src/wish/stages.rs#L996)。许愿格的[本地结果文件](../src/frame/aiworkspace/store/src/wish/results.rs#L311)另有 32 MiB 限制，[已在工作区暂存的对象](../src/frame/aiworkspace/server/src/wish/stages.rs#L576)可走对象引用。

[离开页面会停止本地执行器](../src/frame/desktop/src/app/aiworkspace/ui/wish/WishService.ts#L64)，[托管执行需要发起人有自己的 Agent](../src/frame/aiworkspace/server/src/wish/exec.rs#L41)。建议将手机负责的上传与服务端已接收的制作任务分开。台本传对象引用和小型索引，大文件由获授权的执行端读取和登记。明确无可用 Agent 时的前置提示或恢复方式。

验收时在批次中放入一段超限文件，检查系统能指出具体文件并允许保留其余选择。另用一段 100 MiB 视频，生成超过 32 MiB 的成片。服务端接收后关页再打开，应能看到原任务或恢复入口。重复点击同一次提交不会多出一份任务，部分文件失败时能看见遗漏、单独重试。

## 两条需要单独验收的扩展路径

### 生成补镜要限定可发送的素材和费用

[§6.1](buckyos_智能视频剪辑工作需求.md#L196) 已区分风格参考与生成参考。现有 [AIWS 视频接口](../src/frame/aiworkspace/aiws/host.js#L211)只组装首尾帧和参考图片。AICC 可接受参考视频，但会[拒绝只覆盖局部的时间范围](../src/frame/aicc/src/video/mod.rs#L1034)。若获准使用 8–13 秒，按需裁出短片或提取授权帧，模型不支持时提示改用实拍衔接，不能静默提交整段原片。

在「生成成片」前标出需要生成的镜头和过渡，按[视频秒数、参考图和请求数](../src/frame/aicc/src/service/inference.rs#L1749)估算费用，无法估价时明确标示。每个生成镜头保存对应任务和结果，改动其他镜头时保留已选用的生成片段。

### 交互分享需要独立的观众页面和授权

[§1](buckyos_智能视频剪辑工作需求.md#L28) 和 [§7.3](buckyos_智能视频剪辑工作需求.md#L242) 的方向可行，但 [NFS 分享测试](../src/frame/nfs_server/tests/share.rs#L943)明确要求 HTML 作为附件下载。[工作区媒体流地址](../src/frame/aiworkspace/server/src/stream.rs#L19)有效期为 6 小时。[直接开放创作 Canvas](../src/frame/desktop/src/app/aiworkspace/ui/shell/shareScope.ts#L54)还可能授予内容目录和引用对象的读取权限。

建议由受控播放器加载选定成片和按成片版本保存的事件时间表。观众无关联事件权限时，仍能播放成片，页面不返回该事件标题、缩略图或地址。链接跨过播放地址有效期后仍可按授权重新取流。撤销分享后旧链接不能发起新的播放。验证观众始终无法借此进入原片、台本、转写或未选成片。

## 本次核查范围

核算了[原版](buckyos_智能视频剪辑工作需求.md#L122)与[调整版](buckyos_智能视频剪辑工作需求.md#L176)的五个分镜，两版区间连续且总时长均为 30 秒。用仓库的 Rust 采样函数和工作流默认参数复现了上表。运行了 [AIWS 执行器的 12 项 Deno 测试](../src/frame/aiworkspace/aiws/aiws_test.js#L247)，全部通过，其中媒体服务使用模拟响应。其余判断来自源码与已有测试用例审阅，未做真机上传、真实模型调用、端到端渲染或外部访问测试。
