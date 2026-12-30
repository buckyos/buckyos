# BuckyOS 移动版 App Frame 与 Footer Tab 升级 TODO

- 日期：2026-11-29
- 状态：已定稿（2026-11-29，§8 的决定均已确认）；2026-11-29 已实施，未提交。实施记录与未完成项见 §9；2026-12-01 修订（首页恢复横向翻页、系统 taskbar 改为浮动底盘、头像用 Zone 的、Tab 下一级页面不显示底部 Tab），见 §10；2026-12-01 再次修订（手机浏览器里系统应用不再跳独立页，第三方应用开新标签页），见 §11
- 目标：让 BuckyOS 在手机上适配全面屏（iOS 26/27 Liquid Glass 风格）：**一屏只有一条 title bar**，内容可以通到屏幕顶边，底部 Tab 浮动且随滚动隐藏；同一套 UI 在手机浏览器和 BuckyOS 客户端里都能用。
- 涉及仓库（同级 checkout，均为 `main`）：
  - `buckyos`：Desktop WebUI 的移动壳与各内置 App（`src/frame/desktop/`）、`AppDoc.window`（`src/kernel/buckyos-api/src/app_doc.rs`）、预装 App（`src/apps/text_editor/`、`src/apps/sys_test/`）。
  - `buckyos-websdk`：`buckyos/app-frame` 的 Header 协议（`src/app-frame.ts`）、窗口声明（`src/open_app.ts`）、PIKG 校验（`cli/modules/pikg_protocol.ts`）。
  - `BuckyOSApp`：移动容器的系统 Header（`src/features/container/`）、手机主导航（`src/app/phone/`、`src/app/TabBar.tsx`）。
- 依据：本轮口述需求（第 1 节原文）、[`BuckyOSApp/doc/buckyos app 新版本系统设计.md`](../../../BuckyOSApp/doc/buckyos%20app%20新版本系统设计.md) §6.4–6.8、§9，[`BuckyOSApp/doc/当前需求文档.md`](../../../BuckyOSApp/doc/当前需求文档.md)“应用容器”，[`product/desktop/StatusBar.md`](../../product/desktop/StatusBar.md)。**本文与这些文档冲突时以本文为准**，实施时同步修订它们（T9）。
- 实施方式：按 T0 → T9 顺序；每个 T 完成后可独立合入并保持构建、单测和既有 e2e 通过。开发期不做旧格式兼容（`AGENTS.md`）。

---

## 1. 原始需求（口述原文）

- BuckyOS App 移动版升级
  - app frame 升级
    - title 类型
      - 标准
        - 分区与全面屏相同，但对第二行支持更友好
        - 面向高级用户的应用使用这个模式：Files、Ai-center、Agent 浏览器、task-center、Workflow、AppService、Sys-test、Text-editor
      - 全面屏（优先使用）
        - 头像 / 返回按钮 ｜ 列表显示（可选）
          - 有头像的一般都是 App 的主窗口，点击从左侧滑出系统 taskbar（webui 的桌面逻辑）
        - title 区：2 行文本 + 可选的下拉按钮
        - 标准按钮：搜索（可选）｜ 更多 ｜ 最小化，更多是注册当前 window 的 context window
      - 可选第二行
        - files 的路径
        - Agent 浏览器地址栏
    - 注意升级后在主流手机浏览器下的表现
  - Footer tab 风格升级
    - tab 页内容向上滚动的时候消失
    - 使用风格（如图：浮动的圆角胶囊，选中项是一块更深的胶囊底，图标 + 文字，可带角标）
  - 目的：在手机上更好地适应现在的全面屏（iOS 27）风格，减少双 title bar，并能在浏览器环境下使用
  - 首页使用修改后的 webui 桌面，只能上下滚

---

## 2. 需求解释（实施前必读）

以下是对口述的确定解释，已于 2026-11-29 定稿。Code Agent 按此实施，不要自行另选；确需偏离时先回到需求方确认。

1. **一屏一条 title bar。** 手机上 App 的标题行只由宿主画：浏览器里是 Desktop WebUI 的移动壳，客户端里是移动容器。App 不再在自己的内容里画顶部标题条，而是把标题、搜索、菜单、第二行等交给宿主（进程内 App 用 hook，iframe / 第三方 App 用 `frame.setHeader`）。“双 title bar”指宿主标题行下面又有 App 自己的标题条/工具条，这是本次要消除的。
2. **两种 title 类型替代现在的 `standard` / `compact`。**
   - **全面屏**（默认类型，协议值 `immersive`，见 §4.2 命名说明）：没有整条底色，内容从屏幕顶边开始画，控件是浮在内容上的玻璃按钮；内容滚到标题行下面时出现顶部渐隐遮罩保证可读。
   - **标准**（协议值 `standard`）：分区与全面屏完全相同，但有整条不透明底色和分割线，内容从标题行下方开始，第二行固定在底色里，不随滚动收起。第 1 节列出的 8 个应用用它。
   - 现在的 `compact`（只有两组按钮、没有标题）取消；它的场景（图片查看等）由全面屏覆盖。
3. **左区：头像或返回，加可选的列表按钮。**
   - 头像只出现在 App 主窗口的根页面；点击从左侧滑出系统 taskbar（浏览器里就是现有的 `MobileTaskbar`，客户端里是客户端的系统抽屉，内容结构见 `StatusBar.md`“侧边栏”：用户信息、返回桌面、可切换应用、设置、系统信息）。现有客户端 Header 上单独的“应用切换”按钮并入这个抽屉。
   - 有可返回的页面时显示返回；非主窗口在根页面也显示返回，语义是最小化回到 Home。
   - “列表显示（可选）”解释为**列表按钮**：App 声明后在头像/返回右侧出现一个侧栏图标按钮，点击由 App 打开/关闭它自己的列表抽屉（Files 的目录树、Workflow 的侧栏、MessageHub 的会话列表等）。
4. **标题区：2 行文本 + 可选下拉。** 第一行是标题，第二行是 App 给的副标题（不再默认显示 App 简介）。App 给了下拉项时，标题后出现下拉箭头，整个标题区可点，弹出的菜单项选中后作为事件交给 App。多 Zone 时宿主在副标题前加 Zone 名和主题色点（沿用客户端现有规则）。
5. **右区：搜索（可选）｜更多｜最小化**，放在同一个玻璃胶囊里。
   - **更多 = 当前窗口注册的 context menu**：按窗口登记的 App 菜单项在前，系统项在后（传输“发送/粘贴”、客户端的“关闭应用”等）。菜单按 windowId 登记，所以桌面端以后也能在窗口标题栏复用同一份登记。现在移动 StatusBar 的“⋯”里固定的“设置 / 系统信息”移到系统 taskbar，不再出现在 App 的更多菜单里。
   - **最小化**回到 Home，App 保持在已打开列表中。浏览器中的独立页（`/app/<id>` 及 `mobileRedirectPath` 跳去的 `/messagehub` 等）没有窗口可留：最小化即回到桌面——上一条历史是本站桌面时 `history.back()`，否则打开 `/`。
6. **第二行（可选）** 三种内容：`tabs`（现有）、`path`（Files 的路径，逐段可点）、`address`（Agent 浏览器的地址栏，可编辑、可提交）。标准类型里它是底色的一部分；全面屏类型里它是标题行下方的一条浮动玻璃胶囊，内容向上滚动时和 Footer Tab 一起收起，向下滚动或回到顶部时出现，地址栏获得焦点时固定显示。
7. **Footer Tab** 统一成浮动胶囊风格（规格见 §3.4），内容向上滚动（`scrollTop` 增大）时隐藏、向下滚动或到顶/到底时出现。作用范围：客户端手机主导航，以及 WebUI 各 App 在手机上的底部导航（T6 列出）。
8. **首页**：~~Desktop WebUI 的移动首页改为只能上下滚动（取消左右翻页和页点）。~~ 2026-12-01 修订：上下滚动 + Widget 的效果不好，恢复左右翻页和页点（§3.6、§10）。客户端的 Home Tab 加载同一个 WebUI 桌面（T8）；客户端版与浏览器版的区别只在标题行和底部 Tab（浏览器没有）。客户端现有 Home 独有的内容（Zone 切换、会话提示、音乐卡片）按 T8 的方式放置。
9. **浏览器优先验证。** 所有改动必须在 iOS Safari（26 及以上，地址栏在底部浮动）、Android Chrome（地址栏顶部/底部两种设置）下可用；客户端只是其中一个宿主。

### 2.1 非目标

- 不改桌面（宽屏）窗口标题栏的外观；只有“窗口菜单按 windowId 登记”这一数据层是两端共用的。
- 不做 App 运行时切换 title 类型；类型只由窗口声明决定。
- 不做平板专用布局；壳的 `formFactor` 判定（`max-width:768px`）不变，T4.0 只是让各 App 改用壳的判定。
- 不引入新的 UI 库或图标库；Desktop 继续用 MUI + Tailwind + lucide，客户端继续用自己的组件。

---

## 3. 目标规格

尺寸单位为 CSS px，颜色只用 `src/frame/desktop/src/shared/tokens.css` 与各自主题里的变量；新增的玻璃材质变量加在 `tokens.css`（两端共用，见 T0）。

### 3.1 标题行分区（两种类型相同）

```
┌ safe-area-top ───────────────────────────────────────────────┐
│ ( 头像|返回 · 列表? )     标题第一行 ▾      ( 🔍? · ⋯ · — )   │  ← 控件行 52px
│                      副标题第二行                              │
├──────────────────────────────────────────────────────────────┤
│ 第二行（可选）：tabs ｜ path ｜ address                         │  ← 44px
└──────────────────────────────────────────────────────────────┘
```

- 控件行高 52，左右内边距 12，各组之间 8。（2026-12-01 修订，参考 iOS 26 的 Telegram）
- 左区最多 2 个按钮（头像/返回 + 列表）：只有 1 个时是 40×40 的圆；有 2 个时**合并成一个胶囊**。右区 1–3 个按钮（主界面常见“更多｜最小化”，MessageHub 是“搜索｜更多”）总在一个胶囊里。胶囊高 40，两端内边距 2，内部按钮 42 宽（浏览器外壳 2026-12-09 起是 34 宽，见 §16），按钮之间**不画分割线**，按下时按钮自身显示一块圆角底。
- 标题区 2 行文本，**默认居中**：左右两区平分标题以外的宽度，标题在屏幕正中；标题太长时两区缩到自身宽度，标题占余下的全部并省略。全面屏类型里标题是一个独立的玻璃胶囊（高 40，左右内边距 16），标准类型里是底色上的文字。第一行 15/600，第二行 12/400 `--cp-muted`，各自单行省略；只有一行时垂直居中。有下拉时箭头紧跟第一行文本，整个标题胶囊是一个按钮。
- 搜索打开后控件行就地变成搜索框：左侧“取消”，输入框占满，右区收起；输入每次变化发一次事件；返回手势/返回键先关闭搜索。
- 所有按钮都有 `aria-label`；标题区有下拉时 `aria-haspopup="menu"`。

### 3.2 全面屏类型 `immersive`

- 标题行 `position: fixed`，不画整条底色；内容区从 `top: 0` 开始，App 内容自己负责首屏顶部留白（宿主通过 CSS 变量 `--buckyos-inset-top` 告知标题行 + 第二行的总高度，见 §4.3、§4.4）。
- 左区、标题、右区胶囊为玻璃材质：`background: var(--cp-glass)`，`backdrop-filter: blur(20px) saturate(180%)`，1px `var(--cp-glass-border)` 内描边和轻阴影；不支持 `backdrop-filter` 时退回 `--cp-surface-opaque`。
- 客户端的标题行画在 App 内容视图（原生 WebView）之上的另一个 WebView 里，CSS 的 `backdrop-filter` 看不到下面的内容。iOS 上玻璃由原生绘制：客户端把各玻璃部件的位置和圆角随 `content_overlay` 一起发给原生（`glass`），原生在两个 WebView 之间放 `UIVisualEffectView`（iOS 26 起 `UIGlassEffect`，之前 `systemThinMaterial`），页面上的部件只画图标和文字。Android 暂时仍是半透明底色、没有模糊。
- 内容要真的从标题行下面经过，玻璃才有意义：MessageHub 的会话在手机上让消息列表从屏幕顶边铺到底边，标题行、横幅和搜索位置条浮在顶端，输入框浮在底端；输入框下方从略高于输入框处到屏幕底边是一层逐渐加深、带模糊的渐隐。手机上的 App 页面禁止文档本身的回弹（`overscroll-behavior: none`），否则在列表到头时拖动会把整页连同输入框一起拖走，而宿主的标题行不动。
- 顶部渐隐遮罩：内容 `scrollTop > 0` 时，从屏幕顶边到控件行底部 +16px 画一层 `--cp-bg` → 透明的渐变（`mask-image` + 轻模糊）；`scrollTop = 0` 时不画。遮罩不接收触摸。
- iOS Safari 会用顶部全宽固定元素的颜色画系统状态栏，并把半透明当作不透明（见现 `StatusBar.tsx` 注释）。因此全面屏类型**不放**全宽有底色的固定元素；状态栏颜色由 `<meta name="theme-color">` 跟随当前页面底色（T5 处理）。
- 第二行为控件行下方 8px 的浮动玻璃胶囊（左右边距 12，高 44，圆角 22），随滚动收起（与 Footer Tab 共用 §3.5 的滚动信号）。

### 3.3 标准类型 `standard`

- 标题行连同第二行是一整块不透明底色（默认 `--cp-surface-2-opaque`，底部 1px `--cp-border`），底色向上铺满 safe-area-top。
- 内容区从标题行（含第二行）下方开始，不滚到标题行下面；第二行固定，不随滚动收起。
- 左区按钮和右区胶囊用实底（与现 `StatusBar` 的 standard 一致），不用玻璃。

### 3.4 Footer Tab

- 浮动胶囊：左右各距屏幕 16（宽度最多 480，水平居中），底边距 `max(env(safe-area-inset-bottom), 12px) + 4`，高 64，圆角全圆；玻璃材质同 §3.2，1px 描边 + 阴影 `0 8px 24px color-mix(in srgb, var(--cp-shadow) 18%, transparent)`。
- 每项等分宽度：图标 24 + 文字 11/500，图标与文字间距 2。选中项背后有一块更深的内嵌胶囊（左右内缩 4、上下内缩 6，`--cp-tab-active-bg`），选中项图标和文字用 Zone 主题色 `--cp-accent`，其余用 `--cp-text`。
- 角标：数字角标（灰底白字，最多 `99+`）与提醒角标（`--cp-danger` 圆点，可带 `!`），位于图标右上。
- 动作项（客户端中央“＋”）：不带文字的 40 圆形 accent 按钮，占一个等分位，点击不切换选中。
- 内容区底部留白 = 64 + 底边距 + 8，隐藏时不收回留白，避免内容跳动。
- 键盘弹出（`visualViewport.height` 明显小于 `innerHeight`）时隐藏。`prefers-reduced-motion` 时只显隐、不做位移动画。

### 3.5 滚动显隐（Footer Tab 与全面屏第二行共用）

- 监听当前 Tab 页/当前窗口的**主滚动容器**（App 通过 §4.3 的接口登记，未登记时宿主监听内容根元素）。
- 向上滚动（`scrollTop` 增加）累计超过 24 且 `scrollTop > 56` → 隐藏：向下平移自身高度 + 底边距并淡出，200ms `var(--cp-ease-smooth)`。
- 向下滚动累计超过 12、`scrollTop < 8`、距底部小于 8、或用户点击状态栏回顶 → 显示。
- 切换 Tab、打开/关闭 App、内容高度不足一屏时立即显示。
- 状态机写成无 React 依赖的纯函数（T0），两端各自接到滚动事件上，用 `passive` 监听 + `requestAnimationFrame` 合帧。

### 3.6 移动首页（2026-12-01 修订）

- 左右滑动翻页（Swiper），图标下方是 24px 的页点行；文档本身不滚动。全景壁纸随翻页平移（与桌面相同）。网格列数、图标与 Widget 尺寸不变。
- 首页顶部用与 §3.2 相同分区的全面屏标题行：左区头像（点开系统 taskbar），右区胶囊放现有的消息/通知托盘；没有标题文字。
- 页点行在页面底部之上：浏览器里在 safe-area-bottom 之上，客户端 Home Tab 里在 Footer Tab（`frame.insets.bottom`）之上。客户端版与浏览器版只差标题行（客户端画）和 Footer Tab。

### 3.7 系统 taskbar（2026-12-01 新增）

- 浏览器（`MobileTaskbar`）与客户端（`SystemDrawer`）外观和内容一致，尺寸取 `metrics.ts` 的 `taskbarMetrics`。
- 浮动底盘：不通到屏幕顶和底；左距 safe-area-left + 4（底盘上的头像正好压在标题行的头像上），宽 56，圆角 28，不透明底色 + 1px 描边 + 面板阴影。顶边在标题行中线（`taskbarTop`），底边与 Footer 胶囊的底边齐平（`taskbarBottom`）。
- 用户头像 40 居中压在底盘顶边上，一半在底盘外，与标题行头像同高。头像用 Zone 里保存的用户头像（`user.get` 的 profile；客户端连上 Zone 前用身份自己的头像）。
- 从上到下：头像（点开个人卡片；客户端是账号与 Zone 切换）、全部应用、分隔、应用（浏览器：固定与运行中；客户端：已打开的应用，Tab 的视图不可关，其余长按可关闭）、分隔、系统状态两行（点开详情）、回到桌面；不放设置和系统信息（2026-12-01 去掉）。按钮 44。客户端的“全部应用”回到首页并打开桌面的全部应用面板（`header.event { kind: 'menu', id: 'all-apps' }`）。

---

## 4. 协议与接口变更

### 4.1 `buckyos/app-frame` 的 `HeaderState`（websdk `src/app-frame.ts`）

```ts
export interface HeaderItem { id: string; label: string; active?: boolean }
export interface HeaderMenuItem { id: string; label: string; icon?: string; danger?: boolean; active?: boolean }
export type HeaderSecondRow =
  | { kind: 'tabs'; items: HeaderItem[] }
  | { kind: 'path'; items: HeaderItem[] }              // 从根到当前，最后一项是当前位置
  | { kind: 'address'; value: string; placeholder?: string; loading?: boolean; secure?: boolean }
export interface HeaderState {
  title?: string
  subtitle?: string | null                              // 新增：第二行文字
  title_menu?: HeaderMenuItem[]                         // 新增：非空时标题带下拉
  list?: { active?: boolean } | null                    // 新增：列表按钮
  search?: { placeholder?: string; value?: string } | null
  menu?: HeaderMenuItem[]                               // 更多菜单里 App 的部分
  second_row?: HeaderSecondRow | null                   // 改：由数组改为带 kind 的对象
  back?: boolean
}
export interface HeaderEvent {
  kind: 'search' | 'item' | 'menu' | 'title' | 'list' | 'address'
  id?: string                                           // item（tabs/path）、menu、title
  value?: string                                        // search 的输入、address 提交的地址
}
```

- 仍是“只给变化的字段，空数组 / `null` 表示去掉”的增量语义；`readHeader` 对新字段做与现有字段相同的长度和数量限制（标题、副标题 256，列表 32 项）。
- `second_row` 由数组改为对象是破坏性变更，开发期直接改，不保留数组写法。
- 第二行在两种类型下都显示（取消现有“只有 standard 显示第二行”的限制）。

### 4.2 窗口声明 `mobile_header`

- 取值由 `'standard' | 'compact'` 改为 `'immersive' | 'standard'`，**缺省 `immersive`**。用 `immersive` 而不是 `fullscreen`，是为了不和显示模式里的全屏（`allowFullscreen`、浏览器全屏）混淆；中文界面与文档统一称“全面屏”。
- 需要同步的位置（已核对，均需修改）：
  - `buckyos/src/kernel/buckyos-api/src/app_doc.rs`：`AppMobileHeader`（`Compact` → `Immersive`，`#[default]` 移到 `Immersive`）及其测试（`"mobile_header": "compact"` 的用例、非法值用例）。
  - `buckyos-websdk/src/open_app.ts`：`AppWindowDeclaration.mobile_header` 与 `readAppWindowDeclaration` 的缺省值。
  - `buckyos-websdk/cli/modules/pikg_protocol.ts`（枚举表）与 `cli/tests/pikg_test.ts`。
  - `buckyos/src/frame/desktop/src/models/ui.ts`（`MobileStatusBarMode`）、`src/app/windowDeclaration.ts`、`src/app/backend-apps.ts`（第三方 App 的缺省 manifest 现为 `standard`）、`src/mock/data.ts`（内置 App 的类型，按 T4 的表重设）。
  - `buckyos/src/frame/desktop/tests/datamodel/app-launch-mapping.test.ts`、`tests/e2e/pages/standalone-apps.spec.ts`。
  - `BuckyOSApp/src/features/container/header.ts`、`header.test.ts`。
  - 文档：`buckyos-websdk/SDK.md`“移动端的 Header”、`buckyos-websdk/doc/modules/pikg.md`、`buckyos/doc/App 安装协议.md` §2 表格、`buckyos/src/apps/jarvis_agent/agent/cmd_skills/buckyos_app_dev/references/package.md`（`buckyos_app_dev` 手册，按 `AGENTS.md` 的 cmd_skills 联动规则同一变更内更新）。
- 仓库内的 AppDoc（`src/apps/text_editor/dapp_meta/app.json`、`src/apps/sys_test/dapp_meta/app.json`）目前没有声明 `mobile_header`；T4 要为二者显式声明 `standard`。已发布、声明了 `compact` 的外部 AppDoc 会在 Rust 端解析失败——开发期接受，在合入说明里写明。

### 4.3 进程内 App 的接口（Desktop WebUI）

进程内 App（`src/app/*` 的 Panel）与 iframe App 用同一份 `HeaderState` 语义，只是入口不同：

| 接口（新） | 取代 | 作用 |
| --- | --- | --- |
| `useMobileHeader(state: HeaderState, onEvent: (e: HeaderEvent) => void, options?: { cover?: boolean })` | `useMobileTitleOverride` | 当前窗口的标题、副标题、下拉、列表按钮、搜索、第二行；卸载时清除。`cover`：盖住整个窗口的页面（如查看器），挂载期间标题行只显示它和之后登记的内容，之前登记的标题行字段与“更多”菜单项都不显示 |
| `useWindowMenu(items: HeaderMenuItem[], onSelect: (id: string) => void)` | — | 按 windowId 登记“更多”菜单的 App 部分；移动端标题行与（以后的）桌面窗口标题栏共用 |
| `useMobileBackHandler(handler)` | 保留 | 不变 |
| `useAppScrollContainer(ref)` | — | 登记主滚动容器，供 §3.5 显隐与 §3.2 顶部遮罩使用 |
| CSS 变量 `--buckyos-inset-top`、`--buckyos-inset-bottom` | 各 App 自算 `topInset` | 宿主写在窗口内容根元素上，App 用它做首屏顶部/底部留白 |

- 登记按 windowId 隔离（现 `MobileNavContext` 是整个 DesktopRoute 一份，标题覆盖会串窗口），放进 `MobileNavContext` 或拆出的 `windowChrome` store，状态值保持引用稳定（沿用现文件注释里的要求）。
- `useMobileTitleOverride` 删除，调用点全部迁到 `useMobileHeader`。

### 4.4 宿主与页面之间的版式信息（app-frame 新增消息）

客户端里 App 页面是独立的原生 WebView，看不到客户端画的标题行，也拿不到 safe-area（内容视图被放在系统栏之外，见 §5.2）；全面屏类型要求内容通到顶边、Footer 要随页面滚动显隐，所以需要两条新消息：

| 消息 | 方向 | 内容 | 用途 |
| --- | --- | --- | --- |
| `frame.insets`（并加进 `FrameInit.insets`） | 宿主 → App | `{ top, bottom }`：标题行（含第二行）与底部浮层（Footer Tab / 系统栏）覆盖内容的高度，px | `AppFrameClient` 收到后自动在 `document.documentElement` 上设 `--buckyos-inset-top` / `--buckyos-inset-bottom`，App 只用这两个 CSS 变量做留白 |
| `frame.scroll` | App → 宿主 | `{ top: number, end: boolean }`，`requestAnimationFrame` 合帧、只在变化时发 | 宿主运行 §3.5 状态机，驱动第二行与 Footer 显隐、§3.2 顶部遮罩 |

- `AppFrameClient` 增加 `observeScroll(element?: Element)`：缺省观察 `document.scrollingElement`；SPA 的内部滚动容器由 App 传入。进程内 App 的 `useAppScrollContainer` 与它语义相同。
- Desktop WebUI 的 iframe 宿主（`WebAppFramePanel`）与客户端容器实现同样的宿主端处理；在浏览器独立标签页里没有宿主，`AppFrameClient` 设两个变量为 `0px`。
- `shellCapabilities` 增加 `header.v2`（本次 HeaderState 与上面两条消息）；没有这项能力的宿主（桌面窗口）忽略它们，App 不需要分支。

---

## 5. 已核对的当前实现与修改入口

以下是 2026-11-29 `main` 上的源码现状（行号可能漂移，以符号名为准），不代表本文目标已实现。

### 5.1 Desktop WebUI 移动壳（`buckyos/src/frame/desktop/src/`）

| 当前入口 | 现状 | 任务 |
| --- | --- | --- |
| `desktop/DesktopRoute.tsx`（`isMobile = max-width:768px`） | 移动壳：首页 + `MobileWindowSheet` 全屏 App；声明了 `mobileRedirectPath` 的 App（messagehub、homestation、task-center、aiworkspace 及 agent-coder 入口）在手机上不开 Sheet，而是跳到独立页路由 | T2、T3、T7 |
| `desktop/StatusBar.tsx` | 首页：头像（带连接点）+ 右侧消息/通知托盘胶囊。`compact` App：头像/返回 + App 名 + “⋯ / −”胶囊，浮在内容上。`standard` App：不透明整条底色，左区头像/返回（`sm:` 以上还有主题、语言按钮），居中两行标题（第二行缺省是 App 简介），右区“⋯ / −”。“⋯”菜单固定为：设置、系统信息、传输（发送/粘贴）、最小化——**App 不能往里加菜单项** | T2 |
| `desktop/shell.ts` | 行高 `mobileHome 40 / mobileCompact 46 / mobileStandard 58`；`mobileStatusBarMode` 缺省 `compact` | T0、T2 |
| `desktop/windows/MobileWindowSheet.tsx` | 内容顶部留白：`standard` 为标题行高度，`compact` 为 0；`contentPadding !== 'none'` 时再加 14 + `p-4` | T2 |
| `desktop/windows/MobileNavContext.tsx` | 整个 DesktopRoute 一份：`useMobileBackHandler`（多处使用）、`useMobileTitleOverride`（只有 Files、Preview 用）。标题覆盖不分窗口 | T2 |
| `desktop/MobileTaskbar.tsx` | 只能由标题行头像打开（无边缘手势）：60px 左侧栏，头像（个人卡片）、全部应用、固定与运行中的应用、系统状态、显示桌面 | T2 复用；T3 在独立页挂载 |
| `app/standalone/StandalonePage.tsx`、`desktop/StandaloneAppTitleBar.tsx` | 浏览器窄屏独立页画自己的 58px 标题条（App 图标 + 居中标题 + 简介），左侧没有头像/taskbar；`ownHeader` 的 App（messagehub、homestation、aiworkspace）不画。客户端里只经 `setHeader` 发 `{ title, back }` | T3 |
| `app/web-frame/WebAppFramePanel.tsx` | iframe 第三方 App 的宿主；**没有接 `onHeader`**，第三方 App 在浏览器 Desktop 里设的 Header 被丢弃；总是登记 Back 并转给 iframe；`formFactor` 用 `max-width:900px` 自行判定 | T3 |
| `models/ui.ts` `WindowManifest` | `mobileStatusBarMode: 'standard' \| 'compact'`；`mobileFullscreenBehavior` 声明了但没有任何代码读取 | T1、T2 |
| 各 App 的移动断点 | 不一致：壳 768；Files、Preview、Sys-test 900；多数 App 767；messagehub、homestation、agent-browser 用 `min-width:769`；aiworkspace 用“粗指针 + 屏幕短边 < 600”；Text Editor 719。壳与 App 在 769–900 宽之间判断相反 | T4.0 |
| 首页 `DesktopPages`（`DesktopRoute.tsx` 约 1208–1399 行） | 4 列网格，行数按高度计算，按页 row-major 排列；手机用 **Swiper 横向翻页** + 24px 页点行（`.desktop-mobile-pager`）；翻页进度写 `--desktop-viewport-progress` 驱动全景壁纸；`launcherGesture.ts` 里“长按前移动超过 12px”交给翻页 | T7 |
| `index.html`、`index.css` | `viewport-fit=cover`；`theme-color` 按 `prefers-color-scheme` 写死两色，运行时不改；`--sat/--sab/--sal/--sar` = `env(safe-area-inset-*)`；`useSafeAreaInsets` 只监听 resize/orientationchange，不看 `visualViewport` | T5 |
| 滚动显隐 | 全仓库没有滚动方向 hook，也没有随滚动隐藏的逻辑 | T0、T6 |

### 5.1.1 各 App 在手机上的现状

“自绘头部”= 在壳的标题行之外，App 内容里还有一条标题/工具条，即双 title bar 的来源。

| App（catalog id） | 现类型 / 打开方式 | 自绘头部 | 第二行类内容 | 底部 |
| --- | --- | --- | --- | --- |
| `files` | standard / Sheet | 有：☰ 位置 + 搜索框 + ⋮ 的操作条（`FileBrowserView.tsx` 约 1680–1715）；选择模式条（约 1637–1678）；已用 TitleOverride 与 Back | 路径面包屑 + 复制任务 + 刷新（约 1728–1757）；选择模式操作 chips | 上传 FAB（右下 56px）；`.fb-mobile` 底部 safe-area；“位置”抽屉 |
| `ai-center` | standard / Sheet | 根页无；详情页自绘返回 + 标题行（`ProviderDetailPanel.tsx`、`RoutingPage.tsx`）；未用 MobileNav hook | 顶部 8 项横滚 Tab 条（`components/layout/MobileTabBar.tsx`，名字叫 TabBar 实际在顶部） | 向导/详情的粘底操作条 |
| `agent-browser` | standard / Sheet | 有：`.ab-top`（Agent 头像 + 名称、主页/页面/对话分段控件、⋮） | 地址栏单独一行（`AddressBar` / `HomeAddressBar`）+ 进度线 | HandoverBar 状态条 54px，无 safe-area |
| `task-center` | standard / 跳 `/taskcenter` 独立页 | 无（浏览器独立页会多一条 `StandaloneAppTitleBar`） | `tc-tabs` 4 项，56px 图标在上文字在下，样式像底部导航却放在顶部；打开详情时仍显示 | — |
| `workflow` | standard / Sheet | 有：☰ + “Workflow” 行重复壳标题（`WorkflowShell.tsx` 约 64–86）；DetailPage 再加一行 | — | 左侧抽屉 300px |
| `app-service` | standard / Sheet | 根页内容里有 kicker + h1“App Service” + 添加按钮，随页面滚动；详情是卡片头 | — | — |
| `systest` | compact / iframe；`supportedFormFactors: ['desktop']`，**手机上被过滤掉** | iframe 内容自理 | — | — |
| Text Editor（`src/apps/text_editor`，独立 PIKG，经内容处理器打开到 iframe） | 无窗口声明 → 第三方缺省 standard | 有：每组 39px 文件标签条（文件 Tab + ＋ + ☰ 菜单）；侧栏在 ≤719 变浮层；只用 `setTitle` | 文件标签条 | 29px 状态脚注（侧栏开关、行列、保存状态）；`.workspace{height:100dvh}` 不处理 safe-area |
| `messagehub` | compact / 跳 `/messagehub`，`ownHeader` | 有：列表页 `EntityListHeader`（编辑、头像 + 名称 + 未读、＋、⋮）；会话页（←、☰ 会话、头像 + 名称 + 两行副标题、搜索、⋮） | 搜索 + 筛选行；通知筛选 chips | 输入框；会话抽屉 |
| `homestation` | compact / 跳 `/homestation`，`ownHeader` | 有：`MobileFeedHeader`（居中 logo + 阅读模式菜单；Tab 变体加头像、搜索、＋）；子页 `PageHeader` | 粘顶搜索 + FilterBar | **唯一真正的底部 Tab**（见 T6） |
| `settings` | standard / Sheet | 无；根列表有搜索框 | — | — ；`components/layout/MobileTabBar.tsx`、`MobileDetailHeader.tsx` 无人引用 |
| `aiworkspace` | standard / 跳 `/workspace`，`ownHeader` | 首页有手机头部（标题 + 搜索 + 筛选 + 刷新）；工作区内是浮动标题区 `.aiws-chrome-top`（48px，已处理 safe-area） | 首页分类分段控件 | 首页导入/新建 FAB；工作区状态坞 |
| `users-agents` | standard / Sheet | 内容内的分区头（搜索、添加 Agent、添加用户） | 搜索筛选条（点开显示） | — |
| `my-network` | standard / Sheet | 列表栏 h2 + 计数 + 操作按钮 | 搜索 + 筛选 chips | — |
| `my-content` | standard / Sheet | 内容内 h1 + 刷新 | 随内容滚动的 Tab 列表 | — |
| `market` | compact / Sheet | 占位页 PanelIntro 标题 | — | — |
| `preview` | standard / Sheet | 自动隐藏的浮动工具条；已用 TitleOverride 与 Back | — | — |

### 5.2 BuckyOSApp 移动容器与手机主导航（`BuckyOSApp/`）

结构要点：手机上每个 App 页面是一个独立的原生 WebView（WKWebView / Android WebView），放在客户端自己的 React WebView **下面**；React 页面在该区域透明，并用 `content_layout` 告诉原生侧内容矩形，用 `content_overlay`（`useBlock`）声明哪些浮层要自己接收触摸（`src/features/content/mobileViews.ts`、`useOverlay.ts`）。**Swift / Kotlin 不画任何 Header 或 Tab**，所有标题行和 Tab 都是 React。

| 当前入口 | 现状 | 任务 |
| --- | --- | --- |
| `src/features/container/AppContainer.tsx`、`container.css` | `standard`：返回、标题列（多 Zone 时第二行是 Zone 名 + 色点）、搜索图标（点开整行变输入框）、应用切换（Layers 图标）、“⋯ / −”胶囊、文字 tabs 第二行；`compact`：左胶囊[返回, 切换] + 右胶囊[⋯, −]，没有标题。内容视图在 `standard` 下从 Header 下方开始，App 自己再画标题条就是双 title bar | T8.1 |
| `src/features/container/header.ts` | 纯 TS 的 `headerModel()`：`mobile_header === 'compact'` 之外都按 standard；`back` 缺省 true；菜单图标只认 `data:image/` | T0 迁到 shared，T8.1 改用 |
| `src/features/container/AppSwitcher.tsx` | 底部面板列出已打开应用（最近在前，Tab 视图可切不可关）；Home 上还有“已打开 N 个”胶囊 | T8.1 并入系统抽屉 |
| `src/features/container/back.ts`、`src/app/RuntimeHost.tsx` | 返回链：对话框/菜单/搜索 → `frame.back`（1.5s）→ `content_back` → 最小化回 Home | 保持；Header 返回按钮显示规则改为 §2 第 3 条 |
| `src/features/content/frameHosts.ts`、`clientRuntime.ts` | `onHeader` 存入 `snapshot.headers[viewId]`；只有 AppContainer 读。**Tab 视图（Message Hub、Home Station）设的 Header 被存下但从不显示** | T8.2 |
| `src/app/MainRoutes.tsx`、`src/app/phone/PhoneNav.tsx`、`src/app/shell.css` | 手机 Tab：首页、消息、＋（打开 CreateSheet）、动态、设置。普通 flex 子元素，整宽不透明、上边框、选中项顶部 2px 指示条；不浮动、不随滚动隐藏。Toast 写死在底部 76px | T8.3 |
| `src/app/phone/PhoneTabPage.tsx`、`FeedPage.tsx` | 消息 Tab 顶部是一条与状态栏等高的不透明 `.phone-strip`，下面是原生视图；动态 Tab 顶部是 `.feed-bar` 分段控件（Home Station / 全部动态） | T8.2 |
| `src/app/phone/PhoneHome.tsx`、`src/features/zone/AccountArea.tsx` | 原生 React 启动器：账号区（头像 + 两行文字 + Zone 下拉菜单）、会话提示、已打开应用胶囊、音乐卡片、搜索框、升级提示、4 列应用网格；数据来自 `apps.list` + Zone 的 `/system-apps.json`，固定快捷方式在前 | T8.4 |
| `src/App.css`、`MainActivity.kt`、`Client.swift`、`ContentView.swift`、`ContainerLayout.kt` | 客户端页 `viewport-fit=cover`；`--mobile-system-top/bottom` 由 env 与 Android 注入的 inset 计算；**内容视图被放在系统栏之外，App 页面看到的 safe-area 为 0**，状态栏与底部由 `.container-strip` / `.container-foot` 盖住 | T8.1 |

### 5.3 websdk（`buckyos-websdk/`）

| 当前入口 | 现状 | 任务 |
| --- | --- | --- |
| `src/app-frame.ts` `HeaderState` / `readHeader` / `AppFrameClient.setHeader` / `onHeaderEvent` | 字段：title、`second_row: HeaderItem[]`、search、menu、back；没有副标题、标题下拉、列表按钮、路径/地址栏；没有版式（insets）与滚动消息 | T1 |
| `src/open_app.ts` `AppWindowDeclaration.mobile_header` | `'standard' \| 'compact'`，缺省 `standard` | T1 |
| `cli/modules/pikg_protocol.ts` | 枚举 `mobile_header: ['standard', 'compact']`，build 时拒绝其它值 | T1 |
| `SDK.md`“移动端的 Header” | 写明“第二行只在 `standard` 显示” | T1、T9 |

---

## 6. 任务清单

依赖关系：T0、T1 是基础；T2 → T3 → T4 依次进行；T6、T7 在 T2 之后可与 T4 并行；T8 依赖 T0、T1，T8.4 还依赖 T7；T5 贯穿 T2–T8，每项合入前按其回归矩阵检查；T9 随各项同步完成。

### T0. 共享模型与样式变量（`buckyos/src/frame/desktop/src/shared/`）

两端都是 React，但 Desktop 用 MUI + Tailwind、lucide 1.x，客户端用自己的组件、lucide 0.5x；`shared/` 目前只放无 React 依赖的模型。本次也只共享**纯 TS 模型和 CSS 变量**，组件各写各的。

- [x] 新建 `shared/appframe/header.ts`：把客户端 `src/features/container/header.ts` 的 `headerModel()` 迁来并扩展为两端共用的渲染模型——输入 `HeaderState`（§4.1）+ 宿主上下文（类型 `immersive|standard`、是否主窗口根页、`canGoBack`、多 Zone 信息、宿主系统菜单项），输出左区（`avatar|back`、`list`）、标题区（title/subtitle/下拉）、右区（search/more/minimize 是否显示）、更多菜单的完整项（App 项 + 分隔 + 系统项）、第二行。客户端的 `header.ts` 删除，改从 `@buckyos-desktop/appframe/header` 引入；`header.test.ts` 随之迁移并补新字段用例。
- [x] 新建 `shared/appframe/scrollHide.ts`：§3.5 的显隐状态机（纯函数 `next(state, sample) → state`，sample 含 `top`、`end`、`viewport`、时间），附单测覆盖：阈值、到顶/到底、内容不足一屏、切 Tab 复位。
- [x] 新建 `shared/appframe/metrics.ts`：§3 的尺寸常量（控件行 52、第二行 44、Footer 64 与底边距算法），两端与 e2e 断言都引用它，不再各写一份数字（替换 `src/desktop/shell.ts` 的 `statusBarHeights`）。
- [x] `shared/tokens.css` 增加 `--cp-glass`、`--cp-glass-border`、`--cp-glass-shadow`、`--cp-tab-active-bg`（明暗两套），以及 `@supports not (backdrop-filter: blur(1px))` 的不透明回退值。
- 验收：`pnpm check`、`pnpm lint`、新增单测通过；客户端 `pnpm build` 能解析 `@buckyos-desktop/appframe/*`。

### T1. 协议：Header v2、版式消息、`mobile_header` 改名（websdk → buckyos → 客户端）

发布顺序沿用 BuckyOSApp README：先 websdk，再 buckyos，再客户端。

- [x] websdk `src/app-frame.ts`：按 §4.1 改 `HeaderState` / `HeaderEvent` / `readHeader`；`second_row` 改为带 `kind` 的对象；新事件 `title`、`list`、`address` 在 `AppFrameClient` 的 `header.event` 分支里放行。
- [x] websdk：按 §4.4 增加 `FrameInit.insets`、`frame.insets`（宿主 → App）、`frame.scroll`（App → 宿主）、`AppFrameClient.observeScroll()`、`AppFrameHost` 的 `onScroll` 回调与 `setInsets()`；`AppFrameClient` 在 init 与 `frame.insets` 时写 `--buckyos-inset-top/bottom`，独立标签页（无宿主）写 `0px`。能力名 `header.v2`。
- [x] websdk `src/open_app.ts`、`cli/modules/pikg_protocol.ts`：`mobile_header` 改为 `'immersive' | 'standard'`，缺省 `immersive`（§4.2）。
- [x] websdk 测试：`tests/app_frame_native.test.ts` 等覆盖新字段的读取与限长、新消息往返、`observeScroll` 合帧；`cli/tests/pikg_test.ts` 改枚举用例。
- [x] buckyos `src/kernel/buckyos-api/src/app_doc.rs`：`AppMobileHeader { Immersive (default), Standard }`，改对应测试；`cargo test -p buckyos-api -- --test-threads=1`。
- [x] buckyos Desktop：`models/ui.ts` 的 `MobileStatusBarMode` 改为 `'immersive' | 'standard'`；`windowDeclaration.ts`、`backend-apps.ts`（第三方缺省改 `immersive`）、相关测试（§4.2 列表）。
- [x] `SDK.md`、`doc/modules/pikg.md` 同一变更内更新（示例改用新 `second_row` 写法，删掉“只有 standard 显示第二行”）。
- 验收：websdk `pnpm test`（以 `package.json` 为准）、`buckyos-build.py` 能用本地 websdk 构建 Desktop；`cargo test -p buckyos-api`。

### T2. Desktop WebUI 移动壳的新标题行

- [x] 新组件 `src/desktop/MobileAppHeader.tsx`：按 T0 的共享模型渲染 §3.1–3.3（左区、标题区、右区胶囊、搜索态、标题下拉菜单、第二行三种 kind、全面屏顶部遮罩）。现 `StatusBar.tsx` 里的 `StatusLogoButton`、`MobileBackButton`、`appControls` 结构可以直接搬进来复用；`StatusBar` 拆为“首页标题行”（头像 + 托盘胶囊）与 `MobileAppHeader` 两个分支，删掉 `compact` 分支和 `sm:` 以上才显示的主题/语言按钮。
- [x] 窗口级 chrome 登记：把 `MobileNavContext` 改为按 windowId 存 `{ header: HeaderState, onHeaderEvent, menu, onMenu, back handlers, scrollEl }`，读取方只看最前窗口；提供 §4.3 的 `useMobileHeader`、`useWindowMenu`、`useAppScrollContainer`，删除 `useMobileTitleOverride`。Context value 保持引用稳定（同现文件注释）。
- [x] 更多菜单组成：当前窗口 `useWindowMenu` 的项 → 分隔 → 系统项（`useFrontWindowTransferCommands` 的发送/粘贴）。“设置”“系统信息”从这里移除（它们在 `MobileTaskbar` 里已有入口，核对后补齐缺的）。“最小化”不在菜单里重复。
- [x] 头像：主窗口根页显示，点击调用现有 `onOpenSidebar` 打开 `MobileTaskbar`；`canGoBack` 时显示返回。非主窗口（`instance: 'multi'` 的非空 window 路径）根页显示返回，点击最小化。
- [x] `MobileWindowSheet.tsx`：去掉按类型计算的 `topInset` 与固定 `+14` 留白；改为在内容根元素上写 `--buckyos-inset-top/bottom`（全面屏：标题行 + 第二行高度；标准：0，内容区本身从标题行下方开始），`contentPadding: 'default'` 的 App 由宿主在内容根元素上加 `padding-top: calc(var(--buckyos-inset-top) + 14px)`，`'none'` 的 App 自己处理。
- [x] `shell.ts`：`mobileStatusBarHeight` / `mobileStatusBarMode` 改用 T0 的 metrics 与新类型；`DesktopRoute.tsx`（约 815–822 行的 `mobileSheetTopInset` 等）随之改。
- [x] e2e：在 `tests/e2e/pages/desktop.spec.ts` 增加 375×812 明/暗两套的标题行用例：头像开 taskbar、返回、下拉、搜索态、更多菜单随窗口变化、最小化回首页、全面屏内容通到顶边（内容根元素 `getBoundingClientRect().top === 0`）、标准类型内容从标题行下方开始。

### T3. 宿主转发：iframe App 与独立页

- [x] `src/app/web-frame/WebAppFramePanel.tsx`：`AppFrameHost` 现在没有接 `onHeader`，第三方 App 在浏览器 Desktop 里设的 Header 被丢弃。接上 `onHeader` / `onScroll`，写入 T2 的窗口级登记；`header.event` 回传给 iframe；`setInsets` 随标题行高度变化发送。`formFactor` 判定（`max-width: 900px`）改为使用壳的 `formFactor`，与 `DesktopRoute` 一致。
- [x] `src/app/standalone/StandalonePage.tsx`：
  - 浏览器窄屏：`PageTitleBar` 改用 `MobileAppHeader`（类型取 App 的声明），删除 `src/desktop/StandaloneAppTitleBar.tsx`（只有这里引用它）。左区头像同样打开 `MobileTaskbar`（在 `StandalonePage` 里挂载，数据取 `desktopUIStore`）；最小化：上一条历史是本站桌面时 `history.back()`，否则 `location.assign('/')`。
  - 客户端里：`PageFrame` 现在只发 `{ title, back }`；改为把窗口级登记里的完整 `HeaderState`（含 menu、search、second_row、subtitle、title_menu、list）转发给客户端，并把客户端的 `header.event` 分发回 App；把登记的滚动容器接到 `standaloneFrame` 的 `observeScroll`。
  - 桌面客户端（`desktop-app`）行为不变。
- [x] `src/app/standalone/frame.ts`：`StandaloneFrame` 增加 `onHeaderEvent`、`setInsets` 回调与 `observeScroll` 透传。
- [x] e2e：`standalone-apps.spec.ts` 增加窄屏独立页只有一条标题行、iframe 第三方 App 的 `setHeader` 在 Desktop 手机壳里生效的用例（假 App 的写法参照 `tests/e2e/pages/transfer-shell.spec.ts`：页面从 `/sdk/app-frame.mjs` 引入 `AppFrameClient`）。

### T4. 各 App 迁移到系统标题行

依赖 T2、T3。每个 App 一个提交，改完在 375×812 明暗两套下截图确认只有一条标题行。

#### T4.0 统一移动判定

- [x] 窗口内的 App 一律用壳给的 `formFactor`（`AppContentLoaderProps.layoutState` / 新增 `useFormFactor()`，独立页取 `StandalonePage` 启动时的判定，iframe App 取 `FrameInit.formFactor`），删除各 App 自己的 `useMediaQuery('(max-width: 767px|900px)')`、`min-width:769px`、aiworkspace 的指针 + 短边判定、Text Editor 的 719。App 内部为了排版用的容器宽度查询（如分栏宽度）可以保留，但不能决定“手机模式 / 桌面模式”。

#### T4.1 类型分配（`mock/data.ts` 与各 AppDoc）

| 标准 `standard` | 全面屏 `immersive` |
| --- | --- |
| files、ai-center、agent-browser、task-center、workflow、app-service、systest、Text Editor | messagehub、homestation、settings、aiworkspace、users-agents、my-network、my-content、market、preview、agent-setup 及其余内置 App；第三方缺省 |

- [x] Sys-test：`mock/data.ts` 去掉 `supportedFormFactors: ['desktop']`，在手机上出现；`src/apps/sys_test/dapp_meta/app.json` 加 `window.mobile_header: "standard"`。
- [x] Text Editor：`src/apps/text_editor/dapp_meta/app.json` 加 `window.mobile_header: "standard"`。
- [x] 删除不再需要的 `mobileFullscreenBehavior` 字段（无读取方）。

#### T4.2 逐个 App

| App | 删除 | 交给系统标题行 | 第二行 | 底部与其它 |
| --- | --- | --- | --- | --- |
| files | 手机操作条（☰ + 搜索框 + ⋮）、选择模式条 | ☰ → 列表按钮（开关“位置”抽屉）；搜索框 → `search`；⋮ 的项 → `useWindowMenu`；标题/副标题沿用现 TitleOverride 的内容改用 `useMobileHeader`。选择模式：标题“已选 N 项”，返回 = 退出选择，批量操作进更多菜单 | 面包屑 → `path`（点段跳转，事件 `item`）；刷新、复制任务进更多菜单（有进行中任务时菜单项带计数） | 上传 FAB 底边距改用 `--buckyos-inset-bottom` + safe-area |
| ai-center | 详情页自绘的返回 + 标题行 | 详情页标题 → `useMobileHeader`；返回 → `useMobileBackHandler` | 顶部 8 项 Tab 条 → `tabs`（详情页时 `second_row: null`） | 粘底操作条加底部 inset |
| agent-browser | `.ab-top` 整行 | 标题 = Agent 名称，副标题 = 当前页面标题或主机名；主页/页面/对话分段控件 → `title_menu`；⋮ → `useWindowMenu` | 地址栏 → `address`（`value`、`placeholder`、`loading` 取代进度线、`secure`），提交事件 `address`；首页地址栏同样 | HandoverBar 加 `--buckyos-inset-bottom` / safe-area |
| task-center | `tc-tabs` 顶部条；浏览器独立页的 `StandaloneAppTitleBar`（T3 已删） | 详情打开时标题 = 任务名，返回关闭详情 | 4 项 → `tabs`；详情打开时 `second_row: null` | — |
| workflow | ☰ + “Workflow” 行、DetailPage 的标题行 | ☰ → 列表按钮（开关左侧抽屉）；详情标题 → `useMobileHeader` | — | — |
| app-service | 手机上根页的 kicker + h1；详情卡片头保留 | 添加按钮 → 更多菜单首项；详情标题 → `useMobileHeader` | — | — |
| systest | — | iframe 页面 `src/apps/sys_test/web` 接 `setHeader({ title })` 与 `observeScroll` | — | — |
| Text Editor | 手机上的文件标签条与 ☰ 菜单按钮 | 标题 = 当前文件名，副标题 = 所在目录；☰ 菜单项与“新建”→ `menu`；侧栏开关 → 列表按钮；`setTitle` 保留给桌面窗口 | 打开的文件 → `tabs`（事件 `item` 切换） | 状态脚注保留，底部留 `--buckyos-inset-bottom`；`.workspace` 改为不依赖 `100dvh` 的布局 |
| messagehub | `ownHeader`；`EntityListHeader` 与会话页顶栏；`MessageHubAppPanel` 里按 compact 计算的 `topInset` | 列表页：标题“消息”、副标题未读数，编辑/新建进更多菜单，搜索 → `search`。会话页：返回、☰ 会话 → 列表按钮、标题 = 对方名称、副标题 = 现两行副标题的第一行状态、搜索、⋮ → `useWindowMenu` | 列表页筛选 → `tabs`（若筛选是互斥分类）否则保留为内容内粘顶 chips；通知筛选 chips 同理 | 输入框底部用 `--buckyos-inset-bottom`；客户端 Tab 里由 T8.2 显示同一份 Header |
| homestation | `ownHeader`；`MobileFeedHeader`、子页 `PageHeader` | 标题 = App 名，阅读模式菜单 → `title_menu`；搜索 → `search`（从底部 Tab 移出）；子页标题 + 返回 | FilterBar → `tabs`（若为互斥分类）；粘顶搜索删除（已进标题行） | 底部 Tab 按 T6 改造 |
| settings | 无自绘头；删除无人引用的 `MobileTabBar.tsx`、`MobileDetailHeader.tsx` | 根列表搜索框 → `search`；详情页标题 → `useMobileHeader` | — | — |
| aiworkspace | `ownHeader`；首页手机头部；工作区 `.aiws-chrome-top` 的标题部分 | 首页：标题、搜索、筛选与刷新进更多菜单；工作区：~~标题 = 工作区名，工具按钮保留为内容浮层，位置下移到 `--buckyos-inset-top` 之下~~ 2026-12-01 改为不留浮层（§13）：标题 = 画布名，副标题 = 工作区名，画布选择器 → 列表按钮，主菜单第一层 → 更多菜单 | 首页分类分段控件 → `tabs` | FAB、状态坞底边距用底部 inset |
| users-agents | 内容内分区头 | 搜索 → `search`；添加 Agent / 添加用户 → 更多菜单 | — | — |
| my-network | 列表栏 h2 + 计数 + 操作按钮 | 标题、副标题 = 计数、操作进更多菜单、搜索 → `search` | 筛选 chips 保留为内容 | — |
| my-content | 手机上的 h1 + 刷新 | 标题、刷新进更多菜单 | Tab 列表 → `tabs` | — |
| market | 手机上的 PanelIntro 标题 | 标题由壳显示 | — | — |
| preview | — | TitleOverride → `useMobileHeader`；自动隐藏的浮动工具条保持，位置在 `--buckyos-inset-top` 之下 | — | — |

- [x] `mobileRedirectPath` 的 App（messagehub、homestation、task-center、aiworkspace）保持跳独立页，但独立页在浏览器窄屏下与 Sheet 外观一致（T3：同一个 `MobileAppHeader`、头像开 `MobileTaskbar`）。
- [x] 每个 App 的既有移动 e2e（`agent-browser.mobile.spec.ts`、`messagehub*.spec.ts`、`filebrowser*.spec.ts`、`homestation.spec.ts`、`ai-center.spec.ts` 等）按新结构改选择器；补“页面内不存在第二条标题条”的断言（例如断言 App 根元素内没有 `role=banner`/旧 testid）。

### T5. 主流手机浏览器适配（Desktop WebUI，贯穿 T2–T7）

- [x] `index.html` 的 `theme-color` 现在按系统明暗写死两色（`#f3f3f2` / `#141415`），不跟随用户在 Desktop 里选的主题，也不跟随标准类型标题行的底色。改为运行时维护一个 `<meta name="theme-color">`：Home 与全面屏 App 用当前页面底色 `--cp-bg`，标准类型 App 用标题行底色；主题切换、窗口切换时更新。
- [x] iOS Safari 26+：地址栏/工具栏在底部浮动。实测 `env(safe-area-inset-bottom)` 在工具栏展开和收起两种状态下的取值，保证 Footer Tab 不被工具栏盖住、工具栏随滚动收起时 Footer 同步收起而不是二者叠在一起。全面屏类型下不出现全宽有底色的顶部固定元素（§3.2）。
- [ ] Android Chrome：地址栏在顶部和在底部两种设置都验证；地址栏随滚动收起时 `100dvh` 变化不引起标题行、Footer 抖动（标题行与 Footer 用 `position: fixed` 相对布局视口定位，不依赖 `innerHeight` 计算）。
- [x] 软键盘：用 `visualViewport` 判断键盘，键盘打开时隐藏 Footer Tab，地址栏/搜索框获得焦点时第二行固定显示且不被键盘推出屏幕。
- [ ] `backdrop-filter` 性能：低端 Android 上同时存在的玻璃层（左区、右区、第二行、Footer）不超过 4 块；滚动中不改变玻璃层的尺寸，只用 `transform` / `opacity` 做显隐动画。
- [x] 过度滚动：Home 与 App 内容根元素设 `overscroll-behavior-y: contain`，避免 iOS 橡皮筋把浮动标题行一起拖动、Android 下拉触发整页刷新。
- [ ] 回归矩阵（每个 T 合入前至少跑与其相关的行）：

| 环境 | 宽度 | 必查 |
| --- | --- | --- |
| iOS Safari（iOS 模拟器，iOS 26 及以上） | 设备宽度 | 顶边、底部工具栏、键盘、主题色 |
| Android Chrome（`buckyos_dv` 模拟器） | 设备宽度 | 地址栏上/下、返回键、键盘 |
| 客户端 iOS / Android（模拟器） | — | T8 全部 |
| 桌面 Chrome 窄窗（Playwright 现有 `chromium` 项目，375×812） | 375 | 自动化 e2e |

- [x] Playwright 只用现有 `chromium` 项目 + `setViewportSize(375×812)` 跑本次新增的移动用例；本次不加 WebKit 项目（§8）。iOS Safari 的表现靠上表的模拟器手工回归。

### T6. Footer Tab 组件与迁移（Desktop WebUI）

现状：整个 WebUI 只有 HomeStation 有真正的底部 Tab（`app/homestation/NavRail.tsx` 的 `MobileTabBar`：5 个纯图标按钮，56px，上边框，贴底，不浮动、不随滚动隐藏；Toast 写死避让 72px）。Task Center 与 AI Center 叫 TabBar 的组件实际在顶部，由 T4 改为第二行。

- [x] 新组件 `src/components/FloatingTabBar.tsx`（Tailwind）：按 §3.4 绘制，props 为 `items: { id, label, icon, badge?, action? }[]`、`activeId`、`onSelect`、`scrollEl`；显隐用 T0 的 `scrollHide`；向内容根元素写 `--buckyos-inset-bottom`（含胶囊高度）。
- [x] HomeStation：`MobileTabBar` 改用 `FloatingTabBar`。搜索按钮移到标题行（T4），剩 4 项：动态、＋（发布，动作项）、待读（未读角标）、我（头像作图标）；每项加文字（现有 `aria-label` 的 i18n 键）。客户端 Tab 里（`presentation: 'tab'`）仍不显示它（客户端有自己的主导航）。Toast 偏移改读 `--buckyos-inset-bottom`。
- [x] 以后任何 App 要底部导航只能用 `FloatingTabBar`，写进 Desktop README（T9）。
- [x] e2e：`homestation.spec.ts` 增加 375 宽下 Feed 向上滚动 Tab 隐藏、向下滚动出现、键盘打开（聚焦发布输入框）时隐藏、最后一条内容不被盖住的用例。

### T7. 移动首页：只能上下滚动（Desktop WebUI）

> 2026-12-01 已撤回：首页恢复横向翻页与页点（§3.6、§10）。下列各项的纵向滚动部分（纵向排页、跨页拖放、拖动时自动滚动、`touch-action: pan-y`、壁纸固定、打开 App 时锁文档滚动）已删除；客户端模式（最后两项中的 `standaloneFrame`、`openApp`、搜索过滤、底部留白）保留。

- [x] `DesktopPages`：手机上不再用 Swiper，改为把各页按顺序纵向排在一个滚动容器里（不吸附、页间无分隔）；每页仍按现有 `layout.ts` 的网格与行数计算，存储格式不变（只改呈现，避免迁移布局数据）。桌面（宽屏）的翻页不变。
- [x] 删除手机上的页点行（`.desktop-mobile-pager`、`mobilePagerRowHeight`、`workspaceBottomPadding` 里的页点高度）。
- [x] `launcherGesture.ts`：手机上“长按前移动超过 12px”不再交给翻页，而是放给浏览器原生纵向滚动（图标与空白处设 `touch-action: pan-y`）；长按拖动、长按菜单不变。拖动图标靠近顶部/底部 48px 时自动滚动容器，松手落在指针所在页的格子。
- [x] “当前页”改为可见面积最大的那一页（用于“添加到桌面”等默认落点），替换现在由 Swiper 回调写入 store 的逻辑；右键菜单“移到上一页/下一页”保留。
- [x] 壁纸：手机上固定，不随滚动平移（`--desktop-viewport-progress` 固定为 0）；桌面全景壁纸不变。
- [x] 滚动容器用文档本身（`<main>` 不锁高度，现状即如此），让 iOS Safari / Android Chrome 的工具栏随滚动收起；首页标题行 `position: fixed`，按 §3.6 绘制，内容顶部留 `--buckyos-inset-top`，滚动后出现顶部渐隐遮罩。
- [x] 首页改为文档滚动后，`MobileWindowSheet`、`MobileTaskbar`、托盘弹层等覆盖层必须相对视口定位（`position: fixed`），不能相对首页容器 `absolute`，否则首页滚下去后打开 App，Sheet 会错位；打开 App 时锁住文档滚动（`overflow: hidden` 于 `html`），关闭后恢复原滚动位置。
- [x] 在客户端里（`container === 'mobile-app'` 且 `presentation === 'tab'`）运行时：不画首页标题行与 `MobileTaskbar`（客户端画，T8.4）；通过 `standaloneFrame` 连接客户端；打开 App 走 `standaloneFrame.openApp`；响应 `header.event { kind: 'search' }` 过滤图标（浏览器里首页搜索仍用 `AllAppsPanel`）；底部留白用 `--buckyos-inset-bottom`（含客户端主导航）；用 `observeScroll` 上报滚动。
- [x] e2e：`desktop.spec.ts` 的手机用例改为纵向滚动（没有 `.swiper`、没有页点；第二页图标可通过滚动到达；拖动图标跨页）；客户端模式用 `?` 参数或注入 `getBuckyApi().env` 模拟 `mobile-app` + `tab`，断言不画标题行、打开 App 调用 `openApp`。

### T8. 客户端（BuckyOSApp）

#### T8.1 容器 Header 改为新规格

- [x] `AppContainer.tsx` 改用 T0 的共享模型渲染 §3.1–3.3：左区头像（主窗口根页）/返回 + 列表按钮；标题区两行 + 下拉；右区胶囊[搜索?, ⋯, −]；第二行三种 kind。现有搜索输入（`HeaderSearch`）保留并按 §3.1 调整。
- [x] 头像点开**客户端系统抽屉**（从左滑出，新组件，结构同 `StatusBar.md`“侧边栏”）：账号区（复用 `AccountArea` 的头像、两行文字与 Zone 切换菜单）、回到首页、已打开应用（`AppSwitcher` 的列表内容并入此处，保留“Tab 视图可切不可关”）、设置、系统信息。Header 上单独的 Layers 应用切换按钮删除，Home 上的“已打开 N 个”胶囊删除。（2026-12-01 改为与浏览器相同的浮动 taskbar，§3.7。）
- [x] 全面屏类型：内容视图的矩形从屏幕顶边开始（改 `useStage` / `content_layout` 的计算），左区按钮、右区胶囊、第二行胶囊、标题区都用 `useBlock` 声明为浮层；标题行与第二行的覆盖高度通过 `frame.insets` 发给页面（T1）。顶部渐隐遮罩只是视觉层，不 block 触摸。
- [x] 标准类型：保持内容视图在标题行（含第二行）下方；`frame.insets.top = 0`。
- [x] 底部：内容视图延伸到屏幕底边，`frame.insets.bottom` = 底部系统手势区高度（`--mobile-system-bottom`），去掉 `.container-foot` 的不透明条，让页面自己给底部留白（iOS 底部 Home 指示条区域可见内容，符合全面屏）。
- [x] 更多菜单：App 项（`header.menu`）在前，系统项在后：传输（如容器已支持）、“关闭应用”保持最后。图标名（非 `data:` 图片）映射到客户端 lucide 图标表，未知名称不显示图标。
- [ ] 安卓/iOS 状态栏图标明暗：全面屏类型下跟随页面顶部底色（由 `FrameInit.theme` 与页面上报的 `theme-color` 决定；页面未上报时跟随主题），沿用 `BuckySystemBars.setTheme` 与 `overrideUserInterfaceStyle`。
- 验收：`header.test.ts`、`pnpm build`；模拟器上用 `test/mobile/container.py` 跑现有用例不回退，并新增“全面屏内容通到顶边、胶囊可点、内容在胶囊之外可点”的用例。

#### T8.2 Tab 视图也用系统标题行

- [x] 消息 Tab、动态 Tab 的内容视图（`presentation: 'tab'`）改为显示系统标题行：类型 `immersive`，左区头像（打开 T8.1 的系统抽屉），标题/菜单/第二行取该视图已上报的 `snapshot.headers[viewId]`（现在被存下但不显示）。删除 `.phone-strip`。
- [x] 动态 Tab 的 `.feed-bar` 分段控件（Home Station / 全部动态）改为标题区下拉（`title_menu`），选中写 `mobileFeed` 的逻辑不变；“全部动态”是客户端 React 页面，也用同一个标题行组件。
- [x] 设置 Tab 的 `PageHeader` 改为同一个标题行组件（标准类型，左区头像），使五个 Tab 顶部一致。

#### T8.3 手机主导航改为浮动胶囊

- [x] `PhoneNav.tsx` + `shell.css` 按 §3.4 重做：浮动玻璃胶囊，“＋”为动作项；删除顶部 2px 指示条；角标沿用现有未读数与动态“open”标记。
- [x] 内容视图（消息、动态、首页）的矩形延伸到胶囊下面，胶囊用 `useBlock` 保留触摸；`frame.insets.bottom` 包含胶囊高度 + 底边距。
- [x] 滚动显隐：原生内容视图的滚动经 `frame.scroll` 上报（T1），客户端 React 页面（全部动态、设置）用 `scrollHide` 直接监听；两者都喂给 T0 的状态机。隐藏时 `frame.insets.bottom` 不变（避免页面重排），只是胶囊移出屏幕。
- [x] Toast 的固定 76px 改为引用 Footer 的高度与显隐状态。

#### T8.4 首页改为加载修改后的 WebUI 桌面

- [x] 首页 Tab 改为一个 `presentation: 'tab'` 的内容视图，加载当前 Zone 的 `/`（T7 的纵向滚动桌面），与消息、动态 Tab 相同的视图管理（不计入 5 个视图的淘汰上限，不可关闭）。
- [x] 首页的系统标题行：类型 `immersive`，左区头像（系统抽屉），无标题文字，右区胶囊[搜索, ⋯]，没有最小化。搜索经 `header.event { kind: 'search' }` 交给 WebUI 桌面过滤图标（T7 实现过滤）。
- [x] 原 `PhoneHome` 的内容去向：账号区与 Zone 切换 → 系统抽屉顶部；已打开应用胶囊 → 系统抽屉；会话提示、升级提示 → 首页标题行下方的客户端横幅（React 浮层，`useBlock`）；音乐卡片 → WebUI 桌面已有音乐 Widget 时由它承担，客户端的后台音频服务不变；应用网格、搜索、固定快捷方式 → WebUI 桌面自己的布局（客户端 `useShortcuts` 删除）。Zone 未登录、首个 Zone 引导（`FirstZone`）仍由客户端 React 页面显示，不加载内容视图。
- [x] WebUI 桌面在客户端里打开 App 一律走 `standaloneFrame.openApp`（客户端打开原生内容视图），不在页面内开 `MobileWindowSheet`（T7）。

### T9. 文档、手册与验收

- [x] 同步修订（与对应代码在同一变更里）：
  - `buckyos-websdk/SDK.md`“移动端的 Header”、`doc/modules/pikg.md`（T1）。
  - `buckyos/doc/App 安装协议.md` §2 窗口声明表（T1）。
  - `buckyos/src/apps/jarvis_agent/agent/cmd_skills/buckyos_app_dev/references/package.md`（`mobile_header` 取值；按 `AGENTS.md` cmd_skills 联动规则）。
  - `buckyos/product/desktop/StatusBar.md`：移动逻辑一节改为本文 §2、§3（标准/全面屏、头像抽屉、更多菜单内容）。
  - `BuckyOSApp/doc/当前需求文档.md`“应用容器”“手机 Tab”与 `buckyos app 新版本系统设计.md` §6.5–6.6（Header 风格名称、应用切换并入抽屉）。
  - `buckyos/src/frame/desktop/README.md`：说明 `useMobileHeader` / `useWindowMenu` / `useAppScrollContainer` 是 App 接入手机标题行的唯一方式。
- [ ] 每个 T 合入时回答 `AGENTS.md` 要求的四个问题（改了什么、为什么、跑了什么验证、未验证项），并附 375 宽明暗两套截图。

---

## 7. 总体验收

1. 第 1 节列出的 8 个应用在手机上是标准类型，其余内置 App 与第三方缺省是全面屏类型；任何 App、任何页面在手机上都只有一条标题行（浏览器 Desktop、浏览器独立页 `/app/<id>`、客户端三种宿主都检查）。
2. 主窗口根页左上是头像，点开系统 taskbar / 系统抽屉；二级页是返回；列表按钮在声明了它的 App 上出现并能开关 App 的列表抽屉。
3. 标题两行显示正确，下拉可选；搜索、⋯、− 在同一胶囊；“⋯”里是当前窗口登记的菜单项 + 系统项，切换窗口后菜单随之变化。
4. Files 的路径第二行、Agent 浏览器的地址栏第二行可用；全面屏类型里第二行随滚动收起、回顶出现。
5. Footer Tab 是浮动胶囊；向上滚动消失、向下滚动出现；键盘打开时不显示；内容最后一行不被盖住。
6. 移动首页只能上下滚动，没有页点；在客户端首页 Tab 里显示同一个桌面。
7. iOS Safari、Android Chrome 下没有内容被系统栏/浏览器工具栏遮挡，状态栏颜色与页面顶部一致。
8. 既有 e2e（`desktop.spec.ts`、`standalone-apps.spec.ts`、各 App 的 mobile 用例）全部通过或已按新规格更新；客户端 `test/mobile/container.py` 不回退。

## 8. 已定决定与风险

以下决定已于 2026-11-29 确认，实施时直接执行。

| 项 | 决定 | 状态 |
| --- | --- | --- |
| “列表显示（可选）”的含义 | App 自己的列表/侧栏抽屉按钮（§2 第 3 条） | 已确认 |
| 全面屏的协议名 | `immersive`（避免与显示模式全屏混淆），中文称“全面屏” | 已确认 |
| 标题区对齐 | 左对齐，紧随左区 | 已确认 |
| 浏览器独立页的最小化 | 回到桌面（`history.back()` 或打开 `/`），App 状态不保留 | 已确认 |
| 客户端首页原有内容的去向 | 按 T8.4 | 已确认 |
| Sys-test 在手机上出现 | 放开 `supportedFormFactors`，类型为标准（T4.1） | 已确认 |
| `mobile_header` 改名对已发布 AppDoc | 开发期不兼容，声明了 `compact` 的外部 AppDoc 会解析失败 | 已确认；合入说明里写明 |
| 原生内容视图的滚动上报依赖页面接入 `AppFrameClient.observeScroll`；未接入的第三方页面 Footer 不会随滚动隐藏 | 接受；宿主不做原生 scrollView 观察 | 已确认 |
| Playwright WebKit 项目 | 本次不加，只用现有 `chromium` 项目 + `setViewportSize`；以后要加时属于新增测试依赖，先问用户 | 已确认 |

## 9. 实施记录（2026-11-29）

三个仓库的改动都在工作区里，未提交。勾选的项已实现并有自动化或模拟器验证；未勾选的项见下。

### 9.1 验证

- websdk：`jest tests/app_frame_native.test.ts tests/open_app.test.ts` 通过（含新字段读取与限长、`frame.insets` / `frame.scroll` 往返、`observeScroll` 合帧）；`deno test cli/tests/pikg_test.ts` 通过；`dist/` 已重新构建。全量 jest 余 3 个与本次无关的失败（本机 Zone 环境、`provision_activate`、`app_frame_transfer` 的 TS lib）。
- buckyos：`cargo test -p buckyos-api app_doc` 通过；Desktop `tsc -b` 无错误；`tests/datamodel/appframe-*.test.ts`（Deno）通过；`desktop.spec.ts` 新增的手机用例（明/暗标题行、纵向首页、跨页拖动、iframe App 的 `setHeader`、客户端 Home Tab）与 `standalone-apps.spec.ts` 通过；各 App 的手机用例见各自 spec。
- BuckyOSApp：`tsc` 无错误，`vitest` 185 个通过（`frameHosts.test.ts` 新增 header.v2 用例）。
- Desktop 全量 e2e（默认配置，chromium，新起的开发服务器）：943 个用例中 831 通过、52 跳过、60 失败。逐个核对后，失败都不是本次改动造成的：其中 23 个在未改动的 HEAD 上（另起 worktree）同样失败（平板拖动、desktop-widgets、system-info-widget、agent-setup、sso-admin、ndm-upload、FB-01/02、systest 等），其余在各 App 迁移前的基线里就失败（ai-center 的 “Est. Cost” 文案、Playground 中文、App Service 的 WebSDK 未初始化、Message Hub 的 9 个、settings:220、users-agents:5）；另有 11 个是仍在用已移进标题行的控件作探针（已改，重跑通过），3 个是负载下的偶发（单独重跑通过）。`desktop-i18n.spec.ts`、`zone-link.spec.ts` 因 `apps/shared/locale` 是 CommonJS 而无法加载（原有问题），未计入。
- iOS 26 模拟器：Safari 打开 Desktop 开发服务器，检查首页标题行与纵向滚动、底部浮动工具栏、标准/全面屏 App、搜索态、长按菜单与长按拖动；客户端检查首页与设置的标题行、系统抽屉、浮动主导航。
- 客户端对 DV Zone（`test.buckyos.io`，iOS 26 模拟器，2026-11-30）：首页 Tab 是 Zone 的 WebUI 桌面，在全面屏标题行（头像、搜索/⋯）下，滚动时浮动主导航收起、渐隐出现，回滚复原；设置（全面屏）的搜索、子页返回、最小化；文件（标准）的路径第二行、列表按钮、App 内返回；消息 Tab 的 Tab 第二行与会话页返回；动态 Tab 的标题下拉、Tab 第二行随滚动收起；系统抽屉。`test/mobile/container.py frame switching history` 全部通过（17 项）。
  - 实测修掉的问题：搜索态与普通态切换后，头像/返回和“取消”点不到（触摸落到下面的内容视图）。原因是 `SystemHeader` 两种状态的第一个 `Blocked` 被 React 复用、只换了标签，`useBlock` 仍登记着已脱离文档的旧元素；`useBlock` 改为每次渲染后按 ref 当前的元素重新登记。另外：抽屉的“已打开应用”不再列出首页的桌面视图；标题行搜索框关闭自动大写/纠错、去掉表单输入框的聚焦描边；标题下拉里客户端的选项与页面的选项之间加分隔线。`test/mobile/client.py` 的 `tap()` 先按 − 收起前台 App 再从首页点图标（只有前台页面能打开别的 App）。

### 9.2 未完成或未验证

- Android Chrome（地址栏上/下）、低端 Android 的 `backdrop-filter` 性能未实测；客户端 Android 未构建。
- 客户端只在 iOS 模拟器对 DV Zone 实测过（见 9.1）；`container.py` 的其余各组（`session`、`crash`、`windows`、`downloads`、`security`、`leaks`、`activation`）本次未跑。打开 App 时状态栏短暂变为深色字（过渡中），未查。
- 状态栏图标明暗（T8.1 最后一项）未改，仍跟随主题。
- 各 App 遗留：Message Hub 会话页的搜索仍是会话自己的浮动按钮（需要 `ConversationSurface` 暴露搜索），详情面板仍有自己的头部，会话历史不滚到标题行下面；AI Workspace 数据模式与展开视图的子页头部仍在（2026-12-01 已并入标题行，见 §13）；Preview 的图片不通到顶边；Text Editor 启动时可能把同一文件打开两次（原有问题）。
- 没有 `header.v2` 的旧客户端只收到 `{ title, back }`，各 App 移到标题行的搜索、菜单、第二行在其中没有位置，直到客户端更新。
- 外部已发布、声明了 `mobile_header: "compact"` 的 AppDoc 会在 Rust 端解析失败（§4.2，开发期接受）。

## 10. 2026-12-01 修订

需求（口述）：

- 移动版桌面还是用之前左右滚动的版本，上下滚动 + 小部件太奇怪了。移动 App 版和移动浏览器版的桌面区别只在 Header 和底部 Tab（浏览器没有）。
- 用户头像在连上 Zone 后用 Zone 里保存的用户头像。点头像侧滑出来的系统 taskbar，App 版和移动浏览器的体验一致。考虑全面屏效果，taskbar 不通到顶和底，用一个底盘（类似 AI Workspace 的左侧工具栏），用户头像有一半在底盘外。
- 在 HomeStation 里看 Feed 详情时，下面的 Tab 不应该出来。

实施：

- Desktop WebUI：`DesktopRoute` 的手机首页恢复 Swiper 横向翻页和页点行（`mobilePagerRowHeight`、`.desktop-mobile-pager`），删去纵向排页、跨页拖放（`moveItemToPage`）、拖动自动滚动（`launcherGesture` 的 `onDropElsewhere` / `scrollEdges`）、首页标题行的渐隐与打开 App 时的文档滚动锁；壁纸随翻页平移。客户端 Home Tab 的页点行在 `frame.insets.bottom` 之上。`MobileTaskbar` 按 §3.7 画成浮动底盘，`taskbarMetrics` / `taskbarTop` / `taskbarBottom` 加在 `shared/appframe/metrics.ts`。HomeStation 的底部 Tab 只在根页显示。
- 客户端：`SystemDrawer` 按 §3.7 重写（与 `MobileTaskbar` 同结构、同尺寸）；标题行、taskbar、账号区的头像改用 `useAccountAvatar`（`features/zone/accountAvatar.ts`：已登录时读 Zone 的 `user.get`，5 分钟内不重读）；`navStepsAside` 改为任何 Tab 的页面有返回时主导航让开（HomeStation 的 Feed 详情、Message Hub 的会话）。
- 客户端：切换 Tab、重新打开 App 后页面内容跑到标题行下面。原因是标题行重新挂载时先报高度 0，客户端先后发出 `frame.insets` 的 0 和实际高度；两条消息各是一次异步命令（`content_emit`），到达页面的顺序可能颠倒，页面留在 0。修正：标题行量到高度之前不报、宿主不发（`SystemHeader`、`AppContainer`、`PhoneTabPage`）；`FrameHosts` 让同一视图的消息按发出顺序逐条送达（前一条最多等 1 秒）。
- 系统 taskbar 去掉“设置”“系统信息”两个按钮（浏览器与客户端）。
- 客户端首页 Tab 里点 Jarvis 引导：经 `agentGuide.open()` → `desktopUIStore.openAppWindow` 打开的窗口（创建 Agent 向导、Agent 主页、Users and Agents、Widget 打开的 App）原先在首页页面内开成 Sheet，压在客户端首页的标题行下面。现在桌面在客户端里运行时给 store 设 `setWindowOpener(openStandaloneWindow)`，这些窗口一律由客户端在自己的视图里打开。创建 Agent 向导（全面屏、`contentPadding: 'none'`）的顶部步骤条和底部按钮按 `--buckyos-inset-top/bottom` 留白。
- 桌面上的 Jarvis 引导入口改名为 “My Agent”（`apps.agentGuide`，中英文都是 My Agent；新账号的种子快捷方式为 `My Agent.lnk`，已有账号桌面文件夹里的 `Jarvis.lnk` 文件名不变，图标显示的名称随翻译变）；“开始使用”便签里的说明同步改。
- HomeStation 手机版：头像旁加列表按钮（`list`），点开左侧抽屉 `FeedDrawer`：内容类型（全部、已关注、资讯、图片、视频、长文）、AI Thread（各 Thread 与“+ AI Thread”）、话题。标题行不再有第二行 tabs，Feed 上方的 Thread/话题行也去掉，空间留给 Feed 列表；副标题写当前的类型或话题和阅读模式（如“视频 · 标准”）。抽屉打开时返回先关抽屉。桌面版 `FilterBar` 不变。

## 11. 2026-12-01 修订：手机浏览器里系统应用不开新页面

需求（口述）：在 iOS 上通过浏览器使用 BuckyOS 仍是主要方式。手机浏览器里 MessageHub、HomeStation 原先设计成离开桌面打开（独立页 / 新标签页），用户反馈体验差，更喜欢点头像滑出 taskbar 切换应用。系统应用都默认不用新窗口打开；第三方应用默认还是开新窗口。

实施（取代 §2 第 5 条、T4 中“`mobileRedirectPath` 的 App 保持跳独立页”的做法）：

- 删除 `WindowManifest.mobileRedirectPath` 及其三处跳转（`DesktopRoute` 点图标、`DesktopUIStore.openApp`、`openAppRequest`）。MessageHub、HomeStation、Task Center、AI Workspace 在手机浏览器里与其它系统应用一样在首页之上的窗口里打开，经头像 → 系统 taskbar 切换。
- 首页标题行的托盘（消息、通知、任务）与应用之间指向系统应用地址的链接（通知卡片的站内链接、Workflow 运行页菜单里的“任务中心”、AI Center 试用结果里的任务链接）改走 `openAppAddress` / `openAppLink`（`app/openApp.ts`；地址反解是 `app/standalone/address.ts` 的 `systemAppOfAddress`），在窗口里打开，不再离开桌面或开新标签页。
- 有自己 Web host 的已安装 App：手机浏览器里由 store 的窗口打开器交给 `openSiteTab`（`app/standalone/host.ts`），点按触发时开新标签页，否则（如 `/?open-app=` 随页面加载到达）在当前标签页打开。宽屏桌面与 BuckyOS 客户端不变。
- 独立页路由保留，供直接链接、客户端的应用视图和桌面浏览器使用。

已知限制：手机外壳只挂载最前面的窗口，切到别的应用再切回来时应用会重新挂载（例如 MessageHub 回到默认会话，不在原来打开的会话里）。这对所有系统应用都是原有行为，本次未改。

## 12. 2026-12-01 修订：手机上的 Preview

反馈（口述）：手机上用 Preview 时 1）放大缩小卡顿，还容易触发浏览器刷新；2）没有适配全面屏，上面是黑的；3）改版后在 MessageHub 里点附件，标题行没有替换，Preview 顶部的工具栏被 MessageHub 的会话标题盖住。

实施：

- MessageHub 的附件查看器（`components/conversation/media/MessageMediaHost.tsx`）在手机窗口里（`useFormFactor() === 'mobile'` 且在窗口作用域内）接管标题行：标题是当前文件名，副标题是“第几个 / 共几个”，返回关闭查看器；用 §4.3 新增的 `useMobileHeader(..., { cover: true })`，会话的列表按钮、搜索、“更多”菜单项在查看器打开期间不显示。查看器内容从 `--buckyos-inset-top` 以下开始，工具栏不再压在标题行下面；工具栏不再重复文件名和关闭按钮（`titleInHost`）。原来手机上这里没有可用的关闭方式：工具栏的 ✕ 在标题行下面，标题行的返回只把下面的 MessageHub 退回列表。电脑上的弹层不变。
- 全面屏：手机上 Preview App 窗口和 MessageHub 查看器的底色改用窗口的 `--cp-bg`（原来是更深的 `--cp-bg-strong`），从屏幕顶边（状态栏、标题行下面）到底边是同一个颜色。iOS 26 Safari 自己画状态栏那一条（页面从状态栏下面开始，`env(safe-area-inset-top)` 为 0，`theme-color` 不起作用），颜色取自窗口，原来与 Preview 的底色不同；添加到主屏幕的 Web App 里页面画到状态栏下面。
- 双指缩放（`ContentPreview` 的图片舞台）：原来手指移动时仍带 120ms 的 `transform` 过渡，图片落后于手指；每一帧按上一帧尚未画出的缩放比例连乘，快速捏合会跳；每一帧都让整个查看器重渲染（缩放百分比）。改为以双指落下时的视图为基准计算缩放和平移（两指中点下的内容跟着中点走），手势中关闭过渡、结束时才上报缩放；缩到小于适合屏幕时松手回到适合屏幕；抬起一指后另一指继续平移。查看器根元素设 `touch-action: pan-x pan-y`，双指在工具栏、边距、加载中的条目上也不缩放整个页面（内嵌 `inline` 变体不设）。
- 标题行左侧的返回（或返回 + 列表）胶囊原来不贴左边：共用的 `HeaderCapsule` 带 `ml-auto`（本为右侧胶囊而设），左侧胶囊也被推到左半边的最右、紧挨标题，只有一个返回按钮时最明显。现在 `HeaderCapsule` 不带外边距，由所在的一侧决定位置；首页标题行的托盘胶囊自己传 `ml-auto`。
- 防止下拉刷新：手机首页的 `overscroll-behavior: none` 从只设在 `html` 改为 `html` 和 `body` 都设（与 App 独立页一致）；PDF（pdf.js）、表格、文本渲染器和信息面板的滚动容器加 `overscroll-behavior: contain`，滚到头不再把手势传给页面。

验证：`tsc -b`；改动文件 `eslint` 无新问题（`PdfJsRenderer.tsx:138` 的 `set-state-in-effect` 是原有的）。iOS 26.0 模拟器 Safari（iPhone 17）上：MessageHub 里点图片后标题行是文件名和“3 of 5”，工具栏在标题行下面，返回关闭查看器、标题行回到会话；双指放大 6 倍后图片缩放正好 6 倍、页面缩放仍为 1，捏小后回到适合屏幕。在模拟器里没能复现下拉刷新（文档不可滚动时从标题行或 PDF 上下拉都不刷新，去掉所有 `overscroll-behavior` 也不刷新），上面两条防护没有在模拟器里得到对比验证；真机 iOS Safari 与 Android Chrome 未验证。

## 13. 2026-12-01 修订：AI Workspace 手机上只有一条标题行

反馈（口述）：AI Workspace 移动版有双 title bar，应该合并成一个（两条的结构基本一致）。

原因：T4.2 只把工作区名放进了系统标题行（返回 · 工作区名 · 最小化），工作区自己的手机工具条 `PhoneTools`（画布图标和画布名 ▾ · 编辑流式页时的撤销/重做 · 主菜单 ⋯）仍浮在它下面；数据模式（树的头部：返回画布 · 主菜单；编辑器的顶栏：返回 · 对象名 · 已打开数 · ⋯）、展开视图（返回画布 · 名称 · ⋯）和数据控件的独立页（返回 · 名称 · ⋯）也各有一条顶栏。

实施（`src/frame/desktop/src/app/aiworkspace/`）：

- `ui/phone/titleRow.tsx` 的 `usePhoneRow`：工作区的每一屏把标题、副标题、列表按钮、返回和菜单交给系统标题行，不再画自己的顶栏。菜单的第一层进标题行的“更多”（`useWindowMenu`）；有下一级的项选中后以工作区自己的底部面板打开那一级（与 Files 的做法相同），没有下一级的直接执行，禁用的项选中时用通知说明原因。返回按需挂载，保证晚于外壳的“离开工作区”登记、先被执行。
- 画布（`ui/shell/MainToolbar.tsx` 的 `PhoneTitle`，取代 `PhoneTools`）：标题 = 画布名，副标题 = 工作区名；列表按钮打开画布选择器（`PhoneSurfacePicker`，铺在标题行下方，标题行的列表按钮、返回、Esc 都能关上；手机上不再有选择器自己的头部——工作区名在副标题里，回到首页用标题行的返回）；“更多”是手机主菜单的第一层，编辑流式页且有可撤销/重做的修改时，“撤销”“重做”排在最前。没有画布的空工作区标题 = 工作区名。
- 数据模式（`ui/datamode/PhoneDataMode.tsx`）：树这一层标题“数据模式”、副标题工作区名，返回回到画布，“更多”是主菜单；树的搜索行末尾放已打开数和 ＋（`ObjectTree` 手机上不画头部）。编辑器这一层标题 = 对象名，返回回到树（从画布“展开”进来的回到画布），“更多”的第一项是“已打开的对象（N）”，其后是原来 ⋯ 的内容。删除了 `PhoneMenu.tsx`。
- 展开视图（`ui/phone/ExpandView.tsx`）：以 `cover` 方式接管标题行（画布的列表按钮和主菜单此时不出现），标题 = 数据名，副标题 = 画布名，返回回到画布，“更多”是该 Block 的菜单（排列、关系等组折叠为下一级）。
- 数据控件的独立页（`ui/controls/data/ControlPage.tsx`）：手机上标题 = 控件名，副标题 = 工作区名，返回回到画布，“更多”是控件发布的动作；电脑上的顶栏不变。
- 外壳（`ui/shell/WorkspaceShell.tsx` 的 `PhoneShellRow`）：工作区名和“返回 = 离开工作区”由外壳的第一个子组件登记，各屏的登记在它之后，覆盖它的标题、先于它处理返回。
- 版式：流式页、提示条、状态坞不再为浮动工具条留 64/72px，从标题行下方 12px 开始（`aiworkspace.css`、`ui/phone/phone.css`）；数据模式、展开视图、控件独立页从 `--aiws-inset-top` 以下开始。
- Desktop：`MobileAppHeader` 的“更多”菜单项带 `data-menu-id`（测试按 id 找项）。

验证：`tsc -p tsconfig.app.json`、`tsconfig.node.json` 无错误；改动文件 `eslint` 无新问题（`SurfacePicker.tsx` 的 `react-hooks/use-memo` 与一条多余的 disable 是原有的）。浏览器 375×812（Desktop mock 外壳 + 本地 aiworkspace 后端）逐屏检查画布、选择器、主菜单与其下一级、数据模式两层、展开视图的标题行与返回；宽屏的标题区不变。`tests/e2e/pages/aiworkspace-phone.spec.ts` 4 个通过。真实后端的手机用例（`tests/aiworkspace/` 的 phone、mobile 全部，datamode、surfaces、datasource、cover、jarvis、acl-editor 的手机部分）按新结构改写后 25 个全部通过；`print.spec.ts` 在本机无法加载（`@print/fonts` 被当作 CommonJS，HEAD 上同样），未跑。两点运行条件（都是原有问题，未改）：`playwright.aiworkspace.config.ts` 的生产构建服务在本机 5 分钟内起不来（只有离线用例需要它），这次用去掉它的临时配置跑；用 `api.demo` 建工作区的用例在 Node 里加载 `src/apps/shared/locale.ts` 时按 CommonJS 失败，这次跑时临时在 `src/apps/shared/` 放了 `{"type":"module"}` 的 package.json，跑完已删。`aiworkspace-i18n.test.ts` 与 HEAD 相同（3 项原有失败），本次删去 4 个不再使用的文案键（各语言表同步）。

已知取舍：撤销/重做从一次点按变为两次（“更多” → 撤销）；第一层菜单是系统的下拉菜单，第二层是工作区的底部面板，两种样式。在工作区自己的域名下，工作区的底部面板会盖住标题行（面板层 z 95），这时点遮罩关闭面板。系统的下拉菜单关闭时有淡出，期间透明遮罩仍盖着屏幕，紧接着的一次触摸会落在遮罩上（测试辅助 `openPhoneMenu` 等它消失）。未在 iOS 模拟器 / 真机和 BuckyOS 客户端（`header.v2` 转发的标题行）里验证。


## 14. 2026-12-01 修订：手机上 HomeStation 的媒体查看

反馈（口述）：移动端 HomeStation 点击媒体似乎没有用 Preview（或打开方式不对），Preview 不是全屏查看，标题栏有明显的黑区。

原因：HomeStation 的图片和附件用窗口对话框打开（`size: 'lg'`）——手机上是一张带 ✕ 和“Image 1 of 3”标题的卡片，压在 HomeStation 自己的标题行下面，四周是遮罩，图片框在灰色边里。HomeStation 挂了自己的对话框层（`HomeStationView.tsx`，`fullscreen: false`），这一层在 App 的内容里：在独立页（`/homestation`）里它和标题行同在一个层叠上下文，z 90 的遮罩连标题行一起盖住；在外壳的窗口里遮罩从屏幕顶边开始，标题行浮在它上面。帖子详情页的图片是一个内嵌的小预览框，没有办法全屏看。

实施：

- 共用的手机查看页 `components/PhonePreview.tsx`：`ContentPreview` 作为窗口的一页，标题行的标题是当前条目名、副标题“第几个 / 共几个”，返回关闭（`useMobileHeader(..., { cover: true })` + `useMobileBackHandler`），底色 `--cp-bg`。MessageHub 的手机查看器改用它（原来的 `ViewerTitle` 删去）。
- 窗口对话框（`desktop/windows/dialogs.tsx`）：在手机窗口里（`surface === 'mobile'` 且在窗口作用域内），全屏对话框是窗口的一页（`WindowDialogPage`）——铺满窗口、从状态栏和标题行下面开始是同一底色，正文从标题行下方开始（对话框层的上边距，或 App 自己的对话框层里的 `--buckyos-inset-top`）；标题行显示对话框标题、返回关闭它，不画自己的标题和 ✕。正文可以再用 `cover` 换掉标题行的内容。API 新增 `fullscreenAsPage`。不在窗口里的手机页面（HomeStation 门户）全屏对话框仍是原来的卡片。
- HomeStation：`card/mediaViewer.tsx` 的 `useMediaViewer`，手机窗口里图片（`MediaStrip.tsx`）和附件（`ObjectAttachment.tsx`）以全屏对话框打开 `PhonePreview`，电脑上仍是大对话框；HomeStation 的对话框层允许全屏（它是系统 App）。手机上帖子详情的图片按 Feed 的样子排（`MediaGrid`），点开进同一个查看页，返回回到详情页。
- 独立页（`app/standalone/StandalonePage.tsx`）：App 的内容放进自己的层叠上下文（`isolate`），在标题行之下，与外壳的窗口一致——App 自己铺满的页（查看器、全屏对话框）不再盖住标题行和它的返回。原来 `/messagehub` 独立页里点图片，查看器同样盖住了标题行的返回。
- 沉浸式阅读（`ImmersiveMode.tsx`）：在外壳的窗口里它自己的顶行（✕、“同一视图”、计数）原来压在标题行下面；手机上改为从标题行下方开始、不画 ✕（标题行的返回本来就退出沉浸式）。

验证：`tsc -b`；改动文件 `eslint` 无问题。浏览器 390×844（外壳）：点 Feed 里的图片是全屏页，标题行“Feed card design v1 / 1 of 3”、返回和最小化，没有搜索和“更多”，页和预览底色相同；→ 键换图后标题行变“v2 / 2 of 3”；返回回到 Feed；详情页的图片点开、返回回到详情页。iOS 26.0 模拟器（iPhone 17，主屏幕 Web App）：同样全屏、顶边到底边同一底色，点箭头换图标题跟着变，返回回到 Feed 原位置。e2e：`homestation.spec.ts` 手机组新增“图片铺满窗口”一条，文件附件、沉浸式两条改为用标题行的返回关闭。

左右滑动换图（同日追加，`components/ContentPreview.tsx` 的图片舞台）：原来 `ContentPreview` 只能点两侧箭头或用键盘换条目，箭头随工具栏自动隐藏，手机上要先点一下。现在一根手指横向划过不比舞台宽的图片（适合屏幕，或放大后仍不超出宽度）就换到会话里的上一张 / 下一张，条件与两侧箭头相同（多于一项、不是 `silent`、不是 `inline`）：图片跟着手指走（朝没有下一张的方向只走三成），松手时超过舞台宽度的 20 % 或是快速一划（末段速度 > 0.4 px/ms，或 250 ms 内划过 16 px 以上）就换，否则回弹。换的时候下一张立即接替，从它本来在旁边的位置滑入（220 ms；减少动态效果时不动画），所以连续快划每次都换一张。触摸移动 8 px 后才判定是平移还是滑动；比舞台宽的图片仍是平移；鼠标和滚轮不触发滑动。只有图片能滑：视频、PDF、文本、错误页仍用箭头或键盘。验证：e2e `homestation.spec.ts` 手机组新增一条（CDP 触摸：第一张往右划回弹、慢拖回弹、快划和长划都换、间隔 150 ms 连划两次换两张、最后一张往左划回弹、每次停在中间）；iOS 26.0 模拟器 Web App 里左右划、连划两次、双指放大后横拖是平移不换图。

HomeStation Feed 下面的灰条（同日追加）：底栏收起时 Feed 下面露出约 104pt 的一条灰色。两个来源：一是手机窗口（`MobileWindowSheet`）在底部让出安全区和死区（34 + 8），露出窗口自己的底色；二是 iOS 26 添加到主屏幕的 Web App（`black-translucent` + `viewport-fit=cover`）的视口问题——页面从屏幕顶边开始排，但视口只有屏幕高度减状态栏（iPhone 17：812 / 874pt），`position: fixed; inset: 0` 在离底边 62pt 处结束，下面那条页面画不到（`100lvh` 的固定元素也在 812 处被裁掉），只显示 body 的背景色；Home 指示条就在这一条里。iOS 26.0 与 26.3 模拟器上一样（Safari 26.1 的说明里有修过类似问题的条目，这里没有消失）。实施：
- `desktop/safeArea.ts` 的 `viewportGap()`：主屏幕 Web App 里（`navigator.standalone` 或 `display-mode: standalone`）量出 `100lvh − innerHeight`，其他情况为 0。`useSafeAreaInsets` 的底部安全区只算视口内的部分（`max(0, 安全区 − gap)`），有 gap 时把同样的值写进文档的 `--sab`；`FloatingTabBar` 改读 `var(--sab, env(safe-area-inset-bottom))`。于是窗口不再为视口外的 Home 指示条让 34pt，底栏离视口底边 16pt（原来 38pt）。App 里直接写 `env(safe-area-inset-bottom)` 的 30 来处没有改，有 gap 时它们只是多留一点底边。
- `desktop/windows/bottomGround.ts` 的 `useBottomGround`：取窗口内容底边（让出的那条上方 1px、左边缘，避开居中的底栏和提示）往上第一个不透明的背景色；内容变化（换页、查看器打开关闭）和视口变化时重取。手机窗口底部让出的那条用这个颜色画（`mobile-window-bottom-ground`），有 gap 时 `html` 和 `body` 的背景也设成它（iOS 取的是 body 的，稍有延迟），窗口关闭时还原。App 不必改动；底部是什么颜色那条就是什么颜色，HomeStation 的 Feed 是白色，查看页是 `--cp-bg`。
- 没有把窗口改成内容延伸到底边（设计文档里客户端的做法）：Settings、Users & Agents、Task Center、Preview、App Service 等 10 个全屏 App 还没有按 `--buckyos-inset-bottom` 给底部留白，这样改会让它们的底部操作压到 Home 指示条上。
验证：浏览器 390×844 外壳里窗口底部 8pt 那条与 HomeStation 同色，打开图片查看页变成查看页的底色、返回后变回；e2e `homestation.spec.ts` 手机组新增一条。iOS 26.3 模拟器主屏幕 Web App：`--sab` 为 0，窗口底部只让死区 8pt，Feed 下面到屏幕底边都是 Feed 的白色，查看页里是查看页的底色，回到首页后 body 背景还原。真机未验证。独立页（`StandalonePage`，手机浏览器里第三方 App 的新标签页）没有做同样的处理。

## 14. 2026-12-01 修订：客户端里 App 右下角点不中

反馈（口述）：BuckyOS 客户端里，AI Workspace 右下角的 Agent、状态、在线人数点不中，能点中的位置好像比看到的偏下。

原因（BuckyOSApp）：App 在前台时，客户端自己的页面只是 `visibility: hidden`（`AppRoutes.tsx` 的 `OwnPages`，`data-covered`），仍然挂着；首页 Tab 的浮动主导航（`PhoneNav`）的 `useBlock` 不知道被盖住，它 64px 胶囊的矩形一直登记在 `content_overlay` 的 `blocks` 里，iOS 的 `MainHost.hitTest` 把这块的触摸留给客户端页面，正好压在 App 内容视图底部的右下角控件上，只有更靠下、靠右的一点能点到 App。同样被盖住的 Tab 标题行的玻璃也会继续画。

实施：`Overlays.update()`（`src/features/content/mobileViews.ts`）只登记看得见的部件（`checkVisibility({ visibilityProperty: true })`），blocks 与 glass 都是；`OwnPages` 在前台 App 变化时调 `overlays.update()`（打开 standard 类型的 App 时没有别的登记会触发它）。`mobileViews.test.ts` 新增“被盖住的部件不挡触摸、不画玻璃”。验证：`vitest` 226 个通过，`tsc` 无错误；模拟器里的客户端登录已失效（`JWT decode header error`），没有在客户端里实测。

## 15. 2026-12-09 修订：手机上的对话框是窗口的二级页

反馈（口述）：iOS 客户端 MessageHub 里创建群的界面被底部 Tab 挡住，应改成二级页面；发起聊天同样被挡住；加入群的界面跑到最下面；对话框打开时仍能从系统标题行的“…”菜单再开出新的对话框。要系统性地调整。

原因：MessageHub 的对话框层在 App 的内容里，铺满整个内容视图，而内容视图在客户端里从屏幕顶边延伸到底边：居中的卡片上下压在标题行和浮动 Tab 下面，`sheet`（加入群等网络对话框在窄屏上用它）贴着底边、在 Tab 下面。标题行由客户端画，对话框打开时 App 登记的搜索、第二行和“更多”菜单项都还在。

实施（Desktop WebUI，客户端不改）：

- `desktop/windows/dialogs.tsx`：新的 `presentation: 'page'`——手机窗口里是窗口的二级页（`WindowDialogPage`，正文在标题行与 `--buckyos-inset-bottom` 之间滚动），不在窗口里的手机页面是 sheet，电脑上是 modal，不受全屏权限限制；`auto` 在手机窗口里 `md` / `lg` 为二级页、`sm` 为卡片。手机窗口里任何对话框打开期间都以 `cover` 接管标题行（`WindowDialogRow`）：二级页显示对话框标题，卡片和 sheet 保留页面的标题和副标题（`useMobileHeader` 新增 `keepTitle`），页面登记的其它标题行内容和“更多”菜单项不显示；同时登记返回——正文用 `useWindowDialogBack` 给出的返回（`DialogFocus` 登记它的取消，忙时取消不生效），否则可关闭的对话框关闭，不可关闭的什么都不做。返回让客户端 Tab 的主导航让开（`navStepsAside`）。卡片和 sheet 的定位区按 `--buckyos-inset-top/bottom` 留白。
- MessageHub：发起聊天、新建群聊、新建会话、处理会话、转发、邀请链接用 `page`；`components/network/dialogs.tsx` 的找人、选人、加好友、加入群在窄屏上用 `page`，确认框仍是 sheet。新建群聊表单的 `fieldset` 加 `min-w-0`（默认 `min-width: min-content`，成员列表把页面撑宽）。

验证：`tsc -p tsconfig.app.json`、改动文件 `eslint` 无问题；e2e `messagehub-group`、`messagehub`、`messagehub-ux`、`my-network`、`homestation` 94 个中 93 个通过，失败的 `message relations …`（桌面上消息的悬停操作按钮不可见）在改动前的代码上同样失败。浏览器 375×812 外壳：“…”里的新建群聊、发起聊天、加入群是二级页，标题行只有返回和标题，返回回到列表；会话里“清空聊天记录”的确认卡片打开时标题行保留会话标题、没有列表按钮、搜索和“…”，返回取消卡片并留在会话里。iOS 26.0 模拟器客户端（DV Zone，部署新 WebUI）：消息 Tab 的新建群聊、发起聊天、加入群都是二级页，底部 Tab 让开，创建按钮在 Home 指示条之上，返回回到列表并恢复 Tab；处理会话页的返回只关这一页。浏览器外壳里 HomeStation 的引用转发（`md`，按新的 `auto` 规则）是二级页，HomeStation 自己的底部 Tab 让开。未验证：Android 客户端与真机、HomeStation 的对话框在客户端里的样子。

## 16. 2026-12-09 修订：MessageHub 的筛选进标题下拉；浏览器标题行右侧胶囊收窄

反馈（口述）：移动端 App 里 MessageHub 的系统 Tab 区（标题下面一行“全部 / 未读 / 联系人 / 智能体 / 群组 / 请求”）去掉，改成在“消息”的下拉里选择分类；手机浏览器里右上角三个系统按钮的间距小一点。

实施（Desktop WebUI，客户端不改）：

- `app/messagehub/EntityList.tsx`：手机列表页不再登记第二行，筛选放进 `title_menu`（当前项打勾），选中后标题换成分类名（“全部”时仍是“消息”），副标题仍是未读总数或同步状态；编辑模式和子实体页清空 `title_menu`。`ConversationView.tsx` 的通知会话同样把“全部 / 待处理 / 已处理”放进标题下拉，筛选不是“全部”时副标题前加筛选名。客户端 `PhoneTabPage` 原本就把页面的 `title_menu` 接在客户端自己的标题菜单后面并转发 `{ kind: 'title', id }`，不用改。
- `shared/appframe/metrics.ts`：`headerMetrics.capsuleButton` 42 → 34。只有浏览器外壳的 `MobileAppHeader` 读它，所以“搜索 / 更多 / 最小化”三个按钮的胶囊从 130 宽变成 106 宽，左侧“返回 + 列表”胶囊一并收窄；单个按钮的圆（40）不变。客户端的 `.sys-group`（`container.css`）仍是 42，没有改。

验证：`tsc`、改动文件 `eslint` 无新问题（`EntityList.tsx` 608 行的 `set-state-in-effect` 改动前就有）；e2e `messagehub-header`、`messagehub-notify`、`messagehub-ux`、`messagehub-group`、`mobile-app-header` 47 个中 45 个通过，失败的两个在改动前的代码上同样失败（中文标签里“Agent / 智能体”的翻译、桌面上消息的悬停操作按钮）。浏览器 375×812 外壳：没有第二行，点标题出下拉，选“群组”后标题为“群组”、列表只剩群；右侧胶囊收窄。iOS 26.0 模拟器客户端（DV Zone，部署新 WebUI）：消息 Tab 没有第二行，标题“消息 ▾”的下拉列出六个分类，选“智能体”后只剩 Jarvis、标题变成“智能体”，选回“全部”恢复。未验证：Android 客户端与真机。

## 17. 2026-12-18 修订：AI Workspace 里的 Preview 接管标题行

反馈（口述）：BuckyOS 客户端里打开 AI Workspace 的图片，Preview 的工具栏被标题行挡住；按设计 Preview 应该替换标题行。

原因：§12、§14 的 `PhonePreview` 只接了 MessageHub 和 HomeStation。AI Workspace 有两个自己的查看器——目录、相册、地点、日程、表格附件和 HTML 扩展共用的 `PreviewPane`（`ui/directory/parts.tsx`），画布素材的 `MediaPreviewDialog`（`ui/media/AssetMedia.tsx`）——都直接用 `ContentPreview`，没有登记标题行，内容只让出安全区，工具栏（✕、文件名、更多）落在标题行下面。

实施（`src/frame/desktop/src/app/aiworkspace/`）：

- 两个查看器在有标题行的手机窗口里（`ui/phone/titleRow.tsx` 的 `usePhoneTitleRow`）改用 `PhonePreview`：标题是文件名，副标题是“第几个 / 共几个”，画布的列表按钮和“更多”不显示，返回关闭查看器；内容从 `--aiws-inset-top` 以下开始，底色是窗口的 `--cp-bg`（相册的大图仍是黑底）。演示房间页没有标题行，查看器保留自己的 ✕。电脑上不变。
- 工作区自己的域名（`standalone/StandalonePage.tsx`）：工作区的内容放进自己的层叠上下文（`isolate`），在标题行之下，与外壳的窗口、共用独立页和客户端一致。§13“已知取舍”里“工作区的底部面板会盖住标题行”不再成立。
- 同样只让出安全区、自己的顶栏会落在标题行下面的几个全屏页改为从 `--aiws-inset-top` 开始：地点相册、选点器、表格的记录面板、权限抽屉；权限的底部面板最高到标题行下沿。它们仍有自己的顶栏，没有并入标题行。

验证：`tsc -p tsconfig.app.json` 无错误；改动文件 `eslint` 无新问题（`parts.tsx` 的 `preserve-manual-memoization` 是原有的）。真实后端的手机用例：`media.spec.ts` 新增 MD-04（画布素材），`directory-editor`、`directory-photos`、`trip-bar`、`team-trip` 改为用标题行的返回关闭查看器；其余手机用例里 PH16、PH18、PH20、MP02、EP-03 失败，在改动前的代码上同样失败。模拟的客户端（`mobile-app` 容器、`header.v2`、顶部留白 112）里从地图地点打开照片：发给客户端的标题行是文件名和“第 1 / 2 项”、没有列表和菜单，工具栏在 120，`frame.back` 关闭查看器、标题行恢复。未在真实的 iOS / Android 客户端里验证。

## 18. 2026-12-29 修订：手机上的 Preview 只有标题行一条栏；MessageHub 的附件用 Preview App 打开

反馈（口述，iOS 客户端截图）：MessageHub 里点开图片有两个标题（标题行下面又浮着一条“8 of 8 | ⋯”），三个点应该用系统标题行的；手机上的详情都应该是独立窗口。

原因：§12、§14 的 `PhonePreview` 接管了标题行的标题和返回，但 `ContentPreview` 自己的浮动工具条还在：计数与副标题重复，“更多”没有交给标题行。Preview App 自己的手机窗口同样如此。

实施（Desktop WebUI）：

- `ContentPreview` 新增 `actionsInTitleRow`：不画工具条，全部操作经 `useWindowMenu` 进标题行的“更多”（与工具条的“更多”是同一份列表，另加原来单独放着的“分享”）；两侧箭头照旧自动显隐。标题行的菜单打开时查看器不知道，所以“发送副本…”的文件在条目显示后就读好（8 MiB 以内；更大的第一次点时读，再点一次发送）。
- 是否有标题行由宿主登记（`WindowChromeStore.setTitleRow`，读取用 `useWindowTitleRow()`）：手机外壳、手机大小的独立页、支持 `header.v2` 的客户端。只画标题的旧客户端没有“更多”，仍保留工具条。
- `PhonePreview`（HomeStation、AI Workspace）和 Preview App 都用它。
- MessageHub 在手机上总是用 Preview App 打开附件，媒体设置里不再有“打开方式”。手机浏览器的桌面外壳里是一个独立窗口，返回关闭它并回到会话。单独的 `/messagehub` 页（客户端里就是这样打开的）中，Preview App 盖在本页上并接管标题行，外观相同；没有另开客户端窗口，因为聊天附件要经所在消息授权读取，左右翻看的列表也由会话页提供，两者都写不进地址。
- 标题行图标名新增 `save`、`import`、`image`、`rotate`、`fit`、`fullscreen`（Desktop `headerIcons.tsx`，客户端 `features/container/headerIcons.tsx`）；没更新的客户端里这几项只是没有图标。

HomeStation 和 AI Workspace 的手机查看器仍是本窗口的一页（`PhonePreview`），没有改成 Preview App。

验证：`tsc` 无错误，改动文件 `eslint` 无新问题；e2e 新增 / 更新：`messagehub-media`（手机外壳、独立页、媒体设置）、`standalone-apps`（模拟客户端：发给客户端的标题行与菜单、菜单事件、`frame.back`；不支持 `header.v2` 的客户端保留工具条）、`preview`、`delivery-send-copy`、`homestation`。`tests/aiworkspace` 的三处断言已改，未运行（需要真实后端）。未在真实的 iOS / Android 客户端里验证。
