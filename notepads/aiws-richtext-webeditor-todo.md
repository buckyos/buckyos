# AIWS 富文本：向传统网页编辑器靠拢的改进意见

2027-01-01 · 方案已定，当天已实施并推送到 main（见 §6）。owner 当天裁决：待定项都按建议办，见 §4。依据主干 `buckyos@155aa47e0` 的代码阅读，没有做浏览器实测，标了“按代码推断”的地方要在实施前复现一次。

**用户的三条反馈都属实，各有一个明确的原因，其中两条不动数据就能改。**

| 反馈 | 原因 | 要不要改数据 |
| --- | --- | --- |
| 颜色、字号改的是整块，删除线改的却是选中的字 | 颜色和字号存在 Block 的 Cell 配置里，正文的字内格式只有加粗、斜体、删除线、行内代码、链接五种。自由画布上这两类按钮排在同一条工具栏里 | 要，正文 schema 加字内格式 |
| 选中文字后的工具栏在 Block 顶部或底部，不跟手 | 自由画布上格式工具放进就近工具栏，按 Block 外框定位。跟着选区走的格式气泡已经有，只在流式页出现 | 不要 |
| 鼠标环境下没有右键菜单 | 编辑区里的右键有意交给了浏览器 | 不要 |

**用一条规则统一格式的作用范围：有选区时，格式按钮只改选中的字；只选中 Block、没有进入编辑时，才改整块。** PowerPoint、Keynote、Miro 的文本框都是这样，用户不用学。

## 1. 现状

**颜色和字号是整块的。** 富文本 Block 把字号、文字颜色声明为 Cell 配置 `config.text_size`、`config.text_color`，渲染时写在最外层容器上（[builtin.tsx](../src/frame/desktop/src/app/aiworkspace/ui/blocks/builtin.tsx#L138)，[配置项](../src/frame/desktop/src/app/aiworkspace/ui/blocks/builtin.tsx#L198)）。这是[标准对象的交互改进](../design/workspace/标准对象的交互改进.md#L455) 13-9 的裁决，原意是“选中态的工具作用于对象，字内格式仍在编辑态工具中”。共享 schema 的字内格式只有 `strong`、`em`、`strike`、`code`、`link`（[richtext.basic.v1.json](../src/frame/aiworkspace/schemas/richtext.basic.v1.json#L63)），没有颜色、高亮、下划线。Ctrl+U 没有绑定。

**两类按钮混在一条工具栏里。** 自由画布的就近工具栏把编辑器工具、主要动作、快捷属性依次拼起来，编辑中也不去掉快捷属性（[CanvasView.tsx](../src/frame/desktop/src/app/aiworkspace/ui/canvas/CanvasView.tsx#L2119)）。用户选中三个字时，眼前的删除线按钮改这三个字，旁边的颜色按钮改整块，界面上没有任何区分。13-9 的原意在选中态成立，到编辑态就变成了这条反馈。

**就近工具栏按 Block 外框定位。** 它放在 Block 上方 8 px，上方放不下时放到下方（[tools.tsx](../src/frame/desktop/src/app/aiworkspace/ui/canvas/tools.tsx#L200)）。Block 越高，选区离工具栏越远。格式气泡 `FormatBubble` 紧贴选区上方，菜单打开时保持焦点，滚动时跟随（[EditorMenus.tsx](../src/frame/desktop/src/app/aiworkspace/richtext/EditorMenus.tsx#L161)），但显示条件里有 `!inNearToolbar`（[RichTextEditor.tsx](../src/frame/desktop/src/app/aiworkspace/richtext/RichTextEditor.tsx#L760)），所以自由画布和整页文档视图里都不出现。

**右键交给了浏览器。** 流式页和自由画布都跳过编辑区内的右键（[FlowSurface.tsx](../src/frame/desktop/src/app/aiworkspace/ui/canvas/FlowSurface.tsx#L321)，[RenderHost.tsx](../src/frame/desktop/src/app/aiworkspace/ui/canvas/render/RenderHost.tsx#L1345)），注释写的理由是浏览器菜单有拼写和粘贴。但编辑器关掉了拼写检查（[RichTextEditor.tsx](../src/frame/desktop/src/app/aiworkspace/richtext/RichTextEditor.tsx#L245)），浏览器菜单在这里只剩复制、粘贴这几项，格式、链接、批注都不在里面。

## 2. 方案

### 2.1 格式作用于选区

- **正文新增三种字内格式：文字颜色、背景高亮、下划线。** 下划线绑 Ctrl+U。
- **Block 的颜色和字号保留，含义改成默认值。** 没有单独设色的字用 Block 的颜色，单独设过色的字用自己的。旧数据不用迁移，显示不变。
- **同一个颜色按钮，按当前选中的东西决定改哪里。** 编辑中有选区，改选中的字。编辑中只有光标，改接下来输入的字，和加粗一致。只选中 Block，改整块。色板里的“默认”在选区上是取消单独设色。
- **字号先不做成字内格式，编辑态的工具栏里去掉整块字号按钮。** 编辑中要放大文字用工具栏第一项的段落类型（正文、标题 1–3）。整块字号留在选中态的工具栏和属性面板。理由见 §4 的 D1。
- **色板沿用现有两组**（[tools.tsx](../src/frame/desktop/src/app/aiworkspace/ui/canvas/tools.tsx#L22) 的 `ink` 和 `fill`），不给任意取色。文字颜色 7 种：`red`、`orange`、`ochre`、`green`、`blue`、`purple`、`gray`。高亮 8 种：`yellow`、`orange`、`red`、`purple`、`blue`、`teal`、`green`、`gray`。
- **正文里存色名，不存十六进制。** 深浅主题各配一套实际颜色，高亮在深色主题下不会变成浅底浅字。Block 的 `config.text_color` 仍是十六进制，不改。

加字内格式的波及面：

| 位置 | 现状 | 要做的事 |
| --- | --- | --- |
| 共享 schema | Rust 内核和前端都从这份 JSON 读字内格式（[richtext.rs](../src/frame/aiworkspace/core/src/richtext.rs#L321)，[schema.ts](../src/frame/desktop/src/app/aiworkspace/richtext/schema.ts#L160)），Loro 的文本样式也由它生成 | JSON 加三项，颜色和高亮的属性是色名，取值限定在色板内。`markDom` 加各自的 DOM 写法。两端的校验会自动跟上 |
| 格式版本 | 现为 1.5（[model.rs](../src/frame/aiworkspace/core/src/model.rs#L68)）。1.5 是 12-29 为正文插图升的，还没有进过正式版的 tag | 并入 1.5，目标是赶在 1.5 发布前合入。1.5 先发布了就升 1.6 并登记 `readers.toml`。旧内核遇到不认识的字内格式会拒绝整篇正文，所以必须跟格式版本走 |
| Markdown | 输出时不认识的字内格式只留文字（[markdown.rs](../src/frame/aiworkspace/core/src/markdown.rs#L552)），输入时行内 HTML 当普通文字（[markdown.rs](../src/frame/aiworkspace/core/src/markdown.rs#L428)）。源码模式把改过的段落整段换成重新解析的结果（[markdownSource.ts](../src/frame/desktop/src/app/aiworkspace/richtext/markdownSource.ts#L296)） | 内核双向支持三种写法：`<u>文字</u>`，`<mark>文字</mark>`（黄色以外写 `<mark style="background:teal">`），`<span style="color:red">文字</span>`。输出写色名。输入时色板以外的颜色值取色板里最接近的一种。白名单以外的行内 HTML 仍当普通文字。不做的话，在 Markdown 源码模式里改过的段落会丢掉颜色和下划线 |
| WebSDK | `buckyos aiws text` 有自己的一份 Markdown 解析（`buckyos-websdk/src/aiws_write.ts`） | 同步支持新写法，两仓一起合 |
| 粘贴 | 外部 HTML 的加粗、斜体、删除线、链接会带进来 | 下划线照带。颜色和高亮只认 AIWS 自己复制出去的内容，不认外部网页和 Word 的，否则浅色页面上复制的黑字在深色主题下看不见 |
| 静态显示、打印 | 按 schema 生成 DOM（[RichTextEditor.tsx](../src/frame/desktop/src/app/aiworkspace/richtext/RichTextEditor.tsx#L889)） | 自动生效，深色主题和打印各验一次 |
| Agent 手册 | `aiworkspace_template_dev/references/content.md` 讲正文写法 | 按 AGENTS.md 的联动表补新写法 |

### 2.2 工具栏跟着选区

- **自由画布和整页文档视图也显示格式气泡。** 条件改成：有非空选区，且不是触摸输入。组件、焦点保持、滚动跟随都是现成的。
- **气泡放字内格式：加粗、斜体、下划线、删除线、行内代码、颜色、高亮、链接、批注。** 段落类型、列表、插图、Markdown 模式留在就近工具栏。就近工具栏相当于传统编辑器顶上那条固定工具栏，只有光标没有选区时也能用。流式页没有就近工具栏，气泡保持现在的全量。
- **松开鼠标后再出现。** 现在选区每变一次气泡就重新定位，拖选过程中会跟着跑并挡住正要选的字（按代码推断）。
- **选区在 Block 第一行时气泡放到选区下方**，避免和就近工具栏叠在一起。
- **手机不变。** 键盘上方已有格式条（[FormatBar.tsx](../src/frame/desktop/src/app/aiworkspace/ui/phone/FormatBar.tsx)）。

### 2.3 右键菜单

- **鼠标右键在编辑区里打开自己的菜单。** 复用画布的 `ContextMenu` 和把工具项转成菜单项的 `asMenuItem`（[tools.tsx](../src/frame/desktop/src/app/aiworkspace/ui/canvas/tools.tsx#L137)）。格式工具仍是一份声明，多一处消费，不另写一套。
- **内容按指针下的东西给。**

| 指针下 | 菜单项 |
| --- | --- |
| 文字 | 剪切、复制、粘贴、粘贴为纯文本；加粗等字内格式、颜色、高亮、清除格式；段落类型和列表；添加链接；批注 |
| 链接 | 打开、修改、取消链接，后面接文字的菜单 |
| 插图 | 现有的图片工具：宽度、说明、替换、上移、下移、删除 |
| 任何位置的最后一项 | “文档块”子菜单，即 Block 自己的菜单（复制、删除、锁定等），不用先退出编辑 |

- **右键不打乱选区。** 点在选区内保留选区，点在选区外先把光标移过去。
- **Shift+右键仍出浏览器菜单**，Firefox 本来就是这样。Shift+F10 和菜单键同样打开自己的菜单，选中 Block 时已经支持（[CanvasView.tsx](../src/frame/desktop/src/app/aiworkspace/ui/canvas/CanvasView.tsx#L1894)）。
- **触摸长按不接管。** 系统的选词手柄和系统菜单保留。
- **“粘贴”复用画布空白处菜单的做法**（[CanvasView.tsx](../src/frame/desktop/src/app/aiworkspace/ui/canvas/CanvasView.tsx#L1694)）。浏览器拒绝读剪贴板时，提示按 Ctrl+V。

## 3. 顺序

1. **气泡和右键菜单。** 只改 Desktop，不动数据和协议，解决后两条反馈。
2. **字内颜色、高亮、下划线。** 改 schema、内核、WebSDK 和手册，并入格式 1.5，解决第一条反馈。合入时把编辑态的颜色按钮切到选区，字号按钮移出编辑态工具栏。
3. **顺带看到的缺口，不在这次反馈里。** 富文本没有段落对齐（形状文字有），没有“清除格式”，docx 导入只映射加粗、斜体、删除线（[docx.ts](../src/frame/aiworkspace/import-office/docx.ts#L60)）。做完前两步再排。

## 4. 裁决（2027-01-01）

owner：“待定实现都按你的建议吧”。五项都按建议定下，已写进 §2 和 §3。

| 编号 | 问题 | 结论 | 理由和代价 |
| --- | --- | --- | --- |
| D1 | 字号要不要也做成字内格式 | 不做。编辑中用段落类型（正文、标题 1–3），整块字号留在选中态 | 任意字号在 Markdown 里没有自然的写法，Agent 读写正文都走 Markdown。用户会拿大号字当标题，文档卡片和目录认不出来。代价是画布上做海报式排版时，一行里不能有一个大字。第 2 步上线后还有人提再议 |
| D2 | 新格式的 Markdown 写法 | 行内 HTML 白名单：`<u>`、`<mark>`、`<span style="color:…">` | 人和模型都认识，别的工具导出的 Markdown 也这样写。没有选花括号属性 `[文字]{color=red}`，它只有我们自己认 |
| D3 | 颜色存色名还是十六进制 | 存固定色板的色名 | 深浅主题可以各配一套颜色。代价是和 `config.text_color` 的十六进制不一致。Markdown 和导入里写了别的颜色时取色板里最接近的一种，外部粘贴不带颜色 |
| D4 | 右键是否完全接管 | 接管，Shift+右键留给浏览器 | 损失是浏览器扩展加在右键里的项（翻译等）要多按一个 Shift |
| D5 | 第 2 步是否赶在格式 1.5 发布前合入 | 以此为目标，赶不上就升 1.6 | 赶上可以少升一次格式版本 |

D3 里“别的颜色取最接近的一种”是落实时补的细节，owner 没有单独看过。

## 5. 验收要点

- 自由画布上双击进入正文，拖选三个字，松开后气泡出现在选区旁。点红色，只有这三个字变红，回读正文里这三个字带颜色格式。
- 退出编辑，选中 Block 改成蓝色，其余文字变蓝，这三个字仍是红色。
- 切到 Markdown 源码，在同一段里改一个字再切回，红色和下划线都还在。
- 从外部网页复制带颜色的文字粘进来，不带颜色，加粗和链接还在。
- 用 `buckyos aiws text` 写入含 `<u>`、`<mark>`、`<span style="color:red">` 的 Markdown，显示为下划线、黄色高亮、红字；再读出来写法不变。写 `color:#ff0000` 时落到色板的红色。
- 切到深色主题，带颜色和高亮的字都能看清。
- 在选区内点右键，菜单出现在指针处，选区不变；选“删除线”只作用于选区。Shift+右键出浏览器菜单。
- 手机上长按选词和键盘上方的格式条与改动前一致。

## 6. 实施记录（2027-01-01）

第 1、2 步都已实现，第 3 步的缺口没有做。owner 当天说做完就提交并推送到 main：buckyos 基于 `969d56023`，buckyos-websdk 基于 `bacdda7`（0.7.240），两仓各一个提交。WebSDK 没有改版本号，也没有发 npm。

### 6.1 做了什么

| 方案 | 落点 |
| --- | --- |
| §2.2 气泡 | `richtext/RichTextEditor.tsx`：自由画布和整页文档视图里，气泡只放字内格式、链接和批注，段落类型、列表、插图、Markdown 仍在就近工具栏；流式页保持全量。按下鼠标到松开之间不显示。`EditorMenus.tsx`：上方放不下或会盖住工具栏时放到选区下方 |
| §2.3 右键菜单 | `RichTextEditor.tsx` 的 `openMenu`、`menuItems`；自由画布和流式页由 `CanvasView.tsx` 的菜单承接并在末尾加“文档块”，整页文档视图和记录正文里编辑器自己画。工具项经 `asMenuItem` 转成菜单项，没有另写一套 |
| §2.1 三种字内格式 | `schemas/richtext.basic.v1.json` 加 `text_color`、`highlight`、`underline`，颜色属性带 `values`（色板里的色名），`richtext.rs` 校验取值；`schema.ts` 的 DOM 是 `<span data-text-color>`、`<mark data-highlight>`、`<u>`；`aiworkspace.css` 按主题给 `--aiws-ink-*`、`--aiws-hl-*` 两套颜色 |
| 颜色按钮的作用范围 | 编辑中的“文字颜色”“背景高亮”改选区或接下来输入的字；Block 的 `text_size`、`text_color` 两项加了 `selectedOnly`，自由画布上编辑时不再出现在就近工具栏 |
| Markdown | `core/src/markdown.rs` 双向支持 `<u>`、`<mark>`、`<span style="color:…">`；`buckyos-websdk/src/aiws_write.ts` 同样的写法和同一张换色表 |
| 格式版本 | 并入 1.5。带这三种格式的正文和带插图的一样：导出、快照写 1.5（`materialize.rs`），协议 1.4 及更早的编辑器不能对它 `richtext.apply_update`（`plan_richtext.rs`） |
| 文档和手册 | `doc/zh_CN/aiworkspace.md`、`src/frame/aiworkspace/README.md`、`design/workspace/标准对象的交互改进.md` 13-9、`aiworkspace_template_dev/references/content.md`、`buckyos aiws text` 的帮助 |

### 6.2 落实时自己定的细节

下面这些方案里没有写，或和方案的字面不完全一样，owner 没有单独看过。

- **“清除格式”做了。** §2.3 的文字菜单里列了它，§3 第 3 条又把它算作缺口。实现是去掉选区里除链接以外的全部字内格式。
- **最接近的颜色按色相分段取。** 很暗或饱和度很低的取 `gray`，其余按色相落到红、橙、黄（文字色是黄褐）、绿、青（只有高亮有）、蓝、紫。认 `#rgb`、`#rrggbb`、`rgb()` 和 26 个 CSS 颜色名。`<mark>` 的底色读不出来时当黄色；`<span>` 读不出颜色时整段保持原文。内核和 WebSDK 各有一份同样的表，两边的用例用同一组输入。
- **schema 里字内格式的顺序改了**，颜色和高亮排在最外层。这样删除线、下划线的线跟字的颜色走。
- **复制到别的应用不带颜色。** 复制出去的 HTML 只有 `data-text-color`、`data-highlight`，没有写 `style`。粘回 AIWS 颜色还在，粘到 Word 是黑字。
- **手机的格式条多了下划线、文字颜色、背景高亮三个按钮。** 格式条显示的就是编辑器的工具清单，新格式在手机上也要能用。§2.2“手机不变”说的是不加气泡，这一点没变。
- **气泡的“不是触摸输入”只用在有别处放工具的地方。** 流式页在触摸屏电脑上仍出气泡，和改动前一样。
- **右键菜单是平铺的一长列**（文字上 17 项，颜色、高亮、段落类型、列表、文档块是子菜单）。
- **Markdown 输出把同色的相邻文字包在一对标签里**，里层的下划线等嵌在其中：`<span style="color:red">红<u>线</u></span>`。
- **焦点回到正文时，当场撤掉“保持的选区”。** 焦点在菜单、链接面板里时，编辑器把选区标成“保持”，好让它继续显示。从调色板选色，焦点会经过气泡按钮再回到正文，这个标记原来要到下一拍才撤，撤的时候会把选区重新写回页面，这中间按下的方向键就被盖掉了（回归时机器负载高，12 次里出现 1 次）。现在焦点由按键或工具带回时当场撤；由鼠标按下或手指带回时仍然延后，因为那一下还要放光标。

### 6.3 验证

- 新增 `src/frame/desktop/tests/aiworkspace/richtext-menus.spec.ts`，11 条，对真实内核跑：WM01 气泡（松开后出现、第一行放下方、不盖工具栏），WM02–WM04 右键菜单（选区不变、格式只作用于选区、链接和插图、粘贴和被拒绝时的提示、Shift+F10），WM05 整页文档视图，WM06 颜色作用范围（选区、接下来输入的字、整块、“默认”），WM07 Markdown 源码模式来回，WM08 外部粘贴不带颜色，WM09 深浅主题的对比度，WM10 打印，WM11 流式页。§5 的验收要点都有对应的用例。
- 内核：`markdown.rs` 的 `underline_highlight_and_colour_are_inline_html`，`richtext.rs` 的 `underline_and_colours_roundtrip_through_crdt`，`core/tests/richtext_image.rs` 的 `words_underlined_or_coloured_are_of_the_same_format_as_pictures`。
- WebSDK：`tests/aiws_write.test.ts` 新增一条。另外用 `textAppend`（`buckyos aiws text append` 用的就是它）生成操作，提交到真实内核再读回：写法不变，`#ff0000` 落到 `red`，页面上显示为下划线、高亮和红字。
- 文首标了“按代码推断”的那一处（拖选时气泡跟着跑）没有在旧版本上单独复现；新行为由 WM01 覆盖。
- 回归用最终代码跑了 AIWS 里和正文、画布、手机、打印有关的 22 个 spec，共 216 条。对预构建包跑：198 条通过，7 条跳过，11 条失败。跳过的是 `richtext-session`，它只能对开发服务器跑，补跑 7 条全过。失败的 11 条里：
  - 8 条在基线 `969d56023` 上同样失败，和这次改动无关：`canvas:332`、`clipboard` CB-05、`editor-panels` EP-01 和 EP-03、`objects` OX14、`phone:66/174/299`。
  - 2 条（`canvas` UI10、`clipboard` CB-15）要从开发服务器取源码模块，对开发服务器补跑通过。
  - 1 条是 `objects` OX10：按 End 之后，气泡要等浏览器报出选区变化才消失，用例在这之前按测试标识取“链接”按钮，取到就近工具栏和气泡里的两个。已把它限定到就近工具栏，重跑 8 次全过。
- `cargo test`：`aiworkspace-core`（281 条）、`aiworkspace-store` 全过。`aiworkspace`（服务端）的单元测试和 29 个集成测试文件里的 26 个全过，另外 3 个文件各有一处失败：`device_macros` 的 `a_finished_step_is_read_back_after_an_upgrade_changed_its_command`、`device_real`、`notices` 的 `discussions_notify_only_their_own_participants`。撤掉这次的内核改动后它们同样失败，是主干 `969d56023` 上已有的问题，没有在这次处理。
- WebSDK 的 jest 全过（1778 条）。Desktop 的 `tsc -b`、ESLint、`vite build` 通过。

### 6.4 没有验证的

- `buckyos aiws text` 命令本身没有在真实 Zone 上跑。本机 Zone 的内核是旧的，不认新格式，要等这两个分支一起部署。
- 没有在真机上试：触摸屏电脑、iOS 和 Android 上的长按选词，Firefox 和 Safari 的右键。用例只跑了 Chromium。
- 打印只验了打印页的样式（颜色、底色按原样输出），没有出一份真的 PDF 看。
- `buckyos-build.py` 的整体构建没有跑。`doc/` 下其它语言的译文没有重新生成。
- 焦点回到正文后 20 毫秒内按下的移动光标的键，仍可能被 ProseMirror 自己复位一次（它在焦点回来时会把选区重写一遍）。这是上游行为，手按不到这么快，没有处理。
