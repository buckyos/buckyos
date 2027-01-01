# BuckyOS Desktop

Desktop 与控制面板 WebUI 的 React / TypeScript / Vite 工程。应用入口在 `src/app/registry.tsx`，数据模型、服务适配器和 UI 在各 app 目录；构建产物安装到 BuckyOS 的控制面板 Web 目录。项目命令以 [package.json](package.json) 为准。

## 开发与检查

在本目录执行：

```bash
pnpm run dev
pnpm run check
pnpm run lint
pnpm run build
```

以上命令要求已准备依赖。Vite 开发端口为 5174，`.env.development` 默认启用 `VITE_CP_USE_MOCK=true`。开发时可用 `/?scenario=empty` 和 `/?scenario=error` 检查桌面空状态和加载失败提示。

生产构建默认关闭 Mock。桌面从[公共默认值](src/models/desktopDefaults.ts)读取内置应用目录、壁纸和布局参数，调用 `apps.list` 获取已授权应用。只有启用 Mock 时才加载[测试数据](src/mock/provider.ts)、模拟延迟和解析 `contentApps` 参数。离线 E2E 测试可以显式使用 `VITE_CP_USE_MOCK=true pnpm exec vite build`，发布时请使用默认构建。

首次加载失败时，点「重试」会重新初始化桌面。使用中应用列表暂时刷新失败时，桌面会在右上角提示，已打开的窗口仍能使用。点「重试」后会重新核对身份和应用权限，保留仍有权使用的窗口。提示里的「复制诊断信息」只复制失败步骤、错误码和 UTC 时间。登出、换账号或切换 Zone 会清空原有窗口。窗口只存在于当前页面，浏览器整页重载后无法恢复未保存的输入。

回归用例在 [desktop.spec.ts](tests/e2e/pages/desktop.spec.ts)。可运行 `pnpm exec playwright test tests/e2e/pages/desktop.spec.ts -g 'real desktop'`，使用真实桌面逻辑和本地模拟的 Zone 响应。

真实 Zone 开发代理由 [vite.config.ts](vite.config.ts) 的 `VITE_ZONE_PROXY`、`VITE_ZONE_HOST` 和 `VITE_ZONE_PROXY_IP` 控制，需关闭 Mock runtime。AI Workspace 的独立后台使用自己的 `AIWS_BACKEND` 与显式 dev override，详见 [AI Workspace README](src/app/aiworkspace/README.md)。HomeStation 的独立后台使用 `HS_BACKEND`。

## 升级后仍开着的旧页面

各面板按需加载，分块文件名带构建指纹，升级后旧文件不再存在。旧页面第一次打开某个面板时，按以下顺序处理：

1. **Service Worker**（[sw.template.js](src/service-worker/sw.template.js)）先从自己的缓存取分块。新版接管后，上一版独有的 `assets/` 文件保留到再下一次接管。首页每次导航都向服务器确认，后退或恢复标签页也不例外。
2. **控制面板的静态服务**对缺失的 `.js`、`.mjs`、`.css`、`.wasm` 返回 404，不返回首页。页面路由仍回到 `index.html`。
3. **[LoadBoundary](src/components/LoadBoundary.tsx)** 把加载失败和渲染异常留在出错的窗口里，其他窗口不受影响。服务器上已是另一版时提示重新加载页面，重新加载前会询问各窗口能否关闭；否则可以重试。`src/App.tsx` 的路由和 `src/aiws.tsx` 用同一个界面兜底。

窗口之外按需加载的组件（如 [AiwsImportHost](src/components/AiwsImportHost.tsx)）要自己套 `LoadBoundary`，并用 [renewableLazy](src/components/renewableLazy.ts) 代替 `lazy`：React 会一直记住第一次失败，后者无法重试。

回归用例是 `tests/e2e/pages/service-worker.spec.ts` 和 `tests/e2e/pages/load-failure.spec.ts`。

## 手机上的标题行与底部 Tab

手机（壳的 `formFactor === 'mobile'`，即 `max-width: 768px`）上一屏只有一条标题行，由宿主画：浏览器里是 Desktop 的移动壳（`src/desktop/MobileAppHeader.tsx`，窗口和电脑上一样由 `DesktopWindowLayer` / `DesktopWindowContainer` 承载，只是全屏呈现，独立页用 `StandalonePage`），BuckyOS 客户端里是它的移动容器。规格与决定见 [移动版 App Frame TODO](../../../proposals/mobile-app-frame/TODO.md) §2–§4。App 不在自己的内容里画顶部标题条或工具条，而用下面的接口把内容交给宿主；这是进程内 App 接入手机标题行的唯一方式（iframe 与第三方 App 用 `buckyos/app-frame` 的 `setHeader`，见 websdk `SDK.md`“移动端的 Header”）。

| 接口（`src/desktop/windows/MobileNavContext.tsx`） | 作用 |
| --- | --- |
| `useMobileHeader(state, onEvent)` | 当前窗口的标题、`subtitle`、`title_menu`（标题下拉）、`list`（列表按钮）、`search`、`second_row`（`tabs` / `path` / `address`）。`state` 是 `HeaderState`，传 `null` 取消；后挂载的登记覆盖它给出的字段；事件 `search`、`item`、`title`、`list`、`address` 交给登记了对应字段的那一次调用 |
| `useWindowMenu(items, onSelect)` | “更多”菜单里 App 的部分（`HeaderMenuItem`，`icon` 用 `src/desktop/headerIcons.tsx` 里的名字）；宿主的系统项排在后面 |
| `useMobileBackHandler(handler)` | 有可返回的页面时登记返回；没有时传 `null`。有登记时左上角显示返回，否则主窗口根页显示头像 |
| `useAppScrollContainer(ref)` | 登记主滚动容器：全面屏的第二行、顶部渐隐与 `FloatingTabBar` 随它显隐；不登记时宿主跟随内容根元素里被滚动的那个纵向容器 |
| `useFormFactor()`（`src/models/DesktopUIDataModel.ts`） | 手机 / 桌面由壳判定，App 不再用自己的断点决定“手机模式” |

标题行类型由 `WindowManifest.mobileStatusBarMode` 决定：`immersive`（全面屏，缺省）浮在内容上，内容从屏幕顶边开始；`standard` 有整条底色，内容从它下方开始。宿主在内容根元素上写两个 CSS 变量，App 用它们留白：

- `--buckyos-inset-top`：全面屏时标题行（含第二行）盖住的高度，标准类型为 `0`。`contentPadding: 'default'` 的 App 由宿主留好；`'none'` 的 App 自己给首屏顶部加 `padding-top: var(--buckyos-inset-top)`（滚动容器内部的留白，让内容滚到标题行下面）。
- `--buckyos-inset-bottom`：底部浮层（`FloatingTabBar`）盖住的高度；没有浮层时为 `0`，窗口内容本身已在 safe area 之上。

底部导航只能用 `src/components/FloatingTabBar.tsx`：浮动玻璃胶囊，内容向上滚动时隐藏、向下滚动或到顶/到底时出现，键盘打开时隐藏，并把自己需要的留白写进 `--buckyos-inset-bottom`。

窗口对话框（`useWindowDialog`，`src/desktop/windows/dialogs.tsx`）在手机窗口里（`surface === 'mobile'` 且在窗口作用域内）：

- `presentation: 'page'` 是窗口的二级页：标题行显示对话框标题，返回关闭它，正文在标题行与底部之间滚动；不在窗口里的手机页面是 sheet，电脑上是 modal。`auto` 在手机窗口里 `md` / `lg` 是二级页、`sm` 是卡片。表单、选择列表这类内容多的对话框用 `page`，确认框用卡片。
- 任何对话框打开期间都接管标题行（`useMobileHeader` 的 `cover`）：二级页只显示它的标题，卡片和 sheet 保留页面的标题；页面的搜索、第二行、列表按钮和“更多”菜单项都不显示，不会从标题行再开出一个对话框。返回关闭对话框；正文用 `useWindowDialogBack` 登记自己的返回（`DialogFocus` 登记它的取消），不可关闭的对话框没有登记时返回什么都不做，不会退回下面的页面。有返回时客户端的底部 Tab 让开。
- 卡片与 sheet 放在标题行和底部浮层之间（按 `--buckyos-inset-top` / `--buckyos-inset-bottom` 留白），不会被盖住。

## 开源软件清单

设置 → 通用 → 开源软件展示人工维护清单中的依赖版本、许可证标识、项目来源及随包提供的许可原文。清单位于 `public/open-source/`，按需使用 [`src/tools/generate_open_source.py`](../../tools/generate_open_source.py) 辅助生成，再由维护者核对、修订并提交。列表先合并同一仓库的组件及同名软件的多个版本，再按名称前缀、npm 命名空间及明确的软件系列归组，例如 `serde`、`react`、`tokio`、`proc-macro`。跨项目归组显示“系列”标记，每个项目只归入一个系列，避免桥接包把多个系列串成一个大组。点击分组后可搜索组件、逐项查看确切版本、来源及许可原文；主列表搜索组件名也能找到所属分组。名称归组不代表来自同一上游项目或使用同一许可证，不删减清单的原始软件包记录。

`pnpm run build` 和系统构建均不生成或改写清单。Desktop 构建将当前 `public/open-source/` 内容作为静态资源复制到 `dist/`，系统构建再将 Web 产物汇总到 `rootfs/bin/control-panel/web/`。修改清单后需重新构建 Desktop 才会更新构建产物；`--skip-web` 或只选择 Rust 模块会保留已有 Web 产物。开源清单不进入 Desktop service worker 的预缓存。

在本目录手动刷新完整清单：

```bash
pnpm run licenses:generate
git diff -- public/open-source/
```

该命令等价于 `uv run python ../../tools/generate_open_source.py`。只刷新 Desktop 生产依赖（含传递依赖）与内置素材时，运行 `pnpm run licenses:generate --scope desktop --scope assets`，其他模块保留已有快照。脚本会重写所选范围的条目；人工核对依赖版本、许可原文、收录范围和已有修订，确认后再提交 `public/open-source/` 的改动。

完整刷新需要 Rust/Cargo 及已准备的各 Web 模块、SDK 分发目录和扩展工具 payload。可加 `--offline` 使用 Cargo 本地缓存；`--fetch-metadata` 允许从 npm 官方 registry 或 Deno 上游补齐对应确切版本的许可证资料。未准备的模块会标为暂无资料，未声明许可证的条目不会猜测许可证。范围包括 Rust 服务依赖、多套 Web 界面和内置应用、SDK/CLI SBOM、可用扩展工具 payload 与素材，以及同级 `cyfs-gateway` 仓库的锁定依赖快照。网关独立构建，其条目始终标为快照，不代表已安装网关的版本核验；宿主操作系统、容器基础镜像及另行安装或运行时下载的组件未完整纳入。“清单范围”会显示收录状态，生成结果需经人工确认后作为维护版本使用。

## 默认桌面

新账号的 Desktop 文件夹（`/home/<user_id>/Desktop/`）默认包含时钟、入门便笺和 12 个内置应用快捷方式。桌面只显示当前账号能打开的应用。电脑上的快捷方式按以下顺序排列。

| 第一列 | 第二列 | 第三列 | 第四列 |
| --- | --- | --- | --- |
| My Agent | MessageHub | HomeStation | Agent Browser |
| Files | AI Workspace | AI Center | My Network |
| Settings | App Service | Users & Agents | My SN |

创建主 Agent 后，My Agent 显示其名称（如 Jarvis）。电脑上时钟和便笺在快捷方式左侧，额外快捷方式从第四行第三列开始排列。

手机上便笺和时钟在顶部并排，左侧便笺占两列两行，右侧时钟占两列一行。长按便笺可调整宽度。“我的SN”在时钟下方。其余快捷方式从便笺下方开始，按表中顺序排成三行。额外快捷方式（如 Text Editor）排在最后。小屏会尽量在首屏放下五行，放不下的图标按原顺序排到下一页。默认内容和位置由 [desktopFolder.ts](src/models/desktopFolder.ts) 定义，已保存的位置优先。

AI Workspace 仍是列表入口。桌面另外从 `ws.list` 和已加入的外区目录异步加载工作区，使用`@buckyos/desktop-shared/workspaceApps` 里的启动标识。例如本区 `ws_2612a0b3` 的快捷方式内容为 `{"app":"aiws-2612a0b3"}`，同号外区工作区使用 `{"app":"aiws-2612a0b3.other.example"}`。工作区只进入[运行时应用目录](src/models/workspaceDirectory.ts)，不写入默认桌面、AppService 或 `system-apps.json`。工作区条目沿用 AI Workspace 面板，每个本区工作区独占一个可复用的窗口。

桌面文件夹读不出来时（Zone 连不上、旧版 Control Panel）桌面仍然显示，并在顶部说明：本机留有上次的文件夹列表（`buckyos.desktop.folder.v1.<zone>.<user>`）时显示它，可以调整摆放，不能添加或移除项目；没有时显示默认项目，改动不保存。提示里的“重试”和恢复联网都会重新读取。

## 按设备类型的桌面

同一个用户在一个 Zone 里有三套桌面：手机、Pad、PC。同类设备共用一套，新手机登录后直接得到手机桌面，iPad 和车机共用 Pad 桌面。设计见 [Desktop Session Manager 提案](../../../proposals/desktop-session-mgr/proposal.md)，接口和存储格式见 [Control Panel 说明](../../../design/control_panel/Control_Panel_Service.md) 的“桌面 UI Session 状态层”。

数据分四层：

| 范围 | 内容 | 存放 |
| --- | --- | --- |
| 账号通用 | 主题、语言、主题色、窗口透明度、默认的图标大小和壁纸 | 会话 `default` 的 `appearance` |
| 桌面内容 | 桌面上有哪些快捷方式、小部件和文件 | `/home/<user_id>/Desktop/` |
| 设备类型 | 图标和小部件的位置、分页、小部件尺寸，任务栏固定的应用和顺序、任务栏是否固定，这类设备单独设置的图标大小和壁纸 | 会话 `phone` / `pad` / `pc` 的 `layout`、`taskbar`、`appearance` |
| 仅本机 | 字体大小、手动选的设备类型、安全区、窗口的位置和大小、缓存、还没送出的修改 | 浏览器 `localStorage` |

**设置 → 外观 → 字体大小** 提供标准（默认，100%）、大（115%）和特大（130%）三档。桌面标签和内置应用的界面文字立即变化，图标大小和桌面布局保持原样。同一浏览器中打开的同源页面会一起更新，手机和电脑可以分别设置。自由画布和打印内容保留原有排版。

设备类型（[deviceType.ts](src/desktop/session/deviceType.ts)）和宽窄布局是两件事。类型决定用哪一套桌面：BuckyOS 桌面客户端是 PC；手机客户端和 Android 按屏幕短边（小于 600 为手机，否则为 Pad）；iPhone 是手机；iPad（含自称 Macintosh 的触屏 Safari）和 Tesla 车机是 Pad；其余有鼠标的是 PC，只有触摸的按短边。用户可以在 **设置 → 外观 → 桌面** 把“这台设备使用的桌面”改成自动 / 手机 / Pad / PC，选择只记在本机。布局仍只有 `mobile` 和 `desktop` 两种，由 `max-width: 768px` 决定；每套桌面里两种布局各存一份摆放，所以 Pad 转屏或分屏跨过断点时换的是布局，用的还是 Pad 桌面。

跨过断点时壳只换布局（`DesktopUIStore.switchFormFactor`），不重建运行状态：打开的窗口、最小化的窗口和它们里面的页面都留着，手机布局下只显示最前面的一个窗口，其余保持加载。窗口的位置和大小是电脑布局的本机设置，回到宽屏时恢复。

只有用户动过的摆放才保存（拖动、跨页移动、调整小部件、固定任务栏、恢复默认布局）。没有保存过时，各设备按自己的屏幕显示默认摆放；屏幕放不下而临时挪开的项目不改动保存的位置。保存的是“文件名 → 位置”，文件夹里暂时读不到的项目，位置也留着。

同步在 [sync.ts](src/desktop/session/sync.ts)：修改先记在本机，约 0.6 秒后带着上次读到的版本写到 Zone，断网或写失败时留在本机，按 2、5、15、30、60 秒重试，回到前台、恢复联网时重新读取。另一台同类设备先写了，就把两边的修改按部分合并（`layout` 的 `desktop` 与 `mobile`，`taskbar` 的固定与应用列表，`appearance` 的图标大小与壁纸）；同一部分两边都改了，桌面顶部和设置里出现“使用远端 / 保留本机”，选之前什么都不覆盖。设置里的状态有三种：已同步、仅保存在本机、需要处理冲突。Zone 是不支持按版本写的旧系统，或读到更新格式的值时，只读不写，修改留在本机。本机记录按 Zone、账号、设备类型分开，换账号不会把上一个账号没送出的修改写到新账号下。

**设置 → 外观 → 桌面** 里恢复默认有两个动作，范围不同：

- **恢复{类型}的默认布局**：把这类设备的图标和小部件放回默认位置，每一台同类设备都跟着变；别的设备类型、桌面上的项目和打开的窗口不变。
- **补回缺少的默认桌面项目**：把删掉的默认快捷方式和小部件写回 Desktop 文件夹，所有设备的桌面都会出现；自己添加的不动。

桌面为空时的“恢复默认”按钮两个都做（`DesktopUIStore.restoreDefaults`）。从桌面移除快捷方式或小部件前会说明它会从所有设备的桌面上消失。图标大小和壁纸默认所有设备共用，打开“只用于{类型}设备”后这类设备单独保存；壁纸图片只要还被任何一套桌面引用就不会被清理。

升级前的版本把摆放按账号存在浏览器里（`buckyos.desktop.layout.v4.*`）。升级后第一次同步时，如果 Zone 上这类设备还没有摆放，就用本机的这份作为起点，只做一次；Zone 上已有时以 Zone 为准。更早的、没有记录账号的缓存不上传。Desktop 文件夹被整个删掉后重建时，发现重建的那台设备所属的类型回到默认布局；新账号第一次创建文件夹不写任何摆放。

客户端的设置是独立页面：在那里恢复默认布局或补回项目，首页从本机记录和桌面文件夹的变化得知并重新排列；首页未打开时下次打开时生效。

便笺点一下就进入编辑，失去焦点（或页面被切到后台）时自动保存，没有保存按钮和字数提示；Control Panel 对单个 `.widget` 文件的 64 KiB 上限仍在，超出时保存失败并提示。

## 桌面系统信息卡片

系统信息卡片不在默认桌面上，从空白处菜单的“添加…”或 **Settings → Appearance → Desktop → Add system info to desktop**（中文：添加系统信息到桌面）添加。拖动标题可调整位置，右键菜单可移除。在“详情”弹窗中可以拖选文字并用浏览器右键菜单复制，卡片会留在原位。

电脑端添加时，系统信息接在左侧已有小组件下方（时钟 → Getting started → 系统信息）。若下方空间已被占用或屏幕高度不足，则在后续页面的左侧空位放置；已有卡片继续使用保存的位置。靠左规则只用于首次自动放置：用右键菜单移到上一页 / 下一页时，与其它项目一样使用目标页的任意空位。手机端沿用原有网格分页。

卡片显示系统版本、构建号、当前登录用户 ID、账号类型、Zone 名称和域名；详情包含 Zone DID、发布渠道和平台。身份来自当前 SDK 登录会话，版本来自 `system.buckyos_info.get`，Zone 来自 `zone.presentation.get`，不把 Zone 所有者当作当前用户，也不使用前端编译版本冒充运行系统版本。每分钟、页面重新可见及身份资料变更时刷新，也可手动刷新。读取失败的部分显示暂不可用，复制结果中对应部分为 `null`；复制只包含选定的诊断字段和采集时间，不包含会话令牌。

添加操作通过现有 Desktop 文件接口保存 `{ "widget": "system-info" }` 描述文件到当前用户的 `/home/<user_id>/Desktop/`，位置和其它项目一样按设备类型保存。描述文件不保存用户或 Zone 身份。Desktop 文件夹的写入（添加、移除、便笺保存等）按发起顺序逐个执行，所以移除尚在保存时点“添加系统信息到桌面”，会等删除完成后再创建；任一写入失败时，等全部写入结束后再重新读取文件夹。实现入口为 [SystemInfoWidget.tsx](src/desktop/widgets/SystemInfoWidget.tsx)。这是 Desktop 内置小组件，需要更新 Desktop Web 产物，不是独立 App 安装包。

浏览器回归用例位于 [system-info-widget.spec.ts](tests/e2e/pages/system-info-widget.spec.ts)，覆盖添加、重载、移除、移除尚在保存时恢复、跨页移动、同名文件、写入失败、多用户、部分服务失败、复制字段、详情选字与右键操作、标题拖动、中英文及窄屏/深色布局。它使用 Mock 数据；真实 Zone 试用时仍需核对管理员和普通用户的读取权限、版本与 Settings → General 一致、刷新后描述文件保留及另一台 Zone 显示自身信息。

## 我的SN

有 SN 的 Zone 只向主人显示“我的SN”。桌面和独立页面根据 `apps.list` 的 `is_zone_owner` 和 `has_sn` 判断。原有桌面升级后不自动添加快捷方式，主人可从“全部应用”打开，或在设置中补回默认桌面项目。客户端读取 `system-apps.json` 时按 `audience: "sn_owner"` 和同一组账号条件显示入口，旧客户端默认隐藏。

[账号页面](src/app/my-sn-account/MySnAccountAppPanel.tsx) 通过 Control Panel 的 `sn.account.status` 显示账号、AI 余额、中继服务器和本机 AICC 已知的服务状态。返回页面时自动刷新。自搭 SN 未提供的余额和充值入口会隐藏。

“SN Router”显示本机 `sn-aicc-provider` 的配置状态，与 SN 返回的 AI 服务状态分开。实例缺失时，主人可点击“恢复并启用”，按当前 Zone 的 SN 地址验证并添加实例。已停用时，点击“启用”只修改启用状态，保留原配置和访问策略。读取失败时可刷新重试，同名实例配置冲突时请到 AI 中心检查。

点击“充值”或“管理账号”时，[打开页面](src/app/my-sn-account/account.ts) 调用 `sn.account.open`。浏览器先打开空白标签页，BuckyOS 客户端通过 `buckyos.openExternalUrl` 打开。AI Center 托管 SN Provider 的操作共用这个入口。余额通知只链接到 `/app/my-sn-account`。免登录链接只在点击时获取，不进入页面内容、通知或本地存储。

## 终端

Zone Owner 可以从「所有应用」打开「终端」，也可以用应用菜单将快捷方式添加到桌面。每个桌面复用一个窗口。第一次打开会连接 OOD1，即使使用手机，命令也在 OOD1 的已授权宿主账号下执行。手机通过系统标题下拉切换标签，通过更多菜单重命名或关闭标签。

点 ＋ 可新建本机终端，或选择已绑定 Agent、允许执行命令的设备进行命令诊断。每条远端命令独立执行，可能修改目标设备。关闭窗口和刷新页面保留标签和会话。关闭本机标签需要确认结束进程，关闭诊断标签不会取消已提交的命令。多窗口下，只有持有控制权的窗口能输入，点「在此接管」可以转移控制权。

前端入口在 [TerminalAppPanel.tsx](src/app/terminal/TerminalAppPanel.tsx)。模拟桌面不会向真实设备发送终端请求。运行 `pnpm exec playwright test tests/e2e/pages/terminal.spec.ts` 可使用模拟的 Control Panel 响应核对 Desktop 和 xterm.js 交互。真实连接需要部署对应的 control-panel 与 Desktop，远端诊断还需更新被绑定的 Agent 服务。

## E2E 入口

`pnpm run test:e2e` 仅使用默认配置、运行 `tests/e2e`。不同后台与环境需要明确选择配置：

| 配置 | 实际测试范围 |
| --- | --- |
| [playwright.config.ts](playwright.config.ts) | 默认 Desktop 页面；部分 spec 有独立夹具或真实环境跳过条件 |
| [playwright.aicc.config.ts](playwright.aicc.config.ts) | AI Center 模型与路由的 Mock UI |
| [playwright.aiworkspace.config.ts](playwright.aiworkspace.config.ts) | `tests/aiworkspace`：真实独立后台、静态身份、受控模型、离线生产构建 |
| [playwright.pdf.config.ts](playwright.pdf.config.ts) | [PDF 保真回归](../../../design/testing/pdf-import-fidelity.md)：独立参考图、真实导入/后台、底图/图片/字符检查 |
| [playwright.aiworkspace.zone.config.ts](playwright.aiworkspace.zone.config.ts) | [AI Workspace Zone DV](../../../design/testing/aiworkspace-zone.md)：真实登录、同 Zone 双用户、权限、持久化、幂等及手机视口 |
| [playwright.homestation.config.ts](playwright.homestation.config.ts) | HomeStation devnet 与 RSS 夹具 |
| [playwright.real.config.ts](playwright.real.config.ts) | `tests/e2e/real`：已运行 Zone 或代理服务，需各 spec 的显式开关与数据前置 |
| [playwright.dv.config.ts](playwright.dv.config.ts) | `tests/dv`：真实 Zone UI |

例如，在依赖和浏览器已准备好的环境中核对 AI Workspace 选例：

```bash
pnpm exec playwright test --config=playwright.aiworkspace.config.ts --list
```

去掉 `--list` 会构建或启动独立后台与 Web 服务，并执行浏览器测试；不是单纯的检查命令。真实模型质量、Zone 登录与 Gateway 权限需要另行验证。套件环境、CI 范围和证据要求见 [BuckyOS E2E 入口](../../../design/testing/e2e.md)。

Files 的对象上传与 NFSP 实体提取可以用独立真实 NFS 服务验证。在 `buckyos/src` 构建包含 NamedStore 的 `cargo build -p nfs_server` 后，从本目录运行：

```bash
FB_NFSP_AUTO=1 pnpm exec playwright test tests/e2e/pages/filebrowser.nfsp.spec.ts
```

夹具自动启动端口 `3262` 的 NFS 和端口 `4178` 的 Vite，创建临时 export/NamedStore，退出时清理；构建目录不在默认 `buckyos/src/target` 时设置 `CARGO_TARGET_DIR`。测试通过真实 HTTP 验证单文件、重复内容不再上传数据、嵌套目录、同名叶子、空文件及落盘字节回读，并确保浏览器未调用旧 NFSP 上传接口。该模式仅模拟 Desktop 外壳，不依赖已安装 Zone；SSO、Gateway 和容器授权需另做 Zone DV。

Canvas 探索性原型已删除；保留的 [Canvas E2E](../../../design/ai-canvas/e2e/README.md) 是历史规范及用户目标材料，当前工作区 app 为 AI Workspace。

## README 截图

仓库根目录三份 README 里的功能截图 GIF，由 [scripts/readme-shots](scripts/readme-shots/README.md) 里的脚本从运行中的 Zone 截取并合成。界面有较大改动时，按那里的说明重做。
