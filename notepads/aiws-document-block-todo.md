# AIWS 文档 Block 与 RichText 编辑体验 TODO

2026-12-29 · 已实施，V1 的手工验证未做，见 §9。审查基线为本地 `buckyos@8e255a8ea` 工作树和 `buckyos-websdk@102b9b2`。本文记录现状、复现方法和建议改法。§9 是实施记录。

**建议先修三项有正文损失或错序风险的问题。** Markdown 连续输入会覆盖同段已提交的文字（R1），移动后的段落可能收不到迟到的增量（R2），两端都用可视编辑时也复现了光标落后和输入错序（R13）。后两种情形中，副本和服务端可以完全一致。验收要逐字对照输入和最终正文。

## 1. 希望用户能做什么

在 Team Trip 的某日行程里，有人发了条「车站出来怎么去酒店」的便签。组织者想把讨论整理成路线说明，写两段话，粘一张出口截图，接着写雨天路线。同行者从当日行程打开说明，改掉一句过时的指引，关掉后仍看着刚才的地图。准备 30 篇这样的攻略，**工作区新增 30 份可编辑文档，画布数量增加 0，画布选择器和最近画布都不变**。

| 用户要做的事 | 首选入口 | 内容归属 |
| --- | --- | --- |
| 留言、征求意见、投票 | 便签 | 原讨论、作者、回复、投票共同保留 |
| 写一篇有顺序的图文，整篇选中、复制、批注或让 Agent 改一段 | 文档 | 一份 `buckyos.richtext` 数据，可有多个展示它的 Block |
| 独立安排地图、表格、工具栏、筛选器和多份文档 | 画布 | 多个可独立布局和操作的对象 |

**建议把现有「富文本」入口升级为「文档」，搜索「富文本」「RichText」仍能找到。** 沿用 `view.type=richtext`、`buckyos.richtext`、ProseMirror 和 Loro。正文中的段落、插图有各自的 `block_id`，在画布上仍是一个 Cell。展开、收起只改变用户视图。旧富文本继续按原排版显示，不批量转卡片，不自动改名或迁移既有流式画布。

实施清单分为 §3 保存与协作、§4 编辑体验、§5 文档视图、§6 插图、§7 存量页面与导航。§8 列出交付顺序与回归入口。维护一篇文档不需要创建隐藏画布。

## 2. 现状和复现记录

**浏览器实测**使用本机 Chromium、Vite、已有调试版 AIWS 和 NFS 独立服务、临时存储和测试身份。流式页复用 [项目样例](../src/frame/aiworkspace/fixtures/project-workspace/commits.json#L405) 的 `cell-notes`，数据源为 `notes`。自由画布另建最小文本块。用 `doc.read` 回读正文，必要时比对两个浏览器上下文。菜单用浏览器选区和真实点击，字号直接向后端写配置，图片用浏览器剪贴板和 Ctrl+V。复现脚本在临时目录中，尚未加入回归套件。

**隔离实测**分别使用本地 Rust 内核、项目的 ProseMirror 与 WASM，或实际协作代码和 Loro 加模拟会话。后者用于控制回执和断线顺序。代码路径用于说明原因，尚未复现的交互另列为待测项。本次未跑真实 Zone、真机、完整 CI 或升级演练。

### 2.1 两处会让已输入的文字消失

**R1 · 浏览器实测 · Markdown 可覆盖同段另一端已经保存的字。**

1. Alice 和 Bob 分别打开同一篇正文，先给 Bob 授予读取和更新权。Alice 切到 Markdown，在末段 `n-end` 末尾持续输入，按键间隔约 70 ms。Bob 用可视编辑在同段开头插入 `BOB-` 后停笔。
2. 保持 Alice 输入，等她的后台编辑器和服务端正文都出现 `BOB-`。此时源码框还是旧段落加本地后缀。Alice 再输入一个字并停笔。
3. 本次回读结果为原句加 Alice 的后缀。`BOB-` 从服务端和两端界面消失，待处理计数为 0。两人修改的位置没有重叠。

[源码编辑器](../src/frame/desktop/src/app/aiworkspace/richtext/EditorMenus.tsx#L196) 在最后一次输入后等 350 ms 再转换。有本地输入时，[收到远端变更](../src/frame/desktop/src/app/aiworkspace/richtext/EditorMenus.tsx#L236) 只置标志。随后 [applyEdit](../src/frame/desktop/src/app/aiworkspace/richtext/markdownSource.ts#L232) 用旧源码算新节点，在最新文档里按首尾 ID 找到整个范围并替换，最后才重算源码。即使两端最终正文一致，原来已经可见的内容也可能被这一笔替掉。隔离实测还复现了跨两段编辑时，另一端插在中间的新段被一并删除。[现有 FP05](../src/frame/desktop/tests/aiworkspace/flow.spec.ts#L296) 先等一端保存，再由另一端改不同段，跳过了这个窗口。

**R2 · Rust 内核实测 · 模拟 Agent 调整段落顺序，人的迟到更新被接受但正文不可见。**

在 [richtext_delta 的 World](../src/frame/aiworkspace/core/tests/richtext_delta.rs#L38) 中建 `a=甲、b=乙`。从同一基线分出编辑副本，在 a 的 LoroText 末尾加半句话，暂缓发送增量。服务端先执行下表操作，再提交同一 lineage 的 `richtext.apply_update`，检查 planner 和重放后的副本。

| 先提交的操作 | 后到的增量 | 后到的半句话 |
| --- | --- | --- |
| 不改，或按正确 hash 替换 b | 接受 | 保留 |
| 按正确 struct_rev 把 a 移到 b 后面 | 接受 | 不可见 |
| 按正确 hash 替换 a | 接受 | 不可见 |

[Move 和 Replace](../src/frame/aiworkspace/core/src/richtext.rs#L775) 删除再建 Loro 容器。相同的段落 ID 仍能被找到，但晚到的更新落在旧文本容器里。[apply_update](../src/frame/aiworkspace/core/src/plan_richtext.rs#L168) 校验 lineage、依赖和结果合法性。仅验证服务端与副本相等会漏掉这两例。移动应保留人的修改。替换与删除可能确有冲突，应让人看见并可取回原稿。普通重复投递也可能不改变正文，不能把所有无变化的更新判为冲突。

### 2.2 保存、恢复与撤销

| 编号和证据 | 可复现的结果 | 原因和入口 |
| --- | --- | --- |
| R3 · 隔离实测 | 直连可视编辑输入后触发 `pagehide` 和关闭，连续返回 `unknown`，三次尝试结束仍无可恢复草稿。返回 `LOCK_HELD` 时一次后停。相同的 Markdown 场景留下了一份草稿 | [pagehide](../src/frame/desktop/src/app/aiworkspace/richtext/collab.ts#L100) 和 [close](../src/frame/desktop/src/app/aiworkspace/richtext/collab.ts#L388) 最后保留的是未送达的源码。[卸载](../src/frame/desktop/src/app/aiworkspace/richtext/RichTextEditor.tsx#L341) 又会清掉 `editorJson`。若此后才收到权限拒绝，[回退快照](../src/frame/desktop/src/app/aiworkspace/richtext/collab.ts#L336) 用 Loro 结构，现有[草稿文本预览](../src/frame/desktop/src/app/aiworkspace/richtext/drafts.ts#L45) 读取的是 ProseMirror 结构 |
| R4 · 隔离实测 | 离线副本先回 `saved_locally`，随后报冲突。阻塞重新读取基线，在此期间继续写，再放行。新字既没出现在重建的文档里，也没进两份草稿 | [拒绝处理](../src/frame/desktop/src/app/aiworkspace/richtext/collab.ts#L179) 在异步重建前只取一次快照，[替换工作文档](../src/frame/desktop/src/app/aiworkspace/richtext/collab.ts#L354) 前没接回这段时间的新输入 |
| R5 · 隔离实测 | 同一数据源开两个编辑器，甲送出后乙继续输入，甲的回执把全局状态改成已提交，乙仍有未提交的字。另一例中请求结果未知，经变更流收到自己的增量并再次 flush 后，协作层已无待发内容，全局仍显示未保存 | 每个实例有独立 [editorId](../src/frame/desktop/src/app/aiworkspace/richtext/collab.ts#L37)，全局 [editId](../src/frame/desktop/src/app/aiworkspace/richtext/collab.ts#L120) 只按数据源区分。[无增量分支](../src/frame/desktop/src/app/aiworkspace/richtext/collab.ts#L237) 和收到回执的分支更新了不同的状态 |
| R6 · 浏览器实测 | 自由画布双击正文，输入 XYZ 并等服务端保存。点画布空白后撤销按钮变灰，再次双击按 Ctrl+Z，正文仍含 XYZ。对照组保持编辑器挂载可以撤回 | [编辑器销毁](../src/frame/desktop/src/app/aiworkspace/richtext/RichTextEditor.tsx#L341) 注销 UndoManager，[UndoCoordinator](../src/frame/desktop/src/app/aiworkspace/state/undo.ts#L108) 同时过滤掉该实例的撤销和重做条目。单按 Esc 在此次自由画布测试中没有卸载编辑器 |

已有离开检查、锁恢复、离线待提交记录和拒绝草稿仍有价值。R3–R5 指向上述具体时序，普通保存、离线已持久化、编辑器仍在时的拒绝要分别保留为对照。

### 2.3 常用操作为什么不顺手

| 编号和证据 | 操作与现象 | 根因 |
| --- | --- | --- |
| R7 · 浏览器实测 | 选中正文，点格式气泡里的段落类型或链接。800 ms 后气泡和子面板都已消失，来不及选择 | [气泡依赖正文焦点](../src/frame/desktop/src/app/aiworkspace/richtext/RichTextEditor.tsx#L642)。[菜单](../src/frame/desktop/src/app/aiworkspace/ui/canvas/tools.tsx#L54) 和[搜索框](../src/frame/desktop/src/app/aiworkspace/richtext/RichTextEditor.tsx#L692) 接管焦点后连自己一起被卸载 |
| R8 · 浏览器实测 | 新起一行输入 `- item`，按 Ctrl+Alt+2，抛出 `TransformError: Invalid content for node list_item`。隔离测试中表格单元格改标题也抛错 | [setBlock](../src/frame/desktop/src/app/aiworkspace/richtext/RichTextEditor.tsx#L98) 直接改节点类型，没检查[父节点约束](../src/frame/aiworkspace/schemas/richtext.basic.v1.json#L20)。快捷键、菜单和斜杠共用此逻辑。[斜杠菜单](../src/frame/desktop/src/app/aiworkspace/richtext/RichTextEditor.tsx#L610) 还先删了命令再尝试执行 |
| R9 · 浏览器实测 | 在末段选中偏移 2 到 5 的三个字，Ctrl+/ 往返一次，选区消失，光标跳到段尾偏移 14。源码里 Shift+Tab 插入了制表符，焦点未离开 | [进入](../src/frame/desktop/src/app/aiworkspace/richtext/EditorMenus.tsx#L159) 只传一个块 ID，[返回](../src/frame/desktop/src/app/aiworkspace/richtext/RichTextEditor.tsx#L541) 只找段尾。[映射](../src/frame/desktop/src/app/aiworkspace/richtext/markdownSource.ts#L321) 只按顶层分段，下一段开头还会算进上一段。[Tab 分支](../src/frame/desktop/src/app/aiworkspace/richtext/EditorMenus.tsx#L272) 没区分 Shift |
| R10 · 浏览器实测 | 同一正文分别设 `text_size=s/xl`，配置和 DOM 属性均变化。浏览器计算的字号在流式页均为 15 px，在自由画布静态和编辑态均为 13 px | [渲染器](../src/frame/desktop/src/app/aiworkspace/ui/blocks/builtin.tsx#L152) 写外层 `data-text-size`，[CSS](../src/frame/desktop/src/app/aiworkspace/aiworkspace.css#L653) 找内层 `.aiws-richtext[data-size]` |
| R11 · 浏览器实测 | 在字间 Ctrl+V 粘 PNG，浏览器收到 1 个文件，工作区序号保持 6，正文不变，没有提示。粘贴含 `intro<img …>outro` 的 HTML，回读只有 `introoutro` | [可视编辑器](../src/frame/desktop/src/app/aiworkspace/richtext/RichTextEditor.tsx#L306) 自定义了纯文本转换，[节点解析](../src/frame/desktop/src/app/aiworkspace/richtext/schema.ts#L105) 可认已有嵌入，缺少图片节点、文件粘贴和 HTML 图片接入 |
| R12 · 浏览器和隔离实测 | 三层列表末层有两个兄弟项，末项按 Tab。ProseMirror 能下沉且 `doc.check()` 通过，WASM 返回 `LIMIT_EXCEEDED`。浏览器先显示第四层，提交后回到三层，多出一份拒绝草稿。二层升三层通过 | [Tab](../src/frame/desktop/src/app/aiworkspace/richtext/RichTextEditor.tsx#L261) 只看列表命令能否执行。[内核](../src/frame/aiworkspace/core/src/richtext.rs#L402) 按整棵树的节点计算深度，列表和列表项各占一层，正文和文本也占层数 |

### 2.4 两端都用可视编辑时也要检查输入顺序

**R13 · 浏览器实测 · 远端在段首插字，本端光标落后。** 两个独立浏览器上下文分别以 Alice、Bob 打开样例。Alice 在末段按 End 后连续输入编号，间隔约 85 ms。Bob 在同段按 Home 后插入 3 个 ASCII 字符。等 Alice 的段首出现这 3 个字符，读浏览器选区，再接着输入最后一个编号和感叹号。单人对照输入顺序正确。三轮双人测试都出现了偏移。

| Alice 按键顺序 | 远端更新后、下一键前的光标偏移 / 文本长度 | 最终正文后缀，两端和服务端一致 |
| --- | --- | --- |
| `b1-012345678!` | 46 / 49 | `b1-012348!567` |
| `b2-0123456789ABCDEFGH!` | 71 / 74 | `b2-0123456789ABCDH!EFG` |
| `b3-012345!` | 84 / 87 | `b3-015!234` |

三次都落后 3 个位置。优先排查[远端增量导入](../src/frame/desktop/src/app/aiworkspace/richtext/collab.ts#L215)与 [LoroSyncPlugin 接入](../src/frame/desktop/src/app/aiworkspace/richtext/RichTextEditor.tsx#L219)之间的选区恢复路径。当前安装的 `loro-prosemirror@0.4.4` 在 `src/sync-plugin.ts` 的 `updateNodeOnLoroEvent` 中用已有选区求游标、替换文档，再异步恢复选区。具体哪一步丢失偏移还要分段验证。回归必须断言用户按键顺序和每次落点。只看是否最终收敛会把三次都判为通过。

### 2.5 图文混排和长文的现有边界

- **插图位置。** [插入已有对象](../src/frame/desktop/src/app/aiworkspace/richtext/RichTextEditor.tsx#L118) 用 `$from.after(1)` 在当前顶层节点后嵌入一个 Cell。[流式页斜杠菜单](../src/frame/desktop/src/app/aiworkspace/richtext/RichTextEditor.tsx#L632) 的「图片」走 `flow.insertAfter`，在整篇正文之后创建同级 Block。两者都无法在「甲｜乙」之间直接粘贴新图并接着写。
- **数据归属。** [共享 schema](../src/frame/aiworkspace/schemas/richtext.basic.v1.json#L46) 与[引用校验](../src/frame/aiworkspace/core/src/plan_richtext.rs#L38) 限定 `object_embed` 指向 `buckyos.cell`。[树规则](../src/frame/aiworkspace/core/src/plan.rs#L1805) 不允许普通文档 Cell、富文本数据或数据文件夹挂一个图片 Cell。把图片包装成画布对象，会额外引入位置、父级、删除和复制问题。
- **同一内容有多个宿主。** [自由画布](../src/frame/desktop/src/app/aiworkspace/ui/canvas/render/RenderHost.tsx#L1628) 按缩放在占位、简化和正文之间切换，[简化视图](../src/frame/desktop/src/app/aiworkspace/ui/blocks/builtin.tsx#L174) 读正文后取第一段能找到的文本。流式页编辑态[直接挂编辑器](../src/frame/desktop/src/app/aiworkspace/ui/canvas/FlowSurface.tsx#L450)。[手机展开](../src/frame/desktop/src/app/aiworkspace/ui/phone/ExpandView.tsx#L58)和[数据页](../src/frame/desktop/src/app/aiworkspace/ui/datamode/editors.tsx#L94)也使用 RichTextCell。[待办](../src/frame/desktop/src/app/aiworkspace/ui/controls/todo/TodoDetail.tsx#L220)和[日历](../src/frame/desktop/src/app/aiworkspace/ui/controls/calendar/EventDetail.tsx#L122)的 `renderEmbed` 返回空值。只在一个工具栏增加按钮会留下其他入口的读写缺口。
- **长文。** 在 Node 中用项目 ProseMirror 和 WASM，在源码模式下模拟一次粘贴 100、200、400、800 个内容各异的短段后，在同次编辑中末尾加一个字符。单次 `applyEdit` 约 13、30、108、389 ms，800 段只做解析约 15 ms。[一次粘贴形成一个段组](../src/frame/desktop/src/app/aiworkspace/richtext/markdownSource.ts#L259)，下一笔重算整组，[保留 ID 时](../src/frame/desktop/src/app/aiworkspace/richtext/markdownSource.ts#L141)还会在循环里重复遍历和序列化。另测 3,000 段、100 条批注，正常定位与段落已删需要[全文重定位](../src/frame/desktop/src/app/aiworkspace/anchors/richtext.ts#L131)的单次重算中位数约为 0.9 和 31 ms。均为隔离测量，不含 DOM 和网络，不能当作端到端延迟。

## 3. P0 · 先让写进去的内容可靠留下

以下任务可以立即启动，不依赖图片格式或卡片设计。每项先把上述复现和对照写成可重复测试，再改实现。

- [x] **S1 保护 Markdown 并发编辑（R1）。** 从源码基线、当前正文、本地输入计算真正改动的范围。提交前比对段落 ID、顺序和快照。只改末尾时保留对方新增的前缀，跨段编辑保留别人插入的段落。重叠替换、远端删除或移动导致落点不确定时保留本地原文和远端版，允许比较、另存、重新应用。失焦、切换模式和卸载时经过同一检查。把延时调短仍会有竞争窗口。
- [x] **S2 修复可视编辑的协作光标（R13）。** 在导入前记录可随编辑移动的选区两端和方向，对比导入前、插件替换后、异步还原后、下一次按键前的位置。验证旧回调不会覆盖较新的本地落点。覆盖段首插入与删除、另一段变更、中文、emoji、反向选区、输入法合成中收到更新。验收要求无需点回原处，连续编号一字不乱、双方新增都在。
- [x] **S3 人与 Agent 同改正文（R2）。** 在内核固定四组用例，再加删除、重复投递、相反提交顺序和离线重放。评估保留容器身份的移动，或对已换容器的迟到编辑做可识别的变换和冲突处理。明确无法无损合并时的服务端结果、客户端恢复入口和 Agent 重读策略。移动前后按同一段落查到完整文字，替换冲突能找回两版，重复请求不产生二次内容。
- [x] **S4 卸载前交接未确认输入（R3）。** 在销毁视图前保留可读正文快照、待发增量、基线版本、未转换源码和待插图位置。直连重试耗尽、锁未恢复、存储失败时能看到原因并导出。副本已有持久记录时避免重复恢复。草稿按用户、工作区、epoch、数据源区分，校验 lineage 后才允许重放。核对[现有浏览器草稿上限和筛选](../src/frame/desktop/src/app/aiworkspace/richtext/drafts.ts#L16)，覆盖换账号、撤权、容量不足、刷新和重新打开。
- [x] **S5 统一提交状态和重建（R4、R5）。** 同一窗口同一数据源优先共用协作会话，视图各自保留选区。若多实例并存，按实例和编辑代次汇总，旧回执不能清除后写内容。异步重建期间缓冲新输入或显式暂停编辑，失败可恢复。分别验证「未保存」「已存本机」「已提交」「需处理」，只在所有待处理编辑都有明确去向后清除提示。迟到确认、断网重连、两个入口同时修改都要核对正文和状态。
- [x] **S6 撤销跟随文档会话（R6）。** 卡片、正文、展开间切换和点空白不清空同次写作历史。维持工作区现有跨对象撤销顺序，关闭一个展示实例不能移除其他实例的记录。粘图、移动图、格式命令各自形成完整一步，不能吞并相邻输入。验证撤销与重做只改变本人的对应操作，绝不误删整块。定义会话释放时机，避免 30 张卡片长期持有 30 套编辑器。

## 4. P1 · 修好现有编辑交互

- [x] **E1 格式气泡与链接（R7）。** 将编辑器、触发按钮、弹层和搜索框视为连续操作。打开时保存能随远端事务更新的选区，点选和 Esc 取消后都恢复焦点。选字后停一秒仍可选标题、列表、对象链接。把普通网页链接的添加、编辑、移除与工作区对象链接分开，保留已有地址校验。检查静态阅读和嵌入预览中的对象链接是否可点击及用键盘访问。
- [x] **E2 格式命令和结构约束（R8、R12）。** 工具栏、斜杠和快捷键共用可执行性判断。列表支持换型和退出，禁用父节点不允许的操作，跨段混选不能只改一半。命令成功才在同一事务里移除斜杠输入。按共享规则预检缩进、粘贴和大批量操作，超限时保留原文、选区和上一笔有效修改。覆盖 5,000 个带 ID 的块、500,000 个 UTF-16 单元、树深 8、单次增量 1 MiB 的各自边界，勿把增量大小当文件大小。
- [x] **E3 源码与正文往返（R9）。** 用节点路径与段内偏移双向映射选区，处理段首、嵌套列表、代码、空行和多段粘贴。保留选区方向与滚动位置。Shift+Tab 不再写入制表符，提供可见的键盘离开方式。切换段落和标题时尽量沿用原 ID，验证范围批注。检查[源码偏好只按实体 ID 保存](../src/frame/desktop/src/app/aiworkspace/richtext/RichTextEditor.tsx#L356)及挂载时自动聚焦，避免同名工作区、多个文本块或只读用户被带入源码并抢焦点。
- [x] **E4 字号与版式（R10）。** 统一设置项和渲染选择器。验证 S、M、L、XL 的实际字号、行高、标题层次、颜色与换行。静态转编辑不能跳行。窄屏上的长链接、代码和宽表在自身区域换行或滚动，正文不撑破卡片。
- [x] **E5 首字、键盘与选区（待测）。** [自由画布键盘处理](../src/frame/desktop/src/app/aiworkspace/ui/canvas/CanvasView.tsx#L1703) 过滤合成态，按单个键值暂存输入，[激活编辑器](../src/frame/desktop/src/app/aiworkspace/richtext/RichTextEditor.tsx#L444) 要等协作和写权限。用慢加载、待锁、中文首字、选词确认、取消合成、快速连打和双击定位验证。Esc 依次关闭浮层、退出正文编辑、返回画布。Backspace、Delete、方向键和全选在正文中不能误操作画布。
- [x] **E6 长文输入成本。** 大粘贴后按独立语法段重新建立偏移，预索引内容指纹，单字编辑只更新受影响区间。相同版本的批注共享定位索引。用 §2.5 样例比较修复前后解析、事务、布局和输入到绘制的 P50/P95。另测接近上限时拖动一段触发的[同级重排计算](../src/frame/aiworkspace/core/src/richtext.rs#L431)，单独报告内存与耗时。普通打字未重排时不走该二维表。

## 5. P1 · 一份正文，三种打开方式

| 形态 | 建议默认行为 | 退出和回到原处 |
| --- | --- | --- |
| 正文 | 保留旧块和流式页的连续排版。流式页点入即写，自由画布双击落点编辑，短文字仍可就地改 | Esc 退回对象选择，不误删内容 |
| 卡片 | 自由画布新建文档可切换为卡片。显示标题、正文摘要、首张可读缩略图和明确的展开入口。支持无图、无标题、纯图和未完成草稿 | 单击选中和拖动沿用画布习惯。点展开或键盘打开，不抢画布滚轮 |
| 展开 | 桌面在当前窗口内提供舒适行宽和可发现的插入、格式、撤销、保存状态与批注入口。手机复用全屏标题行和[键盘格式条](../src/frame/desktop/src/app/aiworkspace/ui/phone/FormatBar.tsx#L46) | 返回后画布、缩放、滚动、过滤和选择不变。重开回到原段落。无写权限时只读 |

- [x] **D1 入口和数据归属。** 从插入菜单、快捷工具、已有数据和 Agent 创建同一种文档。新建后直接落笔，空白取消不留孤儿。卡片或正文是每个 Cell 的展示选择，展开是当前窗口的临时状态。标题建议依次取本处显式标题、源文档名、首个非空标题或首行，最后显示「未命名文档」。自动摘要不回写正文，不重复显示标题。
- [x] **D2 展开和引用。** 从多个画布打开同一个数据源，修改只存一份。复用 [现有富文本编辑入口](../src/frame/desktop/src/app/aiworkspace/ui/blocks/editors.tsx#L136)和手机展开。不能直接沿用[普通跳转](../src/frame/desktop/src/app/aiworkspace/ui/shell/WorkspaceShell.tsx#L340)，它会切换当前画布或数据页。保持原视图挂载，处理返回键、二次打开、途中撤权和目标删除。区分「打开文档」与「前往所在画布」，支持按稳定 ID 分享或定位到段落。
- [x] **D3 轻量预览。** 首屏只读摘要和缩略图，展开才启动完整编辑器。预览按版本失效，切换账号、权限撤销时清除受限内容。30 张卡片场景记录协作会话数、请求数和正文 DOM 数。缩小、移出视口、导出和复制后仍能得到正确标题与正文，不能把占位文字 `richtext` 当内容。
- [x] **D4 复制、引用和删除。** 保留[现有画布复制规则](../src/frame/desktop/src/app/aiworkspace/ui/canvas/clipboard.ts#L251)，明确提示「引用同一文档」与「创建独立副本」。同画布自有数据复制后正文独立，跨画布复用同一源。删除一张卡片或原画布前查剩余引用，必要时先转移数据归属或提示阻止。仍有引用的正文和图片必须可打开。复制正文片段生成新 ID，同文档移动保留原 ID 和批注，检查[粘贴时统一清 ID](../src/frame/desktop/src/app/aiworkspace/richtext/blockId.ts#L25)与内部拖动的区别。
- [x] **D5 便签整理为文档。** 从正文、可读配图和选定结论生成可预览的初稿，明确写到哪个画布，保留回到原讨论的入口。回复、投票、作者和镜像继续归原便签。确认后可从便签打开文档，重复操作优先打开已有成果。只有评论权限时不能借此创建文档。[便签墙](../src/frame/aiworkspace/controls/stickyNoteWall.ts#L10)仅接收便签，文档放到目标画布允许的位置。取消、失败或重试不改变原讨论，不重复发帖。

## 6. P1 · 在光标处插图

**建议首版支持随正文流动的段间图片。** 光标在「甲｜乙」时粘贴截图，结果依次为「甲」、图片、「乙」，光标落在「乙」前。段首或段尾按需补可输入位置，不堆空段落。连续选区可以跨图复制、剪切、删除和撤销。文字环绕、浮动图层和复杂分页留作后续需求。

- [x] **I1 明确图片格式。** 建议新增块级图片节点，含稳定 `block_id` 和对 `buckyos.asset-ref` 的引用。宽度、替代文本、图注属于这一次插入，原图尺寸与文件对象归资源。缩放或替换一处不改变其他文档。保留 `object_embed` 展示已有 Block 的原语义。首版限定正常段落流，列表、表格、引用和代码内明确给出可用插入位置或提示，禁止静默移到整篇末尾。
- [x] **I2 分清粘贴和拖放的目标（R11）。** 正文聚焦时，粘贴截图、混合 HTML、拖入文件、选已有工作区图片、工具栏和 `/图片` 走同一插入逻辑。拖入用指针落点，键盘用选区。画布空白处继续创建独立媒体 Block，流式页保留标明「在文档下方插入」的入口。检查[画布粘贴](../src/frame/desktop/src/app/aiworkspace/ui/canvas/CanvasView.tsx#L1802)和[拖放](../src/frame/desktop/src/app/aiworkspace/ui/canvas/CanvasView.tsx#L2209)，每个事件只处理一次。同一图同时有文件和 HTML 时去重，图文顺序不变，不自动请求来源不明的远程图。
- [x] **I3 上传、继续写和撤销。** 复用 [stageMediaFile](../src/frame/desktop/src/app/aiworkspace/ui/media/stage.ts#L14)。先放本地占位，位置随本地和远端事务映射，多图按选取顺序排。上传期间继续输入，完成不抢光标。部分失败逐张重试、取消或移除。删除占位、撤销、关闭或撤权时处理迟到结果，不复活旧图。断网可继续写字，[当前离线副本不能上传](../src/frame/desktop/src/app/aiworkspace/offline/replicaSession.ts#L780)，未保存图片要明确提示并允许重试，不能显示整篇已提交。
- [x] **I4 原子提交和权限。** [当前提交流程](../src/frame/desktop/src/app/aiworkspace/richtext/collab.ts#L247) 只发 `richtext.apply_update`。参考[便签图同批建资源](../src/frame/desktop/src/app/aiworkspace/ui/notes/placement.ts#L57)，验证在一次 Commit 中先建资源再提交引用，失败时不得连带丢掉其他已写文字。已有图检查可读性和正文更新权，新上传还要验证目标目录创建权限。[comment 的建图例外](../src/frame/aiworkspace/core/src/plan.rs#L1699)只适用于同批、同目录的新便签。仅有文档更新权时要提前告知可选路径，不得扩大目录权限。
- [x] **I5 编辑和阅读。** 插图可移动、等比调宽、替换、删除、打开大图和填写替代文本。支持键盘选图、前后落笔、手机相册与触摸操作。按正文栏宽度缩放，解码前保留占位尺寸。无权限、已失效、离线未缓存分别提示并保留位置。展开、卡片、数据页、只读嵌入、待办和日历详情都验证一遍，受限宿主明确禁用不支持的命令。
- [x] **I6 引用和格式版本。** 同步[共享 schema](../src/frame/aiworkspace/schemas/richtext.basic.v1.json)、[前端节点](../src/frame/desktop/src/app/aiworkspace/richtext/schema.ts#L54)、[内核引用收集](../src/frame/aiworkspace/core/src/richtext.rs#L417)、[引用边](../src/frame/aiworkspace/core/src/types.rs#L4045)、目标类型与读权限校验、[物化和恢复](../src/frame/aiworkspace/core/src/materialize.rs#L192)。建议正文图用强引用，验证原图删除保护、撤销、最后一次移除后的回收、跨工作区 ID 重映射。先确认已发布格式边界，新增节点须有版本协商，旧端不认识时只读保护原稿。若改变已发布落盘格式，按仓库要求同步版本、reader、升级转换与旧样本测试。
- [x] **I7 无损往返。** 编辑源码、对外 Markdown 和 Agent 读写分别验证。[编辑器](../src/frame/desktop/src/app/aiworkspace/richtext/markdownSource.ts#L72) 识别独占一行的 `embed:`，[内核导出](../src/frame/aiworkspace/core/src/markdown.rs#L539) 将旧嵌入写成占位文本，WebSDK 的 `src/aiws_write.ts` 中 `markdownToBlocks` 也不覆盖嵌入。新图在可编辑源码中保留引用和布局，导出时带可用资源或明确降级。Agent 只改一段后，其他段 ID、插图、批注与对象链接不变。外部粘贴的无效引用不得拖累整段提交。
- [x] **I8 备份、模板与打印。** 检查[模板依赖](../src/frame/aiworkspace/store/src/template.rs#L479)、[打印资源清单](../src/frame/aiworkspace/store/src/print.rs#L38)和[分页](../src/frame/desktop/src/app/aiworkspace/print/renderer/FlowPages.tsx#L107)。导出后移除对原工作区的依赖，在新工作区离线打开仍可读。打印图与图注同页，超页等比缩小。无图权限的用户不能从缩略图、剪贴板、导出包或打印拿到受限内容。

## 7. P2 · 存量内容和画布导航

- [x] **N1 已有流式页也能受益。** 对只有正文和图片的老页面，先提供「整理为文档」预览，列出可保留的顺序、标题、批注、图片和无法迁移的引用。原页面与旧链接默认保留。包含动态表格、控件、独立权限的页面不自动合并。反向「扩展为画布」由用户显式触发，优先在新画布里引用原文档，避免两份正文分叉。
- [x] **N2 画布增加「在画布导航中显示」。** 用于确实需要多个独立对象的详情页。建议作为画布共享设置，旧页默认显示。关闭后默认列表与[最近画布](../src/frame/desktop/src/app/aiworkspace/ui/surfaces/SurfacePicker.tsx#L49)都过滤，跳转进入后也不回填。保留直接链接、显式搜索和「显示全部」找回路径。覆盖移动端、启动恢复、当前页被隐藏、仅剩隐藏页和入口删除。隐藏不改变权限，不影响文档功能交付。
- [x] **N3 DOCX 导入。** [现有用例](../src/frame/aiworkspace/import-office/docx_test.ts#L53) 把图前正文、图片、图后正文拆开。图文格式稳定后增加「导入为一份文档」路径，预览不支持的对象及处理结果，保留现有展开成多个 Block 的用途。

## 8. 交付顺序与验收

建议首批并行做 S1、S2、S3 和 S4–S5，各自提交回归用例。S6 在 D2 之前完成。E1–E5 可独立修复上线。I1、I4、I6 先用「两段一图」跑通创建、提交、拒绝、重开、复制和导出，再接入所有图片入口。D1–D4 可先用纯文字验证，D5 最后串起便签场景。P2 独立排期。

| 验收场景 | 最低通过条件 | 优先扩展的已有测试 |
| --- | --- | --- |
| 同段协作与 Agent 操作 | 重跑 R1、R2、R13，分别断言输入顺序、稳定 ID、双方可见内容和冲突恢复。用事件或可控回执决定先后，不靠固定睡眠 | [flow](../src/frame/desktop/tests/aiworkspace/flow.spec.ts#L296)、[collab](../src/frame/desktop/tests/aiworkspace/collab.spec.ts#L92)、[内核增量](../src/frame/aiworkspace/core/tests/richtext_delta.rs#L118) |
| 保存与重开 | R3–R6 在直连、离线副本、失锁与拒绝情况下验证。正文、草稿、保存状态与撤销历史一致。确认后刷新不重复插入 | [拒绝草稿](../src/frame/desktop/tests/aiworkspace/features.spec.ts#L191)、[离线](../src/frame/desktop/tests/aiworkspace/offline.spec.ts#L68)、[关闭](../src/frame/desktop/tests/aiworkspace/client-close.spec.ts) |
| 一次写作 | 选字改标题、贴图、继续写、批注、切源码、移图、撤销、重开。逐步断言选区、正文、引用和服务端结果，无编辑器异常 | [格式和源码](../src/frame/desktop/tests/aiworkspace/flow.spec.ts#L86)、[批注](../src/frame/desktop/tests/aiworkspace/annotations.spec.ts)、[剪贴板](../src/frame/desktop/tests/aiworkspace/clipboard.spec.ts) |
| 30 篇攻略 | 创建前后比对画布 ID 集合。每篇加两张图，画布只多 30 个文档 Block，无多余图片 Cell。跨画布引用并从手机编辑，收起后回到原位置 | [便签墙](../src/frame/desktop/tests/aiworkspace/sticky-note-wall.spec.ts)、[画布](../src/frame/desktop/tests/aiworkspace/surfaces.spec.ts)、[手机格式条](../src/frame/desktop/tests/aiworkspace/phone.spec.ts#L511) |
| 兼容和分发 | 旧工作区不变，旧嵌入仍可读。仅阅读、评论、更新、可建资源四类身份分别验证。新包在另一工作区打开，图片与图注完整，受限图不可见 | [嵌入](../src/frame/desktop/tests/aiworkspace/features.spec.ts#L669)、[权限](../src/frame/desktop/tests/aiworkspace/permissions.spec.ts)、[打印](../src/frame/desktop/tests/aiworkspace/print.spec.ts)、[导入](../src/frame/desktop/tests/aiworkspace/office-import.spec.ts) |

- [ ] **V1 固化自动化。** 浏览器断言增加 `pageerror`、编辑器选区、正文节点顺序、`doc.read`、待处理计数和重开后内容。手工验证真实手机软键盘、中文输入法、剪贴板来源与弱网。记录设备和版本，未测项单列。
- [x] **V2 核对联动。** 实现时同步检查内核、WASM、Desktop、共享类型、WebSDK/CLI、Agent 的文档读写与模板手册、翻译和中文用户文档。复用[现有流式页交互](<../design/workspace/流式页交互改进.md>)，保留 `/表格` 插入独立 Block 的行为。参照[跨画布预览讨论](aiws-cross-canvas-block-preview-todo.md)验证返回原处，编辑场景另验写权限和未保存内容。

后续实施可从仓库根目录执行以下定向检查。新增用例应放入对应套件。下列命令属于实施验收计划，本次做了前述复现和审查，未跑完整套件。

```bash
cargo test --manifest-path src/Cargo.toml -p aiworkspace-core --test richtext_delta
pnpm --dir src/frame/desktop exec playwright test --config=playwright.aiworkspace.config.ts flow.spec.ts collab.spec.ts features.spec.ts annotations.spec.ts
pnpm --dir src/frame/desktop exec playwright test --config=playwright.aiworkspace.config.ts clipboard.spec.ts phone.spec.ts offline.spec.ts sticky-note-wall.spec.ts
```

## 9. 实施记录

2026-12-30，分支 `worktree-aiws-document-block`（buckyos 与 buckyos-websdk 同名）。设计写进了[内置对象详细设计](<../design/workspace/BuckyOS AI Workspace 第一期内置对象详细设计.md>) §3.3、[流式页交互改进](<../design/workspace/流式页交互改进.md>) §4 和 [Desktop README](../src/frame/desktop/src/app/aiworkspace/README.md) 的 “Documents” 一节。

**与设计里几处可选项的取舍**

- **S3** 选了冲突处理，移动仍会换掉块的容器。`richtext.apply_update` 可带 `seen`（版本向量），改到已被替换的块时整次更新不接受，逐块给出冲突。Desktop 三方合并后再提交，合并不了的进草稿。
- **S1、S3** 两边改了同一处文字时，正文保留对方的写法，我的写法进草稿。草稿可以逐条复制或「放回正文」，不自动覆盖。
- **I3** 断网时粘贴的图片留在打开的页面里等重试，没有存进本机副本。关闭页面前会提醒，关掉就没了。
- **I6** 工作区格式升到 1.5，协议升到 1.5。没有插图的内容仍导出为原来的最低版本。协议低于 1.5 的客户端改带插图的正文会被拒绝。
- **N1** 页面里有文字和图片以外的内容、有本人看不到的内容，或有单独的权限时，拒绝整理并说明原因。
- **D4** 跨画布粘贴默认引用同一份文档，粘贴处可改成独立副本。

**E6 前后对比**（本机 Chromium，§2.5 样例）

| 项目 | 修复前 | 修复后 |
| --- | --- | --- |
| 源码模式粘贴 800 段后再打一字，`applyEdit` P50 | 339.6 ms | 0.2 ms |
| 3,000 段加 100 条批注，可视编辑输入到绘制 P50 / P95 | 11 / 23.6 ms | 10 / 16.6 ms |
| 5,000 块的同级重排计算 | 157 ms，峰值内存 +98 MB | 5.4 ms，峰值内存 +1.6 MB |

30 张文档卡片同屏时，编辑器 0 个，正文 DOM 0 个，协作请求 0 次，`doc.*` 请求 7 次。

**自动化结果**（2026-12-30，基线 `da00b480e`）

- 浏览器全套 960 条，820 条通过，64 条失败，57 条因缺团队旅游模板包没有运行。失败的在 main 上逐条对照，60 条同样失败且断言位置相同，4 条单独重跑通过。装上模板包另跑团队旅游 87 条，通过 86 条，剩下的 `trip-offline:16` 在 main 上也失败。
- `cargo test`：`aiworkspace-core` 268 条、`aiworkspace-store` 263 条、`node_updater` 97 条全过。`aiworkspace` 剩 `notices` 和 `device_real` 各一条失败，main 上也失败。
- 对应 §8 验收场景的用例：`richtext*.spec.ts`（同段协作、保存重开），`richtext-pictures.spec.ts` RP17（一次写作）和 RP18（四类身份），`documents.spec.ts` DOC15（30 篇攻略），`store/tests/richtext_image.rs`（换工作区打开、受限图不可见）。

**没有验证的**

- 真实手机的软键盘和相册、真实中文输入法、从其他应用复制到剪贴板的内容、弱网。自动化里用的是触摸模拟、CDP 输入法事件和构造的剪贴板数据。
- 真实 Zone 和 ver0 旧库的整机升级。格式转换只有 `node_updater` 的单元测试。
- 英文和其他语言的 `doc/`，来源已变，未重新翻译。
