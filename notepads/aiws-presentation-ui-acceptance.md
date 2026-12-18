# AIWS 演示 UI 改版验收记录

2026-12-17 · 对应 [aiws-presentation-ui-todo.md](aiws-presentation-ui-todo.md)。第一轮基于 `main@7a9bba8ee`，已提交为 `9660e0822`。第二轮补齐第一轮没有勾选的各项，基于 `90cb8f576`，改动未提交。下文前端路径相对 `src/frame/desktop/src/app/aiworkspace/`，测试相对 `src/frame/desktop/`。

## 1. 结论

本机放映、公开课主讲与听众、公开课提示器、公共大屏和回放都已换到同一个深色演示外壳上（`presentation/shell.tsx` 的 `LiveShell`）。各自的状态仍由原来的控制器提供：本机放映用 `controller.ts`，公开课用 `channel.ts` / `room.ts`。

主线已经跑通，并有端到端用例覆盖：主讲人停在讲稿上就地处理两人举手，听众自由浏览后一键回到主讲视角，五类邀请逐条撤销，回放按章节跳转。

第二轮补了第一轮缺的用例：所有者不是主讲人、全屏和另一屏、断线和网关卡住、按键和焦点、手机和小窗口（RTL、200% 缩放、软键盘、不支持元素全屏）、板书、课件声音、语音异常，修了这些用例找出的问题（第 9 节）。另外在本机 PVE 的真实 Zone 上，用 Chromium、Firefox 和 WebKit 跑了公开课和本机放映。TODO 现已全部勾选，依据见第 8 节。没有覆盖的是真实设备（真机 Safari、软键盘、安全区、旋转），见第 7 节。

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
| `aiws-show-fullscreen` | 菜单 `aiws-show-fullscreen`：控制台全屏 `aiws-show-full-console`、纯画面 `aiws-show-full-picture`、退出 `aiws-show-full-exit`；舞台角上的退出键 `aiws-live-exit-full`。纯画面收起讲稿；Esc 先退出全屏，焦点回到全屏按钮。浏览器不支持元素全屏时，纯画面就是铺满的 `over`。手机隐藏 | P3-21、P3-24、真实 Zone |
| 另一屏（`getScreenDetails`，原为图标按钮） | 「更多」`aiws-show-other-screen`，不支持时不显示；失败时留在本屏，舞台上出现可关闭的提示 `aiws-show-screen-problem` | P3-21（`getScreenDetails` 用桩，含拒绝） |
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
| `aiws-session-takeover` | 顶栏「在这里控制」；接管后旧端的键、笔、指针、镜头采样都停下 | S-06、S-07、真实 Zone |
| `aiws-session-end`（原用 `window.confirm`） | 顶栏，经确认框 `aiws-session-end-confirm`（`-ok / -cancel`），写明影响所有人；失败时留在原地 | S-01、S-04、S-05、DV |
| `aiws-session-links`、`aiws-session-open-links`、浮层 `aiws-session-links-panel` | 顶栏按钮和准备遮罩打开对话框 `session/LinksDialog.tsx`（`aiws-session-links-panel`）。生成用 `aiws-session-new-{at,speaker,dt,dt-voice,pt}`（原为 `-new-at / -speaker / -dt / -pt`，新增远程大屏）；每行 `aiws-session-invite-<kind>`，带复制 `-invite-copy`、撤销 `-invite-revoke`、复制失败时的 `-invite-link`、提示器的可信提醒 | Q19、S-05 |
| `aiws-session-notes / -notes-panel` | 侧栏标签「讲稿」，用 `NotesPanel`（`aiws-session-notes-body / -notes-larger / -next-step`） | V-01、S-05 |
| `aiws-session-people / -people-panel`，以及 `aiws-session-person*`、`-room-speak*`、`-mute-all` | 侧栏标签「成员」，管理项不变；举手列表 `aiws-session-hands` 常驻在侧栏标签下，切到哪个标签都能就地允许或拒绝（`aiws-session-hand-allow / -refuse`、多人时 `-hands-more`）；标签有 `data-alert` | V-01、V-02、S-05 |
| 新增 | 侧栏标签「互动」`aiws-session-interact`：近期弹幕和定点反馈、计数、未读 | S-08、S-09 |
| `aiws-session-prev / -next / -counter / -steps` | 底栏中组；计数打开 `aiws-session-steps-dialog`，内含 `aiws-session-steps` 和 `aiws-session-step-<id>` | S-01、S-05、S-06 |
| `aiws-session-pointer / -pen / -black` | 底栏左组；窄屏时黑屏进「更多」`aiws-session-more`；笔有五色。黑屏时舞台上有 `aiws-session-unblack` | S-08、S-10、S-12、真实 Zone |
| `aiws-session-back`、`aiws-session-problem` | 浮在舞台上 | —— |
| `aiws-session-bar` | 外壳底栏 | —— |
| `aiws-session-status` | 顶栏状态 | —— |

### 听众、大屏、提示器、入口

| 原入口或 testid | 可用身份和条件 | 新位置 | 测试 |
| --- | --- | --- | --- |
| `aiws-session-audience`：`data-state / data-channel / data-following` | 听众、外部 DID、访客、嘉宾 | 外壳根节点 | S-01、S-05、S-06、S-09、S-13、真实 Zone |
| `aiws-session-audience-bar`、`-follow / -following`、`-symbol-*`、`-danmaku-input / -send`（原外层 `aiws-session-danmaku-form` 去掉）、`-pure` | 可互动的听众（访客按 `guest_interact`） | 底栏：状态、跟随或返回主讲视角、四种反馈、弹幕、语音；侧栏收起时仍可发弹幕和举手。叠放布局下各行按一列排，工具行可折行 | S-01、S-05、S-06、S-08、S-12、S-13 |
| 新增 `aiws-session-leave` → `aiws-session-left`（`aiws-session-rejoin`） | 任何加入者 | 顶栏；只断开本端 | S-05 |
| `aiws-session-watch-only`、`aiws-session-waiting` | 访客仅看，或开讲之前 | 不变 | S-01 |
| `aiws-session-display` | `dt_` | 不挂侧栏和个人工具；有语音时 `aiws-session-display-sound` | S-01 |
| `aiws-session-prompter` + `aiws-prompter-*` | `pt_` | 和本机提示器共用 `presentation/PrompterPanel.tsx`，状态分开 | S-06 |
| `aiws-session-gate / -name / -join / -signin / -failed / -page` | —— | 不变 | S-01、S-05 |
| `aiws-start-*` | —— | 不变；新增无可播步骤的 `aiws-start-empty`；离线时公开课页签禁用并说明原因 | P3-18、V-02 |
| `aiws-session-create*`、`aiws-session-history*` | —— | 不变；新增取消 | V-02、Q19 |
| `aiws-path-* / aiws-step-* / aiws-guide-* / aiws-stage-*` | —— | 改比例和删路径的确认换成页内确认框 `aiws-path-stage-confirm`、`aiws-path-delete-confirm`（`-ok / -cancel`）。改比例时列出受影响的 Frame，并标出被其他路径共用的。其余不变 | P3-01…11（P3-02 改写） |
| `aiws-choice-publish`（原用 `window.prompt`） | 审阅者 | 就地表单 `aiws-choice-publish-form`：`aiws-choice-correct-<i>`、`-publish-confirm / -cancel`，默认选中最多人选的一项 | S-01 |
| 新增 `aiws-choice-share-<i>` | 非审阅者 | 只用已公布结果里公开的 `distribution / answered` | —— |
| 新增 `aiws-session-answer-sheet` | 手机宽度或触屏上的听众；题目开放且本人可答 | 舞台下方的答题区：题目、选项和提交放在这里，幻灯片上只留选项和计数。答题区自己滚动，不压住底栏 | S-13、真实 Zone（WebKit 手机） |
| `aiws-audience-*`、`aiws-my-session-*` | —— | 不变 | S-02、S-01 |

### 回放（`session/ReplayRoom.tsx`）

| 原入口或 testid | 新位置 | 测试 |
| --- | --- | --- |
| `aiws-session-replay`、`-replay-head`、`-replay-stage` | 外壳根节点、顶栏、舞台 | S-01 |
| `aiws-session-timeline`，以及 `-replay-play / -clock / -scrub / -speed / -step`、`-speaking-span` | 底栏（回放载入以后才挂这个 testid，和原来一样） | S-01、V-02 |
| `aiws-session-save`、`-replay-state`、`-incomplete` | 顶栏。到期时间 `aiws-session-replay-expiry` 和归档状态从 `session.get` 重新读，不再依赖入场时的 `welcome` | S-01、S-05 |
| `aiws-session-delete`（原用 `window.confirm`） | 确认框 `aiws-session-delete-confirm` | S-07 |
| 准入对象面板 `aiws-session-replay-access`（原为常驻面板） | 顶栏按钮打开对话框 `aiws-session-replay-access-panel` | —— |
| `aiws-session-posts`、`-post-*`、`-rate-*`、`-posts-toggle` | 右栏「讨论」 | S-01、S-05 |
| 新增章节 `aiws-session-chapters / -chapter` | 右栏，来自 `marks()`，同一步重复访问时各自成章 | S-05 |

### 键位

| 场景 | 实现 | 测试 |
| --- | --- | --- |
| 本机与可控的公开课舞台 | `presentation/keys.ts` 的 `stageKey`：→ ↓ PageDown 空格下一步，← ↑ PageUp 上一步，Home / End，B 或句点黑屏。重复、修饰键、输入法合成、表单、从键盘移到按钮上的空格和回车都不触发；工作区窗口不在最前时不响应 | P3-16、P3-23、S-05、S-06、S-12 |
| 本机独有 | Enter / Backspace；Esc 先退出全屏，再依次让出可操作 Block、对话框、侧栏、工具、自由浏览，最后退出 | P3-20、P3-21、P3-23 |
| 公开课 | Esc 先退出全屏，再关临时层、退出工具、返回当前步，从不结束全场；T 按住说话（带修饰键或在输入框里不算） | S-05、S-12、V-01 |
| 焦点失落时（例如撤销了焦点所在的那一行） | 打开的对话框仍响应 Esc，放映此时不处理按键 | S-05 |

## 3. 与原型和 TODO 的差别

- 没有做角色切换和示例数据，一切按服务端返回的身份渲染。没有讲稿、头像、语音时，显示空态或按名字生成的字母头像。
- 本机放映默认用画面铺满（`over`）加浮动底栏，控制台（`full`）由底栏按钮或全屏菜单打开。原型只画了公开课主讲的控制台。
- 控制条不再放进工作区的情境工具区（`ContextZone`）：演示占满窗口，软键盘避让在外壳里做，按 B2 的「在演示内等价实现」。`ui/framework/ContextZone.tsx` 本身没有改。
- 公开课的笔写入运行工作区，所以没有撤销和清空（原型里有）；本机放映保留橡皮、撤销、清空。
- 听众的题目分布只在已公布结果明确带了 `distribution` 时显示。当前服务端公布的结果里是否带这一项，没有在这次核对，不带就不显示。
- 路径编辑器（C3）只改了确认：改比例、删路径从浮条和 `window.confirm` 换成页内确认框，改比例时列出受影响和被其他路径共用的 Frame，一次提交、可撤销。面板的层级和布局没有重排，因为原型和设计说明都没有画它。
- 手机或触屏上的听众答题时，题目、选项和提交放到舞台下方的答题区（`aiws-session-answer-sheet`），幻灯片上只留选项和计数。舞台按手机宽度缩小后，课件里的选项只有约 6px 高，点不中。
- 「放到其他屏幕」失败的提示从角落通知改为舞台上的提示条，和中继异常在同一位置。

## 4. 新增和拆开的文件

- `presentation/shell.tsx`：外壳、布局探测、闲置隐藏、全屏菜单、对话框、确认框。
- `presentation/live.css`：限定在 `.aiws-live-theme` 内的色板和外壳样式，不碰 Desktop 主题。
- `presentation/thumbs.tsx`：缩略图缓存（换身份、换权限、换场时清掉）、缩略条（虚拟化）、步骤列表、暗场。
- `presentation/NotesPanel.tsx`、`presentation/PrompterPanel.tsx`、`presentation/keys.ts`、`presentation/clock.ts`、`presentation/useTarget.ts`。
- `session/LinksDialog.tsx`、`session/RoomPanels.tsx`（侧栏标签、举手、互动、成员）、`session/usePeople.ts`。
- `session/labels.ts` 新增语音模式的键表，把运行时拼出来的文案键改成字面量。
- 文案：`src/i18n/aiworkspace/{presentation,session,shell}.ts` 和 8 个语言表补齐新键。中文、繁中统一为「本机放映」「公开课」「主讲人」「听众」「申请发言」「在这里控制」「讲稿」。原来的「本地放映」改为「本机放映 · 离线」。
- 第二轮没有新增源文件，改动见第 9 节。服务端、协议都没有改；下面列的文档写的都不是第二轮改到的这一层，这次没有改。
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
AIWS_VOICE_MAX_SPEAKERS=1 playwright test --config=playwright.aiworkspace.config.ts session-voice.spec.ts -g V-05   # 混音只留一席
```

P3-19 的前后对照：`git archive 5b503d3cc src/frame src/apps/shared src/tools/buckyos-agent/site-sources publish` 解到临时目录（`5b503d3cc` 是演示改版前的提交），`node_modules` 软链到真实 Desktop，同样打离线预览包，再用 `AIWS_E2E_WEB` 指过去跑同一份 `probe.spec.ts`。

用例里模拟的环境：

- 自动播放受阻：无头 Chromium 不管参数都允许无手势播放，用初始化脚本让 `HTMLMediaElement.play()` 在第一次点按之前被拒。
- 软键盘：给 `window.visualViewport` 打桩，由用例设置键盘高度。
- 浏览器不支持元素全屏（如 iPhone）：`Element.prototype.requestFullscreen` 置空、`document.fullscreenEnabled` 为 false。无头 Chromium 本身支持元素全屏，P3-21 用的是真全屏。
- 200% 字号：现场界面的字号都是 px，浏览器的默认字号设置不影响它们，所以按页面缩放 200% 测（1280×800 窗口对应 640×400 的 CSS 视口，DPR 2）。
- 另一屏：`getScreenDetails` 用桩，分别返回两块屏和拒绝。

### 结果（第二轮，最终构建）

| 检查 | 结果 |
| --- | --- |
| `tsc -b` | 通过 |
| eslint（改到的 TS 文件和用例） | 无报错 |
| i18n 静态检查 | 56 通过、11 失败。失败的仍是第一轮那 11 项（`float.* / directory.album.* / table.* / foot.*` 等缺译、未使用的键），没有这次新增的键 |
| i18n 运行时 | 5 通过 |
| 核心集（`presentation`、`offline-presentation`、`session`、`session-readers`、`session-voice`） | 47 个用例：46 通过、1 跳过，用时 6.3 分钟（最终构建，含第 9 节最后一条的 RTL 修复）。跳过的是 V-05，它要设 `AIWS_VOICE_MAX_SPEAKERS`，设了以后单独跑通过。第一轮失败的 P3-13 这次通过 |
| 第二组（framework、ui、datamode、phone、mobile、home、settings-home-data、canvas、floating-block、pdf-import、office-import、print、extensions、media） | 144 个用例：136 通过、8 失败，用时 14.7 分钟 |
| P3-19（探针） | 通过，前后对照见下表 |
| 真实 Zone | 4 组全部通过，见下文 |

第二组的 8 条失败都在第一轮的基线失败名单里：canvas UI08/09 与 UI10，extensions 两条（第 31 行，第 701 行的 P3 模板），phone PH16、PH18、PH20，settings-home-data §15-10。第一轮失败的 framework 三条（§15-2、§4-1-2、§4-3）和 datamode §15-11 这次通过，PH19 也通过。PH16 失败只是因为对象菜单里多了别的提交加的 `aiws-menu-share-targets`；临时把它加进用例的预期列表后 PH16 全部通过，其中包括手机协作组里不可用的放映入口和它的原因，之后改回原样。第二组跑在较早的构建上，之后的改动只在公开课和放映界面（`session/`、`presentation/`），核心集是在最终构建上跑的。

P3-19 前后对照，各跑 3 次。「改版前」是 `5b503d3cc`（演示改版之前），做法见上面的命令。

| 指标 | 改版前 | 改版后 |
| --- | --- | --- |
| 开始放映到第一帧 | 450–463 ms | 449–459 ms |
| 长任务 | 3–5 个 | 4–5 个 |
| 逐步飞行到位，最慢一步 | 1,185–1,195 ms | 1,185–1,195 ms |
| 6 次跳转（开关讲稿、End、Home） | 1,610–1,646 ms | 1,610–1,646 ms |
| 飞行中的帧间隔 p95 | 50–67 ms | 50–67 ms |
| 放映中的堆（不回收） | 98–104 MB | 98–179 MB，波动大，回收后与改版前相同 |
| 课件声音未经点击就播放的次数 | 0 | 0 |
| 第 1 次放映后 → 第 5 次放映后（回收后）：堆 | 45 → 46 MB | 45 → 46 MB |
| 同上：`window` / `document` 上的监听器 | 61 → 61 / 37 → 37 | 63 → 63 / 37 → 37 |
| 同上：DOM 节点 | 5905 → 5905 | 5905 → 5905 |

放映结束后不留监听器、节点和内存，改版后多出的 2 个 `window` 监听器是常驻的，不随放映次数增长。

**真实 Zone。** 环境在本机 PVE 上：VM 300 是 SN，VM 303 是 Zone `charlie.me`，两台开机前都打了快照 `pre_present_20261217`。charlie 的 `bin/aiworkspace/aiworkspace` 换成这棵树构建的版本（含 `d687f08fa`），`bin/control-panel/web` 换成这棵树的正式构建（不是离线包），原件留在旁边的 `*.bak-present`。浏览器跑在本机：Chromium 用 `--host-resolver-rules` 把 `charlie.me` 指向 VM；Firefox 和 WebKit 走本机一个只放行 `*.charlie.me` 的 CONNECT 代理。WebKit 在这台 Debian 13 上缺 GStreamer、glib-networking 等系统库，用 `apt-get download` 加 `dpkg-deb -x` 解到临时目录，不用 root。

| 脚本 | 内容 | 结果 |
| --- | --- | --- |
| `tests/dv/aiworkspace.session.spec.ts` | 网关 WSS、经 OOD 的语音和 `audio/ogg` 分段、链接入场、回放保存 | 通过（23.3 秒） |
| 同步与接管 | 主讲人两端接管：旧端按键无效，两端各按一次只走一步；三个终端的笔迹一致；黑屏和恢复；暂停网关（在 VM 里 `pkill -STOP -x cyfs_gateway`）：听众 17.4–17.6 秒、主讲人 17.7–18.2 秒后显示「正在重连」，暂停时按的一步恢复后只执行一次（s2 → s3），恢复后 10–19 ms 重新连上；断网的听众回来后追上第 4 步和黑屏；Firefox 和 WebKit（模拟 iPhone 13）入场、答题、跟随，WebKit 手机上选项 320×44、提交 332×44，页面不横溢；结束和回放 | 通过（1.1 分钟） |
| 三个引擎 | 同一个人在另一终端改答案；手机上答题区不压住底栏 | 通过（约 21 秒） |
| 本机放映 | 别人在放映时，`SHOW_LOCKED` 的提示写出是 charlie 在放；按住的键只翻一页；真元素全屏（控制台和纯画面），Esc 先退出全屏，焦点回到全屏按钮；黑屏；舞台上的退出全屏键；退出放映后，带 `expect` 的写入被接受 | 通过（9.9 秒） |

第一个脚本是仓库里的，只把导入改成绝对路径。后三个是这次临时写的，要用到 `qm guest exec` 暂停 VM 里的网关，没有放进仓库。

真实 Zone 上每打开一个页面，都有 3 次 `GET /1.0/identifiers/root` 返回 404，DV 夹具把它算作浏览器错误，所以每个 DV 用例都会失败。这和演示界面无关，可能是头像相关的代码把 `root` 当成了用户去查（没有核实），这次在临时脚本里用路由桩挡掉，没有修。

第一轮的结果（核心集 34 个用例 33 通过，第二组 132 通过、12 失败）见 `9660e0822` 里这份文档的上一版。

## 6. 截图

截图来自上面的 Playwright 用例，用的是测试账号（alice、bob、小明、小红、访客）；真实 Zone 的截图用的是测试 VM 上的 charlie 和一个临时访客。邀请列表在截图时整块遮住，地址栏不在截图里，没有令牌或真实个人信息。第一轮的截图都用最终构建重新生成了。

| 尺寸或状态 | 主讲人 | 听众 |
| --- | --- | --- |
| 1440×900 | `presenter-live-1440`、本机放映 `p3-20-over-1440`、`p3-20-console-1440` | `audience-live-1440x900` |
| 1280×720 | `presenter-live-1280`、`p3-20-1280` | `audience-live-1280x720` |
| 1280×800 | —— | `audience-live-1280`（开讲时）、`audience-choice-1280`、`audience-replay-1280` |
| 390×844 | `presenter-phone-390`、`p3-20-phone-390` | `audience-phone-390`、答题 `audience-phone-answer`、软键盘 `audience-phone-keyboard` |
| 320×640 | `presenter-320`、`p3-20-320` | `audience-320` |
| 手机横屏 844×390 | `presenter-phone-landscape`、`p3-20-phone-landscape` | `audience-phone-landscape` |
| 阿拉伯语（RTL） | 1280×800 加页面缩放 200% `presenter-zoom200-rtl`；本机放映 1440×900 `p3-24-rtl-1440`、控制台 `p3-24-rtl-console` | 手机竖屏 `audience-phone-rtl`、横屏 `audience-phone-rtl-landscape` |
| 页面缩放 200% | 本机放映 `p3-24-zoom200` | —— |
| 半屏 507×768 | `presenter-split-507`、本机放映 `p3-24-split-507` | —— |
| 准备与邀请 | `presenter-links-1440` | —— |
| 多人举手 | `presenter-hands-1440` | —— |
| 答题 | —— | `audience-choice-1280`、`audience-phone-answer` |
| 黑屏和恢复入口 | `p3-20-black` | —— |
| 提示器 | `p3-15-prompter`、`dark-prompter` | —— |
| 回放 | `presenter-replay-1440` | `audience-replay-1280` |
| 真实 Zone | 网关暂停时 `zone-gateway-paused-presenter` | 网关暂停时 `zone-gateway-paused-listener`；Firefox 答题后 `zone-firefox-answered`；WebKit 模拟 iPhone 13 答题后 `zone-webkit-phone-answered` |

图在 [aiws-presentation-ui-acceptance/](aiws-presentation-ui-acceptance/)，已从 PNG 转成 WebP。本机放映截图里的画面是测试课件第一步，只有一条「BuckyOS AI Workspace」横幅，其余是留白。真实 Zone 的截图是在 RTL 补丁（第 9 节最后一条）之前拍的，那次补丁只改文字方向，不影响这几张图里的内容。

测试用的无头 Chromium 和 WebKit 没有彩色表情字体，听众条上 👍、❓、👏、💡 四个反馈键在这些截图里是方框；Firefox 自带表情字体，`zone-firefox-answered` 里四个表情显示正常。

## 7. 没有测的环境

- 真实设备：iPhone 上的 Safari、Android 上的 Chrome、iPad，以及真实的软键盘、刘海和底部安全区、旋转、系统分屏都没有上机。用例里的手机是按尺寸模拟的 Chromium，另有 WebKit（Playwright 的 WPE 构建）模拟 iPhone 13。软键盘靠给 `visualViewport` 打桩；「浏览器不支持元素全屏」靠把 `requestFullscreen` 置空。
- 两块真显示器：「放到其他屏幕」只用桩测了成功和拒绝，没有在接了第二块屏的机器上放过。
- 真实 Zone 上没有跑课件声音（F5）、提示器、大屏链接、RTL 和 200% 缩放，这些只在本机的离线包上测过。真实 Zone 上的语音只跑了仓库里原有的 DV（一个人说话、经 OOD 混音和录制）。
- 本机的 macOS、Windows 测试 VM 这次没有用，桌面版 Safari 和 Edge 没有测。
- RTL 核对了布局、方向图标和用户文字的方向，没有请阿拉伯语使用者看译文。步数「1 / 5」在阿拉伯语界面里显示成「5 / 1」，按从右往左读仍是 1 / 5，这是 Unicode 双向算法的结果，没有改。课件里 Block 的文字（如选择题的题目和选项）仍按界面方向排，这是画布对所有 Block 的做法，不在这次范围里。
- Desktop 的窗口宽度在 640 以下会换成手机主页，所以 P3-24 的半屏和 200% 缩放用的是工作区的独立页面，没有在 Desktop 窗口里测这两种情况。

## 8. 勾选情况和遗留项

TODO 已全部勾选。第一轮勾选的各项及依据见 `9660e0822` 里这份文档的上一版；下面是第二轮勾选的：

- **A3 分开判断权限**：S-07（所有者邀请、看讲稿、结束和保存；只有主讲人能开讲、翻页和接管；被拒的命令不改变任何东西），S-06 和真实 Zone 的接管。
- **B6 分清共享内容和本端界面**：P3-21（全屏分控制台和纯画面，纯画面收起讲稿），S-08（纯画面、黑屏时大屏上什么都不显示）。
- **C1 保留所有入口**：framework 的三条菜单用例现在通过（原因是用例本身，见第 9 节），第二组其余入口用例（ui、datamode、phone、mobile、导入、打印）与第一轮相同或更好；PH16 失败只因为别的提交加了菜单项。
- **C3 路径管理**：只改了改比例和删路径的确认（第 3 节），P3-02 改写并通过，P3-01…11 通过。
- **E5 定点反馈与弹幕**：S-08（匿名、空白、超长、断线后重发不重复、同时发送、隐藏后再显示）。
- **E7 状态确认和重连**：S-09（断线后两端回到服务端确认的那一步，控制权和自由浏览保留；连接静默时由心跳发现；断线时按的一步只执行一次；刷新后仍是同一个终端；没有 WebSocket 时走长轮询），真实 Zone 上暂停网关。
- **F3 语音异常**：V-04（拒绝麦克风、主机端口不可达、断线，每种都有说明和恢复办法；大屏要点一下才出声；这些情况下课都不停），V-05（混音满席）。
- **F4 指针与板书**：S-10（指针落在另一端舞台的同一位置；一笔是运行工作区的一次写入，所有终端、晚到者和回放都一致，回应丢失也只写一次；课件不变），真实 Zone 三个终端的笔迹。
- **F5 课件音视频**：S-11（播放、暂停、拖动、倍速到达每个跟随者，各自播放本场的副本；自由浏览只给自己放；晚到者和自动播放受阻后跟上；回放随倍速）。
- **G1 放映前保护**：P3-22（等还在保存的编辑；保存不了的挡住开始并计数；取消保持编辑，「仍然开始」照常放映），P3-13 现在通过。
- **G2 保留本机工具**：P3-20、P3-21、P3-23，真实 Zone 的本机放映。
- **I1 按键和焦点**：P3-23、S-12（按住只翻一次，输入法和修饰键不翻页，用 Tab 移到的控件自己处理按键，关闭层后焦点回去，后面的窗口不收按键，输入框保留自己的按键，Esc 从不结束公开课）。
- **I1 手机与小窗口**：P3-24、S-13（手指够得到选项、提交和举手；软键盘弹出时弹幕输入框仍可见；RTL；200% 缩放；半屏；长标题；手机上不支持全屏），真实 Zone 的 WebKit 手机。真机没有测（第 7 节）。
- **I2 入口与编辑**：第二组，见第 5 节。
- **I2 本机生命周期**：P3-01…18 全部通过（核心集）。
- **I2 性能与渲染**：P3-19 前后对照（第 5 节）；canvas、floating-block、extensions 的失败和第一轮基线相同。
- **I2 同步与接管**：S-01、S-03、S-04、S-06…S-11，真实 Zone 的同步与接管、三个引擎。

遗留项（都不是这次的改动引起的，没有修）：

- 第二组里第一轮就失败的 8 条：canvas UI08/09 与 UI10，extensions 两条，phone PH16、PH18、PH20，settings-home-data §15-10。其中 PH16 只需把 `aiws-menu-share-targets` 加进预期列表。
- 真实 Zone 上每个页面都有 3 次 `GET /1.0/identifiers/root` 返回 404，仓库里的 DV 用例因此都会被夹具判为失败（第 5 节）。

## 9. 第二轮的修复

这些问题是第二轮补用例时发现的，每条都有用例覆盖。

- **连接静默时听众一直显示「已连接」**（`session/channel.ts`）：频道每 10 秒发一次 ping，但从不检查回应。网关卡住而 TCP 没断时，浏览器不会关闭 WebSocket，真实 Zone 上暂停网关 60 秒，听众仍显示已连接。现在一次 ping 之后到下一次 ping 时（10 秒）仍没收到任何消息，就关掉连接并重连，真实 Zone 上约 17.5 秒发现。S-09 新增一步（让 WebSocket 不再回消息，也不传递关闭），去掉修复时这一步失败。
- **进房间时的早到事件被丢掉**（`session/channel.ts`）：房间组件订阅之前到达的事件直接丢弃。现在先存下，第一个订阅者到来时补发。没有单独的用例。
- **手机上点不中课件里的选项**（`session/Rooms.tsx`、`session/context.ts`、`ui/classroom/ChoiceBlock.tsx`、`session/session.css`）：舞台按手机宽度缩小后，课件里的选项只有约 6px 高。手机宽度或触屏上的听众答题时，题目、选项和提交改放在舞台下方的答题区，幻灯片上只留选项和计数。矮屏（390×664）上答题区一开始会压住底栏，改成可以收缩、自己滚动。S-13（390×844、390×664 和横屏），真实 Zone 的 WebKit 手机。
- **关闭层后焦点丢失、用键盘操作时控制条自动隐藏**（`presentation/shell.tsx`）：关闭侧栏、菜单、对话框后焦点回到打开它的控件；控件有键盘焦点时控制条不自动隐藏。P3-23、S-12。
- **全屏时按 Esc 直接退出放映**（`presentation/StageView.tsx`、`session/Rooms.tsx`）：现在 Esc 先退出全屏。P3-21、S-12。
- **纯画面全屏仍显示讲稿**（`presentation/StageView.tsx`、`presentation/shell.tsx`）：纯画面收起讲稿，回到控制台时恢复。P3-21。
- **「放到其他屏幕」失败用角落通知**（`presentation/StageView.tsx`）：角落通知已经不用了，改为舞台上可关闭的提示条 `aiws-show-screen-problem`。P3-21。
- **指针停在半路**（`session/LiveStage.tsx`、`presentation/overlays.tsx`）：指针采样按间隔节流，最后一个位置被丢掉；现在补发最后一个采样，停用时也清掉拖尾。S-10。
- **回放不更新、声音不跟倍速**（`session/ReplayRoom.tsx`、`session/media.tsx`、`session/context.ts`）：回放页在获得焦点、重新可见时，以及结束后每 15 秒重新读取场次；课件声音按回放倍速播放。S-11。
- **语音异常的说明和恢复**（`session/useVoice.ts`、`session/VoiceControl.tsx`）：混音满席的说明写出主机的席位数；主机端口不可达的说明里去掉了没有翻译的「UDP」字样；失败后有「再试一次」`aiws-session-voice-again`。V-04、V-05。新文案写了 9 种语言。
- **路径编辑器用 `window.confirm`**（`presentation/PathEditor.tsx`）：见第 3 节。P3-02。新文案写了 9 种语言。
- **放映前的提示没有条数**（`state/store.ts`、`presentation/StartShowDialog.tsx`）：未保存的提示写出条数，只在内存里的改动单独说明。P3-22。
- **可操作 Block 在舞台上不能输入**（`ui/blocks/builtin.tsx`）：放映时 Block 不进入编辑状态，P3-13 找不到输入框，这是它第一轮失败的原因。P3-13。
- **framework 三条菜单用例失败**（`tests/aiworkspace/framework.spec.ts`）：用例在整个 Desktop 里找菜单项，Desktop 别处有同名按钮。改成只在工作区窗口里找，产品代码没有改。
- **样式**：弹幕输入框里多出一圈全局输入框的边框和圆角（全局规则的选择器更具体），把弹幕输入框规则的选择器提到同等具体；提示条、黑屏说明、异常提示没有底色，压在亮色课件上看不清，加了浮层底色；叠放布局下听众底栏按一列排，工具行可以折行；父层隐藏时，当前舞台层和标签页面板改为继承可见性，不再单独显示出来；选择题选项在 RTL 下靠起始边对齐；全屏菜单的锚点不占布局（`.aiws-live-full-anchor`）。S-08、S-13、P3-24。
- **RTL 下用户写的文字方向不对**（`presentation/NotesPanel.tsx`、`StageView.tsx`、`PrompterPanel.tsx`、`thumbs.tsx`，`session/Rooms.tsx`、`RoomPanels.tsx`、`LiveStage.tsx`、`ReplayRoom.tsx`、`SessionPage.tsx`、`session.css`）：讲稿、步骤名、课程标题、弹幕和互动记录跟着界面成了从右往左的段落，中文讲稿的句号跑到行首，长标题截掉的是开头。这些元素加了 `dir="auto"` 或 `<bdi>`，按文字本身定方向；弹幕里名字和正文的间距改用 `margin-inline-end`。P3-24、S-13 的截图核对过，第 6 节的阿拉伯语截图是修复之后的。
