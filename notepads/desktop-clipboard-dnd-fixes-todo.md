# 复制粘贴与拖拽：同类问题修复 TODO

2026-12-29 立项，同日 owner 定下 Q1–Q4，都按建议执行（§5）。同日实施完 S1–S8、C1–C6 和 §4.1、§4.2 的用例，实施中的发现见 §7。Q5 仍待确认，先按建议实现：只带看得到的行和列。§4.4 的真实环境验收见各条的勾选。

来源：`8e255a8ea`（表格 Block 跨工作区复制只剩标题）修复后，owner 要求举一反三，检查复制粘贴和拖拽上的同类问题。

代码基线：buckyos `8e255a8ea`，buckyos-websdk `102b9b2`。规范：[BuckyOS 剪贴板管理与拖拽支持规范](../design/desktop/BuckyOS%20剪贴板管理与拖拽支持规范.md)。

## 0. 做完以后是什么样

1. 在画布上复制任何 Block 或组，贴到同一桌面里的另一个工作区，内容完整，不会只剩标题。
2. 复制后删掉原件，仍然能粘贴。
3. 图片和文字一起复制，粘贴后两样都在。
4. Ctrl/⌘C 要么真的复制了，要么说明原因。提示说“已复制”时，剪贴板里就是选中的全部内容。
5. 拖拽不影响之前剪切的内容，多选拖出时带上全部选中项。

## 1. 问题清单

“实测”指在 Chromium 和模拟桌面里复现过，没有用真实 Zone。带 * 的用了模拟的粘贴或拖拽事件。

| # | 现象 | 原因 | 依据 |
| --- | --- | --- | --- |
| P1 | 两个表格一起复制、含表格的组、图表：贴到另一个工作区只剩标题。富文本丢标题、加粗和链接。两个窗口之间直接粘贴也一样 | 剪贴内容只能用于原工作区；剪贴板上只有文字。只有[单个 `table`](../src/frame/desktop/src/app/aiworkspace/ui/canvas/CanvasView.tsx#L1422) 例外 | 实测 |
| P2 | 复制 → 删除原件 → 粘贴，报 `REFERENCE_BROKEN`，同一画布上也这样 | 剪贴内容只记了对原数据的引用，数据已随原件删除（[clipboard.ts:251](../src/frame/desktop/src/app/aiworkspace/ui/canvas/clipboard.ts#L251)） | 实测 |
| P3 | 富文本里贴入带有别处对象链接的内容，整段保存失败，普通文字也存不进去 | 粘贴时不检查[引用的 ID](../src/frame/desktop/src/app/aiworkspace/richtext/schema.ts#L124) 在本工作区是否存在 | 实测 * |
| P4 | 图片和文字一起复制，粘贴后只剩图片。画布、聊天、HomeStation 都这样 | 写入时[只列图片的引用](../src/frame/desktop/src/app/aiworkspace/ui/canvas/transfer.ts#L92)；读取时有引用就不看文字（[画布](../src/frame/desktop/src/app/aiworkspace/ui/canvas/CanvasView.tsx#L1557)、[聊天](../src/frame/desktop/src/components/conversation/input/ConversationComposer.tsx#L659)、[HomeStation](../src/frame/desktop/src/app/homestation/publish/PublishComposer.tsx#L444)） | 实测 * |
| P5 | 组里屏幕外的文字没有复制进去；画布缩得很小时，复制出来的是内部类型名 `richtext` | 文字取自[页面上的 DOM](../src/frame/desktop/src/app/aiworkspace/ui/canvas/transfer.ts#L55)，屏幕外的 Block 没有挂载，缩小后只有[占位文字](../src/frame/desktop/src/app/aiworkspace/ui/canvas/render/RenderHost.tsx#L1652) | 实测 |
| P6 | 剪切一个 Block，再拖一下目录里的照片，剪切就失效；粘贴时原件不动，多出一段文字 | 拖拽被[登记成 `copy`](../src/frame/desktop/src/app/aiworkspace/ui/directory/transfer.ts#L16)，[清掉了剪切记录](../src/frame/desktop/src/transfer/records.ts#L86) | 实测 * |
| P7 | 目录里多选照片往外拖，只带出一张 | 对外[只写被拖的那张](../src/frame/desktop/src/app/aiworkspace/ui/directory/DirectoryEditor.tsx#L551) | 实测 * |
| P8 | 选中表格的行，或焦点在单元格上，按 Ctrl/⌘C 没有反应，剪贴板还是旧内容 | 快捷键[只处理了列](../src/frame/desktop/src/app/aiworkspace/ui/table/TableGrid.tsx#L513) | 实测 |
| P9 | 选中图片后立刻复制，只写入文件名 | 文件引用[选中后才异步读取](../src/frame/desktop/src/app/aiworkspace/ui/canvas/CanvasView.tsx#L1402)，复制不等它 | 实测 |
| P10 | “复制单元格”带上了表头，贴出来是两行 | 和复制行列[走同一个函数](../src/frame/desktop/src/app/aiworkspace/ui/table/TableGrid.tsx#L618) | 实测 |
| P11 | 从 Excel 复制单元格，贴到聊天或 HomeStation，文字之外多出一张图片附件 | Excel 会同时放一张单元格截图；目前只有画布会忽略它 | 实测 * |
| P12 | Files 选中项含本机文件，或超过 10,000 项时，对其他应用只写文件名，仍提示“已复制” | [entriesRepresentations](../src/frame/desktop/src/app/filebrowser/data/transfer.ts#L40) 退回到只写名称，提示没有区分 | 读代码 |
| P13 | 7 处复制操作失败时没有任何提示 | 直接调用 `navigator.clipboard.writeText`，忽略失败；清单见 S8 | 读代码 |

另外，画布复制后的提示“数据与原对象共享”不准确：贴回同一画布时，Block 自己的数据是另存一份的。

已排除：Zone 图片拖进长文会插入两次、大表格的慢复制会覆盖后来复制的内容。两项都实测过，没有复现。

## 2. 第一步：互不依赖的小修

- [x] **S1 拖照片不影响剪切（P6）。** `transferPhoto` 用于拖拽时，登记为 `drag`；拖拽结束时撤掉记录，照 [Files 的做法](../src/frame/desktop/src/app/filebrowser/FileBrowserView.tsx#L1992)。
- [x] **S2 多选拖出带上全部（P7）。** 引用列表和画布用的剪贴内容都改成多张。选中项里有带不出去的（例如子目录）时，整组只能在目录内移动，不对外写内容，避免只带出一部分。
- [x] **S3 表格的 Ctrl/⌘C（P8、P10）。**
  - 选中行时复制这些行，与右键“复制行”结果一致。
  - 焦点在单元格且没有进入编辑时，复制这个单元格的值。
  - 正在编辑，或用户选中了一段文字时，仍由浏览器处理。
  - 单元格只写值，不带表头，提示改为“已复制单元格”（Q4）。复制整行、整列仍带表头。
- [x] **S4 图片和文字都保留（P4）。**
  - 写入：只有选中的全是文件时，才写专用的引用列表。混合选择时，HTML 里保留文件链接和文字。
  - SDK：`contentRefs()` 增加一个字段，返回 HTML 里文件链接以外的文字。纯文件复制时它为空，现有调用方不受影响。
  - 画布、聊天、HomeStation 发布框和长文：文件按现有方式加入，剩余文字作为文字插入。文件名不重复插入。
  - 画布上用户取消 PDF 选择时，文字也不插入。
- [x] **S5 贴 Excel 不再多出图片（P11）。** 把画布已有的判断（有表格且文件全是图片）提到 `src/transfer/` 共用。聊天和 HomeStation 遇到这种内容时只插入文字，不加图片附件（Q3）。单独粘贴的截图仍是附件。
- [x] **S6 富文本里的外来引用（P3）。** 粘贴时检查对象链接和嵌入：
  - 本工作区能读到的，保持原样。
  - 读不到的，链接改成它显示的文字；嵌入改成标题文字。因此复制嵌入时，要把标题写进 HTML。
  - 链接没有显示文字时，用“无法访问的对象”，不要露出内部 ID。
- [x] **S7 Files 只写了文件名时说清楚（P12）。** 提示改为“已复制 N 项；其他应用只能粘贴名称”。
- [x] **S8 复制失败要提示（P13）。** 改用 [copyText](../src/frame/desktop/src/components/delivery.ts#L194)，失败时在操作位置附近说明，不用角落 toast：
  - [脑图“复制 Markdown”](../src/frame/desktop/src/app/aiworkspace/ui/controls/mindmap/definition.tsx#L73)
  - [数据源发布链接](../src/frame/desktop/src/app/aiworkspace/ui/sources/SourcePanel.tsx#L81)
  - [分享详情](../src/frame/desktop/src/app/my-content/ShareDetail.tsx#L52)
  - [工作流节点](../src/frame/desktop/src/app/workflow/components/NodeConfigPanel.tsx#L70)
  - [终端](../src/frame/desktop/src/app/terminal/TerminalPane.tsx#L58)
  - [加好友](../src/frame/desktop/src/components/network/AddFriendDialog.tsx#L36)
  - [用户 DID](../src/frame/desktop/src/app/users-agents/components/sections/HeaderSection.tsx#L36)

**发布顺序。** S4 要先改 SDK。Desktop 依赖 buckyos-websdk 的 `main`，所以 SDK 先合入，再合 Desktop。

## 3. 第二步：画布复制带上数据

P1、P2 是同一个原因：桌面里保存的剪贴内容只有 Block 的外壳，数据仍靠引用。**不新增剪贴板格式，把数据放进现有的桌面传输记录。**

- [x] **C1 复制时读出数据（P1、P2）。** [`makeClip`](../src/frame/desktop/src/app/aiworkspace/ui/canvas/clipboard.ts) 在读 Block 的同时，读出它用到的数据，包括 `source_ref` 和控件的 `bindings`。
  - 范围：富文本、表格、单条记录、文件、目录成员。同一份数据只读一次。
  - 便签的内容存为批注：跨工作区时只带正文和样式，作者是粘贴的人，下面的讨论不带。
  - 表格沿用 20,000 行上限，超出时沿用现有的“只复制了一部分”提示。
- [x] **C2 粘贴时决定用原数据还是新建（P1、P2）。**

  | 粘贴到 | 原数据还在 | 原数据已删除 |
  | --- | --- | --- |
  | 同一画布 | 自己的数据另存一份，共享数据继续共享（现状） | 用剪贴内容新建 |
  | 同一工作区的其他画布 | 共享（现状） | 用剪贴内容新建 |
  | 同一桌面里的其他工作区 | 用剪贴内容新建 | 用剪贴内容新建 |

  - 单个表格贴到同一桌面的其他工作区，也直接贴成表格，不弹导入向导，视图设置一起带过去（Q1）。刷新后或来自外部应用时，仍走向导。
  - 表格跨工作区时带哪些行和列，见 Q5。
  - 一次粘贴里，多个 Block 用同一份数据时，新建后仍然共用一份。
  - 一次粘贴是一次提交、一步撤销。大表格走导入已在用的 `submitImport`。
  - 引用其他记录的字段、人员字段，跨工作区时变成文字，规则与 [copyTable.ts](../src/frame/desktop/src/app/aiworkspace/ui/import/copyTable.ts) 一致。
  - 带不过去的 Block（例如许愿格、扩展控件、挂载目录）不静默丢弃，也不退化成标题：其余照常粘贴，并列出没带过来的名称。
  - 跨工作区带走文件要遵守 `export` 权限，与目录的“复制”一致。画布上的文件 Block 目前是否检查，实施时核对。
  - 剪切仍然只能在原工作区里粘贴，不变。
- [x] **C3 写剪贴板时等数据到齐（P5、P9）。** 文字从数据里取，不从页面 DOM 取。数据还没读到时，用现有的 `copyDeferredWithCommand` 延后写入，与大表格相同。浏览器不支持延后写入时，提示哪些内容只能在当前窗口粘贴。
- [x] **C4 富文本保留格式（P1）。** 复制富文本 Block 时，把带格式的 HTML 写进 `text/html`。画布粘贴 HTML 时，用富文本的 schema 解析，保留标题、加粗、列表和链接。这样刷新后粘贴，或从网页粘贴，也有格式。
- [x] **C5 提示文案。**
  - “已复制 N 个对象”后面去掉“数据与原对象共享”。
  - 粘贴失败时用一句话说明原因，不显示 `REFERENCE_BROKEN` 这类代码。
  - 新增和修改的文案要补齐全部语言。
- [x] **C6 更新规范。** §2.1 的 AIWS 剪贴格式改为带数据、可跨工作区；§2.2 写明混合选择的规则；§2.3 写明文本输入框也忽略 Excel 附带的单元格截图；§3.4 和 §4 写明拖拽不影响剪切；§3.6 写明刷新后各类内容还能贴出什么（Q2）。

## 4. 测试用例

### 4.1 需要修正的现有用例

| 用例 | 问题 | 改法 |
| --- | --- | --- |
| [clipboard.spec.ts:162](../src/frame/desktop/tests/aiworkspace/clipboard.spec.ts#L162) `CB-05` | 复制前固定等 800 ms，正好绕过 P9 | 去掉等待，选中后立刻复制。延后写入不经过 `setData`，断言要改为读取系统剪贴板；专用格式单独验 |
| [clipboard.spec.ts:275](../src/frame/desktop/tests/aiworkspace/clipboard.spec.ts#L275) `CB-08` | 名为“贴到另一个工作区”，实际 `openWorkspacePage` 会重新加载页面，没有测到不刷新的情况 | 保留并改名为“刷新后贴到另一个工作区”，仍走导入向导；不刷新的情况由 `CB-11` 覆盖 |
| [todo.spec.ts:387](../src/frame/desktop/tests/aiworkspace/todo.spec.ts#L387) `TD11` | 只测了同一工作区、原件还在 | 增加：贴到另一个工作区；复制后删除原件再贴 |
| [table-copy.spec.ts](../src/frame/desktop/tests/aiworkspace/table-copy.spec.ts#L40) | 只测了列 | 增加行和单元格，见 `TC-01`、`TC-02` |
| [transfer-records.test.ts:29](../src/frame/desktop/tests/datamodel/transfer-records.test.ts#L29) | 只测了“新的复制会替换剪切” | 增加：登记一次 `drag` 后，剪切记录仍在 |
| [messagehub-transfer.spec.ts:84](../src/frame/desktop/tests/e2e/pages/messagehub-transfer.spec.ts#L84)、[homestation.compose.spec.ts:263](../src/frame/desktop/tests/e2e/pages/homestation.compose.spec.ts#L263) `P6` | 只测了纯文件 | 原断言保留（文件名不进输入框），增加混合内容，见 `MH-01`、`HS-01` |
| [album-upload.spec.ts:410](../src/frame/desktop/tests/aiworkspace/album-upload.spec.ts#L410) | 只测了没有导出权限时没有“复制” | 增加：有权限时能复制，并能贴到画布 |

### 4.2 新增用例

**画布**，写在 `tests/aiworkspace/clipboard.spec.ts`：

| 编号 | 步骤 | 通过条件 | 对应 |
| --- | --- | --- | --- |
| `CB-11` | 同一桌面打开两个工作区窗口，不刷新。逐个复制粘贴：富文本、便签、表格、图表、待办、日历、脑图、图片、目录 | 目标里 Block 类型相同，数据逐项相等；改动副本不影响原件；单个表格不弹导入向导 | P1 |
| `CB-12` | 两个表格一起复制；含表格、富文本和图片的组；表格和用同一份数据的图表一起复制 | 全部带过去；表格和图表在目标里共用一份数据；一次撤销全部消失 | P1 |
| `CB-13` | 复制后**立刻**删除原件，再粘贴。分别测同一画布、其他画布、其他工作区 | 都能贴出完整内容，没有错误提示 | P2 |
| `CB-14` | 选中图片和富文本，复制，贴到画布 | 图片和文字各一份，没有多余的文件名 | P4 |
| `CB-15` | 贴入 PDF 引用加文字，在 PDF 询问框里取消 | 画布不变 | P4 |
| `CB-16` | 组里有屏幕外的文字；再把画布缩到 5% 后复制 | 剪贴板包含全部文字，没有 `richtext` 这类类型名 | P5 |
| `CB-17` | 复制带标题、加粗、列表和链接的富文本，刷新页面再贴；再贴一段网页 HTML | 格式保留，没有多余空段落，脚本和危险链接被去掉 | P1 |
| `CB-18` | 选中项里有带不过去的 Block，贴到另一个工作区 | 其余照常粘贴，提示列出没带过来的名称 | P1 |
| `CB-19` | 去掉 `navigator.clipboard`，复制数据还没读到的图片和组 | 提示只能在当前窗口粘贴；本地粘贴仍完整 | P5、P9 |
| `CB-20` | 用没有 `export` 权限的账号复制文件 Block，贴到另一个工作区 | 文件不带过去，并说明原因 | C2 |
| `CB-21` | 分别复制单个表格、文件、富文本、待办，刷新页面后粘贴 | 表格走导入向导，文件仍是文件，富文本保留格式，待办贴成文字；都没有报错 | Q2 |
| `CB-22` | 表格设了筛选并隐藏一列，贴到另一个工作区 | 按 Q5 的决定 | Q5 |

**表格**，写在 `tests/aiworkspace/table-copy.spec.ts`：

| 编号 | 步骤 | 通过条件 | 对应 |
| --- | --- | --- | --- |
| `TC-01` | 剪贴板先写入 `OLD`，选中一行、多行，按 Ctrl/⌘C | 内容与右键“复制行”相同；树形表格仍是缩进列表 | P8 |
| `TC-02` | 焦点在单元格，按 Ctrl/⌘C；再用右键“复制单元格” | 两种方式都只有单元格的值，不带表头 | P8、P10 |
| `TC-03` | 正在编辑单元格，选中其中几个字，按 Ctrl/⌘C | 只复制选中的字 | P8 |

`TC-01` 和 `TC-02` 也要用只读账号跑一遍。

**目录、富文本和共享代码**：

| 编号 | 位置 | 步骤和通过条件 | 对应 |
| --- | --- | --- | --- |
| `DP-01` | `directory-photos.spec.ts` | 剪切一个形状，拖一下照片再放弃，粘贴：形状被移动，没有新增文字 Block | P6 |
| `DP-02` | `directory-photos.spec.ts` | 选中三张照片，拖其中一张到画布：得到三张。目录内拖动仍是移动三张 | P7 |
| `DP-03` | `directory-photos.spec.ts` | 选中项含子目录：可以在目录内移动，拖到画布不产生内容 | P7 |
| `RT-01` | `ui.spec.ts` 或新建富文本用例 | 贴入含外来链接和嵌入的内容：保存成功，普通文字完整，链接变成文字；本工作区的链接仍可点击 | P3 |
| `SDK-01` | websdk `tests/transfer.test.ts` | 纯文件、文件加文字、普通网页三种 HTML：剩余文字分别为空、只有说明文字、不识别为引用 | P4 |
| `SDK-02` | `transfer-records.test.ts` | 登记并撤掉一次拖拽，剪切记录仍可用 | P6 |

**聊天、HomeStation、Files 和其他复制操作**，写在 `tests/e2e/pages/`：

| 编号 | 步骤 | 通过条件 | 对应 |
| --- | --- | --- | --- |
| `MH-01`、`HS-01` | 输入框已有文字，贴入图片引用加说明文字 | 一个附件，说明文字插在光标处，文件名不出现 | P4 |
| `MH-02`、`HS-02` | 贴入 Excel 内容（文字、HTML 表格、截图） | 输入框里只有文字，没有图片附件；单独贴截图仍是附件 | P11 |
| `FB-01` | Files 复制本机文件 | 提示说明其他应用只能粘贴名称 | P12 |
| `CP-01` | 让 `writeText` 失败，并禁用后备方式，逐个触发 S8 的 7 处复制 | 每处都在操作位置附近说明失败，不显示“已复制” | P13 |

### 4.3 写用例时注意

- **断言结果，不只断言提示。** 这次多数问题出现时，提示都是“已复制”。
- **先写入 `OLD` 再复制**，否则分不清是复制成功还是旧内容。
- **“换窗口”和“刷新后”分开测。** `openWorkspacePage` 会刷新页面，桌面记录随之丢失。
- **不用固定等待掩盖竞态。** 需要等待时，等一个可见的状态。
- 模拟的粘贴和拖拽事件只能验证解析和分发，不能代替 4.4。

### 4.4 真实环境验收

- [x] 真实 Zone 上，Chrome 用真实鼠标和键盘走一遍 `CB-11`、`CB-13`、`CB-14`、`DP-01`、`DP-02`。写成 `tests/dv/aiworkspace.clipboard.spec.ts`，在本机 Zone 上通过：前端用这次的构建，后端是已安装的版本。CB-11 覆盖了富文本、表格、图表、图片和目录，便签、待办、日历、脑图只在模拟桌面里验过。用的是无界面 Chromium。
- [ ] Safari 和 Firefox 各验一次：富文本、表格、图片加文字的复制粘贴。重点看延后写入（C3）。已用 Playwright 的 Firefox 和 WebKit（Linux）在模拟桌面里验过，发现并修好了延后写入被拒的问题（§7）；真正的 Safari 还没验。
- [ ] 和系统应用互贴：表格贴到 Excel，富文本贴到 Word，Excel 贴到画布和聊天。
- [ ] 两个工作区窗口之间，手机上用菜单复制粘贴。

## 5. 决定与待确认

### 5.1 已定（2026-12-29 owner：都按建议）

| # | 问题 | 决定 | 理由 | 落到 |
| --- | --- | --- | --- | --- |
| Q1 | 单个表格贴到同一桌面的另一个工作区 | 直接贴出来，不弹导入向导。刷新后或来自外部应用时仍走向导 | 多个 Block 一起贴时不弹向导，单个也应一致 | C2、`CB-08`、`CB-11` |
| Q2 | 刷新后或在另一个标签页粘贴，是否保留完整 Block | 这次不做。单个表格、文件和带格式的文字仍能粘贴，其余 Block 只剩文字 | 要完整保留，得把数据写进系统剪贴板，会多一套格式，内容也可能进入系统的剪贴板历史 | §6、`CB-21` |
| Q3 | Excel 单元格贴到聊天和 HomeStation | 只要文字，不要图片 | 文字可以搜索和修改；想发图片时可以单独截图 | S5、`MH-02`、`HS-02` |
| Q4 | “复制单元格”是否带表头 | 只复制值。复制整行、整列仍带表头 | 单个值多半是贴进一句话或另一个格子 | S3、`TC-02` |

### 5.2 待确认

**Q5 表格设了筛选或隐藏列，贴到另一个工作区时，带看得到的部分，还是整张表？**
这是定下 Q1 后才出现的问题。现在走导入向导，只带看得到的行和列（`CB-09` 验证了这一点）。
建议保持不变，只带看得到的。整张表都带过去的话，隐藏的内容会进入另一个工作区，那里的成员可能本来看不到这些内容。几个 Block 共用一张表时，带它们各自看得到的部分的合集。同一工作区内粘贴不受影响。

## 6. 这次不做

- 剪切到另一个工作区。
- 刷新后或在另一个标签页里，仍能贴出完整的 Block（Q2）。
- Block 上的批注和讨论、运行历史、版本历史随 Block 一起复制（便签本身的正文除外，见 C1）。
- 规范里跨 iframe 应用传递的其余部分。

## 7. 实施记录（2026-12-29）

**写用例时另外发现并修好的问题**

- 粘贴一张带数据的表是一次提交，撤销时后端报 `REFERENCE_BROKEN`：撤销先删了表，再删它的行就找不到表。`src/frame/aiworkspace/core/src/plan_table.rs` 的 `delete_records` 遇到同一次提交里已删掉的表，按已完成处理。需要更新 `aiworkspace` 服务；客户端不走这条路，WASM 没有重新构建。
- 画布里的目录：把照片拖到目录的空白处放手，事件冒泡到外层画布，画布又收了一份。目录现在自己认领这次拖拽。
- S4 之后，混合复制的引用只在 HTML 里，链接是 `obj://`。HomeStation 的帖子和长文原来只认带 `objId` 的引用，会拒收；现在从地址取对象 ID，按扩展名推断类型。拖入时附带的文字也会插入。

- 延后写入在 Firefox 和 WebKit 上被拒（`NotAllowedError`），剪贴板里只剩名称：它在复制事件里就开始了，事件结束时浏览器又写一次，前一次随之作废。改为事件结束后再开始，`CB-05` 固定了这个顺序。

**已知限制**

- Firefox 异步写入时会清理 HTML。`obj://cyfile:<hex>` 的冒号后面被当成端口，不是合法 URL，地址会被去掉，只剩文件名。影响 Firefox 上选中后立刻复制，以及用工具栏或菜单复制；同一桌面内粘贴不受影响。工具栏复制原来就这样，要解决得改 BuckyOS 地址的写法，这次没有改。

**和文档写法不同的地方**

- `CB-05` 去掉了固定等待；延后写入不经过 `setData`，改为读取系统剪贴板来断言。
- `CB-08` 已改名为刷新后贴到另一个工作区。
- Files 的 `FB-01` 加在真实 nfs_server 的用例 `filebrowser.host.nfsp.spec.ts` 里，模拟环境没有本机文件。目录还在加载时粘贴不生效，这是原有行为，HEAD 上也能复现；用例改为等目录列出来再粘贴。

**跨工作区时变成文字的字段**

引用其他记录的字段，贴到另一个工作区后是记录 ID 的文字，不是对方的标题。规则与现有的“复制表格”一致，这次没有改。
