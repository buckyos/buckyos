# AIWS 工作区作为独立 App 入口 TODO

2026-12-15 · 待实现。核对基线为 `buckyos@2e65030a6`、`BuckyOSApp@e0c1ee1`、`buckyos-websdk@a3c4142`。下文的启动标识与分期是实施建议。

**在「团队旅行」里编辑行程时，从桌面打开「家庭账本」，两个工作区应能并排使用。** 再从「全部应用」搜索并打开「团队旅行」，原窗口恢复到前台，刚才的画布、选中和未提交的输入都还在。两个工作区可以分别固定、最小化和关闭。移除快捷方式只删快捷方式。

保留系统应用 **AI Workspace** 作为工作区列表、创建和导入入口。工作区各自有短域名，在桌面和客户端各自有启动标识、图标和窗口。服务、登录委派和访问控制仍由 `aiworkspace` 负责。无需安装、注册或调度工作区，AppService 中也不增加条目。

## 1. 先统一工作区身份

以本 Zone 的两个工作区为例。建议直接用短域名的首段作为本区启动标识，沿用现有的 `.lnk` JSON 结构。

| 入口 | 工作区 ID | 桌面快捷方式内容 | 独立页面 |
| --- | --- | --- | --- |
| AI Workspace | — | `{"app":"aiworkspace"}` | Zone 根域的 `/workspace` |
| 团队旅行 | `ws_2612a0b3` | `{"app":"aiws-2612a0b3"}` | `https://aiws-2612a0b3.<zone>/…` |
| 家庭账本 | `ws_2612k8r2` | `{"app":"aiws-2612k8r2"}` | `https://aiws-2612k8r2.<zone>/…` |

- [ ] 在 [Desktop 共享目录](../src/frame/desktop/src/shared/) 集中做 ID 校验、双向转换和工作区条目映射，供 Web Desktop 与 BuckyOSApp 的 `@buckyos-desktop/*` 共用。遵循 [shared 的依赖约定](../src/frame/desktop/src/shared/channel.ts)，与 [is_workspace_id / workspace_host_label](../src/frame/aiworkspace/core/src/id.rs) 对齐。窗口身份取所属 Zone 和工作区 ID，缓存再按登录身份隔离。标题、slug、封面、epoch 和画布 ID 都不参与判重。
- [ ] 给运行时条目显式携带工作区目标。只在当前身份的可见目录里精确匹配。检查与内置 ID、已安装 AppId 和实例 ID 的冲突，冲突时不得覆盖或误开另一项。未知标识不能拼成可访问的站点。快捷方式只存启动标识，不保存任意 URL、邀请参数、token 或一次性登录回调。
- [ ] Web 使用独立的 `AppDefinition.id`，客户端让 `AppEntry.id` 和 `instance` 都能区分 A、B。每个工作区默认单窗复用。现有 [aiworkspace 声明](../src/frame/desktop/src/mock/data.ts) 省略了 `instance`，[窗口声明](../src/frame/desktop/src/app/windowDeclaration.ts) 默认取 `single`。只改成 `multi` 时，同级仓库 `buckyos-websdk/src/open_app.ts` 的 `resolveOpenApp` 在未指定 `window` 时仍会命中最近一窗，`getTaskbarApps` 和 `windowGeometryByApp` 也仍按同一个 `appId` 归组。

## 2. P0 · Web Desktop

以下路径以 [Desktop 源码](../src/frame/desktop/src/) 为根，`W/` 指 [app/aiworkspace/](../src/frame/desktop/src/app/aiworkspace/)。

### 2.1 工作区进入应用选择界面

- [ ] 用 [resolveTransport](../src/frame/desktop/src/app/aiworkspace/api/transport.ts) 创建客户端，沿用 [WorkspaceList](../src/frame/desktop/src/app/aiworkspace/ui/WorkspaceList.tsx) 的 [AiwsClient.wsList()](../src/frame/desktop/src/app/aiworkspace/api/client.ts)，按 [WorkspaceListItem](../src/frame/desktop/src/app/aiworkspace/api/types.ts) 读取本区条目，含他人共享给我的工作区。以服务端 [list_workspaces](../src/frame/aiworkspace/store/src/service.rs) 和 [listed](../src/frame/aiworkspace/store/src/acl.rs) 的可见性为准，不按所有者再过滤，也不从最近访问、匿名链接、公开课或模板补齐。枚举不逐项请求 `ws.get_info`，不更新最近打开时间。
- [ ] 在 [DesktopUIDataModel.ts](../src/frame/desktop/src/models/DesktopUIDataModel.ts) 保留授权应用列表，异步合并工作区到运行时 `snapshot.apps`。覆盖 `initByReal`、有 AIWS dev override 的 `initByMock`、`refreshApps` 和形态切换。AIWS 慢或失败时普通应用照常可用。创建、克隆、导入、删除后刷新，重新获得焦点时合并刷新请求。切换账号或 Zone 时清空旧结果并丢弃迟到响应。
- [ ] [registry.tsx](../src/frame/desktop/src/app/registry.tsx) 的 `resolveDesktopApps` 按工作区目标复用 `aiworkspace` 的懒加载面板和语言包，继承其窗口规格。用 `text.title` 展示工作区名，图标优先用可访问的封面缩略图，缺失时用 AIWS 图标和稳定配色。同名时展示所有者或短域名。勿将 `logicalAppId` 统一设成 `aiworkspace`，否则 `shortcutRefForApp` 和 `openInClient` 会丢失工作区身份。

| 界面 | 接入与验收 |
| --- | --- |
| [全部应用](../src/frame/desktop/src/desktop/AllAppsPanel.tsx)、[添加到桌面 → 应用](../src/frame/desktop/src/desktop/AddToDesktopDialog.tsx)、[手机主页搜索](../src/frame/desktop/src/desktop/DesktopRoute.tsx) `HomeSearchResults` | 沿用 `isLauncherApp`，能按标题查找、打开或添加。已添加状态按工作区分别计算。 |
| [任务栏菜单](../src/frame/desktop/src/desktop/TaskbarParts.tsx) | 右键或长按支持添加到桌面、移除、固定和取消固定。各自显示运行和激活状态。 |
| [发送到其他 BuckyOS 应用](../src/frame/desktop/src/transfer/ShellTransferLayer.tsx) | 沿用其他已打开窗口的列表，用工作区名区分。手机切换后按 `windowId` [探测接收能力](../src/frame/desktop/src/transfer/gesture.ts)，确认后投递。 |
| AppService、安装卸载、权限管理、文件「打开方式」 | 保持真实服务或能力筛选。检查 [content/open.ts](../src/frame/desktop/src/app/content/open.ts) 对 `snapshot.apps` 的消费，不能自动把所有工作区当文件处理器。勿改 `apps.list`，勿把用户数据写进静态 [system-apps.json 生成逻辑](../src/frame/desktop/src/app/standalone/manifest.ts)。 |

### 2.2 从工作区发送到桌面

- [ ] 在 `W/ui/WorkspaceList.tsx` 的 `cardActions`、[工作区卡片 ⋯](../src/frame/desktop/src/app/aiworkspace/ui/home/cards.tsx) 和[已打开工作区的菜单](../src/frame/desktop/src/app/aiworkspace/ui/framework/builtin.ts) 提供「添加到桌面」，复用系统文案，已添加时明确提示。添加的是工作区入口，即使从某个画布操作也不固定到该画布。用户只需有权打开工作区和写自己的桌面，无需工作区管理权。
- [ ] 桌面内统一走 `canEditDesktop → isAppOnDesktop → addAppToDesktop`，复用 [desktopFolder.ts](../src/frame/desktop/src/models/desktopFolder.ts) 和 [items.write / items.delete](../src/frame/control_panel/src/desktop_folder.rs)。保存在 `/home/{user}/Desktop`，沿用文件名清洗、重名编号、创建时防覆盖和写失败回读。中文长标题按 UTF-8 截断，含编号及 `.lnk` 不超过 255 字节。重复点击只写一份，不自动铺满桌面，不改默认种子。
- [ ] 按宿主提供添加动作。`/workspace` 经 `startStandalone` 启动，没有加载桌面文件夹。同源独立页可复用 [desktop_items.ts](../src/frame/desktop/src/api/desktop_items.ts) 先读目录再判重写入，或交回已登录的桌面处理。短域独立页只能通过受信宿主确认目标，缺少宿主能力或访客态隐藏动作。不可从子域直接写父域桌面。
- [ ] `resolveShortcutApp` 当前找不到应用会隐藏图标。目录晚到时用 `relayoutFromFolder` 恢复，保留按文件名保存的页码与位置。刷新名称和图标无需改写文件。网络失败保留引用并可重试，确认删除或失权后从候选项移除，遗留快捷方式可清理，不泄露旧内容、不自动删用户文件、不回落到最近工作区。

### 2.3 独立窗口与准确投递

- [ ] 桌面内统一经 `openAppWindow(工作区启动标识)`。在 [AIWorkspaceAppPanel](../src/frame/desktop/src/app/aiworkspace/AIWorkspaceAppPanel.tsx) 从条目取得固定的 `workspaceId`，直接进入现有会话打开流程，跳过 `readRecent`。同一工作区再次打开只激活或恢复，显式深链才定位画布或记录。不同工作区分别持有 `WorkspaceStore`、会话、撤销栈、离线锁和关闭保护。不要用 `window.location.assign` 导航整个桌面。
- [ ] 列表选取、新建、模板创建、克隆或导入后选择「打开」，都把目标交给同一打开逻辑。新 ID 先加入当前目录再启动。保留母应用的普通启动恢复行为，恢复也转交目标窗口。显式「打开工作区」调出列表时跳过恢复，保持 A 窗可用。保留 `new_from_template` 和现有「在新标签页打开」。
- [ ] 补齐 [openApp.ts](../src/frame/desktop/src/app/openApp.ts)、`app/launchPath.ts` 和 `DesktopRoute.tsx` 的请求处理。冷启动 `?open-app=…` 要等工作区目录就绪再消费一次。通知从 `shared/activity/notifies.ts` 返回的 `href` 取主机，单用 `path` 会丢工作区。用 [links.ts](../src/frame/desktop/src/app/aiworkspace/links.ts) 校验本区主机和目标，保留 `id`、`block`、`annotation`、`record`、`occ`、`page`、`p.*`。邀请、公开页和放映链接继续走原有流程。
- [ ] [SourceHandover](../src/frame/desktop/src/app/aiworkspace/ui/handover/SourceHandover.tsx) 当前直接 `openAppWindow('aiworkspace')`。[externalImports](../src/frame/desktop/src/app/aiworkspace/ui/import/externalImport.ts) 只有一份 `pending` 和 `windowWorkspace`。改为目标工作区、窗口和请求逐一对应，指定 B 的导入由 B 消费一次，无目标的选择面板只弹一份。
- [ ] 相同模板生成的两个工作区可以有相同控件 ID。按窗口或 store 隔离 `conversationLaunch`、[记录定位监听器](../src/frame/desktop/src/app/aiworkspace/ui/controls/data/focus.ts) 和[画布链接参数](../src/frame/desktop/src/app/aiworkspace/ui/controls/schedule/params.ts)，避免两个窗口读取同一份全局状态或页面地址。
- [ ] 核对 `CanvasView` 与 `WorkspaceShell` 的全局按键、复制、粘贴和撤销事件，仅前台目标窗口响应。最小化不卸载，关闭或注销保留 `registerCloseGuard`。目录刷新时 [窗口层](../src/frame/desktop/src/desktop/windows/model.ts) 找不到 app 会跳过该窗，需保留在用的窗口定义直到安全关闭。确认撤权时停止访问并清除受限展示，按原有离开流程处理未保存编辑。

## 3. P0 · BuckyOSApp 桌面客户端

路径相对同级仓库 `BuckyOSApp/`。这里有独立的应用目录和原生窗口，Web Desktop 的改动不会自动生效。

- [ ] `src/features/apps/catalog.ts` 的 `readCatalog/buildCatalog` 现聚合 `apps.list` 和 `/system-apps.json`。用同一登录 Zone 的 `ZoneChannel.rpc` 读取 `aiworkspace` 的 `ws.list`，校验业务结果，按第 1 节补充可启动条目。失败不阻塞原目录。覆盖 `launcherEntries`、`src/pages/main/Apps.tsx`、`src/features/home/ShortcutsSection.tsx` 的添加对话框。客户端「添加到首页」写 `client_home.shortcuts` 中的 `entry.id`，与 Zone 桌面的 `.lnk` 分别维护。
- [ ] `appOfUrl` 当前对 `aiws-*` 换了 host 和 home，却沿用母应用的 instance。让短域直链、Web 的 `app/standalone/host.ts::openInClient`、客户端图标和通知经 `src/features/content/openService.ts::openEntry` 解析到同一个工作区实例。保留本来可通过链接访问但不在目录里的页面，不因此将它加入启动器。
- [ ] 检查 `src-tauri/src/content/policy.rs::is_aiworkspace_pair`。当前允许列表和不同工作区跨主机原窗跳转。桌面上的「列表 → A」「A → B」按目标打开或聚焦原生窗口，同工作区页面导航留在本窗。保留 `src-tauri/src/zone/mod.rs::launch_target_of` 对 `aiworkspace` 的服务登录映射、关闭保护和手机返回行为。用真实客户端验证 A、B 能同时出现在系统窗口切换器里。

## 4. 独立页面与外区

- [ ] **P0 · 保持现有地址和登录链路。** 浏览器独立页按需经 `ws.get_info.public_base`、`workspacePageUrl`、[workspaceLaunchUrl](../src/frame/desktop/src/app/aiworkspace/launch.ts) 打开。Zone 根域的浏览器仍通过 Control Panel 的 `auth.prepare_app_launch` 请求 `service_id: 'aiworkspace'` 的登录委派，原生容器走自己的登录流程。`/workspace` 是列表，不能拼 `/workspace/<id>`。无 `public_base` 的环境仍可用桌面内面板，独立页面动作提示不可用。
- [ ] **P1 · 已加入的外区工作区。** 按 `wsListJoined()` 分开取 `joined` 和 `unavailable_zones`，参考 `W/ui/home/model.ts::workspaceRecentId`，外区标识须包含规范化的 `zone_host`，不能只存首段。来源限已加入的工作区。复用 `workspaceOriginOn` 和外区直达逻辑，不向外区传本区登录回调，不在本区用同号 ID 打开。外区卡片目前隐藏 ⋯，单独提供本人的快捷方式操作，不能暴露本区管理动作。外区不可达不影响本区。

## 5. 验收和回归

- [ ] **双窗是 P0 完成条件。** 用两个同模板、同标题的工作区分别从桌面与搜索打开。Web 断言两个 `data-window-id` 各自包含正确的 `data-workspace-id`，原生断言不同的 view ID。交替输入、撤销、最小化、恢复、拖动、缩放和关闭。重复打开 A 不创建第三个工作区窗，不重置视图。给 B 投递文件或记录链接，A 的内容、选中和未保存输入不变。
- [ ] **快捷方式和权限。** 从卡片与应用菜单重复添加，检查实际文件内容、刷新后位置和同账号另一设备直达。覆盖同名、改名、克隆、删除、撤权、切换账号、目录慢于桌面、写失败和离线副本。原 `{"app":"aiworkspace"}` 快捷方式、常规应用、文件处理器及 AppService 列表保持原行为。外区阶段加同号不同 Zone 测试。
- [ ] **修正旧的单窗假设。** 更新 [preview-import.spec.ts](../src/frame/desktop/tests/aiworkspace/preview-import.spec.ts) 的 `HO-02`，它目前要求从 A 导入 B 后只剩一窗。同步调整 `tests/aiworkspace/fixtures.ts` 的定位范围，保留 `ui.spec.ts` 的 `UI-P01` 最近恢复及链接优先测试。把双窗、选择器、快捷方式用例放进下面对应套件。

在 `buckyos/src/frame/desktop/` 执行以下检查。

```bash
pnpm check
deno test --config tests/datamodel/messagehub.deno.json --no-check -A tests/datamodel/desktop-folder.test.ts tests/datamodel/system-apps.test.ts tests/datamodel/shared-boundary.test.ts
pnpm exec playwright test tests/e2e/pages/desktop-folder.spec.ts tests/e2e/pages/open-app.spec.ts tests/e2e/pages/standalone-apps.spec.ts tests/e2e/flows/desktop-window-minimize.spec.ts
pnpm exec playwright test -c playwright.aiworkspace.config.ts home.spec.ts ui.spec.ts preview-import.spec.ts
```

在 `BuckyOSApp/` 验证应用目录、首页快捷方式和原生导航。

```bash
pnpm test src/features/apps/catalog.test.ts src/features/apps/launcher.test.ts src/features/home/shortcuts.test.ts src/features/content/openService.test.ts
cargo test --manifest-path src-tauri/Cargo.toml --lib content::policy::tests
```

AIWS Playwright 使用独立后端和模拟桌面。交付时另列真实 Zone 的短域登录、桌面跨设备恢复和原生双窗实测结果，注明未验证的平台。
