# AIWS 演示 UI 改版验收记录

2026-12-17 · 对应 [aiws-presentation-ui-todo.md](aiws-presentation-ui-todo.md)。工作树基于 `main@7a9bba8ee`，改动未提交。下文前端路径相对 `src/frame/desktop/src/app/aiworkspace/`，测试相对 `src/frame/desktop/`。

## 1. 结论

本机放映、公开课主讲与听众、公开课提示器、公共大屏和回放都已换到同一个深色演示外壳上（`presentation/shell.tsx` 的 `LiveShell`）。各自的状态仍由原来的控制器提供：本机放映用 `controller.ts`，公开课用 `channel.ts` / `room.ts`。

主线已经跑通，并有端到端用例覆盖：主讲人停在讲稿上就地处理两人举手，听众自由浏览后一键回到主讲视角，五类邀请逐条撤销，回放按章节跳转。

勾选情况见第 8 节。未勾选的是三类：这次没有改版的（路径编辑器 C3），基线就失败的（P3-13 可操作 Block、`framework.spec` 菜单三条），以及只做了代码而没有端到端验证的（全屏和另一屏、重连、所有者非主讲、RTL、200% 字号）。

## 2. A1 迁移对照表

「测试」一栏写的是覆盖该入口的用例。S-05、S-06、P3-20 是这次新增的，V-01 加了就地举手的断言。标「基线失败」的用例在改动前的工作树上就失败（见第 5 节）。

### 本机放映（`presentation/StageView.tsx`）

可用身份：开始放映的人。在线可写者锁定原件；含可操作 Block 时用临时副本；在线读者只读；离线只在本窗口只读。

| 原入口或 testid | 新位置 | 测试 |
| --- | --- | --- |
| 根 `aiws-show`：`data-step / data-index / data-count / data-black / data-free / data-live / data-show-id` | 外壳根节点，属性不变；新增 `data-chrome`（`over` 画面铺满、`full` 控制台、`picture` 纯画面） | P3-01…20 |
| 浮动控制条 `aiws-show-bar` | 外壳底栏。`over` 下闲置约 2 秒隐去；打开侧栏、对话框或用笔、橡皮时保持显示 | P3 theme、P3 dark |
| `aiws-show-prev / -next / -counter` | 底栏中组。末步「下一步」禁用，标题写已到结尾 | P3-01、P3-20 |
| 步骤浮层 `aiws-show-steps`，条目 `aiws-show-step-<id>` | 点计数打开对话框 `aiws-show-steps-dialog`，内含同名列表和条目（缩略图加文字） | P3-20 |
| Home / End（原来只有按键） | 「更多」`aiws-show-more` 里的 `aiws-show-first / -last`，按键照旧 | P3-16、P3-20 |
| `aiws-show-pointer` | 底栏左组；不超过 360px 时移入「更多」 | P3-14 |
| `aiws-show-pen`、色板、`aiws-show-eraser / -ink-undo / -ink-clear`、`aiws-show-ink-tools` | 底栏左组；打开笔时上方浮出色板和橡皮、撤销、清空 | P3-14 |
| `aiws-show-black` | 底栏左组，窄于 900px 时进「更多」；黑屏时舞台上有 `aiws-show-unblack` | P3-16、P3-20 |
| `aiws-show-notes`、浮层 `aiws-show-notes-panel`（`-notes-title / -notes-body`） | 侧栏 `aiws-show-notes-panel` 用 `presentation/NotesPanel.tsx`：私有标识、字号 `aiws-show-notes-smaller / -larger`（按本机记忆）、正文 `aiws-show-notes-body`、下一步 `aiws-show-next-step`（带 `data-step`，末步写「这是最后一步」）。标题并入面板头 | P3 dark、P3-20 |
| `aiws-show-link / -link-panel / -link-input` | 底栏右组，窄于 900px 时进「更多」；对话框里有新窗口打开、复制、复制成功提示；复制失败时选中文本 | P3-15、P3 dark、P3-18 |
| `aiws-show-fullscreen` | 菜单 `aiws-show-fullscreen`：控制台全屏 `aiws-show-full-console`、纯画面 `aiws-show-full-picture`、退出 `aiws-show-full-exit`；舞台角上的退出键 `aiws-live-exit-full`。手机隐藏 | 未自动化（无头浏览器无全屏） |
| 另一屏（`getScreenDetails`，原为图标按钮） | 「更多」`aiws-show-other-screen`，不支持时不显示，失败留在本屏并提示 | 未自动化 |
| `aiws-show-status`、说明条 `aiws-show-note` | 状态按钮（`over` 时在底栏，控制台在顶栏，手机在「更多」`aiws-show-status-item`）打开 `aiws-show-status-panel`；中继异常 `aiws-show-trouble` 浮在舞台上，顶栏同时有提示 | P3-14、P3-18 |
| `aiws-show-back` | 自由浏览时浮在舞台上 | P3-05、P3-20 |
| `aiws-show-exit` | 底栏右端 | P3-x |
| 新增 | 控制台 `aiws-show-console`、缩略条 `aiws-show-film`（条目 `aiws-show-film-<id>`）与开关 `aiws-show-film-toggle` | P3-20 |

本机放映始终没有成员、邀请和回放操作。

### 公开课主讲人（`session/Rooms.tsx` 的 `PresenterRoom`）

可用身份：主讲人。只有当前控制端（`controlsRoom`）能驱动舞台；其他终端看得到「在这里控制」。所有者可以管理邀请、成员和结束。

| 原入口或 testid | 新位置 | 测试 |
| --- | --- | --- |
| 根 `aiws-session-presenter`：`data-state / data-channel / data-controls / data-following` | 外壳根节点，属性不变；新增 `data-stacked / data-phone` | S-01、S-05、S-06 |
| `aiws-session-start`、准备遮罩 `aiws-session-prestart`、`aiws-session-voice-unavailable` | 准备遮罩里有标题、步骤数、语音不可用原因、开始、邀请 | S-01、S-05 |
| `aiws-session-takeover` | 顶栏「在这里控制」；接管后旧端的键、笔、指针、镜头采样都停下 | S-06 |
| `aiws-session-end`（原用 `window.confirm`） | 顶栏，经确认框 `aiws-session-end-confirm`（`-ok / -cancel`），写明影响所有人；失败时留在原地 | S-01、S-04、S-05、DV |
| `aiws-session-links`、`aiws-session-open-links`、浮层 `aiws-session-links-panel` | 顶栏按钮和准备遮罩打开对话框 `session/LinksDialog.tsx`（`aiws-session-links-panel`）。生成用 `aiws-session-new-{at,speaker,dt,dt-voice,pt}`（原为 `-new-at / -speaker / -dt / -pt`，新增远程大屏）；每行 `aiws-session-invite-<kind>`，带复制 `-invite-copy`、撤销 `-invite-revoke`、复制失败时的 `-invite-link`、提示器的可信提醒 | Q19、S-05 |
| `aiws-session-notes / -notes-panel` | 侧栏标签「讲稿」，用 `NotesPanel`（`aiws-session-notes-body / -notes-larger / -next-step`） | V-01、S-05 |
| `aiws-session-people / -people-panel`，以及 `aiws-session-person*`、`-room-speak*`、`-mute-all` | 侧栏标签「成员」，管理项不变；举手列表 `aiws-session-hands` 常驻在侧栏标签下，切到哪个标签都能就地允许或拒绝（`aiws-session-hand-allow / -refuse`、多人时 `-hands-more`）；标签有 `data-alert` | V-01、V-02、S-05 |
| 新增 | 侧栏标签「互动」`aiws-session-interact`：近期弹幕和定点反馈、计数、未读 | —— |
| `aiws-session-prev / -next / -counter / -steps` | 底栏中组；计数打开 `aiws-session-steps-dialog`，内含 `aiws-session-steps` 和 `aiws-session-step-<id>` | S-01、S-05、S-06 |
| `aiws-session-pointer / -pen / -black` | 底栏左组；窄屏时黑屏进「更多」`aiws-session-more`；笔有五色 | —— |
| `aiws-session-back`、`aiws-session-problem` | 浮在舞台上 | —— |
| `aiws-session-bar` | 外壳底栏 | —— |
| `aiws-session-status` | 顶栏状态 | —— |

### 听众、大屏、提示器、入口

| 原入口或 testid | 可用身份和条件 | 新位置 | 测试 |
| --- | --- | --- | --- |
| `aiws-session-audience`：`data-state / data-channel / data-following` | 听众、外部 DID、访客、嘉宾 | 外壳根节点 | S-01、S-05、S-06 |
| `aiws-session-audience-bar`、`-follow / -following`、`-symbol-*`、`-danmaku-input / -send`（原外层 `aiws-session-danmaku-form` 去掉）、`-pure` | 可互动的听众（访客按 `guest_interact`） | 底栏：状态、跟随或返回主讲视角、四种反馈、弹幕、语音；侧栏收起时仍可发弹幕和举手 | S-01、S-05、S-06 |
| 新增 `aiws-session-leave` → `aiws-session-left`（`aiws-session-rejoin`） | 任何加入者 | 顶栏；只断开本端 | S-05 |
| `aiws-session-watch-only`、`aiws-session-waiting` | 访客仅看，或开讲之前 | 不变 | S-01 |
| `aiws-session-display` | `dt_` | 不挂侧栏和个人工具；有语音时 `aiws-session-display-sound` | S-01 |
| `aiws-session-prompter` + `aiws-prompter-*` | `pt_` | 和本机提示器共用 `presentation/PrompterPanel.tsx`，状态分开 | S-06 |
| `aiws-session-gate / -name / -join / -signin / -failed / -page` | —— | 不变 | S-01、S-05 |
| `aiws-start-*` | —— | 不变；新增无可播步骤的 `aiws-start-empty`；离线时公开课页签禁用并说明原因 | P3-18、V-02 |
| `aiws-session-create*`、`aiws-session-history*` | —— | 不变；新增取消 | V-02、Q19 |
| `aiws-path-* / aiws-step-* / aiws-guide-* / aiws-stage-*` | —— | 没有改动 | P3-01…11 |
| `aiws-choice-publish`（原用 `window.prompt`） | 审阅者 | 就地表单 `aiws-choice-publish-form`：`aiws-choice-correct-<i>`、`-publish-confirm / -cancel`，默认选中最多人选的一项 | S-01 |
| 新增 `aiws-choice-share-<i>` | 非审阅者 | 只用已公布结果里公开的 `distribution / answered` | —— |
| `aiws-audience-*`、`aiws-my-session-*` | —— | 不变 | S-02、S-01 |

### 回放（`session/ReplayRoom.tsx`）

| 原入口或 testid | 新位置 | 测试 |
| --- | --- | --- |
| `aiws-session-replay`、`-replay-head`、`-replay-stage` | 外壳根节点、顶栏、舞台 | S-01 |
| `aiws-session-timeline`，以及 `-replay-play / -clock / -scrub / -speed / -step`、`-speaking-span` | 底栏（回放载入以后才挂这个 testid，和原来一样） | S-01、V-02 |
| `aiws-session-save`、`-replay-state`、`-incomplete` | 顶栏。到期时间 `aiws-session-replay-expiry` 和归档状态从 `session.get` 重新读，不再依赖入场时的 `welcome` | S-01、S-05 |
| `aiws-session-delete`（原用 `window.confirm`） | 确认框 `aiws-session-delete-confirm` | —— |
| 准入对象面板 `aiws-session-replay-access`（原为常驻面板） | 顶栏按钮打开对话框 `aiws-session-replay-access-panel` | —— |
| `aiws-session-posts`、`-post-*`、`-rate-*`、`-posts-toggle` | 右栏「讨论」 | S-01、S-05 |
| 新增章节 `aiws-session-chapters / -chapter` | 右栏，来自 `marks()`，同一步重复访问时各自成章 | S-05 |

### 键位

| 场景 | 实现 | 测试 |
| --- | --- | --- |
| 本机与可控的公开课舞台 | `presentation/keys.ts` 的 `stageKey`：→ ↓ PageDown 空格下一步，← ↑ PageUp 上一步，Home / End，B 或句点黑屏。重复、修饰键、输入法合成、表单、从键盘移到按钮上的空格和回车都不触发 | P3-16、S-05、S-06 |
| 本机独有 | Enter / Backspace；Esc 依次让出可操作 Block、对话框、侧栏、工具、自由浏览，最后退出 | P3-20 |
| 公开课 | Esc 只关临时层、退出工具、返回当前步，从不结束全场；T 按住说话 | S-05、V-01 |
| 焦点失落时（例如撤销了焦点所在的那一行） | 打开的对话框仍响应 Esc，放映此时不处理按键 | S-05 |

## 3. 与原型和 TODO 的差别

- 没有做角色切换和示例数据，一切按服务端返回的身份渲染。没有讲稿、头像、语音时，显示空态或按名字生成的字母头像。
- 本机放映默认用画面铺满（`over`）加浮动底栏，控制台（`full`）由底栏按钮或全屏菜单打开。原型只画了公开课主讲的控制台。
- 控制条不再放进工作区的情境工具区（`ContextZone`）：演示占满窗口，软键盘避让在外壳里做，按 B2 的「在演示内等价实现」。`ui/framework/ContextZone.tsx` 本身没有改。
- 公开课的笔写入运行工作区，所以没有撤销和清空（原型里有）；本机放映保留橡皮、撤销、清空。
- 听众的题目分布只在已公布结果明确带了 `distribution` 时显示。当前服务端公布的结果里是否带这一项，没有在这次核对，不带就不显示。
- 路径编辑器（C3）没有改版：原型和设计说明都没有画它，功能和测试保持原样。

## 4. 新增和拆开的文件

- `presentation/shell.tsx`：外壳、布局探测、闲置隐藏、全屏菜单、对话框、确认框。
- `presentation/live.css`：限定在 `.aiws-live-theme` 内的色板和外壳样式，不碰 Desktop 主题。
- `presentation/thumbs.tsx`：缩略图缓存（换身份、换权限、换场时清掉）、缩略条（虚拟化）、步骤列表、暗场。
- `presentation/NotesPanel.tsx`、`presentation/PrompterPanel.tsx`、`presentation/keys.ts`、`presentation/clock.ts`、`presentation/useTarget.ts`。
- `session/LinksDialog.tsx`、`session/RoomPanels.tsx`（侧栏标签、举手、互动、成员）、`session/usePeople.ts`。
- `session/labels.ts` 新增语音模式的键表，把运行时拼出来的文案键改成字面量。
- 文案：`src/i18n/aiworkspace/{presentation,session,shell}.ts` 和 8 个语言表补齐新键。中文、繁中统一为「本机放映」「公开课」「主讲人」「听众」「申请发言」「在这里控制」「讲稿」。原来的「本地放映」改为「本机放映 · 离线」。
- 文档：`design/workspace/BuckyOS AI Workspace UI 框架PRD.md` §4.4 和实现对照表。服务端协议、数据格式、SDK 都没有改，`src/frame/aiworkspace/README.md` 不受影响，也不涉及 `cmd_skills`。`doc/zh_CN/aiworkspace.md` 的「演示与打印」只讲演示路径、`show.*` / `session.*` 和专用运行工作区，界面改版不影响它；`sdk/zh_CN/` 里没有讲演示界面的文章。

## 5. 验证

### 命令

在 `src/frame/desktop/` 下执行。Playwright 用离线预览构建（`VITE_CP_USE_MOCK=true vite build`，通过 `AIWS_E2E_WEB` 指给配置），服务端用本机 `target/debug` 的 `aiworkspace` 和 `nfs_server`，每批一个 `AIWS_E2E_TAG`。

```bash
node --max-old-space-size=4096 node_modules/typescript/bin/tsc -b          # pnpm check
node node_modules/eslint/bin/eslint.js src/app/aiworkspace/{session,presentation,ui/classroom,standalone} tests/aiworkspace/{session,presentation,session-voice,offline-presentation}.spec.ts
deno test --allow-read --allow-env tests/datamodel/aiworkspace-i18n.test.ts
deno test --no-check --allow-read --allow-env --unstable-sloppy-imports tests/datamodel/aiworkspace-i18n-runtime.test.ts
playwright test --config=playwright.aiworkspace.config.ts '(^|/)(presentation|offline-presentation|session|session-readers|session-voice)\.spec\.ts$'
playwright test --config=playwright.aiworkspace.config.ts '(^|/)(framework|ui|datamode|phone|mobile|home|settings-home-data|canvas|floating-block|pdf-import|office-import|print|extensions|media)\.spec\.ts$'
playwright test --config=playwright.aiworkspace.config.ts probe.spec.ts -g 'P3-19'
```

### 结果

| 检查 | 改动前 | 改动后 |
| --- | --- | --- |
| `pnpm check`（`tsc -b`） | —— | 通过 |
| eslint（上述目录和用例） | —— | 无报错 |
| i18n 静态检查 | 56 通过、11 失败 | 56 通过、11 失败。失败的是同样 11 项，全部和这次无关（`float.* / directory.album.* / table.* / foot.*` 等缺译、后端英文）。未使用的键从 108 降到 104，未知键从 43 降到 39 |
| i18n 运行时 | 5 通过 | 5 通过 |
| 核心集 | 31 个用例：29 通过、2 失败（P3-13、Q19 手机） | 34 个用例（新增 S-05、S-06、P3-20）：33 通过、1 失败（P3-13，失败原因和改动前相同：舞台上找不到可操作 Block 的 textarea），用时 3.9 分钟。之后 S-05 加了听众 1440×900、1280×720 两张截图和等淡入淡出结束再截图，单独重跑通过 |
| 第二组 | 144 个用例：132 通过、12 失败 | 144 个用例：132 通过、12 失败。和改动前比，datamode §15-11 通过了，phone PH19 失败，其余 11 条失败相同（见下） |
| P3-19（探针） | —— | 通过（16.9 秒） |

改动前就失败的有：P3-13（可操作 Block 在舞台上找不到 textarea）、canvas UI08/09 与 UI10、datamode §15-11、extensions 两条、framework §15-2 / §4-1-2 / §4-3、phone PH16 / PH18 / PH20、settings-home-data §15-10。Q19 手机底部选择器改动前失败，改动后通过。

PH19（手机属性面板收起后的高度）在第二组里失败，但它本身不稳定：单独连跑三次，改动前的构建两过一败，改动后的构建一过两败，失败都是收起后面板高度 587 与预期 399.5 不符，和演示界面无关。datamode §15-11 改动前失败、这次通过，没有单独复跑。

第二组跑在倒数第二个构建上。之后的改动只在演示外壳、公开课回放、课堂 Block 的勾选框样式（`.aiws-check`），只有 `presentation/`、`session/`、`ui/classroom/` 用到，核心集在最终构建上重跑。

## 6. 截图

截图来自上面的 Playwright 用例，用的是测试账号（alice、bob、小明、小红、访客）。邀请列表在截图时整块遮住，地址栏不在截图里，没有令牌或真实个人信息。

| 尺寸或状态 | 主讲人 | 听众 |
| --- | --- | --- |
| 1440×900 | `presenter-live-1440`、本机放映 `p3-20-over-1440`、`p3-20-console-1440` | `audience-live-1440x900` |
| 1280×720 | `presenter-live-1280`、`p3-20-1280` | `audience-live-1280x720` |
| 1280×800 | —— | `audience-live-1280`（开讲时）、`audience-choice-1280`、`audience-replay-1280` |
| 390×844 | `presenter-phone-390`、`p3-20-phone-390` | `audience-phone-390` |
| 320×640 | `presenter-320`、`p3-20-320` | `audience-320` |
| 手机横屏 844×390 | `presenter-phone-landscape`、`p3-20-phone-landscape` | `audience-phone-landscape` |
| 准备与邀请 | `presenter-links-1440` | —— |
| 多人举手 | `presenter-hands-1440` | —— |
| 答题 | —— | `audience-choice-1280` |
| 黑屏和恢复入口 | `p3-20-black` | —— |
| 提示器 | `p3-15-prompter`、`dark-prompter` | —— |
| 回放 | `presenter-replay-1440` | `audience-replay-1280` |

图在 [aiws-presentation-ui-acceptance/](aiws-presentation-ui-acceptance/)，已从 PNG 转成 WebP。本机放映截图里的画面是测试课件第一步，只有一条「BuckyOS AI Workspace」横幅，其余是留白。测试用的无头 Chromium 没有彩色表情字体，听众条上 👍、❓、👏、💡 四个反馈键在截图里是方框；按钮文字就是这四个表情字符，有表情字体的系统会正常显示，但没有在真实设备上截图核对。

## 7. 没有测的环境

- 真实 Zone 的 DV（`tests/dv/aiworkspace.session.spec.ts`）：这次只把其中的结束确认改成新确认框，没有在真实 Zone、网关 WSS、OOD 混音和录制上跑。
- 浏览器全屏、另一屏放映（`getScreenDetails`）：无头 Chromium 不支持，只确认了菜单项存在、按条件出现。
- Safari / iOS、Firefox，真实手机的软键盘和安全区、左右分屏。
- 200% 字号、RTL（阿拉伯语）：样式用的是逻辑属性，方向图标会翻转，但没有逐页截图核对。
- 断线重连、长轮询回退：`channel.ts` 只加了两件事（开讲时校正时钟、重连后重发跟随状态），没有专门构造断线。
- 所有者不是主讲人的场次：代码按 `controlsRoom` 和角色分支处理，没有端到端用例。
- 公开课的板书失败提示、课件音视频跨端同步：沿用原实现，`media.spec.ts` 只覆盖通用媒体。

## 8. 勾选情况和遗留项

- **已勾选**：A1、A2、B1、B2、B3、B4、B5、C2、C4、C5、C6、D1–D6、E1–E4、E6、F1、F2、F6、F7、F8、G3、G4、H1–H5、I1 文案，I2 的「准入」「语音」「课堂」「回放与历史」四行，以及最后三项：
  - 共享数据、权限和服务：没有改。`src/frame/aiworkspace/` 和 SDK 都没动；`session/channel.ts` 只在客户端多做两件事（开讲时校正时钟、重连后重发跟随状态），用的是已有的 `ping` 和 `follow` 消息。邀请地址仍是 `?session=<id>#k=<token>`，S-05 核对了复制出的地址。所以没有补跑 Rust 测试。
  - 截图：第 6 节，五种尺寸都有主讲和听众两端，另有六个关键状态。
  - 验收记录：就是这份文档；受影响的中文文档只有 `design/workspace/BuckyOS AI Workspace UI 框架PRD.md`，已改（第 4 节）。
- **未勾选**及原因：
  - A3：所有者不是主讲人的场次没有用例。
  - B6：全屏的两种方式未能自动验证，退出全屏后焦点是否恢复也没有核对。
  - C1：入口代码没有改，但 `framework.spec` 菜单的三条用例改动前就失败。
  - C3：路径编辑器没有改版。
  - E5：弹幕去空白和回车发送已经有用例；失败重试、并发发送、匿名没有用例。
  - E7：没有构造断线。
  - F3、F4、F5：沿用原实现，这次没有专门验证。
  - G1：P3-13 改动前就失败。
  - G2：全屏和另一屏没有自动化。
  - I1 中的按键和焦点、手机与小窗口：200% 字号、RTL、软键盘没有实测。
  - I2 的「入口与编辑」「本机生命周期」「性能与渲染」「同步与接管」：分别受上面这些基线失败和未测项影响。
