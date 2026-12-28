# Desktop Session Manager TODO · 按设备类型复用桌面

2026-12-20，待实施。基于 `da7290c6a` 核对，承接 [Desktop Session Manager 原提案](../proposals/desktop-session-mgr/proposal.md) 和 [#892](https://github.com/buckyos/buckyos/issues/892)。

同一用户在同一 Zone 下有手机、Pad、PC 三套桌面配置。换一台手机，能接着用原来的手机桌面。iPad 和特斯拉车机可以共用 Pad 的排列。把 iPad 从横屏转到竖屏、再进入分屏，仍用 Pad 配置，已经打开的游戏继续运行。

**先修跨布局丢窗口，再交付同类设备同步。** 两项可以独立验收。配置同步也要能在断网后保留用户的修改。

## 1. 哪些数据一起走

沿用 [Control Panel 的 UI Session](../src/frame/control_panel/src/ui_session_mgr.rs) 和 `POST /api/desktop`。下表是建议的目标分工。Session ID 在这里表示配置归属，与登录会话、正在运行的窗口分开管理。

| 范围 | 存放位置 | 保存什么 |
| --- | --- | --- |
| 账号公共设置 | `default/appearance` | 语言、主题、强调色、窗口透明度、移动端动态入口，以及图标大小和壁纸的账号默认值 |
| 账号桌面内容 | [`/home/{user}/Desktop`](../src/frame/desktop/src/api/desktop_items.ts) | 所有设备共用的文件、文件夹、快捷方式和 Widget 内容，包括便笺正文 |
| 同类型设备 | `phone`、`pad`、`pc` 三个固定 Session | 各自的图标和 Widget 排列、分页、Widget 尺寸、任务栏固定项及顺序、常驻偏好、图标大小和壁纸覆盖值 |
| 本机 | 当前浏览器或客户端 | 手动选择的设备类型、安全区、各应用窗口的实际坐标和大小、本地缓存、待同步修改 |
| 当前页面 | 内存 | 窗口列表、层叠顺序、最小化状态、iframe、应用运行状态及启动凭据 |

例如，在车机上把便笺移到第一页，iPad 也会跟着调整，手机和 PC 的排列保持原样。编辑便笺正文后，所有设备都能看到新内容。只有用户主动调整的排列才同步，屏幕临时变窄产生的换行和分页只在本机生效。

## 2. 先修窗口保留（可单独合入）

当前 [DesktopRoute](../src/frame/desktop/src/desktop/DesktopRoute.tsx) 在视口跨过 `max-width: 768px` 时调用 `store.init()`。[DesktopUIStore](../src/frame/desktop/src/models/DesktopUIDataModel.ts) 的真实与 mock 初始化都会清空 `runtime.windows`。同时，桌面窗口层与移动窗口页使用不同的组件树，单独保留窗口数组仍会卸载 iframe。

在 Chromium 和 Playwright WebKit 上，用声明 `instance=single`、`mobile_browser_open=desktop` 的测试应用输入草稿、最小化、改变视口、再点桌面图标，得到以下基线。

| 视口宽度（CSS px） | 修复前观察 | 修复后要求 |
| --- | --- | --- |
| 固定 768 或 1024，或 1024 → 769 → 1024 | 原页面和草稿保留 | 保持通过 |
| 1024 → 768 → 1024，或反向往返 | 顶层页面和窗口 ID 相同，iframe 和应用文档被替换，草稿丢失，关闭保护没有执行 | 保留原节点、文档和草稿，启动请求与 SSO 回调均不增加 |

- [ ] **A1** 拆开首次登录初始化、账号或 Zone 切换、配置切换、视口重排。切换账号或 Zone 时清理原账号运行态。切换配置、重排和同步刷新期间保持窗口宿主挂载，避免全屏加载页替换窗口树。
- [ ] **A2** 为运行中的窗口保留稳定的宿主节点、父级和 DOM 顺序。切换宽窄屏时更新尺寸、可见性、层级、标题栏、焦点和安全区。验证 [WebAppFramePanel](../src/frame/desktop/src/app/web-frame/WebAppFramePanel.tsx) 的启动身份及目标地址保持不变，已最小化和被遮挡的窗口也要覆盖。
- [ ] **A3** 保留现有打开规则。普通图标或任务栏唤回已有单窗口。已在桌面内运行的应用切到窄屏后仍能唤回。新开应用按 [移动浏览器声明](../src/frame/desktop/src/app/standalone/host.ts) 和宿主规则选择内嵌或独立标签。另测显式导航、关闭、重新打开、拒绝关闭、多窗口和原生客户端 Tab。
- [ ] **A4** 在 [open-app.spec.ts](../src/frame/desktop/tests/e2e/pages/open-app.spec.ts) 固化上表。分别标记顶层文档、iframe 节点、应用文档，核对草稿、`auth.prepare_app_launch` 和 `/sso_callback` 次数。增加前台窗口、多应用切换、连续旋转及远端配置到达时的用例。
- [ ] **A5** 在真实 iPad Safari 上重放 #892，核实部署版本、回桌面的控件、实际窗口声明、视口变化和承载方式。区分桌面重建、另开标签、浏览器回收与游戏自行加载。仅记录脱敏事件和计数。当前 mock 复现尚不能归因到用户现场。[#891](https://github.com/buckyos/buckyos/issues/891) 的资源缓存单独验收。

## 3. 选择和编辑配置

- [ ] **B1** 给桌面配置增加独立的设备类型。自动选择时优先使用宿主明确给出的设备类型，浏览器综合触控能力、屏幕尺寸和平台信息推断。覆盖 iPad 桌面模式、Android 平板、特斯拉车机、触屏 PC 和手机横屏。无法可靠识别时允许手选。旋转、分屏、键盘弹出和缩放不重新选类型。
- [ ] **B2** 在「设置 → 外观 → 桌面」显示实际使用的配置和选择来源，提供「自动 / 手机 / Pad / PC」。手选只在本机记住，重新打开仍生效。切换时加载目标配置，原配置的未提交修改仍归原类型。独立设置页与桌面首页共用选择结果，跨页通知带上 Zone、账号和类型。
- [ ] **B3** 保持 WebSDK 和 AppFrame 现有的 `mobile | desktop` 版式约定。Pad 在宽屏可以呈现多窗口，在窄屏可以呈现单窗口。检查 BuckyOSApp 移动首页、独立设置页和旧 SDK，保持原生 Tab、应用目录过滤、标题栏与安全区行为。
- [ ] **B4** 区分「恢复本类型默认布局」和现有「补回缺少的默认桌面项目」。前者同步到同类型设备，保留其他类型、桌面文件和打开的窗口。后者会修改共享文件夹，操作前说清影响。移除快捷方式或 Widget 时同样说明影响范围。

## 4. 接通 Session Manager

后端已有 `users/{user}/desktop/{session_id}/{state_key}`。[前端读写接口](../src/frame/desktop/src/shared/controlPanel/desktopState.ts) 目前固定使用 `default`，读取时丢弃服务端版本。后端局部写入先读整项再写回，读失败还可能从空对象开始，两个设备并发修改会丢数据。

- [ ] **C1** 为共享读写接口增加可选 Session 参数，保留旧调用的 `default` 行为。固定 ID 按需写入，复用现有首次写入补建 `_meta` 的逻辑。用户身份取自服务端会话。回归已有自定义 Session、`default/appearance` 和 BuckyOSApp 的 `default/client_home`。
- [ ] **C2** 建议每类配置用 `layout`、`taskbar`、`appearance` 三个状态键。图标与 Widget 占用同一网格，一起提交。只存项目引用、逻辑页、排列顺序、用户指定的位置与尺寸，保留有意留出的空位。避免上传整份 `LayoutState`、便笺正文、应用目录和设备像素坐标。带点的文件名不能直接当作 `json_path`。
- [ ] **C3** 复用 [桌面文件夹布局计算](../src/frame/desktop/src/models/desktopFolder.ts) 和 [网格模型](../src/frame/desktop/src/models/layout.ts)。将用户保存的排列与当前屏幕计算出的排列分开。新项目按现有规则追加。目录未加载、应用暂不可用或权限过滤时，保留已保存的位置，避免把临时缺项同步成删除。覆盖重命名、同名重建和文件夹重建。
- [ ] **C4** 图标大小和壁纸无类型覆盖值时继承账号默认值。清除覆盖值后继续继承。检查 [壁纸清理](../src/frame/desktop/src/api/desktop_state.ts) 目前只留最近三张的策略，保留账号和各类型仍在引用的图片。上传未成功时保留原引用，读取引用集合失败时跳过清理。
- [ ] **C5** 核对新旧端兼容、单值大小限制及格式版本。新字段逐项校验，读到不支持的版本时保留原值并停写。对照 [Node Updater 登记](../src/kernel/node_updater/readers.toml) 中现有 UI 状态的处理范围。若改变已发布的持久格式，同步升版本、补转换与升级测试。保持 `.lnk`、`.widget` 原格式。
- [ ] **C6** 修正 `session.delete`。SystemConfig [列出的是直接子项名](../src/kernel/sys_config_service/src/sled_provider.rs)，当前实现直接传给 `delete` 并忽略失败。按完整会话路径删除，核对实际结果并报告失败。恢复默认布局只重置该类型的 `layout`，保留同类型的其他设置和 `default`。验证删除与在途写入相遇时，旧请求不能重建已删除的配置。

## 5. 离线修改和并发写入

- [ ] **D1** 复用 [AppearanceSync](../src/frame/desktop/src/desktop/appearance/sync.ts) 的本地先显示、延迟合并、串行提交和未确认标记。按 Zone、账号、类型、状态键保存上次确认的值与版本、待提交的改动及顺序。修改先落本地，再发请求。收到旧请求的回执时，只清除该请求已确认的修改。存储失败要明确提示。
- [ ] **D2** 让读取结果保留存在标志和值的版本。写入区分旧调用未传条件、确认不存在时首次创建、带已知版本更新。建议新增十进制字符串版本字段，避免 JavaScript 丢失 `u64` 精度。先从读取响应确认服务端支持条件写入，老服务端缺少该能力时保留本地修改并提示，避免降级成整份覆盖。
- [ ] **D3** 复用 [SystemConfigClient::exec_tx](../src/kernel/buckyos-api/src/system_config.rs) 和 [现有条件写入范例](../src/frame/control_panel/src/sso_settings.rs)。首次用 `Create`，更新用同一状态键的版本条件和 `Update`。局部修改保留无关字段及合法的 `null`。只有明确缺失才能初始化，读取失败或解析失败时停止写入。回读确认值和对应版本，避免把事务返回的 `0` 当新版本。
- [ ] **D4** 冲突时比较上次确认值、本地修改、远端最新值。不同字段自动合并。首版将整份网格排列、任务栏顺序各视为一个修改单元。双方改了同一单元且结果不同时保留两份，提供「使用远端」和「保留本机」选择，后者基于最新版本重试。超时后先回读，已写入则确认，防止重复提交。
- [ ] **D5** 启动、回到前台、[Zone 恢复可达](../src/frame/desktop/src/api/zone_link.ts) 时重新拉取并补交，合并重复事件，失败后退避。多标签同时编辑时避免丢失待提交修改。账号、Zone、类型切换后隔离旧请求和迟到响应。界面区分「已同步」「仅保存在本机」「需要处理冲突」。
- [ ] **D6** 修复 `items.list` 初次失败后 `canEditDesktop()` 阻止重试的问题。保留上次有效的桌面，在授权仍有效时允许调整已有项目的排列。没有可靠目录时显示可重试状态，临时默认项不得覆盖个人配置。恢复后重读目录和应用权限，再合并位置。

**离线边界。** [Service Worker](../src/frame/desktop/src/service-worker/sw.template.js) 缓存同源构建资源。[启动身份检查](../src/frame/desktop/src/main.tsx) 和应用授权仍需单独处理。首版承诺已登录桌面的配置可离线修改，刷新或重启后可在同一身份恢复时补交。完整离线冷启动、跨域游戏资源缓存、离线增删桌面文件和便笺正文冲突处理另行跟踪。文件写入失败仍需明确告知用户。

## 6. 迁移与验收

- [ ] **E1** 旧浏览器升级时，远端已有配置优先。仅在确认该类型从未创建时，尝试用本账号 [v4 本地布局](../src/frame/desktop/src/models/layout.ts) 初始化。手机候选取 `mobile`，PC 取 `desktop`，Pad 建议优先取本机 `desktop`、其次取 `mobile`。保留旧值，记录迁移结果。两台设备同时首次初始化时只允许一方创建。
- [ ] **E2** 原先未区分账号的任务栏、窗口几何及更早的布局缓存不得自动上传到当前账号。新缓存按账号和 Zone 隔离。恢复默认时写入带版本的默认布局标记。区分首次使用、主动删除和目录重建，旧设备重新联网不得自动把旧排列写回。
- [ ] **E3** 在 [Desktop 文件夹用例](../src/frame/desktop/tests/e2e/pages/desktop-folder.spec.ts)、[外观同步用例](../src/frame/desktop/tests/datamodel/wallpaper.test.ts) 和 Control Panel 测试中补齐下表。自动化结果与真机记录分开归档。实施时同步更新 [Desktop README](../src/frame/desktop/README.md) 和 [Control Panel 说明](../design/control_panel/Control_Panel_Service.md)。

| 验收场景 | 预期结果 |
| --- | --- |
| 同一 Zone、同一账号的两台手机和一台 PC | 手机 A 调整图标、便笺尺寸和固定项，手机 B 恢复相同排列，PC 排列保持原样。修改便笺文字后三端可见 |
| iPad 与特斯拉车机共用 Pad | 可手选并记住 Pad，不同宽高均可操作。车机临时重排不影响 iPad，旋转或切换配置不重启应用 |
| 断网修改后刷新，另一端修改不同设置 | 重新登录同一账号后两项都保留。补交完成后刷新，不再重复写入 |
| 两端同时初始化、同时拖动同一图标、提交成功但回执丢失 | 首次只创建一份。冲突可选择并恢复。回执丢失可通过回读确认 |
| 四套配置分别使用不同壁纸，随后更换其中一张 | 其余配置下次登录仍能取到原图，清理任务不会删掉被引用的图片 |
| 重置 Pad 布局，删除一个自定义 Session，旧设备带着未提交修改上线 | Pad 保留重置结果或提示冲突。已删除的 Session 不再列出，账号外观及其他类型不受影响 |
| 换账号、同名用户换 Zone、切换设备类型时旧响应到达 | 不串用布局、壁纸、任务栏或待提交内容。独立设置页恢复默认只通知目标配置 |
| 旧浏览器升级、旧客户端与新桌面并用 | 账号公共设置、客户端首页、桌面文件均保留。旧客户端仍能打开应用和切换 Tab |
| 初次目录请求失败、重新联网、应用权限变化 | 无需整页刷新即可恢复目录。已撤权的应用不可启动，临时缺项不污染其他设备 |

交付顺序建议为 A 单独修复并回归，B 与 C 并行，D 接入后用 E 完成升级和多端验收。
