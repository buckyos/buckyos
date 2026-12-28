# “导入到 AI 工作区”快速入口 TODO（#798 后续）

状态：2026-12-07 立项。同日 owner 在 §6 答复：Q1–Q4、Q7–Q9 按建议；Q5–Q6 改为新增 AI 工作区的通用接手面板（§3.1）。§2 补了实现事实，§3、§4、§5、§7 已按裁决改写。未实施，没有改代码。

源码基线：buckyos `730005c58`，加上 #798 未提交的改动（[#798 TODO](issue-798-content-delivery-entries-todo.md) §8）。

来源：#798 统一了把内容交出去的入口：存到我的文件、下载到本机、复制图片、发送副本。Q1 裁决去掉“复制文件”时，理由之一是“交给其他 BuckyOS App 已经有打开方式里的‘导入到 AI Workspace’”。可这个入口藏得很深，大多数地方根本没有。owner 要求另外提供一个“导入到 AI 工作区”的快速入口，作为新的工作单独立项。

## 1. 问题在哪

- 只有一条路能走到：Files → 双击打开 Preview App → “更多” → “打开方式…” → “导入到 AI Workspace”，要点四下。
- 聊天气泡、HomeStation 卡片，以及从这两处点开的预览，都没有“打开方式…”，所以根本没有这个入口。Files 自己的右键菜单和“打开方式”子菜单里也没有。
- 点了以后只是打开 AI 工作区，顶部提示“要导入 X，请打开要导入到的工作区”，导入到哪个工作区、哪一页，要用户自己去找。
- 用词不一致：中文界面里应用叫“AI 工作区”，入口却写“导入到 AI Workspace”。

## 2. 现状（按 `730005c58` + #798 改动核对）

- **入口**：只在 [OpenWithSheet.tsx](../src/frame/desktop/src/app/content/OpenWithSheet.tsx) 里有（`preview-open-with-import-aiws`）。Preview 只有在 Preview App 和给第三方 App 用的嵌入页里才接了 `onRequestOpenWith`，所以聊天、HomeStation、AIWS 里点开的预览都没有“打开方式…”。Files 的“打开方式”子菜单（`filebrowser/menu/registry.ts`）只列已安装的应用和“选择默认应用…”。
- **能导入的格式**：[externalImport.ts](../src/frame/desktop/src/app/aiworkspace/ui/import/externalImport.ts) 的 `importFormatOf` 从各导入器的 accept 推出来，只有 draw.io、PDF、Office、表格四种。PNG、SVG、XML、TXT 要看字节才知道里面有没有可导入的模型，所以排除在外。图片、Markdown、OPML 和其他文件拖到画布上都能收（图片和普通文件作为文件块，Markdown/OPML 变成脑图），但这里不提供导入。
- **交接**：`externalImports.offer` 在内存里交接，所以只交给同一页面里的 AI 工作区窗口；在新标签页单独打开的 Preview 不显示这一项。自己 Zone 里的文件按引用交（路径或对象 ID），到 AI 工作区里用当前用户的会话读；其他内容先在 Preview 里读成字节再交。等待交接的同时只有一份，后来的会替换前一份。
- **落点**：AI 工作区窗口顶部显示等待条（`aiws-external-import`），提示“要导入 X，请打开要导入到的工作区”或“……请打开要放入的画布或页面”，可以点“不导入了”。画布拿到后和拖放走同一条路（`CanvasView.handleFiles` / `importZone`）：PDF、Office、表格先问“作为文件 / 导入”，draw.io 直接导入。目标只读、在演示中、或者已经有一个导入在问时，等待条显示原因。
- **别人的对象没验证过**：聊天或 HomeStation 收到的文件，来源是对象 ID。AI 工作区按引用读时走 Preview 解析器（`zoneItems.ts` 的 `readObject`）。#798 §8.3 实测 Files 读这类引用失败；AI 工作区这条路没有实测。按现状它本来也走不到（那两处没有“打开方式…”），一旦加了快速入口就会碰到。
- **AI 工作区窗口**：Desktop 里的 AI 工作区窗口是单实例（`window.instance: single`），在窗口里直接打开工作区（`AIWorkspaceAppPanel.open`）；离开当前工作区时先做离开检查（`confirmLeave`，有没保存的内容才问）。首页卡片的“在新标签页打开”去的是工作区自己的源 `aiws-<label>.<zone>`（`launch.ts`、`links.ts`），是另一个页面、另一个源，内存交接到不了。
- **画布**：已打开的工作区里有画布选择器 [SurfacePicker.tsx](../src/frame/desktop/src/app/aiworkspace/ui/surfaces/SurfacePicker.tsx)，有文件夹树、搜索、最近的画布和“新画布”，但它依赖已打开的工作区（`useStore`）。每个人上次看的画布记在用户状态 `surface:active` 里（`ws.get_user_state`）。不打开工作区时，`doc.outline` 能读到画布树（没有实测）。
- **在场信息**：presence 按人汇总，一个人的所有窗口和设备合成一条。它只能说明“我在别处开着这个工作区的某张画布”，分不出是哪个窗口，也没有办法把内容交给那个窗口。
- **手机 Shell**：“发送到其他 BuckyOS 应用…”可以把选中的内容交给已打开的窗口，AI 工作区的画布是目标之一。前提是 AI 工作区已经打开并停在画布上，所以它不算快速入口。

## 3. 规则（owner 2026-12-07 已定）

沿用 #798 §3 的原则：按“去哪里、对方拿到什么”命名；同一个对象在气泡、卡片、预览里能做的事一致；不出现“引用”“Zone”。

| 项 | 规则 |
| --- | --- |
| 名称 | 导入到 AI 工作区… / Import to AI Workspace… |
| 位置 | 归入“保存”组，紧跟“存到我的文件…”；没有 A 的地方（Files 里自己的文件）排在这一组的第一位 |
| 出现条件 | AI 工作区已安装，当前用户不是受限身份（能写入工作区或能新建工作区），选中的是文件（不含文件夹）。格式不限。在新标签页单独打开的 Preview 里，只对自己 Zone 里的文件显示（§3.2） |
| 点了以后 | 弹出接手面板（§3.1）：先选工作区，再选画布，然后跳到这张画布、打开导入向导 |
| 导入方式 | 和拖到画布上相同：draw.io 直接导入；PDF、Office、表格先问“作为文件 / 导入”；Markdown、OPML 变成脑图；图片和其他文件作为文件块 |
| 别人的对象 | 在来源宿主里先读成字节再交接，和“下载到本机”同一条路；交接后成为工作区自己的资源，不在“我的文件”里多留一份 |
| 手机 | 也显示；接手面板是底部面板，AI 工作区全屏打开 |
| 失败 | 读不到、目标不可写等原因就地说明，不弹角落 toast |

### 3.1 接手面板

接手面板是 AI 工作区提供的通用面板，不只给这个入口用。凡是把内容交给 AI 工作区、又没有指定落点的地方都用它：本 TODO 的各个入口；手机 Shell 的“发送到其他 BuckyOS 应用…”选了 AI 工作区、但它没停在画布上的时候；AI 工作区窗口收到没有目标的交接的时候（代替现在的等待条）。

- **第一步，选工作区**：最近打开过的排在前面，可以搜索，也可以展开全部；只列自己能写入的工作区。另有“新建工作区”，标题默认用文件名，多个文件时用第一个文件的名字。
- **第二步，选画布**：像在文件夹里选文件。显示这个工作区的画布文件夹树，默认选中自己上次打开的那张（`surface:active`），可以搜索。只读的画布和读不了的文件夹不能选，并说明原因。另有“新画布”，建在当前所在的文件夹里。工作区里一张画布也没有时，直接新建一张。
- **选好以后**：跳到目标画布，打开导入向导。要用户做选择的格式（PDF、Office、表格）在画布上弹出现有的选择对话框；不需要选择的直接放到画布可见区域的中间，多个文件依次错开。
- **在哪里弹出**：在来源处弹出，盖在 Preview、Files、聊天之上，选完才切到 AI 工作区，选的过程中不离开原来的地方。取消后什么也不读、不交接。
- **读什么**：面板只读工作区列表和画布树，不打开工作区，也不读要导入的文件。

### 3.2 窗口复用（尽力而为）

- **Desktop 的 AI 工作区窗口**（单实例）：
  - 正开着目标工作区：就在这个窗口里切到目标画布，不重新打开。
  - 开着别的工作区：先做现有的离开检查，再在这个窗口里打开目标工作区。
  - 还没打开：打开窗口，直接进入目标工作区和画布。
- **不复用的**：在工作区自己的源上打开的标签页（“在新标签页打开”）、别的设备。从 Desktop 页面认不出它们（§5），这一期不复用，内容进 Desktop 的 AI 工作区窗口。要复用就得新加一条跨源的交接通道，按“机制越少越好”先不加。
- **在新标签页单独打开的 Preview**（Q8）：这时没有 Desktop 窗口可用。对自己 Zone 里的文件，打开工作区页面（`/<工作区>/<画布>?id=…`），用启动参数带上文件的路径或对象 ID。这个页面以前打开过同一工作区的标签页，尽量用具名窗口复用它。其他内容不显示这一项。

## 4. 各处要改的

- [x] **T1 共用实现**：把 `OpenWithSheet.importToWorkspace` 抽到共用模块（例如 `components/aiwsImport.ts`），统一处理“能不能导入、怎么交接、交给谁”，返回不能导入的原因。格式不再按导入器过滤，`importFormatOf` 只用于决定落到画布时走哪个导入器。
- [x] **T2 接手面板**：按 §3.1 新做一个组件，放在 AI 工作区里（例如 `app/aiworkspace/ui/handover/`），由入口按需加载。
  - 数据：工作区列表来自 `ws.list` 和首页的“最近”；画布树用 `doc.outline`；默认画布读 `surface:active`。
  - 显示：行和图标尽量复用 SurfacePicker，但不依赖已打开的工作区。
  - 功能：新建工作区、新画布。
  - 手机上是底部面板。
- [x] **T3 定向交接与窗口复用**：
  - `externalImports.offer` 带上目标 `{ workspaceId, surfaceId }`（新建的工作区或画布先建好再交接）。
  - AI 工作区窗口按 §3.2 复用；打开后切到目标画布（`LaunchTarget.surfaceId`），由这张画布接手并打开导入向导。
  - 现在的等待条只留给没有目标的交接，改为显示接手面板。
- [x] **T4 入口**：在这些地方加入口（Q2）：
  - Preview 的“更多”（所有宿主，不只 Preview App）；
  - Files 右键菜单和工具栏；
  - 聊天气泡、HomeStation 文件卡片、Agent 面板的交付物（放在它们的“更多”里，不另加按钮）；
  - Preview 里打开的压缩包成员。

  打开方式面板里原有的那一项改用 T1，措辞同步。
- [x] **T5 别人的对象**：按 Q7，在来源宿主里读成字节再交接；超过上限（§5）时提示先“存到我的文件…”。在真实 Zone 上验证聊天和 HomeStation 收到的文件。
- [x] **T6 多选**：Files 多选的文件一次导入，接手面板只弹一次（画布现在已经能一次收多个文件，作为多个文件块插入）。
- [x] **T7 新标签页里的 Preview**：按 §3.2 第三条做。先核实工作区源上的页面能否用自己的会话读 Zone 文件（§5）；读不了就不显示这一项。
- [x] **T8 i18n**：9 种语言同步。中文里的“AI Workspace”统一成“AI 工作区”，包括打开方式面板的 `previewApp.openWith.importAiws*`，以及其他还写英文名的地方。
- [x] **T9 测试**：
  - 更新 `tests/aiworkspace/preview-import.spec.ts`。
  - 新增用例：
    - 接手面板：选工作区、选画布、新建、只读画布不能选、取消；
    - 窗口复用：同一工作区只切画布、换工作区时先做离开检查、窗口还没打开；
    - Files、聊天、HomeStation 三个入口；
    - 手机宽度。
  - 真实 Zone DV 加到 `tests/dv/content-delivery.spec.ts`，或另开一份。

## 5. 技术约束

- **内存交接只在同一页面里有效。** 字节不能跨标签页交；跨标签页只能交 Zone 引用，靠 AI 工作区的启动参数（现在已经有 `new_from_template` 这类启动请求）。
- **工作区自己的源。** 工作区页面在 `aiws-<label>.<zone>` 上，和 Desktop 不同源：内存交接、BroadcastChannel、Web Locks 都过不去；presence 按人汇总，也分不出窗口。所以 §3.2 只复用 Desktop 窗口。
- **跨源读 Zone 文件没有核实。** Q8 的做法要工作区页面用自己的会话读 Zone 文件（路径或对象 ID）。这一点没有核实过；读不了的话，Q8 退回为不显示。
- **不打开工作区读画布树。** 要先核实两件事：`doc.outline` 能否在不打开工作区会话时调用；几百张画布的工作区读一次要多久。SurfacePicker 依赖已打开的工作区，不能直接拿来用。
- **别人的对象不能只靠引用。** 引用本身不带读权限（#798 §8.3）；要么在来源宿主里先读成字节（和“下载到本机”一样），要么像 A 那样先由来源服务授权。
- **字节交接有大小问题。** 按字节交的文件整份放在内存里，再上传成工作区资源；需要定一个上限，超出时提示改用“存到我的文件…”后再从 Files 导入。可以先沿用 #798 “发送副本…”的 200 MB。
- **只能有一份等待中的导入。** 定向交接后等待的时间很短，但仍要处理“上一个还在问 PDF 作为文件还是页面”时又来了一个的情况（现在是在等待条上显示原因）。

## 6. owner 裁决（2026-12-07）

- **Q1 名称**：建议“导入到 AI 工作区…”/“Import to AI Workspace…”。备选：“放进 AI 工作区…”“在 AI 工作区中使用…”。
> 按你的建议
- **Q2 出现在哪些地方**：建议 §4 T4 列的全部地方：Preview 的“更多”、Files 右键菜单、聊天气泡、HomeStation 文件卡片、Agent 交付物、压缩包成员。卡片和气泡上不另加按钮，放在它们的“更多”里。
> 按你的建议
- **Q3 菜单里的位置**：建议放进“保存”组，紧跟“存到我的文件…”（§3）。备选：放在“打开方式…”旁边。
> 按你的建议
- **Q4 格式范围**：
  - 建议：所有文件都显示（不含文件夹）。用户想的是“把它放进工作区”。draw.io、PDF、Office、表格照旧走导入器；Markdown、OPML 变成脑图；图片和其他文件作为文件块插入。
  - 备选：保持现状，只显示导入器支持的四类格式。
> 按你的建议

- **Q5 导入到哪一页**：
  - 建议：选工作区后，放到该工作区上次打开的画布或页面；工作区里没有可以放的页面时，新建一张画布。
  - 备选：保持等待条，进了工作区再让用户自己选页面。
- **Q6 选择面板里有什么**：建议列最近 5 个自己能编辑的工作区，加“新建工作区”，并提供“全部工作区…”。备选：只列“当前打开的工作区”和“新建工作区”。

> Q5-Q6 这里要新增一个aiws的通用接手面板，可以简单的选工作区，选画布（类似文件夹里选文件），随后跳到目标画布打开import向导（有的格式的导入是需要用户做选择的）。如果这个画布已经在可识别的窗口中打开，要尽力复用

（已据此改写 §3.1、§3.2、T2、T3。）

- **Q7 别人的对象（聊天、HomeStation 收到的）**：
  - 建议：在来源宿主里先读成字节再交接，和“下载到本机”同一条路；交接后成为工作区自己的资源，不在“我的文件”里多留一份。
  - 备选：先“存到我的文件…”，再按引用导入。
> 按你的建议
- **Q8 新标签页里单独打开的 Preview**：建议对自己 Zone 里的文件，用启动参数按引用交给 AI 工作区（新开或复用 AI 工作区标签页）；其他内容在这种窗口里不显示这一项。备选：这种窗口一律不显示。
> 按你的建议
- **Q9 手机**：建议手机上也显示，选择面板改为底部面板，AI 工作区全屏打开。
> 按你的建议

按裁决补的细节，请过目：

1. 接手面板里保留“新建工作区”和“新画布”；新工作区的标题默认用文件名。
2. 面板在来源处弹出，选好才切到 AI 工作区。
3. 不需要选择的格式直接放在画布可见区域的中间。
4. 工作区自己的源上的标签页、别的设备不复用，内容进 Desktop 的 AI 工作区窗口（§3.2）。
5. 等待条只留给没有目标的交接，改为显示接手面板。

## 7. 验收

- 从 Files、聊天、HomeStation、Preview（包括聊天和 HomeStation 里点开的大图）、Agent 交付物、压缩包成员，都能一步打开接手面板。
- 接手面板：
  - 选了工作区后，默认选中上次打开的画布；能在文件夹里选别的画布，能新建画布、新建工作区。
  - 只列能写入的工作区；只读画布和读不了的文件夹不能选，并说明原因。
  - 取消后什么也不发生。
- 选好后，AI 工作区窗口停在目标画布上。PDF、Office、表格弹出现有的选择，选“导入”后结果和拖放一致；其他格式直接出现在画布上。
- 窗口复用：AI 工作区窗口开着同一个工作区时不重开，只切画布；开着别的工作区、又有没保存的内容时，先问再切。
- 真实 Zone：自己的文件、聊天收到的文件、HomeStation 里别人的文件，导入后的工作区资源和原文件 sha256 一致。
- 新标签页里单独打开的 Preview：自己的文件能导入到工作区页面的目标画布；其他内容不显示这一项。
- 手机宽度：入口和接手面板都能用；AI 工作区全屏打开。
- 名称在各处一致，9 种语言的 i18n 检查通过；中文里不再出现“导入到 AI Workspace”。

## 8. 实施记录（2026-12-07）

T1–T9 已实施，未提交、未部署。e2e 和真实 Zone DV 都过了；DV 用本地构建替换静态资源，后端是本机 Zone。

**落点**（都在 `src/frame/desktop/src/` 下）

- 共用请求：`components/aiwsImport.ts` 判断能不能显示、走哪条路（Desktop 窗口 `window` 或单独页面 `page`），定 200 MB 上限，提供读字节的辅助函数。聊天附件的条目在 `components/conversation/media/aiwsImport.ts`。
- 面板宿主：`components/AiwsImportHost.tsx`，挂在 Desktop（`desktop/DesktopRoute.tsx`）和单独页面（`app/standalone/StandalonePage.tsx`）上。用到时才加载 AI 工作区的代码。
- 接手面板：`app/aiworkspace/ui/handover/`。
  - `HandoverPanel.tsx`：面板本身，来源处和 AI 工作区窗口共用。
  - `data.ts`：读工作区列表和画布树。不打开工作区，直接调 `ws.list` 和 `doc.outline`。
  - `SourceHandover.tsx`：来源处读字节、新建工作区、交接。
  - `pageImport.ts`：单独标签页走的 `?import=`。
  - `windowTarget.ts`：AI 工作区窗口作为“发送到”的目标。
- 定向交接：
  - `ui/import/externalImport.ts`：目标、`retarget`、`windowWorkspace`。
  - `ui/shell/WorkspaceShell.tsx`：先建好新画布再切过去。
  - `AIWorkspaceAppPanel.tsx`：按 §3.2 复用窗口；没有目标时显示面板。
  - `ui/canvas/CanvasView.tsx`：由画布接手，放在可见区域中间，多个文件错开 24 px。
  - `standalone/StandalonePage.tsx`：读 `?import=`。
  - `ui/surfaces/tree.ts`：读取函数改成只要 outline，面板不打开工作区也能用。
- 入口：
  - Preview 的“更多”（`ContentPreview.tsx`）：所有宿主都有，压缩包成员也走这里。
  - 打开方式面板（`app/content/OpenWithSheet.tsx`）。
  - Files 的右键菜单和工具栏“更多”（`filebrowser/menu/*`、`FileBrowserView.tsx`）。
  - 聊天气泡的“更多”（`history/renderers.tsx`）。
  - HomeStation 卡片菜单（`homestation/card/itemMenuItems.tsx`、`media.ts`）。
  - Agent 交付物（`messagehub/agentpanel/AgentSessionPanel.tsx`）。
- i18n：
  - 新增 `delivery.importAiws`，以及 `i18n/aiworkspace/handover.ts` 和它的 8 个 locale。
  - 去掉旧的 `previewApp.openWith.import*` 和 `core.app.import.openWorkspace` / `openPage`。
  - 中文和繁中里的 “AI Workspace” 改成 “AI 工作区” / “AI 工作區”。

**验证**

- `tsc` 通过。eslint 只剩改动前就有的 `DesktopRoute.tsx` `preserve-manual-memoization`。
- i18n 检查（`deno test --allow-read --allow-env tests/datamodel/aiworkspace-i18n.test.ts`）：新键 9 种语言齐全。剩下 3 项失败在改动前就有：拼接键、99 个未用键、后端中文。
- e2e `tests/aiworkspace/preview-import.spec.ts` 7/7，用真后端：
  - PV-01：PDF 弹出选择。
  - PV-02：Markdown 变成脑图；DOCX 按 DOCX 交。
  - HO-01：取消、只读画布不能选、新画布、新工作区。
  - HO-02：换工作区；窗口关了以后重新打开。
  - HO-03：Files 多选。
  - HO-04：聊天附件。
  - HO-05：手机宽度下是底部面板。
- 相关 e2e 全过：Preview、打开方式、Files、聊天、HomeStation、交付物，以及 AI 工作区的剪贴板、PDF/Office/表格导入、脑图、画布、i18n 等。`messagehub-agent-panel` 有一条在并行时偶发失败，单跑 3/3 通过，与本改动无关。另有两条在未改动的 HEAD 上同样失败（用单独的 worktree 核对过）：
  - `basics.spec` 的 (b)：`getByLabel('任务 task-41')` 匹配到 3 个元素。
  - `home.spec` 的 §15-30：手机上标题行的分类栏盖住了新建对话框的关闭按钮。
- 真实 Zone DV `tests/dv/aiws-import.spec.ts` 4/4，本机 test.buckyos.io（ver0 之前的后端），没有部署：
  - Files 选两个文件，新建工作区（标题默认取文件名）：两个文件 sha256 都一致。
  - 聊天附件、HomeStation 帖子里的文件按字节读后导入：sha256 一致。
  - **T7 已核实，这一项保留。** 单独标签页里的 Preview 打开工作区页面（`aiws-<id>.<zone>`，经 `/sso_callback` 登录）。页面用自己的会话读 Zone 路径，导入后 sha256 一致，`?import=` 已从地址里去掉。

**和文档不一致的地方，请过目**

1. **只能写部分画布的工作区不在列表里。** `ws.list` 只给根节点的能力，面板用根能力判断能不能写入（structure、append、update 有一个就算）。别人共享过来、只开了某张画布写权限的工作区因此不会列出。要列出它们，得逐个读 outline，或者让 `ws.list` 带上“有没有能写的画布”。
2. **别人的对象只验证了读取路径。** DV 里的聊天附件和 HomeStation 帖子是自己发的。别人的对象走同一条路（按对象 ID 在来源宿主读字节），但没有在真实 Zone 上用第二个用户验证。Agent 交付物和压缩包成员只接好了代码，没有 e2e 或 DV。
3. **单独打开的 MessageHub、HomeStation 页面也按 Q8 处理。** 这类页面只能交 Zone 引用，所以里面的聊天附件和帖子文件不显示这一项，只有在 Desktop 窗口里才有。
4. **新打开的标签页保留 opener。** 两个页面都属于本 Zone。标签页按名字 `aiws-<workspace id>` 复用；第二次导入是否真的落到同一个标签页，没有在 DV 里验证。
5. **画布树的读取耗时没有测。** DV 证实不打开工作区也能调用 `doc.outline`，但工作区有几百张画布时读一次要多久，没有测。
6. **多个文件错开 24 px，和拖放一样。** 文件块较大时会叠在一起，DV 截图里 txt 压在了图片上。

**DV 跑法**

```bash
cd src/frame/desktop
npx vite build --outDir <tmp>/dist --emptyOutDir
BUCKYOS_UI_DV_BASE_URL=https://test.buckyos.io BUCKYOS_DV_HOME=/opt/buckyos/data/home/devtest \
BUCKYOS_DV_LOCAL_DIST=<tmp>/dist pnpm exec playwright test --config=playwright.dv.config.ts tests/dv/aiws-import.spec.ts
```

两点要注意：

- 工作区的源有自己的入口（`aiws.html`，加载 `assets/aiws-*.js`），换静态资源时要一起换。
- 重定向要改成页面脚本跳转，否则 `/sso_callback` 之后加载的是已部署的版本。
