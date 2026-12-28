# AIWS 悬浮 Block 机制 TODO

2026-12-12 已实施。核对基线为 buckyos `831199cb7`、buckyos-websdk `69b7183`。§6 记录版本决策和实现入口，§7 列出实测覆盖和剩余验证范围。

## 1. 交付目标

模板作者把一个已有 Block 固定到**当前画布可见区域**的某个位置。读者平移、缩放自由画布，或者滚动流式页，Block 留在原处，尺寸保持不变。取消悬浮后回到原来的位置或段落顺序。**Toolbar 始终在最上层**，绘制、点按和键盘操作都要满足这一点。

首个场景是[团队旅游模板](../src/tools/buckyos-agent/aiws-packages/team-trip/make.ts)的 `page-places`。它是流式页，已有地图 `places-map` 和表格 `places-1`。模板作者可以放一个自己画的横条到左下角，包含彩色日期段和 Plan 按钮。另一个场景是把多个控件组成的小面板整体固定到右侧。两者使用同一套定位、层级和操作规则。

本 TODO 交付定位、通用交互与样例。旅行日期如何分组、Plan 打开什么以及跨控件筛选留作后续设计（§8）。不把日期、地图或任何模板 ID 写进通用渲染器。

### 1.1 已有能力核对

下文用 `A/` 指 `src/frame/aiworkspace/`，`D/` 指 `src/frame/desktop/src/app/aiworkspace/`。先读[布局与用户状态](../design/workspace/kernel/06-布局模式与用户状态.md)、[Block 与组合控件](../design/workspace/kernel/05-Block控件与标准库.md)和 [UI 框架 PRD](<../design/workspace/BuckyOS AI Workspace UI 框架PRD.md>) §4.6、§10.2。

| 已有对象 | 今天的职责 | 在本设计中怎么用 |
| --- | --- | --- |
| `D/ui/blockui/PropertyPanel.tsx` | 属性面板能钉在屏幕上、拖动并夹在窗口内，位置是个人偏好，内容随选择变化 | 复用坐标换算、拖动和边界处理的经验。保留原有偏好 |
| `D/ui/controls/data/ControlPopover.tsx` 的 `ControlPanel` | 临时表单或菜单，电脑在锚点旁，手机用底部面板，打开会暂停画布手势 | 继续用于临时操作。常驻悬浮层不能一直调用 `useOverlayMounted(true)` |
| `D/ui/blocks/registry.ts` 的 `ToolbarItem.kind = "panel"` | 就近工具栏按钮弹出的内容 | 继续走宿主菜单系统 |
| [hello-board](../src/frame/aiworkspace/examples/hello-controls/controls/hello-board/component.json) | 一块带标题、装有真实卡片的 `composite` 面板 | 用作组合面板验收件。内部的 `fixed` 只决定孩子在容器内的位置 |
| `D/ui/framework/config.ts` | 配置宿主工具区及已注册动作 | 保持原义。自定义条的外观由 Block 提供 |

核对了 `A/controls/{core.json,catalog.ts}`、`D/ui/controls/registerControls.ts`、`D/ui/blocks/{registerAll.ts,builtin.tsx}`。当前内置目录没有名为 `panel` 且能由模板设置屏幕位置的标准 Block。若后续找到另一个面板实现，先查它是 Cell、组合控件还是宿主 UI。前两类按下文整体悬浮，宿主 UI 继续沿用个人偏好。无需先发明一个新的 `panel` 类型。

## 2. 定位属于 Block 在父节点下的布局

在树边 `placement` 上增加一个可选的 `viewport` 对象。形态沿用现有 `buckyos.cell` 或 `buckyos.container`，ID、父子关系、数据绑定、定义、事件、权限及 `order_key` 都保留。这样 `doc.outline` 能一次给出分层所需的信息，删除、复制、撤销也有明确的归属。Surface 无需再维护一份 Block ID 清单，扩展自己的 `config_schema` 也不用认识定位字段。

下面是把流式页上已有的独立控件固定到左下角的一条操作。示例假设这个 Block 原先没有 `placement`，且当前 `struct_rev` 为 17。

```json
{
  "op": "tree.place",
  "entity_id": "trip-days",
  "expect": { "rev": 17 },
  "placement": {
    "viewport": {
      "anchor": "bottom-left",
      "dx": 16,
      "dy": 12,
      "w": 336,
      "h": 56,
      "role": "toolbar"
    }
  }
}
```

自由画布上一个已有面板的 `placement` 可以同时保留原始几何。这里面板在文档中的原位置为 (420, 160)，悬浮时显示在右上角。

```json
{
  "x": 420, "y": 160, "w": 360, "h": 480,
  "viewport": {
    "anchor": "top-right", "dx": 12, "dy": 12,
    "w": 320, "h": 400, "role": "block"
  }
}
```

| 字段 | 首版约定 |
| --- | --- |
| 外层普通 `placement` | 原值整体保留，沿用已有校验，包括允许的 `auto` 和旋转。原值为空时可以只有 `viewport`。自由画布新建悬浮对象时由创建方同时给出普通几何，方便还原 |
| `anchor` | 必填，`top-left`、`top-right`、`bottom-left`、`bottom-right`。首版只做四角 |
| `dx`、`dy` | 缺省为 0，有限非负数，从指定角沿两边向内量，单位 CSS px。右锚点的正 `dx` 向左，下锚点的正 `dy` 向上 |
| `w`、`h` | 必填，有限正数，单位 CSS px，表示希望得到的外框尺寸。屏幕适配后的值只在当前窗口使用 |
| `role` | 缺省 `block`，另一个值为 `toolbar`。只决定层级和避让优先级，不授予任何执行能力 |

拒绝未知字段、非法枚举、负偏移、非正尺寸、视口几何中的 `auto`、旋转、任意 `z` 和 CSS。只含部分普通几何也拒绝。无 `viewport` 的旧值完全保持原语义。取消悬浮时删掉该字段，外层没有剩余几何就写 `placement: null`。不能把屏幕坐标当成世界坐标写回。

共享的只有锚点、期望几何和角色。实际矩形、当前焦点、局部滚动、拖动预览和临时避让都属于窗口。业务选择按原控件的个人状态保存。打开、换设备、缩放、切屏都不产生布局提交。

### 2.1 哪些对象能悬浮

- 限当前 Surface 的直接孩子，自由和流式两种 Surface 均可。首版允许的 Cell 视图为 `html`、`declarative`、`label`、`shape`。容器允许 `todo`、`calendar`、`map` 及 `composite`。先跑通独立扩展，再验收组合面板。选择独立控件或面板只影响框内内容，不改变定位协议。
- 组合面板以根为单位。子节点仍在原 slot，由面板内部布局处理，不能另设 `viewport` 脱离父级。内部滚动、投影、标题、事件冒泡和可见性沿用组合控件契约。
- 首版排除自由分组、Frame、PDF Frame、脑图、手写笔迹、连接线、投影节点、数据源和系统节点。普通 Cell 也须能以独立矩形呈现。支持清单集中维护并用 Rust/TS 同一组用例核对，避免 UI 能选、服务拒收。
- 不允许跨坐标系的连线。固定前若该根或后代与外界已有端点绑定，拒绝并说明需先解除哪类绑定。创建或修改连线、移动子树时同样检查。只在同一组合面板内部的关系由原控件处理。不得静默删线或泄露无权读取的端点信息。

## 3. 可见区域与层级

### 3.1 坐标和避让

定位基准取当前窗口的 `.aiws-canvas-main` 内容矩形。它随 AIWS 窗口和侧栏改变，排除宿主安全区、手机标题栏和键盘遮挡。用该元素的局部 CSS 坐标，禁止以浏览器整个 `window`、文档滚动量、画布相机或地图相机为坐标原点。一个窗口中的悬浮项不能伸进另一个窗口。

1. 计算安全矩形 `[L,T,R,B]`，最大尺寸夹到可用宽高。左下角的初始位置为 `x = L + dx`、`y = B - dy - h`。右侧锚点用 `R - dx - w`，上侧锚点用 `T + dy`。最后夹回安全矩形。例，安全矩形为 `[0,0,1000,700]`，§2 横条在 `(16,632)`。
2. 用**实际可见的**常驻工具栏、状态栏、App 模式退出入口的矩形作为障碍，取按钮或面板实体的边界，忽略铺满一整边的透明容器。已扣掉的安全区不重复扣。按工具条优先、同级上层优先依次放置，候选位置先试原位，再试沿锚边向内横移、纵移及两者组合，离障碍留 8 px。取能容纳的最小位移，平局先横移。已放置的悬浮项也算障碍。
3. 空间不足时优先保住工具条。按可用间隙收窄或降低外框，内容响应式重排，超出部分在框内滚动，文字不随相机缩小。确实放不下时允许同类重叠，按 §3.2 命中，提供“视图 → 悬浮对象”列表定位、临时收起和恢复。若连可操作的区域都没有，收进该列表，保留键盘和手机入口。App 模式下也应有恢复途径，不能留下永久点不到的对象。
4. 窗口、侧栏、横竖屏、软键盘和常驻工具区尺寸变化触发重算。就近工具栏、菜单等短暂浮层直接盖在上面，避免指针移入或选择变化时整条跳开。画布平移、缩放和页面滚动不触发重新定位或 HTML 重挂载。

### 3.2 Toolbar 永远在上面

常态由上到下，先命中上层。模态对话框、系统授权、阻断性告警及其遮罩仍由宿主独占焦点，背景工具栏不可穿透操作。

| 顺序 | 内容 |
| --- | --- |
| 最高的宿主交互层 | 当前可见的系统 toolbar，包括主栏、协作栏、左侧工具栏、情境栏、就近工具栏、手机格式栏及它们的展开菜单。保留状态区、告警和退出入口 |
| 文档最上层 | 自定义 `role: "toolbar"` 悬浮条。即使另一个悬浮面板被选中、拖动或“置顶”，工具条也在它上面 |
| 普通悬浮层 | 其他悬浮 Block、组合面板及其设计态边框和手柄 |
| 画布内容 | 自由画布世界、流式正文、普通选框和辅助线 |

同级沿用兄弟节点的绘制顺序，`order_key` 靠后的在上，同值沿用树的稳定次序。“置顶”只在本级生效，不能通过模板设置任意层级。浮动条和普通悬浮项各有独立的 CSS 堆叠上下文，内容、手柄和内部滚动区不能越界抢点击。已有宿主弹窗和菜单统一由宿主管理，普通 Block 不能自行申请顶层 Portal。

**容易漏掉的一点**：`D/aiworkspace.css` 的 `.aiws-canvas` 已有 `isolation: isolate` 和 `z-index: 0`，而 `D/ui/canvas/render/RenderHost.tsx` 在其内部调用 `renderNear`。若把悬浮层挂在画布外面，仅调大 `.aiws-near` 的数字无法保证层级。把就近工具栏等需要越过悬浮层的宿主 UI 提到同一窗口的工具栏层，或用指向该层的 React Portal，保留原 React 上下文、锚点坐标和焦点处理。流式标题工具、手机格式栏和菜单也逐一核对。用实际遮挡点的点击验证。

## 4. 挂载、输入和编辑

- **只挂一次。** 在 `D/ui/canvas/CanvasView.tsx` 的 `mainRef` 内，与 `RenderHost`、`.aiws-flow-host` 同级放悬浮层，留在现有 Store、预算及 `RunModeContext` 下。根容器 `pointer-events: none`，实际可操作矩形恢复命中。不要给每个 Block 加全屏遮罩。悬浮 HTML 的 CSS 只作用在自己的 iframe 内。
- **先分流，再布局。** 从 outline 分出普通根和悬浮根，保留完整实体树。自由画布在 `layout.ts` 和 `useSurfaceLayout.ts` 构造世界矩形及索引前排除悬浮子树，检查 fit、框选、吸附、命中、缩略图和路径取景。流式页在 `flowOps.ts`、`FlowSurface.tsx` 的正文、阅读顺序、拖放目标和尾部续写里排除它。不能只靠 CSS 隐藏第二份实例。原始 `order_key` 仍参与树操作的合法排序。
- **复用渲染器。** Cell 走 `BlockHost` / `useBlockContext`，给实际框尺寸、完整细节和正确的当前模式。数据控件参考 `D/ui/controls/data/DataFlow.tsx` 的尺寸观察和 `zoom=1`。组合面板以外框为局部视口，复用 `A/controls/composite.ts` 的求解和 `D/ui/controls/composite/` 的呈现。面板内原有可见性、预算和权限检查保留。不得把所有悬浮对象渲染成新的 HTML 类型。
- **操作。** 运行态交给控件自身。按钮、表单、滚动、触摸和拖动不传给背后的地图或画布。已开始的拖动通过 pointer capture 正常结束，处理 `pointercancel`、失焦和卸载。悬浮层空隙仍能平移、画笔和缩放。键盘焦点在输入框、菜单或 iframe 时不触发画布删除、粘贴等快捷键。Tab 可进入、离开，Esc 先关局部弹层，再退出编辑或选择。菜单关闭后焦点回到触发处。
- **设计。** 桌面 Block 的菜单和属性面板提供“固定到视口…”、“取消悬浮”、角、偏移、尺寸及“作为工具栏”。设计态先选中，边缘手柄移动或调整尺寸，方向键微调，Esc 取消。拖动中只改预览，松手提交一次。用原偏移加本次手势增量换算新偏移，避让导致的位移不得反写。平时不给自定义条额外套标题、底色、边框。手机沿用 `D/ui/shell/shellContext.ts` 的模式规则，自由画布查看时只使用和临时收起，允许编辑布局的流式页从菜单进入数值编辑，不依赖 hover。
- **找回。** “悬浮对象”按实际层级列出当前页可见且有权读取的实例，支持仅在本窗口临时收起、恢复。受遮挡项可从列表直接打开属性。深链与大纲定位悬浮对象时显示并聚焦它，不移动相机或滚动正文。App 模式隐藏工具区时，仍有悬浮项被收起才显示一个可访问的恢复按钮，不授予管理权限。
- **安全与失效。** 复用 `D/ui/extensions/HtmlBlockHost.tsx` 的可信判断、显式启动、运行预算、错误边界与快照回退。悬浮本身不让脚本自动获得运行资格。宿主接管定位，不要求扩展碰父窗口 DOM。失去读取权限、删除、切换 Surface 或关闭窗口时移除实例及监听器，清理焦点和手势。定义缺失或控件崩溃时只在本框内降级，仍可从宿主取消悬浮。

| 场景 | 首版建议 |
| --- | --- |
| 画布编辑、查看、App 模式 | 在当前 Surface 显示。是否响应业务事件遵守设计态、运行态和权限。隐藏系统工具区不连带隐藏模板自带的条 |
| 数据模式、其他 Surface、单控件页、全屏展开 | 不叠加来源页的悬浮层。回到原画布恢复 |
| 路径编辑、放映、回放、打印、PDF、缩略图 | 首版省略悬浮子树，不出现在原世界位置，不参与分页和边界计算，不为它启动脚本。后续若要显示需单独定义策略 |
| 工作区包、Clone、模板导出和实例化 | 保留实体、子树、定义和共享定位。不携带临时几何、收起状态或个人筛选 |

## 5. 结构操作与兼容

1. 所有写入沿用 `entity.create`、`tree.place`、`tree.move`、`tree.clone`。编辑布局需相应父级的 `structure`，遵守原有目标权限、锁和只读约束。特别检查仅有 `comment` 时对自有便签的例外，不能借它建立或修改悬浮项。以服务端校验为准。普通使用者切换日期不需要布局写权限。
2. `tree.place` 写完整 placement，使用读到的 `expect.rev = struct_rev`。单改 `order_key` 不动 placement。撤销恢复旧值或 null。拖动中远端改了同一结构，取消预览、刷新并提示冲突。不得用最新读取的版本号强行覆盖他人的位置。
3. 同页复制保留悬浮角色，副本按原锚点向内错开，复制普通子节点不继承祖先的悬浮身份。跨页移到另一个 Surface 时显式传递完整 placement。移入普通容器、成组或接入外部连线前，先提示取消悬浮，可与后续操作合为一次可撤销提交。无效组合在内核拒绝。删除走原有子树规则。切换布局不更换实例 ID。
4. 用 workspace 模板验证新建，用 canvas 模板验证追加到现有工作区。布局跟随实体，不能另建依赖旧 ID 的索引。检查 `A/store/src/template.rs` 的 `template_add` 以及 `A/core/src/plan.rs` 的 clone 和导入路径，确保 ID 重写、slot、内部绑定和外部数据引用保持原语义。前端剪贴板尤其要检查 `D/ui/canvas/clipboard.ts`，不能把悬浮项当作普通世界矩形重新生成。
5. **版本是实施的第一步。** 当前 `check_placement` 严格限制键名，旧内核会拒绝新字段。按[兼容契约](../design/workspace/kernel/01-兼容与文档格式.md)先做新旧读写矩阵。基线 PROTOCOL 为 1.2，以 1.3 声明新写法，继续支持旧请求。未确认服务和本地 WASM 支持时禁用新写法，明确提示版本原因。旧编辑器重写几何时不得静默丢失悬浮信息，需测试版本门控。
6. `TreeEdge.placement` 已通过 JSON 存储，仍须独立验证旧版能否导入新快照、重放新操作。旧版不能安全忽略的内容按 FORMAT 规则显式升版，提供旧包读取路径。若落盘格式变化，按仓库 `AGENTS.md` 同步版本、`src/kernel/node_updater/readers.toml`、reader 转换和上一个正式版升级测试。不得改写历史不可变快照。未使用悬浮能力的文档不因打开而批量改写。

实现时特别留意当前 `plan.rs` 中三条路径的差异。

| 操作 | 已有语义与需要补的保护 |
| --- | --- |
| `tree.place` | 省略 placement 只调顺序，显式传值会整块替换。旧协议写入者尝试替换已有悬浮几何时，返回明确的版本错误，避免误取消 |
| `tree.move` | 当前省略 placement 会清空原几何。移动悬浮根时要求新客户端明确给出目标布局，旧协议拒绝这类移动。不能靠省略字段隐式脱离悬浮层 |
| `tree.clone` | 当前省略或传 null 都会回退到源 placement。复制进不支持悬浮的父容器时，显式给普通几何或先复制到 Surface 再解除悬浮后移入，不能把 null 当作清除开关 |

## 6. CodeAgent 实施清单

按依赖顺序完成，每项提交时在此补上实际文件、用例和结果。§2–5 是建议的首版契约，涉及版本、范围或行为的调整先记录原因并同步测试。

- [x] **T0 基线与版本**。记录旧版 fixture、权限和格式矩阵，决定 §5 的版本门控。核对 `A/core/src/{model,plan,materialize,replica}.rs`、`A/store/src/{docdb,schema}.rs`、`D/api/types.ts`、`src/kernel/buckyos-api/src/aiworkspace_client.rs`、相邻 `buckyos-websdk/src/{aiws_schedule,aiws_write,aiws_bind}.ts`。确认实际使用的版本和生成源。
- [x] **T1 契约与校验**。扩展 `A/controls/placement.ts` 的 `StoredPlacement`、`A/schemas/commit-request.schema.json` 及内核 `PlaceRules` / `check_placement`。区分可持久化布局与数值世界矩形。覆盖 create/place/move/clone、端点反向绑定、权限、撤销、导入、离线重放。读回 `doc.outline` 与 `doc.read` 核对。
- [x] **T2 布局与分层**。在 `D/ui/canvas/` 做纯函数分流和避让，覆盖四角几何、顺序、屏幕收窄。完成两类画布的排除逻辑，处理打印与放映的独立入口，保留完整数据树。
- [x] **T3 独立控件与 toolbar**。接入悬浮层、预算和输入路由。核对 `CanvasView.tsx`、`render/RenderHost.tsx`、`D/aiworkspace.css`、`D/ui/{framework,phone,blockui}/`。先用一个真 HTML 或声明式控件完成“流式页滚动、自由画布缩放、工具栏可点”的端到端测试。
- [x] **T4 面板**。接入数据控件和组合控件。以 hello-board 的两张真实子卡片验证布局、交互、折叠或滚动、撤销、复制及销毁。核实 `fixed` 子布局不会被解释为屏幕定位。
- [x] **T5 编辑与恢复**。统一菜单、属性、键盘、触摸、列表、深链、拖动与调整尺寸。文案走 `src/frame/desktop/src/i18n/aiworkspace/`。验证只读、锁定、冲突和手势取消。
- [x] **T6 交付链路**。补独立测试模板，覆盖新建、追加、导出、克隆、离线编辑和重连。验证 CLI/SDK 创建和移动时不丢字段。重建 WASM，核对实际分发产物。此任务不改预装的 team-trip 包。
- [x] **T7 文档与回归**。按改动更新 UI 框架 PRD、kernel 05/06、`A/README.md`、`D/README.md`、`doc/zh_CN/aiworkspace.md`、`sdk/zh_CN/app-aiws-extension.md`。核对 `src/apps/jarvis_agent/agent/cmd_skills/` 下的 `aiworkspace_template_dev` 及 `aiworkspace_run`，说明更新或无需更新的依据。附上 §7 结果和未验证项。

### 6.1 实施记录

| 项目 | 文件、验证与结论 |
| --- | --- |
| T0 | 取 `831199cb7` 的 core、controls、schemas 在隔离目录编译。用同一条 `tree.place` 验证旧 planner 在 replay 模式拒绝新字段（`INVALID_SCHEMA`），旧 `load_ops` 拒绝 1.1 内容根。旧 `dump_rows → load_rows` 能透传 JSON，无法保证正确布局。由此选用协议 1.3 和格式 1.1。见下表 |
| T1 | `A/core/src/{model,plan,types,materialize}.rs`、`A/controls/{core.json,placement.ts}`、`A/schemas/{commit-request.schema,operations}.json`。Rust 与 TS 共读 `A/fixtures/viewport/allowed.json`，`core/tests/{connector,schemas}.rs`、`store/tests/{packages,replica}.rs` 覆盖版本、权限、锁、撤销、连线、包和离线重放 |
| T2 | `A/controls/viewport{,_test}.ts`、`D/ui/canvas/{layout,flowOps}.ts` 在构造索引和阅读序前分流。`useSurfaceLayout`、`FlowSurface`、`StageCanvas` 沿用这些结果。`D/presentation/model.ts` 排除悬浮位置，`A/store/src/print.rs` 与 `store/tests/print.rs` 验证打印不收录悬浮对象 |
| T3 | `D/ui/canvas/{CanvasView,FloatingBlocks,render/RenderHost}.tsx`、`D/ui/canvas/useFloating.ts` 和 `D/aiworkspace.css`。画布内分两层，宿主就近工具栏通过本窗口 Portal 显示。复用 BlockHost、预算及 HTML 信任判断。下述 Playwright 样例验证位置、点击和输入 |
| T4 | `FloatingBlocks.tsx` 用局部尺寸求解 composite，复用 Chrome、投影、可见性、折叠和 DataFlow。hello-board 两张卡片联动，Pixel 7 上地图缩放验证通过 |
| T5 | `D/ui/{blockui/PropertyPanel,canvas/CanvasView,shell/MainMenu}.tsx`、`framework/builtin.ts`、`src/frame/desktop/src/i18n/aiworkspace/blockui.ts` 接入菜单和恢复。按手势起点的 struct_rev 提交，另一个窗口抢先修改会取消拖动。属性、复制、撤销、方向键、App 模式找回均有浏览器用例 |
| T6 | `A/examples/floating-block/` 和 `src/frame/desktop/tests/aiworkspace/floating-block.spec.ts` 提供独立样例及模板链路。`A/store/src/template.rs` 原有 ID 键重写能保留几何，slot 和绑定按实例改写。`D/ui/canvas/clipboard.ts` 和内核同页复制均向内错开 16 px。重建了 `D/wasm/` 和相邻 websdk 的分发入口，保留原工作树的两个旧 source map。预装 team-trip 未改动 |
| T7 | 已更新 UI 框架 PRD §4.6、§10.2、kernel 01/05/06、A 和 D 的 README、`doc/zh_CN/aiworkspace.md` 和 `sdk/zh_CN/app-aiws-extension.md`。模板作者会写布局，因此更新 `aiworkspace_template_dev/SKILL.md` 和 `references/content.md`。`aiworkspace_run` 只领取任务、读执行快照、运行并交付结果，其协议与权限不变 |

### 6.2 读写矩阵

| 场景 | 实际行为 |
| --- | --- |
| 1.0–1.2 请求 → 新服务 | 普通布局及只调顺序保持兼容。拒绝增加、替换、清除悬浮布局、隐式移动或继承悬浮布局创建副本，返回 `UNSUPPORTED_VERSION` |
| 1.3 请求 → 新服务 | 直接孩子可创建。调整或移动使用完整 placement 和读取时的 struct_rev。仅 comment 无权设置，锁、父级与目标 structure、版本冲突和跨层端点检查由内核执行 |
| 旧服务或旧 WASM | Desktop 沿用 session 版本不匹配提示，并检查本地 WASM 导出的 `protocol_version()`。CLI `aiws place --viewport` 检查服务版本。旧端不能安全解释新内容 |
| 1.0 在线库 → 新版服务 | 升级器先校验两库的副本并将文档标记改成 1.1。文档 schema 7、本地 schema 1 和 placement_json 列保持原样。未升级库不能直接交给新版服务。测试 `workspaces_require_current_explicit_versions_for_both_databases` 通过。原库和历史快照不改写 |
| 1.0 / 1.1 工作区包 | 新版均可读。无悬浮的内容仍产生 1.0 内容根、快照及包。导出树包含悬浮边才生成 1.1，旧版明确拒绝 |

`D/api/types.ts`、Rust model 和 `buckyos-websdk/src/aiws_schedule.ts` 分别声明协议。SDK 的 `aiws_write.ts` 提供 `placeViewport` 和带原始布局的 `move`，CLI 的 `aiws_place.ts` 负责创建。`aiws_bind.ts` 处理数据绑定，`buckyos-api/src/aiworkspace_client.rs` 透传 JSON，两者都不生成定位字段。

## 7. 验收

| 用例 | 操作及可判定结果 |
| --- | --- |
| F01 固定定位 | 同一横条放入 free、flow 两个样例。平移、缩放到 50% / 200%、滚动至页尾，工具条相对画布可见区的位置及尺寸误差 ≤ 1 CSS px。每个 ID 只挂载一次，iframe 输入不丢失，工作区 head 不因这些操作变化 |
| F02 层级 | 普通悬浮面板与自定义条重叠，面板选中、拖动、置顶均不能盖住条。再让系统工具栏、就近工具栏、情境栏和手机格式栏分别与它们重叠。在交叉点用 `elementFromPoint` 和真实点击核对，顶层动作恰好执行一次，底下计数为 0。菜单能用，模态遮罩下不会点穿 |
| F03 排版隔离 | 把普通几何放到远处再固定。fit 全部、框选、对齐和连线不再包含它。流式页不留空行，尾部续写正常。还原与撤销后位置、段落次序、子树及绑定正确 |
| F04 多窗口与小屏 | 两个窗口打开同一页，各自改变尺寸和侧栏。手机竖屏 320 CSS px、横屏、软键盘、状态栏、App 模式下，条能操作或找回，另一窗口位置和共享几何不变 |
| F05 面板和输入 | 在组合面板内编辑子卡、滚动、开菜单，地图和正文不动。在面板外平移、缩放正常。Tab、Esc、触摸取消、输入法和失焦无误删、无卡住的拖动 |
| F06 权限与并发 | 直接提交非法字段、非顶层定位、跨层连线、仅评论者设置悬浮，服务拒绝且无部分写入。两人基于同一修订移动，后提交者不能覆盖。一次拖动仅一条可撤销提交 |
| F07 运行与回退 | 未信任 HTML 不因悬浮自动运行。预算耗尽、定义缺失、渲染异常时能恢复。切页、删除或撤权后无旧框、残余手势和重复订阅。离线重连结果与在线一致 |
| F08 数据交付 | 新建模板实例、两次追加不同种子、Clone、包往返后各自只有一份控件，引用正确。旧文档照常打开，新功能在旧端有明确保护。打印、放映无悬浮脚本执行、空白页或重复渲染 |

### 7.1 验证记录

| 用例 | 已验证 | 尚未单独验证 |
| --- | --- | --- |
| F01 | free 平移及 50% / 200%，flow 地图和表格滚动至页尾，矩形一致。一个实例，iframe 输入和 head 不变 | 真机性能 |
| F02 | 面板选中、拖动和置顶都在条下。就近菜单、系统缩放、画笔情境栏及手机格式栏在条上。交叉点用 `elementFromPoint` 及点击或触摸核验，上下层分别收到 1 和 0 次 pointerdown。列表模态下无法命中背景条 | 协作栏展开菜单的独立交叉点 |
| F03 | 远处几何不影响适应全部，流式无第二实例，取消还原旋转和顺序，副本可撤销。跨层连线内核拒绝 | 框选、吸附及尾部续写逐项手工检查 |
| F04 | 桌面和 320 px 触摸窗口同时打开，手机收起、找回和横屏不改另一窗口。App 模式恢复可用 | 真实软键盘及刘海安全区。桌面壳跨手机断点会重载，单独使用手机上下文测试 |
| F05 | hello-board 两张真实子卡片，点击一张写入、另一张响应。手机悬浮地图触摸缩放不滚动正文，方向键与 Esc 有用例 | 实机输入法、完整 Tab 循环、多指中断、组合内滚动和失焦矩阵 |
| F06 | 非法几何、嵌套、绑定双向及导入、评论者、锁、旧修订拒绝。远端提交打断拖动，正常松手仅一次提交 | 仅评论者自有便签的独立 UI 场景 |
| F07 | 非管理者加入的 HTML 模板须经确认，读者无布局手柄，远端删除后卸载。5 个可信 HTML 共享 4 个运行名额，收起一个后另一个接替。离线创建和修改后重连，服务和副本内容根相同。Chromium 断网微调 10 px，离线重开仍在新位置，重连后仅一次提交，原坐标、旋转和角色保持不变 | 异常注入、撤权时的监听器计数 |
| F08 | workspace 新建及两个 seed 追加。三套各有一条一板两卡，绑定各自的记录。包往返、Clone、旧版拒绝、打印数据排除通过。原坐标在首帧内的悬浮条在路径编辑及放映时不挂载，回到编辑模式后恢复 | 生成 PDF 后逐页目检、回放时的脚本启动计数 |

Rust 的 aiworkspace、aiworkspace-core 和 aiworkspace-store 共 506 项通过，9 项按原配置忽略。node_updater 的两库版本升级测试和旧版兼容验证通过。controls 的 Deno 测试 47 项、Web SDK 的 Jest 测试 105 项、CLI 的 Deno 测试 28 项通过。已重建 WASM 并逐文件比对 Desktop 使用的产物，Desktop 类型检查及所选文件的 ESLint 检查通过。

Chromium 分批通过 79 个不同用例。三进程合跑时 78 项中 76 项通过，模板用例的共享账号工作区总数比预期多 1，离线撤销用例在应用资源缓存就绪前断网。已为后者补上 `serviceWorkerReady` 等待。按默认单进程复跑这两项和全部 13 项新增用例（含 `offline.spec.ts` 中的离线重开），15 项全部通过。

从 buckyos 根目录复跑检查。

```bash
cargo test --manifest-path src/Cargo.toml -p aiworkspace-core -p aiworkspace-store -p aiworkspace
cargo test --manifest-path src/Cargo.toml -p node_updater workspaces_require_current_explicit_versions_for_both_databases
(cd src/frame/aiworkspace/controls && deno test -A)
bash src/frame/aiworkspace/wasm/build.sh
(
  cd src/frame/desktop &&
  pnpm run check &&
  pnpm exec playwright test --config=playwright.aiworkspace.config.ts \
    floating-block.spec.ts framework.spec.ts customize.spec.ts block-contract.spec.ts \
    flow-controls.spec.ts extensions.spec.ts map.spec.ts scene.spec.ts offline.spec.ts
)
(
  cd ../buckyos-websdk &&
  AIWS_HELLO_CONTROLS="$PWD/../buckyos/src/frame/aiworkspace/examples/hello-controls" node_modules/.bin/jest --runInBand tests/aiws*.test.ts &&
  deno test --config cli/deno.json -A cli/tests/aiws_test.ts
)
```

## 8. 团队旅游样例与下一步边界

定位验收只需在测试页放一条约 336 × 56 的独立控件。左侧彩色分段选中后高亮，右侧 Plan 按钮切换控件内的示例内容。滚动地图下方的地点表时保持可见。在左侧工具栏展开、手机底栏出现及地图出现“按顺序导航”按钮时验证是否挡住关键操作。地图内部按钮随正文移动，不能靠追踪地图滚动来挪动固定条，可以在后续旅行版布局给地图操作留空间。

真正联动需要单独定义“控件如何请求另一个控件改变当前用户的视图”。现有 `D/ui/extensions/bridge.ts` 把 HTML 的 `userState` 限定在本实例，`D/ui/controls/data/viewState.ts` 则由目标控件管理自己的 `block:<id>/view`。本期不要开放任意跨 Block 状态写入，也不要通过修改共享 `config.day` 模拟个人切换。

后续可以复用 `D/ui/controls/map/MapBody.tsx` 的按天着色、筛选和取景。需要另定三个产品行为：没有地点的一天是否仍显示、日期与第几天如何对齐、Plan 是否联动独立表格。目前 `A/controls/map.ts` 按 day 优先、date 次之分组，地图找不到请求的组会退回全部地点。若要求严格只看当天，空日期应明确显示为空。定位机制本身不承担这些判断。
